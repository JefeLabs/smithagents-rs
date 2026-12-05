//! A command plugin through the real daemon: the packed workbrokr manifest
//! (host `command`, no code), a stand-in `work` that prints the plan's
//! example pages, and a copy of this build's `smithagentsd` started with
//! every stand-in flag. No real `work` runs: `--work-bin` names the
//! stand-in, or a file that does not exist.

#[path = "common/copied_daemon.rs"]
mod copied_daemon;
#[path = "common/work_standin.rs"]
mod work_standin;

use std::time::Instant;

use futures::{Stream, StreamExt};
use smithagents_client::{Client, EventStreamError, PluginItemsParams};
use smithagents_core::event::EventKind;
use smithagents_core::plugin::{PluginState, PluginStatus};
use smithagents_plugin_workbrokr::{MANIFEST, PLUGIN_ID};

use copied_daemon::{CopiedDaemon, PATIENCE};
use work_standin::StandIn;

/// The plugin's status once `done` holds: read now (what happened before the
/// events were opened), then after each `plugin_updated` event of the plugin
/// (the full status is read again, since an event leaves out what never
/// changes). Fails the test at its patience, with the daemon's log.
async fn wait_for_plugin(
    d: &CopiedDaemon,
    events: &mut (impl Stream<Item = Result<smithagents_core::event::Event, EventStreamError>> + Unpin),
    what: &str,
    done: impl Fn(&PluginStatus) -> bool,
) -> PluginStatus {
    let deadline = Instant::now() + PATIENCE;
    loop {
        let status = d.client.plugin(PLUGIN_ID).await.unwrap();
        if done(&status) {
            return status;
        }
        let left = deadline.saturating_duration_since(Instant::now());
        // Until an event about the plugin comes.
        let came = tokio::time::timeout(left, async {
            while let Some(Ok(event)) = events.next().await {
                if matches!(&event.kind, EventKind::PluginUpdated(p) if p.id == PLUGIN_ID) {
                    return true;
                }
            }
            false
        })
        .await;
        assert!(
            matches!(came, Ok(true)),
            "gave up waiting until {what}: {status:?}\n{}",
            d.log()
        );
    }
}

/// Waits until the plugin's resource `kind` has listed once without error.
async fn wait_for_resource_synced(
    d: &CopiedDaemon,
    events: &mut (impl Stream<Item = Result<smithagents_core::event::Event, EventStreamError>> + Unpin),
    kind: &str,
) {
    wait_for_plugin(d, events, &format!("{kind} is listed"), |p| {
        p.resources
            .iter()
            .any(|r| r.kind == kind && r.last_ok_at.is_some() && r.last_error.is_none())
    })
    .await;
}

fn assert_needs_work(status: &PluginStatus, reason_has: &str) {
    match &status.state {
        PluginState::NeedsSetup { commands, message } => {
            assert_eq!(commands.len(), 1, "{status:?}");
            let work = &commands[0];
            assert_eq!(work.name, "work", "{status:?}");
            assert!(work.reason.contains(reason_has), "{status:?}");
            assert_eq!(
                work.install.get("mise").map(String::as_str),
                Some("npm:@helmsmith/workbrokr@0.5"),
                "{status:?}"
            );
            assert!(!message.is_empty(), "{status:?}");
        }
        other => panic!("not needs_setup: {other:?}"),
    }
}

async fn items(
    client: &Client,
    kind: &str,
    parent: Option<&str>,
) -> Vec<(String, serde_json::Value)> {
    let params = PluginItemsParams {
        parent: parent.map(Into::into),
        ..Default::default()
    };
    client
        .plugin_items(PLUGIN_ID, kind, &params)
        .await
        .unwrap()
        .items
        .into_iter()
        .map(|i| (i.id, i.fields))
        .collect()
}

#[tokio::test]
async fn a_real_daemon_lists_the_work_tool_s_records_through_a_stand_in_work() {
    let work = StandIn::with_pages(&[
        (
            "effort",
            include_str!("../../../plugins/workbrokr/tests/fixtures/effort-page.json"),
        ),
        (
            "lease",
            include_str!("../../../plugins/workbrokr/tests/fixtures/lease-page.json"),
        ),
    ]);
    let d = CopiedDaemon::start(&[(PLUGIN_ID, MANIFEST)], Some(&work.command_path())).await;
    let mut events = d.client.events(Some(0)).await.unwrap();
    // The two listings, seen by their events, never by a sleep.
    wait_for_resource_synced(&d, &mut events, "effort").await;
    wait_for_resource_synced(&d, &mut events, "lease").await;

    let status = d.client.plugin("workbrokr").await.unwrap();
    assert_eq!(status.state, PluginState::Ready, "{status:?}");
    assert_eq!(status.host, "command");
    assert!(status.builtin && status.enabled, "{status:?}");
    assert_eq!(
        status
            .tools
            .iter()
            .map(|t| t.label.as_str())
            .collect::<Vec<_>>(),
        ["Work"]
    );
    assert_eq!(
        status
            .actions
            .iter()
            .map(|a| a.id.as_str())
            .collect::<Vec<_>>(),
        ["finish", "retire"]
    );

    let efforts = items(&d.client, "effort", None).await;
    assert_eq!(efforts.len(), 1, "{efforts:?}");
    assert_eq!(efforts[0].0, "eff-7f3a");
    assert_eq!(efforts[0].1["state"], "active");
    let leases = items(&d.client, "lease", Some("eff-7f3a")).await;
    assert_eq!(leases.len(), 1, "{leases:?}");
    assert_eq!(leases[0].0, "lease-1b2c");

    // The daemon's log holds no record text and no page.
    let log = d.log();
    // A line the daemon always writes is there, so an empty read cannot pass.
    assert!(log.contains("marked agents left working"), "{log}");
    for text in [
        "eff-7f3a",
        "lease-1b2c",
        "checkout",
        "/path/to/alpha",
        "plugin sync",
    ] {
        assert!(!log.contains(text), "{text}: {log}");
    }
}

#[tokio::test]
async fn with_no_work_the_plugin_reads_needs_setup_and_the_daemon_runs_nothing_else() {
    // `--work-bin` names a file that does not exist: the first check finds
    // no command.
    let d = CopiedDaemon::start(&[(PLUGIN_ID, MANIFEST)], None).await;
    let mut events = d.client.events(Some(0)).await.unwrap();
    let status = wait_for_plugin(&d, &mut events, "work is missing", |p| {
        matches!(p.state, PluginState::NeedsSetup { .. })
    })
    .await;
    assert_needs_work(&status, "not installed");
    // Nothing was listed, and the daemon's log holds no failed run.
    assert!(
        status.resources.iter().all(|r| r.item_count == 0),
        "{status:?}"
    );
    assert!(
        status.resources.iter().all(|r| r.last_error.is_none()),
        "{status:?}"
    );
    let log = d.log();
    // A line the daemon always writes is there, so an empty read cannot pass.
    assert!(log.contains("marked agents left working"), "{log}");
    assert!(!log.contains("plugin sync"), "{log}");
}

#[tokio::test]
async fn a_work_older_than_the_manifest_requires_reads_needs_setup() {
    // The packed manifest's own `min_version` check ran: a stand-in that
    // prints `work 0.4.1` is older than the required 0.5.0.
    let work = StandIn::with_pages(&[]);
    work.set_version("0.4.1");
    let d = CopiedDaemon::start(&[(PLUGIN_ID, MANIFEST)], Some(&work.command_path())).await;
    let mut events = d.client.events(Some(0)).await.unwrap();
    let status = wait_for_plugin(&d, &mut events, "work is too old", |p| {
        matches!(p.state, PluginState::NeedsSetup { .. })
    })
    .await;
    assert_needs_work(&status, "older");
    assert_eq!(work.runs(), 0, "no listing ran");
}
