//! A secret's value, the source the host asks for one, a `secrets.toml`
//! command's run, and the one way the host runs a program. A plugin names a
//! secret; only the host sees its value. The daemon's secrets service decides
//! where each value comes from: this crate reads no `secrets.toml`.

use std::collections::{BTreeMap, HashMap};
use std::ffi::OsString;
use std::fmt;
use std::process::{ExitStatus, Stdio};
use std::time::Duration;

use async_trait::async_trait;
use smithagents_plugin_protocol::PluginId;
use tokio::io::AsyncReadExt;

use crate::commands::{run_error, CommandRunError};

/// How long a command that prints a secret, or its own version, may run.
pub(crate) const COMMAND_TIMEOUT: Duration = Duration::from_secs(10);

/// A secret value. Its `Debug` output is `Secret(..)`; it has no `Display` and no `Serialize`.
#[derive(Clone)]
pub struct Secret(String);

impl Secret {
    pub fn new(value: impl Into<String>) -> Secret {
        Secret(value.into())
    }

    /// The value itself, for building a request header. Never log it.
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Secret(..)")
    }
}

/// Why a source could not resolve a secret. No variant carries a secret
/// value, a command's output or path, or a system error's text; nothing in
/// this crate or the daemon makes one (the daemon's service never fails a
/// `get`), so only a source of a test's own does.
#[derive(Debug, thiserror::Error)]
pub enum SecretError {
    /// `name` is the variable's name, never its value.
    #[error("environment variable {name} is not valid UTF-8")]
    NotUnicode { name: String },
}

/// Why a secret has no value: one sentence for a person, naming no value and
/// quoting nothing a command printed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unresolved(pub String);

/// [`SecretSource::resolve`]'s sentence when nothing provides the secret.
pub const NOTHING_CONFIGURED: &str = "nothing is configured for it";
/// [`SecretSource::resolve`]'s sentence when its source failed: the error
/// itself is logged.
pub const NOT_RESOLVED: &str = "it could not be resolved";

/// Resolves a plugin's secret by key.
#[async_trait]
pub trait SecretSource: Send + Sync {
    /// `Ok(None)` when nothing provides the secret.
    async fn get(&self, plugin: &PluginId, key: &str) -> Result<Option<Secret>, SecretError>;

    /// The value, or why there is none. By default from [`Self::get`]: no
    /// value is [`NOTHING_CONFIGURED`]; an error is logged (plugin, key and
    /// the error) and is [`NOT_RESOLVED`]. The daemon's secrets service
    /// gives its own sentences and never reaches this default.
    async fn resolve(&self, plugin: &PluginId, key: &str) -> Result<Secret, Unresolved> {
        match self.get(plugin, key).await {
            Ok(Some(secret)) => Ok(secret),
            Ok(None) => Err(Unresolved(NOTHING_CONFIGURED.to_string())),
            Err(e) => {
                tracing::warn!(plugin = %plugin, key = %key, error = %e, "cannot resolve a plugin secret");
                Err(Unresolved(NOT_RESOLVED.to_string()))
            }
        }
    }

    /// Drops the values this source remembers for `plugin`, so the next
    /// `get` resolves them again (after a fresh sign-in, say). Sources that
    /// remember nothing do nothing.
    fn forget(&self, _plugin: &PluginId) {}
}

/// Fixed secrets keyed by `(plugin id, key)`. For tests.
pub struct StaticSecrets(pub HashMap<(String, String), String>);

#[async_trait]
impl SecretSource for StaticSecrets {
    async fn get(&self, plugin: &PluginId, key: &str) -> Result<Option<Secret>, SecretError> {
        let found = self.0.get(&(plugin.to_string(), key.to_string()));
        Ok(found.map(|v| Secret(v.clone())))
    }
}

/// A `secrets.toml` command pointer: `argv[0]` (a path, or a name the system
/// looks up in the daemon's `PATH`) with the rest as its arguments, run as
/// every command the host runs is (no shell, stdin closed, stderr discarded,
/// no `SMITHAGENTS_*` variable), for at most 10 s. No directory is
/// set for it: it runs in the daemon's own working directory, the one the
/// daemon was started in (a plugin's own command runs from `/`). The first
/// line it printed, trimmed, as a secret; `None` when it printed nothing. An
/// empty `argv` is `NotStarted`.
///
/// Nothing here logs the program or its arguments: they are the file's text,
/// and an argument may be a pasted token.
pub async fn secret_from_argv(argv: &[String]) -> Result<Option<Secret>, CommandRunError> {
    let Some((program, args)) = argv.split_first() else {
        return Err(CommandRunError::NotStarted);
    };
    let mut cmd = tokio::process::Command::new(program);
    cmd.args(args);
    match run_command(cmd, &[], COMMAND_TIMEOUT, Stdout::FirstLine).await {
        Ok(line) => Ok(line.map(Secret)),
        Err(e) => Err(run_error(e, None)),
    }
}

/// The most of a command's output the host reads.
const MAX_OUTPUT_BYTES: u64 = 64 * 1024;

/// What [`run_command`] does with the command's standard output.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Stdout {
    /// Returns the first line, trimmed; `None` when it is empty. More than
    /// 64 KiB of output is an error.
    FirstLine,
    /// Never reads it.
    Discard,
}

/// Why a command the host ran did not succeed. Never carries its output.
#[derive(Debug)]
pub(crate) enum RunError {
    /// It could not be started: nothing ran.
    Spawn(std::io::Error),
    /// It started, but its output could not be read or its end could not be
    /// awaited: what it did before that is not known.
    Lost(std::io::Error),
    Timeout,
    /// It printed more than 64 KiB.
    TooMuchOutput,
    Status(ExitStatus),
}

/// The one way the host runs a program: `cmd` as given (a program and its
/// arguments, never through a shell), stdin closed, stderr discarded, and
/// with the environment [`set_command_env`] builds: one snapshot of the
/// daemon's, then `own`, without any `SMITHAGENTS_*` variable (plugin secrets
/// among them). It runs in a process group of its own; when `timeout` passes
/// on tokio's clock, or its output is too long, the whole group is killed, so
/// nothing it started is left behind.
///
/// The command then holds the program's whole environment, values included,
/// so a command built here must never be formatted (`{:?}`) or logged. What a
/// caller set on `cmd`'s environment itself (`env`, `env_remove`,
/// `env_clear`) is not honoured: a variable the program needs is given in
/// `own`.
pub(crate) async fn run_command(
    mut cmd: tokio::process::Command,
    own: &[(&str, &str)],
    timeout: Duration,
    stdout: Stdout,
) -> Result<Option<String>, RunError> {
    set_command_env(&mut cmd, own);
    cmd.stdin(Stdio::null())
        .stdout(match stdout {
            Stdout::FirstLine => Stdio::piped(),
            Stdout::Discard => Stdio::null(),
        })
        .stderr(Stdio::null())
        .kill_on_drop(true);
    #[cfg(unix)]
    cmd.process_group(0);
    let mut child = cmd.spawn().map_err(RunError::Spawn)?;
    // The group's id: the child's pid, which stays reserved until the child
    // is reaped, and nothing below reaps it before the group is killed.
    let group = child.id();
    let run = async {
        let mut out = Vec::new();
        if let Some(pipe) = child.stdout.take() {
            pipe.take(MAX_OUTPUT_BYTES + 1)
                .read_to_end(&mut out)
                .await
                .map_err(RunError::Lost)?;
            if out.len() as u64 > MAX_OUTPUT_BYTES {
                return Err(RunError::TooMuchOutput);
            }
        }
        let status = child.wait().await.map_err(RunError::Lost)?;
        Ok((status, out))
    };
    let (status, out) = match tokio::time::timeout(timeout, run).await {
        Ok(Ok(done)) => done,
        Ok(Err(e)) => {
            kill_group(group);
            return Err(e);
        }
        Err(_) => {
            kill_group(group);
            return Err(RunError::Timeout);
        }
    };
    if !status.success() {
        return Err(RunError::Status(status));
    }
    Ok(match stdout {
        Stdout::FirstLine => {
            let text = String::from_utf8_lossy(&out);
            let first = text.lines().next().unwrap_or("").trim();
            (!first.is_empty()).then(|| first.to_string())
        }
        Stdout::Discard => None,
    })
}

/// Clears `cmd`'s environment, then sets every variable of one snapshot of the
/// daemon's environment (`std::env::vars_os()`, read once) whose name does not
/// start with `SMITHAGENTS_`, then each of `own` (what the daemon's code sets for
/// this command, which wins; a `SMITHAGENTS_*` name in it is left out).
///
/// The child is spawned with exactly that: nothing it would otherwise
/// inherit, so a variable the daemon sets after the snapshot, a plugin secret
/// say, cannot reach it. What was set on `cmd`'s environment before is
/// dropped with the rest.
pub(crate) fn set_command_env(cmd: &mut tokio::process::Command, own: &[(&str, &str)]) {
    let mut env: BTreeMap<OsString, OsString> = std::env::vars_os().collect();
    env.extend(
        own.iter()
            .map(|&(name, value)| (OsString::from(name), OsString::from(value))),
    );
    env.retain(|name, _| !name.as_encoded_bytes().starts_with(b"SMITHAGENTS_"));
    cmd.env_clear().envs(env);
}

/// Kills the process group led by `leader`. It may be gone already.
#[cfg(unix)]
fn kill_group(leader: Option<u32>) {
    use rustix::process::{kill_process_group, Pid, Signal};
    let Some(pid) = leader
        .and_then(|id| i32::try_from(id).ok())
        .and_then(Pid::from_raw)
    else {
        return;
    };
    if let Err(e) = kill_process_group(pid, Signal::KILL) {
        tracing::debug!("cannot kill a command's process group: {e}");
    }
}

/// Without process groups only the command itself is killed, when the child
/// is dropped.
#[cfg(not(unix))]
fn kill_group(_leader: Option<u32>) {}

#[cfg(test)]
mod tests {
    use super::*;

    // A command once got the environment it inherited when it was spawned,
    // less the `SMITHAGENTS_*` names found earlier: a secret set in between
    // reached it.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_variable_set_after_the_snapshot_does_not_reach_the_command() {
        let mut cmd = tokio::process::Command::new("/usr/bin/env");
        // Set on the command itself, not given in `own`: dropped.
        cmd.env("SET_ON_THE_COMMAND_K5", "dropped");
        set_command_env(
            &mut cmd,
            &[
                ("GIVEN_TO_THE_COMMAND_K5", "given"),
                ("SMITHAGENTS_GIVEN_K5", "given-5ecret"),
                // Given only to this command, so no other test sees it.
                ("HOME", "/k5-given-home"),
            ],
        );
        // Names no other test uses, set only for this test's length.
        std::env::set_var("SMITHAGENTS_SECRET_LATE_PLUG__TOKEN", "late-5ecret");
        std::env::set_var("SET_AFTER_THE_SNAPSHOT_K5", "late");

        let out = cmd.output().await;
        std::env::remove_var("SMITHAGENTS_SECRET_LATE_PLUG__TOKEN");
        std::env::remove_var("SET_AFTER_THE_SNAPSHOT_K5");

        let out = out.unwrap();
        // The status only: the output is the test process's environment,
        // values included.
        assert!(out.status.success(), "{:?}", out.status);
        let text = String::from_utf8(out.stdout).unwrap();
        let names: Vec<&str> = text
            .lines()
            .filter_map(|line| line.split_once('=').map(|(name, _)| name))
            .collect();
        assert!(names.contains(&"PATH"), "{names:?}");
        assert!(names.contains(&"GIVEN_TO_THE_COMMAND_K5"), "{names:?}");
        for late in [
            "SMITHAGENTS_SECRET_LATE_PLUG__TOKEN",
            "SET_AFTER_THE_SNAPSHOT_K5",
        ] {
            assert!(!names.contains(&late), "{late} reached the command");
        }
        assert!(!names.contains(&"SMITHAGENTS_GIVEN_K5"), "{names:?}");
        assert!(!names.contains(&"SET_ON_THE_COMMAND_K5"), "{names:?}");
        // What `own` gives wins over the snapshot.
        let homes: Vec<&str> = text.lines().filter(|l| l.starts_with("HOME=")).collect();
        assert_eq!(homes, ["HOME=/k5-given-home"]);
    }
}
