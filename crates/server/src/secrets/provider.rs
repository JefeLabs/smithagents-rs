//! A secret that points at a provider: a built-in plugin that fills the
//! secrets role resolves the entry's reference with its command.
//!
//! The provider's plugin must be built in, loaded, enabled and not failed
//! (the manager's rule for running a plugin's commands, asked through the
//! [`PluginsView`] the daemon gives with [`SecretsService::connect`]); its
//! command must be found and new enough; the secrets its command's `env`
//! names must resolve. Then the command runs in the daemon's home, with the
//! reference as one argument and those secrets as variables, under every
//! rule commands have. The value is the one line it prints.
//!
//! Every sentence of a provider's resolution is written here, each with the
//! fixed sentence the daemon's log gives in its place (see
//! [`logged`](super::resolve::logged)). `NAME` is the provider plugin's
//! manifest name. The wire's sentence names the provider, and repeats the
//! sentence of its own secret, which can name what that secret's entry
//! points at; the log says only what became of "its entry's provider".

use std::time::Duration;

use smithagents_core::plugin::MissingCommand;
use smithagents_core::secrets::{ProviderInfo, SecretState};
use smithagents_plugin_host::{
    CommandRun, CommandRunError, CommandState, MissingReason, ProviderAnswer, SecretSource,
    Unresolved,
};
use smithagents_plugin_protocol::{CommandDecl, PluginId, SecretsCommand};

use super::resolve::{Outcome, ENTRY_NO_PROVIDER};
use super::{Inner, Plugin, SecretsService};
use crate::plugins::{missing_command, LoadedPlugin, Origin, PluginsView};

/// How long a provider's resolution waits for [`SecretsService::connect`]
/// before it answers that its provider is turned off: the daemon connects
/// right after the manager starts, and a daemon that failed between the two
/// must not leave a resolution waiting for ever.
pub(super) const CONNECT_WAIT: Duration = Duration::from_secs(10);

/// The sentence of a provider's own secret whose entry points at a
/// provider: fixed, so the log gives it as it is. A provider's first
/// credential comes from the machine, so a chain of pointers has one
/// provider in it at most, and nothing waits on itself.
pub(super) const OWN_SECRET: &str = "a provider's own secret cannot point at a provider";

/// What the daemon's log says when an entry's provider gave no value, in
/// place of the wire's sentence.
const LOG_TURNED_OFF: &str = "its entry's provider is turned off";
const LOG_NOT_INSTALLED: &str = "its entry's provider's command is not installed";
const LOG_NO_VERSION: &str = "its entry's provider's command's version could not be read";
const LOG_TOO_OLD: &str = "its entry's provider's command is too old";
const LOG_NOT_SET_UP: &str = "its entry's provider is not set up";
const LOG_NOTHING: &str = "its entry's provider has nothing at its reference";
const LOG_SIGNED_OUT: &str = "its entry's provider is not signed in";
const LOG_FAILED: &str = "its entry's provider failed";
const LOG_NO_STATUS: &str = "its entry's provider failed (no exit status)";
const LOG_NO_ANSWER: &str = "its entry's provider did not answer in time";
const LOG_TWO_LINES: &str = "its entry's provider printed more than one line";
const LOG_NOT_TEXT: &str = "its entry's provider printed something that is not text";
const LOG_NOT_STARTED: &str = "its entry's provider could not be started";
const LOG_LOST: &str = "its entry's provider's answer was lost";

/// A built-in plugin's secrets role, and the command that fills it.
pub(super) struct Provider {
    reference_label: String,
    reference_example: Option<String>,
    binding: SecretsCommand,
    /// The `[[commands]]` entry the binding names.
    command: CommandDecl,
}

impl Provider {
    /// The role of a built-in plugin that declares one, bound to one of its
    /// commands (which `Manifest::parse` makes sure of). None for an
    /// installed plugin: only a built-in plugin's commands run, so an
    /// installed plugin that declares the role is held and is no provider.
    pub(super) fn of(loaded: &LoadedPlugin) -> Option<Provider> {
        match loaded.origin {
            Origin::Builtin => {}
            Origin::Installed => return None,
        }
        let manifest = &loaded.manifest;
        let role = manifest.provides.secrets.as_ref()?;
        let binding = role.command.clone()?;
        let command = manifest
            .commands
            .iter()
            .find(|command| command.name == binding.name)?
            .clone();
        Some(Provider {
            reference_label: role.reference_label.clone(),
            reference_example: role.reference_example.clone(),
            binding,
            command,
        })
    }
}

/// Resolves `reference` with the provider `provider`, by this module's
/// rules and sentences. `reference` is a [`Pointer`](super::pointer::Pointer)'s,
/// so it passed the reference rule (when the file was read, or in the `PUT`
/// route): it reaches the command as the one argument `{reference}` stands
/// for. [`SecretsCommand::args_for`] checks the same rule again; a
/// reference it refused would run nothing, and be answered as the command
/// not started.
///
/// Waits for [`SecretsService::connect`], for at most [`CONNECT_WAIT`].
/// Runs the provider's command for the reference once at most, and nothing
/// when the provider cannot be reached (a command whose manifest sets a
/// `min_version` is first run without its secrets to read its version, as
/// every check of a command is). Its own secrets are resolved through the
/// service, as any plugin's are: the caller has made sure that none of them
/// points at a provider, so this goes one level deep. The caller remembers
/// the answer ([`Memory::remember`](super::resolve::Memory::remember)).
pub(crate) async fn resolve_reference(
    svc: &SecretsService,
    provider: &PluginId,
    reference: &str,
) -> Outcome {
    let inner = &*svc.inner;
    let Some((plugin, role)) = inner.provider(provider) else {
        return unknown(provider);
    };
    let name = plugin.name.as_str();
    // Made before anything runs, so a refused reference runs nothing: not
    // the version check, nor a command for the provider's own secrets.
    let Some(args) = role.binding.args_for(reference) else {
        return not_started(name);
    };
    let Some(view) = connected(inner).await else {
        return turned_off(name);
    };
    if !view.commands_usable(provider.as_ref()) {
        return turned_off(name);
    }
    let state = inner.finder.check(&role.command).await;
    if let Some(missing) = missing_command(&role.command, &state) {
        return needs(name, &missing, command_log(&state));
    }
    // In the map's order, stopping at the first that does not resolve, as
    // for any command the daemon runs for a plugin. The sentence is the
    // service's own for that secret, which has logged it.
    let secrets = match svc.command_env(provider, &role.command).await {
        Ok(secrets) => secrets,
        Err((_, Unresolved(sentence))) => {
            return Outcome::logged_as(
                SecretState::Unavailable,
                format!("{name} is not set up: {sentence}"),
                LOG_NOT_SET_UP,
            )
        }
    };
    // Its own secrets can take a while (a command of their own): a provider
    // turned off meanwhile runs nothing.
    if !view.commands_usable(provider.as_ref()) {
        return turned_off(name);
    }
    let run = CommandRun {
        args: &args,
        cwd: &inner.home,
        env: &[],
        timeout: Duration::from_secs(role.binding.timeout_secs.into()),
    };
    let answer = inner
        .finder
        .run_provider(&role.binding.name, run, &secrets)
        .await;
    answered(answer, name, role)
}

/// The provider as the overview lists it, from what runs nothing: turned
/// off (also before [`SecretsService::connect`]), its command not found,
/// or usable. Whether its own secrets resolve is not looked at.
pub(super) fn info(inner: &Inner, plugin: &Plugin, role: &Provider) -> ProviderInfo {
    let view = inner.view.borrow().clone();
    let message = if !view.is_some_and(|view| view.commands_usable(plugin.id.as_ref())) {
        Some(turned_off_sentence(&plugin.name))
    } else if inner.finder.find(&role.command.name).is_none() {
        not_installed(&plugin.name, role)
    } else {
        None
    };
    ProviderInfo {
        plugin_id: plugin.id.to_string(),
        name: plugin.name.clone(),
        usable: message.is_none(),
        message,
        reference_label: role.reference_label.clone(),
        reference_example: role.reference_example.clone(),
    }
}

/// A pointer at `provider`, which no loaded built-in plugin of that id is:
/// answered at once, and not remembered (nothing ran). The id is the file's
/// text, so the log does not repeat it.
pub(super) fn unknown(provider: &PluginId) -> Outcome {
    Outcome::logged_as(
        SecretState::Unavailable,
        format!("no plugin named {provider} provides secrets"),
        ENTRY_NO_PROVIDER,
    )
}

/// A provider's own secret whose entry points at a provider.
pub(super) fn own_secret() -> Outcome {
    Outcome::logged_as(SecretState::Failed, OWN_SECRET, OWN_SECRET)
}

/// The view the daemon connected, waiting for it for at most
/// [`CONNECT_WAIT`] on tokio's clock; none when it did not come.
async fn connected(inner: &Inner) -> Option<PluginsView> {
    let mut given = inner.view.subscribe();
    let waited = tokio::time::timeout(CONNECT_WAIT, given.wait_for(Option::is_some)).await;
    match waited {
        Ok(Ok(view)) => view.clone(),
        // The wait ran out; the service holds the sender, so it is never
        // closed while a resolution runs.
        Ok(Err(_)) | Err(_) => None,
    }
}

fn turned_off_sentence(name: &str) -> String {
    format!("{name} is turned off")
}

/// The provider named `name` cannot run its commands now.
pub(super) fn turned_off(name: &str) -> Outcome {
    Outcome::logged_as(
        SecretState::Unavailable,
        turned_off_sentence(name),
        LOG_TURNED_OFF,
    )
}

/// `NAME needs LABEL (COMMAND): REASON`, in the voice of a plugin's
/// `needs_setup`; the label and the reason are the manager's
/// ([`missing_command`]), so the two say the same.
fn needs_sentence(name: &str, missing: &MissingCommand) -> String {
    format!(
        "{name} needs {} ({}): {}",
        missing.label, missing.name, missing.reason
    )
}

fn needs(name: &str, missing: &MissingCommand, log: &'static str) -> Outcome {
    Outcome::logged_as(SecretState::Unavailable, needs_sentence(name, missing), log)
}

/// `NAME needs LABEL (COMMAND): not installed`. Always some: the manager
/// has a sentence for every command that is not ready.
fn not_installed(name: &str, role: &Provider) -> Option<String> {
    let state = CommandState::Missing {
        reason: MissingReason::NotFound,
    };
    missing_command(&role.command, &state).map(|missing| needs_sentence(name, &missing))
}

/// The log's sentence for a command that is not ready.
fn command_log(state: &CommandState) -> &'static str {
    match state {
        CommandState::Missing {
            reason: MissingReason::UnreadableVersion,
        } => LOG_NO_VERSION,
        CommandState::TooOld { .. } => LOG_TOO_OLD,
        CommandState::Missing {
            reason: MissingReason::NotFound,
        }
        | CommandState::Ready { .. } => LOG_NOT_INSTALLED,
    }
}

/// `NAME could not be started`.
fn not_started(name: &str) -> Outcome {
    Outcome::logged_as(
        SecretState::Failed,
        format!("{name} could not be started"),
        LOG_NOT_STARTED,
    )
}

fn nothing_at(name: &str) -> Outcome {
    Outcome::logged_as(
        SecretState::Empty,
        format!("{name} has nothing at its reference"),
        LOG_NOTHING,
    )
}

/// What the provider's run is: its answer, or the way it failed. Nothing it
/// printed reaches a sentence: [`ProviderAnswer`] and [`CommandRunError`]
/// carry an exit code at most.
fn answered(
    answer: Result<ProviderAnswer, CommandRunError>,
    name: &str,
    role: &Provider,
) -> Outcome {
    let failed = |sentence: String, log: &'static str| {
        Outcome::logged_as(SecretState::Failed, sentence, log)
    };
    let binding = &role.binding;
    match answer {
        Ok(ProviderAnswer::Value(secret)) => Outcome::Value(secret),
        Ok(ProviderAnswer::Nothing) => nothing_at(name),
        Ok(ProviderAnswer::MoreThanOneLine) | Err(CommandRunError::TooMuchOutput) => {
            failed(format!("{name} printed more than one line"), LOG_TWO_LINES)
        }
        Ok(ProviderAnswer::NotText) => failed(
            format!("{name} printed something that is not text"),
            LOG_NOT_TEXT,
        ),
        Err(CommandRunError::Failed { status: Some(code) })
            if binding.not_found_exit.contains(&code) =>
        {
            nothing_at(name)
        }
        Err(CommandRunError::Failed { status: Some(code) })
            if binding.signed_out_exit.contains(&code) =>
        {
            Outcome::logged_as(
                SecretState::SignedOut,
                format!("{name} is not signed in"),
                LOG_SIGNED_OUT,
            )
        }
        Err(CommandRunError::Failed { status: Some(code) }) => {
            failed(format!("{name} failed (exit status {code})"), LOG_FAILED)
        }
        Err(CommandRunError::Failed { status: None }) => {
            failed(format!("{name} failed (no exit status)"), LOG_NO_STATUS)
        }
        Err(CommandRunError::Timeout) => failed(
            format!("{name} did not answer within {} s", binding.timeout_secs),
            LOG_NO_ANSWER,
        ),
        Err(CommandRunError::NotStarted) => not_started(name),
        Err(CommandRunError::OutputLost) => failed(format!("{name}'s answer was lost"), LOG_LOST),
        // Found by the check just before the run, and gone since.
        Err(CommandRunError::NotFound) => match not_installed(name, role) {
            Some(sentence) => {
                Outcome::logged_as(SecretState::Unavailable, sentence, LOG_NOT_INSTALLED)
            }
            None => not_started(name),
        },
    }
}
