//! The relay: a listener on this computer's loopback that carries the app's
//! connections to a remote daemon.
//!
//! It copies bytes and nothing else: it reads no request, logs no byte it
//! copies, and passes an events socket's frames (the daemon's pings and the
//! client's answers among them) both ways as they come.
//!
//! Every connection it carries ends when either side ends, so what it holds
//! always comes back: when the upstream ends (the daemon answered and
//! closed, or the connection failed), what it sent is passed on and the
//! local side is closed, whatever the local peer does; when the local side
//! ends, the upstream is closed. A remote that vanished is noticed by the
//! pinned connection's TCP keepalive (see [`connect_pinned`]); over a
//! port-forward, by `ssh`'s own keepalive, which ends the forward.
//!
//! A port-forward's local end is a Unix-domain socket in a private folder
//! (see [`super::Ssh::forward`]), never a loopback port another program
//! could take first, and a connection to it is carried only when what
//! accepted runs as this user. That path is Unix only.

use std::fmt;
use std::io;
use std::net::Ipv4Addr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use smithagents_core::daemon::Fingerprint;
use tokio::io::{AsyncRead, AsyncWrite, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use tokio::task::JoinSet;

use super::pin::{connect_pinned, CONNECT_LIMIT};
#[cfg(unix)]
use super::ssh::accepted_by;

/// How long closing the upstream after the local side ended may take: a
/// TLS close is one small record, and a peer that cannot take it in this
/// time is not waited for.
const CLOSE_LIMIT: Duration = Duration::from_secs(1);

/// Where the relay carries a connection.
#[derive(Clone, PartialEq, Eq)]
pub enum Upstream {
    /// The daemon's HTTPS listener, through [`connect_pinned`].
    Tls {
        host: String,
        port: u16,
        fingerprint: Fingerprint,
    },
    /// The local end of a port-forward: a Unix-domain socket in a folder of
    /// this user's alone.
    Plain { socket: PathBuf },
}

/// The limits a [`Relay`] keeps. [`Relay::start`] uses the default: 128
/// connections held in all, 16 carried to an HTTPS upstream, 64 waiting, a
/// turn within 10 s.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RelayLimits {
    /// Connections the relay holds at once, whatever their upstream: those
    /// it carries, a port-forward's included, and those waiting for a turn.
    /// One more is closed as soon as it is accepted, nothing read from it.
    /// Each holds file descriptors of this process, which any local process
    /// could otherwise use up.
    pub held: usize,
    /// Connections carried at once to one [`Upstream::Tls`], its handshake
    /// included; one more waits its turn. Each counts against this
    /// computer's address at the daemon's HTTPS listener, which lets one
    /// address hold 32, so the default leaves the other half to whatever
    /// else on this computer reaches that daemon. A port-forward has no
    /// such count (see [`Relay`]).
    pub tls_carried: usize,
    /// Connections waiting for a turn at once; one more is closed as soon as
    /// it is accepted.
    pub waiting: usize,
    /// How long a connection waits for its turn; then it is closed.
    pub turn: Duration,
}

impl Default for RelayLimits {
    fn default() -> Self {
        Self {
            held: 128,
            tls_carried: 16,
            waiting: 64,
            turn: Duration::from_secs(10),
        }
    }
}

/// An upstream as it was set, with the turns of its own connections: a
/// [`Upstream::Tls`] has [`RelayLimits::tls_carried`] of them, a
/// [`Upstream::Plain`] none (it is not counted).
#[derive(Clone)]
struct Route {
    upstream: Upstream,
    turns: Option<Arc<Semaphore>>,
}

impl Route {
    fn new(upstream: Upstream, limits: &RelayLimits) -> Self {
        let turns = match upstream {
            Upstream::Tls { .. } => Some(Arc::new(Semaphore::new(limits.tls_carried))),
            Upstream::Plain { .. } => None,
        };
        Self { upstream, turns }
    }
}

/// What the relay and its accept loop share.
struct Shared {
    limits: RelayLimits,
    /// Where the next accepted connection is carried.
    route: Mutex<Option<Route>>,
    /// The user a port-forward's socket must be accepted by: this
    /// process's.
    user: u32,
}

impl Shared {
    /// Nothing panics while holding the route but a clone or an assignment.
    fn route(&self) -> MutexGuard<'_, Option<Route>> {
        self.route.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// A listener on 127.0.0.1 (a port the system picks) that carries each
/// connection it accepts to the upstream set when it was accepted; with
/// none, it is closed. Bytes are copied only after the upstream connection
/// (and, for TLS, the pinned handshake) is up. Dropping it closes the
/// listener and every connection it carries.
///
/// An HTTPS upstream carries at most [`RelayLimits::tls_carried`]
/// connections at once; one beyond waits, unread, for its turn, at most
/// [`RelayLimits::turn`], and at most [`RelayLimits::waiting`] connections
/// wait (one more is closed at accept). Each [`Relay::set_upstream`] starts
/// a count of its own: connections still carried to the upstream before do
/// not count against the new one. A port-forward's connections are carried
/// at once, with no turn. Over all of these, the relay holds at most
/// [`RelayLimits::held`] connections at once, whatever their upstream: one
/// more is closed at accept.
pub struct Relay {
    port: u16,
    shared: Arc<Shared>,
    /// The accept loop. It owns the listener and the set of the connections'
    /// tasks, so dropping this set ends all of them.
    _tasks: JoinSet<()>,
}

impl fmt::Debug for Relay {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // Its upstream holds a fingerprint: only the port is shown.
        f.debug_struct("Relay")
            .field("port", &self.port)
            .finish_non_exhaustive()
    }
}

impl Relay {
    /// Opens the listener, with no upstream yet and the default limits.
    pub async fn start() -> io::Result<Relay> {
        Self::start_with(RelayLimits::default()).await
    }

    /// [`Relay::start`] with these limits.
    pub async fn start_with(limits: RelayLimits) -> io::Result<Relay> {
        Self::start_for(limits, this_user()).await
    }

    /// [`Relay::start_with`], taking a port-forward's socket for `user`'s.
    async fn start_for(limits: RelayLimits, user: u32) -> io::Result<Relay> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await?;
        let port = listener.local_addr()?.port();
        let shared = Arc::new(Shared {
            limits,
            route: Mutex::new(None),
            user,
        });
        let mut tasks = JoinSet::new();
        tasks.spawn(accept(listener, Arc::clone(&shared)));
        Ok(Relay {
            port,
            shared,
            _tasks: tasks,
        })
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    /// Where connections accepted from now on are carried, with a count of
    /// turns of its own; `None` closes them. Connections already accepted
    /// keep theirs.
    pub fn set_upstream(&self, upstream: Option<Upstream>) {
        let route = upstream.map(|upstream| Route::new(upstream, &self.shared.limits));
        *self.shared.route() = route;
    }
}

/// Accepts connections until dropped, each carried in a task of its own.
async fn accept(listener: TcpListener, shared: Arc<Shared>) {
    let limits = shared.limits;
    let held = Arc::new(Semaphore::new(limits.held));
    let waiting = Arc::new(Semaphore::new(limits.waiting));
    let mut connections = JoinSet::new();
    loop {
        tokio::select! {
            // Finished connections are let go of as they end.
            Some(_) = connections.join_next() => {}
            accepted = listener.accept() => match accepted {
                Ok((local, _)) => {
                    let route = shared.route().clone();
                    // With no upstream, no place left in the relay, or no
                    // turn and no place to wait for one, `local` is
                    // dropped: closed.
                    if let (Some(route), Ok(place)) = (route, Arc::clone(&held).try_acquire_owned()) {
                        admit(&mut connections, local, route, &waiting, &shared, place);
                    }
                }
                Err(e) => accept_failed(e).await,
            },
        }
    }
}

/// Carries `local` at once when its route has a turn free or counts none;
/// else lets it wait for one when there is a place to wait; else drops it.
/// `held`, its place in the relay, goes with it.
fn admit(
    connections: &mut JoinSet<()>,
    local: TcpStream,
    Route { upstream, turns }: Route,
    waiting: &Arc<Semaphore>,
    shared: &Shared,
    held: OwnedSemaphorePermit,
) {
    let (turn_limit, user) = (shared.limits.turn, shared.user);
    let Some(turns) = turns else {
        connections.spawn(carry(local, upstream, None, user, held));
        return;
    };
    if let Ok(turn) = Arc::clone(&turns).try_acquire_owned() {
        connections.spawn(carry(local, upstream, Some(turn), user, held));
    } else if let Ok(place) = Arc::clone(waiting).try_acquire_owned() {
        connections.spawn(async move {
            let turn = tokio::time::timeout(turn_limit, turns.acquire_owned()).await;
            drop(place);
            // No turn in time: `local` is dropped, closed.
            if let Ok(Ok(turn)) = turn {
                carry(local, upstream, Some(turn), user, held).await;
            }
        });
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

/// Opens the upstream connection, then copies both ways until either side
/// ends. When the upstream cannot be reached, or a port-forward's socket is
/// accepted by a process of another user than `user`, `local` is closed
/// with nothing read from it and nothing written upstream. The turn, if
/// any, and the connection's place in the relay are held until then and
/// given back whatever happened.
async fn carry(
    local: TcpStream,
    to: Upstream,
    _turn: Option<OwnedSemaphorePermit>,
    user: u32,
    _held: OwnedSemaphorePermit,
) {
    let _ = local.set_nodelay(true);
    match to {
        Upstream::Tls {
            host,
            port,
            fingerprint,
        } => match connect_pinned(&host, port, &fingerprint).await {
            Ok(tls) => pipe(local, tls).await,
            Err(e) => tracing::debug!("the relay could not reach the daemon over HTTPS: {e}"),
        },
        // The system's reason names no path.
        Upstream::Plain { socket } => match connect_plain(&socket, user).await {
            Ok(plain) => pipe(local, plain).await,
            Err(e) => tracing::debug!("the relay could not reach the port-forward: {e}"),
        },
    }
}

/// Copies both ways until either side ends, then closes both. When the
/// upstream ends (end of file or a failure), what it sent is flushed and
/// the local side shut down, without waiting for the local peer; when the
/// local side ends, the upstream is shut down (within [`CLOSE_LIMIT`]).
async fn pipe(local: TcpStream, upstream: impl AsyncRead + AsyncWrite + Unpin) {
    let (mut from_local, mut to_local) = local.into_split();
    let (mut from_upstream, mut to_upstream) = tokio::io::split(upstream);
    let down = async {
        // `copy` flushes what it wrote when its reader ends.
        let _ = tokio::io::copy(&mut from_upstream, &mut to_local).await;
        let _ = to_local.shutdown().await;
    };
    let up = async {
        let _ = tokio::io::copy(&mut from_local, &mut to_upstream).await;
        let _ = tokio::time::timeout(CLOSE_LIMIT, to_upstream.shutdown()).await;
    };
    tokio::select! {
        () = down => {}
        () = up => {}
    }
}

/// A connection to a port-forward's socket, within [`CONNECT_LIMIT`],
/// accepted by a process of `user` (this process's): one of another user's
/// is closed at once, nothing written on it.
#[cfg(unix)]
async fn connect_plain(socket: &Path, user: u32) -> io::Result<tokio::net::UnixStream> {
    let connect = tokio::net::UnixStream::connect(socket);
    let stream = match tokio::time::timeout(CONNECT_LIMIT, connect).await {
        Ok(connected) => connected?,
        Err(_) => {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "no connection within 5 s",
            ))
        }
    };
    if !accepted_by(&stream, user) {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "the port-forward's socket was answered by another user's program",
        ));
    }
    Ok(stream)
}

/// This process's user.
#[cfg(unix)]
fn this_user() -> u32 {
    super::ssh::this_user()
}

#[cfg(not(unix))]
fn this_user() -> u32 {
    0
}

/// A port-forward's socket is a Unix-domain one.
#[cfg(not(unix))]
async fn connect_plain(_socket: &Path, _user: u32) -> io::Result<TcpStream> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "a port-forward needs a Unix system",
    ))
}

#[cfg(all(test, unix))]
mod tests {
    use std::time::Duration;

    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::{TcpStream, UnixListener};

    use super::*;

    const PATIENCE: Duration = Duration::from_secs(30);

    /// A stand-in for a forward's socket, in a private scratch folder: it
    /// accepts one connection and gives back all that came on it.
    fn stand_in() -> (tempfile::TempDir, PathBuf, tokio::task::JoinHandle<Vec<u8>>) {
        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("forward");
        let listener = UnixListener::bind(&socket).unwrap();
        let received = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut got = Vec::new();
            let _ = stream.read_to_end(&mut got).await;
            got
        });
        (dir, socket, received)
    }

    /// What a relay for `user` does with a request carried to the stand-in,
    /// the client's side then ended: what came back to the client, and what
    /// the stand-in received.
    async fn through_a_relay_for(user: u32) -> (Vec<u8>, Vec<u8>) {
        let (_dir, socket, received) = stand_in();
        let relay = Relay::start_for(RelayLimits::default(), user)
            .await
            .unwrap();
        relay.set_upstream(Some(Upstream::Plain { socket }));
        let mut local = TcpStream::connect((Ipv4Addr::LOCALHOST, relay.port()))
            .await
            .unwrap();
        local
            .write_all(b"GET /v1/health HTTP/1.1\r\nAuthorization: Bearer s3cr3t-t0ken\r\n\r\n")
            .await
            .unwrap();
        local.shutdown().await.unwrap();
        let mut back = Vec::new();
        let _ = tokio::time::timeout(PATIENCE, local.read_to_end(&mut back))
            .await
            .expect("the relay did not close the connection");
        let received = tokio::time::timeout(PATIENCE, received)
            .await
            .expect("the stand-in's connection did not end")
            .unwrap();
        (back, received)
    }

    /// A forward's socket accepted by a process of another user is not
    /// this forward's `ssh`: the relay closes the client's connection and
    /// writes nothing on the socket, the request and its token included.
    #[tokio::test]
    async fn a_socket_answered_by_another_user_is_sent_nothing() {
        let (back, received) = through_a_relay_for(this_user().wrapping_add(1)).await;
        assert!(back.is_empty(), "the client was answered");
        assert!(
            received.is_empty(),
            "{} bytes reached the socket",
            received.len()
        );
        // The same socket accepted by this user's own process is carried.
        let (_, received) = through_a_relay_for(this_user()).await;
        assert!(
            received.starts_with(b"GET /v1/health"),
            "nothing was carried"
        );
    }
}
