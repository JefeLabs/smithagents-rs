//! The daemon's token and its certificate's fingerprint are in no argument
//! of `ssh` and in no log line through an install with `fake-ssh` and the
//! daemon's bundle on a fake remote: the copy (`Ssh::run_with_input`), the
//! activation and the log (`Ssh::run`). Neither is in what the log answers.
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

use smithagents_client::remote::{Remote, RemoteError, SshRemote};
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

    let token = info.token.expose().to_owned();
    let fingerprint = info.tls.as_ref().unwrap().fingerprint.as_str();
    let digits = fingerprint["sha256:".len()..].to_owned();
    assert!(token.len() >= 32 && digits.len() == 64);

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
    assert!(!logged.contains(&token), "a log line holds the token");
    assert!(
        !logged.contains(&digits),
        "a log line holds the fingerprint"
    );

    // The copy, the activation (and any start asked while it was starting)
    // and the log.
    let calls = fake.ssh().calls();
    assert!(calls.len() >= 3, "{} calls", calls.len());
    for call in &calls {
        for arg in call {
            assert!(!arg.contains(&token), "an argument of ssh holds the token");
            assert!(
                !arg.contains(&digits),
                "an argument of ssh holds the fingerprint"
            );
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
