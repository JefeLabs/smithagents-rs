//! The chat's transcript and its texts.
//!
//! [`Transcript`] holds an agent's stored messages by `seq`, and at most one
//! turn the chat started itself. It decides what is drawn while that turn's
//! reply streams beside the stored messages. The stream and the stored
//! messages come over two connections, in either order, and each message is
//! drawn once whichever comes first. A turn is settled only by a read: until
//! then the turn's stored replies are held and the live reply stands for
//! them. It also keeps the `seq` up to which it holds every message, which is
//! what the next read asks after.
//!
//! The rest are the sentences the chat says, the modes its turns may run in
//! and the one the composer opens on, and the person's own text as the
//! markdown to draw.

use std::collections::btree_map::Entry;
use std::collections::BTreeMap;
use std::ops::Bound;

use smithagents_core::agent::{Agent, AgentState, ChatMessage, Effort, Role, TurnMode};
use smithagents_core::intent::AgentDefaults;
use smithagents_core::program::ProgramsStatus;
use smithagents_core::sandbox::SandboxKind;

/// The live reply before any of its text has come.
pub const WORKING: &str = "Working…";
/// A message sent while the agent's last turn still runs.
pub const STILL_WORKING: &str = "This agent is still working on the last message.";
/// No connection to send on, or a connection lost.
pub const LOST: &str = "Lost the connection to the daemon.";
/// A send the daemon did not answer in time.
pub const NO_ANSWER: &str = "The daemon did not answer in time.";
/// The send button's accessible name and tooltip.
pub const SEND_LABEL: &str = "Send (Enter)";
/// What "Go ahead" sends, as Agent, after a plan.
pub const GO_AHEAD_TEXT: &str = "Go ahead with the plan.";

/// How many characters of its session's id an empty chat shows.
const SESSION_ID_CHARS: usize = 8;

/// An agent's stored messages, and the turn the chat started, if one runs.
#[derive(Debug, Default)]
pub struct Transcript {
    messages: BTreeMap<u64, ChatMessage>,
    whole_through: u64,
    turn: Option<Turn>,
}

/// A turn of the chat: from the send until a read settles it, or until the
/// daemon refuses it.
#[derive(Debug)]
struct Turn {
    phase: Phase,
    /// `last_seq()` when the turn began: the turn's messages are after it.
    after: u64,
    /// The sent text, as sent.
    text: String,
    /// Whether the person typed the sent text: only such a text goes back
    /// to the box when the daemon does not take it.
    typed: bool,
    /// The stored user message that took the sent text's place.
    claimed: Option<u64>,
    /// Whether the stream opened, so the daemon took the message.
    opened: bool,
    /// The streamed reply's text so far.
    live: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    /// The reply streams.
    Streaming,
    /// The stream ended, or the send got no answer: a read settles the turn.
    Settling,
}

/// How a settled turn ends.
#[derive(Debug, PartialEq, Eq)]
pub enum Settled {
    /// The daemon took the message.
    Ended,
    /// The daemon did not take it: the sent text, for the composer.
    GaveBack(String),
    /// The daemon did not take a text the person did not type: nothing goes
    /// back to the composer.
    Dropped,
}

impl Turn {
    /// How the turn ends when the daemon did not take its text.
    fn not_taken(self) -> Settled {
        if self.typed {
            Settled::GaveBack(self.text)
        } else {
            Settled::Dropped
        }
    }
}

/// One row of the chat, in the order drawn.
#[derive(Debug, PartialEq, Eq)]
pub enum ChatItem<'a> {
    /// The person's message: stored, or (`seq: None`) sent and not yet seen
    /// stored.
    Mine { seq: Option<u64>, text: &'a str },
    /// A stored reply.
    Reply { seq: u64, text: &'a str },
    /// The reply the chat's own turn streams.
    Live { text: &'a str },
}

impl Transcript {
    /// The last stored message's `seq`, tool messages included; 0 for none.
    pub fn last_seq(&self) -> u64 {
        self.messages.last_key_value().map_or(0, |(seq, _)| *seq)
    }

    /// The `seq` up to which every message is held (0 until a read answers or the agent's first messages are
    /// taken).
    pub fn whole_through(&self) -> u64 {
        self.whole_through
    }

    /// Events: the seqs new to it; a `seq` held already is kept once. Raises `whole_through` only over
    /// `seq`s that follow it with no gap.
    pub fn take(&mut self, messages: Vec<ChatMessage>) -> Vec<u64> {
        let mut new = Vec::new();
        for message in messages {
            if let Entry::Vacant(entry) = self.messages.entry(message.seq) {
                new.push(message.seq);
                entry.insert(message);
            }
        }
        self.rise();
        self.claim();
        new
    }

    /// A read's answer for `after`: as `take`, then `whole_through` becomes the largest of itself, `after` and
    /// the last row's `seq`, and then rises over any held `seq`s that follow with no gap.
    pub fn take_read(&mut self, after: u64, messages: Vec<ChatMessage>) -> Vec<u64> {
        let last = last_row(&messages).unwrap_or(0);
        let new = self.take(messages);
        self.whole_through = self.whole_through.max(after).max(last);
        self.rise();
        new
    }

    /// The tail read's answer: as `take`, then `whole_through` becomes the larger of itself and the last row's
    /// `seq`, although the messages before the first row are not held, and then rises over any held `seq`s that
    /// follow with no gap.
    pub fn take_tail(&mut self, messages: Vec<ChatMessage>) -> Vec<u64> {
        let last = last_row(&messages).unwrap_or(0);
        let new = self.take(messages);
        self.whole_through = self.whole_through.max(last);
        self.rise();
        new
    }

    /// Begins a turn that sent `text`, which the person typed: notes
    /// `last_seq()`, shows `text` as the person's, and streams.
    pub fn begin_turn(&mut self, text: String) {
        self.begin(text, true);
    }

    /// As [`Self::begin_turn`], for a text the person did not type: when the
    /// daemon does not take it, it goes nowhere ([`Settled::Dropped`]).
    pub fn begin_untyped_turn(&mut self, text: String) {
        self.begin(text, false);
    }

    fn begin(&mut self, text: String, typed: bool) {
        self.turn = Some(Turn {
            phase: Phase::Streaming,
            after: self.last_seq(),
            text,
            typed,
            claimed: None,
            opened: false,
            live: String::new(),
        });
    }

    /// The turn's stream opened: the daemon took the message.
    pub fn stream_opened(&mut self) {
        if let Some(turn) = &mut self.turn {
            turn.opened = true;
        }
    }

    /// Adds `text` to the live reply.
    pub fn push_text(&mut self, text: &str) {
        if let Some(turn) = &mut self.turn {
            turn.live.push_str(text);
        }
    }

    /// The turn's stream ended, or its send got no answer: the turn waits
    /// for a read to settle it.
    pub fn stream_ended(&mut self) {
        if let Some(turn) = &mut self.turn {
            turn.phase = Phase::Settling;
        }
    }

    /// Settles the turn, once a read past its noted `seq` was taken: it ends
    /// when its stream opened or a stored user message after that `seq` has
    /// the sent text; otherwise its text is given back when the person typed
    /// it, and it leaves no trace. `Ended` when no turn runs.
    pub fn settle(&mut self) -> Settled {
        match self.turn.take() {
            Some(turn) if !turn.opened && turn.claimed.is_none() => turn.not_taken(),
            _ => Settled::Ended,
        }
    }

    /// The daemon refused the message: the sent text given back when the
    /// person typed it, else `Dropped`, and the turn leaves no trace. `None`
    /// when no turn runs.
    pub fn refuse_turn(&mut self) -> Option<Settled> {
        self.turn.take().map(Turn::not_taken)
    }

    /// Whether the chat's turn streams its reply.
    pub fn is_streaming(&self) -> bool {
        self.turn
            .as_ref()
            .is_some_and(|turn| turn.phase == Phase::Streaming)
    }

    /// Whether the chat's turn waits for a read to settle it.
    pub fn is_settling(&self) -> bool {
        self.turn
            .as_ref()
            .is_some_and(|turn| turn.phase == Phase::Settling)
    }

    /// The live reply's text; `Some` while a turn of this chat runs.
    pub fn live_text(&self) -> Option<&str> {
        self.turn.as_ref().map(|turn| turn.live.as_str())
    }

    /// `last_seq()` when the running turn began.
    pub fn turn_after(&self) -> Option<u64> {
        self.turn.as_ref().map(|turn| turn.after)
    }

    /// The running turn's held replies: the stored assistant messages after
    /// its noted `seq` (tool messages are no item, so none of them).
    pub fn held(&self) -> Vec<u64> {
        let Some(turn) = &self.turn else {
            return Vec::new();
        };
        self.messages
            .range((Bound::Excluded(turn.after), Bound::Unbounded))
            .filter(|(_, message)| message.role == Role::Assistant)
            .map(|(seq, _)| *seq)
            .collect()
    }

    /// The stored message `seq`'s text, a held one's included.
    pub fn text(&self, seq: u64) -> Option<&str> {
        self.messages.get(&seq).map(|message| message.text.as_str())
    }

    /// The mode of the person's last stored message, one stored with none
    /// read as Agent; `None` when the person has none.
    pub fn last_user_mode(&self) -> Option<TurnMode> {
        self.messages
            .values()
            .rev()
            .find(|message| message.role == Role::User)
            .map(|message| message.mode.unwrap_or(TurnMode::Agent))
    }

    /// The stored message `seq`'s mode, as stored.
    pub fn mode_of(&self, seq: u64) -> Option<TurnMode> {
        self.messages.get(&seq).and_then(|message| message.mode)
    }

    /// The sent text while no stored message took its place.
    pub fn pending_text(&self) -> Option<&str> {
        self.turn
            .as_ref()
            .filter(|turn| turn.claimed.is_none())
            .map(|turn| turn.text.as_str())
    }

    /// The stored user message that took the sent text's place.
    pub fn claimed(&self) -> Option<u64> {
        self.turn.as_ref().and_then(|turn| turn.claimed)
    }

    /// The sent text, when the person typed it, the turn's stream never opened and no stored message took its
    /// place: what a closing session keeps as the draft.
    pub fn unsettled_text(&self) -> Option<&str> {
        self.turn
            .as_ref()
            .filter(|turn| turn.typed && !turn.opened && turn.claimed.is_none())
            .map(|turn| turn.text.as_str())
    }

    /// The rows to draw: the stored user and assistant messages in `seq`
    /// order (tool messages are held, and are no row). While a turn runs,
    /// its stored replies are held; its sent text follows the stored rows
    /// until a stored message takes its place; and the live reply comes
    /// last while the turn streams, and while it settles if it has text.
    pub fn items(&self) -> Vec<ChatItem<'_>> {
        let held_after = self.turn.as_ref().map(|turn| turn.after);
        let mut items: Vec<ChatItem<'_>> = self
            .messages
            .iter()
            .filter_map(|(&seq, message)| match message.role {
                Role::User => Some(ChatItem::Mine {
                    seq: Some(seq),
                    text: &message.text,
                }),
                Role::Assistant if held_after.is_some_and(|after| seq > after) => None,
                Role::Assistant => Some(ChatItem::Reply {
                    seq,
                    text: &message.text,
                }),
                Role::Tool => None,
            })
            .collect();
        if let Some(turn) = &self.turn {
            if turn.claimed.is_none() {
                items.push(ChatItem::Mine {
                    seq: None,
                    text: &turn.text,
                });
            }
            if turn.phase == Phase::Streaming || !turn.live.is_empty() {
                items.push(ChatItem::Live { text: &turn.live });
            }
        }
        items
    }

    /// Raises `whole_through` over the held `seq`s that follow it with no gap.
    fn rise(&mut self) {
        while let Some(next) = self
            .whole_through
            .checked_add(1)
            .filter(|next| self.messages.contains_key(next))
        {
            self.whole_through = next;
        }
    }

    /// Notes, once, the first stored user message after the running turn's
    /// `seq` whose text is the sent text. A user message with other text
    /// (another window's) never takes its place.
    fn claim(&mut self) {
        let Some(turn) = &mut self.turn else {
            return;
        };
        if turn.claimed.is_some() {
            return;
        }
        turn.claimed = self
            .messages
            .range((Bound::Excluded(turn.after), Bound::Unbounded))
            .find(|(_, message)| message.role == Role::User && message.text == turn.text)
            .map(|(seq, _)| *seq);
    }
}

/// A read's last row's `seq`: its highest, since a read's rows come in `seq`
/// order.
fn last_row(messages: &[ChatMessage]) -> Option<u64> {
    messages.iter().map(|message| message.seq).max()
}

/// The sentence under the chat for an agent in `state`; `None` for an agent
/// that takes the next message.
pub fn status_sentence(state: AgentState) -> Option<&'static str> {
    match state {
        AgentState::Working | AgentState::Quiet => {
            Some("This agent is still working. The reply will appear here when it finishes.")
        }
        AgentState::Waiting => Some("This agent is waiting for input."),
        AgentState::Blocked => Some("This agent is blocked."),
        AgentState::Dead => Some("This agent stopped unexpectedly."),
        AgentState::Stopped => Some("This agent has stopped."),
        AgentState::Idle | AgentState::Done => None,
    }
}

/// An empty chat's two lines: whom to say something to, and the session its
/// messages resume, if it has one.
pub fn empty_lines(agent: &Agent) -> (String, String) {
    let first = format!("Say something to {}.", agent.name);
    let second = match &agent.harness_session_id {
        Some(session) => {
            let short: String = session.chars().take(SESSION_ID_CHARS).collect();
            format!("This chat is session {short}; every message resumes it.")
        }
        None => "Its first message starts a session.".to_owned(),
    };
    (first, second)
}

/// What an agent runs with: its program, then the model and the thinking
/// effort that `defaults` set for that program. The chat's header and the
/// agents list's card both read it here, so they never disagree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunSettings {
    /// The program's name (`AgentProgram::name`).
    pub program: &'static str,
    /// The model `defaults` set for the program; `None`: none is set.
    pub model: Option<String>,
    /// The thinking effort's word ([`Effort::word`]); `None`: none is set.
    pub effort: Option<&'static str>,
}

/// The [`RunSettings`] of `agent` under `defaults`.
pub fn run_settings(agent: &Agent, defaults: Option<&AgentDefaults>) -> RunSettings {
    let own = defaults.map(|defaults| defaults.programs.of(agent.program));
    RunSettings {
        program: agent.program.name(),
        model: own.and_then(|own| own.model.clone()),
        effort: own.and_then(|own| own.effort).map(Effort::word),
    }
}

/// The header's detail: the agent's program, then the model and the
/// thinking effort that `defaults` set for that program ([`run_settings`]).
pub fn header_detail(agent: &Agent, defaults: Option<&AgentDefaults>) -> String {
    let settings = run_settings(agent, defaults);
    let mut detail = settings.program.to_owned();
    if let Some(model) = &settings.model {
        detail.push_str(" · ");
        detail.push_str(model);
    }
    if let Some(effort) = settings.effort {
        detail.push_str(" · thinking ");
        detail.push_str(effort);
    }
    detail
}

/// The modes `agent`'s turns may run in, in [`TurnMode::ALL`]'s order: Agent
/// always, and the others its program's entry in `programs` lists, but none
/// of them for an agent in a Strands Box. Agent alone with no status, no
/// entry for the program, or an entry that lists none (a daemon that lists no
/// modes).
pub fn offered_modes(agent: &Agent, programs: Option<&ProgramsStatus>) -> Vec<TurnMode> {
    let listed = programs
        .and_then(|programs| {
            programs
                .programs
                .iter()
                .find(|status| status.program == agent.program)
        })
        .map(|status| status.modes.as_slice())
        .unwrap_or_default();
    let in_a_box = agent
        .sandbox
        .is_some_and(|sandbox| sandbox.provider == SandboxKind::StrandsBox);
    TurnMode::ALL
        .into_iter()
        .filter(|mode| *mode == TurnMode::Agent || (!in_a_box && listed.contains(mode)))
        .collect()
}

/// The mode the composer opens on: `last_used` when it is offered; else Ask
/// for an agent that works on no intent and Agent for one that does, when
/// that is offered; else Agent.
pub fn opening_mode(agent: &Agent, last_used: Option<TurnMode>, offered: &[TurnMode]) -> TurnMode {
    if let Some(last_used) = last_used.filter(|mode| offered.contains(mode)) {
        return last_used;
    }
    let fresh = if agent.intent_id.is_none() {
        TurnMode::Ask
    } else {
        TurnMode::Agent
    };
    if offered.contains(&fresh) {
        fresh
    } else {
        TurnMode::Agent
    }
}

/// A mode's name, as the mode dropdown shows it.
pub fn mode_label(mode: TurnMode) -> &'static str {
    match mode {
        TurnMode::Ask => "Ask",
        TurnMode::Plan => "Plan",
        TurnMode::Agent => "Agent",
    }
}

/// What a mode does, the second line of its item in the mode dropdown.
pub fn mode_meaning(mode: TurnMode) -> &'static str {
    match mode {
        TurnMode::Ask => "Answers without changing files",
        TurnMode::Plan => "Writes a plan without changing files",
        TurnMode::Agent => "Works in this agent's folder",
    }
}

/// Whether `text` may be sent now: it is not blank, no send of the chat is
/// busy, the connection is up, and the agent is not working or stopped.
pub fn send_allowed(text: &str, busy: bool, state: AgentState, connected: bool) -> bool {
    let free = !matches!(
        state,
        AgentState::Working | AgentState::Quiet | AgentState::Stopped
    );
    connected && !busy && free && !text.trim().is_empty()
}

/// The composer's placeholder.
pub fn placeholder(agent: &Agent) -> String {
    format!("Message {}", agent.name)
}

/// A user's text as the markdown to draw: each single line break outside fenced code gets two trailing spaces,
/// since a soft break reflows to a space. A line's `\r` stays at its end, after them.
pub fn mine_markdown(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + text.len() / 8);
    let mut fence: Option<Fence> = None;
    let mut lines = text.split('\n').peekable();
    while let Some(line) = lines.next() {
        let (line, cr) = line
            .strip_suffix('\r')
            .map_or((line, ""), |line| (line, "\r"));
        let content = container_content(line);
        let in_code = match fence {
            Some(open) => {
                if closes(content, open) {
                    fence = None;
                }
                true
            }
            None => {
                fence = opens(content);
                fence.is_some()
            }
        };
        out.push_str(line);
        let Some(next) = lines.peek() else {
            out.push_str(cr);
            break;
        };
        if !in_code && !line.trim().is_empty() && !next.trim().is_empty() {
            out.push_str("  ");
        }
        out.push_str(cr);
        out.push('\n');
    }
    out
}

/// What a given-back text makes of the box: `text` into an empty box, else the box, a new line, then `text`.
pub fn given_back(box_text: &str, text: &str) -> String {
    if box_text.is_empty() {
        text.to_owned()
    } else {
        format!("{box_text}\n{text}")
    }
}

/// `line` past the containers that open it: its block quote markers (`>`, each with one space after it), then one
/// list marker (`-`, `*`, `+`, or digits then `.` or `)`) and the spaces after it, each indented by at most three
/// spaces. So a fence inside a block quote, or on a list item's first line, is seen as one.
fn container_content(line: &str) -> &str {
    let mut content = line;
    loop {
        let rest = content.trim_start_matches(' ');
        if content.len() - rest.len() > 3 {
            return content;
        }
        let Some(quoted) = rest.strip_prefix('>') else {
            return list_item_text(rest).map_or(content, |text| text.trim_start_matches(' '));
        };
        content = quoted.strip_prefix(' ').unwrap_or(quoted);
    }
}

/// What follows `line`'s list marker, which a space ends.
fn list_item_text(line: &str) -> Option<&str> {
    let after = match line.strip_prefix(['-', '*', '+']) {
        Some(after) => after,
        None => {
            let digits = line.len() - line.trim_start_matches(|c: char| c.is_ascii_digit()).len();
            if digits == 0 {
                return None;
            }
            line.get(digits..)?.strip_prefix(['.', ')'])?
        }
    };
    after.starts_with(' ').then_some(after)
}

/// The fence a fenced code block opened with.
#[derive(Debug, Clone, Copy)]
struct Fence {
    mark: char,
    len: usize,
}

/// The fence `line` opens a code block with: three or more backticks or
/// tildes, indented by at most three spaces (a backtick fence's info string
/// holds no backtick).
fn opens(line: &str) -> Option<Fence> {
    let rest = line.trim_start_matches(' ');
    if line.len() - rest.len() > 3 {
        return None;
    }
    let mark = rest.chars().next().filter(|c| matches!(c, '`' | '~'))?;
    let info = rest.trim_start_matches(mark);
    let len = rest.len() - info.len();
    (len >= 3 && !(mark == '`' && info.contains('`'))).then_some(Fence { mark, len })
}

/// Whether `line` closes the block `open` opened: at least as many of the
/// same mark, indented by at most three spaces, and nothing after them.
fn closes(line: &str, open: Fence) -> bool {
    let rest = line.trim_start_matches(' ');
    let after = rest.trim_start_matches(open.mark);
    line.len() - rest.len() <= 3 && rest.len() - after.len() >= open.len && after.trim().is_empty()
}
