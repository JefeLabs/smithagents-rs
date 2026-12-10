//! Plugins end to end.
//!
//! (a) Through the real `smithagentsd` binary: packed native plugins beside a
//! copy of the daemon are discovered as built-ins, one of them syncs and then
//! panics, and the daemon keeps answering.
//! (b) In process: the GitHub plugin against a fake server on loopback that
//! serves the plugin's own test fixtures, through the manager and the API.
//! Its actions' plans name `https://api.github.com`, rewritten to the fake
//! before the daemon sees them: no request of a test leaves the computer.
//! (c) An `#[ignore]` smoke test against the real GitHub API.

mod common;

use std::collections::HashMap;
use std::fs;
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicUsize;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use axum::body::Body;
use axum::http::{header, Method, Request, StatusCode};
use chrono::{DateTime, Utc};
use http_body_util::BodyExt;
use serde_json::{json, Value};
use smithagents_client::{
    ensure_daemon_with, Client, EnsureError, PluginItemsParams, SpawnOptions,
};
use smithagents_core::agent::{Agent, AgentProgram, AgentState, Isolation};
use smithagents_core::daemon::read_lockfile;
use smithagents_core::event::Event;
use smithagents_core::hosts::record_clone_address;
use smithagents_core::ids::{AgentId, RepoId};
use smithagents_core::palette::palette;
use smithagents_core::plugin::{PluginState, PluginStatus};
use smithagents_core::VERSION;
use smithagents_plugin_github::GitHub;
use smithagents_plugin_host::{
    CallError, CallPurpose, CommandFinder, HostServices, HttpPolicy, LinkedRuntime, PluginRuntime,
    StaticSecrets, WasmEngine,
};
use smithagents_plugin_protocol::{
    ActionRequest, HostApi, HostMode, HttpError, HttpRequest, HttpResponse, Item, LogLevel,
    Manifest, Plugin, PluginError, SyncPage, SyncRequest,
};
use smithagents_plugins_tool::pack_fixtures_once;
use smithagents_server::api::{router, AppState};
use smithagents_server::events::{DeltaHub, EventBus};
use smithagents_server::feedback::FeedbackService;
use smithagents_server::harness::fake::FakeHarness;
use smithagents_server::intents::{IntentService, IntentServiceConfig};
use smithagents_server::paths::Paths;
use smithagents_server::plugins::{
    discover, load_backend, LoadedPlugin, ManagerConfig, Origin, PluginBackend, PluginManager,
};
use smithagents_server::polish::RECORD_SEED_NOTE;
use smithagents_server::queue::{Scheduler, SchedulerHandle};
use smithagents_server::repo_coord::RepoCoordinator;
use smithagents_server::secrets::SecretsService;
use smithagents_server::service::{AgentService, AgentServiceConfig};
use smithagents_server::store::{PlanToSend, PluginConfig, Store};
use smithagents_server::tasks::TaskScope;
use tempfile::TempDir;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::{broadcast, Semaphore};
use tower::ServiceExt;

const PATIENCE: Duration = Duration::from_secs(60);

fn chmod(path: &Path, mode: u32) {
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
}

fn fixture_file(name: &str) -> Vec<u8> {
    let path = format!(
        "{}/../../plugins/github/tests/fixtures/{name}",
        env!("CARGO_MANIFEST_DIR")
    );
    fs::read(&path).unwrap_or_else(|e| panic!("{path}: {e}"))
}

// ---------------------------------------------------------------------------
// (a) The real daemon with packed native plugins

/// A daemon started from a copy of the binary with packed plugins beside it,
/// in a temporary directory. The daemon is stopped on drop.
struct Daemon {
    tmp: TempDir,
    client: Client,
}

impl Daemon {
    /// Copies the daemon binary to `<tmp>/smithagentsd` and the packed
    /// plugins `ids` to `<tmp>/plugins/<id>`, all with explicit modes (the
    /// built-in root and what is in it must be owned by this user and not
    /// writable by others), and starts it with `env` and a home of its own.
    async fn start(ids: &[&str], env: &[(&str, &str)]) -> Daemon {
        let tmp = tempfile::tempdir().unwrap();
        chmod(tmp.path(), 0o755);
        let bin = tmp.path().join("smithagentsd");
        fs::copy(smithagents_test_support::daemon_bin(), &bin).unwrap();
        chmod(&bin, 0o755);
        let root = tmp.path().join("plugins");
        fs::create_dir(&root).unwrap();
        chmod(&root, 0o755);
        for id in ids {
            let src = pack_fixtures_once().dir.join(id);
            let dst = root.join(id);
            fs::create_dir(&dst).unwrap();
            chmod(&dst, 0o755);
            for entry in fs::read_dir(&src).unwrap() {
                let entry = entry.unwrap();
                let to = dst.join(entry.file_name());
                fs::copy(entry.path(), &to).unwrap();
                let mode = 0o644;
                chmod(&to, mode);
            }
        }
        let home = tmp.path().join("home");
        // No agent program is found, so none runs, not even for its version.
        let options = SpawnOptions {
            args: vec![
                "--claude-bin".into(),
                tmp.path().join("no-claude").into(),
                "--agy-bin".into(),
                tmp.path().join("no-agy").into(),
                "--codex-bin".into(),
                tmp.path().join("no-codex").into(),
            ],
            // The engine and sandbox guards, given here as well as by
            // cargo's `[env]`: no `--docker-bin`, `--box-bin` or `--sbx-bin`,
            // so the daemon finds no container engine or sandbox tool and
            // runs no `docker`, `box` or `sbx`.
            env: [
                ("SMITHAGENTS_NO_ENGINE_LOOKUP".into(), "1".into()),
                ("SMITHAGENTS_NO_SANDBOX_LOOKUP".into(), "1".into()),
            ]
            .into_iter()
            .chain(env.iter().map(|(k, v)| ((*k).into(), (*v).into())))
            .collect(),
        };
        // `ensure_daemon_with` gives up after a deadline of its own, and
        // leaves the daemon it started to finish starting, for a later call
        // to find. A daemon just copied, which loads libraries just copied
        // before it is ready, can take longer than that on a busy machine:
        // the test then waits, up to its patience, for that daemon's
        // lockfile, and asks again. How long that took is printed, so a
        // slow start still shows in the test's output.
        let begun = Instant::now();
        let deadline = begun + PATIENCE;
        let mut asked_again = false;
        let started = loop {
            let left = deadline.saturating_duration_since(Instant::now());
            let attempt =
                tokio::time::timeout(left, ensure_daemon_with(&home, &bin, VERSION, &options))
                    .await;
            let gave_up = matches!(attempt, Ok(Err(EnsureError::StartTimeout { .. })));
            if !gave_up || !lockfile_written(&home, deadline).await {
                break attempt;
            }
            asked_again = true;
        };
        if asked_again {
            eprintln!(
                "slow daemon start: the client gave up at its own deadline; {:?} in all",
                begun.elapsed()
            );
        }
        let client = match started {
            Ok(Ok(client)) => client,
            other => {
                let log =
                    fs::read_to_string(home.join("run").join("daemon.log")).unwrap_or_default();
                stop_daemon(&home);
                panic!(
                    "the daemon did not start: {:?}; daemon log:\n{log}",
                    other.map(|r| r.map(|_| ()))
                )
            }
        };
        Daemon { tmp, client }
    }

    fn home(&self) -> PathBuf {
        self.tmp.path().join("home")
    }

    fn log(&self) -> String {
        fs::read_to_string(self.home().join("run").join("daemon.log")).unwrap_or_default()
    }

    /// Polls the plugin until `done` holds.
    async fn until(
        &self,
        id: &str,
        what: &str,
        done: impl Fn(&PluginStatus) -> bool,
    ) -> PluginStatus {
        let deadline = Instant::now() + PATIENCE;
        loop {
            let status = self.client.plugin(id).await.unwrap();
            if done(&status) {
                return status;
            }
            assert!(
                Instant::now() < deadline,
                "gave up waiting until {what}: {status:?}\n{}",
                self.log()
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }
}

impl Drop for Daemon {
    /// Stops the daemon, then fails if it looked an agent program up
    /// because no flag gave its file, or if its log is there and cannot be
    /// read (skipped while the thread panics), or if it began to install
    /// mise.
    fn drop(&mut self) {
        stop_daemon(&self.home());
        smithagents_test_support::no_program_looked_up(&self.home().join("run").join("daemon.log"));
        smithagents_test_support::no_mise_installed(&self.home().join("run").join("daemon.log"));
    }
}

/// Whether a daemon of `home` has written its lockfile by `deadline`: it
/// writes it once it is ready to answer.
async fn lockfile_written(home: &Path, deadline: Instant) -> bool {
    loop {
        if read_lockfile(home).ok().flatten().is_some() {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// SIGTERM to the daemon the lockfile names, then SIGKILL if it does not
/// remove its lockfile in time.
fn stop_daemon(home: &Path) {
    use rustix::process::{kill_process, Pid, Signal};

    let Ok(Some(info)) = read_lockfile(home) else {
        return;
    };
    let Some(pid) = i32::try_from(info.pid).ok().and_then(Pid::from_raw) else {
        return;
    };
    if kill_process(pid, Signal::TERM).is_err() {
        return;
    }
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline {
        if read_lockfile(home).ok().flatten().map(|i| i.pid) != Some(info.pid) {
            return;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    let _ = kill_process(pid, Signal::KILL);
}

#[tokio::test]
async fn the_real_daemon_runs_packed_wasm_plugins_and_survives_a_panic() {
    const SECRET: &str = "fixture-wasm-secret-for-e2e";
    let daemon = Daemon::start(
        &["fixture-wasm", "github"],
        &[("SMITHAGENTS_SECRET_FIXTURE_WASM__TOKEN", SECRET)],
    )
    .await;
    let client = &daemon.client;

    // Both are built-ins running as WASM components, beside the plugins
    // compiled into the daemon, which have no resources.
    let all = client.plugins().await.unwrap();
    let ids: Vec<_> = all.iter().map(|p| p.id.as_str()).collect();
    assert_eq!(
        ids,
        [
            "agy",
            "claude-code",
            "codex",
            "docker-sandboxes",
            "feedback",
            "fixture-wasm",
            "github",
            "strands-box"
        ],
        "{all:?}"
    );
    for plugin in &all {
        assert!(plugin.builtin && plugin.enabled, "{plugin:?}");
        let host = match plugin.id.as_str() {
            "feedback" | "claude-code" | "agy" | "codex" | "strands-box" | "docker-sandboxes" => {
                "in-process"
            }
            _ => "wasm",
        };
        assert_eq!(plugin.host, host, "{plugin:?}");
    }
    let feedback = all.iter().find(|p| p.id == "feedback").unwrap();
    assert_eq!(feedback.resources, [], "{feedback:?}");
    for id in ["claude-code", "agy", "codex"] {
        let p = all.iter().find(|p| p.id == id).unwrap();
        assert_eq!(p.provides, ["agent"], "{p:?}");
        // The daemon was started with --claude-bin, --agy-bin and --codex-bin
        // at files that do not exist: nothing on this machine was found.
        assert!(
            matches!(&p.state, PluginState::NeedsSetup { commands, .. } if commands[0].reason == "not installed"),
            "{p:?}"
        );
    }
    let listed_github = all.iter().find(|p| p.id == "github").unwrap();
    assert!(
        listed_github.provides.iter().any(|c| c == "context"),
        "{:?}",
        listed_github.provides
    );
    assert!(
        listed_github.provides.iter().any(|c| c == "host"),
        "{:?}",
        listed_github.provides
    );
    assert_eq!(listed_github.git_hosts, ["github.com"]);
    assert!(
        listed_github.not_honoured.is_empty(),
        "{:?}",
        listed_github.not_honoured
    );
    let overview = client
        .secrets()
        .await
        .unwrap_or_else(|e| panic!("the secrets overview: {e}"));
    let token = overview
        .plugins
        .iter()
        .find(|p| p.plugin_id == "github")
        .and_then(|p| p.secrets.iter().find(|s| s.key == "token"))
        .unwrap_or_else(|| panic!("GitHub's token is not listed"));
    assert_eq!(token.git_hosts, ["github.com"]);
    // The sandbox guard is on and no --box-bin was given: box is never looked
    // up, so the built-in isolation provider's command is not installed.
    let strands = all.iter().find(|p| p.id == "strands-box").unwrap();
    assert_eq!(strands.provides, ["isolation"], "{strands:?}");
    assert!(
        matches!(&strands.state, PluginState::NeedsSetup { commands, .. } if commands[0].reason == "not installed"),
        "{strands:?}"
    );
    // The same for Docker Sandboxes: no --sbx-bin, so sbx is never looked up.
    let docker = all.iter().find(|p| p.id == "docker-sandboxes").unwrap();
    assert_eq!(docker.provides, ["isolation"], "{docker:?}");
    assert!(
        matches!(&docker.state, PluginState::NeedsSetup { commands, .. } if commands[0].reason == "not installed"),
        "{docker:?}"
    );

    // GitHub has no repositories configured: it waits for settings and runs
    // nothing (no command, no request).
    let github = client.plugin("github").await.unwrap();
    assert!(
        matches!(github.state, PluginState::NeedsSettings { .. }),
        "{github:?}"
    );
    assert_eq!(github.hosts, ["api.github.com"]);

    // The fixture's other resources need a `url` setting. It names a URL the
    // host refuses before any request is made (not https), so none is sent.
    client
        .set_plugin_settings("fixture-wasm", &json!({ "url": "http://fixture.invalid/" }))
        .await
        .unwrap();

    // The fixture's `items` resource stores six items. Other declared
    // resources run too, and some fail by design: look at `items` only.
    let deadline = Instant::now() + PATIENCE;
    loop {
        let page = client
            .plugin_items("fixture-wasm", "items", &PluginItemsParams::default())
            .await
            .unwrap();
        if page.items.len() == 6 {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "no six items yet: {page:?}\n{}",
            daemon.log()
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }

    // A trap inside the WASM component is caught: its resource records the
    // error, the plugin does not become permanently Failed, and the daemon
    // keeps answering.
    client
        .sync_plugin_resource("fixture-wasm", "panic")
        .await
        .unwrap();
    let crashed = daemon
        .until(
            "fixture-wasm",
            "panic resource error recorded",
            |p: &PluginStatus| {
                p.resources.iter().any(|r| {
                    r.kind == "panic"
                        && r.last_error
                            .as_deref()
                            .is_some_and(|e| e.contains("wasm trap"))
                })
            },
        )
        .await;
    assert!(
        !matches!(crashed.state, PluginState::Failed { .. }),
        "{crashed:?}"
    );
    let panic = crashed
        .resources
        .iter()
        .find(|r| r.kind == "panic")
        .unwrap();
    assert!(
        panic.last_error.as_deref().is_some_and(|e| !e.is_empty()),
        "{panic:?}"
    );
    let health = client.health().await.unwrap();
    assert_eq!(health.version, VERSION);
    // The items stay and can still sync cleanly.
    client
        .sync_plugin_resource("fixture-wasm", "items")
        .await
        .unwrap();
    let page = client
        .plugin_items("fixture-wasm", "items", &PluginItemsParams::default())
        .await
        .unwrap();
    assert_eq!(page.items.len(), 6);
    // GitHub is untouched by the other plugin's crash.
    let github = client.plugin("github").await.unwrap();
    assert!(
        matches!(github.state, PluginState::NeedsSettings { .. }),
        "{github:?}"
    );

    // Neither the daemon's token nor the secret reached its log.
    let log = daemon.log();
    let daemon_token = read_lockfile(&daemon.home()).unwrap().unwrap().token;
    assert!(
        !log.contains(daemon_token.expose()),
        "the daemon token is logged"
    );
    assert!(!log.contains(SECRET), "a secret is logged");
}

// ---------------------------------------------------------------------------
// (b) GitHub in process against a fake server

/// A server's `Date` header; the plugin trusts timestamps only against it.
const DATE: &str = "Thu, 26 Nov 2026 10:00:00 GMT";
const REPO: &str = "octo-org/widgets";
const TOKEN: &str = "e2e-token-must-never-leak";
const DAEMON_TOKEN: &str = "daemon-token-123";

const ISSUES: &str =
    "/repos/octo-org/widgets/issues?state=all&sort=updated&direction=desc&per_page=100";
const ISSUES_PAGE2: &str = "/repositories/1/issues?page=2";
const ISSUES_SINCE: &str = "/repos/octo-org/widgets/issues?state=all&sort=updated&direction=desc&per_page=100&since=2026-01-07T09:00:00Z";
const PULLS: &str =
    "/repos/octo-org/widgets/pulls?state=all&sort=updated&direction=desc&per_page=100";
const BRANCHES: &str = "/repos/octo-org/widgets/branches?per_page=100";
/// The repository's id, and the `repository` value of every record under it.
const REPO_ID: &str = "github.com/octo-org/widgets";

#[derive(Clone)]
struct Reply {
    status: u16,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
    /// When set, the reply is sent only once the gate has a permit, which
    /// it gives back: one permit opens the gate for good.
    gate: Option<Arc<Semaphore>>,
    /// When set, the body is `{"message": <the request's Authorization>}`,
    /// as a service that echoes its credential back would answer.
    echo: bool,
}

impl Reply {
    fn ok(body: Vec<u8>) -> Reply {
        Reply {
            status: 200,
            headers: vec![],
            body,
            gate: None,
            echo: false,
        }
    }

    fn with(mut self, name: &str, value: &str) -> Reply {
        self.headers.push((name.into(), value.into()));
        self
    }

    fn status(status: u16, body: &str) -> Reply {
        Reply {
            status,
            headers: vec![],
            body: body.as_bytes().to_vec(),
            gate: None,
            echo: false,
        }
    }

    /// This reply, held until `gate` opens.
    fn held_by(mut self, gate: &Arc<Semaphore>) -> Reply {
        self.gate = Some(Arc::clone(gate));
        self
    }

    /// `status` with the request's `Authorization` value echoed in its
    /// `message`.
    fn echoing(status: u16) -> Reply {
        Reply {
            echo: true,
            ..Reply::status(status, "")
        }
    }
}

/// What the fake saw of one request.
#[derive(Debug, Clone)]
struct Seen {
    target: String,
    authorization: Option<String>,
    method: String,
    /// As many bytes as its `Content-Length` says, at most 2 MiB.
    body: Vec<u8>,
}

#[derive(Default)]
struct Routes {
    by_target: HashMap<String, Reply>,
    /// For targets not in `by_target`; else a 404.
    fallback: Option<Reply>,
    seen: Vec<Seen>,
    /// By method and target, before `by_target`. A write (anything but
    /// `GET` and `HEAD`) is answered only from here, else a 404.
    by_method: HashMap<(String, String), Reply>,
}

/// A minimal HTTP/1.1 server on 127.0.0.1: one request per connection, the
/// reply chosen by exact path and query.
struct FakeGitHub {
    routes: Arc<Mutex<Routes>>,
    base: String,
}

impl FakeGitHub {
    async fn start() -> FakeGitHub {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let routes = Arc::new(Mutex::new(Routes::default()));
        let shared = Arc::clone(&routes);
        tokio::spawn(async move {
            loop {
                let Ok((stream, _)) = listener.accept().await else {
                    return;
                };
                tokio::spawn(serve(stream, Arc::clone(&shared)));
            }
        });
        FakeGitHub { routes, base }
    }

    fn route(&self, target: &str, reply: Reply) {
        self.routes
            .lock()
            .unwrap()
            .by_target
            .insert(target.into(), reply);
    }

    fn fallback(&self, reply: Reply) {
        self.routes.lock().unwrap().fallback = Some(reply);
    }

    fn seen(&self) -> Vec<Seen> {
        self.routes.lock().unwrap().seen.clone()
    }

    /// Answers `method` on `target` with `reply`, from now on.
    fn route_method(&self, method: &str, target: &str, reply: Reply) {
        self.routes
            .lock()
            .unwrap()
            .by_method
            .insert((method.into(), target.into()), reply);
    }

    /// Every write the fake saw: a request neither `GET` nor `HEAD`.
    fn writes(&self) -> Vec<Seen> {
        self.seen()
            .into_iter()
            .filter(|s| !matches!(s.method.as_str(), "GET" | "HEAD"))
            .collect()
    }

    /// The GitHub routes the plugin's fixtures describe, for one repository.
    fn serve_fixtures(&self) {
        self.route(
            "/repos/octo-org/widgets",
            Reply::ok(fixture_file("repo_widgets.json")),
        );
        self.route(
            ISSUES,
            Reply::ok(fixture_file("issues_page1.json")).with(
                "Link",
                "<https://api.github.com/repositories/1/issues?page=2>; rel=\"next\"",
            ),
        );
        self.route(ISSUES_PAGE2, Reply::ok(fixture_file("issues_page2.json")));
        self.route(ISSUES_SINCE, Reply::ok(b"[]".to_vec()));
        self.route(PULLS, Reply::ok(fixture_file("pulls_widgets.json")));
        self.route(BRANCHES, Reply::ok(fixture_file("branches_page1.json")));
    }
}

async fn serve(mut stream: tokio::net::TcpStream, routes: Arc<Mutex<Routes>>) {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 4096];
    while !buf.windows(4).any(|w| w == b"\r\n\r\n") {
        match stream.read(&mut chunk).await {
            Ok(0) | Err(_) => return,
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
        }
    }
    let head_end = buf
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .map_or(buf.len(), |at| at + 4);
    let head = String::from_utf8_lossy(&buf[..head_end]).into_owned();
    let method = head.split_whitespace().next().unwrap_or("").to_string();
    // The body, as long as its `Content-Length` says, at most 2 MiB.
    let length = head
        .lines()
        .find_map(|l| {
            let (name, value) = l.split_once(':')?;
            name.eq_ignore_ascii_case("content-length")
                .then(|| value.trim().parse::<usize>().ok())
                .flatten()
        })
        .unwrap_or(0)
        .min(2 * 1024 * 1024);
    while buf.len() < head_end + length {
        match stream.read(&mut chunk).await {
            Ok(0) | Err(_) => break,
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
        }
    }
    let body = buf[head_end..buf.len().min(head_end + length)].to_vec();
    let mut lines = head.lines();
    let target = lines
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .unwrap_or("")
        .to_string();
    let authorization = lines
        .find_map(|l| {
            let (name, value) = l.split_once(':')?;
            name.eq_ignore_ascii_case("authorization")
                .then(|| value.trim().to_string())
        })
        .filter(|v| !v.is_empty());
    let mut reply = {
        let mut routes = routes.lock().unwrap();
        routes.seen.push(Seen {
            target: target.clone(),
            authorization: authorization.clone(),
            method: method.clone(),
            body,
        });
        let read = matches!(method.as_str(), "GET" | "HEAD");
        routes
            .by_method
            .get(&(method, target.clone()))
            .or_else(|| {
                read.then(|| routes.by_target.get(&target).or(routes.fallback.as_ref()))
                    .flatten()
            })
            .cloned()
            .unwrap_or_else(|| Reply::status(404, "{\"message\":\"Not Found\"}"))
    };
    if reply.echo {
        reply.body = serde_json::to_vec(&json!({ "message": authorization })).unwrap();
    }
    if let Some(gate) = &reply.gate {
        // The permit goes back at once.
        drop(gate.acquire().await);
    }
    let mut out = format!(
        "HTTP/1.1 {} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n",
        reply.status,
        reply.body.len()
    );
    if !reply
        .headers
        .iter()
        .any(|(n, _)| n.eq_ignore_ascii_case("date"))
    {
        out.push_str(&format!("Date: {DATE}\r\n"));
    }
    for (name, value) in &reply.headers {
        out.push_str(&format!("{name}: {value}\r\n"));
    }
    out.push_str("\r\n");
    let _ = stream.write_all(out.as_bytes()).await;
    let _ = stream.write_all(&reply.body).await;
    let _ = stream.shutdown().await;
}

/// The GitHub plugin with the host's address for `https://api.github.com`
/// swapped for the fake server's: the plugin names the real API, the test
/// reaches the fake. Everything else about the request is unchanged.
struct AtFake {
    base: String,
}

impl Plugin for AtFake {
    fn supports_actions(&self) -> bool {
        true
    }

    fn sync(&self, host: &dyn HostApi, req: SyncRequest) -> Result<SyncPage, PluginError> {
        GitHub.sync(
            &Rewriting {
                inner: host,
                base: &self.base,
            },
            req,
        )
    }

    /// GitHub's plan, its reads made at the fake, and each request it
    /// plans rewritten to the fake as its reads are: the daemon is shown,
    /// and sends, the fake's address. A request it could not rewrite would
    /// reach the real API, which the manifest allows, so it panics instead,
    /// and the run fails with nothing sent.
    fn plan_action(
        &self,
        host: &dyn HostApi,
        req: smithagents_plugin_protocol::ActionRequest,
    ) -> Result<smithagents_plugin_protocol::ActionPlan, PluginError> {
        let rewriting = Rewriting {
            inner: host,
            base: &self.base,
        };
        let mut plan = GitHub.plan_action(&rewriting, req)?;
        for request in &mut plan.requests {
            if let Some(rest) = request.url.strip_prefix("https://api.github.com/") {
                request.url = format!("{}/{rest}", self.base);
            }
            assert!(
                request.url.starts_with(&format!("{}/", self.base)),
                "a planned request is not to the fake: {}",
                request.url
            );
        }
        Ok(plan)
    }

    /// GitHub's completion of the plan as GitHub planned it: each request
    /// back on `https://api.github.com`.
    fn complete_action(
        &self,
        host: &dyn HostApi,
        req: smithagents_plugin_protocol::ActionRequest,
        mut plan: smithagents_plugin_protocol::ActionPlan,
        responses: Vec<HttpResponse>,
    ) -> Result<smithagents_plugin_protocol::ActionOutcome, PluginError> {
        for request in &mut plan.requests {
            if let Some(rest) = request.url.strip_prefix(&format!("{}/", self.base)) {
                request.url = format!("https://api.github.com/{rest}");
            }
        }
        let rewriting = Rewriting {
            inner: host,
            base: &self.base,
        };
        GitHub.complete_action(&rewriting, req, plan, responses)
    }
}

struct Rewriting<'a> {
    inner: &'a dyn HostApi,
    base: &'a str,
}

impl HostApi for Rewriting<'_> {
    /// The plugin's own read, made at the fake. A request it could not
    /// rewrite, and that is not at the fake already (a page's `next`
    /// link, which the fake gives with its own address), would reach the
    /// real API, which the manifest allows: it panics instead.
    fn http(&self, mut req: HttpRequest) -> Result<HttpResponse, HttpError> {
        if let Some(rest) = req.url.strip_prefix("https://api.github.com/") {
            req.url = format!("{}/{rest}", self.base);
        }
        assert!(
            req.url.starts_with(&format!("{}/", self.base)),
            "a plugin's own request is not to the fake: {}",
            req.url
        );
        self.inner.http(req)
    }

    fn log(&self, level: LogLevel, message: &str) {
        self.inner.log(level, message);
    }
}

/// Everything logged through `tracing` in this process since the first call.
fn captured_log() -> Arc<Mutex<Vec<u8>>> {
    static LOG: OnceLock<Arc<Mutex<Vec<u8>>>> = OnceLock::new();

    struct Sink(Arc<Mutex<Vec<u8>>>);
    impl Write for Sink {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(bytes);
            Ok(bytes.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    Arc::clone(LOG.get_or_init(|| {
        let log = Arc::new(Mutex::new(Vec::new()));
        let sink = Arc::clone(&log);
        let subscriber = tracing_subscriber::fmt()
            .with_max_level(tracing::Level::DEBUG)
            .with_ansi(false)
            .with_writer(move || Sink(Arc::clone(&sink)))
            .finish();
        // Set once for the whole test binary.
        tracing::subscriber::set_global_default(subscriber)
            .expect("no other tracing subscriber is installed in this test binary");
        log
    }))
}

struct Github {
    _tmp: TempDir,
    fake: FakeGitHub,
    /// The agent program the daemon runs, polish included: it answers
    /// nothing unless a test scripts it, and records each structured run.
    harness: FakeHarness,
    state: AppState,
    events: Mutex<broadcast::Receiver<Event>>,
    /// Every API answer, as text.
    seen: Mutex<Vec<String>>,
    _sched: SchedulerHandle,
}

/// The manager over the GitHub plugin (its own manifest) and the fake. The
/// manifest keeps its declarations but not its `gh` command: no command-line
/// program is looked for or run, and the secret comes from `StaticSecrets`.
async fn github() -> Github {
    github_on(Store::open_in_memory().await.unwrap()).await
}

/// [`github`] over `store`, which may hold what an older daemon stored.
async fn github_on(store: Store) -> Github {
    captured_log();
    let fake = FakeGitHub::start().await;
    let tmp = TempDir::new().unwrap();
    let bus = EventBus::new(1024);
    let events = bus.subscribe(None).unwrap().live;
    let paths = Paths {
        home: tmp.path().join("home"),
    };
    paths.ensure_dirs().unwrap();
    let harness = FakeHarness::scripted(vec![]);
    let deltas = DeltaHub::new();
    let tasks = TaskScope::new();
    let repo_coord = RepoCoordinator::new(store.clone(), paths.clone());
    let (kicker, sched_rx) = Scheduler::channel();
    let service = AgentService::new(AgentServiceConfig {
        store: store.clone(),
        bus: bus.clone(),
        deltas: deltas.clone(),
        harness: Arc::new(harness.clone()),
        paths: paths.clone(),
        quiet_after: Duration::from_secs(3600),
        tasks: tasks.clone(),
        repo_coord: repo_coord.clone(),
        limits: None,
        programs: None,
        agent_env: None,
    });
    let intents = IntentService::new(IntentServiceConfig {
        store: store.clone(),
        bus: bus.clone(),
        harness: Arc::new(harness.clone()),
        agents: service.clone(),
        paths: paths.clone(),
        kicker: Some(kicker),
        tasks: tasks.clone(),
    });
    let sched = Scheduler::spawn(
        sched_rx,
        intents.clone(),
        service.clone(),
        store.clone(),
        bus.clone(),
    );

    let mut manifest =
        Manifest::parse(include_str!("../../../plugins/github/plugin.toml")).unwrap();
    manifest.commands_mut_for_test().clear();
    manifest.secrets_mut_for_test()[0].from_command = None;
    let plugin: Arc<dyn Plugin> = Arc::new(AtFake {
        base: fake.base.clone(),
    });
    let runtime: Arc<dyn PluginRuntime> =
        Arc::new(LinkedRuntime::new(plugin, Duration::from_secs(60)));
    let secrets = StaticSecrets(
        [(("github".to_owned(), "token".to_owned()), TOKEN.to_owned())]
            .into_iter()
            .collect(),
    );
    let cfg = ManagerConfig {
        http: HttpPolicy {
            allow_insecure_loopback: true,
            ..HttpPolicy::default()
        },
        // Nothing is looked for anywhere.
        commands: CommandFinder::new(vec![tmp.path().join("no-commands")]),
        ..ManagerConfig::default()
    };
    let manager = PluginManager::start(
        store.clone(),
        bus.clone(),
        Arc::new(secrets),
        vec![LoadedPlugin {
            manifest,
            origin: Origin::Builtin,
            backend: Ok(PluginBackend::Code(runtime)),
            icons: Vec::new(),
            notes: Vec::new(),
        }],
        cfg,
    )
    .await
    .unwrap();
    let secrets = SecretsService::new(
        &paths,
        &[],
        CommandFinder::new(Vec::new()),
        bus.clone(),
        None,
    );
    let feedback = FeedbackService::new(
        store.clone(),
        intents.clone(),
        service.clone(),
        repo_coord,
        manager.clone(),
        paths,
        tasks.clone(),
    );
    let state = AppState {
        service,
        intents,
        feedback,
        bus,
        deltas,
        store,
        plugins: manager,
        secrets,
        limits: None,
        programs: None,
        sign_ins: None,
        monitors: None,
        tasks,
        token: Arc::from(DAEMON_TOKEN),
        instance_id: Arc::from("0123456789abcdef"),
        ws_clients: Arc::new(AtomicUsize::new(0)),
        started_at: Instant::now(),
    };
    Github {
        _tmp: tmp,
        fake,
        harness,
        state,
        events: Mutex::new(events),
        seen: Mutex::new(vec![]),
        _sched: sched,
    }
}

impl Github {
    async fn call(&self, method: Method, uri: &str, body: Option<Value>) -> (StatusCode, Value) {
        let req = Request::builder()
            .method(method)
            .uri(uri)
            .header(header::HOST, "127.0.0.1")
            .header(header::AUTHORIZATION, format!("Bearer {DAEMON_TOKEN}"))
            .header(header::CONTENT_TYPE, "application/json")
            .body(body.map_or_else(Body::empty, |b| Body::from(b.to_string())))
            .unwrap();
        let resp = router(self.state.clone()).oneshot(req).await.unwrap();
        let status = resp.status();
        let bytes = resp.into_body().collect().await.unwrap().to_bytes();
        let text = String::from_utf8_lossy(&bytes).into_owned();
        self.seen.lock().unwrap().push(text.clone());
        (
            status,
            serde_json::from_str(&text).unwrap_or(Value::String(text)),
        )
    }

    async fn get(&self, uri: &str) -> Value {
        let (status, body) = self.call(Method::GET, uri, None).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        body
    }

    /// Configures the repository, then enables the plugin.
    async fn start_syncing(&self) {
        self.set_repositories(&[REPO]).await;
        let (status, body) = self
            .call(Method::POST, "/v1/plugins/github/enable", None)
            .await;
        assert_eq!(status, StatusCode::OK, "{body}");
    }

    /// Gives the plugin the setting `repositories`.
    async fn set_repositories(&self, repositories: &[&str]) {
        let (status, body) = self
            .call(
                Method::PUT,
                "/v1/plugins/github/settings",
                Some(json!({ "repositories": repositories })),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{body}");
    }

    async fn until(&self, what: &str, pred: impl Fn(&Value) -> bool) -> Value {
        let deadline = Instant::now() + PATIENCE;
        loop {
            let body = self.get("/v1/plugins/github").await;
            if pred(&body) {
                return body;
            }
            assert!(
                Instant::now() < deadline,
                "gave up waiting until {what}: {body}\nfake saw: {:?}",
                self.fake.seen()
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    async fn item_ids(&self, kind: &str) -> Vec<String> {
        let page = self
            .get(&format!(
                "/v1/plugins/github/resources/{kind}/items?limit=100"
            ))
            .await;
        let mut ids: Vec<String> = page["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|i| i["id"].as_str().unwrap().to_string())
            .collect();
        ids.sort();
        ids
    }

    /// The token is in no API answer, no event and no log line.
    fn assert_token_nowhere(&self) {
        let mut texts = self.seen.lock().unwrap().clone();
        let mut events = self.events.lock().unwrap();
        while let Ok(event) = events.try_recv() {
            texts.push(serde_json::to_string(&event).unwrap());
        }
        texts.push(String::from_utf8_lossy(&captured_log().lock().unwrap()).into_owned());
        for text in texts {
            assert!(!text.contains(TOKEN), "the token leaked into {text:?}");
        }
    }
}

fn item_counts(plugin: &Value) -> Vec<(String, u64)> {
    plugin["resources"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| {
            (
                r["kind"].as_str().unwrap().to_string(),
                r["item_count"].as_u64().unwrap(),
            )
        })
        .collect()
}

fn resource<'a>(plugin: &'a Value, kind: &str) -> &'a Value {
    plugin["resources"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["kind"] == kind)
        .unwrap()
}

fn bearer() -> String {
    format!("Bearer {TOKEN}")
}

/// The ids of a listing's items, in its order.
fn ids_of(page: &Value) -> Vec<String> {
    page["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["id"].as_str().unwrap().to_string())
        .collect()
}

/// `text` percent-encoded for a query string.
fn percent(text: &str) -> String {
    text.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                char::from(b).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}

#[tokio::test]
async fn github_syncs_repositories_branches_issues_and_pull_requests_with_the_token_attached() {
    let gh = github().await;
    gh.fake.serve_fixtures();
    gh.start_syncing().await;

    let done = gh
        .until("all four resources synced", |p| {
            item_counts(p)
                == [
                    ("repository".to_string(), 1),
                    ("branch".to_string(), 2),
                    ("issue".to_string(), 2),
                    ("pull_request".to_string(), 3),
                ]
        })
        .await;
    assert_eq!(done["state"], json!({ "kind": "ready" }), "{done}");
    assert_eq!(done["builtin"], true);
    assert_eq!(done["not_honoured"], json!([]), "{done}");

    assert_eq!(gh.item_ids("repository").await, [REPO_ID]);
    // The pull request that the issues endpoint also lists is skipped.
    assert_eq!(
        gh.item_ids("issue").await,
        [format!("{REPO_ID}#1"), format!("{REPO_ID}#3")]
    );
    assert_eq!(
        gh.item_ids("pull_request").await,
        [
            format!("{REPO_ID}#7"),
            format!("{REPO_ID}#8"),
            format!("{REPO_ID}#9")
        ]
    );
    // A branch's parent `ref` is its repository's id, byte for byte.
    let branches = gh
        .get(&format!(
            "/v1/plugins/github/resources/branch/items?parent={}",
            percent(REPO_ID)
        ))
        .await;
    assert_eq!(
        ids_of(&branches),
        [format!("{REPO_ID}@feat/x y"), format!("{REPO_ID}@main")]
    );
    let issues = gh
        .get("/v1/plugins/github/resources/issue/items?q=spin")
        .await;
    assert_eq!(issues["items"][0]["title"], "Widget does not spin");
    assert_eq!(
        issues["items"][0]["url"],
        "https://github.com/octo-org/widgets/issues/1"
    );

    // Sorted by a declared field and filtered on the status the plugin
    // derives: the merged and the closed pull request, lowest number first.
    let finished = gh
        .get(&format!(
            "/v1/plugins/github/resources/pull_request/items?sort=number&filter={}",
            percent(&json!({ "status": ["merged", "closed"] }).to_string())
        ))
        .await;
    assert_eq!(
        ids_of(&finished),
        [format!("{REPO_ID}#7"), format!("{REPO_ID}#9")]
    );
    assert_eq!(finished["items"][1]["fields"]["status"], "merged");

    // The plugin's three tools, each opening one of its views, and its
    // resources and views in the catalog.
    let tools = gh.get("/v1/tools").await;
    let shown: Vec<(&str, &Value, &str)> = tools
        .as_array()
        .unwrap()
        .iter()
        .map(|t| {
            (
                t["id"].as_str().unwrap(),
                &t["icon"],
                t["view"]["id"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        shown,
        [
            (
                "github:pulls",
                &json!({"kind": "name", "name": "git-pull-request"}),
                "pulls"
            ),
            (
                "github:issues",
                &json!({"kind": "name", "name": "circle-dot"}),
                "issues"
            ),
            (
                "github:repos",
                &json!({"kind": "name", "name": "git-branch"}),
                "repos"
            ),
        ]
    );
    assert_eq!(
        tools[0]["view"]["where"],
        json!({ "status": ["open", "draft"] })
    );
    assert_eq!(tools[2]["view"]["children"]["resource"], "branch");
    let catalog = gh.get("/v1/catalog").await;
    let github = catalog["plugins"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["id"] == "github")
        .unwrap();
    let kinds: Vec<&str> = github["resources"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["kind"].as_str().unwrap())
        .collect();
    assert_eq!(kinds, ["repository", "branch", "issue", "pull_request"]);
    let views: Vec<&str> = github["views"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v["id"].as_str().unwrap())
        .collect();
    assert_eq!(views, ["pulls", "issues", "repos"]);

    // The next run of the issue listing asks only for what changed since the
    // newest update it saw, and keeps what it has.
    let (status, body) = gh
        .call(
            Method::POST,
            "/v1/plugins/github/resources/issue/sync",
            None,
        )
        .await;
    assert!(status.is_success(), "{status}: {body}");
    let deadline = Instant::now() + PATIENCE;
    while !gh.fake.seen().iter().any(|s| s.target == ISSUES_SINCE) {
        assert!(
            Instant::now() < deadline,
            "the since request never came: {:?}",
            gh.fake.seen()
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(gh.item_ids("issue").await.len(), 2);

    // Every request, whichever page, carried the token.
    let seen = gh.fake.seen();
    let targets: Vec<_> = seen.iter().map(|s| s.target.as_str()).collect();
    for wanted in [
        ISSUES,
        ISSUES_PAGE2,
        PULLS,
        BRANCHES,
        "/repos/octo-org/widgets",
    ] {
        assert!(
            targets.contains(&wanted),
            "{wanted} not requested: {targets:?}"
        );
    }
    for request in &seen {
        assert_eq!(
            request.authorization.as_deref(),
            Some(bearer().as_str()),
            "{}",
            request.target
        );
    }
    gh.assert_token_nowhere();
}

/// The GitHub manifest before its resources declared fields, as the daemon
/// of today runs it.
const UNTYPED_GITHUB: &str = r#"
id = "github"
name = "GitHub"
version = "0.1.0"
contract = 1
host = "wasm"
entry = "smithagents_plugin_github_wasm.wasm"
hosts = ["api.github.com"]

[[settings]]
key = "repositories"
label = "Repositories (owner/name)"
kind = "list"
required = true

[[resources]]
kind = "repository"
label = "Repositories"
interval_secs = 3600

[[resources]]
kind = "issue"
label = "Issues"
interval_secs = 300

[[resources]]
kind = "pull_request"
label = "Pull requests"
interval_secs = 300
"#;

/// One stored record as the plugin wrote it before its ids were identities.
fn old_item(id: &str, title: &str, fields: Value) -> Item {
    Item::new(id, title).with_fields(fields)
}

/// What a daemon of today holds for one configured repository: the plugin
/// enabled with its setting; a repository, an issue and a pull request
/// under the old ids, the last two naming the repository by its old id; the
/// issue listing's cursor with a mark for the repository; and no stored
/// fingerprint for any resource.
async fn seed_an_older_daemons_records(store: &Store) {
    let manifest = Manifest::parse(UNTYPED_GITHUB).unwrap();
    store
        .set_plugin_config(
            "github",
            &PluginConfig {
                enabled: true,
                settings: json!({ "repositories": [REPO] }),
            },
        )
        .await
        .unwrap();
    let mark = r#"{"v":1,"repo":0,"next":null,"marks":{"octo-org/widgets":"2026-01-07T09:00:00Z"},"pending":null}"#;
    let records = [
        (
            "repository",
            old_item(
                REPO,
                REPO,
                json!({"description": "Reusable widgets", "private": false,
                       "default_branch": "main", "open_issues_count": 4,
                       "stargazers_count": 12, "pushed_at": "2026-03-02T10:00:00Z",
                       "archived": false}),
            ),
            None,
        ),
        (
            "issue",
            old_item(
                "octo-org/widgets#1",
                "Widget does not spin",
                json!({"number": 1, "state": "closed", "state_reason": "completed",
                       "author": "mona", "labels": ["bug"], "assignees": ["hubot"],
                       "comments": 3, "created_at": "2026-01-01T09:00:00Z",
                       "closed_at": "2026-01-05T09:00:00Z", "repository": REPO}),
            ),
            Some(mark),
        ),
        (
            "pull_request",
            old_item(
                "octo-org/widgets#2",
                "Add a pull request",
                json!({"number": 2, "state": "open", "draft": false, "merged_at": null,
                       "author": "hubot", "labels": [], "assignees": [],
                       "requested_reviewers": [], "head_ref": "knob", "base_ref": "main",
                       "created_at": "2026-01-02T09:00:00Z", "closed_at": null,
                       "repository": REPO}),
            ),
            None,
        ),
    ];
    for (resource, item, cursor) in records {
        let page = SyncPage::new(vec![item])
            .with_next_cursor(cursor.map(str::to_string))
            .with_done(true);
        store
            .apply_page(
                "github",
                resource,
                "older-run",
                &page,
                Utc::now(),
                None,
                true,
                &manifest,
            )
            .await
            .unwrap();
        let state = store.sync_state("github", resource).await.unwrap();
        assert_eq!(state.schema, None, "{resource}");
    }
}

#[tokio::test]
async fn records_under_the_old_ids_go_with_the_old_repository_after_the_upgrade() {
    // The upgrade every stored GitHub record goes through. At the start the
    // stored values of the old issue and pull request are rebuilt, so their
    // old `repository` value is now a parent reference; the repository
    // listing starts over and completes, which removes the old repository
    // record and, with it, every record whose parent it is.
    let store = Store::open_in_memory().await.unwrap();
    seed_an_older_daemons_records(&store).await;
    let gh = github_on(store).await;
    gh.fake.serve_fixtures();

    // Under the old ids the counts would be 2 repositories, 3 issues and 4
    // pull requests; the three pull requests of the fixture arrive in one
    // page, so 3 means the old one is gone.
    let done = gh
        .until("the new records replaced the old", |p| {
            item_counts(p)
                == [
                    ("repository".to_string(), 1),
                    ("branch".to_string(), 2),
                    ("issue".to_string(), 2),
                    ("pull_request".to_string(), 3),
                ]
        })
        .await;
    assert_eq!(done["state"], json!({ "kind": "ready" }), "{done}");
    assert_eq!(gh.item_ids("repository").await, [REPO_ID]);
    assert_eq!(
        gh.item_ids("issue").await,
        [format!("{REPO_ID}#1"), format!("{REPO_ID}#3")]
    );
    assert_eq!(
        gh.item_ids("pull_request").await,
        [
            format!("{REPO_ID}#7"),
            format!("{REPO_ID}#8"),
            format!("{REPO_ID}#9")
        ]
    );
    assert_eq!(
        gh.item_ids("branch").await,
        [format!("{REPO_ID}@feat/x y"), format!("{REPO_ID}@main")]
    );
    // The issue listing started over rather than going on from the old
    // mark, and every resource now has its fingerprint.
    let targets: Vec<String> = gh.fake.seen().into_iter().map(|s| s.target).collect();
    assert!(
        targets.iter().any(|t| t == ISSUES),
        "the issue listing did not start over: {targets:?}"
    );
    for resource in ["repository", "branch", "issue", "pull_request"] {
        let state = gh.state.store.sync_state("github", resource).await.unwrap();
        assert!(state.schema.is_some(), "{resource}");
    }
    gh.assert_token_nowhere();
}

/// A second repository.
const GADGETS: &str = "octo-org/gadgets";
const GADGETS_BRANCHES: &str = "/repos/octo-org/gadgets/branches?per_page=100";

#[tokio::test]
async fn a_repository_removed_and_added_again_comes_back_with_its_issues_and_pull_requests() {
    let gh = github().await;
    gh.fake.serve_fixtures();
    // octo-org/gadgets answers as widgets does with every "widgets" made
    // "gadgets", and has no issue and no pull request. Its branches answer,
    // with none, only once the gate opens.
    let gadgets = String::from_utf8(fixture_file("repo_widgets.json"))
        .unwrap()
        .replace("widgets", "gadgets");
    gh.fake
        .route("/repos/octo-org/gadgets", Reply::ok(gadgets.into_bytes()));
    let gate = Arc::new(Semaphore::new(0));
    let gadgets_issues = ISSUES.replace("widgets", "gadgets");
    let gadgets_pulls = PULLS.replace("widgets", "gadgets");
    gh.fake
        .route(&gadgets_issues, Reply::ok(b"[]".to_vec()).held_by(&gate));
    gh.fake.route(&gadgets_pulls, Reply::ok(b"[]".to_vec()));
    gh.fake
        .route(GADGETS_BRANCHES, Reply::ok(b"[]".to_vec()).held_by(&gate));

    // Widgets alone, listed whole: the issue and pull-request cursors now
    // hold its marks. The built-in plugin is enabled already, so only its
    // settings are given: enabling it too can leave a second repository
    // listing to run under these settings after the next ones are given.
    gh.set_repositories(&[REPO]).await;
    gh.until("widgets synced", |p| {
        item_counts(p)
            == [
                ("repository".to_string(), 1),
                ("branch".to_string(), 2),
                ("issue".to_string(), 2),
                ("pull_request".to_string(), 3),
            ]
    })
    .await;

    // Gadgets in place of widgets. The complete repository listing removes
    // widgets and everything under it; with `max_concurrent_per_plugin = 2`,
    // the plugin's two slots are then held on gadgets' branches and issues,
    // so no pull-request run can start yet.
    gh.set_repositories(&[GADGETS]).await;
    gh.until(
        "widgets went and both branch and issue listings are held",
        |p| {
            let seen = gh.fake.seen();
            item_counts(p)
                == [
                    ("repository".to_string(), 1),
                    ("branch".to_string(), 0),
                    ("issue".to_string(), 0),
                    ("pull_request".to_string(), 0),
                ]
                && seen.iter().any(|s| s.target == GADGETS_BRANCHES)
                && seen.iter().any(|s| s.target == gadgets_issues)
        },
    )
    .await;
    assert_eq!(
        gh.item_ids("repository").await,
        ["github.com/octo-org/gadgets"]
    );

    // Widgets added back inside that window. There the issue and
    // pull-request cursors would still hold widgets' marks; restarted, they
    // do not.
    gh.set_repositories(&[GADGETS, REPO]).await;
    // The window is real: while both slots are held, no pull-request run
    // has started since the cascade, not even for gadgets.
    let seen: Vec<String> = gh.fake.seen().into_iter().map(|s| s.target).collect();
    assert!(
        !seen.iter().any(|t| t.starts_with(gadgets_pulls.as_str())),
        "a pull-request run started in the window: {seen:?}"
    );
    let asked_before = seen.len();
    gate.add_permits(1);
    gh.until("widgets is back whole", |p| {
        item_counts(p)
            == [
                ("repository".to_string(), 2),
                ("branch".to_string(), 2),
                ("issue".to_string(), 2),
                ("pull_request".to_string(), 3),
            ]
    })
    .await;
    assert_eq!(
        gh.item_ids("issue").await,
        [format!("{REPO_ID}#1"), format!("{REPO_ID}#3")]
    );
    assert_eq!(gh.item_ids("pull_request").await.len(), 3);
    // Widgets' issues were listed again from the start: without the mark
    // its first listing left.
    let asked: Vec<String> = gh.fake.seen()[asked_before..]
        .iter()
        .map(|s| s.target.clone())
        .collect();
    assert!(asked.iter().any(|t| t == ISSUES), "{asked:?}");
    assert!(
        !asked
            .iter()
            .any(|t| t.starts_with(ISSUES) && t.contains("since=")),
        "{asked:?}"
    );
    gh.assert_token_nowhere();
}

#[tokio::test]
async fn a_rejected_token_needs_auth() {
    let gh = github().await;
    gh.fake
        .fallback(Reply::status(401, "{\"message\":\"Bad credentials\"}"));
    gh.start_syncing().await;

    let plugin = gh
        .until("the plugin needs auth", |p| {
            p["state"]["kind"] == "needs_auth"
        })
        .await;
    assert!(
        !plugin["state"]["message"].as_str().unwrap().is_empty(),
        "{plugin}"
    );
    assert!(gh
        .fake
        .seen()
        .iter()
        .all(|s| s.authorization.as_deref() == Some(bearer().as_str())));
    gh.assert_token_nowhere();
}

#[tokio::test]
async fn a_rate_limit_delays_the_next_run_to_the_reset_time() {
    let gh = github().await;
    let date = DateTime::parse_from_rfc2822(DATE).unwrap().timestamp();
    // The limit resets ten minutes after the server's clock.
    gh.fake.fallback(
        Reply::status(403, "{\"message\":\"API rate limit exceeded\"}")
            .with("X-RateLimit-Remaining", "0")
            .with("X-RateLimit-Reset", &(date + 600).to_string()),
    );
    gh.start_syncing().await;

    // The listings run every five minutes, so the ten minutes decide.
    let plugin = gh
        .until("both listings are rate limited", |p| {
            ["issue", "pull_request"].iter().all(|kind| {
                let r = resource(p, kind);
                r["next_due_at"].is_string()
                    && r["last_error"]
                        .as_str()
                        .is_some_and(|e| e.starts_with("rate limited"))
            })
        })
        .await;
    assert_eq!(plugin["state"], json!({ "kind": "ready" }), "{plugin}");
    let now = Utc::now();
    for kind in ["issue", "pull_request"] {
        let due: DateTime<Utc> = resource(&plugin, kind)["next_due_at"]
            .as_str()
            .unwrap()
            .parse()
            .unwrap();
        let wait = (due - now).num_seconds();
        assert!((540..=600).contains(&wait), "{kind}: due in {wait} s");
    }
    gh.assert_token_nowhere();
}

/// The route that makes an intent from a record.
const FROM_RECORD: &str = "/v1/intents/from-record";
/// What the fixture's issue 1 becomes as a seed.
const ISSUE_1_SEED: &str = "#1: Widget does not spin\n\nThe widget stops after one turn.\n\n\
                            https://github.com/octo-org/widgets/issues/1";
/// A password a remote can hold: made up, and never valid anywhere.
const PASSWORD: &str = "not-a-real-token";

impl Github {
    /// Syncs the fixtures, and waits until every resource is stored and the
    /// plugin is quiet: no resource syncing, and none due again soon. The
    /// built-in plugin is enabled from the start, so the new settings and
    /// then enabling each reset it: the repository's first run begins
    /// between the two and is run once more after the others, which on a
    /// busy machine comes after every count is reached.
    async fn synced(&self) {
        self.fake.serve_fixtures();
        self.start_syncing().await;
        self.until("all four resources synced, and nothing due", |p| {
            let later = Utc::now() + chrono::TimeDelta::minutes(1);
            item_counts(p)
                == [
                    ("repository".to_string(), 1),
                    ("branch".to_string(), 2),
                    ("issue".to_string(), 2),
                    ("pull_request".to_string(), 3),
                ]
                && p["resources"].as_array().unwrap().iter().all(|r| {
                    r["syncing"] == false
                        && r["next_due_at"]
                            .as_str()
                            .and_then(|at| at.parse::<DateTime<Utc>>().ok())
                            .is_some_and(|at| at > later)
                })
        })
        .await;
    }

    /// Adds the repository at `dir`, with source control.
    async fn add_repo(&self, dir: &Path) -> Value {
        let (status, repo) = self
            .call(
                Method::POST,
                "/v1/repos",
                Some(json!({ "path": dir, "source_control": "git" })),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{repo}");
        repo
    }

    /// A git repository at `<tmp>/<name>` with `origin` at `remote` when
    /// there is one (a made-up address that is never fetched from), added.
    async fn repo(&self, tmp: &TempDir, name: &str, remote: Option<&str>) -> Value {
        let dir = tmp.path().join(name);
        common::init_repo(&dir);
        if let Some(remote) = remote {
            common::git(&dir, &["remote", "add", "origin", remote]);
        }
        self.add_repo(&dir).await
    }

    async fn make_from_record(&self, body: Value) -> (StatusCode, Value) {
        self.call(Method::POST, FROM_RECORD, Some(body)).await
    }
}

/// A request for the record `id` of `resource` of the GitHub plugin.
fn record_request(resource: &str, id: &str, repo_id: &Value) -> Value {
    json!({
        "record": { "plugin_id": "github", "resource": resource, "id": id },
        "repo_id": repo_id,
    })
}

fn assert_refused(answer: (StatusCode, Value), status: StatusCode, code: &str, message: &str) {
    let (got, body) = answer;
    assert_eq!(got, status, "{body}");
    assert_eq!(body, json!({ "error": code, "message": message }));
}

#[tokio::test]
async fn a_ticket_becomes_an_intent_in_its_own_source_repository() {
    let gh = github().await;
    gh.synced().await;
    let asked = gh.fake.seen().len();
    let tmp = TempDir::new().unwrap();
    // No remote: no repository is the record's own yet.
    let other = gh.repo(&tmp, "other", None).await;
    let issue = format!("{REPO_ID}#1");
    let origin = json!({ "record": { "plugin_id": "github", "resource": "issue", "id": issue } });

    let (status, intent) = gh
        .make_from_record(record_request("issue", &issue, &other["id"]))
        .await;
    assert_eq!(status, StatusCode::CREATED, "{intent}");
    assert_eq!(
        intent["repo_id"], other["id"],
        "no source repository is the record's own"
    );
    assert_eq!(intent["seed"]["text"], ISSUE_1_SEED);
    assert_eq!(intent["seed"]["source"], "text");
    assert_eq!(intent["origin"], origin);
    assert_eq!(intent["state"], "draft");
    assert_eq!(intent["agent_id"], Value::Null);
    // Its pass 1, the daemon's first structured run, is given the ticket
    // fenced, then the daemon's note that an outside author wrote it, and
    // runs in the intent's repository's folder. (It then fails for want of
    // a scripted answer.)
    let deadline = Instant::now() + PATIENCE;
    while gh.harness.structured_calls().is_empty() {
        assert!(Instant::now() < deadline, "pass 1 never ran");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let pass1 = &gh.harness.structured_calls()[0];
    assert!(pass1.prompt.contains("pass 1 of 2"), "{}", pass1.prompt);
    assert!(pass1.prompt.ends_with(RECORD_SEED_NOTE), "{}", pass1.prompt);
    assert!(pass1.prompt.contains(&format!(
        "===== BEGIN UNTRUSTED USER CONTENT =====\n{ISSUE_1_SEED}\n===== END UNTRUSTED USER CONTENT ====="
    )));
    assert_eq!(
        pass1.cwd,
        Path::new(other["path"].as_str().unwrap()),
        "the intent's repository's folder"
    );
    // It is stored as it was answered.
    let (status, stored) = gh
        .call(
            Method::GET,
            &format!("/v1/intents/{}", intent["id"].as_str().unwrap()),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{stored}");
    assert_eq!(
        (&stored["seed"]["text"], &stored["origin"]),
        (&json!(ISSUE_1_SEED), &origin)
    );

    // With no repository named, and none the record's own: refused, with
    // or without the member.
    let no_repository = "a repository is required: the record's repository is not a source repository of this daemon";
    assert_refused(
        gh.make_from_record(record_request("issue", &issue, &Value::Null))
            .await,
        StatusCode::BAD_REQUEST,
        "invalid",
        no_repository,
    );
    assert_refused(
        gh.make_from_record(json!({ "record": origin["record"] }))
            .await,
        StatusCode::BAD_REQUEST,
        "invalid",
        no_repository,
    );
    // Nor one the daemon does not have.
    let unknown = json!(smithagents_core::ids::RepoId::new());
    assert_refused(
        gh.make_from_record(record_request("issue", &issue, &unknown))
            .await,
        StatusCode::NOT_FOUND,
        "repo_not_found",
        "repo not found",
    );

    // A repository whose origin is the record's, in another spelling: the
    // same request now makes the intent there, as does one naming none or
    // one the daemon does not have. The record's own repository wins.
    let widgets = gh
        .repo(&tmp, "widgets", Some("git@github.com:Octo-Org/Widgets.git"))
        .await;
    for repo_id in [&other["id"], &Value::Null, &unknown] {
        let (status, intent) = gh
            .make_from_record(record_request("issue", &issue, repo_id))
            .await;
        assert_eq!(status, StatusCode::CREATED, "{intent}");
        assert_eq!(intent["repo_id"], widgets["id"], "{repo_id}");
        assert_eq!(intent["seed"]["text"], ISSUE_1_SEED);
        assert_eq!(intent["origin"], origin);
    }

    // Only a ticket's stored record becomes an intent.
    assert_refused(
        gh.make_from_record(record_request(
            "pull_request",
            &format!("{REPO_ID}#7"),
            &other["id"],
        ))
        .await,
        StatusCode::CONFLICT,
        "not_a_ticket",
        "only a ticket's record can become an intent",
    );
    assert_refused(
        gh.make_from_record(record_request(
            "issue",
            &format!("{REPO_ID}#99"),
            &other["id"],
        ))
        .await,
        StatusCode::NOT_FOUND,
        "record_not_found",
        "the plugin has no stored record with that id",
    );
    let nope = json!({
        "record": { "plugin_id": "nope", "resource": "issue", "id": issue },
        "repo_id": other["id"],
    });
    assert_refused(
        gh.make_from_record(nope).await,
        StatusCode::NOT_FOUND,
        "plugin_not_found",
        "no such plugin",
    );
    assert_refused(
        gh.make_from_record(record_request("nope", &issue, &other["id"]))
            .await,
        StatusCode::NOT_FOUND,
        "resource_not_found",
        "the plugin has no such resource",
    );

    // Making an intent started no agent and asked GitHub nothing.
    let agents = gh.get("/v1/agents").await;
    assert_eq!(agents, json!([]));
    assert_eq!(gh.fake.seen().len(), asked, "{:?}", gh.fake.seen());
    gh.assert_token_nowhere();
}

#[tokio::test]
async fn a_records_address_names_a_stored_ticket_or_nothing() {
    let gh = github().await;
    gh.synced().await;
    let tmp = TempDir::new().unwrap();
    let other = gh.repo(&tmp, "other", None).await;
    let issue = format!("{REPO_ID}#1");
    let long = "Q".repeat(10_000);

    // Each member is checked by its own rule before anything is looked up,
    // and refused with a sentence that quotes none of it.
    let address = |plugin_id: &str, resource: &str, id: &str| {
        json!({
            "record": { "plugin_id": plugin_id, "resource": resource, "id": id },
            "repo_id": other["id"],
        })
    };
    let refusals = [
        (
            address("GitHub", "issue", &issue),
            "record.plugin_id is not a plugin id",
        ),
        (
            address("../github", "issue", &issue),
            "record.plugin_id is not a plugin id",
        ),
        (
            address("github\u{0}", "issue", &issue),
            "record.plugin_id is not a plugin id",
        ),
        (
            address(&long, "issue", &issue),
            "record.plugin_id is not a plugin id",
        ),
        (
            address("github", "../issue", &issue),
            "record.resource is not a resource kind",
        ),
        (
            address("github", "issue%2F..", &issue),
            "record.resource is not a resource kind",
        ),
        (
            address("github", &long, &issue),
            "record.resource is not a resource kind",
        ),
        (
            address("github", "issue", ""),
            "record.id must be 1 to 4096 bytes",
        ),
        (
            address("github", "issue", &"Q".repeat(4097)),
            "record.id must be 1 to 4096 bytes",
        ),
    ];
    for (body, message) in refusals {
        assert_refused(
            gh.make_from_record(body).await,
            StatusCode::BAD_REQUEST,
            "invalid",
            message,
        );
    }
    // An id names only a stored record of the resource asked for: never
    // another resource's, as a path, a pattern or another spelling.
    for id in [
        "..".to_owned(),
        "%2F".to_owned(),
        format!("{issue}\u{0}"),
        format!("{issue}/../#3"),
        "github.com%2Focto-org%2Fwidgets#1".to_owned(),
        format!("{REPO_ID}#%"),
        format!("{REPO_ID}#_"),
        "GITHUB.COM/octo-org/widgets#1".to_owned(),
        format!(" {issue}"),
        format!("{REPO_ID}#7"),
        REPO_ID.to_owned(),
        format!("{REPO_ID}@main"),
        format!("{issue}' OR '1'='1"),
    ] {
        assert_refused(
            gh.make_from_record(record_request("issue", &id, &other["id"]))
                .await,
            StatusCode::NOT_FOUND,
            "record_not_found",
            "the plugin has no stored record with that id",
        );
    }
    // Only a resource of tickets: a repository and a branch are not.
    for (resource, id) in [
        ("repository", REPO_ID.to_owned()),
        ("branch", format!("{REPO_ID}@main")),
    ] {
        assert_refused(
            gh.make_from_record(record_request(resource, &id, &other["id"]))
                .await,
            StatusCode::CONFLICT,
            "not_a_ticket",
            "only a ticket's record can become an intent",
        );
    }

    // A body that is not the request: one fixed sentence, quoting nothing.
    let body_sentence = r#"the body must be {"record": {"plugin_id": ..., "resource": ..., "id": ...}}, with an optional "repo_id""#;
    for body in [
        "not json QQQ".to_owned(),
        json!([{ "plugin_id": "github", "resource": "issue", "id": "QQQ" }, null]).to_string(),
        json!({ "record": "QQQ" }).to_string(),
        json!({ "record": { "plugin_id": "github", "resource": "issue" } }).to_string(),
        json!({ "record": { "plugin_id": 7, "resource": "issue", "id": "QQQ" } }).to_string(),
        json!({ "record": { "plugin_id": "github", "resource": "issue", "id": issue }, "repo_id": "QQQ" }).to_string(),
    ] {
        let req = Request::builder()
            .method(Method::POST)
            .uri(FROM_RECORD)
            .header(header::HOST, "127.0.0.1")
            .header(header::AUTHORIZATION, format!("Bearer {DAEMON_TOKEN}"))
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(body.clone()))
            .unwrap();
        let resp = router(gh.state.clone()).oneshot(req).await.unwrap();
        let status = resp.status();
        let answer: Value =
            serde_json::from_slice(&resp.into_body().collect().await.unwrap().to_bytes()).unwrap();
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
        assert_eq!(
            answer,
            json!({ "error": "bad_request", "message": body_sentence }),
            "{body}"
        );
    }
    // A body over the router's 1 MiB is refused before it is read.
    let (status, _) = gh
        .make_from_record(address("github", "issue", &"Q".repeat(1024 * 1024)))
        .await;
    assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE);

    // None of it made an intent.
    assert_eq!(gh.get("/v1/intents").await, json!([]));
}

/// A log writer that keeps everything written to it.
#[derive(Clone, Default)]
struct Captured(Arc<Mutex<Vec<u8>>>);

impl Write for Captured {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[tokio::test]
async fn a_password_in_a_remote_reaches_no_answer_event_or_log() {
    let gh = github().await;
    // Everything this test's thread logs, at every level: the route and the
    // tasks it starts run on it.
    let log = Captured::default();
    let writer = log.clone();
    let _logging = tracing::subscriber::set_default(
        tracing_subscriber::fmt()
            .with_max_level(tracing::Level::TRACE)
            .with_ansi(false)
            .with_writer(move || writer.clone())
            .finish(),
    );
    gh.synced().await;
    let tmp = TempDir::new().unwrap();
    // Read on every request, and the record's own on none.
    gh.repo(
        &tmp,
        "alpha-place",
        Some(&format!(
            "https://someone:{PASSWORD}@github.com/octo/alpha.git"
        )),
    )
    .await;
    // Its configuration names the record's repository, then cannot be read.
    let broken = gh.repo(&tmp, "broken-place", None).await;
    std::fs::OpenOptions::new()
        .append(true)
        .open(tmp.path().join("broken-place/.git/config"))
        .unwrap()
        .write_all(
            format!(
                "[remote \"origin\"]\n\turl = https://someone:{PASSWORD}@github.com/octo-org/widgets.git\n[broken\n"
            )
            .as_bytes(),
        )
        .unwrap();
    let widgets = gh
        .repo(
            &tmp,
            "widgets-place",
            Some(&format!(
                "https://someone:{PASSWORD}@github.com/Octo-Org/Widgets.git"
            )),
        )
        .await;

    let (status, intent) = gh
        .make_from_record(record_request(
            "issue",
            &format!("{REPO_ID}#1"),
            &Value::Null,
        ))
        .await;
    assert_eq!(status, StatusCode::CREATED, "{intent}");
    assert_eq!(intent["repo_id"], widgets["id"]);
    // And a refusal, for its text.
    assert_refused(
        gh.make_from_record(record_request(
            "issue",
            &format!("{REPO_ID}#99"),
            &Value::Null,
        ))
        .await,
        StatusCode::NOT_FOUND,
        "record_not_found",
        "the plugin has no stored record with that id",
    );

    let mut texts = gh.seen.lock().unwrap().clone();
    {
        let mut events = gh.events.lock().unwrap();
        while let Ok(event) = events.try_recv() {
            texts.push(serde_json::to_string(&event).unwrap());
        }
    }
    let logged = String::from_utf8_lossy(&log.0.lock().unwrap()).into_owned();
    assert!(
        logged.contains("DEBUG"),
        "the whole log is captured: {logged}"
    );
    texts.push(logged.clone());
    for text in &texts {
        for leak in [PASSWORD, "someone"] {
            assert!(!text.contains(leak), "{leak} leaked into {text:?}");
        }
    }
    // Nothing else of a remote's address is logged either: `octo/alpha` is
    // in one remote and in no record.
    assert!(!logged.contains("octo/alpha"), "{logged}");
    // The repository whose remote could not be read is named by its id,
    // and only by it.
    let id = broken["id"].as_str().unwrap();
    let skipped: Vec<&str> = logged
        .lines()
        .filter(|line| line.contains("remote of a repository"))
        .collect();
    assert!(!skipped.is_empty(), "{logged}");
    for line in &skipped {
        assert!(line.contains(id) && line.contains("DEBUG"), "{line}");
        assert!(
            !line.contains("broken-place") && !line.contains("github.com"),
            "{line}"
        );
    }
}

// ---------------------------------------------------------------------------
// (b) GitHub's actions, through the routes, sent to the fake

/// The address of issue 1, and of its comments, as the fake is asked them.
const ISSUE_1: &str = "/repos/octo-org/widgets/issues/1";
const ISSUE_1_COMMENTS: &str = "/repos/octo-org/widgets/issues/1/comments";
const ISSUE_3: &str = "/repos/octo-org/widgets/issues/3";
const ISSUE_3_COMMENTS: &str = "/repos/octo-org/widgets/issues/3/comments";
/// The sentence of a run whose plan changed between its approval and its
/// send, and shows what changed.
const PLAN_CHANGED: &str =
    "the plan changed since it was approved; nothing was sent: approve the new plan or cancel";

/// Issue `n` of the repository, as GitHub's `GET` of it answers.
fn issue_entry(n: u64, state: &str, reason: Option<&str>) -> Reply {
    Reply::ok(
        serde_json::to_vec(&json!({
            "number": n,
            "html_url": format!("https://github.com/octo-org/widgets/issues/{n}"),
            "state": state,
            "state_reason": reason,
        }))
        .unwrap(),
    )
}

/// A comment with what a body must keep as it is: quotes, backslashes,
/// line breaks and `</script>`, made 60 KiB long. Plain ASCII, so the
/// JSON encoder writes it with no character a plan shows changed.
fn tricky_comment() -> String {
    let mut text = String::from(
        "He said \"ship it\" \\ then \\\" twice.\nSecond line\r\n</script><script>alert(1)</script>",
    );
    while text.len() < 60 * 1024 {
        text.push_str(" and more");
    }
    text
}

impl Github {
    /// The fake's address as a plan shows a request's host:
    /// `127.0.0.1:<port>`.
    fn fake_host(&self) -> &str {
        self.fake.base.strip_prefix("http://").unwrap()
    }

    /// Starts `action` on the record `id` of `resource`, and answers its one
    /// run.
    async fn start_run(&self, action: &str, resource: &str, id: &str, inputs: Value) -> Value {
        let (status, batch) = self
            .call(
                Method::POST,
                &format!("/v1/plugins/github/actions/{action}/runs"),
                Some(json!({ "resource": resource, "targets": [id], "inputs": inputs })),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{batch}");
        assert_eq!(batch["runs"].as_array().unwrap().len(), 1, "{batch}");
        batch["runs"][0].clone()
    }

    /// Approves `run` naming `digest`.
    async fn approve_naming(&self, run: &Value, digest: &Value) -> (StatusCode, Value) {
        let id = run["id"].as_str().unwrap();
        self.call(
            Method::POST,
            &format!("/v1/action-runs/{id}/approve"),
            Some(json!({ "plan_digest": digest })),
        )
        .await
    }

    /// Approves `run` naming the digest of the plan it shows.
    async fn approve(&self, run: &Value) -> Value {
        let (status, approved) = self.approve_naming(run, &run["plan_digest"]).await;
        assert_eq!(status, StatusCode::OK, "{approved}");
        approved
    }

    /// `run` read until it is neither `proposed` nor `running`.
    async fn until_ended(&self, run: &Value) -> Value {
        let id = run["id"].as_str().unwrap();
        let deadline = Instant::now() + PATIENCE;
        loop {
            let now = self.get(&format!("/v1/action-runs/{id}")).await;
            if !matches!(now["state"].as_str(), Some("proposed" | "running")) {
                return now;
            }
            assert!(
                Instant::now() < deadline,
                "the run did not end: {now}\nfake saw: {:?}",
                self.fake.seen()
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    /// How many listings of the repository's issues the fake was asked for.
    fn issue_listings(&self) -> usize {
        self.fake
            .seen()
            .iter()
            .filter(|s| {
                s.method == "GET" && s.target.starts_with("/repos/octo-org/widgets/issues?")
            })
            .count()
    }

    /// The token is in no run of the plugin: every run is read through the
    /// routes, listed and one by one with its inputs, and so is among the
    /// answers [`Self::assert_token_nowhere`] reads; and in none as the
    /// store keeps it. Then [`Self::assert_token_nowhere`].
    async fn assert_token_in_no_run(&self) {
        let listed = self.get("/v1/action-runs?plugin=github&limit=200").await;
        let runs = listed.as_array().unwrap();
        assert!(!runs.is_empty());
        for run in runs {
            let id = run["id"].as_str().unwrap();
            self.get(&format!("/v1/action-runs/{id}")).await;
            let stored = self
                .state
                .store
                .action_run(id.parse().unwrap())
                .await
                .unwrap()
                .unwrap();
            // As JSON, where every text is text, and each body the run
            // would send read as text too (as JSON a body is base64).
            let mut text = serde_json::to_string(&stored).unwrap();
            if let Some(PlanToSend::Requests { plan }) = &stored.plan {
                for request in &plan.requests {
                    text.push('\n');
                    text.push_str(&request.url);
                    let body = request.body.as_deref().unwrap_or_default();
                    text.push_str(&String::from_utf8_lossy(body));
                }
            }
            assert!(!text.contains(TOKEN), "the token is stored in {text}");
        }
        self.assert_token_nowhere();
    }
}

/// What a plan shows of its one request.
fn shown_request(run: &Value) -> &Value {
    assert_eq!(run["plan"]["kind"], "requests", "{run}");
    let requests = run["plan"]["requests"].as_array().unwrap();
    assert_eq!(requests.len(), 1, "{run}");
    &requests[0]
}

#[tokio::test]
async fn a_comment_is_proposed_approved_and_posted_once() {
    let gh = github().await;
    gh.synced().await;
    let link = "https://github.com/octo-org/widgets/issues/1#issuecomment-1";
    gh.fake.route_method(
        "POST",
        ISSUE_1_COMMENTS,
        Reply::status(201, &json!({ "id": 1, "html_url": link }).to_string()),
    );
    let text = tricky_comment();
    let sent = serde_json::to_vec(&json!({ "body": text })).unwrap();

    let run = gh
        .start_run(
            "comment",
            "issue",
            &format!("{REPO_ID}#1"),
            json!({ "body": text }),
        )
        .await;
    assert_eq!(
        (&run["state"], &run["awaits_decision"]),
        (&json!("proposed"), &json!(true)),
        "{run}"
    );
    assert_eq!(run["plan"]["summary"], "Comment on #1 in octo-org/widgets");
    assert_eq!(
        run["plan"]["details"],
        json!(["Posted as the account of the GitHub sign-in."])
    );
    // Before anything is approved: the request shown goes to the fake, not
    // to GitHub, and names the credential by its key.
    let shown = shown_request(&run);
    assert_eq!(shown["host"], gh.fake_host(), "{shown}");
    assert_eq!(
        (&shown["method"], &shown["path"]),
        (&json!("POST"), &json!(ISSUE_1_COMMENTS))
    );
    assert_eq!(
        shown["credential"],
        json!({ "header": "Authorization", "secrets": ["token"] })
    );
    assert!(shown["headers"]
        .as_array()
        .unwrap()
        .contains(&json!(["Content-Type", "application/json"])));
    // The body shown is the body sent: its first 8 KiB and its whole size.
    assert_eq!(shown["body"]["size"], json!(sent.len()));
    assert_eq!(
        shown["body"]["text"],
        json!(std::str::from_utf8(&sent[..8 * 1024]).unwrap())
    );
    assert_eq!(shown["hidden_characters"], false);
    assert!(
        gh.fake.writes().is_empty(),
        "nothing is sent before approval"
    );

    let listings = gh.issue_listings();
    gh.approve(&run).await;
    let ended = gh.until_ended(&run).await;
    assert_eq!(ended["state"], "done", "{ended}");
    assert_eq!(
        ended["outcome"],
        json!({ "message": "Commented on #1", "url": link })
    );
    assert_eq!(ended["requests_sent"], 1);
    // Posted once, byte for byte as the owner's input says, with the token.
    let writes = gh.fake.writes();
    assert_eq!(writes.len(), 1, "{writes:?}");
    assert_eq!(
        (writes[0].method.as_str(), writes[0].target.as_str()),
        ("POST", ISSUE_1_COMMENTS)
    );
    assert!(writes[0].body == sent, "the body is not the one shown");
    assert_eq!(
        serde_json::from_slice::<Value>(&writes[0].body).unwrap(),
        json!({ "body": text })
    );
    assert_eq!(writes[0].authorization.as_deref(), Some(bearer().as_str()));
    // The issue listing ran again.
    let deadline = Instant::now() + PATIENCE;
    while gh.issue_listings() == listings {
        assert!(Instant::now() < deadline, "no sync of the issues followed");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    // Approved again, after its answer was lost: nothing more.
    let (status, again) = gh.approve_naming(&run, &run["plan_digest"]).await;
    assert_eq!(status, StatusCode::CONFLICT, "{again}");
    assert_eq!(gh.fake.writes().len(), 1);
    gh.assert_token_in_no_run().await;
}

#[tokio::test]
async fn an_issue_closed_meanwhile_is_a_conflict_and_nothing_is_sent() {
    let gh = github().await;
    gh.synced().await;
    gh.fake
        .route_method("GET", ISSUE_1, issue_entry(1, "open", None));
    gh.fake.route_method(
        "PATCH",
        ISSUE_1,
        issue_entry(1, "closed", Some("completed")),
    );
    let run = gh
        .start_run(
            "set_state",
            "issue",
            &format!("{REPO_ID}#1"),
            json!({ "state": "completed" }),
        )
        .await;
    assert_eq!(run["state"], "proposed", "{run}");
    assert_eq!(
        run["plan"]["summary"],
        "Close #1 in octo-org/widgets as completed"
    );
    assert_eq!(run["plan"]["details"], json!(["#1 is open now."]));
    let shown = shown_request(&run);
    assert_eq!(shown["host"], gh.fake_host(), "{shown}");
    assert_eq!(
        (&shown["method"], &shown["path"]),
        (&json!("PATCH"), &json!(ISSUE_1))
    );

    // Closed as not planned on GitHub before the owner approves.
    gh.fake.route_method(
        "GET",
        ISSUE_1,
        issue_entry(1, "closed", Some("not_planned")),
    );
    gh.approve(&run).await;
    let ended = gh.until_ended(&run).await;
    assert_eq!(
        (&ended["state"], &ended["awaits_decision"], &ended["error"]),
        (&json!("conflict"), &json!(true), &json!(PLAN_CHANGED)),
        "{ended}"
    );
    assert_eq!(ended["requests_sent"], 0);
    assert_ne!(ended["plan_digest"], run["plan_digest"], "a new plan");
    // The conflict shows the new plan: the same request to the same place,
    // and the one line that says what changed.
    assert_eq!(
        ended["plan"]["summary"],
        "Close #1 in octo-org/widgets as completed"
    );
    assert_eq!(
        ended["plan"]["details"],
        json!(["#1 is closed as not planned now."])
    );
    let new = shown_request(&ended);
    assert_eq!(new, shown_request(&run), "the request itself is the same");
    assert_eq!(new["host"], gh.fake_host(), "{new}");
    assert_eq!(
        (&new["method"], &new["path"], &new["body"]["text"]),
        (
            &json!("PATCH"),
            &json!(ISSUE_1),
            &json!(r#"{"state":"closed","state_reason":"completed"}"#)
        )
    );
    // The issue was read at the proposal and again at the approval; nothing
    // was written.
    let reads = gh
        .fake
        .seen()
        .iter()
        .filter(|s| s.method == "GET" && s.target == ISSUE_1)
        .count();
    assert_eq!(reads, 2);
    assert!(gh.fake.writes().is_empty(), "{:?}", gh.fake.writes());
    // The plan first shown approves nothing now.
    let (status, stale) = gh.approve_naming(&ended, &run["plan_digest"]).await;
    assert_eq!(status, StatusCode::CONFLICT, "{stale}");
    assert_eq!(stale["error"], "plan_changed");
    assert!(gh.fake.writes().is_empty());

    // The new plan approved by its own digest: exactly one PATCH, of the
    // plan shown, and the run is done.
    gh.approve(&ended).await;
    let done = gh.until_ended(&ended).await;
    assert_eq!(done["state"], "done", "{done}");
    assert_eq!(
        (&done["requests_sent"], &done["outcome"]["message"]),
        (&json!(1), &json!("Closed #1 as completed"))
    );
    let writes = gh.fake.writes();
    assert_eq!(writes.len(), 1, "{writes:?}");
    assert_eq!(
        (writes[0].method.as_str(), writes[0].target.as_str()),
        ("PATCH", ISSUE_1)
    );
    assert_eq!(
        serde_json::from_slice::<Value>(&writes[0].body).unwrap(),
        json!({"state": "closed", "state_reason": "completed"})
    );
    assert_eq!(writes[0].authorization.as_deref(), Some(bearer().as_str()));
    // Approved once more, after its answer was lost: nothing more.
    let (status, again) = gh.approve_naming(&done, &ended["plan_digest"]).await;
    assert_eq!(status, StatusCode::CONFLICT, "{again}");
    assert_eq!(gh.fake.writes().len(), 1);
    gh.assert_token_in_no_run().await;
}

#[tokio::test]
async fn an_issue_closed_meanwhile_as_asked_is_refused_and_nothing_is_sent() {
    let gh = github().await;
    gh.synced().await;
    gh.fake
        .route_method("GET", ISSUE_1, issue_entry(1, "open", None));
    gh.fake.route_method(
        "PATCH",
        ISSUE_1,
        issue_entry(1, "closed", Some("completed")),
    );
    let run = gh
        .start_run(
            "set_state",
            "issue",
            &format!("{REPO_ID}#1"),
            json!({ "state": "completed" }),
        )
        .await;
    assert_eq!(shown_request(&run)["host"], gh.fake_host());
    gh.fake
        .route_method("GET", ISSUE_1, issue_entry(1, "closed", Some("completed")));
    gh.approve(&run).await;
    let ended = gh.until_ended(&run).await;
    assert_eq!(
        (&ended["state"], &ended["error"]),
        (
            &json!("refused"),
            &json!("#1 is already closed as completed")
        ),
        "{ended}"
    );
    assert_eq!(ended["requests_sent"], 0);
    assert!(gh.fake.writes().is_empty(), "{:?}", gh.fake.writes());
}

#[tokio::test]
async fn the_token_is_in_no_answer_event_or_log_of_a_run() {
    let gh = github().await;
    gh.synced().await;
    // A comment posted; a comment refused by an answer that echoes the
    // request's credential; an issue closed.
    gh.fake.route_method(
        "POST",
        ISSUE_1_COMMENTS,
        Reply::status(
            201,
            &json!({ "html_url": "https://github.com/octo-org/widgets/issues/1#issuecomment-1" })
                .to_string(),
        ),
    );
    gh.fake
        .route_method("POST", ISSUE_3_COMMENTS, Reply::echoing(422));
    gh.fake
        .route_method("GET", ISSUE_3, issue_entry(3, "open", None));
    gh.fake.route_method(
        "PATCH",
        ISSUE_3,
        issue_entry(3, "closed", Some("not_planned")),
    );
    let runs = [
        ("comment", "#1", json!({ "body": "Looks right." })),
        ("comment", "#3", json!({ "body": "Not yet." })),
        ("set_state", "#3", json!({ "state": "not_planned" })),
    ];
    let mut ended = Vec::new();
    for (action, number, inputs) in runs {
        let run = gh
            .start_run(action, "issue", &format!("{REPO_ID}{number}"), inputs)
            .await;
        assert_eq!(shown_request(&run)["host"], gh.fake_host(), "{run}");
        gh.approve(&run).await;
        ended.push(gh.until_ended(&run).await);
    }
    let outcomes: Vec<(&Value, &Value, &Value)> = ended
        .iter()
        .map(|run| (&run["state"], &run["outcome"]["message"], &run["error"]))
        .collect();
    assert_eq!(
        outcomes,
        [
            (&json!("done"), &json!("Commented on #1"), &Value::Null),
            (
                &json!("refused"),
                &Value::Null,
                &json!("GitHub refused: [secret]; its request had been handed to the service")
            ),
            (
                &json!("done"),
                &json!("Closed #3 as not planned"),
                &Value::Null
            ),
        ]
    );
    // The token went to the fake, every time, and came back once.
    let writes = gh.fake.writes();
    assert_eq!(writes.len(), 3, "{writes:?}");
    assert!(writes
        .iter()
        .all(|w| w.authorization.as_deref() == Some(bearer().as_str())));
    gh.assert_token_in_no_run().await;
}

// ---------------------------------------------------------------------------
// (c) The real GitHub API

/// Read-only smoke test of the packed GitHub library against the real API:
/// syncs one repository's metadata and prints how many items came back.
///
/// Needs `GITHUB_TOKEN` and `SMITHAGENTS_TEST_REPO` (`owner/name`). Run it on
/// purpose with `--ignored`; it is never part of the gate. It prints neither
/// the token nor the repository.
#[tokio::test]
#[ignore = "calls the real GitHub API; needs GITHUB_TOKEN and SMITHAGENTS_TEST_REPO"]
async fn real_github_smoke() {
    let token = std::env::var("GITHUB_TOKEN").expect("GITHUB_TOKEN");
    let repo = std::env::var("SMITHAGENTS_TEST_REPO").expect("SMITHAGENTS_TEST_REPO");
    let daemon = Daemon::start(&["github"], &[("SMITHAGENTS_SECRET_GITHUB__TOKEN", &token)]).await;
    let client = &daemon.client;
    client
        .set_plugin_settings("github", &json!({ "repositories": [repo] }))
        .await
        .unwrap();
    client
        .sync_plugin_resource("github", "repository")
        .await
        .unwrap();
    let status = daemon
        .until("github", "the repository synced", |p: &PluginStatus| {
            p.resources
                .iter()
                .any(|r| r.kind == "repository" && r.last_ok_at.is_some())
        })
        .await;
    let count = status
        .resources
        .iter()
        .find(|r| r.kind == "repository")
        .map_or(0, |r| r.item_count);
    println!("synced {count} repository item(s)");
    assert_eq!(count, 1);
}

#[tokio::test]
async fn packed_github_wasm_discovers_loads_and_validates_contract_3() {
    let tmp = TempDir::new().unwrap();
    chmod(tmp.path(), 0o755);
    let builtin = tmp.path().join("builtin");
    let installed = tmp.path().join("installed");
    let dst = builtin.join("github");
    fs::create_dir_all(&dst).unwrap();
    chmod(&builtin, 0o755);
    chmod(&dst, 0o755);
    for entry in fs::read_dir(pack_fixtures_once().dir.join("github")).unwrap() {
        let entry = entry.unwrap();
        let to = dst.join(entry.file_name());
        fs::copy(entry.path(), &to).unwrap();
        chmod(&to, 0o644);
    }

    let (found, rejected) = discover(Some(&builtin), &installed);
    assert!(rejected.is_empty(), "{rejected:?}");
    assert_eq!(found.len(), 1);
    let d = &found[0];
    assert_eq!(d.origin(), Origin::Builtin);
    assert_eq!(d.manifest().id().as_ref(), "github");
    assert_eq!(d.manifest().host(), HostMode::Wasm);
    assert_eq!(d.manifest().contract(), 3);

    let engine = WasmEngine::new(None).unwrap();
    let PluginBackend::Code(rt) = load_backend(d, Some(&engine)).await.unwrap() else {
        panic!("expected Code backend for github-wasm");
    };
    assert_eq!(rt.mode(), HostMode::Wasm);

    // Verify the v3 component's sync + action exports run inside WasmRuntime without network.
    let services = Arc::new(
        HostServices::new(
            d.manifest(),
            Arc::new(StaticSecrets(Default::default())),
            HttpPolicy::default(),
        )
        .unwrap(),
    );
    let sync_err = rt
        .sync(
            services.begin_call(CallPurpose::Sync),
            SyncRequest::new("repository", None, json!({})),
        )
        .await;
    assert!(
        matches!(
            sync_err,
            Err(CallError::Plugin(PluginError::Settings { .. }))
        ),
        "{sync_err:?}"
    );
    for action in ["comment", "set_state"] {
        let plan_err = rt
            .plan_action(
                services.begin_call(CallPurpose::Plan),
                ActionRequest::new(action, json!({}), json!({ "repositories": [REPO] }))
                    .with_resource(Some("issue".into())),
            )
            .await;
        assert!(
            matches!(plan_err, Err(CallError::Plugin(_))),
            "{action}: {plan_err:?}"
        );
    }

    // Verify PluginManager + CommandFinder resolution for `gh` command/secret provider.
    let bin = tmp.path().join("bin");
    fs::create_dir(&bin).unwrap();
    chmod(&bin, 0o755);
    let gh = bin.join("gh");
    fs::write(
        &gh,
        "#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then echo 'gh version 2.50.0'; fi\nif [ \"$1\" = \"auth\" ] && [ \"$2\" = \"token\" ]; then echo 'test-gh-wasm-token'; fi\n",
    )
    .unwrap();
    chmod(&gh, 0o755);

    let loaded = vec![LoadedPlugin {
        manifest: d.manifest().clone(),
        origin: d.origin(),
        backend: Ok(PluginBackend::Code(rt)),
        icons: Vec::new(),
        notes: Vec::new(),
    }];
    let manager = PluginManager::start(
        Store::open_in_memory().await.unwrap(),
        EventBus::new(256),
        Arc::new(StaticSecrets(Default::default())),
        loaded,
        ManagerConfig {
            commands: CommandFinder::new(vec![bin]),
            ..ManagerConfig::default()
        },
    )
    .await
    .unwrap();
    manager.run_due().await;
    let status = manager.get("github").await.unwrap();
    assert!(
        matches!(status.state, PluginState::NeedsSettings { .. }),
        "{status:?}"
    );
}

/// An open agent of `repo` on `branch`, working in `worktree`, made now.
fn agent_on(repo: RepoId, worktree: &Path, branch: &str) -> Agent {
    Agent {
        id: AgentId::new(),
        name: "agent".into(),
        color: palette()[0],
        repo_id: repo,
        worktree_path: worktree.to_path_buf(),
        branch: Some(branch.into()),
        harness_session_id: None,
        state: AgentState::Working,
        created_at: Utc::now(),
        closed_at: None,
        intent_id: None,
        program: AgentProgram::ClaudeCode,
        isolation: Isolation::Worktree,
        delivery: None,
        sandbox: None,
    }
}

#[tokio::test]
async fn a_pull_request_links_to_the_agent_on_its_branch_and_an_issue_to_its_intent() {
    let gh = github().await;
    gh.synced().await;
    let tmp = TempDir::new().unwrap_or_else(|e| panic!("tempdir: {e}"));
    let widgets = gh
        .repo(
            &tmp,
            "widgets",
            Some("https://github.com/octo-org/widgets.git"),
        )
        .await;
    let other = gh
        .repo(&tmp, "other", Some("https://github.com/octo/alpha.git"))
        .await;
    let repo_id = |repo: &Value| {
        serde_json::from_value::<RepoId>(repo["id"].clone())
            .unwrap_or_else(|e| panic!("repo id: {e}"))
    };
    // Three agents on the head branch of the fixture's open pull request 8:
    // one open in widgets, one in another repository, one closed in widgets.
    let on_knob = agent_on(repo_id(&widgets), &tmp.path().join("wt-knob"), "knob");
    let elsewhere = agent_on(repo_id(&other), &tmp.path().join("wt-other"), "knob");
    let mut closed = agent_on(repo_id(&widgets), &tmp.path().join("wt-closed"), "knob");
    closed.closed_at = Some(Utc::now());
    for agent in [&on_knob, &elsewhere, &closed] {
        gh.state
            .store
            .insert_agent(agent)
            .await
            .unwrap_or_else(|e| panic!("agent: {e}"));
    }
    let pr = format!("{REPO_ID}#8");
    let answer = gh
        .get(&format!(
            "/v1/plugins/github/resources/pull_request/links?item={}",
            percent(&pr)
        ))
        .await;
    assert_eq!(answer, json!({"agents": [on_knob.id], "intents": []}));
    // Another pull request names another branch.
    let other_pr = format!("{REPO_ID}#9");
    let answer = gh
        .get(&format!(
            "/v1/plugins/github/resources/pull_request/links?item={}",
            percent(&other_pr)
        ))
        .await;
    assert_eq!(answer, json!({"agents": [], "intents": []}));

    let issue_1 = format!("{REPO_ID}#1");
    let (status, intent) = gh
        .make_from_record(record_request("issue", &issue_1, &widgets["id"]))
        .await;
    assert_eq!(status, StatusCode::CREATED, "{intent}");
    let answer = gh
        .get(&format!(
            "/v1/plugins/github/resources/issue/links?item={}",
            percent(&issue_1)
        ))
        .await;
    assert_eq!(answer, json!({"agents": [], "intents": [intent["id"]]}));
    gh.assert_token_nowhere();
}

const HEAD: &str = "agent/mercury-1a2b3c4d";
const HEAD_SHA: &str = "1111111111111111111111111111111111111111";
const PULLS_POST: &str = "/repos/octo-org/widgets/pulls";

/// The fake's answers to the plan's three reads: the head at `sha`, `main`, no open pull request.
fn route_the_plan_s_reads(gh: &Github, sha: &str) {
    let branch =
        |name: &str, sha: &str| json!({ "name": name, "commit": { "sha": sha } }).to_string();
    gh.fake.route_method(
        "GET",
        &format!("/repos/octo-org/widgets/branches/{HEAD}"),
        Reply::status(200, &branch(HEAD, sha)),
    );
    gh.fake.route_method(
        "GET",
        "/repos/octo-org/widgets/branches/main",
        Reply::status(
            200,
            &branch("main", "2222222222222222222222222222222222222222"),
        ),
    );
    gh.fake.route_method(
        "GET",
        &format!(
            "/repos/octo-org/widgets/pulls?state=open&head=octo-org:{HEAD}&base=main&per_page=1"
        ),
        Reply::status(200, "[]"),
    );
}

/// The repository `widgets` (origin GitHub's widgets) and an agent of it on `HEAD`, stored.
async fn an_agent_of_widgets(gh: &Github, tmp: &TempDir) -> Agent {
    let widgets = gh
        .repo(
            tmp,
            "widgets",
            Some("https://github.com/octo-org/widgets.git"),
        )
        .await;
    let repo: RepoId =
        serde_json::from_value(widgets["id"].clone()).unwrap_or_else(|e| panic!("repo id: {e}"));
    let agent = agent_on(repo, &tmp.path().join("wt-mercury"), HEAD);
    gh.state
        .store
        .insert_agent(&agent)
        .await
        .unwrap_or_else(|e| panic!("agent: {e}"));
    agent
}

/// How many times the pull requests were listed.
fn pull_listings(gh: &Github) -> usize {
    gh.fake
        .seen()
        .iter()
        .filter(|s| s.method == "GET" && s.target == PULLS)
        .count()
}

#[tokio::test]
async fn github_opens_an_agent_s_pull_request_once_it_is_approved() {
    let gh = github().await;
    gh.synced().await;
    let tmp = TempDir::new().unwrap_or_else(|e| panic!("tempdir: {e}"));
    let agent = an_agent_of_widgets(&gh, &tmp).await;
    route_the_plan_s_reads(&gh, HEAD_SHA);
    let link = "https://github.com/octo-org/widgets/pull/12";
    gh.fake.route_method(
        "POST",
        PULLS_POST,
        Reply::status(201, &json!({ "number": 12, "html_url": link }).to_string()),
    );
    let path = format!("/v1/agents/{}/pull-request", agent.id);
    let draft = gh.get(&path).await;
    assert_eq!(
        (
            &draft["repository"],
            &draft["plugin_id"],
            &draft["head"],
            &draft["base"]
        ),
        (
            &json!(REPO_ID),
            &json!("github"),
            &json!(HEAD),
            &json!("main")
        ),
        "{draft}"
    );
    assert_eq!(
        (&draft["title"], &draft["offers_draft"]),
        (&json!(format!("Changes from {HEAD}")), &json!(true))
    );
    let (status, batch) = gh
        .call(
            Method::POST,
            &path,
            Some(json!({
                "title": "Parser reads an empty file", "body": "Two lines.\nAnd more.",
                "base": "main", "draft": true })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{batch}");
    let run = batch["runs"][0].clone();
    assert_eq!(run["state"], "proposed", "{run}");
    assert!(
        gh.fake.writes().is_empty(),
        "nothing is sent before approval"
    );
    let listings = pull_listings(&gh);
    gh.approve(&run).await;
    let ended = gh.until_ended(&run).await;
    assert_eq!(ended["state"], "done", "{ended}");
    let writes = gh.fake.writes();
    assert_eq!(writes.len(), 1, "{writes:?}");
    assert_eq!(
        (writes[0].method.as_str(), writes[0].target.as_str()),
        ("POST", PULLS_POST)
    );
    assert_eq!(
        serde_json::from_slice::<Value>(&writes[0].body)
            .unwrap_or_else(|e| panic!("the body: {e}")),
        json!({ "title": "Parser reads an empty file", "head": HEAD, "base": "main",
                "body": "Two lines.\nAnd more.", "draft": true })
    );
    let deadline = Instant::now() + PATIENCE;
    while pull_listings(&gh) == listings {
        assert!(
            Instant::now() < deadline,
            "no sync of the pull requests followed"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    gh.assert_token_nowhere();
}

#[tokio::test]
async fn a_push_between_the_proposal_and_the_approval_sends_nothing() {
    let gh = github().await;
    gh.synced().await;
    let tmp = TempDir::new().unwrap_or_else(|e| panic!("tempdir: {e}"));
    let agent = an_agent_of_widgets(&gh, &tmp).await;
    route_the_plan_s_reads(&gh, HEAD_SHA);
    let path = format!("/v1/agents/{}/pull-request", agent.id);
    let (status, batch) = gh
        .call(
            Method::POST,
            &path,
            Some(json!({ "title": "T", "base": "main" })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{batch}");
    let run = batch["runs"][0].clone();
    // The agent's branch moves on before the owner approves.
    route_the_plan_s_reads(&gh, "3333333333333333333333333333333333333333");
    gh.approve(&run).await;
    let ended = gh.until_ended(&run).await;
    assert_eq!(
        (&ended["state"], &ended["error"]),
        (&json!("conflict"), &json!(PLAN_CHANGED)),
        "{ended}"
    );
    assert_eq!(ended["requests_sent"], 0);
    assert!(gh.fake.writes().is_empty());
    assert_eq!(
        ended["plan"]["details"][0],
        json!(format!("{HEAD} is at 3333333 on GitHub now."))
    );
}

#[tokio::test]
async fn a_github_repository_record_carries_a_clone_address_the_clone_takes() {
    let gh = github().await;
    gh.synced().await;
    let page = gh
        .get("/v1/plugins/github/resources/repository/items?limit=100")
        .await;
    let record = page["items"]
        .as_array()
        .unwrap_or_else(|| panic!("no items: {page}"))
        .iter()
        .find(|item| item["id"] == REPO_ID)
        .unwrap_or_else(|| panic!("no {REPO_ID}"));
    let clone_url = record["fields"]["clone_url"]
        .as_str()
        .unwrap_or_else(|| panic!("no clone address: {record}"));
    let address = record_clone_address(REPO_ID, clone_url)
        .unwrap_or_else(|| panic!("the clone does not take {clone_url}"));
    assert_eq!(address.identity(), REPO_ID);
}
