//! Key rules the views that start or approve something share.

use gpui_kit::component::button::Button;
use gpui_kit::component::dialog::Confirm;
use gpui_kit::InteractiveElement as _;

/// `button`, which an Enter keystroke never goes ahead with: Enter is neither
/// a click on it nor the dialog's `Confirm` (which closes the dialog). Only a
/// click, or Space once the focus is on it, does.
pub(crate) fn without_enter(button: Button) -> Button {
    button
        .capture_key_down(|event, _, cx| {
            if event.keystroke.key == "enter" {
                cx.stop_propagation();
            }
        })
        .capture_action(|_: &Confirm, _, cx| cx.stop_propagation())
}
