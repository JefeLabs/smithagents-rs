//! The process of an agent program: starting it, reading what it prints,
//! keeping the tail of its stderr, and ending it. A harness adds its
//! program's command line and its parser.
//!
//! Every function that writes a message or a log line takes the program's
//! `word`, the name those lines call it by (`claude` for Claude Code).

use std::collections::VecDeque;
use std::io;
use std::path::Path;
use std::process::{ExitStatus, Stdio};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use futures::stream::{BoxStream, StreamExt};
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, Command};
use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinHandle;
use tokio::time::Instant;
use tokio_stream::wrappers::ReceiverStream;

use super::{HarnessError, HarnessEvent};
use crate::child_env::{GroupKiller, STOP_GRACE};
use crate::sandbox::{StderrLine, StderrSorter};

const STDERR_MAX_LINES: usize = 20;
const STDERR_MAX_BYTES: usize = 4096;
/// Maximum bytes accepted from a structured run's stdout (8 MiB).
pub(crate) const MAX_STRUCTURED_STDOUT_BYTES: usize = 8 * 1024 * 1024;
/// Maximum bytes accepted for a single event line from a turn's stdout (16 MiB).
pub(crate) const MAX_EVENT_LINE_BYTES: usize = 16 * 1024 * 1024;
/// Maximum bytes kept for a single line of a child's stderr (64 KiB).
pub(crate) const MAX_STDERR_LINE_BYTES: usize = 64 * 1024;
/// What a failure's message puts before the tail of the program's stderr;
/// the masker looks for it with the mark of a cut after it ([`tail_of`]). A
/// harness that puts a cut tail in a failure of its own uses these words and
/// the mark too, or its cut is not known to the masker.
pub(crate) const STDERR_TAIL: &str = "; stderr: ";
/// How long to keep waiting for more output once the program has exited. A
/// process it started may keep stdout or stderr open long after, so their end
/// is not waited for. Output already in the pipe is still read after this.
const DRAIN_AFTER_EXIT: Duration = Duration::from_secs(1);
/// Reading stdout stops this long after the program exited even if more
/// output keeps arriving (from a process it left behind).
const READ_AFTER_EXIT_MAX: Duration = Duration::from_secs(10);

/// Keep only the tail of stderr (last lines, bounded in bytes). Where
/// anything before it was dropped, it begins with `…`, the mark of a cut (a
/// tool's summary ends with one), so a value cut there is masked too.
pub(crate) fn tail_of(lines: &VecDeque<String>) -> String {
    let joined = lines.iter().cloned().collect::<Vec<_>>().join("\n");
    if joined.len() <= STDERR_MAX_BYTES {
        return joined;
    }
    let mut start = joined.len() - STDERR_MAX_BYTES;
    while !joined.is_char_boundary(start) {
        start += 1;
    }
    format!("…{}", &joined[start..])
}

/// Keeps `line` as the newest of the last [`STDERR_MAX_LINES`] lines. Once
/// one is dropped, the oldest kept begins with `…`.
pub(crate) fn keep_line(tail: &mut VecDeque<String>, line: String) {
    let full = tail.len() == STDERR_MAX_LINES;
    if full {
        tail.pop_front();
    }
    tail.push_back(line);
    if let Some(oldest) = tail.front_mut().filter(|_| full) {
        oldest.insert(0, '…');
    }
}

/// A task that is aborted when this handle is dropped, so no exit path of the
/// run can leave it running.
struct AbortOnDrop<T>(JoinHandle<T>);

impl<T> Drop for AbortOnDrop<T> {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// The last lines the program wrote to stderr, shared with the task reading
/// them so they can be reported even when the pipe never closes.
type StderrTail = Arc<Mutex<VecDeque<String>>>;

fn lock_tail(tail: &StderrTail) -> std::sync::MutexGuard<'_, VecDeque<String>> {
    // Pushing and popping lines cannot leave the deque inconsistent.
    tail.lock().unwrap_or_else(|e| e.into_inner())
}

/// Writes the prompt to the program's stdin from its own task: a prompt
/// larger than the pipe buffer must not hold up reading the program's output.
/// Dropping `stdin` at the end closes it, which ends the prompt.
fn spawn_prompt_writer(
    mut stdin: tokio::process::ChildStdin,
    prompt: String,
    word: &'static str,
) -> AbortOnDrop<()> {
    AbortOnDrop(tokio::spawn(async move {
        if let Err(e) = stdin.write_all(prompt.as_bytes()).await {
            // The program exited (or closed stdin) before reading all of it;
            // how the run ended is reported from its exit and output.
            tracing::debug!("could not write the whole prompt to {word}: {e}");
        }
    }))
}

/// Outcome of [`read_bounded_line`].
enum BoundedLine {
    Eof,
    Line,
    Overflow { drained: bool },
}

/// Reads bytes up to the next `\n` (stripping a trailing `\r\n` or `\n`) into
/// `buf`, without allocating or buffering more than `max_bytes`.
///
/// Cancellation-safe when `buf` is owned by the caller across `select!` polls:
/// bytes consumed before a cancellation stay in `buf`, and the caller clears
/// `buf` only after consuming a completed [`BoundedLine::Line`] or
/// [`BoundedLine::Overflow`].
async fn read_bounded_line<R: AsyncBufRead + Unpin>(
    reader: &mut R,
    buf: &mut Vec<u8>,
    max_bytes: usize,
) -> io::Result<BoundedLine> {
    loop {
        let available = reader.fill_buf().await?;
        if available.is_empty() {
            return Ok(if buf.is_empty() {
                BoundedLine::Eof
            } else {
                BoundedLine::Line
            });
        }
        if let Some(pos) = available.iter().position(|&b| b == b'\n') {
            let total = buf.len() + pos;
            if total > max_bytes {
                let take = max_bytes.saturating_sub(buf.len());
                buf.extend_from_slice(&available[..take]);
                reader.consume(pos + 1);
                return Ok(BoundedLine::Overflow { drained: true });
            }
            buf.extend_from_slice(&available[..pos]);
            if buf.ends_with(b"\r") {
                buf.pop();
            }
            reader.consume(pos + 1);
            return Ok(BoundedLine::Line);
        }
        let avail_len = available.len();
        if buf.len() + avail_len > max_bytes {
            let take = max_bytes.saturating_sub(buf.len());
            buf.extend_from_slice(&available[..take]);
            reader.consume(avail_len);
            return Ok(BoundedLine::Overflow { drained: false });
        }
        buf.extend_from_slice(available);
        reader.consume(avail_len);
    }
}

/// Discards bytes from `reader` through the next `\n` (or EOF) without
/// allocating.
async fn discard_until_newline<R: AsyncBufRead + Unpin>(reader: &mut R) -> io::Result<()> {
    loop {
        let available = reader.fill_buf().await?;
        if available.is_empty() {
            return Ok(());
        }
        if let Some(pos) = available.iter().position(|&b| b == b'\n') {
            reader.consume(pos + 1);
            return Ok(());
        }
        let len = available.len();
        reader.consume(len);
    }
}

/// How a turn's process is run beyond what every turn does.
pub(crate) struct RunShape {
    /// A sentence for an exit status, as [`turn_events_with`]'s.
    pub(crate) explain: fn(i32) -> Option<&'static str>,
    /// How long a stop waits between TERM and KILL.
    pub(crate) stop_grace: Duration,
    /// Sorts each stderr line of this turn: only a `Program` line is kept in
    /// the tail, and its sentence, if any, follows the exit status. `None`:
    /// every line is kept.
    pub(crate) stderr: Option<Box<dyn StderrSorter>>,
}

/// A turn's sorter, shared by the task that reads its stderr and the task that
/// ends the turn.
type SharedSorter = Arc<Mutex<Box<dyn StderrSorter>>>;

fn lock_sorter(sorter: &SharedSorter) -> std::sync::MutexGuard<'_, Box<dyn StderrSorter>> {
    // A sorter that panicked in one line still sorts the next.
    sorter.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Whether `line` of stderr is kept in the tail: always, unless `sorter`
/// takes it for the tool's (a dropped line, or the tool's own error).
fn is_kept(sorter: Option<&SharedSorter>, line: &str) -> bool {
    sorter.is_none_or(|sorter| lock_sorter(sorter).line(line) == StderrLine::Program)
}

/// Drains stderr concurrently so a full pipe can never block the child,
/// keeping its tail with bounded per-line memory. Lines `sorter` does not
/// take for the program's are read and not kept.
fn spawn_stderr_tail(
    mut stderr: tokio::process::ChildStderr,
    sorter: Option<SharedSorter>,
) -> (AbortOnDrop<()>, StderrTail) {
    let tail: StderrTail = Arc::default();
    let task = AbortOnDrop(tokio::spawn({
        let tail = Arc::clone(&tail);
        async move {
            let mut reader = BufReader::new(&mut stderr);
            let mut buf = Vec::new();
            loop {
                match read_bounded_line(&mut reader, &mut buf, MAX_STDERR_LINE_BYTES).await {
                    Ok(BoundedLine::Eof) | Err(_) => break,
                    Ok(BoundedLine::Line) => {
                        let line = String::from_utf8_lossy(&buf).into_owned();
                        buf.clear();
                        if is_kept(sorter.as_ref(), &line) {
                            keep_line(&mut lock_tail(&tail), line);
                        }
                    }
                    Ok(BoundedLine::Overflow { drained }) => {
                        let line = String::from_utf8_lossy(&buf).into_owned();
                        buf.clear();
                        if is_kept(sorter.as_ref(), &line) {
                            keep_line(&mut lock_tail(&tail), line);
                        }
                        if !drained && discard_until_newline(&mut reader).await.is_err() {
                            break;
                        }
                    }
                }
            }
            // Ensure the pipe is fully drained even after a read error.
            let _ = tokio::io::copy(&mut stderr, &mut tokio::io::sink()).await;
        }
    }));
    (task, tail)
}

/// A run is given up on while the program may still run: the program is
/// asked to stop first, so it can stop what it started itself (see
/// [`GroupKiller::stop_after`], waiting `grace`). What is left then is
/// killed when the guard is dropped.
async fn give_up(group: &GroupKiller, grace: Duration) {
    group.stop_after(grace).await;
}

/// `file` with `args` in `cwd`: its stdio piped, killed when dropped, and
/// leading a process group of its own (so it can be stopped together with
/// what it started, see [`GroupKiller`]). The caller gives it its
/// environment.
pub(crate) fn command(file: &Path, args: Vec<String>, cwd: &Path) -> Command {
    let mut cmd = Command::new(file);
    cmd.args(args)
        .current_dir(cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0)
        .kill_on_drop(true);
    cmd
}

/// Starts `cmd`, which runs in `cwd`. A spawn fails with the same "not
/// found" whether the program is missing or the folder to run it in is, so a
/// failed one is told apart by looking at the folder: `MissingCwd` for a
/// folder that is not there, else `Spawn`. `word` names the program in the
/// log. The command, which holds the values of its environment, is dropped
/// before this returns.
pub(crate) async fn spawn(
    mut cmd: Command,
    cwd: &Path,
    word: &'static str,
) -> Result<Child, HarnessError> {
    match cmd.spawn() {
        Ok(child) => Ok(child),
        Err(e) if folder_is_missing(&tokio::fs::metadata(cwd).await) => {
            tracing::debug!("{word} was not started, its working folder being gone: {e}");
            Err(HarnessError::MissingCwd(cwd.to_owned()))
        }
        Err(e) => Err(HarnessError::Spawn(e)),
    }
}

/// Whether a look at the working folder (`fs::metadata` of it) shows that it
/// is not there: nothing at the path, something on the way to it that is not
/// a folder, or something there that is not one. A folder that could not be
/// looked at for another reason is not known to be missing.
pub(crate) fn folder_is_missing(looked: &std::io::Result<std::fs::Metadata>) -> bool {
    use std::io::ErrorKind;

    match looked {
        Ok(meta) => !meta.is_dir(),
        Err(e) => matches!(e.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory),
    }
}

/// A parser for one run's standard output, fed each line that is not blank,
/// in order.
pub(crate) trait RunParser: Send + 'static {
    /// The events of `line`; an error skips it (`skipping unparsable <word>
    /// line: <error>`, at warn).
    fn line(&mut self, line: &str) -> Result<Vec<HarnessEvent>, String>;

    /// What the run's end gives after its last line (Claude Code: nothing).
    /// Asked once, when reading has stopped, however the run ended; a
    /// failure of the run follows it.
    fn end(&mut self) -> Vec<HarnessEvent>;
}

/// A turn's events, from a `child` started by [`spawn`] of a [`command`]:
/// `prompt` is written on its stdin by a task of its own, each line it
/// prints goes through `parser`, then come `parser.end()`'s events. The tail
/// of its stderr is kept. Once it has exited, more output is waited for
/// [`DRAIN_AFTER_EXIT`] at a time and for [`READ_AFTER_EXIT_MAX`] at most. A
/// stream that is dropped asks the program's group to stop, then kills it. A
/// non-zero exit or an output that can no longer be read ends the stream
/// with `Failed`, whose message holds the tail.
pub(crate) fn turn_events(
    child: Child,
    prompt: String,
    parser: impl RunParser,
    word: &'static str,
) -> BoxStream<'static, HarnessEvent> {
    turn_events_with(child, prompt, parser, word, |_| None)
}

/// [`turn_events`], whose failure message for exit status N is followed by
/// `. ` and `explain(N)` when that is `Some`, before the stderr tail (a
/// container's exit statuses have sentences of their own).
pub(crate) fn turn_events_with(
    child: Child,
    prompt: String,
    parser: impl RunParser,
    word: &'static str,
    explain: fn(i32) -> Option<&'static str>,
) -> BoxStream<'static, HarnessEvent> {
    let shape = RunShape {
        explain,
        stop_grace: STOP_GRACE,
        stderr: None,
    };
    turn_events_shaped(child, prompt, parser, word, shape)
}

/// [`turn_events_with`] with the rest of what a run's shape says: how long a
/// stop waits, and which stderr lines are kept.
pub(crate) fn turn_events_shaped(
    mut child: Child,
    prompt: String,
    mut parser: impl RunParser,
    word: &'static str,
    shape: RunShape,
) -> BoxStream<'static, HarnessEvent> {
    let RunShape {
        explain,
        stop_grace: grace,
        stderr: sorter,
    } = shape;
    let sorter: Option<SharedSorter> = sorter.map(|sorter| Arc::new(Mutex::new(sorter)));
    let stdin = child.stdin.take().expect("stdin piped");
    let stdout = child.stdout.take().expect("stdout piped");
    let stderr = child.stderr.take().expect("stderr piped");

    let stdin_task = spawn_prompt_writer(stdin, prompt, word);
    let (stderr_task, tail) = spawn_stderr_tail(stderr, sorter.clone());

    let (tx, rx) = mpsc::channel::<HarnessEvent>(64);
    tokio::spawn(async move {
        // `child` lives in this task; dropping it (kill_on_drop) kills the
        // process, and dropping the task handles stops the prompt writer
        // (which a process holding stdin open could otherwise block
        // forever) and the stderr reader.
        let mut child = child;
        // A turn that is given up on (the stream is dropped, or the
        // daemon stops) takes down what the program started as well: a dev
        // server, an MCP server. Once the program has ended on its own, what
        // it left running is left alone.
        let mut group = GroupKiller::of(child.id());
        let _stdin_task = stdin_task;
        let mut stderr_task = stderr_task;
        let mut stdout_reader = BufReader::new(stdout);
        let mut line_buf = Vec::new();
        let mut status = None;
        // When the program exited; the deadlines below only apply from then
        // on.
        let mut exited_at: Option<Instant> = None;
        let mut read_error = None;
        loop {
            let since_exit = |limit: Duration| exited_at.unwrap_or_else(Instant::now) + limit;
            // Biased: a line already in the pipe always wins over the
            // drain deadline, so the final line cannot be lost to a consumer
            // that was slow to take the lines before it.
            let line = tokio::select! {
                biased;
                () = tx.closed() => {
                    give_up(&group, grace).await;
                    return;
                }
                () = tokio::time::sleep_until(since_exit(READ_AFTER_EXIT_MAX)),
                    if exited_at.is_some() => break,
                exited = child.wait(), if status.is_none() => {
                    // Reaped only when the wait succeeded.
                    if exited.is_ok() {
                        group.disarm();
                    }
                    status = Some(exited);
                    exited_at = Some(Instant::now());
                    continue;
                }
                l = read_bounded_line(&mut stdout_reader, &mut line_buf, MAX_EVENT_LINE_BYTES) => l,
                // Everything the program printed was in the pipe when it
                // exited and has been read; only a process it left behind can
                // still hold stdout open, so stop waiting for the end.
                () = tokio::time::sleep_until(since_exit(DRAIN_AFTER_EXIT)),
                    if exited_at.is_some() => break,
            };
            match line {
                Ok(BoundedLine::Line) => {
                    let parsed = std::str::from_utf8(&line_buf)
                        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
                        .map(|s| {
                            if s.trim().is_empty() {
                                Ok(Vec::new())
                            } else {
                                parser.line(s)
                            }
                        });
                    line_buf.clear();
                    match parsed {
                        Ok(Ok(events)) => {
                            for ev in events {
                                if tx.send(ev).await.is_err() {
                                    give_up(&group, grace).await;
                                    return;
                                }
                            }
                        }
                        Ok(Err(e)) => tracing::warn!("skipping unparsable {word} line: {e}"),
                        Err(e) => {
                            read_error = Some(e);
                            break;
                        }
                    }
                }
                Ok(BoundedLine::Eof) => break,
                Ok(BoundedLine::Overflow { .. }) => {
                    line_buf.clear();
                    read_error = Some(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "stdout line exceeded 16 MiB limit",
                    ));
                    break;
                }
                Err(e) => {
                    line_buf.clear();
                    read_error = Some(e);
                    break;
                }
            }
        }
        for ev in parser.end() {
            if tx.send(ev).await.is_err() {
                give_up(&group, grace).await;
                return;
            }
        }
        let failure = match read_error {
            Some(e) => {
                // Its output can no longer be followed: stop the program
                // rather than wait for it.
                tracing::warn!("error reading {word} stdout: {e}; stopping {word}");
                group.kill();
                let _ = child.kill().await;
                Some(Failure::Message(format!(
                    "could not read {word}'s output: {e}"
                )))
            }
            None => {
                let status = match status {
                    Some(status) => status,
                    None => tokio::select! {
                        () = tx.closed() => {
                            give_up(&group, grace).await;
                            return;
                        }
                        s = child.wait() => {
                            if s.is_ok() {
                                group.disarm();
                            }
                            s
                        }
                    },
                };
                match status {
                    Ok(s) if s.success() => None,
                    Ok(s) => Some(Failure::Exited(s)),
                    Err(e) => Some(Failure::Message(format!("failed to wait for {word}: {e}"))),
                }
            }
        };
        // A process the program started may keep stderr open; do not wait
        // for its end past the drain deadline. The tail read so far is kept.
        // A run with a sorter waits for its reader on a clean exit too, so the
        // sorter has seen every line the tool wrote (the one that names the
        // tool's run) before the stream ends.
        if failure.is_some() || sorter.is_some() {
            let deadline = exited_at.unwrap_or_else(Instant::now) + DRAIN_AFTER_EXIT;
            let _ = tokio::time::timeout_at(deadline, &mut stderr_task.0).await;
        }
        let Some(failure) = failure else {
            return;
        };
        drop(stderr_task);
        let mut message = match failure {
            Failure::Message(message) => message,
            Failure::Exited(status) => {
                let sentence = sorter.as_ref().and_then(|s| lock_sorter(s).sentence());
                exit_message(word, status, explain, sentence)
            }
        };
        let tail = tail_of(&lock_tail(&tail));
        if !tail.is_empty() {
            message.push_str(&format!("{STDERR_TAIL}{tail}"));
        }
        let _ = tx.send(HarnessEvent::Failed { message }).await;
    });

    ReceiverStream::new(rx).boxed()
}

/// How a turn failed, before its stderr's tail is added.
enum Failure {
    /// The program exited with a failing status; its message waits for the
    /// tool's sentence, which only the whole of stderr gives.
    Exited(ExitStatus),
    /// A failure whose message is already known.
    Message(String),
}

/// The message of a program that exited with `status`: the tool's `sentence`
/// follows it, else the sentence `explain` has for the status, else nothing.
fn exit_message(
    word: &str,
    status: ExitStatus,
    explain: fn(i32) -> Option<&'static str>,
    sentence: Option<String>,
) -> String {
    let sentence = sentence.or_else(|| status.code().and_then(explain).map(str::to_owned));
    match sentence {
        Some(sentence) => format!("{word} exited with {status}. {sentence}"),
        None => format!("{word} exited with {status}"),
    }
}

/// A run that ended by itself within its time ([`run_to_end`]).
pub(crate) struct Ended {
    pub(crate) status: ExitStatus,
    /// Everything it printed on its standard output before it exited, and
    /// for [`DRAIN_AFTER_EXIT`] after.
    pub(crate) stdout: String,
    /// The reader of its stderr, and the tail it has kept so far.
    stderr_task: AbortOnDrop<()>,
    stderr: StderrTail,
    /// The prompt's writer, stopped when this is dropped.
    _stdin_task: AbortOnDrop<()>,
}

impl Ended {
    /// The tail of its stderr, drained for at most [`DRAIN_AFTER_EXIT`]
    /// more: a process the program left behind may hold the pipe open.
    pub(crate) async fn tail(mut self) -> String {
        let _ = tokio::time::timeout_at(Instant::now() + DRAIN_AFTER_EXIT, &mut self.stderr_task.0)
            .await;
        let kept = lock_tail(&self.stderr);
        tail_of(&kept)
    }
}

/// A structured run to its end within `timeout`, from a `child` started by
/// [`spawn`] of a [`command`]: `prompt` is written on its stdin by a task of
/// its own, and the answer is its whole standard output and its exit status.
/// `Timeout` when it has not exited in time, and dropping this call, kill
/// its group: whatever it started goes with it.
pub(crate) async fn run_to_end(
    mut child: Child,
    prompt: String,
    timeout: Duration,
    word: &'static str,
) -> Result<Ended, HarnessError> {
    // A timeout, or dropping this call, takes down whatever the program
    // started.
    let mut group = GroupKiller::of(child.id());
    let stdin = child.stdin.take().expect("stdin piped");
    let mut stdout = child.stdout.take().expect("stdout piped");
    let stderr = child.stderr.take().expect("stderr piped");
    let stdin_task = spawn_prompt_writer(stdin, prompt, word);
    let (stderr_task, tail) = spawn_stderr_tail(stderr, None);

    // Output is collected as it arrives up to `MAX_STRUCTURED_STDOUT_BYTES`
    // so what was printed before the program exited is kept even if a process
    // it left behind holds the pipe open, without risking daemon OOM.
    let out: Arc<Mutex<Vec<u8>>> = Arc::default();
    let (overflow_tx, mut overflow_rx) = oneshot::channel::<()>();
    let mut stdout_task = AbortOnDrop(tokio::spawn({
        let out = Arc::clone(&out);
        async move {
            let mut total = 0usize;
            let mut buf = [0u8; 8192];
            while let Ok(n) = tokio::io::AsyncReadExt::read(&mut stdout, &mut buf).await {
                if n == 0 {
                    break;
                }
                if total + n > MAX_STRUCTURED_STDOUT_BYTES {
                    let _ = overflow_tx.send(());
                    return false;
                }
                total += n;
                out.lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .extend_from_slice(&buf[..n]);
            }
            true
        }
    }));

    let waited = {
        let mut wait_fut = std::pin::pin!(tokio::time::timeout(timeout, child.wait()));
        tokio::select! {
            biased;
            res = &mut overflow_rx => {
                if res.is_ok() {
                    None
                } else {
                    Some(wait_fut.await)
                }
            }
            waited = &mut wait_fut => Some(waited),
        }
    };
    let Some(waited) = waited else {
        group.kill();
        let _ = child.kill().await;
        return Err(HarnessError::InvalidOutput(
            "command stdout exceeded 8 MiB limit".into(),
        ));
    };
    let status = match waited {
        Err(_) => {
            group.kill();
            let _ = child.kill().await;
            return Err(HarnessError::Timeout);
        }
        Ok(status) => {
            if status.is_ok() {
                group.disarm();
            }
            // The program did start: this is not a failure to start it.
            status.map_err(|e| HarnessError::Failed(format!("failed to wait for {word}: {e}")))?
        }
    };
    // Everything the program printed was in the pipe when it exited.
    if let Ok(Ok(false)) = tokio::time::timeout(DRAIN_AFTER_EXIT, &mut stdout_task.0).await {
        group.kill();
        let _ = child.kill().await;
        return Err(HarnessError::InvalidOutput(
            "command stdout exceeded 8 MiB limit".into(),
        ));
    }
    drop(stdout_task);
    let stdout =
        String::from_utf8_lossy(&out.lock().unwrap_or_else(|e| e.into_inner())).into_owned();
    Ok(Ended {
        status,
        stdout,
        stderr_task,
        stderr: tail,
        _stdin_task: stdin_task,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each line, then what the end gives: a parser of the test's own.
    struct Lines;

    impl RunParser for Lines {
        fn line(&mut self, line: &str) -> Result<Vec<HarnessEvent>, String> {
            if line == "bad" {
                return Err("not a line".into());
            }
            Ok(vec![HarnessEvent::AssistantText {
                text: line.to_owned(),
            }])
        }

        fn end(&mut self) -> Vec<HarnessEvent> {
            vec![HarnessEvent::TurnCompleted {
                session_id: "s".into(),
                is_error: false,
                result_text: None,
            }]
        }
    }

    #[tokio::test]
    async fn a_run_gives_each_line_s_events_then_its_end_s() {
        let cwd = tempfile::tempdir().unwrap();
        let cmd = command(
            Path::new("/bin/sh"),
            vec!["-c".into(), "printf 'a\\nbad\\n\\nb\\n'".into()],
            cwd.path(),
        );
        let child = spawn(cmd, cwd.path(), "sh").await.unwrap();
        let events: Vec<_> = turn_events(child, String::new(), Lines, "sh")
            .collect()
            .await;
        assert_eq!(
            events,
            [
                HarnessEvent::AssistantText { text: "a".into() },
                HarnessEvent::AssistantText { text: "b".into() },
                HarnessEvent::TurnCompleted {
                    session_id: "s".into(),
                    is_error: false,
                    result_text: None
                },
            ]
        );
    }

    #[tokio::test]
    async fn a_parser_s_end_events_come_before_the_failure_of_a_process_that_failed() {
        let cwd = tempfile::tempdir().unwrap();
        let cmd = command(
            Path::new("/bin/sh"),
            vec!["-c".into(), "printf 'a\\n'; exit 3".into()],
            cwd.path(),
        );
        let child = spawn(cmd, cwd.path(), "sh").await.unwrap();
        let events: Vec<_> = turn_events(child, String::new(), Lines, "sh")
            .collect()
            .await;
        assert_eq!(events.len(), 3, "{events:?}");
        assert_eq!(events[0], HarnessEvent::AssistantText { text: "a".into() });
        assert!(
            matches!(events[1], HarnessEvent::TurnCompleted { .. }),
            "the end's events come first: {events:?}"
        );
        assert!(
            matches!(&events[2], HarnessEvent::Failed { message } if message.starts_with("sh exited with")),
            "then the failure: {events:?}"
        );
    }

    #[tokio::test]
    async fn a_failure_s_sentence_follows_its_exit_status() {
        let cwd = tempfile::tempdir().unwrap();
        assert_eq!(
            failed_message(cwd.path(), Some(crate::engine::container::exit_sentence)).await,
            "sh exited with exit status: 137. The agent's container was stopped: it ran out of memory or was removed. Its work and its conversation are kept.; stderr: gone"
        );
        assert_eq!(
            failed_message(cwd.path(), None).await,
            "sh exited with exit status: 137; stderr: gone"
        );
    }

    /// The message a run of `sh` that fails with 137 ends with, through
    /// `turn_events_with` given `explain`, or through `turn_events`.
    async fn failed_message(
        cwd: &Path,
        explain: Option<fn(i32) -> Option<&'static str>>,
    ) -> String {
        let cmd = command(
            Path::new("/bin/sh"),
            vec!["-c".into(), "echo gone >&2; exit 137".into()],
            cwd,
        );
        let child = spawn(cmd, cwd, "sh").await.unwrap();
        let events: Vec<_> = match explain {
            Some(explain) => turn_events_with(child, String::new(), Lines, "sh", explain),
            None => turn_events(child, String::new(), Lines, "sh"),
        }
        .collect()
        .await;
        match events.last() {
            Some(HarnessEvent::Failed { message }) => message.clone(),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn only_a_folder_known_to_be_missing_is_called_missing() {
        // After a failed spawn the folder is looked at. Not there, or not a
        // folder: that is why. Anything else about it (no permission on a
        // parent, a disk error) is not known to be the reason, and the
        // spawn's own error is what gets reported.
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("a-file");
        std::fs::write(&file, b"").unwrap();
        let kind = |kind: std::io::ErrorKind| Err(std::io::Error::from(kind));

        assert!(!folder_is_missing(&std::fs::metadata(dir.path())));
        assert!(folder_is_missing(&std::fs::metadata(&file)));
        assert!(folder_is_missing(&std::fs::metadata(
            dir.path().join("gone")
        )));
        assert!(folder_is_missing(&kind(std::io::ErrorKind::NotFound)));
        assert!(folder_is_missing(&kind(std::io::ErrorKind::NotADirectory)));
        assert!(!folder_is_missing(&kind(
            std::io::ErrorKind::PermissionDenied
        )));
        assert!(!folder_is_missing(&kind(std::io::ErrorKind::Other)));
    }

    #[test]
    fn the_tail_of_stderr_begins_with_a_mark_only_where_it_was_cut() {
        let mut lines = VecDeque::new();
        for n in 1..=STDERR_MAX_LINES {
            keep_line(&mut lines, format!("line {n}"));
        }
        // Nothing dropped: no mark.
        assert!(tail_of(&lines).starts_with("line 1\nline 2\n"));
        // A line dropped: the oldest kept begins with the mark.
        keep_line(&mut lines, "line 21".into());
        keep_line(&mut lines, "line 22".into());
        assert_eq!(lines.len(), STDERR_MAX_LINES);
        assert!(
            tail_of(&lines).starts_with("…line 3\nline 4\n"),
            "{}",
            tail_of(&lines)
        );
        assert!(tail_of(&lines).ends_with("\nline 22"));
        // Bytes dropped: the mark, then the last bytes, on a character
        // boundary.
        let long = VecDeque::from([format!(
            "{}{}",
            "é".repeat(10),
            "x".repeat(STDERR_MAX_BYTES)
        )]);
        assert_eq!(tail_of(&long), format!("…{}", "x".repeat(STDERR_MAX_BYTES)));
        // One byte too many cuts inside the first `é`: the cut moves past it.
        let inside = VecDeque::from([format!("{}x", "é".repeat(STDERR_MAX_BYTES / 2))]);
        assert_eq!(
            tail_of(&inside),
            format!("…{}x", "é".repeat(STDERR_MAX_BYTES / 2 - 1))
        );
        let exact = VecDeque::from(["x".repeat(STDERR_MAX_BYTES)]);
        assert_eq!(tail_of(&exact), "x".repeat(STDERR_MAX_BYTES));
    }

    #[cfg(unix)]
    fn pid_alive(pid: i32) -> bool {
        use rustix::process::{test_kill_process, Pid};
        let Some(pid) = Pid::from_raw(pid) else {
            return false;
        };
        test_kill_process(pid).is_ok()
    }

    #[cfg(unix)]
    async fn wait_for_pid_file(path: &Path) -> i32 {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            if let Ok(text) = std::fs::read_to_string(path) {
                if let Ok(pid) = text.trim().parse::<i32>() {
                    return pid;
                }
            }
            assert!(
                Instant::now() < deadline,
                "timed out waiting for pid file {}",
                path.display()
            );
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    #[cfg(unix)]
    async fn assert_process_group_dead(pid: i32) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while pid_alive(pid) {
            assert!(
                Instant::now() < deadline,
                "background child {pid} survived process-group kill"
            );
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    #[tokio::test]
    async fn read_bounded_line_enforces_cap_and_strips_line_endings() {
        let data = b"hello\r\nworld\n1234567890\n1234567890abcdef\nnext\r\ntail";
        let mut reader = BufReader::with_capacity(4, &data[..]);
        let mut buf = Vec::new();

        assert!(matches!(
            read_bounded_line(&mut reader, &mut buf, 8).await.unwrap(),
            BoundedLine::Line
        ));
        assert_eq!(buf, b"hello");
        buf.clear();

        assert!(matches!(
            read_bounded_line(&mut reader, &mut buf, 8).await.unwrap(),
            BoundedLine::Line
        ));
        assert_eq!(buf, b"world");
        buf.clear();

        let res = read_bounded_line(&mut reader, &mut buf, 8).await.unwrap();
        assert!(matches!(res, BoundedLine::Overflow { drained: true }));
        assert_eq!(buf, b"12345678");
        buf.clear();

        let res = read_bounded_line(&mut reader, &mut buf, 8).await.unwrap();
        assert!(matches!(res, BoundedLine::Overflow { drained: false }));
        assert_eq!(buf, b"12345678");
        buf.clear();
        discard_until_newline(&mut reader).await.unwrap();

        assert!(matches!(
            read_bounded_line(&mut reader, &mut buf, 8).await.unwrap(),
            BoundedLine::Line
        ));
        assert_eq!(buf, b"next");
        buf.clear();

        assert!(matches!(
            read_bounded_line(&mut reader, &mut buf, 8).await.unwrap(),
            BoundedLine::Line
        ));
        assert_eq!(buf, b"tail");
        buf.clear();

        assert!(matches!(
            read_bounded_line(&mut reader, &mut buf, 8).await.unwrap(),
            BoundedLine::Eof
        ));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn run_to_end_rejects_10_mib_stdout_and_kills_process_group() {
        let cwd = tempfile::tempdir().unwrap();
        let pid_file = cwd.path().join("bg.pid");
        let script = format!(
            "sleep 60 & echo $! > '{}'; awk 'BEGIN {{ s = sprintf(\"%01024d\", 0); for (i = 0; i < 10240; i++) printf \"%s\", s }}'; wait",
            pid_file.display()
        );
        let cmd = command(Path::new("/bin/sh"), vec!["-c".into(), script], cwd.path());
        let child = spawn(cmd, cwd.path(), "sh").await.unwrap();
        let bg_pid = tokio::spawn({
            let pid_file = pid_file.clone();
            async move { wait_for_pid_file(&pid_file).await }
        });

        let err = match run_to_end(child, String::new(), Duration::from_secs(30), "sh").await {
            Ok(_) => panic!("10 MiB stdout must be rejected"),
            Err(err) => err,
        };
        assert!(
            matches!(&err, HarnessError::InvalidOutput(msg) if msg.contains("8 MiB")),
            "unexpected error: {err:?}"
        );
        let pid = bg_pid.await.unwrap();
        assert_process_group_dead(pid).await;
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn turn_events_rejects_20_mib_single_line_and_kills_process_group() {
        let cwd = tempfile::tempdir().unwrap();
        let pid_file = cwd.path().join("bg.pid");
        let script = format!(
            "sleep 60 & echo $! > '{}'; awk 'BEGIN {{ s = sprintf(\"%01024d\", 0); for (i = 0; i < 20480; i++) printf \"%s\", s }}'; wait",
            pid_file.display()
        );
        let cmd = command(Path::new("/bin/sh"), vec!["-c".into(), script], cwd.path());
        let child = spawn(cmd, cwd.path(), "sh").await.unwrap();

        let events: Vec<_> = turn_events(child, String::new(), Lines, "sh")
            .collect()
            .await;
        let pid = wait_for_pid_file(&pid_file).await;
        assert_process_group_dead(pid).await;
        assert!(
            matches!(
                events.last(),
                Some(HarnessEvent::Failed { message }) if message.contains("16 MiB")
            ),
            "expected Failed event with 16 MiB limit, got {events:?}"
        );
    }

    #[tokio::test]
    async fn stderr_tail_caps_oversized_line_and_keeps_subsequent_lines() {
        let cwd = tempfile::tempdir().unwrap();
        let script = "awk 'BEGIN { s = sprintf(\"%01024d\", 0); for (i = 0; i < 128; i++) printf \"%s\", s; printf \"\\nfinal stderr line\\n\" }' >&2; exit 2";
        let cmd = command(
            Path::new("/bin/sh"),
            vec!["-c".into(), script.into()],
            cwd.path(),
        );
        let child = spawn(cmd, cwd.path(), "sh").await.unwrap();
        let events: Vec<_> = turn_events(child, String::new(), Lines, "sh")
            .collect()
            .await;
        assert!(
            matches!(
                events.last(),
                Some(HarnessEvent::Failed { message })
                    if message.contains("final stderr line")
                        && message.len() <= STDERR_MAX_BYTES + 256
            ),
            "expected bounded stderr tail with final line, got {events:?}"
        );
    }
}
