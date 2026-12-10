//! The relay: a local listener that carries the app's connections to a remote
//! daemon over pinned TLS or an SSH port-forward.
//!
//! Native Rust `Client` instances connect over a `0600` Unix-domain socket
//! inside a `0700` private directory whose peer UID is verified via
//! `peer_cred()`. A loopback TCP listener (`127.0.0.1:0`) is kept for interim
//! WebViews and non-Unix platforms, fronted by an HTTP-head gate that reads
//! the head (at most 16 KiB within 5 s, at most 32 at once) and verifies
//! `Authorization: Bearer <token>` (or `/v1/events`' query token, or answers
//! CORS `OPTIONS` locally) before taking a place, a turn or an upstream
//! connection; what it read goes upstream first.

use std::fmt;
use std::io;
use std::net::Ipv4Addr;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::task::{Context, Poll};
use std::time::{Duration, Instant};

use rustls::ClientConfig;
use smithagents_core::daemon::{DaemonToken, Fingerprint};
use subtle::ConstantTimeEq;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, Interest, ReadBuf};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{mpsc, watch, OwnedSemaphorePermit, Semaphore};
use tokio::task::JoinSet;
use tokio_rustls::client::TlsStream;

use super::pin::{connect_pinned_with, pinned_client_config, CONNECT_LIMIT};
#[cfg(unix)]
use super::ssh::{accepted_by, this_user as ssh_this_user};

/// How long closing the upstream after the local side ended may take.
const CLOSE_LIMIT: Duration = Duration::from_secs(1);
/// How long an upstream response may keep draining after the local side half-closes
/// its write side (aligned with `READ_TIMEOUT`).
const UPSTREAM_DRAIN_LIMIT: Duration = Duration::from_secs(30);
/// TTL for a warm pre-verified TLS stream handed from `Connector::open_path`.
const WARM_TLS_TTL: Duration = Duration::from_secs(5);
/// Maximum HTTP request head read by the loopback TCP token gate.
const HEAD_READ_LIMIT: usize = 16 * 1024;
/// Maximum time waited for a whole HTTP request head on TCP accept.
const HEAD_READ_TIMEOUT: Duration = Duration::from_secs(5);
/// TCP connections whose head is being read at once. A connection holds
/// one of these until the gate decides, never one of the relay's places
/// ([`RelayLimits::held`]); one beyond them is closed at accept.
const MAX_TCP_HEADS: usize = 32;

/// Where the relay carries a connection.
#[derive(Clone, PartialEq, Eq)]
pub enum Upstream {
    /// The daemon's HTTPS listener, through pinned TLS 1.3.
    Tls {
        host: String,
        port: u16,
        fingerprint: Fingerprint,
    },
    /// The local end of a port-forward: a Unix-domain socket in a folder of
    /// this user's alone.
    Plain { socket: PathBuf },
}

/// The limits a [`Relay`] keeps.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RelayLimits {
    pub held: usize,
    /// How many connections a pinned-HTTPS route carries at once: at most the daemon's connections per
    /// address.
    pub tls_carried: usize,
    pub waiting: usize,
    pub turn: Duration,
}

impl Default for RelayLimits {
    fn default() -> Self {
        Self {
            held: 128,
            tls_carried: 32,
            waiting: 64,
            turn: Duration::from_secs(10),
        }
    }
}

/// The one-shot warm TLS probe stream of a route, with when it was made.
type WarmStream = Arc<Mutex<Option<(TlsStream<TcpStream>, Instant)>>>;

/// An upstream route with its own semaphore, cancellation channel, cached TLS
/// `ClientConfig`, and optional one-shot warm TLS probe stream.
#[derive(Clone)]
struct Route {
    upstream: Upstream,
    turns: Option<Arc<Semaphore>>,
    tls_config: Option<Arc<ClientConfig>>,
    warm: WarmStream,
    cancel: watch::Sender<bool>,
}

impl Route {
    fn new(
        upstream: Upstream,
        limits: &RelayLimits,
        tls_config: Option<Arc<ClientConfig>>,
        warm_probe: Option<TlsStream<TcpStream>>,
    ) -> Self {
        let turns = match upstream {
            Upstream::Tls { .. } => Some(Arc::new(Semaphore::new(limits.tls_carried))),
            Upstream::Plain { .. } => None,
        };
        let tls_config = match (&upstream, tls_config) {
            (Upstream::Tls { .. }, Some(cfg)) => Some(cfg),
            (Upstream::Tls { fingerprint, .. }, None) => pinned_client_config(fingerprint).ok(),
            (Upstream::Plain { .. }, _) => None,
        };
        let warm = Arc::new(Mutex::new(warm_probe.map(|s| (s, Instant::now()))));
        let (cancel, _) = watch::channel(false);
        Self {
            upstream,
            turns,
            tls_config,
            warm,
            cancel,
        }
    }

    fn take_warm(&self) -> Option<TlsStream<TcpStream>> {
        let mut guard = self.warm.lock().unwrap_or_else(PoisonError::into_inner);
        let (stream, at) = guard.take()?;
        (at.elapsed() < WARM_TLS_TTL).then_some(stream)
    }
}

/// What the relay and its accept loop share.
struct Shared {
    limits: RelayLimits,
    /// Where the next accepted connection is carried.
    route: Mutex<Option<Route>>,
    /// Bearer token required by the loopback TCP auth gate.
    token: Mutex<Option<DaemonToken>>,
    /// This process's effective user id.
    user: u32,
}

impl Shared {
    fn route(&self) -> MutexGuard<'_, Option<Route>> {
        self.route.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn token(&self) -> Option<DaemonToken> {
        self.token
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

#[cfg(unix)]
struct RelaySocketDir {
    dir: PathBuf,
    socket: PathBuf,
}

#[cfg(unix)]
impl RelaySocketDir {
    fn create() -> io::Result<Self> {
        use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};

        let candidates = [std::env::temp_dir(), PathBuf::from("/tmp")];
        let euid = rustix::process::geteuid().as_raw();
        for place in &candidates {
            let Ok(meta) = std::fs::metadata(place) else {
                continue;
            };
            let mode = meta.permissions().mode();
            if !meta.is_dir()
                || (meta.uid() != euid && meta.uid() != 0)
                || (mode & 0o022 != 0 && mode & 0o1000 == 0)
            {
                continue;
            }
            for _ in 0..8 {
                let dir = place.join(fresh_dir_name());
                let socket = dir.join("relay.sock");
                if socket.to_str().is_none_or(|s| s.len() > 100) {
                    break;
                }
                match std::fs::DirBuilder::new().mode(0o700).create(&dir) {
                    Ok(()) => {
                        let ok = std::fs::symlink_metadata(&dir).is_ok_and(|m| {
                            m.file_type().is_dir()
                                && m.uid() == euid
                                && m.permissions().mode() & 0o077 == 0
                        });
                        if ok {
                            return Ok(Self { dir, socket });
                        }
                        let _ = std::fs::remove_dir(&dir);
                    }
                    Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                    Err(_) => break,
                }
            }
        }
        Err(io::Error::other(
            "a private folder for the relay socket could not be made",
        ))
    }
}

#[cfg(unix)]
impl Drop for RelaySocketDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.socket);
        let _ = std::fs::remove_dir(&self.dir);
    }
}

#[cfg(unix)]
fn fresh_dir_name() -> String {
    use std::hash::{BuildHasher, Hasher};
    use std::sync::atomic::{AtomicU64, Ordering};

    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let mut hasher = std::collections::hash_map::RandomState::new().build_hasher();
    hasher.write_u64(COUNTER.fetch_add(1, Ordering::Relaxed));
    format!("sa-relay-{:016x}", hasher.finish())
}

/// Local relay carrying connections from native `Client` (over `0600` UDS) and
/// WebViews (over auth-gated loopback TCP) to a remote daemon.
pub struct Relay {
    port: u16,
    socket_path: Option<PathBuf>,
    #[cfg(unix)]
    _socket_dir: Option<RelaySocketDir>,
    shared: Arc<Shared>,
    stop: watch::Sender<bool>,
    tasks: JoinSet<()>,
    #[doc(hidden)]
    inject_accept_err: mpsc::UnboundedSender<io::Error>,
}

impl fmt::Debug for Relay {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Relay")
            .field("port", &self.port)
            .finish_non_exhaustive()
    }
}

impl Drop for Relay {
    fn drop(&mut self) {
        let _ = self.stop.send(true);
        self.set_token(None);
        self.set_upstream(None);
    }
}

impl Relay {
    /// Opens the listeners, with no upstream yet and the default limits.
    pub async fn start() -> io::Result<Relay> {
        Self::start_with(RelayLimits::default()).await
    }

    /// [`Relay::start`] with these limits.
    pub async fn start_with(limits: RelayLimits) -> io::Result<Relay> {
        Self::start_for(limits, this_user()).await
    }

    async fn start_for(limits: RelayLimits, user: u32) -> io::Result<Relay> {
        let tcp_listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await?;
        let port = tcp_listener.local_addr()?.port();

        #[cfg(unix)]
        let (socket_dir, unix_listener, socket_path) = {
            use std::os::unix::fs::PermissionsExt;

            let dir = RelaySocketDir::create()?;
            let listener = tokio::net::UnixListener::bind(&dir.socket)?;
            std::fs::set_permissions(&dir.socket, std::fs::Permissions::from_mode(0o600))?;
            let path = dir.socket.clone();
            (Some(dir), Some(listener), Some(path))
        };
        #[cfg(not(unix))]
        let (unix_listener, socket_path): (Option<()>, Option<PathBuf>) = (None, None);

        let shared = Arc::new(Shared {
            limits,
            route: Mutex::new(None),
            token: Mutex::new(None),
            user,
        });
        let (stop, stop_rx) = watch::channel(false);
        let (err_tx, err_rx) = mpsc::unbounded_channel();
        let mut tasks = JoinSet::new();
        tasks.spawn(accept(
            tcp_listener,
            unix_listener,
            Arc::clone(&shared),
            stop_rx,
            err_rx,
        ));
        Ok(Relay {
            port,
            socket_path,
            #[cfg(unix)]
            _socket_dir: socket_dir,
            shared,
            stop,
            tasks,
            inject_accept_err: err_tx,
        })
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    /// Path to the `0600` Unix-domain socket (Unix only).
    pub fn socket_path(&self) -> Option<&Path> {
        self.socket_path.as_deref()
    }

    /// Sets the expected bearer token for the loopback TCP auth gate.
    pub fn set_token(&self, token: Option<DaemonToken>) {
        *self
            .shared
            .token
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = token;
    }

    /// Sets the active upstream route, cancelling any superseded route's in-flight
    /// tunnels so permits are released immediately.
    pub fn set_upstream(&self, upstream: Option<Upstream>) {
        let route = upstream.map(|u| Route::new(u, &self.shared.limits, None, None));
        self.swap_route(route);
    }

    /// Sets an `Upstream::Tls` route with a pre-built `ClientConfig` and a
    /// verified warm `TlsStream` from `Connector::open_path`.
    pub(super) fn set_tls_upstream_with_probe(
        &self,
        upstream: Upstream,
        config: Arc<ClientConfig>,
        probe: TlsStream<TcpStream>,
    ) {
        let route = Route::new(upstream, &self.shared.limits, Some(config), Some(probe));
        self.swap_route(Some(route));
    }

    fn swap_route(&self, next: Option<Route>) {
        let prev = {
            let mut guard = self.shared.route();
            std::mem::replace(&mut *guard, next)
        };
        if let Some(old) = prev {
            let _ = old.cancel.send(true);
        }
    }

    /// Stops accepting, cancels active routes, drains in-flight tasks up to
    /// `drain`, and aborts stragglers before releasing the socket directory.
    pub async fn shutdown(mut self, drain: Duration) {
        let _ = self.stop.send(true);
        self.set_token(None);
        self.set_upstream(None);
        let mut tasks = std::mem::take(&mut self.tasks);
        let _ =
            tokio::time::timeout(drain, async { while tasks.join_next().await.is_some() {} }).await;
        tasks.shutdown().await;
    }

    /// Test helper: injects a simulated accept error (e.g. `EMFILE`) into the accept loop.
    #[doc(hidden)]
    pub fn test_inject_accept_error(&self, err: io::Error) {
        let _ = self.inject_accept_err.send(err);
    }
}

/// Local stream accepted from either loopback TCP or the private UDS.
enum LocalStream {
    Tcp(TcpStream),
    #[cfg(unix)]
    Unix(tokio::net::UnixStream),
}

enum LocalReadHalf {
    Tcp(tokio::net::tcp::OwnedReadHalf),
    #[cfg(unix)]
    Unix(tokio::net::unix::OwnedReadHalf),
}

enum LocalWriteHalf {
    Tcp(tokio::net::tcp::OwnedWriteHalf),
    #[cfg(unix)]
    Unix(tokio::net::unix::OwnedWriteHalf),
}

impl AsyncRead for LocalReadHalf {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        match self.get_mut() {
            LocalReadHalf::Tcp(s) => Pin::new(s).poll_read(cx, buf),
            #[cfg(unix)]
            LocalReadHalf::Unix(s) => Pin::new(s).poll_read(cx, buf),
        }
    }
}

impl AsyncWrite for LocalWriteHalf {
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        match self.get_mut() {
            LocalWriteHalf::Tcp(s) => Pin::new(s).poll_write(cx, buf),
            #[cfg(unix)]
            LocalWriteHalf::Unix(s) => Pin::new(s).poll_write(cx, buf),
        }
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        match self.get_mut() {
            LocalWriteHalf::Tcp(s) => Pin::new(s).poll_flush(cx),
            #[cfg(unix)]
            LocalWriteHalf::Unix(s) => Pin::new(s).poll_flush(cx),
        }
    }

    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        match self.get_mut() {
            LocalWriteHalf::Tcp(s) => Pin::new(s).poll_shutdown(cx),
            #[cfg(unix)]
            LocalWriteHalf::Unix(s) => Pin::new(s).poll_shutdown(cx),
        }
    }
}

impl LocalStream {
    fn set_nodelay(&self) {
        if let LocalStream::Tcp(tcp) = self {
            let _ = tcp.set_nodelay(true);
        }
    }

    fn into_split(self) -> (LocalReadHalf, LocalWriteHalf) {
        match self {
            LocalStream::Tcp(tcp) => {
                let (r, w) = tcp.into_split();
                (LocalReadHalf::Tcp(r), LocalWriteHalf::Tcp(w))
            }
            #[cfg(unix)]
            LocalStream::Unix(unix) => {
                let (r, w) = unix.into_split();
                (LocalReadHalf::Unix(r), LocalWriteHalf::Unix(w))
            }
        }
    }

    /// Resolves once the local peer has gone (a reset or an error; for a
    /// socket, also a closed read end).
    async fn disconnected(&self) {
        match self {
            LocalStream::Tcp(tcp) => {
                // The gate read this connection's head, so its request is
                // held here: only a reset or an error ends the wait, and a
                // client that half-closed while it awaits its answer is not
                // taken for gone (as before, when the head was still
                // buffered).
                let _ = tcp.ready(Interest::ERROR).await;
            }
            #[cfg(unix)]
            LocalStream::Unix(unix) => loop {
                // `try_write(&[])` checks whether the peer closed its read end
                // (`BrokenPipe`) without aborting a legitimate `shutdown(Write)`
                // half-close where the peer still awaits a response.
                match unix.try_write(b"") {
                    Ok(_) => {}
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => {}
                    Err(_) => return,
                }
                tokio::select! {
                    _ = unix.ready(Interest::ERROR) => return,
                    () = tokio::time::sleep(Duration::from_millis(20)) => {}
                }
            },
        }
    }
}

async fn wait_cancelled(cancel: &mut watch::Receiver<bool>) {
    if *cancel.borrow() {
        return;
    }
    while cancel.changed().await.is_ok() {
        if *cancel.borrow() {
            return;
        }
    }
}

/// Accepts connections until stopped, reaping finished connection tasks even
/// during `EMFILE` accept backoff.
async fn accept(
    tcp_listener: TcpListener,
    #[cfg(unix)] unix_listener: Option<tokio::net::UnixListener>,
    #[cfg(not(unix))] _unix_listener: Option<()>,
    shared: Arc<Shared>,
    mut stop: watch::Receiver<bool>,
    mut inject_err: mpsc::UnboundedReceiver<io::Error>,
) {
    let limits = shared.limits;
    let held = Arc::new(Semaphore::new(limits.held));
    let waiting = Arc::new(Semaphore::new(limits.waiting));
    let heads = Arc::new(Semaphore::new(MAX_TCP_HEADS));
    let mut connections = JoinSet::new();
    let mut backoff: Option<Pin<Box<tokio::time::Sleep>>> = None;

    loop {
        tokio::select! {
            () = wait_cancelled(&mut stop) => break,
            Some(_) = connections.join_next(), if !connections.is_empty() => {}
            () = async {
                if let Some(sleep) = backoff.as_mut() {
                    sleep.as_mut().await;
                }
            }, if backoff.is_some() => {
                backoff = None;
            }
            Some(err) = inject_err.recv(), if backoff.is_none() => {
                if should_backoff(&err) {
                    tracing::error!("the relay could not accept a connection: {err}");
                    backoff = Some(Box::pin(tokio::time::sleep(Duration::from_secs(1))));
                }
            }
            accepted = tcp_listener.accept(), if backoff.is_none() => match accepted {
                Ok((local, _)) => {
                    let route = shared.route().clone();
                    // A place of the relay is taken once the gate admits the
                    // connection ([`admit_tcp`]); until then it holds one of
                    // the heads being read, so a stranger cannot fill `held`.
                    // What remains: a process of another account that holds
                    // 32 silent TCP heads, reopened as each lapses, keeps new
                    // TCP connections closed at accept for as long as it
                    // runs. No shipped client on a Unix platform takes this road
                    // today.
                    if let (Some(route), Ok(reading)) = (route, Arc::clone(&heads).try_acquire_owned()) {
                        let waiting = Arc::clone(&waiting);
                        let shared = Arc::clone(&shared);
                        let held = Arc::clone(&held);
                        connections.spawn(async move {
                            admit_tcp(local, route, waiting, shared, held, reading).await;
                        });
                    }
                }
                Err(e) => {
                    if should_backoff(&e) {
                        tracing::error!("the relay could not accept a TCP connection: {e}");
                        backoff = Some(Box::pin(tokio::time::sleep(Duration::from_secs(1))));
                    }
                }
            },
            accepted = accept_unix(&unix_listener), if backoff.is_none() && unix_listener.is_some() => match accepted {
                Ok(local) => {
                    #[cfg(unix)]
                    if !accepted_by(&local, shared.user) {
                        continue;
                    }
                    let route = shared.route().clone();
                    if let (Some(route), Ok(place)) = (route, Arc::clone(&held).try_acquire_owned()) {
                        #[cfg(unix)]
                        admit(&mut connections, LocalStream::Unix(local), route, &waiting, &shared, place);
                    }
                }
                Err(e) => {
                    if should_backoff(&e) {
                        tracing::error!("the relay could not accept a UDS connection: {e}");
                        backoff = Some(Box::pin(tokio::time::sleep(Duration::from_secs(1))));
                    }
                }
            }
        }
    }
    connections.shutdown().await;
}

#[cfg(unix)]
async fn accept_unix(
    listener: &Option<tokio::net::UnixListener>,
) -> io::Result<tokio::net::UnixStream> {
    match listener {
        Some(l) => l.accept().await.map(|(s, _)| s),
        None => std::future::pending().await,
    }
}

#[cfg(not(unix))]
async fn accept_unix(_listener: &Option<()>) -> io::Result<TcpStream> {
    std::future::pending().await
}

fn should_backoff(e: &io::Error) -> bool {
    !matches!(
        e.kind(),
        io::ErrorKind::ConnectionRefused
            | io::ErrorKind::ConnectionAborted
            | io::ErrorKind::ConnectionReset
    )
}

/// Reads the HTTP request head of a loopback TCP connection before it takes
/// a place of the relay, a `turn` permit or an upstream connection. The
/// connection holds `reading` until the gate decides; every byte read goes
/// upstream first once the gate admits it.
async fn admit_tcp(
    mut local: TcpStream,
    route: Route,
    waiting: Arc<Semaphore>,
    shared: Arc<Shared>,
    held: Arc<Semaphore>,
    reading: OwnedSemaphorePermit,
) {
    let mut cancel = route.cancel.subscribe();
    let read = tokio::select! {
        res = read_http_head(&mut local) => res,
        () = wait_cancelled(&mut cancel) => return,
    };
    let Some((read, head_len)) = read else {
        return;
    };
    match classify_tcp_head(&read[..head_len], shared.token().as_ref()) {
        TcpGate::CorsPreflightAllowed(origin) => {
            let reply = format!(
                "HTTP/1.1 200 OK\r\naccess-control-allow-origin: {origin}\r\nvary: origin\r\n\
                 access-control-allow-methods: GET, POST, PUT, PATCH, DELETE, OPTIONS\r\n\
                 access-control-allow-headers: authorization, content-type\r\n\
                 access-control-max-age: 600\r\nconnection: close\r\ncontent-length: 0\r\n\r\n"
            );
            let _ = local.write_all(reply.as_bytes()).await;
            let _ = local.shutdown().await;
        }
        TcpGate::CorsPreflightForbidden => {
            const BODY: &str = r#"{"error":"forbidden_origin","message":"origin is not allowed"}"#;
            let reply = format!(
                "HTTP/1.1 403 Forbidden\r\nContent-Type: application/json\r\n\
                 Content-Length: {}\r\nConnection: close\r\n\r\n{BODY}",
                BODY.len()
            );
            let _ = local.write_all(reply.as_bytes()).await;
            let _ = local.shutdown().await;
        }
        TcpGate::Authorized => {
            drop(reading);
            // A place is taken only now, once the token is known: a
            // stranger never holds one. None free: closed, as a connection
            // at accept was.
            let Ok(place) = held.try_acquire_owned() else {
                return;
            };
            admit_stream(
                LocalStream::Tcp(local),
                read,
                route,
                &waiting,
                shared.limits.turn,
                shared.user,
                place,
            )
            .await;
        }
        TcpGate::Unauthorized => {
            let reply = b"HTTP/1.1 401 Unauthorized\r\nContent-Type: application/json\r\n\
                Content-Length: 64\r\nConnection: close\r\n\r\n\
                {\"error\":\"unauthorized\",\"message\":\"missing or invalid bearer token\"}";
            let _ = local.write_all(reply).await;
            let _ = local.shutdown().await;
        }
    }
}

enum TcpGate {
    CorsPreflightAllowed(String),
    CorsPreflightForbidden,
    Authorized,
    Unauthorized,
}

fn is_valid_port(port: &str) -> bool {
    !port.is_empty()
        && port.bytes().all(|b| b.is_ascii_digit())
        && port.parse::<u16>().is_ok_and(|p| p > 0)
}

fn is_valid_loopback_host(raw: &str) -> bool {
    if raw.is_empty()
        || raw.contains('@')
        || raw.contains('/')
        || raw.contains('?')
        || raw.contains('#')
        || raw.chars().any(char::is_whitespace)
    {
        return false;
    }
    if let Some(after_bracket) = raw.strip_prefix("[::1]") {
        return match after_bracket {
            "" => true,
            rest => rest.strip_prefix(':').is_some_and(is_valid_port),
        };
    }
    let (host, port) = match raw.split_once(':') {
        Some((h, p)) => (h, Some(p)),
        None => (raw, None),
    };
    let host_ok = host.eq_ignore_ascii_case("localhost") || host == "127.0.0.1";
    host_ok && port.is_none_or(is_valid_port)
}

fn is_loopback_or_app_origin(s: &str) -> bool {
    if s == "smithagents://app" {
        return true;
    }
    let Some(rest) = s
        .strip_prefix("http://")
        .or_else(|| s.strip_prefix("https://"))
    else {
        return false;
    };
    is_valid_loopback_host(rest)
}

/// Reads a loopback TCP connection's request head: every byte read (the
/// head and what came after it in the same reads) and the head's length.
/// Never more than [`HEAD_READ_LIMIT`] bytes are read, within
/// [`HEAD_READ_TIMEOUT`]. Each read waits for the socket to be readable:
/// nothing polls.
async fn read_http_head(stream: &mut TcpStream) -> Option<(Vec<u8>, usize)> {
    let deadline = tokio::time::Instant::now() + HEAD_READ_TIMEOUT;
    let mut read: Vec<u8> = Vec::new();
    let mut buf = [0u8; 4096];
    loop {
        let want = buf.len().min(HEAD_READ_LIMIT - read.len());
        if want == 0 {
            return None;
        }
        let n = match tokio::time::timeout_at(deadline, stream.read(&mut buf[..want])).await {
            Ok(Ok(n @ 1..)) => n,
            _ => return None,
        };
        // A head's end may straddle two reads: look from three bytes back.
        let from = read.len().saturating_sub(3);
        read.extend_from_slice(&buf[..n]);
        if let Some(end) = read[from..].windows(4).position(|w| w == b"\r\n\r\n") {
            return Some((read, from + end + 4));
        }
    }
}

fn classify_tcp_head(head: &[u8], expected: Option<&DaemonToken>) -> TcpGate {
    let text = String::from_utf8_lossy(head);
    let mut lines = text.split("\r\n");
    let Some(request_line) = lines.next() else {
        return TcpGate::Unauthorized;
    };
    let mut parts = request_line.split_whitespace();
    let (Some(method), Some(target)) = (parts.next(), parts.next()) else {
        return TcpGate::Unauthorized;
    };
    if method.eq_ignore_ascii_case("OPTIONS") {
        let mut origin: Option<&str> = None;
        let mut duplicate_origin = false;
        for line in lines {
            if line.is_empty() {
                break;
            }
            if let Some((name, value)) = line.split_once(':') {
                if name.trim().eq_ignore_ascii_case("origin") {
                    if origin.is_some() {
                        duplicate_origin = true;
                        break;
                    }
                    origin = Some(value.trim());
                }
            }
        }
        if !duplicate_origin {
            if let Some(orig) = origin.filter(|o| is_loopback_or_app_origin(o)) {
                return TcpGate::CorsPreflightAllowed(orig.to_owned());
            }
        }
        return TcpGate::CorsPreflightForbidden;
    }
    let Some(expected) = expected else {
        return TcpGate::Unauthorized;
    };
    let expected_bytes = expected.expose().as_bytes();
    let mut header_token = None;
    for line in lines {
        if line.is_empty() {
            break;
        }
        if let Some((name, value)) = line.split_once(':') {
            if name.trim().eq_ignore_ascii_case("authorization") {
                if let Some(tok) = value.trim().strip_prefix("Bearer ") {
                    header_token = Some(tok);
                }
                break;
            }
        }
    }
    let provided = match header_token {
        Some(t) => Some(t.to_owned()),
        None => extract_events_query_token(target),
    };
    if provided.is_some_and(|t| bool::from(t.as_bytes().ct_eq(expected_bytes))) {
        TcpGate::Authorized
    } else {
        TcpGate::Unauthorized
    }
}

fn extract_events_query_token(target: &str) -> Option<String> {
    let (path, query) = target.split_once('?')?;
    if path != "/v1/events" {
        return None;
    }
    for pair in query.split('&') {
        if let Some((k, v)) = pair.split_once('=') {
            if k == "token" {
                return Some(v.to_owned());
            }
        }
    }
    None
}

fn admit(
    connections: &mut JoinSet<()>,
    local: LocalStream,
    route: Route,
    waiting: &Arc<Semaphore>,
    shared: &Shared,
    held: OwnedSemaphorePermit,
) {
    let waiting = Arc::clone(waiting);
    let turn_limit = shared.limits.turn;
    let user = shared.user;
    connections.spawn(async move {
        admit_stream(local, Vec::new(), route, &waiting, turn_limit, user, held).await;
    });
}

async fn admit_stream(
    local: LocalStream,
    first: Vec<u8>,
    route: Route,
    waiting: &Arc<Semaphore>,
    turn_limit: Duration,
    user: u32,
    held: OwnedSemaphorePermit,
) {
    let Some(turns) = route.turns.clone() else {
        carry(local, first, route, None, user, held).await;
        return;
    };
    if let Ok(turn) = Arc::clone(&turns).try_acquire_owned() {
        carry(local, first, route, Some(turn), user, held).await;
    } else if let Ok(place) = Arc::clone(waiting).try_acquire_owned() {
        let mut cancel = route.cancel.subscribe();
        let acquired = tokio::select! {
            res = tokio::time::timeout(turn_limit, turns.acquire_owned()) => res,
            () = local.disconnected() => {
                drop(place);
                return;
            }
            () = wait_cancelled(&mut cancel) => {
                drop(place);
                return;
            }
        };
        drop(place);
        if let Ok(Ok(turn)) = acquired {
            carry(local, first, route, Some(turn), user, held).await;
        }
    }
}

async fn carry(
    local: LocalStream,
    first: Vec<u8>,
    route: Route,
    _turn: Option<OwnedSemaphorePermit>,
    user: u32,
    _held: OwnedSemaphorePermit,
) {
    local.set_nodelay();
    let mut cancel = route.cancel.subscribe();
    if *cancel.borrow() {
        return;
    }
    match &route.upstream {
        Upstream::Tls {
            host,
            port,
            fingerprint,
        } => {
            if let Some(warm) = route.take_warm() {
                pipe(local, first, warm, cancel).await;
                return;
            }
            let config = match &route.tls_config {
                Some(cfg) => Arc::clone(cfg),
                None => match pinned_client_config(fingerprint) {
                    Ok(cfg) => cfg,
                    Err(e) => {
                        tracing::debug!("the relay could not build TLS config: {e}");
                        return;
                    }
                },
            };
            let connected = tokio::select! {
                res = connect_pinned_with(host, *port, config) => res,
                () = wait_cancelled(&mut cancel) => return,
            };
            match connected {
                Ok(tls) => pipe(local, first, tls, cancel).await,
                Err(e) => tracing::debug!("the relay could not reach the daemon over HTTPS: {e}"),
            }
        }
        Upstream::Plain { socket } => {
            let connected = tokio::select! {
                res = connect_plain(socket, user) => res,
                () = wait_cancelled(&mut cancel) => return,
            };
            match connected {
                Ok(plain) => pipe(local, first, plain, cancel).await,
                Err(e) => tracing::debug!("the relay could not reach the port-forward: {e}"),
            }
        }
    }
}

/// Copies both ways:
/// - Upstream EOF/error ends immediately (flushes & shuts down `to_local`).
/// - Local half-close (`up` finishes first) shuts down `to_upstream` within
///   `CLOSE_LIMIT`, then continues draining `down` up to `UPSTREAM_DRAIN_LIMIT`
///   (30 s) or route cancellation so full HTTP responses / WS Close frames arrive.
///
/// `first`, the bytes the token gate read off a TCP connection, goes upstream
/// before anything else is.
async fn pipe(
    local: LocalStream,
    first: Vec<u8>,
    upstream: impl AsyncRead + AsyncWrite + Unpin,
    mut cancel: watch::Receiver<bool>,
) {
    let (mut from_local, mut to_local) = local.into_split();
    let (mut from_upstream, mut to_upstream) = tokio::io::split(upstream);
    let down = async {
        let _ = tokio::io::copy(&mut from_upstream, &mut to_local).await;
        let _ = to_local.shutdown().await;
    };
    let up = async {
        if to_upstream.write_all(&first).await.is_ok() {
            let _ = tokio::io::copy(&mut from_local, &mut to_upstream).await;
        }
        let _ = tokio::time::timeout(CLOSE_LIMIT, to_upstream.shutdown()).await;
    };
    tokio::pin!(down);
    tokio::pin!(up);
    tokio::select! {
        () = &mut down => return,
        () = &mut up => {}
        () = wait_cancelled(&mut cancel) => return,
    }
    tokio::select! {
        () = &mut down => {}
        () = tokio::time::sleep(UPSTREAM_DRAIN_LIMIT) => {}
        () = wait_cancelled(&mut cancel) => {}
    }
}

#[cfg(unix)]
async fn connect_plain(socket: &Path, user: u32) -> io::Result<tokio::net::UnixStream> {
    const ECONNREFUSED_RETRIES: usize = 5;
    const ECONNREFUSED_STEP: Duration = Duration::from_millis(10);

    let deadline = tokio::time::Instant::now() + CONNECT_LIMIT;
    let mut attempts = 0usize;
    let stream = loop {
        let connect = tokio::net::UnixStream::connect(socket);
        match tokio::time::timeout_at(deadline, connect).await {
            Ok(Ok(stream)) => break stream,
            Ok(Err(e))
                if e.kind() == io::ErrorKind::ConnectionRefused
                    && attempts < ECONNREFUSED_RETRIES =>
            {
                attempts += 1;
                if tokio::time::Instant::now() + ECONNREFUSED_STEP >= deadline {
                    return Err(e);
                }
                tokio::time::sleep(ECONNREFUSED_STEP).await;
            }
            Ok(Err(e)) => return Err(e),
            Err(_) => {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "no connection within 5 s",
                ))
            }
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

#[cfg(unix)]
fn this_user() -> u32 {
    ssh_this_user()
}

#[cfg(not(unix))]
fn this_user() -> u32 {
    0
}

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

    async fn through_a_relay_for(user: u32) -> (Vec<u8>, Vec<u8>) {
        let (_dir, socket, received) = stand_in();
        let relay = Relay::start_for(RelayLimits::default(), user)
            .await
            .unwrap();
        relay.set_token(Some("s3cr3t-t0ken".into()));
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

    #[tokio::test]
    async fn a_socket_answered_by_another_user_is_sent_nothing() {
        let (back, received) = through_a_relay_for(this_user().wrapping_add(1)).await;
        assert!(back.is_empty(), "the client was answered");
        assert!(
            received.is_empty(),
            "{} bytes reached the socket",
            received.len()
        );
        let (_, received) = through_a_relay_for(this_user()).await;
        assert!(
            received.starts_with(b"GET /v1/health"),
            "nothing was carried"
        );
    }

    #[test]
    fn tcp_gate_allows_loopback_and_app_preflight_and_rejects_untrusted_origins() {
        for allowed in [
            "smithagents://app",
            "http://localhost:5173",
            "https://127.0.0.1:4242",
            "http://[::1]:8080",
            "http://[::1]",
        ] {
            let req = format!(
                "OPTIONS /v1/health HTTP/1.1\r\nHost: 127.0.0.1\r\nOrigin: {allowed}\r\n\r\n"
            );
            assert!(
                matches!(
                    classify_tcp_head(req.as_bytes(), None),
                    TcpGate::CorsPreflightAllowed(ref o) if o == allowed
                ),
                "expected allowed preflight for {allowed}"
            );
        }

        for rejected in [
            "https://evil.example",
            "tauri://localhost",
            "http://tauri.localhost",
            "https://tauri.localhost",
            "http://localhost:5173/path",
            "http://127.0.0.1@evil.example",
            "http://localhost:0",
            "http://[::1]:99999",
            "http://localhost?x=1",
        ] {
            let req = format!(
                "OPTIONS /v1/health HTTP/1.1\r\nHost: 127.0.0.1\r\nOrigin: {rejected}\r\n\r\n"
            );
            assert!(
                matches!(
                    classify_tcp_head(req.as_bytes(), None),
                    TcpGate::CorsPreflightForbidden
                ),
                "expected forbidden preflight for {rejected}"
            );
        }

        let missing_origin = b"OPTIONS /v1/health HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n";
        assert!(matches!(
            classify_tcp_head(missing_origin, None),
            TcpGate::CorsPreflightForbidden
        ));

        let dup_origin = b"OPTIONS /v1/health HTTP/1.1\r\nHost: 127.0.0.1\r\nOrigin: smithagents://app\r\nOrigin: https://evil.example\r\n\r\n";
        assert!(matches!(
            classify_tcp_head(dup_origin, None),
            TcpGate::CorsPreflightForbidden
        ));
    }
}
