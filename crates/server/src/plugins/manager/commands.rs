//! The command-line programs a built-in plugin depends on: the check before a
//! run (or, for a plugin without resources, when its status is read), the
//! install the user asks for, and the secrets a command prints.
//!
//! Only built-in plugins' commands are honoured. An installed plugin that
//! declares commands never runs: running a program a third-party manifest names
//! needs an approval that does not exist yet. Every message here is made from
//! the manifest's command names and labels and fixed sentences, never from what
//! a command printed.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use smithagents_core::plugin::MissingCommand;
use smithagents_plugin_host::{
    CommandFinder, CommandSecrets, CommandState, MissingReason, SecretSource,
};
use smithagents_plugin_protocol::{CommandDecl, Manifest, SecretDecl};
use tokio::time::Instant;

use super::{clean_message, Inner, LoadedPlugin, Managed, ManagerError, Problem};
use crate::plugins::Origin;

/// How long a check of a plugin's commands is trusted before a run (or a status
/// read, for a plugin without resources) checks again. `sync_now`, enabling,
/// new settings and an install check at once.
const COMMAND_CHECK_TTL: Duration = Duration::from_secs(60);

/// The state of an installed plugin that declares commands.
pub(super) const UNAPPROVED: &str = "command-line programs need approval, which is not built yet";

/// What the last check of a plugin's commands found.
pub(super) struct CommandCheck {
    at: Instant,
    missing: Vec<MissingCommand>,
}

/// The last check of a plugin's commands, and which checks may still replace
/// it. Lives in the plugin's `Live`.
#[derive(Default)]
pub(super) struct CommandChecks {
    last: Option<CommandCheck>,
    /// Bumped whenever the last check is forgotten: a check that began
    /// before keeps its answer for its own run but does not store it.
    epoch: u64,
}

impl CommandChecks {
    /// `sync_now`, enabling, new settings and an install: the next run
    /// checks again, and checks already running do not store their result.
    pub(super) fn forget(&mut self) {
        self.epoch += 1;
        self.last = None;
    }
}

/// `secrets`, then, for each built-in plugin's `from_command` secret, the
/// command it names. An installed plugin's `from_command` is never registered.
pub(super) fn with_command_secrets(
    secrets: Arc<dyn SecretSource>,
    plugins: &[LoadedPlugin],
    finder: &CommandFinder,
) -> Arc<dyn SecretSource> {
    let mut wrapped = CommandSecrets::new(secrets, finder.clone());
    for plugin in plugins {
        match plugin.origin {
            Origin::Builtin => {}
            Origin::Installed => continue,
        }
        for decl in &plugin.manifest.secrets {
            if let Some(source) = &decl.from_command {
                wrapped.register(&plugin.manifest.id, &decl.key, source.clone());
            }
        }
    }
    Arc::new(wrapped)
}

/// The plugin's commands that cannot be used, from a check at most 60 s old.
pub(super) async fn missing_commands(inner: &Inner, plugin: &Managed) -> Vec<MissingCommand> {
    if plugin.manifest.commands.is_empty() {
        return Vec::new();
    }
    let cached = plugin
        .live()
        .command_checks
        .last
        .as_ref()
        .filter(|check| check.at.elapsed() < COMMAND_CHECK_TTL)
        .map(|check| check.missing.clone());
    match cached {
        Some(missing) => missing,
        None => check_now(inner, plugin).await,
    }
}

/// Checks every command of the plugin now and keeps the result, unless the
/// last check was forgotten while this one ran.
async fn check_now(inner: &Inner, plugin: &Managed) -> Vec<MissingCommand> {
    let epoch = plugin.live().command_checks.epoch;
    let mut missing = Vec::new();
    for decl in &plugin.manifest.commands {
        let state = inner.commands.check(decl).await;
        missing.extend(missing_command(decl, &state));
    }
    let mut live = plugin.live();
    if live.command_checks.epoch == epoch {
        live.command_checks.last = Some(CommandCheck {
            at: Instant::now(),
            missing: missing.clone(),
        });
    }
    missing
}

/// What the user is told about a command that cannot be used, with the
/// manifest's install hints. A version the command printed is not repeated.
fn missing_command(decl: &CommandDecl, state: &CommandState) -> Option<MissingCommand> {
    let reason = match state {
        CommandState::Ready { .. } => return None,
        CommandState::Missing {
            reason: MissingReason::NotFound,
        } => "not installed".to_string(),
        CommandState::Missing {
            reason: MissingReason::UnreadableVersion,
        } => "could not read its version".to_string(),
        CommandState::TooOld { .. } => match &decl.min_version {
            Some(min) => format!("older than the required version {min}"),
            None => "too old".to_string(),
        },
    };
    Some(MissingCommand {
        name: decl.name.clone(),
        label: clean_message(&decl.label),
        reason: clean_message(&reason),
        install_url: decl.install_url.clone(),
        install: decl.install.clone(),
    })
}

/// `needs <label> (<name>): <reason>` for each command.
pub(super) fn setup_message(commands: &[MissingCommand]) -> String {
    commands
        .iter()
        .map(|c| format!("needs {} ({}): {}", c.label, c.name, c.reason))
        .collect::<Vec<_>>()
        .join("; ")
}

/// An installed plugin's declared commands, without its install hints: the
/// daemon does not point the user at what a third-party manifest names.
pub(super) fn unapproved(manifest: &Manifest) -> Vec<MissingCommand> {
    manifest
        .commands
        .iter()
        .map(|decl| MissingCommand {
            name: decl.name.clone(),
            label: clean_message(&decl.label),
            reason: "needs approval".to_string(),
            install_url: None,
            install: Default::default(),
        })
        .collect()
}

/// Why the plugin needs auth: for each missing secret that `secrets.toml`
/// lists, that its entry has no value (the entry alone decides, so no command
/// was asked); for each one of a built-in plugin that a command provides,
/// `<command label> is not signed in` and the secret's help; for the others,
/// that no value is configured.
pub(super) fn auth_message(
    secrets: &dyn SecretSource,
    plugin: &Managed,
    missing: &[String],
) -> String {
    let mut parts = Vec::new();
    let mut unconfigured = Vec::new();
    for key in missing {
        if secrets.is_explicit(&plugin.manifest.id, key) {
            parts.push(format!("the secrets.toml entry for {key} has no value"));
            continue;
        }
        let decl = plugin.manifest.secrets.iter().find(|s| &s.key == key);
        match decl.and_then(|decl| Some((decl, secret_command(plugin, decl)?))) {
            Some((decl, command)) => parts.push(match &decl.help {
                Some(help) => format!("{} is not signed in. {help}", command.label),
                None => format!("{} is not signed in", command.label),
            }),
            None => unconfigured.push(key.as_str()),
        }
    }
    match unconfigured.as_slice() {
        [] => {}
        [key] => parts.push(format!("no value is configured for the secret {key}")),
        keys => parts.push(format!(
            "no value is configured for the secrets {}",
            keys.join(", ")
        )),
    }
    parts.join("; ")
}

/// The command a built-in plugin's secret comes from, if any.
fn secret_command<'a>(plugin: &'a Managed, decl: &SecretDecl) -> Option<&'a CommandDecl> {
    match plugin.origin {
        Origin::Builtin => {}
        Origin::Installed => return None,
    }
    let source = decl.from_command.as_ref()?;
    plugin
        .manifest
        .commands
        .iter()
        .find(|c| c.name == source.command)
}

/// Held while a command installs, and released however the install ends:
/// success, an error, a timeout or a panic. One install at a time in the
/// whole daemon, whatever the command: `mise use --global` edits one global
/// configuration file.
struct Installing<'a>(&'a AtomicBool);

impl<'a> Installing<'a> {
    /// `None` while another install runs.
    fn begin(busy: &'a AtomicBool) -> Option<Installing<'a>> {
        busy.compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .ok()
            .map(|_| Installing(busy))
    }
}

impl Drop for Installing<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

/// The declaration of the command `name` of a built-in plugin: the only
/// commands the daemon installs, checks on request or runs. `NotAllowed` for an
/// installed plugin, then `UnknownCommand` for a name it does not declare.
pub(super) fn builtin_command<'a>(
    plugin: &'a Managed,
    name: &str,
) -> Result<&'a CommandDecl, ManagerError> {
    match plugin.origin {
        Origin::Builtin => {}
        Origin::Installed => return Err(ManagerError::NotAllowed),
    }
    plugin
        .manifest
        .commands
        .iter()
        .find(|c| c.name == name)
        .ok_or(ManagerError::UnknownCommand)
}

/// Installs the built-in plugin's command `name`, then checks all its commands
/// again: when none is missing the plugin is renewed as by enabling (any
/// problem is looked at again and everything is due now); otherwise it
/// needs setup for what is still missing. A plugin without resources keeps
/// no problem: its status checks its commands when it is read, so the install
/// only forgets the last check.
pub(super) async fn install(
    inner: &Inner,
    plugin: &Managed,
    name: &str,
) -> Result<(), ManagerError> {
    let decl = builtin_command(plugin, name)?;
    let _installing =
        Installing::begin(&inner.installing).ok_or(ManagerError::InstallInProgress)?;
    tracing::info!(plugin = %plugin.id, command = %decl.name, "installing a command-line program with mise");
    if let Err(e) = inner.commands.install(decl).await {
        // The error carries an exit status at most, never mise's output.
        tracing::warn!(plugin = %plugin.id, command = %decl.name, "the command was not installed: {e}");
        return Err(ManagerError::Install(e));
    }
    // A check that began before the install must not store its answer.
    plugin.live().command_checks.forget();
    if plugin.manifest.resources.is_empty() {
        return Ok(());
    }
    let missing = check_now(inner, plugin).await;
    let renewed = {
        let mut live = plugin.live();
        if live.is_failed() {
            false
        } else if missing.is_empty() {
            live.reset(Instant::now(), inner.now());
            live.command_checks.last = Some(CommandCheck {
                at: Instant::now(),
                missing: Vec::new(),
            });
            true
        } else {
            live.problem = Some(Problem::NeedsSetup {
                message: clean_message(&setup_message(&missing)),
                commands: missing,
            });
            false
        }
    };
    if renewed {
        inner.persist_all(plugin).await;
    }
    inner.wake.notify_one();
    Ok(())
}
