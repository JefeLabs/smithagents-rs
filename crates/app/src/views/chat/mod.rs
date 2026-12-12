//! The chat of an agent's tab, drawn in the center's content area: a header
//! naming the agent, the transcript, the sentences under it, and the
//! composer that sends.
//!
//! The view keeps only GPUI parts; the chats domain ([`ChatsState`]) keeps
//! the transcript, and the view follows its events for its own agent.
//! - A stored row's text state is made by the scroller's row renderer the
//!   first time it lays the row out, into a cache the view shares with it.
//! - A held reply's state is made when it is taken, so it parses while the
//!   turn runs; a tool message, which is no row, gets none.
//! - The person's sent text gets its state when the turn begins; when its
//!   stored message takes its place, the same state moves into the cache.
//! - The live reply's state is made with the turn's first text and fed the
//!   rest. When the turn ends it stays drawn in place of the turn's replies
//!   until their states have parsed, or [`SWAP_WAIT`] has passed, so no
//!   frame shows neither; a new turn ends that wait at once.
//! - The composer's box is the view's own, so each open tab keeps its typed
//!   text; it starts with the draft the agent's last tab left, and a text
//!   the person typed that the daemon did not take comes back into it.
//! - The composer's mode dropdown offers Agent always, and the other modes
//!   the daemon's programs status lists for the agent's program, but none of
//!   them for an agent in a Strands Box. A message is sent in the mode it
//!   shows, and the person's messages sent in Ask or Plan are marked.

mod composer;
mod header;
mod transcript;

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Duration;

use gpui_kit::component::input::{InputEvent, TextareaState};
use gpui_kit::component::label::Label;
use gpui_kit::component::message_scroller::MessageScrollerState;
use gpui_kit::component::text::TextViewState;
use gpui_kit::component::v_flex;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, AnyElement, App, AppContext as _, ClickEvent, Context, ElementId, Entity, Hsla,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, Styled as _, Subscription,
    Task, TestSupportExt as _, Window,
};
use smithagents_core::agent::{Agent, AgentState, TurnMode};
use smithagents_core::ids::AgentId;
use smithagents_theme::regions::Part;

use self::composer::{BottomRow, OnMode};
use self::transcript::{kept_state, new_state, replies_after, row_text, rows, Row, RowParts};
use crate::chat_vm::{
    given_back, header_detail, mine_markdown, offered_modes, placeholder, status_sentence,
    Transcript,
};
use crate::shell_state::{ChatNotice, ChatsEvent, ShellServices};
use crate::theme_adapter::{
    agent_accent, part_paint, region_paint, region_token_paint, srgb_to_hsla, Region,
};
use crate::view_models::{state_dot, state_kind};

/// Element id of the chat's root.
pub const CHAT_ID: &str = "chat";
/// Element id of the header.
pub const CHAT_HEADER_ID: &str = "chat-header";
/// Element id of the ring in the agent's hue around its status dot.
pub const CHAT_RING_ID: &str = "chat-ring";
/// Element id of the agent's name.
pub const CHAT_TITLE_ID: &str = "chat-title";
/// Element id of the program and its defaults.
pub const CHAT_DETAIL_ID: &str = "chat-detail";
/// Element id of an empty chat's two lines.
pub const CHAT_EMPTY_ID: &str = "chat-empty";
/// Element id of an empty chat's first line.
pub const CHAT_EMPTY_FIRST_ID: &str = "chat-empty-first";
/// Element id of an empty chat's second line.
pub const CHAT_EMPTY_SECOND_ID: &str = "chat-empty-second";
/// Element id of the transcript.
pub const CHAT_LIST_ID: &str = "chat-list";
/// Element id of the person's sent text before its stored message comes.
pub const CHAT_PENDING_ID: &str = "chat-pending";
/// Element id of the live reply.
pub const CHAT_LIVE_ID: &str = "chat-live";
/// Element id of the live reply's `Working…`.
pub const CHAT_WORKING_ID: &str = "chat-working";
/// Element id of the sentence for the agent's state.
pub const CHAT_STATUS_ID: &str = "chat-status";
/// Element id of the chat's notice.
pub const CHAT_NOTICE_LINE_ID: &str = "chat-notice-line";
/// Element id of the composer card.
pub const COMPOSER_ID: &str = "chat-composer";
/// Element id of the frame of the composer's box.
pub const COMPOSER_INPUT_ID: &str = "chat-composer-input";
/// Element id of the send button.
pub const SEND_ID: &str = "chat-send";
/// Element id of the composer's program name.
pub const COMPOSER_PROGRAM_ID: &str = "chat-composer-program";
/// Element id of the composer's mode dropdown.
pub const COMPOSER_MODE_ID: &str = "chat-composer-mode";

/// Element id of the stored message `seq`'s row.
pub fn message_row_id(seq: u64) -> ElementId {
    ("chat-message", seq).into()
}

/// Element id of the mark under the person's stored message `seq`, sent in
/// Ask or Plan.
pub fn mode_mark_id(seq: u64) -> ElementId {
    ("chat-mode-mark", seq).into()
}

/// How long at most the live reply stands in for the replies of the turn
/// that ended while their text parses.
const SWAP_WAIT: Duration = Duration::from_secs(1);

/// The stored rows' text states by `seq`, shared with the row renderer.
type States = Rc<RefCell<HashMap<u64, Entity<TextViewState>>>>;

/// Whether `state`'s last text has been parsed: its rendered source is not empty.
pub(crate) fn parsed(state: &Entity<TextViewState>, cx: &App) -> bool {
    !state.read(cx).rendered_text().source().is_empty()
}

/// The chat of one open tab.
pub struct ChatView {
    agent: AgentId,
    services: ShellServices,
    scroller: Entity<MessageScrollerState>,
    /// The rows as the scroller holds them.
    rows: Rc<Vec<Row>>,
    states: States,
    /// How many text states the view and its renderer made.
    made: Rc<Cell<usize>>,
    /// The person's sent text's state, until its stored message comes.
    pending: Option<Entity<TextViewState>>,
    /// The live reply's state.
    live: Option<Entity<TextViewState>>,
    swap: Option<Swap>,
    /// The header's program and defaults.
    detail: String,
    /// The modes the agent's turns may run in.
    offered: Vec<TurnMode>,
    /// The composer's box.
    composer: Entity<TextareaState>,
    _subscriptions: Vec<Subscription>,
}

/// The live reply standing in for the replies of the turn that ended.
struct Swap {
    /// The replies' `seq`s.
    replies: Vec<u64>,
    /// Their states' notifications, and the bound on the wait.
    _parses: Vec<Subscription>,
    _bound: Task<()>,
}

/// The colours one frame of the chat paints with: the center's, the muted
/// tier's (the composer's card), the error tone, the agent's hue, its
/// state's dot, and the person's bubbles (the Your messages parts).
#[derive(Clone, Copy)]
struct Paint {
    surface: Hsla,
    muted: Hsla,
    foreground: Hsla,
    muted_foreground: Hsla,
    error: Hsla,
    accent: Hsla,
    dot: Hsla,
    bubble: Hsla,
    bubble_text: Hsla,
}

impl Paint {
    fn new(services: &ShellServices, agent: &Agent, cx: &App) -> Self {
        let native = services.appearance.read(cx).native_theme();
        let (surface, foreground) = region_paint(native, Region::Center, cx);
        let token = |name: &str| region_token_paint(native, Region::Center, name, cx);
        Self {
            surface,
            muted: token("muted"),
            foreground: token("foreground"),
            muted_foreground: token("muted-foreground"),
            error: token("destructive"),
            accent: native.map_or(foreground, |native| {
                srgb_to_hsla(agent_accent(native, agent.color.h))
            }),
            dot: token(state_dot(state_kind(agent.state)).token),
            bubble: part_paint(native, Part::MessageBackground, cx),
            bubble_text: part_paint(native, Part::MessageText, cx),
        }
    }
}

/// The agent an event is for.
fn agent_of(event: &ChatsEvent) -> AgentId {
    match event {
        ChatsEvent::TurnBegan { agent }
        | ChatsEvent::Text { agent, .. }
        | ChatsEvent::Taken { agent, .. }
        | ChatsEvent::Claimed { agent, .. }
        | ChatsEvent::TurnEnded { agent, .. }
        | ChatsEvent::GaveBack { agent, .. }
        | ChatsEvent::Dropped { agent } => *agent,
    }
}

/// The header's program and defaults for `agent`; empty for an agent the
/// agents domain does not hold.
fn detail_of(services: &ShellServices, agent: AgentId, cx: &App) -> String {
    let defaults = services.intents.read(cx).agent_defaults();
    services
        .agents
        .read(cx)
        .agent(agent)
        .map(|agent| header_detail(agent, defaults))
        .unwrap_or_default()
}

/// The modes `agent`'s turns may run in, by the daemon's programs status
/// ([`offered_modes`]); Agent alone for an agent the agents domain does not
/// hold.
fn offered_of(services: &ShellServices, agent: AgentId, cx: &App) -> Vec<TurnMode> {
    let programs = services.intents.read(cx).programs();
    services.agents.read(cx).agent(agent).map_or_else(
        || vec![TurnMode::Agent],
        |agent| offered_modes(agent, programs),
    )
}

/// The sentence under the chat for an agent in `state`, but not the working
/// one while the chat's own turn runs (`own_turn`): its reply is drawn
/// above.
fn status_line(state: AgentState, own_turn: bool) -> Option<&'static str> {
    if own_turn && matches!(state, AgentState::Working | AgentState::Quiet) {
        return None;
    }
    status_sentence(state)
}

impl ChatView {
    /// The chat of `agent`'s tab. Its session in the chats domain may not
    /// exist yet: it is drawn empty until it does. Its box starts with the
    /// draft the agent's last tab left.
    pub fn new(
        agent: AgentId,
        services: ShellServices,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let name = services.agents.read(cx).agent(agent).map(placeholder);
        let draft = services
            .chats
            .update(cx, |chats, _| chats.take_draft(agent));
        let composer = composer::new_box(name.unwrap_or_default(), draft, window, cx);
        let subscriptions = vec![
            cx.subscribe_in(
                &composer,
                window,
                |this, _, event: &InputEvent, window, cx| {
                    if composer::sends(event) {
                        this.send(window, cx);
                    } else if matches!(event, InputEvent::Change) {
                        cx.notify();
                    }
                },
            ),
            cx.subscribe_in(
                &services.chats,
                window,
                |this, _, event: &ChatsEvent, window, cx| {
                    if agent_of(event) == this.agent {
                        this.take_event(event, window, cx);
                    }
                },
            ),
            cx.observe(&services.chats, |this, _, cx| {
                this.sync_rows(cx);
                cx.notify();
            }),
            cx.observe(&services.agents, |this, _, cx| {
                this.detail = detail_of(&this.services, this.agent, cx);
                this.offered = offered_of(&this.services, this.agent, cx);
                cx.notify();
            }),
            // The agent defaults change the header; the programs status, the
            // modes offered.
            cx.observe(&services.intents, |this, _, cx| {
                let detail = detail_of(&this.services, this.agent, cx);
                let offered = offered_of(&this.services, this.agent, cx);
                if detail != this.detail || offered != this.offered {
                    this.detail = detail;
                    this.offered = offered;
                    cx.notify();
                }
            }),
            cx.observe(&services.appearance, |_, _, cx| cx.notify()),
            // Send is off while the app is not connected.
            cx.observe(&services.connection, |_, _, cx| cx.notify()),
        ];
        let rows = rows(services.chats.read(cx).transcript(agent), &[]);
        let count = rows.len();
        let scroller = cx.new(|cx| MessageScrollerState::new(count, cx));
        let detail = detail_of(&services, agent, cx);
        let offered = offered_of(&services, agent, cx);
        Self {
            agent,
            services,
            scroller,
            rows: Rc::new(rows),
            states: Rc::default(),
            made: Rc::default(),
            pending: None,
            live: None,
            swap: None,
            detail,
            offered,
            composer,
            _subscriptions: subscriptions,
        }
    }

    /// The composer's box.
    pub fn composer(&self) -> &Entity<TextareaState> {
        &self.composer
    }

    /// Sends what the box holds, as typed, in the mode the composer shows,
    /// and empties the box when the chats domain sent it.
    fn send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.composer.read(cx).value().to_string();
        let agent = self.agent;
        let Some(mode) = self
            .services
            .agents
            .read(cx)
            .agent(agent)
            .map(|held| self.mode(held, cx))
        else {
            return;
        };
        let sent = self
            .services
            .chats
            .update(cx, |chats, cx| chats.send_as(agent, text, mode, cx));
        if sent {
            self.composer
                .update(cx, |state, cx| state.set_value("", window, cx));
            cx.notify();
        }
    }

    /// The mode the composer shows for `agent`, this view's: the person's
    /// choice among the modes offered, else the one it opens on. What it
    /// shows is what it sends.
    fn mode(&self, agent: &Agent, cx: &App) -> TurnMode {
        self.services.chats.read(cx).mode(agent, &self.offered)
    }

    /// What choosing a mode does: it becomes the person's choice.
    fn on_mode(&self) -> OnMode {
        let (chats, agent) = (self.services.chats.downgrade(), self.agent);
        Rc::new(move |mode, _, cx| {
            let _ = chats.update(cx, |chats, cx| chats.set_mode(agent, mode, cx));
        })
    }

    /// Whether Send is on now: the chats domain would send the box's text.
    fn can_send(&self, cx: &App) -> bool {
        let text = self.composer.read(cx).value();
        self.services.chats.read(cx).may_send(self.agent, &text, cx)
    }

    /// The live reply's state: from the turn's first text until the turn's
    /// replies have parsed.
    pub fn live_state(&self) -> Option<&Entity<TextViewState>> {
        self.live.as_ref()
    }

    /// The person's sent text's state, until its stored message comes.
    pub fn pending_state(&self) -> Option<&Entity<TextViewState>> {
        self.pending.as_ref()
    }

    /// The stored message `seq`'s state, once its row was laid out (or, for
    /// a reply, taken while held).
    pub fn message_state(&self, seq: u64) -> Option<Entity<TextViewState>> {
        self.states.borrow().get(&seq).cloned()
    }

    /// How many text states the chat made.
    pub fn text_states_made(&self) -> usize {
        self.made.get()
    }

    fn take_event(&mut self, event: &ChatsEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            ChatsEvent::TurnBegan { .. } => self.turn_began(cx),
            ChatsEvent::Text { text, .. } => match &self.live {
                Some(live) => live.update(cx, |live, cx| live.push_str(text, cx)),
                None => self.live = Some(new_state(text, &self.made, cx)),
            },
            ChatsEvent::Taken { seqs, .. } => self.take_held(seqs, cx),
            ChatsEvent::Claimed { seq, .. } => {
                if let Some(pending) = self.pending.take() {
                    self.states.borrow_mut().insert(*seq, pending);
                }
            }
            ChatsEvent::TurnEnded { after, .. } => self.turn_ended(*after, cx),
            ChatsEvent::GaveBack { text, .. } => {
                self.pending = None;
                self.live = None;
                self.give_back(text, window, cx);
            }
            ChatsEvent::Dropped { .. } => {
                self.pending = None;
                self.live = None;
            }
        }
    }

    /// A sent text the daemon did not take: into an empty box as it is, with
    /// the caret after it, else on a new line after what the box holds, with
    /// the person's selection kept. What the box held stays its start, so the
    /// kept offsets still point where they did. The caret moves without
    /// taking focus.
    fn give_back(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.composer.update(cx, |state, cx| {
            let held = state.value();
            let (range, reversed) = (state.selected_range(), state.is_selection_reversed());
            let value = given_back(&held, text);
            let end = value.len();
            state.set_value(value, window, cx);
            if held.is_empty() {
                state.set_selected_range(end..end, cx);
            } else {
                state.set_selected_range_with_direction(range, reversed, cx);
            }
        });
        cx.notify();
    }

    /// A send began: a swap still waiting ends, and the sent text gets its
    /// state.
    fn turn_began(&mut self, cx: &mut Context<Self>) {
        self.swap = None;
        self.live = None;
        let text = self
            .services
            .chats
            .read(cx)
            .transcript(self.agent)
            .and_then(|transcript| transcript.pending_text())
            .map(mine_markdown);
        self.pending = text.map(|text| new_state(&text, &self.made, cx));
        self.sync_rows(cx);
    }

    /// Makes the state of each held reply among `seqs` that has none.
    fn take_held(&self, seqs: &[u64], cx: &mut Context<Self>) {
        let held = self
            .services
            .chats
            .read(cx)
            .transcript(self.agent)
            .map(Transcript::held)
            .unwrap_or_default();
        for seq in seqs.iter().filter(|seq| held.contains(seq)) {
            self.reply_state(*seq, cx);
        }
    }

    /// The stored reply `seq`'s state, made now when it has none.
    fn reply_state(&self, seq: u64, cx: &mut Context<Self>) -> Option<Entity<TextViewState>> {
        let chats = &self.services.chats;
        let text = |cx: &App| row_text(chats.read(cx).transcript(self.agent), seq, false);
        kept_state(&self.states, &self.made, seq, text, cx)
    }

    /// The turn ended: its replies are the stored ones after `after`. The
    /// live reply stands in for them until each has parsed, or for
    /// [`SWAP_WAIT`].
    fn turn_ended(&mut self, after: u64, cx: &mut Context<Self>) {
        self.pending = None;
        self.swap = None;
        let replies = replies_after(self.services.chats.read(cx).transcript(self.agent), after);
        let mut waiting = Vec::new();
        for seq in &replies {
            let state = self.reply_state(*seq, cx);
            waiting.extend(state.filter(|state| !parsed(state, cx)));
        }
        if self.live.is_none() || waiting.is_empty() {
            self.live = None;
            self.sync_rows(cx);
            return;
        }
        let parses = waiting
            .iter()
            .map(|state| cx.observe(state, |this, _, cx| this.swap_may_end(cx)))
            .collect();
        let bound = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SWAP_WAIT).await;
            let _ = this.update(cx, |this, cx| this.end_swap(cx));
        });
        self.swap = Some(Swap {
            replies,
            _parses: parses,
            _bound: bound,
        });
        self.sync_rows(cx);
    }

    /// Ends the swap once every reply it stands in for has parsed.
    fn swap_may_end(&mut self, cx: &mut Context<Self>) {
        let Some(swap) = &self.swap else {
            return;
        };
        let states = self.states.borrow();
        let all = swap
            .replies
            .iter()
            .all(|seq| states.get(seq).is_none_or(|state| parsed(state, cx)));
        drop(states);
        if all {
            self.end_swap(cx);
        }
    }

    /// The live reply gives way to the turn's replies.
    fn end_swap(&mut self, cx: &mut Context<Self>) {
        if self.swap.take().is_some() {
            self.live = None;
            self.sync_rows(cx);
            cx.notify();
        }
    }

    /// Lays the rows out again in the scroller when they changed, from the
    /// first that did.
    fn sync_rows(&mut self, cx: &mut Context<Self>) {
        let standing_in = self.swap.as_ref().map_or(&[][..], |swap| &swap.replies);
        let rows = rows(
            self.services.chats.read(cx).transcript(self.agent),
            standing_in,
        );
        if *self.rows == rows {
            return;
        }
        let same = self
            .rows
            .iter()
            .zip(&rows)
            .take_while(|(old, new)| old == new)
            .count();
        let (old, new) = (self.rows.len(), rows.len());
        self.scroller.update(cx, |scroller, cx| {
            scroller.splice(same..old, new - same, cx);
        });
        self.rows = Rc::new(rows);
    }

    /// The rows under the header: the transcript, an empty chat's lines once
    /// a read showed it empty, or room for them before that.
    fn body(&self, agent: &Agent, ready: bool, paint: &Paint) -> AnyElement {
        if !self.rows.is_empty() {
            let parts = RowParts {
                rows: self.rows.clone(),
                states: self.states.clone(),
                made: self.made.clone(),
                pending: self.pending.clone(),
                live: self.live.clone(),
                chats: self.services.chats.downgrade(),
                agent: self.agent,
                muted: paint.muted,
                muted_foreground: paint.muted_foreground,
                bubble: paint.bubble,
                bubble_text: paint.bubble_text,
            };
            transcript::list(&self.scroller, parts, paint.surface).into_any_element()
        } else if ready {
            transcript::empty(agent, paint.muted_foreground).into_any_element()
        } else {
            div().flex_1().min_h_0().into_any_element()
        }
    }
}

impl Render for ChatView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let agents = self.services.agents.read(cx);
        let Some(agent) = agents.agent(self.agent) else {
            return div().id(CHAT_ID).into_any_element();
        };
        let paint = Paint::new(&self.services, agent, cx);
        let chats = self.services.chats.read(cx);
        let ready = chats.ready(self.agent);
        let own_turn = chats
            .transcript(self.agent)
            .and_then(|transcript| transcript.live_text())
            .is_some();
        let status = status_line(agent.state, own_turn);
        let notice = chats.notice(self.agent).map(ChatNotice::text);
        let row = BottomRow {
            program: agent.program.name(),
            mode: self.mode(agent, cx),
            modes: self.offered.clone(),
        };
        v_flex()
            .id(CHAT_ID)
            .test_support()
            .size_full()
            .min_h_0()
            .child(header::header(agent, &self.detail, &paint))
            .child(self.body(agent, ready, &paint))
            .child(
                v_flex()
                    .flex_none()
                    .w_full()
                    .px_4()
                    .pb_2()
                    .gap_1()
                    .text_xs()
                    .when_some(status, |this, status| {
                        this.child(
                            Label::new(status)
                                .id(CHAT_STATUS_ID)
                                .text_color(paint.muted_foreground),
                        )
                    })
                    .when_some(notice, |this, notice| {
                        this.child(
                            Label::new(notice)
                                .id(CHAT_NOTICE_LINE_ID)
                                .text_color(paint.error),
                        )
                    }),
            )
            .child(composer::card(
                &self.composer,
                row,
                self.can_send(cx),
                composer::CardPaint {
                    surface: paint.muted,
                    foreground: paint.foreground,
                    muted_foreground: paint.muted_foreground,
                    accent: paint.accent,
                },
                cx.listener(|this, _: &ClickEvent, window, cx| this.send(window, cx)),
                self.on_mode(),
            ))
            .into_any_element()
    }
}
