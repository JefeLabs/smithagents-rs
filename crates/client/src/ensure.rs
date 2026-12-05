//! Find-or-start: connect to the daemon named by the lockfile, or start one.
//!
//! The daemon's instance lock (`run/daemon.lock`, which only the daemon ever
//! locks exclusively) decides whether a daemon is live for this home: starting
//! a daemon is always safe, because a second one for the same home exits with
//! code 3 before doing anything. Before reading or trusting `run/daemon.json`,
//! `ensure_daemon` probes `run/daemon.lock` (non-blocking exclusive lock
//! attempt without creating the file), checks PID ownership/liveness, and
//! verifies identity via `GET /v1/identify?nonce=<32-hex>` before ever sending
//! `Authorization: Bearer <token>`.

use std::ffi::OsString;
use std::fmt::Write as _;
use std::fs::{self, File, OpenOptions};
use std::io;
use std::path::{Path, PathBuf};
use std::process::{ExitStatus, Stdio};
use std::time::Duration;

use hmac::{Hmac, Mac};
use rand::rngs::SysRng;
use rand::TryRng;
use sha2::Sha256;
use smithagents_core::daemon::{
    lockfile_path, read_lockfile, DaemonInfo, DaemonVersion, IdentifyResponse,
};
use tokio::process::{Child, Command};
use tokio::time::Instant;

use crate::api::{at_most_bytes, Client};

/// Lockfile polling interval while a daemon starts.
const POLL: Duration = Duration::from_millis(50);
/// How long one find-or-start waits for a healthy daemon, however many
/// starts it takes (see [`Started::Retry`]).
const START_DEADLINE: Duration = Duration::from_secs(5);
/// A health or identity probe slower than this counts as no answer.
const HEALTH_TIMEOUT: Duration = Duration::from_secs(1);
/// After losing the instance lock, how long to wait for the winner's lockfile
/// before starting over.
const LOSER_SETTLE: Duration = Duration::from_secs(1);
/// `smithagentsd` exit code when another daemon holds the instance lock.
const EXIT_ALREADY_RUNNING: i32 = 3;
/// Local `daemon.log` rotation threshold (10 MiB, matching remote `START_SCRIPT`).
const MAX_LOG_BYTES: u64 = 10 * 1024 * 1024;
/// Maximum size of a `/v1/identify` response body.
const MAX_IDENTIFY_BYTES: usize = 64 * 1024;
/// Random bytes for `/v1/identify?nonce=<32-hex>`.
const NONCE_BYTES: usize = 16;

/// What [`EnsureError::VersionMismatch`] names as the running version when
/// the daemon's health says a version that is not one
/// ([`DaemonVersion::is_version`]): it has a space, so no daemon's version
/// reads the same.
pub const UNKNOWN_VERSION: &str = "unknown version";

#[derive(Debug, thiserror::Error)]
pub enum EnsureError {
    /// A daemon of another version is running. It is left alone: the caller
    /// asks the user before restarting it. A daemon whose health says a
    /// version that is not one ([`DaemonVersion::is_version`]) is one of
    /// [`UNKNOWN_VERSION`]: nothing of its text is kept.
    #[error("smithagentsd {running} is running, but {expected} is expected")]
    VersionMismatch { running: String, expected: String },
    /// A daemon of the expected version is running, built from code that
    /// speaks another wire protocol (`smithagents_core::PROTOCOL`). It is
    /// left alone, like one of another version.
    #[error(
        "smithagentsd {version} is running with protocol {running}, but protocol {expected} is expected"
    )]
    ProtocolMismatch {
        version: String,
        running: u32,
        expected: u32,
    },
    /// No daemon answered before the deadline. `log` is where the output of
    /// a daemon started for this home goes.
    #[error("smithagentsd did not become ready in time; see {}", log.display())]
    StartTimeout { log: PathBuf },
    /// A file, a folder or the daemon binary could not be used. `what` is
    /// what was tried, as the message starts ("could not read"), and `path`
    /// is what it was tried on: the lockfile, the home or its `run/` folder,
    /// the daemon's log, or the daemon binary.
    #[error("{what} {}: {source}", path.display())]
    Io {
        what: &'static str,
        path: PathBuf,
        source: io::Error,
    },
    /// The started daemon exited before it was ready, and not because another
    /// daemon holds the instance lock. Its output is in `log`.
    #[error(
        "{} exited with {status} before it was ready; see {}",
        bin.display(),
        log.display()
    )]
    Exited {
        bin: PathBuf,
        status: ExitStatus,
        log: PathBuf,
    },
}

/// For `map_err`: the [`EnsureError::Io`] of `what` failing on `path`.
fn io_error<'a>(what: &'static str, path: &'a Path) -> impl FnOnce(io::Error) -> EnsureError + 'a {
    move |source| EnsureError::Io {
        what,
        path: path.to_owned(),
        source,
    }
}

/// Extra settings for a daemon that [`ensure_daemon_with`] starts. They do not
/// apply to a daemon that is already running.
#[derive(Debug, Clone, Default)]
pub struct SpawnOptions {
    /// Arguments passed after `--home <home>`.
    pub args: Vec<OsString>,
    /// Environment variables added to the daemon's environment.
    pub env: Vec<(OsString, OsString)>,
}

/// Returns a client for the daemon of `home`, starting `daemon_bin` if none is
/// running. See [`ensure_daemon_with`].
pub async fn ensure_daemon(
    home: &Path,
    daemon_bin: &Path,
    expected_version: &str,
) -> Result<Client, EnsureError> {
    ensure_daemon_with(home, daemon_bin, expected_version, &SpawnOptions::default()).await
}

/// Returns a client for the daemon of `home`, starting one if none is running.
pub async fn ensure_daemon_with(
    home: &Path,
    daemon_bin: &Path,
    expected_version: &str,
    options: &SpawnOptions,
) -> Result<Client, EnsureError> {
    let http = Client::build_http(Duration::from_secs(5));
    let deadline = Instant::now() + START_DEADLINE;
    let log = log_path(home);
    loop {
        if let Some(client) = connect_existing(home, expected_version, &http).await? {
            return Ok(client);
        }
        let child = spawn_daemon(home, daemon_bin, options, &log).await?;
        match wait_until_ready(
            home,
            expected_version,
            child,
            daemon_bin,
            &log,
            deadline,
            &http,
        )
        .await?
        {
            Started::Ready(client) => return Ok(client),
            Started::Retry if Instant::now() < deadline => {}
            Started::Retry => return Err(EnsureError::StartTimeout { log }),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LockProbe {
    /// `daemon.lock` is absent or unlocked: no live daemon holds this home.
    Free,
    /// `daemon.lock` is held exclusively (`WouldBlock`): a live daemon owns this home.
    Held,
}

fn instance_lock_path(home: &Path) -> PathBuf {
    lockfile_path(home).with_file_name("daemon.lock")
}

/// Non-blocking probe of `<home>/run/daemon.lock` (opened without `O_CREAT`).
fn probe_instance_lock_sync(home: &Path) -> Result<LockProbe, EnsureError> {
    let path = instance_lock_path(home);
    let file = match OpenOptions::new().read(true).write(true).open(&path) {
        Ok(f) => f,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(LockProbe::Free),
        Err(e) => return Err(io_error("could not probe", &path)(e)),
    };
    match fs2::FileExt::try_lock_exclusive(&file) {
        Ok(()) => Ok(LockProbe::Free),
        Err(e) if e.raw_os_error() == fs2::lock_contended_error().raw_os_error() => {
            Ok(LockProbe::Held)
        }
        Err(e) => Err(io_error("could not probe", &path)(e)),
    }
}

async fn probe_instance_lock(home: &Path) -> Result<LockProbe, EnsureError> {
    let home_owned = home.to_owned();
    let lock_path = instance_lock_path(home);
    tokio::task::spawn_blocking(move || probe_instance_lock_sync(&home_owned))
        .await
        .map_err(|e| io_error("could not probe", &lock_path)(io::Error::other(e)))?
}

/// The daemon the lockfile names, if `daemon.lock` is held and it passes
/// process + challenge identity checks.
async fn connect_existing(
    home: &Path,
    expected: &str,
    http: &reqwest::Client,
) -> Result<Option<Client>, EnsureError> {
    if probe_instance_lock(home).await? == LockProbe::Free {
        return Ok(None);
    }
    let Some(info) = lockfile_async(home).await? else {
        return Ok(None);
    };
    connect(&info, expected, http).await
}

/// Reads the lockfile on a blocking thread; `None` when absent or unparseable JSON.
async fn lockfile_async(home: &Path) -> Result<Option<DaemonInfo>, EnsureError> {
    let home_owned = home.to_owned();
    let path = lockfile_path(home);
    let res = tokio::task::spawn_blocking(move || read_lockfile(&home_owned))
        .await
        .map_err(|e| io_error("could not read", &path)(io::Error::other(e)))?;
    match res {
        Err(e) if e.kind() == io::ErrorKind::InvalidData => {
            tracing::debug!("ignoring an unparseable lockfile: {e}");
            Ok(None)
        }
        other => other.map_err(io_error("could not read", &lockfile_path(home))),
    }
}

/// Verifies process liveness, identity challenge (`/v1/identify`), and `/v1/health`.
async fn connect(
    info: &DaemonInfo,
    expected: &str,
    http: &reqwest::Client,
) -> Result<Option<Client>, EnsureError> {
    if !daemon_process_alive(info.pid).await {
        return Ok(None);
    }
    if !verify_identity(info, http).await {
        return Ok(None);
    }
    let client = Client::with_http(info, http.clone());
    match client.health_within(HEALTH_TIMEOUT).await {
        Ok(health) if health.pid != info.pid => {
            tracing::debug!(
                lockfile_pid = info.pid,
                answering_pid = health.pid,
                port = info.port,
                "the lockfile's port is answered by another process; not trusting it"
            );
            Ok(None)
        }
        Ok(health) if !DaemonVersion::is_version(&health.version) => {
            Err(EnsureError::VersionMismatch {
                running: UNKNOWN_VERSION.to_owned(),
                expected: expected.to_owned(),
            })
        }
        Ok(health) if health.version != expected => Err(EnsureError::VersionMismatch {
            running: health.version,
            expected: expected.to_owned(),
        }),
        Ok(health) if health.protocol != smithagents_core::PROTOCOL => {
            Err(EnsureError::ProtocolMismatch {
                version: health.version,
                running: health.protocol,
                expected: smithagents_core::PROTOCOL,
            })
        }
        Ok(health)
            if health
                .schema_hash
                .as_deref()
                .is_some_and(|h| h != smithagents_core::WIRE_SCHEMA_HASH) =>
        {
            let running_hash = health.schema_hash.as_deref().unwrap_or("unknown");
            Err(EnsureError::VersionMismatch {
                running: format!("{} (schema {running_hash})", health.version),
                expected: format!("{expected} (schema {})", smithagents_core::WIRE_SCHEMA_HASH),
            })
        }
        Ok(_) => Ok(Some(client)),
        Err(e) => {
            tracing::debug!(
                pid = info.pid,
                port = info.port,
                "daemon did not answer: {e}"
            );
            Ok(None)
        }
    }
}

/// Queries `GET /v1/identify?nonce=<32-hex>` without sending any token and
/// verifies `pid` + `HMAC-SHA256(token, nonce)` before `/v1/health` ever sends
/// `Authorization: Bearer`.
async fn verify_identity(info: &DaemonInfo, http: &reqwest::Client) -> bool {
    let mut nonce_bytes = [0u8; NONCE_BYTES];
    if let Err(e) = SysRng.try_fill_bytes(&mut nonce_bytes) {
        tracing::debug!("could not generate identify nonce: {e}");
        return false;
    }
    let mut nonce = String::with_capacity(NONCE_BYTES * 2);
    for b in nonce_bytes {
        let _ = write!(nonce, "{b:02x}");
    }
    let url = format!("http://127.0.0.1:{}/v1/identify?nonce={nonce}", info.port);
    let response =
        match tokio::time::timeout(HEALTH_TIMEOUT, http.get(url).timeout(HEALTH_TIMEOUT).send())
            .await
        {
            Ok(Ok(resp)) if resp.status().is_success() => resp,
            Ok(Ok(resp)) => {
                tracing::debug!(
                    pid = info.pid,
                    port = info.port,
                    status = resp.status().as_u16(),
                    "identify probe refused"
                );
                return false;
            }
            Ok(Err(e)) => {
                tracing::debug!(
                    pid = info.pid,
                    port = info.port,
                    "identify probe failed: {e}"
                );
                return false;
            }
            Err(_) => {
                tracing::debug!(pid = info.pid, port = info.port, "identify probe timed out");
                return false;
            }
        };
    if response
        .content_length()
        .is_some_and(|len| len > MAX_IDENTIFY_BYTES as u64)
    {
        return false;
    }
    let body = match tokio::time::timeout(
        HEALTH_TIMEOUT,
        at_most_bytes(MAX_IDENTIFY_BYTES, response.bytes_stream()),
    )
    .await
    {
        Ok(Ok(Some(bytes))) => bytes,
        _ => return false,
    };
    let ident: IdentifyResponse = match serde_json::from_slice(&body) {
        Ok(v) => v,
        Err(_) => return false,
    };
    if ident.pid != info.pid {
        tracing::debug!(
            lockfile_pid = info.pid,
            answering_pid = ident.pid,
            "identify returned another pid"
        );
        return false;
    }
    let Some(tag_bytes) = decode_hex_32(&ident.hmac) else {
        return false;
    };
    let Ok(mut mac) = Hmac::<Sha256>::new_from_slice(info.token.expose().as_bytes()) else {
        return false;
    };
    mac.update(nonce.as_bytes());
    mac.verify_slice(&tag_bytes).is_ok()
}

fn decode_hex_32(hex: &str) -> Option<[u8; 32]> {
    if hex.len() != 64 || !hex.is_ascii() {
        return None;
    }
    let mut out = [0u8; 32];
    for (i, slot) in out.iter_mut().enumerate() {
        let byte_hex = hex.get(i * 2..i * 2 + 2)?;
        *slot = u8::from_str_radix(byte_hex, 16).ok()?;
    }
    Some(out)
}

async fn daemon_process_alive(pid: u32) -> bool {
    tokio::task::spawn_blocking(move || pid_alive(pid) && platform_process_matches(pid))
        .await
        .unwrap_or(false)
}

/// Whether a process with this pid exists and belongs to the current user
/// (`kill(pid, 0) == Ok(())`). `EPERM` means another user's process, which is
/// never our daemon (`false`).
#[cfg(unix)]
pub fn pid_alive(pid: u32) -> bool {
    use rustix::process::{test_kill_process, Pid};

    // 0 or beyond pid_t is not a pid any daemon could have had.
    let Some(pid) = i32::try_from(pid).ok().and_then(Pid::from_raw) else {
        return false;
    };
    check_kill_result(test_kill_process(pid))
}

#[cfg(unix)]
fn check_kill_result(result: Result<(), rustix::io::Errno>) -> bool {
    result.is_ok()
}

#[cfg(not(unix))]
pub fn pid_alive(_pid: u32) -> bool {
    true
}

#[cfg(target_os = "linux")]
fn platform_process_matches(pid: u32) -> bool {
    let stat_path = format!("/proc/{pid}/stat");
    let Ok(stat) = fs::read_to_string(&stat_path) else {
        return false;
    };
    if parse_proc_stat_state(&stat) == Some('Z') {
        return false;
    }
    let comm_path = format!("/proc/{pid}/comm");
    let Ok(comm) = fs::read_to_string(&comm_path) else {
        return false;
    };
    comm.trim_end_matches(['\n', '\r']) == "smithagentsd"
}

#[cfg(not(target_os = "linux"))]
fn platform_process_matches(_pid: u32) -> bool {
    true
}

#[cfg(any(target_os = "linux", test))]
fn parse_proc_stat_state(stat: &str) -> Option<char> {
    let rparen = stat.rfind(')')?;
    stat[rparen + 1..].trim_start().chars().next()
}

fn log_path(home: &Path) -> PathBuf {
    lockfile_path(home).with_file_name("daemon.log")
}

/// Starts the daemon detached: its own process group, stdin null, output to the log.
async fn spawn_daemon(
    home: &Path,
    daemon_bin: &Path,
    options: &SpawnOptions,
    log: &Path,
) -> Result<Child, EnsureError> {
    let out = open_log_async(log).await?;
    let err = out.try_clone().map_err(io_error("could not open", log))?;
    let mut cmd = Command::new(daemon_bin);
    cmd.arg("--home")
        .arg(home)
        .args(&options.args)
        .envs(options.env.iter().map(|(k, v)| (k, v)))
        .stdin(Stdio::null())
        .stdout(out)
        .stderr(err)
        .kill_on_drop(false);
    #[cfg(unix)]
    cmd.process_group(0);
    cmd.spawn().map_err(io_error("could not start", daemon_bin))
}

async fn open_log_async(log: &Path) -> Result<File, EnsureError> {
    let log_owned = log.to_owned();
    tokio::task::spawn_blocking(move || open_log(&log_owned))
        .await
        .map_err(|e| io_error("could not open", log)(io::Error::other(e)))?
}

/// Opens the log for appending (0600), rotating `daemon.log` -> `daemon.log.1`
/// when it exceeds 10 MiB, and creating the home and `run/` (both 0700) if needed.
fn open_log(log: &Path) -> Result<File, EnsureError> {
    const CREATE: &str = "could not create";
    let Some(run) = log.parent() else {
        return Err(io_error("could not open", log)(io::Error::new(
            io::ErrorKind::InvalidInput,
            "log path has no parent",
        )));
    };
    if let Some(home) = run.parent() {
        if let Some(parent) = home.parent() {
            fs::create_dir_all(parent).map_err(io_error(CREATE, parent))?;
        }
        create_private_dir(home).map_err(io_error(CREATE, home))?;
    }
    create_private_dir(run).map_err(io_error(CREATE, run))?;

    if let Ok(meta) = fs::metadata(log) {
        if meta.len() > MAX_LOG_BYTES {
            let rotated = log.with_file_name("daemon.log.1");
            match fs::rename(log, &rotated) {
                Ok(()) => {}
                Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                Err(e) => return Err(io_error("could not rotate", log)(e)),
            }
        }
    }

    let mut opts = OpenOptions::new();
    opts.create(true).append(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut opts, 0o600);
    opts.open(log).map_err(io_error("could not open", log))
}

/// Creates `dir` with mode 0700 unless it exists; its parent must exist.
fn create_private_dir(dir: &Path) -> io::Result<()> {
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    match builder.create(dir) {
        Err(e) if e.kind() != io::ErrorKind::AlreadyExists => Err(e),
        _ => Ok(()),
    }
}

enum Started {
    Ready(Client),
    Retry,
}

/// Polls the lockfile until `daemon.lock` is held and the daemon answers,
/// until `child` fails, or until `deadline`.
async fn wait_until_ready(
    home: &Path,
    expected: &str,
    mut child: Child,
    daemon_bin: &Path,
    log: &Path,
    deadline: Instant,
    http: &reqwest::Client,
) -> Result<Started, EnsureError> {
    let mut lost = false;
    let mut absent_since: Option<Instant> = None;
    loop {
        let held = probe_instance_lock(home).await? == LockProbe::Held;
        let current = if held {
            lockfile_async(home).await?
        } else {
            None
        };
        if let Some(info) = &current {
            if let Some(client) = connect(info, expected, http).await? {
                return Ok(Started::Ready(client));
            }
        }
        if !lost {
            let exited = child
                .try_wait()
                .map_err(io_error("could not wait for", daemon_bin))?;
            if let Some(status) = exited {
                if status.code() != Some(EXIT_ALREADY_RUNNING) {
                    return Err(EnsureError::Exited {
                        bin: daemon_bin.to_owned(),
                        status,
                        log: log.to_owned(),
                    });
                }
                lost = true;
            }
        }
        let now = Instant::now();
        if lost && current.is_none() {
            let since = *absent_since.get_or_insert(now);
            if now - since >= LOSER_SETTLE || now >= deadline {
                return Ok(Started::Retry);
            }
        } else {
            absent_since = None;
            if now >= deadline {
                return Err(EnsureError::StartTimeout {
                    log: log.to_owned(),
                });
            }
        }
        tokio::time::sleep(POLL).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_that_cannot_be_created_is_named() {
        let tmp = tempfile::tempdir().unwrap();
        let blocked = tmp.path().join("a-file");
        fs::write(&blocked, b"").unwrap();
        let log = log_path(&blocked.join("home"));

        let err = open_log(&log).expect_err("the home cannot be created");

        assert!(
            matches!(&err, EnsureError::Io { path, .. } if *path == blocked),
            "{err:?}"
        );
        let text = err.to_string();
        assert!(
            text.starts_with(&format!("could not create {}: ", blocked.display())),
            "{text}"
        );
    }

    #[cfg(unix)]
    #[test]
    fn eperm_on_kill_zero_is_not_alive() {
        use rustix::io::Errno;
        assert!(check_kill_result(Ok(())));
        assert!(!check_kill_result(Err(Errno::PERM)));
        assert!(!check_kill_result(Err(Errno::SRCH)));
    }

    #[test]
    fn proc_stat_state_handles_spaces_and_parens_in_comm() {
        assert_eq!(
            parse_proc_stat_state("1234 (weird (comm) name) S 1 2 3"),
            Some('S')
        );
        assert_eq!(parse_proc_stat_state("1234 (smithagentsd) Z 1"), Some('Z'));
        assert_eq!(parse_proc_stat_state("malformed"), None);
    }
}
