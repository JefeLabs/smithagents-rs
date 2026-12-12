//! The chat view in the center tab ([`ChatView`]) on a headless shell, with
//! [`FakeChat`] standing in for the daemon's chat: its header, its rows, the
//! live reply and its swap for the stored one, the mark under the person's
//! Ask and Plan messages, the status sentence and what its text may open or
//! fetch. Tabs open as `tests/chats_state.rs` opens them, on a recording host
//! with a fake connection seam, on a model seeded connected. No daemon, no
//! real window.
//!
//! A frame-by-frame check runs the tasks one at a time and draws a frame
//! after each. Only the test of the swap's one-second bound moves the clock,
//! so in every other test no timer fires.
//!
//! Kit names are imported one by one: with `test-support` on, a glob import
//! would bring in GPUI's `test` attribute and shadow the built-in `#[test]`.

mod common;

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use chrono::Utc;
use common::chat::{message, message_as, FakeChat};
use common::steps::{drawn, frame, label_of, with_window};
use common::ui::{agent, dark_native, fake_connection, open_shell_options, painted_at};
use futures::channel::mpsc::UnboundedSender;
use gpui_kit::base::Root;
use gpui_kit::component::text::TextViewState;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    point, px, App, Background, Entity, Subscription, TestAppContext, Window, WindowHandle,
};
use smithagents_app::chat_vm::{status_sentence, WORKING};
use smithagents_app::link::LinkError;
use smithagents_app::model::{Action, Connection, ShellModel};
use smithagents_app::shell::{Shell, ShellOptions};
use smithagents_app::shell_state::{ChatsEvent, ChatsState};
use smithagents_app::tabs::SharedHost;
use smithagents_app::theme_adapter::srgb_to_hsla;
use smithagents_app::views::center::{CONTENT_ID, EMPTY_HINT_ID};
use smithagents_app::views::chat::{
    message_row_id, mode_mark_id, ChatView, CHAT_DETAIL_ID, CHAT_EMPTY_FIRST_ID,
    CHAT_EMPTY_SECOND_ID, CHAT_ID, CHAT_LIVE_ID, CHAT_STATUS_ID, CHAT_TITLE_ID, CHAT_WORKING_ID,
};
use smithagents_center_host::{CenterTabHost, RecordingHost};
use smithagents_client::ReplyChunk;
use smithagents_core::agent::{Agent, AgentState, ChatMessage, Effort, Role, TurnMode};
use smithagents_core::event::{Event, EventKind};
use smithagents_core::ids::AgentId;
use smithagents_core::intent::{AgentDefaults, ProgramDefaults};
use smithagents_theme::regions::Part;

/// A reply's chunks, as the test sends them.
type Reply = UnboundedSender<Result<ReplyChunk, LinkError>>;

/// A shell with the fake chat, and every event its chats domain emitted.
struct Chat {
    window: WindowHandle<Root>,
    shell: Entity<Shell>,
    fake: Rc<FakeChat>,
    events: Rc<RefCell<Vec<ChatsEvent>>>,
    _events: Subscription,
    /// The last event's `seq`: each event the test sends comes after it.
    seq: Cell<u64>,
}

/// Opens the shell on a model seeded connected with `agents`, and draws a
/// frame.
fn open(cx: &mut TestAppContext, agents: &[Agent], fake: Rc<FakeChat>) -> Chat {
    let mut model = ShellModel::new();
    model.apply(Action::Snapshot {
        agents: agents.to_vec(),
        repos: vec![],
        latest_seq: 1,
    });
    model.apply(Action::ConnectionChanged(Connection::Connected));
    let host = SharedHost::new(RecordingHost::default());
    let options = ShellOptions {
        model,
        tab_host: Some(Box::new(move |_: &mut gpui_kit::App| {
            Box::new(host) as Box<dyn CenterTabHost>
        })),
        connection_info: Some(fake_connection()),
        chat_commands: Some(fake.clone()),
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
    Chat {
        window,
        shell,
        fake,
        events,
        _events: subscription,
        seq: Cell::new(1),
    }
}

/// A shell with `earth`'s tab open, its first read answered from `stored`.
fn reading(cx: &mut TestAppContext, earth: &Agent, stored: Vec<ChatMessage>) -> Chat {
    let fake = FakeChat::new();
    fake.store(earth.id, stored);
    let h = open(cx, std::slice::from_ref(earth), fake);
    h.open_tab(cx, earth.id);
    h
}

impl Chat {
    fn chats(&self, cx: &mut TestAppContext) -> Entity<ChatsState> {
        self.shell
            .read_with(cx, |shell, _| shell.services().chats.clone())
    }

    /// Dispatches `action` and lets what it started run, with no frame.
    fn dispatch(&self, cx: &mut TestAppContext, action: Action) {
        let state = self.shell.read_with(cx, |shell, _| shell.state().clone());
        state.update(cx, |state, cx| state.dispatch(action, cx));
    }

    fn act(&self, cx: &mut TestAppContext, action: Action) {
        self.dispatch(cx, action);
        frame(cx, self.window);
    }

    fn open_tab(&self, cx: &mut TestAppContext, id: AgentId) {
        self.act(cx, Action::OpenTab(id));
    }

    /// The action of an event of `kind`, after every event before it.
    fn event(&self, kind: EventKind) -> Action {
        let seq = self.seq.get() + 1;
        self.seq.set(seq);
        Action::Event(Event {
            seq,
            at: Utc::now(),
            kind,
        })
    }

    fn append(&self, cx: &mut TestAppContext, message: ChatMessage) {
        let action = self.event(EventKind::MessageAppended(message));
        self.act(cx, action);
    }

    /// `agent` in `state`, as the daemon tells it.
    fn set_state(&self, cx: &mut TestAppContext, agent: &Agent, state: AgentState) {
        let mut updated = agent.clone();
        updated.state = state;
        let action = self.event(EventKind::AgentUpdated(updated));
        self.act(cx, action);
    }

    /// Sends `text` with no frame after it.
    fn send_now(&self, cx: &mut TestAppContext, agent: AgentId, text: &str) -> bool {
        let chats = self.chats(cx);
        chats.update(cx, |chats, cx| chats.send(agent, text.to_owned(), cx))
    }

    fn send(&self, cx: &mut TestAppContext, agent: AgentId, text: &str) -> bool {
        let sent = self.send_now(cx, agent, text);
        frame(cx, self.window);
        sent
    }

    /// `agent`'s chat view.
    fn view(&self, cx: &mut TestAppContext, agent: AgentId) -> Entity<ChatView> {
        self.shell
            .read_with(cx, |shell, cx| {
                shell.center_panel().read(cx).chat(agent).cloned()
            })
            .unwrap_or_else(|| panic!("the open tab has no chat view"))
    }

    fn live(&self, cx: &mut TestAppContext, agent: AgentId) -> Option<Entity<TextViewState>> {
        let view = self.view(cx, agent);
        view.read_with(cx, |view, _| view.live_state().cloned())
    }

    fn state_of(
        &self,
        cx: &mut TestAppContext,
        agent: AgentId,
        seq: u64,
    ) -> Option<Entity<TextViewState>> {
        let view = self.view(cx, agent);
        view.read_with(cx, |view, _| view.message_state(seq))
    }

    fn states_made(&self, cx: &mut TestAppContext, agent: AgentId) -> usize {
        let view = self.view(cx, agent);
        view.read_with(cx, |view, _| view.text_states_made())
    }

    fn turn_ended(&self) -> bool {
        let events = self.events.borrow();
        events
            .iter()
            .any(|e| matches!(e, ChatsEvent::TurnEnded { .. }))
    }
}

fn text(reply: &Reply, text: &str) {
    let sent = reply.unbounded_send(Ok(ReplyChunk::Text(text.to_owned())));
    assert!(sent.is_ok(), "the reply's stream is still read");
}

fn finish(reply: &Reply) {
    let sent = reply.unbounded_send(Ok(ReplyChunk::Finish));
    assert!(sent.is_ok(), "the reply's stream is still read");
}

/// Whether `state`'s last text has been parsed.
fn parsed(state: &Entity<TextViewState>, cx: &App) -> bool {
    !state.read(cx).rendered_text().source().is_empty()
}

/// The text `state` draws, without the line break the kit ends its last
/// block with.
fn rendered(cx: &mut TestAppContext, state: &Entity<TextViewState>) -> String {
    state.read_with(cx, |state, _| {
        let text = state.rendered_text();
        text.as_str()
            .strip_suffix('\n')
            .unwrap_or(text.as_str())
            .to_owned()
    })
}

/// A text of about 6 KiB: over the 4 KiB a text state parses at once, so its
/// parse lands in the background.
fn six_kib() -> String {
    "lorem ipsum dolor ".repeat(342)
}

/// Runs the tasks one at a time and draws a frame before each and after the
/// last; `check` sees each frame and says when the wait is over.
fn frame_by_frame(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    mut check: impl FnMut(&mut Window, &mut App) -> bool,
) {
    for _ in 0..10_000 {
        if with_window(cx, window, &mut check) {
            return;
        }
        assert!(
            cx.executor().tick(),
            "the tasks ran out before the wait ended"
        );
    }
    panic!("the wait never ended");
}

#[gpui_kit::test]
fn an_open_tab_draws_its_chat_in_the_center_content(cx: &mut TestAppContext) {
    let earth = agent("Earth");
    let h = reading(cx, &earth, vec![]);
    with_window(cx, h.window, |window, _| {
        let content = window.find(CONTENT_ID).bounds();
        let chat = window.try_find(CHAT_ID).map(|chat| chat.bounds());
        assert!(chat.is_some(), "the open tab's chat is drawn");
        let chat = chat.unwrap_or(content);
        assert!(chat.size.height > px(0.), "the chat takes room");
        assert!(
            chat.origin.x >= content.origin.x
                && chat.origin.y >= content.origin.y
                && chat.right() <= content.right()
                && chat.bottom() <= content.bottom(),
            "the chat ({chat:?}) lies inside the content area ({content:?})"
        );
    });
    assert!(!drawn(cx, h.window, EMPTY_HINT_ID), "no hint over a chat");
}

#[gpui_kit::test]
fn the_header_names_the_agent_its_program_and_the_defaults(cx: &mut TestAppContext) {
    let earth = agent("Earth");
    let h = reading(cx, &earth, vec![]);
    assert_eq!(
        label_of(cx, h.window, CHAT_TITLE_ID).as_deref(),
        Some("Earth")
    );
    assert_eq!(
        label_of(cx, h.window, CHAT_DETAIL_ID).as_deref(),
        Some("Claude Code")
    );

    let mut defaults = AgentDefaults::default();
    defaults.programs.claude_code = ProgramDefaults {
        model: Some("opus".to_owned()),
        effort: Some(Effort::High),
    };
    h.act(cx, Action::AgentDefaultsLoaded(defaults));
    assert_eq!(
        label_of(cx, h.window, CHAT_DETAIL_ID).as_deref(),
        Some("Claude Code · opus · thinking high")
    );
}

#[gpui_kit::test]
fn the_empty_chat_says_who_and_which_session(cx: &mut TestAppContext) {
    let earth = agent("Earth");
    let mut mercury = agent("Mercury");
    mercury.harness_session_id = Some("0123456789abcdef".to_owned());
    let h = open(cx, &[earth.clone(), mercury.clone()], FakeChat::new());

    h.open_tab(cx, earth.id);
    assert_eq!(
        label_of(cx, h.window, CHAT_EMPTY_FIRST_ID).as_deref(),
        Some("Say something to Earth.")
    );
    assert_eq!(
        label_of(cx, h.window, CHAT_EMPTY_SECOND_ID).as_deref(),
        Some("Its first message starts a session.")
    );

    h.open_tab(cx, mercury.id);
    assert_eq!(
        label_of(cx, h.window, CHAT_EMPTY_FIRST_ID).as_deref(),
        Some("Say something to Mercury.")
    );
    assert_eq!(
        label_of(cx, h.window, CHAT_EMPTY_SECOND_ID).as_deref(),
        Some("This chat is session 01234567; every message resumes it.")
    );
}

#[gpui_kit::test]
fn the_empty_chat_s_lines_wait_for_the_first_read(cx: &mut TestAppContext) {
    let earth = agent("Earth");
    let fake = FakeChat::new();
    fake.pause_reads();
    let h = open(cx, std::slice::from_ref(&earth), fake);
    h.open_tab(cx, earth.id);
    assert!(drawn(cx, h.window, CHAT_ID), "the chat is drawn");
    assert!(
        !drawn(cx, h.window, CHAT_EMPTY_FIRST_ID) && !drawn(cx, h.window, CHAT_EMPTY_SECOND_ID),
        "a chat whose first read has not answered says nothing of being empty"
    );

    h.fake.release_reads();
    frame(cx, h.window);
    assert!(
        drawn(cx, h.window, CHAT_EMPTY_FIRST_ID) && drawn(cx, h.window, CHAT_EMPTY_SECOND_ID),
        "the read showed the chat empty"
    );
}

#[gpui_kit::test]
fn each_stored_message_is_a_row_in_seq_order(cx: &mut TestAppContext) {
    let earth = agent("Earth");
    let stored = vec![
        message(earth.id, 1, Role::User, "first"),
        message(earth.id, 2, Role::Tool, "a tool's output"),
        message(earth.id, 3, Role::Assistant, "third"),
    ];
    let h = reading(cx, &earth, stored);
    with_window(cx, h.window, |window, _| {
        let first = window.try_find(message_row_id(1)).map(|row| row.bounds());
        let third = window.try_find(message_row_id(3)).map(|row| row.bounds());
        assert!(first.is_some() && third.is_some(), "rows 1 and 3 are drawn");
        if let (Some(first), Some(third)) = (first, third) {
            assert!(first.origin.y < third.origin.y, "row 1 is above row 3");
        }
        assert!(
            window.try_find(message_row_id(2)).is_none(),
            "a tool message has no row"
        );
    });
    let first = h.state_of(cx, earth.id, 1);
    assert!(first.is_some(), "row 1 has a text state");
    if let Some(first) = first {
        assert_eq!(rendered(cx, &first), "first");
    }
}

#[gpui_kit::test]
fn a_message_appended_draws_a_row(cx: &mut TestAppContext) {
    let earth = agent("Earth");
    let h = reading(cx, &earth, vec![message(earth.id, 1, Role::User, "first")]);
    assert!(!drawn(cx, h.window, message_row_id(2)));

    h.append(cx, message(earth.id, 2, Role::Assistant, "second"));
    assert!(
        drawn(cx, h.window, message_row_id(2)),
        "the appended row is drawn"
    );
}

#[gpui_kit::test]
fn the_live_reply_draws_working_then_its_text(cx: &mut TestAppContext) {
    let earth = agent("Earth");
    let h = reading(cx, &earth, vec![]);
    let reply = h.fake.reply();
    assert!(h.send(cx, earth.id, "hello"));
    assert!(
        drawn(cx, h.window, CHAT_WORKING_ID),
        "Working… is drawn before any text"
    );
    assert_eq!(
        label_of(cx, h.window, CHAT_WORKING_ID).as_deref(),
        Some(WORKING)
    );

    text(&reply, "Hi");
    frame(cx, h.window);
    assert!(
        !drawn(cx, h.window, CHAT_WORKING_ID),
        "the text replaces Working…"
    );
    let live = h.live(cx, earth.id);
    assert!(live.is_some(), "the reply has a live state");
    let Some(live) = live else { return };
    assert_eq!(rendered(cx, &live), "Hi");

    text(&reply, " there");
    frame(cx, h.window);
    let again = h.live(cx, earth.id);
    assert_eq!(
        again.as_ref().map(Entity::entity_id),
        Some(live.entity_id()),
        "the text is added to the same state"
    );
    assert_eq!(rendered(cx, &live), "Hi there");
}

#[gpui_kit::test]
fn a_first_chunk_over_four_kib_draws_working_until_it_is_parsed(cx: &mut TestAppContext) {
    let earth = agent("Earth");
    let h = reading(cx, &earth, vec![]);
    let reply = h.fake.reply();
    assert!(h.send(cx, earth.id, "hello"));
    let view = h.view(cx, earth.id);

    text(&reply, &six_kib());
    frame_by_frame(cx, h.window, |window, cx| {
        let working = window.try_find(CHAT_WORKING_ID).is_some();
        let live = view.read(cx).live_state().cloned();
        let ready = live.is_some_and(|live| parsed(&live, cx));
        assert!(
            working || ready,
            "a frame drew neither Working… nor the parsed reply"
        );
        ready
    });
    assert!(
        !drawn(cx, h.window, CHAT_WORKING_ID),
        "the parsed reply replaces Working…"
    );
}

/// A 6 KiB reply streams, and its stored row comes while it is held
/// (`held_first`) or in the read after `Finish`. From `Finish` on, every
/// frame draws the live reply or the row's parsed state, until the row has
/// parsed and the live state is gone; no clock moves, so the parse ends the
/// wait and not the one-second bound.
fn a_held_reply_swaps(cx: &mut TestAppContext, held_first: bool) {
    let earth = agent("Earth");
    let h = reading(cx, &earth, vec![]);
    let reply = h.fake.reply();
    assert!(h.send(cx, earth.id, "hello"));
    let long = six_kib();
    text(&reply, &long);
    frame(cx, h.window);
    let view = h.view(cx, earth.id);

    let mine = message(earth.id, 1, Role::User, "hello");
    let stored = message(earth.id, 2, Role::Assistant, &long);
    h.fake.store(earth.id, vec![mine.clone(), stored.clone()]);
    if held_first {
        let action = h.event(EventKind::MessageAppended(mine));
        h.dispatch(cx, action);
        let action = h.event(EventKind::MessageAppended(stored));
        h.dispatch(cx, action);
    }
    finish(&reply);
    frame_by_frame(cx, h.window, |window, cx| {
        let view = view.read(cx);
        let row = view.message_state(2).is_some_and(|row| parsed(&row, cx));
        assert!(
            window.try_find(CHAT_LIVE_ID).is_some() || row,
            "a frame drew neither the live reply nor the stored one"
        );
        row && view.live_state().is_none()
    });
    assert!(
        drawn(cx, h.window, message_row_id(2)),
        "the stored reply is drawn"
    );
    assert!(!drawn(cx, h.window, CHAT_LIVE_ID), "the live reply is gone");
}

#[gpui_kit::test]
fn a_held_reply_over_four_kib_swaps_with_no_empty_frame_held_before_the_finish(
    cx: &mut TestAppContext,
) {
    a_held_reply_swaps(cx, true);
}

#[gpui_kit::test]
fn a_held_reply_over_four_kib_swaps_with_no_empty_frame_read_after_the_finish(
    cx: &mut TestAppContext,
) {
    a_held_reply_swaps(cx, false);
}

#[gpui_kit::test]
fn a_reply_that_never_counts_as_parsed_gives_way_after_one_second(cx: &mut TestAppContext) {
    let earth = agent("Earth");
    let h = reading(cx, &earth, vec![]);
    let reply = h.fake.reply();
    assert!(h.send(cx, earth.id, "hello"));
    text(&reply, "Hi");
    frame(cx, h.window);
    // A stored reply with no text renders nothing: its source stays empty
    // after its parse, so only the bound ends the wait.
    h.fake.store(
        earth.id,
        vec![
            message(earth.id, 1, Role::User, "hello"),
            message(earth.id, 2, Role::Assistant, ""),
        ],
    );
    finish(&reply);
    cx.run_until_parked();
    assert!(h.turn_ended(), "the read after the finish ended the turn");
    assert!(
        h.live(cx, earth.id).is_some(),
        "the live reply stands in for the stored one"
    );

    cx.executor().advance_clock(Duration::from_millis(999));
    cx.run_until_parked();
    assert!(
        h.live(cx, earth.id).is_some(),
        "the live reply stands in until the second has passed"
    );
    cx.executor().advance_clock(Duration::from_millis(1));
    cx.run_until_parked();
    assert!(h.live(cx, earth.id).is_none(), "the bound ended the wait");
    assert!(
        drawn(cx, h.window, message_row_id(2)),
        "the stored reply is drawn"
    );
    assert!(!drawn(cx, h.window, CHAT_LIVE_ID), "the live reply is gone");
}

#[gpui_kit::test]
fn a_send_during_the_swap_ends_its_wait(cx: &mut TestAppContext) {
    let earth = agent("Earth");
    let h = reading(cx, &earth, vec![]);
    let reply = h.fake.reply();
    assert!(h.send(cx, earth.id, "hello"));
    let long = six_kib();
    text(&reply, &long);
    frame(cx, h.window);
    h.fake.store(
        earth.id,
        vec![
            message(earth.id, 1, Role::User, "hello"),
            message(earth.id, 2, Role::Assistant, &long),
        ],
    );

    // Up to the read that ends the turn, one task at a time and no frame:
    // the stored reply's parse has not landed.
    finish(&reply);
    while !h.turn_ended() {
        assert!(cx.executor().tick(), "the turn never ended");
    }
    assert!(h.live(cx, earth.id).is_some(), "the swap waits");
    let row = h.state_of(cx, earth.id, 2);
    assert!(row.is_some(), "the stored reply has a state");
    let Some(row) = row else { return };
    assert!(!cx.read(|cx| parsed(&row, cx)), "its parse has not landed");

    let next = h.fake.reply();
    assert!(h.send_now(cx, earth.id, "again"));
    assert!(
        h.live(cx, earth.id).is_none(),
        "a new turn ends the wait at once"
    );

    // The new turn's first text comes before the old reply's parse lands:
    // that parse must not end a wait that is no longer there, nor take the
    // new turn's live reply with it.
    text(&next, "Second");
    while h.live(cx, earth.id).is_none() {
        assert!(cx.executor().tick(), "the new turn's text never came");
    }
    assert!(
        !cx.read(|cx| parsed(&row, cx)),
        "the old reply's parse landed before the new turn's text"
    );
    frame(cx, h.window);
    assert!(
        cx.read(|cx| parsed(&row, cx)),
        "the old reply's parse has landed"
    );
    let live = h.live(cx, earth.id);
    assert!(live.is_some(), "the new turn's reply is still live");
    if let Some(live) = live {
        assert_eq!(rendered(cx, &live), "Second");
    }
    assert!(
        drawn(cx, h.window, message_row_id(2)),
        "the old turn's reply is drawn"
    );
}

#[gpui_kit::test]
fn a_sent_text_over_four_kib_never_draws_empty(cx: &mut TestAppContext) {
    let earth = agent("Earth");
    let h = reading(cx, &earth, vec![]);
    let _reply = h.fake.reply();
    let long = six_kib();
    assert!(h.send(cx, earth.id, &long));
    let view = h.view(cx, earth.id);
    let pending = view.read_with(cx, |view, _| view.pending_state().cloned());
    assert!(pending.is_some(), "the sent text has a state");
    let Some(pending) = pending else { return };

    let action = h.event(EventKind::MessageAppended(message(
        earth.id,
        1,
        Role::User,
        &long,
    )));
    h.dispatch(cx, action);
    let shown = |view: &ChatView, cx: &App| {
        view.pending_state().is_some_and(|state| parsed(state, cx))
            || view
                .message_state(1)
                .is_some_and(|state| parsed(&state, cx))
    };
    frame_by_frame(cx, h.window, |_, cx| {
        let view = view.read(cx);
        assert!(shown(view, cx), "a frame drew the sent text empty");
        view.pending_state().is_none()
    });
    // The frame after the claim's.
    with_window(cx, h.window, |_, cx| {
        assert!(shown(view.read(cx), cx), "a frame drew the sent text empty");
    });
    let claimed = view.read_with(cx, |view, _| view.message_state(1));
    assert_eq!(
        claimed.as_ref().map(Entity::entity_id),
        Some(pending.entity_id()),
        "the stored message draws the sent text's state"
    );
}

#[gpui_kit::test]
fn a_tool_message_gets_no_state(cx: &mut TestAppContext) {
    let earth = agent("Earth");
    let h = reading(cx, &earth, vec![]);
    let _reply = h.fake.reply();
    assert!(h.send(cx, earth.id, "hello"));
    h.append(cx, message(earth.id, 1, Role::User, "hello"));
    let made = h.states_made(cx, earth.id);

    h.append(cx, message(earth.id, 2, Role::Tool, "a tool's output"));
    assert!(
        h.state_of(cx, earth.id, 2).is_none(),
        "a tool message has no state"
    );
    assert_eq!(h.states_made(cx, earth.id), made, "none was made for it");

    h.append(cx, message(earth.id, 3, Role::Assistant, "the reply"));
    assert!(
        h.state_of(cx, earth.id, 3).is_some(),
        "a held reply has its state"
    );
    assert_eq!(h.states_made(cx, earth.id), made + 1);
}

#[gpui_kit::test]
fn a_long_transcript_makes_states_only_for_the_rows_laid_out(cx: &mut TestAppContext) {
    let earth = agent("Earth");
    let stored = (1..=2_000)
        .map(|seq| {
            let role = if seq % 2 == 1 {
                Role::User
            } else {
                Role::Assistant
            };
            message(earth.id, seq, role, &format!("message {seq}"))
        })
        .collect();
    let h = reading(cx, &earth, stored);
    frame(cx, h.window);
    frame(cx, h.window);

    assert!(
        h.state_of(cx, earth.id, 2_000).is_some(),
        "the last row is laid out"
    );
    let made = h.states_made(cx, earth.id);
    assert!(made < 100, "{made} text states were made for 2000 rows");
}

#[gpui_kit::test]
fn the_status_sentence_follows_the_agent(cx: &mut TestAppContext) {
    let earth = agent("Earth");
    let h = reading(cx, &earth, vec![]);

    h.set_state(cx, &earth, AgentState::Waiting);
    assert_eq!(
        label_of(cx, h.window, CHAT_STATUS_ID).as_deref(),
        Some("This agent is waiting for input.")
    );
    h.set_state(cx, &earth, AgentState::Dead);
    assert_eq!(
        label_of(cx, h.window, CHAT_STATUS_ID).as_deref(),
        Some("This agent stopped unexpectedly.")
    );
    h.set_state(cx, &earth, AgentState::Done);
    assert_eq!(label_of(cx, h.window, CHAT_STATUS_ID), None);
}

#[gpui_kit::test]
fn the_working_sentence_is_not_drawn_beside_the_chat_s_own_reply(cx: &mut TestAppContext) {
    let earth = agent("Earth");
    let h = reading(cx, &earth, vec![]);
    let reply = h.fake.reply();
    assert!(h.send(cx, earth.id, "hello"));
    h.set_state(cx, &earth, AgentState::Working);
    assert!(
        !drawn(cx, h.window, CHAT_STATUS_ID),
        "no working sentence beside the chat's own reply"
    );

    // The turn ends while the agent still works: the sentence is back.
    finish(&reply);
    frame(cx, h.window);
    assert_eq!(
        label_of(cx, h.window, CHAT_STATUS_ID).as_deref(),
        status_sentence(AgentState::Working)
    );
}

#[gpui_kit::test]
fn a_turn_started_elsewhere_draws_its_messages_as_they_come(cx: &mut TestAppContext) {
    let earth = agent("Earth");
    let h = reading(cx, &earth, vec![message(earth.id, 1, Role::User, "first")]);
    h.set_state(cx, &earth, AgentState::Working);
    assert_eq!(
        label_of(cx, h.window, CHAT_STATUS_ID).as_deref(),
        status_sentence(AgentState::Working)
    );

    h.append(cx, message(earth.id, 2, Role::User, "from elsewhere"));
    assert!(
        drawn(cx, h.window, message_row_id(2)),
        "its message is drawn"
    );
    h.append(cx, message(earth.id, 3, Role::Assistant, "its reply"));
    assert!(drawn(cx, h.window, message_row_id(3)), "its reply is drawn");
}

#[gpui_kit::test]
fn switching_tabs_keeps_each_chat(cx: &mut TestAppContext) {
    let earth = agent("Earth");
    let mercury = agent("Mercury");
    let fake = FakeChat::new();
    fake.store(earth.id, vec![message(earth.id, 1, Role::User, "first")]);
    fake.store(
        mercury.id,
        vec![message(mercury.id, 1, Role::User, "first")],
    );
    let h = open(cx, &[earth.clone(), mercury.clone()], fake);
    h.open_tab(cx, earth.id);
    let before = h.state_of(cx, earth.id, 1);
    assert!(before.is_some(), "Earth's first row has a state");

    h.open_tab(cx, mercury.id);
    h.open_tab(cx, earth.id);
    let after = h.state_of(cx, earth.id, 1);
    assert_eq!(
        after.as_ref().map(Entity::entity_id),
        before.as_ref().map(Entity::entity_id),
        "the row keeps its state"
    );
}

#[gpui_kit::test]
fn chat_text_fetches_no_remote_images(cx: &mut TestAppContext) {
    // Replies are model output, and the person's text may hold anything:
    // neither Markdown's image syntax nor an HTML `<img>` makes the app fetch.
    use gpui_kit::http_client::{FakeHttpClient, Response};
    use std::sync::{Arc, Mutex};
    let requested = Arc::new(Mutex::new(Vec::<String>::new()));
    let seen = requested.clone();
    let client = FakeHttpClient::create(move |request| {
        seen.lock()
            .unwrap_or_else(|e| panic!("the request list: {e}"))
            .push(request.uri().to_string());
        async move { Ok(Response::builder().status(404).body(Default::default())?) }
    });
    cx.update(|cx| cx.set_http_client(client));

    let images = "![x](https://example.invalid/a.png)\n\n\
                  <img src=\"https://example.invalid/b.gif\">\n";
    let earth = agent("Earth");
    let stored = vec![
        message(earth.id, 1, Role::User, images),
        message(earth.id, 2, Role::Assistant, images),
    ];
    let h = reading(cx, &earth, stored);
    for _ in 0..3 {
        frame(cx, h.window);
    }
    assert!(
        drawn(cx, h.window, message_row_id(1)) && drawn(cx, h.window, message_row_id(2)),
        "both rows are drawn"
    );
    let requested = requested
        .lock()
        .unwrap_or_else(|e| panic!("the request list: {e}"))
        .clone();
    assert_eq!(requested, Vec::<String>::new());
}

#[gpui_kit::test]
fn chat_links_open_only_over_http(cx: &mut TestAppContext) {
    // Each reply is just its link, so a click near its row's top-left corner
    // lands on it; the second, which opens, shows that the clicks do.
    let earth = agent("Earth");
    let stored = vec![
        message(earth.id, 1, Role::Assistant, "[f](file:///etc/hosts)"),
        message(
            earth.id,
            2,
            Role::Assistant,
            "[w](https://example.invalid/x)",
        ),
    ];
    let h = reading(cx, &earth, stored);
    let click_row = |cx: &mut TestAppContext, seq: u64| {
        with_window(cx, h.window, |window, cx| {
            window.click_at(message_row_id(seq), point(px(4.), px(8.)), cx);
        });
        frame(cx, h.window);
    };

    click_row(cx, 1);
    assert_eq!(cx.opened_url(), None, "a file link opens nothing");
    click_row(cx, 2);
    assert_eq!(
        cx.opened_url().as_deref(),
        Some("https://example.invalid/x")
    );
}

#[gpui_kit::test]
fn a_streamed_chunk_wakes_the_chat_and_not_the_panes(cx: &mut TestAppContext) {
    let earth = agent("Earth");
    let h = reading(cx, &earth, vec![]);
    let reply = h.fake.reply();
    assert!(h.send(cx, earth.id, "hello"));
    let (agents_pane, intents_pane, settings_pane) = h.shell.read_with(cx, |shell, _| {
        (
            shell.agents_pane().clone(),
            shell.intents_pane().clone(),
            shell.settings_pane().clone(),
        )
    });
    let chat = h.view(cx, earth.id);

    let panes = Rc::new(Cell::new(0usize));
    let chat_wakes = Rc::new(Cell::new(0usize));
    let _subs = cx.update(|cx| {
        let (a, i, s, c) = (
            panes.clone(),
            panes.clone(),
            panes.clone(),
            chat_wakes.clone(),
        );
        vec![
            cx.observe(&agents_pane, move |_, _| a.set(a.get() + 1)),
            cx.observe(&intents_pane, move |_, _| i.set(i.get() + 1)),
            cx.observe(&settings_pane, move |_, _| s.set(s.get() + 1)),
            cx.observe(&chat, move |_, _| c.set(c.get() + 1)),
        ]
    });

    text(&reply, "Hi");
    cx.run_until_parked();
    assert!(chat_wakes.get() > 0, "the chat wakes for its reply");
    assert_eq!(panes.get(), 0, "no pane wakes for a reply's chunk");
}

#[gpui_kit::test]
fn the_persons_message_paints_your_messages_colours(cx: &mut TestAppContext) {
    let earth = agent("Earth");
    let h = reading(cx, &earth, vec![message(earth.id, 1, Role::User, "first")]);
    let native = dark_native();
    let bubble = native.regions.get(Part::MessageBackground).unwrap();
    assert_eq!(bubble, native.colors["muted"], "today's muted bubble");
    let painted = with_window(cx, h.window, |window, _| {
        // The bubble sits at the row's trailing edge; its text is no quad.
        let row = window.find(message_row_id(1)).bounds();
        painted_at(window, point(row.right() - px(4.), row.center().y))
    });
    assert_eq!(painted, Background::from(srgb_to_hsla(bubble)));
}

#[gpui_kit::test]
fn the_person_s_ask_and_plan_messages_are_marked(cx: &mut TestAppContext) {
    let earth = agent("Earth");
    let stored = vec![
        message_as(earth.id, 1, "What does it do?", TurnMode::Ask),
        message(earth.id, 2, Role::Assistant, "It counts."),
        message_as(earth.id, 3, "Count to three.", TurnMode::Agent),
        message(earth.id, 4, Role::Assistant, "Done."),
        message_as(earth.id, 5, "How would you count on?", TurnMode::Plan),
        message(earth.id, 6, Role::Assistant, "Like this."),
    ];
    let h = reading(cx, &earth, stored);
    assert_eq!(
        label_of(cx, h.window, mode_mark_id(1)).as_deref(),
        Some("Ask")
    );
    assert_eq!(
        label_of(cx, h.window, mode_mark_id(5)).as_deref(),
        Some("Plan")
    );
    assert!(
        drawn(cx, h.window, message_row_id(3)),
        "the Agent message is drawn"
    );
    assert!(
        !drawn(cx, h.window, mode_mark_id(3)),
        "the Agent message is marked"
    );
}
