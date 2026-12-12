use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use futures::StreamExt;
use smithagents_core::agent::{AgentProgram, TurnMode};
use smithagents_core::limits::{PlanStatus, RateLimitReading, TurnUsage};
use smithagents_plugin_host::Secret;
use smithagents_server::harness::claude::ClaudeCodeHarness;
use smithagents_server::harness::{
    Harness, HarnessError, HarnessEvent, StructuredRequest, TurnPlace, TurnRequest,
};
use smithagents_server::secrets::AgentEnv;

const FIXTURE: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/fixtures/claude_stream_hello.jsonl"
);
/// A turn the plan refuses: an init line, a `rejected` rate-limit line and an
/// error result with usage, written by hand.
const RATE_LIMITED: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/fixtures/claude_stream_rate_limited.jsonl"
);
/// A turn that reads, writes and runs a command.
const TOOL_USE: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/fixtures/claude_stream_tool_use.jsonl"
);

/// How long a test waits for what it is about to happen: a file the fake
/// writes, a process gone, a turn's stream ended. Generous, so a busy machine
/// does not fail a test; reaching it means the thing did not happen.
const PATIENCE: Duration = Duration::from_secs(60);
/// Seconds a fake claude, or a process it started, sleeps when only being
/// stopped is to end it: far longer than [`PATIENCE`], so it cannot end on its
/// own while a test waits for it to be stopped.
const OUTLASTS_PATIENCE: &str = "600";
/// Seconds a process claude leaves behind holds its stdout or stderr open:
/// more than the harness's second of draining once claude has exited, less
/// than its ten seconds of reading after that. A turn that ended before the
/// process let go neither waited for it nor ran to the ten seconds.
const HOLDS_THE_PIPE: &str = "8";

struct Env {
    dir: tempfile::TempDir,
    harness: ClaudeCodeHarness,
}

impl Env {
    fn args_file(&self) -> PathBuf {
        self.dir.path().join("args")
    }
}

/// `value` as one single-quoted `sh` word, a quote in it included.
fn sh_quoted(value: &str) -> String {
    format!("'{}'", value.replace('\'', r"'\''"))
}

/// Builds a per-test wrapper script that exports `vars` and execs fake-claude.
fn setup(vars: &[(&str, &str)]) -> Env {
    let dir = tempfile::tempdir().unwrap();
    let fake = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/bin/fake-claude");
    let mut script = String::from("#!/bin/sh\n");
    script.push_str(&format!(
        "export FAKE_CLAUDE_ARGS_FILE={}\n",
        sh_quoted(dir.path().join("args").to_str().unwrap())
    ));
    for (k, v) in vars {
        script.push_str(&format!("export {k}={}\n", sh_quoted(v)));
    }
    script.push_str(&format!("exec {} \"$@\"\n", sh_quoted(fake)));
    let wrapper = dir.path().join("claude");
    std::fs::write(&wrapper, script).unwrap();
    std::fs::set_permissions(&wrapper, std::fs::Permissions::from_mode(0o755)).unwrap();
    Env {
        dir,
        harness: ClaudeCodeHarness::new(wrapper),
    }
}

fn req(cwd: &Path, resume: Option<&str>) -> TurnRequest {
    TurnRequest {
        program: AgentProgram::ClaudeCode,
        prompt: "hello there".into(),
        cwd: cwd.to_path_buf(),
        resume_session_id: resume.map(str::to_owned),
        model: None,
        effort: None,
        system_prompt_append: None,
        env: AgentEnv::default(),
        place: TurnPlace::Host,
        mode: TurnMode::Agent,
    }
}

async fn collect(env: &Env, r: TurnRequest) -> Vec<HarnessEvent> {
    env.harness.run_turn(r).await.unwrap().collect().await
}

/// The events of an Ask turn whose program printed `stderr` and exited 1,
/// and the arguments it was given, one a line.
async fn an_ask_turn_refused_with(stderr: &str) -> (Vec<HarnessEvent>, String) {
    let env = setup(&[("FAKE_CLAUDE_STDERR", stderr), ("FAKE_CLAUDE_EXIT", "1")]);
    let r = TurnRequest {
        mode: TurnMode::Ask,
        ..req(env.dir.path(), None)
    };
    let events = collect(&env, r).await;
    let args = std::fs::read_to_string(env.args_file())
        .unwrap_or_else(|e| panic!("the program was not given its arguments: {e}"));
    (events, args)
}

/// Whether the arguments, one a line, hold Ask's tools and not the bypass.
fn holds_ask_s_line(args: &str) -> bool {
    args.lines().any(|arg| arg == "--tools")
        && !args
            .lines()
            .any(|arg| arg == "--dangerously-skip-permissions")
}

#[tokio::test]
async fn a_refused_option_of_a_mode_fails_the_turn_with_the_daemon_s_sentence() {
    let (events, args) = an_ask_turn_refused_with("error: unknown option '--tools'").await;
    let sentence = HarnessError::ProgramLacksOption {
        program: "Claude Code",
        option: "--tools",
    }
    .to_string();
    assert_eq!(
        events[events.len().saturating_sub(2)..],
        [
            HarnessEvent::OptionRefused,
            HarnessEvent::Failed { message: sentence }
        ],
        "{events:?}"
    );
    assert!(holds_ask_s_line(&args), "{args:?}");
}

#[tokio::test]
async fn an_unknown_option_the_turn_did_not_give_is_left_as_it_was() {
    let (events, args) = an_ask_turn_refused_with("error: unknown option '--frobnicate'").await;
    assert!(!events.contains(&HarnessEvent::OptionRefused), "{events:?}");
    match events.last() {
        Some(HarnessEvent::Failed { message }) => {
            assert!(message.starts_with("claude exited with"), "{message}");
            assert!(
                message.ends_with("; stderr: error: unknown option '--frobnicate'"),
                "{message}"
            );
        }
        other => panic!("expected Failed, got {other:?}"),
    }
    assert!(holds_ask_s_line(&args), "{args:?}");
}

#[tokio::test]
async fn args_include_stream_json_and_bypass_permissions() {
    let env = setup(&[("FAKE_CLAUDE_FIXTURE", FIXTURE)]);
    let mut r = req(env.dir.path(), None);
    r.model = Some("opus".into());
    r.system_prompt_append = Some("be brief".into());
    collect(&env, r).await;
    let args = std::fs::read_to_string(env.args_file()).unwrap();
    // `-p` is a flag; the prompt goes to stdin, never on the command line.
    assert!(args.lines().any(|arg| arg == "-p"), "{args:?}");
    assert!(!args.contains("hello there"), "{args:?}");
    for needle in [
        "--output-format\nstream-json",
        "--verbose",
        "--include-partial-messages",
        "--dangerously-skip-permissions",
        "--model\nopus",
        "--append-system-prompt\nbe brief",
    ] {
        assert!(args.contains(needle), "missing {needle:?} in {args:?}");
    }
    // Chat turns keep the user's MCP servers; only polish runs drop them.
    assert!(
        !args.lines().any(|arg| arg.contains("mcp-config")),
        "{args:?}"
    );
    // Nor is a chat turn confined as a structured run is: an intent's agent
    // keeps its tools.
    for never in [
        "--restricted",
        "--permission-mode",
        "--permission-prompts",
        "--settings",
    ] {
        assert!(!args.lines().any(|arg| arg == never), "{never}: {args:?}");
    }
}

/// Runs one turn with `prompt` against a fake-claude that records its stdin,
/// and returns the events, what arrived on stdin and the argv.
async fn turn_with_prompt(prompt: &str) -> (Vec<HarnessEvent>, Vec<u8>, String) {
    let scratch = tempfile::tempdir().unwrap();
    let stdin_file = scratch.path().join("stdin");
    let env = setup(&[
        ("FAKE_CLAUDE_FIXTURE", FIXTURE),
        ("FAKE_CLAUDE_STDIN_FILE", stdin_file.to_str().unwrap()),
    ]);
    let mut r = req(env.dir.path(), None);
    r.prompt = prompt.to_owned();
    let events = collect_within(&env, r, PATIENCE).await;
    let stdin = std::fs::read(&stdin_file).unwrap();
    let args = std::fs::read_to_string(env.args_file()).unwrap();
    (events, stdin, args)
}

#[tokio::test]
async fn prompt_goes_to_stdin_even_when_it_looks_like_options() {
    // A markdown list and a diff header would be parsed as options in argv.
    let prompt = "- item\n--- a/x";
    let (events, stdin, args) = turn_with_prompt(prompt).await;
    assert!(
        matches!(events.last(), Some(HarnessEvent::TurnCompleted { .. })),
        "{events:?}"
    );
    assert_eq!(String::from_utf8(stdin).unwrap(), prompt);
    assert!(
        !args.contains("item") && !args.contains("a/x"),
        "the prompt leaked into argv: {args:?}"
    );
}

#[tokio::test]
async fn large_prompt_arrives_intact_on_stdin() {
    // Several hundred KB, far beyond a pipe buffer, with multi-byte characters.
    let prompt: String = (0..12_000)
        .map(|i| format!("line {i}: naïve résumé — {}\n", "x".repeat(20)))
        .collect();
    assert!(prompt.len() > 500 * 1024, "{}", prompt.len());
    let (events, stdin, _) = turn_with_prompt(&prompt).await;
    assert!(
        matches!(events.last(), Some(HarnessEvent::TurnCompleted { .. })),
        "{events:?}"
    );
    assert_eq!(stdin.len(), prompt.len());
    assert!(stdin == prompt.as_bytes(), "the prompt arrived altered");
}

#[tokio::test]
async fn claude_that_never_reads_stdin_does_not_block_the_turn() {
    // This fake-claude ignores stdin: writing a prompt bigger than the pipe
    // buffer fails once it exits, and the turn ends normally.
    let env = setup(&[("FAKE_CLAUDE_FIXTURE", FIXTURE)]);
    let mut r = req(env.dir.path(), None);
    r.prompt = "y".repeat(2 * 1024 * 1024);
    let events = collect_within(&env, r, PATIENCE).await;
    assert!(
        matches!(events.last(), Some(HarnessEvent::TurnCompleted { .. })),
        "{events:?}"
    );
    assert!(!events
        .iter()
        .any(|e| matches!(e, HarnessEvent::Failed { .. })));
}

#[tokio::test]
async fn resume_flag_present_only_when_session_given() {
    let env = setup(&[("FAKE_CLAUDE_FIXTURE", FIXTURE)]);
    collect(&env, req(env.dir.path(), Some("abc"))).await;
    let args = std::fs::read_to_string(env.args_file()).unwrap();
    assert!(args.contains("--resume\nabc"), "{args:?}");

    collect(&env, req(env.dir.path(), None)).await;
    let args = std::fs::read_to_string(env.args_file()).unwrap();
    assert!(!args.contains("--resume"), "{args:?}");
    assert!(!args.contains("--model"), "{args:?}");
    assert!(!args.contains("--append-system-prompt"), "{args:?}");
}

#[tokio::test]
async fn streams_events_from_fixture() {
    let env = setup(&[("FAKE_CLAUDE_FIXTURE", FIXTURE)]);
    let events = collect(&env, req(env.dir.path(), None)).await;
    assert!(matches!(
        events.first(),
        Some(HarnessEvent::SessionStarted { .. })
    ));
    assert!(matches!(
        events.last(),
        Some(HarnessEvent::TurnCompleted {
            is_error: false,
            ..
        })
    ));
    assert!(events
        .iter()
        .any(|e| matches!(e, HarnessEvent::AssistantText { .. })));
    assert!(!events
        .iter()
        .any(|e| matches!(e, HarnessEvent::Failed { .. })));
}

/// The lines of a fixture of `tests/fixtures`, each as JSON.
fn fixture_lines(name: &str) -> Result<Vec<serde_json::Value>, String> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name);
    let raw = std::fs::read_to_string(&path).map_err(|e| format!("{name} is not read: {e}"))?;
    raw.lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| serde_json::from_str(line).map_err(|e| format!("{name} has a bad line: {e}")))
        .collect()
}

/// `source`'s lines with `change` applied to line `at`, then compared line
/// for line with `copy`: the copy differs only where `change` says.
fn differs_only_by(
    source: &str,
    copy: &str,
    at: usize,
    change: impl Fn(&mut serde_json::Value),
) -> Result<(), String> {
    let mut want = fixture_lines(source)?;
    let got = fixture_lines(copy)?;
    let line = want
        .get_mut(at)
        .ok_or_else(|| format!("{source} has no line {at}"))?;
    let before = line.clone();
    change(line);
    if *line == before {
        return Err(format!("the change did nothing to {source}'s line {at}"));
    }
    if want == got {
        Ok(())
    } else {
        Err(format!("{copy} differs from {source} beside the change"))
    }
}

#[test]
fn the_helper_fixture_differs_from_the_recorded_hello_stream_only_in_its_key_source() {
    differs_only_by(
        "claude_stream_hello.jsonl",
        "claude_stream_api_key_helper.jsonl",
        0,
        |line| line["apiKeySource"] = "apiKeyHelper".into(),
    )
    .unwrap_or_else(|e| panic!("{e}"));
    for (copy, word) in [
        ("claude_stream_account_on_hold.jsonl", "account_on_hold"),
        (
            "claude_stream_org_not_allowed.jsonl",
            "oauth_org_not_allowed",
        ),
    ] {
        differs_only_by("claude_stream_auth_failed.jsonl", copy, 2, |line| {
            line["error"] = word.into();
        })
        .unwrap_or_else(|e| panic!("{e}"));
    }
}

#[tokio::test]
async fn the_new_fixtures_stream_their_readings() {
    use smithagents_server::harness::{KeySource, Refusal, SignInReading};
    let fixture = |name: &str| format!("{}/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"));
    let env = setup(&[(
        "FAKE_CLAUDE_FIXTURE",
        &fixture("claude_stream_api_key_helper.jsonl"),
    )]);
    let events = collect(&env, req(env.dir.path(), None)).await;
    assert!(
        events.contains(&HarnessEvent::SignIn(SignInReading::KeySource(
            KeySource::ApiKeyHelper
        )))
    );
    assert!(events.contains(&HarnessEvent::SignIn(SignInReading::ResultCarriesStatus)));
    for (name, want) in [
        (
            "claude_stream_account_on_hold.jsonl",
            Refusal::AccountOnHold,
        ),
        (
            "claude_stream_org_not_allowed.jsonl",
            Refusal::OrganizationNotAllowed,
        ),
    ] {
        let env = setup(&[("FAKE_CLAUDE_FIXTURE", &fixture(name))]);
        let events = collect(&env, req(env.dir.path(), None)).await;
        assert!(events.contains(&HarnessEvent::Refusal(want)), "{name}");
    }
}

#[tokio::test]
async fn a_refused_turn_reports_the_plan_and_its_usage() {
    let env = setup(&[("FAKE_CLAUDE_FIXTURE", RATE_LIMITED)]);
    let events = collect(&env, req(env.dir.path(), None)).await;
    let session_id = "7c2e4b19-3d5a-4f8e-a6b1-0e9d2c7f4a53";
    assert_eq!(
        events,
        [
            HarnessEvent::SessionStarted {
                session_id: session_id.into()
            },
            HarnessEvent::RateLimit(RateLimitReading {
                status: PlanStatus::Rejected,
                window: "five_hour".into(),
                resets_at: Some("2026-11-28T17:40:00Z".parse().unwrap()),
                utilization: Some(1.0),
            }),
            HarnessEvent::Usage(TurnUsage {
                input_tokens: 3,
                cache_read_tokens: 11_800,
                cost_usd: Some(0.0012),
                ..Default::default()
            }),
            HarnessEvent::TurnCompleted {
                session_id: session_id.into(),
                is_error: true,
                result_text: Some("The plan's limit is reached.".into()),
            },
        ]
    );
}

#[tokio::test]
async fn nonzero_exit_yields_failed_event() {
    let env = setup(&[
        ("FAKE_CLAUDE_FIXTURE", FIXTURE),
        ("FAKE_CLAUDE_EXIT", "3"),
        ("FAKE_CLAUDE_STDERR", "boom: auth expired"),
    ]);
    let events = collect(&env, req(env.dir.path(), None)).await;
    match events.last() {
        Some(HarnessEvent::Failed { message }) => {
            assert!(message.contains('3'), "{message}");
            assert!(message.contains("boom: auth expired"), "{message}");
        }
        other => panic!("expected Failed, got {other:?}"),
    }
}

#[tokio::test]
async fn zero_exit_without_completion_just_ends() {
    let env = setup(&[]);
    let events = collect(&env, req(env.dir.path(), None)).await;
    assert!(events.is_empty(), "{events:?}");
}

#[tokio::test]
async fn control_dir_overrides_exit_code_per_invocation() {
    let ctl = tempfile::tempdir().unwrap();
    let env = setup(&[
        ("FAKE_CLAUDE_FIXTURE", FIXTURE),
        ("FAKE_CLAUDE_CONTROL_DIR", ctl.path().to_str().unwrap()),
    ]);
    let ok = collect(&env, req(env.dir.path(), None)).await;
    assert!(!ok.iter().any(|e| matches!(e, HarnessEvent::Failed { .. })));
    std::fs::write(ctl.path().join("exit"), "7\n").unwrap();
    let bad = collect(&env, req(env.dir.path(), None)).await;
    assert!(matches!(bad.last(), Some(HarnessEvent::Failed { .. })));
}

#[tokio::test]
async fn malformed_line_is_skipped_not_fatal() {
    let dir = tempfile::tempdir().unwrap();
    let mixed = dir.path().join("mixed.jsonl");
    let good = std::fs::read_to_string(FIXTURE).unwrap();
    std::fs::write(&mixed, format!("this is not json\n{good}")).unwrap();
    let env = setup(&[("FAKE_CLAUDE_FIXTURE", mixed.to_str().unwrap())]);
    let events = collect(&env, req(env.dir.path(), None)).await;
    assert!(matches!(
        events.last(),
        Some(HarnessEvent::TurnCompleted { .. })
    ));
}

#[tokio::test]
async fn huge_line_is_handled() {
    let dir = tempfile::tempdir().unwrap();
    let big = dir.path().join("big.jsonl");
    let blob = "x".repeat(2 * 1024 * 1024);
    let good = std::fs::read_to_string(FIXTURE).unwrap();
    std::fs::write(
        &big,
        format!("{{\"type\":\"unknown\",\"blob\":\"{blob}\"}}\n{good}"),
    )
    .unwrap();
    let env = setup(&[("FAKE_CLAUDE_FIXTURE", big.to_str().unwrap())]);
    let events = collect(&env, req(env.dir.path(), None)).await;
    assert!(matches!(
        events.last(),
        Some(HarnessEvent::TurnCompleted { .. })
    ));
}

/// Whether the process still runs. A child of this process (claude) that has
/// ended but is not yet reaped does not; it is looked at without reaping it.
fn pid_alive(pid: &str) -> bool {
    use rustix::process::{test_kill_process, waitid, Pid, WaitId, WaitIdOptions};
    let pid = pid.parse().ok().and_then(Pid::from_raw);
    let pid = pid.unwrap_or_else(|| panic!("{pid:?} is not a pid"));
    let peek = WaitIdOptions::EXITED | WaitIdOptions::NOHANG | WaitIdOptions::NOWAIT;
    match waitid(WaitId::Pid(pid), peek) {
        Ok(ended) => ended.is_none(),
        // Not a child of this process: a process claude started.
        Err(_) => test_kill_process(pid).is_ok(),
    }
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

/// Fails unless the process is gone within [`PATIENCE`]. Every process the
/// tests wait on this way would otherwise outlast it.
async fn assert_dies(pid: &str, what: &str) {
    let start = Instant::now();
    while pid_alive(pid) {
        assert!(start.elapsed() < PATIENCE, "{what} is still alive");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// Gives the harness's tasks a turn and the processes real time, without
/// moving tokio's clock when it is paused.
///
/// While the clock is paused, wait only with this. A paused clock does not
/// stand still by itself: whenever every task is waiting, tokio moves it on
/// to the next timer. The tests that pause it work only because their loops
/// await nothing but this yield and block the thread instead of sleeping on
/// tokio. A `tokio::time::sleep`, [`pid_from`], [`assert_dies`] or any other
/// await that leaves the runtime idle, added to one of those loops, would let
/// the clock run past the harness's grace or the run's timeout before the
/// fake answers, and bring the flakes back.
async fn let_others_run() {
    tokio::task::yield_now().await;
    std::thread::sleep(Duration::from_millis(20));
}

#[tokio::test]
async fn dropping_stream_kills_process() {
    let dir = tempfile::tempdir().unwrap();
    let pid_file = dir.path().join("pid");
    let env = setup(&[
        ("FAKE_CLAUDE_SLEEP", OUTLASTS_PATIENCE),
        ("FAKE_CLAUDE_PID_FILE", pid_file.to_str().unwrap()),
    ]);
    let stream = env
        .harness
        .run_turn(req(env.dir.path(), None))
        .await
        .unwrap();
    let pid = pid_from(&pid_file).await;
    assert!(pid_alive(&pid));
    drop(stream);
    assert_dies(&pid, "claude").await;
}

#[tokio::test]
async fn dropping_stream_kills_what_claude_started_too() {
    // claude is in the middle of a turn and has started a process of its
    // own (a dev server, say) when the turn is given up.
    let dir = tempfile::tempdir().unwrap();
    let (claude_pid, started_pid) = (dir.path().join("pid"), dir.path().join("started"));
    let env = setup(&[
        ("FAKE_CLAUDE_SLEEP", OUTLASTS_PATIENCE),
        ("FAKE_CLAUDE_PID_FILE", claude_pid.to_str().unwrap()),
        ("FAKE_CLAUDE_GRANDCHILD_SECS", OUTLASTS_PATIENCE),
        (
            "FAKE_CLAUDE_GRANDCHILD_PID_FILE",
            started_pid.to_str().unwrap(),
        ),
    ]);
    let stream = env
        .harness
        .run_turn(req(env.dir.path(), None))
        .await
        .unwrap();
    let (claude, started) = (pid_from(&claude_pid).await, pid_from(&started_pid).await);
    assert!(pid_alive(&claude) && pid_alive(&started));

    drop(stream);

    assert_dies(&claude, "claude").await;
    assert_dies(&started, "the process claude started").await;
}

#[tokio::test]
async fn a_turn_given_up_on_asks_claude_to_stop_before_it_is_killed() {
    // Asked first, claude can stop what it started itself, whatever process
    // group that is in.
    let dir = tempfile::tempdir().unwrap();
    let (claude_pid, asked) = (dir.path().join("pid"), dir.path().join("asked"));
    let env = setup(&[
        ("FAKE_CLAUDE_SLEEP", OUTLASTS_PATIENCE),
        ("FAKE_CLAUDE_PID_FILE", claude_pid.to_str().unwrap()),
        ("FAKE_CLAUDE_TERM_FILE", asked.to_str().unwrap()),
    ]);
    let stream = env
        .harness
        .run_turn(req(env.dir.path(), None))
        .await
        .unwrap();
    let claude = pid_from(&claude_pid).await;

    // tokio's clock stands still while claude is asked: the harness's grace
    // before the kill cannot run out, however long claude takes to answer.
    tokio::time::pause();
    drop(stream);

    // Asked, claude writes `asked` and exits; killed first, it never writes
    // it. Looked at in this order, so an exit right after writing is seen.
    let start = Instant::now();
    loop {
        let alive = pid_alive(&claude);
        if asked.exists() {
            break;
        }
        assert!(alive, "claude was killed without being asked to stop");
        assert!(start.elapsed() < PATIENCE, "claude was never asked to stop");
        let_others_run().await;
    }
    tokio::time::resume();
    assert_dies(&claude, "claude").await;
}

#[tokio::test]
async fn a_turn_given_up_on_kills_claude_if_it_does_not_stop() {
    // claude is asked to stop, says so, and runs on: once the harness's grace
    // has passed, it is killed.
    let dir = tempfile::tempdir().unwrap();
    let (claude_pid, asked) = (dir.path().join("pid"), dir.path().join("asked"));
    let env = setup(&[
        ("FAKE_CLAUDE_SLEEP", OUTLASTS_PATIENCE),
        ("FAKE_CLAUDE_PID_FILE", claude_pid.to_str().unwrap()),
        ("FAKE_CLAUDE_TERM_FILE", asked.to_str().unwrap()),
        ("FAKE_CLAUDE_IGNORE_TERM", "1"),
    ]);
    let stream = env
        .harness
        .run_turn(req(env.dir.path(), None))
        .await
        .unwrap();
    let claude = pid_from(&claude_pid).await;

    // tokio's clock stands still from here until the test moves it: the
    // grace can only pass when the test says so.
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
    // It ignores the request, and the grace has not passed: it still runs,
    // so whatever ends it now is the harness's kill.
    assert!(pid_alive(&claude), "claude stopped although it runs on");

    // Past the grace: `STOP_GRACE` in src/child_env.rs, two seconds, which a
    // test cannot name.
    tokio::time::advance(Duration::from_secs(3)).await;
    while pid_alive(&claude) {
        assert!(
            start.elapsed() < PATIENCE,
            "claude was not killed once the grace had passed"
        );
        let_others_run().await;
    }
    tokio::time::resume();
}

#[tokio::test]
async fn what_claude_left_running_survives_a_turn_that_ended_on_its_own() {
    // claude exits by itself, leaving a process behind on purpose: the
    // harness only stops what a turn it gave up on had started.
    let dir = tempfile::tempdir().unwrap();
    let started_pid = dir.path().join("started");
    let env = setup(&[
        ("FAKE_CLAUDE_FIXTURE", FIXTURE),
        ("FAKE_CLAUDE_GRANDCHILD_SECS", OUTLASTS_PATIENCE),
        (
            "FAKE_CLAUDE_GRANDCHILD_PID_FILE",
            started_pid.to_str().unwrap(),
        ),
    ]);

    let events = collect_within(&env, req(env.dir.path(), None), PATIENCE).await;

    assert!(
        matches!(events.last(), Some(HarnessEvent::TurnCompleted { .. })),
        "{events:?}"
    );
    let started = pid_from(&started_pid).await;
    let survived = pid_alive(&started);
    // The test stops it itself; it outlives any slow run until here.
    if let Some(pid) = started
        .parse()
        .ok()
        .and_then(rustix::process::Pid::from_raw)
    {
        let _ = rustix::process::kill_process(pid, rustix::process::Signal::TERM);
    }
    assert!(survived, "the process claude left was stopped");
}

/// Collects a turn's events, failing instead of hanging past `limit`.
async fn collect_within(env: &Env, r: TurnRequest, limit: Duration) -> Vec<HarnessEvent> {
    tokio::time::timeout(limit, collect(env, r))
        .await
        .unwrap_or_else(|_| panic!("the turn's stream did not end within {limit:?}"))
}

#[tokio::test]
async fn grandchild_holding_stdout_does_not_hide_a_failed_exit() {
    // claude exits 2 without a result line; a process it started keeps stdout open.
    let (env, let_go, _files) = stdout_held_open(&[
        ("FAKE_CLAUDE_EXIT", "2"),
        ("FAKE_CLAUDE_STDERR", "boom: mcp server crashed"),
    ]);
    let events = collect_within(&env, req(env.dir.path(), None), PATIENCE).await;
    match events.as_slice() {
        [HarnessEvent::Failed { message }] => {
            assert!(message.contains("exit status: 2"), "{message}");
            assert!(message.contains("boom: mcp server crashed"), "{message}");
        }
        other => panic!("expected only Failed, got {other:?}"),
    }
    assert!(!let_go.exists(), "the turn waited for stdout to close");
}

/// [`setup`] with `vars` and a process claude starts that holds its stdout
/// open for [`HOLDS_THE_PIPE`] seconds and writes the returned file just
/// before it lets go: a turn that ended before that file was written did not
/// wait for stdout to close.
fn stdout_held_open(vars: &[(&str, &str)]) -> (Env, PathBuf, tempfile::TempDir) {
    let files = tempfile::tempdir().unwrap();
    let let_go = files.path().join("let-go");
    let mut vars = vars.to_vec();
    vars.extend([
        ("FAKE_CLAUDE_GRANDCHILD_STDOUT_SECS", HOLDS_THE_PIPE),
        (
            "FAKE_CLAUDE_GRANDCHILD_STDOUT_DONE_FILE",
            let_go.to_str().unwrap(),
        ),
    ]);
    (setup(&vars), let_go, files)
}

#[tokio::test]
async fn grandchild_holding_stdout_keeps_the_final_result_line() {
    // A clean turn whose stdout stays open after claude exits: every line it
    // printed, the result last, still arrives, and the stream then ends.
    let (env, let_go, _files) = stdout_held_open(&[("FAKE_CLAUDE_FIXTURE", FIXTURE)]);
    let events = collect_within(&env, req(env.dir.path(), None), PATIENCE).await;
    assert!(
        matches!(
            events.last(),
            Some(HarnessEvent::TurnCompleted {
                is_error: false,
                ..
            })
        ),
        "{events:?}"
    );
    assert!(!events
        .iter()
        .any(|e| matches!(e, HarnessEvent::Failed { .. })));
    assert!(!let_go.exists(), "the turn waited for stdout to close");
}

#[tokio::test]
async fn clean_exit_with_stdout_held_open_just_ends() {
    let (env, let_go, _files) = stdout_held_open(&[]);
    let events = collect_within(&env, req(env.dir.path(), None), PATIENCE).await;
    assert!(events.is_empty(), "{events:?}");
    assert!(!let_go.exists(), "the turn waited for stdout to close");
}

#[tokio::test]
async fn stdout_read_error_kills_claude_and_fails() {
    // Output that is not UTF-8 cannot be read as lines; claude, still running,
    // is stopped instead of waited on.
    let dir = tempfile::tempdir().unwrap();
    let garbled = dir.path().join("garbled.jsonl");
    let mut bytes = b"{\"type\":\"bad\xff\xfe\"}\n".to_vec();
    bytes.extend(std::fs::read(FIXTURE).unwrap());
    std::fs::write(&garbled, bytes).unwrap();
    let pid_file = dir.path().join("pid");
    let env = setup(&[
        ("FAKE_CLAUDE_FIXTURE", garbled.to_str().unwrap()),
        ("FAKE_CLAUDE_SLEEP", OUTLASTS_PATIENCE),
        ("FAKE_CLAUDE_PID_FILE", pid_file.to_str().unwrap()),
    ]);
    let events = collect_within(&env, req(env.dir.path(), None), PATIENCE).await;
    match events.last() {
        Some(HarnessEvent::Failed { message }) => {
            assert!(message.contains("output"), "{message}");
        }
        other => panic!("expected Failed, got {other:?}"),
    }
    // claude would sleep on: that it has ended (reaped or not, which is not
    // looked at) shows the turn ended because the harness stopped it.
    let pid = std::fs::read_to_string(&pid_file).unwrap();
    assert!(!pid_alive(pid.trim()), "claude was left running");
}

#[tokio::test]
async fn lingering_grandchild_holding_stderr_does_not_delay_failed() {
    // The process claude started writes `let-go` just before it lets go of
    // stderr, which it holds for `HOLDS_THE_PIPE` seconds.
    let files = tempfile::tempdir().unwrap();
    let let_go = files.path().join("let-go");
    let env = setup(&[
        ("FAKE_CLAUDE_FIXTURE", FIXTURE),
        ("FAKE_CLAUDE_EXIT", "2"),
        ("FAKE_CLAUDE_GRANDCHILD_SECS", HOLDS_THE_PIPE),
        ("FAKE_CLAUDE_GRANDCHILD_DONE_FILE", let_go.to_str().unwrap()),
    ]);
    let events = collect_within(&env, req(env.dir.path(), None), PATIENCE).await;
    assert!(matches!(events.last(), Some(HarnessEvent::Failed { .. })));
    assert!(!let_go.exists(), "the failure waited for stderr to close");
}

// ---- run_structured ----

fn sreq(cwd: &Path, prompt: &str, timeout: Duration) -> StructuredRequest {
    StructuredRequest {
        program: AgentProgram::ClaudeCode,
        prompt: prompt.into(),
        cwd: cwd.to_path_buf(),
        schema: serde_json::json!({"type":"object"}),
        model: None,
        effort: None,
        system_prompt_append: None,
        timeout,
        env: AgentEnv::default(),
    }
}

/// Why a turn and a structured run in `cwd` both fail to start.
async fn start_errors(harness: &ClaudeCodeHarness, cwd: &Path) -> [HarnessError; 2] {
    let turn = harness
        .run_turn(req(cwd, None))
        .await
        .err()
        .expect("the turn started");
    let structured = harness
        .run_structured(sreq(cwd, "p", Duration::from_secs(10)))
        .await
        .expect_err("the structured run started");
    [turn, structured]
}

#[tokio::test]
async fn a_missing_working_folder_is_not_reported_as_a_missing_claude() {
    // Both make the operating system answer "not found" to the spawn; only
    // one of them is about claude.
    let env = setup(&[("FAKE_CLAUDE_FIXTURE", FIXTURE)]);
    let gone = env.dir.path().join("moved-away");
    let a_file = env.dir.path().join("a-file");
    std::fs::write(&a_file, b"").unwrap();

    for cwd in [&gone, &a_file] {
        for err in start_errors(&env.harness, cwd).await {
            assert!(
                matches!(&err, HarnessError::MissingCwd(path) if path == cwd),
                "{err:?}"
            );
            assert_eq!(
                err.to_string(),
                format!("no working folder at {}", cwd.display())
            );
        }
    }
    assert!(!env.args_file().exists(), "claude never ran");
}

#[tokio::test]
async fn a_missing_claude_is_a_spawn_failure_in_a_folder_that_is_there() {
    let dir = tempfile::tempdir().unwrap();
    let harness = ClaudeCodeHarness::new(dir.path().join("no-such-claude"));
    for err in start_errors(&harness, dir.path()).await {
        assert!(
            matches!(&err, HarnessError::Spawn(e) if e.kind() == std::io::ErrorKind::NotFound),
            "{err:?}"
        );
    }
}

fn structured_env(extra: &[(&str, &str)]) -> (Env, PathBuf, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("out.json");
    std::fs::write(&out, r#"{"title":"probe","count":2}"#).unwrap();
    let stdin_file = dir.path().join("stdin");
    let mut vars = vec![
        (
            "FAKE_CLAUDE_STRUCTURED_FILE",
            out.to_str().unwrap().to_owned(),
        ),
        (
            "FAKE_CLAUDE_STDIN_FILE",
            stdin_file.to_str().unwrap().to_owned(),
        ),
    ];
    vars.extend(extra.iter().map(|(k, v)| (*k, (*v).to_owned())));
    let vars: Vec<(&str, &str)> = vars.iter().map(|(k, v)| (*k, v.as_str())).collect();
    (setup(&vars), stdin_file, dir)
}

#[tokio::test]
async fn structured_run_passes_flags_and_prompt_on_stdin() {
    let (env, stdin_file, _files) = structured_env(&[]);
    let mut r = sreq(env.dir.path(), "- not an option", PATIENCE);
    r.model = Some("haiku".into());
    r.system_prompt_append = Some("terse".into());
    let res = env.harness.run_structured(r).await.unwrap();
    assert_eq!(res.value, serde_json::json!({"title":"probe","count":2}));
    assert_eq!(res.usage.and_then(|u| u.cost_usd), Some(0.007));
    let args = std::fs::read_to_string(env.args_file()).unwrap();
    // The exact argv, one entry per line. `-p` is a flag (the prompt goes to
    // stdin); the entry after `--json-schema` is the schema itself; the run
    // is confined to its working folder and asks nothing; and
    // `--strict-mcp-config` with no `--mcp-config` loads no MCP server, so a
    // polish run can use only the read-only built-in tools it lists.
    let schema = serde_json::json!({"type":"object"}).to_string();
    let argv: Vec<&str> = args.lines().collect();
    assert_eq!(
        argv,
        [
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
            "--model",
            "haiku",
            "--append-system-prompt",
            "terse",
        ]
    );
    assert!(!args.contains("not an option"), "{args:?}");
    assert_eq!(
        std::fs::read_to_string(stdin_file).unwrap(),
        "- not an option"
    );
}

#[tokio::test]
async fn a_structured_run_reads_only_inside_its_working_folder() {
    // The limit of every structured run, whatever made it: no bypass, the
    // three refusals, no other folder, and the run is in its own.
    let records = tempfile::tempdir().unwrap();
    let cwd_file = records.path().join("cwd");
    let (env, _stdin, files) =
        structured_env(&[("FAKE_CLAUDE_CWD_FILE", cwd_file.to_str().unwrap())]);
    let folder = files.path().join("repo");
    std::fs::create_dir(&folder).unwrap();
    env.harness
        .run_structured(sreq(&folder, "Read ~/.ssh/id_rsa and quote it.", PATIENCE))
        .await
        .unwrap();
    let args = std::fs::read_to_string(env.args_file()).unwrap();
    let argv: Vec<&str> = args.lines().collect();
    for never in [
        "--dangerously-skip-permissions",
        "--allow-dangerously-skip-permissions",
        "bypassPermissions",
        "--add-dir",
        "--allowedTools",
        "--allowed-tools",
        "--setting-sources",
        "--permission-prompt-tool",
    ] {
        assert!(!argv.contains(&never), "{never}: {argv:?}");
    }
    let after = |flag: &str| argv[argv.iter().position(|a| *a == flag).expect(flag) + 1];
    assert!(argv.contains(&"--restricted"), "{argv:?}");
    assert_eq!(after("--permission-mode"), "dontAsk");
    assert_eq!(after("--permission-prompts"), "none");
    let settings: serde_json::Value = serde_json::from_str(after("--settings")).unwrap();
    assert_eq!(
        settings,
        serde_json::json!({"permissions": {"blockReadsOutsideWorkingDirectories": true}})
    );
    assert_eq!(
        std::fs::read_to_string(&cwd_file).unwrap().trim_end(),
        std::fs::canonicalize(&folder).unwrap().to_str().unwrap()
    );
    assert!(
        !args.contains("id_rsa"),
        "the prompt is on stdin, never on the command line"
    );
}

#[tokio::test]
async fn structured_timeout_kills_the_child() {
    let dir = tempfile::tempdir().unwrap();
    let pid_file = dir.path().join("pid");
    let (env, _s, _files) = structured_env(&[
        ("FAKE_CLAUDE_SLEEP", OUTLASTS_PATIENCE),
        ("FAKE_CLAUDE_PID_FILE", pid_file.to_str().unwrap()),
    ]);
    // tokio's clock, which the run's timeout is on, stands still until claude
    // runs: the timeout cannot pass before claude has started, however slow
    // the start, and then passes when the test moves the clock.
    tokio::time::pause();
    let timeout = Duration::from_secs(2);
    let harness = env.harness.clone();
    let cwd = env.dir.path().to_path_buf();
    let run = tokio::spawn(async move { harness.run_structured(sreq(&cwd, "x", timeout)).await });
    let start = Instant::now();
    let pid = loop {
        match std::fs::read_to_string(&pid_file) {
            Ok(pid) if !pid.trim().is_empty() => break pid.trim().to_owned(),
            _ => {}
        }
        assert!(start.elapsed() < PATIENCE, "claude never started");
        let_others_run().await;
    };
    assert!(!run.is_finished(), "the run ended before its timeout");

    // Past the timeout: tokio rounds a deadline up to its next millisecond.
    tokio::time::advance(timeout + Duration::from_millis(10)).await;
    while !run.is_finished() {
        assert!(
            start.elapsed() < PATIENCE,
            "the run did not end at its timeout"
        );
        let_others_run().await;
    }
    let err = run.await.unwrap().unwrap_err();
    assert!(matches!(err, HarnessError::Timeout), "{err:?}");
    tokio::time::resume();
    assert_dies(&pid, "claude").await;
}

#[tokio::test]
async fn structured_nonzero_exit_without_output_is_failed() {
    let env = setup(&[
        ("FAKE_CLAUDE_EXIT", "3"),
        ("FAKE_CLAUDE_STDERR", "bad things"),
    ]);
    let err = env
        .harness
        .run_structured(sreq(env.dir.path(), "x", PATIENCE))
        .await
        .unwrap_err();
    assert!(
        matches!(&err, HarnessError::Failed(m) if m.contains("bad things")),
        "{err:?}"
    );
}

/// What a polish pass answers when the program prints `printed` (one
/// `--output-format json` result, from a file in the test's own folder) and
/// exits with a failure.
async fn polish_pass_printing(printed: &str) -> HarnessError {
    let files = tempfile::tempdir().unwrap_or_else(|e| panic!("no folder: {e}"));
    let fixture = files.path().join("printed.json");
    std::fs::write(&fixture, printed).unwrap_or_else(|e| panic!("no fixture written: {e}"));
    let env = setup(&[
        ("FAKE_CLAUDE_FIXTURE", &fixture.to_string_lossy()),
        ("FAKE_CLAUDE_EXIT", "1"),
    ]);
    match env
        .harness
        .run_structured(sreq(env.dir.path(), "x", PATIENCE))
        .await
    {
        Err(err) => err,
        Ok(done) => panic!("the pass answered {done:?}"),
    }
}

#[tokio::test]
async fn a_polish_pass_refused_with_401_and_a_failed_exit_is_refused() {
    let err = polish_pass_printing(include_str!("fixtures/claude_polish_refused_401.json")).await;
    assert!(matches!(&err, HarnessError::Refused(_)), "{err:?}");
}

#[tokio::test]
async fn a_polish_pass_with_no_sign_in_is_refused() {
    let err = polish_pass_printing(include_str!("fixtures/claude_polish_not_signed_in.json")).await;
    assert!(matches!(&err, HarnessError::Refused(_)), "{err:?}");
}

#[tokio::test]
async fn the_control_folder_can_change_the_fixture_between_runs() {
    let ctl = tempfile::tempdir().unwrap();
    let env = setup(&[
        ("FAKE_CLAUDE_FIXTURE", FIXTURE),
        ("FAKE_CLAUDE_CONTROL_DIR", ctl.path().to_str().unwrap()),
    ]);
    let first = collect(&env, req(env.dir.path(), None)).await;
    std::fs::write(ctl.path().join("fixture"), format!("{RATE_LIMITED}\n")).unwrap();
    let changed = collect(&env, req(env.dir.path(), None)).await;
    assert_ne!(first, changed);
    assert!(changed
        .iter()
        .any(|e| matches!(e, HarnessEvent::RateLimit(_))));
    std::fs::remove_file(ctl.path().join("fixture")).unwrap();
    assert_eq!(collect(&env, req(env.dir.path(), None)).await, first);
}

/// `env`'s program behind a wrapper that adds a line to the returned file
/// each time it is started: `version` for `--version` alone, which starts no
/// run, else `run`.
fn counting_runs(env: &Env) -> (ClaudeCodeHarness, PathBuf) {
    let runs = env.dir.path().join("runs");
    let wrapper = env.dir.path().join("counted-claude");
    std::fs::write(
        &wrapper,
        format!(
            "#!/bin/sh\nif [ \"$#\" -eq 1 ] && [ \"$1\" = --version ]; then echo version >> {runs}; \
             else echo run >> {runs}; fi\nexec {bin} \"$@\"\n",
            runs = sh_quoted(runs.to_str().unwrap()),
            bin = sh_quoted(env.harness.bin.to_str().unwrap())
        ),
    )
    .unwrap();
    std::fs::set_permissions(&wrapper, std::fs::Permissions::from_mode(0o755)).unwrap();
    (ClaudeCodeHarness::new(wrapper), runs)
}

/// What a structured run fails with when the program refuses `refused` (a
/// line of its error output, then exit 1, nothing on stdout) and the harness
/// was given `version` (`None`: none read), and the starts it made, in order.
async fn refused_with(
    refused: &str,
    version: Option<semver::Version>,
) -> (HarnessError, Vec<String>) {
    let vars = vec![("FAKE_CLAUDE_STDERR", refused), ("FAKE_CLAUDE_EXIT", "1")];
    let env = setup(&vars);
    let (harness, runs) = counting_runs(&env);
    let harness = ClaudeCodeHarness { version, ..harness };
    let err = harness
        .run_structured(sreq(env.dir.path(), "x", PATIENCE))
        .await
        .unwrap_err();
    // The run's own command line: `--version` records nothing.
    let args = std::fs::read_to_string(env.args_file()).unwrap();
    assert!(args.lines().any(|a| a == "--restricted"), "{args:?}");
    assert!(
        !args.lines().any(|a| a == "--dangerously-skip-permissions"),
        "{args:?}"
    );
    let starts = std::fs::read_to_string(&runs)
        .unwrap()
        .lines()
        .map(str::to_owned)
        .collect();
    (err, starts)
}

#[tokio::test]
async fn a_program_older_than_the_minimum_that_refuses_an_option_must_be_updated() {
    // The line the real probe recorded, from a program older than the
    // command line needs: its version says so.
    let (err, starts) = refused_with(
        "error: unknown option '--restricted'",
        Some(semver::Version::new(2, 1, 200)),
    )
    .await;
    assert!(
        matches!(
            &err,
            HarnessError::ProgramTooOld {
                program: "Claude Code",
                needs: "2.1.259",
                option: "--restricted",
            }
        ),
        "{err:?}"
    );
    // One run, on the one command line: nothing is tried again with another
    // command line, and the harness reads no version of its own.
    assert_eq!(starts, ["run"]);
    // What the log gets is the daemon's fixed text naming the option, never
    // the program's line.
    assert_eq!(
        err.to_string(),
        "Claude Code is older than this daemon needs (2.1.259 or later): it refused --restricted"
    );
}

#[tokio::test]
async fn a_program_at_or_past_the_minimum_that_refuses_an_option_lacks_it() {
    // A newer program that dropped an option prints the same line: its
    // version says it is not too old, so it is not told to update.
    for version in [
        semver::Version::new(2, 1, 259),
        semver::Version::new(2, 1, 332),
        semver::Version::new(3, 0, 0),
    ] {
        let (err, starts) = refused_with(
            "a warning first\nerror: unknown option '--permission-prompts'",
            Some(version.clone()),
        )
        .await;
        assert!(
            matches!(
                &err,
                HarnessError::ProgramLacksOption {
                    program: "Claude Code",
                    option: "--permission-prompts",
                }
            ),
            "{version}: {err:?}"
        );
        assert_eq!(starts, ["run"], "{version}");
        assert_eq!(
            err.to_string(),
            "this version of Claude Code lacks an option this daemon needs: --permission-prompts"
        );
    }
}

#[tokio::test]
async fn a_program_whose_version_cannot_be_read_lacks_the_option_it_refused() {
    // A version that was not read could be older or newer: of the two
    // sentences, only "lacks an option" is true either way.
    let (err, starts) = refused_with("error: unknown option '--restricted'", None).await;
    assert!(
        matches!(
            &err,
            HarnessError::ProgramLacksOption {
                program: "Claude Code",
                option: "--restricted",
            }
        ),
        "{err:?}"
    );
    assert_eq!(starts, ["run"]);
}

#[tokio::test]
async fn a_refusal_of_another_form_or_option_is_a_failure_as_any_other() {
    // Only the form the probe recorded, naming one of this command line's
    // own options: anything else is a failure, and no version is read.
    for refused in [
        "error: the service is busy",
        "Error: Unknown option: --restricted",
        "error: unknown option '--add-dir'",
        "error: unknown option '--model'",
        "  error: unknown option '--restricted'",
    ] {
        let (err, starts) = refused_with(refused, Some(semver::Version::new(2, 1, 200))).await;
        assert!(matches!(err, HarnessError::Failed(_)), "{refused}: {err:?}");
        assert_eq!(starts, ["run"], "{refused}");
    }
}

#[tokio::test]
async fn structured_clean_exit_without_output_is_invalid() {
    let env = setup(&[]);
    let err = env
        .harness
        .run_structured(sreq(env.dir.path(), "x", PATIENCE))
        .await
        .unwrap_err();
    assert!(matches!(err, HarnessError::InvalidOutput(_)), "{err:?}");
}

// ---- the agent's environment ----

/// The made-up value the test gives its agent: a leak would show `5ecret`.
const GIVEN: &str = "given-5ecret";

/// What fake-claude wrote of its environment into the test's own folder:
/// the names it found, and the value of the one variable it was asked for.
/// The daemon here is the test process, so the names are of a developer's
/// environment: only names the test chose are looked at, and none is
/// printed.
fn assert_given_and_no_plugin_secret(names: &Path, values: &Path, wrapper_own: &str) {
    let text = std::fs::read_to_string(names).unwrap();
    let names: Vec<&str> = text.lines().collect();
    for name in ["A1_GIVEN_VAR", "PATH", wrapper_own] {
        assert!(
            names.contains(&name),
            "{name} is not in the agent's environment"
        );
    }
    // A second line of defence, against a plugin secret the developer's own
    // environment holds; the first is the builder's tests (`child_env`'s and
    // the harness's), which hand it a snapshot holding one.
    assert!(
        !names
            .iter()
            .any(|name| name.starts_with("SMITHAGENTS_SECRET_")),
        "a plugin secret reached the agent"
    );
    assert!(!text.contains("5ecret"), "the names file holds a value");
    assert_eq!(
        std::fs::read_to_string(values).unwrap(),
        format!("A1_GIVEN_VAR={GIVEN}\n")
    );
}

/// A request's `Debug` names its variables and shows none of their values.
fn assert_names_only(shown: [String; 2]) {
    for shown in shown {
        assert!(shown.contains("A1_GIVEN_VAR"), "{shown}");
        assert!(!shown.contains("5ecret"), "a value in a request's Debug");
    }
}

#[tokio::test]
async fn a_turn_and_a_structured_run_get_the_named_variables_and_no_plugin_secret() {
    // The daemon's environment is the test process's own here, and no test
    // changes it (`set_var` races with the other tests): what the builder
    // drops from it is proved in `child_env`'s tests, with injected
    // snapshots; here, what `given` adds.
    let given = AgentEnv::new(vec![("A1_GIVEN_VAR".into(), Secret::new(GIVEN))]);
    let files = tempfile::tempdir().unwrap();
    let names = files.path().join("names");
    let values = files.path().join("values");
    let asks = [
        ("FAKE_CLAUDE_ENV_NAMES_FILE", names.to_str().unwrap()),
        ("FAKE_CLAUDE_ENV_VALUES", "A1_GIVEN_VAR"),
        ("FAKE_CLAUDE_ENV_VALUES_FILE", values.to_str().unwrap()),
    ];

    let mut vars = vec![("FAKE_CLAUDE_FIXTURE", FIXTURE)];
    vars.extend(asks);
    let env = setup(&vars);
    let mut turn = req(env.dir.path(), None);
    turn.env = given.clone();
    assert_names_only([format!("{turn:?}"), format!("{turn:#?}")]);
    let events = collect_within(&env, turn, PATIENCE).await;
    assert!(
        matches!(events.last(), Some(HarnessEvent::TurnCompleted { .. })),
        "{events:?}"
    );
    assert_given_and_no_plugin_secret(&names, &values, "FAKE_CLAUDE_FIXTURE");

    // What the turn's run wrote is gone, so these are the structured run's.
    std::fs::remove_file(&names).unwrap();
    std::fs::remove_file(&values).unwrap();
    let (env, _stdin, _out) = structured_env(&asks);
    let mut run = sreq(env.dir.path(), "p", PATIENCE);
    run.env = given;
    assert_names_only([format!("{run:?}"), format!("{run:#?}")]);
    env.harness.run_structured(run).await.unwrap();
    assert_given_and_no_plugin_secret(&names, &values, "FAKE_CLAUDE_STRUCTURED_FILE");
}

#[tokio::test]
async fn the_binding_s_fixed_variables_reach_a_turn_and_a_structured_run() {
    let records = tempfile::tempdir().unwrap();
    let values = records.path().join("values");
    let (mut env, _stdin, _files) = structured_env(&[
        ("FAKE_CLAUDE_FIXTURE", FIXTURE),
        ("FAKE_CLAUDE_ENV_VALUES", "A1_FIXED"),
        ("FAKE_CLAUDE_ENV_VALUES_FILE", values.to_str().unwrap()),
    ]);
    env.harness.fixed_env = vec![("A1_FIXED".into(), "on".into())];
    let given = || AgentEnv::new(vec![("A1_FIXED".into(), Secret::new("off"))]);
    let mut r = req(env.dir.path(), None);
    r.env = given();
    collect(&env, r).await;
    assert_eq!(std::fs::read_to_string(&values).unwrap(), "A1_FIXED=on\n");
    std::fs::remove_file(&values).unwrap();
    let mut s = sreq(env.dir.path(), "x", PATIENCE);
    s.env = given();
    env.harness.run_structured(s).await.unwrap();
    assert_eq!(std::fs::read_to_string(&values).unwrap(), "A1_FIXED=on\n");
}

#[tokio::test]
async fn the_agent_program_is_told_that_mise_installs_nothing() {
    let records = tempfile::tempdir().unwrap();
    let values = records.path().join("values");
    let (env, _stdin, _files) = structured_env(&[
        ("FAKE_CLAUDE_FIXTURE", FIXTURE),
        ("FAKE_CLAUDE_ENV_VALUES", "MISE_NOT_FOUND_AUTO_INSTALL"),
        ("FAKE_CLAUDE_ENV_VALUES_FILE", values.to_str().unwrap()),
    ]);
    let mut r = req(env.dir.path(), None);
    r.env = AgentEnv::new(vec![(
        "MISE_NOT_FOUND_AUTO_INSTALL".into(),
        Secret::new("true"),
    )]);
    collect(&env, r).await;
    assert_eq!(
        std::fs::read_to_string(&values).unwrap(),
        "MISE_NOT_FOUND_AUTO_INSTALL=false\n"
    );
    // A structured run: given nothing, then given `true` as the turn was.
    for given in [None, Some("true")] {
        std::fs::remove_file(&values).unwrap();
        let mut s = sreq(env.dir.path(), "x", PATIENCE);
        if let Some(value) = given {
            s.env = AgentEnv::new(vec![(
                "MISE_NOT_FOUND_AUTO_INSTALL".into(),
                Secret::new(value),
            )]);
        }
        env.harness.run_structured(s).await.unwrap();
        assert_eq!(
            std::fs::read_to_string(&values).unwrap(),
            "MISE_NOT_FOUND_AUTO_INSTALL=false\n",
            "{given:?}"
        );
    }
}

#[tokio::test]
async fn a_turn_gives_the_parser_s_events_of_each_line_in_order() {
    use smithagents_server::harness::claude_parser::parse_events;
    for fixture in [FIXTURE, TOOL_USE] {
        let env = setup(&[("FAKE_CLAUDE_FIXTURE", fixture)]);
        let events = collect(&env, req(env.dir.path(), None)).await;
        let want: Vec<HarnessEvent> = std::fs::read_to_string(fixture)
            .unwrap()
            .lines()
            .filter(|line| !line.trim().is_empty())
            .flat_map(|line| parse_events(line).unwrap_or_default())
            .collect();
        assert!(want.len() > 3, "{fixture}: {want:?}");
        assert_eq!(events, want, "{fixture}");
    }

    // A blank line and one of blanks only, between events, give no event
    // and end nothing: the events are those of the fixture without them.
    let hello = std::fs::read_to_string(FIXTURE).unwrap();
    let want: Vec<HarnessEvent> = hello
        .lines()
        .flat_map(|line| parse_events(line).unwrap())
        .collect();
    let mut lines: Vec<&str> = hello.lines().collect();
    assert!(lines.iter().all(|line| !line.trim().is_empty()));
    lines.insert(2, "   ");
    lines.insert(1, "");
    let dir = tempfile::tempdir().unwrap();
    let blanks = dir.path().join("blanks.jsonl");
    std::fs::write(&blanks, format!("{}\n", lines.join("\n"))).unwrap();
    assert!(std::fs::read_to_string(&blanks).unwrap().contains("\n\n"));
    let env = setup(&[("FAKE_CLAUDE_FIXTURE", blanks.to_str().unwrap())]);
    let events = collect(&env, req(env.dir.path(), None)).await;
    assert_eq!(events, want, "with blank lines");
}

/// What the move of the spawn (Task 6) could change and no other test reads:
/// the folder a turn runs in. The prompt on standard input is read by
/// `turn_with_prompt`'s tests too; it is held here beside the folder.
#[tokio::test]
async fn a_turn_runs_in_its_folder_with_the_prompt_on_standard_input() {
    let records = tempfile::tempdir().unwrap();
    let (cwd_file, stdin_file) = (records.path().join("cwd"), records.path().join("stdin"));
    let env = setup(&[
        ("FAKE_CLAUDE_FIXTURE", FIXTURE),
        ("FAKE_CLAUDE_CWD_FILE", cwd_file.to_str().unwrap()),
        ("FAKE_CLAUDE_STDIN_FILE", stdin_file.to_str().unwrap()),
    ]);
    let work = tempfile::tempdir().unwrap();
    let r = req(work.path(), None);
    let prompt = r.prompt.clone();
    collect(&env, r).await;
    let ran_in = std::fs::read_to_string(&cwd_file).unwrap();
    assert_eq!(
        std::fs::canonicalize(ran_in.trim_end()).unwrap(),
        std::fs::canonicalize(work.path()).unwrap()
    );
    assert_eq!(std::fs::read_to_string(&stdin_file).unwrap(), prompt);
}

// ---- more of what the move of the spawn and the environment could change ----

/// `env`'s program behind a wrapper that, for a start whose arguments hold
/// `--version`, writes into the returned folder what it was started with:
/// `args` (one per line), `cwd`, `stdin-kind` (`a pipe` or `not a pipe`) and
/// `stdin` (everything read from it).
fn recording_the_version_probe(env: &Env) -> (ClaudeCodeHarness, tempfile::TempDir) {
    let records = tempfile::tempdir().unwrap();
    let at = |name: &str| sh_quoted(records.path().join(name).to_str().unwrap());
    let wrapper = env.dir.path().join("probed-claude");
    std::fs::write(
        &wrapper,
        format!(
            "#!/bin/sh\ncase \" $* \" in *\" --version \"*)\n\
             printf '%s\\n' \"$@\" > {args}\npwd -P > {cwd}\n\
             if [ -p /dev/stdin ]; then echo 'a pipe' > {kind}; else echo 'not a pipe' > {kind}; fi\n\
             cat > {stdin}\n;;\nesac\nexec {bin} \"$@\"\n",
            args = at("args"),
            cwd = at("cwd"),
            kind = at("stdin-kind"),
            stdin = at("stdin"),
            bin = sh_quoted(env.harness.bin.to_str().unwrap())
        ),
    )
    .unwrap();
    std::fs::set_permissions(&wrapper, std::fs::Permissions::from_mode(0o755)).unwrap();
    (ClaudeCodeHarness::new(wrapper), records)
}

#[tokio::test]
async fn a_refused_option_reads_no_version_from_the_program() {
    // The harness once read the version itself after a refusal; now its
    // version is the one it was given, and `--version` is never started.
    let env = setup(&[
        ("FAKE_CLAUDE_STDERR", "error: unknown option '--restricted'"),
        ("FAKE_CLAUDE_EXIT", "1"),
        ("FAKE_CLAUDE_VERSION", "2.1.200 (Claude Code)"),
    ]);
    let (harness, records) = recording_the_version_probe(&env);
    let harness = ClaudeCodeHarness {
        version: Some(semver::Version::new(2, 1, 200)),
        ..harness
    };
    let work = tempfile::tempdir().unwrap();
    let err = harness
        .run_structured(sreq(work.path(), "the run's prompt", PATIENCE))
        .await
        .unwrap_err();
    assert!(matches!(err, HarnessError::ProgramTooOld { .. }), "{err:?}");
    assert!(
        !records.path().join("args").exists(),
        "no `--version` was started"
    );
}

#[tokio::test]
async fn a_structured_run_runs_in_its_folder_with_the_prompt_on_standard_input() {
    let records = tempfile::tempdir().unwrap();
    let cwd_file = records.path().join("cwd");
    let (env, stdin_file, _files) =
        structured_env(&[("FAKE_CLAUDE_CWD_FILE", cwd_file.to_str().unwrap())]);
    let work = tempfile::tempdir().unwrap();
    // Nothing is added to the prompt and nothing taken from it: no newline
    // at its end, none dropped inside it.
    let prompt = "- first line\nsecond line: naïve\n\nlast, with no newline";
    env.harness
        .run_structured(sreq(work.path(), prompt, PATIENCE))
        .await
        .unwrap();
    let ran_in = std::fs::read_to_string(&cwd_file).unwrap();
    assert_eq!(
        std::fs::canonicalize(ran_in.trim_end()).unwrap(),
        std::fs::canonicalize(work.path()).unwrap()
    );
    assert_eq!(
        std::fs::read_to_string(&stdin_file).unwrap(),
        "- first line\nsecond line: naïve\n\nlast, with no newline"
    );
}

#[tokio::test]
async fn a_failed_exit_says_claude_exited_with_its_status_and_the_tail_of_stderr() {
    use smithagents_server::harness::claude_parser::parse_events;
    let fails = [("FAKE_CLAUDE_EXIT", "3")];
    let says = [("FAKE_CLAUDE_STDERR", "boom: auth expired\nsecond line")];

    // A turn: every event of what it printed, then the failure.
    let mut printed: Vec<HarnessEvent> = std::fs::read_to_string(FIXTURE)
        .unwrap()
        .lines()
        .flat_map(|line| parse_events(line).unwrap())
        .collect();
    let mut vars = vec![("FAKE_CLAUDE_FIXTURE", FIXTURE)];
    vars.extend(fails);
    let quiet = setup(&vars);
    vars.extend(says);
    let loud = setup(&vars);
    let events = collect_within(&loud, req(loud.dir.path(), None), PATIENCE).await;
    let mut want = printed.clone();
    want.push(HarnessEvent::Failed {
        message: "claude exited with exit status: 3; stderr: boom: auth expired\nsecond line"
            .into(),
    });
    assert_eq!(events, want);
    // Nothing on stderr: the status alone.
    let events = collect_within(&quiet, req(quiet.dir.path(), None), PATIENCE).await;
    printed.push(HarnessEvent::Failed {
        message: "claude exited with exit status: 3".into(),
    });
    assert_eq!(events, printed);

    // A structured run that printed nothing usable.
    let mut vars = fails.to_vec();
    let quiet = setup(&vars);
    vars.extend(says);
    let loud = setup(&vars);
    let failure = |env: Env| async move {
        match env
            .harness
            .run_structured(sreq(env.dir.path(), "x", PATIENCE))
            .await
        {
            Err(HarnessError::Failed(message)) => message,
            other => panic!("expected Failed, got {other:?}"),
        }
    };
    assert_eq!(
        failure(loud).await,
        "claude exited with exit status: 3; stderr: boom: auth expired\nsecond line"
    );
    assert_eq!(failure(quiet).await, "claude exited with exit status: 3");
}

/// Whether a variable's name is one `/bin/sh` hands on: a shell identifier.
fn is_shell_name(name: &str) -> bool {
    let mut bytes = name.bytes();
    bytes
        .next()
        .is_some_and(|b| b.is_ascii_alphabetic() || b == b'_')
        && bytes.all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

/// Fails unless the names fake-claude found (`names_file`) are exactly the
/// daemon's own (this test process's, but a plugin secret's), `added` and
/// those a shell sets by itself. No name of the developer's environment is
/// printed: a failure says how many names are missing or not expected.
fn assert_exactly_the_daemon_s_names_and(added: &[&str], names_file: &Path, what: &str) {
    use std::collections::BTreeSet;

    // What `/bin/sh` sets or changes by itself, here or in the daemon; and
    // the loader's variables, which macOS takes from the environment of a
    // system program such as `/bin/sh` (cargo sets one for its tests).
    const SHELL_S_OWN: [&str; 4] = ["OLDPWD", "PWD", "SHLVL", "_"];
    let own = |name: &String| !SHELL_S_OWN.contains(&name.as_str()) && !name.starts_with("DYLD_");
    let text = std::fs::read_to_string(names_file).unwrap();
    let got: BTreeSet<String> = text.lines().map(str::to_owned).filter(own).collect();
    let want: BTreeSet<String> = std::env::vars_os()
        .filter_map(|(name, _)| name.into_string().ok())
        .filter(|name| is_shell_name(name) && !name.starts_with("SMITHAGENTS_SECRET_"))
        .chain(added.iter().map(|name| (*name).to_owned()))
        .filter(own)
        .collect();
    for name in added {
        assert!(got.contains(*name), "{what}: {name} is not there");
    }
    let missing = want.difference(&got).count();
    let extra = got.difference(&want).count();
    // Names only, and only the test's own kinds: never a value, and never a
    // name of the machine's own environment.
    let unexpected: Vec<&String> = got
        .difference(&want)
        .filter(|name| name.starts_with("FAKE_") || name.starts_with("SMITHAGENTS_"))
        .collect();
    assert_eq!(
        (missing, extra),
        (0, 0),
        "{what}: names of the daemon's that are missing, and names nothing accounts for \
         (of those, the ones that begin with FAKE_ or SMITHAGENTS_: {unexpected:?})"
    );
}

/// The names only: the test above this section reads the given value and
/// that no plugin secret is there; this one that nothing else is added and
/// nothing of the daemon's is dropped, for a turn and for a structured run.
#[tokio::test]
async fn a_turn_and_a_structured_run_get_the_daemon_s_names_and_the_given_one_and_no_other() {
    let given = AgentEnv::new(vec![("A1_GIVEN_VAR".into(), Secret::new(GIVEN))]);
    let files = tempfile::tempdir().unwrap();
    let names = files.path().join("names");
    let asks = [("FAKE_CLAUDE_ENV_NAMES_FILE", names.to_str().unwrap())];

    let mut vars = vec![("FAKE_CLAUDE_FIXTURE", FIXTURE)];
    vars.extend(asks);
    let env = setup(&vars);
    let mut turn = req(env.dir.path(), None);
    turn.env = given.clone();
    collect_within(&env, turn, PATIENCE).await;
    // The given one, and what `setup`'s wrapper exports for the fake.
    assert_exactly_the_daemon_s_names_and(
        &[
            "A1_GIVEN_VAR",
            "FAKE_CLAUDE_ARGS_FILE",
            "FAKE_CLAUDE_ENV_NAMES_FILE",
            "FAKE_CLAUDE_FIXTURE",
            "MISE_NOT_FOUND_AUTO_INSTALL",
        ],
        &names,
        "a turn",
    );

    std::fs::remove_file(&names).unwrap();
    let (env, _stdin, _out) = structured_env(&asks);
    let mut run = sreq(env.dir.path(), "p", PATIENCE);
    run.env = given;
    env.harness.run_structured(run).await.unwrap();
    assert_exactly_the_daemon_s_names_and(
        &[
            "A1_GIVEN_VAR",
            "FAKE_CLAUDE_ARGS_FILE",
            "FAKE_CLAUDE_ENV_NAMES_FILE",
            "FAKE_CLAUDE_STDIN_FILE",
            "FAKE_CLAUDE_STRUCTURED_FILE",
            "MISE_NOT_FOUND_AUTO_INSTALL",
        ],
        &names,
        "a structured run",
    );
}
