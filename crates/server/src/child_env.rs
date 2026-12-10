//! What the processes the daemon starts (agents, git) inherit from it, and
//! what an agent's process is given and what the container engine's is; and
//! how one is stopped together with what it started.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::time::Duration;

use smithagents_core::agent::AgentProgram;
use smithagents_core::secrets::SignInRules;
use tokio::process::Command;

use crate::secrets::AgentEnv;

use crate::engine::container::NO_PROMPT_VAR;
use crate::git::{TOKEN_VAR, USER_VAR};
use crate::secrets::GitCredential;

/// Set last on every agent program's process: a program that is a mise shim
/// never installs. The plugin host's own pair, so the two cannot differ.
pub(crate) const NO_MISE_INSTALL_ON_RUN: (&str, &str) = smithagents_plugin_host::NO_AUTO_INSTALL;

/// The longest a process group that was asked to stop ([`GroupKiller::stop`])
/// gets before it is killed: enough for git to remove its lock files and for
/// an agent to stop what it started, short enough not to hold anything up.
pub(crate) const STOP_GRACE: Duration = Duration::from_secs(2);
/// How often [`GroupKiller::stop`] looks whether the leader has ended.
const STOP_POLL: Duration = Duration::from_millis(20);

/// The variables that hold plugin secrets: `SMITHAGENTS_SECRET_<PLUGIN>__<KEY>`.
const PLUGIN_SECRET_PREFIX: &[u8] = b"SMITHAGENTS_SECRET_";

/// Removes every `SMITHAGENTS_SECRET_*` variable from `cmd`'s environment,
/// both those the daemon inherited and any set on `cmd` itself: git never
/// needs a plugin's secret. Other `SMITHAGENTS_*` variables, such as
/// `SMITHAGENTS_HOME`, stay. (An agent's process is built by
/// [`set_agent_env`] instead.)
pub(crate) fn remove_plugin_secrets(cmd: &mut Command) -> &mut Command {
    let inherited = std::env::vars_os().map(|(name, _)| name);
    let set_here = cmd.as_std().get_envs().map(|(name, _)| name.to_owned());
    let names: Vec<_> = inherited
        .chain(set_here)
        .filter(|name| name.as_encoded_bytes().starts_with(PLUGIN_SECRET_PREFIX))
        .collect();
    for name in names {
        cmd.env_remove(name);
    }
    cmd
}

/// What an agent's process is given, from `snapshot` (the daemon's
/// environment, read once), in this order, the later winning:
///
/// 1. every variable of `snapshot`, but those that start with
///    `SMITHAGENTS_SECRET_` (an agent never needs a plugin's secret; the
///    daemon's other `SMITHAGENTS_*` variables, such as `SMITHAGENTS_HOME`,
///    stay), and, when `given` names one that `program`'s rule assigns, those
///    of that rule's `variables`: the sign-in `given` assigns is then the
///    only one the process has. The rule's `folder` stays unless named. A
///    variable that is another program's stays too (an agent may run
///    another program as a tool);
/// 2. each variable of `given`, set to its value, replacing an inherited
///    one of the same name, except one that `rules` give to another
///    program: another program's sign-in never reaches this one;
/// 3. `fixed`, the variables the daemon sets for this program (its
///    binding's), which win over `given`;
/// 4. [`NO_MISE_INSTALL_ON_RUN`], which wins over everything.
///
/// A program with no rule in `rules` assigns nothing and drops nothing of
/// its own. Names are compared byte for byte. A variable of `snapshot` that
/// is not UTF-8 is carried as it is. Each name comes once, sorted.
///
/// This is the one place that takes the text of a value of `given`
/// (`Secret::expose`); it goes only into what this returns.
pub(crate) fn agent_process_env(
    snapshot: impl IntoIterator<Item = (OsString, OsString)>,
    given: &AgentEnv,
    program: AgentProgram,
    rules: &SignInRules,
    fixed: &[(String, String)],
) -> Vec<(OsString, OsString)> {
    let own = rules.rule(program);
    let assigned = own.is_some_and(|rule| given.names().any(|name| rule.assigns(name)));
    let signs_in = |name: &OsString| {
        own.is_some_and(|rule| {
            rule.variables
                .iter()
                .any(|v| v.as_bytes() == name.as_encoded_bytes())
        })
    };
    let mut env: BTreeMap<OsString, OsString> = snapshot
        .into_iter()
        .filter(|(name, _)| {
            !name.as_encoded_bytes().starts_with(PLUGIN_SECRET_PREFIX)
                && !(assigned && signs_in(name))
        })
        .collect();
    env.extend(
        given
            .iter()
            .filter(|(name, _)| rules.program_of(name).is_none_or(|owner| owner == program))
            .map(|(name, value)| (OsString::from(name), OsString::from(value.expose()))),
    );
    env.extend(
        fixed
            .iter()
            .map(|(name, value)| (OsString::from(name), OsString::from(value))),
    );
    let (name, value) = NO_MISE_INSTALL_ON_RUN;
    env.insert(OsString::from(name), OsString::from(value));
    env.into_iter().collect()
}

/// Gives `cmd` an agent's environment: `env_clear`, then
/// [`agent_process_env`]`(std::env::vars_os(), given, program, rules, fixed)`,
/// one `env` per variable (see [`set_agent_env_from`]).
///
/// For any process of an agent program, a turn or not: the caller passes
/// that program, the rules of the programs and its binding's `fixed`
/// variables. Never put `cmd` in a log line or a message: its `Debug` shows
/// the values.
///
/// The sign-in check of Claude Code (`sign_ins::claude::run_auth_status`) is
/// its first caller that is not a turn; a harness builds with
/// [`set_agent_env_from`], so a test can hand it a snapshot.
pub(crate) fn set_agent_env<'c>(
    cmd: &'c mut Command,
    given: &AgentEnv,
    program: AgentProgram,
    rules: &SignInRules,
    fixed: &[(String, String)],
) -> &'c mut Command {
    set_agent_env_from(cmd, std::env::vars_os(), given, program, rules, fixed)
}

/// [`set_agent_env`] from `snapshot`, the daemon's environment as the
/// caller read it (once): `env_clear`, then [`agent_process_env`], one `env`
/// per variable. Nothing reaches the process that is not in that result: not
/// a variable the daemon sets after the snapshot, not one set on `cmd`
/// before.
pub(crate) fn set_agent_env_from<'c>(
    cmd: &'c mut Command,
    snapshot: impl IntoIterator<Item = (OsString, OsString)>,
    given: &AgentEnv,
    program: AgentProgram,
    rules: &SignInRules,
    fixed: &[(String, String)],
) -> &'c mut Command {
    cmd.env_clear();
    for (name, value) in agent_process_env(snapshot, given, program, rules, fixed) {
        cmd.env(name, value);
    }
    cmd
}

/// Clears `cmd`'s environment and gives it exactly `env`: a sandbox tool's
/// process inherits nothing of the daemon's, and gets only what its adapter
/// built. Never put `cmd` in a log line or a message: its `Debug` shows the
/// values.
pub(crate) fn set_sandbox_env(cmd: &mut Command, env: &[(OsString, OsString)]) {
    cmd.env_clear();
    cmd.envs(env.iter().cloned());
}

/// `snapshot`'s pairs whose name is in
/// [`BOX_ENV_ALLOWLIST`](crate::sandbox::routes::BOX_ENV_ALLOWLIST) (never a
/// secret, a socket or a cloud key), in the list's order. Names are compared
/// byte for byte; a name that comes twice keeps its last value.
pub(crate) fn box_process_env(snapshot: &[(OsString, OsString)]) -> Vec<(OsString, OsString)> {
    crate::sandbox::routes::BOX_ENV_ALLOWLIST
        .iter()
        .filter_map(|known| {
            snapshot
                .iter()
                .rev()
                .find(|(name, _)| name.as_encoded_bytes() == known.as_bytes())
        })
        .cloned()
        .collect()
}

/// The only variables the container engine's command is given, each when the
/// daemon has it, with the plugin host's `PLATFORM_ENV_ALLOWLIST`. No value
/// of a secret is among them: never a `DOCKER_PASSWORD`, a cloud key or a
/// `SMITHAGENTS_*` variable.
pub(crate) const ENGINE_ENV_ALLOWLIST: [&str; 13] = [
    "PATH",
    "HOME",
    "USER",
    "TMPDIR",
    "LANG",
    "XDG_CONFIG_HOME",
    "XDG_RUNTIME_DIR",
    "DOCKER_HOST",
    "DOCKER_CONTEXT",
    "DOCKER_CONFIG",
    "DOCKER_CERT_PATH",
    "DOCKER_TLS_VERIFY",
    "DOCKER_API_VERSION",
];

/// The variables of `snapshot` (the daemon's environment, read once) whose
/// names are in [`ENGINE_ENV_ALLOWLIST`] or the plugin host's
/// `PLATFORM_ENV_ALLOWLIST`. Names are compared byte for byte; each comes
/// once, sorted.
pub(crate) fn engine_process_env(
    snapshot: impl IntoIterator<Item = (OsString, OsString)>,
) -> BTreeMap<OsString, OsString> {
    let allowed = |name: &OsString| {
        ENGINE_ENV_ALLOWLIST
            .iter()
            .chain(smithagents_plugin_host::PLATFORM_ENV_ALLOWLIST)
            .any(|known| known.as_bytes() == name.as_encoded_bytes())
    };
    snapshot
        .into_iter()
        .filter(|(name, _)| allowed(name))
        .collect()
}

/// Gives `cmd` the container engine's environment: `env_clear`, then each
/// variable of [`engine_process_env`]`(snapshot)`. Nothing reaches the
/// process that is not in that result, not what was set on `cmd` before.
/// Never put `cmd` in a log line or a message: its `Debug` shows the values.
pub(crate) fn set_engine_env_from(
    cmd: &mut Command,
    snapshot: impl IntoIterator<Item = (OsString, OsString)>,
) -> &mut Command {
    cmd.env_clear();
    for (name, value) in engine_process_env(snapshot) {
        cmd.env(name, value);
    }
    cmd
}

/// [`set_engine_env_from`], then each of `values` set on `cmd`: the one way a
/// value reaches the container engine's command. The arguments name a value
/// (`-e NAME`); they never hold it.
pub(crate) fn set_engine_env_with(
    cmd: &mut Command,
    snapshot: &[(OsString, OsString)],
    values: &[(OsString, OsString)],
) {
    set_engine_env_from(cmd, snapshot.iter().cloned());
    cmd.envs(values.iter().cloned());
}

/// What a container's program is given: the names for `-e`, the values for
/// the engine command's environment (the arguments name a value, never hold
/// it). `Debug` prints the names only.
pub(crate) struct ContainerEnv {
    names: Vec<String>,
    values: Vec<(OsString, OsString)>,
}

impl ContainerEnv {
    /// The variables' names, each once, sorted ([`git_env`]'s are in its
    /// own order).
    pub(crate) fn names(&self) -> &[String] {
        &self.names
    }

    /// The variables, as `(name, value)`, in the order of [`Self::names`].
    pub(crate) fn values(&self) -> &[(OsString, OsString)] {
        &self.values
    }
}

impl std::fmt::Debug for ContainerEnv {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ContainerEnv")
            .field("names", &self.names)
            .finish_non_exhaustive()
    }
}

/// [`agent_process_env`] on an empty snapshot: the variables `given` holds
/// for `program` (never another program's), the binding's `fixed` variables
/// and [`NO_MISE_INSTALL_ON_RUN`]; nothing of the daemon's. The run line
/// gives `HOME` itself (`-e HOME=/home/agent`), so a `HOME` here is one the
/// owner chose, and the engine's collision check refuses it
/// ([`colliding_name`]).
///
/// This is the one caller of [`agent_process_env`] for a container, and so
/// the one place that takes the text of a value of `given` for it.
pub(crate) fn container_env(
    given: &AgentEnv,
    program: AgentProgram,
    rules: &SignInRules,
    fixed: &[(String, String)],
) -> ContainerEnv {
    // The program's folder variable names a path of this computer: never
    // handed in, whatever `given` or `fixed` hold.
    let folder = rules.rule(program).and_then(|rule| rule.folder.as_deref());
    let values: Vec<_> = agent_process_env(Vec::new(), given, program, rules, fixed)
        .into_iter()
        .filter(|(name, _)| folder.is_none_or(|f| name.as_encoded_bytes() != f.as_bytes()))
        .collect();
    let names = values
        .iter()
        .map(|(name, _)| name.to_string_lossy().into_owned())
        .collect();
    ContainerEnv { names, values }
}

/// A one-shot container's git variables, handed by name like any other
/// (`-e NAME`, the value on the engine command's environment):
/// `GIT_TERMINAL_PROMPT=0`, and with a credential `SMITHAGENTS_GIT_TOKEN`
/// and `SMITHAGENTS_GIT_USER`. The names are in that order, not sorted.
///
/// With [`container_env`], the one place that takes the text of a git token
/// for a process: a one-shot container's, or the daemon's own clone's.
pub(crate) fn git_env(credential: Option<&GitCredential>) -> ContainerEnv {
    let mut values = vec![(OsString::from(NO_PROMPT_VAR), OsString::from("0"))];
    if let Some(credential) = credential {
        values.push((
            OsString::from(TOKEN_VAR),
            OsString::from(credential.token.expose()),
        ));
        values.push((
            OsString::from(USER_VAR),
            OsString::from(credential.user.as_str()),
        ));
    }
    let names = values
        .iter()
        .map(|(name, _)| name.to_string_lossy().into_owned())
        .collect();
    ContainerEnv { names, values }
}

/// A name the engine's own command is given: one of [`ENGINE_ENV_ALLOWLIST`]
/// or the plugin host's `PLATFORM_ENV_ALLOWLIST`.
pub(crate) fn is_engine_name(name: &str) -> bool {
    ENGINE_ENV_ALLOWLIST
        .iter()
        .chain(smithagents_plugin_host::PLATFORM_ENV_ALLOWLIST)
        .any(|known| *known == name)
}

/// The first of `env`'s names, sorted, that is an engine's name.
pub(crate) fn colliding_name(env: &ContainerEnv) -> Option<&str> {
    env.names()
        .iter()
        .map(String::as_str)
        .find(|name| is_engine_name(name))
}

/// Whether `env` holds one of `program`'s sign-in variables
/// (`ProgramSignIn::variables`; its folder does not count). A program with
/// no rule needs none: true.
pub(crate) fn holds_sign_in(
    env: &ContainerEnv,
    program: AgentProgram,
    rules: &SignInRules,
) -> bool {
    rules.rule(program).is_none_or(|rule| {
        env.names()
            .iter()
            .any(|name| rule.variables.iter().any(|v| v == name))
    })
}

/// Kills the process group led by the process it names when dropped, unless
/// disarmed first. The process must have been started as the leader of a
/// group of its own (`process_group(0)`).
///
/// Declare it after the child it guards, so it is dropped first: the group
/// is then killed while its leader is not yet reaped and the id cannot have
/// been given to another process. For the same reason, disarm it once the
/// leader has been waited for.
pub(crate) struct GroupKiller(Option<u32>);

impl GroupKiller {
    /// A guard for the group led by the process with this id (`None`: the
    /// process is already gone, and nothing is killed).
    pub(crate) fn of(leader: Option<u32>) -> Self {
        Self(leader)
    }

    /// Leaves the group alone from here on.
    pub(crate) fn disarm(&mut self) {
        self.0 = None;
    }

    /// Asks the group to stop (SIGTERM), then waits until its leader has
    /// ended, for at most [`STOP_GRACE`]. The leader is looked at without
    /// being reaped, so the group's id stays its own. The guard stays armed:
    /// what is left when it is dropped is killed. Nothing happens once it
    /// is disarmed.
    pub(crate) async fn stop(&self) {
        self.stop_after(STOP_GRACE).await;
    }

    /// [`Self::stop`], waiting `grace` instead of [`STOP_GRACE`]: a sandbox
    /// tool has a grace of its own.
    pub(crate) async fn stop_after(&self, grace: Duration) {
        let Some(leader) = self.0 else {
            return;
        };
        signal_group(Some(leader), rustix::process::Signal::TERM);
        let deadline = tokio::time::Instant::now() + grace;
        while !has_ended(leader) && tokio::time::Instant::now() < deadline {
            tokio::time::sleep(STOP_POLL).await;
        }
    }

    /// Kills the group now, once.
    pub(crate) fn kill(&mut self) {
        kill_group(self.0.take());
    }
}

impl Drop for GroupKiller {
    fn drop(&mut self) {
        kill_group(self.0);
    }
}

/// Sends SIGKILL to every process of the group led by `leader`.
pub(crate) fn kill_group(leader: Option<u32>) {
    signal_group(leader, rustix::process::Signal::KILL);
}

/// Whether the child process with this id has ended, without reaping it.
/// One that cannot be looked at (not ours, or gone) counts as ended.
fn has_ended(leader: u32) -> bool {
    #[cfg(unix)]
    {
        use rustix::process::{waitid, Pid, WaitId, WaitIdOptions};
        let Some(pid) = i32::try_from(leader).ok().and_then(Pid::from_raw) else {
            return true;
        };
        let peek = WaitIdOptions::EXITED | WaitIdOptions::NOHANG | WaitIdOptions::NOWAIT;
        !matches!(waitid(WaitId::Pid(pid), peek), Ok(None))
    }
    #[cfg(not(unix))]
    {
        let _ = leader;
        true
    }
}

fn signal_group(leader: Option<u32>, signal: rustix::process::Signal) {
    #[cfg(unix)]
    if let Some(pid) = leader
        .and_then(|id| i32::try_from(id).ok())
        .and_then(rustix::process::Pid::from_raw)
    {
        // The group may be gone already.
        let _ = rustix::process::kill_process_group(pid, signal);
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::ffi::{OsStr, OsString};

    use smithagents_core::secrets::{
        ProgramSignIn, SignInRule, CLAUDE_CODE_SIGN_IN, CLAUDE_CODE_SIGN_IN_VARIABLES,
    };
    use smithagents_plugin_host::Secret;

    use super::*;
    use crate::secrets::AgentEnv;

    // Every value below is made up; `5ecret` marks the ones a leak would show.

    /// A daemon's environment, injected: never the test process's own.
    fn snapshot(vars: &[(&str, &str)]) -> Vec<(OsString, OsString)> {
        vars.iter()
            .map(|&(k, v)| (OsString::from(k), OsString::from(v)))
            .collect()
    }

    fn given(vars: &[(&str, &str)]) -> AgentEnv {
        AgentEnv::new(
            vars.iter()
                .map(|&(k, v)| (k.to_owned(), Secret::new(v)))
                .collect(),
        )
    }

    /// A set of rules of the test's own: `(program, variables, folder)`.
    fn rules(rules: &[(AgentProgram, &[&str], Option<&str>)]) -> SignInRules {
        SignInRules::new(
            rules
                .iter()
                .map(|&(program, variables, folder)| ProgramSignIn {
                    program,
                    variables: variables.iter().map(|v| (*v).to_owned()).collect(),
                    folder: folder.map(str::to_owned),
                })
                .collect(),
        )
        .expect("the test's rules share no name")
    }

    /// What the process of `program` is given, by name; a name given twice
    /// would fail.
    fn built_for(
        snapshot: Vec<(OsString, OsString)>,
        given: &AgentEnv,
        program: AgentProgram,
        rules: &SignInRules,
        fixed: &[(String, String)],
    ) -> HashMap<OsString, OsString> {
        let vars = agent_process_env(snapshot, given, program, rules, fixed);
        let count = vars.len();
        let env: HashMap<_, _> = vars.into_iter().collect();
        assert_eq!(env.len(), count, "a name is given once");
        env
    }

    /// [`built_for`] Claude Code, whose rule alone is `rule`, with nothing
    /// fixed.
    fn built(
        snapshot: Vec<(OsString, OsString)>,
        given: &AgentEnv,
        rule: &SignInRule,
    ) -> HashMap<OsString, OsString> {
        let rules = rules(&[(AgentProgram::ClaudeCode, rule.variables, rule.folder)]);
        built_for(snapshot, given, AgentProgram::ClaudeCode, &rules, &[])
    }

    fn three() -> SignInRules {
        rules(&[
            (
                AgentProgram::ClaudeCode,
                &["CLAUDE_CODE_OAUTH_TOKEN", "ANTHROPIC_API_KEY"],
                Some("CLAUDE_CONFIG_DIR"),
            ),
            (AgentProgram::Agy, &["GEMINI_API_KEY"], None),
            (
                AgentProgram::Codex,
                &["CODEX_API_KEY", "OPENAI_API_KEY"],
                Some("CODEX_HOME"),
            ),
        ])
    }

    #[test]
    fn each_program_s_assigned_sign_in_reaches_its_own_agents_only() {
        let daemon = snapshot(&[
            ("PATH", "/usr/bin"),
            ("OPENAI_API_KEY", "inherited-5ecret"),
            ("ANTHROPIC_API_KEY", "inherited-5ecret"),
        ]);
        let given = given(&[
            ("CLAUDE_CODE_OAUTH_TOKEN", "claude-5ecret"),
            ("CODEX_API_KEY", "codex-5ecret"),
            ("GH_TOKEN", "gh-5ecret"),
        ]);
        let claude = built_for(
            daemon.clone(),
            &given,
            AgentProgram::ClaudeCode,
            &three(),
            &[],
        );
        is(&claude, "CLAUDE_CODE_OAUTH_TOKEN", Some("claude-5ecret"));
        is(&claude, "CODEX_API_KEY", None); // another program's assigned variable
        is(&claude, "GH_TOKEN", Some("gh-5ecret"));
        is(&claude, "ANTHROPIC_API_KEY", None); // its own inherited sign-in, assigned away
        is(&claude, "OPENAI_API_KEY", Some("inherited-5ecret")); // another's inherited one stays
        let codex = built_for(daemon.clone(), &given, AgentProgram::Codex, &three(), &[]);
        is(&codex, "CODEX_API_KEY", Some("codex-5ecret"));
        is(&codex, "CLAUDE_CODE_OAUTH_TOKEN", None);
        is(&codex, "OPENAI_API_KEY", None); // its own, assigned away
        let agy = built_for(daemon, &given, AgentProgram::Agy, &three(), &[]);
        is(&agy, "CLAUDE_CODE_OAUTH_TOKEN", None);
        is(&agy, "CODEX_API_KEY", None);
        is(&agy, "GH_TOKEN", Some("gh-5ecret"));
    }

    /// A pin: it held on the code as it stood (the folder variable is in
    /// `ProgramSignIn::assigns`), and it is what an own-folder agent depends
    /// on: the sign-in service gives it the folder and nothing else.
    #[test]
    fn an_environment_that_names_only_the_folder_still_strips_the_programs_inherited_variables() {
        let daemon = snapshot(&[
            ("PATH", "/usr/bin"),
            ("ANTHROPIC_API_KEY", "inherited-5ecret"),
            ("CLAUDE_CODE_OAUTH_TOKEN", "inherited-tok"),
            ("OPENAI_API_KEY", "other-5ecret"),
        ]);
        let env = built_for(
            daemon,
            &given(&[("CLAUDE_CONFIG_DIR", "/path/to/home/claude-config")]),
            AgentProgram::ClaudeCode,
            &three(),
            &[],
        );
        is(
            &env,
            "CLAUDE_CONFIG_DIR",
            Some("/path/to/home/claude-config"),
        );
        is(&env, "ANTHROPIC_API_KEY", None);
        is(&env, "CLAUDE_CODE_OAUTH_TOKEN", None);
        // Another program's inherited variable is not Claude Code's to lose.
        is(&env, "OPENAI_API_KEY", Some("other-5ecret"));
    }

    #[test]
    fn the_daemon_s_own_variables_are_set_last() {
        let given = given(&[
            ("AGY_CLI_DISABLE_AUTO_UPDATE", "false"),
            ("MISE_NOT_FOUND_AUTO_INSTALL", "true"),
        ]);
        let fixed = [("AGY_CLI_DISABLE_AUTO_UPDATE".to_owned(), "true".to_owned())];
        let env = built_for(
            snapshot(&[("MISE_NOT_FOUND_AUTO_INSTALL", "true")]),
            &given,
            AgentProgram::Agy,
            &three(),
            &fixed,
        );
        // The binding's over [agent_env].
        is(&env, "AGY_CLI_DISABLE_AUTO_UPDATE", Some("true"));
        // Over everything: the snapshot, [agent_env] and the binding's.
        is(&env, "MISE_NOT_FOUND_AUTO_INSTALL", Some("false"));
        assert_eq!(
            NO_MISE_INSTALL_ON_RUN,
            ("MISE_NOT_FOUND_AUTO_INSTALL", "false")
        );
    }

    #[test]
    fn the_daemon_s_own_variable_wins_over_a_binding_s() {
        let fixed = [("MISE_NOT_FOUND_AUTO_INSTALL".to_owned(), "true".to_owned())];
        let env = built_for(
            snapshot(&[("MISE_NOT_FOUND_AUTO_INSTALL", "true")]),
            &given(&[]),
            AgentProgram::Agy,
            &three(),
            &fixed,
        );
        is(&env, "MISE_NOT_FOUND_AUTO_INSTALL", Some("false"));
    }

    /// Asserts a variable's value; a failure names the variable, never its value.
    #[track_caller]
    fn is(env: &HashMap<OsString, OsString>, name: &str, want: Option<&str>) {
        assert!(value(env, name) == want, "{name} is not what it should be");
    }

    fn value<'a>(env: &'a HashMap<OsString, OsString>, name: &str) -> Option<&'a str> {
        env.get(OsStr::new(name))
            .map(|v| v.to_str().expect("a test's values are UTF-8"))
    }

    const DAEMON: [(&str, &str); 13] = [
        ("PATH", "/usr/bin"),
        ("HOME", "/path/to/home"),
        ("SMITHAGENTS_HOME", "/path/to/sa"),
        ("SMITHAGENTS_SECRET_X__TOKEN", "plugin-5ecret"),
        // One variable of each group of Claude Code's sign-in rule: a
        // provider switch, credentials, the base address.
        ("CLAUDE_CODE_USE_BEDROCK", "1"),
        ("ANTHROPIC_API_KEY", "api-5ecret"),
        ("ANTHROPIC_BASE_URL", "https://gateway.invalid"),
        ("ANTHROPIC_AUTH_TOKEN", "auth-5ecret"),
        ("CLAUDE_CODE_OAUTH_TOKEN", "inherited-5ecret"),
        // Inherited on purpose.
        ("CLAUDE_CONFIG_DIR", "/path/to/cfg"),
        ("AWS_REGION", "eu-west-1"),
        ("CLOUD_ML_REGION", "europe-west1"),
        ("GH_TOKEN", "old"),
    ];

    #[test]
    fn an_assigned_sign_in_is_the_only_one_the_agent_has() {
        let rule = &CLAUDE_CODE_SIGN_IN;
        let env = built(
            snapshot(&DAEMON),
            &given(&[
                ("CLAUDE_CODE_OAUTH_TOKEN", "assigned-5ecret"),
                ("GH_TOKEN", "new-5ecret"),
            ]),
            rule,
        );
        is(&env, "CLAUDE_CODE_OAUTH_TOKEN", Some("assigned-5ecret"));
        is(&env, "GH_TOKEN", Some("new-5ecret"));
        for gone in [
            "CLAUDE_CODE_USE_BEDROCK",
            "ANTHROPIC_API_KEY",
            "ANTHROPIC_BASE_URL",
            "ANTHROPIC_AUTH_TOKEN",
            "SMITHAGENTS_SECRET_X__TOKEN",
        ] {
            is(&env, gone, None);
        }
        for kept in [
            "PATH",
            "HOME",
            "SMITHAGENTS_HOME",
            "CLAUDE_CONFIG_DIR",
            "AWS_REGION",
            "CLOUD_ML_REGION",
        ] {
            is(
                &env,
                kept,
                DAEMON.iter().find(|(k, _)| *k == kept).map(|(_, v)| *v),
            );
        }
        is(&env, NO_MISE_INSTALL_ON_RUN.0, Some("false"));
        assert_eq!(env.len(), 9, "nothing else");

        // No sign-in assigned: everything passes as it did, plugin secrets
        // aside.
        let env = built(
            snapshot(&DAEMON),
            &given(&[("GH_TOKEN", "new-5ecret")]),
            rule,
        );
        is(&env, "GH_TOKEN", Some("new-5ecret"));
        assert_eq!(value(&env, "CLAUDE_CODE_USE_BEDROCK"), Some("1"));
        assert_eq!(value(&env, "ANTHROPIC_API_KEY"), Some("api-5ecret"));
        assert_eq!(
            value(&env, "ANTHROPIC_BASE_URL"),
            Some("https://gateway.invalid")
        );
        assert_eq!(
            value(&env, "CLAUDE_CODE_OAUTH_TOKEN"),
            Some("inherited-5ecret")
        );
        assert_eq!(value(&env, "SMITHAGENTS_SECRET_X__TOKEN"), None);
        assert_eq!(
            env.len(),
            DAEMON.len(),
            "the plugin secret gone, mise's variable added"
        );

        // Named beside the sign-in, a variable of the rule is set again, to
        // the value given; the others of the rule stay gone.
        let env = built(
            snapshot(&DAEMON),
            &given(&[
                ("CLAUDE_CODE_OAUTH_TOKEN", "assigned-5ecret"),
                ("CLAUDE_CODE_USE_BEDROCK", "1"),
                ("ANTHROPIC_API_KEY", "named-api-5ecret"),
                ("ANTHROPIC_BASE_URL", "https://named.invalid"),
            ]),
            rule,
        );
        assert_eq!(
            value(&env, "CLAUDE_CODE_OAUTH_TOKEN"),
            Some("assigned-5ecret")
        );
        assert_eq!(value(&env, "CLAUDE_CODE_USE_BEDROCK"), Some("1"));
        assert_eq!(value(&env, "ANTHROPIC_API_KEY"), Some("named-api-5ecret"));
        assert_eq!(
            value(&env, "ANTHROPIC_BASE_URL"),
            Some("https://named.invalid")
        );
        assert_eq!(value(&env, "ANTHROPIC_AUTH_TOKEN"), None);

        // The folder alone assigns a sign-in too: then none of the rule's
        // variables is inherited, all of them in the daemon's environment.
        let mut every = snapshot(&DAEMON);
        every.extend(snapshot(
            &CLAUDE_CODE_SIGN_IN_VARIABLES.map(|name| (name, "inherited-5ecret")),
        ));
        let env = built(
            every,
            &given(&[("CLAUDE_CONFIG_DIR", "/path/to/given")]),
            rule,
        );
        for name in CLAUDE_CODE_SIGN_IN_VARIABLES {
            assert_eq!(value(&env, name), None, "{name}");
        }
        assert_eq!(value(&env, "CLAUDE_CONFIG_DIR"), Some("/path/to/given"));

        // Given nothing: the snapshot as `remove_plugin_secrets` left it.
        let env = built(snapshot(&DAEMON), &AgentEnv::default(), rule);
        let want: HashMap<_, _> = snapshot(&DAEMON)
            .into_iter()
            .filter(|(k, _)| k != "SMITHAGENTS_SECRET_X__TOKEN")
            .chain(snapshot(&[NO_MISE_INSTALL_ON_RUN]))
            .collect();
        assert_eq!(env, want);
    }

    #[test]
    fn the_rule_applied_is_the_one_handed_in() {
        // A test's own rules: the builder knows no agent program, so
        // Claude Code's variables are only another program's here.
        let with_folder = SignInRule {
            variables: &["A1_RULE_KEY"],
            folder: Some("A1_RULE_HOME"),
        };
        let mut daemon = snapshot(&DAEMON);
        daemon.extend(snapshot(&[
            ("A1_RULE_KEY", "inherited"),
            ("A1_RULE_HOME", "/path/to/old"),
        ]));
        let claude_codes = [
            ("CLAUDE_CODE_USE_BEDROCK", "1"),
            ("ANTHROPIC_API_KEY", "api-5ecret"),
            ("ANTHROPIC_BASE_URL", "https://gateway.invalid"),
            ("CLAUDE_CODE_OAUTH_TOKEN", "inherited-5ecret"),
        ];

        let env = built(
            daemon.clone(),
            &given(&[("A1_RULE_KEY", "given-5ecret")]),
            &with_folder,
        );
        assert_eq!(value(&env, "A1_RULE_KEY"), Some("given-5ecret"));
        // A folder that is not named stays the daemon's.
        assert_eq!(value(&env, "A1_RULE_HOME"), Some("/path/to/old"));
        for (name, inherited) in claude_codes {
            assert_eq!(value(&env, name), Some(inherited), "{name}");
        }

        let env = built(
            daemon.clone(),
            &given(&[("A1_RULE_HOME", "/path/to/new")]),
            &with_folder,
        );
        assert_eq!(value(&env, "A1_RULE_KEY"), None);
        assert_eq!(value(&env, "A1_RULE_HOME"), Some("/path/to/new"));

        // Two variables and no folder: naming one drops the other; naming
        // what is Claude Code's folder assigns this program nothing.
        let two = SignInRule {
            variables: &["A1_RULE_KEY", "A1_RULE_URL"],
            folder: None,
        };
        daemon.extend(snapshot(&[("A1_RULE_URL", "https://old.invalid")]));
        let env = built(
            daemon.clone(),
            &given(&[("A1_RULE_KEY", "given-5ecret")]),
            &two,
        );
        assert_eq!(value(&env, "A1_RULE_KEY"), Some("given-5ecret"));
        assert_eq!(value(&env, "A1_RULE_URL"), None);
        assert_eq!(value(&env, "A1_RULE_HOME"), Some("/path/to/old"));
        for (name, inherited) in claude_codes {
            assert_eq!(value(&env, name), Some(inherited), "{name}");
        }
        let env = built(
            daemon.clone(),
            &given(&[("CLAUDE_CONFIG_DIR", "/path/to/given")]),
            &two,
        );
        assert_eq!(value(&env, "A1_RULE_KEY"), Some("inherited"));
        assert_eq!(value(&env, "A1_RULE_URL"), Some("https://old.invalid"));
        assert_eq!(value(&env, "CLAUDE_CONFIG_DIR"), Some("/path/to/given"));
    }

    #[test]
    fn names_are_compared_exactly() {
        let rule = &CLAUDE_CODE_SIGN_IN;
        let mut daemon = snapshot(&DAEMON);
        daemon.extend(snapshot(&[
            ("anthropic_api_key", "lower-5ecret"),
            ("smithagents_secret_x__token", "lower-plugin-5ecret"),
            ("SMITHAGENTS_SECRET", "no-underscore"),
        ]));

        // Not one of the rule's names: no sign-in is assigned.
        let env = built(
            daemon.clone(),
            &given(&[("claude_code_oauth_token", "x")]),
            rule,
        );
        assert_eq!(value(&env, "ANTHROPIC_API_KEY"), Some("api-5ecret"));
        assert_eq!(
            value(&env, "CLAUDE_CODE_OAUTH_TOKEN"),
            Some("inherited-5ecret")
        );
        assert_eq!(value(&env, "claude_code_oauth_token"), Some("x"));

        // Assigned: only the rule's exact names go, and only the exact
        // plugin secret prefix.
        let env = built(
            daemon,
            &given(&[("CLAUDE_CODE_OAUTH_TOKEN", "assigned-5ecret")]),
            rule,
        );
        assert_eq!(value(&env, "ANTHROPIC_API_KEY"), None);
        assert_eq!(value(&env, "anthropic_api_key"), Some("lower-5ecret"));
        assert_eq!(value(&env, "SMITHAGENTS_SECRET_X__TOKEN"), None);
        assert_eq!(
            value(&env, "smithagents_secret_x__token"),
            Some("lower-plugin-5ecret")
        );
        assert_eq!(value(&env, "SMITHAGENTS_SECRET"), Some("no-underscore"));
    }

    #[cfg(unix)]
    #[test]
    fn a_variable_that_is_not_utf8_is_carried_as_it_is() {
        use std::os::unix::ffi::OsStringExt;

        let odd_value = OsString::from_vec(b"caf\xe9".to_vec());
        let odd_name = OsString::from_vec(b"A1_CAF\xc9".to_vec());
        let mut daemon = snapshot(&DAEMON);
        daemon.push((OsString::from("A1_LATIN1"), odd_value.clone()));
        daemon.push((odd_name.clone(), OsString::from("plain")));
        daemon.push((OsString::from("ANTHROPIC_PROFILE"), odd_value.clone()));

        for agent in [
            AgentEnv::default(),
            given(&[("CLAUDE_CODE_OAUTH_TOKEN", "a-5ecret")]),
        ] {
            let env = built(daemon.clone(), &agent, &CLAUDE_CODE_SIGN_IN);
            assert_eq!(env.get(OsStr::new("A1_LATIN1")), Some(&odd_value));
            assert_eq!(env.get(&odd_name), Some(&OsString::from("plain")));
        }
        // One of the rule's, dropped by its name whatever its value.
        let env = built(daemon.clone(), &AgentEnv::default(), &CLAUDE_CODE_SIGN_IN);
        assert_eq!(env.get(OsStr::new("ANTHROPIC_PROFILE")), Some(&odd_value));
        let assigned = given(&[("CLAUDE_CODE_OAUTH_TOKEN", "a-5ecret")]);
        let env = built(daemon, &assigned, &CLAUDE_CODE_SIGN_IN);
        assert_eq!(env.get(OsStr::new("ANTHROPIC_PROFILE")), None);
    }

    /// What `cmd` is spawned with beyond clearing: each name and its value,
    /// `None` for a removal.
    fn explicit(cmd: &Command) -> HashMap<&OsStr, Option<&OsStr>> {
        cmd.as_std().get_envs().collect()
    }

    #[test]
    fn the_command_is_given_exactly_what_is_built() {
        // A snapshot of the test's own: the process's environment is
        // neither read nor changed here.
        let daemon = snapshot(&[
            ("PATH", "/usr/bin"),
            ("SMITHAGENTS_HOME", "/path/to/sa"),
            ("SMITHAGENTS_SECRET_X__TOKEN", "plugin-5ecret"),
            ("ANTHROPIC_API_KEY", "api-5ecret"),
            ("A1_CHILD_ENV_ORDINARY", "ordinary"),
        ]);
        let mut cmd = Command::new("true");
        cmd.env("A1_CHILD_ENV_SET_BEFORE", "dropped")
            .env("SMITHAGENTS_SECRET_A1_CHILD_ENV__TOKEN", "plugin-5ecret");
        set_agent_env_from(
            &mut cmd,
            daemon,
            &given(&[("CLAUDE_CODE_OAUTH_TOKEN", "assigned-5ecret")]),
            AgentProgram::ClaudeCode,
            &rules(&[(
                AgentProgram::ClaudeCode,
                CLAUDE_CODE_SIGN_IN.variables,
                CLAUDE_CODE_SIGN_IN.folder,
            )]),
            &[],
        );
        // Exactly this, each with its value: no plugin secret, none of the
        // rule's variables but the one given, and nothing set before (the
        // environment is cleared, not edited by name).
        let want: HashMap<&OsStr, Option<&OsStr>> = [
            ("PATH", "/usr/bin"),
            ("SMITHAGENTS_HOME", "/path/to/sa"),
            ("A1_CHILD_ENV_ORDINARY", "ordinary"),
            ("CLAUDE_CODE_OAUTH_TOKEN", "assigned-5ecret"),
            NO_MISE_INSTALL_ON_RUN,
        ]
        .into_iter()
        .map(|(k, v)| (OsStr::new(k), Some(OsStr::new(v))))
        .collect();
        assert_eq!(explicit(&cmd), want);
    }

    #[test]
    fn the_engine_gets_the_allowed_names_only() {
        let built = engine_process_env(snapshot(&[
            ("PATH", "/usr/bin"),
            ("HOME", "/path/to/home"),
            ("LANG", "C.UTF-8"),
            ("DOCKER_HOST", "unix:///path/to/docker.sock"),
            ("DOCKER_CONTEXT", "example"),
            ("DOCKER_PASSWORD", "LEAK-1"),
            ("AWS_SECRET_ACCESS_KEY", "LEAK-2"),
            ("SMITHAGENTS_SECRET_VAULT__TOKEN", "LEAK-3"),
            ("SMITHAGENTS_NO_ENGINE_LOOKUP", "1"),
            ("SMITHAGENTS_NO_SANDBOX_LOOKUP", "1"),
            ("SMITHAGENTS_HOME", "/path/to/home/.smithagents"),
            ("CONTAINER_HOST", "x"),
            ("XDG_DATA_HOME", "/x"),
            ("LC_ALL", "C"),
            ("GH_TOKEN", "LEAK-4"),
        ]));
        let names: Vec<&str> = built.keys().map(|k| k.to_str().unwrap()).collect();
        assert_eq!(
            names,
            ["DOCKER_CONTEXT", "DOCKER_HOST", "HOME", "LANG", "PATH"]
        );
        assert_eq!(
            built[OsStr::new("DOCKER_HOST")],
            OsStr::new("unix:///path/to/docker.sock")
        );
        let platform = engine_process_env(
            smithagents_plugin_host::PLATFORM_ENV_ALLOWLIST
                .iter()
                .map(|n| (OsString::from(n), OsString::from("v"))),
        );
        assert_eq!(
            platform.len(),
            smithagents_plugin_host::PLATFORM_ENV_ALLOWLIST.len()
        );
        assert!(ENGINE_ENV_ALLOWLIST
            .iter()
            .chain(smithagents_plugin_host::PLATFORM_ENV_ALLOWLIST)
            .all(|n| !n.starts_with("SMITHAGENTS_")));
        assert!(engine_process_env(Vec::new()).is_empty());
    }

    #[test]
    fn the_engine_s_command_is_given_exactly_what_is_built() {
        let mut cmd = Command::new("docker");
        cmd.env("SMITHAGENTS_SECRET_X__Y", "LEAK-5");
        set_engine_env_from(
            &mut cmd,
            snapshot(&[("PATH", "/usr/bin"), ("DOCKER_PASSWORD", "LEAK-6")]),
        );
        let given = explicit(&cmd);
        assert_eq!(given.len(), 1, "{given:?}");
        assert_eq!(
            given.get(OsStr::new("PATH")),
            Some(&Some(OsStr::new("/usr/bin")))
        );
        assert!(cmd
            .as_std()
            .get_envs()
            .all(|(_, v)| v.is_none_or(|v| !v.to_string_lossy().contains("LEAK"))));
    }

    #[test]
    fn the_engine_s_command_gets_its_values_and_nothing_else() {
        let snap = snapshot(&[
            ("PATH", "/usr/bin"),
            ("DOCKER_HOST", "unix:///run/docker.sock"),
            ("AWS_SECRET_ACCESS_KEY", "LEAK-7"),
            ("SMITHAGENTS_SECRET_X__Y", "LEAK-8"),
        ]);
        let mut cmd = Command::new("docker");
        cmd.env("BEFORE", "LEAK-9");
        set_engine_env_with(&mut cmd, &snap, &[("SA_VALUE".into(), "v-1".into())]);
        let given = explicit(&cmd);
        assert_eq!(given.len(), 3, "{given:?}");
        assert_eq!(
            given.get(OsStr::new("PATH")),
            Some(&Some(OsStr::new("/usr/bin")))
        );
        assert!(given.contains_key(OsStr::new("DOCKER_HOST")));
        assert_eq!(
            given.get(OsStr::new("SA_VALUE")),
            Some(&Some(OsStr::new("v-1")))
        );
    }

    #[test]
    fn set_agent_env_starts_from_the_daemon_s_environment() {
        // The one test that goes through `std::env::vars_os()`. It changes
        // nothing and looks only at the names it chose: `PATH`, which cargo
        // runs every test with, and its own.
        let mut cmd = Command::new("true");
        cmd.env("A1_CHILD_ENV_SET_BEFORE", "dropped");
        set_agent_env(
            &mut cmd,
            &given(&[("A1_CHILD_ENV_GIVEN", "given-5ecret")]),
            AgentProgram::ClaudeCode,
            &SignInRules::default(),
            &[],
        );
        let envs = explicit(&cmd);
        assert!(
            envs.contains_key(OsStr::new("PATH")),
            "the daemon's PATH is not inherited"
        );
        assert_eq!(
            envs.get(OsStr::new("A1_CHILD_ENV_GIVEN")),
            Some(&Some(OsStr::new("given-5ecret")))
        );
        assert!(!envs.contains_key(OsStr::new("A1_CHILD_ENV_SET_BEFORE")));
        assert!(
            envs.values().all(Option::is_some),
            "nothing is removed by name"
        );
    }

    #[test]
    fn only_plugin_secret_variables_are_removed() {
        let mut cmd = Command::new("true");
        cmd.env("SMITHAGENTS_SECRET_SET__HERE", "x")
            .env("SMITHAGENTS_HOME", "/home")
            .env("OTHER", "y");
        remove_plugin_secrets(&mut cmd);
        let envs: HashMap<_, _> = cmd.as_std().get_envs().collect();
        let val = |k: &str| envs.get(OsStr::new(k)).copied();
        assert_eq!(val("SMITHAGENTS_SECRET_SET__HERE"), Some(None));
        assert_eq!(val("SMITHAGENTS_HOME"), Some(Some(OsStr::new("/home"))));
        assert_eq!(val("OTHER"), Some(Some(OsStr::new("y"))));
    }

    #[test]
    fn a_container_gets_its_program_s_variables_and_nothing_of_the_daemon_s() {
        let env = container_env(
            &given(&[
                ("CLAUDE_CODE_OAUTH_TOKEN", "t-1"),
                ("GEMINI_API_KEY", "g-1"),
                ("SA_PLAIN", "p-1"),
            ]),
            AgentProgram::ClaudeCode,
            &three(),
            &[("FIXED_ONE".into(), "1".into())],
        );
        // agent_process_env gives each name once, sorted (a BTreeMap), the mise pair among them.
        assert_eq!(
            env.names(),
            [
                "CLAUDE_CODE_OAUTH_TOKEN",
                "FIXED_ONE",
                "MISE_NOT_FOUND_AUTO_INSTALL",
                "SA_PLAIN"
            ]
        );
        assert!(env
            .values()
            .contains(&("CLAUDE_CODE_OAUTH_TOKEN".into(), "t-1".into())));
        assert!(!env
            .names()
            .iter()
            .any(|n| n == "HOME" || n == "PATH" || n == "GEMINI_API_KEY"));
        assert!(!format!("{env:?}").contains("t-1"));
    }

    #[test]
    fn a_container_never_gets_the_program_s_folder_of_this_machine() {
        let env = container_env(
            &given(&[
                ("CLAUDE_CONFIG_DIR", "/path/to/folder"),
                ("CLAUDE_CODE_OAUTH_TOKEN", "t-1"),
            ]),
            AgentProgram::ClaudeCode,
            &three(),
            &[("CLAUDE_CONFIG_DIR".into(), "/fixed/folder".into())],
        );
        assert!(env.names().iter().any(|n| n == "CLAUDE_CODE_OAUTH_TOKEN"));
        assert!(!env.names().iter().any(|n| n == "CLAUDE_CONFIG_DIR"));
        assert!(!env
            .values()
            .iter()
            .any(|(name, _)| name == "CLAUDE_CONFIG_DIR"));
        assert!(holds_sign_in(&env, AgentProgram::ClaudeCode, &three()));
    }

    #[test]
    fn an_engine_s_name_collides_and_a_sign_in_needs_a_variable() {
        assert!(
            is_engine_name("DOCKER_HOST")
                && is_engine_name("TMPDIR")
                && !is_engine_name("CLAUDE_CODE_OAUTH_TOKEN")
        );
        let env = container_env(
            &given(&[("DOCKER_HOST", "x"), ("LANG", "C")]),
            AgentProgram::ClaudeCode,
            &three(),
            &[],
        );
        assert_eq!(colliding_name(&env), Some("DOCKER_HOST"));
        assert!(!holds_sign_in(&env, AgentProgram::ClaudeCode, &three()));
        let token = container_env(
            &given(&[("CLAUDE_CODE_OAUTH_TOKEN", "t")]),
            AgentProgram::ClaudeCode,
            &three(),
            &[],
        );
        assert!(
            holds_sign_in(&token, AgentProgram::ClaudeCode, &three())
                && colliding_name(&token).is_none()
        );
        let folder = container_env(
            &given(&[("CLAUDE_CONFIG_DIR", "/path/to/folder")]),
            AgentProgram::ClaudeCode,
            &three(),
            &[],
        );
        assert!(!holds_sign_in(&folder, AgentProgram::ClaudeCode, &three()));
    }

    #[test]
    fn a_one_shot_container_gets_git_s_variables_by_name_and_the_credential_with_them() {
        use crate::secrets::GitCredential;
        // No credential: git is told never to ask for one.
        let bare = git_env(None);
        assert_eq!(bare.names(), ["GIT_TERMINAL_PROMPT"]);
        assert_eq!(
            bare.values(),
            [(OsString::from("GIT_TERMINAL_PROMPT"), OsString::from("0"))]
        );
        // With one: the token and its user follow, in this order.
        let credential = GitCredential {
            user: "octo-bot".into(),
            host: "github.com".into(),
            token: Secret::new("5ecret-push-token"),
        };
        let with = git_env(Some(&credential));
        assert_eq!(
            with.names(),
            [
                "GIT_TERMINAL_PROMPT",
                "SMITHAGENTS_GIT_TOKEN",
                "SMITHAGENTS_GIT_USER"
            ]
        );
        assert_eq!(
            with.values(),
            [
                (OsString::from("GIT_TERMINAL_PROMPT"), OsString::from("0")),
                (
                    OsString::from("SMITHAGENTS_GIT_TOKEN"),
                    OsString::from("5ecret-push-token")
                ),
                (
                    OsString::from("SMITHAGENTS_GIT_USER"),
                    OsString::from("octo-bot")
                ),
            ]
        );
        // The names are not the engine's own, so nothing collides.
        assert_eq!(colliding_name(&with), None);
        assert!(!format!("{with:?}").contains("5ecret"));
    }

    #[test]
    fn a_sandbox_tool_gets_exactly_its_given_environment() {
        let mut cmd = Command::new("box");
        cmd.env("BEFORE", "5ecret-before");
        set_sandbox_env(
            &mut cmd,
            &[
                (OsString::from("PATH"), OsString::from("/usr/bin")),
                (OsString::from("ONLY"), OsString::from("1")),
            ],
        );
        let given = explicit(&cmd);
        assert_eq!(given.len(), 2, "{given:?}");
        assert_eq!(
            given.get(OsStr::new("PATH")),
            Some(&Some(OsStr::new("/usr/bin")))
        );
        assert_eq!(given.get(OsStr::new("ONLY")), Some(&Some(OsStr::new("1"))));
        assert!(
            !given.contains_key(OsStr::new("BEFORE")),
            "what was set before is dropped"
        );
    }

    #[test]
    fn box_is_given_the_allowlist_in_its_order_and_nothing_else() {
        let kept = box_process_env(&snapshot(&[
            ("USER", "someone"),
            ("SSH_AUTH_SOCK", "/path/to/agent.sock"),
            ("PATH", "/usr/bin"),
            ("AWS_SECRET_ACCESS_KEY", "5ecret-aws"),
            ("HOME", "/path/to/person"),
            ("PATH", "/usr/local/bin"),
        ]));
        assert_eq!(
            kept,
            snapshot(&[("PATH", "/usr/local/bin"), ("USER", "someone")])
        );
    }
}
