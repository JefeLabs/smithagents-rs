//! What the sign-in service reads of each plugin: its sign-in facts, from its
//! manifest and its raw state, with nothing run.
//!
//! The vault is the made-up `fake-vault` of `tests/common/vault.rs`, copied
//! into the test's own `bin`, the only place the manager's `CommandFinder`
//! looks: no real program is run, and the test checks that reading the facts
//! ran none.
#![cfg(unix)]

mod common;

use std::collections::HashMap;
use std::sync::Arc;

use serde_json::json;
use smithagents_core::plugin::PluginState;
use smithagents_plugin_host::StaticSecrets;
use smithagents_server::events::EventBus;
use smithagents_server::plugins::{
    LoadedPlugin, ManagerConfig, Origin, PluginManager, PluginSignIn,
};
use smithagents_server::store::{PluginConfig, Store};
use tempfile::TempDir;

use common::vault::{vault_plugin, vault_plugin_of, FakeVault};

/// A GitHub-like built-in plugin: a `gh` command labelled "GitHub CLI", a
/// `token` secret from `gh auth token`, and the table of the real plugin.
const GITHUB_LIKE: &str = r#"id = "github-like"
name = "GitHub Like"
version = "0.1.0"
contract = 1
host = "in-process"
hosts = ["api.example.com"]

[[commands]]
name = "gh"
label = "GitHub CLI"

[[secrets]]
key = "token"
label = "GitHub sign-in"
help = "Run: gh auth login"
from_command = { command = "gh", args = ["auth", "token"] }

[sign_in.command]
command = "gh"
sign_in = ["auth", "login"]
sign_out = ["auth", "logout"]
"#;

/// A plugin with one secret that has hosts and no `[sign_in]`.
fn plain(id: &str) -> String {
    format!(
        "id = \"{id}\"\nname = \"Plain {id}\"\nversion = \"1.0.0\"\ncontract = 1\n\
         host = \"in-process\"\nhosts = [\"api.example.com\"]\n\
         [[secrets]]\nkey = \"token\"\nlabel = \"Token\"\nhelp = \"Paste a token.\"\n"
    )
}

struct Fx {
    _dir: TempDir,
    vault: FakeVault,
    manager: PluginManager,
}

impl Fx {
    async fn new() -> Result<Fx, String> {
        let dir = TempDir::new().map_err(|e| e.to_string())?;
        let vault = FakeVault::new(dir.path());
        let plugins: Vec<LoadedPlugin> = vec![
            vault_plugin(),
            vault_plugin_of(GITHUB_LIKE, Origin::Builtin),
            vault_plugin_of(&plain("installed-plain"), Origin::Installed),
            vault_plugin_of(&plain("off-plain"), Origin::Installed),
        ];
        let store = Store::open_in_memory().await.map_err(|e| e.to_string())?;
        // An installed plugin starts disabled unless it was turned on.
        for (id, enabled) in [("installed-plain", true), ("off-plain", false)] {
            store
                .set_plugin_config(
                    id,
                    &PluginConfig {
                        enabled,
                        settings: json!({}),
                    },
                )
                .await
                .map_err(|e| e.to_string())?;
        }
        let cfg = ManagerConfig {
            commands: vault.finder(),
            ..ManagerConfig::default()
        };
        let manager = PluginManager::start(
            store,
            EventBus::new(256),
            Arc::new(StaticSecrets(HashMap::new())),
            plugins,
            cfg,
        )
        .await
        .map_err(|e| e.to_string())?;
        Ok(Fx {
            _dir: dir,
            vault,
            manager,
        })
    }
}

fn by_id<'a>(facts: &'a [PluginSignIn], id: &str) -> &'a PluginSignIn {
    facts
        .iter()
        .find(|f| f.plugin_id == id)
        .unwrap_or_else(|| panic!("no facts for {id}: {facts:?}"))
}

#[tokio::test]
async fn each_plugin_s_sign_in_facts_are_read_and_nothing_runs() {
    let fx = Fx::new().await.unwrap_or_else(|e| panic!("fixture: {e}"));
    let facts = fx.manager.sign_in_plugins().await;
    assert_eq!(
        facts
            .iter()
            .map(|f| f.plugin_id.as_str())
            .collect::<Vec<_>>(),
        ["fake-vault", "github-like", "installed-plain", "off-plain"],
        "sorted by id"
    );
    let vault = by_id(&facts, "fake-vault");
    assert!(vault.provider && vault.builtin && vault.enabled && vault.keys.is_empty());
    assert_eq!(vault.labels["fake-vault"], "Fake Vault CLI");
    assert_eq!(vault.name, "Fake Vault");
    assert_eq!(vault.state, PluginState::Ready);
    assert!(vault.decl.as_ref().is_some_and(|d| d.command.is_some()));
    assert_eq!(
        vault.helps["config"],
        "Set FAKE_VAULT_CONFIG where the daemon starts."
    );

    let gh = by_id(&facts, "github-like");
    assert_eq!(
        (gh.keys.clone(), gh.helps["token"].as_str()),
        (vec!["token".to_owned()], "Run: gh auth login")
    );
    assert!(!gh.provider && gh.builtin && gh.enabled);
    assert_eq!(gh.labels["gh"], "GitHub CLI");

    let installed = by_id(&facts, "installed-plain");
    assert!(!installed.builtin && installed.enabled && !installed.provider);
    assert!(installed.decl.is_none(), "no [sign_in] table");
    assert_eq!(
        installed.keys,
        ["token"],
        "a plugin without the table: every secret with hosts"
    );

    let off = by_id(&facts, "off-plain");
    assert!(!off.enabled);
    assert_eq!(off.state, PluginState::Disabled);
    assert!(
        fx.vault.calls().is_empty(),
        "reading the facts ran {:?}",
        fx.vault.calls()
    );
}
