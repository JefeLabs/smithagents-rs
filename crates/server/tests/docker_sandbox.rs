//! Docker Sandboxes' adapter: its environment, its runner and its check,
//! against the stand-in `fake-sbx`. No real `sbx`, `docker` or `box` is ever
//! run.
#![cfg(unix)]

use std::ffi::OsString;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use smithagents_core::sandbox::SandboxState;
use smithagents_server::limits::ScriptedProbe;
use smithagents_server::paths::Paths;
use smithagents_server::sandbox::docker_sandboxes::check::check_sbx;
use smithagents_server::sandbox::docker_sandboxes::env::{SbxConfig, SbxEnv};
use smithagents_server::sandbox::docker_sandboxes::runner::{
    args, call_sbx, SbxCall, SbxCallError, SbxOut, SBX_CALL_FOR,
};
use smithagents_server::sandbox::routes::{SBX_ENV_ALLOWLIST, SBX_LINUX_ENV};
use smithagents_test_support::{FakeSbx, FakeSbxCall};

/// How long a test waits for what it is about to happen; reaching it means
/// the thing did not happen.
const PATIENCE: Duration = Duration::from_secs(60);

/// `diagnose` on a machine whose daemon does not run: the daemon check fails
/// and the two after it are skipped.
const NO_DAEMON: &str = r#"{"version":"v0.55.0","checks":[
  {"id":"daemon","name":"d","status":"fail","message":"not reachable","hint":"","detail":""},
  {"id":"authentication","name":"a","status":"skip","message":"","hint":"","detail":""},
  {"id":"global-network-policy","name":"g","status":"skip","message":"","hint":"","detail":""}],
  "summary":{"pass":0,"warn":0,"fail":1,"skip":2}}"#;

/// A test's world: the stand-in `sbx` and the adapter's configuration, all
/// under the target folder.
struct T {
    _dir: tempfile::TempDir,
    sbx: FakeSbx,
    config: SbxConfig,
}

impl T {
    fn new() -> T {
        let dir = tempfile::Builder::new()
            .tempdir_in(env!("CARGO_TARGET_TMPDIR"))
            .unwrap_or_else(|e| panic!("no temporary folder: {e}"));
        let sbx = FakeSbx::new(dir.path());
        let home = dir.path().join("home");
        std::fs::create_dir_all(&home)
            .unwrap_or_else(|e| panic!("could not make {}: {e}", home.display()));
        // What a person's daemon would hold, secrets and a socket among it.
        let snapshot = [
            ("PATH", "/usr/bin:/bin"),
            ("HOME", "/path/to/home"),
            ("USER", "someone"),
            ("SSH_AUTH_SOCK", "/path/to/agent.sock"),
            ("DOCKER_PASSWORD", "5ecret-d0cker"),
            ("AWS_SECRET_ACCESS_KEY", "5ecret-aws"),
        ]
        .map(|(n, v)| (OsString::from(n), OsString::from(v)));
        let config = SbxConfig {
            paths: Paths { home },
            env: SbxEnv::from_snapshot(snapshot, false),
            probe: Arc::new(ScriptedProbe::plenty()),
            cpus: Some(8),
            repo_wait: Duration::from_millis(300),
        };
        T {
            _dir: dir,
            sbx,
            config,
        }
    }

    /// The daemon's home folder, where a call runs.
    fn home(&self) -> PathBuf {
        self.config.paths.home.clone()
    }

    /// Waits until the process `pid` is gone; one still running is a
    /// failure.
    fn wait_until_gone(&self, pid: &str) {
        let start = Instant::now();
        while is_running(pid) {
            assert!(start.elapsed() < PATIENCE, "{pid} still runs");
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

/// The names a call was given, less what a shell sets itself.
fn names_of(call: &FakeSbxCall) -> Vec<&str> {
    call.env
        .iter()
        .map(String::as_str)
        .filter(|name| !matches!(*name, "PWD" | "OLDPWD" | "SHLVL" | "_"))
        .collect()
}

/// Whether `pid` still runs: a process that ended and is not yet reaped does
/// not count.
fn is_running(pid: &str) -> bool {
    use rustix::process::{test_kill_process, waitid, Pid, WaitId, WaitIdOptions};
    let parsed = pid.parse().ok().and_then(Pid::from_raw);
    let Some(parsed) = parsed else {
        panic!("{pid:?} is not a pid");
    };
    let peek = WaitIdOptions::EXITED | WaitIdOptions::NOHANG | WaitIdOptions::NOWAIT;
    match waitid(WaitId::Pid(parsed), peek) {
        Ok(ended) => ended.is_none(),
        // Not a child of this process.
        Err(_) => test_kill_process(parsed).is_ok(),
    }
}

#[tokio::test]
async fn every_sbx_call_carries_only_sbx_s_environment() {
    let t = T::new();
    assert_eq!(
        check_sbx(t.sbx.file(), &t.config).await.state,
        SandboxState::Ready
    );
    t.sbx.set("diagnose", NO_DAEMON);
    t.sbx.set(
        "policy-ls-err",
        "error: not signed in to Docker\n  try: sbx login\n",
    );
    assert_eq!(
        check_sbx(t.sbx.file(), &t.config).await.state,
        SandboxState::NotSignedIn
    );
    let calls = t.sbx.calls();
    assert!(!calls.is_empty(), "the stand-in was never called");
    for call in calls {
        assert_eq!(
            call.args.first().map(String::as_str),
            Some("--no-input"),
            "{:?}",
            call.args
        );
        for name in names_of(&call) {
            assert!(
                SBX_ENV_ALLOWLIST.contains(&name)
                    || SBX_LINUX_ENV.contains(&name)
                    || name == "SBX_NO_TELEMETRY",
                "{name}"
            );
        }
        assert_eq!(
            call.set.get("SBX_NO_TELEMETRY").map(String::as_str),
            Some("1")
        );
    }
    assert!(!t.sbx.forbidden_ran());
}

#[tokio::test]
async fn a_value_goes_on_stdin_and_a_dropped_stdout_is_never_read() {
    let t = T::new();
    let out = call_sbx(
        t.sbx.file(),
        SbxCall {
            args: args(&[
                "secret",
                "set",
                "anthropic",
                "--sandbox",
                "sa-000000-000000000000",
            ]),
            cwd: t.home(),
            env: t.config.env.call_env(&[]),
            stdin: Some(b"5ecret-key-0042\n".to_vec()),
            stdout: SbxOut::Drop,
            timeout: SBX_CALL_FOR,
        },
    )
    .await
    .unwrap_or_else(|e| panic!("the call failed: {e:?}"));
    assert_eq!(out.code, Some(0));
    assert!(out.stdout.is_empty());
    let calls = t.sbx.calls();
    assert!(calls.last().unwrap().stdin);
    // The fake did answer on its stdout: it was not read.
    assert!(
        !calls
            .iter()
            .flat_map(|call| call.args.iter())
            .any(|arg| arg.contains("5ecret-key-0042")),
        "the value is on a command line"
    );
}

#[tokio::test]
async fn a_kept_stdout_is_read_up_to_its_limit_and_a_file_that_is_not_there_is_a_spawn_error() {
    let t = T::new();
    let version = |max| SbxCall {
        args: args(&["--version"]),
        cwd: t.home(),
        env: t.config.env.call_env(&[]),
        stdin: None,
        stdout: SbxOut::Keep { max },
        timeout: SBX_CALL_FOR,
    };
    let out = call_sbx(t.sbx.file(), version(1024))
        .await
        .unwrap_or_else(|e| panic!("the call failed: {e:?}"));
    assert_eq!(out.code, Some(0));
    assert_eq!(
        String::from_utf8_lossy(&out.stdout).trim(),
        "sbx version v0.55.0"
    );
    // One byte more than the call keeps is too much, not a cut answer.
    let line = "sbx version v0.55.0\n".len();
    let said_too_much = call_sbx(t.sbx.file(), version(line - 1)).await;
    assert_eq!(said_too_much.err(), Some(SbxCallError::TooLarge));
    let kept_whole = call_sbx(t.sbx.file(), version(line)).await;
    assert!(kept_whole.is_ok(), "a stdout of exactly its limit is kept");
    let missing = call_sbx(&t.home().join("no-such-sbx"), version(1024)).await;
    assert_eq!(
        missing.err(),
        Some(SbxCallError::Spawn(std::io::ErrorKind::NotFound))
    );
}

#[tokio::test]
async fn a_check_that_cannot_tell_says_unknown_and_never_a_guess() {
    // No version in the answer: nothing more is asked.
    let t = T::new();
    t.sbx.set("version", "no version here\n");
    let answer = check_sbx(t.sbx.file(), &t.config).await;
    assert_eq!(
        (answer.state, answer.version),
        (SandboxState::Unknown, None)
    );
    assert_eq!(t.sbx.calls().len(), 1, "a check without a version went on");
    // A daemon that does not run and a refusal that is not the sign-in's.
    let t = T::new();
    t.sbx.set("diagnose", NO_DAEMON);
    t.sbx
        .set("policy-ls-err", "error: something else\n  try: sbx login\n");
    let answer = check_sbx(t.sbx.file(), &t.config).await;
    assert_eq!(
        (answer.state, answer.version.as_deref()),
        (SandboxState::Unknown, Some("0.55.0"))
    );
    assert!(answer.warnings.is_empty());
    // A document that cannot be read, from a call that exits 1.
    let t = T::new();
    t.sbx.set("diagnose", "not json");
    t.sbx.set("diagnose-exit", "1");
    let answer = check_sbx(t.sbx.file(), &t.config).await;
    assert_eq!(answer.state, SandboxState::Unknown);
    // A ready machine is never asked about its policy.
    let t = T::new();
    assert_eq!(
        check_sbx(t.sbx.file(), &t.config).await.state,
        SandboxState::Ready
    );
    let asked: Vec<Vec<String>> = t.sbx.calls().into_iter().map(|call| call.args).collect();
    assert_eq!(
        asked,
        [
            args(&["--version"]),
            args(&["diagnose", "--format", "json"])
        ]
    );
    assert!(!t.sbx.forbidden_ran());
}

#[tokio::test]
async fn a_call_past_its_time_is_killed_with_its_group() {
    let t = T::new();
    t.sbx.set("hang", "--version");
    let started = Instant::now();
    let out = call_sbx(
        t.sbx.file(),
        SbxCall {
            args: args(&["--version"]),
            cwd: t.home(),
            env: t.config.env.call_env(&[]),
            stdin: None,
            stdout: SbxOut::Keep { max: 1024 },
            timeout: Duration::from_millis(500),
        },
    )
    .await;
    assert_eq!(out.err(), Some(SbxCallError::TimedOut));
    assert!(
        started.elapsed() < Duration::from_secs(10),
        "a time-out of 500 ms took longer than 10 s"
    );
    t.wait_until_gone(&t.sbx.pid_of("hang.child.pid"));
}
