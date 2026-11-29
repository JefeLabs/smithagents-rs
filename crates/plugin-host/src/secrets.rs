//! Where secret values come from. A plugin names a secret; only the host sees its value.

use std::collections::{BTreeMap, HashMap};
use std::ffi::OsString;
use std::fmt;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{ExitStatus, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use smithagents_plugin_protocol::{CommandSource, PluginId, SecretDecl};
use tokio::io::AsyncReadExt;

use crate::commands::{command_at, run_error, CommandFinder, CommandRunError};

/// How long a command that prints a secret, or its own version, may run.
pub(crate) const COMMAND_TIMEOUT: Duration = Duration::from_secs(10);
const CACHE_TTL: Duration = Duration::from_secs(5 * 60);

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

/// Why a secret could not be resolved. No variant carries a secret value or a command's output.
#[derive(Debug, thiserror::Error)]
pub enum SecretError {
    #[error("cannot read {path}: {message}")]
    Io { path: PathBuf, message: String },
    #[error("{path} is writable by group or others; restrict it with `chmod 600`")]
    Permissions { path: PathBuf },
    #[error("{path}: {message}")]
    Parse { path: PathBuf, message: String },
    #[error("environment variable {name} is not valid UTF-8")]
    NotUnicode { name: String },
    #[error("secret command {program:?} could not start: {message}")]
    Spawn { program: String, message: String },
    #[error("secret command {program:?} did not finish within 10 s")]
    CommandTimeout { program: String },
    #[error("secret command {program:?} printed more than 64 KiB")]
    TooMuchOutput { program: String },
    #[error("secret command failed: {status}")]
    Command { status: ExitStatus },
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
    /// the error) and is [`NOT_RESOLVED`].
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

    /// Whether this source has an explicit entry for the secret, which then
    /// decides alone: when it resolves to nothing the secret is missing, and
    /// no other source is asked. Sources that only look values up say no.
    fn is_explicit(&self, _plugin: &PluginId, _key: &str) -> bool {
        false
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

/// Where one configured secret comes from. The file holds pointers, never values.
#[derive(Debug, Clone, PartialEq)]
enum Entry {
    Env(String),
    Command(Vec<String>),
}

type Key = (String, String);

/// Secrets from `<home>/secrets.toml`, then from `SMITHAGENTS_SECRET_<PLUGIN>__<KEY>`.
///
/// The file has one table per plugin id, each key either `{ env = "NAME" }` or
/// `{ command = ["prog", "arg"] }`. A key listed in the file is resolved only
/// from its entry; the environment fallback applies to keys the file does not
/// list. Resolved values are cached in memory for five minutes.
///
/// `Default` has no entries: only the environment fallback.
#[derive(Default)]
pub struct ConfiguredSecrets {
    entries: HashMap<Key, Entry>,
    cache: ValueCache,
}

impl ConfiguredSecrets {
    /// Reads `<home>/secrets.toml`. A missing file means no entries; a file that
    /// group or others can write is refused.
    pub fn load(home: &Path) -> Result<ConfiguredSecrets, SecretError> {
        let path = home.join("secrets.toml");
        let entries = match read_private(&path)? {
            Some(text) => parse(&text).map_err(|message| SecretError::Parse {
                path: path.clone(),
                message,
            })?,
            None => HashMap::new(),
        };
        Ok(ConfiguredSecrets {
            entries,
            cache: ValueCache::default(),
        })
    }
}

#[async_trait]
impl SecretSource for ConfiguredSecrets {
    async fn get(&self, plugin: &PluginId, key: &str) -> Result<Option<Secret>, SecretError> {
        let id = (plugin.to_string(), key.to_string());
        if let Some(secret) = self.cache.get(&id) {
            return Ok(Some(secret));
        }
        let resolved = match self.entries.get(&id) {
            Some(Entry::Env(name)) => from_env(name)?,
            Some(Entry::Command(argv)) => from_command(argv).await?,
            None => match env_var_name(plugin, key) {
                Some(name) => from_env(&name)?,
                None => None,
            },
        };
        if let Some(secret) = &resolved {
            self.cache.remember(id, secret);
        }
        Ok(resolved)
    }

    /// The file lists the key.
    fn is_explicit(&self, plugin: &PluginId, key: &str) -> bool {
        self.entries
            .contains_key(&(plugin.to_string(), key.to_string()))
    }

    fn forget(&self, plugin: &PluginId) {
        self.cache.forget(plugin);
    }
}

/// Values resolved in the last five minutes. Failures are not kept.
#[derive(Default)]
struct ValueCache(Mutex<HashMap<Key, (Instant, Secret)>>);

impl ValueCache {
    fn get(&self, key: &Key) -> Option<Secret> {
        let mut cache = self.0.lock().unwrap_or_else(|e| e.into_inner());
        match cache.get(key) {
            Some((at, secret)) if at.elapsed() < CACHE_TTL => Some(secret.clone()),
            Some(_) => {
                cache.remove(key);
                None
            }
            None => None,
        }
    }

    fn remember(&self, key: Key, secret: &Secret) {
        let mut cache = self.0.lock().unwrap_or_else(|e| e.into_inner());
        cache.insert(key, (Instant::now(), secret.clone()));
    }

    /// Drops every value of `plugin`.
    fn forget(&self, plugin: &PluginId) {
        let mut cache = self.0.lock().unwrap_or_else(|e| e.into_inner());
        cache.retain(|(id, _), _| id != plugin.as_ref());
    }
}

/// Secrets from `inner` (the daemon passes [`ConfiguredSecrets`]: the file,
/// then the environment) and, for the plugin and key pairs registered here when
/// `inner` has no value and no explicit entry for them, from a command-line
/// program: `<command> <args>` found by the [`CommandFinder`] and run like a
/// `secrets.toml` command. An error of `inner` is returned as it is, and an
/// explicit entry that resolves to nothing leaves the secret missing: the
/// command papers over neither.
///
/// Only the daemon registers anything: a plugin's manifest asks for a command
/// with `from_command`, and the daemon honours that for built-in plugins only.
/// Values the command printed are cached for five minutes.
pub struct CommandSecrets {
    inner: Arc<dyn SecretSource>,
    finder: CommandFinder,
    sources: HashMap<Key, CommandSource>,
    cache: ValueCache,
}

impl CommandSecrets {
    pub fn new(inner: Arc<dyn SecretSource>, finder: CommandFinder) -> CommandSecrets {
        CommandSecrets {
            inner,
            finder,
            sources: HashMap::new(),
            cache: ValueCache::default(),
        }
    }

    /// `source` provides `plugin`'s secret `key` when `inner` has none.
    pub fn register(&mut self, plugin: &PluginId, key: &str, source: CommandSource) {
        self.sources
            .insert((plugin.to_string(), key.to_string()), source);
    }
}

#[async_trait]
impl SecretSource for CommandSecrets {
    async fn get(&self, plugin: &PluginId, key: &str) -> Result<Option<Secret>, SecretError> {
        if let Some(secret) = self.inner.get(plugin, key).await? {
            return Ok(Some(secret));
        }
        if self.inner.is_explicit(plugin, key) {
            return Ok(None);
        }
        let id = (plugin.to_string(), key.to_string());
        let Some(source) = self.sources.get(&id) else {
            return Ok(None);
        };
        if let Some(secret) = self.cache.get(&id) {
            return Ok(Some(secret));
        }
        // A command that is not installed provides nothing.
        let Some(path) = self.finder.find(&source.command) else {
            return Ok(None);
        };
        let resolved = command_secret(command_at(&path, &source.args), &source.command).await?;
        if let Some(secret) = &resolved {
            self.cache.remember(id, secret);
        }
        Ok(resolved)
    }

    fn is_explicit(&self, plugin: &PluginId, key: &str) -> bool {
        self.inner.is_explicit(plugin, key)
    }

    fn forget(&self, plugin: &PluginId) {
        self.inner.forget(plugin);
        self.cache.forget(plugin);
    }
}

/// `SMITHAGENTS_SECRET_<PLUGIN>__<KEY>`, upper case with `-` as `_`. Neither
/// a plugin id nor a valid secret key can contain `--` or end in `-`, so the
/// double underscore separates them unambiguously: no two (plugin, key) pairs
/// share a name. A key outside the manifest rules has no fallback.
fn env_var_name(plugin: &PluginId, key: &str) -> Option<String> {
    if !SecretDecl::is_valid_key(key) {
        return None;
    }
    let upper = |s: &str| s.to_ascii_uppercase().replace('-', "_");
    Some(format!(
        "SMITHAGENTS_SECRET_{}__{}",
        upper(plugin.as_ref()),
        upper(key)
    ))
}

/// An empty value counts as unset.
fn from_env(name: &str) -> Result<Option<Secret>, SecretError> {
    match std::env::var(name) {
        Ok(v) if v.is_empty() => Ok(None),
        Ok(v) => Ok(Some(Secret(v))),
        Err(std::env::VarError::NotPresent) => Ok(None),
        Err(std::env::VarError::NotUnicode(_)) => Err(SecretError::NotUnicode {
            name: name.to_string(),
        }),
    }
}

/// Runs `argv` as [`run_command`] does; the first line of its output is the
/// secret.
async fn from_command(argv: &[String]) -> Result<Option<Secret>, SecretError> {
    let mut cmd = tokio::process::Command::new(&argv[0]);
    cmd.args(&argv[1..]);
    command_secret(cmd, &argv[0]).await
}

/// A `secrets.toml` command pointer: `argv[0]` (a path, or a name the system
/// looks up) with the rest as its arguments, run as every command is, for at
/// most 10 s, from the daemon's working directory as today. The first line it
/// printed, trimmed, as a secret; `None` when it printed nothing. An empty
/// `argv` is `NotStarted`.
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

/// The first line `cmd` prints, as a secret; empty output counts as unset.
/// `program` names the command in errors, which never carry its output.
async fn command_secret(
    cmd: tokio::process::Command,
    program: &str,
) -> Result<Option<Secret>, SecretError> {
    match run_command(cmd, &[], COMMAND_TIMEOUT, Stdout::FirstLine).await {
        Ok(line) => Ok(line.map(Secret)),
        // Either way there is no secret to use.
        Err(RunError::Spawn(e) | RunError::Lost(e)) => Err(SecretError::Spawn {
            program: program.to_string(),
            message: e.to_string(),
        }),
        Err(RunError::Timeout) => Err(SecretError::CommandTimeout {
            program: program.to_string(),
        }),
        Err(RunError::TooMuchOutput) => Err(SecretError::TooMuchOutput {
            program: program.to_string(),
        }),
        Err(RunError::Status(status)) => Err(SecretError::Command { status }),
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

/// The file's text, or `None` when it does not exist. Checks the mode on the
/// open handle so the check and the read see the same file.
fn read_private(path: &Path) -> Result<Option<String>, SecretError> {
    let io = |e: std::io::Error| SecretError::Io {
        path: path.to_path_buf(),
        message: e.to_string(),
    };
    let mut file = match std::fs::File::open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(io(e)),
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = file.metadata().map_err(io)?.permissions().mode();
        if mode & 0o022 != 0 {
            return Err(SecretError::Permissions {
                path: path.to_path_buf(),
            });
        }
    }
    let mut text = String::new();
    file.read_to_string(&mut text).map_err(io)?;
    Ok(Some(text))
}

/// Parses the file. Messages name tables, keys and lines, never values: a
/// person may have pasted a token where a pointer belongs, and neither the
/// TOML parser's message nor its source excerpt may repeat it.
fn parse(text: &str) -> Result<HashMap<Key, Entry>, String> {
    let table: toml::Table = toml::from_str(text).map_err(|e| match e.span() {
        Some(span) => {
            let before = &text.as_bytes()[..span.start.min(text.len())];
            let line = before.iter().filter(|&&b| b == b'\n').count() + 1;
            format!("not valid TOML (line {line})")
        }
        None => "not valid TOML".to_string(),
    })?;
    let shape = "must be { env = \"NAME\" } or { command = [\"program\", \"arg\", ...] }";
    let mut entries = HashMap::new();
    for (plugin, keys) in &table {
        let id: PluginId = plugin
            .parse()
            .map_err(|_| format!("[{plugin}] is not a plugin id"))?;
        let keys = keys
            .as_table()
            .ok_or_else(|| format!("{plugin} must be a table of secrets"))?;
        for (key, value) in keys {
            let bad = || format!("{plugin}.{key} {shape}");
            let fields = value.as_table().ok_or_else(bad)?;
            let entry = match (fields.len(), fields.get("env"), fields.get("command")) {
                (1, Some(toml::Value::String(name)), None) if !name.is_empty() => {
                    Entry::Env(name.clone())
                }
                (1, None, Some(toml::Value::Array(items))) if !items.is_empty() => Entry::Command(
                    items
                        .iter()
                        .map(|v| v.as_str().map(str::to_string))
                        .collect::<Option<_>>()
                        .ok_or_else(bad)?,
                ),
                _ => return Err(bad()),
            };
            entries.insert((id.to_string(), key.clone()), entry);
        }
    }
    Ok(entries)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn env_var_name_separates_plugin_and_key_with_a_double_underscore() {
        let id = |s: &str| -> PluginId { s.parse().unwrap() };
        assert_eq!(
            env_var_name(&id("my-plug"), "api-key").as_deref(),
            Some("SMITHAGENTS_SECRET_MY_PLUG__API_KEY")
        );
        assert_ne!(
            env_var_name(&id("github"), "api-token"),
            env_var_name(&id("github-api"), "token")
        );
        for bad in ["a.b", "a b", "API", "a--b", "a-", "", "a_b"] {
            assert_eq!(env_var_name(&id("my-plug"), bad), None, "{bad:?}");
        }
    }

    #[test]
    fn parse_reads_both_entry_forms() {
        let entries = parse(
            "[gh]\ntoken = { command = [\"gh\", \"auth\", \"token\"] }\nother = { env = \"X\" }\n",
        )
        .unwrap();
        let key = |k: &str| ("gh".to_string(), k.to_string());
        assert_eq!(
            entries[&key("token")],
            Entry::Command(vec!["gh".into(), "auth".into(), "token".into()])
        );
        assert_eq!(entries[&key("other")], Entry::Env("X".into()));
    }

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
        assert!(out.status.success(), "{out:?}");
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

    #[test]
    fn a_parse_error_names_the_line() {
        let err = parse("[gh]\n\ntoken = \"oops\n").unwrap_err();
        assert!(err.contains("line 3"), "{err}");
        assert!(!err.contains("oops"), "{err}");
    }
}
