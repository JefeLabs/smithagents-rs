//! The clone's address, its credential, its refusals and the route's choice, with a test plugin for git.example.com.
mod common;

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use async_trait::async_trait;
use common::clone::{ADDRESS, TOKEN};
use common::hosts::{
    host_manifest, loaded, manager, role, role_without_git, synced, HostPlugin, HOST,
};
use smithagents_core::agent::MAX_CLONE_SOURCE_BYTES;
use smithagents_core::plugin::{PluginState, PluginStatus};
use smithagents_plugin_host::{Secret, SecretError, SecretSource, Unresolved};
use smithagents_plugin_protocol::PluginId;
use smithagents_server::events::EventBus;
use smithagents_server::hosts::CloneCode::{
    CloneNotHttps as NotHttps, InvalidCloneSource as Invalid,
};
use smithagents_server::hosts::{
    clone_credential, clone_source, CLONE_NOT_HTTPS, INVALID_CLONE_SOURCE,
};
use smithagents_server::plugins::{Origin, PluginManager};
use smithagents_server::store::Store;
use tempfile::TempDir;

const PLUG: &str = "hostplug";

/// A plugin to start: its id, its name, its `[provides.host]` text and its origin.
type Spec = (&'static str, &'static str, String, Origin);

/// A manager over its own store and plugins.
struct Fx {
    /// The only place the plugin manager's command finder searches: empty.
    _scratch: TempDir,
    manager: PluginManager,
    /// What every plugin of the test answers its syncs from.
    plugin: Arc<HostPlugin>,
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
        let store = Store::open_in_memory()
            .await
            .unwrap_or_else(|e| panic!("no store: {e:?}"));
        let bus = EventBus::new(4096);
        let scratch = TempDir::new().unwrap_or_else(|e| panic!("no scratch folder: {e}"));
        let manager = manager(&store, &bus, scratch.path(), plugins).await;
        Fx {
            _scratch: scratch,
            manager,
            plugin,
        }
    }

    async fn synced(&self, plugin: &str, resource: &str) {
        synced(&self.manager, plugin, resource).await;
    }

    async fn status(&self, id: &str) -> PluginStatus {
        self.manager
            .get(id)
            .await
            .unwrap_or_else(|| panic!("no plugin {id}"))
    }
}

/// One plugin, `hostplug`, built in, with `role` as its `[provides.host]`.
fn holder(role: String) -> Vec<Spec> {
    vec![(PLUG, "Host Plug", role, Origin::Builtin)]
}

/// A secret source that counts what it is asked: the made-up token for `(hostplug, token)`,
/// or, made with [`Counting::refusing`], nothing for anything.
struct Counting {
    asked: AtomicUsize,
    refuses: bool,
}

impl Counting {
    fn new() -> Counting {
        Counting {
            asked: AtomicUsize::new(0),
            refuses: false,
        }
    }

    fn refusing() -> Counting {
        Counting {
            asked: AtomicUsize::new(0),
            refuses: true,
        }
    }

    fn count(&self) -> usize {
        self.asked.load(Ordering::SeqCst)
    }
}

#[async_trait]
impl SecretSource for Counting {
    async fn get(&self, _: &PluginId, _: &str) -> Result<Option<Secret>, SecretError> {
        Ok(None)
    }

    async fn resolve(&self, plugin: &PluginId, key: &str) -> Result<Secret, Unresolved> {
        self.asked.fetch_add(1, Ordering::SeqCst);
        if !self.refuses && plugin.to_string() == PLUG && key == "token" {
            Ok(Secret::new(TOKEN))
        } else {
            Err(Unresolved("nothing is configured for it".to_owned()))
        }
    }
}

#[test]
fn an_address_is_taken_only_as_an_https_address_of_a_hosted_repository() {
    let long = format!(
        "https://git.example.com/octo/{}",
        "a".repeat(MAX_CLONE_SOURCE_BYTES)
    );
    for (text, code) in [
        ("http://git.example.com/octo/alpha.git", NotHttps),
        ("HTTP://git.example.com/octo/alpha.git", NotHttps),
        ("ssh://git@git.example.com/octo/alpha.git", NotHttps),
        ("git://git.example.com/octo/alpha.git", NotHttps),
        ("file:///path/to/alpha", NotHttps),
        ("git@git.example.com:octo/alpha.git", NotHttps),
        ("HTTPS://git.example.com/octo/alpha.git", Invalid),
        ("https://user@git.example.com/octo/alpha.git", Invalid),
        (
            "https://user:password@git.example.com/octo/alpha.git",
            Invalid,
        ),
        ("https://git.example.com:8443/octo/alpha.git", Invalid),
        ("https://git.example.com./octo/alpha.git", Invalid),
        ("https://git_example.com/octo/alpha.git", Invalid),
        // U+212A KELVIN SIGN would lower-case to `k` with `to_lowercase`: a host outside
        // ASCII is refused.
        ("https://\u{212A}.example.com/octo/alpha.git", Invalid),
        ("https://git.example.com/octo/alpha.git?tab=1", Invalid),
        ("https://git.example.com/octo/alpha.git#top", Invalid),
        ("https://git.example.com/alpha", Invalid),
        ("https://git.example.com/octo/../alpha", Invalid),
        ("https://git.example.com/octo/al pha", Invalid),
        ("https://git.example.com/octo/al\u{200b}pha", Invalid),
        ("https://git.example.com", Invalid),
        ("/path/to/alpha", Invalid),
        ("", Invalid),
        (long.as_str(), Invalid),
    ] {
        let Err(refused) = clone_source(text) else {
            panic!("{text} was taken");
        };
        assert_eq!(refused.code, code, "{text}");
        let want = if code == NotHttps {
            CLONE_NOT_HTTPS
        } else {
            INVALID_CLONE_SOURCE
        };
        assert_eq!(refused.sentence, want, "{text}");
    }
    let Ok(source) = clone_source("https://Git.Example.com/Octo/Alpha.git") else {
        panic!("a plain address was refused");
    };
    assert_eq!(
        (source.address(), source.host(), source.identity()),
        (
            "https://Git.Example.com/Octo/Alpha.git",
            "git.example.com",
            "git.example.com/octo/alpha"
        )
    );
    assert!(!format!("{source:?}").contains("Octo"));
}

#[tokio::test]
async fn a_credential_is_given_only_for_a_host_its_holder_names_exactly() {
    let fx = Fx::start(holder(role(&[HOST]))).await;
    let secrets = Counting::new();
    for host in [
        "sub.git.example.com",
        "git.example.com.example.org",
        "xgit.example.com",
        "git.example.co",
        "example.com",
    ] {
        let Ok(source) = clone_source(&format!("https://{host}/octo/alpha.git")) else {
            panic!("{host} was refused as an address");
        };
        assert!(
            clone_credential(&fx.manager, &secrets, &source)
                .await
                .is_none(),
            "{host}"
        );
    }
    assert_eq!(secrets.count(), 0, "a secret was resolved for another host");
    for address in [ADDRESS, "https://GIT.example.com/octo/alpha.git"] {
        let Ok(source) = clone_source(address) else {
            panic!("{address} was refused");
        };
        let Some(given) = clone_credential(&fx.manager, &secrets, &source).await else {
            panic!("no credential for {address}");
        };
        assert_eq!(
            (given.plugin_id.as_str(), given.plugin_name.as_str()),
            (PLUG, "Host Plug")
        );
        assert_eq!(
            (
                given.credential.user.as_str(),
                given.credential.host.as_str()
            ),
            ("x-access-token", HOST)
        );
        assert_eq!(given.credential.token.expose(), TOKEN);
        assert!(!format!("{given:?}").contains(TOKEN));
    }
    // The hosts the status names are the hosts git can be given the secret for.
    assert_eq!(fx.status(PLUG).await.git_hosts, vec![HOST.to_owned()]);
}

#[tokio::test]
async fn no_credential_without_a_ready_holder_whose_role_gives_git() {
    let Ok(source) = clone_source(ADDRESS) else {
        panic!("the address was refused");
    };
    let secrets = Counting::new();
    let fx = Fx::start(holder(role_without_git(&[HOST]))).await;
    assert!(
        clone_credential(&fx.manager, &secrets, &source)
            .await
            .is_none(),
        "a role without git"
    );
    let fx = Fx::start(holder(role(&[HOST]))).await;
    fx.manager
        .set_enabled(PLUG, false)
        .await
        .unwrap_or_else(|e| panic!("the plugin was not turned off: {e:?}"));
    assert!(
        clone_credential(&fx.manager, &secrets, &source)
            .await
            .is_none(),
        "a holder turned off"
    );
    let fx = Fx::start(holder(role(&[HOST]))).await;
    fx.plugin.refuse_syncs();
    fx.synced(PLUG, "repos").await;
    let PluginState::NeedsAuth { .. } = fx.status(PLUG).await.state else {
        panic!("the holder is not held");
    };
    assert!(
        clone_credential(&fx.manager, &secrets, &source)
            .await
            .is_none(),
        "a holder that cannot run"
    );
    assert_eq!(
        secrets.count(),
        0,
        "a secret was resolved for a holder that cannot give it"
    );
    let fx = Fx::start(holder(role(&[HOST]))).await;
    let refusing = Counting::refusing();
    assert!(
        clone_credential(&fx.manager, &refusing, &source)
            .await
            .is_none(),
        "a secret that does not resolve"
    );
    assert_eq!(refusing.count(), 1);
}
