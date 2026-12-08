//! Isolation providers, honoured or refused: how the plugin manager lists
//! them and what discovery says of an installed one. Every manager's finder
//! reads a folder of the test's own that holds no program, so no `box` or
//! `sbx` is found or run.
#![cfg(unix)]

mod common;

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::sync::Arc;

use smithagents_core::plugin::PluginState;
use smithagents_core::sandbox::SandboxKind;
use smithagents_plugin_host::{CommandFinder, StaticSecrets};
use smithagents_plugin_protocol::Manifest;
use smithagents_server::events::EventBus;
use smithagents_server::plugins::{
    discover, LoadedPlugin, ManagerConfig, Origin, PluginBackend, PluginManager,
};
use smithagents_server::sandbox::AdapterWords;
use smithagents_server::store::Store;
use tempfile::TempDir;

use common::logs::logs;
use common::sandbox::{box_words, STRANDS_BOX_MANIFEST};

/// The plugin of the manifest `text`, from `origin`, that runs nothing.
fn plugin(text: &str, origin: Origin) -> LoadedPlugin {
    LoadedPlugin {
        manifest: Manifest::parse(text)
            .unwrap_or_else(|e| panic!("the manifest is not valid: {e}")),
        origin,
        backend: Ok(PluginBackend::ManifestOnly),
        icons: Vec::new(),
        notes: Vec::new(),
    }
}

/// A manager over `plugins` that has `adapters`, whose finder reads only
/// `bin`, a folder of the test's own.
async fn start(
    plugins: Vec<LoadedPlugin>,
    adapters: Vec<AdapterWords>,
    bin: &Path,
) -> PluginManager {
    let store = Store::open_in_memory()
        .await
        .unwrap_or_else(|e| panic!("no store: {e}"));
    let config = ManagerConfig {
        isolation_adapters: adapters,
        commands: CommandFinder::new(vec![bin.to_path_buf()]),
        ..ManagerConfig::default()
    };
    PluginManager::start(
        store,
        EventBus::new(256),
        Arc::new(StaticSecrets(Default::default())),
        plugins,
        config,
    )
    .await
    .unwrap_or_else(|e| panic!("the manager did not start: {e}"))
}

#[tokio::test]
async fn a_built_in_isolation_provider_says_isolation_and_is_listed() {
    let bin = TempDir::new().unwrap_or_else(|e| panic!("no folder: {e}"));
    let m = start(
        vec![plugin(STRANDS_BOX_MANIFEST, Origin::Builtin)],
        vec![box_words()],
        bin.path(),
    )
    .await;

    let providers = m.isolation_providers();
    assert_eq!(providers.len(), 1);
    assert_eq!(providers[0].plugin_id, "strands-box");
    assert_eq!(providers[0].kind, SandboxKind::StrandsBox);
    let status = m.get("strands-box").await.expect("the plugin is listed");
    assert_eq!(status.provides, ["isolation"]);
    assert!(status.not_honoured.is_empty(), "{:?}", status.not_honoured);
    // The finder's folder holds no `box`: nothing is found and nothing runs.
    assert!(
        matches!(status.state, PluginState::NeedsSetup { .. }),
        "{:?}",
        status.state
    );
}

/// The id of the installed provider: not the built-in one's, so discovery's
/// reserved-id check does not answer before the isolation refusal.
const INSTALLED_ID: &str = "box-installed";

/// `STRANDS_BOX_MANIFEST` with an id of its own.
fn installed_manifest() -> String {
    STRANDS_BOX_MANIFEST.replace("id = \"strands-box\"", &format!("id = \"{INSTALLED_ID}\""))
}

/// The installed manifest as a plugin directory's `plugin.toml` for
/// discovery: a WASM host with a dummy entry, which is never loaded.
fn installed_plugin_dir(root: &Path) -> std::path::PathBuf {
    let dir = root.join(INSTALLED_ID);
    let text = installed_manifest().replace(
        "host = \"in-process\"",
        "host = \"wasm\"\nentry = \"p.wasm\"",
    );
    let made = fs::create_dir_all(&dir)
        .and_then(|()| fs::write(dir.join("plugin.toml"), text))
        .and_then(|()| fs::write(dir.join("p.wasm"), b"x"));
    made.unwrap_or_else(|e| panic!("the plugin folder was not written: {e}"));
    for (path, mode) in [
        (root, 0o755),
        (dir.as_path(), 0o755),
        (&dir.join("plugin.toml"), 0o644),
        (&dir.join("p.wasm"), 0o644),
    ] {
        fs::set_permissions(path, fs::Permissions::from_mode(mode))
            .unwrap_or_else(|e| panic!("no mode for the plugin folder: {e}"));
    }
    dir
}

#[tokio::test]
async fn an_installed_isolation_provider_is_refused() {
    let log = logs();
    let bin = TempDir::new().unwrap_or_else(|e| panic!("no folder: {e}"));
    let m = start(
        vec![plugin(&installed_manifest(), Origin::Installed)],
        vec![box_words()],
        bin.path(),
    )
    .await;
    assert!(m.get(INSTALLED_ID).await.is_none(), "not listed");
    assert!(m.list().await.is_empty() && m.isolation_providers().is_empty());
    let line = log.lines_with(&["plugin rejected", &format!("plugin={INSTALLED_ID}")]);
    assert!(
        line.iter().any(|l| l.contains("reason=plugin.toml is not valid here: an installed plugin cannot provide sandboxes until approving a third party's commands is built")),
        "{line:?}"
    );

    // Discovery refuses the same plugin.toml before a manager sees it.
    let root = TempDir::new().unwrap_or_else(|e| panic!("no folder: {e}"));
    let dir = installed_plugin_dir(root.path());
    let (found, rejected) = discover(None, root.path());
    assert!(found.is_empty(), "{found:?}");
    let reason = rejected
        .into_iter()
        .find(|r| r.dir == dir)
        .unwrap_or_else(|| panic!("{dir:?} was not rejected"))
        .reason;
    assert_eq!(
        reason,
        "plugin.toml is not valid here: an installed plugin cannot provide sandboxes until approving a third party's commands is built"
    );
}

#[tokio::test]
async fn a_manager_with_no_adapter_honours_no_isolation_provider() {
    let bin = TempDir::new().unwrap_or_else(|e| panic!("no folder: {e}"));
    let m = start(
        vec![plugin(STRANDS_BOX_MANIFEST, Origin::Builtin)],
        Vec::new(),
        bin.path(),
    )
    .await;

    assert!(m.isolation_providers().is_empty());
    let status = m.get("strands-box").await.expect("the plugin still loads");
    assert_eq!(status.provides, ["isolation"]);
    assert_eq!(
        status.not_honoured,
        ["[provides.isolation.command] names the adapter \"strands_box\", which this daemon does not have, so it is unsupported here and provides no sandbox"]
    );
}
