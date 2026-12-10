//! Which plugin holds a git host, and what its status says of it. Every plugin is the test's
//! own, in the daemon's process, for `git.example.com` and `git.example.org`.
mod common;

use std::sync::Arc;

use common::hosts::{
    host_manifest, loaded, manager, manager_with_secrets, role, role_without_git, HostPlugin, HOST,
};
use smithagents_core::plugin::PluginStatus;
use smithagents_core::secrets::{SecretStatus, SecretsOverview};
use smithagents_server::events::EventBus;
use smithagents_server::plugins::{Origin, PluginManager};
use smithagents_server::secrets::SecretsService;
use smithagents_server::store::Store;
use tempfile::TempDir;

/// A plugin to start: its id, its name, its `[provides.host]` text (or none) and its origin.
type Spec = (&'static str, &'static str, String, Origin);

fn held_by(name: &str, host: &str) -> String {
    format!("{host} is held by {name}, which declared it first; this plugin's [provides.host] is not honoured for it.")
}

/// The not-honoured sentences of the host role in `status`.
fn host_notes(status: &PluginStatus) -> Vec<&str> {
    status
        .not_honoured
        .iter()
        .map(String::as_str)
        .filter(|s| s.contains("[provides.host]"))
        .collect()
}

/// A manager over its own store, and what a restart over the same store needs.
struct Fx {
    store: Store,
    bus: EventBus,
    /// The only place the plugin manager's command finder searches: empty.
    _scratch: TempDir,
    /// The home of the secrets service, when the test has one: its own, never the real one.
    _home: TempDir,
    manager: PluginManager,
    secrets: Option<SecretsService>,
}

impl Fx {
    async fn start(specs: Vec<Spec>) -> Fx {
        let store = Store::open_in_memory()
            .await
            .unwrap_or_else(|e| panic!("no store: {e:?}"));
        Fx::over(store, EventBus::new(4096), specs, false).await
    }

    /// [`Fx::start`] with the daemon's secrets service as the plugins' secret source.
    async fn start_with_secrets(specs: Vec<Spec>) -> Fx {
        let store = Store::open_in_memory()
            .await
            .unwrap_or_else(|e| panic!("no store: {e:?}"));
        Fx::over(store, EventBus::new(4096), specs, true).await
    }

    fn secrets(&self) -> &SecretsService {
        self.secrets
            .as_ref()
            .unwrap_or_else(|| panic!("the test started no secrets service"))
    }

    async fn over(store: Store, bus: EventBus, specs: Vec<Spec>, with_secrets: bool) -> Fx {
        let scratch = TempDir::new().unwrap_or_else(|e| panic!("no scratch folder: {e}"));
        let home = TempDir::new().unwrap_or_else(|e| panic!("no scratch home: {e}"));
        let plugins = specs
            .into_iter()
            .map(|(id, name, role, origin)| {
                loaded(
                    &host_manifest(id, name, &role),
                    origin,
                    &Arc::new(HostPlugin::default()),
                )
            })
            .collect();
        let (manager, secrets) = if with_secrets {
            let (manager, service) =
                manager_with_secrets(&store, &bus, home.path(), scratch.path(), plugins).await;
            (manager, Some(service))
        } else {
            (manager(&store, &bus, scratch.path(), plugins).await, None)
        };
        Fx {
            store,
            bus,
            _scratch: scratch,
            _home: home,
            manager,
            secrets,
        }
    }

    /// A new start over the same store and bus, the first manager shut down.
    async fn restart(&self, specs: Vec<Spec>) -> Fx {
        self.manager.shutdown().await;
        Fx::over(
            self.store.clone(),
            self.bus.clone(),
            specs,
            self.secrets.is_some(),
        )
        .await
    }

    async fn status(&self, id: &str) -> PluginStatus {
        self.manager
            .get(id)
            .await
            .unwrap_or_else(|| panic!("no plugin {id}"))
    }
}

#[tokio::test]
async fn the_first_plugin_that_names_a_host_holds_it_and_a_later_one_is_told_why() {
    let fx = Fx::start(vec![
        ("alpha", "Alpha Host", role(&[HOST]), Origin::Builtin),
        ("beta", "Beta Host", role(&[HOST]), Origin::Builtin),
    ])
    .await;
    assert_eq!(
        fx.manager.host_holder(HOST).map(|h| h.plugin_id),
        Some("alpha".to_owned())
    );
    let (alpha, beta) = (fx.status("alpha").await, fx.status("beta").await);
    assert_eq!(host_notes(&alpha), Vec::<&str>::new());
    assert_eq!(host_notes(&beta), [held_by("Alpha Host", HOST)]);
    assert_eq!(alpha.provides, ["context", "host"]);
    assert_eq!(beta.provides, ["context", "host"]);
    assert_eq!(alpha.git_hosts, [HOST]);
    assert_eq!(beta.git_hosts, Vec::<String>::new());
}

#[tokio::test]
async fn an_installed_plugin_listed_first_never_takes_a_built_in_s_host() {
    // Loaded first (its id sorts first), and kept: no refusal for an installed host plugin.
    let fx = Fx::start(vec![
        ("aaa-host", "Early Host", role(&[HOST]), Origin::Installed),
        ("zzz-host", "Late Host", role(&[HOST]), Origin::Builtin),
    ])
    .await;
    assert_eq!(
        fx.manager.host_holder(HOST).map(|h| h.plugin_id),
        Some("zzz-host".to_owned())
    );
    let early = fx.status("aaa-host").await;
    assert_eq!(host_notes(&early), [held_by("Late Host", HOST)]);
    assert_eq!(early.provides, ["context", "host"]);
    assert_eq!(host_notes(&fx.status("zzz-host").await), Vec::<&str>::new());
}

#[tokio::test]
async fn the_holder_keeps_its_host_whatever_its_enabled_state() {
    let plugins = || {
        vec![
            ("alpha", "Alpha Host", role(&[HOST]), Origin::Builtin),
            ("beta", "Beta Host", role(&[HOST]), Origin::Builtin),
        ]
    };
    let fx = Fx::start(plugins()).await;
    fx.manager
        .set_enabled("alpha", false)
        .await
        .unwrap_or_else(|e| panic!("alpha was not turned off: {e:?}"));
    assert_eq!(
        fx.manager.host_holder(HOST).map(|h| h.plugin_id),
        Some("alpha".to_owned())
    );
    // A new start over the same store, alpha stored as turned off.
    let again = fx.restart(plugins()).await;
    assert!(!again.status("alpha").await.enabled);
    assert_eq!(again.status("alpha").await.git_hosts, [HOST]);
    assert_eq!(
        again.manager.host_holder(HOST).map(|h| h.plugin_id),
        Some("alpha".to_owned())
    );
    assert_eq!(
        host_notes(&again.status("beta").await),
        [held_by("Alpha Host", HOST)]
    );
}

#[tokio::test]
async fn a_plugin_holds_the_hosts_no_earlier_plugin_named() {
    let fx = Fx::start(vec![
        ("alpha", "Alpha Host", role(&[HOST]), Origin::Builtin),
        (
            "beta",
            "Beta Host",
            role(&[HOST, "git.example.org"]),
            Origin::Builtin,
        ),
    ])
    .await;
    assert_eq!(
        fx.manager
            .host_holder("git.example.org")
            .map(|h| h.plugin_id),
        Some("beta".to_owned())
    );
    let beta = fx.status("beta").await;
    assert_eq!(host_notes(&beta), [held_by("Alpha Host", HOST)]);
    assert_eq!(beta.git_hosts, ["git.example.org"]);
}

#[tokio::test]
async fn git_hosts_lists_only_the_hosts_whose_role_gives_git_a_secret() {
    let fx = Fx::start(vec![
        (
            "plain",
            "Plain Host",
            role_without_git(&[HOST]),
            Origin::Builtin,
        ),
        (
            "keyed",
            "Keyed Host",
            role(&["git.example.org"]),
            Origin::Builtin,
        ),
    ])
    .await;
    let plain = fx.status("plain").await;
    assert_eq!(
        (plain.provides.clone(), plain.git_hosts.clone()),
        (vec!["context".to_owned(), "host".into()], vec![])
    );
    assert_eq!(
        fx.manager.host_holder(HOST).and_then(|h| h.git_secret),
        None
    );
    assert_eq!(
        fx.manager
            .host_holder("git.example.org")
            .and_then(|h| h.git_secret),
        Some("token".to_owned())
    );
}

#[tokio::test]
async fn a_plugin_without_the_role_holds_nothing() {
    let fx = Fx::start(vec![("records", "Records", String::new(), Origin::Builtin)]).await;
    let status = fx.status("records").await;
    assert_eq!(
        (status.provides, status.git_hosts),
        (vec!["context".to_owned()], vec![])
    );
    assert_eq!(fx.manager.host_holder(HOST), None);
}

/// `key`'s status among plugin `plugin`'s secrets in `overview`.
fn secret<'a>(overview: &'a SecretsOverview, plugin: &str, key: &str) -> &'a SecretStatus {
    overview
        .plugins
        .iter()
        .find(|p| p.plugin_id == plugin)
        .and_then(|p| p.secrets.iter().find(|s| s.key == key))
        .unwrap_or_else(|| panic!("no secret {plugin}.{key} in the overview"))
}

#[tokio::test]
async fn a_secret_says_the_hosts_git_is_given_it_for() {
    let fx = Fx::start_with_secrets(vec![
        ("alpha", "Alpha Host", role(&[HOST]), Origin::Builtin),
        (
            "beta",
            "Beta Host",
            role(&[HOST, "git.example.org"]),
            Origin::Builtin,
        ),
        (
            "plain",
            "Plain Host",
            role_without_git(&["git.example.net"]),
            Origin::Builtin,
        ),
    ])
    .await;
    let overview = fx.secrets().overview().await;
    assert_eq!(secret(&overview, "alpha", "token").git_hosts, [HOST]);
    assert_eq!(
        secret(&overview, "beta", "token").git_hosts,
        ["git.example.org"]
    );
    assert_eq!(
        secret(&overview, "plain", "token").git_hosts,
        Vec::<String>::new()
    );
    // A secret the role's `git` does not name is given to no host, whoever holds one.
    for plugin in ["alpha", "beta", "plain"] {
        assert_eq!(
            secret(&overview, plugin, "other").git_hosts,
            Vec::<String>::new(),
            "{plugin}"
        );
    }
    // The plugin's own status says the same hosts.
    assert_eq!(fx.status("beta").await.git_hosts, ["git.example.org"]);
}

#[tokio::test]
async fn the_answer_to_a_removed_pointer_says_the_hosts_too() {
    let fx = Fx::start_with_secrets(vec![(
        "alpha",
        "Alpha Host",
        role(&[HOST]),
        Origin::Builtin,
    )])
    .await;
    let git_secret = fx
        .secrets()
        .remove_pointer("alpha", "token")
        .await
        .unwrap_or_else(|e| panic!("the pointer was not removed: {e:?}"));
    assert_eq!(git_secret.git_hosts, [HOST]);
    let other = fx
        .secrets()
        .remove_pointer("alpha", "other")
        .await
        .unwrap_or_else(|e| panic!("the pointer was not removed: {e:?}"));
    assert_eq!(other.git_hosts, Vec::<String>::new());
}

#[test]
fn a_secret_s_status_from_an_older_daemon_reads_no_hosts() {
    let older = r#"{"key":"token","label":"Token","help":null,"origin":{"kind":"none"},"state":"unchecked","message":null,"checked_at":null}"#;
    let status: SecretStatus = serde_json::from_str(older)
        .unwrap_or_else(|e| panic!("an older daemon's status does not read: {e}"));
    assert!(status.git_hosts.is_empty());
}
