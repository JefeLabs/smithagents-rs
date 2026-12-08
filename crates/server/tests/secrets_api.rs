//! The secrets routes through the daemon's router: the overview and a check,
//! setting and removing a plugin's pointer and a variable of the agent's
//! environment and each refusal's code, the CORS method, the
//! `secrets_updated` event a connected client gets, the client's calls, and
//! the proof that no value reaches an answer, an event, a log,
//! `secrets.toml` or the database.
//!
//! Every program a test runs is `sh`, a standard tool, a script the test
//! wrote into its own scratch folders, or the made-up vault
//! (`tests/bin/fake-vault`, copied there): the service's and the manager's
//! `CommandFinder` look in the fixture's own `bin` only, and each fixture has
//! a home of its own. A variable a test sets has a name no other test uses,
//! and a guard removes it also when an assertion fails. A fake value always
//! holds `5ecret`, which no answer, event, log line or file may hold.
#![cfg(unix)]

mod common;

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use axum::body::Body;
use axum::http::{header, HeaderMap, Method, Request, StatusCode};
use axum::middleware::{self, Next};
use futures::StreamExt;
use http_body_util::BodyExt;
use serde_json::{json, Value};
use smithagents_client::{Client, ClientError};
use smithagents_core::daemon::{DaemonInfo, DaemonToken};
use smithagents_core::event::EventKind;
use smithagents_core::secrets::{PointerInput, SecretOrigin, SecretState, SecretStatus};
use smithagents_plugin_host::{CallPurpose, CommandFinder, HostServices, HttpPolicy};
use smithagents_plugin_protocol::{Auth, HttpRequest, Manifest};
use smithagents_server::api::{router, AppState};
use smithagents_server::events::{DeltaHub, EventBus};
use smithagents_server::feedback::FeedbackService;
use smithagents_server::harness::fake::FakeHarness;
use smithagents_server::intents::{IntentService, IntentServiceConfig};
use smithagents_server::paths::Paths;
use smithagents_server::plugins::{LoadedPlugin, ManagerConfig, Origin, PluginManager};
use smithagents_server::repo_coord::RepoCoordinator;
use smithagents_server::secrets::{AgentEnvSource, SecretsService};
use smithagents_server::service::{AgentService, AgentServiceConfig};
use smithagents_server::store::Store;
use smithagents_server::tasks::TaskScope;
use tempfile::TempDir;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::Message;
use tower::ServiceExt;

use common::vault::{vault_plugin, FakeVault};

const TOKEN: &str = "test-token-123";
/// The most a wait for a connection or a frame is given: an upper bound for
/// a busy machine, never a pace anything must keep.
const PATIENCE: Duration = Duration::from_secs(60);

/// The PUT route's refusal of a body that is not a pointer the app may set.
const POINTER_BODY: &str = r#"the body must be {"kind": "env", "name": ...} or {"kind": "provider", "provider": ..., "reference": ...}"#;
/// The check route's refusal of a body that is not a check request.
const CHECK_BODY: &str = r#"the body must be {}, {"plugin_id": "<id>"} or {"agent_env": true}"#;
/// What the check warns of an `env` pointer whose variable every agent
/// inherits.
const INHERITED_POINTER: &str = "Agents of every daemon started from the same environment can \
                                 read the variable this points at. Point at a variable named \
                                 SMITHAGENTS_SECRET_…, a command or a provider.";
const COMMAND_BY_HAND: &str =
    "A command pointer is written in secrets.toml on the daemon's machine.";
const BAD_VARIABLE_NAME: &str =
    "A variable's name is a letter or _, then up to 127 letters, digits or _.";
/// The agent variable routes' `invalid_variable` sentences after
/// [`BAD_VARIABLE_NAME`]: a reserved name, and a 65th variable.
const RESERVED_VARIABLE: &str = "The names SMITHAGENTS_*, LD_*, DYLD_*, PATH and HOME are the \
                                 daemon's: an agent's variable cannot have one.";
const TOO_MANY_VARIABLES: &str = "This daemon's agents are given at most 64 variables.";
const NO_VARIABLE: &str = "no variable of that name";
/// The first line of a `secrets.toml` the daemon makes.
const HEADER: &str = "# Where SmithAgents finds secrets. Pointers only: never put a value here.";
const BAD_REFERENCE: &str =
    "A reference is 1 to 1024 characters, holds no control character and does not begin with -.";
const BAD_PROVIDER: &str = "A provider is named by its plugin id.";
/// The route's refusal of a provider no plugin is: fixed, since the id is
/// the client's own text.
const UNKNOWN_PROVIDER: &str = "no plugin by that name provides secrets";
const OTHERS_CAN_WRITE: &str = "secrets.toml cannot be used: it is writable by group or others";

const GH_COMMAND: &str = "[[commands]]\nname = \"gh\"\nlabel = \"GitHub CLI\"\n";
const GH_TOKEN: &str = "[[secrets]]\nkey = \"token\"\nlabel = \"GitHub sign-in\"\n\
                        help = \"Run: gh auth login\"\n\
                        from_command = { command = \"gh\", args = [\"auth\", \"token\"] }\n";
const TOKEN_SECRET: &str = "[[secrets]]\nkey = \"token\"\nlabel = \"Token\"\n";

fn manifest(id: &str, extra: &str) -> Manifest {
    Manifest::parse(&format!(
        "id = \"{id}\"\nname = \"Plugin {id}\"\nversion = \"1.0.0\"\ncontract = 1\n\
         host = \"in-process\"\nhosts = [\"api.example.com\"]\n{extra}"
    ))
    .unwrap()
}

/// `plain-plug`'s manifest plus `localhost`, the one name that resolves
/// without the network. `Manifest::parse` refuses it (it has no dot), so it
/// is added after parsing, as `crates/plugin-host/tests/http_policy.rs` does.
fn plain_manifest() -> Manifest {
    let mut m = manifest("plain-plug", TOKEN_SECRET);
    m.add_loopback_host_for_test();
    m
}

/// A plugin whose runtime never loads: the service reads only its manifest,
/// and the manager lists it as failed to load and never calls it.
fn loaded(manifest: Manifest, origin: Origin) -> LoadedPlugin {
    LoadedPlugin {
        manifest,
        origin,
        backend: Err("never runs".into()),
        icons: Vec::new(),
        notes: Vec::new(),
    }
}

/// `fixture-gh` (built in, its token from `gh auth token` when nothing else
/// points anywhere), `plain-plug` and `fail-plug` (installed), each
/// declaring `token`.
fn plugins() -> Vec<LoadedPlugin> {
    vec![
        loaded(
            manifest("fixture-gh", &format!("{GH_COMMAND}{GH_TOKEN}")),
            Origin::Builtin,
        ),
        loaded(plain_manifest(), Origin::Installed),
        loaded(manifest("fail-plug", TOKEN_SECRET), Origin::Installed),
    ]
}

/// [`plugins`], `leak-plug` (installed, declaring `token`), `pasted-plug`
/// (installed, declaring `token` and `vault`) and the made-up vault
/// `fake-vault` (built in, a provider), for the leak test alone:
/// `leak-plug`'s daemon variable is set for the whole process while that test
/// runs, so no other fixture has a plugin it names.
fn plugins_with_leak_plug() -> Vec<LoadedPlugin> {
    let mut plugins = plugins();
    plugins.push(loaded(
        manifest("leak-plug", TOKEN_SECRET),
        Origin::Installed,
    ));
    plugins.push(loaded(
        manifest(
            "pasted-plug",
            &format!("{TOKEN_SECRET}[[secrets]]\nkey = \"vault\"\nlabel = \"Vault\"\n"),
        ),
        Origin::Installed,
    ));
    plugins.push(vault_plugin());
    plugins
}

/// A token pasted where a variable's name belongs: a name by the rule, so
/// the file can be used, and never a set variable.
const PASTED_NAME: &str = "ghp_fake5ecret0000000000000000000000000000";
/// A token-like text pasted where a provider's id belongs: a plugin id by the
/// rule, and no plugin's.
const PASTED_PROVIDER: &str = "fake-5ecret-vault";
/// A token-like text pasted where a reference belongs: a reference by the
/// rule.
const PASTED_REFERENCE: &str = "team/ref-5ecret0000000000000000000000000";

/// `text` without the pasted names and reference, which an answer and the
/// owner's file may hold: the overview names an entry's variable, provider
/// and reference, as the owner wrote them, to the owner's app. The log may
/// hold none of them.
fn without_pasted(text: &str) -> String {
    text.replace(PASTED_NAME, "")
        .replace(PASTED_PROVIDER, "")
        .replace(PASTED_REFERENCE, "")
}

/// Writes an executable shell script at `path`.
fn script(path: &Path, body: &str) {
    fs::write(path, format!("#!/bin/sh\n{body}\n")).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
}

/// The lines of a file, none when it is missing.
fn lines(path: &Path) -> Vec<String> {
    fs::read_to_string(path)
        .map(|text| text.lines().map(str::to_owned).collect())
        .unwrap_or_default()
}

/// Removes a variable the test set when dropped, also when an assertion
/// fails first.
struct Unset(&'static str);

impl Drop for Unset {
    fn drop(&mut self) {
        std::env::remove_var(self.0);
    }
}

fn set_var(name: &'static str, value: &str) -> Unset {
    std::env::set_var(name, value);
    Unset(name)
}

/// Captured log output.
#[derive(Clone, Default)]
struct Logs(Arc<Mutex<Vec<u8>>>);

impl std::io::Write for Logs {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl Logs {
    fn text(&self) -> String {
        String::from_utf8_lossy(&self.0.lock().unwrap()).into_owned()
    }
}

/// Everything this test binary logs, from every test and every thread, at
/// every level. Global on purpose, as in `plugin_manager.rs`: a subscriber
/// set for one thread misses events whose call site another test's thread
/// reached first, and a line logged off the test's thread (a detached
/// route, a blocking task, another worker) is seen too.
fn logs() -> &'static Logs {
    static LOGS: OnceLock<Logs> = OnceLock::new();
    LOGS.get_or_init(|| {
        let logs = Logs::default();
        let sink = logs.clone();
        let subscriber = tracing_subscriber::fmt()
            .with_writer(move || sink.clone())
            .with_ansi(false)
            .with_max_level(tracing::Level::TRACE)
            .finish();
        tracing::subscriber::set_global_default(subscriber).expect("the only global subscriber");
        logs
    })
}

/// A router over a scratch home, with the store in a file beside it, the
/// plugins given to the secrets service and to the manager, and a `bin`
/// that only their `CommandFinder` searches.
struct Fx {
    tmp: TempDir,
    home: PathBuf,
    bin: PathBuf,
    scratch: PathBuf,
    state: AppState,
}

/// [`fixture_with`] the three plugins of [`plugins`].
async fn fixture() -> Fx {
    fixture_with(plugins).await
}

/// A fixture whose service and manager each get the list `make` makes.
async fn fixture_with(make: fn() -> Vec<LoadedPlugin>) -> Fx {
    fixture_with_harness(make, FakeHarness::scripted(vec![])).await
}

/// [`fixture_with`], whose agents' turns and polish passes `harness` runs.
async fn fixture_with_harness(make: fn() -> Vec<LoadedPlugin>, harness: FakeHarness) -> Fx {
    let tmp = TempDir::new().unwrap();
    let store = Store::open(&tmp.path().join("smithagents.db"))
        .await
        .unwrap();
    let bus = EventBus::new(1024);
    let paths = Paths {
        home: tmp.path().join("home"),
    };
    paths.ensure_dirs().unwrap();
    let dir = |name: &str| {
        let path = tmp.path().join(name);
        fs::create_dir(&path).unwrap();
        path
    };
    let (bin, scratch) = (dir("bin"), dir("scratch"));
    let deltas = DeltaHub::new();
    let tasks = TaskScope::new();
    let repo_coord = RepoCoordinator::new(store.clone(), paths.clone());
    let commands = CommandFinder::new(vec![bin.clone()]);
    let (plugins, secrets) = PluginManager::start_with_secrets(
        store.clone(),
        bus.clone(),
        make(),
        ManagerConfig {
            commands: commands.clone(),
            ..ManagerConfig::default()
        },
        |view, plugins| {
            let svc = SecretsService::new(&paths, plugins, commands, bus.clone(), Some(view));
            (Arc::new(svc.clone()), svc)
        },
    )
    .await
    .unwrap();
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
        agent_env: Some(Arc::new(secrets.clone())),
    });
    let intents = IntentService::new(IntentServiceConfig {
        store: store.clone(),
        bus: bus.clone(),
        harness: Arc::new(harness),
        agents: service.clone(),
        paths: paths.clone(),
        kicker: None,
        tasks: tasks.clone(),
    });
    let feedback = FeedbackService::new(
        store.clone(),
        intents.clone(),
        service.clone(),
        repo_coord,
        plugins.clone(),
        paths.clone(),
        tasks.clone(),
    );
    let state = AppState {
        service,
        intents,
        feedback,
        bus,
        deltas,
        store,
        plugins,
        secrets,
        limits: None,
        programs: None,
        sign_ins: None,
        monitors: None,
        tasks,
        token: Arc::from(TOKEN),
        instance_id: Arc::from("0123456789abcdef"),
        ws_clients: Arc::new(AtomicUsize::new(0)),
        started_at: Instant::now(),
    };
    Fx {
        home: paths.home.clone(),
        tmp,
        bin,
        scratch,
        state,
    }
}

impl Fx {
    /// Sends `body` as it is, with the valid token; the status and the
    /// answer's text.
    async fn send(&self, method: Method, uri: &str, body: &str) -> (StatusCode, String) {
        let req = Request::builder()
            .method(method)
            .uri(uri)
            .header(header::HOST, "127.0.0.1")
            .header(header::AUTHORIZATION, format!("Bearer {TOKEN}"))
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(body.to_owned()))
            .unwrap();
        let resp = router(self.state.clone()).oneshot(req).await.unwrap();
        let status = resp.status();
        let bytes = resp.into_body().collect().await.unwrap().to_bytes();
        (status, String::from_utf8(bytes.to_vec()).unwrap())
    }

    /// [`Fx::send`] of `body` as JSON (none for `None`), the answer as JSON.
    async fn call(&self, method: Method, uri: &str, body: Option<Value>) -> (StatusCode, Value) {
        let body = body.map(|v| v.to_string()).unwrap_or_default();
        let (status, text) = self.send(method, uri, &body).await;
        let json = serde_json::from_str(&text).unwrap_or_else(|_| panic!("not JSON: {text}"));
        (status, json)
    }

    fn file(&self) -> PathBuf {
        self.home.join("secrets.toml")
    }

    /// Replaces `secrets.toml` with `text` and `mode`, as an editor that
    /// saves to a new file and renames it does.
    fn write(&self, text: &str, mode: u32) {
        let new = self.home.join("secrets.toml.new");
        fs::write(&new, text).unwrap();
        fs::set_permissions(&new, fs::Permissions::from_mode(mode)).unwrap();
        fs::rename(&new, self.file()).unwrap();
    }

    fn read(&self) -> String {
        fs::read_to_string(self.file()).unwrap_or_default()
    }

    /// Writes `bin/gh`, which logs each run's arguments and then runs `body`.
    fn gh(&self, body: &str) {
        let log = self.scratch.join("gh.log");
        script(
            &self.bin.join("gh"),
            &format!("printf '%s\\n' \"$*\" >> '{}'\n{body}", log.display()),
        );
    }

    /// Every run of `bin/gh`, as its arguments.
    fn gh_runs(&self) -> Vec<String> {
        lines(&self.scratch.join("gh.log"))
    }

    /// Every event the bus carried, as the WebSocket would send them.
    fn events(&self) -> String {
        let backlog = self.state.bus.subscribe(Some(0)).unwrap().backlog;
        serde_json::to_string(&backlog).unwrap()
    }

    /// Serves the router on a loopback listener, recording each request's
    /// method, path and body as the router received them.
    async fn serve(&self) -> (std::net::SocketAddr, Arc<Mutex<Vec<Seen>>>) {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let record = seen.clone();
        let app = router(self.state.clone()).layer(middleware::from_fn(
            move |req: Request<Body>, next: Next| {
                let record = record.clone();
                async move {
                    let (parts, body) = req.into_parts();
                    let bytes = body.collect().await.unwrap().to_bytes();
                    record.lock().unwrap().push(Seen {
                        method: parts.method.to_string(),
                        path: parts.uri.path().to_owned(),
                        body: String::from_utf8_lossy(&bytes).into_owned(),
                    });
                    next.run(Request::from_parts(parts, Body::from(bytes)))
                        .await
                }
            },
        ));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        (addr, seen)
    }

    /// Waits until `want` clients are connected. The bound is only an upper
    /// one, for a busy machine: nothing needs the count to move fast.
    async fn wait_for_clients(&self, want: usize) {
        let deadline = Instant::now() + PATIENCE;
        while Instant::now() < deadline {
            if self.state.ws_clients.load(Ordering::SeqCst) == want {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("ws_clients never reached {want} within {PATIENCE:?}");
    }
}

/// A request as the router received it.
#[derive(Debug, Clone, PartialEq)]
struct Seen {
    method: String,
    path: String,
    body: String,
}

fn seen(method: &str, path: &str, body: &str) -> Seen {
    Seen {
        method: method.into(),
        path: path.into(),
        body: body.into(),
    }
}

/// The status of `plugin`'s `key` in an overview's JSON.
fn secret_in<'a>(overview: &'a Value, plugin: &str, key: &str) -> &'a Value {
    overview["plugins"]
        .as_array()
        .and_then(|plugins| plugins.iter().find(|p| p["plugin_id"] == plugin))
        .and_then(|p| p["secrets"].as_array())
        .and_then(|secrets| secrets.iter().find(|s| s["key"] == key))
        .unwrap_or_else(|| panic!("{plugin}.{key} is in {overview}"))
}

/// `status` without its `checked_at`, which must be a time.
fn timeless(mut status: Value) -> Value {
    let at = status["checked_at"].take();
    assert!(
        at.as_str()
            .is_some_and(|at| chrono::DateTime::parse_from_rfc3339(at).is_ok()),
        "checked_at {at}"
    );
    status
}

fn assert_no_value(text: &str) {
    assert!(!text.contains("5ecret"), "{text}");
}

#[tokio::test]
async fn the_overview_and_a_check() {
    let logs = logs();
    let fx = fixture().await;
    fx.gh("echo gh-5ecret");
    let (status, body) = fx.call(Method::GET, "/v1/secrets", None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        secret_in(&body, "fixture-gh", "token")["state"],
        "unchecked"
    );
    assert_eq!(fx.gh_runs(), Vec::<String>::new());

    let (status, body) = fx
        .call(
            Method::POST,
            "/v1/secrets/check",
            Some(json!({"plugin_id": "fixture-gh"})),
        )
        .await;
    assert_eq!(
        (status, &secret_in(&body, "fixture-gh", "token")["state"]),
        (StatusCode::OK, &json!("ok"))
    );
    // Only the scope ran.
    assert_eq!(
        secret_in(&body, "plain-plug", "token")["state"],
        "unchecked"
    );
    assert_eq!(fx.gh_runs(), ["auth token"]);
    assert_no_value(&body.to_string());

    // An unknown plugin id is not echoed back.
    let (status, body) = fx
        .call(
            Method::POST,
            "/v1/secrets/check",
            Some(json!({"plugin_id": "no-such-5ecret"})),
        )
        .await;
    assert_eq!(
        (status, body),
        (
            StatusCode::NOT_FOUND,
            json!({"error": "plugin_not_found", "message": "no such plugin"})
        )
    );

    // A body that is not a check request is refused with the fixed
    // sentence, never the parser's, which would quote what it met.
    for body in [
        json!({"plugin_id": 7}).to_string(),
        // Neither form: `null` would read as absent, a check of everything.
        json!({"plugin_id": null}).to_string(),
        json!({"plugin_id": "fixture-gh", "token": "check-5ecret"}).to_string(),
        json!({"agent_env": "check-5ecret"}).to_string(),
        // `null` is no `false`: neither is it taken for a check of
        // everything.
        json!({"agent_env": null}).to_string(),
        // Two scopes at once is neither form.
        json!({"plugin_id": "fixture-gh", "agent_env": true}).to_string(),
        json!({"plugin_id": null, "agent_env": true}).to_string(),
        json!({"plugin_id": ["check-5ecret"]}).to_string(),
        json!("check-5ecret").to_string(),
        // serde reads a struct from a list of its fields too: not here.
        json!(["fixture-gh"]).to_string(),
        "not JSON check-5ecret".to_string(),
        String::new(),
    ] {
        let (status, text) = fx.send(Method::POST, "/v1/secrets/check", &body).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}: {text}");
        assert_eq!(
            serde_json::from_str::<Value>(&text).unwrap(),
            json!({"error": "bad_request", "message": CHECK_BODY}),
            "{body}"
        );
    }
    assert_eq!(fx.gh_runs(), ["auth token"], "a refusal runs nothing");
    assert_no_value(&logs.text());
}

#[tokio::test]
async fn a_plugin_pointer_is_set_and_removed_and_each_refusal_has_its_code() {
    let logs = logs();
    let fx = fixture().await;
    let url = "/v1/secrets/plugins/plain-plug/token";
    let (status, body) = fx
        .call(
            Method::PUT,
            url,
            Some(json!({"kind": "env", "name": "A1_API_SET_V1"})),
        )
        .await;
    assert_eq!(
        (status, &body["origin"]),
        (
            StatusCode::OK,
            &json!({"kind": "env", "name": "A1_API_SET_V1"})
        )
    );
    assert_eq!(body["state"], "empty");
    assert_eq!(body["message"], "the variable A1_API_SET_V1 is not set");
    assert!(fx.read().contains("A1_API_SET_V1"), "{}", fx.read());

    let (status, body) = fx.call(Method::DELETE, url, None).await;
    assert_eq!(
        (status, &body["origin"], &body["state"]),
        (StatusCode::OK, &json!({"kind": "none"}), &json!("not_set"))
    );
    assert!(!fx.read().contains("A1_API_SET_V1"), "{}", fx.read());

    // Each refusal: its status, code and fixed sentence, and a fake value in
    // the wrong place, or in the path, is never echoed back.
    let unknown_plugin = "/v1/secrets/plugins/no-such-5ecret/token";
    let unknown_key = "/v1/secrets/plugins/plain-plug/nope-5ecret";
    for (method, path, body, want, code, message) in [
        (
            Method::PUT,
            url,
            json!({"kind": "command", "program": "sh", "args": ["cmd-5ecret"]}).to_string(),
            400,
            "invalid_pointer",
            COMMAND_BY_HAND,
        ),
        (
            Method::PUT,
            url,
            json!({"kind": "command", "command": ["sh", "-c", "echo cmd-5ecret"]}).to_string(),
            400,
            "invalid_pointer",
            COMMAND_BY_HAND,
        ),
        (
            Method::PUT,
            url,
            json!({"kind": "env", "name": "1X-5ecret"}).to_string(),
            400,
            "invalid_pointer",
            BAD_VARIABLE_NAME,
        ),
        (
            Method::PUT,
            url,
            json!({"kind": "provider", "provider": "fake-vault", "reference": "-x-5ecret"})
                .to_string(),
            400,
            "invalid_pointer",
            BAD_REFERENCE,
        ),
        (
            Method::PUT,
            url,
            json!({"kind": "provider", "provider": "Fake_5ecret", "reference": "team/x"})
                .to_string(),
            400,
            "invalid_pointer",
            BAD_PROVIDER,
        ),
        (
            Method::PUT,
            url,
            json!({"kind": "provider", "provider": "fake-vault", "reference": "team/x-5ecret"})
                .to_string(),
            400,
            "unknown_provider",
            UNKNOWN_PROVIDER,
        ),
        // A provider's id is the client's text too: not repeated.
        (
            Method::PUT,
            url,
            json!({"kind": "provider", "provider": "fake-5ecret", "reference": "x"}).to_string(),
            400,
            "unknown_provider",
            UNKNOWN_PROVIDER,
        ),
        (
            Method::PUT,
            url,
            json!({"kind": "env", "name": "X", "value": "body-5ecret"}).to_string(),
            400,
            "bad_request",
            POINTER_BODY,
        ),
        (
            Method::PUT,
            url,
            json!({"kind": "env", "name": 12}).to_string(),
            400,
            "bad_request",
            POINTER_BODY,
        ),
        (
            Method::PUT,
            url,
            json!({"kind": "provider", "provider": 7, "reference": "ref-5ecret"}).to_string(),
            400,
            "bad_request",
            POINTER_BODY,
        ),
        (
            Method::PUT,
            url,
            json!({"kind": "kind-5ecret"}).to_string(),
            400,
            "bad_request",
            POINTER_BODY,
        ),
        // serde reads an enum tagged inside from a list too: not here.
        (
            Method::PUT,
            url,
            json!(["env", "body-5ecret"]).to_string(),
            400,
            "bad_request",
            POINTER_BODY,
        ),
        (
            Method::PUT,
            url,
            json!(["command", "cmd-5ecret"]).to_string(),
            400,
            "bad_request",
            POINTER_BODY,
        ),
        (
            Method::PUT,
            url,
            "not JSON body-5ecret".to_string(),
            400,
            "bad_request",
            POINTER_BODY,
        ),
        (
            Method::PUT,
            url,
            String::new(),
            400,
            "bad_request",
            POINTER_BODY,
        ),
        (
            Method::PUT,
            unknown_plugin,
            json!({"kind": "env", "name": "X"}).to_string(),
            404,
            "plugin_not_found",
            "no such plugin",
        ),
        (
            Method::PUT,
            unknown_key,
            json!({"kind": "env", "name": "X"}).to_string(),
            404,
            "secret_not_declared",
            "the plugin declares no secret with that key",
        ),
        (
            Method::DELETE,
            unknown_key,
            String::new(),
            404,
            "secret_not_declared",
            "the plugin declares no secret with that key",
        ),
        (
            Method::DELETE,
            unknown_plugin,
            String::new(),
            404,
            "plugin_not_found",
            "no such plugin",
        ),
    ] {
        let (status, text) = fx.send(method.clone(), path, &body).await;
        assert_eq!(status.as_u16(), want, "{method} {path} {body}: {text}");
        assert_eq!(
            serde_json::from_str::<Value>(&text).unwrap(),
            json!({"error": code, "message": message}),
            "{method} {path} {body}"
        );
    }
    assert!(!fx.file().exists() || !fx.read().contains("5ecret"));
    // A path segment that is not UTF-8 is refused before the route, naming
    // the segment only.
    for method in [Method::PUT, Method::DELETE] {
        let (status, text) = fx
            .send(method, "/v1/secrets/plugins/plain-plug/%FF-5ecret", "{}")
            .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{text}");
        assert_no_value(&text);
    }

    // A file that cannot be used is not written over: its sentence, and its
    // bytes as they were.
    let text = "# the owner's own notes\n[plain-plug]\ntoken = { env = \"A1_API_SET_V1\" }\n";
    fx.write(text, 0o666);
    for (method, body) in [
        (
            Method::PUT,
            json!({"kind": "env", "name": "A1_API_OTHER_V1"}).to_string(),
        ),
        (Method::DELETE, String::new()),
    ] {
        let (status, text) = fx.send(method.clone(), url, &body).await;
        assert_eq!(status, StatusCode::CONFLICT, "{method}: {text}");
        assert_eq!(
            serde_json::from_str::<Value>(&text).unwrap(),
            json!({"error": "secrets_file_unusable", "message": OTHERS_CAN_WRITE})
        );
    }
    assert_eq!(fx.read(), text);
    let mode = fs::metadata(fx.file()).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o666);

    // The file's sentence names a table, a key or a line, never what a line
    // holds.
    for (text, sentence) in [
        (
            "[plain-plug]\ntoken = { value = \"file-5ecret\" }\n",
            "secrets.toml cannot be used: plain-plug.token must be { env = ... }, \
             { command = [...] } or { provider = ..., reference = ... }",
        ),
        (
            "[plain-plug]\ntoken = \"file-5ecret\n",
            "secrets.toml cannot be used: it is not valid TOML (line 2)",
        ),
    ] {
        fx.write(text, 0o600);
        let (status, answer) = fx
            .send(
                Method::PUT,
                url,
                &json!({"kind": "env", "name": "A1_API_OTHER_V1"}).to_string(),
            )
            .await;
        assert_eq!(status, StatusCode::CONFLICT, "{answer}");
        assert_eq!(
            serde_json::from_str::<Value>(&answer).unwrap(),
            json!({"error": "secrets_file_unusable", "message": sentence})
        );
        assert_eq!(fx.read(), text);
    }

    // A home the daemon cannot write in.
    fs::remove_file(fx.file()).unwrap();
    fs::set_permissions(&fx.home, fs::Permissions::from_mode(0o500)).unwrap();
    struct Restore<'a>(&'a Path);
    impl Drop for Restore<'_> {
        fn drop(&mut self) {
            let _ = fs::set_permissions(self.0, fs::Permissions::from_mode(0o700));
        }
    }
    let restore = Restore(&fx.home);
    // A user the file system lets write anyway (root) has nothing to test.
    let probe = fx.home.join("probe");
    if fs::write(&probe, "").is_ok() {
        fs::remove_file(&probe).unwrap();
    } else {
        let (status, body) = fx
            .call(
                Method::PUT,
                url,
                Some(json!({"kind": "env", "name": "A1_API_OTHER_V1"})),
            )
            .await;
        assert_eq!(
            (status, body),
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                json!({"error": "io_error", "message": "secrets.toml could not be written."})
            )
        );
        assert!(!fx.file().exists());
    }
    drop(restore);
    let mode = fs::metadata(&fx.home).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o700);
    assert_no_value(&logs.text());
}

/// The route of the agent's variable `name`, as it is put in the path.
fn variable_url(name: &str) -> String {
    format!("/v1/secrets/agent-env/{name}")
}

/// The variables an overview's JSON lists, each as its name and state.
fn variables_in(overview: &Value) -> Vec<String> {
    overview["agent_env"]
        .as_array()
        .unwrap_or_else(|| panic!("agent_env is a list: {overview}"))
        .iter()
        .map(|v| {
            format!(
                "{} {}",
                v["name"].as_str().unwrap(),
                v["state"].as_str().unwrap()
            )
        })
        .collect()
}

/// `POST /v1/secrets/check` of `body`, which must be answered 200; the
/// overview.
async fn checked(fx: &Fx, body: Value) -> Value {
    let (status, o) = fx
        .call(Method::POST, "/v1/secrets/check", Some(body.clone()))
        .await;
    assert_eq!(status, StatusCode::OK, "{body}: {o}");
    assert_no_value(&o.to_string());
    o
}

// The agent's environment through its routes: variables set, each scope of
// a check, the variables removed, and each refusal with its code and
// sentence, which writes nothing.
#[tokio::test]
async fn an_agent_variable_is_set_checked_and_removed_through_the_routes() {
    let logs = logs();
    let fx = fixture().await;
    fx.gh("echo gh-5ecret");
    let _ok = set_var("A1_API_AGENT_OK_V1", "agent-5ecret");
    let url = variable_url("GH_TOKEN");
    let (status, body) = fx
        .call(
            Method::PUT,
            &url,
            Some(json!({"kind": "env", "name": "A1_API_AGENT_V1"})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        timeless(body),
        json!({
            "name": "GH_TOKEN",
            "origin": {"kind": "env", "name": "A1_API_AGENT_V1"},
            "state": "empty",
            "message": "the variable A1_API_AGENT_V1 is not set",
            "checked_at": null,
            "warning": INHERITED_POINTER
        })
    );
    assert_eq!(
        fx.read(),
        format!("{HEADER}\n\n[agent_env]\nGH_TOKEN = {{ env = \"A1_API_AGENT_V1\" }}\n")
    );
    let (status, body) = fx
        .call(
            Method::PUT,
            &variable_url("NPM_TOKEN"),
            Some(json!({"kind": "env", "name": "A1_API_AGENT_OK_V1"})),
        )
        .await;
    assert_eq!(
        (status, &body["state"], &body["message"]),
        (StatusCode::OK, &json!("ok"), &json!(null))
    );
    assert_eq!(body["warning"], INHERITED_POINTER);
    assert_no_value(&body.to_string());
    assert_eq!(
        fx.gh_runs(),
        Vec::<String>::new(),
        "no plugin secret was resolved"
    );

    // A variable whose command, written by hand, counts its runs: each
    // scope of a check runs what it covers. `{}` and `{"agent_env": false}`
    // are each a check of everything, the variables with the plugins'
    // secrets.
    let runs = fx.scratch.join("runs.log");
    let counts = fx.scratch.join("counts.sh");
    script(
        &counts,
        &format!("echo run >> '{}'\necho run-5ecret", runs.display()),
    );
    fx.write(
        &format!(
            "{}RUNS = {{ command = [\"sh\", \"{}\"] }}\n",
            fx.read(),
            counts.display()
        ),
        0o600,
    );
    let (status, o) = fx.call(Method::GET, "/v1/secrets", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        variables_in(&o),
        ["GH_TOKEN empty", "NPM_TOKEN ok", "RUNS unchecked"]
    );
    // The overview warns of each `env` pointer whose variable agents
    // inherit, and of nothing else.
    let warnings: Vec<&Value> = o["agent_env"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| &v["warning"])
        .collect();
    assert_eq!(
        warnings,
        [
            &json!(INHERITED_POINTER),
            &json!(INHERITED_POINTER),
            &json!(null)
        ]
    );
    let all_found = ["GH_TOKEN empty", "NPM_TOKEN ok", "RUNS ok"];
    let o = checked(&fx, json!({"agent_env": true})).await;
    assert_eq!(variables_in(&o), all_found);
    assert_eq!(
        timeless(o["agent_env"][2].clone()),
        json!({
            "name": "RUNS",
            "origin": {"kind": "command", "program": "sh", "args": 1},
            "state": "ok",
            "message": null,
            "checked_at": null,
            "warning": null
        })
    );
    assert_eq!(secret_in(&o, "fixture-gh", "token")["state"], "unchecked");
    let counted = || (lines(&runs).len(), fx.gh_runs().len());
    assert_eq!(counted(), (1, 0), "the variables only");
    checked(&fx, json!({"plugin_id": "fixture-gh"})).await;
    assert_eq!(counted(), (1, 1), "the plugin only");
    checked(&fx, json!({"plugin_id": "fixture-gh", "agent_env": false})).await;
    assert_eq!(counted(), (1, 2), "`false` is as absent");
    for (body, want) in [(json!({}), (2, 3)), (json!({"agent_env": false}), (3, 4))] {
        let o = checked(&fx, body.clone()).await;
        assert_eq!(counted(), want, "{body}: everything");
        assert_eq!(variables_in(&o), all_found);
        assert_eq!(secret_in(&o, "fixture-gh", "token")["state"], "ok");
    }

    // A removal answers nothing; its last variable gone, the table goes.
    for name in ["RUNS", "NPM_TOKEN", "GH_TOKEN"] {
        let (status, text) = fx.send(Method::DELETE, &variable_url(name), "").await;
        assert_eq!(
            (status, text.as_str()),
            (StatusCode::NO_CONTENT, ""),
            "{name}"
        );
    }
    assert_eq!(fx.read(), format!("{HEADER}\n\n"));
    let (_, o) = fx.call(Method::GET, "/v1/secrets", None).await;
    assert_eq!(o["agent_env"], json!([]));

    // Each refusal: its status, code and sentence, and the file as it was,
    // byte for byte. A name or a value the request holds is never repeated.
    let (status, _) = fx
        .call(
            Method::PUT,
            &url,
            Some(json!({"kind": "env", "name": "A1_API_AGENT_V1"})),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    let before = fx.read();
    let env_x = json!({"kind": "env", "name": "X"}).to_string();
    let command = json!({"kind": "command", "program": "sh", "args": 1}).to_string();
    let none = String::new();
    for (method, path, body, want, code, message) in [
        (
            Method::DELETE,
            variable_url("NPM_TOKEN"),
            none.clone(),
            404,
            "variable_not_found",
            NO_VARIABLE,
        ),
        // A name no variable can have is no variable's either.
        (
            Method::DELETE,
            variable_url("PATH"),
            none.clone(),
            404,
            "variable_not_found",
            NO_VARIABLE,
        ),
        (
            Method::PUT,
            variable_url("1X"),
            env_x.clone(),
            400,
            "invalid_variable",
            BAD_VARIABLE_NAME,
        ),
        (
            Method::PUT,
            variable_url("GH-TOKEN-5ecret"),
            env_x.clone(),
            400,
            "invalid_variable",
            BAD_VARIABLE_NAME,
        ),
        (
            Method::PUT,
            variable_url(&"A".repeat(129)),
            env_x.clone(),
            400,
            "invalid_variable",
            BAD_VARIABLE_NAME,
        ),
        // One segment, with its `/`: this route's still.
        (
            Method::PUT,
            variable_url("GH%2FTOKEN"),
            env_x.clone(),
            400,
            "invalid_variable",
            BAD_VARIABLE_NAME,
        ),
        (
            Method::PUT,
            variable_url("PATH"),
            env_x.clone(),
            400,
            "invalid_variable",
            RESERVED_VARIABLE,
        ),
        (
            Method::PUT,
            variable_url("HOME"),
            env_x.clone(),
            400,
            "invalid_variable",
            RESERVED_VARIABLE,
        ),
        (
            Method::PUT,
            variable_url("LD_PRELOAD"),
            env_x.clone(),
            400,
            "invalid_variable",
            RESERVED_VARIABLE,
        ),
        (
            Method::PUT,
            variable_url("DYLD_INSERT_LIBRARIES"),
            env_x.clone(),
            400,
            "invalid_variable",
            RESERVED_VARIABLE,
        ),
        (
            Method::PUT,
            variable_url("SMITHAGENTS_HOME"),
            env_x.clone(),
            400,
            "invalid_variable",
            RESERVED_VARIABLE,
        ),
        // The body's form first, then the name, then the pointer's rules.
        (
            Method::PUT,
            variable_url("PATH"),
            "not JSON body-5ecret".into(),
            400,
            "bad_request",
            POINTER_BODY,
        ),
        (
            Method::PUT,
            variable_url("PATH"),
            command.clone(),
            400,
            "invalid_pointer",
            COMMAND_BY_HAND,
        ),
        (
            Method::PUT,
            variable_url("PATH"),
            json!({"kind": "env", "name": "1X"}).to_string(),
            400,
            "invalid_variable",
            RESERVED_VARIABLE,
        ),
        (
            Method::PUT,
            url.clone(),
            command,
            400,
            "invalid_pointer",
            COMMAND_BY_HAND,
        ),
        (
            Method::PUT,
            url.clone(),
            json!({"kind": "command", "command": ["sh", "-c", "echo cmd-5ecret"]}).to_string(),
            400,
            "invalid_pointer",
            COMMAND_BY_HAND,
        ),
        (
            Method::PUT,
            url.clone(),
            json!({"kind": "env", "name": "1X-5ecret"}).to_string(),
            400,
            "invalid_pointer",
            BAD_VARIABLE_NAME,
        ),
        (
            Method::PUT,
            url.clone(),
            json!({"kind": "provider", "provider": "Fake_5ecret", "reference": "team/x"})
                .to_string(),
            400,
            "invalid_pointer",
            BAD_PROVIDER,
        ),
        (
            Method::PUT,
            url.clone(),
            json!({"kind": "provider", "provider": "fake-vault", "reference": "-x-5ecret"})
                .to_string(),
            400,
            "invalid_pointer",
            BAD_REFERENCE,
        ),
        (
            Method::PUT,
            url.clone(),
            json!({"kind": "provider", "provider": "no-vault", "reference": "x-5ecret"})
                .to_string(),
            400,
            "unknown_provider",
            UNKNOWN_PROVIDER,
        ),
        (
            Method::PUT,
            url.clone(),
            json!({"kind": "env", "name": "X", "value": "body-5ecret"}).to_string(),
            400,
            "bad_request",
            POINTER_BODY,
        ),
        (
            Method::PUT,
            url.clone(),
            json!(["env", "body-5ecret"]).to_string(),
            400,
            "bad_request",
            POINTER_BODY,
        ),
        (
            Method::PUT,
            url.clone(),
            none,
            400,
            "bad_request",
            POINTER_BODY,
        ),
    ] {
        let (status, text) = fx.send(method.clone(), &path, &body).await;
        assert_eq!(status.as_u16(), want, "{method} {path} {body}: {text}");
        assert_eq!(
            serde_json::from_str::<Value>(&text).unwrap(),
            json!({"error": code, "message": message}),
            "{method} {path} {body}"
        );
        assert_eq!(fx.read(), before, "{method} {path} {body}: nothing written");
    }

    // 64 variables, written by hand: a 65th is refused, and one of the 64
    // is replaced.
    let full: String = (0..64)
        .map(|n| format!("V{n:02} = {{ env = \"X\" }}\n"))
        .collect();
    let full = format!("{HEADER}\n\n[agent_env]\n{full}");
    fx.write(&full, 0o600);
    let (status, body) = fx
        .call(
            Method::PUT,
            &variable_url("V64"),
            Some(json!({"kind": "env", "name": "X"})),
        )
        .await;
    assert_eq!(
        (status, body),
        (
            StatusCode::BAD_REQUEST,
            json!({"error": "invalid_variable", "message": TOO_MANY_VARIABLES})
        )
    );
    assert_eq!(fx.read(), full);
    let (status, body) = fx
        .call(
            Method::PUT,
            &variable_url("V00"),
            Some(json!({"kind": "env", "name": "A1_API_AGENT_OK_V1"})),
        )
        .await;
    assert_eq!((status, &body["state"]), (StatusCode::OK, &json!("ok")));
    assert!(fx.read().contains("V00 = { env = \"A1_API_AGENT_OK_V1\" }"));

    // A file that cannot be used is not written over.
    let text = format!("{HEADER}\n\n[agent_env]\nGH_TOKEN = {{ env = \"X\" }}\n");
    fx.write(&text, 0o666);
    for (method, body) in [(Method::PUT, env_x), (Method::DELETE, String::new())] {
        let (status, answer) = fx.send(method.clone(), &url, &body).await;
        assert_eq!(status, StatusCode::CONFLICT, "{method}: {answer}");
        assert_eq!(
            serde_json::from_str::<Value>(&answer).unwrap(),
            json!({"error": "secrets_file_unusable", "message": OTHERS_CAN_WRITE})
        );
    }
    assert_eq!(fx.read(), text);
    assert_no_value(&logs.text());
}

// The client's agent variable calls against the router: each request as the
// router received it, and the name one percent-encoded segment whatever it
// holds, so that each odd name gets this route's own refusal.
#[tokio::test]
async fn the_client_s_agent_variable_calls_keep_the_name_one_segment() {
    let fx = fixture().await;
    fx.gh("echo gh-5ecret");
    let (addr, seen_by_router) = fx.serve().await;
    let client = Client::new(&DaemonInfo {
        pid: 0,
        port: addr.port(),
        token: DaemonToken::new(TOKEN),
        version: smithagents_core::VERSION.to_owned(),
        tls: None,
    });
    let api = |result: Result<(), ClientError>| match result {
        Err(ClientError::Api {
            status,
            code,
            message,
        }) => (status, code, message),
        other => panic!("not a refusal: {other:?}"),
    };
    let pointer = PointerInput::Env {
        name: "A1_API_AGENT_CLIENT_V2".into(),
    };
    let v = client
        .set_agent_variable("GH_TOKEN", &pointer)
        .await
        .unwrap();
    assert_eq!(
        (v.name.as_str(), &v.origin, v.state, v.message.as_deref()),
        (
            "GH_TOKEN",
            &SecretOrigin::Env {
                name: "A1_API_AGENT_CLIENT_V2".into()
            },
            SecretState::Empty,
            Some("the variable A1_API_AGENT_CLIENT_V2 is not set")
        )
    );
    assert!(v.checked_at.is_some(), "{v:?}");
    let o = client.check_agent_env().await.unwrap();
    let found: Vec<_> = o
        .agent_env
        .iter()
        .map(|v| (v.name.as_str(), v.state))
        .collect();
    assert_eq!(found, [("GH_TOKEN", SecretState::Empty)]);
    assert_eq!(fx.gh_runs(), Vec::<String>::new(), "the variables only");
    client.remove_agent_variable("GH_TOKEN").await.unwrap();
    assert_eq!(
        api(client.remove_agent_variable("GH_TOKEN").await),
        (404, "variable_not_found".into(), NO_VARIABLE.into())
    );
    let url = "/v1/secrets/agent-env/GH_TOKEN";
    assert_eq!(
        seen_by_router.lock().unwrap()[..],
        [
            seen(
                "PUT",
                url,
                r#"{"kind":"env","name":"A1_API_AGENT_CLIENT_V2"}"#
            ),
            seen("POST", "/v1/secrets/check", r#"{"agent_env":true}"#),
            seen("DELETE", url, ""),
            seen("DELETE", url, ""),
        ]
    );

    // A name with `/`, `%`, `?` or `#` is one segment, which reaches this
    // route and no other: the route's own refusal comes back.
    for (odd, sent) in [
        ("a/b", "a%2Fb"),
        ("a%b", "a%25b"),
        ("a?b", "a%3Fb"),
        ("a#b", "a%23b"),
        (
            "../plugins/plain-plug/token",
            "..%2Fplugins%2Fplain-plug%2Ftoken",
        ),
    ] {
        assert_eq!(
            api(client.set_agent_variable(odd, &pointer).await.map(drop)),
            (400, "invalid_variable".into(), BAD_VARIABLE_NAME.into()),
            "{odd:?}"
        );
        assert_eq!(
            api(client.remove_agent_variable(odd).await),
            (404, "variable_not_found".into(), NO_VARIABLE.into()),
            "{odd:?}"
        );
        let path = variable_url(sent);
        let seen_by_router = seen_by_router.lock().unwrap();
        for method in ["PUT", "DELETE"] {
            assert!(
                seen_by_router
                    .iter()
                    .any(|s| s.method == method && s.path == path),
                "{method} {path}: {seen_by_router:?}"
            );
        }
    }
    // A name a URL cannot carry is refused locally, and nothing is sent.
    let sent = seen_by_router.lock().unwrap().len();
    for odd in ["", ".", ".."] {
        let err = client.remove_agent_variable(odd).await.unwrap_err();
        assert!(
            matches!(err, ClientError::InvalidPathSegment),
            "{odd:?}: {err:?}"
        );
        let err = client.set_agent_variable(odd, &pointer).await.unwrap_err();
        assert!(
            matches!(err, ClientError::InvalidPathSegment),
            "{odd:?}: {err:?}"
        );
    }
    assert_eq!(seen_by_router.lock().unwrap().len(), sent);
    assert_eq!(fx.read(), format!("{HEADER}\n\n"));
}

/// [`plugins`] and the made-up vault `fake-vault` (built in, a provider),
/// whose command this fixture's `bin` does not hold.
fn plugins_with_vault() -> Vec<LoadedPlugin> {
    let mut plugins = plugins();
    plugins.push(vault_plugin());
    plugins
}

// Review Focus 4: a provider's own secret pointed at a provider is refused
// by the route, whatever the provider, and nothing is written. Another
// plugin's secret may point at it.
#[tokio::test]
async fn a_provider_s_own_secret_pointed_at_a_provider_is_refused_by_the_route() {
    let fx = fixture_with(plugins_with_vault).await;
    let url = "/v1/secrets/plugins/fake-vault/config";
    for provider in ["fake-vault", "no-vault"] {
        let (status, body) = fx
            .call(
                Method::PUT,
                url,
                Some(json!({"kind": "provider", "provider": provider, "reference": "team/x"})),
            )
            .await;
        assert_eq!(
            (status, body),
            (
                StatusCode::BAD_REQUEST,
                json!({
                    "error": "invalid_pointer",
                    "message": "A provider's own secret cannot point at a provider."
                })
            ),
            "{provider}"
        );
        assert!(!fx.file().exists(), "{provider}: nothing is written");
    }
    let (status, body) = fx
        .call(
            Method::PUT,
            url,
            Some(json!({"kind": "env", "name": "A1_API_OWN_UNSET_V1"})),
        )
        .await;
    assert_eq!((status, &body["state"]), (StatusCode::OK, &json!("empty")));

    let (status, body) = fx
        .call(
            Method::PUT,
            "/v1/secrets/plugins/plain-plug/token",
            Some(json!({"kind": "provider", "provider": "fake-vault", "reference": "team/x"})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        (&body["state"], &body["message"]),
        (
            &json!("unavailable"),
            &json!("Fake Vault needs Fake Vault CLI (fake-vault): not installed")
        )
    );
}

#[tokio::test]
async fn delete_is_among_the_cors_methods() {
    let fx = fixture().await;
    // A preflight carries no token.
    let req = Request::builder()
        .method(Method::OPTIONS)
        .uri("/v1/secrets/plugins/plain-plug/token")
        .header(header::HOST, "127.0.0.1")
        .header(header::ORIGIN, "http://localhost:5173")
        .header(header::ACCESS_CONTROL_REQUEST_METHOD, "DELETE")
        .body(Body::empty())
        .unwrap();
    let resp = router(fx.state.clone()).oneshot(req).await.unwrap();
    assert!(resp.status().is_success(), "{}", resp.status());
    let headers: &HeaderMap = resp.headers();
    let methods = headers
        .get(header::ACCESS_CONTROL_ALLOW_METHODS)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default();
    assert!(
        methods.split(',').any(|m| m.trim() == "DELETE"),
        "{methods:?}"
    );
}

type Ws =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

/// The next frame's text, as the daemon sent it, within [`PATIENCE`].
async fn next_frame(ws: &mut Ws) -> Value {
    let msg = tokio::time::timeout(PATIENCE, ws.next())
        .await
        .expect("timed out waiting for a frame")
        .expect("the socket ended")
        .unwrap();
    match msg {
        Message::Text(text) => serde_json::from_str(text.as_str()).unwrap(),
        other => panic!("unexpected frame {other:?}"),
    }
}

/// Reads the frames of the events published since `seq` and checks that
/// each is a `secrets_updated` that carries nothing but its type; answers
/// how many there were.
async fn updates_since(fx: &Fx, ws: &mut Ws, seq: u64) -> u64 {
    let latest = fx.state.bus.latest_seq();
    for want in seq + 1..=latest {
        let frame = next_frame(ws).await;
        let mut keys: Vec<&str> = frame
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        keys.sort_unstable();
        assert_eq!(keys, ["at", "kind", "seq"], "{frame}");
        assert_eq!(frame["seq"], want, "{frame}");
        assert_eq!(
            frame["kind"],
            json!({"type": "secrets_updated", "data": {}}),
            "{frame}"
        );
        assert_no_value(&frame.to_string());
    }
    latest - seq
}

// A client connected to the event stream hears of a write of the file, of a
// changed file read (not of the first read), and of a state or sentence that
// changed; never what changed.
#[tokio::test]
async fn secrets_updated_reaches_a_connected_client_and_carries_nothing_but_its_type() {
    let fx = fixture().await;
    fx.write(
        "[plain-plug]\ntoken = { env = \"A1_API_EVENT_V5\" }\n",
        0o600,
    );
    let (addr, _) = fx.serve().await;
    let mut req = format!("ws://{addr}/v1/events")
        .into_client_request()
        .unwrap();
    req.headers_mut().insert(
        header::AUTHORIZATION,
        format!("Bearer {TOKEN}").parse().unwrap(),
    );
    let (mut ws, _) = tokio_tungstenite::connect_async(req).await.unwrap();
    fx.wait_for_clients(1).await;

    // The first read of the file is no change.
    let seq = fx.state.bus.latest_seq();
    let (status, _) = fx.call(Method::GET, "/v1/secrets", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(fx.state.bus.latest_seq(), seq);

    // The service writes the file, and the state it then finds is new.
    let (status, body) = fx
        .call(
            Method::PUT,
            "/v1/secrets/plugins/plain-plug/token",
            Some(json!({"kind": "env", "name": "A1_API_EVENT_V5B"})),
        )
        .await;
    assert_eq!((status, &body["state"]), (StatusCode::OK, &json!("empty")));
    assert_eq!(
        updates_since(&fx, &mut ws, seq).await,
        2,
        "the write, the state"
    );

    // A file changed by hand, read by the overview.
    let seq = fx.state.bus.latest_seq();
    fx.write(
        "[plain-plug]\ntoken = { env = \"A1_API_EVENT_V5B\" }\n[other-plug]\nkey = { env = \"X\" }\n",
        0o600,
    );
    let (_, body) = fx.call(Method::GET, "/v1/secrets", None).await;
    assert_eq!(
        body["unused"],
        json!([{"table": "other-plug", "key": "key"}])
    );
    assert_eq!(
        updates_since(&fx, &mut ws, seq).await,
        1,
        "the changed file"
    );

    // A check that finds the same state and sentence says nothing; one that
    // finds another state does.
    let seq = fx.state.bus.latest_seq();
    let check = json!({"plugin_id": "plain-plug"});
    let (_, body) = fx
        .call(Method::POST, "/v1/secrets/check", Some(check.clone()))
        .await;
    assert_eq!(secret_in(&body, "plain-plug", "token")["state"], "empty");
    assert_eq!(fx.state.bus.latest_seq(), seq);
    let _unset = set_var("A1_API_EVENT_V5B", "event-5ecret");
    let (_, body) = fx
        .call(Method::POST, "/v1/secrets/check", Some(check))
        .await;
    assert_eq!(secret_in(&body, "plain-plug", "token")["state"], "ok");
    assert_eq!(updates_since(&fx, &mut ws, seq).await, 1, "the state");
}

// The client's four calls against the router: each request as the router
// received it, each answer in the core types, and an error with the
// daemon's own code and message.
#[tokio::test]
async fn the_client_s_calls_reach_each_route_and_keep_the_daemon_s_refusals() {
    let fx = fixture().await;
    fx.gh("echo gh-5ecret");
    let (addr, seen_by_router) = fx.serve().await;
    let client = Client::new(&DaemonInfo {
        pid: 0,
        port: addr.port(),
        token: DaemonToken::new(TOKEN),
        version: smithagents_core::VERSION.to_owned(),
        tls: None,
    });
    let ours = |o: &smithagents_core::secrets::SecretsOverview, plugin: &str| -> SecretStatus {
        o.plugins
            .iter()
            .find(|p| p.plugin_id == plugin)
            .and_then(|p| p.secrets.iter().find(|s| s.key == "token"))
            .cloned()
            .unwrap_or_else(|| panic!("{plugin} is listed"))
    };

    let o = client.secrets().await.unwrap();
    assert_eq!(ours(&o, "fixture-gh").state, SecretState::Unchecked);
    // Everything, in this fixture's own plugins: a router in the test's
    // process, whose `CommandFinder` searches the fixture's `bin` only.
    let o = client.check_secrets(None).await.unwrap();
    assert_eq!(ours(&o, "fixture-gh").state, SecretState::Ok);
    assert_eq!(ours(&o, "plain-plug").state, SecretState::NotSet);
    let o = client.check_secrets(Some("fixture-gh")).await.unwrap();
    assert_eq!(ours(&o, "fixture-gh").state, SecretState::Ok);
    let pointer = PointerInput::Env {
        name: "A1_API_CLIENT_V6".into(),
    };
    let status = client
        .set_plugin_secret("plain-plug", "token", &pointer)
        .await
        .unwrap();
    assert_eq!(
        (status.origin, status.state, status.message.as_deref()),
        (
            SecretOrigin::Env {
                name: "A1_API_CLIENT_V6".into()
            },
            SecretState::Empty,
            Some("the variable A1_API_CLIENT_V6 is not set")
        )
    );
    let status = client
        .remove_plugin_secret("plain-plug", "token")
        .await
        .unwrap();
    assert_eq!(
        (status.origin, status.state),
        (SecretOrigin::None, SecretState::NotSet)
    );
    let url = "/v1/secrets/plugins/plain-plug/token";
    assert_eq!(
        seen_by_router.lock().unwrap()[..],
        [
            seen("GET", "/v1/secrets", ""),
            seen("POST", "/v1/secrets/check", "{}"),
            seen("POST", "/v1/secrets/check", r#"{"plugin_id":"fixture-gh"}"#),
            seen("PUT", url, r#"{"kind":"env","name":"A1_API_CLIENT_V6"}"#),
            seen("DELETE", url, ""),
        ]
    );

    let api = |result: Result<_, ClientError>| match result {
        Err(ClientError::Api {
            status,
            code,
            message,
        }) => (status, code, message),
        other => panic!("not a refusal: {other:?}"),
    };
    let provider = PointerInput::Provider {
        provider: "fake-vault".into(),
        reference: "team/x".into(),
    };
    assert_eq!(
        api(client
            .set_plugin_secret("plain-plug", "token", &provider)
            .await
            .map(drop)),
        (400, "unknown_provider".into(), UNKNOWN_PROVIDER.into())
    );
    assert_eq!(
        api(client.check_secrets(Some("no-such")).await.map(drop)),
        (404, "plugin_not_found".into(), "no such plugin".into())
    );
    assert_eq!(
        api(client
            .remove_plugin_secret("plain-plug", "nope")
            .await
            .map(drop)),
        (
            404,
            "secret_not_declared".into(),
            "the plugin declares no secret with that key".into()
        )
    );
    // Each segment is percent-encoded, so no id names another route; one a
    // URL cannot carry is refused locally.
    for odd in ["a/b", "a?b"] {
        let (status, _, _) = api(client.remove_plugin_secret(odd, "token").await.map(drop));
        assert_eq!(status, 404, "{odd:?}");
        let (status, _, _) = api(client
            .set_plugin_secret("plain-plug", odd, &pointer)
            .await
            .map(drop));
        assert_eq!(status, 404, "{odd:?}");
    }
    for odd in ["..", ".", ""] {
        let err = client.remove_plugin_secret(odd, "token").await.unwrap_err();
        assert!(
            matches!(err, ClientError::InvalidPathSegment),
            "{odd:?}: {err:?}"
        );
        let err = client
            .set_plugin_secret("plain-plug", odd, &pointer)
            .await
            .unwrap_err();
        assert!(
            matches!(err, ClientError::InvalidPathSegment),
            "{odd:?}: {err:?}"
        );
    }
    let seen_by_router = seen_by_router.lock().unwrap();
    for path in [
        "/v1/secrets/plugins/a%2Fb/token",
        "/v1/secrets/plugins/a%3Fb/token",
    ] {
        assert!(
            seen_by_router
                .iter()
                .any(|s| s.method == "DELETE" && s.path == path),
            "{seen_by_router:?}"
        );
    }
    assert!(!fx.read().contains("A1_API_CLIENT_V6"));
}

// Each route's request and answer, spelled out once through the router.
#[tokio::test]
async fn each_route_s_answer_has_its_pinned_json() {
    let fx = fixture().await;
    fx.gh("echo gh-5ecret");
    let (status, body) = fx.call(Method::GET, "/v1/secrets", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        (&body["file"], &body["providers"], &body["unused"]),
        (
            &json!({"state": "missing", "message": null}),
            &json!([]),
            &json!([])
        )
    );
    let ids: Vec<&Value> = body["plugins"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| &p["plugin_id"])
        .collect();
    // `leak-plug` is the leak test's alone: the daemon variable it sets
    // names no plugin of this fixture.
    assert_eq!(ids, ["fail-plug", "fixture-gh", "plain-plug"]);
    let gh = body["plugins"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["plugin_id"] == "fixture-gh")
        .unwrap();
    assert_eq!(
        gh,
        &json!({
            "plugin_id": "fixture-gh",
            "name": "Plugin fixture-gh",
            "secrets": [{
                "key": "token",
                "label": "GitHub sign-in",
                "help": "Run: gh auth login",
                "origin": {"kind": "plugin_command", "command": "gh", "label": "GitHub CLI"},
                "state": "unchecked",
                "message": null,
                "checked_at": null,
                "git_hosts": []
            }]
        })
    );

    let (status, body) = fx
        .send(
            Method::POST,
            "/v1/secrets/check",
            r#"{"plugin_id":"fixture-gh"}"#,
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    let body: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(
        timeless(secret_in(&body, "fixture-gh", "token").clone()),
        json!({
            "key": "token",
            "label": "GitHub sign-in",
            "help": "Run: gh auth login",
            "origin": {"kind": "plugin_command", "command": "gh", "label": "GitHub CLI"},
            "state": "ok",
            "message": null,
            "checked_at": null,
            "git_hosts": []
        })
    );

    let url = "/v1/secrets/plugins/plain-plug/token";
    let (status, body) = fx
        .send(
            Method::PUT,
            url,
            r#"{"kind":"provider","provider":"fake-vault","reference":"team/x"}"#,
        )
        .await;
    assert_eq!(
        (status, serde_json::from_str::<Value>(&body).unwrap()),
        (
            StatusCode::BAD_REQUEST,
            json!({"error": "unknown_provider", "message": UNKNOWN_PROVIDER})
        )
    );
    let (status, body) = fx
        .send(Method::PUT, url, r#"{"kind":"env","name":"A1_API_PIN_V7"}"#)
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        timeless(serde_json::from_str(&body).unwrap()),
        json!({
            "key": "token",
            "label": "Token",
            "help": null,
            "origin": {"kind": "env", "name": "A1_API_PIN_V7"},
            "state": "empty",
            "message": "the variable A1_API_PIN_V7 is not set",
            "checked_at": null,
            "git_hosts": []
        })
    );
    let (status, body) = fx.send(Method::DELETE, url, "").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        timeless(serde_json::from_str(&body).unwrap()),
        json!({
            "key": "token",
            "label": "Token",
            "help": null,
            "origin": {"kind": "none"},
            "state": "not_set",
            "message": "nothing is configured for it",
            "checked_at": null,
            "git_hosts": []
        })
    );
}

/// A loopback server that records the `Authorization` header of each
/// request; answers its address.
async fn recording_server(seen: Arc<Mutex<Vec<String>>>) -> std::net::SocketAddr {
    let app = axum::Router::new().fallback(move |headers: HeaderMap| {
        let seen = seen.clone();
        async move {
            let auth = headers
                .get(header::AUTHORIZATION)
                .and_then(|v| v.to_str().ok())
                .unwrap_or_default()
                .to_owned();
            seen.lock().unwrap().push(auth);
            "ok"
        }
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    addr
}

// Review Focus 2: the proof that a value goes nowhere, for what this plan
// adds. Each value ends in "-5ecret":
//   var-5ecret     in A1_API_LEAK_VAR, behind plain-plug.token = { env = .. }
//                  set through PUT
//   cmd-5ecret     printed by a command pointer written by hand for
//                  fixture-gh.token, whose argument list also holds
//                  arg-5ecret (a pasted token, in the file until the entry
//                  is DELETEd)
//   daemon-5ecret  in SMITHAGENTS_SECRET_LEAK_PLUG__TOKEN, leak-plug's only
//                  source (leak-plug is in this test's fixture alone)
//   gh-5ecret      printed by bin/gh for fixture-gh after its entry is
//                  DELETEd
//   fail-5ecret    printed on both streams by a command pointer of fail-plug
//                  that exits 2
//   cfg-5ecret     the fake vault's own secret, printed by a command pointer
//                  written by hand for fake-vault.config, which reaches the
//                  vault as FAKE_VAULT_CONFIG only
//   vault-5ecret   printed by the fake vault for plain-plug.token = { provider
//                  = "fake-vault", reference = "team/jira-token" } set
//                  through PUT; then a round where the vault fails, printing
//                  LEAK-vault-stdout and LEAK-vault-stderr
//   agent-5ecret   in A1_API_LEAK_AGENT, behind [agent_env] GH_TOKEN = { env
//                  = .. } set through PUT: given to an agent's two turns and
//                  to three polish passes, which print it (below)
// and three tokens pasted into pasted-plug's entries: one as an `env`
// pointer's variable, one as a provider pointer's provider, one as its
// reference; then the first as a key and as a table, and two of them as keys
// of `[agent_env]`, each of which makes the file unusable (one with the wrong
// shape, one that is no variable's name, one reserved by its prefix); then
// the first as the name in the agent variable routes' path, set, checked and
// removed, and with what makes the routes refuse it. The overview and the
// routes name them to the owner's app; the log never does, nor the path of a
// request, nor the reference team/jira-token, nor anything the vault
// printed.
// The commands' scripts are files of their own, so the only fake values the
// owner's file holds are the pasted argument and the pasted texts.
#[tokio::test]
async fn no_secret_value_reaches_an_answer_an_event_a_log_the_file_or_the_database() {
    use smithagents_plugin_host::Secret;
    use smithagents_server::harness::{HarnessError, HarnessEvent};

    let logs = logs();
    // The agent's two turns: the first prints the value in its text, cut in
    // two pieces, and in a tool line (its result repeats the text, which
    // streamed, so it is not kept again); the second in its result, kept
    // since nothing streamed before it, and in the failure of its process.
    let harness = FakeHarness::scripted(vec![
        vec![
            HarnessEvent::SessionStarted {
                session_id: "s1".into(),
            },
            HarnessEvent::TextBlockStarted,
            HarnessEvent::AssistantText {
                text: "the token is agent-5e".into(),
            },
            HarnessEvent::AssistantText {
                text: "cret, as asked".into(),
            },
            HarnessEvent::ToolUse {
                name: "Bash".into(),
                summary: "echo agent-5ecret".into(),
            },
            HarnessEvent::TurnCompleted {
                session_id: "s1".into(),
                is_error: false,
                result_text: Some("the token is agent-5ecret, as asked".into()),
            },
        ],
        vec![
            HarnessEvent::TurnCompleted {
                session_id: "s1".into(),
                is_error: false,
                result_text: Some("agent-5ecret is the token".into()),
            },
            HarnessEvent::Failed {
                message: "claude exited with exit status: 1; stderr: agent-5ecret".into(),
            },
        ],
    ]);
    let fx = fixture_with_harness(plugins_with_leak_plug, harness.clone()).await;
    let vault = FakeVault::new(fx.tmp.path());
    assert_eq!(vault.bin, fx.bin, "the finder's own directory");
    let _var = set_var("A1_API_LEAK_VAR", "var-5ecret");
    let _daemon = set_var("SMITHAGENTS_SECRET_LEAK_PLUG__TOKEN", "daemon-5ecret");
    fx.gh("echo gh-5ecret");
    let (cmd, fail, config) = (
        fx.scratch.join("cmd.sh"),
        fx.scratch.join("fail.sh"),
        fx.scratch.join("config.sh"),
    );
    script(&cmd, "echo cmd-5ecret");
    script(&fail, "echo fail-5ecret; echo fail-5ecret >&2; exit 2");
    script(&config, "echo cfg-5ecret");
    vault.set("value", "vault-5ecret\n");
    fx.write(
        &format!(
            "[fixture-gh]\n\
             token = {{ command = [\"sh\", \"{}\", \"arg-5ecret\"] }}\n\
             [fail-plug]\n\
             token = {{ command = [\"sh\", \"{}\"] }}\n\
             [pasted-plug]\n\
             token = {{ env = \"{PASTED_NAME}\" }}\n\
             vault = {{ provider = \"{PASTED_PROVIDER}\", reference = \"{PASTED_REFERENCE}\" }}\n\
             [fake-vault]\n\
             config = {{ command = [\"sh\", \"{}\"] }}\n",
            cmd.display(),
            fail.display(),
            config.display()
        ),
        0o600,
    );
    let mut answers = Vec::new();
    let mut statuses: Vec<SecretStatus> = Vec::new();

    let (status, body) = fx.send(Method::GET, "/v1/secrets", "").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    answers.push(body);
    let (status, body) = fx.send(Method::POST, "/v1/secrets/check", "{}").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let o: Value = serde_json::from_str(&body).unwrap();
    for (plugin, state) in [
        ("fixture-gh", "ok"),
        ("leak-plug", "ok"),
        ("fail-plug", "failed"),
        ("plain-plug", "not_set"),
        ("pasted-plug", "empty"),
    ] {
        assert_eq!(secret_in(&o, plugin, "token")["state"], state, "{plugin}");
    }
    // The wire names what the owner wrote: it goes to the owner's app only.
    assert_eq!(
        secret_in(&o, "pasted-plug", "token")["message"],
        format!("the variable {PASTED_NAME} is not set")
    );
    let pasted = secret_in(&o, "pasted-plug", "vault");
    assert_eq!(
        (&pasted["state"], &pasted["message"]),
        (
            &json!("unavailable"),
            &json!(format!(
                "no plugin named {PASTED_PROVIDER} provides secrets"
            ))
        )
    );
    assert_eq!(
        pasted["origin"],
        json!({"kind": "provider", "provider": PASTED_PROVIDER, "reference": PASTED_REFERENCE})
    );
    assert_eq!(secret_in(&o, "fake-vault", "config")["state"], "ok");
    assert_eq!(
        secret_in(&o, "fixture-gh", "token")["origin"],
        json!({"kind": "command", "program": "sh", "args": 2})
    );
    assert_eq!(
        secret_in(&o, "fail-plug", "token")["message"],
        "its command failed (exit status 2)"
    );
    answers.push(body);
    let (status, body) = fx
        .send(
            Method::PUT,
            "/v1/secrets/plugins/plain-plug/token",
            &json!({"kind": "env", "name": "A1_API_LEAK_VAR"}).to_string(),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let set: SecretStatus = serde_json::from_str(&body).unwrap();
    assert_eq!(set.state, SecretState::Ok);
    statuses.push(set);
    answers.push(body);
    let (status, body) = fx
        .send(Method::DELETE, "/v1/secrets/plugins/fixture-gh/token", "")
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let removed: SecretStatus = serde_json::from_str(&body).unwrap();
    assert_eq!(
        (&removed.origin, removed.state),
        (
            &SecretOrigin::PluginCommand {
                command: "gh".into(),
                label: "GitHub CLI".into()
            },
            SecretState::Ok
        )
    );
    assert_eq!(fx.gh_runs(), ["auth token"]);
    statuses.push(removed);
    answers.push(body);

    // A plugin's request, its secret resolved by the service: from the
    // variable, then from the vault once plain-plug's token points at it.
    let headers = Arc::new(Mutex::new(Vec::new()));
    let addr = recording_server(headers.clone()).await;
    let services = Arc::new(
        HostServices::new(
            &plain_manifest(),
            Arc::new(fx.state.secrets.clone()),
            HttpPolicy {
                allow_insecure_loopback: true,
                ..HttpPolicy::default()
            },
        )
        .unwrap(),
    );
    let request = || async {
        let call = services.begin_call(CallPurpose::Sync);
        let response = call
            .http(
                HttpRequest::get(format!("http://127.0.0.1:{}/", addr.port())).with_auth(Some(
                    Auth::Bearer {
                        secret: "token".into(),
                    },
                )),
            )
            .await
            .unwrap();
        assert_eq!(response.status, 200);
    };
    request().await;
    let (status, body) = fx
        .send(
            Method::PUT,
            "/v1/secrets/plugins/plain-plug/token",
            &json!({"kind": "provider", "provider": "fake-vault", "reference": "team/jira-token"})
                .to_string(),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let set: SecretStatus = serde_json::from_str(&body).unwrap();
    assert_eq!(
        (&set.origin, set.state),
        (
            &SecretOrigin::Provider {
                provider: "fake-vault".into(),
                reference: "team/jira-token".into()
            },
            SecretState::Ok
        )
    );
    statuses.push(set);
    answers.push(body);
    request().await;
    assert_eq!(
        headers.lock().unwrap()[..],
        ["Bearer var-5ecret", "Bearer vault-5ecret"]
    );

    // The vault fails, printing on both streams.
    vault.set("fail", "");
    let (status, body) = fx
        .send(
            Method::POST,
            "/v1/secrets/check",
            &json!({"plugin_id": "plain-plug"}).to_string(),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let o: Value = serde_json::from_str(&body).unwrap();
    let failed = secret_in(&o, "plain-plug", "token");
    assert_eq!(
        (&failed["state"], &failed["message"]),
        (
            &json!("failed"),
            &json!("Fake Vault failed (exit status 1)")
        )
    );
    answers.push(body);
    vault.clear("fail");

    // The vault was run for the PUT and the check, the reference its one
    // argument and its own secret a variable.
    assert_eq!(
        vault.calls(),
        ["get team/jira-token", "get team/jira-token"]
    );
    assert_no_value(&vault.read("calls.log"));
    let env = vault.env_log();
    assert!(
        env.lines()
            .any(|line| line == "FAKE_VAULT_CONFIG=cfg-5ecret"),
        "the vault was not given its own secret"
    );
    // SMITHAGENTS_SECRET_LEAK_PLUG__TOKEN is set while the vault runs: no
    // variable of the daemon's own reaches it.
    assert!(
        !env.lines().any(|line| line.starts_with("SMITHAGENTS_")),
        "the vault was given a SMITHAGENTS_ variable"
    );
    assert!(!env.contains("daemon-5ecret"));

    // The pasted name written as a key, then as a table, then the pasted
    // texts as keys of `[agent_env]` (a variable's name each): the file
    // cannot be used. Its sentence names what the owner wrote, on the wire;
    // the log gives the reason's class only (below).
    let kept = fx.read();
    for (text, reason) in [
        (
            format!("[pasted-plug]\n{PASTED_NAME} = \"x\"\n"),
            format!(
                "pasted-plug.{PASTED_NAME} must be {{ env = ... }}, {{ command = [...] }} \
                 or {{ provider = ..., reference = ... }}"
            ),
        ),
        (
            format!("[{PASTED_NAME}]\ntoken = \"x\"\n"),
            format!("[{PASTED_NAME}] is not a plugin id"),
        ),
        (
            format!("[agent_env]\n{PASTED_NAME} = \"x\"\n"),
            format!(
                "agent_env.{PASTED_NAME} must be {{ env = ... }}, {{ command = [...] }} \
                 or {{ provider = ..., reference = ... }}"
            ),
        ),
        (
            format!("[agent_env]\n{PASTED_PROVIDER} = {{ env = \"X\" }}\n"),
            format!(
                "agent_env.{PASTED_PROVIDER}: this name is not a variable's name (a letter or _, \
                 then up to 127 letters, digits or _)"
            ),
        ),
        (
            format!("[agent_env]\nLD_{PASTED_NAME} = {{ env = \"X\" }}\n"),
            format!(
                "agent_env.LD_{PASTED_NAME}: the name is reserved (SMITHAGENTS_*, LD_*, DYLD_*, \
                 PATH and HOME)"
            ),
        ),
    ] {
        fx.write(&text, 0o600);
        let (status, body) = fx
            .send(
                Method::POST,
                "/v1/secrets/check",
                &json!({"plugin_id": "pasted-plug"}).to_string(),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let o: Value = serde_json::from_str(&body).unwrap();
        let sentence = format!("secrets.toml cannot be used: {reason}");
        assert_eq!(o["file"]["message"], sentence);
        let token = secret_in(&o, "pasted-plug", "token");
        assert_eq!(
            (&token["state"], &token["message"]),
            (&json!("failed"), &json!(sentence))
        );
        answers.push(body);
    }
    fx.write(&kept, 0o600);

    // The pasted name through the agent variable routes: a variable's name
    // by the rule, set (to a variable that is set, then to one that is not,
    // whose failure is logged), checked and removed; then in names the
    // routes refuse. An answer names it, to the owner's app; neither it nor
    // the path of any of these requests is in the log (below).
    let pasted = variable_url(PASTED_NAME);
    for (pointer, state) in [("A1_API_LEAK_VAR", "ok"), (PASTED_NAME, "empty")] {
        let (status, body) = fx
            .send(
                Method::PUT,
                &pasted,
                &json!({"kind": "env", "name": pointer}).to_string(),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let v: Value = serde_json::from_str(&body).unwrap();
        assert_eq!(
            (&v["name"], &v["state"]),
            (&json!(PASTED_NAME), &json!(state))
        );
        answers.push(body);
    }
    let (status, body) = fx
        .send(Method::POST, "/v1/secrets/check", r#"{"agent_env": true}"#)
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let o: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(
        o["agent_env"][0]["message"],
        format!("the variable {PASTED_NAME} is not set")
    );
    answers.push(body);
    let (status, body) = fx.send(Method::DELETE, &pasted, "").await;
    assert_eq!((status, body.as_str()), (StatusCode::NO_CONTENT, ""));
    let set = json!({"kind": "env", "name": "A1_API_LEAK_VAR"}).to_string();
    for (method, path, want) in [
        (Method::DELETE, pasted.clone(), 404),
        (Method::PUT, variable_url(&format!("LD_{PASTED_NAME}")), 400),
        (
            Method::DELETE,
            variable_url(&format!("LD_{PASTED_NAME}")),
            404,
        ),
        (Method::PUT, variable_url(PASTED_PROVIDER), 400),
        (Method::DELETE, variable_url(PASTED_PROVIDER), 404),
        (
            Method::PUT,
            variable_url(&format!("{PASTED_NAME}%2F{PASTED_PROVIDER}")),
            400,
        ),
        (
            Method::DELETE,
            variable_url(&format!("{PASTED_NAME}%2F{PASTED_PROVIDER}")),
            404,
        ),
        // Not UTF-8: refused before the route, naming the segment only.
        (Method::PUT, variable_url(&format!("{PASTED_NAME}%FF")), 400),
        (
            Method::DELETE,
            variable_url(&format!("{PASTED_NAME}%FF")),
            400,
        ),
    ] {
        let (status, body) = fx.send(method.clone(), &path, &set).await;
        assert_eq!(status.as_u16(), want, "{method} {path}: {body}");
        assert_no_value(&body);
        answers.push(body);
    }
    assert!(!fx.read().contains("agent_env"), "{}", fx.read());

    // The agent's environment is connected to the service at startup:
    // GH_TOKEN, set through PUT, to agent-5ecret.
    let _agent = set_var("A1_API_LEAK_AGENT", "agent-5ecret");
    let (status, body) = fx
        .send(
            Method::PUT,
            &variable_url("GH_TOKEN"),
            &json!({"kind": "env", "name": "A1_API_LEAK_AGENT"}).to_string(),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let v: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(
        (&v["name"], &v["state"]),
        (&json!("GH_TOKEN"), &json!("ok"))
    );
    assert!(
        fx.read()
            .contains("[agent_env]\nGH_TOKEN = { env = \"A1_API_LEAK_AGENT\" }\n"),
        "{}",
        fx.read()
    );
    answers.push(body);
    let folder = fx.tmp.path().join("folder");
    fs::create_dir(&folder).unwrap();
    let (status, body) = fx
        .send(
            Method::POST,
            "/v1/repos",
            &json!({"path": folder}).to_string(),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let repo_id = serde_json::from_str::<Value>(&body).unwrap()["id"].clone();
    answers.push(body);
    let (status, body) = fx
        .send(
            Method::POST,
            "/v1/agents",
            &json!({"repo_id": repo_id}).to_string(),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let agent = serde_json::from_str::<Value>(&body).unwrap()["id"].clone();
    answers.push(body);
    let ended = |state: &'static str| {
        let agent = agent.clone();
        move |agents: &Value| {
            agents
                .as_array()
                .unwrap()
                .iter()
                .any(|a| a["id"] == agent && a["state"] == state)
        }
    };
    let id = agent.as_str().unwrap();
    // The first turn through the chat route, whose answer streams it; the
    // second through the message route.
    let (status, body) = fx
        .send(
            Method::POST,
            &format!("/v1/agents/{id}/chat"),
            &json!({"text": "hi"}).to_string(),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(body.contains("[GH_TOKEN]"), "{body}");
    answers.push(body);
    answers.push(fx.wait_for("/v1/agents", ended("done")).await.to_string());
    let (status, body) = fx
        .send(
            Method::POST,
            &format!("/v1/agents/{id}/messages"),
            &json!({"text": "again"}).to_string(),
        )
        .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{body}");
    answers.push(body);
    answers.push(fx.wait_for("/v1/agents", ended("dead")).await.to_string());
    let (status, body) = fx
        .send(Method::GET, &format!("/v1/agents/{id}/messages"), "")
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let transcript: Vec<(String, String)> = serde_json::from_str::<Vec<Value>>(&body)
        .unwrap()
        .iter()
        .map(|m| {
            (
                m["role"].as_str().unwrap().into(),
                m["text"].as_str().unwrap().into(),
            )
        })
        .collect();
    let kept = [
        ("user", "hi"),
        ("assistant", "the token is [GH_TOKEN], as asked"),
        ("tool", "Bash: echo [GH_TOKEN]"),
        ("user", "again"),
        ("assistant", "[GH_TOKEN] is the token"),
        (
            "assistant",
            "Agent process failed: claude exited with exit status: 1; stderr: [GH_TOKEN]",
        ),
    ]
    .map(|(role, text)| (role.to_owned(), text.to_owned()));
    assert_eq!(transcript, kept);
    answers.push(body);

    // Three polish passes: the first fails in its program, which printed the
    // value; the second answers it as a kind that is none; each failure is
    // logged. The third answers it in every text, which is kept.
    harness.script_structured(vec![
        Err(HarnessError::Failed(
            "claude exited with exit status: 1; stderr: agent-5ecret".into(),
        )),
        Ok(json!({
            "title": "Hide agent-5ecret",
            "kind": "agent-5ecret",
            "current_behavior": "It prints agent-5ecret.",
            "questions": [],
        })),
        Ok(json!({
            "title": "Hide agent-5ecret",
            "kind": "bug",
            "current_behavior": "It prints agent-5ecret.",
            "questions": [{
                "text": "Is agent-5ecret the only token?",
                "options": [{"label": "Yes"}, {"label": "No, agent-5ecret is one of two"}],
            }],
        })),
    ]);
    let (status, body) = fx
        .send(
            Method::POST,
            "/v1/intents",
            &json!({"repo_id": repo_id, "seed": {"text": "hide the token"}}).to_string(),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let intent = serde_json::from_str::<Value>(&body).unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    answers.push(body);
    let uri = format!("/v1/intents/{intent}");
    for failure in [
        "polish pass 1 failed in Claude Code; retry",
        "polish pass 1 got output from the model that could not be used; retry",
    ] {
        let failed = fx
            .wait_for(&uri, |i| i["phase"]["message"] == failure)
            .await;
        answers.push(failed.to_string());
        let (status, body) = fx
            .send(Method::POST, &format!("{uri}/polish/retry"), "")
            .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        answers.push(body);
    }
    let polished = fx
        .wait_for(&uri, |i| i["phase"]["kind"] == "questions")
        .await;
    // The title makes the intent's slug and branch: it names no variable.
    let content = &polished["content"];
    assert_eq!(
        (&polished["slug"], &content["title"]),
        (&json!("hide-secret"), &json!("Hide [secret]"))
    );
    assert_eq!(content["current_behavior"], "It prints [GH_TOKEN].");
    let question = &content["questions"][0];
    assert_eq!(question["text"], "Is [GH_TOKEN] the only token?");
    assert_eq!(
        question["options"][1]["label"],
        "No, [GH_TOKEN] is one of two"
    );
    answers.push(polished.to_string());
    let (status, body) = fx.send(Method::GET, &format!("{uri}/versions"), "").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    answers.push(body);

    // Each turn and pass was given the value, and no request the harness
    // was handed shows it.
    let (turns, passes) = (harness.requests(), harness.structured_calls());
    assert_eq!((turns.len(), passes.len()), (2, 3));
    assert_eq!(
        turns[0].env.get("GH_TOKEN").map(Secret::expose),
        Some("agent-5ecret")
    );
    for env in turns
        .iter()
        .map(|r| &r.env)
        .chain(passes.iter().map(|r| &r.env))
    {
        assert_eq!(
            env.get("GH_TOKEN").map(Secret::expose),
            Some("agent-5ecret")
        );
    }
    for request in &turns {
        assert_no_value(&format!("{request:?} {request:#?}"));
    }
    for request in &passes {
        assert_no_value(&format!("{request:?} {request:#?}"));
    }
    // The turns' events are in the backlog searched below: each message
    // kept was published, and the first turn's text streamed.
    let backlog = fx.state.bus.subscribe(Some(0)).unwrap().backlog;
    let appended: Vec<&str> = backlog
        .iter()
        .filter_map(|e| match &e.kind {
            EventKind::MessageAppended(m) if json!(m.agent_id) == agent => Some(m.text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(
        appended,
        kept.iter()
            .map(|(_, text)| text.as_str())
            .collect::<Vec<_>>()
    );
    assert!(
        !backlog
            .iter()
            .any(|e| matches!(&e.kind, EventKind::TurnDelta { .. })),
        "TurnDelta must not be published on the event bus"
    );

    let (_, body) = fx.send(Method::GET, "/v1/secrets", "").await;
    answers.push(body);
    for answer in &answers {
        assert_no_value(&without_pasted(answer));
        assert!(!answer.contains("LEAK-"), "{answer}");
    }
    assert_no_value(&fx.events());
    assert!(!fx.events().contains("LEAK-"));
    assert_no_value(&without_pasted(&fx.read()));
    assert!(fx.read().contains("[fail-plug]"), "{}", fx.read());
    let overview = fx.state.secrets.overview().await;
    assert_no_value(&without_pasted(&format!("{overview:?} {overview:#?}")));
    for status in &statuses {
        assert_no_value(&format!("{status:?}"));
    }
    assert_no_value(&serde_json::to_string(&fx.state.plugins.list().await).unwrap());
    // The database's file exists and is not empty, and with its log it
    // holds the transcript: so the search reads where a value would be.
    let state_db = fx.tmp.path().join("smithagents.db");
    let cache_db = Store::cache_db_path(&state_db);
    let mut database = fs::read(&state_db).unwrap();
    assert!(!database.is_empty(), "the database's file is empty");
    for extra in [
        fx.tmp.path().join("smithagents.db-wal"),
        cache_db.clone(),
        fx.tmp.path().join("smithagents-cache.db-wal"),
    ] {
        match fs::read(&extra) {
            Ok(bytes) => database.extend(bytes),
            Err(e) => assert_eq!(e.kind(), std::io::ErrorKind::NotFound, "{e}"),
        }
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        for base in [&state_db, &cache_db] {
            assert_eq!(
                fs::metadata(base).unwrap().permissions().mode() & 0o777,
                0o600,
                "{}",
                base.display()
            );
            for suffix in ["-wal", "-shm"] {
                let mut sidecar = base.as_os_str().to_owned();
                sidecar.push(suffix);
                let sidecar = std::path::PathBuf::from(sidecar);
                if sidecar.exists() {
                    assert_eq!(
                        fs::metadata(&sidecar).unwrap().permissions().mode() & 0o777,
                        0o600,
                        "{}",
                        sidecar.display()
                    );
                }
            }
        }
    }
    let holds = |text: &[u8]| database.windows(text.len()).any(|w| w == text);
    assert!(holds(b"the token is [GH_TOKEN], as asked"));
    assert!(!holds(b"5ecret"), "a value is in the database");
    // The whole log, with nothing taken out: none of the pasted texts is in
    // it, nor the vault's reference, nor anything the vault printed, nor the
    // agent variable's name or its pointer's.
    let log = logs.text();
    assert_no_value(&log);
    for text in [
        "team/jira-token",
        "LEAK-",
        "Fake Vault failed",
        "GH_TOKEN",
        "A1_API_LEAK_AGENT",
    ] {
        assert!(!log.contains(text), "{text}: {log}");
    }
    // Each failed pass is logged, a run's failure by a fixed word and the
    // rest with the value masked: so the search above read the lines that
    // would hold it.
    for failed in [
        "polish pass failed: the program's run failed",
        "polish pass failed: invalid polish output: unknown kind Some(\"[secret]\")",
    ] {
        assert!(
            log.lines()
                .any(|line| line.contains(&format!("intent_id={intent}")) && line.contains(failed)),
            "{failed}: {log}"
        );
    }
    for (sentence, fields) in [
        (
            "its command failed (exit status 2)",
            "plugin=fail-plug key=token state=failed",
        ),
        (
            "its entry's variable is not set",
            "plugin=pasted-plug key=token state=empty",
        ),
        (
            "its entry's provider does not provide secrets",
            "plugin=pasted-plug key=vault state=unavailable",
        ),
        (
            "its entry's provider failed",
            "plugin=plain-plug key=token state=failed",
        ),
        (
            "secrets.toml cannot be used: an entry has the wrong shape",
            "plugin=pasted-plug key=token state=failed",
        ),
        (
            "secrets.toml cannot be used: a table is not a plugin id",
            "plugin=pasted-plug key=token state=failed",
        ),
        (
            "secrets.toml cannot be used: an agent variable's name is not valid",
            "plugin=pasted-plug key=token state=failed",
        ),
        (
            "secrets.toml cannot be used: an agent variable's name is reserved",
            "plugin=pasted-plug key=token state=failed",
        ),
    ] {
        assert!(
            log.lines().any(
                |line| line.contains(&format!("a secret did not resolve: {sentence}"))
                    && line.contains(fields)
            ),
            "{sentence}: {log}"
        );
    }
    // The routes refused the segment that is not UTF-8 before they ran:
    // that refusal's lines are in the log searched above, naming the
    // segment and never its text.
    let refused: Vec<&str> = log
        .lines()
        .filter(|line| line.contains("axum::rejection"))
        .collect();
    assert!(
        refused
            .iter()
            .any(|line| line.contains("Invalid UTF-8 in `name`")),
        "{log}"
    );
    // The pasted name's own failure is logged, naming no variable.
    assert!(
        log.lines().any(|line| line.contains(
            "a variable of the agent's environment did not resolve: \
             its entry's variable is not set state=empty"
        )),
        "{log}"
    );
}

impl Fx {
    /// Writes the script `bin/NAME` running `body`, and `secrets.toml` with a
    /// `[container_git]` whose token is that command's answer, then `more`.
    fn push_token(&self, name: &str, body: &str, more: &str) {
        let program = self.bin.join(name);
        script(&program, body);
        self.write(
            &format!(
                "[container_git]\ntoken = {{ command = [\"sh\", \"{}\"] }}\n{more}",
                program.display()
            ),
            0o600,
        );
    }
}

#[tokio::test]
async fn the_push_credential_is_resolved_listed_and_never_unused() {
    let fx = fixture().await;
    fx.push_token("push-token", "echo sa-push-61c0", "user = \"octo-bot\"\n");
    let (status, body) = fx.call(Method::GET, "/v1/secrets", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["container_git"]["name"], "token");
    assert_eq!(body["container_git"]["state"], "unchecked");
    assert_eq!(body["unused"], json!([]));
    let (_, checked) = fx
        .call(Method::POST, "/v1/secrets/check", Some(json!({})))
        .await;
    assert_eq!(checked["container_git"]["state"], "ok");
    assert!(!checked.to_string().contains("sa-push-61c0"));
    let credential = fx.state.secrets.container_git().await.unwrap().unwrap();
    assert_eq!(
        (credential.user.as_str(), credential.token.expose()),
        ("octo-bot", "sa-push-61c0")
    );
    let printed = format!("{credential:?}");
    assert!(!printed.contains("sa-push-61c0") && !printed.contains("octo-bot"));
}

#[tokio::test]
async fn no_table_is_no_credential_and_one_that_does_not_resolve_says_why() {
    let fx = fixture().await;
    assert!(fx.state.secrets.container_git().await.unwrap().is_none());
    assert_eq!(
        fx.call(Method::GET, "/v1/secrets", None).await.1["container_git"],
        Value::Null
    );
    fx.push_token("no-token", "exit 0", "");
    let why = fx.state.secrets.container_git().await.unwrap_err();
    assert!(
        why.starts_with("the push credential could not be put together: container_git.token ("),
        "{why}"
    );
    assert!(why.ends_with("). See Settings, Secrets."), "{why}");
    fx.push_token("push-token-2", "echo sa-push-2", "");
    assert_eq!(
        fx.state
            .secrets
            .container_git()
            .await
            .unwrap()
            .unwrap()
            .user,
        "x-access-token"
    );
}

#[tokio::test]
async fn the_push_token_s_host_is_read_from_the_file_and_runs_no_provider() {
    let fx = fixture().await;
    assert_eq!(fx.state.secrets.container_git_host().await, None);
    let ran = fx.bin.join("ran");
    fx.push_token(
        "push-token",
        &format!("touch '{}'; echo sa-push-61c0", ran.display()),
        "",
    );
    assert_eq!(
        fx.state.secrets.container_git_host().await.as_deref(),
        Some("github.com"),
        "the default"
    );
    fx.push_token(
        "push-token-2",
        &format!("touch '{}'; echo sa-push-62", ran.display()),
        "host = \"Git.Example.ORG\"\n",
    );
    assert_eq!(
        fx.state.secrets.container_git_host().await.as_deref(),
        Some("git.example.org")
    );
    assert!(!ran.exists(), "the token's command ran");
    fx.write("[agent_env]\nSA_PLAIN = \"x\"\n", 0o600);
    assert_eq!(fx.state.secrets.container_git_host().await, None);
}

#[tokio::test]
async fn the_push_credential_names_its_host_defaults_to_github_and_the_overview_shows_none() {
    let fx = fixture().await;
    fx.push_token("push-token", "echo sa-push-61c0", "");
    let credential = fx.state.secrets.container_git().await.unwrap().unwrap();
    assert_eq!(credential.host, "github.com", "the default");
    // Lower case, whatever the file wrote.
    fx.push_token(
        "push-token-2",
        "echo sa-push-62",
        "host = \"Git.Example.ORG\"\n",
    );
    let credential = fx.state.secrets.container_git().await.unwrap().unwrap();
    assert_eq!(credential.host, "git.example.org");
    let (status, body) = fx.call(Method::GET, "/v1/secrets", None).await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        !body.to_string().to_lowercase().contains("example.org"),
        "the host joins no answer: {body}"
    );
    assert_eq!(body["container_git"]["name"], "token");
    // A bad host makes the file unusable, as a bad user does.
    fx.push_token(
        "push-token-3",
        "echo sa-push-63",
        "host = \"https://github.com\"\n",
    );
    let why = fx.state.secrets.container_git().await.unwrap_err();
    assert!(
        why.contains("container_git.host must be a host name only"),
        "{why}"
    );
}

impl Fx {
    /// `GET uri` until `done` holds for its answer, which it returns. The
    /// bound is only an upper one, for a busy machine.
    async fn wait_for(&self, uri: &str, done: impl Fn(&Value) -> bool) -> Value {
        let deadline = Instant::now() + PATIENCE;
        loop {
            let (status, body) = self.call(Method::GET, uri, None).await;
            assert_eq!(status, StatusCode::OK, "{body}");
            if done(&body) {
                return body;
            }
            assert!(Instant::now() < deadline, "{uri} never got there: {body}");
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }
}
