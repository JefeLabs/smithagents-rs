//! The WebAssembly runtime: the conformance suite, the limits and the sandbox,
//! against the fixture components packed by `smithagents-plugins-tool`.

mod common;

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use smithagents_plugin_host::{
    CallError, CallPurpose, LoadError, PluginRuntime, WasmEngine, WasmLimits, WasmRuntime,
};
use smithagents_plugin_protocol::{
    ActionPlan, ActionRequest, HostMode, Manifest, SyncPage, SyncRequest, NO_ACTIONS,
};
use smithagents_plugins_tool::pack_fixtures_once;

use common::{fixture_services, TestServer};

/// The entry file of a packed fixture, as its manifest names it.
fn component(id: &str) -> PathBuf {
    let dir = pack_fixtures_once().dir.join(id);
    let manifest = std::fs::read_to_string(dir.join("plugin.toml")).unwrap();
    let manifest = Manifest::parse(&manifest).unwrap();
    dir.join(manifest.entry.unwrap())
}

async fn load(engine: &WasmEngine, limits: WasmLimits) -> WasmRuntime {
    WasmRuntime::load(engine, &component("fixture-wasm"), limits)
        .await
        .unwrap()
}

async fn call(
    runtime: &WasmRuntime,
    resource: &str,
    settings: Value,
) -> Result<SyncPage, CallError> {
    let req = SyncRequest {
        resource: resource.into(),
        cursor: None,
        settings,
    };
    runtime
        .sync(fixture_services().begin_call(CallPurpose::Sync), req)
        .await
}

fn limit(what: &str) -> CallError {
    CallError::Limit { what: what.into() }
}

#[tokio::test(flavor = "multi_thread")]
async fn conformance() {
    let server = TestServer::start().await;
    let engine = WasmEngine::new(None).unwrap();
    let limits = WasmLimits {
        call_timeout: Duration::from_millis(200),
        ..WasmLimits::default()
    };
    let runtime = load(&engine, limits).await;
    assert_eq!(runtime.mode(), HostMode::Wasm);
    common::conformance::run(Arc::new(runtime), fixture_services(), &server).await;
}

#[test]
fn the_default_limits_are_the_plan_decisions() {
    let limits = WasmLimits::default();
    assert_eq!(limits.memory_bytes, 64 * 1024 * 1024);
    assert_eq!(limits.cpu, Duration::from_secs(10));
    assert_eq!(limits.call_timeout, Duration::from_secs(60));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_spinning_guest_hits_the_cpu_limit() {
    let engine = WasmEngine::new(None).unwrap();
    let limits = WasmLimits {
        cpu: Duration::from_millis(500),
        ..WasmLimits::default()
    };
    let runtime = load(&engine, limits).await;
    let started = Instant::now();
    assert_eq!(call(&runtime, "spin", json!({})).await, Err(limit("cpu")));
    assert!(
        started.elapsed() < Duration::from_secs(3),
        "{:?}",
        started.elapsed()
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_spinning_guest_is_stopped_at_the_call_timeout_before_its_cpu_budget() {
    let engine = WasmEngine::new(None).unwrap();
    let limits = WasmLimits {
        cpu: Duration::from_secs(10),
        call_timeout: Duration::from_millis(300),
        ..WasmLimits::default()
    };
    let runtime = load(&engine, limits).await;
    let started = Instant::now();
    assert_eq!(
        call(&runtime, "spin", json!({})).await,
        Err(CallError::Timeout)
    );
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "{:?}",
        started.elapsed()
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn waiting_on_the_host_does_not_use_the_cpu_budget() {
    // The guest sleeps through a host clock for longer than its CPU budget.
    let engine = WasmEngine::new(None).unwrap();
    let limits = WasmLimits {
        cpu: Duration::from_millis(300),
        call_timeout: Duration::from_secs(10),
        ..WasmLimits::default()
    };
    let runtime = load(&engine, limits).await;
    let page = call(&runtime, "sleep", json!({ "ms": "1000" }))
        .await
        .unwrap();
    assert!(page.done);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_growing_guest_hits_the_memory_limit_and_the_next_call_works() {
    let engine = WasmEngine::new(None).unwrap();
    let runtime = load(&engine, WasmLimits::default()).await;
    assert_eq!(
        call(&runtime, "bloat", json!({})).await,
        Err(limit("memory"))
    );
    let page = call(&runtime, "items", json!({})).await.unwrap();
    assert_eq!(page.upserts.len(), 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn forever_returns_ordinary_pages() {
    // Stopping a run that never ends is the scheduler's page budget.
    let engine = WasmEngine::new(None).unwrap();
    let runtime = load(&engine, WasmLimits::default()).await;
    for _ in 0..3 {
        let page = call(&runtime, "forever", json!({})).await.unwrap();
        assert!(!page.done);
        assert_eq!(page.next_cursor.as_deref(), Some("again"));
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_guest_that_imports_the_filesystem_is_refused_at_load() {
    let engine = WasmEngine::new(None).unwrap();
    let path = component("fixture-wasm-fs");
    match WasmRuntime::load(&engine, &path, WasmLimits::default()).await {
        Err(LoadError::MissingImport { message }) => {
            assert!(message.contains("wasi:filesystem"), "{message}");
        }
        Err(other) => panic!("expected MissingImport, got {other:?}"),
        Ok(_) => panic!("a guest importing the filesystem was loaded"),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_text_file_is_invalid() {
    let engine = WasmEngine::new(None).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("plugin.wasm");
    std::fs::write(&path, "(component)").unwrap();
    match WasmRuntime::load(&engine, &path, WasmLimits::default()).await {
        Err(LoadError::Invalid { .. }) => {}
        Err(other) => panic!("expected Invalid, got {other:?}"),
        Ok(_) => panic!("a text file was loaded"),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_missing_file_is_an_io_error() {
    let engine = WasmEngine::new(None).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("absent.wasm");
    match WasmRuntime::load(&engine, &path, WasmLimits::default()).await {
        Err(LoadError::Io(_)) => {}
        Err(other) => panic!("expected Io, got {other:?}"),
        Ok(_) => panic!("a missing file was loaded"),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_component_over_64_mib_is_refused_before_it_is_read() {
    let engine = WasmEngine::new(None).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("plugin.wasm");
    // Sparse: no 64 MiB is written to disk.
    let file = std::fs::File::create(&path).unwrap();
    file.set_len(64 * 1024 * 1024 + 1).unwrap();
    drop(file);
    match WasmRuntime::load(&engine, &path, WasmLimits::default()).await {
        Err(LoadError::Refused { message }) => {
            assert_eq!(message, "the component file is larger than 64 MiB");
        }
        Err(other) => panic!("expected Refused, got {other:?}"),
        Ok(_) => panic!("an oversized file was loaded"),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn ten_concurrent_calls_on_one_runtime_all_succeed() {
    let engine = WasmEngine::new(None).unwrap();
    let runtime = Arc::new(load(&engine, WasmLimits::default()).await);
    let mut calls = tokio::task::JoinSet::new();
    for _ in 0..10 {
        let runtime = Arc::clone(&runtime);
        calls.spawn(async move { call(&runtime, "items", json!({})).await });
    }
    let mut done = 0;
    while let Some(result) = calls.join_next().await {
        assert_eq!(result.unwrap().unwrap().upserts.len(), 2);
        done += 1;
    }
    assert_eq!(done, 10);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_cached_component_loads_again() {
    let cache = tempfile::tempdir().unwrap();
    let engine = WasmEngine::new(Some(cache.path())).unwrap();
    load(&engine, WasmLimits::default()).await;
    let again = load(&engine, WasmLimits::default()).await;
    let page = call(&again, "items", json!({})).await.unwrap();
    assert_eq!(page.upserts.len(), 2);
}

async fn load_with_actions(engine: &WasmEngine, limits: WasmLimits) -> WasmRuntime {
    WasmRuntime::load_with_actions(engine, &component("fixture-wasm"), limits)
        .await
        .unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn actions() {
    let server = TestServer::start().await;
    let engine = WasmEngine::new(None).unwrap();
    let limits = WasmLimits {
        call_timeout: Duration::from_millis(200),
        ..WasmLimits::default()
    };
    let runtime = load_with_actions(&engine, limits).await;
    assert_eq!(runtime.mode(), HostMode::Wasm);
    common::conformance::actions(&runtime, &server).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_component_loaded_with_its_actions_syncs_as_before() {
    let server = TestServer::start().await;
    let engine = WasmEngine::new(None).unwrap();
    let limits = WasmLimits {
        call_timeout: Duration::from_millis(200),
        ..WasmLimits::default()
    };
    let runtime = load_with_actions(&engine, limits).await;
    common::conformance::run(Arc::new(runtime), fixture_services(), &server).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_component_loaded_for_contract_1_carries_out_no_actions() {
    let server = TestServer::start().await;
    let engine = WasmEngine::new(None).unwrap();
    // `WasmRuntime::load`, as for a manifest of contract 1.
    let runtime = load(&engine, WasmLimits::default()).await;
    let no_actions = CallError::Contract {
        message: NO_ACTIONS.into(),
    };
    // `checked-note` would read the server first: nothing is called.
    let req = ActionRequest {
        action: "checked-note".into(),
        resource: None,
        target: None,
        inputs: json!({}),
        settings: json!({ "url": server.url("/ok") }),
    };
    let plan_call = fixture_services().begin_call(CallPurpose::Plan);
    assert_eq!(
        runtime.plan_action(plan_call, req.clone()).await,
        Err(no_actions.clone())
    );
    let plan = ActionPlan {
        summary: "Add a note".into(),
        details: Vec::new(),
        requests: Vec::new(),
        source_version: None,
    };
    let complete_call = fixture_services().begin_call(CallPurpose::Complete);
    assert_eq!(
        runtime
            .complete_action(complete_call, req, plan, Vec::new())
            .await,
        Err(no_actions)
    );
    server.assert_untouched();
    // And it still syncs `items` as the conformance suite checks.
    let page = call(&runtime, "items", json!({})).await.unwrap();
    assert_eq!(page.upserts.len(), 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn timeout_on_inflight_http_and_trap_leave_wasm_runtime_reusable() {
    let server = TestServer::start().await;
    let engine = WasmEngine::new(None).unwrap();
    let limits = WasmLimits {
        call_timeout: Duration::from_millis(150),
        ..WasmLimits::default()
    };
    let runtime = load(&engine, limits).await;

    let started = Instant::now();
    let res = call(&runtime, "http", json!({ "url": server.url("/slow") })).await;
    assert_eq!(res, Err(CallError::Timeout));
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "timed-out HTTP call waited too long: {:?}",
        started.elapsed()
    );

    let page = call(&runtime, "items", json!({})).await.unwrap();
    assert_eq!(page.upserts.len(), 2);

    assert!(matches!(
        call(&runtime, "panic", json!({})).await,
        Err(CallError::Crashed { .. })
    ));

    let page = call(&runtime, "items", json!({})).await.unwrap();
    assert_eq!(page.upserts.len(), 2);
}
