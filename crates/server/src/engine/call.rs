//! One run of the container engine for a container agent: its answer, its
//! last line of complaint, and a time after which its whole process group is
//! killed.
//!
//! A value (a credential) reaches the engine's command only through its
//! environment, set by [`crate::child_env`]; the arguments name it
//! (`-e NAME`). No `Debug` here prints what the engine said.

use std::ffi::OsString;
use std::fmt;
use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};
use tokio::process::Command;

use super::check::OUTPUT_MAX;
use crate::child_env::{set_engine_env_with, GroupKiller};

/// The time a short call (a volume, `ps`, `rm -f`) has.
pub const CALL_TIMEOUT: Duration = Duration::from_secs(10);
/// The time the guard's and the stop path's `rm -f` have.
pub const REMOVE_TIMEOUT: Duration = Duration::from_secs(10);
/// The time the close's and Deliver's status call has.
pub const STATUS_TIMEOUT: Duration = Duration::from_secs(20);
/// The time a push has.
pub const PUSH_TIMEOUT: Duration = Duration::from_secs(300);
/// The time a clone has.
pub const CLONE_TIMEOUT: Duration = Duration::from_secs(600);
/// The most characters of the last line of standard error that are kept.
pub const LINE_MAX: usize = 200;

/// How much of the end of standard error is read for its last line.
const TAIL_BYTES: usize = 4096;

/// One run's answer.
pub struct Called {
    /// The exit code; `None` when a signal ended the process.
    pub status: Option<i32>,
    /// At most [`OUTPUT_MAX`] bytes of standard output.
    pub stdout: String,
    /// The last non-empty line of standard error, at most [`LINE_MAX`]
    /// characters.
    pub last_line: Option<String>,
}

impl fmt::Debug for Called {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Called")
            .field("status", &self.status)
            .field("stdout_len", &self.stdout.len())
            .field("last_line_len", &self.last_line.as_ref().map(String::len))
            .finish()
    }
}

/// Why a run gave no answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CallFailed {
    /// The file could not be started.
    Start(std::io::ErrorKind),
    /// The time passed first; the process group was killed.
    TimedOut,
}

/// What a call hands the program on its standard input, and how much of its
/// last line of complaint it keeps. No `Debug`: the bytes may be a program's
/// text.
#[derive(Clone, Copy)]
pub struct Input<'a> {
    /// Written to standard input, which is closed after them. Empty: standard
    /// input is closed at once.
    pub bytes: &'a [u8],
    /// The most characters of the last line of standard error that are kept.
    pub line_max: usize,
}

/// Runs `file` with `args` in `cwd`, its environment the engine's (from
/// `snapshot`) plus `values`, standard input closed, in a process group of
/// its own. Keeps at most [`OUTPUT_MAX`] bytes of standard output and the
/// last non-empty line of standard error (read at most 4 KiB at its end; cut
/// to [`LINE_MAX`] characters).
///
/// # Errors
/// `Start` when it cannot be started; `TimedOut` when `timeout` passed
/// first: its whole process group is killed. A call dropped before its end
/// (its future given up) kills its process group too.
pub async fn call(
    file: &Path,
    cwd: &Path,
    args: &[String],
    values: &[(OsString, OsString)],
    timeout: Duration,
    snapshot: &[(OsString, OsString)],
) -> Result<Called, CallFailed> {
    let input = Input {
        bytes: &[],
        line_max: LINE_MAX,
    };
    call_with_input(file, cwd, args, values, timeout, snapshot, input).await
}

/// [`call`] with `input.bytes` written to the program's standard input (closed
/// after them; a write the program refuses is ignored: its exit answers) and
/// the last line cut to `input.line_max` characters.
///
/// # Errors
/// As [`call`].
pub async fn call_with_input(
    file: &Path,
    cwd: &Path,
    args: &[String],
    values: &[(OsString, OsString)],
    timeout: Duration,
    snapshot: &[(OsString, OsString)],
    input: Input<'_>,
) -> Result<Called, CallFailed> {
    let mut cmd = Command::new(file);
    cmd.args(args).current_dir(cwd);
    set_engine_env_with(&mut cmd, snapshot, values);
    cmd.stdin(if input.bytes.is_empty() {
        Stdio::null()
    } else {
        Stdio::piped()
    })
    .stdout(Stdio::piped())
    .stderr(Stdio::piped())
    .kill_on_drop(true);
    #[cfg(unix)]
    cmd.process_group(0);
    let mut child = cmd.spawn().map_err(|e| CallFailed::Start(e.kind()))?;
    // After the child, so it is dropped first (and kills the group).
    let mut group = GroupKiller::of(child.id());
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    let stdin = child.stdin.take();
    let finished = tokio::time::timeout(timeout, async {
        tokio::join!(
            read_capped(stdout),
            read_tail(stderr),
            child.wait(),
            feed(stdin, input.bytes)
        )
    })
    .await;
    let Ok((out, tail, status, ())) = finished else {
        group.kill();
        // The leader was killed: reap it.
        let _ = child.wait().await;
        return Err(CallFailed::TimedOut);
    };
    group.disarm();
    Ok(Called {
        // A wait that fails is no exit code.
        status: status.ok().and_then(|s| s.code()),
        stdout: String::from_utf8_lossy(&out).into_owned(),
        last_line: last_line(&tail, input.line_max),
    })
}

/// Writes `bytes` to `stdin` and closes it. An error of either is ignored: a
/// program that exits without reading its input is answered by its exit.
async fn feed(stdin: Option<tokio::process::ChildStdin>, bytes: &[u8]) {
    let Some(mut stdin) = stdin else {
        return;
    };
    let _ = stdin.write_all(bytes).await;
    let _ = stdin.shutdown().await;
}

/// The first [`OUTPUT_MAX`] bytes of `stream`; the rest is read and dropped,
/// so a program that prints more never blocks on a full pipe.
async fn read_capped<R: AsyncRead + Unpin>(stream: Option<R>) -> Vec<u8> {
    let Some(stream) = stream else {
        return Vec::new();
    };
    let mut head = stream.take(OUTPUT_MAX);
    let mut kept = Vec::new();
    // A read that fails keeps what was read.
    let _ = head.read_to_end(&mut kept).await;
    let mut rest = head.into_inner();
    let _ = tokio::io::copy(&mut rest, &mut tokio::io::sink()).await;
    kept
}

/// The last [`TAIL_BYTES`] bytes of `stream`.
async fn read_tail<R: AsyncRead + Unpin>(stream: Option<R>) -> Vec<u8> {
    let Some(mut stream) = stream else {
        return Vec::new();
    };
    let mut kept: Vec<u8> = Vec::new();
    let mut chunk = [0u8; TAIL_BYTES];
    // A read that fails keeps what was read.
    while let Ok(n) = stream.read(&mut chunk).await {
        if n == 0 {
            break;
        }
        kept.extend_from_slice(&chunk[..n]);
        if kept.len() > TAIL_BYTES {
            kept.drain(..kept.len() - TAIL_BYTES);
        }
    }
    kept
}

/// The last non-empty line of `tail`, cut to `line_max` characters.
fn last_line(tail: &[u8], line_max: usize) -> Option<String> {
    let text = String::from_utf8_lossy(tail);
    let line = text.lines().rev().map(str::trim).find(|l| !l.is_empty())?;
    Some(line.chars().take(line_max).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_last_line_is_the_last_that_is_not_empty_and_is_cut() {
        assert_eq!(last_line(b"one\ntwo\n\n", LINE_MAX).as_deref(), Some("two"));
        assert_eq!(last_line(b"\n  \n", LINE_MAX), None);
        assert_eq!(last_line(b"", LINE_MAX), None);
        let long = "x".repeat(LINE_MAX + 50);
        assert_eq!(
            last_line(long.as_bytes(), LINE_MAX).map(|l| l.chars().count()),
            Some(LINE_MAX)
        );
    }

    #[test]
    fn the_last_line_is_cut_at_the_limit_it_is_given() {
        let long = "x".repeat(400);
        assert_eq!(
            last_line(long.as_bytes(), 300).map(|l| l.chars().count()),
            Some(300)
        );
        assert_eq!(
            last_line(long.as_bytes(), LINE_MAX).map(|l| l.chars().count()),
            Some(200)
        );
    }

    #[test]
    fn a_called_prints_no_text() {
        let called = Called {
            status: Some(1),
            stdout: "out-marker".to_owned(),
            last_line: Some("err-marker".to_owned()),
        };
        let shown = format!("{called:?}");
        assert!(!shown.contains("marker"), "{shown}");
    }
}
