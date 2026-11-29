//! The Agent defaults section: "Agents working at once", the limit on agents
//! replying at the same time (the daemon queues intents beyond it), then the
//! limits that hold the queue, captioned "Hold the queue while", and what
//! the daemon measures now.
//!
//! Each control is a small outline button that shows the current value and
//! opens a menu, the current value checked: the queue limit offers "No
//! limit", then 1 to 16; a limit offers "Off", then its values
//! ([`LimitField::offered`]; the plan's limit is "Off" and "On"). A stored
//! value that is not offered (set through the API) is shown as it is with
//! no entry checked, and stays until the user picks another.
//!
//! The daemon replaces the whole defaults record, so a choice sends the
//! record the model has with that one value changed, through the intent
//! commands. Nothing is optimistic, and one change is in flight for the
//! whole section: until the daemon's answer reaches the model
//! (`Action::AgentDefaultsLoaded`) every control keeps its label and is
//! disabled, and the one sent shows loading. A refusal, or no answer within
//! the command timeout, shows under the control that sent it. While the
//! model has no defaults every control is disabled, reads "Unavailable", and
//! the help line says so.
//!
//! Under the help lines, while connected and once the daemon's status is
//! loaded, the `Now` block: the machine's numbers, the tokens of today and
//! this week, and the plan's windows, as [`now_lines`] reads them against
//! the stored limits, with times in the app's zone.

use chrono::Utc;
use gpui_kit::component::button::Button;
use gpui_kit::component::label::Label;
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenu, PopupMenuItem};
use gpui_kit::component::{h_flex, v_flex, Disableable as _, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, App, Context, ElementId, InteractiveElement as _, IntoElement, ParentElement as _, Role,
    StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, WeakEntity, Window,
};
use smithagents_core::intent::AgentDefaults;
use smithagents_core::limits::Limits;

use super::{caption, Paint, SettingsPane};
use crate::intent_vm::{intent_error_text, queue_limit_label, QUEUE_LIMIT_CHOICES};
use crate::limits_vm::{
    now_lines, LimitField, NowLine, BUDGETS_HELP, LIMITS_CAPTION, LIMITS_HELP, NOW_CAPTION,
};
use crate::link::LinkError;
use crate::model::Connection;
use crate::view_models::{DAEMON_SILENT_TEXT, NOT_CONNECTED_TEXT};
use crate::views::answered;

/// The caption over the control, and its accessible group name.
pub const QUEUE_LIMIT_LABEL: &str = "Agents working at once";
/// Element id of the caption.
pub const QUEUE_LIMIT_LABEL_ID: &str = "queue-limit-label";
/// Element id of the dropdown button; its label is the current limit.
pub const QUEUE_LIMIT_ID: &str = "queue-limit";
/// The help line under the control.
pub const QUEUE_LIMIT_HELP: &str =
    "Every agent that is replying counts. Agents you start yourself never wait.";
/// Element id of the help line.
pub const QUEUE_LIMIT_HELP_ID: &str = "queue-limit-help";
/// Element id of the line under the control that says why a change failed.
pub const QUEUE_LIMIT_ERROR_ID: &str = "queue-limit-error";

/// Element id of the limits' caption, "Hold the queue while".
pub const LIMITS_CAPTION_ID: &str = "limits-caption";
/// Element id of the help line under the limits.
pub const LIMITS_HELP_ID: &str = "limits-help";
/// Element id of the help line of the token budgets.
pub const BUDGETS_HELP_ID: &str = "limits-budgets-help";
/// Element id of the `Now` block, a group named "Now"; each of its lines
/// is a label with its [`NowLine`] id.
pub const LIMITS_NOW_ID: &str = "limits-now";

/// What a button says while the model has no defaults to show.
const UNAVAILABLE_LABEL: &str = "Unavailable";

/// Element id of `limit`'s entry in the menu ("queue-limit-none" or
/// "queue-limit-<n>").
pub fn queue_limit_item_id(limit: Option<u32>) -> ElementId {
    ElementId::Name(match limit {
        None => "queue-limit-none".into(),
        Some(n) => format!("queue-limit-{n}").into(),
    })
}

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

/// A control of the section: the one a change was sent from, under which
/// its failure shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum DefaultsControl {
    QueueLimit,
    Limit(LimitField),
}

impl DefaultsControl {
    /// Element id of the line under the control that says why its change
    /// failed.
    fn error_id(self) -> ElementId {
        match self {
            DefaultsControl::QueueLimit => QUEUE_LIMIT_ERROR_ID.into(),
            DefaultsControl::Limit(field) => limit_error_id(field),
        }
    }
}

impl SettingsPane {
    /// The defaults the model has, the record a change is made to.
    fn stored_defaults(&self, cx: &App) -> Option<AgentDefaults> {
        let defaults = self.state.read(cx).model().agent_defaults().cloned();
        if defaults.is_none() {
            tracing::debug!("no agent defaults to change");
        }
        defaults
    }

    /// Sends `defaults`, the record the model has with the value `control`
    /// sets changed (the daemon replaces the whole record). Does nothing
    /// while a change is in flight.
    fn set_defaults(
        &mut self,
        control: DefaultsControl,
        defaults: AgentDefaults,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.defaults_command.is_some() {
            tracing::debug!(
                ?control,
                "a change of the agent defaults is already in flight"
            );
            return;
        }
        tracing::debug!(?control, ?defaults, "setting the agent defaults");
        let (command, timeout) = {
            let state = self.state.read(cx);
            (
                state
                    .intent_commands()
                    .map(|commands| commands.set_agent_defaults(defaults)),
                state.command_timeout(),
            )
        };
        let Some(command) = command else {
            self.defaults_error = Some((control, NOT_CONNECTED_TEXT.to_owned()));
            cx.notify();
            return;
        };
        self.defaults_error = None;
        let timer = cx.background_executor().timer(timeout);
        let task = cx.spawn_in(window, async move |this, cx| {
            let answer = answered(command, timer).await;
            let _ = this.update(cx, |this, cx| this.finish_defaults(answer, cx));
        });
        self.defaults_command = Some((control, task));
        cx.notify();
    }

    /// `answer` is `None` when the daemon did not answer in time. On success
    /// the model already holds the stored defaults (the link sent them).
    fn finish_defaults(
        &mut self,
        answer: Option<Result<AgentDefaults, LinkError>>,
        cx: &mut Context<Self>,
    ) {
        let Some((control, _)) = self.defaults_command.take() else {
            return;
        };
        match answer {
            None => {
                tracing::warn!(
                    ?control,
                    "the daemon did not answer a change of the agent defaults in time"
                );
                self.defaults_error = Some((control, DAEMON_SILENT_TEXT.to_owned()));
            }
            Some(Ok(stored)) => tracing::debug!(?stored, "agent defaults stored"),
            Some(Err(e)) => {
                tracing::warn!(?control, "cannot set the agent defaults: {e}");
                self.defaults_error = Some((control, intent_error_text(&e)));
            }
        }
        cx.notify();
    }

    /// Stops waiting for the change in flight (the connection dropped).
    pub(super) fn give_up_defaults(&mut self) {
        if let Some((control, _)) = self.defaults_command.take() {
            tracing::warn!(
                ?control,
                "the connection dropped while a change of the agent defaults waited"
            );
            self.defaults_error = Some((control, DAEMON_SILENT_TEXT.to_owned()));
        }
    }

    pub(super) fn agent_defaults_content(
        &self,
        paint: &Paint,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let state = self.state.read(cx);
        let model = state.model();
        let defaults = model.agent_defaults();
        let current = defaults.map(|defaults| defaults.queue_limit);
        // `0` is off on the wire.
        let limits = defaults.map(|defaults| defaults.limits.clone().without_zeros());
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
        let label = current.map_or_else(|| UNAVAILABLE_LABEL.to_owned(), queue_limit_label);
        let queue_pane = pane.clone();
        v_flex()
            .w_full()
            .gap_1p5()
            .child(
                Label::new(QUEUE_LIMIT_LABEL)
                    .id(QUEUE_LIMIT_LABEL_ID)
                    .text_xs()
                    .font_weight(gpui_kit::FontWeight::MEDIUM)
                    .text_color(paint.muted_foreground),
            )
            .child(
                div().child(
                    Button::new(QUEUE_LIMIT_ID)
                        .label(label)
                        .outline()
                        .small()
                        .dropdown_caret(true)
                        .loading(busy == Some(DefaultsControl::QueueLimit))
                        .disabled(busy.is_some() || current.is_none())
                        .dropdown_menu(move |menu, _, _| {
                            queue_limit_menu(menu, current, &queue_pane)
                        }),
                ),
            )
            .children(self.error_line(DefaultsControl::QueueLimit, paint))
            .child(
                Label::new(if current.is_some() {
                    QUEUE_LIMIT_HELP
                } else {
                    NOT_CONNECTED_TEXT
                })
                .id(QUEUE_LIMIT_HELP_ID)
                .text_xs()
                .text_color(paint.muted_foreground),
            )
            .child(
                Label::new(LIMITS_CAPTION)
                    .id(LIMITS_CAPTION_ID)
                    .mt_2()
                    .text_xs()
                    .font_weight(gpui_kit::FontWeight::MEDIUM)
                    .text_color(paint.muted_foreground),
            )
            .children(
                LimitField::ALL
                    .map(|field| self.limit_row(field, limits.as_ref(), busy, paint, &pane)),
            )
            .child(
                Label::new(LIMITS_HELP)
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

    /// The line under `control` that says why its last change failed, if it
    /// is the one that failed: a status that announces itself.
    fn error_line(&self, control: DefaultsControl, paint: &Paint) -> Option<impl IntoElement> {
        let (_, text) = self
            .defaults_error
            .as_ref()
            .filter(|(failed, _)| *failed == control)?;
        Some(
            div()
                .id(control.error_id())
                .role(Role::Status)
                .test_support()
                .aria_label(text.clone())
                .text_xs()
                .text_color(paint.destructive)
                .child(text.clone()),
        )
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

/// A menu entry that reads `text`. An element item's menu-item node has no
/// name of its own, so the entry carries a named node (as the repository
/// pickers do).
fn menu_entry(id: ElementId, text: String) -> PopupMenuItem {
    PopupMenuItem::element(move |_, _| {
        div()
            .id(id.clone())
            .role(Role::Group)
            .test_support()
            .aria_label(text.clone())
            .text_sm()
            .child(text.clone())
    })
}

/// The menu: "No limit", then 1 to 16, the current limit checked (`0` is
/// no limit too).
fn queue_limit_menu(
    mut menu: PopupMenu,
    current: Option<Option<u32>>,
    pane: &WeakEntity<SettingsPane>,
) -> PopupMenu {
    let current = current.map(|limit| limit.filter(|n| *n != 0));
    let choices = std::iter::once(None).chain(QUEUE_LIMIT_CHOICES.map(Some));
    for choice in choices {
        let pane = pane.clone();
        menu = menu.item(
            menu_entry(queue_limit_item_id(choice), queue_limit_label(choice))
                .checked(current == Some(choice))
                .on_click(move |_, window, cx| {
                    let _ = pane.update(cx, |pane, cx| {
                        let Some(stored) = pane.stored_defaults(cx) else {
                            return;
                        };
                        let defaults = AgentDefaults {
                            queue_limit: choice,
                            ..stored
                        };
                        pane.set_defaults(DefaultsControl::QueueLimit, defaults, window, cx);
                    });
                }),
        );
    }
    menu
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
