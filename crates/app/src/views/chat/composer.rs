//! The chat's composer: a card around the box the person types in, and the
//! round button that sends what it holds.
//!
//! Enter sends and ⌘Enter too; Shift+Enter breaks the line. With
//! `submit_on_enter` the kit inserts no line on Enter, breaks the line on
//! Shift+Enter, and reports both as [`InputEvent::PressEnter`], so only an
//! unshifted or secondary one sends.

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{InputEvent, Textarea, TextareaState};
use gpui_kit::component::{h_flex, v_flex, Disableable as _, Icon, IconName, Sizable as _};
use gpui_kit::{
    div, App, AppContext as _, ClickEvent, Entity, Hsla, InteractiveElement as _, IntoElement,
    ParentElement as _, Styled as _, TestSupportExt as _, Window,
};

use super::{COMPOSER_ID, COMPOSER_INPUT_ID, SEND_ID};
use crate::chat_vm::SEND_LABEL;

/// The box grows from one row to this many, then scrolls.
const MAX_ROWS: usize = 8;

/// The colours the card paints with: the muted tier, its text, and the
/// agent's hue for the line along its bottom edge.
#[derive(Clone, Copy)]
pub(super) struct CardPaint {
    pub(super) surface: Hsla,
    pub(super) foreground: Hsla,
    pub(super) accent: Hsla,
}

/// The composer's box: it says `placeholder`, grows from one row to
/// [`MAX_ROWS`], leaves Enter to the chat, and starts with `draft`.
pub(super) fn new_box(
    placeholder: String,
    draft: Option<String>,
    window: &mut Window,
    cx: &mut App,
) -> Entity<TextareaState> {
    cx.new(|cx| {
        let state = TextareaState::new(window, cx)
            .auto_grow(1, MAX_ROWS)
            .submit_on_enter(true)
            .placeholder(placeholder);
        match draft {
            Some(draft) => state.default_value(draft),
            None => state,
        }
    })
}

/// Whether an event of the box sends: an Enter unshifted, or a secondary
/// one. Shift+Enter, which broke the line, does not.
pub(super) fn sends(event: &InputEvent) -> bool {
    matches!(event, InputEvent::PressEnter { secondary, shift } if *secondary || !*shift)
}

/// The card: the box, then the send button at its bottom right, on only
/// while `can_send`.
pub(super) fn card(
    state: &Entity<TextareaState>,
    can_send: bool,
    paint: CardPaint,
    on_send: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    v_flex()
        .id(COMPOSER_ID)
        .test_support()
        .flex_none()
        .mx_4()
        .mb_3()
        .px_3()
        .pt_2()
        .pb_2()
        .gap_1()
        .rounded_xl()
        .border_b_2()
        .border_color(paint.accent)
        .bg(paint.surface)
        .text_color(paint.foreground)
        .child(
            div()
                .id(COMPOSER_INPUT_ID)
                .test_support()
                .w_full()
                .child(Textarea::new(state).appearance(false)),
        )
        .child(
            h_flex().w_full().justify_end().child(
                Button::new(SEND_ID)
                    .icon(Icon::new(IconName::ArrowUp))
                    .primary()
                    .small()
                    .rounded_full()
                    .tooltip(SEND_LABEL)
                    .accessibility_label(SEND_LABEL)
                    .disabled(!can_send)
                    .on_click(on_send),
            ),
        )
}
