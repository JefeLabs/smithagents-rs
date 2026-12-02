//! Harness that drives the `claude` CLI as a child process.

use std::collections::VecDeque;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use futures::stream::{BoxStream, StreamExt};
use smithagents_core::secrets::CLAUDE_CODE_SIGN_IN;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, Command};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;
use tokio::time::Instant;
use tokio_stream::wrappers::ReceiverStream;

use super::claude_parser::parse_events;
use super::structured::parse_cli_result;
use super::{
    Harness, HarnessError, HarnessEvent, StructuredRequest, StructuredResult, TurnRequest,
};
use crate::child_env::{set_agent_env_from, GroupKiller};
use crate::secrets::AgentEnv;

const STDERR_MAX_LINES: usize = 20;
const STDERR_MAX_BYTES: usize = 4096;
/// What a failure's message puts before the tail of claude's stderr; the
/// masker looks for it with the mark of a cut after it ([`tail_of`]). A
/// harness of another agent program that puts a cut tail in a failure uses
/// these words and the mark too, or its cut is not known to the masker.
pub(crate) const STDERR_TAIL: &str = "; stderr: ";
/// How long to keep waiting for more output once claude has exited. A process
/// claude started may keep stdout or stderr open long after, so their end is
/// not waited for. Output already in the pipe is still read after this.
const DRAIN_AFTER_EXIT: Duration = Duration::from_secs(1);
/// Reading stdout stops this long after claude exited even if more output
/// keeps arriving (from a process it left behind).
const READ_AFTER_EXIT_MAX: Duration = Duration::from_secs(10);

/// Runs turns by spawning the Claude Code CLI at `bin`.
#[derive(Debug, Clone)]
pub struct ClaudeCodeHarness {
    pub bin: PathBuf,
}

/// The command line of a turn. `-p` is a flag: the prompt itself is written
/// to claude's stdin, so a prompt starting with `-` is never read as an
/// option and its size is not bounded by the argv limit.
fn build_args(req: &TurnRequest) -> Vec<String> {
    let mut args: Vec<String> = [
        "-p",
        "--output-format",
        "stream-json",
        "--verbose",
        "--include-partial-messages",
        "--dangerously-skip-permissions",
    ]
    .iter()
    .map(|s| (*s).to_owned())
    .collect();
    if let Some(id) = &req.resume_session_id {
        args.extend(["--resume".into(), id.clone()]);
    }
    if let Some(m) = &req.model {
        args.extend(["--model".into(), m.clone()]);
    }
    if let Some(s) = &req.system_prompt_append {
        args.extend(["--append-system-prompt".into(), s.clone()]);
    }
    args
}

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
/// turn can leave it running.
struct AbortOnDrop<T>(JoinHandle<T>);

impl<T> Drop for AbortOnDrop<T> {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// The last lines claude wrote to stderr, shared with the task reading them so
/// they can be reported even when the pipe never closes.
type StderrTail = Arc<Mutex<VecDeque<String>>>;

fn lock_tail(tail: &StderrTail) -> std::sync::MutexGuard<'_, VecDeque<String>> {
    // Pushing and popping lines cannot leave the deque inconsistent.
    tail.lock().unwrap_or_else(|e| e.into_inner())
}

/// Writes the prompt to claude's stdin from its own task: a prompt larger than
/// the pipe buffer must not hold up reading claude's output. Dropping `stdin`
/// at the end closes it, which ends the prompt.
fn spawn_prompt_writer(mut stdin: tokio::process::ChildStdin, prompt: String) -> AbortOnDrop<()> {
    AbortOnDrop(tokio::spawn(async move {
        if let Err(e) = stdin.write_all(prompt.as_bytes()).await {
            // claude exited (or closed stdin) before reading all of it;
            // how the run ended is reported from its exit and output.
            tracing::debug!("could not write the whole prompt to claude: {e}");
        }
    }))
}

/// Drains stderr concurrently so a full pipe can never block the child,
/// keeping its tail.
fn spawn_stderr_tail(mut stderr: tokio::process::ChildStderr) -> (AbortOnDrop<()>, StderrTail) {
    let tail: StderrTail = Arc::default();
    let task = AbortOnDrop(tokio::spawn({
        let tail = Arc::clone(&tail);
        async move {
            let mut lines = BufReader::new(&mut stderr).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                keep_line(&mut lock_tail(&tail), line);
            }
            // Ensure the pipe is fully drained even after a read error.
            let _ = tokio::io::copy(&mut stderr, &mut tokio::io::sink()).await;
        }
    }));
    (task, tail)
}

/// What a structured run is given for that run alone (`--settings`): the
/// program's file tools refuse a read outside the working folder, in every
/// permission mode.
const STRUCTURED_SETTINGS: &str = r#"{"permissions":{"blockReadsOutsideWorkingDirectories":true}}"#;

/// The oldest Claude Code that has every option of the structured command
/// line (`--permission-prompts`, 2.1.259). Another roadmap part's
/// minimum-version check for Claude Code is at least this.
pub const MIN_STRUCTURED_VERSION: &str = "2.1.259";

/// The options a structured command line can hold ([`build_structured_args`]),
/// the only names a refusal is matched against ([`refused_option`]).
const STRUCTURED_OPTIONS: [&str; 11] = [
    "--output-format",
    "--json-schema",
    "--restricted",
    "--permission-mode",
    "--permission-prompts",
    "--settings",
    "--no-session-persistence",
    "--strict-mcp-config",
    "--tools",
    "--model",
    "--append-system-prompt",
];

/// How a refusal of an option begins, as a real run of Claude Code 2.1.332
/// printed it for an option it does not know (exit 1, nothing on stdout):
/// `error: unknown option '--<name>'`.
const UNKNOWN_OPTION: &str = "error: unknown option '";

/// How long reading `<program> --version` may take.
const VERSION_WAIT: Duration = Duration::from_secs(10);

/// The command line of a structured run (prompt on stdin, as for turns). It
/// holds the run to [`StructuredRequest`]'s limit: the run reads only inside
/// its working folder, `req.cwd`, the one folder it is given (no
/// `--add-dir`). Three things refuse a read outside it, each on its own, and
/// none of them asks:
///
/// - `--restricted` confines the built-in file tools to the working
///   directories and loads no user, project or local settings file, so
///   neither the owner's settings nor the repository's can add a directory,
///   an allow rule, a hook or a plugin to the run. It refuses the
///   permission bypass, which the run is not given.
/// - `--settings` gives the run [`STRUCTURED_SETTINGS`]: the file tools
///   refuse a read outside the working folder in every permission mode.
/// - `--permission-mode dontAsk` and `--permission-prompts none` deny at
///   once every call that would otherwise ask, and a read outside the
///   working folder is one that asks.
///
/// `--tools` limits only the built-in tools. MCP servers from the user's
/// config or plugins would still load, so `--strict-mcp-config` (with no
/// `--mcp-config`) loads none: a structured run can only use the tools it
/// lists. Chat turns keep them, and their command line ([`build_args`]).
///
/// This is the only command line a structured run is given. A program that
/// refuses one of its options fails the run: nothing is tried in its place,
/// with fewer options, the bypass or another folder. It needs Claude Code
/// [`MIN_STRUCTURED_VERSION`] or later; a program that refuses an option is
/// told older ([`HarnessError::ProgramTooOld`]) only when its version says
/// so, and otherwise lacks that option
/// ([`HarnessError::ProgramLacksOption`]).
fn build_structured_args(req: &StructuredRequest) -> Vec<String> {
    let mut args: Vec<String> = ["-p", "--output-format", "json", "--json-schema"]
        .iter()
        .map(|s| (*s).to_owned())
        .collect();
    args.push(req.schema.to_string());
    args.extend(
        [
            "--restricted",
            "--permission-mode",
            "dontAsk",
            "--permission-prompts",
            "none",
            "--settings",
            STRUCTURED_SETTINGS,
            "--no-session-persistence",
            "--strict-mcp-config",
            "--tools",
        ]
        .map(str::to_owned),
    );
    args.push(req.allowed_tools.join(","));
    if let Some(m) = &req.model {
        args.extend(["--model".into(), m.clone()]);
    }
    if let Some(s) = &req.system_prompt_append {
        args.extend(["--append-system-prompt".into(), s.clone()]);
    }
    args
}

/// The option of `args` the program refused as unknown: the first line of
/// `stderr_tail` that begins as the real refusal does ([`UNKNOWN_OPTION`]),
/// with a long option, `--<name>`, up to the closing quote, that is one of
/// `args`' own options ([`STRUCTURED_OPTIONS`]). The name given back is the
/// daemon's own text, never the program's. Asked only of a run that failed
/// with nothing usable on stdout.
fn refused_option(stderr_tail: &str, args: &[String]) -> Option<&'static str> {
    stderr_tail.lines().find_map(|line| {
        let rest = line.strip_prefix(UNKNOWN_OPTION)?;
        let (name, _) = rest.split_once('\'')?;
        if !name.starts_with("--") {
            return None;
        }
        STRUCTURED_OPTIONS
            .into_iter()
            .find(|option| *option == name && args.iter().any(|arg| arg == option))
    })
}

/// `major.minor.patch` of a version, as numbers.
type Version = (u64, u64, u64);

/// The version a `--version` line begins with (`2.1.332 (Claude Code)`):
/// three numbers separated by dots, then a blank or nothing. None for any
/// other line.
fn version_of(line: &str) -> Option<Version> {
    let word = line.split_whitespace().next()?;
    let mut parts = word.split('.').map(|part| {
        (!part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()))
            .then(|| part.parse::<u64>().ok())
            .flatten()
    });
    let version = (parts.next()??, parts.next()??, parts.next()??);
    parts.next().is_none().then_some(version)
}

/// A turn is given up on while claude may still run: claude is asked to stop
/// first, so it can stop what it started itself (see [`GroupKiller::stop`]).
/// What is left then is killed when the guard is dropped.
async fn give_up(group: &GroupKiller) {
    group.stop().await;
}

impl ClaudeCodeHarness {
    /// claude with `args` in `cwd`, its stdio piped, killed when dropped,
    /// leading a process group of its own (so it can be stopped together
    /// with what it started, see [`GroupKiller`]), and given the agent's
    /// environment `env` under Claude Code's sign-in rule: no plugin secret,
    /// and only the sign-in `env` assigns when it assigns one. The daemon's
    /// environment is read once, here (see [`Self::command_from`]).
    fn command(&self, args: Vec<String>, cwd: &Path, env: &AgentEnv) -> Command {
        self.command_from(args, cwd, env, std::env::vars_os())
    }

    /// [`Self::command`] from `snapshot`, the daemon's environment as read
    /// by the caller (see [`set_agent_env_from`]).
    fn command_from(
        &self,
        args: Vec<String>,
        cwd: &Path,
        env: &AgentEnv,
        snapshot: impl IntoIterator<Item = (OsString, OsString)>,
    ) -> Command {
        let mut cmd = Command::new(&self.bin);
        cmd.args(args)
            .current_dir(cwd)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .process_group(0)
            .kill_on_drop(true);
        set_agent_env_from(&mut cmd, snapshot, env, &CLAUDE_CODE_SIGN_IN);
        cmd
    }

    /// The program's version, from `<program> --version` in `cwd` with
    /// `env`, which starts no run and spends nothing: the first line it
    /// prints, when it exits with success within [`VERSION_WAIT`] and that
    /// line begins with a version ([`version_of`]). None otherwise. What it
    /// printed is never kept or logged.
    async fn version(&self, cwd: &Path, env: &AgentEnv) -> Option<Version> {
        let mut cmd = self.command(vec!["--version".into()], cwd, env);
        cmd.stdin(Stdio::null());
        // kill_on_drop: a program that does not answer in time is killed.
        let out = match tokio::time::timeout(VERSION_WAIT, cmd.output()).await {
            Ok(Ok(out)) if out.status.success() => out,
            _ => {
                tracing::debug!("the version of claude could not be read");
                return None;
            }
        };
        let text = String::from_utf8_lossy(&out.stdout);
        let version = version_of(text.lines().next().unwrap_or_default());
        if version.is_none() {
            tracing::debug!("claude's version line could not be read");
        }
        version
    }

    /// Starts [`Self::command`]. A spawn fails with the same "not found"
    /// whether claude is missing or the folder to run it in is, so a failed
    /// one is told apart by looking at the folder. The command, which holds
    /// the values of `env`, is dropped before this returns.
    async fn spawn(
        &self,
        args: Vec<String>,
        cwd: &Path,
        env: &AgentEnv,
    ) -> Result<Child, HarnessError> {
        match self.command(args, cwd, env).spawn() {
            Ok(child) => Ok(child),
            Err(e) if folder_is_missing(&tokio::fs::metadata(cwd).await) => {
                tracing::debug!("claude was not started, its working folder being gone: {e}");
                Err(HarnessError::MissingCwd(cwd.to_owned()))
            }
            Err(e) => Err(HarnessError::Spawn(e)),
        }
    }
}

/// Whether a look at the working folder (`fs::metadata` of it) shows that it
/// is not there: nothing at the path, something on the way to it that is not
/// a folder, or something there that is not one. A folder that could not be
/// looked at for another reason is not known to be missing.
fn folder_is_missing(looked: &std::io::Result<std::fs::Metadata>) -> bool {
    use std::io::ErrorKind;

    match looked {
        Ok(meta) => !meta.is_dir(),
        Err(e) => matches!(e.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory),
    }
}

#[async_trait]
impl Harness for ClaudeCodeHarness {
    async fn run_turn(
        &self,
        req: TurnRequest,
    ) -> Result<BoxStream<'static, HarnessEvent>, HarnessError> {
        let mut child = self.spawn(build_args(&req), &req.cwd, &req.env).await?;
        let stdin = child.stdin.take().expect("stdin piped");
        let stdout = child.stdout.take().expect("stdout piped");
        let stderr = child.stderr.take().expect("stderr piped");

        let stdin_task = spawn_prompt_writer(stdin, req.prompt);
        let (stderr_task, tail) = spawn_stderr_tail(stderr);

        let (tx, rx) = mpsc::channel::<HarnessEvent>(64);
        tokio::spawn(async move {
            // `child` lives in this task; dropping it (kill_on_drop) kills the
            // process, and dropping the task handles stops the prompt writer
            // (which a process holding stdin open could otherwise block
            // forever) and the stderr reader.
            let mut child = child;
            // A turn that is given up on (the stream is dropped, or the
            // daemon stops) takes down what claude started as well: a dev
            // server, an MCP server. Once claude has ended on its own, what it
            // left running is left alone.
            let mut group = GroupKiller::of(child.id());
            let _stdin_task = stdin_task;
            let mut stderr_task = stderr_task;
            let mut lines = BufReader::new(stdout).lines();
            let mut status = None;
            // When claude exited; the deadlines below only apply from then on.
            let mut exited_at: Option<Instant> = None;
            let mut read_error = None;
            loop {
                let since_exit = |limit: Duration| exited_at.unwrap_or_else(Instant::now) + limit;
                // Biased: a line already in the pipe always wins over the
                // drain deadline, so the final `result` line cannot be lost to
                // a consumer that was slow to take the lines before it.
                let line = tokio::select! {
                    biased;
                    () = tx.closed() => {
                        give_up(&group).await;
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
                    l = lines.next_line() => l,
                    // Everything claude printed was in the pipe when it exited
                    // and has been read; only a process it left behind can
                    // still hold stdout open, so stop waiting for the end.
                    () = tokio::time::sleep_until(since_exit(DRAIN_AFTER_EXIT)),
                        if exited_at.is_some() => break,
                };
                match line {
                    Ok(Some(line)) => {
                        if line.trim().is_empty() {
                            continue;
                        }
                        match parse_events(&line) {
                            Ok(events) => {
                                for ev in events {
                                    if tx.send(ev).await.is_err() {
                                        give_up(&group).await;
                                        return;
                                    }
                                }
                            }
                            Err(e) => tracing::warn!("skipping unparsable claude line: {e}"),
                        }
                    }
                    Ok(None) => break,
                    Err(e) => {
                        read_error = Some(e);
                        break;
                    }
                }
            }
            let failure = match read_error {
                Some(e) => {
                    // Its output can no longer be followed: stop claude rather
                    // than wait for it.
                    tracing::warn!("error reading claude stdout: {e}; stopping claude");
                    group.kill();
                    let _ = child.kill().await;
                    Some(format!("could not read claude's output: {e}"))
                }
                None => {
                    let status = match status {
                        Some(status) => status,
                        None => tokio::select! {
                            () = tx.closed() => {
                                give_up(&group).await;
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
                        Ok(s) => Some(format!("claude exited with {s}")),
                        Err(e) => Some(format!("failed to wait for claude: {e}")),
                    }
                }
            };
            let Some(mut message) = failure else {
                return;
            };
            // A process claude started may keep stderr open; do not wait for
            // its end past the drain deadline. The tail read so far is kept.
            let deadline = exited_at.unwrap_or_else(Instant::now) + DRAIN_AFTER_EXIT;
            let _ = tokio::time::timeout_at(deadline, &mut stderr_task.0).await;
            drop(stderr_task);
            let tail = tail_of(&lock_tail(&tail));
            if !tail.is_empty() {
                message.push_str(&format!("{STDERR_TAIL}{tail}"));
            }
            let _ = tx.send(HarnessEvent::Failed { message }).await;
        });

        Ok(ReceiverStream::new(rx).boxed())
    }

    async fn run_structured(
        &self,
        req: StructuredRequest,
    ) -> Result<StructuredResult, HarnessError> {
        let args = build_structured_args(&req);
        let mut child = self.spawn(args.clone(), &req.cwd, &req.env).await?;
        // A timeout, or dropping this call, takes down whatever claude started.
        let mut group = GroupKiller::of(child.id());
        let stdin = child.stdin.take().expect("stdin piped");
        let mut stdout = child.stdout.take().expect("stdout piped");
        let stderr = child.stderr.take().expect("stderr piped");
        let _stdin_task = spawn_prompt_writer(stdin, req.prompt.clone());
        let (mut stderr_task, tail) = spawn_stderr_tail(stderr);

        // Output is collected as it arrives so what was printed before claude
        // exited is kept even if a process it left behind holds the pipe open.
        let out: Arc<Mutex<Vec<u8>>> = Arc::default();
        let mut stdout_task = AbortOnDrop(tokio::spawn({
            let out = Arc::clone(&out);
            async move {
                let mut buf = [0u8; 8192];
                while let Ok(n) = tokio::io::AsyncReadExt::read(&mut stdout, &mut buf).await {
                    if n == 0 {
                        break;
                    }
                    out.lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .extend_from_slice(&buf[..n]);
                }
            }
        }));

        let waited = tokio::time::timeout(req.timeout, child.wait()).await;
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
                // claude did start: this is not a failure to start it.
                status
                    .map_err(|e| HarnessError::Failed(format!("failed to wait for claude: {e}")))?
            }
        };
        // Everything claude printed was in the pipe when it exited.
        let _ = tokio::time::timeout(DRAIN_AFTER_EXIT, &mut stdout_task.0).await;
        drop(stdout_task);
        let stdout_text =
            String::from_utf8_lossy(&out.lock().unwrap_or_else(|e| e.into_inner())).into_owned();

        let result = parse_cli_result(&stdout_text);
        if status.success() || result.is_ok() {
            return result;
        }
        if let Err(HarnessError::Failed(_)) = &result {
            return result;
        }
        // Non-zero exit and nothing usable on stdout.
        let _ =
            tokio::time::timeout_at(Instant::now() + DRAIN_AFTER_EXIT, &mut stderr_task.0).await;
        let tail = tail_of(&lock_tail(&tail));
        if let Some(option) = refused_option(&tail, &args) {
            // It refused the command line before the run started. An older
            // program and a newer one that dropped the option print the same
            // line: its version tells them apart. One it cannot read is not
            // called older. Neither error holds what the program printed.
            let minimum = version_of(MIN_STRUCTURED_VERSION).expect("a version");
            let older = self
                .version(&req.cwd, &req.env)
                .await
                .is_some_and(|version| version < minimum);
            return Err(if older {
                HarnessError::ProgramTooOld {
                    program: "Claude Code",
                    needs: MIN_STRUCTURED_VERSION,
                    option,
                }
            } else {
                HarnessError::ProgramLacksOption {
                    program: "Claude Code",
                    option,
                }
            });
        }
        let mut message = format!("claude exited with {status}");
        if !tail.is_empty() {
            message.push_str(&format!("{STDERR_TAIL}{tail}"));
        }
        Err(HarnessError::Failed(message))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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

    fn structured(model: Option<&str>) -> StructuredRequest {
        StructuredRequest {
            prompt: "p".into(),
            cwd: PathBuf::from("."),
            schema: serde_json::json!({"type": "object"}),
            model: model.map(str::to_owned),
            system_prompt_append: None,
            allowed_tools: vec!["Read".into()],
            timeout: Duration::from_secs(1),
            env: AgentEnv::default(),
        }
    }

    fn turn(resume: Option<&str>, model: Option<&str>, append: Option<&str>) -> TurnRequest {
        TurnRequest {
            prompt: "p".into(),
            cwd: PathBuf::from("."),
            resume_session_id: resume.map(str::to_owned),
            model: model.map(str::to_owned),
            system_prompt_append: append.map(str::to_owned),
            env: AgentEnv::default(),
        }
    }

    /// A structured request as the polish passes make it.
    fn polish_like(model: Option<&str>, append: Option<&str>) -> StructuredRequest {
        let mut req = structured(model);
        req.allowed_tools = ["Read", "Grep", "Glob"].map(String::from).to_vec();
        req.system_prompt_append = append.map(str::to_owned);
        req
    }

    #[test]
    fn a_turn_s_command_line_is_what_it_was() {
        let plain = [
            "-p",
            "--output-format",
            "stream-json",
            "--verbose",
            "--include-partial-messages",
            "--dangerously-skip-permissions",
        ];
        assert_eq!(build_args(&turn(None, None, None)), plain);
        let mut full = plain.to_vec();
        full.extend([
            "--resume",
            "s-1",
            "--model",
            "opus",
            "--append-system-prompt",
            "be brief",
        ]);
        assert_eq!(
            build_args(&turn(Some("s-1"), Some("opus"), Some("be brief"))),
            full
        );
    }

    #[test]
    fn a_structured_command_line_is_what_it_was() {
        let schema = serde_json::json!({"type": "object"}).to_string();
        let plain = [
            "-p",
            "--output-format",
            "json",
            "--json-schema",
            schema.as_str(),
            "--restricted",
            "--permission-mode",
            "dontAsk",
            "--permission-prompts",
            "none",
            "--settings",
            r#"{"permissions":{"blockReadsOutsideWorkingDirectories":true}}"#,
            "--no-session-persistence",
            "--strict-mcp-config",
            "--tools",
            "Read,Grep,Glob",
        ];
        assert_eq!(build_structured_args(&polish_like(None, None)), plain);
        let mut full = plain.to_vec();
        full.extend(["--model", "haiku", "--append-system-prompt", "terse"]);
        assert_eq!(
            build_structured_args(&polish_like(Some("haiku"), Some("terse"))),
            full
        );
    }

    #[test]
    fn only_the_recorded_refusal_of_one_of_its_own_options_is_an_unknown_option() {
        let args = build_structured_args(&structured(None));
        for (tail, option) in [
            ("error: unknown option '--restricted'", "--restricted"),
            (
                "a warning\nerror: unknown option '--permission-prompts'",
                "--permission-prompts",
            ),
            (
                "error: unknown option '--strict-mcp-config' (Did you mean --mcp-config?)",
                "--strict-mcp-config",
            ),
        ] {
            assert_eq!(refused_option(tail, &args), Some(option), "{tail}");
        }
        for tail in [
            "",
            "error: the service is busy",
            "error: option '--model <model>' argument missing",
            // Another form, another case, not at the line's start.
            "Error: Unknown option: --permission-prompts",
            "Error: unknown option '--restricted'",
            " error: unknown option '--restricted'",
            "warning: error: unknown option '--restricted'",
            // Not a long option, or no closing quote.
            "error: unknown option '-p'",
            "error: unknown option '--restricted",
            // Not an option of this command line.
            "error: unknown option '--add-dir'",
            "error: unknown option '--model'",
            "error: unknown option '--restricted-more'",
        ] {
            assert_eq!(refused_option(tail, &args), None, "{tail}");
        }
        // `--model` is one when the command line holds it.
        let with_model = build_structured_args(&structured(Some("haiku")));
        assert_eq!(
            refused_option("error: unknown option '--model'", &with_model),
            Some("--model")
        );
        // Every option the command line can hold is one the match knows.
        let mut full = structured(Some("haiku"));
        full.system_prompt_append = Some("terse".into());
        for arg in build_structured_args(&full) {
            if arg.starts_with("--") {
                assert!(STRUCTURED_OPTIONS.contains(&arg.as_str()), "{arg}");
            }
        }
    }

    #[test]
    fn a_version_line_is_read_only_in_its_one_form() {
        assert_eq!(version_of("2.1.332 (Claude Code)"), Some((2, 1, 332)));
        assert_eq!(version_of("2.1.259"), Some((2, 1, 259)));
        assert_eq!(version_of(MIN_STRUCTURED_VERSION), Some((2, 1, 259)));
        for line in [
            "",
            "Claude Code 2.1.332",
            "2.1",
            "2.1.332.4",
            "2.1.x",
            "v2.1.332",
            "2..332",
            "2.1.332-beta",
            "99999999999999999999.1.1",
        ] {
            assert_eq!(version_of(line), None, "{line}");
        }
        assert!(version_of("2.1.200").unwrap() < version_of("2.1.259").unwrap());
        assert!(version_of("2.2.0").unwrap() > version_of("2.1.259").unwrap());
    }

    #[test]
    fn claude_is_given_the_agent_s_environment() {
        use std::ffi::OsStr;

        use smithagents_plugin_host::Secret;

        // The real path, through `std::env::vars_os()`. It changes nothing
        // and looks only at the names it chose: `PATH`, which cargo runs
        // every test with, and its own. What the builder drops is proved
        // below with a snapshot of the test's own.
        let harness = ClaudeCodeHarness {
            bin: PathBuf::from("claude"),
        };
        // Made up.
        let given = AgentEnv::new(vec![(
            "A1_CLAUDE_COMMAND_VAR".into(),
            Secret::new("given-5ecret"),
        )]);
        let cmd = harness.command(vec!["-p".into()], Path::new("."), &given);
        let envs: std::collections::HashMap<_, _> = cmd.as_std().get_envs().collect();
        let val = |name: &str| envs.get(OsStr::new(name)).copied();
        // Cleared, then built: an inherited variable is one of the
        // command's own entries, and nothing is removed by name.
        assert!(
            envs.contains_key(OsStr::new("PATH")),
            "the daemon's PATH is not among the command's own variables"
        );
        assert!(
            envs.values().all(Option::is_some),
            "nothing is removed by name"
        );
        assert_eq!(
            val("A1_CLAUDE_COMMAND_VAR"),
            Some(Some(OsStr::new("given-5ecret")))
        );
        // A value goes into the environment only, never onto the command line.
        assert!(cmd.as_std().get_args().all(|arg| arg != "given-5ecret"));
    }

    #[test]
    fn claude_is_given_claude_code_s_sign_in_rule() {
        use std::collections::HashMap;
        use std::ffi::{OsStr, OsString};

        use smithagents_plugin_host::Secret;

        // A daemon's environment of the test's own (every value made up):
        // the process's environment is neither read nor changed. A turn and
        // a structured run build their commands alike, through `command`.
        let daemon: Vec<(OsString, OsString)> = [
            ("PATH", "/usr/bin"),
            ("ANTHROPIC_API_KEY", "api-5ecret"),
            ("CLAUDE_CODE_USE_BEDROCK", "1"),
            ("ANTHROPIC_BASE_URL", "https://gateway.invalid"),
            ("SMITHAGENTS_SECRET_X__TOKEN", "plugin-5ecret"),
        ]
        .into_iter()
        .map(|(k, v)| (OsString::from(k), OsString::from(v)))
        .collect();
        let harness = ClaudeCodeHarness {
            bin: PathBuf::from("claude"),
        };
        let given = AgentEnv::new(vec![(
            "CLAUDE_CODE_OAUTH_TOKEN".into(),
            Secret::new("assigned-5ecret"),
        )]);
        let cmd = harness.command_from(vec!["-p".into()], Path::new("."), &given, daemon);
        let envs: HashMap<&OsStr, Option<&OsStr>> = cmd.as_std().get_envs().collect();
        // The assigned token, and none of the daemon's sign-in or plugin
        // secret.
        let want: HashMap<&OsStr, Option<&OsStr>> = [
            ("PATH", "/usr/bin"),
            ("CLAUDE_CODE_OAUTH_TOKEN", "assigned-5ecret"),
        ]
        .into_iter()
        .map(|(k, v)| (OsStr::new(k), Some(OsStr::new(v))))
        .collect();
        assert_eq!(envs, want);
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
}
