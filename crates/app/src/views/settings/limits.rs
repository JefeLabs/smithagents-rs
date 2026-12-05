//! The Limits section, the last of the pane: the limits that hold the queue,
//! captioned "Hold the queue while", their two help lines, and what the
//! daemon measures now.

use chrono::Utc;
use gpui_kit::component::button::Button;
use gpui_kit::component::label::Label;
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenu};
use gpui_kit::component::{h_flex, v_flex, Disableable as _, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, Context, ElementId, Entity, InteractiveElement as _, IntoElement, ParentElement as _,
    Render, Role, StatefulInteractiveElement as _, Styled as _, Subscription, TestSupportExt as _,
    WeakEntity, Window,
};
use smithagents_core::intent::AgentDefaults;
use smithagents_core::limits::Limits;

use super::agent_defaults::{menu_entry, DefaultsControl, DefaultsCoordinator, UNAVAILABLE_LABEL};
use super::radio_group::{caption, Paint};
use crate::limits_vm::{
    now_lines, LimitField, NowLine, BUDGETS_HELP, LIMITS_CAPTION, LIMITS_HELP, NOW_CAPTION,
};
use crate::model::Connection;
use crate::shell_state::{AppearanceState, ConnectionState, IntentsState};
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

fn limit_group_id(field: LimitField) -> ElementId {
    ElementId::Name(format!("{}-group", field.id()).into())
}

pub(super) struct LimitsSection {
    appearance: Entity<AppearanceState>,
    intents: Entity<IntentsState>,
    connection: Entity<ConnectionState>,
    coordinator: Entity<DefaultsCoordinator>,
    _subscriptions: Vec<Subscription>,
}

impl LimitsSection {
    pub(super) fn new(
        appearance: Entity<AppearanceState>,
        intents: Entity<IntentsState>,
        connection: Entity<ConnectionState>,
        coordinator: Entity<DefaultsCoordinator>,
        cx: &mut Context<Self>,
    ) -> Self {
        let subscriptions = vec![
            cx.observe(&appearance, |_, _, cx| cx.notify()),
            cx.observe(&intents, |_, _, cx| cx.notify()),
            cx.observe(&connection, |_, _, cx| cx.notify()),
            cx.observe(&coordinator, |_, _, cx| cx.notify()),
        ];
        Self {
            appearance,
            intents,
            connection,
            coordinator,
            _subscriptions: subscriptions,
        }
    }
}

impl Render for LimitsSection {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let paint = Paint::new(self.appearance.read(cx).native_theme(), cx);
        let intents = self.intents.read(cx);
        let conn = self.connection.read(cx);
        let limits = intents
            .agent_defaults()
            .map(|defaults| defaults.limits.clone().without_zeros());
        let now = match (conn.connection(), intents.limits()) {
            (Connection::Connected, Some(status)) => Some(now_lines(
                status,
                &limits.clone().unwrap_or_default(),
                conn.now().with_timezone(&Utc),
                &*conn.zone(),
            )),
            _ => None,
        };
        let coord_ref = self.coordinator.read(cx);
        let busy = coord_ref.busy();
        let coord = self.coordinator.downgrade();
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
            .children(LimitField::ALL.map(|field| {
                let error = coord_ref.error_line(DefaultsControl::Limit(field), &paint);
                limit_row(field, limits.as_ref(), busy, error, &paint, &coord)
            }))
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
            .when_some(now, |this, lines| this.child(now_block(lines, &paint)))
    }
}

fn limit_row(
    field: LimitField,
    limits: Option<&Limits>,
    busy: Option<DefaultsControl>,
    error: Option<impl IntoElement>,
    paint: &Paint,
    coord: &WeakEntity<DefaultsCoordinator>,
) -> impl IntoElement {
    let control = DefaultsControl::Limit(field);
    let current = limits.map(|limits| field.value(limits));
    let label = current.map_or_else(
        || UNAVAILABLE_LABEL.to_owned(),
        |value| field.value_label(value),
    );
    let coord = coord.clone();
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
                        .dropdown_menu(move |menu, _, _| limit_menu(menu, field, current, &coord)),
                ),
        )
        .children(error)
}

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

fn limit_menu(
    mut menu: PopupMenu,
    field: LimitField,
    current: Option<Option<u64>>,
    coord: &WeakEntity<DefaultsCoordinator>,
) -> PopupMenu {
    let choices = std::iter::once(None).chain(field.offered().iter().copied().map(Some));
    for choice in choices {
        let coord = coord.clone();
        menu = menu.item(
            menu_entry(limit_item_id(field, choice), field.value_label(choice))
                .checked(current == Some(choice))
                .on_click(move |_, window, cx| {
                    let _ = coord.update(cx, |coord, cx| {
                        let Some(stored) = coord.stored_defaults(cx) else {
                            return;
                        };
                        let defaults = AgentDefaults {
                            limits: field.with(&stored.limits, choice),
                            ..stored
                        };
                        coord.set_defaults(DefaultsControl::Limit(field), defaults, window, cx);
                    });
                }),
        );
    }
    menu
}
