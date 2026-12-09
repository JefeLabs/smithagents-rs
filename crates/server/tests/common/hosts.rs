//! A git host of the test's own, `git.example.com`, served by a plugin that runs in the
//! daemon's process: it runs no program and reaches no network.

use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use axum::body::Body;
use axum::http::{header, Method};
use chrono::{DateTime, Utc};
use serde_json::{json, Value};
use smithagents_core::agent::{Agent, AgentProgram, AgentState, Isolation, Repo, SourceControl};
use smithagents_core::ids::{AgentId, IntentId, ItemId, RepoId};
use smithagents_core::intent::{
    Content, Intent, IntentKind, IntentOrigin, IntentState, IntentVersion, Item as Criterion,
    ItemStatus, Phase, Seed, SeedSource, VersionAuthor,
};
use smithagents_core::palette::palette;
use smithagents_core::sign_ins::{SignIn, SignInKind, SignInState};
use smithagents_plugin_host::{
    CommandFinder, HttpPolicy, LinkedRuntime, PluginRuntime, StaticSecrets,
};
use smithagents_plugin_protocol::{
    ActionOutcome, ActionPlan, ActionRequest, HostApi, HttpRequest, HttpResponse, Item, Manifest,
    Plugin, PluginError, SyncPage, SyncRequest,
};
use smithagents_server::api::{router, AppState};
use smithagents_server::events::{DeltaHub, EventBus};
use smithagents_server::feedback::FeedbackService;
use smithagents_server::harness::fake::FakeHarness;
use smithagents_server::intents::{IntentService, IntentServiceConfig};
use smithagents_server::paths::Paths;
use smithagents_server::plugins::{
    LoadedPlugin, ManagerConfig, ManagerError, Origin, PluginBackend, PluginManager,
};
use smithagents_server::repo_coord::RepoCoordinator;
use smithagents_server::secrets::SecretsService;
use smithagents_server::service::{AgentService, AgentServiceConfig};
use smithagents_server::store::Store;
use smithagents_server::tasks::TaskScope;
use tempfile::TempDir;
use tower::ServiceExt;

/// The host the test plugins serve.
pub const HOST: &str = "git.example.com";

/// A host plugin's manifest (a repository resource `repos`, a ticket resource `issues`, the
/// action `open` and the secrets `token` and `other`) as plugin `id` named `name`, followed
/// by `role` (a `[provides.host]` table, or empty).
pub fn host_manifest(id: &str, name: &str, role: &str) -> String {
    format!(
        r#"
id = "{id}"
name = "{name}"
version = "0.1.0"
contract = 2
host = "in-process"
hosts = ["api.git.example.com"]

[[secrets]]
key = "token"
label = "Token"
hosts = ["api.git.example.com"]

[[secrets]]
key = "other"
label = "Other"
hosts = ["api.git.example.com"]

[[resources]]
kind = "repos"
label = "Repositories"
interval_secs = 3600
shape = "repository"

[[resources.fields]]
key = "repository"
label = "Repository"
type = "text"
role = "repository"

[[resources]]
kind = "issues"
label = "Issues"
interval_secs = 300
shape = "ticket"

[[resources.fields]]
key = "status"
label = "Status"
type = "enum"
role = "status"
values = [
  {{ value = "open", label = "Open", tone = "ok", category = "todo" }},
  {{ value = "closed", label = "Closed", tone = "neutral", category = "done" }},
]

[[resources.fields]]
key = "repository"
label = "Repository"
type = "text"
role = "repository"

[[resources.fields]]
key = "reference"
label = "Reference"
type = "text"
role = "reference"

[[actions]]
id = "open"
label = "Open pull request"
effect = "remote"
applies_to = {{ resource = "repos", scope = "row" }}
inputs = [
  {{ key = "head", label = "Branch", type = "text", required = true }},
  {{ key = "base", label = "Into branch", type = "text", required = true }},
  {{ key = "title", label = "Title", type = "text", required = true }},
  {{ key = "body", label = "Description", type = "text", multiline = true }},
  {{ key = "draft", label = "Draft", type = "bool" }},
  {{ key = "closes", label = "Closes", type = "text", options_from = {{ resource = "issues" }} }},
]
{role}
"#
    )
}

/// `host_manifest`, its action `open` declaring no `draft` input.
pub fn host_manifest_without_draft(id: &str, name: &str, role: &str) -> String {
    let manifest = host_manifest(id, name, role).replace(
        "  { key = \"draft\", label = \"Draft\", type = \"bool\" },\n",
        "",
    );
    assert!(
        !manifest.contains("\"draft\""),
        "the draft input is still declared"
    );
    manifest
}

fn hosts_line(hosts: &[&str]) -> String {
    let names: Vec<String> = hosts.iter().map(|host| format!("\"{host}\"")).collect();
    format!("hosts = [{}]", names.join(", "))
}

/// `[provides.host]` naming `hosts`, with `git = { secret = "token", user = "x-access-token" }`
/// and `pull_request = "open"`.
pub fn role(hosts: &[&str]) -> String {
    format!(
        "[provides.host]\n{}\ngit = {{ secret = \"token\", user = \"x-access-token\" }}\npull_request = \"open\"\n",
        hosts_line(hosts)
    )
}

/// `role(hosts)` with `compare = "<template>"`.
pub fn role_with_compare(hosts: &[&str], template: &str) -> String {
    format!("{}compare = \"{template}\"\n", role(hosts))
}

/// The same without `git`.
pub fn role_without_git(hosts: &[&str]) -> String {
    format!(
        "[provides.host]\n{}\npull_request = \"open\"\n",
        hosts_line(hosts)
    )
}

/// The plugin: each resource's sync answers what the test set for it (`set_records`), as one
/// complete listing, or nothing; or, after `refuse_syncs`, a refused sign-in.
#[derive(Default)]
pub struct HostPlugin {
    /// Each resource's records.
    records: Mutex<BTreeMap<String, Vec<Item>>>,
    /// Every sync answers a refused sign-in.
    refusing: AtomicBool,
    /// Each action the daemon asked it to plan, in order.
    asked: Mutex<Vec<ActionRequest>>,
    /// The address its plans send to; none: one that is never reached.
    service: Mutex<Option<String>>,
    /// The version of the repository its plans name; none: `1`.
    version: Mutex<Option<String>>,
}

impl HostPlugin {
    /// What each later sync of `resource` answers: `items`, as one complete listing, so a
    /// later call replaces what was stored (a sync removes a record the plugin no longer
    /// returns only when its last page is both done and a complete snapshot).
    pub fn set_records(&self, resource: &str, items: Vec<Item>) {
        self.records
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(resource.to_owned(), items);
    }

    /// Makes every later sync answer `PluginError::Auth`.
    pub fn refuse_syncs(&self) {
        self.refusing.store(true, Ordering::SeqCst);
    }

    /// Where each later plan sends its request: `<url>/pulls`. `url` is a [`Service`]'s.
    pub fn set_service(&self, url: &str) {
        *self.service.lock().unwrap_or_else(PoisonError::into_inner) = Some(url.to_owned());
    }

    /// The version of the repository each later plan names: a plan whose version differs
    /// from the one the owner approved is a conflict.
    pub fn set_version(&self, version: &str) {
        *self.version.lock().unwrap_or_else(PoisonError::into_inner) = Some(version.to_owned());
    }

    /// Every action the daemon asked it to plan so far, in order.
    pub fn asked(&self) -> Vec<ActionRequest> {
        self.asked
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

impl Plugin for HostPlugin {
    fn supports_actions(&self) -> bool {
        true
    }

    fn sync(&self, _host: &dyn HostApi, req: SyncRequest) -> Result<SyncPage, PluginError> {
        if self.refusing.load(Ordering::SeqCst) {
            return Err(PluginError::Auth {
                message: "the token was rejected".into(),
            });
        }
        let items = self
            .records
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&req.resource)
            .cloned()
            .unwrap_or_default();
        Ok(SyncPage::new(items)
            .with_done(true)
            .with_snapshot_complete(true))
    }

    /// Records the request and plans one `POST` of its inputs to `<service>/pulls`: a
    /// service that is never reached unless the test set one and approved the run.
    fn plan_action(
        &self,
        _host: &dyn HostApi,
        req: ActionRequest,
    ) -> Result<ActionPlan, PluginError> {
        let head = req.inputs["head"].as_str().unwrap_or_default().to_owned();
        let body = serde_json::to_vec(&req.inputs).ok();
        self.asked
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(req);
        let service = self
            .service
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
            .unwrap_or_else(|| "http://127.0.0.1:9".to_owned());
        let version = self
            .version
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
            .unwrap_or_else(|| "1".to_owned());
        Ok(ActionPlan::new(
            format!("Open a pull request from {head}"),
            vec![HttpRequest::post(format!("{service}/pulls")).with_body(body)],
        )
        .with_source_version(Some(version)))
    }

    /// Reads the service's answer: its `number` once it accepted (`Opened pull request
    /// <number>`), a refusal after a status of 400 or more.
    fn complete_action(
        &self,
        _host: &dyn HostApi,
        _req: ActionRequest,
        _plan: ActionPlan,
        responses: Vec<HttpResponse>,
    ) -> Result<ActionOutcome, PluginError> {
        let Some(last) = responses.last() else {
            return Err(PluginError::Other {
                message: "the service gave no answer".into(),
            });
        };
        if last.status >= 400 {
            return Err(PluginError::Refused {
                message: "the host refused the pull request".into(),
            });
        }
        let answer: Value = serde_json::from_slice(&last.body).unwrap_or(Value::Null);
        Ok(ActionOutcome::new(format!(
            "Opened pull request {}",
            answer["number"]
        )))
    }
}

/// What a [`Service`] received on one request: its path and its body.
type Post = (String, Vec<u8>);

/// A loopback service (axum on `127.0.0.1:0`) that records each `POST` and answers `201`
/// with `{"number": 12}`: the only place a test pull request is ever sent.
pub struct Service {
    port: u16,
    seen: Arc<Mutex<Vec<Post>>>,
}

impl Service {
    pub async fn start() -> Service {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .unwrap_or_else(|e| panic!("the service did not bind: {e}"));
        let port = listener
            .local_addr()
            .unwrap_or_else(|e| panic!("the service has no address: {e}"))
            .port();
        let seen = Arc::new(Mutex::new(Vec::new()));
        let app = axum::Router::new()
            .fallback(record)
            .with_state(seen.clone());
        tokio::spawn(async move {
            if let Err(e) = axum::serve(listener, app).await {
                panic!("the service stopped: {e}");
            }
        });
        Service { port, seen }
    }

    /// `http://127.0.0.1:<port>` followed by `path`.
    pub fn url(&self, path: &str) -> String {
        format!("http://127.0.0.1:{}{path}", self.port)
    }

    /// Each `POST` received, in order: its path and its body.
    pub fn posts(&self) -> Vec<Post> {
        self.seen
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

/// The service's one answer: records the request, then `201 {"number": 12}`.
async fn record(
    axum::extract::State(seen): axum::extract::State<Arc<Mutex<Vec<Post>>>>,
    request: axum::extract::Request,
) -> (axum::http::StatusCode, &'static str) {
    let (parts, body) = request.into_parts();
    let body = axum::body::to_bytes(body, usize::MAX)
        .await
        .unwrap_or_default()
        .to_vec();
    if parts.method == Method::POST {
        seen.lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push((parts.uri.path().to_owned(), body));
    }
    (axum::http::StatusCode::CREATED, r#"{"number": 12}"#)
}

/// A record of a `repos` resource: id `id`, its `repository` field `value`.
pub fn repository(id: &str, value: &str) -> Item {
    Item::new(id, id).with_fields(json!({ "repository": value }))
}

/// A record of an `issues` resource: id `id`, open, with its `reference` and `repository`
/// fields.
pub fn issue(id: &str, reference: &str, title: &str, repository: &str) -> Item {
    Item::new(id, title).with_fields(json!({
        "status": "open",
        "reference": reference,
        "repository": repository,
    }))
}

/// The sign-in row of plugin `plugin`: its id `plugin:<plugin>`, its name the plugin's id,
/// `state` and `message` as given, every other member empty.
pub fn plugin_row(plugin: &str, state: SignInState, message: Option<&str>) -> SignIn {
    SignIn {
        id: format!("plugin:{plugin}"),
        kind: SignInKind::Plugin,
        program: None,
        plugin_id: Some(plugin.to_owned()),
        name: plugin.to_owned(),
        state,
        checking: false,
        message: message.map(str::to_owned),
        checked_at: None,
        sign_in: None,
        sign_out: None,
        agents: None,
    }
}

/// An open agent of `repo` in `worktree`, inserted: on `branch` (a worktree agent), or with
/// none (a folder agent); working on `intent`.
pub async fn agent_on(
    store: &Store,
    repo: &Repo,
    worktree: &Path,
    branch: Option<&str>,
    intent: Option<IntentId>,
) -> Agent {
    let agent = Agent {
        id: AgentId::new(),
        name: "agent".into(),
        color: palette()[0],
        repo_id: repo.id,
        worktree_path: worktree.to_path_buf(),
        branch: branch.map(Into::into),
        harness_session_id: None,
        state: AgentState::Working,
        created_at: Utc::now(),
        closed_at: None,
        intent_id: intent,
        program: AgentProgram::ClaudeCode,
        isolation: if branch.is_none() {
            Isolation::Folder
        } else {
            Isolation::Worktree
        },
        delivery: None,
        sandbox: None,
    };
    store
        .insert_agent(&agent)
        .await
        .unwrap_or_else(|e| panic!("the agent was not stored: {e:?}"));
    agent
}

/// An acceptance criterion with `status`.
pub fn criterion(text: &str, status: ItemStatus) -> Criterion {
    Criterion {
        id: ItemId::new(),
        text: text.into(),
        status,
        edited: true,
        intent_ref: None,
        fixed: false,
    }
}

/// An intent of `repo` titled `title`, inserted with its first version.
pub async fn intent_on(
    store: &Store,
    repo: &Repo,
    title: &str,
    criteria: Vec<Criterion>,
    base_branch: Option<&str>,
    origin: Option<IntentOrigin>,
) -> Intent {
    let at = Utc::now();
    let content = Content {
        title: title.into(),
        kind: IntentKind::Bug,
        current_behavior: "broken".into(),
        questions: vec![],
        preconditions: vec![],
        criteria,
        stories: vec![],
        depends_on: vec![],
    };
    let id = IntentId::new();
    let intent = Intent {
        id,
        repo_id: repo.id,
        // A repository's slugs are each its own.
        slug: format!(
            "intent-{}",
            id.to_string().chars().take(8).collect::<String>()
        ),
        state: IntentState::Draft,
        phase: Phase::Polishing { pass: 1 },
        seed: Seed {
            kind: None,
            source: SeedSource::Text,
            text: "seed".into(),
        },
        content: content.clone(),
        agent_id: None,
        created_at: at,
        updated_at: at,
        queued_at: None,
        sent_at: None,
        resolved_at: None,
        last_start_error: None,
        base_branch: base_branch.map(Into::into),
        origin,
        program: None,
    };
    let version = IntentVersion {
        intent_id: intent.id,
        version: 1,
        author: VersionAuthor::Seed,
        content,
        at,
    };
    store
        .insert_intent(&intent, &version)
        .await
        .unwrap_or_else(|e| panic!("the intent was not stored: {e:?}"));
    intent
}

/// `run_due`, then `sync_now` (a `Busy` answer is a sync already running), then `run_due`
/// again. The first wait ends every run already started (a resource never synced is due at
/// once, and turning a plugin on makes every resource due), so the forced run reads what the
/// test set before it, never an answer read earlier.
pub async fn synced(manager: &PluginManager, plugin: &str, resource: &str) {
    manager.run_due().await;
    match manager.sync_now(plugin, resource).await {
        Ok(()) | Err(ManagerError::Busy) => {}
        Err(e) => panic!("{plugin}.{resource} was not synced: {e:?}"),
    }
    manager.run_due().await;
}

/// A git repository at `dir` (`init_repo`), its `origin` set when given, stored with source
/// control on `main` and `created_at`.
pub async fn add_repo(
    store: &Store,
    dir: &Path,
    origin: Option<&str>,
    created_at: DateTime<Utc>,
) -> Repo {
    super::init_repo(dir);
    if let Some(origin) = origin {
        super::git(dir, &["remote", "add", "origin", origin]);
    }
    let repo = Repo {
        id: RepoId::new(),
        path: dir.to_path_buf(),
        source_control: Some(SourceControl::Git {
            default_branch: "main".into(),
        }),
        created_at,
    };
    store
        .insert_repo(&repo)
        .await
        .unwrap_or_else(|e| panic!("the repository was not stored: {e:?}"));
    repo
}

/// A folder stored with no source control.
pub async fn add_folder(store: &Store, dir: &Path, created_at: DateTime<Utc>) -> Repo {
    std::fs::create_dir_all(dir).unwrap_or_else(|e| panic!("no folder: {e}"));
    let repo = Repo {
        id: RepoId::new(),
        path: dir.to_path_buf(),
        source_control: None,
        created_at,
    };
    store
        .insert_repo(&repo)
        .await
        .unwrap_or_else(|e| panic!("the folder was not stored: {e:?}"));
    repo
}

/// The token the test routes sit behind.
const DAEMON_TOKEN: &str = "test-daemon-token";

/// The daemon's routes over a manager, behind its token, in an `AppState` built as
/// `plugin_actions.rs`' `api_on` builds one (`sign_ins: None`): its other services have a
/// scratch home and a scripted harness that no route here calls.
pub struct Api {
    state: AppState,
    _home: TempDir,
}

/// [`Api`] over `manager`, its store and `bus`.
pub fn api(store: &Store, bus: &EventBus, manager: &PluginManager) -> Api {
    let home = TempDir::new().unwrap_or_else(|e| panic!("no scratch home: {e}"));
    let paths = Paths {
        home: home.path().join("home"),
    };
    paths
        .ensure_dirs()
        .unwrap_or_else(|e| panic!("no scratch home folders: {e:?}"));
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

impl Api {
    /// `GET uri` with the daemon's token: the answer's status, and its JSON (a text that is
    /// not JSON as a string).
    pub async fn get(&self, uri: &str) -> (u16, Value) {
        self.send(Method::GET, uri, Body::empty()).await
    }

    /// `POST uri` with the daemon's token and `body` as it is: the answer's status, and its
    /// JSON (a text that is not JSON as a string).
    pub async fn post(&self, uri: &str, body: &str) -> (u16, Value) {
        self.send(Method::POST, uri, Body::from(body.to_owned()))
            .await
    }

    async fn send(&self, method: Method, uri: &str, body: Body) -> (u16, Value) {
        let request = axum::http::Request::builder()
            .method(method)
            .uri(uri)
            .header(header::HOST, "127.0.0.1")
            .header(header::AUTHORIZATION, format!("Bearer {DAEMON_TOKEN}"))
            .body(body)
            .unwrap_or_else(|e| panic!("the request was not built: {e}"));
        let answer = router(self.state.clone())
            .oneshot(request)
            .await
            .unwrap_or_else(|e| panic!("the router failed: {e}"));
        let status = answer.status().as_u16();
        let bytes = axum::body::to_bytes(answer.into_body(), usize::MAX)
            .await
            .unwrap_or_else(|e| panic!("the answer was not read: {e}"));
        let text = String::from_utf8_lossy(&bytes).into_owned();
        (
            status,
            serde_json::from_str(&text).unwrap_or(Value::String(text)),
        )
    }
}

/// `manifest` loaded with `origin`, over a `LinkedRuntime` of `plugin` (10 s call timeout).
pub fn loaded(manifest: &str, origin: Origin, plugin: &Arc<HostPlugin>) -> LoadedPlugin {
    let manifest = Manifest::parse(manifest)
        .unwrap_or_else(|e| panic!("the test's manifest does not parse: {e}"));
    let runtime: Arc<dyn PluginRuntime> =
        Arc::new(LinkedRuntime::new(plugin.clone(), Duration::from_secs(10)));
    LoadedPlugin {
        manifest,
        origin,
        backend: Ok(PluginBackend::Code(runtime)),
        icons: Vec::new(),
        notes: Vec::new(),
    }
}

/// A manager over `store` and `bus` with `plugins` and `StaticSecrets` holding the made-up
/// value `test-token` for each plugin's `token` and `other` (a sync asks every declared
/// secret first, and one that does not resolve holds the plugin in `needs_auth`): its finder
/// searches only `scratch` (the test's own empty folder); loopback HTTP is allowed.
pub async fn manager(
    store: &Store,
    bus: &EventBus,
    scratch: &Path,
    plugins: Vec<LoadedPlugin>,
) -> PluginManager {
    let values: HashMap<(String, String), String> = plugins
        .iter()
        .flat_map(|plugin| {
            ["token", "other"].map(|key| {
                (
                    (plugin.manifest.id().to_string(), key.to_owned()),
                    "test-token".to_owned(),
                )
            })
        })
        .collect();
    PluginManager::start(
        store.clone(),
        bus.clone(),
        Arc::new(StaticSecrets(values)),
        plugins,
        config(scratch),
    )
    .await
    .unwrap_or_else(|e| panic!("the plugin manager did not start: {e:?}"))
}

/// The manager's configuration: loopback HTTP allowed, the finder searching only `scratch`.
fn config(scratch: &Path) -> ManagerConfig {
    ManagerConfig {
        http: HttpPolicy {
            allow_insecure_loopback: true,
            ..HttpPolicy::default()
        },
        commands: CommandFinder::new(vec![scratch.to_path_buf()]),
        ..ManagerConfig::default()
    }
}

/// [`manager`] with the daemon's own secrets service as its secret source, wired as the
/// daemon wires it: the service holds the manager's view. `home` is the test's own scratch
/// home (its secrets file is never read from the real one) and `scratch` the finder's only
/// folder.
pub async fn manager_with_secrets(
    store: &Store,
    bus: &EventBus,
    home: &Path,
    scratch: &Path,
    plugins: Vec<LoadedPlugin>,
) -> (PluginManager, SecretsService) {
    let paths = Paths {
        home: home.to_path_buf(),
    };
    let finder = CommandFinder::new(vec![scratch.to_path_buf()]);
    let service_bus = bus.clone();
    PluginManager::start_with_secrets(
        store.clone(),
        bus.clone(),
        plugins,
        config(scratch),
        |view, loaded| {
            let service = SecretsService::new(&paths, loaded, finder, service_bus, Some(view));
            (Arc::new(service.clone()), service)
        },
    )
    .await
    .unwrap_or_else(|e| panic!("the plugin manager did not start: {e:?}"))
}
