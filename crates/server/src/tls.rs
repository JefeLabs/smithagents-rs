//! The daemon's HTTPS listener, for `--listen`: the same API as the loopback
//! port, over TLS 1.3 to a certificate made at each start.
//!
//! The key and the certificate exist in memory only and are never written,
//! logged or formatted: a client trusts the certificate by its
//! [`Fingerprint`], which it reads with the token from the lockfile.

use std::io;
use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::Duration;

use rustls::pki_types::{PrivateKeyDer, PrivatePkcs8KeyDer};
use rustls::ServerConfig;
use smithagents_core::daemon::Fingerprint;
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use tokio::task::JoinSet;
use tokio_rustls::server::TlsStream;
use tokio_rustls::TlsAcceptor;

/// How long a connection has to finish its TLS handshake.
pub const HANDSHAKE_LIMIT: Duration = Duration::from_secs(10);
/// TLS connections open at once, handshakes included; a further one is
/// closed as soon as it is accepted.
pub const MAX_TLS_CONNECTIONS: usize = 128;

/// The limits a [`TlsListener`] keeps: the daemon's are [`HANDSHAKE_LIMIT`]
/// and [`MAX_TLS_CONNECTIONS`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TlsLimits {
    pub handshake: Duration,
    pub max_open: usize,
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
/// provider) and the certificate's fingerprint.
///
/// The certificate names nothing a client checks: a client trusts it by its
/// fingerprint alone.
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
    Ok((Arc::new(config), fingerprint))
}

/// An [`axum::serve::Listener`] that hands out connections whose TLS
/// handshake is done.
///
/// Each handshake runs in a task of its own under `limits.handshake`, and a
/// finished one is handed to [`accept`](axum::serve::Listener::accept), so a
/// slow handshake never holds the next accept. A connection takes a slot
/// when it is accepted and keeps it until it closes; one accepted while
/// `limits.max_open` are open is closed at once. Handshakes still running
/// when the listener is dropped are given up.
pub struct TlsListener {
    listener: TcpListener,
    acceptor: TlsAcceptor,
    handshake_limit: Duration,
    slots: Arc<Semaphore>,
    handshakes: JoinSet<Option<(TlsConnection, SocketAddr)>>,
}

impl TlsListener {
    pub fn new(listener: TcpListener, config: Arc<ServerConfig>, limits: TlsLimits) -> Self {
        Self {
            listener,
            acceptor: TlsAcceptor::from(config),
            handshake_limit: limits.handshake,
            slots: Arc::new(Semaphore::new(limits.max_open)),
            handshakes: JoinSet::new(),
        }
    }

    /// Starts the handshake of a connection just accepted, or closes it when
    /// every slot is taken.
    fn start_handshake(&mut self, tcp: TcpStream, addr: SocketAddr) {
        let Ok(slot) = Arc::clone(&self.slots).try_acquire_owned() else {
            drop(tcp);
            return;
        };
        let handshake = tokio::time::timeout(self.handshake_limit, self.acceptor.accept(tcp));
        self.handshakes.spawn(async move {
            match handshake.await {
                Ok(Ok(stream)) => Some((
                    TlsConnection {
                        stream,
                        _slot: slot,
                    },
                    addr,
                )),
                // Failed or given up on: the connection is closed and its
                // slot freed. Nothing is logged of a stranger's attempt.
                Ok(Err(_)) | Err(_) => None,
            }
        });
    }
}

impl axum::serve::Listener for TlsListener {
    type Io = TlsConnection;
    type Addr = SocketAddr;

    async fn accept(&mut self) -> (Self::Io, Self::Addr) {
        loop {
            tokio::select! {
                accepted = self.listener.accept() => match accepted {
                    Ok((tcp, addr)) => self.start_handshake(tcp, addr),
                    Err(e) => accept_failed(e).await,
                },
                Some(done) = self.handshakes.join_next() => {
                    if let Ok(Some(connection)) = done {
                        return connection;
                    }
                }
            }
        }
    }

    fn local_addr(&self) -> io::Result<Self::Addr> {
        self.listener.local_addr()
    }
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

/// A connection of a [`TlsListener`] whose handshake is done. It holds its
/// slot until it is dropped.
pub struct TlsConnection {
    stream: TlsStream<TcpStream>,
    _slot: OwnedSemaphorePermit,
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
    use std::sync::Mutex;

    use axum::serve::Listener as _;
    use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
    use rustls::crypto::{verify_tls12_signature, verify_tls13_signature, CryptoProvider};
    use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
    use rustls::{ClientConfig, DigitallySignedStruct, SignatureScheme};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::sync::mpsc;
    use tokio_rustls::client;
    use tokio_rustls::TlsConnector;

    use super::*;

    /// Far longer than anything here should take; only guards against a hang.
    const PATIENCE: Duration = Duration::from_secs(15);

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
    /// trusts only the certificate whose fingerprint is `pinned`.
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
    /// channel and stays open while the test holds it.
    async fn listen(
        limits: TlsLimits,
    ) -> (u16, Fingerprint, mpsc::UnboundedReceiver<TlsConnection>) {
        let (config, fingerprint) = make_server_config().unwrap();
        let tcp = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let port = tcp.local_addr().unwrap().port();
        let mut listener = TlsListener::new(tcp, config, limits);
        let (tx, rx) = mpsc::unbounded_channel();
        tokio::spawn(async move {
            loop {
                let (connection, _) = listener.accept().await;
                if tx.send(connection).is_err() {
                    return;
                }
            }
        });
        (port, fingerprint, rx)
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

    #[tokio::test]
    async fn the_certificate_shown_is_the_fingerprint() {
        let limits = TlsLimits {
            handshake: HANDSHAKE_LIMIT,
            max_open: 2,
        };
        let (port, fingerprint, mut accepted) = listen(limits).await;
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
        let limits = TlsLimits {
            handshake: HANDSHAKE_LIMIT,
            max_open: 2,
        };
        let (port, fingerprint, mut accepted) = listen(limits).await;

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
    async fn connections_beyond_the_limit_are_closed() {
        let limits = TlsLimits {
            handshake: Duration::from_secs(10),
            max_open: 2,
        };
        let (port, fingerprint, mut accepted) = listen(limits).await;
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
    async fn a_slow_handshake_does_not_hold_the_next() {
        let limits = TlsLimits {
            handshake: Duration::from_secs(10),
            max_open: 2,
        };
        let (port, fingerprint, mut accepted) = listen(limits).await;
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
            max_open: 2,
        };
        let (port, fingerprint, mut accepted) = listen(limits).await;

        let silent = first_read(port, Duration::from_secs(2)).await;
        assert!(matches!(silent, Ok(0)), "{silent:?}");

        // Its slot is free again: both slots take a connection.
        let _a = connect_13(port, &fingerprint).await;
        let _a_server = next(&mut accepted).await;
        let _b = connect_13(port, &fingerprint).await;
        let _b_server = next(&mut accepted).await;
    }
}
