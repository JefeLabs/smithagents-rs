//! The daemon's token and its certificate's fingerprint are in no argument
//! of `ssh` and in no log line through an install with `fake-ssh` and the
//! daemon's bundle on a fake remote: the copy (`Ssh::run_with_input`), the
//! activation, the log, the check of the machine, a restart run in order
//! (`run_install`), which asks the daemon running there what it is over
//! pinned HTTPS, the same question over a port-forward of its own
//! (`Remote::ask_running`), and the stop (`Ssh::run`). Neither is in what
//! the log answers, nor in the `Debug` of what the check of the machine
//! answers and of each event a run tells, the one it tells of a daemon that
//! did not answer among them.
//!
//! Alone in its test binary on purpose, as `connect_secrets.rs` is: tracing
//! keeps whether a log statement is enabled in one cache for the whole
//! process, so a test that installs its own subscriber while another test of
//! the same process reaches the same statement first can find it switched
//! off, and capture nothing. What is captured is what is logged through
//! `tracing`, at every level, on the test's thread, where its runtime runs
//! every task; the copy's input runs on a thread of its own, which logs
//! nothing. No failure message here prints the log or an argument list:
//! they are what is searched for the secrets.

mod common;

use std::sync::Mutex;

use smithagents_client::remote::{
    run_install, Asked, BundleRoots, InstallEvent, InstallKind, Remote, RemoteError, SshRemote,
    Unanswered,
};
use smithagents_core::daemon::{read_lockfile, DaemonInfo, DaemonVersion};

use common::{https_on, log_capture, FakeRemote};

#[tokio::test]
async fn the_install_puts_no_token_in_an_argument_or_a_log_line() {
    let (_logging, captured) = log_capture();
    let fake = FakeRemote::without_daemon();
    let home = fake.daemon_home();
    let remote = SshRemote::new(fake.config(https_on(0)));
    let bundle = fake.bundle_of_this_daemon();
    remote
        .copy(&bundle, &DaemonVersion::this_build(), &|_| {})
        .await
        .unwrap();
    let info = match remote.activate().await {
        Ok(info) => info,
        // Still starting: the next start finds it, as the link's does.
        Err(RemoteError::DidNotStart { exit: None, .. }) => started(&remote).await,
        Err(e) => panic!("the activation failed: {e}"),
    };
    let log = remote.log().await.unwrap();
    assert_eq!(read_lockfile(&home).unwrap(), Some(info.clone()));
    let check = remote.check_machine(&|| {}).await.unwrap();
    assert_eq!(check.check.running.as_ref(), Some(&info));
    let mut shown = vec![format!("{check:?}"), format!("{check:#?}")];

    // A restart, its steps in order: its events as they are told.
    let told = Mutex::new(Vec::new());
    let bundles = BundleRoots {
        own: None,
        daemons_dir: fake.scratch().join("daemons"),
    };
    let tell = |event: InstallEvent| told.lock().unwrap().push(event);
    let restarted = match run_install(
        &remote,
        InstallKind::Restart,
        &bundles,
        &DaemonVersion::this_build(),
        Asked {
            unanswered: Unanswered::Refuse,
            nothing_runs: false,
        },
        &tell,
    )
    .await
    {
        Ok(info) => info,
        Err((_, RemoteError::DidNotStart { exit: None, .. })) => started(&remote).await,
        Err((step, e)) => panic!("the restart failed at {step:?}: {e}"),
    };
    let events = told.into_inner().unwrap();
    assert!(events.len() >= 6, "{} events", events.len());
    shown.extend(events.iter().map(|event| format!("{event:?}")));
    // The daemon here answers: the event a run tells of one that did not,
    // which holds nothing.
    shown.push(format!("{:?}", InstallEvent::Unanswered));
    // The same question over a port-forward of its own.
    let over_the_forward = SshRemote::new(fake.config(None));
    let asked = over_the_forward.ask_running(&restarted).await;
    assert_eq!(asked, Ok(DaemonVersion::this_build()));
    shown.push(format!("{asked:?}"));
    remote.stop().await.unwrap();
    assert_eq!(read_lockfile(&home).unwrap(), None);

    let mut secrets = Vec::new();
    for info in [&info, &restarted] {
        let token = info.token.expose().to_owned();
        let fingerprint = info.tls.as_ref().unwrap().fingerprint.as_str();
        let digits = fingerprint["sha256:".len()..].to_owned();
        assert!(token.len() >= 32 && digits.len() == 64);
        secrets.push((token, digits));
    }
    let (token, digits) = secrets[0].clone();

    // The capture did capture: the runner's own lines are there, the copy's
    // (which is compressed) among them.
    let logged = captured.text();
    assert!(
        logged.contains("ssh ended"),
        "the runner's lines were not captured"
    );
    assert!(
        logged.contains("Compression=yes"),
        "the copy's line was not captured"
    );
    // The question's, on both its paths.
    for line in [
        "the relay uses HTTPS",
        "the relay uses the SSH port-forward",
    ] {
        assert!(
            logged.contains(line),
            "the question's lines were not captured"
        );
    }
    for (token, digits) in &secrets {
        assert!(!logged.contains(token), "a log line holds the token");
        assert!(!logged.contains(digits), "a log line holds the fingerprint");
        for text in &shown {
            assert!(!text.contains(token), "a Debug text holds the token");
            assert!(!text.contains(digits), "a Debug text holds the fingerprint");
        }
    }

    // The copy, the activation (and any start asked while it was starting),
    // the log, the check of the machine's three calls, the restart's three
    // and more, the question's port-forward, and the stop.
    let calls = fake.ssh().calls();
    assert!(calls.len() >= 13, "{} calls", calls.len());
    assert!(
        calls.iter().any(|call| call.iter().any(|arg| arg == "-N")),
        "the question's port-forward was not recorded"
    );
    for call in &calls {
        for arg in call {
            for (token, digits) in &secrets {
                assert!(!arg.contains(token), "an argument of ssh holds the token");
                assert!(
                    !arg.contains(digits),
                    "an argument of ssh holds the fingerprint"
                );
            }
        }
    }
    assert!(!log.lines.is_empty(), "the daemon wrote nothing to its log");
    for line in &log.lines {
        assert!(!line.contains(&token), "a line of the log holds the token");
        assert!(
            !line.contains(&digits),
            "a line of the log holds the fingerprint"
        );
    }
}

/// The started daemon, asked for by start while it is still starting, for up
/// to a minute.
async fn started(remote: &SshRemote) -> DaemonInfo {
    let deadline = std::time::Instant::now() + common::READY_PATIENCE;
    loop {
        match remote.start().await {
            Ok(info) => return info,
            Err(RemoteError::DidNotStart { exit: None, .. })
                if std::time::Instant::now() < deadline => {}
            Err(e) => panic!("the start failed: {e}"),
        }
    }
}
