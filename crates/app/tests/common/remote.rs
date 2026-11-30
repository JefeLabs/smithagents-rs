//! Helpers for the link of a Workspace on another machine: `fake-ssh` with a
//! fake remote machine in a scratch folder and the daemon put there by hand
//! ([`FakeRemote`]), a scripted `Remote` whose answers a test queues
//! ([`ScriptedRemote`]), a daemon the test starts on this computer for a
//! scripted remote to name ([`local_daemon`]), all of them
//! `smithagents_test_support`'s, re-exported here, and a stand-in for
//! whatever answers the remote's port ([`Switch`]). As in the client's
//! tests: the real `ssh` is never run, and nothing reads this machine's SSH
//! configuration, keys or agent.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::watch;

// Each test binary uses some of these.
#[allow(unused_imports)]
pub use smithagents_test_support::{
    check_report, claude_fixture, fake_ssh_bin, https_on, local_daemon, not_running, pid_alive,
    running, scripted_config, shell_script, Asked, FakeRemote, FakeSsh, Forwards, ScriptedRemote,
    READY_PATIENCE,
};

/// What a [`Switch`] does with a connection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    Carry,
    /// Carry, but end an events socket once its upgrade is through.
    EndEvents,
    CloseNew,
    TakenOver,
}

/// Which carried connections are to end now.
#[derive(Debug, Clone, Copy, Default)]
struct Ends {
    all: bool,
    all_but_events: bool,
}

/// How a request for the events socket begins.
const EVENTS_REQUEST: &[u8] = b"GET /v1/events";

/// A stand-in on 127.0.0.1 for what answers the remote's loopback port,
/// between a scripted forward and a daemon this test started: it carries
/// each connection to the daemon's port until told otherwise.
///
/// - [`Switch::take_over`]: the daemon is gone and another process took its
///   port. The connections carried end (the events socket's with them), and
///   each new one is held, read and answered nothing.
/// - [`Switch::close_new`]: each new connection is closed as soon as it is
///   accepted, and the connections carried end, but the events socket's,
///   which goes on.
/// - [`Switch::end_each_events_socket`]: a daemon that drops each events
///   stream at once. Every new connection is carried, and an events socket
///   ends as soon as its upgrade's answer has passed.
/// - [`Switch::carry`]: carried again.
///
/// It counts the connections it was given while not carrying, and all it
/// was given. It serves until its test's runtime ends.
pub struct Switch {
    pub port: u16,
    mode: Arc<Mutex<Mode>>,
    ends: Arc<watch::Sender<Ends>>,
    refused: Arc<AtomicUsize>,
    accepted: Arc<AtomicUsize>,
}

impl Switch {
    /// Carrying to `127.0.0.1:to`.
    pub async fn start(to: u16) -> Self {
        let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let mode = Arc::new(Mutex::new(Mode::Carry));
        let ends = Arc::new(watch::channel(Ends::default()).0);
        let refused = Arc::new(AtomicUsize::new(0));
        let accepted = Arc::new(AtomicUsize::new(0));
        let (now, ending, count) = (Arc::clone(&mode), Arc::clone(&ends), Arc::clone(&refused));
        let all = Arc::clone(&accepted);
        tokio::spawn(async move {
            while let Ok((local, _)) = listener.accept().await {
                all.fetch_add(1, Ordering::SeqCst);
                let mode = *now.lock().unwrap();
                match mode {
                    Mode::Carry | Mode::EndEvents => {
                        let end_events = mode == Mode::EndEvents;
                        tokio::spawn(carry_switched(local, to, ending.subscribe(), end_events));
                    }
                    Mode::CloseNew => {
                        count.fetch_add(1, Ordering::SeqCst);
                        drop(local);
                    }
                    Mode::TakenOver => {
                        count.fetch_add(1, Ordering::SeqCst);
                        tokio::spawn(hold(local));
                    }
                }
            }
        });
        Self {
            port,
            mode,
            ends,
            refused,
            accepted,
        }
    }

    pub fn take_over(&self) {
        *self.mode.lock().unwrap() = Mode::TakenOver;
        self.ends.send_replace(Ends {
            all: true,
            all_but_events: true,
        });
    }

    pub fn close_new(&self) {
        *self.mode.lock().unwrap() = Mode::CloseNew;
        self.ends.send_replace(Ends {
            all: false,
            all_but_events: true,
        });
    }

    pub fn carry(&self) {
        *self.mode.lock().unwrap() = Mode::Carry;
        self.ends.send_replace(Ends::default());
    }

    /// Carries every connection, and ends each events socket as soon as its upgrade is through.
    pub fn end_each_events_socket(&self) {
        *self.mode.lock().unwrap() = Mode::EndEvents;
        self.ends.send_replace(Ends::default());
    }

    /// The connections it was given while not carrying.
    pub fn refused(&self) -> usize {
        self.refused.load(Ordering::SeqCst)
    }

    /// Every connection it was given.
    pub fn accepted(&self) -> usize {
        self.accepted.load(Ordering::SeqCst)
    }
}

/// One connection a [`Switch`] carries to `127.0.0.1:to`, until `ends` says
/// it is to end, or, with `end_events`, until the upgrade of an events
/// socket is through. Its first bytes say whether it is the events socket.
async fn carry_switched(
    mut local: TcpStream,
    to: u16,
    mut ends: watch::Receiver<Ends>,
    end_events: bool,
) {
    let mut first = Vec::new();
    let mut buf = [0u8; 1024];
    while first.len() < EVENTS_REQUEST.len() {
        match local.read(&mut buf).await {
            Ok(n @ 1..) => first.extend_from_slice(&buf[..n]),
            _ => return,
        }
    }
    let events = first.starts_with(EVENTS_REQUEST);
    let Ok(mut upstream) = TcpStream::connect(("127.0.0.1", to)).await else {
        return;
    };
    if upstream.write_all(&first).await.is_err() {
        return;
    }
    if events && end_events {
        return carry_the_upgrade(local, upstream).await;
    }
    let ended = async {
        loop {
            if ends.changed().await.is_err() {
                return std::future::pending().await;
            }
            let now = *ends.borrow();
            if now.all || (now.all_but_events && !events) {
                return;
            }
        }
    };
    tokio::select! {
        _ = tokio::io::copy_bidirectional(&mut local, &mut upstream) => {}
        () = ended => {}
    }
}

/// Carries the rest of an events socket's request to `upstream`, and its
/// answer back up to the end of its head (the upgrade's `101`, or a
/// refusal); then both connections end.
async fn carry_the_upgrade(local: TcpStream, upstream: TcpStream) {
    let (mut local_read, mut local_write) = local.into_split();
    let (mut upstream_read, mut upstream_write) = upstream.into_split();
    let request = tokio::io::copy(&mut local_read, &mut upstream_write);
    let answer = async {
        let mut head = Vec::new();
        let mut buf = [0u8; 1024];
        while !head.windows(4).any(|w| w == b"\r\n\r\n") {
            match upstream_read.read(&mut buf).await {
                Ok(n @ 1..) => head.extend_from_slice(&buf[..n]),
                _ => return,
            }
        }
        let _ = local_write.write_all(&head).await;
    };
    tokio::select! {
        _ = request => {}
        () = answer => {}
    }
}

/// Holds `local`, answering nothing, until its peer closes it.
async fn hold(mut local: TcpStream) {
    let mut buf = [0u8; 1024];
    while let Ok(1..) = local.read(&mut buf).await {}
}
