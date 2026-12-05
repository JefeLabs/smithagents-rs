//! The pinned connection: TLS 1.3 to a daemon's HTTPS listener, trusting
//! the one certificate whose SHA-256 is the fingerprint read with the token
//! from the daemon's lockfile.

use std::fmt;
use std::io;
use std::net::Ipv4Addr;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::client::Resumption;
use rustls::crypto::{verify_tls13_signature, CryptoProvider, WebPkiSupportedAlgorithms};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{
    CertificateError, ClientConfig, DigitallySignedStruct, Error, OtherError, PeerIncompatible,
    SignatureScheme,
};
use smithagents_core::daemon::Fingerprint;
use socket2::{SockRef, TcpKeepalive};
use tokio::net::TcpStream;
use tokio_rustls::client::TlsStream;
use tokio_rustls::TlsConnector;

/// How long the TCP connection may take to open.
pub(super) const CONNECT_LIMIT: Duration = Duration::from_secs(5);
/// How long the TLS handshake may take once connected: as long as the
/// daemon gives one.
const HANDSHAKE_LIMIT: Duration = Duration::from_secs(10);

/// Why [`connect_pinned`] failed. No variant carries the fingerprint.
#[derive(Debug, thiserror::Error)]
pub enum PinError {
    /// The TCP connection was refused, the address could not be reached,
    /// or no connection came within 5 s.
    #[error("could not connect: {0}")]
    Unreachable(io::Error),
    /// The peer showed a certificate whose SHA-256 is not the fingerprint,
    /// or showed the pinned one but could not sign the handshake with its
    /// key: it is not the daemon.
    #[error("the certificate does not match")]
    Mismatch,
    /// The connection ended or was reset before the handshake finished: a
    /// daemon's HTTPS listener that is full (or holds this address's share)
    /// closes one as soon as it accepts it. HTTPS cannot be reached.
    #[error("the connection was closed")]
    Closed,
    /// Something that is not this TLS 1.3 server answered (it speaks no TLS
    /// 1.3, or no TLS at all), or the handshake did not end within 10 s.
    #[error("the TLS handshake failed: {0}")]
    Handshake(io::Error),
}

/// An idle connection is probed after this long without traffic.
const KEEPALIVE_IDLE: Duration = Duration::from_secs(30);
/// Then a probe this often...
const KEEPALIVE_EVERY: Duration = Duration::from_secs(10);
/// ...and this many unanswered ones end the connection.
const KEEPALIVE_PROBES: u32 = 3;

static PROVIDER: OnceLock<Arc<CryptoProvider>> = OnceLock::new();

fn crypto_provider() -> &'static Arc<CryptoProvider> {
    PROVIDER.get_or_init(|| Arc::new(rustls::crypto::aws_lc_rs::default_provider()))
}

/// Strips surrounding `[` / `]` from a bracketed IPv6 literal before
/// `TcpStream::connect((host, port))`.
pub(super) fn bare_host(host: &str) -> &str {
    host.strip_prefix('[')
        .and_then(|h| h.strip_suffix(']'))
        .unwrap_or(host)
}

/// Builds a pinned TLS 1.3 `ClientConfig` once per route/fingerprint.
pub(super) fn pinned_client_config(
    fingerprint: &Fingerprint,
) -> Result<Arc<ClientConfig>, PinError> {
    let provider = Arc::clone(crypto_provider());
    let verifier = Arc::new(PinnedCertificate::new(
        fingerprint.clone(),
        provider.signature_verification_algorithms,
    ));
    client_config(provider, verifier).map_err(|e| PinError::Handshake(io::Error::other(e)))
}

/// TCP to host:port (5 s), then a TLS 1.3 handshake (10 s, ALPN http/1.1)
/// accepted only when the certificate's SHA-256 is `fingerprint` and the
/// handshake's signature verifies against that certificate.
pub async fn connect_pinned(
    host: &str,
    port: u16,
    fingerprint: &Fingerprint,
) -> Result<TlsStream<TcpStream>, PinError> {
    let config = pinned_client_config(fingerprint)?;
    connect_pinned_with(host, port, config).await
}

/// [`connect_pinned`] using a pre-built `Arc<ClientConfig>`.
pub(super) async fn connect_pinned_with(
    host: &str,
    port: u16,
    config: Arc<ClientConfig>,
) -> Result<TlsStream<TcpStream>, PinError> {
    let bare = bare_host(host);
    let tcp = match tokio::time::timeout(CONNECT_LIMIT, TcpStream::connect((bare, port))).await {
        Ok(Ok(tcp)) => tcp,
        Ok(Err(e)) => return Err(PinError::Unreachable(e)),
        Err(_) => {
            let late = io::Error::new(io::ErrorKind::TimedOut, "no connection within 5 s");
            return Err(PinError::Unreachable(late));
        }
    };
    let _ = tcp.set_nodelay(true);
    let probes = TcpKeepalive::new()
        .with_time(KEEPALIVE_IDLE)
        .with_interval(KEEPALIVE_EVERY)
        .with_retries(KEEPALIVE_PROBES);
    if let Err(e) = SockRef::from(&tcp).set_tcp_keepalive(&probes) {
        tracing::debug!("could not set TCP keepalive on a pinned connection: {e}");
    }
    let handshake = TlsConnector::from(config).connect(unused_name(), tcp);
    match tokio::time::timeout(HANDSHAKE_LIMIT, handshake).await {
        Ok(Ok(tls)) => Ok(tls),
        Ok(Err(ref e)) if is_pin_refused(e) => Err(PinError::Mismatch),
        Ok(Err(e)) if ended(&e) => Err(PinError::Closed),
        Ok(Err(e)) => Err(PinError::Handshake(e)),
        Err(_) => {
            let late = io::Error::new(io::ErrorKind::TimedOut, "no handshake within 10 s");
            Err(PinError::Handshake(late))
        }
    }
}

/// Marker error returned from [`PinnedCertificate`] when the peer's certificate
/// or signature does not match the pinned fingerprint.
#[derive(Debug)]
struct PinRefused;

impl fmt::Display for PinRefused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("pinned certificate verification refused the peer")
    }
}

impl std::error::Error for PinRefused {}

fn is_pin_refused(err: &io::Error) -> bool {
    let mut current: Option<&(dyn std::error::Error + 'static)> = err
        .get_ref()
        .map(|e| e as &(dyn std::error::Error + 'static));
    while let Some(e) = current {
        if let Some(rustls_err) = e.downcast_ref::<Error>() {
            if matches!(
                rustls_err,
                Error::InvalidCertificate(CertificateError::Other(other))
                    if other.0.downcast_ref::<PinRefused>().is_some()
            ) {
                return true;
            }
        }
        current = e.source();
    }
    false
}

/// Whether a failed handshake's error says the connection ended or was
/// reset (rather than that the peer said something that is not TLS 1.3).
fn ended(e: &io::Error) -> bool {
    matches!(
        e.kind(),
        io::ErrorKind::UnexpectedEof
            | io::ErrorKind::ConnectionReset
            | io::ErrorKind::ConnectionAborted
            | io::ErrorKind::BrokenPipe
    )
}

/// TLS 1.3 only, ALPN `http/1.1`, `provider`, `verifier` as the only trust,
/// no session resumed and no name sent.
fn client_config(
    provider: Arc<CryptoProvider>,
    verifier: Arc<PinnedCertificate>,
) -> Result<Arc<ClientConfig>, Error> {
    let mut config = ClientConfig::builder_with_provider(provider)
        .with_protocol_versions(&[&rustls::version::TLS13])?
        .dangerous()
        .with_custom_certificate_verifier(verifier)
        .with_no_client_auth();
    config.alpn_protocols = vec![b"http/1.1".to_vec()];
    config.resumption = Resumption::disabled();
    config.enable_sni = false;
    Ok(Arc::new(config))
}

/// The name rustls is given for the server.
fn unused_name() -> ServerName<'static> {
    ServerName::IpAddress(std::net::IpAddr::from(Ipv4Addr::LOCALHOST).into())
}

/// Accepts the one certificate whose SHA-256 is the fingerprint, from a
/// peer that signs the handshake with that certificate's key.
#[derive(Debug)]
struct PinnedCertificate {
    fingerprint: Fingerprint,
    algorithms: WebPkiSupportedAlgorithms,
}

impl PinnedCertificate {
    fn new(fingerprint: Fingerprint, algorithms: WebPkiSupportedAlgorithms) -> Self {
        Self {
            fingerprint,
            algorithms,
        }
    }

    fn is_pinned(&self, certificate: &CertificateDer<'_>) -> bool {
        Fingerprint::of_der(certificate) == self.fingerprint
    }

    fn not_pinned(&self) -> Error {
        Error::InvalidCertificate(CertificateError::Other(OtherError(Arc::new(PinRefused))))
    }
}

impl ServerCertVerifier for PinnedCertificate {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, Error> {
        if self.is_pinned(end_entity) {
            Ok(ServerCertVerified::assertion())
        } else {
            Err(self.not_pinned())
        }
    }

    fn verify_tls12_signature(
        &self,
        _message: &[u8],
        _cert: &CertificateDer<'_>,
        _dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        Err(Error::PeerIncompatible(
            PeerIncompatible::ServerTlsVersionIsDisabledByOurConfig,
        ))
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        if !self.is_pinned(cert) {
            return Err(self.not_pinned());
        }
        verify_tls13_signature(message, cert, dss, &self.algorithms).map_err(|_| self.not_pinned())
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.algorithms.supported_schemes()
    }
}
