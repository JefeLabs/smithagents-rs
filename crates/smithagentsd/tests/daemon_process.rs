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
    AddSourceControl, Agent, AgentProgram, AgentState, Isolation, Repo, SourceControl, TurnMode,
    MODE_UNAVAILABLE, MODE_UNSUPPORTED,
};
use smithagents_core::daemon::{
    lockfile_path, read_lockfile, DaemonInfo, Fingerprint, TlsEndpoint, LISTEN_IN_USE,
};
use smithagents_core::ids::{AgentId, IntentId, ItemId, MessageId, RepoId};
use smithagents_core::intent::{
    AgentDefaults, Content, Intent, IntentKind, IntentState, IntentVersion, Item, ItemStatus,
    Phase, Seed, SeedSource, VersionAuthor,
};
use smithagents_core::limits::{PlanStatus, PlanWindow};
use smithagents_core::palette::palette;
use smithagents_core::plugin::{PluginState, PluginStatus};
use smithagents_core::sandbox::{AgentSandbox, BoxPolicy, SandboxKind};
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
    let (status, _) = https_get(
        tls.port,
        &tls.fingerprint,
        &format!("/v1/events?token={token}"),
        None,
    )
    .await;
    assert_eq!(status, 400);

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

#[tokio::test]
async fn clone_templates_left_behind_are_removed_when_the_daemon_starts() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let paths = Paths { home: home.clone() };
    let hooks = paths.clone_templates_dir().join("left").join("hooks");
    std::fs::create_dir_all(&hooks).unwrap();
    std::fs::write(
        hooks.join("reference-transaction"),
        b"left by a stopped clone",
    )
    .unwrap();

    let mut daemon = Daemon::spawn(tmp.path(), "daemon", &home, &[], None);
    daemon.wait_for_lockfile(&home).await;

    let left: Vec<_> = std::fs::read_dir(paths.clone_templates_dir())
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
        sandbox: None,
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

/// The status, code and sentence a refused client call was answered with.
/// An answer that was taken is never printed.
fn refused_with<T>(what: &str, answer: Result<T, ClientError>) -> (u16, String, String) {
    match answer {
        Err(ClientError::Api {
            status,
            code,
            message,
        }) => (status, code, message),
        Err(e) => panic!("{what} was refused for another reason: {e}"),
        Ok(_) => panic!("{what} was taken"),
    }
}

/// An idle agent of `repo` named `name`, to be stored before a daemon starts;
/// its worktree is under `dir` and is never made.
fn idle_agent(
    repo: &Repo,
    dir: &Path,
    name: &str,
    program: AgentProgram,
    sandbox: Option<AgentSandbox>,
) -> Agent {
    Agent {
        id: AgentId::new(),
        name: name.into(),
        color: palette()[0],
        repo_id: repo.id,
        worktree_path: dir.join(name),
        branch: Some(format!("agent/{}-00000000", name.to_lowercase())),
        harness_session_id: None,
        state: AgentState::Idle,
        created_at: Utc::now(),
        closed_at: None,
        intent_id: None,
        program,
        isolation: Isolation::Worktree,
        delivery: None,
        sandbox,
    }
}

/// A message in a mode its agent cannot run is refused by the daemon,
/// through the client, with the daemon's code and sentence:
/// - an agy agent's Ask message gives 400 `mode_unsupported`;
/// - a Strands Box agent's Plan message gives 409 `mode_unavailable`.
///
/// The two answers are what this test shows: the daemon checks a message's
/// mode before anything is kept or started, so either answer means nothing
/// past that check ran. The checks after them (nothing kept, no turn begun,
/// fake-claude not run, box not called for the boxed agent) hold, but cannot
/// fail here: a message let past the mode check would stop at the program
/// check (agy) or the sign-in check (Strands Box), both before anything is
/// kept or box is called. They only guard against those checks moving ahead
/// of the mode's.
///
/// Both agents are stored before the daemon starts: this build makes no agy
/// agent, and a Strands Box agent needs the tool. The app's link passes
/// `Client::chat` through unchanged; the app's own tests pin what its chat
/// shows of these answers.
#[tokio::test]
async fn a_mode_the_agent_cannot_run_is_refused_with_the_daemon_s_sentence() {
    use smithagents_server::sandbox::strands_box::profile::profile_name;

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
    let agy = idle_agent(&repo, tmp.path(), "Mercury", AgentProgram::Agy, None);
    let boxed = idle_agent(
        &repo,
        tmp.path(),
        "Venus",
        AgentProgram::ClaudeCode,
        Some(AgentSandbox {
            provider: SandboxKind::StrandsBox,
            policy: Some(BoxPolicy::default()),
        }),
    );
    {
        let store = Store::open(&paths.db_path()).await.unwrap();
        store.insert_repo(&repo).await.unwrap();
        store.insert_agent(&agy).await.unwrap();
        store.insert_agent(&boxed).await.unwrap();
    }
    // Box is the stand-in's, so a call naming the boxed agent would be seen,
    // were a message to get past the mode, program and sign-in checks.
    let fake_box = smithagents_test_support::FakeBox::new(&tmp.path().join("stand-in"));
    let mut flags = vec![
        "--box-bin".to_owned(),
        fake_box.file().to_str().unwrap().to_owned(),
    ];
    flags.extend(
        smithagents_test_support::no_agy_or_codex(tmp.path())
            .iter()
            .map(|flag| flag.to_string_lossy().into_owned()),
    );
    let flags: Vec<&str> = flags.iter().map(String::as_str).collect();
    // The person's home is a folder of the test's own: no real one is searched.
    let user = tmp.path().join("user");
    std::fs::create_dir(&user).unwrap();
    let args_file = tmp.path().join("fake-claude-args");
    let mut daemon = Daemon::spawn_with_env(
        tmp.path(),
        "modes",
        &home,
        &flags,
        None,
        &[
            ("HOME", Some(user.as_os_str())),
            ("FAKE_CLAUDE_ARGS_FILE", Some(args_file.as_os_str())),
        ],
    );
    let info = daemon.wait_for_lockfile(&home).await;
    let client = smithagents_client::Client::new(&info);

    let ask = client.chat(agy.id, "hi", TurnMode::Ask).await;
    assert_eq!(
        refused_with("an agy agent's Ask message", ask),
        (
            400,
            "mode_unsupported".to_owned(),
            MODE_UNSUPPORTED.to_owned()
        )
    );
    let plan = client.send_message_as(boxed.id, "hi", TurnMode::Plan).await;
    assert_eq!(
        refused_with("a Strands Box agent's Plan message", plan),
        (
            409,
            "mode_unavailable".to_owned(),
            MODE_UNAVAILABLE.to_owned()
        )
    );

    for id in [agy.id, boxed.id] {
        let messages = client.messages(id, 0).await.unwrap();
        assert!(messages.is_empty(), "a refused message was kept");
        let held = client.get_agent(id).await.unwrap();
        assert_eq!(
            held.state,
            AgentState::Idle,
            "a refused message began a turn"
        );
    }
    assert!(!args_file.exists(), "fake-claude ran a turn");
    let profile = profile_name(boxed.id);
    assert!(
        fake_box
            .calls()
            .iter()
            .all(|call| !call.args.contains(&profile)),
        "box was called for the boxed agent; log:\n{}",
        daemon.log_text()
    );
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
    let ended = send_turn(&client, &daemon, agent.id, "hello").await;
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

/// Sends `text` to agent `id` and answers the agent once the turn that
/// message started has ended (`Done` or `Dead`), even when the agent was
/// `Done` already from an earlier turn.
///
/// The events are subscribed to before the message is sent, and the end
/// counts only when it comes after the sent message's own event: the message
/// is recorded before its turn is spawned, and the turn ends after that, so
/// the order cannot be missed between two polls (a fast turn may pass through
/// `Working` between them), and a turn that fails ends the same way.
async fn send_turn(
    client: &smithagents_client::Client,
    daemon: &Daemon,
    id: AgentId,
    text: &str,
) -> Agent {
    let mut events = match client.events(None).await {
        Ok(events) => events,
        Err(e) => panic!("the events did not open: {e}; log:\n{}", daemon.log_text()),
    };
    let sent = match client.send_message(id, text).await {
        Ok(sent) => sent,
        Err(e) => panic!("{e}; log:\n{}", daemon.log_text()),
    };
    match tokio::time::timeout(PATIENCE, end_after_message(&mut events, id, sent.id)).await {
        Ok(Ok(agent)) => agent,
        Ok(Err(e)) => panic!("{e}; log:\n{}", daemon.log_text()),
        Err(_) => panic!("the turn did not end; log:\n{}", daemon.log_text()),
    }
}

/// The rule of [`send_turn`], over any stream of events: agent `id` as the
/// first update that ends its turn (`Done` or `Dead`) after the event of
/// message `sent`. An earlier turn's end, already in the stream, is passed
/// over.
async fn end_after_message(
    events: &mut (impl futures::Stream<
        Item = Result<smithagents_core::event::Event, smithagents_client::EventStreamError>,
    > + Unpin),
    id: AgentId,
    sent: MessageId,
) -> Result<Agent, String> {
    use futures::StreamExt;
    use smithagents_core::event::EventKind;
    let mut recorded = false;
    while let Some(event) = events.next().await {
        let event = match event {
            Ok(event) => event,
            Err(e) => return Err(format!("the events broke: {e}")),
        };
        match event.kind {
            EventKind::MessageAppended(m) if m.id == sent => recorded = true,
            EventKind::AgentUpdated(a)
                if recorded
                    && a.id == id
                    && matches!(a.state, AgentState::Done | AgentState::Dead) =>
            {
                return Ok(a);
            }
            _ => {}
        }
    }
    Err("the events ended first".to_owned())
}

#[tokio::test]
async fn the_turn_end_after_a_message_is_not_an_earlier_turns_end() {
    use smithagents_core::agent::{ChatMessage, Role};
    use smithagents_core::event::{Event, EventKind};
    let id = AgentId::new();
    let agent = |state: AgentState, session: &str| Agent {
        id,
        name: "Mercury".into(),
        color: palette()[0],
        repo_id: RepoId::new(),
        worktree_path: PathBuf::from("wt"),
        branch: None,
        harness_session_id: Some(session.into()),
        state,
        created_at: Utc::now(),
        closed_at: None,
        intent_id: None,
        program: AgentProgram::ClaudeCode,
        isolation: Isolation::Worktree,
        delivery: None,
        sandbox: None,
    };
    let sent = ChatMessage {
        id: MessageId::new(),
        agent_id: id,
        seq: 3,
        role: Role::User,
        text: "again".into(),
        created_at: Utc::now(),
        mode: None,
    };
    let event = |seq: u64, kind: EventKind| {
        Ok(Event {
            seq,
            at: Utc::now(),
            kind,
        })
    };
    // The earlier turn's end, then the message, the new turn running, and
    // the new turn's end: a poll that comes before `Working` is set sees the
    // earlier end, and so would a wait that did not look for the message.
    let mut events = futures::stream::iter(vec![
        event(
            1,
            EventKind::AgentUpdated(agent(AgentState::Done, "earlier")),
        ),
        event(2, EventKind::MessageAppended(sent.clone())),
        event(
            3,
            EventKind::AgentUpdated(agent(AgentState::Working, "earlier")),
        ),
        event(4, EventKind::AgentUpdated(agent(AgentState::Done, "new"))),
    ]);
    let ended = end_after_message(&mut events, id, sent.id).await;
    match ended {
        Ok(ended) => assert_eq!(ended.harness_session_id.as_deref(), Some("new")),
        Err(e) => panic!("{e}"),
    }
}

/// Agent `id` once its turn has ended (`Done` or `Dead`). For a turn nobody
/// here sent a message for (an intent's first), on an agent that was never
/// `Done` before; a message sent from here is waited for with [`send_turn`].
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

#[cfg(unix)]
#[tokio::test]
async fn a_second_turn_is_waited_for_to_its_end_with_its_reply_in() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let no_git = tmp.path().join("no-such-git");
    let control = tmp.path().join("control");
    std::fs::create_dir(&control).unwrap();
    let mut daemon = Daemon::spawn_with_env(
        tmp.path(),
        "daemon",
        &home,
        &["--git-bin", no_git.to_str().unwrap()],
        None,
        &[
            ("FAKE_CLAUDE_FIXTURE", Some(OsStr::new(HELLO_TURN))),
            ("FAKE_CLAUDE_CONTROL_DIR", Some(control.as_os_str())),
        ],
    );
    let info = daemon.wait_for_lockfile(&home).await;
    let client = smithagents_client::Client::new(&info);
    let folder = tmp.path().join("folder");
    std::fs::create_dir(&folder).unwrap();
    let plain = client
        .add_repo(&folder, AddSourceControl::None)
        .await
        .unwrap();
    let agent = client.create_agent(plain.id).await.unwrap();
    let first = send_turn(&client, &daemon, agent.id, "hello").await;
    assert_eq!(first.state, AgentState::Done, "log:\n{}", daemon.log_text());

    // The agent is `Done` from the first turn, and the second turn ends
    // after the stand-in has slept: its reply is in by the helper's answer.
    std::fs::write(control.join("sleep"), "0.3").unwrap();
    let second = send_turn(&client, &daemon, agent.id, "again").await;
    assert_eq!(
        second.state,
        AgentState::Done,
        "log:\n{}",
        daemon.log_text()
    );
    let replies = client
        .messages(agent.id, 0)
        .await
        .unwrap()
        .iter()
        .filter(|m| m.role == smithagents_core::agent::Role::Assistant)
        .count();
    assert_eq!(replies, 2, "log:\n{}", daemon.log_text());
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
    let ended = send_turn(&client, &daemon, agent.id, "hello").await;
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
    let ended = send_turn(&client, &daemon, agent.id, "hello").await;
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

/// What the clone's stand-in git writes for each call: its arguments (`\037` before each) and
/// the line `global=<GIT_CONFIG_GLOBAL as the daemon gave it, or <unset>>`.
const CLONE_STAND_IN: &str = r#"{
printf 'args'
for a in "$@"; do printf '\037%s' "$a"; done
printf '\n'
echo "global=${GIT_CONFIG_GLOBAL-<unset>}"
} >> '@CALLS@'
sub=''; skip=0
for a in "$@"; do
  if [ "$skip" = 1 ]; then skip=0; continue; fi
  case "$a" in -c) skip=1 ;; -*) ;; *) sub="$a"; break ;; esac
done
if [ "$sub" = ls-remote ]; then
  for a in "$@"; do [ "$a" = --get-url ] && sub=get-url; done
fi
if [ "$sub" = get-url ]; then
  export HOME='@BARE@' XDG_CONFIG_HOME='@BARE@/.config' GIT_CONFIG_NOSYSTEM=1
  exec '@REAL@' "$@"
fi
if [ "$sub" = ls-remote ]; then
  case "$(pwd -P)" in
    */refused)
      echo "fatal: Authentication failed for 'https://git.example.com/octo/refused.git/'" >&2
      exit 128 ;;
    */missing)
      echo 'remote: Repository not found.' >&2
      echo "fatal: repository 'https://git.example.com/octo/missing.git/' not found" >&2
      exit 128 ;;
  esac
fi
export HOME='@HOME@' XDG_CONFIG_HOME='@HOME@/.config' GIT_CONFIG_NOSYSTEM=1 GIT_ALLOW_PROTOCOL=file
exec '@REAL@' "$@""#;

/// One call the clone's stand-in git recorded.
struct Recorded {
    args: Vec<String>,
    /// `GIT_CONFIG_GLOBAL` as the daemon gave it, or `<unset>`.
    global: String,
}

impl Recorded {
    /// The subcommand: the first argument that is neither a `-c` pair nor an option.
    fn sub(&self) -> &str {
        let mut args = self.args.iter();
        while let Some(arg) = args.next() {
            if arg == "-c" {
                args.next();
            } else if !arg.starts_with('-') {
                return arg;
            }
        }
        ""
    }

    fn holds(&self, arg: &str) -> bool {
        self.args.iter().any(|held| held == arg)
    }
}

/// The calls the stand-in git wrote to `file`, in order.
fn recorded(file: &Path) -> Vec<Recorded> {
    let text = std::fs::read_to_string(file)
        .unwrap_or_else(|e| panic!("the stand-in recorded nothing: {e}"));
    let mut calls = Vec::new();
    let mut lines = text.lines();
    while let Some(line) = lines.next() {
        let Some(rest) = line.strip_prefix("args") else {
            continue;
        };
        let args = rest
            .split('\u{1f}')
            .skip(1)
            .map(str::to_owned)
            .collect::<Vec<_>>();
        let global = lines
            .next()
            .and_then(|l| l.strip_prefix("global="))
            .unwrap_or_default()
            .to_owned();
        calls.push(Recorded { args, global });
    }
    calls
}

/// The major and minor version the real git `real` says in `--version`, read here.
fn git_version(real: &Path) -> (u32, u32) {
    let out = Command::new(real)
        .arg("--version")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .unwrap_or_else(|e| panic!("git --version: {e}"));
    let said = String::from_utf8_lossy(&out.stdout).into_owned();
    let number = said
        .strip_prefix("git version ")
        .and_then(|rest| rest.split_whitespace().next())
        .unwrap_or_default();
    let mut parts = number.split('.').map(|part| part.parse::<u32>().ok());
    match (parts.next().flatten(), parts.next().flatten()) {
        (Some(major), Some(minor)) => (major, minor),
        _ => panic!("the git's version does not parse: {said}"),
    }
}

/// Runs the real git `real` in `dir` as the clone world's user (its own home, no system
/// file, a fixed identity), panicking when it fails.
fn world_git(real: &Path, user_home: &Path, dir: &Path, args: &[&str]) {
    let out = Command::new(real)
        .args([
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.invalid",
        ])
        .args(["-c", "commit.gpgsign=false"])
        .args(args)
        .current_dir(dir)
        .env("HOME", user_home)
        .env("XDG_CONFIG_HOME", user_home.join(".config"))
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("LC_ALL", "C")
        .env_remove("GIT_CONFIG_GLOBAL")
        .env_remove("GIT_CONFIG_PARAMETERS")
        .env_remove("GIT_CONFIG_COUNT")
        .output()
        .unwrap_or_else(|e| panic!("git {args:?}: {e}"));
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

/// The world a clone through the daemon runs in, and the daemon (home `<root>/home`) started
/// in it: the real git (found on `PATH`); the user's home, where `https://git.example.com/` is
/// read from a folder of bare repositories; the bare repository `octo/alpha.git` on `trunk`
/// with one commit; a global configuration (named by `GIT_CONFIG_GLOBAL`) with a marking hook;
/// and a stand-in git that records each call and runs the real one.
fn clone_through_daemon_world(root: &Path) -> (Daemon, PathBuf) {
    let real = real_git();
    let user_home = root.join("user-home");
    let bare_home = root.join("bare-home");
    for dir in [
        user_home.join(".config"),
        bare_home.join(".config"),
        root.join("bin"),
        root.join("hosts/git.example.com/octo"),
    ] {
        std::fs::create_dir_all(&dir).unwrap_or_else(|e| panic!("no folder: {e}"));
    }
    std::fs::write(
        user_home.join(".gitconfig"),
        format!(
            "[url \"file://{}/hosts/git.example.com/\"]\n\tinsteadOf = https://git.example.com/\n[init]\n\tdefaultBranch = main\n",
            root.display()
        ),
    )
    .unwrap_or_else(|e| panic!("no configuration: {e}"));
    let source = root.join("remote-source");
    std::fs::create_dir_all(&source).unwrap_or_else(|e| panic!("no folder: {e}"));
    world_git(&real, &user_home, &source, &["init", "-q", "-b", "trunk"]);
    std::fs::write(source.join("README"), "alpha\n").unwrap_or_else(|e| panic!("no file: {e}"));
    world_git(&real, &user_home, &source, &["add", "README"]);
    world_git(&real, &user_home, &source, &["commit", "-q", "-m", "one"]);
    let bare = root.join("hosts/git.example.com/octo/alpha.git");
    world_git(
        &real,
        &user_home,
        root,
        &[
            "clone",
            "-q",
            "--bare",
            &source.display().to_string(),
            &bare.display().to_string(),
        ],
    );
    let global = root.join("global.gitconfig");
    std::fs::write(
        &global,
        format!(
            "[hook \"global-mark\"]\n\tevent = reference-transaction\n\tcommand = touch '{}'\n",
            root.join("global-ran").display()
        ),
    )
    .unwrap_or_else(|e| panic!("no configuration: {e}"));
    let body = CLONE_STAND_IN
        .replace("@CALLS@", &root.join("calls").display().to_string())
        .replace("@BARE@", &bare_home.display().to_string())
        .replace("@HOME@", &user_home.display().to_string())
        .replace("@REAL@", &real.display().to_string());
    let stand_in = smithagents_test_support::shell_script(&root.join("bin/git"), &body);
    let home = root.join("home");
    let xdg = user_home.join(".config");
    let env: [(&str, Option<&OsStr>); 7] = [
        ("HOME", Some(user_home.as_os_str())),
        ("XDG_CONFIG_HOME", Some(xdg.as_os_str())),
        ("GIT_CONFIG_NOSYSTEM", Some(OsStr::new("1"))),
        ("GIT_CONFIG_GLOBAL", Some(global.as_os_str())),
        ("GIT_CONFIG_SYSTEM", None),
        ("GIT_CONFIG_PARAMETERS", None),
        ("GIT_CONFIG_COUNT", None),
    ];
    let daemon = Daemon::spawn_with_env(
        root,
        "daemon",
        &home,
        &["--git-bin", &stand_in.display().to_string()],
        None,
        &env,
    );
    (daemon, home)
}

#[tokio::test]
async fn a_clone_through_the_daemon_reads_no_inherited_global_configuration_before_the_fill() {
    let tmp = tempfile::tempdir().unwrap();
    let root = std::fs::canonicalize(tmp.path()).unwrap();
    let (mut daemon, home) = clone_through_daemon_world(&root);
    let (calls_file, global, ran) = (
        root.join("calls"),
        root.join("global.gitconfig"),
        root.join("global-ran"),
    );
    let info = daemon.wait_for_lockfile(&home).await;
    let client = smithagents_client::Client::new(&info);

    let alpha = root.join("alpha");
    let repo = client
        .clone_repo(&alpha, "https://git.example.com/octo/alpha.git")
        .await
        .unwrap_or_else(|e| panic!("{e}; log:\n{}", daemon.log_text()));
    assert_eq!(repo.default_branch(), Some("trunk"));
    assert_eq!(repo.path, alpha);
    assert!(
        !ran.exists(),
        "a hook of the inherited global configuration ran"
    );
    check_the_calls_around_the_fill(&recorded(&calls_file), &global, &real_git());
    check_the_refusals(&client, &root, &mut daemon).await;
}

/// The calls of a clone made through the daemon: steps 2 to 5 never see the inherited
/// `GIT_CONFIG_GLOBAL` nor name its hook, and the fill sees the file and, on a git that runs
/// hooks from configuration, switches that hook off by name. Whether `real` does is read here
/// from its own `--version`, not from the daemon's reading of it.
fn check_the_calls_around_the_fill(calls: &[Recorded], global: &Path, real: &Path) {
    let first = |name: &str| {
        calls
            .iter()
            .position(|c| c.sub() == name)
            .unwrap_or_else(|| panic!("the stand-in recorded no {name} call"))
    };
    let (init, reset) = (first("init"), first("reset"));
    let set_head = calls[..reset]
        .iter()
        .rposition(|c| c.sub() == "symbolic-ref")
        .unwrap_or_else(|| panic!("the stand-in recorded no symbolic-ref call"));
    for call in &calls[init..=set_head] {
        assert!(
            call.global == "<unset>",
            "the {} call could read GIT_CONFIG_GLOBAL",
            call.sub()
        );
        assert!(
            !call.holds("hook.global-mark.enabled=false"),
            "the {} call names the hook of the inherited global file",
            call.sub()
        );
    }
    assert!(
        calls[reset].global == global.display().to_string(),
        "the fill does not read the GIT_CONFIG_GLOBAL it was given"
    );
    let from_configuration = git_version(real) >= (2, 54);
    assert!(
        calls.iter().any(|c| c.sub() == "hook") == from_configuration,
        "the clone's asking `hook list` does not follow the git's version"
    );
    assert!(
        calls[reset].holds("hook.global-mark.enabled=false") == from_configuration,
        "the fill's switch for the global file's hook does not follow the git's version"
    );
}

/// The refusals of a clone through the daemon, each leaving no folder; the log holds codes
/// only and the daemon is still running.
async fn check_the_refusals(client: &smithagents_client::Client, root: &Path, daemon: &mut Daemon) {
    let refused = root.join("refused");
    assert_eq!(
        refusal(
            client
                .clone_repo(&refused, "https://git.example.com/octo/refused.git")
                .await
        ),
        (502, "clone_refused".to_owned())
    );
    assert!(!refused.exists());
    let missing = root.join("missing");
    match client
        .clone_repo(&missing, "https://git.example.com/octo/missing.git")
        .await
    {
        Err(ClientError::Api {
            status: 502,
            code,
            message,
        }) => {
            assert_eq!(code, "clone_failed");
            assert!(
                message.ends_with(
                    "The repository may not exist, or it needs a sign-in that can read it."
                ),
                "{message}"
            );
        }
        other => panic!("{other:?}"),
    }
    assert!(!missing.exists());
    assert_eq!(
        refusal(
            client
                .clone_repo(&root.join("x"), "http://git.example.com/octo/alpha.git")
                .await
        ),
        (400, "clone_not_https".to_owned())
    );

    let log = daemon.log_text();
    let root_text = root.display().to_string();
    let lines: Vec<&str> = log.lines().filter(|l| l.contains("clone")).collect();
    assert!(
        lines.iter().any(|l| l.contains("clone_refused"))
            && lines.iter().any(|l| l.contains("clone_failed")),
        "log:\n{log}"
    );
    for line in lines {
        for never in ["git.example.com", "octo", "not found", root_text.as_str()] {
            assert!(!line.contains(never), "{line}");
        }
    }
    assert!(daemon.exited().is_none(), "log:\n{log}");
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
    let (home, ids) = home_with_queued_intents(tmp, defaults, plan, 1, false).await;
    (home, ids[0])
}

/// [`home_with_a_queued_intent`] for `count` intents on the one repository,
/// queued in order, the first the oldest. The repository is a plain folder,
/// or, with `git`, a git repository on `main` (made with the test's own
/// git) whose agents each work in a worktree of their own. Returns the home
/// and the ids in order.
async fn home_with_queued_intents(
    tmp: &Path,
    defaults: Value,
    plan: Option<PlanWindow>,
    count: usize,
    git: bool,
) -> (PathBuf, Vec<IntentId>) {
    let paths = Paths {
        home: tmp.join("home"),
    };
    paths.ensure_dirs().unwrap();
    let store = Store::open(&paths.db_path()).await.unwrap();
    let folder = tmp.join("folder");
    std::fs::create_dir_all(&folder).unwrap();
    if git {
        make_git_repo(&folder);
    }
    let repo = Repo {
        id: RepoId::new(),
        path: std::fs::canonicalize(&folder).unwrap(),
        source_control: git.then(|| SourceControl::Git {
            default_branch: "main".into(),
        }),
        created_at: Utc::now(),
    };
    store.insert_repo(&repo).await.unwrap();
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
    let mut ids = Vec::new();
    for (at, offset) in (0..count).zip(0_i64..) {
        let now = Utc::now();
        let intent = Intent {
            id: IntentId::new(),
            repo_id: repo.id,
            slug: if count == 1 {
                "smooth-zoom".into()
            } else {
                format!("smooth-zoom-{at}")
            },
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
            // A millisecond apart, so the order is the order made.
            queued_at: Some(now + TimeDelta::milliseconds(offset)),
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
            content: content.clone(),
            at: now,
        };
        store.insert_intent(&intent, &first).await.unwrap();
        ids.push(intent.id);
    }
    store
        .set_setting("agent_defaults", &defaults)
        .await
        .unwrap();
    if let Some(plan) = plan {
        store.save_plan_window(&plan).await.unwrap();
    }
    (paths.home, ids)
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
            // the four switches are set here, after the test's own pairs, so
            // no list takes them away. Without them its finder would look up
            // this computer's mise, agent programs, container engine and
            // sandbox tools, and its installer would be the published one for
            // a home that exists.
            .env("SMITHAGENTS_NO_PROGRAM_LOOKUP", "1")
            .env("SMITHAGENTS_NO_MISE_INSTALL", "1")
            .env("SMITHAGENTS_NO_ENGINE_LOOKUP", "1")
            .env("SMITHAGENTS_NO_SANDBOX_LOOKUP", "1")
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
    let ended = send_turn(&client, daemon, agent.id, "hello").await;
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

/// A daemon whose `[agent_env]` is `agent_env` (one variable that does not
/// resolve), a plain folder and an agent in it, as `name` says.
#[cfg(unix)]
struct Unresolved {
    daemon: Daemon,
    client: smithagents_client::Client,
    agent: AgentId,
}

#[cfg(unix)]
async fn unresolved_daemon(dir: &Path, name: &str, agent_env: &str) -> Unresolved {
    let home = home_with_secrets(dir, name, agent_env);
    let env = sign_in_env(dir, name);
    let no_git = dir.join("no-such-git");
    let no_git_arg = no_git.to_string_lossy().into_owned();
    let mut daemon = Daemon::spawn_in_env(dir, name, &home, &["--git-bin", &no_git_arg], &env);
    let info = daemon.wait_for_lockfile(&home).await;
    let client = smithagents_client::Client::new(&info);
    let folder = dir.join(format!("{name}-folder"));
    std::fs::create_dir(&folder).unwrap_or_else(|e| panic!("the folder: {e}"));
    let plain = client
        .add_repo(&folder, AddSourceControl::None)
        .await
        .unwrap_or_else(|e| panic!("the repository: {e}"));
    let agent = client
        .create_agent(plain.id)
        .await
        .unwrap_or_else(|e| panic!("the agent: {e}"))
        .id;
    Unresolved {
        daemon,
        client,
        agent,
    }
}

/// `client.sign_ins()` until Claude Code's row reads `want` and is not
/// `checking` (a check holds its program before it ends), within
/// `PATIENCE`.
#[cfg(unix)]
async fn poll_until_claude_reads(
    client: &smithagents_client::Client,
    daemon: &Daemon,
    want: smithagents_core::sign_ins::SignInState,
) -> smithagents_core::sign_ins::SignIn {
    let deadline = Instant::now() + PATIENCE;
    loop {
        let row = client
            .sign_ins()
            .await
            .unwrap_or_else(|e| panic!("the sign-ins could not be read: {e}"))
            .sign_ins
            .into_iter()
            .find(|row| row.id == "agents:claude_code");
        if let Some(row) = row.filter(|row| row.state == want && !row.checking) {
            return row;
        }
        assert!(
            Instant::now() < deadline,
            "Claude Code's row never read {want:?}; log:\n{}",
            daemon.log_text()
        );
        tokio::time::sleep(POLL).await;
    }
}

/// The refusal of a message to `agent`, as (status, code, sentence).
#[cfg(unix)]
async fn refusal_of(client: &smithagents_client::Client, agent: AgentId) -> (u16, String, String) {
    match client.send_message(agent, "hello").await {
        Err(ClientError::Api {
            status,
            code,
            message,
        }) => (status, code, message),
        other => panic!("expected a refusal, got {other:?}"),
    }
}

// A sign-in a daemon's `[agent_env]` gives its agents that does not resolve
// reads `signed_out` on the Sign-ins row, and the start's check holds the
// program: the message is refused as held (never `agent_env_unresolved`,
// which is for a variable that does not resolve and holds nothing), and
// the agent is never started on the daemon's own sign-in instead. The test
// waits for the row, so the start's check has ended when the message goes.
#[cfg(unix)]
#[tokio::test]
async fn a_message_is_refused_as_held_by_a_real_daemon_once_its_sign_in_reads_signed_out() {
    use smithagents_core::sign_ins::SignInState;
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let env = sign_in_env(dir, "unset");
    assert!(env.iter().all(|(name, _)| *name != "A1_WS_UNSET_TOKEN"));
    let mut d = unresolved_daemon(
        dir,
        "unset",
        "[agent_env]\nCLAUDE_CODE_OAUTH_TOKEN = { env = \"A1_WS_UNSET_TOKEN\" }\n",
    )
    .await;
    let row = poll_until_claude_reads(&d.client, &d.daemon, SignInState::SignedOut).await;
    assert!(
        row.message
            .as_deref()
            .is_some_and(|m| m.contains("CLAUDE_CODE_OAUTH_TOKEN")),
        "the row names the variable: {:?}",
        row.message
    );

    let (status, code, message) = refusal_of(&d.client, d.agent).await;
    assert_eq!(
        (status, code.as_str(), message.as_str()),
        (
            409,
            "program_held",
            "Claude Code is signed out, so its agents wait. Sign in (Sign-ins shows how), \
             then Check now."
        )
    );
    assert!(d.client.messages(d.agent, 0).await.unwrap().is_empty());
    assert!(
        !dir.join("unset-names").exists(),
        "fake-claude ran; log:\n{}",
        d.daemon.log_text()
    );
    let log = d.daemon.stop_for_its_whole_log().await;
    for held in ["A1_WS_UNSET_TOKEN", "CLAUDE_CODE_OAUTH_TOKEN", "5ecret"] {
        assert!(!log.contains(held), "{held:?} is in the log:\n{log}");
    }
}

// A variable of `[agent_env]` that is no sign-in variable of Claude Code and
// does not resolve reads `unknown` and holds nothing: the message is refused
// as an unresolved environment, A1's sentence naming the variable, and the
// agent is never started. The test waits for the row to read `unknown`, so
// the start's check has ended when the message goes.
#[cfg(unix)]
#[tokio::test]
async fn a_message_is_refused_for_an_unresolved_variable_that_is_no_sign_in_and_holds_nothing() {
    use smithagents_core::sign_ins::SignInState;
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let env = sign_in_env(dir, "tool");
    assert!(env.iter().all(|(name, _)| *name != "A1_WS_UNSET_TOOL"));
    let mut d = unresolved_daemon(
        dir,
        "tool",
        "[agent_env]\nA1_WS_SOME_TOOL_TOKEN = { env = \"A1_WS_UNSET_TOOL\" }\n",
    )
    .await;
    poll_until_claude_reads(&d.client, &d.daemon, SignInState::Unknown).await;

    let (status, code, message) = refusal_of(&d.client, d.agent).await;
    assert_eq!(
        (status, code.as_str(), message.as_str()),
        (
            409,
            "agent_env_unresolved",
            "the agent's environment could not be put together: A1_WS_SOME_TOOL_TOKEN \
             (the variable A1_WS_UNSET_TOOL is not set). See Settings, Secrets."
        )
    );
    assert!(d.client.messages(d.agent, 0).await.unwrap().is_empty());
    assert!(
        !dir.join("tool-names").exists(),
        "fake-claude ran; log:\n{}",
        d.daemon.log_text()
    );
    let log = d.daemon.stop_for_its_whole_log().await;
    assert!(
        log.contains("the agent's environment could not be put together"),
        "{log}"
    );
    for held in ["A1_WS_SOME_TOOL_TOKEN", "A1_WS_UNSET_TOOL", "5ecret"] {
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
        .env("SMITHAGENTS_NO_SANDBOX_LOOKUP", "1")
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
            .env("SMITHAGENTS_NO_SANDBOX_LOOKUP", "1")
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

#[test]
fn every_test_has_sandbox_lookup_taken_away() {
    assert_eq!(
        std::env::var_os("SMITHAGENTS_NO_SANDBOX_LOOKUP").as_deref(),
        Some(OsStr::new("1")),
        "`.cargo/config.toml`'s [env] sets SMITHAGENTS_NO_SANDBOX_LOOKUP to 1 for every test, so no daemon a test starts looks a sandbox tool up"
    );
}

// Every program a test starts inherits cargo's `[env]`, the four switches
// among them (SMITHAGENTS_NO_PROGRAM_LOOKUP, SMITHAGENTS_NO_MISE_INSTALL,
// SMITHAGENTS_NO_ENGINE_LOOKUP and SMITHAGENTS_NO_SANDBOX_LOOKUP), unless its
// environment is cleared. Each file that clears one is named here with, in a
// word, how the four switches still reach a daemon it starts, so that the next
// one is not missed.
#[test]
fn every_cleared_environment_keeps_both_switches() {
    const KEPT: [(&str, &str); 7] = [
        (
            "crates/server/src/git/clone_tests.rs",
            "a test's own git under a scratch HOME, no daemon of the build",
        ),
        (
            "crates/server/tests/common/clone.rs",
            "a test's own git under a scratch HOME, no daemon of the build",
        ),
        (
            "crates/smithagentsd/tests/daemon_process.rs",
            "spawn_in_env sets them",
        ),
        (
            "crates/server/src/child_env.rs",
            "an agent's process, the container engine's or a sandbox tool's, no daemon",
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
    let ended = send_turn(&client, &first, agent.id, "hello").await;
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

// --------------------------------- the sign-in service is the agents' source

/// A home at `<dir>/<name>-home` (0700) whose stored record assigns Claude
/// Code `choice`, written before any daemon starts: the service reads the
/// record once, when it first needs it.
#[cfg(unix)]
async fn home_with_a_choice(
    dir: &Path,
    name: &str,
    choice: smithagents_core::sign_ins::SignInChoice,
) -> PathBuf {
    use smithagents_server::sign_ins::assignment::Assignment;
    use smithagents_server::sign_ins::record::SignInsRecord;
    use std::os::unix::fs::PermissionsExt;
    let paths = Paths {
        home: dir.join(format!("{name}-home")),
    };
    paths
        .ensure_dirs()
        .unwrap_or_else(|e| panic!("makes the home: {e}"));
    std::fs::set_permissions(&paths.home, std::fs::Permissions::from_mode(0o700))
        .unwrap_or_else(|e| panic!("makes the home private: {e}"));
    let store = Store::open(&paths.db_path())
        .await
        .unwrap_or_else(|e| panic!("opens the store: {e}"));
    let mut record = SignInsRecord::default();
    let assigned = Assignment {
        choice,
        ..Assignment::default()
    };
    record.set_assignment(AgentProgram::ClaudeCode, &assigned);
    let record = serde_json::to_value(&record).unwrap_or_else(|e| panic!("writes the record: {e}"));
    store
        .set_setting("sign_ins", &record)
        .await
        .unwrap_or_else(|e| panic!("stores the record: {e}"));
    paths.home
}

#[cfg(unix)]
#[tokio::test]
async fn the_real_daemon_asks_the_sign_in_service_for_each_turns_environment() {
    use smithagents_core::sign_ins::SignInChoice;
    use std::os::unix::fs::PermissionsExt;
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let home = home_with_a_choice(dir, "own", SignInChoice::OwnFolder).await;
    let env = sign_in_env(dir, "own");
    assert!(
        env.iter()
            .any(|(name, value)| *name == "ANTHROPIC_API_KEY" && !value.is_empty()),
        "the daemon is started with a credential of its own"
    );
    let no_git = dir.join("no-such-git");
    let mut daemon = Daemon::spawn_in_env(
        dir,
        "own",
        &home,
        &["--git-bin", no_git.to_str().unwrap()],
        &env,
    );

    one_turn(&mut daemon, &home, &dir.join("own-folder")).await;

    // The agent's process got the daemon's own folder, and none of the
    // daemon's own sign-in variables.
    let names = recorded_names(&dir.join("own-names"));
    assert!(
        names.iter().any(|n| n == "CLAUDE_CONFIG_DIR"),
        "no folder in {names:?}; log:\n{}",
        daemon.log_text()
    );
    for held in ["ANTHROPIC_API_KEY", "CLAUDE_CODE_USE_BEDROCK"] {
        assert!(!names.iter().any(|n| n == held), "{held} reached the agent");
    }
    let mode = std::fs::metadata(home.join("claude-config"))
        .unwrap_or_else(|e| panic!("the folder was not made: {e}"))
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o700);
    // Its path is in no line the daemon logged.
    let log = daemon.stop_for_its_whole_log().await;
    assert!(!log.contains("claude-config"), "{log}");
}

#[cfg(unix)]
#[tokio::test]
async fn the_service_sets_a_hold_in_the_store_the_daemon_keeps() {
    use smithagents_core::program::HoldReason;
    use smithagents_core::sign_ins::SignInChoice;
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    // Assigned from Secrets, with no variable in `[agent_env]`: gone.
    let home = home_with_a_choice(dir, "gone", SignInChoice::Secrets).await;
    let env = sign_in_env(dir, "gone");
    let no_git = dir.join("no-such-git");
    let flags = ["--git-bin", no_git.to_str().unwrap()];
    let mut first = Daemon::spawn_in_env(dir, "first", &home, &flags, &env);
    let info = first.wait_for_lockfile(&home).await;
    let client = smithagents_client::Client::new(&info);
    let folder = dir.join("gone-folder");
    std::fs::create_dir(&folder).unwrap();
    let repo = client
        .add_repo(&folder, AddSourceControl::None)
        .await
        .unwrap();
    let agent = client.create_agent(repo.id).await.unwrap();

    // The first message meets no hold: the guard makes it, and refuses.
    match client.send_message(agent.id, "hello").await {
        Err(ClientError::Api { status, code, .. }) => {
            assert_eq!((status, code.as_str()), (409, "program_held"));
        }
        other => panic!(
            "expected a refusal, got {other:?}; log:\n{}",
            first.log_text()
        ),
    }
    assert!(
        !dir.join("gone-names").exists(),
        "fake-claude ran; log:\n{}",
        first.log_text()
    );
    let held = claude_hold(&client)
        .await
        .unwrap_or_else(|e| panic!("{e}; log:\n{}", first.log_text()));
    assert_eq!(held.reason, HoldReason::Gone);
    let log = first.stop_for_its_whole_log().await;
    assert!(
        !log.contains("found in Secrets"),
        "no sentence in the log:\n{log}"
    );

    // The row is in the store the daemon keeps, and comes back.
    let store = Store::open(&Paths { home: home.clone() }.db_path())
        .await
        .unwrap();
    let rows = store.program_holds().await.unwrap();
    assert_eq!(
        rows.iter()
            .map(|(program, hold)| (*program, hold.reason, hold.under.is_some()))
            .collect::<Vec<_>>(),
        [(AgentProgram::ClaudeCode, HoldReason::Gone, true)]
    );
    drop(store);
    let mut second = Daemon::spawn_in_env(dir, "second", &home, &flags, &env);
    let info = second.wait_for_lockfile(&home).await;
    let client = smithagents_client::Client::new(&info);
    let again = claude_hold(&client)
        .await
        .unwrap_or_else(|e| panic!("{e}; log:\n{}", second.log_text()));
    assert_eq!(
        again.reason,
        HoldReason::Gone,
        "log:\n{}",
        second.log_text()
    );
}

// ------------------------------- the sign-in assignment on real daemons
//
// Each daemon below is a real `smithagentsd` over a home of its own, with
// fake-claude as its `--claude-bin`, no agy and no Codex, and the guard
// variables `spawn_in_env` sets; its environment is built whole. What
// `claude auth status` answers is a file the test writes (`<name>-status`),
// and the stand-in records what its `auth` runs and its turns were given.

/// What `auth status` says under the daemon's own folder: a login with an
/// account, and a made-up token the daemon never reads.
#[cfg(unix)]
const OWN_FOLDER_SIGNED_IN: &str = r#"{"loggedIn":true,"authMethod":"claude.ai","email":"dev@build.example","orgName":"Example Org","subscriptionType":"max","token":"LEAK-5ecret"}"#;
/// What it says for a token that is assigned.
#[cfg(unix)]
const TOKEN_SIGNED_IN: &str = r#"{"loggedIn":true,"authMethod":"oauth_token"}"#;
/// A turn Claude Code ends with a refused sign-in (a 401).
#[cfg(unix)]
const AUTH_FAILED_TURN: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../server/tests/fixtures/claude_stream_auth_failed.jsonl"
);
/// The sentence of a hold for an assignment whose pointer is gone.
#[cfg(unix)]
const GONE_SENTENCE: &str = "the sign-in assigned to Claude Code cannot be found in Secrets, so its agents wait. Check that the secrets file can be read, assign one again in Sign-ins, or choose the machine's own sign-in there.";

/// A real daemon of these proofs, its client and what it was started with,
/// so it can be stopped and started again over the same home.
#[cfg(unix)]
struct Proof {
    dir: PathBuf,
    name: String,
    home: PathBuf,
    flags: Vec<String>,
    env: Vec<(&'static str, std::ffi::OsString)>,
    starts: usize,
    daemon: Daemon,
    info: DaemonInfo,
    client: smithagents_client::Client,
}

/// `path` as text; a test's folders are all text.
#[cfg(unix)]
fn text_of(path: &Path) -> String {
    path.to_str()
        .unwrap_or_else(|| panic!("a path that is not text"))
        .to_owned()
}

/// `path`, canonical (a temporary folder can be a link).
#[cfg(unix)]
fn canonical(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

/// The real `git`'s path, for a daemon whose agents work in worktrees.
#[cfg(unix)]
fn real_git() -> PathBuf {
    let out = Command::new("sh")
        .args(["-c", "command -v git"])
        .output()
        .unwrap_or_else(|e| panic!("looking git up: {e}"));
    let path = String::from_utf8_lossy(&out.stdout).trim().to_owned();
    assert!(path.starts_with('/'), "no git found: {path:?}");
    PathBuf::from(path)
}

/// Starts the daemon of `proof`'s fields, once more, and waits until it
/// serves.
#[cfg(unix)]
async fn launch(
    dir: &Path,
    name: &str,
    starts: usize,
    home: &Path,
    flags: &[String],
    env: &[(&'static str, std::ffi::OsString)],
) -> (Daemon, DaemonInfo, smithagents_client::Client) {
    let flags: Vec<&str> = flags.iter().map(String::as_str).collect();
    let mut daemon = Daemon::spawn_in_env(dir, &format!("{name}-{starts}"), home, &flags, env);
    let info = daemon.wait_for_lockfile(home).await;
    let client = smithagents_client::Client::new(&info);
    (daemon, info, client)
}

#[cfg(unix)]
impl Proof {
    /// A file of the stand-in or of the test, `<dir>/<name>-<what>`.
    fn file_of(dir: &Path, name: &str, what: &str) -> PathBuf {
        dir.join(format!("{name}-{what}"))
    }

    fn file(&self, what: &str) -> PathBuf {
        Proof::file_of(&self.dir, &self.name, what)
    }

    /// Starts a daemon over `home` (git is `git`, or none), given `settings`
    /// of its environment on top of the common one. `auth status` answers
    /// [`OWN_FOLDER_SIGNED_IN`] until a test says otherwise.
    async fn start(
        dir: &Path,
        name: &str,
        home: &Path,
        git: Option<&Path>,
        settings: &[(&'static str, std::ffi::OsString)],
    ) -> Proof {
        let file = |what: &str| Proof::file_of(dir, name, what);
        let control = file("control");
        std::fs::create_dir_all(&control).unwrap_or_else(|e| panic!("the control folder: {e}"));
        let status = file("status");
        if !status.exists() {
            std::fs::write(&status, OWN_FOLDER_SIGNED_IN)
                .unwrap_or_else(|e| panic!("the status file: {e}"));
        }
        let mut env = sign_in_env(dir, name);
        env.extend([
            ("FAKE_CLAUDE_AUTH_STATUS_FILE", status.into_os_string()),
            ("FAKE_CLAUDE_AUTH_LOG", file("auth-log").into_os_string()),
            (
                "FAKE_CLAUDE_AUTH_FOLDER_LOG",
                file("auth-folders").into_os_string(),
            ),
            (
                "FAKE_CLAUDE_AUTH_ENV_NAMES_FILE",
                file("auth-names").into_os_string(),
            ),
            ("FAKE_CLAUDE_CONTROL_DIR", control.into_os_string()),
            (
                "FAKE_CLAUDE_ENV_VALUES",
                "CLAUDE_CONFIG_DIR CLAUDE_CODE_OAUTH_TOKEN".into(),
            ),
        ]);
        env.extend(settings.iter().cloned());
        let no_git = dir.join("no-such-git");
        let mut flags = vec![
            "--git-bin".to_owned(),
            text_of(git.unwrap_or(no_git.as_path())),
        ];
        flags.extend(
            smithagents_test_support::no_agy_or_codex(dir)
                .iter()
                .map(|flag| flag.to_string_lossy().into_owned()),
        );
        let (daemon, info, client) = launch(dir, name, 0, home, &flags, &env).await;
        Proof {
            dir: dir.to_owned(),
            name: name.to_owned(),
            home: home.to_owned(),
            flags,
            env,
            starts: 0,
            daemon,
            info,
            client,
        }
    }

    /// What `auth status` answers from now on.
    fn says(&self, status: &str) {
        std::fs::write(self.file("status"), status)
            .unwrap_or_else(|e| panic!("the status file: {e}"));
    }

    /// From now on a turn plays `fixture`.
    fn plays(&self, fixture: &str) {
        std::fs::write(self.file("control").join("fixture"), fixture)
            .unwrap_or_else(|e| panic!("the fixture file: {e}"));
    }

    /// The lines of one of the stand-in's files; none when it is not there.
    fn lines_of(&self, what: &str) -> Vec<String> {
        std::fs::read_to_string(self.file(what))
            .map(|text| text.lines().map(str::to_owned).collect())
            .unwrap_or_default()
    }

    /// Until the stand-in's file `what` has `at_least` lines.
    async fn wait_for_lines(&self, what: &str, at_least: usize) {
        let deadline = Instant::now() + PATIENCE;
        while self.lines_of(what).len() < at_least {
            assert!(
                Instant::now() < deadline,
                "{what} never had {at_least} lines; log:\n{}",
                self.daemon.log_text()
            );
            tokio::time::sleep(POLL).await;
        }
    }

    /// Claude Code's row as the daemon shows it now.
    async fn row_now(&self) -> smithagents_core::sign_ins::SignIn {
        let overview = self
            .client
            .sign_ins()
            .await
            .unwrap_or_else(|e| panic!("the sign-ins could not be read: {e}"));
        overview
            .sign_ins
            .into_iter()
            .find(|row| row.id == "agents:claude_code")
            .unwrap_or_else(|| panic!("no row for Claude Code"))
    }

    /// Claude Code's row once no check of it is running and `ok` says yes.
    async fn row_where(
        &self,
        what: &str,
        ok: impl Fn(&smithagents_core::sign_ins::SignIn) -> bool,
    ) -> smithagents_core::sign_ins::SignIn {
        let deadline = Instant::now() + PATIENCE;
        loop {
            let row = self.row_now().await;
            if !row.checking && ok(&row) {
                return row;
            }
            assert!(
                Instant::now() < deadline,
                "the row never read as: {what}; log:\n{}",
                self.daemon.log_text()
            );
            tokio::time::sleep(POLL).await;
        }
    }

    /// Claude Code's hold, if it has one.
    async fn hold(&self) -> Option<smithagents_core::program::ProgramHold> {
        let status = self
            .client
            .programs()
            .await
            .unwrap_or_else(|e| panic!("the programs could not be read: {e}"));
        status.programs[0].hold.clone()
    }

    /// Until Claude Code's hold has the reason `want` (`None`: no hold).
    async fn hold_is(&self, want: Option<smithagents_core::program::HoldReason>) {
        let deadline = Instant::now() + PATIENCE;
        loop {
            let held = self.hold().await.map(|hold| hold.reason);
            if held == want {
                return;
            }
            assert!(
                Instant::now() < deadline,
                "the hold is {held:?}, not {want:?}; log:\n{}",
                self.daemon.log_text()
            );
            tokio::time::sleep(POLL).await;
        }
    }

    /// An agent in a plain folder of the test's own.
    async fn new_agent(&self) -> AgentId {
        let folder = self.file("folder");
        std::fs::create_dir(&folder).unwrap_or_else(|e| panic!("the folder: {e}"));
        let plain = self
            .client
            .add_repo(&folder, AddSourceControl::None)
            .await
            .unwrap_or_else(|e| panic!("the repository: {e}"));
        self.client
            .create_agent(plain.id)
            .await
            .unwrap_or_else(|e| panic!("the agent: {e}"))
            .id
    }

    /// A message to `agent`, and its turn run to the end.
    async fn turn(&self, agent: AgentId) -> Agent {
        send_turn(&self.client, &self.daemon, agent, "hello").await
    }

    /// Stops the daemon for its signal and answers its whole log.
    async fn stop(&mut self) -> String {
        self.daemon.stop_for_its_whole_log().await
    }

    /// Starts the daemon again over the same home, and waits until it
    /// serves. The daemon was stopped first.
    async fn start_again(&mut self) {
        self.starts += 1;
        let (daemon, info, client) = launch(
            &self.dir,
            &self.name,
            self.starts,
            &self.home,
            &self.flags,
            &self.env,
        )
        .await;
        self.daemon = daemon;
        self.info = info;
        self.client = client;
    }
}

/// `secrets.toml` of a home of these proofs, whose `[agent_env]` gives
/// `CLAUDE_CODE_OAUTH_TOKEN` from the daemon's own `A1_WS_ONE_TOKEN`.
#[cfg(unix)]
const TOKEN_IN_THE_FILE: &str =
    "[agent_env]\nCLAUDE_CODE_OAUTH_TOKEN = { env = \"A1_WS_ONE_TOKEN\" }\n";

#[cfg(unix)]
const CLAUDE_ROW: &str = "agents:claude_code";

// Two daemons on one computer, each given the same made-up key and token in
// its environment, each assigned its own folder: each one's check and each
// one's turn ran with the folder under its own home and with neither key.
#[cfg(unix)]
#[tokio::test]
async fn two_daemons_two_homes_each_check_and_turn_ran_with_its_own_folder_and_neither_inherited_a_key(
) {
    use smithagents_core::sign_ins::{SignInChoice, SignInState};
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let made_up = [
        ("ANTHROPIC_API_KEY", "k-1".into()),
        ("CLAUDE_CODE_OAUTH_TOKEN", "t-1".into()),
    ];
    let mut proofs = Vec::new();
    for name in ["a", "b"] {
        let home = home_with_secrets(dir, name, "");
        proofs.push(Proof::start(dir, name, &home, None, &made_up).await);
    }
    for p in &proofs {
        // The start's check ran before anything is assigned, under the
        // machine's own sign-in: what the stand-in recorded of it is cut
        // here, so what is read below is what came after the assignment.
        p.row_where("the start's check ended", |row| {
            row.state != SignInState::Unchecked
        })
        .await;
        // (And it shows the record can hold a key: under the machine's
        // sign-in the daemon's own are inherited.)
        assert!(
            p.lines_of("auth-names")
                .iter()
                .any(|name| name == "ANTHROPIC_API_KEY"),
            "the start's check ran without the daemon's own key"
        );
        std::fs::remove_file(p.file("auth-folders")).unwrap_or_else(|e| panic!("the log: {e}"));
        let assigned = p
            .client
            .assign_agents(
                AgentProgram::ClaudeCode,
                SignInChoice::OwnFolder,
                Some("Max (personal)"),
                None,
            )
            .await;
        assigned.unwrap_or_else(|e| panic!("{e}; log:\n{}", p.daemon.log_text()));
        // The route's own check, then the turn, then a person's check.
        p.wait_for_lines("auth-folders", 1).await;
        p.row_where("signed in under its folder", |row| {
            row.state == SignInState::SignedIn
                && row
                    .agents
                    .as_ref()
                    .is_some_and(|agents| agents.choice == SignInChoice::OwnFolder)
        })
        .await;
        let agent = p.new_agent().await;
        assert_eq!(p.turn(agent).await.state, AgentState::Done);
        p.client
            .check_sign_ins(Some(CLAUDE_ROW))
            .await
            .unwrap_or_else(|e| panic!("{e}; log:\n{}", p.daemon.log_text()));
        p.wait_for_lines("auth-folders", 2).await;
        p.row_where("checked again", |row| row.state == SignInState::SignedIn)
            .await;
    }

    assert_ne!(proofs[0].home, proofs[1].home);
    let folders: Vec<PathBuf> = proofs
        .iter()
        .map(|p| canonical(&p.home.join("claude-config")))
        .collect();
    assert_ne!(folders[0], folders[1]);
    for (p, own) in proofs.iter().zip(&folders) {
        // Every `auth` run after the assignment had this daemon's folder,
        // and no other; so did the turn.
        let seen: std::collections::HashSet<PathBuf> = p
            .lines_of("auth-folders")
            .iter()
            .map(|line| canonical(Path::new(line)))
            .collect();
        assert_eq!(seen, std::collections::HashSet::from([own.clone()]));
        let turn = p.lines_of("values");
        let folder = turn
            .iter()
            .find_map(|line| line.strip_prefix("CLAUDE_CONFIG_DIR="))
            .unwrap_or_else(|| panic!("the turn had no folder: {} lines", turn.len()));
        assert_eq!(canonical(Path::new(folder)), *own);
        assert_eq!(turn.len(), 1, "only the folder was asked for and given");
        // Neither the check's environment nor the turn's held either key.
        for what in ["auth-names", "names"] {
            let names = p.lines_of(what);
            assert!(!names.is_empty(), "{what} was not written");
            for key in ["ANTHROPIC_API_KEY", "CLAUDE_CODE_OAUTH_TOKEN"] {
                assert!(!names.iter().any(|n| n == key), "{key} in {what}");
            }
        }
    }
}

// Five intents queued behind a limit of one: the first one's turn is
// refused, which holds the program, and the other four wait: no agent, no
// worktree, no branch and no start error, still `Queued`. A message to the
// first agent is refused as held. Once a person's check finds the sign-in
// works, the hold lifts and the scheduler (woken by `programs_updated`
// alone) starts the next intent.
#[cfg(unix)]
#[tokio::test]
async fn five_queued_intents_one_refused_turn_the_other_four_wait_and_check_now_starts_the_next() {
    use smithagents_core::program::HoldReason;
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let (home, ids) = home_with_queued_intents(dir, json!({"queue_limit": 1}), None, 5, true).await;
    let git = real_git();
    let refused_turn = [("FAKE_CLAUDE_FIXTURE", AUTH_FAILED_TURN.into())];
    let p = Proof::start(dir, "queue", &home, Some(&git), &refused_turn).await;
    // The first turn is refused: the program is held, whatever else ran.
    p.hold_is(Some(HoldReason::Refused)).await;
    let first = p.client.get_intent(ids[0]).await.unwrap();
    let agent = first
        .agent_id
        .unwrap_or_else(|| panic!("the first intent made no agent: {:?}", first.state));
    assert_eq!(
        turn_ended(&p.client, &p.daemon, agent).await.state,
        AgentState::Dead,
        "log:\n{}",
        p.daemon.log_text()
    );

    // The other four wait, and keep waiting while the scheduler looks again.
    for _ in 0..2 {
        for id in &ids[1..] {
            let intent = p.client.get_intent(*id).await.unwrap();
            assert_eq!(
                (intent.state, intent.last_start_error, intent.agent_id),
                (IntentState::Queued, None, None)
            );
        }
        tokio::time::sleep(Duration::from_millis(600)).await;
    }
    assert_eq!(p.client.list_agents(true).await.unwrap().len(), 1);
    let folder = dir.join("folder");
    let worktrees = git_out(&folder, &["worktree", "list"]);
    assert_eq!(worktrees.lines().count(), 2, "main and one: {worktrees}");
    let branches = git_out(&folder, &["branch", "--format=%(refname:short)"]);
    assert_eq!(branches.lines().count(), 2, "main and one: {branches}");
    let (status, code, _) = refusal_of(&p.client, agent).await;
    assert_eq!((status, code.as_str()), (409, "program_held"));
    assert_eq!(
        p.hold().await.map(|hold| hold.reason),
        Some(HoldReason::Refused)
    );

    // The stand-in now plays a good turn; a person's check lifts the hold,
    // and the next intent starts with nothing else done.
    p.plays(HELLO_TURN);
    p.client
        .check_sign_ins(Some(CLAUDE_ROW))
        .await
        .unwrap_or_else(|e| panic!("{e}; log:\n{}", p.daemon.log_text()));
    p.hold_is(None).await;
    let deadline = Instant::now() + PATIENCE;
    while p.client.get_intent(ids[1]).await.unwrap().state == IntentState::Queued {
        assert!(
            Instant::now() < deadline,
            "the next intent never started; log:\n{}",
            p.daemon.log_text()
        );
        tokio::time::sleep(POLL).await;
    }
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

/// Makes Strands Box the stored default sandbox, so nothing is left unwanted.
async fn want_strands_box(client: &smithagents_client::Client) {
    let mut defaults = client
        .agent_defaults()
        .await
        .unwrap_or_else(|e| panic!("defaults: {e}"));
    defaults.isolation.sandbox.default = Some(smithagents_core::sandbox::SandboxKind::StrandsBox);
    client
        .set_agent_defaults(defaults)
        .await
        .unwrap_or_else(|e| panic!("save: {e}"));
}

/// Strands Box's line of the programs status.
fn strands_box_status(
    programs: &smithagents_core::program::ProgramsStatus,
) -> smithagents_core::sandbox::SandboxStatus {
    programs
        .sandboxes
        .iter()
        .find(|s| s.provider == smithagents_core::sandbox::SandboxKind::StrandsBox)
        .cloned()
        .unwrap_or_else(|| panic!("no Strands Box in the programs status: {programs:?}"))
}

fn strands_box_state(programs: &smithagents_core::program::ProgramsStatus) -> &'static str {
    strands_box_status(programs).state.word()
}

// Under the sandbox guard a daemon given no `--box-bin` runs no `box` from its
// `PATH`: a canary named box, first on the daemon's `PATH`, is never run (its
// run would leave the marker). The test after it, the positive control, gives
// the same daemon a stand-in through the flag.
#[tokio::test]
async fn under_the_sandbox_guard_a_daemon_runs_no_box_from_its_path() {
    use smithagents_server::sandbox::NO_SANDBOX_LOOKUP;
    use std::os::unix::fs::PermissionsExt;

    assert_eq!(
        std::env::var_os(NO_SANDBOX_LOOKUP).as_deref(),
        Some(OsStr::new("1")),
        "{NO_SANDBOX_LOOKUP} is 1 in every program cargo runs here \
         (.cargo/config.toml): run the tests through cargo"
    );
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let bin = tmp.path().join("bin");
    std::fs::create_dir(&bin).unwrap();
    let marker = tmp.path().join("box.ran");
    let marker_text = marker.to_str().unwrap();
    assert!(
        !marker_text.contains('\''),
        "a path with a quote: {marker_text}"
    );
    let canary = bin.join("box");
    std::fs::write(
        &canary,
        format!("#!/bin/sh\n[ -z \"$STAND_IN_WARM_UP\" ] || exit 0\n: > '{marker_text}'\n"),
    )
    .unwrap();
    std::fs::set_permissions(&canary, std::fs::Permissions::from_mode(0o755)).unwrap();
    let path =
        std::env::join_paths([bin.as_path(), Path::new("/usr/bin"), Path::new("/bin")]).unwrap();
    // The person's home is a folder of the test's own: no real one is searched.
    let user = tmp.path().join("user");
    std::fs::create_dir(&user).unwrap();
    let mut daemon = Daemon::spawn_with_env(
        tmp.path(),
        "sandbox-guard",
        &home,
        &[],
        None,
        &[
            ("PATH", Some(path.as_os_str())),
            ("HOME", Some(user.as_os_str())),
        ],
    );
    let info = daemon.wait_for_lockfile(&home).await;
    let client = smithagents_client::Client::new(&info);
    want_strands_box(&client).await;
    let checked = client.check_programs().await.unwrap();
    assert_eq!(strands_box_state(&checked), "guarded");
    let programs = client.programs().await.unwrap();
    assert_eq!(strands_box_state(&programs), "guarded");
    let plugins = client.plugins().await.unwrap();
    let strands = plugins.iter().find(|p| p.id == "strands-box").unwrap();
    assert!(
        matches!(&strands.state, PluginState::NeedsSetup { commands, .. } if commands[0].reason == "not installed"),
        "{strands:?}"
    );
    assert!(!marker.exists(), "a box ran under the guard");
    let log = daemon.log_text();
    assert!(
        !log.contains(bin.to_str().unwrap()),
        "the log names the folder of the canary: {log}"
    );
}

#[tokio::test]
async fn with_box_bin_a_daemon_checks_fake_box_with_box_s_environment() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let fake = smithagents_test_support::FakeBox::new(&tmp.path().join("stand-in"));
    let file = fake.file().to_str().unwrap().to_owned();
    // The person's home is a folder of the test's own: no real one is searched.
    let user = tmp.path().join("user");
    std::fs::create_dir(&user).unwrap();
    let mut daemon = Daemon::spawn_with_env(
        tmp.path(),
        "box-bin",
        &home,
        &["--box-bin", &file],
        None,
        &[
            ("HOME", Some(user.as_os_str())),
            ("SSH_AUTH_SOCK", Some(OsStr::new("/path/to/agent.sock"))),
            ("AWS_SECRET_ACCESS_KEY", Some(OsStr::new("LEAK-aws-5ecret"))),
        ],
    );
    let info = daemon.wait_for_lockfile(&home).await;
    let client = smithagents_client::Client::new(&info);
    want_strands_box(&client).await;
    let programs = client.check_programs().await.unwrap();
    // What the machine the test runs on allows: Strands Box runs on Apple
    // silicon with macOS 15 or later, or on Linux.
    let supported = smithagents_server::sandbox::machine::Machine::here()
        .runs(smithagents_core::sandbox::SandboxKind::StrandsBox);
    if !supported {
        assert_eq!(strands_box_state(&programs), "unsupported_machine");
        assert!(
            fake.calls().is_empty(),
            "box ran on a machine it is refused"
        );
        return;
    }
    assert_eq!(strands_box_state(&programs), "ready");
    assert_eq!(
        strands_box_status(&programs).version.as_deref(),
        Some("0.3.3")
    );
    let calls = fake.calls();
    assert!(!calls.is_empty());
    for call in &calls {
        assert_eq!(call.args, ["--version"]);
        assert_eq!(
            (
                call.set["BOX_TELEMETRY"].as_str(),
                call.set["DO_NOT_TRACK"].as_str()
            ),
            ("0", "1")
        );
        assert!(
            Path::new(&call.set["HOME"]).starts_with(&home),
            "{:?}",
            call.set
        );
        assert!(
            !call
                .env
                .iter()
                .any(|n| n == "SSH_AUTH_SOCK" || n == "AWS_SECRET_ACCESS_KEY"),
            "{:?}",
            call.env
        );
    }
    let recorded = std::fs::read_to_string(fake.dir().join("calls.log")).unwrap();
    assert!(!recorded.contains("LEAK-"), "{recorded}");
    let log = daemon.log_text();
    for kept_out in ["LEAK-", file.as_str()] {
        assert!(!log.contains(kept_out), "the log holds {kept_out}: {log}");
    }
}

// A profile of an agent with no row, left in the daemon's box home, is
// deleted by the sweep the daemon runs at its start, with the stand-in the
// flag names.
#[tokio::test]
async fn a_daemon_deletes_a_box_profile_no_agent_owns_at_its_start() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let name = "sa-0123456789ab";
    let profile = home.join("box/profiles").join(name);
    std::fs::create_dir_all(&profile).unwrap();
    std::fs::write(profile.join("profile.toml"), "packs = []\n").unwrap();
    let fake = smithagents_test_support::FakeBox::new(&tmp.path().join("stand-in"));
    let file = fake.file().to_str().unwrap().to_owned();
    let user = tmp.path().join("user");
    std::fs::create_dir(&user).unwrap();
    let mut daemon = Daemon::spawn_with_env(
        tmp.path(),
        "box-sweep",
        &home,
        &["--box-bin", &file],
        None,
        &[("HOME", Some(user.as_os_str()))],
    );
    daemon.wait_for_lockfile(&home).await;
    let deadline = Instant::now() + PATIENCE;
    loop {
        let deleted = fake
            .calls()
            .iter()
            .any(|call| call.args == ["profile", "delete", name, "--no-ask"]);
        if deleted && !profile.exists() {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "the profile was not deleted; calls {:?}; log:\n{}",
            fake.calls()
                .iter()
                .map(|c| c.args.clone())
                .collect::<Vec<_>>(),
            daemon.log_text()
        );
        tokio::time::sleep(POLL).await;
    }
    let log = daemon.log_text();
    assert!(
        !log.contains(&file),
        "the log names the stand-in's file: {log}"
    );
}

/// Makes Docker Sandboxes the stored default sandbox, so nothing is left
/// unwanted.
async fn want_docker_sandboxes(client: &smithagents_client::Client) {
    let mut defaults = client
        .agent_defaults()
        .await
        .unwrap_or_else(|e| panic!("defaults: {e}"));
    defaults.isolation.sandbox.default =
        Some(smithagents_core::sandbox::SandboxKind::DockerSandboxes);
    client
        .set_agent_defaults(defaults)
        .await
        .unwrap_or_else(|e| panic!("save: {e}"));
}

/// Docker Sandboxes' line of the programs status.
fn docker_sandboxes_status(
    programs: &smithagents_core::program::ProgramsStatus,
) -> smithagents_core::sandbox::SandboxStatus {
    programs
        .sandboxes
        .iter()
        .find(|s| s.provider == smithagents_core::sandbox::SandboxKind::DockerSandboxes)
        .cloned()
        .unwrap_or_else(|| panic!("no Docker Sandboxes in the programs status: {programs:?}"))
}

// Under the sandbox guard a daemon given no `--sbx-bin` runs no `sbx` from its
// `PATH`: a canary named sbx, first on the daemon's `PATH`, is never run (its
// run would leave the marker). The test after it, the positive control, gives
// the same daemon a stand-in through the flag.
#[tokio::test]
async fn under_the_sandbox_guard_a_daemon_runs_no_sbx_from_its_path() {
    use smithagents_server::sandbox::NO_SANDBOX_LOOKUP;
    use std::os::unix::fs::PermissionsExt;

    assert_eq!(
        std::env::var_os(NO_SANDBOX_LOOKUP).as_deref(),
        Some(OsStr::new("1")),
        "{NO_SANDBOX_LOOKUP} is 1 in every program cargo runs here \
         (.cargo/config.toml): run the tests through cargo"
    );
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let bin = tmp.path().join("bin");
    std::fs::create_dir(&bin).unwrap();
    let marker = tmp.path().join("sbx.ran");
    let marker_text = marker.to_str().unwrap();
    assert!(
        !marker_text.contains('\''),
        "a path with a quote: {marker_text}"
    );
    let canary = bin.join("sbx");
    std::fs::write(
        &canary,
        format!("#!/bin/sh\n[ -z \"$STAND_IN_WARM_UP\" ] || exit 0\n: > '{marker_text}'\n"),
    )
    .unwrap();
    std::fs::set_permissions(&canary, std::fs::Permissions::from_mode(0o755)).unwrap();
    let path =
        std::env::join_paths([bin.as_path(), Path::new("/usr/bin"), Path::new("/bin")]).unwrap();
    let mut daemon = Daemon::spawn_with_env(
        tmp.path(),
        "sbx-guard",
        &home,
        &[],
        None,
        &[("PATH", Some(path.as_os_str()))],
    );
    let info = daemon.wait_for_lockfile(&home).await;
    let client = smithagents_client::Client::new(&info);
    want_docker_sandboxes(&client).await;
    let checked = client.check_programs().await.unwrap();
    assert_eq!(docker_sandboxes_status(&checked).state.word(), "guarded");
    let programs = client.programs().await.unwrap();
    assert_eq!(docker_sandboxes_status(&programs).state.word(), "guarded");
    let plugins = client.plugins().await.unwrap();
    let docker = plugins.iter().find(|p| p.id == "docker-sandboxes").unwrap();
    assert!(
        matches!(&docker.state, PluginState::NeedsSetup { commands, .. } if commands[0].reason == "not installed"),
        "{docker:?}"
    );
    assert!(!marker.exists(), "an sbx ran under the guard");
    let log = daemon.log_text();
    assert!(
        !log.contains(bin.to_str().unwrap()),
        "the log names the folder of the canary: {log}"
    );
}

#[tokio::test]
async fn with_sbx_bin_a_daemon_checks_fake_sbx_with_sbx_s_environment() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let fake = smithagents_test_support::FakeSbx::new(&tmp.path().join("stand-in"));
    let file = fake.file().to_str().unwrap().to_owned();
    let mut daemon = Daemon::spawn_with_env(
        tmp.path(),
        "sbx-bin",
        &home,
        &["--sbx-bin", &file],
        None,
        &[
            ("SSH_AUTH_SOCK", Some(OsStr::new("/path/to/agent.sock"))),
            ("DOCKER_PASSWORD", Some(OsStr::new("LEAK-docker-5ecret"))),
        ],
    );
    let info = daemon.wait_for_lockfile(&home).await;
    let client = smithagents_client::Client::new(&info);
    want_docker_sandboxes(&client).await;
    // First a machine signed out of Docker, whose check makes all three calls
    // (`--version`, `diagnose`, and `policy ls` for the reason), then a ready
    // one.
    fake.set(
        "diagnose",
        r#"{"version":"v0.55.0","checks":[{"id":"daemon","status":"fail"},{"id":"authentication","status":"skip"},{"id":"global-network-policy","status":"skip"}]}"#,
    );
    fake.set(
        "policy-ls-err",
        "error: not signed in to Docker\n  try: sbx login\n",
    );
    let programs = client.check_programs().await.unwrap();
    let status = docker_sandboxes_status(&programs);
    assert_eq!(status.state.word(), "not_signed_in");
    assert_eq!(status.version.as_deref(), Some("0.55.0"));
    for control in ["diagnose", "policy-ls-err"] {
        std::fs::remove_file(fake.dir().join(control)).unwrap();
    }
    let programs = client.check_programs().await.unwrap();
    let status = docker_sandboxes_status(&programs);
    assert_eq!(status.state.word(), "ready");
    assert_eq!(status.version.as_deref(), Some("0.55.0"));
    // What the checks ask, and nothing else: each call is one of the three,
    // and all three were made. (How many times is the daemon's own business.)
    let calls = fake.calls();
    assert!(!calls.is_empty());
    let allowed = [
        "PATH",
        "HOME",
        "USER",
        "LOGNAME",
        "TMPDIR",
        "LANG",
        "XDG_CONFIG_HOME",
        "XDG_RUNTIME_DIR",
        "DBUS_SESSION_BUS_ADDRESS",
        "SBX_NO_TELEMETRY",
    ];
    let mut asked = Vec::new();
    for call in &calls {
        assert_eq!(call.args.first().map(String::as_str), Some("--no-input"));
        asked.push(call.args[1..].join(" "));
        assert_eq!(
            call.set.get("SBX_NO_TELEMETRY").map(String::as_str),
            Some("1")
        );
        // Less what the stand-in's shell sets itself.
        for name in call
            .env
            .iter()
            .filter(|n| !matches!(n.as_str(), "PWD" | "OLDPWD" | "SHLVL" | "_"))
        {
            assert!(allowed.contains(&name.as_str()), "{name} reached sbx");
        }
        assert!(
            !call
                .env
                .iter()
                .any(|n| n == "SSH_AUTH_SOCK" || n == "DOCKER_PASSWORD"),
            "{:?}",
            call.env
        );
    }
    let shapes = ["--version", "diagnose --format json", "policy ls"];
    for shape in &asked {
        assert!(shapes.contains(&shape.as_str()), "the check asked {shape}");
    }
    for shape in shapes {
        assert!(asked.iter().any(|a| a == shape), "no call of {shape}");
    }
    let recorded = std::fs::read_to_string(fake.dir().join("calls.log")).unwrap();
    assert!(!recorded.contains("LEAK-"), "{recorded}");
    let log = daemon.log_text();
    for kept_out in ["LEAK-", file.as_str()] {
        assert!(!log.contains(kept_out), "the log holds {kept_out}: {log}");
    }
}

// An agent's file whose agent has no row: the daemon's start sweeps its
// sandbox, and the file goes with it.
#[tokio::test]
async fn a_daemon_removes_a_sandbox_no_agent_owns_at_its_start() {
    use smithagents_server::sandbox::docker_sandboxes::name::sandbox_name;
    use smithagents_server::sandbox::docker_sandboxes::state::{self, AgentFile};

    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let paths = Paths { home: home.clone() };
    let fake = smithagents_test_support::FakeSbx::new(&tmp.path().join("stand-in"));
    let file = fake.file().to_str().unwrap().to_owned();
    let id = AgentId::new();
    let name = sandbox_name(&home, id);
    state::write(
        &paths,
        id,
        &AgentFile {
            name: name.clone(),
            repository: None,
            branch: None,
            last_fetch: None,
            moving_to: None,
            totals: None,
            placeholders: Vec::new(),
            secrets_held: false,
        },
    )
    .await
    .unwrap();
    let file_of_agent = state::file_of(&paths, id);
    assert!(file_of_agent.exists());
    let mut daemon = Daemon::spawn_with_env(
        tmp.path(),
        "sbx-sweep",
        &home,
        &["--sbx-bin", &file],
        None,
        &[],
    );
    daemon.wait_for_lockfile(&home).await;
    let deadline = Instant::now() + PATIENCE;
    while file_of_agent.exists() && Instant::now() < deadline {
        tokio::time::sleep(POLL).await;
    }
    assert!(
        !file_of_agent.exists(),
        "the file of an agent no row owns was kept; log:\n{}",
        daemon.log_text()
    );
    let removed: Vec<Vec<String>> = fake
        .calls()
        .into_iter()
        .filter(|call| call.word() == "rm")
        .map(|call| call.args)
        .collect();
    assert_eq!(
        removed,
        [["--no-input", "rm", "--force", name.as_str()].map(str::to_owned)],
        "the sweep's calls"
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
    start_container_daemon_with(tmp, name, setup, &[]).await
}

/// [`start_container_daemon`] with `extra` flags after the engine's.
async fn start_container_daemon_with(
    tmp: &Path,
    name: &str,
    setup: &ContainerSetup,
    extra: &[&str],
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
    let mut flags = vec!["--docker-bin", engine.as_str()];
    flags.extend_from_slice(extra);
    let mut daemon = Daemon::spawn_in_env(tmp, name, &setup.home, &flags, &env);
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

// ----------------------- the sign-in assignment on real daemons (continued)

// A turn's refusal under an assigned sign-in holds the program with its
// digest (`turn:`), and the hold is in the database the daemon keeps: a
// real restart brings it back, the row still reads `refused`, and the
// start's check that follows does not lift it. A changed assignment, with
// the check a person's change makes, lifts what then holds the program.
//
// The change is from `secrets` to `own_folder`, which the daemon refuses
// while `secrets.toml` still names the token (`sign_in_assigned_in_file`):
// the token is removed first, through A1's route, as a person would.
#[cfg(unix)]
#[tokio::test]
async fn the_hold_survives_a_restart_of_the_real_daemon_and_a_changed_assignment_with_its_check_lifts_it(
) {
    use smithagents_core::program::HoldReason;
    use smithagents_core::sign_ins::{SignInChoice, SignInState};
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let home = home_with_a_choice(dir, "hold", SignInChoice::Secrets).await;
    let file = home.join("secrets.toml");
    std::fs::write(&file, TOKEN_IN_THE_FILE).unwrap();
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600)).unwrap();
    }
    let settings = [("FAKE_CLAUDE_FIXTURE", AUTH_FAILED_TURN.into())];
    // A token is what `auth status` says from the first check on.
    std::fs::write(Proof::file_of(dir, "hold", "status"), TOKEN_SIGNED_IN).unwrap();
    let mut p = Proof::start(dir, "hold", &home, None, &settings).await;
    p.row_where("signed in with the token", |row| {
        row.state == SignInState::SignedIn
    })
    .await;

    // The turn is refused: held, as the turn's own hold.
    let agent = p.new_agent().await;
    assert_eq!(p.turn(agent).await.state, AgentState::Dead);
    p.hold_is(Some(HoldReason::Refused)).await;
    p.row_where("refused", |row| row.state == SignInState::Refused)
        .await;
    p.stop().await;
    let store = Store::open(&Paths { home: home.clone() }.db_path())
        .await
        .unwrap();
    let kept = store.program_holds().await.unwrap();
    drop(store);
    assert_eq!(kept.len(), 1);
    assert!(
        kept[0]
            .1
            .under
            .as_deref()
            .is_some_and(|u| u.starts_with("turn:")),
        "the hold was not the turn's"
    );

    // A real restart: the hold is there, the row reads it, and the check the
    // start makes (it finds a token) does not lift a turn's refusal.
    p.start_again().await;
    p.row_where("refused after the start's check", |row| {
        row.state == SignInState::Refused && row.checked_at.is_some()
    })
    .await;
    p.hold_is(Some(HoldReason::Refused)).await;
    let (status, code, _) = refusal_of(&p.client, agent).await;
    assert_eq!((status, code.as_str()), (409, "program_held"));

    // The assignment changes: the token goes, the folder is chosen, the
    // stand-in now says what a login under the folder says. With the token
    // gone the `secrets` choice names nothing: the program is held `gone`
    // in place of the turn's refusal, and that is the hold the assignment's
    // check lifts.
    p.client
        .remove_agent_variable("CLAUDE_CODE_OAUTH_TOKEN")
        .await
        .unwrap_or_else(|e| panic!("{e}; log:\n{}", p.daemon.log_text()));
    p.hold_is(Some(HoldReason::Gone)).await;
    p.says(OWN_FOLDER_SIGNED_IN);
    let assigned = p
        .client
        .assign_agents(
            AgentProgram::ClaudeCode,
            SignInChoice::OwnFolder,
            None,
            None,
        )
        .await;
    assigned.unwrap_or_else(|e| panic!("{e}; log:\n{}", p.daemon.log_text()));
    p.hold_is(None).await;
    p.row_where("signed in under the folder", |row| {
        row.state == SignInState::SignedIn
    })
    .await;
}

// A home from before this plan: a version 2 record with no assignment, and a
// token in `[agent_env]`. Every agents row is `machine`; the agents get
// exactly what they got (the token in, the daemon's own sign-in variables
// out). With the token gone the machine's own sign-in is the agents' again,
// and nothing holds (a message that runs shows it). "Keep it" assigns the
// token; when its pointer is then removed, the next message is refused with
// the gone sentence, with no check in between.
#[cfg(unix)]
#[tokio::test]
async fn a_home_from_before_this_plan_is_machine_for_every_program_and_its_agents_get_what_they_got(
) {
    use smithagents_core::secrets::PointerInput;
    use smithagents_core::sign_ins::{SignInChoice, SignInKind, SignInState};
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let home = home_with_secrets(dir, "old", TOKEN_IN_THE_FILE);
    {
        let store = Store::open(&Paths { home: home.clone() }.db_path())
            .await
            .unwrap();
        store
            .set_setting("sign_ins", &json!({"version": 2, "interval_mins": 15}))
            .await
            .unwrap();
    }
    std::fs::write(Proof::file_of(dir, "old", "status"), TOKEN_SIGNED_IN).unwrap();
    let p = Proof::start(dir, "old", &home, None, &[]).await;
    p.row_where("checked", |row| row.state != SignInState::Unchecked)
        .await;
    let overview = p.client.sign_ins().await.unwrap();
    let agents_rows: Vec<_> = overview
        .sign_ins
        .iter()
        .filter(|row| row.kind == SignInKind::Agents)
        .collect();
    let claude = agents_rows
        .iter()
        .find(|row| row.program == Some(AgentProgram::ClaudeCode));
    let claude = claude.and_then(|row| row.agents.as_ref().map(|agents| agents.choice));
    assert_eq!(claude, Some(SignInChoice::Machine), "Claude Code's row");
    for row in agents_rows {
        let choice = row.agents.as_ref().map(|agents| agents.choice);
        assert_eq!(choice, Some(SignInChoice::Machine), "{}", row.id);
    }
    // Every program as the daemon keeps it, whichever rows it lists.
    {
        let store = Store::open(&Paths { home: home.clone() }.db_path())
            .await
            .unwrap();
        let record = smithagents_server::sign_ins::record::load(&store).await;
        drop(store);
        for program in [
            AgentProgram::ClaudeCode,
            AgentProgram::Agy,
            AgentProgram::Codex,
        ] {
            let choice = record.assignment(program).choice;
            assert_eq!(choice, SignInChoice::Machine, "{program:?}");
        }
    }

    // What the agents get: the token from the file and the folder of no
    // one, and none of the daemon's own sign-in variables.
    let agent = p.new_agent().await;
    assert_eq!(p.turn(agent).await.state, AgentState::Done);
    assert_eq!(
        p.lines_of("values"),
        ["CLAUDE_CODE_OAUTH_TOKEN=fake-one-5ecret"]
    );
    let names = p.lines_of("names");
    for gone in [
        "ANTHROPIC_API_KEY",
        "CLAUDE_CODE_USE_BEDROCK",
        "CLAUDE_CONFIG_DIR",
    ] {
        assert!(!names.iter().any(|n| n == gone), "{gone} reached the agent");
    }
    assert!(names.iter().any(|n| n == "FAKE_CLAUDE_FIXTURE"));

    // The token goes: the machine's own sign-in is the agents' again, the
    // daemon's own variables are back in, and a message runs.
    p.client
        .remove_agent_variable("CLAUDE_CODE_OAUTH_TOKEN")
        .await
        .unwrap();
    assert_eq!(p.turn(agent).await.state, AgentState::Done);
    assert_eq!(p.hold().await, None);
    let again = p.lines_of("names");
    assert!(again.iter().any(|n| n == "ANTHROPIC_API_KEY"), "{again:?}");

    // "Keep it": the token is assigned (it is given back first); its pointer
    // is then removed, and the next message is refused as held at once.
    let pointer = PointerInput::Env {
        name: "A1_WS_ONE_TOKEN".into(),
    };
    p.client
        .set_agent_variable("CLAUDE_CODE_OAUTH_TOKEN", &pointer)
        .await
        .unwrap();
    let kept = p
        .client
        .assign_agents(AgentProgram::ClaudeCode, SignInChoice::Secrets, None, None)
        .await;
    kept.unwrap_or_else(|e| panic!("{e}; log:\n{}", p.daemon.log_text()));
    p.row_where("keeps the token", |row| {
        row.state == SignInState::SignedIn
            && row
                .agents
                .as_ref()
                .is_some_and(|agents| agents.choice == SignInChoice::Secrets)
    })
    .await;
    p.client
        .remove_agent_variable("CLAUDE_CODE_OAUTH_TOKEN")
        .await
        .unwrap();
    let (status, code, said) = refusal_of(&p.client, agent).await;
    assert_eq!((status, code.as_str()), (409, "program_held"));
    assert_eq!(said, GONE_SENTENCE);
}

/// The longest a read of the events socket takes, from the connection to the
/// silence that ends it.
#[cfg(unix)]
const EVENTS_DEADLINE: Duration = Duration::from_secs(5);

/// What the daemon's events socket still holds, as the text of each event,
/// read within [`EVENTS_DEADLINE`].
#[cfg(unix)]
fn retained_events(info: &DaemonInfo) -> Vec<String> {
    retained_events_within(info, EVENTS_DEADLINE)
}

/// What the events socket at `info` still holds. The socket is read by a
/// blocking client with a short read time-out: the retained events come at
/// once, and the first silence ends the read. The whole read has one
/// deadline, `within`: the connection and the handshake are timed (their
/// time-outs are set on the stream before the handshake), and a daemon that
/// never answers the upgrade, or keeps sending, fails the test with a fixed
/// sentence instead of holding it.
#[cfg(unix)]
fn retained_events_within(info: &DaemonInfo, within: Duration) -> Vec<String> {
    use std::net::{SocketAddr, TcpStream as StdTcpStream};
    use tokio_tungstenite::tungstenite::{client, Message};
    /// The silence that ends the read once the handshake is done.
    const SILENCE: Duration = Duration::from_millis(400);
    let deadline = Instant::now() + within;
    let mut request = format!("ws://127.0.0.1:{}/v1/events?since=0", info.port)
        .into_client_request()
        .unwrap_or_else(|e| panic!("the events request: {e}"));
    let bearer = format!("Bearer {}", info.token.expose());
    request.headers_mut().insert(
        "authorization",
        bearer.parse().unwrap_or_else(|e| panic!("the header: {e}")),
    );
    let address = SocketAddr::from(([127, 0, 0, 1], info.port));
    let tcp = StdTcpStream::connect_timeout(&address, within)
        .unwrap_or_else(|_| panic!("the events socket did not connect in time"));
    let left = deadline.saturating_duration_since(Instant::now());
    let left = Some(left.max(SILENCE));
    tcp.set_read_timeout(left)
        .and_then(|()| tcp.set_write_timeout(left))
        .unwrap_or_else(|e| panic!("the events socket's time-outs: {e}"));
    let (mut socket, _) =
        client(request, tcp).unwrap_or_else(|_| panic!("{EVENTS_HANDSHAKE_FAILED}"));
    socket
        .get_mut()
        .set_read_timeout(Some(SILENCE))
        .unwrap_or_else(|e| panic!("the events socket's read time-out: {e}"));
    let mut seen = Vec::new();
    // Any error ends the read: the time-out is the normal end.
    while let Ok(message) = socket.read() {
        assert!(
            Instant::now() < deadline,
            "the events socket was still sending at its deadline"
        );
        if let Message::Text(text) = message {
            seen.push(text.to_string());
        }
    }
    seen
}

/// What the events reader says when the upgrade is refused or never
/// answered.
#[cfg(unix)]
const EVENTS_HANDSHAKE_FAILED: &str = "the events socket's handshake failed or did not end in time";

// The events reader never holds the run: a socket that takes the connection
// and never answers the upgrade fails it within its deadline, with the
// reader's own sentence. (The listener is never accepted from: the kernel
// completes the connection and nothing ever answers.)
#[cfg(unix)]
#[test]
fn the_events_reader_fails_in_time_on_a_socket_that_never_answers() {
    use smithagents_core::daemon::DaemonToken;
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let info = DaemonInfo {
        pid: 0,
        port: listener.local_addr().unwrap().port(),
        token: DaemonToken::new("not-a-daemon"),
        version: String::new(),
        tls: None,
    };
    let started = Instant::now();
    let read = std::panic::catch_unwind(|| retained_events_within(&info, Duration::from_secs(1)));
    let took = started.elapsed();
    drop(listener);
    let said = match read {
        Ok(events) => panic!("the reader answered {} events", events.len()),
        Err(payload) => payload
            .downcast_ref::<String>()
            .cloned()
            .unwrap_or_default(),
    };
    assert_eq!(said, EVENTS_HANDSHAKE_FAILED);
    assert!(took < Duration::from_secs(4), "the reader took {took:?}");
}

/// Each of `needles` that `bytes` holds.
#[cfg(unix)]
fn found_in(bytes: &[u8], needles: &[&str]) -> Vec<String> {
    needles
        .iter()
        .filter(|needle| {
            bytes
                .windows(needle.len())
                .any(|window| window == needle.as_bytes())
        })
        .map(|needle| (*needle).to_owned())
        .collect()
}

// The plan-1 leak test, extended to the new surfaces. `auth status` answers
// a login (with a made-up token, an email, an organization and a
// subscription), writes a marker on stderr, and `auth logout` prints it on
// both streams; a folder is assigned with a label, a turn runs, the person
// signs out. Nothing the daemon answered, announced, logged or kept holds
// the marker, the account, the folder, the label or the hold's digest, but
// the places that are meant to: the overview holds the account and the
// folder, and the database holds the label (the settings) and the digest
// (the hold).
#[cfg(unix)]
#[tokio::test]
async fn nothing_a_check_a_turn_or_a_sign_out_printed_leaves_the_daemon() {
    use smithagents_core::program::HoldReason;
    use smithagents_core::sign_ins::{SignInChoice, SignInState};
    const LABEL: &str = "Max (personal)";
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let home = home_with_secrets(dir, "leak", "");
    let mut p = Proof::start(dir, "leak", &home, None, &[]).await;
    p.row_where("the start's check ended", |row| {
        row.state != SignInState::Unchecked
    })
    .await;
    let assigned = p
        .client
        .assign_agents(
            AgentProgram::ClaudeCode,
            SignInChoice::OwnFolder,
            Some(LABEL),
            None,
        )
        .await;
    assigned.unwrap_or_else(|e| panic!("{e}; log:\n{}", p.daemon.log_text()));
    p.wait_for_lines("auth-folders", 2).await;
    p.row_where("signed in under the folder", |row| {
        row.state == SignInState::SignedIn
            && row
                .agents
                .as_ref()
                .is_some_and(|agents| agents.choice == SignInChoice::OwnFolder)
    })
    .await;
    p.client.check_sign_ins(None).await.unwrap();
    let agent = p.new_agent().await;
    assert_eq!(p.turn(agent).await.state, AgentState::Done);
    let overview = serde_json::to_string(&p.client.sign_ins().await.unwrap()).unwrap();
    for held in ["dev@build.example", "Example Org", LABEL] {
        assert!(overview.contains(held), "the overview lacks {held}");
    }

    // The sign-out succeeds; the check that follows reads `signed_out` and
    // holds the program (it is assigned).
    p.client
        .sign_agents_out(AgentProgram::ClaudeCode)
        .await
        .unwrap_or_else(|e| panic!("the sign-out failed: {e}; log:\n{}", p.daemon.log_text()));
    p.hold_is(Some(HoldReason::SignedOut)).await;

    // Everything but the overview: answers, events, the database and its
    // -wal file (while the daemon runs and once it has stopped), the log.
    let answers = [
        serde_json::to_string(&p.client.programs().await.unwrap()).unwrap(),
        serde_json::to_string(&p.client.list_agents(true).await.unwrap()).unwrap(),
        serde_json::to_string(&p.client.messages(agent, 0).await.unwrap()).unwrap(),
        serde_json::to_string(&p.client.health().await.unwrap()).unwrap(),
        serde_json::to_string(&p.client.secrets().await.unwrap()).unwrap(),
    ]
    .join("\n");
    let info = p.info.clone();
    let events = tokio::task::spawn_blocking(move || retained_events(&info).join("\n"))
        .await
        .unwrap();
    assert!(events.contains("sign_ins_updated"), "no events were read");
    let running = database_files(&home);
    let log = p.stop().await;
    let stopped = database_files(&home);
    let store = Store::open(&Paths { home: home.clone() }.db_path())
        .await
        .unwrap();
    let kept = store.program_holds().await.unwrap();
    drop(store);
    assert_eq!(kept.len(), 1);
    let under = kept[0].1.under.clone().unwrap();
    let (origin, digest) = under.split_once(':').unwrap();
    assert!(["check", "turn"].contains(&origin), "{origin}");
    assert!(
        digest.len() == 64
            && digest
                .bytes()
                .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')),
        "not a SHA-256 in hex"
    );

    let folder = home.join("claude-config");
    let folders = [text_of(&folder), text_of(&canonical(&folder))];
    let mut everywhere = vec!["LEAK-5ecret", "dev@build.example", "Example Org"];
    everywhere.extend(folders.iter().map(String::as_str));
    let mut outside = everywhere.clone();
    outside.extend([LABEL, digest]);
    for (place, text) in [("answers", &answers), ("events", &events), ("log", &log)] {
        assert_eq!(
            found_in(text.as_bytes(), &outside),
            Vec::<String>::new(),
            "{place}"
        );
    }
    for (file, bytes) in running.iter().chain(&stopped) {
        // The settings keep the label and the hold keeps its digest.
        assert_eq!(found_in(bytes, &everywhere), Vec::<String>::new(), "{file}");
    }
    // The scan can find what is meant to be there.
    let kept_bytes: Vec<u8> = stopped
        .iter()
        .flat_map(|(_, bytes)| bytes.clone())
        .collect();
    assert_eq!(found_in(&kept_bytes, &[LABEL, digest]), [LABEL, digest]);
}

// --------------------------------- a container agent, end to end (continued)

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

#[tokio::test]
async fn a_build_keeps_the_daemon_up_and_its_stop_ends_it() {
    use smithagents_core::program::ImageState;
    let tmp = tempfile::tempdir().unwrap();
    let setup = container_setup(tmp.path(), &[("FAKE_CLAUDE_FIXTURE", HELLO_TURN)]);
    setup.fake.set("images", "");
    setup.fake.set("hang", "build");
    let (mut daemon, client) =
        start_container_daemon_with(tmp.path(), "daemon", &setup, &["--idle-timeout-secs", "1"])
            .await;
    // An events socket is held while the test sets up, whatever the machine's
    // load, so the daemon is not idle before the build runs.
    let held = client
        .events(None)
        .await
        .unwrap_or_else(|e| panic!("events: {e}"));
    want_containers(&client).await;
    let status = client
        .build_container_image()
        .await
        .unwrap_or_else(|e| panic!("the build was refused: {e}"));
    assert_eq!(
        status.container_engine.image.unwrap().state,
        ImageState::Building
    );
    let build = read_pid(&setup.fake.dir().join("hang.pid")).await;
    drop(held);
    // A bounded wait on the daemon's exit: it answers `None` when the daemon
    // stays up for three times its idle limit, and returns the moment it leaves.
    assert!(
        daemon.wait_exit(Duration::from_secs(3)).await.is_none(),
        "the daemon left mid-build; log:\n{}",
        daemon.log_text()
    );
    client
        .health()
        .await
        .unwrap_or_else(|e| panic!("the daemon stopped mid-build: {e}"));
    let log = daemon.stop_for_its_whole_log().await;
    wait_until_group_gone(build, PATIENCE).await;
    assert!(log.contains("container image build started"), "{log}");
    assert!(
        log.lines()
            .any(|l| l.contains("container image build ended") && l.contains("end=cancelled")),
        "the stop did not end the build as cancelled: {log}"
    );
    assert!(
        !log.contains("smithagents-agent"),
        "the image's name was logged"
    );
}
