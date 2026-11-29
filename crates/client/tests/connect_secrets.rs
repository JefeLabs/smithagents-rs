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
    Connector, ForwardReason, HttpsListen, PathInUse, RemoteConfig, SshRemote,
};
use smithagents_core::daemon::{lockfile_path, read_lockfile, DaemonVersion};

use common::{an_agent_answers, connect_patiently, log_capture, FakeRemote};

#[tokio::test]
async fn the_token_is_in_no_ssh_argument_and_no_log_line() {
    let (_logging, captured) = log_capture();
    let fake = FakeRemote::new();
    fake.ssh().answer_g("hostname 127.0.0.1\n");

    // HTTPS at the host `ssh -G` names: the check, the start and the route.
    let over_https = RemoteConfig {
        https_address: None,
        ..fake.config(Some(HttpsListen {
            ip: IpAddr::V4(Ipv4Addr::LOCALHOST),
            port: 0,
        }))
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

    // The same daemon through a Workspace that always uses the forward:
    // the check, and the forward.
    let mut forward = Connector::start(
        Arc::new(SshRemote::new(fake.config(None))),
        DaemonVersion::this_build(),
    )
    .await
    .unwrap();
    let on_forward = connect_patiently(&mut forward, &fake).await;
    assert_eq!(
        on_forward.path,
        PathInUse::PortForward(ForwardReason::Always)
    );
    an_agent_answers(&on_forward.client, &fake.scratch().join("two"), &fake).await;

    // Both come back without SSH.
    for c in [&mut https, &mut forward] {
        let again = connect_patiently(c, &fake).await;
        again.client.list_agents(true).await.unwrap();
    }

    let home = fake.daemon_home();
    let info = read_lockfile(&home).unwrap().unwrap();
    assert_eq!(on_https.token, info.token);
    let token = info.token.expose().to_owned();
    let fingerprint = info.tls.as_ref().unwrap().fingerprint.as_str();
    let digits = fingerprint["sha256:".len()..].to_owned();
    let line = serde_json::to_string(&info).unwrap();
    let on_disk = std::fs::read_to_string(lockfile_path(&home)).unwrap();
    let secrets = [
        ("the token", token.as_str()),
        ("the fingerprint", digits.as_str()),
        ("the lockfile's line", line.as_str()),
        ("the lockfile", on_disk.trim()),
    ];

    // Every operation ran through fake-ssh: a command (check, start), -G and
    // the forward.
    let calls = fake.ssh().calls();
    let has = |word: &str| calls.iter().any(|call| call.iter().any(|arg| arg == word));
    assert!(has("-G"), "no ssh -G");
    assert!(has("-N"), "no forward");
    let commands = calls
        .iter()
        .filter(|call| call.last().is_some_and(|c| c.starts_with("sh -c ")))
        .count();
    assert!(
        commands >= 3,
        "the checks and the start ran {commands} commands"
    );
    for call in &calls {
        for arg in call {
            for (what, secret) in secrets {
                assert!(!arg.contains(secret), "{what} is in an argument of ssh");
            }
        }
    }

    let log = captured.text();
    // The capture saw the runner, the forward and the connector.
    for line in [
        "ssh ended",
        "the SSH port-forward is ready",
        "the relay uses HTTPS",
        "the relay uses the SSH port-forward",
    ] {
        assert!(log.contains(line), "the log has no {line:?}");
    }
    for (what, secret) in secrets {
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
    ] {
        for (what, secret) in secrets {
            assert!(!shown.contains(secret), "{what} is shown");
        }
        assert!(!shown.contains(&socket), "the forward's socket is shown");
    }
}
