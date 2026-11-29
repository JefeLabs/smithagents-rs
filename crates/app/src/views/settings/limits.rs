//! The Limits section, the last of the pane: the limits that hold the queue,
//! captioned "Hold the queue while", their two help lines, and what the
//! daemon measures now.
//!
//! Each limit is a small outline button that shows its value and opens a
//! menu: "Off", then the values offered ([`LimitField::offered`]; the plan's
//! limit is "Off" and "On"), the current one checked. A stored value that is
//! not offered (set through the API) is shown as it is with no entry checked,
//! and stays until the user picks another.
//!
//! The limits are part of the agent defaults record, which the daemon
//! replaces whole, so a choice sends the record the model has with that one
//! value changed, as the queue limit of Agent defaults does
//! ([`super::agent_defaults`] sends both). Nothing is optimistic, and one
//! change is in flight for the record across the two sections: until the
//! daemon's answer reaches the model (`Action::AgentDefaultsLoaded`) every
//! limit and the queue limit keep their labels and are disabled, and the one
//! sent shows loading. A refusal, or no answer within the command timeout,
//! shows under the control that sent it. While the model has no defaults
//! every limit is disabled and reads "Unavailable", and the help line says
//! the app is not connected.
//!
//! Under the help lines, while connected and once the daemon's status is
//! loaded, the `Now` block: the machine's numbers, the tokens of today and
//! this week, and the plan's windows, as [`now_lines`] reads them against
//! the stored limits, with times in the app's zone.

use chrono::Utc;
use gpui_kit::component::button::Button;
use gpui_kit::component::label::Label;
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenu};
use gpui_kit::component::{h_flex, v_flex, Disableable as _, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, Context, ElementId, InteractiveElement as _, IntoElement, ParentElement as _, Role,
    StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, WeakEntity,
};
use smithagents_core::intent::AgentDefaults;
use smithagents_core::limits::Limits;

use super::agent_defaults::{menu_entry, DefaultsControl, UNAVAILABLE_LABEL};
use super::{caption, Paint, SettingsPane};
use crate::limits_vm::{
    now_lines, LimitField, NowLine, BUDGETS_HELP, LIMITS_CAPTION, LIMITS_HELP, NOW_CAPTION,
};
use crate::model::Connection;
use crate::view_models::NOT_CONNECTED_TEXT;

/// Element id of the limits' caption, "Hold the queue while".
pub const LIMITS_CAPTION_ID: &str = "limits-caption";
/// Element id of the help line under the limits.
pub const LIMITS_HELP_ID: &str = "limits-help";
/// Element id of the help line of the token budgets.
pub const BUDGETS_HELP_ID: &str = "limits-budgets-help";
/// Element id of the `Now` block, a group named "Now"; each of its lines
/// is a label with its [`NowLine`] id.
pub const LIMITS_NOW_ID: &str = "limits-now";

/// A limit's menu entry: "<field id>-off", "<field id>-<value>", the plan's
/// "limit-plan-on".
pub fn limit_item_id(field: LimitField, value: Option<u64>) -> ElementId {
    let stem = field.id();
    ElementId::Name(match (field, value) {
        (_, None) => format!("{stem}-off").into(),
        (LimitField::Plan, Some(_)) => format!("{stem}-on").into(),
        (_, Some(value)) => format!("{stem}-{value}").into(),
    })
}

/// The line under a limit's control that says why its change failed:
/// "<field id>-error".
pub fn limit_error_id(field: LimitField) -> ElementId {
    ElementId::Name(format!("{}-error", field.id()).into())
}

/// The group that holds a limit's control, named by its caption.
fn limit_group_id(field: LimitField) -> ElementId {
    ElementId::Name(format!("{}-group", field.id()).into())
}

impl SettingsPane {
    pub(super) fn limits_content(&self, paint: &Paint, cx: &Context<Self>) -> impl IntoElement {
        let state = self.state.read(cx);
        let model = state.model();
        // `0` is off on the wire.
        let limits = model
            .agent_defaults()
            .map(|defaults| defaults.limits.clone().without_zeros());
        let now = match (model.connection(), model.limits()) {
            (Connection::Connected, Some(status)) => Some(now_lines(
                status,
                &limits.clone().unwrap_or_default(),
                state.now().with_timezone(&Utc),
                &*state.zone(),
            )),
            _ => None,
        };
        let busy = self.defaults_command.as_ref().map(|(control, _)| *control);
        let pane = cx.entity().downgrade();
        v_flex()
            .w_full()
            .gap_1p5()
            .child(
                Label::new(LIMITS_CAPTION)
                    .id(LIMITS_CAPTION_ID)
                    .text_xs()
                    .font_weight(gpui_kit::FontWeight::MEDIUM)
                    .text_color(paint.muted_foreground),
            )
            .children(
                LimitField::ALL
                    .map(|field| self.limit_row(field, limits.as_ref(), busy, paint, &pane)),
            )
            .child(
                Label::new(if limits.is_some() {
                    LIMITS_HELP
                } else {
                    NOT_CONNECTED_TEXT
                })
                .id(LIMITS_HELP_ID)
                .text_xs()
                .text_color(paint.muted_foreground),
            )
            .child(
                Label::new(BUDGETS_HELP)
                    .id(BUDGETS_HELP_ID)
                    .text_xs()
                    .text_color(paint.muted_foreground),
            )
            .when_some(now, |this, lines| this.child(now_block(lines, paint)))
    }

    /// One limit: its caption and its button, in a group the caption names,
    /// then the line that says why its last change failed.
    fn limit_row(
        &self,
        field: LimitField,
        limits: Option<&Limits>,
        busy: Option<DefaultsControl>,
        paint: &Paint,
        pane: &WeakEntity<SettingsPane>,
    ) -> impl IntoElement {
        let control = DefaultsControl::Limit(field);
        let current = limits.map(|limits| field.value(limits));
        let label = current.map_or_else(
            || UNAVAILABLE_LABEL.to_owned(),
            |value| field.value_label(value),
        );
        let pane = pane.clone();
        v_flex()
            .w_full()
            .gap_1()
            .child(
                h_flex()
                    .id(limit_group_id(field))
                    .role(Role::Group)
                    .test_support()
                    .aria_label(field.label())
                    .w_full()
                    .gap_2()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_sm()
                            .text_color(paint.foreground)
                            .child(field.label()),
                    )
                    .child(
                        Button::new(field.id())
                            .label(label)
                            .outline()
                            .small()
                            .flex_none()
                            .dropdown_caret(true)
                            .loading(busy == Some(control))
                            .disabled(busy.is_some() || current.is_none())
                            .dropdown_menu(move |menu, _, _| {
                                limit_menu(menu, field, current, &pane)
                            }),
                    ),
            )
            .children(self.error_line(control, paint))
    }
}

/// The `Now` block: its caption, then one label per line.
fn now_block(lines: Vec<NowLine>, paint: &Paint) -> impl IntoElement {
    v_flex()
        .id(LIMITS_NOW_ID)
        .role(Role::Group)
        .test_support()
        .aria_label(NOW_CAPTION)
        .w_full()
        .gap_1()
        .mt_2()
        .child(caption(NOW_CAPTION, paint))
        .children(lines.into_iter().map(|line| {
            Label::new(line.text)
                .id(ElementId::Name(line.id.into()))
                .text_xs()
                .text_color(paint.foreground)
        }))
}

/// A limit's menu: "Off", then the values offered, the current value
/// checked (none when the stored value is not offered).
fn limit_menu(
    mut menu: PopupMenu,
    field: LimitField,
    current: Option<Option<u64>>,
    pane: &WeakEntity<SettingsPane>,
) -> PopupMenu {
    let choices = std::iter::once(None).chain(field.offered().iter().copied().map(Some));
    for choice in choices {
        let pane = pane.clone();
        menu = menu.item(
            menu_entry(limit_item_id(field, choice), field.value_label(choice))
                .checked(current == Some(choice))
                .on_click(move |_, window, cx| {
                    let _ = pane.update(cx, |pane, cx| {
                        let Some(stored) = pane.stored_defaults(cx) else {
                            return;
                        };
                        let defaults = AgentDefaults {
                            limits: field.with(&stored.limits, choice),
                            ..stored
                        };
                        pane.set_defaults(DefaultsControl::Limit(field), defaults, window, cx);
                    });
                }),
        );
    }
    menu
}
