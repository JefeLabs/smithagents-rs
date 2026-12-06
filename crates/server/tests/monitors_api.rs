//! The routes of monitors, alerts and records by shape, over a real plugin
//! manager (two ticket plugins that sync at once) and the monitor service
//! built on it as the daemon builds it. Every refusal is checked for its
//! status, its code and its fixed sentence, and that none of them quotes a
//! value the request carried (a marker text is put in each).

mod common;
#[path = "common/monitors.rs"]
mod monitors_support;

use std::sync::Arc;
use std::time::Duration;

use axum::body::Body;
use axum::http::{header, Method, Request, StatusCode};
use chrono::{DateTime, Utc};
use http_body_util::BodyExt;
use monitors_support::{item, manifest, time};
use serde_json::{json, Value};
use smithagents_plugin_host::{CommandFinder, LinkedRuntime, PluginRuntime, StaticSecrets};
use smithagents_plugin_protocol::{HostApi, Plugin, PluginError, SyncPage, SyncRequest};
use smithagents_server::api::{router, AppState};
use smithagents_server::events::{DeltaHub, EventBus};
use smithagents_server::feedback::FeedbackService;
use smithagents_server::harness::fake::FakeHarness;
use smithagents_server::intents::{IntentService, IntentServiceConfig};
use smithagents_server::monitors::{MonitorError, MonitorService};
use smithagents_server::paths::Paths;
use smithagents_server::plugins::{
    LoadedPlugin, ManagerConfig, Origin, PluginBackend, PluginManager,
};
use smithagents_server::repo_coord::RepoCoordinator;
use smithagents_server::secrets::SecretsService;
use smithagents_server::service::{AgentService, AgentServiceConfig};
use smithagents_server::store::{Store, StoreError, StoredMonitor};
use smithagents_server::tasks::TaskScope;
use sqlx::sqlite::SqliteConnectOptions;
use sqlx::SqlitePool;
use tempfile::TempDir;
use tower::ServiceExt;

const TOKEN: &str = "test-token-123";
/// The most turns of the runtime a plugin's first sync is given.
const TURNS: u32 = 2_000_000;
/// Put in the part of a request a refusal might quote; no answer holds it.
const MARKER: &str = "zq7marker";

/// Tickets with a status whose values carry categories, and a text
/// `reference` field.
const TICKETS: &str = r#"
[[resources]]
kind = "ticket"
label = "Tickets"
interval_secs = 3600
shape = "ticket"

[[resources.fields]]
key = "status"
label = "Status"
type = "enum"
role = "status"
values = [
  { value = "open", label = "Open", category = "todo" },
  { value = "reopened", label = "Reopened", category = "todo" },
  { value = "closed", label = "Closed", category = "done" },
]

[[resources.fields]]
key = "ref"
label = "Reference"
type = "text"
role = "reference"
filterable = true
"#;

/// Tickets with no reference field.
const PLAIN_TICKETS: &str = r#"
[[resources]]
kind = "ticket"
label = "Tickets"
interval_secs = 3600
shape = "ticket"

[[resources.fields]]
key = "status"
label = "Status"
type = "enum"
role = "status"
values = [
  { value = "new", label = "New" },
  { value = "old", label = "Old" },
]
"#;

/// The monitor the tracker plugin ships.
const SHIPPED: &str = r#"
[[monitors]]
id = "waiting"
label = "Tickets waiting"
resource = "ticket"
where = { status = ["open"] }
kind = "each"
level = "warn"
"#;

fn plugin_text(id: &str, rest: &str) -> String {
    format!(
        "id = \"{id}\"\nname = \"{id}\"\nversion = \"0.1.0\"\ncontract = 1\nhost = \"in-process\"\n{rest}"
    )
}

/// A plugin whose sync answers the same tickets, each `(id, fields, updated)`.
struct Tickets(Vec<(&'static str, Value, &'static str)>);

impl Plugin for Tickets {
    fn sync(&self, _host: &dyn HostApi, _req: SyncRequest) -> Result<SyncPage, PluginError> {
        let mut page = SyncPage::new(
            self.0
                .iter()
                .map(|(id, fields, updated)| item(id, fields.clone(), Some(*updated)))
                .collect(),
        );
        // One page is the whole listing.
        page.done = true;
        page.snapshot_complete = true;
        Ok(page)
    }
}

fn loaded(id: &str, rest: &str, tickets: Tickets) -> LoadedPlugin {
    let runtime: Arc<dyn PluginRuntime> = Arc::new(LinkedRuntime::new(
        Arc::new(tickets),
        Duration::from_secs(60),
    ));
    LoadedPlugin {
        manifest: manifest(&plugin_text(id, rest)),
        origin: Origin::Installed,
        backend: Ok(PluginBackend::Code(runtime)),
        icons: Vec::new(),
        notes: Vec::new(),
    }
}

/// Keeps the paused clock still while held: SQLite answers from its own
/// thread, and a paused clock with nothing else to run would jump to the
/// next timer.
struct Frozen {
    _release: std::sync::mpsc::Sender<()>,
}

fn freeze() -> Frozen {
    let (tx, rx) = std::sync::mpsc::channel::<()>();
    tokio::task::spawn_blocking(move || {
        let _ = rx.recv();
    });
    Frozen { _release: tx }
}

struct Fx {
    _tmp: TempDir,
    _frozen: Frozen,
    /// The monitor service's wall clock, which a test sets.
    clock: Arc<std::sync::Mutex<DateTime<Utc>>>,
    state: AppState,
}

/// The agent and intent services over a scripted harness.
fn agent_services(
    store: &Store,
    bus: &EventBus,
    deltas: &DeltaHub,
    tasks: &TaskScope,
    paths: &Paths,
    repo_coord: &RepoCoordinator,
) -> (AgentService, IntentService) {
    let harness = FakeHarness::scripted(vec![]);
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
        kicker: None,
        tasks: tasks.clone(),
    });
    (service, intents)
}

/// A daemon's state whose manager runs three ticket plugins, all synced
/// before this answers; `monitors` says whether the service is built. The
/// runtime's clock is paused for the whole test.
async fn fixture(monitors: bool) -> Fx {
    // Opened before pausing: the pool's connect has a timer of its own.
    let store = Store::open_in_memory()
        .await
        .unwrap_or_else(|e| panic!("the store did not open: {e}"));
    fixture_over(store, monitors).await
}

/// `fixture` over a store the caller opened (before the clock is paused).
async fn fixture_over(store: Store, monitors: bool) -> Fx {
    let tmp = TempDir::new().unwrap_or_else(|e| panic!("no temporary folder: {e}"));
    tokio::time::pause();
    let frozen = freeze();
    let clock = Arc::new(std::sync::Mutex::new(time("2026-12-05T08:00:00Z")));
    let clock_now = Arc::clone(&clock);
    let bus = EventBus::new(256);
    let deltas = DeltaHub::new();
    let tasks = TaskScope::new();
    let paths = Paths {
        home: tmp.path().join("home"),
    };
    paths
        .ensure_dirs()
        .unwrap_or_else(|e| panic!("no home: {e}"));
    let repo_coord = RepoCoordinator::new(store.clone(), paths.clone());
    let (service, intents) = agent_services(&store, &bus, &deltas, &tasks, &paths, &repo_coord);
    let plugins = PluginManager::start(
        store.clone(),
        bus.clone(),
        Arc::new(StaticSecrets(Default::default())),
        ticket_plugins(),
        ManagerConfig::default(),
    )
    .await
    .unwrap_or_else(|e| panic!("the manager did not start: {e}"));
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
        plugins.clone(),
        paths,
        tasks.clone(),
    );
    let monitors = monitors.then(|| {
        MonitorService::with_clock(
            store.clone(),
            bus.clone(),
            Arc::new(plugins.clone()),
            Arc::new(move || {
                *clock_now
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
            }),
        )
    });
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
        monitors,
        tasks,
        token: Arc::from(TOKEN),
        instance_id: Arc::from("test-instance"),
        ws_clients: Arc::new(std::sync::atomic::AtomicUsize::new(0)),
        started_at: std::time::Instant::now(),
    };
    synced(Fx {
        _tmp: tmp,
        _frozen: frozen,
        clock,
        state,
    })
    .await
}

/// Three plugins: `tracker` (two tickets and the monitor it ships), `other`
/// (one ticket) and `plain` (no ticket, and no reference field).
fn ticket_plugins() -> Vec<LoadedPlugin> {
    vec![
        loaded(
            "tracker",
            &format!("{TICKETS}{SHIPPED}"),
            Tickets(vec![
                (
                    "b1",
                    json!({"status": "open", "ref": "ref-1"}),
                    "2026-11-03T10:00:00Z",
                ),
                (
                    "d1",
                    json!({"status": "closed", "ref": "ref-2"}),
                    "2026-11-05T10:00:00Z",
                ),
            ]),
        ),
        loaded(
            "other",
            TICKETS,
            Tickets(vec![(
                "a2",
                json!({"status": "reopened", "ref": "ref-3"}),
                "2026-11-04T10:00:00Z",
            )]),
        ),
        loaded("plain", PLAIN_TICKETS, Tickets(vec![])),
    ]
}

/// `fx` once each plugin is on and has synced.
async fn synced(fx: Fx) -> Fx {
    // A plugin syncs once it is turned on; wait for each one's first sync.
    for id in ["tracker", "other", "plain"] {
        let (status, body) = fx.post(&format!("/v1/plugins/{id}/enable")).await;
        assert_eq!(status, StatusCode::OK, "{body}");
    }
    // A sync that changes nothing publishes no event: read the statuses,
    // letting the runtime run between reads (the clock stays paused).
    for _ in 0..TURNS {
        let (_, plugins) = fx.get("/v1/plugins").await;
        let all_synced = plugins.as_array().is_some_and(|all| {
            all.len() == 3
                && all
                    .iter()
                    .all(|p| !p["resources"][0]["last_ok_at"].is_null())
        });
        if all_synced {
            return fx;
        }
        tokio::task::yield_now().await;
    }
    panic!("the plugins did not sync");
}

impl Fx {
    /// One request with the token; the answer's status and body (`Null` for
    /// none, the text for a body that is not JSON).
    async fn call(&self, method: Method, uri: &str, body: Option<String>) -> (StatusCode, Value) {
        let req = Request::builder()
            .method(method)
            .uri(uri)
            .header(header::AUTHORIZATION, format!("Bearer {TOKEN}"))
            .header(header::HOST, "127.0.0.1")
            .header(header::CONTENT_TYPE, "application/json")
            .body(body.map_or_else(Body::empty, Body::from))
            .unwrap_or_else(|e| panic!("a request did not build: {e}"));
        let resp = router(self.state.clone())
            .oneshot(req)
            .await
            .unwrap_or_else(|e| panic!("the router failed: {e}"));
        let status = resp.status();
        let bytes = resp
            .into_body()
            .collect()
            .await
            .unwrap_or_else(|e| panic!("no body: {e}"))
            .to_bytes();
        let text = String::from_utf8_lossy(&bytes).into_owned();
        let json = if text.is_empty() {
            Value::Null
        } else {
            serde_json::from_str(&text).unwrap_or(Value::String(text))
        };
        (status, json)
    }

    async fn get(&self, uri: &str) -> (StatusCode, Value) {
        self.call(Method::GET, uri, None).await
    }

    async fn send(&self, method: Method, uri: &str, body: Value) -> (StatusCode, Value) {
        self.call(method, uri, Some(body.to_string())).await
    }

    async fn post(&self, uri: &str) -> (StatusCode, Value) {
        self.call(Method::POST, uri, None).await
    }

    /// Makes a monitor through the route and answers it.
    async fn make(&self, body: Value) -> Value {
        let (status, made) = self.send(Method::POST, "/v1/monitors", body).await;
        assert_eq!(status, StatusCode::CREATED, "{made}");
        made
    }
}

/// `text` with every byte that is not a letter or a digit as `%XX`.
fn encoded(text: &str) -> String {
    text.bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() {
                char::from(b).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect()
}

fn open_tickets() -> Value {
    json!({
        "label": "Open tickets",
        "target": {"by": "resource", "plugin_id": "tracker", "resource": "ticket"},
        "filter": {"status": ["open"]},
        "kind": "each",
        "level": "warn",
    })
}

/// An hour after the service's clock.
fn in_an_hour(fx: &Fx) -> String {
    let now = *fx
        .clock
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    (now + chrono::TimeDelta::hours(1)).to_rfc3339()
}

fn field<'a>(value: &'a Value, key: &str) -> &'a Value {
    value
        .get(key)
        .unwrap_or_else(|| panic!("no {key} in {value}"))
}

fn id_of(value: &Value) -> String {
    field(value, "id")
        .as_str()
        .unwrap_or_else(|| panic!("no text id in {value}"))
        .to_owned()
}

#[tokio::test]
async fn a_persons_monitor_is_made_read_changed_muted_and_deleted_through_the_routes() {
    let fx = fixture(true).await;

    // The plugin's own monitor is listed first, off.
    let (status, list) = fx.get("/v1/monitors").await;
    assert_eq!(status, StatusCode::OK, "{list}");
    assert_eq!(list.as_array().map(Vec::len), Some(1), "{list}");
    assert_eq!(list[0]["id"], "tracker:waiting");
    assert_eq!(list[0]["enabled"], false);

    // A person's is made enabled and evaluated: b1 is the one open ticket.
    let made = fx.make(open_tickets()).await;
    let id = id_of(&made);
    assert!(
        id.parse::<uuid::Uuid>().is_ok(),
        "the id is not a UUID: {id}"
    );
    assert_eq!(made["enabled"], true);
    assert_eq!(made["open_alerts"], 1, "{made}");
    assert_eq!(made["state"], "warn", "{made}");
    assert!(!made["evaluated_at"].is_null(), "{made}");
    assert_eq!(made["origin"]["kind"], "user");

    let (_, list) = fx.get("/v1/monitors").await;
    let ids: Vec<&str> = list
        .as_array()
        .map(|a| a.iter().filter_map(|m| m["id"].as_str()).collect())
        .unwrap_or_default();
    assert_eq!(ids, ["tracker:waiting", id.as_str()]);
    let (_, only) = fx.get("/v1/monitors?plugin=tracker").await;
    assert_eq!(only.as_array().map(Vec::len), Some(1), "{only}");
    let (status, one) = fx.get(&format!("/v1/monitors/{id}")).await;
    assert_eq!((status, &one), (StatusCode::OK, &made));
    let (status, one) = fx.get("/v1/monitors/tracker:waiting").await;
    assert_eq!(status, StatusCode::OK, "{one}");
    assert_eq!(one["origin"]["kind"], "plugin");

    // A change of its label (the whole monitor is sent again).
    let mut changed = open_tickets();
    changed["label"] = json!("Tickets still open");
    let (status, updated) = fx
        .send(Method::PUT, &format!("/v1/monitors/{id}"), changed)
        .await;
    assert_eq!(status, StatusCode::OK, "{updated}");
    assert_eq!(updated["label"], "Tickets still open");
    assert_eq!(updated["id"], id.as_str());

    // A mute until a time, then off, then for ever.
    let until = in_an_hour(&fx);
    let (status, muted) = fx
        .send(
            Method::POST,
            &format!("/v1/monitors/{id}/mute"),
            json!({"until": until}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{muted}");
    assert_eq!(muted["muted"], true);
    assert!(!muted["muted_until"].is_null(), "{muted}");
    let (_, read) = fx.get(&format!("/v1/monitors/{id}")).await;
    assert_eq!(read["muted"], true);
    let (status, unmuted) = fx.post(&format!("/v1/monitors/{id}/unmute")).await;
    assert_eq!(status, StatusCode::OK, "{unmuted}");
    assert_eq!(unmuted["muted"], false);
    let (status, forever) = fx
        .send(Method::POST, &format!("/v1/monitors/{id}/mute"), json!({}))
        .await;
    assert_eq!(status, StatusCode::OK, "{forever}");
    assert_eq!(forever["muted"], true);
    assert!(forever["muted_until"].is_null(), "{forever}");

    // A plugin's monitor is turned on and off, never changed or deleted.
    let (status, on) = fx.post("/v1/monitors/tracker:waiting/enable").await;
    assert_eq!(status, StatusCode::OK, "{on}");
    assert_eq!(on["enabled"], true);
    assert_eq!(on["open_alerts"], 1, "{on}");
    let (status, off) = fx.post("/v1/monitors/tracker:waiting/disable").await;
    assert_eq!(status, StatusCode::OK, "{off}");
    assert_eq!(off["enabled"], false);
    assert_eq!(off["open_alerts"], 0, "{off}");

    // Deleted: 204 with no body, then it is gone.
    let (status, body) = fx
        .call(Method::DELETE, &format!("/v1/monitors/{id}"), None)
        .await;
    assert_eq!((status, body), (StatusCode::NO_CONTENT, Value::Null));
    let (status, again) = fx
        .call(Method::DELETE, &format!("/v1/monitors/{id}"), None)
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{again}");
    assert_eq!(again["error"], "monitor_not_found");
    let (_, list) = fx.get("/v1/monitors").await;
    assert_eq!(list.as_array().map(Vec::len), Some(1), "{list}");
}

/// A request and the answer it must get.
struct Refusal {
    method: Method,
    path: String,
    body: Option<String>,
    status: StatusCode,
    code: &'static str,
    /// The whole sentence, or the start of one that names a field.
    message: &'static str,
    whole: bool,
}

fn refusal(
    method: Method,
    path: &str,
    body: Option<Value>,
    status: StatusCode,
    code: &'static str,
    message: &'static str,
) -> Refusal {
    Refusal {
        method,
        path: path.to_owned(),
        body: body.map(|b| b.to_string()),
        status,
        code,
        message,
        whole: true,
    }
}

/// `open_tickets()` with `key` set to `value`.
fn with(key: &str, value: Value) -> Value {
    let mut body = open_tickets();
    body[key] = value;
    body
}

fn monitor_refusals() -> Vec<Refusal> {
    use StatusCode as S;
    let post = |body: Value, message: &'static str| {
        refusal(
            Method::POST,
            "/v1/monitors",
            Some(body),
            S::BAD_REQUEST,
            "invalid_monitor",
            message,
        )
    };
    let mut cases = vec![
        post(
            with("label", json!(MARKER.repeat(15))),
            "the label must be 1 to 128 characters with no hidden characters",
        ),
        post(
            with(
                "target",
                json!({"by": "resource", "plugin_id": "tracker", "resource": MARKER}),
            ),
            "the monitor names a resource that no plugin declares",
        ),
        post(
            with("target", json!({"by": "shape", "shape": MARKER})),
            "the monitor names a shape this daemon does not know",
        ),
        post(
            {
                let mut body = with("target", json!({"by": "shape", "shape": "ticket"}));
                body["filter"] = json!({ MARKER: ["x"] });
                body
            },
            "a filter on a shape names roles: one key is not a role",
        ),
        post(
            with("level", Value::Null),
            "an each monitor needs a level, warn or alert",
        ),
        post(
            with("message", json!(format!("{{{MARKER}}} is open"))),
            "a message names a key the resource does not declare",
        ),
        post(
            with("hold_secs", json!(90)),
            "for is a span: 1 to 9999 followed by m, h, d or w",
        ),
    ];
    // A filter that does not fit names its field, never what it was given:
    // not a field's value, not a field or a condition the client made up.
    for filter in [
        json!({"ref": 7}),
        json!({"ref": {"contains": [MARKER]}}),
        json!({"ref": {MARKER: "x"}}),
        json!({ MARKER: ["x"] }),
    ] {
        cases.push(Refusal {
            message: "the filter is not valid: ",
            whole: false,
            ..post(with("filter", filter), "")
        });
    }
    cases
}

fn body_refusals() -> Vec<Refusal> {
    use StatusCode as S;
    let raw = |method: Method, path: &str, body: String, code: &'static str, message| Refusal {
        method,
        path: path.to_owned(),
        body: Some(body),
        status: S::BAD_REQUEST,
        code,
        message,
        whole: true,
    };
    let not_a_monitor = "the body is not a monitor: it has a key a monitor does not take, or \
                         lacks or mistypes one it needs";
    vec![
        // `on_alert` arrives with the prompt-based operations.
        raw(
            Method::POST,
            "/v1/monitors",
            with("on_alert", json!(MARKER)).to_string(),
            "invalid_monitor",
            not_a_monitor,
        ),
        raw(
            Method::POST,
            "/v1/monitors",
            with("level", json!(MARKER)).to_string(),
            "invalid_monitor",
            not_a_monitor,
        ),
        raw(
            Method::PUT,
            "/v1/monitors/anything",
            with(MARKER, json!(1)).to_string(),
            "invalid_monitor",
            not_a_monitor,
        ),
        raw(
            Method::POST,
            "/v1/monitors",
            format!("{MARKER} {{"),
            "bad_request",
            "the body is not JSON",
        ),
        raw(
            Method::POST,
            "/v1/monitors/anything/mute",
            json!({"until": MARKER}).to_string(),
            "invalid_mute",
            "the body must be {} or {\"until\": \"<a time in RFC 3339>\"}",
        ),
        raw(
            Method::POST,
            "/v1/monitors/anything/mute",
            json!({ MARKER: 1 }).to_string(),
            "invalid_mute",
            "the body must be {} or {\"until\": \"<a time in RFC 3339>\"}",
        ),
        raw(
            Method::POST,
            &format!("/v1/alerts/{ALERT}/mute"),
            format!("{MARKER} {{"),
            "bad_request",
            "the body is not JSON",
        ),
    ]
}

/// An alert id no alert has.
const ALERT: &str = "7d2e4b90-3c1a-4f86-b5e7-9a0c2d4e6f18";

fn missing_refusals() -> Vec<Refusal> {
    use StatusCode as S;
    let gone = |method: Method, path: String, body: Option<Value>| {
        refusal(
            method,
            &path,
            body,
            S::NOT_FOUND,
            "monitor_not_found",
            "no such monitor",
        )
    };
    let no_alert = |path: &str, body: Option<Value>| {
        refusal(
            Method::POST,
            path,
            body,
            S::NOT_FOUND,
            "alert_not_found",
            "no such alert",
        )
    };
    let editable = |method: Method, path: &str, body: Option<Value>| {
        refusal(
            method,
            path,
            body,
            S::CONFLICT,
            "monitor_not_editable",
            "a monitor a plugin ships cannot be changed or deleted: turn it on or off, or mute it",
        )
    };
    vec![
        gone(Method::GET, format!("/v1/monitors/{MARKER}"), None),
        gone(
            Method::PUT,
            format!("/v1/monitors/{MARKER}"),
            Some(open_tickets()),
        ),
        gone(Method::DELETE, format!("/v1/monitors/{MARKER}"), None),
        gone(Method::POST, format!("/v1/monitors/{MARKER}/enable"), None),
        gone(Method::POST, format!("/v1/monitors/{MARKER}/disable"), None),
        gone(
            Method::POST,
            format!("/v1/monitors/{MARKER}/mute"),
            Some(json!({})),
        ),
        gone(Method::POST, format!("/v1/monitors/{MARKER}/unmute"), None),
        no_alert(&format!("/v1/alerts/{ALERT}/mute"), Some(json!({}))),
        no_alert(&format!("/v1/alerts/{ALERT}/unmute"), None),
        editable(
            Method::PUT,
            "/v1/monitors/tracker:waiting",
            Some(open_tickets()),
        ),
        editable(Method::DELETE, "/v1/monitors/tracker:waiting", None),
        refusal(
            Method::POST,
            "/v1/monitors/tracker:waiting/mute",
            Some(json!({"until": "2020-01-01T00:00:00Z"})),
            S::BAD_REQUEST,
            "invalid_mute",
            "a mute ends at a time in the future",
        ),
        refusal(
            Method::POST,
            &format!("/v1/alerts/{MARKER}/mute"),
            Some(json!({})),
            S::BAD_REQUEST,
            "bad_request",
            "invalid alert id",
        ),
    ]
}

fn query_refusals() -> Vec<Refusal> {
    use StatusCode as S;
    let get = |path: String, code: &'static str, message: &'static str| {
        refusal(Method::GET, &path, None, S::BAD_REQUEST, code, message)
    };
    let long = "x".repeat(4097);
    let big_filter = encoded(&json!({"status": [long]}).to_string());
    vec![
        get(
            format!("/v1/alerts?state={MARKER}"),
            "bad_request",
            "unknown alert state",
        ),
        get(
            format!("/v1/alerts?limit={MARKER}"),
            "bad_request",
            "limit must be a whole number",
        ),
        get(
            format!("/v1/alerts?before={MARKER}"),
            "bad_request",
            "invalid alert id",
        ),
        get(
            "/v1/alerts?state=open&state=all".to_owned(),
            "bad_request",
            "a key of the query is given twice",
        ),
        get(
            format!("/v1/alerts?monitor={}", "m".repeat(4097)),
            "bad_request",
            "a value of the query is longer than 4 KiB",
        ),
        get("/v1/records".to_owned(), "bad_request", "shape is required"),
        get(
            format!("/v1/records?shape={MARKER}"),
            "invalid_shape",
            "no such shape",
        ),
        get(
            "/v1/records?shape=ticket&sort=".to_owned() + MARKER,
            "invalid_sort",
            "sort is title, title:desc, updated_at or updated_at:desc",
        ),
        get(
            "/v1/records?shape=ticket&sort=title&sort=title".to_owned(),
            "bad_request",
            "a key of the query is given twice",
        ),
        get(
            format!("/v1/records?shape=ticket&limit={MARKER}"),
            "bad_request",
            "limit must be a whole number",
        ),
        get(
            format!(
                "/v1/records?shape=ticket&filter={}",
                encoded(&format!("{MARKER} {{"))
            ),
            "invalid_filter",
            "the filter is not valid JSON",
        ),
        get(
            format!("/v1/records?shape=ticket&filter={big_filter}"),
            "invalid_filter",
            "the filter is longer than 4096 bytes",
        ),
        get(
            format!(
                "/v1/records?shape=ticket&filter={}",
                encoded(&json!({ MARKER: ["x"] }).to_string())
            ),
            "invalid_filter",
            "a filter on a shape names roles: one key is not a role",
        ),
    ]
}

#[tokio::test]
async fn every_refusal_has_its_status_code_and_sentence() {
    let fx = fixture(true).await;
    let mut cases = monitor_refusals();
    cases.extend(body_refusals());
    cases.extend(missing_refusals());
    cases.extend(query_refusals());
    for case in cases {
        let what = format!("{} {}", case.method, case.path);
        let (status, body) = fx.call(case.method, &case.path, case.body).await;
        assert_eq!(status, case.status, "{what}: {body}");
        assert_eq!(body["error"], case.code, "{what}: {body}");
        let message = body["message"].as_str().unwrap_or_default();
        if case.whole {
            assert_eq!(message, case.message, "{what}");
        } else {
            assert!(message.starts_with(case.message), "{what}: {message}");
        }
        assert!(
            !message.contains(MARKER),
            "{what} quotes what the request sent: {message}"
        );
    }

    // A body over 16 KiB is refused by the route's own limit.
    let mut big = open_tickets();
    big["label"] = json!("x".repeat(17 * 1024));
    let (status, body) = fx.send(Method::POST, "/v1/monitors", big).await;
    assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE, "{body}");
    assert_eq!(body["error"], "payload_too_large");
    let mut big = open_tickets();
    big["label"] = json!("x".repeat(17 * 1024));
    let (status, _) = fx.send(Method::PUT, "/v1/monitors/anything", big).await;
    assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE);
}

#[tokio::test]
async fn a_daemon_that_holds_200_monitors_refuses_the_201st() {
    let fx = fixture(true).await;
    let now: DateTime<Utc> = time("2026-12-05T08:00:00Z");
    let spec: smithagents_core::monitor::NewMonitor = serde_json::from_value(open_tickets())
        .unwrap_or_else(|e| panic!("the spec did not parse: {e}"));
    for n in 0..200 {
        let stored = StoredMonitor {
            id: format!("00000000-0000-4000-8000-{n:012}"),
            spec: spec.clone(),
            created_at: now,
            updated_at: now,
        };
        fx.state
            .store
            .insert_user_monitor(&stored)
            .await
            .unwrap_or_else(|e| panic!("a monitor was not stored: {e}"));
    }
    let (status, body) = fx.send(Method::POST, "/v1/monitors", open_tickets()).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["error"], "monitor_limit");
    assert_eq!(body["message"], "this daemon already has 200 monitors");
}

#[tokio::test]
async fn the_alerts_list_defaults_to_open_and_pages_by_before() {
    let fx = fixture(true).await;
    // Both tickets of the tracker alert: b1 is open, d1 closed.
    let mut both = open_tickets();
    both["filter"] = json!({"status": ["open", "closed"]});
    let made = fx.make(both).await;
    let id = id_of(&made);
    assert_eq!(made["open_alerts"], 2, "{made}");

    // `state` defaults to open.
    let (status, open) = fx.get("/v1/alerts").await;
    assert_eq!(status, StatusCode::OK, "{open}");
    let open = open.as_array().cloned().unwrap_or_default();
    assert_eq!(open.len(), 2);
    assert!(open.iter().all(|a| a["state"] == "open"));
    assert!(open.iter().all(|a| a["monitor_id"] == id.as_str()));

    // One at a time, newest first, each page after the one before it.
    let (_, first) = fx.get("/v1/alerts?limit=1").await;
    assert_eq!(first.as_array().map(Vec::len), Some(1), "{first}");
    let first_id = id_of(&first[0]);
    assert_eq!(first_id, id_of(&open[0]));
    let (_, second) = fx
        .get(&format!("/v1/alerts?limit=1&before={first_id}"))
        .await;
    assert_eq!(second.as_array().map(Vec::len), Some(1), "{second}");
    assert_eq!(id_of(&second[0]), id_of(&open[1]));
    let (_, last) = fx
        .get(&format!("/v1/alerts?limit=1&before={}", id_of(&second[0])))
        .await;
    assert_eq!(last, json!([]));

    // An alert is muted and unmuted on its own.
    let (status, muted) = fx
        .send(
            Method::POST,
            &format!("/v1/alerts/{first_id}/mute"),
            json!({}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{muted}");
    assert_eq!(muted["muted"], true);
    assert_eq!(id_of(&muted), first_id);
    let (status, unmuted) = fx.post(&format!("/v1/alerts/{first_id}/unmute")).await;
    assert_eq!(status, StatusCode::OK, "{unmuted}");
    assert_eq!(unmuted["muted"], false);

    // The closed ticket stops matching: its alert recovers.
    let mut only_open = open_tickets();
    only_open["filter"] = json!({"status": ["open"]});
    let (status, _) = fx
        .send(Method::PUT, &format!("/v1/monitors/{id}"), only_open)
        .await;
    assert_eq!(status, StatusCode::OK);
    let (_, recovered) = fx.get("/v1/alerts?state=recovered").await;
    assert_eq!(recovered.as_array().map(Vec::len), Some(1), "{recovered}");
    assert_eq!(recovered[0]["state"], "recovered");
    let (_, all) = fx.get("/v1/alerts?state=all").await;
    assert_eq!(all.as_array().map(Vec::len), Some(2), "{all}");
    let (_, open) = fx.get("/v1/alerts?state=open").await;
    assert_eq!(open.as_array().map(Vec::len), Some(1), "{open}");
    let (_, of_it) = fx.get(&format!("/v1/alerts?state=all&monitor={id}")).await;
    assert_eq!(of_it.as_array().map(Vec::len), Some(2), "{of_it}");
    let (_, of_none) = fx.get("/v1/alerts?state=all&monitor=tracker:waiting").await;
    assert_eq!(of_none, json!([]));
}

fn record_ids(answer: &Value) -> Vec<String> {
    answer["records"]
        .as_array()
        .map(|records| {
            records
                .iter()
                .map(|r| {
                    format!(
                        "{}:{}",
                        r["plugin_id"].as_str().unwrap_or_default(),
                        r["item"]["id"].as_str().unwrap_or_default()
                    )
                })
                .collect()
        })
        .unwrap_or_default()
}

#[tokio::test]
async fn records_by_shape_answers_sorted_limited_and_says_what_it_left_out() {
    // It needs no monitors service.
    let fx = fixture(false).await;

    // Newest first by default; two of three, so there are more.
    let (status, two) = fx.get("/v1/records?shape=ticket&limit=2").await;
    assert_eq!(status, StatusCode::OK, "{two}");
    assert_eq!(record_ids(&two), ["tracker:d1", "other:a2"]);
    assert_eq!(two["more"], true);
    assert_eq!(two["left_out"], json!([]));

    let (_, all) = fx.get("/v1/records?shape=ticket&sort=updated_at").await;
    assert_eq!(record_ids(&all), ["tracker:b1", "other:a2", "tracker:d1"]);
    assert_eq!(all["more"], false);
    let (_, by_title) = fx.get("/v1/records?shape=ticket&sort=title").await;
    assert_eq!(
        record_ids(&by_title),
        ["other:a2", "tracker:b1", "tracker:d1"]
    );
    let (_, by_title_desc) = fx.get("/v1/records?shape=ticket&sort=title:desc").await;
    assert_eq!(
        record_ids(&by_title_desc),
        ["tracker:d1", "tracker:b1", "other:a2"]
    );

    // A filter on roles: categories become each resource's own values, and
    // the plugin with no reference field is named.
    let filter =
        encoded(&json!({"status": ["todo"], "reference": {"contains": "ref"}}).to_string());
    let (status, filtered) = fx
        .get(&format!(
            "/v1/records?shape=ticket&sort=updated_at&filter={filter}"
        ))
        .await;
    assert_eq!(status, StatusCode::OK, "{filtered}");
    assert_eq!(record_ids(&filtered), ["tracker:b1", "other:a2"]);
    assert_eq!(filtered["more"], false);
    let left_out = filtered["left_out"].as_array().cloned().unwrap_or_default();
    assert_eq!(left_out.len(), 1, "{filtered}");
    assert_eq!(left_out[0]["plugin_id"], "plain");
    assert_eq!(left_out[0]["reason"], "it has no reference field");

    // A condition a resource cannot take is not a refusal: the resource is
    // left out, with a reason that quotes nothing the client sent.
    for condition in [
        json!({ MARKER: "x" }),
        json!({"contains": [MARKER]}),
        json!(MARKER),
    ] {
        let filter = encoded(&json!({ "reference": condition }).to_string());
        let (status, answer) = fx
            .get(&format!("/v1/records?shape=ticket&filter={filter}"))
            .await;
        assert_eq!(status, StatusCode::OK, "{answer}");
        assert_eq!(answer["left_out"].as_array().map(Vec::len), Some(3));
        assert!(!answer.to_string().contains(MARKER), "{answer}");
    }

    // Another shape has no records, and the limit is held to 200.
    let (status, none) = fx.get("/v1/records?shape=change&limit=9999").await;
    assert_eq!(status, StatusCode::OK, "{none}");
    assert_eq!(none["records"], json!([]));
}

#[tokio::test]
async fn a_failure_reading_the_monitors_leaves_the_rest_of_the_catalog() {
    let logs = common::logs::logs();
    // A store in files, so the test can break one table of its own database.
    let dir = TempDir::new().unwrap_or_else(|e| panic!("no temporary folder: {e}"));
    let db = dir.path().join("s.db");
    let store = Store::open(&db)
        .await
        .unwrap_or_else(|e| panic!("the store did not open: {e}"));
    let raw = SqlitePool::connect_with(SqliteConnectOptions::new().filename(&db))
        .await
        .unwrap_or_else(|e| panic!("a raw connection did not open: {e}"));
    let fx = fixture_over(store, true).await;
    let (status, whole) = fx.get("/v1/catalog").await;
    assert_eq!(status, StatusCode::OK, "{whole}");
    assert!(!whole["monitors"].as_array().is_none_or(Vec::is_empty));

    // The open alerts can no longer be read: so the monitors cannot be.
    sqlx::query("DROP TABLE alerts")
        .execute(&raw)
        .await
        .unwrap_or_else(|e| panic!("the table was not dropped: {e}"));
    let (status, monitors) = fx.get("/v1/monitors").await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{monitors}");
    // The route's own line has the class, and nothing of the store's text.
    assert!(!logs
        .lines_with(&["reason=database", "a monitor request failed in the store"])
        .is_empty());
    assert!(logs
        .lines_with(&["a monitor request failed in the store", "no such table"])
        .is_empty());

    let (status, catalog) = fx.get("/v1/catalog").await;
    assert_eq!(status, StatusCode::OK, "{catalog}");
    assert_eq!(catalog["monitors"], json!([]));
    // Every other part of the catalog is as it was.
    let mut left = catalog.clone();
    let mut before = whole.clone();
    left["monitors"] = Value::Null;
    before["monitors"] = Value::Null;
    assert_eq!(left, before);
    // The failure is logged by its class, never by the store's text.
    assert!(!logs
        .lines_with(&["reason=database", "the catalog could not read the monitors"])
        .is_empty());
}

#[tokio::test]
async fn the_catalog_carries_the_monitors_and_a_daemon_without_the_service_answers_503() {
    let fx = fixture(true).await;
    let made = fx.make(open_tickets()).await;
    let (status, catalog) = fx.get("/v1/catalog").await;
    assert_eq!(status, StatusCode::OK, "{catalog}");
    let ids: Vec<&str> = catalog["monitors"]
        .as_array()
        .map(|a| a.iter().filter_map(|m| m["id"].as_str()).collect())
        .unwrap_or_default();
    assert_eq!(ids, ["tracker:waiting", id_of(&made).as_str()]);

    // The same daemon without the service (the clock can be paused once).
    let mut bare = fx;
    bare.state.monitors = None;
    let (status, catalog) = bare.get("/v1/catalog").await;
    assert_eq!(status, StatusCode::OK, "{catalog}");
    assert_eq!(catalog["monitors"], json!([]));
    let calls = [
        (Method::GET, "/v1/monitors".to_owned(), None),
        (
            Method::POST,
            "/v1/monitors".to_owned(),
            Some(open_tickets()),
        ),
        (Method::GET, "/v1/monitors/tracker:waiting".to_owned(), None),
        (
            Method::PUT,
            "/v1/monitors/tracker:waiting".to_owned(),
            Some(open_tickets()),
        ),
        (
            Method::DELETE,
            "/v1/monitors/tracker:waiting".to_owned(),
            None,
        ),
        (
            Method::POST,
            "/v1/monitors/tracker:waiting/enable".to_owned(),
            None,
        ),
        (
            Method::POST,
            "/v1/monitors/tracker:waiting/disable".to_owned(),
            None,
        ),
        (
            Method::POST,
            "/v1/monitors/tracker:waiting/mute".to_owned(),
            Some(json!({})),
        ),
        (
            Method::POST,
            "/v1/monitors/tracker:waiting/unmute".to_owned(),
            None,
        ),
        (Method::GET, "/v1/alerts".to_owned(), None),
        (
            Method::POST,
            format!("/v1/alerts/{ALERT}/mute"),
            Some(json!({})),
        ),
        (Method::POST, format!("/v1/alerts/{ALERT}/unmute"), None),
    ];
    for (method, path, body) in calls {
        let what = format!("{method} {path}");
        let (status, body) = bare.call(method, &path, body.map(|b| b.to_string())).await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{what}: {body}");
        assert_eq!(body["error"], "monitors_unavailable", "{what}");
        assert_eq!(
            body["message"], "this daemon does not run monitors",
            "{what}"
        );
    }
}

#[tokio::test]
async fn a_store_that_fails_answers_a_fixed_sentence_never_the_stores_own() {
    let fx = fixture(true).await;
    fx.state.store.close().await;
    for (method, path) in [
        (Method::GET, "/v1/monitors"),
        (Method::GET, "/v1/monitors/tracker:waiting"),
        (Method::GET, "/v1/alerts"),
        (Method::GET, "/v1/records?shape=ticket"),
    ] {
        let what = format!("{method} {path}");
        let (status, body) = fx.call(method, path, None).await;
        assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{what}: {body}");
        assert_eq!(body["error"], "internal", "{what}");
        assert_eq!(body["message"], "internal error", "{what}");
    }
}

#[tokio::test]
async fn a_write_while_the_store_fails_answers_the_fixed_sentence_too() {
    let fx = fixture(true).await;
    fx.state.store.close().await;
    let calls = [
        (Method::POST, "/v1/monitors", Some(open_tickets())),
        (Method::PUT, "/v1/monitors/anything", Some(open_tickets())),
        (Method::DELETE, "/v1/monitors/anything", None),
        (Method::POST, "/v1/monitors/tracker:waiting/enable", None),
        (Method::POST, "/v1/monitors/tracker:waiting/disable", None),
        (
            Method::POST,
            "/v1/monitors/tracker:waiting/mute",
            Some(json!({})),
        ),
        (Method::POST, "/v1/monitors/tracker:waiting/unmute", None),
    ];
    for (method, path, body) in calls {
        let what = format!("{method} {path}");
        let (status, body) = fx.call(method, path, body.map(|b| b.to_string())).await;
        assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{what}: {body}");
        assert_eq!(body["error"], "internal", "{what}");
        assert_eq!(body["message"], "internal error", "{what}");
    }
}

#[test]
fn a_monitor_error_never_carries_the_stores_text_but_keeps_it_as_its_source() {
    let e = MonitorError::Store(StoreError::Corrupt(MARKER.to_owned()));
    assert_eq!(e.message(), "internal error");
    assert_eq!(e.to_string(), "internal error");
    assert!(!format!("{e:?}{e}").is_empty());
    assert!(std::error::Error::source(&e).is_some());
}

#[tokio::test]
async fn a_mute_with_no_body_is_for_ever_and_a_body_that_is_not_json_is_refused() {
    let fx = fixture(true).await;
    let made = fx.make(open_tickets()).await;
    let id = id_of(&made);

    // An empty body reads as `{}`.
    let (status, muted) = fx.post(&format!("/v1/monitors/{id}/mute")).await;
    assert_eq!(status, StatusCode::OK, "{muted}");
    assert_eq!(muted["muted"], true);
    assert!(muted["muted_until"].is_null(), "{muted}");
    fx.post(&format!("/v1/monitors/{id}/unmute")).await;
    let (_, alerts) = fx.get("/v1/alerts").await;
    let alert = id_of(&alerts[0]);
    let (status, muted) = fx.post(&format!("/v1/alerts/{alert}/mute")).await;
    assert_eq!(status, StatusCode::OK, "{muted}");
    assert_eq!(muted["muted"], true);

    // A body that is there and is not JSON is still refused.
    let (status, refused) = fx
        .call(
            Method::POST,
            &format!("/v1/monitors/{id}/mute"),
            Some(MARKER.to_owned()),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{refused}");
    assert_eq!(refused["message"], "the body is not JSON");
}
