//! What a sandbox tool's check logs: the level, and what the line holds. A
//! file of its own, so the one global subscriber sees no other test's checks.
//! The test adapter stands in for the tool; no real tool is found or run.
#![cfg(unix)]

mod common;

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use smithagents_core::sandbox::{SandboxKind, SandboxState};
use smithagents_plugin_host::{CommandFinder, CommandOverride, OverrideTo, StaticSecrets};
use smithagents_plugin_protocol::Manifest;
use smithagents_server::events::EventBus;
use smithagents_server::plugins::{
    LoadedPlugin, ManagerConfig, Origin, PluginBackend, PluginManager,
};
use smithagents_server::sandbox::fake::FakeSandbox;
use smithagents_server::sandbox::machine::Machine;
use smithagents_server::sandbox::service::{SandboxConfig, SandboxService};
use smithagents_server::sandbox::{SandboxAdapters, ToolAnswer};
use smithagents_server::store::Store;
use tempfile::TempDir;

use common::logs::logs;
use common::sandbox::{box_words, canary, STRANDS_BOX_MANIFEST};

const UBUNTU_24_04: &str = "NAME=\"Ubuntu\"\nVERSION_ID=\"24.04\"\nID=ubuntu\n";

fn a_folder() -> TempDir {
    TempDir::new().unwrap_or_else(|e| panic!("no folder: {e}"))
}

/// A manager over the Strands Box manifest, whose finder reads `empty` only.
async fn manager(store: &Store, empty: &TempDir) -> PluginManager {
    let plugin = LoadedPlugin {
        manifest: Manifest::parse(STRANDS_BOX_MANIFEST)
            .unwrap_or_else(|e| panic!("the manifest is not valid: {e}")),
        origin: Origin::Builtin,
        backend: Ok(PluginBackend::ManifestOnly),
        icons: Vec::new(),
        notes: Vec::new(),
    };
    let config = ManagerConfig {
        isolation_adapters: vec![box_words()],
        commands: CommandFinder::new(vec![empty.path().to_path_buf()]),
        ..ManagerConfig::default()
    };
    PluginManager::start(
        store.clone(),
        EventBus::new(256),
        Arc::new(StaticSecrets(Default::default())),
        vec![plugin],
        config,
    )
    .await
    .unwrap_or_else(|e| panic!("the manager did not start: {e}"))
}

fn answer(state: SandboxState) -> ToolAnswer {
    ToolAnswer {
        state,
        version: Some("0.3.3".to_owned()),
        warnings: Vec::new(),
    }
}

/// The lines of the check's log that hold `state`.
fn lines(state: &str) -> Vec<String> {
    logs().lines_with(&["sandbox tool checked", &format!("state={state}")])
}

#[tokio::test]
async fn a_check_logs_at_info_when_its_state_changes_and_at_debug_when_it_does_not() {
    let logs = logs();
    let store = Store::open_in_memory()
        .await
        .unwrap_or_else(|e| panic!("no store: {e}"));
    let (bin, empty) = (a_folder(), a_folder());
    let tool = canary(bin.path(), "box");
    let plugins = manager(&store, &empty).await;
    let fake = Arc::new(FakeSandbox::new());
    let flag = CommandOverride {
        flag: "--box-bin".to_owned(),
        to: OverrideTo::Path(tool.clone()),
    };
    let service = SandboxService::new(
        SandboxConfig {
            adapters: SandboxAdapters::default().with(SandboxKind::StrandsBox, fake.clone()),
            dirs: vec![bin.path().to_path_buf()],
            flags: BTreeMap::from([(SandboxKind::StrandsBox, flag)]),
            guarded: true,
            machine: Machine::read("linux", "x86_64", None, Some(UBUNTU_24_04), true),
            home: Some("/path/to/home".into()),
        },
        plugins,
        store,
    );
    // From here the clock moves only when the test moves it.
    tokio::time::pause();

    fake.answering(answer(SandboxState::NotSignedIn));
    let _ = service.ready(SandboxKind::StrandsBox).await;
    let first = lines("not_signed_in");
    assert_eq!(first.len(), 1, "{first:?}");
    assert!(
        first[0].contains("INFO"),
        "the first check is at info: {first:?}"
    );
    assert!(first[0].contains("provider=strands_box"), "{first:?}");

    // The same state again, after the refusal is old enough to check again.
    tokio::time::advance(Duration::from_secs(11)).await;
    let _ = service.ready(SandboxKind::StrandsBox).await;
    let again = lines("not_signed_in");
    assert_eq!(again.len(), 2, "{again:?}");
    assert!(
        again[1].contains("DEBUG"),
        "the same state is at debug: {again:?}"
    );

    // A changed state is at info again.
    fake.answering(answer(SandboxState::Ready));
    tokio::time::advance(Duration::from_secs(11)).await;
    let _ = service.ready(SandboxKind::StrandsBox).await;
    let changed = lines("ready");
    assert_eq!(changed.len(), 1, "{changed:?}");
    assert!(
        changed[0].contains("INFO"),
        "a changed state is at info: {changed:?}"
    );

    // Every line of the check holds the provider and the state only: no path.
    let all = logs.lines_with(&["sandbox tool checked"]);
    assert_eq!(all.len(), 3, "{all:?}");
    let folder = bin.path().display().to_string();
    for line in &all {
        assert!(!line.contains(&folder), "a path is logged: {line}");
        assert!(!line.contains("/box"), "a path is logged: {line}");
        assert!(!line.contains("0.3.3"), "a version is logged: {line}");
    }
    assert!(
        !bin.path().join("ran").exists(),
        "no tool was run, only the stand-in"
    );
}
