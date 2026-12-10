//! The daemon's HTTPS listener, for `--listen`: the same API as the loopback
//! port, over TLS 1.3 and HTTP/1.1 to a certificate made at each start.
//!
//! The key and the certificate exist in memory only and are never written,
//! logged or formatted: a client trusts the certificate by its
//! [`Fingerprint`], which it reads with the token from the lockfile.
//!
//! Anyone who can reach the port can open a connection, so one without the
//! token is kept short: its handshake gets [`HANDSHAKE_LIMIT`], each request
//! head [`HEAD_LIMIT`], any request without the token ends it after its
//! answer, and one address (an IPv6 /64 counting as one) holds at most
//! [`MAX_PER_ADDRESS`] of the [`MAX_TLS_CONNECTIONS`] slots.

use std::collections::hash_map::Entry;
use std::collections::HashMap;
use std::future::Future;
use std::io;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::pin::Pin;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::task::{Context, Poll};
use std::time::Duration;

use axum::extract::Request;
use axum::http::{header, HeaderValue};
use axum::middleware::Next;
use axum::response::Response;
use axum::Router;
use hyper::server::conn::http1;
use hyper_util::rt::{TokioIo, TokioTimer};
use hyper_util::service::TowerToHyperService;
use rustls::pki_types::{PrivateKeyDer, PrivatePkcs8KeyDer};
use rustls::server::NoServerSessionStorage;
use rustls::ServerConfig;
use smithagents_core::daemon::Fingerprint;
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::watch;
use tokio::task::JoinSet;
use tokio::time::Instant;
use tokio_rustls::server::TlsStream;
use tokio_rustls::TlsAcceptor;

use crate::api::carries_token;

/// How long a connection has to finish its TLS handshake.
pub const HANDSHAKE_LIMIT: Duration = Duration::from_secs(10);
/// How long a request's head (its request line and headers) has to arrive:
/// the first one after the handshake, and each later one on a connection
/// kept alive.
pub const HEAD_LIMIT: Duration = Duration::from_secs(10);
/// TLS connections open at once, handshakes included; a further one is
/// closed as soon as it is accepted.
pub const MAX_TLS_CONNECTIONS: usize = 128;
/// The connections one peer may have open at once, counted by its IPv4
/// address or its IPv6 /64: a quarter of [`MAX_TLS_CONNECTIONS`], so it
/// takes four of them to fill the listener.
pub const MAX_PER_ADDRESS: usize = MAX_TLS_CONNECTIONS / 4;
/// The most a connection's read buffer holds (hyper's default is about
/// 400 KB): a request head longer than this is refused with hyper's 431.
/// A body streams through it.
const READ_BUFFER: usize = 64 * 1024;
/// The warning that the listener is full comes at most this often.
const FULL_WARNING_EVERY: Duration = Duration::from_secs(60);

/// The limits a [`TlsListener`] keeps: the daemon's are [`HANDSHAKE_LIMIT`],
/// [`HEAD_LIMIT`], [`MAX_TLS_CONNECTIONS`] and [`MAX_PER_ADDRESS`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TlsLimits {
    pub handshake: Duration,
    pub head: Duration,
    pub max_open: usize,
    pub max_per_address: usize,
}

#[derive(Debug, thiserror::Error)]
pub enum TlsError {
    #[error("could not make the HTTPS certificate: {0}")]
    Certificate(#[from] rcgen::Error),
    #[error("could not configure HTTPS: {0}")]
    Config(#[from] rustls::Error),
}

/// A new ECDSA P-256 key and self-signed certificate, in memory only: the
/// server configuration (TLS 1.3 only, ALPN `http/1.1`, the aws-lc-rs
/// provider, no session resumed) and the certificate's fingerprint.
///
/// The certificate names nothing a client checks: a client trusts it by its
/// fingerprint alone. No TLS session is stored or resumed, so every
/// connection is a full handshake against this certificate, which a pinning
/// client checks each time, and no stranger's session takes memory.
///
/// The key's bytes: the copy handed to rustls is zeroed by rustls once it
/// has loaded the key (aws-lc-rs's own document is zeroed too), but rcgen's
/// copy inside its `KeyPair` is freed at the end of this function without
/// being zeroed. That is accepted: the live key sits in the configuration
/// for the whole life of the process, beside the token, so whoever can read
/// this process's freed memory can read both anyway.
pub fn make_server_config() -> Result<(Arc<ServerConfig>, Fingerprint), TlsError> {
    let key = rcgen::KeyPair::generate_for(&rcgen::PKCS_ECDSA_P256_SHA256)?;
    let cert = rcgen::CertificateParams::new(Vec::<String>::new())?.self_signed(&key)?;
    let fingerprint = Fingerprint::of_der(cert.der());
    let key = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(key.serialize_der()));
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let mut config = ServerConfig::builder_with_provider(provider)
        .with_protocol_versions(&[&rustls::version::TLS13])?
        .with_no_client_auth()
        .with_single_cert(vec![cert.der().clone()], key)?;
    config.alpn_protocols = vec![b"http/1.1".to_vec()];
    config.session_storage = Arc::new(NoServerSessionStorage {});
    config.send_tls13_tickets = 0;
    Ok((Arc::new(config), fingerprint))
}

/// Serves `app` over HTTP/1.1 on the connections of `listener` until `stop`
/// resolves; then accepts no more, gives up handshakes in progress, and
/// lets each open connection finish what it is doing, as `axum::serve`
/// does: the caller bounds how long that may take.
///
/// Each request head must arrive within the listener's head limit. Every
/// answer to a request that does not carry `token` (by the API's own check,
/// [`carries_token`]) ends its connection, whatever the answer: a stranger
/// gets one per handshake. A request with the token keeps its connection. A
/// connection upgraded to a WebSocket is the WebSocket's from then on: no
/// head limit applies to it and the stop does not wait for it, as on the
/// loopback port. HTTP/2 is not spoken.
pub async fn serve(
    mut listener: TlsListener,
    app: Router,
    token: Arc<str>,
    stop: impl Future<Output = ()> + Send + 'static,
) {
    let app = app.layer(axum::middleware::from_fn(
        move |request: Request, next: Next| {
            let with_token = carries_token(&request, &token);
            close_unless(with_token, request, next)
        },
    ));
    let mut http = http1::Builder::new();
    http.timer(TokioTimer::new())
        .header_read_timeout(listener.head_limit)
        .max_buf_size(READ_BUFFER);
    // Closed at the stop: each connection then shuts down gracefully.
    let (stopping_tx, stopping_rx) = watch::channel(());
    // Each connection's task holds a receiver; the sender sees them all go.
    let (open_tx, open_rx) = watch::channel(());
    tokio::pin!(stop);
    loop {
        let connection = tokio::select! {
            connection = listener.accept() => connection,
            () = &mut stop => break,
        };
        let served = http
            .serve_connection(
                TokioIo::new(connection),
                TowerToHyperService::new(app.clone()),
            )
            .with_upgrades();
        let mut stopping = stopping_rx.clone();
        let open = open_rx.clone();
        tokio::spawn(async move {
            tokio::pin!(served);
            let mut shutting_down = false;
            loop {
                tokio::select! {
                    // How a connection ended, often a stranger's doing, is
                    // not logged.
                    _ = served.as_mut() => break,
                    _ = stopping.changed(), if !shutting_down => {
                        shutting_down = true;
                        served.as_mut().graceful_shutdown();
                    }
                }
            }
            drop(open);
        });
    }
    drop(listener);
    drop(stopping_tx);
    drop(open_rx);
    open_tx.closed().await;
}

/// Answers `request`, and ends its connection after the answer unless it
/// carried the token. It is decided from the request, so no answer, a CORS
/// preflight or a 404 among them, can be one that keeps a stranger's
/// connection.
async fn close_unless(with_token: bool, request: Request, next: Next) -> Response {
    let mut response = next.run(request).await;
    if !with_token {
        response
            .headers_mut()
            .insert(header::CONNECTION, HeaderValue::from_static("close"));
    }
    response
}

/// Hands out connections whose TLS handshake is done, to [`serve`].
///
/// Each handshake runs in a task of its own under `limits.handshake`, and a
/// finished one is handed to `accept`, so a slow handshake never holds the
/// next accept. A connection takes a slot when it is accepted and keeps it
/// until it closes; one accepted while `limits.max_open` are open, or while
/// its address has `limits.max_per_address` open, is closed at once.
/// Handshakes still running when the listener is dropped are given up.
pub struct TlsListener {
    listener: TcpListener,
    acceptor: TlsAcceptor,
    handshake_limit: Duration,
    head_limit: Duration,
    slots: Slots,
    handshakes: JoinSet<Option<TlsConnection>>,
    /// When this listener last said it is full.
    warned_full_at: Option<Instant>,
}

impl TlsListener {
    pub fn new(listener: TcpListener, config: Arc<ServerConfig>, limits: TlsLimits) -> Self {
        Self {
            listener,
            acceptor: TlsAcceptor::from(config),
            handshake_limit: limits.handshake,
            head_limit: limits.head,
            slots: Slots::new(&limits),
            handshakes: JoinSet::new(),
            warned_full_at: None,
        }
    }

    /// The next connection whose handshake is done.
    async fn accept(&mut self) -> TlsConnection {
        loop {
            tokio::select! {
                // Finished handshakes first: before each accept the set
                // holds only handshakes in progress, one per slot taken.
                biased;
                Some(done) = self.handshakes.join_next() => {
                    if let Ok(Some(connection)) = done {
                        return connection;
                    }
                }
                accepted = self.listener.accept() => match accepted {
                    Ok((tcp, peer)) => self.start_handshake(tcp, peer),
                    Err(e) => accept_failed(e).await,
                },
            }
        }
    }

    /// Starts the handshake of a connection just accepted, or closes it when
    /// there is no slot for it.
    fn start_handshake(&mut self, tcp: TcpStream, peer: SocketAddr) {
        let Some(slot) = self.slots.take(peer.ip()) else {
            self.say_full();
            drop(tcp);
            return;
        };
        let handshake = tokio::time::timeout(self.handshake_limit, self.acceptor.accept(tcp));
        self.handshakes.spawn(async move {
            match handshake.await {
                Ok(Ok(stream)) => Some(TlsConnection {
                    stream,
                    _slot: slot,
                }),
                // Failed or given up on: the connection is closed and its
                // slot freed. Nothing is logged of a stranger's attempt.
                Ok(Err(_)) | Err(_) => None,
            }
        });
    }

    /// Warns that connections are being refused, at most once every
    /// [`FULL_WARNING_EVERY`], so a lockout shows in the daemon's log. It
    /// names no peer.
    fn say_full(&mut self) {
        let now = Instant::now();
        if full_warning_due(self.warned_full_at, now) {
            self.warned_full_at = Some(now);
            tracing::warn!("the HTTPS listener is full; closing new connections");
        }
    }
}

/// Whether the warning that the listener is full, last given at `last`, is
/// due again at `now`.
fn full_warning_due(last: Option<Instant>, now: Instant) -> bool {
    last.is_none_or(|last| now.duration_since(last) >= FULL_WARNING_EVERY)
}

/// As axum's own TCP listener does: a connection that went away before it
/// was accepted is nothing; any other failure (no file descriptor left, for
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
    tracing::error!("HTTPS accept failed: {e}");
    tokio::time::sleep(Duration::from_secs(1)).await;
}

/// What a peer's connections are counted under.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Counted {
    /// An IPv4 address.
    V4(Ipv4Addr),
    /// An IPv6 network: the first 64 bits of the address, the rest zero.
    V6Network(Ipv6Addr),
}

/// An IPv4 peer counts as its address, and so does one written as IPv6
/// (`::ffff:a.b.c.d`); any other IPv6 peer counts as its /64, since one
/// network holds 2^64 addresses.
fn counted_as(peer: IpAddr) -> Counted {
    match peer.to_canonical() {
        IpAddr::V4(v4) => Counted::V4(v4),
        IpAddr::V6(v6) => Counted::V6Network(Ipv6Addr::from(u128::from(v6) & (u128::MAX << 64))),
    }
}

/// The connections open, in all and for each address or network.
#[derive(Default)]
struct Open {
    all: usize,
    by_address: HashMap<Counted, usize>,
}

/// A listener's slots: at most `max_open` connections, and at most
/// `max_per_address` from one address or IPv6 network ([`counted_as`]).
#[derive(Clone)]
struct Slots {
    open: Arc<Mutex<Open>>,
    max_open: usize,
    max_per_address: usize,
}

impl Slots {
    fn new(limits: &TlsLimits) -> Self {
        Self {
            open: Arc::default(),
            max_open: limits.max_open,
            max_per_address: limits.max_per_address,
        }
    }

    /// A slot for a connection from `peer`, or `None` when every slot is
    /// taken or its address or network has its share.
    fn take(&self, peer: IpAddr) -> Option<Slot> {
        let address = counted_as(peer);
        let mut open = lock(&self.open);
        let from_address = open.by_address.get(&address).copied().unwrap_or(0);
        if open.all >= self.max_open || from_address >= self.max_per_address {
            return None;
        }
        open.all += 1;
        *open.by_address.entry(address).or_insert(0) += 1;
        Some(Slot {
            open: Arc::clone(&self.open),
            address,
        })
    }

    /// The slots taken.
    #[cfg(test)]
    fn open(&self) -> usize {
        lock(&self.open).all
    }
}

/// One connection's place in [`Slots`], given back when it is dropped.
struct Slot {
    open: Arc<Mutex<Open>>,
    address: Counted,
}

impl Drop for Slot {
    fn drop(&mut self) {
        let mut open = lock(&self.open);
        open.all -= 1;
        if let Entry::Occupied(mut count) = open.by_address.entry(self.address) {
            *count.get_mut() -= 1;
            if *count.get() == 0 {
                count.remove();
            }
        }
    }
}

/// The counts stay right whatever panicked while holding them: nothing
/// does but arithmetic.
fn lock(open: &Mutex<Open>) -> MutexGuard<'_, Open> {
    open.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A connection of a [`TlsListener`] whose handshake is done. It holds its
/// slot until it is dropped.
pub struct TlsConnection {
    stream: TlsStream<TcpStream>,
    _slot: Slot,
}

impl AsyncRead for TlsConnection {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        Pin::new(&mut self.get_mut().stream).poll_read(cx, buf)
    }
}

impl AsyncWrite for TlsConnection {
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.get_mut().stream).poll_write(cx, buf)
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.get_mut().stream).poll_flush(cx)
    }

    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.get_mut().stream).poll_shutdown(cx)
    }

    fn poll_write_vectored(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        bufs: &[io::IoSlice<'_>],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.get_mut().stream).poll_write_vectored(cx, bufs)
    }

    fn is_write_vectored(&self) -> bool {
        self.stream.is_write_vectored()
    }
}

#[cfg(test)]
mod tests {
    use std::net::{Ipv4Addr, Ipv6Addr};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Mutex;

    use axum::extract::ws::{WebSocket, WebSocketUpgrade};
    use axum::http::StatusCode;
    use axum::routing::{get, post};
    use futures::{SinkExt as _, StreamExt as _};
    use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
    use rustls::crypto::{verify_tls12_signature, verify_tls13_signature, CryptoProvider};
    use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
    use rustls::{ClientConfig, DigitallySignedStruct, HandshakeKind, SignatureScheme};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::sync::mpsc;
    use tokio_rustls::client;
    use tokio_rustls::TlsConnector;
    use tokio_tungstenite::tungstenite;
    use tokio_tungstenite::tungstenite::client::IntoClientRequest as _;

    use super::*;
    use crate::api::{serve_socket, Liveness};
    use crate::events::EventBus;

    /// Pings every 250 ms; an events socket silent for 1 s is closed. The
    /// limit leaves room for a stall of half a second on the one test thread
    /// that runs both the server and the client.
    const QUICK: Liveness = Liveness {
        ping_every: Duration::from_millis(250),
        silence_limit: Duration::from_secs(1),
    };
    /// Far longer than anything here should take; only guards against a hang.
    const PATIENCE: Duration = Duration::from_secs(15);
    /// A head limit for the tests that wait it out.
    const SHORT_HEAD: Duration = Duration::from_millis(300);
    /// The token [`serve_test_app`] serves with.
    const TOKEN: &str = "test-token";

    /// The daemon's limits, with `max_open` slots, all of which one address
    /// may hold.
    fn limits(max_open: usize) -> TlsLimits {
        TlsLimits {
            handshake: HANDSHAKE_LIMIT,
            head: HEAD_LIMIT,
            max_open,
            max_per_address: max_open,
        }
    }

    /// Trusts only the certificate whose fingerprint is `pinned`, and keeps
    /// the end-entity certificate it was shown.
    #[derive(Debug)]
    struct Pinned {
        pinned: Fingerprint,
        shown: Mutex<Option<Vec<u8>>>,
        provider: Arc<CryptoProvider>,
    }

    impl ServerCertVerifier for Pinned {
        fn verify_server_cert(
            &self,
            end_entity: &CertificateDer<'_>,
            _intermediates: &[CertificateDer<'_>],
            _server_name: &ServerName<'_>,
            _ocsp_response: &[u8],
            _now: UnixTime,
        ) -> Result<ServerCertVerified, rustls::Error> {
            *self.shown.lock().unwrap() = Some(end_entity.to_vec());
            if Fingerprint::of_der(end_entity) == self.pinned {
                Ok(ServerCertVerified::assertion())
            } else {
                Err(rustls::Error::General("not the pinned certificate".into()))
            }
        }

        fn verify_tls12_signature(
            &self,
            message: &[u8],
            cert: &CertificateDer<'_>,
            dss: &DigitallySignedStruct,
        ) -> Result<HandshakeSignatureValid, rustls::Error> {
            verify_tls12_signature(
                message,
                cert,
                dss,
                &self.provider.signature_verification_algorithms,
            )
        }

        fn verify_tls13_signature(
            &self,
            message: &[u8],
            cert: &CertificateDer<'_>,
            dss: &DigitallySignedStruct,
        ) -> Result<HandshakeSignatureValid, rustls::Error> {
            verify_tls13_signature(
                message,
                cert,
                dss,
                &self.provider.signature_verification_algorithms,
            )
        }

        fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
            self.provider
                .signature_verification_algorithms
                .supported_schemes()
        }
    }

    /// A client speaking only `versions` and offering ALPN `http/1.1`, that
    /// trusts only the certificate whose fingerprint is `pinned`. It keeps
    /// rustls's default session store, so it offers to resume a session
    /// whenever it holds one.
    fn client_config(
        pinned: &Fingerprint,
        versions: &[&'static rustls::SupportedProtocolVersion],
    ) -> (Arc<ClientConfig>, Arc<Pinned>) {
        let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
        let verifier = Arc::new(Pinned {
            pinned: pinned.clone(),
            shown: Mutex::new(None),
            provider: Arc::clone(&provider),
        });
        let mut config = ClientConfig::builder_with_provider(provider)
            .with_protocol_versions(versions)
            .unwrap()
            .dangerous()
            .with_custom_certificate_verifier(verifier.clone())
            .with_no_client_auth();
        config.alpn_protocols = vec![b"http/1.1".to_vec()];
        (Arc::new(config), verifier)
    }

    async fn connect(
        port: u16,
        config: Arc<ClientConfig>,
    ) -> io::Result<client::TlsStream<TcpStream>> {
        let exchange = async {
            let tcp = TcpStream::connect(("127.0.0.1", port)).await?;
            let name = ServerName::try_from("127.0.0.1").unwrap();
            TlsConnector::from(config).connect(name, tcp).await
        };
        tokio::time::timeout(PATIENCE, exchange)
            .await
            .expect("the handshake neither ended nor failed")
    }

    /// A TLS 1.3 connection to `port` that trusts only `pinned`.
    async fn connect_13(port: u16, pinned: &Fingerprint) -> client::TlsStream<TcpStream> {
        let (config, _) = client_config(pinned, &[&rustls::version::TLS13]);
        connect(port, config).await.expect("the handshake failed")
    }

    /// A listener on 127.0.0.1 with `limits` and a certificate of its own,
    /// accepting in a task: each connection it hands out is sent on the
    /// channel and stays open while the test holds it. Its slots are
    /// returned to be counted.
    async fn listen(
        limits: TlsLimits,
    ) -> (
        u16,
        Fingerprint,
        Slots,
        mpsc::UnboundedReceiver<TlsConnection>,
    ) {
        let (config, fingerprint) = make_server_config().unwrap();
        let tcp = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let port = tcp.local_addr().unwrap().port();
        let mut listener = TlsListener::new(tcp, config, limits);
        let slots = listener.slots.clone();
        let (tx, rx) = mpsc::unbounded_channel();
        tokio::spawn(async move {
            loop {
                let connection = listener.accept().await;
                if tx.send(connection).is_err() {
                    return;
                }
            }
        });
        (port, fingerprint, slots, rx)
    }

    /// `/ok` answers 200, `/refused` 401 as the token check does, `/ws` is a
    /// WebSocket that echoes text, `/upload` answers the length of the body
    /// it read, and `/events` is the daemon's events socket over a bus of
    /// its own, with [`QUICK`] liveness.
    fn test_app() -> Router {
        async fn echo(mut socket: WebSocket) {
            while let Some(Ok(message)) = socket.recv().await {
                if socket.send(message).await.is_err() {
                    return;
                }
            }
        }
        let bus = EventBus::new(16);
        let clients = Arc::new(AtomicUsize::new(0));
        Router::new()
            .route("/ok", get(|| async { "ok" }))
            .route("/refused", get(|| async { StatusCode::UNAUTHORIZED }))
            .route(
                "/ws",
                get(|ws: WebSocketUpgrade| async { ws.on_upgrade(echo) }),
            )
            .route(
                "/upload",
                post(|body: axum::body::Bytes| async move { body.len().to_string() }),
            )
            .route(
                "/events",
                get(move |ws: WebSocketUpgrade| {
                    let (bus, clients) = (bus.clone(), Arc::clone(&clients));
                    async move {
                        let sub = bus.subscribe(None).unwrap();
                        ws.on_upgrade(move |socket| serve_socket(socket, sub, clients, QUICK))
                    }
                }),
            )
    }

    /// [`serve`] of [`test_app`] on a listener with `limits`, never stopped.
    async fn serve_test_app(limits: TlsLimits) -> (u16, Fingerprint, Slots) {
        let (config, fingerprint) = make_server_config().unwrap();
        let tcp = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let port = tcp.local_addr().unwrap().port();
        let listener = TlsListener::new(tcp, config, limits);
        let slots = listener.slots.clone();
        tokio::spawn(serve(
            listener,
            test_app(),
            Arc::from(TOKEN),
            std::future::pending(),
        ));
        (port, fingerprint, slots)
    }

    async fn next(accepted: &mut mpsc::UnboundedReceiver<TlsConnection>) -> TlsConnection {
        tokio::time::timeout(PATIENCE, accepted.recv())
            .await
            .expect("the listener handed out no connection")
            .expect("the listener stopped")
    }

    /// What a plain TCP connection to `port` that sends nothing reads first.
    async fn first_read(port: u16, within: Duration) -> io::Result<usize> {
        let mut tcp = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        let mut buf = [0u8; 16];
        tokio::time::timeout(within, tcp.read(&mut buf))
            .await
            .expect("the connection stayed open")
    }

    /// Everything `stream` reads until it is closed, which must happen
    /// within `within`. A close without TLS's close_notify counts.
    async fn until_closed(stream: &mut (impl AsyncRead + Unpin), within: Duration) -> Vec<u8> {
        let read_all = async {
            let mut got = Vec::new();
            let mut buf = [0u8; 256];
            loop {
                match stream.read(&mut buf).await {
                    Ok(0) | Err(_) => return got,
                    Ok(n) => got.extend_from_slice(&buf[..n]),
                }
            }
        };
        tokio::time::timeout(within, read_all)
            .await
            .expect("the connection stayed open")
    }

    /// A GET of `path` that keeps its connection, with `token` as its
    /// bearer token when one is given.
    async fn send_get(stream: &mut (impl AsyncWrite + Unpin), path: &str, token: Option<&str>) {
        let mut request = format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1\r\n");
        if let Some(token) = token {
            request.push_str(&format!("Authorization: Bearer {token}\r\n"));
        }
        request.push_str("\r\n");
        stream.write_all(request.as_bytes()).await.unwrap();
        stream.flush().await.unwrap();
    }

    /// One response read off a connection that stays open: its status, its
    /// header lines in lowercase, and its body.
    async fn read_response(stream: &mut (impl AsyncRead + Unpin)) -> (u16, Vec<String>, String) {
        let read = async {
            let mut head = Vec::new();
            while !head.ends_with(b"\r\n\r\n") {
                head.push(stream.read_u8().await.unwrap());
            }
            let head = String::from_utf8(head).unwrap().to_ascii_lowercase();
            let mut lines = head.split("\r\n").filter(|line| !line.is_empty());
            let status = lines
                .next()
                .unwrap()
                .split(' ')
                .nth(1)
                .unwrap()
                .parse()
                .unwrap();
            let headers: Vec<String> = lines.map(str::to_owned).collect();
            let length = headers
                .iter()
                .find_map(|line| line.strip_prefix("content-length: "))
                .map_or(0, |n| n.parse().unwrap());
            let mut body = vec![0u8; length];
            stream.read_exact(&mut body).await.unwrap();
            (status, headers, String::from_utf8(body).unwrap())
        };
        tokio::time::timeout(PATIENCE, read)
            .await
            .expect("no response")
    }

    /// Waits until every slot of `slots` is free again.
    async fn all_free(slots: &Slots) {
        let deadline = Instant::now() + PATIENCE;
        while slots.open() != 0 {
            assert!(
                Instant::now() < deadline,
                "{} slots still taken",
                slots.open()
            );
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    #[tokio::test]
    async fn the_certificate_shown_is_the_fingerprint() {
        let (port, fingerprint, _slots, mut accepted) = listen(limits(2)).await;
        let (config, verifier) = client_config(&fingerprint, &[&rustls::version::TLS13]);
        let client = connect(port, config).await.expect("the handshake failed");
        let _server = next(&mut accepted).await;

        let shown = verifier
            .shown
            .lock()
            .unwrap()
            .clone()
            .expect("no certificate shown");
        assert!(
            Fingerprint::of_der(&shown) == fingerprint,
            "the certificate shown is not the fingerprint's"
        );
        let presented = client.get_ref().1.peer_certificates().unwrap();
        assert_eq!(presented.len(), 1, "one self-signed certificate");
        assert!(
            presented[0].as_ref() == shown.as_slice(),
            "the verifier was shown another certificate than the one presented"
        );

        // A client pinned to another certificate does not get through.
        let (config, _) =
            client_config(&Fingerprint::of_der(b"another"), &[&rustls::version::TLS13]);
        assert!(connect(port, config).await.is_err());
        // Each start makes a new one.
        assert!(make_server_config().unwrap().1 != fingerprint);
    }

    #[tokio::test]
    async fn only_tls_13_with_http_11_is_spoken() {
        let (port, fingerprint, _slots, mut accepted) = listen(limits(2)).await;

        let (config, _) = client_config(&fingerprint, &[&rustls::version::TLS12]);
        assert!(
            connect(port, config).await.is_err(),
            "a TLS 1.2 handshake succeeded"
        );

        let client = connect_13(port, &fingerprint).await;
        let state = client.get_ref().1;
        assert_eq!(
            state.protocol_version(),
            Some(rustls::ProtocolVersion::TLSv1_3)
        );
        assert_eq!(state.alpn_protocol(), Some(&b"http/1.1"[..]));
        let _server = next(&mut accepted).await;
    }

    #[tokio::test]
    async fn http_2_is_not_spoken() {
        let (port, fingerprint, _slots) = serve_test_app(limits(2)).await;
        let mut client = connect_13(port, &fingerprint).await;
        // The HTTP/2 preface by prior knowledge, and an empty SETTINGS frame.
        client
            .write_all(b"PRI * HTTP/2.0\r\n\r\nSM\r\n\r\n\0\0\0\x04\0\0\0\0\0")
            .await
            .unwrap();
        client.flush().await.unwrap();
        let answer = until_closed(&mut client, PATIENCE).await;
        assert!(
            answer.is_empty() || answer.starts_with(b"HTTP/1.1 "),
            "{:?}",
            &answer[..answer.len().min(16)]
        );
    }

    #[tokio::test]
    async fn connections_beyond_the_limit_are_closed() {
        let limits = limits(2);
        let (port, fingerprint, _slots, mut accepted) = listen(limits).await;
        let mut first = connect_13(port, &fingerprint).await;
        let mut first_server = next(&mut accepted).await;
        let _second = connect_13(port, &fingerprint).await;
        let _second_server = next(&mut accepted).await;

        // Both slots are taken: a third connection is closed at once, well
        // before its handshake could have been given up on.
        let third = first_read(port, limits.handshake / 2).await;
        assert!(matches!(third, Ok(0)), "{third:?}");

        // The first one closes, and its slot is free again.
        first.shutdown().await.unwrap();
        drop(first);
        let mut buf = [0u8; 16];
        let end = tokio::time::timeout(PATIENCE, first_server.read(&mut buf))
            .await
            .expect("the server never saw the close");
        assert!(matches!(end, Ok(0)), "{end:?}");
        drop(first_server);
        let mut third = connect_13(port, &fingerprint).await;
        let mut third_server = next(&mut accepted).await;

        // It carries bytes both ways.
        third.write_all(b"ping").await.unwrap();
        third.flush().await.unwrap();
        let mut got = [0u8; 4];
        third_server.read_exact(&mut got).await.unwrap();
        assert_eq!(&got, b"ping");
        third_server.write_all(b"pong").await.unwrap();
        third_server.flush().await.unwrap();
        third.read_exact(&mut got).await.unwrap();
        assert_eq!(&got, b"pong");
    }

    #[tokio::test]
    async fn one_address_holds_at_most_its_share_of_the_slots() {
        let limits = TlsLimits {
            max_per_address: 2,
            ..limits(3)
        };
        let (port, fingerprint, slots, mut accepted) = listen(limits).await;
        let first = connect_13(port, &fingerprint).await;
        let first_server = next(&mut accepted).await;
        let _second = connect_13(port, &fingerprint).await;
        let _second_server = next(&mut accepted).await;

        // A slot is free, but not for this address.
        assert_eq!(slots.open(), 2);
        let third = first_read(port, limits.handshake / 2).await;
        assert!(matches!(third, Ok(0)), "{third:?}");

        // Its count is freed when one of its connections closes.
        drop(first);
        drop(first_server);
        assert_eq!(slots.open(), 1);
        let _third = connect_13(port, &fingerprint).await;
        let _third_server = next(&mut accepted).await;
        assert_eq!(slots.open(), 2);
    }

    #[test]
    fn slots_are_counted_per_address() {
        let slots = Slots::new(&TlsLimits {
            max_per_address: 2,
            ..limits(3)
        });
        let one = IpAddr::V4(Ipv4Addr::new(192, 0, 2, 1));
        let other = IpAddr::V4(Ipv4Addr::new(192, 0, 2, 2));
        let a = slots.take(one).expect("a first slot");
        let b = slots.take(one).expect("a second slot");
        assert!(slots.take(one).is_none(), "a third for the same address");
        // The same address written as IPv6 is the same address.
        let mapped = IpAddr::V6(Ipv4Addr::new(192, 0, 2, 1).to_ipv6_mapped());
        assert!(slots.take(mapped).is_none(), "the address in IPv6 form");
        // Another address is still served, up to the total.
        let c = slots.take(other).expect("a slot for another address");
        assert!(
            slots.take(IpAddr::V6(Ipv6Addr::LOCALHOST)).is_none(),
            "beyond the total"
        );
        assert_eq!(slots.open(), 3);

        drop(a);
        let a = slots.take(mapped).expect("the address's count was freed");
        drop((a, b, c));
        assert_eq!(slots.open(), 0);
        assert!(slots.open.lock().unwrap().by_address.is_empty());
    }

    fn v6(text: &str) -> IpAddr {
        IpAddr::V6(text.parse().unwrap())
    }

    #[test]
    fn an_ipv6_peer_counts_as_its_network() {
        // One /64.
        assert_eq!(
            counted_as(v6("2001:db8::1")),
            counted_as(v6("2001:db8::ffff:ffff:ffff:ffff"))
        );
        assert_eq!(
            counted_as(v6("2001:db8:0:7:1:2:3:4")),
            counted_as(v6("2001:db8:0:7::"))
        );
        // Different /64s, however close.
        assert_ne!(
            counted_as(v6("2001:db8::1")),
            counted_as(v6("2001:db8:0:1::1"))
        );
        assert_ne!(counted_as(v6("2001:db8::1")), counted_as(v6("2001:db9::1")));
        // An IPv4 address written as IPv6 counts with its IPv4 address.
        let v4 = Ipv4Addr::new(192, 0, 2, 1);
        assert_eq!(
            counted_as(v6("::ffff:192.0.2.1")),
            counted_as(IpAddr::V4(v4))
        );
        assert_eq!(counted_as(IpAddr::V4(v4)), Counted::V4(v4));
        assert_ne!(
            counted_as(IpAddr::V4(v4)),
            counted_as(IpAddr::V4(Ipv4Addr::new(192, 0, 2, 2)))
        );
        // The two loopbacks each count as themselves.
        assert_eq!(
            counted_as(IpAddr::V4(Ipv4Addr::LOCALHOST)),
            Counted::V4(Ipv4Addr::LOCALHOST)
        );
        assert_ne!(
            counted_as(IpAddr::V6(Ipv6Addr::LOCALHOST)),
            counted_as(IpAddr::V4(Ipv4Addr::LOCALHOST))
        );
        assert_eq!(
            counted_as(IpAddr::V6(Ipv6Addr::LOCALHOST)),
            counted_as(v6("::1"))
        );
    }

    #[test]
    fn one_ipv6_network_holds_at_most_its_share_of_the_slots() {
        let slots = Slots::new(&TlsLimits {
            max_per_address: 2,
            ..limits(8)
        });
        let _a = slots.take(v6("2001:db8::1")).expect("a first slot");
        let _b = slots.take(v6("2001:db8::2")).expect("a second slot");
        assert!(
            slots.take(v6("2001:db8::ffff:1")).is_none(),
            "a third address of the same /64"
        );
        let _c = slots
            .take(v6("2001:db8:0:1::1"))
            .expect("a slot for another /64");
        assert_eq!(slots.open(), 3);
    }

    #[test]
    fn a_quarter_of_the_slots_is_the_most_one_address_holds() {
        assert_eq!(MAX_PER_ADDRESS, 32);
        assert_eq!(MAX_PER_ADDRESS * 4, MAX_TLS_CONNECTIONS);
    }

    #[test]
    fn the_relay_carries_no_more_than_one_address_may_hold() {
        assert!(smithagents_client::remote::RelayLimits::default().tls_carried <= MAX_PER_ADDRESS);
    }

    #[tokio::test]
    async fn a_slow_handshake_does_not_hold_the_next() {
        let limits = limits(2);
        let (port, fingerprint, _slots, mut accepted) = listen(limits).await;
        // Accepted first, it sends nothing: its handshake waits.
        let _silent = TcpStream::connect(("127.0.0.1", port)).await.unwrap();

        let next_one = async {
            let client = connect_13(port, &fingerprint).await;
            (client, next(&mut accepted).await)
        };
        let _next_one = tokio::time::timeout(limits.handshake / 2, next_one)
            .await
            .expect("the next handshake waited for the slow one");
        // The waiting handshake holds a slot too.
        let third = first_read(port, limits.handshake / 2).await;
        assert!(matches!(third, Ok(0)), "{third:?}");
    }

    #[tokio::test]
    async fn a_handshake_that_does_not_come_is_given_up() {
        let limits = TlsLimits {
            handshake: Duration::from_millis(200),
            ..limits(2)
        };
        let (port, _fingerprint, slots, _accepted) = listen(limits).await;

        // Room for a stall; it still ends as soon as the listener gives up.
        let silent = first_read(port, Duration::from_secs(10)).await;
        assert!(matches!(silent, Ok(0)), "{silent:?}");
        all_free(&slots).await;
    }

    #[tokio::test]
    async fn a_connection_that_sends_no_request_is_closed_after_the_head_limit() {
        let limits = TlsLimits {
            head: SHORT_HEAD,
            ..limits(2)
        };
        let (port, fingerprint, slots) = serve_test_app(limits).await;
        let mut client = connect_13(port, &fingerprint).await;
        let handshaken = Instant::now();
        let answer = until_closed(&mut client, PATIENCE).await;
        assert!(answer.is_empty(), "{answer:?}");
        assert!(
            handshaken.elapsed() >= SHORT_HEAD,
            "closed before the head limit"
        );
        all_free(&slots).await;
    }

    #[tokio::test]
    async fn a_head_sent_slower_than_the_limit_is_cut() {
        let limits = TlsLimits {
            head: SHORT_HEAD,
            ..limits(2)
        };
        let (port, fingerprint, slots) = serve_test_app(limits).await;
        let client = connect_13(port, &fingerprint).await;
        let (mut reading, mut writing) = tokio::io::split(client);
        // Sent whole, it would take far longer than the head limit.
        let head = format!(
            "GET /ok HTTP/1.1\r\nHost: 127.0.0.1\r\nX-Pad: {}\r\n\r\n",
            "a".repeat(200)
        );
        let sent = Arc::new(AtomicUsize::new(0));
        let counted = Arc::clone(&sent);
        let writer = tokio::spawn(async move {
            for byte in head.bytes() {
                if writing.write_all(&[byte]).await.is_err() || writing.flush().await.is_err() {
                    return;
                }
                counted.fetch_add(1, Ordering::SeqCst);
                tokio::time::sleep(SHORT_HEAD / 6).await;
            }
        });

        let answer = until_closed(&mut reading, PATIENCE).await;
        writer.abort();
        assert!(
            answer.is_empty(),
            "answered: {:?}",
            String::from_utf8_lossy(&answer)
        );
        assert!(
            sent.load(Ordering::SeqCst) < 200,
            "the head was sent whole before the cut"
        );
        all_free(&slots).await;
    }

    #[tokio::test]
    async fn a_kept_alive_connection_idle_past_the_limit_is_closed() {
        let limits = TlsLimits {
            head: SHORT_HEAD,
            ..limits(2)
        };
        let (port, fingerprint, slots) = serve_test_app(limits).await;
        let mut client = connect_13(port, &fingerprint).await;
        // Taken before the request: the server arms the next head's deadline
        // only after its answer, so the close cannot come sooner than this
        // plus the limit.
        let asked = Instant::now();
        send_get(&mut client, "/ok", Some(TOKEN)).await;
        let (status, headers, body) = read_response(&mut client).await;
        assert_eq!((status, body.as_str()), (200, "ok"));
        assert!(
            !headers.iter().any(|h| h == "connection: close"),
            "{headers:?}"
        );

        // The next request's head never comes.
        let rest = until_closed(&mut client, PATIENCE).await;
        assert!(rest.is_empty(), "{rest:?}");
        assert!(
            asked.elapsed() >= SHORT_HEAD,
            "closed before the head limit"
        );
        all_free(&slots).await;
    }

    #[tokio::test]
    async fn a_request_without_the_token_ends_its_connection_whatever_its_answer() {
        let limits = limits(2);
        let (port, fingerprint, slots) = serve_test_app(limits).await;
        // `/ok` answers anyone; `/refused` is refused; neither request
        // carries the valid token.
        for (path, token, answer) in [
            ("/ok", None, 200),
            ("/ok", Some("wrong-token"), 200),
            ("/refused", None, 401),
            ("/refused", Some("test-token-but-longer"), 401),
        ] {
            let mut client = connect_13(port, &fingerprint).await;
            send_get(&mut client, path, token).await;
            let (status, headers, _) = read_response(&mut client).await;
            assert_eq!(status, answer, "{path} {token:?}");
            assert!(
                headers.iter().any(|h| h == "connection: close"),
                "{path} {token:?}: {headers:?}"
            );
            // Closed well before the head limit could have closed it.
            let rest = until_closed(&mut client, limits.head / 2).await;
            assert!(rest.is_empty(), "{path} {token:?}: {rest:?}");
        }
        all_free(&slots).await;
    }

    #[tokio::test]
    async fn a_request_with_the_token_keeps_its_connection() {
        let (port, fingerprint, slots) = serve_test_app(limits(2)).await;
        let mut client = connect_13(port, &fingerprint).await;
        for path in ["/ok", "/refused", "/ok"] {
            send_get(&mut client, path, Some(TOKEN)).await;
            let (status, headers, _) = read_response(&mut client).await;
            assert_eq!(status, if path == "/ok" { 200 } else { 401 }, "{path}");
            assert!(
                !headers.iter().any(|h| h == "connection: close"),
                "{path}: {headers:?}"
            );
        }
        assert_eq!(slots.open(), 1);
    }

    #[tokio::test]
    async fn a_websocket_outlives_the_head_limit() {
        let limits = TlsLimits {
            head: Duration::from_millis(200),
            ..limits(2)
        };
        let (port, fingerprint, slots) = serve_test_app(limits).await;
        let client = connect_13(port, &fingerprint).await;
        let mut request = "ws://127.0.0.1/ws".into_client_request().unwrap();
        request
            .headers_mut()
            .insert("authorization", format!("Bearer {TOKEN}").parse().unwrap());
        let (mut ws, _) =
            tokio::time::timeout(PATIENCE, tokio_tungstenite::client_async(request, client))
                .await
                .expect("the WebSocket did not open")
                .unwrap();

        tokio::time::sleep(limits.head * 3).await;
        ws.send(tungstenite::Message::text("still here"))
            .await
            .unwrap();
        let echoed = tokio::time::timeout(PATIENCE, ws.next())
            .await
            .expect("no echo")
            .expect("the WebSocket ended")
            .unwrap();
        assert_eq!(echoed, tungstenite::Message::text("still here"));
        // It still holds its slot.
        assert_eq!(slots.open(), 1);
    }

    #[tokio::test]
    async fn no_session_is_resumed() {
        let (port, fingerprint, _slots) = serve_test_app(limits(2)).await;
        let (config, verifier) = client_config(&fingerprint, &[&rustls::version::TLS13]);
        let mut first = connect(port, Arc::clone(&config)).await.unwrap();
        // Reading an answer takes in any session ticket sent after the
        // handshake.
        send_get(&mut first, "/ok", Some(TOKEN)).await;
        assert_eq!(read_response(&mut first).await.0, 200);
        drop(first);

        *verifier.shown.lock().unwrap() = None;
        let second = connect(port, config).await.unwrap();
        assert_eq!(
            second.get_ref().1.handshake_kind(),
            Some(HandshakeKind::Full)
        );
        assert!(
            verifier.shown.lock().unwrap().is_some(),
            "the certificate was not checked again"
        );
    }

    // The warning itself, logged once and naming no peer, is tested in
    // tests/tls_full_warning.rs, alone in its binary: see there why.

    #[test]
    fn the_full_warning_comes_at_most_once_a_minute() {
        let start = Instant::now();
        assert!(full_warning_due(None, start));
        assert!(!full_warning_due(Some(start), start));
        assert!(!full_warning_due(
            Some(start),
            start + Duration::from_secs(59)
        ));
        assert!(full_warning_due(
            Some(start),
            start + Duration::from_secs(60)
        ));
    }

    #[tokio::test]
    async fn a_head_larger_than_the_read_buffer_is_refused_by_hyper() {
        let (port, fingerprint, slots) = serve_test_app(limits(2)).await;
        let mut client = connect_13(port, &fingerprint).await;
        // Exactly the buffer's size and not yet ended, so the server has read
        // every byte sent when it refuses.
        let start = format!(
            "GET /ok HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer {TOKEN}\r\nX-Pad: "
        );
        let mut head = start.into_bytes();
        head.resize(READ_BUFFER, b'a');
        client.write_all(&head).await.unwrap();
        client.flush().await.unwrap();
        let (status, _, _) = read_response(&mut client).await;
        assert_eq!(status, 431);
        let rest = until_closed(&mut client, PATIENCE).await;
        assert!(rest.is_empty(), "{rest:?}");
        all_free(&slots).await;
    }

    #[tokio::test]
    async fn a_body_larger_than_the_read_buffer_streams_through() {
        let (port, fingerprint, _slots) = serve_test_app(limits(2)).await;
        let mut client = connect_13(port, &fingerprint).await;
        let body = vec![b'b'; READ_BUFFER * 3];
        let head = format!(
            "POST /upload HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer {TOKEN}\r\n\
             Content-Length: {}\r\n\r\n",
            body.len()
        );
        client.write_all(head.as_bytes()).await.unwrap();
        client.write_all(&body).await.unwrap();
        client.flush().await.unwrap();
        let (status, _, answer) = read_response(&mut client).await;
        assert_eq!((status, answer), (200, body.len().to_string()));
    }

    #[tokio::test]
    async fn a_silent_events_socket_gives_back_its_slot() {
        let (port, fingerprint, slots) = serve_test_app(limits(2)).await;
        let started = Instant::now();
        let client = connect_13(port, &fingerprint).await;
        let mut request = "ws://127.0.0.1/events".into_client_request().unwrap();
        request
            .headers_mut()
            .insert("authorization", format!("Bearer {TOKEN}").parse().unwrap());
        // Opened, then never read: no pong ever comes back.
        let _silent =
            tokio::time::timeout(PATIENCE, tokio_tungstenite::client_async(request, client))
                .await
                .expect("the WebSocket did not open")
                .unwrap();
        assert_eq!(slots.open(), 1);
        all_free(&slots).await;
        assert!(
            started.elapsed() >= QUICK.silence_limit,
            "closed before the silence limit"
        );
    }
}
