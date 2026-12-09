//! Remote SSH control plane subcommands for `smithagentsd`.
//!
//! Each subcommand replaces brittle POSIX shell logic with safe Rust and emits
//! single-line JSON (optionally framed with `BEGIN <nonce>` / `END <nonce>`
//! when `--sentinel <nonce>` is given).

use std::ffi::{OsStr, OsString};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitCode, Stdio};
use std::time::{Duration, Instant};

use serde::Serialize;
use smithagents_core::daemon::{lockfile_path, read_lockfile, DaemonInfo, DaemonVersion};
use smithagents_plugin_host::CommandFinder;
use smithagents_server::paths::Paths;

const EXIT_USAGE: u8 = 2;
const EXIT_ALREADY_RUNNING: i32 = 3;
const CONTROL_LOCK_WAIT: Duration = Duration::from_secs(5);
const CONTROL_LOCK_POLL: Duration = Duration::from_millis(50);
const STALE_LOCK_DIR_AGE: Duration = Duration::from_secs(2);
const DAEMON_LOCK_FILE: &str = "daemon.lock";
const CONTROL_LOCK_FILE: &str = "control.lock";
const CONTROL_LOCK_DIR: &str = "control.lock.d";
const MAX_LOCKFILE_BYTES: u64 = 4096;
const LOG_ROTATE_BYTES: u64 = 10 * 1024 * 1024;
const LOG_READ_TAIL_BYTES: usize = 256 * 1024;
const LOG_READ_MAX_LINES: usize = 200;
const START_LOG_TAIL_BYTES: usize = 8192;
const START_LOG_MAX_LINES: usize = 20;
const STOP_TERM_WAIT: Duration = Duration::from_secs(15);
const STOP_KILL_WAIT: Duration = Duration::from_secs(2);
const POLL_STEP: Duration = Duration::from_millis(200);
const START_WAIT: Duration = Duration::from_secs(10);
const PROBE_TIMEOUT: Duration = Duration::from_secs(3);
const LOGIN_PATH_TIMEOUT: Duration = Duration::from_secs(5);
const TOOL_VERSION_TIMEOUT: Duration = Duration::from_secs(5);
const TOOL_VERSION_BYTES: usize = 4096;
const DEFAULT_MOUNT_TABLE: &str = "/proc/self/mountinfo";
const FIXED_DIRS: [&str; 2] = ["/opt/homebrew/bin", "/usr/local/bin"];

const SUBCOMMANDS: [&str; 7] = [
    "status",
    "stop",
    "log",
    "tools",
    "start",
    "activate",
    "verify-copy",
];

const WRAPPER_FLAGS: [&str; 8] = [
    "--claude-bin",
    "--agy-bin",
    "--codex-bin",
    "--work-bin",
    "--git-bin",
    "--docker-bin",
    "--box-bin",
    "--sbx-bin",
];

/// Dispatches a remote management subcommand if present, ignoring leading
/// `--*-bin <value>` wrapper flags prepended by test harnesses.
pub fn try_dispatch(args: &[OsString]) -> Option<ExitCode> {
    let mut idx = 0;
    while let Some(flag) = args.get(idx).and_then(|s| s.to_str()) {
        if WRAPPER_FLAGS.contains(&flag) && idx + 1 < args.len() {
            idx += 2;
        } else {
            break;
        }
    }
    let subcmd = args.get(idx)?.to_str()?;
    if !SUBCOMMANDS.contains(&subcmd) {
        return None;
    }
    let rest = &args[idx + 1..];
    Some(run_subcommand(subcmd, rest))
}

fn run_subcommand(subcmd: &str, args: &[OsString]) -> ExitCode {
    let res = match subcmd {
        "status" => cmd_status(args),
        "stop" => cmd_stop(args),
        "log" => cmd_log(args),
        "tools" => cmd_tools(args),
        "start" => cmd_start(args),
        "activate" => cmd_activate(args),
        "verify-copy" => cmd_verify_copy(args),
        _ => Err(CliError::Usage(format!("unknown subcommand '{subcmd}'"))),
    };
    match res {
        Ok(code) => code,
        Err(CliError::Usage(msg)) => {
            eprintln!("smithagentsd {subcmd}: {msg}");
            ExitCode::from(EXIT_USAGE)
        }
        Err(CliError::Fatal(msg)) => {
            eprintln!("smithagentsd {subcmd}: {msg}");
            ExitCode::FAILURE
        }
    }
}

enum CliError {
    Usage(String),
    Fatal(String),
}

fn emit_json<T: Serialize>(sentinel: Option<&str>, payload: &T) -> Result<ExitCode, CliError> {
    let line = serde_json::to_string(payload).map_err(|e| CliError::Fatal(e.to_string()))?;
    let mut out = io::stdout().lock();
    if let Some(nonce) = sentinel {
        writeln!(out, "BEGIN {nonce}").map_err(|e| CliError::Fatal(e.to_string()))?;
        writeln!(out, "{line}").map_err(|e| CliError::Fatal(e.to_string()))?;
        writeln!(out, "END {nonce}").map_err(|e| CliError::Fatal(e.to_string()))?;
    } else {
        writeln!(out, "{line}").map_err(|e| CliError::Fatal(e.to_string()))?;
    }
    let _ = out.flush();
    Ok(ExitCode::SUCCESS)
}

fn next_val<'a>(
    iter: &mut std::slice::Iter<'a, OsString>,
    flag: &str,
) -> Result<&'a OsStr, CliError> {
    match iter.next() {
        Some(v) if !v.is_empty() => Ok(v.as_os_str()),
        _ => Err(CliError::Usage(format!("{flag} needs a value"))),
    }
}

fn next_str<'a>(
    iter: &mut std::slice::Iter<'a, OsString>,
    flag: &str,
) -> Result<&'a str, CliError> {
    next_val(iter, flag)?
        .to_str()
        .ok_or_else(|| CliError::Usage(format!("{flag} must be valid UTF-8")))
}

fn resolve_remote_home(raw: Option<PathBuf>) -> Result<PathBuf, String> {
    let raw = raw.ok_or_else(|| "--home is required".to_owned())?;
    let raw_str = raw
        .to_str()
        .ok_or_else(|| "the home directory must be a UTF-8 path".to_owned())?;
    let expanded = if let Some(rest) = raw_str.strip_prefix("~/") {
        let user_home = std::env::var_os("HOME").filter(|h| !h.is_empty());
        let Some(user_home) = user_home else {
            return Err("HOME is not set".to_owned());
        };
        let user_home = PathBuf::from(user_home);
        if !user_home.is_absolute() {
            return Err("HOME is not an absolute path".to_owned());
        }
        user_home.join(rest)
    } else {
        raw
    };
    if !expanded.is_absolute() {
        return Err("the home directory is not an absolute path".to_owned());
    }
    Ok(expanded)
}

#[derive(Serialize)]
struct StatusResponse {
    running: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    lock: Option<DaemonInfo>,
}

#[derive(Serialize)]
struct StopResponse {
    #[serde(skip_serializing_if = "Option::is_none")]
    stopped: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    operation_in_progress: Option<bool>,
}

#[derive(Serialize)]
struct LogResponse {
    bytes: u64,
    lines: Vec<String>,
}

#[derive(Serialize)]
struct ToolEntry {
    name: &'static str,
    path: String,
    version_line: Option<String>,
}

#[derive(Serialize)]
struct ToolsResponse {
    tools: Vec<ToolEntry>,
}

#[derive(Serialize)]
struct StartResponse {
    #[serde(skip_serializing_if = "Option::is_none")]
    started: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    lock: Option<DaemonInfo>,
    #[serde(skip_serializing_if = "Option::is_none")]
    exit: Option<Option<i32>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    log: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    operation_in_progress: Option<bool>,
}

#[derive(Serialize)]
struct ActivateResponse {
    #[serde(skip_serializing_if = "Option::is_none")]
    stopped: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    moved: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    not_ours: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    failed: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    started: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    lock: Option<DaemonInfo>,
    #[serde(skip_serializing_if = "Option::is_none")]
    exit: Option<Option<i32>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    log: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    operation_in_progress: Option<bool>,
}

#[derive(Serialize)]
struct VerifyCopyResponse {
    copied: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    failed: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    got: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    not_ours: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    operation_in_progress: Option<bool>,
}

// ---- Subcommand Handlers ----------------------------------------------------

fn cmd_status(args: &[OsString]) -> Result<ExitCode, CliError> {
    let mut home = None;
    let mut sentinel = None;
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        match arg.to_str() {
            Some("--home") => home = Some(PathBuf::from(next_val(&mut iter, "--home")?)),
            Some("--sentinel") => sentinel = Some(next_str(&mut iter, "--sentinel")?.to_owned()),
            _ => return Err(CliError::Usage(format!("unknown argument {arg:?}"))),
        }
    }
    let home = resolve_remote_home(home).map_err(CliError::Usage)?;
    let running = probe_running_daemon(&home);
    emit_json(
        sentinel.as_deref(),
        &StatusResponse {
            running: running.is_some(),
            lock: running,
        },
    )
}

fn cmd_stop(args: &[OsString]) -> Result<ExitCode, CliError> {
    let mut home = None;
    let mut sentinel = None;
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        match arg.to_str() {
            Some("--home") => home = Some(PathBuf::from(next_val(&mut iter, "--home")?)),
            Some("--sentinel") => sentinel = Some(next_str(&mut iter, "--sentinel")?.to_owned()),
            _ => return Err(CliError::Usage(format!("unknown argument {arg:?}"))),
        }
    }
    let home = resolve_remote_home(home).map_err(CliError::Usage)?;
    let _lock = match ControlLock::acquire(&home, CONTROL_LOCK_WAIT) {
        Ok(lock) => lock,
        Err(ControlLockError::Busy) => {
            return emit_json(
                sentinel.as_deref(),
                &StopResponse {
                    stopped: None,
                    operation_in_progress: Some(true),
                },
            );
        }
        Err(ControlLockError::RunDir(_)) => {
            // If `run/` does not exist or cannot be made, nothing can be running there.
            if probe_running_daemon(&home).is_none() {
                return emit_json(
                    sentinel.as_deref(),
                    &StopResponse {
                        stopped: Some(true),
                        operation_in_progress: None,
                    },
                );
            }
            return emit_json(
                sentinel.as_deref(),
                &StopResponse {
                    stopped: Some(false),
                    operation_in_progress: None,
                },
            );
        }
    };
    let stopped = stop_running_daemon(&home);
    emit_json(
        sentinel.as_deref(),
        &StopResponse {
            stopped: Some(stopped),
            operation_in_progress: None,
        },
    )
}

fn cmd_log(args: &[OsString]) -> Result<ExitCode, CliError> {
    let mut home = None;
    let mut sentinel = None;
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        match arg.to_str() {
            Some("--home") => home = Some(PathBuf::from(next_val(&mut iter, "--home")?)),
            Some("--sentinel") => sentinel = Some(next_str(&mut iter, "--sentinel")?.to_owned()),
            _ => return Err(CliError::Usage(format!("unknown argument {arg:?}"))),
        }
    }
    let home = resolve_remote_home(home).map_err(CliError::Usage)?;
    let log_path = Paths { home }.run_dir().join("daemon.log");
    let (bytes, lines) = read_daemon_log_tail(&log_path);
    emit_json(sentinel.as_deref(), &LogResponse { bytes, lines })
}

fn cmd_tools(args: &[OsString]) -> Result<ExitCode, CliError> {
    let mut fixed_dirs: Vec<PathBuf> = Vec::new();
    let mut sentinel = None;
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        match arg.to_str() {
            Some("--fixed-dir") => {
                fixed_dirs.push(PathBuf::from(next_val(&mut iter, "--fixed-dir")?))
            }
            Some("--sentinel") => sentinel = Some(next_str(&mut iter, "--sentinel")?.to_owned()),
            _ => return Err(CliError::Usage(format!("unknown argument {arg:?}"))),
        }
    }
    let login_path = resolve_login_path();
    let tools = discover_tools(&login_path, &fixed_dirs);
    emit_json(sentinel.as_deref(), &ToolsResponse { tools })
}

fn cmd_start(args: &[OsString]) -> Result<ExitCode, CliError> {
    let mut home = None;
    let mut listen = None;
    let mut sentinel = None;
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        match arg.to_str() {
            Some("--home") => home = Some(PathBuf::from(next_val(&mut iter, "--home")?)),
            Some("--listen") => {
                let raw = next_str(&mut iter, "--listen")?;
                let addr: SocketAddr = raw
                    .parse()
                    .map_err(|_| CliError::Usage(format!("invalid --listen address '{raw}'")))?;
                listen = Some(addr);
            }
            Some("--sentinel") => sentinel = Some(next_str(&mut iter, "--sentinel")?.to_owned()),
            _ => return Err(CliError::Usage(format!("unknown argument {arg:?}"))),
        }
    }
    let home = resolve_remote_home(home).map_err(CliError::Usage)?;
    let _lock = match ControlLock::acquire(&home, CONTROL_LOCK_WAIT) {
        Ok(lock) => lock,
        Err(ControlLockError::Busy) => {
            return emit_json(
                sentinel.as_deref(),
                &StartResponse {
                    started: None,
                    lock: None,
                    exit: None,
                    log: None,
                    operation_in_progress: Some(true),
                },
            );
        }
        Err(ControlLockError::RunDir(e)) => {
            return emit_json(
                sentinel.as_deref(),
                &StartResponse {
                    started: Some(false),
                    lock: None,
                    exit: Some(Some(1)),
                    log: Some(vec![format!("mkdir: {e}")]),
                    operation_in_progress: None,
                },
            );
        }
    };
    let resp = start_under_lock(&home, listen);
    emit_json(sentinel.as_deref(), &resp)
}

fn cmd_activate(args: &[OsString]) -> Result<ExitCode, CliError> {
    let mut home = None;
    let mut listen = None;
    let mut mount_table = PathBuf::from(DEFAULT_MOUNT_TABLE);
    let mut sentinel = None;
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        match arg.to_str() {
            Some("--home") => home = Some(PathBuf::from(next_val(&mut iter, "--home")?)),
            Some("--listen") => {
                let raw = next_str(&mut iter, "--listen")?;
                let addr: SocketAddr = raw
                    .parse()
                    .map_err(|_| CliError::Usage(format!("invalid --listen address '{raw}'")))?;
                listen = Some(addr);
            }
            Some("--mount-table") => {
                mount_table = PathBuf::from(next_val(&mut iter, "--mount-table")?)
            }
            Some("--sentinel") => sentinel = Some(next_str(&mut iter, "--sentinel")?.to_owned()),
            _ => return Err(CliError::Usage(format!("unknown argument {arg:?}"))),
        }
    }
    let home = resolve_remote_home(home).map_err(CliError::Usage)?;
    let _lock = match ControlLock::acquire(&home, CONTROL_LOCK_WAIT) {
        Ok(lock) => lock,
        Err(ControlLockError::Busy) => {
            return emit_json(
                sentinel.as_deref(),
                &ActivateResponse {
                    stopped: None,
                    moved: None,
                    not_ours: None,
                    failed: None,
                    started: None,
                    lock: None,
                    exit: None,
                    log: None,
                    operation_in_progress: Some(true),
                },
            );
        }
        Err(ControlLockError::RunDir(e)) => {
            return emit_json(
                sentinel.as_deref(),
                &ActivateResponse {
                    stopped: None,
                    moved: Some(false),
                    not_ours: None,
                    failed: Some(format!("mkdir: {e}")),
                    started: None,
                    lock: None,
                    exit: None,
                    log: None,
                    operation_in_progress: None,
                },
            );
        }
    };
    let resp = activate_under_lock(&home, listen, &mount_table);
    emit_json(sentinel.as_deref(), &resp)
}

fn cmd_verify_copy(args: &[OsString]) -> Result<ExitCode, CliError> {
    let mut home = None;
    let mut expected_version = None;
    let mut expected_entries: Option<usize> = None;
    let mut mount_table = PathBuf::from(DEFAULT_MOUNT_TABLE);
    let mut lock_held = false;
    let mut sentinel = None;
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        match arg.to_str() {
            Some("--home") => home = Some(PathBuf::from(next_val(&mut iter, "--home")?)),
            Some("--version") => {
                expected_version = Some(next_str(&mut iter, "--version")?.to_owned())
            }
            Some("--entries") => {
                let raw = next_str(&mut iter, "--entries")?;
                let parsed = raw
                    .parse::<usize>()
                    .map_err(|_| CliError::Usage(format!("invalid --entries '{raw}'")))?;
                expected_entries = Some(parsed);
            }
            Some("--mount-table") => {
                mount_table = PathBuf::from(next_val(&mut iter, "--mount-table")?)
            }
            Some("--lock-held") => lock_held = true,
            Some("--sentinel") => sentinel = Some(next_str(&mut iter, "--sentinel")?.to_owned()),
            _ => return Err(CliError::Usage(format!("unknown argument {arg:?}"))),
        }
    }
    let home = resolve_remote_home(home).map_err(CliError::Usage)?;
    let expected_version =
        expected_version.ok_or_else(|| CliError::Usage("--version is required".to_owned()))?;
    let expected_entries =
        expected_entries.ok_or_else(|| CliError::Usage("--entries is required".to_owned()))?;

    let _lock = if lock_held {
        None
    } else {
        match ControlLock::acquire(&home, CONTROL_LOCK_WAIT) {
            Ok(lock) => Some(lock),
            Err(ControlLockError::Busy) => {
                return emit_json(
                    sentinel.as_deref(),
                    &VerifyCopyResponse {
                        copied: false,
                        failed: None,
                        got: None,
                        not_ours: None,
                        operation_in_progress: Some(true),
                    },
                );
            }
            Err(ControlLockError::RunDir(e)) => {
                return emit_json(
                    sentinel.as_deref(),
                    &VerifyCopyResponse {
                        copied: false,
                        failed: Some(format!("mkdir: {e}")),
                        got: None,
                        not_ours: None,
                        operation_in_progress: None,
                    },
                );
            }
        }
    };

    let resp = verify_copy_under_lock(&home, &expected_version, expected_entries, &mount_table);
    emit_json(sentinel.as_deref(), &resp)
}

// ---- Remote Control Lock ----------------------------------------------------

enum ControlLockError {
    Busy,
    RunDir(io::Error),
}

struct ControlLock {
    _file: File,
    lock_dir: PathBuf,
    pid_file: PathBuf,
}

impl ControlLock {
    fn acquire(home: &Path, wait: Duration) -> Result<Self, ControlLockError> {
        let run_dir = Paths {
            home: home.to_path_buf(),
        }
        .run_dir();
        ensure_dir_0700(home).map_err(ControlLockError::RunDir)?;
        ensure_dir_0700(&run_dir).map_err(ControlLockError::RunDir)?;

        let lock_dir = run_dir.join(CONTROL_LOCK_DIR);
        let pid_file = lock_dir.join("pid");
        let lock_file_path = run_dir.join(CONTROL_LOCK_FILE);
        let deadline = Instant::now() + wait;

        loop {
            match fs::create_dir(&lock_dir) {
                Ok(()) => {
                    #[cfg(unix)]
                    {
                        use std::os::unix::fs::PermissionsExt;
                        let _ = fs::set_permissions(&lock_dir, fs::Permissions::from_mode(0o700));
                    }
                    let _ = fs::write(&pid_file, std::process::id().to_string());
                    match try_flock(&lock_file_path) {
                        Ok(Some(file)) => {
                            return Ok(Self {
                                _file: file,
                                lock_dir,
                                pid_file,
                            });
                        }
                        Ok(None) => {
                            let _ = fs::remove_file(&pid_file);
                            let _ = fs::remove_dir(&lock_dir);
                        }
                        Err(e) => {
                            let _ = fs::remove_file(&pid_file);
                            let _ = fs::remove_dir(&lock_dir);
                            return Err(ControlLockError::RunDir(e));
                        }
                    }
                }
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                    if clean_if_stale_lock_dir(&lock_dir, &pid_file) {
                        continue;
                    }
                }
                Err(e) => return Err(ControlLockError::RunDir(e)),
            }

            if Instant::now() >= deadline {
                return Err(ControlLockError::Busy);
            }
            std::thread::sleep(CONTROL_LOCK_POLL);
        }
    }
}

impl Drop for ControlLock {
    fn drop(&mut self) {
        if let Ok(text) = fs::read_to_string(&self.pid_file) {
            if text.trim().parse::<u32>().ok() == Some(std::process::id()) {
                let _ = fs::remove_file(&self.pid_file);
                let _ = fs::remove_dir(&self.lock_dir);
            }
        }
    }
}

fn ensure_dir_0700(dir: &Path) -> io::Result<()> {
    match fs::symlink_metadata(dir) {
        Ok(meta) => {
            if !meta.file_type().is_dir() {
                return Err(io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    "mkdir: path exists and is not a directory",
                ));
            }
            Ok(())
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            fs::create_dir_all(dir)?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(dir, fs::Permissions::from_mode(0o700))?;
            }
            Ok(())
        }
        Err(e) => Err(e),
    }
}

fn try_flock(path: &Path) -> io::Result<Option<File>> {
    let mut opts = OpenOptions::new();
    opts.read(true).write(true).create(true).truncate(false);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut opts, 0o600);
    let file = opts.open(path)?;
    let contended = fs2::lock_contended_error().raw_os_error();
    match fs2::FileExt::try_lock_exclusive(&file) {
        Ok(()) => Ok(Some(file)),
        Err(e) if e.raw_os_error() == contended => Ok(None),
        Err(e) => Err(e),
    }
}

/// Clears a lock folder nobody holds, and says whether it did. A pid file
/// naming a process that is gone is stale; so is one with no number in it
/// (empty, or not a number) and a missing pid file, each only once the
/// folder is older than `STALE_LOCK_DIR_AGE`. A number that lives is never
/// stale.
fn clean_if_stale_lock_dir(lock_dir: &Path, pid_file: &Path) -> bool {
    match fs::read_to_string(pid_file) {
        Ok(text) => match text.trim().parse::<u32>() {
            Ok(pid) if is_pid_alive(pid) => false,
            Ok(_) => remove_lock_dir(lock_dir, pid_file),
            // A holder between making the file and writing its number, or
            // one killed then: stale only once the lock is older than
            // `STALE_LOCK_DIR_AGE`, as for a missing file.
            Err(_) => lock_dir_is_old(lock_dir) && remove_lock_dir(lock_dir, pid_file),
        },
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            lock_dir_is_old(lock_dir) && remove_lock_dir(lock_dir, pid_file)
        }
        Err(_) => false,
    }
}

/// Removes a lock's pid file and its folder. Says whether the folder is gone
/// (removed here or already).
fn remove_lock_dir(lock_dir: &Path, pid_file: &Path) -> bool {
    let _ = fs::remove_file(pid_file);
    match fs::remove_dir(lock_dir) {
        Ok(()) => true,
        Err(e) => e.kind() == io::ErrorKind::NotFound,
    }
}

/// Whether `lock_dir` was last changed more than `STALE_LOCK_DIR_AGE`
/// ago. A time that cannot be read, or one ahead of the clock, is not old.
fn lock_dir_is_old(lock_dir: &Path) -> bool {
    fs::symlink_metadata(lock_dir)
        .ok()
        .and_then(|m| m.modified().ok())
        .and_then(|t| t.elapsed().ok())
        .is_some_and(|age| age > STALE_LOCK_DIR_AGE)
}

// ---- Daemon Identity, Status, Stop, Log ------------------------------------

fn probe_running_daemon(home: &Path) -> Option<DaemonInfo> {
    let json_path = lockfile_path(home);
    let meta = fs::symlink_metadata(&json_path).ok()?;
    if !meta.file_type().is_file() || meta.len() > MAX_LOCKFILE_BYTES {
        return None;
    }
    let info = read_lockfile(home).ok()??;
    if info.pid <= 1 {
        return None;
    }
    let daemon_lock = Paths {
        home: home.to_path_buf(),
    }
    .run_dir()
    .join(DAEMON_LOCK_FILE);
    if daemon_lock.exists() {
        let mut opts = OpenOptions::new();
        opts.read(true).write(true);
        if let Ok(file) = opts.open(&daemon_lock) {
            if fs2::FileExt::try_lock_exclusive(&file).is_ok() {
                // Nobody holds daemon.lock -> no live daemon owns this home.
                drop(file);
                return None;
            }
        }
    }
    is_smithagentsd_pid(info.pid).then_some(info)
}

#[cfg(unix)]
fn is_pid_alive(pid: u32) -> bool {
    let Ok(raw) = i32::try_from(pid) else {
        return false;
    };
    let Some(pid) = rustix::process::Pid::from_raw(raw) else {
        return false;
    };
    rustix::process::test_kill_process(pid).is_ok()
}

#[cfg(not(unix))]
fn is_pid_alive(_pid: u32) -> bool {
    false
}

fn is_smithagentsd_pid(pid: u32) -> bool {
    if pid <= 1 || !is_pid_alive(pid) {
        return false;
    }
    let proc_comm = PathBuf::from(format!("/proc/{pid}/comm"));
    if proc_comm.exists() {
        if let Ok(stat) = fs::read_to_string(format!("/proc/{pid}/stat")) {
            if let Some((_, after)) = stat.rsplit_once(") ") {
                if after.starts_with('Z') {
                    return false;
                }
            }
        }
        if let Ok(comm) = fs::read_to_string(&proc_comm) {
            return comm.trim_end_matches(['\n', '\r']) == "smithagentsd";
        }
        return false;
    }
    if let Ok(stat_out) = Command::new("ps")
        .args(["-p", &pid.to_string(), "-o", "stat="])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
    {
        if stat_out.status.success() {
            let stat = String::from_utf8_lossy(&stat_out.stdout);
            if stat.trim_start().starts_with('Z') {
                return false;
            }
        }
    }
    let Ok(comm_out) = Command::new("ps")
        .args(["-p", &pid.to_string(), "-o", "comm="])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
    else {
        return false;
    };
    if !comm_out.status.success() {
        return false;
    }
    let comm = String::from_utf8_lossy(&comm_out.stdout);
    let comm = comm.trim();
    comm == "smithagentsd" || comm.ends_with("/smithagentsd")
}

#[cfg(unix)]
fn send_signal(pid: u32, sig: rustix::process::Signal) {
    if let Some(pid) = i32::try_from(pid)
        .ok()
        .and_then(rustix::process::Pid::from_raw)
    {
        let _ = rustix::process::kill_process(pid, sig);
    }
}

#[cfg(not(unix))]
fn send_signal(_pid: u32, _sig: ()) {}

fn stop_running_daemon(home: &Path) -> bool {
    let Some(info) = probe_running_daemon(home) else {
        return true;
    };
    let pid = info.pid;
    #[cfg(unix)]
    send_signal(pid, rustix::process::Signal::TERM);

    let term_deadline = Instant::now() + STOP_TERM_WAIT;
    while is_smithagentsd_pid(pid) {
        if Instant::now() >= term_deadline {
            break;
        }
        std::thread::sleep(POLL_STEP);
    }
    if !is_smithagentsd_pid(pid) {
        return true;
    }

    #[cfg(unix)]
    send_signal(pid, rustix::process::Signal::KILL);

    let kill_deadline = Instant::now() + STOP_KILL_WAIT;
    while is_smithagentsd_pid(pid) {
        if Instant::now() >= kill_deadline {
            return false;
        }
        std::thread::sleep(POLL_STEP);
    }
    true
}

fn read_daemon_log_tail(path: &Path) -> (u64, Vec<String>) {
    let Ok(mut file) = File::open(path) else {
        return (0, Vec::new());
    };
    let Ok(meta) = file.metadata() else {
        return (0, Vec::new());
    };
    let len = meta.len();
    let offset = len.saturating_sub(LOG_READ_TAIL_BYTES as u64);
    if file.seek(SeekFrom::Start(offset)).is_err() {
        return (len, Vec::new());
    }
    let mut buf = Vec::new();
    if file
        .take(LOG_READ_TAIL_BYTES as u64)
        .read_to_end(&mut buf)
        .is_err()
    {
        return (len, Vec::new());
    }
    let text = String::from_utf8_lossy(&buf);
    let mut lines: Vec<String> = text
        .lines()
        .map(|l| l.trim_end_matches('\r').to_owned())
        .collect();
    // Drop partial first line when we sought into the middle of the file.
    if offset > 0 && !lines.is_empty() {
        lines.remove(0);
    }
    lines.retain(|l| !l.is_empty());
    let keep = lines.len().saturating_sub(LOG_READ_MAX_LINES);
    lines.drain(..keep);
    (len, lines)
}

fn read_start_failure_log(path: &Path) -> Vec<String> {
    let Ok(mut file) = File::open(path) else {
        return Vec::new();
    };
    let Ok(meta) = file.metadata() else {
        return Vec::new();
    };
    let offset = meta.len().saturating_sub(START_LOG_TAIL_BYTES as u64);
    if file.seek(SeekFrom::Start(offset)).is_err() {
        return Vec::new();
    }
    let mut buf = Vec::new();
    if file
        .take(START_LOG_TAIL_BYTES as u64)
        .read_to_end(&mut buf)
        .is_err()
    {
        return Vec::new();
    }
    let text = String::from_utf8_lossy(&buf);
    let mut lines: Vec<String> = text
        .lines()
        .map(|l| l.trim_end_matches('\r').to_owned())
        .filter(|l| !l.is_empty())
        .collect();
    let keep = lines.len().saturating_sub(START_LOG_MAX_LINES);
    lines.drain(..keep);
    lines
}

// ---- Login PATH & Tool Discovery --------------------------------------------

fn resolve_login_path() -> String {
    let fallback = std::env::var("PATH").unwrap_or_default();
    let Some(shell) = std::env::var("SHELL").ok().filter(|s| !s.is_empty()) else {
        return fallback;
    };
    let shell_name = Path::new(&shell)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("");
    let mut cmd = Command::new(&shell);
    cmd.stdout(Stdio::piped()).stderr(Stdio::null());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    let piped_input: Option<&[u8]> = match shell_name {
        "csh" | "tcsh" => {
            cmd.arg("-l").stdin(Stdio::piped());
            Some(b"echo \"\"\nprintf \"smithagents_path=\"\nprintenv PATH\n")
        }
        "fish" => {
            cmd.args([
                "-l",
                "-c",
                "echo \"\"; printf \"smithagents_path=\"; printenv PATH",
            ])
            .stdin(Stdio::null());
            None
        }
        _ => {
            cmd.args(["-lc", "echo; printf \"smithagents_path=%s\\n\" \"$PATH\""])
                .stdin(Stdio::null());
            None
        }
    };
    let Ok(mut child) = cmd.spawn() else {
        return fallback;
    };
    if let Some(input) = piped_input {
        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(input);
        }
    }
    let Some(stdout) = child.stdout.take() else {
        kill_and_reap(&mut child);
        return fallback;
    };
    let output = read_child_bounded(&mut child, stdout, LOGIN_PATH_TIMEOUT, 64 * 1024);
    let Some((status, bytes)) = output else {
        return fallback;
    };
    if !status.success() {
        return fallback;
    }
    let text = String::from_utf8_lossy(&bytes);
    text.lines()
        .rev()
        .find_map(|line| line.strip_prefix("smithagents_path="))
        .map(str::trim_end)
        .filter(|p| !p.is_empty())
        .map_or(fallback, str::to_owned)
}

fn discover_tools(login_path: &str, fixed_dirs: &[PathBuf]) -> Vec<ToolEntry> {
    let var = |name: &str| std::env::var_os(name).filter(|v| !v.is_empty());
    let home = var("HOME").map(PathBuf::from);
    let mise_data = var("MISE_DATA_DIR")
        .map(PathBuf::from)
        .or_else(|| var("XDG_DATA_HOME").map(|d| PathBuf::from(d).join("mise")))
        .or_else(|| home.as_ref().map(|h| h.join(".local/share/mise")));

    let mut login_dirs: Vec<PathBuf> = std::env::split_paths(login_path)
        .filter(|d| d.is_absolute())
        .collect();
    let mut finder_dirs = login_dirs.clone();
    if let Some(mise) = mise_data {
        finder_dirs.push(mise.join("shims"));
    }
    if fixed_dirs.is_empty() {
        for dir in FIXED_DIRS {
            finder_dirs.push(PathBuf::from(dir));
        }
    } else {
        finder_dirs.extend(fixed_dirs.iter().cloned());
    }
    if let Some(h) = home {
        finder_dirs.push(h.join(".local/bin"));
    }

    let finder = CommandFinder::new(finder_dirs.clone());
    let finder_path_env = join_paths(&finder_dirs);
    login_dirs.dedup();
    let login_path_env = join_paths(&login_dirs);

    ["git", "mise", "claude", "agy", "codex"]
        .into_iter()
        .map(|name| {
            let (path, search_env) = if name == "git" {
                (find_on_path(&login_dirs, name), login_path_env.as_str())
            } else {
                (finder.find(name), finder_path_env.as_str())
            };
            let Some(path) = path else {
                return ToolEntry {
                    name,
                    path: String::new(),
                    version_line: None,
                };
            };
            let version_line = run_tool_version(name, &path, search_env);
            ToolEntry {
                name,
                path: path.to_string_lossy().into_owned(),
                version_line,
            }
        })
        .collect()
}

fn join_paths(dirs: &[PathBuf]) -> String {
    std::env::join_paths(dirs)
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default()
}

fn find_on_path(dirs: &[PathBuf], name: &str) -> Option<PathBuf> {
    for dir in dirs {
        let candidate = dir.join(name);
        if is_executable_file(&candidate) {
            return Some(candidate);
        }
    }
    None
}

#[cfg(unix)]
fn is_executable_file(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    fs::metadata(path).is_ok_and(|meta| meta.is_file() && (meta.permissions().mode() & 0o111) != 0)
}

#[cfg(not(unix))]
fn is_executable_file(path: &Path) -> bool {
    fs::metadata(path).is_ok_and(|meta| meta.is_file())
}

fn run_tool_version(name: &str, path: &Path, path_env: &str) -> Option<String> {
    let mut cmd = Command::new(path);
    cmd.arg("--version")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .env("PATH", path_env)
        .env("MISE_DISABLE_UPDATE_WARNING", "1")
        .env("MISE_STATE_DIR", "/dev/null/mise")
        .env("MISE_NOT_FOUND_AUTO_INSTALL", "false")
        .env("CODEX_HOME", "/dev/null/codex");
    if name == "agy" {
        cmd.env("AGY_CLI_DISABLE_AUTO_UPDATE", "true");
    }
    #[cfg(unix)]
    {
        cmd.current_dir("/");
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    let mut child = cmd.spawn().ok()?;
    let stdout = child.stdout.take()?;
    let (status, bytes) =
        read_child_bounded(&mut child, stdout, TOOL_VERSION_TIMEOUT, TOOL_VERSION_BYTES)?;
    if !status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&bytes);
    text.lines()
        .next()
        .map(|l| l.trim_end_matches('\r').to_owned())
        .filter(|l| !l.is_empty())
}

fn read_child_bounded(
    child: &mut Child,
    mut stdout: std::process::ChildStdout,
    timeout: Duration,
    max_bytes: usize,
) -> Option<(std::process::ExitStatus, Vec<u8>)> {
    let reader = std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = (&mut stdout).take(max_bytes as u64).read_to_end(&mut buf);
        buf
    });
    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(20)),
            _ => {
                kill_and_reap(child);
                let _ = reader.join();
                return None;
            }
        }
    };
    let bytes = reader.join().ok()?;
    Some((status, bytes))
}

fn kill_and_reap(child: &mut Child) {
    #[cfg(unix)]
    if let Some(pid) = i32::try_from(child.id())
        .ok()
        .and_then(rustix::process::Pid::from_raw)
    {
        let _ = rustix::process::kill_process_group(pid, rustix::process::Signal::KILL);
    }
    let _ = child.kill();
    let _ = child.wait();
}

// ---- Start & Activate -------------------------------------------------------

fn start_failed(exit: Option<i32>, log: Vec<String>) -> StartResponse {
    StartResponse {
        started: Some(false),
        lock: None,
        exit: Some(exit),
        log: Some(log),
        operation_in_progress: None,
    }
}

fn open_daemon_log(
    run_dir: &Path,
    log_path: &Path,
) -> Result<(fs::File, fs::File), Box<StartResponse>> {
    if let Err(e) = ensure_dir_0700(run_dir) {
        return Err(Box::new(start_failed(Some(1), vec![format!("mkdir: {e}")])));
    }
    if let Ok(meta) = fs::metadata(log_path) {
        if meta.len() > LOG_ROTATE_BYTES {
            let _ = fs::rename(log_path, run_dir.join("daemon.log.1"));
        }
    }
    let mut log_opts = OpenOptions::new();
    log_opts.create(true).append(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut log_opts, 0o600);
    let log_file = log_opts
        .open(log_path)
        .map_err(|e| Box::new(start_failed(Some(1), vec![format!("open daemon.log: {e}")])))?;
    let log_err = log_file.try_clone().map_err(|e| {
        Box::new(start_failed(
            Some(1),
            vec![format!("clone daemon.log: {e}")],
        ))
    })?;
    Ok((log_file, log_err))
}

fn spawn_daemon_child(
    home: &Path,
    listen: Option<SocketAddr>,
    login_path: &str,
    log_file: fs::File,
    log_err: fs::File,
) -> Result<Child, io::Error> {
    let daemon_bin = home.join("bin").join("smithagentsd");
    let mut daemon_args: Vec<OsString> = vec![
        "--home".into(),
        home.as_os_str().to_owned(),
        "--no-idle-exit".into(),
    ];
    if let Some(addr) = listen {
        daemon_args.push("--listen".into());
        daemon_args.push(addr.to_string().into());
    }
    let mut cmd = if should_use_systemd_scope() {
        let mut c = Command::new("systemd-run");
        c.args(["--user", "--scope", "--quiet", "--"])
            .arg(&daemon_bin)
            .args(&daemon_args);
        c
    } else {
        let mut c = Command::new(&daemon_bin);
        c.args(&daemon_args);
        c
    };
    cmd.env("PATH", login_path)
        .stdin(Stdio::null())
        .stdout(Stdio::from(log_file))
        .stderr(Stdio::from(log_err));
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    cmd.spawn()
}

fn wait_for_daemon_start(home: &Path, log_path: &Path, mut child: Option<Child>) -> StartResponse {
    let deadline = Instant::now() + START_WAIT;
    loop {
        if let Some(info) = probe_running_daemon(home) {
            return StartResponse {
                started: Some(true),
                lock: Some(info),
                exit: None,
                log: None,
                operation_in_progress: None,
            };
        }
        if let Some(c) = child.as_mut() {
            if let Ok(Some(status)) = c.try_wait() {
                child = None;
                if status.code() != Some(EXIT_ALREADY_RUNNING) {
                    return start_failed(status.code(), read_start_failure_log(log_path));
                }
            }
        }
        if Instant::now() >= deadline {
            return start_failed(None, read_start_failure_log(log_path));
        }
        std::thread::sleep(POLL_STEP);
    }
}

fn start_under_lock(home: &Path, listen: Option<SocketAddr>) -> StartResponse {
    if let Some(info) = probe_running_daemon(home) {
        return StartResponse {
            started: Some(true),
            lock: Some(info),
            exit: None,
            log: None,
            operation_in_progress: None,
        };
    }
    let run_dir = Paths {
        home: home.to_path_buf(),
    }
    .run_dir();
    let log_path = run_dir.join("daemon.log");
    let (log_file, log_err) = match open_daemon_log(&run_dir, &log_path) {
        Ok(files) => files,
        Err(resp) => return *resp,
    };
    let login_path = resolve_login_path();
    let child = match spawn_daemon_child(home, listen, &login_path, log_file, log_err) {
        Ok(c) => c,
        Err(e) => {
            let mut log = read_start_failure_log(&log_path);
            log.push(format!("spawn smithagentsd: {e}"));
            return start_failed(Some(127), log);
        }
    };
    wait_for_daemon_start(home, &log_path, Some(child))
}

fn should_use_systemd_scope() -> bool {
    #[cfg(not(unix))]
    {
        false
    }
    #[cfg(unix)]
    {
        let uid = rustix::process::geteuid().as_raw();
        let linger_ok = run_probe_command(
            "busctl",
            &[
                "--timeout=2",
                "get-property",
                "org.freedesktop.login1",
                &format!("/org/freedesktop/login1/user/_{uid}"),
                "org.freedesktop.login1.User",
                "Linger",
            ],
        )
        .is_some_and(|out| out.trim() == "b true");
        if !linger_ok {
            return false;
        }
        run_probe_command(
            "systemd-run",
            &["--user", "--scope", "--quiet", "--", "true"],
        )
        .is_some()
    }
}

fn run_probe_command(program: &str, args: &[&str]) -> Option<String> {
    let mut cmd = Command::new(program);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    let mut child = cmd.spawn().ok()?;
    let stdout = child.stdout.take()?;
    let (status, bytes) = read_child_bounded(&mut child, stdout, PROBE_TIMEOUT, 4096)?;
    status
        .success()
        .then(|| String::from_utf8_lossy(&bytes).into_owned())
}

// ---- Directory Ownership & Mount Validation ("ours") ------------------------

#[derive(PartialEq, Eq)]
enum OursCheck {
    Ours,
    NotOurs,
    CannotTellMounts,
}

fn check_ours(dir: &Path, mount_table: &Path) -> OursCheck {
    let meta = match fs::symlink_metadata(dir) {
        Ok(m) => m,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return OursCheck::Ours,
        Err(_) => return OursCheck::NotOurs,
    };
    if meta.file_type().is_symlink() || !meta.file_type().is_dir() {
        return OursCheck::NotOurs;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return OursCheck::NotOurs;
    };
    for entry in entries {
        let Ok(entry) = entry else {
            return OursCheck::NotOurs;
        };
        let Ok(emeta) = fs::symlink_metadata(entry.path()) else {
            return OursCheck::NotOurs;
        };
        let name = entry.file_name();
        match name.to_str() {
            Some("smithagentsd") => {
                if emeta.file_type().is_symlink() || !emeta.file_type().is_file() {
                    return OursCheck::NotOurs;
                }
            }
            Some("plugins") => {
                if emeta.file_type().is_symlink() || !emeta.file_type().is_dir() {
                    return OursCheck::NotOurs;
                }
            }
            _ => return OursCheck::NotOurs,
        }
    }
    check_mounts_under(dir, mount_table)
}

fn check_mounts_under(dir: &Path, mount_table: &Path) -> OursCheck {
    if mount_table.exists() {
        let Ok(canon) = fs::canonicalize(dir) else {
            return OursCheck::CannotTellMounts;
        };
        let Ok(table) = fs::read_to_string(mount_table) else {
            return OursCheck::CannotTellMounts;
        };
        let canon_str = canon.to_string_lossy();
        let mut saw_ancestor = false;
        for line in table.lines() {
            let mut fields = line.split_whitespace();
            let Some(raw_mp) = fields.nth(4) else {
                continue;
            };
            let mp = unescape_mountinfo(raw_mp);
            if mp == canon_str || mp.starts_with(&format!("{canon_str}/")) {
                return OursCheck::NotOurs;
            }
            if mp == "/" || canon_str.starts_with(&format!("{mp}/")) {
                saw_ancestor = true;
            }
        }
        return if saw_ancestor {
            OursCheck::Ours
        } else {
            OursCheck::CannotTellMounts
        };
    }

    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let Ok(dir_meta) = fs::symlink_metadata(dir) else {
            return OursCheck::CannotTellMounts;
        };
        let dir_dev = dir_meta.dev();
        let parent = dir.parent().unwrap_or(dir);
        let Ok(parent_meta) = fs::symlink_metadata(parent) else {
            return OursCheck::CannotTellMounts;
        };
        if parent_meta.dev() != dir_dev {
            return OursCheck::NotOurs;
        }
        match walk_dev_matches(dir, dir_dev) {
            Ok(true) => OursCheck::Ours,
            Ok(false) => OursCheck::NotOurs,
            Err(()) => OursCheck::CannotTellMounts,
        }
    }
    #[cfg(not(unix))]
    {
        OursCheck::Ours
    }
}

#[cfg(unix)]
fn walk_dev_matches(dir: &Path, expected_dev: u64) -> Result<bool, ()> {
    use std::os::unix::fs::MetadataExt;
    let Ok(entries) = fs::read_dir(dir) else {
        return Err(());
    };
    for entry in entries {
        let Ok(entry) = entry else {
            return Err(());
        };
        let path = entry.path();
        let Ok(meta) = fs::symlink_metadata(&path) else {
            return Err(());
        };
        if meta.file_type().is_dir() && !meta.file_type().is_symlink() {
            if meta.dev() != expected_dev {
                return Ok(false);
            }
            if !walk_dev_matches(&path, expected_dev)? {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

fn unescape_mountinfo(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\\' && i + 3 < bytes.len() {
            let oct = &bytes[i + 1..i + 4];
            if oct.iter().all(|b| (b'0'..=b'7').contains(b)) {
                if let Ok(oct_str) = std::str::from_utf8(oct) {
                    if let Ok(val) = u8::from_str_radix(oct_str, 8) {
                        out.push(val as char);
                        i += 4;
                        continue;
                    }
                }
            }
        }
        out.push(bytes[i] as char);
        i += 1;
    }
    out
}

fn activate_precheck(home: &Path, mount_table: &Path) -> Option<ActivateResponse> {
    let bin = home.join("bin");
    let old = home.join("bin.old");
    let new = home.join("bin.new");
    if fs::symlink_metadata(&bin).is_err()
        && fs::symlink_metadata(&old).is_ok()
        && check_ours(&old, mount_table) == OursCheck::Ours
    {
        let _ = fs::rename(&old, &bin);
    }
    let has_new_daemon = fs::symlink_metadata(new.join("smithagentsd"))
        .is_ok_and(|m| !m.file_type().is_symlink() && m.file_type().is_file());
    if !has_new_daemon {
        return Some(ActivateResponse {
            stopped: None,
            moved: Some(false),
            not_ours: None,
            failed: Some("nothing was copied there".to_owned()),
            started: None,
            lock: None,
            exit: None,
            log: None,
            operation_in_progress: None,
        });
    }
    for (name, path) in [("bin", &bin), ("bin.new", &new), ("bin.old", &old)] {
        if check_ours(path, mount_table) != OursCheck::Ours {
            return Some(ActivateResponse {
                stopped: None,
                moved: Some(false),
                not_ours: Some(name.to_owned()),
                failed: None,
                started: None,
                lock: None,
                exit: None,
                log: None,
                operation_in_progress: None,
            });
        }
    }
    None
}

fn swap_bin_dirs(
    bin: &Path,
    old: &Path,
    new: &Path,
    mount_table: &Path,
    moved_old: &mut bool,
) -> Result<(), (Option<&'static str>, String)> {
    if check_ours(old, mount_table) != OursCheck::Ours {
        return Err((Some("bin.old"), String::new()));
    }
    if fs::symlink_metadata(old).is_ok() {
        fs::remove_dir_all(old).map_err(|e| (None, e.to_string()))?;
    }
    if fs::symlink_metadata(bin).is_ok() {
        if check_ours(bin, mount_table) != OursCheck::Ours {
            return Err((Some("bin"), String::new()));
        }
        fs::rename(bin, old).map_err(|e| (None, e.to_string()))?;
        *moved_old = true;
    }
    if fs::symlink_metadata(bin).is_ok() {
        return Err((
            None,
            "the bin folder reappeared during activation".to_owned(),
        ));
    }
    if check_ours(new, mount_table) != OursCheck::Ours {
        return Err((Some("bin.new"), String::new()));
    }
    fs::rename(new, bin).map_err(|e| (None, e.to_string()))
}

fn activate_under_lock(
    home: &Path,
    listen: Option<SocketAddr>,
    mount_table: &Path,
) -> ActivateResponse {
    if let Some(resp) = activate_precheck(home, mount_table) {
        return resp;
    }
    if !stop_running_daemon(home) {
        return ActivateResponse {
            stopped: Some(false),
            moved: None,
            not_ours: None,
            failed: None,
            started: None,
            lock: None,
            exit: None,
            log: None,
            operation_in_progress: None,
        };
    }

    let bin = home.join("bin");
    let old = home.join("bin.old");
    let new = home.join("bin.new");
    let mut moved_old = false;
    if let Err((not_ours_name, reason)) =
        swap_bin_dirs(&bin, &old, &new, mount_table, &mut moved_old)
    {
        if moved_old && fs::symlink_metadata(&bin).is_err() {
            let _ = fs::rename(&old, &bin);
        }
        let start_resp = start_under_lock(home, listen);
        let failed = if not_ours_name.is_some() {
            None
        } else if reason.is_empty() {
            Some("the new daemon could not be put in place".to_owned())
        } else {
            Some(reason)
        };
        return ActivateResponse {
            stopped: Some(true),
            moved: Some(false),
            not_ours: not_ours_name.map(str::to_owned),
            failed,
            started: start_resp.started,
            lock: start_resp.lock,
            exit: start_resp.exit,
            log: start_resp.log,
            operation_in_progress: None,
        };
    }

    if moved_old && check_ours(&old, mount_table) == OursCheck::Ours {
        let _ = fs::remove_dir_all(&old);
    }

    let start_resp = start_under_lock(home, listen);
    ActivateResponse {
        stopped: Some(true),
        moved: Some(true),
        not_ours: None,
        failed: None,
        started: start_resp.started,
        lock: start_resp.lock,
        exit: start_resp.exit,
        log: start_resp.log,
        operation_in_progress: None,
    }
}

fn verify_copy_under_lock(
    home: &Path,
    expected_version: &str,
    expected_entries: usize,
    mount_table: &Path,
) -> VerifyCopyResponse {
    let bin = home.join("bin");
    let old = home.join("bin.old");
    let part = home.join("bin.part");
    let new = home.join("bin.new");

    for (name, path) in [
        ("bin", &bin),
        ("bin.old", &old),
        ("bin.part", &part),
        ("bin.new", &new),
    ] {
        if fs::symlink_metadata(path).is_ok() && check_ours(path, mount_table) != OursCheck::Ours {
            return VerifyCopyResponse {
                copied: false,
                failed: None,
                got: None,
                not_ours: Some(name.to_owned()),
                operation_in_progress: None,
            };
        }
    }

    let count = match count_entries(&part) {
        Ok(c) => c,
        Err(e) => {
            let _ = fs::remove_dir_all(&part);
            return VerifyCopyResponse {
                copied: false,
                failed: Some(format!("could not count unpacked entries: {e}")),
                got: None,
                not_ours: None,
                operation_in_progress: None,
            };
        }
    };
    if count != expected_entries {
        let _ = fs::remove_dir_all(&part);
        return VerifyCopyResponse {
            copied: false,
            failed: Some("the copy was cut short".to_owned()),
            got: None,
            not_ours: None,
            operation_in_progress: None,
        };
    }

    let daemon = part.join("smithagentsd");
    let valid_file = fs::symlink_metadata(&daemon)
        .is_ok_and(|m| !m.file_type().is_symlink() && m.file_type().is_file());
    let actual_line = if valid_file {
        DaemonVersion::this_build().line()
    } else {
        String::new()
    };
    if expected_version.is_empty() || actual_line != expected_version {
        let _ = fs::remove_dir_all(&part);
        return VerifyCopyResponse {
            copied: false,
            failed: None,
            got: Some(actual_line),
            not_ours: None,
            operation_in_progress: None,
        };
    }

    if fs::symlink_metadata(&new).is_ok() {
        let _ = fs::remove_dir_all(&part);
        return VerifyCopyResponse {
            copied: false,
            failed: Some("an earlier copy could not be removed there".to_owned()),
            got: None,
            not_ours: None,
            operation_in_progress: None,
        };
    }

    if let Err(e) = fs::rename(&part, &new) {
        let _ = fs::remove_dir_all(&part);
        return VerifyCopyResponse {
            copied: false,
            failed: Some(format!("mv: {e}")),
            got: None,
            not_ours: None,
            operation_in_progress: None,
        };
    }

    VerifyCopyResponse {
        copied: true,
        failed: None,
        got: None,
        not_ours: None,
        operation_in_progress: None,
    }
}

fn count_entries(dir: &Path) -> io::Result<usize> {
    let mut total = 0usize;
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        total += 1;
        let path = entry.path();
        let meta = fs::symlink_metadata(&path)?;
        if meta.file_type().is_dir() && !meta.file_type().is_symlink() {
            total += count_entries(&path)?;
        }
    }
    Ok(total)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_home_refuses_tilde_expansion() {
        // Test resolve_remote_home directly with absolute vs unexpanded paths.
        assert_eq!(
            resolve_remote_home(Some(PathBuf::from("/tmp/sa"))).unwrap(),
            PathBuf::from("/tmp/sa")
        );
        assert!(resolve_remote_home(Some(PathBuf::from("relative"))).is_err());
        assert!(resolve_remote_home(None).is_err());
    }

    #[test]
    fn a_pid_file_with_no_number_is_stale_only_once_the_lock_is_old() {
        use std::time::SystemTime;
        let dir = tempfile::tempdir().unwrap();
        let past = SystemTime::now() - STALE_LOCK_DIR_AGE - Duration::from_secs(1);
        let ahead = SystemTime::now() + Duration::from_secs(3600);
        let lock_with = |written: &str, when: SystemTime| {
            let lock = dir.path().join("control.lock.d");
            let pid = lock.join("pid");
            fs::create_dir(&lock).unwrap();
            fs::write(&pid, written).unwrap();
            fs::File::open(&lock).unwrap().set_modified(when).unwrap();
            (lock, pid)
        };
        for written in ["", "holder\n"] {
            // Not yet older than the grace: a holder may be about to write
            // its number.
            let (lock, pid) = lock_with(written, ahead);
            assert!(!clean_if_stale_lock_dir(&lock, &pid), "{written:?}");
            assert!(pid.exists(), "{written:?}");
            fs::remove_file(&pid).unwrap();
            fs::remove_dir(&lock).unwrap();
            // Older: cleared.
            let (lock, pid) = lock_with(written, past);
            assert!(clean_if_stale_lock_dir(&lock, &pid), "{written:?}");
            assert!(!lock.exists(), "{written:?}");
        }
        // A number that lives is never stale, however old the lock.
        let (lock, pid) = lock_with(&format!("{}\n", std::process::id()), past);
        assert!(!clean_if_stale_lock_dir(&lock, &pid));
        assert!(pid.exists());
    }

    #[test]
    fn an_old_lock_folder_that_cannot_be_removed_is_busy_not_a_spin() {
        use std::time::SystemTime;
        let home = tempfile::tempdir().unwrap();
        let run_dir = Paths {
            home: home.path().to_path_buf(),
        }
        .run_dir();
        fs::create_dir_all(&run_dir).unwrap();
        let lock = run_dir.join(CONTROL_LOCK_DIR);
        let pid = lock.join("pid");
        fs::create_dir(&lock).unwrap();
        fs::write(&pid, "").unwrap();
        // A second file keeps `remove_dir` from emptying the folder.
        fs::write(lock.join("other"), "x").unwrap();
        let past = SystemTime::now() - STALE_LOCK_DIR_AGE - Duration::from_secs(1);
        fs::File::open(&lock).unwrap().set_modified(past).unwrap();

        assert!(!clean_if_stale_lock_dir(&lock, &pid));
        // That call removed the pid file, which made the folder young again:
        // make it old once more, so `acquire` meets the folder it cannot clear.
        fs::File::open(&lock).unwrap().set_modified(past).unwrap();

        let (tx, rx) = std::sync::mpsc::channel();
        let path = home.path().to_path_buf();
        std::thread::spawn(move || {
            let _ = tx.send(ControlLock::acquire(&path, Duration::from_millis(300)).map(|_| ()));
        });
        let answer = rx
            .recv_timeout(Duration::from_secs(5))
            .expect("acquire must answer within its wait, not spin");
        assert!(matches!(answer, Err(ControlLockError::Busy)));
    }

    #[test]
    fn mountinfo_unescapes_octal_sequences() {
        assert_eq!(unescape_mountinfo("/mnt/my\\040dir"), "/mnt/my dir");
        assert_eq!(unescape_mountinfo("/mnt/a\\134b\\043c"), "/mnt/a\\b#c");
    }

    #[test]
    fn log_tail_drops_partial_first_line_and_caps_at_200() {
        let tmp = tempfile::tempdir().unwrap();
        let log_path = tmp.path().join("daemon.log");
        let mut content = String::new();
        for i in 0..300 {
            content.push_str(&format!("line-{i:04}-padding-{}", "x".repeat(1000)));
            content.push('\n');
        }
        fs::write(&log_path, &content).unwrap();
        let (bytes, lines) = read_daemon_log_tail(&log_path);
        assert_eq!(bytes, content.len() as u64);
        assert_eq!(lines.len(), 200);
        assert!(lines.last().unwrap().starts_with("line-0299-padding-"));
    }

    #[test]
    fn wrapper_flags_before_subcommand_are_skipped() {
        let args: Vec<OsString> = vec![
            "--claude-bin".into(),
            "/tmp/fake-claude".into(),
            "--agy-bin".into(),
            "/tmp/no-agy".into(),
            "status".into(),
            "--home".into(),
            "/tmp/nonexistent-home-12345".into(),
        ];
        assert!(try_dispatch(&args).is_some());

        let docker_args: Vec<OsString> = vec![
            "--docker-bin".into(),
            "/path/to/docker".into(),
            "status".into(),
            "--home".into(),
            "/tmp/nonexistent-home-12345".into(),
        ];
        assert!(try_dispatch(&docker_args).is_some());

        let box_args: Vec<OsString> = vec![
            "--box-bin".into(),
            "/path/to/box".into(),
            "status".into(),
            "--home".into(),
            "/tmp/nonexistent-home-12345".into(),
        ];
        assert!(try_dispatch(&box_args).is_some());

        let sbx_args: Vec<OsString> = vec![
            "--sbx-bin".into(),
            "/path/to/sbx".into(),
            "status".into(),
            "--home".into(),
            "/tmp/nonexistent-home-12345".into(),
        ];
        assert!(try_dispatch(&sbx_args).is_some());

        let version_args: Vec<OsString> = vec![
            "--claude-bin".into(),
            "/tmp/fake-claude".into(),
            "--version".into(),
        ];
        assert!(try_dispatch(&version_args).is_none());
    }
}
