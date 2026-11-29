//! The pinned connection: TLS 1.3 to a daemon's HTTPS listener, trusting
//! the one certificate whose SHA-256 is the fingerprint read with the token
//! from the daemon's lockfile.
//!
//! The pin is the whole trust. The daemon's certificate is self-signed and
//! names nothing, so no WebPKI or platform policy is applied (any would
//! refuse it): names, dates and the system's root certificates play no
//! part. The handshake's signature is still verified against the pinned
//! certificate's key, with aws-lc-rs's TLS 1.3 algorithms, so a peer that
//! shows the certificate without holding its key is refused too.
//!
//! Nothing is written on the connection before [`connect_pinned`] returns
//! it, which is only after a handshake that passed the pin: a peer that
//! fails it gets no byte of a request.

use std::io;
use std::net::Ipv4Addr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::client::Resumption;
use rustls::crypto::{verify_tls13_signature, CryptoProvider, WebPkiSupportedAlgorithms};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{
    CertificateError, ClientConfig, DigitallySignedStruct, Error, PeerIncompatible, SignatureScheme,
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

/// An idle connection is probed after this long without traffic, so a
/// remote that vanished (asleep, a changed network) is noticed: the system
/// then reports the connection dead, which ends whatever is carried on it.
const KEEPALIVE_IDLE: Duration = Duration::from_secs(30);
/// Then a probe this often...
const KEEPALIVE_EVERY: Duration = Duration::from_secs(10);
/// ...and this many unanswered ones end the connection.
const KEEPALIVE_PROBES: u32 = 3;

/// TCP to host:port (5 s), then a TLS 1.3 handshake (10 s, ALPN http/1.1)
/// accepted only when the certificate's SHA-256 is `fingerprint` and the
/// handshake's signature verifies against that certificate. Names, dates and
/// the system's roots play no part.
///
/// No TLS session is resumed: every connection is a full handshake whose
/// certificate is checked against the pin. The connection is kept alive by
/// TCP probes: idle 30 s, then one every 10 s, three unanswered end it.
pub async fn connect_pinned(
    host: &str,
    port: u16,
    fingerprint: &Fingerprint,
) -> Result<TlsStream<TcpStream>, PinError> {
    // One provider for the configuration and the verifier's algorithms.
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let verifier = Arc::new(PinnedCertificate::new(
        fingerprint.clone(),
        provider.signature_verification_algorithms,
    ));
    let config = client_config(provider, Arc::clone(&verifier))
        .map_err(|e| PinError::Handshake(io::Error::other(e)))?;
    let tcp = match tokio::time::timeout(CONNECT_LIMIT, TcpStream::connect((host, port))).await {
        Ok(Ok(tcp)) => tcp,
        Ok(Err(e)) => return Err(PinError::Unreachable(e)),
        Err(_) => {
            let late = io::Error::new(io::ErrorKind::TimedOut, "no connection within 5 s");
            return Err(PinError::Unreachable(late));
        }
    };
    // Requests and the events socket's frames are small: none waits for an
    // acknowledgement of the one before.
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
        Ok(Err(_)) if verifier.refused() => Err(PinError::Mismatch),
        Ok(Err(e)) if ended(&e) => Err(PinError::Closed),
        Ok(Err(e)) => Err(PinError::Handshake(e)),
        Err(_) => {
            let late = io::Error::new(io::ErrorKind::TimedOut, "no handshake within 10 s");
            Err(PinError::Handshake(late))
        }
    }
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

/// TLS 1.3 only, ALPN `http/1.1`, `provider` (aws-lc-rs, named by the
/// caller: never a process default), `verifier` as the only trust, no
/// session resumed and no name sent.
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

/// The name rustls is given for the server. Names play no part: none is
/// sent (SNI is off), no session is kept under it, and the verifier ignores
/// it, so a fixed one serves every host.
fn unused_name() -> ServerName<'static> {
    ServerName::IpAddress(std::net::IpAddr::from(Ipv4Addr::LOCALHOST).into())
}

/// Accepts the one certificate whose SHA-256 is the fingerprint, from a
/// peer that signs the handshake with that certificate's key, and
/// remembers when it refused the peer, so [`connect_pinned`] can tell a
/// peer that is not the daemon from a handshake that failed otherwise.
///
/// Its `Debug` shows no digit of the fingerprint ([`Fingerprint`]'s is
/// redacted).
#[derive(Debug)]
struct PinnedCertificate {
    fingerprint: Fingerprint,
    algorithms: WebPkiSupportedAlgorithms,
    refused: AtomicBool,
}

impl PinnedCertificate {
    /// `algorithms`: those of the provider the configuration is built with.
    fn new(fingerprint: Fingerprint, algorithms: WebPkiSupportedAlgorithms) -> Self {
        Self {
            fingerprint,
            algorithms,
            refused: AtomicBool::new(false),
        }
    }

    fn is_pinned(&self, certificate: &CertificateDer<'_>) -> bool {
        Fingerprint::of_der(certificate) == self.fingerprint
    }

    /// `error`, having noted that the peer was refused.
    fn refuse(&self, error: Error) -> Error {
        self.refused.store(true, Ordering::SeqCst);
        error
    }

    /// Whether the peer was refused: another certificate, or one it could
    /// not sign for.
    fn refused(&self) -> bool {
        self.refused.load(Ordering::SeqCst)
    }

    fn not_pinned(&self) -> Error {
        self.refuse(Error::InvalidCertificate(
            CertificateError::ApplicationVerificationFailure,
        ))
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

    /// Never called (only TLS 1.3 is offered), and refuses if it were.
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

    /// The signature must verify against the pinned certificate's key. rustls
    /// hands this the certificate it just gave [`Self::verify_server_cert`];
    /// it is checked against the pin again so this check stands on its own.
    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        if !self.is_pinned(cert) {
            return Err(self.not_pinned());
        }
        verify_tls13_signature(message, cert, dss, &self.algorithms).map_err(|e| self.refuse(e))
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.algorithms.supported_schemes()
    }
}
