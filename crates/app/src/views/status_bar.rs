//! The status bar across the bottom of the window, under every other region.
//!
//! Three zones in one row: the left shows the limits, the center shows one
//! status message, the right shows the version. The left and right zones
//! share the row's spare room equally, so the message is centered in the
//! window while it fits; a long one is truncated with an ellipsis and never
//! reaches the right zone, whose content is never squeezed. (The update chip
//! lives in the title bar, not here.)
//!
//! The left zone, while the app is connected, shows the machine's numbers
//! the daemon last measured ("CPU 42% · Memory 6.1 GB free · Disk 120 GB
//! free", a number that is not known left out), or, while an intent is
//! Queued under a limit that holds every intent, that hold in `status-warn`
//! ("Queue held: CPU use is at 91%"); see [`limits_zone`]. Its text never
//! widens the zone: when there is no room it is cut with an ellipsis, so
//! the message stays centered and is never covered.
//!
//! The bar is a `Region` landmark named "Status bar"; the message and the
//! limits are `Status` nodes, like the connection banner. This GPUI version
//! cannot mark a live region, so assistive technology does not announce a
//! message when it changes; it is only read when the node is visited (a
//! recorded follow-up).
//!
//! [`limits_zone`]: crate::limits_vm::limits_zone

use gpui_kit::component::h_flex;
use gpui_kit::{
    div, px, rems, App, InteractiveElement as _, IntoElement, ParentElement as _, Role,
    StatefulInteractiveElement as _, Styled as _, TestSupportExt as _,
};
use smithagents_theme::native::NativeTheme;

use crate::layout_store::STATUS_BAR_HEIGHT_REMS;
use crate::limits_vm::LimitsZoneVm;
use crate::theme_adapter::{region_paint, token_paint, Region};
use crate::view_models::{version_text, StatusKind, StatusMessage};

/// Element id of the bar.
pub const STATUS_BAR_ID: &str = "status-bar";
/// Element id of the limits in the left zone (absent when there are none).
pub const STATUS_LIMITS_ID: &str = "status-limits";
/// Element id of the message (its container; absent when there is none).
pub const STATUS_MESSAGE_ID: &str = "status-message";
/// Element id of the message's text.
pub const STATUS_TEXT_ID: &str = "status-text";
/// Element id of the dot before an error message.
pub const STATUS_ERROR_DOT_ID: &str = "status-error-dot";
/// Element id of the version text.
pub const STATUS_VERSION_ID: &str = "status-version";
/// Element id of the right zone (the version).
pub const STATUS_RIGHT_ID: &str = "status-right";
/// The accessible name of the bar.
pub const STATUS_BAR_LABEL: &str = "Status bar";

const DOT: f32 = 6.;

/// Draws the bar, with the limits' left zone when there is one.
pub fn status_bar(
    message: Option<StatusMessage>,
    limits: Option<LimitsZoneVm>,
    native: Option<&NativeTheme>,
    cx: &App,
) -> impl IntoElement {
    let (surface, foreground) = region_paint(native, Region::BottomBar, cx);

    let left = limits.map(|limits| {
        let color = if limits.held {
            token_paint(native, "status-warn", cx)
        } else {
            foreground
        };
        div()
            .id(STATUS_LIMITS_ID)
            .role(Role::Status)
            .test_support()
            .aria_label(limits.text.clone())
            .min_w_0()
            .truncate()
            .text_color(color)
            .child(limits.text)
    });

    let center = message.map(|message| {
        let error_dot = (message.kind == StatusKind::Error).then(|| {
            div()
                .id(STATUS_ERROR_DOT_ID)
                .test_support()
                .flex_none()
                .size(px(DOT))
                .rounded_full()
                .bg(token_paint(native, "status-error", cx))
        });
        h_flex()
            .id(STATUS_MESSAGE_ID)
            .role(Role::Status)
            .test_support()
            .aria_label(message.text.clone())
            .flex_shrink(1.)
            .min_w_0()
            .items_center()
            .gap_1p5()
            .children(error_dot)
            .child(
                div()
                    .id(STATUS_TEXT_ID)
                    .test_support()
                    .min_w_0()
                    .truncate()
                    .child(message.text),
            )
    });

    h_flex()
        .id(STATUS_BAR_ID)
        .role(Role::Region)
        .test_support()
        .aria_label(STATUS_BAR_LABEL)
        .flex_none()
        .w_full()
        .h(rems(STATUS_BAR_HEIGHT_REMS))
        .items_center()
        .gap_2()
        .px_2()
        .overflow_hidden()
        .bg(surface)
        .text_color(foreground)
        .text_xs()
        // Shares the spare room with the right zone whatever its text, so
        // the center stays centered in the window; a text with no room is
        // cut.
        .child(
            h_flex()
                .flex_1()
                .flex_basis(px(0.))
                .min_w_0()
                .h_full()
                .items_center()
                .overflow_hidden()
                .children(left),
        )
        .child(
            h_flex()
                .flex_shrink(1.)
                .min_w_0()
                .justify_center()
                .overflow_hidden()
                .children(center),
        )
        .child(
            h_flex()
                .id(STATUS_RIGHT_ID)
                .test_support()
                .flex_1()
                .flex_basis(px(0.))
                .justify_end()
                .items_center()
                .gap_2()
                .whitespace_nowrap()
                .child(
                    div()
                        .id(STATUS_VERSION_ID)
                        .test_support()
                        .flex_none()
                        .child(version_text(smithagents_core::VERSION)),
                ),
        )
}
