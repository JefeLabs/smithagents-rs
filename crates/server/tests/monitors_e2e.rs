//! A monitor through a real daemon: a copy of this build's `smithagentsd`
//! over a temporary home with the packed workbrokr manifest and a stand-in
//! `work` that prints the pages a test writes. An alert is opened and
//! recovered by the daemon alone, with no client open while the evaluation
//! runs. No real `work` runs: `--work-bin` names the stand-in.

#[path = "common/copied_daemon.rs"]
mod copied_daemon;
#[path = "common/work_standin.rs"]
mod work_standin;

use std::future::Future;
use std::time::{Duration, Instant};

use futures::{Stream, StreamExt};
use serde_json::json;
use smithagents_client::{AlertFilter, AlertStates, Client, EventStreamError};
use smithagents_core::daemon::read_lockfile;
use smithagents_core::event::{Event, EventKind};
use smithagents_core::monitor::{
    Alert, AlertLevel, AlertState, Monitor, MonitorKind, MonitorState, MonitorTarget, NewMonitor,
};
use smithagents_core::plugin::PluginStatus;
use smithagents_plugin_workbrokr::{MANIFEST, PLUGIN_ID};

use copied_daemon::{CopiedDaemon, PATIENCE};
use work_standin::StandIn;

/// How often a status poll asks again.
const TICK: Duration = Duration::from_millis(50);

/// The stand-in's page of efforts: one parked (or whatever `parked_state`
/// says), one active. The version changes with the state, so a later listing
/// is a change.
fn page(parked_state: &str) -> String {
    let effort = |id: &str, area: &str, task: &str, state: &str| {
        json!({
            "id": id,
            "title": format!("{area} ({task})"),
            "updated_at": "2026-12-01T10:30:00Z",
            "version": format!("{state}:2026-12-01T10:30:00Z"),
            "fields": {
                "project": "alpha",
                "area": area,
                "task": task,
                "branch_type": "feature",
                "mode": "backend",
                "state": state,
                "branch": format!("feature/{area}"),
                "worktree": format!("/path/to/alpha/.claude/worktrees/{area}"),
                "project_root": "/path/to/alpha",
                "started_at": "2026-12-01T08:00:00Z",
            },
        })
    };
    json!({
        "upserts": [
            effort("eff-parked", "billing", "t-9", parked_state),
            effort("eff-active", "search", "t-4", "active"),
        ],
        "deletes": [],
        "next_cursor": null,
        "done": true,
        "snapshot_complete": true,
    })
    .to_string()
}

/// A client made from the daemon's lockfile: not the one the test started
/// the daemon with.
fn fresh_client(d: &CopiedDaemon) -> Client {
    let info = read_lockfile(&d.home())
        .ok()
        .flatten()
        .unwrap_or_else(|| panic!("the daemon has no lockfile\n{}", d.log()));
    Client::new(&info)
}

/// Asks `probe` until it answers `Some`, at most for `PATIENCE`; fails the
/// test with the daemon's log when it never does.
async fn poll<T, Fut>(d: &CopiedDaemon, what: &str, mut probe: impl FnMut() -> Fut) -> T
where
    Fut: Future<Output = Option<T>>,
{
    let deadline = Instant::now() + PATIENCE;
    loop {
        if let Some(found) = probe().await {
            return found;
        }
        assert!(
            Instant::now() < deadline,
            "gave up waiting until {what}\n{}",
            d.log()
        );
        tokio::time::sleep(TICK).await;
    }
}

/// The plugin's status, read now.
async fn plugin_status(client: &Client) -> Result<PluginStatus, String> {
    client
        .plugin(PLUGIN_ID)
        .await
        .map_err(|e| format!("the plugin's status: {e}"))
}

/// Waits until the plugin's resource `kind` has listed once without error,
/// through the plugin's events (read once now, then after each
/// `plugin_updated` of the plugin), at most for `PATIENCE`.
async fn wait_for_resource_synced(
    d: &CopiedDaemon,
    events: &mut (impl Stream<Item = Result<Event, EventStreamError>> + Unpin),
    kind: &str,
) {
    let deadline = Instant::now() + PATIENCE;
    loop {
        let status = plugin_status(&d.client)
            .await
            .unwrap_or_else(|e| panic!("{e}"));
        let listed = status
            .resources
            .iter()
            .any(|r| r.kind == kind && r.last_ok_at.is_some() && r.last_error.is_none());
        if listed {
            return;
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
            "gave up waiting until {kind} is listed: {status:?}\n{}",
            d.log()
        );
    }
}

/// The next event `wanted` accepts, at most within `PATIENCE`.
async fn next_event(
    d: &CopiedDaemon,
    events: &mut (impl Stream<Item = Result<Event, EventStreamError>> + Unpin),
    what: &str,
    wanted: impl Fn(&EventKind) -> bool,
) -> EventKind {
    let came = tokio::time::timeout(PATIENCE, async {
        while let Some(Ok(event)) = events.next().await {
            if wanted(&event.kind) {
                return Some(event.kind);
            }
        }
        None
    })
    .await;
    match came {
        Ok(Some(kind)) => kind,
        other => panic!("gave up waiting for {what}: {other:?}\n{}", d.log()),
    }
}

/// When the plugin's resource `kind` last listed without error.
async fn last_ok_at(
    client: &Client,
    kind: &str,
) -> Result<Option<chrono::DateTime<chrono::Utc>>, String> {
    let status = plugin_status(client).await?;
    Ok(status
        .resources
        .iter()
        .find(|r| r.kind == kind)
        .and_then(|r| r.last_ok_at))
}

/// The alerts of `state` the daemon holds for `monitor`, read through the
/// client's own filter.
async fn alerts(client: &Client, monitor: &str, state: AlertStates) -> Vec<Alert> {
    let filter = AlertFilter {
        state: Some(state),
        monitor: Some(monitor.to_owned()),
        ..AlertFilter::default()
    };
    client
        .alerts(&filter)
        .await
        .unwrap_or_else(|e| panic!("the alerts of {monitor} ({state:?}): {e}"))
}

async fn monitor_of(client: &Client, id: &str) -> Monitor {
    client
        .monitor(id)
        .await
        .unwrap_or_else(|e| panic!("monitor {id}: {e}"))
}

/// The person's monitor of the first test: every parked effort, one alert
/// each.
fn parked_efforts() -> NewMonitor {
    NewMonitor {
        label: "Parked efforts".into(),
        target: MonitorTarget::Resource {
            plugin_id: PLUGIN_ID.into(),
            resource: "effort".into(),
        },
        filter: json!({ "state": ["parked"] }),
        kind: MonitorKind::Each,
        level: Some(AlertLevel::Warn),
        warn_at: None,
        alert_at: None,
        compare: None,
        hold_secs: None,
        renotify_secs: None,
        message: None,
    }
}

/// The two events a monitor's first evaluation publishes: the alert raised
/// for the parked effort, then the monitor updated to warn with one open
/// alert. Returns the alert.
async fn expect_raised(
    d: &CopiedDaemon,
    events: &mut (impl Stream<Item = Result<Event, EventStreamError>> + Unpin),
    id: &str,
) -> Alert {
    let raised = next_event(
        d,
        events,
        "alert_raised",
        |k| matches!(k, EventKind::AlertRaised(a) if a.monitor_id == id),
    )
    .await;
    let EventKind::AlertRaised(raised) = raised else {
        panic!("not an alert: {raised:?}");
    };
    let record = raised
        .record
        .as_ref()
        .unwrap_or_else(|| panic!("an each alert has a record: {raised:?}"));
    assert_eq!(
        (record.plugin_id.as_str(), record.id.as_str()),
        (PLUGIN_ID, "eff-parked")
    );
    assert_eq!(raised.level, AlertLevel::Warn);
    let updated = next_event(
        d,
        events,
        "monitor_updated",
        |k| matches!(k, EventKind::MonitorUpdated(m) if m.id == id && m.open_alerts == 1),
    )
    .await;
    let EventKind::MonitorUpdated(updated) = updated else {
        panic!("not a monitor: {updated:?}");
    };
    assert_eq!(updated.state, MonitorState::Warn, "{updated:?}");
    raised
}

/// The daemon's log holds the monitor's id and a line it always writes (so
/// an empty read cannot pass), and none of the records' text or the
/// filter's value.
fn assert_log_holds_only_ids(d: &CopiedDaemon, id: &str) {
    let log = d.log();
    assert!(log.contains("marked agents left working"), "{log}");
    assert!(log.contains(id), "the monitor's id is logged: {log}");
    for text in [
        "eff-parked",
        "eff-active",
        "billing",
        "search",
        "t-9",
        "feature/billing",
        "/path/to/alpha",
        "parked",
    ] {
        assert!(!log.contains(text), "{text}: {log}");
    }
}

#[tokio::test]
async fn a_parked_effort_raises_an_alert_and_finishing_it_recovers_it_with_no_client_open() {
    // 1. The daemon, its efforts listed once from the stand-in's page.
    let work = StandIn::with_pages(&[("effort", &page("parked"))]);
    let d = CopiedDaemon::start(&[(PLUGIN_ID, MANIFEST)], Some(&work.command_path())).await;
    let mut events = d
        .client
        .events(Some(0))
        .await
        .unwrap_or_else(|e| panic!("the events: {e}"));
    wait_for_resource_synced(&d, &mut events, "effort").await;

    // 2. A person's monitor over the efforts, evaluated before it answers.
    let made = d
        .client
        .create_monitor(&parked_efforts())
        .await
        .unwrap_or_else(|e| panic!("create the monitor: {e}"));
    let id = made.id.clone();
    assert!(made.enabled, "{made:?}");

    // 3. The events: the alert raised for the parked effort, then the monitor
    // updated to warn with one open alert.
    let raised = expect_raised(&d, &mut events, &id).await;
    // The client's own filter reaches the daemon with `Open`.
    let open = alerts(&d.client, &id, AlertStates::Open).await;
    assert_eq!(open.len(), 1, "{open:?}");
    assert_eq!(open[0].id, raised.id);
    assert_eq!(open[0].state, AlertState::Open);
    assert_eq!(
        open[0].record.as_ref().map(|r| r.id.as_str()),
        Some("eff-parked")
    );
    assert!(
        alerts(&d.client, &id, AlertStates::Recovered)
            .await
            .is_empty(),
        "nothing recovered yet"
    );

    // 4. No client stays open: the event stream is dropped and a fresh client
    // asks for the sync of the page where the effort is finished. The sync is
    // the only cause; the evaluation needs no one.
    //
    // What this cannot show: a daemon that evaluated only when a read came
    // would pass too. HTTP holds no session, and the sync is asked by a
    // request, so a daemon that waited for the next read of its alerts
    // before it evaluated could not be told from one that evaluates by
    // itself after a sync.
    drop(events);
    let before = last_ok_at(&d.client, "effort")
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    let fresh = fresh_client(&d);
    work.page("effort", None, &page("finished"));
    fresh
        .sync_plugin_resource(PLUGIN_ID, "effort")
        .await
        .unwrap_or_else(|e| panic!("ask for the sync: {e}"));
    let recovered = poll(&d, "the alert recovers", || async {
        let found = alerts(&fresh, &id, AlertStates::Recovered).await;
        (!found.is_empty()).then_some(found)
    })
    .await;
    assert_eq!(recovered.len(), 1, "{recovered:?}");
    assert_eq!(recovered[0].id, raised.id);
    assert_eq!(recovered[0].state, AlertState::Recovered);
    assert!(recovered[0].recovered_at.is_some(), "{recovered:?}");
    assert!(
        alerts(&fresh, &id, AlertStates::Open).await.is_empty(),
        "no alert is left open"
    );
    // The listing ran again: its last good time moves past the one read before
    // the sync. The status may show it a moment after the alert recovers, so
    // it is asked until it does, not once.
    poll(&d, "the listing's last good time moves", || async {
        let after = last_ok_at(&fresh, "effort")
            .await
            .unwrap_or_else(|e| panic!("{e}"));
        after.filter(|after| Some(*after) > before)
    })
    .await;
    let monitor = monitor_of(&fresh, &id).await;
    assert_eq!(monitor.state, MonitorState::Ok, "{monitor:?}");
    assert_eq!(monitor.open_alerts, 0, "{monitor:?}");

    // 5. The daemon's log holds the monitor's id and a line it always
    // writes, and none of the records' text or the filter's value.
    assert_log_holds_only_ids(&d, &id);

    // 6. Off again, so a daemon a killed run leaves behind exits when idle.
    let off = fresh
        .set_monitor_enabled(&id, false)
        .await
        .unwrap_or_else(|e| panic!("disable the monitor: {e}"));
    assert!(!off.enabled, "{off:?}");
}

/// The workbrokr manifest with one monitor of its own, off as every plugin's
/// is.
fn manifest_with_a_monitor() -> String {
    format!(
        "{MANIFEST}\n[[monitors]]\nid = \"parked-efforts\"\nlabel = \"Parked efforts\"\n\
         resource = \"effort\"\nwhere = {{ state = [\"parked\"] }}\nkind = \"each\"\n\
         level = \"warn\"\n"
    )
}

#[tokio::test]
async fn a_plugins_monitor_is_off_until_turned_on() {
    let work = StandIn::with_pages(&[("effort", &page("parked"))]);
    let manifest = manifest_with_a_monitor();
    let d = CopiedDaemon::start(&[(PLUGIN_ID, &manifest)], Some(&work.command_path())).await;
    let mut events = d
        .client
        .events(Some(0))
        .await
        .unwrap_or_else(|e| panic!("the events: {e}"));
    wait_for_resource_synced(&d, &mut events, "effort").await;

    // The daemon lists it, off, with no alert, though a parked effort matches.
    let id = format!("{PLUGIN_ID}:parked-efforts");
    let listed = d
        .client
        .monitors(Some(PLUGIN_ID))
        .await
        .unwrap_or_else(|e| panic!("the plugin's monitors: {e}"));
    assert_eq!(listed.len(), 1, "{listed:?}");
    assert_eq!(listed[0].id, id);
    assert!(!listed[0].enabled, "{:?}", listed[0]);
    assert_eq!(listed[0].open_alerts, 0, "{:?}", listed[0]);
    assert!(alerts(&d.client, &id, AlertStates::All).await.is_empty());

    // Turned on, it is evaluated before the call answers, and the alert is
    // the parked effort's.
    let on = d
        .client
        .set_monitor_enabled(&id, true)
        .await
        .unwrap_or_else(|e| panic!("enable the monitor: {e}"));
    assert!(on.enabled, "{on:?}");
    let open = poll(&d, "the alert is open", || async {
        let found = alerts(&d.client, &id, AlertStates::Open).await;
        (!found.is_empty()).then_some(found)
    })
    .await;
    assert_eq!(open.len(), 1, "{open:?}");
    assert_eq!(
        open[0].record.as_ref().map(|r| r.id.as_str()),
        Some("eff-parked")
    );
    assert_eq!(monitor_of(&d.client, &id).await.state, MonitorState::Warn);

    // Off again: its alert recovers, since nobody's condition is watched now.
    let off = d
        .client
        .set_monitor_enabled(&id, false)
        .await
        .unwrap_or_else(|e| panic!("disable the monitor: {e}"));
    assert!(!off.enabled, "{off:?}");
    assert!(alerts(&d.client, &id, AlertStates::Open).await.is_empty());
    assert_eq!(
        alerts(&d.client, &id, AlertStates::Recovered).await.len(),
        1
    );
}
