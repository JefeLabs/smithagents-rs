//! The chat's header: the agent's state as the agents pane draws it, in a
//! ring of the agent's hue, its name, and its program with the runtime's
//! defaults for it. It has no ×: the tab has its own close.

use gpui_kit::component::h_flex;
use gpui_kit::component::label::Label;
use gpui_kit::{
    div, px, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, Styled as _,
    TestSupportExt as _,
};
use smithagents_core::agent::Agent;

use super::{Paint, CHAT_DETAIL_ID, CHAT_HEADER_ID, CHAT_RING_ID, CHAT_TITLE_ID};
use crate::view_models::{state_dot, state_kind};
use crate::views::agents::status_dot;

/// The ring's size, and the status dot's inside it, in px.
const RING: f32 = 16.;
const DOT: f32 = 8.;

/// The header for `agent`; `detail` is its program and defaults
/// ([`crate::chat_vm::header_detail`]).
pub(super) fn header(agent: &Agent, detail: &str, paint: &Paint) -> impl IntoElement {
    let dot = state_dot(state_kind(agent.state));
    h_flex()
        .id(CHAT_HEADER_ID)
        .test_support()
        .flex_none()
        .w_full()
        .min_w_0()
        .gap_2()
        .px_4()
        .py_2()
        .child(
            div()
                .id(CHAT_RING_ID)
                .test_support()
                .flex_none()
                .size(px(RING))
                .rounded_full()
                .border_2()
                .border_color(paint.accent)
                .flex()
                .items_center()
                .justify_center()
                .child(status_dot(dot, DOT, paint.dot)),
        )
        .child(
            Label::new(agent.name.clone())
                .id(CHAT_TITLE_ID)
                .text_sm()
                .font_weight(FontWeight::SEMIBOLD),
        )
        .child(
            Label::new(detail.to_owned())
                .id(CHAT_DETAIL_ID)
                .min_w_0()
                .text_xs()
                .text_color(paint.muted_foreground),
        )
}
