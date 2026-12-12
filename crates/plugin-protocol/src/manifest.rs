use std::collections::{BTreeMap, HashSet};
use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::actions::{self, ActionDecl, ACTIONS_CONTRACT, MAX_ACTIONS, MAX_ENUM_VALUES};
use crate::fields::{FieldDecl, FieldType, BUILT_IN_FIELDS};
use crate::filter::{FilterError, MAX_FILTER_BYTES};
use crate::hosts::HostRole;
use crate::monitors::{MonitorDecl, RuleError, MAX_MONITORS_PER_PLUGIN};
use crate::resource_command::{self, ResourceCommand};
use crate::tools::{self, IconDecl, ToolDecl, MAX_TOOLS};
use crate::views::{self, ViewDecl, MAX_COLUMNS, MAX_VIEWS};
use crate::vocabulary::{Category, Role, Shape};
use crate::{CONTRACT_VERSION, MIN_CONTRACT_VERSION};

/// A plugin's id: `^[a-z][a-z0-9-]{1,31}$` with no `--` and no trailing `-`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct PluginId(String);

#[derive(Debug, Clone, PartialEq, thiserror::Error)]
#[error("invalid plugin id {0:?}: use a lower-case letter, then 1 to 31 lower-case letters, digits or single '-', not ending in '-'")]
pub struct PluginIdError(String);

impl FromStr for PluginId {
    type Err = PluginIdError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        if (2..=32).contains(&s.len()) && is_dashed_name(s) {
            Ok(PluginId(s.to_string()))
        } else {
            Err(PluginIdError(s.to_string()))
        }
    }
}

impl TryFrom<String> for PluginId {
    type Error = PluginIdError;

    fn try_from(s: String) -> Result<Self, Self::Error> {
        s.parse()
    }
}

impl From<PluginId> for String {
    fn from(id: PluginId) -> String {
        id.0
    }
}

impl fmt::Display for PluginId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl AsRef<str> for PluginId {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub enum HostMode {
    #[serde(rename = "wasm")]
    Wasm,
    /// Manifest-only built-in plugin whose resources and actions execute declared commands.
    #[serde(rename = "command")]
    Command,
    /// Compiled-in plugin (embedded daemon manifests and in-process Rust test harness).
    #[serde(rename = "in-process")]
    InProcess,
}

impl fmt::Display for HostMode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            HostMode::Wasm => "wasm",
            HostMode::Command => "command",
            HostMode::InProcess => "in-process",
        })
    }
}

/// `^[a-z][a-z0-9-]*$` with no `--` and no trailing `-`. Upper-cased with `-`
/// as `_`, such names never contain `__` nor end in `_`, so
/// `SMITHAGENTS_SECRET_<PLUGIN>__<KEY>` names one plugin and key only.
pub(crate) fn is_dashed_name(s: &str) -> bool {
    let b = s.as_bytes();
    b.first().is_some_and(u8::is_ascii_lowercase)
        && b.iter()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'-')
        && !s.contains("--")
        && !s.ends_with('-')
}

/// `^[a-z][a-z0-9_-]{0,63}$`: setting keys and resource kinds, which later
/// appear in URLs and in the store.
fn is_plain_name(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() <= 64
        && b.first().is_some_and(u8::is_ascii_lowercase)
        && b.iter()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'-' || *c == b'_')
}

/// An installer's name in a command's `install` table, such as `mise` or
/// `brew`.
fn is_installer(s: &str) -> bool {
    s.len() <= 32 && is_plain_name(s)
}

/// The most characters of the plugin's `name` and of any `label`.
pub(crate) const MAX_LABEL_CHARS: usize = 128;
/// The most characters of a secret's `help`.
const MAX_HELP_CHARS: usize = 512;
/// The most fields a resource declares.
pub(crate) const MAX_FIELDS: usize = 64;
/// The most sortable fields of a resource, and the most filterable ones:
/// each costs storage and an index.
const MAX_SORTABLE: usize = 8;
pub(crate) const MAX_FILTERABLE: usize = 8;

/// Text the daemon shows as the manifest gives it: not blank, at most `max`
/// characters, and no [`hidden`](crate::text::hidden) character (which could
/// forge lines, reorder what a reader sees, or make a label read as blank or
/// as another).
pub(crate) fn is_shown_text(s: &str, max: usize) -> bool {
    !s.trim().is_empty()
        && s.chars().count() <= max
        && !s.chars().any(smithagents_plugin_sdk::text::hidden)
}

/// `Ok` if `text` may be shown; else the error naming `field`.
pub(crate) fn check_text(
    text: &str,
    max: usize,
    field: impl FnOnce() -> String,
) -> Result<(), ManifestError> {
    if is_shown_text(text, max) {
        Ok(())
    } else {
        Err(ManifestError::BadText {
            field: field(),
            max,
        })
    }
}

/// A secret the plugin names in its requests. Like every part of a
/// manifest, it can gain fields: outside this crate one is made by parsing,
/// not written out.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct SecretDecl {
    pub key: String,
    pub label: String,
    #[serde(default)]
    pub help: Option<String>,
    /// The hosts this secret may be sent to, each one of the manifest's
    /// `hosts`. May be left out when the manifest declares exactly one host,
    /// which it is then bound to, or when a command's
    /// [`env`](CommandDecl::env) names the secret: it then has none, whatever
    /// the manifest's hosts, and the host puts it in no request. After
    /// [`Manifest::parse`] it is empty only for such a secret.
    #[serde(default)]
    pub hosts: Vec<String>,
    /// A declared command that prints the value. It runs only when
    /// `secrets.toml` can be used and has no entry for the secret (an entry
    /// decides alone, also when it gives nothing) and the daemon's variable
    /// for the secret is not set or empty. Honoured only for built-in
    /// plugins; the daemon's secrets service runs the command, never the
    /// plugin. It may not name a command that has `env`: a command that
    /// prints a secret from its own store needs none from the daemon, and
    /// the two would wait on each other.
    #[serde(default)]
    pub from_command: Option<CommandSource>,
}

impl SecretDecl {
    /// `^[a-z][a-z0-9-]{0,63}$` with no `--` and no trailing `-`.
    pub fn is_valid_key(key: &str) -> bool {
        key.len() <= 64 && is_dashed_name(key)
    }
}

/// `<command> <args>`, run by the daemon without a shell; the first line it
/// prints is the secret.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct CommandSource {
    /// The `name` of one of the manifest's `[[commands]]`.
    pub command: String,
    #[serde(default)]
    pub args: Vec<String>,
}

/// A command-line program the plugin depends on. Honoured only for built-in
/// plugins; the daemon runs it, never the plugin.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct CommandDecl {
    /// The executable's name, never a path: `^[a-z][a-z0-9_-]{0,31}$`.
    pub name: String,
    pub label: String,
    /// Compared with the first version `<name> --version` prints.
    #[serde(default)]
    pub min_version: Option<semver::Version>,
    /// An `https` page that explains how to install the command; after
    /// [`Manifest::parse`], in its normal URL form.
    #[serde(default)]
    pub install_url: Option<String>,
    /// Installer name to package spec, such as `mise = "gh"`. The daemon runs
    /// only `mise`, and only when asked to; the rest are hints for the user.
    #[serde(default)]
    pub install: BTreeMap<String, String>,
    /// Variable name to one of the manifest's secret keys: set whenever the
    /// daemon runs this command for this plugin, except to read its version or
    /// to install it. A secret reaches a command this way only, never as an
    /// argument. After [`Manifest::parse`], at most [`MAX_COMMAND_ENV`]
    /// variables, each named as [`CommandDecl::is_valid_env_name`] says and
    /// not reserved ([`CommandDecl::is_reserved_env_name`]).
    #[serde(default)]
    pub env: BTreeMap<String, String>,
}

/// The most variables a command's `env` sets.
pub const MAX_COMMAND_ENV: usize = 16;

impl CommandDecl {
    /// `^[a-z][a-z0-9_-]{0,31}$`: a bare executable name, which can never
    /// name a path.
    pub fn is_valid_name(name: &str) -> bool {
        name.len() <= 32 && is_plain_name(name)
    }

    /// `^[A-Za-z_][A-Za-z0-9_]{0,127}$`.
    pub fn is_valid_env_name(name: &str) -> bool {
        let b = name.as_bytes();
        b.len() <= 128
            && b.first()
                .is_some_and(|c| c.is_ascii_alphabetic() || *c == b'_')
            && b.iter().all(|c| c.is_ascii_alphanumeric() || *c == b'_')
    }

    /// Starts with `SMITHAGENTS_`, `LD_` or `DYLD_`, or is `PATH` or `HOME`:
    /// the daemon's own variables, what the dynamic loaders read, and what
    /// decides which program runs and where it looks for its files. Compared
    /// byte for byte, as macOS and Linux compare variable names: `Path` and
    /// `ld_preload` are other variables, which no loader or lookup reads.
    pub fn is_reserved_env_name(name: &str) -> bool {
        ["SMITHAGENTS_", "LD_", "DYLD_"]
            .iter()
            .any(|prefix| name.starts_with(prefix))
            || name == "PATH"
            || name == "HOME"
    }

    /// `^[A-Za-z0-9][A-Za-z0-9_.:/@-]{0,127}$`: a package name, possibly with
    /// a backend prefix and a version, that becomes a process argument (so
    /// it never starts with `-`) and may be shown as a command to copy.
    pub fn is_valid_spec(spec: &str) -> bool {
        let b = spec.as_bytes();
        b.len() <= 128
            && b.first().is_some_and(u8::is_ascii_alphanumeric)
            && b.iter()
                .all(|c| c.is_ascii_alphanumeric() || b"_.:/@-".contains(c))
    }
}

/// The longest `install_url` a manifest may give.
const MAX_INSTALL_URL_BYTES: usize = 2048;

/// `raw` in its normal form (`Url::as_str`), if it is an `https` URL with a
/// host and no whitespace or control character anywhere (a URL parser would
/// quietly strip or encode them), at most 2048 bytes once normalised.
fn install_url(raw: &str) -> Option<String> {
    if raw
        .bytes()
        .any(|b| b.is_ascii_control() || b.is_ascii_whitespace())
    {
        return None;
    }
    let url = url::Url::parse(raw).ok()?;
    let usable = url.scheme() == "https"
        && url.host_str().is_some_and(|h| !h.is_empty())
        && url.as_str().len() <= MAX_INSTALL_URL_BYTES;
    usable.then(|| url.as_str().to_string())
}

/// `[sign_in]`: whether and how a person signs the plugin in. A
/// declaration the host reads; the contract version is not raised.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct SignInDecl {
    /// What the sign-in is called: 1 to 64 characters; the plugin's name when
    /// absent.
    #[serde(default)]
    pub label: Option<String>,
    /// The declared secret keys the sign-in is made of. Absent: every secret
    /// with hosts.
    #[serde(default)]
    pub secrets: Option<Vec<String>>,
    /// A sentence of help: at most 300 characters.
    #[serde(default)]
    pub help: Option<String>,
    /// The binding: how a person signs in and out, and how it is checked.
    #[serde(default)]
    pub command: Option<SignInCommand>,
}

/// `[sign_in.command]`: one of the manifest's `[[commands]]` and the
/// arguments of each thing done with it. Only `check` is run by the daemon.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct SignInCommand {
    /// The name of one of the manifest's commands.
    pub command: String,
    /// The arguments that sign in: shown, never run by the daemon.
    pub sign_in: Vec<String>,
    /// The arguments that sign out: shown, never run by the daemon.
    #[serde(default)]
    pub sign_out: Option<Vec<String>>,
    /// The arguments the daemon runs to check the sign-in.
    #[serde(default)]
    pub check: Option<Vec<String>>,
    /// The exit codes of `check` that mean signed out.
    #[serde(default)]
    pub signed_out_exit: Vec<i32>,
}

impl SignInDecl {
    /// The keys the sign-in is made of: `secrets`, or every secret of
    /// `declared` with hosts.
    pub fn secret_keys(&self, declared: &[SecretDecl]) -> Vec<String> {
        match &self.secrets {
            Some(keys) => keys.clone(),
            None => declared
                .iter()
                .filter(|s| !s.hosts.is_empty())
                .map(|s| s.key.clone())
                .collect(),
        }
    }
}

/// The most arguments of one sign-in command line, and the most characters
/// of each.
const MAX_SIGN_IN_ARGS: usize = 16;
const MAX_SIGN_IN_ARG_CHARS: usize = 128;

/// The checks of `[sign_in]`, in this order, stopping at the first.
fn check_sign_in(m: &Manifest) -> Result<(), ManifestError> {
    let Some(decl) = &m.sign_in else {
        return Ok(());
    };
    if let Some(label) = &decl.label {
        check_text(label, 64, || "sign_in label".into())?;
    }
    if let Some(help) = &decl.help {
        check_text(help, 300, || "sign_in help".into())?;
    }
    if let Some(keys) = &decl.secrets {
        let mut seen: Vec<&str> = Vec::new();
        for key in keys {
            if !m.secrets.iter().any(|s| s.key == *key) {
                return Err(ManifestError::SignInUnknownSecret);
            }
            if seen.contains(&key.as_str()) {
                return Err(ManifestError::SignInRepeatedSecret);
            }
            seen.push(key);
        }
    }
    let mut has_check = false;
    if let Some(c) = &decl.command {
        if !m.commands.iter().any(|d| d.name == c.command) {
            return Err(ManifestError::SignInUnknownCommand);
        }
        let lines = [Some(&c.sign_in), c.sign_out.as_ref(), c.check.as_ref()];
        if lines.iter().flatten().any(|args| !plain_args(args)) {
            return Err(ManifestError::SignInBadArgument);
        }
        has_check = c.check.is_some();
        if !c.signed_out_exit.is_empty() && !has_check {
            return Err(ManifestError::SignInExitWithoutCheck);
        }
        if c.signed_out_exit
            .iter()
            .any(|code| !(1..=255).contains(code))
        {
            return Err(ManifestError::SignInBadExit);
        }
    }
    if !has_check && decl.secret_keys(&m.secrets).is_empty() {
        return Err(ManifestError::SignInNothingToCheck);
    }
    Ok(())
}

/// A command line of at most 16 arguments of 1 to 128 characters, none with
/// a control character.
fn plain_args(args: &[String]) -> bool {
    args.len() <= MAX_SIGN_IN_ARGS
        && args.iter().all(|a| {
            (1..=MAX_SIGN_IN_ARG_CHARS).contains(&a.chars().count())
                && !a.chars().any(char::is_control)
        })
}

/// The roles a plugin fills, one table each under `[provides]`. A later
/// build may know more roles: this type can gain fields.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct Provides {
    /// `[provides.secrets]`: the plugin resolves a reference to a secret.
    #[serde(default)]
    pub secrets: Option<SecretsRole>,
    /// `[provides.agent]`: the plugin provides an agent program.
    #[serde(default)]
    pub agent: Option<AgentRole>,
    /// `[provides.isolation]`: the plugin provides a sandbox.
    #[serde(default)]
    pub isolation: Option<IsolationRole>,
    /// `[provides.host]`: the plugin serves git hosts.
    #[serde(default)]
    pub host: Option<HostRole>,
}

/// The secrets role: the plugin resolves a reference (a path, an item's
/// name) to a secret, for the secrets of other plugins. Only a built-in
/// plugin's commands run, so only a built-in plugin is a provider: an
/// installed plugin that declares the role is held, as any installed plugin
/// with commands is.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct SecretsRole {
    /// What the plugin calls a reference, such as `Path`: 1 to 64
    /// characters, `Reference` when left out.
    #[serde(default = "default_reference_label")]
    pub reference_label: String,
    /// A reference to show as an example, such as `team/github-token`: 1 to
    /// 128 characters.
    #[serde(default)]
    pub reference_example: Option<String>,
    /// The binding: how the role is fulfilled, by one of the plugin's
    /// commands. After [`Manifest::parse`] it is always `Some`: a provider
    /// fulfilled by the plugin's own code needs a newer contract.
    #[serde(default)]
    pub command: Option<SecretsCommand>,
}

fn default_reference_label() -> String {
    "Reference".to_owned()
}

/// The argument of a provider's command that the reference replaces.
pub const REFERENCE_PLACEHOLDER: &str = "{reference}";

/// The most characters of a provider's `reference_label`, and of its
/// `reference_example`.
const MAX_REFERENCE_LABEL_CHARS: usize = 64;
const MAX_REFERENCE_EXAMPLE_CHARS: usize = 128;
/// The most arguments a provider's command is given, and the most
/// characters of each, as for a label.
const MAX_PROVIDER_ARGS: usize = 16;
const MAX_PROVIDER_ARG_CHARS: usize = MAX_LABEL_CHARS;
/// The most characters of a reference a provider's command is given.
const MAX_REFERENCE_CHARS: usize = 1024;
/// The seconds one run of a provider's command may take.
const PROVIDER_TIMEOUT_SECS: std::ops::RangeInclusive<u32> = 1..=60;
/// The exit codes a provider's command may give a meaning to: any but 0,
/// which is success.
const PROVIDER_EXIT_CODES: std::ops::RangeInclusive<i32> = 1..=255;

/// `[provides.secrets.command]`: a provider's command and how to read its
/// answer. The daemon runs it without a shell, and the value is the one line
/// it prints.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct SecretsCommand {
    /// The `name` of one of the manifest's `[[commands]]`.
    pub name: String,
    /// Its arguments. After [`Manifest::parse`], exactly one of them is
    /// [`REFERENCE_PLACEHOLDER`], no other holds it, and there are at most 16,
    /// each 1 to 128 characters with no control character. Nothing is added
    /// to them: [`SecretsCommand::args_for`] refuses a reference that begins
    /// with `-`, and an author whose command reads options after its other
    /// arguments may write `--` before the placeholder. That is the only
    /// prefix refused: check the command for any other it reads (`@file`
    /// response files, `+opt`) before binding the role to it.
    #[serde(default)]
    pub args: Vec<String>,
    /// The longest one run may take: 1 to 60 seconds, 10 when left out.
    #[serde(default = "default_provider_timeout")]
    pub timeout_secs: u32,
    /// The exit codes that mean nothing is at the reference.
    /// After [`Manifest::parse`], every code of this list and of
    /// `signed_out_exit` is 1 to 255 and listed once, in one of the two.
    #[serde(default)]
    pub not_found_exit: Vec<i32>,
    /// The exit codes that mean the command's user is not signed in.
    #[serde(default)]
    pub signed_out_exit: Vec<i32>,
}

fn default_provider_timeout() -> u32 {
    10
}

impl SecretsCommand {
    /// Whether `text` may be a reference: 1 to 1024 characters, no control
    /// character, and not beginning with `-`, so a provider's command never
    /// reads it as an option. The one rule for a reference: the daemon
    /// checks it where a reference is read (`secrets.toml`, the `PUT`
    /// route), and [`SecretsCommand::args_for`] again before one is given
    /// to a command.
    pub fn is_reference(text: &str) -> bool {
        (1..=MAX_REFERENCE_CHARS).contains(&text.chars().count())
            && !text.starts_with('-')
            && !text.chars().any(char::is_control)
    }

    /// `args` with the whole argument `{reference}` replaced by `reference`,
    /// or `None` when [`SecretsCommand::is_reference`] refuses it: a
    /// reference that could be read as an option is never given. The
    /// reference is put in as it is, never split, joined or read again, so
    /// it reaches the command as one argument whatever else it holds. An
    /// argument that only contains the placeholder is kept as it is (which
    /// [`Manifest::parse`] refuses).
    pub fn args_for(&self, reference: &str) -> Option<Vec<String>> {
        if !SecretsCommand::is_reference(reference) {
            return None;
        }
        let args = self
            .args
            .iter()
            .map(|arg| {
                if arg == REFERENCE_PLACEHOLDER {
                    reference.to_owned()
                } else {
                    arg.clone()
                }
            })
            .collect();
        Some(args)
    }
}

/// The most sign-in variables an agent provider names.
const MAX_SIGN_IN_VARIABLES: usize = 32;
/// The most variables an agent provider's binding sets, and the most
/// characters of each value.
const MAX_FIXED_ENV: usize = 8;
const MAX_FIXED_ENV_VALUE_CHARS: usize = 256;
/// The most arguments of the run that reads the plan windows, and the most
/// characters of each.
const MAX_PLAN_WINDOWS_ARGS: usize = 16;
const MAX_PLAN_WINDOWS_ARG_CHARS: usize = 128;
/// The most characters of a model's name.
const MAX_MODEL_CHARS: usize = 100;
/// The most words of an agent provider's `modes`.
const MAX_AGENT_MODES: usize = 8;
/// The mode words this build knows, in the order a composer lists them.
/// They are the words of the daemon's `TurnMode::ALL` (`TurnMode::word`), and
/// the daemon's tests hold the two lists equal, each way.
pub const MODE_WORDS: [&str; 3] = ["ask", "plan", "agent"];
/// The mode every agent provider's turns can run in, and the only one when
/// `modes` is left out.
const AGENT_MODE: &str = "agent";
/// The most characters of a mode word a note keeps.
const MAX_MODE_NOTE_CHARS: usize = 32;

/// The agent role, the declaration: what is provided (an agent program, its
/// sign-in rule, its default model, the modes its turns can run in, how its
/// plan windows are read), never how. Only a built-in plugin may declare it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct AgentRole {
    /// The variables that pick the program's account or where its requests go.
    /// After [`Manifest::parse`], at most 32, each named as
    /// [`CommandDecl::is_valid_env_name`] says, not reserved
    /// ([`CommandDecl::is_reserved_env_name`]) and listed once.
    #[serde(default)]
    pub sign_in_variables: Vec<String>,
    /// The variable that names the program's own folder of sign-in and settings.
    /// After [`Manifest::parse`], named by the same rule and not one of
    /// `sign_in_variables`.
    #[serde(default)]
    pub sign_in_folder: Option<String>,
    /// The model given when the runtime names none. After
    /// [`Manifest::parse`], a name [`AgentRole::is_model_name`] accepts.
    #[serde(default)]
    pub default_model: Option<String>,
    /// The modes its turns can run in, as words (`ask`, `plan`, `agent`);
    /// see [`AgentRole::mode_words`]. After [`Manifest::parse`], 1 to 8
    /// words that name `agent` and name each of `ask`, `plan` and `agent` at
    /// most once.
    #[serde(default)]
    pub modes: Option<Vec<String>>,
    /// `in_turn`, `own_run` or `none` (the default); see [`AgentRole::windows`].
    #[serde(default)]
    pub plan_windows: Option<String>,
    /// The binding. After [`Manifest::parse`] it is always `Some`: an agent
    /// provider fulfilled by the plugin's own code needs a newer contract.
    #[serde(default)]
    pub command: Option<AgentCommand>,
}

impl AgentRole {
    /// How its plan windows are read: `NotRead` when `plan_windows` is left
    /// out or is a word this build does not know (which `Manifest::notes` names).
    pub fn windows(&self) -> PlanWindows {
        self.plan_windows
            .as_deref()
            .and_then(PlanWindows::parse)
            .unwrap_or(PlanWindows::NotRead)
    }

    /// The words this build knows, in the manifest's order; `["agent"]` when
    /// `modes` is left out. A word this build does not know is skipped
    /// (which `Manifest::notes` names).
    pub fn mode_words(&self) -> Vec<&str> {
        match &self.modes {
            None => vec![AGENT_MODE],
            Some(words) => words
                .iter()
                .map(String::as_str)
                .filter(|word| MODE_WORDS.contains(word))
                .collect(),
        }
    }

    /// Its sign-in variables in order, then its folder variable.
    pub fn sign_in_names(&self) -> impl Iterator<Item = &str> + '_ {
        self.sign_in_variables
            .iter()
            .map(String::as_str)
            .chain(self.sign_in_folder.as_deref())
    }

    /// 1 to 100 ASCII letters, digits and `. _ : / @ [ ] -`, not starting with `-`.
    pub fn is_model_name(text: &str) -> bool {
        let b = text.as_bytes();
        (1..=MAX_MODEL_CHARS).contains(&b.len())
            && b[0] != b'-'
            && b.iter()
                .all(|c| c.is_ascii_alphanumeric() || b"._:/@[]-".contains(c))
    }
}

/// `[provides.agent.command]`: the binding, by one of the manifest's
/// commands, run by the daemon's compiled-in adapter `adapter`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct AgentCommand {
    /// The adapter's name, such as `claude_code`. Any word loads: which
    /// adapters there are is the daemon's to say, not the file's.
    pub adapter: String,
    /// The `name` of one of the manifest's `[[commands]]`, one without `env`.
    pub command: String,
    /// The arguments of the run that reads the plan windows (`own_run` only).
    /// After [`Manifest::parse`], given exactly when the role's
    /// `plan_windows` is `own_run`, then 1 to 16 arguments, each 1 to 128
    /// characters with no control character.
    #[serde(default)]
    pub plan_windows_args: Option<Vec<String>>,
    /// Set on every process the daemon starts of this command, its version
    /// check included. After [`Manifest::parse`], at most 8 variables, each
    /// named as a command's `env` names one, not reserved and none of the
    /// role's [`sign_in_names`](AgentRole::sign_in_names), each value 1 to
    /// 256 characters with no control character.
    #[serde(default)]
    pub fixed_env: BTreeMap<String, String>,
}

/// The most words in each list of `[provides.isolation]`.
pub const MAX_ISOLATION_WORDS: usize = 8;
/// The most characters of a plain word.
const MAX_PLAIN_WORD_CHARS: usize = 32;

/// `[provides.isolation]`: what is provided, in words the daemon reads (each
/// word it does not know is dropped by the daemon, not here). Only a
/// built-in plugin may declare it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct IsolationRole {
    /// What the sandbox can guard. After [`Manifest::parse`], 1 to 8 plain
    /// words ([`is_plain_word`]), each once.
    pub guards: Vec<String>,
    /// Which agent programs it can wrap, by the same rule.
    pub wraps: Vec<String>,
    /// Where a guarded worktree's work happens. After [`Manifest::parse`], a
    /// plain word, given exactly when `guards` holds `worktree`.
    #[serde(default)]
    pub worktree_work: Option<String>,
    /// What it keeps a record of, by the same rule as `guards`.
    pub records: Vec<String>,
    /// How secrets reach it: a plain word.
    #[serde(default)]
    pub secrets: Option<String>,
    /// The binding. After [`Manifest::parse`] it is always `Some`: an
    /// isolation provider fulfilled by the plugin's own code needs a newer
    /// contract.
    #[serde(default)]
    pub command: Option<IsolationCommand>,
}

/// `[provides.isolation.command]`: the binding, by one of the manifest's
/// commands, run by the daemon's compiled-in adapter `adapter`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct IsolationCommand {
    /// The adapter's name, such as `strands_box`. Any word loads: which
    /// adapters there are is the daemon's to say, not the file's.
    pub adapter: String,
    /// The `name` of one of the manifest's `[[commands]]`, one without `env`.
    pub command: String,
    /// Set on every process the daemon starts of this command, its version
    /// check included. After [`Manifest::parse`], at most 8 variables, each
    /// named as a command's `env` names one and not reserved, each value 1 to
    /// 256 characters with no control character.
    #[serde(default)]
    pub fixed_env: BTreeMap<String, String>,
}

/// How an agent program's plan windows are read. A later build may know
/// more ways.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum PlanWindows {
    /// From what each turn gives back.
    InTurn,
    /// By a request of their own, which the binding says how to make.
    OwnRun,
    /// Not read: `none`, or a word this build does not know.
    NotRead,
}

impl PlanWindows {
    /// Every way, in the order a manifest's words are listed.
    pub const ALL: [PlanWindows; 3] = [
        PlanWindows::InTurn,
        PlanWindows::OwnRun,
        PlanWindows::NotRead,
    ];

    /// The word a manifest writes: `in_turn`, `own_run` or `none`.
    pub fn name(self) -> &'static str {
        match self {
            PlanWindows::InTurn => "in_turn",
            PlanWindows::OwnRun => "own_run",
            PlanWindows::NotRead => "none",
        }
    }

    /// The way `word` names, matched exactly; `None` for a word this build
    /// does not know.
    pub fn parse(word: &str) -> Option<PlanWindows> {
        PlanWindows::ALL.into_iter().find(|w| w.name() == word)
    }
}

/// What a setting's value is. A later build may know more kinds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum SettingKind {
    /// A string.
    Text,
    /// A list of strings.
    List,
    Bool,
}

impl SettingKind {
    /// The kind as a manifest writes it: `text`, `list` or `bool`.
    pub fn name(self) -> &'static str {
        match self {
            SettingKind::Text => "text",
            SettingKind::List => "list",
            SettingKind::Bool => "bool",
        }
    }

    fn accepts(self, v: &Value) -> bool {
        match self {
            SettingKind::Text => v.is_string(),
            SettingKind::List => v.as_array().is_some_and(|a| a.iter().all(Value::is_string)),
            SettingKind::Bool => v.is_boolean(),
        }
    }
}

/// A setting the user can give the plugin.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct SettingDecl {
    pub key: String,
    pub label: String,
    pub kind: SettingKind,
    #[serde(default)]
    pub required: bool,
    #[serde(default)]
    pub default: Option<Value>,
}

/// A kind of record the plugin lists, and how often.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct ResourceDecl {
    pub kind: String,
    pub label: String,
    /// 60 to 86 400.
    pub interval_secs: u32,
    /// What the resource is: a [`Shape`] by name. A known shape needs the
    /// roles [`Shape::needs`] names; one this build does not know loads and
    /// is noted.
    #[serde(default)]
    pub shape: Option<String>,
    /// The typed members of its items' `fields`, in the manifest's order.
    #[serde(default)]
    pub fields: Vec<FieldDecl>,
    /// `[resources.command]`: the command that lists the resource. After
    /// [`Manifest::parse`], present exactly when the plugin's host is
    /// `command`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<ResourceCommand>,
}

impl ResourceDecl {
    /// Whether `kind` is a resource kind a manifest may declare:
    /// `^[a-z][a-z0-9_-]{0,63}$`.
    pub fn is_valid_kind(kind: &str) -> bool {
        is_plain_name(kind)
    }

    /// The declared field `key`. The members every item has
    /// ([`BUILT_IN_FIELDS`]) are never declared.
    pub fn field(&self, key: &str) -> Option<&FieldDecl> {
        self.fields.iter().find(|f| f.key == key)
    }

    /// The `ref` whose `parent` is set: after [`Manifest::parse`], at most
    /// one, and following parents never leads back to this resource.
    pub fn parent_field(&self) -> Option<&FieldDecl> {
        self.fields.iter().find(|f| f.parent)
    }

    /// The field with `role`: after [`Manifest::parse`], at most one, of a
    /// type the role accepts.
    pub fn role_field(&self, role: Role) -> Option<&FieldDecl> {
        self.fields
            .iter()
            .find(|f| f.role.as_deref() == Some(role.name()))
    }
}

/// A plugin's `plugin.toml`. [`Manifest::parse`] builds a checked one, and
/// every rule in these docs that begins "after `parse`" holds for every
/// [`Manifest`] value because its fields are private behind read-only
/// accessors. A later build may read more from the file: this type and the
/// declarations in it can gain fields.
/// `[[sync_post]]`: permits `POST` during a `Sync` call to a declared host
/// pattern, normalized path prefix, and optional `X-Amz-Target` allow-list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct SyncPostDecl {
    pub host: String,
    pub path_prefix: String,
    #[serde(default)]
    pub allowed_targets: Vec<String>,
}

const MAX_SYNC_POST: usize = 16;

#[derive(Debug, Clone, PartialEq, Serialize)]
#[non_exhaustive]
pub struct Manifest {
    id: PluginId,
    name: String,
    version: semver::Version,
    contract: u32,
    host: HostMode,
    entry: Option<String>,
    icon: Option<IconDecl>,
    hosts: Vec<String>,
    hosts_from_settings: Vec<String>,
    allow_public_get: bool,
    sync_post: Vec<SyncPostDecl>,
    commands: Vec<CommandDecl>,
    secrets: Vec<SecretDecl>,
    settings: Vec<SettingDecl>,
    resources: Vec<ResourceDecl>,
    tools: Vec<ToolDecl>,
    views: Vec<ViewDecl>,
    provides: Provides,
    sign_in: Option<SignInDecl>,
    actions: Vec<ActionDecl>,
    monitors: Vec<MonitorDecl>,
    #[serde(skip)]
    notes: Vec<ManifestNote>,
}

#[derive(Deserialize)]
struct RawManifest {
    id: PluginId,
    name: String,
    version: semver::Version,
    contract: u32,
    host: String,
    #[serde(default)]
    entry: Option<String>,
    #[serde(default)]
    icon: Option<IconDecl>,
    #[serde(default)]
    hosts: Vec<String>,
    #[serde(default)]
    hosts_from_settings: Vec<String>,
    #[serde(default)]
    allow_public_get: bool,
    #[serde(default)]
    sync_post: Vec<SyncPostDecl>,
    #[serde(default)]
    commands: Vec<CommandDecl>,
    #[serde(default)]
    secrets: Vec<SecretDecl>,
    #[serde(default)]
    settings: Vec<SettingDecl>,
    #[serde(default)]
    resources: Vec<ResourceDecl>,
    #[serde(default)]
    tools: Vec<ToolDecl>,
    #[serde(default)]
    views: Vec<ViewDecl>,
    #[serde(default)]
    provides: Provides,
    #[serde(default)]
    sign_in: Option<SignInDecl>,
    #[serde(default)]
    actions: Vec<ActionDecl>,
    #[serde(default)]
    monitors: Vec<MonitorDecl>,
}

/// The most unknown-field notes retained on one [`Manifest`].
const MAX_UNKNOWN_FIELD_NOTES: usize = 64;
/// The most characters of a sanitized unknown-field path in [`ManifestNote::UnknownField`].
const MAX_UNKNOWN_FIELD_PATH_CHARS: usize = 128;

/// What a manifest names that this build loads but does not honour: a word
/// of the host's vocabulary or an optional manifest field it does not know,
/// which a newer build may. The set of variants can grow. `Display` is one
/// sentence, which names where the word is (the resource and the field, or
/// the table) and the word, as `{:?}` writes it.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum ManifestNote {
    UnknownRole {
        resource: String,
        field: String,
        role: String,
    },
    UnknownShape {
        resource: String,
        shape: String,
    },
    UnknownCategory {
        resource: String,
        field: String,
        category: String,
    },
    /// `[provides.agent]`'s `plan_windows` word, read as `none`.
    UnknownPlanWindows {
        word: String,
    },
    /// A word of `[provides.agent]`'s `modes` that this build does not know,
    /// skipped; at most 32 characters of it, as one line.
    UnknownAgentMode {
        word: String,
    },
    /// An optional TOML key that this build does not recognise, tolerated under
    /// [`Manifest::parse`] for forward compatibility.
    UnknownField {
        path: String,
    },
}

impl fmt::Display for ManifestNote {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ManifestNote::UnknownRole {
                resource,
                field,
                role,
            } => write!(
                f,
                "resource {resource:?}: field {field:?} has the role {role:?}, which this build does not know, so it is ignored"
            ),
            ManifestNote::UnknownShape { resource, shape } => write!(
                f,
                "resource {resource:?} has the shape {shape:?}, which this build does not know, so it is ignored"
            ),
            ManifestNote::UnknownCategory {
                resource,
                field,
                category,
            } => write!(
                f,
                "resource {resource:?}: field {field:?} has a value of the category {category:?}, which this build does not know, so it is ignored"
            ),
            ManifestNote::UnknownPlanWindows { word } => write!(
                f,
                "[provides.agent] plan_windows is {word:?}, which this build does not know, so no plan windows are read"
            ),
            ManifestNote::UnknownAgentMode { word } => write!(
                f,
                "[provides.agent] modes holds {word:?}, which this build does not know, so it is ignored"
            ),
            ManifestNote::UnknownField { path } => write!(
                f,
                "manifest field {path:?} is not known to this build, so it is ignored"
            ),
        }
    }
}

fn line_suffix(line: &Option<usize>) -> String {
    line.map(|n| format!(" (line {n})")).unwrap_or_default()
}

/// Whose icon a [`ManifestError::BadIcon`] is: a tool's, or the plugin's.
fn icon_owner(tool: &Option<String>) -> String {
    match tool {
        Some(id) => format!("tool {id:?}"),
        None => "the plugin".to_owned(),
    }
}

/// Why a `plugin.toml` was refused.
///
/// A later build may refuse a manifest for a reason this one does not have:
/// the set of variants can grow.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
#[non_exhaustive]
pub enum ManifestError {
    /// The text is not a manifest. Deliberately carries no message from the
    /// TOML parser: it quotes the offending source line, which may hold a
    /// secret, and this error reaches logs and API responses.
    #[error("plugin.toml is not valid TOML for a plugin manifest{}", line_suffix(.line))]
    Toml {
        /// 1-based line of the problem, when the parser reports one.
        line: Option<usize>,
    },
    #[error("unsupported contract {0} (supported: {min} to {max})", min = MIN_CONTRACT_VERSION, max = CONTRACT_VERSION)]
    UnsupportedContract(u32),
    #[error("unsupported host {host:?}: {hint}")]
    UnsupportedHost { host: String, hint: &'static str },
    #[error("unknown host {0:?}")]
    UnknownHost(String),
    #[error("host mode {0} needs an entry file")]
    EntryRequired(HostMode),
    #[error("entry {0:?} must be a plain file name")]
    BadEntry(String),
    #[error("host {0:?} is not a plain DNS host name")]
    BadHost(String),
    #[error("secret key {0:?}: use a lower-case letter, then up to 63 lower-case letters, digits or single '-', not ending in '-'")]
    BadSecretKey(String),
    #[error("secret {0:?} must list its hosts: the manifest does not declare exactly one host")]
    SecretHostsRequired(String),
    #[error("secret {key:?}: host {host:?} is not one of the manifest's hosts")]
    SecretHostNotDeclared { key: String, host: String },
    #[error("setting key {0:?}: use a lower-case letter, then up to 63 lower-case letters, digits, '-' or '_'")]
    BadSettingKey(String),
    #[error("resource kind {0:?}: use a lower-case letter, then up to 63 lower-case letters, digits, '-' or '_'")]
    BadResourceKind(String),
    #[error("duplicate secret key {0:?}")]
    DuplicateSecret(String),
    #[error("duplicate setting key {0:?}")]
    DuplicateSetting(String),
    #[error("duplicate resource kind {0:?}")]
    DuplicateResource(String),
    #[error("resource {kind:?}: interval_secs {secs} is outside 60 to 86400")]
    BadInterval { kind: String, secs: u32 },
    #[error("setting {0:?}: default does not match its kind")]
    BadDefault(String),
    #[error("command name {0:?}: use a lower-case letter, then up to 31 lower-case letters, digits, '-' or '_'")]
    BadCommandName(String),
    #[error("duplicate command name {0:?}")]
    DuplicateCommand(String),
    /// Names the command only: the refused entry is file text.
    #[error(
        "command {0:?}: an install entry is not a lower-case installer name with a plain package name"
    )]
    BadInstall(String),
    /// Names the command only: the refused address is file text.
    #[error("command {0:?}: install_url must be an https address of at most 2048 bytes")]
    BadInstallUrl(String),
    #[error("secret {key:?}: from_command names {command:?}, which is not one of the manifest's commands")]
    UnknownCommand { key: String, command: String },
    /// Names the field only (with keys already checked): the refused text is
    /// file text.
    #[error("{field} must be 1 to {max} characters with no hidden characters")]
    BadText { field: String, max: usize },
    #[error("resource {resource:?}: field key {field:?}: use a lower-case letter, then up to 63 lower-case letters, digits or '_'")]
    BadFieldKey { resource: String, field: String },
    #[error("resource {resource:?}: field key {field:?} is a member of every item, which is never declared")]
    ReservedFieldKey { resource: String, field: String },
    #[error("resource {resource:?}: duplicate field key {field:?}")]
    DuplicateField { resource: String, field: String },
    #[error("resource {resource:?} declares more than {max} fields", max = MAX_FIELDS)]
    TooManyFields { resource: String },
    #[error("resource {resource:?} has more than {max} sortable fields", max = MAX_SORTABLE)]
    TooManySortable { resource: String },
    #[error(
        "resource {resource:?} has more than {max} filterable fields, counting those with the status or health role and the parent",
        max = MAX_FILTERABLE
    )]
    TooManyFilterable { resource: String },
    #[error("resource {resource:?}: field {field:?} is tags, which cannot be sortable")]
    TagsNotSortable { resource: String, field: String },
    #[error("resource {resource:?}: field {field:?} lists values but is not an enum")]
    ValuesOnlyForEnum { resource: String, field: String },
    #[error("resource {resource:?}: field {field:?} lists more than {max} values", max = MAX_ENUM_VALUES)]
    TooManyEnumValues { resource: String, field: String },
    /// Names the field only: the repeated value is file text.
    #[error("resource {resource:?}: field {field:?} lists a value twice")]
    DuplicateEnumValue { resource: String, field: String },
    #[error("resource {resource:?}: field {field:?}: a ref needs `to`, and only a ref may have `to` or `parent`")]
    RefNeedsTo { resource: String, field: String },
    #[error(
        "resource {resource:?}: field {field:?} refers to a resource the manifest does not declare"
    )]
    UnknownRefResource { resource: String, field: String },
    #[error("resource {resource:?} has more than one parent field")]
    TwoParents { resource: String },
    #[error("resource {resource:?}: following its parent fields leads back to it")]
    ParentCycle { resource: String },
    #[error("resource {resource:?}: field {field:?} has a role its type cannot carry")]
    RoleWrongType { resource: String, field: String },
    #[error("resource {resource:?}: field {field:?} has a role an earlier field already has")]
    DuplicateRole { resource: String, field: String },
    #[error("resource {resource:?}: its shape needs a field with the {} role", .role.name())]
    ShapeNeedsRole { resource: String, role: Role },
    #[error("tool id {0:?}: use a lower-case letter, then up to 31 lower-case letters, digits or single '-', not ending in '-'")]
    BadToolId(String),
    #[error("duplicate tool id {0:?}")]
    DuplicateToolId(String),
    #[error("the manifest declares more than {max} tools", max = MAX_TOOLS)]
    TooManyTools,
    #[error("tool {0:?} must name exactly one of a view and a resource")]
    ToolNeedsOneTarget(String),
    #[error("tool {tool:?}: view {view:?} is not one of the manifest's views")]
    UnknownView { tool: String, view: String },
    /// `at` says what names the resource: `tool "<id>"`, `view "<id>"` or
    /// `view "<id>" children`, with the id already checked.
    #[error("{at}: resource {resource:?} is not one of the manifest's resources")]
    UnknownViewResource { at: String, resource: String },
    /// Names whose icon it is only (`None` for the plugin's own): the refused
    /// icon is file text.
    #[error(
        "the icon of {} is neither a catalog name (a lower-case letter, then up to 63 lower-case letters, digits or '-') nor a file (a relative path of 1 to 3 parts of letters, digits, '.', '_' or '-', none starting with '.', ending in .svg, at most 128 bytes)",
        icon_owner(.tool)
    )]
    BadIcon { tool: Option<String> },
    #[error("view id {0:?}: use a lower-case letter, then up to 31 lower-case letters, digits or single '-', not ending in '-'")]
    BadViewId(String),
    #[error("duplicate view id {0:?}")]
    DuplicateView(String),
    #[error("the manifest declares more than {max} views", max = MAX_VIEWS)]
    TooManyViews,
    /// `at` is `view "<id>"` or `view "<id>" children` here and in the
    /// variants below that have it.
    #[error("{at} has no columns")]
    NoColumns { at: String },
    #[error("{at} has more than {max} columns", max = MAX_COLUMNS)]
    TooManyColumns { at: String },
    #[error(
        "{at}: column {column:?} is neither a field of its resource nor title, url or updated_at"
    )]
    UnknownColumn { at: String, column: String },
    /// `list` is `columns` or `filters`; `key` is one the list may name,
    /// already checked.
    #[error("{at}: {key:?} appears twice in its {list}")]
    DuplicateViewEntry {
        at: String,
        list: &'static str,
        key: String,
    },
    #[error("{at}: sort by {field:?}: it is neither a sortable field of its resource nor title or updated_at")]
    NotSortable { at: String, field: String },
    #[error("view {view:?}: filters names {field:?}, which is neither a filterable field of its resource nor updated_at")]
    NotFilterable { view: String, field: String },
    /// The filter error names the field key, never a value.
    #[error("view {view:?}: where: {error}")]
    BadFilter { view: String, error: FilterError },
    /// Names the view only: the refused text is file text.
    #[error("view {view:?}: where holds a text that is blank or has a hidden character")]
    BadFilterText { view: String },
    #[error("view {view:?}: where is longer than {max} bytes as compact JSON", max = MAX_FILTER_BYTES)]
    FilterTooLong { view: String },
    #[error("view {view:?}: children: resource {resource:?} has no parent field that refers to the view's resource")]
    NotChildren { view: String, resource: String },
    #[error("command {command:?}: env name {name:?} is not a variable name (a letter or _, then up to 127 letters, digits or _)")]
    BadCommandEnvName { command: String, name: String },
    #[error("command {command:?}: env name {name:?} is reserved (SMITHAGENTS_*, LD_*, DYLD_*, PATH and HOME)")]
    ReservedCommandEnvName { command: String, name: String },
    #[error("command {0:?} sets more than {max} variables", max = MAX_COMMAND_ENV)]
    TooManyCommandEnv(String),
    #[error(
        "command {command:?}: env names the secret {key:?}, which the manifest does not declare"
    )]
    UnknownCommandEnvSecret { command: String, key: String },
    #[error("secret {key:?}: from_command names {command:?}, which needs secrets of its own")]
    CommandWithEnvAsSource { key: String, command: String },
    #[error("a secrets provider fulfilled by code needs a newer contract")]
    ProviderNeedsCommand,
    #[error("[provides.secrets.command] names {0:?}, which is not one of the manifest's commands")]
    ProviderUnknownCommand(String),
    #[error(
        "[provides.secrets.command] args must hold {{reference}} exactly once, as a whole argument"
    )]
    ProviderReferenceArg,
    #[error("[provides.secrets.command] timeout_secs {0} is outside 1 to 60")]
    ProviderTimeout(u32),
    #[error("[provides.secrets.command] an exit code must be 1 to 255 and listed once, in only one of not_found_exit and signed_out_exit")]
    ProviderExitCodes,
    #[error("[provides.secrets.command] args holds more than {max} arguments", max = MAX_PROVIDER_ARGS)]
    ProviderTooManyArgs,
    /// This variant and the six below quote nothing from the file: each
    /// `Display` is its [`rule`](ManifestError::rule).
    #[error("an agent provider fulfilled by code needs a newer contract")]
    AgentNeedsCommand,
    #[error(
        "an agent provider's sign-in variable is not a valid, unreserved name, or is named twice"
    )]
    AgentSignInVariable,
    #[error("an agent provider's default_model is not a model name")]
    AgentDefaultModel,
    #[error("an agent provider's modes must be 1 to 8 words, name agent, and name each of ask, plan and agent at most once")]
    AgentModes,
    #[error(
        "[provides.agent.command] names a command the manifest does not declare, or one with env"
    )]
    AgentUnknownCommand,
    #[error("[provides.agent.command] plan_windows_args must be given with plan_windows = \"own_run\" only, as 1 to 16 plain arguments")]
    AgentPlanWindowsArgs,
    #[error("[provides.agent.command] fixed_env holds a name or a value that is not allowed")]
    AgentFixedEnv,
    /// This variant and the four below quote nothing from the file: each
    /// `Display` is its [`rule`](ManifestError::rule).
    #[error("an isolation provider fulfilled by code needs a newer contract")]
    IsolationNeedsCommand,
    #[error("[provides.isolation] guards, wraps and records are each 1 to 8 words of lower-case letters, digits and underscores, each named once, and worktree_work and secrets are one such word")]
    IsolationWords,
    #[error("[provides.isolation] worktree_work must be given exactly when guards names worktree")]
    IsolationWorktreeWork,
    #[error("[provides.isolation.command] names a command the manifest does not declare, or one with env")]
    IsolationUnknownCommand,
    #[error("[provides.isolation.command] fixed_env holds a name or a value that is not allowed")]
    IsolationFixedEnv,
    /// This variant and the five below quote nothing from the file: each
    /// `Display` is its [`rule`](ManifestError::rule).
    #[error("[provides.host] hosts must hold 1 to 8 host names such as git.example.com, in lower case, each once")]
    HostBadHosts,
    #[error("[provides.host] git names a secret the plugin does not declare")]
    HostUnknownSecret,
    #[error("[provides.host] git user must be 1 to 128 characters with no control, hidden or white-space character and no colon")]
    HostBadGitUser,
    #[error("[provides.host] pull_request names an action the plugin does not declare")]
    HostUnknownAction,
    #[error("[provides.host] pull_request must name a remote action on one record of a resource of shape repository, with the inputs head, base and title (text, required), body (multiline text), and optionally draft (bool) and closes (text, options_from a resource of shape ticket), and no other required input")]
    HostBadPullRequestAction,
    #[error("[provides.host] compare must be an https address on one of its hosts, at most 512 characters, with no control, hidden or white-space character, with {{path}}, {{base}} and {{head}} each at most once and no other braces")]
    HostBadCompare,
    /// This variant and the six below quote nothing from the file: each
    /// `Display` is its [`rule`](ManifestError::rule).
    #[error("a sign-in names a secret the plugin does not declare")]
    SignInUnknownSecret,
    #[error("a sign-in names a secret twice")]
    SignInRepeatedSecret,
    #[error("a sign-in with no secrets needs a check command")]
    SignInNothingToCheck,
    #[error("a sign-in's command is not one the plugin declares")]
    SignInUnknownCommand,
    #[error("a sign-in's command has an argument that is empty, too long or holds a control character, or more than 16")]
    SignInBadArgument,
    #[error("a sign-in's signed_out_exit needs a check command")]
    SignInExitWithoutCheck,
    #[error("a sign-in's exit codes must be 1 to 255")]
    SignInBadExit,
    #[error("action id {0:?}: use a lower-case letter, then up to 31 lower-case letters, digits, '-' or '_'")]
    BadActionId(String),
    #[error("duplicate action id {0:?}")]
    DuplicateAction(String),
    #[error("the manifest declares more than {max} actions", max = MAX_ACTIONS)]
    TooManyActions,
    #[error(
        "action {action:?}: applies_to must name 1 to 16 of the manifest's resources, each once"
    )]
    ActionResources { action: String },
    #[error("action {action:?} takes more than {max} inputs", max = actions::MAX_INPUTS)]
    TooManyInputs { action: String },
    /// `why` is a fixed sentence that quotes nothing from the file.
    #[error("action {action:?}: input {input:?}: {why}")]
    BadInput {
        action: String,
        input: String,
        why: &'static str,
    },
    #[error("action {action:?} is local, so it must be fulfilled by a command")]
    LocalNeedsCommand { action: String },
    #[error("action {action:?} is fulfilled by the plugin's code, which needs contract {contract}", contract = ACTIONS_CONTRACT)]
    ActionNeedsContract { action: String },
    #[error("action {action:?}: [actions.command] names a command the manifest does not declare")]
    ActionUnknownCommand { action: String },
    /// `why` is a fixed sentence that quotes nothing from the file.
    #[error("action {action:?}: [actions.command] args: {why}")]
    BadActionArgs { action: String, why: &'static str },
    #[error("action {action:?}: [actions.command] cwd must be exactly one placeholder the action can fill, or a plain absolute path of at most {max} characters", max = actions::MAX_COMMAND_CWD_CHARS)]
    BadActionCwd { action: String },
    #[error("action {action:?}: [actions.command] timeout_secs {secs} is outside 1 to {max}", max = actions::ACTION_TIMEOUT_SECS.end())]
    ActionTimeout { action: String, secs: u32 },
    #[error("action {action:?}: [actions.command] refused_exit codes must be 1 to 255, each listed once")]
    ActionExitCodes { action: String },
    #[error("the manifest declares more than {max} monitors", max = MAX_MONITORS_PER_PLUGIN)]
    TooManyMonitors,
    #[error("monitor id {0:?}: use a lower-case letter, then up to 31 lower-case letters, digits or single '-', not ending in '-'")]
    BadMonitorId(String),
    #[error("duplicate monitor id {0:?}")]
    DuplicateMonitorId(String),
    /// `monitor` here and in the variants below is the monitor's id, already
    /// checked.
    #[error("monitor {monitor:?}: its resource is not one of the manifest's resources")]
    MonitorResource { monitor: String },
    /// The filter error names the field key, never a value.
    #[error("monitor {monitor:?}: where: {why}")]
    MonitorFilter { monitor: String, why: FilterError },
    /// Names the monitor only: the refused text is file text.
    #[error("monitor {monitor:?}: where holds a text that is blank or has a hidden character")]
    MonitorFilterText { monitor: String },
    #[error("monitor {monitor:?}: where is longer than {max} bytes as compact JSON", max = MAX_FILTER_BYTES)]
    MonitorFilterTooLong { monitor: String },
    /// `why` is a fixed sentence that quotes nothing from the file.
    #[error("monitor {monitor:?}: {why}")]
    BadMonitor { monitor: String, why: RuleError },
    #[error("a plugin whose host is command has no entry file")]
    CommandHostEntry,
    #[error("a plugin whose host is command makes no HTTP requests, so it declares no hosts")]
    CommandHostHosts,
    #[error("resource {resource:?}: a plugin whose host is command lists every resource through a command: a resource has no [resources.command]")]
    ResourceNeedsCommand { resource: String },
    #[error(
        "resource {resource:?}: a [resources.command] belongs to a plugin whose host is command"
    )]
    ResourceCommandHost { resource: String },
    #[error(
        "resource {resource:?}: [resources.command] names a command the plugin does not declare"
    )]
    ResourceUnknownCommand { resource: String },
    /// `why` is a fixed sentence that quotes nothing from the file.
    #[error("resource {resource:?}: [resources.command] args: {why}")]
    BadResourceArgs { resource: String, why: &'static str },
    #[error("resource {resource:?}: [resources.command] timeout_secs {secs} is outside 1 to {max} seconds", max = resource_command::PAGE_TIMEOUT_SECS.end())]
    ResourceTimeout { resource: String, secs: u32 },
    #[error("action {action:?}: an action of a plugin whose host is command must be fulfilled by a command")]
    CommandHostAction { action: String },
    #[error("hosts_from_settings names unknown or non-string setting {0:?}")]
    UnknownHostsSetting(String),
    #[error("[[sync_post]] rule is invalid: {reason}")]
    BadSyncPost { reason: String },
    #[error("unknown manifest field {path:?}")]
    UnknownField { path: String },
}

impl ManifestError {
    /// Which rule the manifest broke, in a sentence that quotes nothing from
    /// the file. The `Display` text names the offending key, host or entry,
    /// which is file text; this is for where that must not be shown.
    ///
    /// It lives here, beside the variants, so that a new variant cannot be
    /// added without its sentence: outside this crate the enum can only be
    /// matched with a wildcard.
    pub fn rule(&self) -> &'static str {
        match self {
            ManifestError::Toml { .. } => "the text is not a plugin manifest",
            ManifestError::UnsupportedContract(_) => {
                "the contract version is not one this build loads"
            }
            ManifestError::UnsupportedHost { host, .. } if host == "dylib" => {
                "native dylib plugins are not supported"
            }
            ManifestError::UnsupportedHost { .. } => "this host mode is not supported",
            ManifestError::UnknownHost(_) => "the host mode is not known",
            ManifestError::EntryRequired(_) => "the host mode needs an entry file",
            ManifestError::BadEntry(_) => "the entry must be a plain file name",
            ManifestError::BadHost(_) => "a host name is not valid",
            ManifestError::BadSecretKey(_) => "a secret key is not valid",
            ManifestError::SecretHostsRequired(_) => {
                "a secret must list its hosts when the plugin declares more than one"
            }
            ManifestError::SecretHostNotDeclared { .. } => {
                "a secret names a host the plugin does not declare"
            }
            ManifestError::BadSettingKey(_) => "a setting key is not valid",
            ManifestError::BadResourceKind(_) => "a resource kind is not valid",
            ManifestError::DuplicateSecret(_) => "a secret key is declared twice",
            ManifestError::DuplicateSetting(_) => "a setting key is declared twice",
            ManifestError::DuplicateResource(_) => "a resource kind is declared twice",
            ManifestError::BadInterval { .. } => {
                "a resource interval is outside 60 to 86400 seconds"
            }
            ManifestError::BadDefault(_) => "a setting default does not match its kind",
            ManifestError::BadCommandName(_) => "a command name is not a plain executable name",
            ManifestError::DuplicateCommand(_) => "a command is declared twice",
            ManifestError::BadInstall(_) => "a command's install entry is not valid",
            ManifestError::BadInstallUrl(_) => "a command's install_url is not an https address",
            ManifestError::UnknownCommand { .. } => {
                "a secret names a command the plugin does not declare"
            }
            ManifestError::BadText { .. } => {
                "a name, label, value or help text is empty, too long or holds hidden characters"
            }
            ManifestError::BadFieldKey { .. } => "a field key is not valid",
            ManifestError::ReservedFieldKey { .. } => {
                "a field key is one every item already has"
            }
            ManifestError::DuplicateField { .. } => "a field key is declared twice in a resource",
            ManifestError::TooManyFields { .. } => "a resource declares more than 64 fields",
            ManifestError::TooManySortable { .. } => {
                "a resource has more than 8 sortable fields"
            }
            ManifestError::TooManyFilterable { .. } => {
                "a resource has more than 8 filterable fields"
            }
            ManifestError::TagsNotSortable { .. } => "a tags field cannot be sortable",
            ManifestError::ValuesOnlyForEnum { .. } => "only an enum field may list values",
            ManifestError::TooManyEnumValues { .. } => "an enum field lists more than 64 values",
            ManifestError::DuplicateEnumValue { .. } => "an enum field lists a value twice",
            ManifestError::RefNeedsTo { .. } => {
                "a ref field must name the resource it points at, and only a ref field may name one or be a parent"
            }
            ManifestError::UnknownRefResource { .. } => {
                "a ref field points at a resource the plugin does not declare"
            }
            ManifestError::TwoParents { .. } => "a resource has more than one parent field",
            ManifestError::ParentCycle { .. } => "a resource's parent fields lead back to it",
            ManifestError::RoleWrongType { .. } => "a field has a role its type cannot carry",
            ManifestError::DuplicateRole { .. } => "two fields of a resource have the same role",
            ManifestError::ShapeNeedsRole { .. } => {
                "a resource's shape needs a role none of its fields has"
            }
            ManifestError::BadToolId(_) => "a tool id is not valid",
            ManifestError::DuplicateToolId(_) => "a tool id is declared twice",
            ManifestError::TooManyTools => "the plugin declares more than 16 tools",
            ManifestError::ToolNeedsOneTarget(_) => {
                "a tool must name exactly one of a view and a resource"
            }
            ManifestError::UnknownView { .. } => "a tool names a view the plugin does not declare",
            ManifestError::UnknownViewResource { .. } => {
                "a tool or view names a resource the plugin does not declare"
            }
            ManifestError::BadIcon { .. } => {
                "an icon is neither a valid catalog name nor a valid icon file path"
            }
            ManifestError::BadViewId(_) => "a view id is not valid",
            ManifestError::DuplicateView(_) => "a view id is declared twice",
            ManifestError::TooManyViews => "the plugin declares more than 32 views",
            ManifestError::NoColumns { .. } => "a view has no columns",
            ManifestError::TooManyColumns { .. } => "a view has more than 16 columns",
            ManifestError::UnknownColumn { .. } => {
                "a view's column is not a field of the resource it shows"
            }
            ManifestError::DuplicateViewEntry { .. } => {
                "a view lists the same column or filter twice"
            }
            ManifestError::NotSortable { .. } => "a view sorts by a field that is not sortable",
            ManifestError::NotFilterable { .. } => {
                "a view offers a filter on a field that is not filterable"
            }
            ManifestError::BadFilter { .. } => "a view's preset filter is not valid",
            ManifestError::BadFilterText { .. } => {
                "a view's preset filter holds blank text or hidden characters"
            }
            ManifestError::FilterTooLong { .. } => {
                "a view's preset filter is longer than 4096 bytes as compact JSON"
            }
            ManifestError::NotChildren { .. } => {
                "a view's children are not records whose parent is the view's resource"
            }
            ManifestError::BadCommandEnvName { .. } => {
                "a command's env names a variable that is not valid"
            }
            ManifestError::ReservedCommandEnvName { .. } => {
                "a command's env names a reserved variable"
            }
            ManifestError::TooManyCommandEnv(_) => "a command's env sets more than 16 variables",
            ManifestError::UnknownCommandEnvSecret { .. } => {
                "a command's env names a secret the plugin does not declare"
            }
            ManifestError::CommandWithEnvAsSource { .. } => {
                "a secret is printed by a command that needs secrets itself"
            }
            ManifestError::ProviderNeedsCommand => {
                "a secrets provider fulfilled by code needs a newer contract"
            }
            ManifestError::ProviderUnknownCommand(_) => {
                "a secrets provider's command is not one the plugin declares"
            }
            ManifestError::ProviderReferenceArg => {
                "a secrets provider's arguments must hold the reference once, as a whole argument"
            }
            ManifestError::ProviderTimeout(_) => {
                "a secrets provider's timeout is outside 1 to 60 seconds"
            }
            ManifestError::ProviderExitCodes => "a secrets provider's exit codes are not valid",
            ManifestError::ProviderTooManyArgs => {
                "a secrets provider's command has more than 16 arguments"
            }
            ManifestError::AgentNeedsCommand => {
                "an agent provider fulfilled by code needs a newer contract"
            }
            ManifestError::AgentSignInVariable => {
                "an agent provider's sign-in variable is not a valid, unreserved name, or is named twice"
            }
            ManifestError::AgentDefaultModel => {
                "an agent provider's default_model is not a model name"
            }
            ManifestError::AgentModes => {
                "an agent provider's modes must be 1 to 8 words, name agent, and name each of ask, plan and agent at most once"
            }
            ManifestError::AgentUnknownCommand => {
                "[provides.agent.command] names a command the manifest does not declare, or one with env"
            }
            ManifestError::AgentPlanWindowsArgs => {
                "[provides.agent.command] plan_windows_args must be given with plan_windows = \"own_run\" only, as 1 to 16 plain arguments"
            }
            ManifestError::AgentFixedEnv => {
                "[provides.agent.command] fixed_env holds a name or a value that is not allowed"
            }
            ManifestError::IsolationNeedsCommand => {
                "an isolation provider fulfilled by code needs a newer contract"
            }
            ManifestError::IsolationWords => {
                "[provides.isolation] guards, wraps and records are each 1 to 8 words of lower-case letters, digits and underscores, each named once, and worktree_work and secrets are one such word"
            }
            ManifestError::IsolationWorktreeWork => {
                "[provides.isolation] worktree_work must be given exactly when guards names worktree"
            }
            ManifestError::IsolationUnknownCommand => {
                "[provides.isolation.command] names a command the manifest does not declare, or one with env"
            }
            ManifestError::IsolationFixedEnv => {
                "[provides.isolation.command] fixed_env holds a name or a value that is not allowed"
            }
            ManifestError::HostBadHosts => {
                "[provides.host] hosts must hold 1 to 8 host names such as git.example.com, in lower case, each once"
            }
            ManifestError::HostUnknownSecret => {
                "[provides.host] git names a secret the plugin does not declare"
            }
            ManifestError::HostBadGitUser => {
                "[provides.host] git user must be 1 to 128 characters with no control, hidden or white-space character and no colon"
            }
            ManifestError::HostUnknownAction => {
                "[provides.host] pull_request names an action the plugin does not declare"
            }
            ManifestError::HostBadPullRequestAction => {
                "[provides.host] pull_request must name a remote action on one record of a resource of shape repository, with the inputs head, base and title (text, required), body (multiline text), and optionally draft (bool) and closes (text, options_from a resource of shape ticket), and no other required input"
            }
            ManifestError::HostBadCompare => {
                "[provides.host] compare must be an https address on one of its hosts, at most 512 characters, with no control, hidden or white-space character, with {path}, {base} and {head} each at most once and no other braces"
            }
            ManifestError::SignInUnknownSecret => {
                "a sign-in names a secret the plugin does not declare"
            }
            ManifestError::SignInRepeatedSecret => "a sign-in names a secret twice",
            ManifestError::SignInNothingToCheck => {
                "a sign-in with no secrets needs a check command"
            }
            ManifestError::SignInUnknownCommand => {
                "a sign-in's command is not one the plugin declares"
            }
            ManifestError::SignInBadArgument => {
                "a sign-in's command has an argument that is empty, too long or holds a control character, or more than 16"
            }
            ManifestError::SignInExitWithoutCheck => {
                "a sign-in's signed_out_exit needs a check command"
            }
            ManifestError::SignInBadExit => "a sign-in's exit codes must be 1 to 255",
            ManifestError::BadActionId(_) => "an action id is not valid",
            ManifestError::DuplicateAction(_) => "an action id is declared twice",
            ManifestError::TooManyActions => "the plugin declares more than 32 actions",
            ManifestError::ActionResources { .. } => {
                "an action's applies_to names no resource, one twice, more than 16, or one the plugin does not declare"
            }
            ManifestError::TooManyInputs { .. } => "an action takes more than 16 inputs",
            ManifestError::BadInput { .. } => "an action's input is not valid",
            ManifestError::LocalNeedsCommand { .. } => {
                "a local action must be fulfilled by a command"
            }
            ManifestError::ActionNeedsContract { .. } => {
                "an action fulfilled by the plugin's code needs contract 2"
            }
            ManifestError::ActionUnknownCommand { .. } => {
                "an action names a command the plugin does not declare"
            }
            ManifestError::BadActionArgs { .. } => "an action's command arguments are not valid",
            ManifestError::BadActionCwd { .. } => {
                "an action's command directory is neither one placeholder the action can fill nor a plain absolute path of at most 1024 characters"
            }
            ManifestError::ActionTimeout { .. } => {
                "an action's command timeout is outside 1 to 1800 seconds"
            }
            ManifestError::ActionExitCodes { .. } => {
                "an action's refused exit codes must be 1 to 255, each once"
            }
            ManifestError::TooManyMonitors => "a manifest declares more than 16 monitors",
            ManifestError::BadMonitorId(_) => {
                "a monitor id is a lower-case letter, then up to 31 lower-case letters, digits or single '-'"
            }
            ManifestError::DuplicateMonitorId(_) => "two monitors of a manifest share an id",
            ManifestError::MonitorResource { .. } => {
                "a monitor's resource is not one of the manifest's resources"
            }
            ManifestError::MonitorFilter { .. } => "a monitor's filter is not valid",
            ManifestError::MonitorFilterText { .. } => {
                "a monitor's filter holds blank text or hidden characters"
            }
            ManifestError::MonitorFilterTooLong { .. } => {
                "a monitor's filter is longer than 4096 bytes as compact JSON"
            }
            ManifestError::BadMonitor { why, .. } => why.rule(),
            ManifestError::CommandHostEntry => "a plugin whose host is command has no entry file",
            ManifestError::CommandHostHosts => {
                "a plugin whose host is command makes no HTTP requests, so it declares no hosts"
            }
            ManifestError::ResourceNeedsCommand { .. } => {
                "a plugin whose host is command lists every resource through a command: a resource has no [resources.command]"
            }
            ManifestError::ResourceCommandHost { .. } => {
                "a [resources.command] belongs to a plugin whose host is command"
            }
            ManifestError::ResourceUnknownCommand { .. } => {
                "a resource's [resources.command] names a command the plugin does not declare"
            }
            ManifestError::BadResourceArgs { .. } => "a resource's command arguments are not valid",
            ManifestError::ResourceTimeout { .. } => {
                "a resource's command timeout is outside 1 to 300 seconds"
            }
            ManifestError::CommandHostAction { .. } => {
                "an action of a plugin whose host is command must be fulfilled by a command"
            }
            ManifestError::UnknownHostsSetting(_) => {
                "hosts_from_settings names a setting that is missing or not a text/list setting"
            }
            ManifestError::BadSyncPost { .. } => "a sync_post rule is not valid",
            ManifestError::UnknownField { .. } => "the manifest contains an unknown field",
        }
    }
}

/// Why a settings value does not fit a manifest's declarations. The set of
/// variants can grow.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
#[non_exhaustive]
pub enum SettingsError {
    #[error("settings must be an object")]
    NotAnObject,
    #[error("missing required setting {0:?}")]
    Missing(String),
    #[error("setting {key:?} must be of kind {expected:?}")]
    WrongKind { key: String, expected: SettingKind },
    #[error("unknown setting {0:?}")]
    Unknown(String),
}

/// A plain DNS name, lower-cased: at least two labels of `[a-z0-9-]` that do
/// not start or end with `-`, the last starting with a letter. That rules out
/// `localhost` and every spelling a resolver or URL parser may read as an
/// address (`127.1`, `0x7f.0x0.0x0.0x1`, `a.0x1`).
///
/// # Errors
///
/// [`ManifestError::BadHost`] when `raw` is not a plain DNS host name.
pub fn normalise_host(raw: &str) -> Result<String, ManifestError> {
    let host = raw.to_ascii_lowercase();
    let labels: Vec<&str> = host.split('.').collect();
    let label_ok = |l: &&str| {
        !l.is_empty()
            && l.len() <= 63
            && !l.starts_with('-')
            && !l.ends_with('-')
            && l.bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
    };
    let last_starts_with_letter = labels
        .last()
        .and_then(|l| l.bytes().next())
        .is_some_and(|b| b.is_ascii_lowercase());
    if host.len() > 253
        || labels.len() < 2
        || !labels.iter().all(label_ok)
        || !last_starts_with_letter
    {
        return Err(ManifestError::BadHost(raw.to_string()));
    }
    Ok(host)
}

/// Normalises either an exact DNS name (via [`normalise_host`]) or a suffix
/// wildcard pattern `*.domain.tld` (requiring at least two DNS labels after
/// `*.`, so `*.com` and `*github.com` are rejected).
///
/// # Errors
///
/// [`ManifestError::BadHost`] when `raw` is neither a plain DNS host nor a
/// valid `*.domain.tld` suffix wildcard.
pub fn normalise_host_pattern(raw: &str) -> Result<String, ManifestError> {
    if let Some(rest) = raw.strip_prefix("*.") {
        let norm = normalise_host(rest).map_err(|_| ManifestError::BadHost(raw.to_string()))?;
        let pattern = format!("*.{norm}");
        if pattern.len() > 253 {
            return Err(ManifestError::BadHost(raw.to_string()));
        }
        Ok(pattern)
    } else {
        normalise_host(raw)
    }
}

/// Whether `host` matches an exact DNS host or a suffix wildcard pattern
/// `*.domain.tld` (requiring at least one subdomain label before `.domain.tld`).
pub fn host_matches(pattern: &str, host: &str) -> bool {
    if let Some(suffix) = pattern.strip_prefix("*.") {
        let Some(dot_idx) = host.len().checked_sub(suffix.len() + 1) else {
            return false;
        };
        dot_idx > 0
            && host.as_bytes()[dot_idx] == b'.'
            && host[dot_idx + 1..].eq_ignore_ascii_case(suffix)
            && host[..dot_idx].split('.').all(|label| !label.is_empty())
    } else {
        pattern.eq_ignore_ascii_case(host)
    }
}

fn check_sync_post_decl(sp: &SyncPostDecl) -> Result<(), ManifestError> {
    let err = |reason: &str| ManifestError::BadSyncPost {
        reason: reason.to_owned(),
    };
    if sp.path_prefix.is_empty()
        || sp.path_prefix.len() > 256
        || !sp.path_prefix.starts_with('/')
        || sp
            .path_prefix
            .chars()
            .any(|c| c.is_control() || c.is_whitespace())
    {
        return Err(err(
            "path_prefix must start with '/' and be 1..=256 non-control non-whitespace chars",
        ));
    }
    let lower = sp.path_prefix.to_ascii_lowercase();
    if lower.contains("..")
        || lower.contains("%2e")
        || lower.contains("%2f")
        || lower.contains("%5c")
        || lower.contains('\\')
        || lower.contains('?')
        || lower.contains('#')
    {
        return Err(err(
            "path_prefix must not contain traversal, query, fragment, or escaped slashes",
        ));
    }
    if sp.allowed_targets.len() > 64 {
        return Err(err("more than 64 allowed_targets"));
    }
    if sp.allowed_targets.iter().any(|t| {
        t.is_empty()
            || t.len() > 128
            || !t.is_ascii()
            || t.chars().any(|c| c.is_control() || c.is_whitespace())
    }) {
        return Err(err(
            "allowed_targets entries must be 1..=128 non-whitespace ASCII chars",
        ));
    }
    Ok(())
}

impl Manifest {
    /// Parses and checks a `plugin.toml`.
    ///
    /// # Errors
    ///
    /// [`ManifestError::Toml`] for text that is not a manifest (with the
    /// line, never the text: a manifest can hold what should not be shown),
    /// and one variant per rule the manifest breaks: a contract version this
    /// build does not load, a missing or unsafe entry file name, a host,
    /// key, kind or command name that is not valid, a duplicate, an interval
    /// outside 60 to 86400 seconds, a default that does not match its kind,
    /// each rule a resource's fields, roles and shape break, each rule a
    /// view, a tool or an icon breaks, each rule a command's `env` breaks, a
    /// `from_command` naming a command that has `env`, and each rule
    /// `[provides.secrets]`, `[provides.agent]` and their bindings break.
    /// So has each rule `[[actions]]`, their inputs and bindings break, and
    /// each rule `[[monitors]]` breaks.
    ///
    /// A role, shape, category, `plan_windows` word or `modes` word this
    /// build does not know is not an error: the manifest loads, and
    /// [`Manifest::notes`] says what was ignored.
    /// Parses and checks a `plugin.toml`, rejecting any unknown field with
    /// [`ManifestError::UnknownField`]. Intended for authoring, CI, and
    /// plugin packing.
    ///
    /// # Errors
    ///
    /// Every error of [`Manifest::parse`], plus [`ManifestError::UnknownField`]
    /// when any unrecognised key is present.
    pub fn parse_strict(toml_text: &str) -> Result<Manifest, ManifestError> {
        let manifest = Self::parse(toml_text)?;
        if let Some(ManifestNote::UnknownField { path }) = manifest
            .notes
            .iter()
            .find(|n| matches!(n, ManifestNote::UnknownField { .. }))
        {
            return Err(ManifestError::UnknownField { path: path.clone() });
        }
        Ok(manifest)
    }

    pub fn parse(toml_text: &str) -> Result<Manifest, ManifestError> {
        let raw: RawManifest = toml::from_str(toml_text).map_err(|e| ManifestError::Toml {
            line: e.span().map(|span| {
                toml_text[..span.start.min(toml_text.len())]
                    .matches('\n')
                    .count()
                    + 1
            }),
        })?;
        let host = match raw.host.as_str() {
            "wasm" => HostMode::Wasm,
            "command" => HostMode::Command,
            "in-process" => HostMode::InProcess,
            "dylib" => {
                return Err(ManifestError::UnsupportedHost {
                    host: raw.host,
                    hint: "native dylib plugins were retired; build as host = \"wasm\"",
                });
            }
            "process" => {
                return Err(ManifestError::UnsupportedHost {
                    host: raw.host,
                    hint: "process plugins are not supported in this build",
                });
            }
            _ => return Err(ManifestError::UnknownHost(raw.host)),
        };
        let mut m = Manifest {
            id: raw.id,
            name: raw.name,
            version: raw.version,
            contract: raw.contract,
            host,
            entry: raw.entry,
            icon: raw.icon,
            hosts: raw.hosts,
            hosts_from_settings: raw.hosts_from_settings,
            allow_public_get: raw.allow_public_get,
            sync_post: raw.sync_post,
            commands: raw.commands,
            secrets: raw.secrets,
            settings: raw.settings,
            resources: raw.resources,
            tools: raw.tools,
            views: raw.views,
            provides: raw.provides,
            sign_in: raw.sign_in,
            actions: raw.actions,
            monitors: raw.monitors,
            notes: Vec::new(),
        };
        if !(MIN_CONTRACT_VERSION..=CONTRACT_VERSION).contains(&m.contract) {
            return Err(ManifestError::UnsupportedContract(m.contract));
        }
        check_text(&m.name, MAX_LABEL_CHARS, || "name".into())?;
        match &m.entry {
            None if matches!(m.host, HostMode::Wasm) => {
                return Err(ManifestError::EntryRequired(m.host));
            }
            Some(e)
                if e.is_empty()
                    || e == ".."
                    || e == "."
                    || e.contains(['/', '\\'])
                    || e.contains("..") =>
            {
                return Err(ManifestError::BadEntry(e.clone()));
            }
            _ => {}
        }
        m.hosts = m
            .hosts
            .iter()
            .map(|h| normalise_host_pattern(h))
            .collect::<Result<_, _>>()?;

        let mut seen = HashSet::new();
        for c in m.commands.iter_mut() {
            if !CommandDecl::is_valid_name(&c.name) {
                return Err(ManifestError::BadCommandName(c.name.clone()));
            }
            if !seen.insert(c.name.clone()) {
                return Err(ManifestError::DuplicateCommand(c.name.clone()));
            }
            check_text(&c.label, MAX_LABEL_CHARS, || {
                format!("command {:?} label", c.name)
            })?;
            // Every entry, not only `mise`: a hint may be shown as a command
            // for the user to copy.
            if !c.install.iter().all(|(installer, spec)| {
                is_installer(installer) && CommandDecl::is_valid_spec(spec)
            }) {
                return Err(ManifestError::BadInstall(c.name.clone()));
            }
            if let Some(raw) = &c.install_url {
                let normal =
                    install_url(raw).ok_or_else(|| ManifestError::BadInstallUrl(c.name.clone()))?;
                c.install_url = Some(normal);
            }
            check_command_env(c)?;
        }

        // Each variable a command is given is one of the manifest's secrets,
        // and those are the secrets that may leave their hosts out.
        let declared: HashSet<&str> = m.secrets.iter().map(|s| s.key.as_str()).collect();
        let mut env_keys = HashSet::new();
        for c in &m.commands {
            for key in c.env.values() {
                if !declared.contains(key.as_str()) {
                    return Err(ManifestError::UnknownCommandEnvSecret {
                        command: c.name.clone(),
                        key: key.clone(),
                    });
                }
                env_keys.insert(key.clone());
            }
        }

        let mut seen = HashSet::new();
        for s in m.secrets.iter_mut() {
            if !SecretDecl::is_valid_key(&s.key) {
                return Err(ManifestError::BadSecretKey(s.key.clone()));
            }
            if !seen.insert(s.key.clone()) {
                return Err(ManifestError::DuplicateSecret(s.key.clone()));
            }
            check_text(&s.label, MAX_LABEL_CHARS, || {
                format!("secret {:?} label", s.key)
            })?;
            if let Some(help) = &s.help {
                check_text(help, MAX_HELP_CHARS, || format!("secret {:?} help", s.key))?;
            }
            if let Some(source) = &s.from_command {
                let Some(command) = m.commands.iter().find(|c| c.name == source.command) else {
                    return Err(ManifestError::UnknownCommand {
                        key: s.key.clone(),
                        command: source.command.clone(),
                    });
                };
                // It would wait on the secrets it is asked to print.
                if !command.env.is_empty() {
                    return Err(ManifestError::CommandWithEnvAsSource {
                        key: s.key.clone(),
                        command: source.command.clone(),
                    });
                }
            }
            if s.hosts.is_empty() {
                // Bound to the only static host (when no dynamic settings hosts
                // are declared), or the manifest must say where it may go; a
                // secret only commands use goes nowhere.
                match m.hosts.as_slice() {
                    _ if env_keys.contains(&s.key) => {}
                    [only] if m.hosts_from_settings.is_empty() => s.hosts = vec![only.clone()],
                    _ => return Err(ManifestError::SecretHostsRequired(s.key.clone())),
                }
            } else {
                s.hosts = s
                    .hosts
                    .iter()
                    .map(|h| normalise_host_pattern(h))
                    .collect::<Result<_, _>>()?;
                if let Some(host) = s.hosts.iter().find(|h| {
                    !m.hosts
                        .iter()
                        .any(|mh| mh == *h || (!h.starts_with("*.") && host_matches(mh, h)))
                }) {
                    return Err(ManifestError::SecretHostNotDeclared {
                        key: s.key.clone(),
                        host: host.clone(),
                    });
                }
            }
        }
        let mut seen = HashSet::new();
        for s in &m.settings {
            if !is_plain_name(&s.key) {
                return Err(ManifestError::BadSettingKey(s.key.clone()));
            }
            if !seen.insert(s.key.as_str()) {
                return Err(ManifestError::DuplicateSetting(s.key.clone()));
            }
            check_text(&s.label, MAX_LABEL_CHARS, || {
                format!("setting {:?} label", s.key)
            })?;
            if s.default.as_ref().is_some_and(|d| !s.kind.accepts(d)) {
                return Err(ManifestError::BadDefault(s.key.clone()));
            }
        }
        if !m.hosts_from_settings.is_empty() {
            if matches!(m.host, HostMode::Command) {
                return Err(ManifestError::CommandHostHosts);
            }
            for key in &m.hosts_from_settings {
                let valid = m.settings.iter().any(|s| {
                    &s.key == key && matches!(s.kind, SettingKind::Text | SettingKind::List)
                });
                if !valid {
                    return Err(ManifestError::UnknownHostsSetting(key.clone()));
                }
            }
        }
        if !m.sync_post.is_empty() {
            if matches!(m.host, HostMode::Command) {
                return Err(ManifestError::CommandHostHosts);
            }
            if m.sync_post.len() > MAX_SYNC_POST {
                return Err(ManifestError::BadSyncPost {
                    reason: format!("more than {MAX_SYNC_POST} sync_post rules"),
                });
            }
            for sp in &mut m.sync_post {
                sp.host = normalise_host_pattern(&sp.host)?;
                check_sync_post_decl(sp)?;
            }
        }
        let mut seen = HashSet::new();
        for r in &m.resources {
            if !is_plain_name(&r.kind) {
                return Err(ManifestError::BadResourceKind(r.kind.clone()));
            }
            if !seen.insert(r.kind.as_str()) {
                return Err(ManifestError::DuplicateResource(r.kind.clone()));
            }
            check_text(&r.label, MAX_LABEL_CHARS, || {
                format!("resource {:?} label", r.kind)
            })?;
            if !(60..=86_400).contains(&r.interval_secs) {
                return Err(ManifestError::BadInterval {
                    kind: r.kind.clone(),
                    secs: r.interval_secs,
                });
            }
        }
        check_fields(&mut m)?;
        resource_command::check(&m)?;
        views::check_views(&m)?;
        tools::check_tools(&m)?;
        if let Some(role) = &m.provides.secrets {
            check_secrets_role(role, &m.commands)?;
        }
        if let Some(role) = &m.provides.agent {
            check_agent_role(role, &m.commands)?;
            if let Some(word) = &role.plan_windows {
                if PlanWindows::parse(word).is_none() {
                    let word = word.clone();
                    add_note(&mut m.notes, ManifestNote::UnknownPlanWindows { word });
                }
            }
            note_unknown_modes(role, &mut m.notes);
        }
        if let Some(role) = &m.provides.isolation {
            check_isolation_role(role, &m.commands)?;
        }
        actions::check_actions(&m)?;
        crate::hosts::check_host_role(&m)?;
        check_sign_in(&m)?;
        crate::monitors::check_monitors(&m)?;
        if let Ok(table) = toml::from_str::<toml::Table>(toml_text) {
            let mut unknown = Vec::new();
            collect_unknown_fields(&table, &mut unknown);
            for path in unknown {
                add_note(&mut m.notes, ManifestNote::UnknownField { path });
            }
        }
        Ok(m)
    }

    pub fn id(&self) -> &PluginId {
        &self.id
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn version(&self) -> &semver::Version {
        &self.version
    }

    pub fn contract(&self) -> u32 {
        self.contract
    }

    pub fn host(&self) -> HostMode {
        self.host
    }

    pub fn entry(&self) -> Option<&str> {
        self.entry.as_deref()
    }

    pub fn icon(&self) -> Option<&IconDecl> {
        self.icon.as_ref()
    }

    pub fn hosts(&self) -> &[String] {
        &self.hosts
    }

    pub fn hosts_from_settings(&self) -> &[String] {
        &self.hosts_from_settings
    }

    pub fn allow_public_get(&self) -> bool {
        self.allow_public_get
    }

    pub fn sync_post(&self) -> &[SyncPostDecl] {
        &self.sync_post
    }

    pub fn commands(&self) -> &[CommandDecl] {
        &self.commands
    }

    pub fn secrets(&self) -> &[SecretDecl] {
        &self.secrets
    }

    pub fn settings(&self) -> &[SettingDecl] {
        &self.settings
    }

    pub fn resources(&self) -> &[ResourceDecl] {
        &self.resources
    }

    pub fn tools(&self) -> &[ToolDecl] {
        &self.tools
    }

    pub fn views(&self) -> &[ViewDecl] {
        &self.views
    }

    pub fn provides(&self) -> &Provides {
        &self.provides
    }

    pub fn sign_in(&self) -> Option<&SignInDecl> {
        self.sign_in.as_ref()
    }

    pub fn actions(&self) -> &[ActionDecl] {
        &self.actions
    }

    pub fn monitors(&self) -> &[MonitorDecl] {
        &self.monitors
    }

    pub fn notes(&self) -> &[ManifestNote] {
        &self.notes
    }

    #[cfg(feature = "test-util")]
    #[doc(hidden)]
    pub fn add_loopback_host_for_test(&mut self) {
        self.hosts.push("localhost".into());
        for secret in self
            .secrets
            .iter_mut()
            .filter(|s| s.key != "token" && !s.hosts.is_empty())
        {
            secret.hosts.push("localhost".into());
        }
    }

    #[cfg(feature = "test-util")]
    #[doc(hidden)]
    pub fn add_host_for_test(&mut self, host: impl Into<String>) {
        self.hosts.push(host.into());
    }

    #[cfg(feature = "test-util")]
    #[doc(hidden)]
    pub fn clear_resources_for_test(&mut self) {
        self.resources.clear();
    }

    #[cfg(feature = "test-util")]
    #[doc(hidden)]
    pub fn provides_agent_mut_for_test(&mut self) -> &mut Option<AgentRole> {
        &mut self.provides.agent
    }

    #[cfg(feature = "test-util")]
    #[doc(hidden)]
    pub fn provides_isolation_mut_for_test(&mut self) -> &mut Option<IsolationRole> {
        &mut self.provides.isolation
    }

    #[cfg(feature = "test-util")]
    #[doc(hidden)]
    pub fn hosts_mut_for_test(&mut self) -> &mut Vec<String> {
        &mut self.hosts
    }

    #[cfg(feature = "test-util")]
    #[doc(hidden)]
    pub fn secrets_mut_for_test(&mut self) -> &mut Vec<SecretDecl> {
        &mut self.secrets
    }

    #[cfg(feature = "test-util")]
    #[doc(hidden)]
    pub fn commands_mut_for_test(&mut self) -> &mut Vec<CommandDecl> {
        &mut self.commands
    }

    /// The resource of `kind`.
    pub fn resource(&self, kind: &str) -> Option<&ResourceDecl> {
        self.resources.iter().find(|r| r.kind == kind)
    }

    /// Every resource, for [`Manifest::with_overrides`] to change a copy.
    pub(crate) fn resources_mut(&mut self) -> &mut [ResourceDecl] {
        &mut self.resources
    }

    /// Checks user-supplied settings against the declarations and returns
    /// them with the defaults filled in.
    ///
    /// # Errors
    ///
    /// [`SettingsError`] when `value` is not an object, lacks a required
    /// setting, holds one of the wrong kind, or holds one the manifest does
    /// not declare.
    pub fn validate_settings(&self, value: &Value) -> Result<Value, SettingsError> {
        let given = value.as_object().ok_or(SettingsError::NotAnObject)?;
        if let Some(key) = given
            .keys()
            .find(|k| !self.settings.iter().any(|s| &s.key == *k))
        {
            return Err(SettingsError::Unknown(key.clone()));
        }
        let mut out = Map::new();
        for decl in &self.settings {
            match given.get(&decl.key).or(decl.default.as_ref()) {
                Some(v) if decl.kind.accepts(v) => {
                    out.insert(decl.key.clone(), v.clone());
                }
                Some(_) => {
                    return Err(SettingsError::WrongKind {
                        key: decl.key.clone(),
                        expected: decl.kind,
                    });
                }
                None if decl.required => return Err(SettingsError::Missing(decl.key.clone())),
                None => {}
            }
        }
        Ok(Value::Object(out))
    }
}

/// The variables command `c` is given: at most [`MAX_COMMAND_ENV`], each
/// named as a variable is and not reserved. Which secrets they name is
/// checked once the secrets are read.
fn check_command_env(c: &CommandDecl) -> Result<(), ManifestError> {
    if c.env.len() > MAX_COMMAND_ENV {
        return Err(ManifestError::TooManyCommandEnv(c.name.clone()));
    }
    for name in c.env.keys() {
        let at = || (c.name.clone(), name.clone());
        if !CommandDecl::is_valid_env_name(name) {
            let (command, name) = at();
            return Err(ManifestError::BadCommandEnvName { command, name });
        }
        if CommandDecl::is_reserved_env_name(name) {
            let (command, name) = at();
            return Err(ManifestError::ReservedCommandEnvName { command, name });
        }
    }
    Ok(())
}

/// The checks of `[provides.secrets]`, given the manifest's commands: a
/// binding is there and names one of them, its arguments hold the reference
/// once as a whole argument, its timeout and exit codes are in range, and
/// its two texts may be shown.
fn check_secrets_role(role: &SecretsRole, commands: &[CommandDecl]) -> Result<(), ManifestError> {
    let Some(binding) = &role.command else {
        return Err(ManifestError::ProviderNeedsCommand);
    };
    if !commands.iter().any(|c| c.name == binding.name) {
        return Err(ManifestError::ProviderUnknownCommand(binding.name.clone()));
    }
    if binding.args.len() > MAX_PROVIDER_ARGS {
        return Err(ManifestError::ProviderTooManyArgs);
    }
    for (n, arg) in binding.args.iter().enumerate() {
        // Named by its place: the argument is file text.
        check_text(arg, MAX_PROVIDER_ARG_CHARS, || {
            format!("provides.secrets.command arg {}", n + 1)
        })?;
    }
    let whole = binding
        .args
        .iter()
        .filter(|arg| *arg == REFERENCE_PLACEHOLDER)
        .count();
    let inside = binding
        .args
        .iter()
        .any(|arg| arg != REFERENCE_PLACEHOLDER && arg.contains(REFERENCE_PLACEHOLDER));
    if whole != 1 || inside {
        return Err(ManifestError::ProviderReferenceArg);
    }
    if !PROVIDER_TIMEOUT_SECS.contains(&binding.timeout_secs) {
        return Err(ManifestError::ProviderTimeout(binding.timeout_secs));
    }
    // Stops at the first code out of range or seen before, so it reads at
    // most 256 of them.
    let mut seen = HashSet::new();
    if !binding
        .not_found_exit
        .iter()
        .chain(&binding.signed_out_exit)
        .all(|code| PROVIDER_EXIT_CODES.contains(code) && seen.insert(*code))
    {
        return Err(ManifestError::ProviderExitCodes);
    }
    check_text(&role.reference_label, MAX_REFERENCE_LABEL_CHARS, || {
        "provides.secrets reference_label".into()
    })?;
    if let Some(example) = &role.reference_example {
        check_text(example, MAX_REFERENCE_EXAMPLE_CHARS, || {
            "provides.secrets reference_example".into()
        })?;
    }
    Ok(())
}

/// The checks of `[provides.agent]`, given the manifest's commands, in this
/// order and stopping at the first that fails: a binding is there; the
/// sign-in variables and the folder are at most 32 valid, unreserved names,
/// each once; the default model is a model name; `modes`, when given, is 1
/// to 8 words that name `agent` and name each word this build knows at most
/// once; the binding names a declared command without `env`;
/// `plan_windows_args` is given with `own_run` only and is bounded;
/// `fixed_env` is bounded and names none of the role's sign-in variables. No
/// refusal quotes the file.
fn check_agent_role(role: &AgentRole, commands: &[CommandDecl]) -> Result<(), ManifestError> {
    let Some(binding) = &role.command else {
        return Err(ManifestError::AgentNeedsCommand);
    };
    // The folder is last of the names, so it is caught when it is also one
    // of the variables.
    let mut seen = HashSet::new();
    if role.sign_in_variables.len() > MAX_SIGN_IN_VARIABLES
        || !role
            .sign_in_names()
            .all(|name| is_usable_variable(name) && seen.insert(name))
    {
        return Err(ManifestError::AgentSignInVariable);
    }
    if role
        .default_model
        .as_deref()
        .is_some_and(|model| !AgentRole::is_model_name(model))
    {
        return Err(ManifestError::AgentDefaultModel);
    }
    if role.modes.as_deref().is_some_and(|words| !modes_ok(words)) {
        return Err(ManifestError::AgentModes);
    }
    if !commands
        .iter()
        .any(|c| c.name == binding.command && c.env.is_empty())
    {
        return Err(ManifestError::AgentUnknownCommand);
    }
    // Present when the key is written at all, so `[]` is refused, and so are
    // arguments beside a word this build does not know.
    let own_run = role.windows() == PlanWindows::OwnRun;
    let args_ok = match &binding.plan_windows_args {
        None => !own_run,
        Some(args) => {
            own_run
                && (1..=MAX_PLAN_WINDOWS_ARGS).contains(&args.len())
                && args
                    .iter()
                    .all(|arg| is_plain_value(arg, MAX_PLAN_WINDOWS_ARG_CHARS))
        }
    };
    if !args_ok {
        return Err(ManifestError::AgentPlanWindowsArgs);
    }
    if binding.fixed_env.len() > MAX_FIXED_ENV
        || !binding.fixed_env.iter().all(|(name, value)| {
            is_usable_variable(name)
                && !role.sign_in_names().any(|sign_in| sign_in == name)
                && is_plain_value(value, MAX_FIXED_ENV_VALUE_CHARS)
        })
    {
        return Err(ManifestError::AgentFixedEnv);
    }
    Ok(())
}

/// Whether `words`, an agent provider's `modes`, are 1 to 8 words that name
/// `agent` and name each word this build knows at most once. A word it does
/// not know may be written twice: it is skipped either way.
fn modes_ok(words: &[String]) -> bool {
    (1..=MAX_AGENT_MODES).contains(&words.len())
        && words.iter().any(|word| word == AGENT_MODE)
        && MODE_WORDS
            .iter()
            .all(|known| words.iter().filter(|word| word == known).count() <= 1)
}

/// Notes each word of `role`'s `modes` that this build does not know, as one
/// line of at most 32 characters.
fn note_unknown_modes(role: &AgentRole, notes: &mut Vec<ManifestNote>) {
    for word in role
        .modes
        .iter()
        .flatten()
        .filter(|word| !MODE_WORDS.contains(&word.as_str()))
    {
        let word = smithagents_plugin_sdk::text::line(word, MAX_MODE_NOTE_CHARS);
        add_note(notes, ManifestNote::UnknownAgentMode { word });
    }
}

/// The checks of `[provides.isolation]`, given the manifest's commands, in
/// this order and stopping at the first that fails: a binding is there; the
/// three lists are 1 to 8 plain words each named once and the two single
/// words are plain; `worktree_work` is given exactly when `guards` names
/// `worktree`; the binding names a declared command without `env`;
/// `fixed_env` is bounded. No refusal quotes the file.
fn check_isolation_role(
    role: &IsolationRole,
    commands: &[CommandDecl],
) -> Result<(), ManifestError> {
    let Some(binding) = &role.command else {
        return Err(ManifestError::IsolationNeedsCommand);
    };
    let words_ok = |words: &[String]| {
        let mut seen = HashSet::new();
        (1..=MAX_ISOLATION_WORDS).contains(&words.len())
            && words
                .iter()
                .all(|word| is_plain_word(word) && seen.insert(word.as_str()))
    };
    if !(words_ok(&role.guards)
        && words_ok(&role.wraps)
        && words_ok(&role.records)
        && role.worktree_work.as_deref().is_none_or(is_plain_word)
        && role.secrets.as_deref().is_none_or(is_plain_word))
    {
        return Err(ManifestError::IsolationWords);
    }
    if role.guards.iter().any(|word| word == "worktree") != role.worktree_work.is_some() {
        return Err(ManifestError::IsolationWorktreeWork);
    }
    if !commands
        .iter()
        .any(|c| c.name == binding.command && c.env.is_empty())
    {
        return Err(ManifestError::IsolationUnknownCommand);
    }
    if binding.fixed_env.len() > MAX_FIXED_ENV
        || !binding.fixed_env.iter().all(|(name, value)| {
            is_usable_variable(name) && is_plain_value(value, MAX_FIXED_ENV_VALUE_CHARS)
        })
    {
        return Err(ManifestError::IsolationFixedEnv);
    }
    Ok(())
}

/// `^[a-z][a-z0-9_]{0,31}$`: a word the daemon reads from a manifest.
pub fn is_plain_word(word: &str) -> bool {
    let b = word.as_bytes();
    (1..=MAX_PLAIN_WORD_CHARS).contains(&b.len())
        && b[0].is_ascii_lowercase()
        && b.iter()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'_')
}

/// A variable a manifest may name: [`CommandDecl::is_valid_env_name`], and
/// not [`CommandDecl::is_reserved_env_name`].
fn is_usable_variable(name: &str) -> bool {
    CommandDecl::is_valid_env_name(name) && !CommandDecl::is_reserved_env_name(name)
}

/// 1 to `max` characters, none of them a control character.
fn is_plain_value(text: &str, max: usize) -> bool {
    (1..=max).contains(&text.chars().count()) && !text.chars().any(char::is_control)
}

/// Checks every resource's fields and shape, makes filterable the fields a
/// role or a parent implies, and records what loaded but is not honoured.
/// Runs once the resource kinds are checked.
fn check_fields(m: &mut Manifest) -> Result<(), ManifestError> {
    let kinds: HashSet<String> = m.resources.iter().map(|r| r.kind.clone()).collect();
    let mut notes = Vec::new();
    for r in m.resources.iter_mut() {
        check_resource_fields(r, &kinds, &mut notes)?;
    }
    for r in &m.resources {
        // A loop the walk meets that does not pass through `r` is refused
        // when the walk starts from one of its own resources.
        let mut seen = HashSet::new();
        let mut at = r.kind.as_str();
        while let Some(up) = m
            .resource(at)
            .and_then(ResourceDecl::parent_field)
            .and_then(|f| f.to.as_deref())
        {
            if up == r.kind {
                return Err(ManifestError::ParentCycle {
                    resource: r.kind.clone(),
                });
            }
            if !seen.insert(up) {
                break;
            }
            at = up;
        }
    }
    m.notes = notes;
    Ok(())
}

/// [`check_fields`] for one resource; `kinds` are the manifest's resource
/// kinds.
fn check_resource_fields(
    r: &mut ResourceDecl,
    kinds: &HashSet<String>,
    notes: &mut Vec<ManifestNote>,
) -> Result<(), ManifestError> {
    let resource = || r.kind.clone();
    if r.fields.len() > MAX_FIELDS {
        return Err(ManifestError::TooManyFields {
            resource: resource(),
        });
    }
    let mut keys = HashSet::new();
    let mut roles = HashSet::new();
    let mut has_parent = false;
    for f in &r.fields {
        let field = || f.key.clone();
        if !FieldDecl::is_valid_key(&f.key) {
            return Err(ManifestError::BadFieldKey {
                resource: resource(),
                field: field(),
            });
        }
        if BUILT_IN_FIELDS.contains(&f.key.as_str()) {
            return Err(ManifestError::ReservedFieldKey {
                resource: resource(),
                field: field(),
            });
        }
        if !keys.insert(f.key.as_str()) {
            return Err(ManifestError::DuplicateField {
                resource: resource(),
                field: field(),
            });
        }
        check_text(&f.label, MAX_LABEL_CHARS, || {
            format!("resource {:?} field {:?} label", r.kind, f.key)
        })?;
        if f.ty == FieldType::Tags && f.sortable {
            return Err(ManifestError::TagsNotSortable {
                resource: resource(),
                field: field(),
            });
        }
        if f.ty == FieldType::Ref {
            let Some(to) = &f.to else {
                return Err(ManifestError::RefNeedsTo {
                    resource: resource(),
                    field: field(),
                });
            };
            if !kinds.contains(to) {
                return Err(ManifestError::UnknownRefResource {
                    resource: resource(),
                    field: field(),
                });
            }
        } else if f.to.is_some() || f.parent {
            return Err(ManifestError::RefNeedsTo {
                resource: resource(),
                field: field(),
            });
        }
        if f.parent {
            if has_parent {
                return Err(ManifestError::TwoParents {
                    resource: resource(),
                });
            }
            has_parent = true;
        }
        check_enum_values(&r.kind, f, notes)?;
        if let Some(name) = &f.role {
            match Role::parse(name) {
                Some(role) if !role.accepts(f.ty) => {
                    return Err(ManifestError::RoleWrongType {
                        resource: resource(),
                        field: field(),
                    });
                }
                Some(role) => {
                    if !roles.insert(role) {
                        return Err(ManifestError::DuplicateRole {
                            resource: resource(),
                            field: field(),
                        });
                    }
                }
                None => add_note(
                    notes,
                    ManifestNote::UnknownRole {
                        resource: resource(),
                        field: field(),
                        role: name.clone(),
                    },
                ),
            }
        }
    }
    if let Some(name) = &r.shape {
        match Shape::parse(name) {
            Some(shape) => {
                if let Some(&role) = shape
                    .needs()
                    .iter()
                    .find(|&&role| r.role_field(role).is_none())
                {
                    return Err(ManifestError::ShapeNeedsRole {
                        resource: resource(),
                        role,
                    });
                }
            }
            None => add_note(
                notes,
                ManifestNote::UnknownShape {
                    resource: resource(),
                    shape: name.clone(),
                },
            ),
        }
    }
    // Whatever the manifest says, and counted toward the limit.
    for f in &mut r.fields {
        let by_role = f
            .role
            .as_deref()
            .and_then(Role::parse)
            .is_some_and(|role| matches!(role, Role::Status | Role::Health));
        f.filterable |= by_role || f.parent;
    }
    if r.fields.iter().filter(|f| f.sortable).count() > MAX_SORTABLE {
        return Err(ManifestError::TooManySortable {
            resource: resource(),
        });
    }
    if r.fields.iter().filter(|f| f.filterable).count() > MAX_FILTERABLE {
        return Err(ManifestError::TooManyFilterable {
            resource: resource(),
        });
    }
    Ok(())
}

/// The checks of a field's `values`, of resource `kind`.
fn check_enum_values(
    kind: &str,
    f: &FieldDecl,
    notes: &mut Vec<ManifestNote>,
) -> Result<(), ManifestError> {
    let at = || (kind.to_owned(), f.key.clone());
    if f.values.is_empty() {
        return Ok(());
    }
    if f.ty != FieldType::Enum {
        let (resource, field) = at();
        return Err(ManifestError::ValuesOnlyForEnum { resource, field });
    }
    if f.values.len() > MAX_ENUM_VALUES {
        let (resource, field) = at();
        return Err(ManifestError::TooManyEnumValues { resource, field });
    }
    let mut seen = HashSet::new();
    for (n, v) in f.values.iter().enumerate() {
        // Named by its place: the value is file text.
        let value = || format!("resource {kind:?} field {:?} value {}", f.key, n + 1);
        check_text(&v.value, MAX_LABEL_CHARS, value)?;
        check_text(&v.label, MAX_LABEL_CHARS, || value() + " label")?;
        if !seen.insert(v.value.as_str()) {
            let (resource, field) = at();
            return Err(ManifestError::DuplicateEnumValue { resource, field });
        }
        if let Some(category) = &v.category {
            if Category::parse(category).is_none() {
                let (resource, field) = at();
                add_note(
                    notes,
                    ManifestNote::UnknownCategory {
                        resource,
                        field,
                        category: category.clone(),
                    },
                );
            }
        }
    }
    Ok(())
}

/// Adds `note` unless it is there already: several values of one field may
/// name the same unknown category.
fn add_note(notes: &mut Vec<ManifestNote>, note: ManifestNote) {
    if !notes.contains(&note) {
        notes.push(note);
    }
}

fn push_unknown(out: &mut Vec<String>, path: &str) {
    if out.len() >= MAX_UNKNOWN_FIELD_NOTES {
        return;
    }
    let clean = smithagents_plugin_sdk::text::line(path, MAX_UNKNOWN_FIELD_PATH_CHARS);
    if !out.contains(&clean) {
        out.push(clean);
    }
}

fn child_path(prefix: &str, key: &str) -> String {
    if prefix.is_empty() {
        key.to_owned()
    } else {
        format!("{prefix}.{key}")
    }
}

fn inspect_table(
    table: &toml::Table,
    prefix: &str,
    known: &[&str],
    out: &mut Vec<String>,
    mut nested: impl FnMut(&str, &str, &toml::Value, &mut Vec<String>),
) {
    for (key, value) in table {
        if out.len() >= MAX_UNKNOWN_FIELD_NOTES {
            return;
        }
        let path = child_path(prefix, key);
        if !known.contains(&key.as_str()) {
            push_unknown(out, &path);
        } else {
            nested(key.as_str(), &path, value, out);
        }
    }
}

fn inspect_array(
    value: &toml::Value,
    prefix: &str,
    out: &mut Vec<String>,
    mut item: impl FnMut(&toml::Table, &str, &mut Vec<String>),
) {
    if let Some(arr) = value.as_array() {
        for (idx, v) in arr.iter().enumerate() {
            if out.len() >= MAX_UNKNOWN_FIELD_NOTES {
                return;
            }
            if let Some(t) = v.as_table() {
                item(t, &format!("{prefix}[{idx}]"), out);
            }
        }
    }
}

fn inspect_icon(value: &toml::Value, prefix: &str, out: &mut Vec<String>) {
    if let Some(t) = value.as_table() {
        inspect_table(t, prefix, &["file", "name"], out, |_, _, _, _| {});
    }
}

fn inspect_sort(value: &toml::Value, prefix: &str, out: &mut Vec<String>) {
    if let Some(t) = value.as_table() {
        inspect_table(t, prefix, &["by", "dir"], out, |_, _, _, _| {});
    }
}

fn inspect_enum_values(value: &toml::Value, prefix: &str, out: &mut Vec<String>) {
    inspect_array(value, prefix, out, |t, p, out| {
        inspect_table(
            t,
            p,
            &["value", "label", "tone", "category"],
            out,
            |_, _, _, _| {},
        );
    });
}

fn inspect_sign_in(value: &toml::Value, prefix: &str, out: &mut Vec<String>) {
    if let Some(t) = value.as_table() {
        inspect_table(
            t,
            prefix,
            &["label", "secrets", "help", "command"],
            out,
            |k, sub, v, out| {
                if k == "command" {
                    if let Some(ct) = v.as_table() {
                        inspect_table(
                            ct,
                            sub,
                            &["command", "sign_in", "sign_out", "check", "signed_out_exit"],
                            out,
                            |_, _, _, _| {},
                        );
                    }
                }
            },
        );
    }
}

/// `[provides.host]`' own keys, and `git`'s.
fn inspect_host(value: &toml::Value, prefix: &str, out: &mut Vec<String>) {
    if let Some(t) = value.as_table() {
        inspect_table(
            t,
            prefix,
            &["hosts", "git", "pull_request", "compare"],
            out,
            |k, sub, v, out| {
                if k == "git" {
                    if let Some(gt) = v.as_table() {
                        inspect_table(gt, sub, &["secret", "user"], out, |_, _, _, _| {});
                    }
                }
            },
        );
    }
}

/// `[[monitors]]`' own keys. `where` is not read into: its keys are field
/// keys.
fn inspect_monitors(value: &toml::Value, prefix: &str, out: &mut Vec<String>) {
    inspect_array(value, prefix, out, |t, p, out| {
        inspect_table(
            t,
            p,
            &[
                "id", "label", "resource", "where", "kind", "level", "warn_at", "alert_at",
                "compare", "for", "renotify", "message",
            ],
            out,
            |_, _, _, _| {},
        );
    });
}

fn collect_unknown_fields(table: &toml::Table, out: &mut Vec<String>) {
    const TOP_KEYS: &[&str] = &[
        "id",
        "name",
        "version",
        "contract",
        "host",
        "entry",
        "icon",
        "hosts",
        "hosts_from_settings",
        "allow_public_get",
        "sync_post",
        "commands",
        "secrets",
        "settings",
        "resources",
        "tools",
        "views",
        "provides",
        "sign_in",
        "actions",
        "monitors",
    ];
    inspect_table(table, "", TOP_KEYS, out, |key, path, val, out| match key {
        "icon" => inspect_icon(val, path, out),
        "sync_post" => inspect_array(val, path, out, |t, p, out| {
            inspect_table(
                t,
                p,
                &["host", "path_prefix", "allowed_targets"],
                out,
                |_, _, _, _| {},
            );
        }),
        "commands" => inspect_array(val, path, out, |t, p, out| {
            inspect_table(
                t,
                p,
                &[
                    "name",
                    "label",
                    "min_version",
                    "install_url",
                    "install",
                    "env",
                ],
                out,
                |_, _, _, _| {},
            );
        }),
        "secrets" => inspect_array(val, path, out, |t, p, out| {
            inspect_table(
                t,
                p,
                &["key", "label", "help", "hosts", "from_command"],
                out,
                |k, sub, v, out| {
                    if k == "from_command" {
                        if let Some(sub_t) = v.as_table() {
                            inspect_table(sub_t, sub, &["command", "args"], out, |_, _, _, _| {});
                        }
                    }
                },
            );
        }),
        "settings" => inspect_array(val, path, out, |t, p, out| {
            inspect_table(
                t,
                p,
                &["key", "label", "kind", "required", "default"],
                out,
                |_, _, _, _| {},
            );
        }),
        "resources" => inspect_array(val, path, out, |t, p, out| {
            inspect_table(
                t,
                p,
                &[
                    "kind",
                    "label",
                    "interval_secs",
                    "shape",
                    "fields",
                    "command",
                ],
                out,
                |k, sub, v, out| match k {
                    "fields" => inspect_array(v, sub, out, |ft, fp, out| {
                        inspect_table(
                            ft,
                            fp,
                            &[
                                "key",
                                "label",
                                "type",
                                "role",
                                "sortable",
                                "filterable",
                                "values",
                                "to",
                                "parent",
                            ],
                            out,
                            |fk, fsub, fv, out| {
                                if fk == "values" {
                                    inspect_enum_values(fv, fsub, out);
                                }
                            },
                        );
                    }),
                    "command" => {
                        if let Some(sub_t) = v.as_table() {
                            inspect_table(
                                sub_t,
                                sub,
                                &["name", "args", "timeout_secs"],
                                out,
                                |_, _, _, _| {},
                            );
                        }
                    }
                    _ => {}
                },
            );
        }),
        "tools" => inspect_array(val, path, out, |t, p, out| {
            inspect_table(
                t,
                p,
                &["id", "label", "icon", "placement", "view", "resource"],
                out,
                |k, sub, v, out| {
                    if k == "icon" {
                        inspect_icon(v, sub, out);
                    }
                },
            );
        }),
        "views" => inspect_array(val, path, out, |t, p, out| {
            inspect_table(
                t,
                p,
                &[
                    "id", "resource", "columns", "sort", "filters", "where", "children",
                ],
                out,
                |k, sub, v, out| match k {
                    "sort" => inspect_sort(v, sub, out),
                    "children" => {
                        if let Some(sub_t) = v.as_table() {
                            inspect_table(
                                sub_t,
                                sub,
                                &["resource", "columns", "sort"],
                                out,
                                |ck, csub, cv, out| {
                                    if ck == "sort" {
                                        inspect_sort(cv, csub, out);
                                    }
                                },
                            );
                        }
                    }
                    _ => {}
                },
            );
        }),
        "provides" => {
            if let Some(sub_t) = val.as_table() {
                inspect_table(
                    sub_t,
                    path,
                    &["secrets", "agent", "isolation", "host"],
                    out,
                    |k, sub, v, out| match k {
                        "secrets" => {
                            if let Some(st) = v.as_table() {
                                inspect_table(
                                    st,
                                    sub,
                                    &["reference_label", "reference_example", "command"],
                                    out,
                                    |sk, ssub, sv, out| {
                                        if sk == "command" {
                                            if let Some(ct) = sv.as_table() {
                                                inspect_table(
                                                    ct,
                                                    ssub,
                                                    &[
                                                        "name",
                                                        "args",
                                                        "timeout_secs",
                                                        "not_found_exit",
                                                        "signed_out_exit",
                                                    ],
                                                    out,
                                                    |_, _, _, _| {},
                                                );
                                            }
                                        }
                                    },
                                );
                            }
                        }
                        "agent" => {
                            if let Some(at) = v.as_table() {
                                inspect_table(
                                    at,
                                    sub,
                                    &[
                                        "sign_in_variables",
                                        "sign_in_folder",
                                        "default_model",
                                        "modes",
                                        "plan_windows",
                                        "command",
                                    ],
                                    out,
                                    |ak, asub, av, out| {
                                        if ak == "command" {
                                            if let Some(ct) = av.as_table() {
                                                inspect_table(
                                                    ct,
                                                    asub,
                                                    &[
                                                        "adapter",
                                                        "command",
                                                        "plan_windows_args",
                                                        "fixed_env",
                                                    ],
                                                    out,
                                                    |_, _, _, _| {},
                                                );
                                            }
                                        }
                                    },
                                );
                            }
                        }
                        "isolation" => {
                            if let Some(it) = v.as_table() {
                                inspect_table(
                                    it,
                                    sub,
                                    &[
                                        "guards",
                                        "wraps",
                                        "worktree_work",
                                        "records",
                                        "secrets",
                                        "command",
                                    ],
                                    out,
                                    |ik, isub, iv, out| {
                                        if ik == "command" {
                                            if let Some(ct) = iv.as_table() {
                                                inspect_table(
                                                    ct,
                                                    isub,
                                                    &["adapter", "command", "fixed_env"],
                                                    out,
                                                    |_, _, _, _| {},
                                                );
                                            }
                                        }
                                    },
                                );
                            }
                        }
                        "host" => inspect_host(v, sub, out),
                        _ => {}
                    },
                );
            }
        }
        "sign_in" => inspect_sign_in(val, path, out),
        "actions" => inspect_array(val, path, out, |t, p, out| {
            inspect_table(
                t,
                p,
                &["id", "label", "effect", "applies_to", "inputs", "command"],
                out,
                |k, sub, v, out| match k {
                    "applies_to" => {
                        if let Some(st) = v.as_table() {
                            inspect_table(st, sub, &["resource", "scope"], out, |_, _, _, _| {});
                        }
                    }
                    "inputs" => inspect_array(v, sub, out, |it, ip, out| {
                        inspect_table(
                            it,
                            ip,
                            &[
                                "key",
                                "label",
                                "type",
                                "multiline",
                                "required",
                                "values",
                                "options_from",
                            ],
                            out,
                            |ik, isub, iv, out| match ik {
                                "values" => inspect_enum_values(iv, isub, out),
                                "options_from" => {
                                    if let Some(ot) = iv.as_table() {
                                        inspect_table(
                                            ot,
                                            isub,
                                            &["resource"],
                                            out,
                                            |_, _, _, _| {},
                                        );
                                    }
                                }
                                _ => {}
                            },
                        );
                    }),
                    "command" => {
                        if let Some(ct) = v.as_table() {
                            inspect_table(
                                ct,
                                sub,
                                &[
                                    "name",
                                    "args",
                                    "cwd",
                                    "timeout_secs",
                                    "refused_exit",
                                    "output",
                                ],
                                out,
                                |_, _, _, _| {},
                            );
                        }
                    }
                    _ => {}
                },
            );
        }),
        "monitors" => inspect_monitors(val, path, out),
        _ => {}
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_rule_sentences_state_the_limits_in_force() {
        let resource = String::new;
        let field = String::new;
        for (e, limit) in [
            (
                ManifestError::TooManyFields {
                    resource: resource(),
                },
                MAX_FIELDS,
            ),
            (
                ManifestError::TooManySortable {
                    resource: resource(),
                },
                MAX_SORTABLE,
            ),
            (
                ManifestError::TooManyFilterable {
                    resource: resource(),
                },
                MAX_FILTERABLE,
            ),
            (
                ManifestError::TooManyEnumValues {
                    resource: resource(),
                    field: field(),
                },
                MAX_ENUM_VALUES,
            ),
            (
                ManifestError::TooManyCommandEnv(String::new()),
                MAX_COMMAND_ENV,
            ),
            (ManifestError::ProviderTooManyArgs, MAX_PROVIDER_ARGS),
            (
                ManifestError::ProviderTimeout(0),
                *PROVIDER_TIMEOUT_SECS.end() as usize,
            ),
            (ManifestError::AgentPlanWindowsArgs, MAX_PLAN_WINDOWS_ARGS),
            (ManifestError::AgentModes, MAX_AGENT_MODES),
            (ManifestError::TooManyActions, MAX_ACTIONS),
            (
                ManifestError::TooManyInputs {
                    action: String::new(),
                },
                actions::MAX_INPUTS,
            ),
            (
                ManifestError::ActionTimeout {
                    action: String::new(),
                    secs: 0,
                },
                *actions::ACTION_TIMEOUT_SECS.end() as usize,
            ),
        ] {
            let rule = e.rule();
            assert!(rule.contains(&format!(" {limit} ")), "{rule}");
        }
    }
}
