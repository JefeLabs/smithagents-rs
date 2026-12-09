//! The plugin manager: runs, errors and backoff, scheduling limits, shutdown
//! and restart.
//!
//! Time. Every test pauses tokio's clock and holds a blocking task open for
//! its whole length ([`Env`]'s `_frozen`). Tokio does not auto-advance a
//! paused clock while a blocking task runs, so the clock moves only when a
//! test calls `advance`. Without that, each store query would let the clock
//! jump to the next pending timer, because SQLite answers from its own thread
//! and the runtime looks idle meanwhile. The manager's wall clock follows
//! tokio's (`Env::clock`), so stored times are exact as well.

use std::collections::HashMap;
use std::future::Future;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use chrono::{DateTime, TimeDelta, Utc};
use serde_json::json;
use smithagents_core::event::{Event, EventKind};
use smithagents_core::monitor::MonitorTarget;
use smithagents_core::overrides::{PluginVocabulary, VocabularyOverrides};
use smithagents_core::plugin::{MissingCommand, PluginState, PluginStatus, ResourceStatus};
use smithagents_core::secrets::{SecretOrigin, SecretState, SecretStatus, SecretsOverview};
use smithagents_plugin_fixture::Fixture;
use smithagents_plugin_host::{
    CallError, CallHandle, CommandFinder, CommandRun, CommandRunError, CommandState, InstallError,
    LinkedRuntime, PluginRuntime, Secret, SecretError, SecretSource, StaticSecrets,
};
use smithagents_plugin_protocol::{
    FilterError, HostApi, HostMode, Item, Manifest, Plugin, PluginError, PluginId, Role, SortDir,
    SyncPage, SyncRequest,
};
use smithagents_server::events::EventBus;
use smithagents_server::monitors::{records_by_shape, resolve, ShapeSort};
use smithagents_server::paths::Paths;
use smithagents_server::plugins::{
    embedded_plugins, ItemsRequest, LoadedPlugin, ManagerConfig, ManagerError, Origin,
    PluginBackend, PluginManager, WallClock,
};
use smithagents_server::secrets::{CheckScope, SecretsService};
use smithagents_server::store::{PluginConfig, Store, StoreError, SyncState};
use tokio::sync::{broadcast, Barrier, Semaphore};
use tokio::time::Instant;

const SECOND: Duration = Duration::from_secs(1);
/// Tokio's timers tick in whole milliseconds and round a deadline up, so a
/// test that waits for the scheduler task's own timer moves the clock this
/// much past the due time.
const TICK: Duration = Duration::from_millis(1);

fn secs(n: u64) -> Duration {
    Duration::from_secs(n)
}

// ---------------------------------------------------------------------------
// Environment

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

struct Env {
    store: Store,
    bus: EventBus,
    events: broadcast::Receiver<Event>,
    base: DateTime<Utc>,
    t0: Instant,
    _frozen: Frozen,
}

async fn env() -> Env {
    // Opened before pausing: the pool's connect has a timer of its own.
    env_on(Store::open_in_memory().await.unwrap())
}

/// [`env`] over `store`, which the caller opened before this pauses the
/// clock.
fn env_on(store: Store) -> Env {
    tokio::time::pause();
    let frozen = freeze();
    let bus = EventBus::new(4096);
    let events = bus.subscribe(None).unwrap().live;
    Env {
        store,
        bus,
        events,
        base: "2026-11-26T10:00:00Z".parse().unwrap(),
        t0: Instant::now(),
        _frozen: frozen,
    }
}

impl Env {
    fn clock(&self) -> WallClock {
        let (base, t0) = (self.base, self.t0);
        Arc::new(move || base + TimeDelta::from_std(t0.elapsed()).unwrap())
    }

    /// The wall time `n` seconds after the test began.
    fn at(&self, n: u64) -> DateTime<Utc> {
        self.base + TimeDelta::seconds(n as i64)
    }

    /// The wall time now.
    fn now(&self) -> DateTime<Utc> {
        (self.clock())()
    }

    async fn start(&self, plugins: Vec<LoadedPlugin>) -> PluginManager {
        self.start_with(plugins, no_secrets()).await
    }

    async fn start_with(
        &self,
        plugins: Vec<LoadedPlugin>,
        secrets: Arc<dyn SecretSource>,
    ) -> PluginManager {
        self.start_cfg(plugins, secrets, ManagerConfig::default())
            .await
    }

    async fn start_cfg(
        &self,
        plugins: Vec<LoadedPlugin>,
        secrets: Arc<dyn SecretSource>,
        cfg: ManagerConfig,
    ) -> PluginManager {
        PluginManager::start_with_clock(
            self.store.clone(),
            self.bus.clone(),
            secrets,
            plugins,
            cfg,
            self.clock(),
        )
        .await
        .unwrap()
    }

    /// [`Self::start_cfg`] with the daemon's secrets service over `home`,
    /// made as the daemon makes it: from the plugins the manager is given,
    /// with the manager's own `CommandFinder`.
    async fn start_served(
        &self,
        plugins: Vec<LoadedPlugin>,
        home: &Path,
        cfg: ManagerConfig,
    ) -> (PluginManager, SecretsService) {
        let service = SecretsService::new(
            &Paths {
                home: home.to_path_buf(),
            },
            &plugins,
            cfg.commands.clone(),
            self.bus.clone(),
            None,
        );
        let m = self
            .start_cfg(plugins, Arc::new(service.clone()), cfg)
            .await;
        (m, service)
    }

    /// Every event published since the last call.
    fn drain(&mut self) -> Vec<EventKind> {
        let mut out = vec![];
        while let Ok(e) = self.events.try_recv() {
            out.push(e.kind);
        }
        out
    }

    async fn advance(&self, d: Duration) {
        tokio::time::advance(d).await;
    }
}

/// Yields until `cond` holds; the clock stays still meanwhile.
async fn until(what: &str, cond: impl Fn() -> bool) {
    for _ in 0..1_000_000 {
        if cond() {
            return;
        }
        tokio::task::yield_now().await;
    }
    panic!("gave up waiting until {what}");
}

/// Awaits `f`, but for at most 30 real seconds: a test that waits on a gated
/// call whose permit never comes fails with a sentence naming what it waited
/// for, instead of hanging the whole check. Tokio's clock is paused and kept
/// still, so its own timeout would never fire: the limit is kept by a thread
/// of its own, which ends as soon as `f` does.
async fn within<T>(what: &str, f: impl Future<Output = T>) -> T {
    let (expire, expired) = tokio::sync::oneshot::channel::<()>();
    let (finished, finish) = std::sync::mpsc::channel::<()>();
    std::thread::spawn(move || {
        if finish.recv_timeout(Duration::from_secs(30))
            == Err(std::sync::mpsc::RecvTimeoutError::Timeout)
        {
            let _ = expire.send(());
        }
    });
    tokio::select! {
        out = f => {
            drop(finished);
            out
        }
        Ok(()) = expired => panic!("waited more than 30 s for {what}"),
    }
}

/// Polls the plugin's status until `pred` holds; the clock stays still meanwhile.
async fn until_status(
    m: &PluginManager,
    id: &str,
    what: &str,
    pred: impl Fn(&PluginStatus) -> bool,
) {
    for _ in 0..100_000 {
        if pred(&status(m, id).await) {
            return;
        }
        tokio::task::yield_now().await;
    }
    panic!("gave up waiting until {what}");
}

fn no_secrets() -> Arc<dyn SecretSource> {
    Arc::new(StaticSecrets(Default::default()))
}

fn secrets(pairs: &[(&str, &str, &str)]) -> Arc<dyn SecretSource> {
    Arc::new(StaticSecrets(
        pairs
            .iter()
            .map(|(p, k, v)| ((p.to_string(), k.to_string()), v.to_string()))
            .collect(),
    ))
}

/// A source that cannot resolve anything.
struct BrokenSecrets;

#[async_trait]
impl SecretSource for BrokenSecrets {
    async fn get(&self, _: &PluginId, _: &str) -> Result<Option<Secret>, SecretError> {
        Err(SecretError::NotUnicode {
            name: "SOMETHING".into(),
        })
    }
}

/// A manifest with one host, the given resources and `extra` TOML tables.
fn manifest(id: &str, resources: &[(&str, u32)], extra: &str) -> Manifest {
    let mut toml = format!(
        "id = \"{id}\"\nname = \"Test {id}\"\nversion = \"1.0.0\"\ncontract = 1\n\
         host = \"in-process\"\nhosts = [\"api.example.com\"]\n{extra}\n"
    );
    for (kind, interval) in resources {
        toml.push_str(&format!(
            "[[resources]]\nkind = \"{kind}\"\nlabel = \"Label {kind}\"\ninterval_secs = {interval}\n"
        ));
    }
    Manifest::parse(&toml).unwrap()
}

fn builtin(manifest: Manifest, runtime: Arc<dyn PluginRuntime>) -> LoadedPlugin {
    LoadedPlugin {
        manifest,
        origin: Origin::Builtin,
        backend: Ok(PluginBackend::Code(runtime)),
        icons: Vec::new(),
        notes: Vec::new(),
    }
}

fn installed(manifest: Manifest, runtime: Arc<dyn PluginRuntime>) -> LoadedPlugin {
    LoadedPlugin {
        origin: Origin::Installed,
        ..builtin(manifest, runtime)
    }
}

async fn status(m: &PluginManager, id: &str) -> PluginStatus {
    m.get(id).await.expect("plugin listed")
}

fn resource<'a>(s: &'a PluginStatus, kind: &str) -> &'a ResourceStatus {
    s.resources.iter().find(|r| r.kind == kind).unwrap()
}

fn ev(plugin: &str, resource: &str, upserted: u32, deleted: u32) -> (String, String, u32, u32) {
    (plugin.into(), resource.into(), upserted, deleted)
}

/// Every `ResourceSynced` as `(plugin, resource, upserted, deleted)`.
fn synced(events: &[EventKind]) -> Vec<(String, String, u32, u32)> {
    events
        .iter()
        .filter_map(|e| match e {
            EventKind::ResourceSynced {
                plugin_id,
                resource,
                upserted,
                deleted,
                ..
            } => Some((plugin_id.clone(), resource.clone(), *upserted, *deleted)),
            _ => None,
        })
        .collect()
}

fn updates<'a>(events: &'a [EventKind], id: &str) -> Vec<&'a PluginStatus> {
    events
        .iter()
        .filter_map(|e| match e {
            EventKind::PluginUpdated(s) if s.id == id => Some(s),
            _ => None,
        })
        .collect()
}

/// A listing of `n` items a page in the default order.
fn limit(n: u32) -> ItemsRequest {
    ItemsRequest {
        limit: n,
        ..ItemsRequest::default()
    }
}

// ---------------------------------------------------------------------------
// The fixture plugin, linked, with a call counter

struct Counted {
    calls: AtomicUsize,
}

impl Plugin for Counted {
    fn sync(&self, host: &dyn HostApi, req: SyncRequest) -> Result<SyncPage, PluginError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        Fixture.sync(host, req)
    }
}

impl Counted {
    fn calls(&self) -> usize {
        self.calls.load(Ordering::SeqCst)
    }
}

/// The fixture over `LinkedRuntime`. Its calls run on blocking threads, which
/// keep the paused clock still too, so the call timeout cannot fire early.
fn fixture() -> (Arc<Counted>, Arc<dyn PluginRuntime>) {
    let counted = Arc::new(Counted {
        calls: AtomicUsize::new(0),
    });
    let runtime = LinkedRuntime::new(counted.clone(), secs(60));
    (counted, Arc::new(runtime))
}

// ---------------------------------------------------------------------------
// A scripted plugin runtime: async replies, no threads

type Reply = Pin<Box<dyn Future<Output = Result<SyncPage, CallError>> + Send>>;
type Script = Box<dyn Fn(SyncRequest) -> Reply + Send + Sync>;

struct Scripted {
    mode: HostMode,
    script: Script,
    calls: Mutex<Vec<SyncRequest>>,
}

impl Scripted {
    fn new(script: impl Fn(SyncRequest) -> Reply + Send + Sync + 'static) -> Arc<Scripted> {
        Self::with_mode(HostMode::InProcess, script)
    }

    fn with_mode(
        mode: HostMode,
        script: impl Fn(SyncRequest) -> Reply + Send + Sync + 'static,
    ) -> Arc<Scripted> {
        Arc::new(Scripted {
            mode,
            script: Box::new(script),
            calls: Mutex::new(vec![]),
        })
    }

    fn calls(&self) -> usize {
        self.calls.lock().unwrap().len()
    }

    fn requests(&self) -> Vec<SyncRequest> {
        self.calls.lock().unwrap().clone()
    }

    fn cursors(&self) -> Vec<Option<String>> {
        self.requests().into_iter().map(|r| r.cursor).collect()
    }

    fn runtime(self: &Arc<Self>) -> Arc<dyn PluginRuntime> {
        self.clone()
    }
}

#[async_trait]
impl PluginRuntime for Scripted {
    fn mode(&self) -> HostMode {
        self.mode
    }

    async fn sync(&self, _call: CallHandle, req: SyncRequest) -> Result<SyncPage, CallError> {
        self.calls.lock().unwrap().push(req.clone());
        let page = (self.script)(req).await?;
        page.validate()?;
        Ok(page)
    }
}

fn items(range: Range<u32>) -> Vec<Item> {
    range
        .map(|n| Item::new(format!("item-{n}"), format!("Item {n}")))
        .collect()
}

fn page(upserts: Vec<Item>, next: Option<&str>, done: bool) -> SyncPage {
    SyncPage::new(upserts)
        .with_next_cursor(next.map(Into::into))
        .with_done(done)
        .with_snapshot_complete(done)
}

fn ok(p: SyncPage) -> Reply {
    Box::pin(async move { Ok(p) })
}

fn fail(e: CallError) -> Reply {
    Box::pin(async move { Err(e) })
}

fn other(message: &str) -> CallError {
    CallError::Plugin(PluginError::Other {
        message: message.into(),
    })
}

/// Three pages of two items: cursors "1" and "2", the last page done with no
/// cursor, so the next run starts over.
fn three_pages(cursor: Option<&str>) -> SyncPage {
    match cursor {
        None => page(items(1..3), Some("1"), false),
        Some("1") => page(items(3..5), Some("2"), false),
        _ => page(items(5..7), None, true),
    }
}

/// Set if a call's future is dropped before it finished: the manager must
/// never cancel a call.
#[derive(Clone, Default)]
struct DropWatch {
    dropped: Arc<AtomicBool>,
    finished: Arc<AtomicUsize>,
}

struct CallGuard {
    watch: DropWatch,
    done: bool,
}

impl DropWatch {
    fn guard(&self) -> CallGuard {
        CallGuard {
            watch: self.clone(),
            done: false,
        }
    }

    fn dropped(&self) -> bool {
        self.dropped.load(Ordering::SeqCst)
    }

    fn finished(&self) -> usize {
        self.finished.load(Ordering::SeqCst)
    }
}

impl CallGuard {
    fn done(mut self) {
        self.done = true;
        self.watch.finished.fetch_add(1, Ordering::SeqCst);
    }
}

impl Drop for CallGuard {
    fn drop(&mut self) {
        if !self.done {
            self.watch.dropped.store(true, Ordering::SeqCst);
        }
    }
}

/// A reply that waits for one permit of `gate` before answering `p`.
fn gated(gate: &Arc<Semaphore>, watch: &DropWatch, p: SyncPage) -> Reply {
    let (gate, guard) = (gate.clone(), watch.guard());
    Box::pin(async move {
        gate.acquire().await.unwrap().forget();
        guard.done();
        Ok(p)
    })
}

// ---------------------------------------------------------------------------
// Runs

#[tokio::test]
async fn a_first_run_stores_six_items_and_announces_them() {
    let mut env = env().await;
    let (fixture, runtime) = fixture();
    let m = env
        .start(vec![builtin(
            manifest("fixture", &[("items", 60)], ""),
            runtime,
        )])
        .await;
    m.run_due().await;

    assert_eq!(fixture.calls(), 3);
    assert_eq!(env.store.count_items("fixture", "items").await.unwrap(), 6);
    let events = env.drain();
    assert_eq!(synced(&events), [ev("fixture", "items", 6, 0)]);
    let last = *updates(&events, "fixture").last().expect("a PluginUpdated");
    assert_eq!(last.state, PluginState::Ready);
    assert_eq!(resource(last, "items").item_count, 6);
    assert!(!resource(last, "items").syncing);

    let s = status(&m, "fixture").await;
    let r = resource(&s, "items");
    assert_eq!(r.last_run_at, Some(env.at(0)));
    assert_eq!(r.last_ok_at, Some(env.at(0)));
    assert_eq!(r.next_due_at, Some(env.at(60)));
    assert_eq!(r.last_error, None);
    let state = env.store.sync_state("fixture", "items").await.unwrap();
    assert_eq!(state.cursor.as_deref(), Some("3"));
    assert_eq!(state.failures, 0);
}

#[tokio::test]
async fn a_run_that_changes_nothing_announces_nothing() {
    // A plugin that lists everything again from no cursor each time.
    let mut env = env().await;
    let rt = Scripted::new(|req| ok(three_pages(req.cursor.as_deref())));
    let m = env
        .start(vec![builtin(
            manifest("again", &[("items", 60)], ""),
            rt.runtime(),
        )])
        .await;
    m.run_due().await;
    assert_eq!(synced(&env.drain()), [ev("again", "items", 6, 0)]);

    env.advance(secs(59)).await;
    m.run_due().await;
    assert_eq!(rt.calls(), 3, "not due before its interval");

    env.advance(SECOND).await;
    m.run_due().await;
    assert_eq!(rt.calls(), 6);
    let events = env.drain();
    assert!(synced(&events).is_empty(), "{events:?}");
    assert!(!updates(&events, "again").is_empty());
    assert_eq!(env.store.count_items("again", "items").await.unwrap(), 6);
}

#[tokio::test]
async fn the_fixtures_second_run_keeps_its_six_items_and_announces_nothing() {
    let mut env = env().await;
    let (fixture, runtime) = fixture();
    let m = env
        .start(vec![builtin(
            manifest("fixture", &[("items", 60)], ""),
            runtime,
        )])
        .await;
    m.run_due().await;
    assert_eq!(synced(&env.drain()), [ev("fixture", "items", 6, 0)]);

    env.advance(secs(60)).await;
    m.run_due().await;
    assert_eq!(fixture.calls(), 4);
    let events = env.drain();
    assert!(synced(&events).is_empty(), "{events:?}");
    assert_eq!(env.store.count_items("fixture", "items").await.unwrap(), 6);
    let state = env.store.sync_state("fixture", "items").await.unwrap();
    assert_eq!(state.cursor.as_deref(), Some("3"));
    assert_eq!(state.last_error, None);
}

#[tokio::test]
async fn forever_stops_at_its_second_page_because_the_cursor_did_not_advance() {
    let env = env().await;
    let (fixture, runtime) = fixture();
    let m = env
        .start(vec![builtin(
            manifest("fixture", &[("forever", 60)], ""),
            runtime,
        )])
        .await;
    m.run_due().await;

    assert_eq!(fixture.calls(), 2);
    let s = status(&m, "fixture").await;
    let r = resource(&s, "forever");
    assert_eq!(
        r.last_error.as_deref(),
        Some("the plugin did not advance its cursor")
    );
    assert_eq!(r.next_due_at, Some(env.at(30)));
    let state = env.store.sync_state("fixture", "forever").await.unwrap();
    assert_eq!(state.cursor.as_deref(), Some("again"));
    assert_eq!(state.failures, 1);
}

#[tokio::test]
async fn a_run_stops_after_twenty_pages_and_keeps_its_cursor() {
    let env = env().await;
    let rt = Scripted::new(|req| {
        let n: u32 = req.cursor.as_deref().map_or(0, |c| c.parse().unwrap());
        let next = (n + 1).to_string();
        ok(page(items(n..n + 1), Some(&next), false))
    });
    let m = env
        .start(vec![builtin(
            manifest("endless", &[("items", 300)], ""),
            rt.runtime(),
        )])
        .await;
    m.run_due().await;

    assert_eq!(rt.calls(), 20);
    assert_eq!(env.store.count_items("endless", "items").await.unwrap(), 20);
    let state = env.store.sync_state("endless", "items").await.unwrap();
    assert_eq!(state.cursor.as_deref(), Some("20"));
    assert_eq!(state.failures, 0);
    assert_eq!(state.last_error, None);
    assert_eq!(state.next_due_at, Some(env.at(300)));

    env.advance(secs(299)).await;
    m.run_due().await;
    assert_eq!(rt.calls(), 20);
    env.advance(SECOND).await;
    m.run_due().await;
    assert_eq!(rt.calls(), 40);
    assert_eq!(rt.cursors()[20].as_deref(), Some("20"));
}

#[tokio::test]
async fn a_snapshot_that_spans_runs_deletes_only_what_the_whole_listing_missed() {
    let mut env = env().await;
    let without_first = Arc::new(AtomicBool::new(false));
    // 25 pages of one item, the last done with a complete snapshot.
    let rt = {
        let without_first = without_first.clone();
        Scripted::new(move |req| {
            let n: u32 = req.cursor.as_deref().map_or(0, |c| c.parse().unwrap());
            let upserts = if n == 0 && without_first.load(Ordering::SeqCst) {
                vec![]
            } else {
                items(n..n + 1)
            };
            let next = (n + 1).to_string();
            ok(match n {
                24 => page(upserts, None, true),
                _ => page(upserts, Some(&next), false),
            })
        })
    };
    let m = env
        .start(vec![builtin(
            manifest("big", &[("items", 60)], ""),
            rt.runtime(),
        )])
        .await;
    let store = env.store.clone();
    let count = || store.count_items("big", "items");
    m.run_due().await;
    assert_eq!(count().await.unwrap(), 20);
    env.advance(secs(60)).await;
    m.run_due().await;
    assert_eq!(rt.calls(), 25);
    assert_eq!(count().await.unwrap(), 25, "the first run's items are kept");

    without_first.store(true, Ordering::SeqCst);
    env.drain();
    for _ in 0..2 {
        env.advance(secs(60)).await;
        m.run_due().await;
    }
    assert_eq!(rt.calls(), 50);
    assert_eq!(count().await.unwrap(), 24);
    assert_eq!(synced(&env.drain()), [ev("big", "items", 0, 1)]);
    let ids: Vec<String> = m
        .items("big", "items", limit(200))
        .await
        .unwrap()
        .items
        .into_iter()
        .map(|i| i.id)
        .collect();
    assert!(!ids.contains(&"item-0".to_string()), "{ids:?}");
}

#[tokio::test]
async fn an_oversized_page_stores_nothing_and_records_a_contract_error() {
    let mut env = env().await;
    let (_, runtime) = fixture();
    let m = env
        .start(vec![builtin(
            manifest("fixture", &[("huge", 60)], ""),
            runtime,
        )])
        .await;
    m.run_due().await;

    assert_eq!(env.store.count_items("fixture", "huge").await.unwrap(), 0);
    let s = status(&m, "fixture").await;
    let error = resource(&s, "huge").last_error.clone().unwrap();
    assert!(
        error.starts_with("the plugin broke the contract"),
        "{error}"
    );
    assert_eq!(s.state, PluginState::Ready);
    assert!(synced(&env.drain()).is_empty());
}

#[tokio::test]
async fn an_error_on_page_three_keeps_the_first_two_pages_and_their_cursor() {
    let mut env = env().await;
    let rt = Scripted::new(|req| match req.cursor.as_deref() {
        Some("2") => fail(CallError::Plugin(PluginError::Http {
            message: "502 from upstream".into(),
        })),
        cursor => ok(three_pages(cursor)),
    });
    let m = env
        .start(vec![builtin(
            manifest("flaky", &[("items", 60)], ""),
            rt.runtime(),
        )])
        .await;
    m.run_due().await;

    assert_eq!(rt.calls(), 3);
    assert_eq!(env.store.count_items("flaky", "items").await.unwrap(), 4);
    let state = env.store.sync_state("flaky", "items").await.unwrap();
    assert_eq!(state.cursor.as_deref(), Some("2"));
    assert_eq!(state.failures, 1);
    assert_eq!(state.last_error.as_deref(), Some("http: 502 from upstream"));
    assert_eq!(synced(&env.drain()), [ev("flaky", "items", 4, 0)]);

    // The retry starts from the stored cursor.
    env.advance(secs(30)).await;
    m.run_due().await;
    assert_eq!(rt.cursors()[3].as_deref(), Some("2"));
}

#[tokio::test]
async fn backoff_doubles_from_thirty_seconds_and_caps_at_thirty_minutes() {
    let env = env().await;
    let rt = Scripted::new(|_| fail(other("down")));
    let m = env
        .start(vec![builtin(
            manifest("down", &[("items", 60)], ""),
            rt.runtime(),
        )])
        .await;
    m.run_due().await;
    assert_eq!(rt.calls(), 1);

    let delays = [30, 60, 120, 240, 480, 960, 1800, 1800, 1800];
    for (i, delay) in delays.into_iter().enumerate() {
        let state = env.store.sync_state("down", "items").await.unwrap();
        assert_eq!(state.failures, i as u32 + 1);
        assert_eq!(
            state.next_due_at,
            Some(env.now() + TimeDelta::seconds(delay)),
            "failure {}",
            i + 1
        );
        assert_eq!(state.last_error.as_deref(), Some("down"));

        env.advance(secs(delay as u64) - SECOND).await;
        m.run_due().await;
        assert_eq!(rt.calls(), i + 1, "ran early after failure {}", i + 1);
        env.advance(SECOND).await;
        m.run_due().await;
        assert_eq!(rt.calls(), i + 2, "did not run after failure {}", i + 1);
    }
}

#[tokio::test]
async fn a_rate_limit_waits_for_the_longer_of_retry_after_and_the_interval() {
    let env = env().await;
    let (short, short_rt) = fixture();
    let (long, long_rt) = fixture();
    let m = env
        .start(vec![
            builtin(manifest("rate-short", &[("rate", 60)], ""), short_rt),
            builtin(manifest("rate-long", &[("rate", 300)], ""), long_rt),
        ])
        .await;
    m.run_due().await;
    assert_eq!((short.calls(), long.calls()), (1, 1));

    for (id, due) in [("rate-short", 120), ("rate-long", 300)] {
        let s = status(&m, id).await;
        assert_eq!(s.state, PluginState::Ready, "{id}");
        let r = resource(&s, "rate");
        assert_eq!(r.next_due_at, Some(env.at(due)), "{id}");
        let error = r.last_error.as_deref().unwrap();
        assert!(error.starts_with("rate limited"), "{error}");
        let state = env.store.sync_state(id, "rate").await.unwrap();
        assert_eq!(state.failures, 0, "{id}");
    }

    env.advance(secs(119)).await;
    m.run_due().await;
    assert_eq!((short.calls(), long.calls()), (1, 1));
    env.advance(SECOND).await;
    m.run_due().await;
    assert_eq!((short.calls(), long.calls()), (2, 1));
    env.advance(secs(179)).await;
    m.run_due().await;
    assert_eq!(long.calls(), 1);
    env.advance(SECOND).await;
    m.run_due().await;
    assert_eq!(long.calls(), 2);
}

#[tokio::test]
async fn an_auth_error_needs_auth_and_stops_runs_until_the_settings_change() {
    let env = env().await;
    let (fixture, runtime) = fixture();
    let m = env
        .start(vec![builtin(
            manifest("fixture", &[("auth", 60)], ""),
            runtime,
        )])
        .await;
    m.run_due().await;
    assert_eq!(fixture.calls(), 1);
    assert_eq!(
        status(&m, "fixture").await.state,
        PluginState::NeedsAuth {
            missing: vec![],
            message: "the token was rejected".into()
        }
    );

    env.advance(secs(3600)).await;
    m.run_due().await;
    assert_eq!(fixture.calls(), 1, "no retry while it needs auth");

    let s = m.set_settings("fixture", json!({})).await.unwrap();
    assert_eq!(s.state, PluginState::Ready);
    m.run_due().await;
    assert_eq!(fixture.calls(), 2, "settings changed: due at once");
    assert!(matches!(
        status(&m, "fixture").await.state,
        PluginState::NeedsAuth { .. }
    ));

    m.sync_now("fixture", "auth").await.unwrap();
    m.run_due().await;
    assert_eq!(fixture.calls(), 3, "sync_now retries");

    m.set_enabled("fixture", true).await.unwrap();
    m.run_due().await;
    assert_eq!(fixture.calls(), 4, "enabling retries");
}

#[tokio::test]
async fn a_settings_error_from_the_plugin_needs_settings_until_they_change() {
    let env = env().await;
    let rt = Scripted::new(|_| {
        fail(CallError::Plugin(PluginError::Settings {
            message: "repository acme/x not found".into(),
        }))
    });
    let m = env
        .start(vec![builtin(
            manifest("picky", &[("items", 60)], ""),
            rt.runtime(),
        )])
        .await;
    m.run_due().await;
    assert_eq!(
        status(&m, "picky").await.state,
        PluginState::NeedsSettings {
            message: "repository acme/x not found".into()
        }
    );
    env.advance(secs(600)).await;
    m.run_due().await;
    assert_eq!(rt.calls(), 1);
    match m.sync_now("picky", "items").await {
        Err(ManagerError::InvalidSettings(message)) => {
            assert_eq!(message, "repository acme/x not found")
        }
        other => panic!("expected InvalidSettings, got {other:?}"),
    }
    m.set_settings("picky", json!({})).await.unwrap();
    m.run_due().await;
    assert_eq!(rt.calls(), 2);
}

#[tokio::test]
async fn a_missing_secret_needs_auth_naming_it_and_the_plugin_is_not_called() {
    let mut env = env().await;
    let extra = "[[secrets]]\nkey = \"token\"\nlabel = \"Token\"\n\
                 [[secrets]]\nkey = \"other\"\nlabel = \"Other\"\n";
    let rt = Scripted::new(|req| ok(three_pages(req.cursor.as_deref())));
    let m = env
        .start_with(
            vec![builtin(
                manifest("signed", &[("items", 60)], extra),
                rt.runtime(),
            )],
            secrets(&[("signed", "other", "s3cr3t-value")]),
        )
        .await;
    m.run_due().await;

    assert_eq!(rt.calls(), 0);
    let s = status(&m, "signed").await;
    match &s.state {
        PluginState::NeedsAuth { missing, message } => {
            assert_eq!(missing, &["token".to_string()]);
            assert_eq!(message, "token: nothing is configured for it");
        }
        other => panic!("expected NeedsAuth, got {other:?}"),
    }
    assert_eq!(s.secrets, ["token", "other"]);
    // The last event says so too, and that nothing syncs any more.
    let events = env.drain();
    let last = *updates(&events, "signed").last().expect("a PluginUpdated");
    assert_eq!(last.state, s.state);
    assert!(!resource(last, "items").syncing, "{last:?}");

    // `sync_now` asks again, and ends the same way.
    m.sync_now("signed", "items").await.unwrap();
    m.run_due().await;
    assert_eq!(rt.calls(), 0);
    let events = env.drain();
    let last = *updates(&events, "signed").last().expect("a PluginUpdated");
    assert!(matches!(last.state, PluginState::NeedsAuth { .. }));
    assert!(!resource(last, "items").syncing, "{last:?}");
    m.shutdown().await;

    // A source that fails counts every key as missing; its error is not shown.
    let m = env
        .start_with(
            vec![builtin(
                manifest("signed", &[("items", 60)], extra),
                rt.runtime(),
            )],
            Arc::new(BrokenSecrets),
        )
        .await;
    m.run_due().await;
    assert_eq!(rt.calls(), 0);
    match status(&m, "signed").await.state {
        PluginState::NeedsAuth { missing, message } => {
            assert_eq!(missing, ["token", "other"]);
            assert_eq!(
                message,
                "token: it could not be resolved; other: it could not be resolved"
            );
        }
        other => panic!("expected NeedsAuth, got {other:?}"),
    }
    m.shutdown().await;

    // With every secret present the plugin runs.
    let m = env
        .start_with(
            vec![builtin(
                manifest("signed", &[("items", 60)], extra),
                rt.runtime(),
            )],
            secrets(&[
                ("signed", "token", "s3cr3t-value"),
                ("signed", "other", "s3cr3t-value"),
            ]),
        )
        .await;
    m.run_due().await;
    assert_eq!(rt.calls(), 3);
    assert_eq!(status(&m, "signed").await.state, PluginState::Ready);
}

#[tokio::test]
async fn the_missing_secrets_message_is_capped_too() {
    let mut env = env().await;
    let keys: Vec<String> = (0..30)
        .map(|n| format!("k{n:02}{}", "a".repeat(61)))
        .collect();
    let extra: String = keys
        .iter()
        .map(|k| format!("[[secrets]]\nkey = \"{k}\"\nlabel = \"Key\"\n"))
        .collect();
    let rt = Scripted::new(|_| ok(page(vec![], None, true)));
    let m = env
        .start(vec![builtin(
            manifest("many", &[("items", 60)], &extra),
            rt.runtime(),
        )])
        .await;
    m.run_due().await;
    assert_eq!(rt.calls(), 0);
    let events = env.drain();
    let last = *updates(&events, "many").last().expect("a PluginUpdated");
    for state in [&status(&m, "many").await.state, &last.state] {
        let PluginState::NeedsAuth { missing, message } = state else {
            panic!("expected NeedsAuth, got {state:?}");
        };
        assert_eq!(missing, &keys);
        assert!(message.len() <= 1024, "{} bytes", message.len());
        assert!(message.ends_with('…'), "{message}");
    }
}

#[tokio::test]
async fn no_secret_value_reaches_a_status_or_an_event() {
    let mut env = env().await;
    let extra = "[[secrets]]\nkey = \"token\"\nlabel = \"Token\"\n";
    let rt = Scripted::new(|req| match req.cursor.as_deref() {
        Some("2") => fail(CallError::Plugin(PluginError::Auth {
            message: "rejected".into(),
        })),
        cursor => ok(three_pages(cursor)),
    });
    let m = env
        .start_with(
            vec![builtin(
                manifest("signed", &[("items", 60)], extra),
                rt.runtime(),
            )],
            secrets(&[("signed", "token", "s3cr3t-value")]),
        )
        .await;
    m.run_due().await;
    m.set_settings("signed", json!({})).await.unwrap();
    m.run_due().await;
    let mut text = serde_json::to_string(&m.list().await).unwrap();
    for e in env.drain() {
        text.push_str(&serde_json::to_string(&e).unwrap());
    }
    assert!(text.contains("rejected"));
    assert!(!text.contains("s3cr3t"), "{text}");
}

// ---------------------------------------------------------------------------
// Messages

#[tokio::test]
async fn messages_are_capped_at_one_kib_and_carry_no_control_characters() {
    let env = env().await;
    let long = format!("bad\nline\u{1b}[31m\u{202e}{}", "é".repeat(3000));
    let message = long.clone();
    let rt = Scripted::new(move |_| {
        fail(CallError::Plugin(PluginError::Auth {
            message: message.clone(),
        }))
    });
    let m = env
        .start(vec![builtin(
            manifest("loud", &[("items", 60)], ""),
            rt.runtime(),
        )])
        .await;
    m.run_due().await;

    let s = status(&m, "loud").await;
    let PluginState::NeedsAuth { message, .. } = &s.state else {
        panic!("expected NeedsAuth, got {:?}", s.state);
    };
    let error = resource(&s, "items").last_error.clone().unwrap();
    for text in [message.as_str(), error.as_str()] {
        assert!(text.len() <= 1024, "{} bytes", text.len());
        assert!(text.ends_with('…'), "{text}");
        assert!(!text.chars().any(|c| c.is_control()), "{text:?}");
        assert!(!text.contains('\u{202e}'), "{text:?}");
    }
    assert!(message.starts_with("bad line [31m"), "{message}");
    let stored = env.store.sync_state("loud", "items").await.unwrap();
    assert_eq!(stored.last_error.as_deref(), Some(error.as_str()));
}

// ---------------------------------------------------------------------------
// Failures of the runtime

#[tokio::test]
async fn linked_and_wasm_timeouts_only_back_off_without_failing_the_plugin() {
    let env = env().await;
    let linked = Scripted::with_mode(HostMode::InProcess, |_| fail(CallError::Timeout));
    let wasm = Scripted::with_mode(HostMode::Wasm, |_| fail(CallError::Timeout));
    let m = env
        .start(vec![
            builtin(manifest("linked", &[("items", 60)], ""), linked.runtime()),
            builtin(manifest("sandboxed", &[("items", 60)], ""), wasm.runtime()),
        ])
        .await;
    m.run_due().await;

    for id in ["linked", "sandboxed"] {
        let s = status(&m, id).await;
        assert_eq!(s.state, PluginState::Ready, "{id}");
        let r = resource(&s, "items");
        assert_eq!(r.last_error.as_deref(), Some("the plugin call timed out"));
        assert_eq!(r.next_due_at, Some(env.at(30)));
    }

    env.advance(secs(30)).await;
    m.run_due().await;
    assert_eq!((linked.calls(), wasm.calls()), (2, 2));
}

#[tokio::test]
async fn crashes_in_linked_and_wasm_runtimes_only_back_off_without_failing_the_plugin() {
    let env = env().await;
    let crash = || {
        fail(CallError::Crashed {
            message: "boom".into(),
        })
    };
    let wasm = Scripted::with_mode(HostMode::Wasm, move |_| crash());
    let linked = Scripted::new(move |_| crash());
    let m = env
        .start(vec![
            builtin(manifest("sandboxed", &[("items", 60)], ""), wasm.runtime()),
            builtin(manifest("linked", &[("items", 60)], ""), linked.runtime()),
        ])
        .await;
    m.run_due().await;

    for id in ["sandboxed", "linked"] {
        let s = status(&m, id).await;
        assert_eq!(s.state, PluginState::Ready, "{id}");
        let r = resource(&s, "items");
        assert_eq!(r.last_error.as_deref(), Some("the plugin crashed: boom"));
        assert_eq!(r.next_due_at, Some(env.at(30)));
    }
    env.advance(secs(30)).await;
    m.run_due().await;
    assert_eq!((wasm.calls(), linked.calls()), (2, 2));
}

#[tokio::test]
async fn a_plugin_that_failed_to_load_is_listed_and_never_runs() {
    let env = env().await;
    let m = env
        .start(vec![LoadedPlugin {
            manifest: manifest("broken", &[("items", 60)], ""),
            origin: Origin::Installed,
            backend: Err("cannot load:\nbad module".into()),
            icons: Vec::new(),
            notes: Vec::new(),
        }])
        .await;
    m.set_enabled("broken", true).await.unwrap();
    m.run_due().await;
    let s = status(&m, "broken").await;
    assert_eq!(
        s.state,
        PluginState::LoadFailed {
            message: "cannot load: bad module".into()
        }
    );
    assert!(s.enabled);
    assert!(!s.builtin);
    assert!(matches!(
        m.sync_now("broken", "items").await,
        Err(ManagerError::Disabled)
    ));
}

async fn panics() -> Result<SyncPage, CallError> {
    panic!("scripted panic")
}

#[tokio::test]
async fn a_plugin_that_panics_does_not_stop_the_others_schedule() {
    let env = env().await;
    let panicky = Scripted::new(|_| Box::pin(panics()));
    let steady = Scripted::new(|_| ok(page(items(0..1), None, true)));
    let m = env
        .start(vec![
            builtin(manifest("panicky", &[("items", 60)], ""), panicky.runtime()),
            builtin(manifest("steady", &[("items", 60)], ""), steady.runtime()),
        ])
        .await;

    // Driven by the manager's own scheduler: each round's run is seen done
    // before `run_due` is called, which then only waits for the panicking
    // plugin's run to end, so the clock never moves under a store query.
    for round in 0..4u64 {
        let expected = Some(env.now());
        until_status(&m, "steady", "steady ran", |s| {
            let r = resource(s, "items");
            r.last_ok_at == expected && !r.syncing
        })
        .await;
        assert_eq!(steady.calls(), round as usize + 1);
        m.run_due().await;
        if round < 3 {
            env.advance(secs(60) + TICK).await;
        }
    }
    until_status(&m, "panicky", "the panic is recorded", |s| {
        let r = resource(s, "items");
        !r.syncing && r.last_error.as_deref() == Some("the sync panicked: scripted panic")
    })
    .await;
    assert_eq!(steady.calls(), 4);
    assert!(panicky.calls() >= 2, "the panicking plugin is retried");
    assert_eq!(status(&m, "panicky").await.state, PluginState::Ready);
    m.shutdown().await;
}

#[tokio::test]
async fn a_plugin_that_panics_with_a_formatted_string_withholds_the_message() {
    let env = env().await;
    let panicky = Scripted::new(|_| {
        Box::pin(async {
            let secret = "sk-formatted-panic-secret-1234";
            panic!("secret leaked in panic: {secret}");
        })
    });
    let m = env
        .start(vec![builtin(
            manifest("panicky-dynamic", &[("items", 60)], ""),
            panicky.runtime(),
        )])
        .await;

    until_status(
        &m,
        "panicky-dynamic",
        "the withheld panic is recorded",
        |s| {
            let r = resource(s, "items");
            !r.syncing && r.last_error.is_some()
        },
    )
    .await;

    let s = status(&m, "panicky-dynamic").await;
    let err = resource(&s, "items").last_error.as_deref().unwrap();
    assert_eq!(err, "the sync panicked: (message withheld)");
    assert!(!err.contains("sk-formatted-panic-secret-1234"));
    m.shutdown().await;
}

// ---------------------------------------------------------------------------
// Start: configuration, upgrades and restarts

#[tokio::test]
async fn start_creates_the_configuration_with_defaults_and_origin() {
    let env = env().await;
    let extra =
        "[[settings]]\nkey = \"org\"\nlabel = \"Org\"\nkind = \"text\"\ndefault = \"acme\"\n\
                 [[settings]]\nkey = \"repos\"\nlabel = \"Repos\"\nkind = \"list\"\n";
    let rt = Scripted::new(|_| ok(page(vec![], None, true)));
    let m = env
        .start(vec![
            builtin(manifest("shipped", &[("items", 60)], extra), rt.runtime()),
            installed(manifest("added", &[("items", 60)], extra), rt.runtime()),
        ])
        .await;
    assert_eq!(
        env.store.plugin_config("shipped").await.unwrap(),
        Some(PluginConfig {
            enabled: true,
            settings: json!({"org": "acme"})
        })
    );
    assert!(
        !env.store
            .plugin_config("added")
            .await
            .unwrap()
            .unwrap()
            .enabled
    );
    assert_eq!(m.settings("shipped").await.unwrap(), json!({"org": "acme"}));

    let list = m.list().await;
    assert_eq!(
        list.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(),
        ["added", "shipped"]
    );
    let s = &list[1];
    assert!(s.builtin && s.enabled);
    assert_eq!(s.name, "Test shipped");
    assert_eq!(s.version, "1.0.0");
    assert_eq!(s.host, "in-process");
    assert_eq!(s.hosts, ["api.example.com"]);
    assert_eq!(
        s.settings
            .iter()
            .map(|f| (f.key.as_str(), f.kind.as_str(), f.required))
            .collect::<Vec<_>>(),
        [("org", "text", false), ("repos", "list", false)]
    );
    assert_eq!(resource(s, "items").label, "Label items");
    assert_eq!(list[0].state, PluginState::Disabled);
    assert!(m.get("nope").await.is_none());

    // An existing configuration is kept.
    m.set_settings("shipped", json!({"org": "other"}))
        .await
        .unwrap();
    m.set_enabled("shipped", false).await.unwrap();
    m.shutdown().await;
    let m = env
        .start(vec![builtin(
            manifest("shipped", &[("items", 60)], extra),
            rt.runtime(),
        )])
        .await;
    assert_eq!(
        m.settings("shipped").await.unwrap(),
        json!({"org": "other"})
    );
    assert_eq!(status(&m, "shipped").await.state, PluginState::Disabled);
}

/// A store in a file, so a test can reach its rows with raw SQL.
struct FileStore {
    _dir: tempfile::TempDir,
    db: PathBuf,
    store: Store,
}

async fn file_store() -> FileStore {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("s.db");
    let store = Store::open(&db).await.unwrap();
    FileStore {
        _dir: dir,
        db,
        store,
    }
}

impl FileStore {
    async fn connect(&self) -> sqlx::SqliteConnection {
        use sqlx::ConnectOptions;
        sqlx::sqlite::SqliteConnectOptions::new()
            .filename(&self.db)
            .connect()
            .await
            .unwrap()
    }

    async fn exec(&self, sql: &'static str) {
        use sqlx::Connection;
        let mut conn = self.connect().await;
        sqlx::query(sql).execute(&mut conn).await.unwrap();
        conn.close().await.unwrap();
    }

    async fn cache_exec(&self, sql: &'static str) {
        use sqlx::{ConnectOptions, Connection};
        let mut conn = sqlx::sqlite::SqliteConnectOptions::new()
            .filename(Store::cache_db_path(&self.db))
            .connect()
            .await
            .unwrap();
        sqlx::query(sql).execute(&mut conn).await.unwrap();
        conn.close().await.unwrap();
    }

    /// How many items of `resource` of `id` hold a row of `field`.
    async fn items_holding(&self, id: &str, resource: &str, field: &str) -> i64 {
        use sqlx::{ConnectOptions, Connection};
        let mut conn = sqlx::sqlite::SqliteConnectOptions::new()
            .filename(Store::cache_db_path(&self.db))
            .connect()
            .await
            .unwrap_or_else(|e| panic!("cannot open the cache: {e}"));
        let (n,): (i64,) = sqlx::query_as(
            "SELECT COUNT(DISTINCT item_id) FROM resource_item_values \
             WHERE plugin_id = ? AND resource = ? AND field = ?",
        )
        .bind(id)
        .bind(resource)
        .bind(field)
        .fetch_one(&mut conn)
        .await
        .unwrap_or_else(|e| panic!("cannot count the items: {e}"));
        conn.close()
            .await
            .unwrap_or_else(|e| panic!("cannot close the cache: {e}"));
        n
    }

    /// The raw `settings_json` of `id`.
    async fn settings_json(&self, id: &str) -> String {
        use sqlx::Connection;
        let mut conn = self.connect().await;
        let (text,): (String,) =
            sqlx::query_as("SELECT settings_json FROM plugin_config WHERE plugin_id = ?")
                .bind(id)
                .fetch_one(&mut conn)
                .await
                .unwrap();
        conn.close().await.unwrap();
        text
    }

    async fn start(
        &self,
        bus: &EventBus,
        plugins: Vec<LoadedPlugin>,
    ) -> Result<PluginManager, ManagerError> {
        PluginManager::start(
            self.store.clone(),
            bus.clone(),
            no_secrets(),
            plugins,
            ManagerConfig::default(),
        )
        .await
    }
}

const GARBLED: &str = "GARBLED{";

fn unreadable() -> PluginState {
    PluginState::LoadFailed {
        message: "this plugin's stored state could not be read".into(),
    }
}

/// The daemon's own log lines (sqlx's debug lines quote the tests' raw SQL).
fn daemon_log_lines() -> Vec<String> {
    logs()
        .text()
        .lines()
        .filter(|l| l.contains("smithagents_server"))
        .map(str::to_owned)
        .collect()
}

#[tokio::test]
async fn an_unreadable_plugin_is_load_failed_until_enabling_starts_it_afresh() {
    logs();
    let fs = file_store().await;
    for id in ["kept-ok", "garbled"] {
        let config = PluginConfig {
            enabled: true,
            settings: json!({}),
        };
        fs.store.set_plugin_config(id, &config).await.unwrap();
    }
    fs.exec("UPDATE plugin_config SET settings_json = 'GARBLED{' WHERE plugin_id = 'garbled'")
        .await;
    let bus = EventBus::new(1024);
    let mut events = bus.subscribe(None).unwrap().live;
    let kept = Scripted::new(|req| ok(three_pages(req.cursor.as_deref())));
    let garbled = Scripted::new(|req| ok(three_pages(req.cursor.as_deref())));
    let org = "[[settings]]\nkey = \"org\"\nlabel = \"Org\"\nkind = \"text\"\ndefault = \"acme\"\n";
    let m = fs
        .start(
            &bus,
            vec![
                builtin(manifest("kept-ok", &[("items", 60)], ""), kept.runtime()),
                builtin(
                    manifest("garbled", &[("items", 60)], org),
                    garbled.runtime(),
                ),
            ],
        )
        .await
        .expect("startup continues");
    m.run_due().await;
    let mut answers = vec![];

    let s = status(&m, "garbled").await;
    assert_eq!(s.state, unreadable());
    assert!(!s.enabled);
    assert_eq!(m.settings("garbled").await.unwrap(), json!({"org": "acme"}));
    assert!(matches!(
        m.sync_now("garbled", "items").await,
        Err(ManagerError::Disabled)
    ));
    assert_eq!(status(&m, "kept-ok").await.state, PluginState::Ready);
    assert_eq!(fs.store.count_items("kept-ok", "items").await.unwrap(), 6);
    assert_eq!((kept.calls(), garbled.calls()), (3, 0));

    // Disabling is accepted and writes nothing.
    let s = m.set_enabled("garbled", false).await.unwrap();
    assert_eq!((s.state.clone(), s.enabled), (unreadable(), false));
    answers.push(serde_json::to_string(&s).unwrap());
    assert_eq!(fs.settings_json("garbled").await, GARBLED);

    // Enabling replaces the rows: enabled, the manifest's defaults, no sync
    // state; then it runs like a newly found plugin.
    let s = m.set_enabled("garbled", true).await.unwrap();
    assert_eq!((s.state.clone(), s.enabled), (PluginState::Ready, true));
    answers.push(serde_json::to_string(&s).unwrap());
    assert_eq!(
        fs.store.plugin_config("garbled").await.unwrap(),
        Some(PluginConfig {
            enabled: true,
            settings: json!({"org": "acme"})
        })
    );
    m.run_due().await;
    assert_eq!(garbled.calls(), 3);
    assert_eq!(fs.store.count_items("garbled", "items").await.unwrap(), 6);
    assert_eq!(status(&m, "garbled").await.state, PluginState::Ready);
    answers.push(m.settings("garbled").await.unwrap().to_string());
    m.shutdown().await;

    // The old text reached no answer, event or log line of the daemon.
    let mut published = vec![];
    while let Ok(e) = events.try_recv() {
        published.push(e.kind);
    }
    let text = said(&m.list().await, &published) + &answers.concat();
    assert!(!text.contains(GARBLED), "{text}");
    let lines = daemon_log_lines();
    let garbled_lines: Vec<_> = lines
        .iter()
        .filter(|l| l.contains("plugin=garbled"))
        .collect();
    assert!(
        garbled_lines
            .iter()
            .any(|l| l.contains("ERROR") && l.contains("stored state could not be read")),
        "{garbled_lines:?}"
    );
    assert!(
        garbled_lines
            .iter()
            .any(|l| l.contains("WARN")
                && l.contains("replaced the plugin's unreadable stored state")),
        "{garbled_lines:?}"
    );
    assert!(lines.iter().all(|l| !l.contains(GARBLED)), "{lines:?}");
}

#[tokio::test]
async fn new_settings_repair_an_unreadable_plugin_and_keep_its_items() {
    logs();
    let fs = file_store().await;
    let store = &fs.store;
    // An installed plugin halfway through a listing, then a sync row whose
    // failure count does not decode.
    let config = PluginConfig {
        enabled: true,
        settings: json!({"note": "old"}),
    };
    store.set_plugin_config("mended", &config).await.unwrap();
    store
        .apply_page(
            "mended",
            "items",
            "l0",
            &page(items(0..2), Some("c1"), false),
            Utc::now(),
            Some("l0"),
            true,
            &manifest("mended", &[("items", 60)], ""),
        )
        .await
        .unwrap();
    fs.cache_exec("UPDATE resource_sync SET failures = 'many' WHERE plugin_id = 'mended'")
        .await;
    let rt = Scripted::new(|req| ok(three_pages(req.cursor.as_deref())));
    let note = "[[settings]]\nkey = \"note\"\nlabel = \"Note\"\nkind = \"text\"\n";
    let m = fs
        .start(
            &EventBus::new(64),
            vec![installed(
                manifest("mended", &[("items", 60)], note),
                rt.runtime(),
            )],
        )
        .await
        .expect("startup continues");
    assert_eq!(status(&m, "mended").await.state, unreadable());
    assert!(matches!(
        m.set_settings("mended", json!({"note": 5})).await,
        Err(ManagerError::InvalidSettings(_))
    ));
    assert_eq!(status(&m, "mended").await.state, unreadable());

    let s = m
        .set_settings("mended", json!({"note": "new"}))
        .await
        .unwrap();
    // An installed plugin starts disabled.
    assert_eq!((s.state.clone(), s.enabled), (PluginState::Disabled, false));
    assert_eq!(m.settings("mended").await.unwrap(), json!({"note": "new"}));
    assert_eq!(
        store.plugin_config("mended").await.unwrap(),
        Some(PluginConfig {
            enabled: false,
            settings: json!({"note": "new"})
        })
    );
    let sync = store.sync_state("mended", "items").await.unwrap();
    assert_eq!(
        (sync.cursor, sync.listing_id, sync.failures),
        (None, None, 0)
    );
    // The items stay until a listing reconciles them.
    assert_eq!(store.count_items("mended", "items").await.unwrap(), 2);

    m.set_enabled("mended", true).await.unwrap();
    m.run_due().await;
    assert_eq!(rt.requests()[0].cursor, None);
    assert_eq!(rt.calls(), 3);
    assert_eq!(status(&m, "mended").await.state, PluginState::Ready);
    // The complete listing from no cursor removed `item-0`, which it lacked.
    assert_eq!(store.count_items("mended", "items").await.unwrap(), 6);
    m.shutdown().await;
    let lines = daemon_log_lines();
    assert!(
        lines.iter().any(|l| l.contains("WARN")
            && l.contains("plugin=mended")
            && l.contains("replaced the plugin's unreadable stored state")),
        "{lines:?}"
    );
}

#[tokio::test]
async fn a_store_error_that_is_not_an_undecodable_row_still_fails_the_start() {
    let fs = file_store().await;
    // Creating the default configuration fails: the database refuses it.
    fs.exec(
        "CREATE TRIGGER no_config BEFORE INSERT ON plugin_config WHEN NEW.plugin_id = 'blocked' \
         BEGIN SELECT RAISE(ABORT, 'no config'); END",
    )
    .await;
    let rt = Scripted::new(|_| ok(page(vec![], None, true)));
    let err = fs
        .start(
            &EventBus::new(64),
            vec![
                builtin(manifest("blocked", &[("items", 60)], ""), rt.runtime()),
                builtin(manifest("fine", &[("items", 60)], ""), rt.runtime()),
            ],
        )
        .await
        .err()
        .expect("the start fails");
    assert!(
        matches!(
            err,
            ManagerError::Store(StoreError::Sqlx(sqlx::Error::Database(_)))
        ),
        "{err:?}"
    );
}

#[tokio::test]
async fn a_resource_removed_from_the_manifest_loses_its_items_at_the_next_start() {
    let env = env().await;
    let rt = Scripted::new(|_| ok(page(items(0..2), None, true)));
    let m = env
        .start(vec![builtin(
            manifest("shrinks", &[("kept", 60), ("dropped", 60)], ""),
            rt.runtime(),
        )])
        .await;
    m.run_due().await;
    assert_eq!(
        env.store.count_items("shrinks", "dropped").await.unwrap(),
        2
    );
    m.shutdown().await;

    let m = env
        .start(vec![builtin(
            manifest("shrinks", &[("kept", 60)], ""),
            rt.runtime(),
        )])
        .await;
    assert_eq!(
        env.store.count_items("shrinks", "dropped").await.unwrap(),
        0
    );
    assert_eq!(env.store.count_items("shrinks", "kept").await.unwrap(), 2);
    assert_eq!(
        env.store.known_resources("shrinks").await.unwrap(),
        ["kept"]
    );
    assert_eq!(
        status(&m, "shrinks")
            .await
            .resources
            .iter()
            .map(|r| r.kind.as_str())
            .collect::<Vec<_>>(),
        ["kept"]
    );
    assert!(matches!(
        m.items("shrinks", "dropped", limit(10)).await,
        Err(ManagerError::UnknownResource)
    ));
}

#[tokio::test]
async fn settings_that_no_longer_validate_need_settings_and_nothing_runs() {
    let env = env().await;
    let v1 = "[[settings]]\nkey = \"org\"\nlabel = \"Org\"\nkind = \"text\"\n";
    let v2 = "[[settings]]\nkey = \"repos\"\nlabel = \"Repos\"\nkind = \"list\"\nrequired = true\n";
    let rt = Scripted::new(|_| ok(page(vec![], None, true)));
    let m = env
        .start(vec![builtin(
            manifest("upgraded", &[("items", 60)], v1),
            rt.runtime(),
        )])
        .await;
    m.set_settings("upgraded", json!({"org": "acme"}))
        .await
        .unwrap();
    m.run_due().await;
    let ran = rt.calls();
    assert!(ran >= 1);
    m.shutdown().await;

    let m = env
        .start(vec![builtin(
            manifest("upgraded", &[("items", 60)], v2),
            rt.runtime(),
        )])
        .await;
    let PluginState::NeedsSettings { message } = status(&m, "upgraded").await.state else {
        panic!("expected NeedsSettings");
    };
    assert_eq!(message, "unknown setting \"org\"");
    assert_eq!(
        m.settings("upgraded").await.unwrap(),
        json!({"org": "acme"})
    );

    env.advance(secs(3600)).await;
    m.run_due().await;
    match m.sync_now("upgraded", "items").await {
        Err(ManagerError::InvalidSettings(message)) => {
            assert_eq!(message, "unknown setting \"org\"")
        }
        other => panic!("expected InvalidSettings, got {other:?}"),
    }
    m.run_due().await;
    assert_eq!(
        rt.calls(),
        ran,
        "never called with settings that do not validate"
    );

    let s = m
        .set_settings("upgraded", json!({"repos": ["acme/x"]}))
        .await
        .unwrap();
    assert_eq!(s.state, PluginState::Ready);
    m.run_due().await;
    assert_eq!(rt.calls(), ran + 1);
    assert_eq!(rt.requests()[ran].settings, json!({"repos": ["acme/x"]}));
}

#[tokio::test]
async fn invalid_settings_are_refused_and_change_nothing() {
    let env = env().await;
    let extra =
        "[[settings]]\nkey = \"repos\"\nlabel = \"Repos\"\nkind = \"list\"\nrequired = true\n";
    let rt = Scripted::new(|_| ok(page(vec![], None, true)));
    let m = env
        .start(vec![builtin(
            manifest("strict", &[("items", 60)], extra),
            rt.runtime(),
        )])
        .await;
    m.set_settings("strict", json!({"repos": ["a/b"]}))
        .await
        .unwrap();
    m.run_due().await;
    let before = status(&m, "strict").await;

    for (bad, why) in [
        (
            json!({"repos": "a/b"}),
            "setting \"repos\" must be of kind List",
        ),
        (json!([1]), "settings must be an object"),
        (json!({}), "missing required setting \"repos\""),
        (json!({"repos": [], "x": 1}), "unknown setting \"x\""),
    ] {
        match m.set_settings("strict", bad).await {
            Err(ManagerError::InvalidSettings(message)) => assert_eq!(message, why),
            other => panic!("expected InvalidSettings, got {other:?}"),
        }
    }
    assert_eq!(
        m.settings("strict").await.unwrap(),
        json!({"repos": ["a/b"]})
    );
    assert_eq!(
        env.store
            .plugin_config("strict")
            .await
            .unwrap()
            .unwrap()
            .settings,
        json!({"repos": ["a/b"]})
    );
    assert_eq!(status(&m, "strict").await, before);
    assert!(matches!(
        m.set_settings("nope", json!({})).await,
        Err(ManagerError::UnknownPlugin)
    ));
    assert!(matches!(
        m.settings("nope").await,
        Err(ManagerError::UnknownPlugin)
    ));
}

#[tokio::test]
async fn a_restarted_manager_resumes_from_the_stored_cursor() {
    let env = env().await;
    let gate = Arc::new(Semaphore::new(0));
    let watch = DropWatch::default();
    let first = {
        let (gate, watch) = (gate.clone(), watch.clone());
        Scripted::new(move |req| match req.cursor.as_deref() {
            None => ok(three_pages(None)),
            cursor => gated(&gate, &watch, three_pages(cursor)),
        })
    };
    let m = env
        .start(vec![builtin(
            manifest("resumes", &[("items", 60)], ""),
            first.runtime(),
        )])
        .await;
    until("page 2 is asked for", || first.calls() == 2).await;
    shut_down(&env, &m).await;
    assert!(!watch.dropped(), "shutdown cancelled a call");
    assert_eq!(env.store.count_items("resumes", "items").await.unwrap(), 2);

    let second = Scripted::new(|req| ok(three_pages(req.cursor.as_deref())));
    let m = env
        .start(vec![builtin(
            manifest("resumes", &[("items", 60)], ""),
            second.runtime(),
        )])
        .await;
    m.run_due().await;
    assert_eq!(second.cursors(), [Some("1".to_string()), Some("2".into())]);
    // The listing resumed with its stored id: it saw its start, and every
    // item, so its complete snapshot removes nothing.
    assert_eq!(env.store.count_items("resumes", "items").await.unwrap(), 6);
}

#[tokio::test]
async fn a_listing_resumed_after_a_restart_deletes_what_disappeared_upstream() {
    let mut env = env().await;
    let gone = Arc::new(AtomicBool::new(false));
    // Three pages; once `gone` is set, item-3 no longer exists upstream.
    let listing = {
        let gone = gone.clone();
        move |cursor: Option<&str>| {
            let mut p = three_pages(cursor);
            if gone.load(Ordering::SeqCst) {
                p.upserts.retain(|i| i.id != "item-3");
            }
            p
        }
    };
    let gate = Arc::new(Semaphore::new(0));
    let watch = DropWatch::default();
    let first = {
        let (gate, watch, gone, listing) =
            (gate.clone(), watch.clone(), gone.clone(), listing.clone());
        Scripted::new(move |req| {
            let p = listing(req.cursor.as_deref());
            // The second listing stops in page 2's call.
            if gone.load(Ordering::SeqCst) && req.cursor.as_deref() == Some("1") {
                gated(&gate, &watch, p)
            } else {
                ok(p)
            }
        })
    };
    let m = env
        .start(vec![builtin(
            manifest("resumes", &[("items", 60)], ""),
            first.runtime(),
        )])
        .await;
    m.run_due().await;
    assert_eq!(env.store.count_items("resumes", "items").await.unwrap(), 6);

    gone.store(true, Ordering::SeqCst);
    env.advance(secs(60) + TICK).await;
    until("page 2 of the second listing is asked for", || {
        first.calls() == 5
    })
    .await;
    shut_down(&env, &m).await;
    let state = env.store.sync_state("resumes", "items").await.unwrap();
    assert_eq!(state.cursor.as_deref(), Some("1"));
    assert!(state.listing_id.is_some() && state.listing_from_start);

    let second = Scripted::new(move |req| ok(listing(req.cursor.as_deref())));
    env.drain();
    let m = env
        .start(vec![builtin(
            manifest("resumes", &[("items", 60)], ""),
            second.runtime(),
        )])
        .await;
    m.run_due().await;
    assert_eq!(second.cursors(), [Some("1".to_string()), Some("2".into())]);
    let ids: Vec<String> = m
        .items("resumes", "items", limit(50))
        .await
        .unwrap()
        .items
        .into_iter()
        .map(|i| i.id)
        .collect();
    assert_eq!(ids, ["item-1", "item-2", "item-4", "item-5", "item-6"]);
    assert_eq!(synced(&env.drain()), [ev("resumes", "items", 0, 1)]);
}

// ---------------------------------------------------------------------------
// Scheduling, enabling, sync_now and shutdown

#[tokio::test]
async fn sync_now_while_the_resource_syncs_is_busy_and_queues_another_resource() {
    let env = env().await;
    // One permit: the first run of `slow` passes, its second waits.
    let gate = Arc::new(Semaphore::new(1));
    let watch = DropWatch::default();
    let rt = {
        let (gate, watch) = (gate.clone(), watch.clone());
        Scripted::new(move |req| match req.resource.as_str() {
            "slow" => gated(&gate, &watch, page(items(0..1), None, true)),
            _ => ok(page(items(0..1), None, true)),
        })
    };
    let count = |kind: &str| rt.requests().iter().filter(|r| r.resource == kind).count();
    let m = env
        .start(vec![builtin(
            manifest("busy", &[("slow", 60), ("quick", 3600)], ""),
            rt.runtime(),
        )])
        .await;
    m.run_due().await;
    assert_eq!((count("slow"), count("quick")), (1, 1));

    env.advance(secs(60) + TICK).await;
    until("slow is called again", || count("slow") == 2).await;
    assert!(matches!(
        m.sync_now("busy", "slow").await,
        Err(ManagerError::Busy)
    ));
    assert!(resource(&status(&m, "busy").await, "slow").syncing);
    // Not due for an hour: only the request makes it run.
    m.sync_now("busy", "quick").await.unwrap();
    assert!(matches!(
        m.sync_now("busy", "nope").await,
        Err(ManagerError::UnknownResource)
    ));
    assert!(matches!(
        m.sync_now("nope", "slow").await,
        Err(ManagerError::UnknownPlugin)
    ));

    gate.add_permits(1);
    within("the gated runs to end", m.run_due()).await;
    assert_eq!((count("slow"), count("quick")), (2, 2));
    assert!(!watch.dropped());
}

#[tokio::test]
async fn a_disabled_plugin_never_runs_and_sync_now_is_refused() {
    let mut env = env().await;
    let rt = Scripted::new(|_| ok(page(items(0..1), None, true)));
    let m = env
        .start(vec![installed(
            manifest("optin", &[("items", 60)], ""),
            rt.runtime(),
        )])
        .await;
    m.run_due().await;
    assert_eq!(rt.calls(), 0);
    assert!(matches!(
        m.sync_now("optin", "items").await,
        Err(ManagerError::Disabled)
    ));
    let s = status(&m, "optin").await;
    assert_eq!(s.state, PluginState::Disabled);
    assert!(!s.enabled);

    let s = m.set_enabled("optin", true).await.unwrap();
    assert_eq!(s.state, PluginState::Ready);
    assert!(s.enabled);
    assert!(
        env.store
            .plugin_config("optin")
            .await
            .unwrap()
            .unwrap()
            .enabled
    );
    assert!(!updates(&env.drain(), "optin").is_empty());
    m.run_due().await;
    assert_eq!(rt.calls(), 1);

    m.set_enabled("optin", false).await.unwrap();
    env.advance(secs(600)).await;
    m.run_due().await;
    assert_eq!(rt.calls(), 1);
    assert!(matches!(
        m.set_enabled("nope", true).await,
        Err(ManagerError::UnknownPlugin)
    ));
}

#[tokio::test]
async fn disabling_mid_run_lets_the_call_finish_and_skips_the_remaining_pages() {
    let env = env().await;
    let gate = Arc::new(Semaphore::new(0));
    let watch = DropWatch::default();
    let rt = {
        let (gate, watch) = (gate.clone(), watch.clone());
        Scripted::new(move |req| gated(&gate, &watch, three_pages(req.cursor.as_deref())))
    };
    let m = env
        .start(vec![builtin(
            manifest("paged", &[("items", 60)], ""),
            rt.runtime(),
        )])
        .await;
    until("page 1 is asked for", || rt.calls() == 1).await;
    m.set_enabled("paged", false).await.unwrap();
    gate.add_permits(10);
    within("the gated runs to end", m.run_due()).await;

    assert!(!watch.dropped());
    assert_eq!(watch.finished(), 1);
    assert_eq!(rt.calls(), 1, "no page after the plugin was disabled");
    assert_eq!(env.store.count_items("paged", "items").await.unwrap(), 2);
    assert_eq!(
        env.store
            .sync_state("paged", "items")
            .await
            .unwrap()
            .cursor
            .as_deref(),
        Some("1")
    );
    assert!(!resource(&status(&m, "paged").await, "items").syncing);
}

#[tokio::test]
async fn new_settings_mid_run_stop_its_pages_and_run_again_with_them() {
    let env = env().await;
    let extra = "[[settings]]\nkey = \"org\"\nlabel = \"Org\"\nkind = \"text\"\n";
    let gate = Arc::new(Semaphore::new(0));
    let watch = DropWatch::default();
    let rt = {
        let (gate, watch) = (gate.clone(), watch.clone());
        Scripted::new(move |req| gated(&gate, &watch, three_pages(req.cursor.as_deref())))
    };
    let m = env
        .start(vec![builtin(
            manifest("tuned", &[("items", 60)], extra),
            rt.runtime(),
        )])
        .await;
    until("page 1 is asked for", || rt.calls() == 1).await;
    m.set_settings("tuned", json!({"org": "new"}))
        .await
        .unwrap();
    gate.add_permits(10);
    within("the gated runs to end", m.run_due()).await;

    let requests = rt.requests();
    assert_eq!(requests[0].settings, json!({}));
    assert!(requests.len() > 1, "ran again at once");
    assert_eq!(requests[1].settings, json!({"org": "new"}));
    assert_eq!(requests[1].cursor.as_deref(), Some("1"));
    assert!(!watch.dropped());
}

#[tokio::test]
async fn a_queued_sync_now_starts_through_the_scheduler_when_the_running_resource_ends() {
    let env = env().await;
    // Two permits: `slow` and `mid` fill the plugin's two slots, while `quick` waits.
    let gate = Arc::new(Semaphore::new(2));
    let watch = DropWatch::default();
    let rt = {
        let (gate, watch) = (gate.clone(), watch.clone());
        Scripted::new(move |req| match req.resource.as_str() {
            "slow" | "mid" => gated(&gate, &watch, page(items(0..1), None, true)),
            _ => ok(page(items(0..1), None, true)),
        })
    };
    let count = |kind: &str| rt.requests().iter().filter(|r| r.resource == kind).count();
    let m = env
        .start(vec![builtin(
            manifest("queued", &[("slow", 60), ("mid", 60), ("quick", 3600)], ""),
            rt.runtime(),
        )])
        .await;
    m.run_due().await;
    assert_eq!((count("slow"), count("mid"), count("quick")), (1, 1, 1));

    // From here on only the scheduler task starts runs.
    env.advance(secs(60) + TICK).await;
    until("slow and mid are both called again", || {
        count("slow") == 2 && count("mid") == 2
    })
    .await;
    m.sync_now("queued", "quick").await.unwrap();
    for _ in 0..1000 {
        tokio::task::yield_now().await;
    }
    assert_eq!(count("quick"), 1, "waits for a running slot on the plugin");
    gate.add_permits(2);
    let now = Some(env.now());
    until_status(&m, "queued", "quick ran again", |s| {
        let r = resource(s, "quick");
        r.last_ok_at == now && !r.syncing
    })
    .await;
    assert_eq!((count("slow"), count("mid"), count("quick")), (2, 2, 2));
    assert!(!watch.dropped());
}

#[tokio::test]
async fn sync_now_after_shutdown_is_refused() {
    let env = env().await;
    let rt = Scripted::new(|_| ok(page(vec![], None, true)));
    let m = env
        .start(vec![builtin(
            manifest("closing", &[("items", 60)], ""),
            rt.runtime(),
        )])
        .await;
    m.run_due().await;
    m.shutdown().await;
    assert!(matches!(
        m.sync_now("closing", "items").await,
        Err(ManagerError::Disabled)
    ));
}

#[tokio::test]
async fn a_run_given_up_while_queued_ends_its_syncing_state() {
    let mut env = env().await;
    let gate = Arc::new(Semaphore::new(0));
    let mut runtimes = vec![];
    let mut plugins = vec![];
    for n in 0..9 {
        let gate = gate.clone();
        let rt = Scripted::new(move |_| {
            let gate = gate.clone();
            Box::pin(async move {
                gate.acquire().await.unwrap().forget();
                Ok(page(vec![], None, true))
            })
        });
        plugins.push(builtin(
            manifest(&format!("queue-{n}"), &[("items", 60)], ""),
            rt.runtime(),
        ));
        runtimes.push(rt);
    }
    let m = env.start(plugins).await;
    until("eight calls are in flight", || {
        runtimes.iter().filter(|rt| rt.calls() == 1).count() == 8
    })
    .await;
    let waiting = runtimes.iter().position(|rt| rt.calls() == 0).unwrap();
    let id = format!("queue-{waiting}");
    assert!(resource(&status(&m, &id).await, "items").syncing);

    m.set_enabled(&id, false).await.unwrap();
    gate.add_permits(9);
    within("the gated runs to end", m.run_due()).await;
    assert_eq!(runtimes[waiting].calls(), 0);
    let events = env.drain();
    let last = *updates(&events, &id).last().expect("a PluginUpdated");
    assert_eq!(last.state, PluginState::Disabled);
    assert!(!resource(last, "items").syncing, "{last:?}");
}

#[tokio::test]
async fn at_most_eight_runs_at_once() {
    let env = env().await;
    let gate = Arc::new(Semaphore::new(0));
    let current = Arc::new(AtomicUsize::new(0));
    let peak = Arc::new(AtomicUsize::new(0));
    let entered = Arc::new(AtomicUsize::new(0));
    let mut plugins = vec![];
    for n in 0..9 {
        let (gate, current, peak, entered) =
            (gate.clone(), current.clone(), peak.clone(), entered.clone());
        let rt = Scripted::new(move |_| {
            let (gate, current, peak) = (gate.clone(), current.clone(), peak.clone());
            entered.fetch_add(1, Ordering::SeqCst);
            Box::pin(async move {
                let now = current.fetch_add(1, Ordering::SeqCst) + 1;
                peak.fetch_max(now, Ordering::SeqCst);
                gate.acquire().await.unwrap().forget();
                current.fetch_sub(1, Ordering::SeqCst);
                Ok(page(vec![], None, true))
            })
        });
        plugins.push(builtin(
            manifest(&format!("gate-{n}"), &[("items", 60)], ""),
            rt.runtime(),
        ));
    }
    let m = env.start(plugins).await;
    let pass = tokio::spawn({
        let m = m.clone();
        async move { m.run_due().await }
    });
    until("eight calls are in flight", || {
        current.load(Ordering::SeqCst) == 8
    })
    .await;
    for _ in 0..1000 {
        tokio::task::yield_now().await;
    }
    assert_eq!(entered.load(Ordering::SeqCst), 8, "a ninth call started");

    gate.add_permits(9);
    within("the pass to end", pass).await.unwrap();
    assert_eq!(entered.load(Ordering::SeqCst), 9);
    assert_eq!(peak.load(Ordering::SeqCst), 8);
}

/// Calls `shutdown` and moves the clock until it returns; returns how long it took.
async fn shut_down(env: &Env, m: &PluginManager) -> Duration {
    let started = Instant::now();
    let task = tokio::spawn({
        let m = m.clone();
        async move { m.shutdown().await }
    });
    for _ in 0..100 {
        for _ in 0..100 {
            tokio::task::yield_now().await;
        }
        if task.is_finished() {
            task.await.unwrap();
            return started.elapsed();
        }
        env.advance(SECOND / 2).await;
    }
    panic!("shutdown did not return");
}

#[tokio::test]
async fn shutdown_returns_while_a_run_sleeps_and_leaves_its_call_running() {
    let env = env().await;
    let watch = DropWatch::default();
    let rt = {
        let watch = watch.clone();
        Scripted::new(move |_| {
            let guard = watch.guard();
            Box::pin(async move {
                tokio::time::sleep(secs(3600)).await;
                guard.done();
                Ok(page(items(0..1), None, true))
            })
        })
    };
    let m = env
        .start(vec![builtin(
            manifest("sleepy", &[("items", 60)], ""),
            rt.runtime(),
        )])
        .await;
    until("the call starts", || rt.calls() == 1).await;

    let took = shut_down(&env, &m).await;
    assert!(took >= secs(5) && took <= secs(6), "{took:?}");
    assert!(!watch.dropped(), "shutdown cancelled the call");
    assert_eq!(watch.finished(), 0);

    // The detached run still finishes its call; nothing new is scheduled.
    env.advance(secs(3600)).await;
    until("the call finishes", || watch.finished() == 1).await;
    m.run_due().await;
    assert_eq!(rt.calls(), 1);
}

#[tokio::test]
async fn items_are_read_through_the_manager() {
    let env = env().await;
    let (_, runtime) = fixture();
    let m = env
        .start(vec![builtin(
            manifest("fixture", &[("items", 60)], ""),
            runtime,
        )])
        .await;
    m.run_due().await;
    let first = m.items("fixture", "items", limit(4)).await.unwrap();
    assert_eq!(first.items.len(), 4);
    let rest = m
        .items(
            "fixture",
            "items",
            ItemsRequest {
                after: first.next.clone(),
                ..limit(4)
            },
        )
        .await
        .unwrap();
    assert_eq!(rest.items.len(), 2);
    assert_eq!(rest.next, None);
    let found = m
        .items(
            "fixture",
            "items",
            ItemsRequest {
                q: Some("item-3".into()),
                ..limit(10)
            },
        )
        .await
        .unwrap();
    assert_eq!(found.items.len(), 1);
    assert!(matches!(
        m.items(
            "fixture",
            "items",
            ItemsRequest {
                after: Some("zz".into()),
                ..limit(4)
            }
        )
        .await,
        Err(ManagerError::Store(StoreError::BadCursor))
    ));
    assert!(matches!(
        m.items("nope", "items", limit(4)).await,
        Err(ManagerError::UnknownPlugin)
    ));
    assert!(matches!(
        m.items("fixture", "nope", limit(4)).await,
        Err(ManagerError::UnknownResource)
    ));
}

// ---------------------------------------------------------------------------
// Declared fields
//
// The plugin is the typed test fixture: its `issue` sorts by `comments` and
// `created_at`, filters on every field but `home` and `plain`, and has
// `repository` as its parent; `repository` declares no fields.

fn typed_manifest() -> Manifest {
    Manifest::parse(include_str!(
        "../../plugin-protocol/tests/fixtures/typed.toml"
    ))
    .unwrap()
}

/// The fingerprint of the typed fixture's `issue`.
fn issue_fingerprint() -> String {
    typed_manifest().resource("issue").unwrap().fingerprint()
}

/// The typed fixture's plugin as it was before it declared any field.
fn untyped_manifest() -> Manifest {
    manifest(
        "typed",
        &[("repository", 60), ("branch", 60), ("issue", 60)],
        "",
    )
}

fn issue(id: &str, fields: serde_json::Value) -> Item {
    Item::new(id, format!("Issue {id}")).with_fields(fields)
}

/// The four issues of the typed fixture's table, none with an `updated_at`.
fn fixture_issues() -> Vec<Item> {
    vec![
        issue(
            "a",
            json!({"status": "open", "labels": ["bug"], "private": true, "comments": 0,
                   "summary": "Crash on save", "created_at": "2026-01-10T00:00:00Z",
                   "repository": "r1"}),
        ),
        issue(
            "b",
            json!({"status": "closed", "labels": ["ui", "bug"], "private": false, "comments": 5,
                   "summary": "typo", "created_at": "2026-03-10T00:00:00Z", "repository": "r2"}),
        ),
        issue(
            "c",
            json!({"status": "triaged-by-robot", "labels": [], "private": false, "comments": 12,
                   "summary": "crash at start", "created_at": "2026-03-10T00:00:00Z",
                   "repository": "r2"}),
        ),
        issue(
            "d",
            json!({"status": "open", "labels": ["ui"], "repository": "r1"}),
        ),
    ]
}

/// The fixture's issues on two pages, `a` and `b` (cursor "1") then `c` and
/// `d` (cursor "2"), then a done page with none; every other resource is
/// one empty, done page.
fn typed_pages(req: &SyncRequest) -> SyncPage {
    if req.resource != "issue" {
        return page(vec![], None, true);
    }
    let issues = fixture_issues();
    match req.cursor.as_deref() {
        None => page(issues[..2].to_vec(), Some("1"), false),
        Some("1") => page(issues[2..].to_vec(), Some("2"), false),
        _ => page(vec![], None, true),
    }
}

/// The fixture's issues on one done page, and every other resource empty.
fn typed_listing(req: &SyncRequest, issues: Vec<Item>) -> SyncPage {
    match req.resource.as_str() {
        "issue" => page(issues, None, true),
        _ => page(vec![], None, true),
    }
}

/// Two pages a run: a run of [`typed_pages`] stops with the cursor "2".
fn two_pages_a_run() -> ManagerConfig {
    ManagerConfig {
        pages_per_run: 2,
        ..ManagerConfig::default()
    }
}

/// [`typed_pages`], each reply held until `gate` gives a permit.
fn gated_pages(gate: &Arc<Semaphore>) -> Arc<Scripted> {
    let (gate, watch) = (gate.clone(), DropWatch::default());
    Scripted::new(move |req| gated(&gate, &watch, typed_pages(&req)))
}

/// The cursors the plugin was asked for `issue` with, in order.
fn issue_cursors(rt: &Scripted) -> Vec<Option<String>> {
    rt.requests()
        .into_iter()
        .filter(|r| r.resource == "issue")
        .map(|r| r.cursor)
        .collect()
}

/// The ids of one page of the typed plugin's `issue`, as `req` asks.
async fn issue_ids(m: &PluginManager, req: ItemsRequest) -> Vec<String> {
    m.items("typed", "issue", req)
        .await
        .unwrap()
        .items
        .into_iter()
        .map(|i| i.id)
        .collect()
}

/// Up to 50 items sorted by `sort`.
fn sorted(sort: &str) -> ItemsRequest {
    ItemsRequest {
        sort: Some(sort.into()),
        ..limit(50)
    }
}

/// Up to 50 items that `filter` selects.
fn filtered(filter: serde_json::Value) -> ItemsRequest {
    ItemsRequest {
        filter: Some(filter),
        ..limit(50)
    }
}

/// Up to 50 items whose parent is `parent`.
fn children_of(parent: &str) -> ItemsRequest {
    ItemsRequest {
        parent: Some(parent.into()),
        ..limit(50)
    }
}

/// A linked plugin that answers every `issue` request with one page, and
/// any other resource with an empty, done page.
struct OnePage(SyncPage);

impl Plugin for OnePage {
    fn sync(&self, _: &dyn HostApi, req: SyncRequest) -> Result<SyncPage, PluginError> {
        Ok(match req.resource.as_str() {
            "issue" => self.0.clone(),
            _ => page(vec![], None, true),
        })
    }
}

#[tokio::test]
async fn a_page_with_a_value_of_the_wrong_type_fails_the_run_and_stores_nothing() {
    let env = env().await;
    let issues = vec![
        issue("good", json!({"comments": 3})),
        issue("bad", json!({"comments": "many"})),
    ];
    let runtime = LinkedRuntime::new(Arc::new(OnePage(page(issues, None, true))), secs(60));
    let m = env
        .start(vec![builtin(typed_manifest(), Arc::new(runtime))])
        .await;
    m.run_due().await;

    let s = status(&m, "typed").await;
    let r = resource(&s, "issue");
    assert_eq!(r.item_count, 0);
    let error = r.last_error.as_deref().unwrap();
    assert!(
        error.contains("comments") && error.contains("number"),
        "{error}"
    );
    // As after any other failure the plugin reports: it backs off.
    assert_eq!(r.next_due_at, Some(env.at(30)));
    assert_eq!(
        env.store
            .sync_state("typed", "issue")
            .await
            .unwrap()
            .failures,
        1
    );
    assert_eq!(s.state, PluginState::Ready);
}

#[tokio::test]
async fn the_error_of_a_refused_page_is_cleaned_and_capped() {
    let env = env().await;
    // An id of almost 4 KiB, the most the contract allows, with a line
    // break, an escape sequence and a bidi override.
    let mut bad = issue(
        &format!("bad\nline\u{1b}[31m\u{202e}{}", "é".repeat(2000)),
        json!({"comments": "many"}),
    );
    bad.title = "Bad".into();
    let rt = Scripted::new(move |req| ok(typed_listing(&req, vec![bad.clone()])));
    let m = env
        .start(vec![builtin(typed_manifest(), rt.runtime())])
        .await;
    m.run_due().await;

    let s = status(&m, "typed").await;
    let error = resource(&s, "issue").last_error.clone().unwrap();
    assert!(error.starts_with("item \"bad"), "{error}");
    assert!(error.len() <= 1024, "{} bytes", error.len());
    assert!(error.ends_with('…'), "{error}");
    assert!(!error.chars().any(char::is_control), "{error:?}");
    assert!(!error.contains('\u{202e}'), "{error:?}");
    let stored = env.store.sync_state("typed", "issue").await.unwrap();
    assert_eq!(stored.last_error.as_deref(), Some(error.as_str()));
}

#[tokio::test]
async fn a_refused_page_deletes_nothing_and_is_asked_for_again() {
    let env = env().await;
    let rt = Scripted::new(|req| {
        ok(match (req.resource.as_str(), req.cursor.as_deref()) {
            ("issue", None) => page(vec![issue("old", json!({}))], Some("1"), false),
            // It deletes `old`, and its second item's `created_at` is no time.
            ("issue", Some("1")) => page(
                vec![
                    issue("good", json!({})),
                    issue("bad", json!({"created_at": "yesterday"})),
                ],
                Some("2"),
                false,
            )
            .with_deletes(vec!["old".into()]),
            _ => page(vec![], None, true),
        })
    });
    let m = env
        .start(vec![builtin(typed_manifest(), rt.runtime())])
        .await;
    m.run_due().await;

    assert_eq!(issue_ids(&m, limit(50)).await, ["old"]);
    let state = env.store.sync_state("typed", "issue").await.unwrap();
    assert_eq!(state.cursor.as_deref(), Some("1"));
    assert_eq!(state.failures, 1);
    let error = state.last_error.unwrap();
    assert!(
        error.contains("bad") && error.contains("created_at") && error.contains("datetime"),
        "{error}"
    );

    // The retry asks for the refused page again.
    env.advance(secs(30)).await;
    m.run_due().await;
    assert_eq!(
        issue_cursors(&rt),
        [None, Some("1".into()), Some("1".into())]
    );
    assert_eq!(issue_ids(&m, limit(50)).await, ["old"]);
}

#[tokio::test]
async fn a_changed_declaration_restarts_the_listing_and_rebuilds_the_values() {
    // Review Focus 1: a plugin gains typed fields while untyped items are
    // stored. Its untyped version stores the four issues and stops with a
    // cursor.
    let env = env().await;
    let untyped = Scripted::new(|req| ok(typed_pages(&req)));
    let m = env
        .start_cfg(
            vec![builtin(untyped_manifest(), untyped.runtime())],
            no_secrets(),
            two_pages_a_run(),
        )
        .await;
    m.run_due().await;
    let before = env.store.sync_state("typed", "issue").await.unwrap();
    assert_eq!(
        (before.cursor.as_deref(), before.schema.as_deref()),
        (Some("2"), None)
    );
    m.shutdown().await;

    // Its typed version answers nothing until the gate opens, so what
    // follows sees only what the start did.
    let gate = Arc::new(Semaphore::new(0));
    let typed = gated_pages(&gate);
    let m = env
        .start_cfg(
            vec![builtin(typed_manifest(), typed.runtime())],
            no_secrets(),
            two_pages_a_run(),
        )
        .await;
    let state = env.store.sync_state("typed", "issue").await.unwrap();
    assert_eq!(state.cursor, None);
    assert_eq!(state.listing_id, None);
    assert_eq!(state.schema.as_deref(), Some(issue_fingerprint().as_str()));
    assert!(state.next_due_at.unwrap() <= env.now());
    // The stored issues sort and filter by their values already.
    assert_eq!(
        issue_ids(&m, sorted("comments:desc")).await,
        ["c", "b", "a", "d"]
    );
    assert_eq!(
        issue_ids(&m, filtered(json!({"status": ["open"]}))).await,
        ["a", "d"]
    );

    // And the listing starts again from the beginning.
    gate.add_permits(100);
    within("the gated runs to end", m.run_due()).await;
    assert_eq!(issue_cursors(&typed), [None, Some("1".into())]);
}

#[tokio::test]
async fn an_unchanged_declaration_restarts_nothing() {
    let env = env().await;
    let rt = Scripted::new(|req| ok(typed_pages(&req)));
    let start = || {
        env.start_cfg(
            vec![builtin(typed_manifest(), rt.runtime())],
            no_secrets(),
            two_pages_a_run(),
        )
    };
    let m = start().await;
    m.run_due().await;
    let stored = env.store.sync_state("typed", "issue").await.unwrap();
    assert_eq!(stored.cursor.as_deref(), Some("2"));
    assert_eq!(stored.schema.as_deref(), Some(issue_fingerprint().as_str()));
    m.shutdown().await;

    let m = start().await;
    assert_eq!(
        env.store.sync_state("typed", "issue").await.unwrap(),
        stored
    );
    // When it is due, the listing goes on from the stored cursor.
    env.advance(secs(60)).await;
    m.run_due().await;
    assert_eq!(
        issue_cursors(&rt),
        [None, Some("1".into()), Some("2".into())]
    );
}

#[tokio::test]
async fn an_untyped_resource_without_a_stored_fingerprint_keeps_its_listing() {
    // As a daemon from before fingerprints left it: halfway through a
    // listing, and no fingerprint stored.
    let env = env().await;
    let older = || manifest("older", &[("items", 60)], "");
    env.store
        .apply_page(
            "older",
            "items",
            "l0",
            &page(items(1..3), Some("1"), false),
            env.now(),
            Some("l0"),
            true,
            &older(),
        )
        .await
        .unwrap();
    let gate = Arc::new(Semaphore::new(0));
    let rt = {
        let (gate, watch) = (gate.clone(), DropWatch::default());
        Scripted::new(move |req| gated(&gate, &watch, three_pages(req.cursor.as_deref())))
    };
    let m = env.start(vec![builtin(older(), rt.runtime())]).await;

    let state = env.store.sync_state("older", "items").await.unwrap();
    assert_eq!(
        (
            state.cursor.as_deref(),
            state.listing_id.as_deref(),
            state.schema
        ),
        (Some("1"), Some("l0"), None)
    );
    gate.add_permits(100);
    within("the gated runs to end", m.run_due()).await;
    assert_eq!(rt.cursors()[0].as_deref(), Some("1"));
}

#[tokio::test]
async fn a_failed_rebuild_keeps_the_stored_fingerprint_and_the_next_start_tries_again() {
    logs();
    let fs = file_store().await;
    let env = env_on(fs.store.clone());
    let untyped = Scripted::new(|req| ok(typed_pages(&req)));
    let m = env
        .start_cfg(
            vec![builtin(untyped_manifest(), untyped.runtime())],
            no_secrets(),
            two_pages_a_run(),
        )
        .await;
    m.run_due().await;
    m.shutdown().await;
    let stored = env.store.sync_state("typed", "issue").await.unwrap();

    // The database refuses every value row, so the rebuild of `issue` fails.
    fs.cache_exec(
        "CREATE TRIGGER refuse_values BEFORE INSERT ON resource_item_values \
         BEGIN SELECT RAISE(ABORT, 'refused for a test'); END",
    )
    .await;
    let typed = Scripted::new(|req| ok(typed_pages(&req)));
    let m = env
        .start_cfg(
            vec![builtin(typed_manifest(), typed.runtime())],
            no_secrets(),
            two_pages_a_run(),
        )
        .await;
    // The start goes on, and `issue` keeps its listing and its fingerprint.
    assert_eq!(status(&m, "typed").await.state, PluginState::Ready);
    assert_eq!(
        env.store.sync_state("typed", "issue").await.unwrap(),
        stored
    );
    let lines = daemon_log_lines();
    assert!(
        lines.iter().any(|l| l.contains("ERROR")
            && l.contains("plugin=typed")
            && l.contains("resource=issue")
            && l.contains("rebuild")),
        "{lines:?}"
    );
    m.shutdown().await;

    // Once the database takes value rows again, the next start rebuilds
    // them and restarts the listing.
    fs.cache_exec("DROP TRIGGER refuse_values").await;
    let gate = Arc::new(Semaphore::new(0));
    let again = gated_pages(&gate);
    let m = env
        .start_cfg(
            vec![builtin(typed_manifest(), again.runtime())],
            no_secrets(),
            two_pages_a_run(),
        )
        .await;
    let state = env.store.sync_state("typed", "issue").await.unwrap();
    assert_eq!(
        (state.cursor, state.schema),
        (None, Some(issue_fingerprint()))
    );
    assert_eq!(
        issue_ids(&m, sorted("comments:desc")).await,
        ["c", "b", "a", "d"]
    );
    gate.add_permits(100);
    within("the gated runs to end", m.run_due()).await;
    assert_eq!(issue_cursors(&again), [None, Some("1".into())]);
}

// ---------------------------------------------------------------------------
// Overrides
//
// This daemon's overrides of a plugin's vocabulary are stored in its state
// database and read at a start. The label `Sekrit Risk` and the values
// `sekrit-high` and `sekrit-low` are sentinels: no line of the daemon's log
// may hold "sekrit".

/// The stored fingerprint of the typed fixture's `issue`, as daemons stored it
/// before overrides (a literal, so a change of its form is seen).
const ISSUE_FINGERPRINT: &str = r#"[{"key":"comments","type":"number","sortable":true,"filterable":true},{"key":"created_at","type":"datetime","sortable":true,"filterable":true},{"key":"home","type":"link"},{"key":"labels","type":"tags","filterable":true},{"key":"plain","type":"text"},{"key":"private","type":"bool","filterable":true},{"key":"repository","type":"ref","filterable":true,"to":"repository","parent":true},{"key":"status","type":"enum","filterable":true},{"key":"summary","type":"text","filterable":true}]"#;

/// An added `enum` field with the `health` role.
const RISK: &str = r#"{"resources":[{"kind":"issue","fields":[{"key":"risk","label":"Sekrit Risk","type":"enum","role":"health"}]}]}"#;

/// What `RISK` adds to the stored schema of `issue`.
const RISK_OVERLAY: &str = r#"[{"key":"risk","type":"enum","filterable":true}]"#;

/// What `GET` says of `RISK` on the typed fixture's `issue` (Decision 4).
const RISK_NOTE: &str =
    r#"resource "issue" field "risk": matches no query by shape: its values carry no tone"#;

/// [`typed_pages`], with `risk` on issue `a` and `b`.
fn risky_pages(req: &SyncRequest) -> SyncPage {
    let mut page = typed_pages(req);
    for item in &mut page.upserts {
        let risk = match item.id.as_str() {
            "a" => "sekrit-high",
            "b" => "sekrit-low",
            _ => continue,
        };
        if let Some(fields) = item.fields.as_object_mut() {
            fields.insert("risk".into(), json!(risk));
        }
    }
    page
}

/// The stored schema of the typed `issue` with `RISK_OVERLAY`.
fn issue_schema_with_risk() -> String {
    format!("{ISSUE_FINGERPRINT}\n{RISK_OVERLAY}")
}

/// What a failed rebuild of `issue`'s values leaves stored: the plugin's own
/// fingerprint, and a mark no set of overrides produces.
fn issue_schema_unfinished() -> String {
    format!("{ISSUE_FINGERPRINT}\n!")
}

/// Starts the typed plugin, which answers nothing until `gate` gives a permit.
async fn start_typed_gated(env: &Env, gate: &Arc<Semaphore>) -> PluginManager {
    env.start_cfg(
        vec![builtin(typed_manifest(), gated_pages(gate).runtime())],
        no_secrets(),
        two_pages_a_run(),
    )
    .await
}

#[tokio::test]
async fn a_plugin_without_overrides_keeps_its_stored_fingerprint() {
    // Review Focus 1: the literal, not `issue_fingerprint()`, so a change of form is seen.
    let env = env().await;
    let rt = Scripted::new(|req| ok(typed_pages(&req)));
    let m = env
        .start_cfg(
            vec![builtin(typed_manifest(), rt.runtime())],
            no_secrets(),
            two_pages_a_run(),
        )
        .await;
    m.run_due().await;
    assert_eq!(
        env.store
            .sync_state("typed", "issue")
            .await
            .unwrap()
            .schema
            .as_deref(),
        Some(ISSUE_FINGERPRINT)
    );
    assert_eq!(
        m.vocabulary("typed").unwrap(),
        PluginVocabulary {
            overrides: VocabularyOverrides::default(),
            not_honoured: vec![],
            notes: vec![]
        }
    );
    assert!(matches!(
        m.vocabulary("nope"),
        Err(ManagerError::UnknownPlugin)
    ));
}

#[tokio::test]
async fn a_start_after_an_override_change_rebuilds_the_values_and_keeps_the_listing() {
    // Review Focus 1. Two pages stored, the cursor "2"; then overrides are written while the
    // daemon is stopped (as after a PUT whose rebuild did not finish).
    logs();
    let env = env().await;
    let rt = Scripted::new(|req| ok(risky_pages(&req)));
    let m = env
        .start_cfg(
            vec![builtin(typed_manifest(), rt.runtime())],
            no_secrets(),
            two_pages_a_run(),
        )
        .await;
    m.run_due().await;
    m.shutdown().await;
    let before = env.store.sync_state("typed", "issue").await.unwrap();
    assert_eq!(before.cursor.as_deref(), Some("2"));
    env.store
        .set_plugin_vocabulary("typed", Some(RISK), env.now())
        .await
        .unwrap();

    let gate = Arc::new(Semaphore::new(0));
    let m = start_typed_gated(&env, &gate).await;
    let after = env.store.sync_state("typed", "issue").await.unwrap();
    assert_eq!(
        after.schema.as_deref(),
        Some(issue_schema_with_risk().as_str())
    );
    assert_eq!(
        (after.cursor, after.listing_id, after.next_due_at),
        (before.cursor, before.listing_id, before.next_due_at)
    );
    assert_eq!(
        env.store
            .distinct_values("typed", "issue", "risk", 10)
            .await
            .unwrap(),
        (
            vec!["sekrit-high".to_string(), "sekrit-low".to_string()],
            false
        )
    );
    let v = m.vocabulary("typed").unwrap();
    assert_eq!(v.overrides, serde_json::from_str(RISK).unwrap());
    // Decision 4: said, not refused.
    assert_eq!(
        (v.not_honoured, v.notes),
        (vec![], vec![RISK_NOTE.to_string()])
    );
    let lines = daemon_log_lines();
    assert!(
        lines.iter().any(|l| l.contains("plugin=typed")
            && l.contains("resource=issue")
            && l.contains("kept its listing")),
        "{lines:?}"
    );
    // The label and the values are sentinels: no other line of the log can hold "sekrit".
    assert!(
        !lines.iter().any(|l| l.to_lowercase().contains("sekrit")),
        "{lines:?}"
    );
}

#[tokio::test]
async fn a_changed_plugin_declaration_under_overrides_still_lists_again() {
    // The untyped version stores the issues with a cursor; the typed version starts with RISK
    // stored. The plugin's own fingerprint changed, so the listing restarts, and the schema holds
    // the overlay.
    let env = env().await;
    let untyped = Scripted::new(|req| ok(risky_pages(&req)));
    let m = env
        .start_cfg(
            vec![builtin(untyped_manifest(), untyped.runtime())],
            no_secrets(),
            two_pages_a_run(),
        )
        .await;
    m.run_due().await;
    m.shutdown().await;
    let before = env.store.sync_state("typed", "issue").await.unwrap();
    assert_eq!(before.cursor.as_deref(), Some("2"));
    env.store
        .set_plugin_vocabulary("typed", Some(RISK), env.now())
        .await
        .unwrap();

    let gate = Arc::new(Semaphore::new(0));
    let _m = start_typed_gated(&env, &gate).await;
    let state = env.store.sync_state("typed", "issue").await.unwrap();
    assert_eq!(state.cursor, None);
    assert_eq!(state.listing_id, None);
    assert_eq!(
        state.schema.as_deref(),
        Some(issue_schema_with_risk().as_str())
    );
    // The stored values of the added field are rebuilt already.
    assert_eq!(
        env.store
            .distinct_values("typed", "issue", "risk", 10)
            .await
            .unwrap()
            .0,
        ["sekrit-high", "sekrit-low"]
    );
}

#[tokio::test]
async fn a_start_skips_overrides_that_no_longer_fit_and_says_which() {
    // Review Focus 4: a resource the plugin no longer declares, a field whose manifest gives a
    // role, and one entry that fits.
    logs();
    let env = env().await;
    let stored = r#"{"resources":[{"kind":"gone","fields":[{"key":"team","label":"Team","type":"text"}]},{"kind":"issue","fields":[{"key":"plain","role":"body"},{"key":"team","label":"Team","type":"text"}]}]}"#;
    env.store
        .set_plugin_vocabulary("typed", Some(stored), env.now())
        .await
        .unwrap();
    let gate = Arc::new(Semaphore::new(0));
    let m = start_typed_gated(&env, &gate).await;
    let v = m.vocabulary("typed").unwrap();
    // Kept whole.
    assert_eq!(v.overrides, serde_json::from_str(stored).unwrap());
    assert_eq!(
        v.not_honoured,
        [
            r#"resource "gone": the plugin declares no such resource"#,
            r#"resource "issue" field "plain": the manifest gives it a role already"#,
        ]
    );
    assert_eq!(status(&m, "typed").await.state, PluginState::Ready);
    assert!(daemon_log_lines()
        .iter()
        .any(|l| l.contains("plugin=typed") && l.contains("skipped=2")));
}

#[tokio::test]
async fn unreadable_stored_overrides_apply_nothing_and_say_so() {
    logs();
    let env = env().await;
    env.store
        .set_plugin_vocabulary("typed", Some("{not json, Sekrit"), env.now())
        .await
        .unwrap();
    let gate = Arc::new(Semaphore::new(0));
    let m = start_typed_gated(&env, &gate).await;
    assert_eq!(
        m.vocabulary("typed").unwrap(),
        PluginVocabulary {
            overrides: VocabularyOverrides::default(),
            not_honoured: vec!["the stored overrides could not be read, so none is applied".into()],
            notes: vec![]
        }
    );
    assert_eq!(
        env.store
            .sync_state("typed", "issue")
            .await
            .unwrap()
            .schema
            .as_deref(),
        Some(ISSUE_FINGERPRINT)
    );
    assert!(!daemon_log_lines()
        .iter()
        .any(|l| l.to_lowercase().contains("sekrit")));
}

#[tokio::test]
async fn a_failed_overlay_rebuild_marks_the_stored_schema_and_the_next_start_tries_again() {
    logs();
    let fs = file_store().await;
    let env = env_on(fs.store.clone());
    let rt = Scripted::new(|req| ok(risky_pages(&req)));
    let m = env
        .start_cfg(
            vec![builtin(typed_manifest(), rt.runtime())],
            no_secrets(),
            two_pages_a_run(),
        )
        .await;
    m.run_due().await;
    m.shutdown().await;
    let stored = env.store.sync_state("typed", "issue").await.unwrap();
    env.store
        .set_plugin_vocabulary("typed", Some(RISK), env.now())
        .await
        .unwrap();

    // The database refuses every value row, so the rebuild of `issue` fails.
    fs.cache_exec(
        "CREATE TRIGGER refuse_values BEFORE INSERT ON resource_item_values \
         BEGIN SELECT RAISE(ABORT, 'refused for a test'); END",
    )
    .await;
    let gate = Arc::new(Semaphore::new(0));
    let m = start_typed_gated(&env, &gate).await;
    assert_eq!(status(&m, "typed").await.state, PluginState::Ready);
    // Everything but the schema is as it was: its mark says part of the
    // values may be rebuilt.
    assert_eq!(
        env.store.sync_state("typed", "issue").await.unwrap(),
        SyncState {
            schema: Some(issue_schema_unfinished()),
            ..stored.clone()
        }
    );
    let lines = daemon_log_lines();
    assert!(
        lines.iter().any(|l| l.contains("ERROR")
            && l.contains("plugin=typed")
            && l.contains("resource=issue")
            && l.contains("overrides changed")),
        "{lines:?}"
    );
    m.shutdown().await;

    // Once the database takes value rows again, the next start rebuilds them.
    fs.cache_exec("DROP TRIGGER refuse_values").await;
    let _m = start_typed_gated(&env, &gate).await;
    let state = env.store.sync_state("typed", "issue").await.unwrap();
    assert_eq!(
        state.schema.as_deref(),
        Some(issue_schema_with_risk().as_str())
    );
    assert_eq!(state.cursor, stored.cursor);
    assert_eq!(
        env.store
            .distinct_values("typed", "issue", "risk", 10)
            .await
            .unwrap()
            .0,
        ["sekrit-high", "sekrit-low"]
    );
}

// ---------------------------------------------------------------------------
// Replacing the overrides (a `PUT`)

/// Lets real time pass: the clock is paused, so no timer would, and a thread
/// that waits on a database lock makes progress meanwhile.
async fn real_pause(ms: u64) {
    tokio::task::spawn_blocking(move || std::thread::sleep(Duration::from_millis(ms)))
        .await
        .unwrap_or_else(|e| panic!("the pause did not end: {e}"));
}

/// A connection to the plugin cache that holds its write lock until
/// [`release_cache_write`]: every other writer of the cache waits.
async fn hold_cache_write(fs: &FileStore) -> Result<sqlx::SqliteConnection, sqlx::Error> {
    use sqlx::ConnectOptions;
    let mut conn = sqlx::sqlite::SqliteConnectOptions::new()
        .filename(Store::cache_db_path(&fs.db))
        .connect()
        .await?;
    sqlx::query("BEGIN IMMEDIATE").execute(&mut conn).await?;
    Ok(conn)
}

async fn release_cache_write(mut conn: sqlx::SqliteConnection) -> Result<(), sqlx::Error> {
    use sqlx::Connection;
    sqlx::query("COMMIT").execute(&mut conn).await?;
    conn.close().await
}

#[tokio::test]
async fn a_put_applies_at_once_and_keeps_every_cursor() {
    // Review Focus 1 and 2. Two pages of `risky_pages` stored, the cursor "2".
    logs();
    let mut env = env().await;
    let rt = Scripted::new(|req| ok(risky_pages(&req)));
    let m = env
        .start_cfg(
            vec![builtin(typed_manifest(), rt.runtime())],
            no_secrets(),
            two_pages_a_run(),
        )
        .await;
    m.run_due().await;
    let before = env.store.sync_state("typed", "issue").await.unwrap();
    env.drain(); // the events of the run
    let risk: VocabularyOverrides = serde_json::from_str(RISK).unwrap();

    let answer = m.set_vocabulary("typed", risk.clone()).await.unwrap();
    assert_eq!(
        answer,
        PluginVocabulary {
            overrides: risk.clone(),
            not_honoured: vec![],
            notes: vec![RISK_NOTE.to_string()]
        }
    );
    assert_eq!(m.vocabulary("typed").unwrap(), answer);
    assert_eq!(
        env.store
            .plugin_vocabulary("typed")
            .await
            .unwrap()
            .map(|j| serde_json::from_str::<VocabularyOverrides>(&j).unwrap()),
        Some(risk)
    );
    let after = env.store.sync_state("typed", "issue").await.unwrap();
    assert_eq!(
        after.schema.as_deref(),
        Some(issue_schema_with_risk().as_str())
    );
    assert_eq!(
        (after.cursor, after.listing_id),
        (before.cursor, before.listing_id)
    );
    assert_eq!(
        issue_ids(&m, filtered(json!({"risk": ["sekrit-high"]}))).await,
        ["a"]
    );
    // Decision 16: `plugin_updated` is published, without fields as every one
    // is; the status (what `GET /v1/plugins/{id}` answers) shows the new field.
    let drained = env.drain();
    let updated = updates(&drained, "typed");
    assert!(!updated.is_empty(), "{drained:?}");
    assert!(updated
        .iter()
        .all(|s| s.resources.iter().all(|r| r.fields.is_empty())));
    assert!(resource(&status(&m, "typed").await, "issue")
        .fields
        .iter()
        .any(|f| f.key == "risk"));
    // The PUT asks for no sync: nothing was listed from the service.
    assert!(synced(&drained).is_empty(), "{drained:?}");
    // The next run goes on from the stored cursor.
    env.advance(secs(60)).await;
    m.run_due().await;
    assert_eq!(
        issue_cursors(&rt).last().cloned().flatten().as_deref(),
        Some("2")
    );
    // The log: counts and ids only.
    let lines = daemon_log_lines();
    assert!(
        lines.iter().any(|l| l.contains("plugin=typed")
            && l.contains("vocabulary changed")
            && l.contains("rebuilt=1")),
        "{lines:?}"
    );
    assert!(
        !lines.iter().any(|l| l.to_lowercase().contains("sekrit")),
        "{lines:?}"
    );
}

#[tokio::test]
async fn a_refused_put_changes_nothing() {
    let mut env = env().await;
    let rt = Scripted::new(|req| ok(risky_pages(&req)));
    let m = env
        .start_cfg(
            vec![builtin(typed_manifest(), rt.runtime())],
            no_secrets(),
            two_pages_a_run(),
        )
        .await;
    m.run_due().await;
    // The start's own `plugin_updated` events are not the PUT's.
    env.drain();
    let bad: VocabularyOverrides = serde_json::from_str(
        r#"{"resources":[{"kind":"issue","fields":[{"key":"plain","role":"body"}]}]}"#,
    )
    .unwrap();
    match m.set_vocabulary("typed", bad).await {
        Err(ManagerError::InvalidVocabulary(s)) => assert_eq!(
            s,
            r#"resource "issue" field "plain": the manifest gives it a role already"#
        ),
        other => panic!("{other:?}"),
    }
    assert_eq!(env.store.plugin_vocabulary("typed").await.unwrap(), None);
    assert_eq!(
        m.vocabulary("typed").unwrap().overrides,
        VocabularyOverrides::default()
    );
    assert!(updates(&env.drain(), "typed").is_empty());
    assert!(matches!(
        m.set_vocabulary("nope", VocabularyOverrides::default())
            .await,
        Err(ManagerError::UnknownPlugin)
    ));
}

#[tokio::test]
async fn a_put_whose_entries_are_all_empty_is_no_overrides() {
    // Ruled: an all-empty set is no overrides. No row is stored and the
    // answer, a later read and the next start show the default set, never an
    // echo of the empty entries.
    let env = env().await;
    let rt = Scripted::new(|req| ok(risky_pages(&req)));
    let m = env
        .start_cfg(
            vec![builtin(typed_manifest(), rt.runtime())],
            no_secrets(),
            two_pages_a_run(),
        )
        .await;
    m.run_due().await;
    let empty: VocabularyOverrides =
        serde_json::from_str(r#"{"resources":[{"kind":"issue","fields":[],"values":[]}]}"#)
            .unwrap();
    assert!(!empty.resources.is_empty());

    let answer = m.set_vocabulary("typed", empty).await.unwrap();
    assert_eq!(
        answer,
        PluginVocabulary {
            overrides: VocabularyOverrides::default(),
            not_honoured: vec![],
            notes: vec![],
        }
    );
    assert_eq!(m.vocabulary("typed").unwrap(), answer);
    assert_eq!(env.store.plugin_vocabulary("typed").await.unwrap(), None);

    // The next start, a new manager over the same home, lists the default set
    // and has no row.
    m.shutdown().await;
    let gate = Arc::new(Semaphore::new(0));
    let next = start_typed_gated(&env, &gate).await;
    assert_eq!(
        next.vocabulary("typed").unwrap_or_else(|e| panic!("{e}")),
        answer
    );
    assert_eq!(
        env.store
            .plugin_vocabulary("typed")
            .await
            .unwrap_or_else(|e| panic!("{e}")),
        None
    );
}

#[tokio::test]
async fn an_empty_put_removes_the_row_and_what_it_added() {
    let env = env().await;
    let rt = Scripted::new(|req| ok(risky_pages(&req)));
    let m = env
        .start_cfg(
            vec![builtin(typed_manifest(), rt.runtime())],
            no_secrets(),
            two_pages_a_run(),
        )
        .await;
    m.run_due().await;
    let risk: VocabularyOverrides = serde_json::from_str(RISK).unwrap();
    m.set_vocabulary("typed", risk).await.unwrap();
    assert_eq!(
        env.store
            .distinct_values("typed", "issue", "risk", 10)
            .await
            .unwrap()
            .0,
        ["sekrit-high", "sekrit-low"]
    );
    m.set_vocabulary("typed", VocabularyOverrides::default())
        .await
        .unwrap();
    assert_eq!(env.store.plugin_vocabulary("typed").await.unwrap(), None);
    assert_eq!(
        env.store
            .sync_state("typed", "issue")
            .await
            .unwrap()
            .schema
            .as_deref(),
        Some(ISSUE_FINGERPRINT)
    );
    assert_eq!(
        env.store
            .distinct_values("typed", "issue", "risk", 10)
            .await
            .unwrap()
            .0,
        Vec::<String>::new()
    );
    assert!(!resource(&status(&m, "typed").await, "issue")
        .fields
        .iter()
        .any(|f| f.key == "risk"));
    assert!(m.vocabulary("typed").unwrap().notes.is_empty());
}

#[tokio::test]
async fn a_page_fetched_before_a_put_and_stored_after_it_is_indexed_by_the_new_overrides() {
    // Review Focus 1: the plugin's answer is held at the gate while the PUT
    // goes through. The PUT is made to hold `sync_writes` while the page is
    // released (the cache's write lock is held from outside, so the PUT's
    // rebuild waits on it), so the page waits for the PUT and is stored the
    // moment it ends: only a swap of the manifest made while `sync_writes` is
    // held indexes it by the new overrides.
    let fs = file_store().await;
    let env = env_on(fs.store.clone());
    let gate = Arc::new(Semaphore::new(0));
    let rt = {
        let (gate, watch) = (gate.clone(), DropWatch::default());
        // A run takes two resources at a time (`max_concurrent_per_plugin`),
        // so only `issue`'s replies are held: a gate on every reply could
        // hold `issue` back unasked.
        Scripted::new(move |req| {
            let page = risky_pages(&req);
            if req.resource == "issue" {
                gated(&gate, &watch, page)
            } else {
                ok(page)
            }
        })
    };
    let m = env
        .start_cfg(
            vec![builtin(typed_manifest(), rt.runtime())],
            no_secrets(),
            two_pages_a_run(),
        )
        .await;
    let runner = m.clone();
    let run = tokio::spawn(async move { runner.run_due().await });
    until("the issue page is asked for", || {
        !issue_cursors(&rt).is_empty()
    })
    .await;
    until_status(&m, "typed", "the other resources are listed", |s| {
        resource(s, "repository").last_ok_at.is_some() && resource(s, "branch").last_ok_at.is_some()
    })
    .await;
    // Their runs end with a write of the cache; let it finish before the lock.
    real_pause(300).await;

    let lock = hold_cache_write(&fs).await.unwrap();
    let risk: VocabularyOverrides = serde_json::from_str(RISK).unwrap();
    let putter = m.clone();
    let put = tokio::spawn(async move { putter.set_vocabulary("typed", risk).await });
    for _ in 0..200 {
        if env
            .store
            .plugin_vocabulary("typed")
            .await
            .unwrap()
            .is_some()
        {
            break;
        }
        real_pause(10).await;
    }
    // The PUT has its row stored and waits for the cache in its rebuild,
    // holding `sync_writes`. Now the page may land: it waits for the PUT.
    real_pause(200).await;
    gate.add_permits(100);
    real_pause(300).await;
    // Both are still waiting on the held cache lock: a stalled host cannot
    // let this test pass without the order being tested.
    assert!(
        !run.is_finished(),
        "the run ended before the lock was freed"
    );
    assert!(
        !put.is_finished(),
        "the PUT ended before the lock was freed"
    );
    release_cache_write(lock).await.unwrap();

    within("the PUT to end", put).await.unwrap().unwrap();
    within("the run to end", run).await.unwrap();
    assert_eq!(
        issue_ids(&m, filtered(json!({"risk": ["sekrit-high"]}))).await,
        ["a"]
    );
    assert_eq!(
        env.store
            .distinct_values("typed", "issue", "risk", 10)
            .await
            .unwrap()
            .0,
        ["sekrit-high", "sekrit-low"]
    );
}

#[tokio::test]
async fn removing_an_override_leaves_a_monitor_on_it_not_evaluated() {
    // Review Focus 3, through `resolve`: the engine sees it at the resource's
    // next sync (Decision 7).
    let env = env().await;
    let rt = Scripted::new(|req| ok(risky_pages(&req)));
    let m = env
        .start_cfg(
            vec![builtin(typed_manifest(), rt.runtime())],
            no_secrets(),
            two_pages_a_run(),
        )
        .await;
    m.run_due().await;
    let risk: VocabularyOverrides = serde_json::from_str(RISK).unwrap();
    m.set_vocabulary("typed", risk).await.unwrap();
    let target = MonitorTarget::Resource {
        plugin_id: "typed".into(),
        resource: "issue".into(),
    };
    let filter = json!({"risk": ["sekrit-high"]});
    assert_eq!(
        resolve(&target, &filter, &m.monitor_inputs().0).broken,
        None
    );
    m.set_vocabulary("typed", VocabularyOverrides::default())
        .await
        .unwrap();
    assert_eq!(
        resolve(&target, &filter, &m.monitor_inputs().0).broken,
        Some("the filter no longer fits the resource's fields, so the monitor is not evaluated")
    );
    assert!(matches!(
        m.items("typed", "issue", filtered(filter)).await,
        Err(ManagerError::InvalidFilter(_))
    ));
}

/// The database refuses every value row.
const REFUSE_VALUES: &str = "CREATE TRIGGER refuse_values BEFORE INSERT ON resource_item_values \
     BEGIN SELECT RAISE(ABORT, 'refused for a test'); END";

#[tokio::test]
async fn a_put_whose_rebuild_fails_keeps_the_overrides_and_the_next_start_rebuilds_them() {
    // In the form of `a_failed_rebuild_keeps_the_stored_fingerprint_and_the_next_start_tries_again`:
    // a file store, `risky_pages` run (cursor "2"), then the trigger that
    // refuses value rows, made while the daemon runs (no run is in flight).
    logs();
    let fs = file_store().await;
    let env = env_on(fs.store.clone());
    let rt = Scripted::new(|req| ok(risky_pages(&req)));
    let m = env
        .start_cfg(
            vec![builtin(typed_manifest(), rt.runtime())],
            no_secrets(),
            two_pages_a_run(),
        )
        .await;
    m.run_due().await;
    let stored = env.store.sync_state("typed", "issue").await.unwrap();
    fs.cache_exec(REFUSE_VALUES).await;
    let risk: VocabularyOverrides = serde_json::from_str(RISK).unwrap();

    match m.set_vocabulary("typed", risk.clone()).await {
        Err(ManagerError::VocabularyNotRebuilt) => {}
        other => panic!("{other:?}"),
    }
    // What `GET` answers is what is served: the overrides as stored.
    assert_eq!(m.vocabulary("typed").unwrap().overrides, risk);
    assert!(env
        .store
        .plugin_vocabulary("typed")
        .await
        .unwrap()
        .is_some());
    assert_eq!(
        env.store.sync_state("typed", "issue").await.unwrap(),
        SyncState {
            schema: Some(issue_schema_unfinished()),
            ..stored.clone()
        }
    );
    assert_eq!(stored.schema.as_deref(), Some(ISSUE_FINGERPRINT));
    let lines = daemon_log_lines();
    assert!(
        lines.iter().any(|l| l.contains("ERROR")
            && l.contains("plugin=typed")
            && l.contains("resource=issue")
            && l.contains("overrides changed")),
        "{lines:?}"
    );
    assert!(
        !lines.iter().any(|l| l.to_lowercase().contains("sekrit")),
        "{lines:?}"
    );
    m.shutdown().await;
    fs.cache_exec("DROP TRIGGER refuse_values").await;

    // The next start (a gated runtime: nothing is listed) rebuilds and keeps
    // the cursor.
    let gate = Arc::new(Semaphore::new(0));
    let _m = start_typed_gated(&env, &gate).await;
    let state = env.store.sync_state("typed", "issue").await.unwrap();
    assert_eq!(
        state.schema.as_deref(),
        Some(issue_schema_with_risk().as_str())
    );
    assert_eq!(state.cursor.as_deref(), Some("2"));
    assert_eq!(
        env.store
            .distinct_values("typed", "issue", "risk", 10)
            .await
            .unwrap()
            .0,
        ["sekrit-high", "sekrit-low"]
    );
}

/// Stores `RISK` for the typed plugin, starts it and runs it over 600 issues,
/// each with `risk`, on two pages (a page holds at most 500): the rebuild's
/// second batch (its batches are 500 items) holds `i0550`.
async fn start_with_many_risky_issues(env: &Env) -> PluginManager {
    start_with_many_risky_issues_changing(env, Arc::new(AtomicBool::new(false))).await
}

/// [`start_with_many_risky_issues`], whose plugin lists `i0007` as `closed`
/// (not `open`) once `changed` is set.
async fn start_with_many_risky_issues_changing(
    env: &Env,
    changed: Arc<AtomicBool>,
) -> PluginManager {
    env.store
        .set_plugin_vocabulary("typed", Some(RISK), env.now())
        .await
        .unwrap_or_else(|e| panic!("cannot store the overrides: {e}"));
    let m = start_risky_issues(env, changed).await;
    m.run_due().await;
    m
}

/// Starts the typed plugin over the 600 issues of
/// [`start_with_many_risky_issues_changing`], with the overrides the store
/// holds, and runs nothing.
async fn start_risky_issues(env: &Env, changed: Arc<AtomicBool>) -> PluginManager {
    let rt = Scripted::new(move |req| {
        let issue_n = |n: u32| {
            let status = if n == 7 && changed.load(Ordering::SeqCst) {
                "closed"
            } else {
                "open"
            };
            issue(
                &format!("i{n:04}"),
                json!({"status": status, "risk": "sekrit-high"}),
            )
        };
        ok(match (req.resource.as_str(), req.cursor.as_deref()) {
            ("issue", None) => page((0..300).map(issue_n).collect(), Some("1"), false),
            ("issue", Some("1")) => page((300..600).map(issue_n).collect(), None, true),
            _ => page(vec![], None, true),
        })
    });
    env.start_cfg(
        vec![builtin(typed_manifest(), rt.runtime())],
        no_secrets(),
        two_pages_a_run(),
    )
    .await
}

/// The database refuses the value rows of one item of the rebuild's second
/// batch: the first batch is committed and the second fails.
const REFUSE_VALUES_OF_THE_SECOND_BATCH: &str =
    "CREATE TRIGGER refuse_values BEFORE INSERT ON resource_item_values \
     WHEN NEW.item_id = 'i0550' BEGIN SELECT RAISE(ABORT, 'refused for a test'); END";

/// How many of the 600 issues a filter on `risk` finds.
async fn found_by_risk(m: &PluginManager) -> usize {
    let mut found = 0;
    let mut after = None;
    loop {
        let page = m
            .items(
                "typed",
                "issue",
                ItemsRequest {
                    after: after.take(),
                    ..filtered_by_limit(json!({"risk": ["sekrit-high"]}), 200)
                },
            )
            .await
            .unwrap_or_else(|e| panic!("cannot list the issues: {e}"));
        found += page.items.len();
        match page.next {
            Some(next) => after = Some(next),
            None => return found,
        }
    }
}

fn filtered_by_limit(filter: serde_json::Value, n: u32) -> ItemsRequest {
    ItemsRequest {
        filter: Some(filter),
        ..limit(n)
    }
}

/// The database refuses to record a schema that is the unfinished mark (it
/// ends in a newline and `!`).
const REFUSE_THE_MARK: &str = "CREATE TRIGGER refuse_mark BEFORE INSERT ON resource_sync \
     WHEN NEW.schema LIKE '%' || char(10) || '!' \
     BEGIN SELECT RAISE(ABORT, 'refused for a test'); END";

#[tokio::test]
async fn a_put_whose_mark_cannot_be_written_rebuilds_nothing_and_the_next_put_rebuilds() {
    let fs = file_store().await;
    let env = env_on(fs.store.clone());
    let m = start_with_many_risky_issues(&env).await;
    assert_eq!(fs.items_holding("typed", "issue", "risk").await, 600);
    let before = env.store.sync_state("typed", "issue").await.unwrap();

    fs.cache_exec(REFUSE_THE_MARK).await;
    match m
        .set_vocabulary("typed", VocabularyOverrides::default())
        .await
    {
        Err(ManagerError::Store(_)) => {}
        other => panic!("{other:?}"),
    }
    // Nothing was rebuilt: every item still holds its row, the schema is as it
    // was.
    assert_eq!(fs.items_holding("typed", "issue", "risk").await, 600);
    assert_eq!(
        env.store.sync_state("typed", "issue").await.unwrap(),
        before
    );

    fs.cache_exec("DROP TRIGGER refuse_mark").await;
    m.set_vocabulary("typed", VocabularyOverrides::default())
        .await
        .unwrap();
    assert_eq!(fs.items_holding("typed", "issue", "risk").await, 0);
    let state = env.store.sync_state("typed", "issue").await.unwrap();
    assert_eq!(state.schema.as_deref(), Some(ISSUE_FINGERPRINT));
    assert_eq!(state.cursor, before.cursor);
}

#[tokio::test]
async fn a_refused_mark_stores_nothing_and_answers_the_store_s_error() {
    logs();
    let fs = file_store().await;
    let env = env_on(fs.store.clone());
    let changed = Arc::new(AtomicBool::new(false));
    let m = start_with_many_risky_issues_changing(&env, changed.clone()).await;
    let o1: VocabularyOverrides =
        serde_json::from_str(RISK).unwrap_or_else(|e| panic!("cannot read RISK: {e}"));
    fs.cache_exec(REFUSE_THE_MARK).await;
    match m
        .set_vocabulary("typed", VocabularyOverrides::default())
        .await
    {
        Err(ManagerError::Store(_)) => {}
        other => panic!("{other:?}"),
    }
    assert_eq!(
        m.vocabulary("typed")
            .unwrap_or_else(|e| panic!("{e}"))
            .overrides,
        o1,
        "nothing stored"
    );
    changed.store(true, Ordering::SeqCst);
    env.advance(secs(61)).await;
    m.run_due().await;
    assert_eq!(
        fs.items_holding("typed", "issue", "risk").await,
        600,
        "the page is indexed by the set still stored"
    );
    fs.cache_exec("DROP TRIGGER refuse_mark").await;
    m.set_vocabulary("typed", o1)
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(found_by_risk(&m).await, 600);
}

#[tokio::test]
async fn two_refused_marks_with_a_page_between_then_a_restart_leave_the_values_as_the_stored_set_reads_them(
) {
    logs();
    let fs = file_store().await;
    let env = env_on(fs.store.clone());
    let changed = Arc::new(AtomicBool::new(false));
    let m = start_with_many_risky_issues_changing(&env, changed.clone()).await;
    let o1: VocabularyOverrides =
        serde_json::from_str(RISK).unwrap_or_else(|e| panic!("cannot read RISK: {e}"));
    fs.cache_exec(REFUSE_THE_MARK).await;
    for _ in 0..2 {
        assert!(matches!(
            m.set_vocabulary("typed", VocabularyOverrides::default())
                .await,
            Err(ManagerError::Store(_))
        ));
        changed.store(true, Ordering::SeqCst);
        env.advance(secs(61)).await;
        m.run_due().await;
    }
    m.shutdown().await;
    fs.cache_exec("DROP TRIGGER refuse_mark").await;
    let m = start_risky_issues(&env, changed.clone()).await;
    assert_eq!(
        m.vocabulary("typed")
            .unwrap_or_else(|e| panic!("{e}"))
            .overrides,
        o1,
        "the row was never replaced"
    );
    assert_eq!(
        found_by_risk(&m).await,
        600,
        "every risky issue is found by the set the row holds"
    );
    assert!(!daemon_log_lines()
        .iter()
        .any(|l| l.to_lowercase().contains("sekrit")));
}

#[tokio::test]
async fn a_mark_written_then_a_refused_row_leaves_the_stored_set_and_its_values() {
    logs();
    let fs = file_store().await;
    let env = env_on(fs.store.clone());
    let changed = Arc::new(AtomicBool::new(false));
    let m = start_with_many_risky_issues_changing(&env, changed.clone()).await;
    let o1: VocabularyOverrides =
        serde_json::from_str(RISK).unwrap_or_else(|e| panic!("cannot read RISK: {e}"));
    assert_eq!(found_by_risk(&m).await, 600);
    // A PUT of `{}` deletes the row: refused, after the mark was written.
    fs.exec(
        "CREATE TRIGGER refuse_row BEFORE DELETE ON plugin_vocabulary \
         BEGIN SELECT RAISE(ABORT, 'refused for a test'); END",
    )
    .await;
    assert!(matches!(
        m.set_vocabulary("typed", VocabularyOverrides::default())
            .await,
        Err(ManagerError::Store(_))
    ));
    assert_eq!(
        m.vocabulary("typed")
            .unwrap_or_else(|e| panic!("{e}"))
            .overrides,
        o1
    );
    let state = env
        .store
        .sync_state("typed", "issue")
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(
        state.schema,
        Some(issue_schema_unfinished()),
        "marked, so no set equals it"
    );
    changed.store(true, Ordering::SeqCst);
    env.advance(secs(61)).await;
    m.run_due().await;
    assert_eq!(
        fs.items_holding("typed", "issue", "risk").await,
        600,
        "pages keep the stored set"
    );
    m.shutdown().await;
    fs.exec("DROP TRIGGER refuse_row").await;
    let m = start_risky_issues(&env, changed.clone()).await;
    let state = env
        .store
        .sync_state("typed", "issue")
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(state.schema, Some(issue_schema_with_risk()));
    assert_eq!(found_by_risk(&m).await, 600);
}

#[tokio::test]
async fn a_put_back_after_a_start_whose_mark_was_refused_and_a_page_stored_meanwhile_rebuilds() {
    logs();
    // The start road of the kept mark: the stored row is none over the schema
    // `RISK` made, the start's mark is refused, the plugin runs on none and a
    // page changes `i0007`; a `PUT` back to `RISK` must not read as "already
    // `RISK`".
    let fs = file_store().await;
    let env = env_on(fs.store.clone());
    let changed = Arc::new(AtomicBool::new(false));
    let m = start_with_many_risky_issues_changing(&env, changed.clone()).await;
    m.shutdown().await;
    let o1: VocabularyOverrides =
        serde_json::from_str(RISK).unwrap_or_else(|e| panic!("cannot read RISK: {e}"));

    env.store
        .set_plugin_vocabulary("typed", None, env.now())
        .await
        .unwrap_or_else(|e| panic!("cannot store the overrides: {e}"));
    fs.cache_exec(REFUSE_THE_MARK).await;
    let m = start_risky_issues(&env, changed.clone()).await;
    changed.store(true, Ordering::SeqCst);
    env.advance(secs(61)).await;
    m.run_due().await;
    assert_eq!(fs.items_holding("typed", "issue", "risk").await, 599);
    fs.cache_exec("DROP TRIGGER refuse_mark").await;

    if let Err(e) = m.set_vocabulary("typed", o1).await {
        panic!("the PUT back failed: {e}");
    }
    assert_eq!(found_by_risk(&m).await, 600);
}

#[tokio::test]
async fn a_put_whose_final_schema_cannot_be_recorded_keeps_the_mark_and_a_put_back_rebuilds() {
    logs();
    let fs = file_store().await;
    let env = env_on(fs.store.clone());
    let m = start_with_many_risky_issues(&env).await;
    let o1: VocabularyOverrides =
        serde_json::from_str(RISK).unwrap_or_else(|e| panic!("cannot read RISK: {e}"));
    assert_eq!(found_by_risk(&m).await, 600);

    // Refuses every schema but a mark: the rebuild's final record fails.
    fs.cache_exec(
        "CREATE TRIGGER refuse_final BEFORE INSERT ON resource_sync \
         WHEN NEW.schema NOT LIKE '%' || char(10) || '!' \
         BEGIN SELECT RAISE(ABORT, 'refused for a test'); END",
    )
    .await;
    match m
        .set_vocabulary("typed", VocabularyOverrides::default())
        .await
    {
        Err(ManagerError::VocabularyNotRebuilt) => {}
        other => panic!("{other:?}"),
    }
    assert_eq!(fs.items_holding("typed", "issue", "risk").await, 0);
    let state = env
        .store
        .sync_state("typed", "issue")
        .await
        .unwrap_or_else(|e| panic!("cannot read the sync state: {e}"));
    assert_eq!(
        state.schema.as_deref(),
        Some(issue_schema_unfinished().as_str())
    );

    fs.cache_exec("DROP TRIGGER refuse_final").await;
    if let Err(e) = m.set_vocabulary("typed", o1).await {
        panic!("the PUT back failed: {e}");
    }
    assert_eq!(found_by_risk(&m).await, 600);
    assert!(!daemon_log_lines()
        .iter()
        .any(|l| l.to_lowercase().contains("sekrit")));
}

#[tokio::test]
async fn a_start_whose_mark_cannot_be_written_rebuilds_nothing_and_the_next_start_rebuilds() {
    logs();
    let fs = file_store().await;
    let env = env_on(fs.store.clone());
    let m = start_with_many_risky_issues(&env).await;
    m.shutdown().await;
    let before = env.store.sync_state("typed", "issue").await.unwrap();

    env.store
        .set_plugin_vocabulary("typed", None, env.now())
        .await
        .unwrap();
    fs.cache_exec(REFUSE_THE_MARK).await;
    let gate = Arc::new(Semaphore::new(0));
    let m = start_typed_gated(&env, &gate).await;
    let lines = daemon_log_lines();
    assert!(
        lines.iter().any(|l| l.contains("ERROR")
            && l.contains("plugin=typed")
            && l.contains("resource=issue")
            && l.contains("overrides changed")),
        "{lines:?}"
    );
    assert!(
        !lines.iter().any(|l| l.to_lowercase().contains("sekrit")),
        "{lines:?}"
    );
    m.shutdown().await;
    assert_eq!(fs.items_holding("typed", "issue", "risk").await, 600);
    assert_eq!(
        env.store.sync_state("typed", "issue").await.unwrap(),
        before
    );

    fs.cache_exec("DROP TRIGGER refuse_mark").await;
    let _m = start_typed_gated(&env, &gate).await;
    assert_eq!(fs.items_holding("typed", "issue", "risk").await, 0);
    let state = env.store.sync_state("typed", "issue").await.unwrap();
    assert_eq!(state.schema.as_deref(), Some(ISSUE_FINGERPRINT));
    assert_eq!(state.cursor, before.cursor);
}

#[tokio::test]
async fn a_put_back_to_the_stored_set_after_a_rebuild_that_failed_part_way_rebuilds_again() {
    // `issue` has 600 records indexed under O1 (`RISK`); a `PUT` of O2 (none)
    // commits the first batch of 500 and fails in the second; the person puts
    // O1 back. The stored schema must not read as "already O1".
    let fs = file_store().await;
    let env = env_on(fs.store.clone());
    let m = start_with_many_risky_issues(&env).await;
    let o1: VocabularyOverrides = serde_json::from_str(RISK).unwrap();
    assert_eq!(found_by_risk(&m).await, 600);
    let before = env.store.sync_state("typed", "issue").await.unwrap();

    fs.cache_exec(REFUSE_VALUES_OF_THE_SECOND_BATCH).await;
    match m
        .set_vocabulary("typed", VocabularyOverrides::default())
        .await
    {
        Err(ManagerError::VocabularyNotRebuilt) => {}
        other => panic!("{other:?}"),
    }
    // The first batch of 500 was committed: only the last 100 hold a row.
    assert_eq!(fs.items_holding("typed", "issue", "risk").await, 100);
    fs.cache_exec("DROP TRIGGER refuse_values").await;

    m.set_vocabulary("typed", o1).await.unwrap();
    assert_eq!(found_by_risk(&m).await, 600);
    // Nothing was listed again for any of it: the cursor is kept.
    let state = env.store.sync_state("typed", "issue").await.unwrap();
    assert_eq!(
        state.schema.as_deref(),
        Some(issue_schema_with_risk().as_str())
    );
    assert_eq!(state.cursor, before.cursor);
}

#[tokio::test]
async fn a_start_after_a_rebuild_that_failed_part_way_rebuilds_again() {
    // The start's overlay branch, the same way: O1 stored and indexed, O2
    // stored (a failed rebuild at a start, part way), then O1 stored again.
    let fs = file_store().await;
    let env = env_on(fs.store.clone());
    let m = start_with_many_risky_issues(&env).await;
    m.shutdown().await;
    let before = env.store.sync_state("typed", "issue").await.unwrap();

    env.store
        .set_plugin_vocabulary("typed", None, env.now())
        .await
        .unwrap();
    fs.cache_exec(REFUSE_VALUES_OF_THE_SECOND_BATCH).await;
    let gate = Arc::new(Semaphore::new(0));
    let m = start_typed_gated(&env, &gate).await;
    m.shutdown().await;
    // The first batch of 500 was committed: only the last 100 hold a row.
    assert_eq!(fs.items_holding("typed", "issue", "risk").await, 100);
    fs.cache_exec("DROP TRIGGER refuse_values").await;

    env.store
        .set_plugin_vocabulary("typed", Some(RISK), env.now())
        .await
        .unwrap();
    let m = start_typed_gated(&env, &gate).await;
    assert_eq!(found_by_risk(&m).await, 600);
    let state = env.store.sync_state("typed", "issue").await.unwrap();
    assert_eq!(
        state.schema.as_deref(),
        Some(issue_schema_with_risk().as_str())
    );
    assert_eq!(state.cursor, before.cursor);
}

#[tokio::test]
async fn a_record_that_cannot_be_read_gives_an_error_without_its_text_to_a_ticket_and_the_links() {
    // The routes log the error they get (`plugin request failed: {e}`), so
    // it must say nothing of what `fields_json` holds.
    let fs = file_store().await;
    let env = env_on(fs.store.clone());
    let rt = Scripted::new(|req| ok(risky_pages(&req)));
    let m = env
        .start_cfg(
            vec![builtin(typed_manifest(), rt.runtime())],
            no_secrets(),
            two_pages_a_run(),
        )
        .await;
    m.run_due().await;
    fs.cache_exec(
        "UPDATE resource_items SET fields_json = '{\"risk\": sekrit-broken' \
         WHERE plugin_id = 'typed' AND resource = 'issue' AND item_id = 'a'",
    )
    .await;
    let said = |e: &ManagerError| match e {
        ManagerError::Store(StoreError::Corrupt(text)) => text.clone(),
        other => panic!("{other:?}"),
    };
    let ticket = m.ticket("typed", "issue", "a").await.err();
    let links = m.link_keys("typed", "issue", "a").await.err();
    for error in [ticket, links] {
        let text = said(&error.unwrap_or_else(|| panic!("a record that cannot be read answered")));
        assert_eq!(text, "a stored record cannot be read");
        assert!(!text.contains("sekrit"), "{text}");
    }
    // A record that can be read is as before.
    assert!(m.link_keys("typed", "issue", "b").await.is_ok());
}

#[tokio::test]
async fn an_item_that_cannot_be_read_is_logged_without_its_text_at_a_put_and_at_a_start() {
    // Task 4's carry 3: the variant of the overlay's ERROR line for a stored
    // item that cannot be read says so and quotes nothing of the item.
    logs();
    let fs = file_store().await;
    let env = env_on(fs.store.clone());
    let rt = Scripted::new(|req| ok(risky_pages(&req)));
    let m = env
        .start_cfg(
            vec![builtin(typed_manifest(), rt.runtime())],
            no_secrets(),
            two_pages_a_run(),
        )
        .await;
    m.run_due().await;
    fs.cache_exec(
        "UPDATE resource_items SET fields_json = '{\"risk\": sekrit-broken' \
         WHERE plugin_id = 'typed' AND resource = 'issue' AND item_id = 'a'",
    )
    .await;
    let risk: VocabularyOverrides = serde_json::from_str(RISK).unwrap();
    let unread = |l: &String| {
        l.contains("ERROR")
            && l.contains("plugin=typed")
            && l.contains("resource=issue")
            && l.contains("after its overrides changed, as a stored item cannot be read")
    };
    let seen = || daemon_log_lines().iter().filter(|l| unread(l)).count();
    let at_first = seen();

    assert!(matches!(
        m.set_vocabulary("typed", risk.clone()).await,
        Err(ManagerError::VocabularyNotRebuilt)
    ));
    assert_eq!(m.vocabulary("typed").unwrap().overrides, risk);
    assert_eq!(seen(), at_first + 1, "{:?}", daemon_log_lines());
    assert_eq!(
        env.store
            .sync_state("typed", "issue")
            .await
            .unwrap()
            .schema
            .as_deref(),
        Some(issue_schema_unfinished().as_str())
    );
    m.shutdown().await;

    // The next start meets the same item and says the same, in the same words.
    let gate = Arc::new(Semaphore::new(0));
    let _m = start_typed_gated(&env, &gate).await;
    assert_eq!(seen(), at_first + 2, "{:?}", daemon_log_lines());
    assert!(
        !daemon_log_lines()
            .iter()
            .any(|l| l.to_lowercase().contains("sekrit")),
        "{:?}",
        daemon_log_lines()
    );
}

#[tokio::test]
async fn a_put_for_an_unreadable_plugin_writes_the_row_and_swaps_the_declaration_and_rebuilds_nothing(
) {
    // Decision 7: the row is written and the manifest swapped; nothing is
    // rebuilt or recorded over rows that cannot be read. Such a plugin is
    // rebuilt through `repair` and the next full listing, not by a plain
    // start.
    let fs = file_store().await;
    let config = PluginConfig {
        enabled: true,
        settings: json!({}),
    };
    fs.store.set_plugin_config("typed", &config).await.unwrap();
    fs.exec("UPDATE plugin_config SET settings_json = 'GARBLED{' WHERE plugin_id = 'typed'")
        .await;
    let env = env_on(fs.store.clone());
    let rt = Scripted::new(|req| ok(risky_pages(&req)));
    let m = env
        .start_cfg(
            vec![builtin(typed_manifest(), rt.runtime())],
            no_secrets(),
            two_pages_a_run(),
        )
        .await;
    assert_eq!(status(&m, "typed").await.state, unreadable());
    let risk: VocabularyOverrides = serde_json::from_str(RISK).unwrap();

    m.set_vocabulary("typed", risk.clone()).await.unwrap();
    assert_eq!(m.vocabulary("typed").unwrap().overrides, risk);
    assert!(env
        .store
        .plugin_vocabulary("typed")
        .await
        .unwrap()
        .is_some());
    let shown = status(&m, "typed").await;
    assert_eq!(shown.state, unreadable());
    assert!(resource(&shown, "issue")
        .fields
        .iter()
        .any(|f| f.key == "risk"));
    assert_eq!(
        env.store.sync_state("typed", "issue").await.unwrap(),
        SyncState::default()
    );
    assert_eq!(fs.settings_json("typed").await, GARBLED);
    assert_eq!(rt.calls(), 0);
}

#[tokio::test]
async fn a_put_under_a_changed_plugin_declaration_leaves_the_schema_to_the_next_start() {
    // Decision 7 (decision 169, W2), on a file store so a row can be reached
    // with SQL. One run of `risky_pages`: `issue` at the cursor "2", `branch`
    // and `repository` listed whole (one empty page each). Then three stored
    // schemas, each read as `apply_declaration` reads it (`None` is ""):
    // - issue: an older fingerprint, as a start leaves it when the plugin's
    //   own declaration changed and its rebuild failed
    //   (`a_failed_rebuild_keeps_the_stored_fingerprint_and_the_next_start_tries_again`);
    //   written with `record_schema`;
    // - branch (typed: its parent `repository`): none (`UPDATE resource_sync
    //   SET schema = NULL WHERE plugin_id = 'typed' AND resource = 'branch'`),
    //   which `sync_state` gives exactly as for a missing row;
    // - repository: none, as every untyped resource's: it declares no fields,
    //   so its fingerprint is "".
    const OLDER_ISSUE: &str = r#"[{"key":"status","type":"enum","filterable":true}]"#;
    const STAGE_OVERLAY: &str = r#"[{"key":"stage","type":"enum","filterable":true}]"#;
    // RISK on `issue`, and `stage` (enum, role status) on `repository`.
    const RISK_AND_STAGE: &str = r#"{"resources":[{"kind":"issue","fields":[{"key":"risk","label":"Sekrit Risk","type":"enum","role":"health"}]},{"kind":"repository","fields":[{"key":"stage","label":"Stage","type":"enum","role":"status"}]}]}"#;
    let fs = file_store().await;
    let env = env_on(fs.store.clone());
    let rt = Scripted::new(|req| ok(risky_pages(&req)));
    let m = env
        .start_cfg(
            vec![builtin(typed_manifest(), rt.runtime())],
            no_secrets(),
            two_pages_a_run(),
        )
        .await;
    m.run_due().await;
    env.store
        .record_schema("typed", "issue", OLDER_ISSUE)
        .await
        .unwrap();
    fs.cache_exec(
        "UPDATE resource_sync SET schema = NULL WHERE plugin_id = 'typed' AND resource = 'branch'",
    )
    .await;
    let repository_before = env.store.sync_state("typed", "repository").await.unwrap();
    assert_eq!(repository_before.schema, None);

    m.set_vocabulary("typed", serde_json::from_str(RISK_AND_STAGE).unwrap())
        .await
        .unwrap();
    // issue and branch: the values are rebuilt, and the stored schema is left
    // for the next start.
    assert_eq!(
        env.store
            .sync_state("typed", "issue")
            .await
            .unwrap()
            .schema
            .as_deref(),
        Some(OLDER_ISSUE)
    );
    assert_eq!(
        env.store
            .sync_state("typed", "branch")
            .await
            .unwrap()
            .schema,
        None
    );
    assert_eq!(
        issue_ids(&m, filtered(json!({"risk": ["sekrit-high"]}))).await,
        ["a"]
    );
    // repository: "" is its own fingerprint, so it records, and nothing else
    // of its row changes.
    let repository = env.store.sync_state("typed", "repository").await.unwrap();
    assert_eq!(repository.schema, Some(format!("\n{STAGE_OVERLAY}")));
    assert_eq!(
        SyncState {
            schema: None,
            ..repository.clone()
        },
        repository_before
    );
    m.shutdown().await;

    // The next start (gated: nothing is listed) applies Decision 6 in full:
    // issue and branch restart their listings, each recording its schema
    // (which only a restart writes); repository keeps its listing.
    let gate = Arc::new(Semaphore::new(0));
    let _m = start_typed_gated(&env, &gate).await;
    let issue = env.store.sync_state("typed", "issue").await.unwrap();
    assert_eq!(
        (issue.cursor, issue.schema),
        (None, Some(issue_schema_with_risk()))
    );
    assert_eq!(
        env.store
            .sync_state("typed", "branch")
            .await
            .unwrap()
            .schema,
        Some(typed_manifest().resource("branch").unwrap().fingerprint())
    );
    let again = env.store.sync_state("typed", "repository").await.unwrap();
    assert_eq!(
        (again.schema, again.next_due_at),
        (repository.schema, repository.next_due_at)
    );
}

// ---------------------------------------------------------------------------
// The readers of records read the effective declaration

/// Overrides that give the typed `issue` two roles, an added `health` field, an
/// added plain field and a category for a value the plugin gives none.
const READERS: &str = r#"{"resources":[{"kind":"issue","fields":[{"key":"summary","role":"body"},{"key":"repository","role":"repository"},{"key":"risk","label":"Sekrit Risk","type":"enum","role":"health"},{"key":"team","label":"Team","type":"text"}],"values":[{"field":"status","value":"triaged-by-robot","category":"doing","label":"Triaged"}]}]}"#;

/// The four issues of the fixture's table with `risk` and `team` given to
/// some: `c`'s risk is a number and `d`'s team a list.
fn reader_issues() -> Vec<Item> {
    let mut issues = fixture_issues();
    let extra = [
        ("a", json!({"risk": "sekrit-high", "team": "sekrit-core"})),
        ("b", json!({"risk": "sekrit-low"})),
        ("c", json!({"risk": 5})),
        ("d", json!({"team": ["x"]})),
    ];
    for (item, (id, more)) in issues.iter_mut().zip(extra) {
        assert_eq!(item.id, id);
        if let (Some(fields), Some(more)) = (item.fields.as_object_mut(), more.as_object()) {
            fields.extend(more.clone());
        }
    }
    issues
}

/// Stores `overrides` for the typed plugin, starts it and runs it once over
/// `issues`, as one complete listing.
async fn start_with_overrides(env: &Env, overrides: &str, issues: Vec<Item>) -> PluginManager {
    env.store
        .set_plugin_vocabulary("typed", Some(overrides), env.now())
        .await
        .unwrap_or_else(|e| panic!("cannot store the overrides: {e}"));
    let rt = Scripted::new(move |req| ok(typed_listing(&req, issues.clone())));
    let m = env
        .start(vec![builtin(typed_manifest(), rt.runtime())])
        .await;
    m.run_due().await;
    // The overrides fit: every test below reads them applied.
    let skipped = m
        .vocabulary("typed")
        .map(|v| v.not_honoured)
        .unwrap_or_else(|e| panic!("no vocabulary: {e}"));
    assert!(skipped.is_empty(), "{skipped:?}");
    m
}

#[tokio::test]
async fn the_status_shows_what_the_overrides_add() {
    let env = env().await;
    let m = start_with_overrides(&env, READERS, reader_issues()).await;
    let issue = resource(&status(&m, "typed").await, "issue").clone();
    let field = |k: &str| issue.fields.iter().find(|f| f.key == k).unwrap().clone();
    let team = field("team");
    assert_eq!(
        (
            team.label.as_str(),
            team.ty.as_str(),
            team.role.clone(),
            team.filterable
        ),
        ("Team", "text", None, false)
    );
    assert_eq!(
        (field("risk").role.as_deref(), field("risk").filterable),
        (Some("health"), true)
    );
    assert_eq!(field("summary").role.as_deref(), Some("body"));
    assert!(field("status")
        .values
        .iter()
        .any(|v| v.value == "triaged-by-robot" && v.category.as_deref() == Some("doing")));
    // The catalog reads the same status.
    let catalog = m.catalog().await;
    assert!(catalog.plugins.iter().any(|p| p.id == "typed"
        && p.resources
            .iter()
            .any(|r| r.fields.iter().any(|f| f.key == "risk"))));
}

#[tokio::test]
async fn listings_filter_and_list_values_by_an_added_field() {
    let env = env().await;
    let m = start_with_overrides(&env, READERS, reader_issues()).await;
    assert_eq!(
        issue_ids(&m, filtered(json!({"risk": ["sekrit-high"]}))).await,
        ["a"]
    );
    assert_eq!(
        m.values("typed", "issue", "risk").await.unwrap(),
        (
            vec!["sekrit-high".to_string(), "sekrit-low".to_string()],
            false
        )
    );
    // A field the overrides do not index is not a filter.
    assert!(matches!(
        m.items("typed", "issue", filtered(json!({"team": ["sekrit-core"]})))
            .await,
        Err(ManagerError::InvalidFilter(_))
    ));
}

#[tokio::test]
async fn a_value_that_does_not_fit_an_added_field_is_kept_and_reads_as_no_value() {
    // Review Focus 2: `c`'s risk is a number and `d`'s team a list.
    logs();
    let env = env().await;
    let m = start_with_overrides(&env, READERS, reader_issues()).await;
    assert_eq!(issue_ids(&m, limit(50)).await.len(), 4);
    assert_eq!(
        resource(&status(&m, "typed").await, "issue").last_error,
        None
    );
    assert!(!issue_ids(&m, filtered(json!({"risk": ["5"]})))
        .await
        .contains(&"c".to_string()));
    assert_eq!(
        m.values("typed", "issue", "risk").await.unwrap().0,
        ["sekrit-high", "sekrit-low"]
    );
    let lines = daemon_log_lines();
    assert!(
        !lines.iter().any(|l| l.to_lowercase().contains("sekrit")),
        "{lines:?}"
    );
}

#[tokio::test]
async fn a_ticket_reads_its_roles_from_the_overrides() {
    let env = env().await;
    let m = start_with_overrides(&env, READERS, reader_issues()).await;
    let t = m.ticket("typed", "issue", "a").await.unwrap();
    assert_eq!(
        (t.body.as_deref(), t.repository.as_deref()),
        (Some("Crash on save"), Some("r1"))
    );
}

#[tokio::test]
async fn the_monitors_read_the_added_roles() {
    let env = env().await;
    let m = start_with_overrides(&env, READERS, reader_issues()).await;
    let (watched, _) = m.monitor_inputs();
    let issue = watched
        .iter()
        .find(|w| w.plugin_id == "typed" && w.decl.kind == "issue")
        .unwrap();
    assert_eq!(issue.decl.role_field(Role::Health).unwrap().key, "risk");
    // `GET /v1/records` reads the same inputs: a shape filter on the `repository` role, which only
    // the override gives the typed issue, finds the two issues of `r1` (a `ref` condition is the id).
    let found = records_by_shape(
        &env.store,
        &watched,
        "ticket",
        Some(&json!({"repository": "r1"})),
        ShapeSort::Title(SortDir::Asc),
        50,
        env.now(),
    )
    .await
    .unwrap_or_else(|e| panic!("the shape query failed: {e}"));
    assert_eq!(
        found
            .records
            .iter()
            .map(|r| r.item.id.as_str())
            .collect::<Vec<_>>(),
        ["a", "d"]
    );
    // Decision 4: `risk`'s values carry no tone, so a `health` condition matches no record (no error).
    let found = records_by_shape(
        &env.store,
        &watched,
        "ticket",
        Some(&json!({"health": ["warn", "ok"]})),
        ShapeSort::Title(SortDir::Asc),
        50,
        env.now(),
    )
    .await
    .unwrap_or_else(|e| panic!("the health query failed: {e}"));
    assert!(found.records.is_empty() && found.left_out.is_empty());
}

#[tokio::test]
async fn a_sweep_takes_a_record_out_of_an_added_field_s_values() {
    // A second complete listing without `a`.
    let env = env().await;
    env.store
        .set_plugin_vocabulary("typed", Some(READERS), env.now())
        .await
        .unwrap();
    let listings = AtomicUsize::new(0);
    let rt = Scripted::new(move |req| {
        let mut issues = reader_issues();
        if req.resource == "issue" && listings.fetch_add(1, Ordering::SeqCst) > 0 {
            issues.remove(0);
        }
        ok(typed_listing(&req, issues))
    });
    let m = env
        .start(vec![builtin(typed_manifest(), rt.runtime())])
        .await;
    m.run_due().await;
    assert_eq!(
        issue_ids(&m, filtered(json!({"risk": ["sekrit-high"]}))).await,
        ["a"]
    );
    env.advance(Duration::from_secs(61)).await;
    m.run_due().await;
    assert!(issue_ids(&m, filtered(json!({"risk": ["sekrit-high"]})))
        .await
        .is_empty());
    assert_eq!(issue_ids(&m, limit(50)).await.len(), 3);
    assert_eq!(
        m.values("typed", "issue", "risk").await.unwrap().0,
        ["sekrit-low"]
    );
}

/// The functions of `source` (up to its test module), each as its name and
/// its text with every whitespace character removed: rustfmt splits
/// `plugin.manifest.resource(resource)` over three lines, which a line match
/// misses. A function starts at a line whose code is `fn `, after any `pub…`
/// and `async `; the name is what follows up to `(` or `<`.
fn functions_of(source: &str) -> Vec<(String, String)> {
    let body = source.split("#[cfg(test)]").next().unwrap_or(source);
    let mut functions: Vec<(String, String)> = Vec::new();
    for line in body.lines() {
        let mut code = line.trim_start();
        for prefix in ["pub(super) ", "pub(crate) ", "pub ", "async "] {
            code = code.strip_prefix(prefix).unwrap_or(code);
        }
        if let Some(rest) = code.strip_prefix("fn ") {
            let name: String = rest.chars().take_while(|c| !"(<".contains(*c)).collect();
            functions.push((name, String::new()));
        }
        if let Some((_, text)) = functions.last_mut() {
            text.extend(line.chars().filter(|c| !c.is_whitespace()));
        }
    }
    functions
}

/// A guard against a regression, not the proof: this reads source text, so it
/// can only notice a reader that stops naming `effective()` or a store call
/// that is handed `&plugin.manifest` again. That the readers serve the
/// overrides is proved by the behaviour tests above (the status, the
/// listings, the tickets, the monitors and the page that is stored after a
/// change).
#[test]
fn only_the_item_check_and_the_kinds_read_the_plugin_s_own_resources() {
    const OWN: [&str; 8] = [
        "fetch",
        "redaction_for",
        "read_stored",
        "prepare_stored",
        "build_managed",
        "persist_all",
        "provides",
        "settle_state",
    ];
    const RECORDS: [&str; 8] = [
        "items",
        "values",
        "ticket",
        "monitor_inputs",
        "store_page",
        "sweep",
        "status",
        "link_keys",
    ];
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/plugins");
    let mut all = Vec::new();
    for file in ["manager.rs", "manager/run.rs", "manager/status.rs"] {
        let source = std::fs::read_to_string(dir.join(file))
            .unwrap_or_else(|e| panic!("cannot read {file}: {e}"));
        all.extend(functions_of(&source));
    }
    // Each function that names the plugin's resources is one of the two lists, and a reader of
    // records reads them through `effective()`.
    for (name, text) in &all {
        if !(text.contains("manifest.resource(") || text.contains("manifest.resources()")) {
            continue;
        }
        let own = OWN.contains(&name.as_str());
        assert!(
            own || RECORDS.contains(&name.as_str()),
            "{name} reads the plugin's resources"
        );
        assert!(
            own || text.contains("effective()"),
            "{name} reads records through the plugin's own manifest"
        );
    }
    // Every reader of records exists and names `effective()`.
    for name in RECORDS {
        let found: Vec<_> = all.iter().filter(|(n, _)| n == name).collect();
        assert!(!found.is_empty(), "no function {name}");
        for (_, text) in found {
            assert!(text.contains("effective()"), "{name} reads no effective()");
            if name == "store_page" || name == "sweep" {
                assert!(
                    !text.contains("&plugin.manifest"),
                    "{name} hands the plugin's own manifest to the store"
                );
            }
        }
    }
}

/// Repositories with the ids `ids`, which declare no fields.
fn repositories(ids: &[&str]) -> Vec<Item> {
    ids.iter()
        .map(|id| Item::new(*id, format!("Repository {id}")))
        .collect()
}

#[tokio::test]
async fn a_cascade_restarts_the_childrens_listing_in_the_manager_too() {
    let mut env = env().await;
    // `repository` lists r1 and r2 the first time and r2 only after that,
    // each a complete listing; `issue` answers `typed_pages`, whose a and d
    // are r1's.
    let listings = AtomicUsize::new(0);
    let rt = Scripted::new(move |req| {
        ok(match req.resource.as_str() {
            "repository" => {
                let ids: &[&str] = match listings.fetch_add(1, Ordering::SeqCst) {
                    0 => &["r1", "r2"],
                    _ => &["r2"],
                };
                page(repositories(ids), None, true)
            }
            _ => typed_pages(&req),
        })
    });
    let m = env
        .start_cfg(
            vec![builtin(typed_manifest(), rt.runtime())],
            no_secrets(),
            two_pages_a_run(),
        )
        .await;
    m.run_due().await;
    assert_eq!(
        issue_cursors(&rt),
        [None, Some("1".into())],
        "stopped at \"2\""
    );
    env.drain();

    m.sync_now("typed", "repository").await.unwrap();
    m.run_due().await;
    // r1's issues a and d went with r1 (no event names them), and the issue
    // listing, due at once, started again from the beginning, not from the
    // "2" it had stopped at (the script lists a and d again: what this pins
    // is where the listing starts).
    assert_eq!(
        synced(&env.drain()),
        [ev("typed", "repository", 0, 1), ev("typed", "issue", 2, 0)]
    );
    assert_eq!(
        issue_cursors(&rt),
        [None, Some("1".into()), None, Some("1".into())]
    );
    assert_eq!(
        env.store
            .sync_state("typed", "issue")
            .await
            .unwrap()
            .cursor
            .as_deref(),
        Some("2")
    );
    assert_eq!(issue_ids(&m, sorted("title")).await, ["a", "b", "c", "d"]);
}

/// Resolves every secret while `on` is set, and none otherwise; counts how
/// often it is asked (each run that gets past its commands asks).
struct OnOrOff {
    on: Arc<AtomicBool>,
    asked: Arc<AtomicUsize>,
}

#[async_trait]
impl SecretSource for OnOrOff {
    async fn get(&self, _: &PluginId, _: &str) -> Result<Option<Secret>, SecretError> {
        self.asked.fetch_add(1, Ordering::SeqCst);
        Ok(self
            .on
            .load(Ordering::SeqCst)
            .then(|| Secret::new("some-value")))
    }
}

#[tokio::test]
async fn a_plugin_held_for_a_secret_does_not_run_a_restarted_listing_until_it_resolves() {
    let mut env = env().await;
    // The typed fixture with one secret, which needs the one host.
    let typed = Manifest::parse(&format!(
        "hosts = [\"api.example.com\"]\n{}\n[[secrets]]\nkey = \"token\"\nlabel = \"Token\"\n",
        include_str!("../../plugin-protocol/tests/fixtures/typed.toml")
    ))
    .unwrap();
    let signed_in = Arc::new(AtomicBool::new(true));
    let asked = Arc::new(AtomicUsize::new(0));
    // As in the cascade test above, and the secret stops resolving while the
    // second listing of `repository` (the one without r1) runs.
    let (listings, revoke) = (AtomicUsize::new(0), signed_in.clone());
    let rt = Scripted::new(move |req| {
        ok(match req.resource.as_str() {
            "repository" => {
                let ids: &[&str] = match listings.fetch_add(1, Ordering::SeqCst) {
                    0 => &["r1", "r2"],
                    1 => {
                        revoke.store(false, Ordering::SeqCst);
                        &["r2"]
                    }
                    _ => &["r2"],
                };
                page(repositories(ids), None, true)
            }
            _ => typed_pages(&req),
        })
    });
    let repository_calls = |rt: &Scripted| {
        rt.requests()
            .iter()
            .filter(|r| r.resource == "repository")
            .count()
    };
    let m = env
        .start_cfg(
            vec![builtin(typed, rt.runtime())],
            Arc::new(OnOrOff {
                on: signed_in.clone(),
                asked: asked.clone(),
            }),
            two_pages_a_run(),
        )
        .await;
    m.run_due().await;
    assert_eq!(issue_cursors(&rt), [None, Some("1".into())]);
    env.drain();

    // The cascade restarts `issue`, due at once; its run finds no secret and
    // holds the plugin without calling it.
    m.sync_now("typed", "repository").await.unwrap();
    m.run_due().await;
    assert_eq!(synced(&env.drain()), [ev("typed", "repository", 0, 1)]);
    assert_eq!(issue_cursors(&rt), [None, Some("1".into())]);
    assert_eq!(
        status(&m, "typed").await.state,
        PluginState::NeedsAuth {
            missing: vec!["token".into()],
            message: "token: nothing is configured for it".into()
        }
    );
    assert_eq!(
        env.store.sync_state("typed", "issue").await.unwrap().cursor,
        None,
        "the restart is stored"
    );
    // Held: the restarted listing stays due and no run starts, of it or of
    // anything else, an hour later either (no run asks for the secret).
    let asked_when_held = asked.load(Ordering::SeqCst);
    env.advance(secs(3600)).await;
    m.run_due().await;
    assert_eq!(asked.load(Ordering::SeqCst), asked_when_held);
    assert_eq!(issue_cursors(&rt), [None, Some("1".into())]);
    assert_eq!(repository_calls(&rt), 2);
    assert!(matches!(
        status(&m, "typed").await.state,
        PluginState::NeedsAuth { .. }
    ));
    assert!(synced(&env.drain()).is_empty());

    // The secret resolves and the plugin is synced: the restarted listing
    // runs once, from the beginning.
    signed_in.store(true, Ordering::SeqCst);
    m.sync_now("typed", "repository").await.unwrap();
    m.run_due().await;
    assert_eq!(status(&m, "typed").await.state, PluginState::Ready);
    assert_eq!(repository_calls(&rt), 3);
    assert_eq!(
        issue_cursors(&rt),
        [None, Some("1".into()), None, Some("1".into())]
    );
    assert_eq!(synced(&env.drain()), [ev("typed", "issue", 2, 0)]);
    assert_eq!(
        env.store
            .sync_state("typed", "issue")
            .await
            .unwrap()
            .cursor
            .as_deref(),
        Some("2")
    );
    assert_eq!(issue_ids(&m, sorted("title")).await, ["a", "b", "c", "d"]);
}

#[tokio::test]
async fn items_sorts_filters_and_lists_children_as_declared() {
    let env = env().await;
    let rt = Scripted::new(|req| ok(typed_listing(&req, fixture_issues())));
    let m = env
        .start(vec![builtin(typed_manifest(), rt.runtime())])
        .await;
    m.run_due().await;

    for (sort, ids) in [
        ("comments:desc", ["c", "b", "a", "d"]),
        ("comments", ["a", "b", "c", "d"]),
        ("comments:asc", ["a", "b", "c", "d"]),
        ("title:desc", ["d", "c", "b", "a"]),
    ] {
        assert_eq!(issue_ids(&m, sorted(sort)).await, ids, "{sort}");
    }
    assert_eq!(
        issue_ids(&m, filtered(json!({"status": ["open"]}))).await,
        ["a", "d"]
    );
    assert_eq!(issue_ids(&m, children_of("r2")).await, ["b", "c"]);
    let all = ItemsRequest {
        sort: Some("comments:desc".into()),
        filter: Some(json!({"labels": ["bug"]})),
        parent: Some("r2".into()),
        ..limit(50)
    };
    assert_eq!(issue_ids(&m, all).await, ["b"]);

    // Review Focus 4: a token is good only for the query it was made for.
    let first = m
        .items(
            "typed",
            "issue",
            ItemsRequest {
                limit: 1,
                ..sorted("comments")
            },
        )
        .await
        .unwrap();
    let reused = ItemsRequest {
        after: first.next,
        ..sorted("comments:desc")
    };
    assert!(matches!(
        m.items("typed", "issue", reused).await,
        Err(ManagerError::Store(StoreError::BadCursor))
    ));

    assert_eq!(
        m.values("typed", "issue", "labels").await.unwrap(),
        (vec!["bug".to_string(), "ui".into()], false)
    );
    assert_eq!(
        m.values("typed", "issue", "status").await.unwrap().0,
        ["closed", "open", "triaged-by-robot"]
    );
}

#[tokio::test]
async fn items_refuses_what_the_manifest_does_not_allow() {
    let env = env().await;
    let rt = Scripted::new(|req| ok(typed_listing(&req, vec![])));
    let m = env
        .start(vec![builtin(typed_manifest(), rt.runtime())])
        .await;
    let e = |resource: &'static str, req: ItemsRequest| {
        let m = &m;
        async move { m.items("typed", resource, req).await.unwrap_err() }
    };

    assert!(
        matches!(e("issue", sorted("summary")).await, ManagerError::InvalidSort(f) if f == "summary")
    );
    assert!(matches!(
        e("issue", sorted("comments:sideways")).await,
        ManagerError::InvalidSort(f) if f == "comments:sideways"
    ));
    assert!(
        matches!(e("issue", sorted("labels")).await, ManagerError::InvalidSort(f) if f == "labels")
    );
    assert!(
        matches!(e("issue", sorted("nope:desc")).await, ManagerError::InvalidSort(f) if f == "nope")
    );
    assert_eq!(
        ManagerError::InvalidSort("summary".into()).to_string(),
        "cannot sort by summary"
    );
    assert!(matches!(
        e("issue", filtered(json!({"plain": {"contains": "x"}}))).await,
        ManagerError::InvalidFilter(FilterError::NotFilterable(_))
    ));
    assert!(matches!(
        e("issue", filtered(json!({"nope": true}))).await,
        ManagerError::InvalidFilter(FilterError::UnknownField(f)) if f == "nope"
    ));
    assert!(matches!(
        e("issue", filtered(json!(["open"]))).await,
        ManagerError::InvalidFilter(FilterError::NotAnObject)
    ));
    assert!(matches!(
        e("repository", children_of("r1")).await,
        ManagerError::InvalidFilter(FilterError::UnknownField(f)) if f == "parent"
    ));

    // `values` lists only a filterable text, enum, tags, link or ref field.
    for field in [
        "comments",
        "created_at",
        "private",
        "home",
        "plain",
        "title",
        "updated_at",
    ] {
        assert!(
            matches!(
                m.values("typed", "issue", field).await,
                Err(ManagerError::InvalidFilter(FilterError::NotFilterable(f))) if f == field
            ),
            "{field}"
        );
    }
    assert!(matches!(
        m.values("typed", "issue", "nope").await,
        Err(ManagerError::InvalidFilter(FilterError::UnknownField(f))) if f == "nope"
    ));
    assert!(matches!(
        m.values("typed", "nope", "labels").await,
        Err(ManagerError::UnknownResource)
    ));
    assert!(matches!(
        m.values("nope", "issue", "labels").await,
        Err(ManagerError::UnknownPlugin)
    ));
}

#[tokio::test]
async fn values_lists_at_most_two_hundred() {
    let env = env().await;
    let rt = Scripted::new(|req| {
        let issues = (0..201)
            .map(|n| issue(&format!("i{n}"), json!({"summary": format!("s{n:03}")})))
            .collect();
        ok(typed_listing(&req, issues))
    });
    let m = env
        .start(vec![builtin(typed_manifest(), rt.runtime())])
        .await;
    m.run_due().await;

    let (values, more) = m.values("typed", "issue", "summary").await.unwrap();
    assert_eq!(values.len(), 200);
    assert_eq!((values[0].as_str(), values[199].as_str()), ("s000", "s199"));
    assert!(more);
}

// ---------------------------------------------------------------------------
// Command-line programs
//
// Every command is a shell script the test writes into its own directory, which
// is the manager's only search path: nothing installed on the machine is
// found or run. Real processes run while the clock is frozen, so their 10 s
// timeout cannot fire early.

const GH_COMMAND: &str = "[[commands]]\nname = \"gh\"\nlabel = \"GitHub CLI\"\n\
                       min_version = \"2.40.0\"\ninstall_url = \"https://cli.github.com\"\n\
                       install = { mise = \"gh\", brew = \"gh\" }\n";
const GH_TOKEN: &str = "[[secrets]]\nkey = \"token\"\nlabel = \"GitHub sign-in\"\n\
                        help = \"Run: gh auth login\"\n\
                        from_command = { command = \"gh\", args = [\"auth\", \"token\"] }\n";

fn commands_cfg(dir: &Path) -> ManagerConfig {
    ManagerConfig {
        commands: CommandFinder::new(vec![dir.to_path_buf()]),
        ..ManagerConfig::default()
    }
}

/// Writes an executable shell script `name` into `dir`.
fn script(dir: &Path, name: &str, body: &str) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let path = dir.join(name);
    std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    path
}

/// A fake `gh` that logs each run's arguments to `<dir>/gh.log`, prints
/// `version_line` for `--version` and runs `auth` for `auth token`.
fn fake_gh(dir: &Path, version_line: &str, auth: &str) {
    let log = dir.join("gh.log");
    script(
        dir,
        "gh",
        &format!(
            "echo \"$*\" >> '{}'\ncase \"$1\" in\n--version) echo '{version_line}' ;;\nauth) {auth} ;;\nesac",
            log.display()
        ),
    );
}

const SIGNED_IN: &str = "echo command-5ecret";

/// Every run of the fake `gh`, as its arguments.
fn gh_runs(dir: &Path) -> Vec<String> {
    std::fs::read_to_string(dir.join("gh.log"))
        .map(|s| s.lines().map(str::to_owned).collect())
        .unwrap_or_default()
}

/// A fake `mise` that logs its arguments, one per line, to `<dir>/mise.log`
/// and then runs `then`.
fn fake_mise(dir: &Path, then: &str) {
    let log = dir.join("mise.log");
    script(
        dir,
        "mise",
        &format!(
            "for a in \"$@\"; do echo \"$a\" >> '{}'; done\n{then}",
            log.display()
        ),
    );
}

/// What the fake `mise` runs to install a fake `gh` that is signed in.
fn installs_gh(dir: &Path) -> String {
    let gh = dir.join("gh");
    format!(
        "printf '#!/bin/sh\\ncase \"$1\" in --version) echo gh version 2.41.0 ;; *) echo command-5ecret ;; esac\\n' > '{0}'; chmod 755 '{0}'",
        gh.display()
    )
}

fn gh_hints() -> std::collections::BTreeMap<String, String> {
    [("brew", "gh"), ("mise", "gh")]
        .into_iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

fn missing_gh(reason: &str) -> MissingCommand {
    MissingCommand {
        name: "gh".into(),
        label: "GitHub CLI".into(),
        reason: reason.into(),
        install_url: Some("https://cli.github.com/".into()),
        install: gh_hints(),
    }
}

/// The commands of a `NeedsSetup` state, and its message.
fn needs_setup(state: &PluginState) -> (&[MissingCommand], &str) {
    match state {
        PluginState::NeedsSetup { commands, message } => (commands, message),
        other => panic!("expected NeedsSetup, got {other:?}"),
    }
}

/// Everything statuses and events said, as text.
fn said(statuses: &[PluginStatus], events: &[EventKind]) -> String {
    let mut text = serde_json::to_string(statuses).unwrap();
    for e in events {
        text.push_str(&serde_json::to_string(e).unwrap());
    }
    text
}

/// Writes `<home>/secrets.toml` with `mode`, as an editor that saves to a
/// new file and renames it does.
fn write_secrets(home: &Path, text: &str, mode: u32) {
    use std::os::unix::fs::PermissionsExt;
    let new = home.join("secrets.toml.new");
    std::fs::write(&new, text).unwrap();
    std::fs::set_permissions(&new, std::fs::Permissions::from_mode(mode)).unwrap();
    std::fs::rename(&new, home.join("secrets.toml")).unwrap();
}

/// A secret of the overview.
fn secret_of<'a>(o: &'a SecretsOverview, plugin: &str, key: &str) -> &'a SecretStatus {
    o.plugins
        .iter()
        .find(|p| p.plugin_id == plugin)
        .and_then(|p| p.secrets.iter().find(|s| s.key == key))
        .unwrap_or_else(|| panic!("{plugin}.{key} is in the overview"))
}

/// Removes a variable the test set when dropped, also when an assertion
/// fails first.
struct Unset(&'static str);

impl Unset {
    fn set(name: &'static str, value: &str) -> Unset {
        std::env::set_var(name, value);
        Unset(name)
    }
}

impl Drop for Unset {
    fn drop(&mut self) {
        std::env::remove_var(self.0);
    }
}

#[tokio::test]
async fn a_builtin_plugin_with_a_missing_command_needs_setup_and_is_not_called() {
    let mut env = env().await;
    let dir = tempfile::tempdir().unwrap();
    let rt = Scripted::new(|req| ok(three_pages(req.cursor.as_deref())));
    let m = env
        .start_cfg(
            vec![builtin(
                manifest("needs-gh", &[("items", 60)], GH_COMMAND),
                rt.runtime(),
            )],
            no_secrets(),
            commands_cfg(dir.path()),
        )
        .await;
    m.run_due().await;

    assert_eq!(rt.calls(), 0);
    let s = status(&m, "needs-gh").await;
    let (commands, message) = needs_setup(&s.state);
    assert_eq!(commands, [missing_gh("not installed")]);
    assert!(message.contains("GitHub CLI (gh)"), "{message}");
    assert!(message.contains("not installed"), "{message}");
    // The last event says so, and that nothing syncs.
    let events = env.drain();
    let last = *updates(&events, "needs-gh")
        .last()
        .expect("a PluginUpdated");
    assert_eq!(last.state, s.state);
    assert!(!resource(last, "items").syncing, "{last:?}");

    // Held: time passing does not run it.
    env.advance(secs(3600)).await;
    m.run_due().await;
    assert_eq!(rt.calls(), 0);

    // Once the command is there, `sync_now` checks again and the plugin runs.
    fake_gh(dir.path(), "gh version 2.41.0 (2024-01-09)", SIGNED_IN);
    m.sync_now("needs-gh", "items").await.unwrap();
    m.run_due().await;
    assert_eq!(rt.calls(), 3);
    assert_eq!(status(&m, "needs-gh").await.state, PluginState::Ready);
}

// One plugin list and one `CommandFinder` for the manager and the secrets
// service: what the manager holds a plugin for and what the overview shows
// of its secret agree.
#[tokio::test]
async fn a_missing_command_needs_setup_and_its_secret_is_unavailable_with_the_same_sentence() {
    let env = env().await;
    let (dir, home) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let rt = Scripted::new(|req| ok(three_pages(req.cursor.as_deref())));
    let (m, service) = env
        .start_served(
            vec![builtin(
                manifest(
                    "unfound",
                    &[("items", 60)],
                    &format!("{GH_COMMAND}{GH_TOKEN}"),
                ),
                rt.runtime(),
            )],
            home.path(),
            commands_cfg(dir.path()),
        )
        .await;
    m.run_due().await;

    assert_eq!(rt.calls(), 0);
    let s = status(&m, "unfound").await;
    let (commands, message) = needs_setup(&s.state);
    assert_eq!(commands, [missing_gh("not installed")]);
    assert_eq!(message, "needs GitHub CLI (gh): not installed");
    let o = service
        .check(CheckScope::Plugin("unfound".into()))
        .await
        .unwrap();
    let token = secret_of(&o, "unfound", "token");
    assert_eq!(
        (&token.origin, token.state, token.message.as_deref()),
        (
            &SecretOrigin::PluginCommand {
                command: "gh".into(),
                label: "GitHub CLI".into()
            },
            SecretState::Unavailable,
            Some(message)
        )
    );
}

#[tokio::test]
async fn a_command_too_old_or_without_a_readable_version_needs_setup_saying_why() {
    let env = env().await;
    let dir = tempfile::tempdir().unwrap();
    let rt = Scripted::new(|_| ok(page(vec![], None, true)));
    fake_gh(dir.path(), "gh version 2.30.1 (2023-05-01)", SIGNED_IN);
    let m = env
        .start_cfg(
            vec![builtin(
                manifest("aged", &[("items", 60)], GH_COMMAND),
                rt.runtime(),
            )],
            no_secrets(),
            commands_cfg(dir.path()),
        )
        .await;
    m.run_due().await;
    let s = status(&m, "aged").await;
    let (commands, message) = needs_setup(&s.state);
    assert_eq!(
        commands,
        [missing_gh("older than the required version 2.40.0")]
    );
    // What the command printed is never repeated, not even its version.
    assert!(!message.contains("2.30.1"), "{message}");

    fake_gh(dir.path(), "gh development build", SIGNED_IN);
    m.set_settings("aged", json!({})).await.unwrap();
    m.run_due().await;
    let s = status(&m, "aged").await;
    let (commands, message) = needs_setup(&s.state);
    assert_eq!(commands, [missing_gh("could not read its version")]);
    assert!(!message.contains("development"), "{message}");
    assert_eq!(rt.calls(), 0);
}

#[tokio::test]
async fn the_command_check_is_kept_for_60_s_and_sync_now_settings_and_enabling_check_again() {
    let env = env().await;
    let dir = tempfile::tempdir().unwrap();
    fake_gh(dir.path(), "gh version 2.41.0", SIGNED_IN);
    let rt = Scripted::new(|_| ok(page(vec![], None, true)));
    let m = env
        .start_cfg(
            vec![builtin(
                manifest("cached", &[("a", 60), ("b", 60)], GH_COMMAND),
                rt.runtime(),
            )],
            no_secrets(),
            commands_cfg(dir.path()),
        )
        .await;
    let checks = || gh_runs(dir.path()).len();

    // t=0: both resources run; the second uses the first's check.
    m.run_due().await;
    assert_eq!((rt.calls(), checks()), (2, 1));

    // t=30: sync_now checks again.
    env.advance(secs(30)).await;
    m.sync_now("cached", "a").await.unwrap();
    m.run_due().await;
    assert_eq!((rt.calls(), checks()), (3, 2));

    // t=61: `b` is due; the check from t=30 still holds.
    env.advance(secs(31)).await;
    m.run_due().await;
    assert_eq!((rt.calls(), checks()), (4, 2));

    // t=91: `a` is due; the check from t=30 is 61 s old.
    env.advance(secs(30)).await;
    m.run_due().await;
    assert_eq!((rt.calls(), checks()), (5, 3));

    // New settings and enabling check again, once for both runs.
    m.set_settings("cached", json!({})).await.unwrap();
    m.run_due().await;
    assert_eq!((rt.calls(), checks()), (7, 4));
    m.set_enabled("cached", true).await.unwrap();
    m.run_due().await;
    assert_eq!((rt.calls(), checks()), (9, 5));
    assert!(gh_runs(dir.path()).iter().all(|r| r == "--version"));
}

#[tokio::test]
async fn an_installed_plugin_declaring_a_command_is_never_run() {
    let env = env().await;
    let dir = tempfile::tempdir().unwrap();
    // The command is there, signed in, and new enough.
    fake_gh(dir.path(), "gh version 2.41.0", SIGNED_IN);
    let home = tempfile::tempdir().unwrap();
    let rt = Scripted::new(|req| ok(three_pages(req.cursor.as_deref())));
    let (m, _service) = env
        .start_served(
            vec![installed(
                manifest(
                    "third",
                    &[("items", 60)],
                    &format!("{GH_COMMAND}{GH_TOKEN}"),
                ),
                rt.runtime(),
            )],
            home.path(),
            commands_cfg(dir.path()),
        )
        .await;
    let want = PluginState::NeedsSetup {
        commands: vec![MissingCommand {
            name: "gh".into(),
            label: "GitHub CLI".into(),
            reason: "needs approval".into(),
            install_url: None,
            install: Default::default(),
        }],
        message: "command-line programs need approval, which is not built yet".into(),
    };

    // Listed so even while disabled, and enabling does not change it.
    let s = status(&m, "third").await;
    assert!(!s.enabled);
    assert_eq!(s.state, want);
    let s = m.set_enabled("third", true).await.unwrap();
    assert_eq!(s.state, want);
    m.run_due().await;
    assert!(matches!(
        m.sync_now("third", "items").await,
        Err(ManagerError::Disabled)
    ));
    env.advance(secs(3600)).await;
    m.run_due().await;
    m.set_settings("third", json!({})).await.unwrap();
    m.run_due().await;

    assert_eq!(rt.calls(), 0);
    assert_eq!(status(&m, "third").await.state, want);
    assert!(matches!(
        m.install_command("third", "gh").await,
        Err(ManagerError::NotAllowed)
    ));
    // Its command was neither checked nor asked for a secret.
    assert_eq!(gh_runs(dir.path()), Vec::<String>::new());
}

// Only a built-in plugin's commands run, so only a built-in plugin can be a
// provider: a third party's plugin that declares the role (which needs one
// of its commands) is held as any installed plugin with commands is.
#[tokio::test]
async fn an_installed_plugin_declaring_the_secrets_role_is_held_and_runs_nothing() {
    let env = env().await;
    let dir = tempfile::tempdir().unwrap();
    // A command of that name is there: only the approval keeps it from running.
    fake_gh(dir.path(), "gh version 2.41.0", SIGNED_IN);
    let rt = Scripted::new(|req| ok(three_pages(req.cursor.as_deref())));
    let role = "[provides.secrets]\nreference_label = \"Path\"\n\n\
                [provides.secrets.command]\nname = \"gh\"\nargs = [\"get\", \"{reference}\"]\n";
    let manifest = manifest(
        "third-vault",
        &[("items", 60)],
        &format!("{GH_COMMAND}{role}"),
    );
    assert!(manifest.provides().secrets.is_some());
    let m = env
        .start_cfg(
            vec![installed(manifest, rt.runtime())],
            no_secrets(),
            commands_cfg(dir.path()),
        )
        .await;

    let s = m.set_enabled("third-vault", true).await.unwrap();
    assert!(
        matches!(
            &s.state,
            PluginState::NeedsSetup { message, .. }
                if message == "command-line programs need approval, which is not built yet"
        ),
        "{:?}",
        s.state
    );
    m.run_due().await;
    env.advance(secs(3600)).await;
    m.run_due().await;

    assert_eq!(rt.calls(), 0);
    // Its command was never run, not even to read its version.
    assert_eq!(gh_runs(dir.path()), Vec::<String>::new());
}

#[tokio::test]
async fn a_command_backed_secret_signs_a_builtin_plugin_in_after_the_configured_sources() {
    let mut env = env().await;
    let (dir, home) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    fake_gh(dir.path(), "gh version 2.41.0", SIGNED_IN);
    let rt = Scripted::new(|req| ok(three_pages(req.cursor.as_deref())));
    let extra = format!("{GH_COMMAND}{GH_TOKEN}");
    let (m, _service) = env
        .start_served(
            vec![builtin(
                manifest("signed", &[("items", 60)], &extra),
                rt.runtime(),
            )],
            home.path(),
            commands_cfg(dir.path()),
        )
        .await;
    m.run_due().await;
    assert_eq!(rt.calls(), 3);
    assert_eq!(status(&m, "signed").await.state, PluginState::Ready);
    assert_eq!(gh_runs(dir.path()), ["--version", "auth token"]);
    let text = said(&m.list().await, &env.drain());
    assert!(!text.contains("command-5ecret"), "{text}");
    m.shutdown().await;

    // An entry in secrets.toml wins: the command is not asked.
    std::fs::remove_file(dir.path().join("gh.log")).unwrap();
    let _unset = Unset::set("A1_MANAGER_ENTRY_M1", "entry-5ecret");
    write_secrets(
        home.path(),
        "[signed]\ntoken = { env = \"A1_MANAGER_ENTRY_M1\" }\n",
        0o600,
    );
    let (m, _service) = env
        .start_served(
            vec![builtin(
                manifest("signed", &[("items", 60)], &extra),
                rt.runtime(),
            )],
            home.path(),
            commands_cfg(dir.path()),
        )
        .await;
    m.set_settings("signed", json!({})).await.unwrap();
    m.run_due().await;
    assert_eq!(status(&m, "signed").await.state, PluginState::Ready);
    assert_eq!(gh_runs(dir.path()), ["--version"]);
}

/// Captured log output.
#[derive(Clone, Default)]
struct Logs(Arc<Mutex<Vec<u8>>>);

impl std::io::Write for Logs {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl Logs {
    fn text(&self) -> String {
        String::from_utf8_lossy(&self.0.lock().unwrap()).into_owned()
    }
}

/// Everything this test binary logs, from every test. Global on purpose: a
/// subscriber set for one thread misses events whose call site another
/// test's thread reached first (tracing caches the interest per call site).
fn logs() -> &'static Logs {
    static LOGS: std::sync::OnceLock<Logs> = std::sync::OnceLock::new();
    LOGS.get_or_init(|| {
        let logs = Logs::default();
        let sink = logs.clone();
        let subscriber = tracing_subscriber::fmt()
            .with_writer(move || sink.clone())
            .with_ansi(false)
            .with_max_level(tracing::Level::TRACE)
            .finish();
        tracing::subscriber::set_global_default(subscriber).expect("the only global subscriber");
        logs
    })
}

#[tokio::test]
async fn a_command_that_is_not_signed_in_needs_auth_with_its_help_and_none_of_its_output() {
    let logs = logs();
    let mut env = env().await;
    let (dir, home) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    fake_gh(
        dir.path(),
        "gh version 2.41.0",
        "echo out-5ecret; echo err-5ecret >&2; exit 1",
    );
    let rt = Scripted::new(|_| ok(page(vec![], None, true)));
    let without_help = GH_TOKEN.replace("help = \"Run: gh auth login\"\n", "");
    let (m, _service) = env
        .start_served(
            vec![
                builtin(
                    manifest(
                        "helped",
                        &[("items", 60)],
                        &format!("{GH_COMMAND}{GH_TOKEN}"),
                    ),
                    rt.runtime(),
                ),
                builtin(
                    manifest(
                        "unhelped",
                        &[("items", 60)],
                        &format!("{GH_COMMAND}{without_help}"),
                    ),
                    rt.runtime(),
                ),
            ],
            home.path(),
            commands_cfg(dir.path()),
        )
        .await;
    m.run_due().await;

    assert_eq!(rt.calls(), 0);
    assert_eq!(
        status(&m, "helped").await.state,
        PluginState::NeedsAuth {
            missing: vec!["token".into()],
            message: "token: GitHub CLI is not signed in. Run: gh auth login".into()
        }
    );
    assert_eq!(
        status(&m, "unhelped").await.state,
        PluginState::NeedsAuth {
            missing: vec!["token".into()],
            message: "token: GitHub CLI is not signed in".into()
        }
    );
    // The log is every thread's (see `logs`).
    let log = logs.text();
    assert!(
        log.lines()
            .any(|line| line.contains("a secret did not resolve")
                && line.contains("plugin=helped key=token state=signed_out")),
        "{log}"
    );
    // One missing secret is one warning, the service's: the manager's line
    // is a debug line that names the missing keys, not their sentences.
    assert!(
        log.lines().any(|line| line.contains("DEBUG")
            && line.contains("plugin=helped")
            && line.contains("missing=token")
            && !line.contains("not signed in")),
        "{log}"
    );
    assert!(
        !log.lines().any(
            |line| line.contains("WARN") && line.contains("token: GitHub CLI is not signed in")
        ),
        "{log}"
    );
    let text = said(&m.list().await, &env.drain()) + &log;
    assert!(!text.contains("5ecret"), "{text}");
}

/// Resolves every secret and records each `forget`, by plugin.
#[derive(Default)]
struct Forgetful(Mutex<Vec<String>>);

#[async_trait]
impl SecretSource for Forgetful {
    async fn get(&self, _: &PluginId, _: &str) -> Result<Option<Secret>, SecretError> {
        Ok(Some(Secret::new("some-value")))
    }

    fn forget(&self, plugin: &PluginId) {
        self.0.lock().unwrap().push(plugin.to_string());
    }
}

impl Forgetful {
    fn count(&self, id: &str) -> usize {
        self.0.lock().unwrap().iter().filter(|p| *p == id).count()
    }
}

#[tokio::test]
async fn an_auth_error_and_each_renewal_drop_the_plugins_cached_secrets() {
    let env = env().await;
    let source = Arc::new(Forgetful::default());
    let secret = "[[secrets]]\nkey = \"token\"\nlabel = \"Token\"\n";
    let first = Arc::new(AtomicBool::new(true));
    let rt = Scripted::new(move |req| {
        if first.swap(false, Ordering::SeqCst) {
            fail(CallError::Plugin(PluginError::Auth {
                message: "bad credentials".into(),
            }))
        } else {
            ok(three_pages(req.cursor.as_deref()))
        }
    });
    let calm = Scripted::new(|req| ok(three_pages(req.cursor.as_deref())));
    let m = env
        .start_with(
            vec![
                builtin(manifest("refused", &[("items", 60)], secret), rt.runtime()),
                builtin(manifest("calm", &[("items", 60)], secret), calm.runtime()),
            ],
            source.clone(),
        )
        .await;
    m.run_due().await;
    assert!(matches!(
        status(&m, "refused").await.state,
        PluginState::NeedsAuth { .. }
    ));
    assert_eq!(source.count("refused"), 1, "after the auth error");
    assert_eq!(
        source.count("calm"),
        0,
        "a run that succeeds keeps its values"
    );

    m.sync_now("refused", "items").await.unwrap();
    assert_eq!(source.count("refused"), 2, "sync_now");
    m.run_due().await;
    assert_eq!(status(&m, "refused").await.state, PluginState::Ready);
    m.set_settings("refused", json!({})).await.unwrap();
    assert_eq!(source.count("refused"), 3, "new settings");
    m.set_enabled("refused", true).await.unwrap();
    assert_eq!(source.count("refused"), 4, "enabling");
    m.set_enabled("refused", false).await.unwrap();
    assert_eq!(source.count("refused"), 4, "disabling");
    assert_eq!(source.count("calm"), 0);
}

#[tokio::test]
async fn after_a_fresh_sign_in_the_next_run_asks_the_command_again() {
    let env = env().await;
    let (dir, home) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    fake_gh(dir.path(), "gh version 2.41.0", "echo old-5ecret");
    let first = Arc::new(AtomicBool::new(true));
    let rt = Scripted::new(move |req| {
        if first.swap(false, Ordering::SeqCst) {
            fail(CallError::Plugin(PluginError::Auth {
                message: "GitHub rejected the token".into(),
            }))
        } else {
            ok(three_pages(req.cursor.as_deref()))
        }
    });
    let (m, _service) = env
        .start_served(
            vec![builtin(
                manifest(
                    "relogin",
                    &[("items", 60)],
                    &format!("{GH_COMMAND}{GH_TOKEN}"),
                ),
                rt.runtime(),
            )],
            home.path(),
            commands_cfg(dir.path()),
        )
        .await;
    m.run_due().await;
    assert!(matches!(
        status(&m, "relogin").await.state,
        PluginState::NeedsAuth { .. }
    ));
    assert_eq!(gh_runs(dir.path()), ["--version", "auth token"]);

    // `gh auth login` again: gh now prints another token, and within the
    // five minutes the old one would have stayed cached.
    fake_gh(dir.path(), "gh version 2.41.0", "echo new-5ecret");
    m.sync_now("relogin", "items").await.unwrap();
    m.run_due().await;
    assert_eq!(status(&m, "relogin").await.state, PluginState::Ready);
    assert_eq!(
        gh_runs(dir.path()),
        ["--version", "auth token", "--version", "auth token"]
    );
}

#[tokio::test]
async fn a_secrets_toml_entry_without_a_value_is_named_rather_than_the_command() {
    let env = env().await;
    let dir = tempfile::tempdir().unwrap();
    fake_gh(dir.path(), "gh version 2.41.0", SIGNED_IN);
    let home = tempfile::tempdir().unwrap();
    write_secrets(
        home.path(),
        "[pinned]\ntoken = { env = \"SMITHAGENTS_TEST_UNSET_PINNED_TOKEN\" }\n",
        0o600,
    );
    let rt = Scripted::new(|_| ok(page(vec![], None, true)));
    let (m, _service) = env
        .start_served(
            vec![builtin(
                manifest(
                    "pinned",
                    &[("items", 60)],
                    &format!("{GH_COMMAND}{GH_TOKEN}"),
                ),
                rt.runtime(),
            )],
            home.path(),
            commands_cfg(dir.path()),
        )
        .await;
    m.run_due().await;
    assert_eq!(rt.calls(), 0);
    assert_eq!(
        status(&m, "pinned").await.state,
        PluginState::NeedsAuth {
            missing: vec!["token".into()],
            message: "token: the variable SMITHAGENTS_TEST_UNSET_PINNED_TOKEN is not set".into()
        }
    );
    // The entry decides alone: gh was not asked for a token.
    assert_eq!(gh_runs(dir.path()), ["--version"]);
}

// A token pasted where a variable's name belongs is a name by the rule and
// never a set variable. The plugin's state names it, for the owner's app; no
// log line does, at any level: a log outlives the file's fix.
#[tokio::test]
async fn a_token_pasted_as_a_variable_s_name_is_in_no_log_line() {
    const PASTED: &str = "ghp_fake5ecret0000000000000000000000000000";
    let logs = logs();
    let env = env().await;
    let (dir, home) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    fake_gh(dir.path(), "gh version 2.41.0", SIGNED_IN);
    write_secrets(
        home.path(),
        &format!("[pasted-name]\ntoken = {{ env = \"{PASTED}\" }}\n"),
        0o600,
    );
    let rt = Scripted::new(|_| ok(page(vec![], None, true)));
    let (m, _service) = env
        .start_served(
            vec![builtin(
                manifest(
                    "pasted-name",
                    &[("items", 60)],
                    &format!("{GH_COMMAND}{GH_TOKEN}"),
                ),
                rt.runtime(),
            )],
            home.path(),
            commands_cfg(dir.path()),
        )
        .await;
    m.run_due().await;
    assert_eq!(
        status(&m, "pasted-name").await.state,
        PluginState::NeedsAuth {
            missing: vec!["token".into()],
            message: format!("token: the variable {PASTED} is not set")
        }
    );
    let log = logs.text();
    assert!(
        log.lines().any(|line| line
            .contains("a secret did not resolve: its entry's variable is not set")
            && line.contains("plugin=pasted-name key=token state=empty")),
        "{log}"
    );
    assert!(
        log.lines().any(|line| line.contains("DEBUG")
            && line.contains("plugin=pasted-name")
            && line.contains("missing=token")),
        "{log}"
    );
    assert!(!log.contains(PASTED), "{log}");
}

// Review Focus 1: while secrets.toml cannot be used, a built-in plugin whose
// own command is signed in does not fall back to it. Fixing the file is not
// enough for a plugin already held: it starts again when it is synced by
// hand (or enabled again, given settings, or at the daemon's next start), and
// the daemon is not restarted.
#[tokio::test]
async fn a_secrets_toml_that_cannot_be_used_holds_every_plugin_until_fixed_and_synced_by_hand() {
    let env = env().await;
    let (dir, home) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    fake_gh(dir.path(), "gh version 2.41.0", SIGNED_IN);
    write_secrets(home.path(), "[other-plug]\nkey = { env = \"X\" }\n", 0o666);
    let rt = Scripted::new(|req| ok(three_pages(req.cursor.as_deref())));
    let plain = "[[secrets]]\nkey = \"token\"\nlabel = \"Token\"\n";
    let (m, _service) = env
        .start_served(
            vec![
                builtin(
                    manifest("held", &[("items", 60)], &format!("{GH_COMMAND}{GH_TOKEN}")),
                    rt.runtime(),
                ),
                builtin(
                    manifest("held-plain", &[("items", 60)], plain),
                    rt.runtime(),
                ),
            ],
            home.path(),
            commands_cfg(dir.path()),
        )
        .await;
    m.run_due().await;

    assert_eq!(rt.calls(), 0);
    let held = |missing: &str| PluginState::NeedsAuth {
        missing: vec![missing.into()],
        message: "token: secrets.toml cannot be used: it is writable by group or others".into(),
    };
    assert_eq!(status(&m, "held").await.state, held("token"));
    assert_eq!(status(&m, "held-plain").await.state, held("token"));
    assert_eq!(gh_runs(dir.path()), ["--version"], "no fallback to gh");

    {
        use std::os::unix::fs::PermissionsExt;
        let path = home.path().join("secrets.toml");
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600)).unwrap();
    }
    m.sync_now("held", "items").await.unwrap();
    m.run_due().await;
    assert_eq!(rt.calls(), 3);
    assert_eq!(status(&m, "held").await.state, PluginState::Ready);
    assert_eq!(
        gh_runs(dir.path()),
        ["--version", "--version", "auth token"]
    );
}

// The daemon's start reads no secrets.toml, runs no plugin's command and
// resolves nothing: a run is the first to.
#[tokio::test]
async fn the_start_reads_no_secrets_toml_and_resolves_nothing() {
    let logs = logs();
    let mut env = env().await;
    let (dir, home) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    fake_gh(dir.path(), "gh version 2.41.0", SIGNED_IN);
    write_secrets(home.path(), "[quiet-start]\ntoken = {\n", 0o600);
    let rt = Scripted::new(|req| ok(three_pages(req.cursor.as_deref())));
    let (m, service) = env
        .start_served(
            vec![builtin(
                manifest(
                    "quiet-start",
                    &[("items", 60)],
                    &format!("{GH_COMMAND}{GH_TOKEN}"),
                ),
                rt.runtime(),
            )],
            home.path(),
            commands_cfg(dir.path()),
        )
        .await;

    // Nothing has yielded to the scheduler since the start.
    assert_eq!(gh_runs(dir.path()), Vec::<String>::new());
    let updated = |events: &[EventKind]| {
        events
            .iter()
            .filter(|e| **e == EventKind::SecretsUpdated {})
            .count()
    };
    assert_eq!(updated(&env.drain()), 0, "nothing was resolved");
    assert!(
        !logs.text().contains("plugin=quiet-start"),
        "{}",
        logs.text()
    );
    // A file read before would make this read a change, which is published.
    write_secrets(home.path(), "[other-plug]\nkey = { env = \"X\" }\n", 0o600);
    let o = service.overview().await;
    assert_eq!(updated(&env.drain()), 0, "the file was read at the start");
    assert_eq!(
        secret_of(&o, "quiet-start", "token").state,
        SecretState::Unchecked
    );

    m.run_due().await;
    assert_eq!(status(&m, "quiet-start").await.state, PluginState::Ready);
    assert_eq!(gh_runs(dir.path()), ["--version", "auth token"]);
}

#[tokio::test]
async fn installing_a_command_runs_mise_and_the_plugin_runs_at_once() {
    let mut env = env().await;
    let (dir, home) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    fake_mise(dir.path(), &installs_gh(dir.path()));
    let rt = Scripted::new(|req| ok(three_pages(req.cursor.as_deref())));
    let (m, _service) = env
        .start_served(
            vec![builtin(
                manifest(
                    "needs-gh",
                    &[("items", 60)],
                    &format!("{GH_COMMAND}{GH_TOKEN}"),
                ),
                rt.runtime(),
            )],
            home.path(),
            commands_cfg(dir.path()),
        )
        .await;
    m.run_due().await;
    needs_setup(&status(&m, "needs-gh").await.state);
    env.drain();

    let s = m.install_command("needs-gh", "gh").await.unwrap().plugin;

    assert_eq!(s.state, PluginState::Ready);
    let log = std::fs::read_to_string(dir.path().join("mise.log")).unwrap();
    assert_eq!(log, "use\n--global\ngh\n");
    let events = env.drain();
    assert_eq!(
        updates(&events, "needs-gh").last().unwrap().state,
        PluginState::Ready
    );
    // Due now, without a sync_now.
    m.run_due().await;
    assert_eq!(rt.calls(), 3);
    assert_eq!(status(&m, "needs-gh").await.state, PluginState::Ready);
}

#[tokio::test]
async fn install_refusals() {
    let env = env().await;
    let dir = tempfile::tempdir().unwrap();
    let rt = Scripted::new(|_| ok(page(vec![], None, true)));
    let hinted = "[[commands]]\nname = \"jq\"\nlabel = \"jq\"\ninstall = { brew = \"jq\" }\n";
    let m = env
        .start_cfg(
            vec![
                builtin(
                    manifest("needs-gh", &[("items", 60)], GH_COMMAND),
                    rt.runtime(),
                ),
                builtin(manifest("hinted", &[("items", 60)], hinted), rt.runtime()),
            ],
            no_secrets(),
            commands_cfg(dir.path()),
        )
        .await;
    assert!(matches!(
        m.install_command("nope", "gh").await,
        Err(ManagerError::UnknownPlugin)
    ));
    assert!(matches!(
        m.install_command("needs-gh", "jq").await,
        Err(ManagerError::UnknownCommand)
    ));
    assert!(matches!(
        m.install_command("hinted", "jq").await,
        Err(ManagerError::Install(InstallError::NoMiseSpec))
    ));
    // No mise in the search path.
    match m.install_command("needs-gh", "gh").await {
        Err(ManagerError::Install(InstallError::MiseMissing { install_url })) => {
            assert_eq!(install_url, "https://mise.jdx.dev")
        }
        other => panic!("expected MiseMissing, got {other:?}"),
    }
    fake_mise(dir.path(), "echo out-5ecret; echo err-5ecret >&2; exit 3");
    let err = m.install_command("needs-gh", "gh").await.unwrap_err();
    assert!(
        matches!(
            err,
            ManagerError::Install(InstallError::Failed { status: Some(3) })
        ),
        "{err:?}"
    );
    assert!(!format!("{err:?} {err}").contains("5ecret"), "{err:?}");
}

/// Waits, on a blocking thread so the clock stays still, until `path` exists.
async fn file_appears(path: PathBuf) {
    let found = tokio::task::spawn_blocking(move || {
        for _ in 0..2000 {
            if path.exists() {
                return true;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        false
    })
    .await
    .unwrap();
    assert!(found, "gave up waiting for a file");
}

#[tokio::test]
async fn one_install_at_a_time_released_after_a_timeout_and_a_failure() {
    let env = env().await;
    let dir = tempfile::tempdir().unwrap();
    let started = dir.path().join("started");
    fake_mise(
        dir.path(),
        &format!("touch '{}'; exec sleep 600", started.display()),
    );
    let rt = Scripted::new(|_| ok(page(vec![], None, true)));
    let both = format!(
        "{GH_COMMAND}[[commands]]\nname = \"jq\"\nlabel = \"jq\"\ninstall = {{ mise = \"jq\" }}\n"
    );
    let m = env
        .start_cfg(
            vec![
                builtin(manifest("needs-gh", &[("items", 60)], &both), rt.runtime()),
                builtin(manifest("also", &[("items", 60)], GH_COMMAND), rt.runtime()),
            ],
            no_secrets(),
            commands_cfg(dir.path()),
        )
        .await;
    let first = {
        let m = m.clone();
        tokio::spawn(async move { m.install_command("needs-gh", "gh").await })
    };
    file_appears(started.clone()).await;

    // Any install waits its turn: the same command, for this or another
    // plugin, and another command (mise edits one global file).
    for (id, command) in [("needs-gh", "gh"), ("also", "gh"), ("needs-gh", "jq")] {
        assert!(
            matches!(
                m.install_command(id, command).await,
                Err(ManagerError::InstallInProgress)
            ),
            "{id} {command}"
        );
    }

    // Ten minutes later the first install is stopped.
    env.advance(secs(600) + TICK).await;
    let result = first.await.unwrap();
    assert!(
        matches!(result, Err(ManagerError::Install(InstallError::Timeout))),
        "{result:?}"
    );

    // Released: the next install runs, fails, and releases too.
    fake_mise(dir.path(), "exit 3");
    for _ in 0..2 {
        assert!(matches!(
            m.install_command("needs-gh", "gh").await,
            Err(ManagerError::Install(InstallError::Failed {
                status: Some(3)
            }))
        ));
    }
    fake_mise(dir.path(), &installs_gh(dir.path()));
    let s = m.install_command("also", "gh").await.unwrap().plugin;
    assert_eq!(s.state, PluginState::Ready);
}

/// Replaces `<dir>/<name>` with a new script by renaming over it, so a shell
/// still running the old one keeps reading the old file.
fn replace_script(dir: &Path, name: &str, body: &str) {
    let fresh = script(dir, &format!("{name}.new"), body);
    std::fs::rename(fresh, dir.join(name)).unwrap();
}

#[tokio::test]
async fn a_check_that_ends_after_sync_now_does_not_overwrite_the_newer_one() {
    let env = env().await;
    let dir = tempfile::tempdir().unwrap();
    let (started, go) = (dir.path().join("started"), dir.path().join("go"));
    // An old gh whose version check waits for the test.
    script(
        dir.path(),
        "gh",
        &format!(
            "touch '{}'; while [ ! -f '{}' ]; do sleep 0.02; done; echo 'gh version 2.30.0'",
            started.display(),
            go.display()
        ),
    );
    let rt = Scripted::new(|_| ok(page(vec![], None, true)));
    let m = env
        .start_cfg(
            vec![builtin(
                manifest("racing", &[("a", 60), ("b", 60), ("c", 60)], GH_COMMAND),
                rt.runtime(),
            )],
            no_secrets(),
            commands_cfg(dir.path()),
        )
        .await;
    // The runs of `a` and `b` fill the plugin's two slots and wait in the old gh.
    let runs = {
        let m = m.clone();
        tokio::spawn(async move { m.run_due().await })
    };
    file_appears(started).await;

    // Meanwhile a new gh is installed and `c` is asked for, which checks
    // again; then the old check ends, finding the old version.
    replace_script(dir.path(), "gh", "echo 'gh version 2.41.0'");
    m.sync_now("racing", "c").await.unwrap();
    std::fs::write(&go, "").unwrap();
    runs.await.unwrap();

    // `c` ran on the new check (the old result was not kept for it), and
    // then `a` and `b`, no longer held. Had the old result been kept, none would.
    assert_eq!(rt.calls(), 3);
    assert_eq!(status(&m, "racing").await.state, PluginState::Ready);
}

// ---------------------------------------------------------------------------
// A command's secrets, and the view the secrets service is lent
//
// A command's `env` names its secrets: the manager resolves them through its
// source before it starts anything and gives them to the command as
// variables. The scripts write what they were given into the test's own
// directory; an assertion's message names variables, never what a file holds
// (it is the test process's whole environment).

/// `dump` is given two secrets, `plain` none. `dump` declares a version, so a
/// check of it runs `dump --version`.
const ENV_COMMANDS: &str = "[[commands]]\nname = \"dump\"\nlabel = \"Dump\"\n\
    min_version = \"1.0.0\"\nenv = { DUMP_TOKEN = \"token\", DUMP_ZONE = \"zone\" }\n\
    [[commands]]\nname = \"plain\"\nlabel = \"Plain\"\n\
    [[secrets]]\nkey = \"token\"\nlabel = \"Token\"\n\
    [[secrets]]\nkey = \"zone\"\nlabel = \"Zone\"\n";

/// The fake `dump` and `plain` in `dir`. Each appends its arguments to
/// `<name>.log` and writes its environment to `<name>.env` (`dump --version`
/// to `version.env`), then prints one line: `plain`, `dump 1.2.0` for the
/// version, else what `<dir>/answer` holds, or `done`.
fn env_scripts(dir: &Path) {
    let d = dir.display();
    script(
        dir,
        "dump",
        &format!(
            "echo \"$*\" >> '{d}/dump.log'\n\
             case \"$1\" in\n\
             --version) env > '{d}/version.env'; echo 'dump 1.2.0' ;;\n\
             *) env > '{d}/dump.env'; if [ -f '{d}/answer' ]; then cat '{d}/answer'; else echo done; fi ;;\n\
             esac"
        ),
    );
    script(
        dir,
        "plain",
        &format!("echo \"$*\" >> '{d}/plain.log'\nenv > '{d}/plain.env'\necho plain"),
    );
}

fn args(list: &[&str]) -> Vec<String> {
    list.iter().map(|a| a.to_string()).collect()
}

/// A run of `args` in `cwd` with no variable of its own; the clock is frozen,
/// so its 10 s cannot pass early.
fn run_in<'a>(args: &'a [String], cwd: &'a Path) -> CommandRun<'a> {
    CommandRun {
        args,
        cwd,
        env: &[],
        timeout: secs(10),
    }
}

/// What `<dir>/<file>` holds; nothing when it was never written.
fn read(dir: &Path, file: &str) -> String {
    std::fs::read_to_string(dir.join(file)).unwrap_or_default()
}

/// The runs a fake command logged, as their arguments, without its version
/// checks.
fn runs_of(dir: &Path, log: &str) -> Vec<String> {
    read(dir, log)
        .lines()
        .filter(|l| *l != "--version")
        .map(str::to_owned)
        .collect()
}

/// The names of the variables an `env` dump holds, for a message: never their
/// values.
fn names(dump: &str) -> Vec<&str> {
    dump.lines()
        .filter_map(|l| l.split_once('=').map(|(name, _)| name))
        .collect()
}

fn has(dump: &str, line: &str) -> bool {
    dump.lines().any(|l| l == line)
}

/// Secrets the test sets and unsets, by plugin and key.
#[derive(Default)]
struct Switched(Mutex<HashMap<(String, String), String>>);

impl Switched {
    fn set(&self, plugin: &str, key: &str, value: &str) {
        self.0
            .lock()
            .unwrap()
            .insert((plugin.into(), key.into()), value.into());
    }

    fn unset(&self, plugin: &str, key: &str) {
        self.0.lock().unwrap().remove(&(plugin.into(), key.into()));
    }
}

#[async_trait]
impl SecretSource for Switched {
    async fn get(&self, plugin: &PluginId, key: &str) -> Result<Option<Secret>, SecretError> {
        let values = self.0.lock().unwrap();
        Ok(values
            .get(&(plugin.to_string(), key.to_string()))
            .map(Secret::new))
    }
}

#[tokio::test]
async fn a_command_is_given_the_secrets_its_env_names_and_not_run_without_them() {
    let env = env().await;
    let (dir, work) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    env_scripts(dir.path());
    let source = Arc::new(Switched::default());
    source.set("env-plug", "token", "dump-token-5ecret");
    source.set("env-plug", "zone", "dump-zone-5ecret");
    let rt = Scripted::new(|_| ok(page(vec![], None, true)));
    let m = env
        .start_cfg(
            vec![builtin(
                manifest("env-plug", &[], ENV_COMMANDS),
                rt.runtime(),
            )],
            source.clone(),
            commands_cfg(dir.path()),
        )
        .await;
    let go = args(&["go"]);

    let answer = m
        .run_command("env-plug", "dump", run_in(&go, work.path()))
        .await;
    assert_eq!(answer.unwrap().as_deref(), Some("done"));
    let dumped = read(dir.path(), "dump.env");
    assert!(
        has(&dumped, "DUMP_TOKEN=dump-token-5ecret"),
        "{:?}",
        names(&dumped)
    );
    assert!(
        has(&dumped, "DUMP_ZONE=dump-zone-5ecret"),
        "{:?}",
        names(&dumped)
    );
    // As variables only: its arguments are the run's.
    assert_eq!(runs_of(dir.path(), "dump.log"), ["go"]);

    // Another command of the plugin, whose declaration names none, is given
    // none of them.
    let answer = m
        .run_command("env-plug", "plain", run_in(&go, work.path()))
        .await;
    assert_eq!(answer.unwrap().as_deref(), Some("plain"));
    let plain = read(dir.path(), "plain.env");
    assert!(names(&plain).contains(&"PATH"), "{:?}", names(&plain));
    assert!(
        !names(&plain).iter().any(|n| n.starts_with("DUMP_")),
        "{:?}",
        names(&plain)
    );
    assert!(!plain.contains("dump-token-5ecret") && !plain.contains("dump-zone-5ecret"));

    // Its version is read without them.
    let state = m.command_state("env-plug", "dump").await.unwrap();
    assert!(
        matches!(
            state,
            CommandState::Ready {
                version: Some(_),
                ..
            }
        ),
        "{state:?}"
    );
    let version = read(dir.path(), "version.env");
    assert!(names(&version).contains(&"PATH"), "{:?}", names(&version));
    assert!(
        !names(&version).iter().any(|n| n.starts_with("DUMP_")),
        "{:?}",
        names(&version)
    );
    assert!(!version.contains("dump-token-5ecret") && !version.contains("dump-zone-5ecret"));

    // The first secret that does not resolve, by variable name, is named,
    // and nothing is started.
    std::fs::remove_file(dir.path().join("dump.env")).unwrap();
    source.unset("env-plug", "zone");
    let err = m
        .run_command("env-plug", "dump", run_in(&go, work.path()))
        .await
        .unwrap_err();
    assert!(
        matches!(&err, ManagerError::CommandSecret { key, sentence }
            if key == "zone" && sentence == "nothing is configured for it"),
        "{err:?}"
    );
    source.unset("env-plug", "token");
    let err = m
        .run_command("env-plug", "dump", run_in(&go, work.path()))
        .await
        .unwrap_err();
    assert!(
        matches!(&err, ManagerError::CommandSecret { key, sentence }
            if key == "token" && sentence == "nothing is configured for it"),
        "{err:?}"
    );
    assert!(!dir.path().join("dump.env").exists(), "the command ran");
    assert_eq!(runs_of(dir.path(), "dump.log"), ["go"]);
    // A command that names no secret needs none.
    let answer = m
        .run_command("env-plug", "plain", run_in(&go, work.path()))
        .await;
    assert_eq!(answer.unwrap().as_deref(), Some("plain"));
}

// The service's sentence can name what an entry of secrets.toml points at
// (here a token pasted as a variable's name): the caller is given it, and no
// log line is. Nor is anything the command printed, which the caller alone
// is given.
#[tokio::test]
async fn neither_a_command_s_secret_nor_its_answer_is_in_a_log_line() {
    const PASTED: &str = "ghp_dump5ecret00000000000000000000000000000";
    const PRINTED: &str = "ghp_answer5ecret0000000000000000000000000";
    let logs = logs();
    let mut env = env().await;
    let (dir, home, work) = (
        tempfile::tempdir().unwrap(),
        tempfile::tempdir().unwrap(),
        tempfile::tempdir().unwrap(),
    );
    env_scripts(dir.path());
    std::fs::write(dir.path().join("answer"), format!("{PRINTED}\n")).unwrap();
    let _token = Unset::set("A1P2_T3_DUMP_TOKEN_V1", "log-token-5ecret");
    let _zone = Unset::set("A1P2_T3_DUMP_ZONE_V1", "log-zone-5ecret");
    let entries = |token: &str| {
        format!("[env-plug]\ntoken = {{ env = \"{token}\" }}\nzone = {{ env = \"A1P2_T3_DUMP_ZONE_V1\" }}\n")
    };
    write_secrets(home.path(), &entries("A1P2_T3_DUMP_TOKEN_V1"), 0o600);
    let rt = Scripted::new(|_| ok(page(vec![], None, true)));
    let (m, _service) = env
        .start_served(
            vec![builtin(
                manifest("env-plug", &[], ENV_COMMANDS),
                rt.runtime(),
            )],
            home.path(),
            commands_cfg(dir.path()),
        )
        .await;
    let go = args(&["go"]);

    let answer = m
        .run_command("env-plug", "dump", run_in(&go, work.path()))
        .await
        .unwrap();
    assert_eq!(answer.as_deref(), Some(PRINTED), "its caller is given it");
    let dumped = read(dir.path(), "dump.env");
    assert!(
        has(&dumped, "DUMP_TOKEN=log-token-5ecret"),
        "{:?}",
        names(&dumped)
    );

    write_secrets(home.path(), &entries(PASTED), 0o600);
    let err = m
        .run_command("env-plug", "dump", run_in(&go, work.path()))
        .await
        .unwrap_err();
    let wire = format!("the variable {PASTED} is not set");
    assert!(
        matches!(&err, ManagerError::CommandSecret { key, sentence }
            if key == "token" && *sentence == wire),
        "the caller is given the service's sentence"
    );
    // Safe to log as it is: its text and its `Debug` name the key only.
    assert_eq!(
        err.to_string(),
        "the command's secret token did not resolve"
    );
    let debug = format!("{err:?} {err:#?}");
    assert!(debug.contains("\"token\""), "the key is shown");
    assert!(!debug.contains(PASTED), "the sentence is shown");
    let log = logs.text();
    let ours: Vec<&str> = log.lines().filter(|l| l.contains("env-plug")).collect();
    assert!(
        ours.iter().any(|line| line.contains("DEBUG")
            && line.contains("plugin=env-plug")
            && line.contains("command=dump")
            && line.contains("key=token")
            && !line.contains("is not set")),
        "{ours:#?}"
    );
    let text = said(&m.list().await, &env.drain()) + &log;
    for leak in [PASTED, PRINTED, "log-token-5ecret", "log-zone-5ecret"] {
        assert!(!text.contains(leak), "{ours:#?}");
    }
}

/// Answers once the test lets it, and counts the asks: every secret of
/// `env-plug` resolves, and nothing is configured for `env-unset`'s.
struct Gated {
    asked: AtomicUsize,
    gate: Semaphore,
}

#[async_trait]
impl SecretSource for Gated {
    async fn get(&self, plugin: &PluginId, _: &str) -> Result<Option<Secret>, SecretError> {
        self.asked.fetch_add(1, Ordering::SeqCst);
        self.gate.acquire().await.unwrap().forget();
        Ok((plugin.as_ref() == "env-plug").then(|| Secret::new("gated-5ecret")))
    }
}

// A provider can take a while to answer (a vault unlocking): a plugin turned
// off meanwhile runs nothing, as one turned off before.
#[tokio::test]
async fn a_plugin_turned_off_while_its_command_s_secrets_resolve_runs_nothing() {
    let env = env().await;
    let (dir, work) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    env_scripts(dir.path());
    let source = Arc::new(Gated {
        asked: AtomicUsize::new(0),
        gate: Semaphore::new(0),
    });
    let rt = Scripted::new(|_| ok(page(vec![], None, true)));
    let m = env
        .start_cfg(
            vec![
                builtin(manifest("env-plug", &[], ENV_COMMANDS), rt.runtime()),
                builtin(manifest("env-unset", &[], ENV_COMMANDS), rt.runtime()),
            ],
            source.clone(),
            commands_cfg(dir.path()),
        )
        .await;
    let run = |id: &'static str| {
        let (m, work) = (m.clone(), work.path().to_path_buf());
        tokio::spawn(async move {
            let go = args(&["go"]);
            m.run_command(id, "dump", run_in(&go, &work)).await
        })
    };

    // Its secrets resolve after it was turned off.
    let resolving = run("env-plug");
    until("the first secret is asked for", || {
        source.asked.load(Ordering::SeqCst) == 1
    })
    .await;
    m.set_enabled("env-plug", false).await.unwrap();
    source.gate.add_permits(2);
    let result = within("the resolving run to end", resolving).await.unwrap();
    assert!(matches!(result, Err(ManagerError::Disabled)), "{result:?}");

    // Its secret does not resolve after it was turned off: it is off, which
    // is what the caller is told, not why a secret it no longer needs failed.
    let failing = run("env-unset");
    until("its first secret is asked for", || {
        source.asked.load(Ordering::SeqCst) == 3
    })
    .await;
    m.set_enabled("env-unset", false).await.unwrap();
    source.gate.add_permits(1);
    let result = within("the failing run to end", failing).await.unwrap();
    assert!(matches!(result, Err(ManagerError::Disabled)), "{result:?}");

    assert!(!dir.path().join("dump.env").exists(), "the command ran");
    assert_eq!(runs_of(dir.path(), "dump.log"), Vec::<String>::new());
}

/// `probe` is given one secret; it ends as its first argument says.
const PROBE_COMMAND: &str = "[[commands]]\nname = \"probe\"\nlabel = \"Probe\"\n\
    env = { PROBE_TOKEN = \"token\" }\n\
    [[secrets]]\nkey = \"token\"\nlabel = \"Token\"\n";
/// A made-up token a command prints.
const PROBE_PRINTS: &str = "ghp_probe5ecret00000000000000000000000000";

/// The fake `probe` in `dir`: it appends its arguments to `probe.log` and
/// writes its environment to `probe.env`; `fail` exits 7; `loud` prints
/// [`PROBE_PRINTS`] 2000 times on each stream (more than 64 KiB) and exits 0,
/// `loud-fail` the same and exits 5; `hang` touches `started` and sleeps
/// for 600 s as the same process.
fn probe_script(dir: &Path) {
    let d = dir.display();
    let loud = format!(
        "i=0; while [ $i -lt 2000 ]; do echo {PROBE_PRINTS}; echo {PROBE_PRINTS} >&2; i=$((i+1)); done"
    );
    script(
        dir,
        "probe",
        &format!(
            "echo \"$*\" >> '{d}/probe.log'\n\
             env > '{d}/probe.env'\n\
             case \"$1\" in\n\
             fail) exit 7 ;;\n\
             loud) {loud}; exit 0 ;;\n\
             loud-fail) {loud}; exit 5 ;;\n\
             hang) touch '{d}/started'; exec sleep 600 ;;\n\
             esac"
        ),
    );
}

/// `probe <how>` through `run_command_status`, for at most `timeout`.
async fn probe(
    m: &PluginManager,
    work: &Path,
    how: &str,
    timeout: Duration,
) -> Result<(), ManagerError> {
    let words = args(&[how]);
    let run = CommandRun {
        args: &words,
        cwd: work,
        env: &[],
        timeout,
    };
    m.run_command_status("probing", "probe", run).await
}

#[tokio::test]
async fn a_status_run_answers_only_how_the_command_ended() {
    let logs = logs();
    let env = env().await;
    let (dir, work) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    probe_script(dir.path());
    let source = Arc::new(Switched::default());
    source.set("probing", "token", "probe-token-5ecret");
    let rt = Scripted::new(|_| ok(page(vec![], None, true)));
    let m = env
        .start_cfg(
            vec![builtin(
                manifest("probing", &[], PROBE_COMMAND),
                rt.runtime(),
            )],
            source.clone(),
            commands_cfg(dir.path()),
        )
        .await;

    let ok_run = probe(&m, work.path(), "ok", secs(10)).await;
    assert!(matches!(ok_run, Ok(())), "{ok_run:?}");
    let given = read(dir.path(), "probe.env");
    assert!(
        has(&given, "PROBE_TOKEN=probe-token-5ecret"),
        "{:?}",
        names(&given)
    );
    let failed = probe(&m, work.path(), "fail", secs(10)).await;
    assert!(
        matches!(
            failed,
            Err(ManagerError::Command(CommandRunError::Failed {
                status: Some(7)
            }))
        ),
        "{failed:?}"
    );

    // What it prints is never read: more than 64 KiB is no error, and none
    // of it is in the answer, an error or a log line.
    let loud = probe(&m, work.path(), "loud", secs(10)).await;
    assert!(matches!(loud, Ok(())), "{loud:?}");
    let loud_failed = probe(&m, work.path(), "loud-fail", secs(10))
        .await
        .unwrap_err();
    assert!(
        matches!(
            loud_failed,
            ManagerError::Command(CommandRunError::Failed { status: Some(5) })
        ),
        "{loud_failed:?}"
    );
    for text in [
        format!("{loud:?}"),
        format!("{loud_failed:?} {loud_failed}"),
        logs.text(),
    ] {
        assert!(
            !text.contains("ghp_probe5ecret"),
            "a printed token was kept"
        );
    }

    // Past its time limit it is stopped.
    let hang = {
        let (m, work) = (m.clone(), work.path().to_path_buf());
        tokio::spawn(async move { probe(&m, &work, "hang", secs(5)).await })
    };
    file_appears(dir.path().join("started")).await;
    env.advance(secs(5) + TICK).await;
    let hung = hang.await.unwrap();
    assert!(
        matches!(hung, Err(ManagerError::Command(CommandRunError::Timeout))),
        "{hung:?}"
    );

    // `run_command`'s refusals, before anything starts.
    let ran = runs_of(dir.path(), "probe.log").len();
    source.unset("probing", "token");
    let refused = probe(&m, work.path(), "ok", secs(10)).await;
    assert!(
        matches!(&refused, Err(ManagerError::CommandSecret { key, sentence })
            if key == "token" && sentence == "nothing is configured for it"),
        "{refused:?}"
    );
    source.set("probing", "token", "probe-token-5ecret");
    let unknown = m
        .run_command_status("probing", "dump", run_in(&[], work.path()))
        .await;
    assert!(
        matches!(unknown, Err(ManagerError::UnknownCommand)),
        "{unknown:?}"
    );
    m.set_enabled("probing", false).await.unwrap();
    let off = probe(&m, work.path(), "ok", secs(10)).await;
    assert!(matches!(off, Err(ManagerError::Disabled)), "{off:?}");
    assert_eq!(runs_of(dir.path(), "probe.log").len(), ran, "it ran");
    assert_eq!(
        runs_of(dir.path(), "probe.log"),
        ["ok", "fail", "loud", "loud-fail", "hang"]
    );
}

#[tokio::test]
async fn the_view_says_whether_a_plugin_s_commands_may_run_and_renews_a_held_plugin() {
    let mut env = env().await;
    let source = Arc::new(Switched::default());
    let secret = "[[secrets]]\nkey = \"token\"\nlabel = \"Token\"\n";
    // Its first call waits for the test, so nothing but the renewal writes
    // its sync rows meanwhile.
    let (gate, watch) = (Arc::new(Semaphore::new(0)), DropWatch::default());
    let rt = {
        let (gate, watch) = (gate.clone(), watch.clone());
        Scripted::new(move |req| match req.cursor.as_deref() {
            None => gated(&gate, &watch, three_pages(None)),
            cursor => ok(three_pages(cursor)),
        })
    };
    let other = Scripted::new(|req| ok(three_pages(req.cursor.as_deref())));
    let m = env
        .start_with(
            vec![
                builtin(manifest("signed", &[("items", 60)], secret), rt.runtime()),
                builtin(manifest("other", &[("items", 60)], ""), other.runtime()),
            ],
            source.clone(),
        )
        .await;
    m.run_due().await;
    assert!(matches!(
        status(&m, "signed").await.state,
        PluginState::NeedsAuth { .. }
    ));
    assert_eq!(rt.calls(), 0);

    let view = m.view();
    assert!(view.commands_usable("signed"));
    assert!(!view.commands_usable("no-such"));
    assert!(!view.renew_held("no-such").await);
    // Held: time passing does not run it, nor does the source alone.
    source.set("signed", "token", "view-5ecret");
    env.advance(secs(600)).await;
    m.run_due().await;
    assert_eq!(rt.calls(), 0);

    env.drain();
    assert!(view.renew_held("signed").await);
    assert_eq!(status(&m, "signed").await.state, PluginState::Ready);
    // As enabling does: its status published, its sync rows saved due now,
    // and the scheduler woken, which runs it without being asked.
    let events = env.drain();
    assert_eq!(
        updates(&events, "signed").first().map(|s| &s.state),
        Some(&PluginState::Ready)
    );
    until("the woken scheduler starts it", || rt.calls() == 1).await;
    let stored = env.store.sync_state("signed", "items").await.unwrap();
    assert_eq!(stored.next_due_at, Some(env.now()));
    gate.add_permits(1);
    within("the gated runs to end", m.run_due()).await;
    assert_eq!(rt.calls(), 3, "its resources were due at once");
    assert_eq!(status(&m, "signed").await.state, PluginState::Ready);
    assert!(!view.renew_held("signed").await, "not held any more");

    m.set_enabled("signed", false).await.unwrap();
    assert!(!view.commands_usable("signed"));
    assert!(view.commands_usable("other"));
    // The only handle: the scheduler's own is weak, and nothing runs.
    drop(m);
    assert!(
        !view.commands_usable("other"),
        "the view keeps nothing alive"
    );
    assert!(!view.renew_held("other").await);
    assert!(!watch.dropped(), "a call was cancelled");
}

/// The secrets role, bound to the manifest's `gh`.
const GH_ROLE: &str = "[provides.secrets]\nreference_label = \"Path\"\n\n\
                       [provides.secrets.command]\nname = \"gh\"\nargs = [\"get\", \"{reference}\"]\n";

// What the secrets service renews after a check is a plugin held because a
// secret did not resolve, and nothing else: not one whose own service
// refused the credentials it was given (a check that finds its secrets
// resolving says nothing new of it, and a service may lock an account after
// repeated refusals). Whether its commands may run is another question,
// answered by `run_command`'s rule.
#[tokio::test]
async fn only_a_plugin_held_for_its_secrets_is_renewed() {
    let env = env().await;
    // No `gh` in it: a plugin that needs one needs setup.
    let dir = tempfile::tempdir().unwrap();
    let source = Arc::new(Switched::default());
    let secret = "[[secrets]]\nkey = \"token\"\nlabel = \"Token\"\n";
    let calm = || Scripted::new(|req| ok(three_pages(req.cursor.as_deref())));
    let (off, ready, unset_up, quiet) = (calm(), calm(), calm(), calm());
    let stuck = Scripted::with_mode(HostMode::InProcess, |_| fail(CallError::Timeout));
    let erring = Scripted::new(|_| fail(other("upstream is down")));
    let picky = Scripted::new(|_| {
        fail(CallError::Plugin(PluginError::Settings {
            message: "pick a project".into(),
        }))
    });
    let refused = Scripted::new(|_| {
        fail(CallError::Plugin(PluginError::Auth {
            message: "the token was refused".into(),
        }))
    });
    let with_gh = format!("{GH_COMMAND}{secret}");
    let plugins = vec![
        builtin(manifest("off", &[("items", 60)], secret), off.runtime()),
        builtin(manifest("ready", &[("items", 60)], secret), ready.runtime()),
        builtin(manifest("stuck", &[("items", 60)], secret), stuck.runtime()),
        builtin(
            manifest("erring", &[("items", 60)], secret),
            erring.runtime(),
        ),
        builtin(manifest("picky", &[("items", 60)], secret), picky.runtime()),
        builtin(
            manifest("refused", &[("items", 60)], secret),
            refused.runtime(),
        ),
        builtin(
            manifest("unset-up", &[("items", 60)], &with_gh),
            unset_up.runtime(),
        ),
        LoadedPlugin {
            backend: Err("cannot load".into()),
            ..builtin(
                manifest("broken", &[("items", 60)], secret),
                calm().runtime(),
            )
        },
        installed(
            manifest(
                "third-vault",
                &[("items", 60)],
                &format!("{GH_COMMAND}{GH_ROLE}{secret}"),
            ),
            calm().runtime(),
        ),
        installed(
            manifest("third-quiet", &[("items", 60)], secret),
            quiet.runtime(),
        ),
    ];
    for id in ["ready", "stuck", "erring", "picky", "refused"] {
        source.set(id, "token", "renew-5ecret");
    }
    let m = env
        .start_cfg(plugins, source.clone(), commands_cfg(dir.path()))
        .await;
    m.set_enabled("third-vault", true).await.unwrap();
    m.set_enabled("third-quiet", true).await.unwrap();
    m.run_due().await;
    for id in ["off", "third-quiet"] {
        assert!(
            matches!(status(&m, id).await.state, PluginState::NeedsAuth { .. }),
            "{id}"
        );
    }
    // Held for its secrets, then turned off.
    m.set_enabled("off", false).await.unwrap();
    let states = [
        ("off", "Disabled"),
        ("ready", "Ready"),
        ("stuck", "Ready"),
        ("erring", "Ready"),
        ("picky", "NeedsSettings"),
        ("refused", "NeedsAuth { missing: [], "),
        ("unset-up", "NeedsSetup"),
        ("broken", "LoadFailed"),
        ("third-vault", "NeedsSetup"),
    ];
    for (id, want) in states {
        let state = status(&m, id).await.state;
        assert!(format!("{state:?}").starts_with(want), "{id}: {state:?}");
    }
    let calls = || {
        [&off, &ready, &stuck, &erring, &picky, &refused, &unset_up]
            .map(|rt| rt.calls())
            .to_vec()
    };
    let before = calls();
    assert_eq!(before, [0, 3, 1, 1, 1, 1, 0]);

    // Every secret resolves now: none of them is renewed, and none is made due.
    for (id, _) in states {
        source.set(id, "token", "renew-5ecret");
    }
    source.set("third-quiet", "token", "renew-5ecret");
    let view = m.view();
    for (id, _) in states {
        let was = status(&m, id).await.state;
        assert!(!view.renew_held(id).await, "{id}");
        assert_eq!(status(&m, id).await.state, was, "{id}");
    }
    m.run_due().await;
    assert_eq!(calls(), before);

    // Whether its commands may run, by `run_command`'s rule: loaded, built
    // in, allowed to run, on, and not stopped. Needing setup, settings or a
    // secret does not count.
    let usable = [
        ("off", false),
        ("ready", true),
        ("stuck", true),
        ("erring", true),
        ("picky", true),
        ("refused", true),
        ("unset-up", true),
        ("broken", false),
        ("third-vault", false),
        ("third-quiet", false),
    ];
    for (id, want) in usable {
        assert_eq!(view.commands_usable(id), want, "{id}");
    }

    // An installed plugin held for its secrets is renewed all the same: a
    // renewal is about its secrets, not its commands.
    assert!(view.renew_held("third-quiet").await);
    m.run_due().await;
    assert_eq!(quiet.calls(), 3);
    assert_eq!(status(&m, "third-quiet").await.state, PluginState::Ready);
}

#[tokio::test]
async fn two_renewals_at_once_renew_once_and_none_once_shutdown_began() {
    let env = env().await;
    let source = Arc::new(Switched::default());
    let secret = "[[secrets]]\nkey = \"token\"\nlabel = \"Token\"\n";
    let (signed, late) = (
        Scripted::new(|req| ok(three_pages(req.cursor.as_deref()))),
        Scripted::new(|req| ok(three_pages(req.cursor.as_deref()))),
    );
    let (gate, watch) = (Arc::new(Semaphore::new(0)), DropWatch::default());
    let busy = {
        let (gate, watch) = (gate.clone(), watch.clone());
        Scripted::new(move |_| gated(&gate, &watch, page(vec![], None, true)))
    };
    let m = env
        .start_with(
            vec![
                builtin(
                    manifest("signed", &[("items", 60)], secret),
                    signed.runtime(),
                ),
                builtin(manifest("late", &[("items", 60)], secret), late.runtime()),
                builtin(manifest("busy", &[("items", 60)], ""), busy.runtime()),
            ],
            source.clone(),
        )
        .await;
    let runs = {
        let m = m.clone();
        tokio::spawn(async move { m.run_due().await })
    };
    until("busy's call has begun", || busy.calls() == 1).await;
    for id in ["signed", "late"] {
        until_status(&m, id, "it is held for its secret", |s| {
            matches!(s.state, PluginState::NeedsAuth { .. })
        })
        .await;
        source.set(id, "token", "twice-5ecret");
    }
    let view = m.view();

    let (a, b) = tokio::join!(view.renew_held("signed"), view.renew_held("signed"));
    assert!(a != b, "exactly one renews: {a} {b}");
    assert_eq!(status(&m, "signed").await.state, PluginState::Ready);
    until("signed runs", || signed.calls() == 3).await;

    // Once shutdown began, a renewal does nothing, and no command may run.
    let stopping = {
        let m = m.clone();
        tokio::spawn(async move { m.shutdown().await })
    };
    until("shutdown has begun", || !view.commands_usable("late")).await;
    assert!(!view.renew_held("late").await);
    assert!(matches!(
        status(&m, "late").await.state,
        PluginState::NeedsAuth { .. }
    ));
    gate.add_permits(1);
    within("shutdown to end", stopping).await.unwrap();
    within("the runs to end", runs).await.unwrap();
    assert!(!view.renew_held("late").await);
    assert_eq!(late.calls(), 0);
    assert!(!watch.dropped(), "a call was cancelled");
}

// A renewal while a forced run of the plugin is in its first call: the call
// is not cancelled, the run stops before its next page, and the resource
// runs again at once from the cursor that page left.
#[tokio::test]
async fn a_renewal_during_a_run_of_the_plugin_lets_its_call_end_and_runs_it_again() {
    let env = env().await;
    let source = Arc::new(Switched::default());
    let secret = "[[secrets]]\nkey = \"token\"\nlabel = \"Token\"\n";
    let (gate, watch) = (Arc::new(Semaphore::new(0)), DropWatch::default());
    let rt = {
        let (gate, watch) = (gate.clone(), watch.clone());
        Scripted::new(move |req| match req.cursor.as_deref() {
            None => gated(&gate, &watch, three_pages(None)),
            cursor => ok(three_pages(cursor)),
        })
    };
    let m = env
        .start_with(
            vec![builtin(
                manifest("signed", &[("items", 60)], secret),
                rt.runtime(),
            )],
            source.clone(),
        )
        .await;
    m.run_due().await;
    assert!(matches!(
        status(&m, "signed").await.state,
        PluginState::NeedsAuth { .. }
    ));
    source.set("signed", "token", "during-5ecret");
    m.sync_now("signed", "items").await.unwrap();
    let runs = {
        let m = m.clone();
        tokio::spawn(async move { m.run_due().await })
    };
    until("the first page is asked for", || rt.calls() == 1).await;

    // Still held until the run ends: the check renews it. The scheduler it
    // wakes starts nothing meanwhile: the resource is still running.
    assert!(within("the renewal", m.view().renew_held("signed")).await);
    gate.add_permits(1);
    within("the run to end", runs).await.unwrap();
    within("the run again to end", m.run_due()).await;

    assert_eq!(
        rt.cursors(),
        [None, Some("1".to_string()), Some("2".to_string())]
    );
    assert_eq!(status(&m, "signed").await.state, PluginState::Ready);
    assert_eq!(watch.finished(), 1);
    assert!(!watch.dropped(), "the call was cancelled");
}

// A second guard. The feedback module logs a `gh` run that failed with its
// error's text (`run_failure`). `CommandSecret`'s text names only the key,
// so that is safe whatever the command declares; and the daemon's own
// commands are given no secret at all, so the feedback paths never meet one.
#[test]
fn the_daemon_s_own_plugins_give_their_commands_no_secret() {
    for plugin in embedded_plugins() {
        for command in plugin.manifest.commands() {
            assert!(
                command.env.is_empty(),
                "{} {}",
                plugin.manifest.id(),
                command.name
            );
        }
    }
}

// A test that gives the manager no installer can never download mise or
// write it anywhere: the default installs none.
#[test]
fn the_default_config_installs_no_mise_anywhere() {
    let mise = ManagerConfig::default().mise;
    assert_eq!(
        (mise.release(), mise.destination(), mise.url()),
        (None, None, None)
    );
}

#[tokio::test]
async fn per_resource_concurrency_runs_two_resources_in_parallel_with_barrier() {
    let env = env().await;
    let barrier = Arc::new(Barrier::new(2));
    let current = Arc::new(AtomicUsize::new(0));
    let peak = Arc::new(AtomicUsize::new(0));
    let rt = {
        let (barrier, current, peak) = (barrier.clone(), current.clone(), peak.clone());
        Scripted::new(move |req| {
            let (barrier, current, peak) = (barrier.clone(), current.clone(), peak.clone());
            let kind = req.resource.clone();
            Box::pin(async move {
                let now = current.fetch_add(1, Ordering::SeqCst) + 1;
                peak.fetch_max(now, Ordering::SeqCst);
                if matches!(kind.as_str(), "a" | "b") {
                    tokio::time::timeout(Duration::from_secs(2), barrier.wait())
                        .await
                        .expect("two resources of one plugin must run concurrently");
                }
                current.fetch_sub(1, Ordering::SeqCst);
                Ok(page(vec![], None, true))
            })
        })
    };
    let m = env
        .start(vec![builtin(
            manifest("multi", &[("a", 60), ("b", 60), ("c", 60)], ""),
            rt.runtime(),
        )])
        .await;
    m.run_due().await;
    assert_eq!(rt.calls(), 3);
    assert_eq!(peak.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn sync_now_on_idle_resource_runs_while_another_resource_syncs() {
    let env = env().await;
    let gate = Arc::new(Semaphore::new(0));
    let slow_entered = Arc::new(AtomicUsize::new(0));
    let fast_calls = Arc::new(AtomicUsize::new(0));
    let rt = {
        let (gate, slow_entered, fast_calls) =
            (gate.clone(), slow_entered.clone(), fast_calls.clone());
        Scripted::new(move |req| {
            let (gate, slow_entered, fast_calls) =
                (gate.clone(), slow_entered.clone(), fast_calls.clone());
            let kind = req.resource.clone();
            Box::pin(async move {
                if kind == "slow" {
                    if slow_entered.fetch_add(1, Ordering::SeqCst) == 1 {
                        gate.acquire().await.unwrap().forget();
                    }
                } else {
                    fast_calls.fetch_add(1, Ordering::SeqCst);
                }
                Ok(page(vec![], None, true))
            })
        })
    };
    let m = env
        .start(vec![builtin(
            manifest("split", &[("slow", 60), ("fast", 3600)], ""),
            rt.runtime(),
        )])
        .await;
    m.run_due().await;
    assert_eq!(
        (
            slow_entered.load(Ordering::SeqCst),
            fast_calls.load(Ordering::SeqCst)
        ),
        (1, 1)
    );

    env.advance(secs(60) + TICK).await;
    until("second slow call is held", || {
        slow_entered.load(Ordering::SeqCst) == 2
    })
    .await;

    assert!(matches!(
        m.sync_now("split", "slow").await,
        Err(ManagerError::Busy)
    ));
    m.sync_now("split", "fast").await.unwrap();
    until("fast completed while slow is still held", || {
        fast_calls.load(Ordering::SeqCst) == 2
    })
    .await;
    assert!(resource(&status(&m, "split").await, "slow").syncing);

    gate.add_permits(1);
    until_status(&m, "split", "slow finished", |s| {
        !resource(s, "slow").syncing
    })
    .await;
}

#[tokio::test]
async fn parent_delete_cascade_discards_in_flight_child_page_and_resets_cursor() {
    let env = env().await;
    let listings = Arc::new(AtomicUsize::new(0));
    let child_held = Arc::new(AtomicBool::new(false));
    let child_gate = Arc::new(Semaphore::new(0));
    let rt = {
        let (listings, child_held, child_gate) =
            (listings.clone(), child_held.clone(), child_gate.clone());
        Scripted::new(move |req| {
            let (listings, child_held, child_gate) =
                (listings.clone(), child_held.clone(), child_gate.clone());
            Box::pin(async move {
                if req.resource == "repository" {
                    let ids: &[&str] = match listings.fetch_add(1, Ordering::SeqCst) {
                        0 => &["r1", "r2"],
                        _ => &["r2"],
                    };
                    return Ok(page(repositories(ids), None, true));
                }
                if req.cursor.as_deref() == Some("2") {
                    child_held.store(true, Ordering::SeqCst);
                    child_gate.acquire().await.unwrap().forget();
                    return Ok(page(
                        vec![issue(
                            "stale-after-cascade",
                            json!({"repository": "r1", "comments": 99}),
                        )],
                        Some("3"),
                        true,
                    ));
                }
                Ok(typed_pages(&req))
            })
        })
    };
    let m = env
        .start_cfg(
            vec![builtin(typed_manifest(), rt.runtime())],
            no_secrets(),
            two_pages_a_run(),
        )
        .await;
    m.run_due().await;
    assert_eq!(issue_cursors(&rt), [None, Some("1".into())]);
    assert_eq!(
        env.store
            .sync_state("typed", "issue")
            .await
            .unwrap()
            .cursor
            .as_deref(),
        Some("2")
    );

    // Start the next issue sync (cursor "2") and hold it mid-fetch.
    m.sync_now("typed", "issue").await.unwrap();
    let driver = tokio::spawn({
        let m = m.clone();
        async move { m.run_due().await }
    });
    until("issue is held mid-fetch on cursor 2", || {
        child_held.load(Ordering::SeqCst)
    })
    .await;

    // Delete parent r1 concurrently while issue is still mid-fetch.
    m.sync_now("typed", "repository").await.unwrap();
    until("repository removed r1 and restarted child cursor", || {
        listings.load(Ordering::SeqCst) >= 2
    })
    .await;
    for attempt in 0..=10_000 {
        let state = env.store.sync_state("typed", "issue").await.unwrap();
        if state.cursor.is_none() {
            break;
        }
        assert!(
            attempt < 10_000,
            "cursor was not reset by cascade: {state:?}"
        );
        tokio::task::yield_now().await;
    }

    // Release the held issue fetch: its stale page must be discarded and the
    // restarted listing must run from cursor `None` (never `Some("3")`).
    child_gate.add_permits(1);
    within("the held run to end", driver).await.unwrap();
    within("the restarted listing to run", m.run_due()).await;

    let ids = issue_ids(&m, sorted("title")).await;
    assert!(
        !ids.iter().any(|id| id == "stale-after-cascade"),
        "stale page leaked past cascade: {ids:?}"
    );
    assert_eq!(ids, ["a", "b", "c", "d"]);
    let cursors = issue_cursors(&rt);
    assert_eq!(
        cursors,
        [
            None,
            Some("1".into()),
            Some("2".into()),
            None,
            Some("1".into())
        ],
        "{cursors:?}"
    );
}

#[tokio::test]
async fn monitor_inputs_copy_what_each_plugin_declares_and_how_its_resources_stand() {
    let env = env().await;
    // 25 pages of one item: a listing that spans two runs.
    let rt = Scripted::new(|req| {
        let n: u32 = req.cursor.as_deref().map_or(0, |c| c.parse().unwrap());
        let next = (n + 1).to_string();
        ok(match n {
            24 => page(items(n..n + 1), None, true),
            _ => page(items(n..n + 1), Some(&next), false),
        })
    });
    let monitor = "[[monitors]]\nid = \"many\"\nlabel = \"Many\"\nresource = \"items\"\n\
                   kind = \"count\"\nalert_at = 3\n";
    let m = env
        .start(vec![builtin(
            manifest("big", &[("items", 60)], monitor),
            rt.runtime(),
        )])
        .await;

    // Before any run: enabled, usable, never synced, no listing.
    let (watched, declared) = m.monitor_inputs();
    assert_eq!(watched.len(), 1);
    assert_eq!(watched[0].plugin_id, "big");
    assert_eq!(watched[0].decl.kind, "items");
    assert_eq!(watched[0].interval_secs, 60);
    assert!(watched[0].usable && watched[0].enabled);
    assert_eq!(watched[0].last_ok_at, None);
    assert!(!watched[0].listing);
    assert_eq!(declared.len(), 1);
    assert_eq!(declared[0].plugin_id, "big");
    assert_eq!(declared[0].decl.id, "many");

    // The first run reaches page 20 of 25: a listing is under way.
    m.run_due().await;
    let (watched, _) = m.monitor_inputs();
    assert!(watched[0].listing);
    // The second ends it, and the sync is recorded as good.
    env.advance(secs(60)).await;
    m.run_due().await;
    let (watched, _) = m.monitor_inputs();
    assert!(!watched[0].listing);
    assert_eq!(watched[0].last_ok_at, Some(env.at(60)));

    // Off: not usable and not enabled, but still declared.
    m.set_enabled("big", false).await.unwrap();
    let (watched, declared) = m.monitor_inputs();
    assert!(!watched[0].usable && !watched[0].enabled);
    assert_eq!(declared.len(), 1);
}

// ---------------------------------------------------------------------------
// The keys a record links by

/// A plugin whose `effort` carries the three roles the links read.
fn roled_manifest() -> Manifest {
    let field = |key: &str, role: &str| {
        format!(
            "[[resources.fields]]\nkey = \"{key}\"\nlabel = \"{key}\"\ntype = \"text\"\n\
             role = \"{role}\"\n\n"
        )
    };
    Manifest::parse(&format!(
        "id = \"roled\"\nname = \"Roled\"\nversion = \"1.0.0\"\ncontract = 1\n\
         host = \"in-process\"\n\n\
         [[resources]]\nkind = \"effort\"\nlabel = \"Efforts\"\ninterval_secs = 60\n\n{}{}{}",
        field("place", "worktree"),
        field("repo", "repository"),
        field("head", "branch"),
    ))
    .unwrap_or_else(|e| panic!("roled manifest: {e}"))
}

/// The efforts of [`roled_manifest`], on one done page.
struct Roled(Vec<Item>);

impl Plugin for Roled {
    fn sync(&self, _: &dyn HostApi, _: SyncRequest) -> Result<SyncPage, PluginError> {
        Ok(page(self.0.clone(), None, true))
    }
}

fn effort(id: &str, repo: &str) -> Item {
    Item::new(id, format!("Effort {id}")).with_fields(json!({
        "place": "/path/to/worktree/",
        "repo": repo,
        "head": "agent/a",
    }))
}

#[tokio::test]
async fn a_repository_is_bounded_after_it_is_lower_cased() {
    // `İ` is two bytes and lower-cases to three: 2,048 of them are exactly the bound, and
    // 6,144 bytes once lower-cased.
    let crosses = "İ".repeat(2048);
    let fits = "İ".repeat(1000);
    let exact = "A".repeat(4096);
    assert_eq!(crosses.len(), 4096);
    assert!(crosses.to_lowercase().len() > 4096);
    assert!(fits.to_lowercase().len() < 4096);
    let env = env().await;
    let items = vec![
        effort("crosses", &crosses),
        effort("fits", &fits),
        effort("exact", &exact),
    ];
    let m = env
        .start(vec![builtin(
            roled_manifest(),
            Arc::new(LinkedRuntime::new(Arc::new(Roled(items)), secs(60))),
        )])
        .await;
    m.run_due().await;
    let keys = |id: &str| {
        let m = m.clone();
        let id = id.to_owned();
        async move { m.link_keys("roled", "effort", &id).await.unwrap() }
    };
    let crosses = keys("crosses").await;
    assert!(
        crosses.repository.is_none(),
        "a repository that is over the bound once lower-cased is not kept"
    );
    // The other two roles of the same record are kept.
    assert_eq!(crosses.worktree.as_deref(), Some("/path/to/worktree/"));
    assert_eq!(crosses.branch.as_deref(), Some("agent/a"));
    let fits = keys("fits").await;
    assert_eq!(
        fits.repository.as_deref(),
        Some("İ".repeat(1000).to_lowercase().as_str())
    );
    let exact = keys("exact").await;
    assert_eq!(exact.repository.as_deref(), Some("a".repeat(4096).as_str()));
}

#[tokio::test]
async fn a_disabled_plugin_s_record_still_gives_its_link_keys() {
    let env = env().await;
    let m = env
        .start(vec![builtin(
            roled_manifest(),
            Arc::new(LinkedRuntime::new(
                Arc::new(Roled(vec![effort("e1", "Example.com/Octo/Alpha")])),
                secs(60),
            )),
        )])
        .await;
    m.run_due().await;
    m.set_enabled("roled", false).await.unwrap();
    let keys = m.link_keys("roled", "effort", "e1").await.unwrap();
    assert_eq!(keys.repository.as_deref(), Some("example.com/octo/alpha"));
    assert_eq!(keys.worktree.as_deref(), Some("/path/to/worktree/"));
    assert_eq!(keys.branch.as_deref(), Some("agent/a"));
    assert!(matches!(
        m.link_keys("roled", "effort", "nope").await,
        Err(ManagerError::UnknownRecord)
    ));
}
