//! The linked runtime against the shared conformance suite.

mod common;

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use serde_json::json;
use smithagents_plugin_fixture::Fixture;
use smithagents_plugin_host::{
    CallError, CallPurpose, LinkedRuntime, PluginRuntime, MAX_ABANDONED,
};
use smithagents_plugin_protocol::{
    ActionPlan, ActionRequest, HostApi, HostMode, HttpMethod, HttpRequest, Plugin, PluginError,
    SyncPage, SyncRequest, NO_ACTIONS,
};

use common::{fixture_services, TestServer};

fn runtime() -> Arc<dyn PluginRuntime> {
    Arc::new(LinkedRuntime::new(
        Arc::new(Fixture),
        Duration::from_millis(200),
    ))
}

#[tokio::test(flavor = "multi_thread")]
async fn conformance() {
    let server = TestServer::start().await;
    common::conformance::run(runtime(), fixture_services(), &server).await;
}

#[test]
fn the_linked_runtime_reports_in_process_mode() {
    assert_eq!(runtime().mode(), HostMode::InProcess);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_string_ms_setting_is_accepted() {
    let services = fixture_services();
    let req = SyncRequest {
        resource: "sleep".into(),
        cursor: None,
        settings: json!({ "ms": "1" }),
    };
    let page = runtime()
        .sync(services.begin_call(CallPurpose::Sync), req)
        .await
        .unwrap();
    assert!(page.done);
}

#[tokio::test(flavor = "multi_thread")]
async fn actions() {
    let server = TestServer::start().await;
    common::conformance::actions(runtime().as_ref(), &server).await;
}

struct Contract1Only;

impl Plugin for Contract1Only {
    fn sync(&self, _host: &dyn HostApi, _req: SyncRequest) -> Result<SyncPage, PluginError> {
        Ok(SyncPage {
            upserts: Vec::new(),
            deletes: Vec::new(),
            next_cursor: None,
            done: true,
            snapshot_complete: true,
        })
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_contract_1_plugin_without_actions_returns_no_actions() {
    let server = TestServer::start().await;
    let runtime = LinkedRuntime::new(Arc::new(Contract1Only), Duration::from_millis(200));
    let no_actions = CallError::Contract {
        message: NO_ACTIONS.into(),
    };
    let req = ActionRequest {
        action: "checked-note".into(),
        resource: None,
        target: None,
        inputs: json!({}),
        settings: json!({ "url": server.url("/ok") }),
    };
    assert_eq!(
        runtime
            .plan_action(
                fixture_services().begin_call(CallPurpose::Plan),
                req.clone()
            )
            .await,
        Err(no_actions.clone())
    );
    let plan = ActionPlan {
        summary: "Add a note".into(),
        details: Vec::new(),
        requests: Vec::new(),
        source_version: None,
    };
    assert_eq!(
        runtime
            .complete_action(
                fixture_services().begin_call(CallPurpose::Complete),
                req,
                plan,
                Vec::new(),
            )
            .await,
        Err(no_actions)
    );
    server.assert_untouched();
}

struct HttpSyncPlugin;

impl Plugin for HttpSyncPlugin {
    fn sync(&self, host: &dyn HostApi, req: SyncRequest) -> Result<SyncPage, PluginError> {
        let url = req
            .settings
            .get("url")
            .and_then(|v| v.as_str())
            .unwrap()
            .to_owned();
        let resp = host
            .http(HttpRequest {
                method: HttpMethod::Get,
                url,
                headers: Vec::new(),
                body: None,
                auth: None,
            })
            .map_err(|e| PluginError::Other {
                message: e.to_string(),
            })?;
        assert_eq!(resp.status, 200);
        Ok(SyncPage {
            upserts: Vec::new(),
            deletes: Vec::new(),
            next_cursor: None,
            done: true,
            snapshot_complete: true,
        })
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_slow_http_timeout_cancels_the_blocking_call_and_recovers() {
    let server = TestServer::start().await;
    let runtime = LinkedRuntime::new(Arc::new(HttpSyncPlugin), Duration::from_millis(150));

    let started = Instant::now();
    let res = runtime
        .sync(
            fixture_services().begin_call(CallPurpose::Sync),
            SyncRequest {
                resource: "items".into(),
                cursor: None,
                settings: json!({ "url": server.url("/slow") }),
            },
        )
        .await;
    assert_eq!(res, Err(CallError::Timeout));
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "blocking call waited too long: {:?}",
        started.elapsed()
    );

    let deadline = Instant::now() + Duration::from_secs(1);
    while runtime.abandoned_count() != 0 {
        assert!(
            Instant::now() < deadline,
            "abandoned thread did not unwind after cancel: {}",
            runtime.abandoned_count()
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }

    let ok = runtime
        .sync(
            fixture_services().begin_call(CallPurpose::Sync),
            SyncRequest {
                resource: "items".into(),
                cursor: None,
                settings: json!({ "url": server.url("/ok") }),
            },
        )
        .await;
    assert!(ok.is_ok(), "{ok:?}");
}

struct BlockingPlugin {
    gate: Arc<(Mutex<bool>, Condvar)>,
    entered: AtomicUsize,
}

impl Plugin for BlockingPlugin {
    fn sync(&self, _host: &dyn HostApi, _req: SyncRequest) -> Result<SyncPage, PluginError> {
        self.entered.fetch_add(1, Ordering::SeqCst);
        let (lock, cvar) = &*self.gate;
        let mut open = lock.lock().unwrap();
        while !*open {
            open = cvar.wait(open).unwrap();
        }
        Ok(SyncPage {
            upserts: Vec::new(),
            deletes: Vec::new(),
            next_cursor: None,
            done: true,
            snapshot_complete: true,
        })
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn stuck_calls_ignoring_cancel_trip_circuit_breaker_and_recover() {
    let gate = Arc::new((Mutex::new(false), Condvar::new()));
    let plugin = Arc::new(BlockingPlugin {
        gate: Arc::clone(&gate),
        entered: AtomicUsize::new(0),
    });
    let runtime = LinkedRuntime::new(
        Arc::clone(&plugin) as Arc<dyn Plugin>,
        Duration::from_millis(80),
    );
    let req = || SyncRequest {
        resource: "items".into(),
        cursor: None,
        settings: json!({}),
    };

    for expected in 1..=MAX_ABANDONED {
        let res = runtime
            .sync(fixture_services().begin_call(CallPurpose::Sync), req())
            .await;
        assert_eq!(res, Err(CallError::Timeout));
        assert_eq!(runtime.abandoned_count(), expected);
    }

    let before_breaker = plugin.entered.load(Ordering::SeqCst);
    let limited = runtime
        .sync(fixture_services().begin_call(CallPurpose::Sync), req())
        .await;
    assert_eq!(
        limited,
        Err(CallError::Limit {
            what: "too many stuck in-process calls".into(),
        })
    );
    assert_eq!(
        plugin.entered.load(Ordering::SeqCst),
        before_breaker,
        "circuit breaker must reject without spawning another worker thread"
    );

    {
        let (lock, cvar) = &*gate;
        *lock.lock().unwrap() = true;
        cvar.notify_all();
    }
    let deadline = Instant::now() + Duration::from_secs(2);
    while runtime.abandoned_count() != 0 {
        assert!(Instant::now() < deadline, "threads did not exit");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }

    let recovered = runtime
        .sync(fixture_services().begin_call(CallPurpose::Sync), req())
        .await;
    assert!(recovered.is_ok(), "{recovered:?}");
}
