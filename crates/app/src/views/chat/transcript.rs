//! The chat's transcript: its rows, and the scroller's row renderer that
//! draws them.
//!
//! A stored row's text state comes from the cache the view shares with the
//! renderer; the renderer makes it the first time it lays the row out, so a
//! long transcript parses only the rows on screen. The renderer updates no
//! entity and notifies nothing.

use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::component::bubble::{Bubble, BubbleContent, BubbleVariant};
use gpui_kit::component::label::Label;
use gpui_kit::component::message::MessageAlignment;
use gpui_kit::component::message_scroller::{MessageScroller, MessageScrollerState};
use gpui_kit::component::text::{TextView, TextViewState};
use gpui_kit::component::v_flex;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, AnyElement, App, AppContext as _, ElementId, Entity, Hsla, InteractiveElement as _,
    IntoElement, ParentElement as _, Styled as _, TestSupportExt as _, WeakEntity,
};
use smithagents_core::agent::{Agent, TurnMode};
use smithagents_core::ids::AgentId;

use super::{
    message_row_id, mode_mark_id, parsed, States, CHAT_EMPTY_FIRST_ID, CHAT_EMPTY_ID,
    CHAT_EMPTY_SECOND_ID, CHAT_LIST_ID, CHAT_LIVE_ID, CHAT_PENDING_ID, CHAT_WORKING_ID,
};
use crate::chat_vm::{empty_lines, mine_markdown, mode_label, ChatItem, Transcript, WORKING};
use crate::shell_state::ChatsState;
use crate::views::model_text::{no_image, open_body_link};

/// Element id of the scroller inside [`CHAT_LIST_ID`].
const SCROLLER_ID: &str = "chat-scroller";

/// One drawn row of the chat.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Row {
    /// A stored message of the person's.
    Mine(u64),
    /// The person's sent text, before its stored message takes its place.
    Pending,
    /// A stored reply.
    Reply(u64),
    /// The live reply: while the turn streams, and in place of the turn's
    /// replies until their text has parsed.
    Live,
}

/// The rows of `transcript` in order, with the live reply drawn in place of
/// the replies `standing_in` names.
pub(super) fn rows(transcript: Option<&Transcript>, standing_in: &[u64]) -> Vec<Row> {
    let Some(transcript) = transcript else {
        return Vec::new();
    };
    let mut rows = Vec::new();
    let mut live_drawn = false;
    for item in transcript.items() {
        let row = match item {
            ChatItem::Mine { seq: Some(seq), .. } => Row::Mine(seq),
            ChatItem::Mine { seq: None, .. } => Row::Pending,
            ChatItem::Reply { seq, .. } if standing_in.contains(&seq) => {
                if std::mem::replace(&mut live_drawn, true) {
                    continue;
                }
                Row::Live
            }
            ChatItem::Reply { seq, .. } => Row::Reply(seq),
            ChatItem::Live { .. } => Row::Live,
        };
        rows.push(row);
    }
    rows
}

/// The drawn replies of `transcript` after `after`: those of a turn that
/// ended.
pub(super) fn replies_after(transcript: Option<&Transcript>, after: u64) -> Vec<u64> {
    let Some(transcript) = transcript else {
        return Vec::new();
    };
    transcript
        .items()
        .iter()
        .filter_map(|item| match item {
            ChatItem::Reply { seq, .. } if *seq > after => Some(*seq),
            _ => None,
        })
        .collect()
}

/// A text state of `text` as Markdown, counted in `made`.
pub(super) fn new_state(text: &str, made: &Cell<usize>, cx: &mut App) -> Entity<TextViewState> {
    made.set(made.get() + 1);
    cx.new(|cx| TextViewState::markdown(text, cx))
}

/// What the stored message `seq`'s row draws: its text, the person's as
/// [`mine_markdown`]. `None` for a message the transcript does not hold.
pub(super) fn row_text(transcript: Option<&Transcript>, seq: u64, mine: bool) -> Option<String> {
    let text = transcript?.text(seq)?;
    Some(if mine {
        mine_markdown(text)
    } else {
        text.to_owned()
    })
}

/// The stored message `seq`'s state: from `states`, or made now from
/// `text` and kept there.
pub(super) fn kept_state(
    states: &States,
    made: &Cell<usize>,
    seq: u64,
    text: impl FnOnce(&App) -> Option<String>,
    cx: &mut App,
) -> Option<Entity<TextViewState>> {
    let cached = states.borrow().get(&seq).cloned();
    if cached.is_some() {
        return cached;
    }
    let text = text(cx)?;
    let state = new_state(&text, made, cx);
    states.borrow_mut().insert(seq, state.clone());
    Some(state)
}

/// What the row renderer draws from: the rows as the view laid them out,
/// the shared cache, and the states the view keeps apart.
pub(super) struct RowParts {
    pub(super) rows: Rc<Vec<Row>>,
    pub(super) states: States,
    pub(super) made: Rc<Cell<usize>>,
    pub(super) pending: Option<Entity<TextViewState>>,
    pub(super) live: Option<Entity<TextViewState>>,
    pub(super) chats: WeakEntity<ChatsState>,
    pub(super) agent: AgentId,
    pub(super) muted: Hsla,
    pub(super) muted_foreground: Hsla,
    /// The person's bubbles: the Your messages background and text.
    pub(super) bubble: Hsla,
    pub(super) bubble_text: Hsla,
}

impl RowParts {
    fn row_at(&self, index: usize, cx: &mut App) -> AnyElement {
        match self.rows.get(index) {
            Some(Row::Mine(seq)) => {
                let state = self.stored(*seq, true, cx);
                self.mine(message_row_id(*seq), state, self.mark(*seq, cx))
            }
            Some(Row::Pending) => self.mine(CHAT_PENDING_ID.into(), self.pending.clone(), None),
            Some(Row::Reply(seq)) => reply(*seq, self.stored(*seq, false, cx)),
            Some(Row::Live) => live(self.live.as_ref(), self.muted_foreground, cx),
            None => div().into_any_element(),
        }
    }

    fn stored(&self, seq: u64, mine: bool, cx: &mut App) -> Option<Entity<TextViewState>> {
        let chats = self.chats.upgrade()?;
        let text = |cx: &App| row_text(chats.read(cx).transcript(self.agent), seq, mine);
        kept_state(&self.states, &self.made, seq, text, cx)
    }

    /// The person's message: a bubble in the Your messages colours at the
    /// trailing edge, and its `mark` under it when it has one. Its text view
    /// takes the bubble's text colour.
    fn mine(
        &self,
        id: ElementId,
        state: Option<Entity<TextViewState>>,
        mark: Option<AnyElement>,
    ) -> AnyElement {
        v_flex()
            .id(id)
            .test_support()
            .w_full()
            .gap_1()
            .child(
                Bubble::new()
                    .with_variant(BubbleVariant::Muted)
                    .alignment(MessageAlignment::End)
                    .content(
                        BubbleContent::new()
                            .bg(self.bubble)
                            .text_color(self.bubble_text),
                    )
                    .when_some(state, |this, state| this.child(text_view(&state))),
            )
            .children(mark)
            .into_any_element()
    }

    /// The mark under the person's stored message `seq`: for one sent in
    /// Ask or Plan only.
    fn mark(&self, seq: u64, cx: &App) -> Option<AnyElement> {
        let chats = self.chats.upgrade()?;
        let mode = chats.read(cx).transcript(self.agent)?.mode_of(seq)?;
        (mode != TurnMode::Agent).then(|| mode_mark(seq, mode, self.muted, self.muted_foreground))
    }
}

/// The mark of the person's message `seq`, sent in `mode`: the mode's name,
/// small, on the muted tier, at the trailing edge under the bubble.
fn mode_mark(seq: u64, mode: TurnMode, muted: Hsla, muted_foreground: Hsla) -> AnyElement {
    Label::new(mode_label(mode))
        .id(mode_mark_id(seq))
        .self_end()
        .px_1p5()
        .rounded_sm()
        .bg(muted)
        .text_xs()
        .text_color(muted_foreground)
        .into_any_element()
}

/// A chat text: model output's rules for images and links, no fade-in.
fn text_view(state: &Entity<TextViewState>) -> TextView {
    TextView::new(state)
        .selectable(true)
        .stream_fade(false)
        .image_source(no_image)
        .on_link_click(open_body_link)
}

/// A stored reply: full width, no bubble.
fn reply(seq: u64, state: Option<Entity<TextViewState>>) -> AnyElement {
    div()
        .id(message_row_id(seq))
        .test_support()
        .w_full()
        .min_w_0()
        .when_some(state, |this, state| this.child(text_view(&state)))
        .into_any_element()
}

/// The live reply: `Working…` until its state has parsed, then its text.
fn live(state: Option<&Entity<TextViewState>>, muted_foreground: Hsla, cx: &App) -> AnyElement {
    let row = div().id(CHAT_LIVE_ID).test_support().w_full().min_w_0();
    match state.filter(|state| parsed(state, cx)) {
        Some(state) => row.child(text_view(state)),
        None => row.child(
            Label::new(WORKING)
                .id(CHAT_WORKING_ID)
                .text_color(muted_foreground),
        ),
    }
    .into_any_element()
}

/// The transcript: a scroller over the rows that follows the tail, with the
/// kit's jump button and a bottom fade into the center's `surface`.
pub(super) fn list(
    scroller: &Entity<MessageScrollerState>,
    parts: RowParts,
    surface: Hsla,
) -> impl IntoElement {
    div()
        .id(CHAT_LIST_ID)
        .test_support()
        .flex_1()
        .min_h_0()
        .w_full()
        .text_sm()
        .child(
            MessageScroller::new(SCROLLER_ID, scroller.clone(), move |index, _, cx| {
                parts.row_at(index, cx)
            })
            .with_bottom_fade(surface)
            .size_full(),
        )
}

/// An empty chat: whom to say something to, and the session it resumes.
pub(super) fn empty(agent: &Agent, muted_foreground: Hsla) -> impl IntoElement {
    let (first, second) = empty_lines(agent);
    v_flex()
        .id(CHAT_EMPTY_ID)
        .test_support()
        .flex_1()
        .min_h_0()
        .w_full()
        .items_center()
        .justify_center()
        .gap_1()
        .child(Label::new(first).id(CHAT_EMPTY_FIRST_ID).text_sm())
        .child(
            Label::new(second)
                .id(CHAT_EMPTY_SECOND_ID)
                .text_xs()
                .text_color(muted_foreground),
        )
}
