//! A person's monitors, each monitor's state and the alerts (migration
//! `0014`). A person's monitor and an alert are each kept whole as one JSON
//! record, beside the columns the queries read, each written from the
//! record at every save.
//!
//! What a row can hold is bounded, and the store refuses a member over its
//! bound ([`StoreError::MonitorOverBound`]) before it writes anything,
//! never cutting one. A row that cannot be read (edited by hand, or written
//! by a later build) is never a panic and never quoted: a listing leaves it
//! out and warns about it by its id, a single-row read answers a fixed
//! [`StoreError::Corrupt`]. The text of a parse failure can quote the value
//! it met (a label, a title, a message, a filter's value), so it is never
//! kept.

use std::collections::{BTreeSet, HashSet};
use std::fmt;
use std::sync::{Arc, Mutex, PoisonError};

use chrono::{DateTime, Duration, Utc};
use smithagents_core::ids::AlertId;
use smithagents_core::monitor::{Alert, AlertState, MonitorState, NewMonitor};
use sqlx::sqlite::SqliteRow;
use sqlx::{QueryBuilder, Row, Sqlite};

use super::{enum_from_str, enum_to_str, parse_ts, ts, Store, StoreError};

/// The most a monitor's `spec_json` may hold, in bytes.
const MAX_SPEC_BYTES: usize = 16 * 1024;
/// The most an alert's message may hold, in bytes.
const MAX_MESSAGE_BYTES: usize = 1024;
/// The most characters a record's title may hold.
const MAX_TITLE_CHARS: usize = 512;
/// The most notes a monitor's row may hold.
const MAX_NOTES: usize = 8;
/// The most characters one note may hold.
const MAX_NOTE_CHARS: usize = 512;
/// The most alerts one listing gives.
const MAX_LIMIT: u32 = 500;
/// How long a recovered alert, and a monitor no loaded manifest declares,
/// are kept.
const KEPT_DAYS: i64 = 30;
/// The most recovered alerts the purge keeps for one monitor, the newest.
const KEPT_RECOVERED: i64 = 5_000;
/// How many unreadable rows are remembered as warned about; past that, one
/// not held is warned about at each read, so none goes unreported.
const MAX_WARNED_ROWS: usize = 1000;

/// The fixed text of a single-row read that cannot be parsed.
const UNREADABLE: &str = "a stored monitor or alert cannot be read";

/// A `SELECT` of the columns [`row_of`] reads from `monitor_state`, then
/// `$tail`: a literal, since the database takes no built statement.
macro_rules! select_row {
    ($tail:literal) => {
        concat!(
            "SELECT monitor_id, enabled, enabled_at, muted, muted_until, state, state_since, \
             stale, notes_json, evaluated_at, seen_at FROM monitor_state ",
            $tail
        )
    };
}

/// A `SELECT` of the columns [`stored_alert_of`] reads from `alerts`, then
/// `$tail`.
macro_rules! select_alert {
    ($tail:literal) => {
        concat!(
            "SELECT id, record_key, phase, since, alert_json FROM alerts ",
            $tail
        )
    };
}

fn unreadable() -> StoreError {
    StoreError::Corrupt(UNREADABLE.into())
}

/// The ids of the rows that could not be read and were warned about,
/// shared by a store's clones, so each is warned about once while the store
/// is open rather than at every evaluation.
#[derive(Clone, Default)]
pub(super) struct UnreadableRows(Arc<Mutex<BTreeSet<String>>>);

impl UnreadableRows {
    /// Whether to warn about `key` now: at its first unreadable read, and at
    /// every one while the set is full and does not hold it.
    fn first_sight(&self, key: &str) -> bool {
        let mut seen = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if seen.contains(key) {
            return false;
        }
        if seen.len() < MAX_WARNED_ROWS {
            seen.insert(key.to_owned());
        }
        true
    }
}

/// A person's monitor as the store keeps it.
#[derive(Clone, PartialEq)]
pub struct StoredMonitor {
    pub id: String,
    pub spec: NewMonitor,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// The id and the times, never the spec: it holds a label, a filter's values
/// and a message.
impl fmt::Debug for StoredMonitor {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("StoredMonitor")
            .field("id", &self.id)
            .field("created_at", &self.created_at)
            .field("updated_at", &self.updated_at)
            .finish_non_exhaustive()
    }
}

/// What the daemon keeps of one monitor, a plugin's or a person's.
#[derive(Clone, PartialEq)]
pub struct MonitorRow {
    pub id: String,
    pub enabled: bool,
    pub enabled_at: Option<DateTime<Utc>>,
    pub muted: bool,
    pub muted_until: Option<DateTime<Utc>>,
    pub state: MonitorState,
    pub state_since: Option<DateTime<Utc>>,
    pub stale: bool,
    pub notes: Vec<String>,
    pub evaluated_at: Option<DateTime<Utc>>,
    pub seen_at: DateTime<Utc>,
}

/// The id, the flags and the count of notes, never a note.
impl fmt::Debug for MonitorRow {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MonitorRow")
            .field("id", &self.id)
            .field("enabled", &self.enabled)
            .field("state", &self.state)
            .field("notes", &self.notes.len())
            .finish_non_exhaustive()
    }
}

/// Where an alert is in its life.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    /// The condition holds but has not held for the monitor's `for` yet.
    Pending,
    Open,
    Recovered,
}

impl Phase {
    fn as_str(self) -> &'static str {
        match self {
            Phase::Pending => "pending",
            Phase::Open => "open",
            Phase::Recovered => "recovered",
        }
    }

    fn parse(s: &str) -> Option<Phase> {
        match s {
            "pending" => Some(Phase::Pending),
            "open" => Some(Phase::Open),
            "recovered" => Some(Phase::Recovered),
            _ => None,
        }
    }
}

/// An alert and what the store keeps beside it. A `Recovered` alert has its
/// `recovered_at` set: the purge ages it by that.
#[derive(Clone, PartialEq)]
pub struct StoredAlert {
    pub alert: Alert,
    /// The record's address, or `""` for a count monitor.
    pub key: String,
    pub phase: Phase,
    /// When the condition was first seen.
    pub since: DateTime<Utc>,
}

/// The alert (which prints its id and kind) and the phase, never the key:
/// it holds a record's id.
impl fmt::Debug for StoredAlert {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("StoredAlert")
            .field("alert", &self.alert)
            .field("phase", &self.phase)
            .finish_non_exhaustive()
    }
}

/// What [`Store::list_alerts`] reads.
#[derive(Debug, Clone, Copy)]
pub struct AlertsQuery<'a> {
    /// `None` is both states.
    pub state: Option<AlertState>,
    pub monitor: Option<&'a str>,
    /// Only the alerts of these monitors. An empty list lists nothing; `None`
    /// is no filter.
    pub monitors: Option<&'a [String]>,
    /// The alerts listed are older than this one.
    pub before: Option<AlertId>,
    /// 1 to 500.
    pub limit: u32,
}

/// What [`Store::purge_monitors`] removed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Purged {
    pub alerts: u64,
    pub monitors: u64,
}

impl Store {
    /// Stores a person's monitor.
    ///
    /// # Errors
    ///
    /// [`StoreError::Sqlx`] on a database failure (a monitor with this id is
    /// stored already, for one), [`StoreError::MonitorOverBound`], naming the
    /// member, for a value over its bound.
    pub async fn insert_user_monitor(&self, m: &StoredMonitor) -> Result<(), StoreError> {
        let spec_json = spec_json(&m.spec)?;
        sqlx::query(
            "INSERT INTO monitors (id, spec_json, created_at, updated_at) VALUES (?, ?, ?, ?)",
        )
        .bind(&m.id)
        .bind(spec_json)
        .bind(ts(m.created_at))
        .bind(ts(m.updated_at))
        .execute(self.state.writer())
        .await?;
        Ok(())
    }

    /// Replaces a person's monitor's spec and `updated_at`; `false` when no
    /// such monitor.
    ///
    /// # Errors
    ///
    /// [`StoreError::Sqlx`] on a database failure, [`StoreError::MonitorOverBound`],
    /// naming the member, for a value over its bound.
    pub async fn update_user_monitor(&self, m: &StoredMonitor) -> Result<bool, StoreError> {
        let spec_json = spec_json(&m.spec)?;
        let done = sqlx::query("UPDATE monitors SET spec_json = ?, updated_at = ? WHERE id = ?")
            .bind(spec_json)
            .bind(ts(m.updated_at))
            .bind(&m.id)
            .execute(self.state.writer())
            .await?;
        Ok(done.rows_affected() > 0)
    }

    /// The person's monitor stored as `id`.
    ///
    /// # Errors
    ///
    /// [`StoreError::Sqlx`] on a database failure, [`StoreError::Corrupt`]
    /// for a row it cannot read.
    pub async fn user_monitor(&self, id: &str) -> Result<Option<StoredMonitor>, StoreError> {
        let row =
            sqlx::query("SELECT id, spec_json, created_at, updated_at FROM monitors WHERE id = ?")
                .bind(id)
                .fetch_optional(self.state.reader())
                .await?;
        row.map(|r| monitor_of(&r).ok_or_else(unreadable))
            .transpose()
    }

    /// Every person's monitor, by `created_at`, then id. One whose row cannot
    /// be read is left out and warned about by its id.
    ///
    /// # Errors
    ///
    /// [`StoreError::Sqlx`] on a database failure.
    pub async fn user_monitors(&self) -> Result<Vec<StoredMonitor>, StoreError> {
        let rows = sqlx::query(
            "SELECT id, spec_json, created_at, updated_at FROM monitors ORDER BY created_at, id",
        )
        .fetch_all(self.state.reader())
        .await?;
        Ok(self.readable(&rows, "monitor", monitor_of))
    }

    /// Removes the monitor, its state row and its alerts in one transaction.
    /// `false` when there is no such monitor (nothing is then removed).
    ///
    /// # Errors
    ///
    /// [`StoreError::Sqlx`] on a database failure.
    pub async fn delete_user_monitor(&self, id: &str) -> Result<bool, StoreError> {
        let mut tx = self.state.begin_write().await?;
        let done = sqlx::query("DELETE FROM monitors WHERE id = ?")
            .bind(id)
            .execute(&mut *tx)
            .await?;
        if done.rows_affected() == 0 {
            return Ok(false);
        }
        sqlx::query("DELETE FROM monitor_state WHERE monitor_id = ?")
            .bind(id)
            .execute(&mut *tx)
            .await?;
        sqlx::query("DELETE FROM alerts WHERE monitor_id = ?")
            .bind(id)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(true)
    }

    /// What the daemon keeps of the monitor `id`.
    ///
    /// # Errors
    ///
    /// [`StoreError::Sqlx`] on a database failure, [`StoreError::Corrupt`]
    /// for a row it cannot read.
    pub async fn monitor_row(&self, id: &str) -> Result<Option<MonitorRow>, StoreError> {
        let row = sqlx::query(select_row!("WHERE monitor_id = ?"))
            .bind(id)
            .fetch_optional(self.state.reader())
            .await?;
        row.map(|r| row_of(&r).ok_or_else(unreadable)).transpose()
    }

    /// Every monitor's row, by id. One that cannot be read is left out and
    /// warned about by its id.
    ///
    /// # Errors
    ///
    /// [`StoreError::Sqlx`] on a database failure.
    pub async fn monitor_rows(&self) -> Result<Vec<MonitorRow>, StoreError> {
        let rows = sqlx::query(select_row!("ORDER BY monitor_id"))
            .fetch_all(self.state.reader())
            .await?;
        Ok(self.readable(&rows, "monitor", row_of))
    }

    /// An upsert of every column, `seen_at` included: the service sets
    /// `row.seen_at = now` on every save (the store has no clock).
    ///
    /// # Errors
    ///
    /// [`StoreError::Sqlx`] on a database failure, [`StoreError::MonitorOverBound`],
    /// naming the member, for a value over its bound.
    pub async fn save_monitor_row(&self, row: &MonitorRow) -> Result<(), StoreError> {
        if notes_over_bound(&row.notes) {
            return Err(StoreError::MonitorOverBound("notes"));
        }
        let notes_json = serde_json::to_string(&row.notes).map_err(|_| unreadable())?;
        sqlx::query(
            "INSERT INTO monitor_state (monitor_id, enabled, enabled_at, muted, muted_until, \
             state, state_since, stale, notes_json, evaluated_at, seen_at) \
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?) \
             ON CONFLICT(monitor_id) DO UPDATE SET enabled = excluded.enabled, \
             enabled_at = excluded.enabled_at, muted = excluded.muted, \
             muted_until = excluded.muted_until, state = excluded.state, \
             state_since = excluded.state_since, stale = excluded.stale, \
             notes_json = excluded.notes_json, evaluated_at = excluded.evaluated_at, \
             seen_at = excluded.seen_at",
        )
        .bind(&row.id)
        .bind(row.enabled)
        .bind(row.enabled_at.map(ts))
        .bind(row.muted)
        .bind(row.muted_until.map(ts))
        .bind(enum_to_str(&row.state)?)
        .bind(row.state_since.map(ts))
        .bind(row.stale)
        .bind(notes_json)
        .bind(row.evaluated_at.map(ts))
        .bind(ts(row.seen_at))
        .execute(self.state.writer())
        .await?;
        Ok(())
    }

    /// An upsert by `alert.id`. A second live alert (pending or open) for a
    /// monitor and key is refused by the store's unique index: the error is
    /// the database's.
    ///
    /// # Errors
    ///
    /// [`StoreError::Sqlx`] on a database failure (a second live alert for
    /// the monitor and key, for one), [`StoreError::MonitorOverBound`],
    /// naming the member, for a value over its bound,
    /// [`StoreError::AlertInconsistent`] when a `Recovered` alert is not in
    /// state `Recovered` with a `recovered_at`, or a pending or open one is
    /// not in state `Open` without one.
    pub async fn save_alert(&self, a: &StoredAlert) -> Result<(), StoreError> {
        if let Some(member) = alert_over_bound(&a.alert) {
            return Err(StoreError::MonitorOverBound(member));
        }
        if !consistent(a) {
            return Err(StoreError::AlertInconsistent);
        }
        let alert_json = serde_json::to_string(&a.alert).map_err(|_| unreadable())?;
        // A pending alert has not been opened: it has no `opened_at` column.
        let opened_at = (a.phase != Phase::Pending).then_some(a.alert.opened_at);
        sqlx::query(
            "INSERT INTO alerts (id, monitor_id, record_key, phase, level, since, opened_at, \
             recovered_at, muted, muted_until, notified_at, alert_json) \
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?) \
             ON CONFLICT(id) DO UPDATE SET monitor_id = excluded.monitor_id, \
             record_key = excluded.record_key, phase = excluded.phase, \
             level = excluded.level, since = excluded.since, opened_at = excluded.opened_at, \
             recovered_at = excluded.recovered_at, muted = excluded.muted, \
             muted_until = excluded.muted_until, notified_at = excluded.notified_at, \
             alert_json = excluded.alert_json",
        )
        .bind(a.alert.id.to_string())
        .bind(&a.alert.monitor_id)
        .bind(&a.key)
        .bind(a.phase.as_str())
        .bind(enum_to_str(&a.alert.level)?)
        .bind(ts(a.since))
        .bind(opened_at.map(ts))
        .bind(a.alert.recovered_at.map(ts))
        .bind(a.alert.muted)
        .bind(a.alert.muted_until.map(ts))
        .bind(a.alert.notified_at.map(ts))
        .bind(alert_json)
        .execute(self.state.writer())
        .await?;
        Ok(())
    }

    /// The alert stored as `id`, pending, open or recovered.
    ///
    /// # Errors
    ///
    /// [`StoreError::Sqlx`] on a database failure, [`StoreError::Corrupt`]
    /// for a row it cannot read.
    pub async fn alert(&self, id: AlertId) -> Result<Option<StoredAlert>, StoreError> {
        let row = sqlx::query(select_alert!("WHERE id = ?"))
            .bind(id.to_string())
            .fetch_optional(self.state.reader())
            .await?;
        row.map(|r| stored_alert_of(&r).ok_or_else(unreadable))
            .transpose()
    }

    /// The pending and open alerts of `monitor_id`, oldest condition first.
    /// One whose row cannot be read is left out and warned about by its id.
    ///
    /// # Errors
    ///
    /// [`StoreError::Sqlx`] on a database failure.
    pub async fn live_alerts(&self, monitor_id: &str) -> Result<Vec<StoredAlert>, StoreError> {
        let rows = sqlx::query(select_alert!(
            "WHERE monitor_id = ? AND phase IN ('pending', 'open') ORDER BY since, id"
        ))
        .bind(monitor_id)
        .fetch_all(self.state.reader())
        .await?;
        Ok(self.readable(&rows, "alert", stored_alert_of))
    }

    /// Open alerts only, over every monitor, for the engine's renotify. One
    /// whose row cannot be read is left out and warned about by its id.
    ///
    /// # Errors
    ///
    /// [`StoreError::Sqlx`] on a database failure.
    pub async fn open_alerts(&self) -> Result<Vec<StoredAlert>, StoreError> {
        let rows = sqlx::query(select_alert!("WHERE phase = 'open' ORDER BY opened_at, id"))
            .fetch_all(self.state.reader())
            .await?;
        Ok(self.readable(&rows, "alert", stored_alert_of))
    }

    /// Newest first by (`opened_at`, id); pending alerts are never listed.
    /// `limit` is clamped to 1 to 500. `before` names an alert: an id that
    /// names none (or a pending one) lists nothing. An alert whose row cannot
    /// be read is left out and warned about by its id, and the listing reads
    /// on past it, in the same order, until the page holds `limit` alerts or
    /// no rows are left, so a page is short only at the end. (A row whose
    /// place, its `opened_at`, cannot be read ends the page, as the listing
    /// cannot step past it.)
    ///
    /// # Errors
    ///
    /// [`StoreError::Sqlx`] on a database failure.
    pub async fn list_alerts(&self, q: &AlertsQuery<'_>) -> Result<Vec<Alert>, StoreError> {
        let limit = q.limit.clamp(1, MAX_LIMIT) as usize;
        let mut after = match q.before {
            None => None,
            Some(id) => match self.alert_place(id).await? {
                Some(place) => Some(place),
                None => return Ok(Vec::new()),
            },
        };
        let mut kept = Vec::new();
        loop {
            let wanted = limit - kept.len();
            let rows = alerts_page(q, after.as_ref(), wanted)
                .build()
                .persistent(false)
                .fetch_all(self.state.reader())
                .await?;
            for row in &rows {
                let (Ok(opened_at), Ok(id)) = (
                    row.try_get::<String, _>("opened_at"),
                    row.try_get::<String, _>("id"),
                ) else {
                    self.warn_unreadable("alert", &id_of(row));
                    return Ok(kept);
                };
                after = Some((opened_at, id));
                kept.extend(self.readable(std::slice::from_ref(row), "alert", alert_of));
            }
            if rows.len() < wanted || kept.len() >= limit {
                return Ok(kept);
            }
        }
    }

    /// Where the opened alert `id` stands in a listing: its `opened_at` and
    /// id; `None` when there is no such alert or it was never opened.
    async fn alert_place(&self, id: AlertId) -> Result<Option<(String, String)>, StoreError> {
        let row =
            sqlx::query("SELECT opened_at, id FROM alerts WHERE id = ? AND opened_at IS NOT NULL")
                .bind(id.to_string())
                .fetch_optional(self.state.reader())
                .await?;
        Ok(row.and_then(|r| Some((r.try_get("opened_at").ok()?, r.try_get("id").ok()?))))
    }

    /// Removes the alert stored as `id`, if any.
    ///
    /// # Errors
    ///
    /// [`StoreError::Sqlx`] on a database failure.
    pub async fn delete_alert(&self, id: AlertId) -> Result<(), StoreError> {
        sqlx::query("DELETE FROM alerts WHERE id = ?")
            .bind(id.to_string())
            .execute(self.state.writer())
            .await?;
        Ok(())
    }

    /// Recovers every live alert of `monitor_id` at `at` (a pending one is
    /// deleted); the recovered ones are returned. A live alert whose row
    /// cannot be read is recovered by its columns, so it no longer holds its
    /// record's place, and is not returned.
    ///
    /// # Errors
    ///
    /// [`StoreError::Sqlx`] on a database failure.
    pub async fn recover_live_alerts(
        &self,
        monitor_id: &str,
        at: DateTime<Utc>,
    ) -> Result<Vec<Alert>, StoreError> {
        let mut tx = self.state.begin_write().await?;
        let rows = sqlx::query(select_alert!(
            "WHERE monitor_id = ? AND phase IN ('pending', 'open') ORDER BY since, id"
        ))
        .bind(monitor_id)
        .fetch_all(&mut *tx)
        .await?;
        let mut recovered = Vec::new();
        for row in &rows {
            let id = row.try_get::<String, _>("id").unwrap_or_default();
            match stored_alert_of(row) {
                Some(a) if a.phase == Phase::Pending => {
                    sqlx::query("DELETE FROM alerts WHERE id = ?")
                        .bind(&id)
                        .execute(&mut *tx)
                        .await?;
                }
                Some(a) => {
                    let mut alert = a.alert;
                    alert.state = AlertState::Recovered;
                    alert.recovered_at = Some(at);
                    let json = serde_json::to_string(&alert).map_err(|_| unreadable())?;
                    sqlx::query(
                        "UPDATE alerts SET phase = 'recovered', recovered_at = ?, \
                         alert_json = ? WHERE id = ?",
                    )
                    .bind(ts(at))
                    .bind(json)
                    .bind(&id)
                    .execute(&mut *tx)
                    .await?;
                    recovered.push(alert);
                }
                None => {
                    self.warn_unreadable("alert", &id);
                    sqlx::query(
                        "UPDATE alerts SET phase = 'recovered', recovered_at = ? WHERE id = ?",
                    )
                    .bind(ts(at))
                    .bind(&id)
                    .execute(&mut *tx)
                    .await?;
                }
            }
        }
        tx.commit().await?;
        Ok(recovered)
    }

    /// In one transaction: first sets `seen_at = now` on the state row of
    /// every id in `known` that has one; then removes recovered alerts
    /// recovered before `now - 30 days`, then all but the newest 5,000
    /// recovered alerts of each monitor, and the state rows and alerts of
    /// monitors not in `known` whose `seen_at` is before `now - 30 days`.
    ///
    /// # Errors
    ///
    /// [`StoreError::Sqlx`] on a database failure.
    pub async fn purge_monitors(
        &self,
        now: DateTime<Utc>,
        known: &[String],
    ) -> Result<Purged, StoreError> {
        let cutoff = ts(now - Duration::days(KEPT_DAYS));
        let mut tx = self.state.begin_write().await?;
        for id in known {
            sqlx::query("UPDATE monitor_state SET seen_at = ? WHERE monitor_id = ?")
                .bind(ts(now))
                .bind(id)
                .execute(&mut *tx)
                .await?;
        }
        let mut purged = Purged {
            alerts: 0,
            monitors: 0,
        };
        purged.alerts +=
            sqlx::query("DELETE FROM alerts WHERE phase = 'recovered' AND recovered_at < ?")
                .bind(&cutoff)
                .execute(&mut *tx)
                .await?
                .rows_affected();
        purged.alerts += trim_recovered(&mut tx).await?;
        let stale = sqlx::query_scalar::<_, String>(
            "SELECT monitor_id FROM monitor_state WHERE seen_at < ?",
        )
        .bind(&cutoff)
        .fetch_all(&mut *tx)
        .await?;
        let known: HashSet<&str> = known.iter().map(String::as_str).collect();
        for id in stale.iter().filter(|id| !known.contains(id.as_str())) {
            purged.alerts += sqlx::query("DELETE FROM alerts WHERE monitor_id = ?")
                .bind(id)
                .execute(&mut *tx)
                .await?
                .rows_affected();
            purged.monitors += sqlx::query("DELETE FROM monitor_state WHERE monitor_id = ?")
                .bind(id)
                .execute(&mut *tx)
                .await?
                .rows_affected();
        }
        tx.commit().await?;
        Ok(purged)
    }

    /// What `read` makes of each row; a row it cannot read is left out and
    /// warned about by its id (`kind` names what the row is, for the warning).
    fn readable<T>(
        &self,
        rows: &[SqliteRow],
        kind: &str,
        read: impl Fn(&SqliteRow) -> Option<T>,
    ) -> Vec<T> {
        rows.iter()
            .filter_map(|row| {
                let item = read(row);
                if item.is_none() {
                    self.warn_unreadable(kind, &id_of(row));
                }
                item
            })
            .collect()
    }

    /// Warns that the row `id` cannot be read and is left out, naming it by
    /// its id only, once while the store is open.
    fn warn_unreadable(&self, kind: &str, id: &str) {
        if !self
            .unreadable_monitors
            .first_sight(&format!("{kind}:{id}"))
        {
            return;
        }
        if kind == "alert" {
            tracing::warn!(alert = %id, "a stored row cannot be read");
        } else {
            tracing::warn!(monitor = %id, "a stored row cannot be read");
        }
    }
}

/// Whether the alert's phase, state and recovery time agree: a recovered
/// alert is `Recovered` and has its `recovered_at`; a pending or open one is
/// `Open` and has none.
fn consistent(a: &StoredAlert) -> bool {
    match a.phase {
        Phase::Recovered => {
            a.alert.state == AlertState::Recovered && a.alert.recovered_at.is_some()
        }
        Phase::Pending | Phase::Open => {
            a.alert.state == AlertState::Open && a.alert.recovered_at.is_none()
        }
    }
}

/// Deletes, for each monitor with more than [`KEPT_RECOVERED`] recovered
/// alerts, all but its newest [`KEPT_RECOVERED`] (by `since`, then id);
/// answers how many went. The `alerts_monitor` index serves each read.
async fn trim_recovered(tx: &mut sqlx::SqliteConnection) -> Result<u64, StoreError> {
    let over = sqlx::query_scalar::<_, String>(
        "SELECT monitor_id FROM alerts WHERE phase = 'recovered' \
         GROUP BY monitor_id HAVING count(*) > ?",
    )
    .bind(KEPT_RECOVERED)
    .fetch_all(&mut *tx)
    .await?;
    let mut removed = 0;
    for monitor in over {
        // The oldest row that stays: the 5,000th from the newest.
        let edge = sqlx::query_as::<_, (String, String)>(
            "SELECT since, id FROM alerts WHERE monitor_id = ? AND phase = 'recovered' \
             ORDER BY since DESC, id DESC LIMIT 1 OFFSET ?",
        )
        .bind(&monitor)
        .bind(KEPT_RECOVERED - 1)
        .fetch_optional(&mut *tx)
        .await?;
        let Some((since, id)) = edge else { continue };
        removed += sqlx::query(
            "DELETE FROM alerts WHERE monitor_id = ? AND phase = 'recovered' \
             AND (since, id) < (?, ?)",
        )
        .bind(&monitor)
        .bind(since)
        .bind(id)
        .execute(&mut *tx)
        .await?
        .rows_affected();
    }
    Ok(removed)
}

/// At most `n` rows of the listing `q` asks for, newest first, after the
/// row standing at `after`.
fn alerts_page(
    q: &AlertsQuery<'_>,
    after: Option<&(String, String)>,
    n: usize,
) -> QueryBuilder<Sqlite> {
    let mut sql =
        QueryBuilder::<Sqlite>::new("SELECT id, opened_at, alert_json FROM alerts WHERE ");
    match q.state {
        Some(AlertState::Open) => sql.push("phase = 'open'"),
        Some(AlertState::Recovered) => sql.push("phase = 'recovered'"),
        None => sql.push("phase IN ('open', 'recovered')"),
    };
    if let Some(monitor) = q.monitor {
        sql.push(" AND monitor_id = ").push_bind(monitor);
    }
    if let Some(ids) = q.monitors {
        if ids.is_empty() {
            // No monitor is shown: nothing is listed, never "no filter".
            sql.push(" AND 0");
        } else {
            sql.push(" AND monitor_id IN (");
            let mut separated = sql.separated(", ");
            for id in ids {
                separated.push_bind(id.clone());
            }
            sql.push(")");
        }
    }
    if let Some((opened_at, id)) = after {
        sql.push(" AND (opened_at, id) < (")
            .push_bind(opened_at.clone())
            .push(", ")
            .push_bind(id.clone())
            .push(")");
    }
    sql.push(" ORDER BY opened_at DESC, id DESC LIMIT ")
        .push_bind(i64::try_from(n).unwrap_or(i64::MAX));
    sql
}

/// The row's own id (its `id` or `monitor_id` column), empty when that
/// cannot be read either.
fn id_of(row: &SqliteRow) -> String {
    row.try_get::<String, _>("id")
        .or_else(|_| row.try_get::<String, _>("monitor_id"))
        .unwrap_or_default()
}

/// The spec as stored, or the bound it is over.
fn spec_json(spec: &NewMonitor) -> Result<String, StoreError> {
    let json = serde_json::to_string(spec).map_err(|_| unreadable())?;
    if json.len() > MAX_SPEC_BYTES {
        return Err(StoreError::MonitorOverBound("spec"));
    }
    Ok(json)
}

/// Whether `notes` has more than 8 entries, or an entry of more than 512
/// characters.
fn notes_over_bound(notes: &[String]) -> bool {
    notes.len() > MAX_NOTES || notes.iter().any(|n| longer(n, MAX_NOTE_CHARS))
}

/// The first member of `alert` over its bound, by name.
fn alert_over_bound(alert: &Alert) -> Option<&'static str> {
    if alert.message.len() > MAX_MESSAGE_BYTES {
        return Some("message");
    }
    match &alert.record {
        Some(record) if longer(&record.title, MAX_TITLE_CHARS) => Some("title"),
        _ => None,
    }
}

/// Whether `text` has more than `max` characters, read no further than the
/// one past them.
fn longer(text: &str, max: usize) -> bool {
    text.chars().nth(max).is_some()
}

/// A time column, or `None` when it cannot be read.
fn time_of(row: &SqliteRow, col: &str) -> Option<DateTime<Utc>> {
    parse_ts(&row.try_get::<String, _>(col).ok()?).ok()
}

/// A nullable time column: `None` when it cannot be read, `Some(None)` when
/// it is null.
fn opt_time_of(row: &SqliteRow, col: &str) -> Option<Option<DateTime<Utc>>> {
    match row.try_get::<Option<String>, _>(col).ok()? {
        None => Some(None),
        Some(text) => parse_ts(&text).ok().map(Some),
    }
}

fn monitor_of(row: &SqliteRow) -> Option<StoredMonitor> {
    let spec_json = row.try_get::<String, _>("spec_json").ok()?;
    Some(StoredMonitor {
        id: row.try_get("id").ok()?,
        spec: serde_json::from_str(&spec_json).ok()?,
        created_at: time_of(row, "created_at")?,
        updated_at: time_of(row, "updated_at")?,
    })
}

fn row_of(row: &SqliteRow) -> Option<MonitorRow> {
    let notes_json = row.try_get::<String, _>("notes_json").ok()?;
    let state = row.try_get::<String, _>("state").ok()?;
    Some(MonitorRow {
        id: row.try_get("monitor_id").ok()?,
        enabled: row.try_get("enabled").ok()?,
        enabled_at: opt_time_of(row, "enabled_at")?,
        muted: row.try_get("muted").ok()?,
        muted_until: opt_time_of(row, "muted_until")?,
        state: enum_from_str(&state).ok()?,
        state_since: opt_time_of(row, "state_since")?,
        stale: row.try_get("stale").ok()?,
        notes: serde_json::from_str(&notes_json).ok()?,
        evaluated_at: opt_time_of(row, "evaluated_at")?,
        seen_at: time_of(row, "seen_at")?,
    })
}

/// The alert a row's `alert_json` holds, when it is the alert of the row's
/// own id (never another's).
fn alert_of(row: &SqliteRow) -> Option<Alert> {
    let id = row.try_get::<String, _>("id").ok()?;
    let json = row.try_get::<String, _>("alert_json").ok()?;
    let alert = serde_json::from_str::<Alert>(&json).ok()?;
    (alert.id.to_string() == id).then_some(alert)
}

fn stored_alert_of(row: &SqliteRow) -> Option<StoredAlert> {
    let phase = row.try_get::<String, _>("phase").ok()?;
    Some(StoredAlert {
        alert: alert_of(row)?,
        key: row.try_get("record_key").ok()?,
        phase: Phase::parse(&phase)?,
        since: time_of(row, "since")?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_phase_reads_back_as_it_is_written() {
        for phase in [Phase::Pending, Phase::Open, Phase::Recovered] {
            assert_eq!(Phase::parse(phase.as_str()), Some(phase));
        }
        assert_eq!(Phase::parse("closed"), None);
    }

    #[test]
    fn the_first_sight_of_a_row_is_warned_about_once() {
        let rows = UnreadableRows::default();
        assert!(rows.first_sight("alert:a"));
        assert!(!rows.first_sight("alert:a"));
        assert!(rows.first_sight("monitor:a"));
    }
}
