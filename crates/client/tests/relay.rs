//! The pinned connection and the relay, on loopback only: TLS test servers
//! with certificates made in memory, Unix-domain sockets in private scratch
//! folders standing for a port-forward's local end, and one real daemon
//! started with `--listen 127.0.0.1:0` in a scratch home.
//!
//! The relay's limits are passed in small where a test needs to reach them.
//! No failure message here prints a token or a fingerprint.

mod common;

use std::future::Future;
use std::io;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use futures::{Stream, StreamExt};
use smithagents_client::remote::{connect_pinned, PinError, Relay, RelayLimits, Upstream};
use smithagents_client::{Client, EventStreamError, SpawnOptions};
use smithagents_core::agent::{AddSourceControl, Agent};
use smithagents_core::daemon::{read_lockfile, DaemonInfo, DaemonToken, Fingerprint};
use smithagents_core::event::{Event, EventKind};
use smithagents_core::ids::AgentId;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream, UnixListener, UnixStream};

use common::{
    daemon_bin, echo, ensure_ready, fake_claude, free_port, seq_after_the_start_sign_in_check,
    tls_server, Answers, ServerStream, TestHome, TlsServer, K,
};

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

fn test_token() -> DaemonToken {
    DaemonToken::from("5e".repeat(32))
}

/// Asserts that the other end closes `stream` without sending a byte.
async fn assert_closed(stream: &mut (impl AsyncRead + Unpin)) {
    let mut buf = [0u8; 64];
    match within("the connection to close", stream.read(&mut buf)).await {
        Ok(0) => {}
        Err(e) if e.kind() == io::ErrorKind::ConnectionReset => {}
        Ok(n) => panic!("{n} bytes came back on a connection that should be closed"),
        Err(e) => panic!("reading the connection failed: {e}"),
    }
}

/// Everything that comes on `stream` until the other end closes it.
async fn until_closed(stream: &mut (impl AsyncRead + Unpin)) -> Vec<u8> {
    within("the connection to close", async {
        let mut got = Vec::new();
        let mut buf = [0u8; 1024];
        loop {
            match stream.read(&mut buf).await {
                Ok(0) | Err(_) => return got,
                Ok(n) => got.extend_from_slice(&buf[..n]),
            }
        }
    })
    .await
}

/// A Unix-domain connection to the relay that has sent `request`.
async fn sends(relay: &Relay, request: &[u8]) -> UnixStream {
    let mut local = UnixStream::connect(relay.socket_path().expect("unix socket path"))
        .await
        .unwrap();
    let _ = local.write_all(request).await;
    local
}

/// A loopback TCP connection to the relay that has sent `request`.
async fn sends_tcp(relay: &Relay, request: &[u8]) -> TcpStream {
    let mut local = TcpStream::connect(("127.0.0.1", relay.port()))
        .await
        .unwrap();
    local.write_all(request).await.unwrap();
    local
}

/// A connection to the relay that has sent the request of a relay client.
async fn relay_client_sends_its_token(relay: &Relay) -> TcpStream {
    let token = "5e".repeat(32);
    sends_tcp(relay, request_with_token(&token).as_bytes()).await
}

/// A connection to the relay whose first byte has come back from an echoing
/// upstream: it is carried.
async fn carried(relay: &Relay, byte: u8) -> UnixStream {
    let mut local = sends(relay, &[byte]).await;
    let mut back = [0u8; 1];
    within("the echo", local.read_exact(&mut back))
        .await
        .unwrap();
    assert_eq!(back, [byte]);
    local
}

/// A relay with these limits, carrying to `upstream`.
async fn relay_to(upstream: Upstream, limits: RelayLimits) -> Relay {
    let relay = Relay::start_with(limits).await.unwrap();
    relay.set_token(Some(test_token()));
    relay.set_upstream(Some(upstream));
    relay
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

/// A remote that vanished (asleep, a changed network) is noticed by the
/// system: an idle connection is probed after 30 s, every 10 s, three times.
#[tokio::test]
async fn a_pinned_connection_probes_a_silent_peer() {
    let (port, fingerprint, _) = tls_server(echo).await;
    let tls = within(
        "the pinned connection",
        connect_pinned("127.0.0.1", port, &fingerprint),
    )
    .await
    .unwrap();
    let socket = socket2::SockRef::from(tls.get_ref().0);
    assert!(socket.keepalive().unwrap());
    assert_eq!(
        socket.tcp_keepalive_time().unwrap(),
        Duration::from_secs(30)
    );
    assert_eq!(
        socket.tcp_keepalive_interval().unwrap(),
        Duration::from_secs(10)
    );
    assert_eq!(socket.tcp_keepalive_retries().unwrap(), 3);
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
    relay.set_token(Some(test_token()));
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
    relay.set_token(Some(test_token()));
    relay.set_upstream(Some(server.upstream()));
    let mut local = relay_client_sends_its_token(&relay).await;
    assert_closed(&mut local).await;

    server.wait_ended(2).await;
    assert_eq!(server.received.load(Ordering::SeqCst), 0);
}

/// Something that is not this TLS 1.3 server answers on the port.
#[tokio::test]
async fn a_server_that_speaks_only_tls12_is_refused() {
    let server = TlsServer::start(Answers::Tls12Only, echo).await;
    let error = refused(server.port, &server.fingerprint).await;
    assert!(matches!(error, PinError::Handshake(_)), "{error:?}");
    server.wait_ended(1).await;
    assert_eq!(server.received.load(Ordering::SeqCst), 0);
}

/// Another service on the port: it answers in plain HTTP.
#[tokio::test]
async fn another_service_on_the_port_fails_the_handshake() {
    let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((mut tcp, _)) = listener.accept().await {
            tokio::spawn(async move {
                // The client's hello, then an answer it cannot read as TLS;
                // the connection stays open until the client closes it.
                let mut buf = [0u8; 4096];
                let _ = tcp.read(&mut buf).await;
                let _ = tcp
                    .write_all(b"HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\n\r\n")
                    .await;
                while let Ok(1..) = tcp.read(&mut buf).await {}
            });
        }
    });
    let any = Fingerprint::of_der(b"any certificate");
    let error = refused(port, &any).await;
    assert!(matches!(error, PinError::Handshake(_)), "{error:?}");
}

/// As a full HTTPS listener of a daemon does: the connection is accepted
/// and closed at once.
#[tokio::test]
async fn a_port_that_closes_at_accept_is_closed() {
    let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((tcp, _)) = listener.accept().await {
            drop(tcp);
        }
    });
    let any = Fingerprint::of_der(b"any certificate");
    let error = refused(port, &any).await;
    assert!(matches!(error, PinError::Closed), "{error:?}");
    assert_eq!(error.to_string(), "the connection was closed");
}

#[tokio::test]
async fn a_closed_port_is_unreachable() {
    let port = free_port();
    let any = Fingerprint::of_der(b"any certificate");
    let error = refused(port, &any).await;
    assert!(matches!(error, PinError::Unreachable(_)), "{error:?}");
}

/// A daemon started by the test in a scratch home, serving HTTPS on
/// `127.0.0.1` at a port the system picks. Started with [`ensure_ready`],
/// which asks again while it is still starting: these tests are about the
/// relay, not the daemon's start. The home stops it on drop, also one still
/// starting.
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
    ensure_ready(&home, daemon_bin(), &options).await;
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
async fn created(
    events: &mut (impl Stream<Item = Result<Event, EventStreamError>> + Unpin),
    id: AgentId,
) {
    within("the agent's event", async {
        while let Some(item) = events.next().await {
            let event = item.expect("event stream failed");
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
    relay.set_token(Some(info.token.clone()));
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

/// One response read off a connection: its status, its header lines in
/// lowercase, and its body (by its `Content-Length`).
async fn read_response(stream: &mut (impl AsyncRead + Unpin)) -> (u16, Vec<String>, String) {
    within("the answer", async {
        let mut head = Vec::new();
        while !head.ends_with(b"\r\n\r\n") {
            head.push(stream.read_u8().await.unwrap());
        }
        let head = String::from_utf8(head).unwrap().to_ascii_lowercase();
        let mut lines = head.split("\r\n").filter(|line| !line.is_empty());
        let status = lines.next().unwrap().split(' ').nth(1).unwrap();
        let headers: Vec<String> = lines.map(str::to_owned).collect();
        let length = headers
            .iter()
            .find_map(|line| line.strip_prefix("content-length: "))
            .map_or(0, |n| n.parse().unwrap());
        let mut body = vec![0u8; length];
        stream.read_exact(&mut body).await.unwrap();
        (
            status.parse().unwrap(),
            headers,
            String::from_utf8(body).unwrap(),
        )
    })
    .await
}

/// The app's pages are a browser behind the relay: before a request with
/// the token, the web view sends a CORS preflight without it, on a
/// connection of its own. Over HTTPS the preflight is answered and its
/// connection then closed, and the request comes on a new one.
#[tokio::test]
async fn a_web_views_preflight_and_request_pass_through_the_relay_over_https() {
    let (_home, info) = daemon_with_https().await;
    let relay = Relay::start().await.unwrap();
    relay.set_token(Some(info.token.clone()));
    relay.set_upstream(Some(https_of(&info)));
    let origin = "Origin: smithagents://app\r\n";

    let preflight = format!(
        "OPTIONS /v1/health HTTP/1.1\r\nHost: 127.0.0.1\r\n{origin}\
         Access-Control-Request-Method: GET\r\n\
         Access-Control-Request-Headers: authorization\r\n\r\n"
    );
    let mut first = sends_tcp(&relay, preflight.as_bytes()).await;
    let (status, headers, _) = read_response(&mut first).await;
    assert_eq!(status, 200, "{headers:?}");
    for wanted in [
        "access-control-allow-origin: smithagents://app",
        "connection: close",
    ] {
        assert!(headers.iter().any(|h| h == wanted), "{wanted}: {headers:?}");
    }
    assert!(
        headers.iter().any(|h| h
            .strip_prefix("access-control-allow-headers: ")
            .is_some_and(|allowed| allowed.contains("authorization"))),
        "{headers:?}"
    );
    assert!(until_closed(&mut first).await.is_empty());

    let request = format!(
        "GET /v1/health HTTP/1.1\r\nHost: 127.0.0.1\r\n{origin}\
         Authorization: Bearer {}\r\n\r\n",
        info.token.expose()
    );
    let mut second = sends_tcp(&relay, request.as_bytes()).await;
    let (status, headers, body) = read_response(&mut second).await;
    assert_eq!(status, 200);
    assert!(
        headers
            .iter()
            .any(|h| h == "access-control-allow-origin: smithagents://app"),
        "{headers:?}"
    );
    let health: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert_eq!(health["pid"], info.pid);
}

#[tokio::test]
async fn tcp_gate_rejects_disallowed_cors_preflight_origin_without_dialing_upstream() {
    let server = TlsServer::start(Answers::LikeADaemon, answer_and_close).await;
    let relay = Relay::start().await.unwrap();
    relay.set_token(Some(test_token()));
    relay.set_upstream(Some(server.upstream()));

    let evil_preflight =
        b"OPTIONS /v1/health HTTP/1.1\r\nHost: 127.0.0.1\r\nOrigin: https://evil.example\r\n\
         Access-Control-Request-Method: GET\r\n\
         Access-Control-Request-Headers: authorization\r\n\r\n";
    let mut conn = sends_tcp(&relay, evil_preflight).await;
    let (status, headers, _body) = read_response(&mut conn).await;
    assert_eq!(status, 403, "{headers:?}");
    assert!(
        headers
            .iter()
            .all(|h| !h.starts_with("access-control-allow-origin:")),
        "disallowed origin must not receive access-control-allow-origin: {headers:?}"
    );
    assert_eq!(server.accepted.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn the_relay_keeps_its_port_and_follows_its_upstream() {
    let (_home, info) = daemon_with_https().await;
    // No late `sign_ins_updated` of the daemon's start may arrive on the
    // events stream below, which is expected to be revoked.
    seq_after_the_start_sign_in_check(&Client::new(&info), 1 + K).await;
    let relay = Relay::start().await.unwrap();
    relay.set_token(Some(info.token.clone()));
    let port = relay.port();
    assert_eq!(
        format!("{relay:?}"),
        format!("Relay {{ port: {port}, .. }}")
    );

    let (_forward_dir, socket) = forward_to(info.port).await;
    relay.set_upstream(Some(Upstream::Plain { socket }));
    let plain = through(&relay, &info);
    let health = within("health over the plain upstream", plain.health())
        .await
        .unwrap();
    assert_eq!(health.pid, info.pid);
    let mut events = within("the events socket", plain.events(Some(health.latest_seq)))
        .await
        .unwrap();

    // Clearing the upstream revokes open tunnels on the superseded route and
    // rejects new connections immediately.
    relay.set_upstream(None);
    let mut fresh = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    assert_closed(&mut fresh).await;
    let revoked = within("open events stream to close on revocation", events.next()).await;
    assert!(
        matches!(revoked, Some(Err(_)) | None),
        "clearing the upstream must revoke in-flight tunnels, got {revoked:?}"
    );
    if revoked.is_some() {
        assert!(events.next().await.is_none());
    }

    relay.set_upstream(Some(https_of(&info)));
    let https = through(&relay, &info);
    let health = within("health over HTTPS", https.health()).await.unwrap();
    assert_eq!(health.pid, info.pid);
    assert_eq!(relay.port(), port);
}

#[test]
fn the_relays_limits_are_the_designs() {
    assert_eq!(
        RelayLimits::default(),
        RelayLimits {
            held: 128,
            tls_carried: 32,
            waiting: 64,
            turn: Duration::from_secs(10),
        }
    );
}

/// What a daemon answers a request without the token: one answer, then it
/// closes the connection.
const UNAUTHORIZED: &[u8] =
    b"HTTP/1.1 401 Unauthorized\r\nConnection: close\r\nContent-Length: 0\r\n\r\n";

/// A handler that answers the first request head as a daemon answers one
/// without the token, and then closes.
async fn answer_and_close(mut stream: ServerStream) {
    let mut head = Vec::new();
    let mut buf = [0u8; 1024];
    while !head.windows(4).any(|w| w == b"\r\n\r\n") {
        match stream.read(&mut buf).await {
            Ok(0) | Err(_) => return,
            Ok(n) => head.extend_from_slice(&buf[..n]),
        }
    }
    let _ = stream.write_all(UNAUTHORIZED).await;
    let _ = stream.shutdown().await;
}

/// A turn is waited for as long as every wait of these tests, so a test
/// that needs a turn back does not depend on how fast it comes.
fn patient(limits: RelayLimits) -> RelayLimits {
    RelayLimits {
        turn: PATIENCE,
        ..limits
    }
}

/// The upstream answered and closed: the relay closes the local side and
/// frees the turn, though the local peer never reads or closes.
#[tokio::test]
async fn a_turn_comes_back_when_the_upstream_closes_though_the_local_peer_never_reads() {
    let server = TlsServer::start(Answers::LikeADaemon, answer_and_close).await;
    let one = patient(RelayLimits {
        tls_carried: 1,
        ..RelayLimits::default()
    });
    let relay = relay_to(server.upstream(), one).await;
    let request = b"GET / HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n";

    let mut silent = sends(&relay, request).await;
    let mut next = sends(&relay, request).await;
    assert_eq!(until_closed(&mut next).await, UNAUTHORIZED);
    // The first got its answer and was closed while it read nothing.
    assert_eq!(until_closed(&mut silent).await, UNAUTHORIZED);
    assert_eq!(server.accepted.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn sixteen_peers_that_never_read_or_close_do_not_stop_a_seventeenth() {
    let server = TlsServer::start(Answers::LikeADaemon, answer_and_close).await;
    let relay = relay_to(server.upstream(), patient(RelayLimits::default())).await;
    let request = b"GET / HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n";
    let mut silent = Vec::new();
    for _ in 0..16 {
        silent.push(sends(&relay, request).await);
    }
    let mut seventeenth = sends(&relay, request).await;
    assert_eq!(until_closed(&mut seventeenth).await, UNAUTHORIZED);
    drop(silent);
}

#[tokio::test]
async fn a_connection_beyond_the_waiting_ones_is_closed_at_accept() {
    let server = TlsServer::start(Answers::LikeADaemon, echo).await;
    let limits = patient(RelayLimits {
        tls_carried: 2,
        waiting: 3,
        ..RelayLimits::default()
    });
    let relay = relay_to(server.upstream(), limits).await;
    let mut open = vec![carried(&relay, b'x').await, carried(&relay, b'y').await];
    let mut waiting = Vec::new();
    for byte in *b"abc" {
        waiting.push(sends(&relay, &[byte]).await);
    }

    let mut one_too_many = sends(&relay, b"z").await;
    assert_closed(&mut one_too_many).await;
    // Accepted in order: the three were waiting when it was turned away.
    assert_eq!(server.accepted.load(Ordering::SeqCst), 2);

    // A carried one ends, and the first to wait is carried, its byte with it.
    drop(open.remove(0));
    let mut back = [0u8; 1];
    within("the first waiting one", waiting[0].read_exact(&mut back))
        .await
        .unwrap();
    assert_eq!(&back, b"a");
    assert_eq!(server.accepted.load(Ordering::SeqCst), 3);
}

#[tokio::test]
async fn a_connection_that_gets_no_turn_in_time_is_closed() {
    let server = TlsServer::start(Answers::LikeADaemon, echo).await;
    let turn = Duration::from_millis(200);
    let limits = RelayLimits {
        tls_carried: 1,
        waiting: 4,
        turn,
        ..RelayLimits::default()
    };
    let relay = relay_to(server.upstream(), limits).await;
    let _open = carried(&relay, b'x').await;

    let asked = Instant::now();
    let mut late = sends(&relay, b"y").await;
    assert_closed(&mut late).await;
    assert!(asked.elapsed() >= turn, "closed before its wait was over");
    assert_eq!(server.accepted.load(Ordering::SeqCst), 1);
}

/// Turns held on a dead HTTPS path do not block the path the relay is
/// switched to: each upstream set has its own count, and a port-forward
/// has none.
#[tokio::test]
async fn each_upstream_set_has_its_own_turns() {
    let first = TlsServer::start(Answers::LikeADaemon, echo).await;
    let two = patient(RelayLimits {
        tls_carried: 2,
        ..RelayLimits::default()
    });
    let relay = relay_to(first.upstream(), two).await;
    let mut held = [carried(&relay, b'x').await, carried(&relay, b'y').await];

    let second = TlsServer::start(Answers::LikeADaemon, echo).await;
    relay.set_upstream(Some(second.upstream()));
    let _on_second = carried(&relay, b'z').await;
    assert_eq!(second.accepted.load(Ordering::SeqCst), 1);

    let forward = PlainServer::start().await;
    relay.set_upstream(Some(Upstream::Plain {
        socket: forward.socket.clone(),
    }));
    let mut forwarded = Vec::new();
    for byte in *b"123" {
        forwarded.push(carried(&relay, byte).await);
    }
    assert_eq!(forward.most_open.load(Ordering::SeqCst), 3);

    // Superseded routes are cancelled so held connections on `first` are closed
    // instead of pinning permits indefinitely.
    assert_closed(&mut held[0]).await;
}

#[tokio::test]
async fn a_failed_upstream_gives_its_turn_back() {
    let server = TlsServer::closing_first(16, echo).await;
    let relay = relay_to(server.upstream(), RelayLimits::default()).await;
    for _ in 0..16 {
        let mut refused = sends(&relay, b"x").await;
        assert_closed(&mut refused).await;
    }
    let _carried = carried(&relay, b'y').await;
    assert_eq!(server.accepted.load(Ordering::SeqCst), 17);
}

/// A Unix-domain listener at `<a private scratch folder>/forward`, as a
/// port-forward's local end is. The folder goes with the returned guard.
fn socket_listener() -> (tempfile::TempDir, PathBuf, UnixListener) {
    // tempfile makes its folders 0700.
    let dir = tempfile::tempdir().unwrap();
    let socket = dir.path().join("forward");
    assert!(
        socket.as_os_str().len() <= 100,
        "a scratch path too long for a socket: {}",
        socket.display()
    );
    let listener = UnixListener::bind(&socket).unwrap();
    (dir, socket, listener)
}

/// A port-forward's local end that carries each connection to
/// 127.0.0.1:`port`, as `ssh -L <socket>:127.0.0.1:<port>` does.
async fn forward_to(port: u16) -> (tempfile::TempDir, PathBuf) {
    let (dir, socket, listener) = socket_listener();
    tokio::spawn(async move {
        while let Ok((mut local, _)) = listener.accept().await {
            tokio::spawn(async move {
                if let Ok(mut tcp) = TcpStream::connect(("127.0.0.1", port)).await {
                    let _ = tokio::io::copy_bidirectional(&mut local, &mut tcp).await;
                }
            });
        }
    });
    (dir, socket)
}

/// A port-forward's local end that writes back what it reads and counts
/// its connections.
struct PlainServer {
    socket: PathBuf,
    open: Arc<AtomicUsize>,
    most_open: Arc<AtomicUsize>,
    _dir: tempfile::TempDir,
}

impl PlainServer {
    async fn start() -> Self {
        let (dir, socket, listener) = socket_listener();
        let open = Arc::new(AtomicUsize::new(0));
        let most_open = Arc::new(AtomicUsize::new(0));
        let (o, m) = (open.clone(), most_open.clone());
        tokio::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                let now = o.fetch_add(1, Ordering::SeqCst) + 1;
                m.fetch_max(now, Ordering::SeqCst);
                let o = o.clone();
                tokio::spawn(async move {
                    let mut buf = [0u8; 1024];
                    while let Ok(n @ 1..) = stream.read(&mut buf).await {
                        if stream.write_all(&buf[..n]).await.is_err() {
                            break;
                        }
                    }
                    o.fetch_sub(1, Ordering::SeqCst);
                });
            }
        });
        Self {
            socket,
            open,
            most_open,
            _dir: dir,
        }
    }
}

/// At least `wanted` open files for this test process, when the system
/// lets it raise its own limit (a soft limit of 256, macOS's default for a
/// shell, is too few for 129 connections held at both ends here).
fn at_least_open_files(wanted: u64) {
    use rustix::process::{getrlimit, setrlimit, Resource};

    let limit = getrlimit(Resource::Nofile);
    if limit.current.is_some_and(|current| current < wanted) {
        let current = Some(limit.maximum.map_or(wanted, |most| most.min(wanted)));
        setrlimit(
            Resource::Nofile,
            rustix::process::Rlimit { current, ..limit },
        )
        .unwrap();
    }
}

/// A connection to the relay that is carried to an echoing upstream, asked
/// again while the relay closes it: a place given back a moment ago may not
/// be free yet.
async fn carried_once_free(relay: &Relay, byte: u8) -> UnixStream {
    within("a place in the relay", async {
        loop {
            let mut local = sends(relay, &[byte]).await;
            let mut back = [0u8; 1];
            if local.read_exact(&mut back).await.is_ok() {
                assert_eq!(back, [byte]);
                return local;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
}

/// One cap for the whole relay: 128 connections at once, a port-forward's
/// included. The 129th is closed at accept, nothing read from it, and never
/// reaches the upstream. One that ends gives its place back.
#[tokio::test]
async fn the_relay_holds_at_most_128_connections_a_forward_s_included() {
    at_least_open_files(2048);
    let forward = PlainServer::start().await;
    let relay = Relay::start().await.unwrap();
    relay.set_upstream(Some(Upstream::Plain {
        socket: forward.socket.clone(),
    }));
    let mut open = Vec::new();
    for n in 0..128u32 {
        open.push(carried(&relay, (n % 200) as u8).await);
    }
    assert_eq!(forward.open.load(Ordering::SeqCst), 128);

    let mut the_129th = sends(&relay, b"x").await;
    assert_closed(&mut the_129th).await;
    assert_eq!(forward.most_open.load(Ordering::SeqCst), 128);

    // One ends: a place comes back.
    drop(open.pop());
    let again = carried_once_free(&relay, b'y').await;
    assert_eq!(forward.most_open.load(Ordering::SeqCst), 128);
    // Over HTTPS too: switching the route revokes the superseded plain tunnels
    // and frees their held permits immediately so HTTPS traffic is admitted.
    let server = TlsServer::start(Answers::LikeADaemon, echo).await;
    relay.set_upstream(Some(server.upstream()));
    within("plain tunnels to drop on route switch", async {
        while forward.open.load(Ordering::SeqCst) > 0 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await;
    drop(open);
    drop(again);
    let _over_https = carried(&relay, b'z').await;
    assert_eq!(server.accepted.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn dropping_the_relay_closes_its_port_and_every_connection() {
    let upstream = PlainServer::start().await;
    let relay = Relay::start().await.unwrap();
    let port = relay.port();
    relay.set_upstream(Some(Upstream::Plain {
        socket: upstream.socket.clone(),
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

/// A plain HTTP server on a port-forward's local end that answers every
/// request as a daemon's health would, keeps its connections alive, and
/// counts them.
async fn health_server() -> (tempfile::TempDir, PathBuf, Arc<AtomicUsize>) {
    let (dir, socket, listener) = socket_listener();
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
    (dir, socket, accepted)
}

/// The daemon's HTTPS listener closes a connection whose next request head
/// has not come within 10 s, also one kept alive between requests. The
/// client keeps an idle connection for less than that (5 s), so one the
/// relay carries is never cut by the daemon between two requests. The idle
/// time is passed in short here; the wait is longer than it, the only bound.
#[tokio::test]
async fn a_connection_left_idle_past_the_pools_time_is_not_reused() {
    let (_dir, socket, accepted) = health_server().await;
    let relay = Relay::start().await.unwrap();
    relay.set_token(Some("t".into()));
    relay.set_upstream(Some(Upstream::Plain { socket }));
    let idle = Duration::from_millis(100);
    let info = DaemonInfo {
        pid: 1,
        port: relay.port(),
        token: "t".into(),
        version: "0".into(),
        tls: None,
    };
    let client = Client::with_pool_idle(&info, idle);

    within("health", client.health()).await.unwrap();
    tokio::time::sleep(idle * 3).await;
    within("health", client.health()).await.unwrap();
    assert_eq!(accepted.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn half_close_on_local_write_side_drains_multi_kb_upstream_response() {
    let (dir, socket, listener) = socket_listener();
    let expected: Vec<u8> = (0..(64 * 1024)).map(|i| (i % 251) as u8).collect();
    let payload = expected.clone();
    tokio::spawn(async move {
        let (mut upstream, _) = listener.accept().await.unwrap();
        let mut req = [0u8; 4];
        upstream.read_exact(&mut req).await.unwrap();
        assert_eq!(&req, b"PING");
        // Wait until the client half-closes before writing multi-KB chunks back.
        let mut eof = [0u8; 1];
        assert_eq!(upstream.read(&mut eof).await.unwrap(), 0);
        for chunk in payload.chunks(4096) {
            upstream.write_all(chunk).await.unwrap();
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
        let _ = upstream.shutdown().await;
    });

    let relay = Relay::start().await.unwrap();
    relay.set_upstream(Some(Upstream::Plain { socket }));
    let mut local = UnixStream::connect(relay.socket_path().unwrap())
        .await
        .unwrap();
    local.write_all(b"PING").await.unwrap();
    local.shutdown().await.unwrap();

    let got = until_closed(&mut local).await;
    assert_eq!(got, expected);
    drop(dir);
}

#[tokio::test]
async fn queued_peer_disconnect_while_waiting_releases_permit_without_upstream_dial() {
    let server = TlsServer::start(Answers::LikeADaemon, echo).await;
    let limits = RelayLimits {
        tls_carried: 1,
        waiting: 4,
        turn: Duration::from_secs(5),
        ..RelayLimits::default()
    };
    let relay = relay_to(server.upstream(), limits).await;

    let mut first = carried(&relay, b'1').await;
    let waiting_b = sends(&relay, b"B").await;
    tokio::time::sleep(Duration::from_millis(30)).await;
    let mut waiting_c = sends(&relay, b"C").await;
    tokio::time::sleep(Duration::from_millis(30)).await;

    // B disconnects while still waiting in the queue; upstream never sees B.
    drop(waiting_b);
    tokio::time::sleep(Duration::from_millis(30)).await;

    // Release slot 1; C must receive its echo immediately and total dials stay 2.
    drop(first.shutdown().await);
    drop(first);
    let mut back = [0u8; 1];
    within(
        "waiting peer C after B disconnected",
        waiting_c.read_exact(&mut back),
    )
    .await
    .unwrap();
    assert_eq!(&back, b"C");
    assert_eq!(server.accepted.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn tcp_gate_rejects_missing_or_wrong_token_without_dialing_upstream() {
    let server = TlsServer::start(Answers::LikeADaemon, answer_and_close).await;
    let relay = Relay::start().await.unwrap();
    relay.set_token(Some(test_token()));
    relay.set_upstream(Some(server.upstream()));

    let mut unauth = sends_tcp(
        &relay,
        b"GET /v1/health HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n",
    )
    .await;
    let (status, _, _) = read_response(&mut unauth).await;
    assert_eq!(status, 401);

    let mut wrong = sends_tcp(
        &relay,
        b"GET /v1/health HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer wrong\r\n\r\n",
    )
    .await;
    let (status, _, _) = read_response(&mut wrong).await;
    assert_eq!(status, 401);

    // Query token on /v1/events is admitted (only /v1/events supports ?token=).
    let query_req = format!(
        "GET /v1/events?token={} HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n",
        test_token().expose()
    );
    let mut allowed = sends_tcp(&relay, query_req.as_bytes()).await;
    assert_eq!(until_closed(&mut allowed).await, UNAUTHORIZED);
    assert_eq!(server.accepted.load(Ordering::SeqCst), 1);
}

/// Strangers on the TCP port hold none of the relay's places while their
/// head is read: a head without the token after them is answered, the
/// app's own socket connections are carried, and so is a token holder
/// whose head comes in two writes, with every byte it sent.
#[tokio::test]
async fn strangers_on_the_tcp_port_hold_no_place_of_the_relays() {
    let forward = PlainServer::start().await;
    let relay = relay_to(
        Upstream::Plain {
            socket: forward.socket.clone(),
        },
        RelayLimits {
            held: 3,
            ..RelayLimits::default()
        },
    )
    .await;
    // More strangers than there are places, saying nothing.
    let mut strangers = Vec::new();
    for _ in 0..8 {
        strangers.push(
            TcpStream::connect(("127.0.0.1", relay.port()))
                .await
                .unwrap(),
        );
    }
    // The listener hands connections over in order: this one is read
    // after the eight, and answered.
    let mut asked = sends_tcp(
        &relay,
        b"GET /v1/health HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n",
    )
    .await;
    let (status, _, _) = read_response(&mut asked).await;
    assert_eq!(status, 401);
    let _one = carried(&relay, b'1').await;
    let _two = carried(&relay, b'2').await;
    // A token holder's head in two writes: read whole, then every byte
    // read goes upstream first (the upstream echoes).
    let head = request_with_token(test_token().expose());
    let (start, rest) = head.split_at(16);
    let mut holder = TcpStream::connect(("127.0.0.1", relay.port()))
        .await
        .unwrap();
    holder.write_all(start.as_bytes()).await.unwrap();
    tokio::time::sleep(Duration::from_millis(50)).await;
    holder.write_all(rest.as_bytes()).await.unwrap();
    let mut back = vec![0u8; head.len()];
    within("the head echoed back", holder.read_exact(&mut back))
        .await
        .unwrap();
    assert_eq!(back, head.as_bytes());
    assert_eq!(forward.open.load(Ordering::SeqCst), 3);
    drop(strangers);
}

/// At most 32 heads are read at once: a TCP connection beyond them is
/// closed at accept, unread, and once the strangers go a head is read
/// again.
#[tokio::test]
async fn a_tcp_connection_beyond_the_heads_being_read_is_closed_at_accept() {
    let forward = PlainServer::start().await;
    let relay = relay_to(
        Upstream::Plain {
            socket: forward.socket.clone(),
        },
        RelayLimits::default(),
    )
    .await;
    let unauthorized = b"GET /v1/health HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n";
    let mut strangers = Vec::new();
    for _ in 0..32 {
        strangers.push(
            TcpStream::connect(("127.0.0.1", relay.port()))
                .await
                .unwrap(),
        );
    }
    let mut one_too_many = TcpStream::connect(("127.0.0.1", relay.port()))
        .await
        .unwrap();
    // It may be closed before this write: that is the point.
    let _ = one_too_many.write_all(unauthorized).await;
    assert_closed(&mut one_too_many).await;
    drop(strangers);
    within("a head read again", async {
        loop {
            let mut next = TcpStream::connect(("127.0.0.1", relay.port()))
                .await
                .unwrap();
            let _ = next.write_all(unauthorized).await;
            let mut status = [0u8; 12];
            if next.read_exact(&mut status).await.is_ok() {
                assert_eq!(&status, b"HTTP/1.1 401");
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await;
}

/// The app's own socket connections never share the 32 head slots of the
/// TCP port: with every slot taken by strangers, one is carried at once.
#[tokio::test]
async fn a_socket_client_is_carried_while_every_head_slot_holds_a_stranger() {
    let forward = PlainServer::start().await;
    let relay = relay_to(
        Upstream::Plain {
            socket: forward.socket.clone(),
        },
        RelayLimits::default(),
    )
    .await;
    let mut strangers = Vec::new();
    for _ in 0..32 {
        strangers.push(
            TcpStream::connect(("127.0.0.1", relay.port()))
                .await
                .unwrap(),
        );
    }
    // One more is closed at accept: every slot is known to be taken.
    let mut one_too_many = TcpStream::connect(("127.0.0.1", relay.port()))
        .await
        .unwrap();
    assert_closed(&mut one_too_many).await;
    let _carried = carried(&relay, b'k').await;
    drop(strangers);
}

/// A connection the gate admits that finds every place of the relay taken
/// is closed, and gives its head slot back: after more of them than there
/// are slots, a stranger's head is still read and answered.
#[tokio::test]
async fn an_admitted_tcp_connection_with_no_place_free_is_closed_and_frees_its_slot() {
    let forward = PlainServer::start().await;
    let relay = relay_to(
        Upstream::Plain {
            socket: forward.socket.clone(),
        },
        RelayLimits {
            held: 1,
            ..RelayLimits::default()
        },
    )
    .await;
    let _place = carried(&relay, b'p').await;
    let head = request_with_token(test_token().expose());
    for _ in 0..40 {
        let mut admitted = sends_tcp(&relay, head.as_bytes()).await;
        assert_closed(&mut admitted).await;
    }
    let mut stranger = sends_tcp(
        &relay,
        b"GET /v1/health HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n",
    )
    .await;
    let (status, _, _) = read_response(&mut stranger).await;
    assert_eq!(status, 401);
}

#[tokio::test]
async fn emfile_accept_backoff_does_not_starve_reaping_finished_connections() {
    let forward = PlainServer::start().await;
    let relay = Relay::start_with(RelayLimits {
        held: 2,
        ..RelayLimits::default()
    })
    .await
    .unwrap();
    relay.set_upstream(Some(Upstream::Plain {
        socket: forward.socket.clone(),
    }));

    let mut c1 = carried(&relay, b'1').await;
    let c2 = carried(&relay, b'2').await;

    // Trigger EMFILE accept backoff (~1s), then immediately drop c1.
    let emfile = io::Error::from_raw_os_error(rustix::io::Errno::MFILE.raw_os_error());
    relay.test_inject_accept_error(emfile);
    tokio::time::sleep(Duration::from_millis(20)).await;
    drop(c1.shutdown().await);
    drop(c1);

    // Wait for c1's connection task to be reaped while backoff is still active!
    within("c1 to be reaped during EMFILE backoff", async {
        while forward.open.load(Ordering::SeqCst) > 1 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await;

    // Once backoff expires (~1s), a new connection must acquire the freed held permit.
    let _c3 = carried_once_free(&relay, b'3').await;
    drop(c2);
}

#[tokio::test]
async fn connect_pinned_supports_ipv6_loopback_literal() {
    use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};

    let cert = rcgen::generate_simple_self_signed(vec!["::1".into(), "localhost".into()]).unwrap();
    let cert_der = CertificateDer::from(cert.cert.der().to_vec());
    let key_der = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(cert.signing_key.serialize_der()));
    let fingerprint = Fingerprint::of_der(&cert_der);

    let mut provider = rustls::crypto::aws_lc_rs::default_provider();
    provider.cipher_suites.retain(|cs| {
        matches!(
            cs.suite(),
            rustls::CipherSuite::TLS13_AES_256_GCM_SHA384
                | rustls::CipherSuite::TLS13_AES_128_GCM_SHA256
                | rustls::CipherSuite::TLS13_CHACHA20_POLY1305_SHA256
        )
    });
    let server_cfg = rustls::ServerConfig::builder_with_provider(Arc::new(provider))
        .with_protocol_versions(&[&rustls::version::TLS13])
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(vec![cert_der], key_der)
        .unwrap();
    let acceptor = tokio_rustls::TlsAcceptor::from(Arc::new(server_cfg));

    let Ok(listener) = TcpListener::bind((std::net::Ipv6Addr::LOCALHOST, 0)).await else {
        // Host without IPv6 loopback enabled.
        return;
    };
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        if let Ok((tcp, _)) = listener.accept().await {
            if let Ok(mut tls) = acceptor.accept(tcp).await {
                let mut buf = [0u8; 4];
                if tls.read_exact(&mut buf).await.is_ok() {
                    let _ = tls.write_all(&buf).await;
                    let _ = tls.shutdown().await;
                }
            }
        }
    });

    let mut stream = within(
        "pinned IPv6 connection",
        connect_pinned("[::1]", port, &fingerprint),
    )
    .await
    .unwrap();
    stream.write_all(b"ping").await.unwrap();
    let mut reply = [0u8; 4];
    stream.read_exact(&mut reply).await.unwrap();
    assert_eq!(&reply, b"ping");
}
