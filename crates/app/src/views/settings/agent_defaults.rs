//! The Agent defaults section and [`DefaultsCoordinator`] (shared with
//! [`super::limits`] because both write the single `AgentDefaults` record).

use gpui_kit::component::button::Button;
use gpui_kit::component::label::Label;
use gpui_kit::component::menu::{PopupMenu, PopupMenuItem};
use gpui_kit::component::{v_flex, Disableable as _, Sizable as _};
use gpui_kit::{
    div, App, Context, ElementId, Entity, InteractiveElement as _, IntoElement, ParentElement as _,
    Render, Role, StatefulInteractiveElement as _, Styled as _, Subscription, TestSupportExt as _,
    WeakEntity, Window,
};
use smithagents_core::intent::AgentDefaults;

use super::isolation::{
    IsolationGroup, CPUS_ERROR_ID, ISOLATION_ERROR_ID, MEMORY_ERROR_ID, OWN_IMAGE_ERROR_ID,
};
use super::limits::limit_error_id;
use super::radio_group::Paint;
use crate::intent_vm::{intent_error_text, queue_limit_label, QUEUE_LIMIT_CHOICES};
use crate::limits_vm::LimitField;
use crate::shell_state::{AppearanceState, ConnectionEvent, ConnectionState, IntentsState};
use crate::view_models::{DAEMON_SILENT_TEXT, NOT_CONNECTED_TEXT};
use crate::views::command_slot::{CommandOutcome, CommandSlot};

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
    /// The Isolation radio.
    Isolation,
    /// The container image field.
    ContainerImage,
    /// The container's memory menu.
    ContainerMemory,
    /// The container's CPUs menu.
    ContainerCpus,
}

impl DefaultsControl {
    fn error_id(self) -> ElementId {
        match self {
            DefaultsControl::QueueLimit => QUEUE_LIMIT_ERROR_ID.into(),
            DefaultsControl::Limit(field) => limit_error_id(field),
            DefaultsControl::Isolation => ISOLATION_ERROR_ID.into(),
            DefaultsControl::ContainerImage => OWN_IMAGE_ERROR_ID.into(),
            DefaultsControl::ContainerMemory => MEMORY_ERROR_ID.into(),
            DefaultsControl::ContainerCpus => CPUS_ERROR_ID.into(),
        }
    }
}

/// Shared coordinator ensuring at most one `set_agent_defaults` command is in
/// flight across [`AgentDefaultsSection`] and [`super::limits::LimitsSection`].
pub(super) struct DefaultsCoordinator {
    intents: Entity<IntentsState>,
    connection: Entity<ConnectionState>,
    slot: CommandSlot<DefaultsControl>,
    error: Option<(DefaultsControl, String)>,
    _subscriptions: Vec<Subscription>,
}

impl DefaultsCoordinator {
    pub(super) fn new(
        intents: Entity<IntentsState>,
        connection: Entity<ConnectionState>,
        cx: &mut Context<Self>,
    ) -> Self {
        let sub = cx.subscribe(&connection, |this, _, event: &ConnectionEvent, cx| {
            if matches!(event, ConnectionEvent::Dropped) && this.slot.give_up() {
                cx.notify();
            }
        });
        Self {
            intents,
            connection,
            slot: CommandSlot::new(),
            error: None,
            _subscriptions: vec![sub],
        }
    }

    pub(super) fn busy(&self) -> Option<DefaultsControl> {
        self.slot.key().copied()
    }

    pub(super) fn stored_defaults(&self, cx: &App) -> Option<AgentDefaults> {
        let defaults = self.intents.read(cx).agent_defaults().cloned();
        if defaults.is_none() {
            tracing::debug!("no agent defaults to change");
        }
        defaults
    }

    pub(super) fn set_defaults(
        &mut self,
        control: DefaultsControl,
        defaults: AgentDefaults,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.slot.is_busy() {
            tracing::debug!(
                ?control,
                "a change of the agent defaults is already in flight"
            );
            return;
        }
        // An image of the owner's can name a private registry: the log
        // holds whether one is named, never the record.
        tracing::debug!(
            ?control,
            image = defaults.isolation.container.image.is_some(),
            "setting the agent defaults"
        );
        let (command, timeout) = {
            let conn = self.connection.read(cx);
            (
                conn.intent_commands()
                    .map(|commands| commands.set_agent_defaults(defaults)),
                conn.command_timeout(),
            )
        };
        let Some(command) = command else {
            self.error = Some((control, NOT_CONNECTED_TEXT.to_owned()));
            cx.notify();
            return;
        };
        self.error = None;
        self.slot.spawn_in(
            |this| &mut this.slot,
            control,
            timeout,
            command,
            window,
            cx,
            |this, control, outcome, _, cx| {
                match outcome {
                    CommandOutcome::Answered(stored) => {
                        tracing::debug!(
                            ?control,
                            image = stored.isolation.container.image.is_some(),
                            "agent defaults stored"
                        );
                    }
                    CommandOutcome::Error(e) => {
                        tracing::warn!(
                            ?control,
                            error = %e.logged(),
                            "cannot set the agent defaults"
                        );
                        this.error = Some((control, intent_error_text(&e)));
                    }
                    CommandOutcome::TimedOut => {
                        tracing::warn!(
                            ?control,
                            "the daemon did not answer a change of the agent defaults in time"
                        );
                        this.error = Some((control, DAEMON_SILENT_TEXT.to_owned()));
                    }
                    CommandOutcome::Disconnected => {
                        tracing::warn!(
                            ?control,
                            "the connection dropped while a change of the agent defaults waited"
                        );
                        this.error = Some((control, DAEMON_SILENT_TEXT.to_owned()));
                    }
                }
                cx.notify();
            },
        );
        // An Isolation choice is made on this runtime from now on: the
        // isolation the app kept for it from the form is never sent over it.
        // Told at the send, whatever the daemon answers, and after this
        // update ends, as the hook changes the app root's list.
        if control == DefaultsControl::Isolation {
            if let Some(chosen) = self.connection.read(cx).isolation_chosen() {
                cx.defer(move |cx| chosen(cx));
            }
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
            .error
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

pub(super) struct AgentDefaultsSection {
    appearance: Entity<AppearanceState>,
    intents: Entity<IntentsState>,
    coordinator: Entity<DefaultsCoordinator>,
    isolation: Entity<IsolationGroup>,
    _subscriptions: Vec<Subscription>,
}

impl AgentDefaultsSection {
    pub(super) fn new(
        appearance: Entity<AppearanceState>,
        intents: Entity<IntentsState>,
        coordinator: Entity<DefaultsCoordinator>,
        isolation: Entity<IsolationGroup>,
        cx: &mut Context<Self>,
    ) -> Self {
        let subscriptions = vec![
            cx.observe(&appearance, |_, _, cx| cx.notify()),
            cx.observe(&intents, |_, _, cx| cx.notify()),
            cx.observe(&coordinator, |_, _, cx| cx.notify()),
            cx.observe(&isolation, |_, _, cx| cx.notify()),
        ];
        Self {
            appearance,
            intents,
            coordinator,
            isolation,
            _subscriptions: subscriptions,
        }
    }
}

impl Render for AgentDefaultsSection {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let paint = Paint::new(self.appearance.read(cx).native_theme(), cx);
        let current = self
            .intents
            .read(cx)
            .agent_defaults()
            .map(|defaults| defaults.queue_limit);
        let coordinator_ref = self.coordinator.read(cx);
        let busy = coordinator_ref.busy();
        let error = coordinator_ref.error_line(DefaultsControl::QueueLimit, &paint);
        let coordinator = self.coordinator.downgrade();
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
                div().child(crate::views::overlay::dropdown_menu(
                    Button::new(QUEUE_LIMIT_ID)
                        .label(label)
                        .outline()
                        .small()
                        .dropdown_caret(true)
                        .loading(busy == Some(DefaultsControl::QueueLimit))
                        .disabled(busy.is_some() || current.is_none()),
                    move |menu, _, _| queue_limit_menu(menu, current, &coordinator),
                )),
            )
            .children(error)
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
            .child(self.isolation.clone())
    }
}

/// A menu entry that reads `text`.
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

fn queue_limit_menu(
    mut menu: PopupMenu,
    current: Option<Option<u32>>,
    coordinator: &WeakEntity<DefaultsCoordinator>,
) -> PopupMenu {
    let current = current.map(|limit| limit.filter(|n| *n != 0));
    let choices = std::iter::once(None).chain(QUEUE_LIMIT_CHOICES.map(Some));
    for choice in choices {
        let coordinator = coordinator.clone();
        menu = menu.item(
            menu_entry(queue_limit_item_id(choice), queue_limit_label(choice))
                .checked(current == Some(choice))
                .on_click(move |_, window, cx| {
                    let _ = coordinator.update(cx, |coord, cx| {
                        let Some(stored) = coord.stored_defaults(cx) else {
                            return;
                        };
                        let defaults = AgentDefaults {
                            queue_limit: choice,
                            ..stored
                        };
                        coord.set_defaults(DefaultsControl::QueueLimit, defaults, window, cx);
                    });
                }),
        );
    }
    menu
}
