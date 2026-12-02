//! The command-line programs a built-in plugin depends on: the check before a
//! run (or, for a plugin without resources, when its status is read) and the
//! install the user asks for. A secret a plugin's own command prints is the
//! secrets service's to run ([`crate::secrets`]).
//!
//! Only built-in plugins' commands are honoured. An installed plugin that
//! declares commands never runs: running a program a third-party manifest names
//! needs an approval that does not exist yet. Every message here is made from
//! the manifest's command names and labels and fixed sentences, never from what
//! a command printed.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use smithagents_core::plugin::{InstallItem, InstallPlan, MissingCommand, AGENT_COMMAND_LOOKED_UP};
use smithagents_plugin_host::{CommandState, InstallError, MissingReason};
use smithagents_plugin_protocol::{AgentCommand, CommandDecl, Manifest};
use tokio::time::Instant;

use super::{clean_message, Inner, Managed, ManagerError, Problem};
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
/// last check was forgotten while this one ran. Each is checked with its
/// [`fixed_env`]; the command an agent provider's binding names is not
/// missing when its version cannot be read ([`is_agent_command`]).
pub(super) async fn check_now(inner: &Inner, plugin: &Managed) -> Vec<MissingCommand> {
    let epoch = plugin.live().command_checks.epoch;
    let mut missing = Vec::new();
    for decl in &plugin.manifest.commands {
        note_lookup(inner, plugin, decl);
        let state = inner
            .commands
            .check_with(decl, &fixed_env(&plugin.manifest, decl))
            .await;
        if matches!(state, CommandState::UnknownVersion { .. })
            && is_agent_command(&plugin.manifest, decl)
        {
            continue;
        }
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

/// The manifest's `[provides.agent.command]` binding, when it names `decl`.
fn agent_binding<'a>(manifest: &'a Manifest, decl: &CommandDecl) -> Option<&'a AgentCommand> {
    manifest
        .provides
        .agent
        .as_ref()
        .and_then(|role| role.command.as_ref())
        .filter(|binding| binding.command == decl.name)
}

/// What the daemon sets when it checks or installs `decl`: the agent
/// binding's `fixed_env` when the binding names `decl`, else nothing. The
/// only variables the manager passes to a check or an install:
/// [`Manifest::parse`] has checked each name and value, and none comes from
/// the daemon's own environment or its secrets.
pub(super) fn fixed_env<'a>(manifest: &'a Manifest, decl: &CommandDecl) -> Vec<(&'a str, &'a str)> {
    agent_binding(manifest, decl)
        .map(|binding| {
            binding
                .fixed_env
                .iter()
                .map(|(name, value)| (name.as_str(), value.as_str()))
                .collect()
        })
        .unwrap_or_default()
}

/// Whether `decl` is the command an agent provider's binding names: a
/// version it cannot read is then no reason to set it up.
fn is_agent_command(manifest: &Manifest, decl: &CommandDecl) -> bool {
    agent_binding(manifest, decl).is_some()
}

/// Logs AGENT_COMMAND_LOOKED_UP at `info` with `plugin = <id>` (no path, no
/// flag's value) the first time in this run that `decl` is the plugin's
/// agent command ([`is_agent_command`]) and no override names it.
pub(super) fn note_lookup(inner: &Inner, plugin: &Managed, decl: &CommandDecl) {
    if is_agent_command(&plugin.manifest, decl)
        && inner.commands.overridden(&decl.name).is_none()
        && !plugin.looked_up.swap(true, Ordering::SeqCst)
    {
        tracing::info!(plugin = %plugin.id, "{AGENT_COMMAND_LOOKED_UP}");
    }
}

/// What the user is told about a command that cannot be used, with the
/// manifest's install hints. A version the command printed is not repeated.
pub(crate) fn missing_command(decl: &CommandDecl, state: &CommandState) -> Option<MissingCommand> {
    let reason = match state {
        CommandState::Ready { .. } => return None,
        CommandState::Missing {
            reason: MissingReason::NotFound,
        } => "not installed".to_string(),
        CommandState::UnknownVersion { .. } => "could not read its version".to_string(),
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

/// `NotAllowed` unless the plugin is built in: only a built-in plugin's
/// commands are installed, checked on request or run. The one rule for it,
/// for [`builtin_command`] and the secrets service's view alike.
pub(super) fn builtin(plugin: &Managed) -> Result<(), ManagerError> {
    match plugin.origin {
        Origin::Builtin => Ok(()),
        Origin::Installed => Err(ManagerError::NotAllowed),
    }
}

/// The declaration of the command `name` of a built-in plugin: the only
/// commands the daemon installs, checks on request or runs. `NotAllowed` for an
/// installed plugin ([`builtin`]), then `UnknownCommand` for a name it does not
/// declare.
pub(super) fn builtin_command<'a>(
    plugin: &'a Managed,
    name: &str,
) -> Result<&'a CommandDecl, ManagerError> {
    builtin(plugin)?;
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
/// only forgets the last check. Answers what the install installed, in order
/// (mise, Node.js, the command), each item's name cleaned as a label is.
pub(super) async fn install(
    inner: &Inner,
    plugin: &Managed,
    name: &str,
) -> Result<Vec<InstallItem>, ManagerError> {
    let decl = builtin_command(plugin, name)?;
    let _installing =
        Installing::begin(&inner.installing).ok_or(ManagerError::InstallInProgress)?;
    tracing::info!(plugin = %plugin.id, command = %decl.name, "an install of a command-line program was asked for");
    note_lookup(inner, plugin, decl);
    // Whether the command now runs is the plugin's status, not this list.
    let installed = match inner
        .commands
        .install_all(decl, &fixed_env(&plugin.manifest, decl), &inner.mise)
        .await
    {
        Ok(done) => cleaned(done.installed),
        Err(e) => {
            let e = refusal(inner, e);
            // The error carries an exit status at most, never mise's output.
            tracing::warn!(plugin = %plugin.id, command = %decl.name, "the command was not installed: {e}");
            return Err(e);
        }
    };
    // A check that began before the install must not store its answer.
    plugin.live().command_checks.forget();
    // Nor may a secrets provider's "not installed", remembered for its
    // references: a provider has no resources, and returns just below.
    inner.secrets.forget(&plugin.manifest.id);
    if plugin.manifest.resources.is_empty() {
        return Ok(installed);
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
    Ok(installed)
}

/// What the finder's refusal of an install, or of its plan, is to the
/// manager's caller.
fn refusal(inner: &Inner, e: InstallError) -> ManagerError {
    match e {
        // A finder that never looks mise up is the daemon's under
        // SMITHAGENTS_NO_MISE_INSTALL=1: the answer says so, not that this
        // kind of machine has no mise.
        InstallError::MiseMissing { .. } if !inner.commands.looks_up("mise") => {
            ManagerError::MiseTakenAway
        }
        e => ManagerError::Install(e),
    }
}

/// What installing the built-in plugin's command `name` would install now
/// ([`smithagents_plugin_host::CommandFinder::install_plan`]), refused as
/// [`install`] is before it installs anything. Takes no install lock, so
/// during an install it answers what the lookups see then; logs nothing.
/// Each item's name is cleaned as a label is.
pub(super) async fn plan(
    inner: &Inner,
    plugin: &Managed,
    name: &str,
) -> Result<InstallPlan, ManagerError> {
    let decl = builtin_command(plugin, name)?;
    let items = inner
        .commands
        .install_plan(decl, &inner.mise)
        .await
        .map_err(|e| refusal(inner, e))?;
    let will_install = cleaned(items);
    Ok(InstallPlan { will_install })
}

/// `items`, each name cleaned as a label is: what an install answers and
/// what its plan says, alike.
fn cleaned(items: Vec<InstallItem>) -> Vec<InstallItem> {
    items
        .into_iter()
        .map(|item| InstallItem {
            name: clean_message(&item.name),
            ..item
        })
        .collect()
}
