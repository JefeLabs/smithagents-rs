//! The Secrets section, between Agent defaults and Source repositories.
//!
//! [`SecretsSection`] is the **only** GPUI view observing [`SecretsState`].

use futures::FutureExt as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Escape, Input, InputEvent, InputState};
use gpui_kit::component::label::Label;
use gpui_kit::component::{h_flex, v_flex, Disableable as _, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, App, AppContext as _, ClickEvent, Context, ElementId, Entity, FocusHandle,
    Focusable as _, FontWeight, Hsla, InteractiveElement as _, IntoElement, ParentElement as _,
    Render, Role, SharedString, StatefulInteractiveElement as _, Styled, Subscription,
    TestSupportExt as _, Window,
};
use smithagents_core::secrets::{FileState, PointerInput, SecretsOverview};
use smithagents_theme::native::NativeTheme;

use super::radio_group::{
    caption, next_handle_index, radio_group, sync_focus_handles, OptionVm, Paint,
};
use crate::link::{SecretAnswer, SecretCommands};
use crate::model::Connection;
use crate::secrets_vm::{
    chosen, field_label, form_start, name_problem, new_variable_name, pointer_of, pointer_problem,
    points_to_choices, secret_error_text, secrets_vm, secrets_vm_kept, ContainerGitVm,
    PluginGroupVm, PointsTo, RowTarget, SecretRowVm, SecretsVm, StateTone, ADD_VARIABLE_LABEL,
    AGENT_ENV_CAPTION, AGENT_ENV_HELP, CANCEL_LABEL, CHANGE_LABEL, CHECKING_LABEL,
    CHECK_GOES_ON_TEXT, CHECK_NOW_LABEL, COMMAND_BY_HAND_NOTE, CONTAINER_GIT_CAPTION,
    CONTAINER_GIT_HELP, FIELD_NOTE, FILE_STOPS_AGENTS, INHERITED_NOT_MASKED, NAME_LABEL,
    NAME_PLACEHOLDER, NOT_SAID_YET_TEXT, NO_PLUGIN_SECRETS_TEXT, NO_WALL, POINTS_TO_LABEL,
    PROVIDERS_CAPTION, REMOTE_VARIABLE_NOTE, REMOVE_LABEL, SAVE_LABEL, SECRETS_INTRO,
};
use crate::shell_state::{
    AppearanceState, ChromeState, ConnectionEvent, ConnectionState, RightView, SecretsState,
    ShellServices, SignInsState, WorkspaceMeta,
};
use crate::sign_ins_vm::kept_programs;
use crate::theme_adapter::{region_token_paint, Region};
use crate::tools_vm::shown_text;
use crate::view_models::{SettingsSection, DAEMON_SILENT_TEXT, NOT_CONNECTED_TEXT};
use crate::views::command_slot::{CommandOutcome, CommandSlot};
use crate::views::question::{self, Question};
use crate::views::rail::RailEntry;

pub const SECRETS_INTRO_ID: &str = "secrets-intro";
pub const SECRETS_CHECK_ID: &str = "secrets-check";
pub const SECRETS_CHECK_ERROR_ID: &str = "secrets-check-error";
pub const SECRETS_FILE_ID: &str = "secrets-file";
pub const SECRETS_FILE_NOTE_ID: &str = "secrets-file-note";
pub const SECRETS_UNKNOWN_ID: &str = "secrets-unknown";
pub const AGENT_ENV_GROUP_ID: &str = "secrets-agent-env";
pub const AGENT_ENV_HELP_ID: &str = "secrets-agent-env-help";
pub const AGENT_ENV_INHERITED_ID: &str = "secrets-agent-env-inherited";
pub const AGENT_ENV_NO_WALL_ID: &str = "secrets-agent-env-no-wall";
pub const AGENT_ENV_EMPTY_ID: &str = "secrets-agent-env-empty";
pub const ADD_VARIABLE_ID: &str = "secrets-add-variable";
pub const CONTAINER_GIT_ID: &str = "container-git";
pub const CONTAINER_GIT_CAPTION_ID: &str = "container-git-caption";
pub const CONTAINER_GIT_HELP_ID: &str = "container-git-help";
pub const CONTAINER_GIT_ORIGIN_ID: &str = "container-git-origin";
pub const CONTAINER_GIT_STATE_ID: &str = "container-git-state";
pub const CONTAINER_GIT_STATE_MARK_ID: &str = "container-git-state-mark";
pub const CONTAINER_GIT_MESSAGE_ID: &str = "container-git-message";
pub const CONTAINER_GIT_WARNING_ID: &str = "container-git-warning";
pub const PROVIDERS_GROUP_ID: &str = "secrets-providers";
pub const NO_PLUGIN_SECRETS_ID: &str = "secrets-no-plugin-secrets";
pub const UNUSED_LINE_ID: &str = "secrets-unused";
pub const SECRET_FORM_ID: &str = "secrets-form";
pub const SECRET_NAME_INPUT_ID: &str = "secrets-form-name";
pub const POINTS_TO_ID: &str = "secrets-points-to";
pub const SECRET_FIELD_INPUT_ID: &str = "secrets-form-field";
pub const SECRET_FIELD_PROBLEM_ID: &str = "secrets-form-field-problem";
pub const SECRET_FORM_NOTE_ID: &str = "secrets-form-note";
pub const SECRET_REMOTE_NOTE_ID: &str = "secrets-form-remote-note";
pub const SECRET_SAVE_ID: &str = "secrets-form-save";
pub const SECRET_CANCEL_ID: &str = "secrets-form-cancel";
pub const SECRET_FORM_ERROR_ID: &str = "secrets-form-error";
pub const SECRET_FIELD_NOTE_ID: &str = "secrets-form-field-note";
pub const SECRET_NAME_PROBLEM_ID: &str = "secrets-form-name-problem";
pub const SECRET_REMOVE_TITLE_ID: &str = "secrets-remove-title";
pub const SECRET_REMOVE_TEXT_ID: &str = "secrets-remove-text";
pub const SECRET_REMOVE_CANCEL_ID: &str = "secrets-remove-cancel";
pub const SECRET_REMOVE_CONFIRM_ID: &str = "secrets-remove-confirm";

const MARK_SIZE: f32 = 6.;
const MAX_LOGGED_ID_CHARS: usize = 64;

pub fn sign_in_line_id(ix: usize) -> ElementId {
    ElementId::Name(format!("secrets-sign-in-{ix}").into())
}

pub fn provider_line_id(ix: usize) -> ElementId {
    ElementId::Name(format!("secrets-provider-{ix}").into())
}

/// Element id of the line saying which hosts git is given a plugin's secret for.
pub fn secret_git_line_id(plugin_id: &str, key: &str) -> ElementId {
    ElementId::Name(format!("secret-git-{plugin_id}-{key}").into())
}

pub fn plugin_group_id(plugin_id: &str) -> ElementId {
    ElementId::Name(format!("secrets-plugin-{plugin_id}").into())
}

fn row_stem(target: &RowTarget) -> String {
    match target {
        RowTarget::Variable { name } => format!("secrets-var-{name}"),
        RowTarget::Plugin { plugin_id, key } => format!("secrets-plugin-{plugin_id}/{key}"),
    }
}

fn row_part(target: &RowTarget, part: &str) -> ElementId {
    ElementId::Name(format!("{}/{part}", row_stem(target)).into())
}

pub fn secret_row_id(target: &RowTarget) -> ElementId {
    ElementId::Name(row_stem(target).into())
}

pub fn secret_origin_id(target: &RowTarget) -> ElementId {
    row_part(target, "origin")
}

pub fn secret_state_id(target: &RowTarget) -> ElementId {
    row_part(target, "state")
}

pub fn secret_state_mark_id(target: &RowTarget) -> ElementId {
    row_part(target, "state-mark")
}

pub fn secret_message_id(target: &RowTarget) -> ElementId {
    row_part(target, "message")
}

pub fn secret_warning_id(target: &RowTarget) -> ElementId {
    row_part(target, "warning")
}

pub fn secret_warning_mark_id(target: &RowTarget) -> ElementId {
    row_part(target, "warning-mark")
}

pub fn secret_change_id(target: &RowTarget) -> ElementId {
    row_part(target, "change")
}

pub fn secret_remove_id(target: &RowTarget) -> ElementId {
    row_part(target, "remove")
}

pub fn secret_row_error_id(target: &RowTarget) -> ElementId {
    row_part(target, "error")
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum SecretsBusy {
    Check,
    Save,
    Remove(RowTarget, Option<FocusHandle>),
}

#[derive(Clone, PartialEq, Eq)]
enum FormFor {
    Row(RowTarget),
    NewVariable,
}

struct SecretForm {
    of: FormFor,
    providers_allowed: bool,
    choice: PointsTo,
    name: Option<Entity<InputState>>,
    field: Entity<InputState>,
    placeholder: Option<String>,
    error: Option<String>,
    focus: FocusHandle,
    _inputs: Vec<Subscription>,
}

enum Edit {
    Plugin {
        plugin_id: String,
        key: String,
        pointer: PointerInput,
    },
    Variable {
        name: String,
        pointer: PointerInput,
    },
}

fn logged(text: &str) -> String {
    shown_text(text, MAX_LOGGED_ID_CHARS)
}

fn edit_command(commands: &dyn SecretCommands, edit: Edit) -> SecretAnswer<()> {
    match edit {
        Edit::Plugin {
            plugin_id,
            key,
            pointer,
        } => commands
            .set_plugin_secret(&plugin_id, &key, pointer)
            .map(|answer| answer.map(|_| ()))
            .boxed_local(),
        Edit::Variable { name, pointer } => commands
            .set_agent_variable(&name, pointer)
            .map(|answer| answer.map(|_| ()))
            .boxed_local(),
    }
}

fn remove_command(commands: &dyn SecretCommands, target: &RowTarget) -> SecretAnswer<()> {
    match target {
        RowTarget::Plugin { plugin_id, key } => commands
            .remove_plugin_secret(plugin_id, key)
            .map(|answer| answer.map(|_| ()))
            .boxed_local(),
        RowTarget::Variable { name } => commands.remove_agent_variable(name),
    }
}

fn find_row<'a>(vm: &'a SecretsVm, target: &RowTarget) -> Option<&'a SecretRowVm> {
    vm.variables
        .iter()
        .chain(vm.plugins.iter().flat_map(|group| group.rows.iter()))
        .find(|row| row.target == *target)
}

fn has_row(overview: &SecretsOverview, target: &RowTarget) -> bool {
    match target {
        RowTarget::Variable { name } => overview
            .agent_env
            .iter()
            .any(|variable| variable.name == *name),
        RowTarget::Plugin { plugin_id, key } => overview.plugins.iter().any(|plugin| {
            plugin.plugin_id == *plugin_id && plugin.secrets.iter().any(|secret| secret.key == *key)
        }),
    }
}

fn is_secrets_in_view(chrome: &ChromeState, cx: &App) -> bool {
    chrome.right_dock_open()
        && chrome.right_view(cx) == RightView::Entry(RailEntry::Settings)
        && chrome.settings_section_expanded(SettingsSection::Secrets)
}

pub struct SecretsSection {
    appearance: Entity<AppearanceState>,
    secrets: Entity<SecretsState>,
    /// Read when Remove's question opens, to say which programs' sign-ins
    /// are kept ([`kept_programs`]); never drawn from.
    sign_ins: Entity<SignInsState>,
    chrome: Entity<ChromeState>,
    connection: Entity<ConnectionState>,
    meta: Entity<WorkspaceMeta>,
    slot: CommandSlot<SecretsBusy>,
    refresh_slot: CommandSlot<()>,
    in_view: bool,
    secrets_check_error: Option<String>,
    secret_row_error: Option<(RowTarget, String)>,
    secret_form: Option<SecretForm>,
    secret_return: Option<FormFor>,
    secret_return_focus: FocusHandle,
    fallback_focus: FocusHandle,
    points_to_focus: Vec<FocusHandle>,
    _subscriptions: Vec<Subscription>,
}

impl SecretsSection {
    /// Takes its entities from `services`, among them the sign-ins, which
    /// it reads only when Remove's question opens (it draws none of them).
    pub(super) fn new(
        services: &ShellServices,
        fallback_focus: FocusHandle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let appearance = services.appearance.clone();
        let secrets = services.secrets.clone();
        let sign_ins = services.sign_ins.clone();
        let chrome = services.chrome.clone();
        let connection = services.connection.clone();
        let meta = services.meta.clone();
        let in_view = is_secrets_in_view(chrome.read(cx), cx);
        let subscriptions = vec![
            cx.observe(&appearance, |_, _, cx| cx.notify()),
            cx.observe(&meta, |_, _, cx| cx.notify()),
            cx.observe_in(&chrome, window, |this, _, window, cx| {
                this.notice_secrets_in_view(window, cx);
            }),
            cx.observe_in(&secrets, window, |this, _, window, cx| {
                this.notice_secret_form_gone(window, cx);
                this.notice_remove_button_gone(window, cx);
                this.sync_points_to_handles(cx);
                this.sync_secret_placeholder(window, cx);
                cx.notify();
            }),
            cx.observe(&connection, |_, _, cx| cx.notify()),
            cx.subscribe(&connection, |this, _, event: &ConnectionEvent, cx| {
                if matches!(event, ConnectionEvent::Dropped) {
                    this.secrets_check_error = None;
                    if this.slot.give_up() {
                        tracing::warn!("the connection dropped while a secrets command waited");
                    }
                    let _ = this.refresh_slot.cancel();
                    cx.notify();
                }
            }),
        ];
        Self {
            appearance,
            secrets,
            sign_ins,
            chrome,
            connection,
            meta,
            slot: CommandSlot::new(),
            refresh_slot: CommandSlot::new(),
            in_view,
            secrets_check_error: None,
            secret_row_error: None,
            secret_form: None,
            secret_return: None,
            secret_return_focus: cx.focus_handle(),
            fallback_focus,
            points_to_focus: Vec::new(),
            _subscriptions: subscriptions,
        }
    }

    fn notice_secrets_in_view(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let in_view = is_secrets_in_view(self.chrome.read(cx), cx);
        let came_into_view = in_view && !self.in_view;
        self.in_view = in_view;
        if came_into_view && self.connection.read(cx).connection() == Connection::Connected {
            self.refresh_secrets(window, cx);
        }
    }

    fn refresh_secrets(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (command, timeout) = {
            let conn = self.connection.read(cx);
            (
                conn.secret_commands()
                    .map(|commands| commands.refresh_secrets()),
                conn.command_timeout(),
            )
        };
        let Some(command) = command else {
            tracing::debug!("no link to read the secrets through");
            return;
        };
        tracing::debug!("reading the secrets again");
        self.refresh_slot.spawn_in(
            |this| &mut this.refresh_slot,
            (),
            timeout,
            command,
            window,
            cx,
            |_, (), outcome, _, _| match outcome {
                CommandOutcome::TimedOut | CommandOutcome::Disconnected => {
                    tracing::debug!("the daemon did not answer a read of the secrets in time");
                }
                CommandOutcome::Answered(_) => {
                    tracing::debug!("the secrets read again");
                }
                CommandOutcome::Error(e) => {
                    tracing::debug!(error = %e.logged(), "cannot read the secrets again");
                }
            },
        );
    }

    fn check_secrets(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.slot.is_busy() {
            tracing::debug!("a secrets command is already in flight");
            return;
        }
        let (command, timeout) = {
            let conn = self.connection.read(cx);
            if conn.connection() != Connection::Connected {
                return;
            }
            (
                conn.secret_commands()
                    .map(|commands| commands.check_secrets()),
                conn.command_timeout(),
            )
        };
        let Some(command) = command else {
            self.secrets_check_error = Some(NOT_CONNECTED_TEXT.to_owned());
            cx.notify();
            return;
        };
        tracing::debug!("checking the secrets");
        self.secrets_check_error = None;
        self.slot.spawn_in(
            |this| &mut this.slot,
            SecretsBusy::Check,
            timeout,
            command,
            window,
            cx,
            |this, _, outcome, _, cx| {
                match outcome {
                    CommandOutcome::TimedOut => {
                        tracing::debug!(
                            "the daemon is still checking the secrets after the command timeout"
                        );
                        this.secrets_check_error = Some(CHECK_GOES_ON_TEXT.to_owned());
                    }
                    CommandOutcome::Disconnected => {
                        tracing::warn!("the connection dropped while a secrets check waited");
                        this.secrets_check_error = Some(DAEMON_SILENT_TEXT.to_owned());
                    }
                    CommandOutcome::Answered(_) => {
                        tracing::debug!("the secrets are checked");
                        this.secret_row_error = None;
                    }
                    CommandOutcome::Error(e) => {
                        tracing::warn!(error = %e.logged(), "cannot check the secrets");
                        this.secrets_check_error = Some(secret_error_text(&e));
                    }
                }
                cx.notify();
            },
        );
    }

    fn points_to_count(&self, cx: &App) -> usize {
        let Some(form) = &self.secret_form else {
            return 0;
        };
        self.secrets.read(cx).secrets().map_or(0, |overview| {
            points_to_choices(overview, form.providers_allowed).len()
        })
    }

    fn sync_points_to_handles(&mut self, cx: &mut Context<Self>) {
        let count = self.points_to_count(cx);
        sync_focus_handles(&mut self.points_to_focus, count, cx);
    }

    fn choose_points_to(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.slot.is_busy() {
            return;
        }
        let choice = {
            let (Some(form), Some(overview)) = (&self.secret_form, self.secrets.read(cx).secrets())
            else {
                return;
            };
            points_to_choices(overview, form.providers_allowed)
                .into_iter()
                .nth(ix)
                .map(|(choice, _)| choice)
        };
        let (Some(choice), Some(form)) = (choice, self.secret_form.as_mut()) else {
            return;
        };
        tracing::debug!("the secrets form's choice changed");
        form.choice = choice;
        self.sync_secret_placeholder(window, cx);
        cx.notify();
    }

    fn step_points_to(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(next) =
            next_handle_index(&self.points_to_focus, self.slot.is_busy(), forward, window)
        else {
            return;
        };
        tracing::debug!(choice = "PointsTo", next, "radio group arrow key");
        self.points_to_focus[next].focus(window, cx);
        self.choose_points_to(next, window, cx);
    }

    fn sync_secret_placeholder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let wanted = {
            let (Some(form), Some(overview)) = (&self.secret_form, self.secrets.read(cx).secrets())
            else {
                return;
            };
            field_label(&form.choice, overview, form.providers_allowed).1
        };
        let Some(form) = self.secret_form.as_mut() else {
            return;
        };
        if form.placeholder == wanted {
            return;
        }
        form.placeholder = wanted.clone();
        form.field.update(cx, |input, cx| {
            input.set_placeholder(wanted.unwrap_or_default(), window, cx)
        });
    }

    fn open_secret_form(&mut self, of: FormFor, window: &mut Window, cx: &mut Context<Self>) {
        if self.slot.is_busy() {
            tracing::debug!("a secrets command is already in flight");
            return;
        }
        if let Some(form) = self.secret_form.as_ref().filter(|form| form.of == of) {
            tracing::debug!("the secrets form is open already");
            form.name
                .as_ref()
                .unwrap_or(&form.field)
                .update(cx, |input, cx| input.focus(window, cx));
            return;
        }
        let start = {
            let Some(overview) = self.secrets.read(cx).secrets() else {
                return;
            };
            let row = match &of {
                FormFor::NewVariable => Some((None, true)),
                FormFor::Row(target) => find_row(&secrets_vm(overview), target)
                    .map(|row| (row.prefill.clone(), row.providers_allowed)),
            };
            row.map(|(prefill, providers_allowed)| {
                let (choice, text) = form_start(prefill.as_ref(), overview, providers_allowed);
                let placeholder = field_label(&choice, overview, providers_allowed).1;
                (providers_allowed, choice, text, placeholder)
            })
        };
        let Some((providers_allowed, choice, text, placeholder)) = start else {
            return;
        };
        let field = cx.new(|cx| {
            let input = InputState::new(window, cx).default_value(text);
            match &placeholder {
                Some(placeholder) => input.placeholder(placeholder.clone()),
                None => input,
            }
        });
        let name = (of == FormFor::NewVariable)
            .then(|| cx.new(|cx| InputState::new(window, cx).placeholder(NAME_PLACEHOLDER)));
        let inputs =
            std::iter::once(&field)
                .chain(name.as_ref())
                .map(|input| {
                    cx.subscribe_in(input, window, |this, _, event: &InputEvent, window, cx| {
                        match event {
                            InputEvent::PressEnter { .. } => this.save_secret(window, cx),
                            InputEvent::Change => this.secret_form_typed(cx),
                            InputEvent::Focus | InputEvent::Blur => {}
                        }
                    })
                })
                .collect();
        name.as_ref()
            .unwrap_or(&field)
            .update(cx, |input, cx| input.focus(window, cx));
        tracing::debug!("the secrets form opened");
        self.secret_return = Some(of.clone());
        self.secret_form = Some(SecretForm {
            of,
            providers_allowed,
            choice,
            name,
            field,
            placeholder,
            error: None,
            focus: cx.focus_handle(),
            _inputs: inputs,
        });
        self.sync_points_to_handles(cx);
        cx.notify();
    }

    fn secret_form_typed(&mut self, cx: &mut Context<Self>) {
        if let Some(form) = &mut self.secret_form {
            form.error = None;
        }
        cx.notify();
    }

    fn set_secret_form_error(&mut self, text: String) {
        if let Some(form) = &mut self.secret_form {
            form.error = Some(text);
        }
    }

    fn cancel_secret_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.slot.is_busy() {
            return;
        }
        let Some(form) = self.secret_form.take() else {
            return;
        };
        tracing::debug!("the secrets form is cancelled");
        self.sync_points_to_handles(cx);
        self.return_secret_focus(form.of, window, cx);
        cx.notify();
    }

    fn return_secret_focus(&mut self, to: FormFor, window: &mut Window, cx: &mut Context<Self>) {
        let to = {
            let Some(overview) = self.secrets.read(cx).secrets() else {
                self.fallback_focus.focus(window, cx);
                return;
            };
            match to {
                FormFor::Row(target) if !has_row(overview, &target) => FormFor::NewVariable,
                to => to,
            }
        };
        self.secret_return = Some(to);
        self.secret_return_focus.focus(window, cx);
    }

    fn focus_returns_to(&self, of: &FormFor) -> bool {
        self.secret_return.as_ref() == Some(of)
    }

    fn notice_secret_form_gone(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let gone = {
            let Some(form) = &self.secret_form else {
                return;
            };
            match (self.secrets.read(cx).secrets(), &form.of) {
                (None, _) => true,
                (Some(_), FormFor::NewVariable) => false,
                (Some(overview), FormFor::Row(target)) => !has_row(overview, target),
            }
        };
        if !gone {
            return;
        }
        if matches!(self.slot.key(), Some(SecretsBusy::Save)) {
            let to = self
                .secret_form
                .as_ref()
                .filter(|form| self.focus_in_form(form, window, cx))
                .map(|form| form.of.clone());
            if let Some(to) = to {
                tracing::debug!("the secrets form's row is gone while its Save waits");
                self.return_secret_focus(to, window, cx);
            }
            return;
        }
        let Some(form) = self.secret_form.take() else {
            return;
        };
        self.sync_points_to_handles(cx);
        tracing::debug!("the secrets form's row is gone");
        if self.focus_in_form(&form, window, cx) {
            self.return_secret_focus(form.of, window, cx);
        }
    }

    fn focus_in_form(&self, form: &SecretForm, window: &Window, cx: &App) -> bool {
        form.focus.contains_focused(window, cx)
            || form.field.read(cx).focus_handle(cx).is_focused(window)
            || form
                .name
                .as_ref()
                .is_some_and(|name| name.read(cx).focus_handle(cx).is_focused(window))
            || self
                .points_to_focus
                .iter()
                .any(|handle| handle.is_focused(window))
            || window.focused(cx).is_none()
    }

    fn notice_remove_button_gone(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(SecretsBusy::Remove(target, Some(focused))) = self.slot.key() else {
            return;
        };
        if !focused.is_focused(window) {
            return;
        }
        let target = target.clone();
        let gone = self.secrets.read(cx).secrets().is_none_or(|overview| {
            !find_row(&secrets_vm(overview), &target).is_some_and(|row| row.removable)
        });
        if gone {
            tracing::debug!("the removed secret's button is gone");
            self.return_secret_focus(FormFor::Row(target), window, cx);
        }
    }

    fn secret_edit(&self, cx: &App) -> Option<Edit> {
        if self.slot.is_busy() {
            return None;
        }
        let form = self.secret_form.as_ref()?;
        let overview = self.secrets.read(cx).secrets()?;
        if overview.file.state == FileState::Unusable {
            return None;
        }
        let choice = chosen(&form.choice, overview, form.providers_allowed);
        let pointer = pointer_of(&choice, &form.field.read(cx).value())?;
        Some(match &form.of {
            FormFor::NewVariable => {
                let typed = form.name.as_ref()?.read(cx).value();
                if name_problem(&typed, overview).is_some() {
                    return None;
                }
                Edit::Variable {
                    name: new_variable_name(&typed)?,
                    pointer,
                }
            }
            FormFor::Row(RowTarget::Variable { name }) => Edit::Variable {
                name: name.clone(),
                pointer,
            },
            FormFor::Row(RowTarget::Plugin { plugin_id, key }) => Edit::Plugin {
                plugin_id: plugin_id.clone(),
                key: key.clone(),
                pointer,
            },
        })
    }

    fn save_secret(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(edit) = self.secret_edit(cx) else {
            return;
        };
        let plugin = match &edit {
            Edit::Plugin { plugin_id, key, .. } => Some((logged(plugin_id), logged(key))),
            Edit::Variable { .. } => None,
        };
        let (command, timeout) = {
            let conn = self.connection.read(cx);
            (
                conn.secret_commands()
                    .map(|commands| edit_command(commands, edit)),
                conn.command_timeout(),
            )
        };
        let Some(command) = command else {
            self.set_secret_form_error(NOT_CONNECTED_TEXT.to_owned());
            cx.notify();
            return;
        };
        match plugin {
            Some((plugin, key)) => {
                tracing::debug!(plugin = %plugin, key = %key, "setting a plugin's secret")
            }
            None => tracing::debug!("setting an agent variable"),
        }
        if let Some(form) = &mut self.secret_form {
            form.error = None;
        }
        self.slot.spawn_in(
            |this| &mut this.slot,
            SecretsBusy::Save,
            timeout,
            command,
            window,
            cx,
            |this, _, outcome, window, cx| {
                match outcome {
                    CommandOutcome::TimedOut | CommandOutcome::Disconnected => {
                        tracing::warn!("the daemon did not answer a secrets edit in time");
                        this.set_secret_form_error(DAEMON_SILENT_TEXT.to_owned());
                    }
                    CommandOutcome::Answered(()) => {
                        tracing::debug!("the secret's pointer is set");
                        this.secret_row_error = None;
                        if let Some(form) = this.secret_form.take() {
                            this.sync_points_to_handles(cx);
                            if this.focus_in_form(&form, window, cx) {
                                this.return_secret_focus(form.of, window, cx);
                            }
                        }
                    }
                    CommandOutcome::Error(e) => {
                        tracing::warn!(error = %e.logged(), "cannot set the secret's pointer");
                        this.set_secret_form_error(secret_error_text(&e));
                    }
                }
                this.notice_secret_form_gone(window, cx);
                cx.notify();
            },
        );
    }

    fn ask_remove(
        &mut self,
        target: RowTarget,
        focused: Option<FocusHandle>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.slot.is_busy() {
            tracing::debug!("a secrets command is already in flight");
            return;
        }
        let asked = {
            let Some(overview) = self.secrets.read(cx).secrets() else {
                return;
            };
            let kept = self
                .sign_ins
                .read(cx)
                .sign_ins()
                .map(kept_programs)
                .unwrap_or_default();
            let vm = secrets_vm_kept(overview, &kept);
            let Some(row) = find_row(&vm, &target).filter(|row| row.removable) else {
                return;
            };
            row.remove_question.clone()
        };
        let Some(asked) = asked else {
            self.remove_secret(target, focused, window, cx);
            return;
        };
        tracing::debug!("asking before a secret's pointer is removed");
        let section = cx.entity().downgrade();
        question::ask(
            Question {
                title_id: SECRET_REMOVE_TITLE_ID,
                title: asked.title.into(),
                description_id: SECRET_REMOVE_TEXT_ID,
                description: asked.text.into(),
                cancel_id: SECRET_REMOVE_CANCEL_ID,
                confirm_id: SECRET_REMOVE_CONFIRM_ID,
                confirm: REMOVE_LABEL.into(),
                confirm_ignores_enter: false,
            },
            move |window, cx| {
                let (target, focused) = (target.clone(), focused.clone());
                let _ = section.update(cx, |section, cx| {
                    section.confirm_remove(target, focused, window, cx)
                });
            },
            window,
            cx,
        );
    }

    fn confirm_remove(
        &mut self,
        target: RowTarget,
        focused: Option<FocusHandle>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        tracing::debug!("the removal of a secret's pointer is confirmed");
        let still = self.secrets.read(cx).secrets().is_some_and(|overview| {
            find_row(&secrets_vm(overview), &target).is_some_and(|row| row.removable)
        });
        if !still {
            tracing::debug!("the secret's entry is gone; nothing is removed");
            return;
        }
        self.remove_secret(target, focused, window, cx);
    }

    fn remove_secret(
        &mut self,
        target: RowTarget,
        focused: Option<FocusHandle>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.slot.is_busy() {
            tracing::debug!("a secrets command is already in flight");
            return;
        }
        let (command, timeout) = {
            let conn = self.connection.read(cx);
            (
                conn.secret_commands()
                    .map(|commands| remove_command(commands, &target)),
                conn.command_timeout(),
            )
        };
        let Some(command) = command else {
            self.secret_row_error = Some((target, NOT_CONNECTED_TEXT.to_owned()));
            cx.notify();
            return;
        };
        match &target {
            RowTarget::Plugin { plugin_id, key } => tracing::debug!(
                plugin = %logged(plugin_id),
                key = %logged(key),
                "removing a plugin's secret"
            ),
            RowTarget::Variable { .. } => tracing::debug!("removing an agent variable"),
        }
        self.secret_row_error = None;
        self.slot.spawn_in(
            |this| &mut this.slot,
            SecretsBusy::Remove(target, focused),
            timeout,
            command,
            window,
            cx,
            |this, key, outcome, window, cx| {
                let SecretsBusy::Remove(target, focused) = key else {
                    return;
                };
                match outcome {
                    CommandOutcome::TimedOut | CommandOutcome::Disconnected => {
                        tracing::warn!("the daemon did not answer a secrets removal in time");
                        this.secret_row_error = Some((target, DAEMON_SILENT_TEXT.to_owned()));
                    }
                    CommandOutcome::Answered(()) => {
                        tracing::debug!("the secret's pointer is removed");
                        this.secret_row_error = None;
                        if focused.is_some_and(|handle| handle.is_focused(window)) {
                            let to = match &target {
                                RowTarget::Variable { .. } => FormFor::NewVariable,
                                RowTarget::Plugin { .. } => FormFor::Row(target),
                            };
                            this.return_secret_focus(to, window, cx);
                        }
                    }
                    CommandOutcome::Error(e) => {
                        tracing::warn!(error = %e.logged(), "cannot remove the secret's pointer");
                        this.secret_row_error = Some((target, secret_error_text(&e)));
                    }
                }
                cx.notify();
            },
        );
    }

    fn check_now(
        &self,
        busy: Option<&SecretsBusy>,
        connected: bool,
        paint: &Paint,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let checking = busy == Some(&SecretsBusy::Check);
        v_flex()
            .w_full()
            .gap_1()
            .child(
                div().child(
                    Button::new(SECRETS_CHECK_ID)
                        .label(if checking {
                            CHECKING_LABEL
                        } else {
                            CHECK_NOW_LABEL
                        })
                        .outline()
                        .small()
                        .loading(checking)
                        .disabled(busy.is_some() || !connected)
                        .on_click(
                            cx.listener(|this, _, window, cx| this.check_secrets(window, cx)),
                        ),
                ),
            )
            .when_some(self.secrets_check_error.clone(), |this, text| {
                let color = if text == CHECK_GOES_ON_TEXT {
                    paint.muted_foreground
                } else {
                    paint.destructive
                };
                this.child(status_line(SECRETS_CHECK_ERROR_ID.into(), text, color))
            })
    }

    fn secrets_body(
        &self,
        overview: &SecretsOverview,
        busy: bool,
        paint: &Paint,
        tones: &Tones,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let vm = secrets_vm(overview);
        let edits_disabled = busy || vm.file_unusable;
        let rows = Rows {
            section: self,
            overview,
            edits_disabled,
        };
        let no_plugin = vm.plugins.is_empty();
        v_flex()
            .w_full()
            .gap_4()
            .when_some(vm.file_line, |this, file_line| {
                this.child(
                    v_flex()
                        .w_full()
                        .gap_1()
                        .child(line(SECRETS_FILE_ID, file_line, paint.destructive))
                        .child(line(
                            SECRETS_FILE_NOTE_ID,
                            FILE_STOPS_AGENTS,
                            paint.muted_foreground,
                        )),
                )
            })
            .child(
                v_flex()
                    .id(AGENT_ENV_GROUP_ID)
                    .role(Role::Group)
                    .test_support()
                    .aria_label(AGENT_ENV_CAPTION)
                    .w_full()
                    .gap_2()
                    .child(
                        v_flex()
                            .w_full()
                            .gap_0p5()
                            .child(caption(AGENT_ENV_CAPTION, paint))
                            .child(line(
                                AGENT_ENV_HELP_ID,
                                AGENT_ENV_HELP,
                                paint.muted_foreground,
                            ))
                            .child(line(
                                AGENT_ENV_INHERITED_ID,
                                INHERITED_NOT_MASKED,
                                paint.muted_foreground,
                            ))
                            .child(line(AGENT_ENV_NO_WALL_ID, NO_WALL, paint.muted_foreground)),
                    )
                    .children(
                        vm.variables
                            .into_iter()
                            .map(|row| rows.row(row, paint, tones, cx)),
                    )
                    .when_some(vm.variables_empty_text, |this, text| {
                        this.child(line(AGENT_ENV_EMPTY_ID, text, paint.muted_foreground))
                    })
                    .children(
                        vm.sign_in_lines.into_iter().enumerate().map(|(ix, text)| {
                            line(sign_in_line_id(ix), text, paint.muted_foreground)
                        }),
                    )
                    .child(
                        div().child(
                            Button::new(ADD_VARIABLE_ID)
                                .label(ADD_VARIABLE_LABEL)
                                .outline()
                                .small()
                                .when(self.focus_returns_to(&FormFor::NewVariable), |button| {
                                    button.track_focus(&self.secret_return_focus)
                                })
                                .disabled(edits_disabled)
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.open_secret_form(FormFor::NewVariable, window, cx)
                                })),
                        ),
                    )
                    .when_some(
                        self.secret_form
                            .as_ref()
                            .filter(|form| form.of == FormFor::NewVariable),
                        |this, form| {
                            this.child(self.secret_form_view(
                                form,
                                overview,
                                ADD_VARIABLE_LABEL.into(),
                                paint,
                                cx,
                            ))
                        },
                    ),
            )
            .when_some(vm.container_git, |this, git| {
                this.child(container_git_group(git, paint, tones))
            })
            .when(!vm.providers.is_empty(), |this| {
                this.child(
                    v_flex()
                        .id(PROVIDERS_GROUP_ID)
                        .role(Role::Group)
                        .test_support()
                        .aria_label(PROVIDERS_CAPTION)
                        .w_full()
                        .gap_0p5()
                        .child(caption(PROVIDERS_CAPTION, paint))
                        .children(
                            vm.providers.into_iter().enumerate().map(|(ix, text)| {
                                line(provider_line_id(ix), text, paint.foreground)
                            }),
                        ),
                )
            })
            .children(
                vm.plugins
                    .into_iter()
                    .map(|group| rows.plugin_group(group, paint, tones, cx)),
            )
            .when(no_plugin, |this| {
                this.child(line(
                    NO_PLUGIN_SECRETS_ID,
                    NO_PLUGIN_SECRETS_TEXT,
                    paint.muted_foreground,
                ))
            })
            .when_some(vm.unused_line, |this, text| {
                this.child(line(UNUSED_LINE_ID, text, paint.muted_foreground))
            })
    }

    fn secret_form_view(
        &self,
        form: &SecretForm,
        overview: &SecretsOverview,
        name: SharedString,
        paint: &Paint,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let waits = self.slot.is_busy();
        let saving = matches!(self.slot.key(), Some(SecretsBusy::Save));
        let in_effect = chosen(&form.choice, overview, form.providers_allowed);
        let options = points_to_choices(overview, form.providers_allowed)
            .into_iter()
            .map(|(choice, label)| OptionVm {
                label,
                selected: choice == in_effect,
                id: None,
            })
            .collect();
        let field_name: SharedString = field_label(&form.choice, overview, form.providers_allowed)
            .0
            .into();
        let remote = in_effect == PointsTo::Variable && self.meta.read(cx).workspace_is_remote();
        let problem = pointer_problem(&form.field.read(cx).value());
        let name_taken = form
            .name
            .as_ref()
            .and_then(|input| name_problem(&input.read(cx).value(), overview));
        let save_off_because: Option<SharedString> = name_taken
            .clone()
            .map(SharedString::from)
            .or(problem.map(SharedString::from));
        let ready = self.secret_edit(cx).is_some();
        v_flex()
            .id(SECRET_FORM_ID)
            .role(Role::Group)
            .test_support()
            .aria_label(name)
            .track_focus(&form.focus)
            .on_action(
                cx.listener(|this, _: &Escape, window, cx| this.cancel_secret_form(window, cx)),
            )
            .w_full()
            .gap_1p5()
            .pt_2()
            .when_some(form.name.as_ref(), |this, input| {
                this.child(caption(NAME_LABEL, paint)).child(
                    Input::new(input)
                        .id(SECRET_NAME_INPUT_ID)
                        .aria_label(NAME_LABEL)
                        .small()
                        .disabled(waits),
                )
            })
            .when_some(name_taken, |this, text| {
                this.child(status_line(
                    SECRET_NAME_PROBLEM_ID.into(),
                    text,
                    paint.destructive,
                ))
            })
            .child(caption(POINTS_TO_LABEL, paint))
            .child(radio_group(
                POINTS_TO_ID,
                POINTS_TO_LABEL,
                options,
                &self.points_to_focus,
                waits,
                paint,
                Self::choose_points_to,
                Self::step_points_to,
                cx,
            ))
            .child(line(
                SECRET_FORM_NOTE_ID,
                COMMAND_BY_HAND_NOTE,
                paint.muted_foreground,
            ))
            .when(remote, |this| {
                this.child(line(
                    SECRET_REMOTE_NOTE_ID,
                    REMOTE_VARIABLE_NOTE,
                    paint.muted_foreground,
                ))
            })
            .child(
                div()
                    .text_xs()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(paint.muted_foreground)
                    .child(field_name.clone()),
            )
            .child(
                Input::new(&form.field)
                    .id(SECRET_FIELD_INPUT_ID)
                    .aria_label(field_name)
                    .small()
                    .disabled(waits),
            )
            .child(line(
                SECRET_FIELD_NOTE_ID,
                FIELD_NOTE,
                paint.muted_foreground,
            ))
            .when_some(problem, |this, text| {
                this.child(status_line(
                    SECRET_FIELD_PROBLEM_ID.into(),
                    text.to_owned(),
                    paint.destructive,
                ))
            })
            .child(
                h_flex()
                    .flex_wrap()
                    .gap_2()
                    .pt_1()
                    .child(
                        Button::new(SECRET_SAVE_ID)
                            .label(SAVE_LABEL)
                            .primary()
                            .small()
                            .loading(saving)
                            .disabled(!ready)
                            .when_some(save_off_because, |button, text| button.tooltip(text))
                            .on_click(
                                cx.listener(|this, _, window, cx| this.save_secret(window, cx)),
                            ),
                    )
                    .child(
                        Button::new(SECRET_CANCEL_ID)
                            .label(CANCEL_LABEL)
                            .outline()
                            .small()
                            .disabled(waits)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.cancel_secret_form(window, cx)
                            })),
                    ),
            )
            .when_some(form.error.clone(), |this, text| {
                this.child(status_line(
                    SECRET_FORM_ERROR_ID.into(),
                    text,
                    paint.destructive,
                ))
            })
    }
}

impl Render for SecretsSection {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let native = self.appearance.read(cx).native_theme();
        let paint = Paint::new(native, cx);
        let tones = Tones::new(native, cx);
        let connected = self.connection.read(cx).connection() == Connection::Connected;
        let busy = self.slot.key().cloned();
        let body = match self.secrets.read(cx).secrets() {
            Some(overview) => self
                .secrets_body(overview, busy.is_some(), &paint, &tones, cx)
                .into_any_element(),
            None => line(
                SECRETS_UNKNOWN_ID,
                if connected {
                    NOT_SAID_YET_TEXT
                } else {
                    NOT_CONNECTED_TEXT
                },
                paint.muted_foreground,
            )
            .into_any_element(),
        };
        v_flex()
            .w_full()
            .gap_3()
            .child(line(
                SECRETS_INTRO_ID,
                SECRETS_INTRO,
                paint.muted_foreground,
            ))
            .child(self.check_now(busy.as_ref(), connected, &paint, cx))
            .child(body)
    }
}

struct Tones {
    neutral: Hsla,
    ok: Hsla,
    warn: Hsla,
    error: Hsla,
}

impl Tones {
    fn new(native: Option<&NativeTheme>, cx: &App) -> Self {
        let paint =
            |tone: StateTone| region_token_paint(native, Region::Settings, tone.token(), cx);
        Self {
            neutral: paint(StateTone::Neutral),
            ok: paint(StateTone::Ok),
            warn: paint(StateTone::Warn),
            error: paint(StateTone::Error),
        }
    }

    fn of(&self, tone: StateTone) -> Hsla {
        match tone {
            StateTone::Neutral => self.neutral,
            StateTone::Ok => self.ok,
            StateTone::Warn => self.warn,
            StateTone::Error => self.error,
        }
    }
}

struct Rows<'a> {
    section: &'a SecretsSection,
    overview: &'a SecretsOverview,
    edits_disabled: bool,
}

impl Rows<'_> {
    fn plugin_group(
        &self,
        group: PluginGroupVm,
        paint: &Paint,
        tones: &Tones,
        cx: &Context<SecretsSection>,
    ) -> impl IntoElement {
        v_flex()
            .id(plugin_group_id(&group.plugin_id))
            .role(Role::Group)
            .test_support()
            .aria_label(group.name.clone())
            .w_full()
            .gap_2()
            .child(
                div()
                    .text_xs()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(paint.muted_foreground)
                    .child(group.name),
            )
            .children(
                group
                    .rows
                    .into_iter()
                    .map(|row| self.row(row, paint, tones, cx)),
            )
    }

    fn row(
        &self,
        row: SecretRowVm,
        paint: &Paint,
        tones: &Tones,
        cx: &Context<SecretsSection>,
    ) -> impl IntoElement {
        let section = self.section;
        let target = &row.target;
        let of = FormFor::Row(target.clone());
        let error = section
            .secret_row_error
            .as_ref()
            .filter(|(failed, _)| failed == target)
            .map(|(_, text)| text.clone());
        let removing = matches!(
            section.slot.key(),
            Some(SecretsBusy::Remove(sent, _)) if sent == target
        );
        let form = section.secret_form.as_ref().filter(|form| form.of == of);
        let change_name = format!("{CHANGE_LABEL} {}", row.title);
        let name = match &row.key {
            Some(key) => format!("{}, {key}", row.title),
            None => row.title.clone(),
        };
        v_flex()
            .id(secret_row_id(target))
            .role(Role::Group)
            .test_support()
            .aria_label(name)
            .w_full()
            .min_w_0()
            .gap_0p5()
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .gap_2()
                    .items_baseline()
                    .child(
                        Label::new(row.title.clone())
                            .min_w_0()
                            .text_sm()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(paint.foreground),
                    )
                    .when_some(row.key.clone(), |this, key| {
                        this.child(
                            Label::new(key)
                                .flex_none()
                                .text_xs()
                                .text_color(paint.muted_foreground),
                        )
                    }),
            )
            .child(line(
                secret_origin_id(target),
                row.origin.clone(),
                paint.muted_foreground,
            ))
            .child(
                h_flex()
                    .gap_1p5()
                    .items_center()
                    .child(mark(secret_state_mark_id(target), tones.of(row.tone)))
                    .child(line(secret_state_id(target), row.state, paint.foreground)),
            )
            .when_some(row.message.clone(), |this, message| {
                this.child(line(
                    secret_message_id(target),
                    message,
                    paint.muted_foreground,
                ))
            })
            .when_some(row.warning.clone(), |this, warning| {
                this.child(
                    h_flex()
                        .w_full()
                        .min_w_0()
                        .gap_1p5()
                        .items_start()
                        .child(mark(secret_warning_mark_id(target), tones.warn).mt(px(5.)))
                        .child(line(secret_warning_id(target), warning, tones.warn)),
                )
            })
            .when_some(
                row.git_line.clone().zip(match target {
                    RowTarget::Plugin { plugin_id, key } => Some((plugin_id, key)),
                    RowTarget::Variable { .. } => None,
                }),
                |this, (text, (plugin_id, key))| {
                    this.child(line(
                        secret_git_line_id(plugin_id, key),
                        text,
                        paint.muted_foreground,
                    ))
                },
            )
            .child(
                h_flex()
                    .flex_wrap()
                    .gap_2()
                    .pt_1()
                    .child(
                        Button::new(secret_change_id(target))
                            .label(CHANGE_LABEL)
                            .outline()
                            .small()
                            .accessibility_label(change_name.clone())
                            .when(section.focus_returns_to(&of), |button| {
                                button.track_focus(&section.secret_return_focus)
                            })
                            .disabled(self.edits_disabled)
                            .on_click({
                                let of = of.clone();
                                cx.listener(move |this, _, window, cx| {
                                    this.open_secret_form(of.clone(), window, cx)
                                })
                            }),
                    )
                    .when(row.removable, |this| {
                        let target = target.clone();
                        this.child(
                            Button::new(secret_remove_id(&target))
                                .label(REMOVE_LABEL)
                                .outline()
                                .small()
                                .accessibility_label(format!("{REMOVE_LABEL} {}", row.title))
                                .loading(removing)
                                .disabled(self.edits_disabled)
                                .on_click(cx.listener(
                                    move |this, event: &ClickEvent, window, cx| {
                                        let focused = if event.is_keyboard() {
                                            window.focused(cx)
                                        } else {
                                            None
                                        };
                                        this.ask_remove(target.clone(), focused, window, cx)
                                    },
                                )),
                        )
                    }),
            )
            .when_some(error, |this, text| {
                this.child(status_line(
                    secret_row_error_id(target),
                    text,
                    paint.destructive,
                ))
            })
            .when_some(form, |this, form| {
                this.child(section.secret_form_view(
                    form,
                    self.overview,
                    change_name.into(),
                    paint,
                    cx,
                ))
            })
    }
}

fn line(id: impl Into<ElementId>, text: impl Into<SharedString>, color: Hsla) -> impl IntoElement {
    Label::new(text).id(id).text_xs().text_color(color)
}

fn status_line(id: ElementId, text: String, color: Hsla) -> impl IntoElement {
    div()
        .id(id)
        .role(Role::Status)
        .test_support()
        .aria_label(text.clone())
        .text_xs()
        .text_color(color)
        .child(text)
}

/// The push token Deliver uses: its caption and help, then one row (the origin, the state with
/// its mark, the sentence and the warning when there are any) and no button, since the token is
/// changed in `secrets.toml` only.
fn container_git_group(git: ContainerGitVm, paint: &Paint, tones: &Tones) -> impl IntoElement {
    v_flex()
        .id(CONTAINER_GIT_ID)
        .role(Role::Group)
        .test_support()
        .aria_label(CONTAINER_GIT_CAPTION)
        .w_full()
        .min_w_0()
        .gap_0p5()
        .child(
            Label::new(CONTAINER_GIT_CAPTION)
                .id(CONTAINER_GIT_CAPTION_ID)
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .text_color(paint.muted_foreground),
        )
        .child(line(
            CONTAINER_GIT_HELP_ID,
            CONTAINER_GIT_HELP,
            paint.muted_foreground,
        ))
        .child(line(
            CONTAINER_GIT_ORIGIN_ID,
            git.origin,
            paint.muted_foreground,
        ))
        .child(
            h_flex()
                .gap_1p5()
                .items_center()
                .child(mark(CONTAINER_GIT_STATE_MARK_ID.into(), tones.of(git.tone)))
                .child(line(CONTAINER_GIT_STATE_ID, git.state, paint.foreground)),
        )
        .when_some(git.message, |this, message| {
            this.child(line(
                CONTAINER_GIT_MESSAGE_ID,
                message,
                paint.muted_foreground,
            ))
        })
        .when_some(git.warning, |this, warning| {
            this.child(line(CONTAINER_GIT_WARNING_ID, warning, tones.warn))
        })
}

fn mark(id: ElementId, color: Hsla) -> impl IntoElement + Styled {
    div()
        .id(id)
        .test_support()
        .flex_none()
        .size(px(MARK_SIZE))
        .rounded_full()
        .bg(color)
}
