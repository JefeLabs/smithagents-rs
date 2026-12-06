//! Helpers shared by the client integration tests: a start that waits for a
//! slow daemon, the installed wasm fixture plugin, git fixtures, TLS test
//! servers on loopback with certificates made in memory, and a connect and
//! a turn through a fake remote machine. The helpers the app's tests share
//! (the daemon binary, a temporary home that stops its daemon on drop,
//! `fake-ssh` with a fake remote machine in a scratch folder, with or
//! without a daemon put there by hand, a scripted `Remote` whose answers a
//! test queues, and a capture of the logs) are `smithagents_test_support`'s,
//! re-exported here.
#![allow(dead_code)]

use std::fs;
use std::future::Future;
use std::io;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::{Duration, Instant};

use futures::StreamExt;
use rustls::pki_types::{PrivateKeyDer, PrivatePkcs8KeyDer};
use rustls::sign::{CertifiedKey, SingleCertAndKey};
use rustls::ServerConfig;
use smithagents_client::remote::{Connected, Connector, RemoteError};
use smithagents_client::{ensure_daemon_with, Client, EnsureError, SpawnOptions};
use smithagents_core::agent::{AddSourceControl, AgentState, Role};
use smithagents_core::daemon::Fingerprint;
use smithagents_core::event::EventKind;
use smithagents_core::VERSION;
use smithagents_plugins_tool::pack_fixtures_once;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, ReadBuf};
use tokio::net::{TcpListener, TcpStream};
use tokio_rustls::TlsAcceptor;

// Each test binary uses some of these, as it does of the helpers below.
#[allow(unused_imports)]
pub use smithagents_test_support::{
    check_report, chmod, claude_fixture, daemon_bin, fake_claude, fake_ssh_bin, git, https_on,
    init_repo, log_capture, machine_check, no_agy_or_codex, pid_alive, running, runs_the_daemon_of,
    scripted_config, shell_script, stop_daemon, wait_until_ended, warm, Asked, Captured,
    FakeRemote, FakeSsh, Forwards, ScriptedRemote, TestHome, READY_PATIENCE,
};

/// A client for the daemon of `home`, started from `bin` with `options` when
/// none runs: `ensure_daemon_with` for this crate's version, asked again
/// while it answers that no daemon became ready in time, for up to 60 s, as
/// the app's link asks again. Each attempt is the product's own, with its
/// 5 s deadline, and a daemon an attempt started is found by the next one:
/// a slow start (a cold build, a wasm plugin to compile, a busy machine) is
/// not a failure. Panics, with the daemon's log, on any other error and when
/// 60 s have passed.
pub async fn ensure_ready(home: &TestHome, bin: &Path, options: &SpawnOptions) -> Client {
    let deadline = Instant::now() + READY_PATIENCE;
    loop {
        match ensure_daemon_with(home.path(), bin, VERSION, options).await {
            Ok(client) => return client,
            Err(EnsureError::StartTimeout { .. }) if Instant::now() < deadline => {}
            Err(e) => panic!(
                "ensure_daemon_with failed: {e}; daemon log:\n{}",
                home.log()
            ),
        }
    }
}

fn workspace_root() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .expect("crates/client sits two levels below the workspace root")
}

/// How many `sign_ins_updated` events every daemon publishes at its start: its
/// check of Claude Code marks the row `checking` and publishes, then ends in
/// a state and publishes again.
pub const K: u64 = 2;

/// Waits until the start's sign-in check of `client`'s daemon has ended (the
/// row of `agents:claude_code` is neither `unchecked` nor `checking`) and the
/// daemon's `latest_seq` is at least `at_least` (the events of the start's
/// other checks counted with the two of this one), and answers that seq. The
/// wait is bounded by `READY_PATIENCE`; a failure panics with what it saw.
pub async fn seq_after_the_start_sign_in_check(client: &Client, at_least: u64) -> u64 {
    use smithagents_core::sign_ins::SignInState;
    let deadline = Instant::now() + READY_PATIENCE;
    loop {
        let overview = client
            .sign_ins()
            .await
            .unwrap_or_else(|e| panic!("the sign-ins could not be read: {e}"));
        let checked = overview
            .sign_ins
            .iter()
            .find(|row| row.id == "agents:claude_code")
            .is_some_and(|row| row.state != SignInState::Unchecked && !row.checking);
        if checked {
            let seq = client
                .health()
                .await
                .unwrap_or_else(|e| panic!("the health could not be read: {e}"))
                .latest_seq;
            if seq >= at_least {
                return seq;
            }
        }
        assert!(
            Instant::now() < deadline,
            "the start's sign-in check did not end with seq {at_least} within {READY_PATIENCE:?}"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// `c.connect()`, asked again while the daemon it started on `fake` is
/// still starting (as the link asks again), for up to a minute. Panics, with
/// the daemon's log, on any other failure.
pub async fn connect_patiently(c: &mut Connector, fake: &FakeRemote) -> Connected {
    let deadline = Instant::now() + READY_PATIENCE;
    loop {
        let answer = tokio::time::timeout(READY_PATIENCE, c.connect())
            .await
            .expect("a connect did not finish within a minute");
        match answer {
            Ok(connected) => return connected,
            Err(RemoteError::DidNotStart { exit: None, .. }) if Instant::now() < deadline => {}
            Err(e) => panic!(
                "the connect failed: {e:?}; daemon log:\n{}",
                fake.log(&fake.daemon_home())
            ),
        }
    }
}

/// What fake-claude replays with [`claude_fixture`]: its streamed reply.
pub fn fixture_reply() -> String {
    let raw = std::fs::read_to_string(claude_fixture()).unwrap();
    let mut reply = String::new();
    for line in raw.lines().filter(|line| !line.trim().is_empty()) {
        let v: serde_json::Value = serde_json::from_str(line).unwrap();
        if v["type"] == "stream_event" && v["event"]["delta"]["type"] == "text_delta" {
            reply.push_str(v["event"]["delta"]["text"].as_str().unwrap());
        }
    }
    assert!(!reply.is_empty(), "the fixture streams no text");
    reply
}

/// Through `client`, a daemon on `fake`: a repository on the plain folder
/// `folder`, an agent on it, and "hi" sent with the events socket open. The
/// turn ends Done, and its reply is fake-claude's.
pub async fn an_agent_answers(client: &Client, folder: &Path, fake: &FakeRemote) {
    let log = || fake.log(&fake.daemon_home());
    std::fs::create_dir_all(folder).unwrap();
    let repo = client
        .add_repo(folder, AddSourceControl::None)
        .await
        .unwrap();
    let agent = client.create_agent(repo.id).await.unwrap();
    let seq = client.health().await.unwrap().latest_seq;
    let mut events = tokio::time::timeout(READY_PATIENCE, client.events(Some(seq)))
        .await
        .expect("the events socket did not open within a minute")
        .unwrap();
    client.send_message(agent.id, "hi").await.unwrap();
    let ended = tokio::time::timeout(READY_PATIENCE, async {
        while let Some(Ok(event)) = events.next().await {
            if let EventKind::AgentUpdated(a) = event.kind {
                if a.id == agent.id && matches!(a.state, AgentState::Done | AgentState::Dead) {
                    return a.state;
                }
            }
        }
        panic!("the event stream ended first; daemon log:\n{}", log());
    })
    .await
    .unwrap_or_else(|_| {
        panic!(
            "the turn did not end within a minute; daemon log:\n{}",
            log()
        )
    });
    assert_eq!(ended, AgentState::Done, "daemon log:\n{}", log());
    let said: Vec<(Role, String)> = client
        .messages(agent.id, 0)
        .await
        .unwrap()
        .into_iter()
        .map(|m| (m.role, m.text))
        .collect();
    assert_eq!(
        said,
        [
            (Role::User, "hi".to_owned()),
            (Role::Assistant, fixture_reply())
        ]
    );
}

/// A hand-written transcript of a turn that calls a tool between text blocks.
pub fn claude_tool_fixture() -> PathBuf {
    workspace_root().join("crates/server/tests/fixtures/claude_stream_tool_use.jsonl")
}

/// The packed wasm fixture's entry file.
const FIXTURE_ENTRY: &str = "smithagents_plugin_fixture_wasm.wasm";
/// The icon files [`install_plugin`] gives the fixture and its tool: plain
/// shapes, which pass the daemon's check.
pub const PLUGIN_SVG: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path d="M4 4h16v16H4z"/></svg>"#;
pub const TOOL_SVG: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><circle cx="12" cy="12" r="8"/></svg>"#;

/// Installs the packed wasm fixture as `fixture-wasm` in `home`'s `plugins/`
/// directory, with a manifest of its own: the packed one declares hostile
/// test resources the scheduler would run once enabled. Its own manifest
/// declares one secret, `token`, an icon file, a tool with an icon file of
/// its own, and a resource, `items`, with a filterable field the fixture's
/// items leave out. An installed plugin starts disabled.
pub fn install_plugin(home: &Path) {
    let dir = home.join("plugins").join("fixture-wasm");
    fs::create_dir_all(&dir).unwrap();
    chmod(home, 0o700);
    chmod(&home.join("plugins"), 0o755);
    let wasm = dir.join(FIXTURE_ENTRY);
    fs::copy(
        pack_fixtures_once()
            .dir
            .join("fixture-wasm")
            .join(FIXTURE_ENTRY),
        &wasm,
    )
    .unwrap();
    chmod(&wasm, 0o644);
    let manifest = dir.join("plugin.toml");
    fs::write(
        &manifest,
        format!(
            "id = \"fixture-wasm\"\nname = \"Fixture\"\nversion = \"0.1.0\"\ncontract = 1\n\
             host = \"wasm\"\nentry = \"{FIXTURE_ENTRY}\"\nhosts = [\"fixture.invalid\"]\n\
             icon = {{ file = \"icons/plugin.svg\" }}\n\
             [[secrets]]\nkey = \"token\"\nlabel = \"Token\"\nhosts = [\"fixture.invalid\"]\n\
             [[settings]]\nkey = \"note\"\nlabel = \"Note\"\nkind = \"text\"\n\
             [[resources]]\nkind = \"items\"\nlabel = \"Items\"\ninterval_secs = 3600\n\
             [[resources.fields]]\nkey = \"note\"\nlabel = \"Note\"\ntype = \"text\"\nfilterable = true\n\
             [[tools]]\nid = \"items\"\nlabel = \"Items\"\nresource = \"items\"\n\
             icon = {{ file = \"icons/items.svg\" }}\n"
        ),
    )
    .unwrap();
    chmod(&manifest, 0o644);
    let icons = dir.join("icons");
    fs::create_dir_all(&icons).unwrap();
    for (name, svg) in [("plugin.svg", PLUGIN_SVG), ("items.svg", TOOL_SVG)] {
        fs::write(icons.join(name), svg).unwrap();
        chmod(&icons.join(name), 0o644);
    }
    chmod(&icons, 0o755);
    chmod(&dir, 0o755);
}

/// The `origin` of [`github_repo_with_local_origin`]: a GitHub address that
/// names nobody's repository.
pub const GITHUB_REMOTE: &str = "https://github.com/smithagents-test-invalid/widgets.git";

/// The fake `gh` and `agent-browser` of `crates/server/tests/bin`, copied to
/// `<scratch>/bin/{gh,agent-browser}` (mode 0755, in a directory of mode
/// 0755) and each run once, untimed, which writes nothing ([`warm`]: a copy
/// is a new file, which macOS looks at the first time it runs, for seconds
/// on a busy machine, and the daemon gives `gh auth status` 5 s), and the
/// fake `gh`'s control directory `<scratch>/gh` (what `FAKE_GH_DIR` names:
/// its logs and control files). Returns both.
pub fn fake_commands(scratch: &Path) -> (PathBuf, PathBuf) {
    let (bin, dir) = (scratch.join("bin"), scratch.join("gh"));
    std::fs::create_dir_all(&bin).unwrap();
    std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
    std::fs::create_dir_all(&dir).unwrap();
    let fakes = workspace_root().join("crates/server/tests/bin");
    for (source, name) in [("fake-gh", "gh"), ("fake-agent-browser", "agent-browser")] {
        let to = bin.join(name);
        std::fs::copy(fakes.join(source), &to).unwrap();
        std::fs::set_permissions(&to, std::fs::Permissions::from_mode(0o755)).unwrap();
        warm(&to);
    }
    (bin, dir)
}

/// `<scratch>/repo`: [`init_repo`] with a neutral identity of its own, whose
/// `origin` is [`GITHUB_REMOTE`], which the repository's own
/// `url.<bare>.insteadOf` sends to the bare repository `<scratch>/origin.git`.
/// It is left as a fetch would leave it: `main` is on the bare repository
/// and `refs/remotes/origin/main` points at it. Nothing reaches the network:
/// the bare repository is pushed to by its path, with no hook. Returns the
/// repository and the bare one.
pub fn github_repo_with_local_origin(scratch: &Path) -> (PathBuf, PathBuf) {
    let (repo, bare) = (scratch.join("repo"), scratch.join("origin.git"));
    init_repo(&repo);
    git(&repo, &["config", "user.name", "Test User"]);
    git(&repo, &["config", "user.email", "test@example.invalid"]);
    let bare_path = bare.to_str().unwrap();
    git(scratch, &["init", "-q", "--bare", "-b", "main", bare_path]);
    git(&repo, &["remote", "add", "origin", GITHUB_REMOTE]);
    git(
        &repo,
        &[
            "config",
            &format!("url.{bare_path}.insteadOf"),
            GITHUB_REMOTE,
        ],
    );
    git(
        &repo,
        &[
            "push",
            "-q",
            "--no-verify",
            bare_path,
            "refs/heads/main:refs/heads/main",
        ],
    );
    git(
        &repo,
        &["update-ref", "refs/remotes/origin/main", "refs/heads/main"],
    );
    (repo, bare)
}

/// A port on 127.0.0.1 that nothing listens on: bound by the system's
/// choice, then closed.
pub fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

/// What a [`TlsServer`]'s handler is given: the server's side of a finished
/// handshake, counting the application bytes it reads.
pub type ServerStream = Counted<tokio_rustls::server::TlsStream<TcpStream>>;

/// How a [`TlsServer`] answers a handshake.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Answers {
    /// As a daemon does: TLS 1.3, ALPN `http/1.1`, an ECDSA P-256
    /// certificate made for it and the handshake signed with its key.
    LikeADaemon,
    /// The same, but it signs the handshake with another P-256 key than
    /// the certificate's: it shows the certificate without holding its key.
    WithoutTheKey,
    /// TLS 1.2 only.
    Tls12Only,
}

/// A TLS server on `127.0.0.1`, on a port the system picks, with a
/// certificate made in memory. It serves until its test's runtime ends.
pub struct TlsServer {
    pub port: u16,
    /// The fingerprint of the certificate it shows.
    pub fingerprint: Fingerprint,
    /// The bytes it received after each handshake attempt: the application
    /// bytes of a finished handshake (what the handler read), and every raw
    /// byte that still came on a connection whose handshake failed.
    pub received: Arc<AtomicUsize>,
    /// The connections it is done with: the handler returned, or the
    /// handshake failed and the peer then closed.
    pub ended: Arc<AtomicUsize>,
    /// The TCP connections it accepted.
    pub accepted: Arc<AtomicUsize>,
    /// Set: every connection from now on is closed as soon as it is
    /// accepted ([`TlsServer::close_at_accept`]).
    closing: Arc<AtomicBool>,
}

impl TlsServer {
    /// Starts a server that answers as `answers` says and hands each
    /// finished handshake to `handler`.
    pub async fn start<F, Fut>(answers: Answers, handler: F) -> Self
    where
        F: Fn(ServerStream) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = ()> + Send + 'static,
    {
        Self::serve(answers, 0, handler).await
    }

    /// A server like a daemon's that closes its first `n` connections as
    /// soon as it accepts them, as a full HTTPS listener does, and answers
    /// the later ones.
    pub async fn closing_first<F, Fut>(n: usize, handler: F) -> Self
    where
        F: Fn(ServerStream) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = ()> + Send + 'static,
    {
        Self::serve(Answers::LikeADaemon, n, handler).await
    }

    async fn serve<F, Fut>(answers: Answers, close_first: usize, handler: F) -> Self
    where
        F: Fn(ServerStream) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = ()> + Send + 'static,
    {
        let (config, fingerprint) = server_config(answers);
        let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let received = Arc::new(AtomicUsize::new(0));
        let ended = Arc::new(AtomicUsize::new(0));
        let accepted = Arc::new(AtomicUsize::new(0));
        let acceptor = TlsAcceptor::from(config);
        let handler = Arc::new(handler);
        let (counter, done) = (Arc::clone(&received), Arc::clone(&ended));
        let count = Arc::clone(&accepted);
        let closing = Arc::new(AtomicBool::new(false));
        let full = Arc::clone(&closing);
        tokio::spawn(async move {
            while let Ok((tcp, _)) = listener.accept().await {
                if count.fetch_add(1, Ordering::SeqCst) < close_first || full.load(Ordering::SeqCst)
                {
                    drop(tcp);
                    continue;
                }
                let (acceptor, handler) = (acceptor.clone(), Arc::clone(&handler));
                let (counter, done) = (Arc::clone(&counter), Arc::clone(&done));
                tokio::spawn(async move {
                    match acceptor.accept(tcp).into_fallible().await {
                        Ok(tls) => handler(Counted::new(tls, Arc::clone(&counter))).await,
                        Err((_, tcp)) => count_until_closed(tcp, &counter).await,
                    }
                    done.fetch_add(1, Ordering::SeqCst);
                });
            }
        });
        Self {
            port,
            fingerprint,
            received,
            ended,
            accepted,
            closing,
        }
    }

    /// From now on it closes every new connection as soon as it accepts it,
    /// as a daemon's HTTPS listener that is full does; the connections it
    /// serves already go on.
    pub fn close_at_accept(&self) {
        self.closing.store(true, Ordering::SeqCst);
    }

    /// The upstream a relay reaches this server by, pinned to its
    /// certificate.
    pub fn upstream(&self) -> smithagents_client::remote::Upstream {
        smithagents_client::remote::Upstream::Tls {
            host: "127.0.0.1".into(),
            port: self.port,
            fingerprint: self.fingerprint.clone(),
        }
    }

    /// Waits until the server is done with `n` connections.
    pub async fn wait_ended(&self, n: usize) {
        let deadline = Instant::now() + Duration::from_secs(30);
        while self.ended.load(Ordering::SeqCst) < n {
            assert!(
                Instant::now() < deadline,
                "the TLS server did not end {n} connections"
            );
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }
}

/// A [`TlsServer`] that answers like a daemon: its port, its certificate's
/// fingerprint and the bytes it received after each handshake attempt.
pub async fn tls_server<F, Fut>(handler: F) -> (u16, Fingerprint, Arc<AtomicUsize>)
where
    F: Fn(ServerStream) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = ()> + Send + 'static,
{
    let server = TlsServer::start(Answers::LikeADaemon, handler).await;
    (server.port, server.fingerprint, server.received)
}

/// A handler that writes back whatever it reads, until the peer closes.
pub async fn echo(mut stream: ServerStream) {
    let mut buf = [0u8; 4096];
    loop {
        match stream.read(&mut buf).await {
            Ok(0) | Err(_) => return,
            Ok(n) => {
                if stream.write_all(&buf[..n]).await.is_err() || stream.flush().await.is_err() {
                    return;
                }
            }
        }
    }
}

/// The configuration of a [`TlsServer`] and the fingerprint of the
/// certificate it shows.
fn server_config(answers: Answers) -> (Arc<ServerConfig>, Fingerprint) {
    let p256 = &rcgen::PKCS_ECDSA_P256_SHA256;
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let key = rcgen::KeyPair::generate_for(p256).unwrap();
    let cert = rcgen::CertificateParams::new(Vec::<String>::new())
        .unwrap()
        .self_signed(&key)
        .unwrap();
    let fingerprint = Fingerprint::of_der(cert.der());
    let signing = match answers {
        Answers::WithoutTheKey => rcgen::KeyPair::generate_for(p256).unwrap(),
        Answers::LikeADaemon | Answers::Tls12Only => key,
    };
    let signing = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(signing.serialize_der()));
    let signer = provider.key_provider.load_private_key(signing).unwrap();
    // `CertifiedKey::new` does not check that the key is the certificate's,
    // which is what `WithoutTheKey` needs.
    let shown = SingleCertAndKey::from(CertifiedKey::new(vec![cert.der().clone()], signer));
    let versions: &[&rustls::SupportedProtocolVersion] = match answers {
        Answers::Tls12Only => &[&rustls::version::TLS12],
        Answers::LikeADaemon | Answers::WithoutTheKey => &[&rustls::version::TLS13],
    };
    let mut config = ServerConfig::builder_with_provider(provider)
        .with_protocol_versions(versions)
        .unwrap()
        .with_no_client_auth()
        .with_cert_resolver(Arc::new(shown));
    config.alpn_protocols = vec![b"http/1.1".to_vec()];
    (Arc::new(config), fingerprint)
}

/// Counts what still comes on `tcp` after a failed handshake, until the
/// peer closes it.
async fn count_until_closed(mut tcp: TcpStream, counter: &AtomicUsize) {
    let mut buf = [0u8; 4096];
    while let Ok(n @ 1..) = tcp.read(&mut buf).await {
        counter.fetch_add(n, Ordering::SeqCst);
    }
}

/// A stream that adds the bytes read from it to a counter.
pub struct Counted<S> {
    inner: S,
    received: Arc<AtomicUsize>,
}

impl<S> Counted<S> {
    pub fn new(inner: S, received: Arc<AtomicUsize>) -> Self {
        Self { inner, received }
    }
}

impl<S: AsyncRead + Unpin> AsyncRead for Counted<S> {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let this = self.get_mut();
        let before = buf.filled().len();
        let read = Pin::new(&mut this.inner).poll_read(cx, buf);
        this.received
            .fetch_add(buf.filled().len() - before, Ordering::SeqCst);
        read
    }
}

impl<S: AsyncWrite + Unpin> AsyncWrite for Counted<S> {
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.get_mut().inner).poll_write(cx, buf)
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.get_mut().inner).poll_flush(cx)
    }

    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.get_mut().inner).poll_shutdown(cx)
    }
}
