//! The plugin routes of the daemon API, over a manager running the linked
//! fixture plugin in real time: success shapes, every error code, the token
//! check, events, paging, installing command-line programs, that no secret
//! value reaches a response or an event, and what a plugin declares: tools,
//! icons, views, typed fields, sorted and filtered listings, a field's
//! values and the catalog.

use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicUsize;
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::body::Body;
use axum::http::{header, Method, Request, StatusCode};
use axum::response::Response;
use chrono::Utc;
use http_body_util::BodyExt;
use serde_json::{json, Value};
use smithagents_core::agent::{Agent, AgentProgram, AgentState, Isolation, Repo, SourceControl};
use smithagents_core::event::{Event, EventKind};
use smithagents_core::ids::{AgentId, RepoId};
use smithagents_core::palette::palette;
use smithagents_core::plugin::{PluginState, PluginStatus};
use smithagents_plugin_fixture::Fixture;
use smithagents_plugin_host::{build_target, MiseInstaller, MiseRelease, MISE_VERSION};
use smithagents_plugin_host::{
    icon_version, CommandFinder, CommandOverride, LinkedRuntime, OverrideTo, PluginRuntime,
    StaticSecrets,
};
use smithagents_plugin_protocol::{
    HostApi, Item, Manifest, Plugin, PluginError, SyncPage, SyncRequest,
};
use smithagents_server::api::{router, AppState};
use smithagents_server::events::{DeltaHub, EventBus};
use smithagents_server::feedback::FeedbackService;
use smithagents_server::harness::fake::FakeHarness;
use smithagents_server::intents::{IntentService, IntentServiceConfig};
use smithagents_server::paths::Paths;
use smithagents_server::plugins::{
    LoadedIcon, LoadedPlugin, ManagerConfig, Origin, PluginBackend, PluginManager,
};
use smithagents_server::queue::{Scheduler, SchedulerHandle};
use smithagents_server::repo_coord::RepoCoordinator;
use smithagents_server::secrets::SecretsService;
use smithagents_server::service::{AgentService, AgentServiceConfig};
use smithagents_server::store::Store;
use smithagents_server::tasks::TaskScope;
use tempfile::TempDir;
use tokio::sync::broadcast;
use tower::ServiceExt;

mod common;

const TOKEN: &str = "test-token-123";
const SECRET: &str = "s3cr3t-value";
const PATIENCE: Duration = Duration::from_secs(20);

/// A plugin whose sync waits until the test lets it go.
struct Gate {
    started: Mutex<mpsc::Sender<()>>,
    release: Mutex<mpsc::Receiver<()>>,
}

impl Plugin for Gate {
    fn sync(&self, host: &dyn HostApi, req: SyncRequest) -> Result<SyncPage, PluginError> {
        let _ = self.started.lock().unwrap().send(());
        // A dropped sender also lets the call end.
        let _ = self.release.lock().unwrap().recv();
        Fixture.sync(host, req)
    }
}

fn manifest(id: &str, extra: &str) -> Manifest {
    Manifest::parse(&format!(
        "id = \"{id}\"\nname = \"Test {id}\"\nversion = \"1.0.0\"\ncontract = 1\n\
         host = \"in-process\"\nhosts = [\"api.example.com\"]\n{extra}\n\
         [[resources]]\nkind = \"items\"\nlabel = \"Items\"\ninterval_secs = 3600\n"
    ))
    .unwrap()
}

fn loaded(manifest: Manifest, plugin: Arc<dyn Plugin>) -> LoadedPlugin {
    let runtime: Arc<dyn PluginRuntime> =
        Arc::new(LinkedRuntime::new(plugin, Duration::from_secs(60)));
    LoadedPlugin {
        manifest,
        origin: Origin::Installed,
        backend: Ok(PluginBackend::Code(runtime)),
        icons: Vec::new(),
        notes: Vec::new(),
    }
}

fn builtin(manifest: Manifest, plugin: Arc<dyn Plugin>) -> LoadedPlugin {
    LoadedPlugin {
        origin: Origin::Builtin,
        ..loaded(manifest, plugin)
    }
}

struct Fx {
    _tmp: TempDir,
    state: AppState,
    events: Mutex<broadcast::Receiver<Event>>,
    /// Everything the routes answered and the events published, as text.
    seen: Mutex<Vec<String>>,
    gate_started: Mutex<mpsc::Receiver<()>>,
    gate_release: mpsc::Sender<()>,
    _sched: SchedulerHandle,
    /// The version of the typed plugin's own icon ([`typed_fixture`]).
    icon_version: String,
}

async fn fixture() -> Fx {
    let secrets = StaticSecrets(
        [(
            ("fixture".to_owned(), "token".to_owned()),
            SECRET.to_owned(),
        )]
        .into_iter()
        .collect(),
    );
    app(
        |gate| {
            vec![
                loaded(
                    manifest(
                        "fixture",
                        "[[secrets]]\nkey = \"token\"\nlabel = \"Token\"\nhosts = [\"api.example.com\"]\n\
                         [[settings]]\nkey = \"note\"\nlabel = \"Note\"\nkind = \"text\"\n",
                    ),
                    Arc::new(Fixture),
                ),
                loaded(
                    manifest(
                        "needy",
                        "[[settings]]\nkey = \"repos\"\nlabel = \"Repos\"\nkind = \"list\"\nrequired = true\n",
                    ),
                    Arc::new(Fixture),
                ),
                loaded(manifest("gated", ""), Arc::new(gate)),
                LoadedPlugin {
                    manifest: manifest("broken", ""),
                    origin: Origin::Installed,
                    backend: Err("the entry file is not a component".into()),
                    icons: Vec::new(),
                    notes: Vec::new(),
                },
            ]
        },
        secrets,
        ManagerConfig::default(),
    )
    .await
}

/// A daemon state whose manager runs `plugins(gate)`.
async fn app(
    plugins: impl FnOnce(Gate) -> Vec<LoadedPlugin>,
    secrets: StaticSecrets,
    cfg: ManagerConfig,
) -> Fx {
    let tmp = TempDir::new().unwrap();
    let store = Store::open_in_memory().await.unwrap();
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
        harness: Arc::new(harness),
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

    let (started_tx, started_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let gate = Gate {
        started: Mutex::new(started_tx),
        release: Mutex::new(release_rx),
    };
    let manager = PluginManager::start(
        store.clone(),
        bus.clone(),
        Arc::new(secrets),
        plugins(gate),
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
        token: Arc::from(TOKEN),
        instance_id: Arc::from("0123456789abcdef"),
        ws_clients: Arc::new(AtomicUsize::new(0)),
        started_at: Instant::now(),
    };
    Fx {
        _tmp: tmp,
        state,
        events: Mutex::new(events),
        seen: Mutex::new(vec![]),
        gate_started: Mutex::new(started_rx),
        gate_release: release_tx,
        _sched: sched,
        icon_version: String::new(),
    }
}

impl Fx {
    async fn send(&self, mut req: Request<Body>) -> (StatusCode, Value) {
        if !req.headers().contains_key(header::HOST) {
            req.headers_mut()
                .insert(header::HOST, header::HeaderValue::from_static("127.0.0.1"));
        }
        let resp = router(self.state.clone()).oneshot(req).await.unwrap();
        let status = resp.status();
        let bytes = resp.into_body().collect().await.unwrap().to_bytes();
        let text = String::from_utf8_lossy(&bytes).into_owned();
        self.seen.lock().unwrap().push(text.clone());
        let json = serde_json::from_str(&text).unwrap_or(Value::String(text));
        (status, json)
    }

    async fn call(&self, method: Method, uri: &str, body: Option<Value>) -> (StatusCode, Value) {
        self.call_raw(method, uri, body.map(|v| v.to_string()))
            .await
    }

    async fn call_raw(
        &self,
        method: Method,
        uri: &str,
        body: Option<String>,
    ) -> (StatusCode, Value) {
        let req = Request::builder()
            .method(method)
            .uri(uri)
            .header(header::AUTHORIZATION, format!("Bearer {TOKEN}"))
            .header(header::CONTENT_TYPE, "application/json")
            .body(body.map_or_else(Body::empty, Body::from))
            .unwrap();
        self.send(req).await
    }

    async fn get(&self, uri: &str) -> (StatusCode, Value) {
        self.call(Method::GET, uri, None).await
    }

    async fn post(&self, uri: &str) -> (StatusCode, Value) {
        self.call(Method::POST, uri, None).await
    }

    /// Events published so far, as they stand now.
    fn drain(&self) -> Vec<EventKind> {
        let mut out = vec![];
        let mut rx = self.events.lock().unwrap();
        while let Ok(e) = rx.try_recv() {
            self.seen
                .lock()
                .unwrap()
                .push(serde_json::to_string(&e).unwrap());
            out.push(e.kind);
        }
        out
    }

    /// Reads the bus until `pred` holds for everything read so far, and
    /// returns all of it. Store and publish are two steps, so a state the API
    /// shows can be a moment ahead of its event; gives up after `PATIENCE`
    /// and prints what it did read.
    async fn events_until(
        &self,
        what: &str,
        pred: impl Fn(&[EventKind]) -> bool,
    ) -> Vec<EventKind> {
        let deadline = Instant::now() + PATIENCE;
        let mut all = vec![];
        loop {
            all.extend(self.drain());
            if pred(&all) {
                return all;
            }
            assert!(
                Instant::now() < deadline,
                "gave up waiting for {what}; read: {all:?}"
            );
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    /// Polls `GET /v1/plugins/{id}` until `pred` holds.
    async fn until(&self, id: &str, what: &str, pred: impl Fn(&Value) -> bool) -> Value {
        let deadline = Instant::now() + PATIENCE;
        loop {
            let (status, body) = self.get(&format!("/v1/plugins/{id}")).await;
            assert_eq!(status, StatusCode::OK, "{body}");
            if pred(&body) {
                return body;
            }
            assert!(
                Instant::now() < deadline,
                "gave up waiting until {what}: {body}"
            );
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }
}

fn assert_error(status: StatusCode, body: &Value, want: StatusCode, code: &str) {
    assert_eq!(status, want, "{body}");
    assert_eq!(body["error"], code, "{body}");
    assert!(body["message"].is_string(), "{body}");
}

/// `GET path`, which must answer 200: its body.
async fn get(fx: &Fx, path: &str) -> Value {
    let (status, body) = fx.get(path).await;
    assert_eq!(status, StatusCode::OK, "{path}: {body}");
    body
}

/// `GET path`: its status and body.
async fn get_status(fx: &Fx, path: &str) -> (StatusCode, Value) {
    fx.get(path).await
}

/// `GET path`: the whole response, headers and all.
async fn raw_get(fx: &Fx, path: &str) -> Response {
    let req = Request::builder()
        .uri(path)
        .header(header::HOST, "127.0.0.1")
        .header(header::AUTHORIZATION, format!("Bearer {TOKEN}"))
        .body(Body::empty())
        .unwrap();
    router(fx.state.clone()).oneshot(req).await.unwrap()
}

/// The bytes of a response's body.
async fn body_bytes(r: Response) -> Vec<u8> {
    r.into_body().collect().await.unwrap().to_bytes().to_vec()
}

/// `value`'s JSON text, percent-encoded for a query string.
fn enc(value: Value) -> String {
    value
        .to_string()
        .bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                char::from(b).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}

/// The ids of a page of items, in order.
fn ids_of(page: &Value) -> Vec<String> {
    page["items"]
        .as_array()
        .unwrap_or_else(|| panic!("not a page: {page}"))
        .iter()
        .map(|i| i["id"].as_str().unwrap().to_owned())
        .collect()
}

/// The entry of `resources` for `kind`, in a plugin's status or a catalog's
/// plugin.
fn resource<'v>(plugin: &'v Value, kind: &str) -> &'v Value {
    plugin["resources"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["kind"] == kind)
        .unwrap_or_else(|| panic!("no resource {kind}: {plugin}"))
}

/// The entry of a list of tools whose `tool_id` is `id`.
fn tool<'v>(tools: &'v Value, id: &str) -> &'v Value {
    tools
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["tool_id"] == id)
        .unwrap_or_else(|| panic!("no tool {id}: {tools}"))
}

fn item_count(plugin: &Value) -> u64 {
    plugin["resources"][0]["item_count"].as_u64().unwrap()
}

#[tokio::test]
async fn lists_and_gets_plugins_sorted_and_disabled() {
    let fx = fixture().await;
    let (status, body) = fx.get("/v1/plugins").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let ids: Vec<_> = body
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, ["broken", "fixture", "gated", "needy"]);

    let (status, body) = fx.get("/v1/plugins/fixture").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["enabled"], false);
    assert_eq!(body["state"], json!({"kind": "disabled"}));
    assert_eq!(body["resources"][0]["kind"], "items");
    assert_eq!(body["builtin"], false);

    let (status, body) = fx.get("/v1/plugins/nope").await;
    assert_error(status, &body, StatusCode::NOT_FOUND, "plugin_not_found");
}

#[tokio::test]
async fn enable_syncs_and_publishes_events_then_disable() {
    let fx = fixture().await;
    let (status, body) = fx.post("/v1/plugins/fixture/enable").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["enabled"], true);

    let done = fx
        .until("fixture", "six items", |p| item_count(p) == 6)
        .await;
    assert_eq!(done["state"], json!({"kind": "ready"}));

    let synced = |e: &EventKind| {
        matches!(
            e,
            EventKind::ResourceSynced { plugin_id, resource, upserted: 6, deleted: 0, .. }
                if plugin_id == "fixture" && resource == "items"
        )
    };
    let updated = |e: &EventKind| matches!(e, EventKind::PluginUpdated(s) if s.id == "fixture");
    fx.events_until("the synced and updated events", |events| {
        events.iter().any(synced) && events.iter().any(updated)
    })
    .await;

    // A manual sync is accepted and runs again.
    let before = done["resources"][0]["last_run_at"].clone();
    let (status, body) = fx.post("/v1/plugins/fixture/resources/items/sync").await;
    assert_eq!(status, StatusCode::ACCEPTED, "{body}");
    fx.until("fixture", "another run", |p| {
        p["resources"][0]["last_run_at"] != before && p["resources"][0]["syncing"] == false
    })
    .await;

    let (status, body) = fx.post("/v1/plugins/fixture/disable").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["enabled"], false);
    assert_eq!(body["state"], json!({"kind": "disabled"}));
}

#[tokio::test]
async fn settings_round_trip_and_refusals() {
    let fx = fixture().await;
    let (status, body) = fx.get("/v1/plugins/fixture/settings").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body, json!({}));

    let (status, body) = fx
        .call(
            Method::PUT,
            "/v1/plugins/fixture/settings",
            Some(json!({"note": "hello"})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["id"], "fixture");
    let (status, body) = fx.get("/v1/plugins/fixture/settings").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body, json!({"note": "hello"}));

    // A value the manifest refuses.
    let (status, body) = fx
        .call(Method::PUT, "/v1/plugins/needy/settings", Some(json!({})))
        .await;
    assert_error(status, &body, StatusCode::BAD_REQUEST, "invalid_settings");
    assert!(
        body["message"].as_str().unwrap().contains("repos"),
        "{body}"
    );
    let (status, body) = fx
        .call(
            Method::PUT,
            "/v1/plugins/fixture/settings",
            Some(json!({"note": 5})),
        )
        .await;
    assert_error(status, &body, StatusCode::BAD_REQUEST, "invalid_settings");
    // Nothing was stored by the refusals.
    let (_, body) = fx.get("/v1/plugins/needy/settings").await;
    assert_eq!(body, json!({}));

    // Not an object, not JSON, too large.
    let (status, body) = fx
        .call(
            Method::PUT,
            "/v1/plugins/fixture/settings",
            Some(json!([1])),
        )
        .await;
    assert_error(status, &body, StatusCode::BAD_REQUEST, "invalid_settings");
    let (status, body) = fx
        .call_raw(
            Method::PUT,
            "/v1/plugins/fixture/settings",
            Some("{".into()),
        )
        .await;
    assert_error(status, &body, StatusCode::BAD_REQUEST, "bad_request");
    let big = json!({"note": "x".repeat(64 * 1024)}).to_string();
    let (status, body) = fx
        .call_raw(Method::PUT, "/v1/plugins/fixture/settings", Some(big))
        .await;
    assert_error(
        status,
        &body,
        StatusCode::PAYLOAD_TOO_LARGE,
        "payload_too_large",
    );

    let (status, body) = fx
        .call(Method::PUT, "/v1/plugins/nope/settings", Some(json!({})))
        .await;
    assert_error(status, &body, StatusCode::NOT_FOUND, "plugin_not_found");
    let (status, body) = fx.get("/v1/plugins/nope/settings").await;
    assert_error(status, &body, StatusCode::NOT_FOUND, "plugin_not_found");
}

#[tokio::test]
async fn sync_errors_say_why() {
    let fx = fixture().await;
    let sync = |id: &str, kind: &str| format!("/v1/plugins/{id}/resources/{kind}/sync");

    let (status, body) = fx.post(&sync("nope", "items")).await;
    assert_error(status, &body, StatusCode::NOT_FOUND, "plugin_not_found");
    let (status, body) = fx.post(&sync("fixture", "nope")).await;
    assert_error(status, &body, StatusCode::NOT_FOUND, "resource_not_found");

    // Disabled.
    let (status, body) = fx.post(&sync("fixture", "items")).await;
    assert_error(status, &body, StatusCode::CONFLICT, "plugin_disabled");

    // Enabled but needing settings.
    fx.post("/v1/plugins/needy/enable").await;
    let needy = fx
        .until("needy", "needs settings", |p| {
            p["state"]["kind"] == "needs_settings"
        })
        .await;
    let (status, body) = fx.post(&sync("needy", "items")).await;
    assert_error(status, &body, StatusCode::CONFLICT, "plugin_not_ready");
    assert!(
        body["message"].as_str().unwrap().contains("repos"),
        "{body} {needy}"
    );

    // Enabled but it never loaded.
    fx.post("/v1/plugins/broken/enable").await;
    let (status, body) = fx.post(&sync("broken", "items")).await;
    assert_error(status, &body, StatusCode::CONFLICT, "plugin_not_ready");
    assert!(
        body["message"]
            .as_str()
            .unwrap()
            .contains("not a component"),
        "{body}"
    );
    let (_, broken) = fx.get("/v1/plugins/broken").await;
    assert_eq!(broken["state"]["kind"], "load_failed");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_second_sync_of_a_running_resource_is_refused() {
    let fx = fixture().await;
    fx.post("/v1/plugins/gated/enable").await;
    // The first run starts at once and waits at the gate.
    tokio::task::block_in_place(|| {
        fx.gate_started
            .lock()
            .unwrap()
            .recv_timeout(PATIENCE)
            .expect("the gated plugin started")
    });
    let (status, body) = fx.post("/v1/plugins/gated/resources/items/sync").await;
    assert_error(status, &body, StatusCode::CONFLICT, "sync_in_progress");
    // One release per page: the fixture lists three.
    for _ in 0..3 {
        fx.gate_release.send(()).unwrap();
    }
    let done = fx
        .until("gated", "its run to end", |p| item_count(p) == 6)
        .await;
    assert!(matches!(
        serde_json::from_value::<PluginState>(done["state"].clone()).unwrap(),
        PluginState::Ready
    ));
}

#[tokio::test]
async fn items_page_with_after_and_filter() {
    let fx = fixture().await;
    fx.post("/v1/plugins/fixture/enable").await;
    fx.until("fixture", "six items", |p| item_count(p) == 6)
        .await;
    let base = "/v1/plugins/fixture/resources/items/items";

    let (status, first) = fx.get(&format!("{base}?limit=4")).await;
    assert_eq!(status, StatusCode::OK, "{first}");
    assert_eq!(first["items"].as_array().unwrap().len(), 4);
    let next = first["next"].as_str().expect("a next cursor").to_owned();

    let (status, second) = fx.get(&format!("{base}?limit=4&after={next}")).await;
    assert_eq!(status, StatusCode::OK, "{second}");
    assert_eq!(second["items"].as_array().unwrap().len(), 2);
    assert!(second["next"].is_null(), "{second}");
    let mut ids: Vec<_> = first["items"]
        .as_array()
        .unwrap()
        .iter()
        .chain(second["items"].as_array().unwrap())
        .map(|i| i["id"].as_str().unwrap().to_owned())
        .collect();
    ids.sort();
    ids.dedup();
    assert_eq!(ids.len(), 6);

    // The default limit lists all six; zero is raised to one; a huge one is capped.
    let (_, all) = fx.get(base).await;
    assert_eq!(all["items"].as_array().unwrap().len(), 6);
    let (_, one) = fx.get(&format!("{base}?limit=0")).await;
    assert_eq!(one["items"].as_array().unwrap().len(), 1);
    let (status, _) = fx.get(&format!("{base}?limit=100000")).await;
    assert_eq!(status, StatusCode::OK);

    let (status, found) = fx.get(&format!("{base}?q=item-3")).await;
    assert_eq!(status, StatusCode::OK, "{found}");
    assert_eq!(found["items"].as_array().unwrap().len(), 1, "{found}");

    let (status, body) = fx.get(&format!("{base}?after=zz")).await;
    assert_error(status, &body, StatusCode::BAD_REQUEST, "bad_cursor");
    let long = "a".repeat(257);
    let (status, body) = fx.get(&format!("{base}?q={long}")).await;
    assert_error(status, &body, StatusCode::BAD_REQUEST, "invalid");
    let ok = "a".repeat(256);
    let (status, _) = fx.get(&format!("{base}?q={ok}")).await;
    assert_eq!(status, StatusCode::OK);
    let (status, body) = fx.get(&format!("{base}?limit=abc")).await;
    assert_error(status, &body, StatusCode::BAD_REQUEST, "bad_request");

    let (status, body) = fx.get("/v1/plugins/nope/resources/items/items").await;
    assert_error(status, &body, StatusCode::NOT_FOUND, "plugin_not_found");
    let (status, body) = fx.get("/v1/plugins/fixture/resources/nope/items").await;
    assert_error(status, &body, StatusCode::NOT_FOUND, "resource_not_found");
}

#[tokio::test]
async fn every_plugin_route_needs_the_token() {
    let fx = fixture().await;
    let routes = [
        (Method::GET, "/v1/plugins"),
        (Method::GET, "/v1/plugins/fixture"),
        (Method::POST, "/v1/plugins/fixture/enable"),
        (Method::POST, "/v1/plugins/fixture/disable"),
        (Method::GET, "/v1/plugins/fixture/settings"),
        (Method::PUT, "/v1/plugins/fixture/settings"),
        (Method::GET, "/v1/plugins/fixture/vocabulary"),
        (Method::PUT, "/v1/plugins/fixture/vocabulary"),
        (Method::POST, "/v1/plugins/fixture/resources/items/sync"),
        (Method::GET, "/v1/plugins/fixture/resources/items/items"),
        (Method::POST, "/v1/plugins/fixture/commands/gh/install"),
        (Method::GET, "/v1/plugins/fixture/commands/gh/install"),
        (Method::GET, "/v1/tools"),
        (Method::GET, "/v1/catalog"),
        (Method::GET, "/v1/plugins/fixture/icon"),
        (Method::GET, "/v1/plugins/fixture/tools/items/icon"),
        (
            Method::GET,
            "/v1/plugins/fixture/resources/items/values?field=x",
        ),
        (
            Method::GET,
            "/v1/plugins/fixture/resources/items/links?item=x",
        ),
    ];
    for (method, uri) in routes {
        for auth in [None, Some("Bearer wrong")] {
            let mut req = Request::builder().method(method.clone()).uri(uri);
            if let Some(auth) = auth {
                req = req.header(header::AUTHORIZATION, auth);
            }
            let (status, body) = fx.send(req.body(Body::from("{}")).unwrap()).await;
            assert_error(status, &body, StatusCode::UNAUTHORIZED, "unauthorized");
        }
    }
    // None of those changed anything.
    let (_, body) = fx.get("/v1/plugins/fixture").await;
    assert_eq!(body["enabled"], false);
}

#[tokio::test]
async fn no_response_or_event_holds_a_secret_value() {
    let fx = fixture().await;
    fx.post("/v1/plugins/fixture/enable").await;
    fx.until("fixture", "six items", |p| item_count(p) == 6)
        .await;
    fx.get("/v1/plugins").await;
    fx.get("/v1/plugins/fixture").await;
    fx.get("/v1/plugins/fixture/settings").await;
    fx.get("/v1/plugins/fixture/resources/items/items").await;
    fx.get("/v1/tools").await;
    fx.get("/v1/catalog").await;
    fx.call(
        Method::PUT,
        "/v1/plugins/fixture/settings",
        Some(json!({"note": "hi"})),
    )
    .await;
    fx.post("/v1/plugins/fixture/resources/items/sync").await;
    fx.post("/v1/plugins/needy/enable").await;
    fx.post("/v1/plugins/fixture/disable").await;
    fx.drain();
    let seen = fx.seen.lock().unwrap();
    assert!(seen.len() > 10, "{}", seen.len());
    for text in seen.iter() {
        assert!(!text.contains(SECRET), "{text}");
        assert!(!text.contains(TOKEN), "{text}");
    }
}

#[tokio::test]
async fn a_client_that_drops_an_enable_request_does_not_cancel_it() {
    use futures::FutureExt;

    let fx = fixture().await;
    let req = Request::builder()
        .method(Method::POST)
        .uri("/v1/plugins/fixture/enable")
        .header(header::HOST, "127.0.0.1")
        .header(header::AUTHORIZATION, format!("Bearer {TOKEN}"))
        .body(Body::empty())
        .unwrap();
    // Poll the request once, then drop it, as hyper does on a disconnect.
    let pending = router(fx.state.clone()).oneshot(req);
    let _ = pending.now_or_never();

    // The change still completes: the live state, the run it starts and the event.
    fx.until("fixture", "six items after a dropped enable", |p| {
        p["enabled"] == true && item_count(p) == 6
    })
    .await;
    fx.events_until("the enabled plugin's update", |events| {
        events
            .iter()
            .any(|e| matches!(e, EventKind::PluginUpdated(s) if s.id == "fixture" && s.enabled))
    })
    .await;
}

// ------------------------------------------------------------------ commands
//
// The manager's only search path is the test's own directory, holding a
// fake `mise` the test writes: nothing installed on the machine is found or
// run.

/// A command named `name` whose mise spec is its name.
fn command(name: &str) -> String {
    format!(
        "[[commands]]\nname = \"{name}\"\nlabel = \"Command {name}\"\n\
         install_url = \"https://commands.example.com\"\n\
         install = {{ mise = \"{name}\", brew = \"{name}\" }}\n"
    )
}

/// A fake `mise` that logs its arguments, one per line, to
/// `<dir>/mise-<spec>.log`, then acts on the spec: `fail` prints and exits
/// 3; `slow` creates `<dir>/started-slow` and waits for `<dir>/go`; any
/// other spec creates an executable of that name in `<dir>`.
fn fake_mise(dir: &Path) {
    use std::os::unix::fs::PermissionsExt;
    let d = dir.display();
    let body = format!(
        "#!/bin/sh\n\
         for a in \"$@\"; do echo \"$a\" >> '{d}/mise-'\"$3\"'.log'; done\n\
         case \"$3\" in\n\
         fail) echo out-5ecret; echo err-5ecret >&2; exit 3 ;;\n\
         slow) touch '{d}/started-slow'; while [ ! -f '{d}/go' ]; do sleep 0.02; done ;;\n\
         esac\n\
         printf '#!/bin/sh\\n' > '{d}/'\"$3\"; chmod 755 '{d}/'\"$3\"\n"
    );
    let path = dir.join("mise");
    std::fs::write(&path, body).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

fn mise_log(dir: &Path, spec: &str) -> String {
    std::fs::read_to_string(dir.join(format!("mise-{spec}.log"))).unwrap_or_default()
}

/// What a stand-in for mise's release host answers to every request.
enum MiseReply {
    /// 200 with these bytes.
    File(Vec<u8>),
    /// This status, with no body.
    Status(u16),
    /// No answer: the connection is held open until the channel says
    /// `true`, then closed.
    Stall(tokio::sync::watch::Receiver<bool>),
}

/// A loopback stand-in for mise's release host, written by hand (as the
/// plugin host's tests do), and the count of requests it saw. It runs until
/// the test's runtime ends.
async fn mise_host(reply: MiseReply) -> (u16, Arc<AtomicUsize>) {
    use std::sync::atomic::Ordering;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let requests = Arc::new(AtomicUsize::new(0));
    let seen = requests.clone();
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let mut head = Vec::new();
            let mut buf = [0u8; 1024];
            while !head.windows(4).any(|w| w == b"\r\n\r\n") {
                match stream.read(&mut buf).await {
                    Ok(0) | Err(_) => break,
                    Ok(n) => head.extend_from_slice(&buf[..n]),
                }
            }
            seen.fetch_add(1, Ordering::SeqCst);
            let out = match &reply {
                MiseReply::File(bytes) => [
                    format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        bytes.len()
                    )
                    .as_bytes(),
                    bytes,
                ]
                .concat(),
                MiseReply::Status(code) => format!(
                    "HTTP/1.1 {code} Refused\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                )
                .into_bytes(),
                MiseReply::Stall(release) => {
                    let mut release = release.clone();
                    tokio::spawn(async move {
                        let _ = release.wait_for(|go| *go).await;
                        drop(stream);
                    });
                    continue;
                }
            };
            let _ = stream.write_all(&out).await;
            let _ = stream.shutdown().await;
        }
    });
    (port, requests)
}

/// The mise the stand-in serves: `--version` prints MISE_VERSION; any other
/// run is `fake_mise(dir)`'s. Nothing named mise is left in `dir`, so the
/// manager's lookup finds none.
fn served_mise(dir: &Path) -> Vec<u8> {
    fake_mise(dir);
    let path = dir.join("mise");
    let script = std::fs::read_to_string(&path).unwrap();
    std::fs::remove_file(&path).unwrap();
    let proof =
        format!("#!/bin/sh\nif [ \"$1\" = --version ]; then echo {MISE_VERSION}; exit 0; fi\n");
    script.replacen("#!/bin/sh\n", &proof, 1).into_bytes()
}

/// The test's release of `bytes`, for this build's machine.
fn release_of(bytes: &[u8]) -> MiseRelease {
    use sha2::{Digest, Sha256};
    let sha256: String = Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    MiseRelease {
        target: build_target().leak(),
        file: "mise-test",
        size: bytes.len() as u64,
        sha256: sha256.leak(),
    }
}

/// [`command_plugins`], with a finder of `dir` and the installer
/// `MiseInstaller::loopback(port, vec![release_of(bytes)], home)`.
async fn mise_app(dir: &Path, port: u16, bytes: &[u8], home: &Path) -> Fx {
    app(
        |_gate| command_plugins(),
        StaticSecrets(Default::default()),
        ManagerConfig {
            commands: CommandFinder::new(vec![dir.to_path_buf()]),
            mise: MiseInstaller::loopback(port, vec![release_of(bytes)], home.to_path_buf()),
            ..ManagerConfig::default()
        },
    )
    .await
}

/// Built-in plugins each needing one command, a built-in one with install hints
/// but no mise spec, and an installed one declaring a command.
fn command_plugins() -> Vec<LoadedPlugin> {
    let hinted = "[[commands]]\nname = \"jq\"\nlabel = \"jq\"\ninstall = { brew = \"jq\" }\n";
    vec![
        builtin(manifest("needs-gh", &command("gh")), Arc::new(Fixture)),
        builtin(manifest("failing", &command("fail")), Arc::new(Fixture)),
        builtin(manifest("waiting", &command("slow")), Arc::new(Fixture)),
        builtin(manifest("hinted", hinted), Arc::new(Fixture)),
        loaded(manifest("third", &command("gh")), Arc::new(Fixture)),
    ]
}

/// [`command_plugins`], with a finder of `dir`.
async fn command_app(dir: &Path) -> Fx {
    app(
        |_gate| command_plugins(),
        StaticSecrets(Default::default()),
        ManagerConfig {
            commands: CommandFinder::new(vec![dir.to_path_buf()]),
            ..ManagerConfig::default()
        },
    )
    .await
}

fn install_request(uri: &str) -> Request<Body> {
    Request::builder()
        .method(Method::POST)
        .uri(uri)
        .header(header::HOST, "127.0.0.1")
        .header(header::AUTHORIZATION, format!("Bearer {TOKEN}"))
        .body(Body::empty())
        .unwrap()
}

/// Waits until `path` exists.
async fn file_appears(path: PathBuf) {
    let deadline = Instant::now() + PATIENCE;
    while !path.exists() {
        assert!(Instant::now() < deadline, "no {}", path.display());
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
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

/// Everything this test binary logs, from every test. Global on purpose: a
/// subscriber set for one thread misses events whose call site another
/// test's thread reached first (tracing caches the interest per call site).
fn logs() -> &'static Logs {
    static LOGS: std::sync::OnceLock<Logs> = std::sync::OnceLock::new();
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

#[tokio::test]
async fn installing_a_command_runs_mise_use_global_and_the_plugin_becomes_ready() {
    let dir = TempDir::new().unwrap();
    fake_mise(dir.path());
    let fx = command_app(dir.path()).await;
    let before = fx
        .until("needs-gh", "needs setup", |p| {
            p["state"]["kind"] == "needs_setup"
        })
        .await;
    assert_eq!(
        before["state"]["commands"],
        json!([{
            "name": "gh",
            "label": "Command gh",
            "reason": "not installed",
            "install_url": "https://commands.example.com/",
            "install": {"brew": "gh", "mise": "gh"},
        }]),
        "{before}"
    );
    assert_eq!(item_count(&before), 0);

    let (status, body) = fx.post("/v1/plugins/needs-gh/commands/gh/install").await;

    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["plugin"]["id"], "needs-gh");
    assert_eq!(body["plugin"]["state"], json!({"kind": "ready"}), "{body}");
    assert_eq!(
        body["installed"],
        json!([{"name": "Command gh", "spec": "gh"}])
    );
    assert_eq!(mise_log(dir.path(), "gh"), "use\n--global\ngh\n");
    fx.until("needs-gh", "its six items", |p| item_count(p) == 6)
        .await;
}

#[tokio::test]
async fn a_mise_that_exits_0_and_installs_nothing_leaves_an_answer_whose_status_says_so() {
    use std::os::unix::fs::PermissionsExt;
    let dir = TempDir::new().unwrap();
    let mise = dir.path().join("mise");
    std::fs::write(&mise, "#!/bin/sh\nexit 0\n").unwrap();
    std::fs::set_permissions(&mise, std::fs::Permissions::from_mode(0o755)).unwrap();
    let fx = command_app(dir.path()).await;

    let (status, body) = fx.post("/v1/plugins/needs-gh/commands/gh/install").await;

    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        body["installed"],
        json!([{"name": "Command gh", "spec": "gh"}]),
        "what mise installed"
    );
    assert_eq!(body["plugin"]["state"]["kind"], "needs_setup", "{body}");
    assert_eq!(
        body["plugin"]["state"]["commands"][0]["reason"], "not installed",
        "{body}"
    );
}

#[tokio::test]
async fn a_failing_install_answers_with_its_exit_status_and_nothing_mise_printed() {
    let logs = logs();
    let dir = TempDir::new().unwrap();
    fake_mise(dir.path());
    let fx = command_app(dir.path()).await;

    let (status, body) = fx.post("/v1/plugins/failing/commands/fail/install").await;

    assert_error(status, &body, StatusCode::BAD_GATEWAY, "install_failed");
    assert_eq!(body["message"], "mise failed with exit status 3", "{body}");
    assert_eq!(mise_log(dir.path(), "fail"), "use\n--global\nfail\n");
    let (_, plugin) = fx.get("/v1/plugins/failing").await;
    assert_eq!(plugin["state"]["kind"], "needs_setup", "{plugin}");
    fx.drain();
    let logged = logs.text();
    assert!(
        logged
            .contains("the command was not installed: mise failed (exit status 3) plugin=failing"),
        "{logged}"
    );
    for text in fx.seen.lock().unwrap().iter() {
        assert!(!text.contains("5ecret"), "{text}");
    }
    assert!(!logged.contains("out-5ecret"), "{logged}");
    assert!(logged.contains("err-5ecret"), "{logged}");
}

#[tokio::test]
async fn install_refusals_say_why() {
    // No mise in the search path.
    let dir = TempDir::new().unwrap();
    let fx = command_app(dir.path()).await;
    let install = |id: &str, command: &str| format!("/v1/plugins/{id}/commands/{command}/install");

    let (status, body) = fx.post(&install("needs-gh", "gh")).await;
    assert_error(status, &body, StatusCode::CONFLICT, "mise_missing");
    assert!(
        body["message"]
            .as_str()
            .unwrap()
            .contains("https://mise.jdx.dev"),
        "{body}"
    );
    assert_eq!(body["message"], format!("mise is not installed, and SmithAgents has no mise for this kind of machine ({} {}); install it from https://mise.jdx.dev, then try again", std::env::consts::OS, std::env::consts::ARCH));
    let (status, body) = fx.post(&install("hinted", "jq")).await;
    assert_error(status, &body, StatusCode::BAD_REQUEST, "no_installer");
    let (status, body) = fx.post(&install("third", "gh")).await;
    assert_error(status, &body, StatusCode::FORBIDDEN, "not_allowed");
    let (status, body) = fx.post(&install("third", "nope")).await;
    assert_error(status, &body, StatusCode::FORBIDDEN, "not_allowed");
    let (status, body) = fx.post(&install("nope", "gh")).await;
    assert_error(status, &body, StatusCode::NOT_FOUND, "plugin_not_found");
    let (status, body) = fx.post(&install("needs-gh", "jq")).await;
    assert_error(status, &body, StatusCode::NOT_FOUND, "command_not_found");

    // The installed plugin is listed as needing approval and never ran.
    let (status, body) = fx.post("/v1/plugins/third/enable").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, body) = fx.post("/v1/plugins/third/resources/items/sync").await;
    assert_error(status, &body, StatusCode::CONFLICT, "plugin_not_ready");
    assert_eq!(
        body["message"],
        "command-line programs need approval, which is not built yet"
    );
    let (_, third) = fx.get("/v1/plugins/third").await;
    assert_eq!(third["state"]["kind"], "needs_setup", "{third}");
    assert_eq!(
        third["state"]["commands"][0]["install"],
        json!({}),
        "{third}"
    );
    assert_eq!(item_count(&third), 0);
}

#[tokio::test]
async fn an_install_is_refused_while_a_flag_gives_the_command_s_file() {
    let dir = TempDir::new().unwrap();
    fake_mise(dir.path());
    let over = CommandOverride {
        flag: "--gh-bin".into(),
        to: OverrideTo::Path("/path/to/gh".into()),
    };
    let fx = app(
        |_gate| {
            vec![builtin(
                manifest("needs-gh", &command("gh")),
                Arc::new(Fixture),
            )]
        },
        StaticSecrets(Default::default()),
        ManagerConfig {
            commands: CommandFinder::new(vec![dir.path().to_path_buf()]).with_override("gh", over),
            ..ManagerConfig::default()
        },
    )
    .await;
    let (status, body) = fx.post("/v1/plugins/needs-gh/commands/gh/install").await;
    assert_error(status, &body, StatusCode::CONFLICT, "command_overridden");
    assert_eq!(
        body["message"],
        "this daemon was started with --gh-bin, so it runs that file; an install would not change what runs"
    );
    assert!(!body.to_string().contains("/path/to/gh"), "{body}");
    assert_eq!(mise_log(dir.path(), "gh"), "", "mise never ran");
}

#[tokio::test]
async fn a_second_install_waits_for_the_first_to_end() {
    let dir = TempDir::new().unwrap();
    fake_mise(dir.path());
    let fx = command_app(dir.path()).await;
    let uri = "/v1/plugins/waiting/commands/slow/install";
    let first = tokio::spawn(router(fx.state.clone()).oneshot(install_request(uri)));
    file_appears(dir.path().join("started-slow")).await;

    // The same command, and any other: one install at a time.
    for other in [uri, "/v1/plugins/needs-gh/commands/gh/install"] {
        let (status, body) = fx.post(other).await;
        assert_error(status, &body, StatusCode::CONFLICT, "install_in_progress");
    }
    assert_eq!(mise_log(dir.path(), "gh"), "", "a second mise ran");

    std::fs::write(dir.path().join("go"), "").unwrap();
    let response = first.await.unwrap().unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    // Released: the next one runs.
    let (status, body) = fx.post(uri).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(mise_log(dir.path(), "slow").lines().count(), 6);
}

#[tokio::test]
async fn a_client_that_drops_an_install_request_does_not_cancel_it() {
    use futures::FutureExt;

    let dir = TempDir::new().unwrap();
    fake_mise(dir.path());
    let fx = command_app(dir.path()).await;
    let pending = router(fx.state.clone())
        .oneshot(install_request("/v1/plugins/needs-gh/commands/gh/install"));
    let _ = pending.now_or_never();

    fx.until("needs-gh", "six items after a dropped install", |p| {
        item_count(p) == 6
    })
    .await;
    assert_eq!(mise_log(dir.path(), "gh"), "use\n--global\ngh\n");
}

/// Waits until no process has the id `pid`: it has ended and been reaped.
async fn reaped(pid: i32) {
    use rustix::process::{test_kill_process, Pid};

    let pid = Pid::from_raw(pid).expect("a process id");
    let deadline = Instant::now() + PATIENCE;
    while test_kill_process(pid).is_ok() {
        assert!(Instant::now() < deadline, "process {pid:?} never ended");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

// A list whose caller gives up, as the app does after 3 s while it connects,
// still ends the version checks it started and keeps their answer. Not a
// clock: the command waits (up to 5 s) until the test releases it, and says
// no version when it was not released, which is another state. The bound
// stays well under the 10 s command timeout, which would end the check for
// another reason.
#[tokio::test]
async fn a_plugin_list_whose_caller_gives_up_keeps_its_answer() {
    use std::os::unix::fs::PermissionsExt;

    let (bin, marks) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    let m = marks.path().display();
    // Notes its process id, waits for `release`, marks its end, then says a
    // version older than the manifest's minimum.
    let held = bin.path().join("held-cli");
    std::fs::write(
        &held,
        format!(
            "#!/bin/sh\n\
             echo $$ >> '{m}/runs'\n\
             i=0\n\
             while [ ! -f '{m}/release' ] && [ \"$i\" -lt 50 ]; do sleep 0.1; i=$((i+1)); done\n\
             : > '{m}/ended'\n\
             if [ \"$i\" -lt 50 ]; then echo 0.9.0; fi\n"
        ),
    )
    .unwrap();
    std::fs::set_permissions(&held, std::fs::Permissions::from_mode(0o755)).unwrap();
    let manifest = Manifest::parse(
        "id = \"held\"\nname = \"Test held\"\nversion = \"1.0.0\"\ncontract = 1\n\
         host = \"in-process\"\n\
         [[commands]]\nname = \"held-cli\"\nlabel = \"Held CLI\"\nmin_version = \"1.0.0\"\n",
    )
    .unwrap();
    let fx = app(
        |_gate| vec![builtin(manifest, Arc::new(Fixture))],
        StaticSecrets(Default::default()),
        ManagerConfig {
            commands: CommandFinder::new(vec![bin.path().to_path_buf()]),
            ..ManagerConfig::default()
        },
    )
    .await;
    let list = Request::builder()
        .uri("/v1/plugins")
        .header(header::HOST, "127.0.0.1")
        .header(header::AUTHORIZATION, format!("Bearer {TOKEN}"))
        .body(Body::empty())
        .unwrap();
    let first = tokio::spawn(router(fx.state.clone()).oneshot(list));
    file_appears(marks.path().join("runs")).await;
    // What hyper does to a handler whose client went away.
    first.abort();
    assert!(
        first.await.unwrap_err().is_cancelled(),
        "the list ended first"
    );
    std::fs::write(marks.path().join("release"), "").unwrap();
    // Never there when the check was ended with its request.
    file_appears(marks.path().join("ended")).await;
    // The task that keeps the answer reaps the command and keeps the answer
    // in the same poll, and one thread runs this test: once the command is
    // reaped, its answer is kept. A list sent sooner would start a check of
    // its own.
    let runs = std::fs::read_to_string(marks.path().join("runs")).unwrap();
    reaped(runs.trim().parse().unwrap()).await;

    let listed = get(&fx, "/v1/plugins").await;
    assert_eq!(listed[0]["id"], "held", "{listed}");
    assert_eq!(listed[0]["state"]["kind"], "needs_setup", "{listed}");
    assert_eq!(
        listed[0]["state"]["commands"][0]["reason"], "older than the required version 1.0.0",
        "{listed}"
    );
    assert_eq!(
        std::fs::read_to_string(marks.path().join("runs")).unwrap(),
        runs,
        "the command ran once"
    );
    assert_eq!(runs.lines().count(), 1, "{runs}");
}

// --------------------------------------------------- mise when it is missing
//
// The manager's installer is a loopback one ([`mise_app`]): it downloads
// from the test's own stand-in into the test's temporary home.

/// Waits until the stand-in saw `n` requests.
async fn requests_reach(requests: &AtomicUsize, n: usize) {
    let deadline = Instant::now() + PATIENCE;
    while requests.load(std::sync::atomic::Ordering::SeqCst) < n {
        assert!(Instant::now() < deadline, "the stand-in saw no request");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

#[tokio::test]
async fn without_mise_an_install_installs_it_first() {
    let (dir, home) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    let bytes = served_mise(dir.path());
    let (port, requests) = mise_host(MiseReply::File(bytes.clone())).await;
    let fx = mise_app(dir.path(), port, &bytes, home.path()).await;

    let (status, body) = fx.post("/v1/plugins/needs-gh/commands/gh/install").await;

    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["plugin"]["state"], json!({"kind": "ready"}), "{body}");
    assert_eq!(
        body["installed"],
        json!([
        {"name": "mise", "version": "2026.11.9", "place": "~/.local/bin/mise"},
        {"name": "Command gh", "spec": "gh"}])
    );
    assert_eq!(mise_log(dir.path(), "gh"), "use\n--global\ngh\n");
    assert_eq!(requests.load(std::sync::atomic::Ordering::SeqCst), 1);
    assert!(home.path().join(".local/bin/mise").is_file());
}

#[tokio::test]
async fn a_mise_that_cannot_be_installed_answers_mise_install_failed() {
    for (reply, message) in [
        (
            MiseReply::Status(404),
            "mise 2026.11.9 could not be downloaded (HTTP status 404); nothing was installed",
        ),
        (
            MiseReply::File(b"#!/bin/sh\necho other\n".to_vec()),
            "the mise 2026.11.9 that was downloaded is not the file mise published (its SHA-256 differs), so it was deleted; nothing was installed",
        ),
    ] {
        let (dir, home) = (TempDir::new().unwrap(), TempDir::new().unwrap());
        let bytes = served_mise(dir.path());
        let (port, _) = mise_host(reply).await;
        let fx = mise_app(dir.path(), port, &bytes, home.path()).await;

        let (status, body) = fx.post("/v1/plugins/needs-gh/commands/gh/install").await;

        assert_error(status, &body, StatusCode::BAD_GATEWAY, "mise_install_failed");
        assert_eq!(body["message"], message);
        assert!(!home.path().join(".local/bin/mise").exists());
        assert_eq!(mise_log(dir.path(), "gh"), "", "nothing ran");
    }
}

#[tokio::test]
async fn a_failure_after_mise_was_installed_says_that_mise_stays() {
    let (dir, home) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    let bytes = served_mise(dir.path());
    let (port, _) = mise_host(MiseReply::File(bytes.clone())).await;
    let fx = mise_app(dir.path(), port, &bytes, home.path()).await;

    // The served mise exits 3 for `fail`.
    let (status, body) = fx.post("/v1/plugins/failing/commands/fail/install").await;

    assert_error(status, &body, StatusCode::BAD_GATEWAY, "install_failed");
    assert_eq!(
        body["message"],
        "mise failed with exit status 3. Installed before it failed: mise 2026.11.9."
    );
    assert!(home.path().join(".local/bin/mise").is_file());
}

#[tokio::test]
async fn a_second_install_is_refused_while_mise_downloads() {
    let (dir, home) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    let bytes = served_mise(dir.path());
    let (release, held) = tokio::sync::watch::channel(false);
    let (port, requests) = mise_host(MiseReply::Stall(held)).await;
    let fx = mise_app(dir.path(), port, &bytes, home.path()).await;
    assert!(!fx.state.plugins.installing(), "nothing installs yet");

    let first = tokio::spawn(
        router(fx.state.clone())
            .oneshot(install_request("/v1/plugins/needs-gh/commands/gh/install")),
    );
    requests_reach(&requests, 1).await;

    assert!(
        fx.state.plugins.installing(),
        "an install runs: the idle monitor counts it"
    );
    let (status, body) = fx.post("/v1/plugins/failing/commands/fail/install").await;
    assert_error(status, &body, StatusCode::CONFLICT, "install_in_progress");
    assert_eq!(mise_log(dir.path(), "fail"), "", "a second mise ran");

    // The stand-in closes the connection: the install ends, and with it the
    // activity the idle monitor counts.
    release.send(true).unwrap();
    let response = first.await.unwrap().unwrap();
    assert_eq!(response.status(), StatusCode::BAD_GATEWAY);
    assert!(!fx.state.plugins.installing(), "the install ended");
}

#[tokio::test]
async fn listing_checking_and_syncing_download_nothing_and_write_nothing() {
    let (dir, home) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    let bytes = served_mise(dir.path());
    let (port, requests) = mise_host(MiseReply::File(bytes.clone())).await;
    let fx = mise_app(dir.path(), port, &bytes, home.path()).await;

    let (status, body) = fx.get("/v1/plugins").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, body) = fx.get("/v1/plugins/needs-gh").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let _ = fx.post("/v1/plugins/needs-gh/resources/items/sync").await;
    let (status, body) = fx.post("/v1/plugins/needs-gh/enable").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let _ = fx.post("/v1/plugins/needs-gh/resources/items/sync").await;
    fx.until("needs-gh", "needs setup", |p| {
        p["state"]["kind"] == "needs_setup"
    })
    .await;
    let state = fx.state.plugins.command_state("needs-gh", "gh").await;
    assert!(state.is_ok(), "{state:?}");

    assert_eq!(requests.load(std::sync::atomic::Ordering::SeqCst), 0);
    assert!(!home.path().join(".local").exists());
}

#[tokio::test]
async fn a_node_install_that_fails_answers_install_failed_naming_the_program() {
    use std::os::unix::fs::PermissionsExt;

    // No node in the search path; a mise that logs its arguments and exits
    // 4 for node@lts.
    let dir = TempDir::new().unwrap();
    let mise = dir.path().join("mise");
    std::fs::write(
        &mise,
        format!(
            "#!/bin/sh\n\
             for a in \"$@\"; do echo \"$a\" >> '{}/mise.log'; done\n\
             case \"$3\" in node@lts) exit 4 ;; esac\n",
            dir.path().display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&mise, std::fs::Permissions::from_mode(0o755)).unwrap();
    let npm = "[[commands]]\nname = \"example-cli\"\nlabel = \"Example CLI\"\n\
               install = { mise = \"npm:example-cli\" }\n";
    let fx = app(
        |_gate| vec![builtin(manifest("needs-npm", npm), Arc::new(Fixture))],
        StaticSecrets(Default::default()),
        ManagerConfig {
            commands: CommandFinder::new(vec![dir.path().to_path_buf()]),
            ..ManagerConfig::default()
        },
    )
    .await;

    let (status, body) = fx
        .post("/v1/plugins/needs-npm/commands/example-cli/install")
        .await;

    assert_error(status, &body, StatusCode::BAD_GATEWAY, "install_failed");
    assert_eq!(
        body["message"],
        "mise could not install Node.js (exit status 4), so Example CLI was not installed"
    );
    assert_eq!(
        std::fs::read_to_string(dir.path().join("mise.log")).unwrap(),
        "use\n--global\nnode@lts\n",
        "never the program's spec"
    );
    assert!(!fx.state.plugins.installing(), "the install ended");
}

// ------------------------------------------- what a POST would install, said by a GET

#[tokio::test]
async fn get_of_the_install_route_says_what_a_post_would_install() {
    // No mise in `dir`; the installer's table has this machine's release.
    let (dir, home) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    let bytes = served_mise(dir.path());
    let (port, requests) = mise_host(MiseReply::File(bytes.clone())).await;
    let fx = mise_app(dir.path(), port, &bytes, home.path()).await;

    let (status, body) = fx.get("/v1/plugins/needs-gh/commands/gh/install").await;

    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        body,
        json!({"will_install": [
            {"name": "mise", "version": "2026.11.9", "place": "~/.local/bin/mise"},
            {"name": "Command gh", "spec": "gh"}]})
    );
    assert_eq!(requests.load(std::sync::atomic::Ordering::SeqCst), 0);
    assert!(!home.path().join(".local").exists());
    assert_eq!(mise_log(dir.path(), "gh"), "");
    assert!(!fx.state.plugins.installing(), "no install began");
    let get = |id: &str, command: &str| format!("/v1/plugins/{id}/commands/{command}/install");
    for (uri, want, code) in [
        (get("hinted", "jq"), StatusCode::BAD_REQUEST, "no_installer"),
        (get("third", "gh"), StatusCode::FORBIDDEN, "not_allowed"),
        (get("nope", "gh"), StatusCode::NOT_FOUND, "plugin_not_found"),
        (
            get("needs-gh", "jq"),
            StatusCode::NOT_FOUND,
            "command_not_found",
        ),
    ] {
        let (status, body) = fx.get(&uri).await;
        assert_error(status, &body, want, code);
    }
    assert_eq!(requests.load(std::sync::atomic::Ordering::SeqCst), 0);
}

#[tokio::test]
async fn get_of_the_install_route_refuses_an_override_and_a_machine_without_mise() {
    // The default installer, MiseInstaller::none(), and no mise in `dir`.
    let dir = TempDir::new().unwrap();
    let fx = command_app(dir.path()).await;
    let (status, body) = fx.get("/v1/plugins/needs-gh/commands/gh/install").await;
    assert_error(status, &body, StatusCode::CONFLICT, "mise_missing");
    assert_eq!(body["message"], format!("mise is not installed, and SmithAgents has no mise for this kind of machine ({} {}); install it from https://mise.jdx.dev, then try again", std::env::consts::OS, std::env::consts::ARCH));

    // A flag gives the command's file.
    fake_mise(dir.path());
    let over = CommandOverride {
        flag: "--gh-bin".into(),
        to: OverrideTo::Path("/path/to/gh".into()),
    };
    let fx = app(
        |_gate| {
            vec![builtin(
                manifest("needs-gh", &command("gh")),
                Arc::new(Fixture),
            )]
        },
        StaticSecrets(Default::default()),
        ManagerConfig {
            commands: CommandFinder::new(vec![dir.path().to_path_buf()]).with_override("gh", over),
            ..ManagerConfig::default()
        },
    )
    .await;
    let (status, body) = fx.get("/v1/plugins/needs-gh/commands/gh/install").await;
    assert_error(status, &body, StatusCode::CONFLICT, "command_overridden");
    assert_eq!(
        body["message"],
        "this daemon was started with --gh-bin, so it runs that file; an install would not change what runs"
    );
    assert!(!body.to_string().contains("/path/to/gh"), "{body}");
    assert_eq!(mise_log(dir.path(), "gh"), "", "mise never ran");
}

#[tokio::test]
async fn get_of_the_install_route_refuses_as_the_post_would_without_a_home_folder() {
    // No mise in `dir`; the installer's home is not there.
    let (dir, place) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    let bytes = served_mise(dir.path());
    let (port, requests) = mise_host(MiseReply::File(bytes.clone())).await;
    let fx = mise_app(dir.path(), port, &bytes, &place.path().join("home")).await;

    for method in [Method::GET, Method::POST] {
        let (status, body) = fx
            .call(
                method.clone(),
                "/v1/plugins/needs-gh/commands/gh/install",
                None,
            )
            .await;
        assert_error(
            status,
            &body,
            StatusCode::BAD_GATEWAY,
            "mise_install_failed",
        );
        assert_eq!(
            body["message"],
            "mise could not be written to ~/.local/bin (the daemon has no home folder); nothing was installed",
            "{method}"
        );
    }
    assert_eq!(requests.load(std::sync::atomic::Ordering::SeqCst), 0);
    assert!(!place.path().join("home").exists());
}

/// `dir` and every name under it, each with its kind, its mode and a link's
/// target (links not followed; a folder that cannot be read is not looked
/// into): what a GET must leave as it was. A test's own folder only.
fn listing(dir: &Path) -> Vec<String> {
    use std::os::unix::fs::PermissionsExt;
    let mut names = vec![PathBuf::new()];
    let mut folders = vec![dir.to_path_buf()];
    while let Some(folder) = folders.pop() {
        let Ok(entries) = std::fs::read_dir(&folder) else {
            continue;
        };
        for entry in entries {
            let path = entry.unwrap().path();
            if std::fs::symlink_metadata(&path).unwrap().is_dir() {
                folders.push(path.clone());
            }
            names.push(path.strip_prefix(dir).unwrap().to_path_buf());
        }
    }
    names.sort();
    names
        .into_iter()
        .map(|name| {
            let path = dir.join(&name);
            let meta = std::fs::symlink_metadata(&path).unwrap();
            format!(
                "{} {:?} {:o} {:?}",
                name.display(),
                meta.file_type(),
                meta.permissions().mode(),
                std::fs::read_link(&path).ok()
            )
        })
        .collect()
}

// Where mise would be installed but could not be written, the GET answers
// the POST's own refusal (502 `mise_install_failed`, the same sentence)
// before anything asks the network, and leaves the home as it was: its
// listing and modes.
#[tokio::test]
async fn get_of_the_install_route_refuses_as_the_post_does_where_mise_cannot_be_written() {
    use std::os::unix::fs::{symlink, PermissionsExt};

    let mode = |path: &Path, mode: u32| {
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap()
    };
    let bin = |home: &Path| {
        let bin = home.join(".local/bin");
        std::fs::create_dir_all(&bin).unwrap();
        bin
    };
    let sentence = |reason: &str| {
        format!("mise could not be written to ~/.local/bin ({reason}); nothing was installed")
    };
    let not_ours = "a file named mise is there that the daemon does not run";
    type Setup = Box<dyn Fn(&Path)>;
    let cases: Vec<(&str, Setup, String)> = vec![
        (
            "a file named mise",
            Box::new(move |home: &Path| {
                std::fs::write(bin(home).join("mise"), "#!/bin/sh\n").unwrap()
            }),
            sentence(not_ours),
        ),
        (
            "a dangling link named mise",
            Box::new(move |home: &Path| {
                symlink("/path/to/nothing", bin(home).join("mise")).unwrap()
            }),
            sentence(not_ours),
        ),
        (
            "a folder named mise",
            Box::new(move |home: &Path| std::fs::create_dir(bin(home).join("mise")).unwrap()),
            sentence(not_ours),
        ),
        (
            "a home others can write",
            Box::new(move |home: &Path| mode(home, 0o777)),
            sentence("other users can write the home folder"),
        ),
        (
            "a ~/.local others can write",
            Box::new(move |home: &Path| {
                bin(home);
                mode(&home.join(".local"), 0o777)
            }),
            sentence("other users can write ~/.local"),
        ),
        (
            "a ~/.local/bin others can write",
            Box::new(move |home: &Path| mode(&bin(home), 0o777)),
            sentence("other users can write ~/.local/bin"),
        ),
        (
            "a ~/.local that is a file",
            Box::new(|home: &Path| std::fs::write(home.join(".local"), "").unwrap()),
            sentence("a file system error"),
        ),
        (
            "a ~/.local no one can search",
            Box::new(move |home: &Path| {
                bin(home);
                mode(&home.join(".local"), 0o000)
            }),
            sentence("permission denied"),
        ),
        (
            "a home no one can write, with no ~/.local",
            Box::new(move |home: &Path| mode(home, 0o500)),
            sentence("permission denied"),
        ),
        (
            "a ~/.local/bin no one can write",
            Box::new(move |home: &Path| mode(&bin(home), 0o555)),
            sentence("permission denied"),
        ),
    ];
    // Root may search and write any folder: these refusals cannot be made.
    let needs_rights = [
        "a ~/.local no one can search",
        "a home no one can write, with no ~/.local",
        "a ~/.local/bin no one can write",
    ];
    for (what, setup, message) in cases {
        if needs_rights.contains(&what) && rustix::process::geteuid().is_root() {
            eprintln!("skipped, the tests run as root: {what}");
            continue;
        }
        let (dir, home) = (TempDir::new().unwrap(), TempDir::new().unwrap());
        let bytes = served_mise(dir.path());
        let (port, requests) = mise_host(MiseReply::File(bytes.clone())).await;
        let fx = mise_app(dir.path(), port, &bytes, home.path()).await;
        setup(home.path());
        let before = listing(home.path());

        let get = fx.get("/v1/plugins/needs-gh/commands/gh/install").await;
        let after = listing(home.path());
        let post = fx.post("/v1/plugins/needs-gh/commands/gh/install").await;
        // Before any assertion, so that a failing one leaves nothing behind.
        mode(home.path(), 0o700);
        let local = home.path().join(".local");
        for folder in [local.clone(), local.join("bin")] {
            if std::fs::symlink_metadata(&folder).is_ok_and(|meta| meta.is_dir()) {
                mode(&folder, 0o755);
            }
        }

        assert_eq!(after, before, "{what}: the GET changed the home");
        assert_error(
            get.0,
            &get.1,
            StatusCode::BAD_GATEWAY,
            "mise_install_failed",
        );
        assert_eq!(get.1["message"], message, "{what}");
        assert_eq!(get, post, "{what}: the GET and the POST differ");
        assert_eq!(
            requests.load(std::sync::atomic::Ordering::SeqCst),
            0,
            "{what}: the network was asked"
        );
        assert_eq!(mise_log(dir.path(), "gh"), "", "{what}: mise ran");
    }
}

// The daemon's switch: a finder that never looks mise up, and no installer.
// The plan answers what the POST answers, before `node` (usually a mise shim)
// is looked up: a stand-in `node` in the folders is never run.
#[tokio::test]
async fn get_of_the_install_route_under_the_switch_runs_no_node() {
    use std::os::unix::fs::PermissionsExt;

    let dir = TempDir::new().unwrap();
    fake_mise(dir.path());
    let node = dir.path().join("node");
    std::fs::write(
        &node,
        format!(
            "#!/bin/sh\necho ran >> '{}/node.log'\necho v16.20.0\n",
            dir.path().display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&node, std::fs::Permissions::from_mode(0o755)).unwrap();
    let npm = "[[commands]]\nname = \"example-cli\"\nlabel = \"Example CLI\"\n\
               install = { mise = \"npm:example-cli\" }\n";
    let fx = app(
        |_gate| vec![builtin(manifest("needs-npm", npm), Arc::new(Fixture))],
        StaticSecrets(Default::default()),
        ManagerConfig {
            commands: CommandFinder::new(vec![dir.path().to_path_buf()]).never_looked_up("mise"),
            ..ManagerConfig::default()
        },
    )
    .await;

    for method in [Method::GET, Method::POST] {
        let (status, body) = fx
            .call(
                method.clone(),
                "/v1/plugins/needs-npm/commands/example-cli/install",
                None,
            )
            .await;
        assert_error(status, &body, StatusCode::CONFLICT, "mise_missing");
        assert_eq!(
            body["message"],
            smithagents_server::plugins::MISE_TAKEN_AWAY,
            "{method}"
        );
    }
    assert!(!dir.path().join("node.log").exists(), "node ran");
    assert_eq!(mise_log(dir.path(), "npm:example-cli"), "", "mise ran");
    assert_eq!(mise_log(dir.path(), "node@lts"), "", "mise ran");
}

// Detached, as the other routes that run checks: a GET whose caller gives up
// during `node --version` still runs it to its own 10-second bound, where its
// whole process group is killed, so a `node` that is a wrapper script leaves
// no child behind. Not detached, the caller's drop would kill the script
// alone, and its child would live on (here for 45 s, past the wait). The
// test waits out the bound: about 10 s.
#[tokio::test]
async fn a_get_whose_caller_gives_up_still_ends_what_node_started() {
    use std::os::unix::fs::PermissionsExt;

    let (dir, marks) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    fake_mise(dir.path());
    // Starts a child, notes its process id, and waits for it.
    let node = dir.path().join("node");
    std::fs::write(
        &node,
        format!(
            "#!/bin/sh\nsleep 45 &\necho $! > '{}/child'\nwait\n",
            marks.path().display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&node, std::fs::Permissions::from_mode(0o755)).unwrap();
    let npm = "[[commands]]\nname = \"example-cli\"\nlabel = \"Example CLI\"\n\
               install = { mise = \"npm:example-cli\" }\n";
    let fx = app(
        |_gate| vec![builtin(manifest("needs-npm", npm), Arc::new(Fixture))],
        StaticSecrets(Default::default()),
        ManagerConfig {
            commands: CommandFinder::new(vec![dir.path().to_path_buf()]),
            ..ManagerConfig::default()
        },
    )
    .await;
    let plan = Request::builder()
        .uri("/v1/plugins/needs-npm/commands/example-cli/install")
        .header(header::HOST, "127.0.0.1")
        .header(header::AUTHORIZATION, format!("Bearer {TOKEN}"))
        .body(Body::empty())
        .unwrap();
    let first = tokio::spawn(router(fx.state.clone()).oneshot(plan));
    let noted = marks.path().join("child");
    let deadline = Instant::now() + PATIENCE;
    let child: i32 = loop {
        let text = std::fs::read_to_string(&noted).unwrap_or_default();
        if let Some(pid) = text.strip_suffix('\n').and_then(|pid| pid.parse().ok()) {
            break pid;
        }
        assert!(Instant::now() < deadline, "node never started its child");
        tokio::time::sleep(Duration::from_millis(10)).await;
    };

    // What hyper does to a handler whose client went away.
    first.abort();
    assert!(
        first.await.unwrap_err().is_cancelled(),
        "the GET ended first"
    );

    // The run reaches its bound and kills its group: the child with it.
    reaped(child).await;
}

// The plan takes no install lock: while an install runs, it answers what the
// lookups see then.
#[tokio::test]
async fn get_of_the_install_route_answers_while_an_install_runs() {
    let dir = TempDir::new().unwrap();
    fake_mise(dir.path());
    let fx = command_app(dir.path()).await;
    let uri = "/v1/plugins/waiting/commands/slow/install";
    let first = tokio::spawn(router(fx.state.clone()).oneshot(install_request(uri)));
    file_appears(dir.path().join("started-slow")).await;
    assert!(fx.state.plugins.installing());

    let (status, body) = fx.get("/v1/plugins/needs-gh/commands/gh/install").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        body,
        json!({"will_install": [{"name": "Command gh", "spec": "gh"}]})
    );
    assert_eq!(mise_log(dir.path(), "gh"), "", "mise ran for gh");

    std::fs::write(dir.path().join("go"), "").unwrap();
    let response = first.await.unwrap().unwrap();
    assert_eq!(response.status(), StatusCode::OK);
}

// Each item's name is cleaned as a label is.
#[tokio::test]
async fn the_plan_s_names_are_cleaned_as_labels_are() {
    let dir = TempDir::new().unwrap();
    fake_mise(dir.path());
    let spaced = "[[commands]]\nname = \"example-cli\"\nlabel = \"  Example   CLI  \"\n\
                  install = { mise = \"example-cli\" }\n";
    let fx = app(
        |_gate| vec![builtin(manifest("spaced", spaced), Arc::new(Fixture))],
        StaticSecrets(Default::default()),
        ManagerConfig {
            commands: CommandFinder::new(vec![dir.path().to_path_buf()]),
            ..ManagerConfig::default()
        },
    )
    .await;
    let (status, body) = fx
        .get("/v1/plugins/spaced/commands/example-cli/install")
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        body,
        json!({"will_install": [{"name": "Example CLI", "spec": "example-cli"}]})
    );
}

// ------------------------------------------------------ what a plugin declares
//
// The plugin is the typed test fixture, built in, so it is enabled at once and
// syncs: its four issues, the branches `r1@main` (under `r1`) and `r2@main`
// (under `r2`), and the repositories `r1` and `r2`. Its own icon file is
// handed over as discovery hands over one that passed its check.

/// Plain shapes: icon files that pass the daemon's check.
const PLAIN_SVG: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path d="M4 4h16v16H4z"/></svg>"#;
const ROUND_SVG: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><circle cx="12" cy="12" r="8"/></svg>"#;

fn typed_manifest() -> Manifest {
    Manifest::parse(include_str!(
        "../../plugin-protocol/tests/fixtures/typed.toml"
    ))
    .unwrap()
}

/// An icon file that loaded: `tool`'s, or with `None` the plugin's own.
fn loaded_icon(tool: Option<&str>, svg: &str) -> LoadedIcon {
    LoadedIcon {
        tool: tool.map(str::to_owned),
        bytes: svg.as_bytes().into(),
        version: icon_version(svg.as_bytes()),
    }
}

fn record(id: &str, fields: Value) -> Item {
    Item::new(id, format!("Record {id}")).with_fields(fields)
}

/// The typed fixture's records, each resource on one complete page.
struct Typed;

impl Plugin for Typed {
    fn sync(&self, _: &dyn HostApi, req: SyncRequest) -> Result<SyncPage, PluginError> {
        let upserts = match req.resource.as_str() {
            "repository" => vec![record("r1", json!({})), record("r2", json!({}))],
            "branch" => vec![
                record("r1@main", json!({"repository": "r1"})),
                record("r2@main", json!({"repository": "r2"})),
            ],
            "issue" => vec![
                record(
                    "a",
                    json!({"status": "open", "labels": ["bug"], "private": true, "comments": 0,
                           "summary": "Crash on save", "created_at": "2026-01-10T00:00:00Z",
                           "repository": "r1"}),
                ),
                record(
                    "b",
                    json!({"status": "closed", "labels": ["ui", "bug"], "private": false,
                           "comments": 5, "summary": "typo",
                           "created_at": "2026-03-10T00:00:00Z", "repository": "r2"}),
                ),
                record(
                    "c",
                    json!({"status": "triaged-by-robot", "labels": [], "private": false,
                           "comments": 12, "summary": "crash at start",
                           "created_at": "2026-03-10T00:00:00Z", "repository": "r2"}),
                ),
                record(
                    "d",
                    json!({"status": "open", "labels": ["ui"], "repository": "r1"}),
                ),
            ],
            _ => vec![],
        };
        Ok(SyncPage::new(upserts)
            .with_done(true)
            .with_snapshot_complete(true))
    }
}

/// The typed fixture plugin, with its own icon loaded, every record synced.
async fn typed_fixture() -> Fx {
    let plugin = LoadedPlugin {
        icons: vec![loaded_icon(None, PLAIN_SVG)],
        ..builtin(typed_manifest(), Arc::new(Typed))
    };
    let mut fx = app(
        move |_gate| vec![plugin],
        StaticSecrets(Default::default()),
        ManagerConfig::default(),
    )
    .await;
    fx.icon_version = icon_version(PLAIN_SVG.as_bytes());
    fx.until("typed", "every record", |p| {
        [("repository", 2), ("branch", 2), ("issue", 4)]
            .into_iter()
            .all(|(kind, n)| resource(p, kind)["item_count"] == n)
    })
    .await;
    fx
}

/// A manifest named `name` with one resource, `items`; `extra` goes before
/// the tables and `tables` after it (its fields, tools).
fn with_tools(id: &str, name: &str, extra: &str, tables: &str) -> Manifest {
    Manifest::parse(&format!(
        "id = \"{id}\"\nname = \"{name}\"\nversion = \"1.0.0\"\ncontract = 1\n\
         host = \"in-process\"\n{extra}\n\
         [[resources]]\nkind = \"items\"\nlabel = \"Items\"\ninterval_secs = 3600\n\n{tables}"
    ))
    .unwrap()
}

/// A tool `id` on `items`; `extra` is more of its lines.
fn tool_decl(id: &str, extra: &str) -> String {
    format!("[[tools]]\nid = \"{id}\"\nlabel = \"Tool {id}\"\nresource = \"items\"\n{extra}\n")
}

#[tokio::test]
async fn a_plugins_status_carries_what_it_declares() {
    let fx = typed_fixture().await;
    let body = get(&fx, "/v1/plugins/typed").await;
    assert_eq!(
        body["icon"],
        json!({"kind": "file", "version": fx.icon_version})
    );
    assert_eq!(body["tools"][0]["id"], "typed:issues");
    assert_eq!(
        body["tools"][0]["view"]["sort"],
        json!({"by": "updated_at", "dir": "desc"})
    );
    assert_eq!(
        body["tools"][1]["icon"],
        json!({"kind": "name", "name": "git-branch"})
    );
    assert_eq!(body["tools"][1]["id"], "typed:branches");
    // The default view of a resource.
    assert_eq!(body["tools"][1]["view"]["id"], "branch");
    assert_eq!(
        body["tools"][0]["icon"],
        json!({"kind": "file", "version": fx.icon_version}),
        "the plugin's own"
    );
    let issue = resource(&body, "issue");
    assert_eq!(issue["shape"], "ticket");
    assert_eq!(
        issue["fields"][0],
        json!({"key": "status", "label": "Status", "type": "enum", "role": "status",
        "sortable": false, "filterable": true, "to": null, "parent": false,
        "values": [{"value": "open", "label": "Open", "tone": "ok", "category": "todo"},
                   {"value": "closed", "label": "Closed", "tone": null, "category": "done"}]})
    );
    assert!(body["not_honoured"]
        .as_array()
        .unwrap()
        .iter()
        .any(|n| n.as_str().unwrap().contains("mood")));

    // The rest of a tool, and the whole of a declared and of a default view.
    let issues = &body["tools"][0];
    assert_eq!(
        (
            &issues["plugin_id"],
            &issues["tool_id"],
            &issues["label"],
            &issues["placement"],
            &issues["state"],
        ),
        (
            &json!("typed"),
            &json!("issues"),
            &json!("Issues"),
            &json!("bottom"),
            &json!({"kind": "ready"}),
        )
    );
    let declared = json!({"id": "issues", "resource": "issue",
        "columns": ["title", "status", "labels", "comments", "updated_at"],
        "sort": {"by": "updated_at", "dir": "desc"}, "filters": ["status", "labels"],
        "where": null, "children": null});
    assert_eq!(issues["view"], declared);
    assert_eq!(
        body["tools"][1]["view"],
        json!({"id": "branch", "resource": "branch",
            "columns": ["title", "repository", "updated_at"],
            "sort": {"by": "updated_at", "dir": "desc"}, "filters": ["repository"],
            "where": null, "children": null})
    );
    // `views` holds the declared views only.
    assert_eq!(body["views"], json!([declared]));

    // A parent ref, implied filterable; an unknown role is not shown as one.
    assert_eq!(
        resource(&body, "branch")["fields"][0],
        json!({"key": "repository", "label": "Repository", "type": "ref", "role": null,
            "sortable": false, "filterable": true, "values": [], "to": "repository",
            "parent": true})
    );
    let plain = issue["fields"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["key"] == "plain")
        .unwrap();
    assert_eq!(plain["role"], Value::Null, "{plain}");
    assert_eq!(resource(&body, "repository")["shape"], Value::Null);
    assert_eq!(resource(&body, "repository")["fields"], json!([]));

    // The list carries the same.
    let listed = get(&fx, "/v1/plugins").await;
    assert_eq!(listed[0]["tools"], body["tools"]);
}

#[tokio::test]
async fn tools_lists_enabled_plugins_in_rail_order() {
    let fx = app(
        |_gate| {
            vec![
                builtin(
                    with_tools(
                        "zeta",
                        "Zeta",
                        "",
                        &(tool_decl("first", "") + &tool_decl("second", "placement = \"right\"")),
                    ),
                    Arc::new(Fixture),
                ),
                builtin(
                    with_tools("alpha", "alpha", "", &tool_decl("one", "")),
                    Arc::new(Fixture),
                ),
                // Its id sorts first and its name in the middle: the rail
                // goes by name.
                builtin(
                    with_tools("aardvark", "Middle", "", &tool_decl("only", "")),
                    Arc::new(Fixture),
                ),
                // Installed, so disabled.
                loaded(
                    with_tools("third", "Third", "", &tool_decl("hidden", "")),
                    Arc::new(Fixture),
                ),
            ]
        },
        StaticSecrets(Default::default()),
        ManagerConfig::default(),
    )
    .await;
    let ids = |tools: &Value| -> Vec<String> {
        tools
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["id"].as_str().unwrap().to_string())
            .collect()
    };
    let tools = get(&fx, "/v1/tools").await;
    assert_eq!(
        ids(&tools),
        ["alpha:one", "aardvark:only", "zeta:first", "zeta:second"]
    );
    assert_eq!(tool(&tools, "second")["placement"], "right");
    assert_eq!(tool(&tools, "second")["plugin_id"], "zeta");

    // Enabled, the third plugin's tool takes its place; each tool carries its
    // plugin's state.
    fx.post("/v1/plugins/third/enable").await;
    let tools = get(&fx, "/v1/tools").await;
    assert_eq!(
        ids(&tools),
        [
            "alpha:one",
            "aardvark:only",
            "third:hidden",
            "zeta:first",
            "zeta:second"
        ]
    );
    let third = get(&fx, "/v1/plugins/third").await;
    assert_eq!(tool(&tools, "hidden")["state"], third["state"]);
}

#[tokio::test]
async fn a_tool_without_an_icon_takes_the_plugins_and_a_refused_file_falls_back() {
    // Review Focus 5.
    const REFUSED: &str = "icon for b: it holds a script or an event handler";
    let iconic = LoadedPlugin {
        icons: vec![
            loaded_icon(None, PLAIN_SVG),
            loaded_icon(Some("c"), ROUND_SVG),
        ],
        notes: vec![REFUSED.into()],
        ..builtin(
            with_tools(
                "iconic",
                "Iconic",
                "icon = { file = \"icons/plugin.svg\" }",
                &(tool_decl("a", "")
                    + &tool_decl("b", "icon = { file = \"icons/b.svg\" }")
                    + &tool_decl("c", "icon = { file = \"icons/c.svg\" }")),
            ),
            Arc::new(Fixture),
        )
    };
    // Its own icon file was refused: a tool without one has none either.
    let bare = LoadedPlugin {
        notes: vec!["icon for the plugin: the file is larger than 32 KiB".into()],
        ..builtin(
            with_tools(
                "bare",
                "Bare",
                "icon = { file = \"icons/plugin.svg\" }",
                &(tool_decl("named", "icon = \"folder\"") + &tool_decl("plain", "")),
            ),
            Arc::new(Fixture),
        )
    };
    let fx = app(
        move |_gate| vec![iconic, bare],
        StaticSecrets(Default::default()),
        ManagerConfig::default(),
    )
    .await;
    let own = json!({"kind": "file", "version": icon_version(PLAIN_SVG.as_bytes())});

    let status = get(&fx, "/v1/plugins/iconic").await;
    assert_eq!(status["icon"], own);
    assert_eq!(tool(&status["tools"], "a")["icon"], own, "no icon named");
    assert_eq!(tool(&status["tools"], "b")["icon"], own, "a refused file");
    assert_eq!(
        tool(&status["tools"], "c")["icon"],
        json!({"kind": "file", "version": icon_version(ROUND_SVG.as_bytes())}),
        "its own file"
    );
    assert_eq!(status["not_honoured"], json!([REFUSED]));
    let tools = get(&fx, "/v1/tools").await;
    assert_eq!(tool(&tools, "b")["icon"], own);

    // A tool's route serves the file the tool shows: for one that names no
    // icon, or whose file was refused, the plugin's.
    for id in ["a", "b"] {
        let r = raw_get(&fx, &format!("/v1/plugins/iconic/tools/{id}/icon")).await;
        assert_eq!(r.status(), StatusCode::OK, "{id}");
        assert_eq!(
            r.headers()["etag"],
            format!("\"{}\"", icon_version(PLAIN_SVG.as_bytes())),
            "{id}"
        );
        assert_eq!(body_bytes(r).await, PLAIN_SVG.as_bytes(), "{id}");
    }
    let r = raw_get(&fx, "/v1/plugins/iconic/tools/c/icon").await;
    assert_eq!(r.status(), StatusCode::OK);
    assert_eq!(body_bytes(r).await, ROUND_SVG.as_bytes());
    let r = raw_get(&fx, "/v1/plugins/iconic/icon").await;
    assert_eq!(r.status(), StatusCode::OK);
    assert_eq!(body_bytes(r).await, PLAIN_SVG.as_bytes());

    let status = get(&fx, "/v1/plugins/bare").await;
    assert_eq!(status["icon"], Value::Null);
    assert_eq!(
        tool(&status["tools"], "named")["icon"],
        json!({"kind": "name", "name": "folder"})
    );
    assert_eq!(tool(&status["tools"], "plain")["icon"], Value::Null);
    assert_eq!(
        status["not_honoured"],
        json!(["icon for the plugin: the file is larger than 32 KiB"])
    );
    // A catalog name, or nothing (the plugin's own file was refused).
    for path in [
        "/v1/plugins/bare/icon",
        "/v1/plugins/bare/tools/named/icon",
        "/v1/plugins/bare/tools/plain/icon",
    ] {
        let (status, body) = get_status(&fx, path).await;
        assert_error(status, &body, StatusCode::NOT_FOUND, "icon_not_found");
    }
    for path in ["/v1/plugins/nope/icon", "/v1/plugins/nope/tools/a/icon"] {
        let (status, body) = get_status(&fx, path).await;
        assert_error(status, &body, StatusCode::NOT_FOUND, "plugin_not_found");
    }

    // Whatever a tool shows, its route agrees: a file's version is the ETag
    // of the bytes served, and anything else is no file.
    for tool in get(&fx, "/v1/tools").await.as_array().unwrap() {
        let path = format!(
            "/v1/plugins/{}/tools/{}/icon",
            tool["plugin_id"].as_str().unwrap(),
            tool["tool_id"].as_str().unwrap()
        );
        let r = raw_get(&fx, &path).await;
        match tool["icon"]["kind"].as_str() {
            Some("file") => {
                assert_eq!(r.status(), StatusCode::OK, "{path}");
                assert_eq!(
                    r.headers()["etag"],
                    format!("\"{}\"", tool["icon"]["version"].as_str().unwrap()),
                    "{path}"
                );
            }
            _ => assert_eq!(r.status(), StatusCode::NOT_FOUND, "{path}"),
        }
    }
}

#[tokio::test]
async fn what_is_not_honoured_is_cleaned_and_capped() {
    // A role the host does not know, quoted whole by the manifest's note,
    // then a load note holding control and direction characters.
    let role = format!("mood{}", "x".repeat(3000));
    let manifest = with_tools(
        "noted",
        "Noted",
        "",
        &format!(
            "[[resources.fields]]\nkey = \"feel\"\nlabel = \"Feel\"\ntype = \"text\"\nrole = \"{role}\"\n"
        ),
    );
    let plugin = LoadedPlugin {
        notes: vec![format!(
            "icon for b: \u{1b}[31mred\u{202e}{}",
            "y".repeat(2000)
        )],
        ..builtin(manifest, Arc::new(Fixture))
    };
    let fx = app(
        move |_gate| vec![plugin],
        StaticSecrets(Default::default()),
        ManagerConfig::default(),
    )
    .await;
    let status = get(&fx, "/v1/plugins/noted").await;
    let notes: Vec<&str> = status["not_honoured"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| n.as_str().unwrap())
        .collect();
    assert_eq!(notes.len(), 2, "{notes:?}");
    assert!(notes[0].contains("moodxxx"), "{}", notes[0]);
    assert!(notes[1].starts_with("icon for b: [31mred "), "{}", notes[1]);
    for note in notes {
        assert!(note.len() <= 1024 && note.ends_with('…'), "{note}");
        assert!(
            !note.chars().any(|c| c.is_control() || c == '\u{202e}'),
            "{note}"
        );
    }
    // The unknown role is not served as one.
    assert_eq!(resource(&status, "items")["fields"][0]["role"], Value::Null);
}

/// The overrides the vocabulary tests put: one field with a role and one value
/// with a category.
fn team_overrides() -> Value {
    json!({"resources": [{"kind": "issue",
        "fields": [{"key": "team", "label": "Team", "type": "text", "role": "assignee"}],
        "values": [{"field": "status", "value": "triaged-by-robot", "category": "doing", "label": "Triaged"}]}]})
}

/// A body of exactly `len` bytes that parses as `VocabularyOverrides` (one
/// field entry whose label is padded to the length), so a refusal of it comes
/// from its size and not from its JSON.
fn oversized_body(len: usize) -> Option<String> {
    let at = |pad: usize| {
        json!({"resources": [{"kind": "issue",
            "fields": [{"key": "team", "label": "x".repeat(pad), "type": "text"}]}]})
        .to_string()
    };
    let bare = at(0).len();
    assert!(len >= bare, "{len} bytes cannot hold a body");
    let body = at(len - bare);
    assert_eq!(body.len(), len);
    Some(body)
}

/// A `PUT` of the vocabulary route whose body is `len` bytes of 'x', streamed
/// in 8 KiB chunks, so the request has no `Content-Length`.
async fn put_streamed(fx: &Fx, len: usize) -> (StatusCode, Value) {
    let chunks: Vec<Result<Vec<u8>, std::io::Error>> = (0..len)
        .step_by(8 * 1024)
        .map(|at| Ok(vec![b'x'; (len - at).min(8 * 1024)]))
        .collect();
    let req = Request::builder()
        .method(Method::PUT)
        .uri("/v1/plugins/typed/vocabulary")
        .header(header::AUTHORIZATION, format!("Bearer {TOKEN}"))
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from_stream(futures::stream::iter(chunks)))
        .unwrap_or_else(|e| panic!("request: {e}"));
    assert!(!req.headers().contains_key(header::CONTENT_LENGTH));
    fx.send(req).await
}

#[tokio::test]
async fn vocabulary_round_trips_and_refuses_with_a_sentence() {
    let fx = typed_fixture().await;
    assert_eq!(
        get(&fx, "/v1/plugins/typed/vocabulary").await,
        json!({"overrides": {"resources": []}, "not_honoured": [], "notes": []})
    );
    let body = team_overrides();
    let (status, answer) = fx
        .call(
            Method::PUT,
            "/v1/plugins/typed/vocabulary",
            Some(body.clone()),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(
        answer,
        json!({"overrides": body, "not_honoured": [], "notes": []})
    );
    assert_eq!(
        get(&fx, "/v1/plugins/typed/vocabulary").await["overrides"],
        body
    );
    let plugin = get(&fx, "/v1/plugins/typed").await;
    assert!(resource(&plugin, "issue")["fields"]
        .as_array()
        .unwrap()
        .iter()
        .any(|f| f["key"] == "team" && f["role"] == "assignee"));

    let (s, b) = fx
        .call(
            Method::PUT,
            "/v1/plugins/typed/vocabulary",
            Some(json!({"resources": [{"kind": "issue", "fields": [{"key": "plain", "role": "body"}]}]})),
        )
        .await;
    assert_error(s, &b, StatusCode::BAD_REQUEST, "invalid_vocabulary");
    assert_eq!(
        b["message"],
        r#"resource "issue" field "plain": the manifest gives it a role already"#
    );
    let (s, b) = fx
        .call(
            Method::PUT,
            "/v1/plugins/typed/vocabulary",
            Some(json!({"resources": [{"kind": "issue", "feilds": []}]})),
        )
        .await;
    assert_error(s, &b, StatusCode::BAD_REQUEST, "bad_request");
    let (s, b) = fx
        .call(Method::PUT, "/v1/plugins/nope/vocabulary", Some(json!({})))
        .await;
    assert_error(s, &b, StatusCode::NOT_FOUND, "plugin_not_found");
    let (s, b) = fx
        .call(Method::GET, "/v1/plugins/nope/vocabulary", None)
        .await;
    assert_error(s, &b, StatusCode::NOT_FOUND, "plugin_not_found");
    // One byte over 64 KiB: a label-sized string inside a valid body.
    let (s, b) = fx
        .call_raw(
            Method::PUT,
            "/v1/plugins/typed/vocabulary",
            oversized_body(64 * 1024 + 1),
        )
        .await;
    assert_error(s, &b, StatusCode::PAYLOAD_TOO_LARGE, "payload_too_large");
    assert_eq!(b["message"], "overrides are at most 65536 bytes");
    // The same size streamed in chunks, with no Content-Length, is refused the
    // same way, before any parse (the body is not even JSON).
    let (s, b) = put_streamed(&fx, 64 * 1024 + 1).await;
    assert_error(s, &b, StatusCode::PAYLOAD_TOO_LARGE, "payload_too_large");
    assert_eq!(b["message"], "overrides are at most 65536 bytes");
    // Over the server's own 1 MiB limit: its generic refusal, status and code.
    let (s, b) = put_streamed(&fx, 1024 * 1024 + 1).await;
    assert_error(s, &b, StatusCode::PAYLOAD_TOO_LARGE, "payload_too_large");
    // The earlier set is still the one served; an empty one removes it.
    assert_eq!(
        get(&fx, "/v1/plugins/typed/vocabulary").await["overrides"],
        body
    );
    let (s, _) = fx
        .call(Method::PUT, "/v1/plugins/typed/vocabulary", Some(json!({})))
        .await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(
        get(&fx, "/v1/plugins/typed/vocabulary").await["overrides"],
        json!({"resources": []})
    );
    // An all-empty set is no overrides: the default, never an echo.
    let (s, b) = fx
        .call(
            Method::PUT,
            "/v1/plugins/typed/vocabulary",
            Some(json!({"resources": [{"kind": "issue", "fields": [], "values": []}]})),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{b}");
    assert_eq!(
        b,
        json!({"overrides": {"resources": []}, "not_honoured": [], "notes": []})
    );
}

#[tokio::test]
async fn a_put_publishes_plugin_updated_and_the_status_route_shows_the_new_fields() {
    // Decision 16: the event carries no fields; the status route does.
    let updates = |events: &[EventKind]| {
        events
            .iter()
            .filter(|e| matches!(e, EventKind::PluginUpdated(s) if s.id == "typed"))
            .count()
    };
    // An installed plugin starts disabled, so it runs no sync: no event but
    // the PUT's can follow the drain.
    let fx = app(
        |_gate| vec![loaded(typed_manifest(), Arc::new(Typed))],
        StaticSecrets(Default::default()),
        ManagerConfig::default(),
    )
    .await;
    fx.drain();

    let (status, answer) = fx
        .call(
            Method::PUT,
            "/v1/plugins/typed/vocabulary",
            Some(team_overrides()),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    let events = fx
        .events_until("the PUT's plugin_updated", |events| updates(events) > 0)
        .await;
    assert!(updates(&events) > 0, "{events:?}");
    for event in &events {
        if let EventKind::PluginUpdated(s) = event {
            assert!(
                s.resources
                    .iter()
                    .all(|r| r.fields.is_empty() && r.shape.is_none()),
                "{s:?}"
            );
        }
    }
    let plugin = get(&fx, "/v1/plugins/typed").await;
    assert!(resource(&plugin, "issue")["fields"]
        .as_array()
        .unwrap()
        .iter()
        .any(|f| f["key"] == "team" && f["role"] == "assignee"));
}

#[tokio::test]
async fn an_events_status_leaves_out_what_the_plugin_declares() {
    let fx = typed_fixture().await;
    fx.post("/v1/plugins/typed/disable").await;
    // The syncs' updates are published a step after the counts show.
    let events = fx
        .events_until("the syncs' and the disable's updates", |events| {
            events
                .iter()
                .filter(|e| matches!(e, EventKind::PluginUpdated(s) if s.id == "typed"))
                .count()
                >= 2
                && matches!(
                    events.iter().rev().find_map(|e| match e {
                        EventKind::PluginUpdated(s) if s.id == "typed" => Some(s),
                        _ => None,
                    }),
                    Some(s) if !s.enabled
                )
        })
        .await;
    let updates: Vec<&PluginStatus> = events
        .iter()
        .filter_map(|e| match e {
            EventKind::PluginUpdated(s) if s.id == "typed" => Some(s),
            _ => None,
        })
        .collect();
    assert!(
        updates.len() >= 2,
        "the syncs' and the disable's: {events:?}"
    );
    for status in &updates {
        assert!(
            status.tools.is_empty() && status.views.is_empty() && status.not_honoured.is_empty(),
            "{status:?}"
        );
        assert!(
            status
                .resources
                .iter()
                .all(|r| r.fields.is_empty() && r.shape.is_none()),
            "{status:?}"
        );
        let size = serde_json::to_string(&EventKind::PluginUpdated((*status).clone()))
            .unwrap()
            .len();
        assert!(size < 2048, "{size} bytes");
    }
    // What changes stays: the state, the counts, the icon.
    let last = updates.last().unwrap();
    assert!(!last.enabled);
    assert_eq!(last.state, PluginState::Disabled);
    let issue = last.resources.iter().find(|r| r.kind == "issue").unwrap();
    assert_eq!(issue.item_count, 4);
    assert!(issue.last_ok_at.is_some());
    assert!(last.icon.is_some());

    // The route still carries everything.
    let route = get(&fx, "/v1/plugins/typed").await;
    assert_eq!(route["tools"].as_array().unwrap().len(), 2);
    assert_eq!(route["views"].as_array().unwrap().len(), 1);
    assert!(!route["not_honoured"].as_array().unwrap().is_empty());
    assert_eq!(resource(&route, "issue")["shape"], "ticket");
    assert!(!resource(&route, "issue")["fields"]
        .as_array()
        .unwrap()
        .is_empty());
}

#[tokio::test]
async fn icons_are_served_as_svg_with_a_version() {
    let fx = typed_fixture().await;
    let r = raw_get(&fx, "/v1/plugins/typed/icon").await;
    assert_eq!(r.status(), StatusCode::OK);
    // The charset overrides any `encoding=` the file declares.
    assert_eq!(r.headers()["content-type"], "image/svg+xml; charset=utf-8");
    assert_eq!(r.headers()["etag"], format!("\"{}\"", fx.icon_version));
    assert_eq!(r.headers()["x-content-type-options"], "nosniff");
    assert_eq!(
        r.headers()["content-security-policy"],
        "default-src 'none'; sandbox"
    );
    assert_eq!(body_bytes(r).await, PLAIN_SVG.as_bytes());
    // A catalog name.
    let (status, body) = get_status(&fx, "/v1/plugins/typed/tools/branches/icon").await;
    assert_error(status, &body, StatusCode::NOT_FOUND, "icon_not_found");
    // No icon named: the tool shows the plugin's, and its route serves it.
    let r = raw_get(&fx, "/v1/plugins/typed/tools/issues/icon").await;
    assert_eq!(r.status(), StatusCode::OK);
    assert_eq!(r.headers()["content-type"], "image/svg+xml; charset=utf-8");
    assert_eq!(r.headers()["etag"], format!("\"{}\"", fx.icon_version));
    assert_eq!(body_bytes(r).await, PLAIN_SVG.as_bytes());
    let (status, body) = get_status(&fx, "/v1/plugins/typed/tools/nope/icon").await;
    assert_error(status, &body, StatusCode::NOT_FOUND, "tool_not_found");
}

#[tokio::test]
async fn a_tools_icon_file_has_the_same_headers() {
    let plugin = LoadedPlugin {
        icons: vec![loaded_icon(Some("drawn"), ROUND_SVG)],
        ..builtin(
            with_tools(
                "drawn",
                "Drawn",
                "",
                &tool_decl("drawn", "icon = { file = \"icons/drawn.svg\" }"),
            ),
            Arc::new(Fixture),
        )
    };
    let fx = app(
        move |_gate| vec![plugin],
        StaticSecrets(Default::default()),
        ManagerConfig::default(),
    )
    .await;
    let r = raw_get(&fx, "/v1/plugins/drawn/tools/drawn/icon").await;
    assert_eq!(r.status(), StatusCode::OK);
    let version = icon_version(ROUND_SVG.as_bytes());
    for (name, value) in [
        ("content-type", "image/svg+xml; charset=utf-8".to_owned()),
        ("etag", format!("\"{version}\"")),
        ("x-content-type-options", "nosniff".to_owned()),
        (
            "content-security-policy",
            "default-src 'none'; sandbox".to_owned(),
        ),
    ] {
        assert_eq!(r.headers()[name], value, "{name}");
    }
    assert_eq!(body_bytes(r).await, ROUND_SVG.as_bytes());
    // No icon of its own and none named for the plugin.
    let (status, body) = get_status(&fx, "/v1/plugins/drawn/icon").await;
    assert_error(status, &body, StatusCode::NOT_FOUND, "icon_not_found");
}

#[tokio::test]
async fn items_sort_filter_and_parent() {
    let fx = typed_fixture().await;
    let sorted = get(
        &fx,
        "/v1/plugins/typed/resources/issue/items?sort=comments:desc&limit=2",
    )
    .await;
    assert_eq!(ids_of(&sorted), ["c", "b"]);
    let filtered = get(
        &fx,
        &format!(
            "/v1/plugins/typed/resources/issue/items?filter={}",
            enc(json!({"status": ["open"]}))
        ),
    )
    .await;
    assert_eq!(ids_of(&filtered), ["a", "d"]);
    let children = get(&fx, "/v1/plugins/typed/resources/branch/items?parent=r1").await;
    assert_eq!(ids_of(&children), ["r1@main"]);

    // All three at once, a page at a time.
    let path = format!(
        "/v1/plugins/typed/resources/issue/items?sort=comments:desc&filter={}&parent=r2&limit=1",
        enc(json!({"private": false}))
    );
    let first = get(&fx, &path).await;
    assert_eq!(ids_of(&first), ["c"]);
    let rest = get(
        &fx,
        &format!("{path}&after={}", first["next"].as_str().unwrap()),
    )
    .await;
    assert_eq!(ids_of(&rest), ["b"]);
    assert_eq!(rest["next"], Value::Null);
}

#[tokio::test]
async fn a_token_is_refused_when_the_query_changes_and_bad_input_says_why() {
    // Review Focus 4.
    let fx = typed_fixture().await;
    let first = get(
        &fx,
        "/v1/plugins/typed/resources/issue/items?sort=comments&limit=1",
    )
    .await;
    let next = first["next"].as_str().unwrap();
    let (s, b) = get_status(
        &fx,
        &format!("/v1/plugins/typed/resources/issue/items?sort=comments:desc&limit=1&after={next}"),
    )
    .await;
    assert_error(s, &b, StatusCode::BAD_REQUEST, "bad_cursor");
    let (s, b) = get_status(&fx, "/v1/plugins/typed/resources/issue/items?sort=summary").await;
    assert_error(s, &b, StatusCode::BAD_REQUEST, "invalid_sort");
    let (s, b) = get_status(
        &fx,
        "/v1/plugins/typed/resources/issue/items?filter=%7Bnot-json",
    )
    .await;
    assert_error(s, &b, StatusCode::BAD_REQUEST, "invalid_filter");
    let (s, b) = get_status(
        &fx,
        &format!(
            "/v1/plugins/typed/resources/issue/items?filter={}",
            enc(json!({"nope": true}))
        ),
    )
    .await;
    assert_error(s, &b, StatusCode::BAD_REQUEST, "invalid_filter");

    // The same token with the same query goes on; with another filter or
    // parent it is refused, and so is a token of another resource.
    let same = get(
        &fx,
        &format!("/v1/plugins/typed/resources/issue/items?sort=comments&limit=1&after={next}"),
    )
    .await;
    assert_eq!(ids_of(&same), ["b"]);
    let unsorted = get(&fx, "/v1/plugins/typed/resources/issue/items?limit=1").await;
    let unsorted = unsorted["next"].as_str().unwrap();
    // No sort is the default sort: the same query, so its token goes on.
    let newest = get(
        &fx,
        &format!(
            "/v1/plugins/typed/resources/issue/items?limit=1&sort=updated_at:desc&after={unsorted}"
        ),
    )
    .await;
    assert_eq!(ids_of(&newest), ["b"]);
    for other in [
        format!(
            "/v1/plugins/typed/resources/issue/items?sort=comments&limit=1&filter={}&after={next}",
            enc(json!({"private": false}))
        ),
        format!(
            "/v1/plugins/typed/resources/issue/items?sort=comments&limit=1&parent=r1&after={next}"
        ),
        format!("/v1/plugins/typed/resources/branch/items?limit=1&after={unsorted}"),
    ] {
        let (s, b) = get_status(&fx, &other).await;
        assert_error(s, &b, StatusCode::BAD_REQUEST, "bad_cursor");
    }
}

#[tokio::test]
async fn every_refused_listing_is_a_bad_request_and_says_little() {
    // The checks come before the store: nothing a caller sends reaches a
    // query the store refuses, which would be a fault of the daemon.
    let fx = typed_fixture().await;
    let issues = "/v1/plugins/typed/resources/issue/items";
    let cases: Vec<(String, &str)> = vec![
        (format!("{issues}?sort=labels"), "invalid_sort"),
        (format!("{issues}?sort=comments:sideways"), "invalid_sort"),
        (format!("{issues}?sort=home"), "invalid_sort"),
        (format!("{issues}?sort="), "invalid_sort"),
        (
            format!("{issues}?filter={}", enc(json!(["open"]))),
            "invalid_filter",
        ),
        (
            format!(
                "{issues}?filter={}",
                enc(json!({"plain": {"contains": "x"}}))
            ),
            "invalid_filter",
        ),
        (
            format!("{issues}?filter={}", enc(json!({"comments": ["many"]}))),
            "invalid_filter",
        ),
        (
            format!("{issues}?filter={}", enc(json!({"updated_at": true}))),
            "invalid_filter",
        ),
        (
            format!(
                "{issues}?filter={}",
                enc(json!({"title": {"contains": "x"}}))
            ),
            "invalid_filter",
        ),
        (
            "/v1/plugins/typed/resources/repository/items?parent=r1".to_owned(),
            "invalid_filter",
        ),
    ];
    for (path, code) in cases {
        let (s, b) = get_status(&fx, &path).await;
        assert_error(s, &b, StatusCode::BAD_REQUEST, code);
    }
    // Too long, or not JSON: refused before anything reads them.
    for (path, code, message) in [
        (
            format!("{issues}?sort={}", "s".repeat(129)),
            "invalid_sort",
            "sort is at most 128 bytes",
        ),
        (
            format!(
                "{issues}?filter={}",
                enc(json!({"summary": {"contains": "x".repeat(4100)}}))
            ),
            "invalid_filter",
            "filter is at most 4096 bytes",
        ),
        (
            format!("{issues}?parent={}", "p".repeat(4097)),
            "invalid_filter",
            "parent is at most 4096 bytes",
        ),
        (
            format!("{issues}?filter="),
            "invalid_filter",
            "filter is not JSON",
        ),
        (
            format!("{issues}?filter=%7Bnot-json"),
            "invalid_filter",
            "filter is not JSON",
        ),
    ] {
        let (s, b) = get_status(&fx, &path).await;
        assert_error(s, &b, StatusCode::BAD_REQUEST, code);
        assert_eq!(b["message"], message);
    }
    // At each cap the parameter is read, and refused or answered on its
    // merits; one byte more is refused for its length.
    let at_cap = "s".repeat(128);
    let (s, b) = get_status(&fx, &format!("{issues}?sort={at_cap}")).await;
    assert_error(s, &b, StatusCode::BAD_REQUEST, "invalid_sort");
    assert_eq!(b["message"], format!("cannot sort by {at_cap}"));
    let (s, b) = get_status(&fx, &format!("{issues}?sort={at_cap}s")).await;
    assert_error(s, &b, StatusCode::BAD_REQUEST, "invalid_sort");
    assert_eq!(b["message"], "sort is at most 128 bytes");

    let filter = |id_bytes: usize| json!({"repository": "r".repeat(id_bytes)});
    assert_eq!(filter(4079).to_string().len(), 4096);
    let page = get(&fx, &format!("{issues}?filter={}", enc(filter(4079)))).await;
    assert_eq!(ids_of(&page), Vec::<String>::new());
    let (s, b) = get_status(&fx, &format!("{issues}?filter={}", enc(filter(4080)))).await;
    assert_error(s, &b, StatusCode::BAD_REQUEST, "invalid_filter");
    assert_eq!(b["message"], "filter is at most 4096 bytes");

    let page = get(&fx, &format!("{issues}?parent={}", "p".repeat(4096))).await;
    assert_eq!(ids_of(&page), Vec::<String>::new());
    let (s, b) = get_status(&fx, &format!("{issues}?parent={}", "p".repeat(4097))).await;
    assert_error(s, &b, StatusCode::BAD_REQUEST, "invalid_filter");
    assert_eq!(b["message"], "parent is at most 4096 bytes");

    // A key the caller made up is echoed, cleaned and capped: the answer
    // stays small.
    let key = format!("{}\u{7}", "k".repeat(4000));
    let filter = json!({ key: true });
    assert!(filter.to_string().len() <= 4096);
    let r = raw_get(&fx, &format!("{issues}?filter={}", enc(filter))).await;
    assert_eq!(r.status(), StatusCode::BAD_REQUEST);
    let body = body_bytes(r).await;
    assert!(body.len() < 1200, "{}", body.len());
    let body: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(body["error"], "invalid_filter");
    let message = body["message"].as_str().unwrap();
    assert!(message.len() <= 1024 && message.ends_with('…'), "{message}");
    assert!(!message.chars().any(char::is_control), "{message}");
}

#[tokio::test]
async fn values_and_the_catalog() {
    let fx = typed_fixture().await;
    assert_eq!(
        get(&fx, "/v1/plugins/typed/resources/issue/values?field=labels").await,
        json!({"values": ["bug", "ui"], "more": false})
    );
    let catalog = get(&fx, "/v1/catalog").await;
    assert_eq!(catalog["filter_grammar"], 1);
    assert_eq!(
        resource(&catalog["plugins"][0], "issue")["fields"][0]["key"],
        "status"
    );
    assert_eq!(catalog["plugins"][0]["views"][0]["id"], "issues");
    assert!(catalog["vocabulary"]["roles"]
        .as_array()
        .unwrap()
        .contains(&json!({"name": "status", "types": ["enum"]})));
    assert!(catalog["vocabulary"]["shapes"]
        .as_array()
        .unwrap()
        .contains(&json!({"name": "change", "needs": ["status", "repository", "branch"]})));
    assert_eq!(
        catalog["vocabulary"]["categories"],
        json!(["todo", "doing", "done", "dropped"])
    );

    // The rest of the vocabulary and of the plugin.
    assert!(catalog["vocabulary"]["roles"]
        .as_array()
        .unwrap()
        .contains(&json!({"name": "repository", "types": ["text", "ref"]})));
    assert_eq!(
        catalog["vocabulary"]["tones"],
        json!(["ok", "warn", "error", "info", "neutral"])
    );
    let typed = &catalog["plugins"][0];
    assert_eq!(
        (&typed["id"], &typed["name"], &typed["state"]),
        (&json!("typed"), &json!("Typed"), &json!({"kind": "ready"}))
    );
    assert_eq!(resource(typed, "issue")["item_count"], 4);
    assert_eq!(resource(typed, "issue")["shape"], "ticket");

    // Values of an enum; refusals.
    assert_eq!(
        get(&fx, "/v1/plugins/typed/resources/issue/values?field=status").await,
        json!({"values": ["closed", "open", "triaged-by-robot"], "more": false})
    );
    for (path, status, code) in [
        (
            "issue/values?field=nope",
            StatusCode::BAD_REQUEST,
            "invalid_filter",
        ),
        (
            "issue/values?field=comments",
            StatusCode::BAD_REQUEST,
            "invalid_filter",
        ),
        (
            "issue/values?field=title",
            StatusCode::BAD_REQUEST,
            "invalid_filter",
        ),
        ("issue/values", StatusCode::BAD_REQUEST, "bad_request"),
        (
            "nope/values?field=labels",
            StatusCode::NOT_FOUND,
            "resource_not_found",
        ),
    ] {
        let (s, b) = get_status(&fx, &format!("/v1/plugins/typed/resources/{path}")).await;
        assert_error(s, &b, status, code);
    }
    let (s, b) = get_status(&fx, "/v1/plugins/nope/resources/issue/values?field=labels").await;
    assert_error(s, &b, StatusCode::NOT_FOUND, "plugin_not_found");

    // Disabled plugins are left out.
    fx.post("/v1/plugins/typed/disable").await;
    assert_eq!(get(&fx, "/v1/catalog").await["plugins"], json!([]));
    assert_eq!(get(&fx, "/v1/tools").await, json!([]));
}

// ------------------------------------------------------------------- actions
//
// What a plugin declares it can do, in its status and the catalog; nothing
// here starts a run. The manager's only search path is an empty folder, so
// no command is found or run.

/// The entry of a list of plugins (`GET /v1/plugins`, or a catalog's
/// `plugins`) whose id is `id`.
fn by_id<'v>(plugins: &'v Value, id: &str) -> &'v Value {
    plugins
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["id"] == id)
        .unwrap_or_else(|| panic!("no plugin {id}: {plugins}"))
}

#[tokio::test]
async fn a_plugins_actions_are_in_its_status_and_the_catalog() {
    let empty = TempDir::new().unwrap();
    // Fulfilled by the fixture's own code, so contract 2.
    let fixture = Manifest::parse(
        "id = \"fixture\"\nname = \"Test fixture\"\nversion = \"1.0.0\"\ncontract = 2\n\
         host = \"in-process\"\nhosts = [\"fixture.invalid\"]\n\
         [[resources]]\nkind = \"items\"\nlabel = \"Items\"\ninterval_secs = 3600\n\
         [[actions]]\nid = \"note\"\nlabel = \"Note\"\neffect = \"remote\"\n\
         applies_to = { resource = \"items\", scope = \"row\" }\n\
         [[actions.inputs]]\nkey = \"text\"\nlabel = \"Text\"\ntype = \"text\"\n\
         multiline = true\nrequired = true\n\
         [[actions]]\nid = \"tag\"\nlabel = \"Tag\"\neffect = \"remote\"\n\
         applies_to = { resource = [\"items\"], scope = \"selection\" }\n\
         [[actions.inputs]]\nkey = \"kind\"\nlabel = \"Kind\"\ntype = \"enum\"\n\
         values = [{ value = \"bug\", label = \"Bug\" }, { value = \"idea\", label = \"Idea\" }]\n\
         [[actions.inputs]]\nkey = \"related\"\nlabel = \"Related item\"\ntype = \"text\"\n\
         options_from = { resource = \"items\" }\n",
    )
    .unwrap();
    // A built-in plugin's own local action, bound to a command that is
    // never found and has no minimum version, so nothing is ever run.
    let chores = Manifest::parse(
        "id = \"chores\"\nname = \"Test chores\"\nversion = \"1.0.0\"\ncontract = 1\n\
         host = \"in-process\"\n\
         [[commands]]\nname = \"no-such-command-k7\"\nlabel = \"No such command\"\n\
         [[actions]]\nid = \"tidy\"\nlabel = \"Tidy\"\neffect = \"local\"\n\
         [actions.command]\nname = \"no-such-command-k7\"\nargs = [\"tidy\"]\n",
    )
    .unwrap();
    let fx = app(
        |_gate| {
            vec![
                loaded(fixture, Arc::new(Fixture)),
                builtin(chores, Arc::new(Fixture)),
            ]
        },
        StaticSecrets(Default::default()),
        ManagerConfig {
            commands: CommandFinder::new(vec![empty.path().to_path_buf()]),
            ..ManagerConfig::default()
        },
    )
    .await;

    let note = json!({"id": "note", "label": "Note", "effect": "remote",
        "applies_to": {"resources": ["items"], "scope": "row"},
        "inputs": [{"key": "text", "label": "Text", "type": "text", "multiline": true,
                    "required": true, "values": [], "options_from": null}]});
    // An `enum` input's values as a field's are shown.
    let tag = json!({"id": "tag", "label": "Tag", "effect": "remote",
        "applies_to": {"resources": ["items"], "scope": "selection"},
        "inputs": [
            {"key": "kind", "label": "Kind", "type": "enum", "multiline": false,
             "required": false, "options_from": null,
             "values": [{"value": "bug", "label": "Bug", "tone": null, "category": null},
                        {"value": "idea", "label": "Idea", "tone": null, "category": null}]},
            {"key": "related", "label": "Related item", "type": "text", "multiline": false,
             "required": false, "values": [], "options_from": "items"}]});
    let tidy = json!({"id": "tidy", "label": "Tidy", "effect": "local", "applies_to": null,
        "inputs": []});

    // In the manifest's order, enabled or not.
    let status = get(&fx, "/v1/plugins/fixture").await;
    assert_eq!(status["enabled"], false);
    assert_eq!(status["actions"][0], note);
    assert_eq!(status["actions"], json!([note, tag]));
    let own = get(&fx, "/v1/plugins/chores").await;
    assert_eq!(own["actions"], json!([tidy]));
    assert_eq!(
        own["state"]["kind"], "needs_setup",
        "its command is not found"
    );
    let listed = get(&fx, "/v1/plugins").await;
    assert_eq!(by_id(&listed, "fixture")["actions"], status["actions"]);
    assert_eq!(by_id(&listed, "chores")["actions"], own["actions"]);

    // The catalog holds the enabled plugins, each with its actions.
    let catalog = get(&fx, "/v1/catalog").await;
    assert_eq!(catalog["plugins"].as_array().unwrap().len(), 1, "{catalog}");
    assert_eq!(
        by_id(&catalog["plugins"], "chores")["actions"],
        json!([tidy])
    );
    fx.post("/v1/plugins/fixture/enable").await;
    fx.until("fixture", "six items", |p| item_count(p) == 6)
        .await;
    let catalog = get(&fx, "/v1/catalog").await;
    assert_eq!(
        by_id(&catalog["plugins"], "fixture")["actions"],
        json!([note, tag])
    );

    // A `plugin_updated` event carries no actions; the route still does.
    let events = fx
        .events_until("the enabled fixture's update", |events| {
            events
                .iter()
                .any(|e| matches!(e, EventKind::PluginUpdated(s) if s.id == "fixture" && s.enabled))
        })
        .await;
    let updates: Vec<&PluginStatus> = events
        .iter()
        .filter_map(|e| match e {
            EventKind::PluginUpdated(s) => Some(s),
            _ => None,
        })
        .collect();
    assert!(!updates.is_empty(), "{events:?}");
    for update in updates {
        assert!(update.actions.is_empty(), "{update:?}");
    }
    assert_eq!(
        get(&fx, "/v1/plugins/fixture").await["actions"],
        json!([note, tag])
    );
}

// ------------------------------------------------------------------- links

/// A plugin of the test's own: `effort` records that name a folder, or a
/// repository and a branch, in fields that carry no role of their own.
struct Linked {
    place: String,
}

impl Plugin for Linked {
    fn sync(&self, _: &dyn HostApi, _: SyncRequest) -> Result<SyncPage, PluginError> {
        let items = vec![
            Item::new("e1", "Effort 1").with_fields(json!({"place": self.place})),
            Item::new("e2", "Effort 2")
                .with_fields(json!({"repo": "example.com/octo/alpha", "head": "agent/b"})),
            Item::new("e3", "Effort 3").with_fields(json!({})),
        ];
        Ok(SyncPage::new(items)
            .with_done(true)
            .with_snapshot_complete(true))
    }
}

fn linked_manifest() -> Manifest {
    let field = |key: &str| {
        format!("[[resources.fields]]\nkey = \"{key}\"\nlabel = \"{key}\"\ntype = \"text\"\n\n")
    };
    Manifest::parse(&format!(
        "id = \"linked\"\nname = \"Linked\"\nversion = \"1.0.0\"\ncontract = 1\n\
         host = \"in-process\"\n\n\
         [[resources]]\nkind = \"effort\"\nlabel = \"Efforts\"\ninterval_secs = 3600\n\n{}{}{}",
        field("place"),
        field("repo"),
        field("head")
    ))
    .unwrap_or_else(|e| panic!("linked manifest: {e}"))
}

/// An open agent, working, made now.
fn agent_at(repo_id: RepoId, worktree: &Path, branch: Option<&str>) -> Agent {
    Agent {
        id: AgentId::new(),
        name: "agent".into(),
        color: palette()[0],
        repo_id,
        worktree_path: worktree.to_path_buf(),
        branch: branch.map(Into::into),
        harness_session_id: None,
        state: AgentState::Working,
        created_at: Utc::now(),
        closed_at: None,
        intent_id: None,
        program: AgentProgram::ClaudeCode,
        isolation: if branch.is_none() {
            Isolation::Folder
        } else {
            Isolation::Worktree
        },
        delivery: None,
        sandbox: None,
    }
}

/// The `linked` plugin with its three records stored, repository B (a git
/// repository whose `origin` is made up and never fetched from) and the
/// agents A (in its own folder) and B (on branch `agent/b`).
async fn linked_fixture() -> (Fx, TempDir, Agent, Agent) {
    let tmp = TempDir::new().unwrap_or_else(|e| panic!("tempdir: {e}"));
    let place = tmp.path().join("wt-a");
    let plugin = builtin(
        linked_manifest(),
        Arc::new(Linked {
            place: place.display().to_string(),
        }),
    );
    let fx = app(
        move |_gate| vec![plugin],
        StaticSecrets(Default::default()),
        ManagerConfig::default(),
    )
    .await;
    fx.until("linked", "its records", |p| {
        resource(p, "effort")["item_count"] == 3
    })
    .await;
    let dir = tmp.path().join("repo-b");
    common::init_repo(&dir);
    common::git(
        &dir,
        &[
            "remote",
            "add",
            "origin",
            "https://example.com/octo/alpha.git",
        ],
    );
    let repo = Repo {
        id: RepoId::new(),
        path: dir,
        source_control: Some(SourceControl::Git {
            default_branch: "main".into(),
        }),
        created_at: Utc::now(),
    };
    let store = &fx.state.store;
    store
        .insert_repo(&repo)
        .await
        .unwrap_or_else(|e| panic!("repo: {e}"));
    let a = agent_at(repo.id, &place, Some("agent/a"));
    let b = agent_at(repo.id, &tmp.path().join("wt-b"), Some("agent/b"));
    for agent in [&a, &b] {
        store
            .insert_agent(agent)
            .await
            .unwrap_or_else(|e| panic!("agent: {e}"));
    }
    (fx, tmp, a, b)
}

#[tokio::test]
async fn overrides_give_a_record_its_roles_and_its_links_follow() {
    let (fx, _tmp, a, b) = linked_fixture().await;
    let links = |id: &str| format!("/v1/plugins/linked/resources/effort/links?item={id}");
    // No role: no link.
    assert_eq!(
        get(&fx, &links("e1")).await,
        json!({"agents": [], "intents": []})
    );
    let (s, body) = fx
        .call(
            Method::PUT,
            "/v1/plugins/linked/vocabulary",
            Some(json!({"resources": [{"kind": "effort",
                "fields": [{"key": "place", "role": "worktree"},
                           {"key": "repo", "role": "repository"},
                           {"key": "head", "role": "branch"}]}]})),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{body}");
    assert_eq!(get(&fx, &links("e1")).await["agents"], json!([a.id]));
    assert_eq!(get(&fx, &links("e2")).await["agents"], json!([b.id]));
    assert_eq!(get(&fx, &links("e3")).await["agents"], json!([]));
    // Taken away, the links go with it.
    let (s, body) = fx
        .call(
            Method::PUT,
            "/v1/plugins/linked/vocabulary",
            Some(json!({})),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{body}");
    assert_eq!(get(&fx, &links("e2")).await["agents"], json!([]));
}

#[tokio::test]
async fn the_links_route_refuses_what_names_no_record() {
    let (fx, _tmp, _a, _b) = linked_fixture().await;
    for (uri, status, code) in [
        (
            "/v1/plugins/nope/resources/effort/links?item=e1",
            StatusCode::NOT_FOUND,
            "plugin_not_found",
        ),
        (
            "/v1/plugins/linked/resources/nope/links?item=e1",
            StatusCode::NOT_FOUND,
            "resource_not_found",
        ),
        (
            "/v1/plugins/linked/resources/effort/links?item=zz",
            StatusCode::NOT_FOUND,
            "record_not_found",
        ),
        (
            "/v1/plugins/linked/resources/effort/links",
            StatusCode::BAD_REQUEST,
            "bad_request",
        ),
        (
            "/v1/plugins/linked/resources/effort/links?item=",
            StatusCode::BAD_REQUEST,
            "bad_request",
        ),
        (
            "/v1/plugins/linked/resources/effort/links?item=e1&item=e2",
            StatusCode::BAD_REQUEST,
            "bad_request",
        ),
    ] {
        let (s, b) = get_status(&fx, uri).await;
        assert_error(s, &b, status, code);
    }
    let long = "x".repeat(4097);
    let (s, b) = get_status(
        &fx,
        &format!("/v1/plugins/linked/resources/effort/links?item={long}"),
    )
    .await;
    assert_error(s, &b, StatusCode::BAD_REQUEST, "bad_request");
    assert_eq!(b["message"], "item is at most 4096 bytes");
}

/// A plugin of the test's own with one `effort` whose id is `id`.
struct OneEffort(String);

impl Plugin for OneEffort {
    fn sync(&self, _: &dyn HostApi, _: SyncRequest) -> Result<SyncPage, PluginError> {
        Ok(SyncPage::new(vec![
            Item::new(self.0.clone(), "Effort").with_fields(json!({}))
        ])
        .with_done(true)
        .with_snapshot_complete(true))
    }
}

#[tokio::test]
async fn a_record_id_of_exactly_the_longest_length_is_found_by_the_links_route() {
    let id = "x".repeat(4096);
    let plugin = builtin(linked_manifest(), Arc::new(OneEffort(id.clone())));
    let fx = app(
        move |_gate| vec![plugin],
        StaticSecrets(Default::default()),
        ManagerConfig::default(),
    )
    .await;
    fx.until("linked", "its record", |p| {
        resource(p, "effort")["item_count"] == 1
    })
    .await;
    assert_eq!(
        get(
            &fx,
            &format!("/v1/plugins/linked/resources/effort/links?item={id}")
        )
        .await,
        json!({"agents": [], "intents": []})
    );
    // One byte more is refused before the store is asked.
    let (s, b) = get_status(
        &fx,
        &format!("/v1/plugins/linked/resources/effort/links?item={id}x"),
    )
    .await;
    assert_error(s, &b, StatusCode::BAD_REQUEST, "bad_request");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_enabled_plugin_s_put_publishes_while_its_sync_is_held() {
    let fx = fixture().await;
    fx.post("/v1/plugins/gated/enable").await;
    // The run's own statuses are published before the plugin is called, so once the gate has
    // been reached nothing else publishes until it is let go.
    tokio::task::block_in_place(|| {
        fx.gate_started
            .lock()
            .unwrap()
            .recv_timeout(PATIENCE)
            .expect("the gated plugin started")
    });
    fx.drain();
    let (status, answer) = fx
        .call(
            Method::PUT,
            "/v1/plugins/gated/vocabulary",
            Some(json!({"resources": [{"kind": "items",
                "fields": [{"key": "team", "label": "Team", "type": "text"}]}]})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    let events = fx
        .events_until("the PUT's plugin_updated", |events| {
            events
                .iter()
                .any(|e| matches!(e, EventKind::PluginUpdated(s) if s.id == "gated"))
        })
        .await;
    assert!(
        events
            .iter()
            .any(|e| matches!(e, EventKind::PluginUpdated(s) if s.id == "gated" && s.enabled)),
        "{events:?}"
    );
    for _ in 0..3 {
        fx.gate_release.send(()).unwrap();
    }
}
