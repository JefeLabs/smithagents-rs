//! The sign-in routes over a service whose sources are a fake: no process
//! runs, no store is read. What the routes answer, refuse and announce.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use axum::body::Body;
use axum::http::{header, Method, Request, StatusCode};
use http_body_util::BodyExt;
use serde_json::{json, Value};
use smithagents_core::agent::AgentProgram;
use smithagents_core::event::EventKind;
use smithagents_core::program::HoldReason;
use smithagents_plugin_host::{CommandFinder, StaticSecrets};
use smithagents_server::api::{router, AppState};
use smithagents_server::events::{DeltaHub, EventBus};
use smithagents_server::feedback::FeedbackService;
use smithagents_server::harness::fake::FakeHarness;
use smithagents_server::intents::{IntentService, IntentServiceConfig};
use smithagents_server::paths::Paths;
use smithagents_server::plugins::{ManagerConfig, PluginManager};
use smithagents_server::program_hold::HoldRecord;
use smithagents_server::repo_coord::RepoCoordinator;
use smithagents_server::secrets::{AgentEnv, EnvRefusal, SecretsService, SkipFn};
use smithagents_server::service::{AgentService, AgentServiceConfig};
use smithagents_server::sign_ins::assignment::Assignment;
use smithagents_server::sign_ins::found::ExpectedSource;
use smithagents_server::sign_ins::record::SignInsRecord;
use smithagents_server::sign_ins::rows::{agents_row, AgentsFacts};
use smithagents_server::sign_ins::{Checked, RowPlan, SignInOptions, SignInService, SignInSources};
use smithagents_server::store::{Store, StoreError};
use smithagents_server::tasks::TaskScope;
use tempfile::TempDir;
use tokio::sync::broadcast;
use tower::ServiceExt;

const TOKEN: &str = "test-token-123";
/// The most a wait is given: an upper bound for a busy machine.
const PATIENCE: Duration = Duration::from_secs(10);

/// Sources with one agents row, whose check never answers, and a record
/// kept in memory.
struct FakeSources {
    checks: AtomicUsize,
    rows_asked: AtomicUsize,
    saves_fail: AtomicBool,
    /// A save waits for `release` once `saving` has been told it began.
    saves_wait: AtomicBool,
    saving: tokio::sync::Notify,
    release: tokio::sync::Notify,
    record: Mutex<SignInsRecord>,
    /// What the service asked about a turn or a hold, one word and the
    /// program each: no route asks any.
    asked: Mutex<Vec<String>>,
}

impl FakeSources {
    /// Writes down what was asked.
    fn ask(&self, what: &str, program: AgentProgram) {
        let mut asked = self.asked.lock().unwrap_or_else(PoisonError::into_inner);
        asked.push(format!("{what} {}", program.adapter()));
    }

    fn new() -> FakeSources {
        FakeSources {
            asked: Mutex::new(Vec::new()),
            checks: AtomicUsize::new(0),
            rows_asked: AtomicUsize::new(0),
            saves_fail: AtomicBool::new(false),
            saves_wait: AtomicBool::new(false),
            saving: tokio::sync::Notify::new(),
            release: tokio::sync::Notify::new(),
            record: Mutex::new(SignInsRecord::default()),
        }
    }

    /// How many checks started.
    fn total_calls(&self) -> usize {
        self.checks.load(Ordering::SeqCst)
    }

    fn fail_saves(&self) {
        self.saves_fail.store(true, Ordering::SeqCst);
    }
}

#[async_trait]
impl SignInSources for FakeSources {
    async fn rows(&self, _record: &SignInsRecord) -> Vec<RowPlan> {
        self.rows_asked.fetch_add(1, Ordering::SeqCst);
        vec![agents_row(&AgentsFacts {
            program: AgentProgram::ClaudeCode,
            label: "Claude Code",
            command: "claude",
            variables: Vec::new(),
            assignment: Assignment::default(),
            folder: None,
            hold: None,
            gone: false,
        })]
    }

    async fn check(
        &self,
        _row: &RowPlan,
        _record: &SignInsRecord,
        _options: &SignInOptions,
    ) -> Option<Checked> {
        self.checks.fetch_add(1, Ordering::SeqCst);
        std::future::pending::<()>().await;
        None
    }

    async fn agent_env(
        &self,
        _record: &SignInsRecord,
        _program: AgentProgram,
        _skip: &SkipFn<'_>,
    ) -> Result<AgentEnv, EnvRefusal> {
        Ok(AgentEnv::default())
    }

    async fn agent_env_plain(&self, _skip: &SkipFn<'_>) -> Result<AgentEnv, String> {
        Ok(AgentEnv::default())
    }

    async fn expected_source(
        &self,
        _record: &SignInsRecord,
        program: AgentProgram,
    ) -> ExpectedSource {
        self.ask("expected_source", program);
        ExpectedSource::Any
    }

    async fn assigned_digest(&self, _record: &SignInsRecord, program: AgentProgram) -> String {
        self.ask("assigned_digest", program);
        "e".repeat(64)
    }

    fn hold(&self, program: AgentProgram) -> Option<HoldRecord> {
        self.ask("hold", program);
        None
    }

    fn is_agent_provider(&self, _plugin_id: &str) -> bool {
        false
    }

    async fn set_hold_if(
        &self,
        program: AgentProgram,
        _read: Option<HoldRecord>,
        _reason: HoldReason,
        _under: String,
    ) -> Result<bool, StoreError> {
        self.ask("set_hold_if", program);
        Ok(false)
    }

    async fn lift_hold_if(
        &self,
        program: AgentProgram,
        _read: HoldRecord,
    ) -> Result<bool, StoreError> {
        self.ask("lift_hold_if", program);
        Ok(false)
    }

    async fn load(&self) -> SignInsRecord {
        self.record
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    async fn save(&self, record: &SignInsRecord) -> Result<(), StoreError> {
        if self.saves_wait.load(Ordering::SeqCst) {
            self.saving.notify_one();
            self.release.notified().await;
        }
        if self.saves_fail.load(Ordering::SeqCst) {
            return Err(StoreError::Conflict("made-up failure".to_owned()));
        }
        *self.record.lock().unwrap_or_else(PoisonError::into_inner) = record.clone();
        Ok(())
    }
}

struct Fx {
    _tmp: TempDir,
    state: AppState,
    fake: Arc<FakeSources>,
}

impl Fx {
    async fn new() -> Fx {
        let tmp = tempfile::tempdir().unwrap_or_else(|e| panic!("a temporary folder: {e}"));
        let store = Store::open_in_memory()
            .await
            .unwrap_or_else(|e| panic!("a store: {e}"));
        let bus = EventBus::new(64);
        let deltas = DeltaHub::new();
        let tasks = TaskScope::new();
        let paths = Paths {
            home: tmp.path().join("home"),
        };
        paths
            .ensure_dirs()
            .unwrap_or_else(|e| panic!("the home folder: {e}"));
        let repo_coord = RepoCoordinator::new(store.clone(), paths.clone());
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
        let plugins = PluginManager::start(
            store.clone(),
            bus.clone(),
            Arc::new(StaticSecrets(Default::default())),
            vec![],
            ManagerConfig::default(),
        )
        .await
        .unwrap_or_else(|e| panic!("a plugin manager: {e}"));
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
        let fake = Arc::new(FakeSources::new());
        let sign_ins = SignInService::new(fake.clone(), &bus, tasks.child_token());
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
            sign_ins: Some(sign_ins),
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
            fake,
        }
    }

    /// The answer to a request: the status and the body as JSON (`Null`
    /// when there is none).
    async fn call(&self, method: Method, uri: &str, body: Option<Value>) -> (StatusCode, Value) {
        let request = Request::builder()
            .method(method)
            .uri(uri)
            .header(header::HOST, "127.0.0.1")
            .header(header::AUTHORIZATION, format!("Bearer {TOKEN}"))
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(body.map(|v| v.to_string()).unwrap_or_default()))
            .unwrap_or_else(|e| panic!("a request: {e}"));
        let response = router(self.state.clone())
            .oneshot(request)
            .await
            .unwrap_or_else(|e| panic!("an answer: {e}"));
        let status = response.status();
        let bytes = response
            .into_body()
            .collect()
            .await
            .unwrap_or_else(|e| panic!("a body: {e}"))
            .to_bytes();
        if bytes.is_empty() {
            return (status, Value::Null);
        }
        let json = serde_json::from_slice(&bytes)
            .unwrap_or_else(|e| panic!("not JSON ({e}): {}", String::from_utf8_lossy(&bytes)));
        (status, json)
    }

    /// The events the bus carries from now on.
    fn events(&self) -> broadcast::Receiver<smithagents_core::event::Event> {
        self.state
            .bus
            .subscribe(None)
            .unwrap_or_else(|e| panic!("a subscription: {e}"))
            .live
    }
}

/// The kind of the next event, within [`PATIENCE`].
async fn next_kind(events: &mut broadcast::Receiver<smithagents_core::event::Event>) -> EventKind {
    tokio::time::timeout(PATIENCE, events.recv())
        .await
        .unwrap_or_else(|_| panic!("no event within {PATIENCE:?}"))
        .unwrap_or_else(|e| panic!("the bus ended: {e}"))
        .kind
}

fn error(code: &str, message: &str) -> Value {
    json!({"error": code, "message": message})
}

#[tokio::test]
async fn the_overview_is_answered_and_runs_nothing() {
    let fx = Fx::new().await;
    let (status, body) = fx.call(Method::GET, "/v1/sign-ins", None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["interval_mins"], 15);
    assert_eq!(body["sign_ins"][0]["id"], "agents:claude_code");
    // This fixture runs no loop, so the count holds by construction; the
    // daemon-level test in the client's `sign_ins.rs` pins "runs nothing".
    assert_eq!(fx.fake.total_calls(), 0);
}

#[tokio::test]
async fn a_check_is_accepted_with_no_body_and_its_rows_read_checking() {
    let fx = Fx::new().await;
    let (status, body) = fx
        .call(
            Method::POST,
            "/v1/sign-ins/check",
            Some(json!({"id": "agents:claude_code"})),
        )
        .await;
    assert_eq!((status, body), (StatusCode::ACCEPTED, Value::Null));
    let (_, overview) = fx.call(Method::GET, "/v1/sign-ins", None).await;
    assert_eq!(overview["sign_ins"][0]["checking"], true);
    let (status, _) = fx
        .call(Method::POST, "/v1/sign-ins/check", Some(json!({})))
        .await;
    assert_eq!(status, StatusCode::ACCEPTED);
}

#[tokio::test]
async fn each_refusal_has_its_code_and_repeats_nothing_sent() {
    let fx = Fx::new().await;
    let check_body = r#"the body must be {} or {"id": "<sign-in id>"}"#;
    for bad in [
        json!([]),
        json!({"id": null}),
        json!({"id": "x", "LEAK-5ecret": 1}),
        json!("LEAK-5ecret"),
    ] {
        assert_eq!(
            fx.call(Method::POST, "/v1/sign-ins/check", Some(bad)).await,
            (StatusCode::BAD_REQUEST, error("bad_request", check_body))
        );
    }
    assert_eq!(
        fx.call(
            Method::POST,
            "/v1/sign-ins/check",
            Some(json!({"id": "plugin:LEAK-5ecret"}))
        )
        .await,
        (
            StatusCode::NOT_FOUND,
            error("sign_in_not_found", "no sign-in by that id")
        )
    );
    let settings_body = r#"the body must be {"interval_mins": <minutes or null>}"#;
    for bad in [
        json!({}),
        json!({"interval_mins": "15"}),
        json!({"interval_mins": -5}),
        json!({"interval_mins": 15, "LEAK-5ecret": 0}),
    ] {
        assert_eq!(
            fx.call(Method::PUT, "/v1/sign-ins/settings", Some(bad))
                .await,
            (StatusCode::BAD_REQUEST, error("bad_request", settings_body))
        );
    }
    assert_eq!(
        fx.call(
            Method::PUT,
            "/v1/sign-ins/settings",
            Some(json!({"interval_mins": 7}))
        )
        .await,
        (
            StatusCode::BAD_REQUEST,
            error(
                "invalid_interval",
                "The interval is 5, 15, 30, 60, 240 or 1440 minutes, or null for only when asked."
            )
        )
    );
    fx.fake.fail_saves();
    assert_eq!(
        fx.call(
            Method::PUT,
            "/v1/sign-ins/settings",
            Some(json!({"interval_mins": 60}))
        )
        .await,
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            error("io_error", "The sign-in settings could not be saved.")
        )
    );
}

#[tokio::test]
async fn the_interval_is_set_and_announced() {
    let fx = Fx::new().await;
    // This stands for the baseline the daemon's loop takes at its start
    // (this fixture runs no loop): the first overview the service derives
    // is what a change is told from, and publishes nothing itself.
    fx.call(Method::GET, "/v1/sign-ins", None).await;
    let mut events = fx.events();
    assert_eq!(
        fx.call(
            Method::PUT,
            "/v1/sign-ins/settings",
            Some(json!({"interval_mins": null}))
        )
        .await,
        (StatusCode::NO_CONTENT, Value::Null)
    );
    let (_, overview) = fx.call(Method::GET, "/v1/sign-ins", None).await;
    assert_eq!(overview["interval_mins"], Value::Null);
    assert_eq!(next_kind(&mut events).await, EventKind::SignInsUpdated {});
}

#[tokio::test]
async fn a_client_that_gives_up_mid_save_cannot_cancel_it() {
    let fx = Fx::new().await;
    fx.fake.saves_wait.store(true, Ordering::SeqCst);
    // The request is abandoned (its future dropped) as soon as the save has
    // begun: the call is raced against the save's own notice, no fixed wait.
    let saving_began = tokio::select! {
        _ = fx.call(
            Method::PUT,
            "/v1/sign-ins/settings",
            Some(json!({"interval_mins": 60})),
        ) => false,
        () = fx.fake.saving.notified() => true,
    };
    assert!(saving_began, "the save finished while it was held");
    fx.fake.release.notify_one();
    let deadline = Instant::now() + PATIENCE;
    loop {
        let saved = fx
            .fake
            .record
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .interval_mins;
        if saved == Some(60) {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "the abandoned save never finished"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}
