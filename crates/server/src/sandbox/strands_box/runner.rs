//! One bounded run of `box`: its answer, a time after which its whole
//! process group is killed, and a limit on what it may say.
//!
//! A value reaches `box` only through its environment, set by
//! [`crate::child_env::set_sandbox_env`]; the arguments name it. Nothing
//! here prints what box said: its stderr names host paths and grants.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncReadExt};

use crate::child_env::{set_sandbox_env, GroupKiller};
use crate::harness::run::command;

/// The time a box call other than a turn has.
pub const BOX_CALL_FOR: Duration = Duration::from_secs(30);

/// How much of box's stderr is kept; the rest is read and dropped.
const STDERR_KEPT: u64 = 64 * 1024;

/// One call of `box`. No `Debug`: the environment holds values.
pub struct BoxCall {
    pub args: Vec<String>,
    pub cwd: PathBuf,
    /// Exactly the process's environment.
    pub env: Vec<(OsString, OsString)>,
    pub timeout: Duration,
    /// The most bytes of stdout that are kept; more is `TooLarge`.
    pub max_out: usize,
}

/// What box answered. No `Debug`: its stderr names host paths.
pub struct BoxOutput {
    /// The exit code; `None` when a signal ended the process.
    pub code: Option<i32>,
    pub stdout: Vec<u8>,
    /// At most 64 KiB; names host paths: never logged.
    pub stderr: String,
}

/// Why a call gave no answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BoxCallError {
    /// The file could not be started.
    Spawn(std::io::ErrorKind),
    /// The time passed first; the process group was killed.
    TimedOut,
    /// It said more than `max_out` bytes; the process group was killed.
    TooLarge,
}

/// Runs `file` with `call`'s arguments in its own process group, with
/// exactly `call.env` (through `set_sandbox_env`), stdin empty; past
/// `timeout`, or past `max_out` bytes of stdout, the group is killed. A call
/// dropped before its end (its future given up) kills the group too.
///
/// The group's guard is disarmed once the leader has been waited for, so a
/// process box leaves behind after a clean exit is not ended by the daemon:
/// once the leader is reaped its group id may name an unrelated group.
///
/// # Errors
/// [`BoxCallError`] when it cannot start, does not end in time, or says too
/// much.
pub async fn call_box(file: &Path, call: BoxCall) -> Result<BoxOutput, BoxCallError> {
    let BoxCall {
        args,
        cwd,
        env,
        timeout,
        max_out,
    } = call;
    let mut cmd = command(file, args, &cwd);
    set_sandbox_env(&mut cmd, &env);
    cmd.stdin(Stdio::null());
    let spawned = cmd.spawn();
    // The command holds the values of the environment: gone before any wait.
    drop(cmd);
    drop(env);
    let mut child = spawned.map_err(|e| BoxCallError::Spawn(e.kind()))?;
    // After the child, so it is dropped first and kills the group: tokio's
    // own kill on drop ends the leader only, never what it started.
    let mut group = GroupKiller::of(child.id());
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    let finished = tokio::time::timeout(timeout, async {
        let (stdout, stderr) = tokio::try_join!(read_limited(stdout, max_out), async {
            Ok::<_, BoxCallError>(read_kept(stderr).await)
        })?;
        // A wait that fails is no exit code.
        let code = child.wait().await.ok().and_then(|status| status.code());
        Ok::<_, BoxCallError>(BoxOutput {
            code,
            stdout,
            stderr,
        })
    })
    .await;
    match finished {
        Ok(Ok(answer)) => {
            group.disarm();
            Ok(answer)
        }
        Ok(Err(error)) => Err(end_group(&mut group, &mut child, error).await),
        Err(_) => Err(end_group(&mut group, &mut child, BoxCallError::TimedOut).await),
    }
}

/// Kills the group, reaps its leader and gives `error` back.
async fn end_group(
    group: &mut GroupKiller,
    child: &mut tokio::process::Child,
    error: BoxCallError,
) -> BoxCallError {
    group.kill();
    // The leader was killed: reap it.
    let _ = child.wait().await;
    error
}

/// The first `max` bytes of `stream`; one byte more is `TooLarge`.
async fn read_limited<R: AsyncRead + Unpin>(
    stream: Option<R>,
    max: usize,
) -> Result<Vec<u8>, BoxCallError> {
    let Some(stream) = stream else {
        return Ok(Vec::new());
    };
    let limit = u64::try_from(max).unwrap_or(u64::MAX).saturating_add(1);
    let mut kept = Vec::new();
    // A read that fails keeps what was read.
    let _ = stream.take(limit).read_to_end(&mut kept).await;
    if kept.len() > max {
        Err(BoxCallError::TooLarge)
    } else {
        Ok(kept)
    }
}

/// The first [`STDERR_KEPT`] bytes of `stream` as text; the rest is read and
/// dropped, so a program that says more never blocks on a full pipe.
async fn read_kept<R: AsyncRead + Unpin>(stream: Option<R>) -> String {
    let Some(stream) = stream else {
        return String::new();
    };
    let mut head = stream.take(STDERR_KEPT);
    let mut kept = Vec::new();
    // A read that fails keeps what was read.
    let _ = head.read_to_end(&mut kept).await;
    let mut rest = head.into_inner();
    let _ = tokio::io::copy(&mut rest, &mut tokio::io::sink()).await;
    String::from_utf8_lossy(&kept).into_owned()
}
