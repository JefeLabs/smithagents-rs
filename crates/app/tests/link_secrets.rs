//! What the link of a Workspace on another machine logs: never the
//! daemon's token, its certificate's fingerprint or its lockfile's line,
//! through whole connects with `fake-ssh` and the daemon put by hand on a
//! fake remote, over HTTPS and over the port-forward, with commands, a
//! dropped connection and the reconnect after it.
//!
//! A test binary of its own, with one test: the link logs from its own
//! thread, so the capture is the process's global subscriber, and `tracing`
//! keeps, for each log line, one record of whether anyone wants it, shared
//! by every thread. No failure message here prints the log: it is what is
//! searched for the secrets.

mod common;

use std::io;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use common::remote::{https_on, FakeRemote, READY_PATIENCE};
use smithagents_app::link::{DaemonLink, LinkConfig};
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
    let connected = Action::ConnectionChanged(Connection::Connected);
    let link_on = |https| {
        let remote = Arc::new(SshRemote::new(fake.config(https)));
        let mut cfg = LinkConfig::remote(remote, "build box".into(), VERSION.into());
        cfg.backoff_min = Duration::from_millis(50);
        cfg.backoff_max = Duration::from_millis(200);
        cfg
    };
    // Commands, over HTTPS and over the port-forward.
    for (n, https) in [https_on(0), None].into_iter().enumerate() {
        let (link, mut rx) = DaemonLink::start(link_on(https));
        until(&mut rx, "connected", connected.clone()).await;
        let folder = fake.scratch().join(format!("project-{n}"));
        std::fs::create_dir_all(&folder).unwrap();
        let repo = link
            .add_repo(&folder, AddSourceControl::None)
            .await
            .unwrap();
        link.create_agent(repo.id).await.unwrap();
        tokio::task::spawn_blocking(move || drop(link))
            .await
            .unwrap();
    }
    // A dropped connection and the connect after it, on both paths: a quiet
    // daemon's events stream is silent for longer than 300 ms.
    for https in [https_on(0), None] {
        let mut cfg = link_on(https);
        cfg.events_silence = Duration::from_millis(300);
        let (link, mut rx) = DaemonLink::start(cfg);
        until(&mut rx, "connected", connected.clone()).await;
        let reconnecting = Action::ConnectionChanged(Connection::Reconnecting);
        until(&mut rx, "reconnecting", reconnecting).await;
        until(&mut rx, "connected again", connected.clone()).await;
        tokio::task::spawn_blocking(move || drop(link))
            .await
            .unwrap();
    }

    let info = read_lockfile(&fake.daemon_home()).unwrap().unwrap();
    let tls = info.tls.as_ref().expect("the daemon serves HTTPS");
    let fingerprint = &tls.fingerprint.as_str()["sha256:".len()..];
    let lockfile = std::fs::read_to_string(lockfile_path(&fake.daemon_home())).unwrap();
    let log = captured.text();
    // The capture saw the link's own thread, and the connector on it.
    for line in [
        "the relay uses HTTPS",
        "the relay uses the SSH port-forward",
        "the relay carries nothing to the forward until the next connect",
        "event stream ended; reconnecting",
    ] {
        assert!(log.contains(line), "the capture missed {line:?}");
    }
    assert!(
        !log.contains(info.token.expose()),
        "the token is in the log"
    );
    assert!(!log.contains(fingerprint), "the fingerprint is in the log");
    assert!(
        !log.contains(lockfile.trim()),
        "the lockfile's line is in the log"
    );
}
