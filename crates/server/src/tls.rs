//! The daemon's HTTPS listener, for `--listen`: the same API as the loopback
//! port, over TLS 1.3 and HTTP/1.1 to a certificate made at each start.
//!
//! The key and the certificate exist in memory only and are never written,
//! logged or formatted: a client trusts the certificate by its
//! [`Fingerprint`], which it reads with the token from the lockfile.
//!
//! Anyone who can reach the port can open a connection, so one without the
//! token is kept short: its handshake gets [`HANDSHAKE_LIMIT`], each request
//! head [`HEAD_LIMIT`], a request refused for lack of the token ends it, and
//! one address holds at most [`MAX_PER_ADDRESS`] of the
//! [`MAX_TLS_CONNECTIONS`] slots.

use std::collections::hash_map::Entry;
use std::collections::HashMap;
use std::future::Future;
use std::io;
use std::net::{IpAddr, SocketAddr};
use std::pin::Pin;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::task::{Context, Poll};
use std::time::Duration;

use axum::http::{header, HeaderValue, StatusCode};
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

/// How long a connection has to finish its TLS handshake.
pub const HANDSHAKE_LIMIT: Duration = Duration::from_secs(10);
/// How long a request's head (its request line and headers) has to arrive:
/// the first one after the handshake, and each later one on a connection
/// kept alive.
pub const HEAD_LIMIT: Duration = Duration::from_secs(10);
/// TLS connections open at once, handshakes included; a further one is
/// closed as soon as it is accepted.
pub const MAX_TLS_CONNECTIONS: usize = 128;
/// The connections one peer address may have open at once: half of
/// [`MAX_TLS_CONNECTIONS`], so one stranger cannot take them all.
pub const MAX_PER_ADDRESS: usize = MAX_TLS_CONNECTIONS / 2;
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
/// Each request head must arrive within the listener's head limit, and a
/// request refused for lack of the token gets `Connection: close` with its
/// 401. A connection upgraded to a WebSocket is the WebSocket's from then
/// on: no head limit applies to it and the stop does not wait for it, as on
/// the loopback port. HTTP/2 is not spoken.
pub async fn serve(
    mut listener: TlsListener,
    app: Router,
    stop: impl Future<Output = ()> + Send + 'static,
) {
    let app = app.layer(axum::middleware::map_response(close_after_refusal));
    let mut http = http1::Builder::new();
    http.timer(TokioTimer::new())
        .header_read_timeout(listener.head_limit);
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

/// A request refused for lack of a valid token (the only 401 the API
/// answers) ends its connection after the answer.
async fn close_after_refusal(mut response: Response) -> Response {
    if response.status() == StatusCode::UNAUTHORIZED {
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

/// The connections open, in all and from each address.
#[derive(Default)]
struct Open {
    all: usize,
    by_address: HashMap<IpAddr, usize>,
}

/// A listener's slots: at most `max_open` connections, and at most
/// `max_per_address` from one address.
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
    /// taken or its address has its share. An IPv4 address written as IPv6
    /// counts as itself.
    fn take(&self, peer: IpAddr) -> Option<Slot> {
        let address = peer.to_canonical();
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
    address: IpAddr,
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
    use axum::routing::get;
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

    use super::*;

    /// Far longer than anything here should take; only guards against a hang.
    const PATIENCE: Duration = Duration::from_secs(15);
    /// A head limit for the tests that wait it out.
    const SHORT_HEAD: Duration = Duration::from_millis(300);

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

    /// `/ok` answers 200, `/refused` 401 as the token check does, and `/ws`
    /// is a WebSocket that echoes text.
    fn test_app() -> Router {
        async fn echo(mut socket: WebSocket) {
            while let Some(Ok(message)) = socket.recv().await {
                if socket.send(message).await.is_err() {
                    return;
                }
            }
        }
        Router::new()
            .route("/ok", get(|| async { "ok" }))
            .route("/refused", get(|| async { StatusCode::UNAUTHORIZED }))
            .route(
                "/ws",
                get(|ws: WebSocketUpgrade| async { ws.on_upgrade(echo) }),
            )
    }

    /// [`serve`] of [`test_app`] on a listener with `limits`, never stopped.
    async fn serve_test_app(limits: TlsLimits) -> (u16, Fingerprint, Slots) {
        let (config, fingerprint) = make_server_config().unwrap();
        let tcp = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let port = tcp.local_addr().unwrap().port();
        let listener = TlsListener::new(tcp, config, limits);
        let slots = listener.slots.clone();
        tokio::spawn(serve(listener, test_app(), std::future::pending()));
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

    async fn send_get(stream: &mut (impl AsyncWrite + Unpin), path: &str) {
        let request = format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n");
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

        let silent = first_read(port, Duration::from_secs(2)).await;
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
        send_get(&mut client, "/ok").await;
        let (status, headers, body) = read_response(&mut client).await;
        assert_eq!((status, body.as_str()), (200, "ok"));
        assert!(
            !headers.iter().any(|h| h == "connection: close"),
            "{headers:?}"
        );

        // The next request's head never comes.
        let answered = Instant::now();
        let rest = until_closed(&mut client, PATIENCE).await;
        assert!(rest.is_empty(), "{rest:?}");
        assert!(
            answered.elapsed() >= SHORT_HEAD,
            "closed before the head limit"
        );
        all_free(&slots).await;
    }

    #[tokio::test]
    async fn a_refused_request_is_answered_then_closed() {
        let limits = limits(2);
        let (port, fingerprint, slots) = serve_test_app(limits).await;
        let mut client = connect_13(port, &fingerprint).await;
        send_get(&mut client, "/ok").await;
        let (status, headers, _) = read_response(&mut client).await;
        assert_eq!(status, 200);
        assert!(
            !headers.iter().any(|h| h == "connection: close"),
            "{headers:?}"
        );

        // The same connection, kept alive, then refused.
        send_get(&mut client, "/refused").await;
        let (status, headers, _) = read_response(&mut client).await;
        assert_eq!(status, 401);
        assert!(
            headers.iter().any(|h| h == "connection: close"),
            "{headers:?}"
        );
        let rest = until_closed(&mut client, limits.head / 2).await;
        assert!(rest.is_empty(), "{rest:?}");
        all_free(&slots).await;
    }

    #[tokio::test]
    async fn a_websocket_outlives_the_head_limit() {
        let limits = TlsLimits {
            head: Duration::from_millis(200),
            ..limits(2)
        };
        let (port, fingerprint, slots) = serve_test_app(limits).await;
        let client = connect_13(port, &fingerprint).await;
        let (mut ws, _) = tokio::time::timeout(
            PATIENCE,
            tokio_tungstenite::client_async("ws://127.0.0.1/ws", client),
        )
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
        send_get(&mut first, "/ok").await;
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

    /// A log writer that keeps everything written to it.
    #[derive(Clone, Default)]
    struct Captured(Arc<Mutex<Vec<u8>>>);

    impl io::Write for Captured {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(bytes);
            Ok(bytes.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    #[tokio::test]
    async fn a_full_listener_says_so_once_and_names_no_peer() {
        let captured = Captured::default();
        let writer = captured.clone();
        let subscriber = tracing_subscriber::fmt()
            .with_max_level(tracing::Level::TRACE)
            .with_writer(move || writer.clone())
            .finish();
        let _logging = tracing::subscriber::set_default(subscriber);

        // Full for every address, then full for one address.
        for limits in [
            limits(1),
            TlsLimits {
                max_per_address: 1,
                ..limits(3)
            },
        ] {
            let (port, fingerprint, _slots, mut accepted) = listen(limits).await;
            let _held = connect_13(port, &fingerprint).await;
            let _held_server = next(&mut accepted).await;
            for _ in 0..2 {
                let refused = first_read(port, limits.handshake / 2).await;
                assert!(matches!(refused, Ok(0)), "{refused:?}");
            }
        }

        let log = String::from_utf8(captured.0.lock().unwrap().clone()).unwrap();
        let warnings = log
            .lines()
            .filter(|line| line.contains("the HTTPS listener is full; closing new connections"))
            .count();
        assert_eq!(warnings, 2, "once per listener; log:\n{log}");
        assert!(!log.contains("127.0.0.1"), "a peer is named; log:\n{log}");
    }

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
}
