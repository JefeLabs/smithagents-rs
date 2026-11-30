mod common;

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use axum::body::Body;
use axum::http::{header, Method, Request, StatusCode};
use futures::StreamExt;
use http_body_util::BodyExt;
use serde_json::{json, Value};
use smithagents_core::agent::{Agent, ChatMessage, Repo, Role};
use smithagents_core::event::{Event, EventKind};
use smithagents_core::ids::AgentId;
use smithagents_core::limits::{DiskReading, MemoryReading, GIB};
use smithagents_core::palette::palette;
use smithagents_plugin_host::{CommandFinder, Secret, StaticSecrets};
use smithagents_server::api::{router, AppState};
use smithagents_server::events::EventBus;
use smithagents_server::feedback::FeedbackService;
use smithagents_server::harness::fake::FakeHarness;
use smithagents_server::harness::HarnessEvent;
use smithagents_server::intents::IntentService;
use smithagents_server::limits::{FixedClock, LimitsMonitor, ScriptedProbe};
use smithagents_server::paths::Paths;
use smithagents_server::plugins::{ManagerConfig, PluginManager};
use smithagents_server::queue::{Scheduler, SchedulerHandle};
use smithagents_server::secrets::{AgentEnv, AgentEnvSource, SecretsService};
use smithagents_server::service::AgentService;
use smithagents_server::store::Store;
use tempfile::TempDir;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::Message;
use tower::ServiceExt;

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
    async fn agent_env(&self) -> Result<AgentEnv, String> {
        self.0.lock().unwrap().clone()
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

/// Everything this test binary logs from the moment a test first asks, from
/// every test and every thread, at every level. Global on purpose, as in
/// `secrets.rs`: a subscriber set for one thread misses events whose call
/// site another test's thread reached first, and a line logged off the
/// test's thread (a request's task, a turn's) is seen too.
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
    let paths = Paths {
        home: tmp.path().join("home"),
    };
    paths.ensure_dirs().unwrap();
    let service = AgentService::new(
        store.clone(),
        bus.clone(),
        Arc::new(harness.clone()),
        paths.clone(),
        Duration::from_secs(3600),
    );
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
    );
    if !setup.no_limits {
        service.set_limits(limits.clone());
    }
    let env = SwitchedEnv::new();
    service.set_agent_env(Arc::new(env.clone()));
    let intents = IntentService::new(
        store.clone(),
        bus.clone(),
        Arc::new(harness.clone()),
        service.clone(),
        paths.clone(),
    );
    let sched = Scheduler::start(intents.clone(), service.clone(), store.clone(), bus.clone());
    let plugins = PluginManager::start(
        store.clone(),
        bus.clone(),
        Arc::new(StaticSecrets(Default::default())),
        vec![],
        ManagerConfig::default(),
    )
    .await
    .unwrap();
    let secrets = SecretsService::new(&paths, &[], CommandFinder::new(Vec::new()), bus.clone());
    let feedback = FeedbackService::new(
        store.clone(),
        intents.clone(),
        service.clone(),
        plugins.clone(),
        paths,
    );
    let state = AppState {
        service,
        intents,
        feedback,
        bus,
        store,
        plugins,
        secrets,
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

async fn raw(state: &AppState, req: Request<Body>) -> (StatusCode, Value) {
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
            EventKind::TurnDelta { agent_id, text, .. } if *agent_id == agent.id => {
                Some(text.clone())
            }
            EventKind::MessageAppended(m) if m.agent_id == agent.id => Some(m.text.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(
        published,
        [
            "hi",
            "token [secret], other [OTHER]",
            "token [secret], other [OTHER]",
            "Bash: echo [secret]",
        ]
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
    async fn agent_env(&self) -> Result<AgentEnv, String> {
        panic!("the source panicked holding {PANIC_HELD}")
    }
}

// The source runs inside the route's own task: a panic there is answered
// 500 and logged as a fixed text, never with its message.
#[tokio::test]
async fn a_service_task_that_panics_is_logged_without_its_message() {
    let logs = logs();
    let fx = fixture(FakeHarness::scripted(vec![]), 1024).await;
    let agent = fx.create_agent(&fx.add_repo().await).await;
    fx.state.service.set_agent_env(Arc::new(PanickingEnv));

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
// log searched is the whole log.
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
        (Method::GET, format!("/v1/intents/{id}")),
        (Method::POST, format!("/v1/intents/{id}/send")),
        (Method::GET, "/v1/settings/agent-defaults".to_owned()),
        (Method::PUT, "/v1/settings/agent-defaults".to_owned()),
        (Method::GET, "/v1/limits".to_owned()),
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

#[tokio::test]
async fn agent_defaults_round_trip() {
    let fx = default_fx().await;
    let (status, body) = fx
        .call(Method::GET, "/v1/settings/agent-defaults", None)
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, json!({ "queue_limit": null, "limits": limits_off() }));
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
    assert_eq!(body, json!({ "queue_limit": null, "limits": limits_off() }));
    let (status, body) = fx
        .call(
            Method::PUT,
            "/v1/settings/agent-defaults",
            Some(json!({ "queue_limit": 100000 })),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_error(&body, "invalid");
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
    let mut stored = json!({ "queue_limit": null, "limits": limits_off() });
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
    assert_eq!(body, json!({ "queue_limit": 3, "limits": limits_off() }));
    let (_, body) = fx
        .call(Method::GET, "/v1/settings/agent-defaults", None)
        .await;
    assert_eq!(body, json!({ "queue_limit": 3, "limits": limits_off() }));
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
            json!({ "queue_limit": queue_limit, "limits": limits_off() })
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
    assert_eq!(h[header::ACCESS_CONTROL_ALLOW_ORIGIN], "*");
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
        .header(header::ORIGIN, "http://localhost:5173")
        .body(Body::empty())
        .unwrap();
    let resp = router(fx.state.clone()).oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(resp.headers()[header::ACCESS_CONTROL_ALLOW_ORIGIN], "*");

    let req = Request::builder()
        .uri("/v1/health")
        .header(header::ORIGIN, "http://localhost:5173")
        .header(header::AUTHORIZATION, format!("Bearer {TOKEN}"))
        .body(Body::empty())
        .unwrap();
    let resp = router(fx.state.clone()).oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(resp.headers()[header::ACCESS_CONTROL_ALLOW_ORIGIN], "*");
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
