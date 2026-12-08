//! A repository's git host: each repository's `origin`, made by the test with `git init` in
//! its own folder (a made-up address, never fetched from), and a plugin of the test's own.
mod common;

use std::cell::Cell;
use std::sync::Arc;

use chrono::{DateTime, TimeDelta, Utc};
use common::hosts::{
    add_folder, add_repo, api, host_manifest, loaded, manager, repository, role, synced, Api,
    HostPlugin, HOST,
};
use serde_json::json;
use smithagents_core::agent::Repo;
use smithagents_core::hosts::RepoHostState;
use smithagents_core::plugin::{PluginState, PluginStatus};
use smithagents_server::events::EventBus;
use smithagents_server::plugins::{LoadedPlugin, Origin, PluginManager};
use smithagents_server::store::Store;
use tempfile::TempDir;

const PLUG: &str = "hostplug";

/// A plugin to start: its id, its name, its `[provides.host]` text (or none) and its origin.
type Spec = (&'static str, &'static str, String, Origin);

/// A manager over its own store, its plugins and a folder for the repositories it reads.
struct Fx {
    store: Store,
    /// The only place the plugin manager's command finder searches: empty.
    _scratch: TempDir,
    /// Where the test's repositories are made.
    repos: TempDir,
    manager: PluginManager,
    /// What every plugin of the test answers its syncs from.
    plugin: Arc<HostPlugin>,
    api: Api,
    /// How many repositories the test has made.
    made: Cell<i64>,
}

impl Fx {
    async fn start(specs: Vec<Spec>) -> Fx {
        let plugin = Arc::new(HostPlugin::default());
        let plugins = specs
            .into_iter()
            .map(|(id, name, role, origin)| {
                loaded(&host_manifest(id, name, &role), origin, &plugin)
            })
            .collect();
        Fx::over(plugins, plugin).await
    }

    async fn start_loaded(plugins: Vec<LoadedPlugin>) -> Fx {
        Fx::over(plugins, Arc::new(HostPlugin::default())).await
    }

    async fn over(plugins: Vec<LoadedPlugin>, plugin: Arc<HostPlugin>) -> Fx {
        let store = Store::open_in_memory()
            .await
            .unwrap_or_else(|e| panic!("no store: {e:?}"));
        let bus = EventBus::new(4096);
        let scratch = TempDir::new().unwrap_or_else(|e| panic!("no scratch folder: {e}"));
        let repos = TempDir::new().unwrap_or_else(|e| panic!("no repositories folder: {e}"));
        let manager = manager(&store, &bus, scratch.path(), plugins).await;
        let api = api(&store, &bus, &manager);
        Fx {
            store,
            _scratch: scratch,
            repos,
            manager,
            plugin,
            api,
            made: Cell::new(0),
        }
    }

    /// One second after the repository made before it.
    fn next_created_at(&self) -> DateTime<Utc> {
        let start: DateTime<Utc> = "2026-11-01T00:00:00Z"
            .parse()
            .unwrap_or_else(|e| panic!("no start time: {e}"));
        self.made.set(self.made.get() + 1);
        start + TimeDelta::seconds(self.made.get())
    }

    /// A repository named `name` with source control and `origin` (when given).
    async fn repo(&self, name: &str, origin: Option<&str>) -> Repo {
        let created_at = self.next_created_at();
        add_repo(
            &self.store,
            &self.repos.path().join(name),
            origin,
            created_at,
        )
        .await
    }

    /// A folder named `name` with no source control.
    async fn folder(&self, name: &str) -> Repo {
        let created_at = self.next_created_at();
        add_folder(&self.store, &self.repos.path().join(name), created_at).await
    }

    async fn synced(&self, plugin: &str, resource: &str) {
        synced(&self.manager, plugin, resource).await;
    }

    /// Waits, for at most ten seconds, until the resource holds the record `item`: a sync
    /// still running when `synced` forced another one is not waited for there.
    async fn wait_for_record(&self, plugin: &str, resource: &str, item: &str) {
        let until = std::time::Instant::now() + std::time::Duration::from_secs(10);
        loop {
            if self.manager.link_keys(plugin, resource, item).await.is_ok() {
                return;
            }
            assert!(
                std::time::Instant::now() < until,
                "{plugin}.{resource} did not hold the record {item} within ten seconds"
            );
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
    }

    async fn status(&self, id: &str) -> PluginStatus {
        self.manager
            .get(id)
            .await
            .unwrap_or_else(|| panic!("no plugin {id}"))
    }
}

#[tokio::test]
async fn each_repository_with_source_control_reads_its_host_in_list_order() {
    let fx = Fx::start(vec![(PLUG, "Host Plug", role(&[HOST]), Origin::Builtin)]).await;
    fx.plugin.set_records(
        "repos",
        vec![repository(
            "git.example.com/octo/alpha",
            "git.example.com/octo/alpha",
        )],
    );
    fx.synced(PLUG, "repos").await;
    let alpha = fx
        .repo("alpha", Some("https://Git.Example.com/Octo/Alpha.git"))
        .await;
    let beta = fx
        .repo("beta", Some("git@git.example.com:octo/beta.git"))
        .await;
    let gamma = fx
        .repo("gamma", Some("https://git.example.org/team/gamma.git"))
        .await;
    let delta = fx
        .repo("delta", Some(&alpha.path.display().to_string()))
        .await;
    let epsilon = fx.repo("epsilon", None).await;
    // No source control: not listed.
    fx.folder("zeta").await;
    let (status, body) = fx.api.get("/v1/repos/hosts").await;
    assert_eq!(status, 200, "{body}");
    let ready = |repo: &Repo, identity: &str, listed: bool| {
        json!({
            "repo_id": repo.id.to_string(), "identity": identity, "plugin_id": PLUG,
            "plugin_name": "Host Plug", "state": "ready", "message": null,
            "pull_requests": true, "listed": listed,
        })
    };
    let none = |repo: &Repo, identity: Option<&str>, state: &str, message: &str| {
        json!({
            "repo_id": repo.id.to_string(), "identity": identity, "plugin_id": null,
            "plugin_name": null, "state": state, "message": message,
            "pull_requests": false, "listed": false,
        })
    };
    assert_eq!(
        body,
        json!([
            ready(&alpha, "git.example.com/octo/alpha", true),
            ready(&beta, "git.example.com/octo/beta", false),
            none(
                &gamma,
                Some("git.example.org/team/gamma"),
                "no_plugin",
                "No plugin serves git.example.org."
            ),
            none(
                &delta,
                None,
                "no_remote",
                "This repository has no remote named origin on a host."
            ),
            none(
                &epsilon,
                None,
                "no_remote",
                "This repository has no remote named origin on a host."
            ),
        ])
    );
    // The one function the routes share reads one repository the same.
    let one = smithagents_server::hosts::host_of(&fx.manager, &beta).await;
    assert_eq!(
        serde_json::to_value(one).unwrap_or_else(|e| panic!("not JSON: {e}")),
        body[1]
    );
}

#[tokio::test]
async fn a_turned_off_holder_reads_plugin_off_and_no_one_takes_over() {
    let fx = Fx::start(vec![
        ("alpha", "Alpha Host", role(&[HOST]), Origin::Builtin),
        ("beta", "Beta Host", role(&[HOST]), Origin::Builtin),
    ])
    .await;
    fx.manager
        .set_enabled("alpha", false)
        .await
        .unwrap_or_else(|e| panic!("alpha was not turned off: {e:?}"));
    let repo = fx
        .repo("alpha", Some("https://git.example.com/octo/alpha.git"))
        .await;
    let host = smithagents_server::hosts::host_of(&fx.manager, &repo).await;
    assert_eq!(
        (
            host.state,
            host.plugin_id.as_deref(),
            host.message.as_deref(),
            host.pull_requests,
            host.listed
        ),
        (
            RepoHostState::PluginOff,
            Some("alpha"),
            Some("Alpha Host serves git.example.com and is turned off. Turn on Alpha Host to open pull requests and clone with its sign-in."),
            false,
            false
        )
    );
}

#[tokio::test]
async fn a_holder_that_cannot_run_reads_unavailable_with_its_sentence() {
    // A refused sign-in: the holder is held in needs_auth.
    let fx = Fx::start(vec![(PLUG, "Host Plug", role(&[HOST]), Origin::Builtin)]).await;
    fx.plugin.refuse_syncs();
    fx.synced(PLUG, "repos").await;
    let PluginState::NeedsAuth { message, .. } = fx.status(PLUG).await.state else {
        panic!("not held")
    };
    let repo = fx
        .repo("alpha", Some("https://git.example.com/octo/alpha.git"))
        .await;
    let host = smithagents_server::hosts::host_of(&fx.manager, &repo).await;
    assert_eq!(
        (host.state, host.message),
        (
            RepoHostState::Unavailable,
            Some(format!("Host Plug cannot run now: {message}"))
        )
    );
    assert_eq!((host.pull_requests, host.listed), (false, false));
    // A holder that did not load.
    let failed = Fx::start_loaded(vec![LoadedPlugin {
        backend: Err("the component could not be read".into()),
        ..loaded(
            &host_manifest(PLUG, "Host Plug", &role(&[HOST])),
            Origin::Builtin,
            &Arc::new(HostPlugin::default()),
        )
    }])
    .await;
    let PluginState::LoadFailed { message } = failed.status(PLUG).await.state else {
        panic!("loaded")
    };
    let repo = failed
        .repo("alpha", Some("https://git.example.com/octo/alpha.git"))
        .await;
    let host = smithagents_server::hosts::host_of(&failed.manager, &repo).await;
    assert_eq!(host.state, RepoHostState::Unavailable);
    assert_eq!(
        host.message,
        Some(format!("Host Plug cannot run now: {message}"))
    );
}

#[tokio::test]
async fn a_holder_that_binds_no_pull_request_is_ready_without_them() {
    let fx = Fx::start(vec![(
        PLUG,
        "Host Plug",
        "[provides.host]\nhosts = [\"git.example.com\"]\n".into(),
        Origin::Builtin,
    )])
    .await;
    fx.plugin.set_records(
        "repos",
        vec![repository(
            "git.example.com/octo/alpha",
            "git.example.com/octo/alpha",
        )],
    );
    fx.synced(PLUG, "repos").await;
    let repo = fx
        .repo("alpha", Some("https://git.example.com/octo/alpha.git"))
        .await;
    let host = smithagents_server::hosts::host_of(&fx.manager, &repo).await;
    assert_eq!(
        (host.state, host.pull_requests, host.listed),
        (RepoHostState::Ready, false, false)
    );
}

#[tokio::test]
async fn a_repository_the_holder_does_not_list_logs_nothing() {
    let logs = common::logs::logs();
    let fx = Fx::start(vec![("quietplug", "Quiet", role(&[HOST]), Origin::Builtin)]).await;
    fx.plugin.set_records("repos", Vec::new());
    fx.synced("quietplug", "repos").await;
    let repo = fx
        .repo(
            "unlisted",
            Some("https://git.example.com/octo/unlisted.git"),
        )
        .await;
    let host = smithagents_server::hosts::host_of(&fx.manager, &repo).await;
    // The holder binds an action, so the listing is asked: `listed` is false because the
    // record is absent, not because the read never ran.
    assert_eq!(
        (host.state, host.pull_requests, host.listed),
        (RepoHostState::Ready, true, false)
    );
    // Not being listed is the ordinary case, not a record that could not be read.
    let lines = logs.lines_with(&["quietplug", "could not be read"]);
    assert!(lines.is_empty(), "{lines:?}");
}

#[tokio::test]
async fn a_record_the_holder_lists_afterwards_is_listed() {
    let fx = Fx::start(vec![("quietplug", "Quiet", role(&[HOST]), Origin::Builtin)]).await;
    fx.plugin.set_records("repos", Vec::new());
    fx.synced("quietplug", "repos").await;
    let repo = fx
        .repo(
            "unlisted",
            Some("https://git.example.com/octo/unlisted.git"),
        )
        .await;
    let host = smithagents_server::hosts::host_of(&fx.manager, &repo).await;
    assert!(!host.listed, "listed before the holder had the record");
    // The holder now has the record: the same read lists it, so the listing does run.
    fx.plugin.set_records(
        "repos",
        vec![repository(
            "git.example.com/octo/unlisted",
            "git.example.com/octo/unlisted",
        )],
    );
    fx.synced("quietplug", "repos").await;
    fx.wait_for_record("quietplug", "repos", "git.example.com/octo/unlisted")
        .await;
    let host = smithagents_server::hosts::host_of(&fx.manager, &repo).await;
    assert_eq!((host.pull_requests, host.listed), (true, true));
}

#[tokio::test]
async fn the_id_rule_lists_a_record_only_by_its_lower_case_identity() {
    let fx = Fx::start(vec![(PLUG, "Host Plug", role(&[HOST]), Origin::Builtin)]).await;
    fx.plugin.set_records(
        "repos",
        vec![
            // A value in mixed case: listed.
            repository("git.example.com/octo/alpha", "Git.Example.com/Octo/Alpha"),
            // An id that is not lower case: not listed.
            repository("git.example.com/Octo/Beta", "git.example.com/octo/beta"),
            // Another repository: not listed.
            repository("git.example.com/octo/gamma", "git.example.com/octo/other"),
        ],
    );
    fx.synced(PLUG, "repos").await;
    for (name, listed) in [("alpha", true), ("beta", false), ("gamma", false)] {
        let repo = fx
            .repo(
                name,
                Some(&format!("https://git.example.com/octo/{name}.git")),
            )
            .await;
        let host = smithagents_server::hosts::host_of(&fx.manager, &repo).await;
        assert_eq!(
            (host.state, host.listed),
            (RepoHostState::Ready, listed),
            "{name}"
        );
    }
}
