//! Connecting to a daemon on another machine, every time the link connects.
//!
//! A [`Connector`] keeps one [`Relay`] for its whole life, so the app finds
//! the daemon at the same loopback port across reconnects and across
//! restarts of the daemon. Each [`Connector::connect`] runs the design's six
//! steps:
//!
//! 1. **Again, if possible.** After a connect that succeeded over pinned
//!    HTTPS: health through the relay as it stands, with the token of that
//!    connect (5 s). The same pid answering, with this app's version and
//!    protocol: done, with no SSH. Anything else goes on to step 2, which
//!    reads the lockfile again: another daemon of the home (it restarted: its
//!    certificate is new, so the relay sends the old one's port nothing, or
//!    the old port is closed), a port that cannot be reached any more, or
//!    the lockfile's pid answering with another version or protocol.
//!
//!    After a connect that succeeded over a port-forward, nothing proves who
//!    answers the remote's port: when the daemon is gone, any process there
//!    can take its port and answer health with its pid, version and
//!    protocol. So the relay carries nothing while step 2 checks, and the
//!    forward is kept only when the check finds a running daemon with the
//!    same pid at the same port: then health through it (5 s), as step 6.
//!    Anything else (another daemon, none, a forward whose `ssh` died or
//!    whose connection hangs) goes on to step 4, with the lockfile just read.
//! 2. **Check** over SSH ([`Remote::check`]).
//! 3. **Decide.** No daemon there: NotInstalled; one that cannot be used:
//!    Unusable; another version or protocol ([`version_order`]): Older or
//!    Newer; this app's, not running: [`Remote::start`], whose failure is
//!    returned as it is (a daemon still starting after the start's 10 s is
//!    `DidNotStart { exit: None }`: the link decides when to ask again);
//!    running: its lockfile.
//! 4. **The address** for HTTPS, when the runtime has HTTPS and the
//!    lockfile a `tls` entry: `https_address`, else [`Remote::route`]'s host.
//!    A machine reached through another one skips HTTPS.
//! 5. **The path.** One pinned connection ([`connect_pinned`]) to the
//!    address and the lockfile's HTTPS port. It passes: the relay carries to
//!    HTTPS. It fails: an SSH port-forward to the daemon's loopback port, and
//!    the reason ([`ForwardReason`]). No HTTPS for the runtime, or none in
//!    the running daemon: the forward too. The token is sent on no path that
//!    failed: the pin is checked before any byte of a request.
//! 6. **Health** through the relay (5 s): the pid must be the lockfile's,
//!    and the version and protocol this app's (another one is Older or
//!    Newer; a version that is not one, [`DaemonVersion::is_version`], is
//!    an answer that is not this daemon's health, and nothing of it is kept).
//!    On HTTPS, a failure tries the forward. When the forward fails
//!    too with an answer or a closed connection, the lockfile is read again
//!    once, from step 2: the daemon may have restarted after the check (its
//!    new token is not the one read, and its old ports are closed). A
//!    failure after that, or no answer in time, is NotAnswering, counted
//!    over the connects in a row and reset by a success.
//!
//! **The forward.** One is opened afresh whenever step 5 or 6 picks it.
//! The relay is switched to it before the forward before goes (and switched
//! to HTTPS before a forward is let go of), so the relay never carries to a
//! socket that was removed: a path in a shared temporary folder that was let
//! go of could be taken by another program. A connect that fails, or is
//! dropped before it ends, leaves the relay with no upstream and holds no
//! forward (and no daemon it knows: the next connect runs every step).
//! Dropping the Connector stops the relay, then the forward.
//!
//! **Between connects.** Neither the relay nor the forward notices that the
//! daemon behind a forward is gone: the forward's `ssh` lives on, and its
//! socket refuses only when nothing listens on the remote's port. The link
//! notices (its events stream ends) and calls [`Connector::pause`] at once,
//! before it waits to connect again: from then on the relay carries nothing
//! to the forward, whose remote port any process there may have taken.
//!
//! **A question.** [`Connector::ask`] runs steps 4 to 6 for a lockfile read
//! elsewhere (an install's check of the machine) and says what version
//! answers, refusing none; whatever its ending, it keeps nothing it opened.
//!
//! Nothing here logs or shows the token, the fingerprint or a forward's
//! socket path.

use std::fmt;
use std::io;
use std::sync::Arc;
use std::time::Duration;

use smithagents_core::daemon::{DaemonInfo, DaemonToken, DaemonVersion, HostInfo};

use super::check::{version_order, DaemonFound, VersionOrder};
use super::error::RemoteError;
use super::ops::Remote;
use super::pin::{connect_pinned_with, pinned_client_config, PinError};
use super::relay::{Relay, Upstream};
use super::ssh::{Forward, Route};
use crate::api::Client;
use crate::error::ClientError;
use smithagents_core::daemon::Health;

/// Why the relay carries to an SSH port-forward rather than to HTTPS.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ForwardReason {
    /// The runtime always uses the forward. `still_listens` is the HTTPS
    /// port the running daemon's lockfile names, when it was started with
    /// `--listen` (with HTTPS chosen then): the choice takes effect at its
    /// next start, and until then it listens there. A number read over SSH,
    /// nothing else of the lockfile.
    Always { still_listens: Option<u16> },
    /// The running daemon was started without `--listen`.
    NoHttps,
    /// The machine is reached through another one (`ssh -G` names a
    /// `proxyjump` or a `proxycommand`): `host` may not be reachable from
    /// this computer.
    Proxied { host: String },
    /// The HTTPS port cannot be reached: refused, unreachable, closed before
    /// its handshake ended (a daemon's listener that is full closes one at
    /// accept), or silent through it.
    Unreachable { host: String, port: u16 },
    /// The HTTPS port is answered by something other than this runtime's
    /// daemon: another certificate, or no TLS 1.3.
    Impostor { host: String, port: u16 },
}

impl ForwardReason {
    /// What a log says of it: "always", "no HTTPS", "proxied", "unreachable", "impostor".
    /// Never its host, which names a machine.
    pub fn logged(&self) -> &'static str {
        match self {
            Self::Always { .. } => "always",
            Self::NoHttps => "no HTTPS",
            Self::Proxied { .. } => "proxied",
            Self::Unreachable { .. } => "unreachable",
            Self::Impostor { .. } => "impostor",
        }
    }
}

/// How the relay reaches the daemon.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PathInUse {
    Https { host: String, port: u16 },
    PortForward(ForwardReason),
}

/// A connect that succeeded.
///
/// `client` is new at every connect: the link drops the client of the
/// connect before, and its events socket. Their connections may be carried
/// on an upstream the relay has left (a switch of the relay's upstream
/// leaves the connections it carries as they are), or hold a token the
/// daemon no longer takes.
pub struct Connected {
    /// A client on the relay: http://127.0.0.1:<relay port>, the daemon's token.
    pub client: Client,
    pub token: DaemonToken,
    pub pid: u32,
    pub path: PathInUse,
    /// The machine the daemon runs on, as its health said.
    pub host: Option<HostInfo>,
}

/// It shows no token (the client's `Debug` and the token's hide it), and
/// not the host, whose home names a user.
impl fmt::Debug for Connected {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Connected")
            .field("client", &self.client)
            .field("token", &self.token)
            .field("pid", &self.pid)
            .field("path", &self.path)
            .finish_non_exhaustive()
    }
}

/// The limits a [`Connector`] keeps. [`Connector::start`] uses the
/// default: one health request through the relay within 5 s.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ConnectLimits {
    /// How long one health request through the relay may take.
    pub health: Duration,
}

impl Default for ConnectLimits {
    fn default() -> Self {
        Self {
            health: Duration::from_secs(5),
        }
    }
}

/// What the link to a daemon on another machine connects with: the
/// [`Remote`], the version this app needs, the relay, the daemon of the last
/// connect, the forward the relay carries to, and the connects in a row
/// whose daemon did not answer. See the module's documentation for the
/// steps.
pub struct Connector {
    remote: Arc<dyn Remote>,
    expected: DaemonVersion,
    limits: ConnectLimits,
    /// Declared before `forward`: when the Connector goes, the relay stops
    /// carrying before the forward is let go of.
    relay: Option<Relay>,
    /// The daemon and the path of the last connect, while it succeeded.
    known: Option<Known>,
    /// The forward the relay carries to, when it carries to one.
    forward: Option<Forward>,
    /// Connects in a row whose daemon did not answer on any path.
    not_answering: u32,
}

/// The daemon a connect found, and the path it took.
struct Known {
    info: DaemonInfo,
    path: PathInUse,
}

/// It shows the relay's port and how the connector stands, nothing of the
/// daemon's lockfile.
impl fmt::Debug for Connector {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Connector")
            .field("relay", &self.relay)
            .field("connected", &self.known.is_some())
            .field("not_answering", &self.not_answering)
            .finish_non_exhaustive()
    }
}

impl Drop for Connector {
    fn drop(&mut self) {
        if let Some(relay) = &self.relay {
            relay.set_token(None);
            relay.set_upstream(None);
        }
    }
}

/// A connect under way, or a question ([`Connector::ask`], which never
/// succeeds as a connect). Dropped before it succeeded (it failed, or its
/// future was dropped half way), it leaves nothing half-open: no
/// connection is carried until a connect succeeds, no `ssh` is left
/// running, and no daemon is known.
struct Connecting<'a> {
    connector: &'a mut Connector,
    succeeded: bool,
}

impl Drop for Connecting<'_> {
    fn drop(&mut self) {
        if !self.succeeded {
            if let Some(relay) = &self.connector.relay {
                relay.set_token(None);
                relay.set_upstream(None);
            }
            self.connector.forward = None;
            self.connector.known = None;
        }
    }
}

/// Why one health request through the relay did not pass.
enum Unhealthy {
    /// The lockfile's pid answered with another version or protocol than
    /// this app's: Older or Newer. Final.
    Version(RemoteError),
    /// No answer within the limit.
    TimedOut,
    /// An answer that is not this daemon's health (the token refused,
    /// another pid, an answer that could not be read), or a connection
    /// closed or refused with none.
    Failed(String),
}

impl fmt::Display for Unhealthy {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Version(e) => write!(f, "{e}"),
            Self::TimedOut => f.write_str("no answer in time"),
            Self::Failed(what) => f.write_str(what),
        }
    }
}

impl Connector {
    /// Starts the relay; it keeps its port for the Connector's life.
    pub async fn start(remote: Arc<dyn Remote>, expected: DaemonVersion) -> io::Result<Self> {
        Self::start_with(remote, expected, ConnectLimits::default()).await
    }

    /// [`Connector::start`] with these limits.
    pub async fn start_with(
        remote: Arc<dyn Remote>,
        expected: DaemonVersion,
        limits: ConnectLimits,
    ) -> io::Result<Self> {
        Ok(Self {
            remote,
            expected,
            limits,
            relay: Some(Relay::start().await?),
            known: None,
            forward: None,
            not_answering: 0,
        })
    }

    pub fn relay_port(&self) -> u16 {
        self.relay.as_ref().map_or(0, Relay::port)
    }

    /// Path to the relay's private `0600` Unix-domain socket (Unix only).
    pub fn relay_socket(&self) -> Option<&std::path::Path> {
        self.relay.as_ref().and_then(Relay::socket_path)
    }

    /// Stops accepting, cancels active tunnels, drains the relay up to `drain`,
    /// aborts stragglers, and only then releases any SSH port-forward.
    pub async fn shutdown(mut self, drain: Duration) {
        if let Some(relay) = self.relay.take() {
            relay.shutdown(drain).await;
        }
        if let Some(forward) = self.forward.take() {
            forward.close().await;
        }
        self.known = None;
    }

    /// The link's events stream ended, a request found the connection
    /// closed, or the link chose to connect again: until the next connect
    /// has finished, a connection to the relay is closed at once rather
    /// than carried to the forward (what answers the remote's port may be
    /// another process by now). The forward and the daemon known are kept,
    /// so the next connect can keep the forward after its one check. A
    /// pinned HTTPS upstream is left as it is: the pin proves the daemon,
    /// and step 1 asks through it.
    pub fn pause(&mut self) {
        if self.forward.is_some() {
            if let Some(relay) = &self.relay {
                relay.set_upstream(None);
            }
            tracing::debug!("the relay carries nothing to the forward until the next connect");
        }
    }

    /// Lets go of everything that reaches the other machine, and keeps the
    /// relay's port: the relay carries nothing (each connection to it is
    /// closed as soon as it is accepted, nothing read from it), the forward
    /// and its `ssh` go, and no daemon is known (a connect after this runs
    /// every step).
    pub fn disconnect(&mut self) {
        if let Some(relay) = &self.relay {
            relay.set_token(None);
            relay.set_upstream(None);
        }
        self.forward = None;
        self.known = None;
        tracing::debug!("the relay carries nothing, and holds its port");
    }

    /// The design's six steps; see the module's documentation. A connect
    /// that fails, or whose future is dropped before it ends, keeps nothing
    /// it set.
    pub async fn connect(&mut self) -> Result<Connected, RemoteError> {
        let mut connecting = Connecting {
            connector: self,
            succeeded: false,
        };
        let connected = connecting.connector.steps().await;
        if connected.is_ok() {
            connecting.connector.not_answering = 0;
            connecting.succeeded = true;
        }
        connected
    }

    /// Steps 4 to 6 of a connect for the daemon `info` names, without refusing another
    /// version: its version and protocol. Afterwards the relay carries nothing and no daemon is
    /// known (as `disconnect` leaves it).
    ///
    /// Health is asked once through the path step 5 opens, and once more through a forward when
    /// it fails over HTTPS. The whole question can take about 50 seconds (a route 10 s, then a
    /// pinned connection 5 s with its handshake 10 s, or a port-forward ready within 15 s, and
    /// one health request of 5 s). Err: an answer of another pid, or with no version, or none (each
    /// `NotAnswering { in_a_row: 1 }`, the connects in a row left as they are), or the path's own
    /// failure (the route's, the forward's). Whatever its ending, its future dropped half way
    /// included, nothing it opened is kept: the forward and its `ssh` go, and the relay carries
    /// nothing. Nothing of the answer is kept or logged.
    pub async fn ask(&mut self, info: &DaemonInfo) -> Result<DaemonVersion, RemoteError> {
        // Never marked as succeeded: dropped, it leaves the relay carrying
        // nothing, no forward and no daemon known.
        let asking = Connecting {
            connector: self,
            succeeded: false,
        };
        asking.connector.what_runs(info).await
    }

    /// [`Connector::ask`]'s steps.
    async fn what_runs(&mut self, info: &DaemonInfo) -> Result<DaemonVersion, RemoteError> {
        // 4 and 5.
        let path = self.open_path(info).await?;
        // 6, with no version refused.
        let mut answer = self.answer_of(&self.client_for(info), info.pid).await;
        if let (Err(why), PathInUse::Https { host, port }) = (&answer, &path) {
            tracing::debug!("the daemon asked what it is did not answer over HTTPS ({why})");
            let reason = ForwardReason::Unreachable {
                host: host.clone(),
                port: *port,
            };
            self.use_forward(info, reason).await?;
            // A client of its own: the one before may keep a connection
            // carried to HTTPS.
            answer = self.answer_of(&self.client_for(info), info.pid).await;
        }
        match answer {
            Ok(health) => Ok(DaemonVersion {
                version: health.version,
                protocol: health.protocol,
                schema_hash: health.schema_hash,
            }),
            Err(why) => {
                tracing::debug!("the daemon asked what it is did not answer ({why})");
                Err(RemoteError::NotAnswering { in_a_row: 1 })
            }
        }
    }

    async fn steps(&mut self) -> Result<Connected, RemoteError> {
        // 1. Again, if possible.
        let mut behind_the_forward = None;
        match self.known.take() {
            Some(known) if matches!(known.path, PathInUse::Https { .. }) => {
                let client = self.client_for(&known.info);
                match self.health(&client, known.info.pid).await {
                    Ok(health) => {
                        let connected = connected(client, &known.info, known.path.clone(), health);
                        self.known = Some(known);
                        return Ok(connected);
                    }
                    Err(why) => tracing::debug!(
                        "the daemon did not answer as at the last connect ({why}); \
                         reading its lockfile again over SSH"
                    ),
                }
            }
            Some(known) => {
                // Nothing is carried to the forward until the check says
                // the daemon behind it is still the one.
                if let Some(relay) = &self.relay {
                    relay.set_upstream(None);
                }
                behind_the_forward = Some(known);
            }
            None => {}
        }
        let mut read_again = true;
        loop {
            // 2 and 3.
            let info = self.lockfile().await?;
            // 1, over a forward: the same daemon, behind the forward kept.
            if let Some(known) = behind_the_forward.take() {
                if let Some(connected) = self.again_behind_the_forward(known, &info).await? {
                    return Ok(connected);
                }
            }
            // 4 and 5.
            let mut path = self.open_path(&info).await?;
            // 6.
            let mut client = self.client_for(&info);
            let mut answer = self.health(&client, info.pid).await;
            let failed_https = match (&answer, &path) {
                (
                    Err(Unhealthy::TimedOut | Unhealthy::Failed(_)),
                    PathInUse::Https { host, port },
                ) => Some((host.clone(), *port)),
                _ => None,
            };
            if let Some((host, port)) = failed_https {
                if let Err(why) = &answer {
                    tracing::debug!("the daemon did not answer over HTTPS ({why})");
                }
                path = self
                    .use_forward(&info, ForwardReason::Unreachable { host, port })
                    .await?;
                // A client of its own: the one before may keep a connection
                // carried to HTTPS.
                client = self.client_for(&info);
                answer = self.health(&client, info.pid).await;
            }
            match answer {
                Ok(health) => {
                    let connected = connected(client, &info, path.clone(), health);
                    self.known = Some(Known { info, path });
                    return Ok(connected);
                }
                Err(Unhealthy::Version(e)) => return Err(e),
                Err(Unhealthy::Failed(why)) if read_again => {
                    read_again = false;
                    tracing::debug!(
                        "the daemon did not answer ({why}); reading its lockfile again over SSH"
                    );
                }
                Err(why) => {
                    self.not_answering += 1;
                    tracing::debug!(
                        in_a_row = self.not_answering,
                        "the daemon did not answer ({why})"
                    );
                    return Err(RemoteError::NotAnswering {
                        in_a_row: self.not_answering,
                    });
                }
            }
        }
    }

    /// Step 1 over a forward, once the check has read `info`: when it is the
    /// daemon `known` names (the same pid at the same port) and the forward
    /// is still held, the relay carries to that forward again and health is
    /// asked through it. `None` when it is another daemon, or did not
    /// answer: the steps go on from step 4.
    async fn again_behind_the_forward(
        &mut self,
        known: Known,
        info: &DaemonInfo,
    ) -> Result<Option<Connected>, RemoteError> {
        let same = (known.info.pid, known.info.port) == (info.pid, info.port);
        let socket = match &self.forward {
            Some(forward) if same => forward.socket().to_owned(),
            _ => {
                tracing::debug!("another daemon runs there now; opening its path");
                return Ok(None);
            }
        };
        if let Some(relay) = &self.relay {
            relay.set_token(Some(info.token.clone()));
            relay.set_upstream(Some(Upstream::Plain { socket }));
        }
        let client = self.client_for(info);
        match self.health(&client, info.pid).await {
            Ok(health) => {
                let connected = connected(client, info, known.path.clone(), health);
                self.known = Some(Known {
                    info: info.clone(),
                    path: known.path,
                });
                Ok(Some(connected))
            }
            Err(Unhealthy::Version(e)) => Err(e),
            Err(why) => {
                tracing::debug!(
                    "the daemon did not answer through the forward kept ({why}); opening its path again"
                );
                Ok(None)
            }
        }
    }

    /// Steps 2 and 3: the lockfile of this app's daemon, running there, or
    /// started.
    async fn lockfile(&self) -> Result<DaemonInfo, RemoteError> {
        let report = self.remote.check().await?;
        let version = match report.daemon {
            DaemonFound::Missing => return Err(RemoteError::NotInstalled),
            DaemonFound::Unusable => return Err(RemoteError::Unusable),
            DaemonFound::Found(version) => version,
        };
        self.this_apps(version)?;
        match report.running {
            Some(info) => Ok(info),
            None => self.remote.start().await,
        }
    }

    /// Steps 4 and 5: the relay carries to the daemon's HTTPS listener when
    /// its certificate answers there, else to a forward.
    async fn open_path(&mut self, info: &DaemonInfo) -> Result<PathInUse, RemoteError> {
        let remote = Arc::clone(&self.remote);
        let config = remote.config();
        let tls = match (config.https, &info.tls) {
            (None, tls) => {
                let still_listens = tls.as_ref().map(|tls| tls.port);
                return self
                    .use_forward(info, ForwardReason::Always { still_listens })
                    .await;
            }
            (Some(_), None) => return self.use_forward(info, ForwardReason::NoHttps).await,
            (Some(_), Some(tls)) => tls,
        };
        let host = match &config.https_address {
            Some(address) => address.clone(),
            None => match remote.route().await? {
                Route::Direct { host } => host,
                Route::Proxied { host } => {
                    return self
                        .use_forward(info, ForwardReason::Proxied { host })
                        .await
                }
            },
        };
        let port = tls.port;
        let config = match pinned_client_config(&tls.fingerprint) {
            Ok(cfg) => cfg,
            Err(e) => {
                let reason = forward_reason(&e, host, port);
                tracing::debug!(port, "HTTPS cannot be used: {}", reason.logged());
                return self.use_forward(info, reason).await;
            }
        };
        match connect_pinned_with(&host, port, Arc::clone(&config)).await {
            Ok(probe) => {
                tracing::debug!(port, "the relay uses HTTPS");
                if let Some(relay) = &self.relay {
                    relay.set_token(Some(info.token.clone()));
                    relay.set_tls_upstream_with_probe(
                        Upstream::Tls {
                            host: host.clone(),
                            port,
                            fingerprint: tls.fingerprint.clone(),
                        },
                        config,
                        probe,
                    );
                }
                // The relay no longer carries to the forward before.
                if let Some(forward) = self.forward.take() {
                    forward.close().await;
                }
                Ok(PathInUse::Https { host, port })
            }
            Err(e) => {
                let reason = forward_reason(&e, host, port);
                tracing::debug!(port, "HTTPS cannot be used: {}", reason.logged());
                self.use_forward(info, reason).await
            }
        }
    }

    /// A forward opened afresh to the daemon's loopback port, and the relay
    /// switched to it; then the forward before, if any, goes.
    async fn use_forward(
        &mut self,
        info: &DaemonInfo,
        reason: ForwardReason,
    ) -> Result<PathInUse, RemoteError> {
        let forward = self.remote.forward(info.port).await?;
        let socket = forward.socket().to_owned();
        // With no await between: the forward the relay carries to is always
        // one this Connector holds.
        let before = self.forward.replace(forward);
        if let Some(relay) = &self.relay {
            relay.set_token(Some(info.token.clone()));
            relay.set_upstream(Some(Upstream::Plain { socket }));
        }
        if let Some(before) = before {
            before.close().await;
        }
        tracing::debug!(
            port = info.port,
            reason = reason.logged(),
            "the relay uses the SSH port-forward"
        );
        Ok(PathInUse::PortForward(reason))
    }

    /// A client of the daemon `info` names, on the relay: uses the private
    /// `0600` Unix-domain socket on Unix when available, else loopback TCP.
    fn client_for(&self, info: &DaemonInfo) -> Client {
        let relay_info = DaemonInfo {
            port: self.relay_port(),
            tls: None,
            ..info.clone()
        };
        #[cfg(unix)]
        if let Some(socket) = self.relay_socket() {
            return Client::over_unix(&relay_info, socket.to_path_buf()).from_another_machine();
        }
        Client::new(&relay_info).from_another_machine()
    }

    /// One health request through the relay: an answer of `pid` with this
    /// app's version and protocol.
    async fn health(&self, client: &Client, pid: u32) -> Result<Health, Unhealthy> {
        let health = self.answer_of(client, pid).await?;
        let running = DaemonVersion {
            version: health.version.clone(),
            protocol: health.protocol,
            schema_hash: health.schema_hash.clone(),
        };
        self.this_apps(running).map_err(Unhealthy::Version)?;
        Ok(health)
    }

    /// One health request through the relay: an answer of `pid` with a
    /// version, whichever.
    async fn answer_of(&self, client: &Client, pid: u32) -> Result<Health, Unhealthy> {
        match client.health_within(self.limits.health).await {
            Ok(health) if health.pid != pid => {
                Err(Unhealthy::Failed("another process answered".to_owned()))
            }
            // Nothing of it is shown or logged: it is no version.
            Ok(health) if !DaemonVersion::is_version(&health.version) => {
                Err(Unhealthy::Failed("its version is not a version".to_owned()))
            }
            Ok(health) => Ok(health),
            Err(e) => Err(unhealthy(e)),
        }
    }

    /// `running` when it is the version and protocol this app needs, else
    /// Older or Newer.
    fn this_apps(&self, running: DaemonVersion) -> Result<(), RemoteError> {
        let needed = self.expected.clone();
        match version_order(&running, &needed) {
            VersionOrder::Same => Ok(()),
            VersionOrder::Older => Err(RemoteError::Older { running, needed }),
            VersionOrder::Newer => Err(RemoteError::Newer { running, needed }),
        }
    }
}

/// Why a health request that failed did not pass, in a fixed text: never
/// any byte of an answer.
fn unhealthy(error: ClientError) -> Unhealthy {
    match error {
        ClientError::Timeout => Unhealthy::TimedOut,
        ClientError::Decode { .. } => Unhealthy::Failed("its answer could not be read".to_owned()),
        // The client refused it: the daemon did not say this status.
        e if e.is_too_large() => Unhealthy::Failed("its answer was too large to read".to_owned()),
        ClientError::Api { status, .. } => Unhealthy::Failed(format!("it answered {status}")),
        _ => Unhealthy::Failed("the connection was closed or could not be made".to_owned()),
    }
}

fn connected(client: Client, info: &DaemonInfo, path: PathInUse, health: Health) -> Connected {
    Connected {
        client,
        token: info.token.clone(),
        pid: info.pid,
        path,
        host: health.host,
    }
}

/// What a failed pinned connection to `host:port` says, without reading any
/// text: refused, unreachable, closed, or a peer that accepted and said
/// nothing through the handshake's limit cannot be reached; any other
/// handshake and another certificate are something else answering.
fn forward_reason(error: &PinError, host: String, port: u16) -> ForwardReason {
    match error {
        PinError::Unreachable(_) | PinError::Closed => ForwardReason::Unreachable { host, port },
        PinError::Handshake(e) if e.kind() == io::ErrorKind::TimedOut => {
            ForwardReason::Unreachable { host, port }
        }
        PinError::Handshake(_) | PinError::Mismatch => ForwardReason::Impostor { host, port },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failed_pin_is_unreachable_or_something_else_answering() {
        let reason = |e: PinError| forward_reason(&e, "build.example".into(), 7443);
        let unreachable = ForwardReason::Unreachable {
            host: "build.example".into(),
            port: 7443,
        };
        let impostor = ForwardReason::Impostor {
            host: "build.example".into(),
            port: 7443,
        };
        for kind in [
            io::ErrorKind::ConnectionRefused,
            io::ErrorKind::TimedOut,
            io::ErrorKind::HostUnreachable,
        ] {
            assert_eq!(
                reason(PinError::Unreachable(io::Error::from(kind))),
                unreachable
            );
        }
        assert_eq!(reason(PinError::Closed), unreachable);
        // A peer that accepted and said nothing for the handshake's 10 s.
        assert_eq!(
            reason(PinError::Handshake(io::Error::new(
                io::ErrorKind::TimedOut,
                "no handshake within 10 s"
            ))),
            unreachable
        );
        assert_eq!(reason(PinError::Mismatch), impostor);
        for kind in [io::ErrorKind::InvalidData, io::ErrorKind::Other] {
            assert_eq!(
                reason(PinError::Handshake(io::Error::new(kind, "not TLS 1.3"))),
                impostor
            );
        }
    }

    /// A health answer over the client's 32 MiB is a failed health with a
    /// reason of its own, never its status as if the daemon had refused,
    /// and never any of its bytes.
    #[tokio::test]
    async fn a_health_answer_too_large_to_read_says_so() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut head = Vec::new();
            let mut buf = [0u8; 1024];
            while !head.windows(4).any(|w| w == b"\r\n\r\n") {
                match stream.read(&mut buf).await {
                    Ok(n @ 1..) => head.extend_from_slice(&buf[..n]),
                    _ => return,
                }
            }
            let length = 32 * 1024 * 1024 + 1;
            let answer = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\n\
                 Content-Length: {length}\r\n\r\n{{\"version\":\"what-the-body-said\""
            );
            let _ = stream.write_all(answer.as_bytes()).await;
            // Held open: the client goes first.
            let _ = stream.read(&mut buf).await;
        });
        let client = Client::new(&DaemonInfo {
            pid: 4242,
            port,
            token: "a-token-for-the-test".into(),
            version: "0.1.0".into(),
            tls: None,
        });
        let error = client
            .health_within(Duration::from_secs(30))
            .await
            .expect_err("over the limit");
        match unhealthy(error) {
            Unhealthy::Failed(why) => assert_eq!(why, "its answer was too large to read"),
            other => panic!("not a failed health: {other}"),
        }
    }

    /// The link runs the connect in a task of its own.
    #[test]
    fn a_connector_and_its_connect_can_move_between_threads() {
        fn send<T: Send>(_: &T) {}
        let _ = |c: &mut Connector| {
            send(c);
            send(&c.connect());
        };
    }

    #[test]
    fn a_connect_shows_no_token_and_no_home() {
        let token = "s3cr3t-t0ken-value";
        let info = DaemonInfo {
            pid: 4242,
            port: 50123,
            token: token.into(),
            version: "0.1.0".into(),
            tls: None,
        };
        let connected = Connected {
            client: Client::new(&info),
            token: info.token.clone(),
            pid: info.pid,
            path: PathInUse::Https {
                host: "build.example".into(),
                port: 7443,
            },
            host: Some(HostInfo {
                os: "linux".into(),
                arch: "x86_64".into(),
                user_home: Some("/path/to/home".into()),
            }),
        };
        for shown in [format!("{connected:?}"), format!("{connected:#?}")] {
            assert!(!shown.contains(token), "{shown}");
            assert!(!shown.contains("/path/to/home"), "{shown}");
            assert!(
                shown.contains("4242") && shown.contains("build.example"),
                "{shown}"
            );
        }
    }
}
