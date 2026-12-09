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
use std::sync::Arc;
use std::time::Duration;

use chrono::{DateTime, Utc};
use smithagents_core::agent::AgentProgram;
use smithagents_core::plugin::{InstallItem, InstallPlan, MissingCommand, AGENT_COMMAND_LOOKED_UP};
use smithagents_plugin_host::{CommandState, InstallError, MissingReason};
use smithagents_plugin_protocol::{AgentCommand, CommandDecl, IsolationCommand, Manifest};
use tokio::sync::watch;
use tokio::time::Instant;

use super::{clean_message, CommandsChecked, Inner, Managed, ManagerError, Problem};
use crate::plugins::Origin;

/// How long a check of a plugin's commands is trusted before a run (or a status
/// read, for a plugin without resources) checks again. `sync_now`, enabling,
/// new settings and an install check at once.
const COMMAND_CHECK_TTL: Duration = Duration::from_secs(60);

/// The state of an installed plugin that declares commands.
pub(super) const UNAPPROVED: &str = "command-line programs need approval, which is not built yet";

/// What one check of a plugin's commands found.
pub(super) struct CommandCheck {
    /// When it ended, on the scheduling clock: its age is read from this.
    at: Instant,
    /// When it ended, on the manager's wall clock.
    checked_at: DateTime<Utc>,
    /// Each command's state, by its name, in the manifest's order.
    states: Vec<(String, CommandState)>,
    /// The commands that cannot be used.
    missing: Vec<MissingCommand>,
}

impl CommandCheck {
    /// The answer as the manager's callers read it.
    pub(super) fn answer(&self) -> CommandsChecked {
        CommandsChecked {
            checked_at: self.checked_at,
            states: self.states.clone(),
        }
    }
}

/// The answer of a check that runs, once it has one. Its sender is the
/// check's: closed with no answer, the check was dropped before it ended.
type Answer = watch::Receiver<Option<Arc<CommandCheck>>>;

/// The check of a plugin's commands that runs now.
struct RunningCheck {
    /// Tells this check from a later one.
    token: u64,
    answer: Answer,
}

/// The answer of the last check of a plugin's commands, and the check that
/// runs now, which every reader joins. Lives in the plugin's `Live`.
#[derive(Default)]
pub(super) struct CommandChecks {
    last: Option<Arc<CommandCheck>>,
    /// The one check that may store its answer. `None` once it ended, was
    /// dropped, or was forgotten.
    running: Option<RunningCheck>,
    /// The token of the next check.
    next_token: u64,
}

impl CommandChecks {
    /// `sync_now`, enabling, new settings and an install: the next reader
    /// checks again. A check that runs is let go of: the readers that
    /// joined it still get its answer, which is not stored.
    pub(super) fn forget(&mut self) {
        self.last = None;
        self.running = None;
    }

    /// The held answer, whatever its age.
    pub(super) fn held(&self) -> Option<&CommandCheck> {
        self.last.as_deref()
    }

    /// Holds `check` as the last answer again: for an install, whose renewal
    /// of the plugin forgets the answer of the check the install just ran.
    fn hold(&mut self, check: Arc<CommandCheck>) {
        self.last = Some(check);
    }

    /// Whether the check `token` is the one that runs: false once it ended
    /// or was forgotten.
    fn is_running(&self, token: u64) -> bool {
        self.running.as_ref().is_some_and(|r| r.token == token)
    }
}

/// The plugin's commands that cannot be used, from a check at most 60 s old.
pub(super) async fn missing_commands(inner: &Inner, plugin: &Managed) -> Vec<MissingCommand> {
    if plugin.manifest.commands().is_empty() {
        return Vec::new();
    }
    checked(inner, plugin, COMMAND_CHECK_TTL)
        .await
        .missing
        .clone()
}

/// The plugin's commands that cannot be used, by a check that may have begun
/// before this call: the check of the plugin that runs now, which it joins
/// and waits for, else a new one ([`checked`] with no held answer taken).
/// The answer is kept, unless the last check was forgotten meanwhile.
pub(super) async fn check_now(inner: &Inner, plugin: &Managed) -> Vec<MissingCommand> {
    checked(inner, plugin, Duration::ZERO).await.missing.clone()
}

/// What a reader of [`checked`] does next.
enum Turn<'a> {
    Join(Answer),
    Check(Checking<'a>),
}

/// The plugin's commands as a check of them found them. A reader decides
/// under the `Live` lock, each time it wakes, in this order: the held answer
/// when it is younger than `max_age`, take it; a check that runs, join it,
/// whatever its age; else become the one that checks. So one check of a
/// plugin runs at a time. A reader whose check was dropped before it
/// answered (its caller gave up, or the check panicked) decides again by the
/// same order: of several readers left alone one checks and the others join
/// it.
pub(super) async fn checked(
    inner: &Inner,
    plugin: &Managed,
    max_age: Duration,
) -> Arc<CommandCheck> {
    loop {
        let turn = {
            let mut live = plugin.live();
            let checks = &mut live.command_checks;
            if let Some(held) = &checks.last {
                if held.at.elapsed() < max_age {
                    return Arc::clone(held);
                }
            }
            match &checks.running {
                Some(running) => Turn::Join(running.answer.clone()),
                None => {
                    let (answer, joined) = watch::channel(None);
                    let token = checks.next_token;
                    checks.next_token += 1;
                    checks.running = Some(RunningCheck {
                        token,
                        answer: joined,
                    });
                    Turn::Check(Checking {
                        plugin,
                        token,
                        answer,
                    })
                }
            }
        };
        match turn {
            Turn::Check(checking) => return checking.run(inner).await,
            Turn::Join(mut answer) => {
                let found = answer
                    .wait_for(Option::is_some)
                    .await
                    .ok()
                    .and_then(|found| found.clone());
                if let Some(check) = found {
                    return check;
                }
                // Closed with no answer: its check let go of `running` as it
                // was dropped, so this reader decides again.
            }
        }
    }
}

/// The reader that checks. However it ends (its answer, its caller giving
/// up, a panic), it lets go of `running` if that is still its own, and its
/// sender closes: a reader that joined it and got no answer decides again.
struct Checking<'a> {
    plugin: &'a Managed,
    token: u64,
    answer: watch::Sender<Option<Arc<CommandCheck>>>,
}

impl Checking<'_> {
    /// Checks every command of the plugin ([`state_of`]); the command an
    /// agent provider's or an isolation provider's binding names is not
    /// missing when its version cannot be read ([`is_agent_command`],
    /// [`isolation_binding`]). An isolation provider's command is only looked
    /// up, never run: the sandbox service checks it, with the tool's own
    /// environment. The answer is stored unless the check was forgotten
    /// while it ran, and given to every reader that joined.
    async fn run(self, inner: &Inner) -> Arc<CommandCheck> {
        let plugin = self.plugin;
        let mut states = Vec::with_capacity(plugin.manifest.commands().len());
        let mut missing = Vec::new();
        for decl in plugin.manifest.commands() {
            note_lookup(inner, plugin, decl);
            let state = state_of(inner, &plugin.manifest, decl).await;
            let runs_anyway = matches!(state, CommandState::UnknownVersion { .. })
                && (is_agent_command(&plugin.manifest, decl)
                    || isolation_binding(&plugin.manifest, decl).is_some());
            if !runs_anyway {
                missing.extend(missing_command(decl, &state));
            }
            states.push((decl.name.clone(), state));
        }
        let check = Arc::new(CommandCheck {
            at: Instant::now(),
            checked_at: inner.now(),
            states,
            missing,
        });
        {
            let mut live = plugin.live();
            let checks = &mut live.command_checks;
            if checks.is_running(self.token) {
                checks.last = Some(Arc::clone(&check));
                checks.running = None;
            }
        }
        self.answer.send_replace(Some(Arc::clone(&check)));
        check
    }
}

impl Drop for Checking<'_> {
    fn drop(&mut self) {
        let mut live = self.plugin.live();
        if live.command_checks.is_running(self.token) {
            live.command_checks.running = None;
        }
    }
}

/// The manifest's `[provides.agent.command]` binding, when it names `decl`.
fn agent_binding<'a>(manifest: &'a Manifest, decl: &CommandDecl) -> Option<&'a AgentCommand> {
    manifest
        .provides()
        .agent
        .as_ref()
        .and_then(|role| role.command.as_ref())
        .filter(|binding| binding.command == decl.name)
}

/// The manifest's `[provides.isolation.command]` binding, when it names
/// `decl`.
fn isolation_binding<'a>(
    manifest: &'a Manifest,
    decl: &CommandDecl,
) -> Option<&'a IsolationCommand> {
    manifest
        .provides()
        .isolation
        .as_ref()
        .and_then(|role| role.command.as_ref())
        .filter(|binding| binding.command == decl.name)
}

/// The state of the command `decl` of `manifest`: found and its version read
/// ([`CommandFinder::check_with`](smithagents_plugin_host::CommandFinder::check_with)),
/// except a command an isolation binding names, which is never run here: it
/// is `UnknownVersion` with its path when the finder finds it, else missing.
/// The sandbox service runs it, with the tool's own environment (the
/// telemetry variables among it), which this check does not give it.
pub(super) async fn state_of(
    inner: &Inner,
    manifest: &Manifest,
    decl: &CommandDecl,
) -> CommandState {
    if isolation_binding(manifest, decl).is_none() {
        return inner
            .commands
            .check_with(decl, &check_env(manifest, decl))
            .await;
    }
    match inner.commands.find(&decl.name) {
        Some(path) => CommandState::UnknownVersion { path },
        None => CommandState::Missing {
            reason: MissingReason::NotFound,
        },
    }
}

/// The agent binding's `fixed_env` when the binding names `decl`, else
/// nothing: what a check, an install and a run of `decl` are all given.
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

/// Where the Codex provider's version check is told its folder is: a path
/// nothing can make, so the check writes nothing.
pub(super) const CODEX_CHECK_HOME: (&str, &str) = ("CODEX_HOME", "/dev/null/codex");

/// What the daemon sets when it CHECKS or installs `decl`: [`fixed_env`]'s
/// pairs, then [`CODEX_CHECK_HOME`] when the binding that names `decl` names
/// the adapter `codex`. Never given to a run of the program. The only
/// variables the manager passes to a check or an install.
pub(super) fn check_env<'a>(manifest: &'a Manifest, decl: &CommandDecl) -> Vec<(&'a str, &'a str)> {
    let mut env = fixed_env(manifest, decl);
    let codex = agent_binding(manifest, decl)
        .is_some_and(|binding| binding.adapter == AgentProgram::Codex.adapter());
    if codex {
        env.push(CODEX_CHECK_HOME);
    }
    env
}

/// Whether `decl` is the command an agent provider's binding names: a
/// version it cannot read is then no reason to set it up.
fn is_agent_command(manifest: &Manifest, decl: &CommandDecl) -> bool {
    agent_binding(manifest, decl).is_some()
}

/// Logs AGENT_COMMAND_LOOKED_UP at `info` with `plugin = <id>` (no path, no
/// flag's value) the first time in this run that `decl` is the plugin's
/// agent command ([`is_agent_command`]), no override names it and the finder
/// looks it up: a name the finder never looks up logs nothing, and is asked
/// before the once-flag is spent, so it never hides the first real look-up.
pub(super) fn note_lookup(inner: &Inner, plugin: &Managed, decl: &CommandDecl) {
    if is_agent_command(&plugin.manifest, decl)
        && inner.commands.overridden(&decl.name).is_none()
        && inner.commands.looks_up(&decl.name)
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
        .commands()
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
        .commands()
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
        .install_all(decl, &check_env(&plugin.manifest, decl), &inner.mise)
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
    inner.secrets.forget(plugin.manifest.id());
    if plugin.manifest.resources().is_empty() {
        return Ok(installed);
    }
    // As `check_now`: no held answer is taken, and the forgetting above let
    // go of any check that began before the install.
    let check = checked(inner, plugin, Duration::ZERO).await;
    let missing = check.missing.clone();
    let renewed = {
        let mut live = plugin.live();
        if missing.is_empty() {
            // The renewal forgets every answer; the one this install just
            // found is held again, so the run it makes due checks nothing.
            live.reset(Instant::now(), inner.now());
            live.command_checks.hold(check);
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plugins::embedded_plugins;

    #[test]
    fn a_check_is_given_the_fixed_env_and_only_codex_s_a_home_nothing_can_write() {
        let mut programs = Vec::new();
        for plugin in embedded_plugins() {
            let manifest = &plugin.manifest;
            let Some(binding) = manifest
                .provides()
                .agent
                .as_ref()
                .and_then(|role| role.command.as_ref())
            else {
                continue;
            };
            let decl = manifest
                .commands()
                .iter()
                .find(|c| c.name == binding.command)
                .expect("the binding's command is declared");
            let mut want = fixed_env(manifest, decl);
            if binding.adapter == "codex" {
                want.push(("CODEX_HOME", "/dev/null/codex"));
            }
            assert_eq!(check_env(manifest, decl), want, "{}", manifest.id());
            // Never part of what a run is given.
            assert!(
                !fixed_env(manifest, decl)
                    .iter()
                    .any(|(name, _)| *name == "CODEX_HOME"),
                "{}",
                manifest.id()
            );
            programs.push(binding.adapter.clone());
        }
        assert_eq!(programs, ["claude_code", "agy", "codex"]);
        // A command no binding names is given nothing.
        let feedback = &embedded_plugins()[0].manifest;
        for decl in feedback.commands() {
            assert!(check_env(feedback, decl).is_empty(), "{}", decl.name);
        }
    }

    #[test]
    fn no_built_in_manifest_holds_the_check_s_codex_home() {
        for text in [
            include_str!("../embedded/feedback.toml"),
            include_str!("../embedded/claude-code.toml"),
            include_str!("../embedded/agy.toml"),
            include_str!("../embedded/codex.toml"),
            include_str!("../embedded/strands-box.toml"),
            include_str!("../embedded/docker-sandboxes.toml"),
        ] {
            assert!(!text.contains(CODEX_CHECK_HOME.1), "{text}");
            assert!(!text.contains("/dev/null"), "{text}");
        }
    }
}
