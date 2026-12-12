//! A sandboxed turn through the Claude Code harness: the process the adapter
//! builds, the environment it is given, its stderr sorted, and its grace.
//! The sandbox tool is a stand-in script; no real tool is ever run.
#![cfg(unix)]

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use futures::StreamExt;
use smithagents_core::agent::{AgentProgram, Isolation};
use smithagents_core::ids::AgentId;
use smithagents_core::sandbox::{AgentSandbox, BoxPolicy, SandboxKind};
use smithagents_plugin_host::Secret;
use smithagents_server::harness::claude::ClaudeCodeHarness;
use smithagents_server::harness::{Harness, HarnessEvent, TurnPlace, TurnRequest};
use smithagents_server::sandbox::fake::{FakeCall, FakeSandbox};
use smithagents_server::sandbox::routes::RouteTable;
use smithagents_server::sandbox::{
    AfterTurn, SandboxAdapter, SandboxRefusal, SandboxRun, SandboxStop, SandboxTurnEnd,
    SandboxedAgent, Spawn, StderrLine, StderrSorter, ToolAnswer, ToolRecord,
};
use smithagents_server::secrets::AgentEnv;
use smithagents_test_support::{claude_fixture, fake_claude, shell_script};

/// How long a test waits for what it is about to happen; reaching it means
/// the thing did not happen.
const PATIENCE: Duration = Duration::from_secs(60);
/// Seconds a fake claude sleeps when only being stopped is to end it: far
/// longer than [`PATIENCE`].
const OUTLASTS_PATIENCE: &str = "600";

/// The stand-in tool's body, after the guard line `shell_script` writes.
const TOOL_BODY: &str = r#"echo "fake-sandbox: run seam-1" >&2
printf '%s\n' "$@" > "$SEAM_ARGS"
{ [ -n "${HOME+x}" ] && echo HOME; [ -n "${ONLY_THIS+x}" ] && echo ONLY_THIS; [ -n "${NPM_TOKEN+x}" ] && echo NPM_TOKEN; [ -n "${ANTHROPIC_API_KEY+x}" ] && echo ANTHROPIC_API_KEY; } > "$SEAM_ENV"
echo "fake-sandbox: running a box" >&2
echo "fake-sandbox error: the tool broke" >&2
exec "$SEAM_CLAUDE" "$@""#;

struct Seam {
    dir: tempfile::TempDir,
    fake: Arc<FakeSandbox>,
    run: Arc<SandboxRun>,
    harness: ClaudeCodeHarness,
}

impl Seam {
    fn file(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }

    fn request(&self) -> TurnRequest {
        TurnRequest {
            program: AgentProgram::ClaudeCode,
            prompt: "hello there".into(),
            cwd: self.run.agent.folder.clone(),
            resume_session_id: None,
            model: None,
            effort: None,
            system_prompt_append: None,
            env: self.run.env.clone(),
            place: TurnPlace::Sandboxed(Arc::clone(&self.run)),
            mode: smithagents_core::agent::TurnMode::Agent,
        }
    }
}

/// A sandboxed agent whose tool is the stand-in, whose routes pass `ONLY_THIS`
/// and hold `NPM_TOKEN` back; the adapter also gives `more`.
fn seam(more: &[(&str, &str)]) -> Seam {
    seam_in(new_dir(), more)
}

fn new_dir() -> tempfile::TempDir {
    tempfile::tempdir().unwrap_or_else(|e| panic!("no temporary folder: {e}"))
}

/// [`seam`] in a folder the test made, to name files in it first.
fn seam_in(dir: tempfile::TempDir, more: &[(&str, &str)]) -> Seam {
    seam_running(dir, more, TOOL_BODY)
}

/// [`seam_in`] whose tool is the stand-in `body`.
fn seam_running(dir: tempfile::TempDir, more: &[(&str, &str)], body: &str) -> Seam {
    let folder = dir.path().join("work");
    std::fs::create_dir(&folder).unwrap_or_else(|e| panic!("no working folder: {e}"));
    let tool = shell_script(&dir.path().join("seam-tool"), body);
    let path = |name: &str| dir.path().join(name).to_string_lossy().into_owned();
    let mut giving = vec![
        ("SEAM_ARGS".to_owned(), path("seam-args")),
        ("SEAM_ENV".to_owned(), path("seam-env")),
        (
            "SEAM_CLAUDE".to_owned(),
            fake_claude().to_string_lossy().into_owned(),
        ),
        (
            "FAKE_CLAUDE_FIXTURE".to_owned(),
            claude_fixture().to_string_lossy().into_owned(),
        ),
    ];
    giving.extend(more.iter().map(|(k, v)| ((*k).to_owned(), (*v).to_owned())));
    let fake = Arc::new(FakeSandbox::new());
    fake.giving(giving);
    let adapter: Arc<dyn SandboxAdapter> = fake.clone();
    let run = SandboxRun {
        agent: SandboxedAgent {
            id: AgentId::new(),
            kind: SandboxKind::StrandsBox,
            sandbox: AgentSandbox {
                provider: SandboxKind::StrandsBox,
                policy: Some(BoxPolicy::Scoped),
            },
            isolation: Isolation::Worktree,
            program: AgentProgram::ClaudeCode,
            folder,
            repository: dir.path().join("repository"),
            branch: None,
            tool,
            fixed_env: Vec::new(),
            made_with: None,
        },
        adapter,
        routes: RouteTable {
            plain: vec!["ONLY_THIS".into()],
            held_back: vec!["NPM_TOKEN".into()],
            ..RouteTable::default()
        },
        env: AgentEnv::default()
            .with("ONLY_THIS", Secret::new("only-this-5ecret"))
            .with("NPM_TOKEN", Secret::new("npm-5ecret")),
        run_id: OnceLock::new(),
    };
    Seam {
        dir,
        fake,
        run: Arc::new(run),
        harness: ClaudeCodeHarness::new(fake_claude()),
    }
}

fn lines_of(file: &Path) -> Vec<String> {
    std::fs::read_to_string(file)
        .unwrap_or_else(|e| panic!("{} was not written: {e}", file.display()))
        .lines()
        .map(str::to_owned)
        .collect()
}

async fn collect(seam: &Seam) -> Vec<HarnessEvent> {
    let stream = seam
        .harness
        .run_turn(seam.request())
        .await
        .unwrap_or_else(|e| panic!("the turn did not start: {e}"));
    tokio::time::timeout(PATIENCE, stream.collect())
        .await
        .unwrap_or_else(|_| panic!("the turn's stream did not end within {PATIENCE:?}"))
}

#[tokio::test]
async fn a_sandboxed_turn_runs_what_the_adapter_builds_with_only_its_environment() {
    let seam = seam(&[]);

    let events = collect(&seam).await;

    assert!(
        matches!(events.first(), Some(HarnessEvent::SessionStarted { .. })),
        "{events:?}"
    );
    assert!(
        events
            .iter()
            .any(|e| matches!(e, HarnessEvent::AssistantText { .. })),
        "{events:?}"
    );
    assert!(
        events
            .iter()
            .any(|e| matches!(e, HarnessEvent::TurnCompleted { .. })),
        "{events:?}"
    );
    // The arguments the adapter was asked about are the ones the tool got.
    let calls = seam.fake.calls();
    let [FakeCall::TurnCommand { agent, args }] = calls.as_slice() else {
        panic!("one turn command was expected: {calls:?}");
    };
    assert_eq!(*agent, seam.run.agent.id);
    assert_eq!(lines_of(&seam.file("seam-args")), *args);
    for want in ["-p", "--output-format", "stream-json"] {
        assert!(args.iter().any(|arg| arg == want), "{want}: {args:?}");
    }
    // Its environment is what the adapter gave: the route's variable, none of
    // the daemon's own (this test process has a HOME) and none held back.
    assert_eq!(lines_of(&seam.file("seam-env")), ["ONLY_THIS"]);
}

#[tokio::test]
async fn a_sign_in_route_reaches_the_tool_as_the_route_says_and_nothing_else_does() {
    let mut seam = seam(&[]);
    let run = Arc::make_mut(&mut seam.run);
    run.routes.sign_in = vec!["ANTHROPIC_API_KEY".into()];
    run.env = run
        .env
        .clone()
        .with("ANTHROPIC_API_KEY", Secret::new("sign-in-5ecret"))
        .with("SOME_OTHER", Secret::new("other-5ecret"));

    let events = collect(&seam).await;

    assert!(
        events
            .iter()
            .any(|e| matches!(e, HarnessEvent::TurnCompleted { .. })),
        "{events:?}"
    );
    // The sign-in variable and the plain route's; not the one held back, and
    // not one no route names.
    assert_eq!(
        lines_of(&seam.file("seam-env")),
        ["ONLY_THIS", "ANTHROPIC_API_KEY"]
    );
}

/// The message of the `Failed` event the turn of `seam` ends with.
async fn failure_message_of(seam: &Seam) -> String {
    let events = collect(seam).await;
    events
        .iter()
        .find_map(|e| match e {
            HarnessEvent::Failed { message } => Some(message.clone()),
            _ => None,
        })
        .unwrap_or_else(|| panic!("no Failed event: {events:?}"))
}

#[tokio::test]
async fn the_tool_s_error_is_the_failure_s_sentence_and_said_once() {
    let message = failure_message_of(&seam(&[("FAKE_CLAUDE_EXIT", "1")])).await;
    assert!(message.starts_with("claude exited with "), "{message}");
    assert!(
        message.contains(". fake-sandbox error: the tool broke"),
        "{message}"
    );
    assert_eq!(
        message
            .matches("fake-sandbox error: the tool broke")
            .count(),
        1,
        "{message}"
    );
    assert!(!message.contains("fake-sandbox: run"), "{message}");
}

#[tokio::test]
async fn the_sorter_writes_the_run_the_turn_carries() {
    let s = seam(&[]);
    collect(&s).await;
    assert_eq!(s.run.run_id.get().map(String::as_str), Some("seam-1"));
}

/// A tool whose process left behind writes its line naming the run after the
/// program has ended.
/// It polls the shell's own pid, which the program keeps when it is
/// `exec`ed, and writes once that process is gone (at most 300 tries, 10 ms
/// apart), so it never races a clock.
const LATE_BODY: &str = r#"parent=$$
( tries=0
  while kill -0 "$parent" 2>/dev/null && [ "$tries" -lt 300 ]; do
    sleep 0.01
    tries=$((tries + 1))
  done
  echo "fake-sandbox: run late-1" >&2 ) >/dev/null &
exec "$SEAM_CLAUDE" "$@""#;

/// A tool whose process left behind holds stderr open for much longer than
/// the harness waits for it, and never writes.
const HOLDING_BODY: &str = r#"( exec sleep 12 ) >/dev/null &
exec "$SEAM_CLAUDE" "$@""#;

#[tokio::test]
async fn a_run_that_ends_well_is_not_held_by_a_process_left_holding_stderr() {
    let s = seam_running(new_dir(), &[], HOLDING_BODY);
    let started = Instant::now();
    let events = collect(&s).await;
    assert!(
        started.elapsed() < Duration::from_secs(10),
        "the turn waited {:?} for a process that holds stderr",
        started.elapsed()
    );
    assert!(
        events
            .iter()
            .any(|e| matches!(e, HarnessEvent::TurnCompleted { .. })),
        "{events:?}"
    );
    assert_eq!(s.run.run_id.get(), None);
}

#[tokio::test]
async fn a_run_that_ends_well_waits_for_the_tool_s_last_stderr_line() {
    let s = seam_running(new_dir(), &[], LATE_BODY);
    let events = collect(&s).await;
    assert!(
        events
            .iter()
            .any(|e| matches!(e, HarnessEvent::TurnCompleted { .. })),
        "{events:?}"
    );
    assert_eq!(s.run.run_id.get().map(String::as_str), Some("late-1"));
}

#[tokio::test]
async fn the_tool_s_stderr_is_sorted() {
    let message = failure_message_of(&seam(&[("FAKE_CLAUDE_EXIT", "3")])).await;
    assert!(
        message.contains("fake-sandbox error: the tool broke"),
        "{message}"
    );
    assert!(
        !message.contains("fake-sandbox: running a box"),
        "{message}"
    );
}

/// The pid written to `file`, once it is there.
async fn pid_from(file: &Path) -> String {
    let start = Instant::now();
    loop {
        if let Ok(pid) = std::fs::read_to_string(file) {
            if !pid.trim().is_empty() {
                return pid.trim().to_owned();
            }
        }
        assert!(
            start.elapsed() < PATIENCE,
            "{} was never written",
            file.display()
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

fn pid_alive(pid: &str) -> bool {
    use rustix::process::{test_kill_process, waitid, Pid, WaitId, WaitIdOptions};
    let pid = pid.parse().ok().and_then(Pid::from_raw);
    let pid = pid.unwrap_or_else(|| panic!("{pid:?} is not a pid"));
    let peek = WaitIdOptions::EXITED | WaitIdOptions::NOHANG | WaitIdOptions::NOWAIT;
    match waitid(WaitId::Pid(pid), peek) {
        Ok(ended) => ended.is_none(),
        // Not a child of this process.
        Err(_) => test_kill_process(pid).is_ok(),
    }
}

/// Gives the harness's tasks a turn and the processes real time, without
/// moving tokio's clock when it is paused. While the clock is paused, wait
/// only with this (see `claude_harness.rs`).
async fn let_others_run() {
    tokio::task::yield_now().await;
    std::thread::sleep(Duration::from_millis(20));
}

#[tokio::test]
async fn a_dropped_sandboxed_turn_waits_the_adapter_s_grace_before_kill() {
    let dir = new_dir();
    let (pid_file, asked) = (dir.path().join("pid"), dir.path().join("asked"));
    let seam = seam_in(
        dir,
        &[
            ("FAKE_CLAUDE_SLEEP", OUTLASTS_PATIENCE),
            (
                "FAKE_CLAUDE_PID_FILE",
                pid_file.to_str().unwrap_or_default(),
            ),
            ("FAKE_CLAUDE_TERM_FILE", asked.to_str().unwrap_or_default()),
            ("FAKE_CLAUDE_IGNORE_TERM", "1"),
        ],
    );
    seam.fake.with_grace(Duration::from_secs(30));
    let mut stream = seam
        .harness
        .run_turn(seam.request())
        .await
        .unwrap_or_else(|e| panic!("the turn did not start: {e}"));
    let first = tokio::time::timeout(PATIENCE, stream.next())
        .await
        .unwrap_or_else(|_| panic!("no first event"));
    assert!(
        matches!(first, Some(HarnessEvent::SessionStarted { .. })),
        "{first:?}"
    );
    let claude = pid_from(&pid_file).await;

    // tokio's clock stands still from here until the test moves it.
    tokio::time::pause();
    drop(stream);

    let start = Instant::now();
    while !asked.exists() {
        assert!(
            pid_alive(&claude),
            "claude ended before it was asked to stop"
        );
        assert!(start.elapsed() < PATIENCE, "claude was never asked to stop");
        let_others_run().await;
    }
    // Ten seconds on: past `STOP_GRACE` (2 s), inside the adapter's 30.
    tokio::time::advance(Duration::from_secs(10)).await;
    let_others_run().await;
    assert!(
        pid_alive(&claude),
        "it was killed after the default grace, not the adapter's"
    );

    // Past the adapter's grace: the kill.
    tokio::time::advance(Duration::from_secs(25)).await;
    while pid_alive(&claude) {
        assert!(
            start.elapsed() < PATIENCE,
            "claude was not killed once the adapter's grace had passed"
        );
        let_others_run().await;
    }
    tokio::time::resume();
}

/// A sorter for which every line is the program's.
struct ProgramLines;

impl StderrSorter for ProgramLines {
    fn line(&mut self, _line: &str) -> StderrLine {
        StderrLine::Program
    }

    fn sentence(&self) -> Option<String> {
        None
    }
}

/// An adapter that keeps the program's file each turn was given.
#[derive(Default)]
struct Probe {
    files: Mutex<Vec<Option<PathBuf>>>,
}

#[async_trait]
impl SandboxAdapter for Probe {
    fn wraps(&self) -> Vec<AgentProgram> {
        vec![AgentProgram::ClaudeCode]
    }

    async fn check(&self, _file: &Path) -> ToolAnswer {
        ToolAnswer::default()
    }

    async fn prepare(&self, _agent: &SandboxedAgent) -> Result<(), SandboxRefusal> {
        Ok(())
    }

    async fn before_turn(&self, _run: &SandboxRun) -> Result<(), SandboxRefusal> {
        Ok(())
    }

    fn turn_command(
        &self,
        run: &SandboxRun,
        program_file: &Path,
        program_args: Vec<String>,
    ) -> Spawn {
        self.files
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(Some(program_file.to_path_buf()));
        Spawn {
            file: fake_claude(),
            args: program_args,
            env: vec![(
                "FAKE_CLAUDE_FIXTURE".into(),
                claude_fixture().into_os_string(),
            )],
            cwd: run.agent.folder.clone(),
        }
    }

    fn stderr_sorter(&self, _run: &Arc<SandboxRun>) -> Box<dyn StderrSorter> {
        Box::new(ProgramLines)
    }

    fn stop(&self) -> SandboxStop {
        SandboxStop {
            grace: Duration::from_secs(1),
        }
    }

    async fn after_turn(&self, _run: &SandboxRun, _turn: &SandboxTurnEnd) -> AfterTurn {
        AfterTurn {
            record: ToolRecord::Unreadable,
            clean_again_after: None,
            said: None,
        }
    }

    async fn remove(&self, _agent: &SandboxedAgent, _discard: bool) -> Result<(), SandboxRefusal> {
        Ok(())
    }

    async fn sweep(&self, _file: &Path, _keep: &[AgentId]) {}
}

#[tokio::test]
async fn the_adapter_is_given_the_program_s_file_the_harness_runs() {
    let mut seam = seam(&[]);
    let probe = Arc::new(Probe::default());
    Arc::make_mut(&mut seam.run).adapter = probe.clone();
    seam.harness = ClaudeCodeHarness::new(PathBuf::from("/path/to/claude-program"));

    let events = collect(&seam).await;

    assert!(
        events
            .iter()
            .any(|e| matches!(e, HarnessEvent::TurnCompleted { .. })),
        "{events:?}"
    );
    let files = probe.files.lock().unwrap_or_else(PoisonError::into_inner);
    assert_eq!(*files, [Some(PathBuf::from("/path/to/claude-program"))]);
}
