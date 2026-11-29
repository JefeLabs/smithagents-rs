//! The pinned connection and the relay, on loopback only: TLS test servers
//! with certificates made in memory, plain TCP servers, and one real daemon
//! started with `--listen 127.0.0.1:0` in a scratch home.
//!
//! No failure message here prints a token or a fingerprint.

mod common;

use std::future::Future;
use std::io;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use futures::{Stream, StreamExt};
use smithagents_client::remote::{connect_pinned, PinError, Relay, Upstream};
use smithagents_client::{ensure_daemon_with, Client, SpawnOptions};
use smithagents_core::agent::{AddSourceControl, Agent};
use smithagents_core::daemon::{read_lockfile, DaemonInfo, Fingerprint};
use smithagents_core::event::{Event, EventKind};
use smithagents_core::ids::AgentId;
use smithagents_core::VERSION;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

use common::{daemon_bin, echo, fake_claude, free_port, tls_server, Answers, TestHome, TlsServer};

/// Bounds each wait: a hang is a failure, not a stuck run.
const PATIENCE: Duration = Duration::from_secs(30);

async fn within<T>(what: &str, fut: impl Future<Output = T>) -> T {
    tokio::time::timeout(PATIENCE, fut)
        .await
        .unwrap_or_else(|_| panic!("{what} did not finish within {PATIENCE:?}"))
}

/// The error of a pinned connection that had to fail.
async fn refused(port: u16, fingerprint: &Fingerprint) -> PinError {
    match within(
        "the pinned connection",
        connect_pinned("127.0.0.1", port, fingerprint),
    )
    .await
    {
        Ok(_) => panic!("the pinned connection succeeded"),
        Err(e) => e,
    }
}

/// A raw request as a client of the relay sends it, the token in its header.
fn request_with_token(token: &str) -> String {
    format!("GET /v1/health HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer {token}\r\n\r\n")
}

/// Asserts that the other end closes `stream` without sending a byte.
async fn assert_closed(stream: &mut TcpStream) {
    let mut buf = [0u8; 64];
    match within("the connection to close", stream.read(&mut buf)).await {
        Ok(0) => {}
        Err(e) if e.kind() == io::ErrorKind::ConnectionReset => {}
        Ok(n) => panic!("{n} bytes came back on a connection that should be closed"),
        Err(e) => panic!("reading the connection failed: {e}"),
    }
}

/// A connection to the relay that has sent the request of a relay client.
async fn relay_client_sends_its_token(relay: &Relay) -> TcpStream {
    let mut local = TcpStream::connect(("127.0.0.1", relay.port()))
        .await
        .unwrap();
    let token = "5e".repeat(32);
    local
        .write_all(request_with_token(&token).as_bytes())
        .await
        .unwrap();
    local
}

#[tokio::test]
async fn a_matching_certificate_connects() {
    let (port, fingerprint, received) = tls_server(echo).await;
    let mut tls = within(
        "the pinned connection",
        connect_pinned("127.0.0.1", port, &fingerprint),
    )
    .await
    .unwrap();
    let (_, session) = tls.get_ref();
    assert_eq!(
        session.protocol_version(),
        Some(rustls::ProtocolVersion::TLSv1_3)
    );
    assert_eq!(session.alpn_protocol(), Some(&b"http/1.1"[..]));

    tls.write_all(b"ping").await.unwrap();
    let mut back = [0u8; 4];
    within("the echo", tls.read_exact(&mut back)).await.unwrap();
    assert_eq!(&back, b"ping");
    assert_eq!(received.load(Ordering::SeqCst), 4);
}

#[tokio::test]
async fn a_certificate_that_does_not_match_gets_no_byte() {
    let server = TlsServer::start(Answers::LikeADaemon, echo).await;
    let other = Fingerprint::of_der(b"another certificate");
    assert!(matches!(
        refused(server.port, &other).await,
        PinError::Mismatch
    ));

    // Through a relay set to that upstream, a client's request and its token
    // go nowhere: its connection is closed.
    let relay = Relay::start().await.unwrap();
    relay.set_upstream(Some(Upstream::Tls {
        host: "127.0.0.1".into(),
        port: server.port,
        fingerprint: other,
    }));
    let mut local = relay_client_sends_its_token(&relay).await;
    assert_closed(&mut local).await;

    server.wait_ended(2).await;
    assert_eq!(server.received.load(Ordering::SeqCst), 0);
}

/// A peer that shows the pinned certificate but cannot sign the handshake
/// with its key is refused as one that shows another certificate.
#[tokio::test]
async fn a_peer_without_the_certificates_key_gets_no_byte() {
    let server = TlsServer::start(Answers::WithoutTheKey, echo).await;
    assert!(matches!(
        refused(server.port, &server.fingerprint).await,
        PinError::Mismatch
    ));

    let relay = Relay::start().await.unwrap();
    relay.set_upstream(Some(Upstream::Tls {
        host: "127.0.0.1".into(),
        port: server.port,
        fingerprint: server.fingerprint.clone(),
    }));
    let mut local = relay_client_sends_its_token(&relay).await;
    assert_closed(&mut local).await;

    server.wait_ended(2).await;
    assert_eq!(server.received.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn a_server_that_speaks_only_tls12_is_refused() {
    let server = TlsServer::start(Answers::Tls12Only, echo).await;
    let error = refused(server.port, &server.fingerprint).await;
    assert!(matches!(error, PinError::Handshake(_)), "{error:?}");
    server.wait_ended(1).await;
    assert_eq!(server.received.load(Ordering::SeqCst), 0);
}

/// As a full HTTPS listener of a daemon does: the connection is accepted
/// and closed at once.
#[tokio::test]
async fn a_port_that_closes_at_accept_fails_the_handshake() {
    let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((tcp, _)) = listener.accept().await {
            drop(tcp);
        }
    });
    let any = Fingerprint::of_der(b"any certificate");
    let error = refused(port, &any).await;
    assert!(matches!(error, PinError::Handshake(_)), "{error:?}");
}

#[tokio::test]
async fn a_closed_port_is_unreachable() {
    let port = free_port();
    let any = Fingerprint::of_der(b"any certificate");
    let error = refused(port, &any).await;
    assert!(matches!(error, PinError::Unreachable(_)), "{error:?}");
}

/// A daemon started by the test in a scratch home, serving HTTPS on
/// `127.0.0.1` at a port the system picks. The home stops it on drop.
async fn daemon_with_https() -> (TestHome, DaemonInfo) {
    let home = TestHome::new();
    let options = SpawnOptions {
        args: vec![
            "--claude-bin".into(),
            fake_claude().into(),
            "--listen".into(),
            "127.0.0.1:0".into(),
        ],
        env: vec![],
    };
    within(
        "the daemon to start",
        ensure_daemon_with(home.path(), daemon_bin(), VERSION, &options),
    )
    .await
    .unwrap_or_else(|e| panic!("the daemon did not start: {e}; log:\n{}", home.log()));
    let info = read_lockfile(home.path())
        .unwrap()
        .expect("the daemon wrote its lockfile");
    assert!(info.tls.is_some(), "the daemon serves no HTTPS");
    (home, info)
}

/// The daemon's HTTPS listener as an upstream of the relay.
fn https_of(info: &DaemonInfo) -> Upstream {
    let tls = info.tls.clone().expect("the daemon serves HTTPS");
    Upstream::Tls {
        host: "127.0.0.1".into(),
        port: tls.port,
        fingerprint: tls.fingerprint,
    }
}

/// A client of the daemon `info` names that reaches it through `relay`, as
/// the app's would.
fn through(relay: &Relay, info: &DaemonInfo) -> Client {
    Client::new(&DaemonInfo {
        port: relay.port(),
        tls: None,
        ..info.clone()
    })
}

/// Adds a plain folder as a repository and an agent on it, through `client`.
async fn new_agent(client: &Client, home: &TestHome, name: &str) -> Agent {
    let folder = home.scratch().join(name);
    std::fs::create_dir(&folder).unwrap();
    let repo = client
        .add_repo(&folder, AddSourceControl::None)
        .await
        .unwrap();
    client.create_agent(repo.id).await.unwrap()
}

/// Reads `events` until the event of agent `id`'s creation.
async fn created(events: &mut (impl Stream<Item = Event> + Unpin), id: AgentId) {
    within("the agent's event", async {
        while let Some(event) = events.next().await {
            if matches!(event.kind, EventKind::AgentCreated(agent) if agent.id == id) {
                return;
            }
        }
        panic!("the event stream ended before the agent's event");
    })
    .await;
}

#[tokio::test]
async fn the_relay_carries_the_daemons_api_over_pinned_tls() {
    let (home, info) = daemon_with_https().await;
    let relay = Relay::start().await.unwrap();
    relay.set_upstream(Some(https_of(&info)));
    let client = through(&relay, &info);

    let health = within("health through the relay", client.health())
        .await
        .unwrap();
    assert_eq!(health.pid, info.pid);

    // The events socket opens through the relay and carries what happens.
    let mut events = within("the events socket", client.events(Some(health.latest_seq)))
        .await
        .unwrap();
    let agent = new_agent(&client, &home, "plain").await;
    created(&mut events, agent.id).await;
}

#[tokio::test]
async fn the_relay_keeps_its_port_and_follows_its_upstream() {
    let (home, info) = daemon_with_https().await;
    let relay = Relay::start().await.unwrap();
    let port = relay.port();

    relay.set_upstream(Some(Upstream::Plain { port: info.port }));
    let plain = through(&relay, &info);
    let health = within("health over the plain upstream", plain.health())
        .await
        .unwrap();
    assert_eq!(health.pid, info.pid);
    let mut events = within("the events socket", plain.events(Some(health.latest_seq)))
        .await
        .unwrap();

    // With no upstream a new connection is closed at once, and one carried
    // before keeps the upstream it was accepted with.
    relay.set_upstream(None);
    let mut fresh = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    assert_closed(&mut fresh).await;
    let direct = Client::new(&info);
    let agent = new_agent(&direct, &home, "plain").await;
    created(&mut events, agent.id).await;

    relay.set_upstream(Some(https_of(&info)));
    let https = through(&relay, &info);
    let health = within("health over HTTPS", https.health()).await.unwrap();
    assert_eq!(health.pid, info.pid);
    assert_eq!(relay.port(), port);
}

/// A plain TCP server on loopback that writes back what it reads and counts
/// its connections.
struct PlainServer {
    port: u16,
    accepted: Arc<AtomicUsize>,
    open: Arc<AtomicUsize>,
    most_open: Arc<AtomicUsize>,
}

impl PlainServer {
    async fn start() -> Self {
        let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let accepted = Arc::new(AtomicUsize::new(0));
        let open = Arc::new(AtomicUsize::new(0));
        let most_open = Arc::new(AtomicUsize::new(0));
        let (a, o, m) = (accepted.clone(), open.clone(), most_open.clone());
        tokio::spawn(async move {
            while let Ok((mut tcp, _)) = listener.accept().await {
                a.fetch_add(1, Ordering::SeqCst);
                let now = o.fetch_add(1, Ordering::SeqCst) + 1;
                m.fetch_max(now, Ordering::SeqCst);
                let o = o.clone();
                tokio::spawn(async move {
                    let mut buf = [0u8; 1024];
                    while let Ok(n @ 1..) = tcp.read(&mut buf).await {
                        if tcp.write_all(&buf[..n]).await.is_err() {
                            break;
                        }
                    }
                    // Counted out before it closes, so a connection the
                    // relay opens after this one ended is never counted
                    // with it.
                    o.fetch_sub(1, Ordering::SeqCst);
                    drop(tcp);
                });
            }
        });
        Self {
            port,
            accepted,
            open,
            most_open,
        }
    }
}

/// A connection to the relay whose first byte has come back from upstream:
/// it is carried.
async fn carried(relay: &Relay, byte: u8) -> TcpStream {
    let mut local = TcpStream::connect(("127.0.0.1", relay.port()))
        .await
        .unwrap();
    local.write_all(&[byte]).await.unwrap();
    let mut back = [0u8; 1];
    within("the echo", local.read_exact(&mut back))
        .await
        .unwrap();
    assert_eq!(back, [byte]);
    local
}

#[tokio::test]
async fn the_relay_opens_at_most_16_upstream_connections_and_queues_the_rest() {
    let upstream = PlainServer::start().await;
    let relay = Relay::start().await.unwrap();
    relay.set_upstream(Some(Upstream::Plain {
        port: upstream.port,
    }));
    let mut open = Vec::new();
    for _ in 0..16 {
        open.push(carried(&relay, b'x').await);
    }

    let mut queued = TcpStream::connect(("127.0.0.1", relay.port()))
        .await
        .unwrap();
    queued.write_all(b"q").await.unwrap();
    let mut back = [0u8; 1];
    let early = tokio::time::timeout(Duration::from_millis(300), queued.read_exact(&mut back));
    assert!(
        early.await.is_err(),
        "a 17th connection was carried at once"
    );
    assert_eq!(upstream.accepted.load(Ordering::SeqCst), 16);

    // One ends, and the queued one is carried, its byte with it.
    drop(open.remove(0));
    within("the queued connection", queued.read_exact(&mut back))
        .await
        .unwrap();
    assert_eq!(&back, b"q");
    assert_eq!(upstream.accepted.load(Ordering::SeqCst), 17);
    assert_eq!(upstream.most_open.load(Ordering::SeqCst), 16);
}

#[tokio::test]
async fn dropping_the_relay_closes_its_port_and_every_connection() {
    let upstream = PlainServer::start().await;
    let relay = Relay::start().await.unwrap();
    let port = relay.port();
    relay.set_upstream(Some(Upstream::Plain {
        port: upstream.port,
    }));
    let mut local = carried(&relay, b'x').await;

    drop(relay);
    assert_closed(&mut local).await;
    let refused = TcpStream::connect(("127.0.0.1", port)).await.unwrap_err();
    assert_eq!(refused.kind(), io::ErrorKind::ConnectionRefused);
    // The upstream connection went with it.
    within("the upstream connection to close", async {
        while upstream.open.load(Ordering::SeqCst) > 0 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await;
}

/// A plain HTTP server on loopback that answers every request as a daemon's
/// health would, keeps its connections alive, and counts them.
async fn health_server() -> (u16, Arc<AtomicUsize>) {
    let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let accepted = Arc::new(AtomicUsize::new(0));
    let counter = accepted.clone();
    tokio::spawn(async move {
        while let Ok((mut tcp, _)) = listener.accept().await {
            counter.fetch_add(1, Ordering::SeqCst);
            tokio::spawn(async move {
                let body = r#"{"version":"0","pid":1,"running_agents":0,"ws_clients":0}"#;
                let answer = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\n\
                     Content-Length: {}\r\n\r\n{body}",
                    body.len()
                );
                let mut head = Vec::new();
                let mut buf = [0u8; 1024];
                while let Ok(n @ 1..) = tcp.read(&mut buf).await {
                    head.extend_from_slice(&buf[..n]);
                    // Each request is a GET with no body: its head ends it.
                    while let Some(end) = head.windows(4).position(|w| w == b"\r\n\r\n") {
                        head.drain(..end + 4);
                        if tcp.write_all(answer.as_bytes()).await.is_err() {
                            return;
                        }
                    }
                }
            });
        }
    });
    (port, accepted)
}

/// The daemon's HTTPS listener closes a connection whose next request head
/// has not come within 10 s, also one kept alive between requests. The
/// client keeps an idle connection for less than that, so one the relay
/// carries is never cut by the daemon between two requests.
#[tokio::test]
async fn a_connection_left_idle_past_five_seconds_is_not_reused() {
    let (port, accepted) = health_server().await;
    let relay = Relay::start().await.unwrap();
    relay.set_upstream(Some(Upstream::Plain { port }));
    let client = Client::new(&DaemonInfo {
        pid: 1,
        port: relay.port(),
        token: "t".into(),
        version: "0".into(),
        tls: None,
    });

    within("health", client.health()).await.unwrap();
    tokio::time::sleep(Duration::from_secs(6)).await;
    within("health", client.health()).await.unwrap();
    assert_eq!(accepted.load(Ordering::SeqCst), 2);
}
