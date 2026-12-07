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
use smithagents_plugin_protocol::{CommandDecl, PluginId};
use tokio::io::AsyncReadExt;

use crate::commands::{run_error, CommandRunError, ProviderAnswer};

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

    /// The variables `decl` (a command of `plugin`) names in its `env`, each
    /// with its secret, in the map's order (by variable name); or, for the
    /// first that does not resolve, its key (the manifest's own `[[secrets]]`
    /// key, as `env` names it) and [`Self::resolve`]'s sentence, apart: a
    /// caller can then say which secret failed without repeating the
    /// sentence, which may name what the secret points at. Each is resolved
    /// through [`Self::resolve`], one after the other, and none after the
    /// first that does not resolve: a provider behind a later one is not run
    /// for nothing. A command without `env` asks for nothing.
    async fn command_env(
        &self,
        plugin: &PluginId,
        decl: &CommandDecl,
    ) -> Result<Vec<(String, Secret)>, (String, Unresolved)> {
        let mut vars = Vec::with_capacity(decl.env.len());
        for (name, key) in &decl.env {
            match self.resolve(plugin, key).await {
                Ok(secret) => vars.push((name.clone(), secret)),
                Err(unresolved) => return Err((key.clone(), unresolved)),
            }
        }
        Ok(vars)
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
    match run_command(
        cmd,
        &[],
        &[],
        PROVIDER_ENV_ALLOWLIST,
        COMMAND_TIMEOUT,
        FirstLine,
        MiseInstalls::Never,
    )
    .await
    {
        Ok(line) => Ok(line.map(Secret)),
        Err(e) => Err(run_error(e, None)),
    }
}

/// The most of a command's output the host reads.
const MAX_OUTPUT_BYTES: u64 = 64 * 1024;

/// What [`run_command`] does with the command's standard output, and the
/// answer it makes of it. More output than [`Self::MAX_BYTES`] (64 KiB
/// unless a mode says otherwise) is [`RunError::TooMuchOutput`] in every
/// mode that reads it.
pub(crate) trait Stdout {
    type Answer;
    /// Whether the output is read; when it is not, it goes to `/dev/null`.
    const READ: bool;
    /// The most of the output read: 64 KiB unless a mode says otherwise.
    const MAX_BYTES: u64 = MAX_OUTPUT_BYTES;
    /// The answer from what the command printed (at most
    /// [`Self::MAX_BYTES`]; nothing when the output is not read).
    fn answer(printed: Vec<u8>) -> Self::Answer;
    /// The judgement of a command that ended with `status` having printed
    /// `printed`: unless a mode says otherwise, [`Self::answer`] when it
    /// exited 0, and [`RunError::Status`] for any other end.
    fn ended(status: ExitStatus, printed: Vec<u8>) -> Result<Self::Answer, RunError> {
        if status.success() {
            Ok(Self::answer(printed))
        } else {
            Err(RunError::Status(status))
        }
    }
}

/// The first line, trimmed; `None` when it is empty. Bytes that are not
/// UTF-8 are replaced.
pub(crate) struct FirstLine;

impl Stdout for FirstLine {
    type Answer = Option<String>;
    const READ: bool = true;

    fn answer(printed: Vec<u8>) -> Option<String> {
        let text = String::from_utf8_lossy(&printed);
        let first = text.lines().next().unwrap_or("").trim();
        (!first.is_empty()).then(|| first.to_string())
    }
}

/// A secrets provider's answer: the output whole, judged by lines (see
/// [`ProviderAnswer`]). The value goes into a [`Secret`] and nowhere else;
/// what it is made from is dropped with this call.
pub(crate) struct OneLine;

impl Stdout for OneLine {
    type Answer = ProviderAnswer;
    const READ: bool = true;

    fn answer(printed: Vec<u8>) -> ProviderAnswer {
        let Ok(text) = String::from_utf8(printed) else {
            return ProviderAnswer::NotText;
        };
        if text.contains('\0') {
            return ProviderAnswer::NotText;
        }
        let mut lines = text
            .split('\n')
            .map(|line| line.trim_matches(|c: char| c.is_ascii_whitespace()))
            .filter(|line| !line.is_empty());
        match (lines.next(), lines.next()) {
            (None, _) => ProviderAnswer::Nothing,
            (Some(value), None) => ProviderAnswer::Value(Secret::new(value)),
            (Some(_), Some(_)) => ProviderAnswer::MoreThanOneLine,
        }
    }
}

/// Never reads it.
pub(crate) struct Discard;

impl Stdout for Discard {
    type Answer = ();
    const READ: bool = false;

    fn answer(_: Vec<u8>) {}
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
    /// It printed more than its mode reads ([`Stdout::MAX_BYTES`]).
    TooMuchOutput {
        limit: u64,
    },
    Status(ExitStatus),
}

/// The one way the host runs a program: `cmd` as given (a program and its
/// arguments, never through a shell), stdin `/dev/null`, stderr discarded
/// (never read), stdout read as `stdout` says, and with the environment
/// [`set_command_env`] builds: one snapshot of the daemon's, then `declared`,
/// then `own`, without any `SMITHAGENTS_*` variable (plugin secrets among
/// them). It runs in a process group of its own; when `timeout` passes on
/// tokio's clock, or its output passes the mode's bound
/// ([`Stdout::MAX_BYTES`], 64 KiB unless the mode says otherwise), the
/// whole group is killed, so nothing it started is left behind. At most the
/// bound and one byte of output are read: a command that prints more is
/// stopped there, whatever its `timeout`, and what was read is dropped. How
/// it ended is judged by the mode ([`Stdout::ended`]: by default, only an
/// exit 0 is an answer).
///
/// A run dropped before the program was reaped (its caller gone, or the
/// daemon's async runtime shut down under it) kills the whole group too,
/// where `kill_on_drop` alone would kill only the program itself.
///
/// It stays in the daemon's session, so it keeps the daemon's controlling
/// terminal when the daemon has one (leaving the session needs `setsid` in
/// the child, which only `unsafe` code or an unstable `std` call can ask for).
/// A daemon the app starts has none: a program that opens `/dev/tty` to
/// prompt fails at once. Under a terminal, its group is not the terminal's
/// foreground group, so reading from it stops the program until `timeout`
/// kills its group.
///
/// The command then holds the program's whole environment, values included,
/// so a command built here must never be formatted (`{:?}`) or logged; it is
/// dropped once the program is started. What a caller set on `cmd`'s
/// environment itself (`env`, `env_remove`, `env_clear`) is not honoured: a
/// variable the program needs is given in `declared` or `own`.
///
/// `mise` says whether the program may let mise install what it finds
/// missing ([`set_command_env`]): only an install's own `mise use`, which a
/// person asked for, is [`MiseInstalls::Asked`].
pub(crate) async fn run_command<S: Stdout>(
    mut cmd: tokio::process::Command,
    declared: &[(String, Secret)],
    own: &[(&str, &str)],
    extra_allowlist: &[&str],
    timeout: Duration,
    _stdout: S,
    mise: MiseInstalls,
) -> Result<S::Answer, RunError> {
    set_command_env(&mut cmd, declared, own, extra_allowlist, mise);
    cmd.stdin(Stdio::null())
        .stdout(if S::READ {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stderr(Stdio::null())
        .kill_on_drop(true);
    #[cfg(unix)]
    cmd.process_group(0);
    let mut child = cmd.spawn().map_err(RunError::Spawn)?;
    drop(cmd);
    // The group's id: the child's pid, which stays reserved until the child
    // is reaped, and nothing below reaps it before the group is killed.
    let group = child.id();
    // Declared after the child, so that a run dropped half way kills the
    // group before the child is dropped and its id can be given again.
    let mut unreaped = KillGroupOnDrop(group);
    let run = async {
        let mut out = Vec::new();
        if let Some(pipe) = child.stdout.take() {
            pipe.take(S::MAX_BYTES + 1)
                .read_to_end(&mut out)
                .await
                .map_err(RunError::Lost)?;
            if out.len() as u64 > S::MAX_BYTES {
                return Err(RunError::TooMuchOutput {
                    limit: S::MAX_BYTES,
                });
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
    // Reaped: what it left in its group is no longer this run's to stop.
    unreaped.0 = None;
    S::ended(status, out)
}

/// Maximum bytes of stderr captured from `mise use` for failure diagnostics.
const MAX_STDERR_BYTES: usize = 8 * 1024;

async fn drain_stdout(mut pipe: tokio::process::ChildStdout) -> std::io::Result<()> {
    tokio::io::copy(&mut pipe, &mut tokio::io::sink()).await?;
    Ok(())
}

async fn read_stderr_tail(
    mut pipe: tokio::process::ChildStderr,
    cap: usize,
) -> std::io::Result<Vec<u8>> {
    let mut buf = [0u8; 4096];
    let mut tail: Vec<u8> = Vec::new();
    loop {
        let n = pipe.read(&mut buf).await?;
        if n == 0 {
            break;
        }
        let chunk = &buf[..n];
        if chunk.len() >= cap {
            tail.clear();
            tail.extend_from_slice(&chunk[chunk.len() - cap..]);
        } else {
            let overflow = (tail.len() + chunk.len()).saturating_sub(cap);
            if overflow > 0 {
                tail.drain(..overflow);
            }
            tail.extend_from_slice(chunk);
        }
    }
    Ok(tail)
}

/// Runs `mise use` draining stdout (discarded) and a bounded stderr tail
/// (`MAX_STDERR_BYTES`) concurrently to avoid pipe deadlocks.
pub(crate) async fn run_mise_use(
    mut cmd: tokio::process::Command,
    own: &[(&str, &str)],
    timeout: Duration,
) -> Result<(), (RunError, Vec<u8>)> {
    set_command_env(&mut cmd, &[], own, &[], MiseInstalls::Asked);
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    #[cfg(unix)]
    cmd.process_group(0);
    let mut child = cmd.spawn().map_err(|e| (RunError::Spawn(e), Vec::new()))?;
    drop(cmd);
    let group = child.id();
    let mut unreaped = KillGroupOnDrop(group);
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    let run = async {
        let out_fut = async {
            if let Some(pipe) = stdout {
                drain_stdout(pipe).await?;
            }
            Ok::<(), std::io::Error>(())
        };
        let err_fut = async {
            match stderr {
                Some(pipe) => read_stderr_tail(pipe, MAX_STDERR_BYTES).await,
                None => Ok(Vec::new()),
            }
        };
        let ((), tail) =
            tokio::try_join!(out_fut, err_fut).map_err(|e| (RunError::Lost(e), Vec::new()))?;
        let status = child
            .wait()
            .await
            .map_err(|e| (RunError::Lost(e), tail.clone()))?;
        Ok((status, tail))
    };
    let (status, tail) = match tokio::time::timeout(timeout, run).await {
        Ok(Ok(done)) => done,
        Ok(Err(err)) => {
            kill_group(group);
            return Err(err);
        }
        Err(_) => {
            kill_group(group);
            return Err((RunError::Timeout, Vec::new()));
        }
    };
    unreaped.0 = None;
    if status.success() {
        Ok(())
    } else {
        Err((RunError::Status(status), tail))
    }
}

/// Kills the process group led by the process it names as it drops, unless
/// that was cleared first.
struct KillGroupOnDrop(Option<u32>);

impl Drop for KillGroupOnDrop {
    fn drop(&mut self) {
        kill_group(self.0.take());
    }
}

/// Ambient OS, proxy, and TLS variables always forwarded to utility subprocesses
/// when present in the daemon's environment.
const BASE_ENV_ALLOWLIST: &[&str] = &[
    // Core POSIX
    "PATH",
    "HOME",
    "USER",
    "LOGNAME",
    "SHELL",
    "TMPDIR",
    "TMP",
    "TEMP",
    "LANG",
    "LC_ALL",
    "LC_CTYPE",
    "TZ",
    "TERM",
    // XDG
    "XDG_CONFIG_HOME",
    "XDG_DATA_HOME",
    "XDG_CACHE_HOME",
    "XDG_STATE_HOME",
    "XDG_RUNTIME_DIR",
    // TLS & corporate proxies
    "SSL_CERT_FILE",
    "SSL_CERT_DIR",
    "CURL_CA_BUNDLE",
    "NODE_EXTRA_CA_CERTS",
    "HTTP_PROXY",
    "HTTPS_PROXY",
    "NO_PROXY",
    "http_proxy",
    "https_proxy",
    "no_proxy",
];

/// Platform desktop, keyring, and SSH agent IPC variables forwarded when present.
#[cfg(target_os = "macos")]
pub const PLATFORM_ENV_ALLOWLIST: &[&str] = &[
    "SSH_AUTH_SOCK",
    "__CF_USER_TEXT_ENCODING",
    "SECURITYSESSIONID",
];

/// Platform desktop, keyring, and SSH agent IPC variables forwarded when present.
#[cfg(all(unix, not(target_os = "macos")))]
pub const PLATFORM_ENV_ALLOWLIST: &[&str] = &[
    "DBUS_SESSION_BUS_ADDRESS",
    "GNOME_KEYRING_CONTROL",
    "SSH_AUTH_SOCK",
    "DISPLAY",
    "WAYLAND_DISPLAY",
];

/// Platform desktop, keyring, and SSH agent IPC variables forwarded when present.
#[cfg(not(unix))]
pub const PLATFORM_ENV_ALLOWLIST: &[&str] = &[];

/// Extra ambient variables allowed only for the `gh` CLI.
pub(crate) const GH_ENV_ALLOWLIST: &[&str] = &["GH_CONFIG_DIR"];

/// Extra ambient variables allowed only for secret provider runs and
/// `secrets.toml` `command` pointers (never unrelated plugins).
pub(crate) const PROVIDER_ENV_ALLOWLIST: &[&str] = &[
    "OP_SERVICE_ACCOUNT_TOKEN",
    "OP_ACCOUNT",
    "OP_CONFIG_DIR",
    "OP_BIOMETRIC_UNLOCK_ENABLED",
    "OP_CONNECT_HOST",
    "OP_CONNECT_TOKEN",
];

/// Clears `cmd`'s environment, then sets, in this order, each layer over the
/// one before:
///
/// 1. Explicitly allowlisted variables from the daemon's environment
///    ([`BASE_ENV_ALLOWLIST`], [`PLATFORM_ENV_ALLOWLIST`], and `extra_allowlist`),
///    each read at spawn time. Ambient daemon secrets (`AWS_*`, `OPENAI_API_KEY`,
///    `NPM_TOKEN`, etc.) are never copied.
/// 2. `declared`, the variables a manifest's `env` names, set to their
///    secrets' values: one of the same name as an allowlisted variable replaces
///    it. A name that is reserved ([`CommandDecl::is_reserved_env_name`]: the
///    daemon's own, the loaders', `PATH`, `HOME`) or that breaks the rule
///    ([`CommandDecl::is_valid_env_name`]) is left out.
/// 3. `own`, what the daemon's code sets for this run, which wins over both:
///    a manifest cannot override a variable the daemon fixes. It may set a
///    reserved name (`HOME`, say), which only the daemon's code chooses;
/// 4. [`NO_AUTO_INSTALL`], `MISE_NOT_FOUND_AUTO_INSTALL=false`, which wins
///    over all three, unless `mise` is [`MiseInstalls::Asked`].
///
/// Last, every name that starts with `SMITHAGENTS_` is left out, whichever
/// layer set it.
pub(crate) fn set_command_env(
    cmd: &mut tokio::process::Command,
    declared: &[(String, Secret)],
    own: &[(&str, &str)],
    extra_allowlist: &[&str],
    mise: MiseInstalls,
) {
    let mut env: BTreeMap<OsString, OsString> = BTreeMap::new();
    for &name in BASE_ENV_ALLOWLIST
        .iter()
        .chain(PLATFORM_ENV_ALLOWLIST)
        .chain(extra_allowlist)
    {
        if let Some(value) = std::env::var_os(name) {
            env.insert(OsString::from(name), value);
        }
    }
    env.extend(
        declared
            .iter()
            .filter(|(name, _)| {
                CommandDecl::is_valid_env_name(name) && !CommandDecl::is_reserved_env_name(name)
            })
            .map(|(name, secret)| (OsString::from(name), OsString::from(secret.expose()))),
    );
    env.extend(
        own.iter()
            .map(|&(name, value)| (OsString::from(name), OsString::from(value))),
    );
    if mise == MiseInstalls::Never {
        let (name, value) = NO_AUTO_INSTALL;
        env.insert(OsString::from(name), OsString::from(value));
    }
    env.retain(|name, _| !name.as_encoded_bytes().starts_with(b"SMITHAGENTS_"));
    cmd.env_clear().envs(env);
}

/// What every program the host runs is given last, over every layer
/// ([`set_command_env`]), but an install's own `mise use`. A command found
/// through mise's shims is mise itself, and a shim whose pinned version is
/// not installed begins to install it whenever it is run, unless this
/// variable is `false`: so mise installs nothing but what a person asked
/// for.
pub const NO_AUTO_INSTALL: (&str, &str) = ("MISE_NOT_FOUND_AUTO_INSTALL", "false");

/// Whether a program the host runs may let mise install what it finds
/// missing ([`set_command_env`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MiseInstalls {
    /// Every run but one: given [`NO_AUTO_INSTALL`] last.
    Never,
    /// An install's own `mise use --global …`, which a person asked for and
    /// which must install: the host adds nothing to its three layers.
    Asked,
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
        std::env::set_var("TEST_EXTRA_ALLOWLIST_K5", "extra-allowed");
        // Names no other test uses, set only for this test's length.
        std::env::set_var("SMITHAGENTS_SECRET_LATE_PLUG__TOKEN", "late-5ecret");
        std::env::set_var("SET_AFTER_THE_SNAPSHOT_K5", "late");
        set_command_env(
            &mut cmd,
            &[],
            &[
                ("GIVEN_TO_THE_COMMAND_K5", "given"),
                ("SMITHAGENTS_GIVEN_K5", "given-5ecret"),
                // Given only to this command, so no other test sees it.
                ("HOME", "/k5-given-home"),
            ],
            &["TEST_EXTRA_ALLOWLIST_K5", "SMITHAGENTS_EXTRA_ALLOW_K5"],
            MiseInstalls::Never,
        );

        let out = cmd.output().await;
        std::env::remove_var("SMITHAGENTS_SECRET_LATE_PLUG__TOKEN");
        std::env::remove_var("SET_AFTER_THE_SNAPSHOT_K5");
        std::env::remove_var("TEST_EXTRA_ALLOWLIST_K5");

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
        assert!(
            text.lines()
                .any(|l| l == "TEST_EXTRA_ALLOWLIST_K5=extra-allowed"),
            "{names:?}"
        );
        for dropped in [
            "SMITHAGENTS_SECRET_LATE_PLUG__TOKEN",
            "SMITHAGENTS_EXTRA_ALLOW_K5",
            "SET_AFTER_THE_SNAPSHOT_K5",
            "SMITHAGENTS_GIVEN_K5",
            "SET_ON_THE_COMMAND_K5",
        ] {
            assert!(!names.contains(&dropped), "{dropped} reached the command");
        }
        // What `own` gives wins over the allowlist.
        let homes: Vec<&str> = text.lines().filter(|l| l.starts_with("HOME=")).collect();
        assert_eq!(homes, ["HOME=/k5-given-home"]);
    }

    // The manifest refuses a reserved name or one that is no variable's name
    // in a command's `env`; the declared layer drops one too, whoever built
    // it. `own`, the daemon's own code, still sets what it needs (HOME).
    #[cfg(unix)]
    #[tokio::test]
    async fn the_declared_layer_sets_no_reserved_name_and_no_name_that_breaks_the_rule() {
        let declared: Vec<(String, Secret)> = [
            ("K6_DECLARED_OK", "kept"),
            ("PATH", "/k6-declared-path"),
            ("HOME", "/k6-declared-home"),
            ("LD_K6_DECLARED", "dropped"),
            ("DYLD_K6_DECLARED", "dropped"),
            ("SMITHAGENTS_K6_DECLARED", "dropped"),
            ("1K6_DECLARED", "dropped"),
            ("K6-DECLARED", "dropped"),
        ]
        .into_iter()
        .map(|(name, value)| (name.to_string(), Secret::new(value)))
        .collect();
        let mut cmd = tokio::process::Command::new("/usr/bin/env");
        set_command_env(
            &mut cmd,
            &declared,
            &[("HOME", "/k6-own-home")],
            &[],
            MiseInstalls::Never,
        );
        let out = cmd.output().await.unwrap();
        // The status and names only: the output is the test process's
        // environment, values included.
        assert!(out.status.success(), "{:?}", out.status);
        let text = String::from_utf8(out.stdout).unwrap();
        let names: Vec<&str> = text
            .lines()
            .filter_map(|line| line.split_once('=').map(|(name, _)| name))
            .collect();
        assert!(
            text.lines().any(|l| l == "K6_DECLARED_OK=kept"),
            "{names:?}"
        );
        // On macOS this cannot fail for DYLD_K6_DECLARED: the system removes
        // every DYLD_* variable before a protected program such as
        // /usr/bin/env runs, whatever the layer set. Its row proves the layer
        // on Linux only; the other rows prove it on both.
        for dropped in [
            "LD_K6_DECLARED",
            "DYLD_K6_DECLARED",
            "SMITHAGENTS_K6_DECLARED",
            "1K6_DECLARED",
            "K6-DECLARED",
        ] {
            assert!(!names.contains(&dropped), "{dropped} reached the command");
        }
        assert!(
            !text.lines().any(|l| l == "PATH=/k6-declared-path"),
            "a declared PATH reached the command"
        );
        let homes: Vec<&str> = text.lines().filter(|l| l.starts_with("HOME=")).collect();
        assert_eq!(homes, ["HOME=/k6-own-home"]);

        // Without `own`'s, the daemon's HOME is kept, not the declared one.
        let mut cmd = tokio::process::Command::new("/usr/bin/env");
        set_command_env(&mut cmd, &declared, &[], &[], MiseInstalls::Never);
        let out = cmd.output().await.unwrap();
        assert!(out.status.success(), "{:?}", out.status);
        let text = String::from_utf8(out.stdout).unwrap();
        assert!(
            !text.lines().any(|l| l == "HOME=/k6-declared-home"),
            "a declared HOME reached the command"
        );
    }

    // Every run but an install's own `mise use` is given
    // `MISE_NOT_FOUND_AUTO_INSTALL=false` last: neither a declared nor an own
    // `true` wins. `mise use` is given exactly the layers, so it sees the
    // test process's own value, if any, or the caller's. Only that line of
    // the output is read: the rest is the test process's environment.
    #[cfg(unix)]
    #[tokio::test]
    async fn every_run_but_an_install_s_mise_use_is_told_mise_may_not_install() {
        let seen = |mise: MiseInstalls, declared: &[(String, Secret)], own: &[(&str, &str)]| {
            let mut cmd = tokio::process::Command::new("/usr/bin/env");
            set_command_env(&mut cmd, declared, own, &[], mise);
            async move {
                let out = cmd.output().await.unwrap();
                assert!(out.status.success(), "{:?}", out.status);
                String::from_utf8(out.stdout)
                    .unwrap()
                    .lines()
                    .filter(|l| l.starts_with("MISE_NOT_FOUND_AUTO_INSTALL="))
                    .map(str::to_owned)
                    .collect::<Vec<_>>()
            }
        };
        let declared = [(
            "MISE_NOT_FOUND_AUTO_INSTALL".to_string(),
            Secret::new("true"),
        )];
        let own = [("MISE_NOT_FOUND_AUTO_INSTALL", "true")];
        for (declared, own) in [
            (&[][..], &[][..]),
            (&declared[..], &[][..]),
            (&[][..], &own[..]),
            (&declared[..], &own[..]),
        ] {
            assert_eq!(
                seen(MiseInstalls::Never, declared, own).await,
                ["MISE_NOT_FOUND_AUTO_INSTALL=false"],
                "{} declared, {} own",
                declared.len(),
                own.len()
            );
        }
        assert!(seen(MiseInstalls::Asked, &[], &[]).await.is_empty());
        assert_eq!(
            seen(MiseInstalls::Asked, &[], &own).await,
            ["MISE_NOT_FOUND_AUTO_INSTALL=true"],
            "the layers alone"
        );
        assert_eq!(NO_AUTO_INSTALL, ("MISE_NOT_FOUND_AUTO_INSTALL", "false"));
    }
}
