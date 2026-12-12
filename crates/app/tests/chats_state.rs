//! The chats domain ([`ChatsState`]) on a headless shell, with [`FakeChat`]
//! standing in for the daemon's chat: one chat per open tab, the reads it owes
//! and makes, a message sent and its reply streamed, and the drafts it keeps.
//! Tabs open as `tests/tabs_ui.rs` opens them, on a recording host with a fake
//! connection seam, on a model seeded connected. A reconnect is the link's own
//! order: `Reconnecting`, a snapshot, then `Connected`. No daemon, no real
//! window.
//!
//! Kit names are imported one by one: with `test-support` on, a glob import
//! would bring in GPUI's `test` attribute and shadow the built-in `#[test]`.

mod common;

use std::cell::{Cell, RefCell};
use std::path::Path;
use std::rc::Rc;

use chrono::Utc;
use common::chat::{message, message_as, turn_in_progress, FakeChat};
use common::steps::{frame, type_into};
use common::ui::{agent, fake_connection, open_shell_options};
use futures::channel::mpsc::{self, UnboundedSender};
use futures::future::LocalBoxFuture;
use futures::{FutureExt as _, StreamExt as _};
use gpui_kit::base::Root;
use gpui_kit::{Entity, Subscription, TestAppContext, WindowHandle};
use smithagents_app::chat_vm::{ChatItem, Transcript, GO_AHEAD_TEXT};
use smithagents_app::link::{AgentCommands, LinkError, ReplyChunks};
use smithagents_app::model::{Action, Connection, ShellModel};
use smithagents_app::shell::{Shell, ShellOptions};
use smithagents_app::shell_state::{ChatNotice, ChatsEvent, ChatsState};
use smithagents_app::tabs::SharedHost;
use smithagents_app::views::chat::COMPOSER_INPUT_ID;
use smithagents_center_host::{CenterTabHost, RecordingHost};
use smithagents_client::{ClientError, ReplyChunk};
use smithagents_core::agent::{
    AddSourceControl, Agent, AgentState, ChatMessage, DeliverAnswer, Isolation, Repo, Role,
    TurnMode,
};
use smithagents_core::event::{Event, EventKind};
use smithagents_core::ids::{AgentId, RepoId};

/// The sentence an error chunk carries in these tests.
const STOPPED: &str = "The agent stopped unexpectedly.";

/// One drawn row of a chat, owned, so a test can keep it past a read.
#[derive(Debug, PartialEq, Eq)]
enum Row {
    Mine(Option<u64>, String),
    Reply(u64, String),
    Live(String),
}

fn row(item: &ChatItem<'_>) -> Row {
    match item {
        ChatItem::Mine { seq, text } => Row::Mine(*seq, (*text).to_owned()),
        ChatItem::Reply { seq, text } => Row::Reply(*seq, (*text).to_owned()),
        ChatItem::Live { text } => Row::Live((*text).to_owned()),
    }
}

fn mine(seq: u64, text: &str) -> Row {
    Row::Mine(Some(seq), text.to_owned())
}

fn reply(seq: u64, text: &str) -> Row {
    Row::Reply(seq, text.to_owned())
}

/// `agent`'s stored user messages `seqs`, each with its own made-up text.
fn stored(agent: AgentId, seqs: std::ops::RangeInclusive<u64>) -> Vec<ChatMessage> {
    seqs.map(|seq| message(agent, seq, Role::User, &format!("message {seq}")))
        .collect()
}

/// The seqs of `rows`, in order.
fn seqs(rows: &[Row]) -> Vec<u64> {
    rows.iter()
        .filter_map(|row| match row {
            Row::Mine(seq, _) => *seq,
            Row::Reply(seq, _) => Some(*seq),
            Row::Live(_) => None,
        })
        .collect()
}

/// A connection lost on the way, as a read or a stream answers it.
fn lost() -> LinkError {
    LinkError::Client(ClientError::Transport("the connection went".to_owned()))
}

fn timeout() -> LinkError {
    LinkError::Client(ClientError::Timeout)
}

/// The agent commands: records the closes asked; nothing else is asked.
#[derive(Default)]
struct Closes(RefCell<Vec<AgentId>>);

impl AgentCommands for Closes {
    fn create_agent(
        &self,
        _: RepoId,
        _: Option<Isolation>,
    ) -> LocalBoxFuture<'static, Result<Agent, LinkError>> {
        async { Err(LinkError::Stopped) }.boxed_local()
    }

    fn close_agent(&self, id: AgentId) -> LocalBoxFuture<'static, Result<(), LinkError>> {
        self.0.borrow_mut().push(id);
        async { Ok(()) }.boxed_local()
    }

    fn close_agent_discarding(
        &self,
        id: AgentId,
    ) -> LocalBoxFuture<'static, Result<(), LinkError>> {
        self.0.borrow_mut().push(id);
        async { Ok(()) }.boxed_local()
    }

    fn deliver_agent(
        &self,
        _: AgentId,
    ) -> LocalBoxFuture<'static, Result<DeliverAnswer, LinkError>> {
        async { Err(LinkError::Stopped) }.boxed_local()
    }

    fn add_repo(
        &self,
        _: &Path,
        _: AddSourceControl,
    ) -> LocalBoxFuture<'static, Result<Repo, LinkError>> {
        async { Err(LinkError::Stopped) }.boxed_local()
    }

    fn set_source_control(
        &self,
        _: RepoId,
        _: bool,
    ) -> LocalBoxFuture<'static, Result<Repo, LinkError>> {
        async { Err(LinkError::Stopped) }.boxed_local()
    }
}

/// A shell with the fake chat, and every event its chats domain emitted.
struct Chats {
    window: WindowHandle<Root>,
    shell: Entity<Shell>,
    fake: Rc<FakeChat>,
    closes: Rc<Closes>,
    events: Rc<RefCell<Vec<ChatsEvent>>>,
    _events: Subscription,
    /// The last event's `seq`: each event the test sends comes after it.
    seq: Cell<u64>,
}

/// Opens the shell on a model seeded connected with `agents`, the tabs of
/// `tabs` open in it, and draws a frame.
fn open_with_tabs(
    cx: &mut TestAppContext,
    agents: &[Agent],
    tabs: &[AgentId],
    fake: Rc<FakeChat>,
) -> Chats {
    let mut model = ShellModel::new();
    model.apply(Action::Snapshot {
        agents: agents.to_vec(),
        repos: vec![],
        latest_seq: 1,
    });
    model.apply(Action::ConnectionChanged(Connection::Connected));
    for id in tabs {
        model.apply(Action::OpenTab(*id));
    }
    let host = SharedHost::new(RecordingHost::default());
    let closes = Rc::new(Closes::default());
    let options = ShellOptions {
        model,
        tab_host: Some(Box::new(move |_: &mut gpui_kit::App| {
            Box::new(host) as Box<dyn CenterTabHost>
        })),
        connection_info: Some(fake_connection()),
        chat_commands: Some(fake.clone()),
        commands: Some(closes.clone()),
        ..Default::default()
    };
    let (window, shell) = open_shell_options(cx, options, (1200., 800.));
    let chats = shell.read_with(cx, |shell, _| shell.services().chats.clone());
    let events = Rc::new(RefCell::new(Vec::new()));
    let sink = events.clone();
    let subscription = cx.update(|cx| {
        cx.subscribe(&chats, move |_, event: &ChatsEvent, _| {
            sink.borrow_mut().push(event.clone());
        })
    });
    frame(cx, window);
    Chats {
        window,
        shell,
        fake,
        closes,
        events,
        _events: subscription,
        seq: Cell::new(1),
    }
}

fn open(cx: &mut TestAppContext, agents: &[Agent], fake: Rc<FakeChat>) -> Chats {
    open_with_tabs(cx, agents, &[], fake)
}

/// A shell with `earth`'s tab open, its first read answered from `stored`.
fn reading(cx: &mut TestAppContext, earth: &Agent, stored: Vec<ChatMessage>) -> Chats {
    let fake = FakeChat::new();
    fake.store(earth.id, stored);
    let h = open(cx, std::slice::from_ref(earth), fake);
    h.open_tab(cx, earth.id);
    h
}

impl Chats {
    fn chats(&self, cx: &mut TestAppContext) -> Entity<ChatsState> {
        self.shell
            .read_with(cx, |shell, _| shell.services().chats.clone())
    }

    fn act(&self, cx: &mut TestAppContext, action: Action) {
        let state = self.shell.read_with(cx, |shell, _| shell.state().clone());
        state.update(cx, |state, cx| state.dispatch(action, cx));
        frame(cx, self.window);
    }

    fn open_tab(&self, cx: &mut TestAppContext, id: AgentId) {
        self.act(cx, Action::OpenTab(id));
    }

    fn close_tab(&self, cx: &mut TestAppContext, id: AgentId) {
        self.act(cx, Action::CloseTab(id));
    }

    /// An event of `kind`, after every event before it.
    fn event(&self, cx: &mut TestAppContext, kind: EventKind) {
        let seq = self.seq.get() + 1;
        self.seq.set(seq);
        self.act(
            cx,
            Action::Event(Event {
                seq,
                at: Utc::now(),
                kind,
            }),
        );
    }

    fn append(&self, cx: &mut TestAppContext, message: ChatMessage) {
        self.event(cx, EventKind::MessageAppended(message));
    }

    /// The link loses the daemon.
    fn lose(&self, cx: &mut TestAppContext) {
        self.act(cx, Action::ConnectionChanged(Connection::Reconnecting));
    }

    /// The link's snapshot after it reached the daemon again, then
    /// `Connected`.
    fn come_back(&self, cx: &mut TestAppContext) {
        let agents: Vec<Agent> = self.shell.read_with(cx, |shell, cx| {
            let agents = shell.services().agents.read(cx);
            agents.agents().into_iter().cloned().collect()
        });
        self.act(
            cx,
            Action::Snapshot {
                agents,
                repos: vec![],
                latest_seq: self.seq.get(),
            },
        );
        self.act(cx, Action::ConnectionChanged(Connection::Connected));
    }

    fn reconnect(&self, cx: &mut TestAppContext) {
        self.lose(cx);
        self.come_back(cx);
    }

    fn send(&self, cx: &mut TestAppContext, agent: AgentId, text: &str) -> bool {
        let chats = self.chats(cx);
        let sent = chats.update(cx, |chats, cx| chats.send(agent, text.to_owned(), cx));
        frame(cx, self.window);
        sent
    }

    fn send_as(&self, cx: &mut TestAppContext, agent: AgentId, text: &str, mode: TurnMode) -> bool {
        let chats = self.chats(cx);
        let sent = chats.update(cx, |chats, cx| {
            chats.send_as(agent, text.to_owned(), mode, cx)
        });
        frame(cx, self.window);
        sent
    }

    fn set_mode(&self, cx: &mut TestAppContext, agent: AgentId, mode: TurnMode) {
        let chats = self.chats(cx);
        chats.update(cx, |chats, cx| chats.set_mode(agent, mode, cx));
        frame(cx, self.window);
    }

    /// The mode `agent`'s composer shows when `offered` are offered.
    fn mode(&self, cx: &mut TestAppContext, agent: &Agent, offered: &[TurnMode]) -> TurnMode {
        self.read(cx, |chats| chats.mode(agent, offered))
    }

    fn go_ahead(&self, cx: &mut TestAppContext, agent: AgentId) -> bool {
        let chats = self.chats(cx);
        let sent = chats.update(cx, |chats, cx| chats.go_ahead(agent, cx));
        frame(cx, self.window);
        sent
    }

    /// What the box of `agent`'s open tab holds.
    fn box_text(&self, cx: &mut TestAppContext, agent: AgentId) -> String {
        self.shell.read_with(cx, |shell, cx| {
            let center = shell.center_panel().read(cx);
            let Some(chat) = center.chat(agent) else {
                panic!("the open tab has no chat view");
            };
            chat.read(cx).composer().read(cx).value().to_string()
        })
    }

    /// Whether the chat view of `agent`'s open tab holds the sent text's state.
    fn has_pending(&self, cx: &mut TestAppContext, agent: AgentId) -> bool {
        self.shell.read_with(cx, |shell, cx| {
            let center = shell.center_panel().read(cx);
            let Some(chat) = center.chat(agent) else {
                panic!("the open tab has no chat view");
            };
            chat.read(cx).pending_state().is_some()
        })
    }

    fn read<R>(&self, cx: &mut TestAppContext, f: impl FnOnce(&ChatsState) -> R) -> R {
        let chats = self.chats(cx);
        chats.read_with(cx, |chats, _| f(chats))
    }

    /// What `agent`'s chat draws; nothing when it has no chat.
    fn items(&self, cx: &mut TestAppContext, agent: AgentId) -> Vec<Row> {
        self.read(cx, |chats| {
            chats
                .transcript(agent)
                .map(|t| t.items().iter().map(row).collect())
                .unwrap_or_default()
        })
    }

    fn notice(&self, cx: &mut TestAppContext, agent: AgentId) -> Option<ChatNotice> {
        self.read(cx, |chats| chats.notice(agent).cloned())
    }

    fn keep_draft(&self, cx: &mut TestAppContext, agent: AgentId, text: &str) {
        let chats = self.chats(cx);
        chats.update(cx, |chats, cx| chats.keep_draft(agent, text.to_owned(), cx));
    }

    fn take_draft(&self, cx: &mut TestAppContext, agent: AgentId) -> Option<String> {
        let chats = self.chats(cx);
        chats.update(cx, |chats, _| chats.take_draft(agent))
    }

    /// The `after` of each read of `agent`'s messages, in order.
    fn reads_of(&self, agent: AgentId) -> Vec<u64> {
        let reads = self.fake.reads();
        reads
            .iter()
            .filter(|(id, _)| *id == agent)
            .map(|(_, after)| *after)
            .collect()
    }

    fn events(&self) -> Vec<ChatsEvent> {
        self.events.borrow().clone()
    }

    fn turns_ended(&self) -> usize {
        let events = self.events.borrow();
        events
            .iter()
            .filter(|e| matches!(e, ChatsEvent::TurnEnded { .. }))
            .count()
    }

    fn gave_back(&self) -> usize {
        let events = self.events.borrow();
        events
            .iter()
            .filter(|e| matches!(e, ChatsEvent::GaveBack { .. }))
            .count()
    }

    /// Sends `item` down the reply's stream, then lets it be read.
    fn chunk(
        &self,
        cx: &mut TestAppContext,
        tx: &UnboundedSender<Result<ReplyChunk, LinkError>>,
        item: Result<ReplyChunk, LinkError>,
    ) {
        assert!(
            tx.unbounded_send(item).is_ok(),
            "the reply's reader is gone"
        );
        frame(cx, self.window);
    }

    fn text(
        &self,
        cx: &mut TestAppContext,
        tx: &UnboundedSender<Result<ReplyChunk, LinkError>>,
        text: &str,
    ) {
        self.chunk(cx, tx, Ok(ReplyChunk::Text(text.to_owned())));
    }
}

/// Answers a send the test held, then lets it be read.
fn answer(
    cx: &mut TestAppContext,
    h: &Chats,
    later: futures::channel::oneshot::Sender<Result<ReplyChunks, LinkError>>,
    result: Result<ReplyChunks, LinkError>,
) {
    assert!(later.send(result).is_ok(), "the send's waiter is gone");
    frame(cx, h.window);
}

#[gpui_kit::test]
fn opening_a_tab_reads_its_whole_transcript(cx: &mut TestAppContext) {
    let earth = agent("Earth");
    let h = reading(
        cx,
        &earth,
        vec![
            message(earth.id, 1, Role::User, "hello"),
            message(earth.id, 2, Role::Assistant, "Hi"),
        ],
    );
    assert_eq!(h.fake.reads(), [(earth.id, 0)]);
    assert_eq!(h.items(cx, earth.id), [mine(1, "hello"), reply(2, "Hi")]);
}

#[gpui_kit::test]
fn a_shell_opened_with_tabs_reads_each(cx: &mut TestAppContext) {
    let (earth, mercury) = (agent("Earth"), agent("Mercury"));
    let h = open_with_tabs(
        cx,
        &[earth.clone(), mercury.clone()],
        &[earth.id, mercury.id],
        FakeChat::new(),
    );
    assert_eq!(h.reads_of(earth.id), [0], "the first tab");
    assert_eq!(h.reads_of(mercury.id), [0], "the second tab");
    assert_eq!(h.fake.reads().len(), 2);
}

/// Row a: a tab opened while the link is down reads only once connected.
fn row_a_reads_only_once_connected(cx: &mut TestAppContext) {
    let earth = agent("Earth");
    let h = open(cx, std::slice::from_ref(&earth), FakeChat::new());
    h.lose(cx);
    h.open_tab(cx, earth.id);
    h.act(
        cx,
        Action::Snapshot {
            agents: vec![earth.clone()],
            repos: vec![],
            latest_seq: 1,
        },
    );
    assert!(h.fake.reads().is_empty(), "row a: a read before Connected");
    h.act(cx, Action::ConnectionChanged(Connection::Connected));
    assert_eq!(h.fake.reads(), [(earth.id, 0)], "row a");
}

/// Row b: a failed read is owed, and tried again when the tab is shown.
fn row_b_a_failed_read_is_tried_when_the_tab_is_shown(cx: &mut TestAppContext) {
    let (earth, mercury) = (agent("Earth"), agent("Mercury"));
    let fake = FakeChat::new();
    fake.fail_reads(Some(lost()));
    let h = open(cx, &[earth.clone(), mercury.clone()], fake);
    h.open_tab(cx, earth.id);
    assert!(h.read(cx, |c| c.owes_read(earth.id)), "row b: not owed");
    assert!(
        matches!(
            h.notice(cx, earth.id),
            Some(ChatNotice::Lost | ChatNotice::Daemon(_))
        ),
        "row b: the failure is not said"
    );
    h.fake.fail_reads(None);
    h.open_tab(cx, mercury.id);
    assert_eq!(
        h.reads_of(earth.id),
        [0],
        "row b: read while another tab showed"
    );
    h.open_tab(cx, earth.id);
    assert_eq!(h.reads_of(earth.id), [0, 0], "row b");
    assert!(h.read(cx, |c| c.ready(earth.id)), "row b: not ready");
    assert_eq!(h.notice(cx, earth.id), None, "row b");
}

/// Row c: a send with no answer whose read fails is settled by the read
/// after a reconnect.
fn row_c_an_unanswered_send_is_settled_after_a_reconnect(cx: &mut TestAppContext) {
    let earth = agent("Earth");
    let h = reading(cx, &earth, vec![]);
    h.fake.refuse(timeout());
    h.fake.fail_reads(Some(lost()));
    assert!(h.send(cx, earth.id, "hi"), "row c: not sent");
    assert_eq!(
        h.reads_of(earth.id),
        [0, 0],
        "row c: the read after the timeout"
    );
    assert_eq!(h.notice(cx, earth.id), Some(ChatNotice::NoAnswer), "row c");
    h.fake.fail_reads(None);
    h.fake
        .store(earth.id, vec![message(earth.id, 1, Role::User, "hi")]);
    h.reconnect(cx);
    assert_eq!(h.items(cx, earth.id), [mine(1, "hi")], "row c");
    assert_eq!(h.turns_ended(), 1, "row c: the turn did not end");
    assert_eq!(h.gave_back(), 0, "row c: the text was given back");
}

/// Row d: a reconnect reads after what is held.
fn row_d_a_reconnect_reads_after_what_is_held(cx: &mut TestAppContext) {
    let earth = agent("Earth");
    let h = reading(cx, &earth, stored(earth.id, 1..=5));
    h.reconnect(cx);
    assert_eq!(h.reads_of(earth.id), [0, 5], "row d");
}

/// Rows e and e2: a transcript too large is read by its tail, once. The
/// tail does not start at the first message.
fn rows_e_a_transcript_too_large_reads_its_tail(cx: &mut TestAppContext) {
    let earth = agent("Earth");
    let fake = FakeChat::new();
    fake.store(earth.id, stored(earth.id, 3..=5));
    fake.too_large(earth.id);
    let h = open(cx, std::slice::from_ref(&earth), fake);
    h.open_tab(cx, earth.id);
    assert_eq!(h.fake.tail_reads(), [(earth.id, 1000)], "row e");
    assert!(h.read(cx, |c| c.ready(earth.id)), "row e: not ready");
    h.fake.fits_again(earth.id);
    h.reconnect(cx);
    assert_eq!(h.reads_of(earth.id), [0, 5], "row e2");
    assert_eq!(h.fake.tail_reads().len(), 1, "row e2: the tail again");
    assert!(h.read(cx, |c| c.ready(earth.id)), "row e2: not ready");
    assert_eq!(h.notice(cx, earth.id), None, "row e2");
}

/// Row f: an event after a failed first read leaves a gap the next read
/// fills from the start.
fn row_f_an_event_after_a_failed_read_leaves_a_gap(cx: &mut TestAppContext) {
    let (earth, mercury) = (agent("Earth"), agent("Mercury"));
    let fake = FakeChat::new();
    fake.store(earth.id, stored(earth.id, 1..=7));
    fake.fail_reads(Some(lost()));
    let h = open(cx, &[earth.clone(), mercury.clone()], fake);
    h.open_tab(cx, earth.id);
    h.append(cx, message(earth.id, 7, Role::User, "message 7"));
    h.fake.fail_reads(None);
    h.open_tab(cx, mercury.id);
    assert_eq!(
        h.reads_of(earth.id),
        [0],
        "row f: read while another tab showed"
    );
    h.open_tab(cx, earth.id);
    assert_eq!(h.reads_of(earth.id), [0, 0], "row f");
    assert_eq!(
        seqs(&h.items(cx, earth.id)),
        (1..=7).collect::<Vec<_>>(),
        "row f"
    );
}

/// Row g: messages stored while the link was down come by the read after
/// the reconnect, and a later event follows them.
fn row_g_messages_stored_while_down_are_read(cx: &mut TestAppContext) {
    let earth = agent("Earth");
    let h = reading(cx, &earth, stored(earth.id, 1..=5));
    h.lose(cx);
    h.fake.store(earth.id, stored(earth.id, 1..=8));
    h.come_back(cx);
    h.append(cx, message(earth.id, 9, Role::User, "message 9"));
    assert_eq!(h.reads_of(earth.id), [0, 5], "row g");
    assert_eq!(
        seqs(&h.items(cx, earth.id)),
        (1..=9).collect::<Vec<_>>(),
        "row g"
    );
}

/// Row h: events that come while the read after a reconnect waits are
/// drawn once.
fn row_h_events_during_a_read_are_drawn_once(cx: &mut TestAppContext) {
    let earth = agent("Earth");
    let h = reading(cx, &earth, stored(earth.id, 1..=5));
    h.lose(cx);
    h.fake.store(earth.id, stored(earth.id, 1..=10));
    h.fake.pause_reads();
    h.come_back(cx);
    assert_eq!(h.reads_of(earth.id), [0, 5], "row h");
    h.append(cx, message(earth.id, 9, Role::User, "message 9"));
    h.append(cx, message(earth.id, 10, Role::User, "message 10"));
    assert_eq!(
        seqs(&h.items(cx, earth.id)),
        [1, 2, 3, 4, 5, 9, 10],
        "row h: the events during the read"
    );
    h.fake.release_reads();
    frame(cx, h.window);
    assert_eq!(
        seqs(&h.items(cx, earth.id)),
        (1..=10).collect::<Vec<_>>(),
        "row h"
    );
}

#[gpui_kit::test]
fn reads_are_owed_and_retried_by_one_rule(cx: &mut TestAppContext) {
    row_a_reads_only_once_connected(cx);
    row_b_a_failed_read_is_tried_when_the_tab_is_shown(cx);
    row_c_an_unanswered_send_is_settled_after_a_reconnect(cx);
    row_d_a_reconnect_reads_after_what_is_held(cx);
    rows_e_a_transcript_too_large_reads_its_tail(cx);
    row_f_an_event_after_a_failed_read_leaves_a_gap(cx);
    row_g_messages_stored_while_down_are_read(cx);
    row_h_events_during_a_read_are_drawn_once(cx);
}

#[gpui_kit::test]
fn a_failed_read_never_clears_what_is_drawn(cx: &mut TestAppContext) {
    let earth = agent("Earth");
    let h = reading(cx, &earth, stored(earth.id, 1..=3));
    let drawn = h.items(cx, earth.id);
    assert_eq!(seqs(&drawn), [1, 2, 3]);
    h.fake.fail_reads(Some(lost()));
    h.reconnect(cx);
    assert_eq!(h.reads_of(earth.id), [0, 3]);
    assert_eq!(h.items(cx, earth.id), drawn);
}

#[gpui_kit::test]
fn a_message_appended_reaches_the_chat_of_its_agent_only(cx: &mut TestAppContext) {
    let (earth, mercury) = (agent("Earth"), agent("Mercury"));
    let h = open(cx, &[earth.clone(), mercury.clone()], FakeChat::new());
    h.open_tab(cx, earth.id);
    h.open_tab(cx, mercury.id);
    h.append(cx, message(earth.id, 1, Role::User, "hello"));
    assert_eq!(h.items(cx, earth.id), [mine(1, "hello")]);
    assert!(
        h.read(cx, |c| c.transcript(mercury.id).is_some()),
        "the other open tab has no chat"
    );
    assert_eq!(h.items(cx, mercury.id), Vec::<Row>::new());
}

#[gpui_kit::test]
fn closing_a_tab_drops_its_chat(cx: &mut TestAppContext) {
    let earth = agent("Earth");
    let h = reading(cx, &earth, vec![]);
    assert!(
        h.read(cx, |c| c.transcript(earth.id).is_some()),
        "the open tab has no chat"
    );
    h.close_tab(cx, earth.id);
    assert!(
        h.read(cx, |c| c.transcript(earth.id).is_none()),
        "the closed tab's chat is kept"
    );
}

#[gpui_kit::test]
fn an_agent_closed_mid_reply_drops_its_chat(cx: &mut TestAppContext) {
    let earth = agent("Earth");
    let h = reading(cx, &earth, vec![]);
    let tx = h.fake.reply();
    assert!(h.send(cx, earth.id, "hi"), "not sent");
    h.text(cx, &tx, "Hi");
    let closed = Agent {
        closed_at: Some(Utc::now()),
        ..earth.clone()
    };
    h.event(cx, EventKind::AgentUpdated(closed));
    assert!(
        h.read(cx, |c| c.transcript(earth.id).is_none()),
        "a closed agent's chat is kept"
    );
    assert!(tx.is_closed(), "the reply is still read");

    let earth = agent("Earth");
    let h = reading(cx, &earth, vec![]);
    let tx = h.fake.reply();
    assert!(h.send(cx, earth.id, "hi"), "not sent");
    h.text(cx, &tx, "Hi");
    h.event(cx, EventKind::AgentClosed { agent_id: earth.id });
    assert!(
        h.read(cx, |c| c.transcript(earth.id).is_none()),
        "a closed agent's chat is kept"
    );
    assert!(tx.is_closed(), "the reply is still read");
}

#[gpui_kit::test]
fn a_send_streams_into_its_chat_and_ends_with_the_stored_reply(cx: &mut TestAppContext) {
    let earth = agent("Earth");
    let h = reading(cx, &earth, vec![]);
    let tx = h.fake.reply();
    assert!(h.send(cx, earth.id, "hi"), "not sent");
    h.text(cx, &tx, "Hi");
    h.text(cx, &tx, " there");
    let live = h.read(cx, |c| {
        c.transcript(earth.id)
            .and_then(|t| t.live_text().map(str::to_owned))
    });
    assert_eq!(live.as_deref(), Some("Hi there"));
    h.fake.store(
        earth.id,
        vec![
            message(earth.id, 1, Role::User, "hi"),
            message(earth.id, 2, Role::Assistant, "Hi there"),
        ],
    );
    h.chunk(cx, &tx, Ok(ReplyChunk::Finish));
    assert_eq!(h.items(cx, earth.id), [mine(1, "hi"), reply(2, "Hi there")]);
    let ended: Vec<ChatsEvent> = h
        .events()
        .into_iter()
        .filter(|e| matches!(e, ChatsEvent::TurnEnded { .. }))
        .collect();
    assert_eq!(
        ended,
        [ChatsEvent::TurnEnded {
            agent: earth.id,
            after: 0
        }]
    );
}

#[gpui_kit::test]
fn the_live_reply_stays_until_a_read_after_it_answers(cx: &mut TestAppContext) {
    let earth = agent("Earth");
    let h = reading(cx, &earth, vec![]);
    let tx = h.fake.reply();
    assert!(h.send(cx, earth.id, "hi"), "not sent");
    h.text(cx, &tx, "Hi");
    h.fake.store(
        earth.id,
        vec![
            message(earth.id, 1, Role::User, "hi"),
            message(earth.id, 2, Role::Assistant, "Hi"),
        ],
    );
    h.fake.pause_reads();
    h.chunk(cx, &tx, Ok(ReplyChunk::Finish));
    assert!(
        h.items(cx, earth.id).contains(&Row::Live("Hi".to_owned())),
        "the live reply went before a read answered"
    );
    h.fake.release_reads();
    frame(cx, h.window);
    assert_eq!(h.items(cx, earth.id), [mine(1, "hi"), reply(2, "Hi")]);
}

/// Sends "hi" to `earth`, streams "Hi there" and stores the turn, with the
/// stored reply's event coming before the first chunk (`early`) or after
/// `Finish`.
fn the_reply_shows_once(cx: &mut TestAppContext, early: bool) -> Vec<Row> {
    let earth = agent("Earth");
    let h = reading(cx, &earth, vec![]);
    let tx = h.fake.reply();
    assert!(h.send(cx, earth.id, "hi"), "not sent");
    let the_reply = message(earth.id, 2, Role::Assistant, "Hi there");
    if early {
        h.append(cx, the_reply.clone());
    }
    h.text(cx, &tx, "Hi there");
    h.fake.store(
        earth.id,
        vec![message(earth.id, 1, Role::User, "hi"), the_reply.clone()],
    );
    h.fake.pause_reads();
    h.chunk(cx, &tx, Ok(ReplyChunk::Finish));
    if !early {
        h.append(cx, the_reply);
    }
    let replies = h
        .items(cx, earth.id)
        .into_iter()
        .filter(|row| matches!(row, Row::Reply(..) | Row::Live(_)))
        .count();
    assert_eq!(replies, 1, "the reply is drawn twice before the read");
    h.fake.release_reads();
    frame(cx, h.window);
    assert_eq!(h.turns_ended(), 1, "the turn did not end once");
    h.items(cx, earth.id)
}

#[gpui_kit::test]
fn the_reply_shows_once_whichever_comes_first(cx: &mut TestAppContext) {
    for early in [true, false] {
        assert_eq!(
            the_reply_shows_once(cx, early),
            [mine(1, "hi"), reply(2, "Hi there")],
            "the event came early: {early}"
        );
    }
}

#[gpui_kit::test]
fn chunks_that_arrive_together_are_one_text_event(cx: &mut TestAppContext) {
    let earth = agent("Earth");
    let h = reading(cx, &earth, vec![]);
    let tx = h.fake.reply();
    assert!(h.send(cx, earth.id, "hi"), "not sent");
    for text in ["a", "b", "c"] {
        assert!(
            tx.unbounded_send(Ok(ReplyChunk::Text(text.to_owned())))
                .is_ok(),
            "the reply's reader is gone"
        );
    }
    frame(cx, h.window);
    let texts: Vec<ChatsEvent> = h
        .events()
        .into_iter()
        .filter(|e| matches!(e, ChatsEvent::Text { .. }))
        .collect();
    assert_eq!(
        texts,
        [ChatsEvent::Text {
            agent: earth.id,
            text: "abc".to_owned()
        }]
    );
}

#[gpui_kit::test]
fn finish_then_the_end_settles_once(cx: &mut TestAppContext) {
    let earth = agent("Earth");
    let h = reading(cx, &earth, vec![]);
    let tx = h.fake.reply();
    assert!(h.send(cx, earth.id, "hi"), "not sent");
    h.fake
        .store(earth.id, vec![message(earth.id, 1, Role::User, "hi")]);
    assert!(
        tx.unbounded_send(Ok(ReplyChunk::Finish)).is_ok(),
        "the reply's reader is gone"
    );
    drop(tx);
    frame(cx, h.window);
    assert_eq!(h.reads_of(earth.id), [0, 0], "one read after the reply");
    assert_eq!(h.turns_ended(), 1);
}

#[gpui_kit::test]
fn a_read_in_flight_when_the_stream_ends_does_not_settle_it(cx: &mut TestAppContext) {
    let earth = agent("Earth");
    let h = reading(cx, &earth, vec![]);
    let tx = h.fake.reply();
    assert!(h.send(cx, earth.id, "hi"), "not sent");
    h.text(cx, &tx, "Hi");
    h.fake.pause_reads();
    h.reconnect(cx);
    assert_eq!(h.reads_of(earth.id), [0, 0], "the reconnect's read");
    h.chunk(cx, &tx, Ok(ReplyChunk::Finish));
    h.fake.store(
        earth.id,
        vec![
            message(earth.id, 1, Role::User, "hi"),
            message(earth.id, 2, Role::Assistant, "Hi"),
        ],
    );
    // The held read answers (what was stored when it was called), and the
    // read it makes at once waits.
    h.fake.release_reads();
    h.fake.pause_reads();
    frame(cx, h.window);
    assert_eq!(h.turns_ended(), 0, "a read from before the end settled it");
    assert!(
        h.items(cx, earth.id).contains(&Row::Live("Hi".to_owned())),
        "the live reply went"
    );
    assert_eq!(h.reads_of(earth.id), [0, 0, 0], "no read at once after it");
    h.fake.release_reads();
    frame(cx, h.window);
    assert_eq!(h.turns_ended(), 1);
    assert_eq!(h.items(cx, earth.id), [mine(1, "hi"), reply(2, "Hi")]);
}

#[gpui_kit::test]
fn a_failed_read_is_not_retried_in_a_loop(cx: &mut TestAppContext) {
    let earth = agent("Earth");
    let fake = FakeChat::new();
    fake.fail_reads(Some(lost()));
    let h = open(cx, std::slice::from_ref(&earth), fake);
    h.open_tab(cx, earth.id);
    assert_eq!(h.reads_of(earth.id), [0]);
    for _ in 0..3 {
        frame(cx, h.window);
    }
    assert_eq!(h.reads_of(earth.id), [0], "retried with nothing new");
    h.reconnect(cx);
    assert_eq!(h.reads_of(earth.id), [0, 0], "not tried at the reconnect");
}

#[gpui_kit::test]
fn a_read_failure_does_not_hide_the_stream_s_sentence(cx: &mut TestAppContext) {
    let earth = agent("Earth");
    let h = reading(cx, &earth, vec![]);
    let tx = h.fake.reply();
    assert!(h.send(cx, earth.id, "hi"), "not sent");
    h.chunk(cx, &tx, Ok(ReplyChunk::Error(STOPPED.to_owned())));
    h.fake.fail_reads(Some(lost()));
    h.chunk(cx, &tx, Ok(ReplyChunk::Finish));
    assert_eq!(h.reads_of(earth.id), [0, 0], "no read after the reply");
    assert_eq!(
        h.notice(cx, earth.id),
        Some(ChatNotice::Daemon(STOPPED.to_owned()))
    );
}

#[gpui_kit::test]
fn a_transcript_too_large_twice_is_not_read_again(cx: &mut TestAppContext) {
    let (earth, mercury) = (agent("Earth"), agent("Mercury"));
    let fake = FakeChat::new();
    fake.too_large(earth.id);
    fake.tail_too_large(earth.id);
    let h = open(cx, &[earth.clone(), mercury.clone()], fake);
    h.open_tab(cx, earth.id);
    assert_eq!(h.reads_of(earth.id), [0]);
    assert_eq!(h.fake.tail_reads(), [(earth.id, 1000)]);
    h.reconnect(cx);
    h.reconnect(cx);
    h.open_tab(cx, mercury.id);
    h.open_tab(cx, earth.id);
    assert_eq!(h.reads_of(earth.id), [0], "read again");
    assert_eq!(
        h.fake.tail_reads(),
        [(earth.id, 1000)],
        "its tail read again"
    );
}

#[gpui_kit::test]
fn a_first_read_too_large_after_an_event_reads_its_tail(cx: &mut TestAppContext) {
    let (earth, mercury) = (agent("Earth"), agent("Mercury"));
    let fake = FakeChat::new();
    fake.store(earth.id, stored(earth.id, 1..=5));
    fake.fail_reads(Some(lost()));
    let h = open(cx, &[earth.clone(), mercury.clone()], fake);
    h.open_tab(cx, earth.id);
    // Seq 1 is taken with no gap: the next read goes out after it.
    h.append(cx, message(earth.id, 1, Role::User, "message 1"));
    h.fake.fail_reads(None);
    h.fake.too_large(earth.id);
    h.open_tab(cx, mercury.id);
    h.open_tab(cx, earth.id);
    assert_eq!(h.reads_of(earth.id), [0, 1], "the read after the event");
    assert_eq!(
        h.fake.tail_reads(),
        [(earth.id, 1000)],
        "the first read's tail is not read"
    );
    assert!(h.read(cx, |c| c.ready(earth.id)), "not ready");
    assert_eq!(seqs(&h.items(cx, earth.id)), (1..=5).collect::<Vec<_>>());
}

#[gpui_kit::test]
fn a_busy_agent_refuses_and_gives_the_text_back(cx: &mut TestAppContext) {
    let earth = agent("Earth");
    let h = reading(cx, &earth, vec![]);
    h.fake.refuse(turn_in_progress());
    assert!(h.send(cx, earth.id, "hi"), "not sent");
    assert_eq!(
        h.events(),
        [
            ChatsEvent::TurnBegan { agent: earth.id },
            ChatsEvent::GaveBack {
                agent: earth.id,
                text: "hi".to_owned()
            },
        ]
    );
    assert_eq!(h.notice(cx, earth.id), Some(ChatNotice::StillWorking));
    assert_eq!(h.items(cx, earth.id), Vec::<Row>::new());
}

#[gpui_kit::test]
fn a_claimed_message_is_announced(cx: &mut TestAppContext) {
    let earth = agent("Earth");
    let h = reading(cx, &earth, vec![]);
    let _tx = h.fake.reply();
    assert!(h.send(cx, earth.id, "hi"), "not sent");
    h.append(cx, message(earth.id, 1, Role::User, "hi"));
    let claimed: Vec<ChatsEvent> = h
        .events()
        .into_iter()
        .filter(|e| matches!(e, ChatsEvent::Claimed { .. }))
        .collect();
    assert_eq!(
        claimed,
        [ChatsEvent::Claimed {
            agent: earth.id,
            seq: 1
        }]
    );
}

#[gpui_kit::test]
fn a_lost_stream_reads_the_messages_and_says_so(cx: &mut TestAppContext) {
    let earth = agent("Earth");
    let h = reading(
        cx,
        &earth,
        vec![
            message(earth.id, 1, Role::User, "hello"),
            message(earth.id, 2, Role::Assistant, "Hi"),
        ],
    );
    let tx = h.fake.reply();
    assert!(h.send(cx, earth.id, "hi"), "not sent");
    drop(tx);
    frame(cx, h.window);
    assert_eq!(h.reads_of(earth.id), [0, 2]);
    assert_eq!(h.notice(cx, earth.id), Some(ChatNotice::Lost));
}

#[gpui_kit::test]
fn an_unreadable_stream_says_why(cx: &mut TestAppContext) {
    let earth = agent("Earth");
    let h = reading(cx, &earth, vec![]);
    let tx = h.fake.reply();
    assert!(h.send(cx, earth.id, "hi"), "not sent");
    let unreadable = ClientError::Decode {
        path: "/v1/agents/x/chat".to_owned(),
        message: "not an event".to_owned(),
    };
    h.chunk(cx, &tx, Err(LinkError::Client(unreadable)));
    assert!(
        matches!(h.notice(cx, earth.id), Some(ChatNotice::Daemon(_))),
        "the stream's failure is not said"
    );
    assert_eq!(h.reads_of(earth.id), [0, 0]);
}

#[gpui_kit::test]
fn an_error_chunk_is_said_under_the_chat(cx: &mut TestAppContext) {
    let earth = agent("Earth");
    let h = reading(cx, &earth, vec![]);
    let tx = h.fake.reply();
    assert!(h.send(cx, earth.id, "hi"), "not sent");
    h.chunk(cx, &tx, Ok(ReplyChunk::Error(STOPPED.to_owned())));
    assert_eq!(
        h.notice(cx, earth.id),
        Some(ChatNotice::Daemon(STOPPED.to_owned()))
    );
    assert_eq!(
        h.notice(cx, earth.id).map(|n| n.text()).as_deref(),
        Some(STOPPED)
    );
}

#[gpui_kit::test]
fn a_reconnect_with_a_turn_open_draws_its_reply(cx: &mut TestAppContext) {
    let earth = agent("Earth");
    let h = reading(cx, &earth, vec![]);
    let tx = h.fake.reply();
    assert!(h.send(cx, earth.id, "hi"), "not sent");
    h.text(cx, &tx, "Hi");
    h.lose(cx);
    h.chunk(cx, &tx, Err(lost()));
    assert_eq!(h.reads_of(earth.id), [0], "a read while not connected");
    h.fake.store(
        earth.id,
        vec![
            message(earth.id, 1, Role::User, "hi"),
            message(earth.id, 2, Role::Assistant, "Hi"),
        ],
    );
    h.come_back(cx);
    assert_eq!(h.reads_of(earth.id), [0, 0]);
    assert_eq!(h.items(cx, earth.id), [mine(1, "hi"), reply(2, "Hi")]);
    assert_eq!(h.turns_ended(), 1);
}

#[gpui_kit::test]
fn a_reply_streams_into_its_own_chat_while_another_tab_shows(cx: &mut TestAppContext) {
    let (earth, mercury) = (agent("Earth"), agent("Mercury"));
    let fake = FakeChat::new();
    fake.store(
        mercury.id,
        vec![message(mercury.id, 1, Role::User, "hello")],
    );
    let h = open(cx, &[earth.clone(), mercury.clone()], fake);
    h.open_tab(cx, earth.id);
    h.open_tab(cx, mercury.id);
    let tx = h.fake.reply();
    assert!(h.send(cx, earth.id, "hi"), "not sent");
    h.text(cx, &tx, "Hi");
    assert!(
        h.items(cx, earth.id).contains(&Row::Live("Hi".to_owned())),
        "the reply is not drawn in its own chat"
    );
    assert_eq!(h.items(cx, mercury.id), [mine(1, "hello")]);
}

#[gpui_kit::test]
fn closing_a_tab_mid_reply_drops_its_reader_only(cx: &mut TestAppContext) {
    let earth = agent("Earth");
    let h = reading(cx, &earth, vec![]);
    let tx = h.fake.reply();
    assert!(h.send(cx, earth.id, "hi"), "not sent");
    h.text(cx, &tx, "Hi");
    assert!(!tx.is_closed(), "the reply is not read");
    h.close_tab(cx, earth.id);
    assert!(tx.is_closed(), "the reply is still read");
    assert!(h.closes.0.borrow().is_empty(), "the agent was closed");
}

#[gpui_kit::test]
fn a_send_that_is_not_allowed_sends_nothing(cx: &mut TestAppContext) {
    let earth = Agent {
        state: AgentState::Working,
        ..agent("Earth")
    };
    let venus = agent("Venus");
    let fake = FakeChat::new();
    let h = open(cx, &[earth.clone(), venus.clone()], fake);
    h.open_tab(cx, earth.id);
    h.open_tab(cx, venus.id);
    // One answer for each, so a send let through is seen below.
    let _venus = h.fake.reply();
    let _earth = h.fake.reply();
    assert!(h.send(cx, venus.id, "hi"), "an idle agent took nothing");
    assert!(
        !h.send(cx, earth.id, "hi"),
        "a working agent took a message"
    );
    assert_eq!(h.fake.sent(), [(venus.id, "hi".to_owned())]);
}

#[gpui_kit::test]
fn a_dead_agent_takes_a_message(cx: &mut TestAppContext) {
    let earth = Agent {
        state: AgentState::Dead,
        ..agent("Earth")
    };
    let h = reading(cx, &earth, vec![]);
    let _tx = h.fake.reply();
    assert!(h.send(cx, earth.id, "hi"), "a dead agent took nothing");
}

#[gpui_kit::test]
fn no_send_before_the_first_read_answers(cx: &mut TestAppContext) {
    let earth = agent("Earth");
    let fake = FakeChat::new();
    fake.pause_reads();
    let h = open(cx, std::slice::from_ref(&earth), fake);
    h.open_tab(cx, earth.id);
    // An answer waits, so a send let through is seen by the assertion.
    let _tx = h.fake.reply();
    assert!(!h.read(cx, |c| c.ready(earth.id)), "ready before a read");
    assert!(!h.send(cx, earth.id, "hi"), "sent before a read");
    h.fake.release_reads();
    frame(cx, h.window);
    assert!(h.read(cx, |c| c.ready(earth.id)), "not ready after a read");
    assert!(h.send(cx, earth.id, "hi"), "not sent after a read");
}

#[gpui_kit::test]
fn an_unanswered_send_the_daemon_took_keeps_the_message(cx: &mut TestAppContext) {
    let earth = agent("Earth");
    let h = reading(cx, &earth, vec![]);
    let later = h.fake.later();
    assert!(h.send(cx, earth.id, "hi"), "not sent");
    h.fake
        .store(earth.id, vec![message(earth.id, 1, Role::User, "hi")]);
    answer(cx, &h, later, Err(timeout()));
    assert_eq!(h.gave_back(), 0, "the text was given back");
    assert_eq!(h.items(cx, earth.id), [mine(1, "hi")]);
    assert_eq!(h.notice(cx, earth.id), Some(ChatNotice::NoAnswer));
}

#[gpui_kit::test]
fn a_timeout_whose_read_fails_is_settled_by_a_later_read(cx: &mut TestAppContext) {
    let (earth, mercury) = (agent("Earth"), agent("Mercury"));
    let h = open(cx, &[earth.clone(), mercury.clone()], FakeChat::new());
    h.open_tab(cx, earth.id);
    let later = h.fake.later();
    assert!(h.send(cx, earth.id, "hi"), "not sent");
    h.fake
        .store(earth.id, vec![message(earth.id, 1, Role::User, "hi")]);
    h.fake.fail_reads(Some(lost()));
    answer(cx, &h, later, Err(timeout()));
    assert_eq!(h.notice(cx, earth.id), Some(ChatNotice::NoAnswer));
    assert_eq!(h.items(cx, earth.id), [Row::Mine(None, "hi".to_owned())]);
    assert!(
        !h.send(cx, earth.id, "again"),
        "sent while the turn settles"
    );
    assert_eq!(h.gave_back(), 0, "the text was given back");
    h.fake.fail_reads(None);
    h.open_tab(cx, mercury.id);
    h.open_tab(cx, earth.id);
    assert_eq!(h.gave_back(), 0, "the text was given back");
    assert_eq!(h.turns_ended(), 1, "the turn did not end");
    assert_eq!(h.items(cx, earth.id), [mine(1, "hi")]);
    let _tx = h.fake.reply();
    assert!(h.send(cx, earth.id, "again"), "not sent after the turn");
}

#[gpui_kit::test]
fn an_unanswered_send_the_daemon_did_not_take_gives_the_text_back(cx: &mut TestAppContext) {
    let earth = agent("Earth");
    let h = reading(cx, &earth, vec![]);
    let later = h.fake.later();
    assert!(h.send(cx, earth.id, "hi"), "not sent");
    answer(cx, &h, later, Err(timeout()));
    let given: Vec<ChatsEvent> = h
        .events()
        .into_iter()
        .filter(|e| matches!(e, ChatsEvent::GaveBack { .. }))
        .collect();
    assert_eq!(
        given,
        [ChatsEvent::GaveBack {
            agent: earth.id,
            text: "hi".to_owned()
        }]
    );
    assert_eq!(h.items(cx, earth.id), Vec::<Row>::new());
}

#[gpui_kit::test]
fn a_draft_is_kept_once_and_added_to(cx: &mut TestAppContext) {
    let earth = agent("Earth");
    let h = open(cx, std::slice::from_ref(&earth), FakeChat::new());
    h.keep_draft(cx, earth.id, "half");
    h.keep_draft(cx, earth.id, "more");
    assert_eq!(h.take_draft(cx, earth.id).as_deref(), Some("half\nmore"));
    assert_eq!(h.take_draft(cx, earth.id), None);
}

/// The draft `earth`'s tab leaves when it closes during a send of "hi" that
/// `during` holds in some state.
fn draft_after_closing(
    cx: &mut TestAppContext,
    during: impl FnOnce(&mut TestAppContext, &Chats, AgentId),
) -> Option<String> {
    let earth = agent("Earth");
    let h = reading(cx, &earth, vec![]);
    during(cx, &h, earth.id);
    h.close_tab(cx, earth.id);
    h.take_draft(cx, earth.id)
}

#[gpui_kit::test]
fn a_tab_closed_during_an_unanswered_send_keeps_its_text(cx: &mut TestAppContext) {
    let held = Rc::new(RefCell::new(Vec::new()));
    let kept = held.clone();
    let unanswered = draft_after_closing(cx, move |cx, h, earth| {
        kept.borrow_mut().push(h.fake.later());
        assert!(h.send(cx, earth, "hi"), "not sent");
    });
    assert_eq!(unanswered.as_deref(), Some("hi"), "a send never answered");
    let timed_out = draft_after_closing(cx, |cx, h, earth| {
        let later = h.fake.later();
        assert!(h.send(cx, earth, "hi"), "not sent");
        h.fake.pause_reads();
        answer(cx, h, later, Err(timeout()));
    });
    assert_eq!(timed_out.as_deref(), Some("hi"), "a send that timed out");
    // The reply stays open past the close.
    let streams = Rc::new(RefCell::new(Vec::new()));
    let open_stream = streams.clone();
    let opened = draft_after_closing(cx, move |cx, h, earth| {
        open_stream.borrow_mut().push(h.fake.reply());
        assert!(h.send(cx, earth, "hi"), "not sent");
    });
    assert_eq!(opened, None, "a send whose reply opened");
    let kept = held.clone();
    let seen = draft_after_closing(cx, move |cx, h, earth| {
        kept.borrow_mut().push(h.fake.later());
        assert!(h.send(cx, earth, "hi"), "not sent");
        h.append(cx, message(earth, 1, Role::User, "hi"));
    });
    assert_eq!(seen, None, "a send whose message was seen stored");
}

#[gpui_kit::test]
fn closing_a_tab_keeps_the_unsettled_text_then_the_box(cx: &mut TestAppContext) {
    let earth = agent("Earth");
    let h = reading(cx, &earth, vec![]);
    let _later = h.fake.later();
    assert!(h.send(cx, earth.id, "hi"), "not sent");
    let chats = h.chats(cx);
    chats.update(cx, |chats, cx| {
        chats.close_tab(earth.id, "more".to_owned(), cx);
    });
    assert!(
        h.read(cx, |c| c.transcript(earth.id).is_none()),
        "the chat is kept"
    );
    assert_eq!(h.take_draft(cx, earth.id).as_deref(), Some("hi\nmore"));
}

#[gpui_kit::test]
fn a_closed_agent_s_draft_is_gone(cx: &mut TestAppContext) {
    let (earth, mercury) = (agent("Earth"), agent("Mercury"));
    let h = open(cx, &[earth.clone(), mercury.clone()], FakeChat::new());
    h.keep_draft(cx, earth.id, "half");
    h.keep_draft(cx, mercury.id, "kept");
    h.event(cx, EventKind::AgentClosed { agent_id: earth.id });
    assert_eq!(h.take_draft(cx, earth.id), None, "a closed agent's draft");
    assert_eq!(h.take_draft(cx, mercury.id).as_deref(), Some("kept"));

    let earth = agent("Earth");
    let h = reading(cx, &earth, vec![]);
    let _later = h.fake.later();
    assert!(h.send(cx, earth.id, "hi"), "not sent");
    h.event(cx, EventKind::AgentClosed { agent_id: earth.id });
    assert_eq!(
        h.take_draft(cx, earth.id),
        None,
        "the unanswered send of a closed agent"
    );
}

/// A shell with `earth`'s tab open, its first read held until the test
/// releases it; the read answers `stored`.
fn first_read_held(cx: &mut TestAppContext, earth: &Agent, stored: Vec<ChatMessage>) -> Chats {
    let fake = FakeChat::new();
    fake.store(earth.id, stored);
    fake.pause_reads();
    let h = open(cx, std::slice::from_ref(earth), fake);
    h.open_tab(cx, earth.id);
    h
}

/// The mode of the person's last message `agent`'s chat holds.
fn last_user_mode(h: &Chats, cx: &mut TestAppContext, agent: AgentId) -> Option<TurnMode> {
    h.read(cx, |chats| {
        chats.transcript(agent).and_then(Transcript::last_user_mode)
    })
}

#[gpui_kit::test]
fn the_mode_sent_is_the_one_the_composer_shows(cx: &mut TestAppContext) {
    let earth = agent("Earth");
    let h = first_read_held(
        cx,
        &earth,
        vec![
            message_as(earth.id, 1, "plan it", TurnMode::Plan),
            message(earth.id, 2, Role::Assistant, "A plan"),
        ],
    );
    assert_eq!(
        h.mode(cx, &earth, &TurnMode::ALL),
        TurnMode::Ask,
        "before the first read answers"
    );
    h.fake.release_reads();
    frame(cx, h.window);
    let shown = h.mode(cx, &earth, &TurnMode::ALL);
    assert_eq!(shown, TurnMode::Plan, "the last mode sent");
    let _tx = h.fake.reply();
    assert!(h.send_as(cx, earth.id, "go on", shown), "not sent");
    assert_eq!(h.fake.sent(), [(earth.id, "go on".to_owned())]);
    assert_eq!(h.fake.sent_modes(), [TurnMode::Plan]);
}

#[gpui_kit::test]
fn a_choice_is_never_replaced_by_the_opening_mode(cx: &mut TestAppContext) {
    let earth = agent("Earth");
    let h = first_read_held(
        cx,
        &earth,
        vec![message_as(earth.id, 1, "plan it", TurnMode::Plan)],
    );
    h.set_mode(cx, earth.id, TurnMode::Agent);
    h.fake.release_reads();
    frame(cx, h.window);
    assert_eq!(
        last_user_mode(&h, cx, earth.id),
        Some(TurnMode::Plan),
        "the read brought the Plan message"
    );
    assert_eq!(h.mode(cx, &earth, &TurnMode::ALL), TurnMode::Agent);
    // A choice the agent is not offered gives way to the opening.
    h.set_mode(cx, earth.id, TurnMode::Plan);
    assert_eq!(h.mode(cx, &earth, &[TurnMode::Agent]), TurnMode::Agent);
    assert_eq!(
        h.mode(cx, &earth, &TurnMode::ALL),
        TurnMode::Plan,
        "the choice is still kept"
    );
}

#[gpui_kit::test]
fn a_choice_for_an_agent_not_held_is_not_kept(cx: &mut TestAppContext) {
    let earth = agent("Earth");
    let h = reading(cx, &earth, vec![]);
    let mars = agent("Mars");
    h.set_mode(cx, mars.id, TurnMode::Plan);
    assert_eq!(h.mode(cx, &mars, &TurnMode::ALL), TurnMode::Ask);
    h.set_mode(cx, earth.id, TurnMode::Plan);
    assert_eq!(
        h.mode(cx, &earth, &TurnMode::ALL),
        TurnMode::Plan,
        "a held agent's choice is kept"
    );
}

#[gpui_kit::test]
fn a_choice_outlives_the_tab(cx: &mut TestAppContext) {
    let earth = agent("Earth");
    let h = reading(cx, &earth, vec![]);
    h.set_mode(cx, earth.id, TurnMode::Plan);
    h.close_tab(cx, earth.id);
    assert!(
        h.read(cx, |chats| chats.transcript(earth.id).is_none()),
        "the chat is kept"
    );
    h.open_tab(cx, earth.id);
    assert_eq!(h.mode(cx, &earth, &TurnMode::ALL), TurnMode::Plan);
}

#[gpui_kit::test]
fn a_closed_agent_s_choice_is_dropped(cx: &mut TestAppContext) {
    let earth = agent("Earth");
    let h = reading(cx, &earth, vec![]);
    h.set_mode(cx, earth.id, TurnMode::Plan);
    assert_eq!(
        h.mode(cx, &earth, &TurnMode::ALL),
        TurnMode::Plan,
        "chosen before the agent left"
    );
    h.event(cx, EventKind::AgentClosed { agent_id: earth.id });
    h.event(cx, EventKind::AgentCreated(earth.clone()));
    let back = h.shell.read_with(cx, |shell, cx| {
        shell.services().agents.read(cx).has_agent(earth.id)
    });
    assert!(back, "the agent is back");
    assert_eq!(h.mode(cx, &earth, &TurnMode::ALL), TurnMode::Ask);
}

#[gpui_kit::test]
fn go_ahead_sends_its_sentence_as_agent(cx: &mut TestAppContext) {
    let earth = agent("Earth");
    let h = reading(cx, &earth, vec![]);
    h.set_mode(cx, earth.id, TurnMode::Plan);
    type_into(cx, h.window, COMPOSER_INPUT_ID, "half a thought");
    assert_eq!(
        h.box_text(cx, earth.id),
        "half a thought",
        "the draft typed"
    );
    let _tx = h.fake.reply();
    assert!(h.go_ahead(cx, earth.id), "not sent");
    assert_eq!(GO_AHEAD_TEXT, "Go ahead with the plan.");
    assert_eq!(h.fake.sent(), [(earth.id, GO_AHEAD_TEXT.to_owned())]);
    assert_eq!(h.fake.sent_modes(), [TurnMode::Agent]);
    assert_eq!(h.mode(cx, &earth, &TurnMode::ALL), TurnMode::Agent);
    assert_eq!(
        h.box_text(cx, earth.id),
        "half a thought",
        "the draft left in the box"
    );
    // While that send's reply is open, a second press changes nothing.
    h.set_mode(cx, earth.id, TurnMode::Plan);
    assert!(!h.go_ahead(cx, earth.id), "sent while a send is busy");
    assert_eq!(h.fake.sent().len(), 1, "a second message sent");
    assert_eq!(
        h.mode(cx, &earth, &TurnMode::ALL),
        TurnMode::Plan,
        "the choice changed by a press that sent nothing"
    );
}

/// A refusal of the daemon's with its own sentence, made up.
fn not_runnable() -> LinkError {
    LinkError::Client(ClientError::Api {
        status: 409,
        code: "program_unavailable".to_owned(),
        message: NOT_RUNNABLE.to_owned(),
    })
}

/// The sentence of [`not_runnable`].
const NOT_RUNNABLE: &str = "This daemon cannot run Claude Code yet.";

#[gpui_kit::test]
fn a_refused_go_ahead_leaves_the_box_and_the_choice_as_they_were(cx: &mut TestAppContext) {
    let earth = agent("Earth");
    let h = reading(cx, &earth, vec![]);
    h.set_mode(cx, earth.id, TurnMode::Plan);
    type_into(cx, h.window, COMPOSER_INPUT_ID, "half a thought");
    h.fake.refuse(not_runnable());
    assert!(h.go_ahead(cx, earth.id), "not sent");
    assert_eq!(h.fake.sent(), [(earth.id, GO_AHEAD_TEXT.to_owned())]);
    assert_eq!(
        h.notice(cx, earth.id),
        Some(ChatNotice::Daemon(NOT_RUNNABLE.to_owned()))
    );
    assert_eq!(h.box_text(cx, earth.id), "half a thought");
    assert_eq!(h.gave_back(), 0, "nothing went back to the box");
    assert_eq!(h.items(cx, earth.id), Vec::new(), "no trace of the turn");
    assert_eq!(
        h.mode(cx, &earth, &TurnMode::ALL),
        TurnMode::Plan,
        "the choice changed by a go-ahead the daemon refused"
    );

    // A message the person sends next, and the daemon takes, leaves it too.
    let _tx = h.fake.reply();
    assert!(h.send(cx, earth.id, "more"), "not sent");
    assert_eq!(
        h.mode(cx, &earth, &TurnMode::ALL),
        TurnMode::Plan,
        "the choice changed by a message the person sent"
    );
}

#[gpui_kit::test]
fn a_tab_closed_during_an_unanswered_go_ahead_keeps_the_box_and_the_choice(
    cx: &mut TestAppContext,
) {
    let earth = agent("Earth");
    let h = reading(cx, &earth, vec![]);
    h.set_mode(cx, earth.id, TurnMode::Plan);
    type_into(cx, h.window, COMPOSER_INPUT_ID, "half a thought");
    let _later = h.fake.later();
    assert!(h.go_ahead(cx, earth.id), "not sent");
    h.close_tab(cx, earth.id);
    assert_eq!(
        h.take_draft(cx, earth.id),
        Some("half a thought".to_owned()),
        "the draft is the box's text alone"
    );
    assert_eq!(h.mode(cx, &earth, &TurnMode::ALL), TurnMode::Plan);
}

#[gpui_kit::test]
fn an_unanswered_go_ahead_is_settled_by_what_the_read_found(cx: &mut TestAppContext) {
    // Not taken: the box and the choice stay as they were.
    let earth = agent("Earth");
    let h = reading(cx, &earth, vec![]);
    h.set_mode(cx, earth.id, TurnMode::Plan);
    type_into(cx, h.window, COMPOSER_INPUT_ID, "half a thought");
    let later = h.fake.later();
    assert!(h.go_ahead(cx, earth.id), "not sent");
    answer(cx, &h, later, Err(timeout()));
    assert!(
        h.events()
            .contains(&ChatsEvent::Dropped { agent: earth.id }),
        "the turn was not dropped"
    );
    assert_eq!(h.gave_back(), 0, "the go-ahead went back to the box");
    assert_eq!(h.box_text(cx, earth.id), "half a thought");
    assert_eq!(h.items(cx, earth.id), Vec::<Row>::new());
    assert_eq!(h.mode(cx, &earth, &TurnMode::ALL), TurnMode::Plan);

    // Taken: the choice becomes Agent.
    let later = h.fake.later();
    assert!(h.go_ahead(cx, earth.id), "not sent the second time");
    h.fake.store(
        earth.id,
        vec![message(earth.id, 1, Role::User, GO_AHEAD_TEXT)],
    );
    answer(cx, &h, later, Err(timeout()));
    assert_eq!(h.items(cx, earth.id), [mine(1, GO_AHEAD_TEXT)]);
    assert_eq!(h.mode(cx, &earth, &TurnMode::ALL), TurnMode::Agent);
}

#[gpui_kit::test]
fn a_choice_made_while_a_go_ahead_waits_is_kept_when_the_daemon_takes_it(cx: &mut TestAppContext) {
    let earth = agent("Earth");
    let h = reading(cx, &earth, vec![]);
    let later = h.fake.later();
    assert!(h.go_ahead(cx, earth.id), "not sent");
    h.set_mode(cx, earth.id, TurnMode::Plan);
    let (_tx, rx) = mpsc::unbounded();
    answer(cx, &h, later, Ok(rx.boxed_local()));
    assert_eq!(h.fake.sent_modes(), [TurnMode::Agent]);
    assert_eq!(
        h.mode(cx, &earth, &TurnMode::ALL),
        TurnMode::Plan,
        "the go-ahead replaced the choice made after it"
    );
}

#[gpui_kit::test]
fn a_dropped_go_ahead_leaves_no_sent_text_in_the_chat_view(cx: &mut TestAppContext) {
    let earth = agent("Earth");
    let h = reading(cx, &earth, vec![]);
    let later = h.fake.later();
    assert!(h.go_ahead(cx, earth.id), "not sent");
    assert!(
        h.has_pending(cx, earth.id),
        "the go-ahead's text has no state"
    );
    answer(cx, &h, later, Err(timeout()));
    assert!(
        h.events()
            .contains(&ChatsEvent::Dropped { agent: earth.id }),
        "the turn was not dropped"
    );
    assert!(
        !h.has_pending(cx, earth.id),
        "the dropped go-ahead's text is still held"
    );
}
