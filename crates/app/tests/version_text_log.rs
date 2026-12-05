//! A daemon's version is text from the daemon, possibly on another machine:
//! the check's `daemon=` line (through `fake-ssh` and the check's own
//! script), health's `version` (through a scripted remote's forward), and a
//! local daemon's health. One that is not a version (1 to 64 of
//! `0-9 A-Z a-z . + -`) reaches no sentence the link shows and no log line:
//! a mebibyte, an escape, a direction character, a line break.
//!
//! A test binary of its own, with one test: the link logs from its own
//! thread, so the capture is the process's global subscriber, and `tracing`
//! keeps, for each log line, one record of whether anyone wants it, shared
//! by every thread. No failure message here prints the log or a version.

mod common;

use std::io;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use common::remote::{running, scripted_config, shell_script, FakeRemote, ScriptedRemote};
use common::TestHome;
use fs2::FileExt;
use hmac::{Hmac, Mac};
use sha2::Sha256;
use smithagents_app::link::{DaemonLink, LinkConfig, LinkFailure};
use smithagents_app::model::Connection;
use smithagents_app::view_models::banner_text;
use smithagents_client::remote::{Remote, SshRemote};
use smithagents_client::UNKNOWN_VERSION;
use smithagents_core::daemon::{lockfile_path, DaemonInfo};
use smithagents_core::{PROTOCOL, VERSION};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

/// A log writer that keeps everything written to it.
#[derive(Clone, Default)]
struct Captured(Arc<Mutex<Vec<u8>>>);

impl Captured {
    fn text(&self) -> String {
        String::from_utf8_lossy(&self.0.lock().unwrap()).into_owned()
    }
}

impl io::Write for Captured {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// How long a link gets to say what a test waits for.
const PATIENCE: Duration = Duration::from_secs(60);

/// The link's failure once `done` holds of it, a minute at most.
async fn failure_once(link: &DaemonLink, done: impl Fn(&LinkFailure) -> bool) -> LinkFailure {
    tokio::time::timeout(PATIENCE, async {
        loop {
            if let Some(failure) = link.last_failure().filter(|f| done(f)) {
                return failure;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the link did not say it in time")
}

/// A stand-in on 127.0.0.1 that answers every request with a daemon's
/// health saying `version`, for `pid`.
async fn health_says(version: &str, pid: u32) -> u16 {
    let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let body = serde_json::json!({
        "version": version, "protocol": PROTOCOL, "pid": pid, "running_agents": 0,
        "ws_clients": 0,
    })
    .to_string();
    tokio::spawn(async move {
        while let Ok((mut tcp, _)) = listener.accept().await {
            let body = body.clone();
            tokio::spawn(async move {
                let mut head = Vec::new();
                let mut buf = [0u8; 1024];
                while !head.windows(4).any(|w| w == b"\r\n\r\n") {
                    match tcp.read(&mut buf).await {
                        Ok(n @ 1..) => head.extend_from_slice(&buf[..n]),
                        _ => return,
                    }
                }
                let first_line = String::from_utf8_lossy(&head);
                let target = first_line
                    .lines()
                    .next()
                    .and_then(|l| l.split_whitespace().nth(1))
                    .unwrap_or("");
                let resp_body = if let Some(nonce) = target.strip_prefix("/v1/identify?nonce=") {
                    let mut mac = Hmac::<Sha256>::new_from_slice(b"a-token-for-the-test").unwrap();
                    mac.update(nonce.as_bytes());
                    let hex: String = mac
                        .finalize()
                        .into_bytes()
                        .iter()
                        .map(|b| format!("{b:02x}"))
                        .collect();
                    serde_json::json!({ "pid": pid, "hmac": hex }).to_string()
                } else {
                    body.clone()
                };
                let answer = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\n\
                     Content-Length: {}\r\nConnection: close\r\n\r\n{resp_body}",
                    resp_body.len()
                );
                let _ = tcp.write_all(answer.as_bytes()).await;
            });
        }
    });
    port
}

fn fast(mut config: LinkConfig) -> LinkConfig {
    config.backoff_min = Duration::from_millis(20);
    config.backoff_max = Duration::from_millis(50);
    config
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_version_that_is_not_one_reaches_no_sentence_and_no_log_line() {
    let captured = Captured::default();
    let writer = captured.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::TRACE)
        .with_writer(move || writer.clone())
        .finish();
    tracing::subscriber::set_global_default(subscriber).unwrap();

    let mebibyte = "1".repeat(1024 * 1024);
    let too_long = format!("0.1.0+{}", "a".repeat(59));
    // What must reach no sentence and no log line: each part of each.
    let mut hostile: Vec<String> = Vec::new();

    // The check's line, through the check's own script: the daemon there
    // says a version that is not one. Its sentence is the fixed one of a
    // daemon this app cannot use.
    let fake = FakeRemote::without_daemon();
    let bin = fake.daemon_home().join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    for (body, version) in [
        (
            "printf \"smithagentsd 0.1.0\\033[31m protocol 5\\n\"".to_owned(),
            "0.1.0\u{1b}[31m".to_owned(),
        ),
        (
            "printf \"smithagentsd 0.1.0\\342\\200\\256 protocol 5\\n\"".to_owned(),
            "0.1.0\u{202E}".to_owned(),
        ),
        (
            format!("echo \"smithagentsd {too_long} protocol 5\""),
            too_long.clone(),
        ),
        (
            "printf \"smithagentsd \"; head -c 1048576 /dev/zero | tr \"\\0\" 1; \
             echo \" protocol 5\""
                .to_owned(),
            // What the check keeps of it: its first 4 KiB.
            "1".repeat(4000),
        ),
        (
            "printf \"smithagentsd 9.9.9-hostile\\nsmithagentsd 9.9.9 protocol 99\\n\"".to_owned(),
            "9.9.9-hostile\nsmithagentsd 9.9.9 protocol 99".to_owned(),
        ),
    ] {
        shell_script(&bin.join("smithagentsd"), &body);
        let remote: Arc<dyn Remote> = Arc::new(SshRemote::new(fake.config(None)));
        let config = LinkConfig::remote(remote, "build box".into(), VERSION.into());
        let (link, _rx) = DaemonLink::start(fast(config)).expect("daemon link started");
        let failure = failure_once(&link, |f| matches!(f, LinkFailure::Stopped { .. })).await;
        assert_eq!(
            failure.message(),
            "The SmithAgents daemon on build box cannot be used by this app."
        );
        hostile.push(version);
        drop(link);
    }

    // Health's version, through the forward: an answer that is not this
    // daemon's health, so the daemon is not answering.
    for version in [
        mebibyte.as_str(),
        "9.9.9-hostile\u{1b}[31m",
        "9.9.9-hostile\u{202E}",
        "9.9.9-hostile\nsmithagentsd 9.9.9 protocol 99",
    ] {
        let port = health_says(version, 4242).await;
        let remote = ScriptedRemote::new(scripted_config(None, Some("127.0.0.1")));
        remote.answer_checks(vec![running(&DaemonInfo {
            pid: 4242,
            port,
            token: "a-token-for-the-test".into(),
            version: VERSION.into(),
            tls: None,
        })]);
        let config = LinkConfig::remote(remote, "build box".into(), VERSION.into());
        let (link, _rx) = DaemonLink::start(fast(config)).expect("daemon link started");
        let failure = failure_once(&link, |f| !f.message().is_empty()).await;
        assert_eq!(
            failure.message(),
            "The daemon on build box is not answering."
        );
        hostile.push(version.to_owned());
        drop(link);
    }

    // A local daemon's health: a daemon of an unknown version, left alone
    // and asked again as one of another version is.
    for version in [
        mebibyte.as_str(),
        "9.9.9-hostile\u{1b}[31m\u{202E}\nsmithagentsd 9.9.9 protocol 99",
    ] {
        let home = TestHome::new();
        let port = health_says(version, std::process::id()).await;
        let lockfile = DaemonInfo {
            pid: std::process::id(),
            port,
            token: "a-token-for-the-test".into(),
            version: VERSION.into(),
            tls: None,
        };
        let path = lockfile_path(home.path());
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let instance_lock = path.with_file_name("daemon.lock");
        let lock_guard = std::fs::OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(false)
            .open(&instance_lock)
            .unwrap();
        lock_guard.lock_exclusive().unwrap();
        std::fs::write(&path, serde_json::to_string(&lockfile).unwrap()).unwrap();
        let config = LinkConfig::new(
            home.path().to_owned(),
            home.path().join("no-daemon-here"),
            VERSION.into(),
        );
        let (link, _rx) = DaemonLink::start(fast(config)).expect("daemon link started");
        let failure =
            failure_once(&link, |f| matches!(f, LinkFailure::VersionMismatch { .. })).await;
        assert_eq!(
            failure,
            LinkFailure::VersionMismatch {
                running: UNKNOWN_VERSION.into(),
                expected: VERSION.into(),
            }
        );
        let banner = banner_text("Local", &Connection::Reconnecting, Some(&failure)).unwrap();
        assert_eq!(
            banner,
            format!(
                "A different SmithAgents daemon version is running ({UNKNOWN_VERSION}; this \
                 app needs {VERSION}). Quit it to continue."
            )
        );
        hostile.push(version.to_owned());
        drop(link);
        drop(lock_guard);
        // The stand-in is this process: the home must not stop it.
        std::fs::remove_file(&path).unwrap();
    }

    let log = captured.text();
    assert!(
        log.contains("cannot be used") && log.contains("not answering"),
        "the capture saw the links"
    );
    for version in &hostile {
        for part in version.split('\n') {
            assert!(
                !log.contains(part),
                "a version that is not one is in the log"
            );
        }
    }
}
