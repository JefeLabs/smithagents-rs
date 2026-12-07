//! Plugin actions: a start checked, each target planned and proposed with
//! the digest of what it shows and would send, the runs stored and
//! announced; a run approved by naming that digest, planned again,
//! compared, sent, completed and followed by a sync; and a run that has
//! not started cancelled.
//!
//! The fixture plugin runs in the daemon's process, counting its syncs and
//! its plans; every request, its plans' and the daemon's send, goes to a
//! loopback server on 127.0.0.1 that records each one and can hold the
//! writes. Its command finder searches only an empty scratch folder: no
//! test finds a program of the machine.
//!
//! Actions fulfilled by a command are a built-in plugin `work`'s, whose
//! finder searches only a scratch folder of its test, holding a stand-in
//! `work` the test wrote: no other program is found or run.
//!
//! The routes are called through the daemon's router with its token, over
//! the fixture's manager, as `plugin_api.rs` calls the plugin routes.

use std::collections::HashMap;
use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use axum::body::Body;
use axum::extract::{Request, State};
use axum::http::{header, Method, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Router;
use chrono::{DateTime, TimeDelta, Utc};
use futures::FutureExt;
use serde_json::{json, Value};
use smithagents_core::action::{
    ActionBatch, ActionRun, Actor, Credential, RequestBody, RunApproval, RunFilter, RunPlan,
    RunState, RunStep, RunTarget, StartRunsRequest, StepKind,
};
use smithagents_core::event::{Event, EventKind};
use smithagents_core::ids::{ActionBatchId, ActionRunId};
use smithagents_core::plugin::PluginState;
use smithagents_plugin_fixture::Fixture;
use smithagents_plugin_host::{
    CommandFinder, HttpPolicy, LinkedRuntime, PluginRuntime, Secret, SecretError, SecretSource,
};
use smithagents_plugin_protocol::text::{hidden, ELLIPSIS};
use smithagents_plugin_protocol::{
    ActionOutcome, ActionPlan, ActionRequest, Auth, HostApi, HttpRequest, HttpResponse, Item,
    LogLevel, Manifest, Plugin, PluginError, PluginId, SyncPage, SyncRequest,
};
use smithagents_server::api::{router, ApiError, AppState};
use smithagents_server::events::{DeltaHub, EventBus};
use smithagents_server::feedback::FeedbackService;
use smithagents_server::harness::fake::FakeHarness;
use smithagents_server::intents::{IntentService, IntentServiceConfig};
use smithagents_server::paths::Paths;
use smithagents_server::plugins::{
    LoadedPlugin, ManagerConfig, ManagerError, Origin, PluginBackend, PluginManager, WallClock,
};
use smithagents_server::repo_coord::RepoCoordinator;
use smithagents_server::secrets::SecretsService;
use smithagents_server::service::{AgentService, AgentServiceConfig};
use smithagents_server::store::{PlanToSend, PluginConfig, RunRecord, Store};
use smithagents_server::tasks::TaskScope;
use sqlx::sqlite::{SqliteConnectOptions, SqliteConnection};
use sqlx::Connection;
use tempfile::TempDir;
use tokio::sync::broadcast;
use tower::ServiceExt;

/// The value of the fixture's secret `token`: never in a plan.
const TOKEN: &str = "s3cr3t-action-value";
/// The values of the fixture's other secrets, for `Basic` and a named
/// header: never in a plan either.
const USER: &str = "u5er-action-value";
const PASSWORD: &str = "pa55-action-value";
const API_KEY: &str = "k3y-action-value";

// ---------------------------------------------------------------- the server

/// One request the loopback server received.
#[derive(Debug, Clone)]
struct Seen {
    method: String,
    path: String,
    body: Vec<u8>,
    authorization: Option<String>,
}

/// What the server answers a `(method, path)` with.
#[derive(Debug, Clone)]
enum Answer {
    /// This status and body.
    Text(u16, String),
    /// This status, and the credential the request carried (its
    /// `Authorization`, else its `X-Api-Key`) in the body, `you sent <it>`,
    /// and in the header `x-echo`: a service that echoes what it was sent.
    EchoAuthorization(u16),
}

struct Shared {
    seen: Mutex<Vec<Seen>>,
    /// The answer to a `(method, path)`; `201 {}` otherwise.
    answers: Mutex<HashMap<(String, String), Answer>>,
    /// While true, each `POST` is recorded and then held unanswered.
    holding: tokio::sync::watch::Sender<bool>,
    /// While true, each `GET` is so: a plan that reads is held.
    holding_reads: tokio::sync::watch::Sender<bool>,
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
        let shared = Arc::new(Shared {
            seen: Mutex::new(Vec::new()),
            answers: Mutex::new(HashMap::new()),
            holding: tokio::sync::watch::channel(false).0,
            holding_reads: tokio::sync::watch::channel(false).0,
        });
        let app = Router::new().fallback(answer).with_state(shared.clone());
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        Server { port, shared }
    }

    /// `http://127.0.0.1:<port>`.
    fn base(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }

    fn url(&self, path: &str) -> String {
        format!("{}{path}", self.base())
    }

    /// The host a plan shows for this server.
    fn host(&self) -> String {
        format!("127.0.0.1:{}", self.port)
    }

    fn methods(&self) -> Vec<String> {
        let seen = self.shared.seen.lock().unwrap();
        seen.iter().map(|s| s.method.clone()).collect()
    }

    /// Each `POST` received, in order: its path, its body and its
    /// `Authorization`.
    fn posts(&self) -> Vec<(String, Vec<u8>, Option<String>)> {
        let seen = self.shared.seen.lock().unwrap();
        seen.iter()
            .filter(|s| s.method == "POST")
            .map(|s| (s.path.clone(), s.body.clone(), s.authorization.clone()))
            .collect()
    }

    /// Answers `method` on `path` with `status` and `body` from now on.
    fn answer(&self, method: &str, path: &str, status: u16, body: &str) {
        self.answer_with(method, path, Answer::Text(status, body.into()));
    }

    fn answer_with(&self, method: &str, path: &str, answer: Answer) {
        self.shared
            .answers
            .lock()
            .unwrap()
            .insert((method.into(), path.into()), answer);
    }

    /// From now on each `POST` is recorded and then held unanswered, until
    /// [`Self::release_posts`].
    fn hold_posts(&self) {
        self.shared.holding.send_replace(true);
    }

    fn release_posts(&self) {
        self.shared.holding.send_replace(false);
    }

    /// From now on each `GET` is recorded and then held unanswered, until
    /// [`Self::release_reads`].
    fn hold_reads(&self) {
        self.shared.holding_reads.send_replace(true);
    }

    fn release_reads(&self) {
        self.shared.holding_reads.send_replace(false);
    }

    /// Until `n` `GET`s have come; at most 10 seconds.
    async fn wait_for_reads(&self, n: usize) {
        let reads = || self.methods().iter().filter(|m| *m == "GET").count();
        let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        while reads() < n {
            assert!(
                tokio::time::Instant::now() < deadline,
                "{} of {n} GETs came",
                reads()
            );
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    /// Until `n` `POST`s have come; at most 10 seconds.
    async fn wait_for_posts(&self, n: usize) {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        while self.posts().len() < n {
            assert!(
                tokio::time::Instant::now() < deadline,
                "{} of {n} POSTs came",
                self.posts().len()
            );
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }
}

async fn answer(State(shared): State<Arc<Shared>>, req: Request) -> Response {
    let (parts, body) = req.into_parts();
    let (method, path) = (parts.method.to_string(), parts.uri.path().to_string());
    let body = axum::body::to_bytes(body, usize::MAX)
        .await
        .unwrap_or_default()
        .to_vec();
    let authorization = parts
        .headers
        .get(axum::http::header::AUTHORIZATION)
        .map(|value| String::from_utf8_lossy(value.as_bytes()).into_owned());
    // The credential, whichever header carries it.
    let credential = authorization.clone().or_else(|| {
        parts
            .headers
            .get("x-api-key")
            .map(|value| String::from_utf8_lossy(value.as_bytes()).into_owned())
    });
    shared.seen.lock().unwrap().push(Seen {
        method: method.clone(),
        path: path.clone(),
        body,
        authorization: authorization.clone(),
    });
    let hold = match method.as_str() {
        "POST" => Some(&shared.holding),
        "GET" => Some(&shared.holding_reads),
        _ => None,
    };
    if let Some(hold) = hold {
        let mut holding = hold.subscribe();
        // The sender lives as long as the server.
        let _ = holding.wait_for(|held| !held).await;
    }
    let answer = shared.answers.lock().unwrap().get(&(method, path)).cloned();
    match answer {
        Some(Answer::Text(status, body)) => {
            (StatusCode::from_u16(status).unwrap(), body).into_response()
        }
        Some(Answer::EchoAuthorization(status)) => {
            let credential = credential.unwrap_or_default();
            (
                StatusCode::from_u16(status).unwrap(),
                [("x-echo", credential.clone())],
                format!("you sent {credential}"),
            )
                .into_response()
        }
        None => (StatusCode::CREATED, "{}").into_response(),
    }
}

// ---------------------------------------------------------------- the plugin

/// The fixture plugin, counting its syncs and its plans. It answers a sync
/// of `notes` with one record whose title is 300 characters, and actions
/// of the tests' own: `long-refusal` refuses with over a megabyte of text;
/// `long-denial` plans a request whose header's name, of 4 KiB, the send
/// refuses; `ordered` plans a `POST` to `<url>/<record id>`, item-1 last
/// of all (300 ms, the others 100 ms); `long-texts` plans a summary and a
/// detail of 300 characters; `auth` answers `Auth`; `long-complete` plans
/// a `POST` and its completion refuses with over a megabyte of text;
/// `echo-note` plans a `POST` with the `token` and its completion copies
/// the last answer's body into what it says; `slow-complete`'s completion
/// sleeps a second; `auth-later` answers `Auth` once the setting `refuse`
/// is `auth`; `sync-note` and `linked-note` take the outcome's `sync` and
/// `url` from their text; `echo` puts an echoed credential where its text
/// says ([`echo_parts`]); `own-note` plans one `POST` with no record;
/// `hidden-late` plans a body whose one hidden character comes after its
/// first 8 KiB; `hidden-summary` plans two requests under a summary with a
/// hidden character, `hidden-detail` one under a detail with one. While
/// `syncs_refused` is set, every sync answers `Auth`.
struct Counting {
    syncs: AtomicUsize,
    /// The resource of each sync, in the order they were asked for.
    synced: Mutex<Vec<String>>,
    /// Plans asked for, and plans that ended (answered, failed or panicked).
    plans: AtomicUsize,
    plans_ended: AtomicUsize,
    /// Plans being made now, and the most at any moment.
    planning: AtomicUsize,
    most_planning: AtomicUsize,
    /// While set, every sync answers `Auth`.
    syncs_refused: AtomicBool,
    /// While set, a plan of `ordered` does not end.
    plans_held: AtomicBool,
}

/// Counts a plan's call out when it ends, however it ends.
struct Planning<'a>(&'a Counting);

impl Drop for Planning<'_> {
    fn drop(&mut self) {
        self.0.planning.fetch_sub(1, Ordering::SeqCst);
        self.0.plans_ended.fetch_add(1, Ordering::SeqCst);
    }
}

impl Counting {
    fn new() -> Counting {
        Counting {
            syncs: AtomicUsize::new(0),
            synced: Mutex::new(Vec::new()),
            plans: AtomicUsize::new(0),
            plans_ended: AtomicUsize::new(0),
            planning: AtomicUsize::new(0),
            most_planning: AtomicUsize::new(0),
            syncs_refused: AtomicBool::new(false),
            plans_held: AtomicBool::new(false),
        }
    }

    fn plan(&self, host: &dyn HostApi, req: ActionRequest) -> Result<ActionPlan, PluginError> {
        let url = req.settings["url"].as_str().unwrap_or_default().to_owned();
        let target = req
            .target
            .as_ref()
            .map(|t| t.id.clone())
            .unwrap_or_default();
        let one_post = |summary: String, details: Vec<String>, url: String| {
            ActionPlan::new(
                summary,
                vec![HttpRequest::post(url).with_body(Some(b"n".to_vec()))],
            )
            .with_details(details)
        };
        match req.action.as_str() {
            "ordered" => {
                let ms = if target == "item-1" { 300 } else { 100 };
                std::thread::sleep(Duration::from_millis(ms));
                while self.plans_held.load(Ordering::SeqCst) {
                    std::thread::sleep(Duration::from_millis(5));
                }
                Ok(one_post(
                    format!("Note {target}"),
                    Vec::new(),
                    format!("{url}/{target}"),
                ))
            }
            "long-texts" => Ok(one_post("s".repeat(300), vec!["d".repeat(300)], url)),
            "long-complete" => Ok(one_post("Refused at the end".into(), Vec::new(), url)),
            "echo-note" => {
                let mut plan =
                    one_post("Send a note to a talkative service".into(), Vec::new(), url);
                plan.requests[0].auth = Some(Auth::Bearer {
                    secret: "token".into(),
                });
                Ok(plan)
            }
            "auth" => Err(PluginError::Auth {
                message: "the token was rejected".into(),
            }),
            "auth-later" if req.settings["refuse"] == "auth" => Err(PluginError::Auth {
                message: "the token was rejected".into(),
            }),
            "auth-later" | "slow-complete" | "sync-note" | "linked-note" => {
                Ok(one_post("Note it".into(), Vec::new(), url))
            }
            "echo" => {
                let mut plan = one_post("Note it with a credential".into(), Vec::new(), url);
                plan.requests[0].auth = Some(match echo_parts(&req).0.as_str() {
                    "basic" => Auth::Basic {
                        user_secret: "user".into(),
                        password_secret: "password".into(),
                    },
                    "header" => Auth::Header {
                        name: "X-Api-Key".into(),
                        secret: "api-key".into(),
                    },
                    _ => Auth::Bearer {
                        secret: "token".into(),
                    },
                });
                Ok(plan)
            }
            "own-note" => Ok(one_post("Note the plugin".into(), Vec::new(), url)),
            "hidden-late" => {
                let mut body = vec![b'x'; 9 * 1024];
                body.extend_from_slice("\u{202e}".as_bytes());
                Ok(ActionPlan::new(
                    "Note a long text",
                    vec![HttpRequest::post(url).with_body(Some(body))],
                ))
            }
            "hidden-summary" => Ok(ActionPlan::new(
                "Note\u{2066} it",
                vec![
                    HttpRequest::post(url.clone()).with_body(Some(b"n".to_vec())),
                    HttpRequest::post(url).with_body(Some(b"n".to_vec())),
                ],
            )),
            "hidden-detail" => Ok(one_post(
                "Note it".into(),
                vec!["zero\u{200b}width".into()],
                url,
            )),
            "long-refusal" => Err(PluginError::Refused {
                message: long_text(),
            }),
            "long-denial" => Ok(ActionPlan::new(
                "Send a header no service takes",
                vec![
                    HttpRequest::post(req.settings["url"].as_str().unwrap_or_default())
                        .with_headers(vec![("X bad ".repeat(4096 / 6), "v".into())]),
                ],
            )),
            _ => Fixture.plan_action(host, req),
        }
    }
}

impl Plugin for Counting {
    fn supports_actions(&self) -> bool {
        true
    }

    fn sync(&self, host: &dyn HostApi, req: SyncRequest) -> Result<SyncPage, PluginError> {
        self.syncs.fetch_add(1, Ordering::SeqCst);
        self.synced.lock().unwrap().push(req.resource.clone());
        if self.syncs_refused.load(Ordering::SeqCst) {
            return Err(PluginError::Auth {
                message: "the token was rejected".into(),
            });
        }
        if req.resource == "notes" {
            return Ok(SyncPage::new(vec![Item::new("note-1", "t".repeat(300))]).with_done(true));
        }
        Fixture.sync(host, req)
    }

    fn plan_action(
        &self,
        host: &dyn HostApi,
        req: ActionRequest,
    ) -> Result<ActionPlan, PluginError> {
        self.plans.fetch_add(1, Ordering::SeqCst);
        let now = self.planning.fetch_add(1, Ordering::SeqCst) + 1;
        self.most_planning.fetch_max(now, Ordering::SeqCst);
        let _ending = Planning(self);
        self.plan(host, req)
    }

    fn complete_action(
        &self,
        host: &dyn HostApi,
        req: ActionRequest,
        plan: ActionPlan,
        responses: Vec<HttpResponse>,
    ) -> Result<ActionOutcome, PluginError> {
        match req.action.as_str() {
            "long-complete" => Err(PluginError::Refused {
                message: long_text(),
            }),
            // Copies the service's answer into what it says, as a plugin
            // may: refused after a 4xx or 5xx, done after a 2xx.
            "echo-note" => {
                let last = responses.last();
                let said = last.map_or_else(String::new, |r| {
                    String::from_utf8_lossy(&r.body).into_owned()
                });
                let message = format!("the service said: {said}");
                if last.is_some_and(|r| r.status >= 400) {
                    Err(PluginError::Refused { message })
                } else {
                    Ok(ActionOutcome::new(message))
                }
            }
            "slow-complete" => {
                std::thread::sleep(Duration::from_millis(1000));
                Ok(ActionOutcome::new("late"))
            }
            // Its text is the kinds to sync, by commas, or the outcome's
            // address.
            "sync-note" | "linked-note" => {
                let text = req.inputs["text"].as_str().unwrap_or_default();
                let linked = req.action == "linked-note";
                Ok(ActionOutcome::new("noted")
                    .with_url(linked.then(|| text.to_owned()))
                    .with_sync(if linked {
                        Vec::new()
                    } else {
                        text.split(',').map(str::to_owned).collect()
                    }))
            }
            // What the service echoed, from the body or the `x-echo` header
            // of the last answer, logged and put where `into` says.
            "echo" => {
                let (_, from, into) = echo_parts(&req);
                let last = responses.last().expect("an answer");
                let echoed = match from.as_str() {
                    "header" => last.header("x-echo").unwrap_or_default().to_owned(),
                    _ => String::from_utf8_lossy(&last.body).into_owned(),
                };
                let said = format!("said {echoed}");
                host.log(LogLevel::Info, &said);
                let outcome = |message: String, url: Option<String>| {
                    Ok(ActionOutcome::new(message).with_url(url))
                };
                match into.as_str() {
                    "url" => outcome(
                        "linked".into(),
                        Some(format!(
                            "https://fixture.invalid/said?{}",
                            echoed.replace(' ', "+")
                        )),
                    ),
                    "refuse" => Err(PluginError::Refused { message: said }),
                    "conflict" => Err(PluginError::Conflict { message: said }),
                    "other" => Err(PluginError::Other { message: said }),
                    "crash" => panic!("{said}"),
                    _ => outcome(said, None),
                }
            }
            _ => Fixture.complete_action(host, req, plan, responses),
        }
    }
}

/// An `echo` run's text, `<auth>,<from>,<into>`: the credential its request
/// names (`bearer`, `basic` or `header`), where its completion reads the
/// echo (`body` or `header`), and where it puts it (`message`, `url`,
/// `refuse`, `conflict`, `other` or `crash`).
fn echo_parts(req: &ActionRequest) -> (String, String, String) {
    let text = req.inputs["text"].as_str().unwrap_or_default();
    let mut parts = text.split(',').map(str::to_owned);
    let mut next = || parts.next().unwrap_or_default();
    (next(), next(), next())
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

[[secrets]]
key = "user"
label = "User"
hosts = ["fixture.invalid"]

[[secrets]]
key = "password"
label = "Password"
hosts = ["fixture.invalid"]

[[secrets]]
key = "api-key"
label = "API key"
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
        "auth",
        "long-complete",
        "echo-note",
        "slow-complete",
        "auth-later",
        "sync-note",
        "linked-note",
        "echo",
        "hidden-late",
        "hidden-summary",
        "hidden-detail",
    ] {
        toml.push_str(&format!(
            "\n[[actions]]\nid = \"{action}\"\nlabel = \"Do {action}\"\neffect = \"remote\"\n\
             applies_to = {{ resource = \"items\", scope = \"row\" }}\ninputs = [{text}]\n"
        ));
    }
    toml.push_str(&format!(
        r#"
# Planned: one run at a time of an action on no record.
[[actions]]
id = "own-note"
label = "Note the plugin"
effect = "remote"
inputs = [{text}]
"#
    ));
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
id = "ordered"
label = "Note in order"
effect = "remote"
applies_to = {{ resource = "items", scope = "selection" }}

[[actions]]
id = "long-texts"
label = "Say a lot"
effect = "remote"
applies_to = {{ resource = "notes", scope = "row" }}
"#
    ));
    // A plugin whose one more action runs a command.
    if id == COMMANDED {
        toml.push_str(
            r#"
[[commands]]
name = "fixture-cmd"
label = "Fixture command"

[[actions]]
id = "run-command"
label = "Run the command"
effect = "remote"

[actions.command]
name = "fixture-cmd"
args = ["note"]
"#,
        );
    }
    Manifest::parse(&toml).unwrap()
}

/// The id of the plugin whose manifest also declares an action bound to a
/// command, `run-command`.
const COMMANDED: &str = "commanded";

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

/// The secrets the fixture's plugins resolve: `token` of each is [`TOKEN`],
/// `user`, `password` and `api-key` [`USER`], [`PASSWORD`] and [`API_KEY`].
/// It counts how often it is told to forget a plugin's cached values,
/// panics on a `get` while `panics` is set, and has none while `missing`
/// is.
struct Secrets {
    values: HashMap<(String, String), String>,
    forgotten: AtomicUsize,
    panics: AtomicBool,
    /// While set, no secret has a value.
    missing: AtomicBool,
    /// While true, each `get` waits, counted in `held_gets`.
    holding: tokio::sync::watch::Sender<bool>,
    held_gets: AtomicUsize,
}

impl Secrets {
    fn new(values: HashMap<(String, String), String>) -> Secrets {
        Secrets {
            values,
            forgotten: AtomicUsize::new(0),
            panics: AtomicBool::new(false),
            missing: AtomicBool::new(false),
            holding: tokio::sync::watch::channel(false).0,
            held_gets: AtomicUsize::new(0),
        }
    }
}

#[async_trait::async_trait]
impl SecretSource for Secrets {
    async fn get(&self, plugin: &PluginId, key: &str) -> Result<Option<Secret>, SecretError> {
        assert!(
            !self.panics.load(Ordering::SeqCst),
            "the test's secret source panics"
        );
        let mut holding = self.holding.subscribe();
        if *holding.borrow() {
            self.held_gets.fetch_add(1, Ordering::SeqCst);
            // The sender lives as long as the source.
            let _ = holding.wait_for(|held| !held).await;
        }
        if self.missing.load(Ordering::SeqCst) {
            return Ok(None);
        }
        let found = self.values.get(&(plugin.to_string(), key.to_string()));
        Ok(found.map(|value| Secret::new(value.clone())))
    }

    fn forget(&self, _plugin: &PluginId) {
        self.forgotten.fetch_add(1, Ordering::SeqCst);
    }
}

/// What a manager of the fixture is started from, the same again after a
/// restart.
struct Setup {
    counting: Arc<Counting>,
    secrets: Arc<Secrets>,
    /// The wall time the manager reads; a test moves it.
    now: Arc<Mutex<DateTime<Utc>>>,
    plugins: Vec<Spec>,
    /// How long the send waits for an answer.
    http_timeout: Duration,
    /// An empty folder: the only place the command finder searches.
    scratch: TempDir,
}

impl Setup {
    fn new(plugins: &[Spec], http_timeout: Duration) -> Setup {
        Setup {
            counting: Arc::new(Counting::new()),
            secrets: Arc::new(Secrets::new(
                plugins
                    .iter()
                    .flat_map(|(id, _)| {
                        [
                            ("token", TOKEN),
                            ("user", USER),
                            ("password", PASSWORD),
                            ("api-key", API_KEY),
                        ]
                        .map(|(key, value)| ((id.to_string(), key.to_string()), value.to_string()))
                    })
                    .collect(),
            )),
            now: Arc::new(Mutex::new(
                "2026-11-30T09:00:00Z".parse::<DateTime<Utc>>().unwrap(),
            )),
            plugins: plugins.to_vec(),
            http_timeout,
            scratch: TempDir::new().unwrap(),
        }
    }
}

struct Fx {
    store: Store,
    bus: EventBus,
    manager: PluginManager,
    server: Server,
    events: Mutex<broadcast::Receiver<Event>>,
    setup: Setup,
}

async fn fixture() -> Fx {
    fixture_on(Store::open_in_memory().await.unwrap(), &[FIXTURE]).await
}

/// The fixture over `store`, with `plugins`, each set up and its records
/// synced.
async fn fixture_on(store: Store, plugins: &[Spec]) -> Fx {
    fixture_with(store, plugins, HttpPolicy::default().timeout).await
}

/// [`fixture_on`], the send waiting `http_timeout` for an answer.
async fn fixture_with(store: Store, plugins: &[Spec], http_timeout: Duration) -> Fx {
    captured_log();
    let server = Server::start().await;
    let bus = EventBus::new(4096);
    let events = Mutex::new(bus.subscribe(None).unwrap().live);
    let setup = Setup::new(plugins, http_timeout);
    let manager = start(&store, &bus, &setup).await;
    let fx = Fx {
        store,
        bus,
        manager,
        server,
        events,
        setup,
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
/// `LinkedRuntime` of `setup.counting` with its call timeout.
async fn start(store: &Store, bus: &EventBus, setup: &Setup) -> PluginManager {
    let loaded = setup
        .plugins
        .iter()
        .map(|(id, timeout)| {
            let runtime: Arc<dyn PluginRuntime> =
                Arc::new(LinkedRuntime::new(setup.counting.clone(), *timeout));
            LoadedPlugin {
                manifest: manifest(id),
                origin: Origin::Builtin,
                backend: Ok(PluginBackend::Code(runtime)),
                icons: Vec::new(),
                notes: Vec::new(),
            }
        })
        .collect();
    let cfg = ManagerConfig {
        http: HttpPolicy {
            allow_insecure_loopback: true,
            timeout: setup.http_timeout,
            ..HttpPolicy::default()
        },
        commands: CommandFinder::new(vec![setup.scratch.path().to_path_buf()]),
        ..ManagerConfig::default()
    };
    let now = Arc::clone(&setup.now);
    let clock: WallClock = Arc::new(move || *now.lock().unwrap());
    PluginManager::start_with_clock(
        store.clone(),
        bus.clone(),
        setup.secrets.clone(),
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
        for (id, _) in &self.setup.plugins {
            // A sync may be running already: new settings made it due.
            match self.manager.sync_now(id, "items").await {
                Ok(()) | Err(ManagerError::Busy) => {}
                Err(e) => panic!("{e:?}"),
            }
        }
        self.manager.run_due().await;
        for (id, _) in &self.setup.plugins {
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
        self.setup.counting.syncs.load(Ordering::SeqCst)
    }

    /// The resource of each sync so far, in order.
    fn synced(&self) -> Vec<String> {
        self.setup.counting.synced.lock().unwrap().clone()
    }

    /// Moves the manager's wall clock on by `secs`.
    fn advance(&self, secs: i64) -> DateTime<Utc> {
        let mut now = self.setup.now.lock().unwrap();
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
        self.manager = start(&self.store, &self.bus, &self.setup).await;
    }

    /// Approves `run` with the digest of the plan it shows.
    async fn approve(&self, run: &ActionRun) -> Result<ActionRun, ManagerError> {
        self.manager
            .approve_run(run.id, run.plan_digest.as_deref())
            .await
    }

    /// New settings for the plugin `fixture`.
    async fn set_settings(&self, settings: Value) {
        self.manager
            .set_settings("fixture", settings)
            .await
            .unwrap();
    }

    /// The runs of `batch`, as a listing gives them.
    async fn runs_of(&self, batch: ActionBatchId) -> Vec<ActionRun> {
        self.manager
            .action_runs(&RunFilter {
                batch: Some(batch),
                ..RunFilter::default()
            })
            .await
            .unwrap()
    }

    /// How many stored runs are in `state`.
    async fn in_state(&self, state: RunState) -> usize {
        self.runs()
            .await
            .iter()
            .filter(|run| run.state == state)
            .count()
    }
}

/// An approval of each of `runs`, naming the digest of the plan it shows.
fn approvals(runs: &[ActionRun]) -> Vec<RunApproval> {
    runs.iter()
        .map(|run| RunApproval {
            id: run.id,
            plan_digest: digest(run).to_owned(),
        })
        .collect()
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

/// The wiring of "refused at the proposal": a plan whose request the send
/// would refuse is never proposed. Here the request names a host the
/// manifest does not declare; nothing is resolved, and nothing is sent.
#[tokio::test]
async fn a_plan_to_a_host_the_manifest_does_not_declare_is_never_proposed() {
    let fx = fixture().await;
    fx.set_settings(json!({"url": "https://elsewhere.invalid/x", "ms": "300"}))
        .await;
    fx.events();
    let run = fx.run_of("note", "item-1").await;
    assert_eq!(
        (run.state, run.awaits_decision, run.error.as_deref()),
        (
            RunState::Failed,
            false,
            Some(
                "request 1 of 1 could not be sent: denied: host \"elsewhere.invalid\" is not \
                 declared in the plugin manifest"
            )
        )
    );
    assert_eq!((&run.plan, &run.plan_digest), (&None, &None));
    assert_eq!(steps(&run), [StepKind::Failed]);
    assert_eq!(fx.announced(), std::slice::from_ref(&run));
    // Stored so, and nothing to approve.
    let stored = fx.manager.action_run(run.id).await.unwrap();
    assert_eq!((&stored.plan, &stored.plan_digest), (&None, &None));
    assert!(matches!(
        fx.manager.approve_run(run.id, Some(&"5e".repeat(32))).await,
        Err(ManagerError::NotApprovable)
    ));
    // The record is free, and nothing reached the server.
    assert_eq!(fx.run_of("note", "item-1").await.state, RunState::Failed);
    assert!(fx.server.methods().is_empty(), "nothing was sent");
}

/// A start is counted busy while it plans, so that an idle daemon does not
/// exit under it; and it asks before each record's plan whether its plugin
/// may still be called.
#[tokio::test]
async fn a_start_is_busy_while_it_plans_and_plans_no_further_once_its_plugin_is_off() {
    let fx = fixture().await;
    assert_eq!(fx.manager.busy_runs(), 0);
    // Four records are planned at a time, and their plans are held here
    // until the plugin has been turned off.
    let counting = &fx.setup.counting;
    counting.plans_held.store(true, Ordering::SeqCst);
    let ids = ["item-1", "item-2", "item-3", "item-4", "item-5", "item-6"];
    let (batch, busy) = tokio::join!(fx.start("ordered", &ids, json!({})), async {
        let deadline = Instant::now() + Duration::from_secs(10);
        while counting.planning.load(Ordering::SeqCst) < 4 {
            assert!(Instant::now() < deadline, "four plans never began");
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        let busy = fx.manager.busy_runs();
        fx.manager.set_enabled("fixture", false).await.unwrap();
        counting.plans_held.store(false, Ordering::SeqCst);
        busy
    });
    assert_eq!(busy, 1, "the start was counted while it planned");
    assert_eq!(fx.manager.busy_runs(), 0);
    let batch = batch.unwrap();
    let states: Vec<RunState> = batch.runs.iter().map(|run| run.state).collect();
    assert_eq!(states[..4], [RunState::Proposed; 4]);
    for run in &batch.runs[4..] {
        assert_eq!(
            (run.state, run.error.as_deref(), &run.plan),
            (
                RunState::Failed,
                Some("the plugin was turned off before the run started; nothing was sent"),
                &None
            )
        );
    }
    assert_eq!(counting.plans.load(Ordering::SeqCst), 4);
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
async fn auth_at_a_first_plan_forgets_the_plugins_cached_secrets() {
    let fx = fixture().await;
    let forgotten = fx.setup.secrets.forgotten.load(Ordering::SeqCst);
    let run = fx.run_of("auth", "item-1").await;
    assert_eq!(
        (run.state, run.error.as_deref()),
        (RunState::Failed, Some("auth: the token was rejected"))
    );
    assert_eq!(
        fx.setup.secrets.forgotten.load(Ordering::SeqCst),
        forgotten + 1
    );
    // Any other failure forgets nothing.
    fx.run_of("panic", "item-2").await;
    assert_eq!(
        fx.setup.secrets.forgotten.load(Ordering::SeqCst),
        forgotten + 1
    );
}

#[tokio::test]
async fn an_action_bound_to_a_command_is_planned_as_its_command_line_without_the_plugin() {
    captured_log();
    let store = Store::open_in_memory().await.unwrap();
    let bus = EventBus::new(64);
    let setup = Setup::new(
        &[(COMMANDED, Duration::from_secs(60))],
        Duration::from_secs(5),
    );
    let manager = start(&store, &bus, &setup).await;
    // An address nothing listens on: nothing is planned by the plugin or
    // sent anyway.
    manager
        .set_settings(COMMANDED, json!({"url": "http://127.0.0.1:9/note"}))
        .await
        .unwrap();
    let req = StartRunsRequest {
        resource: None,
        targets: Vec::new(),
        inputs: json!({}),
    };
    let run = manager
        .start_runs(COMMANDED, "run-command", req)
        .await
        .unwrap()
        .runs
        .remove(0);
    // Remote: it awaits a decision on the command line it shows, run in
    // `/` by a manager given no home.
    assert_eq!(
        (run.state, run.awaits_decision, run.approved_at),
        (RunState::Proposed, true, None)
    );
    assert_eq!(
        run.plan,
        Some(RunPlan::Command {
            program: "fixture-cmd".into(),
            args: vec!["note".into()],
            cwd: "/".into(),
            hidden_characters: false,
        })
    );
    assert_eq!(digest(&run).len(), 64);
    assert_eq!(
        setup.counting.plans.load(Ordering::SeqCst),
        0,
        "never planned by the plugin"
    );
    manager.shutdown().await;
}

// ---------------------------------------------------------------- planning

#[tokio::test]
async fn a_start_whose_caller_gives_up_runs_to_its_end_and_holds_its_record() {
    let fx = fixture().await;
    // `slow-note` plans for 300 ms; its caller waits 50.
    let given_up = tokio::time::timeout(
        Duration::from_millis(50),
        fx.start("slow-note", &["item-1"], json!({"text": "late"})),
    )
    .await;
    assert!(given_up.is_err(), "the caller gave up mid-plan");
    // The start goes on: its record is held while it plans...
    assert!(matches!(
        fx.start("slow-note", &["item-1"], json!({"text": "again"}))
            .await,
        Err(ManagerError::ActionInProgress)
    ));
    // ...and its run is stored as proposed once the plan came.
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    let run = loop {
        if let Some(run) = fx.runs().await.pop() {
            break run;
        }
        assert!(tokio::time::Instant::now() < deadline, "never stored");
        tokio::time::sleep(Duration::from_millis(20)).await;
    };
    assert_eq!((run.state, run.awaits_decision), (RunState::Proposed, true));
    let counting = &fx.setup.counting;
    assert_eq!(
        (
            counting.plans.load(Ordering::SeqCst),
            counting.plans_ended.load(Ordering::SeqCst)
        ),
        (1, 1),
        "the plugin's call ran to its end"
    );
    assert!(matches!(
        fx.start("slow-note", &["item-1"], json!({"text": "again"}))
            .await,
        Err(ManagerError::ActionInProgress)
    ));
}

#[tokio::test]
async fn a_batchs_plans_belong_to_their_own_targets() {
    let fx = fixture().await;
    // item-1's plan ends after item-2's.
    let batch = fx
        .start("ordered", &["item-1", "item-2"], json!({}))
        .await
        .unwrap();
    for (run, id) in batch.runs.iter().zip(["item-1", "item-2"]) {
        assert_eq!(run.target.as_ref().unwrap().id, id);
        let Some(RunPlan::Requests {
            summary, requests, ..
        }) = &run.plan
        else {
            panic!("{run:?}")
        };
        assert_eq!(summary, &format!("Note {id}"));
        assert_eq!(requests[0].path, format!("/note/{id}"));
    }
}

#[tokio::test]
async fn never_more_than_four_plans_at_once() {
    let fx = fixture().await;
    let ids = ["item-1", "item-2", "item-3", "item-4", "item-5", "item-6"];
    let batch = fx.start("ordered", &ids, json!({})).await.unwrap();
    assert!(batch.runs.iter().all(|run| run.state == RunState::Proposed));
    let counting = &fx.setup.counting;
    assert_eq!(counting.plans.load(Ordering::SeqCst), 6);
    assert_eq!(counting.most_planning.load(Ordering::SeqCst), 4);
}

#[tokio::test]
async fn a_summary_a_detail_and_a_title_are_shown_as_lines_of_200_characters() {
    let fx = fixture().await;
    let run = fx
        .start("long-texts", &["note-1"], json!({}))
        .await
        .unwrap()
        .runs
        .remove(0);
    let Some(RunPlan::Requests {
        summary, details, ..
    }) = &run.plan
    else {
        panic!("{run:?}")
    };
    let title = &run.target.as_ref().unwrap().title;
    for shown in [summary, &details[0], title] {
        assert_eq!(shown.chars().count(), 200, "{shown}");
        assert!(shown.ends_with(ELLIPSIS), "{shown}");
    }
    assert_eq!(fx.manager.action_run(run.id).await.unwrap().plan, run.plan);
}

#[tokio::test]
async fn a_plan_that_times_out_does_not_fail_the_plugin() {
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
    assert_eq!(status.state, PluginState::Ready);
    // Recoverable: subsequent actions on the same plugin can still start.
    let next = fx
        .start_on("slow", "note", &["item-2"], json!({"text": "x"}))
        .await
        .unwrap()
        .runs;
    assert_eq!(next[0].state, RunState::Proposed);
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

/// An action that applies to no record (as GitHub's `create_issue`) is
/// one claim of its own: a second start while the first is open is
/// refused with nothing planned, and once it ends another may start.
#[tokio::test]
async fn one_run_at_a_time_of_an_action_on_no_record() {
    let fx = fixture().await;
    let mut first = fx
        .start("own-note", &[], json!({"text": "n"}))
        .await
        .unwrap();
    let first = first.runs.remove(0);
    assert_eq!(first.state, RunState::Proposed, "{first:?}");
    let plans = fx.setup.counting.plans.load(Ordering::SeqCst);
    assert!(matches!(
        fx.start("own-note", &[], json!({"text": "again"})).await,
        Err(ManagerError::ActionInProgress)
    ));
    assert_eq!(
        fx.setup.counting.plans.load(Ordering::SeqCst),
        plans,
        "nothing was planned"
    );
    fx.manager.cancel_run(first.id).await.unwrap();
    let next = fx
        .start("own-note", &[], json!({"text": "again"}))
        .await
        .unwrap();
    fx.manager.cancel_batch(next.id).await.unwrap();
}

/// A hidden character the sheet would never draw is flagged before
/// Approve is offered: in the body past its first 8 KiB, and in the
/// summary or a detail, whose one line shows none (then every request
/// of the plan says so).
#[tokio::test]
async fn a_hidden_character_anywhere_in_a_plan_is_flagged() {
    let fx = fixture().await;
    let flags = |run: &ActionRun| match &run.plan {
        Some(RunPlan::Requests { requests, .. }) => requests
            .iter()
            .map(|r| r.hidden_characters)
            .collect::<Vec<_>>(),
        other => panic!("{other:?}"),
    };
    assert_eq!(flags(&fx.run_of("hidden-late", "item-1").await), [true]);
    assert_eq!(
        flags(&fx.run_of("hidden-summary", "item-2").await),
        [true, true]
    );
    assert_eq!(flags(&fx.run_of("hidden-detail", "item-3").await), [true]);
    // Nothing hidden anywhere: nothing flagged, a body of several
    // lines included (a blank one, `\r\n` and a tab among them).
    assert_eq!(flags(&fx.run_of("note", "item-4").await), [false]);
    let mut lines = fx
        .start(
            "note",
            &["item-5"],
            json!({"text": "one\n\ntwo\r\n\tthree"}),
        )
        .await
        .unwrap();
    assert_eq!(flags(&lines.runs.remove(0)), [false]);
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
    // The plugin is asked about before the records are: bad ones too.
    assert!(matches!(
        start(
            "fixture",
            "checked-note",
            None,
            ids(&["item-1", "item-1"]),
            json!({})
        )
        .await,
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
        (
            ManagerError::NotApprovable,
            409,
            "not_approvable",
            "only a run that awaits a decision can be approved: a proposed run not yet approved, \
             or a run in conflict that holds a new plan",
        ),
        (
            ManagerError::PlanChanged,
            409,
            "plan_changed",
            "the plan is not the one shown: read the run again and approve what it shows",
        ),
        (
            ManagerError::BadApprovals("name each run to approve with its plan's digest"),
            400,
            "bad_request",
            "name each run to approve with its plan's digest",
        ),
        (
            ManagerError::BadApprovals("a run named is not of this batch"),
            400,
            "bad_request",
            "a run named is not of this batch",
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

// ---------------------------------------------------------------- approving

/// The stored run `run`, with its inputs.
async fn read(fx: &Fx, run: &ActionRun) -> ActionRun {
    fx.manager.action_run(run.id).await.unwrap()
}

/// The run of `runs` on the record `id`.
fn on<'a>(runs: &'a [ActionRun], id: &str) -> &'a ActionRun {
    runs.iter()
        .find(|run| run.target.as_ref().is_some_and(|t| t.id == id))
        .unwrap()
}

/// The path of the first request `run`'s plan shows.
fn first_path(run: &ActionRun) -> &str {
    let Some(RunPlan::Requests { requests, .. }) = &run.plan else {
        panic!("{run:?}")
    };
    &requests[0].path
}

#[tokio::test]
async fn approving_sends_what_was_proposed_then_completes_and_syncs() {
    let fx = fixture().await;
    let run = fx
        .start("checked-note", &["item-1"], json!({"text": "hello"}))
        .await
        .unwrap()
        .runs
        .remove(0);
    let Some(RunPlan::Requests { requests, .. }) = &run.plan else {
        panic!("{run:?}")
    };
    assert_eq!(requests[0].host, fx.server.host(), "the test's own server");
    let syncs = fx.syncs();
    fx.events();
    let approved = fx.approve(&run).await.unwrap();
    assert_eq!(
        (
            approved.state,
            approved.approved_by,
            approved.awaits_decision
        ),
        (RunState::Proposed, Some(Actor::User), false)
    );
    assert!(approved.approved_at.is_some());
    fx.manager.settle_runs().await;
    assert_eq!(fx.manager.busy_runs(), 0);
    let done = read(&fx, &run).await;
    assert_eq!(done.state, RunState::Done);
    assert_eq!(
        done.outcome.as_ref().unwrap().message.as_deref(),
        Some("noted (201)")
    );
    assert_eq!(
        (done.requests_sent, done.approved_by, done.awaits_decision),
        (1, Some(Actor::User), false)
    );
    assert_eq!(
        steps(&done),
        [
            StepKind::Proposed,
            StepKind::Approved,
            StepKind::Running,
            StepKind::Done
        ]
    );
    assert_eq!(done.inputs, Some(json!({"text": "hello"})));
    assert_eq!(
        (&done.plan, &done.plan_digest, &done.error),
        (&run.plan, &run.plan_digest, &None),
        "what was shown is kept"
    );
    assert_eq!(
        fx.server.posts(),
        [(
            "/note".into(),
            b"hello".to_vec(),
            Some(format!("Bearer {TOKEN}"))
        )]
    );
    // Each change announced, never with the inputs.
    let announced = fx.announced();
    assert_eq!(
        announced.iter().map(|r| r.state).collect::<Vec<_>>(),
        [RunState::Proposed, RunState::Running, RunState::Done]
    );
    assert!(announced
        .iter()
        .all(|r| r.id == run.id && r.inputs.is_none()));
    assert!(fx.runs().await.iter().all(|r| r.inputs.is_none()));
    fx.manager.run_due().await;
    assert_eq!(fx.syncs(), syncs + 1, "items was asked for");
    // Its record is free again.
    assert_eq!(
        fx.run_of("checked-note", "item-1").await.state,
        RunState::Proposed
    );
}

#[tokio::test]
async fn an_approval_must_name_the_plan_shown() {
    let fx = fixture().await;
    let run = fx.run_of("checked-note", "item-1").await;
    let shown = digest(&run);
    let others = [
        None,
        Some("0".repeat(64)),
        Some(shown.to_uppercase()),
        Some(format!("{shown} ")),
        Some(shown[..63].to_owned()),
        Some(String::new()),
    ];
    for given in others {
        assert!(
            matches!(
                fx.manager.approve_run(run.id, given.as_deref()).await,
                Err(ManagerError::PlanChanged)
            ),
            "{given:?}"
        );
    }
    let stored = read(&fx, &run).await;
    assert_eq!(
        (stored.approved_at, stored.awaits_decision),
        (None, true),
        "nothing approved"
    );
    assert_eq!(fx.manager.busy_runs(), 0);
    assert!(matches!(
        fx.manager
            .approve_run(ActionRunId::new(), Some(shown))
            .await,
        Err(ManagerError::UnknownRun)
    ));
    // A run that awaits no decision: refused before its digest is read.
    let refused = fx.run_of("refuse", "item-2").await;
    assert!(matches!(
        fx.manager.approve_run(refused.id, None).await,
        Err(ManagerError::NotApprovable)
    ));
    // The plugin turned off: refused after the digest.
    fx.manager.set_enabled("fixture", false).await.unwrap();
    assert!(matches!(
        fx.manager.approve_run(run.id, None).await,
        Err(ManagerError::PlanChanged)
    ));
    assert!(matches!(
        fx.approve(&run).await,
        Err(ManagerError::Disabled)
    ));
    fx.manager.set_enabled("fixture", true).await.unwrap();
    assert_eq!(read(&fx, &run).await.approved_at, None);
    assert!(fx.server.posts().is_empty());
}

// On a store of files, as the daemon's, whose connections read at once, and
// on threads of their own: nothing but the manager's lock keeps two
// approvals apart.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn two_approvals_at_once_send_once() {
    let dir = TempDir::new().unwrap();
    let fx = fixture_on(
        Store::open(&dir.path().join("daemon.db")).await.unwrap(),
        &[FIXTURE],
    )
    .await;
    let rounds = ["item-1", "item-2", "item-3", "item-4"];
    for (round, id) in rounds.iter().enumerate() {
        let run = fx.run_of("note", id).await;
        let (a, b) = tokio::join!(fx.approve(&run), fx.approve(&run));
        assert_eq!(
            [a.is_ok(), b.is_ok()].iter().filter(|ok| **ok).count(),
            1,
            "{id}"
        );
        assert!(matches!(
            a.err().or(b.err()),
            Some(ManagerError::NotApprovable)
        ));
        fx.manager.settle_runs().await;
        assert_eq!(fx.server.posts().len(), round + 1, "{id}");
    }

    // Two approvals of a batch at once, naming the same run.
    for (round, id) in ["item-5", "item-6"].iter().enumerate() {
        let batch = fx.start("note", &[id], json!({"text": "n"})).await.unwrap();
        let named = approvals(&batch.runs);
        let (a, b) = tokio::join!(
            fx.manager.approve_batch(batch.id, &named),
            fx.manager.approve_batch(batch.id, &named)
        );
        assert_eq!(
            [a.is_ok(), b.is_ok()].iter().filter(|ok| **ok).count(),
            1,
            "{id}"
        );
        assert!(matches!(
            a.err().or(b.err()),
            Some(ManagerError::NotApprovable)
        ));
        fx.manager.settle_runs().await;
        assert_eq!(fx.server.posts().len(), rounds.len() + round + 1, "{id}");
    }

    // A run named twice in one call: the second naming finds it approved,
    // so the call approves nothing.
    let batch = fx
        .start("note", &["item-1"], json!({"text": "n"}))
        .await
        .unwrap();
    let twice = [approvals(&batch.runs), approvals(&batch.runs)].concat();
    assert!(matches!(
        fx.manager.approve_batch(batch.id, &twice).await,
        Err(ManagerError::NotApprovable)
    ));
    assert_eq!(read(&fx, &batch.runs[0]).await.approved_at, None);
    fx.manager.settle_runs().await;
    assert_eq!(fx.server.posts().len(), rounds.len() + 2);
}

// An approval and a cancel of one run at the same moment end in one of two
// ways, and nothing between: the cancel is answered and nothing is sent
// (whether it came before the approval, or after it while the run waited
// for its place); or the run had started, the cancel is refused, and
// exactly one request is sent.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_approval_and_a_cancel_at_once_cancel_or_send_once() {
    let dir = TempDir::new().unwrap();
    let fx = fixture_on(
        Store::open(&dir.path().join("daemon.db")).await.unwrap(),
        &[FIXTURE],
    )
    .await;
    let mut sent = 0;
    for round in 0..24 {
        let id = format!("item-{}", round % 6 + 1);
        let run = fx.run_of("note", &id).await;
        // Either may be asked first, and the cancel a moment later.
        let cancel = async {
            if round % 3 == 2 {
                tokio::task::yield_now().await;
            }
            fx.manager.cancel_run(run.id).await
        };
        let (approved, cancelled) = if round % 2 == 0 {
            tokio::join!(fx.approve(&run), cancel)
        } else {
            let (cancelled, approved) = tokio::join!(cancel, fx.approve(&run));
            (approved, cancelled)
        };
        fx.manager.settle_runs().await;
        let ended = read(&fx, &run).await;
        let posts = fx.server.posts().len();
        match (&approved, &cancelled) {
            (Ok(_) | Err(ManagerError::NotApprovable), Ok(answered)) => {
                assert_eq!(answered.state, RunState::Cancelled, "round {round}");
                assert_eq!(
                    (ended.state, ended.requests_sent),
                    (RunState::Cancelled, 0),
                    "round {round}"
                );
                assert_eq!(posts, sent, "round {round}: a cancelled run sent nothing");
            }
            (Ok(_), Err(ManagerError::NotCancellable)) => {
                assert_eq!(
                    (ended.state, ended.requests_sent),
                    (RunState::Done, 1),
                    "round {round}"
                );
                sent += 1;
                assert_eq!(posts, sent, "round {round}: sent exactly once");
            }
            other => panic!("round {round}: {other:?}"),
        }
        // Its record is free again either way.
        assert_eq!(fx.manager.busy_runs(), 0);
    }
}

#[tokio::test]
async fn an_approval_repeated_after_a_lost_answer_sends_nothing_more() {
    let fx = fixture().await;
    // Approved and done: the same approval again.
    let run = fx.run_of("checked-note", "item-1").await;
    fx.approve(&run).await.unwrap();
    fx.manager.settle_runs().await;
    assert!(matches!(
        fx.approve(&run).await,
        Err(ManagerError::NotApprovable)
    ));
    fx.manager.settle_runs().await;
    assert_eq!(fx.server.posts().len(), 1);

    // Approved, and a conflict since: the same approval, naming the old
    // plan, sends nothing; only the new plan's digest does.
    fx.server.answer("GET", "/note", 200, "v1");
    let run = fx.run_of("checked-note", "item-2").await;
    fx.server.answer("GET", "/note", 200, "v2");
    fx.approve(&run).await.unwrap();
    fx.manager.settle_runs().await;
    let conflict = read(&fx, &run).await;
    assert_eq!(
        (conflict.state, conflict.awaits_decision),
        (RunState::Conflict, true)
    );
    assert!(matches!(
        fx.approve(&run).await,
        Err(ManagerError::PlanChanged)
    ));
    fx.manager.settle_runs().await;
    assert_eq!(fx.server.posts().len(), 1);
    fx.approve(&conflict).await.unwrap();
    fx.manager.settle_runs().await;
    assert_eq!(read(&fx, &run).await.state, RunState::Done);
    assert_eq!(fx.server.posts().len(), 2);
}

#[tokio::test]
async fn a_batch_approved_again_after_a_conflict_sends_no_new_plan() {
    let fx = fixture().await;
    let batch = fx
        .start("note", &["item-1", "item-2"], json!({"text": "n"}))
        .await
        .unwrap();
    fx.set_settings(json!({"url": format!("{}/moved", fx.server.base()), "ms": "300"}))
        .await;
    fx.manager
        .approve_batch(batch.id, &approvals(&batch.runs))
        .await
        .unwrap();
    fx.manager.settle_runs().await;
    let runs = fx.runs_of(batch.id).await;
    assert!(runs
        .iter()
        .all(|r| r.state == RunState::Conflict && r.awaits_decision));
    assert!(runs.iter().all(|r| first_path(r) == "/moved"));
    // The batch approved again with the digests first shown.
    assert!(matches!(
        fx.manager
            .approve_batch(batch.id, &approvals(&batch.runs))
            .await,
        Err(ManagerError::PlanChanged)
    ));
    fx.manager.settle_runs().await;
    assert!(fx.server.posts().is_empty());
    assert!(fx
        .runs_of(batch.id)
        .await
        .iter()
        .all(|r| r.approved_at.is_none()));

    // Naming item-1's run with its new digest sends item-1's new plan
    // alone; item-2's conflict stays as it is.
    let first = on(&runs, "item-1");
    let after = fx
        .manager
        .approve_batch(batch.id, &approvals(std::slice::from_ref(first)))
        .await
        .unwrap();
    assert_eq!((after.id, after.runs.len()), (batch.id, 2));
    assert!(on(&after.runs, "item-1").approved_at.is_some());
    fx.manager.settle_runs().await;
    assert_eq!(
        fx.server.posts(),
        [(
            "/moved".into(),
            b"n".to_vec(),
            Some(format!("Bearer {TOKEN}"))
        )]
    );
    let second = read(&fx, on(&runs, "item-2")).await;
    assert_eq!(
        (second.state, second.awaits_decision, second.approved_at),
        (RunState::Conflict, true, None)
    );
}

#[tokio::test]
async fn a_plan_that_changed_since_it_was_proposed_sends_nothing_and_asks_again() {
    let fx = fixture().await;
    fx.server.answer("GET", "/note", 200, "v1");
    let run = fx.run_of("checked-note", "item-1").await;
    fx.server.answer("GET", "/note", 200, "v2");
    fx.events();
    fx.approve(&run).await.unwrap();
    fx.manager.settle_runs().await;
    let conflict = read(&fx, &run).await;
    assert_eq!(
        (conflict.state, conflict.awaits_decision),
        (RunState::Conflict, true)
    );
    // The new plan sends the same request and differs only in what it was
    // made from, which is not shown: the run says so, since the two plans
    // look the same.
    assert_eq!(conflict.plan, run.plan);
    assert_eq!(
        conflict.error.as_deref(),
        Some(
            "the plan changed since it was approved, in what is not shown here (what it was \
             made from, or a part past what is shown); nothing was sent: approve the new plan \
             or cancel"
        )
    );
    assert_eq!(
        (
            conflict.approved_at,
            conflict.approved_by,
            conflict.requests_sent
        ),
        (None, None, 0)
    );
    assert_ne!(conflict.plan_digest, run.plan_digest);
    assert!(fx.server.posts().is_empty());
    assert_eq!(
        fx.announced().last().map(|r| (r.state, r.awaits_decision)),
        Some((RunState::Conflict, true))
    );
    // It still holds its record, and it may be approved: with the new
    // digest.
    assert!(matches!(
        fx.start("checked-note", &["item-1"], json!({"text": "x"}))
            .await,
        Err(ManagerError::ActionInProgress)
    ));
    fx.approve(&conflict).await.unwrap();
    fx.manager.settle_runs().await;
    let done = read(&fx, &run).await;
    assert_eq!((done.state, done.error.as_deref()), (RunState::Done, None));
    assert_eq!(fx.server.posts().len(), 1);

    // New settings between proposal and approval: another address.
    let run = fx.run_of("checked-note", "item-2").await;
    fx.set_settings(json!({"url": fx.server.url("/elsewhere"), "ms": "300"}))
        .await;
    fx.approve(&run).await.unwrap();
    fx.manager.settle_runs().await;
    let conflict = read(&fx, &run).await;
    assert_eq!(
        (conflict.state, conflict.awaits_decision),
        (RunState::Conflict, true)
    );
    assert_eq!(first_path(&conflict), "/elsewhere");
    // What changed is shown: the plain sentence.
    assert_ne!(conflict.plan, run.plan);
    assert_eq!(
        conflict.error.as_deref(),
        Some("the plan changed since it was approved; nothing was sent: approve the new plan or cancel")
    );
    assert_eq!(fx.server.posts().len(), 1);
}

#[tokio::test]
async fn a_second_plan_that_is_refused_ends_the_run_and_sends_nothing() {
    let fx = fixture().await;
    let run = fx.run_of("checked-note", "item-1").await;
    fx.set_settings(json!({"url": fx.server.url("/note"), "ms": "300", "refuse": "yes"}))
        .await;
    fx.approve(&run).await.unwrap();
    fx.manager.settle_runs().await;
    let ended = read(&fx, &run).await;
    assert_eq!(
        (ended.state, ended.error.as_deref(), ended.requests_sent),
        (RunState::Refused, Some("the fixture refuses"), 0)
    );
    assert!(fx.server.posts().is_empty());
    assert!(
        !matches!(
            fx.start("checked-note", &["item-1"], json!({"text": "x"}))
                .await,
            Err(ManagerError::ActionInProgress)
        ),
        "released"
    );
}

#[tokio::test]
async fn each_way_a_carried_out_run_can_end() {
    let fx = fixture().await;
    let carried = |action: &'static str, target: &'static str| {
        let fx = &fx;
        async move {
            let run = fx.run_of(action, target).await;
            fx.approve(&run).await.unwrap();
            fx.manager.settle_runs().await;
            read(fx, &run).await
        }
    };

    // The plugin reports a conflict after the send: final.
    let ended = carried("conflict", "item-1").await;
    assert_eq!(
        (
            ended.state,
            ended.error.as_deref(),
            ended.requests_sent,
            ended.awaits_decision
        ),
        (
            RunState::Conflict,
            Some("the fixture saw a conflict; its request had been handed to the service"),
            1,
            false
        )
    );
    assert!(!ended.is_open());
    assert!(matches!(
        fx.approve(&ended).await,
        Err(ManagerError::NotApprovable)
    ));
    assert!(matches!(
        fx.manager.cancel_run(ended.id).await,
        Err(ManagerError::NotCancellable)
    ));

    // A POST answered 500.
    fx.server.answer("POST", "/note", 500, "it broke");
    let ended = carried("note", "item-2").await;
    assert_eq!(
        (ended.state, ended.error.as_deref(), ended.requests_sent),
        (
            RunState::Failed,
            Some("the service answered 500 to request 1 of 1"),
            1
        )
    );

    // A POST answered 401: the fixture's completion answers Ok, so the
    // daemon's sentence; the plugin is left as it was.
    fx.server.answer("POST", "/note", 401, "who are you");
    let ended = carried("note", "item-3").await;
    assert_eq!(
        (ended.state, ended.error.as_deref()),
        (
            RunState::Failed,
            Some("the service answered 401 to request 1 of 1")
        )
    );
    assert_eq!(
        fx.manager.get("fixture").await.unwrap().state,
        PluginState::Ready
    );

    // Two requests, the first answered 302: not followed, the second
    // never sent, and a sync asked for.
    fx.server.answer("POST", "/note", 302, "");
    let posts = fx.server.posts().len();
    let syncs = fx.syncs();
    let ended = carried("two-notes", "item-4").await;
    assert_eq!(
        (ended.state, ended.error.as_deref(), ended.requests_sent),
        (
            RunState::Failed,
            Some(
                "the service answered request 1 of 2 with status 302, which the daemon does \
                 not follow; request 1 was answered with a redirect, so the service may have \
                 acted on it"
            ),
            1
        )
    );
    assert_eq!(fx.server.posts().len(), posts + 1);
    fx.manager.run_due().await;
    assert_eq!(fx.syncs(), syncs + 1, "items was asked for");
}

#[tokio::test]
async fn a_request_that_got_no_answer_may_have_reached_the_service() {
    let fx = fixture_with(
        Store::open_in_memory().await.unwrap(),
        &[FIXTURE],
        Duration::from_millis(500),
    )
    .await;
    let run = fx.run_of("checked-note", "item-1").await;
    let syncs = fx.syncs();
    fx.server.hold_posts();
    fx.approve(&run).await.unwrap();
    fx.manager.settle_runs().await;
    let ended = read(&fx, &run).await;
    assert_eq!(
        (ended.state, ended.error.as_deref(), ended.requests_sent),
        (
            RunState::Failed,
            Some("request 1 of 1 got no answer (timeout); it may have reached the service"),
            1
        )
    );
    assert_eq!(fx.server.posts().len(), 1, "it was handed over");
    fx.server.release_posts();
    fx.manager.run_due().await;
    assert_eq!(fx.syncs(), syncs + 1, "items was asked for");
}

/// A power loss cannot undo the save made before a request is handed
/// over, nor a command's move to running: each is flushed to the drive,
/// and the log says so by the run's id (at debug). Nothing else is.
#[tokio::test]
async fn the_saves_before_a_request_or_a_command_are_flushed_to_the_drive() {
    let flushed = |id: ActionRunId| {
        logged()
            .lines()
            .filter(|l| l.contains(&id.to_string()) && l.contains("flushed to the drive"))
            .count()
    };
    // Two requests: one flush before each.
    let fx = fixture().await;
    let two = carried_with(&fx, "two-notes", "item-4", "two").await;
    assert_eq!(two.requests_sent, 2, "{two:?}");
    assert_eq!(flushed(two.id), 2);
    // Cancelled before it was approved: nothing sent, nothing flushed.
    let cancelled = fx.run_of("note", "item-1").await;
    fx.manager.cancel_run(cancelled.id).await.unwrap();
    assert_eq!(flushed(cancelled.id), 0);
    // A command: its move to running, once.
    let w = work().await;
    w.records(vec![effort("effort-1", "alpha", None, &w.project())])
        .await;
    let ran = w.carried("finish", "effort-1", json!({})).await;
    assert_eq!(ran.state, RunState::Done, "{ran:?}");
    assert_eq!(flushed(ran.id), 1);
}

#[tokio::test]
async fn a_batch_is_approved_by_naming_each_run_and_runs_four_at_a_time() {
    let fx = fixture().await;
    fx.server.hold_posts();
    let ids = ["item-1", "item-2", "item-3", "item-4", "item-5", "item-6"];
    let batch = fx.start("note", &ids, json!({"text": "n"})).await.unwrap();
    assert_eq!(
        batch
            .runs
            .iter()
            .map(|r| r.target.as_ref().unwrap().id.as_str())
            .collect::<Vec<_>>(),
        ids
    );
    let after = fx
        .manager
        .approve_batch(batch.id, &approvals(&batch.runs))
        .await
        .unwrap();
    assert_eq!((after.id, after.runs.len()), (batch.id, 6));
    assert!(after.runs.iter().all(|r| r.approved_at.is_some()));
    fx.server.wait_for_posts(4).await;
    assert_eq!(fx.in_state(RunState::Running).await, 4);
    assert_eq!(
        fx.in_state(RunState::Proposed).await,
        2,
        "approved, waiting for a place"
    );
    assert_eq!(fx.manager.busy_runs(), 6);
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(fx.server.posts().len(), 4, "no fifth place");
    fx.server.release_posts();
    fx.manager.settle_runs().await;
    assert_eq!(fx.in_state(RunState::Done).await, 6);
    assert_eq!(fx.server.posts().len(), 6);
    assert_eq!(fx.manager.busy_runs(), 0);

    // What a batch's approval refuses, approving nothing.
    let two = fx
        .start("note", &["item-1", "item-2"], json!({"text": "m"}))
        .await
        .unwrap();
    assert!(matches!(
        fx.manager
            .approve_batch(two.id, &approvals(&batch.runs[..1]))
            .await,
        Err(ManagerError::BadApprovals(
            "a run named is not of this batch"
        ))
    ));
    assert!(matches!(
        fx.manager.approve_batch(two.id, &[]).await,
        Err(ManagerError::BadApprovals(
            "name each run to approve with its plan's digest"
        ))
    ));
    assert!(matches!(
        fx.manager
            .approve_batch(ActionBatchId::new(), &approvals(&two.runs))
            .await,
        Err(ManagerError::UnknownBatch)
    ));
    let mut named = approvals(&two.runs);
    named[1].plan_digest = "0".repeat(64);
    assert!(matches!(
        fx.manager.approve_batch(two.id, &named).await,
        Err(ManagerError::PlanChanged)
    ));
    assert!(fx
        .runs_of(two.id)
        .await
        .iter()
        .all(|r| r.approved_at.is_none() && r.awaits_decision));
    assert_eq!(fx.manager.busy_runs(), 0);
    assert_eq!(fx.server.posts().len(), 6);
}

#[tokio::test]
async fn a_cancelled_run_sends_nothing() {
    let fx = fixture().await;
    fx.server.hold_posts();
    let ids = ["item-1", "item-2", "item-3", "item-4", "item-5"];
    let batch = fx.start("note", &ids, json!({"text": "n"})).await.unwrap();
    fx.manager
        .approve_batch(batch.id, &approvals(&batch.runs))
        .await
        .unwrap();
    fx.server.wait_for_posts(4).await;
    let runs = fx.runs_of(batch.id).await;
    let waiting = runs.iter().find(|r| r.state == RunState::Proposed).unwrap();
    assert!(waiting.approved_at.is_some() && !waiting.awaits_decision);
    let cancelled = fx.manager.cancel_run(waiting.id).await.unwrap();
    assert_eq!(cancelled.state, RunState::Cancelled);
    fx.server.release_posts();
    fx.manager.settle_runs().await;
    assert_eq!(fx.server.posts().len(), 4);
    assert_eq!(fx.manager.busy_runs(), 0);
    let ended = read(&fx, waiting).await;
    assert_eq!((ended.state, ended.requests_sent), (RunState::Cancelled, 0));
}

#[tokio::test]
async fn what_changed_while_a_run_waited_for_a_place_sends_nothing() {
    let fx = fixture().await;
    let ids = ["item-1", "item-2", "item-3", "item-4", "item-5"];

    // The plugin turned off while the fifth waited.
    fx.server.hold_posts();
    let batch = fx.start("note", &ids, json!({"text": "n"})).await.unwrap();
    fx.manager
        .approve_batch(batch.id, &approvals(&batch.runs))
        .await
        .unwrap();
    fx.server.wait_for_posts(4).await;
    fx.manager.set_enabled("fixture", false).await.unwrap();
    fx.server.release_posts();
    fx.manager.settle_runs().await;
    let runs = fx.runs_of(batch.id).await;
    let off: Vec<&ActionRun> = runs
        .iter()
        .filter(|r| r.state == RunState::Cancelled)
        .collect();
    assert_eq!(off.len(), 1);
    assert_eq!(
        (off[0].error.as_deref(), off[0].requests_sent),
        (
            Some("the plugin was turned off before the run started; nothing was sent"),
            0
        )
    );
    assert_eq!(fx.in_state(RunState::Done).await, 4);
    assert_eq!(fx.server.posts().len(), 4);
    fx.manager.set_enabled("fixture", true).await.unwrap();

    // Its record no longer stored when the fifth got its place.
    fx.server.hold_posts();
    let batch = fx.start("note", &ids, json!({"text": "n"})).await.unwrap();
    fx.manager
        .approve_batch(batch.id, &approvals(&batch.runs))
        .await
        .unwrap();
    fx.server.wait_for_posts(8).await;
    fx.store.delete_resource("fixture", "items").await.unwrap();
    fx.server.release_posts();
    fx.manager.settle_runs().await;
    let runs = fx.runs_of(batch.id).await;
    let gone: Vec<&ActionRun> = runs
        .iter()
        .filter(|r| r.state == RunState::Failed)
        .collect();
    assert_eq!(gone.len(), 1);
    assert_eq!(
        (gone[0].error.as_deref(), gone[0].requests_sent),
        (Some("the record is no longer stored; nothing was sent"), 0)
    );
    assert_eq!(fx.server.posts().len(), 8);
    assert_eq!(fx.manager.busy_runs(), 0);
}

#[tokio::test]
async fn no_secret_reaches_an_answer_an_event_the_log_or_the_store() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("daemon.db");
    let fx = fixture_on(Store::open(&path).await.unwrap(), &[FIXTURE]).await;
    fx.events();
    let mut answers = Vec::new();
    // Done.
    let done = fx.run_of("checked-note", "item-1").await;
    answers.push(format!("{:?}", fx.approve(&done).await.unwrap()));
    fx.manager.settle_runs().await;
    // Failed by a 401 whose body echoes the credential it was sent.
    fx.server
        .answer_with("POST", "/note", Answer::EchoAuthorization(401));
    let failed = fx.run_of("note", "item-2").await;
    answers.push(format!("{:?}", fx.approve(&failed).await.unwrap()));
    fx.manager.settle_runs().await;
    let failed = read(&fx, &failed).await;
    assert_eq!(
        failed.error.as_deref(),
        Some("the service answered 401 to request 1 of 1")
    );
    // A completion that copies the service's answer into what it says:
    // refused after a 401 that echoes the credential, done after a 201 that
    // does. The send masked it before the plugin was given the answer.
    let refused = fx.run_of("echo-note", "item-3").await;
    answers.push(format!("{:?}", fx.approve(&refused).await.unwrap()));
    fx.manager.settle_runs().await;
    let refused = read(&fx, &refused).await;
    assert_eq!(
        (refused.state, refused.error.as_deref()),
        (
            RunState::Refused,
            Some("the service said: you sent [secret]; its request had been handed to the service")
        )
    );
    fx.server
        .answer_with("POST", "/note", Answer::EchoAuthorization(201));
    let echoed = fx.run_of("echo-note", "item-4").await;
    answers.push(format!("{:?}", fx.approve(&echoed).await.unwrap()));
    fx.manager.settle_runs().await;
    let echoed = read(&fx, &echoed).await;
    assert_eq!(echoed.state, RunState::Done);
    assert_eq!(
        echoed.outcome.as_ref().unwrap().message.as_deref(),
        Some("the service said: you sent [secret]")
    );
    for run in [&done, &failed, &refused, &echoed] {
        let read = read(&fx, run).await;
        answers.push(format!("{read:?}"));
        answers.push(serde_json::to_string(&read).unwrap());
    }
    answers.push(format!("{:?}", fx.runs().await));
    let events = format!("{:?}", fx.events());
    assert!(events.contains("[secret]"), "the masked text was announced");
    let mut conn = SqliteConnection::connect_with(&SqliteConnectOptions::new().filename(&path))
        .await
        .unwrap();
    let stored: Vec<String> = sqlx::query_scalar("SELECT run_json FROM action_runs")
        .fetch_all(&mut conn)
        .await
        .unwrap();
    conn.close().await.unwrap();
    assert_eq!(stored.len(), 4);
    for text in answers
        .iter()
        .chain([&events, &logged()])
        .chain(stored.iter())
    {
        assert!(!text.contains(TOKEN), "{text}");
    }
    // While the service did receive it, each time.
    let posts = fx.server.posts();
    assert_eq!(posts.len(), 4);
    assert!(posts
        .iter()
        .all(|(_, _, auth)| *auth == Some(format!("Bearer {TOKEN}"))));
}

#[tokio::test]
async fn an_outcome_is_kept_bounded_and_clean() {
    let fx = fixture().await;
    let run = fx.run_of("loud", "item-1").await;
    fx.approve(&run).await.unwrap();
    fx.manager.settle_runs().await;
    let done = read(&fx, &run).await;
    assert_eq!(done.state, RunState::Done);
    let message = done.outcome.unwrap().message.unwrap();
    assert!(message.len() <= 1024, "{}", message.len());
    assert!(message.ends_with(ELLIPSIS), "{message}");
    assert!(!message.chars().any(hidden), "{message:?}");
}

#[tokio::test]
async fn a_completions_long_refusal_is_one_bounded_line() {
    let fx = fixture().await;
    let run = fx.run_of("long-complete", "item-1").await;
    fx.approve(&run).await.unwrap();
    fx.manager.settle_runs().await;
    let ended = read(&fx, &run).await;
    assert_eq!((ended.state, ended.requests_sent), (RunState::Refused, 1));
    let error = ended.error.unwrap();
    assert!(error.starts_with("refused é refused é"), "{error}");
    assert!(error.len() <= 1024, "{}", error.len());
    // The plugin's words are cut; what was sent is kept whole.
    let said = "; its request had been handed to the service";
    assert!(error.ends_with(said), "{error}");
    assert!(
        error[..error.len() - said.len()].ends_with(ELLIPSIS),
        "{error}"
    );
    assert!(!error.chars().any(hidden), "{error:?}");
}

#[tokio::test]
async fn a_run_that_panics_still_gives_back_its_place() {
    let fx = fixture().await;
    let ids = ["item-1", "item-2", "item-3", "item-4", "item-5"];
    let batch = fx.start("note", &ids, json!({"text": "n"})).await.unwrap();
    // Each send panics as it asks for the secret, after `requests_sent`
    // was saved.
    fx.setup.secrets.panics.store(true, Ordering::SeqCst);
    fx.manager
        .approve_batch(batch.id, &approvals(&batch.runs))
        .await
        .unwrap();
    tokio::time::timeout(Duration::from_secs(10), fx.manager.settle_runs())
        .await
        .expect("each run counted out, and the fifth given a place");
    fx.setup.secrets.panics.store(false, Ordering::SeqCst);
    assert_eq!(fx.manager.busy_runs(), 0);
    assert!(fx.server.posts().is_empty(), "nothing was sent");
    // Each is ended at once, as it was last stored: its count of requests
    // was saved before the panic, so the run says one may have left.
    let ended = fx.runs_of(batch.id).await;
    assert_eq!(ended.len(), 5);
    for run in &ended {
        assert_eq!(
            (run.state, run.error.as_deref(), run.requests_sent),
            (
                RunState::Failed,
                Some(
                    "the daemon could not finish this run; up to 1 of 1 requests had been \
                     handed to the service"
                ),
                1
            )
        );
        assert_eq!(steps(run).last(), Some(&StepKind::Failed));
    }
    // Announced, and its record given back: a new run may start on it.
    let announced = fx.announced();
    for run in &ended {
        assert!(
            announced
                .iter()
                .any(|a| a.id == run.id && a.state == RunState::Failed),
            "{}",
            run.id
        );
    }
    assert!(fx
        .start("note", &["item-1"], json!({"text": "again"}))
        .await
        .is_ok());
    // The places are free for the next run.
    let next = fx.run_of("checked-note", "item-6").await;
    fx.approve(&next).await.unwrap();
    fx.manager.settle_runs().await;
    assert_eq!(read(&fx, &next).await.state, RunState::Done);
}

#[tokio::test]
async fn a_save_that_fails_sends_nothing_unrecorded_and_the_sweep_ends_the_run() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("daemon.db");
    let fx = fixture_on(Store::open(&path).await.unwrap(), &[FIXTURE]).await;
    let mut conn = SqliteConnection::connect_with(&SqliteConnectOptions::new().filename(&path))
        .await
        .unwrap();

    // `requests_sent` cannot be saved: the request is not sent.
    sqlx::query(
        "CREATE TRIGGER refuse_sending BEFORE UPDATE ON action_runs \
         WHEN NEW.state = 'running' AND json_extract(NEW.run_json, '$.run.requests_sent') = 1 \
         BEGIN SELECT RAISE(ABORT, 'refused by the test'); END",
    )
    .execute(&mut conn)
    .await
    .unwrap();
    let run = fx.run_of("note", "item-1").await;
    fx.approve(&run).await.unwrap();
    fx.manager.settle_runs().await;
    let ended = read(&fx, &run).await;
    assert_eq!(
        (ended.state, ended.error.as_deref(), ended.requests_sent),
        (
            RunState::Failed,
            Some("request 1 of 1 could not be sent: the daemon could not save the run before sending it"),
            0
        )
    );
    assert!(fx.server.posts().is_empty());
    sqlx::query("DROP TRIGGER refuse_sending")
        .execute(&mut conn)
        .await
        .unwrap();

    // The ending cannot be saved: the run is left as last stored, nothing
    // is announced that was not stored, and its place and its count are
    // given back. It keeps its record: the stored run is open, and no
    // second run may start beside it.
    sqlx::query(
        "CREATE TRIGGER refuse_endings BEFORE UPDATE ON action_runs WHEN NEW.state = 'done' \
         BEGIN SELECT RAISE(ABORT, 'refused by the test'); END",
    )
    .execute(&mut conn)
    .await
    .unwrap();
    let run = fx.run_of("checked-note", "item-2").await;
    fx.events();
    fx.approve(&run).await.unwrap();
    tokio::time::timeout(Duration::from_secs(10), fx.manager.settle_runs())
        .await
        .unwrap();
    assert_eq!(fx.manager.busy_runs(), 0);
    let stored = read(&fx, &run).await;
    assert_eq!((stored.state, stored.requests_sent), (RunState::Running, 1));
    assert_eq!(
        fx.announced().iter().map(|r| r.state).collect::<Vec<_>>(),
        [RunState::Proposed, RunState::Running]
    );
    assert_eq!(fx.server.posts().len(), 1);
    assert!(matches!(
        fx.start("checked-note", &["item-2"], json!({"text": "again"}))
            .await,
        Err(ManagerError::ActionInProgress)
    ));
    let log = logged();
    assert!(
        log.lines()
            .any(|l| l.contains(&run.id.to_string()) && l.contains("could not be saved")),
        "{log}"
    );
    // A run with no task behind it is ended by the sweep, with no restart.
    // While the store still refuses endings, it is left as it is.
    sqlx::query(
        "CREATE TRIGGER refuse_failures BEFORE UPDATE ON action_runs WHEN NEW.state = 'failed' \
         BEGIN SELECT RAISE(ABORT, 'refused by the test'); END",
    )
    .execute(&mut conn)
    .await
    .unwrap();
    fx.manager.expire_runs_now().await;
    assert_eq!(read(&fx, &run).await.state, RunState::Running);
    assert!(matches!(
        fx.start("checked-note", &["item-2"], json!({"text": "again"}))
            .await,
        Err(ManagerError::ActionInProgress)
    ));
    for trigger in ["refuse_endings", "refuse_failures"] {
        sqlx::query(sqlx::AssertSqlSafe(format!("DROP TRIGGER {trigger}")))
            .execute(&mut conn)
            .await
            .unwrap();
    }
    // Once the store answers again: failed, saying what was handed over,
    // announced, a sync of its resource asked for, its record given back.
    let syncs = fx.syncs();
    fx.events();
    fx.manager.expire_runs_now().await;
    let ended = read(&fx, &run).await;
    assert_eq!(
        (ended.state, ended.error.as_deref(), ended.requests_sent),
        (
            RunState::Failed,
            Some(
                "the daemon could not finish this run; up to 1 of 1 requests had been handed \
                 to the service"
            ),
            1
        )
    );
    assert_eq!(
        fx.announced().iter().map(|r| r.state).collect::<Vec<_>>(),
        [RunState::Failed]
    );
    assert_eq!(fx.server.posts().len(), 1, "nothing is sent again");
    fx.manager.run_due().await;
    assert_eq!(fx.syncs(), syncs + 1, "items was asked for");
    // A second sweep finds nothing to end.
    fx.events();
    fx.manager.expire_runs_now().await;
    assert!(fx.announced().is_empty());
    assert!(fx
        .start("checked-note", &["item-2"], json!({"text": "again"}))
        .await
        .is_ok());
    conn.close().await.unwrap();
}

/// Until `run` is in `state`, read every 10 ms; at most 10 seconds.
async fn until_state(fx: &Fx, run: &ActionRun, state: RunState) -> ActionRun {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    loop {
        let now = read(fx, run).await;
        if now.state == state {
            return now;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "{:?}, never {state:?}",
            now.state
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

/// A run of `action` of the plugin `fixture` on `target` with `text`,
/// approved and carried out to its end.
async fn carried_with(fx: &Fx, action: &str, target: &str, text: &str) -> ActionRun {
    let run = fx
        .start(action, &[target], json!({ "text": text }))
        .await
        .unwrap()
        .runs
        .remove(0);
    fx.approve(&run).await.unwrap();
    fx.manager.settle_runs().await;
    read(fx, &run).await
}

#[tokio::test]
async fn a_completion_that_fails_after_the_send_says_its_request_was_sent() {
    let slow = Duration::from_millis(200);
    let fx = fixture_on(
        Store::open_in_memory().await.unwrap(),
        &[FIXTURE, ("slow", slow), ("slower", slow)],
    )
    .await;
    // The completion times out after the service answered 201.
    let run = fx
        .start_on("slow", "slow-complete", &["item-1"], json!({"text": "n"}))
        .await
        .unwrap()
        .runs
        .remove(0);
    fx.approve(&run).await.unwrap();
    fx.manager.settle_runs().await;
    let ended = read(&fx, &run).await;
    assert_eq!(
        (ended.state, ended.error.as_deref(), ended.requests_sent),
        (
            RunState::Failed,
            Some("the plugin call timed out; its request had been handed to the service"),
            1
        )
    );
    assert_eq!(fx.server.posts().len(), 1);
    // A completion timeout no longer bricks the plugin into `Failed`.
    assert_eq!(
        fx.manager.get("slow").await.unwrap().state,
        PluginState::Ready
    );

    // A second plan that times out, with nothing sent: no such words.
    let settings = |ms: &str| json!({"url": fx.server.url("/note"), "ms": ms});
    fx.manager
        .set_settings("slower", settings("10"))
        .await
        .unwrap();
    let run = fx
        .start_on("slower", "slow-note", &["item-1"], json!({"text": "n"}))
        .await
        .unwrap()
        .runs
        .remove(0);
    assert_eq!(run.state, RunState::Proposed);
    fx.manager
        .set_settings("slower", settings("1000"))
        .await
        .unwrap();
    fx.approve(&run).await.unwrap();
    fx.manager.settle_runs().await;
    let ended = read(&fx, &run).await;
    assert_eq!(
        (ended.state, ended.error.as_deref(), ended.requests_sent),
        (RunState::Failed, Some("the plugin call timed out"), 0)
    );
    assert_eq!(fx.server.posts().len(), 1);
}

#[tokio::test]
async fn a_plugin_turned_off_during_the_second_plan_sends_nothing() {
    let fx = fixture().await;
    // `checked-note` reads the service as it plans: its second plan is
    // held there until the plugin is off.
    let run = fx.run_of("checked-note", "item-1").await;
    fx.server.hold_reads();
    fx.approve(&run).await.unwrap();
    fx.server.wait_for_reads(2).await;
    fx.manager.set_enabled("fixture", false).await.unwrap();
    fx.server.release_reads();
    fx.manager.settle_runs().await;
    let ended = read(&fx, &run).await;
    assert_eq!(
        (ended.state, ended.error.as_deref(), ended.requests_sent),
        (
            RunState::Failed,
            Some("the plugin was turned off or stopped before anything was sent; nothing was sent"),
            0
        )
    );
    assert!(fx.server.posts().is_empty());
    fx.manager.set_enabled("fixture", true).await.unwrap();
    assert!(
        !matches!(
            fx.start("checked-note", &["item-1"], json!({"text": "again"}))
                .await,
            Err(ManagerError::ActionInProgress)
        ),
        "released"
    );
}

#[tokio::test]
async fn a_plugin_disabled_while_a_run_waited_cancels_it_cleanly() {
    let fx = fixture_on(
        Store::open_in_memory().await.unwrap(),
        &[FIXTURE, ("slow", Duration::from_millis(200))],
    )
    .await;
    let settings = |ms: &str| json!({"url": fx.server.url("/note"), "ms": ms});
    fx.manager
        .set_settings("slow", settings("10"))
        .await
        .unwrap();
    fx.server.hold_posts();
    let ids = ["item-1", "item-2", "item-3", "item-4", "item-5"];
    let batch = fx
        .start_on("slow", "note", &ids, json!({"text": "n"}))
        .await
        .unwrap();
    fx.manager
        .approve_batch(batch.id, &approvals(&batch.runs))
        .await
        .unwrap();
    fx.server.wait_for_posts(4).await;
    // A plan that times out no longer bricks the plugin while the fifth waits;
    // disabling the plugin while the fifth waits cancels that waiting run.
    fx.manager
        .set_settings("slow", settings("1000"))
        .await
        .unwrap();
    let stopper = fx
        .start_on("slow", "slow-note", &["item-6"], json!({"text": "n"}))
        .await
        .unwrap();
    assert_eq!(
        stopper.runs[0].error.as_deref(),
        Some("the plugin call timed out")
    );
    assert_eq!(
        fx.manager.get("slow").await.unwrap().state,
        PluginState::Ready
    );
    fx.manager.set_enabled("slow", false).await.unwrap();
    fx.server.release_posts();
    fx.manager.settle_runs().await;
    let runs = fx.runs_of(batch.id).await;
    let stopped: Vec<&ActionRun> = runs
        .iter()
        .filter(|r| r.state == RunState::Cancelled)
        .collect();
    assert_eq!(stopped.len(), 1);
    assert_eq!(
        (stopped[0].error.as_deref(), stopped[0].requests_sent),
        (
            Some("the plugin was turned off before the run started; nothing was sent"),
            0
        )
    );
    assert_eq!(fx.server.posts().len(), 4);
}

#[tokio::test]
async fn no_sync_is_forced_on_a_plugin_held_for_sign_in() {
    let fx = fixture().await;
    let run = fx.run_of("note", "item-1").await;
    fx.server.hold_posts();
    fx.approve(&run).await.unwrap();
    fx.server.wait_for_posts(1).await;
    // While it sends, a sync is told the credentials were refused.
    fx.setup
        .counting
        .syncs_refused
        .store(true, Ordering::SeqCst);
    fx.manager.sync_now("fixture", "notes").await.unwrap();
    fx.manager.run_due().await;
    assert!(matches!(
        fx.manager.get("fixture").await.unwrap().state,
        PluginState::NeedsAuth { .. }
    ));
    let syncs = fx.syncs();
    fx.server.release_posts();
    fx.manager.settle_runs().await;
    assert_eq!(read(&fx, &run).await.state, RunState::Done);
    fx.manager.run_due().await;
    assert_eq!(fx.syncs(), syncs, "no sync of items was forced");
}

#[tokio::test]
async fn the_send_counts_what_was_handed_over_each_way_it_ends() {
    let fx = fixture().await;
    // The secret has no value: refused before anything left, counted back
    // to 0, and no sync asked for.
    let run = fx.run_of("note", "item-1").await;
    fx.setup.secrets.missing.store(true, Ordering::SeqCst);
    fx.approve(&run).await.unwrap();
    fx.manager.settle_runs().await;
    fx.setup.secrets.missing.store(false, Ordering::SeqCst);
    let ended = read(&fx, &run).await;
    assert_eq!(
        (ended.state, ended.error.as_deref(), ended.requests_sent),
        (
            RunState::Failed,
            Some("request 1 of 1 could not be sent: secret missing: token"),
            0
        )
    );
    assert!(fx.server.posts().is_empty());
    let syncs = fx.syncs();
    fx.manager.run_due().await;
    assert_eq!(fx.syncs(), syncs, "nothing was sent, so no sync");

    // An answer over the size limit.
    fx.server
        .answer("POST", "/note", 200, &"x".repeat(5 * 1024 * 1024 + 1));
    let ended = carried_with(&fx, "note", "item-2", "n").await;
    assert_eq!(
        (ended.state, ended.error.as_deref(), ended.requests_sent),
        (
            RunState::Failed,
            Some(
                "the service answered request 1, but its answer was too large to read; it may \
                 have acted on the request"
            ),
            1
        )
    );

    // A connection refused: nothing listens on the port.
    let closed = {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        listener.local_addr().unwrap().port()
    };
    fx.set_settings(json!({"url": format!("http://127.0.0.1:{closed}/note"), "ms": "300"}))
        .await;
    let ended = carried_with(&fx, "note", "item-3", "n").await;
    let error = ended.error.unwrap();
    assert_eq!((ended.state, ended.requests_sent), (RunState::Failed, 1));
    assert!(
        error.starts_with("request 1 of 1 got no answer (transport: "),
        "{error}"
    );
    assert!(
        error.ends_with("); it may have reached the service"),
        "{error}"
    );
}

#[tokio::test]
async fn an_outcomes_address_is_kept_as_parsed_and_its_syncs_are_read_as_declared() {
    let fx = fixture().await;
    let ended = carried_with(
        &fx,
        "linked-note",
        "item-1",
        "https://fixture.invalid/a\u{202e}b?q=\u{200b}x",
    )
    .await;
    assert_eq!(ended.state, RunState::Done);
    assert_eq!(
        ended.outcome.unwrap().url.as_deref(),
        Some("https://fixture.invalid/a%E2%80%AEb?q=%E2%80%8Bx")
    );
    let ended = carried_with(&fx, "linked-note", "item-2", "javascript:alert(1)").await;
    assert_eq!(
        (ended.state, ended.outcome.unwrap().url),
        (RunState::Done, None)
    );

    // The run's resource, `items`, and what the outcome names that the
    // plugin declares, at most as many entries as it declares resources.
    for (text, more) in [("notes", 2), ("nope", 1), ("nope,nope2,notes", 1)] {
        fx.manager.run_due().await;
        let syncs = fx.syncs();
        let ended = carried_with(&fx, "sync-note", "item-3", text).await;
        assert_eq!(ended.state, RunState::Done, "{text}");
        fx.manager.run_due().await;
        assert_eq!(fx.syncs(), syncs + more, "{text}");
    }
}

#[tokio::test]
async fn a_second_plan_that_fails_ends_the_run_and_sends_nothing() {
    let mut fx = fixture().await;
    let auth = fx.run_of("auth-later", "item-1").await;
    let unsettled = fx.run_of("note", "item-2").await;

    // `Auth`: failed, the cached secrets forgotten, nothing sent, no sync.
    fx.set_settings(json!({"url": fx.server.url("/note"), "ms": "300", "refuse": "auth"}))
        .await;
    fx.manager.run_due().await;
    let forgotten = fx.setup.secrets.forgotten.load(Ordering::SeqCst);
    let syncs = fx.syncs();
    fx.approve(&auth).await.unwrap();
    fx.manager.settle_runs().await;
    let ended = read(&fx, &auth).await;
    assert_eq!(
        (ended.state, ended.error.as_deref(), ended.requests_sent),
        (RunState::Failed, Some("auth: the token was rejected"), 0)
    );
    assert_eq!(
        fx.setup.secrets.forgotten.load(Ordering::SeqCst),
        forgotten + 1
    );
    fx.manager.run_due().await;
    assert_eq!(fx.syncs(), syncs, "nothing was sent, so no sync");

    // Settings that no longer validate, as a later manifest may find.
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
    let PluginState::NeedsSettings { message } = fx.manager.get("fixture").await.unwrap().state
    else {
        panic!("the settings are not valid")
    };
    fx.approve(&unsettled).await.unwrap();
    fx.manager.settle_runs().await;
    let ended = read(&fx, &unsettled).await;
    assert_eq!(
        (ended.state, ended.error.as_deref(), ended.requests_sent),
        (RunState::Failed, Some(message.as_str()), 0)
    );
    assert!(fx.server.posts().is_empty());
}

#[tokio::test]
async fn an_approval_whose_caller_gives_up_is_still_recorded_and_carried_out() {
    let fx = fixture().await;
    let run = fx.run_of("note", "item-1").await;
    assert!(
        fx.approve(&run).now_or_never().is_none(),
        "the caller gave up at once"
    );
    until_state(&fx, &run, RunState::Done).await;
    let batch = fx
        .start("note", &["item-2"], json!({"text": "n"}))
        .await
        .unwrap();
    assert!(fx
        .manager
        .approve_batch(batch.id, &approvals(&batch.runs))
        .now_or_never()
        .is_none());
    until_state(&fx, &batch.runs[0], RunState::Done).await;
    assert_eq!(fx.server.posts().len(), 2);
}

#[tokio::test]
async fn a_run_whose_place_comes_as_the_daemon_shuts_down_is_left_approved() {
    let fx = fixture().await;
    fx.server.hold_posts();
    let ids = ["item-1", "item-2", "item-3", "item-4", "item-5"];
    let batch = fx.start("note", &ids, json!({"text": "n"})).await.unwrap();
    fx.manager
        .approve_batch(batch.id, &approvals(&batch.runs))
        .await
        .unwrap();
    fx.server.wait_for_posts(4).await;
    fx.manager.shutdown().await;
    fx.server.release_posts();
    fx.manager.settle_runs().await;
    let runs = fx.runs_of(batch.id).await;
    let left: Vec<&ActionRun> = runs
        .iter()
        .filter(|r| r.state == RunState::Proposed)
        .collect();
    assert_eq!(left.len(), 1, "for the next start to end");
    assert!(left[0].approved_at.is_some() && left[0].error.is_none());
    assert_eq!(fx.in_state(RunState::Done).await, 4);
    assert_eq!(fx.server.posts().len(), 4);
}

#[tokio::test]
async fn an_echoed_credential_reaches_no_run_event_status_or_log() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("daemon.db");
    let fx = fixture_on(Store::open(&path).await.unwrap(), &[FIXTURE]).await;
    fx.events();
    let mut seen = Vec::new();
    // A service that echoes the credential, in a body and a header, after
    // a 2xx and after a 4xx; each credential; and a completion that puts
    // the echo in each place it can.
    for status in [201, 401] {
        fx.server
            .answer_with("POST", "/note", Answer::EchoAuthorization(status));
        for auth in ["bearer", "basic", "header"] {
            for from in ["body", "header"] {
                for into in ["message", "url", "refuse", "conflict", "other", "crash"] {
                    let text = format!("{auth},{from},{into}");
                    let ended = carried_with(&fx, "echo", "item-1", &text).await;
                    let outcome = ended.outcome.as_ref();
                    let said = match (status, into) {
                        (201, "message") => outcome.and_then(|o| o.message.clone()),
                        (201, "url") => outcome.and_then(|o| o.url.clone()),
                        (_, "refuse" | "conflict" | "other" | "crash") => ended.error.clone(),
                        // After a 4xx an outcome is the daemon's sentence.
                        _ => None,
                    };
                    if let Some(said) = said {
                        assert!(said.contains("[secret]"), "{text} {status}: {said}");
                    }
                    seen.push(format!("{ended:?}"));
                }
            }
        }
    }
    seen.push(format!("{:?}", fx.events()));
    seen.push(format!(
        "{:?} {:?}",
        fx.manager.list().await,
        fx.manager.catalog().await
    ));
    let mut conn = SqliteConnection::connect_with(&SqliteConnectOptions::new().filename(&path))
        .await
        .unwrap();
    let stored: Vec<String> = sqlx::query_scalar("SELECT run_json FROM action_runs")
        .fetch_all(&mut conn)
        .await
        .unwrap();
    conn.close().await.unwrap();
    assert_eq!(stored.len(), 72);
    seen.extend(stored);
    seen.push(logged());
    // Each value the service was sent: the secrets, and the whole headers
    // and their parts after `Bearer` or `Basic`.
    let posts = fx.server.posts();
    assert_eq!(posts.len(), 72);
    let mut secrets: Vec<String> = [TOKEN, USER, PASSWORD, API_KEY].map(String::from).to_vec();
    for (_, _, auth) in &posts {
        let auth = auth.clone().unwrap_or_default();
        if let Some((_, after)) = auth.split_once(' ') {
            secrets.push(after.to_owned());
        }
        secrets.push(auth);
    }
    secrets.retain(|secret| !secret.is_empty());
    for text in &seen {
        for secret in &secrets {
            assert!(!text.contains(secret.as_str()), "{secret} in {text}");
        }
    }
}

// ---------------------------------------------------------------- a command

/// The made-up value of `work`'s secret `token`, which its command is given
/// as `WORK_TOKEN`. It holds a `/`, which a JSON writer may escape.
const WORK_TOKEN: &str = "w0rk/5ecret-action-value";

/// A built-in plugin `work` at contract 1 (a command binding needs no
/// contract 2): the command `work`, given the secret `token` as
/// `WORK_TOKEN`; the resource `effort`; and four actions bound to the
/// command: Task 1's `finish` (local, row), `promote` (remote, row:
/// `promote {row.area}`), `repeat` (local, row: its input `note` five
/// times) and `brief` (local, row: `brief --area {row.area}`, for at most
/// one second).
const WORK: &str = r#"
id = "work"
name = "Work"
version = "0.1.0"
contract = 1
host = "in-process"

[[secrets]]
key = "token"
label = "Token"

[[commands]]
name = "work"
label = "Work"
env = { WORK_TOKEN = "token" }

[[resources]]
kind = "effort"
label = "Efforts"
interval_secs = 300

[[resources.fields]]
key = "area"
label = "Area"
type = "text"

[[resources.fields]]
key = "task"
label = "Task"
type = "text"

[[resources.fields]]
key = "project_root"
label = "Project root"
type = "text"

[[actions]]
id = "finish"
label = "Finish"
effect = "local"
applies_to = { resource = "effort", scope = "row" }

[actions.command]
name = "work"
args = ["finish", "--area", "{row.area}", ["--task", "{row.task}"], "--json"]
cwd = "{row.project_root}"
timeout_secs = 600
refused_exit = [2]
output = "json"

[[actions]]
id = "promote"
label = "Promote"
effect = "remote"
applies_to = { resource = "effort", scope = "row" }

[actions.command]
name = "work"
args = ["promote", "{row.area}"]

[[actions]]
id = "repeat"
label = "Repeat"
effect = "local"
applies_to = { resource = "effort", scope = "row" }
inputs = [{ key = "note", label = "Note", type = "text", required = true }]

[actions.command]
name = "work"
args = ["{input.note}", "{input.note}", "{input.note}", "{input.note}", "{input.note}"]

[[actions]]
id = "brief"
label = "Brief"
effect = "local"
applies_to = { resource = "effort", scope = "row" }

[actions.command]
name = "work"
args = ["brief", "--area", "{row.area}"]
timeout_secs = 1
"#;

/// The stand-in `work`, a script the test writes: it writes its arguments,
/// one per line, and its working directory to files of `{out}`, then, by
/// its third argument: `refuse` prints a refusal and exits 2, and
/// `refuse-quietly` exits 2 printing nothing; `fail` exits 1; `signal` is
/// killed; `hold` waits until `{out}/release` is there; `linger` starts a
/// child that sleeps ten minutes, writes its own pid and the child's to
/// `{out}/pids`, and waits for it; `slow` sleeps 5 seconds; `flood` prints
/// 256 KiB and one byte; `loud` prints a message with a terminal escape and
/// a line break; `leak` prints its secret, and `escaped` prints it with
/// each `/` escaped as JSON may; anything else prints `finished <it>`.
const WORK_COMMAND: &str = r#"#!/bin/sh
printf '%s\n' "$@" > '{out}/args'
pwd -P > '{out}/cwd'
case "$3" in
refuse) printf '%s' '{"code":"busy","message":"the area is busy"}'; exit 2 ;;
refuse-quietly) exit 2 ;;
hold) while [ ! -e '{out}/release' ]; do sleep 0.05; done ;;
linger) sleep 600 & printf '%s\n' "$$" "$!" > '{out}/pids'; wait ;;
slow) sleep 5 ;;
flood) head -c 262145 /dev/zero | tr '\0' x ;;
fail) exit 1 ;;
signal) kill -9 $$ ;;
loud) printf '%s' '{"message":"\u001b[31mdone\u001b[0m\nline two"}' ;;
leak) printf '{"message":"token %s"}' "$WORK_TOKEN" ;;
escaped) printf '{"message":"token %s"}' "$(printf '%s' "$WORK_TOKEN" | sed 's#/#\\/#g')" ;;
*) printf '{"message":"finished %s"}' "$3" ;;
esac
"#;

/// The `work` plugin's code: it syncs the records the test gives it, and
/// while `slow` is set takes 2 seconds, past a call's time limit of one
/// second ([`work_limited`]).
struct Efforts {
    records: Mutex<Vec<Item>>,
    syncs: AtomicUsize,
    slow: AtomicBool,
}

impl Plugin for Efforts {
    fn sync(&self, _host: &dyn HostApi, _req: SyncRequest) -> Result<SyncPage, PluginError> {
        self.syncs.fetch_add(1, Ordering::SeqCst);
        if self.slow.load(Ordering::SeqCst) {
            std::thread::sleep(Duration::from_secs(2));
        }
        Ok(SyncPage::new(self.records.lock().unwrap().clone())
            .with_done(true)
            .with_snapshot_complete(true))
    }
}

/// A record of `effort`: its area, its task when given, and its project
/// root.
fn effort(id: &str, area: &str, task: Option<&str>, root: &str) -> Item {
    let mut fields = json!({"area": area, "project_root": root});
    if let Some(task) = task {
        fields["task"] = json!(task);
    }
    Item::new(id, format!("Effort {id}")).with_fields(fields)
}

/// A manager of the plugin `work`, with a scratch folder: `commands` (the
/// only folder its finder searches, where the stand-in `work` is), `out`
/// (where the stand-in writes), `home` (the manager's home) and `project`
/// (a record's project root).
struct Work {
    manager: PluginManager,
    efforts: Arc<Efforts>,
    secrets: Arc<Secrets>,
    events: Mutex<broadcast::Receiver<Event>>,
    root: TempDir,
}

async fn work_on(store: Store) -> Work {
    work_limited(store, Duration::from_secs(60)).await
}

/// [`work_on`] with each call into the plugin limited to `limit`: a sync
/// slower than it stops the plugin.
async fn work_limited(store: Store, limit: Duration) -> Work {
    captured_log();
    let root = TempDir::new().unwrap();
    for folder in ["commands", "out", "home", "project"] {
        std::fs::create_dir(root.path().join(folder)).unwrap();
    }
    let out = root.path().join("out").display().to_string();
    let command = root.path().join("commands").join("work");
    std::fs::write(&command, WORK_COMMAND.replace("{out}", &out)).unwrap();
    let executable = <std::fs::Permissions as std::os::unix::fs::PermissionsExt>::from_mode(0o755);
    std::fs::set_permissions(&command, executable).unwrap();
    let efforts = Arc::new(Efforts {
        records: Mutex::new(Vec::new()),
        syncs: AtomicUsize::new(0),
        slow: AtomicBool::new(false),
    });
    let secrets = Arc::new(Secrets::new(HashMap::from([(
        ("work".to_owned(), "token".to_owned()),
        WORK_TOKEN.to_owned(),
    )])));
    let bus = EventBus::new(4096);
    let events = Mutex::new(bus.subscribe(None).unwrap().live);
    let runtime: Arc<dyn PluginRuntime> = Arc::new(LinkedRuntime::new(efforts.clone(), limit));
    let loaded = vec![LoadedPlugin {
        manifest: Manifest::parse(WORK).unwrap(),
        origin: Origin::Builtin,
        backend: Ok(PluginBackend::Code(runtime)),
        icons: Vec::new(),
        notes: Vec::new(),
    }];
    let cfg = ManagerConfig {
        commands: CommandFinder::new(vec![root.path().join("commands")]),
        home: Some(root.path().join("home")),
        ..ManagerConfig::default()
    };
    let manager = PluginManager::start(store, bus, secrets.clone(), loaded, cfg)
        .await
        .unwrap();
    Work {
        manager,
        efforts,
        secrets,
        events,
        root,
    }
}

async fn work() -> Work {
    work_on(Store::open_in_memory().await.unwrap()).await
}

impl Work {
    /// The plugin's records become `records`, synced.
    async fn records(&self, records: Vec<Item>) {
        *self.efforts.records.lock().unwrap() = records;
        loop {
            match self.manager.sync_now("work", "effort").await {
                Ok(()) => break,
                // A sync runs already, perhaps of the records before.
                Err(ManagerError::Busy) => self.manager.run_due().await,
                Err(e) => panic!("{e:?}"),
            }
        }
        self.manager.run_due().await;
    }

    fn syncs(&self) -> usize {
        self.efforts.syncs.load(Ordering::SeqCst)
    }

    fn folder(&self, name: &str) -> PathBuf {
        self.root.path().join(name)
    }

    /// The project folder, as a record names it.
    fn project(&self) -> String {
        self.folder("project").display().to_string()
    }

    /// The one run a start of `action` on `target` with `inputs` made.
    async fn start(&self, action: &str, target: &str, inputs: Value) -> ActionRun {
        let req = StartRunsRequest {
            resource: None,
            targets: vec![target.to_owned()],
            inputs,
        };
        let mut batch = self.manager.start_runs("work", action, req).await.unwrap();
        assert_eq!(batch.runs.len(), 1);
        batch.runs.remove(0)
    }

    /// `action` on `target` started and carried out to its end.
    async fn carried(&self, action: &str, target: &str, inputs: Value) -> ActionRun {
        let run = self.start(action, target, inputs).await;
        self.manager.settle_runs().await;
        self.read(&run).await
    }

    async fn read(&self, run: &ActionRun) -> ActionRun {
        self.manager.action_run(run.id).await.unwrap()
    }

    /// The arguments the stand-in was last run with, taken: `None` when it
    /// has not run since the last call.
    fn args(&self) -> Option<Vec<String>> {
        let path = self.folder("out").join("args");
        let text = std::fs::read_to_string(&path).ok()?;
        std::fs::remove_file(&path).unwrap();
        Some(text.lines().map(str::to_owned).collect())
    }

    /// The folder the stand-in last ran in, as the system names it.
    fn cwd(&self) -> PathBuf {
        let text = std::fs::read_to_string(self.folder("out").join("cwd")).unwrap();
        PathBuf::from(text.trim_end())
    }
}

/// `path` as the system names it, its links resolved.
fn canonical(path: impl AsRef<std::path::Path>) -> PathBuf {
    std::fs::canonicalize(path).unwrap()
}

#[tokio::test]
async fn a_local_action_runs_at_once_with_each_value_one_whole_argument() {
    let w = work().await;
    let project = w.project();
    w.records(vec![effort(
        "effort-1",
        "alpha beta",
        Some("t-1"),
        &project,
    )])
    .await;
    let syncs = w.syncs();
    let run = w.start("finish", "effort-1", json!({})).await;
    // Pressing it is the decision: approved as it is proposed, and shown
    // as the command line that runs.
    assert_eq!(run.state, RunState::Proposed);
    assert!(
        run.approved_at.is_some() && !run.awaits_decision,
        "pressing is the decision"
    );
    assert_eq!(
        (run.approved_by, run.approved_at),
        (Some(Actor::User), Some(run.proposed_at))
    );
    let line: Vec<String> = ["finish", "--area", "alpha beta", "--task", "t-1", "--json"]
        .map(String::from)
        .to_vec();
    assert_eq!(
        run.plan,
        Some(RunPlan::Command {
            program: "work".into(),
            args: line.clone(),
            cwd: project.clone(),
            hidden_characters: false,
        })
    );
    w.manager.settle_runs().await;
    let done = w.read(&run).await;
    assert_eq!(done.state, RunState::Done);
    assert_eq!(
        done.outcome.as_ref().unwrap().message.as_deref(),
        Some("finished alpha beta")
    );
    assert_eq!(
        steps(&done),
        [
            StepKind::Proposed,
            StepKind::Approved,
            StepKind::Running,
            StepKind::Done
        ]
    );
    assert_eq!(w.args(), Some(line));
    assert_eq!(w.cwd(), canonical(&project));
    // A sync of `effort` was asked for, and the record is free again.
    w.manager.run_due().await;
    assert_eq!(w.syncs(), syncs + 1);
    let again = w.carried("finish", "effort-1", json!({})).await;
    assert_eq!(again.state, RunState::Done);
}

#[tokio::test]
async fn no_value_is_split_expanded_or_read_by_a_shell() {
    let w = work().await;
    let project = w.project();
    let out = w.folder("out");
    let touched = out.join("touched");
    let touch = format!("touch '{}'", touched.display());
    let values = [
        "it's \"quoted\"".to_owned(),
        format!("$({touch})"),
        format!("`{touch}`"),
        format!("a; {touch}"),
        "*".to_owned(),
        "two  spaces".to_owned(),
        "--force".to_owned(),
    ];
    let records = values
        .iter()
        .enumerate()
        .map(|(n, area)| effort(&format!("effort-{n}"), area, Some("t"), &project))
        .collect();
    w.records(records).await;
    for (n, area) in values.iter().enumerate() {
        let ended = w.carried("finish", &format!("effort-{n}"), json!({})).await;
        if area.starts_with('-') {
            // Refused before anything starts.
            assert_eq!(
                (ended.state, ended.error.as_deref(), &ended.plan),
                (
                    RunState::Failed,
                    Some("{row.area} begins with \"-\", so it could be read as an option"),
                    &None
                ),
                "{area}"
            );
            assert_eq!(w.args(), None, "{area}");
            continue;
        }
        assert_eq!(ended.state, RunState::Done, "{area}");
        // Exactly the value, one whole argument.
        assert_eq!(
            w.args(),
            Some(
                ["finish", "--area", area, "--task", "t", "--json"]
                    .map(String::from)
                    .to_vec()
            ),
            "{area}"
        );
        // Shown as one line: white space collapsed says so.
        let Some(RunPlan::Command {
            hidden_characters, ..
        }) = ended.plan
        else {
            panic!("{area}: no command line")
        };
        assert_eq!(hidden_characters, area.contains("  "), "{area}");
    }
    assert!(!touched.exists(), "a value was run by a shell");
}

#[tokio::test]
async fn a_group_without_a_value_is_left_out_and_a_directory_that_is_not_absolute_runs_nothing() {
    let w = work().await;
    let project = w.project();
    w.records(vec![
        effort("effort-5", "gamma", None, &project),
        effort("effort-6", "gamma", None, "relative/dir"),
        effort("effort-7", "gamma", None, ""),
    ])
    .await;
    // A group without a value is left out; the command runs in the folder
    // the record gives.
    let ended = w.carried("finish", "effort-5", json!({})).await;
    assert_eq!(ended.state, RunState::Done);
    assert_eq!(
        w.args(),
        Some(
            ["finish", "--area", "gamma", "--json"]
                .map(String::from)
                .to_vec()
        )
    );
    assert_eq!(w.cwd(), canonical(&project));

    // A directory the record gives that is relative, or no directory:
    // nothing runs, least of all in the daemon's home. The run names the
    // placeholder, never the value.
    for (target, error) in [
        ("effort-6", "{row.project_root} is not an absolute path"),
        ("effort-7", "{row.project_root} has no value"),
    ] {
        let run = w.start("finish", target, json!({})).await;
        assert_eq!(
            (run.state, run.error.as_deref(), &run.plan),
            (RunState::Failed, Some(error), &None),
            "{target}"
        );
        assert_eq!(run.approved_at, None, "{target}");
        w.manager.settle_runs().await;
        assert_eq!(w.args(), None, "{target}: nothing ran");
    }
    // The daemon's home is the directory only for a binding with no `cwd`.
    let ended = w.carried("brief", "effort-6", json!({})).await;
    assert_eq!(ended.state, RunState::Done);
    assert_eq!(w.cwd(), canonical(w.folder("home")));
}

#[tokio::test]
async fn a_value_that_could_be_read_as_an_option_runs_nothing() {
    let w = work().await;
    let project = w.project();
    let mut nameless = effort("effort-8", "", Some("t"), &project);
    nameless.fields = json!({"task": "t", "project_root": project});
    w.records(vec![
        effort("effort-2", "-rf", Some("t-2"), &project),
        effort("effort-6", "delta", Some("t-6"), "/path/to\nx"),
        nameless,
    ])
    .await;
    for (target, error) in [
        (
            "effort-2",
            "{row.area} begins with \"-\", so it could be read as an option",
        ),
        ("effort-6", "{row.project_root} holds a NUL or a line break"),
        ("effort-8", "{row.area} has no value"),
    ] {
        let ended = w.carried("finish", target, json!({})).await;
        assert_eq!(
            (ended.state, ended.error.as_deref(), &ended.plan),
            (RunState::Failed, Some(error), &None),
            "{target}"
        );
        assert_eq!(w.args(), None, "{target}: the command ran");
    }
}

#[tokio::test]
async fn the_exit_code_decides_the_state() {
    let w = work().await;
    let project = w.project();
    w.records(
        ["refuse", "refuse-quietly", "fail", "signal"]
            .iter()
            .map(|area| effort(area, area, None, &project))
            .collect(),
    )
    .await;
    for (area, state, error) in [
        ("refuse", RunState::Refused, "the area is busy"),
        (
            "refuse-quietly",
            RunState::Refused,
            "the command refused (exit status 2)",
        ),
        (
            "fail",
            RunState::Failed,
            "the command failed (exit status 1)",
        ),
        (
            "signal",
            RunState::Failed,
            "the command failed (no exit status)",
        ),
    ] {
        w.manager.run_due().await;
        let syncs = w.syncs();
        let ended = w.carried("finish", area, json!({})).await;
        assert_eq!(
            (ended.state, ended.error.as_deref(), ended.outcome),
            (state, Some(error), None),
            "{area}"
        );
        assert!(w.args().is_some(), "{area}: it ran");
        // It started, so whatever its ending a sync was asked for.
        w.manager.run_due().await;
        assert_eq!(w.syncs(), syncs + 1, "{area}");
    }
    // Each record is free again.
    assert_eq!(
        w.carried("finish", "refuse", json!({})).await.state,
        RunState::Refused
    );
}

#[tokio::test]
async fn a_commands_message_is_one_clean_line() {
    let w = work().await;
    w.records(vec![effort("loud", "loud", None, &w.project())])
        .await;
    let ended = w.carried("finish", "loud", json!({})).await;
    assert_eq!(ended.state, RunState::Done);
    let message = ended.outcome.unwrap().message.unwrap();
    assert_eq!(message, "[31mdone [0m line two");
    assert!(!message.chars().any(hidden) && message.len() <= 1024);
}

#[tokio::test]
async fn a_changed_record_changes_the_command_line_and_runs_nothing() {
    let w = work().await;
    let project = w.project();
    let home = w.folder("home").display().to_string();
    w.records(vec![effort("effort-1", "alpha beta", None, &project)])
        .await;
    let run = w.start("promote", "effort-1", json!({})).await;
    let line = |area: &str| RunPlan::Command {
        program: "work".into(),
        args: vec!["promote".into(), area.into()],
        cwd: home.clone(),
        hidden_characters: false,
    };
    // Remote: its command line is proposed and awaits a decision.
    assert_eq!(
        (run.state, run.awaits_decision, run.approved_at),
        (RunState::Proposed, true, None)
    );
    assert_eq!(run.plan, Some(line("alpha beta")));
    assert_eq!(w.args(), None, "nothing runs before an approval");

    // The record changes before it is approved: the line is made again from
    // the record read again, and nothing runs.
    w.records(vec![effort("effort-1", "gamma", None, &project)])
        .await;
    w.manager
        .approve_run(run.id, run.plan_digest.as_deref())
        .await
        .unwrap();
    w.manager.settle_runs().await;
    let conflict = w.read(&run).await;
    assert_eq!(
        (
            conflict.state,
            conflict.awaits_decision,
            conflict.error.as_deref()
        ),
        (
            RunState::Conflict,
            true,
            Some("the plan changed since it was approved; nothing was run: approve the new plan or cancel")
        )
    );
    assert_eq!(conflict.plan, Some(line("gamma")));
    assert_ne!(conflict.plan_digest, run.plan_digest);
    assert_eq!(w.args(), None, "the command ran");

    // The old digest approves nothing; the new one runs the new line.
    assert!(matches!(
        w.manager
            .approve_run(run.id, run.plan_digest.as_deref())
            .await,
        Err(ManagerError::PlanChanged)
    ));
    w.manager
        .approve_run(run.id, conflict.plan_digest.as_deref())
        .await
        .unwrap();
    w.manager.settle_runs().await;
    let done = w.read(&run).await;
    assert_eq!(done.state, RunState::Done);
    assert_eq!(
        w.args(),
        Some(vec!["promote".to_owned(), "gamma".to_owned()])
    );
}

#[tokio::test]
async fn a_missing_command_fails_the_run_and_names_it() {
    let w = work().await;
    w.records(vec![effort("effort-1", "alpha", None, &w.project())])
        .await;
    // The stand-in gone from the only folder the finder searches.
    std::fs::remove_file(w.folder("commands").join("work")).unwrap();
    let ended = w.carried("finish", "effort-1", json!({})).await;
    assert_eq!(
        (ended.state, ended.error.as_deref()),
        (RunState::Failed, Some("needs Work (work): not installed"))
    );
    assert_eq!(w.args(), None);
}

#[tokio::test]
async fn a_command_line_over_its_bound_runs_nothing() {
    let w = work().await;
    let long_root = format!("/{}", "d".repeat(4096));
    w.records(vec![
        effort("effort-1", "alpha", None, &w.project()),
        effort("effort-7", "alpha", None, &long_root),
    ])
    .await;
    // Five arguments of 64 KiB: 320 KiB together.
    let note = "x".repeat(64 * 1024);
    let ended = w
        .carried("repeat", "effort-1", json!({ "note": note }))
        .await;
    assert_eq!(
        (ended.state, ended.error.as_deref(), &ended.plan),
        (
            RunState::Failed,
            Some("the command's arguments are over 256 KiB together; nothing was run"),
            &None
        )
    );
    // A directory of 4097 bytes.
    let ended = w.carried("finish", "effort-7", json!({})).await;
    assert_eq!(
        (ended.state, ended.error.as_deref(), &ended.plan),
        (
            RunState::Failed,
            Some("the command's directory is over 4096 bytes; nothing was run"),
            &None
        )
    );
    assert_eq!(w.args(), None);
    // One argument of 64 KiB is within the bound.
    let ended = w
        .carried("repeat", "effort-1", json!({ "note": "short" }))
        .await;
    assert_eq!(ended.state, RunState::Done);
    assert_eq!(w.args(), Some(vec!["short".to_owned(); 5]));
}

#[tokio::test]
async fn what_the_command_prints_of_its_secret_reaches_no_run_event_status_or_log() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("daemon.db");
    let w = work_on(Store::open(&path).await.unwrap()).await;
    let project = w.project();
    w.records(vec![
        effort("leak", "leak", None, &project),
        effort("escaped", "escaped", None, &project),
        effort("quiet", "unlogged-area-r8", None, &project),
    ])
    .await;
    let mut seen = Vec::new();
    for target in ["leak", "escaped"] {
        let ended = w.carried("finish", target, json!({})).await;
        assert_eq!(ended.state, RunState::Done, "{target}");
        assert_eq!(
            ended.outcome.as_ref().unwrap().message.as_deref(),
            Some("token [secret]"),
            "{target}"
        );
        seen.push(format!("{ended:?}"));
    }
    let quiet = w.carried("finish", "quiet", json!({})).await;
    assert_eq!(quiet.state, RunState::Done);

    // A secret that does not resolve: named by its key, and nothing runs.
    w.args();
    w.secrets.missing.store(true, Ordering::SeqCst);
    let ended = w.carried("finish", "leak", json!({})).await;
    w.secrets.missing.store(false, Ordering::SeqCst);
    assert_eq!(
        (ended.state, ended.error.as_deref()),
        (
            RunState::Failed,
            Some("the command's secret token did not resolve")
        )
    );
    assert_eq!(w.args(), None);

    {
        let mut events = w.events.lock().unwrap();
        while let Ok(event) = events.try_recv() {
            seen.push(format!("{:?}", event.kind));
        }
    }
    seen.push(format!(
        "{:?} {:?}",
        w.manager.list().await,
        w.manager.catalog().await
    ));
    let mut conn = SqliteConnection::connect_with(&SqliteConnectOptions::new().filename(&path))
        .await
        .unwrap();
    let stored: Vec<String> = sqlx::query_scalar("SELECT run_json FROM action_runs")
        .fetch_all(&mut conn)
        .await
        .unwrap();
    conn.close().await.unwrap();
    assert_eq!(stored.len(), 4);
    seen.extend(stored);
    let log = logged();
    seen.push(log.clone());
    for text in &seen {
        for secret in [
            WORK_TOKEN,
            "w0rk\\/5ecret-action-value",
            "5ecret-action-value",
        ] {
            assert!(!text.contains(secret), "{secret} in {text}");
        }
    }
    // The log names a run by its id, never its arguments, its folder or
    // what the command printed.
    assert!(log.contains(&quiet.id.to_string()), "the run is logged");
    for unlogged in ["unlogged-area-r8", project.as_str()] {
        assert!(!log.contains(unlogged), "{unlogged} is in the log");
    }
}

impl Work {
    /// Until each of `runs` is `running`; at most 10 seconds.
    async fn until_running(&self, runs: &[ActionRun]) {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        loop {
            let mut running = 0;
            for run in runs {
                if self.read(run).await.state == RunState::Running {
                    running += 1;
                }
            }
            if running == runs.len() {
                return;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "{running} of {} running",
                runs.len()
            );
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    /// Four runs of `finish` that hold their plugin's four places until
    /// [`Self::release`], and a fifth on `target` that waits for a place.
    async fn four_held_and(&self, target: &str) -> (Vec<ActionRun>, ActionRun) {
        let mut held = Vec::new();
        for n in 1..=4 {
            held.push(self.start("finish", &format!("hold-{n}"), json!({})).await);
        }
        self.until_running(&held).await;
        let waiting = self.start("finish", target, json!({})).await;
        assert_eq!(
            (waiting.state, waiting.approved_at.is_some()),
            (RunState::Proposed, true),
            "approved, waiting for a place"
        );
        (held, waiting)
    }

    /// The four held runs go on to their end, and then the fifth gets its
    /// place: every run settled.
    async fn release(&self, held: &[ActionRun]) {
        let release = self.folder("out").join("release");
        std::fs::write(&release, b"").unwrap();
        self.manager.settle_runs().await;
        std::fs::remove_file(&release).unwrap();
        for run in held {
            assert_eq!(self.read(run).await.state, RunState::Done);
        }
    }
}

/// `work`'s four records that hold their places, and `effort-5`.
fn held_records(project: &str) -> Vec<Item> {
    let mut records: Vec<Item> = (1..=4)
        .map(|n| effort(&format!("hold-{n}"), "hold", None, project))
        .collect();
    records.push(effort("effort-5", "alpha", None, project));
    records
}

#[tokio::test]
async fn what_changed_while_a_command_run_waited_for_a_place_runs_nothing() {
    let w = work().await;
    let project = w.project();
    w.records(held_records(&project)).await;

    // The plugin turned off while the fifth waited.
    let (held, waiting) = w.four_held_and("effort-5").await;
    w.manager.set_enabled("work", false).await.unwrap();
    w.release(&held).await;
    let ended = w.read(&waiting).await;
    assert_eq!(
        (ended.state, ended.error.as_deref()),
        (
            RunState::Cancelled,
            Some("the plugin was turned off before the run started; nothing was run")
        )
    );
    w.manager.set_enabled("work", true).await.unwrap();

    // Its record no longer stored when the fifth, a local run, got its
    // place.
    let (held, waiting) = w.four_held_and("effort-5").await;
    let mut records = held_records(&project);
    records.pop();
    w.records(records).await;
    w.release(&held).await;
    let ended = w.read(&waiting).await;
    assert_eq!(
        (ended.state, ended.error.as_deref()),
        (
            RunState::Failed,
            Some("the record is no longer stored; nothing was run")
        )
    );
}

#[tokio::test]
async fn a_command_run_waiting_when_its_plugin_is_disabled_runs_nothing() {
    // A call of one second at most: a slow sync no longer bricks the plugin,
    // while disabling the plugin while a fifth run waits cancels it cleanly.
    let w = work_limited(
        Store::open_in_memory().await.unwrap(),
        Duration::from_secs(1),
    )
    .await;
    let project = w.project();

    w.records(held_records(&project)).await;
    let (held, waiting) = w.four_held_and("effort-5").await;
    w.efforts.slow.store(true, Ordering::SeqCst);
    w.records(held_records(&project)).await;
    assert_eq!(
        w.manager.get("work").await.unwrap().state,
        PluginState::Ready
    );
    w.manager.set_enabled("work", false).await.unwrap();
    w.release(&held).await;
    let ended = w.read(&waiting).await;
    assert_eq!(
        (ended.state, ended.error.as_deref()),
        (
            RunState::Cancelled,
            Some("the plugin was turned off before the run started; nothing was run")
        )
    );
}

#[tokio::test]
async fn a_plugin_turned_off_while_the_commands_secret_resolved_runs_nothing() {
    let w = work().await;
    w.records(vec![effort("effort-1", "alpha", None, &w.project())])
        .await;
    w.manager.run_due().await;
    let syncs = w.syncs();
    w.secrets.holding.send_replace(true);
    let run = w.start("finish", "effort-1", json!({})).await;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    while w.secrets.held_gets.load(Ordering::SeqCst) == 0 {
        assert!(
            tokio::time::Instant::now() < deadline,
            "no secret asked for"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    w.manager.set_enabled("work", false).await.unwrap();
    w.secrets.holding.send_replace(false);
    w.manager.settle_runs().await;
    let ended = w.read(&run).await;
    assert_eq!(
        (ended.state, ended.error.as_deref()),
        (
            RunState::Failed,
            Some("the plugin was turned off or stopped before the command ran; nothing was run")
        )
    );
    assert_eq!(w.args(), None, "the command ran");
    w.manager.run_due().await;
    assert_eq!(w.syncs(), syncs, "nothing ran, so no sync");
}

#[tokio::test]
async fn the_actions_time_limit_and_the_output_bound_reach_the_command_and_a_sync_follows() {
    let w = work().await;
    let project = w.project();
    w.records(vec![
        effort("slow", "slow", None, &project),
        effort("flood", "flood", None, &project),
    ])
    .await;
    // `brief` may take one second; the stand-in would take five.
    w.manager.run_due().await;
    let syncs = w.syncs();
    let started = std::time::Instant::now();
    let ended = w.carried("brief", "slow", json!({})).await;
    assert_eq!(
        (ended.state, ended.error.as_deref()),
        (RunState::Failed, Some("the command did not finish in time"))
    );
    assert!(
        started.elapsed() < Duration::from_secs(4),
        "{:?}",
        started.elapsed()
    );
    w.manager.run_due().await;
    assert_eq!(w.syncs(), syncs + 1, "it started: a sync was asked for");

    // More than 256 KiB of output.
    let syncs = w.syncs();
    let ended = w.carried("finish", "flood", json!({})).await;
    assert_eq!(
        (ended.state, ended.error.as_deref()),
        (
            RunState::Failed,
            Some("the command printed more than 256 KiB")
        )
    );
    w.manager.run_due().await;
    assert_eq!(w.syncs(), syncs + 1, "it started: a sync was asked for");
}

#[tokio::test]
async fn a_command_that_did_not_start_asks_for_no_sync() {
    let w = work().await;
    let nowhere = w.folder("nowhere").display().to_string();
    w.records(vec![
        effort("effort-1", "alpha", None, &w.project()),
        effort("nowhere", "alpha", None, &nowhere),
    ])
    .await;
    w.manager.run_due().await;
    let syncs = w.syncs();
    // A folder that is not there: it could not be started.
    let ended = w.carried("finish", "nowhere", json!({})).await;
    assert_eq!(
        (ended.state, ended.error.as_deref()),
        (RunState::Failed, Some("the command could not be started"))
    );
    assert_eq!(w.args(), None);
    // A secret that does not resolve.
    w.secrets.missing.store(true, Ordering::SeqCst);
    let ended = w.carried("finish", "effort-1", json!({})).await;
    w.secrets.missing.store(false, Ordering::SeqCst);
    assert_eq!(
        ended.error.as_deref(),
        Some("the command's secret token did not resolve")
    );
    // The command gone from its folder.
    std::fs::remove_file(w.folder("commands").join("work")).unwrap();
    let ended = w.carried("finish", "effort-1", json!({})).await;
    assert_eq!(
        ended.error.as_deref(),
        Some("needs Work (work): not installed")
    );
    assert_eq!(w.args(), None);
    w.manager.run_due().await;
    assert_eq!(w.syncs(), syncs, "nothing started, so no sync");
}

// ---------------------------------------------------------------- the routes

/// The daemon's token in the router's tests.
const DAEMON_TOKEN: &str = "test-daemon-token";
/// What a refused request sends, in a value, an id or a body: no answer
/// and no log line holds it.
const SENT: &str = "zq-sent-value";
const PLAN_CHANGED: &str =
    "the plan is not the one shown: read the run again and approve what it shows";
const NOT_APPROVABLE: &str = "only a run that awaits a decision can be approved: a proposed run \
                              not yet approved, or a run in conflict that holds a new plan";
const NOT_CANCELLABLE: &str = "only a run that has not started can be cancelled";
const IN_PROGRESS: &str = "a run of this action on one of these records has not ended";
const NAME_EACH_RUN: &str = "name each run to approve with its plan's digest";
const START_BODY: &str =
    r#"the body must be {"resource": "<kind>", "targets": ["<record id>", ...], "inputs": {...}}"#;

/// The daemon's routes over a fixture's manager, behind its token, in an
/// `AppState` built as `plugin_api.rs` builds one: its other services have
/// a scratch home and a scripted harness that no route here calls.
struct Api {
    state: AppState,
    _home: TempDir,
}

fn api(fx: &Fx) -> Api {
    api_on(&fx.store, &fx.bus, &fx.manager)
}

/// [`api`] over `manager`, its store and a bus.
fn api_on(store: &Store, bus: &EventBus, manager: &PluginManager) -> Api {
    let home = TempDir::new().unwrap();
    let paths = Paths {
        home: home.path().join("home"),
    };
    paths.ensure_dirs().unwrap();
    let deltas = DeltaHub::new();
    let tasks = TaskScope::new();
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
    Api {
        state: AppState {
            service,
            intents,
            feedback,
            bus: bus.clone(),
            deltas,
            store: store.clone(),
            plugins: manager.clone(),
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
        },
        _home: home,
    }
}

/// `method uri` with the daemon's token and `body` as it is.
fn request(method: Method, uri: &str, body: Option<String>) -> axum::http::Request<Body> {
    axum::http::Request::builder()
        .method(method)
        .uri(uri)
        .header(header::HOST, "127.0.0.1")
        .header(header::AUTHORIZATION, format!("Bearer {DAEMON_TOKEN}"))
        .header(header::CONTENT_TYPE, "application/json")
        .body(body.map_or_else(Body::empty, Body::from))
        .unwrap()
}

impl Api {
    /// The answer's status, and its JSON (a text that is not JSON as a
    /// string).
    async fn send(&self, method: Method, uri: &str, body: Option<String>) -> (u16, Value) {
        let answer = router(self.state.clone())
            .oneshot(request(method, uri, body))
            .await
            .unwrap();
        let status = answer.status().as_u16();
        let bytes = axum::body::to_bytes(answer.into_body(), usize::MAX)
            .await
            .unwrap();
        let text = String::from_utf8_lossy(&bytes).into_owned();
        (
            status,
            serde_json::from_str(&text).unwrap_or(Value::String(text)),
        )
    }

    async fn post(&self, uri: &str, body: Value) -> (u16, Value) {
        self.send(Method::POST, uri, Some(body.to_string())).await
    }

    /// `POST uri` with no body.
    async fn post_empty(&self, uri: &str) -> (u16, Value) {
        self.send(Method::POST, uri, None).await
    }

    /// `GET uri`, which must answer 200: its JSON.
    async fn read(&self, uri: &str) -> Value {
        let (status, body) = self.send(Method::GET, uri, None).await;
        assert_eq!(status, 200, "{uri}: {body}");
        body
    }

    /// The one run a start of `action` on `target` made, through the route.
    async fn start(&self, action: &str, target: &str, text: &str) -> Value {
        let (status, batch) = self
            .post(
                &format!("/v1/plugins/fixture/actions/{action}/runs"),
                json!({"targets": [target], "inputs": {"text": text}}),
            )
            .await;
        assert_eq!(status, 200, "{batch}");
        assert_eq!(batch["runs"].as_array().unwrap().len(), 1, "{batch}");
        batch["runs"][0].clone()
    }
}

/// A request to a route (its method, path and body) and the refusal it
/// gets: its status, error code and message.
type Refused = (
    Method,
    String,
    Option<Value>,
    (u16, &'static str, &'static str),
);

/// An answer's status, error code and message.
fn refusal(answer: &(u16, Value)) -> (u16, &str, &str) {
    let (status, body) = answer;
    (
        *status,
        body["error"].as_str().unwrap_or_default(),
        body["message"].as_str().unwrap_or_default(),
    )
}

/// The ids of a listing's runs, in its order.
fn ids_of(listing: &Value) -> Vec<String> {
    listing
        .as_array()
        .unwrap()
        .iter()
        .map(|run| run["id"].as_str().unwrap().to_owned())
        .collect()
}

/// The run `id` once `done` holds for it, read every 10 ms for at most 10
/// seconds.
async fn until_run(fx: &Fx, id: ActionRunId, what: &str, done: impl Fn(&ActionRun) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if let Ok(run) = fx.manager.action_run(id).await {
            if done(&run) {
                return;
            }
        }
        assert!(Instant::now() < deadline, "gave up waiting until {what}");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

#[tokio::test]
async fn the_run_routes_answer_with_runs_and_their_refusals() {
    let fx = fixture().await;
    let api = api(&fx);
    fx.events();
    let (status, batch) = api
        .post(
            "/v1/plugins/fixture/actions/checked-note/runs",
            json!({"resource": "items", "targets": ["item-1"], "inputs": {"text": "zq-input-text"}}),
        )
        .await;
    assert_eq!(status, 200, "{batch}");
    assert_eq!(batch["runs"].as_array().unwrap().len(), 1);
    let run = &batch["runs"][0];
    assert_eq!(run["batch_id"], batch["id"]);
    assert_eq!(
        (run["state"].as_str(), run["awaits_decision"].as_bool()),
        (Some("proposed"), Some(true))
    );
    // The plan as shown: the test's own server, and the credential by its
    // header and the key of its secret, never a value.
    let shown = &run["plan"]["requests"][0];
    assert_eq!(shown["host"], fx.server.host());
    assert_eq!(
        shown["credential"],
        json!({"header": "Authorization", "secrets": ["token"]})
    );
    assert!(run["plan_digest"].as_str().is_some_and(|d| d.len() == 64));
    let id = run["id"].as_str().unwrap();
    assert!(run.get("inputs").is_none(), "{run}");
    // Only the run read alone carries its inputs.
    let read = api.read(&format!("/v1/action-runs/{id}")).await;
    assert_eq!(read["inputs"], json!({"text": "zq-input-text"}));
    let listed = api
        .read("/v1/action-runs?approved=false&plugin=fixture&action=checked-note&target=item-1")
        .await;
    assert_eq!(ids_of(&listed), [id]);
    // A record is named whole: its plugin, its resource and its id.
    let of_record = api
        .read("/v1/action-runs?plugin=fixture&resource=items&target=item-1")
        .await;
    assert_eq!(ids_of(&of_record), [id]);
    let of_another = api
        .read("/v1/action-runs?plugin=fixture&resource=other&target=item-1")
        .await;
    assert!(ids_of(&of_another).is_empty(), "{of_another}");
    assert!(listed[0].get("inputs").is_none(), "{listed}");
    // Its event is the run without its inputs.
    let announced = fx.announced();
    assert_eq!(announced.len(), 1);
    assert_eq!(
        (announced[0].id.to_string().as_str(), &announced[0].inputs),
        (id, &None)
    );

    // An approval names the plan's digest: none, one that is not a string,
    // or a body that is not an object approves nothing.
    let approve = format!("/v1/action-runs/{id}/approve");
    for body in [
        json!({}),
        json!({"plan_digest": null}),
        json!({"plan_digest": 7}),
        json!([run["plan_digest"]]),
    ] {
        let answer = api.post(&approve, body.clone()).await;
        assert_eq!(
            refusal(&answer),
            (409, "plan_changed", PLAN_CHANGED),
            "{body}"
        );
    }
    let (status, approved) = api
        .post(&approve, json!({"plan_digest": run["plan_digest"]}))
        .await;
    assert_eq!(status, 200, "{approved}");
    assert_eq!(
        (
            approved["state"].as_str(),
            approved["awaits_decision"].as_bool(),
            approved["approved_by"].as_str()
        ),
        (Some("proposed"), Some(false), Some("user"))
    );
    assert!(approved["approved_at"].is_string(), "{approved}");
    assert!(approved.get("inputs").is_none(), "{approved}");
    fx.manager.settle_runs().await;
    let done = api.read(&format!("/v1/action-runs/{id}")).await;
    assert_eq!(
        (done["state"].as_str(), done["requests_sent"].as_u64()),
        (Some("done"), Some(1))
    );
    assert_eq!(fx.server.posts().len(), 1);

    // Ended, it cannot be cancelled or approved again.
    let answer = api
        .post_empty(&format!("/v1/action-runs/{id}/cancel"))
        .await;
    assert_eq!(refusal(&answer), (409, "not_cancellable", NOT_CANCELLABLE));
    let answer = api
        .post(&approve, json!({"plan_digest": run["plan_digest"]}))
        .await;
    assert_eq!(refusal(&answer), (409, "not_approvable", NOT_APPROVABLE));
    // By its approval and its state.
    let awaiting = api.read("/v1/action-runs?approved=false").await;
    assert!(ids_of(&awaiting).is_empty(), "{awaiting}");
    let done = api.read("/v1/action-runs?approved=true&state=done").await;
    assert_eq!(ids_of(&done), [id]);
    assert!(
        !logged().contains("zq-input-text"),
        "no log line holds an input"
    );
}

#[tokio::test]
async fn each_refusal_of_the_run_routes_is_its_code_and_sentence_quoting_nothing_sent() {
    let mut fx = fixture().await;
    let api = api(&fx);
    let proposed = api.start("note", "item-1", "x").await;
    let refused = api.start("refuse", "item-2", "x").await;
    assert_eq!(refused["state"], "refused");
    let (run, digest) = (
        proposed["id"].as_str().unwrap(),
        proposed["plan_digest"].as_str().unwrap(),
    );
    let batch = proposed["batch_id"].as_str().unwrap();
    let (unknown, unknown_batch) = (ActionRunId::new(), ActionBatchId::new());
    let start = |action: &str| format!("/v1/plugins/fixture/actions/{action}/runs");
    let note = start("note");
    let body = |targets: Value, inputs: Value| Some(json!({"targets": targets, "inputs": inputs}));
    let text = || json!({"text": "x"});
    let long = format!("{SENT}{}", "x".repeat(4096));
    let (post, get) = (Method::POST, Method::GET);
    let cases: Vec<Refused> = vec![
        // Starting.
        (
            post.clone(),
            format!("/v1/plugins/{SENT}/actions/note/runs"),
            body(json!(["item-3"]), text()),
            (404, "plugin_not_found", "no such plugin"),
        ),
        (
            post.clone(),
            start(SENT),
            body(json!(["item-3"]), text()),
            (
                404,
                "action_not_found",
                "the plugin declares no such action",
            ),
        ),
        (
            post.clone(),
            note.clone(),
            body(json!([SENT, SENT]), text()),
            (400, "invalid_targets", "a record is named twice"),
        ),
        (
            post.clone(),
            note.clone(),
            body(json!([SENT]), text()),
            (
                404,
                "record_not_found",
                "the plugin has no stored record with that id",
            ),
        ),
        (
            post.clone(),
            note.clone(),
            body(json!(["item-3"]), json!({})),
            (400, "invalid_inputs", "input \"text\" is required"),
        ),
        (
            post.clone(),
            note.clone(),
            body(json!(["item-3"]), json!({"text": "x", SENT: SENT})),
            (
                400,
                "invalid_inputs",
                "an input is not one this action takes",
            ),
        ),
        (
            post.clone(),
            note.clone(),
            body(json!(["item-1"]), json!({"text": SENT})),
            (409, "action_in_progress", IN_PROGRESS),
        ),
        (
            post.clone(),
            note.clone(),
            Some(json!({"targets": SENT})),
            (400, "bad_request", START_BODY),
        ),
        (
            post.clone(),
            note.clone(),
            Some(json!([SENT])),
            (400, "bad_request", START_BODY),
        ),
        // A member a start does not have: read exactly, never as a start
        // with the default in the place of what was mistyped.
        (
            post.clone(),
            note.clone(),
            Some(json!({"targets": ["item-3"], "input": {"text": SENT}})),
            (400, "bad_request", START_BODY),
        ),
        (
            post.clone(),
            note.clone(),
            Some(json!({"target": [SENT], "inputs": {"text": "n"}})),
            (400, "bad_request", START_BODY),
        ),
        // Approving a run.
        (
            post.clone(),
            format!("/v1/action-runs/{SENT}/approve"),
            Some(json!({"plan_digest": digest})),
            (400, "bad_request", "invalid action run id"),
        ),
        (
            post.clone(),
            format!("/v1/action-runs/{unknown}/approve"),
            Some(json!({"plan_digest": digest})),
            (404, "action_run_not_found", "no such action run"),
        ),
        (
            post.clone(),
            format!(
                "/v1/action-runs/{}/approve",
                refused["id"].as_str().unwrap()
            ),
            Some(json!({"plan_digest": SENT})),
            (409, "not_approvable", NOT_APPROVABLE),
        ),
        (
            post.clone(),
            format!("/v1/action-runs/{run}/approve"),
            Some(json!({"plan_digest": SENT})),
            (409, "plan_changed", PLAN_CHANGED),
        ),
        // Cancelling and reading a run.
        (
            post.clone(),
            format!("/v1/action-runs/{SENT}/cancel"),
            None,
            (400, "bad_request", "invalid action run id"),
        ),
        (
            post.clone(),
            format!("/v1/action-runs/{unknown}/cancel"),
            None,
            (404, "action_run_not_found", "no such action run"),
        ),
        (
            post.clone(),
            format!("/v1/action-runs/{}/cancel", refused["id"].as_str().unwrap()),
            None,
            (409, "not_cancellable", NOT_CANCELLABLE),
        ),
        (
            get.clone(),
            format!("/v1/action-runs/{SENT}"),
            None,
            (400, "bad_request", "invalid action run id"),
        ),
        (
            get.clone(),
            format!("/v1/action-runs/{unknown}"),
            None,
            (404, "action_run_not_found", "no such action run"),
        ),
        // A batch.
        (
            post.clone(),
            format!("/v1/action-batches/{SENT}/approve"),
            Some(json!({"runs": [{"id": run, "plan_digest": digest}]})),
            (400, "bad_request", "invalid action batch id"),
        ),
        (
            post.clone(),
            format!("/v1/action-batches/{unknown_batch}/approve"),
            Some(json!({"runs": [{"id": run, "plan_digest": digest}]})),
            (
                404,
                "action_batch_not_found",
                "no such batch of action runs",
            ),
        ),
        (
            post.clone(),
            format!("/v1/action-batches/{batch}/approve"),
            Some(json!({"runs": []})),
            (400, "bad_request", NAME_EACH_RUN),
        ),
        (
            post.clone(),
            format!("/v1/action-batches/{batch}/approve"),
            Some(json!({"runs": [{"id": SENT, "plan_digest": digest}]})),
            (400, "bad_request", NAME_EACH_RUN),
        ),
        (
            post.clone(),
            format!("/v1/action-batches/{batch}/approve"),
            Some(json!({"runs": [{"id": run}]})),
            (400, "bad_request", NAME_EACH_RUN),
        ),
        (
            post.clone(),
            format!("/v1/action-batches/{batch}/approve"),
            Some(json!([{"id": run, "plan_digest": digest}])),
            (400, "bad_request", NAME_EACH_RUN),
        ),
        (
            post.clone(),
            format!("/v1/action-batches/{batch}/approve"),
            Some(json!({"runs": [{"id": refused["id"], "plan_digest": digest}]})),
            (400, "bad_request", "a run named is not of this batch"),
        ),
        (
            post.clone(),
            format!("/v1/action-batches/{batch}/approve"),
            Some(json!({"runs": [{"id": run, "plan_digest": SENT}]})),
            (409, "plan_changed", PLAN_CHANGED),
        ),
        (
            post.clone(),
            format!("/v1/action-batches/{SENT}/cancel"),
            None,
            (400, "bad_request", "invalid action batch id"),
        ),
        (
            post.clone(),
            format!("/v1/action-batches/{unknown_batch}/cancel"),
            None,
            (
                404,
                "action_batch_not_found",
                "no such batch of action runs",
            ),
        ),
        // The listing.
        (
            get.clone(),
            "/v1/action-runs?state=Proposed".to_owned(),
            None,
            (400, "bad_request", "unknown run state"),
        ),
        (
            get.clone(),
            format!("/v1/action-runs?state={SENT}"),
            None,
            (400, "bad_request", "unknown run state"),
        ),
        (
            get.clone(),
            "/v1/action-runs?approved=yes".to_owned(),
            None,
            (400, "bad_request", "approved must be true or false"),
        ),
        (
            get.clone(),
            format!("/v1/action-runs?approved={SENT}"),
            None,
            (400, "bad_request", "approved must be true or false"),
        ),
        (
            get.clone(),
            format!("/v1/action-runs?batch={SENT}"),
            None,
            (400, "bad_request", "invalid action batch id"),
        ),
        (
            get.clone(),
            format!("/v1/action-runs?before={SENT}"),
            None,
            (400, "bad_request", "invalid action run id"),
        ),
        (
            get.clone(),
            format!("/v1/action-runs?before={unknown}"),
            None,
            (404, "action_run_not_found", "no such action run"),
        ),
        (
            get.clone(),
            format!("/v1/action-runs?target={long}"),
            None,
            (
                400,
                "bad_request",
                "a value of the query is longer than 4 KiB",
            ),
        ),
        (
            get.clone(),
            format!("/v1/action-runs?plugin=fixture&{SENT}={long}"),
            None,
            (
                400,
                "bad_request",
                "a value of the query is longer than 4 KiB",
            ),
        ),
        (
            get.clone(),
            format!("/v1/action-runs?limit={SENT}"),
            None,
            (400, "bad_request", "limit must be a whole number"),
        ),
        (
            get.clone(),
            format!("/v1/action-runs?plugin=fixture&plugin={SENT}"),
            None,
            (400, "bad_request", "a key of the query is given twice"),
        ),
        (
            get.clone(),
            format!("/v1/action-runs?resource=items&resource={SENT}"),
            None,
            (400, "bad_request", "a key of the query is given twice"),
        ),
        (
            get.clone(),
            format!("/v1/action-runs?resource={long}"),
            None,
            (
                400,
                "bad_request",
                "a value of the query is longer than 4 KiB",
            ),
        ),
    ];
    for (method, uri, body, want) in cases {
        let answer = api
            .send(method.clone(), &uri, body.map(|b| b.to_string()))
            .await;
        assert_eq!(refusal(&answer), want, "{method} {uri}");
        assert!(
            !answer.1.to_string().contains(SENT),
            "{method} {uri}: {}",
            answer.1
        );
    }

    // A body that is not JSON, as every route refuses one; and one over
    // the API's limit on a body (1 MiB), 413 before it is read.
    let bodied = [
        note.clone(),
        format!("/v1/action-runs/{run}/approve"),
        format!("/v1/action-batches/{batch}/approve"),
    ];
    for uri in &bodied {
        let answer = api
            .send(Method::POST, uri, Some(format!("not JSON {SENT}")))
            .await;
        let (status, code, message) = refusal(&answer);
        assert_eq!((status, code), (400, "bad_request"), "{uri}");
        assert!(message.starts_with("invalid JSON: "), "{uri}: {message}");
        assert!(!message.contains(SENT), "{uri}: {message}");
        let over = format!(r#"{{"plan_digest": "{SENT}{}"}}"#, "x".repeat(1024 * 1024));
        let (status, answer) = api.send(Method::POST, uri, Some(over)).await;
        assert_eq!(status, 413, "{uri}: {answer}");
        assert!(!answer.to_string().contains(SENT), "{uri}");
    }

    // The plugin turned off: a start, and an approval of what it showed.
    fx.manager.set_enabled("fixture", false).await.unwrap();
    let disabled = (
        409,
        "plugin_disabled",
        "the plugin is disabled or cannot run",
    );
    let answer = api
        .post(&note, json!({"targets": ["item-3"], "inputs": text()}))
        .await;
    assert_eq!(refusal(&answer), disabled);
    let answer = api
        .post(
            &format!("/v1/action-runs/{run}/approve"),
            json!({"plan_digest": digest}),
        )
        .await;
    assert_eq!(refusal(&answer), disabled);
    fx.manager.set_enabled("fixture", true).await.unwrap();

    assert!(fx.server.posts().is_empty(), "nothing was sent");
    assert_eq!(fx.runs().await.len(), 2, "no refusal stored a run");
    let stored = fx.manager.action_run(run.parse().unwrap()).await.unwrap();
    assert_eq!(
        (stored.approved_at, stored.awaits_decision),
        (None, true),
        "nothing was approved"
    );
    assert!(!logged().contains(SENT), "no log line holds what was sent");

    // Stored settings that no longer validate.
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
    let api = self::api(&fx);
    let answer = api
        .post(&note, json!({"targets": ["item-3"], "inputs": text()}))
        .await;
    let (status, code, message) = refusal(&answer);
    assert_eq!((status, code), (400, "invalid_settings"), "{}", answer.1);
    assert!(!message.is_empty());
}

#[tokio::test]
async fn a_listing_pages_with_before_until_a_page_is_empty_and_carries_no_inputs() {
    let fx = fixture().await;
    let api = api(&fx);
    let mut ids = Vec::new();
    for target in ["item-1", "item-2", "item-3"] {
        let run = api.start("note", target, "listed").await;
        ids.push(run["id"].as_str().unwrap().to_owned());
        // A later proposal for each.
        fx.advance(1);
    }
    // Newest first.
    ids.reverse();
    let all = api.read("/v1/action-runs?plugin=fixture&action=note").await;
    assert_eq!(ids_of(&all), ids);
    // Before the second of three: the third.
    let before = api
        .read(&format!("/v1/action-runs?before={}", ids[1]))
        .await;
    assert_eq!(ids_of(&before), [ids[2].clone()]);
    // A page of one at a time, until a page comes back empty.
    let (mut paged, mut last) = (Vec::new(), None::<String>);
    loop {
        let uri = match &last {
            Some(id) => format!("/v1/action-runs?limit=1&before={id}"),
            None => "/v1/action-runs?limit=1".to_owned(),
        };
        let page = api.read(&uri).await;
        let page = page.as_array().unwrap();
        assert!(page.len() <= 1);
        assert!(page.iter().all(|run| run.get("inputs").is_none()));
        let Some(run) = page.last() else { break };
        last = Some(run["id"].as_str().unwrap().to_owned());
        paged.push(last.clone().unwrap());
        assert!(paged.len() <= ids.len(), "{paged:?}");
    }
    assert_eq!(paged, ids);
    // `limit` is clamped to 1 to 200; a key the listing does not know is
    // passed over; a run's batch lists it alone.
    assert_eq!(ids_of(&api.read("/v1/action-runs?limit=0").await).len(), 1);
    assert_eq!(
        ids_of(&api.read("/v1/action-runs?limit=1000&unknown=1").await),
        ids
    );
    let batch = api.read(&format!("/v1/action-runs/{}", ids[0])).await["batch_id"].clone();
    let by_batch = api
        .read(&format!(
            "/v1/action-runs?batch={}",
            batch.as_str().unwrap()
        ))
        .await;
    assert_eq!(ids_of(&by_batch), [ids[0].clone()]);
    let proposed = api.read("/v1/action-runs?state=proposed").await;
    assert_eq!(ids_of(&proposed), ids);
}

#[tokio::test]
async fn a_listing_reads_its_bounds_and_a_cancels_answer_carries_no_inputs() {
    let fx = fixture().await;
    let api = api(&fx);
    // A run cancelled through its route: answered without its inputs.
    let run = api.start("note", "item-1", "zq-input-text").await;
    let (status, cancelled) = api
        .post_empty(&format!(
            "/v1/action-runs/{}/cancel",
            run["id"].as_str().unwrap()
        ))
        .await;
    assert_eq!(status, 200, "{cancelled}");
    assert_eq!(cancelled["state"], "cancelled");
    assert!(cancelled.get("inputs").is_none(), "{cancelled}");

    // A value of the query of 4 KiB is read, and one byte more refused.
    let at_most = api
        .read(&format!("/v1/action-runs?target={}", "x".repeat(4096)))
        .await;
    assert!(ids_of(&at_most).is_empty(), "{at_most}");
    let over = api
        .send(
            Method::GET,
            &format!("/v1/action-runs?target={}", "x".repeat(4097)),
            None,
        )
        .await;
    assert_eq!(
        refusal(&over),
        (
            400,
            "bad_request",
            "a value of the query is longer than 4 KiB"
        )
    );

    // Without a limit, 50 runs; a limit of digits alone, however many, is
    // brought into 1 to 200; anything else is refused.
    let ended: Vec<RunRecord> = (0..55)
        .map(|n| stored_run(&format!("ended-{n}"), RunState::Done, false))
        .collect();
    fx.store.insert_action_runs(&ended).await.unwrap();
    assert_eq!(ids_of(&api.read("/v1/action-runs").await).len(), 50);
    for limit in ["4294967296", "99999999999999999999999999"] {
        let listed = api.read(&format!("/v1/action-runs?limit={limit}")).await;
        assert_eq!(ids_of(&listed).len(), 56, "{limit}");
    }
    for limit in ["", "+5", "-1", "5x", "1.0", "%205"] {
        let answer = api
            .send(Method::GET, &format!("/v1/action-runs?limit={limit}"), None)
            .await;
        assert_eq!(
            refusal(&answer),
            (400, "bad_request", "limit must be a whole number"),
            "{limit}"
        );
    }
}

#[tokio::test]
async fn a_local_runs_start_is_answered_proposed_and_approved() {
    let store = Store::open_in_memory().await.unwrap();
    let w = work_on(store.clone()).await;
    w.records(vec![effort("effort-1", "alpha", None, &w.project())])
        .await;
    let api = api_on(&store, &EventBus::new(16), &w.manager);
    let (status, batch) = api
        .post(
            "/v1/plugins/work/actions/finish/runs",
            json!({"targets": ["effort-1"], "inputs": {}}),
        )
        .await;
    assert_eq!(status, 200, "{batch}");
    let run = &batch["runs"][0];
    // Pressing it is the decision: approved as it is proposed, waiting for
    // a place or carried out already.
    assert_eq!(
        (
            run["state"].as_str(),
            run["awaits_decision"].as_bool(),
            run["approved_by"].as_str()
        ),
        (Some("proposed"), Some(false), Some("user"))
    );
    assert_eq!(run["approved_at"], run["proposed_at"], "{run}");
    assert!(run.get("inputs").is_none(), "{run}");
    w.manager.settle_runs().await;
}

#[tokio::test]
async fn a_batch_is_approved_only_for_the_runs_it_names_and_cancelled_where_not_started() {
    let fx = fixture().await;
    let api = api(&fx);
    let (status, batch) = api
        .post(
            "/v1/plugins/fixture/actions/note/runs",
            json!({"targets": ["item-1", "item-2", "item-3"], "inputs": {"text": "n"}}),
        )
        .await;
    assert_eq!(status, 200, "{batch}");
    let id = batch["id"].as_str().unwrap().to_owned();
    let runs = batch["runs"].as_array().unwrap().clone();
    assert_eq!(runs.len(), 3);
    let named: Vec<Value> = runs[..2]
        .iter()
        .map(|run| json!({"id": run["id"], "plan_digest": run["plan_digest"]}))
        .collect();
    fx.server.hold_posts();
    let approve = format!("/v1/action-batches/{id}/approve");
    let (status, approved) = api.post(&approve, json!({"runs": named})).await;
    assert_eq!(status, 200, "{approved}");
    assert_eq!(approved["id"], id.as_str());
    let state_of = |batch: &Value, run: &Value| {
        let found = batch["runs"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["id"] == run["id"])
            .unwrap()
            .clone();
        (
            found["approved_at"].is_string(),
            found["awaits_decision"].as_bool().unwrap(),
        )
    };
    assert_eq!(approved["runs"].as_array().unwrap().len(), 3);
    assert_eq!(state_of(&approved, &runs[0]), (true, false));
    assert_eq!(state_of(&approved, &runs[1]), (true, false));
    assert_eq!(state_of(&approved, &runs[2]), (false, true), "not named");
    // Both named are sending, held; the same approval again after a lost
    // answer approves nothing more.
    fx.server.wait_for_posts(2).await;
    let again = api.post(&approve, json!({"runs": named})).await;
    assert_eq!(refusal(&again), (409, "not_approvable", NOT_APPROVABLE));
    let (status, cancelled) = api
        .post_empty(&format!("/v1/action-batches/{id}/cancel"))
        .await;
    assert_eq!(status, 200, "{cancelled}");
    assert_eq!(cancelled["id"], id.as_str());
    // The states of a list of runs, sorted.
    let states = |runs: &Value| {
        let mut states: Vec<String> = runs
            .as_array()
            .unwrap()
            .iter()
            .map(|run| run["state"].as_str().unwrap().to_owned())
            .collect();
        states.sort();
        states
    };
    assert_eq!(
        states(&cancelled["runs"]),
        ["cancelled", "running", "running"]
    );
    // Neither of a batch's answers carries a run's inputs.
    for answer in [&batch, &approved, &cancelled] {
        let runs = answer["runs"].as_array().unwrap();
        assert!(
            runs.iter().all(|run| run.get("inputs").is_none()),
            "{answer}"
        );
    }
    fx.server.release_posts();
    fx.manager.settle_runs().await;
    let ended = api.read(&format!("/v1/action-runs?batch={id}")).await;
    assert_eq!(states(&ended), ["cancelled", "done", "done"]);
    assert_eq!(fx.server.posts().len(), 2, "only the runs named were sent");
}

#[tokio::test]
async fn the_route_answers_an_approval_repeated_after_a_lost_answer_and_sends_nothing_more() {
    let fx = fixture().await;
    let api = api(&fx);
    let run = api.start("checked-note", "item-1", "once").await;
    let approve = format!("/v1/action-runs/{}/approve", run["id"].as_str().unwrap());
    let shown = json!({"plan_digest": run["plan_digest"]});
    // Its answer lost, the client sends the same approval again, at once
    // and once the run has ended.
    assert_eq!(api.post(&approve, shown.clone()).await.0, 200);
    let again = api.post(&approve, shown.clone()).await;
    assert_eq!(refusal(&again), (409, "not_approvable", NOT_APPROVABLE));
    fx.manager.settle_runs().await;
    let again = api.post(&approve, shown).await;
    assert_eq!(refusal(&again), (409, "not_approvable", NOT_APPROVABLE));
    assert_eq!(fx.server.posts().len(), 1, "one POST in all");

    // A run that became a conflict: the same approval again names the plan
    // it replaced.
    let run = api.start("checked-note", "item-2", "once").await;
    let id = run["id"].as_str().unwrap();
    let approve = format!("/v1/action-runs/{id}/approve");
    let shown = json!({"plan_digest": run["plan_digest"]});
    fx.server.answer("GET", "/note", 200, "a newer version");
    assert_eq!(api.post(&approve, shown.clone()).await.0, 200);
    fx.manager.settle_runs().await;
    let conflict = api.read(&format!("/v1/action-runs/{id}")).await;
    assert_eq!(
        (
            conflict["state"].as_str(),
            conflict["awaits_decision"].as_bool()
        ),
        (Some("conflict"), Some(true))
    );
    assert_ne!(conflict["plan_digest"], run["plan_digest"]);
    let again = api.post(&approve, shown).await;
    assert_eq!(refusal(&again), (409, "plan_changed", PLAN_CHANGED));
    assert_eq!(fx.server.posts().len(), 1, "nothing more was sent");
    // The new plan, approved by its own digest, is sent once.
    let (status, _) = api
        .post(&approve, json!({"plan_digest": conflict["plan_digest"]}))
        .await;
    assert_eq!(status, 200);
    fx.manager.settle_runs().await;
    assert_eq!(
        api.read(&format!("/v1/action-runs/{id}")).await["state"],
        "done"
    );
    assert_eq!(fx.server.posts().len(), 2);
}

#[tokio::test]
async fn a_client_that_gives_up_after_its_request_changes_nothing() {
    let fx = fixture().await;
    let api = api(&fx);
    // A start whose plan takes 300 ms, its client gone at once.
    let pending = router(api.state.clone()).oneshot(request(
        Method::POST,
        "/v1/plugins/fixture/actions/slow-note/runs",
        Some(json!({"targets": ["item-1"], "inputs": {"text": "late"}}).to_string()),
    ));
    assert!(pending.now_or_never().is_none(), "it was still planning");
    let deadline = Instant::now() + Duration::from_secs(10);
    let stored = loop {
        if let Some(run) = fx
            .runs()
            .await
            .into_iter()
            .find(|r| r.action == "slow-note")
        {
            break run;
        }
        assert!(Instant::now() < deadline, "the start was never stored");
        tokio::time::sleep(Duration::from_millis(10)).await;
    };
    assert_eq!(
        (stored.state, stored.awaits_decision),
        (RunState::Proposed, true)
    );
    // Its record is held, as if the client had waited.
    let again = api
        .post(
            "/v1/plugins/fixture/actions/slow-note/runs",
            json!({"targets": ["item-1"], "inputs": {"text": "again"}}),
        )
        .await;
    assert_eq!(refusal(&again), (409, "action_in_progress", IN_PROGRESS));

    // An approval whose client is gone at once: recorded, and carried out.
    let run = fx.run_of("note", "item-2").await;
    let pending = router(api.state.clone()).oneshot(request(
        Method::POST,
        &format!("/v1/action-runs/{}/approve", run.id),
        Some(json!({"plan_digest": digest(&run)}).to_string()),
    ));
    assert!(pending.now_or_never().is_none(), "it was not yet approved");
    until_run(&fx, run.id, "the run is done", |r| {
        r.state == RunState::Done
    })
    .await;
    let done = read(&fx, &run).await;
    assert_eq!(
        (done.approved_by, done.requests_sent),
        (Some(Actor::User), 1)
    );
    assert_eq!(fx.server.posts().len(), 1);
}

// ---------------------------------------------------------------- time and the daemon's life

/// The inputs of every run the tests below put in a store, and of the run
/// they let expire: no log line and no event holds it.
const LEFT_INPUT: &str = "zq-left-input";

/// One `POST` of `n` to `url`, as a plan is sent.
fn posting(url: &str) -> PlanToSend {
    PlanToSend::Requests {
        plan: ActionPlan::new(
            "Note it",
            vec![HttpRequest::post(url).with_body(Some(b"n".to_vec()))],
        ),
    }
}

/// The command line `work <args>` run in `cwd`.
fn command_line(args: &[&str], cwd: &str) -> PlanToSend {
    PlanToSend::Command {
        program: "work".into(),
        args: args.iter().map(|arg| arg.to_string()).collect(),
        cwd: PathBuf::from(cwd),
    }
}

/// A run of `plugin`'s `action` on the record `target` of `resource`,
/// proposed at `at` and awaiting a decision, holding `plan`, as a stopped
/// daemon would have left it in the store; its inputs are [`LEFT_INPUT`].
fn left(
    plugin: &str,
    action: &str,
    resource: &str,
    target: &str,
    at: DateTime<Utc>,
    plan: PlanToSend,
) -> RunRecord {
    RunRecord {
        run: ActionRun {
            id: ActionRunId::new(),
            batch_id: ActionBatchId::new(),
            plugin_id: plugin.into(),
            action: action.into(),
            label: format!("Do {action}"),
            effect: "remote".into(),
            resource: Some(resource.into()),
            target: Some(RunTarget {
                id: target.into(),
                title: format!("Record {target}"),
            }),
            state: RunState::Proposed,
            awaits_decision: true,
            plan: None,
            plan_digest: None,
            proposed_by: Actor::User,
            proposed_at: at,
            approved_by: None,
            approved_at: None,
            requests_sent: 0,
            outcome: None,
            error: None,
            history: vec![RunStep {
                kind: StepKind::Proposed,
                at,
            }],
            updated_at: at,
            inputs: None,
        },
        inputs: json!({"text": LEFT_INPUT}),
        plan: Some(plan),
    }
}

/// `record` approved a second after its last change: waiting for a place.
fn approved(mut record: RunRecord) -> RunRecord {
    let run = &mut record.run;
    let at = run.updated_at + TimeDelta::seconds(1);
    run.awaits_decision = false;
    run.approved_by = Some(Actor::User);
    run.approved_at = Some(at);
    run.history.push(RunStep {
        kind: StepKind::Approved,
        at,
    });
    run.updated_at = at;
    record
}

/// `record` approved, then `running` with `sent` requests handed over.
fn running(record: RunRecord, sent: u32) -> RunRecord {
    let mut record = approved(record);
    let run = &mut record.run;
    let at = run.updated_at + TimeDelta::seconds(1);
    run.state = RunState::Running;
    run.requests_sent = sent;
    run.history.push(RunStep {
        kind: StepKind::Running,
        at,
    });
    run.updated_at = at;
    record
}

/// The sentence of a run that awaited a decision for 24 hours.
const NOT_APPROVED: &str = "not approved within 24 hours; nothing was sent";

#[tokio::test]
async fn a_run_awaiting_a_decision_for_24_hours_is_cancelled() {
    let fx = fixture().await;
    let run = fx
        .start("checked-note", &["item-1"], json!({"text": LEFT_INPUT}))
        .await
        .unwrap()
        .runs
        .remove(0);
    fx.events();
    fx.advance(24 * 3600 - 1);
    fx.manager.expire_runs_now().await;
    assert_eq!(read(&fx, &run).await.state, RunState::Proposed);
    assert!(fx.announced().is_empty(), "nothing changed");
    let at = fx.advance(1);
    fx.manager.expire_runs_now().await;
    let gone = read(&fx, &run).await;
    assert_eq!(
        (gone.state, gone.error.as_deref(), gone.awaits_decision),
        (RunState::Cancelled, Some(NOT_APPROVED), false)
    );
    assert_eq!(
        gone.history.last(),
        Some(&RunStep {
            kind: StepKind::Cancelled,
            at
        })
    );
    // Announced once, without its inputs; logged without them.
    let announced = fx.announced();
    assert_eq!(
        announced
            .iter()
            .map(|r| (r.id, r.state, r.inputs.is_none()))
            .collect::<Vec<_>>(),
        [(run.id, RunState::Cancelled, true)]
    );
    assert!(!logged().contains(LEFT_INPUT), "no log line holds an input");
    // It can no longer be approved, and its record is free again.
    assert!(matches!(
        fx.approve(&run).await,
        Err(ManagerError::NotApprovable)
    ));
    assert!(
        fx.start("checked-note", &["item-1"], json!({"text": "again"}))
            .await
            .is_ok(),
        "its record is free again"
    );
    assert!(fx.server.posts().is_empty());
}

#[tokio::test]
async fn an_approval_after_24_hours_is_refused_and_expires_the_run_without_a_sweep() {
    let fx = fixture().await;
    // Two proposals a second apart; no sweep is called below, and the
    // sweep's task first runs a minute of tokio's clock after the start.
    let late = fx.run_of("note", "item-1").await;
    fx.advance(1);
    let in_time = fx.run_of("note", "item-2").await;
    fx.events();
    let at = fx.advance(24 * 3600 - 1);
    // The first has awaited a decision for 24 hours: its approval is
    // refused, and it is expired right there, as the sweep would.
    assert!(matches!(
        fx.approve(&late).await,
        Err(ManagerError::NotApprovable)
    ));
    let gone = read(&fx, &late).await;
    assert_eq!(
        (
            gone.state,
            gone.error.as_deref(),
            gone.awaits_decision,
            gone.approved_at
        ),
        (RunState::Cancelled, Some(NOT_APPROVED), false, None)
    );
    assert_eq!(
        gone.history.last(),
        Some(&RunStep {
            kind: StepKind::Cancelled,
            at
        })
    );
    assert_eq!(
        fx.announced()
            .iter()
            .map(|r| (r.id, r.state, r.inputs.is_none()))
            .collect::<Vec<_>>(),
        [(late.id, RunState::Cancelled, true)]
    );
    // Its record is free again.
    let again = fx
        .start("note", &["item-1"], json!({"text": "again"}))
        .await
        .expect("its record is free again");
    fx.manager.cancel_batch(again.id).await.unwrap();
    // The second, a second short of its 24 hours, is approved and sent.
    fx.approve(&in_time).await.unwrap();
    fx.manager.settle_runs().await;
    assert_eq!(read(&fx, &in_time).await.state, RunState::Done);
    assert_eq!(fx.server.posts().len(), 1, "only the run in time was sent");

    // A batch's approval naming a run past its 24 hours approves none of
    // those it names, and that run is expired.
    let batch = fx
        .start("note", &["item-3", "item-4"], json!({"text": "n"}))
        .await
        .unwrap();
    fx.advance(24 * 3600);
    assert!(matches!(
        fx.manager
            .approve_batch(batch.id, &approvals(&batch.runs))
            .await,
        Err(ManagerError::NotApprovable)
    ));
    let after = fx.runs_of(batch.id).await;
    assert!(
        after.iter().all(|run| run.approved_at.is_none()),
        "{after:?}"
    );
    let named_first = on(&after, "item-3");
    assert_eq!(
        (named_first.state, named_first.error.as_deref()),
        (RunState::Cancelled, Some(NOT_APPROVED))
    );
    assert_eq!(fx.server.posts().len(), 1, "nothing more was sent");
}

#[tokio::test]
async fn only_a_run_that_awaits_a_decision_expires_a_conflict_from_when_it_became_one() {
    let fx = fixture().await;
    // A conflict: proposed now, approved ten hours later, and found changed
    // when its plan was asked for again.
    let conflict = fx.run_of("checked-note", "item-6").await;
    fx.advance(10 * 3600);
    fx.server.answer("GET", "/note", 200, "a newer version");
    fx.approve(&conflict).await.unwrap();
    fx.manager.settle_runs().await;
    let became = read(&fx, &conflict).await;
    assert_eq!(
        (became.state, became.awaits_decision),
        (RunState::Conflict, true)
    );
    // 34 hours after its proposal, a second short of a day after it became
    // a conflict: left.
    fx.advance(24 * 3600 - 1);
    fx.manager.expire_runs_now().await;
    assert_eq!(read(&fx, &conflict).await.state, RunState::Conflict);
    fx.advance(1);
    fx.manager.expire_runs_now().await;
    let gone = read(&fx, &conflict).await;
    assert_eq!(
        (gone.state, gone.error.as_deref(), gone.awaits_decision),
        (RunState::Cancelled, Some(NOT_APPROVED), false)
    );
    let again = fx
        .start("checked-note", &["item-6"], json!({"text": "again"}))
        .await
        .expect("its record is free again");
    fx.manager.cancel_batch(again.id).await.unwrap();

    // A conflict that awaits no decision, final, is left as it is; so is a
    // run approved and waiting for a place, however long it waits.
    let finished = stored_run("item-final", RunState::Conflict, false);
    fx.store
        .insert_action_runs(std::slice::from_ref(&finished))
        .await
        .unwrap();
    fx.server.hold_posts();
    let ids = ["item-1", "item-2", "item-3", "item-4", "item-5"];
    let batch = fx.start("note", &ids, json!({"text": "n"})).await.unwrap();
    fx.manager
        .approve_batch(batch.id, &approvals(&batch.runs))
        .await
        .unwrap();
    fx.server.wait_for_posts(4).await;
    let waiting = fx
        .runs_of(batch.id)
        .await
        .into_iter()
        .find(|run| run.state == RunState::Proposed)
        .expect("a fifth waits for a place");
    assert!(waiting.approved_at.is_some() && !waiting.awaits_decision);
    fx.advance(48 * 3600);
    fx.manager.expire_runs_now().await;
    let still = read(&fx, &waiting).await;
    assert_eq!((still.state, still.error), (RunState::Proposed, None));
    let kept = fx.manager.action_run(finished.run.id).await.unwrap();
    assert_eq!(
        (kept.state, kept.error.as_deref()),
        (RunState::Conflict, Some("the fixture saw a conflict"))
    );
    fx.server.release_posts();
    fx.manager.settle_runs().await;
    assert_eq!(
        fx.runs_of(batch.id)
            .await
            .iter()
            .filter(|run| run.state == RunState::Done)
            .count(),
        5
    );

    // A wall clock set back never expires a run early, nor fails: its wait
    // has not begun.
    let fresh = fx.run_of("checked-note", "item-6").await;
    fx.advance(-48 * 3600);
    fx.manager.expire_runs_now().await;
    assert_eq!(read(&fx, &fresh).await.state, RunState::Proposed);
    fx.advance(48 * 3600 + 24 * 3600 - 1);
    fx.manager.expire_runs_now().await;
    assert_eq!(read(&fx, &fresh).await.state, RunState::Proposed);
    fx.advance(1);
    fx.manager.expire_runs_now().await;
    assert_eq!(read(&fx, &fresh).await.state, RunState::Cancelled);
    assert_eq!(fx.server.posts().len(), 5, "nothing expired was sent");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_approval_and_the_sweep_at_the_same_moment_expire_the_run_once() {
    let fx = fixture().await;
    for target in ["item-1", "item-2", "item-3", "item-4", "item-5", "item-6"] {
        let run = fx.run_of("note", target).await;
        fx.advance(24 * 3600);
        fx.events();
        // An approval judges the 24 hours as the sweep does, so whichever
        // comes first expires the run, and the other finds it ended: the
        // approval is never recorded, and the run is cancelled once.
        let (approval, ()) = tokio::join!(fx.approve(&run), fx.manager.expire_runs_now());
        fx.manager.settle_runs().await;
        assert!(
            matches!(approval, Err(ManagerError::NotApprovable)),
            "{target}: {approval:?}"
        );
        let after = read(&fx, &run).await;
        assert_eq!(
            (after.state, after.error.as_deref(), after.approved_at),
            (RunState::Cancelled, Some(NOT_APPROVED), None),
            "{target}"
        );
        let cancelled = fx
            .announced()
            .iter()
            .filter(|r| r.id == run.id && r.state == RunState::Cancelled)
            .count();
        assert_eq!(cancelled, 1, "{target}: expired once");
    }
    assert!(
        fx.server.posts().is_empty(),
        "a run that expired sent nothing"
    );
}

#[tokio::test]
async fn the_sweep_runs_once_a_minute_on_tokios_clock() {
    let fx = fixture().await;
    let run = fx.run_of("checked-note", "item-1").await;
    fx.advance(24 * 3600);
    // Tokio's clock paused, and held still but for the minute this test
    // moves it on: no real minute passes, and nothing calls the sweep.
    tokio::time::pause();
    let (_release, held) = std::sync::mpsc::channel::<()>();
    tokio::task::spawn_blocking(move || {
        let _ = held.recv();
    });
    tokio::time::advance(Duration::from_secs(61)).await;
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        let now = read(&fx, &run).await;
        if now.state == RunState::Cancelled {
            assert_eq!(now.error.as_deref(), Some(NOT_APPROVED));
            break;
        }
        assert!(Instant::now() < deadline, "no sweep ran: {now:?}");
        tokio::task::yield_now().await;
    }
}

/// A run in flight that no task carries (its task could not read it, or
/// could not save how it went) is ended by the sweep, with no restart: one
/// `running` failed, one approved and not started cancelled, each saying
/// what was handed over. A run a task still carries is left to it.
#[tokio::test]
async fn a_run_in_flight_with_no_task_behind_it_is_ended_by_the_sweep() {
    let fx = fixture().await;
    let url = fx.server.url("/note");
    let at = fx.advance(0);
    let stored =
        |target: &str, plan: PlanToSend| left("fixture", "note", "items", target, at, plan);
    let records = [
        approved(stored("item-1", posting(&url))),
        running(stored("item-2", posting(&url)), 0),
        running(stored("item-3", posting(&url)), 1),
        running(
            stored("item-4", command_line(&["finish"], "/path/to/project")),
            0,
        ),
        approved(stored(
            "item-5",
            command_line(&["finish"], "/path/to/project"),
        )),
    ];
    let ids: Vec<ActionRunId> = records.iter().map(|record| record.run.id).collect();
    fx.store.insert_action_runs(&records).await.unwrap();
    // One a task carries: approved, running, its request held unanswered.
    fx.server.hold_posts();
    let carried = fx.run_of("note", "item-6").await;
    fx.approve(&carried).await.unwrap();
    fx.server.wait_for_posts(1).await;
    assert_eq!(read(&fx, &carried).await.state, RunState::Running);
    // One that awaits a decision is not in flight.
    let awaiting = fx.run_of("two-notes", "item-6").await;

    let syncs = fx.synced().len();
    fx.events();
    fx.manager.expire_runs_now().await;

    let mut ended = Vec::new();
    for id in &ids {
        ended.push(fx.manager.action_run(*id).await.unwrap());
    }
    let ends: Vec<(RunState, Option<&str>)> = ended
        .iter()
        .map(|run| (run.state, run.error.as_deref()))
        .collect();
    assert_eq!(
        ends,
        [
            (
                RunState::Cancelled,
                Some("the daemon could not finish this run; nothing was sent")
            ),
            (
                RunState::Failed,
                Some("the daemon could not finish this run; nothing was sent")
            ),
            (
                RunState::Failed,
                Some(
                    "the daemon could not finish this run; up to 1 of 1 requests had been \
                     handed to the service"
                )
            ),
            (
                RunState::Failed,
                Some("the daemon could not finish this run; the command may have run part way")
            ),
            (
                RunState::Cancelled,
                Some("the daemon could not finish this run; nothing was run")
            ),
        ]
    );
    // Each announced once, as it ended, without its inputs (oldest
    // proposal first; these were proposed at the same moment).
    let announced = fx.announced();
    let sorted = |mut ids: Vec<String>| {
        ids.sort();
        ids
    };
    assert_eq!(
        sorted(announced.iter().map(|run| run.id.to_string()).collect()),
        sorted(ids.iter().map(ActionRunId::to_string).collect())
    );
    assert!(announced.iter().all(|run| run.inputs.is_none()));
    // The two that had started ask for a sync of their resource, each as
    // it ended: one sync, or two when the first began between them.
    fx.manager.run_due().await;
    let asked = &fx.synced()[syncs..];
    assert!(
        matches!(asked.len(), 1 | 2) && asked.iter().all(|kind| kind == "items"),
        "{asked:?}"
    );
    // The carried run and the one awaiting a decision are as they were.
    assert_eq!(read(&fx, &carried).await.state, RunState::Running);
    let waiting = read(&fx, &awaiting).await;
    assert_eq!(
        (waiting.state, waiting.awaits_decision),
        (RunState::Proposed, true)
    );
    // Nothing was sent for a run the sweep ended; the carried one ends by
    // its own task.
    fx.server.release_posts();
    fx.manager.settle_runs().await;
    assert_eq!(read(&fx, &carried).await.state, RunState::Done);
    assert_eq!(fx.server.posts().len(), 1);
    // The log names the run, never what it held.
    let log = logged();
    assert!(
        log.lines().any(|l| l.contains(&ids[2].to_string())
            && l.contains("with no task carrying it out was ended")),
        "{log}"
    );
    assert!(!log.contains(LEFT_INPUT), "{log}");
}

/// A run whose second plan ends while the daemon stops says the daemon
/// stopped, never that its plugin was turned off.
#[tokio::test]
async fn a_run_that_goes_no_further_because_the_daemon_stops_says_so() {
    let fx = fixture().await;
    // `checked-note` reads the service as it plans: its second plan is
    // held there until the shutdown has begun.
    let run = fx.run_of("checked-note", "item-1").await;
    fx.server.hold_reads();
    fx.approve(&run).await.unwrap();
    fx.server.wait_for_reads(2).await;
    let shared = Arc::clone(&fx.server.shared);
    let released = tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(300)).await;
        shared.holding_reads.send_replace(false);
    });
    fx.manager.shutdown().await;
    released.await.unwrap();
    let ended = read(&fx, &run).await;
    assert_eq!(
        (ended.state, ended.error.as_deref(), ended.requests_sent),
        (
            RunState::Failed,
            Some("the daemon stopped while it ran; nothing was sent"),
            0
        )
    );
    assert!(fx.server.posts().is_empty());
}

#[tokio::test]
async fn a_restart_ends_what_was_in_flight_and_sends_nothing_again() {
    let mut fx = fixture().await;
    let url = fx.server.url("/note");
    let at: DateTime<Utc> = "2026-11-30T08:30:00Z".parse().unwrap();
    // As a stopped daemon left them: a run that had sent a request, one
    // approved and waiting for a place, a command's run approved, a run
    // `running` that had sent nothing, one awaiting a decision, and one
    // that has awaited one for a day.
    let records = [
        running(
            left(
                "fixture",
                "checked-note",
                "items",
                "item-1",
                at,
                posting(&url),
            ),
            1,
        ),
        approved(left(
            "fixture",
            "note",
            "notes",
            "item-2",
            at,
            posting(&url),
        )),
        approved(left(
            "fixture",
            "note",
            "notes",
            "item-3",
            at,
            command_line(&["note"], "/path/to/project"),
        )),
        running(
            left("fixture", "note", "notes", "item-4", at, posting(&url)),
            0,
        ),
        left(
            "fixture",
            "checked-note",
            "items",
            "item-5",
            at,
            posting(&url),
        ),
        left(
            "fixture",
            "checked-note",
            "items",
            "item-6",
            at - TimeDelta::hours(24),
            posting(&url),
        ),
    ];
    let ids: Vec<ActionRunId> = records.iter().map(|record| record.run.id).collect();
    fx.store.insert_action_runs(&records).await.unwrap();
    let syncs = fx.synced().len();
    fx.events();
    fx.restart().await;

    let mut ended = Vec::new();
    for id in &ids {
        ended.push(fx.manager.action_run(*id).await.unwrap());
    }
    let sending = &ended[0];
    assert_eq!(
        (
            sending.state,
            sending.error.as_deref(),
            sending.requests_sent
        ),
        (
            RunState::Failed,
            Some(
                "the daemon stopped while it ran; up to 1 of 1 requests had been handed to the \
                 service"
            ),
            1
        )
    );
    assert_eq!(
        (ended[1].state, ended[1].error.as_deref()),
        (
            RunState::Cancelled,
            Some("the daemon stopped before it ran; nothing was sent")
        )
    );
    assert_eq!(
        (ended[2].state, ended[2].error.as_deref()),
        (
            RunState::Cancelled,
            Some("the daemon stopped before it ran; nothing was run")
        )
    );
    assert_eq!(
        (
            ended[3].state,
            ended[3].error.as_deref(),
            ended[3].requests_sent
        ),
        (
            RunState::Failed,
            Some("the daemon stopped while it ran; nothing was sent"),
            0
        )
    );
    let waiting = &ended[4];
    assert_eq!(
        (waiting.state, waiting.awaits_decision),
        (RunState::Proposed, true)
    );
    assert_eq!(
        (ended[5].state, ended[5].error.as_deref()),
        (RunState::Cancelled, Some(NOT_APPROVED))
    );
    assert!(fx.server.posts().is_empty());
    assert_eq!(fx.manager.busy_runs(), 0);

    // Each one ended was announced once, without its inputs; the one
    // awaiting a decision was left as it was.
    let announced = fx.announced();
    let mut told: Vec<(String, RunState)> = announced
        .iter()
        .map(|run| (run.id.to_string(), run.state))
        .collect();
    told.sort_by(|a, b| a.0.cmp(&b.0));
    let mut want: Vec<(String, RunState)> = [0, 1, 2, 3, 5]
        .iter()
        .map(|&i| (ids[i].to_string(), ended[i].state))
        .collect();
    want.sort_by(|a, b| a.0.cmp(&b.0));
    assert_eq!(told, want);
    assert!(announced.iter().all(|run| run.inputs.is_none()));
    let log = logged();
    assert!(!log.contains(LEFT_INPUT), "no log line holds an input");
    assert!(
        log.lines().any(|line| line
            .contains("an action run left in flight by the daemon's last stop was ended")
            && line.contains(&ids[0].to_string())),
        "the run is logged by its id"
    );

    // Only the run that had handed a request over asked for a sync of its
    // resource: `items` syncs once, `notes` not at all.
    fx.manager.run_due().await;
    assert_eq!(fx.synced()[syncs..], ["items"]);

    // No claim was made for a run the start ended: their records are free
    // at once. The one awaiting a decision still holds its record, and a
    // run ended cannot be approved.
    for (action, target) in [("checked-note", "item-1"), ("checked-note", "item-6")] {
        let again = fx
            .start(action, &[target], json!({"text": "again"}))
            .await
            .unwrap_or_else(|e| panic!("{target}: {e:?}"));
        fx.manager.cancel_batch(again.id).await.unwrap();
    }
    assert!(matches!(
        fx.start("checked-note", &["item-5"], json!({"text": "again"}))
            .await,
        Err(ManagerError::ActionInProgress)
    ));
    let any_digest = "0".repeat(64);
    for run in &ended[..4] {
        assert!(matches!(
            fx.manager.approve_run(run.id, Some(&any_digest)).await,
            Err(ManagerError::NotApprovable)
        ));
    }
    assert!(fx.server.posts().is_empty(), "nothing was sent again");
}

#[tokio::test]
async fn a_restart_leaves_a_conflict_awaiting_a_decision_as_it_was_holding_its_record() {
    let mut fx = fixture().await;
    let conflict = fx.run_of("checked-note", "item-6").await;
    fx.server.answer("GET", "/note", 200, "a newer version");
    fx.approve(&conflict).await.unwrap();
    fx.manager.settle_runs().await;
    let before = read(&fx, &conflict).await;
    assert_eq!(
        (before.state, before.awaits_decision),
        (RunState::Conflict, true)
    );
    fx.events();
    fx.restart().await;
    // Left as it was, and not announced.
    assert_eq!(read(&fx, &conflict).await, before);
    assert!(fx.announced().is_empty(), "nothing changed");
    // Its claim was made again: a second start on its record is refused.
    assert!(matches!(
        fx.start("checked-note", &["item-6"], json!({"text": "again"}))
            .await,
        Err(ManagerError::ActionInProgress)
    ));
    assert!(fx.server.posts().is_empty(), "nothing was sent");
}

#[tokio::test]
async fn a_restart_runs_no_command_again_and_says_one_cut_off_may_have_run_part_way() {
    let store = Store::open_in_memory().await.unwrap();
    let first = work_on(store.clone()).await;
    let project = first.project();
    first
        .records(vec![
            effort("effort-1", "alpha", None, &project),
            effort("effort-2", "beta", None, &project),
        ])
        .await;
    first.manager.shutdown().await;
    let now = Utc::now();
    let records = [
        running(
            left(
                "work",
                "finish",
                "effort",
                "effort-1",
                now,
                command_line(&["finish", "--area", "alpha", "--json"], &project),
            ),
            0,
        ),
        approved(left(
            "work",
            "promote",
            "effort",
            "effort-2",
            now,
            command_line(&["promote", "beta"], &project),
        )),
        left(
            "work",
            "promote",
            "effort",
            "effort-3",
            now - TimeDelta::hours(25),
            command_line(&["promote", "gamma"], &project),
        ),
    ];
    store.insert_action_runs(&records).await.unwrap();

    let w = work_on(store).await;
    let mut ended = Vec::new();
    for record in &records {
        ended.push(w.manager.action_run(record.run.id).await.unwrap());
    }
    let sentences: Vec<(RunState, Option<&str>)> = ended
        .iter()
        .map(|run| (run.state, run.error.as_deref()))
        .collect();
    assert_eq!(
        sentences,
        [
            (
                RunState::Failed,
                Some("the daemon stopped while it ran; the command may have run part way")
            ),
            (
                RunState::Cancelled,
                Some("the daemon stopped before it ran; nothing was run")
            ),
            (
                RunState::Cancelled,
                Some("not approved within 24 hours; nothing was run")
            ),
        ]
    );
    // The command that may have run asked for a sync of its resource, as
    // any run whose command started does; nothing ran again.
    w.manager.run_due().await;
    assert_eq!(w.syncs(), 1);
    assert_eq!(w.args(), None, "the stand-in never ran");
    assert_eq!(w.manager.busy_runs(), 0);
}

#[tokio::test]
async fn a_shutdown_waits_for_the_runs_running_and_starts_none_that_waited() {
    let mut fx = fixture().await;
    let awaiting = fx.run_of("checked-note", "item-6").await;
    fx.server.hold_posts();
    let ids = ["item-1", "item-2", "item-3", "item-4", "item-5"];
    let batch = fx.start("note", &ids, json!({"text": "n"})).await.unwrap();
    fx.manager
        .approve_batch(batch.id, &approvals(&batch.runs))
        .await
        .unwrap();
    fx.server.wait_for_posts(4).await;
    // The four sending are answered a second into the shutdown's grace.
    let shared = Arc::clone(&fx.server.shared);
    let answered = tokio::spawn(async move {
        tokio::time::sleep(Duration::from_secs(1)).await;
        shared.holding.send_replace(false);
    });
    fx.manager.shutdown().await;
    answered.await.unwrap();
    // It waited for them: they ended before it returned.
    assert_eq!(fx.in_state(RunState::Done).await, 4);
    // It neither waited for the fifth nor started it.
    let left = fx
        .runs_of(batch.id)
        .await
        .into_iter()
        .find(|run| run.state == RunState::Proposed)
        .expect("the fifth is left approved");
    assert!(left.approved_at.is_some() && left.error.is_none());
    assert_eq!(fx.server.posts().len(), 4);
    // The sweep stopped with it: a day later, a stopped manager expires
    // nothing.
    fx.advance(24 * 3600);
    fx.manager.expire_runs_now().await;
    assert_eq!(read(&fx, &awaiting).await.state, RunState::Proposed);
    // The next start ends the fifth, nothing sent, and expires the run
    // that awaited a decision for a day.
    fx.restart().await;
    let ended = read(&fx, &left).await;
    assert_eq!(
        (ended.state, ended.error.as_deref()),
        (
            RunState::Cancelled,
            Some("the daemon stopped before it ran; nothing was sent")
        )
    );
    let expired = read(&fx, &awaiting).await;
    assert_eq!(
        (expired.state, expired.error.as_deref()),
        (RunState::Cancelled, Some(NOT_APPROVED))
    );
    assert_eq!(fx.server.posts().len(), 4);
}

#[tokio::test]
async fn a_run_still_running_when_the_grace_ends_is_left_so_and_failed_at_the_next_start() {
    // The send waits ten minutes for an answer: the run cut off below does
    // not end on its own before the test does.
    let mut fx = fixture_with(
        Store::open_in_memory().await.unwrap(),
        &[FIXTURE],
        Duration::from_secs(600),
    )
    .await;
    fx.server.hold_posts();
    let run = fx.run_of("note", "item-1").await;
    fx.approve(&run).await.unwrap();
    fx.server.wait_for_posts(1).await;
    let started = Instant::now();
    fx.manager.shutdown().await;
    assert!(
        started.elapsed() >= Duration::from_secs(4),
        "it waited for the run within its grace: {:?}",
        started.elapsed()
    );
    let left = read(&fx, &run).await;
    assert_eq!(
        (left.state, left.requests_sent),
        (RunState::Running, 1),
        "left as it was"
    );
    // The next start, as a daemon's would be: failed, and never sent again.
    // (The cut-off run's task still waits for its answer here, as it would
    // in a daemon until its async runtime went.)
    fx.manager = start(&fx.store, &fx.bus, &fx.setup).await;
    let ended = read(&fx, &run).await;
    assert_eq!(
        (ended.state, ended.error.as_deref(), ended.requests_sent),
        (
            RunState::Failed,
            Some(
                "the daemon stopped while it ran; up to 1 of 1 requests had been handed to the \
                 service"
            ),
            1
        )
    );
    assert_eq!(fx.server.posts().len(), 1);
}

/// Whether the process `pid` has ended: gone, or a child of this test that
/// ended and waits to be reaped.
fn has_ended(pid: i32) -> bool {
    use rustix::process::{test_kill_process, waitid, Pid, WaitId, WaitIdOptions};
    let Some(pid) = Pid::from_raw(pid) else {
        return true;
    };
    if test_kill_process(pid).is_err() {
        return true;
    }
    let peek = WaitIdOptions::EXITED | WaitIdOptions::NOHANG | WaitIdOptions::NOWAIT;
    matches!(waitid(WaitId::Pid(pid), peek), Ok(Some(_)))
}

/// On a failure of the test, kills the stand-in's processes it names (the
/// pids it wrote), so that a failed assertion leaves no `sleep` running for
/// ten minutes. Nothing is signalled otherwise.
struct StopOnFailure(Vec<i32>);

impl Drop for StopOnFailure {
    fn drop(&mut self) {
        if !std::thread::panicking() {
            return;
        }
        for &pid in &self.0 {
            if let Some(pid) = rustix::process::Pid::from_raw(pid) {
                let _ = rustix::process::kill_process(pid, rustix::process::Signal::KILL);
            }
        }
    }
}

/// The two pids the stand-in `linger` wrote, its own and its child's, once
/// it has; read for at most 10 seconds.
async fn lingering(w: &Work) -> Vec<i32> {
    let path = w.folder("out").join("pids");
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let text = std::fs::read_to_string(&path).unwrap_or_default();
        let pids: Vec<i32> = text.lines().filter_map(|l| l.parse().ok()).collect();
        if pids.len() == 2 && text.ends_with('\n') {
            return pids;
        }
        assert!(Instant::now() < deadline, "the stand-in wrote no pids");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// The daemon's life around a command that would outlast it: its shutdown
/// waits for the run within its grace, then leaves it `running`; its async
/// runtime goes as the daemon's `main` lets it go, and the command's whole
/// process group with it, the child it started included; the next start
/// fails the run, saying the command may have run part way, and runs
/// nothing.
#[test]
fn a_command_cut_off_by_the_daemons_stop_leaves_no_process_and_fails_at_the_next_start() {
    let dir = TempDir::new().unwrap();
    let db = dir.path().join("daemon.db");
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let (root, id, mut guard) = runtime.block_on(async {
        let w = work_on(Store::open(&db).await.unwrap()).await;
        w.records(vec![effort("effort-1", "linger", None, &w.project())])
            .await;
        let run = w.start("finish", "effort-1", json!({})).await;
        w.until_running(std::slice::from_ref(&run)).await;
        let guard = StopOnFailure(lingering(&w).await);
        let started = Instant::now();
        w.manager.shutdown().await;
        assert!(
            started.elapsed() >= Duration::from_secs(4),
            "it waited for the run within its grace: {:?}",
            started.elapsed()
        );
        assert_eq!(w.read(&run).await.state, RunState::Running, "left so");
        let Work { root, .. } = w;
        (root, run.id, guard)
    });
    // As the daemon's `main` does once its manager has stopped: what still
    // runs is dropped with the runtime.
    runtime.shutdown_timeout(Duration::from_secs(1));
    let deadline = Instant::now() + Duration::from_secs(30);
    while !guard.0.iter().all(|&pid| has_ended(pid)) {
        assert!(
            Instant::now() < deadline,
            "the command's process group outlived its daemon: {:?}",
            guard.0
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    // Gone: their pids may be another process's from now on, so a failure
    // below signals nothing.
    guard.0.clear();

    let runtime = tokio::runtime::Runtime::new().unwrap();
    runtime.block_on(async {
        let w = work_on(Store::open(&db).await.unwrap()).await;
        let ended = w.manager.action_run(id).await.unwrap();
        assert_eq!(
            (ended.state, ended.error.as_deref()),
            (
                RunState::Failed,
                Some("the daemon stopped while it ran; the command may have run part way")
            )
        );
        w.manager.shutdown().await;
        assert_eq!(w.args(), None, "nothing ran again");
    });
    drop(root);
}
