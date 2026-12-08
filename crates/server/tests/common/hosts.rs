//! A git host of the test's own, `git.example.com`, served by a plugin that runs in the
//! daemon's process: it runs no program and reaches no network.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use smithagents_plugin_host::{
    CommandFinder, HttpPolicy, LinkedRuntime, PluginRuntime, StaticSecrets,
};
use smithagents_plugin_protocol::{HostApi, Manifest, Plugin, PluginError, SyncPage, SyncRequest};
use smithagents_server::events::EventBus;
use smithagents_server::paths::Paths;
use smithagents_server::plugins::{
    LoadedPlugin, ManagerConfig, Origin, PluginBackend, PluginManager,
};
use smithagents_server::secrets::SecretsService;
use smithagents_server::store::Store;

/// The host the test plugins serve.
pub const HOST: &str = "git.example.com";

/// A host plugin's manifest (a repository resource `repos`, a ticket resource `issues`, the
/// action `open` and the secrets `token` and `other`) as plugin `id` named `name`, followed by `role` (a
/// `[provides.host]` table, or empty).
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

/// The plugin: each resource's sync answers one empty page.
#[derive(Default)]
pub struct HostPlugin {}

impl Plugin for HostPlugin {
    fn supports_actions(&self) -> bool {
        true
    }

    fn sync(&self, _host: &dyn HostApi, _req: SyncRequest) -> Result<SyncPage, PluginError> {
        Ok(SyncPage::new(Vec::new())
            .with_done(true)
            .with_snapshot_complete(true))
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
/// value `test-token` for each plugin's `token` and `other` (a sync asks every declared secret first, and
/// one that does not resolve holds the plugin in `needs_auth`): its finder searches only
/// `scratch` (the test's own empty folder); loopback HTTP is allowed.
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
