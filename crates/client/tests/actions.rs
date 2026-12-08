//! A plugin's actions through the client, against the real `smithagentsd`
//! started as the tree's helpers start one: a packed WebAssembly fixture,
//! installed under a manifest of this test's that declares two actions, has
//! a run proposed, approved and stopped at its missing secret, before any
//! name is resolved; another cancelled; and the refusals a client meets.
//!
//! Nothing reaches the network: the fixture's address is
//! `fixture.invalid`, and its secret `token` has no value (the daemon is
//! started with `SMITHAGENTS_SECRET_FIXTURE_WASM__TOKEN` empty, which counts
//! as unset), so the send stops at it, before any connection. No command is
//! run.
//!
//! And a daemon that would exit after 3 idle seconds stays up while a run
//! runs, then exits once it has ended.

mod common;

use std::fs;
use std::time::{Duration, Instant};

use serde_json::json;
use smithagents_client::{Client, ClientError, SpawnOptions};
use smithagents_core::action::{
    ActionRun, Credential, RunApproval, RunFilter, RunPlan, RunState, StartRunsRequest,
};
use smithagents_core::daemon::read_lockfile;
use smithagents_core::ids::{ActionBatchId, ActionRunId};
use smithagents_plugins_tool::pack_fixtures_once;

use common::{chmod, daemon_bin, ensure_ready, fake_claude, no_agy_or_codex, TestHome};

const PATIENCE: Duration = Duration::from_secs(60);
/// The packed wasm fixture's entry file.
const FIXTURE_ENTRY: &str = "smithagents_plugin_fixture_wasm.wasm";

/// Installs the packed wasm fixture as `fixture-wasm` in `home`'s
/// `plugins/` directory, under a manifest of contract 2: the secret
/// `token`, the settings `url` and `ms`, the resource `items`, and two
/// remote actions on the resource as a whole, `note` and `slow-note`, each
/// taking a `text`. An installed plugin starts disabled.
fn install_with_actions(home: &std::path::Path) {
    let dir = home.join("plugins").join("fixture-wasm");
    fs::create_dir_all(&dir).unwrap();
    chmod(home, 0o700);
    chmod(&home.join("plugins"), 0o755);
    let wasm = dir.join(FIXTURE_ENTRY);
    fs::copy(
        pack_fixtures_once()
            .dir
            .join("fixture-wasm")
            .join(FIXTURE_ENTRY),
        &wasm,
    )
    .unwrap();
    chmod(&wasm, 0o644);
    let text = r#"{ key = "text", label = "Text", type = "text", required = true }"#;
    let actions: String = ["note", "slow-note"]
        .iter()
        .map(|id| {
            format!(
                "[[actions]]\nid = \"{id}\"\nlabel = \"Do {id}\"\neffect = \"remote\"\n\
                 applies_to = {{ resource = \"items\", scope = \"resource\" }}\n\
                 inputs = [{text}]\n"
            )
        })
        .collect();
    let manifest = dir.join("plugin.toml");
    // `contract = 2` on a v3 component is deliberate: it pins that a v3
    // component under contract 2 still loads and acts.
    fs::write(
        &manifest,
        format!(
            "id = \"fixture-wasm\"\nname = \"Fixture\"\nversion = \"0.1.0\"\ncontract = 2\n\
             host = \"wasm\"\nentry = \"{FIXTURE_ENTRY}\"\nhosts = [\"fixture.invalid\"]\n\
             [[secrets]]\nkey = \"token\"\nlabel = \"Token\"\nhosts = [\"fixture.invalid\"]\n\
             [[settings]]\nkey = \"url\"\nlabel = \"Address\"\nkind = \"text\"\nrequired = true\n\
             [[settings]]\nkey = \"ms\"\nlabel = \"Milliseconds\"\nkind = \"text\"\n\
             [[resources]]\nkind = \"items\"\nlabel = \"Items\"\ninterval_secs = 3600\n\
             {actions}"
        ),
    )
    .unwrap();
    chmod(&manifest, 0o644);
    chmod(&dir, 0o755);
}

/// A start of `action` on the resource `items` as a whole.
fn on_items(text: &str) -> StartRunsRequest {
    StartRunsRequest {
        resource: Some("items".into()),
        targets: Vec::new(),
        inputs: json!({ "text": text }),
    }
}

/// Run `id` once it is no longer open, read every 50 ms for at most a
/// minute.
async fn until_ended(client: &Client, id: ActionRunId) -> ActionRun {
    let deadline = Instant::now() + PATIENCE;
    loop {
        let run = client.action_run(id).await.unwrap();
        if !run.is_open() {
            return run;
        }
        assert!(Instant::now() < deadline, "the run did not end: {run:?}");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// Whether `err` is the daemon's answer `status` with `code`.
fn answered(err: &ClientError, status: u16, code: &str) -> bool {
    matches!(err, ClientError::Api { status: s, code: c, .. } if *s == status && c == code)
}

#[tokio::test]
async fn a_wasm_plugins_action_is_proposed_approved_and_stopped_before_any_connection() {
    let bin = daemon_bin();
    let home = TestHome::new();
    fs::create_dir_all(home.path()).unwrap();
    install_with_actions(home.path());
    let mut args = vec!["--claude-bin".into(), fake_claude().into()];
    args.extend(no_agy_or_codex(home.path()));
    let options = SpawnOptions {
        args,
        env: vec![("SMITHAGENTS_SECRET_FIXTURE_WASM__TOKEN".into(), "".into())],
    };
    let client = ensure_ready(&home, bin, &options).await;
    let log = || home.log();
    client
        .set_plugin_settings(
            "fixture-wasm",
            &json!({"url": "https://fixture.invalid/note"}),
        )
        .await
        .unwrap();
    client
        .set_plugin_enabled("fixture-wasm", true)
        .await
        .unwrap();

    // Proposed, its plan shown with the credential's key, nothing sent.
    let batch = client
        .start_action_runs("fixture-wasm", "note", &on_items("hello"))
        .await
        .unwrap_or_else(|e| panic!("{e}; daemon log:\n{}", log()));
    assert_eq!(batch.runs.len(), 1);
    let run = &batch.runs[0];
    assert_eq!((run.state, run.awaits_decision), (RunState::Proposed, true));
    assert_eq!((run.batch_id, &run.inputs), (batch.id, &None));
    let Some(RunPlan::Requests { requests, .. }) = &run.plan else {
        panic!("{run:?}")
    };
    assert_eq!(
        (requests[0].host.as_str(), requests[0].path.as_str()),
        ("fixture.invalid", "/note")
    );
    assert_eq!(
        requests[0].credential,
        Some(Credential {
            header: "Authorization".into(),
            secrets: vec!["token".into()],
        })
    );
    // Only the run read alone carries its inputs.
    assert_eq!(
        client.action_run(run.id).await.unwrap().inputs,
        Some(json!({"text": "hello"}))
    );
    let awaiting = RunFilter {
        plugin: Some("fixture-wasm".into()),
        approved: Some(false),
        ..RunFilter::default()
    };
    let listed = client.action_runs(&awaiting).await.unwrap();
    assert_eq!(
        listed
            .iter()
            .map(|r| (r.id, r.inputs.is_none()))
            .collect::<Vec<_>>(),
        [(run.id, true)]
    );
    // A record is named whole: its plugin, its resource and its id.
    let record = |resource: &str| RunFilter {
        plugin: Some("fixture-wasm".into()),
        resource: Some(resource.into()),
        target: run.target.as_ref().map(|target| target.id.clone()),
        ..RunFilter::default()
    };
    let of_record = client.action_runs(&record("items")).await.unwrap();
    assert_eq!(of_record.iter().map(|r| r.id).collect::<Vec<_>>(), [run.id]);
    assert!(client
        .action_runs(&record("no-such-resource"))
        .await
        .unwrap()
        .is_empty());

    // Another digest approves nothing; the one shown does.
    let other = client
        .approve_action_run(run.id, &"0".repeat(64))
        .await
        .unwrap_err();
    assert!(answered(&other, 409, "plan_changed"), "{other:?}");
    let digest = run.plan_digest.as_deref().unwrap();
    let approved = client.approve_action_run(run.id, digest).await.unwrap();
    assert!(approved.approved_at.is_some() && !approved.awaits_decision);
    // The send stops at the secret with no value, before any name is
    // resolved: nothing was handed to the service.
    let ended = until_ended(&client, run.id).await;
    assert_eq!(
        (ended.state, ended.requests_sent),
        (RunState::Failed, 0),
        "{ended:?}"
    );
    assert_eq!(
        ended.error.as_deref(),
        Some("request 1 of 1 could not be sent: secret missing: token")
    );
    // Approved again, after its answer was lost: nothing more.
    let again = client.approve_action_run(run.id, digest).await.unwrap_err();
    assert!(answered(&again, 409, "not_approvable"), "{again:?}");

    // A second run, cancelled; nothing is sent.
    let second = client
        .start_action_runs("fixture-wasm", "note", &on_items("again"))
        .await
        .unwrap()
        .runs
        .remove(0);
    let cancelled = client.cancel_action_run(second.id).await.unwrap();
    assert_eq!(
        (cancelled.state, cancelled.error),
        (RunState::Cancelled, None)
    );
    let ended = client.cancel_action_run(second.id).await.unwrap_err();
    assert!(answered(&ended, 409, "not_cancellable"), "{ended:?}");

    // A batch: a run it does not hold, then its runs cancelled.
    let third = client
        .start_action_runs("fixture-wasm", "note", &on_items("batched"))
        .await
        .unwrap();
    let foreign = [RunApproval {
        id: run.id,
        plan_digest: digest.to_owned(),
    }];
    let refused = client
        .approve_action_batch(third.id, &foreign)
        .await
        .unwrap_err();
    assert!(answered(&refused, 400, "bad_request"), "{refused:?}");
    let cancelled = client.cancel_action_batch(third.id).await.unwrap();
    assert_eq!(cancelled.id, third.id);
    assert_eq!(
        cancelled.runs.iter().map(|r| r.state).collect::<Vec<_>>(),
        [RunState::Cancelled]
    );

    // `slow-note` has no `ms` to wait: its first plan fails, and it is
    // never proposed.
    let failed = client
        .start_action_runs("fixture-wasm", "slow-note", &on_items("late"))
        .await
        .unwrap()
        .runs
        .remove(0);
    assert_eq!(
        (failed.state, failed.awaits_decision, &failed.plan),
        (RunState::Failed, false, &None)
    );

    // Every run of the plugin, a page of one at a time, until a page
    // comes back empty.
    let mut paged = Vec::new();
    let mut filter = RunFilter {
        plugin: Some("fixture-wasm".into()),
        limit: Some(1),
        ..RunFilter::default()
    };
    loop {
        let page = client.action_runs(&filter).await.unwrap();
        let Some(last) = page.last() else { break };
        assert!(page.iter().all(|r| r.inputs.is_none()));
        filter.before = Some(last.id);
        paged.extend(page.iter().map(|r| r.id.to_string()));
        assert!(paged.len() <= 4, "{paged:?}");
    }
    let mut all: Vec<String> = [run.id, second.id, third.runs[0].id, failed.id]
        .iter()
        .map(ActionRunId::to_string)
        .collect();
    all.sort();
    paged.sort();
    assert_eq!(paged, all, "each run once");

    // What a client is refused.
    let missing = client
        .start_action_runs("no-such-plugin", "note", &on_items("x"))
        .await
        .unwrap_err();
    assert!(answered(&missing, 404, "plugin_not_found"), "{missing:?}");
    let missing = client
        .start_action_runs("fixture-wasm", "no-such-action", &on_items("x"))
        .await
        .unwrap_err();
    assert!(answered(&missing, 404, "action_not_found"), "{missing:?}");
    let missing = client.action_run(ActionRunId::new()).await.unwrap_err();
    assert!(
        answered(&missing, 404, "action_run_not_found"),
        "{missing:?}"
    );
    let missing = client
        .cancel_action_batch(ActionBatchId::new())
        .await
        .unwrap_err();
    assert!(
        answered(&missing, 404, "action_batch_not_found"),
        "{missing:?}"
    );
    let unknown_before = RunFilter {
        before: Some(ActionRunId::new()),
        ..RunFilter::default()
    };
    let missing = client.action_runs(&unknown_before).await.unwrap_err();
    assert!(
        answered(&missing, 404, "action_run_not_found"),
        "{missing:?}"
    );
}

#[tokio::test]
async fn the_daemon_stays_up_while_a_run_runs() {
    let bin = daemon_bin();
    let home = TestHome::new();
    fs::create_dir_all(home.path()).unwrap();
    install_with_actions(home.path());
    let mut args = vec!["--claude-bin".into(), fake_claude().into()];
    args.extend(no_agy_or_codex(home.path()));
    // After the helpers' own: idle for 3 s, the daemon exits.
    args.extend(["--idle-timeout-secs".into(), "3".into()]);
    let options = SpawnOptions {
        args,
        env: vec![("SMITHAGENTS_SECRET_FIXTURE_WASM__TOKEN".into(), "".into())],
    };
    let client = ensure_ready(&home, bin, &options).await;
    // A client on the events stream holds the daemon up while this sets up.
    let events = client.events(None).await.unwrap();
    let log = || home.log();
    // `slow-note`'s plan sleeps 6 s, the first and the one asked for again
    // once the run is approved: that one while the run is `running`. Its
    // address is never resolved: the send stops at the secret.
    client
        .set_plugin_settings(
            "fixture-wasm",
            &json!({"url": "https://fixture.invalid/note", "ms": "6000"}),
        )
        .await
        .unwrap();
    client
        .set_plugin_enabled("fixture-wasm", true)
        .await
        .unwrap();
    let slow = client
        .start_action_runs("fixture-wasm", "slow-note", &on_items("slow"))
        .await
        .unwrap_or_else(|e| panic!("{e}; daemon log:\n{}", log()))
        .runs
        .remove(0);
    assert_eq!(
        (slow.state, slow.awaits_decision),
        (RunState::Proposed, true),
        "{slow:?}"
    );
    client
        .approve_action_run(slow.id, slow.plan_digest.as_deref().unwrap())
        .await
        .unwrap();
    drop(events);

    // Past its idle time with no client connected, the run keeps it up.
    tokio::time::sleep(Duration::from_millis(4500)).await;
    assert!(
        client.health().await.is_ok(),
        "a running run keeps the daemon up; daemon log:\n{}",
        log()
    );
    // A client on the events stream again, so that the daemon does not go
    // idle between the run's end and this test's reading of it.
    let events = client.events(None).await.unwrap();
    let ended = until_ended(&client, slow.id).await;
    assert_eq!(
        (ended.state, ended.requests_sent),
        (RunState::Failed, 0),
        "{ended:?}"
    );
    drop(events);
    // Then, idle, it exits: its lockfile is gone, which only "not found"
    // says.
    let deadline = Instant::now() + PATIENCE;
    while !matches!(read_lockfile(home.path()), Ok(None)) {
        assert!(
            Instant::now() < deadline,
            "the daemon did not exit once idle; daemon log:\n{}",
            log()
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}
