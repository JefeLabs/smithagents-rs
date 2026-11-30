//! Built-in agent providers, the plugin categories, and how the manager
//! honours, checks and refuses agent providers.
//!
//! Every command is a script a test writes into its own temporary folder,
//! the only place the manager's `CommandFinder` looks: no real `claude`,
//! `agy`, `codex`, `mise` or other installed program is found or run.
#![cfg(unix)]

use std::path::Path;
use std::sync::Arc;

use async_trait::async_trait;
use smithagents_core::plugin::PluginStatus;
use smithagents_plugin_host::{CallError, CallHandle, CommandFinder, PluginRuntime, StaticSecrets};
use smithagents_plugin_protocol::{HostMode, Manifest, SyncPage, SyncRequest};
use smithagents_server::events::EventBus;
use smithagents_server::plugins::{LoadedPlugin, ManagerConfig, Origin, PluginManager};
use smithagents_server::store::Store;
use tempfile::TempDir;

// ---------------------------------------------------------------------------
// Environment

/// A runtime that answers every sync with a contract error: no plugin here
/// is meant to sync.
struct Refusing;

#[async_trait]
impl PluginRuntime for Refusing {
    fn mode(&self) -> HostMode {
        HostMode::InProcess
    }

    async fn sync(&self, _call: CallHandle, _req: SyncRequest) -> Result<SyncPage, CallError> {
        Err(CallError::Contract {
            message: "these tests never sync".into(),
        })
    }
}

/// A manager over `plugins`, with a fresh in-memory store, no secrets, and
/// `bin` the only folder its commands are looked for in.
async fn start(plugins: Vec<LoadedPlugin>, bin: &Path) -> PluginManager {
    PluginManager::start(
        Store::open_in_memory().await.unwrap(),
        EventBus::new(256),
        Arc::new(StaticSecrets(Default::default())),
        plugins,
        ManagerConfig {
            commands: CommandFinder::new(vec![bin.to_path_buf()]),
            ..ManagerConfig::default()
        },
    )
    .await
    .unwrap()
}

/// The built-in plugin of the manifest `text`, with a [`Refusing`] runtime
/// and no icons or notes.
fn builtin(text: &str) -> LoadedPlugin {
    LoadedPlugin {
        manifest: Manifest::parse(text).unwrap(),
        origin: Origin::Builtin,
        runtime: Ok(Arc::new(Refusing)),
        icons: Vec::new(),
        notes: Vec::new(),
    }
}

async fn status(m: &PluginManager, id: &str) -> PluginStatus {
    m.get(id).await.expect("plugin listed")
}

// ---------------------------------------------------------------------------
// The categories

#[tokio::test]
async fn each_plugin_says_what_it_provides_in_the_table_s_order() {
    let bin = TempDir::new().unwrap();
    let head = |id: &str| {
        format!(
            "id = \"{id}\"\nname = \"N {id}\"\nversion = \"0.1.0\"\ncontract = 1\nhost = \"in-process\"\n"
        )
    };
    let resource = "[[resources]]\nkind = \"items\"\nlabel = \"Items\"\ninterval_secs = 3600\n";
    let vault = "[[commands]]\nname = \"vault-cli\"\nlabel = \"Vault\"\n\
                 [provides.secrets]\n[provides.secrets.command]\nname = \"vault-cli\"\nargs = [\"get\", \"{reference}\"]\n";
    let agent = "[[commands]]\nname = \"agent-cli\"\nlabel = \"Agent\"\n\
                 [provides.agent]\n[provides.agent.command]\nadapter = \"codex\"\ncommand = \"agent-cli\"\n";
    let m = start(
        vec![
            builtin(&format!("{}{resource}", head("records"))),
            builtin(&format!("{}{vault}", head("vault"))),
            builtin(&format!("{}{vault}{resource}", head("both"))),
            builtin(&format!("{}{agent}", head("agent"))),
            builtin(&format!(
                "{}[[commands]]\nname = \"plain-cli\"\nlabel = \"Plain\"\n",
                head("plain")
            )),
        ],
        bin.path(),
    )
    .await;
    for (id, want) in [
        ("records", &["context"][..]),
        ("vault", &["secrets"]),
        ("both", &["context", "secrets"]),
        ("agent", &["agent"]),
        ("plain", &[]),
    ] {
        assert_eq!(status(&m, id).await.provides, want, "{id}");
    }
    // Disabled, it still provides what it declares.
    assert_eq!(
        m.set_enabled("agent", false).await.unwrap().provides,
        ["agent"]
    );
}
