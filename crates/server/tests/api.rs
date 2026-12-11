mod common;

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use axum::body::Body;
use axum::http::{header, Method, Request, StatusCode};
use futures::StreamExt;
use http_body_util::BodyExt;
use serde_json::{json, Value};
use smithagents_core::agent::{Agent, AgentProgram, ChatMessage, Repo, Role, KEY_SOURCE_NOTICE};
use smithagents_core::event::{Event, EventKind};
use smithagents_core::ids::{AgentId, MessageId};
use smithagents_core::limits::{DiskReading, MemoryReading, GIB};
use smithagents_core::palette::palette;
use smithagents_core::program::HoldReason;
use smithagents_core::sandbox::{RecordState, RecordSummary, SandboxKind};
use smithagents_plugin_host::{CommandFinder, Secret, StaticSecrets};
use smithagents_server::api::{router, AppState};
use smithagents_server::engine::check::{BUILT_IMAGE, NOT_RUNNING};
use smithagents_server::engine::image::{build_args, DOCKERFILE};
use smithagents_server::engine::lookup::EngineLookup;
use smithagents_server::engine::ContainerEngine;
use smithagents_server::events::{DeltaHub, EventBus};
use smithagents_server::feedback::FeedbackService;
use smithagents_server::harness::fake::FakeHarness;
use smithagents_server::harness::{HarnessEvent, KeySource, SignInReading};
use smithagents_server::intents::{IntentService, IntentServiceConfig};
use smithagents_server::limits::{FixedClock, LimitsMonitor, ScriptedProbe, WallClock};
use smithagents_server::paths::Paths;
use smithagents_server::plugins::{embedded_plugins, ManagerConfig, PluginManager};
use smithagents_server::program_hold::HoldRecord;
use smithagents_server::programs::ProgramService;
use smithagents_server::queue::{Scheduler, SchedulerHandle};
use smithagents_server::repo_coord::RepoCoordinator;
use smithagents_server::secrets::{AgentEnv, AgentEnvSource, SecretsService};
use smithagents_server::service::{
    AgentService, AgentServiceConfig, BUILD_NEEDS_CONTAINERS, IMAGE_BUILDING,
};
use smithagents_server::store::{NewSandboxRecord, Store};
use smithagents_server::tasks::TaskScope;
use smithagents_test_support::FakeDocker;
use tempfile::TempDir;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::Message;
use tower::ServiceExt;

use common::logs::logs;

const TOKEN: &str = "test-token-123";
const INSTANCE_ID: &str = "0123456789abcdef";

/// A source of agent environments whose answer a test switches, connected
/// to the agent service as the daemon connects its secrets service. It
/// answers no variables until switched.
#[derive(Clone)]
struct SwitchedEnv(Arc<Mutex<Result<AgentEnv, String>>>);

impl SwitchedEnv {
    fn new() -> SwitchedEnv {
        SwitchedEnv(Arc::new(Mutex::new(Ok(AgentEnv::default()))))
    }

    fn fail(&self, sentence: &str) {
        *self.0.lock().unwrap() = Err(sentence.into());
    }

    fn give(&self, vars: &[(&str, &str)]) {
        let vars = vars
            .iter()
            .map(|(name, value)| ((*name).to_owned(), Secret::new(*value)))
            .collect();
        *self.0.lock().unwrap() = Ok(AgentEnv::new(vars));
    }
}

#[async_trait]
impl AgentEnvSource for SwitchedEnv {
    async fn container_git(
        &self,
    ) -> Result<Option<smithagents_server::secrets::GitCredential>, String> {
        Ok(None)
    }

    async fn container_git_host(&self) -> Option<String> {
        None
    }

    async fn agent_env(&self) -> Result<AgentEnv, String> {
        self.0.lock().unwrap().clone()
    }
}

struct Fx {
    tmp: TempDir,
    state: AppState,
    harness: FakeHarness,
    /// The source of the agent service's environments.
    env: SwitchedEnv,
    /// The limits monitor, connected to the agent service as the daemon
    /// connects one, the machine it reads (nothing is readable until a test
    /// scripts it) and its clock. Every limit is off until a test sets one.
    probe: ScriptedProbe,
    limits: LimitsMonitor,
    clock: Arc<FixedClock>,
    /// The manager the program status reads (`Setup::programs`); the
    /// fixture's `state.plugins` is another manager and knows no
    /// `claude-code`.
    program_plugins: Option<PluginManager>,
    /// The empty folder that manager looks commands up in.
    program_bin: std::path::PathBuf,
    /// The stand-in container engine (`Setup::docker`).
    docker: Option<FakeDocker>,
    /// Keeps the queue scheduler running for the fixture's lifetime.
    _sched: SchedulerHandle,
}

/// How a fixture differs from the one every test runs against.
#[derive(Default)]
struct Setup {
    /// The store is a file, as the daemon keeps it, so a test can reach it
    /// through a connection of its own.
    file_db: bool,
    /// The limits monitor is not connected, as in a router a test builds by
    /// hand.
    no_limits: bool,
    /// A program status is connected to the agent service, over a manager of
    /// its own with no program found. Without it the router is built as a
    /// test builds one by hand, with none.
    programs: bool,
    /// Claude Code's stored hold, written before the program status reads the
    /// store (with `programs`): a row as a newer daemon would leave it.
    stored_claude_hold: Option<HoldRecord>,
    /// A container engine is connected to the program status, over a
    /// fake-docker of the test's own (implies programs).
    docker: bool,
    /// Optional custom agent env source in place of [`SwitchedEnv`].
    agent_env: Option<Arc<dyn AgentEnvSource>>,
}

async fn fixture(harness: FakeHarness, bus_capacity: usize) -> Fx {
    fixture_with(harness, bus_capacity, Setup::default()).await
}

async fn fixture_with(harness: FakeHarness, bus_capacity: usize, setup: Setup) -> Fx {
    let tmp = TempDir::new().unwrap();
    let store = if setup.file_db {
        Store::open(&tmp.path().join("smithagents.db"))
            .await
            .unwrap()
    } else {
        Store::open_in_memory().await.unwrap()
    };
    let bus = EventBus::new(bus_capacity);
    let deltas = DeltaHub::new();
    let tasks = TaskScope::new();
    let paths = Paths {
        home: tmp.path().join("home"),
    };
    paths.ensure_dirs().unwrap();
    let repo_coord = RepoCoordinator::new(store.clone(), paths.clone());
    let (kicker, sched_rx) = Scheduler::channel();
    let probe = ScriptedProbe::default();
    let clock = Arc::new(FixedClock::new(
        "2026-11-28T15:04:05Z".parse().unwrap(),
        chrono::FixedOffset::west_opt(5 * 3600).unwrap(),
    ));
    let limits = LimitsMonitor::new(
        store.clone(),
        bus.clone(),
        paths.home.clone(),
        Arc::new(probe.clone()),
        clock.clone(),
        Some(kicker.clone()),
    );
    let program_bin = tmp.path().join("program-bin");
    std::fs::create_dir_all(&program_bin).unwrap();
    let docker = setup
        .docker
        .then(|| FakeDocker::new(&tmp.path().join("engine")));
    let (program_plugins, programs) = if setup.programs || setup.docker {
        let manager = PluginManager::start(
            store.clone(),
            bus.clone(),
            Arc::new(StaticSecrets(Default::default())),
            embedded_plugins(),
            ManagerConfig {
                commands: CommandFinder::new(vec![program_bin.clone()]),
                ..ManagerConfig::default()
            },
        )
        .await
        .unwrap();
        if let Some(record) = &setup.stored_claude_hold {
            store
                .save_program_hold(AgentProgram::ClaudeCode, record)
                .await
                .unwrap_or_else(|e| panic!("the stored hold could not be written: {e}"));
        }
        let mut svc = ProgramService::new(manager.clone());
        if let Some(fake) = &docker {
            let lookup = EngineLookup::flagged(fake.file());
            svc = svc.with_engine(ContainerEngine::new(lookup, store.clone()));
        }
        let svc = svc
            .with_holds(store.clone(), clock.clone())
            .await
            .unwrap_or_else(|e| panic!("the program holds could not be read: {e}"));
        (Some(manager), Some(svc))
    } else {
        (None, None)
    };
    let env = SwitchedEnv::new();
    let agent_env: Arc<dyn AgentEnvSource> =
        setup.agent_env.unwrap_or_else(|| Arc::new(env.clone()));
    let service = AgentService::new(AgentServiceConfig {
        store: store.clone(),
        bus: bus.clone(),
        deltas: deltas.clone(),
        harness: Arc::new(harness.clone()),
        paths: paths.clone(),
        quiet_after: Duration::from_secs(3600),
        tasks: tasks.clone(),
        repo_coord: repo_coord.clone(),
        limits: (!setup.no_limits).then(|| limits.clone()),
        programs: programs.clone(),
        agent_env: Some(agent_env),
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
    let plugins = PluginManager::start(
        store.clone(),
        bus.clone(),
        Arc::new(StaticSecrets(Default::default())),
        vec![],
        ManagerConfig::default(),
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
        limits: (!setup.no_limits).then(|| limits.clone()),
        programs,
        sign_ins: None,
        monitors: None,
        tasks,
        token: Arc::from(TOKEN),
        instance_id: Arc::from(INSTANCE_ID),
        ws_clients: Arc::new(AtomicUsize::new(0)),
        started_at: Instant::now(),
    };
    Fx {
        tmp,
        state,
        harness,
        env,
        probe,
        limits,
        clock,
        program_plugins,
        program_bin,
        docker,
        _sched: sched,
    }
}

async fn default_fx() -> Fx {
    fixture(FakeHarness::scripted(vec![]), 1024).await
}

impl Fx {
    /// Sends a request with the valid token and returns status plus JSON body.
    async fn call(&self, method: Method, uri: &str, body: Option<Value>) -> (StatusCode, Value) {
        let req = Request::builder()
            .method(method)
            .uri(uri)
            .header(header::AUTHORIZATION, format!("Bearer {TOKEN}"))
            .header(header::CONTENT_TYPE, "application/json")
            .body(match body {
                Some(v) => Body::from(v.to_string()),
                None => Body::empty(),
            })
            .unwrap();
        raw(&self.state, req).await
    }

    fn repo_dir(&self) -> std::path::PathBuf {
        let dir = self.tmp.path().join("my-repo");
        if !dir.exists() {
            common::init_repo(&dir);
        }
        dir
    }

    async fn add_repo(&self) -> Repo {
        let (status, body) = self
            .call(
                Method::POST,
                "/v1/repos",
                Some(json!({ "path": self.repo_dir(), "source_control": "git" })),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        serde_json::from_value(body).unwrap()
    }

    async fn create_agent(&self, repo: &Repo) -> Agent {
        let (status, body) = self
            .call(
                Method::POST,
                "/v1/agents",
                Some(json!({ "repo_id": repo.id })),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        serde_json::from_value(body).unwrap()
    }

    /// Serves the router on a real listener; returns its address.
    async fn serve(&self) -> std::net::SocketAddr {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let app = router(self.state.clone());
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        addr
    }
}

async fn raw(state: &AppState, mut req: Request<Body>) -> (StatusCode, Value) {
    if !req.headers().contains_key(header::HOST) {
        req.headers_mut()
            .insert(header::HOST, header::HeaderValue::from_static("127.0.0.1"));
    }
    let resp = router(state.clone()).oneshot(req).await.unwrap();
    let status = resp.status();
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    let json = if bytes.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&bytes)
            .unwrap_or_else(|_| Value::String(String::from_utf8_lossy(&bytes).into_owned()))
    };
    (status, json)
}

fn assert_error(body: &Value, code: &str) {
    assert_eq!(body["error"], code, "{body}");
    assert!(body["message"].is_string(), "{body}");
}

type Ws =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

async fn ws_connect(addr: std::net::SocketAddr, query: &str) -> Ws {
    let mut req = format!("ws://{addr}/v1/events{query}")
        .into_client_request()
        .unwrap();
    req.headers_mut().insert(
        header::AUTHORIZATION,
        format!("Bearer {TOKEN}").parse().unwrap(),
    );
    tokio_tungstenite::connect_async(req).await.unwrap().0
}

async fn next_event(ws: &mut Ws) -> Event {
    let msg = tokio::time::timeout(Duration::from_secs(5), ws.next())
        .await
        .expect("timed out waiting for frame")
        .expect("socket ended")
        .unwrap();
    match msg {
        Message::Text(t) => serde_json::from_str(t.as_str()).unwrap(),
        other => panic!("unexpected frame {other:?}"),
    }
}

async fn wait_for_clients(state: &AppState, want: usize) {
    for _ in 0..200 {
        if state.ws_clients.load(Ordering::SeqCst) == want {
            return;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!(
        "ws_clients never reached {want}, is {}",
        state.ws_clients.load(Ordering::SeqCst)
    );
}

fn closed_event(bus: &EventBus) -> Event {
    bus.publish(EventKind::AgentClosed {
        agent_id: AgentId::new(),
    })
}

#[tokio::test]
async fn missing_token_is_401() {
    let fx = default_fx().await;
    let req = Request::builder()
        .uri("/v1/health")
        .body(Body::empty())
        .unwrap();
    let (status, body) = raw(&fx.state, req).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_error(&body, "unauthorized");
}

#[tokio::test]
async fn wrong_token_is_401() {
    let fx = default_fx().await;
    for value in ["Bearer nope", "Bearer ", "Basic test-token-123", TOKEN] {
        let req = Request::builder()
            .uri("/v1/health")
            .header(header::AUTHORIZATION, value)
            .body(Body::empty())
            .unwrap();
        let (status, body) = raw(&fx.state, req).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{value}");
        assert_error(&body, "unauthorized");
        assert!(!body.to_string().contains(TOKEN));
    }
}

#[tokio::test]
async fn query_token_is_not_accepted_off_events() {
    let fx = default_fx().await;
    let req = Request::builder()
        .uri(format!("/v1/health?token={TOKEN}"))
        .body(Body::empty())
        .unwrap();
    let (status, _) = raw(&fx.state, req).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn health_returns_version_and_counts() {
    let fx = default_fx().await;
    let (status, body) = fx.call(Method::GET, "/v1/health", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["version"], smithagents_core::VERSION);
    assert_eq!(body["protocol"], smithagents_core::PROTOCOL);
    assert_eq!(body["pid"], std::process::id());
    assert_eq!(body["running_agents"], 0);
    assert_eq!(body["ws_clients"], 0);
    assert_eq!(body["instance_id"], INSTANCE_ID);
    assert_eq!(body["latest_seq"], 0);

    closed_event(&fx.state.bus);
    closed_event(&fx.state.bus);
    let (_, body) = fx.call(Method::GET, "/v1/health", None).await;
    assert_eq!(body["latest_seq"], 2);
}

#[tokio::test]
async fn add_repo_rejects_non_git_dir() {
    let fx = default_fx().await;
    let dir = fx.tmp.path().join("plain");
    std::fs::create_dir(&dir).unwrap();
    let (status, body) = fx
        .call(
            Method::POST,
            "/v1/repos",
            Some(json!({ "path": dir, "source_control": "git" })),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_error(&body, "not_a_git_repo");
}

#[tokio::test]
async fn add_repo_rejects_missing_path() {
    let fx = default_fx().await;
    let dir = fx.tmp.path().join("does-not-exist");
    // A plain folder, and a git repository.
    for body in [
        json!({ "path": dir }),
        json!({ "path": dir, "source_control": "git" }),
    ] {
        let (status, body) = fx.call(Method::POST, "/v1/repos", Some(body)).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
        assert_error(&body, "path_not_found");
        assert!(
            body["message"].as_str().unwrap().contains("does-not-exist"),
            "{body}"
        );
    }
}

#[tokio::test]
async fn add_repo_rejects_bare_repo() {
    let fx = default_fx().await;
    let dir = fx.tmp.path().join("bare.git");
    std::fs::create_dir(&dir).unwrap();
    common::git(&dir, &["init", "--bare", "-b", "main"]);
    let (status, body) = fx
        .call(
            Method::POST,
            "/v1/repos",
            Some(json!({ "path": dir, "source_control": "git" })),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_error(&body, "bare_repo");
}

#[tokio::test]
async fn add_repo_twice_is_409_repo_exists_and_lists() {
    let fx = default_fx().await;
    let repo = fx.add_repo().await;
    let (status, body) = fx
        .call(
            Method::POST,
            "/v1/repos",
            Some(json!({ "path": fx.repo_dir(), "source_control": "git" })),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_error(&body, "repo_exists");
    let (status, body) = fx.call(Method::GET, "/v1/repos", None).await;
    assert_eq!(status, StatusCode::OK);
    let repos: Vec<Repo> = serde_json::from_value(body).unwrap();
    assert_eq!(repos, vec![repo]);
}

#[tokio::test]
async fn a_repository_is_added_plain_unless_the_request_says_git() {
    let fx = default_fx().await;
    // A git repository, added with no choice: as a plain folder.
    let first_dir = fx.repo_dir();
    let (status, first) = fx
        .call(
            Method::POST,
            "/v1/repos",
            Some(json!({ "path": first_dir })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{first}");
    assert_eq!(first["source_control"], Value::Null, "{first}");
    assert_eq!(
        first["path"],
        json!(std::fs::canonicalize(&first_dir).unwrap())
    );

    let second_dir = fx.tmp.path().join("second");
    common::init_repo(&second_dir);
    let (status, second) = fx
        .call(
            Method::POST,
            "/v1/repos",
            Some(json!({ "path": second_dir, "source_control": "git" })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{second}");
    assert_eq!(
        second["source_control"]["git"]["default_branch"], "main",
        "{second}"
    );

    let third_dir = fx.tmp.path().join("third");
    std::fs::create_dir(&third_dir).unwrap();
    let (status, body) = fx
        .call(
            Method::POST,
            "/v1/repos",
            Some(json!({ "path": third_dir, "source_control": "svn" })),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_error(&body, "bad_request");

    // Switched on, then off again.
    let route = format!("/v1/repos/{}", first["id"].as_str().unwrap());
    let (status, on) = fx
        .call(
            Method::PATCH,
            &route,
            Some(json!({ "source_control": "git" })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{on}");
    assert_eq!(
        on["source_control"]["git"]["default_branch"], "main",
        "{on}"
    );
    assert_eq!(on["id"], first["id"]);
    let (status, off) = fx
        .call(
            Method::PATCH,
            &route,
            Some(json!({ "source_control": "none" })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{off}");
    assert_eq!(off["source_control"], Value::Null, "{off}");
    let (_, listed) = fx.call(Method::GET, "/v1/repos", None).await;
    assert_eq!(listed[0], off, "{listed}");

    // Only none and git switch; the id must be one.
    for (route, body) in [
        (route.as_str(), json!({ "source_control": "new_git" })),
        (route.as_str(), json!({})),
        ("/v1/repos/not-an-id", json!({ "source_control": "git" })),
    ] {
        let (status, answer) = fx.call(Method::PATCH, route, Some(body)).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{route}: {answer}");
        assert_error(&answer, "bad_request");
    }
    let unknown = format!("/v1/repos/{}", smithagents_core::ids::RepoId::new());
    let (status, answer) = fx
        .call(
            Method::PATCH,
            &unknown,
            Some(json!({ "source_control": "git" })),
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{answer}");
    assert_error(&answer, "repo_not_found");

    let (status, health) = fx.call(Method::GET, "/v1/health", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(health["git"], true);
}

#[tokio::test]
async fn malformed_json_and_invalid_id_are_400_bad_request() {
    let fx = default_fx().await;
    let req = Request::builder()
        .method(Method::POST)
        .uri("/v1/repos")
        .header(header::AUTHORIZATION, format!("Bearer {TOKEN}"))
        .body(Body::from("{not json"))
        .unwrap();
    let (status, body) = raw(&fx.state, req).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_error(&body, "bad_request");

    let (status, body) = fx
        .call(Method::POST, "/v1/agents/not-a-uuid/close", None)
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_error(&body, "bad_request");
}

#[tokio::test]
async fn oversized_body_is_rejected() {
    let fx = default_fx().await;
    let big = "x".repeat(2 * 1024 * 1024);
    let (status, _) = fx
        .call(Method::POST, "/v1/repos", Some(json!({ "path": big })))
        .await;
    assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE);
}

#[tokio::test]
async fn create_agent_unknown_repo_is_404() {
    let fx = default_fx().await;
    let (status, body) = fx
        .call(
            Method::POST,
            "/v1/agents",
            Some(json!({ "repo_id": smithagents_core::ids::RepoId::new() })),
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_error(&body, "repo_not_found");
}

#[tokio::test]
async fn create_agent_returns_name_and_color() {
    let fx = default_fx().await;
    let repo = fx.add_repo().await;
    let agent = fx.create_agent(&repo).await;
    assert_eq!(agent.name, "Mercury");
    assert_eq!(agent.color, palette()[0]);
    let (status, body) = fx.call(Method::GET, "/v1/agents", None).await;
    assert_eq!(status, StatusCode::OK);
    let agents: Vec<Agent> = serde_json::from_value(body).unwrap();
    assert_eq!(agents.len(), 1);
}

#[tokio::test]
async fn deliver_is_a_route_and_refuses_a_worktree_agent() {
    let fx = default_fx().await;
    let repo = fx.add_repo().await;
    let agent = fx.create_agent(&repo).await;
    let (status, body) = fx
        .call(
            Method::POST,
            &format!("/v1/agents/{}/deliver", agent.id),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_error(&body, "needs_container");
    assert_eq!(
        body["message"],
        "Only an agent in a container delivers by a push."
    );
    let (status, body) = fx
        .call(Method::POST, "/v1/agents/not-a-uuid/deliver", None)
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    // Through the client the daemon's refusal arrives as its code.
    let addr = fx.serve().await;
    let client = smithagents_client::Client::new(&smithagents_core::daemon::DaemonInfo {
        pid: std::process::id(),
        port: addr.port(),
        token: TOKEN.into(),
        version: "test".into(),
        tls: None,
    });
    match client.deliver_agent(agent.id).await {
        Err(smithagents_client::ClientError::Api { status, code, .. }) => {
            assert_eq!((status, code.as_str()), (409, "needs_container"));
        }
        other => panic!("expected the daemon's refusal, got {other:?}"),
    }
}

#[tokio::test]
async fn close_agent_is_204_and_hides_from_default_list() {
    let fx = default_fx().await;
    let repo = fx.add_repo().await;
    let agent = fx.create_agent(&repo).await;
    let (status, body) = fx
        .call(
            Method::POST,
            &format!("/v1/agents/{}/close", agent.id),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert!(body.is_null());
    let (_, body) = fx.call(Method::GET, "/v1/agents", None).await;
    assert_eq!(body.as_array().unwrap().len(), 0);
    let (_, body) = fx
        .call(Method::GET, "/v1/agents?include_closed=true", None)
        .await;
    assert_eq!(body.as_array().unwrap().len(), 1);

    let (status, body) = fx
        .call(
            Method::POST,
            &format!("/v1/agents/{}/messages", agent.id),
            Some(json!({ "text": "hi" })),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_error(&body, "agent_closed");
}

#[tokio::test]
async fn the_close_takes_an_optional_body() {
    let fx = default_fx().await;
    let repo = fx.add_repo().await;
    let close = |id: AgentId| format!("/v1/agents/{id}/close");
    let first = fx.create_agent(&repo).await;
    let (status, _) = fx.call(Method::POST, &close(first.id), None).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "no body: as before");
    let second = fx.create_agent(&repo).await;
    let (status, _) = fx
        .call(
            Method::POST,
            &close(second.id),
            Some(json!({ "discard_undelivered": true })),
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let third = fx.create_agent(&repo).await;
    let (status, body) = fx
        .call(
            Method::POST,
            &close(third.id),
            Some(json!({ "discard_undelivered": "yes" })),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_error(&body, "bad_request");
    let (status, _) = fx
        .call(Method::POST, &close(third.id), Some(json!({})))
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{{}} is the default");
    let fourth = fx.create_agent(&repo).await;
    let addr = fx.serve().await;
    let client = smithagents_client::Client::new(&smithagents_core::daemon::DaemonInfo {
        pid: std::process::id(),
        port: addr.port(),
        token: TOKEN.into(),
        version: "test".into(),
        tls: None,
    });
    client
        .close_agent_discarding(fourth.id)
        .await
        .unwrap_or_else(|e| panic!("the close was refused: {e}"));
    let (_, body) = fx
        .call(Method::GET, "/v1/agents?include_closed=true", None)
        .await;
    let open = body
        .as_array()
        .unwrap()
        .iter()
        .filter(|a| a["closed_at"].is_null())
        .count();
    assert_eq!(open, 0);
}

#[tokio::test]
async fn a_whitespace_only_close_body_reads_as_no_body_and_a_non_json_one_is_refused() {
    let fx = default_fx().await;
    let repo = fx.add_repo().await;
    let close = |id: AgentId, body: &'static str| {
        let req = Request::builder()
            .method(Method::POST)
            .uri(format!("/v1/agents/{id}/close"))
            .header(header::AUTHORIZATION, format!("Bearer {TOKEN}"))
            .body(Body::from(body))
            .unwrap();
        raw(&fx.state, req)
    };
    let first = fx.create_agent(&repo).await;
    let (status, body) = close(first.id, " \n\t ").await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    let second = fx.create_agent(&repo).await;
    let (status, body) = close(second.id, "not json").await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_error(&body, "bad_request");
}

#[tokio::test]
async fn unknown_agent_is_404() {
    let fx = default_fx().await;
    let id = AgentId::new();
    let (status, body) = fx
        .call(
            Method::POST,
            &format!("/v1/agents/{id}/messages"),
            Some(json!({ "text": "hi" })),
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_error(&body, "agent_not_found");
    let (status, body) = fx
        .call(Method::GET, &format!("/v1/agents/{id}/messages"), None)
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_error(&body, "agent_not_found");
}

#[tokio::test]
async fn send_message_second_call_is_409_turn_in_progress() {
    let harness = FakeHarness::scripted(vec![vec![HarnessEvent::TurnCompleted {
        session_id: "s".into(),
        is_error: false,
        result_text: None,
    }]])
    .with_delay(Duration::from_millis(500));
    let fx = fixture(harness, 1024).await;
    let repo = fx.add_repo().await;
    let agent = fx.create_agent(&repo).await;
    let uri = format!("/v1/agents/{}/messages", agent.id);

    let (status, body) = fx
        .call(Method::POST, &uri, Some(json!({ "text": "first" })))
        .await;
    assert_eq!(status, StatusCode::ACCEPTED);
    let msg: ChatMessage = serde_json::from_value(body).unwrap();
    assert_eq!(msg.text, "first");
    assert_eq!(msg.role, Role::User);
    assert_eq!(msg.agent_id, agent.id);

    let (status, body) = fx
        .call(Method::POST, &uri, Some(json!({ "text": "second" })))
        .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_error(&body, "turn_in_progress");
}

#[tokio::test]
async fn messages_after_seq_pages() {
    let fx = default_fx().await;
    let repo = fx.add_repo().await;
    let agent = fx.create_agent(&repo).await;
    for i in 1..=5 {
        fx.state
            .store
            .append_message(agent.id, Role::Assistant, &format!("m{i}"))
            .await
            .unwrap();
    }
    let uri = format!("/v1/agents/{}/messages", agent.id);
    let (status, body) = fx.call(Method::GET, &format!("{uri}?after=2"), None).await;
    assert_eq!(status, StatusCode::OK);
    let msgs: Vec<ChatMessage> = serde_json::from_value(body).unwrap();
    assert_eq!(msgs.iter().map(|m| m.seq).collect::<Vec<_>>(), [3, 4, 5]);

    let (_, body) = fx
        .call(Method::GET, &format!("{uri}?after=0&limit=2"), None)
        .await;
    let msgs: Vec<ChatMessage> = serde_json::from_value(body).unwrap();
    assert_eq!(msgs.iter().map(|m| m.seq).collect::<Vec<_>>(), [1, 2]);

    // limit=0 clamps up to 1.
    let (_, body) = fx.call(Method::GET, &format!("{uri}?limit=0"), None).await;
    assert_eq!(body.as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn messages_after_a_seq_no_message_can_have_is_an_empty_page() {
    let fx = default_fx().await;
    let repo = fx.add_repo().await;
    let agent = fx.create_agent(&repo).await;
    fx.state
        .store
        .append_message(agent.id, Role::Assistant, "m1")
        .await
        .unwrap();
    let uri = format!("/v1/agents/{}/messages", agent.id);
    // The largest seq the store can hold, one more, and the largest a client
    // can write: a client's number, never a fault of the store.
    for after in [
        "9223372036854775807",
        "9223372036854775808",
        "18446744073709551615",
    ] {
        let (status, body) = fx
            .call(Method::GET, &format!("{uri}?after={after}"), None)
            .await;
        assert_eq!(status, StatusCode::OK, "after={after}: {body}");
        assert_eq!(body, json!([]), "after={after}");
    }
}

#[tokio::test]
async fn a_message_without_text_is_refused_on_both_routes() {
    let fx = default_fx().await;
    let repo = fx.add_repo().await;
    let agent = fx.create_agent(&repo).await;
    for route in ["messages", "chat"] {
        let uri = format!("/v1/agents/{}/{route}", agent.id);
        for text in ["", "   ", "\n\t "] {
            let (status, body) = fx
                .call(Method::POST, &uri, Some(json!({ "text": text })))
                .await;
            assert_eq!(status, StatusCode::BAD_REQUEST, "{route} {text:?}: {body}");
            assert_error(&body, "bad_request");
            assert_eq!(body["message"], "text must not be empty", "{route}");
        }
    }
    // Nothing was kept, and no turn was started.
    let (status, body) = fx
        .call(
            Method::GET,
            &format!("/v1/agents/{}/messages", agent.id),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, json!([]));
    assert!(!fx.state.service.turn_in_flight(agent.id));
}

/// A made-up value.
const ENV_VALUE: &str = "ghx-a1-api-env-5ecret";
/// What the source says while GH_TOKEN does not resolve.
const ENV_UNRESOLVED: &str = "the agent's environment could not be put together: GH_TOKEN \
                              (Fake Vault is not signed in). See Settings, Secrets.";

// Review Focus 4: a refused message is not kept, and the next one starts a
// turn that is given the variable.
#[tokio::test]
async fn a_message_is_refused_on_both_routes_while_the_environment_does_not_resolve() {
    let fx = fixture(FakeHarness::scripted(vec![vec![completed()]]), 1024).await;
    let agent = fx.create_agent(&fx.add_repo().await).await;
    let messages = format!("/v1/agents/{}/messages", agent.id);
    fx.env.fail(ENV_UNRESOLVED);
    for route in ["messages", "chat"] {
        let (status, body) = fx
            .call(
                Method::POST,
                &format!("/v1/agents/{}/{route}", agent.id),
                Some(json!({ "text": "hi" })),
            )
            .await;
        assert_eq!(status, StatusCode::CONFLICT, "{route}: {body}");
        assert_eq!(
            body,
            json!({ "error": "agent_env_unresolved", "message": ENV_UNRESOLVED }),
            "{route}"
        );
    }
    let (status, body) = fx.call(Method::GET, &messages, None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, json!([]), "the transcript holds nothing");
    assert!(!fx.state.service.turn_in_flight(agent.id));
    assert!(fx.harness.requests().is_empty());

    fx.env.give(&[("GH_TOKEN", ENV_VALUE)]);
    let (status, body) = fx
        .call(Method::POST, &messages, Some(json!({ "text": "hi" })))
        .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{body}");
    wait_agent_state(&fx, agent.id, "done").await;
    let requests = fx.harness.requests();
    assert_eq!(requests.len(), 1);
    assert_eq!(
        requests[0].env.get("GH_TOKEN").map(Secret::expose),
        Some(ENV_VALUE)
    );
}

// A variable whose name holds a value (here a token pasted as a key holds
// another variable's) is `[secret]` in the transcript the daemon keeps and
// in the events it publishes, so its mark puts no value there; an ordinary
// variable's mark is its name.
#[tokio::test]
async fn a_name_that_holds_a_value_is_marked_secret_in_what_a_turn_keeps_and_publishes() {
    let harness = FakeHarness::scripted(vec![vec![
        text("token zz-a1-api-5ecret, other ab12cd34ef"),
        HarnessEvent::ToolUse {
            name: "Bash".into(),
            summary: "echo zz-a1-api-5ecret".into(),
        },
        completed(),
    ]]);
    let fx = fixture(harness, 1024).await;
    let agent = fx.create_agent(&fx.add_repo().await).await;
    fx.env.give(&[
        ("TOKEN_ab12cd34ef", "zz-a1-api-5ecret"),
        ("OTHER", "ab12cd34ef"),
    ]);
    let messages = format!("/v1/agents/{}/messages", agent.id);
    let (status, body) = fx
        .call(Method::POST, &messages, Some(json!({ "text": "hi" })))
        .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{body}");
    wait_agent_state(&fx, agent.id, "done").await;

    let (status, body) = fx.call(Method::GET, &messages, None).await;
    assert_eq!(status, StatusCode::OK);
    let kept: Vec<(&str, &str)> = body
        .as_array()
        .unwrap()
        .iter()
        .map(|m| (m["role"].as_str().unwrap(), m["text"].as_str().unwrap()))
        .collect();
    assert_eq!(
        kept,
        [
            ("user", "hi"),
            ("assistant", "token [secret], other [OTHER]"),
            ("tool", "Bash: echo [secret]"),
        ]
    );
    let backlog = fx.state.bus.subscribe(Some(0)).unwrap().backlog;
    let published: Vec<String> = backlog
        .iter()
        .filter_map(|e| match &e.kind {
            EventKind::MessageAppended(m) if m.agent_id == agent.id => Some(m.text.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(
        published,
        ["hi", "token [secret], other [OTHER]", "Bash: echo [secret]",]
    );
    assert!(
        !backlog
            .iter()
            .any(|e| matches!(&e.kind, EventKind::TurnDelta { .. })),
        "TurnDelta must not be published on the event bus"
    );
    let all = serde_json::to_string(&backlog).unwrap();
    for held in ["5ecret", "ab12cd34ef", "TOKEN_"] {
        assert!(!all.contains(held), "{held:?} is in an event");
    }
}

// The refusal's line gives the failure's class and the agent: at `warn`
// once, then at `debug` until an environment resolves again. Neither a
// token pasted as an `[agent_env]` name, which the sentence names, nor a
// value a failed turn printed reaches the log. The log searched is the
// whole log, every test's and every thread's, at every level.
#[tokio::test]
async fn a_refused_message_is_logged_by_its_class_and_the_log_holds_no_name() {
    let logs = logs();
    let pasted = "ghp_a1ApiEnvFake5ecret00000000000000000000";
    let refused = format!(
        "the agent's environment could not be put together: {pasted} (the variable \
         {pasted}_POINTED is not set). See Settings, Secrets."
    );
    let harness = FakeHarness::scripted(vec![vec![HarnessEvent::Failed {
        message: format!("stderr {ENV_VALUE}"),
    }]]);
    let fx = fixture(harness, 1024).await;
    let agent = fx.create_agent(&fx.add_repo().await).await;
    let messages = format!("/v1/agents/{}/messages", agent.id);
    let send = || fx.call(Method::POST, &messages, Some(json!({ "text": "hi" })));
    let lines = |level: &str| {
        logs.text()
            .lines()
            .filter(|line| {
                line.contains(&format!("agent_id={}", agent.id))
                    && line.contains(&format!("{level} "))
                    && line.contains("the agent's environment could not be put together")
            })
            .count()
    };

    fx.env.fail(&refused);
    for _ in 0..2 {
        let (status, body) = send().await;
        assert_eq!(status, StatusCode::CONFLICT, "{body}");
        assert_eq!(body["message"], refused.as_str());
    }
    assert_eq!((lines("WARN"), lines("DEBUG")), (1, 1));

    // A turn given the pasted name, which fails printing the value: the
    // transcript shows the name; the log shows neither.
    fx.env.give(&[(pasted, ENV_VALUE)]);
    let (status, body) = send().await;
    assert_eq!(status, StatusCode::ACCEPTED, "{body}");
    wait_agent_state(&fx, agent.id, "dead").await;
    let (_, body) = fx.call(Method::GET, &messages, None).await;
    let kept: Vec<ChatMessage> = serde_json::from_value(body).unwrap();
    assert_eq!(
        kept.last().unwrap().text,
        format!("Agent process failed: stderr [{pasted}]")
    );

    // An environment resolved since: the next refusal is a warning again.
    fx.env.fail(&refused);
    assert_eq!(send().await.0, StatusCode::CONFLICT);
    assert_eq!((lines("WARN"), lines("DEBUG")), (2, 1));

    let text = logs.text();
    for held in [pasted, "a1ApiEnvFake", ENV_VALUE, "a1-api-env"] {
        assert!(!text.contains(held), "{held:?} is in the log");
    }
}

// The route's table: Send is refused as a message is, and nothing of the
// start is made.
#[tokio::test]
async fn send_is_refused_while_the_environment_does_not_resolve_and_nothing_starts() {
    let fx = default_fx().await;
    let repo = fx.add_repo().await;
    let intent = fx.complete_intent(&repo, "Faster builds", &[]).await;
    let id = intent["id"].as_str().unwrap();
    fx.env.fail(ENV_UNRESOLVED);

    let (status, body) = fx
        .call(Method::POST, &format!("/v1/intents/{id}/send"), None)
        .await;

    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(
        body,
        json!({ "error": "agent_env_unresolved", "message": ENV_UNRESOLVED })
    );
    let after = fx.get_intent(id).await;
    assert_eq!(after["state"], "complete", "{after}");
    assert_eq!(
        after["last_start_error"],
        format!("could not start the agent: {ENV_UNRESOLVED}").as_str()
    );
    assert!(
        fx.state.store.list_agents(true).await.unwrap().is_empty(),
        "no agent was made, not even one closed again"
    );
}

/// A source that panics, holding a made-up token in its message.
struct PanickingEnv;

/// What [`PanickingEnv`] panics with.
const PANIC_HELD: &str = "ghp_a1ApiPanicFake5ecret00000000000000000";

#[async_trait]
impl AgentEnvSource for PanickingEnv {
    async fn container_git(
        &self,
    ) -> Result<Option<smithagents_server::secrets::GitCredential>, String> {
        Ok(None)
    }

    async fn container_git_host(&self) -> Option<String> {
        None
    }

    async fn agent_env(&self) -> Result<AgentEnv, String> {
        panic!("the source panicked holding {PANIC_HELD}")
    }
}

// The source runs inside the route's own task: a panic there is answered
// 500 and logged as a fixed text, never with its message.
#[tokio::test]
async fn a_service_task_that_panics_is_logged_without_its_message() {
    let logs = logs();
    let fx = fixture_with(
        FakeHarness::scripted(vec![]),
        1024,
        Setup {
            agent_env: Some(Arc::new(PanickingEnv)),
            ..Setup::default()
        },
    )
    .await;
    let agent = fx.create_agent(&fx.add_repo().await).await;

    let (status, body) = fx
        .call(
            Method::POST,
            &format!("/v1/agents/{}/messages", agent.id),
            Some(json!({ "text": "hi" })),
        )
        .await;

    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{body}");
    assert_error(&body, "internal");
    let text = logs.text();
    assert!(
        text.lines()
            .any(|line| line.contains("service task failed") && line.contains("panicked=true")),
        "the failure is logged"
    );
    for held in [PANIC_HELD, "a1ApiPanicFake", "the source panicked"] {
        assert!(!text.contains(held), "{held:?} is in the log");
    }
}

// A git failure answered as a 500 on an agent's route: git's words name the
// branch it was making and the worktree folder, which the answer gives (it
// is for the holder of the token), and the log gives by its code only. The
// log searched is the whole log. It needs a run that is not root: root
// writes into a folder whose mode forbids it, so git would make the
// worktree and nothing would fail.
#[cfg(unix)]
#[tokio::test]
async fn a_git_failure_answered_500_is_logged_by_its_code() {
    use std::os::unix::fs::PermissionsExt;

    let logs = logs();
    let fx = default_fx().await;
    let dir = fx.tmp.path().join("a1-api-git-folder");
    common::init_repo(&dir);
    let (status, body) = fx
        .call(
            Method::POST,
            "/v1/repos",
            Some(json!({ "path": dir, "source_control": "git" })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let repo: Repo = serde_json::from_value(body).unwrap();
    // git cannot make the agent's worktree: its folder cannot be written to.
    let worktrees = Paths {
        home: fx.tmp.path().join("home"),
    }
    .repo_worktrees_dir(&repo);
    std::fs::create_dir_all(&worktrees).unwrap();
    std::fs::set_permissions(&worktrees, std::fs::Permissions::from_mode(0o500)).unwrap();

    let (status, body) = fx
        .call(
            Method::POST,
            "/v1/agents",
            Some(json!({ "repo_id": repo.id })),
        )
        .await;

    std::fs::set_permissions(&worktrees, std::fs::Permissions::from_mode(0o700)).unwrap();
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{body}");
    assert_error(&body, "git_error");
    let message = body["message"].as_str().unwrap();
    let branch = message
        .split('\'')
        .find(|part| part.starts_with("agent/"))
        .unwrap_or_else(|| panic!("git names the branch: {message}"))
        .to_owned();
    assert!(message.contains("a1-api-git-folder"), "{message}");
    let text = logs.text();
    assert!(
        text.lines()
            .any(|line| line.contains("request failed: git failed: git_error")),
        "the failure is logged"
    );
    for held in ["a1-api-git-folder", branch.as_str()] {
        assert!(!text.contains(held), "{held:?} is in the log");
    }
}

#[cfg(unix)]
#[tokio::test]
async fn an_event_that_cannot_be_written_as_json_is_left_out() {
    use std::os::unix::ffi::OsStringExt;

    let fx = default_fx().await;
    let repo = fx.add_repo().await;
    let mut agent = fx.create_agent(&repo).await;
    // serde refuses a path that is not UTF-8.
    agent.worktree_path = std::ffi::OsString::from_vec(b"/gone/\xff".to_vec()).into();
    let before = closed_event(&fx.state.bus);
    fx.state.bus.publish(EventKind::AgentUpdated(agent.clone()));
    let replayed = closed_event(&fx.state.bus);

    // In the backlog of a client that resumes, and live after that: each
    // time the socket goes on with the next event.
    let addr = fx.serve().await;
    let mut ws = ws_connect(addr, &format!("?since={}", before.seq)).await;
    assert_eq!(next_event(&mut ws).await, replayed);
    fx.state.bus.publish(EventKind::AgentUpdated(agent));
    let live = closed_event(&fx.state.bus);
    assert_eq!(next_event(&mut ws).await, live);
}

#[tokio::test]
async fn events_ws_replays_since_then_streams_live() {
    let fx = default_fx().await;
    let e1 = closed_event(&fx.state.bus);
    let e2 = closed_event(&fx.state.bus);
    let e3 = closed_event(&fx.state.bus);
    let addr = fx.serve().await;
    let mut ws = ws_connect(addr, "?since=1").await;
    assert_eq!(next_event(&mut ws).await, e2);
    assert_eq!(next_event(&mut ws).await, e3);
    let live = closed_event(&fx.state.bus);
    assert_eq!(next_event(&mut ws).await, live);
    assert_eq!(live.seq, e1.seq + 3);
}

#[tokio::test]
async fn events_since_too_old_is_410() {
    let fx = fixture(FakeHarness::scripted(vec![]), 2).await;
    for _ in 0..5 {
        closed_event(&fx.state.bus);
    }
    let addr = fx.serve().await;
    let mut req = format!("ws://{addr}/v1/events?since=0")
        .into_client_request()
        .unwrap();
    req.headers_mut().insert(
        header::AUTHORIZATION,
        format!("Bearer {TOKEN}").parse().unwrap(),
    );
    // The oneshot service has no upgrade machinery, so use a real connection.
    let err = tokio_tungstenite::connect_async(req).await.unwrap_err();
    let tokio_tungstenite::tungstenite::Error::Http(resp) = err else {
        panic!("expected an HTTP rejection, got {err:?}");
    };
    assert_eq!(resp.status(), StatusCode::GONE);
    let body: Value = serde_json::from_slice(resp.body().as_deref().unwrap()).unwrap();
    assert_error(&body, "events_too_old");
    assert!(body["message"].as_str().unwrap().contains('4'), "{body}");
}

#[tokio::test]
async fn events_since_beyond_latest_is_410_sequence_reset() {
    // A client resuming with a seq it saw on a previous daemon.
    let fx = default_fx().await;
    closed_event(&fx.state.bus);
    let addr = fx.serve().await;
    let mut req = format!("ws://{addr}/v1/events?since=7")
        .into_client_request()
        .unwrap();
    req.headers_mut().insert(
        header::AUTHORIZATION,
        format!("Bearer {TOKEN}").parse().unwrap(),
    );
    let err = tokio_tungstenite::connect_async(req).await.unwrap_err();
    let tokio_tungstenite::tungstenite::Error::Http(resp) = err else {
        panic!("expected an HTTP rejection, got {err:?}");
    };
    assert_eq!(resp.status(), StatusCode::GONE);
    let body: Value = serde_json::from_slice(resp.body().as_deref().unwrap()).unwrap();
    assert_error(&body, "events_too_old");
    let message = body["message"].as_str().unwrap();
    assert!(message.contains("restarted"), "{body}");
    assert!(message.contains("without `since`"), "{body}");

    // The latest seq itself is still a valid position.
    let mut ws = ws_connect(addr, "?since=1").await;
    let live = closed_event(&fx.state.bus);
    assert_eq!(next_event(&mut ws).await, live);
}

#[tokio::test]
async fn events_without_token_is_401_and_query_token_works() {
    let fx = default_fx().await;
    let addr = fx.serve().await;

    let err = tokio_tungstenite::connect_async(format!("ws://{addr}/v1/events"))
        .await
        .unwrap_err();
    match err {
        tokio_tungstenite::tungstenite::Error::Http(resp) => {
            assert_eq!(resp.status(), StatusCode::UNAUTHORIZED)
        }
        other => panic!("unexpected {other:?}"),
    }
    let err = tokio_tungstenite::connect_async(format!("ws://{addr}/v1/events?token=wrong"))
        .await
        .unwrap_err();
    assert!(matches!(
        err,
        tokio_tungstenite::tungstenite::Error::Http(_)
    ));

    let (mut ws, _) =
        tokio_tungstenite::connect_async(format!("ws://{addr}/v1/events?token={TOKEN}"))
            .await
            .unwrap();
    wait_for_clients(&fx.state, 1).await;
    let live = closed_event(&fx.state.bus);
    let msg = ws.next().await.unwrap().unwrap();
    let got: Event = serde_json::from_str(msg.to_text().unwrap()).unwrap();
    assert_eq!(got, live);
}

#[tokio::test]
async fn ws_clients_count_tracks_connections() {
    let fx = default_fx().await;
    let addr = fx.serve().await;
    let mut ws = ws_connect(addr, "").await;
    wait_for_clients(&fx.state, 1).await;
    let (_, body) = fx.call(Method::GET, "/v1/health", None).await;
    assert_eq!(body["ws_clients"], 1);
    ws.close(None).await.unwrap();
    while ws.next().await.is_some() {}
    wait_for_clients(&fx.state, 0).await;
}

#[tokio::test]
async fn ws_clients_decrements_when_client_drops_without_close() {
    let fx = default_fx().await;
    let addr = fx.serve().await;
    let ws = ws_connect(addr, "").await;
    wait_for_clients(&fx.state, 1).await;
    drop(ws);
    wait_for_clients(&fx.state, 0).await;
}

#[tokio::test]
async fn lagging_client_is_closed_with_reason_lagged() {
    let fx = fixture(FakeHarness::scripted(vec![]), 2).await;
    let addr = fx.serve().await;
    let mut ws = ws_connect(addr, "").await;
    wait_for_clients(&fx.state, 1).await;
    // Publish far more than capacity in one burst, without reading.
    for _ in 0..200 {
        closed_event(&fx.state.bus);
    }
    let mut reason = None;
    while let Some(Ok(msg)) = ws.next().await {
        if let Message::Close(Some(frame)) = msg {
            reason = Some(frame.reason.to_string());
            break;
        }
    }
    assert_eq!(reason.as_deref(), Some("lagged"));
    wait_for_clients(&fx.state, 0).await;
}

// --------------------------------------------------------------- intents

fn pass1(
    title: &str,
    questions: usize,
) -> Result<Value, smithagents_server::harness::HarnessError> {
    let questions: Vec<Value> = (1..=questions)
        .map(|n| {
            json!({
                "text": format!("Question {n}?"),
                "options": [{"label": "Yes"}, {"label": "No"}]
            })
        })
        .collect();
    Ok(json!({
        "title": title,
        "kind": "enhancement",
        "current_behavior": "Builds are slow.",
        "questions": questions,
    }))
}

fn pass2(deps: &[Value]) -> Result<Value, smithagents_server::harness::HarnessError> {
    let deps: Vec<Value> = deps
        .iter()
        .map(|d| json!({"intent_id": d, "reason": "it must land first"}))
        .collect();
    Ok(json!({
        "preconditions": ["CI is green"],
        "acceptance_criteria": ["Builds finish quickly"],
        "stories": ["As a developer I get feedback quickly"],
        "depends_on": deps,
    }))
}

fn turn_done() -> Vec<HarnessEvent> {
    vec![HarnessEvent::TurnCompleted {
        session_id: "s".into(),
        is_error: false,
        result_text: None,
    }]
}

impl Fx {
    async fn get_intent(&self, id: &str) -> Value {
        let (status, body) = self
            .call(Method::GET, &format!("/v1/intents/{id}"), None)
            .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        body
    }

    async fn wait_intent(&self, id: &str, pred: impl Fn(&Value) -> bool) -> Value {
        for _ in 0..400 {
            let body = self.get_intent(id).await;
            if pred(&body) {
                return body;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!(
            "intent never reached the wanted state: {}",
            self.get_intent(id).await
        );
    }

    async fn text_intent(&self, repo: &Repo, text: &str) -> Value {
        let (status, body) = self
            .call(
                Method::POST,
                "/v1/intents",
                Some(json!({ "repo_id": repo.id, "seed": { "text": text } })),
            )
            .await;
        assert_eq!(status, StatusCode::CREATED, "{body}");
        body
    }

    /// A text intent taken through polish and review to `complete`.
    async fn complete_intent(&self, repo: &Repo, title: &str, deps: &[Value]) -> Value {
        self.harness
            .script_structured(vec![pass1(title, 1), pass2(deps)]);
        let created = self.text_intent(repo, title).await;
        let id = created["id"].as_str().unwrap().to_owned();
        let drafted = self
            .wait_intent(&id, |i| i["phase"]["kind"] == "questions")
            .await;
        let q = &drafted["content"]["questions"][0];
        let (status, body) = self
            .call(
                Method::POST,
                &format!(
                    "/v1/intents/{id}/questions/{}/answer",
                    q["id"].as_str().unwrap()
                ),
                Some(json!({ "option_id": q["options"][0]["id"] })),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let reviewing = self
            .wait_intent(&id, |i| i["phase"]["kind"] == "review")
            .await;
        let mut last = reviewing.clone();
        for section in ["preconditions", "criteria", "stories", "depends_on"] {
            for item in reviewing["content"][section].as_array().unwrap() {
                let (status, body) = self
                    .call(
                        Method::POST,
                        &format!(
                            "/v1/intents/{id}/items/{}/accept",
                            item["id"].as_str().unwrap()
                        ),
                        None,
                    )
                    .await;
                assert_eq!(status, StatusCode::OK, "{body}");
                last = body;
            }
        }
        assert_eq!(last["state"], "complete", "{last}");
        last
    }
}

#[tokio::test]
async fn intent_routes_require_a_token() {
    let fx = default_fx().await;
    let id = smithagents_core::ids::IntentId::new();
    for (method, uri) in [
        (Method::POST, "/v1/intents".to_owned()),
        (Method::GET, "/v1/intents".to_owned()),
        (Method::POST, "/v1/intents/from-record".to_owned()),
        (Method::GET, format!("/v1/intents/{id}")),
        (Method::POST, format!("/v1/intents/{id}/send")),
        (Method::GET, "/v1/settings/agent-defaults".to_owned()),
        (Method::PUT, "/v1/settings/agent-defaults".to_owned()),
        (Method::GET, "/v1/limits".to_owned()),
        (
            Method::GET,
            "/v1/repos/match?repository=github.com/octo/alpha&branch=main".to_owned(),
        ),
    ] {
        let req = Request::builder()
            .method(method)
            .uri(&uri)
            .body(Body::empty())
            .unwrap();
        let (status, body) = raw(&fx.state, req).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{uri}");
        assert_error(&body, "unauthorized");
    }
}

#[tokio::test]
async fn create_get_list_and_versions() {
    let fx = default_fx().await;
    let repo = fx.add_repo().await;
    fx.harness
        .script_structured(vec![pass1("Faster builds", 1)]);
    let created = fx.text_intent(&repo, "make builds faster").await;
    let id = created["id"].as_str().unwrap();
    assert_eq!(created["state"], "draft");
    assert_eq!(created["repo_id"], json!(repo.id));

    let got = fx.get_intent(id).await;
    assert_eq!(got["id"], created["id"]);

    let (status, list) = fx.call(Method::GET, "/v1/intents", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(list.as_array().unwrap().len(), 1);
    let (_, list) = fx.call(Method::GET, "/v1/intents?state=draft", None).await;
    assert_eq!(list.as_array().unwrap().len(), 1);
    let (_, list) = fx.call(Method::GET, "/v1/intents?state=sent", None).await;
    assert!(list.as_array().unwrap().is_empty());
    let (_, list) = fx
        .call(
            Method::GET,
            &format!("/v1/intents?repo_id={}&state=draft", repo.id),
            None,
        )
        .await;
    assert_eq!(list.as_array().unwrap().len(), 1);
    let (_, list) = fx
        .call(
            Method::GET,
            &format!(
                "/v1/intents?repo_id={}",
                smithagents_core::ids::RepoId::new()
            ),
            None,
        )
        .await;
    assert!(list.as_array().unwrap().is_empty());

    fx.wait_intent(id, |i| i["phase"]["kind"] == "questions")
        .await;
    let (status, versions) = fx
        .call(Method::GET, &format!("/v1/intents/{id}/versions"), None)
        .await;
    assert_eq!(status, StatusCode::OK, "{versions}");
    assert!(versions.is_array());
}

#[tokio::test]
async fn patch_updates_content() {
    let fx = default_fx().await;
    let repo = fx.add_repo().await;
    fx.harness
        .script_structured(vec![pass1("Faster builds", 1)]);
    let created = fx.text_intent(&repo, "make builds faster").await;
    let id = created["id"].as_str().unwrap();
    fx.wait_intent(id, |i| i["phase"]["kind"] == "questions")
        .await;
    let (status, body) = fx
        .call(
            Method::PATCH,
            &format!("/v1/intents/{id}"),
            Some(json!({ "title": "Renamed", "kind": "bug" })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["content"]["title"], "Renamed");
    assert_eq!(body["content"]["kind"], "bug");
}

#[tokio::test]
async fn unknown_ids_are_404_and_bad_uuids_400() {
    let fx = default_fx().await;
    let id = smithagents_core::ids::IntentId::new();
    let other = smithagents_core::ids::ItemId::new();
    for (method, uri, body) in [
        (Method::GET, format!("/v1/intents/{id}"), None),
        (Method::GET, format!("/v1/intents/{id}/versions"), None),
        (
            Method::PATCH,
            format!("/v1/intents/{id}"),
            Some(json!({"title": "x"})),
        ),
        (
            Method::POST,
            format!("/v1/intents/{id}/questions/{other}/answer"),
            Some(json!({"skip": true})),
        ),
        (Method::POST, format!("/v1/intents/{id}/polish/retry"), None),
        (
            Method::POST,
            format!("/v1/intents/{id}/items/{other}/accept"),
            None,
        ),
        (
            Method::POST,
            format!("/v1/intents/{id}/items/{other}/drop"),
            None,
        ),
        (
            Method::POST,
            format!("/v1/intents/{id}/items/{other}/edit"),
            Some(json!({"text": "t"})),
        ),
        (Method::POST, format!("/v1/intents/{id}/send"), None),
        (Method::POST, format!("/v1/intents/{id}/resolve"), None),
    ] {
        let (status, resp) = fx.call(method, &uri, body).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{uri}: {resp}");
        assert_error(&resp, "intent_not_found");
    }
    for (method, uri, body) in [
        (Method::GET, "/v1/intents/nope".to_owned(), None),
        (Method::GET, "/v1/intents/nope/versions".to_owned(), None),
        (
            Method::PATCH,
            "/v1/intents/nope".to_owned(),
            Some(json!({})),
        ),
        (Method::POST, "/v1/intents/nope/send".to_owned(), None),
        (Method::POST, "/v1/intents/nope/resolve".to_owned(), None),
        (
            Method::POST,
            format!("/v1/intents/{id}/items/nope/accept"),
            None,
        ),
        (
            Method::POST,
            format!("/v1/intents/{id}/questions/nope/answer"),
            Some(json!({"skip": true})),
        ),
    ] {
        let (status, resp) = fx.call(method, &uri, body).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{uri}: {resp}");
        assert!(resp["error"].is_string(), "{resp}");
    }
}

#[tokio::test]
async fn create_errors() {
    let fx = default_fx().await;
    let (status, body) = fx
        .call(
            Method::POST,
            "/v1/intents",
            Some(
                json!({ "repo_id": smithagents_core::ids::RepoId::new(), "seed": { "text": "x" } }),
            ),
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    assert_error(&body, "repo_not_found");

    let (status, body) = fx
        .call(
            Method::POST,
            "/v1/intents",
            Some(json!({ "seed": { "chat": { "agent_id": AgentId::new() } } })),
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    assert_error(&body, "agent_not_found");

    let (status, _) = fx
        .call(Method::POST, "/v1/intents", Some(json!({ "nonsense": 1 })))
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn bad_state_filter_is_invalid() {
    let fx = default_fx().await;
    let (status, body) = fx.call(Method::GET, "/v1/intents?state=bogus", None).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_error(&body, "invalid");
    let (status, body) = fx
        .call(Method::GET, "/v1/intents?repo_id=bogus", None)
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_error(&body, "invalid");
}

#[tokio::test]
async fn conflict_codes() {
    let fx = default_fx().await;
    let repo = fx.add_repo().await;
    fx.harness
        .script_structured(vec![pass1("One", 1), pass2(&[])]);
    let created = fx.text_intent(&repo, "one").await;
    let id = created["id"].as_str().unwrap();

    // Still polishing, or in the questions phase: cannot be sent.
    let (status, body) = fx
        .call(Method::POST, &format!("/v1/intents/{id}/send"), None)
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert!(
        ["invalid_state", "polishing"].contains(&body["error"].as_str().unwrap()),
        "{body}"
    );

    let drafted = fx
        .wait_intent(id, |i| i["phase"]["kind"] == "questions")
        .await;
    let (status, body) = fx
        .call(Method::POST, &format!("/v1/intents/{id}/send"), None)
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_error(&body, "invalid_state");
    let (status, body) = fx
        .call(Method::POST, &format!("/v1/intents/{id}/resolve"), None)
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_error(&body, "invalid_state");

    // An unknown option is a plain invalid answer.
    let q = drafted["content"]["questions"][0]["id"].as_str().unwrap();
    let (status, body) = fx
        .call(
            Method::POST,
            &format!("/v1/intents/{id}/questions/{q}/answer"),
            Some(json!({ "option_id": "nope" })),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_error(&body, "invalid");

    // Answering twice is 409 already_answered; the first answer closes the
    // last question, so the second may also find the draft polishing or in
    // review. Skip the first so the question stays recorded as answered.
    let (status, _) = fx
        .call(
            Method::POST,
            &format!("/v1/intents/{id}/questions/{q}/answer"),
            Some(json!({ "skip": true })),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    let (status, body) = fx
        .call(
            Method::POST,
            &format!("/v1/intents/{id}/questions/{q}/answer"),
            Some(json!({ "skip": true })),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert!(
        ["already_answered", "polishing", "invalid_state"]
            .contains(&body["error"].as_str().unwrap()),
        "{body}"
    );
}

#[tokio::test]
async fn already_answered_is_409() {
    let fx = default_fx().await;
    let repo = fx.add_repo().await;
    fx.harness.script_structured(vec![pass1("Two", 2)]);
    let created = fx.text_intent(&repo, "two questions").await;
    let id = created["id"].as_str().unwrap();
    let drafted = fx
        .wait_intent(id, |i| i["phase"]["kind"] == "questions")
        .await;
    let q = drafted["content"]["questions"][0]["id"].as_str().unwrap();
    let uri = format!("/v1/intents/{id}/questions/{q}/answer");
    let (status, _) = fx
        .call(Method::POST, &uri, Some(json!({ "skip": true })))
        .await;
    assert_eq!(status, StatusCode::OK);
    let (status, body) = fx
        .call(Method::POST, &uri, Some(json!({ "skip": true })))
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_error(&body, "already_answered");
}

#[tokio::test]
async fn polish_retry_after_failure() {
    let fx = default_fx().await;
    let repo = fx.add_repo().await;
    fx.harness.script_structured(vec![
        Err(smithagents_server::harness::HarnessError::Failed(
            "boom".into(),
        )),
        pass1("Recovered", 1),
    ]);
    let created = fx.text_intent(&repo, "retry me").await;
    let id = created["id"].as_str().unwrap();
    fx.wait_intent(id, |i| i["phase"]["kind"] == "failed").await;
    let (status, body) = fx
        .call(
            Method::POST,
            &format!("/v1/intents/{id}/polish/retry"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    fx.wait_intent(id, |i| i["phase"]["kind"] == "questions")
        .await;
}

#[tokio::test]
async fn edit_and_drop_items() {
    let fx = default_fx().await;
    let repo = fx.add_repo().await;
    fx.harness
        .script_structured(vec![pass1("Review me", 1), pass2(&[])]);
    let created = fx.text_intent(&repo, "review").await;
    let id = created["id"].as_str().unwrap();
    let drafted = fx
        .wait_intent(id, |i| i["phase"]["kind"] == "questions")
        .await;
    let q = &drafted["content"]["questions"][0];
    fx.call(
        Method::POST,
        &format!(
            "/v1/intents/{id}/questions/{}/answer",
            q["id"].as_str().unwrap()
        ),
        Some(json!({ "skip": true })),
    )
    .await;
    let reviewing = fx.wait_intent(id, |i| i["phase"]["kind"] == "review").await;
    let item = reviewing["content"]["preconditions"][0]["id"]
        .as_str()
        .unwrap();
    let (status, body) = fx
        .call(
            Method::POST,
            &format!("/v1/intents/{id}/items/{item}/edit"),
            Some(json!({ "text": "CI is very green" })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        body["content"]["preconditions"][0]["text"],
        "CI is very green"
    );
    assert_eq!(body["content"]["preconditions"][0]["status"], "accepted");
    let (status, body) = fx
        .call(
            Method::POST,
            &format!("/v1/intents/{id}/items/{item}/drop"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["content"]["preconditions"][0]["status"], "dropped");
}

/// Every limit off, as the agent defaults carry it.
fn limits_off() -> Value {
    json!({
        "cpu_max_percent": null,
        "memory_min_free_gb": null,
        "disk_min_free_gb": null,
        "tokens_per_day": null,
        "tokens_per_week": null,
        "hold_on_plan_limit": false,
    })
}

/// Every program's model and effort the program's own, as the agent defaults
/// carry them.
fn programs_own() -> Value {
    json!({
        "claude_code": { "model": null, "effort": null },
        "agy": { "model": null, "effort": null },
        "codex": { "model": null, "effort": null },
    })
}

/// The isolation settings a daemon starts with.
fn isolation_default() -> Value {
    json!({ "default": "worktree", "container": { "image": null, "memory_mb": 4096, "cpus": 2.0 },
             "sandbox": sandbox_default() })
}

/// The sandbox settings a daemon starts with.
fn sandbox_default() -> Value {
    json!({ "default": null, "strands_box": { "policy": "scoped", "tools": ["git"] }, "routes": [] })
}

/// A sandbox setting that is not the default, with every member written.
fn sandbox_set() -> Value {
    json!({ "default": "strands_box",
            "strands_box": { "policy": "locked", "tools": ["git", "cargo"] },
            "routes": [{ "variable": "GH_TOKEN", "kind": "inject", "hosts": ["api.github.com"],
                         "header": "token" }] })
}

#[tokio::test]
async fn a_save_without_the_isolation_keeps_it_and_one_with_it_replaces_it_whole() {
    let fx = default_fx().await;
    let put = |body: Value| fx.call(Method::PUT, "/v1/settings/agent-defaults", Some(body));
    let get = || fx.call(Method::GET, "/v1/settings/agent-defaults", None);
    assert_eq!(get().await.1["isolation"], isolation_default());
    let set = json!({ "default": "container",
                      "container": { "image": "example/agent:2", "memory_mb": 8192, "cpus": 4.5 },
                      "sandbox": sandbox_default() });
    let (status, answer) = put(json!({ "queue_limit": null, "isolation": set })).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(answer["isolation"], set);

    // An app from before the isolation saves without it: it stays.
    let (status, answer) = put(json!({ "queue_limit": 2, "limits": limits_off(),
                                       "program": "claude_code", "programs": programs_own() }))
    .await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(answer["isolation"], set);
    assert_eq!(get().await.1["isolation"], set);

    // Given, it replaces the whole: what it leaves out is the default.
    let (status, answer) =
        put(json!({ "queue_limit": 2, "isolation": { "container": { "cpus": 1.0 } } })).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(
        answer["isolation"],
        json!({ "default": "worktree", "container": { "image": null, "memory_mb": 4096, "cpus": 1.0 },
                 "sandbox": sandbox_default() })
    );
    assert_eq!(get().await.1, answer);

    // A member a later build adds is read past and not kept: the sandbox
    // given is the default one.
    let (status, answer) = put(json!({ "queue_limit": 2,
                                       "isolation": { "default": "container", "sandbox": { "kind": "box" } } }))
    .await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(
        answer["isolation"],
        json!({ "default": "container", "container": { "image": null, "memory_mb": 4096, "cpus": 2.0 },
                 "sandbox": sandbox_default() })
    );
}

#[tokio::test]
async fn a_save_without_the_sandbox_keeps_it_and_one_with_it_replaces_it_whole() {
    let fx = default_fx().await;
    let put = |body: Value| fx.call(Method::PUT, "/v1/settings/agent-defaults", Some(body));
    let get = || fx.call(Method::GET, "/v1/settings/agent-defaults", None);
    assert_eq!(get().await.1["isolation"]["sandbox"], sandbox_default());

    // Given, with every member written back.
    let (status, answer) = put(json!({ "queue_limit": null,
                                       "isolation": { "default": "worktree", "sandbox": sandbox_set() } }))
    .await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(answer["isolation"]["sandbox"], sandbox_set());
    assert_eq!(get().await.1["isolation"]["sandbox"], sandbox_set());

    // An isolation without the sandbox keeps it, and the rest changes.
    let (status, answer) =
        put(json!({ "queue_limit": 2, "isolation": { "default": "container" } })).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(answer["isolation"]["sandbox"], sandbox_set());
    assert_eq!(answer["isolation"]["default"], "container");

    // A save without the isolation keeps it.
    let (status, answer) = put(json!({ "queue_limit": 2 })).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(answer["isolation"]["sandbox"], sandbox_set());
    assert_eq!(answer["isolation"]["default"], "container");

    // An older app's whole save (the program, the programs and an isolation
    // with no sandbox) keeps it too.
    let (status, answer) = put(json!({ "queue_limit": 2,
                                       "program": "claude_code", "programs": programs_own(),
                                       "isolation": { "default": "container" } }))
    .await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(answer["isolation"]["sandbox"], sandbox_set());
    assert_eq!(get().await.1["isolation"]["sandbox"], sandbox_set());

    // A sandbox given replaces it whole: what it leaves out is the default.
    let (status, answer) =
        put(json!({ "queue_limit": 2, "isolation": { "sandbox": { "routes": [] } } })).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(answer["isolation"]["sandbox"], sandbox_default());
    assert_eq!(get().await.1, answer);
}

#[tokio::test]
async fn the_sandbox_refusals_change_nothing() {
    let fx = default_fx().await;
    let put = |body: Value| fx.call(Method::PUT, "/v1/settings/agent-defaults", Some(body));
    let (status, before) = put(json!({ "queue_limit": null,
                                       "isolation": { "sandbox": sandbox_set() } }))
    .await;
    assert_eq!(status, StatusCode::OK, "{before}");
    let inject = |header: Value| json!({ "variable": "KEY", "kind": "inject", "hosts": ["api.example.com"], "header": header });
    let rules = [
        (
            json!({ "strands_box": { "tools": ["Git"] } }),
            "Strands Box's tools are 1 to 16 names, each a lower-case letter followed by at most 31 lower-case letters, digits or hyphens",
        ),
        (
            json!({ "strands_box": { "tools": vec!["git"; 17] } }),
            "Strands Box's tools are 1 to 16 names, each a lower-case letter followed by at most 31 lower-case letters, digits or hyphens",
        ),
        (
            json!({ "routes": [{ "variable": "ANTHROPIC_API_KEY", "kind": "plain" }] }),
            "a program's sign-in variable reaches a sandbox its own way, never by a route",
        ),
        (
            json!({ "routes": [{ "variable": "KEY", "kind": "inject", "hosts": ["api.example.com"] }] }),
            "an inject route names 1 to 8 hosts, each a plain host name such as api.example.com, and a header",
        ),
        (
            json!({ "routes": [inject(json!({ "name": "X Key" }))] }),
            "a header's name is 1 to 64 letters, digits and hyphens",
        ),
        (
            json!({ "routes": [{ "variable": "L", "kind": "plain", "hosts": ["api.example.com"] }] }),
            "a plain route names no host and no header",
        ),
    ];
    for (sandbox, rule) in rules {
        let (status, body) =
            put(json!({ "queue_limit": 5, "isolation": { "sandbox": sandbox } })).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{sandbox}: {body}");
        assert_error(&body, "invalid_sandbox_settings");
        assert_eq!(
            body["message"],
            format!("The sandbox settings are not valid: {rule}.")
        );
    }
    // The body's own reading refuses a null and a word that is not a kind.
    for sandbox in [json!(null), json!({ "default": "box" })] {
        let (status, body) =
            put(json!({ "queue_limit": 5, "isolation": { "sandbox": sandbox } })).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{sandbox}: {body}");
        assert_error(&body, "bad_request");
    }
    // Nothing was stored: not the sandbox, not the queue limit beside it.
    let (status, after) = fx
        .call(Method::GET, "/v1/settings/agent-defaults", None)
        .await;
    assert_eq!(status, StatusCode::OK, "{after}");
    assert_eq!(after, before);
    assert_eq!(after["isolation"]["sandbox"], sandbox_set());
}

#[tokio::test]
async fn the_isolation_refusals_change_nothing() {
    let fx = default_fx().await;
    let put = |body: Value| fx.call(Method::PUT, "/v1/settings/agent-defaults", Some(body));
    let (status, before) = put(json!({ "queue_limit": null,
                                       "isolation": { "default": "container" } }))
    .await;
    assert_eq!(status, StatusCode::OK, "{before}");

    let (status, body) = put(json!({ "queue_limit": 5, "isolation": null })).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    for default in ["sandbox", "Container"] {
        let (status, body) =
            put(json!({ "queue_limit": 5, "isolation": { "default": default } })).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{default}: {body}");
    }
    let (status, body) =
        put(json!({ "queue_limit": 5, "isolation": { "default": "folder" } })).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_error(&body, "invalid_isolation");
    assert_eq!(
        body["message"],
        "A folder is for a repository without source control."
    );
    for container in [
        json!({"memory_mb": 511}),
        json!({"memory_mb": 65537}),
        json!({"cpus": 0.25}),
        json!({"cpus": 64.5}),
        json!({"cpus": 1.2}),
        json!({"image": ""}),
        json!({"image": "-x"}),
        json!({"image": "agent tag"}),
        json!({"image": "a".repeat(256)}),
    ] {
        let (status, body) = put(json!({ "queue_limit": 5,
                                         "isolation": { "default": "container", "container": container } }))
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{container}: {body}");
        assert_error(&body, "invalid_isolation_settings");
        assert_eq!(body["message"], "The container settings are not valid: memory is 512 to 65536 MB, CPUs 0.5 to 64, and an image is a name like name:tag.");
    }
    // Nothing was stored: not the isolation, not the queue limit beside it.
    assert_eq!(
        fx.call(Method::GET, "/v1/settings/agent-defaults", None)
            .await
            .1,
        before
    );
}

#[tokio::test]
async fn agent_defaults_round_trip() {
    let fx = default_fx().await;
    let (status, body) = fx
        .call(Method::GET, "/v1/settings/agent-defaults", None)
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        body,
        json!({
            "queue_limit": null,
            "limits": limits_off(),
            "program": "claude_code",
            "programs": programs_own(),
            "isolation": isolation_default(),
        })
    );
    let (status, body) = fx
        .call(
            Method::PUT,
            "/v1/settings/agent-defaults",
            Some(json!({
                "queue_limit": 2,
                "limits": { "memory_min_free_gb": 4, "hold_on_plan_limit": true },
            })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let stored = json!({
        "queue_limit": 2,
        "limits": {
            "cpu_max_percent": null,
            "memory_min_free_gb": 4,
            "disk_min_free_gb": null,
            "tokens_per_day": null,
            "tokens_per_week": null,
            "hold_on_plan_limit": true,
        },
        "program": "claude_code",
        "programs": programs_own(),
        "isolation": isolation_default(),
    });
    assert_eq!(body, stored);
    let (_, body) = fx
        .call(Method::GET, "/v1/settings/agent-defaults", None)
        .await;
    assert_eq!(body, stored);
    let (status, body) = fx
        .call(
            Method::PUT,
            "/v1/settings/agent-defaults",
            Some(json!({ "queue_limit": null, "limits": limits_off() })),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        body,
        json!({
            "queue_limit": null,
            "limits": limits_off(),
            "program": "claude_code",
            "programs": programs_own(),
            "isolation": isolation_default(),
        })
    );
    let (status, body) = fx
        .call(
            Method::PUT,
            "/v1/settings/agent-defaults",
            Some(json!({ "queue_limit": 100000 })),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_error(&body, "invalid");

    // A program and each program's model and effort are stored and answered.
    let body = json!({
        "queue_limit": null,
        "program": "codex",
        "programs": { "claude_code": { "model": "opus", "effort": "xhigh" } },
    });
    let (status, answer) = fx
        .call(Method::PUT, "/v1/settings/agent-defaults", Some(body))
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        (
            answer["program"].clone(),
            answer["programs"]["claude_code"].clone(),
            answer["programs"]["agy"].clone()
        ),
        (
            json!("codex"),
            json!({ "model": "opus", "effort": "xhigh" }),
            json!({ "model": null, "effort": null })
        )
    );
    assert_eq!(
        fx.call(Method::GET, "/v1/settings/agent-defaults", None)
            .await
            .1,
        answer
    );
}

#[tokio::test]
async fn a_save_without_the_programs_keeps_them_and_one_with_them_replaces_them_whole() {
    let fx = default_fx().await;
    let put = |body: Value| fx.call(Method::PUT, "/v1/settings/agent-defaults", Some(body));
    let (status, set) = put(json!({
        "queue_limit": null,
        "program": "codex",
        "programs": {
            "claude_code": { "model": "opus", "effort": "xhigh" },
            "agy": { "model": "example-model" },
        },
    }))
    .await;
    assert_eq!(status, StatusCode::OK, "{set}");

    // An app from before the programs sends the queue limit and the limits
    // alone: the program and each program's model and effort stay.
    let (status, answer) = put(json!({ "queue_limit": 2, "limits": limits_off() })).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    let kept = json!({
        "queue_limit": 2,
        "limits": limits_off(),
        "program": "codex",
        "programs": {
            "claude_code": { "model": "opus", "effort": "xhigh" },
            "agy": { "model": "example-model", "effort": null },
            "codex": { "model": null, "effort": null },
        },
        "isolation": isolation_default(),
    });
    assert_eq!(answer, kept);
    assert_eq!(
        fx.call(Method::GET, "/v1/settings/agent-defaults", None)
            .await
            .1,
        kept
    );

    // `programs` in a body replaces them whole (agy's model is gone), and
    // the program, which this body leaves out, stays.
    let (status, answer) = put(json!({
        "queue_limit": 2,
        "programs": { "codex": { "effort": "low" } },
    }))
    .await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    let replaced = json!({
        "queue_limit": 2,
        "limits": limits_off(),
        "program": "codex",
        "programs": {
            "claude_code": { "model": null, "effort": null },
            "agy": { "model": null, "effort": null },
            "codex": { "model": null, "effort": "low" },
        },
        "isolation": isolation_default(),
    });
    assert_eq!(answer, replaced);

    // `program` alone replaces the program and keeps every model and effort.
    let (status, answer) = put(json!({ "queue_limit": 2, "program": "agy" })).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(answer["program"], "agy");
    assert_eq!(answer["programs"], replaced["programs"]);

    // Neither is nullable, as before: a body that says null is not read.
    for body in [
        json!({ "queue_limit": 2, "program": null }),
        json!({ "queue_limit": 2, "programs": null }),
    ] {
        let (status, answer) = put(body).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{answer}");
    }
    assert_eq!(
        fx.call(Method::GET, "/v1/settings/agent-defaults", None)
            .await
            .1["program"],
        "agy"
    );
}

#[tokio::test]
async fn a_model_that_is_not_a_model_name_is_refused_and_nothing_is_stored() {
    let fx = fixture(FakeHarness::scripted(vec![]), 64).await;
    let before = fx
        .call(Method::GET, "/v1/settings/agent-defaults", None)
        .await
        .1;
    for model in ["-x", "", "with space"] {
        let body = json!({"queue_limit": null, "programs": {"codex": {"model": model}}});
        let (status, answer) = fx
            .call(Method::PUT, "/v1/settings/agent-defaults", Some(body))
            .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{model:?}");
        assert_eq!(answer["error"], "invalid_model");
        assert_eq!(
            answer["message"],
            "A model is 1 to 100 ASCII letters, digits and . _ : / @ [ ] -, and does not start with -."
        );
    }
    assert_eq!(
        fx.call(Method::GET, "/v1/settings/agent-defaults", None)
            .await
            .1,
        before
    );
    // A model name in every program is stored.
    let body = json!({"queue_limit": null, "programs": {
        "claude_code": {"model": "claude-sonnet-5-5[1m]"},
        "agy": {"model": "gemini-3.8-flash-medium"},
        "codex": {"model": "example-model"}}});
    let (status, answer) = fx
        .call(Method::PUT, "/v1/settings/agent-defaults", Some(body))
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        answer["programs"]["agy"]["model"],
        "gemini-3.8-flash-medium"
    );

    // Each program's model is checked, not Codex's alone, and a body that
    // is refused changes nothing of what the one before it stored.
    for program in ["claude_code", "agy", "codex"] {
        let body =
            json!({"queue_limit": 3, "program": "agy", "programs": {program: {"model": "-x"}}});
        let (status, refused) = fx
            .call(Method::PUT, "/v1/settings/agent-defaults", Some(body))
            .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{program}");
        assert_eq!(refused["error"], "invalid_model", "{program}");
    }
    assert_eq!(
        fx.call(Method::GET, "/v1/settings/agent-defaults", None)
            .await
            .1,
        answer
    );
}

#[tokio::test]
async fn limits_out_of_range_are_invalid_and_nothing_is_stored() {
    let fx = default_fx().await;
    let (status, body) = fx
        .call(
            Method::PUT,
            "/v1/settings/agent-defaults",
            Some(json!({ "limits": { "cpu_max_percent": 80 } })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let mut stored = json!({
        "queue_limit": null,
        "limits": limits_off(),
        "program": "claude_code",
        "programs": programs_own(),
        "isolation": isolation_default(),
    });
    stored["limits"]["cpu_max_percent"] = json!(80);
    assert_eq!(body, stored);
    for (field, value, range) in [
        ("cpu_max_percent", 9u64, "10 to 99"),
        ("cpu_max_percent", 100, "10 to 99"),
        ("memory_min_free_gb", 1025, "1 to 1024"),
        ("disk_min_free_gb", 100_001, "1 to 100000"),
        ("tokens_per_day", 999, "1000 to 1000000000000"),
        (
            "tokens_per_week",
            1_000_000_000_001,
            "1000 to 1000000000000",
        ),
    ] {
        let (status, body) = fx
            .call(
                Method::PUT,
                "/v1/settings/agent-defaults",
                Some(json!({ "limits": { field: value } })),
            )
            .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{field} {value}: {body}");
        assert_error(&body, "invalid");
        assert_eq!(
            body["message"],
            format!("{field} must be {range} (0 or null turns it off)"),
        );
        let (_, body) = fx
            .call(Method::GET, "/v1/settings/agent-defaults", None)
            .await;
        assert_eq!(body, stored, "{field} {value}");
    }
    let (status, body) = fx
        .call(
            Method::PUT,
            "/v1/settings/agent-defaults",
            Some(json!({ "limits": { "cpu_max_percent": 0, "tokens_per_day": 0 } })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["limits"], limits_off());
    let (_, body) = fx
        .call(Method::GET, "/v1/settings/agent-defaults", None)
        .await;
    assert_eq!(body["limits"], limits_off());
}

#[tokio::test]
async fn limits_that_are_not_of_their_type_are_a_bad_request_and_nothing_is_stored() {
    let fx = default_fx().await;
    let (status, stored) = fx
        .call(
            Method::PUT,
            "/v1/settings/agent-defaults",
            Some(json!({ "limits": { "cpu_max_percent": 80 } })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{stored}");
    for body in [
        json!({ "limits": { "cpu_max_percent": 256 } }),
        json!({ "limits": { "memory_min_free_gb": -4 } }),
        json!({ "limits": { "cpu_max_percent": 80.5 } }),
        json!({ "limits": null }),
    ] {
        let (status, answer) = fx
            .call(
                Method::PUT,
                "/v1/settings/agent-defaults",
                Some(body.clone()),
            )
            .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}: {answer}");
        assert_error(&answer, "bad_request");
        assert!(
            answer["message"]
                .as_str()
                .is_some_and(|m| m.starts_with("invalid JSON: ")),
            "{answer}"
        );
        let (_, now) = fx
            .call(Method::GET, "/v1/settings/agent-defaults", None)
            .await;
        assert_eq!(now, stored, "{body}");
    }
}

#[tokio::test]
async fn a_body_without_limits_turns_every_limit_off() {
    let fx = default_fx().await;
    let (status, body) = fx
        .call(
            Method::PUT,
            "/v1/settings/agent-defaults",
            Some(json!({ "limits": { "memory_min_free_gb": 4 } })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["limits"]["memory_min_free_gb"], 4);
    let (status, body) = fx
        .call(
            Method::PUT,
            "/v1/settings/agent-defaults",
            Some(json!({ "queue_limit": 3 })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let stored = json!({
        "queue_limit": 3,
        "limits": limits_off(),
        "program": "claude_code",
        "programs": programs_own(),
        "isolation": isolation_default(),
    });
    assert_eq!(body, stored);
    let (_, body) = fx
        .call(Method::GET, "/v1/settings/agent-defaults", None)
        .await;
    assert_eq!(body, stored);
}

#[tokio::test]
async fn a_stored_record_without_limits_reads_as_every_limit_off() {
    // As an older daemon stored it; a zero stored by hand reads as off too.
    let fx = default_fx().await;
    for (stored, queue_limit) in [
        (json!({ "queue_limit": 3 }), json!(3)),
        (
            json!({ "queue_limit": 0, "limits": { "cpu_max_percent": 0, "tokens_per_week": 0 } }),
            Value::Null,
        ),
    ] {
        fx.state
            .store
            .set_setting("agent_defaults", &stored)
            .await
            .unwrap();
        let (status, body) = fx
            .call(Method::GET, "/v1/settings/agent-defaults", None)
            .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(
            body,
            json!({
                "queue_limit": queue_limit,
                "limits": limits_off(),
                "program": "claude_code",
                "programs": programs_own(),
                "isolation": isolation_default(),
            })
        );
    }
}

// ---------------------------------------------------------------- limits

impl Fx {
    /// Stores `limits` in the agent defaults, with no queue limit.
    async fn set_limits(&self, limits: Value) {
        let (status, body) = self
            .call(
                Method::PUT,
                "/v1/settings/agent-defaults",
                Some(json!({ "limits": limits })),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{body}");
    }

    async fn agents(&self) -> Value {
        let (status, body) = self.call(Method::GET, "/v1/agents", None).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        body
    }
}

#[tokio::test]
async fn limits_answer_what_the_monitor_knows() {
    let fx = default_fx().await;
    let (status, body) = fx.call(Method::GET, "/v1/limits", None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["at"], "2026-11-28T15:04:05Z");
    assert_eq!(
        body["machine"],
        json!({"cpu_percent": null, "memory": null,
            "disks": [{"repo_id": null, "available_bytes": null, "total_bytes": null}]})
    );
    assert_eq!(
        body["usage"]["day"],
        json!({"from": "2026-11-28T05:00:00Z", "to": "2026-11-29T05:00:00Z",
            "counted_tokens": 0, "input_tokens": 0, "output_tokens": 0, "cache_creation_tokens": 0,
            "cache_read_tokens": 0, "cost_usd": null, "runs": 0})
    );
    assert_eq!(
        (body["plan"].clone(), body["holds"].clone()),
        (json!([]), json!([]))
    );

    fx.probe.set_cpu(Some(42.0));
    fx.probe.set_memory(Some(MemoryReading {
        available_bytes: 6_549_825_126,
        total_bytes: 17_179_869_184,
    }));
    fx.probe.set_disk(
        &fx.tmp.path().join("home"),
        Some(DiskReading {
            available_bytes: 128_849_018_880,
            total_bytes: 494_384_795_648,
        }),
    );
    fx.limits.sample_now().await;
    fx.set_limits(json!({ "memory_min_free_gb": 8 })).await;
    let (status, body) = fx.call(Method::GET, "/v1/limits", None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        body["machine"],
        json!({"cpu_percent": 42.0,
            "memory": {"available_bytes": 6_549_825_126u64, "total_bytes": 17_179_869_184u64},
            "disks": [{"repo_id": null, "available_bytes": 128_849_018_880u64,
                "total_bytes": 494_384_795_648u64}]})
    );
    assert_eq!(
        body["holds"],
        json!([{"kind": "memory", "available_bytes": 6549825126u64, "min_free_gb": 8}])
    );

    // Each answer is built when it is asked for, from the last sample: the
    // time moves on, and the machine's numbers wait for the next sample.
    fx.probe.set_memory(Some(MemoryReading {
        available_bytes: 16 * GIB,
        total_bytes: 17_179_869_184,
    }));
    fx.clock.advance(chrono::TimeDelta::seconds(10));
    let (status, later) = fx.call(Method::GET, "/v1/limits", None).await;
    assert_eq!(status, StatusCode::OK, "{later}");
    assert_eq!(later["at"], "2026-11-28T15:04:15Z");
    assert_eq!(
        (later["machine"].clone(), later["holds"].clone()),
        (body["machine"].clone(), body["holds"].clone())
    );
}

#[tokio::test]
async fn limits_are_unavailable_where_no_monitor_is_connected() {
    let setup = Setup {
        no_limits: true,
        ..Setup::default()
    };
    let fx = fixture_with(FakeHarness::scripted(vec![]), 1024, setup).await;
    let (status, body) = fx.call(Method::GET, "/v1/limits", None).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{body}");
    assert_error(&body, "limits_unavailable");
    assert_eq!(body["message"], "this daemon does not measure limits");
}

#[tokio::test]
async fn the_programs_are_read_without_a_check_and_in_order() {
    let setup = Setup {
        programs: true,
        ..Setup::default()
    };
    let fx = fixture_with(FakeHarness::scripted(vec![]), 1024, setup).await;
    let (status, body) = fx.call(Method::GET, "/v1/programs", None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let programs = body["programs"].as_array().unwrap();
    assert_eq!(
        programs
            .iter()
            .map(|p| (p["program"].as_str().unwrap(), p["state"].as_str().unwrap()))
            .collect::<Vec<_>>(),
        [
            ("claude_code", "unchecked"),
            ("agy", "unsupported"),
            ("codex", "unsupported")
        ]
    );
    assert_eq!(body["git"]["state"], "unchecked");
    assert_eq!(body["container_engine"]["state"], "unknown");
}

#[tokio::test]
async fn the_program_routes_run_no_engine_without_a_container_default() {
    let setup = Setup {
        programs: true,
        docker: true,
        ..Setup::default()
    };
    let fx = fixture_with(FakeHarness::scripted(vec![]), 1024, setup).await;
    let unknown =
        json!({"state": "unknown", "version": null, "sentence": null, "path": null, "image": null});
    let (status, body) = fx.call(Method::GET, "/v1/programs", None).await;
    assert_eq!(
        (status, body["container_engine"].clone()),
        (StatusCode::OK, unknown.clone()),
        "{body}"
    );
    let (status, body) = fx
        .call(Method::POST, "/v1/programs/check", Some(json!({})))
        .await;
    assert_eq!(
        (status, body["container_engine"].clone()),
        (StatusCode::OK, unknown),
        "{body}"
    );
    let fake = fx.docker.as_ref().unwrap();
    assert!(
        fake.calls().is_empty(),
        "nothing wants the engine: it never ran"
    );
}

#[tokio::test]
async fn with_a_container_default_a_check_reads_the_engine_and_the_image() {
    let setup = Setup {
        programs: true,
        docker: true,
        ..Setup::default()
    };
    let fx = fixture_with(FakeHarness::scripted(vec![]), 1024, setup).await;
    let fake = fx.docker.as_ref().unwrap();
    let (status, body) = fx
        .call(
            Method::PUT,
            "/v1/settings/agent-defaults",
            Some(json!({ "queue_limit": null, "isolation": { "default": "container" } })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (_, body) = fx.call(Method::GET, "/v1/programs", None).await;
    assert_eq!(
        body["container_engine"]["state"], "unknown",
        "a read runs nothing"
    );
    assert!(fake.calls().is_empty());
    let (status, body) = fx
        .call(Method::POST, "/v1/programs/check", Some(json!({})))
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        body["container_engine"],
        json!({
            "state": "ready", "version": "27.3.1", "sentence": null,
            "path": fake.file().display().to_string(),
            "image": { "name": "smithagents-agent:1", "state": "missing",
                       "sentence": "The image smithagents-agent:1 is not on this runtime. Build one in Settings, or name an image that holds git and the agent program." },
        })
    );
    assert_eq!(
        fx.call(Method::GET, "/v1/programs", None).await.1["container_engine"],
        body["container_engine"]
    );
    assert_eq!(fake.calls().len(), 2);
}

/// Chooses `container` as the runtime's default isolation, so the engine is wanted.
async fn want_containers(fx: &Fx) {
    let (status, body) = fx
        .call(
            Method::PUT,
            "/v1/settings/agent-defaults",
            Some(json!({ "queue_limit": null, "isolation": { "default": "container" } })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
}

/// The image's status as the programs route holds it now.
async fn image_state(fx: &Fx) -> Value {
    let (status, body) = fx.call(Method::GET, "/v1/programs", None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    body["container_engine"]["image"].clone()
}

/// Waits, at most 10 s, until the image's state is `want`.
async fn wait_until_image(fx: &Fx, want: &str) {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let image = image_state(fx).await;
        if image["state"] == want {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "the image never became {want}: {image}"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

#[tokio::test]
async fn the_build_runs_nothing_while_containers_are_not_wanted() {
    let fx = fixture_with(
        FakeHarness::scripted(vec![]),
        1024,
        Setup {
            programs: true,
            docker: true,
            ..Setup::default()
        },
    )
    .await;
    let (status, body) = fx
        .call(Method::POST, "/v1/container-image/build", None)
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_error(&body, "container_unavailable");
    assert_eq!(body["message"], BUILD_NEEDS_CONTAINERS);
    assert!(
        fx.docker.as_ref().unwrap().calls().is_empty(),
        "nothing wants the engine"
    );
}

#[tokio::test]
async fn a_build_answers_building_at_once_and_ends_present() {
    let fx = fixture_with(
        FakeHarness::scripted(vec![]),
        1024,
        Setup {
            programs: true,
            docker: true,
            ..Setup::default()
        },
    )
    .await;
    want_containers(&fx).await;
    let (status, body) = fx
        .call(Method::POST, "/v1/container-image/build", None)
        .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{body}");
    assert_eq!(body["container_engine"]["image"]["state"], "building");
    wait_until_image(&fx, "present").await;
    let fake = fx.docker.as_ref().unwrap();
    assert_eq!(
        fake.calls()
            .iter()
            .filter(|c| c.args == build_args(BUILT_IMAGE))
            .count(),
        1
    );
    assert_eq!(
        std::fs::read_to_string(fake.dir().join("build.dockerfile")).unwrap(),
        DOCKERFILE
    );
}

#[tokio::test]
async fn a_second_build_while_one_runs_is_image_building() {
    let fx = fixture_with(
        FakeHarness::scripted(vec![]),
        1024,
        Setup {
            programs: true,
            docker: true,
            ..Setup::default()
        },
    )
    .await;
    fx.docker.as_ref().unwrap().set("hang", "build");
    want_containers(&fx).await;
    let first = fx
        .call(Method::POST, "/v1/container-image/build", None)
        .await;
    assert_eq!(first.0, StatusCode::ACCEPTED);
    assert!(
        fx.state.tasks.active_count() >= 1,
        "the build is a task of the daemon's scope"
    );
    let (status, body) = fx
        .call(Method::POST, "/v1/container-image/build", None)
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_error(&body, "image_building");
    assert_eq!(body["message"], IMAGE_BUILDING);
    // The hung build ends with the scope, and its group is gone before the
    // test ends.
    let pid_file = fx.docker.as_ref().unwrap().dir().join("hang.pid");
    let deadline = Instant::now() + Duration::from_secs(10);
    let group = loop {
        if let Some(pid) = std::fs::read_to_string(&pid_file)
            .ok()
            .and_then(|text| text.trim().parse::<i32>().ok())
        {
            break pid;
        }
        assert!(Instant::now() < deadline, "the hung build never started");
        tokio::time::sleep(Duration::from_millis(50)).await;
    };
    fx.state.tasks.cancel();
    let gone = || {
        rustix::process::Pid::from_raw(group)
            .is_none_or(|pid| rustix::process::test_kill_process_group(pid).is_err())
    };
    let deadline = Instant::now() + Duration::from_secs(10);
    while !gone() {
        assert!(
            Instant::now() < deadline,
            "the hung build's group outlived the cancel"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

#[tokio::test]
async fn a_failed_build_is_failed_with_its_line() {
    let fx = fixture_with(
        FakeHarness::scripted(vec![]),
        1024,
        Setup {
            programs: true,
            docker: true,
            ..Setup::default()
        },
    )
    .await;
    fx.docker.as_ref().unwrap().set("build", "22");
    want_containers(&fx).await;
    let first = fx
        .call(Method::POST, "/v1/container-image/build", None)
        .await;
    assert_eq!(first.0, StatusCode::ACCEPTED);
    wait_until_image(&fx, "failed").await;
    assert_eq!(
        image_state(&fx).await["sentence"],
        "The image build failed: fake-docker: the build failed"
    );
}

#[tokio::test]
async fn the_build_refuses_an_engine_that_is_not_ready_with_its_sentence() {
    let fx = fixture_with(
        FakeHarness::scripted(vec![]),
        1024,
        Setup {
            programs: true,
            docker: true,
            ..Setup::default()
        },
    )
    .await;
    let fake = fx.docker.as_ref().unwrap();
    // `too_old` makes the engine's own sentence differ from `NOT_RUNNING`, the
    // route's fallback, so a route that dropped the sentence would show.
    fake.set("state", "too_old");
    want_containers(&fx).await;
    let (status, body) = fx
        .call(Method::POST, "/v1/container-image/build", None)
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_error(&body, "container_unavailable");
    let message = body["message"].as_str().unwrap_or_default().to_owned();
    assert_ne!(message, NOT_RUNNING, "the fallback sentence was shown");
    assert!(
        message.contains("is older than SmithAgents needs (20.10 or later)."),
        "{message}"
    );
    // The refusal leaves no build: the image is not `building`, and a second
    // press is refused for the same reason, not as a build running.
    assert_ne!(image_state(&fx).await["state"], "building");
    let (status, again) = fx
        .call(Method::POST, "/v1/container-image/build", None)
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{again}");
    assert_error(&again, "container_unavailable");
    assert_eq!(again["message"], message);
    assert!(fake
        .calls()
        .iter()
        .all(|c| c.args.first().map(String::as_str) != Some("build")));
}

#[tokio::test]
async fn the_program_routes_are_unavailable_where_no_status_is_connected() {
    let fx = default_fx().await;
    for (method, uri, body) in [
        (Method::GET, "/v1/programs", None),
        (Method::POST, "/v1/container-image/build", None),
        (Method::POST, "/v1/programs/check", Some(json!({}))),
        (
            Method::POST,
            "/v1/programs/claude_code/try-again",
            Some(json!({})),
        ),
    ] {
        let (status, body) = fx.call(method, uri, body).await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{body}");
        assert_error(&body, "programs_unavailable");
        assert_eq!(body["message"], "the program status is not connected");
    }
}

#[tokio::test]
async fn the_sign_in_routes_answer_503_without_the_service() {
    let fx = default_fx().await;
    for (method, path, body) in [
        (Method::GET, "/v1/sign-ins", None),
        (Method::POST, "/v1/sign-ins/check", Some(json!({}))),
        (
            Method::PUT,
            "/v1/sign-ins/settings",
            Some(json!({"interval_mins": 15})),
        ),
        (
            Method::PUT,
            "/v1/sign-ins/agents/claude_code",
            Some(json!({"choice": "machine", "label": null, "assigned_on": null})),
        ),
        (
            Method::POST,
            "/v1/sign-ins/agents/claude_code/sign-out",
            Some(json!({})),
        ),
    ] {
        let (status, body) = fx.call(method, path, body).await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{body}");
        assert_error(&body, "sign_ins_unavailable");
        assert_eq!(body["message"], "the sign-in service is not connected");
    }
}

async fn programs_fx() -> Fx {
    let setup = Setup {
        programs: true,
        ..Setup::default()
    };
    fixture_with(FakeHarness::scripted(vec![]), 1024, setup).await
}

/// Claude Code's `hold` member of a program status answer.
fn claude_hold(body: &Value) -> &Value {
    &body["programs"][0]["hold"]
}

async fn hold_claude(fx: &Fx, reason: HoldReason, until: Option<chrono::DateTime<chrono::Utc>>) {
    let programs = fx
        .state
        .programs
        .as_ref()
        .unwrap_or_else(|| panic!("the fixture has no program status"));
    programs
        .set_hold(AgentProgram::ClaudeCode, reason, until, None)
        .await
        .unwrap_or_else(|e| panic!("the hold could not be set: {e}"));
}

#[tokio::test]
async fn try_again_ends_a_hold_and_answers_the_status() {
    let fx = programs_fx().await;
    let until = fx.clock.now() + chrono::Duration::minutes(15);
    hold_claude(&fx, HoldReason::Failing, Some(until)).await;
    let (_, before) = fx.call(Method::GET, "/v1/programs", None).await;
    assert_eq!(claude_hold(&before)["probing"], false, "{before}");

    let (status, body) = fx
        .call(
            Method::POST,
            "/v1/programs/claude_code/try-again",
            Some(json!({})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(claude_hold(&body)["probing"], true, "{body}");
    assert_eq!(claude_hold(&body)["reason"], "failing", "{body}");
    let (_, read) = fx.call(Method::GET, "/v1/programs", None).await;
    assert_eq!(read, body, "the status the daemon holds is the answer");
}

#[tokio::test]
async fn try_again_on_a_program_that_is_not_held_answers_the_same_status() {
    let fx = programs_fx().await;
    let (_, read) = fx.call(Method::GET, "/v1/programs", None).await;
    for word in ["claude_code", "agy", "codex"] {
        let uri = format!("/v1/programs/{word}/try-again");
        let (status, body) = fx.call(Method::POST, &uri, Some(json!({}))).await;
        assert_eq!(status, StatusCode::OK, "{word}: {body}");
        assert_eq!(body, read, "{word}");
    }
    assert!(claude_hold(&read).is_null(), "{read}");
}

#[tokio::test]
async fn try_again_leaves_a_reason_it_does_not_lift() {
    // A newer daemon's word, stored: `set_hold` never writes one.
    let now: chrono::DateTime<chrono::Utc> = "2026-11-28T15:00:00Z".parse().unwrap();
    let setup = Setup {
        programs: true,
        stored_claude_hold: Some(HoldRecord {
            reason: HoldReason::Unrecognised,
            since: now,
            until: None,
            backoff_mins: 15,
            probing: false,
            under: None,
        }),
        ..Setup::default()
    };
    let fx = fixture_with(FakeHarness::scripted(vec![]), 1024, setup).await;
    let (_, before) = fx.call(Method::GET, "/v1/programs", None).await;
    let (status, body) = fx
        .call(
            Method::POST,
            "/v1/programs/claude_code/try-again",
            Some(json!({})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body, before);
    assert_eq!(claude_hold(&body)["reason"], "unrecognised", "{body}");
    assert_eq!(claude_hold(&body)["probing"], false, "{body}");
}

#[tokio::test]
async fn an_unknown_program_is_400_unknown_program() {
    let fx = programs_fx().await;
    hold_claude(&fx, HoldReason::Refused, None).await;
    let (_, before) = fx.call(Method::GET, "/v1/programs", None).await;
    for word in ["claude-code", "Claude_Code", "copilot"] {
        let uri = format!("/v1/programs/{word}/try-again");
        let (status, body) = fx.call(Method::POST, &uri, Some(json!({}))).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{word}: {body}");
        assert_error(&body, "unknown_program");
        assert_eq!(
            body["message"], "The program is claude_code, agy or codex.",
            "{word}: the sentence is fixed and never repeats the word"
        );
        assert!(!body.to_string().contains(word), "{word}: {body}");
    }
    let (_, after) = fx.call(Method::GET, "/v1/programs", None).await;
    assert_eq!(after, before, "nothing changed");
}

#[tokio::test]
async fn an_empty_program_segment_is_400_unknown_program() {
    // The router matches the empty segment (the path is `/v1/programs//try-again`)
    // and gives the handler an empty word, which is no program.
    let fx = programs_fx().await;
    hold_claude(&fx, HoldReason::Refused, None).await;
    let (_, before) = fx.call(Method::GET, "/v1/programs", None).await;
    let (status, body) = fx
        .call(Method::POST, "/v1/programs//try-again", Some(json!({})))
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_error(&body, "unknown_program");
    assert_eq!(body["message"], "The program is claude_code, agy or codex.");
    let (_, after) = fx.call(Method::GET, "/v1/programs", None).await;
    assert_eq!(after, before, "nothing changed");
}

#[tokio::test]
async fn try_again_needs_the_token() {
    let fx = programs_fx().await;
    let until = fx.clock.now() + chrono::Duration::minutes(15);
    hold_claude(&fx, HoldReason::Failing, Some(until)).await;
    for authorization in [None, Some("Bearer nope")] {
        let mut req = Request::builder()
            .method(Method::POST)
            .uri("/v1/programs/claude_code/try-again");
        if let Some(value) = authorization {
            req = req.header(header::AUTHORIZATION, value);
        }
        let req = req.body(Body::empty()).unwrap();
        let (status, body) = raw(&fx.state, req).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{authorization:?}");
        assert_error(&body, "unauthorized");
        assert!(body.get("programs").is_none(), "{body}");
    }
    let (_, read) = fx.call(Method::GET, "/v1/programs", None).await;
    assert_eq!(claude_hold(&read)["probing"], false, "{read}");
}

/// Writes a stand-in `claude` into `bin`: `--version` prints what the real
/// one prints, anything else prints nothing.
fn write_stand_in_claude(bin: &std::path::Path) {
    use std::os::unix::fs::PermissionsExt;
    let path = bin.join("claude");
    std::fs::write(
        &path,
        "#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then echo '2.1.332 (Claude Code)'; fi\n",
    )
    .unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

const CLAUDE_MISSING: &str = "Claude Code is not installed on this runtime: no claude where the daemon looks for it. Install it in Settings, Agent defaults, then Check again there.";

#[tokio::test]
async fn a_message_to_an_agent_whose_program_is_not_usable_is_refused_and_not_kept() {
    let setup = Setup {
        programs: true,
        ..Setup::default()
    };
    let fx = fixture_with(FakeHarness::scripted(vec![]), 64, setup).await;
    let repo = fx.add_repo().await;
    let agent = fx.state.service.create_agent(repo.id).await.unwrap();
    let (_, before) = fx
        .call(Method::GET, &format!("/v1/agents/{}", agent.id), None)
        .await;
    for path in [
        format!("/v1/agents/{}/messages", agent.id),
        format!("/v1/agents/{}/chat", agent.id),
    ] {
        let (status, body) = fx
            .call(Method::POST, &path, Some(json!({"text": "hello"})))
            .await;
        assert_eq!(status, StatusCode::CONFLICT, "{path}");
        assert_eq!(body["error"], "program_unavailable");
        assert_eq!(body["message"], CLAUDE_MISSING);
    }
    let (_, kept) = fx
        .call(
            Method::GET,
            &format!("/v1/agents/{}/messages", agent.id),
            None,
        )
        .await;
    assert_eq!(kept, json!([]));
    assert!(fx.harness.requests().is_empty());
    // The agent is as it was: not Dead, not Working, and free to be messaged.
    let (_, after) = fx
        .call(Method::GET, &format!("/v1/agents/{}", agent.id), None)
        .await;
    assert_eq!(after, before);
    assert!(!fx.state.service.turn_in_flight(agent.id));
}

#[tokio::test]
async fn a_message_to_an_agent_of_a_held_program_is_refused_on_both_routes_and_not_kept() {
    let setup = Setup {
        programs: true,
        ..Setup::default()
    };
    let fx = fixture_with(FakeHarness::scripted(vec![]), 64, setup).await;
    write_stand_in_claude(&fx.program_bin);
    let repo = fx.add_repo().await;
    let agent = fx.state.service.create_agent(repo.id).await.unwrap();
    let until = fx.clock.now() + chrono::Duration::minutes(15);
    hold_claude(&fx, HoldReason::Failing, Some(until)).await;
    let (_, before) = fx
        .call(Method::GET, &format!("/v1/agents/{}", agent.id), None)
        .await;
    let sentence = smithagents_server::program_hold::hold_sentence(
        AgentProgram::ClaudeCode,
        HoldReason::Failing,
        false,
    );
    for path in [
        format!("/v1/agents/{}/messages", agent.id),
        format!("/v1/agents/{}/chat", agent.id),
    ] {
        let (status, body) = fx
            .call(Method::POST, &path, Some(json!({"text": "hello"})))
            .await;
        assert_eq!(status, StatusCode::CONFLICT, "{path}");
        assert_eq!(
            body,
            json!({"error": "program_held", "message": sentence}),
            "{path}"
        );
    }
    let (_, kept) = fx
        .call(
            Method::GET,
            &format!("/v1/agents/{}/messages", agent.id),
            None,
        )
        .await;
    assert_eq!(kept, json!([]));
    assert!(fx.harness.requests().is_empty());
    let (_, after) = fx
        .call(Method::GET, &format!("/v1/agents/{}", agent.id), None)
        .await;
    assert_eq!(after, before);
    assert!(!fx.state.service.turn_in_flight(agent.id));
}

#[tokio::test]
async fn new_agent_takes_an_isolation() {
    let fx = default_fx().await;
    let repo = fx.add_repo().await;
    let new_agent = |body: Value| fx.call(Method::POST, "/v1/agents", Some(body));
    let (status, body) = new_agent(json!({"repo_id": repo.id, "isolation": "folder"})).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_error(&body, "invalid_isolation");
    assert_eq!(
        body["message"],
        "A folder is for a repository without source control."
    );
    let (status, body) = new_agent(json!({"repo_id": repo.id, "isolation": "sideways"})).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(fx.agents().await, json!([]), "nothing was made");
    let (status, body) = new_agent(json!({"repo_id": repo.id, "isolation": "worktree"})).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["isolation"], "worktree");
    // No member and `null` are the same: the default.
    let (status, body) = new_agent(json!({"repo_id": repo.id, "isolation": null})).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["isolation"], "worktree");
}

#[tokio::test]
async fn new_agent_takes_the_program_named_or_the_default_and_refuses_one_not_usable() {
    let setup = Setup {
        programs: true,
        ..Setup::default()
    };
    let fx = fixture_with(FakeHarness::scripted(vec![]), 64, setup).await;
    let repo = fx.add_repo().await;
    // The program status's manager, not `fx.state.plugins`.
    let plugins = fx.program_plugins.clone().unwrap();
    let new_agent = |body: Value| fx.call(Method::POST, "/v1/agents", Some(body));
    // Missing (the empty folder): New agent says what a message says.
    let (status, body) = new_agent(json!({"repo_id": repo.id})).await;
    assert_eq!(
        (status, body["error"].clone()),
        (StatusCode::CONFLICT, json!("program_unavailable"))
    );
    assert_eq!(body["message"], CLAUDE_MISSING);
    let (status, body) = new_agent(json!({"repo_id": repo.id, "program": "codex"})).await;
    assert_eq!(
        (status, body["error"].clone()),
        (StatusCode::CONFLICT, json!("program_unavailable"))
    );
    assert_eq!(body["message"], "This daemon cannot run Codex yet.");
    plugins.set_enabled("claude-code", false).await.unwrap();
    let (status, body) = new_agent(json!({"repo_id": repo.id})).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(body["message"], "Claude Code is turned off on this runtime, so a new agent cannot be given it. Turn its plugin on, or choose another program.");
    let (status, body) = new_agent(json!({"repo_id": repo.id, "program": "copilot"})).await;
    assert_eq!(
        (status, body["error"].clone()),
        (StatusCode::BAD_REQUEST, json!("bad_request"))
    );
    assert_eq!(fx.agents().await, json!([]), "nothing was made");
    // Usable: a stand-in claude in the status's folder, then the plugin on
    // again (enabling forgets the held answer, so the next question checks).
    write_stand_in_claude(&fx.program_bin);
    plugins.set_enabled("claude-code", true).await.unwrap();
    let (status, body) = new_agent(json!({"repo_id": repo.id})).await;
    assert_eq!(
        (status, body["program"].clone()),
        (StatusCode::OK, json!("claude_code"))
    );
    let (status, body) = new_agent(json!({"repo_id": repo.id, "program": "claude_code"})).await;
    assert_eq!(
        (status, body["program"].clone()),
        (StatusCode::OK, json!("claude_code"))
    );
    // The runtime's default program, when the body names none.
    let (status, body) = fx
        .call(
            Method::PUT,
            "/v1/settings/agent-defaults",
            Some(json!({"queue_limit": null, "program": "codex"})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, body) = new_agent(json!({"repo_id": repo.id})).await;
    assert_eq!(
        (status, body["message"].clone()),
        (
            StatusCode::CONFLICT,
            json!("This daemon cannot run Codex yet.")
        )
    );
}

#[tokio::test]
async fn an_intent_s_program_is_set_by_a_route_and_its_send_is_refused_when_it_cannot_run() {
    let setup = Setup {
        programs: true,
        ..Setup::default()
    };
    let fx = fixture_with(FakeHarness::scripted(vec![]), 1024, setup).await;
    let repo = fx.add_repo().await;
    let intent = fx.complete_intent(&repo, "Faster builds", &[]).await;
    let id = intent["id"].as_str().unwrap();
    let program_path = format!("/v1/intents/{id}/program");
    let program_uri = program_path.as_str();
    let set = |body: Value| fx.call(Method::PUT, program_uri, Some(body));

    let (status, body) = set(json!({"program": "codex"})).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["program"], "codex");
    // The member must be there: a body without it is no request to clear it.
    let (status, body) = set(json!({})).await;
    assert_eq!(
        (status, body["error"].clone()),
        (StatusCode::BAD_REQUEST, json!("bad_request"))
    );
    assert_eq!(fx.get_intent(id).await["program"], "codex");
    let (status, body) = set(json!({"program": "copilot"})).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(fx.get_intent(id).await["program"], "codex");

    // Send under a program that cannot run: refused with its sentence.
    let send_path = format!("/v1/intents/{id}/send");
    let send_uri = send_path.as_str();
    let send = || fx.call(Method::POST, send_uri, None);
    let (status, body) = send().await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["error"], "program_unavailable");
    assert_eq!(body["message"], "This daemon cannot run Codex yet.");
    let (status, body) = set(json!({"program": null})).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["program"], Value::Null);
    let (status, body) = send().await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["error"], "program_unavailable");
    assert_eq!(body["message"], CLAUDE_MISSING);
    assert_eq!(fx.get_intent(id).await["state"], "complete");

    // Usable: it starts, and once Sent the program is no longer the intent's to set.
    let plugins = fx.program_plugins.clone().unwrap();
    write_stand_in_claude(&fx.program_bin);
    plugins.set_enabled("claude-code", true).await.unwrap();
    let (status, body) = send().await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["state"], "sent");
    let (status, body) = set(json!({"program": "claude_code"})).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["error"], "invalid_state");
}

#[tokio::test]
async fn send_under_a_hold_queues_the_intent_with_no_start_error() {
    let fx = default_fx().await;
    let repo = fx.add_repo().await;
    let intent = fx.complete_intent(&repo, "Faster builds", &[]).await;
    let id = intent["id"].as_str().unwrap();
    fx.probe.set_memory(Some(MemoryReading {
        available_bytes: GIB,
        total_bytes: 16 * GIB,
    }));
    fx.limits.sample_now().await;
    fx.set_limits(json!({ "memory_min_free_gb": 8 })).await;

    // A hold is not an error: the intent waits in the queue.
    let (status, body) = fx
        .call(Method::POST, &format!("/v1/intents/{id}/send"), None)
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["state"], "queued", "{body}");
    assert_eq!(body.get("last_start_error"), Some(&Value::Null), "{body}");
    assert_eq!(fx.agents().await, json!([]));
    let (_, limits) = fx.call(Method::GET, "/v1/limits", None).await;
    assert_eq!(limits["holds"][0]["kind"], "memory", "{limits}");
}

#[tokio::test]
async fn with_a_limit_on_a_store_the_gate_cannot_read_is_a_500_and_nothing_starts() {
    let setup = Setup {
        file_db: true,
        ..Setup::default()
    };
    let fx = fixture_with(FakeHarness::scripted(vec![]), 1024, setup).await;
    let repo = fx.add_repo().await;
    let intent = fx.complete_intent(&repo, "Faster builds", &[]).await;
    let id = intent["id"].as_str().unwrap();
    fx.set_limits(json!({ "tokens_per_day": 5_000_000 })).await;
    let raw = sqlx::SqlitePool::connect_with(
        sqlx::sqlite::SqliteConnectOptions::new().filename(fx.tmp.path().join("smithagents.db")),
    )
    .await
    .unwrap();
    sqlx::query("DROP TABLE plan_windows")
        .execute(&raw)
        .await
        .unwrap();

    let (status, body) = fx
        .call(Method::POST, &format!("/v1/intents/{id}/send"), None)
        .await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{body}");
    assert_error(&body, "store_error");
    let after = fx.get_intent(id).await;
    assert_eq!(after["state"], "complete", "{after}");
    assert_eq!(after["last_start_error"], Value::Null, "{after}");
    assert_eq!(fx.agents().await, json!([]));

    let (status, body) = fx.call(Method::GET, "/v1/limits", None).await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{body}");
    assert_error(&body, "store_error");
}

#[tokio::test]
async fn oversized_intent_body_is_rejected() {
    let fx = default_fx().await;
    let huge = "x".repeat(2 * 1024 * 1024);
    let (status, _) = fx
        .call(
            Method::POST,
            "/v1/intents",
            Some(json!({ "seed": { "text": huge } })),
        )
        .await;
    assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE);
}

#[tokio::test]
async fn intent_events_arrive_over_the_websocket() {
    let fx = default_fx().await;
    let repo = fx.add_repo().await;
    let addr = fx.serve().await;
    let mut ws = ws_connect(addr, "").await;
    wait_for_clients(&fx.state, 1).await;

    fx.harness.script_structured(vec![pass1("Events", 1)]);
    let created = fx.text_intent(&repo, "watch me").await;
    let id = created["id"].as_str().unwrap().to_owned();

    let mut kinds = Vec::new();
    let mut saw_created = false;
    let mut saw_questions = false;
    while !saw_questions {
        let event = next_event(&mut ws).await;
        match &event.kind {
            EventKind::IntentCreated(i) if i.id.to_string() == id => {
                saw_created = true;
                kinds.push("intent_created");
            }
            EventKind::IntentUpdated(i) if i.id.to_string() == id => {
                kinds.push("intent_updated");
                saw_questions = matches!(i.phase, smithagents_core::intent::Phase::Questions);
            }
            _ => {}
        }
    }
    assert!(saw_created, "{kinds:?}");
    assert_eq!(kinds[0], "intent_created");
    assert!(kinds.contains(&"intent_updated"));
}

#[tokio::test]
async fn full_loop_over_http_ends_with_the_dependent_starting() {
    // Turns: the chat agent's reply, then the two intent agents.
    let harness = FakeHarness::scripted(vec![turn_done(), turn_done(), turn_done()]);
    let fx = fixture(harness, 4096).await;
    let repo = fx.add_repo().await;
    let chat = fx.create_agent(&repo).await;
    let (status, body) = fx
        .call(
            Method::POST,
            &format!("/v1/agents/{}/messages", chat.id),
            Some(json!({ "text": "we should make the build faster" })),
        )
        .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{body}");

    // Intent A from the chat.
    fx.harness
        .script_structured(vec![pass1("Speed up builds", 1), pass2(&[])]);
    let (status, a) = fx
        .call(
            Method::POST,
            "/v1/intents",
            Some(json!({ "seed": { "chat": { "agent_id": chat.id } } })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{a}");
    let a_id = a["id"].as_str().unwrap().to_owned();
    let drafted = fx
        .wait_intent(&a_id, |i| i["phase"]["kind"] == "questions")
        .await;
    let q = &drafted["content"]["questions"][0];
    let (status, body) = fx
        .call(
            Method::POST,
            &format!(
                "/v1/intents/{a_id}/questions/{}/answer",
                q["id"].as_str().unwrap()
            ),
            Some(json!({ "option_id": q["options"][0]["id"] })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let reviewing = fx
        .wait_intent(&a_id, |i| i["phase"]["kind"] == "review")
        .await;
    let mut last = reviewing.clone();
    for section in ["preconditions", "criteria", "stories"] {
        for item in reviewing["content"][section].as_array().unwrap() {
            let (_, body) = fx
                .call(
                    Method::POST,
                    &format!(
                        "/v1/intents/{a_id}/items/{}/accept",
                        item["id"].as_str().unwrap()
                    ),
                    None,
                )
                .await;
            last = body;
        }
    }
    assert_eq!(last["state"], "complete", "{last}");

    // Intent B depends on A.
    let b = fx
        .complete_intent(&repo, "Cache the builds", &[json!(a_id)])
        .await;
    let b_id = b["id"].as_str().unwrap().to_owned();

    // B waits for A.
    let (status, sent_b) = fx
        .call(Method::POST, &format!("/v1/intents/{b_id}/send"), None)
        .await;
    assert_eq!(status, StatusCode::OK, "{sent_b}");
    assert_eq!(sent_b["state"], "queued");

    // A starts at once.
    let (status, sent_a) = fx
        .call(Method::POST, &format!("/v1/intents/{a_id}/send"), None)
        .await;
    assert_eq!(status, StatusCode::OK, "{sent_a}");
    let a_sent = fx.wait_intent(&a_id, |i| i["state"] == "sent").await;
    assert!(a_sent["agent_id"].is_string());
    assert_eq!(fx.get_intent(&b_id).await["state"], "queued");

    // Resolving A lets the scheduler start B.
    let (status, resolved) = fx
        .call(Method::POST, &format!("/v1/intents/{a_id}/resolve"), None)
        .await;
    assert_eq!(status, StatusCode::OK, "{resolved}");
    assert_eq!(resolved["state"], "resolved");
    let b_sent = fx.wait_intent(&b_id, |i| i["state"] == "sent").await;
    assert!(b_sent["agent_id"].is_string());
}

#[tokio::test]
async fn cors_preflight_needs_no_token() {
    let fx = default_fx().await;
    let req = Request::builder()
        .method(Method::OPTIONS)
        .uri("/v1/agents")
        .header(header::HOST, "127.0.0.1")
        .header(header::ORIGIN, "http://localhost:5173")
        .header(header::ACCESS_CONTROL_REQUEST_METHOD, "POST")
        .header(
            header::ACCESS_CONTROL_REQUEST_HEADERS,
            "authorization,content-type",
        )
        .header("access-control-request-private-network", "true")
        .body(Body::empty())
        .unwrap();
    let resp = router(fx.state.clone()).oneshot(req).await.unwrap();
    assert!(resp.status().is_success(), "{}", resp.status());
    let h = resp.headers();
    assert!(!h.contains_key("access-control-allow-private-network"));
    assert_eq!(
        h[header::ACCESS_CONTROL_ALLOW_ORIGIN],
        "http://localhost:5173"
    );
    let allow_headers = h[header::ACCESS_CONTROL_ALLOW_HEADERS]
        .to_str()
        .unwrap()
        .to_ascii_lowercase();
    assert!(allow_headers.contains("authorization"), "{allow_headers}");
    assert!(allow_headers.contains("content-type"), "{allow_headers}");
    let methods = h[header::ACCESS_CONTROL_ALLOW_METHODS].to_str().unwrap();
    for m in ["GET", "POST", "PUT", "PATCH", "OPTIONS"] {
        assert!(methods.contains(m), "{methods}");
    }
    assert!(h.contains_key(header::ACCESS_CONTROL_MAX_AGE));
}

#[tokio::test]
async fn cors_headers_on_401_and_on_success() {
    let fx = default_fx().await;
    let req = Request::builder()
        .uri("/v1/health")
        .header(header::HOST, "127.0.0.1")
        .header(header::ORIGIN, "http://localhost:5173")
        .body(Body::empty())
        .unwrap();
    let resp = router(fx.state.clone()).oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(
        resp.headers()[header::ACCESS_CONTROL_ALLOW_ORIGIN],
        "http://localhost:5173"
    );

    let req = Request::builder()
        .uri("/v1/health")
        .header(header::HOST, "127.0.0.1")
        .header(header::ORIGIN, "http://localhost:5173")
        .header(header::AUTHORIZATION, format!("Bearer {TOKEN}"))
        .body(Body::empty())
        .unwrap();
    let resp = router(fx.state.clone()).oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(
        resp.headers()[header::ACCESS_CONTROL_ALLOW_ORIGIN],
        "http://localhost:5173"
    );
}

#[tokio::test]
async fn cors_does_not_weaken_ws_token_check() {
    let fx = default_fx().await;
    let addr = fx.serve().await;
    let mut req = format!("ws://{addr}/v1/events")
        .into_client_request()
        .unwrap();
    req.headers_mut()
        .insert(header::ORIGIN, "http://localhost:5173".parse().unwrap());
    req.headers_mut()
        .insert(header::AUTHORIZATION, "Bearer wrong".parse().unwrap());
    match tokio_tungstenite::connect_async(req).await.unwrap_err() {
        tokio_tungstenite::tungstenite::Error::Http(resp) => {
            assert_eq!(resp.status(), StatusCode::UNAUTHORIZED)
        }
        other => panic!("unexpected {other:?}"),
    }
}

// ------------------------------------------------------------------ chat

fn completed() -> HarnessEvent {
    HarnessEvent::TurnCompleted {
        session_id: "s".into(),
        is_error: false,
        result_text: None,
    }
}

fn text(t: &str) -> HarnessEvent {
    HarnessEvent::AssistantText { text: t.into() }
}

async fn post_chat(fx: &Fx, id: AgentId, body: Value) -> axum::response::Response {
    let req = Request::builder()
        .method(Method::POST)
        .uri(format!("/v1/agents/{id}/chat"))
        .header(header::HOST, "127.0.0.1")
        .header(header::AUTHORIZATION, format!("Bearer {TOKEN}"))
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(body.to_string()))
        .unwrap();
    router(fx.state.clone()).oneshot(req).await.unwrap()
}

/// Parsed SSE events: JSON of each `data:` line, `[DONE]` as a string.
fn parse_sse(raw: &str) -> Vec<Value> {
    raw.split("\n\n")
        .filter_map(|block| {
            let data: Vec<&str> = block
                .lines()
                .filter(|l| !l.starts_with(':'))
                .filter_map(|l| l.strip_prefix("data: "))
                .collect();
            if data.is_empty() {
                return None;
            }
            let data = data.join("\n");
            Some(if data == "[DONE]" {
                Value::String(data)
            } else {
                serde_json::from_str(&data).unwrap()
            })
        })
        .collect()
}

async fn chat_body(resp: axum::response::Response) -> String {
    let bytes = tokio::time::timeout(Duration::from_secs(10), resp.into_body().collect())
        .await
        .expect("stream did not end")
        .unwrap()
        .to_bytes();
    String::from_utf8(bytes.to_vec()).unwrap()
}

fn types(events: &[Value]) -> Vec<String> {
    events
        .iter()
        .map(|e| match e {
            Value::String(s) => s.clone(),
            v => v["type"].as_str().unwrap().to_string(),
        })
        .collect()
}

async fn wait_agent_state(fx: &Fx, id: AgentId, want: &str) {
    for _ in 0..200 {
        let (_, body) = fx.call(Method::GET, "/v1/agents", None).await;
        if body
            .as_array()
            .unwrap()
            .iter()
            .any(|a| a["id"] == json!(id) && a["state"] == want)
        {
            return;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("agent never reached {want}");
}

#[tokio::test]
async fn chat_streams_a_normal_turn() {
    let harness = FakeHarness::scripted(vec![vec![text("Hello"), text(", world"), completed()]]);
    let fx = fixture(harness, 1024).await;
    let agent = fx.create_agent(&fx.add_repo().await).await;
    let resp = post_chat(&fx, agent.id, json!({ "text": "hi" })).await;
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(resp.headers()[header::CONTENT_TYPE], "text/event-stream");
    assert_eq!(resp.headers()[header::CACHE_CONTROL], "no-cache");
    assert_eq!(resp.headers()["x-vercel-ai-ui-message-stream"], "v1");
    let events = parse_sse(&chat_body(resp).await);
    assert_eq!(
        types(&events),
        [
            "start",
            "start-step",
            "text-start",
            "text-delta",
            "text-delta",
            "text-end",
            "finish-step",
            "finish",
            "[DONE]"
        ]
    );
    let joined: String = events
        .iter()
        .filter(|e| e["type"] == "text-delta")
        .map(|e| e["delta"].as_str().unwrap())
        .collect();
    assert_eq!(joined, "Hello, world");
    assert!(events[0]["messageId"].is_string());
    assert_eq!(events[2]["id"], "t1");
}

#[tokio::test]
async fn chat_while_a_turn_runs_is_409_json() {
    let harness = FakeHarness::scripted(vec![vec![text("a"), completed()]])
        .with_delay(Duration::from_millis(300));
    let fx = fixture(harness, 1024).await;
    let agent = fx.create_agent(&fx.add_repo().await).await;
    let first = post_chat(&fx, agent.id, json!({ "text": "one" })).await;
    assert_eq!(first.status(), StatusCode::OK);
    let second = post_chat(&fx, agent.id, json!({ "text": "two" })).await;
    assert_eq!(second.status(), StatusCode::CONFLICT);
    assert_ne!(second.headers()[header::CONTENT_TYPE], "text/event-stream");
    let body: Value = serde_json::from_str(&chat_body(second).await).unwrap();
    assert_error(&body, "turn_in_progress");
    chat_body(first).await;
}

#[tokio::test]
async fn chat_rejects_unknown_agent_empty_text_and_missing_token() {
    let fx = default_fx().await;
    let agent = fx.create_agent(&fx.add_repo().await).await;

    let resp = post_chat(&fx, AgentId::new(), json!({ "text": "hi" })).await;
    assert_eq!(resp.status(), StatusCode::NOT_FOUND);
    let body: Value = serde_json::from_str(&chat_body(resp).await).unwrap();
    assert_error(&body, "agent_not_found");

    for t in ["", "  \n\t "] {
        let resp = post_chat(&fx, agent.id, json!({ "text": t })).await;
        assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
        let body: Value = serde_json::from_str(&chat_body(resp).await).unwrap();
        assert_error(&body, "bad_request");
    }

    let req = Request::builder()
        .method(Method::POST)
        .uri(format!("/v1/agents/{}/chat", agent.id))
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(json!({ "text": "hi" }).to_string()))
        .unwrap();
    let (status, body) = raw(&fx.state, req).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_error(&body, "unauthorized");
}

#[tokio::test]
async fn chat_failed_turn_streams_an_error_then_finishes_and_agent_is_dead() {
    let harness = FakeHarness::scripted(vec![vec![
        text("partial"),
        completed(),
        HarnessEvent::Failed {
            message: "exit status 1".into(),
        },
    ]]);
    let fx = fixture(harness, 1024).await;
    let agent = fx.create_agent(&fx.add_repo().await).await;
    let resp = post_chat(&fx, agent.id, json!({ "text": "hi" })).await;
    let events = parse_sse(&chat_body(resp).await);
    let t = types(&events);
    assert_eq!(
        t,
        [
            "start",
            "start-step",
            "text-start",
            "text-delta",
            "text-end",
            "error",
            "finish-step",
            "finish",
            "[DONE]"
        ]
    );
    assert_eq!(events[5]["errorText"], "The agent stopped unexpectedly.");
    wait_agent_state(&fx, agent.id, "dead").await;
}

#[tokio::test]
async fn chat_client_drop_does_not_cancel_the_turn() {
    let harness = FakeHarness::scripted(vec![
        vec![text("one"), text("two"), text("three"), completed()],
        vec![text("again"), completed()],
    ])
    .with_delay(Duration::from_millis(50));
    let fx = fixture(harness, 1024).await;
    let agent = fx.create_agent(&fx.add_repo().await).await;
    let resp = post_chat(&fx, agent.id, json!({ "text": "hi" })).await;
    let mut body = resp.into_body();
    // Read until the first text delta arrives, then drop the connection.
    let mut seen = String::new();
    while !seen.contains("text-delta") {
        let frame = tokio::time::timeout(Duration::from_secs(5), body.frame())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        seen.push_str(&String::from_utf8_lossy(frame.data_ref().unwrap()));
    }
    drop(body);

    wait_agent_state(&fx, agent.id, "done").await;
    let (_, msgs) = fx
        .call(
            Method::GET,
            &format!("/v1/agents/{}/messages", agent.id),
            None,
        )
        .await;
    let msgs: Vec<ChatMessage> = serde_json::from_value(msgs).unwrap();
    let reply = msgs.iter().find(|m| m.role == Role::Assistant).unwrap();
    assert_eq!(reply.text, "onetwothree");

    let resp = post_chat(&fx, agent.id, json!({ "text": "next" })).await;
    assert_eq!(resp.status(), StatusCode::OK);
    let events = parse_sse(&chat_body(resp).await);
    assert_eq!(types(&events).last().unwrap(), "[DONE]");
    assert_eq!(events[3]["delta"], "again");
}

#[tokio::test]
async fn chat_without_deltas_has_no_text_part_but_still_finishes() {
    let harness = FakeHarness::scripted(vec![vec![completed()]]);
    let fx = fixture(harness, 1024).await;
    let agent = fx.create_agent(&fx.add_repo().await).await;
    let resp = post_chat(&fx, agent.id, json!({ "text": "hi" })).await;
    let events = parse_sse(&chat_body(resp).await);
    assert_eq!(
        types(&events),
        ["start", "start-step", "finish-step", "finish", "[DONE]"]
    );
}

#[tokio::test]
async fn chat_to_a_closed_agent_is_409_agent_closed() {
    let fx = default_fx().await;
    let agent = fx.create_agent(&fx.add_repo().await).await;
    let (status, _) = fx
        .call(
            Method::POST,
            &format!("/v1/agents/{}/close", agent.id),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let resp = post_chat(&fx, agent.id, json!({ "text": "hi" })).await;
    assert_eq!(resp.status(), StatusCode::CONFLICT);
    let body: Value = serde_json::from_str(&chat_body(resp).await).unwrap();
    assert_error(&body, "agent_closed");
}

#[tokio::test]
async fn create_takes_a_kind_and_refuses_an_unknown_one() {
    let fx = default_fx().await;
    let repo = fx.add_repo().await;
    let (status, body) = fx
        .call(
            Method::POST,
            "/v1/intents",
            Some(json!({ "repo_id": repo.id, "kind": "new_feature", "seed": { "text": "x" } })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    assert_eq!(body["content"]["kind"], "new_feature");

    // An unknown enum name fails body parsing, which the API answers as `bad_request`.
    let (status, body) = fx
        .call(
            Method::POST,
            "/v1/intents",
            Some(json!({ "repo_id": repo.id, "kind": "feature", "seed": { "text": "x" } })),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_error(&body, "bad_request");
}

// ------------------------------------------------ an agent from a local branch

/// The identity a record names the repository of [`Fx::widgets`] by.
const WIDGETS: &str = "github.com/octo-org/widgets";
/// The refusals of a start from a branch (`invalid_branch`, `branch_not_found`).
const INVALID_BRANCH: &str = "that is not a valid branch name";
const BRANCH_NOT_FOUND: &str = "the repository has no local branch of that name";

/// A source repository made by [`Fx::widgets`].
struct Widgets {
    repo: Repo,
    dir: std::path::PathBuf,
    /// Where the tripwire notes each time git starts it for the origin.
    tripwire: std::path::PathBuf,
}

impl Widgets {
    /// The commit the local branch `branch` points at.
    fn tip(&self, branch: &str) -> String {
        git_out(
            &self.dir,
            &[
                "rev-parse",
                "--verify",
                &format!("refs/heads/{branch}^{{commit}}"),
            ],
        )
    }

    /// git never started ssh for the origin: nothing was fetched from it,
    /// nor anything asked of it.
    fn assert_nothing_fetched(&self) {
        assert!(
            !self.tripwire.exists(),
            "git went to the origin: {}",
            std::fs::read_to_string(&self.tripwire).unwrap_or_default()
        );
    }
}

impl Fx {
    /// `repo_dir()` with an `origin` that names [`WIDGETS`] as a person
    /// spells it (`git@github.com:Octo-Org/Widgets.git`) and a local branch
    /// `feat/x` with one commit of its own, added with git; its checkout
    /// stays on `main`. The origin is made up and never contacted: for it
    /// git runs a tripwire instead of ssh, which notes that it ran and fails.
    async fn widgets(&self) -> Widgets {
        use std::os::unix::fs::PermissionsExt;
        let dir = self.repo_dir();
        let tripwire = self.tmp.path().join("origin-was-reached");
        let script = self.tmp.path().join("tripwire");
        std::fs::write(
            &script,
            format!(
                "#!/bin/sh\necho \"$@\" >> '{}'\nexit 1\n",
                tripwire.display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        for args in [
            &[
                "remote",
                "add",
                "origin",
                "git@github.com:Octo-Org/Widgets.git",
            ][..],
            &["config", "core.sshCommand", script.to_str().unwrap()],
            &["checkout", "-q", "-b", "feat/x"],
            &["commit", "-q", "--allow-empty", "-m", "feat x"],
            &["checkout", "-q", "main"],
        ] {
            common::git(&dir, args);
        }
        let repo = self.add_repo().await;
        let widgets = Widgets {
            repo,
            dir,
            tripwire,
        };
        assert_ne!(widgets.tip("feat/x"), widgets.tip("main"));
        widgets
    }

    /// `GET /v1/repos/match?<query>`, the query as written.
    async fn match_query(&self, query: &str) -> (StatusCode, Value) {
        self.call(Method::GET, &format!("/v1/repos/match?{query}"), None)
            .await
    }

    /// `GET /v1/repos/match` for `repository` and `branch`, each encoded.
    async fn repo_match(&self, repository: &str, branch: &str) -> (StatusCode, Value) {
        self.match_query(&format!(
            "repository={}&branch={}",
            encoded(repository),
            encoded(branch)
        ))
        .await
    }

    /// `POST /v1/agents` with a `base`.
    async fn agent_from(&self, repo_id: Value, base: &str) -> (StatusCode, Value) {
        self.call(
            Method::POST,
            "/v1/agents",
            Some(json!({ "repo_id": repo_id, "base": base })),
        )
        .await
    }
}

/// `text` as a query value: every byte but an unreserved one percent-encoded.
fn encoded(text: &str) -> String {
    text.bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
                char::from(b).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect()
}

/// What `git <args>` printed in `cwd`, trimmed; panics when git fails.
fn git_out(cwd: &std::path::Path, args: &[&str]) -> String {
    let out = std::process::Command::new("git")
        .args(args)
        .current_dir(cwd)
        .env("LC_ALL", "C")
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_owned()
}

/// Everything a test's thread logs, at every level: a route and the tasks it
/// starts run on that thread.
#[derive(Clone, Default)]
struct Captured(Arc<std::sync::Mutex<Vec<u8>>>);

impl Captured {
    fn start(&self) -> tracing::subscriber::DefaultGuard {
        let writer = self.clone();
        tracing::subscriber::set_default(
            tracing_subscriber::fmt()
                .with_max_level(tracing::Level::TRACE)
                .with_ansi(false)
                .with_writer(move || writer.clone())
                .finish(),
        )
    }

    fn text(&self) -> String {
        String::from_utf8_lossy(&self.0.lock().unwrap()).into_owned()
    }
}

impl std::io::Write for Captured {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[tokio::test]
async fn a_repository_is_matched_by_its_origin_and_a_local_branch() {
    use std::io::Write as _;
    let fx = default_fx().await;
    // Both older than the source repository, with its origin and its branch.
    // A plain folder is not a source repository, so it is never the match.
    let plain = fx.tmp.path().join("plain-widgets");
    common::init_repo(&plain);
    common::git(
        &plain,
        &[
            "remote",
            "add",
            "origin",
            "https://github.com/octo-org/widgets.git",
        ],
    );
    common::git(&plain, &["branch", "feat/x"]);
    let (status, body) = fx
        .call(
            Method::POST,
            "/v1/repos",
            Some(json!({ "path": plain, "source_control": "none" })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    // One whose remote cannot be read any more is passed over.
    let broken = fx.tmp.path().join("broken-widgets");
    common::init_repo(&broken);
    common::git(
        &broken,
        &[
            "remote",
            "add",
            "origin",
            "https://github.com/octo-org/widgets.git",
        ],
    );
    common::git(&broken, &["branch", "feat/x"]);
    let (status, body) = fx
        .call(
            Method::POST,
            "/v1/repos",
            Some(json!({ "path": broken, "source_control": "git" })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    std::fs::OpenOptions::new()
        .append(true)
        .open(broken.join(".git/config"))
        .unwrap()
        .write_all(b"[broken\n")
        .unwrap();
    let w = fx.widgets().await;
    let id = json!(w.repo.id);

    assert_eq!(
        fx.match_query("repository=github.com/octo-org/widgets&branch=feat/x")
            .await,
        (
            StatusCode::OK,
            json!({ "repo_id": id, "branch_exists": true })
        )
    );
    // Compared in lower case, as an intent from a record compares it.
    assert_eq!(
        fx.match_query("repository=GitHub.com/Octo-Org/Widgets&branch=feat/x")
            .await
            .1,
        json!({ "repo_id": id, "branch_exists": true })
    );
    assert_eq!(
        fx.repo_match(WIDGETS, "main").await.1["branch_exists"],
        true
    );
    for branch in ["gone", "..bad"] {
        assert_eq!(
            fx.repo_match(WIDGETS, branch).await,
            (
                StatusCode::OK,
                json!({ "repo_id": id, "branch_exists": false })
            ),
            "{branch}"
        );
    }
    assert_eq!(
        fx.match_query("repository=github.com/octo/other&branch=feat/x")
            .await,
        (
            StatusCode::OK,
            json!({ "repo_id": null, "branch_exists": false })
        )
    );

    // Both are required and bounded. A refusal names the parameter, never
    // what it held.
    let long_repository = format!("github.com/octo-org/{}", "w".repeat(4096));
    let long_branch = format!("feat/{}", "x".repeat(1020));
    for (query, message) in [
        (
            "repository=github.com/octo-org/widgets".to_owned(),
            "branch is required",
        ),
        ("branch=feat/x".to_owned(), "repository is required"),
        (String::new(), "repository is required"),
        (
            "repository=&branch=feat/x".to_owned(),
            "repository is required",
        ),
        (
            "repository=github.com/octo-org/widgets&branch=".to_owned(),
            "branch is required",
        ),
        (
            format!("repository={long_repository}&branch=feat/x"),
            "repository is at most 4096 bytes",
        ),
        (
            format!("repository=github.com/octo-org/widgets&branch={long_branch}"),
            "branch is at most 1024 bytes",
        ),
    ] {
        let (status, body) = fx.match_query(&query).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{query}: {body}");
        assert_error(&body, "bad_request");
        assert_eq!(body["message"], message, "{query}");
    }
    let (status, body) = fx
        .match_query("repository=github.com/octo/a&repository=github.com/octo/b&branch=feat/x")
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_error(&body, "bad_request");
    assert!(!body.to_string().contains("octo/"), "{body}");
    // At their bounds both are read.
    assert_eq!(
        fx.repo_match(&"r".repeat(4096), "feat/x").await,
        (
            StatusCode::OK,
            json!({ "repo_id": null, "branch_exists": false })
        )
    );
    assert_eq!(
        fx.repo_match(WIDGETS, &long_branch[..1024]).await,
        (
            StatusCode::OK,
            json!({ "repo_id": id, "branch_exists": false })
        )
    );
    w.assert_nothing_fetched();
}

#[tokio::test]
async fn an_agent_starts_on_a_new_branch_cut_from_a_local_one() {
    let fx = default_fx().await;
    let w = fx.widgets().await;
    let tip = w.tip("feat/x");
    let (status, agent) = fx.agent_from(json!(w.repo.id), "feat/x").await;
    assert_eq!(status, StatusCode::OK, "{agent}");
    let branch = agent["branch"].as_str().unwrap();
    assert!(
        branch.starts_with("agent/") && branch != "feat/x",
        "{branch}"
    );
    assert_eq!(agent["state"], "idle");
    assert_eq!(agent["repo_id"], json!(w.repo.id));
    // Cut from the local branch's commit; the local branch did not move and
    // is checked out nowhere: the checkout is on `main`, the agent's folder
    // on the agent's own branch.
    assert_eq!(w.tip(branch), tip);
    assert_eq!(w.tip("feat/x"), tip);
    assert_eq!(
        git_out(&w.dir, &["rev-parse", "--abbrev-ref", "HEAD"]),
        "main"
    );
    let worktree = std::path::PathBuf::from(agent["worktree_path"].as_str().unwrap());
    assert_eq!(
        git_out(&worktree, &["rev-parse", "--abbrev-ref", "HEAD"]),
        branch
    );
    let worktrees = git_out(&w.dir, &["worktree", "list", "--porcelain"]);
    assert!(
        !worktrees
            .lines()
            .any(|line| line == "branch refs/heads/feat/x"),
        "{worktrees}"
    );
    // Its folder is named as every agent's, with nothing of the base.
    let folder = worktree.file_name().unwrap().to_str().unwrap();
    assert_eq!(folder, branch.replace('/', "-"));
    assert!(!folder.contains("feat"), "{folder}");
    // No turn ran and nothing was sent: no paid run starts.
    assert!(fx.harness.requests().is_empty(), "no turn ran");
    assert!(fx.harness.structured_calls().is_empty());
    let (status, messages) = fx
        .call(
            Method::GET,
            &format!("/v1/agents/{}/messages", agent["id"].as_str().unwrap()),
            None,
        )
        .await;
    assert_eq!((status, messages), (StatusCode::OK, json!([])));

    for (base, status, code, message) in [
        (
            "gone",
            StatusCode::CONFLICT,
            "branch_not_found",
            BRANCH_NOT_FOUND,
        ),
        (
            "..bad",
            StatusCode::BAD_REQUEST,
            "invalid_branch",
            INVALID_BRANCH,
        ),
    ] {
        let (got, body) = fx.agent_from(json!(w.repo.id), base).await;
        assert_eq!(got, status, "{base}: {body}");
        assert_error(&body, code);
        assert_eq!(body["message"], message, "{base}");
    }
    // A plain folder with that branch has no source control to start from.
    let plain = fx.tmp.path().join("plain");
    common::init_repo(&plain);
    common::git(&plain, &["branch", "feat/x"]);
    let (status, body) = fx
        .call(
            Method::POST,
            "/v1/repos",
            Some(json!({ "path": plain, "source_control": "none" })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, body) = fx.agent_from(body["id"].clone(), "feat/x").await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_error(&body, "needs_source_control");
    let (status, body) = fx
        .agent_from(json!(smithagents_core::ids::RepoId::new()), "feat/x")
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    assert_error(&body, "repo_not_found");
    // Without a base, or with a null one, an agent starts off the default
    // branch as before.
    for body in [
        json!({ "repo_id": w.repo.id }),
        json!({ "repo_id": w.repo.id, "base": null }),
    ] {
        let (status, agent) = fx.call(Method::POST, "/v1/agents", Some(body)).await;
        assert_eq!(status, StatusCode::OK, "{agent}");
        assert_eq!(w.tip(agent["branch"].as_str().unwrap()), w.tip("main"));
    }
    // The origin points at no reachable host, and nothing failed: nothing
    // was fetched.
    w.assert_nothing_fetched();
    assert!(fx.harness.requests().is_empty(), "no turn ran");
}

#[tokio::test]
async fn a_strangers_branch_name_names_only_a_local_branch() {
    let fx = default_fx().await;
    let w = fx.widgets().await;
    let id = json!(w.repo.id);
    let (main, feat) = (w.tip("main"), w.tip("feat/x"));
    // A tag of the branch's own name, on another commit; a tag and a
    // remote-tracking branch with no local branch of their name.
    for args in [
        &["tag", "feat/x", "main"][..],
        &["tag", "only-a-tag", "feat/x"],
        &["update-ref", "refs/remotes/origin/feat/remote", &feat],
    ] {
        common::git(&w.dir, args);
    }
    // Each is checked by the rule before git reads it.
    let long = "b".repeat(1025);
    let invalid = [
        "-b",
        "--orphan",
        "--upload-pack=touch pwned",
        "a..b",
        "feat/x@{1}",
        "@{-1}",
        "feat x",
        "feat\tx",
        "feat\u{1}x",
        "feat\nx",
        "feat/x.lock",
        "feat/",
        "@",
        "",
        &long,
    ];
    // Each is a valid name, but no local branch has it.
    let not_local = [
        "only-a-tag",
        "feat/remote",
        "origin/feat/remote",
        "refs/heads/feat/x",
        &main,
        &feat,
        "Main",
        "FEAT/X",
    ];
    for base in invalid {
        let (status, body) = fx.agent_from(id.clone(), base).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{base:?}: {body}");
        assert_error(&body, "invalid_branch");
        assert_eq!(body["message"], INVALID_BRANCH, "{base:?}");
    }
    for base in not_local {
        let (status, body) = fx.agent_from(id.clone(), base).await;
        assert_eq!(status, StatusCode::CONFLICT, "{base:?}: {body}");
        assert_error(&body, "branch_not_found");
        assert_eq!(body["message"], BRANCH_NOT_FOUND, "{base:?}");
    }
    for branch in invalid.iter().chain(&not_local) {
        // The empty name and the over-long one are refused as parameters.
        if branch.is_empty() || branch.len() > 1024 {
            continue;
        }
        assert_eq!(
            fx.repo_match(WIDGETS, branch).await,
            (
                StatusCode::OK,
                json!({ "repo_id": id, "branch_exists": false })
            ),
            "{branch:?}"
        );
    }
    // The branch is taken, never the tag of its name.
    let (status, agent) = fx.agent_from(id.clone(), "feat/x").await;
    assert_eq!(status, StatusCode::OK, "{agent}");
    let branch = agent["branch"].as_str().unwrap();
    assert_eq!(w.tip(branch), feat);
    // Nothing else was made: one agent, and of branches only its own.
    let (_, agents) = fx.call(Method::GET, "/v1/agents", None).await;
    assert_eq!(agents.as_array().unwrap().len(), 1, "{agents}");
    let branches = git_out(
        &w.dir,
        &["for-each-ref", "--format=%(refname)", "refs/heads"],
    );
    let mut branches: Vec<&str> = branches.lines().collect();
    branches.sort_unstable();
    let mut want = vec![
        format!("refs/heads/{branch}"),
        "refs/heads/feat/x".to_owned(),
        "refs/heads/main".to_owned(),
    ];
    want.sort_unstable();
    assert_eq!(branches, want);
    assert!(!w.dir.join("pwned").exists());
    w.assert_nothing_fetched();
    assert!(fx.harness.requests().is_empty(), "no turn ran");
}

#[tokio::test]
async fn nothing_of_a_strangers_branch_reaches_a_name_an_answer_or_the_log() {
    let log = Captured::default();
    let _logging = log.start();
    let fx = default_fx().await;
    let w = fx.widgets().await;
    let id = json!(w.repo.id);
    // What a stranger names: kept apart from everything the daemon writes.
    const MARKER: &str = "marker-c0ffee";
    let base = format!("stranger/{MARKER}");
    common::git(&w.dir, &["branch", &base, "feat/x"]);

    assert_eq!(
        fx.repo_match(WIDGETS, &base).await,
        (
            StatusCode::OK,
            json!({ "repo_id": id, "branch_exists": true })
        )
    );
    let (status, agent) = fx.agent_from(id.clone(), &base).await;
    assert_eq!(status, StatusCode::OK, "{agent}");
    // Its branch and its folder are the daemon's own names.
    assert!(!agent.to_string().contains(MARKER), "{agent}");

    let refused = [
        (format!("-{MARKER}"), StatusCode::BAD_REQUEST),
        (format!("{MARKER}..x"), StatusCode::BAD_REQUEST),
        (format!("{MARKER} x"), StatusCode::BAD_REQUEST),
        (
            format!("{}{MARKER}", "b".repeat(1024)),
            StatusCode::BAD_REQUEST,
        ),
        (format!("gone/{MARKER}"), StatusCode::CONFLICT),
    ];
    for (base, status) in &refused {
        let (got, body) = fx.agent_from(id.clone(), base).await;
        assert_eq!(got, *status, "{body}");
        assert!(!body.to_string().contains(MARKER), "{body}");
        let (_, body) = fx.repo_match(WIDGETS, base).await;
        assert!(!body.to_string().contains(MARKER), "{body}");
    }
    for query in [
        format!("repository=github.com/octo/{MARKER}&branch={MARKER}"),
        format!(
            "repository=github.com/{}{MARKER}&branch=feat/x",
            "r".repeat(4096)
        ),
        format!("repository={WIDGETS}&branch={}{MARKER}", "b".repeat(1024)),
        format!("repository={MARKER}&repository={MARKER}&branch=x"),
    ] {
        let (_, body) = fx.match_query(&query).await;
        assert!(!body.to_string().contains(MARKER), "{body}");
    }

    // A start that fails: git is given the branch's commit, never its
    // name, so what it says cannot quote the name. Here the branch's
    // content makes a filter of the owner's fail the checkout.
    let failing = format!("{base}-fails");
    w.failing_branch(fx.tmp.path(), &failing, "a.txt", "the filter failed");
    let (status, body) = fx.agent_from(id.clone(), &failing).await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{body}");
    assert_error(&body, "git_error");
    assert!(!body.to_string().contains(MARKER), "{body}");

    let text = log.text();
    assert!(
        text.contains("request failed"),
        "the failed start is logged: {text}"
    );
    assert!(!text.contains(MARKER), "{text}");
    w.assert_nothing_fetched();
    assert!(fx.harness.requests().is_empty(), "no turn ran");
}

#[tokio::test]
async fn a_branch_git_cannot_read_in_time_is_not_there() {
    let log = Captured::default();
    let _logging = log.start();
    let fx = default_fx().await;
    let w = fx.widgets().await;
    // git reads the packed branches for a branch that has no file of its
    // own; a pipe nobody writes to holds it there.
    let fifo = w.dir.join(".git/packed-refs");
    let made = std::process::Command::new("mkfifo")
        .arg(&fifo)
        .status()
        .unwrap();
    assert!(made.success());
    // A name of its own, so the log can be searched for it.
    let missing = "gone-5eed";
    let started = Instant::now();
    assert_eq!(
        fx.repo_match(WIDGETS, missing).await,
        (
            StatusCode::OK,
            json!({ "repo_id": w.repo.id, "branch_exists": false })
        )
    );
    // Within one remote's time (5 s), far before git's own limit (60 s).
    let took = started.elapsed();
    assert!(took < Duration::from_secs(20), "took {took:?}");
    let text = log.text();
    let skipped: Vec<&str> = text
        .lines()
        .filter(|line| line.contains("were not read in time"))
        .collect();
    assert_eq!(skipped.len(), 1, "{text}");
    assert!(
        skipped[0].contains("DEBUG") && skipped[0].contains(&w.repo.id.to_string()),
        "{text}"
    );
    assert!(!text.contains(missing), "{text}");
}

/// Writes `script` to `path` as a program anyone may run.
fn executable(path: &std::path::Path, script: &str) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::write(path, script).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

impl Widgets {
    /// Makes a branch `name` off `main` whose content (`.gitattributes`
    /// and `file`) has a filter of the owner's run at a checkout. The filter
    /// says `says` on its error output and fails, and the owner's
    /// configuration requires it, so the checkout fails, and git's own
    /// words then name `file`. `says` holds no `'`; `file` is a plain name.
    fn failing_branch(&self, scratch: &std::path::Path, name: &str, file: &str, says: &str) {
        let filter = scratch.join("failing-filter");
        executable(
            &filter,
            &format!("#!/bin/sh\ncat >/dev/null\nprintf '%s' '{says}' >&2\nexit 1\n"),
        );
        let attributes = format!("{file} filter=fails\n");
        self.commit_on(
            name,
            &[(".gitattributes", attributes.as_str()), (file, "a\n")],
        );
        for args in [
            &["config", "filter.fails.smudge", filter.to_str().unwrap()][..],
            &["config", "filter.fails.required", "true"],
        ] {
            common::git(&self.dir, args);
        }
    }

    /// Commits `files` on `branch` (made off the checkout's branch when it
    /// is not there yet), then puts the checkout back on `main`.
    fn commit_on(&self, branch: &str, files: &[(&str, &str)]) {
        if branch == "main" {
            common::git(&self.dir, &["checkout", "-q", "main"]);
        } else {
            common::git(&self.dir, &["checkout", "-q", "-b", branch]);
        }
        for (path, text) in files {
            std::fs::write(self.dir.join(path), text).unwrap();
            common::git(&self.dir, &["add", path]);
        }
        common::git(&self.dir, &["commit", "-q", "-m", "files"]);
        common::git(&self.dir, &["checkout", "-q", "main"]);
    }

    /// The message the newest entry of `branch`'s log was written with:
    /// for a branch just made, `branch: Created from <what git was given>`.
    fn created_from(&self, branch: &str) -> String {
        let entries = git_out(
            &self.dir,
            &[
                "reflog",
                "show",
                "--format=%gs",
                &format!("refs/heads/{branch}"),
            ],
        );
        // The oldest entry is the last.
        entries.lines().last().unwrap_or_default().to_owned()
    }
}

#[tokio::test]
async fn a_branch_spelled_another_way_is_not_the_branch() {
    let fx = default_fx().await;
    let w = fx.widgets().await;
    let id = json!(w.repo.id);
    let (main, feat) = (w.tip("main"), w.tip("feat/x"));
    let mut started = 0;
    // As git keeps them at first, each in a file of its own, and then
    // packed together into one file.
    for packed in [false, true] {
        if packed {
            common::git(&w.dir, &["pack-refs", "--all"]);
            assert!(!w.dir.join(".git/refs/heads/feat/x").exists());
        }
        for other in ["Main", "MAIN", "FEAT/X", "FEAT/x", "Feat/X", "feat/X"] {
            assert_eq!(
                fx.repo_match(WIDGETS, other).await,
                (
                    StatusCode::OK,
                    json!({ "repo_id": id, "branch_exists": false })
                ),
                "{other}, packed: {packed}"
            );
            let (status, body) = fx.agent_from(id.clone(), other).await;
            assert_eq!(
                status,
                StatusCode::CONFLICT,
                "{other}, packed: {packed}: {body}"
            );
            assert_error(&body, "branch_not_found");
        }
        for (name, tip) in [("main", &main), ("feat/x", &feat)] {
            assert_eq!(
                fx.repo_match(WIDGETS, name).await.1["branch_exists"],
                true,
                "{name}, packed: {packed}"
            );
            let (status, agent) = fx.agent_from(id.clone(), name).await;
            assert_eq!(status, StatusCode::OK, "{name}, packed: {packed}: {agent}");
            started += 1;
            let branch = agent["branch"].as_str().unwrap();
            assert_eq!(&w.tip(branch), tip, "{name}, packed: {packed}");
            // git was given the commit the branch had when it was read,
            // never the name, so it did not read the name again.
            assert_eq!(
                w.created_from(branch),
                format!("branch: Created from {tip}"),
                "{name}, packed: {packed}"
            );
        }
    }
    let (_, agents) = fx.call(Method::GET, "/v1/agents", None).await;
    assert_eq!(agents.as_array().unwrap().len(), started, "{agents}");
    w.assert_nothing_fetched();
}

#[tokio::test]
async fn a_start_from_a_branch_runs_no_hook_and_downloads_nothing() {
    let mut ran_on = Vec::new();
    for (program, version) in smithagents_server::git::programs_to_test() {
        start_from_a_branch_with(program, &version).await;
        ran_on.push(version);
    }
    println!("ran on: {}", ran_on.join("; "));
}

/// The names of the files in `marks` with a line (a folder `pwd` gave)
/// naming `dir`.
fn ran_in(marks: &std::path::Path, dir: &std::path::Path) -> Vec<String> {
    let dir = std::fs::canonicalize(dir).unwrap();
    let mut names: Vec<String> = std::fs::read_dir(marks)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|file| {
            std::fs::read_to_string(file)
                .unwrap()
                .lines()
                .any(|line| std::fs::canonicalize(line).ok().as_deref() == Some(dir.as_path()))
        })
        .map(|file| file.file_name().unwrap().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

/// [`a_start_from_a_branch_runs_no_hook_and_downloads_nothing`] with the git
/// `program`. The two starts are the service's, called in this test's own
/// task, so that the daemon's git is `program`.
async fn start_from_a_branch_with(program: std::path::PathBuf, version: &str) {
    let fx = default_fx().await;
    let w = fx.widgets().await;
    // A filter of the owner's, which `main`'s content and the branch's run
    // on `a.bin` at a checkout. It notes the `GIT_LFS_SKIP_SMUDGE` it was
    // run with (Git LFS downloads nothing under it) and passes the file on.
    let noted = fx.tmp.path().join("filter-runs");
    let filter = fx.tmp.path().join("noting-filter");
    executable(
        &filter,
        &format!(
            "#!/bin/sh\necho \"skip=$GIT_LFS_SKIP_SMUDGE\" >> '{}'\ncat\n",
            noted.display()
        ),
    );
    w.commit_on(
        "main",
        &[
            (".gitattributes", "a.bin filter=noting\n"),
            ("a.bin", "a\n"),
        ],
    );
    common::git(&w.dir, &["branch", "from/stranger"]);
    // Hooks of the owner's, each noting that it ran.
    let hooks = fx.tmp.path().join("hooks");
    std::fs::create_dir(&hooks).unwrap();
    let ran = |hook: &str| fx.tmp.path().join(format!("{hook}-ran"));
    for hook in ["post-checkout", "reference-transaction"] {
        executable(
            &hooks.join(hook),
            &format!("#!/bin/sh\ntouch '{}'\n", ran(hook).display()),
        );
    }
    for args in [
        &["config", "filter.noting.smudge", filter.to_str().unwrap()][..],
        &["config", "filter.noting.required", "true"],
        &["config", "core.hooksPath", hooks.to_str().unwrap()],
    ] {
        common::git(&w.dir, args);
    }
    // And hooks defined in configuration (`git help hook`), which the hooks
    // folder does not hold: the repository's own, and the same through an
    // include that applies only on an agent's branch, so only in the new
    // worktree. Each notes the folder it ran in.
    let configured = [
        "post-checkout",
        "reference-transaction",
        "post-index-change",
    ];
    let marks = fx.tmp.path().join("marks");
    std::fs::create_dir(&marks).unwrap();
    let note = |name: &str| format!("pwd >> '{}'; :", marks.join(name).display());
    let include = fx.tmp.path().join("on-agent-branches.inc");
    let mut included = String::new();
    for event in configured {
        let command = note(&format!("repo-{event}"));
        for args in [
            &["config", &format!("hook.repo-{event}.event"), event][..],
            &["config", &format!("hook.repo-{event}.command"), &command],
        ] {
            common::git(&w.dir, args);
        }
        included += &format!(
            "[hook \"branch-{event}\"]\n\tevent = {event}\n\tcommand = \"{}\"\n",
            note(&format!("branch-{event}"))
        );
    }
    std::fs::write(&include, included).unwrap();
    common::git(
        &w.dir,
        &[
            "config",
            "includeIf.onbranch:agent/**.path",
            include.to_str().unwrap(),
        ],
    );

    let agent = smithagents_server::git::with_git_program(
        program.clone(),
        fx.state
            .service
            .create_agent_from_branch(w.repo.id, "from/stranger"),
    )
    .await
    .unwrap();
    let worktree = agent.worktree_path.clone();
    assert_eq!(
        std::fs::read_to_string(worktree.join("a.bin")).unwrap(),
        "a\n"
    );
    for hook in ["post-checkout", "reference-transaction"] {
        assert!(!ran(hook).exists(), "{version}: {hook} ran");
    }
    assert_eq!(
        ran_in(&marks, &worktree),
        Vec::<String>::new(),
        "{version}: a hook from configuration ran on the branch's files"
    );
    assert_eq!(std::fs::read_to_string(&noted).unwrap(), "skip=1\n");

    // Every other agent's checkout is as it was: the hooks run, and the
    // filter gets the environment the daemon has.
    let agent = smithagents_server::git::with_git_program(
        program,
        fx.state.service.create_agent(w.repo.id),
    )
    .await
    .unwrap();
    assert!(ran("post-checkout").exists(), "{version}");
    let ordinary = ran_in(&marks, &agent.worktree_path);
    if smithagents_server::git::runs_hooks_from_configuration(version) {
        // `worktree add` runs `post-checkout` itself, where `HEAD` is
        // `main`, so the include for an agent's branch does not apply to it;
        // it does apply to the checkout's own commands in the worktree.
        let mut want: Vec<String> = configured
            .iter()
            .map(|event| format!("repo-{event}"))
            .chain(
                ["reference-transaction", "post-index-change"]
                    .map(|event| format!("branch-{event}")),
            )
            .collect();
        want.sort();
        assert_eq!(ordinary, want, "{version}");
    } else {
        assert_eq!(ordinary, Vec::<String>::new(), "{version}");
        println!("{version} runs no hook defined in configuration");
    }
    let inherited = std::env::var("GIT_LFS_SKIP_SMUDGE").unwrap_or_default();
    assert_eq!(
        std::fs::read_to_string(&noted).unwrap(),
        format!("skip=1\nskip={inherited}\n")
    );
    w.assert_nothing_fetched();
    assert!(fx.harness.requests().is_empty(), "no turn ran");
}

// git's words for a checkout that failed quote the branch's file names,
// which its author chose: the log gives the repository's id and the error's
// code, as every git error is logged, and nothing git or a filter said.
#[tokio::test]
async fn a_failed_checkout_logs_nothing_of_the_branchs_files() {
    let log = Captured::default();
    let _logging = log.start();
    let fx = default_fx().await;
    let w = fx.widgets().await;
    // Made up: a file of the branch. The filter says nothing at first, so
    // git's words come first, then two lines of its own.
    const FILE: &str = "zq-made-up-plans.txt";
    w.failing_branch(fx.tmp.path(), "noisy/x", FILE, "");
    for says in ["", "filter-said-c0ffee\nsecond line"] {
        executable(
            &fx.tmp.path().join("failing-filter"),
            &format!("#!/bin/sh\ncat >/dev/null\nprintf '%s' '{says}' >&2\nexit 1\n"),
        );
        let (status, body) = fx.agent_from(json!(w.repo.id), "noisy/x").await;
        assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{body}");
        assert_eq!(
            body,
            json!({
                "error": "git_error",
                "message": "git: git command failed: the agent's worktree could not be made from that branch",
            })
        );
    }

    let text = log.text();
    let lines: Vec<&str> = text
        .lines()
        .filter(|l| l.contains("the agent's worktree could not be made from a branch"))
        .collect();
    assert_eq!(lines.len(), 2, "{text}");
    for line in lines {
        assert!(line.contains("DEBUG"), "{line}");
        assert!(line.contains(&w.repo.id.to_string()), "{line}");
        assert!(
            line.contains("could not be made from a branch: git failed: git_error"),
            "{line}"
        );
    }
    for held in [
        FILE,
        "zq-made-up",
        "smudge",
        "external filter",
        "filter-said-c0ffee",
        "second line",
    ] {
        assert!(!text.contains(held), "{held:?} is in the log: {text}");
    }
}

#[tokio::test]
async fn a_start_from_a_partial_clones_branch_fetches_nothing() {
    let fx = default_fx().await;
    let tmp = fx.tmp.path();
    // The origin, a repository of the test's own. A clone that leaves the
    // files' content behind needs it to allow filters
    // (`uploadpack.allowFilter`), and a `file://` address: from a plain
    // path git copies every object and ignores the filter.
    let origin = tmp.join("origin");
    common::init_repo(&origin);
    for (branch, file) in [("main", "a.txt"), ("feat/files", "b.txt")] {
        if branch != "main" {
            common::git(&origin, &["checkout", "-q", "-b", branch]);
        }
        std::fs::write(origin.join(file), file).unwrap();
        common::git(&origin, &["add", file]);
        common::git(&origin, &["commit", "-q", "-m", file]);
    }
    common::git(&origin, &["checkout", "-q", "main"]);
    common::git(&origin, &["config", "uploadpack.allowFilter", "true"]);
    let url = format!("file://{}", origin.display());
    common::git(
        tmp,
        &[
            "clone",
            "-q",
            "--filter=blob:none",
            "--no-checkout",
            &url,
            "partial",
        ],
    );
    let clone = tmp.join("partial");
    common::git(&clone, &["branch", "-q", "feat/files", "origin/feat/files"]);
    // Any fetch from the origin would start this instead of git's own
    // `upload-pack`: it notes that it ran, and fails.
    let fetched = tmp.join("origin-was-fetched-from");
    let tripwire = tmp.join("upload-pack-tripwire");
    executable(
        &tripwire,
        &format!("#!/bin/sh\necho ran >> '{}'\nexit 1\n", fetched.display()),
    );
    common::git(
        &clone,
        &[
            "config",
            "remote.origin.uploadpack",
            tripwire.to_str().unwrap(),
        ],
    );
    let (status, repo) = fx
        .call(
            Method::POST,
            "/v1/repos",
            Some(json!({ "path": clone, "source_control": "git" })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{repo}");
    let repo: Repo = serde_json::from_value(repo).unwrap();
    // The branch's files that are not on this computer, read without
    // fetching them.
    let missing = || {
        let out = std::process::Command::new("git")
            .args([
                "rev-list",
                "--objects",
                "--missing=print",
                "refs/heads/feat/files",
            ])
            .current_dir(&clone)
            .env("GIT_NO_LAZY_FETCH", "1")
            .env_remove("GIT_DIR")
            .output()
            .unwrap();
        assert!(out.status.success());
        String::from_utf8_lossy(&out.stdout)
            .lines()
            .filter(|line| line.starts_with('?'))
            .count()
    };
    assert_eq!(missing(), 2);

    let (status, body) = fx.agent_from(json!(repo.id), "feat/files").await;
    assert_eq!(
        (status, body),
        (
            StatusCode::CONFLICT,
            json!({
                "error": "branch_not_fetched",
                "message": "some of the branch's files are not in the repository (a partial clone), and nothing is downloaded for a start",
            })
        )
    );
    // Nothing was fetched, and nothing is left: no agent, no branch, no
    // folder.
    assert_eq!(missing(), 2);
    assert!(!fetched.exists(), "the origin was fetched from");
    let (_, agents) = fx.call(Method::GET, "/v1/agents", None).await;
    assert_eq!(agents, json!([]));
    assert_eq!(
        git_out(
            &clone,
            &["for-each-ref", "--format=%(refname)", "refs/heads"]
        ),
        "refs/heads/feat/files\nrefs/heads/main"
    );
    let listed = git_out(&clone, &["worktree", "list", "--porcelain"]);
    assert_eq!(listed.matches("worktree ").count(), 1, "{listed}");
    let folders = Paths {
        home: tmp.join("home"),
    }
    .repo_worktrees_dir(&repo);
    let left = std::fs::read_dir(&folders)
        .map(|entries| entries.count())
        .unwrap_or(0);
    assert_eq!(left, 0, "{}", folders.display());
}

impl Widgets {
    /// Nothing of a start is left in the repository: no agent's branch
    /// beside `branches`, no registered worktree but its own checkout, and
    /// nothing in the daemon's worktrees folder for it.
    async fn assert_nothing_left(&self, fx: &Fx, branches: &str) {
        let (_, agents) = fx.call(Method::GET, "/v1/agents", None).await;
        assert_eq!(agents, json!([]));
        assert_eq!(
            git_out(
                &self.dir,
                &["for-each-ref", "--format=%(refname)", "refs/heads"]
            ),
            branches
        );
        let listed = git_out(&self.dir, &["worktree", "list", "--porcelain"]);
        assert_eq!(listed.matches("worktree ").count(), 1, "{listed}");
        let folders = Paths {
            home: fx.tmp.path().join("home"),
        }
        .repo_worktrees_dir(&self.repo);
        let left = std::fs::read_dir(&folders)
            .map(|entries| entries.count())
            .unwrap_or(0);
        assert_eq!(left, 0, "{}", folders.display());
    }
}

#[tokio::test]
async fn a_start_that_cannot_be_made_safe_is_refused_and_leaves_nothing() {
    use axum::response::IntoResponse as _;
    let log = Captured::default();
    let _logging = log.start();
    let fx = default_fx().await;
    let w = fx.widgets().await;
    // A hook of the repository's, by a name of its own.
    common::git(
        &w.dir,
        &["config", "hook.named-c0ffee.event", "post-index-change"],
    );
    common::git(&w.dir, &["config", "hook.named-c0ffee.command", "true"]);
    // A git that is the one on `PATH`, but says it runs hooks from
    // configuration and answers that one is still on, whatever it is told.
    let fake = fx.tmp.path().join("fake-git");
    executable(
        &fake,
        "#!/bin/sh\n\
         [ \"$1\" = --version ] && { echo 'git version 2.99.0'; exit 0; }\n\
         for arg in \"$@\"; do [ \"$arg\" = hook ] && { printf 'named-c0ffee\\000'; exit 0; }; done\n\
         exec git \"$@\"\n",
    );
    let err = smithagents_server::git::with_git_program(
        fake,
        fx.state
            .service
            .create_agent_from_branch(w.repo.id, "feat/x"),
    )
    .await
    .unwrap_err();
    let answer = smithagents_server::api::ApiError::from(err).into_response();
    let status = answer.status();
    let body = answer.into_body().collect().await.unwrap().to_bytes();
    let body: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(
        (status, body),
        (
            StatusCode::CONFLICT,
            json!({
                "error": "checkout_not_safe",
                "message": "the daemon could not make sure that no git hook would run on that branch's files, so nothing was checked out",
            })
        )
    );
    w.assert_nothing_left(&fx, "refs/heads/feat/x\nrefs/heads/main")
        .await;
    assert!(!log.text().contains("c0ffee"), "{}", log.text());
    w.assert_nothing_fetched();
}

#[tokio::test]
async fn a_failed_filling_leaves_nothing_and_a_file_name_is_not_a_missing_file() {
    let fx = default_fx().await;
    let w = fx.widgets().await;
    // A branch, in a repository that is not a partial clone, holding a file
    // named after git's words for a fetch it may not make, too long a name
    // for any file system: its checkout fails.
    let name = format!("lazy fetching disabled {}", "x".repeat(300));
    let index = fx.tmp.path().join("long-name-index");
    let with_index = |args: &[&str]| {
        let out = std::process::Command::new("git")
            .args(args)
            .current_dir(&w.dir)
            .env("GIT_INDEX_FILE", &index)
            .env_remove("GIT_DIR")
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).trim().to_owned()
    };
    std::fs::write(fx.tmp.path().join("content"), "x\n").unwrap();
    let blob = with_index(&[
        "hash-object",
        "-w",
        fx.tmp.path().join("content").to_str().unwrap(),
    ]);
    with_index(&["read-tree", "main"]);
    with_index(&[
        "update-index",
        "--add",
        "--cacheinfo",
        &format!("100644,{blob},{name}"),
    ]);
    let tree = with_index(&["write-tree"]);
    let commit = with_index(&[
        "-c",
        "user.name=Test",
        "-c",
        "user.email=test@example.com",
        "commit-tree",
        &tree,
        "-p",
        "main",
        "-m",
        "a long name",
    ]);
    common::git(&w.dir, &["branch", "long/name", &commit]);

    let (status, body) = fx.agent_from(json!(w.repo.id), "long/name").await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{body}");
    assert_error(&body, "git_error");
    assert!(!body.to_string().contains("lazy"), "{body}");
    w.assert_nothing_left(
        &fx,
        "refs/heads/feat/x\nrefs/heads/long/name\nrefs/heads/main",
    )
    .await;
    w.assert_nothing_fetched();
}

#[tokio::test]
async fn a_start_whose_empty_worktree_cannot_be_made_leaves_nothing() {
    let mut ran_on = Vec::new();
    for (program, version) in smithagents_server::git::programs_to_test() {
        empty_worktree_not_made_with(program, &version).await;
        ran_on.push(version);
    }
    println!("ran on: {}", ran_on.join("; "));
}

/// A folder made read-only for a test, its mode put back when it drops.
struct ReadOnly(std::path::PathBuf);

impl ReadOnly {
    fn new(dir: std::path::PathBuf) -> Self {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o555)).unwrap();
        Self(dir)
    }
}

impl Drop for ReadOnly {
    fn drop(&mut self) {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&self.0, std::fs::Permissions::from_mode(0o755));
    }
}

/// [`a_start_whose_empty_worktree_cannot_be_made_leaves_nothing`] with the
/// git `program`, through the service in this test's own task.
async fn empty_worktree_not_made_with(program: std::path::PathBuf, version: &str) {
    use axum::response::IntoResponse as _;
    let fx = default_fx().await;
    let w = fx.widgets().await;
    // git makes the agent's branch first, then cannot register the
    // worktree: the repository's `.git/worktrees` may not be written.
    let registry = w.dir.join(".git/worktrees");
    std::fs::create_dir(&registry).unwrap();
    let _read_only = ReadOnly::new(registry);
    let err = smithagents_server::git::with_git_program(
        program,
        fx.state
            .service
            .create_agent_from_branch(w.repo.id, "feat/x"),
    )
    .await
    .unwrap_err();
    let answer = smithagents_server::api::ApiError::from(err).into_response();
    let status = answer.status();
    let body = answer.into_body().collect().await.unwrap().to_bytes();
    let body: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(
        (status, body),
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            json!({
                "error": "git_error",
                "message": "git: git command failed: the agent's worktree could not be made from that branch",
            })
        ),
        "{version}"
    );
    w.assert_nothing_left(&fx, "refs/heads/feat/x\nrefs/heads/main")
        .await;
    w.assert_nothing_fetched();
}

#[tokio::test]
async fn host_middleware_rejects_evil_host_and_allows_loopback_ports_and_https_router() {
    use smithagents_server::api::https_router;
    let fx = default_fx().await;
    let app = router(fx.state.clone());

    let req = Request::builder()
        .method(Method::GET)
        .uri("/v1/health")
        .header(header::HOST, "evil.example")
        .header(header::AUTHORIZATION, format!("Bearer {TOKEN}"))
        .body(Body::empty())
        .unwrap();
    let res = app.clone().oneshot(req).await.unwrap();
    let status = res.status();
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    let body: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(
        body,
        json!({
            "error": "forbidden_host",
            "message": "host header is not allowed",
        })
    );

    for host in [
        "127.0.0.1:8080",
        "localhost",
        "localhost:3000",
        "[::1]:8080",
    ] {
        let req = Request::builder()
            .method(Method::GET)
            .uri("/v1/health")
            .header(header::HOST, host)
            .header(header::AUTHORIZATION, format!("Bearer {TOKEN}"))
            .body(Body::empty())
            .unwrap();
        let res = app.clone().oneshot(req).await.unwrap();
        assert_eq!(res.status(), StatusCode::OK, "host {host} should pass");
    }

    let https_app = https_router(fx.state.clone());
    let req = Request::builder()
        .method(Method::GET)
        .uri("/v1/health")
        .header(header::HOST, "evil.example")
        .header(header::AUTHORIZATION, format!("Bearer {TOKEN}"))
        .body(Body::empty())
        .unwrap();
    let res = https_app.oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK);
}

#[tokio::test]
async fn cors_allows_loopback_and_app_origins_and_excludes_evil_origin() {
    let fx = default_fx().await;
    let app = router(fx.state.clone());

    let evil_req = Request::builder()
        .method(Method::GET)
        .uri("/v1/health")
        .header(header::HOST, "127.0.0.1")
        .header(header::ORIGIN, "https://evil.example")
        .header(header::AUTHORIZATION, format!("Bearer {TOKEN}"))
        .body(Body::empty())
        .unwrap();
    let evil_res = app.clone().oneshot(evil_req).await.unwrap();
    assert_eq!(evil_res.status(), StatusCode::OK);
    assert!(evil_res
        .headers()
        .get(header::ACCESS_CONTROL_ALLOW_ORIGIN)
        .is_none());

    // In no spec and used by nothing: a future host adds its own origin in
    // its own plan.
    for origin in [
        "tauri://localhost",
        "http://tauri.localhost",
        "https://tauri.localhost",
    ] {
        let req = Request::builder()
            .method(Method::GET)
            .uri("/v1/health")
            .header(header::HOST, "127.0.0.1")
            .header(header::ORIGIN, origin)
            .header(header::AUTHORIZATION, format!("Bearer {TOKEN}"))
            .body(Body::empty())
            .unwrap();
        let res = app.clone().oneshot(req).await.unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        assert!(
            res.headers()
                .get(header::ACCESS_CONTROL_ALLOW_ORIGIN)
                .is_none(),
            "{origin} is allowed"
        );
    }

    for origin in ["smithagents://app", "http://localhost:5173"] {
        let ok_req = Request::builder()
            .method(Method::GET)
            .uri("/v1/health")
            .header(header::HOST, "127.0.0.1")
            .header(header::ORIGIN, origin)
            .header(header::AUTHORIZATION, format!("Bearer {TOKEN}"))
            .body(Body::empty())
            .unwrap();
        let ok_res = app.clone().oneshot(ok_req).await.unwrap();
        assert_eq!(ok_res.status(), StatusCode::OK);
        assert_eq!(
            ok_res
                .headers()
                .get(header::ACCESS_CONTROL_ALLOW_ORIGIN)
                .and_then(|v| v.to_str().ok()),
            Some(origin)
        );
    }
}

#[tokio::test]
async fn unknown_route_wrong_method_and_oversized_body_return_structured_json() {
    let fx = default_fx().await;
    let app = router(fx.state.clone());

    // 404 JSON
    let req = Request::builder()
        .method(Method::GET)
        .uri("/v1/does-not-exist")
        .header(header::HOST, "127.0.0.1")
        .header(header::AUTHORIZATION, format!("Bearer {TOKEN}"))
        .body(Body::empty())
        .unwrap();
    let res = app.clone().oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::NOT_FOUND);
    let body: Value =
        serde_json::from_slice(&res.into_body().collect().await.unwrap().to_bytes()).unwrap();
    assert_eq!(body["error"], "not_found");

    // 405 JSON with Allow header preserved
    let req = Request::builder()
        .method(Method::DELETE)
        .uri("/v1/health")
        .header(header::HOST, "127.0.0.1")
        .header(header::AUTHORIZATION, format!("Bearer {TOKEN}"))
        .body(Body::empty())
        .unwrap();
    let res = app.clone().oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::METHOD_NOT_ALLOWED);
    let allow = res
        .headers()
        .get(header::ALLOW)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default()
        .to_owned();
    assert!(allow.contains("GET"), "missing Allow header: {allow:?}");
    let body: Value =
        serde_json::from_slice(&res.into_body().collect().await.unwrap().to_bytes()).unwrap();
    assert_eq!(body["error"], "method_not_allowed");

    // 413 JSON for body > 1 MiB
    let big = vec![b'a'; (1024 * 1024) + 1];
    let req = Request::builder()
        .method(Method::POST)
        .uri("/v1/repos")
        .header(header::HOST, "127.0.0.1")
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::AUTHORIZATION, format!("Bearer {TOKEN}"))
        .body(Body::from(big))
        .unwrap();
    let res = app.oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::PAYLOAD_TOO_LARGE);
    let body: Value =
        serde_json::from_slice(&res.into_body().collect().await.unwrap().to_bytes()).unwrap();
    assert_eq!(body["error"], "payload_too_large");
}

#[tokio::test]
async fn get_agent_returns_single_agent_and_404_when_missing() {
    let fx = default_fx().await;
    let repo = fx.add_repo().await;
    let created = fx.create_agent(&repo).await;

    let (status, body) = fx
        .call(Method::GET, &format!("/v1/agents/{}", created.id), None)
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let fetched: Agent = serde_json::from_value(body).unwrap();
    assert_eq!(fetched, created);

    let (status, body) = fx
        .call(Method::GET, &format!("/v1/agents/{}", AgentId::new()), None)
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    assert_eq!(body["error"], "agent_not_found");

    let (status, _) = fx.call(Method::GET, "/v1/agents/not-a-uuid", None).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn a_new_agent_says_its_isolation_and_no_delivery() {
    let fx = default_fx().await;
    let git = fx.add_repo().await;
    let plain_dir = fx.tmp.path().join("plain");
    std::fs::create_dir(&plain_dir).unwrap();
    let (status, plain) = fx
        .call(
            Method::POST,
            "/v1/repos",
            Some(json!({ "path": plain_dir })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{plain}");
    for (repo_id, isolation) in [(json!(git.id), "worktree"), (plain["id"].clone(), "folder")] {
        let (status, agent) = fx
            .call(
                Method::POST,
                "/v1/agents",
                Some(json!({ "repo_id": repo_id })),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{agent}");
        assert_eq!(
            (agent["isolation"].clone(), agent["delivery"].clone()),
            (json!(isolation), Value::Null),
            "{agent}"
        );
        let listed = fx.agents().await;
        let row = listed
            .as_array()
            .unwrap()
            .iter()
            .find(|a| a["id"] == agent["id"])
            .cloned()
            .unwrap();
        assert_eq!(row["isolation"], isolation, "{row}");
    }
}

/// What `GET /v1/agents` lists, and what the repository's worktrees folder
/// holds: the names of both.
async fn made_so_far(fx: &Fx, repo: &Repo) -> (usize, Vec<String>) {
    let worktrees = Paths {
        home: fx.tmp.path().join("home"),
    }
    .repo_worktrees_dir(repo);
    let held = std::fs::read_dir(&worktrees)
        .map(|entries| {
            entries
                .filter_map(|entry| entry.ok())
                .map(|entry| entry.file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    let listed = fx.agents().await;
    (listed.as_array().map_or(0, Vec::len), held)
}

/// Stores a record of `agent`'s that ended `minute` minutes into a fixed
/// hour, through the store, and answers its id.
async fn kept_record(fx: &Fx, agent: AgentId, minute: i64, entries: &[Value]) -> i64 {
    let at = |m: i64| {
        chrono::DateTime::<chrono::Utc>::from_timestamp(1_800_000_000 + m * 60, 0)
            .unwrap_or_else(|| panic!("no such time"))
    };
    let summary = RecordSummary {
        counts: std::collections::BTreeMap::from([(
            "network_requests".to_owned(),
            std::collections::BTreeMap::from([("allowed".to_owned(), 2), ("denied".to_owned(), 1)]),
        )]),
        held_back: vec!["NPM_TOKEN".to_owned()],
        ..RecordSummary::default()
    };
    let record = NewSandboxRecord {
        agent_id: agent,
        message_id: MessageId::new(),
        provider: SandboxKind::StrandsBox,
        started_at: at(minute - 1),
        ended_at: at(minute),
        state: RecordState::Read,
        summary: &summary,
        entries,
        totals: None,
    };
    fx.state
        .store
        .insert_sandbox_record(&record)
        .await
        .unwrap_or_else(|e| panic!("the record was not stored: {e}"))
}

/// The ids of a listing's rows, in the order answered.
fn listed_ids(body: &Value) -> Vec<i64> {
    body.as_array()
        .unwrap_or_else(|| panic!("not a list: {body}"))
        .iter()
        .map(|row| row["id"].as_i64().unwrap_or_else(|| panic!("no id: {row}")))
        .collect()
}

#[tokio::test]
async fn an_agent_s_sandbox_records_are_listed_newest_first_and_read_whole() {
    let fx = default_fx().await;
    let repo = fx.add_repo().await;
    let (agent, other) = (fx.create_agent(&repo).await, fx.create_agent(&repo).await);
    let entries = [
        json!({"kind": "command", "text": "git status"}),
        json!({"kind": "network_request", "host": "api.example.com"}),
    ];
    let (first, second, third) = (
        kept_record(&fx, agent.id, 1, &entries).await,
        kept_record(&fx, agent.id, 2, &entries[..1]).await,
        kept_record(&fx, agent.id, 3, &[]).await,
    );
    let theirs = kept_record(&fx, other.id, 4, &entries).await;
    let fx = &fx;
    let list = |query: &str| {
        let uri = format!("/v1/agents/{}/sandbox-records{query}", agent.id);
        async move { fx.call(Method::GET, &uri, None).await }
    };

    // Newest first, each row whole but its entries.
    let (status, body) = list("").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(listed_ids(&body), [third, second, first]);
    let mut keys: Vec<&String> = body[0].as_object().unwrap().keys().collect();
    keys.sort();
    assert_eq!(
        keys,
        [
            "ended_at",
            "id",
            "message_id",
            "provider",
            "started_at",
            "state",
            "summary"
        ]
    );
    assert_eq!(body[0]["provider"], "strands_box");
    assert_eq!(body[0]["state"], "read");
    assert_eq!(body[0]["ended_at"], "2027-01-15T08:03:00Z");
    assert_eq!(
        body[0]["summary"]["counts"]["network_requests"]["denied"],
        1
    );
    assert_eq!(body[0]["summary"]["held_back"], json!(["NPM_TOKEN"]));
    // A page, the one before it, and a limit clamped to 1 to 100.
    let (_, body) = list("?limit=2").await;
    assert_eq!(listed_ids(&body), [third, second]);
    let (_, body) = list(&format!("?before={second}")).await;
    assert_eq!(listed_ids(&body), [first]);
    let (_, body) = list("?limit=0").await;
    assert_eq!(listed_ids(&body), [third]);
    let (_, body) = list("?limit=500").await;
    assert_eq!(listed_ids(&body), [third, second, first]);
    let (_, body) = list("?limit=1&other=passed-over").await;
    assert_eq!(listed_ids(&body), [third]);
    // A query that is not read is refused.
    for bad in [
        "?limit=x",
        "?before=0",
        "?before=-1",
        "?before=",
        "?limit=1&limit=2",
    ] {
        let (status, body) = list(bad).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{bad}: {body}");
    }

    // One record, whole.
    let one = |id: String| {
        let uri = format!("/v1/agents/{}/sandbox-records/{id}", agent.id);
        async move { fx.call(Method::GET, &uri, None).await }
    };
    let (status, body) = one(first.to_string()).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["id"], first);
    assert_eq!(body["entries"], json!(entries));
    assert_eq!(body["summary"]["counts"]["network_requests"]["allowed"], 2);
    // Another agent's record, none, and one that is no number.
    for missing in [theirs.to_string(), "99999".to_owned()] {
        let (status, body) = one(missing).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
        assert_error(&body, "not_found");
    }
    let (status, body) = one("abc".to_owned()).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    // An agent that does not exist is the agent's own 404.
    let unknown = AgentId::new();
    for uri in [
        format!("/v1/agents/{unknown}/sandbox-records"),
        format!("/v1/agents/{unknown}/sandbox-records/{first}"),
    ] {
        let (status, body) = fx.call(Method::GET, &uri, None).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{uri}: {body}");
        assert_error(&body, "agent_not_found");
    }
}

#[tokio::test]
async fn a_default_sandbox_this_runtime_does_not_provide_refuses_and_makes_nothing() {
    let fx = default_fx().await;
    let repo = fx.add_repo().await;
    let (status, body) = fx
        .call(
            Method::PUT,
            "/v1/settings/agent-defaults",
            Some(json!({ "queue_limit": null,
                         "isolation": { "default": "worktree",
                                        "sandbox": { "default": "strands_box" } } })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let post = |body: Value| fx.call(Method::POST, "/v1/agents", Some(body));

    // The default is not provided here: the answer, and nothing made.
    let (status, body) = post(json!({ "repo_id": repo.id })).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_error(&body, "sandbox_unavailable");
    assert_eq!(
        body["message"],
        "Strands Box is not available on this runtime."
    );
    assert_eq!(made_so_far(&fx, &repo).await, (0, Vec::new()));
    // So is a sandbox that is asked for by name.
    let (status, body) = post(json!({ "repo_id": repo.id, "sandbox": "docker_sandboxes" })).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_error(&body, "sandbox_unavailable");
    assert_eq!(
        body["message"],
        "Docker Sandboxes is not available on this runtime."
    );
    assert_eq!(made_so_far(&fx, &repo).await, (0, Vec::new()));

    // No sandbox, asked for: an agent with none.
    let (status, body) = post(json!({ "repo_id": repo.id, "sandbox": "none" })).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["sandbox"], Value::Null, "{body}");
    // The agent's worktree is in the folder `made_so_far` reads: the empty
    // answers above were of a folder that holds what an agent makes.
    let made = made_so_far(&fx, &repo).await;
    assert_eq!(made.0, 1);
    assert!(!made.1.is_empty(), "the worktrees folder holds nothing");

    // A container agent takes no sandbox, named or by default.
    let (status, body) =
        post(json!({ "repo_id": repo.id, "isolation": "container", "sandbox": "strands_box" }))
            .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_error(&body, "sandbox_not_for_container");
    assert_eq!(
        body["message"],
        "A container already keeps the agent apart; a sandbox guards a folder or a worktree."
    );
    // Under the stored default sandbox, a container agent that names none
    // reaches the container's own answer (this repository has no remote) and
    // no sandbox's.
    let (status, body) = post(json!({ "repo_id": repo.id, "isolation": "container" })).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_error(&body, "needs_remote");
    // A word that is not a sandbox is the body's own refusal.
    let (status, body) = post(json!({ "repo_id": repo.id, "sandbox": "box" })).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_error(&body, "bad_request");
    assert_eq!(made_so_far(&fx, &repo).await, made);
}

#[tokio::test]
async fn health_reports_wire_schema_hash() {
    let fx = default_fx().await;
    let (status, body) = fx.call(Method::GET, "/v1/health", None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["schema_hash"], smithagents_core::WIRE_SCHEMA_HASH);
}

/// Waits until `agent` has no turn in flight: its message was taken before
/// the call answered, so a turn that has not begun yet counts.
async fn until_no_turn(fx: &Fx, agent: AgentId) {
    for _ in 0..400 {
        if !fx.state.service.turn_in_flight(agent) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("the turn did not end in time");
}

/// The modes of the person's messages kept for `agent`, oldest first.
async fn user_modes(fx: &Fx, agent: AgentId) -> Vec<Value> {
    let (status, body) = fx
        .call(Method::GET, &format!("/v1/agents/{agent}/messages"), None)
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    body.as_array()
        .unwrap_or_else(|| panic!("the messages are not a list: {body}"))
        .iter()
        .filter(|m| m["role"] == "user")
        .map(|m| m["mode"].clone())
        .collect()
}

#[tokio::test]
async fn a_message_body_carries_its_mode() {
    let harness = FakeHarness::scripted(vec![
        vec![completed()],
        vec![completed()],
        vec![text("asked"), completed()],
    ]);
    let fx = fixture(harness, 1024).await;
    let agent = fx.create_agent(&fx.add_repo().await).await;
    let uri = format!("/v1/agents/{}/messages", agent.id);

    let (status, body) = fx
        .call(
            Method::POST,
            &uri,
            Some(json!({ "text": "hi", "mode": "plan" })),
        )
        .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{body}");
    assert_eq!(body["mode"], "plan");
    until_no_turn(&fx, agent.id).await;
    let (status, body) = fx
        .call(Method::POST, &uri, Some(json!({ "text": "hi" })))
        .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{body}");
    until_no_turn(&fx, agent.id).await;
    // A word that is no mode is a body that does not read, and nothing is kept.
    let (status, body) = fx
        .call(
            Method::POST,
            &uri,
            Some(json!({ "text": "hi", "mode": "review" })),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_error(&body, "bad_request");
    let resp = post_chat(&fx, agent.id, json!({ "text": "hi", "mode": "ask" })).await;
    assert_eq!(resp.status(), StatusCode::OK);
    chat_body(resp).await;
    until_no_turn(&fx, agent.id).await;

    assert_eq!(user_modes(&fx, agent.id).await, ["plan", "agent", "ask"]);
}

// The key-source notice is a line of the daemon's in the chat, never a
// reply: the chat's stream holds the reply alone.
#[tokio::test]
async fn an_ask_chat_s_stream_holds_the_reply_and_not_the_key_source_notice() {
    let signed = |source| HarnessEvent::SignIn(SignInReading::KeySource(source));
    let harness = FakeHarness::scripted(vec![
        vec![signed(KeySource::ApiKeyHelper), text("one"), completed()],
        vec![signed(KeySource::None), text("two"), completed()],
    ]);
    let fx = fixture(harness, 1024).await;
    let agent = fx.create_agent(&fx.add_repo().await).await;
    let (status, body) = fx
        .call(
            Method::POST,
            &format!("/v1/agents/{}/messages", agent.id),
            Some(json!({ "text": "go" })),
        )
        .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{body}");
    until_no_turn(&fx, agent.id).await;

    let resp = post_chat(&fx, agent.id, json!({ "text": "look", "mode": "ask" })).await;
    assert_eq!(resp.status(), StatusCode::OK);
    let raw = chat_body(resp).await;
    let events = parse_sse(&raw);
    let joined: String = events
        .iter()
        .filter(|e| e["type"] == "text-delta")
        .map(|e| e["delta"].as_str().unwrap())
        .collect();
    assert_eq!(joined, "two");
    assert!(!raw.contains(KEY_SOURCE_NOTICE), "{raw}");
    // The stream ended on the turn's end, which comes after the notice.
    until_no_turn(&fx, agent.id).await;
    let (_, body) = fx
        .call(
            Method::GET,
            &format!("/v1/agents/{}/messages", agent.id),
            None,
        )
        .await;
    let texts: Vec<&str> = body
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["text"].as_str().unwrap())
        .collect();
    assert_eq!(texts, ["go", "one", "look", "two", KEY_SOURCE_NOTICE]);
}
