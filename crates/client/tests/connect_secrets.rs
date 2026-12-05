//! The daemon's token, its certificate's fingerprint and its lockfile's
//! line are in no argument of `ssh` and in no log line, through whole
//! connects with `fake-ssh` and the daemon put by hand on a fake remote:
//! the check and the start (`Ssh::run`), `ssh -G` (`Ssh::route`), the
//! port-forward (`Ssh::forward`), the relay over HTTPS and over the forward,
//! requests, an agent's turn and the events socket.
//!
//! Alone in its test binary on purpose: tracing keeps whether a log
//! statement is enabled in one cache for the whole process. A test that
//! installs its own subscriber while another test of the same process
//! reaches the same statement first can find the statement switched off,
//! and capture nothing.
//!
//! What is captured is what is logged through `tracing`, at every level, on
//! the test's thread, where its runtime runs every task. No failure message
//! here prints the log or an argument list: they are what is searched for
//! the secrets.

mod common;

use std::net::{IpAddr, Ipv4Addr};
use std::sync::Arc;

use smithagents_client::remote::{
    Connector, DaemonFound, ForwardReason, HttpsListen, PathInUse, Remote, RemoteConfig,
    RemoteError, SshRemote,
};
use smithagents_core::daemon::{
    lockfile_path, read_lockfile, DaemonInfo, DaemonVersion, TlsEndpoint,
};

use common::{
    an_agent_answers, check_report, connect_patiently, free_port, log_capture, scripted_config,
    stop_daemon, Answers, FakeRemote, ScriptedRemote, TlsServer,
};

fn https() -> Option<HttpsListen> {
    Some(HttpsListen {
        ip: IpAddr::V4(Ipv4Addr::LOCALHOST),
        port: 0,
    })
}

/// A Connector on a scripted remote of a runtime with HTTPS at
/// 127.0.0.1, whose check finds this app's daemon running with `lockfile`.
async fn scripted(lockfile: &DaemonInfo) -> (Arc<ScriptedRemote>, Connector) {
    let remote = ScriptedRemote::new(scripted_config(https(), Some("127.0.0.1")));
    remote.answer_checks(vec![Ok(check_report(
        DaemonFound::Found(DaemonVersion::this_build()),
        Some(lockfile.clone()),
    ))]);
    let c = Connector::start(
        Arc::clone(&remote) as Arc<dyn Remote>,
        DaemonVersion::this_build(),
    )
    .await
    .unwrap();
    (remote, c)
}

/// The digits of a fingerprint, without `sha256:`.
fn digits(info: &DaemonInfo) -> String {
    let fingerprint = info.tls.as_ref().unwrap().fingerprint.as_str();
    fingerprint["sha256:".len()..].to_owned()
}

#[tokio::test]
async fn the_token_is_in_no_ssh_argument_and_no_log_line() {
    let (_logging, captured) = log_capture();
    let fake = FakeRemote::new();
    fake.ssh().answer_g("hostname 127.0.0.1\n");

    // HTTPS at the host `ssh -G` names: the check, the start and the route.
    let over_https = RemoteConfig {
        https_address: None,
        ..fake.config(https())
    };
    let mut https = Connector::start(
        Arc::new(SshRemote::new(over_https)),
        DaemonVersion::this_build(),
    )
    .await
    .unwrap();
    let on_https = connect_patiently(&mut https, &fake).await;
    assert!(matches!(on_https.path, PathInUse::Https { .. }));
    an_agent_answers(&on_https.client, &fake.scratch().join("one"), &fake).await;

    // The same daemon through a runtime that always uses the forward:
    // the check, and the forward.
    let mut forward = Connector::start(
        Arc::new(SshRemote::new(fake.config(None))),
        DaemonVersion::this_build(),
    )
    .await
    .unwrap();
    let on_forward = connect_patiently(&mut forward, &fake).await;
    // Started with HTTPS by the connect above, it still listens there.
    assert!(matches!(
        on_forward.path,
        PathInUse::PortForward(ForwardReason::Always {
            still_listens: Some(_)
        })
    ));
    an_agent_answers(&on_forward.client, &fake.scratch().join("two"), &fake).await;

    // Both come back: over HTTPS without SSH, over the forward after one
    // check, on the same forward.
    for c in [&mut https, &mut forward] {
        let again = connect_patiently(c, &fake).await;
        again.client.list_agents(true).await.unwrap();
    }

    let home = fake.daemon_home();
    let info = read_lockfile(&home).unwrap().unwrap();
    assert_eq!(on_https.token, info.token);

    // The paths that fall back, with this daemon's real token and loopback
    // port, through a scripted remote (its forwards carry to that port).
    // A server with the certificate its lockfile names, which closes every
    // connection once the handshake is done: HTTPS passes the probe and
    // fails health, and the forward is taken. Then that forward dies: the
    // check finds the same daemon, health through the forward kept fails,
    // and the path is opened again.
    let closing = TlsServer::start(Answers::LikeADaemon, |_| async {}).await;
    let behind_tls = DaemonInfo {
        tls: Some(TlsEndpoint {
            port: closing.port,
            fingerprint: closing.fingerprint.clone(),
        }),
        ..info.clone()
    };
    let (remote, mut falls_back) = scripted(&behind_tls).await;
    for _ in 0..2 {
        let connected = falls_back.connect().await.unwrap();
        assert!(matches!(
            connected.path,
            PathInUse::PortForward(ForwardReason::Unreachable { .. })
        ));
        connected.client.list_repos().await.unwrap();
        remote.kill_forwards();
    }
    // Ports that answer nothing: HTTPS cannot be used, the forward's
    // connections are closed, the lockfile is read again, not answering.
    let (_, mut nothing) = scripted(&DaemonInfo {
        port: free_port(),
        tls: Some(TlsEndpoint {
            port: free_port(),
            ..info.tls.clone().unwrap()
        }),
        ..info.clone()
    })
    .await;
    assert_eq!(
        nothing.connect().await.unwrap_err(),
        RemoteError::NotAnswering { in_a_row: 1 }
    );

    // The daemon restarts: over HTTPS, step 1 fails and the steps start the
    // new one; over the forward, the check finds another daemon.
    let stopped = home.clone();
    tokio::task::spawn_blocking(move || stop_daemon(&stopped))
        .await
        .unwrap();
    let again = connect_patiently(&mut https, &fake).await;
    let restarted = read_lockfile(&home).unwrap().unwrap();
    assert_eq!(again.pid, restarted.pid);
    assert_ne!(restarted.token, info.token);
    let again = connect_patiently(&mut forward, &fake).await;
    assert_eq!(again.pid, restarted.pid);

    let tokens = [info.token.expose(), restarted.token.expose()];
    let prints = [digits(&info), digits(&restarted), digits(&behind_tls)];
    let lines = [
        serde_json::to_string(&info).unwrap(),
        serde_json::to_string(&restarted).unwrap(),
        serde_json::to_string(&behind_tls).unwrap(),
    ];
    let on_disk = std::fs::read_to_string(lockfile_path(&home)).unwrap();
    let mut secrets: Vec<(&str, &str)> = vec![("the lockfile", on_disk.trim())];
    secrets.extend(tokens.iter().map(|t| ("a token", *t)));
    secrets.extend(prints.iter().map(|d| ("a fingerprint", d.as_str())));
    secrets.extend(lines.iter().map(|l| ("a lockfile's line", l.as_str())));

    // Every operation ran through fake-ssh: a command (check, start), -G and
    // the forward.
    let calls = fake.ssh().calls();
    let has = |word: &str| calls.iter().any(|call| call.iter().any(|arg| arg == word));
    assert!(has("-G"), "no ssh -G");
    assert!(has("-N"), "no forward");
    let commands = calls
        .iter()
        .filter(|call| {
            call.last()
                .is_some_and(|c| c.starts_with("sh -s -- ") || c.starts_with("sh -c "))
        })
        .count();
    assert!(
        commands >= 3,
        "the checks and the start ran {commands} commands"
    );
    for call in &calls {
        for arg in call {
            for &(what, secret) in &secrets {
                assert!(!arg.contains(secret), "{what} is in an argument of ssh");
            }
        }
    }

    let log = captured.text();
    // The capture saw the runner, the forward and every line of the
    // connector.
    for line in [
        "ssh ended",
        "the SSH port-forward is ready",
        "the relay uses HTTPS",
        "the relay uses the SSH port-forward",
        "HTTPS cannot be used",
        "the daemon did not answer over HTTPS",
        "through the forward kept",
        "reading its lockfile again over SSH",
        "in_a_row=1",
        "as at the last connect",
        "another daemon runs there now",
    ] {
        assert!(log.contains(line), "the log has no {line:?}");
    }
    for &(what, secret) in &secrets {
        assert!(!log.contains(secret), "{what} is in the log");
    }
    // Nor does it name the forward's socket.
    let socket = calls
        .iter()
        .find_map(|call| {
            let at = call.iter().position(|arg| arg == "-L")?;
            let spec = call.get(at + 1)?;
            Some(spec.split_once(":127.0.0.1:")?.0.to_owned())
        })
        .expect("the forward's -L");
    assert!(!log.contains(&socket), "the forward's socket is in the log");

    // Nor what a connect and a connector show.
    for shown in [
        format!("{on_https:?}"),
        format!("{on_forward:#?}"),
        format!("{https:?}"),
        format!("{forward:?}"),
        format!("{falls_back:?}"),
    ] {
        for &(what, secret) in &secrets {
            assert!(!shown.contains(secret), "{what} is shown");
        }
        assert!(!shown.contains(&socket), "the forward's socket is shown");
    }
}
