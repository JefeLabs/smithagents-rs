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
use smithagents_core::agent::{Repo, SourceControl};
use smithagents_core::ids::RepoId;
use smithagents_plugin_host::{
    CommandFinder, HttpPolicy, LinkedRuntime, PluginRuntime, StaticSecrets,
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
}

/// A record of a `repos` resource: id `id`, its `repository` field `value`.
pub fn repository(id: &str, value: &str) -> Item {
    Item::new(id, id).with_fields(json!({ "repository": value }))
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
        let request = axum::http::Request::builder()
            .method(Method::GET)
            .uri(uri)
            .header(header::HOST, "127.0.0.1")
            .header(header::AUTHORIZATION, format!("Bearer {DAEMON_TOKEN}"))
            .body(Body::empty())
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
