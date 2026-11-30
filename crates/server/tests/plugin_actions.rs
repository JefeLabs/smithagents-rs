//! Plugin actions: a start checked, each target planned and proposed with
//! the digest of what it shows and would send, the runs stored and
//! announced, and a run that has not started cancelled. Nothing in these
//! tests approves a run, so nothing is ever sent.
//!
//! The fixture plugin runs in the daemon's process, counting its syncs; its
//! requests go to a loopback server that records them. Its command finder
//! searches only an empty scratch folder: no test finds a program of the
//! machine.

use std::collections::HashMap;
use std::io::Write;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use axum::extract::{Request, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Router;
use chrono::{DateTime, TimeDelta, Utc};
use serde_json::{json, Value};
use smithagents_core::action::{
    ActionBatch, ActionRun, Actor, Credential, RequestBody, RunFilter, RunPlan, RunState, RunStep,
    RunTarget, StartRunsRequest, StepKind,
};
use smithagents_core::event::{Event, EventKind};
use smithagents_core::ids::{ActionBatchId, ActionRunId};
use smithagents_core::plugin::PluginState;
use smithagents_plugin_fixture::Fixture;
use smithagents_plugin_host::{
    CommandFinder, HttpPolicy, LinkedRuntime, PluginRuntime, StaticSecrets,
};
use smithagents_plugin_protocol::text::{hidden, ELLIPSIS};
use smithagents_plugin_protocol::{
    ActionOutcome, ActionPlan, ActionRequest, HostApi, HttpMethod, HttpRequest, HttpResponse,
    Manifest, Plugin, PluginError, SyncPage, SyncRequest,
};
use smithagents_server::api::ApiError;
use smithagents_server::events::EventBus;
use smithagents_server::plugins::{
    LoadedPlugin, ManagerConfig, ManagerError, Origin, PluginManager, WallClock,
};
use smithagents_server::store::{PlanToSend, PluginConfig, RunRecord, Store};
use sqlx::sqlite::{SqliteConnectOptions, SqliteConnection};
use sqlx::Connection;
use tempfile::TempDir;
use tokio::sync::broadcast;

/// The value of the fixture's secret `token`: never in a plan.
const TOKEN: &str = "s3cr3t-action-value";

// ---------------------------------------------------------------- the server

/// One request the loopback server received.
#[derive(Debug, Clone)]
struct Seen {
    method: String,
    path: String,
}

#[derive(Default)]
struct Shared {
    seen: Mutex<Vec<Seen>>,
    /// The status and body to answer a `(method, path)` with; `201 {}`
    /// otherwise.
    answers: Mutex<HashMap<(String, String), (u16, String)>>,
}

/// A loopback server (axum on `127.0.0.1:0`) that records each request.
struct Server {
    port: u16,
    shared: Arc<Shared>,
}

impl Server {
    async fn start() -> Server {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let shared = Arc::new(Shared::default());
        let app = Router::new().fallback(answer).with_state(shared.clone());
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        Server { port, shared }
    }

    fn url(&self, path: &str) -> String {
        format!("http://127.0.0.1:{}{path}", self.port)
    }

    /// The host a plan shows for this server.
    fn host(&self) -> String {
        format!("127.0.0.1:{}", self.port)
    }

    fn methods(&self) -> Vec<String> {
        let seen = self.shared.seen.lock().unwrap();
        seen.iter().map(|s| s.method.clone()).collect()
    }

    fn posts(&self) -> Vec<String> {
        let seen = self.shared.seen.lock().unwrap();
        seen.iter()
            .filter(|s| s.method == "POST")
            .map(|s| s.path.clone())
            .collect()
    }

    /// Answers `method` on `path` with `status` and `body` from now on.
    fn answer(&self, method: &str, path: &str, status: u16, body: &str) {
        self.shared
            .answers
            .lock()
            .unwrap()
            .insert((method.into(), path.into()), (status, body.into()));
    }
}

async fn answer(State(shared): State<Arc<Shared>>, req: Request) -> Response {
    let (method, path) = (req.method().to_string(), req.uri().path().to_string());
    shared.seen.lock().unwrap().push(Seen {
        method: method.clone(),
        path: path.clone(),
    });
    let answer = shared.answers.lock().unwrap().get(&(method, path)).cloned();
    match answer {
        Some((status, body)) => (StatusCode::from_u16(status).unwrap(), body).into_response(),
        None => (StatusCode::CREATED, "{}").into_response(),
    }
}

// ---------------------------------------------------------------- the plugin

/// The fixture plugin, counting its syncs. It answers a sync of `notes`
/// with an empty page, and two actions of the tests' own: `long-refusal`
/// refuses with over a megabyte of text, and `long-denial` plans a request
/// whose header's name, of 4 KiB, the send refuses.
struct Counting {
    syncs: AtomicUsize,
}

impl Plugin for Counting {
    fn sync(&self, host: &dyn HostApi, req: SyncRequest) -> Result<SyncPage, PluginError> {
        self.syncs.fetch_add(1, Ordering::SeqCst);
        if req.resource == "notes" {
            return Ok(SyncPage {
                upserts: Vec::new(),
                deletes: Vec::new(),
                next_cursor: None,
                done: true,
                snapshot_complete: false,
            });
        }
        Fixture.sync(host, req)
    }

    fn plan_action(
        &self,
        host: &dyn HostApi,
        req: ActionRequest,
    ) -> Result<ActionPlan, PluginError> {
        match req.action.as_str() {
            "long-refusal" => Err(PluginError::Refused {
                message: long_text(),
            }),
            "long-denial" => Ok(ActionPlan {
                summary: "Send a header no service takes".into(),
                details: Vec::new(),
                requests: vec![HttpRequest {
                    method: HttpMethod::Post,
                    url: req.settings["url"].as_str().unwrap_or_default().into(),
                    headers: vec![("X bad ".repeat(4096 / 6), "v".into())],
                    body: None,
                    auth: None,
                }],
                source_version: None,
            }),
            _ => Fixture.plan_action(host, req),
        }
    }

    fn complete_action(
        &self,
        host: &dyn HostApi,
        req: ActionRequest,
        plan: ActionPlan,
        responses: Vec<HttpResponse>,
    ) -> Result<ActionOutcome, PluginError> {
        Fixture.complete_action(host, req, plan, responses)
    }
}

/// Over a megabyte: words, hidden and direction-changing characters, and
/// characters of more than one byte.
fn long_text() -> String {
    "refused\u{202e} é\u{200b}\n".repeat(80_000)
}

/// The fixture's manifest under `id`: contract 2, in-process, the secret
/// `token`, settings `url`, `ms` and `refuse`, the resources `items` and
/// `notes`, and the actions, all remote, each taking a `text`.
fn manifest(id: &str) -> Manifest {
    let text =
        r#"{ key = "text", label = "Text", type = "text", multiline = true, required = true }"#;
    let mut toml = format!(
        r#"
id = "{id}"
name = "Fixture"
version = "0.1.0"
contract = 2
host = "in-process"
hosts = ["fixture.invalid"]

[[secrets]]
key = "token"
label = "Token"
hosts = ["fixture.invalid"]

[[settings]]
key = "url"
label = "Address"
kind = "text"
required = true

[[settings]]
key = "ms"
label = "Milliseconds"
kind = "text"

[[settings]]
key = "refuse"
label = "Refuse"
kind = "text"

[[resources]]
kind = "items"
label = "Items"
interval_secs = 60

[[resources]]
kind = "notes"
label = "Notes"
interval_secs = 60

[[actions]]
id = "note"
label = "Note"
effect = "remote"
applies_to = {{ resource = "items", scope = "selection" }}
inputs = [{text}]
"#
    );
    for action in [
        "checked-note",
        "two-notes",
        "loud",
        "refuse",
        "conflict",
        "write-in-plan",
        "too-many",
        "slow-note",
        "panic",
        "long-refusal",
        "long-denial",
    ] {
        toml.push_str(&format!(
            "\n[[actions]]\nid = \"{action}\"\nlabel = \"Do {action}\"\neffect = \"remote\"\n\
             applies_to = {{ resource = \"items\", scope = \"row\" }}\ninputs = [{text}]\n"
        ));
    }
    // Never planned: each is started only to be refused.
    toml.push_str(&format!(
        r#"
[[actions]]
id = "list-note"
label = "Note the list"
effect = "remote"
applies_to = {{ resource = "items", scope = "resource" }}
inputs = [{text}, {{ key = "about", label = "About", type = "text", options_from = {{ resource = "items" }} }}]

[[actions]]
id = "pair-note"
label = "Note either"
effect = "remote"
applies_to = {{ resource = ["items", "notes"], scope = "selection" }}
inputs = [{text}]

[[actions]]
id = "own-note"
label = "Note the plugin"
effect = "remote"
inputs = [{text}]
"#
    ));
    Manifest::parse(&toml).unwrap()
}

// ---------------------------------------------------------------- the log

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

fn logged() -> String {
    String::from_utf8_lossy(&captured_log().lock().unwrap()).into_owned()
}

// ---------------------------------------------------------------- the fixture

/// A plugin of the fixture: its id and its call timeout.
type Spec = (&'static str, Duration);

const FIXTURE: Spec = ("fixture", Duration::from_secs(60));

struct Fx {
    store: Store,
    bus: EventBus,
    manager: PluginManager,
    server: Server,
    events: Mutex<broadcast::Receiver<Event>>,
    counting: Arc<Counting>,
    /// The wall time the manager reads; a test moves it.
    now: Arc<Mutex<DateTime<Utc>>>,
    plugins: Vec<Spec>,
    /// An empty folder: the only place the command finder searches.
    scratch: TempDir,
}

async fn fixture() -> Fx {
    fixture_on(Store::open_in_memory().await.unwrap(), &[FIXTURE]).await
}

/// The fixture over `store`, with `plugins`, each set up and its records
/// synced.
async fn fixture_on(store: Store, plugins: &[Spec]) -> Fx {
    captured_log();
    let server = Server::start().await;
    let bus = EventBus::new(4096);
    let events = Mutex::new(bus.subscribe(None).unwrap().live);
    let now = Arc::new(Mutex::new(
        "2026-11-30T09:00:00Z".parse::<DateTime<Utc>>().unwrap(),
    ));
    let counting = Arc::new(Counting {
        syncs: AtomicUsize::new(0),
    });
    let scratch = TempDir::new().unwrap();
    let manager = start(&store, &bus, &counting, &now, plugins, scratch.path()).await;
    let fx = Fx {
        store,
        bus,
        manager,
        server,
        events,
        counting,
        now,
        plugins: plugins.to_vec(),
        scratch,
    };
    for (id, _) in plugins {
        fx.manager
            .set_settings(id, json!({"url": fx.server.url("/note"), "ms": "300"}))
            .await
            .unwrap();
    }
    fx.sync_items().await;
    fx
}

/// A manager over `store` with the fixture's plugins, each over a
/// `LinkedRuntime` of `counting` with its call timeout.
async fn start(
    store: &Store,
    bus: &EventBus,
    counting: &Arc<Counting>,
    now: &Arc<Mutex<DateTime<Utc>>>,
    plugins: &[Spec],
    scratch: &Path,
) -> PluginManager {
    let loaded = plugins
        .iter()
        .map(|(id, timeout)| {
            let runtime: Arc<dyn PluginRuntime> =
                Arc::new(LinkedRuntime::new(counting.clone(), *timeout));
            LoadedPlugin {
                manifest: manifest(id),
                origin: Origin::Builtin,
                runtime: Ok(runtime),
                icons: Vec::new(),
                notes: Vec::new(),
            }
        })
        .collect();
    let secrets = StaticSecrets(
        plugins
            .iter()
            .map(|(id, _)| ((id.to_string(), "token".to_string()), TOKEN.to_string()))
            .collect(),
    );
    let cfg = ManagerConfig {
        http: HttpPolicy {
            allow_insecure_loopback: true,
            ..HttpPolicy::default()
        },
        commands: CommandFinder::new(vec![scratch.to_path_buf()]),
        ..ManagerConfig::default()
    };
    let now = Arc::clone(now);
    let clock: WallClock = Arc::new(move || *now.lock().unwrap());
    PluginManager::start_with_clock(
        store.clone(),
        bus.clone(),
        Arc::new(secrets),
        loaded,
        cfg,
        clock,
    )
    .await
    .unwrap()
}

impl Fx {
    /// Every plugin's `items` synced: six records, `item-1` to `item-6`.
    async fn sync_items(&self) {
        for (id, _) in &self.plugins {
            // A sync may be running already: new settings made it due.
            match self.manager.sync_now(id, "items").await {
                Ok(()) | Err(ManagerError::Busy) => {}
                Err(e) => panic!("{e:?}"),
            }
        }
        self.manager.run_due().await;
        for (id, _) in &self.plugins {
            let status = self.manager.get(id).await.unwrap();
            let items = status.resources.iter().find(|r| r.kind == "items").unwrap();
            assert_eq!(items.item_count, 6, "{id}");
        }
    }

    /// A start of `action` of the plugin `fixture` on `targets`.
    async fn start(
        &self,
        action: &str,
        targets: &[&str],
        inputs: Value,
    ) -> Result<ActionBatch, ManagerError> {
        self.start_on("fixture", action, targets, inputs).await
    }

    async fn start_on(
        &self,
        plugin: &str,
        action: &str,
        targets: &[&str],
        inputs: Value,
    ) -> Result<ActionBatch, ManagerError> {
        let req = StartRunsRequest {
            resource: None,
            targets: targets.iter().map(|t| t.to_string()).collect(),
            inputs,
        };
        self.manager.start_runs(plugin, action, req).await
    }

    /// The one run a start of `action` on `target` made.
    async fn run_of(&self, action: &str, target: &str) -> ActionRun {
        let mut batch = self
            .start(action, &[target], json!({"text": "hello"}))
            .await
            .unwrap();
        assert_eq!(batch.runs.len(), 1);
        batch.runs.remove(0)
    }

    /// Every event published since the last call.
    fn events(&self) -> Vec<EventKind> {
        let mut events = self.events.lock().unwrap();
        let mut out = Vec::new();
        while let Ok(e) = events.try_recv() {
            out.push(e.kind);
        }
        out
    }

    /// The runs announced since the last call to [`Self::events`].
    fn announced(&self) -> Vec<ActionRun> {
        self.events()
            .into_iter()
            .filter_map(|e| match e {
                EventKind::ActionRunUpdated(run) => Some(run),
                _ => None,
            })
            .collect()
    }

    fn syncs(&self) -> usize {
        self.counting.syncs.load(Ordering::SeqCst)
    }

    /// Moves the manager's wall clock on by `secs`.
    fn advance(&self, secs: i64) -> DateTime<Utc> {
        let mut now = self.now.lock().unwrap();
        *now += TimeDelta::seconds(secs);
        *now
    }

    /// Every stored run, newest first.
    async fn runs(&self) -> Vec<ActionRun> {
        self.manager
            .action_runs(&RunFilter {
                limit: Some(200),
                ..RunFilter::default()
            })
            .await
            .unwrap()
    }

    /// A new manager over the same store, as after the daemon restarted.
    async fn restart(&mut self) {
        self.manager.shutdown().await;
        self.manager = start(
            &self.store,
            &self.bus,
            &self.counting,
            &self.now,
            &self.plugins,
            self.scratch.path(),
        )
        .await;
    }
}

fn digest(run: &ActionRun) -> &str {
    run.plan_digest.as_deref().unwrap()
}

fn steps(run: &ActionRun) -> Vec<StepKind> {
    run.history.iter().map(|step| step.kind).collect()
}

// ---------------------------------------------------------------- proposing

#[tokio::test]
async fn a_remote_action_is_proposed_with_its_plan_and_digest_and_sends_nothing() {
    let fx = fixture().await;
    let syncs = fx.syncs();
    fx.events();
    let batch = fx
        .start("checked-note", &["item-1"], json!({"text": "hello"}))
        .await
        .unwrap();
    let run = &batch.runs[0];
    assert_eq!(
        (run.state, run.awaits_decision, run.batch_id),
        (RunState::Proposed, true, batch.id)
    );
    assert_eq!(
        (
            run.plugin_id.as_str(),
            run.action.as_str(),
            run.label.as_str()
        ),
        ("fixture", "checked-note", "Do checked-note")
    );
    assert_eq!(
        (run.effect.as_str(), run.resource.as_deref()),
        ("remote", Some("items"))
    );
    assert_eq!(
        run.target,
        Some(RunTarget {
            id: "item-1".into(),
            title: "Item item-1".into()
        })
    );
    let Some(RunPlan::Requests {
        summary, requests, ..
    }) = &run.plan
    else {
        panic!("{run:?}")
    };
    assert_eq!(summary, "Add a note to Item item-1");
    let r = &requests[0];
    assert_eq!(
        (r.method.as_str(), r.path.as_str(), r.host.as_str()),
        ("POST", "/note", fx.server.host().as_str())
    );
    assert!(r.headers.contains(&("X-Fixture".into(), "note".into())));
    assert_eq!(
        r.credential,
        Some(Credential {
            header: "Authorization".into(),
            secrets: vec!["token".into()]
        })
    );
    assert_eq!(
        r.body,
        Some(RequestBody {
            text: "hello".into(),
            size: 5
        })
    );
    assert!(!r.hidden_characters);
    assert_eq!(run.plan_digest.as_ref().unwrap().len(), 64);
    assert_eq!(
        (run.approved_by, run.approved_at, run.requests_sent),
        (None, None, 0)
    );
    assert_eq!((run.proposed_by, run.error.as_deref()), (Actor::User, None));
    assert_eq!(steps(run), [StepKind::Proposed]);
    assert_eq!(
        fx.server.methods(),
        ["GET"],
        "the plan's read, and no write"
    );
    assert_eq!(fx.syncs(), syncs, "a proposal asks for no sync");
    assert!(
        matches!(fx.events().last(), Some(EventKind::ActionRunUpdated(r)) if r.id == run.id && r.inputs.is_none())
    );

    // Listed without its inputs; read alone with them.
    let listed = fx.runs().await;
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].inputs, None);
    assert_eq!(&listed[0], run);
    let alone = fx.manager.action_run(run.id).await.unwrap();
    assert_eq!(alone.inputs, Some(json!({"text": "hello"})));
    assert_eq!(
        ActionRun {
            inputs: None,
            ..alone
        },
        *run
    );
    assert!(!format!("{run:?} {listed:?}").contains(TOKEN));

    // Its log line names the run, never what it holds.
    let log = logged();
    assert!(log.contains(&run.id.to_string()), "{log}");
    assert!(!log.contains("Add a note to Item item-1"), "{log}");
    assert!(!log.contains(TOKEN), "{log}");
}

#[tokio::test]
async fn runs_are_listed_and_read_by_id() {
    let fx = fixture().await;
    assert!(fx.runs().await.is_empty());
    let first = fx.run_of("checked-note", "item-1").await;
    fx.advance(60);
    let batch = fx
        .start("note", &["item-2", "item-3"], json!({"text": "two"}))
        .await
        .unwrap();
    let listed = fx.runs().await;
    assert_eq!(listed.len(), 3);
    assert_eq!(listed[2], first, "newest proposal first");
    assert!(listed.iter().all(|run| run.inputs.is_none()));
    let of_batch = fx
        .manager
        .action_runs(&RunFilter {
            batch: Some(batch.id),
            ..RunFilter::default()
        })
        .await
        .unwrap();
    assert_eq!(of_batch.len(), 2);
    assert!(of_batch.iter().all(|run| batch.runs.contains(run)));
    assert!(matches!(
        fx.manager
            .action_runs(&RunFilter {
                before: Some(ActionRunId::new()),
                ..RunFilter::default()
            })
            .await,
        Err(ManagerError::UnknownRun)
    ));
    assert!(matches!(
        fx.manager.action_run(ActionRunId::new()).await,
        Err(ManagerError::UnknownRun)
    ));
    // A batch is answered in the order its records were named.
    let named: Vec<&str> = batch
        .runs
        .iter()
        .map(|run| run.target.as_ref().unwrap().id.as_str())
        .collect();
    assert_eq!(named, ["item-2", "item-3"]);
    assert_ne!(batch.runs[0].batch_id, first.batch_id);
}

#[tokio::test]
async fn two_plans_that_differ_in_anything_shown_or_sent_differ_in_their_digest() {
    let fx = fixture().await;
    // The same action on two records.
    let batch = fx
        .start("note", &["item-1", "item-2"], json!({"text": "a"}))
        .await
        .unwrap();
    let a = batch.runs[0].clone();
    assert_ne!(digest(&a), digest(&batch.runs[1]));
    fx.manager.cancel_batch(batch.id).await.unwrap();

    // Another text.
    let b = fx
        .start("note", &["item-1"], json!({"text": "b"}))
        .await
        .unwrap()
        .runs
        .remove(0);
    assert_ne!(digest(&b), digest(&a));
    fx.manager.cancel_run(b.id).await.unwrap();

    // The same plan twice: the same digest.
    let again = fx
        .start("note", &["item-1"], json!({"text": "a"}))
        .await
        .unwrap()
        .runs
        .remove(0);
    assert_eq!(again.plan, a.plan);
    assert_eq!(digest(&again), digest(&a));
    fx.manager.cancel_run(again.id).await.unwrap();

    // Bodies of 9 KiB that differ only in their last byte: the same text
    // shown, other digests.
    let x = "x".repeat(9 * 1024);
    let y = format!("{}y", &x[1..]);
    let mut shown = Vec::new();
    for text in [&x, &y] {
        let run = fx
            .start("note", &["item-1"], json!({ "text": text }))
            .await
            .unwrap()
            .runs
            .remove(0);
        fx.manager.cancel_run(run.id).await.unwrap();
        shown.push(run);
    }
    assert_eq!(shown[0].plan, shown[1].plan, "what is shown is the same");
    assert_ne!(digest(&shown[0]), digest(&shown[1]));

    // What the plugin saw of the target, which is sent and not shown.
    let mut seen = Vec::new();
    for version in ["v1", "v2"] {
        fx.server.answer("GET", "/note", 200, version);
        let run = fx.run_of("checked-note", "item-1").await;
        fx.manager.cancel_run(run.id).await.unwrap();
        seen.push(run);
    }
    assert_eq!(seen[0].plan, seen[1].plan);
    assert_ne!(digest(&seen[0]), digest(&seen[1]));
}

#[tokio::test]
async fn the_plan_is_shown_bounded_and_clean_with_its_headers_and_credential() {
    let fx = fixture().await;
    let run = fx.run_of("loud", "item-1").await;
    let Some(RunPlan::Requests {
        summary,
        details,
        requests,
    }) = &run.plan
    else {
        panic!("{run:?}")
    };
    assert_eq!(
        (summary.as_str(), details.as_slice()),
        ("Add a note now", &["zero width".to_string()][..])
    );
    let r = &requests[0];
    assert!(r.headers.contains(&("X-Fixture".into(), "a b".into())));
    let body = r.body.as_ref().unwrap();
    // The body's first 8 KiB (a, U+200B, b, then x), cleaned; its whole size
    // in bytes.
    assert_eq!(body.text, format!("a b{}", "x".repeat(8 * 1024 - 5)));
    assert_eq!(body.size, 1 + 3 + 1 + 9 * 1024);
    assert!(r.hidden_characters);
    assert_eq!(
        r.credential,
        Some(Credential {
            header: "Authorization".into(),
            secrets: vec!["token".into()]
        })
    );
    assert!(!format!("{run:?}").contains(TOKEN));
    // Stored as shown.
    assert_eq!(fx.runs().await, [run]);
}

// ---------------------------------------------------------------- failing

#[tokio::test]
async fn a_first_plan_that_fails_is_recorded_not_proposed() {
    let fx = fixture().await;
    fx.events();
    let cases = [
        ("refuse", RunState::Refused, "the fixture refuses"),
        (
            "too-many",
            RunState::Failed,
            "the plugin broke the contract: plan requests: 11 (1 to 10)",
        ),
        (
            "panic",
            RunState::Failed,
            "the plugin crashed: fixture panic in a plan",
        ),
        (
            "write-in-plan",
            RunState::Failed,
            "denied: POST is not allowed while planning an action; only GET and HEAD",
        ),
    ];
    for (action, state, error) in cases {
        let run = fx.run_of(action, "item-1").await;
        assert_eq!(
            (run.state, run.error.as_deref(), run.awaits_decision),
            (state, Some(error), false),
            "{action}"
        );
        assert_eq!((&run.plan, &run.plan_digest), (&None, &None), "{action}");
        let ended = match state {
            RunState::Refused => StepKind::Refused,
            _ => StepKind::Failed,
        };
        assert_eq!(steps(&run), [ended], "{action}");
        assert!(!run.is_open(), "{action}");
        assert_eq!(fx.announced(), std::slice::from_ref(&run), "{action}");
        // The record is free again.
        let again = fx.run_of(action, "item-1").await;
        assert_eq!(again.state, state, "{action}");
        fx.announced();
    }
    assert!(fx.server.posts().is_empty(), "nothing was written");
    // An in-process call that panicked does not stop the plugin.
    let status = fx.manager.get("fixture").await.unwrap();
    assert_eq!(status.state, PluginState::Ready);
}

#[tokio::test]
async fn every_error_a_start_composes_is_one_bounded_line() {
    let fx = fixture().await;
    let refused = fx.run_of("long-refusal", "item-1").await;
    let denied = fx.run_of("long-denial", "item-1").await;
    assert_eq!(
        (refused.state, denied.state),
        (RunState::Refused, RunState::Failed)
    );
    for (run, starts) in [
        (&refused, "refused é refused é"),
        (
            &denied,
            "request 1 of 1 could not be sent: denied: invalid header name \"X bad X bad",
        ),
    ] {
        let error = run.error.as_deref().unwrap();
        assert!(error.starts_with(starts), "{error}");
        assert!(error.len() <= 1024, "{}", error.len());
        assert!(error.ends_with(ELLIPSIS), "{error}");
        assert!(!error.chars().any(hidden), "{error:?}");
        // Stored as it was answered.
        assert_eq!(
            &fx.manager.action_run(run.id).await.unwrap().error,
            &run.error
        );
    }
    assert!(fx.server.methods().is_empty());
}

#[tokio::test]
async fn a_plan_that_times_out_stops_a_native_plugin_as_a_sync_would() {
    let fx = fixture_on(
        Store::open_in_memory().await.unwrap(),
        &[FIXTURE, ("slow", Duration::from_millis(200))],
    )
    .await;
    fx.manager
        .set_settings("slow", json!({"url": fx.server.url("/note"), "ms": "1000"}))
        .await
        .unwrap();
    fx.manager.run_due().await;
    let run = fx
        .start_on("slow", "slow-note", &["item-1"], json!({"text": "late"}))
        .await
        .unwrap()
        .runs
        .remove(0);
    assert_eq!(
        (run.state, run.error.as_deref()),
        (RunState::Failed, Some("the plugin call timed out"))
    );
    let status = fx.manager.get("slow").await.unwrap();
    assert_eq!(
        status.state,
        PluginState::Failed {
            message: "the plugin call timed out; it will not run again until the daemon restarts"
                .into()
        }
    );
    // Stopped as a sync's timeout stops it: nothing more is started.
    assert!(matches!(
        fx.start_on("slow", "note", &["item-2"], json!({"text": "x"}))
            .await,
        Err(ManagerError::Disabled)
    ));
    // The other plugin runs on.
    assert_eq!(
        fx.run_of("checked-note", "item-1").await.state,
        RunState::Proposed
    );
}

// ---------------------------------------------------------------- one at a time

#[tokio::test]
async fn one_run_at_a_time_per_action_and_record() {
    let mut fx = fixture().await;
    let first = fx.run_of("checked-note", "item-1").await;
    let gets = fx.server.methods().len();
    assert!(matches!(
        fx.start("checked-note", &["item-1"], json!({"text": "again"}))
            .await,
        Err(ManagerError::ActionInProgress)
    ));
    assert_eq!(fx.server.methods().len(), gets, "nothing was planned");
    // Another action on the record is not held by it.
    let noted = fx
        .start("note", &["item-1"], json!({"text": "n"}))
        .await
        .unwrap();
    // A selection naming item-1 among others: refused whole, nothing stored.
    let before = fx.runs().await.len();
    assert!(matches!(
        fx.start(
            "note",
            &["item-2", "item-1", "item-3"],
            json!({"text": "n"})
        )
        .await,
        Err(ManagerError::ActionInProgress)
    ));
    assert_eq!(fx.runs().await.len(), before);
    // ...and the others it named were not held.
    let others = fx
        .start("note", &["item-2", "item-3"], json!({"text": "n"}))
        .await
        .unwrap();
    fx.manager.cancel_batch(others.id).await.unwrap();
    fx.manager.cancel_batch(noted.id).await.unwrap();

    fx.manager.cancel_run(first.id).await.unwrap();
    assert!(fx
        .start("checked-note", &["item-1"], json!({"text": "again"}))
        .await
        .is_ok());

    // Two starts at once on one record: one of them is proposed.
    let (a, b) = tokio::join!(
        fx.start("checked-note", &["item-2"], json!({"text": "a"})),
        fx.start("checked-note", &["item-2"], json!({"text": "b"})),
    );
    assert_eq!([a.is_ok(), b.is_ok()].iter().filter(|ok| **ok).count(), 1);
    assert!(matches!(
        a.err().or(b.err()),
        Some(ManagerError::ActionInProgress)
    ));

    // After a restart on the same store, the open proposals still hold
    // their records.
    fx.restart().await;
    for record in ["item-1", "item-2"] {
        assert!(
            matches!(
                fx.start("checked-note", &[record], json!({"text": "later"}))
                    .await,
                Err(ManagerError::ActionInProgress)
            ),
            "{record}"
        );
    }
    assert!(fx
        .start("checked-note", &["item-3"], json!({"text": "later"}))
        .await
        .is_ok());
}

/// A run of `checked-note` on `target` as the store keeps one, in `state`,
/// awaiting a decision or not.
fn stored_run(target: &str, state: RunState, awaits_decision: bool) -> RunRecord {
    let at: DateTime<Utc> = "2026-11-30T08:00:00Z".parse().unwrap();
    RunRecord {
        run: ActionRun {
            id: ActionRunId::new(),
            batch_id: ActionBatchId::new(),
            plugin_id: "fixture".into(),
            action: "checked-note".into(),
            label: "Do checked-note".into(),
            effect: "remote".into(),
            resource: Some("items".into()),
            target: Some(RunTarget {
                id: target.into(),
                title: format!("Item {target}"),
            }),
            state,
            awaits_decision,
            plan: None,
            plan_digest: None,
            proposed_by: Actor::User,
            proposed_at: at,
            approved_by: None,
            approved_at: None,
            requests_sent: 1,
            outcome: None,
            error: Some("the fixture saw a conflict".into()),
            history: vec![RunStep {
                kind: StepKind::Conflict,
                at,
            }],
            updated_at: at,
            inputs: None,
        },
        inputs: json!({"text": "earlier"}),
        plan: None::<PlanToSend>,
    }
}

#[tokio::test]
async fn a_finished_conflict_holds_no_record_after_a_restart() {
    let mut fx = fixture().await;
    // The plugin reported a conflict after a send: final, not open. And a
    // conflict holding a new plan, which awaits a decision: open.
    let finished = stored_run("item-1", RunState::Conflict, false);
    let waiting = stored_run("item-2", RunState::Conflict, true);
    fx.store
        .insert_action_runs(&[finished, waiting])
        .await
        .unwrap();
    fx.restart().await;
    assert!(fx
        .start("checked-note", &["item-1"], json!({"text": "x"}))
        .await
        .is_ok());
    assert!(matches!(
        fx.start("checked-note", &["item-2"], json!({"text": "x"}))
            .await,
        Err(ManagerError::ActionInProgress)
    ));
}

#[tokio::test]
async fn a_start_that_fails_to_store_its_runs_holds_no_record() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("daemon.db");
    let store = Store::open(&path).await.unwrap();
    let fx = fixture_on(store, &[FIXTURE]).await;
    let mut conn = SqliteConnection::connect_with(&SqliteConnectOptions::new().filename(&path))
        .await
        .unwrap();
    sqlx::query(
        "CREATE TRIGGER refuse_runs BEFORE INSERT ON action_runs \
         BEGIN SELECT RAISE(ABORT, 'refused by the test'); END",
    )
    .execute(&mut conn)
    .await
    .unwrap();
    fx.events();
    let refused = fx
        .start("note", &["item-1", "item-2"], json!({"text": "n"}))
        .await;
    assert!(
        matches!(refused, Err(ManagerError::Store(_))),
        "{refused:?}"
    );
    assert!(fx.announced().is_empty(), "nothing is announced");
    sqlx::query("DROP TRIGGER refuse_runs")
        .execute(&mut conn)
        .await
        .unwrap();
    conn.close().await.unwrap();
    // Both records are free.
    let batch = fx
        .start("note", &["item-1", "item-2"], json!({"text": "n"}))
        .await
        .unwrap();
    assert!(batch.runs.iter().all(|run| run.state == RunState::Proposed));
}

// ---------------------------------------------------------------- refusals

#[tokio::test]
async fn a_start_is_refused_before_anything_is_planned() {
    let mut fx = fixture().await;
    let text = || json!({"text": "x"});
    let start = |plugin: &'static str,
                 action: &'static str,
                 resource: Option<&str>,
                 targets: Vec<String>,
                 inputs: Value| {
        let req = StartRunsRequest {
            resource: resource.map(str::to_owned),
            targets,
            inputs,
        };
        let manager = fx.manager.clone();
        async move { manager.start_runs(plugin, action, req).await }
    };
    let ids = |ids: &[&str]| ids.iter().map(|id| id.to_string()).collect::<Vec<_>>();

    assert!(matches!(
        start("nope", "note", None, ids(&["item-1"]), text()).await,
        Err(ManagerError::UnknownPlugin)
    ));
    assert!(matches!(
        start("fixture", "nope", None, ids(&["item-1"]), text()).await,
        Err(ManagerError::UnknownAction)
    ));
    let fifty_one: Vec<String> = (0..51).map(|n| format!("item-{n}")).collect();
    let targets: Vec<(&str, Option<&str>, Vec<String>, &str)> = vec![
        (
            "checked-note",
            None,
            ids(&["item-1", "item-2"]),
            "this action applies to one record",
        ),
        (
            "checked-note",
            None,
            Vec::new(),
            "this action applies to one record",
        ),
        (
            "note",
            None,
            fifty_one,
            "this action applies to 1 to 50 records",
        ),
        (
            "note",
            None,
            Vec::new(),
            "this action applies to 1 to 50 records",
        ),
        (
            "list-note",
            None,
            ids(&["item-1"]),
            "this action applies to no record",
        ),
        (
            "own-note",
            None,
            ids(&["item-1"]),
            "this action applies to no record",
        ),
        (
            "own-note",
            Some("items"),
            Vec::new(),
            "this action applies to no resource",
        ),
        (
            "note",
            Some("nope"),
            ids(&["item-1"]),
            "the action does not apply to that resource",
        ),
        (
            "pair-note",
            None,
            ids(&["item-1"]),
            "name the resource the records belong to",
        ),
        (
            "note",
            None,
            ids(&["item-1", "item-1"]),
            "a record is named twice",
        ),
        (
            "note",
            None,
            ids(&[""]),
            "a record id is empty or longer than 4 KiB",
        ),
        (
            "note",
            None,
            vec!["i".repeat(4097)],
            "a record id is empty or longer than 4 KiB",
        ),
    ];
    for (action, resource, named, sentence) in targets {
        let refused = start("fixture", action, resource, named, text()).await;
        assert!(
            matches!(&refused, Err(ManagerError::InvalidTargets(s)) if *s == sentence),
            "{action}: {refused:?}"
        );
    }
    let inputs = [
        ("note", json!({}), "input \"text\" is required"),
        (
            "note",
            json!({"text": "x", "other": 1}),
            "an input is not one this action takes",
        ),
        (
            "list-note",
            json!({"text": "x", "about": "item-99"}),
            "input \"about\" names no stored record of its resource",
        ),
    ];
    for (action, given, sentence) in inputs {
        let targets = if action == "note" {
            ids(&["item-1"])
        } else {
            Vec::new()
        };
        let refused = start("fixture", action, None, targets, given).await;
        assert!(
            matches!(&refused, Err(ManagerError::InvalidInputs(s)) if s == sentence),
            "{action}: {refused:?}"
        );
    }
    assert!(matches!(
        start("fixture", "note", None, ids(&["item-1", "item-99"]), text()).await,
        Err(ManagerError::UnknownRecord)
    ));

    fx.manager.set_enabled("fixture", false).await.unwrap();
    assert!(matches!(
        start("fixture", "note", None, ids(&["item-1"]), text()).await,
        Err(ManagerError::Disabled)
    ));
    fx.manager.set_enabled("fixture", true).await.unwrap();

    // Stored settings that no longer validate, as a later manifest may find.
    fx.store
        .set_plugin_config(
            "fixture",
            &PluginConfig {
                enabled: true,
                settings: json!({"ms": "300"}),
            },
        )
        .await
        .unwrap();
    fx.restart().await;
    let refused = fx.start("note", &["item-1"], text()).await;
    assert!(
        matches!(&refused, Err(ManagerError::InvalidSettings(_))),
        "{refused:?}"
    );

    assert!(fx.runs().await.is_empty(), "no run was stored");
    assert!(fx.server.methods().is_empty(), "nothing was planned");
}

#[tokio::test]
async fn each_refusal_answers_its_code_and_sentence() {
    let cases = [
        (
            ManagerError::UnknownAction,
            404,
            "action_not_found",
            "the plugin declares no such action",
        ),
        (
            ManagerError::InvalidTargets("a record is named twice"),
            400,
            "invalid_targets",
            "a record is named twice",
        ),
        (
            ManagerError::InvalidInputs("input \"text\" is required".into()),
            400,
            "invalid_inputs",
            "input \"text\" is required",
        ),
        (
            ManagerError::ActionInProgress,
            409,
            "action_in_progress",
            "a run of this action on one of these records has not ended",
        ),
        (
            ManagerError::UnknownRun,
            404,
            "action_run_not_found",
            "no such action run",
        ),
        (
            ManagerError::UnknownBatch,
            404,
            "action_batch_not_found",
            "no such batch of action runs",
        ),
        (
            ManagerError::NotCancellable,
            409,
            "not_cancellable",
            "only a run that has not started can be cancelled",
        ),
    ];
    for (e, status, code, message) in cases {
        assert_eq!(e.to_string(), message);
        let answer = ApiError::from(e).into_response();
        assert_eq!(answer.status().as_u16(), status, "{code}");
        let body = axum::body::to_bytes(answer.into_body(), usize::MAX)
            .await
            .unwrap();
        let body: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(body, json!({"error": code, "message": message}));
    }
}

// ---------------------------------------------------------------- cancelling

#[tokio::test]
async fn cancelling_ends_only_a_run_that_has_not_started() {
    let fx = fixture().await;
    let run = fx.run_of("checked-note", "item-1").await;
    fx.events();
    let at = fx.advance(90);
    let cancelled = fx.manager.cancel_run(run.id).await.unwrap();
    assert_eq!(
        (
            cancelled.state,
            cancelled.error.as_deref(),
            cancelled.awaits_decision
        ),
        (RunState::Cancelled, None, false)
    );
    assert_eq!(steps(&cancelled), [StepKind::Proposed, StepKind::Cancelled]);
    assert_eq!(cancelled.updated_at, at);
    assert_eq!(
        (&cancelled.plan, &cancelled.plan_digest),
        (&run.plan, &run.plan_digest),
        "what was shown is kept"
    );
    assert_eq!(fx.announced(), std::slice::from_ref(&cancelled));
    assert_eq!(
        fx.manager.action_run(run.id).await.unwrap().state,
        RunState::Cancelled
    );
    // The record is free again.
    let next = fx.run_of("checked-note", "item-1").await;
    fx.manager.cancel_run(next.id).await.unwrap();
    // Once ended, it cannot be cancelled again; nor can a run that failed.
    assert!(matches!(
        fx.manager.cancel_run(run.id).await,
        Err(ManagerError::NotCancellable)
    ));
    let refused = fx.run_of("refuse", "item-1").await;
    assert!(matches!(
        fx.manager.cancel_run(refused.id).await,
        Err(ManagerError::NotCancellable)
    ));
    assert!(matches!(
        fx.manager.cancel_run(ActionRunId::new()).await,
        Err(ManagerError::UnknownRun)
    ));

    // A batch of one cancelled run and one proposed: the proposed one is
    // cancelled, the other left as it is.
    let batch = fx
        .start("note", &["item-2", "item-3"], json!({"text": "n"}))
        .await
        .unwrap();
    let first = fx.manager.cancel_run(batch.runs[0].id).await.unwrap();
    fx.events();
    let later = fx.advance(30);
    let after = fx.manager.cancel_batch(batch.id).await.unwrap();
    assert_eq!(after.id, batch.id);
    assert_eq!(after.runs.len(), 2);
    let second = after
        .runs
        .iter()
        .find(|run| run.id == batch.runs[1].id)
        .unwrap();
    assert_eq!(
        (second.state, second.updated_at),
        (RunState::Cancelled, later)
    );
    assert!(after.runs.contains(&first), "left as it was");
    assert_eq!(
        fx.announced(),
        std::slice::from_ref(second),
        "only the one it cancelled"
    );
    // Cancelling it again changes nothing.
    let again = fx.manager.cancel_batch(batch.id).await.unwrap();
    assert_eq!(again.runs.len(), 2);
    assert!(fx.announced().is_empty());
    assert!(matches!(
        fx.manager.cancel_batch(ActionBatchId::new()).await,
        Err(ManagerError::UnknownBatch)
    ));
    assert!(fx.server.posts().is_empty(), "nothing was sent");
}
