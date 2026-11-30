//! The runtime conformance suite. It is mode-neutral: the linked, WebAssembly
//! and dylib runtimes all run it against the same fixture plugin.
//!
//! The runtime must be built with a call timeout of at most a few hundred
//! milliseconds, and this suite never calls `spin`, `bloat` or `forever`. The
//! `sleep` case runs last: a runtime may refuse every call after a timeout.

use std::sync::Arc;

use chrono::{TimeZone, Utc};
use serde_json::{json, Value};
use smithagents_plugin_host::{CallError, CallHandle, CallPurpose, HostServices, PluginRuntime};
use smithagents_plugin_protocol::{
    ActionRequest, Auth, ContractError, HttpMethod, HttpResponse, Item, PluginError, SyncPage,
    SyncRequest,
};

use super::{fixture_services, TestServer, FIXTURE_TOKEN};

fn request(resource: &str, cursor: Option<&str>, settings: Value) -> SyncRequest {
    SyncRequest {
        resource: resource.into(),
        cursor: cursor.map(str::to_string),
        settings,
    }
}

async fn call(
    runtime: &Arc<dyn PluginRuntime>,
    services: &Arc<HostServices>,
    req: SyncRequest,
) -> Result<SyncPage, CallError> {
    runtime
        .sync(services.begin_call(CallPurpose::Sync), req)
        .await
}

async fn fail(
    runtime: &Arc<dyn PluginRuntime>,
    services: &Arc<HostServices>,
    resource: &str,
) -> CallError {
    match call(runtime, services, request(resource, None, json!({}))).await {
        Ok(page) => panic!("{resource}: expected an error, got {page:?}"),
        Err(err) => err,
    }
}

fn ids(page: &SyncPage) -> Vec<&str> {
    page.upserts.iter().map(|i| i.id.as_str()).collect()
}

pub async fn run(
    runtime: Arc<dyn PluginRuntime>,
    services: Arc<HostServices>,
    server: &TestServer,
) {
    // items: three pages of two, then nothing.
    let mut cursor: Option<String> = None;
    let mut seen = Vec::new();
    let mut cursors = Vec::new();
    for _ in 0..3 {
        let page = call(
            &runtime,
            &services,
            request("items", cursor.as_deref(), json!({})),
        )
        .await
        .unwrap();
        assert_eq!(page.upserts.len(), 2);
        seen.extend(ids(&page).into_iter().map(str::to_string));
        cursor = page.next_cursor.clone();
        cursors.push(cursor.clone().unwrap());
        assert_eq!(page.done, cursors.len() == 3);
        assert_eq!(page.snapshot_complete, page.done);
    }
    assert_eq!(
        seen,
        ["item-1", "item-2", "item-3", "item-4", "item-5", "item-6"]
    );
    assert_eq!(cursors, ["1", "2", "3"]);
    // From "3" nothing is listed, so no snapshot is claimed: a host must not
    // read it as "every item is gone".
    let tail = call(&runtime, &services, request("items", Some("3"), json!({})))
        .await
        .unwrap();
    assert!(tail.upserts.is_empty() && tail.done);
    assert!(!tail.snapshot_complete);
    assert_eq!(tail.next_cursor.as_deref(), Some("3"));

    // http: the body comes back and the server saw the injected bearer header.
    let settings = json!({ "url": server.url("/ok") });
    let page = call(&runtime, &services, request("http", None, settings.clone()))
        .await
        .unwrap();
    assert_eq!(page.upserts.len(), 1);
    assert_eq!(page.upserts[0].fields["status"], 200);
    assert_eq!(page.upserts[0].fields["body"], "hello");
    let expected = format!("Bearer {FIXTURE_TOKEN}");
    assert_eq!(server.last_headers()["authorization"], expected.as_str());
    assert!(!format!("{page:?}").contains(FIXTURE_TOKEN));

    // post: denied during a sync, and nothing reaches the server.
    let before = server.methods().len();
    match call(&runtime, &services, request("post", None, settings)).await {
        Err(CallError::Plugin(PluginError::Http { message })) => {
            assert!(message.contains("denied"), "{message}");
        }
        other => panic!("post: expected a denied HTTP error, got {other:?}"),
    }
    assert_eq!(server.methods().len(), before);
    assert!(!server.methods().iter().any(|m| m == "POST"));

    // auth and rate keep their payloads.
    assert_eq!(
        fail(&runtime, &services, "auth").await,
        CallError::Plugin(PluginError::Auth {
            message: "the token was rejected".into()
        })
    );
    assert_eq!(
        fail(&runtime, &services, "rate").await,
        CallError::Plugin(PluginError::RateLimited {
            retry_after_secs: 120,
            message: "slow down".into()
        })
    );

    // panic is a crash, and the runtime still serves the next call.
    assert!(matches!(
        fail(&runtime, &services, "panic").await,
        CallError::Crashed { .. }
    ));
    let page = call(&runtime, &services, request("items", None, json!({})))
        .await
        .unwrap();
    assert_eq!(ids(&page), ["item-1", "item-2"]);

    // Pages that break the contract.
    assert!(matches!(
        fail(&runtime, &services, "huge").await,
        CallError::Contract { .. }
    ));
    assert!(matches!(
        fail(&runtime, &services, "dupe").await,
        CallError::Contract { .. }
    ));

    // Last: a call that outlives the runtime's timeout.
    let slow = request("sleep", None, json!({ "ms": 3000 }));
    assert_eq!(
        call(&runtime, &services, slow).await.unwrap_err(),
        CallError::Timeout
    );
}

// ---------------------------------------------------------------- actions

fn plan_call() -> CallHandle {
    fixture_services().begin_call(CallPurpose::Plan)
}

fn complete_call() -> CallHandle {
    fixture_services().begin_call(CallPurpose::Complete)
}

/// A run of the fixture's action `action`, with the input `text`.
fn action(action: &str, target: Option<Item>, settings: &Value) -> ActionRequest {
    ActionRequest {
        action: action.into(),
        resource: target.as_ref().map(|_| "items".to_string()),
        target,
        inputs: json!({ "text": "a note" }),
        settings: settings.clone(),
    }
}

/// A record as the store holds one of the fixture's `items`.
fn item(id: &str) -> Item {
    Item {
        id: id.into(),
        title: format!("Item {id}"),
        url: None,
        updated_at: Some(Utc.with_ymd_and_hms(2026, 11, 30, 9, 30, 0).unwrap()),
        version: None,
        fields: json!({}),
    }
}

fn response(status: u16) -> HttpResponse {
    HttpResponse {
        status,
        headers: Vec::new(),
        body: Vec::new(),
    }
}

/// Contract 2's two calls, the same in every mode. The runtime must be
/// built with a call timeout of at most a few hundred milliseconds; the
/// call that outlives it runs last, since a runtime may refuse every call
/// after a timeout.
pub async fn actions(runtime: &dyn PluginRuntime, server: &TestServer) {
    let settings = json!({ "url": server.url("/ok") });

    // A plan: what would be sent, and nothing sent.
    let plan = runtime
        .plan_action(plan_call(), action("note", Some(item("item-1")), &settings))
        .await
        .unwrap();
    assert_eq!(
        (plan.summary.as_str(), plan.requests.len()),
        ("Add a note to Item item-1", 1)
    );
    assert_eq!(plan.details, ["6 bytes"]);
    let planned = &plan.requests[0];
    assert_eq!(planned.method, HttpMethod::Post);
    assert_eq!(planned.url, server.url("/ok"));
    assert_eq!(planned.body.as_deref(), Some(&b"a note"[..]));
    assert_eq!(
        planned.auth,
        Some(Auth::Bearer {
            secret: "token".into()
        })
    );
    assert_eq!(server.requests(), 0, "a plan sends nothing it plans");

    // A plan may read: its GET reaches the server, its POST is only planned.
    let checked = runtime
        .plan_action(plan_call(), action("checked-note", None, &settings))
        .await
        .unwrap();
    assert_eq!(checked.source_version.as_deref(), Some("hello"));
    assert_eq!(checked.summary, "Add a note");
    assert_eq!(server.methods(), ["GET"]);

    // Refusals, whatever the action or because of the settings.
    assert!(matches!(
        runtime
            .plan_action(plan_call(), action("refuse", None, &settings))
            .await,
        Err(CallError::Plugin(PluginError::Refused { .. }))
    ));
    let refusing = json!({ "url": server.url("/ok"), "refuse": "yes" });
    assert!(matches!(
        runtime
            .plan_action(plan_call(), action("note", None, &refusing))
            .await,
        Err(CallError::Plugin(PluginError::Refused { .. }))
    ));

    // A plan may not write: the host refuses the POST it asks for.
    match runtime
        .plan_action(plan_call(), action("write-in-plan", None, &settings))
        .await
    {
        Err(CallError::Plugin(PluginError::Other { message })) => {
            assert!(message.contains("POST is not allowed"), "{message}")
        }
        other => panic!("write-in-plan: {other:?}"),
    }
    assert_eq!(server.methods(), ["GET"], "the POST never left the host");

    // A plan over the contract's limits is refused by the host.
    assert!(matches!(
        runtime
            .plan_action(plan_call(), action("too-many", None, &settings))
            .await,
        Err(CallError::Contract { .. })
    ));
    // So is one that only the whole check (`ActionPlan::validate`) refuses.
    assert_eq!(
        runtime
            .plan_action(plan_call(), action("blank-summary", None, &settings))
            .await,
        Err(CallError::from(ContractError::NoPlanSummary))
    );

    // The answers, read.
    let outcome = runtime
        .complete_action(
            complete_call(),
            action("note", None, &settings),
            plan.clone(),
            vec![response(201)],
        )
        .await
        .unwrap();
    assert_eq!(
        (outcome.message.as_str(), outcome.sync.as_slice()),
        ("noted (201)", &["items".to_string()][..])
    );
    assert!(matches!(
        runtime
            .complete_action(
                complete_call(),
                action("conflict", None, &settings),
                plan,
                vec![response(201)],
            )
            .await,
        Err(CallError::Plugin(PluginError::Conflict { .. }))
    ));

    // A panic is a crash, and the runtime still serves the next call.
    assert!(matches!(
        runtime
            .plan_action(plan_call(), action("panic", None, &settings))
            .await,
        Err(CallError::Crashed { .. })
    ));
    runtime
        .plan_action(plan_call(), action("note", None, &settings))
        .await
        .unwrap();
    assert_eq!(server.methods(), ["GET"]);

    // Last: a plan that outlives the runtime's timeout.
    let slow = json!({ "url": server.url("/ok"), "ms": "3000" });
    assert_eq!(
        runtime
            .plan_action(plan_call(), action("slow-note", None, &slow))
            .await
            .unwrap_err(),
        CallError::Timeout
    );
}
