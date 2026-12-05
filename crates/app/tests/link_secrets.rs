//! What the link to a runtime on another machine logs: never the
//! daemon's token, its certificate's fingerprint or its lockfile's line,
//! through whole connects with `fake-ssh` and the daemon put by hand on a
//! fake remote, over HTTPS and over the port-forward, with commands, a
//! dropped connection and the reconnect after it, a daemon restarted behind
//! the link (a new token, read again over SSH), and a failure that stops the
//! link.
//!
//! A test binary of its own, with one test: the link logs from its own
//! thread, so the capture is the process's global subscriber, and `tracing`
//! keeps, for each log line, one record of whether anyone wants it, shared
//! by every thread. No failure message here prints the log: it is what is
//! searched for the secrets.

mod common;

use std::io;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use common::remote::{https_on, FakeRemote, READY_PATIENCE};
use smithagents_app::link::{DaemonLink, LinkConfig, LinkFailure};
use smithagents_app::model::{Action, Connection};
use smithagents_client::remote::SshRemote;
use smithagents_core::agent::AddSourceControl;
use smithagents_core::daemon::{lockfile_path, read_lockfile};
use smithagents_core::VERSION;
use tokio::sync::mpsc::Receiver;

/// A log writer that keeps everything written to it.
#[derive(Clone, Default)]
struct Captured(Arc<Mutex<Vec<u8>>>);

impl Captured {
    fn text(&self) -> String {
        String::from_utf8_lossy(&self.0.lock().unwrap()).into_owned()
    }
}

impl io::Write for Captured {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Receives until `action`, a minute at most (a daemon still starting is
/// asked again).
async fn until(rx: &mut Receiver<Action>, what: &str, action: Action) {
    tokio::time::timeout(READY_PATIENCE, async {
        while rx.recv().await.expect("link closed") != action {}
    })
    .await
    .unwrap_or_else(|_| panic!("timed out waiting for {what}"));
}

#[tokio::test]
async fn the_link_logs_no_token_no_fingerprint_and_no_lockfile() {
    let captured = Captured::default();
    let writer = captured.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::TRACE)
        .with_writer(move || writer.clone())
        .finish();
    tracing::subscriber::set_global_default(subscriber).unwrap();

    let fake = FakeRemote::new();
    let home = fake.daemon_home();
    let connected = Action::ConnectionChanged(Connection::Connected);
    let reconnecting = Action::ConnectionChanged(Connection::Reconnecting);
    let link_on = |https| {
        let remote = Arc::new(SshRemote::new(fake.config(https)));
        let mut cfg = LinkConfig::remote(remote, "build box".into(), VERSION.into());
        cfg.backoff_min = Duration::from_millis(50);
        cfg.backoff_max = Duration::from_millis(200);
        cfg
    };
    // What each daemon that ran must not show: its token, its fingerprint's
    // digits (when it serves HTTPS) and its lockfile's line.
    let mut secrets = Vec::new();
    // Commands, over HTTPS and over the port-forward.
    for (n, https) in [https_on(0), None].into_iter().enumerate() {
        let (link, mut rx) = DaemonLink::start(link_on(https)).expect("daemon link started");
        until(&mut rx, "connected", connected.clone()).await;
        let folder = fake.scratch().join(format!("project-{n}"));
        std::fs::create_dir_all(&folder).unwrap();
        let repo = link
            .add_repo(&folder, AddSourceControl::None)
            .await
            .unwrap();
        link.create_agent(repo.id).await.unwrap();
        drop_link(link).await;
    }
    secrets.extend(secrets_of(&home));
    // A dropped connection and the connect after it, on both paths: a quiet
    // daemon's events stream is silent for longer than 300 ms.
    for https in [https_on(0), None] {
        let mut cfg = link_on(https);
        cfg.events_silence = Duration::from_millis(300);
        let (link, mut rx) = DaemonLink::start(cfg).expect("daemon link started");
        until(&mut rx, "connected", connected.clone()).await;
        until(&mut rx, "reconnecting", reconnecting.clone()).await;
        until(&mut rx, "connected again", connected.clone()).await;
        drop_link(link).await;
    }
    // The daemon restarts behind the link, on both paths: the link reads its
    // lockfile again over SSH (a new token, and over HTTPS a new
    // fingerprint) and connects to the daemon it starts.
    for https in [https_on(0), None] {
        let (link, mut rx) = DaemonLink::start(link_on(https)).expect("daemon link started");
        until(&mut rx, "connected", connected.clone()).await;
        let (_, before) = link.connection_info().unwrap();
        stop(&home).await;
        until(&mut rx, "reconnecting", reconnecting.clone()).await;
        until(&mut rx, "connected again", connected.clone()).await;
        let (_, after) = link.connection_info().unwrap();
        assert!(after != before, "the same token after a restart");
        secrets.extend(secrets_of(&home));
        drop_link(link).await;
    }
    // A failure the link does not retry: the daemon goes, and its program.
    let (link, mut rx) = DaemonLink::start(link_on(None)).expect("daemon link started");
    until(&mut rx, "connected", connected.clone()).await;
    fake.remove_daemon();
    stop(&home).await;
    tokio::time::timeout(READY_PATIENCE, async {
        while !matches!(link.last_failure(), Some(LinkFailure::Stopped { .. })) {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the link did not stop");
    let failure = format!("{:?}", link.last_failure());
    drop_link(link).await;

    let log = captured.text();
    // The capture saw the link's own thread, and the connector on it.
    for line in [
        "the relay uses HTTPS",
        "the relay uses the SSH port-forward",
        "the relay carries nothing to the forward until the next connect",
        "event stream ended; reconnecting",
        "the daemon did not answer as at the last connect",
        "another daemon runs there now",
        "daemon link stopped",
    ] {
        assert!(log.contains(line), "the capture missed {line:?}");
    }
    assert!(secrets.len() >= 8, "too few secrets were noted");
    for (n, secret) in secrets.iter().enumerate() {
        assert!(!log.contains(secret.as_str()), "secret {n} is in the log");
        assert!(
            !failure.contains(secret.as_str()),
            "secret {n} is in the failure"
        );
    }
}

/// The token, the fingerprint's digits (when there is HTTPS) and the
/// lockfile's line of the daemon running in `home`.
fn secrets_of(home: &Path) -> Vec<String> {
    let info = read_lockfile(home).unwrap().expect("a daemon runs there");
    let mut secrets = vec![
        info.token.expose().to_owned(),
        std::fs::read_to_string(lockfile_path(home))
            .unwrap()
            .trim()
            .to_owned(),
    ];
    if let Some(tls) = &info.tls {
        secrets.push(tls.fingerprint.as_str()["sha256:".len()..].to_owned());
    }
    secrets
}

/// Stops the daemon of `home` (only if it is that home's), off this thread.
async fn stop(home: &Path) {
    let home = home.to_owned();
    tokio::task::spawn_blocking(move || common::stop_daemon(&home))
        .await
        .unwrap();
}

/// Drops the link off this thread: its drop joins the link's thread.
async fn drop_link(link: DaemonLink) {
    tokio::task::spawn_blocking(move || drop(link))
        .await
        .unwrap();
}
