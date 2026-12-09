//! One bounded run of `sbx`: its answer, a time after which its whole process
//! group is killed, and a limit on what it may say.
//!
//! A value reaches `sbx` only on its standard input; its environment is set by
//! [`crate::child_env::set_sandbox_env`] and the arguments name no value.
//! Nothing here prints what sbx said: its stderr names host paths and
//! accounts.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};
use tokio::process::ChildStdin;

use crate::child_env::{set_sandbox_env, GroupKiller};
use crate::harness::run::command;

/// How much of sbx's stderr is kept; the rest is read and dropped.
const STDERR_KEPT: u64 = 64 * 1024;

/// The time an sbx call other than `create`, a turn or the record has.
pub const SBX_CALL_FOR: Duration = Duration::from_secs(30);

/// The time `create` has: the first one pulls the kit's image.
pub const SBX_CREATE_FOR: Duration = Duration::from_secs(300);

/// What a call does with sbx's standard output.
pub enum SbxOut {
    /// Keeps at most `max` bytes; one byte more is [`SbxCallError::TooLarge`].
    Keep { max: usize },
    /// Never reads it and never keeps it (`secret rm` shows part of a value).
    Drop,
}

/// One call of `sbx`. No `Debug`: the environment and the standard input hold
/// values.
pub struct SbxCall {
    pub args: Vec<String>,
    pub cwd: PathBuf,
    /// Exactly the process's environment.
    pub env: Vec<(OsString, OsString)>,
    /// What is written to its standard input, whole, then closed; `None`:
    /// empty. Overwritten with zeros once written.
    pub stdin: Option<Vec<u8>>,
    pub stdout: SbxOut,
    pub timeout: Duration,
}

/// What sbx answered. No `Debug`: its stderr names host paths and accounts.
pub struct SbxOutput {
    /// The exit code; `None` when a signal ended the process.
    pub code: Option<i32>,
    /// Empty for [`SbxOut::Drop`].
    pub stdout: Vec<u8>,
    /// At most 64 KiB; names host paths: never logged.
    pub stderr: String,
}

/// Why a call gave no answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SbxCallError {
    /// The file could not be started.
    Spawn(std::io::ErrorKind),
    /// The time passed first; the process group was killed.
    TimedOut,
    /// It said more than the call keeps; the process group was killed.
    TooLarge,
}

/// `--no-input`, then `words`: every sbx call begins so.
#[must_use]
pub fn args(words: &[&str]) -> Vec<String> {
    std::iter::once("--no-input")
        .chain(words.iter().copied())
        .map(str::to_owned)
        .collect()
}

/// Runs `file` with `call`'s arguments in its own process group, with
/// exactly `call.env` (through `set_sandbox_env`); `call.stdin` is written to
/// it whole and closed, and past `timeout`, or past the kept stdout's limit,
/// the group is killed. A call dropped before its end (its future given up)
/// kills the group too.
///
/// The group's guard is disarmed once the leader has been waited for, so a
/// process sbx leaves behind after a clean exit is not ended by the daemon:
/// once the leader is reaped its group id may name an unrelated group.
///
/// # Errors
/// [`SbxCallError`] when it cannot start, does not end in time, or says too
/// much.
pub async fn call_sbx(file: &Path, call: SbxCall) -> Result<SbxOutput, SbxCallError> {
    let SbxCall {
        args,
        cwd,
        env,
        stdin,
        stdout,
        timeout,
    } = call;
    let mut cmd = command(file, args, &cwd);
    set_sandbox_env(&mut cmd, &env);
    cmd.stdin(if stdin.is_some() {
        Stdio::piped()
    } else {
        Stdio::null()
    });
    let max = match stdout {
        SbxOut::Keep { max } => max,
        SbxOut::Drop => {
            cmd.stdout(Stdio::null());
            0
        }
    };
    let spawned = cmd.spawn();
    // The command holds the values of the environment: gone before any wait.
    drop(cmd);
    drop(env);
    let mut child = match spawned {
        Ok(child) => child,
        Err(e) => {
            wipe(stdin);
            return Err(SbxCallError::Spawn(e.kind()));
        }
    };
    // After the child, so it is dropped first and kills the group: tokio's
    // own kill on drop ends the leader only, never what it started.
    let mut group = GroupKiller::of(child.id());
    let (pipe, out, err) = (child.stdin.take(), child.stdout.take(), child.stderr.take());
    let finished = tokio::time::timeout(timeout, async {
        let (_, stdout, stderr) = tokio::try_join!(
            async {
                write_value(pipe, stdin).await;
                Ok::<_, SbxCallError>(())
            },
            read_limited(out, max),
            async { Ok::<_, SbxCallError>(read_kept(err).await) }
        )?;
        // A wait that fails is no exit code.
        let code = child.wait().await.ok().and_then(|status| status.code());
        Ok::<_, SbxCallError>(SbxOutput {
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
        Err(_) => Err(end_group(&mut group, &mut child, SbxCallError::TimedOut).await),
    }
}

/// Writes `value` to `pipe`, whole, then closes it, then overwrites the
/// buffer with zeros. A process that closed its end early has said what it
/// wanted to say: the write's failure is no error of the call.
async fn write_value(pipe: Option<ChildStdin>, value: Option<Vec<u8>>) {
    if let Some(mut pipe) = pipe {
        if let Some(value) = &value {
            let _ = pipe.write_all(value).await;
        }
        let _ = pipe.shutdown().await;
    }
    wipe(value);
}

/// Overwrites `value` with zeros, then drops it.
fn wipe(value: Option<Vec<u8>>) {
    if let Some(mut value) = value {
        value.fill(0);
        // The zeros are read, so the write is not optimized away.
        std::hint::black_box(&value);
    }
}

/// Kills the group, reaps its leader and gives `error` back.
async fn end_group(
    group: &mut GroupKiller,
    child: &mut tokio::process::Child,
    error: SbxCallError,
) -> SbxCallError {
    group.kill();
    // The leader was killed: reap it.
    let _ = child.wait().await;
    error
}

/// The first `max` bytes of `stream`; one byte more is `TooLarge`.
async fn read_limited<R: AsyncRead + Unpin>(
    stream: Option<R>,
    max: usize,
) -> Result<Vec<u8>, SbxCallError> {
    let Some(stream) = stream else {
        return Ok(Vec::new());
    };
    let limit = u64::try_from(max).unwrap_or(u64::MAX).saturating_add(1);
    let mut kept = Vec::new();
    // A read that fails keeps what was read.
    let _ = stream.take(limit).read_to_end(&mut kept).await;
    if kept.len() > max {
        Err(SbxCallError::TooLarge)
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
