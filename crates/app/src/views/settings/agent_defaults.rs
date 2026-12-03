//! The Agent defaults section: "Agents working at once", the limit on agents
//! replying at the same time (the daemon queues intents beyond it).
//!
//! A small outline button shows the current limit and opens a menu: "No
//! limit", then 1 to 16, the current one checked. A stored limit above 16
//! (set through the API) is shown as its number with no entry checked, and
//! stays until the user picks another. Choosing an entry sends
//! `set_agent_defaults` through the intent commands; nothing is optimistic:
//! the button keeps its label, loading and disabled, until the daemon's answer
//! reaches the model (`Action::AgentDefaultsLoaded`). A refusal, or no answer
//! within the command timeout, shows under the control. While the model has no
//! defaults the button is disabled and the help line says so.
//!
//! The limits of the Limits section ([`super::limits`]) are part of the same
//! record, which the daemon replaces whole: every change sends the record the
//! model has with one value changed, and one change is in flight for the
//! record across both sections. While a limit's change is in flight the
//! queue limit is disabled too, and while the queue limit's is, every limit
//! is. Both sections send their changes through [`DefaultsControl`] and
//! `set_defaults` here.

use gpui_kit::component::button::Button;
use gpui_kit::component::label::Label;
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenu, PopupMenuItem};
use gpui_kit::component::{v_flex, Disableable as _, Sizable as _};
use gpui_kit::{
    div, App, Context, ElementId, InteractiveElement as _, IntoElement, ParentElement as _, Role,
    StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, WeakEntity, Window,
};
use smithagents_core::intent::AgentDefaults;

use super::limits::limit_error_id;
use super::{Paint, SettingsPane};
use crate::intent_vm::{intent_error_text, queue_limit_label, QUEUE_LIMIT_CHOICES};
use crate::limits_vm::LimitField;
use crate::link::LinkError;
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

/// What a button says while the model has no defaults to show.
pub(super) const UNAVAILABLE_LABEL: &str = "Unavailable";

/// Element id of `limit`'s entry in the menu ("queue-limit-none" or
/// "queue-limit-<n>").
pub fn queue_limit_item_id(limit: Option<u32>) -> ElementId {
    ElementId::Name(match limit {
        None => "queue-limit-none".into(),
        Some(n) => format!("queue-limit-{n}").into(),
    })
}

/// A control that changes the agent defaults record, in either section: the
/// one a change was sent from, under which its failure shows.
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
    pub(super) fn stored_defaults(&self, cx: &App) -> Option<AgentDefaults> {
        let defaults = self.state.read(cx).model().agent_defaults().cloned();
        if defaults.is_none() {
            tracing::debug!("no agent defaults to change");
        }
        defaults
    }

    /// Sends `defaults`, the record the model has with the value `control`
    /// sets changed (the daemon replaces the whole record). Does nothing
    /// while a change of the record is in flight, from either section.
    pub(super) fn set_defaults(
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
    pub(super) fn finish_defaults(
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
                tracing::warn!(?control, error = %e.logged(), "cannot set the agent defaults");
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

    /// The line under `control` that says why its last change failed, if it
    /// is the one that failed: a status that announces itself.
    pub(super) fn error_line(
        &self,
        control: DefaultsControl,
        paint: &Paint,
    ) -> Option<impl IntoElement> {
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

    pub(super) fn agent_defaults_content(
        &self,
        paint: &Paint,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let current = self
            .state
            .read(cx)
            .model()
            .agent_defaults()
            .map(|defaults| defaults.queue_limit);
        let busy = self.defaults_command.as_ref().map(|(control, _)| *control);
        let pane = cx.entity().downgrade();
        let label = current.map_or_else(|| UNAVAILABLE_LABEL.to_owned(), queue_limit_label);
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
                        .dropdown_menu(move |menu, _, _| queue_limit_menu(menu, current, &pane)),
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
    }
}

/// A menu entry that reads `text`. An element item's menu-item node has no
/// name of its own, so the entry carries a named node (as the repository
/// pickers do).
pub(super) fn menu_entry(id: ElementId, text: String) -> PopupMenuItem {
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
