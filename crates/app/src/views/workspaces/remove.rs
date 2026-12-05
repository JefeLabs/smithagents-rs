//! The question a Workspace's `Remove…` asks before it leaves the list
//! ([`confirm_remove`]).
//!
//! It is the "Close agent" confirmation's kind (`views/agents/close.rs`): an
//! alert dialog drawn over the page whose safe choice is the default. It
//! opens with the focus on Cancel, and Enter, which gpui-base binds to the
//! dialog's `Confirm` (running `on_ok`), dismisses it like Cancel. Escape
//! dismisses it, and only it: the page stays. Only the danger `Remove`
//! button removes, and it removes from the list only; the text says what
//! stays on disk. Once it closes, the page has the focus again, or the open
//! form's field (the root's guards).

use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::dialog::DialogFooter;
use gpui_kit::component::label::Label;
use gpui_kit::component::{ActiveTheme as _, WindowExt as _};
use gpui_kit::{App, ParentElement as _, Styled as _, WeakEntity, Window};

use super::WorkspacesPage;
use crate::workspace_vm::{remove_title, CANCEL_LABEL, REMOVE_BUTTON};
use crate::workspaces::WorkspaceId;

/// Element id of the question's title, `Remove <name> from this app?`.
pub const REMOVE_TITLE_ID: &str = "workspace-remove-title";
/// Element id of the question's text: what stays on disk.
pub const REMOVE_DESCRIPTION_ID: &str = "workspace-remove-description";
/// Element id of the question's `Cancel`, which has the focus.
pub const REMOVE_CANCEL_ID: &str = "workspace-remove-cancel";
/// Element id of the question's `Remove`.
pub const REMOVE_CONFIRM_ID: &str = "workspace-remove-confirm";

/// Asks before Workspace `id`, named `name` as shown, leaves the list:
/// "Remove <name> from this app?" with `text`, what its card says stays of
/// each runtime ([`WorkspaceRowVm::remove_text`]), Cancel (focused, and
/// what Enter does) and a danger "Remove", the only way to remove.
///
/// [`WorkspaceRowVm::remove_text`]: crate::workspace_vm::WorkspaceRowVm::remove_text
pub(super) fn confirm_remove(
    page: WeakEntity<WorkspacesPage>,
    id: WorkspaceId,
    name: &str,
    text: String,
    window: &mut Window,
    cx: &mut App,
) {
    let title = remove_title(name);
    let cancel_focus = cx.focus_handle();
    // The builder runs again whenever the dialog layer rebuilds; focus only
    // on the first run, so a rebuild never steals the focus back.
    let first_build = Rc::new(Cell::new(true));
    crate::views::overlay::open_alert_dialog(window, cx, move |alert, window, cx| {
        if first_build.replace(false) {
            cancel_focus.focus(window, cx);
        }
        let (page, id) = (page.clone(), id.clone());
        alert
            .title(
                Label::new(title.clone())
                    .id(REMOVE_TITLE_ID)
                    .text_color(cx.theme().popover_foreground),
            )
            .description(
                Label::new(text.clone())
                    .id(REMOVE_DESCRIPTION_ID)
                    .text_color(cx.theme().muted_foreground),
            )
            // Enter dispatches the dialog's `Confirm`, which runs this: here it
            // dismisses, like Cancel. Returning `true` closes the dialog.
            .on_ok(|_, _, _| true)
            .footer(
                DialogFooter::new()
                    .child(
                        Button::new(REMOVE_CANCEL_ID)
                            .label(CANCEL_LABEL)
                            .outline()
                            .track_focus(&cancel_focus)
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    )
                    .child(
                        Button::new(REMOVE_CONFIRM_ID)
                            .label(REMOVE_BUTTON)
                            .danger()
                            .on_click(move |_, window, cx| {
                                let _ = page
                                    .update(cx, |page, cx| page.remove_confirmed(id.clone(), cx));
                                window.close_dialog(cx);
                            }),
                    ),
            )
    });
}
