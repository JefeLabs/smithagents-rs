//! The Secrets section, between Agent defaults and Source repositories:
//! where each secret of the daemon on the open Workspace's runtime points
//! and whether it resolves, never a value.
//!
//! Everything shown comes from the model's overview (`ShellModel::secrets`)
//! as [`secrets_vm`] reads it, each text of the daemon already cleaned and
//! cut; the section keeps no overview of its own. Top to bottom: the first
//! line; "Check now" and the line under it; while `secrets.toml` cannot be
//! used, the file's line and what that stops; the agent's environment (its
//! help lines, a row per variable or why there is none, the sign-in line of
//! each agent program a variable assigns, "Add variable"); the providers; a
//! group per plugin that declares a secret, under its name; the entries
//! nothing uses. Without an overview only the first line, Check now and the
//! line that says why there is none ("not said yet", or not connected; the
//! link reads the overview again with each read of the limits while the
//! connect's read has not been answered by one).
//!
//! A row: its title (and a plugin secret's key, muted), its origin, its
//! state as a 6 px mark in its tone's token and the state's word (never the
//! colour alone), the state's sentence, the daemon's warning after a
//! `status-warn` mark, in the daemon's words and never as an error, and its
//! buttons, each named for what it does and to which row. By the keyboard a
//! row is its "Change", then its "Remove" when it has one.
//!
//! One secrets command runs at a time. Check now sends `check_secrets`
//! through the shell's command timeout; while it runs it reads "Checking…"
//! and every control of the section is disabled; the rows change when the
//! overview reaches the model (the link sends it). No answer in time: the
//! daemon goes on checking ([`CHECK_GOES_ON_TEXT`]); a refusal: its
//! sentence; a dropped connection gives the check up ("The daemon did not
//! answer"), and takes away whatever the line under Check now said before.
//! A row's failure line stays until the next Remove, or until a later
//! secrets command succeeds. The
//! answer of a check given up is never applied. Nothing of the
//! section goes through the status bar, which logs its text: the app's log
//! never holds a name, a reference or a sentence of the daemon, and a
//! failure is logged by [`LinkError::logged`] alone.
//!
//! When the section comes into view (its header expands it, or the right
//! dock turns to Settings, or opens on Settings, while it is expanded) while
//! connected, it reads the overview again; that read blocks nothing and its
//! failure shows nowhere. The dock closing is a leaving. The connect reads
//! it, so the pane's creation and a reconnect do not.
//!
//! One form at a time changes a pointer, inline: "Change" opens it under
//! its row, from the row's pointer ([`form_start`]); "Add variable" opens it
//! under that button with a Name field first. Opening another closes it and
//! drops what was typed; the control of the form already open gives that
//! form the focus, what was typed kept. It holds the Name (a new variable
//! only), "Points to" (the variable, or each provider the row may use), the
//! note that a command is written by hand, for a runtime on another machine
//! the note that this computer's variables do not reach the daemon there
//! (while the variable is chosen), and the one field, a variable's NAME or a
//! provider's reference: never a value, as the line under it says
//! ([`FIELD_NOTE`]). The choice in effect is [`chosen`]'s at each frame, for
//! the radio checked, the field's label and what Save sends alike. The
//! field's text is sent trimmed, and not at all while the cleaner would
//! change it ([`pointer_problem`]'s sentence shows under it meanwhile and
//! Save is off, saying why). A new variable's Name that the overview
//! already lists keeps Save off too, with [`name_problem`]'s sentence under
//! the Name: Add variable never replaces a variable. Enter in a field
//! saves; Escape in a field and Cancel close the form. Its first field
//! takes the focus when it opens; when it closes, the focus goes back to
//! the control that opened it (Add variable when that row is gone).
//!
//! Save sends `set_agent_variable` or `set_plugin_secret`, and a row's
//! Remove (an entry of the file only: `env`, `command` or `provider`)
//! `remove_agent_variable` or `remove_plugin_secret`, each the row's target
//! as the daemon gave it, through the command timeout, as Check now does:
//! while one runs, the form waits and its button shows loading; the answer
//! closes the form (the row changes when the overview reaches the model); a
//! refusal or no answer shows under the form, what was typed kept, or in
//! the row for Remove. A Save whose row left the overview while it waited
//! closes its form whatever the answer. Remove asks first, with the app's
//! shared question ([`question::ask`]: Cancel has the focus, Enter is
//! Cancel), where the app could not put the entry back: for every variable
//! of the agent's environment, and for an entry that runs a command
//! ([`SecretRowVm::remove_question`]); a plugin's `env` or `provider` entry
//! goes at once. Its Remove does nothing if the row has left the overview,
//! or is no entry of the file any more, meanwhile. A Remove pressed by the
//! keyboard leaves the focus on the nearest control still there, as soon as
//! the overview takes its button away (the link sends it before the
//! command's answer): the row's Change for a plugin's secret, Add variable
//! for a variable, whose row goes. The log names the command's kind, and
//! for a plugin's secret its plugin's id and key, cleaned and cut, and has
//! one fixed line when Remove asks and one when it goes ahead; never a
//! variable's name, what was typed or what a question says.

use futures::FutureExt as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Escape, Input, InputEvent, InputState};
use gpui_kit::component::label::Label;
use gpui_kit::component::{h_flex, v_flex, Disableable as _, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, App, AppContext as _, ClickEvent, Context, ElementId, Entity, FocusHandle,
    Focusable as _, FontWeight, Hsla, InteractiveElement as _, IntoElement, ParentElement as _,
    Role, SharedString, StatefulInteractiveElement as _, Styled as _, Subscription,
    TestSupportExt as _, Window,
};
use smithagents_core::secrets::{FileState, PointerInput, SecretsOverview};

use super::appearance::{Choice, OptionVm};
use super::{caption, Paint, SettingsPane};
use crate::link::{LinkError, SecretAnswer, SecretCommands};
use crate::model::Connection;
use crate::secrets_vm::{
    chosen, field_label, form_start, name_problem, new_variable_name, pointer_of, pointer_problem,
    points_to_choices, secret_error_text, secrets_vm, PluginGroupVm, PointsTo, RowTarget,
    SecretRowVm, SecretsVm, StateTone, ADD_VARIABLE_LABEL, AGENT_ENV_CAPTION, AGENT_ENV_HELP,
    CANCEL_LABEL, CHANGE_LABEL, CHECKING_LABEL, CHECK_GOES_ON_TEXT, CHECK_NOW_LABEL,
    COMMAND_BY_HAND_NOTE, FIELD_NOTE, FILE_STOPS_AGENTS, INHERITED_NOT_MASKED, NAME_LABEL,
    NAME_PLACEHOLDER, NOT_SAID_YET_TEXT, NO_PLUGIN_SECRETS_TEXT, NO_WALL, POINTS_TO_LABEL,
    PROVIDERS_CAPTION, REMOTE_VARIABLE_NOTE, REMOVE_LABEL, SAVE_LABEL, SECRETS_INTRO,
};
use crate::shell_state::{RightView, ShellState};
use crate::theme_adapter::token_paint;
use crate::tools_vm::shown_text;
use crate::view_models::{SettingsSection, DAEMON_SILENT_TEXT, NOT_CONNECTED_TEXT};
use crate::views::answered;
use crate::views::question::{self, Question};
use crate::views::rail::RailEntry;

/// Element id of the section's first line.
pub const SECRETS_INTRO_ID: &str = "secrets-intro";
/// Element id of the "Check now" button.
pub const SECRETS_CHECK_ID: &str = "secrets-check";
/// Element id of the line under Check now (a status): why the last check
/// failed, or that the daemon goes on checking.
pub const SECRETS_CHECK_ERROR_ID: &str = "secrets-check-error";
/// Element id of the file's line, while `secrets.toml` cannot be used.
pub const SECRETS_FILE_ID: &str = "secrets-file";
/// Element id of the line under the file's line: what a file that cannot
/// be used stops.
pub const SECRETS_FILE_NOTE_ID: &str = "secrets-file-note";
/// Element id of the line shown without an overview: the daemon has not
/// said yet, or the app is not connected.
pub const SECRETS_UNKNOWN_ID: &str = "secrets-unknown";
/// Element id of the agent's environment, a group named "Agent
/// environment".
pub const AGENT_ENV_GROUP_ID: &str = "secrets-agent-env";
/// Element id of the agent environment's help line.
pub const AGENT_ENV_HELP_ID: &str = "secrets-agent-env-help";
/// Element id of the line that says an inherited value is not masked.
pub const AGENT_ENV_INHERITED_ID: &str = "secrets-agent-env-inherited";
/// Element id of the line that says daemons on one computer are no wall.
pub const AGENT_ENV_NO_WALL_ID: &str = "secrets-agent-env-no-wall";
/// Element id of the line in place of the variables when there is none.
pub const AGENT_ENV_EMPTY_ID: &str = "secrets-agent-env-empty";
/// Element id of the "Add variable" button.
pub const ADD_VARIABLE_ID: &str = "secrets-add-variable";
/// Element id of the providers' lines, a group named "Providers".
pub const PROVIDERS_GROUP_ID: &str = "secrets-providers";
/// Element id of the line in place of the plugins' groups when no plugin
/// declares a secret.
pub const NO_PLUGIN_SECRETS_ID: &str = "secrets-no-plugin-secrets";
/// Element id of the line of the entries nothing uses.
pub const UNUSED_LINE_ID: &str = "secrets-unused";
/// Element id of the form that changes a pointer (a group named for what
/// opened it), under its row or under Add variable.
pub const SECRET_FORM_ID: &str = "secrets-form";
/// Element id of the form's Name field, a new variable's only.
pub const SECRET_NAME_INPUT_ID: &str = "secrets-form-name";
/// Element id of the form's choice of what the pointer is (a radio group
/// named "Points to"; its radios are `0..`).
pub const POINTS_TO_ID: &str = "secrets-points-to";
/// Element id of the form's one pointer field: a variable's name, or a
/// provider's reference.
pub const SECRET_FIELD_INPUT_ID: &str = "secrets-form-field";
/// Element id of the line under the field while its text could not be
/// shown as typed (a status); Save is off meanwhile.
pub const SECRET_FIELD_PROBLEM_ID: &str = "secrets-form-field-problem";
/// Element id of the note under the choice: a command is written by hand.
pub const SECRET_FORM_NOTE_ID: &str = "secrets-form-note";
/// Element id of the note under that one for a runtime on another machine,
/// while the variable is chosen.
pub const SECRET_REMOTE_NOTE_ID: &str = "secrets-form-remote-note";
/// Element id of the form's "Save" button.
pub const SECRET_SAVE_ID: &str = "secrets-form-save";
/// Element id of the form's "Cancel" button.
pub const SECRET_CANCEL_ID: &str = "secrets-form-cancel";
/// Element id of the line at the bottom of the form (a status): why the
/// last Save failed.
pub const SECRET_FORM_ERROR_ID: &str = "secrets-form-error";
/// Element id of the muted line under the form's field whenever the form is
/// open ([`FIELD_NOTE`]): never the secret itself. It sits above the line
/// that says the field's text cannot be shown as typed when both show.
///
/// It is not the field's accessible description: the kit's `Input`
/// (gpui-component 0.11) gives its text field a label, a placeholder and an
/// id, and no description, so the note is the line read after the field.
pub const SECRET_FIELD_NOTE_ID: &str = "secrets-form-field-note";
/// Element id of the line under a new variable's Name while it names a
/// variable the overview lists (a status, [`name_problem`]'s); Save is off
/// meanwhile, and says why.
pub const SECRET_NAME_PROBLEM_ID: &str = "secrets-form-name-problem";
/// Element id of the title of Remove's question.
pub const SECRET_REMOVE_TITLE_ID: &str = "secrets-remove-title";
/// Element id of the text of Remove's question.
pub const SECRET_REMOVE_TEXT_ID: &str = "secrets-remove-text";
/// Element id of Remove's question's Cancel, which has the focus.
pub const SECRET_REMOVE_CANCEL_ID: &str = "secrets-remove-cancel";
/// Element id of Remove's question's "Remove", the only way to go ahead.
pub const SECRET_REMOVE_CONFIRM_ID: &str = "secrets-remove-confirm";

/// The size of a state's mark, and of the warning's.
const MARK_SIZE: f32 = 6.;
/// How many characters of a plugin's id or of a secret's key a log line
/// holds (for a runtime on another machine, that machine's text).
const MAX_LOGGED_ID_CHARS: usize = 64;

/// Element id of the agent environment's `ix`th sign-in line.
pub fn sign_in_line_id(ix: usize) -> ElementId {
    ElementId::Name(format!("secrets-sign-in-{ix}").into())
}

/// Element id of the `ix`th provider's line.
pub fn provider_line_id(ix: usize) -> ElementId {
    ElementId::Name(format!("secrets-provider-{ix}").into())
}

/// Element id of a plugin's group, named by the plugin's name.
pub fn plugin_group_id(plugin_id: &str) -> ElementId {
    ElementId::Name(format!("secrets-plugin-{plugin_id}").into())
}

/// What a row's ids start with: `secrets-var-<name>`, or
/// `secrets-plugin-<plugin id>/<key>`. No variable's name, plugin id or key
/// holds a `/`, so no two rows' ids, nor a row's and one of its parts', are
/// alike. An id is never shown, so it names the target as it came.
fn row_stem(target: &RowTarget) -> String {
    match target {
        RowTarget::Variable { name } => format!("secrets-var-{name}"),
        RowTarget::Plugin { plugin_id, key } => format!("secrets-plugin-{plugin_id}/{key}"),
    }
}

/// Element id of a part of a row: its stem, `/`, the part.
fn row_part(target: &RowTarget, part: &str) -> ElementId {
    ElementId::Name(format!("{}/{part}", row_stem(target)).into())
}

/// Element id of a row, a group named by its title (and key).
pub fn secret_row_id(target: &RowTarget) -> ElementId {
    ElementId::Name(row_stem(target).into())
}

/// Element id of a row's origin.
pub fn secret_origin_id(target: &RowTarget) -> ElementId {
    row_part(target, "origin")
}

/// Element id of a row's state, its word.
pub fn secret_state_id(target: &RowTarget) -> ElementId {
    row_part(target, "state")
}

/// Element id of a row's state's mark, before its word.
pub fn secret_state_mark_id(target: &RowTarget) -> ElementId {
    row_part(target, "state-mark")
}

/// Element id of a row's state's sentence.
pub fn secret_message_id(target: &RowTarget) -> ElementId {
    row_part(target, "message")
}

/// Element id of the daemon's warning in a row.
pub fn secret_warning_id(target: &RowTarget) -> ElementId {
    row_part(target, "warning")
}

/// Element id of the warning's mark, before its text.
pub fn secret_warning_mark_id(target: &RowTarget) -> ElementId {
    row_part(target, "warning-mark")
}

/// Element id of a row's "Change" button.
pub fn secret_change_id(target: &RowTarget) -> ElementId {
    row_part(target, "change")
}

/// Element id of a row's "Remove" button.
pub fn secret_remove_id(target: &RowTarget) -> ElementId {
    row_part(target, "remove")
}

/// Element id of the line in a row that says why its last command failed
/// (a status).
pub fn secret_row_error_id(target: &RowTarget) -> ElementId {
    row_part(target, "error")
}

/// The secrets command in flight, one at a time for the whole section.
/// Never logged: a command that names a row holds a variable's name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum SecretsBusy {
    /// Check now.
    Check,
    /// The form's Save.
    Save,
    /// A row's Remove, and the focus of its button when the keyboard
    /// pressed it: once the button is gone, the focus moves on.
    Remove(RowTarget, Option<FocusHandle>),
}

/// What the form is for: a row's pointer (its target as the daemon gave
/// it), or a new variable of the agent's environment. Also the control the
/// focus goes back to: that row's Change, or Add variable. No `Debug`: it
/// holds a variable's name.
#[derive(Clone, PartialEq, Eq)]
pub(super) enum FormFor {
    Row(RowTarget),
    NewVariable,
}

/// The one open form. No `Debug`: it holds a variable's name and what the
/// owner typed, which no log line may hold.
pub(super) struct SecretForm {
    of: FormFor,
    /// The row's ([`SecretRowVm::providers_allowed`]); true for a new
    /// variable.
    providers_allowed: bool,
    /// The choice as the owner made it; [`chosen`] reads it at each frame.
    choice: PointsTo,
    /// A new variable's name.
    name: Option<Entity<InputState>>,
    /// The pointer: a variable's name, or a provider's reference.
    field: Entity<InputState>,
    /// The placeholder the field shows, that of the choice in effect.
    placeholder: Option<String>,
    /// Why the last Save failed, at the bottom of the form; typing clears
    /// it.
    error: Option<String>,
    /// Tracked by the form's group, to tell whether the focus is in it.
    focus: FocusHandle,
    _inputs: Vec<Subscription>,
}

/// What Save sends: a row's target as the daemon gave it, or the new
/// variable's name trimmed, and the pointer [`pointer_of`] makes of the
/// field.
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

/// A plugin's id or a secret's key as a log line holds it: cleaned, cut.
fn logged(text: &str) -> String {
    shown_text(text, MAX_LOGGED_ID_CHARS)
}

/// The command that sends `edit`, its answer reduced to whether it was made
/// (the row changes when the overview reaches the model).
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

/// The command that removes `target`'s entry.
fn remove_command(commands: &dyn SecretCommands, target: &RowTarget) -> SecretAnswer<()> {
    match target {
        RowTarget::Plugin { plugin_id, key } => commands
            .remove_plugin_secret(plugin_id, key)
            .map(|answer| answer.map(|_| ()))
            .boxed_local(),
        RowTarget::Variable { name } => commands.remove_agent_variable(name),
    }
}

/// The row of `target` among `vm`'s.
fn find_row<'a>(vm: &'a SecretsVm, target: &RowTarget) -> Option<&'a SecretRowVm> {
    vm.variables
        .iter()
        .chain(vm.plugins.iter().flat_map(|group| group.rows.iter()))
        .find(|row| row.target == *target)
}

/// Whether `overview` still has `target`'s row.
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

/// Whether the Secrets section is in view: the right dock is open and shows
/// Settings, and the section is expanded.
pub(super) fn secrets_in_view(state: &ShellState) -> bool {
    state.right_dock_open()
        && state.right_view() == RightView::Entry(RailEntry::Settings)
        && state.settings_section_expanded(SettingsSection::Secrets)
}

impl SettingsPane {
    /// Notes whether the section is in view, and reads the overview again
    /// when it comes into view while connected.
    pub(super) fn notice_secrets_in_view(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let in_view = secrets_in_view(self.state.read(cx));
        let came_into_view = in_view && !self.secrets_in_view;
        self.secrets_in_view = in_view;
        if came_into_view && self.connection == Connection::Connected {
            self.refresh_secrets(window, cx);
        }
    }

    /// Reads the overview again; it reaches the model through the link. A
    /// newer read replaces one still running. Its failure is logged at debug
    /// and shown nowhere.
    fn refresh_secrets(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (command, timeout) = {
            let state = self.state.read(cx);
            (
                state
                    .secret_commands()
                    .map(|commands| commands.refresh_secrets()),
                state.command_timeout(),
            )
        };
        let Some(command) = command else {
            tracing::debug!("no link to read the secrets through");
            return;
        };
        tracing::debug!("reading the secrets again");
        let timer = cx.background_executor().timer(timeout);
        self.secrets_refresh = Some(cx.spawn_in(window, async move |this, cx| {
            match answered(command, timer).await {
                None => tracing::debug!("the daemon did not answer a read of the secrets in time"),
                Some(Ok(_)) => tracing::debug!("the secrets read again"),
                Some(Err(e)) => {
                    tracing::debug!(error = %e.logged(), "cannot read the secrets again");
                }
            }
            let _ = this.update(cx, |this, _| this.secrets_refresh = None);
        }));
    }

    /// Check now: asks the daemon to check every secret. Does nothing while
    /// a secrets command is in flight, or while not connected.
    fn check_secrets(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.secrets_busy.is_some() {
            tracing::debug!("a secrets command is already in flight");
            return;
        }
        let (command, timeout) = {
            let state = self.state.read(cx);
            if state.model().connection() != Connection::Connected {
                return;
            }
            (
                state
                    .secret_commands()
                    .map(|commands| commands.check_secrets()),
                state.command_timeout(),
            )
        };
        let Some(command) = command else {
            self.secrets_check_error = Some(NOT_CONNECTED_TEXT.to_owned());
            cx.notify();
            return;
        };
        tracing::debug!("checking the secrets");
        self.secrets_check_error = None;
        let timer = cx.background_executor().timer(timeout);
        let task = cx.spawn_in(window, async move |this, cx| {
            let answer = answered(command, timer).await;
            let _ = this.update(cx, |this, cx| this.finish_check(answer, cx));
        });
        self.secrets_busy = Some((SecretsBusy::Check, task));
        cx.notify();
    }

    /// `answer` is `None` when the daemon did not answer in time: it goes
    /// on, and each state it finds reaches the rows as it is found. On
    /// success the overview reaches the model through the link.
    fn finish_check(
        &mut self,
        answer: Option<Result<SecretsOverview, LinkError>>,
        cx: &mut Context<Self>,
    ) {
        if !matches!(self.secrets_busy, Some((SecretsBusy::Check, _))) {
            return;
        }
        self.secrets_busy = None;
        match answer {
            None => {
                tracing::debug!(
                    "the daemon is still checking the secrets after the command timeout"
                );
                self.secrets_check_error = Some(CHECK_GOES_ON_TEXT.to_owned());
            }
            Some(Ok(_)) => {
                tracing::debug!("the secrets are checked");
                self.secret_row_error = None;
            }
            Some(Err(e)) => {
                tracing::warn!(error = %e.logged(), "cannot check the secrets");
                self.secrets_check_error = Some(secret_error_text(&e));
            }
        }
        cx.notify();
    }

    /// The connection dropped: what the line under Check now said goes (a
    /// check that went on, or a refusal, is no longer news), and the secrets
    /// command in flight, if any, is given up: its answer, if one comes, is
    /// never applied, and its control says the daemon did not answer.
    pub(super) fn give_up_secrets(&mut self) {
        self.secrets_check_error = None;
        let Some((busy, _)) = self.secrets_busy.take() else {
            return;
        };
        tracing::warn!("the connection dropped while a secrets command waited");
        match busy {
            SecretsBusy::Check => {
                self.secrets_check_error = Some(DAEMON_SILENT_TEXT.to_owned());
            }
            SecretsBusy::Save => self.set_secret_form_error(DAEMON_SILENT_TEXT.to_owned()),
            SecretsBusy::Remove(target, _) => {
                self.secret_row_error = Some((target, DAEMON_SILENT_TEXT.to_owned()));
            }
        }
    }

    /// How many choices the open form's "Points to" offers (none without a
    /// form), so the radio group has a focus handle for each.
    pub(super) fn points_to_count(&self, cx: &App) -> usize {
        let Some(form) = &self.secret_form else {
            return 0;
        };
        self.state.read(cx).model().secrets().map_or(0, |overview| {
            points_to_choices(overview, form.providers_allowed).len()
        })
    }

    /// The form's choice `ix` of "Points to" is chosen; nothing while a
    /// secrets command runs. The field keeps its text; its label and
    /// placeholder follow ([`SettingsPane::sync_secret_placeholder`]).
    pub(super) fn choose_points_to(&mut self, ix: usize, cx: &mut Context<Self>) {
        if self.secrets_busy.is_some() {
            return;
        }
        let choice = {
            let (Some(form), Some(overview)) =
                (&self.secret_form, self.state.read(cx).model().secrets())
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
        cx.notify();
    }

    /// Gives the open form's field the placeholder of the choice in effect,
    /// keeping its text, its caret and its focus: it follows the owner's
    /// choice, and an overview that no longer lists the chosen provider.
    /// Each frame, before the form is drawn (a choice is made without a
    /// window at hand).
    pub(super) fn sync_secret_placeholder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let wanted = {
            let (Some(form), Some(overview)) =
                (&self.secret_form, self.state.read(cx).model().secrets())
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

    /// Opens the form for `of`, a row's (Change) or a new variable's (Add
    /// variable), from the row's pointer; any other form open closes and
    /// what was typed in it is dropped. Its first field takes the focus.
    /// `of`'s form open already keeps what was typed, and only takes the
    /// focus. Nothing while a secrets command runs, without an overview, or
    /// for a row no longer there.
    fn open_secret_form(&mut self, of: FormFor, window: &mut Window, cx: &mut Context<Self>) {
        if self.secrets_busy.is_some() {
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
            let Some(overview) = self.state.read(cx).model().secrets() else {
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
        cx.notify();
    }

    /// Something was typed in the form: its error line goes (the field's
    /// own sentence follows the text).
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

    /// Cancel, or Escape in a field: closes the form, dropping what was
    /// typed, and gives the focus back to the control that opened it.
    /// Nothing while a secrets command runs (the form waits).
    fn cancel_secret_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.secrets_busy.is_some() {
            return;
        }
        let Some(form) = self.secret_form.take() else {
            return;
        };
        tracing::debug!("the secrets form is cancelled");
        self.return_secret_focus(form.of, window, cx);
        cx.notify();
    }

    /// Gives the focus to `to`'s control: that row's Change, or Add
    /// variable when it is a new variable's or the row is gone (the pane
    /// itself without an overview). The control tracks
    /// `secret_return_focus` from the next frame on.
    fn return_secret_focus(&mut self, to: FormFor, window: &mut Window, cx: &mut Context<Self>) {
        let to = {
            let Some(overview) = self.state.read(cx).model().secrets() else {
                self.focus.focus(window, cx);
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

    /// Whether `of`'s control is the one the focus goes back to.
    fn focus_returns_to(&self, of: &FormFor) -> bool {
        self.secret_return.as_ref() == Some(of)
    }

    /// A form whose row is gone (removed here or elsewhere, or no overview
    /// any more) closes, unless its Save waits: the answer decides, and the
    /// form closes when it comes, whatever it is ([`Self::finish_save`]
    /// calls this again). The focus, if it was in the form, goes to the
    /// nearest control still there at once, even while the Save waits: the
    /// form is no longer drawn, and a focus left in it would be taken by the
    /// shell as the frame drops it.
    pub(super) fn notice_secret_form_gone(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let gone = {
            let Some(form) = &self.secret_form else {
                return;
            };
            match (self.state.read(cx).model().secrets(), &form.of) {
                (None, _) => true,
                (Some(_), FormFor::NewVariable) => false,
                (Some(overview), FormFor::Row(target)) => !has_row(overview, target),
            }
        };
        if !gone {
            return;
        }
        if matches!(self.secrets_busy, Some((SecretsBusy::Save, _))) {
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
        tracing::debug!("the secrets form's row is gone");
        if self.focus_in_form(&form, window, cx) {
            self.return_secret_focus(form.of, window, cx);
        }
    }

    /// Whether the keyboard focus is in `form`, drawn or not: in its group,
    /// in one of its fields or on a choice of its "Points to" (their
    /// handles outlive a frame the form is not drawn in, under a row the
    /// overview no longer has), or nowhere (the button that had it is gone).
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

    /// A Remove pressed by the keyboard waits, and the overview has taken
    /// its button away (its row gone, or no longer an entry of the file):
    /// the focus, still on that button, goes to the nearest control there
    /// now, the row's Change, or Add variable when the row is gone. The
    /// link sends the overview before the command's answer.
    pub(super) fn notice_remove_button_gone(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((SecretsBusy::Remove(target, Some(focused)), _)) = &self.secrets_busy else {
            return;
        };
        if !focused.is_focused(window) {
            return;
        }
        let gone = self
            .state
            .read(cx)
            .model()
            .secrets()
            .is_none_or(|overview| {
                !find_row(&secrets_vm(overview), target).is_some_and(|row| row.removable)
            });
        if gone {
            tracing::debug!("the removed secret's button is gone");
            self.return_secret_focus(FormFor::Row(target.clone()), window, cx);
        }
    }

    /// What Save would send now, or `None` while it is off: a secrets
    /// command runs, there is no overview, the file cannot be used (the
    /// daemon refuses every edit then), a field it needs is empty, the
    /// field's text would not show as typed, or a new variable's Name is
    /// one the overview lists ([`name_problem`]). The pointer is
    /// [`pointer_of`] the choice in effect ([`chosen`]), so it is what the
    /// field's label asks for.
    fn secret_edit(&self, cx: &App) -> Option<Edit> {
        if self.secrets_busy.is_some() {
            return None;
        }
        let form = self.secret_form.as_ref()?;
        let overview = self.state.read(cx).model().secrets()?;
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

    /// Save, or Enter in a field: sends the form's pointer through the
    /// command timeout. Nothing while Save is off ([`Self::secret_edit`]).
    fn save_secret(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(edit) = self.secret_edit(cx) else {
            return;
        };
        let plugin = match &edit {
            Edit::Plugin { plugin_id, key, .. } => Some((logged(plugin_id), logged(key))),
            Edit::Variable { .. } => None,
        };
        let (command, timeout) = {
            let state = self.state.read(cx);
            (
                state
                    .secret_commands()
                    .map(|commands| edit_command(commands, edit)),
                state.command_timeout(),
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
        let timer = cx.background_executor().timer(timeout);
        let task = cx.spawn_in(window, async move |this, cx| {
            let answer = answered(command, timer).await;
            let _ = this.update_in(cx, |this, window, cx| this.finish_save(answer, window, cx));
        });
        self.secrets_busy = Some((SecretsBusy::Save, task));
        cx.notify();
    }

    /// `answer` is `None` when the daemon did not answer in time. The answer
    /// closes the form, and gives the focus back to the control that opened
    /// it when the focus was in the form (or nowhere); the row changes when
    /// the overview reaches the model, and a row's failure line goes. A
    /// failure stays under the form, unless its row left the overview while
    /// the Save waited: then the form closes, as any form whose row goes.
    fn finish_save(
        &mut self,
        answer: Option<Result<(), LinkError>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !matches!(self.secrets_busy, Some((SecretsBusy::Save, _))) {
            return;
        }
        self.secrets_busy = None;
        match answer {
            None => {
                tracing::warn!("the daemon did not answer a secrets edit in time");
                self.set_secret_form_error(DAEMON_SILENT_TEXT.to_owned());
            }
            Some(Ok(())) => {
                tracing::debug!("the secret's pointer is set");
                self.secret_row_error = None;
                if let Some(form) = self.secret_form.take() {
                    if self.focus_in_form(&form, window, cx) {
                        self.return_secret_focus(form.of, window, cx);
                    }
                }
            }
            Some(Err(e)) => {
                tracing::warn!(error = %e.logged(), "cannot set the secret's pointer");
                self.set_secret_form_error(secret_error_text(&e));
            }
        }
        self.notice_secret_form_gone(window, cx);
        cx.notify();
    }

    /// A row's Remove: asks first where the row says so
    /// ([`SecretRowVm::remove_question`]), with the app's shared question
    /// (Cancel has the focus and Enter is Cancel; only its "Remove" goes
    /// ahead), else removes the entry at once. Nothing while a secrets
    /// command runs, or for a row that is no entry of the file. `focused`
    /// is the button's focus when the keyboard pressed it (the question
    /// gives the focus back to the button as it closes).
    fn ask_remove(
        &mut self,
        target: RowTarget,
        focused: Option<FocusHandle>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.secrets_busy.is_some() {
            tracing::debug!("a secrets command is already in flight");
            return;
        }
        let asked = {
            let Some(overview) = self.state.read(cx).model().secrets() else {
                return;
            };
            let vm = secrets_vm(overview);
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
        let pane = cx.entity().downgrade();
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
                let _ = pane.update(cx, |pane, cx| {
                    pane.confirm_remove(target, focused, window, cx)
                });
            },
            window,
            cx,
        );
    }

    /// The question's "Remove": removes the entry, unless the row has left
    /// the overview, or is no entry of the file any more, while the question
    /// was open; then nothing is sent and nothing is said.
    fn confirm_remove(
        &mut self,
        target: RowTarget,
        focused: Option<FocusHandle>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        tracing::debug!("the removal of a secret's pointer is confirmed");
        let still = self
            .state
            .read(cx)
            .model()
            .secrets()
            .is_some_and(|overview| {
                find_row(&secrets_vm(overview), &target).is_some_and(|row| row.removable)
            });
        if !still {
            tracing::debug!("the secret's entry is gone; nothing is removed");
            return;
        }
        self.remove_secret(target, focused, window, cx);
    }

    /// Sends the removal of `target`'s entry through the command timeout.
    /// Nothing while a secrets command runs. `focused`: the button's focus,
    /// when the keyboard pressed it; once the entry is removed, or the
    /// overview takes the button away first, the focus goes to the nearest
    /// control still there.
    fn remove_secret(
        &mut self,
        target: RowTarget,
        focused: Option<FocusHandle>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.secrets_busy.is_some() {
            tracing::debug!("a secrets command is already in flight");
            return;
        }
        let (command, timeout) = {
            let state = self.state.read(cx);
            (
                state
                    .secret_commands()
                    .map(|commands| remove_command(commands, &target)),
                state.command_timeout(),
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
        let sent = target.clone();
        let timer = cx.background_executor().timer(timeout);
        let task = cx.spawn_in(window, async move |this, cx| {
            let answer = answered(command, timer).await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.finish_remove(&sent, answer, window, cx)
            });
        });
        self.secrets_busy = Some((SecretsBusy::Remove(target, focused), task));
        cx.notify();
    }

    /// `answer` is `None` when the daemon did not answer in time. A failure
    /// shows in the row; a success changes nothing until the overview
    /// reaches the model, but the focus, if it is still on the button (the
    /// keyboard pressed it), moves to the nearest control that stays.
    fn finish_remove(
        &mut self,
        target: &RowTarget,
        answer: Option<Result<(), LinkError>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let focused = match &self.secrets_busy {
            Some((SecretsBusy::Remove(sent, focused), _)) if sent == target => focused.clone(),
            _ => return,
        };
        self.secrets_busy = None;
        match answer {
            None => {
                tracing::warn!("the daemon did not answer a secrets removal in time");
                self.secret_row_error = Some((target.clone(), DAEMON_SILENT_TEXT.to_owned()));
            }
            Some(Ok(())) => {
                tracing::debug!("the secret's pointer is removed");
                self.secret_row_error = None;
                if focused.is_some_and(|handle| handle.is_focused(window)) {
                    // A variable's row goes with its entry; a plugin's
                    // secret keeps its row, and its Change.
                    let to = match target {
                        RowTarget::Variable { .. } => FormFor::NewVariable,
                        RowTarget::Plugin { .. } => FormFor::Row(target.clone()),
                    };
                    self.return_secret_focus(to, window, cx);
                }
            }
            Some(Err(e)) => {
                tracing::warn!(error = %e.logged(), "cannot remove the secret's pointer");
                self.secret_row_error = Some((target.clone(), secret_error_text(&e)));
            }
        }
        cx.notify();
    }

    pub(super) fn secrets_content(&self, paint: &Paint, cx: &Context<Self>) -> impl IntoElement {
        let state = self.state.read(cx);
        let model = state.model();
        let connected = model.connection() == Connection::Connected;
        let busy = self.secrets_busy.as_ref().map(|(busy, _)| busy.clone());
        let tones = Tones::new(state, cx);
        let body = match model.secrets() {
            Some(overview) => self
                .secrets_body(overview, busy.is_some(), paint, &tones, cx)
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
            .child(self.check_now(busy.as_ref(), connected, paint, cx))
            .child(body)
    }

    /// Check now, and the line under it.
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
                // The daemon going on is no failure.
                let color = if text == CHECK_GOES_ON_TEXT {
                    paint.muted_foreground
                } else {
                    paint.destructive
                };
                this.child(status_line(SECRETS_CHECK_ERROR_ID.into(), text, color))
            })
    }

    /// Everything the overview says, under Check now.
    fn secrets_body(
        &self,
        overview: &SecretsOverview,
        busy: bool,
        paint: &Paint,
        tones: &Tones,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let vm = secrets_vm(overview);
        // The daemon refuses every edit while the file cannot be used.
        let edits_disabled = busy || vm.file_unusable;
        let rows = Rows {
            pane: self,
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

    /// The open form, a group named `name` (what opened it): the Name for a
    /// new variable and why it cannot be sent, "Points to", the notes, the
    /// field, the line that it is never the secret itself and why its text
    /// cannot be sent, Save and Cancel, and why the last Save failed. While
    /// a secrets command runs, all of it waits.
    fn secret_form_view(
        &self,
        form: &SecretForm,
        overview: &SecretsOverview,
        name: SharedString,
        paint: &Paint,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let waits = self.secrets_busy.is_some();
        let saving = matches!(self.secrets_busy, Some((SecretsBusy::Save, _)));
        let in_effect = chosen(&form.choice, overview, form.providers_allowed);
        let options = points_to_choices(overview, form.providers_allowed)
            .into_iter()
            .map(|(choice, label)| OptionVm {
                label,
                selected: choice == in_effect,
            })
            .collect();
        let field_name: SharedString = field_label(&form.choice, overview, form.providers_allowed)
            .0
            .into();
        let remote = in_effect == PointsTo::Variable && self.state.read(cx).workspace_is_remote();
        let problem = pointer_problem(&form.field.read(cx).value());
        let name_taken = form
            .name
            .as_ref()
            .and_then(|input| name_problem(&input.read(cx).value(), overview));
        // Why Save is off, when a field is why: the Name's first, as it is
        // drawn first.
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
            // The inputs pass Escape on; it ends here.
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
            .child(self.radio_group(Choice::PointsTo, options, paint, cx))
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
                            // A Save that is off because of a field says
                            // why.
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

/// The colours of the states' marks and of the daemon's warning, from the
/// theme's tokens.
struct Tones {
    neutral: Hsla,
    ok: Hsla,
    warn: Hsla,
    error: Hsla,
}

impl Tones {
    fn new(state: &ShellState, cx: &App) -> Self {
        let native = state.native_theme();
        let paint = |tone: StateTone| token_paint(native, tone.token(), cx);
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

/// How this frame draws the rows: the pane (the command in flight, the row
/// whose last command failed, the open form), the overview the form reads,
/// and whether the edits wait.
struct Rows<'a> {
    pane: &'a SettingsPane,
    overview: &'a SecretsOverview,
    edits_disabled: bool,
}

impl Rows<'_> {
    /// A plugin's secrets, in a group named by the plugin's name.
    fn plugin_group(
        &self,
        group: PluginGroupVm,
        paint: &Paint,
        tones: &Tones,
        cx: &Context<SettingsPane>,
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

    /// One row, a group named by its title (and a plugin secret's key), with
    /// the form under it while it is open for the row.
    fn row(
        &self,
        row: SecretRowVm,
        paint: &Paint,
        tones: &Tones,
        cx: &Context<SettingsPane>,
    ) -> impl IntoElement {
        let pane = self.pane;
        let target = &row.target;
        let of = FormFor::Row(target.clone());
        let error = pane
            .secret_row_error
            .as_ref()
            .filter(|(failed, _)| failed == target)
            .map(|(_, text)| text.clone());
        let removing = matches!(
            &pane.secrets_busy,
            Some((SecretsBusy::Remove(sent, _), _)) if sent == target
        );
        let form = pane.secret_form.as_ref().filter(|form| form.of == of);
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
                // A warning, in the daemon's words: the row's state is its own.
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
                            .when(pane.focus_returns_to(&of), |button| {
                                button.track_focus(&pane.secret_return_focus)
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
                this.child(pane.secret_form_view(
                    form,
                    self.overview,
                    change_name.into(),
                    paint,
                    cx,
                ))
            })
    }
}

/// A line of text in the accessibility tree: a label with its id.
fn line(id: impl Into<ElementId>, text: impl Into<SharedString>, color: Hsla) -> impl IntoElement {
    Label::new(text).id(id).text_xs().text_color(color)
}

/// A line that announces itself (a status): a failure, or a check that goes
/// on.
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

/// A state's mark, or the warning's: a dot in `color`, beside its word.
fn mark(id: ElementId, color: Hsla) -> impl IntoElement + gpui_kit::Styled {
    div()
        .id(id)
        .test_support()
        .flex_none()
        .size(px(MARK_SIZE))
        .rounded_full()
        .bg(color)
}
