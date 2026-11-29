//! The relay: a listener on this computer's loopback that carries the app's
//! connections to a remote daemon.
//!
//! It copies bytes and nothing else: it reads no request, logs no byte it
//! copies, and passes an events socket's frames (the daemon's pings and the
//! client's answers among them) both ways as they come.

use std::io;
use std::net::Ipv4Addr;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use smithagents_core::daemon::Fingerprint;
use tokio::io::copy_bidirectional;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::Semaphore;
use tokio::task::JoinSet;

use super::pin::{connect_pinned, CONNECT_LIMIT};

/// Upstream connections open at once; further ones wait their turn. Each
/// counts against this computer's address at the daemon's HTTPS listener,
/// which lets one address hold 32: this leaves the other half to whatever
/// else on this computer reaches that daemon.
const MAX_UPSTREAM: usize = 16;

/// Where the relay carries a connection.
#[derive(Clone, PartialEq, Eq)]
pub enum Upstream {
    /// The daemon's HTTPS listener, through [`connect_pinned`].
    Tls {
        host: String,
        port: u16,
        fingerprint: Fingerprint,
    },
    /// The local end of a port-forward.
    Plain { port: u16 },
}

/// The upstream the next accepted connection is carried to.
type Current = Arc<Mutex<Option<Upstream>>>;

/// A listener on 127.0.0.1 (a port the system picks) that carries each
/// connection it accepts to the upstream set when it was accepted; with
/// none, it is closed. Bytes are copied only after the upstream connection
/// (and, for TLS, the pinned handshake) is up. Dropping it closes the
/// listener and every connection it carries.
///
/// At most 16 upstream connections are open at once; a connection accepted
/// beyond that waits, unread, until one of them ends.
pub struct Relay {
    port: u16,
    upstream: Current,
    /// The accept loop. It owns the listener and the set of the connections'
    /// tasks, so dropping this set ends all of them.
    _tasks: JoinSet<()>,
}

impl Relay {
    /// Opens the listener, with no upstream yet.
    pub async fn start() -> io::Result<Relay> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await?;
        let port = listener.local_addr()?.port();
        let upstream = Current::default();
        let mut tasks = JoinSet::new();
        tasks.spawn(accept(listener, Arc::clone(&upstream)));
        Ok(Relay {
            port,
            upstream,
            _tasks: tasks,
        })
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    /// Where connections accepted from now on are carried; `None` closes
    /// them. Connections already accepted keep theirs.
    pub fn set_upstream(&self, upstream: Option<Upstream>) {
        *lock(&self.upstream) = upstream;
    }
}

/// Nothing panics while holding the upstream but a clone or an assignment.
fn lock(upstream: &Mutex<Option<Upstream>>) -> MutexGuard<'_, Option<Upstream>> {
    upstream.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Accepts connections until dropped, each carried in a task of its own.
async fn accept(listener: TcpListener, upstream: Current) {
    let turns = Arc::new(Semaphore::new(MAX_UPSTREAM));
    let mut connections = JoinSet::new();
    loop {
        tokio::select! {
            // Finished connections are let go of as they end.
            Some(_) = connections.join_next() => {}
            accepted = listener.accept() => match accepted {
                Ok((local, _)) => {
                    let to = lock(&upstream).clone();
                    if let Some(to) = to {
                        connections.spawn(carry(local, to, Arc::clone(&turns)));
                    }
                    // With no upstream, `local` is dropped: closed.
                }
                Err(e) => accept_failed(e).await,
            },
        }
    }
}

/// As the daemon's listeners do: a connection that went away before it was
/// accepted is nothing; any other failure (no file descriptor left, for
/// one) is logged and the next accept waits a second.
async fn accept_failed(e: io::Error) {
    if matches!(
        e.kind(),
        io::ErrorKind::ConnectionRefused
            | io::ErrorKind::ConnectionAborted
            | io::ErrorKind::ConnectionReset
    ) {
        return;
    }
    tracing::error!("the relay could not accept a connection: {e}");
    tokio::time::sleep(Duration::from_secs(1)).await;
}

/// Waits for a turn, opens the upstream connection, then copies both ways
/// until both ends are done. When the upstream cannot be reached `local`
/// is closed with nothing read from it.
async fn carry(mut local: TcpStream, to: Upstream, turns: Arc<Semaphore>) {
    // The semaphore is never closed.
    let Ok(_turn) = turns.acquire_owned().await else {
        return;
    };
    let _ = local.set_nodelay(true);
    match to {
        Upstream::Tls {
            host,
            port,
            fingerprint,
        } => match connect_pinned(&host, port, &fingerprint).await {
            Ok(mut tls) => {
                let _ = copy_bidirectional(&mut local, &mut tls).await;
            }
            Err(e) => tracing::debug!("the relay could not reach the daemon over HTTPS: {e}"),
        },
        Upstream::Plain { port } => match connect_plain(port).await {
            Ok(mut plain) => {
                let _ = copy_bidirectional(&mut local, &mut plain).await;
            }
            Err(e) => tracing::debug!("the relay could not reach the port-forward: {e}"),
        },
    }
}

/// A TCP connection to `127.0.0.1:port`, within [`CONNECT_LIMIT`].
async fn connect_plain(port: u16) -> io::Result<TcpStream> {
    let connect = TcpStream::connect((Ipv4Addr::LOCALHOST, port));
    let tcp = match tokio::time::timeout(CONNECT_LIMIT, connect).await {
        Ok(connected) => connected?,
        Err(_) => {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "no connection within 5 s",
            ))
        }
    };
    let _ = tcp.set_nodelay(true);
    Ok(tcp)
}
