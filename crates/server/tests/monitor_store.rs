//! Migration 0014's tables through the store: a person's monitors, each
//! monitor's state and the alerts (`store/monitors.rs`).

use chrono::{DateTime, Duration, Utc};
use smithagents_core::ids::AlertId;
use smithagents_core::monitor::{
    Alert, AlertLevel, AlertRecord, AlertState, MonitorKind, MonitorState, MonitorTarget,
    NewMonitor,
};
use smithagents_server::store::{
    AlertsQuery, MonitorRow, Phase, Purged, Store, StoreError, StoredAlert, StoredMonitor,
};
use sqlx::sqlite::SqliteConnectOptions;
use sqlx::SqlitePool;

const FIXED_TEXT: &str = "a stored monitor or alert cannot be read";

fn time(s: &str) -> DateTime<Utc> {
    s.parse()
        .unwrap_or_else(|e| panic!("a test time {s} does not parse: {e}"))
}

async fn memory() -> Store {
    Store::open_in_memory()
        .await
        .unwrap_or_else(|e| panic!("the in-memory store did not open: {e}"))
}

fn spec(label: &str) -> NewMonitor {
    NewMonitor {
        label: label.into(),
        target: MonitorTarget::Resource {
            plugin_id: "github".into(),
            resource: "issue".into(),
        },
        filter: serde_json::json!({"title": "checkout"}),
        kind: MonitorKind::Each,
        level: Some(AlertLevel::Warn),
        warn_at: None,
        alert_at: None,
        compare: None,
        hold_secs: Some(600),
        renotify_secs: None,
        message: Some("{title} is waiting".into()),
    }
}

fn monitor(id: &str, label: &str, created: &str) -> StoredMonitor {
    StoredMonitor {
        id: id.into(),
        spec: spec(label),
        created_at: time(created),
        updated_at: time(created),
    }
}

fn row(id: &str, seen: &str) -> MonitorRow {
    MonitorRow {
        id: id.into(),
        enabled: true,
        enabled_at: Some(time("2026-12-01T08:00:00Z")),
        muted: true,
        muted_until: Some(time("2026-12-09T08:00:00Z")),
        state: MonitorState::Warn,
        state_since: Some(time("2026-12-02T08:00:00Z")),
        stale: true,
        notes: vec!["one resource has no data".into(), "another".into()],
        evaluated_at: Some(time("2026-12-03T08:00:00Z")),
        seen_at: time(seen),
    }
}

/// An alert of `monitor_id` about the record at `key`, opened at `opened`.
fn alert_at(monitor_id: &str, key: &str, phase: Phase, opened: &str) -> StoredAlert {
    let opened_at = time(opened);
    let recovered = phase == Phase::Recovered;
    StoredAlert {
        alert: Alert {
            id: AlertId::new(),
            monitor_id: monitor_id.into(),
            level: AlertLevel::Warn,
            state: if recovered {
                AlertState::Recovered
            } else {
                AlertState::Open
            },
            record: Some(AlertRecord {
                plugin_id: "github".into(),
                resource: "issue".into(),
                id: key.into(),
                title: "Checkout fails".into(),
            }),
            message: "Checkout fails".into(),
            opened_at,
            recovered_at: recovered.then_some(opened_at),
            muted: false,
            muted_until: None,
            notified_at: None,
        },
        key: key.into(),
        phase,
        since: opened_at,
    }
}

fn live(monitor_id: &str, key: &str, phase: Phase) -> StoredAlert {
    alert_at(monitor_id, key, phase, "2026-12-05T08:00:00Z")
}

async fn raw_pool(db: &std::path::Path) -> SqlitePool {
    SqlitePool::connect_with(SqliteConnectOptions::new().filename(db))
        .await
        .unwrap_or_else(|e| panic!("the second pool did not open: {e}"))
}

#[tokio::test]
async fn a_second_live_alert_for_one_record_is_refused_by_the_store() {
    let store = memory().await;
    store
        .save_alert(&live("m1", "github\0issue\0#1", Phase::Open))
        .await
        .unwrap();
    assert!(store
        .save_alert(&live("m1", "github\0issue\0#1", Phase::Pending))
        .await
        .is_err());
    // another record, another monitor, and a recovered one are all fine
    store
        .save_alert(&live("m1", "github\0issue\0#2", Phase::Open))
        .await
        .unwrap();
    store
        .save_alert(&live("m2", "github\0issue\0#1", Phase::Open))
        .await
        .unwrap();
    store
        .save_alert(&live("m1", "github\0issue\0#1", Phase::Recovered))
        .await
        .unwrap();
    assert_eq!(store.live_alerts("m1").await.unwrap().len(), 2);
}

#[tokio::test]
async fn saving_an_alert_again_by_its_id_replaces_it() {
    let store = memory().await;
    let mut first = live("m1", "#1", Phase::Open);
    store.save_alert(&first).await.unwrap();
    first.alert.level = AlertLevel::Alert;
    first.alert.notified_at = Some(time("2026-12-05T09:00:00Z"));
    store.save_alert(&first).await.unwrap();
    let read = store.alert(first.alert.id).await.unwrap().unwrap();
    assert_eq!(read.alert, first.alert);
    assert_eq!(read.key, "#1");
    assert_eq!(read.phase, Phase::Open);
    assert_eq!(read.since, first.since);
    assert_eq!(store.live_alerts("m1").await.unwrap().len(), 1);
    assert_eq!(store.open_alerts().await.unwrap().len(), 1);
    assert!(store.alert(AlertId::new()).await.unwrap().is_none());
    store.delete_alert(first.alert.id).await.unwrap();
    assert!(store.alert(first.alert.id).await.unwrap().is_none());
}

#[tokio::test]
async fn open_alerts_are_every_open_one_of_every_monitor() {
    let store = memory().await;
    store
        .save_alert(&live("m1", "#1", Phase::Open))
        .await
        .unwrap();
    store
        .save_alert(&live("m1", "#2", Phase::Pending))
        .await
        .unwrap();
    store
        .save_alert(&live("m2", "#1", Phase::Open))
        .await
        .unwrap();
    store
        .save_alert(&live("m2", "#2", Phase::Recovered))
        .await
        .unwrap();
    let open = store.open_alerts().await.unwrap();
    assert_eq!(open.len(), 2);
    assert!(open.iter().all(|a| a.phase == Phase::Open));
}

#[tokio::test]
async fn recovering_live_alerts_keeps_the_open_ones_as_history_and_drops_the_pending() {
    let store = memory().await;
    let open = live("m1", "#1", Phase::Open);
    let pending = live("m1", "#2", Phase::Pending);
    let other = live("m2", "#1", Phase::Open);
    for a in [&open, &pending, &other] {
        store.save_alert(a).await.unwrap();
    }
    let at = time("2026-12-06T10:00:00Z");
    let recovered = store.recover_live_alerts("m1", at).await.unwrap();
    assert_eq!(recovered.len(), 1);
    assert_eq!(recovered[0].id, open.alert.id);
    assert_eq!(recovered[0].state, AlertState::Recovered);
    assert_eq!(recovered[0].recovered_at, Some(at));

    assert!(store.live_alerts("m1").await.unwrap().is_empty());
    assert!(store.alert(pending.alert.id).await.unwrap().is_none());
    let read = store.alert(open.alert.id).await.unwrap().unwrap();
    assert_eq!(read.phase, Phase::Recovered);
    assert_eq!(read.alert, recovered[0]);
    // listed as history, and the other monitor's alert is untouched
    let listed = store
        .list_alerts(&AlertsQuery {
            state: Some(AlertState::Recovered),
            monitor: Some("m1"),
            monitors: None,
            before: None,
            limit: 50,
        })
        .await
        .unwrap();
    assert_eq!(listed, recovered);
    assert_eq!(store.live_alerts("m2").await.unwrap().len(), 1);
    // the record may alert again now
    store
        .save_alert(&live("m1", "#1", Phase::Open))
        .await
        .unwrap();
}

#[tokio::test]
async fn the_purge_removes_only_what_is_old_enough() {
    let store = memory().await;
    let now = time("2026-12-05T08:00:00Z");
    let day = Duration::days(1);
    // Recovered alerts: 29 days ago stays, 31 days ago goes; an open one never goes by age.
    let young = alert_at("known", "#1", Phase::Recovered, "2026-11-06T08:00:00Z");
    let old = alert_at("known", "#2", Phase::Recovered, "2026-11-04T08:00:00Z");
    let open = alert_at("known", "#3", Phase::Open, "2026-09-01T08:00:00Z");
    // Monitors the daemon no longer knows.
    let gone_alert = alert_at("gone", "#1", Phase::Open, "2026-11-01T08:00:00Z");
    let kept_alert = alert_at("kept", "#1", Phase::Open, "2026-11-01T08:00:00Z");
    for a in [&young, &old, &open, &gone_alert, &kept_alert] {
        store.save_alert(a).await.unwrap();
    }
    store
        .save_monitor_row(&row("known", "2026-06-01T08:00:00Z"))
        .await
        .unwrap();
    store
        .save_monitor_row(&row("gone", "2026-11-04T08:00:00Z"))
        .await
        .unwrap();
    store
        .save_monitor_row(&row("kept", "2026-11-06T08:00:00Z"))
        .await
        .unwrap();

    let purged = store
        .purge_monitors(now, &["known".to_string()])
        .await
        .unwrap();
    assert_eq!(
        purged,
        Purged {
            alerts: 2,
            monitors: 1
        }
    );
    assert!(store.alert(old.alert.id).await.unwrap().is_none());
    assert!(store.alert(young.alert.id).await.unwrap().is_some());
    assert!(store.alert(open.alert.id).await.unwrap().is_some());
    assert!(store.alert(gone_alert.alert.id).await.unwrap().is_none());
    assert!(store.alert(kept_alert.alert.id).await.unwrap().is_some());
    assert!(store.monitor_row("gone").await.unwrap().is_none());
    assert!(store.monitor_row("kept").await.unwrap().is_some());
    // A known monitor stays however old, and its `seen_at` is now.
    let known = store.monitor_row("known").await.unwrap().unwrap();
    assert_eq!(known.seen_at, now);

    // It stops being known: 29 days on it stays, 31 days on it goes.
    let none: [String; 0] = [];
    let first = store.purge_monitors(now + day * 29, &none).await.unwrap();
    assert_eq!(
        first.monitors, 1,
        "only `kept` (seen 2026-11-06) is over 30 days by then"
    );
    assert!(store.monitor_row("known").await.unwrap().is_some());
    let second = store.purge_monitors(now + day * 31, &none).await.unwrap();
    assert_eq!(second.monitors, 1);
    assert!(store.monitor_row("known").await.unwrap().is_none());
    // Its alerts went with it.
    assert!(store.alert(open.alert.id).await.unwrap().is_none());
    assert!(store.alert(young.alert.id).await.unwrap().is_none());
}

#[tokio::test]
async fn the_purge_keeps_at_most_5000_recovered_alerts_a_monitor() {
    let store = memory().await;
    let now = time("2026-12-06T08:00:00Z");
    let base = time("2026-12-01T00:00:00Z");
    let at =
        |i: i64| (base + Duration::seconds(i)).to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    // 5,003 recovered alerts of one monitor, oldest first, none old enough
    // for the 30 days; three of another monitor; one open alert of the first.
    let mut flapping = Vec::new();
    for i in 0..5_003 {
        let a = alert_at("m1", &format!("#{i}"), Phase::Recovered, &at(i));
        store
            .save_alert(&a)
            .await
            .unwrap_or_else(|e| panic!("an alert was not saved: {e}"));
        flapping.push(a.alert.id);
    }
    let others: Vec<AlertId> = {
        let mut ids = Vec::new();
        for i in 0..3 {
            let a = alert_at("m2", &format!("#{i}"), Phase::Recovered, &at(i));
            store
                .save_alert(&a)
                .await
                .unwrap_or_else(|e| panic!("an alert was not saved: {e}"));
            ids.push(a.alert.id);
        }
        ids
    };
    let open = alert_at("m1", "#open", Phase::Open, &at(0));
    store
        .save_alert(&open)
        .await
        .unwrap_or_else(|e| panic!("an alert was not saved: {e}"));

    let purged = store
        .purge_monitors(now, &["m1".to_string(), "m2".to_string()])
        .await
        .unwrap_or_else(|e| panic!("the purge failed: {e}"));

    assert_eq!(purged.alerts, 3, "the three oldest recovered alerts went");
    for id in &flapping[..3] {
        assert!(store.alert(*id).await.ok().flatten().is_none());
    }
    for id in &flapping[3..] {
        assert!(store.alert(*id).await.ok().flatten().is_some());
    }
    for id in &others {
        assert!(store.alert(*id).await.ok().flatten().is_some());
    }
    assert!(store.alert(open.alert.id).await.ok().flatten().is_some());
}

#[tokio::test]
async fn deleting_a_monitor_takes_its_state_and_alerts_and_nothing_else() {
    let store = memory().await;
    let a = monitor("a", "A", "2026-12-01T08:00:00Z");
    let b = monitor("b", "B", "2026-12-01T09:00:00Z");
    store.insert_user_monitor(&a).await.unwrap();
    store.insert_user_monitor(&b).await.unwrap();
    for id in ["a", "b"] {
        store
            .save_monitor_row(&row(id, "2026-12-05T08:00:00Z"))
            .await
            .unwrap();
        store
            .save_alert(&live(id, "#1", Phase::Open))
            .await
            .unwrap();
        store
            .save_alert(&live(id, "#2", Phase::Recovered))
            .await
            .unwrap();
    }
    assert!(store.delete_user_monitor("a").await.unwrap());
    assert!(!store.delete_user_monitor("a").await.unwrap());
    assert!(store.user_monitor("a").await.unwrap().is_none());
    assert!(store.monitor_row("a").await.unwrap().is_none());
    let left = store
        .list_alerts(&AlertsQuery {
            state: None,
            monitor: Some("a"),
            monitors: None,
            before: None,
            limit: 50,
        })
        .await
        .unwrap();
    assert!(left.is_empty());
    assert!(store.live_alerts("a").await.unwrap().is_empty());
    // b is whole
    assert_eq!(store.user_monitor("b").await.unwrap(), Some(b));
    assert!(store.monitor_row("b").await.unwrap().is_some());
    assert_eq!(store.live_alerts("b").await.unwrap().len(), 1);
    assert_eq!(
        store
            .list_alerts(&AlertsQuery {
                state: None,
                monitor: Some("b"),
                monitors: None,
                before: None,
                limit: 50,
            })
            .await
            .unwrap()
            .len(),
        2
    );
}

#[tokio::test]
async fn listing_is_newest_first_filtered_by_state_and_monitor_and_pages_by_before() {
    let store = memory().await;
    let a1 = alert_at("m1", "#1", Phase::Open, "2026-12-05T08:00:00Z");
    let a2 = alert_at("m1", "#2", Phase::Recovered, "2026-12-05T09:00:00Z");
    let a3 = alert_at("m2", "#1", Phase::Open, "2026-12-05T10:00:00Z");
    let a4 = alert_at("m2", "#2", Phase::Recovered, "2026-12-05T11:00:00Z");
    let a5 = alert_at("m1", "#3", Phase::Open, "2026-12-05T12:00:00Z");
    let pending = alert_at("m1", "#4", Phase::Pending, "2026-12-05T13:00:00Z");
    for a in [&a1, &a2, &a3, &a4, &a5, &pending] {
        store.save_alert(a).await.unwrap();
    }
    let ids = |alerts: &[Alert]| alerts.iter().map(|a| a.id).collect::<Vec<_>>();
    let query = |state, monitor, before, limit| AlertsQuery {
        state,
        monitor,
        monitors: None,
        before,
        limit,
    };

    let all = store
        .list_alerts(&query(None, None, None, 50))
        .await
        .unwrap();
    assert_eq!(
        ids(&all),
        vec![
            a5.alert.id,
            a4.alert.id,
            a3.alert.id,
            a2.alert.id,
            a1.alert.id
        ],
        "newest first, and the pending one is never listed"
    );
    let open = store
        .list_alerts(&query(Some(AlertState::Open), None, None, 50))
        .await
        .unwrap();
    assert_eq!(ids(&open), vec![a5.alert.id, a3.alert.id, a1.alert.id]);
    let m1 = store
        .list_alerts(&query(None, Some("m1"), None, 50))
        .await
        .unwrap();
    assert_eq!(ids(&m1), vec![a5.alert.id, a2.alert.id, a1.alert.id]);

    // pages of two, then `before` the last one, until empty
    let mut seen = Vec::new();
    let mut before = None;
    loop {
        let page = store
            .list_alerts(&query(None, None, before, 2))
            .await
            .unwrap();
        if page.is_empty() {
            break;
        }
        assert!(page.len() <= 2);
        before = page.last().map(|a| a.id);
        seen.extend(ids(&page));
    }
    assert_eq!(seen, ids(&all));
    // a `before` that names nothing lists nothing
    let none = store
        .list_alerts(&query(None, None, Some(AlertId::new()), 50))
        .await
        .unwrap();
    assert!(none.is_empty());
}

#[tokio::test]
async fn the_shown_monitors_filter_keeps_pages_full_and_an_empty_list_lists_nothing() {
    let store = memory().await;
    // Alternating, oldest first: a, b, a, b, a, b; the hidden `b` is newest.
    let made: Vec<StoredAlert> = ["08", "09", "10", "11", "12", "13"]
        .iter()
        .enumerate()
        .map(|(i, hour)| {
            let monitor = if i % 2 == 0 { "a" } else { "b" };
            alert_at(
                monitor,
                &format!("#{i}"),
                Phase::Open,
                &format!("2026-12-05T{hour}:00:00Z"),
            )
        })
        .collect();
    for a in &made {
        store.save_alert(a).await.unwrap();
    }
    let shown = ["a".to_owned()];
    let query = |monitors, before, limit| AlertsQuery {
        state: None,
        monitor: None,
        monitors,
        before,
        limit,
    };
    let ids = |alerts: &[Alert]| alerts.iter().map(|a| a.id).collect::<Vec<_>>();

    // Newest first the shown ones are the 5th, the 3rd and the 1st made.
    let first = store
        .list_alerts(&query(Some(&shown), None, 2))
        .await
        .unwrap();
    assert_eq!(ids(&first), [made[4].alert.id, made[2].alert.id]);
    let next = store
        .list_alerts(&query(Some(&shown), Some(made[2].alert.id), 2))
        .await
        .unwrap();
    assert_eq!(ids(&next), [made[0].alert.id]);
    let none = store
        .list_alerts(&query(Some(&[]), None, 50))
        .await
        .unwrap();
    assert!(none.is_empty());
}

#[tokio::test]
async fn a_persons_monitor_round_trips_and_an_unknown_one_is_not_updated() {
    let store = memory().await;
    let mut m = monitor(
        "5e0c1c3e-0d7f-4a7e-9c11-3f2a1b4d5e6f",
        "Mine",
        "2026-12-01T08:00:00Z",
    );
    store.insert_user_monitor(&m).await.unwrap();
    assert_eq!(store.user_monitor(&m.id).await.unwrap(), Some(m.clone()));
    assert!(store.user_monitor("nope").await.unwrap().is_none());

    m.spec.label = "Renamed".into();
    m.updated_at = time("2026-12-02T08:00:00Z");
    assert!(store.update_user_monitor(&m).await.unwrap());
    let read = store.user_monitor(&m.id).await.unwrap().unwrap();
    assert_eq!(read.spec.label, "Renamed");
    assert_eq!(read.created_at, time("2026-12-01T08:00:00Z"));
    assert_eq!(read.updated_at, time("2026-12-02T08:00:00Z"));

    let unknown = monitor("unknown", "X", "2026-12-01T08:00:00Z");
    assert!(!store.update_user_monitor(&unknown).await.unwrap());
    assert!(store.user_monitor("unknown").await.unwrap().is_none());

    // by created_at, then id
    let early = monitor("zz", "Early", "2026-11-01T08:00:00Z");
    let tie = monitor("aa", "Tie", "2026-12-01T08:00:00Z");
    store.insert_user_monitor(&early).await.unwrap();
    store.insert_user_monitor(&tie).await.unwrap();
    let order = store
        .user_monitors()
        .await
        .unwrap()
        .into_iter()
        .map(|m| m.id)
        .collect::<Vec<_>>();
    assert_eq!(
        order,
        vec!["zz".to_string(), m.id.clone(), "aa".to_string()]
    );
}

#[tokio::test]
async fn a_monitor_row_round_trips_and_a_second_save_replaces_it() {
    let store = memory().await;
    let r = row("github:review-waiting", "2026-12-05T08:00:00Z");
    store.save_monitor_row(&r).await.unwrap();
    assert_eq!(store.monitor_row(&r.id).await.unwrap(), Some(r.clone()));
    assert!(store.monitor_row("nope").await.unwrap().is_none());

    let changed = MonitorRow {
        enabled: false,
        muted: false,
        muted_until: None,
        state: MonitorState::NoData,
        stale: false,
        notes: vec![],
        seen_at: time("2026-12-06T08:00:00Z"),
        ..r.clone()
    };
    store.save_monitor_row(&changed).await.unwrap();
    store
        .save_monitor_row(&row("other", "2026-12-05T08:00:00Z"))
        .await
        .unwrap();
    assert_eq!(store.monitor_row(&r.id).await.unwrap(), Some(changed));
    assert_eq!(store.monitor_rows().await.unwrap().len(), 2);
}

#[tokio::test]
async fn a_row_that_cannot_be_read_is_left_out_and_never_quoted() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("unreadable.db");
    let store = Store::open(&db).await.unwrap();
    let good = live("m1", "#1", Phase::Open);
    let bad = live("m1", "#2", Phase::Open);
    store.save_alert(&good).await.unwrap();
    store.save_alert(&bad).await.unwrap();
    store
        .save_monitor_row(&row("m1", "2026-12-05T08:00:00Z"))
        .await
        .unwrap();
    store
        .insert_user_monitor(&monitor("u1", "Fine", "2026-12-01T08:00:00Z"))
        .await
        .unwrap();
    store
        .insert_user_monitor(&monitor("u2", "Broken", "2026-12-02T08:00:00Z"))
        .await
        .unwrap();

    let raw = raw_pool(&db).await;
    sqlx::query("UPDATE alerts SET alert_json = ? WHERE id = ?")
        .bind("{\"message\": \"SECRET\"")
        .bind(bad.alert.id.to_string())
        .execute(&raw)
        .await
        .unwrap();
    sqlx::query("UPDATE monitor_state SET notes_json = ? WHERE monitor_id = ?")
        .bind("SECRET")
        .bind("m1")
        .execute(&raw)
        .await
        .unwrap();
    sqlx::query("UPDATE monitors SET spec_json = ? WHERE id = ?")
        .bind("{\"label\": SECRET}")
        .bind("u2")
        .execute(&raw)
        .await
        .unwrap();

    let live_alerts = store.live_alerts("m1").await.unwrap();
    assert_eq!(live_alerts.len(), 1);
    assert_eq!(live_alerts[0].alert.id, good.alert.id);
    assert_eq!(store.open_alerts().await.unwrap().len(), 1);
    let listed = store
        .list_alerts(&AlertsQuery {
            state: None,
            monitor: None,
            monitors: None,
            before: None,
            limit: 50,
        })
        .await
        .unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(store.user_monitors().await.unwrap().len(), 1);
    assert!(store.monitor_rows().await.unwrap().is_empty());

    for err in [
        store.alert(bad.alert.id).await.map(|_| ()).unwrap_err(),
        store.monitor_row("m1").await.map(|_| ()).unwrap_err(),
        store.user_monitor("u2").await.map(|_| ()).unwrap_err(),
    ] {
        assert!(
            matches!(&err, StoreError::Corrupt(text) if text == FIXED_TEXT),
            "{err}"
        );
        assert!(!err.to_string().contains("SECRET"), "{err}");
    }
    // A live alert that cannot be read does not hold its record for ever:
    // recovering the monitor frees the key.
    store
        .recover_live_alerts("m1", time("2026-12-06T08:00:00Z"))
        .await
        .unwrap();
    store
        .save_alert(&live("m1", "#2", Phase::Open))
        .await
        .unwrap();
}

#[tokio::test]
async fn debug_of_a_stored_monitor_a_row_and_an_alert_holds_ids_only() {
    let secret = StoredMonitor {
        spec: NewMonitor {
            label: "SECRET-LABEL".into(),
            filter: serde_json::json!({"title": "SECRET-FILTER"}),
            message: Some("SECRET-MESSAGE".into()),
            ..spec("x")
        },
        ..monitor("m1", "x", "2026-12-01T08:00:00Z")
    };
    let mut state = row("m1", "2026-12-05T08:00:00Z");
    state.notes = vec!["SECRET-NOTE".into()];
    let mut a = live("m1", "SECRET-KEY", Phase::Open);
    a.alert.message = "SECRET-MESSAGE".into();
    for text in [
        format!("{secret:?}"),
        format!("{state:?}"),
        format!("{a:?}"),
    ] {
        assert!(!text.contains("SECRET"), "{text}");
    }
    assert!(format!("{secret:?}").contains("m1"));
}

#[tokio::test]
async fn a_member_over_its_bound_is_refused_by_name_and_nothing_is_written() {
    let store = memory().await;
    // a monitor's spec over 16 KiB
    let big = StoredMonitor {
        spec: NewMonitor {
            filter: serde_json::json!({"title": "x".repeat(16 * 1024)}),
            ..spec("big")
        },
        ..monitor("big", "big", "2026-12-01T08:00:00Z")
    };
    let refused = store.insert_user_monitor(&big).await;
    assert!(matches!(refused, Err(StoreError::MonitorOverBound("spec"))));
    let mut stored = monitor("small", "small", "2026-12-01T08:00:00Z");
    store.insert_user_monitor(&stored).await.unwrap();
    stored.spec = big.spec.clone();
    let refused = store.update_user_monitor(&stored).await;
    assert!(matches!(refused, Err(StoreError::MonitorOverBound("spec"))));
    assert_eq!(
        store
            .user_monitor("small")
            .await
            .unwrap()
            .map(|m| m.spec.label),
        Some("small".to_string())
    );
    assert!(store.user_monitor("big").await.unwrap().is_none());

    // an alert's message over 1 KiB, a record title over 512 characters
    let mut long_message = live("m1", "#1", Phase::Open);
    long_message.alert.message = "x".repeat(1025);
    let refused = store.save_alert(&long_message).await;
    assert!(matches!(
        refused,
        Err(StoreError::MonitorOverBound("message"))
    ));
    let mut long_title = live("m1", "#1", Phase::Open);
    if let Some(record) = long_title.alert.record.as_mut() {
        record.title = "é".repeat(513);
    }
    let refused = store.save_alert(&long_title).await;
    assert!(matches!(
        refused,
        Err(StoreError::MonitorOverBound("title"))
    ));
    assert!(store.alert(long_message.alert.id).await.unwrap().is_none());
    assert!(store.alert(long_title.alert.id).await.unwrap().is_none());
    // exactly at the bounds is fine
    let mut at_bounds = live("m1", "#1", Phase::Open);
    at_bounds.alert.message = "x".repeat(1024);
    if let Some(record) = at_bounds.alert.record.as_mut() {
        record.title = "é".repeat(512);
    }
    store.save_alert(&at_bounds).await.unwrap();

    // notes: more than 8 entries, or an entry over 512 characters
    let mut many = row("m1", "2026-12-05T08:00:00Z");
    many.notes = vec!["n".into(); 9];
    let refused = store.save_monitor_row(&many).await;
    assert!(matches!(
        refused,
        Err(StoreError::MonitorOverBound("notes"))
    ));
    let mut long = row("m1", "2026-12-05T08:00:00Z");
    long.notes = vec!["é".repeat(513)];
    let refused = store.save_monitor_row(&long).await;
    assert!(matches!(
        refused,
        Err(StoreError::MonitorOverBound("notes"))
    ));
    assert!(store.monitor_row("m1").await.unwrap().is_none());
    let mut fine = row("m1", "2026-12-05T08:00:00Z");
    fine.notes = vec!["é".repeat(512); 8];
    store.save_monitor_row(&fine).await.unwrap();
    assert!(store.monitor_row("m1").await.unwrap().is_some());
    assert!(StoreError::MonitorOverBound("spec")
        .to_string()
        .contains("spec"));
}

#[tokio::test]
async fn an_alert_whose_phase_and_state_disagree_is_refused_and_nothing_is_written() {
    let store = memory().await;
    let mut bad = Vec::new();
    for phase in [Phase::Pending, Phase::Open] {
        let mut recovered_state = live("m1", "#1", phase);
        recovered_state.alert.state = AlertState::Recovered;
        bad.push(recovered_state);
        let mut recovered_at = live("m1", "#1", phase);
        recovered_at.alert.recovered_at = Some(time("2026-12-05T09:00:00Z"));
        bad.push(recovered_at);
    }
    let mut open_state = live("m1", "#1", Phase::Recovered);
    open_state.alert.state = AlertState::Open;
    bad.push(open_state);
    let mut no_time = live("m1", "#1", Phase::Recovered);
    no_time.alert.recovered_at = None;
    bad.push(no_time);
    for a in &bad {
        let refused = store.save_alert(a).await;
        assert!(
            matches!(refused, Err(StoreError::AlertInconsistent)),
            "{a:?}: {refused:?}"
        );
        assert!(store.alert(a.alert.id).await.unwrap().is_none());
    }
    for (key, phase) in [
        ("#1", Phase::Pending),
        ("#2", Phase::Open),
        ("#3", Phase::Recovered),
    ] {
        store.save_alert(&live("m1", key, phase)).await.unwrap();
    }
}

#[tokio::test]
async fn a_page_is_filled_past_the_rows_that_cannot_be_read() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("pages.db");
    let store = Store::open(&db).await.unwrap();
    let mut made = Vec::new();
    for hour in 8..13 {
        let a = alert_at(
            "m1",
            &format!("#{hour}"),
            Phase::Open,
            &format!("2026-12-05T{hour:02}:00:00Z"),
        );
        store.save_alert(&a).await.unwrap();
        made.push(a.alert.id);
    }
    let raw = raw_pool(&db).await;
    // the newest and the third newest cannot be read
    for id in [made[4], made[2]] {
        sqlx::query("UPDATE alerts SET alert_json = 'SECRET' WHERE id = ?")
            .bind(id.to_string())
            .execute(&raw)
            .await
            .unwrap();
    }
    let page = store
        .list_alerts(&AlertsQuery {
            state: None,
            monitor: None,
            monitors: None,
            before: None,
            limit: 2,
        })
        .await
        .unwrap();
    let ids = page.iter().map(|a| a.id).collect::<Vec<_>>();
    assert_eq!(ids, vec![made[3], made[1]]);
    let rest = store
        .list_alerts(&AlertsQuery {
            state: None,
            monitor: None,
            monitors: None,
            before: Some(made[1]),
            limit: 2,
        })
        .await
        .unwrap();
    assert_eq!(rest.iter().map(|a| a.id).collect::<Vec<_>>(), vec![made[0]]);
}
