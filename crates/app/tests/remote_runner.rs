//! The runner of the page's operations over SSH, and the seams the page is
//! built from: how a failure on the way to another machine is logged, and
//! where the daemon's bundles are found. Plain tests: no window, no `ssh`,
//! nothing reaches another machine.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::SeqCst};
use std::sync::Arc;

use futures::channel::oneshot;
use futures::executor::block_on;
use smithagents_app::link::logged_remote_error;
use smithagents_app::remote_runner::{CancelCopy, RemoteRunner};
use smithagents_app::{remote_options, AppConfig};
use smithagents_client::remote::{tar_len, Bundle, Remote, RemoteError};
use smithagents_core::daemon::{DaemonInfo, DaemonToken, DaemonVersion};
use smithagents_test_support::{scripted_config, Asked, Forwards, ScriptedRemote};

#[test]
fn a_works_answer_comes_back() {
    let runner = RemoteRunner::start().expect("remote runner started");
    assert_eq!(block_on(runner.run(Box::pin(async { 7 }))), Some(7));
}

#[test]
fn a_work_that_panics_answers_none() {
    let runner = RemoteRunner::start().expect("remote runner started");
    assert_eq!(
        block_on(runner.run(Box::pin(async { panic!("boom") }))),
        None::<u8>
    );
    assert_eq!(
        block_on(runner.run(Box::pin(async { 7 }))),
        Some(7),
        "it runs on"
    );
}

/// Sets its flag when it is dropped.
struct Guard(Arc<AtomicBool>);

impl Drop for Guard {
    fn drop(&mut self) {
        self.0.store(true, SeqCst);
    }
}

#[test]
fn dropping_the_runner_ends_what_runs() {
    let dropped = Arc::new(AtomicBool::new(false));
    let guard = Guard(dropped.clone());
    let (started, under_way) = oneshot::channel();
    let runner = RemoteRunner::start().expect("remote runner started");
    let answer = runner.run(Box::pin(async move {
        let _guard = guard;
        let _ = started.send(());
        std::future::pending::<u8>().await
    }));
    // The work is under way before the runner goes: what is cancelled is a
    // work that runs, not one never polled.
    block_on(under_way).expect("the work started");
    assert!(!dropped.load(SeqCst));
    drop(runner);
    assert!(
        dropped.load(SeqCst),
        "its thread was joined: the guard went before drop returned"
    );
    assert_eq!(block_on(answer), None);
}

/// A bundle in `scratch`: a stand-in `smithagentsd` and an empty `plugins/`.
fn bundle_in(scratch: &Path) -> Bundle {
    let folder = scratch.join("linux-x86_64");
    fs::create_dir_all(folder.join("plugins")).unwrap();
    fs::write(folder.join("smithagentsd"), b"stub").unwrap();
    Bundle::read(&folder).unwrap()
}

#[test]
fn a_cancel_after_the_copy_ended_changes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let bundle = bundle_in(dir.path());
    let expected = DaemonVersion::this_build();
    let tokio_runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let scripted_ok = || {
        let scripted = ScriptedRemote::new(scripted_config(None, None));
        scripted.answer_copies(vec![Ok(())]);
        scripted
    };

    // A copy that answers by itself: a cancel after it changes nothing and
    // is not said, however often it is called.
    let scripted = scripted_ok();
    let (remote, canceller) = CancelCopy::new(scripted.clone());
    let answer = tokio_runtime.block_on(remote.copy(&bundle, &expected, &|_| {}));
    assert_eq!(answer, Ok(()));
    canceller.cancel();
    canceller.cancel();
    assert!(!canceller.cancelled());
    assert_eq!(scripted.asked(), [Asked::Copy]);

    // A copy that runs: a cancel ends it at once, as a failed copy, while
    // the inner remote's copy is still held, and is said.
    let scripted = scripted_ok();
    let release = scripted.hold(Asked::Copy);
    let (remote, canceller) = CancelCopy::new(scripted.clone());
    let told = AtomicU64::new(0);
    let progress = |done: u64| told.store(done, SeqCst);
    let answer = tokio_runtime.block_on(async {
        let mut copy = remote.copy(&bundle, &expected, &progress);
        assert!(
            futures::poll!(&mut copy).is_pending(),
            "the copy is under way, and held"
        );
        assert!(!canceller.cancelled());
        canceller.cancel();
        assert!(canceller.cancelled());
        // A second cancel is nothing more.
        canceller.cancel();
        copy.await
    });
    assert!(
        matches!(answer, Err(RemoteError::CopyFailed { .. })),
        "{answer:?}"
    );
    assert!(canceller.cancelled());
    assert_eq!(
        told.load(SeqCst),
        tar_len(&bundle) / 2,
        "the inner copy was dropped where it stood: its second half was never told"
    );
    assert_eq!(scripted.asked(), [Asked::Copy]);
    release();

    // A cancel before the copy began changes nothing and is not said: the
    // copy then runs as queued.
    let scripted = scripted_ok();
    let (remote, canceller) = CancelCopy::new(scripted.clone());
    canceller.cancel();
    assert!(!canceller.cancelled());
    let answer = tokio_runtime.block_on(remote.copy(&bundle, &expected, &|_| {}));
    assert_eq!(answer, Ok(()));
    assert!(!canceller.cancelled());
    assert_eq!(scripted.asked(), [Asked::Copy]);

    // A copy dropped while it ran (the runner went): a cancel after that
    // ends nothing, and is not said.
    let scripted = scripted_ok();
    let release = scripted.hold(Asked::Copy);
    let (remote, canceller) = CancelCopy::new(scripted.clone());
    tokio_runtime.block_on(async {
        let mut copy = remote.copy(&bundle, &expected, &|_| {});
        assert!(futures::poll!(&mut copy).is_pending());
    });
    canceller.cancel();
    assert!(!canceller.cancelled());
    release();
}

#[test]
fn every_call_but_the_copy_is_the_inner_remotes() {
    let scripted = ScriptedRemote::new(scripted_config(None, None));
    let stopped: Result<(), RemoteError> = Err(RemoteError::DidNotStop);
    scripted.answer_stops(vec![stopped.clone()]);
    scripted.answer_checks(vec![Err(RemoteError::SshTimedOut)]);
    scripted.answer_starts(vec![Err(RemoteError::NotInstalled)]);
    scripted.answer_activates(vec![Err(RemoteError::Unusable)]);
    scripted.answer_machine_checks(vec![Err(RemoteError::NoCheck)]);
    let (remote, canceller) = CancelCopy::new(scripted.clone());
    // A cancel changes none of them.
    canceller.cancel();
    assert_eq!(remote.config(), scripted.config());
    assert_eq!(block_on(remote.stop()), stopped);
    assert_eq!(
        block_on(remote.check()).unwrap_err(),
        RemoteError::SshTimedOut
    );
    assert_eq!(
        block_on(remote.start()).unwrap_err(),
        RemoteError::NotInstalled
    );
    assert_eq!(
        block_on(remote.activate()).unwrap_err(),
        RemoteError::Unusable
    );
    assert_eq!(
        block_on(remote.check_machine(&|| {})).unwrap_err(),
        RemoteError::NoCheck
    );
    // And the four the run itself does not make through the wrapper's own
    // code: the route, a forward, the log and the question to a daemon
    // that runs.
    scripted.answer_routes(vec![Err(RemoteError::NoCheck)]);
    scripted.forward_as(Forwards::Fails(RemoteError::DidNotStop));
    scripted.answer_logs(vec![Err(RemoteError::NotInstalled)]);
    scripted.answer_running(vec![Err(RemoteError::DidNotAnswer)]);
    assert!(matches!(
        block_on(remote.route()),
        Err(RemoteError::NoCheck)
    ));
    assert!(matches!(
        block_on(remote.forward(7000)),
        Err(RemoteError::DidNotStop)
    ));
    assert!(matches!(
        block_on(remote.log()),
        Err(RemoteError::NotInstalled)
    ));
    let running = DaemonInfo {
        pid: 4242,
        port: 7000,
        token: DaemonToken::new("a-token"),
        version: "0.2.0".to_owned(),
        tls: None,
    };
    assert_eq!(
        block_on(remote.ask_running(&running)).unwrap_err(),
        RemoteError::DidNotAnswer
    );
    assert_eq!(
        scripted.asked(),
        [
            Asked::Stop,
            Asked::Check,
            Asked::Start,
            Asked::Activate,
            Asked::CheckMachine,
            Asked::Route,
            Asked::Forward(7000),
            Asked::Log,
            Asked::AskRunning
        ]
    );
    assert!(!canceller.cancelled());
}

/// A line `ssh` prints, which names a user and a host.
const SSH_LINE: &str = "dev@logged-host.example: Permission denied (publickey).";

fn version() -> DaemonVersion {
    DaemonVersion {
        version: "9.9.9-logged-version".into(),
        protocol: 99,
        schema_hash: None,
    }
}

/// Every variant of `RemoteError`, each field holding "logged-" or a number.
fn every_variant() -> Vec<RemoteError> {
    vec![
        RemoteError::SshMissing,
        RemoteError::SshFailed {
            last_line: SSH_LINE.into(),
        },
        RemoteError::SshTimedOut,
        RemoteError::NoCheck,
        RemoteError::NotInstalled,
        RemoteError::Unusable,
        RemoteError::Older {
            running: version(),
            needed: version(),
        },
        RemoteError::Newer {
            running: version(),
            needed: version(),
        },
        RemoteError::DidNotStart {
            exit: Some(1),
            log: vec![SSH_LINE.into()],
        },
        RemoteError::PortInUse { port: 7443 },
        RemoteError::NotAnswering { in_a_row: 3 },
        RemoteError::ForwardFailed {
            last_line: SSH_LINE.into(),
        },
        RemoteError::BadAnswer(format!("logged-answer: {SSH_LINE}")),
        RemoteError::CopyFailed {
            last_line: "mkdir: /path/to/logged-folder: Permission denied".into(),
        },
        RemoteError::WrongBundle {
            folder: "/path/to/logged-folder/linux-x86_64".into(),
            got: Some("logged-version".into()),
            needed: version(),
        },
        RemoteError::DidNotStop,
        RemoteError::NoTar,
        RemoteError::NoBundle {
            os: "logged-os".into(),
            arch: "logged-arch".into(),
            folder: Some("/path/to/logged-folder/daemons".into()),
        },
        RemoteError::BadBundle {
            path: "/path/to/logged-folder/linux-x86_64".into(),
            reason: "plugins/logged-entry: is a link or a special file".into(),
        },
        RemoteError::NotWritable,
        RemoteError::NoRoom {
            free: 120_000_000,
            needed: 148_000_000,
        },
        RemoteError::ForeignBin,
        RemoteError::StrayInBin {
            names: vec!["logged-entry".into(), ".logged-entry-2".into()],
            count: 7,
        },
        RemoteError::CannotTellMounts,
        RemoteError::RunsWithoutProgram,
        RemoteError::DidNotAnswer,
        RemoteError::NoLocalRelay,
        RemoteError::RunsThere,
        RemoteError::OperationInProgress,
    ]
}

/// How many variants `RemoteError` has: the last arm of `kind` plus one, so
/// whoever adds an arm sees this.
const VARIANTS: usize = 29;

/// The variant's place in the enum: a match with no catch-all, so that a
/// variant added later does not compile here until it is built above.
fn kind(error: &RemoteError) -> usize {
    match error {
        RemoteError::SshMissing => 0,
        RemoteError::SshFailed { .. } => 1,
        RemoteError::SshTimedOut => 2,
        RemoteError::NoCheck => 3,
        RemoteError::NotInstalled => 4,
        RemoteError::Unusable => 5,
        RemoteError::Older { .. } => 6,
        RemoteError::Newer { .. } => 7,
        RemoteError::DidNotStart { .. } => 8,
        RemoteError::PortInUse { .. } => 9,
        RemoteError::NotAnswering { .. } => 10,
        RemoteError::ForwardFailed { .. } => 11,
        RemoteError::BadAnswer(_) => 12,
        RemoteError::CopyFailed { .. } => 13,
        RemoteError::WrongBundle { .. } => 14,
        RemoteError::DidNotStop => 15,
        RemoteError::NoTar => 16,
        RemoteError::NoBundle { .. } => 17,
        RemoteError::BadBundle { .. } => 18,
        RemoteError::NotWritable => 19,
        RemoteError::NoRoom { .. } => 20,
        RemoteError::ForeignBin => 21,
        RemoteError::StrayInBin { .. } => 22,
        RemoteError::CannotTellMounts => 23,
        RemoteError::RunsWithoutProgram => 24,
        RemoteError::DidNotAnswer => 25,
        RemoteError::NoLocalRelay => 26,
        RemoteError::RunsThere => 27,
        RemoteError::OperationInProgress => 28,
    }
}

#[test]
fn a_remote_error_is_logged_by_its_kind_alone() {
    let errors = every_variant();
    let kinds: BTreeSet<usize> = errors.iter().map(kind).collect();
    assert_eq!(kinds, (0..VARIANTS).collect(), "every variant, once");
    assert_eq!(errors.len(), VARIANTS);
    for error in &errors {
        let logged = logged_remote_error(error);
        assert!(!logged.contains("logged-"), "{logged}");
        assert!(!logged.contains("7443"), "{logged}");
        assert!(!logged.is_empty());
        // Where its `Display` names no field (every field above holds
        // "logged-" or a number), the line is that `Display`.
        let display = error.to_string();
        if !display.contains("logged-") && !display.contains(|c: char| c.is_ascii_digit()) {
            assert_eq!(logged, display);
        }
    }
    assert!(logged_remote_error(&RemoteError::Unusable).contains("cannot be used"));
    assert!(
        logged_remote_error(&RemoteError::NotAnswering { in_a_row: 3 }).contains("not answering")
    );
}

/// An app whose home is `<scratch>/home` and whose daemon is `daemon_bin`.
fn app_with_daemon_bin(scratch: &Path, daemon_bin: PathBuf) -> AppConfig {
    AppConfig {
        app_home: scratch.join("home"),
        daemon_bin,
        version: "0.0.0".into(),
        ssh_program: scratch.join("no-ssh"),
    }
}

#[test]
fn the_bundles_name_the_folder_the_daemon_is_in() {
    let dir = tempfile::tempdir().unwrap();
    let scratch = dir.path();
    fs::create_dir_all(scratch.join("real")).unwrap();
    fs::write(scratch.join("real/smithagentsd"), b"stub").unwrap();
    fs::create_dir_all(scratch.join("bin")).unwrap();
    std::os::unix::fs::symlink(
        scratch.join("real/smithagentsd"),
        scratch.join("bin/smithagentsd"),
    )
    .unwrap();

    let app = app_with_daemon_bin(scratch, scratch.join("bin/smithagentsd"));
    let options = remote_options(&app, None);
    assert_eq!(
        options.bundles.own.unwrap().folder,
        scratch.join("real").canonicalize().unwrap()
    );
    assert_eq!(options.bundles.daemons_dir, app.app_home.join("daemons"));
    assert_eq!(
        remote_options(&app, Some("/path/to/daemons".into()))
            .bundles
            .daemons_dir,
        PathBuf::from("/path/to/daemons")
    );

    // A daemon that is not there: its folder as given.
    let missing = app_with_daemon_bin(scratch, scratch.join("missing/smithagentsd"));
    assert_eq!(
        remote_options(&missing, None).bundles.own.unwrap().folder,
        scratch.join("missing")
    );
}
