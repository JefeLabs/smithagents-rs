//! The sign-in routes over a service whose sources are a fake: no process
//! runs, no store is read. What the routes answer, refuse and announce.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use axum::body::Body;
use axum::http::{header, Method, Request, StatusCode};
use http_body_util::BodyExt;
use serde_json::{json, Value};
use smithagents_core::agent::{AddSourceControl, Agent, AgentProgram, Isolation};
use smithagents_core::event::EventKind;
use smithagents_core::ids::{AgentId, RepoId};
use smithagents_core::program::HoldReason;
use smithagents_core::sign_ins::{SignIn, SignInChoice, SignInState};
use smithagents_plugin_host::{CommandFinder, Secret, StaticSecrets};
use smithagents_server::api::{router, AppState};
use smithagents_server::events::{DeltaHub, EventBus};
use smithagents_server::feedback::FeedbackService;
use smithagents_server::harness::fake::FakeHarness;
use smithagents_server::harness::HarnessEvent;
use smithagents_server::intents::{IntentService, IntentServiceConfig};
use smithagents_server::paths::Paths;
use smithagents_server::plugins::{ManagerConfig, PluginManager};
use smithagents_server::program_hold::HoldRecord;
use smithagents_server::programs::Unusable;
use smithagents_server::repo_coord::RepoCoordinator;
use smithagents_server::secrets::{
    AgentEnv, AgentEnvSource, EnvRefusal, GitCredential, HeldGit, SecretsService, SkipFn,
};
use smithagents_server::service::{AgentService, AgentServiceConfig, CreateAgentOptions};
use smithagents_server::sign_ins::folders::{make_own_folder, own_folder};
use smithagents_server::sign_ins::found::ExpectedSource;
use smithagents_server::sign_ins::record::SignInsRecord;
use smithagents_server::sign_ins::rows::{agents_row, AgentsFacts};
use smithagents_server::sign_ins::{
    Checked, RowPlan, SignInError, SignInOptions, SignInService, SignInSources,
};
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
    /// The daemon's home: where the own folders are made.
    home: PathBuf,
    /// The store the sessions are forgotten in.
    store: Store,
    /// The sign-in variables `[agent_env]` names, by name.
    variables: Mutex<Vec<String>>,
    /// What a check does.
    check_mode: Mutex<CheckMode>,
    /// A gated check began.
    entered: tokio::sync::Notify,
    /// Lets a gated check end.
    let_check_end: tokio::sync::Notify,
    /// The programs a sign-out was asked of, in order.
    signed_out: Mutex<Vec<AgentProgram>>,
    /// How Claude Code's sign-out ends when it is not 204.
    sign_out_ends: Mutex<Option<fn() -> SignInError>>,
}

/// What the fake's check does.
#[derive(Clone, Copy, PartialEq)]
enum CheckMode {
    /// Never answers.
    Pending,
    /// Says it began, waits to be let go, answers `signed_in`.
    Gated,
}

impl FakeSources {
    /// Writes down what was asked.
    fn ask(&self, what: &str, program: AgentProgram) {
        let mut asked = self.asked.lock().unwrap_or_else(PoisonError::into_inner);
        asked.push(format!("{what} {}", program.adapter()));
    }

    fn new(store: Store, home: PathBuf) -> FakeSources {
        FakeSources {
            home,
            store,
            variables: Mutex::new(Vec::new()),
            check_mode: Mutex::new(CheckMode::Pending),
            entered: tokio::sync::Notify::new(),
            let_check_end: tokio::sync::Notify::new(),
            signed_out: Mutex::new(Vec::new()),
            sign_out_ends: Mutex::new(None),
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
    async fn rows(&self, record: &SignInsRecord) -> Vec<RowPlan> {
        self.rows_asked.fetch_add(1, Ordering::SeqCst);
        let assignment = record.assignment(AgentProgram::ClaudeCode);
        let folder = (assignment.choice == SignInChoice::OwnFolder)
            .then(|| own_folder(&self.home, AgentProgram::ClaudeCode))
            .flatten();
        vec![agents_row(&AgentsFacts {
            program: AgentProgram::ClaudeCode,
            label: "Claude Code",
            command: "claude",
            variables: self
                .variables
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .clone(),
            assignment,
            folder,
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
        let mode = *self
            .check_mode
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        match mode {
            CheckMode::Pending => {
                std::future::pending::<()>().await;
                None
            }
            CheckMode::Gated => {
                self.entered.notify_one();
                self.let_check_end.notified().await;
                Some(Checked {
                    state: SignInState::SignedIn,
                    message: None,
                    at: chrono::Utc::now(),
                    readings: None,
                })
            }
        }
    }

    async fn agent_env(
        &self,
        record: &SignInsRecord,
        program: AgentProgram,
        _skip: &SkipFn<'_>,
    ) -> Result<AgentEnv, EnvRefusal> {
        let own = record.assignment(program).choice == SignInChoice::OwnFolder;
        match own_folder(&self.home, program).filter(|_| own) {
            Some(folder) => Ok(AgentEnv::default().with(
                "CLAUDE_CONFIG_DIR",
                Secret::new(folder.to_string_lossy().into_owned()),
            )),
            None => Ok(AgentEnv::default()),
        }
    }

    async fn agent_env_plain(&self, _skip: &SkipFn<'_>) -> Result<AgentEnv, String> {
        Ok(AgentEnv::default())
    }

    async fn container_git(&self) -> Result<Option<GitCredential>, String> {
        Ok(None)
    }

    async fn container_git_host(&self) -> Option<String> {
        None
    }

    async fn held_git(&self, _host: &str, _sign_ins: &[SignIn]) -> HeldGit {
        HeldGit::default()
    }

    async fn held_compare(&self, _host: &str) -> Option<String> {
        None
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

    async fn save_forgetting(
        &self,
        record: &SignInsRecord,
        sessions: &[AgentId],
    ) -> Result<(), StoreError> {
        // The record is kept in memory, not in the store, so this is not the
        // daemon's one transaction (the test over the daemon's own sources
        // is `tests/sign_ins.rs`): the sessions are forgotten through the
        // call the daemon's save makes, after the record is kept, so a
        // failed save forgets nothing, and no more is claimed here.
        self.save(record).await?;
        self.store
            .set_setting_forgetting_sessions("a_setting", &1, sessions)
            .await?;
        Ok(())
    }

    fn offers_own_folder(&self, program: AgentProgram) -> bool {
        own_folder(&self.home, program).is_some()
    }

    fn make_own_folder(&self, program: AgentProgram) -> std::io::Result<()> {
        let folder = own_folder(&self.home, program)
            .ok_or_else(|| std::io::Error::other("no own folder"))?;
        make_own_folder(&folder)
    }

    async fn sign_out(&self, program: AgentProgram) -> Result<(), SignInError> {
        self.signed_out
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(program);
        if program != AgentProgram::ClaudeCode {
            let unusable = Unusable::Unsupported { program };
            return Err(SignInError::ProgramUnavailable(unusable.for_message()));
        }
        let ends = *self
            .sign_out_ends
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        ends.map_or(Ok(()), |ends| Err(ends()))
    }
}

/// The fixture's store: in memory, or the database file of its home.
async fn open_store(paths: &Paths, on_disk: bool) -> Store {
    if on_disk {
        Store::open(&paths.home.join("smithagents.db")).await
    } else {
        Store::open_in_memory().await
    }
    .unwrap_or_else(|e| panic!("a store: {e}"))
}

struct Fx {
    _tmp: TempDir,
    state: AppState,
    fake: Arc<FakeSources>,
    harness: FakeHarness,
    /// A plain folder repository the fixture's agents work in.
    repo: RepoId,
    home: PathBuf,
}

impl Fx {
    async fn new() -> Fx {
        Fx::with(FakeHarness::scripted(vec![])).await
    }

    async fn with(harness: FakeHarness) -> Fx {
        Fx::build(harness, false).await
    }

    /// A fixture whose store is the database file of its home, so a test can
    /// open the file by itself and break it.
    async fn on_disk(harness: FakeHarness) -> Fx {
        Fx::build(harness, true).await
    }

    async fn build(harness: FakeHarness, on_disk: bool) -> Fx {
        let tmp = tempfile::tempdir().unwrap_or_else(|e| panic!("a temporary folder: {e}"));
        let paths = Paths {
            home: tmp.path().join("home"),
        };
        paths
            .ensure_dirs()
            .unwrap_or_else(|e| panic!("the home folder: {e}"));
        let store = open_store(&paths, on_disk).await;
        let bus = EventBus::new(64);
        let deltas = DeltaHub::new();
        let tasks = TaskScope::new();
        let repo_coord = RepoCoordinator::new(store.clone(), paths.clone());
        let fake = Arc::new(FakeSources::new(store.clone(), paths.home.clone()));
        let sign_ins = SignInService::new(fake.clone(), &bus, tasks.child_token());
        let source: Arc<dyn AgentEnvSource> = Arc::new(sign_ins.clone());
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
            agent_env: Some(source),
        });
        let repo_dir = tmp.path().join("notes");
        std::fs::create_dir_all(&repo_dir).unwrap_or_else(|e| panic!("a repository: {e}"));
        let repo = service
            .add_repo(&repo_dir, AddSourceControl::None)
            .await
            .unwrap_or_else(|e| panic!("a repository: {e}"));
        let intents = IntentService::new(IntentServiceConfig {
            store: store.clone(),
            bus: bus.clone(),
            harness: Arc::new(harness.clone()),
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
        let home = fake.home.clone();
        Fx {
            _tmp: tmp,
            state,
            fake,
            harness,
            repo: repo.id,
            home,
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

// ------------------------------------------------------------ the assignment

const OWN_FOLDER: fn() -> Value =
    || json!({"choice": "own_folder", "label": null, "assigned_on": null});
const TURN_IN_PROGRESS: &str = "A turn of a Claude Code agent is running. Change Claude Code's sign-in folder when none is running.";

impl Fx {
    async fn put_agents(&self, program: &str, body: Value) -> (StatusCode, Value) {
        self.call(
            Method::PUT,
            &format!("/v1/sign-ins/agents/{program}"),
            Some(body),
        )
        .await
    }

    /// An open agent of `program` in the fixture's folder, with a session.
    async fn agent_with_session(&self, program: AgentProgram) -> AgentId {
        let opts = CreateAgentOptions {
            program,
            ..CreateAgentOptions::default()
        };
        let agent = self
            .state
            .service
            .create_agent_with(self.repo, opts)
            .await
            .unwrap_or_else(|e| panic!("an agent: {e}"));
        self.state
            .store
            .set_harness_session(agent.id, "s1")
            .await
            .unwrap_or_else(|e| panic!("a session: {e}"));
        agent.id
    }

    /// An open container agent of `program` with a session, its row written
    /// as the making leaves it (nothing runs it here).
    async fn container_agent_with_session(&self, program: AgentProgram) -> AgentId {
        let host = self.agent_with_session(program).await;
        let store = &self.state.store;
        let host = store.get_agent(host).await;
        let host = host.unwrap_or_else(|e| panic!("an agent: {e}"));
        let host = host.unwrap_or_else(|| panic!("no such agent"));
        let agent = Agent {
            id: AgentId::new(),
            name: format!("{}-in-a-container", host.name),
            isolation: Isolation::Container,
            branch: Some("intent/in-a-container".into()),
            harness_session_id: Some("in-its-volume".into()),
            ..host.clone()
        };
        store
            .insert_agent(&agent)
            .await
            .unwrap_or_else(|e| panic!("a container agent: {e}"));
        self.state
            .service
            .close_agent(host.id)
            .await
            .unwrap_or_else(|e| panic!("a close: {e}"));
        agent.id
    }

    async fn session(&self, id: AgentId) -> Option<String> {
        let agent = self.state.store.get_agent(id).await;
        let agent = agent.unwrap_or_else(|e| panic!("an agent: {e}"));
        agent
            .unwrap_or_else(|| panic!("no such agent"))
            .harness_session_id
    }

    async fn messages_of(&self, id: AgentId) -> Vec<String> {
        let messages = self.state.store.list_messages(id, 0, 1000).await;
        let messages = messages.unwrap_or_else(|e| panic!("messages: {e}"));
        messages.into_iter().map(|m| m.text).collect()
    }

    /// The record the fake keeps, as the daemon would write it.
    fn record_text(&self) -> String {
        let record = self
            .fake
            .record
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        serde_json::to_string(&*record).unwrap_or_else(|e| panic!("the record: {e}"))
    }

    fn folder(&self) -> PathBuf {
        own_folder(&self.home, AgentProgram::ClaudeCode)
            .unwrap_or_else(|| panic!("Claude Code has an own folder"))
    }

    /// Waits until no turn of `id` is in flight.
    async fn until_idle(&self, id: AgentId) {
        let deadline = Instant::now() + PATIENCE;
        while self.state.service.turn_in_flight(id) {
            assert!(Instant::now() < deadline, "the turn never ended");
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    async fn claude_row(&self) -> Value {
        let (_, overview) = self.call(Method::GET, "/v1/sign-ins", None).await;
        overview["sign_ins"][0].clone()
    }
}

/// A harness whose turn lasts a minute: a turn in flight to the end of a test.
fn a_turn_that_lasts() -> FakeHarness {
    let turn = vec![
        HarnessEvent::SessionStarted {
            session_id: "s2".into(),
        },
        HarnessEvent::TurnCompleted {
            session_id: "s2".into(),
            is_error: false,
            result_text: None,
        },
    ];
    FakeHarness::scripted(vec![turn]).with_delay(Duration::from_secs(60))
}

fn quick_turns(n: usize) -> FakeHarness {
    let turn = vec![
        HarnessEvent::SessionStarted {
            session_id: "s2".into(),
        },
        HarnessEvent::TurnCompleted {
            session_id: "s2".into(),
            is_error: false,
            result_text: None,
        },
    ];
    FakeHarness::scripted(vec![turn; n])
}

#[tokio::test]
async fn changing_to_own_folder_is_refused_while_a_turn_runs_and_forgets_nothing() {
    let fx = Fx::with(a_turn_that_lasts()).await;
    let running = fx.agent_with_session(AgentProgram::ClaudeCode).await;
    let idle = fx.agent_with_session(AgentProgram::ClaudeCode).await;
    fx.state
        .service
        .send_message(running, "work".into())
        .await
        .unwrap_or_else(|e| panic!("a message: {e}"));
    let before = fx.record_text();

    let refused = fx.put_agents("claude_code", OWN_FOLDER()).await;
    assert_eq!(
        refused,
        (
            StatusCode::CONFLICT,
            error("turn_in_progress", TURN_IN_PROGRESS)
        )
    );
    assert_eq!(fx.session(running).await.as_deref(), Some("s1"));
    assert_eq!(fx.session(idle).await.as_deref(), Some("s1"));
    assert_eq!(fx.record_text(), before);
    assert!(!fx.folder().exists(), "no folder was made for a refusal");
    // Nothing was left reserved: the idle agent takes a message (its folder
    // is held by the running turn, which is no business of the window's).
    let again = fx.state.service.send_message(idle, "x".into()).await;
    assert!(
        !matches!(
            again,
            Err(smithagents_server::service::ServiceError::TurnInProgress)
        ),
        "{again:?}"
    );
}

#[tokio::test]
async fn changing_to_own_folder_forgets_every_open_agents_session_and_keeps_its_chat() {
    let fx = Fx::with(quick_turns(1)).await;
    let claude_1 = fx.agent_with_session(AgentProgram::ClaudeCode).await;
    let claude_2 = fx.agent_with_session(AgentProgram::ClaudeCode).await;
    let codex = fx.agent_with_session(AgentProgram::Codex).await;
    let closed = fx.agent_with_session(AgentProgram::ClaudeCode).await;
    fx.state
        .service
        .close_agent(closed)
        .await
        .unwrap_or_else(|e| panic!("a close: {e}"));
    fx.state
        .store
        .append_message(claude_1, smithagents_core::agent::Role::User, "kept")
        .await
        .unwrap_or_else(|e| panic!("a message: {e}"));

    let answer = fx.put_agents("claude_code", OWN_FOLDER()).await;
    assert_eq!(answer, (StatusCode::NO_CONTENT, Value::Null));
    assert_eq!(
        [fx.session(claude_1).await, fx.session(claude_2).await],
        [None, None]
    );
    assert_eq!(
        fx.session(codex).await.as_deref(),
        Some("s1"),
        "another program"
    );
    assert_eq!(
        fx.session(closed).await.as_deref(),
        Some("s1"),
        "a closed agent"
    );
    assert_eq!(fx.messages_of(claude_1).await, ["kept"], "the chat stays");

    // The folder is made, private and empty; a later message starts a new
    // session, under the folder.
    use std::os::unix::fs::PermissionsExt;
    let mode = std::fs::metadata(fx.folder())
        .unwrap_or_else(|e| panic!("the folder: {e}"))
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o700);
    let empty = std::fs::read_dir(fx.folder()).map(|mut d| d.next().is_none());
    assert_eq!(empty.ok(), Some(true));
    fx.state
        .service
        .send_message(claude_1, "go".into())
        .await
        .unwrap_or_else(|e| panic!("a message: {e}"));
    fx.until_idle(claude_1).await;
    let request = &fx.harness.requests()[0];
    assert_eq!(request.resume_session_id, None);
    assert_eq!(
        request.env.get("CLAUDE_CONFIG_DIR").map(Secret::expose),
        fx.folder().to_str()
    );
}

// Decision 182 (c): an assignment's quiet window reserves and forgets the
// open host agents of the program only; a container agent's session lives in
// its own home volume, which the change of folder never touches.
#[tokio::test]
async fn changing_to_own_folder_forgets_no_container_agent_s_session() {
    let fx = Fx::with(quick_turns(1)).await;
    let host = fx.agent_with_session(AgentProgram::ClaudeCode).await;
    let container = fx
        .container_agent_with_session(AgentProgram::ClaudeCode)
        .await;

    let answer = fx.put_agents("claude_code", OWN_FOLDER()).await;
    assert_eq!(answer, (StatusCode::NO_CONTENT, Value::Null));
    assert_eq!(fx.session(host).await, None);
    assert_eq!(
        fx.session(container).await.as_deref(),
        Some("in-its-volume")
    );
}

#[tokio::test]
async fn a_label_or_date_change_alone_forgets_nothing_and_refuses_nothing_while_a_turn_runs() {
    let fx = Fx::with(a_turn_that_lasts()).await;
    fx.put_agents("claude_code", OWN_FOLDER()).await;
    let agent = fx.agent_with_session(AgentProgram::ClaudeCode).await;
    fx.state
        .service
        .send_message(agent, "work".into())
        .await
        .unwrap_or_else(|e| panic!("a message: {e}"));

    let answer = fx
        .put_agents(
            "claude_code",
            json!({"choice": "own_folder", "label": "Second seat", "assigned_on": "2026-12-01"}),
        )
        .await;
    assert_eq!(answer, (StatusCode::NO_CONTENT, Value::Null));
    assert_eq!(fx.session(agent).await.as_deref(), Some("s1"));
    let row = fx.claude_row().await;
    assert_eq!(row["agents"]["label"], "Second seat");
    assert_eq!(row["agents"]["assigned_on"], "2026-12-01");
}

#[tokio::test]
async fn a_null_date_keeps_the_stored_one_for_the_same_choice_and_sets_today_for_another() {
    let fx = Fx::new().await;
    let secrets = |label: Value, date: Value| json!({"choice": "secrets", "label": label, "assigned_on": date});
    let assigned = |row: &Value| {
        (
            row["agents"]["label"].clone(),
            row["agents"]["assigned_on"].clone(),
        )
    };

    // A date given is kept as given.
    assert_eq!(
        fx.put_agents("claude_code", secrets(json!("Team"), json!("2026-12-01")))
            .await,
        (StatusCode::NO_CONTENT, Value::Null)
    );
    assert_eq!(
        assigned(&fx.claude_row().await),
        (json!("Team"), json!("2026-12-01"))
    );
    // The same choice and `null`: the stored date stays; a label is what
    // the body says (a text replaces it, `null` is none).
    assert_eq!(
        fx.put_agents("claude_code", secrets(json!("Team 2"), Value::Null))
            .await,
        (StatusCode::NO_CONTENT, Value::Null)
    );
    assert_eq!(
        assigned(&fx.claude_row().await),
        (json!("Team 2"), json!("2026-12-01"))
    );
    assert_eq!(
        fx.put_agents("claude_code", secrets(Value::Null, Value::Null))
            .await,
        (StatusCode::NO_CONTENT, Value::Null)
    );
    assert_eq!(
        assigned(&fx.claude_row().await),
        (Value::Null, json!("2026-12-01"))
    );
    // Another choice and `null`: today.
    let first = chrono::Utc::now().date_naive().to_string();
    let machine = json!({"choice": "machine", "label": null, "assigned_on": null});
    assert_eq!(
        fx.put_agents("claude_code", machine).await,
        (StatusCode::NO_CONTENT, Value::Null)
    );
    let last = chrono::Utc::now().date_naive().to_string();
    let today = fx.claude_row().await["agents"]["assigned_on"].clone();
    assert!(
        today == json!(first) || today == json!(last),
        "today, not the old date: {today}"
    );
}

#[tokio::test]
async fn a_failed_save_forgets_nothing_and_says_no_path() {
    let fx = Fx::with(quick_turns(1)).await;
    let agent = fx.agent_with_session(AgentProgram::ClaudeCode).await;
    fx.fake.fail_saves();
    let before = fx.record_text();

    let (status, body) = fx.put_agents("claude_code", OWN_FOLDER()).await;
    assert_eq!(
        (status, &body),
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            &error("io_error", "The sign-in settings could not be saved.")
        )
    );
    assert!(!body.to_string().contains('/'), "no path: {body}");
    assert_eq!(fx.session(agent).await.as_deref(), Some("s1"));
    assert_eq!(fx.record_text(), before);
    // The window was given back: the agent takes a message.
    fx.state
        .service
        .send_message(agent, "again".into())
        .await
        .unwrap_or_else(|e| panic!("the window was left closed: {e}"));
    fx.until_idle(agent).await;
}

#[tokio::test]
async fn open_agents_that_cannot_be_read_answer_the_save_sentence_and_change_nothing() {
    use sqlx::sqlite::SqliteConnectOptions;
    use sqlx::ConnectOptions;

    // The route's own adapter, not a copy of it: the agent service's window
    // fails with the store's error, which the adapter hands over as
    // `Unreadable`.
    let fx = Fx::on_disk(quick_turns(1)).await;
    let mut conn = SqliteConnectOptions::new()
        .filename(fx.home.join("smithagents.db"))
        .connect()
        .await
        .unwrap_or_else(|e| panic!("a connection to the database: {e}"));
    sqlx::query("ALTER TABLE agents RENAME COLUMN program TO program_unread")
        .execute(&mut conn)
        .await
        .unwrap_or_else(|e| panic!("the column: {e}"));
    let before = fx.record_text();

    let (status, body) = fx.put_agents("claude_code", OWN_FOLDER()).await;
    assert_eq!(
        (status, &body),
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            &error("io_error", "The sign-in settings could not be saved.")
        )
    );
    assert_eq!(fx.record_text(), before);
    assert!(!fx.folder().exists(), "no folder was made for a refusal");
}

fn a_complete_intent(repo: RepoId, slug: &str) -> smithagents_core::intent::Intent {
    use smithagents_core::ids::IntentId;
    use smithagents_core::intent::{
        Content, Intent, IntentKind, IntentState, Phase, Seed, SeedSource,
    };
    let now = chrono::Utc::now();
    Intent {
        id: IntentId::new(),
        repo_id: repo,
        slug: slug.into(),
        state: IntentState::Complete,
        phase: Phase::Review,
        seed: Seed {
            source: SeedSource::Text,
            text: "seed".into(),
            kind: None,
        },
        content: Content {
            title: slug.into(),
            kind: IntentKind::Bug,
            current_behavior: String::new(),
            questions: vec![],
            preconditions: vec![],
            criteria: vec![],
            stories: vec![],
            depends_on: vec![],
        },
        agent_id: None,
        created_at: now,
        updated_at: now,
        queued_at: None,
        sent_at: None,
        resolved_at: None,
        last_start_error: None,
        base_branch: None,
        origin: None,
        program: None,
    }
}

async fn store_intent(fx: &Fx, intent: &smithagents_core::intent::Intent) {
    use smithagents_core::intent::{IntentVersion, VersionAuthor};
    let first = IntentVersion {
        intent_id: intent.id,
        version: 1,
        author: VersionAuthor::Seed,
        content: intent.content.clone(),
        at: intent.created_at,
    };
    let stored = fx.state.store.insert_intent(intent, &first).await;
    stored.unwrap_or_else(|e| panic!("an intent: {e}"));
}

#[tokio::test]
async fn a_folder_change_is_refused_while_a_start_is_in_flight_and_the_next_start_runs_under_the_folder(
) {
    let fx = Fx::with(quick_turns(2)).await;
    let release = Arc::new(tokio::sync::Notify::new());
    let reached = Arc::new(tokio::sync::Notify::new());
    let (said, waits) = (Arc::clone(&reached), Arc::clone(&release));
    fx.state
        .intents
        .set_after_env_hook(Some(Arc::new(move |_id| {
            let (said, waits) = (Arc::clone(&said), Arc::clone(&waits));
            Box::pin(async move {
                said.notify_one();
                waits.notified().await;
            })
        })));
    let first = a_complete_intent(fx.repo, "first");
    store_intent(&fx, &first).await;
    let sending = {
        let (intents, id) = (fx.state.intents.clone(), first.id);
        tokio::spawn(async move { intents.send(id).await })
    };
    tokio::time::timeout(PATIENCE, reached.notified())
        .await
        .unwrap_or_else(|_| panic!("the start never reached its hook"));

    // The start has resolved its environment under the old record and has
    // not made its agent: the change is refused, and nothing is changed.
    let before = fx.record_text();
    let early = fx.put_agents("claude_code", OWN_FOLDER()).await;
    assert_eq!(
        early,
        (
            StatusCode::CONFLICT,
            error("turn_in_progress", TURN_IN_PROGRESS)
        )
    );
    assert_eq!(fx.record_text(), before);

    release.notify_one();
    let sent = tokio::time::timeout(PATIENCE, sending)
        .await
        .unwrap_or_else(|_| panic!("the start did not end after its hook was released"))
        .unwrap_or_else(|e| panic!("the start panicked: {e}"))
        .unwrap_or_else(|e| panic!("the start failed: {e}"));
    let agent = sent.agent_id.unwrap_or_else(|| panic!("no agent was made"));
    fx.until_idle(agent).await;
    assert!(
        fx.harness.requests()[0]
            .env
            .get("CLAUDE_CONFIG_DIR")
            .is_none(),
        "the first start ran under the old record"
    );

    // With the start ended, the change goes through, and the next start
    // runs under the folder.
    fx.state.intents.set_after_env_hook(None);
    let done = fx.put_agents("claude_code", OWN_FOLDER()).await;
    assert_eq!(done, (StatusCode::NO_CONTENT, Value::Null));
    // A repository's open agent holds its later intents back: close it.
    fx.state
        .service
        .close_agent(agent)
        .await
        .unwrap_or_else(|e| panic!("a close: {e}"));
    let second = a_complete_intent(fx.repo, "second");
    store_intent(&fx, &second).await;
    let sent = fx
        .state
        .intents
        .send(second.id)
        .await
        .unwrap_or_else(|e| panic!("the second start failed: {e}"));
    let agent = sent
        .agent_id
        .unwrap_or_else(|| panic!("no agent: {:?} {:?}", sent.state, sent.last_start_error));
    fx.until_idle(agent).await;
    let env = &fx.harness.requests()[1].env;
    assert_eq!(
        env.get("CLAUDE_CONFIG_DIR").map(Secret::expose),
        fx.folder().to_str()
    );
}

#[tokio::test]
async fn own_folder_is_refused_for_agy_and_while_the_file_names_a_sign_in_variable_and_the_answers_repeat_nothing(
) {
    let fx = Fx::new().await;
    assert_eq!(
        fx.put_agents("agy", OWN_FOLDER()).await,
        (
            StatusCode::CONFLICT,
            error(
                "own_folder_not_offered",
                "agy keeps its login for the whole user, so a daemon cannot have an agy sign-in folder of its own. Give it a Gemini API key (GEMINI_API_KEY) instead."
            )
        )
    );
    assert_eq!(
        fx.put_agents("nope", OWN_FOLDER()).await,
        (
            StatusCode::BAD_REQUEST,
            error(
                "unknown_program",
                "The program is claude_code, agy or codex."
            )
        )
    );
    fx.fake
        .variables
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .push("CLAUDE_CODE_OAUTH_TOKEN".into());
    assert_eq!(
        fx.put_agents("claude_code", OWN_FOLDER()).await,
        (
            StatusCode::CONFLICT,
            error(
                "sign_in_assigned_in_file",
                "Claude Code's sign-in is assigned in secrets.toml (CLAUDE_CODE_OAUTH_TOKEN). Remove it in Settings, Secrets first."
            )
        )
    );
    // The machine's and `secrets` are accepted whatever the file names.
    for choice in ["machine", "secrets"] {
        let body = json!({"choice": choice, "label": null, "assigned_on": null});
        let answer = fx.put_agents("claude_code", body).await;
        assert_eq!(answer, (StatusCode::NO_CONTENT, Value::Null), "{choice}");
    }
    let long = "a".repeat(61);
    let shape = "A label is 1 to 60 characters on one line.";
    let token = "That looks like a token. A label is a name for the subscription, such as \"Max (personal)\".";
    let cases = [
        (long.as_str(), None, "invalid_label", shape),
        ("two\nlines", None, "invalid_label", shape),
        ("sk-ant-oat01-LEAK-5ecret", None, "invalid_label", token),
        ("AIzaLEAK-5ecret x", None, "invalid_label", token),
        (
            "Fine",
            Some("2999-01-01"),
            "invalid_date",
            "The date is YYYY-MM-DD and not after today.",
        ),
        (
            "Fine",
            Some("2026-1-1"),
            "invalid_date",
            "The date is YYYY-MM-DD and not after today.",
        ),
    ];
    for (label, date, code, message) in cases {
        let body = json!({"choice": "machine", "label": label, "assigned_on": date});
        let answer = fx.put_agents("claude_code", body).await;
        assert_eq!(answer, (StatusCode::BAD_REQUEST, error(code, message)));
    }
    let bad_body = r#"the body must be {"choice": "machine", "own_folder" or "secrets", "label": <text or null>, "assigned_on": <YYYY-MM-DD or null>}"#;
    for bad in [
        json!([]),
        json!({"choice": "machine"}),
        json!({"choice": "elsewhere", "label": null, "assigned_on": null}),
        json!({"choice": "machine", "label": null, "assigned_on": null, "LEAK-5ecret": 1}),
        json!({"choice": "machine", "label": 7, "assigned_on": null}),
    ] {
        let answer = fx.put_agents("claude_code", bad).await;
        assert_eq!(
            answer,
            (StatusCode::BAD_REQUEST, error("bad_request", bad_body))
        );
    }
}

#[tokio::test]
async fn a_change_that_keeps_own_folder_refuses_nothing_for_the_folder() {
    let fx = Fx::new().await;
    assert_eq!(
        fx.put_agents("claude_code", OWN_FOLDER()).await,
        (StatusCode::NO_CONTENT, Value::Null)
    );
    // The file has since named a sign-in variable (the row reports that
    // state): a label or a date edit is still saved, refusing it would not
    // fix the file.
    fx.fake
        .variables
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .push("CLAUDE_CODE_OAUTH_TOKEN".into());
    let body = json!({"choice": "own_folder", "label": "Second seat", "assigned_on": "2026-12-01"});
    assert_eq!(
        fx.put_agents("claude_code", body).await,
        (StatusCode::NO_CONTENT, Value::Null)
    );
    assert_eq!(fx.claude_row().await["agents"]["label"], "Second seat");
    // A move TO the folder from another choice is still refused.
    let machine = json!({"choice": "machine", "label": null, "assigned_on": null});
    assert_eq!(
        fx.put_agents("claude_code", machine).await.0,
        StatusCode::NO_CONTENT
    );
    let (status, body) = fx.put_agents("claude_code", OWN_FOLDER()).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(body["error"], "sign_in_assigned_in_file");
}

#[tokio::test]
async fn a_put_during_a_running_check_still_shows_the_new_assignment_and_checks_again() {
    let fx = Fx::new().await;
    *fx.fake
        .check_mode
        .lock()
        .unwrap_or_else(PoisonError::into_inner) = CheckMode::Gated;
    let started = fx
        .call(
            Method::POST,
            "/v1/sign-ins/check",
            Some(json!({"id": "agents:claude_code"})),
        )
        .await;
    assert_eq!(started.0, StatusCode::ACCEPTED);
    tokio::time::timeout(PATIENCE, fx.fake.entered.notified())
        .await
        .unwrap_or_else(|_| panic!("the check never began"));

    // The check began under the old record and is still under way.
    let body = json!({"choice": "machine", "label": "Second seat", "assigned_on": null});
    let answer = fx.put_agents("claude_code", body).await;
    assert_eq!(answer, (StatusCode::NO_CONTENT, Value::Null));
    assert_eq!(fx.claude_row().await["agents"]["label"], "Second seat");
    fx.fake.let_check_end.notify_one();
    // The finished check is run once more, as a person's.
    tokio::time::timeout(PATIENCE, fx.fake.entered.notified())
        .await
        .unwrap_or_else(|_| panic!("the check was not run again"));
    fx.fake.let_check_end.notify_one();
    let deadline = Instant::now() + PATIENCE;
    loop {
        let row = fx.claude_row().await;
        if row["checking"] == false && fx.fake.total_calls() == 2 {
            assert_eq!(row["state"], json!(SignInState::SignedIn));
            assert_eq!(row["agents"]["choice"], json!(SignInChoice::Machine));
            break;
        }
        assert!(
            Instant::now() < deadline,
            "the second check never ended: {row}"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(fx.fake.total_calls(), 2, "once more, and no more");
}

// ------------------------------------------------------------- the sign-out

const NOT_OWN_FOLDER: &str = "Only this daemon's own sign-in folder can be signed out from here.";

impl Fx {
    async fn sign_out(&self, program: &str) -> (StatusCode, Value) {
        self.call(
            Method::POST,
            &format!("/v1/sign-ins/agents/{program}/sign-out"),
            Some(json!({})),
        )
        .await
    }

    /// The programs a sign-out reached the sources of.
    fn signed_out(&self) -> Vec<AgentProgram> {
        let outs = self.fake.signed_out.lock();
        outs.unwrap_or_else(PoisonError::into_inner).clone()
    }

    /// Waits until `count` checks have begun.
    async fn until_checks(&self, count: usize) {
        let deadline = Instant::now() + PATIENCE;
        while self.fake.total_calls() < count {
            assert!(Instant::now() < deadline, "no check began");
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }
}

#[tokio::test]
async fn a_sign_out_of_an_own_folder_answers_204_and_checks_the_row_again_as_a_persons() {
    let fx = Fx::new().await;
    fx.put_agents("claude_code", OWN_FOLDER()).await;
    // The check the assignment began never answers; a sign-out is one more
    // ask of the row, so it is run once more when that one ends.
    fx.until_checks(1).await;
    let answer = fx.sign_out("claude_code").await;
    assert_eq!(answer, (StatusCode::NO_CONTENT, Value::Null));
    assert_eq!(fx.signed_out(), [AgentProgram::ClaudeCode]);
    assert_eq!(fx.claude_row().await["checking"], true);
}

#[tokio::test]
async fn only_an_own_folder_is_signed_out_from_here() {
    for choice in ["machine", "secrets"] {
        let fx = Fx::new().await;
        let body = json!({"choice": choice, "label": null, "assigned_on": null});
        fx.put_agents("claude_code", body).await;
        let refused = fx.sign_out("claude_code").await;
        assert_eq!(
            refused,
            (
                StatusCode::CONFLICT,
                error("not_own_folder", NOT_OWN_FOLDER)
            ),
            "{choice}"
        );
        assert!(fx.signed_out().is_empty(), "nothing was run for {choice}");
    }
    // Never assigned: the machine's own login.
    let fx = Fx::new().await;
    assert_eq!(
        fx.sign_out("claude_code").await.1["error"],
        "not_own_folder"
    );
    // A program the daemon cannot run is refused with E1's code, even with
    // its own folder assigned.
    fx.put_agents("codex", OWN_FOLDER()).await;
    assert_eq!(
        fx.sign_out("codex").await,
        (
            StatusCode::CONFLICT,
            error("program_unavailable", "This daemon cannot run Codex yet.")
        )
    );
}

#[tokio::test]
async fn a_sign_out_that_fails_or_hangs_answers_a_fixed_sentence_and_never_what_it_printed() {
    type Ends = fn() -> SignInError;
    let cases: [(Ends, &str, &str); 5] = [
        (
            || SignInError::CommandFailed {
                program: AgentProgram::ClaudeCode,
                status: Some(3),
            },
            "command_failed",
            "Claude Code could not sign out (exit status 3).",
        ),
        (
            || SignInError::CommandFailed {
                program: AgentProgram::ClaudeCode,
                status: None,
            },
            "command_failed",
            "Claude Code could not sign out.",
        ),
        (
            || SignInError::TimedOut {
                program: AgentProgram::ClaudeCode,
            },
            "command_failed",
            "Claude Code did not sign out within 10 s.",
        ),
        (
            || SignInError::ProgramNotFound {
                program: AgentProgram::ClaudeCode,
            },
            "command_failed",
            "Claude Code was not found on the machine the daemon runs on.",
        ),
        (
            || SignInError::FolderNotMade(std::io::Error::other("/path/to/LEAK-5ecret")),
            "io_error",
            "This daemon's sign-in folder could not be made.",
        ),
    ];
    for (ends, code, message) in cases {
        let fx = Fx::new().await;
        fx.put_agents("claude_code", OWN_FOLDER()).await;
        *fx.fake
            .sign_out_ends
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(ends);
        let (status, body) = fx.sign_out("claude_code").await;
        assert_eq!(body, error(code, message));
        assert!(status.is_client_error() || status.is_server_error());
        assert!(!body.to_string().contains("LEAK-5ecret"), "{body}");
    }
    // The statuses: a command that ended badly is a bad gateway, a folder
    // that could not be made an internal error.
    let fx = Fx::new().await;
    fx.put_agents("claude_code", OWN_FOLDER()).await;
    *fx.fake
        .sign_out_ends
        .lock()
        .unwrap_or_else(PoisonError::into_inner) = Some(|| SignInError::TimedOut {
        program: AgentProgram::ClaudeCode,
    });
    assert_eq!(fx.sign_out("claude_code").await.0, StatusCode::BAD_GATEWAY);
}

#[tokio::test]
async fn a_sign_out_answers_what_the_route_refuses_and_repeats_nothing_sent() {
    let fx = Fx::new().await;
    assert_eq!(
        fx.sign_out("nope").await,
        (
            StatusCode::BAD_REQUEST,
            error(
                "unknown_program",
                "The program is claude_code, agy or codex."
            )
        )
    );
    for bad in [
        json!([]),
        json!({"LEAK-5ecret": 1}),
        json!("LEAK-5ecret"),
        json!(null),
    ] {
        let uri = "/v1/sign-ins/agents/claude_code/sign-out";
        assert_eq!(
            fx.call(Method::POST, uri, Some(bad)).await,
            (
                StatusCode::BAD_REQUEST,
                error("bad_request", "the body must be {}")
            )
        );
    }
    assert!(fx.signed_out().is_empty());
}

#[tokio::test]
async fn a_sign_out_while_a_turn_runs_answers_204_and_takes_no_quiet_window() {
    let fx = Fx::with(a_turn_that_lasts()).await;
    fx.put_agents("claude_code", OWN_FOLDER()).await;
    let agent = fx.agent_with_session(AgentProgram::ClaudeCode).await;
    fx.state
        .service
        .send_message(agent, "work".into())
        .await
        .unwrap_or_else(|e| panic!("a message: {e}"));
    assert!(fx.state.service.turn_in_flight(agent));

    let answer = fx.sign_out("claude_code").await;
    assert_eq!(answer, (StatusCode::NO_CONTENT, Value::Null));
    // Nothing was forgotten and nothing is reserved: the turn went on.
    assert_eq!(fx.session(agent).await.as_deref(), Some("s1"));
    assert!(fx.state.service.turn_in_flight(agent));
    assert_eq!(fx.state.service.running_agent_count(), 1);
}

#[tokio::test]
async fn a_sign_out_and_an_assignment_are_one_at_a_time() {
    let fx = Arc::new(Fx::new().await);
    fx.put_agents("claude_code", OWN_FOLDER()).await;
    fx.fake.saves_wait.store(true, Ordering::SeqCst);
    let assigning = {
        let fx = Arc::clone(&fx);
        let body = json!({"choice": "own_folder", "label": "Second seat", "assigned_on": null});
        tokio::spawn(async move { fx.put_agents("claude_code", body).await })
    };
    tokio::time::timeout(PATIENCE, fx.fake.saving.notified())
        .await
        .unwrap_or_else(|_| panic!("the save never began"));
    let signing_out = {
        let fx = Arc::clone(&fx);
        tokio::spawn(async move { fx.sign_out("claude_code").await })
    };
    // The sign-out waits for the settings lock the assignment holds.
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(fx.signed_out().is_empty(), "it ran beside the assignment");
    assert!(!signing_out.is_finished());
    fx.fake.saves_wait.store(false, Ordering::SeqCst);
    fx.fake.release.notify_one();
    let assigned = tokio::time::timeout(PATIENCE, assigning)
        .await
        .unwrap_or_else(|_| panic!("the assignment did not end after its save was released"))
        .unwrap_or_else(|e| panic!("the assignment panicked: {e}"));
    let signed = tokio::time::timeout(PATIENCE, signing_out)
        .await
        .unwrap_or_else(|_| panic!("the sign-out did not end after the assignment did"))
        .unwrap_or_else(|e| panic!("the sign-out panicked: {e}"));
    assert_eq!(assigned, (StatusCode::NO_CONTENT, Value::Null));
    assert_eq!(signed, (StatusCode::NO_CONTENT, Value::Null));
    assert_eq!(fx.signed_out(), [AgentProgram::ClaudeCode]);
}
