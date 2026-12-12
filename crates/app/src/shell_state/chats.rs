//! The chats domain: one chat for each open agent tab.
//!
//! [`ChatsState`] keeps a session for each agent whose tab is open: its
//! [`Transcript`], the reads it owes and makes, the reply it streams, and the
//! sentence it shows under the chat. It takes the stored messages the agents
//! domain's events bring. It also keeps, by agent and for the app's run, the
//! text a closed tab leaves behind, for that agent's next tab, and the mode
//! the person chose in the agent's composer; both are dropped with an agent
//! the agents domain no longer holds.
//!
//! **One rule for reads.**
//! - A read is owed when the session is made, at each `Connected`, when the
//!   reply's stream ends, when a send gets no answer, and after a failed read.
//! - It is tried only while connected and while no read of the session runs:
//!   when it becomes owed (but not after a failure), at each `Connected`, and
//!   when the session's tab is shown again. A read owed while one runs is
//!   made at once after it.
//! - It asks for the messages after [`Transcript::whole_through`], as that
//!   stands when the read is tried.
//! - A turn is settled only by a read begun after the turn began settling.
//!
//! Nothing here logs a message, a chunk, an error chunk's text, an agent's
//! name or a daemon's sentence: a line holds the agent's id, a kind, and a
//! failure's [`LinkError::logged`] line. Drafts are never written anywhere.

use std::collections::hash_map::Entry;
use std::collections::HashMap;

use futures::future::LocalBoxFuture;
use futures::{FutureExt as _, StreamExt as _};
use gpui_kit::{App, Context, Entity, EventEmitter, Subscription, Task, WeakEntity};
use smithagents_client::{ClientError, ReplyChunk};
use smithagents_core::agent::{Agent, ChatMessage, TurnMode};
use smithagents_core::ids::AgentId;

use super::domains::{
    ConnectionEvent, ConnectionState, WorkspaceAgentsEvent, WorkspaceAgentsState,
};
use crate::chat_vm::{
    given_back, opening_mode, send_allowed, Settled, Transcript, GO_AHEAD_TEXT, LOST, NO_ANSWER,
    STILL_WORKING,
};
use crate::link::{ChatCommands, LinkError, ReplyChunks};
use crate::model::Connection;
use crate::tools_vm::{shown_text, MAX_SHOWN_MESSAGE_CHARS};
use crate::view_models::command_error_text;

/// How many messages the read of a transcript too large to read whole keeps.
const TAIL_KEEP: usize = 1000;

/// The chats of the open agent tabs, the drafts closed tabs left, and the
/// modes the person chose.
pub struct ChatsState {
    connection: WeakEntity<ConnectionState>,
    agents: WeakEntity<WorkspaceAgentsState>,
    sessions: HashMap<AgentId, Session>,
    drafts: HashMap<AgentId, String>,
    /// The mode the person chose in each agent's composer.
    modes: HashMap<AgentId, TurnMode>,
    /// The tab the agents domain showed when it was last seen.
    shown: Option<AgentId>,
    _subscriptions: Vec<Subscription>,
}

/// What a chat tells its view. It carries text, so it is never logged.
#[derive(Debug, Clone, PartialEq)]
pub enum ChatsEvent {
    /// A send began; the pending text is the transcript's `pending_text()`.
    TurnBegan { agent: AgentId },
    /// The chunks of the reply that came together, joined.
    Text { agent: AgentId, text: String },
    /// Stored messages new to the transcript.
    Taken { agent: AgentId, seqs: Vec<u64> },
    /// The stored user message took the pending one's place.
    Claimed { agent: AgentId, seq: u64 },
    /// The turn ended; its reply rows are those with `seq > after`.
    TurnEnded { agent: AgentId, after: u64 },
    /// The daemon did not take the sent text: it goes back to the box.
    GaveBack { agent: AgentId, text: String },
    /// The daemon did not take a text the person did not type (a go-ahead):
    /// the turn leaves no trace, and the box is left as it is.
    Dropped { agent: AgentId },
}

/// The sentence under a chat.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChatNotice {
    /// A message was sent while the agent's last turn still ran.
    StillWorking,
    /// There was no connection to the daemon, or it was lost.
    Lost,
    /// The daemon did not answer a send in time.
    NoAnswer,
    /// The daemon's own sentence, as shown.
    Daemon(String),
}

impl ChatNotice {
    /// The sentence to show.
    pub fn text(&self) -> String {
        match self {
            ChatNotice::StillWorking => STILL_WORKING.to_owned(),
            ChatNotice::Lost => LOST.to_owned(),
            ChatNotice::NoAnswer => NO_ANSWER.to_owned(),
            ChatNotice::Daemon(text) => text.clone(),
        }
    }
}

/// Where the shown notice came from: a read's failure gives way to the
/// send's and the stream's, and a read's answer clears only its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum NoticeFrom {
    Send,
    Stream,
    Read,
}

/// One open tab's chat.
#[derive(Default)]
struct Session {
    transcript: Transcript,
    notice: Option<(ChatNotice, NoticeFrom)>,
    /// The first read has answered.
    ready: bool,
    owed: bool,
    /// A read of the session runs, the tail read included.
    reading: bool,
    /// A read became owed while one ran: it is made when that one ends.
    read_again: bool,
    /// The transcript and its tail were both too large to read: nothing is
    /// read again until the tab is opened again.
    gave_up: bool,
    /// How many reads the session started.
    reads_started: u64,
    /// `reads_started` when the turn began settling: only a read started
    /// after it settles the turn.
    settle_after: Option<u64>,
    /// The turn is a go-ahead: the choice becomes Agent once the daemon takes
    /// it, and stays as it was otherwise, or when the person chooses a mode
    /// before then.
    go_ahead: bool,
    read: Option<Task<()>>,
    stream: Option<Task<()>>,
}

impl Session {
    fn new() -> Self {
        Self {
            owed: true,
            ..Self::default()
        }
    }

    fn say(&mut self, notice: ChatNotice, from: NoticeFrom) {
        self.notice = Some((notice, from));
    }

    /// Whether the shown notice is the send's or the stream's.
    fn says_send_or_stream(&self) -> bool {
        matches!(
            self.notice,
            Some((_, NoticeFrom::Send | NoticeFrom::Stream))
        )
    }

    /// One wake's items of the reply: their text joined, and how the reply
    /// ended, if it did. An error chunk is said at once.
    fn take_items(&mut self, items: Vec<ReplyItem>) -> (String, Option<StreamEnd>) {
        let mut text = String::new();
        for item in items {
            let end = match item {
                Some(Ok(ReplyChunk::Text(chunk))) => {
                    text.push_str(&chunk);
                    continue;
                }
                Some(Ok(ReplyChunk::Error(said))) => {
                    self.say(
                        ChatNotice::Daemon(shown_text(&said, MAX_SHOWN_MESSAGE_CHARS)),
                        NoticeFrom::Stream,
                    );
                    continue;
                }
                Some(Ok(ReplyChunk::Finish)) => StreamEnd::Finished,
                Some(Err(error)) => StreamEnd::Failed(error),
                None => StreamEnd::Cut,
            };
            return (text, Some(end));
        }
        (text, None)
    }

    /// Logs how `agent`'s reply ended, and says a reply cut or failed.
    fn stream_ended(&mut self, agent: AgentId, end: &StreamEnd) {
        match end {
            StreamEnd::Finished => {
                tracing::debug!(agent = %agent, kind = "ended", "a chat's reply");
            }
            StreamEnd::Cut => {
                tracing::debug!(agent = %agent, kind = "ended", "a chat's reply");
                self.say(ChatNotice::Lost, NoticeFrom::Stream);
            }
            StreamEnd::Failed(error) => {
                tracing::debug!(agent = %agent, kind = "ended", error = %error.logged(), "a chat's reply");
                self.say(failure_notice(error), NoticeFrom::Stream);
            }
        }
    }
}

/// One wake's item of a reply: `None` is the reply's end.
type ReplyItem = Option<Result<ReplyChunk, LinkError>>;

/// How a reply's stream ended.
enum StreamEnd {
    /// Its `Finish` came.
    Finished,
    /// It ended with no `Finish`.
    Cut,
    Failed(LinkError),
}

impl EventEmitter<ChatsEvent> for ChatsState {}

impl ChatsState {
    pub(crate) fn new(
        connection: &Entity<ConnectionState>,
        agents: &Entity<WorkspaceAgentsState>,
        cx: &mut Context<Self>,
    ) -> Self {
        let subscriptions = vec![
            cx.observe(agents, |this, _, cx| this.follow_tabs(cx)),
            cx.subscribe(agents, |this, _, event: &WorkspaceAgentsEvent, cx| {
                if let WorkspaceAgentsEvent::MessageAppended(message) = event {
                    this.take_event(message.clone(), cx);
                }
            }),
            cx.subscribe(connection, |this, _, event: &ConnectionEvent, cx| {
                if *event == ConnectionEvent::Connected {
                    this.on_connected(cx);
                }
            }),
        ];
        let (tabs, shown) = {
            let agents = agents.read(cx);
            (agents.tabs().to_vec(), agents.active_tab())
        };
        // The shell hands the connection its commands after the domains are
        // made, so the tabs it opens with read once that is done.
        let this = cx.weak_entity();
        cx.defer(move |cx| {
            let _ = this.update(cx, |this, cx| this.try_every_read(cx));
        });
        Self {
            connection: connection.downgrade(),
            agents: agents.downgrade(),
            sessions: tabs.into_iter().map(|id| (id, Session::new())).collect(),
            drafts: HashMap::new(),
            modes: HashMap::new(),
            shown,
            _subscriptions: subscriptions,
        }
    }

    pub fn transcript(&self, agent: AgentId) -> Option<&Transcript> {
        self.sessions.get(&agent).map(|session| &session.transcript)
    }

    pub fn notice(&self, agent: AgentId) -> Option<&ChatNotice> {
        self.sessions
            .get(&agent)
            .and_then(|session| session.notice.as_ref())
            .map(|(notice, _)| notice)
    }

    /// The first read of `agent`'s transcript has answered.
    pub fn ready(&self, agent: AgentId) -> bool {
        self.sessions
            .get(&agent)
            .is_some_and(|session| session.ready)
    }

    /// Whether a read of `agent` is owed.
    pub fn owes_read(&self, agent: AgentId) -> bool {
        self.sessions
            .get(&agent)
            .is_some_and(|session| session.owed)
    }

    /// Sends `text`, its turn in Agent mode ([`Self::send_as`]).
    pub fn send(&mut self, agent: AgentId, text: String, cx: &mut Context<Self>) -> bool {
        self.send_as(agent, text, TurnMode::Agent, cx)
    }

    /// Sends `text`, its turn in `mode`, when `ready`, no turn runs, and `send_allowed`; false (nothing sent)
    /// otherwise.
    pub fn send_as(
        &mut self,
        agent: AgentId,
        text: String,
        mode: TurnMode,
        cx: &mut Context<Self>,
    ) -> bool {
        self.send_turn(agent, text, mode, true, cx)
    }

    /// As [`Self::send_as`]; a text the person did not type (`typed` false)
    /// is a go-ahead, and never goes back to the box.
    fn send_turn(
        &mut self,
        agent: AgentId,
        text: String,
        mode: TurnMode,
        typed: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.may_send(agent, &text, cx) {
            return false;
        }
        let opening = with_commands(&self.connection, cx, |c| c.chat(agent, text.clone(), mode));
        let (Some(opening), Some(session)) = (opening, self.sessions.get_mut(&agent)) else {
            return false;
        };
        if typed {
            session.transcript.begin_turn(text);
        } else {
            session.transcript.begin_untyped_turn(text);
        }
        session.go_ahead = !typed;
        session.notice = None;
        cx.emit(ChatsEvent::TurnBegan { agent });
        session.stream = Some(stream_reply(agent, opening, cx));
        tracing::debug!(agent = %agent, kind = "sent", "a chat's message");
        cx.notify();
        true
    }

    /// Sends [`GO_AHEAD_TEXT`] as Agent, then, once the daemon takes it, sets
    /// Agent as the person's choice, unless the person chose a mode while it
    /// waited. The box's text is left as it is: a go-ahead the daemon does
    /// not take never goes back to it, and leaves the choice as it was. A
    /// send not made ([`Self::send_as`] false) changes nothing.
    pub fn go_ahead(&mut self, agent: AgentId, cx: &mut Context<Self>) -> bool {
        self.send_turn(agent, GO_AHEAD_TEXT.to_owned(), TurnMode::Agent, false, cx)
    }

    /// The daemon took `agent`'s turn: a go-ahead sets Agent as the choice.
    fn taken(&mut self, agent: AgentId, cx: &mut Context<Self>) {
        let go_ahead = self
            .sessions
            .get_mut(&agent)
            .is_some_and(|session| std::mem::take(&mut session.go_ahead));
        if go_ahead {
            self.set_mode(agent, TurnMode::Agent, cx);
        }
    }

    /// Keeps `mode` as the person's choice for `agent`'s composer; nothing for an agent the agents domain does
    /// not hold. A go-ahead that waits for the daemon no longer sets Agent: the choice made since stays.
    pub fn set_mode(&mut self, agent: AgentId, mode: TurnMode, cx: &mut Context<Self>) {
        if !self.holds(agent, cx) {
            return;
        }
        self.modes.insert(agent, mode);
        if let Some(session) = self.sessions.get_mut(&agent) {
            session.go_ahead = false;
        }
        cx.notify();
    }

    /// The mode `agent`'s composer shows: the person's choice when it is
    /// one of `offered`, else [`opening_mode`] over the chat's transcript.
    pub fn mode(&self, agent: &Agent, offered: &[TurnMode]) -> TurnMode {
        if let Some(chosen) = self
            .modes
            .get(&agent.id)
            .filter(|chosen| offered.contains(chosen))
        {
            return *chosen;
        }
        let last_used = self
            .transcript(agent.id)
            .and_then(Transcript::last_user_mode);
        opening_mode(agent, last_used, offered)
    }

    /// Adds a non-empty `text` to the agent's draft (`given_back`); nothing for an agent the agents domain
    /// does not hold.
    pub fn keep_draft(&mut self, agent: AgentId, text: String, cx: &App) {
        if text.is_empty() || !self.holds(agent, cx) {
            return;
        }
        let draft = self.drafts.entry(agent).or_default();
        *draft = given_back(draft, &text);
    }

    /// Whether the agents domain holds `agent`.
    fn holds(&self, agent: AgentId, cx: &App) -> bool {
        self.agents
            .upgrade()
            .is_some_and(|agents| agents.read(cx).has_agent(agent))
    }

    pub fn take_draft(&mut self, agent: AgentId) -> Option<String> {
        self.drafts.remove(&agent)
    }

    /// The center's call when a tab closes: closes the session if it is still open (keeping its unsettled text),
    /// then keeps `box_text`. So the sent text comes first in the draft whichever observer ran first.
    pub fn close_tab(&mut self, agent: AgentId, box_text: String, cx: &mut Context<Self>) {
        if self.close_session(agent, cx) {
            cx.notify();
        }
        self.keep_draft(agent, box_text, cx);
    }

    /// Whether `text` may be sent to `agent` now: the one rule both
    /// [`Self::send`] and the send button follow.
    pub fn may_send(&self, agent: AgentId, text: &str, cx: &App) -> bool {
        let Some(session) = self.sessions.get(&agent) else {
            return false;
        };
        let state = self
            .agents
            .upgrade()
            .and_then(|agents| agents.read(cx).agent(agent).map(|held| held.state));
        let Some(state) = state else {
            return false;
        };
        let busy = session.transcript.live_text().is_some();
        session.ready
            && !session.gave_up
            && send_allowed(text, busy, state, self.is_connected(cx))
            && with_commands(&self.connection, cx, |_| ()).is_some()
    }

    fn is_connected(&self, cx: &App) -> bool {
        self.connection
            .upgrade()
            .is_some_and(|connection| connection.read(cx).connection() == Connection::Connected)
    }

    /// Keeps one session for each open tab, drops the drafts and the chosen
    /// modes of agents the agents domain no longer holds, and tries a read
    /// when a tab is shown.
    fn follow_tabs(&mut self, cx: &mut Context<Self>) {
        let Some(agents) = self.agents.upgrade() else {
            return;
        };
        let (tabs, shown) = {
            let agents = agents.read(cx);
            self.drafts.retain(|id, _| agents.has_agent(*id));
            self.modes.retain(|id, _| agents.has_agent(*id));
            (agents.tabs().to_vec(), agents.active_tab())
        };
        let closed: Vec<AgentId> = self
            .sessions
            .keys()
            .filter(|id| !tabs.contains(id))
            .copied()
            .collect();
        let mut changed = false;
        for agent in closed {
            changed |= self.close_session(agent, cx);
        }
        for agent in tabs {
            if let Entry::Vacant(entry) = self.sessions.entry(agent) {
                entry.insert(Session::new());
                changed = true;
                self.try_read(agent, cx);
            }
        }
        if shown != self.shown {
            self.shown = shown;
            if let Some(agent) = shown {
                self.try_read(agent, cx);
            }
        }
        if changed {
            cx.notify();
        }
    }

    /// Drops `agent`'s session, its reader and its read with it (the turn
    /// goes on in the daemon), keeping the text of a send the daemon may not
    /// have taken. Whether it had one.
    fn close_session(&mut self, agent: AgentId, cx: &App) -> bool {
        let Some(session) = self.sessions.remove(&agent) else {
            return false;
        };
        if let Some(text) = session.transcript.unsettled_text() {
            self.keep_draft(agent, text.to_owned(), cx);
        }
        true
    }

    /// A stored message an event brought.
    fn take_event(&mut self, message: ChatMessage, cx: &mut Context<Self>) {
        let agent = message.agent_id;
        let Some(session) = self.sessions.get_mut(&agent) else {
            return;
        };
        let before = session.transcript.claimed();
        let seqs = session.transcript.take(vec![message]);
        let claimed = session.transcript.claimed().filter(|_| before.is_none());
        if seqs.is_empty() && claimed.is_none() {
            return;
        }
        announce(agent, seqs, claimed, cx);
        cx.notify();
    }

    fn on_connected(&mut self, cx: &mut Context<Self>) {
        let agents: Vec<AgentId> = self.sessions.keys().copied().collect();
        for agent in agents {
            self.owe(agent, cx);
        }
    }

    fn try_every_read(&mut self, cx: &mut Context<Self>) {
        let agents: Vec<AgentId> = self.sessions.keys().copied().collect();
        for agent in agents {
            self.try_read(agent, cx);
        }
    }

    /// A read of `agent` is owed: it is tried now, or made once the running
    /// one ends.
    fn owe(&mut self, agent: AgentId, cx: &mut Context<Self>) {
        let Some(session) = self.sessions.get_mut(&agent) else {
            return;
        };
        if session.gave_up {
            return;
        }
        if session.reading {
            session.read_again = true;
            return;
        }
        session.owed = true;
        self.try_read(agent, cx);
    }

    /// Reads `agent`'s messages after what it holds whole, when a read is
    /// owed, none runs and the connection is up.
    fn try_read(&mut self, agent: AgentId, cx: &mut Context<Self>) {
        if !self.is_connected(cx) {
            return;
        }
        let Some(session) = self.sessions.get_mut(&agent) else {
            return;
        };
        if !session.owed || session.reading || session.gave_up {
            return;
        }
        let after = session.transcript.whole_through();
        let Some(read) = with_commands(&self.connection, cx, |c| c.messages(agent, after)) else {
            return;
        };
        session.reading = true;
        session.reads_started += 1;
        let number = session.reads_started;
        // Events may have raised `after` before the first read answers.
        let first = !session.ready;
        session.read = Some(cx.spawn(async move |this, cx| {
            let answer = read.await;
            let _ = this.update(cx, |this, cx| match answer {
                Ok(messages) => this.take_answer(agent, number, Some(after), messages, cx),
                Err(error) if first && too_large(&error) => this.read_tail(agent, number, cx),
                Err(error) => this.read_failed(agent, &error, false, cx),
            });
        }));
    }

    /// Reads the last messages of a transcript too large to read whole.
    fn read_tail(&mut self, agent: AgentId, number: u64, cx: &mut Context<Self>) {
        let read = with_commands(&self.connection, cx, |c| c.last_messages(agent, TAIL_KEEP));
        let Some(read) = read else {
            self.read_failed(agent, &LinkError::NotConnected, false, cx);
            return;
        };
        let Some(session) = self.sessions.get_mut(&agent) else {
            return;
        };
        session.read = Some(cx.spawn(async move |this, cx| {
            let answer = read.await;
            let _ = this.update(cx, |this, cx| match answer {
                Ok(messages) => this.take_answer(agent, number, None, messages, cx),
                Err(error) => this.read_failed(agent, &error, too_large(&error), cx),
            });
        }));
    }

    /// A read's answer: for `after`, or the tail's (`None`).
    fn take_answer(
        &mut self,
        agent: AgentId,
        number: u64,
        after: Option<u64>,
        messages: Vec<ChatMessage>,
        cx: &mut Context<Self>,
    ) {
        let Some(session) = self.sessions.get_mut(&agent) else {
            return;
        };
        let before = session.transcript.claimed();
        let seqs = match after {
            Some(after) => session.transcript.take_read(after, messages),
            None => session.transcript.take_tail(messages),
        };
        let claimed = session.transcript.claimed().filter(|_| before.is_none());
        session.ready = true;
        session.reading = false;
        session.owed = std::mem::take(&mut session.read_again);
        if matches!(session.notice, Some((_, NoticeFrom::Read))) {
            session.notice = None;
        }
        let settles = session.transcript.is_settling()
            && session.settle_after.is_some_and(|began| number > began);
        let settled = settles.then(|| {
            session.settle_after = None;
            let after = session.transcript.turn_after().unwrap_or_default();
            (after, session.transcript.settle())
        });
        let again = session.owed;
        announce(agent, seqs, claimed, cx);
        match settled {
            Some((after, Settled::Ended)) => {
                self.taken(agent, cx);
                cx.emit(ChatsEvent::TurnEnded { agent, after });
            }
            Some((_, not_taken)) => {
                if let Some(session) = self.sessions.get_mut(&agent) {
                    session.go_ahead = false;
                }
                let kind = match not_taken {
                    Settled::Dropped => "dropped",
                    _ => "gave_back",
                };
                tracing::debug!(agent = %agent, kind, "a chat's turn");
                not_taken_back(agent, not_taken, cx);
            }
            None => {}
        }
        cx.notify();
        if again {
            self.try_read(agent, cx);
        }
    }

    /// A read failed: it stays owed and waits for the next `Connected` or the
    /// tab shown again, unless another became owed while it ran. Nothing
    /// drawn is cleared. `give_up` ends the session's reads.
    fn read_failed(
        &mut self,
        agent: AgentId,
        error: &LinkError,
        give_up: bool,
        cx: &mut Context<Self>,
    ) {
        tracing::debug!(agent = %agent, kind = "read_failed", error = %error.logged(), "a chat's read");
        let Some(session) = self.sessions.get_mut(&agent) else {
            return;
        };
        session.reading = false;
        session.owed = true;
        session.gave_up |= give_up;
        if !session.says_send_or_stream() {
            session.say(failure_notice(error), NoticeFrom::Read);
        }
        let again = std::mem::take(&mut session.read_again) && !session.gave_up;
        cx.notify();
        if again {
            self.try_read(agent, cx);
        }
    }

    /// The daemon took the message: its reply's stream opened.
    fn stream_opened(&mut self, agent: AgentId, cx: &mut Context<Self>) {
        if let Some(session) = self.sessions.get_mut(&agent) {
            session.transcript.stream_opened();
            cx.notify();
        }
        self.taken(agent, cx);
    }

    /// The send did not open a stream: a refusal gives the text back; any
    /// other failure leaves the turn for a read to settle.
    fn send_failed(&mut self, agent: AgentId, error: &LinkError, cx: &mut Context<Self>) {
        let Some(session) = self.sessions.get_mut(&agent) else {
            return;
        };
        if refused(error) {
            tracing::debug!(agent = %agent, kind = "refused", error = %error.logged(), "a chat's message");
            session.go_ahead = false;
            session.say(refusal_notice(error), NoticeFrom::Send);
            if let Some(not_taken) = session.transcript.refuse_turn() {
                not_taken_back(agent, not_taken, cx);
            }
            cx.notify();
            return;
        }
        tracing::debug!(agent = %agent, kind = "unanswered", error = %error.logged(), "a chat's message");
        let notice = match error {
            LinkError::Client(ClientError::Timeout) => ChatNotice::NoAnswer,
            _ => ChatNotice::Lost,
        };
        session.say(notice, NoticeFrom::Send);
        cx.notify();
        self.turn_waits(agent, cx);
    }

    /// The chunks of the reply that came together. Whether the stream ended.
    fn take_chunks(
        &mut self,
        agent: AgentId,
        items: Vec<ReplyItem>,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(session) = self.sessions.get_mut(&agent) else {
            return true;
        };
        let (text, end) = session.take_items(items);
        if !text.is_empty() {
            session.transcript.push_text(&text);
            cx.emit(ChatsEvent::Text { agent, text });
        }
        let Some(end) = end else {
            cx.notify();
            return false;
        };
        session.stream_ended(agent, &end);
        cx.notify();
        self.turn_waits(agent, cx);
        true
    }

    /// The stream ended, or the send got no answer: the turn waits for a
    /// read begun from now on, which is owed.
    fn turn_waits(&mut self, agent: AgentId, cx: &mut Context<Self>) {
        if let Some(session) = self.sessions.get_mut(&agent) {
            session.transcript.stream_ended();
            session.settle_after = Some(session.reads_started);
        }
        self.owe(agent, cx);
    }
}

/// What `ask` answers of the connection's chat commands; `None` when there
/// are none.
fn with_commands<R>(
    connection: &WeakEntity<ConnectionState>,
    cx: &App,
    ask: impl FnOnce(&dyn ChatCommands) -> R,
) -> Option<R> {
    let connection = connection.upgrade()?;
    connection.read(cx).chat_commands().map(ask)
}

/// Tells the view of the stored messages new to `agent`'s transcript, and of
/// the one that took the pending message's place.
fn announce(agent: AgentId, seqs: Vec<u64>, claimed: Option<u64>, cx: &mut Context<ChatsState>) {
    if !seqs.is_empty() {
        cx.emit(ChatsEvent::Taken { agent, seqs });
    }
    if let Some(seq) = claimed {
        cx.emit(ChatsEvent::Claimed { agent, seq });
    }
}

/// Tells the view of a turn whose text the daemon did not take: the text back
/// to the box (`GaveBack`), or nothing back (`Dropped`).
fn not_taken_back(agent: AgentId, not_taken: Settled, cx: &mut Context<ChatsState>) {
    match not_taken {
        Settled::GaveBack(text) => cx.emit(ChatsEvent::GaveBack { agent, text }),
        Settled::Dropped => cx.emit(ChatsEvent::Dropped { agent }),
        Settled::Ended => {}
    }
}

/// Awaits the send's answer, then reads the reply, one wake's ready chunks
/// at a time, until it ends. Dropped with its session, it stops reading at
/// once.
fn stream_reply(
    agent: AgentId,
    opening: LocalBoxFuture<'static, Result<ReplyChunks, LinkError>>,
    cx: &mut Context<ChatsState>,
) -> Task<()> {
    cx.spawn(async move |this, cx| {
        let mut chunks = match opening.await {
            Ok(chunks) => chunks,
            Err(error) => {
                let _ = this.update(cx, |this, cx| this.send_failed(agent, &error, cx));
                return;
            }
        };
        if this
            .update(cx, |this, cx| this.stream_opened(agent, cx))
            .is_err()
        {
            return;
        }
        loop {
            let first = chunks.next().await;
            let items = ready_items(first, &mut chunks);
            if !matches!(
                this.update(cx, |this, cx| this.take_chunks(agent, items, cx)),
                Ok(false)
            ) {
                return;
            }
        }
    })
}

/// `first`, then every item of `chunks` ready now, up to the reply's end.
fn ready_items(first: ReplyItem, chunks: &mut ReplyChunks) -> Vec<ReplyItem> {
    let mut items = vec![first];
    while items
        .last()
        .is_some_and(|item| matches!(item, Some(Ok(ReplyChunk::Text(_) | ReplyChunk::Error(_)))))
    {
        match chunks.next().now_or_never() {
            Some(item) => items.push(item),
            None => break,
        }
    }
    items
}

fn too_large(error: &LinkError) -> bool {
    matches!(
        error,
        LinkError::Client(ClientError::ResponseTooLarge { .. })
    )
}

/// A send the daemon refused, or one made with no connection: either way
/// the daemon did not take it.
fn refused(error: &LinkError) -> bool {
    matches!(
        error,
        LinkError::NotConnected | LinkError::Client(ClientError::Api { .. })
    )
}

fn refusal_notice(error: &LinkError) -> ChatNotice {
    match error {
        LinkError::Client(ClientError::Api {
            status: 409, code, ..
        }) if code == "turn_in_progress" => ChatNotice::StillWorking,
        LinkError::NotConnected => ChatNotice::Lost,
        _ => ChatNotice::Daemon(command_error_text(error)),
    }
}

/// A failed read's or stream's notice: a lost connection is said as one;
/// anything else in the failure's own words.
fn failure_notice(error: &LinkError) -> ChatNotice {
    let lost = match error {
        LinkError::NotConnected => true,
        LinkError::Client(error) => error.is_connection_lost(),
        LinkError::Stopped => false,
    };
    if lost {
        ChatNotice::Lost
    } else {
        ChatNotice::Daemon(command_error_text(error))
    }
}
