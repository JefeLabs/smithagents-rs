//! The monitors' engine: what wakes an evaluation (a sync's event, the
//! minute, a lagged bus, the start), over an in-memory store, a fake
//! `Sources` and a paused clock. Nothing here starts a plugin, a daemon or
//! a real wait.
//!
//! The store is opened first, then the clock is paused and `freeze()` is held
//! for the whole test: SQLite answers from its own thread, and a paused clock
//! with nothing else to run would jump to the next timer, the minute. Nothing
//! waits by sleeping: a test yields until what it waits for is stored, and
//! it learns a minute has finished from what only that minute writes.

mod common;
#[path = "common/monitors.rs"]
mod monitors_support;

use std::future::Future;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use chrono::{DateTime, TimeDelta, Utc};
use monitors_support::{item, manifest, time, watched, FakeSources, AT};
use serde_json::{json, Value};
use smithagents_core::event::{Event, EventKind};
use smithagents_core::ids::AlertId;
use smithagents_core::monitor::{
    Alert, AlertLevel, AlertState, Monitor, MonitorKind, MonitorTarget, NewMonitor,
};
use smithagents_plugin_protocol::{Manifest, SyncPage};
use smithagents_server::events::EventBus;
use smithagents_server::monitors::{MonitorService, Sources};
use smithagents_server::plugins::WallClock;
use smithagents_server::store::{AlertsQuery, MonitorRow, Phase, Store, StoredAlert};
use sqlx::sqlite::SqliteConnectOptions;
use sqlx::SqlitePool;
use tokio::sync::broadcast;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

const PLUGIN: &str = "tracker";
const HOUR: Duration = Duration::from_secs(3_601);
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

[[resources.fields]]
key = "status"
label = "Status"
type = "enum"
filterable = true
values = [
  { value = "open", label = "Open" },
  { value = "closed", label = "Closed" },
]

[[resources]]
kind = "other"
label = "Others"
interval_secs = 300

[[resources.fields]]
key = "status"
label = "Status"
type = "enum"
filterable = true
values = [
  { value = "open", label = "Open" },
  { value = "closed", label = "Closed" },
]
"#;

fn tracker() -> Manifest {
    manifest(MANIFEST)
}

/// Keeps the paused clock still while held (see the module comment).
struct Frozen {
    _release: std::sync::mpsc::Sender<()>,
}

fn freeze() -> Frozen {
    let (tx, rx) = std::sync::mpsc::channel::<()>();
    tokio::task::spawn_blocking(move || {
        let _ = rx.recv();
    });
    Frozen { _release: tx }
}

/// Everything a test holds: the service, the store beside it, the bus's
/// events read from the first call, the fake plugin data and the clocks.
struct Env {
    store: Store,
    bus: EventBus,
    events: Mutex<broadcast::Receiver<Event>>,
    /// Events read from `events` and not yet taken by `drain`.
    kept: Mutex<Vec<EventKind>>,
    base: DateTime<Utc>,
    t0: Instant,
    fake: Arc<FakeSources>,
    sources: Arc<dyn Sources>,
    service: MonitorService,
    token: CancellationToken,
    _frozen: Frozen,
}

/// An environment over a bus that keeps `capacity` events.
async fn env_with(capacity: usize) -> Env {
    // Opened before pausing: the pool's connect has a timer of its own.
    let store = Store::open_in_memory()
        .await
        .unwrap_or_else(|e| panic!("the store did not open: {e}"));
    env_over(store, capacity)
}

/// What a test that breaks the store on purpose holds: a directory with the
/// two database files, and a raw connection to each, opened (and used once)
/// before the clock is paused.
struct Raw {
    _dir: tempfile::TempDir,
    state: SqlitePool,
    cache: SqlitePool,
}

async fn raw_pool(path: &std::path::Path) -> SqlitePool {
    let pool = SqlitePool::connect_with(SqliteConnectOptions::new().filename(path))
        .await
        .unwrap_or_else(|e| panic!("a raw connection did not open: {e}"));
    sqlx::query("SELECT 1")
        .execute(&pool)
        .await
        .unwrap_or_else(|e| panic!("a raw connection did not answer: {e}"));
    pool
}

/// An environment over a store in files, and the raw connections to them.
async fn env_in_files() -> (Env, Raw) {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("no directory: {e}"));
    let db = dir.path().join("s.db");
    let store = Store::open(&db)
        .await
        .unwrap_or_else(|e| panic!("the store did not open: {e}"));
    let raw = Raw {
        state: raw_pool(&db).await,
        cache: raw_pool(&Store::cache_db_path(&db)).await,
        _dir: dir,
    };
    (env_over(store, 4096), raw)
}

/// Runs `sql` on `pool`.
async fn run_sql(pool: &SqlitePool, sql: &str) {
    sqlx::query(sqlx::AssertSqlSafe(sql.to_owned()))
        .execute(pool)
        .await
        .unwrap_or_else(|e| panic!("{sql} failed: {e}"));
}

/// An environment over `store`, which the caller opened before this pauses
/// the clock.
fn env_over(store: Store, capacity: usize) -> Env {
    tokio::time::pause();
    let frozen = freeze();
    let bus = EventBus::new(capacity);
    let events = bus
        .subscribe(None)
        .unwrap_or_else(|e| panic!("the bus did not subscribe: {e}"))
        .live;
    let (base, t0) = (time(AT), Instant::now());
    let clock = wall_clock(base, t0);
    let fake = Arc::new(FakeSources::new(clock.clone()));
    fake.add(watched(PLUGIN, &tracker(), "issue"));
    fake.add(watched(PLUGIN, &tracker(), "other"));
    let sources: Arc<dyn Sources> = fake.clone();
    let service = MonitorService::with_clock(store.clone(), bus.clone(), sources.clone(), clock);
    Env {
        store,
        bus,
        events: Mutex::new(events),
        kept: Mutex::new(Vec::new()),
        base,
        t0,
        fake,
        sources,
        service,
        token: CancellationToken::new(),
        _frozen: frozen,
    }
}

async fn env() -> Env {
    env_with(4096).await
}

/// The wall clock: `base` plus what the paused clock has moved.
fn wall_clock(base: DateTime<Utc>, t0: Instant) -> WallClock {
    Arc::new(move || base + TimeDelta::from_std(t0.elapsed()).unwrap_or_else(|_| TimeDelta::zero()))
}

impl Env {
    fn clock(&self) -> WallClock {
        wall_clock(self.base, self.t0)
    }

    fn now(&self) -> DateTime<Utc> {
        (self.clock())()
    }

    /// Moves the paused clock, and so the wall clock, together.
    async fn advance(&self, by: Duration) {
        tokio::time::advance(by).await;
    }

    /// A second service over the same store, bus, plugin data and clock, as
    /// a daemon that starts again has.
    fn fresh_service(&self) -> MonitorService {
        MonitorService::with_clock(
            self.store.clone(),
            self.bus.clone(),
            self.sources.clone(),
            self.clock(),
        )
    }

    /// Moves what the bus published since the last call into `kept`.
    fn pull(&self) {
        let mut events = self.events.lock().unwrap_or_else(PoisonError::into_inner);
        let mut kept = self.kept.lock().unwrap_or_else(PoisonError::into_inner);
        while let Ok(event) = events.try_recv() {
            kept.push(event.kind);
        }
    }

    /// The events published since the last call, in order.
    fn drain(&self) -> Vec<EventKind> {
        self.pull();
        std::mem::take(&mut *self.kept.lock().unwrap_or_else(PoisonError::into_inner))
    }

    /// The names of the events published since the last call.
    fn names(&self) -> Vec<&'static str> {
        self.drain().iter().map(EventKind::type_name).collect()
    }

    /// Whether an event named `name` was published since the last `drain`
    /// or `names` (it is kept for them).
    fn heard(&self, name: &str) -> bool {
        self.pull();
        let kept = self.kept.lock().unwrap_or_else(PoisonError::into_inner);
        kept.iter().any(|kind| kind.type_name() == name)
    }

    async fn get(&self, id: &str) -> Monitor {
        self.service
            .get(id)
            .await
            .unwrap_or_else(|e| panic!("the monitor {id} was not read: {e}"))
    }

    /// Stores `upserts` of `resource` as the plugin's one page.
    async fn put(&self, resource: &str, upserts: Vec<smithagents_plugin_protocol::Item>) {
        self.store
            .apply_page(
                PLUGIN,
                resource,
                "run",
                &SyncPage::new(upserts),
                time(AT),
                None,
                false,
                &tracker(),
            )
            .await
            .unwrap_or_else(|e| panic!("a page did not apply: {e}"));
    }

    /// Publishes what the plugin manager does when a sync ends.
    fn synced(&self, plugin_id: &str, resource: &str) {
        self.bus.publish(EventKind::ResourceSynced {
            plugin_id: plugin_id.into(),
            resource: resource.into(),
            upserted: 1,
            deleted: 0,
            at: self.now(),
        });
    }

    async fn create(&self, spec: NewMonitor) -> Monitor {
        self.service
            .create(spec)
            .await
            .unwrap_or_else(|e| panic!("the monitor was not created: {e}"))
    }

    async fn row(&self, id: &str) -> MonitorRow {
        self.store
            .monitor_row(id)
            .await
            .unwrap_or_else(|e| panic!("the row of {id} was not read: {e}"))
            .unwrap_or_else(|| panic!("{id} has no state row"))
    }

    /// Yields until the monitor's row says it was evaluated at `at`.
    async fn until_evaluated(&self, id: &str, at: DateTime<Utc>) {
        until("the monitor is evaluated", || async move {
            self.row(id).await.evaluated_at == Some(at)
        })
        .await;
    }

    /// Yields until the monitor's row was saved at the clock's now: the
    /// minute's purge renews every known monitor's `seen_at`, and runs after
    /// every other step. The purge runs only when an hour has passed since
    /// the last one, so a test that waits twice must advance the clock by
    /// at least an hour (`HOUR`) between the two waits; for a wait that
    /// needs no such gap, wait on what the minute saves for the monitor.
    async fn until_the_minute_ends(&self, id: &str) {
        let now = self.now();
        until("the minute ends", || async move {
            self.row(id).await.seen_at == now
        })
        .await;
    }

    /// Waits for whatever holds the evaluation lock to end: a call that
    /// takes it waits its turn.
    async fn barrier(&self, id: &str) {
        self.service
            .unmute(id)
            .await
            .unwrap_or_else(|e| panic!("the monitor was not unmuted: {e}"));
    }

    async fn alerts(&self, state: Option<AlertState>) -> Vec<Alert> {
        let q = AlertsQuery {
            state,
            monitor: None,
            monitors: None,
            before: None,
            limit: 100,
        };
        self.service
            .alerts(&q)
            .await
            .unwrap_or_else(|e| panic!("the alerts were not listed: {e}"))
    }

    /// The one live alert of `monitor`, as the store keeps it.
    async fn live(&self, monitor: &str) -> StoredAlert {
        let mut live = self
            .store
            .live_alerts(monitor)
            .await
            .unwrap_or_else(|e| panic!("the alerts were not read: {e}"));
        assert_eq!(live.len(), 1, "one live alert was expected");
        live.remove(0)
    }

    async fn live_count(&self, monitor: &str) -> usize {
        self.store
            .live_alerts(monitor)
            .await
            .unwrap_or_else(|e| panic!("the alerts were not read: {e}"))
            .len()
    }

    /// Stores a recovered alert of `monitor`, recovered at `at`.
    async fn recovered(&self, monitor: &str, key: &str, at: DateTime<Utc>) -> AlertId {
        let id = AlertId::new();
        let stored = StoredAlert {
            alert: Alert {
                id,
                monitor_id: monitor.to_owned(),
                level: AlertLevel::Warn,
                state: AlertState::Recovered,
                record: None,
                message: "history".into(),
                opened_at: at - TimeDelta::hours(1),
                recovered_at: Some(at),
                muted: false,
                muted_until: None,
                notified_at: None,
            },
            key: key.to_owned(),
            phase: Phase::Recovered,
            since: at - TimeDelta::hours(1),
        };
        self.store
            .save_alert(&stored)
            .await
            .unwrap_or_else(|e| panic!("the alert was not saved: {e}"));
        id
    }

    async fn has_alert(&self, id: AlertId) -> bool {
        self.store
            .alert(id)
            .await
            .unwrap_or_else(|e| panic!("the alert was not read: {e}"))
            .is_some()
    }
}

/// Yields until `cond` holds; the clock stays still meanwhile.
async fn until<F, Fut>(what: &str, mut cond: F)
where
    F: FnMut() -> Fut,
    Fut: Future<Output = bool>,
{
    for _ in 0..20_000 {
        if cond().await {
            return;
        }
        tokio::task::yield_now().await;
    }
    panic!("gave up waiting until {what}");
}

fn issue(id: &str) -> smithagents_plugin_protocol::Item {
    item(
        id,
        json!({ "status": "open" }),
        Some("2026-12-01T00:00:00Z"),
    )
}

fn open() -> Value {
    json!({ "status": ["open"] })
}

/// An `each` monitor of level `warn` over `resource`.
fn spec(resource: &str, filter: Value) -> NewMonitor {
    NewMonitor {
        label: "Watching".into(),
        target: MonitorTarget::Resource {
            plugin_id: PLUGIN.into(),
            resource: resource.into(),
        },
        filter,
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

#[tokio::test]
async fn a_sync_that_stored_something_evaluates_the_monitors_that_watch_it_and_no_others() {
    let env = env().await;
    let watching = env.create(spec("issue", open())).await;
    let aside = env.create(spec("other", open())).await;
    env.advance(Duration::from_secs(1)).await;
    let started = env.now();
    let _engine = env.service.start(env.token.clone());
    env.until_evaluated(&watching.id, started).await;
    env.until_evaluated(&aside.id, started).await;

    env.put("issue", vec![issue("a1")]).await;
    env.synced(PLUGIN, "issue");
    env.advance(Duration::from_secs(1)).await;
    let moved = env.now();
    env.until_evaluated(&watching.id, moved).await;
    env.barrier(&aside.id).await;

    assert_eq!(env.alerts(Some(AlertState::Open)).await.len(), 1);
    assert_eq!(env.row(&aside.id).await.evaluated_at, Some(started));
}

#[tokio::test]
async fn the_minute_raises_an_alert_that_only_time_makes_true() {
    let env = env().await;
    // Updated 47 hours before the test begins: not yet two days old.
    env.put(
        "issue",
        vec![item(
            "a1",
            json!({ "status": "open" }),
            Some("2026-12-03T09:00:00Z"),
        )],
    )
    .await;
    let made = env
        .create(spec(
            "issue",
            json!({ "updated_at": { "older_than": "2d" } }),
        ))
        .await;
    let _engine = env.service.start(env.token.clone());
    env.drain();

    env.advance(Duration::from_secs(2 * 3_600 + 60)).await;
    let now = env.now();
    env.until_evaluated(&made.id, now).await;

    let raised: Vec<&str> = env
        .names()
        .into_iter()
        .filter(|name| *name == "alert_raised")
        .collect();
    assert_eq!(raised, ["alert_raised"]);
    assert_eq!(env.alerts(Some(AlertState::Open)).await.len(), 1);
}

#[tokio::test]
async fn a_for_that_is_not_yet_up_raises_nothing_until_the_minute_it_is() {
    let env = env().await;
    env.put("issue", vec![issue("a1")]).await;
    let made = env
        .create(NewMonitor {
            hold_secs: Some(600),
            ..spec("issue", open())
        })
        .await;
    let _engine = env.service.start(env.token.clone());
    env.drain();

    env.advance(Duration::from_secs(9 * 60)).await;
    env.until_evaluated(&made.id, env.now()).await;
    assert!(env.alerts(None).await.is_empty());
    assert!(!env.names().contains(&"alert_raised"));

    env.advance(Duration::from_secs(61)).await;
    env.until_evaluated(&made.id, env.now()).await;
    assert_eq!(env.alerts(Some(AlertState::Open)).await.len(), 1);
    assert!(env.names().contains(&"alert_raised"));
}

#[tokio::test]
async fn renotify_announces_an_open_alert_again_unless_it_is_muted() {
    let env = env().await;
    let env = &env;
    env.put("issue", vec![issue("a1")]).await;
    let made = env
        .create(NewMonitor {
            renotify_secs: Some(3_600),
            ..spec("issue", open())
        })
        .await;
    let id = made.id.as_str();
    let _engine = env.service.start(env.token.clone());
    env.drain();

    // Due: announced again.
    env.advance(HOUR).await;
    let first = env.now();
    until("the alert is announced again", || async move {
        env.live(id).await.alert.notified_at == Some(first)
    })
    .await;
    assert_eq!(env.names(), ["alert_raised"]);

    // Muted: nothing, and the alert keeps the time it was last announced.
    env.service
        .mute(id, None)
        .await
        .unwrap_or_else(|e| panic!("the monitor was not muted: {e}"));
    env.drain();
    env.advance(HOUR).await;
    env.until_the_minute_ends(id).await;
    assert!(env.names().is_empty());
    assert_eq!(env.live(id).await.alert.notified_at, Some(first));

    // The unmute says nothing; the next minute that finds the alert due does.
    env.service
        .unmute(id)
        .await
        .unwrap_or_else(|e| panic!("the monitor was not unmuted: {e}"));
    assert_eq!(env.names(), ["monitor_updated"]);
    env.advance(Duration::from_secs(61)).await;
    let second = env.now();
    until("the alert is announced after the unmute", || async move {
        env.live(id).await.alert.notified_at == Some(second)
    })
    .await;
    assert_eq!(env.names(), ["alert_raised"]);

    // A monitor with no data keeps its open alert, and still renotifies it.
    env.fake
        .set_last_ok_at(PLUGIN, "issue", Some(env.now() - TimeDelta::hours(2)));
    env.advance(HOUR).await;
    let third = env.now();
    until(
        "a stale monitor's alert is announced again",
        || async move { env.live(id).await.alert.notified_at == Some(third) },
    )
    .await;
    assert!(env.row(id).await.stale);
    assert!(env.names().contains(&"alert_raised"));
}

#[tokio::test]
async fn a_mute_that_has_ended_is_cleared_by_the_minute() {
    let env = env().await;
    let env = &env;
    env.put("issue", vec![issue("a1")]).await;
    let made = env.create(spec("issue", open())).await;
    let id = made.id.as_str();
    let alert = env.live(id).await.alert.id;
    let now = env.now();
    env.service
        .mute(id, Some(now + TimeDelta::minutes(10)))
        .await
        .unwrap_or_else(|e| panic!("the monitor was not muted: {e}"));
    env.service
        .mute_alert(alert, Some(now + TimeDelta::minutes(5)))
        .await
        .unwrap_or_else(|e| panic!("the alert was not muted: {e}"));
    let _engine = env.service.start(env.token.clone());
    env.drain();

    env.advance(Duration::from_secs(11 * 60)).await;
    until("the update is published", || async move {
        env.heard("monitor_updated")
    })
    .await;
    // Cleared in the store, not only read as over: the row and the alert.
    assert!(!env.row(id).await.muted);
    assert!(!env.live(id).await.alert.muted);
    assert_eq!(env.names(), ["monitor_updated"]);
}

#[tokio::test]
async fn a_lagged_subscription_evaluates_every_enabled_monitor() {
    let env = env_with(4).await;
    let made = env.create(spec("issue", open())).await;
    env.advance(Duration::from_secs(1)).await;
    let started = env.now();
    let _engine = env.service.start(env.token.clone());
    env.until_evaluated(&made.id, started).await;
    env.barrier(&made.id).await;

    // A record that no event told of, then more events than the bus keeps,
    // none of them a sync of this monitor's resource.
    env.put("issue", vec![issue("a1")]).await;
    for _ in 0..10 {
        env.synced("elsewhere", "thing");
    }
    env.advance(Duration::from_secs(1)).await;
    env.until_evaluated(&made.id, env.now()).await;
    assert_eq!(env.alerts(Some(AlertState::Open)).await.len(), 1);
}

#[tokio::test]
async fn a_restart_keeps_open_alerts_and_publishes_nothing_for_them() {
    let env = env().await;
    env.put("issue", vec![issue("a1")]).await;
    let open_one = env.create(spec("issue", open())).await;
    let pending_one = env
        .create(NewMonitor {
            hold_secs: Some(600),
            ..spec("other", open())
        })
        .await;
    env.put("other", vec![issue("b1")]).await;
    env.service
        .evaluate_one(&pending_one.id)
        .await
        .unwrap_or_else(|e| panic!("the monitor was not evaluated: {e}"));
    let opened = env.live(&open_one.id).await;
    let pending = env.live(&pending_one.id).await;
    assert_eq!(pending.phase, Phase::Pending);

    // The first engine runs, is stopped, and a second service starts over
    // the same store.
    let first_token = CancellationToken::new();
    let first = env.service.start(first_token);
    first.shutdown().await;
    env.advance(Duration::from_secs(30)).await;
    env.drain();
    let second = env.fresh_service();
    let _engine = second.start(env.token.clone());
    let counted = &second;
    until("the second daemon watches both monitors", || async move {
        counted.watching() == 2
    })
    .await;
    second
        .unmute(&open_one.id)
        .await
        .unwrap_or_else(|e| panic!("the monitor was not unmuted: {e}"));

    let told = env.names();
    assert!(!told.contains(&"alert_raised"), "{told:?}");
    assert!(!told.contains(&"alert_recovered"), "{told:?}");
    let after = env.live(&open_one.id).await;
    assert_eq!(after.alert.id, opened.alert.id);
    assert_eq!(after.alert.notified_at, opened.alert.notified_at);
    let still = env.live(&pending_one.id).await;
    assert_eq!(still.phase, Phase::Pending);
    assert_eq!(still.since, pending.since);
}

#[tokio::test]
async fn a_daemon_that_starts_over_an_enabled_monitor_watches_it_before_any_edit() {
    let env = env().await;
    env.create(spec("issue", open())).await;
    let fresh = env.fresh_service();
    let counted = &fresh;
    assert_eq!(fresh.watching(), 0);
    let _engine = fresh.start(env.token.clone());
    until("the engine counts the enabled monitor", || async move {
        counted.watching() == 1
    })
    .await;
}

#[tokio::test]
async fn a_resource_that_goes_quiet_reads_no_data_by_the_minute() {
    let env = env().await;
    let env = &env;
    let made = env.create(spec("issue", open())).await;
    let id = made.id.as_str();
    let _engine = env.service.start(env.token.clone());
    env.drain();

    // The last good sync is an hour old, over three intervals of 300 s.
    env.fake
        .set_last_ok_at(PLUGIN, "issue", Some(env.now() - TimeDelta::hours(1)));
    env.advance(Duration::from_secs(61)).await;
    until("the monitor reads no data", || async move {
        env.row(id).await.stale
    })
    .await;
    let quiet = env.get(id).await;
    assert_eq!(quiet.state, smithagents_core::monitor::MonitorState::NoData);
    assert_eq!(quiet.open_alerts, 0);
    env.barrier(id).await;
    let told = env.names();
    assert_eq!(
        told.iter()
            .filter(|name| **name == "monitor_updated")
            .count(),
        2,
        "one for the no data, one for the barrier: {told:?}"
    );

    // A good sync, and a minute later the monitor reads ok again.
    env.fake.set_last_ok_at(PLUGIN, "issue", Some(env.now()));
    env.advance(Duration::from_secs(61)).await;
    until("the monitor reads data again", || async move {
        !env.row(id).await.stale
    })
    .await;
    let back = env.get(id).await;
    assert_eq!(back.state, smithagents_core::monitor::MonitorState::Ok);
}

#[tokio::test]
async fn history_is_purged_on_the_first_minute_and_then_hourly() {
    let env = env().await;
    let env = &env;
    // A monitor that depends on time, so every minute evaluates it: its row
    // tells that a minute has run.
    let ticker = env
        .create(spec(
            "other",
            json!({ "updated_at": { "older_than": "5d" } }),
        ))
        .await;
    let now = env.now();
    let old = env
        .recovered(&ticker.id, "k1", now - TimeDelta::days(31))
        .await;
    let later = env
        .recovered(
            &ticker.id,
            "k2",
            now - TimeDelta::days(30) + TimeDelta::minutes(30),
        )
        .await;
    let _engine = env.service.start(env.token.clone());

    env.advance(Duration::from_secs(61)).await;
    until("the first minute purges", || async move {
        !env.has_alert(old).await
    })
    .await;
    assert!(env.has_alert(later).await);

    // 31 minutes on, the other alert is over 30 days old, but the hour since
    // the last purge is not up: one tick for the whole advance.
    env.advance(Duration::from_secs(31 * 60)).await;
    env.until_evaluated(&ticker.id, env.now()).await;
    env.barrier(&ticker.id).await;
    assert!(env.has_alert(later).await);

    env.advance(Duration::from_secs(31 * 60)).await;
    until(
        "the hourly purge",
        || async move { !env.has_alert(later).await },
    )
    .await;
}

#[tokio::test]
async fn a_stopped_engine_ends_its_task() {
    let env = env().await;
    let made = env.create(spec("issue", open())).await;
    let engine = env.service.start(env.token.clone());
    engine.shutdown().await;

    // The token ends it as well: nothing evaluates after.
    let other = env.fresh_service();
    let token = CancellationToken::new();
    let _engine = other.start(token.clone());
    token.cancel();
    for _ in 0..1_000 {
        tokio::task::yield_now().await;
    }
    env.put("issue", vec![issue("a1")]).await;
    env.synced(PLUGIN, "issue");
    env.advance(Duration::from_secs(1)).await;
    for _ in 0..1_000 {
        tokio::task::yield_now().await;
    }
    // Its own lock: a call on it waits for any evaluation it had begun.
    other
        .unmute(&made.id)
        .await
        .unwrap_or_else(|e| panic!("the monitor was not unmuted: {e}"));
    assert!(env.alerts(None).await.is_empty());
}

#[tokio::test]
async fn a_monitor_that_keeps_failing_is_logged_once() {
    let logs = common::logs::logs();
    let (env, raw) = env_in_files().await;
    let env = &env;
    let made = env
        .create(spec(
            "issue",
            json!({ "updated_at": { "older_than": "5d" } }),
        ))
        .await;
    let id = made.id.as_str();
    // The records can no longer be read: each evaluation of it fails.
    run_sql(&raw.cache, "DROP TABLE resource_item_values").await;
    run_sql(&raw.cache, "DROP TABLE resource_items").await;
    let _engine = env.service.start(env.token.clone());
    until("the first failure is logged", || async move {
        !logs
            .lines_with(&[id, "the monitor could not be evaluated"])
            .is_empty()
    })
    .await;
    // The line says which kind of failure it was, by a fixed word: the
    // dropped tables are a failure of the database.
    assert_eq!(
        logs.lines_with(&[id, "the monitor could not be evaluated", "reason=database"])
            .len(),
        1
    );

    // Two minutes that evaluate it again, and fail again.
    for _ in 0..2 {
        env.advance(HOUR).await;
        env.until_the_minute_ends(id).await;
    }
    assert_eq!(
        logs.lines_with(&[id, "the monitor could not be evaluated"])
            .len(),
        1
    );
}

#[tokio::test]
async fn monitors_that_cannot_be_read_are_logged_once_with_their_class() {
    let logs = common::logs::logs();
    let (env, raw) = env_in_files().await;
    let env = &env;
    env.create(spec("issue", open())).await;
    // The monitors' state can no longer be read: the engine's first pass fails.
    run_sql(&raw.state, "DROP TABLE monitor_state").await;
    let _engine = env.service.start(env.token.clone());
    let line = [
        "the monitors could not be read from the store",
        "reason=database",
    ];
    until("the failure is logged", || async move {
        !logs.lines_with(&line).is_empty()
    })
    .await;
    // The store's own text is never in the line.
    assert!(logs
        .lines_with(&[
            "the monitors could not be read from the store",
            "no such table"
        ])
        .is_empty());
}

#[tokio::test]
async fn a_mute_that_cannot_be_cleared_does_not_hold_back_the_others() {
    let (env, raw) = env_in_files().await;
    let env = &env;
    let first = env.create(spec("issue", open())).await;
    let second = env.create(spec("issue", open())).await;
    let mut ids = [first.id, second.id];
    ids.sort();
    let [blocked, free] = ids;
    let until_when = env.now() + TimeDelta::minutes(10);
    for id in [&blocked, &free] {
        env.service
            .mute(id, Some(until_when))
            .await
            .unwrap_or_else(|e| panic!("the monitor was not muted: {e}"));
    }
    // The list's order puts the blocked monitor first.
    run_sql(
        &raw.state,
        &format!(
            "CREATE TRIGGER blocked BEFORE UPDATE ON monitor_state \
             WHEN NEW.monitor_id = '{blocked}' BEGIN SELECT RAISE(ABORT, 'blocked'); END"
        ),
    )
    .await;
    let _engine = env.service.start(env.token.clone());
    env.drain();

    env.advance(Duration::from_secs(11 * 60)).await;
    let free_id = free.as_str();
    until("the other monitor's update is published", || async move {
        env.pull();
        env.kept
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .any(|kind| matches!(kind, EventKind::MonitorUpdated(m) if m.id == free_id))
    })
    .await;
    assert!(!env.row(&free).await.muted);
    assert!(env.row(&blocked).await.muted);
}

#[tokio::test]
async fn a_reminder_that_cannot_be_saved_does_not_hold_back_the_others() {
    let (env, raw) = env_in_files().await;
    let env = &env;
    env.put("issue", vec![issue("a1"), issue("a2")]).await;
    let made = env
        .create(NewMonitor {
            renotify_secs: Some(3_600),
            ..spec("issue", open())
        })
        .await;
    let open_alerts = env
        .store
        .open_alerts()
        .await
        .unwrap_or_else(|e| panic!("the alerts were not read: {e}"));
    assert_eq!(open_alerts.len(), 2);
    let blocked = open_alerts[0].alert.id;
    let free = open_alerts[1].alert.id;
    let before = open_alerts[0].alert.notified_at;
    // The order of the open alerts puts the blocked one first.
    run_sql(
        &raw.state,
        &format!(
            "CREATE TRIGGER blocked BEFORE UPDATE ON alerts \
             WHEN NEW.id = '{blocked}' BEGIN SELECT RAISE(ABORT, 'blocked'); END"
        ),
    )
    .await;
    let _engine = env.service.start(env.token.clone());

    env.advance(HOUR).await;
    let due = env.now();
    until("the other alert is announced again", || async move {
        let stored = env.store.alert(free).await;
        stored.is_ok_and(|s| s.is_some_and(|s| s.alert.notified_at == Some(due)))
    })
    .await;
    let kept = env.store.alert(blocked).await;
    assert_eq!(
        kept.ok().flatten().map(|s| s.alert.notified_at),
        Some(before)
    );
    assert_eq!(env.live_count(&made.id).await, 2);
}
