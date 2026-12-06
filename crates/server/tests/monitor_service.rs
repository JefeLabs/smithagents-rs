//! The monitor service: every monitor in one list, the calls that change
//! them, mutes, and the events, over a real store (the plugin cache and the
//! alerts in a temporary directory), a fake `Sources` and a clock the test
//! sets. Nothing here starts a plugin, a daemon or a real wait.

mod common;
#[path = "common/monitors.rs"]
mod monitors_support;

use std::sync::{Arc, Mutex, PoisonError};

use chrono::{DateTime, TimeDelta, Utc};
use monitors_support::{item, manifest, time, watched, FakeSources, AT};
use serde_json::json;
use smithagents_core::event::EventKind;
use smithagents_core::ids::AlertId;
use smithagents_core::monitor::{
    Alert, AlertLevel, AlertState, Compare, Monitor, MonitorKind, MonitorOrigin, MonitorState,
    MonitorTarget, NewMonitor,
};
use smithagents_plugin_protocol::{Item, Manifest, SyncPage};
use smithagents_server::events::EventBus;
use smithagents_server::monitors::{MonitorError, MonitorService, Sources};
use smithagents_server::plugins::WallClock;
use smithagents_server::store::{
    AlertsQuery, MonitorRow, Phase, Store, StoreError, StoredAlert, StoredMonitor,
};
use sqlx::sqlite::SqliteConnectOptions;
use sqlx::SqlitePool;
use tokio::sync::broadcast;

const PLUGIN: &str = "tracker";
const PLUGIN_MONITOR: &str = "tracker:stale-issues";
const MANIFEST: &str = r#"
id = "tracker"
name = "Tracker"
version = "0.1.0"
contract = 1
host = "in-process"

[[resources]]
kind = "issue"
label = "Issues"
interval_secs = 300
shape = "ticket"

[[resources.fields]]
key = "status"
label = "Status"
type = "enum"
role = "status"
values = [
  { value = "open", label = "Open", tone = "ok", category = "todo" },
  { value = "closed", label = "Closed", tone = "neutral", category = "done" },
]

[[resources.fields]]
key = "summary"
label = "Summary"
type = "text"
filterable = true

[[monitors]]
id = "stale-issues"
label = "Issues waiting"
resource = "issue"
where = { status = ["open"] }
kind = "each"
level = "warn"
"#;

fn tracker() -> Manifest {
    manifest(MANIFEST)
}

/// Everything a test holds: the service, the store beside it, the bus's
/// events read from the first call, the clock and the fake plugin data.
struct Env {
    _dir: tempfile::TempDir,
    store: Store,
    events: broadcast::Receiver<smithagents_core::event::Event>,
    now: Arc<Mutex<DateTime<Utc>>>,
    service: MonitorService,
    fake: Arc<FakeSources>,
    again: Box<dyn Fn(Store) -> MonitorService>,
}

impl Env {
    async fn new() -> Env {
        Env::with(true).await
    }

    /// With the tracker's own monitor declared, or without.
    async fn with(declared: bool) -> Env {
        let made = async {
            let dir = tempfile::tempdir().map_err(|e| StoreError::Corrupt(e.to_string()))?;
            let store = Store::open(&dir.path().join("s.db")).await?;
            Ok::<_, StoreError>((dir, store))
        };
        let (dir, store) = made
            .await
            .unwrap_or_else(|e| panic!("the store did not open: {e}"));
        let now = Arc::new(Mutex::new(time(AT)));
        let reading = now.clone();
        let clock: WallClock =
            Arc::new(move || *reading.lock().unwrap_or_else(PoisonError::into_inner));
        let fake = Arc::new(FakeSources::new(clock.clone()));
        fake.add(watched(PLUGIN, &tracker(), "issue"));
        if declared {
            fake.declare_all(PLUGIN, &tracker());
        }
        let bus = EventBus::new(256);
        let events = bus
            .subscribe(None)
            .unwrap_or_else(|e| panic!("the bus did not subscribe: {e}"))
            .live;
        let sources: Arc<dyn Sources> = fake.clone();
        let service =
            MonitorService::with_clock(store.clone(), bus.clone(), sources.clone(), clock.clone());
        Env {
            _dir: dir,
            store,
            events,
            now,
            service,
            fake,
            again: Box::new(move |store| {
                MonitorService::with_clock(store, bus.clone(), sources.clone(), clock.clone())
            }),
        }
    }

    /// A second service over the same store, bus, plugin data and clock, as
    /// a daemon that starts again has: its count of watched monitors is 0.
    fn fresh_service(&self) -> MonitorService {
        (self.again)(self.store.clone())
    }

    fn at(&self, text: &str) {
        *self.now.lock().unwrap_or_else(PoisonError::into_inner) = time(text);
    }

    fn now(&self) -> DateTime<Utc> {
        *self.now.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The events published since the last call, in order.
    fn drain(&mut self) -> Vec<EventKind> {
        let mut seen = Vec::new();
        while let Ok(event) = self.events.try_recv() {
            seen.push(event.kind);
        }
        seen
    }

    /// The names of the events published since the last call.
    fn names(&mut self) -> Vec<&'static str> {
        self.drain().iter().map(EventKind::type_name).collect()
    }

    /// Stores `upserts` and removes `deletes` as the plugin's one page.
    async fn put(&self, upserts: Vec<Item>, deletes: &[&str]) {
        let page =
            SyncPage::new(upserts).with_deletes(deletes.iter().map(|s| (*s).into()).collect());
        self.store
            .apply_page(
                PLUGIN,
                "issue",
                "run",
                &page,
                time(AT),
                None,
                false,
                &tracker(),
            )
            .await
            .unwrap_or_else(|e| panic!("a page did not apply: {e}"));
    }

    async fn create(&self, spec: NewMonitor) -> Monitor {
        self.service
            .create(spec)
            .await
            .unwrap_or_else(|e| panic!("the monitor was not created: {e}"))
    }

    async fn list(&self, plugin: Option<&str>) -> Vec<Monitor> {
        self.service
            .list(plugin)
            .await
            .unwrap_or_else(|e| panic!("the monitors were not listed: {e}"))
    }

    async fn get(&self, id: &str) -> Monitor {
        self.service
            .get(id)
            .await
            .unwrap_or_else(|e| panic!("the monitor {id} was not read: {e}"))
    }

    async fn evaluate(&self, id: &str) {
        self.service
            .evaluate_one(id)
            .await
            .unwrap_or_else(|e| panic!("the monitor {id} was not evaluated: {e}"));
    }

    async fn alerts(&self, state: Option<AlertState>, monitor: Option<&str>) -> Vec<Alert> {
        let q = AlertsQuery {
            state,
            monitor,
            monitors: None,
            before: None,
            limit: 100,
        };
        self.service
            .alerts(&q)
            .await
            .unwrap_or_else(|e| panic!("the alerts were not listed: {e}"))
    }
}

fn issue(id: &str, status: &str) -> Item {
    item(
        id,
        json!({ "status": status }),
        Some("2026-12-01T00:00:00Z"),
    )
}

fn target() -> MonitorTarget {
    MonitorTarget::Resource {
        plugin_id: PLUGIN.into(),
        resource: "issue".into(),
    }
}

/// An `each` monitor of level `warn` over the open issues.
fn each_spec() -> NewMonitor {
    NewMonitor {
        label: "Open issues".into(),
        target: target(),
        filter: json!({"status": ["open"]}),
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

/// A `count` monitor: `warn` at 1 open issue, `alert` at 3.
fn count_spec() -> NewMonitor {
    NewMonitor {
        kind: MonitorKind::Count,
        level: None,
        warn_at: Some(1),
        alert_at: Some(3),
        compare: Some(Compare::AtLeast),
        ..each_spec()
    }
}

/// The refusal of `spec`: its code and its sentence.
async fn refused(env: &Env, spec: NewMonitor) -> (&'static str, String) {
    match env.service.create(spec).await {
        Err(e) => (e.code(), e.message()),
        Ok(_) => panic!("the monitor was created, and should have been refused"),
    }
}

fn kinds(events: &[EventKind]) -> Vec<&'static str> {
    events.iter().map(EventKind::type_name).collect()
}

#[tokio::test]
async fn creating_a_monitor_checks_it_stores_it_evaluates_it_and_publishes_it() {
    let mut env = Env::with(false).await;
    env.put(
        vec![
            issue("a1", "open"),
            issue("a2", "open"),
            issue("a3", "closed"),
        ],
        &[],
    )
    .await;

    let made = env.create(each_spec()).await;
    assert!(made.enabled);
    assert_eq!(made.origin, MonitorOrigin::User);
    assert_eq!(made.state, MonitorState::Warn);
    assert_eq!(made.open_alerts, 2);
    assert_eq!(made.evaluated_at, Some(env.now()));
    assert_eq!(env.get(&made.id).await, made);
    assert_eq!(
        env.names(),
        ["alert_raised", "alert_raised", "monitor_updated"]
    );
    let raised = env.alerts(Some(AlertState::Open), Some(&made.id)).await;
    assert_eq!(raised.len(), 2);
    assert!(raised.iter().all(|a| a.notified_at == Some(env.now())));

    // Each refusal is its own request, answers the first rule broken and
    // changes nothing.
    for (spec, code, message) in refusal_cases() {
        assert_eq!(refused(&env, spec).await, (code, message.to_owned()));
    }
    // A filter of the wrong kind names its field, never the value it was given.
    let (code, message) = refused(
        &env,
        NewMonitor {
            filter: json!({"status": 7}),
            ..each_spec()
        },
    )
    .await;
    assert_eq!(code, "invalid_monitor");
    assert!(
        message.starts_with("the filter is not valid: "),
        "{message}"
    );

    assert!(env.drain().is_empty());
    assert_eq!(env.list(None).await.len(), 1);
}

/// The monitors a person may not make, each with the code and the sentence
/// of its refusal.
fn refusal_cases() -> Vec<(NewMonitor, &'static str, &'static str)> {
    let long = "x".repeat(129);
    vec![
        (
            NewMonitor {
                label: long,
                ..each_spec()
            },
            "invalid_monitor",
            "the label must be 1 to 128 characters with no hidden characters",
        ),
        (
            NewMonitor {
                target: MonitorTarget::Resource {
                    plugin_id: PLUGIN.into(),
                    resource: "nope".into(),
                },
                ..each_spec()
            },
            "invalid_monitor",
            "the monitor names a resource that no plugin declares",
        ),
        (
            NewMonitor {
                target: MonitorTarget::Shape {
                    shape: "nope".into(),
                },
                ..each_spec()
            },
            "invalid_monitor",
            "the monitor names a shape this daemon does not know",
        ),
        (
            NewMonitor {
                target: MonitorTarget::Shape {
                    shape: "ticket".into(),
                },
                filter: json!({"nonsense": ["x"]}),
                ..each_spec()
            },
            "invalid_monitor",
            "a filter on a shape names roles: one key is not a role",
        ),
        (
            NewMonitor {
                level: None,
                ..each_spec()
            },
            "invalid_monitor",
            "an each monitor needs a level, warn or alert",
        ),
        (
            NewMonitor {
                message: Some("{nothing} is open".into()),
                ..each_spec()
            },
            "invalid_monitor",
            "a message names a key the resource does not declare",
        ),
        (
            NewMonitor {
                hold_secs: Some(90),
                ..each_spec()
            },
            "invalid_monitor",
            "for is a span: 1 to 9999 followed by m, h, d or w",
        ),
        (
            NewMonitor {
                renotify_secs: Some(0),
                ..each_spec()
            },
            "invalid_monitor",
            "renotify is a span: 1 to 9999 followed by m, h, d or w",
        ),
    ]
}

#[tokio::test]
async fn an_update_is_checked_evaluated_again_and_published_once() {
    let mut env = Env::with(false).await;
    env.put(vec![issue("a1", "open"), issue("a2", "closed")], &[])
        .await;
    let made = env.create(each_spec()).await;
    assert_eq!(made.open_alerts, 1);
    env.drain();

    // The monitor now watches the closed issues: the alert of a1 recovers
    // and a2 opens one, announced, with one update of the monitor.
    let changed = NewMonitor {
        label: "Closed issues".into(),
        filter: json!({"status": ["closed"]}),
        ..each_spec()
    };
    let updated = env
        .service
        .update(&made.id, changed)
        .await
        .unwrap_or_else(|e| panic!("the monitor was not updated: {e}"));
    assert_eq!(updated.id, made.id);
    assert_eq!(updated.label, "Closed issues");
    assert_eq!(updated.open_alerts, 1);
    assert_eq!(env.get(&made.id).await, updated);
    let mut names = env.names();
    assert_eq!(names.pop(), Some("monitor_updated"));
    names.sort_unstable();
    assert_eq!(names, ["alert_raised", "alert_recovered"]);

    // A monitor that breaks a rule is refused and the stored one stays.
    let broken = NewMonitor {
        level: None,
        ..each_spec()
    };
    assert!(matches!(
        env.service.update(&made.id, broken).await,
        Err(MonitorError::Invalid(_))
    ));
    assert!(matches!(
        env.service.update("no-such-monitor", each_spec()).await,
        Err(MonitorError::NotFound)
    ));
    assert_eq!(env.get(&made.id).await, updated);
    assert!(env.drain().is_empty());
}

#[tokio::test]
async fn a_person_may_have_at_most_200_monitors() {
    let env = Env::with(false).await;
    for n in 0..200 {
        let stored = StoredMonitor {
            id: format!("00000000-0000-4000-8000-{n:012}"),
            spec: each_spec(),
            created_at: env.now(),
            updated_at: env.now(),
        };
        env.store
            .insert_user_monitor(&stored)
            .await
            .unwrap_or_else(|e| panic!("a monitor was not stored: {e}"));
    }
    let (code, message) = refused(&env, each_spec()).await;
    assert_eq!(code, "monitor_limit");
    assert_eq!(message, "this daemon already has 200 monitors");
    assert_eq!(env.list(None).await.len(), 200);
}

#[tokio::test]
async fn a_muted_monitor_is_evaluated_and_shows_its_state_but_publishes_no_alert_events() {
    let mut env = Env::with(false).await;
    let made = env.create(each_spec()).await;
    env.drain();

    let muted = env
        .service
        .mute(&made.id, None)
        .await
        .unwrap_or_else(|e| panic!("the mute failed: {e}"));
    assert!(muted.muted);
    assert_eq!(muted.muted_until, None);
    assert_eq!(env.names(), ["monitor_updated"]);

    env.put(vec![issue("a1", "open")], &[]).await;
    env.evaluate(&made.id).await;
    let shown = env.get(&made.id).await;
    assert_eq!(shown.state, MonitorState::Warn);
    assert_eq!(shown.open_alerts, 1);
    assert_eq!(env.names(), ["monitor_updated"]);
    let listed = env.alerts(Some(AlertState::Open), None).await;
    assert_eq!(listed.len(), 1);
    assert!(listed[0].muted);
    assert_eq!(listed[0].notified_at, None);

    env.put(vec![issue("a1", "closed")], &[]).await;
    env.evaluate(&made.id).await;
    assert_eq!(env.names(), ["monitor_updated"]);
    let recovered = env.alerts(Some(AlertState::Recovered), None).await;
    assert_eq!(recovered.len(), 1);
    assert_eq!(env.get(&made.id).await.state, MonitorState::Ok);
}

#[tokio::test]
async fn an_unmute_announces_nothing() {
    let mut env = Env::with(false).await;
    let made = env.create(each_spec()).await;
    env.service
        .mute(&made.id, None)
        .await
        .unwrap_or_else(|e| panic!("the mute failed: {e}"));
    env.put(vec![issue("a1", "open"), issue("a2", "open")], &[])
        .await;
    env.evaluate(&made.id).await;
    env.drain();

    let unmuted = env
        .service
        .unmute(&made.id)
        .await
        .unwrap_or_else(|e| panic!("the unmute failed: {e}"));
    assert!(!unmuted.muted);
    assert_eq!(env.names(), ["monitor_updated"]);
    let open = env.alerts(Some(AlertState::Open), None).await;
    assert_eq!(open.len(), 2);
    assert!(open.iter().all(|a| !a.muted && a.notified_at.is_none()));
}

#[tokio::test]
async fn an_alerts_own_mute_works_alone() {
    let mut env = Env::with(false).await;
    let made = env.create(each_spec()).await;
    env.put(vec![issue("a1", "open"), issue("a2", "open")], &[])
        .await;
    env.evaluate(&made.id).await;
    assert_eq!(
        env.names(),
        [
            "monitor_updated",
            "alert_raised",
            "alert_raised",
            "monitor_updated"
        ]
    );
    let open = env.alerts(Some(AlertState::Open), None).await;
    assert!(open.iter().all(|a| a.notified_at.is_some()));

    // One alert muted by itself: only the other's recovery is announced.
    let mine = open[0].id;
    let alert = env
        .service
        .mute_alert(mine, None)
        .await
        .unwrap_or_else(|e| panic!("the alert's mute failed: {e}"));
    assert!(alert.muted);
    assert_eq!(env.names(), ["monitor_updated"]);
    env.put(vec![issue("a1", "closed"), issue("a2", "closed")], &[])
        .await;
    env.evaluate(&made.id).await;
    let events = env.drain();
    assert_eq!(kinds(&events), ["alert_recovered", "monitor_updated"]);
    let EventKind::AlertRecovered(spoken) = &events[0] else {
        panic!("the first event is an alert's recovery");
    };
    assert_ne!(spoken.id, mine);

    let back = env
        .service
        .unmute_alert(mine)
        .await
        .unwrap_or_else(|e| panic!("the alert's unmute failed: {e}"));
    assert!(!back.muted);
    assert_eq!(env.names(), ["monitor_updated"]);
}

#[tokio::test]
async fn an_alert_opened_in_silence_recovers_in_silence() {
    let mut env = Env::with(false).await;
    let made = env.create(each_spec()).await;
    env.service
        .mute(&made.id, None)
        .await
        .unwrap_or_else(|e| panic!("the mute failed: {e}"));
    env.put(vec![issue("a1", "open")], &[]).await;
    env.evaluate(&made.id).await;
    env.service
        .unmute(&made.id)
        .await
        .unwrap_or_else(|e| panic!("the unmute failed: {e}"));
    env.drain();

    // Nobody was told of it, so nobody is told it is over.
    env.put(vec![issue("a1", "closed")], &[]).await;
    env.evaluate(&made.id).await;
    assert_eq!(env.names(), ["monitor_updated"]);
    assert_eq!(env.alerts(Some(AlertState::Recovered), None).await.len(), 1);
}

#[tokio::test]
async fn an_alert_opened_in_silence_that_escalates_is_announced_and_then_recovers_loudly() {
    let mut env = Env::with(false).await;
    let made = env.create(count_spec()).await;
    env.service
        .mute(&made.id, None)
        .await
        .unwrap_or_else(|e| panic!("the mute failed: {e}"));
    env.put(vec![issue("a1", "open")], &[]).await;
    env.evaluate(&made.id).await;
    env.service
        .unmute(&made.id)
        .await
        .unwrap_or_else(|e| panic!("the unmute failed: {e}"));
    env.drain();

    env.put(vec![issue("a2", "open"), issue("a3", "open")], &[])
        .await;
    env.evaluate(&made.id).await;
    assert_eq!(env.names(), ["alert_raised", "monitor_updated"]);
    let open = env.alerts(Some(AlertState::Open), None).await;
    assert_eq!(open[0].notified_at, Some(env.now()));

    env.put(
        vec![
            issue("a1", "closed"),
            issue("a2", "closed"),
            issue("a3", "closed"),
        ],
        &[],
    )
    .await;
    env.evaluate(&made.id).await;
    assert_eq!(env.names(), ["alert_recovered", "monitor_updated"]);
}

#[tokio::test]
async fn an_evaluation_counts_the_watched_monitors_of_a_service_that_just_started() {
    let env = Env::with(false).await;
    env.create(each_spec()).await;
    let fresh = env.fresh_service();
    assert_eq!(fresh.watching(), 0);
    let id = env.list(None).await[0].id.clone();
    fresh
        .evaluate_one(&id)
        .await
        .unwrap_or_else(|e| panic!("the monitor was not evaluated: {e}"));
    assert_eq!(fresh.watching(), 1);
}

#[tokio::test]
async fn a_read_never_stores_the_watching_count() {
    let env = Env::with(false).await;
    env.create(each_spec()).await;
    let fresh = env.fresh_service();
    fresh
        .list(None)
        .await
        .unwrap_or_else(|e| panic!("the monitors were not listed: {e}"));
    assert_eq!(fresh.watching(), 0);
}

#[tokio::test]
async fn a_plugins_monitor_starts_disabled_and_cannot_be_changed_or_deleted() {
    let mut env = Env::new().await;
    env.put(vec![issue("a1", "open")], &[]).await;

    let listed = env.list(None).await;
    assert_eq!(listed.len(), 1);
    let plugins = &listed[0];
    assert_eq!(plugins.id, PLUGIN_MONITOR);
    assert_eq!(
        plugins.origin,
        MonitorOrigin::Plugin {
            plugin_id: PLUGIN.into()
        }
    );
    assert!(!plugins.enabled);
    assert_eq!(plugins.state, MonitorState::Ok);
    assert_eq!(plugins.evaluated_at, None);
    assert_eq!(env.service.watching(), 0);
    assert!(env.list(Some("other")).await.is_empty());
    assert_eq!(env.list(Some(PLUGIN)).await.len(), 1);

    assert!(matches!(
        env.service.update(PLUGIN_MONITOR, each_spec()).await,
        Err(MonitorError::NotEditable)
    ));
    assert!(matches!(
        env.service.delete(PLUGIN_MONITOR).await,
        Err(MonitorError::NotEditable)
    ));
    assert!(matches!(
        env.service.get("tracker:nothing").await,
        Err(MonitorError::NotFound)
    ));
    assert_eq!(
        MonitorError::NotEditable.message(),
        "a monitor a plugin ships cannot be changed or deleted: turn it on or off, or mute it"
    );
    assert!(env.drain().is_empty());

    // Turning it on evaluates it.
    let on = env
        .service
        .set_enabled(PLUGIN_MONITOR, true)
        .await
        .unwrap_or_else(|e| panic!("the monitor was not turned on: {e}"));
    assert!(on.enabled);
    assert_eq!(on.state, MonitorState::Warn);
    assert_eq!(on.open_alerts, 1);
    assert_eq!(env.service.watching(), 1);
    assert_eq!(
        env.names(),
        ["alert_raised", "monitor_updated"],
        "one alert opened, one update for the monitor"
    );

    // Turning it off recovers its alerts without announcing them, and keeps
    // them as history.
    let off = env
        .service
        .set_enabled(PLUGIN_MONITOR, false)
        .await
        .unwrap_or_else(|e| panic!("the monitor was not turned off: {e}"));
    assert!(!off.enabled);
    assert_eq!(off.state, MonitorState::Ok);
    assert_eq!(off.open_alerts, 0);
    assert_eq!(env.service.watching(), 0);
    assert_eq!(env.names(), ["monitor_updated"]);
    assert!(env.alerts(Some(AlertState::Open), None).await.is_empty());
    assert_eq!(env.alerts(Some(AlertState::Recovered), None).await.len(), 1);

    // A mute is accepted for any monitor.
    let muted = env
        .service
        .mute(PLUGIN_MONITOR, None)
        .await
        .unwrap_or_else(|e| panic!("the mute failed: {e}"));
    assert!(muted.muted && !muted.enabled);
}

#[tokio::test]
async fn deleting_a_monitor_removes_its_alerts() {
    let mut env = Env::with(false).await;
    env.put(vec![issue("a1", "open"), issue("a2", "open")], &[])
        .await;
    let made = env.create(each_spec()).await;
    let other = env.create(count_spec()).await;
    assert_eq!(env.service.watching(), 2);
    env.drain();

    env.service
        .delete(&made.id)
        .await
        .unwrap_or_else(|e| panic!("the monitor was not deleted: {e}"));
    assert_eq!(env.service.watching(), 1);
    let events = env.drain();
    assert_eq!(kinds(&events), ["monitor_updated"]);
    let EventKind::MonitorUpdated(gone) = &events[0] else {
        panic!("the event is a monitor's update");
    };
    assert_eq!(gone.id, made.id);
    assert!(!gone.enabled);
    assert_eq!(gone.open_alerts, 0);
    assert_eq!(gone.state, MonitorState::Ok);

    assert!(matches!(
        env.service.get(&made.id).await,
        Err(MonitorError::NotFound)
    ));
    assert!(matches!(
        env.service.delete(&made.id).await,
        Err(MonitorError::NotFound)
    ));
    assert!(env.alerts(None, Some(&made.id)).await.is_empty());
    assert_eq!(env.alerts(Some(AlertState::Open), None).await.len(), 1);
    assert_eq!(env.get(&other.id).await.open_alerts, 1);
}

#[tokio::test]
async fn a_level_that_rises_announces_again_and_one_that_falls_does_not() {
    let mut env = Env::with(false).await;
    env.put(vec![issue("a1", "open")], &[]).await;
    let made = env.create(count_spec()).await;
    assert_eq!(made.state, MonitorState::Warn);
    assert_eq!(env.names(), ["alert_raised", "monitor_updated"]);

    env.put(vec![issue("a2", "open"), issue("a3", "open")], &[])
        .await;
    env.evaluate(&made.id).await;
    assert_eq!(env.get(&made.id).await.state, MonitorState::Alert);
    let events = env.drain();
    assert_eq!(kinds(&events), ["alert_raised", "monitor_updated"]);
    let EventKind::AlertRaised(raised) = &events[0] else {
        panic!("the first event is an alert's");
    };
    assert_eq!(raised.level, AlertLevel::Alert);

    env.put(vec![issue("a2", "closed"), issue("a3", "closed")], &[])
        .await;
    env.evaluate(&made.id).await;
    assert_eq!(env.get(&made.id).await.state, MonitorState::Warn);
    assert_eq!(env.names(), ["monitor_updated"]);
}

#[tokio::test]
async fn a_muted_monitor_that_escalates_raises_nothing_and_notifies_nobody() {
    let mut env = Env::with(false).await;
    let made = env.create(count_spec()).await;
    env.service
        .mute(&made.id, None)
        .await
        .unwrap_or_else(|e| panic!("the mute failed: {e}"));
    env.put(vec![issue("a1", "open")], &[]).await;
    env.evaluate(&made.id).await;
    env.put(vec![issue("a2", "open"), issue("a3", "open")], &[])
        .await;
    env.evaluate(&made.id).await;
    assert_eq!(env.get(&made.id).await.state, MonitorState::Alert);
    // The create, the mute and the two evaluations: nothing but updates.
    assert_eq!(
        env.names(),
        [
            "monitor_updated",
            "monitor_updated",
            "monitor_updated",
            "monitor_updated"
        ]
    );
    let open = env.alerts(Some(AlertState::Open), None).await;
    assert_eq!(open.len(), 1);
    assert_eq!(open[0].level, AlertLevel::Alert);
    assert_eq!(open[0].notified_at, None);
}

#[tokio::test]
async fn neither_a_list_nor_a_get_stores_the_watching_count() {
    let env = Env::with(false).await;
    let made = env.create(each_spec()).await;
    // A fresh service over the stored, enabled monitor: its count is 0
    // until an evaluation or a change counts, and a read leaves it so.
    let fresh = env.fresh_service();
    assert_eq!(fresh.watching(), 0);
    fresh
        .list(None)
        .await
        .unwrap_or_else(|e| panic!("the monitors were not listed: {e}"));
    fresh
        .get(&made.id)
        .await
        .unwrap_or_else(|e| panic!("the monitor was not read: {e}"));
    assert_eq!(fresh.watching(), 0);
}

#[tokio::test]
async fn an_evaluation_that_changes_nothing_moves_evaluated_at_and_publishes_nothing() {
    let mut env = Env::with(false).await;
    env.put(vec![issue("a1", "open")], &[]).await;
    let made = env.create(each_spec()).await;
    env.drain();

    env.at("2026-12-05T08:05:00Z");
    env.evaluate(&made.id).await;
    let again = env.get(&made.id).await;
    assert_eq!(again.evaluated_at, Some(time("2026-12-05T08:05:00Z")));
    assert_eq!(again.state, MonitorState::Warn);
    assert!(env.drain().is_empty());
}

#[tokio::test]
async fn alerts_are_listed_by_state_monitor_and_before() {
    let env = Env::with(false).await;
    env.put(vec![issue("a1", "open"), issue("a2", "open")], &[])
        .await;
    let made = env.create(each_spec()).await;
    let counted = env.create(count_spec()).await;
    env.put(vec![issue("a1", "closed")], &[]).await;
    env.evaluate(&made.id).await;

    assert_eq!(env.alerts(None, None).await.len(), 3);
    assert_eq!(env.alerts(Some(AlertState::Open), None).await.len(), 2);
    assert_eq!(env.alerts(Some(AlertState::Recovered), None).await.len(), 1);
    assert_eq!(env.alerts(None, Some(&made.id)).await.len(), 2);
    assert_eq!(env.alerts(None, Some(&counted.id)).await.len(), 1);

    let all = env.alerts(None, None).await;
    let q = AlertsQuery {
        state: None,
        monitor: None,
        monitors: None,
        before: Some(all[1].id),
        limit: 100,
    };
    let older = env
        .service
        .alerts(&q)
        .await
        .unwrap_or_else(|e| panic!("the alerts were not listed: {e}"));
    assert_eq!(older.len(), all.len() - 2);
    assert!(matches!(
        env.service.mute_alert(AlertId::new(), None).await,
        Err(MonitorError::AlertNotFound)
    ));
    assert_eq!(MonitorError::AlertNotFound.code(), "alert_not_found");
}

#[tokio::test]
async fn a_mute_ends_at_a_time_in_the_future_and_a_past_one_reads_as_not_muted() {
    let mut env = Env::with(false).await;
    env.put(vec![issue("a1", "open")], &[]).await;
    let made = env.create(each_spec()).await;
    let alert = env.alerts(None, None).await[0].id;
    env.drain();

    let past = env.now() - TimeDelta::minutes(1);
    assert!(matches!(
        env.service.mute(&made.id, Some(past)).await,
        Err(MonitorError::InvalidMute)
    ));
    assert!(matches!(
        env.service.mute(&made.id, Some(env.now())).await,
        Err(MonitorError::InvalidMute)
    ));
    assert!(matches!(
        env.service.mute_alert(alert, Some(past)).await,
        Err(MonitorError::InvalidMute)
    ));
    assert_eq!(MonitorError::InvalidMute.code(), "invalid_mute");
    assert_eq!(
        MonitorError::InvalidMute.message(),
        "a mute ends at a time in the future"
    );
    assert!(env.drain().is_empty());

    let until = env.now() + TimeDelta::minutes(10);
    let muted = env
        .service
        .mute(&made.id, Some(until))
        .await
        .unwrap_or_else(|e| panic!("the mute failed: {e}"));
    assert!(muted.muted);
    assert_eq!(muted.muted_until, Some(until));
    let held = env
        .service
        .mute_alert(alert, Some(until))
        .await
        .unwrap_or_else(|e| panic!("the alert's mute failed: {e}"));
    assert!(held.muted);

    // The time passes: both read as not muted, with nothing written.
    env.at("2026-12-05T08:11:00Z");
    let shown = env.get(&made.id).await;
    assert!(!shown.muted);
    assert_eq!(shown.muted_until, None);
    let alerts = env.alerts(None, None).await;
    assert!(!alerts[0].muted);
    assert_eq!(alerts[0].muted_until, None);
}

#[tokio::test]
async fn watching_counts_the_monitors_that_are_enabled_and_known() {
    let env = Env::new().await;
    assert_eq!(env.service.watching(), 0);
    let made = env.create(each_spec()).await;
    assert_eq!(env.service.watching(), 1);
    env.service
        .set_enabled(PLUGIN_MONITOR, true)
        .await
        .unwrap_or_else(|e| panic!("the monitor was not turned on: {e}"));
    assert_eq!(env.service.watching(), 2);
    env.service
        .set_enabled(&made.id, false)
        .await
        .unwrap_or_else(|e| panic!("the monitor was not turned off: {e}"));
    assert_eq!(env.service.watching(), 1);
    env.service
        .delete(&made.id)
        .await
        .unwrap_or_else(|e| panic!("the monitor was not deleted: {e}"));
    assert_eq!(env.service.watching(), 1);

    // An enabled row for a monitor nothing declares and nobody made is not
    // watched: nothing could evaluate it, and nobody could turn it off.
    let orphan = MonitorRow {
        id: "gone:old-monitor".into(),
        enabled: true,
        enabled_at: Some(env.now()),
        muted: false,
        muted_until: None,
        state: MonitorState::Ok,
        state_since: None,
        stale: false,
        notes: Vec::new(),
        evaluated_at: None,
        seen_at: env.now(),
    };
    env.store
        .save_monitor_row(&orphan)
        .await
        .unwrap_or_else(|e| panic!("the row was not saved: {e}"));
    let listed = env.list(None).await;
    assert!(listed.iter().all(|m| m.id != "gone:old-monitor"));
    assert_eq!(env.service.watching(), 1);
}

#[tokio::test]
async fn a_persons_filter_over_4096_bytes_or_with_a_hidden_character_is_refused() {
    let env = Env::with(false).await;
    let long: Vec<String> = (0..45)
        .map(|n| format!("{n:02}{}", "a".repeat(98)))
        .collect();
    let (code, message) = refused(
        &env,
        NewMonitor {
            filter: json!({ "status": long }),
            ..each_spec()
        },
    )
    .await;
    assert_eq!(code, "invalid_monitor");
    assert_eq!(message, "the filter is longer than 4096 bytes");

    let (code, message) = refused(
        &env,
        NewMonitor {
            filter: json!({"status": ["open\u{200b}"]}),
            ..each_spec()
        },
    )
    .await;
    assert_eq!(code, "invalid_monitor");
    assert_eq!(
        message,
        "the filter holds a text that is blank or has a hidden character"
    );
}

#[tokio::test]
async fn debug_and_log_hold_ids_and_counts_only() {
    let logs = common::logs::logs();
    let mut env = Env::with(false).await;
    let secret = |text: &str| format!("SECRET {text}");
    // Every text of a record, a label, a message and a filter value holds
    // SECRET, the filter's own value included.
    let record = |id: &str, status: &str| {
        item(
            id,
            json!({"status": status, "summary": "SECRET summary"}),
            Some("2026-12-01T00:00:00Z"),
        )
    };
    env.put(
        vec![record("SECRET-a1", "open"), record("SECRET-a2", "open")],
        &[],
    )
    .await;
    let spec = NewMonitor {
        label: secret("label"),
        filter: json!({"status": ["open"], "summary": {"contains": "SECRET"}}),
        message: Some("SECRET {title} {id} {summary}".into()),
        ..each_spec()
    };
    let made = env.create(spec.clone()).await;
    let counted = env
        .create(NewMonitor {
            label: secret("counted"),
            filter: json!({"status": ["open"], "summary": {"contains": "SECRET"}}),
            message: Some("SECRET {count}".into()),
            ..count_spec()
        })
        .await;
    let rejected = env
        .service
        .create(NewMonitor {
            label: secret("rejected"),
            message: Some("SECRET {absent}".into()),
            ..each_spec()
        })
        .await;
    let Err(rejected) = rejected else {
        panic!("a monitor with an unknown placeholder was created");
    };
    let unfit = env
        .service
        .create(NewMonitor {
            filter: json!({"summary": {"SECRET": "SECRET"}}),
            ..each_spec()
        })
        .await;
    let Err(unfit) = unfit else {
        panic!("a monitor with a filter that does not fit was created");
    };
    env.service
        .mute(&made.id, None)
        .await
        .unwrap_or_else(|e| panic!("the mute failed: {e}"));
    env.put(vec![record("SECRET-a1", "closed")], &[]).await;
    env.evaluate(&made.id).await;
    let alerts = env.alerts(None, None).await;
    let events = env.drain();
    let list = env.list(None).await;

    let mut shown = vec![
        format!("{spec:?}"),
        format!("{rejected:?} {rejected}"),
        format!("{unfit:?} {unfit}"),
    ];
    shown.push(format!("{made:?} {counted:?} {list:?}"));
    shown.push(format!("{alerts:?}"));
    shown.push(format!("{events:?}"));
    for text in &shown {
        assert!(!text.contains("SECRET"), "{text}");
    }
    assert!(!alerts.is_empty() && !events.is_empty());
    assert!(!logs.lines_with(&["alert opened"]).is_empty());
    assert!(!logs.lines_with(&["monitor created"]).is_empty());
    assert_eq!(logs.lines_with(&["SECRET"]), Vec::<String>::new());
}

#[tokio::test]
async fn an_alert_the_service_did_not_make_is_listed_with_its_monitors_mute() {
    // A stored alert the service did not make (as a restart leaves one) is
    // listed with the monitor's mute.
    let env = Env::with(false).await;
    let made = env.create(each_spec()).await;
    let stored = StoredAlert {
        alert: Alert {
            id: AlertId::new(),
            monitor_id: made.id.clone(),
            level: AlertLevel::Warn,
            state: AlertState::Open,
            record: None,
            message: "left over".into(),
            opened_at: env.now(),
            recovered_at: None,
            muted: false,
            muted_until: None,
            notified_at: None,
        },
        key: "tracker\0issue\0z9".into(),
        phase: Phase::Open,
        since: env.now(),
    };
    env.store
        .save_alert(&stored)
        .await
        .unwrap_or_else(|e| panic!("the alert was not saved: {e}"));
    env.service
        .mute(&made.id, None)
        .await
        .unwrap_or_else(|e| panic!("the mute failed: {e}"));
    let listed = env.alerts(Some(AlertState::Open), Some(&made.id)).await;
    assert_eq!(listed.len(), 1);
    assert!(listed[0].muted);
    assert_eq!(env.get(&made.id).await.open_alerts, 1);
}

impl Env {
    /// Stores an open alert of `monitor`, as a daemon that ran earlier left it.
    async fn leave_open(&self, monitor: &str, key: &str) {
        let stored = StoredAlert {
            alert: Alert {
                id: AlertId::new(),
                monitor_id: monitor.to_owned(),
                level: AlertLevel::Warn,
                state: AlertState::Open,
                record: None,
                message: "left over".into(),
                opened_at: self.now(),
                recovered_at: None,
                muted: false,
                muted_until: None,
                notified_at: None,
            },
            key: key.to_owned(),
            phase: Phase::Open,
            since: self.now(),
        };
        self.store
            .save_alert(&stored)
            .await
            .unwrap_or_else(|e| panic!("the alert was not saved: {e}"));
    }
}

#[tokio::test]
async fn a_hidden_monitors_alerts_are_not_listed_unless_asked_for_by_name() {
    // The tracker's monitor is not declared (its plugin did not load), so
    // `list` does not show it; its stored alert stays in the store.
    let env = Env::with(false).await;
    let shown = env.create(each_spec()).await;
    env.leave_open(&shown.id, "tracker\0issue\0a1").await;
    env.leave_open(PLUGIN_MONITOR, "tracker\0issue\0z9").await;

    let listed = env.alerts(Some(AlertState::Open), None).await;
    assert_eq!(listed.len(), 1, "only the shown monitor's alert is listed");
    assert_eq!(listed[0].monitor_id, shown.id);
    let asked = env
        .alerts(Some(AlertState::Open), Some(PLUGIN_MONITOR))
        .await;
    assert_eq!(asked.len(), 1, "asked for by name, it is listed");

    // Its plugin loads again: the alert is listed again.
    env.fake.declare_all(PLUGIN, &tracker());
    assert_eq!(env.alerts(Some(AlertState::Open), None).await.len(), 2);
}

#[tokio::test]
async fn an_evaluation_that_fails_part_way_still_announces_what_it_saved() {
    // The store refuses the fourth alert (a trigger made by the test): the
    // three saved before it are open and raised, no other alert is raised,
    // the evaluation's own error comes back, and the monitor is not
    // announced as updated.
    let mut env = Env::with(false).await;
    let made = env.create(each_spec()).await;
    let ids = ["a1", "a2", "a3", "a4", "a5"];
    env.put(ids.iter().map(|id| issue(id, "open")).collect(), &[])
        .await;
    env.drain();
    let raw = SqlitePool::connect_with(
        SqliteConnectOptions::new().filename(env._dir.path().join("s.db")),
    )
    .await
    .unwrap_or_else(|e| panic!("a raw connection did not open: {e}"));
    sqlx::query(
        "CREATE TRIGGER refuse_the_fourth BEFORE INSERT ON alerts \
         WHEN (SELECT count(*) FROM alerts) >= 3 \
         AND NOT EXISTS (SELECT 1 FROM alerts WHERE id = NEW.id) \
         BEGIN SELECT RAISE(ABORT, 'refused'); END",
    )
    .execute(&raw)
    .await
    .unwrap_or_else(|e| panic!("the trigger was not made: {e}"));

    let failed = env.service.evaluate_one(&made.id).await;

    assert!(matches!(failed, Err(MonitorError::Store(_))), "{failed:?}");
    let events = env.drain();
    let mut raised: Vec<String> = events
        .iter()
        .filter_map(|e| match e {
            EventKind::AlertRaised(a) => Some(a.id.to_string()),
            _ => None,
        })
        .collect();
    raised.sort();
    let stored = env
        .store
        .open_alerts()
        .await
        .unwrap_or_else(|e| panic!("the alerts were not read: {e}"));
    let mut notified: Vec<String> = stored
        .iter()
        .filter(|s| s.alert.notified_at.is_some())
        .map(|s| s.alert.id.to_string())
        .collect();
    notified.sort();
    assert_eq!(
        stored.len(),
        3,
        "three alerts were saved before the refusal"
    );
    assert_eq!(raised, notified, "stored open and notified equals raised");
    // Which three were saved is not fixed; that all three were raised is.
    assert_eq!(
        raised.len(),
        3,
        "each alert saved before the refusal was raised"
    );
    assert!(
        !events
            .iter()
            .any(|e| matches!(e, EventKind::MonitorUpdated(_))),
        "a failed evaluation does not announce the monitor"
    );
}

#[tokio::test]
async fn no_shown_monitor_lists_no_alert() {
    // An empty set of shown monitors is not "no filter": it lists nothing,
    // where the hidden monitor's alert would otherwise come back.
    let env = Env::with(false).await;
    env.leave_open(PLUGIN_MONITOR, "tracker\0issue\0z9").await;

    assert!(env.list(None).await.is_empty());
    assert!(env.alerts(None, None).await.is_empty());
    assert_eq!(env.alerts(None, Some(PLUGIN_MONITOR)).await.len(), 1);
}
