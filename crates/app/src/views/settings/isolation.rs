//! The Isolation group of the Agent defaults section: the radio, the engine's
//! line and Check, the image row with Build image, the image field, the two
//! menus and the note about delivering. Every choice saves the whole record
//! through [`DefaultsCoordinator`]; Check and Build image ask the daemon
//! through the link's program commands, whose answers come back as
//! `Action::ProgramsLoaded`.

use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::dialog::DialogFooter;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::label::Label;
use gpui_kit::component::menu::PopupMenu;
use gpui_kit::component::{
    h_flex, v_flex, ActiveTheme as _, Disableable as _, Sizable as _, WindowExt as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, App, AppContext as _, Context, ElementId, Entity, FocusHandle, FontWeight, Hsla,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, Role,
    StatefulInteractiveElement as _, Styled as _, Subscription, TestSupportExt as _, WeakEntity,
    Window,
};
use smithagents_core::agent::Isolation;
use smithagents_theme::native::NativeTheme;

use super::agent_defaults::{menu_entry, DefaultsControl, DefaultsCoordinator, UNAVAILABLE_LABEL};
use super::radio_group::{next_handle_index, radio_group, sync_focus_handles, OptionVm, Paint};
use crate::intent_vm::intent_error_text;
use crate::isolation_vm::{
    cpus_label, isolation_group, memory_label, own_image_input, with_isolation_change, EngineMark,
    ImageRowVm, IsolationChange, IsolationGroupVm, BUILD_CONFIRM_TEXT, BUILD_IMAGE_LABEL,
    CHECK_LABEL, CONTAINER_LABEL, CONTAINER_LIMITS_HELP, CPUS_LABEL, DELIVERY_NOTE,
    ISOLATION_CAPTION, ISOLATION_HELP, MEMORY_LABEL, OWN_IMAGE_HELP, OWN_IMAGE_LABEL, SAVE_LABEL,
    WORKTREE_LABEL,
};
use crate::shell_state::{
    AppearanceState, ConnectionEvent, ConnectionState, IntentsState, ShellServices,
    WorkspaceAgentsState,
};
use crate::theme_adapter::{region_token_paint, Region};
use crate::view_models::{DAEMON_SILENT_TEXT, NOT_CONNECTED_TEXT};
use crate::views::command_slot::{CommandOutcome, CommandSlot};

/// Element id of the radio group, labelled `ISOLATION_CAPTION`.
pub const ISOLATION_GROUP_ID: &str = "isolation-group";
/// Element id of the line under the radio.
pub const ISOLATION_HELP_ID: &str = "isolation-help";
/// Element id of the line under the radio that says why a change failed.
pub const ISOLATION_ERROR_ID: &str = "isolation-error";
/// Element id of the engine line.
pub const ENGINE_LINE_ID: &str = "engine-line";
/// Element id of the engine line's Check button.
pub const ENGINE_CHECK_ID: &str = "engine-check";
/// Element id of the line under the engine line that says why a Check failed.
pub const ENGINE_ERROR_ID: &str = "engine-error";
/// Element id of the image row.
pub const IMAGE_ROW_ID: &str = "image-row";
/// Element id of the Build image button.
pub const BUILD_IMAGE_ID: &str = "build-image";
/// Element id of the confirmation's primary button.
pub const CONFIRM_BUILD_ID: &str = "confirm-build-image";
/// Element id of the confirmation's Cancel button.
pub const CANCEL_BUILD_ID: &str = "cancel-build-image";
/// Element id of the confirmation's text.
pub const BUILD_DESCRIPTION_ID: &str = "build-image-description";
/// Element id of the line under the image row that says why a build failed.
pub const IMAGE_ERROR_ID: &str = "image-error";
/// Element id of the image field.
pub const OWN_IMAGE_ID: &str = "own-image";
/// Element id of the image field's Save button.
pub const OWN_IMAGE_SAVE_ID: &str = "own-image-save";
/// Element id of the line under the image field that says why a save failed.
pub const OWN_IMAGE_ERROR_ID: &str = "container-image-error";
/// Element id of the memory menu's button.
pub const MEMORY_ID: &str = "container-memory";
/// Element id of the line under the memory menu that says why a change failed.
pub const MEMORY_ERROR_ID: &str = "container-memory-error";
/// Element id of the CPUs menu's button.
pub const CPUS_ID: &str = "container-cpus";
/// Element id of the line under the CPUs menu that says why a change failed.
pub const CPUS_ERROR_ID: &str = "container-cpus-error";
/// Element id of the note about delivering.
pub const DELIVERY_NOTE_ID: &str = "delivery-note";

/// Element id of `isolation`'s radio option: `isolation-worktree` or
/// `isolation-container`.
pub fn isolation_option_id(isolation: Isolation) -> ElementId {
    ElementId::Name(
        match isolation {
            Isolation::Worktree => "isolation-worktree",
            Isolation::Container => "isolation-container",
            Isolation::Folder => "isolation-folder",
        }
        .into(),
    )
}

/// Element id of the memory menu's entry for `mb`: `container-memory-<mb>`.
pub fn memory_item_id(mb: u32) -> ElementId {
    ElementId::Name(format!("container-memory-{mb}").into())
}

/// Element id of the CPUs menu's entry for `cpus`: `container-cpus-<cpus>`.
pub fn cpus_item_id(cpus: f32) -> ElementId {
    ElementId::Name(format!("container-cpus-{cpus}").into())
}

/// The radio's choices, in the order it draws them.
const CHOICES: [Isolation; 2] = [Isolation::Worktree, Isolation::Container];

/// The size of the engine line's mark.
const MARK_SIZE: f32 = 8.0;

/// A command the group asks of the daemon's programs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ProgramControl {
    Check,
    Build,
}

/// The Isolation group.
pub struct IsolationGroup {
    appearance: Entity<AppearanceState>,
    intents: Entity<IntentsState>,
    agents: Entity<WorkspaceAgentsState>,
    connection: Entity<ConnectionState>,
    coordinator: Entity<DefaultsCoordinator>,
    image_input: Entity<InputState>,
    /// What the image field was last set to from the stored record, so a
    /// later notification does not undo what the person is typing.
    synced_image: String,
    handles: Vec<FocusHandle>,
    slot: CommandSlot<ProgramControl>,
    error: Option<(ProgramControl, String)>,
    _subscriptions: Vec<Subscription>,
}

impl IsolationGroup {
    pub(super) fn new(
        services: &ShellServices,
        coordinator: Entity<DefaultsCoordinator>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let stored_image = stored_image(&services.intents, cx);
        let image_input = cx.new(|cx| {
            let mut input = InputState::new(window, cx);
            input.set_value(stored_image.clone(), window, cx);
            input
        });
        let mut handles = Vec::new();
        sync_focus_handles(&mut handles, CHOICES.len(), cx);
        let subscriptions = vec![
            cx.observe(&services.appearance, |_, _, cx| cx.notify()),
            cx.observe_in(&services.intents, window, |this, _, window, cx| {
                this.sync_image(window, cx);
                cx.notify();
            }),
            cx.observe(&services.agents, |_, _, cx| cx.notify()),
            cx.observe(&coordinator, |_, _, cx| cx.notify()),
            cx.subscribe(
                &services.connection,
                |this, _, event: &ConnectionEvent, cx| {
                    if matches!(event, ConnectionEvent::Dropped) && this.slot.give_up() {
                        cx.notify();
                    }
                },
            ),
            cx.subscribe_in(
                &image_input,
                window,
                |this, _, event: &InputEvent, window, cx| {
                    if matches!(event, InputEvent::PressEnter { .. }) {
                        this.save_image(window, cx);
                    }
                },
            ),
        ];
        Self {
            appearance: services.appearance.clone(),
            intents: services.intents.clone(),
            agents: services.agents.clone(),
            connection: services.connection.clone(),
            coordinator,
            image_input,
            synced_image: stored_image,
            handles,
            slot: CommandSlot::new(),
            error: None,
            _subscriptions: subscriptions,
        }
    }

    /// Puts the stored image into the field when the record's image changed
    /// since the field was last set from it.
    fn sync_image(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let stored = stored_image(&self.intents, cx);
        if stored == self.synced_image {
            return;
        }
        self.synced_image.clone_from(&stored);
        self.image_input
            .update(cx, |input, cx| input.set_value(stored, window, cx));
    }

    /// Sends the stored record with `change` made in it, if there is one.
    fn save(
        &mut self,
        control: DefaultsControl,
        change: &IsolationChange,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.coordinator.update(cx, |coordinator, cx| {
            let Some(stored) = coordinator.stored_defaults(cx) else {
                return;
            };
            let defaults = with_isolation_change(&stored, change);
            coordinator.set_defaults(control, defaults, window, cx);
        });
    }

    fn choose_isolation(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(choice) = CHOICES.get(ix) else {
            return;
        };
        let stored = self
            .intents
            .read(cx)
            .agent_defaults()
            .map(|d| d.isolation.default);
        if stored == Some(*choice) {
            return;
        }
        tracing::debug!(?choice, "isolation chosen");
        self.save(
            DefaultsControl::Isolation,
            &IsolationChange::Default(*choice),
            window,
            cx,
        );
    }

    fn step_isolation(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let busy = self.coordinator.read(cx).busy().is_some();
        let Some(next) = next_handle_index(&self.handles, busy, forward, window) else {
            return;
        };
        tracing::debug!(next, "radio group arrow key");
        self.handles[next].focus(window, cx);
        self.choose_isolation(next, window, cx);
    }

    fn save_image(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let typed = self.image_input.read(cx).value();
        let image = own_image_input(&typed);
        tracing::debug!(named = image.is_some(), "container image saved");
        self.save(
            DefaultsControl::ContainerImage,
            &IsolationChange::Image(image),
            window,
            cx,
        );
    }

    /// Asks the daemon for `control`; the answer reaches the view as
    /// `ProgramsLoaded`, so only a failure is kept here.
    fn run_program(
        &mut self,
        control: ProgramControl,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.slot.is_busy() {
            tracing::debug!(?control, "a program command is already in flight");
            return;
        }
        let (command, timeout) = {
            let conn = self.connection.read(cx);
            let command = conn.program_commands().map(|commands| match control {
                ProgramControl::Check => commands.check_programs(),
                ProgramControl::Build => commands.build_container_image(),
            });
            (command, conn.command_timeout())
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
                this.program_command_ended(control, outcome);
                cx.notify();
            },
        );
    }

    /// Keeps what a program command's end says: only a failure is kept.
    fn program_command_ended<T>(&mut self, control: ProgramControl, outcome: CommandOutcome<T>) {
        log_program_end(control, &outcome);
        let text = match &outcome {
            CommandOutcome::Answered(_) => return,
            CommandOutcome::Error(e) => intent_error_text(e),
            CommandOutcome::TimedOut | CommandOutcome::Disconnected => {
                DAEMON_SILENT_TEXT.to_owned()
            }
        };
        self.error = Some((control, text));
    }

    /// The line under the engine line or the image row for `control`'s
    /// failure, if it is the one that failed.
    fn program_error(
        &self,
        control: ProgramControl,
        id: &'static str,
        paint: &Paint,
    ) -> Option<impl IntoElement> {
        let (_, text) = self
            .error
            .as_ref()
            .filter(|(failed, _)| *failed == control)?;
        Some(
            div()
                .id(id)
                .role(Role::Status)
                .test_support()
                .aria_label(text.clone())
                .text_xs()
                .text_color(paint.destructive)
                .child(text.clone()),
        )
    }
}

/// Logs how a program command ended, by its kind only.
fn log_program_end<T>(control: ProgramControl, outcome: &CommandOutcome<T>) {
    let silent = match outcome {
        CommandOutcome::Answered(_) => {
            tracing::debug!(?control, "program command answered");
            return;
        }
        CommandOutcome::Error(e) => {
            tracing::warn!(?control, error = %e.logged(), "a program command failed");
            return;
        }
        CommandOutcome::TimedOut => "the daemon did not answer a program command",
        CommandOutcome::Disconnected => "the connection dropped during a program command",
    };
    tracing::warn!(?control, "{silent}");
}

/// The stored record's image name, or the empty text.
fn stored_image(intents: &Entity<IntentsState>, cx: &App) -> String {
    intents
        .read(cx)
        .agent_defaults()
        .and_then(|defaults| defaults.isolation.container.image.clone())
        .unwrap_or_default()
}

/// The colors of the engine line's marks, from the theme's status tokens.
fn mark_color(mark: EngineMark, native: Option<&NativeTheme>, paint: &Paint, cx: &App) -> Hsla {
    match mark {
        EngineMark::Ready => region_token_paint(native, Region::Settings, "status-ok", cx),
        EngineMark::Warning => region_token_paint(native, Region::Settings, "status-warn", cx),
        EngineMark::Unknown => paint.muted_foreground,
    }
}

impl Render for IsolationGroup {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let native = self.appearance.read(cx).native_theme();
        let paint = Paint::new(native, cx);
        let intents = self.intents.read(cx);
        let defaults = intents.agent_defaults().cloned();
        let available = defaults.is_some();
        let vm = isolation_group(
            &defaults.unwrap_or_default(),
            intents.programs(),
            self.agents.read(cx).agents(),
        );
        let coordinator = self.coordinator.read(cx);
        let busy = coordinator.busy();
        let locked = busy.is_some() || !available;
        let isolation_error = coordinator.error_line(DefaultsControl::Isolation, &paint);
        let image_error = coordinator.error_line(DefaultsControl::ContainerImage, &paint);
        let memory_error = coordinator.error_line(DefaultsControl::ContainerMemory, &paint);
        let cpus_error = coordinator.error_line(DefaultsControl::ContainerCpus, &paint);
        let mark = mark_color(vm.engine.mark, native, &paint, cx);
        let running = self.slot.key().copied();
        let group = cx.entity().downgrade();
        v_flex()
            .w_full()
            .gap_1p5()
            .mt_2()
            .child(
                Label::new(ISOLATION_CAPTION)
                    .text_xs()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(paint.muted_foreground),
            )
            .child(self.radio(&vm, available, locked, &paint, cx))
            .children(isolation_error)
            .child(
                Label::new(ISOLATION_HELP)
                    .id(ISOLATION_HELP_ID)
                    .text_xs()
                    .text_color(paint.muted_foreground),
            )
            .child(self.engine_line(&vm, mark, running, &paint, cx))
            .children(self.program_error(ProgramControl::Check, ENGINE_ERROR_ID, &paint))
            .when(vm.image.is_some(), |this| {
                this.child(self.image_row(&vm, running, &paint, cx))
            })
            .children(self.program_error(ProgramControl::Build, IMAGE_ERROR_ID, &paint))
            .child(self.image_field(available, busy, &paint, cx))
            .children(image_error)
            .child(
                Label::new(OWN_IMAGE_HELP)
                    .text_xs()
                    .text_color(paint.muted_foreground),
            )
            .child(limit_row(
                MEMORY_LABEL,
                MEMORY_ID,
                if available {
                    memory_label(vm.memory_mb)
                } else {
                    UNAVAILABLE_LABEL.to_owned()
                },
                busy == Some(DefaultsControl::ContainerMemory),
                locked,
                &paint,
                memory_menu(vm.memory_choices, vm.memory_mb, &group),
            ))
            .children(memory_error)
            .child(limit_row(
                CPUS_LABEL,
                CPUS_ID,
                if available {
                    cpus_label(vm.cpus)
                } else {
                    UNAVAILABLE_LABEL.to_owned()
                },
                busy == Some(DefaultsControl::ContainerCpus),
                locked,
                &paint,
                cpus_menu(vm.cpu_choices.clone(), vm.cpus, &group),
            ))
            .children(cpus_error)
            .child(
                Label::new(CONTAINER_LIMITS_HELP)
                    .text_xs()
                    .text_color(paint.muted_foreground),
            )
            .child(
                Label::new(DELIVERY_NOTE)
                    .id(DELIVERY_NOTE_ID)
                    .text_xs()
                    .text_color(paint.muted_foreground),
            )
    }
}

impl IsolationGroup {
    fn radio(
        &self,
        vm: &IsolationGroupVm,
        available: bool,
        locked: bool,
        paint: &Paint,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let options = CHOICES
            .iter()
            .zip([WORKTREE_LABEL, CONTAINER_LABEL])
            .map(|(choice, label)| OptionVm {
                label: label.to_owned(),
                selected: available && vm.selected == *choice,
                id: Some(isolation_option_id(*choice)),
            })
            .collect();
        radio_group(
            ISOLATION_GROUP_ID,
            ISOLATION_CAPTION,
            options,
            &self.handles,
            locked,
            paint,
            Self::choose_isolation,
            Self::step_isolation,
            cx,
        )
    }

    fn engine_line(
        &self,
        vm: &IsolationGroupVm,
        mark: Hsla,
        running: Option<ProgramControl>,
        paint: &Paint,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        h_flex()
            .w_full()
            .gap_2()
            .items_center()
            .child(
                div()
                    .flex_none()
                    .size(px(MARK_SIZE))
                    .rounded_full()
                    .bg(mark),
            )
            .child(
                Label::new(vm.engine.text.clone())
                    .id(ENGINE_LINE_ID)
                    .flex_1()
                    .min_w_0()
                    .text_xs()
                    .text_color(paint.foreground),
            )
            .when(vm.engine.check, |this| {
                this.child(
                    Button::new(ENGINE_CHECK_ID)
                        .label(CHECK_LABEL)
                        .outline()
                        .small()
                        .flex_none()
                        .loading(running == Some(ProgramControl::Check))
                        .disabled(running.is_some())
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.run_program(ProgramControl::Check, window, cx)
                        })),
                )
            })
    }

    fn image_row(
        &self,
        vm: &IsolationGroupVm,
        running: Option<ProgramControl>,
        paint: &Paint,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let row = vm.image.clone().unwrap_or_else(|| ImageRowVm {
            text: String::new(),
            build: false,
        });
        h_flex()
            .w_full()
            .gap_2()
            .items_center()
            .child(
                Label::new(row.text)
                    .id(IMAGE_ROW_ID)
                    .flex_1()
                    .min_w_0()
                    .text_xs()
                    .text_color(paint.foreground),
            )
            .when(row.build, |this| {
                this.child(
                    Button::new(BUILD_IMAGE_ID)
                        .label(BUILD_IMAGE_LABEL)
                        .outline()
                        .small()
                        .flex_none()
                        .disabled(running.is_some())
                        .on_click(cx.listener(|_, _, window, cx| {
                            confirm_build(cx.entity().downgrade(), window, cx)
                        })),
                )
            })
    }

    fn image_field(
        &self,
        available: bool,
        busy: Option<DefaultsControl>,
        paint: &Paint,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let locked = busy.is_some() || !available;
        v_flex()
            .w_full()
            .gap_1()
            .child(
                Label::new(OWN_IMAGE_LABEL)
                    .text_xs()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(paint.muted_foreground),
            )
            .child(
                h_flex()
                    .w_full()
                    .gap_2()
                    .items_center()
                    .child(
                        div().flex_1().min_w_0().child(
                            Input::new(&self.image_input)
                                .id(OWN_IMAGE_ID)
                                .aria_label(OWN_IMAGE_LABEL)
                                .small()
                                .disabled(locked),
                        ),
                    )
                    .child(
                        Button::new(OWN_IMAGE_SAVE_ID)
                            .label(SAVE_LABEL)
                            .outline()
                            .small()
                            .flex_none()
                            .loading(busy == Some(DefaultsControl::ContainerImage))
                            .disabled(locked)
                            .on_click(
                                cx.listener(|this, _, window, cx| this.save_image(window, cx)),
                            ),
                    ),
            )
    }
}

/// A row of a caption and the menu button `id` that says `label`, with the
/// menu `menu` under it.
fn limit_row(
    caption: &'static str,
    id: &'static str,
    label: String,
    loading: bool,
    locked: bool,
    paint: &Paint,
    menu: impl Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu + 'static,
) -> impl IntoElement {
    h_flex()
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
                .child(caption),
        )
        .child(crate::views::overlay::dropdown_menu(
            Button::new(id)
                .label(label)
                .outline()
                .small()
                .flex_none()
                .dropdown_caret(true)
                .loading(loading)
                .disabled(locked),
            menu,
        ))
}

/// The memory menu: one entry per choice, the stored one checked.
fn memory_menu(
    choices: Vec<u32>,
    current: u32,
    group: &WeakEntity<IsolationGroup>,
) -> impl Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu + 'static {
    let group = group.clone();
    move |mut menu, _, _| {
        for mb in choices.iter().copied() {
            let group = group.clone();
            menu = menu.item(
                menu_entry(memory_item_id(mb), memory_label(mb))
                    .checked(mb == current)
                    .on_click(move |_, window, cx| {
                        let _ = group.update(cx, |group, cx| {
                            group.save(
                                DefaultsControl::ContainerMemory,
                                &IsolationChange::MemoryMb(mb),
                                window,
                                cx,
                            )
                        });
                    }),
            );
        }
        menu
    }
}

/// The CPUs menu: one entry per choice, the stored one checked.
fn cpus_menu(
    choices: Vec<f32>,
    current: f32,
    group: &WeakEntity<IsolationGroup>,
) -> impl Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu + 'static {
    let group = group.clone();
    move |mut menu, _, _| {
        for cpus in choices.iter().copied() {
            let group = group.clone();
            menu = menu.item(
                menu_entry(cpus_item_id(cpus), cpus_label(cpus))
                    .checked(cpus == current)
                    .on_click(move |_, window, cx| {
                        let _ = group.update(cx, |group, cx| {
                            group.save(
                                DefaultsControl::ContainerCpus,
                                &IsolationChange::Cpus(cpus),
                                window,
                                cx,
                            )
                        });
                    }),
            );
        }
        menu
    }
}

/// Asks before building the image: Cancel is focused on the first build and
/// is what Enter does; only the primary button builds.
fn confirm_build(group: WeakEntity<IsolationGroup>, window: &mut Window, cx: &mut App) {
    let cancel_focus = cx.focus_handle();
    // The builder runs again whenever the dialog layer rebuilds; focus only
    // on the first run, so a rebuild never steals the focus back.
    let first_build = Rc::new(Cell::new(true));
    crate::views::overlay::open_alert_dialog(window, cx, move |alert, window, cx| {
        if first_build.replace(false) {
            cancel_focus.focus(window, cx);
        }
        let group = group.clone();
        alert
            .title(Label::new(BUILD_IMAGE_LABEL).text_color(cx.theme().popover_foreground))
            .description(
                Label::new(BUILD_CONFIRM_TEXT)
                    .id(BUILD_DESCRIPTION_ID)
                    .text_color(cx.theme().muted_foreground),
            )
            // Enter dispatches the dialog's `Confirm`: here it dismisses, like
            // Cancel. Returning `true` closes the dialog.
            .on_ok(|_, _, _| true)
            .footer(
                DialogFooter::new()
                    .child(
                        Button::new(CANCEL_BUILD_ID)
                            .label("Cancel")
                            .outline()
                            .track_focus(&cancel_focus)
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    )
                    .child(
                        Button::new(CONFIRM_BUILD_ID)
                            .label(BUILD_IMAGE_LABEL)
                            .primary()
                            .on_click(move |_, window, cx| {
                                let _ = group.update(cx, |group, cx| {
                                    group.run_program(ProgramControl::Build, window, cx)
                                });
                                window.close_dialog(cx);
                            }),
                    ),
            )
    });
}
