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
    dir.join(manifest.entry().unwrap())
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
    let req = SyncRequest::new(resource, None, settings);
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
    let cache_dir = cache.path().join("wasm");
    let engine = WasmEngine::new(Some(&cache_dir)).unwrap();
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
    let req = ActionRequest::new(
        "checked-note",
        json!({}),
        json!({ "url": server.url("/ok") }),
    );
    let plan_call = fixture_services().begin_call(CallPurpose::Plan);
    assert_eq!(
        runtime.plan_action(plan_call, req.clone()).await,
        Err(no_actions.clone())
    );
    let plan = ActionPlan::new("Add a note", Vec::new());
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

#[cfg(unix)]
#[test]
fn cache_dir_rejects_symlinks_lax_perms_and_unsafe_ancestors() {
    use std::os::unix::fs::{symlink, PermissionsExt};

    let tmp = tempfile::tempdir().unwrap();

    let file_path = tmp.path().join("not-a-dir");
    std::fs::write(&file_path, b"x").unwrap();
    assert!(matches!(
        WasmEngine::new(Some(&file_path)),
        Err(LoadError::Refused { .. })
    ));

    let real = tmp.path().join("real");
    std::fs::create_dir(&real).unwrap();
    std::fs::set_permissions(&real, std::fs::Permissions::from_mode(0o700)).unwrap();
    let link = tmp.path().join("link");
    symlink(&real, &link).unwrap();
    assert!(matches!(
        WasmEngine::new(Some(&link)),
        Err(LoadError::Refused { .. })
    ));

    let sym_sub = link.join("nested");
    assert!(matches!(
        WasmEngine::new(Some(&sym_sub)),
        Err(LoadError::Refused { .. })
    ));

    let lax = tmp.path().join("lax");
    std::fs::create_dir(&lax).unwrap();
    std::fs::set_permissions(&lax, std::fs::Permissions::from_mode(0o755)).unwrap();
    assert!(matches!(
        WasmEngine::new(Some(&lax)),
        Err(LoadError::Refused { .. })
    ));

    let unsafe_parent = tmp.path().join("world-writable");
    std::fs::create_dir(&unsafe_parent).unwrap();
    std::fs::set_permissions(&unsafe_parent, std::fs::Permissions::from_mode(0o777)).unwrap();
    assert!(matches!(
        WasmEngine::new(Some(&unsafe_parent.join("cache"))),
        Err(LoadError::Refused { .. })
    ));

    // Fresh leaf inside safe 0o700 parent succeeds and is created 0o700.
    let fresh = real.join("wasm-cache");
    assert!(WasmEngine::new(Some(&fresh)).is_ok());
    let mode = std::fs::metadata(&fresh).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o700);
}

#[tokio::test(flavor = "multi_thread")]
async fn compile_bomb_component_is_refused_before_compilation() {
    use wasm_encoder::{
        CodeSection, Component, Function, FunctionSection, Module, ModuleSection, TypeSection,
        ValType,
    };

    let engine = WasmEngine::new(None).unwrap();
    let dir = tempfile::tempdir().unwrap();

    // Case 1: core module declaring 25_001 types inside a component.
    let mut types = TypeSection::new();
    for _ in 0..25_001 {
        types.ty().function([], []);
    }
    let mut m1 = Module::new();
    m1.section(&types);
    let mut c1 = Component::new();
    c1.section(&ModuleSection(&m1));
    let p1 = dir.path().join("many-types.wasm");
    std::fs::write(&p1, c1.finish()).unwrap();
    assert!(matches!(
        WasmRuntime::load(&engine, &p1, WasmLimits::default()).await,
        Err(LoadError::Refused { .. })
    ));

    // Case 2: function body declaring 10_001 locals inside a component.
    let mut t2 = TypeSection::new();
    t2.ty().function([], []);
    let mut f2 = FunctionSection::new();
    f2.function(0);
    let mut code = CodeSection::new();
    let mut func = Function::new([(10_001, ValType::I32)]);
    func.instruction(&wasm_encoder::Instruction::End);
    code.function(&func);
    let mut m2 = Module::new();
    m2.section(&t2);
    m2.section(&f2);
    m2.section(&code);
    let mut c2 = Component::new();
    c2.section(&ModuleSection(&m2));
    let p2 = dir.path().join("many-locals.wasm");
    std::fs::write(&p2, c2.finish()).unwrap();
    assert!(matches!(
        WasmRuntime::load(&engine, &p2, WasmLimits::default()).await,
        Err(LoadError::Refused { .. })
    ));
}

#[tokio::test(flavor = "multi_thread")]
async fn github_component_passes_structural_precheck_and_loads() {
    let engine = WasmEngine::new(None).unwrap();
    let path = component("github");
    WasmRuntime::load_with_actions(&engine, &path, WasmLimits::default())
        .await
        .unwrap();
}

/// The names a component imports at its top level, version suffix removed.
fn top_level_imports(path: &std::path::Path) -> Result<Vec<String>, Box<dyn std::error::Error>> {
    let bytes = std::fs::read(path)?;
    let mut depth = 0usize;
    let mut names = Vec::new();
    for payload in wasmparser::Parser::new(0).parse_all(&bytes) {
        match payload? {
            wasmparser::Payload::Version { .. } => depth += 1,
            wasmparser::Payload::End(_) => depth = depth.saturating_sub(1),
            wasmparser::Payload::ComponentImportSection(section) if depth == 1 => {
                for import in section {
                    let name = import?.name.name;
                    names.push(name.split('@').next().unwrap_or(name).to_owned());
                }
            }
            _ => {}
        }
    }
    Ok(names)
}

/// A component built with the SDK's `export_wasm_plugin!` imports `host-v3`
/// and never the first `host` interface.
#[test]
fn a_component_built_with_the_sdk_imports_host_v3_and_not_host(
) -> Result<(), Box<dyn std::error::Error>> {
    for id in ["github", "fixture-wasm"] {
        let imports = top_level_imports(&component(id))?;
        assert!(
            imports.iter().any(|n| n == "smithagents:plugin/host-v3"),
            "{id}: {imports:?}"
        );
        assert!(
            !imports.iter().any(|n| n == "smithagents:plugin/host"),
            "{id}: {imports:?}"
        );
    }
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn fixture_contract3_batch_and_sigv4_work_over_wasm() {
    let server = TestServer::start().await;
    let engine = WasmEngine::new(None).unwrap();
    let runtime =
        WasmRuntime::load_with_actions(&engine, &component("fixture-wasm"), WasmLimits::default())
            .await
            .unwrap();
    let svc = fixture_services();

    let batch_page = runtime
        .sync(
            svc.begin_call(CallPurpose::Sync),
            SyncRequest::new("batch", None, json!({ "url": server.url("/ok") })),
        )
        .await
        .unwrap();
    assert_eq!(
        batch_page.upserts[0].fields["statuses"],
        json!([200, 200, 200])
    );
    assert!(server.last_headers().get("x-fixture-auth").is_some());

    let sigv4_page = runtime
        .sync(
            svc.begin_call(CallPurpose::Sync),
            SyncRequest::new("sigv4", None, json!({ "url": server.url("/ok") })),
        )
        .await
        .unwrap();
    assert_eq!(sigv4_page.upserts[0].fields["status"], json!(200));
    let headers = server.last_headers();
    let auth = headers.get("authorization").unwrap().to_str().unwrap();
    assert!(auth.starts_with("AWS4-HMAC-SHA256 "), "{auth}");
    assert!(headers.get("x-amz-date").is_some());
}

#[tokio::test(flavor = "multi_thread")]
async fn hostcall_fuel_exhaustion_maps_to_limit_hostcall() {
    let engine = WasmEngine::new(None).unwrap();
    let runtime = load(&engine, WasmLimits::default()).await;
    let err = call(&runtime, "hostcall-bomb", json!({}))
        .await
        .unwrap_err();
    assert_eq!(err, limit("hostcall"));
}
