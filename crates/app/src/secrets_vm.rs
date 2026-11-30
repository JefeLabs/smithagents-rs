//! What the Settings pane's Secrets section says, from the daemon's secrets
//! overview: its texts, a row per variable of the agent's environment and
//! per secret a plugin declares, the lines of the file, the providers and
//! the entries nothing uses, the sign-in line of each agent program a
//! variable assigns, the choices and the field of its one form, and the
//! sentence of a secrets command that failed. Derived without GPUI so it can
//! be unit-tested: it draws nothing, sends nothing and logs nothing.
//!
//! Every text of the overview is another party's: a plugin's name, a
//! secret's label and key, a provider's name, reference label, example and
//! sentence, a variable's name, a pointer's program, command and reference,
//! a state's sentence, the daemon's warning and the file's sentence (for a
//! Workspace on another machine, all of it that machine's daemon's). Each is
//! shown through the app's cleaner ([`shown_text`]): on one line, every
//! hidden character a space, cut to a bound (a name, a label or a key at
//! [`MAX_SHOWN_LABEL_CHARS`]; a program, a reference or a sentence at
//! [`MAX_SHOWN_MESSAGE_CHARS`]; a refusal at 300 characters, then `…`).
//! What goes back to the daemon (a row's [`RowTarget`], the pointer its form
//! starts from, [`SecretRowVm::prefill`]) is the daemon's text as it came;
//! a pointer whose text the cleaner would change is not filled in, so the
//! form never sends back a changed copy of it. By the same rule, a pointer
//! typed that the cleaner would change is not sent ([`pointer_problem`]), so
//! nothing is saved that a row would then show otherwise than it was typed.
//!
//! Nothing here holds a secret's value: the overview carries none, and the
//! form's one field is a pointer, a variable's name or a provider's
//! reference.

use smithagents_client::ClientError;
use smithagents_core::secrets::{
    assigns_sign_in, AgentVariable, FileState, PluginSecrets, PointerInput, ProviderInfo,
    SecretOrigin, SecretState, SecretStatus, SecretsOverview, SignInRule, UnusedEntry,
    CLAUDE_CODE_SIGN_IN,
};

use crate::feedback::text::LINK_STOPPED_TEXT;
use crate::link::LinkError;
use crate::tools_vm::{shown_text, MAX_SHOWN_LABEL_CHARS, MAX_SHOWN_MESSAGE_CHARS};
use crate::view_models::{DAEMON_UNREACHABLE_TEXT, FILE_UNREADABLE_TEXT, NOT_CONNECTED_TEXT};

// ---- Texts ------------------------------------------------------------------

/// The section's first line.
pub const SECRETS_INTRO: &str = "SmithAgents keeps no secret. Each row is a pointer the daemon \
     follows when the secret is needed: a variable, a command, or a reference a provider \
     resolves.";
/// The button that asks the daemon to check every secret.
pub const CHECK_NOW_LABEL: &str = "Check now";
/// [`CHECK_NOW_LABEL`] while the check runs.
pub const CHECKING_LABEL: &str = "Checking…";
/// Under Check now when the check outlasts the command timeout: the daemon
/// goes on, and each state it finds reaches the rows as it is found.
pub const CHECK_GOES_ON_TEXT: &str =
    "The daemon is still checking: each row changes as its state is found.";
/// What follows the daemon's sentence for a file it cannot use
/// (`secrets.toml cannot be used: REASON`).
pub const FILE_UNUSABLE_TAIL: &str = ". Nothing resolves until it is fixed.";
/// Under the file's line while the file cannot be used (`docs/plugins.md`,
/// the agent's environment).
pub const FILE_STOPS_AGENTS: &str = "A mistake in a plugin's table stops every agent's messages, \
     starts and polish passes until it is fixed.";
/// The section without an overview, while connected.
pub const NOT_SAID_YET_TEXT: &str = "The daemon has not said where its secrets point yet.";
/// The caption of the agent's environment.
pub const AGENT_ENV_CAPTION: &str = "Agent environment";
/// The agent environment's help line.
pub const AGENT_ENV_HELP: &str =
    "Variables every agent's process is given, on top of the daemon's own environment.";
/// Under the help line, always (`docs/plugins.md`, the agent's environment).
pub const INHERITED_NOT_MASKED: &str = "A value an agent only inherited is not masked.";
/// Under [`INHERITED_NOT_MASKED`], always (`docs/plugins.md`, the agent's
/// environment).
pub const NO_WALL: &str = "Workspaces on one computer are no wall between their agents.";
/// The agent's environment without a variable.
pub const NO_VARIABLES_TEXT: &str = "No variables.";
/// The agent's environment while the file cannot be used: the daemon then
/// lists no variable, and none is claimed.
pub const VARIABLES_UNREADABLE_TEXT: &str =
    "The variables cannot be listed while secrets.toml cannot be used.";
/// The button that opens the form for a new variable.
pub const ADD_VARIABLE_LABEL: &str = "Add variable";
/// In place of the plugins' groups when no plugin declares a secret.
pub const NO_PLUGIN_SECRETS_TEXT: &str = "No plugin declares a secret.";
/// The caption of the providers' lines.
pub const PROVIDERS_CAPTION: &str = "Providers";
/// A row's button that opens the form on it.
pub const CHANGE_LABEL: &str = "Change";
/// A row's button that removes its entry ([`SecretRowVm::removable`]).
pub const REMOVE_LABEL: &str = "Remove";
/// The form's field for a new variable's name.
pub const NAME_LABEL: &str = "Name";
/// [`NAME_LABEL`]'s placeholder.
pub const NAME_PLACEHOLDER: &str = "GH_TOKEN";
/// The label of the form's choices ([`points_to_choices`]).
pub const POINTS_TO_LABEL: &str = "Points to";
/// The choice of a variable of the daemon ([`PointsTo::Variable`]).
pub const VARIABLE_CHOICE_LABEL: &str = "A variable of the daemon";
/// The field's label while the variable is chosen.
pub const VARIABLE_NAME_LABEL: &str = "Variable name";
/// [`VARIABLE_NAME_LABEL`]'s placeholder: a variable no agent inherits, so a
/// pointer the daemon does not warn about.
pub const VARIABLE_NAME_PLACEHOLDER: &str = "SMITHAGENTS_SECRET_WORK_NPM";
/// Under the choices: the app never sets a command.
pub const COMMAND_BY_HAND_NOTE: &str =
    "A command is written in secrets.toml on the daemon's machine.";
/// Under [`COMMAND_BY_HAND_NOTE`] for a Workspace on another machine while
/// the variable is chosen (`docs/workspaces.md`).
pub const REMOTE_VARIABLE_NOTE: &str = "This daemon runs on another machine: the variables you \
     set for the app on this computer do not reach it.";
/// The form's button that sends the pointer.
pub const SAVE_LABEL: &str = "Save";
/// The form's button that closes it.
pub const CANCEL_LABEL: &str = "Cancel";
/// Shown under the field while its text could not be shown as typed.
pub const POINTER_NOT_AS_TYPED: &str =
    "That text cannot be shown as typed: it holds a line break, \
    a hidden character or repeated spaces, or it is too long. Type it again.";
/// How the daemon's sentence for the agent's environment ends
/// (`docs/plugins.md`, the agent's environment).
pub const SEE_SECRETS: &str = "See Settings, Secrets.";
/// The button beside a refusal for the agent's environment, and under a
/// tool whose plugin waits for a secret, that opens this section.
pub const OPEN_SECRETS_LABEL: &str = "Open Settings, Secrets";

/// The file's sentence when the daemon gives none to show.
const FILE_UNUSABLE_TEXT: &str = "secrets.toml cannot be used";
/// How many characters of a refusal show: 300, then `…` when it is cut, as
/// a start error's.
const REFUSAL_CHARS: usize = 301;
/// A refusal with no sentence to show: the daemon's answer was not its JSON
/// (`http_<status>`: a proxy's page, a plain-text rejection), or its
/// sentence is blank once cleaned.
const COULD_NOT_TEXT: &str = "The daemon could not do that.";

// ---- Sign-in ----------------------------------------------------------------

/// Each agent program's name and sign-in rule. Today Claude Code's alone; each agent
/// program adds its own here.
pub const SIGN_IN_RULES: [(&str, SignInRule); 1] = [("Claude Code", CLAUDE_CODE_SIGN_IN)];

/// What the agent's environment says of `program` when a variable assigns
/// its sign-in: the daemon then gives its agents none of its own.
pub fn sign_in_line(program: &str) -> String {
    format!(
        "{program} signs in with the variables above: none of the daemon's own {program} \
         sign-in variables reaches its agents."
    )
}

/// One [`sign_in_line`] per program of [`SIGN_IN_RULES`] whose rule one of
/// `variables` assigns, by the daemon's own test ([`assigns_sign_in`]) on
/// each name as it came.
fn sign_in_lines(variables: &[AgentVariable]) -> Vec<String> {
    SIGN_IN_RULES
        .iter()
        .filter(|(_, rule)| {
            variables
                .iter()
                .any(|variable| assigns_sign_in(rule, &variable.name))
        })
        .map(|(program, _)| sign_in_line(program))
        .collect()
}

// ---- States and origins -----------------------------------------------------

/// The tone of a state's mark; the state's word always shows beside it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StateTone {
    Neutral,
    Ok,
    Warn,
    Error,
}

impl StateTone {
    /// The theme token the mark is painted with.
    pub fn token(self) -> &'static str {
        match self {
            StateTone::Neutral => "muted-foreground",
            StateTone::Ok => "status-ok",
            StateTone::Warn => "status-warn",
            StateTone::Error => "status-error",
        }
    }
}

/// The state as a row says it.
pub fn state_label(state: SecretState) -> &'static str {
    match state {
        SecretState::Unchecked => "Not checked",
        SecretState::Ok => "Resolves",
        SecretState::NotSet => "Not set",
        SecretState::Empty => "Empty",
        SecretState::SignedOut => "Not signed in",
        SecretState::Unavailable => "Unavailable",
        SecretState::Failed => "Failed",
    }
}

/// The tone of the state's mark.
pub fn state_tone(state: SecretState) -> StateTone {
    match state {
        SecretState::Unchecked => StateTone::Neutral,
        SecretState::Ok => StateTone::Ok,
        SecretState::NotSet | SecretState::Empty | SecretState::SignedOut => StateTone::Warn,
        SecretState::Unavailable | SecretState::Failed => StateTone::Error,
    }
}

/// The origin as a row shows it, each part cleaned; a provider by its name
/// in `providers`, else its id.
///
/// `Nothing`; `Variable NAME` (an entry's variable, or the daemon's own
/// `SMITHAGENTS_SECRET_…`); `Command PROGRAM (2 arguments)`, the arguments
/// only counted; `PROVIDER: REFERENCE`; `LABEL (COMMAND)` for a plugin's
/// declared command.
pub fn origin_text(origin: &SecretOrigin, providers: &[ProviderInfo]) -> String {
    match origin {
        SecretOrigin::None => "Nothing".to_owned(),
        SecretOrigin::Env { name } | SecretOrigin::DaemonVariable { name } => {
            format!("Variable {}", label(name))
        }
        SecretOrigin::Command { program, args } => {
            format!("Command {} ({})", sentence(program), arguments(*args))
        }
        SecretOrigin::Provider {
            provider,
            reference,
        } => {
            let name = find_provider(providers, provider).map_or(provider, |info| &info.name);
            format!("{}: {}", label(name), sentence(reference))
        }
        SecretOrigin::PluginCommand { command, label: by } => {
            format!("{} ({})", label(by), sentence(command))
        }
    }
}

/// `1 argument`, `no arguments`, else `N arguments`.
fn arguments(count: usize) -> String {
    match count {
        0 => "no arguments".to_owned(),
        1 => "1 argument".to_owned(),
        n => format!("{n} arguments"),
    }
}

// ---- Rows -------------------------------------------------------------------

/// What a row is about, in the daemon's text as it came (it is sent back).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RowTarget {
    Plugin { plugin_id: String, key: String },
    Variable { name: String },
}

/// One row: a variable of the agent's environment, or a plugin's secret.
#[derive(Debug, Clone, PartialEq)]
pub struct SecretRowVm {
    pub target: RowTarget,
    /// A plugin secret's label, or a variable's name (cleaned).
    pub title: String,
    /// A plugin secret's key, shown muted; `None` for a variable.
    pub key: Option<String>,
    pub origin: String,
    pub state: &'static str,
    pub tone: StateTone,
    /// The state's sentence, under the row (cleaned).
    pub message: Option<String>,
    /// The daemon's warning, under the sentence (cleaned); `None` for a
    /// plugin's secret.
    pub warning: Option<String>,
    /// The origin is an entry of the file: `env`, `command` or `provider`.
    pub removable: bool,
    /// The pointer the form starts from (decision 6): `env` and `provider`
    /// origins whose texts the cleaner leaves unchanged; else `None`.
    pub prefill: Option<PointerInput>,
    /// The form may offer providers: false for a provider plugin's own secret.
    pub providers_allowed: bool,
}

/// A plugin's secrets, under its name.
#[derive(Debug, Clone, PartialEq)]
pub struct PluginGroupVm {
    pub plugin_id: String,
    pub name: String,
    pub rows: Vec<SecretRowVm>,
}

/// Everything the section shows of an overview.
#[derive(Debug, Clone, PartialEq)]
pub struct SecretsVm {
    /// The file's line, with [`FILE_UNUSABLE_TAIL`], while it cannot be used.
    pub file_line: Option<String>,
    /// The file cannot be used: [`FILE_STOPS_AGENTS`] shows, the edits are
    /// disabled.
    pub file_unusable: bool,
    pub variables: Vec<SecretRowVm>,
    /// [`NO_VARIABLES_TEXT`], or [`VARIABLES_UNREADABLE_TEXT`] while the file
    /// cannot be used; `None` with rows.
    pub variables_empty_text: Option<&'static str>,
    /// One [`sign_in_line`] per program of [`SIGN_IN_RULES`] whose rule a
    /// variable assigns.
    pub sign_in_lines: Vec<String>,
    /// One line per provider.
    pub providers: Vec<String>,
    pub plugins: Vec<PluginGroupVm>,
    pub unused_line: Option<String>,
}

/// The section's rows and lines, in the overview's order.
pub fn secrets_vm(overview: &SecretsOverview) -> SecretsVm {
    let providers = &overview.providers;
    let file_unusable = overview.file.state == FileState::Unusable;
    let variables: Vec<SecretRowVm> = overview
        .agent_env
        .iter()
        .map(|variable| variable_row(variable, providers))
        .collect();
    let variables_empty_text = match (variables.is_empty(), file_unusable) {
        (false, _) => None,
        (true, true) => Some(VARIABLES_UNREADABLE_TEXT),
        (true, false) => Some(NO_VARIABLES_TEXT),
    };
    SecretsVm {
        file_line: file_unusable.then(|| file_line(overview.file.message.as_deref())),
        file_unusable,
        variables,
        variables_empty_text,
        sign_in_lines: sign_in_lines(&overview.agent_env),
        providers: providers.iter().map(provider_line).collect(),
        plugins: overview
            .plugins
            .iter()
            .map(|plugin| PluginGroupVm {
                plugin_id: plugin.plugin_id.clone(),
                name: label(&plugin.name),
                rows: plugin
                    .secrets
                    .iter()
                    .map(|secret| plugin_row(plugin, secret, providers))
                    .collect(),
            })
            .collect(),
        unused_line: unused_line(&overview.unused),
    }
}

fn variable_row(variable: &AgentVariable, providers: &[ProviderInfo]) -> SecretRowVm {
    SecretRowVm {
        target: RowTarget::Variable {
            name: variable.name.clone(),
        },
        title: label(&variable.name),
        key: None,
        origin: origin_text(&variable.origin, providers),
        state: state_label(variable.state),
        tone: state_tone(variable.state),
        message: shown_sentence(variable.message.as_deref()),
        warning: shown_sentence(variable.warning.as_deref()),
        removable: removable(&variable.origin),
        prefill: prefill(&variable.origin),
        providers_allowed: true,
    }
}

fn plugin_row(
    plugin: &PluginSecrets,
    secret: &SecretStatus,
    providers: &[ProviderInfo],
) -> SecretRowVm {
    SecretRowVm {
        target: RowTarget::Plugin {
            plugin_id: plugin.plugin_id.clone(),
            key: secret.key.clone(),
        },
        title: label(&secret.label),
        key: Some(label(&secret.key)),
        origin: origin_text(&secret.origin, providers),
        state: state_label(secret.state),
        tone: state_tone(secret.state),
        message: shown_sentence(secret.message.as_deref()),
        warning: None,
        removable: removable(&secret.origin),
        prefill: prefill(&secret.origin),
        // The daemon refuses a provider for a provider's own secret: its
        // first credential comes from the machine.
        providers_allowed: find_provider(providers, &plugin.plugin_id).is_none(),
    }
}

/// The origin is an entry of `secrets.toml`, which Remove takes out.
fn removable(origin: &SecretOrigin) -> bool {
    match origin {
        SecretOrigin::Env { .. } | SecretOrigin::Command { .. } | SecretOrigin::Provider { .. } => {
            true
        }
        SecretOrigin::None
        | SecretOrigin::DaemonVariable { .. }
        | SecretOrigin::PluginCommand { .. } => false,
    }
}

/// The pointer of an `env` or `provider` origin, exactly as the daemon gave
/// it, when the cleaner leaves each of its texts as it is (shown, it would
/// read otherwise); else none.
fn prefill(origin: &SecretOrigin) -> Option<PointerInput> {
    match origin {
        SecretOrigin::Env { name } if unchanged(name, MAX_SHOWN_LABEL_CHARS) => {
            Some(PointerInput::Env { name: name.clone() })
        }
        SecretOrigin::Provider {
            provider,
            reference,
        } if unchanged(provider, MAX_SHOWN_LABEL_CHARS)
            && unchanged(reference, MAX_SHOWN_MESSAGE_CHARS) =>
        {
            Some(PointerInput::Provider {
                provider: provider.clone(),
                reference: reference.clone(),
            })
        }
        SecretOrigin::Env { .. }
        | SecretOrigin::Provider { .. }
        | SecretOrigin::None
        | SecretOrigin::Command { .. }
        | SecretOrigin::DaemonVariable { .. }
        | SecretOrigin::PluginCommand { .. } => None,
    }
}

/// The file's line: the daemon's sentence, then [`FILE_UNUSABLE_TAIL`].
fn file_line(message: Option<&str>) -> String {
    let said = shown_sentence(message).unwrap_or_else(|| FILE_UNUSABLE_TEXT.to_owned());
    format!("{said}{FILE_UNUSABLE_TAIL}")
}

/// `NAME: ready` when the provider is usable, else its own sentence, which
/// names it (`Fake Vault is turned off`).
fn provider_line(provider: &ProviderInfo) -> String {
    let name = label(&provider.name);
    if provider.usable {
        return format!("{name}: ready");
    }
    shown_sentence(provider.message.as_deref()).unwrap_or_else(|| format!("{name}: not ready"))
}

/// `secrets.toml has entries nothing uses: TABLE.KEY, TABLE.KEY.`, each
/// part cleaned and the list cut at [`MAX_SHOWN_MESSAGE_CHARS`]; none
/// without an entry. A cut list ends with `…` and the line still ends with
/// its period, `….`, so it reads as a sentence.
fn unused_line(unused: &[UnusedEntry]) -> Option<String> {
    if unused.is_empty() {
        return None;
    }
    let entries = unused
        .iter()
        .map(|entry| format!("{}.{}", label(&entry.table), label(&entry.key)))
        .collect::<Vec<_>>()
        .join(", ");
    Some(format!(
        "secrets.toml has entries nothing uses: {}.",
        sentence(&entries)
    ))
}

// ---- The form ---------------------------------------------------------------

/// A choice of the form's "Points to": the daemon's variable, or a provider.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PointsTo {
    Variable,
    Provider { plugin_id: String },
}

/// The choices, in order: the variable, then each provider by its name (cleaned).
///
/// `providers_allowed` is the row's ([`SecretRowVm::providers_allowed`]);
/// a new variable allows them.
pub fn points_to_choices(
    overview: &SecretsOverview,
    providers_allowed: bool,
) -> Vec<(PointsTo, String)> {
    let mut choices = vec![(PointsTo::Variable, VARIABLE_CHOICE_LABEL.to_owned())];
    if providers_allowed {
        choices.extend(overview.providers.iter().map(|provider| {
            (
                PointsTo::Provider {
                    plugin_id: provider.plugin_id.clone(),
                },
                label(&provider.name),
            )
        }));
    }
    choices
}

/// The choice in effect: `choice`, or the variable when its provider is no longer listed
/// or providers are not allowed for this row.
///
/// The one rule for what the field asks for and what Save sends (decision 6:
/// a chosen provider no longer listed falls back to the variable, keeping the
/// field's text). [`field_label`] reads its choice through it; the form calls
/// it before [`pointer_of`], and to mark the selected choice among
/// [`points_to_choices`]. `providers_allowed` is the row's
/// ([`SecretRowVm::providers_allowed`]), and true for a new variable.
pub fn chosen(choice: &PointsTo, overview: &SecretsOverview, providers_allowed: bool) -> PointsTo {
    match choice {
        PointsTo::Provider { plugin_id }
            if providers_allowed && find_provider(&overview.providers, plugin_id).is_some() =>
        {
            choice.clone()
        }
        PointsTo::Provider { .. } | PointsTo::Variable => PointsTo::Variable,
    }
}

/// The field's label and placeholder for `choice` (cleaned), read through
/// [`chosen`]: a provider no longer listed, or not allowed for the row, reads
/// as the variable, as [`pointer_of`] then sends it.
pub fn field_label(
    choice: &PointsTo,
    overview: &SecretsOverview,
    providers_allowed: bool,
) -> (String, Option<String>) {
    let listed = match chosen(choice, overview, providers_allowed) {
        PointsTo::Provider { plugin_id } => find_provider(&overview.providers, &plugin_id),
        PointsTo::Variable => None,
    };
    match listed {
        Some(provider) => (
            label(&provider.reference_label),
            shown_sentence(provider.reference_example.as_deref()),
        ),
        None => (
            VARIABLE_NAME_LABEL.to_owned(),
            Some(VARIABLE_NAME_PLACEHOLDER.to_owned()),
        ),
    }
}

/// Where the form starts: the choice and the field's text, from a row's `prefill`.
///
/// An `env` pointer chooses the variable and fills its name; a `provider`
/// pointer chooses that provider when it is listed and `providers_allowed`,
/// and fills the reference; anything else starts on the variable, empty.
pub fn form_start(
    prefill: Option<&PointerInput>,
    overview: &SecretsOverview,
    providers_allowed: bool,
) -> (PointsTo, String) {
    match prefill {
        Some(PointerInput::Env { name }) => (PointsTo::Variable, name.clone()),
        Some(PointerInput::Provider {
            provider,
            reference,
        }) if providers_allowed && find_provider(&overview.providers, provider).is_some() => (
            PointsTo::Provider {
                plugin_id: provider.clone(),
            },
            reference.clone(),
        ),
        Some(PointerInput::Provider { .. }) | None => (PointsTo::Variable, String::new()),
    }
}

/// `Some(POINTER_NOT_AS_TYPED)` while the trimmed field is not what the cleaner would show
/// (the bound a reference is shown at); `None` for an empty field and for a text shown as typed.
///
/// The rule [`SecretRowVm::prefill`] uses, for what is typed: a row shows a
/// pointer cleaned, so a pointer the cleaner would change (a line break, a
/// hidden character such as a zero-width space pasted with it, two spaces in
/// a row, more than [`MAX_SHOWN_MESSAGE_CHARS`] characters) would be saved
/// and then never shown as it was typed. It is not sent; the form shows this
/// sentence under its field. Cost: a reference that really holds two spaces
/// in a row cannot be saved from the app; it can still be written in
/// `secrets.toml` by hand.
pub fn pointer_problem(field: &str) -> Option<&'static str> {
    (!unchanged(field.trim(), MAX_SHOWN_MESSAGE_CHARS)).then_some(POINTER_NOT_AS_TYPED)
}

/// The pointer the form sends: the field trimmed; `None` while it is empty.
///
/// Also `None` while [`pointer_problem`] finds one (Save stays off). `choice`
/// is the choice in effect: the form passes its choice through [`chosen`]
/// first, so what is sent is what the field's label asked for.
pub fn pointer_of(choice: &PointsTo, field: &str) -> Option<PointerInput> {
    let text = field.trim();
    if text.is_empty() || pointer_problem(text).is_some() {
        return None;
    }
    Some(match choice {
        PointsTo::Variable => PointerInput::Env {
            name: text.to_owned(),
        },
        PointsTo::Provider { plugin_id } => PointerInput::Provider {
            provider: plugin_id.clone(),
            reference: text.to_owned(),
        },
    })
}

/// A new variable's name: trimmed; `None` while it is empty.
pub fn new_variable_name(text: &str) -> Option<String> {
    let name = text.trim();
    (!name.is_empty()).then(|| name.to_owned())
}

// ---- Failures ---------------------------------------------------------------

/// A secrets command's failure (decision 9).
///
/// A refusal is the daemon's own sentence (the secrets routes write theirs
/// to be shown, and the file's begins with the file's name, which keeps its
/// case), cleaned and cut at 300 characters, then `…`; an answer that was
/// not the daemon's JSON, or a sentence blank once cleaned, is
/// `The daemon could not do that.`. A failure without an answer is the
/// shell's sentence for it, with none of its detail. This is for the
/// section to show; a log gives [`LinkError::logged`].
pub fn secret_error_text(error: &LinkError) -> String {
    match error {
        LinkError::NotConnected => NOT_CONNECTED_TEXT.to_owned(),
        LinkError::Stopped => LINK_STOPPED_TEXT.to_owned(),
        LinkError::Client(ClientError::Http(_) | ClientError::Ws(_)) => {
            DAEMON_UNREACHABLE_TEXT.to_owned()
        }
        // A secrets command never uploads a file, so this cannot occur.
        LinkError::Client(ClientError::File { .. }) => FILE_UNREADABLE_TEXT.to_owned(),
        LinkError::Client(ClientError::Api { code, message, .. }) => {
            if code.starts_with("http_") {
                return COULD_NOT_TEXT.to_owned();
            }
            let said = shown_text(message, REFUSAL_CHARS);
            if said.is_empty() {
                COULD_NOT_TEXT.to_owned()
            } else {
                said
            }
        }
    }
}

/// Whether the daemon's raw `message` ends with [`SEE_SECRETS`] (white
/// space at its end aside): the daemon's refusal of a start, a message or a
/// polish pass because the agent's environment does not resolve. The wire
/// has no code for a start error or a pass, so its fixed last words tell.
/// Read as the daemon wrote it, not as shown: a text that only looks like
/// it once cleaned (another case, a hidden character before the full stop,
/// the words in the middle) is no such refusal.
pub fn sends_to_secrets(message: &str) -> bool {
    message.trim_end().ends_with(SEE_SECRETS)
}

// ---- Helpers ----------------------------------------------------------------

/// A name, a label or a key of the daemon, as shown.
fn label(text: &str) -> String {
    shown_text(text, MAX_SHOWN_LABEL_CHARS)
}

/// A program, a reference or a sentence of the daemon, as shown.
fn sentence(text: &str) -> String {
    shown_text(text, MAX_SHOWN_MESSAGE_CHARS)
}

/// A sentence of the daemon as shown, none when there is none or nothing is
/// left of it.
fn shown_sentence(text: Option<&str>) -> Option<String> {
    text.map(sentence).filter(|shown| !shown.is_empty())
}

/// The cleaner leaves `text` as it is at `max`.
fn unchanged(text: &str, max: usize) -> bool {
    shown_text(text, max) == text
}

/// The provider of plugin id `id` among `providers`.
fn find_provider<'a>(providers: &'a [ProviderInfo], id: &str) -> Option<&'a ProviderInfo> {
    providers.iter().find(|provider| provider.plugin_id == id)
}
