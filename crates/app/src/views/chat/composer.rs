//! The chat's composer: a card around the box the person types in, the mode
//! the message is sent in, and the round button that sends what it holds.
//!
//! Enter sends and ⌘Enter too; Shift+Enter breaks the line. With
//! `submit_on_enter` the kit inserts no line on Enter, breaks the line on
//! Shift+Enter, and reports both as [`InputEvent::PressEnter`], so only an
//! unshifted or secondary one sends.

use std::rc::Rc;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{InputEvent, Textarea, TextareaState};
use gpui_kit::component::label::Label;
use gpui_kit::component::menu::PopupMenuItem;
use gpui_kit::component::{h_flex, v_flex, Disableable as _, Icon, IconName, Sizable as _};
use gpui_kit::{
    div, App, AppContext as _, ClickEvent, ElementId, Entity, Hsla, InteractiveElement as _,
    IntoElement, ParentElement as _, Role, StatefulInteractiveElement as _, Styled as _,
    TestSupportExt as _, Window,
};
use smithagents_core::agent::TurnMode;

use super::{COMPOSER_ID, COMPOSER_INPUT_ID, COMPOSER_MODE_ID, COMPOSER_PROGRAM_ID, SEND_ID};
use crate::chat_vm::{mode_label, mode_meaning, SEND_LABEL};
use crate::views::overlay::dropdown_menu;

/// The box grows from one row to this many, then scrolls.
const MAX_ROWS: usize = 8;

/// The colours the card paints with: the muted tier, its text, the program's
/// quieter text, and the agent's hue for the line along its bottom edge.
#[derive(Clone, Copy)]
pub(super) struct CardPaint {
    pub(super) surface: Hsla,
    pub(super) foreground: Hsla,
    pub(super) muted_foreground: Hsla,
    pub(super) accent: Hsla,
}

/// The composer's box: it says `placeholder`, grows from one row to
/// [`MAX_ROWS`], leaves Enter to the chat, and starts with `draft`, the
/// caret after it.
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
        let Some(draft) = draft else {
            return state;
        };
        let mut state = state.default_value(draft);
        let end = state.value().len();
        state.set_selected_range(end..end, cx);
        state
    })
}

/// Whether an event of the box sends: an Enter unshifted, or a secondary
/// one. Shift+Enter, which broke the line, does not.
pub(super) fn sends(event: &InputEvent) -> bool {
    matches!(event, InputEvent::PressEnter { secondary, shift } if *secondary || !*shift)
}

/// What the card's bottom row shows at its left: the mode dropdown, on the
/// `mode` the composer shows and offering `modes`, then the agent's
/// `program`.
pub(super) struct BottomRow {
    pub program: &'static str,
    pub mode: TurnMode,
    pub modes: Vec<TurnMode>,
}

/// What choosing a mode in the dropdown does.
pub(super) type OnMode = Rc<dyn Fn(TurnMode, &mut Window, &mut App)>;

/// The card: the box, then a row with the mode dropdown and the agent's
/// program at its left (`row`) and the send button, on only while
/// `can_send`, at its right. A mode chosen goes to `on_mode`.
pub(super) fn card(
    state: &Entity<TextareaState>,
    row: BottomRow,
    can_send: bool,
    paint: CardPaint,
    on_send: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    on_mode: OnMode,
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
            h_flex()
                .w_full()
                .justify_between()
                .child(
                    h_flex()
                        .gap_2()
                        .child(mode_dropdown(&row, paint.muted_foreground, on_mode))
                        .child(
                            Label::new(row.program)
                                .id(COMPOSER_PROGRAM_ID)
                                .text_sm()
                                .text_color(paint.muted_foreground),
                        ),
                )
                .child(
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

/// The mode dropdown: the mode shown on its button, and an item for each
/// mode offered, the shown one checked. It is off when one mode is offered.
fn mode_dropdown(row: &BottomRow, muted_foreground: Hsla, on_mode: OnMode) -> impl IntoElement {
    let trigger = Button::new(COMPOSER_MODE_ID)
        .label(mode_label(row.mode))
        .ghost()
        .small()
        .dropdown_caret(true)
        .disabled(row.modes.len() < 2);
    let (shown, modes) = (row.mode, row.modes.clone());
    dropdown_menu(trigger, move |mut menu, _, _| {
        for &mode in &modes {
            let on_mode = on_mode.clone();
            menu = menu.item(
                mode_item(mode, muted_foreground)
                    .checked(mode == shown)
                    .on_click(move |_, window, cx| on_mode(mode, window, cx)),
            );
        }
        menu
    })
}

/// A mode's item: its name over what it does, in the quieter text. The kit
/// gives an element item's node no name, so the item carries its own: the
/// mode's name, and what it does as its description. Its two lines are
/// plain text, so a screen reader does not read them a second time.
fn mode_item(mode: TurnMode, muted_foreground: Hsla) -> PopupMenuItem {
    PopupMenuItem::element(move |_, _| {
        v_flex()
            .id(ElementId::Name(
                format!("{COMPOSER_MODE_ID}-{}", mode.word()).into(),
            ))
            .role(Role::Group)
            .test_support()
            .aria_label(mode_label(mode))
            .aria_description(mode_meaning(mode))
            .py_0p5()
            .child(div().text_sm().child(mode_label(mode)))
            .child(
                div()
                    .text_xs()
                    .text_color(muted_foreground)
                    .child(mode_meaning(mode)),
            )
    })
}
