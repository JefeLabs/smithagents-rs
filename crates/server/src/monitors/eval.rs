//! One evaluation of a monitor: given the monitor and the daemon's data at a
//! time, bring its alerts to what the data says.
//!
//! It writes alerts and nothing else, and publishes nothing: what it did is
//! the [`Change`]s it pushes into the caller's sink, each right after its
//! save. A watched resource with no data is never read
//! (stale data must not open or recover anything), a resource whose listing is
//! under way across runs is read but its missing records are not taken as
//! gone, and a cap of 500 records never recovers an alert by absence.
//!
//! No text of a record, a filter or a message is logged; the one log line
//! holds the monitor's id and kind.

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::sync::{Mutex, PoisonError};

use chrono::{DateTime, SecondsFormat, TimeDelta, Utc};
use serde_json::{Number, Value};
use smithagents_core::ids::AlertId;
use smithagents_core::monitor::{
    Alert, AlertLevel, AlertRecord, AlertState, Compare, Monitor, MonitorKind, MonitorState,
    MonitorTarget,
};
use smithagents_core::plugin::ResourceItem;
use smithagents_core::text::line;
use smithagents_plugin_protocol::{
    render_message, FieldDecl, FieldType, Filter, ResourceDecl, SortDir, COUNT_KEY,
    MAX_MESSAGE_TEMPLATE_CHARS,
};

use super::{
    resolve, Resolved, Watched, WatchedFilter, MAX_EACH_ALERTS, NO_DATA_INTERVALS, NO_DATA_MIN_SECS,
};
use crate::store::{ItemsQuery, Phase, Store, StoreError, StoredAlert};

/// The most notes an evaluation keeps: seven, then `and <n> more`.
const MAX_NOTES: usize = 8;
/// The most records one page of the cache gives.
const PAGE: u32 = 200;
/// The most ids one question to the cache holds.
const MAX_ASKED: usize = 500;
/// The most characters of a record's title in an alert.
const MAX_TITLE_CHARS: usize = 512;
/// The most bytes of a record's plugin id, resource and id in an alert.
const MAX_ADDRESS_BYTES: usize = 512;
const CAP_NOTE: &str = "more than 500 records match; alerts are kept for the first 500";

/// What one evaluation found and did. `Debug` is by hand: the state, the
/// flag and counts, never a note (a note names a plugin and a resource).
#[derive(Clone)]
pub struct Evaluation {
    pub state: MonitorState,
    pub stale: bool,
    /// The Texts table's sentences, in this order: broken, stale, left out,
    /// cap. At most 8: seven, then `and <n> more` (the store refuses more
    /// than 8).
    pub notes: Vec<String>,
}

impl fmt::Debug for Evaluation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Evaluation")
            .field("state", &self.state)
            .field("stale", &self.stale)
            .field("notes", &self.notes.len())
            .finish()
    }
}

/// An alert as the evaluation left it (an alert prints its id and kind only).
#[derive(Debug, Clone)]
pub enum Change {
    /// A pending alert became open, or a new one opened.
    Opened(Alert),
    /// An open alert's level rose.
    Escalated(Alert),
    /// An open alert's level fell, or its message changed.
    Updated(Alert),
    Recovered(Alert),
}

/// Why a resource has no data.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stale {
    Off,
    CannotRun,
    NeverSynced,
    Silent,
}

impl Stale {
    /// The tail of the `no data` sentence.
    fn reason(self) -> &'static str {
        match self {
            Stale::Off => "the plugin is turned off",
            Stale::CannotRun => "the plugin cannot run",
            Stale::NeverSynced => "the resource has not synced yet",
            Stale::Silent => "no successful sync for three intervals (at least 15 minutes)",
        }
    }
}

/// Why `w` has no data at `now`, if it has none.
fn stale_of(w: &Watched, now: DateTime<Utc>) -> Option<Stale> {
    if !w.enabled {
        return Some(Stale::Off);
    }
    if !w.usable {
        return Some(Stale::CannotRun);
    }
    let Some(last) = w.last_ok_at else {
        return Some(Stale::NeverSynced);
    };
    let limit = (u64::from(NO_DATA_INTERVALS) * u64::from(w.interval_secs)).max(NO_DATA_MIN_SECS);
    let limit = i64::try_from(limit)
        .ok()
        .and_then(TimeDelta::try_seconds)
        .unwrap_or(TimeDelta::MAX);
    (now.signed_duration_since(last) > limit).then_some(Stale::Silent)
}

/// Whether every resource the monitor watches has no data at `now`, for the
/// minute's re-reading. No store is read.
pub fn is_stale(resolved: &Resolved, now: DateTime<Utc>) -> bool {
    !resolved.sources.is_empty()
        && resolved
            .sources
            .iter()
            .all(|s| stale_of(&s.watched, now).is_some())
}

/// One evaluation of `monitor` at `now`.
///
/// # Errors
///
/// The store's error, as it is (a read or a write of an alert failed);
/// what was written before it stays, and the next evaluation starts from it.
///
/// Each [`Change`] is pushed into `sink` right after the save that made it,
/// so on an error `sink` still holds the changes of what was saved.
pub async fn evaluate(
    store: &Store,
    all: &[Watched],
    monitor: &Monitor,
    now: DateTime<Utc>,
    sink: &mut Vec<Change>,
) -> Result<Evaluation, StoreError> {
    let cx = Cx {
        store,
        all,
        monitor,
        now,
        sink: Mutex::new(sink),
    };
    let resolved = resolve(&monitor.target, &monitor.filter, all);
    let found = match resolved.broken {
        Some(why) => Found {
            notes: vec![why.to_owned()],
            ..Found::default()
        },
        None => cx.find(&resolved).await?,
    };
    let state = settle(store, &monitor.id, found.stale).await?;
    tracing::debug!(monitor = %monitor.id, kind = monitor.kind.as_str(), "evaluated");
    Ok(Evaluation {
        state,
        stale: found.stale,
        notes: bound_notes(found.notes),
    })
}

/// The monitor's state: the highest level among its open alerts, else
/// `NoData` when it is stale, else `Ok`.
async fn settle(store: &Store, monitor_id: &str, stale: bool) -> Result<MonitorState, StoreError> {
    let live = store.live_alerts(monitor_id).await?;
    let top = live
        .iter()
        .filter(|s| s.phase == Phase::Open)
        .map(|s| s.alert.level)
        .max();
    Ok(match top {
        Some(AlertLevel::Alert) => MonitorState::Alert,
        Some(AlertLevel::Warn) => MonitorState::Warn,
        None if stale => MonitorState::NoData,
        None => MonitorState::Ok,
    })
}

/// `notes` as a monitor keeps them: at most [`MAX_NOTES`], the last of them
/// `and <n> more` when some were left out.
fn bound_notes(mut notes: Vec<String>) -> Vec<String> {
    if notes.len() > MAX_NOTES {
        let more = notes.len() - (MAX_NOTES - 1);
        notes.truncate(MAX_NOTES - 1);
        notes.push(format!("and {more} more"));
    }
    notes
}

/// What the evaluation of the sources found, before the state is settled.
#[derive(Default)]
struct Found {
    notes: Vec<String>,
    stale: bool,
}

/// What one evaluation holds throughout.
struct Cx<'a> {
    store: &'a Store,
    all: &'a [Watched],
    monitor: &'a Monitor,
    now: DateTime<Utc>,
    /// The caller's: each change goes in right after its save.
    sink: Mutex<&'a mut Vec<Change>>,
}

/// What an alert should say now.
struct Desired {
    key: String,
    level: AlertLevel,
    message: String,
    record: Option<AlertRecord>,
}

/// A record that matches, with where it was read.
struct Matched<'a> {
    key: String,
    source: &'a WatchedFilter,
    item: ResourceItem,
}

/// The records an `each` monitor matches, at most [`MAX_EACH_ALERTS`].
#[derive(Default)]
struct Matches<'a> {
    found: Vec<Matched<'a>>,
    keys: HashSet<String>,
    /// More records match than were read.
    capped: bool,
}

impl<'a> Matches<'a> {
    /// Takes the records of a page of `source` it has not got, up to the cap.
    /// A record can come twice (a sync between two pages moved it later in
    /// the order): it counts once.
    fn take(&mut self, source: &'a WatchedFilter, items: Vec<ResourceItem>) {
        for item in items {
            let key = record_key(
                &source.watched.plugin_id,
                &source.watched.decl.kind,
                &item.id,
            );
            if self.keys.contains(&key) {
                continue;
            }
            if self.found.len() >= MAX_EACH_ALERTS {
                self.capped = true;
                return;
            }
            self.keys.insert(key.clone());
            self.found.push(Matched { key, source, item });
        }
    }
}

/// A record's address in an alert's key.
fn record_key(plugin_id: &str, resource: &str, id: &str) -> String {
    format!("{plugin_id}\0{resource}\0{id}")
}

/// The plugin id, resource and record id of a key; `None` for one that is
/// not a record's (a `count` alert's is empty).
fn split_key(key: &str) -> Option<(&str, &str, &str)> {
    let mut parts = key.splitn(3, '\0');
    Some((parts.next()?, parts.next()?, parts.next()?))
}

impl Cx<'_> {
    /// Hands the caller what a save just changed (nothing, when the save
    /// was of an alert that says nothing).
    fn note(&self, change: Option<Change>) {
        if let Some(change) = change {
            self.sink
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(change);
        }
    }

    /// Splits the sources by whether they have data, and evaluates the
    /// monitor over the ones that do.
    async fn find(&self, resolved: &Resolved) -> Result<Found, StoreError> {
        let mut stale = Vec::new();
        let mut read = Vec::new();
        for s in &resolved.sources {
            match stale_of(&s.watched, self.now) {
                Some(why) => stale.push((&s.watched, why)),
                None => read.push(s),
            }
        }
        let left_out = resolved
            .left_out
            .iter()
            .map(|l| format!("left out: {}:{} ({})", l.plugin_id, l.resource, l.reason));
        if let (true, Some(&(_, why))) = (read.is_empty(), stale.first()) {
            let mut notes = vec![format!("no data: {}", why.reason())];
            notes.extend(left_out);
            return Ok(Found { notes, stale: true });
        }
        let mut notes: Vec<String> = stale
            .iter()
            .map(|(w, why)| {
                format!(
                    "no data from {}:{} ({})",
                    w.plugin_id,
                    w.decl.kind,
                    why.reason()
                )
            })
            .collect();
        notes.extend(left_out);
        let live = self.store.live_alerts(&self.monitor.id).await?;
        let capped = match self.monitor.kind {
            MonitorKind::Each => self.evaluate_each(&read, live).await?,
            MonitorKind::Count => {
                self.evaluate_count(&resolved.sources, !stale.is_empty(), live)
                    .await?;
                false
            }
        };
        if capped {
            notes.push(CAP_NOTE.to_owned());
        }
        Ok(Found {
            notes,
            stale: false,
        })
    }

    /// An `each` monitor over the sources it can read: one alert per matching
    /// record, recovered when its record stops matching. The flag says that
    /// more records match than were read.
    async fn evaluate_each(
        &self,
        read: &[&WatchedFilter],
        live: Vec<StoredAlert>,
    ) -> Result<bool, StoreError> {
        let matches = self.read_matches(read).await?;
        let level = self.monitor.level.unwrap_or(AlertLevel::Warn);
        let by_key: HashMap<&str, &StoredAlert> =
            live.iter().map(|s| (s.key.as_str(), s)).collect();
        let retired = self.retire_gone(read, &live, &matches).await?;
        // A ceiling on the live alerts: none opens while 500 are live.
        let mut room = MAX_EACH_ALERTS.saturating_sub(live.len().saturating_sub(retired));
        let mut capped = matches.capped;
        for m in &matches.found {
            let existing = by_key.get(m.key.as_str()).copied();
            if existing.is_none() {
                if room == 0 {
                    capped = true;
                    continue;
                }
                room -= 1;
            }
            let w = &m.source.watched;
            let want = Desired {
                key: m.key.clone(),
                level,
                message: self.each_message(&w.decl, &m.item),
                record: Some(alert_record(w, &m.item)),
            };
            self.note(self.settle_alert(existing, want).await?);
        }
        Ok(capped)
    }

    /// The matching records of each source, oldest first, until the cap.
    async fn read_matches<'s>(
        &self,
        read: &[&'s WatchedFilter],
    ) -> Result<Matches<'s>, StoreError> {
        let mut matches = Matches::default();
        for &source in read {
            self.read_source(source, &mut matches).await?;
            if matches.capped {
                break;
            }
        }
        Ok(matches)
    }

    /// The pages of one source, by the cache's keyset paging. A filter that
    /// matches nothing is not read.
    async fn read_source<'s>(
        &self,
        source: &'s WatchedFilter,
        out: &mut Matches<'s>,
    ) -> Result<(), StoreError> {
        let Some(filter) = source.filter.as_ref() else {
            return Ok(());
        };
        let w = &source.watched;
        let mut after: Option<String> = None;
        while !out.capped {
            // One more than the room left: a record past the cap shows it.
            let room = MAX_EACH_ALERTS.saturating_sub(out.found.len()) + 1;
            let limit = u32::try_from(room).map_or(PAGE, |n| n.min(PAGE));
            let query = ItemsQuery {
                limit,
                after: after.as_deref(),
                q: None,
                sort: ("updated_at", SortDir::Asc),
                filter: Some(filter),
                parent: None,
            };
            let page = self
                .store
                .list_items(&w.plugin_id, &w.decl, &query, self.now)
                .await?;
            out.take(source, page.items);
            match page.next {
                Some(next) => after = Some(next),
                None => break,
            }
        }
        Ok(())
    }

    /// Recovers (or deletes, when pending) the live alerts whose record is
    /// not among the matches and is known to be gone or to no longer match.
    /// An alert of a source that was not read, or whose record is not known
    /// to be gone, is kept; one of a source the monitor no longer watches, or
    /// that is not a record's, is retired. Also says how many alerts left
    /// the live ones (a pending one is deleted, not announced).
    async fn retire_gone(
        &self,
        read: &[&WatchedFilter],
        live: &[StoredAlert],
        matches: &Matches<'_>,
    ) -> Result<usize, StoreError> {
        let mut retired = 0;
        let mut asked: Vec<Vec<(&StoredAlert, &str)>> = vec![Vec::new(); read.len()];
        for stored in live.iter().filter(|s| !matches.keys.contains(&s.key)) {
            let parts = split_key(&stored.key);
            let stray = parts.is_none_or(|(plugin, kind, _)| {
                // No record: a `count` monitor's alert, kept from before.
                no_longer_watched(&self.monitor.target, self.all, plugin, kind)
            });
            let Some((plugin, kind, id)) = parts.filter(|_| !stray) else {
                self.note(self.retire(stored).await?);
                retired += 1;
                continue;
            };
            let source = read
                .iter()
                .position(|s| s.watched.plugin_id == plugin && s.watched.decl.kind == kind);
            if let Some(i) = source {
                asked[i].push((stored, id));
            }
        }
        for (source, group) in read.iter().zip(asked) {
            if group.is_empty() {
                continue;
            }
            let ids: Vec<String> = group.iter().map(|(_, id)| (*id).to_owned()).collect();
            let gone = self.gone_ids(source, &ids, matches.capped).await?;
            for (stored, id) in group {
                if gone.contains(id) {
                    self.note(self.retire(stored).await?);
                    retired += 1;
                }
            }
        }
        Ok(retired)
    }

    /// Of `ids`, the records of `source` that may be taken as gone. When its
    /// listing is under way, only a record that exists and no longer
    /// matches; else, when the matches were cut, only one that no longer
    /// matches; else every one.
    async fn gone_ids(
        &self,
        source: &WatchedFilter,
        ids: &[String],
        capped: bool,
    ) -> Result<HashSet<String>, StoreError> {
        let w = &source.watched;
        if !w.listing && !capped {
            return Ok(ids.iter().cloned().collect());
        }
        let still = match &source.filter {
            Some(filter) => self.ask(w, Some(filter), ids).await?,
            None => HashSet::new(),
        };
        if !w.listing {
            return Ok(ids
                .iter()
                .filter(|id| !still.contains(*id))
                .cloned()
                .collect());
        }
        let exists = self.ask(w, None, ids).await?;
        Ok(exists
            .into_iter()
            .filter(|id| !still.contains(id))
            .collect())
    }

    /// Of `ids`, those that exist (no filter) or match `filter`.
    async fn ask(
        &self,
        w: &Watched,
        filter: Option<&Filter>,
        ids: &[String],
    ) -> Result<HashSet<String>, StoreError> {
        let mut found = HashSet::new();
        for chunk in ids.chunks(MAX_ASKED) {
            let among = self
                .store
                .matching_among(&w.plugin_id, &w.decl, filter, chunk, self.now)
                .await?;
            found.extend(among);
        }
        Ok(found)
    }

    /// A `count` monitor: the sum of the matches over its sources, taken only
    /// when every source has data and none is mid-listing (a partial listing
    /// counts too few or too many in either direction). Otherwise its level
    /// and alert are kept as they are.
    async fn evaluate_count(
        &self,
        sources: &[WatchedFilter],
        any_stale: bool,
        live: Vec<StoredAlert>,
    ) -> Result<(), StoreError> {
        if any_stale || sources.is_empty() || sources.iter().any(|s| s.watched.listing) {
            return Ok(());
        }
        let mut total: u64 = 0;
        for s in sources.iter().filter(|s| s.filter.is_some()) {
            let w = &s.watched;
            let n = self
                .store
                .count_matching(&w.plugin_id, &w.decl, s.filter.as_ref(), self.now)
                .await?;
            total = total.saturating_add(n);
        }
        let mut existing: Option<&StoredAlert> = None;
        for stored in &live {
            if stored.key.is_empty() && existing.is_none() {
                existing = Some(stored);
            } else {
                // An alert of a record, kept from when this was an `each`.
                self.note(self.retire(stored).await?);
            }
        }
        match count_level(self.monitor, total) {
            None => {
                if let Some(stored) = existing {
                    self.note(self.retire(stored).await?);
                }
            }
            Some(level) => {
                let want = Desired {
                    key: String::new(),
                    level,
                    message: self.count_message(total),
                    record: None,
                };
                self.note(self.settle_alert(existing, want).await?);
            }
        }
        Ok(())
    }

    /// Brings the alert of `existing` (none: a new one) to `want`: a new one
    /// is pending, and opens when the `for` has passed; a pending one opens
    /// when it has; an open one is updated or escalated when it differs.
    async fn settle_alert(
        &self,
        existing: Option<&StoredAlert>,
        want: Desired,
    ) -> Result<Option<Change>, StoreError> {
        let Some(existing) = existing else {
            return self.begin(want).await;
        };
        let mut stored = existing.clone();
        let before = stored.alert.level;
        let (announce, dirty) = apply(&mut stored.alert, &want);
        if stored.phase == Phase::Pending {
            return self.open_when_due(stored, dirty).await;
        }
        if !dirty {
            return Ok(None);
        }
        self.store.save_alert(&stored).await?;
        if !announce {
            // Only the record's title changed: saved, not announced.
            return Ok(None);
        }
        Ok(Some(if stored.alert.level > before {
            Change::Escalated(stored.alert)
        } else {
            Change::Updated(stored.alert)
        }))
    }

    /// A new alert, first seen now.
    async fn begin(&self, want: Desired) -> Result<Option<Change>, StoreError> {
        let stored = StoredAlert {
            alert: Alert {
                id: AlertId::new(),
                monitor_id: self.monitor.id.clone(),
                level: want.level,
                state: AlertState::Open,
                record: want.record,
                message: want.message,
                opened_at: self.now,
                recovered_at: None,
                muted: false,
                muted_until: None,
                notified_at: None,
            },
            key: want.key,
            phase: Phase::Pending,
            since: self.now,
        };
        self.open_when_due(stored, true).await
    }

    /// Opens a pending alert when its condition has held for the monitor's
    /// `for` since it was first seen; else keeps it pending, written only
    /// when it changed.
    async fn open_when_due(
        &self,
        mut stored: StoredAlert,
        changed: bool,
    ) -> Result<Option<Change>, StoreError> {
        if self.hold_is_over(stored.since) {
            stored.phase = Phase::Open;
            stored.alert.opened_at = self.now;
            self.store.save_alert(&stored).await?;
            return Ok(Some(Change::Opened(stored.alert)));
        }
        if changed {
            self.store.save_alert(&stored).await?;
        }
        Ok(None)
    }

    fn hold_is_over(&self, since: DateTime<Utc>) -> bool {
        match self.monitor.hold_secs {
            None => true,
            Some(secs) => i64::try_from(secs)
                .ok()
                .and_then(TimeDelta::try_seconds)
                .is_some_and(|hold| self.now.signed_duration_since(since) >= hold),
        }
    }

    /// Recovers an open alert; deletes a pending one, which never opened.
    async fn retire(&self, stored: &StoredAlert) -> Result<Option<Change>, StoreError> {
        if stored.phase == Phase::Pending {
            self.store.delete_alert(stored.alert.id).await?;
            return Ok(None);
        }
        let mut recovered = stored.clone();
        recovered.phase = Phase::Recovered;
        recovered.alert.state = AlertState::Recovered;
        recovered.alert.recovered_at = Some(self.now);
        self.store.save_alert(&recovered).await?;
        Ok(Some(Change::Recovered(recovered.alert)))
    }

    /// What an `each` alert says: the monitor's message with the record's
    /// values, or, when that is empty or there is none, the record's title.
    fn each_message(&self, decl: &ResourceDecl, item: &ResourceItem) -> String {
        let rendered = self
            .monitor
            .message
            .as_deref()
            .map(|template| render_message(template, &|key| item_value(decl, item, key)))
            .unwrap_or_default();
        if !rendered.is_empty() {
            return rendered;
        }
        let title = line(&item.title, MAX_MESSAGE_TEMPLATE_CHARS);
        if title.is_empty() {
            line(&self.monitor.label, MAX_MESSAGE_TEMPLATE_CHARS)
        } else {
            title
        }
    }

    /// What a `count` alert says: the monitor's message with `{count}`, or,
    /// when that is empty or there is none, `<label>: <count>`.
    fn count_message(&self, total: u64) -> String {
        let rendered = self
            .monitor
            .message
            .as_deref()
            .map(|template| {
                render_message(template, &|key| {
                    (key == COUNT_KEY).then(|| total.to_string())
                })
            })
            .unwrap_or_default();
        if !rendered.is_empty() {
            return rendered;
        }
        line(
            &format!("{}: {total}", self.monitor.label),
            MAX_MESSAGE_TEMPLATE_CHARS,
        )
    }
}

/// Sets `alert` to `want`. The first flag says the level or the message
/// changed (a change to announce); the second that anything differed,
/// including the record's title (a change to save).
fn apply(alert: &mut Alert, want: &Desired) -> (bool, bool) {
    let announce = alert.level != want.level || alert.message != want.message;
    let dirty = announce || alert.record != want.record;
    alert.level = want.level;
    alert.message.clone_from(&want.message);
    alert.record.clone_from(&want.record);
    (announce, dirty)
}

/// Whether the record at (`plugin`, `kind`) is of a source the monitor no
/// longer watches, so its alert is to recover. A resource target watches one
/// resource only. A shape target no longer watches a resource that is loaded
/// and not of the shape (or not declared by a plugin that is loaded); one
/// whose plugin is not loaded stays "no data" and keeps its alert.
fn no_longer_watched(target: &MonitorTarget, all: &[Watched], plugin: &str, kind: &str) -> bool {
    match target {
        MonitorTarget::Resource {
            plugin_id,
            resource,
        } => plugin_id != plugin || resource != kind,
        MonitorTarget::Shape { shape } => {
            match all
                .iter()
                .find(|w| w.plugin_id == plugin && w.decl.kind == kind)
            {
                Some(w) => w.decl.shape.as_deref() != Some(shape.as_str()),
                None => all.iter().any(|w| w.plugin_id == plugin),
            }
        }
    }
}

/// The level a count of `count` is at, if any: `Alert` when it is at or
/// past `alert_at`, else `Warn` when at or past `warn_at`, the way round
/// the monitor's `compare` says.
fn count_level(monitor: &Monitor, count: u64) -> Option<AlertLevel> {
    let reached = |at: Option<u32>| {
        at.is_some_and(|at| match monitor.compare {
            Compare::AtLeast => count >= u64::from(at),
            Compare::AtMost => count <= u64::from(at),
        })
    };
    if reached(monitor.alert_at) {
        Some(AlertLevel::Alert)
    } else if reached(monitor.warn_at) {
        Some(AlertLevel::Warn)
    } else {
        None
    }
}

/// The record an alert is about, its members bounded.
fn alert_record(w: &Watched, item: &ResourceItem) -> AlertRecord {
    AlertRecord {
        plugin_id: bound(&w.plugin_id, MAX_ADDRESS_BYTES),
        resource: bound(&w.decl.kind, MAX_ADDRESS_BYTES),
        id: bound(&item.id, MAX_ADDRESS_BYTES),
        title: line(&item.title, MAX_TITLE_CHARS),
    }
}

/// `text` cut to at most `max` bytes, on a character boundary.
fn bound(text: &str, max: usize) -> String {
    let mut end = max.min(text.len());
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text.get(..end).unwrap_or_default().to_owned()
}

fn rfc3339(at: DateTime<Utc>) -> String {
    at.to_rfc3339_opts(SecondsFormat::AutoSi, true)
}

/// What a message's `{key}` says of a record: a built-in member or a field,
/// as text; `None` for an absent value or a key that is neither.
fn item_value(decl: &ResourceDecl, item: &ResourceItem, key: &str) -> Option<String> {
    match key {
        "id" => Some(item.id.clone()),
        "title" => Some(item.title.clone()),
        "url" => item.url.clone(),
        "updated_at" => item.updated_at.map(rfc3339),
        _ => field_text(decl.field(key)?, item.fields.get(key)?),
    }
}

/// A field's value as text: a number in its shortest form, a bool as `true`
/// or `false`, a datetime as RFC 3339 in UTC, an enum as its label, tags
/// joined with `, `, any other as its text.
fn field_text(field: &FieldDecl, value: &Value) -> Option<String> {
    match field.ty {
        FieldType::Number => value.as_number().map(number_text),
        FieldType::Bool => value.as_bool().map(|b| b.to_string()),
        FieldType::Datetime => value
            .as_str()
            .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
            .map(|d| rfc3339(d.with_timezone(&Utc))),
        FieldType::Enum => value.as_str().map(|v| {
            field
                .values
                .iter()
                .find(|e| e.value == v)
                .map_or(v, |e| e.label.as_str())
                .to_owned()
        }),
        FieldType::Tags => value.as_array().map(|tags| {
            tags.iter()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join(", ")
        }),
        _ => value.as_str().map(str::to_owned),
    }
}

fn number_text(n: &Number) -> String {
    if let Some(i) = n.as_i64() {
        i.to_string()
    } else if let Some(u) = n.as_u64() {
        u.to_string()
    } else {
        n.as_f64().map_or_else(String::new, |f| f.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn source() -> WatchedFilter {
        let decl: ResourceDecl = serde_json::from_value(
            json!({"kind": "issue", "label": "Issues", "interval_secs": 60}),
        )
        .unwrap();
        WatchedFilter {
            watched: Watched {
                plugin_id: "p".into(),
                decl,
                interval_secs: 60,
                usable: true,
                enabled: true,
                last_ok_at: None,
                listing: false,
            },
            filter: None,
        }
    }

    fn record(id: &str) -> ResourceItem {
        ResourceItem {
            id: id.into(),
            title: id.into(),
            url: None,
            updated_at: None,
            version: None,
            fields: json!({}),
            synced_at: Utc::now(),
        }
    }

    #[test]
    fn a_record_read_twice_counts_once_and_the_cap_counts_distinct_records() {
        let source = source();
        let mut matches = Matches::default();
        let first: Vec<ResourceItem> = (0..MAX_EACH_ALERTS)
            .map(|n| record(&format!("r{n}")))
            .collect();
        matches.take(&source, first);
        assert_eq!(matches.found.len(), MAX_EACH_ALERTS);
        assert!(!matches.capped);

        // A sync between two pages moved records later: they come again.
        matches.take(&source, vec![record("r0"), record("r1"), record("r499")]);
        assert_eq!(matches.found.len(), MAX_EACH_ALERTS);
        assert!(!matches.capped);

        // A record not read yet is past the cap.
        matches.take(&source, vec![record("r0"), record("extra")]);
        assert_eq!(matches.found.len(), MAX_EACH_ALERTS);
        assert!(matches.capped);
    }
}
