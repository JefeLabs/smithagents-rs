//! Runs the real `smithagentsd` binary against a temporary home.

use std::ffi::OsStr;
use std::fs::File;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use chrono::{TimeDelta, Utc};
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::CryptoProvider;
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{ClientConfig, DigitallySignedStruct, SignatureScheme};
use serde_json::{json, Value};
use smithagents_client::ClientError;
use smithagents_core::agent::{
    AddSourceControl, Agent, AgentProgram, AgentState, Isolation, Repo, SourceControl,
};
use smithagents_core::daemon::{
    lockfile_path, read_lockfile, DaemonInfo, Fingerprint, TlsEndpoint, LISTEN_IN_USE,
};
use smithagents_core::ids::{AgentId, IntentId, ItemId, RepoId};
use smithagents_core::intent::{
    AgentDefaults, Content, Intent, IntentKind, IntentState, IntentVersion, Item, ItemStatus,
    Phase, Seed, SeedSource, VersionAuthor,
};
use smithagents_core::limits::{PlanStatus, PlanWindow};
use smithagents_core::palette::palette;
use smithagents_core::plugin::{PluginState, PluginStatus};
use smithagents_server::paths::Paths;
use smithagents_server::store::{RunKind, Store};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio_rustls::TlsConnector;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;

const DAEMON: &str = env!("CARGO_BIN_EXE_smithagentsd");
const FAKE_CLAUDE: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../server/tests/bin/fake-claude"
);
/// A turn that says hello and completes, for `FAKE_CLAUDE_FIXTURE`.
const HELLO_TURN: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../server/tests/fixtures/claude_stream_hello.jsonl"
);
/// Upper bound for anything the daemon should do promptly (start, answer, exit).
const PATIENCE: Duration = Duration::from_secs(15);
const POLL: Duration = Duration::from_millis(25);

/// A daemon process, killed and reaped on drop so a failing test never leaves
/// one running. Its stdout and stderr go to a log file, shown when a check fails.
struct Daemon {
    child: Child,
    log: PathBuf,
}

impl Daemon {
    /// Starts `smithagentsd --home <home> --claude-bin <fake-claude> <extra>`,
    /// logging to `<dir>/<name>.log`. `SMITHAGENTS_HOME` is set to `env_home`
    /// when given and removed otherwise.
    fn spawn(dir: &Path, name: &str, home: &Path, extra: &[&str], env_home: Option<&Path>) -> Self {
        Self::spawn_with_env(dir, name, home, extra, env_home, &[])
    }

    /// [`Daemon::spawn`] with `env` as well: each variable set to its value,
    /// or removed for `None`.
    fn spawn_with_env(
        dir: &Path,
        name: &str,
        home: &Path,
        extra: &[&str],
        env_home: Option<&Path>,
        env: &[(&str, Option<&OsStr>)],
    ) -> Self {
        let log = dir.join(format!("{name}.log"));
        let out = File::create(&log).unwrap();
        let err = out.try_clone().unwrap();
        let mut cmd = Command::new(DAEMON);
        cmd.arg("--home")
            .arg(home)
            .args(["--claude-bin", FAKE_CLAUDE])
            .args(extra)
            .stdin(Stdio::null())
            .stdout(out)
            .stderr(err);
        match env_home {
            Some(dir) => cmd.env("SMITHAGENTS_HOME", dir),
            None => cmd.env_remove("SMITHAGENTS_HOME"),
        };
        for (name, value) in env {
            match value {
                Some(value) => cmd.env(name, value),
                None => cmd.env_remove(name),
            };
        }
        Daemon {
            child: cmd.spawn().unwrap(),
            log,
        }
    }

    fn pid(&self) -> u32 {
        self.child.id()
    }

    fn log_text(&self) -> String {
        std::fs::read_to_string(&self.log).unwrap_or_default()
    }

    fn exited(&mut self) -> Option<ExitStatus> {
        self.child.try_wait().unwrap()
    }

    async fn wait_exit(&mut self, within: Duration) -> Option<ExitStatus> {
        let deadline = Instant::now() + within;
        loop {
            if let Some(status) = self.exited() {
                return Some(status);
            }
            if Instant::now() >= deadline {
                return None;
            }
            tokio::time::sleep(POLL).await;
        }
    }

    /// Waits until the lockfile names this daemon, failing fast if it exits.
    async fn wait_for_lockfile(&mut self, home: &Path) -> DaemonInfo {
        let deadline = Instant::now() + PATIENCE;
        loop {
            if let Some(info) = read_lockfile(home).unwrap() {
                if info.pid == self.pid() {
                    return info;
                }
            }
            if let Some(status) = self.exited() {
                panic!(
                    "daemon exited with {status} before writing its lockfile; log:\n{}",
                    self.log_text()
                );
            }
            assert!(
                Instant::now() < deadline,
                "no lockfile after {PATIENCE:?}; log:\n{}",
                self.log_text()
            );
            tokio::time::sleep(POLL).await;
        }
    }
}

impl Drop for Daemon {
    /// Kills and reaps the daemon, then fails if it looked an agent program
    /// up because no flag gave its file, or if its log is there and cannot
    /// be read (skipped while the thread panics), or if it began to install
    /// mise.
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        smithagents_test_support::no_program_looked_up(&self.log);
        smithagents_test_support::no_mise_installed(&self.log);
    }
}

/// Minimal HTTP/1.1 GET against the daemon; returns status and body.
async fn http_get(port: u16, path: &str, token: Option<&str>) -> (u16, String) {
    let stream = tokio::time::timeout(PATIENCE, TcpStream::connect(("127.0.0.1", port)))
        .await
        .expect("daemon did not answer")
        .unwrap();
    get_over(stream, port, path, token).await
}

/// [`http_get`] over HTTPS to `port`, trusting only the certificate whose
/// fingerprint is `pinned`.
async fn https_get(
    port: u16,
    pinned: &Fingerprint,
    path: &str,
    token: Option<&str>,
) -> (u16, String) {
    let (stream, _) = connect_pinned(port, pinned).await;
    get_over(stream, port, path, token).await
}

/// One GET over `stream` with `Connection: close`; returns status and body.
async fn get_over(
    mut stream: impl AsyncRead + AsyncWrite + Unpin,
    port: u16,
    path: &str,
    token: Option<&str>,
) -> (u16, String) {
    let exchange = async {
        let mut req =
            format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n");
        if let Some(t) = token {
            req.push_str(&format!("Authorization: Bearer {t}\r\n"));
        }
        req.push_str("\r\n");
        stream.write_all(req.as_bytes()).await.unwrap();
        stream.flush().await.unwrap();
        let mut raw = String::new();
        stream.read_to_string(&mut raw).await.unwrap();
        raw
    };
    let raw = tokio::time::timeout(PATIENCE, exchange)
        .await
        .expect("daemon did not answer");
    let (head, body) = raw.split_once("\r\n\r\n").expect("malformed response");
    let status = head
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .expect("malformed status line");
    (status, body.to_owned())
}

/// Trusts only the certificate whose fingerprint is `pinned` (the one in
/// the lockfile) and keeps the certificate it was shown. Names, dates and
/// the system's roots play no part.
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
        _message: &[u8],
        _cert: &CertificateDer<'_>,
        _dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        Err(rustls::Error::General("TLS 1.2 is not spoken".into()))
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(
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

/// A TLS 1.3 connection to 127.0.0.1:`port` (ALPN `http/1.1`) that trusts
/// only `pinned`, and the certificate it was shown.
async fn connect_pinned(
    port: u16,
    pinned: &Fingerprint,
) -> (tokio_rustls::client::TlsStream<TcpStream>, Vec<u8>) {
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let verifier = Arc::new(Pinned {
        pinned: pinned.clone(),
        shown: Mutex::new(None),
        provider: Arc::clone(&provider),
    });
    let mut config = ClientConfig::builder_with_provider(provider)
        .with_protocol_versions(&[&rustls::version::TLS13])
        .unwrap()
        .dangerous()
        .with_custom_certificate_verifier(verifier.clone())
        .with_no_client_auth();
    config.alpn_protocols = vec![b"http/1.1".to_vec()];
    let handshake = async {
        let tcp = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        let name = ServerName::try_from("127.0.0.1").unwrap();
        TlsConnector::from(Arc::new(config))
            .connect(name, tcp)
            .await
            .expect("the pinned handshake failed")
    };
    let stream = tokio::time::timeout(PATIENCE, handshake)
        .await
        .expect("the handshake did not end");
    let shown = verifier.shown.lock().unwrap().take().unwrap();
    (stream, shown)
}

/// The events WebSocket over pinned HTTPS, the token in its header (never
/// in the URL).
async fn events_over_https(
    tls: &TlsEndpoint,
    token: &str,
) -> tokio_tungstenite::WebSocketStream<tokio_rustls::client::TlsStream<TcpStream>> {
    let (stream, _) = connect_pinned(tls.port, &tls.fingerprint).await;
    let mut request = format!("ws://127.0.0.1:{}/v1/events", tls.port)
        .into_client_request()
        .unwrap();
    request
        .headers_mut()
        .insert("authorization", format!("Bearer {token}").parse().unwrap());
    let (ws, _) = tokio::time::timeout(PATIENCE, tokio_tungstenite::client_async(request, stream))
        .await
        .expect("the WebSocket did not open")
        .unwrap();
    ws
}

/// Sends `head` (a request's whole head, its last empty line included) and
/// keeps the connection.
async fn send_head(stream: &mut (impl AsyncWrite + Unpin), head: &str) {
    stream.write_all(head.as_bytes()).await.unwrap();
    stream.flush().await.unwrap();
}

/// One response read off a connection that stays open: its status, its
/// header lines in lowercase, and its body.
async fn read_response(stream: &mut (impl AsyncRead + Unpin)) -> (u16, Vec<String>, String) {
    let read = async {
        let mut head = Vec::new();
        while !head.ends_with(b"\r\n\r\n") {
            head.push(stream.read_u8().await.unwrap());
        }
        let head = String::from_utf8(head).unwrap().to_ascii_lowercase();
        let mut lines = head.split("\r\n").filter(|line| !line.is_empty());
        let status = lines
            .next()
            .unwrap()
            .split(' ')
            .nth(1)
            .unwrap()
            .parse()
            .unwrap();
        let headers: Vec<String> = lines.map(str::to_owned).collect();
        let length = headers
            .iter()
            .find_map(|line| line.strip_prefix("content-length: "))
            .map_or(0, |n| n.parse().unwrap());
        let mut body = vec![0u8; length];
        stream.read_exact(&mut body).await.unwrap();
        (status, headers, String::from_utf8(body).unwrap())
    };
    tokio::time::timeout(PATIENCE, read)
        .await
        .expect("no response")
}

/// Everything `stream` reads until it is closed, which must happen within
/// `within`. A close without TLS's close_notify counts.
async fn until_closed(stream: &mut (impl AsyncRead + Unpin), within: Duration) -> Vec<u8> {
    let read_all = async {
        let mut got = Vec::new();
        let mut buf = [0u8; 256];
        loop {
            match stream.read(&mut buf).await {
                Ok(0) | Err(_) => return got,
                Ok(n) => got.extend_from_slice(&buf[..n]),
            }
        }
    };
    tokio::time::timeout(within, read_all)
        .await
        .expect("the connection stayed open")
}

/// A CORS preflight for `GET /v1/health`, as a browser sends it.
const PREFLIGHT: &str = "OPTIONS /v1/health HTTP/1.1\r\nHost: 127.0.0.1\r\n\
    Origin: http://localhost:5173\r\nAccess-Control-Request-Method: GET\r\n\
    Access-Control-Request-Headers: authorization\r\n\r\n";

/// A kept-alive `GET <path>` with `token` as its bearer token when given.
fn get_head(path: &str, token: Option<&str>) -> String {
    let mut head = format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1\r\n");
    if let Some(token) = token {
        head.push_str(&format!("Authorization: Bearer {token}\r\n"));
    }
    head.push_str("\r\n");
    head
}

/// The `tls` of a daemon started with `--listen`; never prints it.
fn tls_of(info: &DaemonInfo) -> TlsEndpoint {
    info.tls.clone().expect("tls in the lockfile")
}

/// Sends SIGTERM to `daemon`, a process this test started.
fn terminate(daemon: &Daemon) {
    let sent = Command::new("kill")
        .args(["-TERM", &daemon.pid().to_string()])
        .status()
        .unwrap();
    assert!(sent.success());
}

#[tokio::test]
async fn daemon_writes_lockfile_and_serves_health() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let env_home = tmp.path().join("env-home");
    let mut daemon = Daemon::spawn(tmp.path(), "daemon", &home, &[], Some(&env_home));
    let info = daemon.wait_for_lockfile(&home).await;

    assert_eq!(info.version, smithagents_core::VERSION);
    assert_ne!(info.port, 0);
    assert_eq!(info.token.expose().len(), 64);
    assert!(info.token.expose().chars().all(|c| c.is_ascii_hexdigit()));
    assert!(!env_home.exists(), "--home must win over SMITHAGENTS_HOME");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&home.join("run").join("daemon.json")), 0o600);
        assert_eq!(mode(&home.join("run")), 0o700);
        // Chat transcripts live in the database: owner only, like the home.
        assert_eq!(mode(&home), 0o700);
        for name in ["smithagents.db", "smithagents.db-wal", "smithagents.db-shm"] {
            let file = home.join(name);
            assert!(file.exists(), "no {name}");
            assert_eq!(mode(&file), 0o600, "{name}");
        }
    }

    assert_eq!(http_get(info.port, "/v1/health", None).await.0, 401);
    let wrong = "0".repeat(64);
    assert_eq!(http_get(info.port, "/v1/health", Some(&wrong)).await.0, 401);
    let (status, body) = http_get(info.port, "/v1/health", Some(info.token.expose())).await;
    assert_eq!(status, 200, "{body}");
    let health: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(health["pid"], daemon.pid());
    assert_eq!(health["version"], smithagents_core::VERSION);
    assert_eq!(health["protocol"], smithagents_core::PROTOCOL);
    assert_eq!(health["running_agents"], 0);
    // The start's check of Claude Code published one `programs_updated`,
    // and its sign-in check two `sign_ins_updated` (the row `checking`,
    // then its state): read the health once both have ended.
    let client = smithagents_client::Client::new(&info);
    poll_until_checked(&client).await;
    poll_until_sign_ins_checked(&client).await;
    let (_, body) = http_get(info.port, "/v1/health", Some(info.token.expose())).await;
    let health: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(health["latest_seq"], 3);
    let instance_id = health["instance_id"].as_str().unwrap();
    // Not the whole answer: it holds the home of the user running the test.
    assert_eq!(instance_id.len(), 16, "{instance_id:?}");
    assert!(instance_id.chars().all(|c| c.is_ascii_hexdigit()));
    assert!(
        !info.token.expose().contains(instance_id),
        "derived from the token"
    );

    assert!(daemon.exited().is_none(), "daemon stopped serving");
    assert!(
        !daemon.log_text().contains(info.token.expose()),
        "the token must never be logged"
    );
}

// The daemon's own start reads no `secrets.toml` and logs nothing of it; the
// overview reads it when asked, and a file that cannot be used runs nothing.
// The daemon's `PATH` starts with a `gh` that records its runs, so a `gh`
// looked for by name would be this one; no plugin beside this daemon
// declares a secret, and an unusable file follows no pointer.
#[cfg(unix)]
#[tokio::test]
async fn a_secrets_toml_that_cannot_be_used_is_not_read_at_start_and_the_overview_says_why() {
    use std::os::unix::fs::PermissionsExt;
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    std::fs::create_dir(&home).unwrap();
    std::fs::set_permissions(&home, std::fs::Permissions::from_mode(0o700)).unwrap();
    let file = home.join("secrets.toml");
    std::fs::write(
        &file,
        "[plain-plug]\ntoken = { env = \"A1_DAEMON_FILE_V8\" }\n",
    )
    .unwrap();
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o666)).unwrap();
    let bin = tmp.path().join("bin");
    std::fs::create_dir(&bin).unwrap();
    let runs = tmp.path().join("gh-runs");
    let gh = bin.join("gh");
    std::fs::write(
        &gh,
        format!("#!/bin/sh\necho \"$*\" >> '{}'\n", runs.display()),
    )
    .unwrap();
    std::fs::set_permissions(&gh, std::fs::Permissions::from_mode(0o755)).unwrap();
    let path = format!("{}:/usr/bin:/bin", bin.display());
    // Started as `under_the_guard_a_daemon_given_no_claude_bin_runs_no_claude_for_a_turn`
    // starts one, not through `Daemon::spawn_with_env`, which always gives
    // fake-claude: `--claude-bin` names a file that is not there, so
    // `runnable` refuses and the start's sign-in check asks for no
    // environment, and `secrets.toml` is still not read at start.
    let log = tmp.path().join("daemon.log");
    let out = File::create(&log).unwrap();
    let err = out.try_clone().unwrap();
    let mut cmd = Command::new(DAEMON);
    cmd.arg("--home")
        .arg(&home)
        .arg("--claude-bin")
        .arg(tmp.path().join("no-claude"))
        .stdin(Stdio::null())
        .stdout(out)
        .stderr(err)
        .env_remove("SMITHAGENTS_HOME")
        .env("PATH", OsStr::new(&path));
    let mut daemon = Daemon {
        child: cmd.spawn().unwrap(),
        log,
    };
    let info = daemon.wait_for_lockfile(&home).await;
    let token = Some(info.token.expose());
    assert_eq!(http_get(info.port, "/v1/health", token).await.0, 200);
    assert!(
        !daemon.log_text().contains("secrets.toml"),
        "{}",
        daemon.log_text()
    );

    let (status, body) = http_get(info.port, "/v1/secrets", token).await;
    assert_eq!(status, 200, "{body}");
    let overview: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(
        overview["file"],
        json!({
            "state": "unusable",
            "message": "secrets.toml cannot be used: it is writable by group or others"
        })
    );
    assert_eq!(overview["unused"], json!([]));
    assert!(
        !runs.exists(),
        "gh ran: {:?}",
        std::fs::read_to_string(&runs)
    );
    assert!(
        !daemon.log_text().contains("secrets.toml"),
        "{}",
        daemon.log_text()
    );
    assert!(daemon.exited().is_none(), "log:\n{}", daemon.log_text());
}

#[tokio::test]
async fn concurrent_start_single_instance() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let mut a = Daemon::spawn(tmp.path(), "a", &home, &[], None);
    let mut b = Daemon::spawn(tmp.path(), "b", &home, &[], None);

    let deadline = Instant::now() + PATIENCE;
    let (status, loser, mut winner) = loop {
        if let Some(status) = a.exited() {
            break (status, a, b);
        }
        if let Some(status) = b.exited() {
            break (status, b, a);
        }
        assert!(
            Instant::now() < deadline,
            "both daemons still running; logs:\n{}\n{}",
            a.log_text(),
            b.log_text()
        );
        tokio::time::sleep(POLL).await;
    };
    assert_eq!(status.code(), Some(3), "loser log:\n{}", loser.log_text());
    assert!(
        loser.log_text().contains("already running"),
        "loser log:\n{}",
        loser.log_text()
    );

    let info = winner.wait_for_lockfile(&home).await;
    let (code, _) = http_get(info.port, "/v1/health", Some(info.token.expose())).await;
    assert_eq!(code, 200);
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(
        winner.exited().is_none(),
        "the winner must keep running; log:\n{}",
        winner.log_text()
    );
    assert_eq!(
        read_lockfile(&home).unwrap().map(|i| i.pid),
        Some(winner.pid())
    );
}

#[tokio::test]
async fn daemon_exits_and_removes_lockfile_when_idle() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let started = Instant::now();
    // The test must see the lockfile before the idle exit removes it: 3 s
    // leave room for a stall.
    let mut daemon = Daemon::spawn(
        tmp.path(),
        "daemon",
        &home,
        &["--idle-timeout-secs", "3"],
        None,
    );
    daemon.wait_for_lockfile(&home).await;

    let status = daemon
        .wait_exit(PATIENCE)
        .await
        .unwrap_or_else(|| panic!("idle daemon kept running; log:\n{}", daemon.log_text()));
    assert_eq!(status.code(), Some(0), "log:\n{}", daemon.log_text());
    assert!(started.elapsed() >= Duration::from_secs(3));
    assert_eq!(read_lockfile(&home).unwrap(), None);
}

#[tokio::test]
async fn connected_websocket_client_keeps_idle_daemon_alive() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let mut daemon = Daemon::spawn(
        tmp.path(),
        "daemon",
        &home,
        // The WebSocket must open before the idle exit: room for a stall.
        &["--idle-timeout-secs", "3"],
        None,
    );
    let info = daemon.wait_for_lockfile(&home).await;
    let url = format!(
        "ws://127.0.0.1:{}/v1/events?token={}",
        info.port,
        info.token.expose()
    );
    let (ws, _) = tokio::time::timeout(PATIENCE, tokio_tungstenite::connect_async(url))
        .await
        .expect("websocket connect timed out")
        .unwrap();

    // Well past the idle timeout.
    tokio::time::sleep(Duration::from_secs(4)).await;
    assert!(
        daemon.exited().is_none(),
        "daemon exited with a client connected; log:\n{}",
        daemon.log_text()
    );
    let (_, body) = http_get(info.port, "/v1/health", Some(info.token.expose())).await;
    let health: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(health["ws_clients"], 1);

    drop(ws);
    let status = daemon.wait_exit(PATIENCE).await.unwrap_or_else(|| {
        panic!(
            "daemon kept running after its only client left; log:\n{}",
            daemon.log_text()
        )
    });
    assert_eq!(status.code(), Some(0), "log:\n{}", daemon.log_text());
    assert_eq!(read_lockfile(&home).unwrap(), None);
}

#[tokio::test]
async fn daemon_exits_and_removes_lockfile_on_sigterm() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let mut daemon = Daemon::spawn(tmp.path(), "daemon", &home, &[], None);
    daemon.wait_for_lockfile(&home).await;

    let sent = Command::new("kill")
        .args(["-TERM", &daemon.pid().to_string()])
        .status()
        .unwrap();
    assert!(sent.success());
    let status = daemon
        .wait_exit(PATIENCE)
        .await
        .unwrap_or_else(|| panic!("daemon ignored SIGTERM; log:\n{}", daemon.log_text()));
    assert_eq!(status.code(), Some(0), "log:\n{}", daemon.log_text());
    assert_eq!(read_lockfile(&home).unwrap(), None);
}

#[tokio::test]
async fn version_prints_the_version_line_and_starts_nothing() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let mut cmd = tokio::process::Command::new(DAEMON);
    cmd.arg("--home")
        .arg(&home)
        .arg("--version")
        .env_remove("SMITHAGENTS_HOME")
        .stdin(Stdio::null())
        .kill_on_drop(true);
    let out = tokio::time::timeout(PATIENCE, cmd.output())
        .await
        .expect("--version did not exit")
        .unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(
        stdout,
        format!(
            "{}\n",
            smithagents_core::daemon::DaemonVersion::this_build().line()
        ),
        "stderr:\n{stderr}"
    );
    assert!(out.status.success(), "{}; stderr:\n{stderr}", out.status);
    assert_eq!(stderr, "", "nothing is logged");
    assert!(!home.exists(), "no home, no lock, no lockfile");
}

#[tokio::test]
async fn no_idle_exit_keeps_an_idle_daemon_up() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let mut daemon = Daemon::spawn(
        tmp.path(),
        "daemon",
        &home,
        &["--idle-timeout-secs", "1", "--no-idle-exit"],
        None,
    );
    daemon.wait_for_lockfile(&home).await;

    // Well past the idle timeout, with no client.
    tokio::time::sleep(Duration::from_secs(3)).await;
    assert!(
        daemon.exited().is_none(),
        "the daemon exited for being idle; log:\n{}",
        daemon.log_text()
    );
    assert_eq!(
        read_lockfile(&home).unwrap().map(|i| i.pid),
        Some(daemon.pid())
    );

    let sent = Command::new("kill")
        .args(["-TERM", &daemon.pid().to_string()])
        .status()
        .unwrap();
    assert!(sent.success());
    let status = daemon
        .wait_exit(PATIENCE)
        .await
        .unwrap_or_else(|| panic!("daemon ignored SIGTERM; log:\n{}", daemon.log_text()));
    assert_eq!(status.code(), Some(0), "log:\n{}", daemon.log_text());
    assert_eq!(read_lockfile(&home).unwrap(), None);
    assert!(
        !daemon.log_text().contains("idle, shutting down"),
        "log:\n{}",
        daemon.log_text()
    );
}

#[tokio::test]
async fn health_says_the_host() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let mut daemon = Daemon::spawn(tmp.path(), "daemon", &home, &[], None);
    let info = daemon.wait_for_lockfile(&home).await;

    let (status, body) = http_get(info.port, "/v1/health", Some(info.token.expose())).await;
    assert_eq!(status, 200);
    let health: Value = serde_json::from_str(&body).unwrap();
    let host = &health["host"];
    assert_eq!(host["os"], std::env::consts::OS);
    assert_eq!(host["arch"], std::env::consts::ARCH);
    // The daemon is this test's child and sees the same user. The home is
    // compared, never printed.
    let user_home = std::env::home_dir().map(|dir| dir.to_str().unwrap().to_owned());
    assert!(
        *host
            == json!({
                "os": std::env::consts::OS,
                "arch": std::env::consts::ARCH,
                "user_home": user_home,
            }),
        "the host is not this machine's, or its home is not this user's (keys: {:?})",
        host.as_object().map(|o| o.keys().collect::<Vec<_>>())
    );
}

#[tokio::test]
async fn listen_serves_the_same_api_over_https_behind_the_token() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let mut daemon = Daemon::spawn(
        tmp.path(),
        "daemon",
        &home,
        &["--listen", "127.0.0.1:0"],
        None,
    );
    let info = daemon.wait_for_lockfile(&home).await;
    let tls = tls_of(&info);
    assert_ne!(tls.port, 0);
    assert_ne!(tls.port, info.port);
    let token = info.token.expose();

    let (status, body) = https_get(tls.port, &tls.fingerprint, "/v1/health", Some(token)).await;
    assert_eq!(status, 200);
    let health: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(health["pid"], daemon.pid());
    let (status, _) = https_get(tls.port, &tls.fingerprint, "/v1/health", None).await;
    assert_eq!(status, 401);
    let wrong = "0".repeat(64);
    let (status, _) = https_get(tls.port, &tls.fingerprint, "/v1/health", Some(&wrong)).await;
    assert_eq!(status, 401);

    let (stream, shown) = connect_pinned(tls.port, &tls.fingerprint).await;
    assert!(
        Fingerprint::of_der(&shown) == tls.fingerprint,
        "the certificate shown is not the lockfile's"
    );
    assert_eq!(stream.get_ref().1.alpn_protocol(), Some(&b"http/1.1"[..]));
    drop(stream);

    // The same router: the events WebSocket opens over HTTPS and counts as
    // a client.
    let ws = events_over_https(&tls, token).await;
    let (_, body) = https_get(tls.port, &tls.fingerprint, "/v1/health", Some(token)).await;
    let health: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(health["ws_clients"], 1);
    drop(ws);

    // The plain loopback port answers as before.
    let (status, body) = http_get(info.port, "/v1/health", Some(token)).await;
    assert_eq!(status, 200);
    let health: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(health["pid"], daemon.pid());
    assert!(daemon.exited().is_none(), "log:\n{}", daemon.log_text());
}

/// On the HTTPS port a request without the valid token gets one answer and
/// its connection ends, whatever it asked: a stranger cannot keep a
/// connection. With the token, a connection carries request after request.
#[tokio::test]
async fn over_https_a_request_without_the_token_ends_its_connection() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let mut daemon = Daemon::spawn(
        tmp.path(),
        "daemon",
        &home,
        &["--listen", "127.0.0.1:0"],
        None,
    );
    let info = daemon.wait_for_lockfile(&home).await;
    let tls = tls_of(&info);

    let wrong = "0".repeat(64);
    for (what, head) in [
        ("an unknown path", get_head("/v1/no-such-path", None)),
        ("a method the route does not take", {
            "DELETE /v1/health HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n".to_owned()
        }),
        ("a wrong token", get_head("/v1/health", Some(&wrong))),
        ("a WebSocket upgrade", {
            "GET /v1/events HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: Upgrade\r\n\
             Upgrade: websocket\r\nSec-WebSocket-Version: 13\r\n\
             Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\r\n"
                .to_owned()
        }),
        ("a body that never comes", {
            "POST /v1/repos HTTP/1.1\r\nHost: 127.0.0.1\r\n\
             Content-Type: application/json\r\nContent-Length: 100000\r\n\r\n"
                .to_owned()
        }),
    ] {
        let (mut stream, _) = connect_pinned(tls.port, &tls.fingerprint).await;
        send_head(&mut stream, &head).await;
        let (status, headers, _) = read_response(&mut stream).await;
        assert_eq!(status, 401, "{what}");
        assert!(
            headers.iter().any(|h| h == "connection: close"),
            "{what}: {headers:?}"
        );
        // Well before the daemon's 10 s head limit could close it.
        let rest = until_closed(&mut stream, Duration::from_secs(5)).await;
        assert!(rest.is_empty(), "{what}: more after the answer");
    }

    let (mut stream, _) = connect_pinned(tls.port, &tls.fingerprint).await;
    for _ in 0..2 {
        send_head(
            &mut stream,
            &get_head("/v1/health", Some(info.token.expose())),
        )
        .await;
        let (status, headers, _) = read_response(&mut stream).await;
        assert_eq!(status, 200);
        assert!(
            !headers.iter().any(|h| h == "connection: close"),
            "{headers:?}"
        );
    }
    assert!(daemon.exited().is_none(), "log:\n{}", daemon.log_text());
}

/// The secrets routes are among the routes both listeners serve: the app
/// reaches the secrets of a daemon on another machine over the pinned HTTPS
/// connection. With the token the overview is the very one the loopback
/// port answers; without it the answer is a 401 and the connection ends, as
/// for every route there. The home's `secrets.toml` names a plugin no
/// daemon has, so the overview read from it is not an empty one.
#[cfg(unix)]
#[tokio::test]
async fn over_https_the_secrets_overview_is_the_loopback_one_behind_the_token() {
    use std::os::unix::fs::PermissionsExt;
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    std::fs::create_dir(&home).unwrap();
    std::fs::set_permissions(&home, std::fs::Permissions::from_mode(0o700)).unwrap();
    let file = home.join("secrets.toml");
    std::fs::write(
        &file,
        "[no-such-plug]\ntoken = { env = \"B1_HTTPS_FILE_V1\" }\n",
    )
    .unwrap();
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600)).unwrap();
    let mut daemon = Daemon::spawn(
        tmp.path(),
        "daemon",
        &home,
        &["--listen", "127.0.0.1:0"],
        None,
    );
    let info = daemon.wait_for_lockfile(&home).await;
    let tls = tls_of(&info);
    let token = info.token.expose();

    let (status, on_loopback) = http_get(info.port, "/v1/secrets", Some(token)).await;
    assert_eq!(status, 200, "{on_loopback}");
    let overview: Value = serde_json::from_str(&on_loopback).unwrap();
    assert_eq!(
        overview["unused"],
        json!([{"table": "no-such-plug", "key": "token"}])
    );
    let (status, over_https) =
        https_get(tls.port, &tls.fingerprint, "/v1/secrets", Some(token)).await;
    assert_eq!(status, 200, "{over_https}");
    assert_eq!(over_https, on_loopback);

    let wrong = "0".repeat(64);
    for (what, token) in [("no token", None), ("a wrong token", Some(wrong.as_str()))] {
        let (mut stream, _) = connect_pinned(tls.port, &tls.fingerprint).await;
        send_head(&mut stream, &get_head("/v1/secrets", token)).await;
        let (status, headers, _) = read_response(&mut stream).await;
        assert_eq!(status, 401, "{what}");
        assert!(
            headers.iter().any(|h| h == "connection: close"),
            "{what}: {headers:?}"
        );
        // Well before the daemon's 10 s head limit could close it.
        let rest = until_closed(&mut stream, Duration::from_secs(5)).await;
        assert!(rest.is_empty(), "{what}: more after the answer");
    }
    assert!(daemon.exited().is_none(), "log:\n{}", daemon.log_text());
}

/// The app's pages are browsers behind the relay, and a browser's preflight
/// carries no token: over HTTPS it gets the very CORS answer the loopback
/// port gives, and then its connection ends, as every connection whose
/// request has no token does.
#[tokio::test]
async fn over_https_a_preflight_is_answered_as_on_loopback_and_then_closed() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let mut daemon = Daemon::spawn(
        tmp.path(),
        "daemon",
        &home,
        &["--listen", "127.0.0.1:0"],
        None,
    );
    let info = daemon.wait_for_lockfile(&home).await;
    let tls = tls_of(&info);
    // The CORS part of an answer, in a fixed order.
    let cors = |headers: &[String]| {
        let mut cors: Vec<String> = headers
            .iter()
            .filter(|h| h.starts_with("access-control-") || h.starts_with("vary: "))
            .cloned()
            .collect();
        cors.sort();
        cors
    };

    let mut plain = TcpStream::connect(("127.0.0.1", info.port)).await.unwrap();
    send_head(&mut plain, PREFLIGHT).await;
    let (status, headers, _) = read_response(&mut plain).await;
    assert_eq!(status, 200, "{headers:?}");
    let on_loopback = cors(&headers);
    assert!(
        on_loopback.contains(&"access-control-allow-origin: http://localhost:5173".to_owned()),
        "{headers:?}"
    );

    let (mut stream, _) = connect_pinned(tls.port, &tls.fingerprint).await;
    send_head(&mut stream, PREFLIGHT).await;
    let (status, headers, _) = read_response(&mut stream).await;
    assert_eq!(status, 200, "{headers:?}");
    assert_eq!(cors(&headers), on_loopback);
    assert!(
        headers.iter().any(|h| h == "connection: close"),
        "{headers:?}"
    );
    let rest = until_closed(&mut stream, PATIENCE).await;
    assert!(rest.is_empty(), "more after the answer");
    assert!(daemon.exited().is_none(), "log:\n{}", daemon.log_text());
}

/// The loopback port is as it was: it answers a CORS preflight, and a
/// request without the token keeps its connection.
#[tokio::test]
async fn the_loopback_port_keeps_its_cors_and_its_connections() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let mut daemon = Daemon::spawn(
        tmp.path(),
        "daemon",
        &home,
        &["--listen", "127.0.0.1:0"],
        None,
    );
    let info = daemon.wait_for_lockfile(&home).await;
    let mut stream = TcpStream::connect(("127.0.0.1", info.port)).await.unwrap();

    send_head(&mut stream, PREFLIGHT).await;
    let (status, headers, _) = read_response(&mut stream).await;
    assert_eq!(status, 200, "{headers:?}");
    assert!(
        headers
            .iter()
            .any(|h| h == "access-control-allow-origin: http://localhost:5173"),
        "{headers:?}"
    );
    assert!(
        !headers.iter().any(|h| h == "connection: close"),
        "{headers:?}"
    );

    send_head(&mut stream, &get_head("/v1/health", None)).await;
    let (status, headers, _) = read_response(&mut stream).await;
    assert_eq!(status, 401);
    assert!(
        !headers.iter().any(|h| h == "connection: close"),
        "{headers:?}"
    );

    send_head(
        &mut stream,
        &get_head("/v1/health", Some(info.token.expose())),
    )
    .await;
    assert_eq!(read_response(&mut stream).await.0, 200);
    assert!(daemon.exited().is_none(), "log:\n{}", daemon.log_text());
}

#[tokio::test]
async fn a_busy_listen_address_exits_4() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let busy = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = busy.local_addr().unwrap().port();
    let address = format!("127.0.0.1:{port}");
    let mut daemon = Daemon::spawn(tmp.path(), "busy", &home, &["--listen", &address], None);
    let status = daemon
        .wait_exit(PATIENCE)
        .await
        .unwrap_or_else(|| panic!("started on a busy port; log:\n{}", daemon.log_text()));
    let log = daemon.log_text();
    assert_eq!(status.code(), Some(4), "log:\n{log}");
    // A client tells a port in use from any other failure to listen by the
    // daemon's own word, not by the system's sentence after it.
    assert!(
        log.starts_with(&format!(
            "smithagentsd: could not listen on {address}: {LISTEN_IN_USE}: "
        )),
        "log:\n{log}"
    );
    assert!(read_lockfile(&home).unwrap().is_none());
    drop(busy);

    // A second daemon for a home whose daemon holds the port is refused for
    // the home, as before: the instance lock is taken first.
    let mut first = Daemon::spawn(
        tmp.path(),
        "first",
        &home,
        &["--listen", "127.0.0.1:0"],
        None,
    );
    let info = first.wait_for_lockfile(&home).await;
    let address = format!("127.0.0.1:{}", tls_of(&info).port);
    let mut second = Daemon::spawn(tmp.path(), "second", &home, &["--listen", &address], None);
    let status = second
        .wait_exit(PATIENCE)
        .await
        .unwrap_or_else(|| panic!("a second daemon started; log:\n{}", second.log_text()));
    assert_eq!(status.code(), Some(3), "log:\n{}", second.log_text());
    assert!(first.exited().is_none(), "log:\n{}", first.log_text());
    assert_eq!(read_lockfile(&home).unwrap(), Some(info));
}

#[tokio::test]
async fn without_listen_the_lockfile_has_no_tls() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let mut daemon = Daemon::spawn(tmp.path(), "daemon", &home, &[], None);
    let info = daemon.wait_for_lockfile(&home).await;
    assert!(info.tls.is_none());
    // The raw file holds the token: only its keys are shown.
    let raw = std::fs::read_to_string(lockfile_path(&home)).unwrap();
    let raw: Value = serde_json::from_str(&raw).unwrap();
    let mut keys: Vec<&str> = raw
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    keys.sort_unstable();
    assert_eq!(keys, ["pid", "port", "token", "version"]);
}

#[tokio::test]
async fn the_token_and_the_fingerprint_are_not_in_the_daemons_log() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let mut daemon = Daemon::spawn(
        tmp.path(),
        "daemon",
        &home,
        &["--listen", "127.0.0.1:0"],
        None,
    );
    let info = daemon.wait_for_lockfile(&home).await;
    let tls = tls_of(&info);
    let token = info.token.expose();
    let (status, _) = https_get(tls.port, &tls.fingerprint, "/v1/health", Some(token)).await;
    assert_eq!(status, 200);

    // The event stream's token in its query, as a browser sends it: taken
    // over the loopback port, and a wrong one refused over either port.
    let wrong = "7e57".repeat(16);
    let url = format!("ws://127.0.0.1:{}/v1/events?token={token}", info.port);
    let (ws, _) = tokio::time::timeout(PATIENCE, tokio_tungstenite::connect_async(url))
        .await
        .expect("the WebSocket did not open")
        .unwrap();
    drop(ws);
    let url = format!("ws://127.0.0.1:{}/v1/events?token={wrong}", info.port);
    assert!(
        tokio::time::timeout(PATIENCE, tokio_tungstenite::connect_async(url))
            .await
            .expect("no answer to a wrong token")
            .is_err()
    );
    let (status, _) = https_get(
        tls.port,
        &tls.fingerprint,
        &format!("/v1/events?token={wrong}"),
        None,
    )
    .await;
    assert_eq!(status, 401);
    // The right token over the HTTPS port passes the gate; the request is
    // refused only for the missing upgrade.
    let _ = https_get(
        tls.port,
        &tls.fingerprint,
        &format!("/v1/events?token={token}"),
        None,
    )
    .await;

    // No message here may show the log: it would show what it holds.
    let digits = tls.fingerprint.as_str().trim_start_matches("sha256:");
    assert_eq!(digits.len(), 64);
    let log = daemon.log_text();
    assert!(!log.contains(token), "the token is in the daemon's log");
    assert!(
        !log.contains("token="),
        "part of a query token is in the daemon's log"
    );
    assert!(
        !log.contains(&wrong),
        "a token sent in a query is in the daemon's log"
    );
    assert!(
        !log.contains(digits),
        "the fingerprint is in the daemon's log"
    );
    assert!(
        log.contains(&format!("127.0.0.1:{}", tls.port)),
        "the log does not name the HTTPS port"
    );
    let args = Command::new("ps")
        .args(["-o", "args=", "-p", &daemon.pid().to_string()])
        .output()
        .unwrap();
    let args = String::from_utf8_lossy(&args.stdout);
    assert!(args.contains("--listen"), "not the daemon's arguments");
    assert!(
        !args.contains(token),
        "the token is in the daemon's arguments"
    );
    assert!(
        !args.contains(digits),
        "the fingerprint is in the daemon's arguments"
    );
}

/// SIGTERM, and the idle exit, end the HTTPS listener with the loopback
/// one: connections open on it, handshaken or not, do not hold the daemon.
///
/// The events WebSocket, opened first, keeps the daemon up while the test
/// opens the other connections; the idle clock starts again when it closes.
/// The idle clock also runs from the start, so the WebSocket must open
/// within the idle timeout: 3 s leave room for a stall.
#[tokio::test]
async fn sigterm_and_the_idle_exit_stop_both_listeners() {
    for (name, extra) in [
        (
            "sigterm",
            &["--listen", "127.0.0.1:0", "--no-idle-exit"][..],
        ),
        (
            "idle",
            &["--listen", "127.0.0.1:0", "--idle-timeout-secs", "3"],
        ),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().join("home");
        let mut daemon = Daemon::spawn(tmp.path(), name, &home, extra, None);
        let info = daemon.wait_for_lockfile(&home).await;
        let tls = tls_of(&info);
        let events = events_over_https(&tls, info.token.expose()).await;
        let (mut handshaken, _) = connect_pinned(tls.port, &tls.fingerprint).await;
        let mut silent = TcpStream::connect(("127.0.0.1", tls.port)).await.unwrap();
        drop(events);
        if name == "sigterm" {
            terminate(&daemon);
        }

        let status = daemon.wait_exit(PATIENCE).await.unwrap_or_else(|| {
            panic!(
                "{name}: the daemon kept running; log:\n{}",
                daemon.log_text()
            )
        });
        let log = daemon.log_text();
        assert_eq!(status.code(), Some(0), "{name}: log:\n{log}");
        assert!(
            !log.contains("requests still open"),
            "{name}: a connection held the stop; log:\n{log}"
        );
        assert_eq!(read_lockfile(&home).unwrap(), None, "{name}");
        let mut buf = [0u8; 16];
        let closed = tokio::time::timeout(PATIENCE, handshaken.read(&mut buf)).await;
        assert!(matches!(closed, Ok(Ok(0) | Err(_))), "{name}: {closed:?}");
        let closed = tokio::time::timeout(PATIENCE, silent.read(&mut buf)).await;
        assert!(matches!(closed, Ok(Ok(0) | Err(_))), "{name}: {closed:?}");
    }
}

#[tokio::test]
async fn feedback_leftovers_are_removed_when_the_daemon_starts() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let paths = Paths { home: home.clone() };
    let upload = paths.feedback_tmp_dir().join("x").join("upload");
    std::fs::create_dir_all(&upload).unwrap();
    std::fs::write(upload.join("file-1"), b"left by a crashed run").unwrap();

    let mut daemon = Daemon::spawn(tmp.path(), "daemon", &home, &[], None);
    daemon.wait_for_lockfile(&home).await;

    let left: Vec<_> = std::fs::read_dir(paths.feedback_tmp_dir())
        .map(|entries| entries.flatten().map(|e| e.path()).collect())
        .unwrap_or_default();
    assert!(left.is_empty(), "{left:?}; log:\n{}", daemon.log_text());
}

/// A `git` for the daemon's `PATH` that, on `git commit`, touches `marker`
/// and waits `pause` before running the real git.
fn slow_commit_git(bin: &Path, marker: &Path, pause: Duration) {
    let real = Command::new("sh")
        .args(["-c", "command -v git"])
        .output()
        .unwrap();
    let real = String::from_utf8(real.stdout).unwrap().trim().to_string();
    assert!(real.starts_with('/'), "no git found: {real:?}");
    std::fs::create_dir_all(bin).unwrap();
    let script = format!(
        "#!/bin/sh\nfor a in \"$@\"; do\n  if [ \"$a\" = commit ]; then : > '{}'; sleep {}; break; fi\ndone\nexec '{real}' \"$@\"\n",
        marker.display(),
        pause.as_secs()
    );
    let path = bin.join("git");
    std::fs::write(&path, script).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
}

/// The daemon exits for idleness only once a submission whose client went
/// away has finished: its branch, its record and its intent all exist.
#[tokio::test]
async fn a_running_submission_keeps_an_idle_daemon_up() {
    use smithagents_core::feedback::{FeedbackKind, FeedbackRequest, SendAs, SubmissionId};

    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let repo_dir = tmp.path().join("repo");
    std::fs::create_dir_all(&repo_dir).unwrap();
    for args in [
        &["init", "-q", "-b", "main"][..],
        &["config", "user.name", "Test User"],
        &["config", "user.email", "test@example.invalid"],
        &["commit", "-q", "--allow-empty", "-m", "init"],
    ] {
        let ok = Command::new("git")
            .args(args)
            .current_dir(&repo_dir)
            .status()
            .unwrap();
        assert!(ok.success(), "git {args:?}");
    }
    let bin = tmp.path().join("bin");
    let marker = tmp.path().join("committing");
    slow_commit_git(&bin, &marker, Duration::from_secs(3));
    let path = format!(
        "{}:{}",
        bin.display(),
        std::env::var("PATH").unwrap_or_default()
    );
    let log = tmp.path().join("daemon.log");
    let out = File::create(&log).unwrap();
    let mut daemon = Daemon {
        child: Command::new(DAEMON)
            .arg("--home")
            .arg(&home)
            // The events stream below must open before the idle exit: 3 s
            // leave room for a stall.
            .args(["--claude-bin", FAKE_CLAUDE, "--idle-timeout-secs", "3"])
            .env("PATH", path)
            .env_remove("SMITHAGENTS_HOME")
            .stdin(Stdio::null())
            .stdout(out.try_clone().unwrap())
            .stderr(out)
            .spawn()
            .unwrap(),
        log,
    };
    let info = daemon.wait_for_lockfile(&home).await;
    let client = smithagents_client::Client::new(&info);
    // A connected client keeps the daemon up while the test sets up.
    let events = client.events(None).await.unwrap();
    let repo = client
        .add_repo(&repo_dir, AddSourceControl::Git)
        .await
        .unwrap();
    let request = FeedbackRequest {
        submission_id: SubmissionId::new(),
        main_idea: "Fix the zoom".into(),
        kind: FeedbackKind::Bug,
        repo_id: repo.id,
        send_as: SendAs::Intent,
        idea: None,
        app_version: "0.1.0".into(),
        platform: "macos".into(),
        attachments: vec![],
        public_acknowledged: false,
    };
    let submit = {
        let (client, request) = (client.clone(), request.clone());
        tokio::spawn(async move { client.submit_feedback(&request, &[]).await })
    };
    let deadline = Instant::now() + PATIENCE;
    while !marker.exists() {
        assert!(
            Instant::now() < deadline,
            "the commit never began; log:\n{}",
            daemon.log_text()
        );
        tokio::time::sleep(POLL).await;
    }
    // Every client goes away while the commit waits.
    submit.abort();
    let _ = submit.await;
    drop(events);

    let status = daemon
        .wait_exit(PATIENCE)
        .await
        .unwrap_or_else(|| panic!("the daemon never went idle; log:\n{}", daemon.log_text()));
    assert_eq!(status.code(), Some(0), "log:\n{}", daemon.log_text());
    let store = Store::open(&Paths { home }.db_path()).await.unwrap();
    let row = store
        .get_submission(request.submission_id)
        .await
        .unwrap()
        .unwrap_or_else(|| panic!("no record; log:\n{}", daemon.log_text()));
    assert!(
        row.intent_id.is_some(),
        "no intent; log:\n{}",
        daemon.log_text()
    );
    let tip = Command::new("git")
        .args(["rev-parse", &format!("refs/heads/{}", row.branch)])
        .current_dir(&repo_dir)
        .output()
        .unwrap();
    assert_eq!(String::from_utf8_lossy(&tip.stdout).trim(), row.commit);
}

#[tokio::test]
async fn unknown_flag_is_a_usage_error() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let mut daemon = Daemon::spawn(tmp.path(), "daemon", &home, &["--bogus"], None);
    let status = daemon
        .wait_exit(PATIENCE)
        .await
        .expect("daemon started despite an unknown flag");
    assert_eq!(status.code(), Some(2), "log:\n{}", daemon.log_text());
    let log = daemon.log_text();
    assert!(
        log.contains("--bogus") && log.contains("usage:"),
        "log:\n{log}"
    );
    assert!(!home.exists(), "nothing is created on a usage error");
}

#[cfg(unix)]
#[tokio::test]
async fn a_home_that_is_not_utf8_is_refused_at_startup() {
    // Worktree paths under it could not be written as JSON, in events or
    // answers, so the daemon does not start there at all.
    use std::os::unix::ffi::OsStringExt;

    let tmp = tempfile::tempdir().unwrap();
    let home = tmp
        .path()
        .join(std::ffi::OsString::from_vec(b"home-\xff".to_vec()));
    let mut daemon = Daemon::spawn(tmp.path(), "daemon", &home, &[], None);
    let status = daemon
        .wait_exit(PATIENCE)
        .await
        .expect("the daemon started in a home whose path is not UTF-8");
    assert_eq!(status.code(), Some(1), "log:\n{}", daemon.log_text());
    let log = daemon.log_text();
    assert!(
        log.contains("the home directory must be a UTF-8 path"),
        "log:\n{log}"
    );
    assert!(!home.exists(), "nothing is created");
}

#[tokio::test]
async fn agents_left_running_by_a_previous_daemon_start_dead() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let paths = Paths { home: home.clone() };
    paths.ensure_dirs().unwrap();
    let repo = Repo {
        id: RepoId::new(),
        path: tmp.path().join("repo"),
        source_control: Some(SourceControl::Git {
            default_branch: "main".into(),
        }),
        created_at: Utc::now(),
    };
    let agent = Agent {
        id: AgentId::new(),
        name: "Mercury".into(),
        color: palette()[0],
        repo_id: repo.id,
        worktree_path: tmp.path().join("wt"),
        branch: Some("agent/mercury-00000000".into()),
        harness_session_id: Some("s1".into()),
        state: AgentState::Working,
        created_at: Utc::now(),
        closed_at: None,
        intent_id: None,
        program: AgentProgram::ClaudeCode,
        isolation: Isolation::Worktree,
        delivery: None,
    };
    {
        let store = Store::open(&paths.db_path()).await.unwrap();
        store.insert_repo(&repo).await.unwrap();
        store.insert_agent(&agent).await.unwrap();
    }

    let mut daemon = Daemon::spawn(tmp.path(), "daemon", &home, &[], None);
    let info = daemon.wait_for_lockfile(&home).await;
    let (status, body) = http_get(info.port, "/v1/agents", Some(info.token.expose())).await;
    assert_eq!(status, 200, "{body}");
    let agents: Vec<Agent> = serde_json::from_str(&body).unwrap();
    assert_eq!(agents.len(), 1);
    assert_eq!(agents[0].id, agent.id);
    assert_eq!(agents[0].state, AgentState::Dead);
    assert_eq!(agents[0].harness_session_id.as_deref(), Some("s1"));
}

/// The code a refused client call was answered with.
fn refusal<T: std::fmt::Debug>(answer: Result<T, ClientError>) -> (u16, String) {
    match answer {
        Err(ClientError::Api { status, code, .. }) => (status, code),
        other => panic!("expected a refusal, got {other:?}"),
    }
}

#[tokio::test]
async fn a_daemon_without_git_starts_and_says_so() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let no_git = tmp.path().join("no-such-git");
    let no_git = no_git.to_str().unwrap();
    let mut daemon = Daemon::spawn(tmp.path(), "daemon", &home, &["--git-bin", no_git], None);
    let info = daemon.wait_for_lockfile(&home).await;
    let client = smithagents_client::Client::new(&info);
    // Nothing has asked for git yet, so it was not run.
    assert_eq!(client.health().await.unwrap().git, None);

    let folder = tmp.path().join("folder");
    std::fs::create_dir(&folder).unwrap();
    let plain = client
        .add_repo(&folder, AddSourceControl::None)
        .await
        .unwrap();
    assert_eq!(plain.source_control, None);

    let folder2 = tmp.path().join("folder2");
    std::fs::create_dir(&folder2).unwrap();
    let answer = client.add_repo(&folder2, AddSourceControl::Git).await;
    assert_eq!(refusal(answer), (400, "git_not_installed".into()));
    assert_eq!(client.health().await.unwrap().git, Some(false));
    let folder3 = tmp.path().join("folder3");
    let answer = client.add_repo(&folder3, AddSourceControl::NewGit).await;
    assert_eq!(refusal(answer), (400, "git_not_installed".into()));
    assert!(!folder3.exists(), "nothing is made without git");
    let answer = client.set_source_control(plain.id, true).await;
    assert_eq!(refusal(answer), (400, "git_not_installed".into()));

    assert_eq!(client.list_repos().await.unwrap(), vec![plain]);
    assert_eq!(client.health().await.unwrap().git, Some(false));
    assert!(daemon.exited().is_none(), "log:\n{}", daemon.log_text());
}

/// A `git` for `--git-bin` at `<bin>/git` that appends each call's
/// arguments to `calls`, then runs the real git.
fn recording_git(bin: &Path, calls: &Path) -> PathBuf {
    let real = Command::new("sh")
        .args(["-c", "command -v git"])
        .output()
        .unwrap();
    let real = String::from_utf8(real.stdout).unwrap().trim().to_string();
    assert!(real.starts_with('/'), "no git found: {real:?}");
    std::fs::create_dir_all(bin).unwrap();
    let script = format!(
        "#!/bin/sh\necho \"$*\" >> '{}'\nexec '{real}' \"$@\"\n",
        calls.display()
    );
    let path = bin.join("git");
    std::fs::write(&path, script).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    path
}

/// A git repository on `main` with one empty commit, made with the test's
/// own git, not the daemon's.
fn make_git_repo(dir: &Path) {
    std::fs::create_dir_all(dir).unwrap();
    git_out(dir, &["init", "-q", "-b", "main"]);
    git_out(
        dir,
        &[
            "-c",
            "user.name=Test User",
            "-c",
            "user.email=test@example.invalid",
            "commit",
            "-q",
            "--allow-empty",
            "-m",
            "init",
        ],
    );
}

#[tokio::test]
async fn a_daemon_runs_no_git_until_git_is_asked_for() {
    // Where git is not installed, running it can open the system's dialog
    // offering to install it: a daemon of plain folders must never.
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let calls = tmp.path().join("git-calls");
    let git = recording_git(&tmp.path().join("bin"), &calls);
    let mut daemon = Daemon::spawn_with_env(
        tmp.path(),
        "daemon",
        &home,
        &["--git-bin", git.to_str().unwrap()],
        None,
        &[("FAKE_CLAUDE_FIXTURE", Some(OsStr::new(HELLO_TURN)))],
    );
    let info = daemon.wait_for_lockfile(&home).await;
    let client = smithagents_client::Client::new(&info);
    assert_eq!(client.health().await.unwrap().git, None);

    // A git repository added as a plain folder runs no git either, nor does
    // an agent working in it.
    let folder = tmp.path().join("folder");
    make_git_repo(&folder);
    let plain = client
        .add_repo(&folder, AddSourceControl::None)
        .await
        .unwrap();
    assert_eq!(client.list_repos().await.unwrap(), vec![plain.clone()]);
    let agent = client.create_agent(plain.id).await.unwrap();
    client.send_message(agent.id, "hello").await.unwrap();
    let ended = turn_ended(&client, &daemon, agent.id).await;
    assert_eq!(ended.state, AgentState::Done, "log:\n{}", daemon.log_text());
    assert_eq!(client.health().await.unwrap().git, None);
    assert!(
        !calls.exists(),
        "git ran: {:?}; log:\n{}",
        std::fs::read_to_string(&calls),
        daemon.log_text()
    );

    // Asked for, git runs, and health says it can.
    let repo_dir = tmp.path().join("repo");
    make_git_repo(&repo_dir);
    let repo = client
        .add_repo(&repo_dir, AddSourceControl::Git)
        .await
        .unwrap();
    assert_eq!(repo.default_branch(), Some("main"));
    assert_eq!(client.health().await.unwrap().git, Some(true));
    let ran = std::fs::read_to_string(&calls).unwrap();
    assert!(ran.lines().any(|call| call == "--version"), "{ran}");
}

/// A `--claude-bin` in `dir` whose `--version` appends a line to
/// `<dir>/version.runs`, waits for `<dir>/go`, then prints a version.
fn held_version_stand_in(dir: &Path) -> PathBuf {
    let path = dir.join("held-claude");
    let script = format!(
        "#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then\n  echo version >> '{runs}'\n  while [ ! -e '{go}' ]; do sleep 0.05; done\n  echo '2.1.332 (Claude Code)'\nfi\n",
        runs = dir.join("version.runs").display(),
        go = dir.join("go").display(),
    );
    std::fs::write(&path, script).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    path
}

/// Until `file` has a line, within `PATIENCE`.
async fn wait_for_line(file: &Path) {
    let deadline = Instant::now() + PATIENCE;
    while std::fs::read_to_string(file).map_or(true, |text| text.lines().count() == 0) {
        assert!(Instant::now() < deadline, "no line in {}", file.display());
        tokio::time::sleep(POLL).await;
    }
}

/// `client.programs()` until Claude Code's state is not `unchecked`, within
/// `PATIENCE`.
async fn poll_until_checked(
    client: &smithagents_client::Client,
) -> smithagents_core::program::ProgramsStatus {
    let deadline = Instant::now() + PATIENCE;
    loop {
        let status = client.programs().await.unwrap();
        if status.programs[0].state != smithagents_core::program::ProgramState::Unchecked {
            return status;
        }
        assert!(Instant::now() < deadline, "Claude Code never checked");
        tokio::time::sleep(POLL).await;
    }
}

/// `client.sign_ins()` until the row of Claude Code is neither `unchecked`
/// nor `checking`, within `PATIENCE`.
async fn poll_until_sign_ins_checked(
    client: &smithagents_client::Client,
) -> smithagents_core::sign_ins::SignIn {
    let deadline = Instant::now() + PATIENCE;
    loop {
        let overview = client
            .sign_ins()
            .await
            .unwrap_or_else(|e| panic!("the sign-ins could not be read: {e}"));
        let row = overview
            .sign_ins
            .into_iter()
            .find(|row| row.id == "agents:claude_code");
        if let Some(row) = row {
            if row.state != smithagents_core::sign_ins::SignInState::Unchecked && !row.checking {
                return row;
            }
        }
        assert!(
            Instant::now() < deadline,
            "Claude Code's sign-in never checked"
        );
        tokio::time::sleep(POLL).await;
    }
}

#[tokio::test]
async fn the_check_at_the_start_runs_only_the_flags_stand_ins_and_never_delays_readiness() {
    use smithagents_core::program::{GitState, ProgramState};
    let tmp = tempfile::tempdir().unwrap();
    // A --claude-bin that records its --version and waits for `go` before
    // it answers.
    let claude = held_version_stand_in(tmp.path());
    let home = tmp.path().join("home");
    let mut daemon = Daemon::spawn(
        tmp.path(),
        "daemon",
        &home,
        &["--claude-bin", claude.to_str().unwrap()],
        None,
    );
    // Ready while the check waits.
    let info = daemon.wait_for_lockfile(&home).await;
    wait_for_line(&tmp.path().join("version.runs")).await;
    std::fs::write(tmp.path().join("go"), "").unwrap();
    let client = smithagents_client::Client::new(&info);
    assert_eq!(
        poll_until_checked(&client).await.programs[0].state,
        ProgramState::Ok
    );
    // Once: the start's check, and no second one beside it.
    let ran = std::fs::read_to_string(tmp.path().join("version.runs")).unwrap();
    assert_eq!(ran.lines().count(), 1, "{ran:?}");
    // agy and Codex: no flag here, the guard on: nothing looked up, no
    // tripwire line (the drop of `daemon` checks the log).
    let status = client.programs().await.unwrap();
    assert!(status.programs[1..]
        .iter()
        .all(|p| p.state == ProgramState::Unsupported && p.path.is_none()));
    // git is not checked at a start.
    assert_eq!(status.git.state, GitState::Unchecked);
}

/// Agent `id` once its turn has ended (`Done` or `Dead`).
async fn turn_ended(client: &smithagents_client::Client, daemon: &Daemon, id: AgentId) -> Agent {
    let deadline = Instant::now() + PATIENCE;
    loop {
        let agents = client.list_agents(false).await.unwrap();
        let agent = agents.into_iter().find(|a| a.id == id).expect("open agent");
        if matches!(agent.state, AgentState::Done | AgentState::Dead) {
            return agent;
        }
        assert!(
            Instant::now() < deadline,
            "the turn did not end; log:\n{}",
            daemon.log_text()
        );
        tokio::time::sleep(POLL).await;
    }
}

#[tokio::test]
async fn a_plain_folder_is_worked_in_without_git() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let no_git = tmp.path().join("no-such-git");
    let mut daemon = Daemon::spawn_with_env(
        tmp.path(),
        "daemon",
        &home,
        &["--git-bin", no_git.to_str().unwrap()],
        None,
        &[("FAKE_CLAUDE_FIXTURE", Some(OsStr::new(HELLO_TURN)))],
    );
    let info = daemon.wait_for_lockfile(&home).await;
    let client = smithagents_client::Client::new(&info);

    // A git repository, made with the test's own git and holding a file
    // git does not track, added as a plain folder.
    let folder = tmp.path().join("folder");
    make_git_repo(&folder);
    std::fs::write(folder.join("notes.txt"), "draft\n").unwrap();
    let git_state = || {
        [
            &["status", "--porcelain"][..],
            &["log", "--all", "--format=%H %s"],
            &["for-each-ref", "--format=%(refname) %(objectname)"],
            &["worktree", "list", "--porcelain"],
        ]
        .map(|args| git_out(&folder, args))
    };
    let before = git_state();
    assert_eq!(before[0], "?? notes.txt");
    let plain = client
        .add_repo(&folder, AddSourceControl::None)
        .await
        .unwrap();

    let agent = client
        .create_agent(plain.id)
        .await
        .unwrap_or_else(|e| panic!("{e}; log:\n{}", daemon.log_text()));
    assert_eq!(agent.worktree_path, plain.path);
    assert_eq!(agent.branch, None);
    client.send_message(agent.id, "hello").await.unwrap();
    let ended = turn_ended(&client, &daemon, agent.id).await;
    assert_eq!(ended.state, AgentState::Done, "log:\n{}", daemon.log_text());
    assert_eq!(ended.worktree_path, plain.path);
    let reply = client.messages(agent.id, 0).await.unwrap();
    assert_eq!(
        reply.last().map(|m| m.text.as_str()),
        Some("Hi! How can I help you today?")
    );

    assert_eq!(git_state(), before, "the folder's git is as it was");
    assert_eq!(
        client.health().await.unwrap().git,
        None,
        "git was not looked for"
    );
    assert!(daemon.exited().is_none(), "log:\n{}", daemon.log_text());
}

// The daemon connects its secrets service to its agents: a message is
// refused while a variable of `[agent_env]` does not resolve, and once a
// check finds it resolving the next turn is given it. The daemon's log
// holds neither the variable's name nor its value.
#[cfg(unix)]
#[tokio::test]
async fn the_daemon_gives_its_agents_the_environment_its_secrets_file_names() {
    use std::os::unix::fs::PermissionsExt;

    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    std::fs::create_dir(&home).unwrap();
    std::fs::set_permissions(&home, std::fs::Permissions::from_mode(0o700)).unwrap();
    let value = tmp.path().join("value");
    std::fs::write(&value, "").unwrap();
    let file = home.join("secrets.toml");
    std::fs::write(
        &file,
        format!(
            "[agent_env]\nA1_DAEMON_AGENT_TOKEN = {{ command = [\"sh\", \"-c\", \"cat '{}'\"] }}\n",
            value.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600)).unwrap();
    let given = tmp.path().join("given");
    let no_git = tmp.path().join("no-such-git");
    let mut daemon = Daemon::spawn_with_env(
        tmp.path(),
        "daemon",
        &home,
        &["--git-bin", no_git.to_str().unwrap()],
        None,
        &[
            ("FAKE_CLAUDE_FIXTURE", Some(OsStr::new(HELLO_TURN))),
            (
                "FAKE_CLAUDE_ENV_VALUES",
                Some(OsStr::new("A1_DAEMON_AGENT_TOKEN")),
            ),
            ("FAKE_CLAUDE_ENV_VALUES_FILE", Some(given.as_os_str())),
        ],
    );
    let info = daemon.wait_for_lockfile(&home).await;
    let client = smithagents_client::Client::new(&info);
    let folder = tmp.path().join("folder");
    std::fs::create_dir_all(&folder).unwrap();
    let plain = client
        .add_repo(&folder, AddSourceControl::None)
        .await
        .unwrap();
    let agent = client.create_agent(plain.id).await.unwrap();

    match client.send_message(agent.id, "hello").await {
        Err(ClientError::Api {
            status,
            code,
            message,
        }) => assert_eq!(
            (status, code.as_str(), message.as_str()),
            (
                409,
                "agent_env_unresolved",
                "the agent's environment could not be put together: A1_DAEMON_AGENT_TOKEN \
                 (its command printed nothing). See Settings, Secrets."
            )
        ),
        other => panic!("expected a refusal, got {other:?}"),
    }
    assert!(client.messages(agent.id, 0).await.unwrap().is_empty());

    std::fs::write(&value, "ghx-a1-daemon-5ecret\n").unwrap();
    client.check_agent_env().await.unwrap();
    client.send_message(agent.id, "hello").await.unwrap();
    let ended = turn_ended(&client, &daemon, agent.id).await;
    assert_eq!(ended.state, AgentState::Done, "log:\n{}", daemon.log_text());
    assert_eq!(
        std::fs::read_to_string(&given).unwrap(),
        "A1_DAEMON_AGENT_TOKEN=ghx-a1-daemon-5ecret\n"
    );
    let log = daemon.log_text();
    assert!(
        log.contains("the agent's environment could not be put together"),
        "{log}"
    );
    for held in ["A1_DAEMON_AGENT_TOKEN", "5ecret"] {
        assert!(!log.contains(held), "{held:?} is in the log:\n{log}");
    }
    assert!(daemon.exited().is_none(), "log:\n{log}");
}

/// A daemon whose HOME is the test's own, `<tmp>/user-home`, holding
/// `gitconfig` as its `.gitconfig`: git's identity is the test's, not this
/// machine's. Nothing else names one: the system's configuration is not
/// read, and what the test process inherited is not passed on.
fn spawn_in_own_git_home(tmp: &Path, home: &Path, gitconfig: &str) -> Daemon {
    let user_home = tmp.join("user-home");
    std::fs::create_dir_all(&user_home).unwrap();
    std::fs::write(user_home.join(".gitconfig"), gitconfig).unwrap();
    let xdg = user_home.join(".config");
    let env: [(&str, Option<&OsStr>); 12] = [
        ("HOME", Some(user_home.as_os_str())),
        ("XDG_CONFIG_HOME", Some(xdg.as_os_str())),
        ("GIT_CONFIG_NOSYSTEM", Some(OsStr::new("1"))),
        ("GIT_CONFIG_GLOBAL", None),
        ("GIT_CONFIG_SYSTEM", None),
        ("GIT_CONFIG_PARAMETERS", None),
        ("GIT_CONFIG_COUNT", None),
        ("GIT_AUTHOR_NAME", None),
        ("GIT_AUTHOR_EMAIL", None),
        ("GIT_COMMITTER_NAME", None),
        ("GIT_COMMITTER_EMAIL", None),
        ("EMAIL", None),
    ];
    Daemon::spawn_with_env(tmp, "daemon", home, &[], None, &env)
}

/// `git <args>` in `dir`, its output trimmed.
fn git_out(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .args(args)
        .current_dir(dir)
        .env("LC_ALL", "C")
        .output()
        .unwrap();
    assert!(out.status.success(), "git {args:?}");
    String::from_utf8_lossy(&out.stdout).trim().to_owned()
}

#[tokio::test]
async fn a_new_git_repository_starts_with_one_commit_on_main() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let gitconfig = "[user]\n\tname = Test User\n\temail = test@example.invalid\n";
    let mut daemon = spawn_in_own_git_home(tmp.path(), &home, gitconfig);
    let info = daemon.wait_for_lockfile(&home).await;
    let client = smithagents_client::Client::new(&info);

    let fresh = tmp.path().join("fresh");
    let repo = client
        .add_repo(&fresh, AddSourceControl::NewGit)
        .await
        .unwrap_or_else(|e| panic!("{e}; log:\n{}", daemon.log_text()));
    assert_eq!(repo.default_branch(), Some("main"));
    assert_eq!(client.health().await.unwrap().git, Some(true));
    assert_eq!(repo.path, std::fs::canonicalize(&fresh).unwrap());
    assert_eq!(git_out(&fresh, &["rev-list", "--count", "main"]), "1");
    assert_eq!(
        git_out(&fresh, &["log", "-1", "--format=%s"]),
        "Initial commit"
    );
    assert_eq!(
        git_out(&fresh, &["log", "-1", "--format=%an <%ae>"]),
        "Test User <test@example.invalid>",
        "the identity is the user's own"
    );
    assert_eq!(git_out(&fresh, &["status", "--porcelain"]), "");

    // A worktree can branch from that commit.
    let agent = client.create_agent(repo.id).await.unwrap();
    assert!(agent.worktree_path.is_dir());
    assert!(daemon.exited().is_none(), "log:\n{}", daemon.log_text());
}

#[tokio::test]
async fn a_new_repository_without_a_git_identity_is_refused_and_leaves_no_folder() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let mut daemon = spawn_in_own_git_home(tmp.path(), &home, "[user]\n\tuseConfigOnly = true\n");
    let info = daemon.wait_for_lockfile(&home).await;
    let client = smithagents_client::Client::new(&info);

    let fresh = tmp.path().join("fresh");
    let answer = client.add_repo(&fresh, AddSourceControl::NewGit).await;
    assert_eq!(refusal(answer), (400, "git_identity_missing".into()));
    assert!(!fresh.exists(), "the folder it made is removed");
    // A folder that was there and empty stays, as empty as it was.
    let empty = tmp.path().join("empty");
    std::fs::create_dir(&empty).unwrap();
    let answer = client.add_repo(&empty, AddSourceControl::NewGit).await;
    assert_eq!(refusal(answer), (400, "git_identity_missing".into()));
    assert_eq!(std::fs::read_dir(&empty).unwrap().count(), 0);

    assert_eq!(client.list_repos().await.unwrap(), vec![]);
    assert!(daemon.exited().is_none(), "log:\n{}", daemon.log_text());
}

// ------------------------------------------------------------------- limits
//
// These daemons read the real machine, so no test decides anything on its
// numbers: every limit is off, or set where no machine's reading crosses it.

/// A home whose database holds, before any daemon starts, a plain
/// repository on `<tmp>/folder`, a `Queued` intent on it with no
/// dependency, the agent defaults `defaults` and the plan's reading `plan`.
/// Returns the home and the intent's id.
async fn home_with_a_queued_intent(
    tmp: &Path,
    defaults: Value,
    plan: Option<PlanWindow>,
) -> (PathBuf, IntentId) {
    let paths = Paths {
        home: tmp.join("home"),
    };
    paths.ensure_dirs().unwrap();
    let store = Store::open(&paths.db_path()).await.unwrap();
    let folder = tmp.join("folder");
    std::fs::create_dir_all(&folder).unwrap();
    let repo = Repo {
        id: RepoId::new(),
        path: std::fs::canonicalize(&folder).unwrap(),
        source_control: None,
        created_at: Utc::now(),
    };
    store.insert_repo(&repo).await.unwrap();
    let now = Utc::now();
    let content = Content {
        title: "Smooth zoom".into(),
        kind: IntentKind::Task,
        current_behavior: "The zoom stutters".into(),
        questions: vec![],
        preconditions: vec![],
        criteria: vec![Item {
            id: ItemId::new(),
            text: "The zoom is smooth".into(),
            status: ItemStatus::Accepted,
            edited: false,
            intent_ref: None,
            fixed: false,
        }],
        stories: vec![],
        depends_on: vec![],
    };
    let intent = Intent {
        id: IntentId::new(),
        repo_id: repo.id,
        slug: "smooth-zoom".into(),
        state: IntentState::Queued,
        phase: Phase::Review,
        seed: Seed {
            kind: None,
            source: SeedSource::Text,
            text: "the zoom stutters".into(),
        },
        content: content.clone(),
        agent_id: None,
        created_at: now,
        updated_at: now,
        queued_at: Some(now),
        sent_at: None,
        resolved_at: None,
        last_start_error: None,
        base_branch: None,
        origin: None,
        program: None,
    };
    let first = IntentVersion {
        intent_id: intent.id,
        version: 1,
        author: VersionAuthor::Seed,
        content,
        at: now,
    };
    store.insert_intent(&intent, &first).await.unwrap();
    store
        .set_setting("agent_defaults", &defaults)
        .await
        .unwrap();
    if let Some(plan) = plan {
        store.save_plan_window(&plan).await.unwrap();
    }
    (paths.home, intent.id)
}

/// A daemon over `home` that exits after a second without work, whose
/// agents' turns say hello and report their usage.
fn spawn_idle_after_a_second(tmp: &Path, home: &Path) -> Daemon {
    Daemon::spawn_with_env(
        tmp,
        "daemon",
        home,
        &["--idle-timeout-secs", "1"],
        None,
        &[("FAKE_CLAUDE_FIXTURE", Some(OsStr::new(HELLO_TURN)))],
    )
}

/// The state of intent `id` in the database of `home`.
async fn stored_state(home: &Path, id: IntentId) -> IntentState {
    let store = Store::open(&Paths { home: home.into() }.db_path())
        .await
        .unwrap();
    store.get_intent(id).await.unwrap().unwrap().state
}

/// Well past its idle timeout the daemon is up and intent `id` still
/// waits; once every limit is turned off, the intent starts, its turn ends
/// and the daemon exits as idle.
async fn stays_up_until_every_limit_is_off(daemon: &mut Daemon, home: &Path, id: IntentId) {
    let info = daemon.wait_for_lockfile(home).await;
    tokio::time::sleep(Duration::from_secs(4)).await;
    assert!(
        daemon.exited().is_none(),
        "exited while an intent waited; log:\n{}",
        daemon.log_text()
    );
    let client = smithagents_client::Client::new(&info);
    let waiting = client.get_intent(id).await.unwrap();
    assert_eq!(
        (waiting.state, waiting.last_start_error),
        (IntentState::Queued, None),
        "log:\n{}",
        daemon.log_text()
    );

    client
        .set_agent_defaults(AgentDefaults::default())
        .await
        .unwrap();
    let status = daemon.wait_exit(PATIENCE).await.unwrap_or_else(|| {
        panic!(
            "no exit once the intent could start; log:\n{}",
            daemon.log_text()
        )
    });
    assert_eq!(status.code(), Some(0), "log:\n{}", daemon.log_text());
    assert_eq!(stored_state(home, id).await, IntentState::Sent);
}

#[tokio::test]
async fn an_intent_held_only_by_a_limit_keeps_an_idle_daemon_up() {
    let tmp = tempfile::tempdir().unwrap();
    // The plan refuses for another hour: a hold no reading of the machine
    // decides.
    let now = Utc::now();
    let refused = PlanWindow {
        program: AgentProgram::ClaudeCode,
        window: "five_hour".into(),
        status: PlanStatus::Rejected,
        utilization: Some(1.0),
        resets_at: Some(now + TimeDelta::hours(1)),
        seen_at: now,
    };
    let (home, id) = home_with_a_queued_intent(
        tmp.path(),
        json!({"queue_limit": null, "limits": {"hold_on_plan_limit": true}}),
        Some(refused),
    )
    .await;
    let mut daemon = spawn_idle_after_a_second(tmp.path(), &home);
    stays_up_until_every_limit_is_off(&mut daemon, &home, id).await;
}

/// A hold that ends by the clock lets its intent go with nobody asking: the
/// daemon's sampler wakes the queue, which the daemon connects to it once
/// the scheduler has started. The plan's hold ends at its reset time,
/// whatever the machine's numbers. On a machine that is not loaded the
/// daemon is up within the 3 seconds, so its first pass finds the queue
/// held and only a wake can start the intent.
#[tokio::test]
async fn an_intent_held_until_the_plans_reset_starts_by_itself() {
    let tmp = tempfile::tempdir().unwrap();
    let now = Utc::now();
    let refused = PlanWindow {
        program: AgentProgram::ClaudeCode,
        window: "five_hour".into(),
        status: PlanStatus::Rejected,
        utilization: Some(1.0),
        resets_at: Some(now + TimeDelta::seconds(3)),
        seen_at: now,
    };
    let (home, id) = home_with_a_queued_intent(
        tmp.path(),
        json!({"queue_limit": null, "limits": {"hold_on_plan_limit": true}}),
        Some(refused),
    )
    .await;
    // Only the exit is waited for: once the hold ends, a test that also
    // waited for the lockfile would have to see it within the turn and the
    // idle second.
    let mut daemon = spawn_idle_after_a_second(tmp.path(), &home);
    let status = daemon.wait_exit(PATIENCE).await.unwrap_or_else(|| {
        panic!(
            "no exit once the plan's hold ended; log:\n{}",
            daemon.log_text()
        )
    });
    assert_eq!(status.code(), Some(0), "log:\n{}", daemon.log_text());
    assert_eq!(stored_state(&home, id).await, IntentState::Sent);
}

/// The queue's first pass is judged on a sample of the machine that has
/// ended: before one, a memory floor holds nothing, and the intent would
/// start at once.
///
/// The one daemon-process test that depends on the machine: on the real
/// probe giving a memory reading at all (which it does wherever `sysinfo`
/// reads memory, macOS and Linux). A hold that depends on no reading, such
/// as a reached token budget, holds without a sample and so cannot show
/// that the first pass waited for one.
#[tokio::test]
async fn the_first_pass_of_the_queue_waits_for_a_sample_of_the_machine() {
    let tmp = tempfile::tempdir().unwrap();
    // No machine that runs these tests has 1024 GB of memory free: once
    // memory is read, this floor holds.
    let (home, id) = home_with_a_queued_intent(
        tmp.path(),
        json!({"queue_limit": null, "limits": {"memory_min_free_gb": 1024}}),
        None,
    )
    .await;
    let mut daemon = spawn_idle_after_a_second(tmp.path(), &home);
    stays_up_until_every_limit_is_off(&mut daemon, &home, id).await;
}

/// The limits monitor is connected before the queue's first pass: a turn
/// reads it once, at its start, so a turn that pass starts records its
/// usage.
#[tokio::test]
async fn a_turn_the_first_pass_starts_records_its_usage() {
    let tmp = tempfile::tempdir().unwrap();
    let (home, id) =
        home_with_a_queued_intent(tmp.path(), json!({"queue_limit": null}), None).await;
    let mut daemon = spawn_idle_after_a_second(tmp.path(), &home);
    let status = daemon.wait_exit(PATIENCE).await.unwrap_or_else(|| {
        panic!(
            "no exit once the intent's turn ended; log:\n{}",
            daemon.log_text()
        )
    });
    assert_eq!(status.code(), Some(0), "log:\n{}", daemon.log_text());

    let store = Store::open(&Paths { home }.db_path()).await.unwrap();
    assert_eq!(
        store.get_intent(id).await.unwrap().unwrap().state,
        IntentState::Sent
    );
    let rows = store.run_usage_rows().await.unwrap();
    assert_eq!(
        rows.iter()
            .map(|r| (r.kind, r.intent_id))
            .collect::<Vec<_>>(),
        [(RunKind::Turn, Some(id))],
        "log:\n{}",
        daemon.log_text()
    );
}

/// The agents' environment is connected before the queue's first pass, as
/// the limits monitor is: a queued intent that pass starts runs under the
/// sign-in `[agent_env]` assigns, and never on the daemon's own credential.
/// Every other test sends its first message once the daemon is up, so only
/// this one fails when the scheduler starts before the secrets service is
/// connected.
#[cfg(unix)]
#[tokio::test]
async fn the_first_pass_starts_a_queued_intent_under_the_assigned_sign_in() {
    use std::os::unix::fs::PermissionsExt;
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let (home, id) = home_with_a_queued_intent(dir, json!({"queue_limit": null}), None).await;
    let file = home.join("secrets.toml");
    std::fs::write(
        &file,
        "[agent_env]\nCLAUDE_CODE_OAUTH_TOKEN = { env = \"A1_WS_ONE_TOKEN\" }\n",
    )
    .unwrap();
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600)).unwrap();
    let env = sign_in_env(dir, "first-pass");
    assert!(
        env.iter()
            .any(|(name, value)| *name == "ANTHROPIC_API_KEY" && !value.is_empty()),
        "the daemon is started with a credential of its own"
    );
    let no_git = dir.join("no-such-git");
    let mut daemon = Daemon::spawn_in_env(
        dir,
        "first-pass",
        &home,
        &[
            "--idle-timeout-secs",
            "1",
            "--git-bin",
            no_git.to_str().unwrap(),
        ],
        &env,
    );
    let status = daemon.wait_exit(PATIENCE).await.unwrap_or_else(|| {
        panic!(
            "no exit once the intent's turn ended; log:\n{}",
            daemon.log_text()
        )
    });
    assert_eq!(status.code(), Some(0), "log:\n{}", daemon.log_text());

    // One turn ran, the queued intent's: the files are its process's.
    let store = Store::open(&Paths { home: home.clone() }.db_path())
        .await
        .unwrap();
    assert_eq!(
        store.get_intent(id).await.unwrap().unwrap().state,
        IntentState::Sent
    );
    let rows = store.run_usage_rows().await.unwrap();
    assert_eq!(
        rows.iter()
            .map(|r| (r.kind, r.intent_id))
            .collect::<Vec<_>>(),
        [(RunKind::Turn, Some(id))],
        "log:\n{}",
        daemon.log_text()
    );
    let values = std::fs::read_to_string(dir.join("first-pass-values")).unwrap();
    assert_eq!(
        values.trim(),
        "CLAUDE_CODE_OAUTH_TOKEN=fake-one-5ecret",
        "the first pass's agent did not get the assigned sign-in"
    );
    let names = recorded_names(&dir.join("first-pass-names"));
    assert!(
        !names.iter().any(|n| n == "ANTHROPIC_API_KEY"),
        "the daemon's own credential reached the first pass's agent"
    );
}

// ---------------------------------------------------- a sign-in per daemon
//
// Each daemon below runs in an environment the test builds whole: nothing
// of the test process's own environment reaches it, so no sign-in of the
// machine's can, and its agent program is fake-claude.

#[cfg(unix)]
impl Daemon {
    /// Starts `smithagentsd --home <home> --claude-bin <fake-claude> <extra>`
    /// with `env` as its whole environment, and the three switches, logging to
    /// `<dir>/<name>.log`.
    fn spawn_in_env(
        dir: &Path,
        name: &str,
        home: &Path,
        extra: &[&str],
        env: &[(&str, std::ffi::OsString)],
    ) -> Self {
        let log = dir.join(format!("{name}.log"));
        let out = File::create(&log).unwrap();
        let err = out.try_clone().unwrap();
        let child = Command::new(DAEMON)
            .arg("--home")
            .arg(home)
            .args(["--claude-bin", FAKE_CLAUDE])
            .args(extra)
            .env_clear()
            .envs(env.iter().map(|(name, value)| (*name, value)))
            // Cleared above, so cargo's `[env]` does not reach this daemon:
            // the three switches are set here, after the test's own pairs, so
            // no list takes them away. Without them its finder would look up
            // this computer's mise, agent programs and container engine, and
            // its installer would be the published one for a home that exists.
            .env("SMITHAGENTS_NO_PROGRAM_LOOKUP", "1")
            .env("SMITHAGENTS_NO_MISE_INSTALL", "1")
            .env("SMITHAGENTS_NO_ENGINE_LOOKUP", "1")
            .stdin(Stdio::null())
            .stdout(out)
            .stderr(err)
            .spawn()
            .unwrap();
        Daemon { child, log }
    }

    /// Stops the daemon with SIGTERM and waits until it has exited, with 0;
    /// then its log, which is its whole log: the file was made empty for this
    /// daemon alone, its stdout and stderr both go to it and nothing else
    /// writes there, its process has ended, and the file holds this daemon's
    /// first words (it listens, with its own process id) and its last (it
    /// stops for the signal).
    async fn stop_for_its_whole_log(&mut self) -> String {
        let pid = self.pid();
        let sent = Command::new("kill")
            .args(["-TERM", &pid.to_string()])
            .status()
            .unwrap();
        assert!(sent.success());
        let status = self
            .wait_exit(PATIENCE)
            .await
            .unwrap_or_else(|| panic!("the daemon ignored SIGTERM; log:\n{}", self.log_text()));
        assert_eq!(status.code(), Some(0), "log:\n{}", self.log_text());
        let log = self.log_text();
        assert!(
            log.lines()
                .any(|line| line.contains("listening on 127.0.0.1")
                    && line.contains(&format!(" pid={pid} "))),
            "not this daemon's log:\n{log}"
        );
        assert!(
            log.lines()
                .any(|line| line.contains("received SIGTERM, shutting down")),
            "the log stops before the daemon did:\n{log}"
        );
        log
    }
}

/// A home at `<dir>/<name>-home`, readable by its owner alone, whose
/// `secrets.toml` (0600) is `secrets`.
#[cfg(unix)]
fn home_with_secrets(dir: &Path, name: &str, secrets: &str) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let home = dir.join(format!("{name}-home"));
    std::fs::create_dir(&home).unwrap();
    std::fs::set_permissions(&home, std::fs::Permissions::from_mode(0o700)).unwrap();
    let file = home.join("secrets.toml");
    std::fs::write(&file, secrets).unwrap();
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600)).unwrap();
    home
}

/// The whole environment of a daemon of these tests, the same for each but
/// for the files fake-claude writes: `PATH` (the system's own tools, which
/// fake-claude runs), a `HOME` and a `TMPDIR` of the test's own; the made-up
/// tokens of two daemons; one variable of each group of Claude Code's
/// sign-in variables (a provider switch, a credential, the address its
/// requests go to); a plugin's secret; and fake-claude's settings: a turn
/// that says hello, the names of its environment in `<dir>/<name>-names`,
/// and `CLAUDE_CODE_OAUTH_TOKEN`'s value in `<dir>/<name>-values`.
#[cfg(unix)]
fn sign_in_env(dir: &Path, name: &str) -> Vec<(&'static str, std::ffi::OsString)> {
    let user_home = dir.join("user-home");
    let tmpdir = dir.join("tmpdir");
    std::fs::create_dir_all(&user_home).unwrap();
    std::fs::create_dir_all(&tmpdir).unwrap();
    vec![
        ("PATH", "/usr/bin:/bin".into()),
        ("HOME", user_home.into()),
        ("TMPDIR", tmpdir.into()),
        ("A1_WS_ONE_TOKEN", "fake-one-5ecret".into()),
        ("A1_WS_TWO_TOKEN", "fake-two-5ecret".into()),
        ("CLAUDE_CODE_USE_BEDROCK", "1".into()),
        ("ANTHROPIC_API_KEY", "fake-api-5ecret".into()),
        ("ANTHROPIC_BASE_URL", "https://gateway.invalid".into()),
        (
            "SMITHAGENTS_SECRET_A1_WS__TOKEN",
            "fake-plugin-5ecret".into(),
        ),
        ("FAKE_CLAUDE_FIXTURE", HELLO_TURN.into()),
        (
            "FAKE_CLAUDE_ENV_NAMES_FILE",
            dir.join(format!("{name}-names")).into(),
        ),
        ("FAKE_CLAUDE_ENV_VALUES", "CLAUDE_CODE_OAUTH_TOKEN".into()),
        (
            "FAKE_CLAUDE_ENV_VALUES_FILE",
            dir.join(format!("{name}-values")).into(),
        ),
    ]
}

/// In the daemon over `home`: the plain folder `folder`, an agent in it and
/// one message, whose turn ends `Done`.
#[cfg(unix)]
async fn one_turn(daemon: &mut Daemon, home: &Path, folder: &Path) {
    let info = daemon.wait_for_lockfile(home).await;
    let client = smithagents_client::Client::new(&info);
    std::fs::create_dir(folder).unwrap();
    let plain = client
        .add_repo(folder, AddSourceControl::None)
        .await
        .unwrap();
    let agent = client.create_agent(plain.id).await.unwrap();
    client
        .send_message(agent.id, "hello")
        .await
        .unwrap_or_else(|e| panic!("{e}; log:\n{}", daemon.log_text()));
    let ended = turn_ended(&client, daemon, agent.id).await;
    assert_eq!(ended.state, AgentState::Done, "log:\n{}", daemon.log_text());
}

/// The bytes of the database of `home` and of its `-wal` file, by name; a
/// file that is not there is none.
#[cfg(unix)]
fn database_files(home: &Path) -> Vec<(String, Vec<u8>)> {
    let db = Paths { home: home.into() }.db_path();
    let mut wal = db.clone().into_os_string();
    wal.push("-wal");
    [db, PathBuf::from(wal)]
        .into_iter()
        .filter_map(|path| {
            let bytes = std::fs::read(&path).ok()?;
            Some((path.display().to_string(), bytes))
        })
        .collect()
}

/// The names fake-claude recorded in `path`, one per line.
#[cfg(unix)]
fn recorded_names(path: &Path) -> Vec<String> {
    std::fs::read_to_string(path)
        .unwrap_or_else(|e| panic!("{}: {e}", path.display()))
        .lines()
        .map(str::to_owned)
        .collect()
}

// Review Focus 1, the owner's case: two daemons on one computer, each
// started with the same environment, which holds a provider switch, a
// credential and a gateway's address of Claude Code's; each daemon's
// `[agent_env]` gives `CLAUDE_CODE_OAUTH_TOKEN` from a variable of its own.
// Each agent's process holds its own daemon's token and none of the
// three. A daemon whose `[agent_env]` names no sign-in variable gives its
// agents the three as before; one that names them beside the token, each a
// pointer to the daemon's own variable, gives them again. Nothing a daemon
// logged or kept holds a value.
#[cfg(unix)]
#[tokio::test]
async fn each_daemons_agents_run_under_its_own_assigned_sign_in() {
    const GROUPS: [&str; 3] = [
        "CLAUDE_CODE_USE_BEDROCK",
        "ANTHROPIC_API_KEY",
        "ANTHROPIC_BASE_URL",
    ];
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let no_git = dir.join("no-such-git");
    let token = |var: &str| format!("CLAUDE_CODE_OAUTH_TOKEN = {{ env = \"{var}\" }}\n");
    let named_again: String = GROUPS
        .iter()
        .map(|name| format!("{name} = {{ env = \"{name}\" }}\n"))
        .collect();
    let sign_ins = [
        ("one", format!("[agent_env]\n{}", token("A1_WS_ONE_TOKEN"))),
        ("two", format!("[agent_env]\n{}", token("A1_WS_TWO_TOKEN"))),
        (
            "three",
            "[agent_env]\nGH_TOKEN = { env = \"A1_WS_ONE_TOKEN\" }\n".to_owned(),
        ),
        (
            "four",
            format!("[agent_env]\n{}{named_again}", token("A1_WS_TWO_TOKEN")),
        ),
    ];
    let mut daemons = Vec::new();
    for (name, secrets) in &sign_ins {
        let home = home_with_secrets(dir, name, secrets);
        let daemon = Daemon::spawn_in_env(
            dir,
            name,
            &home,
            &["--git-bin", no_git.to_str().unwrap()],
            &sign_in_env(dir, name),
        );
        daemons.push((*name, home, daemon));
    }
    for (name, home, daemon) in &mut daemons {
        one_turn(daemon, home, &dir.join(format!("{name}-folder"))).await;
    }

    let read = |file: &str| {
        std::fs::read_to_string(dir.join(file)).unwrap_or_else(|e| panic!("{file}: {e}"))
    };
    let names = |name: &str| recorded_names(&dir.join(format!("{name}-names")));
    assert_eq!(
        read("one-values").trim(),
        "CLAUDE_CODE_OAUTH_TOKEN=fake-one-5ecret"
    );
    assert_eq!(
        read("two-values").trim(),
        "CLAUDE_CODE_OAUTH_TOKEN=fake-two-5ecret"
    );
    for name in ["one", "two"] {
        let names = names(name);
        for gone in GROUPS {
            assert!(
                !names.iter().any(|n| n == gone),
                "absent when a sign-in is assigned: {gone} ({name})"
            );
        }
    }
    let names_three = names("three");
    for kept in GROUPS {
        assert!(
            names_three.iter().any(|n| n == kept),
            "inherited when no sign-in is assigned: {kept}"
        );
    }
    assert!(
        names_three.iter().any(|n| n == "GH_TOKEN"),
        "{names_three:?}"
    );
    assert_eq!(
        read("three-values"),
        "",
        "no token assigned, none inherited"
    );
    let names_four = names("four");
    for named in GROUPS {
        assert!(
            names_four.iter().any(|n| n == named),
            "named beside an assigned sign-in: {named}"
        );
    }
    assert_eq!(
        read("four-values").trim(),
        "CLAUDE_CODE_OAUTH_TOKEN=fake-two-5ecret"
    );
    for (name, _, _) in &daemons {
        let names = names(name);
        assert!(
            names.iter().any(|n| n == "FAKE_CLAUDE_FIXTURE"),
            "the daemon's own environment is inherited ({name})"
        );
        assert!(
            !names.iter().any(|n| n.starts_with("SMITHAGENTS_SECRET_")),
            "{name}: {names:?}"
        );
    }

    // What each daemon kept, while it runs and once it has stopped, and its
    // whole log hold no value; the log names no variable of `secrets.toml`
    // either.
    for (name, home, daemon) in &mut daemons {
        let running = database_files(home);
        assert_eq!(running.len(), 2, "{name}: the database and its -wal file");
        let log = daemon.stop_for_its_whole_log().await;
        for held in ["5ecret", "A1_WS_", "CLAUDE_CODE_OAUTH_TOKEN", "GH_TOKEN"] {
            assert!(
                !log.contains(held),
                "{name}: {held:?} is in the log:\n{log}"
            );
        }
        for (file, bytes) in running.iter().chain(&database_files(home)) {
            assert!(
                !bytes.windows(b"5ecret".len()).any(|w| w == b"5ecret"),
                "{name}: {file}"
            );
        }
    }
}

// A sign-in a daemon's `[agent_env]` gives its agents that does not resolve
// refuses the message: the agent is never started on the daemon's own
// sign-in instead.
#[cfg(unix)]
#[tokio::test]
async fn a_message_is_refused_by_a_real_daemon_while_its_sign_in_does_not_resolve() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let home = home_with_secrets(
        dir,
        "unset",
        "[agent_env]\nCLAUDE_CODE_OAUTH_TOKEN = { env = \"A1_WS_UNSET_TOKEN\" }\n",
    );
    let env = sign_in_env(dir, "unset");
    assert!(env.iter().all(|(name, _)| *name != "A1_WS_UNSET_TOKEN"));
    let no_git = dir.join("no-such-git");
    let mut daemon = Daemon::spawn_in_env(
        dir,
        "unset",
        &home,
        &["--git-bin", no_git.to_str().unwrap()],
        &env,
    );
    let info = daemon.wait_for_lockfile(&home).await;
    let client = smithagents_client::Client::new(&info);
    let folder = dir.join("unset-folder");
    std::fs::create_dir(&folder).unwrap();
    let plain = client
        .add_repo(&folder, AddSourceControl::None)
        .await
        .unwrap();
    let agent = client.create_agent(plain.id).await.unwrap();

    match client.send_message(agent.id, "hello").await {
        Err(ClientError::Api {
            status,
            code,
            message,
        }) => assert_eq!(
            (status, code.as_str(), message.as_str()),
            (
                409,
                "agent_env_unresolved",
                "the agent's environment could not be put together: CLAUDE_CODE_OAUTH_TOKEN \
                 (the variable A1_WS_UNSET_TOKEN is not set). See Settings, Secrets."
            )
        ),
        other => panic!("expected a refusal, got {other:?}"),
    }
    assert!(client.messages(agent.id, 0).await.unwrap().is_empty());
    assert!(
        !dir.join("unset-names").exists(),
        "fake-claude ran; log:\n{}",
        daemon.log_text()
    );
    let log = daemon.stop_for_its_whole_log().await;
    assert!(
        log.contains("the agent's environment could not be put together"),
        "{log}"
    );
    for held in ["A1_WS_UNSET_TOKEN", "CLAUDE_CODE_OAUTH_TOKEN", "5ecret"] {
        assert!(!log.contains(held), "{held:?} is in the log:\n{log}");
    }
}

#[tokio::test]
async fn the_program_flags_give_the_agent_providers_their_files() {
    use std::os::unix::fs::PermissionsExt;
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let bin = tmp.path().join("bin");
    std::fs::create_dir(&bin).unwrap();
    // A stand-in for claude: `--version` prints an older version without ambient env.
    let claude = bin.join("claude-stand-in");
    std::fs::write(&claude, "#!/bin/sh\necho '2.1.330 (Claude Code)'\n").unwrap();
    std::fs::set_permissions(&claude, std::fs::Permissions::from_mode(0o755)).unwrap();
    // A stand-in for agy: `--version` writes the one variable its binding sets.
    let agy = bin.join("agy-stand-in");
    std::fs::write(&agy, "#!/bin/sh\nprintf '%s\\n' \"${AGY_CLI_DISABLE_AUTO_UPDATE-unset}\" > \"$(dirname \"$0\")/agy.seen\"\necho 1.5.18\n").unwrap();
    std::fs::set_permissions(&agy, std::fs::Permissions::from_mode(0o755)).unwrap();
    let no_codex = tmp.path().join("no-codex");
    let log_path = tmp.path().join("daemon.log");
    let out = File::create(&log_path).unwrap();
    let err = out.try_clone().unwrap();
    let mut cmd = Command::new(DAEMON);
    cmd.arg("--home")
        .arg(&home)
        .args([
            "--claude-bin",
            claude.to_str().unwrap(),
            "--agy-bin",
            agy.to_str().unwrap(),
            "--codex-bin",
            no_codex.to_str().unwrap(),
        ])
        .stdin(Stdio::null())
        .stdout(out)
        .stderr(err)
        .env_remove("SMITHAGENTS_HOME")
        // The daemon starts without it, so what the stand-in sees is the
        // manifest's, never the shell's that runs the tests.
        .env_remove("AGY_CLI_DISABLE_AUTO_UPDATE");
    let mut daemon = Daemon {
        child: cmd.spawn().unwrap(),
        log: log_path,
    };
    let client = smithagents_client::Client::new(&daemon.wait_for_lockfile(&home).await);
    let reason = |p: &PluginStatus| match &p.state {
        PluginState::NeedsSetup { commands, .. } => commands[0].reason.clone(),
        other => format!("{other:?}"),
    };
    // --claude-bin is `claude-stand-in`, saying a version older than the minimum.
    assert_eq!(
        reason(&client.plugin("claude-code").await.unwrap()),
        "older than the required version 2.1.331"
    );
    assert_eq!(
        client.plugin("agy").await.unwrap().state,
        PluginState::Ready
    );
    assert_eq!(
        std::fs::read_to_string(bin.join("agy.seen")).unwrap(),
        "true\n"
    );
    assert_eq!(
        reason(&client.plugin("codex").await.unwrap()),
        "not installed"
    );
    // Each of the three has an install.mise, so each install is refused for
    // the flag that gives its file.
    for (id, command, flag) in [
        ("claude-code", "claude", "--claude-bin"),
        ("agy", "agy", "--agy-bin"),
        ("codex", "codex", "--codex-bin"),
    ] {
        match client.install_plugin_command(id, command).await {
            Err(ClientError::Api {
                status: 409,
                code,
                message,
            }) => {
                assert_eq!(code, "command_overridden");
                assert_eq!(message, format!("this daemon was started with {flag}, so it runs that file; an install would not change what runs"));
            }
            other => panic!("{other:?}"),
        }
    }
    let log = daemon.log_text();
    assert!(
        !log.contains("claude-stand-in")
            && !log.contains("agy-stand-in")
            && !log.contains("no-codex"),
        "{log}"
    );
    assert!(daemon.exited().is_none());
}

// Under the guard, a daemon given no `--claude-bin` runs no `claude` for an
// agent's turn: the turn fails with a sentence that says why, and the
// daemon said so when it started. A stand-in named `claude`, first on the
// daemon's `PATH` (then only `/usr/bin` and `/bin`), only writes a marker:
// were the guard broken, it would run there, never this computer's own
// program.
#[tokio::test]
async fn under_the_guard_a_daemon_given_no_claude_bin_runs_no_claude_for_a_turn() {
    use smithagents_server::plugins::NO_PROGRAM_LOOKUP;
    use std::os::unix::fs::PermissionsExt;

    assert_eq!(
        std::env::var_os(NO_PROGRAM_LOOKUP).as_deref(),
        Some(OsStr::new("1")),
        "{NO_PROGRAM_LOOKUP} is 1 in every program cargo runs here \
         (.cargo/config.toml): run the tests through cargo"
    );
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let bin = tmp.path().join("bin");
    std::fs::create_dir(&bin).unwrap();
    let marker = tmp.path().join("claude.ran");
    let marker_text = marker.to_str().unwrap();
    assert!(
        !marker_text.contains('\''),
        "a path with a quote: {marker_text}"
    );
    let claude = bin.join("claude");
    std::fs::write(&claude, format!("#!/bin/sh\n: > '{marker_text}'\n")).unwrap();
    std::fs::set_permissions(&claude, std::fs::Permissions::from_mode(0o755)).unwrap();
    let path =
        std::env::join_paths([bin.as_path(), Path::new("/usr/bin"), Path::new("/bin")]).unwrap();
    // Started as `Daemon::spawn` starts one, but without `--claude-bin`.
    let log = tmp.path().join("daemon.log");
    let out = File::create(&log).unwrap();
    let err = out.try_clone().unwrap();
    let mut cmd = Command::new(DAEMON);
    cmd.arg("--home")
        .arg(&home)
        .stdin(Stdio::null())
        .stdout(out)
        .stderr(err)
        .env_remove("SMITHAGENTS_HOME")
        .env(NO_PROGRAM_LOOKUP, "1")
        .env("SMITHAGENTS_NO_ENGINE_LOOKUP", "1")
        .env("PATH", &path);
    let mut daemon = Daemon {
        child: cmd.spawn().unwrap(),
        log,
    };
    let info = daemon.wait_for_lockfile(&home).await;
    let client = smithagents_client::Client::new(&info);

    let folder = tmp.path().join("folder");
    std::fs::create_dir(&folder).unwrap();
    let plain = client
        .add_repo(&folder, AddSourceControl::None)
        .await
        .unwrap();
    // Under the guard with no --claude-bin nothing is made, and nothing
    // runs: New agent says why, with the program's own sentence.
    match client.create_agent(plain.id).await {
        Err(ClientError::Api {
            status,
            code,
            message,
        }) => {
            assert_eq!((status, code.as_str()), (409, "program_unavailable"));
            assert_eq!(
                message,
                "Claude Code does not run here: this daemon was started with \
                 SMITHAGENTS_NO_PROGRAM_LOOKUP=1 and no --claude-bin (the repository sets that \
                 variable for everything cargo runs). Start it with \
                 SMITHAGENTS_NO_PROGRAM_LOOKUP=0 to run Claude Code."
            );
        }
        other => panic!("New agent under the guard: {other:?}"),
    }
    assert!(client.list_agents(true).await.unwrap().is_empty());
    assert!(
        !marker.exists(),
        "the stand-in named claude ran; log:\n{}",
        daemon.log_text()
    );
    let log = daemon.log_text();
    assert!(
        !log.contains("does not run here"),
        "the sentence is never logged:\n{log}"
    );
    let said: Vec<&str> = log
        .lines()
        .filter(|line| line.contains("SMITHAGENTS_NO_PROGRAM_LOOKUP"))
        .collect();
    assert_eq!(said.len(), 1, "once, at the start:\n{log}");
    assert!(
        said[0].contains(
            "INFO smithagentsd: SMITHAGENTS_NO_PROGRAM_LOOKUP is 1: claude, agy and codex are \
             found only where --claude-bin, --agy-bin and --codex-bin give them, and with no \
             --claude-bin agents do not run"
        ),
        "{log}"
    );
    assert!(daemon.exited().is_none(), "log:\n{log}");
}

#[tokio::test]
async fn a_guarded_daemon_without_a_claude_flag_checks_nothing_and_still_exits_idle() {
    use smithagents_core::sign_ins::SignInState;
    use smithagents_server::plugins::NO_PROGRAM_LOOKUP;
    // Built as `under_the_guard_a_daemon_given_no_claude_bin_runs_no_claude_for_a_turn`
    // builds its daemon: the guard asserted and set on the child, and a
    // marker `claude` first on a short PATH, so even a broken guard runs a
    // stand-in and never this machine's claude.
    assert_eq!(
        std::env::var_os(NO_PROGRAM_LOOKUP).as_deref(),
        Some(OsStr::new("1")),
        "{NO_PROGRAM_LOOKUP} is 1 in every program cargo runs here \
         (.cargo/config.toml): run the tests through cargo"
    );
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let bin = tmp.path().join("bin");
    std::fs::create_dir(&bin).unwrap();
    let marker = tmp.path().join("claude.ran");
    let marker_text = marker.to_str().unwrap();
    assert!(
        !marker_text.contains('\''),
        "a path with a quote: {marker_text}"
    );
    // Written guarded (it ends at once when run to warm it up) and still
    // trips: it runs normally outside the warm-up.
    smithagents_test_support::shell_script(&bin.join("claude"), &format!(": > '{marker_text}'"));
    let path =
        std::env::join_paths([bin.as_path(), Path::new("/usr/bin"), Path::new("/bin")]).unwrap();
    let log = tmp.path().join("daemon.log");
    let out = File::create(&log).unwrap();
    // Not `Daemon::spawn`, which always gives --claude-bin; its Drop still
    // checks the tripwire.
    let mut daemon = Daemon {
        child: Command::new(DAEMON)
            .arg("--home")
            .arg(&home)
            .args(smithagents_test_support::no_agy_or_codex(tmp.path()))
            .args(["--idle-timeout-secs", "3"])
            .env_remove("SMITHAGENTS_HOME")
            .env(NO_PROGRAM_LOOKUP, "1")
            .env("SMITHAGENTS_NO_ENGINE_LOOKUP", "1")
            .env("PATH", &path)
            .stdin(Stdio::null())
            .stdout(out.try_clone().unwrap())
            .stderr(out)
            .spawn()
            .unwrap(),
        log: log.clone(),
    };
    let info = daemon.wait_for_lockfile(&home).await;
    let client = smithagents_client::Client::new(&info);
    let deadline = Instant::now() + PATIENCE;
    let claude = loop {
        let row = client
            .sign_ins()
            .await
            .unwrap()
            .sign_ins
            .into_iter()
            .find(|r| r.id == "agents:claude_code")
            .unwrap();
        if row.state != SignInState::Unchecked {
            break row;
        }
        assert!(
            Instant::now() < deadline,
            "never checked; log:\n{}",
            daemon.log_text()
        );
        tokio::time::sleep(POLL).await;
    };
    assert_eq!(claude.state, SignInState::Unknown);
    assert!(
        claude.message.as_deref().unwrap().starts_with(
            "Claude Code does not run here: this daemon was started with \
             SMITHAGENTS_NO_PROGRAM_LOOKUP=1 and no --claude-bin"
        ),
        "{:?}",
        claude.message
    );
    let status = daemon
        .wait_exit(PATIENCE)
        .await
        .unwrap_or_else(|| panic!("the daemon kept running; log:\n{}", daemon.log_text()));
    assert_eq!(status.code(), Some(0), "log:\n{}", daemon.log_text());
    // The marker is the check: a `claude` that ran would have written it.
    assert!(!marker.exists(), "a claude ran under the guard");
    // The Drop of `daemon` runs `no_program_looked_up(&log)`.
}

#[test]
fn every_test_has_installing_mise_taken_away() {
    assert_eq!(
        std::env::var_os("SMITHAGENTS_NO_MISE_INSTALL").as_deref(),
        Some(OsStr::new("1")),
        "`.cargo/config.toml`'s [env] sets SMITHAGENTS_NO_MISE_INSTALL to 1 for every test, so \
         no daemon a test starts can install mise into this computer's home"
    );
}

// Every program a test starts inherits cargo's `[env]`, the three switches
// among them (SMITHAGENTS_NO_PROGRAM_LOOKUP, SMITHAGENTS_NO_MISE_INSTALL and
// SMITHAGENTS_NO_ENGINE_LOOKUP), unless its environment is cleared. Each file
// that clears one is named here with, in a word, how the three switches still
// reach a daemon it starts, so that the next one is not missed.
#[test]
fn every_cleared_environment_keeps_both_switches() {
    const KEPT: [(&str, &str); 5] = [
        (
            "crates/smithagentsd/tests/daemon_process.rs",
            "spawn_in_env sets them",
        ),
        (
            "crates/server/src/child_env.rs",
            "an agent's process or the container engine's, no daemon",
        ),
        (
            "crates/plugin-host/src/secrets.rs",
            "a plugin's command, no daemon",
        ),
        (
            "crates/client/tests/remote_scripts.rs",
            "the login shell of its fake machine, no daemon of the build",
        ),
        (
            "tools/fake-ssh/src/main.rs",
            "the fake remote's wrapper exports them",
        ),
    ];
    fn rust_files(dir: &Path, into: &mut Vec<PathBuf>) {
        let entries = match std::fs::read_dir(dir) {
            Ok(entries) => entries,
            // A member without `src` or `tests`: only a folder that is not
            // there is skipped.
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return,
            Err(e) => panic!("{} could not be read: {e}", dir.display()),
        };
        for entry in entries {
            let path = entry.unwrap().path();
            if path.is_dir() {
                rust_files(&path, into);
            } else if path.extension().is_some_and(|e| e == "rs") {
                into.push(path);
            }
        }
    }
    let root = std::fs::canonicalize(Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")).unwrap();
    let mut files = Vec::new();
    for (group, parts) in [
        ("crates", &["src", "tests"][..]),
        ("tools", &["src", "tests"][..]),
        ("plugins", &["src", "tests"][..]),
    ] {
        for member in std::fs::read_dir(root.join(group)).unwrap() {
            let member = member.unwrap().path();
            for part in parts {
                rust_files(&member.join(part), &mut files);
            }
        }
    }
    assert!(
        files.len() > 100,
        "the sources were not found under {}",
        root.display()
    );
    let mut unlisted: Vec<String> = files
        .iter()
        .filter(|file| {
            std::fs::read_to_string(file)
                .unwrap()
                .contains(concat!("env_clear", "("))
        })
        .map(|file| {
            file.strip_prefix(&root)
                .unwrap()
                .to_string_lossy()
                .into_owned()
        })
        .filter(|file| !KEPT.iter().any(|(kept, _)| kept == file))
        .collect();
    unlisted.sort();
    assert!(
        unlisted.is_empty(),
        "these files clear an environment, so cargo's [env] does not reach what they start: \
         give a daemon they start the three switches, then name each here with how: {unlisted:?}"
    );
    // A listed file that clears no environment any more (or is gone) is a
    // stale entry: its note would exempt the next file of that name.
    let stale: Vec<&str> = KEPT
        .iter()
        .map(|(kept, _)| *kept)
        .filter(|kept| match std::fs::read_to_string(root.join(kept)) {
            Ok(text) => !text.contains(concat!("env_clear", "(")),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => true,
            Err(e) => panic!("{kept} could not be read: {e}"),
        })
        .collect();
    assert!(
        stale.is_empty(),
        "these listed files no longer clear an environment: take them off the list: {stale:?}"
    );
}

// Under the switch a daemon never installs mise and never looks this
// computer's own mise up: an install of the feedback plugin's `gh` (its
// manifest's mise spec is `gh`, and no flag gives its file) answers
// `mise_missing`, saying why. A stand-in named `mise`, first on the daemon's `PATH`
// (then only `/usr/bin` and `/bin`), only writes a marker: were the look-up
// not taken away, it would run there, never this computer's own mise. The
// daemon's `HOME` is a folder that is not there: were installing not taken
// away, the install would stop at the home, before any request or write.
#[tokio::test]
async fn under_the_switch_an_install_runs_no_mise_and_installs_none() {
    use smithagents_core::plugin::MISE_INSTALL_STARTED;
    use std::os::unix::fs::PermissionsExt;

    assert_eq!(
        std::env::var_os("SMITHAGENTS_NO_MISE_INSTALL").as_deref(),
        Some(OsStr::new("1")),
        "SMITHAGENTS_NO_MISE_INSTALL is 1 in every program cargo runs here \
         (.cargo/config.toml): run the tests through cargo"
    );
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let bin = tmp.path().join("bin");
    std::fs::create_dir(&bin).unwrap();
    // Whatever the umask: a folder others could write would fail the trust rule.
    std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
    let marker = tmp.path().join("mise.ran");
    let marker_text = marker.to_str().unwrap();
    assert!(
        !marker_text.contains('\''),
        "a path with a quote: {marker_text}"
    );
    let mise = bin.join("mise");
    std::fs::write(&mise, format!("#!/bin/sh\n: > '{marker_text}'\n")).unwrap();
    std::fs::set_permissions(&mise, std::fs::Permissions::from_mode(0o755)).unwrap();
    // The daemon's look-up keeps it (its folder and file pass the trust
    // rule), so it, not a mise further down the daemon's search path, is the
    // one found should the look-up not be taken away.
    assert_eq!(
        smithagents_plugin_host::CommandFinder::new(vec![bin.clone()]).find("mise"),
        Some(mise.clone())
    );
    let path =
        std::env::join_paths([bin.as_path(), Path::new("/usr/bin"), Path::new("/bin")]).unwrap();
    let no_home = tmp.path().join("no-user-home");
    let (no_agy, no_codex) = (tmp.path().join("no-agy"), tmp.path().join("no-codex"));
    let mut daemon = Daemon::spawn_with_env(
        tmp.path(),
        "daemon",
        &home,
        &[
            "--agy-bin",
            no_agy.to_str().unwrap(),
            "--codex-bin",
            no_codex.to_str().unwrap(),
        ],
        None,
        &[
            ("SMITHAGENTS_NO_MISE_INSTALL", Some(OsStr::new("1"))),
            ("PATH", Some(path.as_os_str())),
            ("HOME", Some(no_home.as_os_str())),
        ],
    );
    let client = smithagents_client::Client::new(&daemon.wait_for_lockfile(&home).await);

    match client.install_plugin_command("feedback", "gh").await {
        Err(ClientError::Api {
            status: 409,
            code,
            message,
        }) => {
            assert_eq!(code, "mise_missing");
            assert_eq!(
                message,
                "mise is not looked up or installed here: this daemon was started with \
                 SMITHAGENTS_NO_MISE_INSTALL=1 (the repository sets that variable for everything \
                 cargo runs). Start it with SMITHAGENTS_NO_MISE_INSTALL=0 to install mise."
            );
        }
        other => panic!(
            "{other:?}; the stand-in named mise ran: {}; log:\n{}",
            marker.exists(),
            daemon.log_text()
        ),
    }
    let log = daemon.log_text();
    assert!(!marker.exists(), "the stand-in named mise ran; log:\n{log}");
    assert!(!log.contains(MISE_INSTALL_STARTED), "{log}");
    let said: Vec<&str> = log
        .lines()
        .filter(|line| line.contains("SMITHAGENTS_NO_MISE_INSTALL is 1"))
        .collect();
    assert_eq!(said.len(), 1, "once, at the start:\n{log}");
    assert!(
        said[0].contains(
            "INFO smithagentsd: SMITHAGENTS_NO_MISE_INSTALL is 1: mise is neither looked up nor \
             installed"
        ),
        "{log}"
    );
    assert!(!no_home.exists(), "nothing was written for a home");
    assert!(daemon.exited().is_none(), "log:\n{log}");
}

/// A turn that hits the plan's limit, for `FAKE_CLAUDE_FIXTURE`. Its
/// `resetsAt` is long past for any reading the tests make, so the program's
/// hold is the first back-off.
const RATE_LIMITED_TURN: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../server/tests/fixtures/claude_stream_rate_limited.jsonl"
);

/// Claude Code's hold, read through `client` until it has one, within
/// `PATIENCE`.
#[cfg(unix)]
async fn claude_hold(
    client: &smithagents_client::Client,
) -> Result<smithagents_core::program::ProgramHold, String> {
    let deadline = Instant::now() + PATIENCE;
    loop {
        let status = client.programs().await.map_err(|e| e.to_string())?;
        if let Some(hold) = status.programs[0].hold.clone() {
            return Ok(hold);
        }
        if Instant::now() >= deadline {
            return Err("Claude Code was never held".to_owned());
        }
        tokio::time::sleep(POLL).await;
    }
}

/// What a message to an agent of a held program is answered with: its status
/// and code.
#[cfg(unix)]
async fn refused_message(
    client: &smithagents_client::Client,
    agent: AgentId,
) -> Result<(u16, String), String> {
    match client.send_message(agent, "hello again").await {
        Err(ClientError::Api { status, code, .. }) => Ok((status, code)),
        other => Err(format!("a message was not refused: {other:?}")),
    }
}

#[cfg(unix)]
#[tokio::test]
async fn a_programs_hold_comes_back_after_a_restart_of_a_real_daemon() {
    use smithagents_core::program::HoldReason;
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let no_git = tmp.path().join("no-such-git");
    let flags = ["--git-bin", no_git.to_str().unwrap()];
    // Only `Some` values: a `None` would remove a guard variable the daemon
    // inherits from cargo, and let it look agy and Codex up on this machine.
    let env = [("FAKE_CLAUDE_FIXTURE", Some(OsStr::new(RATE_LIMITED_TURN)))];
    let mut first = Daemon::spawn_with_env(tmp.path(), "first", &home, &flags, None, &env);
    let info = first.wait_for_lockfile(&home).await;
    let client = smithagents_client::Client::new(&info);
    let folder = tmp.path().join("folder");
    std::fs::create_dir(&folder).unwrap();
    let repo = client
        .add_repo(&folder, AddSourceControl::None)
        .await
        .unwrap();
    let agent = client.create_agent(repo.id).await.unwrap();

    // The turn hits the plan's limit: Claude Code is held for the first
    // back-off, since the reset the fixture names is not one to believe.
    client.send_message(agent.id, "hello").await.unwrap();
    let ended = turn_ended(&client, &first, agent.id).await;
    assert_eq!(ended.state, AgentState::Dead, "log:\n{}", first.log_text());
    let held = claude_hold(&client)
        .await
        .unwrap_or_else(|e| panic!("{e}; log:\n{}", first.log_text()));
    assert_eq!(held.reason, HoldReason::Limit);
    assert!(!held.probing);
    assert_eq!(held.until, Some(held.since + TimeDelta::minutes(15)));

    // The daemon is stopped by its own handle and started again on the
    // same home: the hold is the same, and still refuses a message.
    first.stop_for_its_whole_log().await;
    let mut second = Daemon::spawn_with_env(tmp.path(), "second", &home, &flags, None, &env);
    let info = second.wait_for_lockfile(&home).await;
    let client = smithagents_client::Client::new(&info);
    let again = claude_hold(&client)
        .await
        .unwrap_or_else(|e| panic!("{e}; log:\n{}", second.log_text()));
    assert_eq!(again, held, "log:\n{}", second.log_text());
    assert_eq!(
        refused_message(&client, agent.id)
            .await
            .unwrap_or_else(|e| panic!("{e}; log:\n{}", second.log_text())),
        (409, "program_held".to_owned())
    );

    // Try again ends the wait at once: the program probes.
    let status = client
        .try_again(AgentProgram::ClaudeCode)
        .await
        .unwrap_or_else(|e| panic!("{e}; log:\n{}", second.log_text()));
    let probing = status.programs[0].hold.clone();
    assert!(
        probing.is_some_and(|hold| hold.reason == HoldReason::Limit && hold.probing),
        "log:\n{}",
        second.log_text()
    );
}

/// A queued intent that a program's timed hold keeps waiting keeps an idle
/// daemon up, as a plan's hold does; once the hold's wait is ended the
/// intent starts, its turn ends and the daemon exits as idle. The hold is
/// kept in the database before the daemon starts, so no turn is needed to
/// make it.
#[tokio::test]
async fn an_intent_a_timed_program_hold_keeps_waiting_keeps_an_idle_daemon_up() {
    use smithagents_core::program::HoldReason;
    use smithagents_server::program_hold::HoldRecord;
    let tmp = tempfile::tempdir().unwrap_or_else(|e| panic!("makes a folder: {e}"));
    let (home, id) =
        home_with_a_queued_intent(tmp.path(), json!({"queue_limit": null}), None).await;
    let now = Utc::now();
    let held = HoldRecord {
        reason: HoldReason::Failing,
        since: now,
        until: Some(now + TimeDelta::hours(1)),
        backoff_mins: 15,
        probing: false,
        under: None,
    };
    let store = Store::open(&Paths { home: home.clone() }.db_path())
        .await
        .unwrap_or_else(|e| panic!("opens the database: {e}"));
    store
        .save_program_hold(AgentProgram::ClaudeCode, &held)
        .await
        .unwrap_or_else(|e| panic!("keeps the hold: {e}"));
    drop(store);

    let mut daemon = spawn_idle_after_a_second(tmp.path(), &home);
    let info = daemon.wait_for_lockfile(&home).await;
    tokio::time::sleep(Duration::from_secs(4)).await;
    assert!(
        daemon.exited().is_none(),
        "exited while a timed hold kept an intent waiting; log:\n{}",
        daemon.log_text()
    );
    let client = smithagents_client::Client::new(&info);
    let waiting = client
        .get_intent(id)
        .await
        .unwrap_or_else(|e| panic!("reads the intent: {e}"));
    assert_eq!(
        (waiting.state, waiting.last_start_error),
        (IntentState::Queued, None),
        "log:\n{}",
        daemon.log_text()
    );

    let again = client.try_again(AgentProgram::ClaudeCode).await;
    again.unwrap_or_else(|e| panic!("Try again: {e}; log:\n{}", daemon.log_text()));
    let status = daemon.wait_exit(PATIENCE).await.unwrap_or_else(|| {
        panic!(
            "no exit once the hold's wait ended; log:\n{}",
            daemon.log_text()
        )
    });
    assert_eq!(status.code(), Some(0), "log:\n{}", daemon.log_text());
    assert_eq!(stored_state(&home, id).await, IntentState::Sent);
}

/// What a shell adds to the variables it was given.
const SHELL_S_OWN: [&str; 4] = ["OLDPWD", "PWD", "SHLVL", "_"];

/// The agent defaults with `container` the default isolation, through the
/// client as the app saves them.
async fn want_containers(client: &smithagents_client::Client) {
    let mut defaults = client
        .agent_defaults()
        .await
        .unwrap_or_else(|e| panic!("defaults: {e}"));
    defaults.isolation.default = smithagents_core::agent::Isolation::Container;
    client
        .set_agent_defaults(defaults)
        .await
        .unwrap_or_else(|e| panic!("save: {e}"));
}

// Under the engine guard a daemon given no `--docker-bin` runs no `docker`
// from its `PATH`: a canary named docker, first on the daemon's `PATH`, is
// never run (its run would leave the marker).
#[tokio::test]
async fn under_the_engine_guard_a_daemon_runs_no_docker_from_its_path() {
    use smithagents_core::program::EngineState;
    use smithagents_server::engine::{check::GUARDED, NO_ENGINE_LOOKUP};
    use std::os::unix::fs::PermissionsExt;

    assert_eq!(
        std::env::var_os(NO_ENGINE_LOOKUP).as_deref(),
        Some(OsStr::new("1")),
        "{NO_ENGINE_LOOKUP} is 1 in every program cargo runs here \
         (.cargo/config.toml): run the tests through cargo"
    );
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let bin = tmp.path().join("bin");
    std::fs::create_dir(&bin).unwrap();
    let marker = tmp.path().join("docker.ran");
    let marker_text = marker.to_str().unwrap();
    assert!(
        !marker_text.contains('\''),
        "a path with a quote: {marker_text}"
    );
    let docker = bin.join("docker");
    std::fs::write(
        &docker,
        format!("#!/bin/sh\n[ -z \"$STAND_IN_WARM_UP\" ] || exit 0\n: > '{marker_text}'\n"),
    )
    .unwrap();
    std::fs::set_permissions(&docker, std::fs::Permissions::from_mode(0o755)).unwrap();
    let path =
        std::env::join_paths([bin.as_path(), Path::new("/usr/bin"), Path::new("/bin")]).unwrap();
    let mut daemon = Daemon::spawn_with_env(
        tmp.path(),
        "engine-guard",
        &home,
        &[],
        None,
        &[("PATH", Some(path.as_os_str()))],
    );
    let info = daemon.wait_for_lockfile(&home).await;
    let client = smithagents_client::Client::new(&info);
    assert_eq!(
        client
            .check_programs()
            .await
            .unwrap()
            .container_engine
            .state,
        EngineState::Unknown,
        "nothing wants the engine yet"
    );
    want_containers(&client).await;
    assert_eq!(
        client.programs().await.unwrap().container_engine.state,
        EngineState::Unknown,
        "a read runs nothing"
    );
    let checked = client.check_programs().await.unwrap().container_engine;
    assert_eq!(
        (
            checked.state,
            checked.sentence.as_deref(),
            checked.path,
            checked.version
        ),
        (EngineState::Guarded, Some(GUARDED), None, None)
    );
    assert!(
        !marker.exists(),
        "the guard let the daemon run a docker from its PATH"
    );
    let log = daemon.log_text();
    let notices: Vec<&str> = log
        .lines()
        .filter(|l| l.contains("SMITHAGENTS_NO_ENGINE_LOOKUP is 1"))
        .collect();
    assert_eq!(notices.len(), 1, "{log}");
    assert!(
        !notices[0].contains(tmp.path().to_str().unwrap()),
        "{}",
        notices[0]
    );
}

#[tokio::test]
async fn a_daemon_with_no_container_agent_never_runs_the_engine() {
    use smithagents_core::program::EngineState;
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let fake = smithagents_test_support::FakeDocker::new(&tmp.path().join("engine"));
    let file = fake.file().to_str().unwrap().to_owned();
    let mut daemon = Daemon::spawn(
        tmp.path(),
        "no-engine",
        &home,
        &["--docker-bin", &file],
        None,
    );
    let info = daemon.wait_for_lockfile(&home).await;
    let client = smithagents_client::Client::new(&info);
    poll_until_checked(&client).await;
    assert_eq!(
        client.programs().await.unwrap().container_engine.state,
        EngineState::Unknown
    );
    assert_eq!(
        client
            .check_programs()
            .await
            .unwrap()
            .container_engine
            .state,
        EngineState::Unknown
    );
    assert!(
        fake.calls().is_empty(),
        "not at start, not on a read, not on Check"
    );
}

#[tokio::test]
async fn a_daemon_given_docker_bin_checks_the_engine_with_its_own_variables_only() {
    use smithagents_core::program::{EngineState, ImageState};
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let fake = smithagents_test_support::FakeDocker::new(&tmp.path().join("engine"));
    let file = fake.file().to_str().unwrap().to_owned();
    let mut daemon = Daemon::spawn_with_env(
        tmp.path(),
        "engine",
        &home,
        &["--docker-bin", &file],
        None,
        &[
            ("DOCKER_PASSWORD", Some(OsStr::new("LEAK-docker-5ecret"))),
            ("AWS_SECRET_ACCESS_KEY", Some(OsStr::new("LEAK-aws-5ecret"))),
            (
                "DOCKER_HOST",
                Some(OsStr::new("unix:///path/to/docker.sock")),
            ),
        ],
    );
    let info = daemon.wait_for_lockfile(&home).await;
    let client = smithagents_client::Client::new(&info);
    want_containers(&client).await;
    let engine = client.check_programs().await.unwrap().container_engine;
    assert_eq!(
        (
            engine.state,
            engine.version.as_deref(),
            engine.path.as_deref()
        ),
        (EngineState::Ready, Some("27.3.1"), Some(file.as_str()))
    );
    assert_eq!(
        engine.image.map(|i| (i.name, i.state)),
        Some(("smithagents-agent:1".to_owned(), ImageState::Missing))
    );
    let calls = fake.calls();
    assert_eq!(calls.len(), 2);
    for call in &calls {
        assert!(
            call.env.iter().any(|n| n == "DOCKER_HOST"),
            "{:?}",
            call.env
        );
        let stray: Vec<&String> = call
            .env
            .iter()
            .filter(|n| !SHELL_S_OWN.contains(&n.as_str()))
            .filter(|n| {
                ![
                    "PATH",
                    "HOME",
                    "USER",
                    "TMPDIR",
                    "LANG",
                    "XDG_CONFIG_HOME",
                    "XDG_RUNTIME_DIR",
                    "DOCKER_HOST",
                    "DOCKER_CONTEXT",
                    "DOCKER_CONFIG",
                    "DOCKER_CERT_PATH",
                    "DOCKER_TLS_VERIFY",
                    "DOCKER_API_VERSION",
                    "SSH_AUTH_SOCK",
                    "__CF_USER_TEXT_ENCODING",
                    "SECURITYSESSIONID",
                    "DBUS_SESSION_BUS_ADDRESS",
                    "GNOME_KEYRING_CONTROL",
                    "DISPLAY",
                    "WAYLAND_DISPLAY",
                ]
                .contains(&n.as_str())
            })
            .collect();
        assert!(stray.is_empty(), "names the engine must not get: {stray:?}");
    }
    let recorded = std::fs::read_to_string(fake.dir().join("calls.log")).unwrap();
    assert!(!recorded.contains("LEAK-"), "{recorded}");
    let log = daemon.log_text();
    assert!(
        log.lines()
            .any(|l| l.contains("container engine checked") && l.contains("state=ready")),
        "{log}"
    );
    for kept_out in ["LEAK-", file.as_str(), "27.3.1", "smithagents-agent"] {
        assert!(
            !log.contains(kept_out),
            "the daemon's log holds {kept_out}: {log}"
        );
    }
}

// ------------------------------------------------ a container agent, end to end
//
// Each daemon below runs on the fake engine (`--docker-bin`, a copy of
// fake-docker) in an environment the test builds whole, the engine guard
// among it. The only `claude` a container runs is the stand-in the fake's
// `install_claude` writes; the only git it runs reaches the bare repository
// `<tmp>/remote.git` through the fake's `remotes` file. The values below are
// the test's own, made up to be found if they leak.

/// The remote every repository of these tests names.
const CONTAINER_REMOTE: &str = "https://example.invalid/octo/alpha.git";
/// The sign-in and the push token of the test's `secrets.toml`.
const OAUTH_VALUE: &str = "sa-oauth-4e1d77";
const PUSH_VALUE: &str = "sa-push-61c0aa";

/// What a container test starts its daemons on.
struct ContainerSetup {
    /// The daemon's home, holding `secrets.toml`.
    home: PathBuf,
    /// The repository the agents work on, `origin` the https remote.
    alpha: PathBuf,
    /// The fake engine.
    fake: smithagents_test_support::FakeDocker,
}

/// The engine, the remote, the repository and the secrets of a container
/// test under `tmp`; `claude_env` is what the `claude` inside is driven by.
fn container_setup(tmp: &Path, claude_env: &[(&str, &str)]) -> ContainerSetup {
    use smithagents_test_support::{chmod, git};
    let fake = smithagents_test_support::FakeDocker::new(&tmp.join("engine"));
    fake.set("images", "smithagents-agent:1\n");
    let remote = tmp.join("remote.git");
    let alpha = tmp.join("alpha");
    for folder in [&remote, &alpha] {
        std::fs::create_dir_all(folder).unwrap_or_else(|e| panic!("could not make a folder: {e}"));
    }
    git(&remote, &["init", "--bare", "-b", "main"]);
    smithagents_test_support::init_repo(&alpha);
    git(&alpha, &["config", "user.name", "Test User"]);
    git(&alpha, &["config", "user.email", "test@example.invalid"]);
    git(&alpha, &["remote", "add", "origin", CONTAINER_REMOTE]);
    git(
        &alpha,
        &["push", remote.to_str().unwrap_or_default(), "main"],
    );
    fake.set(
        "remotes",
        &format!("{CONTAINER_REMOTE} {}\n", remote.display()),
    );
    let vars: Vec<(&str, &OsStr)> = claude_env
        .iter()
        .map(|(name, value)| (*name, OsStr::new(*value)))
        .collect();
    fake.install_claude(&vars);
    let home = tmp.join("home");
    std::fs::create_dir_all(&home).unwrap_or_else(|e| panic!("could not make the home: {e}"));
    chmod(&home, 0o700);
    for (file, value) in [("oauth", OAUTH_VALUE), ("push", PUSH_VALUE)] {
        std::fs::write(tmp.join(file), format!("{value}\n"))
            .unwrap_or_else(|e| panic!("could not write {file}: {e}"));
    }
    let secrets = home.join("secrets.toml");
    let reads = |file: &str| {
        format!(
            "{{ command = [\"sh\", \"-c\", \"cat '{}'\"] }}",
            tmp.join(file).display()
        )
    };
    std::fs::write(
        &secrets,
        format!(
            "[agent_env]\nCLAUDE_CODE_OAUTH_TOKEN = {}\n\n[container_git]\nhost = \"example.invalid\"\ntoken = {}\n",
            reads("oauth"),
            reads("push")
        ),
    )
    .unwrap_or_else(|e| panic!("could not write secrets.toml: {e}"));
    chmod(&secrets, 0o600);
    ContainerSetup { home, alpha, fake }
}

/// A daemon on `setup.home` over the fake engine, in an environment of the
/// test's own (nothing of this process's reaches it, the switches are set),
/// logging to `<tmp>/<name>.log`; its client, once its lockfile is there.
async fn start_container_daemon(
    tmp: &Path,
    name: &str,
    setup: &ContainerSetup,
) -> (Daemon, smithagents_client::Client) {
    let user_home = tmp.join("user-home");
    let tmpdir = tmp.join("tmpdir");
    for folder in [&user_home, &tmpdir] {
        std::fs::create_dir_all(folder).unwrap_or_else(|e| panic!("could not make a folder: {e}"));
    }
    let engine = setup.fake.file().to_str().unwrap_or_default().to_owned();
    let env: Vec<(&str, std::ffi::OsString)> = vec![
        ("PATH", "/usr/bin:/bin".into()),
        ("HOME", user_home.into()),
        ("TMPDIR", tmpdir.into()),
        ("FAKE_CLAUDE_FIXTURE", HELLO_TURN.into()),
    ];
    let mut daemon = Daemon::spawn_in_env(tmp, name, &setup.home, &["--docker-bin", &engine], &env);
    let info = daemon.wait_for_lockfile(&setup.home).await;
    (daemon, smithagents_client::Client::new(&info))
}

impl Daemon {
    /// SIGKILLs the daemon and waits for it: no stop path runs.
    fn kill_and_wait(&mut self) {
        self.child
            .kill()
            .unwrap_or_else(|e| panic!("could not kill the daemon: {e}"));
        self.child
            .wait()
            .unwrap_or_else(|e| panic!("could not wait for the daemon: {e}"));
    }
}

/// Polls `check` until it holds, within `within`.
async fn wait_until(mut check: impl FnMut() -> bool, within: Duration) {
    let deadline = Instant::now() + within;
    while !check() {
        assert!(Instant::now() < deadline, "not so within {within:?}");
        tokio::time::sleep(POLL).await;
    }
}

/// Until the agent has an assistant message and is neither working nor
/// quiet: a new agent's `Idle` before its turn starts does not end the wait.
async fn wait_idle(client: &smithagents_client::Client, daemon: &Daemon, id: AgentId) {
    let deadline = Instant::now() + PATIENCE;
    loop {
        let messages = client
            .messages(id, 0)
            .await
            .unwrap_or_else(|e| panic!("could not read the messages: {e}"));
        let agent = client
            .get_agent(id)
            .await
            .unwrap_or_else(|e| panic!("could not read the agent: {e}"));
        let answered = messages
            .iter()
            .any(|m| m.role == smithagents_core::agent::Role::Assistant);
        if answered && !matches!(agent.state, AgentState::Working | AgentState::Quiet) {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "the turn did not end; log:\n{}",
            daemon.log_text()
        );
        tokio::time::sleep(POLL).await;
    }
}

/// The name of an agent's turn container.
fn turn_container(id: AgentId) -> String {
    format!("sa-{}", &id.0.simple().to_string()[..12])
}

/// Writes `file` in the agent's work volume and commits it there.
fn commit_in_volume(fake: &smithagents_test_support::FakeDocker, agent: &Agent, file: &str) {
    let work = fake
        .dir()
        .join("volumes")
        .join(format!("{}-work", turn_container(agent.id)));
    std::fs::write(work.join(file), format!("{file}\n"))
        .unwrap_or_else(|e| panic!("could not write {file}: {e}"));
    smithagents_test_support::git(&work, &["add", file]);
    smithagents_test_support::git(&work, &["commit", "-qm", file]);
}

/// The number `file` holds once it is there, within `PATIENCE`.
async fn read_pid(file: &Path) -> i32 {
    let deadline = Instant::now() + PATIENCE;
    loop {
        if let Some(pid) = std::fs::read_to_string(file)
            .ok()
            .and_then(|text| text.trim().parse::<i32>().ok())
        {
            return pid;
        }
        assert!(
            Instant::now() < deadline,
            "no process id in {} after {PATIENCE:?}",
            file.display()
        );
        tokio::time::sleep(POLL).await;
    }
}

/// Until no process of the group `group` is left (a zombie its parent has
/// not reaped counts as there), within `within`; nothing is run to ask.
async fn wait_until_group_gone(group: i32, within: Duration) {
    let pgid = rustix::process::Pid::from_raw(group)
        .unwrap_or_else(|| panic!("{group} is no process group"));
    wait_until(
        || match rustix::process::test_kill_process_group(pgid) {
            Ok(()) => false,
            Err(e) if e == rustix::io::Errno::SRCH => true,
            Err(e) => panic!("could not ask for the group {group}: {e}"),
        },
        within,
    )
    .await;
}

#[tokio::test]
async fn a_daemon_runs_no_docker_until_a_container_agent_is_wanted() {
    let tmp = tempfile::tempdir().unwrap();
    let setup = container_setup(tmp.path(), &[("FAKE_CLAUDE_FIXTURE", HELLO_TURN)]);
    // The default stays worktree.
    let (mut daemon, client) = start_container_daemon(tmp.path(), "daemon", &setup).await;
    let fake = &setup.fake;
    let repo = client
        .add_repo(&setup.alpha, AddSourceControl::Git)
        .await
        .unwrap();
    let agent = client.create_agent(repo.id).await.unwrap();
    assert_eq!(agent.isolation, Isolation::Worktree);
    client.send_message(agent.id, "hello").await.unwrap();
    wait_idle(&client, &daemon, agent.id).await;
    client.programs().await.unwrap();
    assert!(fake.calls().is_empty(), "{:?}", fake.calls());
    daemon.stop_for_its_whole_log().await;
    assert!(
        fake.calls().is_empty(),
        "the stop ran docker: {:?}",
        fake.calls()
    );
}

#[tokio::test]
async fn a_container_agent_s_secrets_are_in_no_argument_log_or_answer() {
    let tmp = tempfile::tempdir().unwrap();
    let given = tmp.path().join("given");
    let setup = container_setup(
        tmp.path(),
        &[
            ("FAKE_CLAUDE_FIXTURE", HELLO_TURN),
            ("FAKE_CLAUDE_ENV_VALUES", "CLAUDE_CODE_OAUTH_TOKEN"),
            ("FAKE_CLAUDE_ENV_VALUES_FILE", given.to_str().unwrap()),
        ],
    );
    let (mut daemon, client) = start_container_daemon(tmp.path(), "daemon", &setup).await;
    let fake = &setup.fake;
    want_containers(&client).await;
    let repo = client
        .add_repo(&setup.alpha, AddSourceControl::Git)
        .await
        .unwrap();
    let agent = client.create_agent(repo.id).await.unwrap();
    assert_eq!(agent.isolation, Isolation::Container);
    client.send_message(agent.id, "hello").await.unwrap();
    wait_idle(&client, &daemon, agent.id).await;
    assert!(
        std::fs::read_to_string(&given)
            .unwrap()
            .contains(OAUTH_VALUE),
        "the sign-in reached claude inside"
    );
    commit_in_volume(fake, &agent, "one.txt");
    let delivered = client
        .deliver_agent(agent.id)
        .await
        .unwrap_or_else(|e| panic!("{e}; log:\n{}", daemon.log_text()));
    let messages = client.messages(agent.id, 0).await.unwrap();
    client.close_agent_discarding(agent.id).await.unwrap();
    let log = daemon.stop_for_its_whole_log().await;
    let seen = [
        log.clone(),
        std::fs::read_to_string(fake.dir().join("calls.log")).unwrap(),
        format!("{delivered:?}"),
        format!("{messages:?}"),
        serde_json::to_string(&delivered).unwrap(),
    ]
    .concat();
    for value in [OAUTH_VALUE, PUSH_VALUE] {
        assert!(!seen.contains(value), "{value} was seen");
    }
    // Every daemon logs its home at start (`main`'s line): the paths this part
    // could log are asserted one by one, never the test's whole folder.
    let paths = [
        fake.dir().to_path_buf(),
        tmp.path().join("remote.git"),
        setup.alpha.clone(),
        tmp.path().join("oauth"),
        tmp.path().join("push"),
        setup.home.join("secrets.toml"),
    ];
    // Each path as the test spells it and in its canonical form: on macOS a temporary folder is
    // reached as `/var/...` and as `/private/var/...`.
    for path in &paths {
        let canonical = std::fs::canonicalize(path)
            .unwrap_or_else(|e| panic!("could not resolve {}: {e}", path.display()));
        for form in [path.as_path(), canonical.as_path()] {
            let form = form.to_str().unwrap();
            assert!(!log.contains(form), "the log holds {form}");
        }
    }
    // Names of the engine's objects are the daemon's own business: no container, volume or image
    // name reaches the log (`sa-<id12>` is a prefix of the work and home volumes' names too).
    let base = turn_container(agent.id);
    for text in [
        "[container_git]",
        "sa-oauth",
        "sa-push",
        base.as_str(),
        &format!("{base}-work"),
        &format!("{base}-home"),
        "smithagents-agent",
    ] {
        assert!(!log.contains(text), "the log holds {text}");
    }
}

/// A container agent whose turn is running (`claude` sleeps 60 seconds): the
/// daemon over it, its client, the agent, its container's name and group.
async fn agent_in_a_running_container(
    tmp: &Path,
    setup: &ContainerSetup,
) -> (Daemon, smithagents_client::Client, Agent, String, i32) {
    let (daemon, client) = start_container_daemon(tmp, "daemon", setup).await;
    want_containers(&client).await;
    let repo = client
        .add_repo(&setup.alpha, AddSourceControl::Git)
        .await
        .unwrap_or_else(|e| panic!("could not add the repository: {e}"));
    let agent = client
        .create_agent(repo.id)
        .await
        .unwrap_or_else(|e| panic!("could not make the agent: {e}"));
    client
        .send_message(agent.id, "hello")
        .await
        .unwrap_or_else(|e| panic!("the message was refused: {e}"));
    let turn = turn_container(agent.id);
    // The container's group leader (the fake's `containers/<name>/pid`), then
    // `claude` inside it.
    let group = read_pid(&setup.fake.dir().join(format!("containers/{turn}/pid"))).await;
    read_pid(&tmp.join("claude.pid")).await;
    (daemon, client, agent, turn, group)
}

/// What a running container's `claude` is driven by.
fn sleeping_claude(tmp: &Path) -> ContainerSetup {
    let pid = tmp.join("claude.pid");
    container_setup(
        tmp,
        &[
            ("FAKE_CLAUDE_SLEEP", "60"),
            ("FAKE_CLAUDE_PID_FILE", pid.to_str().unwrap_or_default()),
        ],
    )
}

#[tokio::test]
async fn stopping_the_daemon_removes_a_running_container() {
    let tmp = tempfile::tempdir().unwrap();
    let setup = sleeping_claude(tmp.path());
    let fake = &setup.fake;
    let (mut daemon, _client, _agent, turn, group) =
        agent_in_a_running_container(tmp.path(), &setup).await;
    daemon.stop_for_its_whole_log().await;
    assert!(fake
        .calls()
        .iter()
        .any(|c| c.args == ["rm", "-f", turn.as_str()]));
    assert!(!fake.dir().join(format!("containers/{turn}")).exists());
    // `claude` and its sleep: every process of the container.
    wait_until_group_gone(group, PATIENCE).await;
}

#[tokio::test]
async fn a_restarted_daemon_sweeps_what_a_crash_left() {
    let tmp = tempfile::tempdir().unwrap();
    let setup = sleeping_claude(tmp.path());
    let fake = &setup.fake;
    let (mut daemon, _client, agent, turn, group) =
        agent_in_a_running_container(tmp.path(), &setup).await;
    // SIGKILL: no stop path runs; the container is left, as with the real engine.
    daemon.kill_and_wait();
    assert!(fake.dir().join(format!("containers/{turn}")).exists());
    let (mut again, client) = start_container_daemon(tmp.path(), "again", &setup).await;
    wait_until(
        || {
            fake.calls()
                .iter()
                .any(|c| c.args == ["rm", "-f", turn.as_str()])
        },
        PATIENCE,
    )
    .await;
    // No process of the container is left.
    wait_until_group_gone(group, PATIENCE).await;
    assert_eq!(
        client.get_agent(agent.id).await.unwrap().state,
        AgentState::Dead
    );
    for volume in [format!("{turn}-work"), format!("{turn}-home")] {
        assert!(
            fake.dir().join("volumes").join(&volume).is_dir(),
            "{volume} of an open agent was removed"
        );
    }
    let log = again.stop_for_its_whole_log().await;
    assert!(
        log.lines().any(|l| l.contains("container sweep finished")
            && l.contains("containers=1")
            && l.contains("volumes=0")
            && l.contains("kept=0")),
        "{log}"
    );
}
