//! The monitors as the daemon's one list: the plugins' declared monitors and a
//! person's own, the calls that change them, mutes, and the events an
//! evaluation's changes become.
//!
//! A monitor never needs a client open: everything here is the daemon's own.
//! Evaluations run one at a time (the evaluation lock), a muted monitor or
//! alert is still evaluated and kept but announces nothing, and no log line or
//! `Debug` holds a record's text, a label, a message or a filter's values.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use chrono::{DateTime, TimeDelta, Utc};
use serde_json::json;
use smithagents_core::event::EventKind;
use smithagents_core::ids::AlertId;
use smithagents_core::monitor::{
    Alert, Compare, Monitor, MonitorOrigin, MonitorState, MonitorTarget, NewMonitor, MAX_MONITORS,
};
use smithagents_core::text::hidden;
use smithagents_plugin_protocol::{check_rules, Rules, Span};
use tokio::sync::Mutex;

use super::{
    check_target, depends_on_time, evaluate, is_stale, resolve, Change, Declared, Sources, Watched,
};
use crate::events::EventBus;
use crate::plugins::WallClock;
use crate::store::{AlertsQuery, MonitorRow, Phase, Store, StoreError, StoredMonitor};

/// The most characters of a monitor's label.
const MAX_LABEL_CHARS: usize = 128;
const BAD_LABEL: &str = "the label must be 1 to 128 characters with no hidden characters";
const NOT_EDITABLE: &str =
    "a monitor a plugin ships cannot be changed or deleted: turn it on or off, or mute it";

/// Why a call on the monitors was refused or failed.
#[derive(Debug)]
pub enum MonitorError {
    /// The monitor breaks a rule: the sentence of the `invalid_monitor` row.
    Invalid(String),
    NotFound,
    AlertNotFound,
    /// A plugin's monitor cannot be changed or deleted.
    NotEditable,
    /// This daemon already has 200 monitors.
    TooMany,
    /// A mute that does not end in the future.
    InvalidMute,
    Store(StoreError),
}

impl MonitorError {
    /// The error code a route answers with.
    pub fn code(&self) -> &'static str {
        match self {
            MonitorError::Invalid(_) => "invalid_monitor",
            MonitorError::NotFound => "monitor_not_found",
            MonitorError::AlertNotFound => "alert_not_found",
            MonitorError::NotEditable => "monitor_not_editable",
            MonitorError::TooMany => "monitor_limit",
            MonitorError::InvalidMute => "invalid_mute",
            MonitorError::Store(_) => "internal",
        }
    }

    /// A fixed word for a log line: a store failure's class, otherwise the
    /// error's code. Never the error's text.
    pub fn reason(&self) -> &'static str {
        match self {
            MonitorError::Store(e) => e.class(),
            other => other.code(),
        }
    }

    /// The sentence a person reads: quotes nothing a client sent.
    pub fn message(&self) -> String {
        match self {
            MonitorError::Invalid(why) => why.clone(),
            MonitorError::NotFound => "no such monitor".to_owned(),
            MonitorError::AlertNotFound => "no such alert".to_owned(),
            MonitorError::NotEditable => NOT_EDITABLE.to_owned(),
            MonitorError::TooMany => format!("this daemon already has {MAX_MONITORS} monitors"),
            MonitorError::InvalidMute => "a mute ends at a time in the future".to_owned(),
            // The store's own text can hold a row's text: it stays on
            // `source()`.
            MonitorError::Store(_) => "internal error".to_owned(),
        }
    }
}

impl fmt::Display for MonitorError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message())
    }
}

impl std::error::Error for MonitorError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            MonitorError::Store(e) => Some(e),
            _ => None,
        }
    }
}

impl From<StoreError> for MonitorError {
    fn from(e: StoreError) -> Self {
        MonitorError::Store(e)
    }
}

/// The monitors: the one list, the calls that change it and the events.
#[derive(Clone)]
pub struct MonitorService {
    store: Store,
    /// The engine follows it.
    pub(super) bus: EventBus,
    sources: Arc<dyn Sources>,
    clock: WallClock,
    /// Held by every evaluation and every call that writes a monitor's state
    /// or an alert, so two never run at once.
    lock: Arc<Mutex<()>>,
    /// The enabled monitors the list shows, for the daemon's idle rule.
    watching: Arc<AtomicUsize>,
    /// The wall time of the last purge of history; none before the first.
    last_purge: Arc<Mutex<Option<DateTime<Utc>>>>,
    /// The monitors whose last evaluation by a pass failed, by id, so a
    /// failure is logged once.
    failing: Arc<std::sync::Mutex<HashSet<String>>>,
}

impl MonitorService {
    /// The daemon's: the wall clock is `Utc::now`.
    pub fn new(store: Store, bus: EventBus, sources: Arc<dyn Sources>) -> MonitorService {
        MonitorService::with_clock(store, bus, sources, Arc::new(Utc::now))
    }

    /// The tests': the clock is theirs.
    pub fn with_clock(
        store: Store,
        bus: EventBus,
        sources: Arc<dyn Sources>,
        clock: WallClock,
    ) -> MonitorService {
        MonitorService {
            store,
            bus,
            sources,
            clock,
            lock: Arc::new(Mutex::new(())),
            watching: Arc::new(AtomicUsize::new(0)),
            last_purge: Arc::new(Mutex::new(None)),
            failing: Arc::default(),
        }
    }

    fn now(&self) -> DateTime<Utc> {
        (self.clock)()
    }

    /// Every monitor: the plugins' declared ones (disabled until turned on),
    /// then a person's, by id. `plugin`: only that plugin's. A monitor with
    /// no state row is `ok`, disabled (a person's: enabled).
    ///
    /// # Errors
    ///
    /// [`MonitorError::Store`] when the store fails.
    pub async fn list(&self, plugin: Option<&str>) -> Result<Vec<Monitor>, MonitorError> {
        let now = self.now();
        let loaded = self.read().await?;
        let mut open: HashMap<String, u32> = HashMap::new();
        for stored in self.store.open_alerts().await? {
            *open.entry(stored.alert.monitor_id).or_default() += 1;
        }
        let mut all = loaded.monitors(&open, now);
        if let Some(plugin) = plugin {
            all.retain(
                |m| matches!(&m.origin, MonitorOrigin::Plugin { plugin_id } if plugin_id == plugin),
            );
        }
        Ok(all)
    }

    /// One monitor, as `list` shows it.
    ///
    /// # Errors
    ///
    /// [`MonitorError::NotFound`] for an id no monitor has,
    /// [`MonitorError::Store`] when the store fails.
    pub async fn get(&self, id: &str) -> Result<Monitor, MonitorError> {
        let now = self.now();
        let loaded = self.read().await?;
        self.view(&loaded, id, now).await
    }

    /// Checks (the label, the total, the target and filter, the rules),
    /// stores, enables, evaluates and publishes `monitor_updated`; answers
    /// the monitor.
    ///
    /// # Errors
    ///
    /// [`MonitorError::Invalid`] with the sentence of the first rule the
    /// monitor breaks, [`MonitorError::TooMany`] at 200 monitors,
    /// [`MonitorError::Store`] when the store fails.
    pub async fn create(&self, new: NewMonitor) -> Result<Monitor, MonitorError> {
        check_label(&new.label)?;
        let now = self.now();
        {
            let _held = self.lock.lock().await;
            let loaded = self.load().await?;
            if loaded.bases().len() >= MAX_MONITORS {
                return Err(MonitorError::TooMany);
            }
            self.check_spec(&new)?;
            let id = uuid::Uuid::new_v4().to_string();
            let kind = new.kind;
            let stored = StoredMonitor {
                id: id.clone(),
                spec: new,
                created_at: now,
                updated_at: now,
            };
            self.store.insert_user_monitor(&stored).await?;
            // A person's monitor with no state row reads enabled: it is
            // counted before anything later can fail.
            self.watching.store(loaded.enabled() + 1, Ordering::Relaxed);
            self.store
                .save_monitor_row(&fresh_row(&id, true, now))
                .await?;
            tracing::info!(monitor = %id, kind = kind.as_str(), "monitor created");
            self.evaluated_and_published(&id).await
        }
    }

    /// Replaces a person's monitor with `new` (checked as `create` checks),
    /// evaluates it at once and publishes `monitor_updated`.
    ///
    /// # Errors
    ///
    /// [`MonitorError::NotEditable`] for a plugin's monitor,
    /// [`MonitorError::NotFound`], [`MonitorError::Invalid`] as for `create`,
    /// [`MonitorError::Store`] when the store fails.
    pub async fn update(&self, id: &str, new: NewMonitor) -> Result<Monitor, MonitorError> {
        {
            let _held = self.lock.lock().await;
            let loaded = self.load().await?;
            let Some(old) = loaded.user(id) else {
                return Err(loaded.missing(id));
            };
            check_label(&new.label)?;
            self.check_spec(&new)?;
            let stored = StoredMonitor {
                id: id.to_owned(),
                spec: new,
                created_at: old.created_at,
                updated_at: self.now(),
            };
            if !self.store.update_user_monitor(&stored).await? {
                return Err(MonitorError::NotFound);
            }
            // An edit changes no monitor's enabled mark; the count is kept
            // right whatever the evaluation does.
            self.watching.store(loaded.enabled(), Ordering::Relaxed);
            self.evaluated_and_published(id).await
        }
    }

    /// Removes a person's monitor, its state and its alerts, and publishes
    /// `monitor_updated` for it with `enabled: false`, no alerts and state
    /// `ok`.
    ///
    /// # Errors
    ///
    /// [`MonitorError::NotEditable`] for a plugin's monitor,
    /// [`MonitorError::NotFound`], [`MonitorError::Store`] when the store
    /// fails.
    pub async fn delete(&self, id: &str) -> Result<(), MonitorError> {
        let _held = self.lock.lock().await;
        let now = self.now();
        let loaded = self.load().await?;
        if loaded.user(id).is_none() {
            return Err(loaded.missing(id));
        }
        let mut gone = self.view(&loaded, id, now).await?;
        if !self.store.delete_user_monitor(id).await? {
            return Err(MonitorError::NotFound);
        }
        self.load().await?;
        gone.enabled = false;
        gone.open_alerts = 0;
        gone.state = MonitorState::Ok;
        gone.state_since = None;
        gone.stale = false;
        gone.notes.clear();
        self.publish(EventKind::MonitorUpdated(gone));
        Ok(())
    }

    /// Turns a monitor on or off. On: evaluates it at once. Off: recovers
    /// every live alert it holds (kept as history, announced by
    /// `monitor_updated` only) and forgets what is pending.
    ///
    /// # Errors
    ///
    /// [`MonitorError::NotFound`], [`MonitorError::Store`] when the store
    /// fails.
    pub async fn set_enabled(&self, id: &str, enabled: bool) -> Result<Monitor, MonitorError> {
        let _held = self.lock.lock().await;
        let now = self.now();
        let loaded = self.load().await?;
        let monitor = self.view(&loaded, id, now).await?;
        let mut row = loaded.row_of(&monitor, now);
        if enabled {
            if !row.enabled {
                row.enabled_at = Some(now);
            }
            row.enabled = true;
        } else {
            self.store.recover_live_alerts(id, now).await?;
            settle_off(&mut row, now);
        }
        row.seen_at = now;
        self.store.save_monitor_row(&row).await?;
        let loaded = self.load().await?;
        if enabled {
            return self.evaluated_and_published(id).await;
        }
        let monitor = self.view(&loaded, id, now).await?;
        self.publish(EventKind::MonitorUpdated(monitor.clone()));
        Ok(monitor)
    }

    /// Mutes a monitor until `until`, or for ever. It is still evaluated and
    /// shows its state; it publishes no `alert_raised` or `alert_recovered`.
    ///
    /// # Errors
    ///
    /// [`MonitorError::InvalidMute`] for an `until` that is not in the
    /// future, [`MonitorError::NotFound`], [`MonitorError::Store`] when the
    /// store fails.
    pub async fn mute(
        &self,
        id: &str,
        until: Option<DateTime<Utc>>,
    ) -> Result<Monitor, MonitorError> {
        self.check_mute(until)?;
        self.set_mute(id, true, until).await
    }

    /// Ends a monitor's mute. Announces nothing.
    ///
    /// # Errors
    ///
    /// [`MonitorError::NotFound`], [`MonitorError::Store`] when the store
    /// fails.
    pub async fn unmute(&self, id: &str) -> Result<Monitor, MonitorError> {
        self.set_mute(id, false, None).await
    }

    /// The alerts `q` asks for, newest first, each with the mute that
    /// applies to it (its own or its monitor's).
    ///
    /// A query that names no monitor lists only the alerts of the monitors
    /// `list` shows: a hidden monitor's alerts stay in the store but are not
    /// listed until its plugin loads again. A query that names one reaches it
    /// even when it is hidden. The service sets `q.monitors` itself: a value
    /// the caller puts there is ignored.
    ///
    /// # Errors
    ///
    /// [`MonitorError::Store`] when the store fails.
    pub async fn alerts(&self, q: &AlertsQuery<'_>) -> Result<Vec<Alert>, MonitorError> {
        let now = self.now();
        let loaded = self.read().await?;
        let shown = loaded.ids();
        let query = AlertsQuery {
            monitors: q.monitor.is_none().then_some(shown.as_slice()),
            ..*q
        };
        let alerts = self.store.list_alerts(&query).await?;
        let mutes: HashMap<String, Mute> = loaded
            .rows
            .iter()
            .map(|(id, row)| (id.clone(), Mute::of_row(Some(row), now)))
            .collect();
        Ok(alerts
            .into_iter()
            .map(|a| {
                let mute = mutes.get(&a.monitor_id).copied().unwrap_or_default();
                present(a, mute, now)
            })
            .collect())
    }

    /// Mutes one alert until `until`, or for ever, and publishes
    /// `monitor_updated` for its monitor.
    ///
    /// # Errors
    ///
    /// [`MonitorError::InvalidMute`] for an `until` that is not in the
    /// future, [`MonitorError::AlertNotFound`], [`MonitorError::Store`] when
    /// the store fails.
    pub async fn mute_alert(
        &self,
        id: AlertId,
        until: Option<DateTime<Utc>>,
    ) -> Result<Alert, MonitorError> {
        self.check_mute(until)?;
        self.set_alert_mute(id, true, until).await
    }

    /// Ends one alert's own mute and publishes `monitor_updated` for its
    /// monitor. Announces nothing else.
    ///
    /// # Errors
    ///
    /// [`MonitorError::AlertNotFound`], [`MonitorError::Store`] when the
    /// store fails.
    pub async fn unmute_alert(&self, id: AlertId) -> Result<Alert, MonitorError> {
        self.set_alert_mute(id, false, None).await
    }

    /// The monitors `list(None)` shows with `enabled: true`, for the
    /// daemon's idle rule: read from a count only a call that holds the
    /// evaluation lock stores (a call that changes the list or an enabled
    /// mark, and the engine's passes), never from the store. A read such as
    /// `list` or `get` does not store it, so a service that has not yet
    /// evaluated anything reads 0.
    pub fn watching(&self) -> usize {
        self.watching.load(Ordering::Relaxed)
    }

    /// One monitor's evaluation: brings its alerts to what the data says,
    /// announces what changed, keeps its state, and publishes
    /// `monitor_updated` once when anything but the time of the look
    /// changed. A monitor that is off is left as it is. The engine (the
    /// next task) is its caller; it is `pub` so tests can reach it.
    ///
    /// # Errors
    ///
    /// [`MonitorError::NotFound`], [`MonitorError::Store`] when the store
    /// fails.
    pub async fn evaluate_one(&self, id: &str) -> Result<(), MonitorError> {
        let _held = self.lock.lock().await;
        let ran = self.evaluate_in(id).await?;
        if ran.changed {
            self.publish(EventKind::MonitorUpdated(ran.monitor));
        }
        Ok(())
    }

    /// Evaluates each enabled monitor that watches one of `only`'s
    /// `(plugin id, resource)` pairs; `None`: every enabled monitor. Stores
    /// the count of enabled monitors before it evaluates any. A monitor
    /// whose evaluation fails is logged by its id and the pass goes on. The
    /// engine alone calls it.
    ///
    /// # Errors
    ///
    /// [`MonitorError::Store`] when the list cannot be read.
    pub(crate) async fn evaluate_enabled(
        &self,
        only: Option<&HashSet<(String, String)>>,
    ) -> Result<(), MonitorError> {
        let _held = self.lock.lock().await;
        let loaded = self.load().await?;
        let all = self.sources.watched();
        for monitor in loaded.enabled_monitors() {
            if only.is_none_or(|pairs| watches(&monitor, &all, pairs)) {
                self.evaluate_logged(&monitor.id).await;
            }
        }
        Ok(())
    }

    /// The minute's work, in this order: the mutes whose time has passed
    /// are cleared, each enabled monitor that depends on time, holds a
    /// `for` or changed its `stale` mark is evaluated, the alerts due for a
    /// reminder are announced again, and, an hour after the last time, the
    /// history is purged. A step that fails does not stop the others; the
    /// first failure is answered. The engine alone calls it.
    ///
    /// # Errors
    ///
    /// [`MonitorError::Store`] when the store fails.
    pub(crate) async fn minute(&self) -> Result<(), MonitorError> {
        let _held = self.lock.lock().await;
        let now = self.now();
        let loaded = self.load().await?;
        let ended = self.end_mutes(&loaded, now).await;
        self.reevaluate(&loaded, now).await;
        let reminded = self.renotify(&loaded, now).await;
        let purged = self.purge(&loaded, now).await;
        ended.and(reminded).and(purged)
    }

    /// One evaluation with the lock held; its update is published when
    /// something changed. A failure is logged by the monitor's id with a
    /// fixed reason, and the caller goes on.
    ///
    /// A monitor that keeps failing is logged once when it starts failing
    /// and once when it can be evaluated again, not on every pass.
    async fn evaluate_logged(&self, id: &str) {
        match self.evaluate_in(id).await {
            Ok(ran) => {
                self.no_longer_failing(id);
                if ran.changed {
                    self.publish(EventKind::MonitorUpdated(ran.monitor));
                }
            }
            Err(MonitorError::NotFound) => self.no_longer_failing(id),
            Err(e) => {
                if self.failing_set().insert(id.to_owned()) {
                    tracing::warn!(
                        monitor = %id,
                        reason = %e.reason(),
                        "the monitor could not be evaluated"
                    );
                }
            }
        }
    }

    /// The ids of the monitors whose last evaluation failed.
    fn failing_set(&self) -> std::sync::MutexGuard<'_, HashSet<String>> {
        self.failing
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn no_longer_failing(&self, id: &str) {
        if self.failing_set().remove(id) {
            tracing::info!(monitor = %id, "the monitor can be evaluated again");
        }
    }

    /// Clears every mute whose time has passed, a monitor's and an alert's
    /// own, and publishes `monitor_updated` for each monitor it touched. A
    /// failure for one monitor does not drop the others' events: the first
    /// is kept, the rest go on, and it is answered at the end.
    async fn end_mutes(&self, loaded: &Loaded, now: DateTime<Utc>) -> Result<(), MonitorError> {
        let mut failed: Option<MonitorError> = None;
        let mut touched = self.end_monitor_mutes(loaded, now, &mut failed).await;
        touched.extend(self.end_alert_mutes(now, &mut failed).await);
        touched.sort();
        touched.dedup();
        if touched.is_empty() {
            return failed.map_or(Ok(()), Err);
        }
        let after = match self.read().await {
            Ok(after) => after,
            Err(e) => return Err(failed.unwrap_or(e)),
        };
        for id in touched {
            match self.view(&after, &id, now).await {
                Ok(monitor) => self.publish(EventKind::MonitorUpdated(monitor)),
                // A monitor no one declares any more.
                Err(MonitorError::NotFound) => {}
                Err(e) => {
                    failed.get_or_insert(e);
                }
            }
        }
        failed.map_or(Ok(()), Err)
    }

    /// Clears the monitors' own ended mutes, in the list's order; the ids it
    /// changed.
    async fn end_monitor_mutes(
        &self,
        loaded: &Loaded,
        now: DateTime<Utc>,
        failed: &mut Option<MonitorError>,
    ) -> Vec<String> {
        let mut touched = Vec::new();
        for base in loaded.bases() {
            let Some(row) = loaded.rows.get(&base.id) else {
                continue;
            };
            if row.muted && row.muted_until.is_some_and(|end| end <= now) {
                let mut row = row.clone();
                row.muted = false;
                row.muted_until = None;
                match self.store.save_monitor_row(&row).await {
                    Ok(()) => touched.push(base.id),
                    Err(e) => {
                        failed.get_or_insert(e.into());
                    }
                }
            }
        }
        touched
    }

    /// Clears the open alerts' own ended mutes; the ids of their monitors.
    async fn end_alert_mutes(
        &self,
        now: DateTime<Utc>,
        failed: &mut Option<MonitorError>,
    ) -> Vec<String> {
        let alerts = match self.store.open_alerts().await {
            Ok(alerts) => alerts,
            Err(e) => {
                failed.get_or_insert(e.into());
                return Vec::new();
            }
        };
        let mut touched = Vec::new();
        for mut stored in alerts {
            let alert = &mut stored.alert;
            if alert.muted && alert.muted_until.is_some_and(|end| end <= now) {
                alert.muted = false;
                alert.muted_until = None;
                match self.store.save_alert(&stored).await {
                    Ok(()) => touched.push(stored.alert.monitor_id.clone()),
                    Err(e) => {
                        failed.get_or_insert(e.into());
                    }
                }
            }
        }
        touched
    }

    /// Re-reads `stale` of each enabled monitor, and evaluates the ones
    /// whose filter depends on time, that hold a `for`, or whose mark
    /// changed.
    async fn reevaluate(&self, loaded: &Loaded, now: DateTime<Utc>) {
        let all = self.sources.watched();
        for monitor in loaded.enabled_monitors() {
            let resolved = resolve(&monitor.target, &monitor.filter, &all);
            let was = loaded.rows.get(&monitor.id).is_some_and(|r| r.stale);
            if depends_on_time(&resolved.sources)
                || monitor.hold_secs.is_some()
                || is_stale(&resolved, now) != was
            {
                self.evaluate_logged(&monitor.id).await;
            }
        }
    }

    /// Announces again, with `alert_raised`, each open alert of an enabled
    /// monitor with a `renotify` that is not muted and was last announced
    /// that long ago (or opened, when it never was).
    async fn renotify(&self, loaded: &Loaded, now: DateTime<Utc>) -> Result<(), MonitorError> {
        let watching: HashMap<String, Monitor> = loaded
            .enabled_monitors()
            .into_iter()
            .filter(|m| m.renotify_secs.is_some())
            .map(|m| (m.id.clone(), m))
            .collect();
        // A reminder that fails does not stop the later ones: the first
        // failure is kept and answered at the end.
        let mut failed: Option<MonitorError> = None;
        for stored in self.store.open_alerts().await? {
            let Some(monitor) = watching.get(&stored.alert.monitor_id) else {
                continue;
            };
            let every = monitor
                .renotify_secs
                .and_then(|secs| i64::try_from(secs).ok())
                .and_then(TimeDelta::try_seconds);
            let last = stored.alert.notified_at.unwrap_or(stored.alert.opened_at);
            if every.is_some_and(|every| now.signed_duration_since(last) >= every) {
                let mute = Mute::of_row(loaded.rows.get(&monitor.id), now);
                if let Err(e) = self.raise(&stored.alert, mute, now).await {
                    failed.get_or_insert(e);
                }
            }
        }
        failed.map_or(Ok(()), Err)
    }

    /// The history's purge: the first minute after the service starts, then
    /// whenever the wall clock is an hour or more past the last one.
    async fn purge(&self, loaded: &Loaded, now: DateTime<Utc>) -> Result<(), MonitorError> {
        let mut last = self.last_purge.lock().await;
        if last.is_some_and(|at| now.signed_duration_since(at) < TimeDelta::hours(1)) {
            return Ok(());
        }
        let known: Vec<String> = loaded.bases().into_iter().map(|m| m.id).collect();
        let purged = self.store.purge_monitors(now, &known).await?;
        *last = Some(now);
        tracing::info!(
            alerts = purged.alerts,
            monitors = purged.monitors,
            "monitor history purged"
        );
        Ok(())
    }

    /// Publishes an event. Every caller holds the evaluation lock, so the
    /// events of one alert keep their order across evaluations; the bus's
    /// `publish` is synchronous and never waits for a listener.
    fn publish(&self, kind: EventKind) {
        self.bus.publish(kind);
    }

    /// Reads what makes the list. It does not touch the count of enabled
    /// monitors: a read with no lock could set a stale one.
    async fn read(&self) -> Result<Loaded, MonitorError> {
        let rows = self.store.monitor_rows().await?;
        Ok(Loaded {
            declared: self.sources.declared(),
            users: self.store.user_monitors().await?,
            rows: rows.into_iter().map(|r| (r.id.clone(), r)).collect(),
        })
    }

    /// [`read`](Self::read), and refreshes the count of enabled monitors
    /// from it. Only a call that holds the evaluation lock uses it.
    async fn load(&self) -> Result<Loaded, MonitorError> {
        let loaded = self.read().await?;
        self.watching.store(loaded.enabled(), Ordering::Relaxed);
        Ok(loaded)
    }

    /// One monitor as the list shows it.
    async fn view(
        &self,
        loaded: &Loaded,
        id: &str,
        now: DateTime<Utc>,
    ) -> Result<Monitor, MonitorError> {
        let base = loaded.base(id).ok_or(MonitorError::NotFound)?;
        let open = self.open_count(id).await?;
        Ok(show(base, loaded.rows.get(id), open, now))
    }

    async fn open_count(&self, id: &str) -> Result<u32, MonitorError> {
        let live = self.store.live_alerts(id).await?;
        let open = live.iter().filter(|s| s.phase == Phase::Open).count();
        Ok(u32::try_from(open).unwrap_or(u32::MAX))
    }

    /// The target and filter, then the rules, of a monitor a person sends.
    fn check_spec(&self, new: &NewMonitor) -> Result<(), MonitorError> {
        let all = self.sources.watched();
        check_target(&new.target, &new.filter, &all).map_err(MonitorError::Invalid)?;
        let declared = declared_keys(&new.target, &all);
        let hold = span_text(new.hold_secs);
        let renotify = span_text(new.renotify_secs);
        let rules = Rules {
            kind: new.kind.into(),
            level: new.level.map(Into::into),
            warn_at: new.warn_at,
            alert_at: new.alert_at,
            compare: new.compare.map(Into::into),
            hold: hold.as_deref(),
            renotify: renotify.as_deref(),
            message: new.message.as_deref(),
        };
        check_rules(&rules, &declared)
            .map(|_| ())
            .map_err(|e| MonitorError::Invalid(e.rule().to_owned()))
    }

    fn check_mute(&self, until: Option<DateTime<Utc>>) -> Result<(), MonitorError> {
        match until {
            Some(until) if until <= self.now() => Err(MonitorError::InvalidMute),
            _ => Ok(()),
        }
    }

    /// Evaluates `id` and publishes the monitor's update, whether or not the
    /// evaluation found anything. The caller holds the evaluation lock.
    async fn evaluated_and_published(&self, id: &str) -> Result<Monitor, MonitorError> {
        let ran = self.evaluate_in(id).await?;
        self.publish(EventKind::MonitorUpdated(ran.monitor.clone()));
        Ok(ran.monitor)
    }

    async fn set_mute(
        &self,
        id: &str,
        muted: bool,
        until: Option<DateTime<Utc>>,
    ) -> Result<Monitor, MonitorError> {
        let _held = self.lock.lock().await;
        let now = self.now();
        let loaded = self.load().await?;
        let monitor = self.view(&loaded, id, now).await?;
        let mut row = loaded.row_of(&monitor, now);
        row.muted = muted;
        row.muted_until = until;
        row.seen_at = now;
        self.store.save_monitor_row(&row).await?;
        let shown = Monitor {
            muted,
            muted_until: until,
            ..monitor
        };
        self.publish(EventKind::MonitorUpdated(shown.clone()));
        Ok(shown)
    }

    async fn set_alert_mute(
        &self,
        id: AlertId,
        muted: bool,
        until: Option<DateTime<Utc>>,
    ) -> Result<Alert, MonitorError> {
        let now = self.now();
        let _held = self.lock.lock().await;
        let mut stored = match self.store.alert(id).await? {
            Some(s) if s.phase != Phase::Pending => s,
            _ => return Err(MonitorError::AlertNotFound),
        };
        stored.alert.muted = muted;
        stored.alert.muted_until = until;
        self.store.save_alert(&stored).await?;
        let loaded = self.load().await?;
        let monitor_id = stored.alert.monitor_id.clone();
        match self.view(&loaded, &monitor_id, now).await {
            Ok(monitor) => self.publish(EventKind::MonitorUpdated(monitor)),
            // An alert of a monitor no one declares any more.
            Err(MonitorError::NotFound) => {}
            Err(e) => return Err(e),
        }
        let mute = Mute::of_row(loaded.rows.get(&monitor_id), now);
        Ok(present(stored.alert, mute, now))
    }

    /// One evaluation of `id`, with the lock held by the caller. The alert
    /// events are published after the evaluation, for every change it saved
    /// even when it then failed part way, so a store failure on a later
    /// change loses no event of what was already saved.
    async fn evaluate_in(&self, id: &str) -> Result<Ran, MonitorError> {
        let now = self.now();
        let loaded = self.load().await?;
        let before = self.view(&loaded, id, now).await?;
        if !before.enabled {
            return Ok(Ran {
                monitor: before,
                changed: false,
            });
        }
        let all = self.sources.watched();
        // What the evaluation saved is announced whether it finished or
        // failed part way: its own error is the one returned, and no monitor
        // row is saved nor `monitor_updated` sent for it.
        let mut changes = Vec::new();
        let evaluated = evaluate(&self.store, &all, &before, now, &mut changes).await;
        let announced = self.announce_all(&changes, &before, now).await;
        let found = evaluated?;
        announced?;
        let mut row = loaded.row_of(&before, now);
        if found.state != before.state || row.state_since.is_none() {
            row.state_since = Some(now);
        }
        row.state = found.state;
        row.stale = found.stale;
        row.notes = found.notes;
        row.evaluated_at = Some(now);
        row.seen_at = now;
        self.store.save_monitor_row(&row).await?;
        let open = self.open_count(id).await?;
        let monitor = show(before.clone(), Some(&row), open, now);
        let changed = !changes.is_empty() || differs(&before, &monitor);
        Ok(Ran { monitor, changed })
    }

    /// Announces `changes` in order; stops at the first announce that fails.
    async fn announce_all(
        &self,
        changes: &[Change],
        monitor: &Monitor,
        now: DateTime<Utc>,
    ) -> Result<(), MonitorError> {
        for change in changes {
            self.announce(change, monitor, now).await?;
        }
        Ok(())
    }

    /// What one change of an evaluation says to the world: an alert that
    /// opens or rises and is not muted is raised (and marked notified), one
    /// that recovers and is not muted is recovered, and a muted one, or one
    /// whose level fell, says nothing here (the monitor's update tells it).
    ///
    /// A raise that fails mid-evaluation (the store errors after the alert
    /// is saved open) leaves an alert open with `notified_at` empty. Its
    /// recovery is then silent, since only an announced alert is announced
    /// as recovered (decision 148 a); the alert stays in the list, and
    /// `renotify` speaks for it if the monitor has one.
    async fn announce(
        &self,
        change: &Change,
        monitor: &Monitor,
        now: DateTime<Utc>,
    ) -> Result<(), MonitorError> {
        let mute = Mute::of_monitor(monitor);
        match change {
            Change::Opened(alert) => {
                tracing::info!(monitor = %monitor.id, kind = monitor.kind.as_str(), "alert opened");
                self.raise(alert, mute, now).await
            }
            Change::Escalated(alert) => self.raise(alert, mute, now).await,
            Change::Recovered(alert) => {
                tracing::info!(monitor = %monitor.id, kind = monitor.kind.as_str(), "alert recovered");
                // Only an alert that was announced is announced as recovered.
                let told = alert.notified_at.is_some();
                let alert = present(alert.clone(), mute, now);
                if told && !alert.muted {
                    self.publish(EventKind::AlertRecovered(alert));
                }
                Ok(())
            }
            Change::Updated(_) => Ok(()),
        }
    }

    /// Marks an alert that is not muted as notified, then publishes its
    /// `alert_raised`.
    async fn raise(
        &self,
        alert: &Alert,
        mute: Mute,
        now: DateTime<Utc>,
    ) -> Result<(), MonitorError> {
        let mut alert = present(alert.clone(), mute, now);
        if alert.muted {
            return Ok(());
        }
        alert.notified_at = Some(now);
        if let Some(mut stored) = self.store.alert(alert.id).await? {
            stored.alert.notified_at = Some(now);
            self.store.save_alert(&stored).await?;
        }
        self.publish(EventKind::AlertRaised(alert));
        Ok(())
    }
}

/// What one evaluation left: the monitor as it now reads, and whether
/// anything but the time of the look changed.
struct Ran {
    monitor: Monitor,
    changed: bool,
}

/// Whether what a client shows of a monitor differs, the time of the look
/// aside.
fn differs(a: &Monitor, b: &Monitor) -> bool {
    a.state != b.state || a.stale != b.stale || a.notes != b.notes || a.open_alerts != b.open_alerts
}

/// Everything the list is made of, read at one time.
struct Loaded {
    declared: Vec<Declared>,
    users: Vec<StoredMonitor>,
    rows: HashMap<String, MonitorRow>,
}

impl Loaded {
    /// Every monitor with no state of its own: the plugins' by id, then a
    /// person's by id.
    fn bases(&self) -> Vec<Monitor> {
        let mut plugins: BTreeMap<String, Monitor> = BTreeMap::new();
        for declared in &self.declared {
            let base = base_of_declared(declared);
            plugins.entry(base.id.clone()).or_insert(base);
        }
        let mut users: Vec<Monitor> = self.users.iter().map(base_of_user).collect();
        users.sort_by(|a, b| a.id.cmp(&b.id));
        plugins.into_values().chain(users).collect()
    }

    /// The ids of the monitors `list` shows, got from what it draws from
    /// (no counting of alerts).
    fn ids(&self) -> Vec<String> {
        let declared = self.declared.iter().map(|d| base_of_declared(d).id);
        let users = self.users.iter().map(|u| base_of_user(u).id);
        let mut ids: Vec<String> = declared.chain(users).collect();
        ids.sort();
        ids.dedup();
        ids
    }

    fn base(&self, id: &str) -> Option<Monitor> {
        self.bases().into_iter().find(|m| m.id == id)
    }

    fn user(&self, id: &str) -> Option<&StoredMonitor> {
        self.users.iter().find(|u| u.id == id)
    }

    /// Why `id` is not a person's monitor: a plugin's is not editable, any
    /// other is not found.
    fn missing(&self, id: &str) -> MonitorError {
        if self.base(id).is_some() {
            MonitorError::NotEditable
        } else {
            MonitorError::NotFound
        }
    }

    /// The list, each monitor with its state and its count of open alerts.
    fn monitors(&self, open: &HashMap<String, u32>, now: DateTime<Utc>) -> Vec<Monitor> {
        self.bases()
            .into_iter()
            .map(|base| {
                let count = open.get(&base.id).copied().unwrap_or(0);
                let row = self.rows.get(&base.id);
                show(base, row, count, now)
            })
            .collect()
    }

    /// The monitors of the list that are enabled, as `bases` makes them.
    fn enabled_monitors(&self) -> Vec<Monitor> {
        self.bases()
            .into_iter()
            .filter(|m| self.rows.get(&m.id).map_or(m.enabled, |r| r.enabled))
            .collect()
    }

    /// How many monitors of the list are enabled.
    fn enabled(&self) -> usize {
        self.enabled_monitors().len()
    }

    /// The state row of `monitor`: the stored one, or what a monitor with
    /// none reads as.
    fn row_of(&self, monitor: &Monitor, now: DateTime<Utc>) -> MonitorRow {
        self.rows
            .get(&monitor.id)
            .cloned()
            .unwrap_or_else(|| fresh_row(&monitor.id, monitor.enabled, now))
    }
}

/// Whether `monitor` watches one of the `(plugin id, resource)` pairs.
fn watches(monitor: &Monitor, all: &[Watched], pairs: &HashSet<(String, String)>) -> bool {
    resolve(&monitor.target, &monitor.filter, all)
        .sources
        .iter()
        .any(|s| pairs.contains(&(s.watched.plugin_id.clone(), s.watched.decl.kind.clone())))
}

/// The row of a monitor never evaluated.
fn fresh_row(id: &str, enabled: bool, now: DateTime<Utc>) -> MonitorRow {
    MonitorRow {
        id: id.to_owned(),
        enabled,
        enabled_at: enabled.then_some(now),
        muted: false,
        muted_until: None,
        state: MonitorState::Ok,
        state_since: None,
        stale: false,
        notes: Vec::new(),
        evaluated_at: None,
        seen_at: now,
    }
}

/// A row turned off: nothing is held, so it reads `ok` with no notes.
fn settle_off(row: &mut MonitorRow, now: DateTime<Utc>) {
    row.enabled = false;
    if row.state != MonitorState::Ok {
        row.state_since = Some(now);
    }
    row.state = MonitorState::Ok;
    row.stale = false;
    row.notes.clear();
}

/// A monitor a manifest declares, with no state: off.
fn base_of_declared(declared: &Declared) -> Monitor {
    let decl = &declared.decl;
    let plugin_id = &declared.plugin_id;
    let secs = |text: &Option<String>| text.as_deref().and_then(Span::parse).map(|span| span.secs);
    Monitor {
        id: format!("{plugin_id}:{}", decl.id),
        origin: MonitorOrigin::Plugin {
            plugin_id: plugin_id.clone(),
        },
        label: decl.label.clone(),
        target: MonitorTarget::Resource {
            plugin_id: plugin_id.clone(),
            resource: decl.resource.clone(),
        },
        filter: decl.filter.clone().unwrap_or_else(|| json!({})),
        kind: decl.kind.into(),
        level: decl.level.map(Into::into),
        warn_at: decl.warn_at,
        alert_at: decl.alert_at,
        compare: decl.compare.map_or(Compare::AtLeast, Into::into),
        hold_secs: secs(&decl.hold),
        renotify_secs: secs(&decl.renotify),
        message: decl.message.clone(),
        ..unseen(false)
    }
}

/// A person's monitor, with no state: on.
fn base_of_user(stored: &StoredMonitor) -> Monitor {
    let spec = &stored.spec;
    Monitor {
        id: stored.id.clone(),
        origin: MonitorOrigin::User,
        label: spec.label.clone(),
        target: spec.target.clone(),
        filter: spec.filter.clone(),
        kind: spec.kind,
        level: spec.level,
        warn_at: spec.warn_at,
        alert_at: spec.alert_at,
        compare: spec.compare.unwrap_or(Compare::AtLeast),
        hold_secs: spec.hold_secs,
        renotify_secs: spec.renotify_secs,
        message: spec.message.clone(),
        ..unseen(true)
    }
}

/// What a monitor reads as before anything is known of it.
fn unseen(enabled: bool) -> Monitor {
    Monitor {
        id: String::new(),
        origin: MonitorOrigin::User,
        label: String::new(),
        target: MonitorTarget::Shape {
            shape: String::new(),
        },
        filter: json!({}),
        kind: smithagents_core::monitor::MonitorKind::Each,
        level: None,
        warn_at: None,
        alert_at: None,
        compare: Compare::AtLeast,
        hold_secs: None,
        renotify_secs: None,
        message: None,
        enabled,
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

/// `base` with the state its row keeps and its count of open alerts. A mute
/// whose time has passed reads as no mute.
fn show(mut base: Monitor, row: Option<&MonitorRow>, open: u32, now: DateTime<Utc>) -> Monitor {
    base.open_alerts = open;
    if let Some(row) = row {
        let mute = Mute::of_row(Some(row), now);
        base.enabled = row.enabled;
        base.muted = mute.on;
        base.muted_until = mute.until;
        base.state = row.state;
        base.state_since = row.state_since;
        base.stale = row.stale;
        base.notes.clone_from(&row.notes);
        base.evaluated_at = row.evaluated_at;
    }
    base
}

/// A mute as it stands at one time: in force or not, and until when.
#[derive(Debug, Clone, Copy, Default)]
struct Mute {
    on: bool,
    until: Option<DateTime<Utc>>,
}

impl Mute {
    /// A mute set (`muted`) is in force until its end, if it has one.
    fn at(muted: bool, until: Option<DateTime<Utc>>, now: DateTime<Utc>) -> Mute {
        let on = muted && until.is_none_or(|end| end > now);
        Mute {
            on,
            until: until.filter(|_| on),
        }
    }

    fn of_row(row: Option<&MonitorRow>, now: DateTime<Utc>) -> Mute {
        row.map_or_else(Mute::default, |r| Mute::at(r.muted, r.muted_until, now))
    }

    /// What a monitor shows is already read at its time.
    fn of_monitor(monitor: &Monitor) -> Mute {
        Mute {
            on: monitor.muted,
            until: monitor.muted_until,
        }
    }
}

/// `alert` as it reads now: muted by its own mute or its monitor's `mute`.
fn present(mut alert: Alert, mute: Mute, now: DateTime<Utc>) -> Alert {
    let own = Mute::at(alert.muted, alert.muted_until, now);
    let applies = if own.on { own } else { mute };
    alert.muted = applies.on;
    alert.muted_until = applies.until;
    alert
}

/// The label: shown text of 1 to 128 characters, none of them hidden.
fn check_label(label: &str) -> Result<(), MonitorError> {
    let bad = label.trim().is_empty()
        || label.chars().count() > MAX_LABEL_CHARS
        || label.chars().any(hidden);
    if bad {
        return Err(MonitorError::Invalid(BAD_LABEL.to_owned()));
    }
    Ok(())
}

/// The keys a message may name besides the built-ins: the target's fields
/// (a shape's: none).
fn declared_keys<'a>(target: &MonitorTarget, all: &'a [Watched]) -> Vec<&'a str> {
    match target {
        MonitorTarget::Resource {
            plugin_id,
            resource,
        } => all
            .iter()
            .find(|w| w.plugin_id == *plugin_id && w.decl.kind == *resource)
            .map(|w| w.decl.fields.iter().map(|f| f.key.as_str()).collect())
            .unwrap_or_default(),
        MonitorTarget::Shape { .. } => Vec::new(),
    }
}

/// A span of `secs` as the rules read one (`10m`); a count of seconds that
/// is not a whole number of minutes, hours, days or weeks is text no span
/// parses from, so the rules refuse it as they refuse any bad span.
fn span_text(secs: Option<u64>) -> Option<String> {
    let secs = secs?;
    let whole = [('w', 604_800), ('d', 86_400), ('h', 3_600), ('m', 60)]
        .into_iter()
        .find(|&(_, size)| secs > 0 && secs % size == 0);
    Some(match whole {
        Some((unit, size)) => format!("{}{unit}", secs / size),
        None => "?".to_owned(),
    })
}
