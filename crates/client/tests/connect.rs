//! Connecting to a remote daemon, every time: `Connector` with a scripted
//! `Remote` (answers queued per call, forwards that carry a socket in a
//! private scratch folder to a loopback port as `ssh -L` does), with a
//! daemon the test starts with `--listen 127.0.0.1:0` or a plain HTTP
//! server standing for one; and end to end with `fake-ssh` and the daemon
//! put by hand on a fake remote. The real `ssh` is never run, and nothing
//! reads this machine's SSH configuration, keys or agent.
//!
//! No assertion needs anything to be fast: a limit a test must see pass is
//! passed in short. No failure message prints a token or a fingerprint.

mod common;

use std::future::Future;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use smithagents_client::remote::{
    CheckReport, ConnectLimits, Connected, Connector, DaemonFound, ForwardReason, PathInUse,
    Remote, RemoteConfig, RemoteError, Route, SshRemote,
};
use smithagents_client::{Client, ClientError, SpawnOptions};
use smithagents_core::daemon::{
    read_lockfile, DaemonInfo, DaemonVersion, Fingerprint, HostInfo, TlsEndpoint,
};
use smithagents_core::PROTOCOL;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

use common::{
    an_agent_answers, check_report, connect_patiently, daemon_bin, echo, ensure_ready, fake_claude,
    free_port, https_on, no_agy_or_codex, pid_alive, running, scripted_config, shell_script,
    stop_daemon, Answers, Asked, FakeRemote, Forwards, ScriptedRemote, ServerStream, TestHome,
    TlsServer,
};

/// Bounds each wait: a hang is a failure, not a stuck run.
const PATIENCE: Duration = Duration::from_secs(60);

async fn within<T>(what: &str, fut: impl Future<Output = T>) -> T {
    tokio::time::timeout(PATIENCE, fut)
        .await
        .unwrap_or_else(|_| panic!("{what} did not finish within {PATIENCE:?}"))
}

fn localhost() -> String {
    "127.0.0.1".to_owned()
}

/// The options of a daemon started by a test in the scratch home `home`:
/// fake-claude, no real agy or Codex, HTTPS on `127.0.0.1` at a port the
/// system picks.
fn daemon_options(home: &TestHome) -> SpawnOptions {
    let mut options = SpawnOptions {
        args: vec![
            "--claude-bin".into(),
            fake_claude().into(),
            "--listen".into(),
            "127.0.0.1:0".into(),
        ],
        env: vec![],
    };
    options.args.extend(no_agy_or_codex(home.path()));
    options
}

/// A daemon started by the test in a scratch home, with [`daemon_options`],
/// and its lockfile. Started with [`ensure_ready`], which asks again while
/// it is still starting. The home stops it on drop, also one still
/// starting.
async fn daemon() -> (TestHome, DaemonInfo) {
    let home = TestHome::new();
    let info = daemon_in(&home).await;
    (home, info)
}

/// The lockfile of a daemon started in `home`, as [`daemon`] does.
async fn daemon_in(home: &TestHome) -> DaemonInfo {
    ensure_ready(home, daemon_bin(), &daemon_options(home)).await;
    let info = read_lockfile(home.path())
        .unwrap()
        .expect("the daemon wrote its lockfile");
    assert!(info.tls.is_some(), "the daemon serves no HTTPS");
    info
}

/// `info` with its HTTPS listener at `port`, the fingerprint kept.
fn on_tls_port(info: &DaemonInfo, port: u16) -> DaemonInfo {
    let mut info = info.clone();
    info.tls.as_mut().expect("the daemon serves HTTPS").port = port;
    info
}

/// A scripted remote of a runtime with HTTPS reached at 127.0.0.1, whose
/// check finds the daemon `info` running.
fn https_remote(info: &DaemonInfo) -> Arc<ScriptedRemote> {
    let remote = ScriptedRemote::new(scripted_config(https_on(0), Some("127.0.0.1")));
    remote.answer_checks(vec![running(info)]);
    remote
}

/// A scripted remote of a runtime that always uses the forward, whose
/// check finds the daemon `info` running.
fn forward_remote(info: &DaemonInfo) -> Arc<ScriptedRemote> {
    let remote = ScriptedRemote::new(scripted_config(None, None));
    remote.answer_checks(vec![running(info)]);
    remote
}

async fn connector(remote: &Arc<ScriptedRemote>) -> Connector {
    Connector::start(
        Arc::clone(remote) as Arc<dyn Remote>,
        DaemonVersion::this_build(),
    )
    .await
    .unwrap()
}

async fn connect(c: &mut Connector) -> Result<Connected, RemoteError> {
    within("the connect", c.connect()).await
}

/// The port a client talks to, from its `Debug` (which shows only that).
fn client_port(client: &Client) -> String {
    let shown = format!("{client:?}");
    let port = shown
        .split("port: ")
        .nth(1)
        .expect("a client shows its port");
    port.split(|c: char| !c.is_ascii_digit())
        .next()
        .unwrap()
        .to_owned()
}

/// The digits of `info`'s fingerprint, without `sha256:`.
fn fingerprint_digits(info: &DaemonInfo) -> String {
    let tls = info.tls.as_ref().expect("the daemon serves HTTPS");
    tls.fingerprint.as_str()["sha256:".len()..].to_owned()
}

#[tokio::test]
async fn https_is_used_when_the_port_answers_with_the_daemons_certificate() {
    let (_home, info) = daemon().await;
    let tls = info.tls.clone().unwrap();
    let remote = https_remote(&info);
    let mut c = connector(&remote).await;

    let connected = connect(&mut c).await.unwrap();
    assert_eq!(
        connected.path,
        PathInUse::Https {
            host: localhost(),
            port: tls.port
        }
    );
    assert_eq!(connected.pid, info.pid);
    assert_eq!(connected.token, info.token);
    assert_eq!(connected.host, Some(HostInfo::this_machine()));
    // The client talks to the relay, not to the daemon's own port.
    assert_eq!(client_port(&connected.client), c.relay_port().to_string());
    let health = connected.client.health().await.unwrap();
    assert_eq!(health.host, Some(HostInfo::this_machine()));
    assert_eq!(health.pid, info.pid);
    // The address was set: no route asked, and no forward.
    assert_eq!(remote.asked(), [Asked::Check]);
    assert_eq!(remote.open_forwards(), 0);

    // What a connect shows names no token, no fingerprint and no home.
    let home = HostInfo::this_machine().user_home.unwrap();
    for shown in [
        format!("{connected:?}"),
        format!("{connected:#?}"),
        format!("{:?}", connected.path),
        format!("{c:?}"),
    ] {
        assert!(!shown.contains(info.token.expose()), "the token is shown");
        assert!(
            !shown.contains(&fingerprint_digits(&info)),
            "the fingerprint is shown"
        );
        assert!(!shown.contains(&home), "the home is shown: {shown}");
    }

    // Without an address, `ssh -G`'s host is the address.
    let remote = ScriptedRemote::new(scripted_config(https_on(0), None));
    remote.answer_checks(vec![running(&info)]);
    remote.answer_routes(vec![Ok(Route::Direct { host: localhost() })]);
    let mut c = connector(&remote).await;
    let connected = connect(&mut c).await.unwrap();
    assert_eq!(
        connected.path,
        PathInUse::Https {
            host: localhost(),
            port: tls.port
        }
    );
    assert_eq!(remote.asked(), [Asked::Check, Asked::Route]);
}

#[tokio::test]
async fn a_closed_https_port_uses_the_forward_and_says_why() {
    let (_home, info) = daemon().await;
    let free = free_port();
    let remote = https_remote(&on_tls_port(&info, free));
    let mut c = connector(&remote).await;

    let connected = connect(&mut c).await.unwrap();
    assert_eq!(
        connected.path,
        PathInUse::PortForward(ForwardReason::Unreachable {
            host: localhost(),
            port: free
        })
    );
    // The forward goes to the daemon's loopback port.
    assert_eq!(remote.asked(), [Asked::Check, Asked::Forward(info.port)]);
    assert_eq!(remote.open_forwards(), 1);
    let health = connected.client.health().await.unwrap();
    assert_eq!(health.pid, info.pid);
    assert_eq!(client_port(&connected.client), c.relay_port().to_string());

    drop(c);
    assert_eq!(
        remote.open_forwards(),
        0,
        "the forward went with the connector"
    );
}

/// As a daemon's HTTPS listener that is full does (or that holds this
/// address's 32 already): the connection is accepted and closed at once.
#[tokio::test]
async fn a_port_closed_at_accept_cannot_be_reached() {
    let (_home, info) = daemon().await;
    let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let full = listener.local_addr().unwrap().port();
    let accepted = Arc::new(AtomicUsize::new(0));
    let count = Arc::clone(&accepted);
    tokio::spawn(async move {
        while let Ok((tcp, _)) = listener.accept().await {
            count.fetch_add(1, Ordering::SeqCst);
            drop(tcp);
        }
    });
    let remote = https_remote(&on_tls_port(&info, full));
    let mut c = connector(&remote).await;

    let connected = connect(&mut c).await.unwrap();
    assert_eq!(
        connected.path,
        PathInUse::PortForward(ForwardReason::Unreachable {
            host: localhost(),
            port: full
        })
    );
    assert_eq!(accepted.load(Ordering::SeqCst), 1);
    connected.client.list_repos().await.unwrap();
}

#[tokio::test]
async fn a_port_answered_by_something_else_uses_the_forward_and_never_sees_the_token() {
    let (_home, info) = daemon().await;
    // Another certificate than the lockfile's (the daemon's real one); the
    // lockfile's certificate shown by a server that signs with another key;
    // no TLS 1.3.
    for answers in [
        Answers::LikeADaemon,
        Answers::WithoutTheKey,
        Answers::Tls12Only,
    ] {
        let impostor = TlsServer::start(answers, echo).await;
        let mut lockfile = on_tls_port(&info, impostor.port);
        if answers == Answers::WithoutTheKey {
            // The certificate passes the fingerprint: its handshake's
            // signature is what is refused.
            lockfile.tls.as_mut().unwrap().fingerprint = impostor.fingerprint.clone();
        }
        let remote = https_remote(&lockfile);
        let mut c = connector(&remote).await;

        let connected = connect(&mut c).await.unwrap();
        assert_eq!(
            connected.path,
            PathInUse::PortForward(ForwardReason::Impostor {
                host: localhost(),
                port: impostor.port
            }),
            "{answers:?}"
        );
        connected.client.list_repos().await.unwrap();
        // The probe was its one connection, and not a byte of a request
        // reached it: no request line, no Authorization header.
        impostor.wait_ended(1).await;
        assert_eq!(impostor.accepted.load(Ordering::SeqCst), 1, "{answers:?}");
        assert_eq!(impostor.received.load(Ordering::SeqCst), 0, "{answers:?}");
    }

    // Another service on the port: it answers in plain HTTP.
    let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let other = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((mut tcp, _)) = listener.accept().await {
            tokio::spawn(async move {
                let mut buf = [0u8; 4096];
                let _ = tcp.read(&mut buf).await;
                let _ = tcp
                    .write_all(b"HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\n\r\n")
                    .await;
                while let Ok(1..) = tcp.read(&mut buf).await {}
            });
        }
    });
    let remote = https_remote(&on_tls_port(&info, other));
    let mut c = connector(&remote).await;
    assert_eq!(
        connect(&mut c).await.unwrap().path,
        PathInUse::PortForward(ForwardReason::Impostor {
            host: localhost(),
            port: other
        })
    );
}

#[tokio::test]
async fn always_the_forward_asks_no_route_and_makes_no_tls_connection() {
    let (_home, info) = daemon().await;
    // A server the lockfile names, with its own certificate's fingerprint:
    // a pinned connection to it would pass.
    let decoy = TlsServer::start(Answers::LikeADaemon, echo).await;
    let lockfile = DaemonInfo {
        tls: Some(TlsEndpoint {
            port: decoy.port,
            fingerprint: decoy.fingerprint.clone(),
        }),
        ..info.clone()
    };

    // The runtime always uses the forward. Its daemon was started with
    // HTTPS and still listens there: the reason says that port.
    let remote = forward_remote(&lockfile);
    let mut c = connector(&remote).await;
    let connected = connect(&mut c).await.unwrap();
    assert_eq!(
        connected.path,
        PathInUse::PortForward(ForwardReason::Always {
            still_listens: Some(decoy.port)
        })
    );
    assert_eq!(remote.asked(), [Asked::Check, Asked::Forward(info.port)]);
    assert_eq!(connected.client.health().await.unwrap().pid, info.pid);
    // Started without HTTPS: it listens nowhere else.
    let remote = forward_remote(&DaemonInfo {
        tls: None,
        ..info.clone()
    });
    let mut c = connector(&remote).await;
    assert_eq!(
        connect(&mut c).await.unwrap().path,
        PathInUse::PortForward(ForwardReason::Always {
            still_listens: None
        })
    );

    // The machine is reached through another one.
    let remote = ScriptedRemote::new(scripted_config(https_on(0), None));
    remote.answer_checks(vec![running(&lockfile)]);
    remote.answer_routes(vec![Ok(Route::Proxied {
        host: "build.example".into(),
    })]);
    let mut c = connector(&remote).await;
    let connected = connect(&mut c).await.unwrap();
    assert_eq!(
        connected.path,
        PathInUse::PortForward(ForwardReason::Proxied {
            host: "build.example".into()
        })
    );
    assert_eq!(
        remote.asked(),
        [Asked::Check, Asked::Route, Asked::Forward(info.port)]
    );

    // The running daemon was started without HTTPS: no route either.
    let remote = https_remote(&DaemonInfo {
        tls: None,
        ..info.clone()
    });
    let mut c = connector(&remote).await;
    let connected = connect(&mut c).await.unwrap();
    assert_eq!(
        connected.path,
        PathInUse::PortForward(ForwardReason::NoHttps)
    );
    assert_eq!(remote.asked(), [Asked::Check, Asked::Forward(info.port)]);

    assert_eq!(decoy.accepted.load(Ordering::SeqCst), 0);
}

/// Over pinned HTTPS: the certificate proves the daemon, and the same pid
/// answering is done with no SSH.
#[tokio::test]
async fn a_connected_link_comes_back_without_ssh() {
    let (_home, info) = daemon().await;
    let remote = https_remote(&info);
    let mut c = connector(&remote).await;
    let first = connect(&mut c).await.unwrap();
    let calls = remote.asked().len();

    let second = connect(&mut c).await.unwrap();
    assert_eq!(
        remote.asked().len(),
        calls,
        "the same pid answered: no check"
    );
    assert_eq!(second.path, first.path);
    assert_eq!((second.pid, &second.token), (first.pid, &first.token));
    assert_eq!(second.client.health().await.unwrap().pid, info.pid);
}

/// Over a forward, nothing proves who answers the remote's port: the check
/// says first that the daemon behind it is the same, at the same port, and
/// the forward is kept.
#[tokio::test]
async fn over_a_forward_a_link_comes_back_after_one_check_on_the_same_forward() {
    let (_home, info) = daemon().await;
    let remote = forward_remote(&info);
    let mut c = connector(&remote).await;
    let first = connect(&mut c).await.unwrap();

    let second = connect(&mut c).await.unwrap();
    assert_eq!(
        remote.asked(),
        [Asked::Check, Asked::Forward(info.port), Asked::Check],
        "one check, and no new forward"
    );
    assert_eq!(remote.open_forwards(), 1);
    assert_eq!(second.path, first.path);
    assert_eq!((second.pid, &second.token), (first.pid, &first.token));
    assert_eq!(second.client.health().await.unwrap().pid, info.pid);
}

/// The link pauses its Connector the moment its events stream ends: over a
/// forward the relay then carries nothing (whatever took the remote's port
/// is sent nothing) until the next connect has finished, and that connect
/// keeps the forward after its one check.
#[tokio::test]
async fn a_paused_connector_carries_nothing_to_a_forward_until_it_connects_again() {
    let this = DaemonVersion::this_build();
    let server = HealthServer::start().await;
    server.healthy(4242, &this);
    let lockfile = server.lockfile(4242);
    let remote = forward_remote(&lockfile);
    let mut c = connector(&remote).await;
    connect(&mut c).await.unwrap();
    let through_the_relay = Client::new(&DaemonInfo {
        port: c.relay_port(),
        ..lockfile.clone()
    });
    assert_eq!(through_the_relay.health().await.unwrap().pid, 4242);

    c.pause();
    let sent = server.requests();
    let answer = within(
        "a request through the paused relay",
        through_the_relay.health(),
    )
    .await;
    assert!(answer.is_err(), "the paused relay carried a request");
    assert_eq!(
        server.requests(),
        sent,
        "the forward's port was sent a request"
    );
    assert_eq!(remote.open_forwards(), 1, "the forward is kept");

    let again = connect(&mut c).await.unwrap();
    assert_eq!(
        remote.asked(),
        [Asked::Check, Asked::Forward(server.port), Asked::Check],
        "one check, and no new forward"
    );
    assert_eq!(remote.open_forwards(), 1);
    assert_eq!(again.client.health().await.unwrap().pid, 4242);
    assert_eq!(through_the_relay.health().await.unwrap().pid, 4242);
}

/// A link that stops (a failure it does not retry) keeps its relay's port,
/// where the chat pages still send the token, and lets go of everything that
/// reaches the other machine: the relay carries nothing, and the forward is
/// gone. The next connect, if any, runs every step.
#[tokio::test]
async fn a_disconnected_connector_keeps_its_relay_and_holds_nothing_else() {
    let server = HealthServer::start().await;
    server.healthy(4242, &DaemonVersion::this_build());
    let lockfile = server.lockfile(4242);
    let remote = forward_remote(&lockfile);
    let mut c = connector(&remote).await;
    connect(&mut c).await.unwrap();
    let port = c.relay_port();

    c.disconnect();
    assert!(
        std::net::TcpListener::bind(("127.0.0.1", port)).is_err(),
        "the relay's port was let go of"
    );
    assert_eq!(remote.open_forwards(), 0, "the forward is kept");
    let sent = server.requests();
    let page = Client::new(&DaemonInfo {
        port,
        ..lockfile.clone()
    });
    let answer = within("a request through the relay", page.health()).await;
    assert!(answer.is_err(), "the relay carried a request");
    assert_eq!(server.requests(), sent);

    connect(&mut c).await.unwrap();
    assert_eq!(
        remote.asked(),
        [
            Asked::Check,
            Asked::Forward(server.port),
            Asked::Check,
            Asked::Forward(server.port)
        ],
        "the steps after a disconnect"
    );
    assert_eq!(page.health().await.unwrap().pid, 4242);

    // Over HTTPS: the daemon's listener, played by a server with its own
    // certificate that carries each connection to the daemon, is sent
    // nothing more.
    let (_home, info) = daemon().await;
    let loopback = info.port;
    let listener = TlsServer::start(
        Answers::LikeADaemon,
        move |mut tls: ServerStream| async move {
            if let Ok(mut tcp) = tokio::net::TcpStream::connect(("127.0.0.1", loopback)).await {
                let _ = tokio::io::copy_bidirectional(&mut tls, &mut tcp).await;
            }
        },
    )
    .await;
    let lockfile = DaemonInfo {
        tls: Some(TlsEndpoint {
            port: listener.port,
            fingerprint: listener.fingerprint.clone(),
        }),
        ..info.clone()
    };
    let remote = https_remote(&lockfile);
    let mut c = connector(&remote).await;
    let first = connect(&mut c).await.unwrap();
    assert!(matches!(first.path, PathInUse::Https { .. }));
    c.disconnect();
    let accepted = listener.accepted.load(Ordering::SeqCst);
    let page = Client::new(&DaemonInfo {
        port: c.relay_port(),
        ..info.clone()
    });
    let answer = within("a request through the relay", page.health()).await;
    assert!(answer.is_err(), "the relay carried a request");
    assert_eq!(
        listener.accepted.load(Ordering::SeqCst),
        accepted,
        "the HTTPS port was reached"
    );
}

/// Over pinned HTTPS `pause` changes nothing: the pin proves the daemon, and
/// the next connect asks through the relay as it stands, with no SSH.
#[tokio::test]
async fn a_paused_connector_leaves_https_as_it_is() {
    let (_home, info) = daemon().await;
    let remote = https_remote(&info);
    let mut c = connector(&remote).await;
    let first = connect(&mut c).await.unwrap();
    assert!(matches!(first.path, PathInUse::Https { .. }));

    c.pause();
    // A new client: a new connection through the relay.
    let fresh = Client::new(&DaemonInfo {
        port: c.relay_port(),
        ..info.clone()
    });
    assert_eq!(fresh.health().await.unwrap().pid, info.pid);
    let calls = remote.asked();
    let second = connect(&mut c).await.unwrap();
    assert_eq!(remote.asked(), calls, "no SSH call");
    assert_eq!(second.path, first.path);
}

/// A link already on HTTPS whose new connections the daemon's listener
/// closes at accept (it is full) takes the SSH port-forward at its next
/// connect: step 1's health is closed, and so is the probe.
#[tokio::test]
async fn a_link_on_https_whose_new_connections_are_closed_takes_the_forward_at_its_next_connect() {
    let (_home, info) = daemon().await;
    // The daemon's HTTPS listener, played by a server with a certificate of
    // its own that carries each connection to the daemon's loopback port.
    let loopback = info.port;
    let listener = TlsServer::start(
        Answers::LikeADaemon,
        move |mut tls: ServerStream| async move {
            if let Ok(mut tcp) = tokio::net::TcpStream::connect(("127.0.0.1", loopback)).await {
                let _ = tokio::io::copy_bidirectional(&mut tls, &mut tcp).await;
            }
        },
    )
    .await;
    let lockfile = DaemonInfo {
        tls: Some(TlsEndpoint {
            port: listener.port,
            fingerprint: listener.fingerprint.clone(),
        }),
        ..info.clone()
    };
    let remote = https_remote(&lockfile);
    let mut c = connector(&remote).await;
    let first = connect(&mut c).await.unwrap();
    assert_eq!(
        first.path,
        PathInUse::Https {
            host: localhost(),
            port: listener.port
        }
    );
    assert_eq!(first.client.health().await.unwrap().pid, info.pid);

    listener.close_at_accept();
    let accepted = listener.accepted.load(Ordering::SeqCst);
    c.pause();
    let second = connect(&mut c).await.unwrap();
    assert_eq!(
        second.path,
        PathInUse::PortForward(ForwardReason::Unreachable {
            host: localhost(),
            port: listener.port
        })
    );
    assert_eq!(
        remote.asked(),
        [Asked::Check, Asked::Check, Asked::Forward(info.port)]
    );
    assert!(
        listener.accepted.load(Ordering::SeqCst) >= accepted + 2,
        "step 1's health and the probe were both tried over HTTPS"
    );
    assert_eq!(second.client.health().await.unwrap().pid, info.pid);
}

/// When the daemon behind a forward is gone, whatever takes its port on
/// that machine can answer health as it did: the same pid, version and
/// protocol. The check finds another lockfile (or none, and the start
/// another daemon), and that process is sent nothing more.
#[tokio::test]
async fn a_process_that_took_a_dead_daemons_port_behind_the_forward_is_sent_nothing() {
    let this = DaemonVersion::this_build();
    for (what, pid) in [
        ("another daemon runs", 5151),
        ("none runs, and one is started", 5151),
        ("the same pid, at another port", 4242),
    ] {
        // The daemon, then what took its port: it answers as the daemon did.
        let old = HealthServer::start().await;
        old.healthy(4242, &this);
        let remote = forward_remote(&old.lockfile(4242));
        let mut c = connector(&remote).await;
        connect(&mut c).await.unwrap();
        let sent = old.requests();

        let new = HealthServer::start().await;
        new.healthy(pid, &this);
        let mut expected = vec![Asked::Check, Asked::Forward(old.port), Asked::Check];
        if what.starts_with("none") {
            remote.answer_checks(vec![Ok(check_report(
                DaemonFound::Found(this.clone()),
                None,
            ))]);
            remote.answer_starts(vec![Ok(new.lockfile(pid))]);
            expected.push(Asked::Start);
        } else {
            remote.answer_checks(vec![running(&new.lockfile(pid))]);
        }
        expected.push(Asked::Forward(new.port));

        let connected = connect(&mut c).await.unwrap();
        assert_eq!(connected.pid, pid, "{what}");
        assert_eq!(remote.asked(), expected, "{what}");
        assert_eq!(connected.client.health().await.unwrap().pid, pid, "{what}");
        assert_eq!(
            remote.open_forwards(),
            1,
            "{what}: the old forward was let go of"
        );
        assert_eq!(
            old.requests(),
            sent,
            "{what}: the old port was sent a request"
        );
    }
}

#[tokio::test]
async fn a_daemon_restarted_behind_the_link_is_found_again() {
    let (home, info) = daemon().await;
    let remote = https_remote(&info);
    let mut c = connector(&remote).await;
    let first = connect(&mut c).await.unwrap();
    let port = c.relay_port();

    // Stopped, and another daemon of the home started: a new token, a new
    // certificate, new ports.
    let path = home.path().to_owned();
    tokio::task::spawn_blocking(move || stop_daemon(&path))
        .await
        .unwrap();
    let again = daemon_in(&home).await;
    assert_ne!(fingerprint_digits(&again), fingerprint_digits(&info));
    remote.answer_checks(vec![running(&again)]);

    let second = connect(&mut c).await.unwrap();
    assert_ne!(second.token, first.token);
    assert_ne!(second.pid, first.pid);
    assert_eq!(second.pid, again.pid);
    assert_eq!(c.relay_port(), port);
    assert_eq!(
        second.path,
        PathInUse::Https {
            host: localhost(),
            port: again.tls.as_ref().unwrap().port
        }
    );
    // Step 1 failed, and the lockfile was read again.
    assert_eq!(remote.asked(), [Asked::Check, Asked::Check]);
    assert_eq!(second.client.health().await.unwrap().pid, again.pid);
    // The token from before is the old daemon's: the new one refuses it.
    match first.client.health().await {
        Err(ClientError::Api { status: 401, .. }) => {}
        other => panic!("the old token was not refused: {:?}", other.map(|h| h.pid)),
    }
}

#[tokio::test]
async fn a_forward_whose_ssh_died_is_opened_again() {
    let (_home, info) = daemon().await;
    let remote = forward_remote(&info);
    let mut c = connector(&remote).await;
    connect(&mut c).await.unwrap();
    let forward = Asked::Forward(info.port);
    assert_eq!(remote.asked(), [Asked::Check, forward]);

    // Its socket refuses now: step 1 fails at once, and the steps open a
    // new forward; the dead one is let go of.
    remote.kill_forwards();
    let connected = connect(&mut c).await.unwrap();
    assert_eq!(
        remote.asked(),
        [Asked::Check, forward, Asked::Check, forward]
    );
    assert_eq!(remote.open_forwards(), 1);
    assert_eq!(connected.client.health().await.unwrap().pid, info.pid);

    drop(c);
    assert_eq!(remote.open_forwards(), 0);
}

/// A forward whose connection hangs: step 1 gives up at the health limit
/// (passed in short) and the steps run; a daemon that answers nothing in
/// time is not read again.
#[tokio::test]
async fn a_forward_that_answers_nothing_is_given_up_at_the_health_limit() {
    let (_home, info) = daemon().await;
    let remote = forward_remote(&info);
    let limits = ConnectLimits {
        health: Duration::from_millis(300),
    };
    let mut c = Connector::start_with(
        Arc::clone(&remote) as Arc<dyn Remote>,
        DaemonVersion::this_build(),
        limits,
    )
    .await
    .unwrap();
    // Patient: the limit is short, and a slow machine may need more.
    let mut first = connect(&mut c).await;
    let deadline = Instant::now() + PATIENCE;
    while first.is_err() && Instant::now() < deadline {
        first = connect(&mut c).await;
    }
    first.unwrap();
    let before = remote.asked().len();

    remote.silence_forwards(true);
    assert_eq!(
        connect(&mut c).await.unwrap_err(),
        RemoteError::NotAnswering { in_a_row: 1 }
    );
    let forward = Asked::Forward(info.port);
    assert_eq!(remote.asked()[before..], [Asked::Check, forward]);
    assert_eq!(
        remote.open_forwards(),
        0,
        "a failed connect holds no forward"
    );

    remote.silence_forwards(false);
    let deadline = Instant::now() + PATIENCE;
    loop {
        match connect(&mut c).await {
            Ok(connected) => {
                assert_eq!(connected.pid, info.pid);
                break;
            }
            Err(RemoteError::NotAnswering { .. }) if Instant::now() < deadline => {}
            Err(e) => panic!("{e:?}"),
        }
    }
}

#[tokio::test]
async fn the_daemon_is_started_only_when_it_is_the_right_one_and_not_running() {
    let (_home, info) = daemon().await;
    let this = DaemonVersion::this_build();
    let older = DaemonVersion {
        protocol: PROTOCOL - 1,
        ..this.clone()
    };
    let newer = DaemonVersion {
        protocol: PROTOCOL + 1,
        ..this.clone()
    };
    for (found, running, error) in [
        (DaemonFound::Missing, None, RemoteError::NotInstalled),
        (DaemonFound::Unusable, None, RemoteError::Unusable),
        (
            DaemonFound::Found(older.clone()),
            None,
            RemoteError::Older {
                running: older.clone(),
                needed: this.clone(),
            },
        ),
        (
            DaemonFound::Found(newer.clone()),
            None,
            RemoteError::Newer {
                running: newer.clone(),
                needed: this.clone(),
            },
        ),
        // Running, of another version: not used either.
        (
            DaemonFound::Found(older.clone()),
            Some(info.clone()),
            RemoteError::Older {
                running: older.clone(),
                needed: this.clone(),
            },
        ),
    ] {
        let remote = ScriptedRemote::new(scripted_config(None, None));
        remote.answer_checks(vec![Ok(check_report(found, running))]);
        let mut c = connector(&remote).await;
        assert_eq!(connect(&mut c).await.unwrap_err(), error);
        assert_eq!(remote.asked(), [Asked::Check], "{error:?}: never started");
    }

    // This app's, not running: started once, then connected.
    let remote = ScriptedRemote::new(scripted_config(None, None));
    remote.answer_checks(vec![Ok(check_report(DaemonFound::Found(this), None))]);
    remote.answer_starts(vec![Ok(info.clone())]);
    let mut c = connector(&remote).await;
    let connected = connect(&mut c).await.unwrap();
    assert_eq!(connected.pid, info.pid);
    assert_eq!(
        remote.asked(),
        [Asked::Check, Asked::Start, Asked::Forward(info.port)]
    );
}

/// What the start answers when no daemon started is the connect's answer:
/// a daemon still starting is asked again by the link, not here.
#[tokio::test]
async fn a_start_that_did_not_end_in_a_lockfile_is_answered_as_it_is() {
    for error in [
        RemoteError::DidNotStart {
            exit: None,
            log: vec!["still starting".into()],
        },
        RemoteError::DidNotStart {
            exit: Some(7),
            log: vec!["boom".into()],
        },
        RemoteError::PortInUse { port: 7443 },
        RemoteError::SshTimedOut,
    ] {
        let remote = ScriptedRemote::new(scripted_config(https_on(7443), None));
        remote.answer_checks(vec![Ok(check_report(
            DaemonFound::Found(DaemonVersion::this_build()),
            None,
        ))]);
        remote.answer_starts(vec![Err(error.clone())]);
        let mut c = connector(&remote).await;
        assert_eq!(connect(&mut c).await.unwrap_err(), error);
        assert_eq!(remote.asked(), [Asked::Check, Asked::Start]);
    }
}

/// A forward that fails is the connect's answer, which the link retries,
/// on every path that asks for one.
#[tokio::test]
async fn a_forward_that_fails_is_answered_as_it_is() {
    let failed = RemoteError::ForwardFailed {
        last_line: "channel 0: open failed".into(),
    };
    assert!(failed.retried());
    let server = HealthServer::start().await;
    server.healthy(4242, &DaemonVersion::this_build());
    let lockfile = server.lockfile(4242);

    // Always the forward; and HTTPS that cannot be reached.
    for remote in [
        forward_remote(&lockfile),
        https_remote(&DaemonInfo {
            tls: Some(TlsEndpoint {
                port: free_port(),
                fingerprint: Fingerprint::of_der(b"a certificate"),
            }),
            ..lockfile.clone()
        }),
    ] {
        remote.forward_as(Forwards::Fails(failed.clone()));
        let mut c = connector(&remote).await;
        assert_eq!(connect(&mut c).await.unwrap_err(), failed);
        assert_eq!(remote.asked(), [Asked::Check, Asked::Forward(server.port)]);
    }

    // Connected over a forward; then it dies, and a new one fails: the
    // connect holds no forward.
    let remote = forward_remote(&lockfile);
    let mut c = connector(&remote).await;
    connect(&mut c).await.unwrap();
    remote.kill_forwards();
    remote.forward_as(Forwards::Fails(failed.clone()));
    assert_eq!(connect(&mut c).await.unwrap_err(), failed);
    assert_eq!(remote.open_forwards(), 0);
}

/// A plain HTTP server on 127.0.0.1 standing for a daemon's loopback port
/// (reached through a scripted forward): it answers each request with the
/// answer set, a status and a body, and closes; with none set (as at its
/// start), it closes without answering. It counts the connections it
/// accepts.
struct HealthServer {
    port: u16,
    answer: Arc<Mutex<Option<(u16, String)>>>,
    accepted: Arc<AtomicUsize>,
}

impl HealthServer {
    async fn start() -> Self {
        let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let answer: Arc<Mutex<Option<(u16, String)>>> = Arc::new(Mutex::new(None));
        let current = Arc::clone(&answer);
        let accepted = Arc::new(AtomicUsize::new(0));
        let count = Arc::clone(&accepted);
        tokio::spawn(async move {
            while let Ok((mut tcp, _)) = listener.accept().await {
                count.fetch_add(1, Ordering::SeqCst);
                let current = Arc::clone(&current);
                tokio::spawn(async move {
                    let mut head = Vec::new();
                    let mut buf = [0u8; 1024];
                    while !head.windows(4).any(|w| w == b"\r\n\r\n") {
                        match tcp.read(&mut buf).await {
                            Ok(n @ 1..) => head.extend_from_slice(&buf[..n]),
                            _ => return,
                        }
                    }
                    let answer = current.lock().unwrap().clone();
                    if let Some((status, body)) = answer {
                        let text = format!(
                            "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\n\
                             Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
                            body.len()
                        );
                        let _ = tcp.write_all(text.as_bytes()).await;
                    }
                });
            }
        });
        Self {
            port,
            answer,
            accepted,
        }
    }

    /// The connections it accepted so far: one per request, each closed
    /// after its answer.
    fn requests(&self) -> usize {
        self.accepted.load(Ordering::SeqCst)
    }

    /// From now on, health answers 200 for `pid` and `version`.
    fn healthy(&self, pid: u32, version: &DaemonVersion) {
        let body = serde_json::json!({
            "version": version.version,
            "protocol": version.protocol,
            "schema_hash": version.schema_hash,
            "pid": pid,
            "running_agents": 0,
            "ws_clients": 0,
        });
        *self.answer.lock().unwrap() = Some((200, body.to_string()));
    }

    /// From now on, every request is answered 401, as one whose token the
    /// daemon does not take.
    fn refuses_the_token(&self) {
        let body = r#"{"error":"unauthorized","message":"missing or invalid token"}"#;
        *self.answer.lock().unwrap() = Some((401, body.to_owned()));
    }

    /// From now on, every connection is closed without an answer.
    fn closes(&self) {
        *self.answer.lock().unwrap() = None;
    }

    /// From now on, every request is answered `status` with `body`.
    fn answers(&self, status: u16, body: &str) {
        *self.answer.lock().unwrap() = Some((status, body.to_owned()));
    }

    /// A lockfile of a daemon of `pid` at this server, without HTTPS.
    fn lockfile(&self, pid: u32) -> DaemonInfo {
        DaemonInfo {
            pid,
            port: self.port,
            token: "a-token-for-the-test".into(),
            version: DaemonVersion::this_build().version,
            tls: None,
        }
    }
}

#[tokio::test]
async fn a_daemon_that_does_not_answer_is_counted() {
    // The lockfile's ports answer nothing: HTTPS cannot be reached, and the
    // forward's connections are closed.
    let lockfile = DaemonInfo {
        pid: 4242,
        port: free_port(),
        token: "a-token-for-the-test".into(),
        version: DaemonVersion::this_build().version,
        tls: Some(TlsEndpoint {
            port: free_port(),
            fingerprint: Fingerprint::of_der(b"a certificate"),
        }),
    };
    let remote = https_remote(&lockfile);
    let mut c = connector(&remote).await;
    let forward = Asked::Forward(lockfile.port);
    for n in 1..=3 {
        assert_eq!(
            connect(&mut c).await.unwrap_err(),
            RemoteError::NotAnswering { in_a_row: n }
        );
        // A connection closed with no answer, as after a restart right
        // after the check: the lockfile is read again once.
        let asked = remote.asked();
        assert_eq!(
            asked[asked.len() - 4..],
            [Asked::Check, forward, Asked::Check, forward]
        );
        assert_eq!(
            remote.open_forwards(),
            0,
            "a failed connect holds no forward"
        );
    }

    // A success resets the count.
    let server = HealthServer::start().await;
    let remote = forward_remote(&server.lockfile(4242));
    let mut c = connector(&remote).await;
    assert_eq!(
        connect(&mut c).await.unwrap_err(),
        RemoteError::NotAnswering { in_a_row: 1 }
    );
    assert_eq!(
        connect(&mut c).await.unwrap_err(),
        RemoteError::NotAnswering { in_a_row: 2 }
    );
    server.healthy(4242, &DaemonVersion::this_build());
    connect(&mut c).await.unwrap();
    server.closes();
    assert_eq!(
        connect(&mut c).await.unwrap_err(),
        RemoteError::NotAnswering { in_a_row: 1 }
    );
}

#[tokio::test]
async fn health_needs_the_lockfiles_pid_with_this_apps_version_and_protocol() {
    let this = DaemonVersion::this_build();
    let older = DaemonVersion {
        protocol: PROTOCOL - 1,
        ..this.clone()
    };
    let newer = DaemonVersion {
        protocol: PROTOCOL + 1,
        ..this.clone()
    };
    let server = HealthServer::start().await;
    let remote = forward_remote(&server.lockfile(4242));
    let mut c = connector(&remote).await;
    let forward = Asked::Forward(server.port);

    // The lockfile's pid, with another protocol: final, not read again.
    for (version, error) in [
        (
            older.clone(),
            RemoteError::Older {
                running: older.clone(),
                needed: this.clone(),
            },
        ),
        (
            newer.clone(),
            RemoteError::Newer {
                running: newer.clone(),
                needed: this.clone(),
            },
        ),
    ] {
        server.healthy(4242, &version);
        let before = remote.asked().len();
        assert_eq!(connect(&mut c).await.unwrap_err(), error);
        assert_eq!(remote.asked()[before..], [Asked::Check, forward]);
    }

    // Another pid with this app's version: not this daemon.
    server.healthy(999, &this);
    let before = remote.asked().len();
    assert_eq!(
        connect(&mut c).await.unwrap_err(),
        RemoteError::NotAnswering { in_a_row: 1 }
    );
    assert_eq!(
        remote.asked()[before..],
        [Asked::Check, forward, Asked::Check, forward]
    );

    // Back on the forward kept after the check, the same pid answering with
    // another protocol is not taken either: final.
    server.healthy(4242, &this);
    connect(&mut c).await.unwrap();
    server.healthy(4242, &older);
    let before = remote.asked().len();
    assert!(matches!(
        connect(&mut c).await.unwrap_err(),
        RemoteError::Older { .. }
    ));
    assert_eq!(remote.asked()[before..], [Asked::Check]);
}

/// Health's version is text from the other machine, and is shown (the Older
/// and Newer sentences) and logged: one that is not 1 to 64 of
/// `0-9 A-Z a-z . + -` is an answer that is not this daemon's health, so
/// nothing of it reaches the error.
#[tokio::test]
async fn a_health_version_that_is_not_a_version_reaches_no_error() {
    let server = HealthServer::start().await;
    let remote = forward_remote(&server.lockfile(4242));
    let mut c = connector(&remote).await;
    let mebibyte = "1".repeat(1024 * 1024);
    let hostile = [
        mebibyte.as_str(),
        "0.0.1\u{1b}[31m",
        "0.0.1\u{202E}",
        "0.0.1\nsmithagentsd 9.9.9 protocol 99",
    ];
    for (n, version) in hostile.into_iter().enumerate() {
        server.healthy(
            4242,
            &DaemonVersion {
                version: version.to_owned(),
                protocol: PROTOCOL,
                schema_hash: None,
            },
        );
        let error = connect(&mut c).await.unwrap_err();
        assert_eq!(
            error,
            RemoteError::NotAnswering {
                in_a_row: n as u32 + 1
            }
        );
        for shown in [format!("{error}"), format!("{error:?}")] {
            for part in version.split('\n') {
                assert!(!shown.contains(part), "the version is in {shown:?}");
            }
        }
    }
}

/// The status, code and message of `answer`'s `ClientError::Api`; anything
/// else fails the test, its text cut short.
fn api_parts<T>(answer: Result<T, ClientError>) -> (u16, String, String) {
    match answer {
        Err(ClientError::Api {
            status,
            code,
            message,
        }) => (status, code, message),
        Err(other) => panic!(
            "not an error answer: {}",
            other.to_string().chars().take(200).collect::<String>()
        ),
        Ok(_) => panic!("not refused"),
    }
}

/// A remote daemon's error answer is another machine's text, which the app
/// shows and logs: through the Connector's client its message is one line
/// with no control or hidden character, of at most 500 characters, and its
/// code is kept only when it is 1 to 64 of `a-z 0-9 _`. An ordinary one
/// reads as it is. A client of a daemon on this computer keeps every body as
/// on `main`.
#[tokio::test]
async fn a_remote_daemons_error_body_is_one_bounded_line() {
    let server = HealthServer::start().await;
    server.healthy(4242, &DaemonVersion::this_build());
    let remote = forward_remote(&server.lockfile(4242));
    let mut c = connector(&remote).await;
    let connected = connect(&mut c).await.unwrap();

    let message = format!(
        "\u{1b}[31mred\u{202e}txet\nsecond line {}",
        "x".repeat(1024 * 1024)
    );
    let hostile = serde_json::json!({ "error": "x\u{1b}[31m", "message": message }).to_string();
    let plain = r#"{"error":"repo_overlaps","message":"That folder overlaps another repository of this daemon."}"#;
    let overlaps = (
        409,
        "repo_overlaps".to_owned(),
        "That folder overlaps another repository of this daemon.".to_owned(),
    );

    server.answers(409, &hostile);
    let answer = within("the request", connected.client.list_repos()).await;
    let shown = answer.as_ref().err().map(ToString::to_string);
    let (status, code, kept) = api_parts(answer);
    // What a failure prints of a text: its start.
    let start = |text: &str| text.chars().take(200).collect::<String>();
    assert_eq!(
        (status, code.as_str(), kept.chars().count()),
        (409, "http_409", 500),
        "{:?}",
        start(&kept)
    );
    // Control characters, a line break among them, are hidden ones.
    assert!(
        !kept.chars().any(smithagents_core::text::hidden) && !kept.contains('\n'),
        "{:?}",
        start(&kept)
    );
    assert_eq!(
        kept,
        format!("[31mred txet second line {}…", "x".repeat(474))
    );
    let shown = shown.unwrap();
    assert!(
        !shown.chars().any(smithagents_core::text::hidden)
            && shown.starts_with("daemon answered 409 http_409: [31mred txet"),
        "{:?}",
        start(&shown)
    );

    server.answers(409, plain);
    let answer = within("the request", connected.client.list_repos()).await;
    assert_eq!(api_parts(answer), overlaps);

    // A daemon on this computer: as on main.
    let local = Client::new(&server.lockfile(4242));
    server.answers(409, &hostile);
    let (status, code, kept) = api_parts(within("the request", local.list_repos()).await);
    assert_eq!((status, code.as_str()), (409, "x\u{1b}[31m"));
    assert!(
        kept == message,
        "the message was changed: {} characters",
        kept.chars().count()
    );
    server.answers(409, plain);
    let answer = within("the request", local.list_repos()).await;
    assert_eq!(api_parts(answer), overlaps);
}

/// A remote whose checks wait at a gate: each is let through by one
/// permit the test adds; the others are a scripted remote's.
struct GatedChecks {
    inner: Arc<ScriptedRemote>,
    gate: tokio::sync::Semaphore,
    waiting: AtomicUsize,
}

impl Remote for GatedChecks {
    fn config(&self) -> &RemoteConfig {
        self.inner.config()
    }

    fn check(&self) -> futures::future::BoxFuture<'_, Result<CheckReport, RemoteError>> {
        Box::pin(async move {
            self.waiting.fetch_add(1, Ordering::SeqCst);
            self.gate.acquire().await.unwrap().forget();
            self.inner.check().await
        })
    }

    fn start(&self) -> futures::future::BoxFuture<'_, Result<DaemonInfo, RemoteError>> {
        self.inner.start()
    }

    fn route(&self) -> futures::future::BoxFuture<'_, Result<Route, RemoteError>> {
        self.inner.route()
    }

    fn forward(
        &self,
        remote_port: u16,
    ) -> futures::future::BoxFuture<'_, Result<smithagents_client::remote::Forward, RemoteError>>
    {
        self.inner.forward(remote_port)
    }

    fn copy<'a>(
        &'a self,
        bundle: &'a smithagents_client::remote::Bundle,
        expected: &'a DaemonVersion,
        progress: &'a (dyn Fn(u64) + Send + Sync),
    ) -> futures::future::BoxFuture<'a, Result<(), RemoteError>> {
        self.inner.copy(bundle, expected, progress)
    }

    fn activate(&self) -> futures::future::BoxFuture<'_, Result<DaemonInfo, RemoteError>> {
        self.inner.activate()
    }

    fn stop(&self) -> futures::future::BoxFuture<'_, Result<(), RemoteError>> {
        self.inner.stop()
    }

    fn log(
        &self,
    ) -> futures::future::BoxFuture<'_, Result<smithagents_client::remote::DaemonLog, RemoteError>>
    {
        self.inner.log()
    }

    fn check_machine<'a>(
        &'a self,
        connected: &'a (dyn Fn() + Send + Sync),
    ) -> futures::future::BoxFuture<'a, Result<smithagents_client::remote::MachineCheck, RemoteError>>
    {
        self.inner.check_machine(connected)
    }

    fn ask_running<'a>(
        &'a self,
        info: &'a DaemonInfo,
    ) -> futures::future::BoxFuture<'a, Result<DaemonVersion, RemoteError>> {
        self.inner.ask_running(info)
    }
}

/// After a connect over the forward, the next one checks first: nothing
/// proves who answers the remote's port by then. While that check runs, a
/// connection to the relay (a chat page's, with the token) is closed at
/// once, and nothing reaches the forward.
#[tokio::test]
async fn the_relay_carries_nothing_while_the_check_runs() {
    let server = HealthServer::start().await;
    server.healthy(4242, &DaemonVersion::this_build());
    let remote = Arc::new(GatedChecks {
        inner: forward_remote(&server.lockfile(4242)),
        gate: tokio::sync::Semaphore::new(0),
        waiting: AtomicUsize::new(0),
    });
    let mut c = Connector::start(
        Arc::clone(&remote) as Arc<dyn Remote>,
        DaemonVersion::this_build(),
    )
    .await
    .unwrap();
    let port = c.relay_port();
    remote.gate.add_permits(1);
    connect(&mut c).await.unwrap();
    let before = server.requests();

    let held = async {
        within("the second check", async {
            while remote.waiting.load(Ordering::SeqCst) < 2 {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await;
        let mut page = tokio::net::TcpStream::connect(("127.0.0.1", port))
            .await
            .unwrap();
        page.write_all(
            b"GET /v1/health HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer x\r\n\r\n",
        )
        .await
        .unwrap();
        let mut back = Vec::new();
        within("the relay to close it", page.read_to_end(&mut back))
            .await
            .ok();
        assert!(back.is_empty(), "answered while the check ran");
        assert_eq!(server.requests(), before, "carried while the check ran");
        remote.gate.add_permits(1);
    };
    let (connected, ()) = tokio::join!(connect(&mut c), held);
    // The check found the same daemon: the forward is kept, and carries.
    connected.unwrap();
    assert!(server.requests() > before);
}

/// The daemon restarted after the check: its token is not the one read.
/// The connect reads the lockfile again and reaches the new one.
#[tokio::test]
async fn a_token_refused_after_the_check_is_read_again() {
    let old = HealthServer::start().await;
    old.refuses_the_token();
    let new = HealthServer::start().await;
    new.healthy(5151, &DaemonVersion::this_build());
    let remote = forward_remote(&old.lockfile(4242));
    remote.answer_checks(vec![
        running(&old.lockfile(4242)),
        running(&new.lockfile(5151)),
    ]);
    let mut c = connector(&remote).await;

    let connected = connect(&mut c).await.unwrap();
    assert_eq!(connected.pid, 5151);
    assert_eq!(
        remote.asked(),
        [
            Asked::Check,
            Asked::Forward(old.port),
            Asked::Check,
            Asked::Forward(new.port)
        ]
    );
    assert_eq!(remote.open_forwards(), 1, "the first forward was let go of");
}

/// The daemon's certificate answers the probe, then its health fails over
/// HTTPS: the forward is tried before the connect gives up.
#[tokio::test]
async fn a_failed_health_over_https_tries_the_forward() {
    // It shows the certificate the lockfile names, and closes every
    // connection once its handshake is done.
    let tls = TlsServer::start(Answers::LikeADaemon, |_| async {}).await;
    let server = HealthServer::start().await;
    server.healthy(4242, &DaemonVersion::this_build());
    let lockfile = DaemonInfo {
        tls: Some(TlsEndpoint {
            port: tls.port,
            fingerprint: tls.fingerprint.clone(),
        }),
        ..server.lockfile(4242)
    };
    let remote = https_remote(&lockfile);
    let mut c = connector(&remote).await;

    let connected = connect(&mut c).await.unwrap();
    assert_eq!(
        connected.path,
        PathInUse::PortForward(ForwardReason::Unreachable {
            host: localhost(),
            port: tls.port
        })
    );
    assert_eq!(remote.asked(), [Asked::Check, Asked::Forward(server.port)]);
    assert_eq!(connected.client.health().await.unwrap().pid, 4242);
}

#[tokio::test]
async fn a_remote_daemon_put_by_hand_works_end_to_end_over_https() {
    let fake = FakeRemote::new();
    let remote = SshRemote::new(fake.config(https_on(0)));
    let mut c = Connector::start(Arc::new(remote), DaemonVersion::this_build())
        .await
        .unwrap();

    let connected = connect_patiently(&mut c, &fake).await;
    let info = read_lockfile(&fake.daemon_home()).unwrap().unwrap();
    assert_eq!(
        connected.path,
        PathInUse::Https {
            host: localhost(),
            port: info.tls.as_ref().unwrap().port
        }
    );
    assert_eq!(connected.pid, info.pid);
    an_agent_answers(&connected.client, &fake.scratch().join("project"), &fake).await;
}

#[tokio::test]
async fn a_remote_daemon_works_end_to_end_over_the_port_forward() {
    let fake = FakeRemote::new();
    let remote = SshRemote::new(fake.config(None));
    let mut c = Connector::start(Arc::new(remote), DaemonVersion::this_build())
        .await
        .unwrap();

    let connected = connect_patiently(&mut c, &fake).await;
    let info = read_lockfile(&fake.daemon_home()).unwrap().unwrap();
    assert_eq!(info.tls, None, "the daemon was started without HTTPS");
    assert_eq!(
        connected.path,
        PathInUse::PortForward(ForwardReason::Always {
            still_listens: None
        })
    );
    assert_eq!(connected.pid, info.pid);
    an_agent_answers(&connected.client, &fake.scratch().join("project"), &fake).await;

    // Back after one check, on the same forward.
    let calls = fake.ssh().calls().len();
    let again = connect(&mut c).await.unwrap();
    let after = fake.ssh().calls();
    assert_eq!(after.len(), calls + 1, "one SSH call");
    let check = after.last().unwrap();
    assert!(
        check
            .last()
            .is_some_and(|c| c.starts_with("sh -s -- ") || c.starts_with("sh -c "))
            && !check.iter().any(|a| a == "-N"),
        "the call was not a check"
    );
    assert_eq!(again.client.health().await.unwrap().pid, info.pid);
}

/// The argument for a script, in single quotes (a test's path holds none).
fn quoted(path: &std::path::Path) -> String {
    let text = path.to_str().unwrap();
    assert!(!text.contains('\''), "a path with a quote");
    format!("'{text}'")
}

/// Until `ready` holds, 60 s at most.
async fn until(what: &str, ready: impl Fn() -> bool) {
    let deadline = Instant::now() + PATIENCE;
    while !ready() {
        assert!(
            Instant::now() < deadline,
            "{what} did not come within {PATIENCE:?}"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

/// Until the process `pid`, one this test started, is gone (60 s at most;
/// then it is killed, and the test fails).
async fn until_gone(what: &str, pid: u32) {
    let deadline = Instant::now() + PATIENCE;
    while pid_alive(pid) {
        if Instant::now() >= deadline {
            if let Some(pid) = i32::try_from(pid)
                .ok()
                .and_then(rustix::process::Pid::from_raw)
            {
                let _ = rustix::process::kill_process(pid, rustix::process::Signal::KILL);
            }
            panic!("{what} was not stopped");
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

/// A connect dropped half way (the link gave up on it) leaves nothing set:
/// the relay carries nothing, and no forward is held.
#[tokio::test]
async fn a_connect_dropped_half_way_leaves_nothing_set() {
    // It shows the lockfile's certificate, then answers nothing.
    let saw_health = Arc::new(AtomicUsize::new(0));
    let saw = Arc::clone(&saw_health);
    let silent = TlsServer::start(Answers::LikeADaemon, move |mut stream: ServerStream| {
        let saw = Arc::clone(&saw);
        async move {
            let mut buf = [0u8; 1024];
            while let Ok(n @ 1..) = stream.read(&mut buf).await {
                saw.fetch_add(n, Ordering::SeqCst);
            }
        }
    })
    .await;
    let server = HealthServer::start().await;
    server.healthy(4242, &DaemonVersion::this_build());
    let lockfile = DaemonInfo {
        tls: Some(TlsEndpoint {
            port: silent.port,
            fingerprint: silent.fingerprint.clone(),
        }),
        ..server.lockfile(4242)
    };
    let remote = https_remote(&lockfile);
    let mut c = connector(&remote).await;
    // Dropped while its health waits over HTTPS on the single warm-probe
    // handshake (`accepted == 1`, request bytes already written).
    tokio::select! {
        answer = c.connect() => panic!("the connect ended: {:?}", answer.map(|c| c.pid)),
        () = until("the health over HTTPS", || saw_health.load(Ordering::SeqCst) > 0) => {}
    }
    // The relay carries nothing now: a connection to it is closed at once,
    // and the server is reached no more.
    let mut local = tokio::net::TcpStream::connect(("127.0.0.1", c.relay_port()))
        .await
        .unwrap();
    let mut buf = [0u8; 1];
    let read = within("the relay to close it", local.read(&mut buf)).await;
    assert!(
        matches!(read, Ok(0)) || read.is_err(),
        "the relay carried it"
    );
    assert_eq!(silent.accepted.load(Ordering::SeqCst), 1);

    // Dropped while it opens a new forward: it holds no forward.
    let remote = forward_remote(&server.lockfile(4242));
    let mut c = connector(&remote).await;
    connect(&mut c).await.unwrap();
    remote.kill_forwards();
    remote.forward_as(Forwards::Hangs);
    tokio::select! {
        answer = c.connect() => panic!("the connect ended: {:?}", answer.map(|c| c.pid)),
        () = until("a second forward", || remote.asked().len() == 4) => {}
    }
    assert_eq!(
        remote.asked(),
        [
            Asked::Check,
            Asked::Forward(server.port),
            Asked::Check,
            Asked::Forward(server.port)
        ]
    );
    assert_eq!(remote.open_forwards(), 0);
}

/// The same with `fake-ssh`: a connect dropped while its new forward never
/// becomes ready leaves no `ssh` running, neither that one nor the forward
/// it held.
#[tokio::test]
async fn a_connect_dropped_while_a_forward_is_not_ready_leaves_no_ssh() {
    let fake = FakeRemote::new();
    // An `ssh` whose every forward after the first hangs (and every call
    // after that one): fake-ssh hangs once its control file says so.
    let seen = fake.scratch().join("forwarded-once");
    let hang = fake.ssh().control_dir().join("hang");
    let program = shell_script(
        &fake.scratch().join("ssh-that-forwards-once"),
        &format!(
            "for a in \"$@\"; do if [ \"$a\" = -N ]; then \
             if [ -e {seen} ]; then : > {hang}; else : > {seen}; fi; fi; done\n\
             exec {ssh} \"$@\"",
            seen = quoted(&seen),
            hang = quoted(&hang),
            ssh = quoted(fake.ssh().program()),
        ),
    );
    let config = RemoteConfig {
        ssh_program: program,
        ..fake.config(None)
    };
    let mut c = Connector::start(
        Arc::new(SshRemote::new(config)),
        DaemonVersion::this_build(),
    )
    .await
    .unwrap();
    connect_patiently(&mut c, &fake).await;
    let calls = fake.ssh().calls();
    let at = calls
        .iter()
        .position(|call| call.iter().any(|a| a == "-N"))
        .unwrap();
    let first = fake.ssh().pid(at).expect("the forward's pid");
    assert!(pid_alive(first));

    // The daemon stops: the next connect starts another, and its new
    // forward never becomes ready.
    let home = fake.daemon_home();
    tokio::task::spawn_blocking(move || stop_daemon(&home))
        .await
        .unwrap();
    let deadline = Instant::now() + PATIENCE;
    loop {
        tokio::select! {
            answer = c.connect() => match answer {
                Err(RemoteError::DidNotStart { exit: None, .. }) if Instant::now() < deadline => {}
                other => panic!("the connect ended: {:?}", other.map(|c| c.pid)),
            },
            () = until("the forward that hangs", || fake.ssh().hang_pid().is_some()) => break,
        }
    }
    let hanging = fake.ssh().hang_pid().unwrap();
    until_gone("the forward that never became ready", hanging).await;
    until_gone("the forward the connector held", first).await;
}

/// The lockfile of the daemon `remote` starts on `fake`, the start asked
/// again while the daemon is still starting, a minute at most.
async fn started(remote: &SshRemote, fake: &FakeRemote) -> DaemonInfo {
    let deadline = Instant::now() + PATIENCE;
    loop {
        match within("the start", remote.start()).await {
            Ok(info) => return info,
            Err(RemoteError::DidNotStart { exit: None, .. }) if Instant::now() < deadline => {}
            Err(e) => panic!(
                "the start failed: {e:?}; daemon log:\n{}",
                fake.log(&fake.daemon_home())
            ),
        }
    }
}

/// No port-forward `fake-ssh` ran is left: no `ssh -N` running, no forward's
/// folder.
async fn no_forward_left(fake: &FakeRemote) {
    for (n, call) in fake.ssh().calls().iter().enumerate() {
        if !call.iter().any(|a| a == "-N") {
            continue;
        }
        if let Some(pid) = fake.ssh().pid(n) {
            until_gone("a forward's ssh", pid).await;
        }
        let at = call.iter().position(|a| a == "-L").expect("a forward's -L");
        let (socket, _) = call[at + 1]
            .split_once(":127.0.0.1:")
            .expect("<socket>:127.0.0.1:<port>");
        let folder = std::path::Path::new(socket).parent().unwrap();
        until("a forward's folder to go", || !folder.exists()).await;
    }
}

/// A daemon that runs there is asked what it is over a path of its own
/// (`Remote::ask_running`): pinned HTTPS where the runtime has HTTPS and the
/// daemon listens (no SSH at all, the address being given), else a
/// port-forward of its own. It answers its version and runs on with the
/// same lockfile, and nothing of the question is left. Another pid at that
/// port is no answer; a caller that gives up while the forward is not ready
/// leaves no `ssh` running.
#[tokio::test]
async fn a_running_daemon_is_asked_what_it_is_over_a_path_of_its_own() {
    for https in [https_on(0), None] {
        let fake = FakeRemote::new();
        let remote = SshRemote::new(fake.config(https));
        let info = started(&remote, &fake).await;
        assert_eq!(info.tls.is_some(), https.is_some(), "{https:?}");
        let before = fake.ssh().calls().len();
        assert_eq!(
            within("the question", remote.ask_running(&info)).await,
            Ok(DaemonVersion::this_build())
        );
        let calls = fake.ssh().calls();
        let forwards = calls[before..]
            .iter()
            .filter(|call| call.iter().any(|a| a == "-N"))
            .count();
        let expected = if https.is_some() { (0, 0) } else { (1, 1) };
        assert_eq!((calls.len() - before, forwards), expected, "{https:?}");
        assert!(pid_alive(info.pid));
        assert_eq!(
            read_lockfile(&fake.daemon_home()).unwrap(),
            Some(info.clone())
        );
        no_forward_left(&fake).await;

        let other = DaemonInfo {
            pid: info.pid + 1,
            ..info.clone()
        };
        assert_eq!(
            within("the question", remote.ask_running(&other)).await,
            Err(RemoteError::NotAnswering { in_a_row: 1 })
        );
        assert!(pid_alive(info.pid));
        no_forward_left(&fake).await;

        // Given up while its forward is not ready: that `ssh` is ended.
        if https.is_none() {
            fake.ssh().hang();
            tokio::select! {
                answer = remote.ask_running(&info) => panic!("the question ended: {answer:?}"),
                () = until("the forward that hangs", || fake.ssh().hang_pid().is_some()) => {}
            }
            until_gone(
                "the forward the question gave up",
                fake.ssh().hang_pid().unwrap(),
            )
            .await;
            no_forward_left(&fake).await;
        }
    }
}

/// A connection to the relay at `port` is closed at once: `server` is
/// reached no more.
async fn carries_nothing(port: u16, server: &HealthServer) {
    let before = server.requests();
    let page = Client::new(&DaemonInfo {
        port,
        ..server.lockfile(4242)
    });
    let answer = within("a request through the relay", page.health()).await;
    assert!(answer.is_err(), "the relay carried a request");
    assert_eq!(server.requests(), before);
}

/// A question (`Connector::ask`) keeps nothing, whatever its ending:
/// answered, answered by another pid, or given up half way by its caller.
/// The relay then carries nothing and no forward is held. A version other
/// than this app's is said as it is, never refused; nothing is checked over
/// SSH. Dropped, the Connector lets go of its relay's port.
#[tokio::test]
async fn a_question_leaves_no_forward_and_no_relay_port() {
    let server = HealthServer::start().await;
    server.healthy(4242, &DaemonVersion::this_build());
    let remote = forward_remote(&server.lockfile(4242));
    let mut c = connector(&remote).await;
    let relay = c.relay_port();

    assert_eq!(
        within("the question", c.ask(&server.lockfile(4242))).await,
        Ok(DaemonVersion::this_build())
    );
    assert_eq!(remote.open_forwards(), 0);
    carries_nothing(relay, &server).await;

    let older = DaemonVersion {
        protocol: PROTOCOL - 1,
        ..DaemonVersion::this_build()
    };
    server.healthy(4242, &older);
    assert_eq!(
        within("the question", c.ask(&server.lockfile(4242))).await,
        Ok(older)
    );
    assert_eq!(remote.open_forwards(), 0);

    assert_eq!(
        within("the question", c.ask(&server.lockfile(4243))).await,
        Err(RemoteError::NotAnswering { in_a_row: 1 })
    );
    assert_eq!(remote.open_forwards(), 0);
    carries_nothing(relay, &server).await;

    // Given up while its health waits on a forward that answers nothing.
    remote.silence_forwards(true);
    let lockfile = server.lockfile(4242);
    tokio::select! {
        answer = c.ask(&lockfile) => panic!("the question ended: {answer:?}"),
        () = until("the question's forward", || remote.open_forwards() == 1) => {}
    }
    assert_eq!(remote.open_forwards(), 0);
    remote.silence_forwards(false);
    carries_nothing(relay, &server).await;
    assert_eq!(remote.times(Asked::Check), 0);

    drop(c);
    let deadline = Instant::now() + Duration::from_secs(2);
    while tokio::net::TcpStream::connect(("127.0.0.1", relay))
        .await
        .is_ok()
    {
        assert!(
            Instant::now() < deadline,
            "the relay's port is held after its Connector went"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

#[tokio::test]
async fn open_path_reuses_the_initial_tls_handshake_for_health() {
    let server = HealthServer::start().await;
    server.healthy(4242, &DaemonVersion::this_build());
    let server_port = server.port;
    let listener = TlsServer::start(
        Answers::LikeADaemon,
        move |mut tls: ServerStream| async move {
            if let Ok(mut tcp) = tokio::net::TcpStream::connect(("127.0.0.1", server_port)).await {
                let _ = tokio::io::copy_bidirectional(&mut tls, &mut tcp).await;
            }
        },
    )
    .await;
    let lockfile = DaemonInfo {
        tls: Some(TlsEndpoint {
            port: listener.port,
            fingerprint: listener.fingerprint.clone(),
        }),
        ..server.lockfile(4242)
    };
    let remote = https_remote(&lockfile);
    let mut c = connector(&remote).await;

    let connected = connect(&mut c).await.unwrap();
    assert!(matches!(connected.path, PathInUse::Https { .. }));
    assert_eq!(connected.pid, 4242);
    assert_eq!(
        listener.accepted.load(Ordering::SeqCst),
        1,
        "open_path must reuse its verified warm TLS handshake for the /v1/health call"
    );
}
