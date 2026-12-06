//! One evaluation of a monitor: the rules as one function, over a real store
//! (the plugin cache and the alerts in a temporary directory) and a `now` the
//! test moves. Nothing here starts a plugin, a daemon or a clock.

#[path = "common/monitors.rs"]
mod monitors_support;

use chrono::{DateTime, TimeDelta, Utc};
use monitors_support::{item, manifest, time, watched, AT};
use serde_json::{json, Value};
use smithagents_core::ids::AlertId;
use smithagents_core::monitor::{
    Alert, AlertLevel, AlertRecord, AlertState, Compare, Monitor, MonitorKind, MonitorOrigin,
    MonitorState, MonitorTarget,
};
use smithagents_plugin_protocol::{Item, Manifest, SyncPage};
use smithagents_server::monitors::{evaluate, is_stale, resolve, Change, Evaluation, Watched};
use smithagents_server::store::{Phase, Store, StoreError, StoredAlert};

const PLUGIN: &str = "typed";
const TYPED: &str = include_str!("../../plugin-protocol/tests/fixtures/typed.toml");
const CAP_NOTE: &str = "more than 500 records match; alerts are kept for the first 500";

fn typed() -> Manifest {
    manifest(TYPED)
}

fn issues() -> Watched {
    watched(PLUGIN, &typed(), "issue")
}

/// The one resource a monitor is evaluated over.
fn only(w: &Watched) -> Vec<Watched> {
    vec![w.clone()]
}

/// A store in a temporary directory (its cache database beside it).
async fn open() -> (tempfile::TempDir, Store) {
    let made = async {
        let dir = tempfile::tempdir().map_err(|e| StoreError::Corrupt(e.to_string()))?;
        let store = Store::open(&dir.path().join("s.db")).await?;
        Ok::<_, StoreError>((dir, store))
    };
    made.await
        .unwrap_or_else(|e| panic!("the store did not open: {e}"))
}

/// One page of `kind` of `plugin`, applied outside any listing.
async fn put_for(
    store: &Store,
    manifest: &Manifest,
    plugin: &str,
    kind: &str,
    upserts: Vec<Item>,
    deletes: &[&str],
) {
    let page = SyncPage::new(upserts).with_deletes(deletes.iter().map(|s| (*s).into()).collect());
    store
        .apply_page(plugin, kind, "run", &page, time(AT), None, false, manifest)
        .await
        .unwrap_or_else(|e| panic!("a page of {plugin}/{kind} did not apply: {e}"));
}

async fn put(store: &Store, upserts: Vec<Item>, deletes: &[&str]) {
    put_for(store, &typed(), PLUGIN, "issue", upserts, deletes).await;
}

/// An issue, `open` or `closed`, updated at `updated`; its title is its id
/// in capitals.
fn issue(id: &str, status: &str, updated: &str) -> Item {
    item(id, json!({ "status": status }), Some(updated))
}

/// Five issues, the first `open` of them open, the rest closed.
async fn put_open(store: &Store, open: usize) {
    let items = (1..=5)
        .map(|n| {
            let status = if n <= open { "open" } else { "closed" };
            issue(&format!("r{n}"), status, "2026-12-01T00:00:00Z")
        })
        .collect();
    put(store, items, &[]).await;
}

fn target() -> MonitorTarget {
    MonitorTarget::Resource {
        plugin_id: PLUGIN.into(),
        resource: "issue".into(),
    }
}

fn monitor(id: &str, kind: MonitorKind, target: MonitorTarget, filter: Value) -> Monitor {
    Monitor {
        id: id.into(),
        origin: MonitorOrigin::User,
        label: "Open".into(),
        target,
        filter,
        kind,
        level: None,
        warn_at: None,
        alert_at: None,
        compare: Compare::AtLeast,
        hold_secs: None,
        renotify_secs: None,
        message: None,
        enabled: true,
        muted: false,
        muted_until: None,
        state: MonitorState::Ok,
        state_since: None,
        stale: false,
        open_alerts: 0,
        notes: Vec::new(),
        evaluated_at: None,
    }
}

/// An `each` monitor of level `warn` over the typed issues.
fn each(filter: Value) -> Monitor {
    Monitor {
        level: Some(AlertLevel::Warn),
        ..monitor("m1", MonitorKind::Each, target(), filter)
    }
}

/// A `count` monitor over the typed issues.
fn count(warn_at: Option<u32>, alert_at: Option<u32>, compare: Compare) -> Monitor {
    Monitor {
        warn_at,
        alert_at,
        compare,
        ..monitor(
            "m2",
            MonitorKind::Count,
            target(),
            json!({"status": ["open"]}),
        )
    }
}

/// An evaluation and the changes it pushed into its sink.
struct Run {
    evaluation: Evaluation,
    changes: Vec<Change>,
}

impl std::ops::Deref for Run {
    type Target = Evaluation;

    fn deref(&self) -> &Evaluation {
        &self.evaluation
    }
}

async fn run(store: &Store, all: &[Watched], m: &Monitor, now: DateTime<Utc>) -> Run {
    let mut changes = Vec::new();
    let evaluation = evaluate(store, all, m, now, &mut changes)
        .await
        .unwrap_or_else(|e| panic!("the evaluation failed: {e}"));
    Run {
        evaluation,
        changes,
    }
}

fn names(ev: &Run) -> Vec<&'static str> {
    ev.changes
        .iter()
        .map(|c| match c {
            Change::Opened(_) => "opened",
            Change::Escalated(_) => "escalated",
            Change::Updated(_) => "updated",
            Change::Recovered(_) => "recovered",
        })
        .collect()
}

fn alert_of(change: &Change) -> &Alert {
    match change {
        Change::Opened(a) | Change::Escalated(a) | Change::Updated(a) | Change::Recovered(a) => a,
    }
}

async fn live(store: &Store, monitor: &str) -> Vec<smithagents_server::store::StoredAlert> {
    store
        .live_alerts(monitor)
        .await
        .unwrap_or_else(|e| panic!("the live alerts did not read: {e}"))
}

#[tokio::test]
async fn an_each_monitor_opens_one_alert_per_matching_record_and_recovers_when_it_stops_matching() {
    let (_dir, store) = open().await;
    let all = vec![issues()];
    let now = time(AT);
    put(
        &store,
        vec![
            issue("a1", "open", "2026-12-01T00:00:00Z"),
            issue("a2", "open", "2026-12-02T00:00:00Z"),
            issue("a3", "closed", "2026-12-03T00:00:00Z"),
        ],
        &[],
    )
    .await;
    let m = each(json!({"status": ["open"]}));

    let ev = run(&store, &all, &m, now).await;
    assert_eq!(names(&ev), ["opened", "opened"]);
    assert_eq!(ev.state, MonitorState::Warn);
    assert!(!ev.stale);
    assert!(ev.notes.is_empty());
    let first = alert_of(&ev.changes[0]);
    assert_eq!(first.monitor_id, "m1");
    assert_eq!(first.level, AlertLevel::Warn);
    assert_eq!(first.state, AlertState::Open);
    assert_eq!(first.message, "A1");
    assert_eq!(first.opened_at, now);
    assert_eq!(first.notified_at, None);
    assert_eq!(first.record.as_ref().map(|r| r.id.as_str()), Some("a1"));
    assert_eq!(first.record.as_ref().map(|r| r.title.as_str()), Some("A1"));
    assert_eq!(live(&store, "m1").await.len(), 2);

    // A repeat changes nothing.
    let ev = run(&store, &all, &m, now).await;
    assert!(ev.changes.is_empty());
    assert_eq!(ev.state, MonitorState::Warn);
    assert_eq!(live(&store, "m1").await.len(), 2);

    // One is closed: its alert recovers; the other still holds the state.
    put(
        &store,
        vec![issue("a1", "closed", "2026-12-04T00:00:00Z")],
        &[],
    )
    .await;
    let ev = run(&store, &all, &m, now).await;
    assert_eq!(names(&ev), ["recovered"]);
    let recovered = alert_of(&ev.changes[0]);
    assert_eq!(recovered.state, AlertState::Recovered);
    assert_eq!(recovered.recovered_at, Some(now));
    assert_eq!(recovered.record.as_ref().map(|r| r.id.as_str()), Some("a1"));
    assert_eq!(ev.state, MonitorState::Warn);

    // The other is deleted: it recovers and the monitor is ok.
    put(&store, Vec::new(), &["a2"]).await;
    let ev = run(&store, &all, &m, now).await;
    assert_eq!(names(&ev), ["recovered"]);
    assert_eq!(ev.state, MonitorState::Ok);
    assert!(live(&store, "m1").await.is_empty());
    assert!(run(&store, &all, &m, now).await.changes.is_empty());
}

#[tokio::test]
async fn a_count_monitor_alerts_at_the_threshold_and_escalates_and_recovers() {
    let (_dir, store) = open().await;
    let all = vec![issues()];
    let now = time(AT);
    let m = count(Some(2), Some(4), Compare::AtLeast);

    put_open(&store, 1).await;
    let ev = run(&store, &all, &m, now).await;
    assert!(ev.changes.is_empty());
    assert_eq!(ev.state, MonitorState::Ok);

    put_open(&store, 2).await;
    let ev = run(&store, &all, &m, now).await;
    assert_eq!(names(&ev), ["opened"]);
    assert_eq!(alert_of(&ev.changes[0]).level, AlertLevel::Warn);
    assert_eq!(alert_of(&ev.changes[0]).record, None);
    assert_eq!(alert_of(&ev.changes[0]).message, "Open: 2");
    assert_eq!(ev.state, MonitorState::Warn);

    put_open(&store, 4).await;
    let ev = run(&store, &all, &m, now).await;
    assert_eq!(names(&ev), ["escalated"]);
    assert_eq!(alert_of(&ev.changes[0]).level, AlertLevel::Alert);
    assert_eq!(alert_of(&ev.changes[0]).message, "Open: 4");
    assert_eq!(ev.state, MonitorState::Alert);

    // The level falls: updated, never escalated.
    put_open(&store, 3).await;
    let ev = run(&store, &all, &m, now).await;
    assert_eq!(names(&ev), ["updated"]);
    assert_eq!(alert_of(&ev.changes[0]).level, AlertLevel::Warn);
    assert_eq!(ev.state, MonitorState::Warn);
    assert_eq!(live(&store, "m2").await.len(), 1);

    // The same count again changes nothing.
    assert!(run(&store, &all, &m, now).await.changes.is_empty());

    put_open(&store, 0).await;
    let ev = run(&store, &all, &m, now).await;
    assert_eq!(names(&ev), ["recovered"]);
    assert_eq!(ev.state, MonitorState::Ok);
    assert!(live(&store, "m2").await.is_empty());
}

#[tokio::test]
async fn at_most_alerts_on_too_few() {
    let (_dir, store) = open().await;
    let all = vec![issues()];
    let now = time(AT);
    let m = count(Some(2), Some(0), Compare::AtMost);

    put_open(&store, 3).await;
    let ev = run(&store, &all, &m, now).await;
    assert!(ev.changes.is_empty());
    assert_eq!(ev.state, MonitorState::Ok);

    put_open(&store, 2).await;
    let ev = run(&store, &all, &m, now).await;
    assert_eq!(names(&ev), ["opened"]);
    assert_eq!(alert_of(&ev.changes[0]).level, AlertLevel::Warn);
    assert_eq!(ev.state, MonitorState::Warn);

    put_open(&store, 0).await;
    let ev = run(&store, &all, &m, now).await;
    assert_eq!(names(&ev), ["escalated"]);
    assert_eq!(alert_of(&ev.changes[0]).level, AlertLevel::Alert);
    assert_eq!(ev.state, MonitorState::Alert);
}

#[tokio::test]
async fn for_makes_the_first_alert_wait_and_a_record_that_leaves_in_time_never_alerts() {
    let (_dir, store) = open().await;
    let all = vec![issues()];
    let t0 = time(AT);
    put(
        &store,
        vec![
            issue("a1", "open", "2026-12-01T00:00:00Z"),
            issue("a2", "open", "2026-12-02T00:00:00Z"),
        ],
        &[],
    )
    .await;
    let m = Monitor {
        hold_secs: Some(600),
        ..each(json!({"status": ["open"]}))
    };

    let ev = run(&store, &all, &m, t0).await;
    assert!(ev.changes.is_empty());
    assert_eq!(ev.state, MonitorState::Ok);
    let pending = live(&store, "m1").await;
    assert_eq!(pending.len(), 2);
    assert!(pending.iter().all(|a| a.phase == Phase::Pending));

    // The second record leaves in time: its pending row is gone.
    put(
        &store,
        vec![issue("a2", "closed", "2026-12-04T00:00:00Z")],
        &[],
    )
    .await;
    let ev = run(&store, &all, &m, t0 + TimeDelta::minutes(5)).await;
    assert!(ev.changes.is_empty());
    let pending = live(&store, "m1").await;
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].phase, Phase::Pending);

    let ev = run(&store, &all, &m, t0 + TimeDelta::minutes(9)).await;
    assert!(ev.changes.is_empty());
    assert_eq!(ev.state, MonitorState::Ok);

    // The condition has held for ten minutes since it was first seen.
    let at = t0 + TimeDelta::minutes(10);
    let ev = run(&store, &all, &m, at).await;
    assert_eq!(names(&ev), ["opened"]);
    assert_eq!(alert_of(&ev.changes[0]).opened_at, at);
    assert_eq!(alert_of(&ev.changes[0]).notified_at, None);
    assert_eq!(ev.state, MonitorState::Warn);
    let kept = live(&store, "m1").await;
    assert_eq!(kept.len(), 1);
    assert_eq!(kept[0].phase, Phase::Open);
    assert_eq!(kept[0].since, t0);
}

fn minutes_after(base: &str, n: i64) -> String {
    (time(base) + TimeDelta::minutes(n)).to_rfc3339()
}

#[tokio::test]
async fn more_than_500_matches_open_500_alerts_and_recover_only_what_stopped_matching() {
    let (_dir, store) = open().await;
    let all = vec![issues()];
    let now = time(AT);
    let base = "2026-11-01T00:00:00Z";
    let all_open: Vec<Item> = (0..600)
        .map(|n| issue(&format!("r{n:03}"), "open", &minutes_after(base, n)))
        .collect();
    put(&store, all_open, &[]).await;
    let m = each(json!({"status": ["open"]}));

    let ev = run(&store, &all, &m, now).await;
    assert_eq!(ev.changes.len(), 500);
    assert!(ev.changes.iter().all(|c| matches!(c, Change::Opened(_))));
    assert_eq!(ev.notes, [CAP_NOTE]);
    assert_eq!(ev.state, MonitorState::Warn);
    assert_eq!(live(&store, "m1").await.len(), 500);

    // Nothing more opens and nothing recovers by absence from the 500.
    let ev = run(&store, &all, &m, now).await;
    assert!(ev.changes.is_empty());
    assert_eq!(ev.notes, [CAP_NOTE]);

    // One of the 500 stops matching and so does one of the 100 never
    // alerted: only the first recovers. The window moves up by one record,
    // which opens one more.
    put(
        &store,
        vec![
            issue("r010", "closed", &minutes_after(base, 10)),
            issue("r550", "closed", &minutes_after(base, 550)),
        ],
        &[],
    )
    .await;
    let ev = run(&store, &all, &m, now).await;
    assert_eq!(names(&ev), ["recovered", "opened"]);
    let recovered = alert_of(&ev.changes[0]);
    assert_eq!(
        recovered.record.as_ref().map(|r| r.id.as_str()),
        Some("r010")
    );
    assert_eq!(live(&store, "m1").await.len(), 500);

    // A record that was alerted and moves out of the window but still
    // matches keeps its alert: the cap never recovers by absence.
    put(
        &store,
        vec![issue("r000", "open", &minutes_after(base, 700))],
        &[],
    )
    .await;
    let ev = run(&store, &all, &m, now).await;
    assert!(
        ev.changes
            .iter()
            .all(|c| !matches!(c, Change::Recovered(_))),
        "{:?}",
        names(&ev)
    );
    let kept = live(&store, "m1").await;
    assert!(kept
        .iter()
        .any(|a| a.alert.record.as_ref().is_some_and(|r| r.id == "r000")));
    // The 500 is a ceiling on the live alerts: the record that entered the
    // window finds no room, and the cap note shows.
    assert!(ev.changes.is_empty(), "{:?}", names(&ev));
    assert_eq!(kept.len(), 500);
    assert_eq!(ev.notes, [CAP_NOTE]);
}

#[tokio::test]
async fn a_stale_resource_reads_no_data_and_keeps_its_open_alerts() {
    let (_dir, store) = open().await;
    let fresh = Watched {
        interval_secs: 300,
        ..issues()
    };
    let now = time(AT);
    put(
        &store,
        vec![
            issue("a1", "open", "2026-12-01T00:00:00Z"),
            issue("a2", "open", "2026-12-02T00:00:00Z"),
        ],
        &[],
    )
    .await;
    let m = each(json!({"status": ["open"]}));
    let quiet = Monitor {
        id: "m3".into(),
        ..each(json!({"status": ["open"]}))
    };
    assert_eq!(names(&run(&store, &only(&fresh), &m, now).await).len(), 2);

    // Fifteen minutes is not yet three intervals of five minutes and the
    // 15-minute floor: the data is read.
    let ev = run(&store, &only(&fresh), &m, now + TimeDelta::minutes(15)).await;
    assert!(!ev.stale);
    assert!(ev.changes.is_empty());

    // Sixteen minutes: no data. The open alerts stay and set the state.
    let later = now + TimeDelta::minutes(16);
    let ev = run(&store, &only(&fresh), &m, later).await;
    assert!(ev.stale);
    assert!(ev.changes.is_empty());
    assert_eq!(ev.state, MonitorState::Warn);
    assert_eq!(
        ev.notes,
        ["no data: no successful sync for three intervals (at least 15 minutes)"]
    );
    assert_eq!(live(&store, "m1").await.len(), 2);
    // A monitor with no open alert is `no_data`.
    let ev = run(&store, &only(&fresh), &quiet, later).await;
    assert!(ev.stale);
    assert_eq!(ev.state, MonitorState::NoData);
    assert!(is_stale(
        &resolve(&m.target, &m.filter, &only(&fresh)),
        later
    ));
    assert!(!is_stale(
        &resolve(&m.target, &m.filter, &only(&fresh)),
        now
    ));

    // Turned off, or not able to run: its own sentence each, at once.
    let off = Watched {
        enabled: false,
        usable: false,
        ..fresh.clone()
    };
    let ev = run(&store, &[off], &m, now).await;
    assert!(ev.stale);
    assert_eq!(ev.notes, ["no data: the plugin is turned off"]);
    assert_eq!(ev.state, MonitorState::Warn);
    let cannot = Watched {
        usable: false,
        ..fresh.clone()
    };
    let ev = run(&store, &[cannot], &m, now).await;
    assert_eq!(ev.notes, ["no data: the plugin cannot run"]);

    // Never synced, or its sync row gone, with every record gone from the
    // cache too: stale at once, and the alerts stay open.
    put(&store, Vec::new(), &["a1", "a2"]).await;
    let never = Watched {
        last_ok_at: None,
        ..fresh.clone()
    };
    let ev = run(&store, &[never], &m, now).await;
    assert!(ev.stale);
    assert!(ev.changes.is_empty());
    assert_eq!(ev.notes, ["no data: the resource has not synced yet"]);
    assert_eq!(ev.state, MonitorState::Warn);
    assert_eq!(live(&store, "m1").await.len(), 2);

    // One fresh sync and it is evaluated again: the records are gone.
    let ev = run(&store, &[fresh], &m, now).await;
    assert!(!ev.stale);
    assert_eq!(names(&ev), ["recovered", "recovered"]);
    assert_eq!(ev.state, MonitorState::Ok);
}

#[tokio::test]
async fn a_source_mid_listing_keeps_the_alerts_whose_records_are_not_back() {
    let (_dir, store) = open().await;
    let now = time(AT);
    let idle = issues();
    let listing = Watched {
        listing: true,
        ..issues()
    };
    put(
        &store,
        vec![
            issue("a1", "open", "2026-12-01T00:00:00Z"),
            issue("a2", "open", "2026-12-02T00:00:00Z"),
        ],
        &[],
    )
    .await;
    let m = each(json!({"status": ["open"]}));
    assert_eq!(names(&run(&store, &only(&idle), &m, now).await).len(), 2);

    // The cache is emptied and its listing has begun: no record is back.
    put(&store, Vec::new(), &["a1", "a2"]).await;
    let ev = run(&store, &only(&listing), &m, now).await;
    assert!(ev.changes.is_empty());
    assert!(!ev.stale);
    assert_eq!(ev.state, MonitorState::Warn);
    assert_eq!(live(&store, "m1").await.len(), 2);

    // One record is back and no longer matches: it recovers; the other
    // stays until the listing's sweep.
    put(
        &store,
        vec![issue("a1", "closed", "2026-12-05T00:00:00Z")],
        &[],
    )
    .await;
    let ev = run(&store, &only(&listing), &m, now).await;
    assert_eq!(names(&ev), ["recovered"]);
    assert_eq!(
        alert_of(&ev.changes[0])
            .record
            .as_ref()
            .map(|r| r.id.as_str()),
        Some("a1")
    );
    assert_eq!(ev.state, MonitorState::Warn);
    assert_eq!(live(&store, "m1").await.len(), 1);

    // Once the listing is over, a record still missing is gone.
    let ev = run(&store, &only(&idle), &m, now).await;
    assert_eq!(names(&ev), ["recovered"]);
    assert_eq!(ev.state, MonitorState::Ok);

    // A count over a source mid-listing is not taken, whichever compare.
    // At least: three records open the alert; mid-listing, one is back.
    let (_dir, store) = open().await;
    put_open(&store, 3).await;
    let at_least = count(None, Some(3), Compare::AtLeast);
    let ev = run(&store, &only(&idle), &at_least, now).await;
    assert_eq!(names(&ev), ["opened"]);
    assert_eq!(ev.state, MonitorState::Alert);
    put_open(&store, 1).await;
    let ev = run(&store, &only(&listing), &at_least, now).await;
    assert!(ev.changes.is_empty());
    assert_eq!(ev.state, MonitorState::Alert);
    assert_eq!(live(&store, "m2").await[0].alert.level, AlertLevel::Alert);
    // Once the listing is over, the count is taken.
    let ev = run(&store, &only(&idle), &at_least, now).await;
    assert_eq!(names(&ev), ["recovered"]);

    // At most: no record opens the alert; mid-listing, three are back.
    let (_dir, store) = open().await;
    put_open(&store, 0).await;
    let at_most = count(Some(2), Some(0), Compare::AtMost);
    let ev = run(&store, &only(&idle), &at_most, now).await;
    assert_eq!(names(&ev), ["opened"]);
    assert_eq!(ev.state, MonitorState::Alert);
    put_open(&store, 3).await;
    let ev = run(&store, &only(&listing), &at_most, now).await;
    assert!(ev.changes.is_empty());
    assert_eq!(ev.state, MonitorState::Alert);
    assert_eq!(live(&store, "m2").await[0].alert.level, AlertLevel::Alert);
    let ev = run(&store, &only(&idle), &at_most, now).await;
    assert_eq!(names(&ev), ["recovered"]);
}

const TICKETS: &str = r#"
[[resources]]
kind = "ticket"
label = "Tickets"
interval_secs = 300
shape = "ticket"

[[resources.fields]]
key = "status"
label = "Status"
type = "enum"
role = "status"
values = [
  { value = "open", label = "Open", category = "todo" },
  { value = "closed", label = "Closed", category = "done" },
]

[[resources.fields]]
key = "ref"
label = "Reference"
type = "text"
role = "reference"
filterable = true
"#;

const PLAIN_TICKETS: &str = r#"
[[resources]]
kind = "ticket"
label = "Tickets"
interval_secs = 300
shape = "ticket"

[[resources.fields]]
key = "status"
label = "Status"
type = "enum"
role = "status"
values = [
  { value = "new", label = "New" },
]
"#;

fn plugin_manifest(id: &str, resources: &str) -> Manifest {
    manifest(&format!(
        "id = \"{id}\"\nname = \"{id}\"\nversion = \"0.1.0\"\ncontract = 1\nhost = \"in-process\"\n{resources}"
    ))
}

fn ticket(id: &str, reference: &str) -> Item {
    item(
        id,
        json!({"status": "open", "ref": reference}),
        Some("2026-12-01T00:00:00Z"),
    )
}

#[tokio::test]
async fn a_shape_monitor_over_two_plugins_evaluates_the_one_it_can_and_names_the_other() {
    let (_dir, store) = open().await;
    let now = time(AT);
    let alpha = plugin_manifest("alpha", TICKETS);
    let beta = plugin_manifest("beta", TICKETS);
    let gamma = plugin_manifest("gamma", PLAIN_TICKETS);
    put_for(
        &store,
        &alpha,
        "alpha",
        "ticket",
        vec![ticket("t1", "AB-7")],
        &[],
    )
    .await;
    put_for(
        &store,
        &beta,
        "beta",
        "ticket",
        vec![ticket("t2", "CD-7")],
        &[],
    )
    .await;
    let all = vec![
        watched("alpha", &alpha, "ticket"),
        watched("beta", &beta, "ticket"),
        watched("gamma", &gamma, "ticket"),
    ];
    let shape = MonitorTarget::Shape {
        shape: "ticket".into(),
    };
    let filter = json!({"reference": {"contains": "7"}});
    let each_m = Monitor {
        level: Some(AlertLevel::Warn),
        ..monitor("m1", MonitorKind::Each, shape.clone(), filter.clone())
    };
    let count_m = Monitor {
        alert_at: Some(2),
        ..monitor("m2", MonitorKind::Count, shape, filter)
    };
    let left_out = "left out: gamma:ticket (it has no reference field)";

    let ev = run(&store, &all, &each_m, now).await;
    assert_eq!(names(&ev), ["opened", "opened"]);
    assert_eq!(ev.notes, [left_out]);
    assert!(!ev.stale);
    let ev = run(&store, &all, &count_m, now).await;
    assert_eq!(names(&ev), ["opened"]);
    assert_eq!(ev.state, MonitorState::Alert);
    assert_eq!(alert_of(&ev.changes[0]).message, "Open: 2");

    // Beta's plugin is turned off and both records are gone.
    let mut some_off = all.clone();
    some_off[1].enabled = false;
    some_off[1].usable = false;
    put_for(&store, &alpha, "alpha", "ticket", Vec::new(), &["t1"]).await;
    put_for(&store, &beta, "beta", "ticket", Vec::new(), &["t2"]).await;

    // Alpha's alert recovers; beta's stays, and the note names beta.
    let ev = run(&store, &some_off, &each_m, now).await;
    assert_eq!(names(&ev), ["recovered"]);
    assert_eq!(
        alert_of(&ev.changes[0])
            .record
            .as_ref()
            .map(|r| r.plugin_id.as_str()),
        Some("alpha")
    );
    assert_eq!(
        ev.notes,
        [
            "no data from beta:ticket (the plugin is turned off)",
            left_out
        ]
    );
    assert!(!ev.stale);
    assert_eq!(ev.state, MonitorState::Warn);
    assert_eq!(live(&store, "m1").await.len(), 1);

    // The count over the two takes no count while one has no data.
    let ev = run(&store, &some_off, &count_m, now).await;
    assert!(ev.changes.is_empty());
    assert_eq!(ev.state, MonitorState::Alert);
    assert_eq!(
        ev.notes,
        [
            "no data from beta:ticket (the plugin is turned off)",
            left_out
        ]
    );
    assert_eq!(live(&store, "m2").await.len(), 1);

    // Beta is back: both are taken again.
    let ev = run(&store, &all, &count_m, now).await;
    assert_eq!(names(&ev), ["recovered"]);
}

#[tokio::test]
async fn at_most_eight_notes_are_kept_seven_then_and_n_more() {
    let (_dir, store) = open().await;
    let now = time(AT);
    // One resource with data and nine that never synced: the monitor is
    // evaluated over the first and names the nine.
    let mut all = Vec::new();
    for n in 0..10 {
        let id = format!("p{n}");
        let manifest = plugin_manifest(&id, TICKETS);
        let mut w = watched(&id, &manifest, "ticket");
        if n > 0 {
            w.last_ok_at = None;
        }
        all.push(w);
    }
    let shape = MonitorTarget::Shape {
        shape: "ticket".into(),
    };
    let m = Monitor {
        level: Some(AlertLevel::Warn),
        ..monitor("m1", MonitorKind::Each, shape, json!({"status": ["todo"]}))
    };
    let ev = run(&store, &all, &m, now).await;
    assert!(!ev.stale);
    assert_eq!(ev.notes.len(), 8);
    for (n, note) in ev.notes.iter().take(7).enumerate() {
        let expected = format!(
            "no data from p{}:ticket (the resource has not synced yet)",
            n + 1
        );
        assert_eq!(note, &expected);
    }
    assert_eq!(ev.notes[7], "and 2 more");
}

#[tokio::test]
async fn a_filter_that_no_longer_fits_is_broken_not_evaluated_and_keeps_its_alerts() {
    let (_dir, store) = open().await;
    let now = time(AT);
    let record = item(
        "a1",
        json!({"status": "open", "comments": 4}),
        Some("2026-12-01T00:00:00Z"),
    );
    put(&store, vec![record], &[]).await;
    let m = each(json!({"comments": {"min": 3}}));
    let ev = run(&store, &[issues()], &m, now).await;
    assert_eq!(names(&ev), ["opened"]);

    // The field is made unfilterable.
    let unfiltered = TYPED.replace(
        "key = \"comments\"\nlabel = \"Comments\"\ntype = \"number\"\nsortable = true\nfilterable = true",
        "key = \"comments\"\nlabel = \"Comments\"\ntype = \"number\"\nsortable = true",
    );
    assert_ne!(unfiltered, TYPED);
    let changed = watched(PLUGIN, &manifest(&unfiltered), "issue");
    let ev = run(&store, &[changed], &m, now).await;
    assert!(ev.changes.is_empty());
    assert!(!ev.stale);
    assert_eq!(ev.state, MonitorState::Warn);
    assert_eq!(
        ev.notes,
        ["the filter no longer fits the resource's fields, so the monitor is not evaluated"]
    );
    assert_eq!(live(&store, "m1").await.len(), 1);

    // A monitor over a resource no plugin declares is not evaluated either
    // (this one shares m1's id, so its alert is the open one).
    let lost = each(json!({}));
    let ev = run(&store, &[], &lost, now).await;
    assert!(ev.changes.is_empty());
    assert_eq!(ev.state, MonitorState::Warn);
    assert_eq!(
        ev.notes,
        ["the plugin or resource it watches is not loaded"]
    );
}

#[tokio::test]
async fn a_message_is_the_records_values_and_the_default_is_the_title() {
    let (_dir, store) = open().await;
    let all = vec![issues()];
    let now = time(AT);
    put(
        &store,
        vec![item(
            "a1",
            json!({
                "status": "open",
                "labels": ["bug", "ui"],
                "comments": 12,
                "private": true,
                "created_at": "2026-12-01T09:30:00+02:00"
            }),
            Some("2026-12-01T00:00:00Z"),
        )],
        &[],
    )
    .await;
    let template = "{title}/{id} [{status}] {labels} #{comments} {private} {created_at} -{summary}- {updated_at} {nothing} {";
    let m = Monitor {
        message: Some(template.into()),
        ..each(json!({}))
    };
    let ev = run(&store, &all, &m, now).await;
    assert_eq!(
        alert_of(&ev.changes[0]).message,
        "A1/a1 [Open] bug, ui #12 true 2026-12-01T07:30:00Z -- 2026-12-01T00:00:00Z {"
    );

    // An empty rendering falls back to the default, the record's title.
    let (_dir, store) = open().await;
    put(
        &store,
        vec![issue("a1", "open", "2026-12-01T00:00:00Z")],
        &[],
    )
    .await;
    let blank = Monitor {
        message: Some("{summary}".into()),
        ..each(json!({}))
    };
    let ev = run(&store, &all, &blank, now).await;
    assert_eq!(alert_of(&ev.changes[0]).message, "A1");

    // A count's message names {count}.
    let (_dir, store) = open().await;
    put_open(&store, 3).await;
    let counted = Monitor {
        message: Some("{count} open".into()),
        alert_at: Some(1),
        ..count(None, None, Compare::AtLeast)
    };
    let ev = run(&store, &all, &counted, now).await;
    assert_eq!(alert_of(&ev.changes[0]).message, "3 open");
    // A changed message of an open alert is an update, not a new alert.
    put_open(&store, 4).await;
    let ev = run(&store, &all, &counted, now).await;
    assert_eq!(names(&ev), ["updated"]);
    assert_eq!(alert_of(&ev.changes[0]).message, "4 open");
}

#[tokio::test]
async fn an_alerts_record_is_bounded_without_a_panic_and_stays_stable() {
    let (_dir, store) = open().await;
    let all = vec![issues()];
    let now = time(AT);
    // 1 + 400 two-byte characters: byte 512 is inside a character.
    let id = format!("a{}", "é".repeat(400));
    let long_title = "x".repeat(700);
    put(
        &store,
        vec![Item::new(id.clone(), long_title)
            .with_fields(json!({"status": "open"}))
            .with_updated_at(Some(time("2026-12-01T00:00:00Z")))],
        &[],
    )
    .await;
    let m = each(json!({}));
    let ev = run(&store, &all, &m, now).await;
    assert_eq!(names(&ev), ["opened"]);
    let alert = alert_of(&ev.changes[0]);
    let record = alert.record.as_ref();
    assert_eq!(record.map(|r| r.id.len()), Some(511));
    assert!(record.is_some_and(|r| id.starts_with(&r.id)));
    assert!(record.is_some_and(|r| r.title.chars().count() <= 512));
    assert!(alert.message.chars().count() <= 256);

    // The alert is found again by the record's whole id: no second one, and
    // no recovery while it matches.
    let ev = run(&store, &all, &m, now).await;
    assert!(ev.changes.is_empty());
    assert_eq!(live(&store, "m1").await.len(), 1);
    put(&store, Vec::new(), &[id.as_str()]).await;
    let ev = run(&store, &all, &m, now).await;
    assert_eq!(names(&ev), ["recovered"]);
}

/// The alert stored as `id`, read back.
async fn stored(store: &Store, id: AlertId) -> StoredAlert {
    store
        .alert(id)
        .await
        .unwrap_or_else(|e| panic!("the alert did not read: {e}"))
        .unwrap_or_else(|| panic!("the alert is not stored"))
}

async fn save(store: &Store, alert: &StoredAlert) {
    store
        .save_alert(alert)
        .await
        .unwrap_or_else(|e| panic!("the alert did not save: {e}"));
}

/// Mutes the alert `id` until a time, as the service would, and reads it back.
async fn mute(store: &Store, id: AlertId) {
    let mut alert = stored(store, id).await;
    alert.alert.muted = true;
    alert.alert.muted_until = Some(time("2026-12-31T00:00:00Z"));
    save(store, &alert).await;
}

/// A live alert written by hand, as an earlier version of a monitor left it.
fn by_hand(monitor: &str, key: &str, phase: Phase, record: Option<AlertRecord>) -> StoredAlert {
    StoredAlert {
        alert: Alert {
            id: AlertId::new(),
            monitor_id: monitor.into(),
            level: AlertLevel::Warn,
            state: AlertState::Open,
            record,
            message: "left".into(),
            opened_at: time(AT),
            recovered_at: None,
            muted: false,
            muted_until: None,
            notified_at: None,
        },
        key: key.into(),
        phase,
        since: time(AT),
    }
}

#[tokio::test]
async fn an_edited_level_escalates_and_falls_and_the_alerts_mute_is_kept() {
    let (_dir, store) = open().await;
    let all = vec![issues()];
    let now = time(AT);
    put(
        &store,
        vec![issue("a1", "open", "2026-12-01T00:00:00Z")],
        &[],
    )
    .await;
    let warn = each(json!({"status": ["open"]}));
    let ev = run(&store, &all, &warn, now).await;
    let id = alert_of(&ev.changes[0]).id;
    mute(&store, id).await;

    let loud = Monitor {
        level: Some(AlertLevel::Alert),
        ..warn.clone()
    };
    let ev = run(&store, &all, &loud, now).await;
    assert_eq!(names(&ev), ["escalated"]);
    assert_eq!(ev.state, MonitorState::Alert);
    let row = stored(&store, id).await;
    assert_eq!(row.alert.level, AlertLevel::Alert);
    assert!(row.alert.muted);
    assert_eq!(row.alert.muted_until, Some(time("2026-12-31T00:00:00Z")));
    assert_eq!(row.phase, Phase::Open);

    let ev = run(&store, &all, &warn, now).await;
    assert_eq!(names(&ev), ["updated"]);
    assert_eq!(ev.state, MonitorState::Warn);
    let row = stored(&store, id).await;
    assert_eq!(row.alert.level, AlertLevel::Warn);
    assert!(row.alert.muted);
    assert_eq!(row.alert.muted_until, Some(time("2026-12-31T00:00:00Z")));
}

#[tokio::test]
async fn a_changed_message_is_an_update_and_the_alerts_mute_is_kept() {
    let (_dir, store) = open().await;
    let all = vec![issues()];
    let now = time(AT);
    put(
        &store,
        vec![issue("a1", "open", "2026-12-01T00:00:00Z")],
        &[],
    )
    .await;
    let plain = each(json!({}));
    let ev = run(&store, &all, &plain, now).await;
    let id = alert_of(&ev.changes[0]).id;
    assert_eq!(alert_of(&ev.changes[0]).message, "A1");
    mute(&store, id).await;

    let worded = Monitor {
        message: Some("{id} needs a look".into()),
        ..plain
    };
    let ev = run(&store, &all, &worded, now).await;
    assert_eq!(names(&ev), ["updated"]);
    assert_eq!(alert_of(&ev.changes[0]).message, "a1 needs a look");
    let row = stored(&store, id).await;
    assert_eq!(row.alert.message, "a1 needs a look");
    assert!(row.alert.muted);
    assert_eq!(row.alert.muted_until, Some(time("2026-12-31T00:00:00Z")));
    assert!(run(&store, &all, &worded, now).await.changes.is_empty());
}

#[tokio::test]
async fn a_records_new_title_is_saved_without_a_change() {
    let (_dir, store) = open().await;
    let all = vec![issues()];
    let now = time(AT);
    put(
        &store,
        vec![issue("a1", "open", "2026-12-01T00:00:00Z")],
        &[],
    )
    .await;
    // The message names the id, so a new title does not change it.
    let m = Monitor {
        message: Some("{id}".into()),
        ..each(json!({}))
    };
    let ev = run(&store, &all, &m, now).await;
    let id = alert_of(&ev.changes[0]).id;

    let renamed = Item::new("a1", "Renamed")
        .with_fields(json!({"status": "open"}))
        .with_updated_at(Some(time("2026-12-01T00:00:00Z")));
    put(&store, vec![renamed], &[]).await;
    let ev = run(&store, &all, &m, now).await;
    assert!(ev.changes.is_empty());
    let row = stored(&store, id).await;
    assert_eq!(
        row.alert.record.as_ref().map(|r| r.title.as_str()),
        Some("Renamed")
    );
    assert_eq!(row.alert.message, "a1");
}

#[tokio::test]
async fn an_alert_that_does_not_fit_the_monitors_kind_is_retired_in_both_directions() {
    let (_dir, store) = open().await;
    let all = vec![issues()];
    let now = time(AT);
    put_open(&store, 0).await;

    // An `each` monitor that was a `count`: its alert has no record.
    let each_m = each(json!({"status": ["open"]}));
    let open_blank = by_hand("m1", "", Phase::Open, None);
    let pending_blank = by_hand("m1", "\0", Phase::Pending, None);
    save(&store, &open_blank).await;
    save(&store, &pending_blank).await;
    let ev = run(&store, &all, &each_m, now).await;
    assert_eq!(names(&ev), ["recovered"]);
    assert_eq!(alert_of(&ev.changes[0]).id, open_blank.alert.id);
    assert_eq!(
        stored(&store, open_blank.alert.id).await.phase,
        Phase::Recovered
    );
    assert!(store
        .alert(pending_blank.alert.id)
        .await
        .is_ok_and(|a| a.is_none()));
    assert!(live(&store, "m1").await.is_empty());
    assert_eq!(ev.state, MonitorState::Ok);

    // A `count` monitor that was an `each`: its alerts are a record's.
    let count_m = count(Some(2), Some(4), Compare::AtLeast);
    let record = AlertRecord {
        plugin_id: PLUGIN.into(),
        resource: "issue".into(),
        id: "a1".into(),
        title: "A1".into(),
    };
    let open_record = by_hand("m2", "typed\0issue\0a1", Phase::Open, Some(record.clone()));
    let pending_record = by_hand("m2", "typed\0issue\0a2", Phase::Pending, Some(record));
    save(&store, &open_record).await;
    save(&store, &pending_record).await;
    let ev = run(&store, &all, &count_m, now).await;
    assert_eq!(names(&ev), ["recovered"]);
    assert_eq!(alert_of(&ev.changes[0]).id, open_record.alert.id);
    assert_eq!(
        stored(&store, open_record.alert.id).await.phase,
        Phase::Recovered
    );
    assert!(live(&store, "m2").await.is_empty());
    assert_eq!(ev.state, MonitorState::Ok);
}

#[tokio::test]
async fn a_retargeted_resource_monitor_recovers_the_alerts_of_what_it_no_longer_watches() {
    let (_dir, store) = open().await;
    let now = time(AT);
    let alpha = plugin_manifest("alpha", TICKETS);
    let beta = plugin_manifest("beta", TICKETS);
    put_for(
        &store,
        &alpha,
        "alpha",
        "ticket",
        vec![ticket("t1", "AB-7")],
        &[],
    )
    .await;
    put_for(
        &store,
        &beta,
        "beta",
        "ticket",
        vec![ticket("t2", "CD-7")],
        &[],
    )
    .await;
    let all = vec![
        watched("alpha", &alpha, "ticket"),
        watched("beta", &beta, "ticket"),
    ];
    let at_alpha = Monitor {
        level: Some(AlertLevel::Warn),
        ..monitor(
            "m1",
            MonitorKind::Each,
            MonitorTarget::Resource {
                plugin_id: "alpha".into(),
                resource: "ticket".into(),
            },
            json!({"ref": {"contains": "7"}}),
        )
    };
    let ev = run(&store, &all, &at_alpha, now).await;
    assert_eq!(names(&ev), ["opened"]);
    let old = alert_of(&ev.changes[0]).id;

    // Retargeted to beta, which is loaded and fresh: alpha's alert recovers.
    let at_beta = Monitor {
        target: MonitorTarget::Resource {
            plugin_id: "beta".into(),
            resource: "ticket".into(),
        },
        ..at_alpha
    };
    let ev = run(&store, &all, &at_beta, now).await;
    assert_eq!(names(&ev), ["recovered", "opened"]);
    assert_eq!(stored(&store, old).await.phase, Phase::Recovered);
    let kept = live(&store, "m1").await;
    assert_eq!(kept.len(), 1);
    assert!(kept[0].key.starts_with("beta\0ticket\0"));
}

#[tokio::test]
async fn a_shape_monitor_recovers_sources_no_longer_of_the_shape_and_keeps_unloaded_ones() {
    let (_dir, store) = open().await;
    let now = time(AT);
    let alpha = plugin_manifest("alpha", TICKETS);
    let beta = plugin_manifest("beta", TICKETS);
    put_for(
        &store,
        &alpha,
        "alpha",
        "ticket",
        vec![ticket("t1", "AB-7")],
        &[],
    )
    .await;
    put_for(
        &store,
        &beta,
        "beta",
        "ticket",
        vec![ticket("t2", "CD-7")],
        &[],
    )
    .await;
    let alpha_w = watched("alpha", &alpha, "ticket");
    let beta_w = watched("beta", &beta, "ticket");
    let m = Monitor {
        level: Some(AlertLevel::Warn),
        ..monitor(
            "m1",
            MonitorKind::Each,
            MonitorTarget::Shape {
                shape: "ticket".into(),
            },
            json!({"reference": {"contains": "7"}}),
        )
    };
    let both = vec![alpha_w.clone(), beta_w.clone()];
    let ev = run(&store, &both, &m, now).await;
    assert_eq!(names(&ev), ["opened", "opened"]);
    let beta_alert = live(&store, "m1")
        .await
        .into_iter()
        .find(|a| a.key.starts_with("beta\0"))
        .unwrap_or_else(|| panic!("no alert of beta"));

    // Beta's plugin is not loaded: its alert is kept (no data, as before).
    let ev = run(&store, &only(&alpha_w), &m, now).await;
    assert!(ev.changes.is_empty());
    assert_eq!(live(&store, "m1").await.len(), 2);

    // Loaded, and no longer of the shape: it recovers.
    let mut off_shape = beta_w.clone();
    off_shape.decl.shape = None;
    let ev = run(&store, &[alpha_w.clone(), off_shape], &m, now).await;
    assert_eq!(names(&ev), ["recovered"]);
    assert_eq!(
        stored(&store, beta_alert.alert.id).await.phase,
        Phase::Recovered
    );
    assert_eq!(live(&store, "m1").await.len(), 1);

    // Back in the shape, its record opens a new alert.
    let ev = run(&store, &both, &m, now).await;
    assert_eq!(names(&ev), ["opened"]);
    let second = alert_of(&ev.changes[0]).id;

    // A loaded plugin that no longer declares the resource: it recovers.
    let mut renamed = beta_w;
    renamed.decl.kind = "other".into();
    let ev = run(&store, &[alpha_w, renamed], &m, now).await;
    assert_eq!(names(&ev), ["recovered"]);
    assert_eq!(stored(&store, second).await.phase, Phase::Recovered);
    let kept = live(&store, "m1").await;
    assert_eq!(kept.len(), 1);
    assert!(kept[0].key.starts_with("alpha\0"));
}
