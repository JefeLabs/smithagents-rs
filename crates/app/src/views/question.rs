//! A question the app asks before it does something ([`ask`]): an alert
//! dialog with a title, a text, `Cancel` and a confirm button, which is the
//! only way to go ahead. The Intents pane's questions and the Record pane's
//! use it.
//!
//! Two rules make it safe, and they are kept here once:
//!
//! - `Cancel` has the focus when the question opens, and only then. The
//!   dialog layer runs the builder again whenever it rebuilds, so focusing
//!   at every run would pull the focus back to `Cancel` from wherever the
//!   person moved it.
//! - Enter is `Cancel`. gpui-base binds Enter, in the dialog's key context,
//!   to the dialog's `Confirm` action, which runs `on_ok`; here that only
//!   dismisses. Only the confirm button goes ahead: a click on it, or Space
//!   once the person has moved the focus to it. A question that starts a
//!   command (`confirm_ignores_enter`) goes further: with the focus on the
//!   confirm button Enter does nothing at all.
//!
//! However the question closes, the kit gives the focus back to what had it
//! when it opened.

use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::dialog::DialogFooter;
use gpui_kit::component::label::Label;
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::{App, ParentElement as _, SharedString, Styled as _, Window};

use crate::views::keys::without_enter;
use crate::views::overlay;

const CANCEL_LABEL: &str = "Cancel";

/// What a question says, with the element ids of its parts.
pub(crate) struct Question {
    pub(crate) title_id: &'static str,
    pub(crate) title: SharedString,
    pub(crate) description_id: &'static str,
    pub(crate) description: SharedString,
    pub(crate) cancel_id: &'static str,
    pub(crate) confirm_id: &'static str,
    /// The confirm button's label.
    pub(crate) confirm: SharedString,
    /// Enter never goes ahead with the confirm button: with the focus on it
    /// (a Tab from `Cancel`), Enter does nothing, not even closing the
    /// question, and only a click, or Space, goes ahead. A question that
    /// starts something that runs a command sets it; the others close on
    /// Enter, as the module doc says.
    pub(crate) confirm_ignores_enter: bool,
}

/// Asks `question`: its title and text as `Label`s, `Cancel` (focused, and
/// what Enter does) and its confirm button, a primary one, the only way to
/// `go_ahead`. Either button closes the question.
pub(crate) fn ask(
    question: Question,
    go_ahead: impl Fn(&mut Window, &mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) {
    let Question {
        title_id,
        title,
        description_id,
        description,
        cancel_id,
        confirm_id,
        confirm,
        confirm_ignores_enter,
    } = question;
    let go_ahead = Rc::new(go_ahead);
    let cancel_focus = cx.focus_handle();
    // The builder runs again whenever the dialog layer rebuilds; focus only
    // on the first run, so a rebuild never steals the focus back.
    let first_build = Rc::new(Cell::new(true));
    overlay::open_alert_dialog(window, cx, move |alert, window, cx| {
        use gpui_kit::component::WindowExt as _;
        if first_build.replace(false) {
            cancel_focus.focus(window, cx);
        }
        let go_ahead = go_ahead.clone();
        let confirm_button = Button::new(confirm_id)
            .label(confirm.clone())
            .primary()
            .on_click(move |_, window, cx| {
                go_ahead(window, cx);
                window.close_dialog(cx);
            });
        let confirm_button = if confirm_ignores_enter {
            without_enter(confirm_button)
        } else {
            confirm_button
        };
        alert
            .title(
                Label::new(title.clone())
                    .id(title_id)
                    .text_color(cx.theme().popover_foreground),
            )
            .description(
                Label::new(description.clone())
                    .id(description_id)
                    .text_color(cx.theme().muted_foreground),
            )
            // Enter dispatches the dialog's `Confirm`, which runs this: here it
            // dismisses, like Cancel. Returning `true` closes the dialog.
            .on_ok(|_, _, _| true)
            .footer(
                DialogFooter::new()
                    .child(
                        Button::new(cancel_id)
                            .label(CANCEL_LABEL)
                            .outline()
                            .track_focus(&cancel_focus)
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    )
                    .child(confirm_button),
            )
    });
}
