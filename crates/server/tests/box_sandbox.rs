//! Strands Box's adapter: its environment, its runner and its check, against
//! the stand-in `fake-box`. No real `box` is ever run.
#![cfg(unix)]

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use smithagents_core::sandbox::SandboxState;
use smithagents_server::sandbox::strands_box::check::check_box;
use smithagents_server::sandbox::strands_box::env::{BoxConfig, BoxEnv};
use smithagents_server::sandbox::strands_box::runner::{
    call_box, BoxCall, BoxCallError, BOX_CALL_FOR,
};
use smithagents_test_support::{FakeBox, FakeBoxCall};

/// How long a test waits for what it is about to happen; reaching it means
/// the thing did not happen.
const PATIENCE: Duration = Duration::from_secs(60);

fn a_dir() -> tempfile::TempDir {
    tempfile::Builder::new()
        .tempdir_in(env!("CARGO_TARGET_TMPDIR"))
        .unwrap_or_else(|e| panic!("no temporary folder: {e}"))
}

fn snapshot(pairs: &[(&str, &str)]) -> Vec<(OsString, OsString)> {
    pairs
        .iter()
        .map(|(name, value)| (OsString::from(name), OsString::from(value)))
        .collect()
}

/// The names a call was given, less what a shell sets itself.
fn names_of(call: &FakeBoxCall) -> Vec<&str> {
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

async fn until_gone(pid: &str) {
    let start = Instant::now();
    while is_running(pid) {
        assert!(start.elapsed() < PATIENCE, "{pid} still runs");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

async fn until_file(path: &Path) {
    let start = Instant::now();
    while !path.exists() {
        assert!(
            start.elapsed() < PATIENCE,
            "{} was never written",
            path.display()
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

fn a_call(dir: &Path, args: &[&str], timeout: Duration) -> BoxCall {
    BoxCall {
        args: args.iter().map(|a| (*a).to_owned()).collect(),
        cwd: dir.to_path_buf(),
        env: snapshot(&[("PATH", "/usr/bin:/bin")]),
        timeout,
        max_out: 4096,
    }
}

#[tokio::test]
async fn every_box_call_carries_box_s_environment_only() {
    let dir = a_dir();
    let fake = FakeBox::new(dir.path());
    let config = BoxConfig {
        home: dir.path().join("home"),
        user_home: Some("/path/to/person".into()),
        env: snapshot(&[
            ("PATH", "/usr/bin:/bin"),
            ("USER", "someone"),
            ("LANG", "C"),
            ("HOME", "/path/to/person"),
            ("SSH_AUTH_SOCK", "/path/to/agent.sock"),
            ("AWS_SECRET_ACCESS_KEY", "aws-5ecret"),
            ("SMITHAGENTS_NO_SANDBOX_LOOKUP", "1"),
            ("DOCKER_HOST", "unix:///path/to/docker.sock"),
            ("RUSTUP_HOME", "/path/to/rustup"),
        ]),
    };
    let env = BoxEnv::new(&config, |_| false);
    let answer = check_box(fake.file(), &env, &config).await;
    assert_eq!(
        (answer.state, answer.version.as_deref()),
        (SandboxState::Ready, Some("0.3.3"))
    );
    let calls = fake.calls();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].args, ["--version"]);
    assert_eq!(
        names_of(&calls[0]),
        [
            "BOX_HOME",
            "BOX_TELEMETRY",
            "DO_NOT_TRACK",
            "HOME",
            "LANG",
            "NO_COLOR",
            "PATH",
            "RUSTUP_HOME",
            "USER"
        ]
    );
    let set = &calls[0].set;
    assert_eq!(
        (set["BOX_TELEMETRY"].as_str(), set["DO_NOT_TRACK"].as_str()),
        ("0", "1")
    );
    assert_eq!(PathBuf::from(&set["HOME"]), config.home.join("box/home"));
    assert_eq!(PathBuf::from(&set["BOX_HOME"]), config.home.join("box"));
    assert_eq!(set["RUSTUP_HOME"], "/path/to/rustup");
}

#[tokio::test]
async fn box_s_own_names_win_over_what_it_is_given() {
    let dir = a_dir();
    let fake = FakeBox::new(dir.path());
    let config = BoxConfig {
        home: dir.path().join("home"),
        user_home: None,
        env: snapshot(&[("PATH", "/usr/bin:/bin")]),
    };
    let env = BoxEnv::new(&config, |_| false);
    // Straight to `with`, never through `route_table`, which would hide the order.
    let given = env.with(snapshot(&[
        ("BOX_TELEMETRY", "1"),
        ("BOX_HOME", "/path/to/elsewhere"),
        ("DO_NOT_TRACK", "0"),
        ("PATH", "/path/to/elsewhere/bin"),
        ("LOG_LEVEL", "debug"),
    ]));
    let call = BoxCall {
        args: vec!["--version".into()],
        cwd: dir.path().to_path_buf(),
        env: given,
        timeout: BOX_CALL_FOR,
        max_out: 4096,
    };
    assert!(call_box(fake.file(), call).await.is_ok());
    let calls = fake.calls();
    let set = &calls[0].set;
    assert_eq!(
        (set["BOX_TELEMETRY"].as_str(), set["DO_NOT_TRACK"].as_str()),
        ("0", "1")
    );
    assert_eq!(PathBuf::from(&set["BOX_HOME"]), config.home.join("box"));
    assert!(
        names_of(&calls[0]).contains(&"LOG_LEVEL"),
        "a name box does not set was dropped"
    );
}

#[tokio::test]
async fn a_version_box_does_not_say_is_unknown() {
    let dir = a_dir();
    let fake = FakeBox::new(dir.path());
    fake.set("version", "strands box, a build of the day");
    let config = BoxConfig {
        home: dir.path().join("home"),
        user_home: None,
        env: snapshot(&[("PATH", "/usr/bin:/bin")]),
    };
    let answer = check_box(fake.file(), &BoxEnv::new(&config, |_| false), &config).await;
    assert_eq!(
        (answer.state, answer.version),
        (SandboxState::Unknown, None)
    );
}

#[tokio::test]
async fn a_call_that_outlasts_its_time_is_cut_and_its_group_ends() {
    let dir = a_dir();
    let fake = FakeBox::new(dir.path());
    fake.set("hang", "--version");
    let call = a_call(dir.path(), &["--version"], Duration::from_secs(2));
    let file = fake.file().to_path_buf();
    let running = tokio::spawn(async move { call_box(&file, call).await });
    // The pids are read once box has written them, however slow its start.
    until_file(&fake.dir().join("hang.pid")).await;
    let (leader, child) = (fake.pid_of("hang.pid"), fake.pid_of("hang.child.pid"));
    let answer = running
        .await
        .unwrap_or_else(|e| panic!("the call's task failed: {e}"));
    assert_eq!(answer.map(|_| ()), Err(BoxCallError::TimedOut));
    until_gone(&leader).await;
    until_gone(&child).await;
}

/// `answer` bounds a check by dropping its future before the call's own time
/// is up: the group has to end with the future, `sleep` and all.
#[tokio::test]
async fn a_dropped_call_ends_box_s_whole_group() {
    let dir = a_dir();
    let fake = FakeBox::new(dir.path());
    fake.set("hang", "--version");
    let call = a_call(dir.path(), &["--version"], Duration::from_secs(60));
    let running = call_box(fake.file(), call);
    let pid_file = fake.dir().join("hang.pid");
    let started = until_file(&pid_file);
    // The future is given up once box has written its pids, not before.
    tokio::select! {
        done = running => panic!("the call ended by itself: {:?}", done.map(|_| ())),
        () = started => {}
    }
    let (leader, child) = (fake.pid_of("hang.pid"), fake.pid_of("hang.child.pid"));
    until_gone(&leader).await;
    until_gone(&child).await;
}
