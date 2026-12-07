//! The runs of plugin actions. Each run is kept whole as one JSON record
//! (what the API shows, the inputs and what is sent), beside the columns
//! the queries read, each written from the record at every save: `open`
//! from [`ActionRun::is_open`], the one definition of an open run.
//!
//! What is stored about a run is bounded. The manager bounds and cleans
//! each text before it makes a run; the store does not trust that it did,
//! and refuses a record with a member over its bound ([`over_bound`]). It
//! never cuts one: a stored plan is exactly what was shown and what will be
//! sent, so that its digest computed again is the same while a run is open;
//! once it has ended, the bodies it would have sent are dropped
//! (`as_kept`).

use std::borrow::Cow;
use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use smithagents_core::action::{
    command_line_bytes, ActionRun, PlannedRequest, RunFilter, RunPlan, RunState, MAX_COMMAND_ARGS,
    MAX_COMMAND_CWD_BYTES, MAX_COMMAND_LINE_BYTES, MAX_CREDENTIAL_HEADER_BYTES, MAX_HISTORY,
    MAX_INPUTS_BYTES, MAX_LINE_CHARS, MAX_MESSAGE_BYTES, MAX_SHOWN_ARG_CHARS, MAX_SHOWN_BODY_BYTES,
    MAX_SHOWN_CWD_CHARS, MAX_TARGET_ID_BYTES,
};
use smithagents_core::ids::ActionRunId;
use smithagents_plugin_protocol::{
    ActionPlan, MAX_PLAN_DETAILS, MAX_PLAN_HEADERS, MAX_PLAN_HEADER_BYTES, MAX_PLAN_REQUESTS,
    MAX_PLAN_URL_BYTES,
};
use sqlx::pool::PoolConnection;
use sqlx::sqlite::SqliteRow;
use sqlx::{QueryBuilder, Row, Sqlite, SqliteConnection};

use super::{corrupt, ts, Store, StoreError};

/// A listing's runs when its query names no limit.
const DEFAULT_LIMIT: u32 = 50;
/// The most runs one listing gives.
const MAX_LIMIT: u32 = 200;
/// The most rows one listing reads: five of its largest pages. A listing
/// steps over the rows it cannot read to fill its page, and stops here
/// with what it kept, so that a store holding nothing else readable (as
/// after a later build wrote every newer run) answers at once rather than
/// read every row it has. A page is short at the end of the runs, or once
/// this many rows were read to fill it (kept and skipped together), so a
/// client pages on with `before` the last run returned until a page comes
/// back empty. A page is empty while runs remain only past this many
/// unreadable rows in a row.
const MAX_ROWS_READ: usize = 5 * MAX_LIMIT as usize;

/// How many runs with a record that cannot be read are remembered as
/// warned about: the rows four listings can read.
const MAX_WARNED_RUNS: usize = 4 * MAX_ROWS_READ;

/// The ids of the runs whose record could not be read and was warned
/// about, shared by a store's clones, so each is warned about once while
/// the store is open rather than at every listing. It holds at most
/// [`MAX_WARNED_RUNS`]: past that, a run it does not hold is warned about
/// at each read, so none goes unreported.
#[derive(Clone, Default)]
pub(super) struct UnreadableRuns(Arc<Mutex<BTreeSet<String>>>);

impl UnreadableRuns {
    /// Whether to warn about the run `id` now: at its first unreadable read,
    /// and at every one while the set is full and does not hold it.
    fn first_sight(&self, id: &str) -> bool {
        let mut seen = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if seen.contains(id) {
            return false;
        }
        if seen.len() < MAX_WARNED_RUNS {
            seen.insert(id.to_owned());
        }
        true
    }

    #[cfg(test)]
    fn contains(&self, id: &str) -> bool {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .contains(id)
    }
}

/// A run as the store keeps it: what the API shows (its `inputs` None), the
/// inputs, and what is sent.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RunRecord {
    pub run: ActionRun,
    /// The inputs as given, which are what is sent: a JSON object.
    pub inputs: serde_json::Value,
    /// Exactly what the run sends or runs; none when no plan was made.
    pub plan: Option<PlanToSend>,
}

impl RunRecord {
    /// The first member over the bound of what is stored about a run, by
    /// name, which [`Store::insert_action_runs`] and
    /// [`Store::save_action_run`] would refuse as [`StoreError::OverBound`];
    /// `None` when every member is within its bound.
    pub(crate) fn over_bound(&self) -> Option<&'static str> {
        over_bound(self)
    }
}

/// What a run sends or runs, exactly; the run's `plan` is what a person is
/// shown of it. Stored as `{"kind": "requests", ...}` or
/// `{"kind": "command", ...}`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum PlanToSend {
    /// The plugin's plan: the requests the daemon sends, in order. A request
    /// names its secret by key; the host adds the value only as it sends.
    Requests { plan: ActionPlan },
    /// The command line the daemon runs, without a shell: the command's
    /// name, each argument whole, and the directory it runs in.
    Command {
        program: String,
        args: Vec<String>,
        cwd: PathBuf,
    },
}

impl Store {
    /// All of them, or none: one transaction. Each is written as
    /// [`Self::save_action_run`] writes one.
    ///
    /// # Errors
    ///
    /// [`StoreError::OverBound`], naming the member, when a record is over
    /// a bound ([`over_bound`]); a database error, as for a run whose id is
    /// stored already. Either way none of them is stored.
    pub async fn insert_action_runs(&self, runs: &[RunRecord]) -> Result<(), StoreError> {
        let rows = runs
            .iter()
            .map(Columns::of)
            .collect::<Result<Vec<_>, _>>()?;
        let mut tx = self.state.begin_write().await?;
        for row in rows {
            sqlx::query(
                "INSERT INTO action_runs (id, batch_id, plugin_id, action, resource, target, \
                 state, awaits_decision, open, approved_at, proposed_at, updated_at, run_json) \
                 VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
            )
            .bind(row.id)
            .bind(row.batch_id)
            .bind(row.plugin_id)
            .bind(row.action)
            .bind(row.resource)
            .bind(row.target)
            .bind(row.state)
            .bind(row.awaits_decision)
            .bind(row.open)
            .bind(row.approved_at)
            .bind(row.proposed_at)
            .bind(row.updated_at)
            .bind(row.run_json)
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        Ok(())
    }

    /// Replaces the stored run of `run.run.id`; `Conflict` when there is
    /// none. A run that is no longer open is written with its send plan's
    /// request bodies dropped (`body: None`). The run's own `inputs` are
    /// never written (the record's hold them), so a run read back has none.
    ///
    /// # Errors
    ///
    /// [`StoreError::Conflict`] when no run has its id; as
    /// [`Self::insert_action_runs`] for a record over a bound, and the
    /// stored run is left as it was.
    pub async fn save_action_run(&self, run: &RunRecord) -> Result<(), StoreError> {
        let row = Columns::of(run)?;
        update(self.state.writer(), row).await
    }

    /// [`Self::save_action_run`], on the drive before it returns. The one
    /// writer connection commits it under `PRAGMA synchronous = FULL` and
    /// `PRAGMA fullfsync = ON`, so SQLite syncs the WAL at this commit (on
    /// macOS with `F_FULLFSYNC`, which also flushes the drive's cache); then
    /// both are set back to the store's own, `NORMAL` and `OFF`
    /// ([`DbPools::open`]). The WAL is appended to in order and a sync
    /// covers all of it, so every commit before this one is on the drive
    /// with it (a run's approval and its move to running); and a later
    /// checkpoint that copies it into the database file syncs that file
    /// fully too (`checkpoint_fullfsync`, set by [`DbPools::open`]). A
    /// writer that cannot be set back is closed rather than handed out
    /// again, so that no later write pays for a flush; the save stands. For
    /// the saves before a send or a command's start only: every other write
    /// keeps `NORMAL`.
    ///
    /// # Errors
    ///
    /// As [`Self::save_action_run`]; [`StoreError::Sqlx`] when the writer
    /// cannot be had or switched, and then nothing was saved.
    pub async fn save_action_run_flushed(&self, run: &RunRecord) -> Result<(), StoreError> {
        self.save_flushed_after(run, std::future::ready(())).await
    }

    /// [`Self::save_action_run_flushed`], awaiting `after_switch` once the
    /// writer is switched and before the save (a test stops there).
    async fn save_flushed_after(
        &self,
        run: &RunRecord,
        after_switch: impl std::future::Future<Output = ()>,
    ) -> Result<(), StoreError> {
        let row = Columns::of(run)?;
        let mut writer = Switched::new(self.state.writer().acquire().await?);
        let saved = match set_all(&mut writer, FLUSHED).await {
            Ok(()) => {
                after_switch.await;
                update(&mut **writer, row).await
            }
            Err(e) => Err(e.into()),
        };
        match set_all(&mut writer, NOT_FLUSHED).await {
            Ok(()) => writer.set_back(),
            Err(e) => {
                tracing::warn!("the state database's writer could not be set back after a flushed save, so it is closed: {e}");
            }
        }
        saved
    }

    /// Replaces the stored runs, all of them or none: one transaction, each
    /// written as [`Self::save_action_run`] writes one.
    ///
    /// # Errors
    ///
    /// As [`Self::save_action_run`]'s, for the first that fails; none of
    /// them is then saved.
    pub async fn save_action_runs(&self, runs: &[RunRecord]) -> Result<(), StoreError> {
        let rows = runs
            .iter()
            .map(Columns::of)
            .collect::<Result<Vec<_>, _>>()?;
        let mut tx = self.state.begin_write().await?;
        for row in rows {
            // On an error the transaction is rolled back as it drops.
            update(&mut *tx, row).await?;
        }
        tx.commit().await?;
        Ok(())
    }

    /// The run stored as `id`; `None` when there is none, or when its
    /// record cannot be read.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Sqlx`] on read failure.
    pub async fn action_run(&self, id: ActionRunId) -> Result<Option<RunRecord>, StoreError> {
        let row = sqlx::query("SELECT id, run_json FROM action_runs WHERE id = ?")
            .bind(id.to_string())
            .fetch_optional(self.state.reader())
            .await?;
        Ok(row
            .as_ref()
            .and_then(|r| record_of(r, &self.unreadable_runs)))
    }

    /// Newest proposal first, ties by id descending; `filter.limit`
    /// clamped to 1..=200, 50 when absent. `filter.before` names a run:
    /// `Ok(None)` when no run has that id.
    ///
    /// `approved: Some(false)` keeps the runs that may be approved
    /// ([`ActionRun::approvable`]), and `Some(true)` those with an approval
    /// recorded. A run whose record cannot be read is left out, and the
    /// listing reads on to fill its page, up to [`MAX_ROWS_READ`] rows; a
    /// row whose place (its id or its time) cannot be read is left out and
    /// ends the page there, since the listing cannot step past it.
    ///
    /// A page can be short while runs remain, so a client pages on with
    /// `before` the last run returned until a page comes back empty.
    pub async fn action_runs(
        &self,
        filter: &RunFilter,
    ) -> Result<Option<Vec<RunRecord>>, StoreError> {
        let mut after = match filter.before {
            None => None,
            Some(id) => {
                let row = sqlx::query("SELECT proposed_at, id FROM action_runs WHERE id = ?")
                    .bind(id.to_string())
                    .fetch_optional(self.state.reader())
                    .await?;
                let Some(row) = row else {
                    return Ok(None);
                };
                // A run whose place cannot be read has no runs listed after
                // it.
                let Some(place) = place_of(&row, &self.unreadable_runs) else {
                    return Ok(Some(Vec::new()));
                };
                Some(place)
            }
        };
        let limit = filter.limit.unwrap_or(DEFAULT_LIMIT).clamp(1, MAX_LIMIT) as usize;

        let mut kept = Vec::new();
        let mut read = 0;
        loop {
            let wanted = (limit - kept.len()).min(MAX_ROWS_READ - read);
            if wanted == 0 {
                break;
            }
            let rows = listing(filter, after.as_ref(), wanted)
                .build()
                .persistent(false)
                .fetch_all(self.state.reader())
                .await?;
            read += rows.len();
            for row in &rows {
                // On from the last row read, whether its record could be
                // read or not; a row whose place cannot be read ends the
                // page with what was kept.
                let Some(place) = place_of(row, &self.unreadable_runs) else {
                    return Ok(Some(kept));
                };
                after = Some(place);
                kept.extend(record_of(row, &self.unreadable_runs));
            }
            if rows.len() < wanted {
                break;
            }
        }
        Ok(Some(kept))
    }

    /// Every open run (`ActionRun::is_open`, through the `open` column),
    /// oldest first.
    ///
    /// Ties go by id. A run whose record cannot be read is left out, so
    /// that one such row never stops the daemon's start, and so is one
    /// whose record is not open, whatever its column says.
    pub async fn open_action_runs(&self) -> Result<Vec<RunRecord>, StoreError> {
        let rows = sqlx::query(
            "SELECT id, run_json FROM action_runs WHERE open = 1 ORDER BY proposed_at, id",
        )
        .fetch_all(self.state.reader())
        .await?;
        Ok(rows
            .iter()
            .filter_map(|r| record_of(r, &self.unreadable_runs))
            .filter(|r| r.run.is_open())
            .collect())
    }

    /// The ids of the open runs that await a decision and were proposed at
    /// `by` or earlier, oldest first: what the sweep reads, each run then
    /// read whole and judged one at a time. Only ids are read, never a
    /// record, so a minute's sweep parses no plan and no body. A row whose
    /// id cannot be read is left out.
    pub async fn action_runs_awaiting_since(
        &self,
        by: DateTime<Utc>,
    ) -> Result<Vec<ActionRunId>, StoreError> {
        let rows = sqlx::query(
            "SELECT id FROM action_runs WHERE open = 1 AND proposed_at <= ? \
             AND awaits_decision = 1 ORDER BY proposed_at, id",
        )
        .bind(ts(by))
        .fetch_all(self.state.reader())
        .await?;
        Ok(rows.iter().filter_map(id_of).collect())
    }

    /// The ids of the open runs that are in flight, oldest first: `running`,
    /// or `proposed` with an approval recorded (waiting for a place). What
    /// the sweep reads to find a run no task carries any more; only ids,
    /// never a record. A row whose id cannot be read is left out.
    pub async fn action_runs_in_flight(&self) -> Result<Vec<ActionRunId>, StoreError> {
        let rows = sqlx::query(
            "SELECT id FROM action_runs WHERE open = 1 AND (state = ? \
             OR (state = ? AND approved_at IS NOT NULL)) ORDER BY proposed_at, id",
        )
        .bind(RunState::Running.name())
        .bind(RunState::Proposed.name())
        .fetch_all(self.state.reader())
        .await?;
        Ok(rows.iter().filter_map(id_of).collect())
    }
}

/// The id a row holds, or `None` when it is not a run's id (edited by
/// hand).
fn id_of(row: &SqliteRow) -> Option<ActionRunId> {
    row.try_get::<String, _>("id").ok()?.parse().ok()
}

/// The statements a flushed save is committed under, and those that set the
/// writer back as `DbPools::open` made it. SQLite refuses to change the
/// safety level inside a transaction, so each runs on its own, around an
/// `UPDATE` that commits by itself.
const FLUSHED: [&str; 2] = ["PRAGMA synchronous = FULL", "PRAGMA fullfsync = ON"];
const NOT_FLUSHED: [&str; 2] = ["PRAGMA synchronous = NORMAL", "PRAGMA fullfsync = OFF"];

/// The state's writer while a flushed save may have it switched. Unless
/// [`Self::set_back`] ran, dropping it closes the connection, so the pool
/// never hands out a writer left flushing every commit (a save dropped
/// part way, or a switch back that failed).
struct Switched {
    conn: PoolConnection<Sqlite>,
    /// Set once the writer is as the store set it.
    back: bool,
}

impl Switched {
    fn new(conn: PoolConnection<Sqlite>) -> Self {
        Self { conn, back: false }
    }

    /// The writer is as the store set it: let it return to the pool when
    /// this is dropped.
    fn set_back(&mut self) {
        self.back = true;
    }
}

impl std::ops::Deref for Switched {
    type Target = PoolConnection<Sqlite>;

    fn deref(&self) -> &Self::Target {
        &self.conn
    }
}

impl std::ops::DerefMut for Switched {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.conn
    }
}

impl Drop for Switched {
    fn drop(&mut self) {
        if !self.back {
            self.conn.close_on_drop();
        }
    }
}

/// Runs each of `pragmas` on `conn`, in order. `&'static str`: sqlx's
/// `query` takes only text it knows to be safe.
async fn set_all(
    conn: &mut SqliteConnection,
    pragmas: [&'static str; 2],
) -> Result<(), sqlx::Error> {
    for pragma in pragmas {
        sqlx::query(pragma).execute(&mut *conn).await?;
    }
    Ok(())
}

/// Writes `row` over the stored run of its id; `Conflict` when there is
/// none.
async fn update<'e, E>(executor: E, row: Columns) -> Result<(), StoreError>
where
    E: sqlx::Executor<'e, Database = Sqlite>,
{
    let saved = sqlx::query(
        "UPDATE action_runs SET batch_id = ?, plugin_id = ?, action = ?, resource = ?, \
         target = ?, state = ?, awaits_decision = ?, open = ?, approved_at = ?, \
         proposed_at = ?, updated_at = ?, run_json = ? WHERE id = ?",
    )
    .bind(row.batch_id)
    .bind(row.plugin_id)
    .bind(row.action)
    .bind(row.resource)
    .bind(row.target)
    .bind(row.state)
    .bind(row.awaits_decision)
    .bind(row.open)
    .bind(row.approved_at)
    .bind(row.proposed_at)
    .bind(row.updated_at)
    .bind(row.run_json)
    .bind(row.id)
    .execute(executor)
    .await?;
    if saved.rows_affected() == 0 {
        return Err(StoreError::Conflict("no action run has this id".into()));
    }
    Ok(())
}

/// Where a row stands in a listing's order: its `(proposed_at, id)`, or
/// `None` when either cannot be read as text (edited by hand), so that
/// the row is unreadable like any other: warned about once, by its id as
/// [`record_of`] reads it (empty when that cannot be read either).
fn place_of(row: &SqliteRow, warned: &UnreadableRuns) -> Option<(String, String)> {
    match (row.try_get("proposed_at"), row.try_get("id")) {
        (Ok(proposed_at), Ok(id)) => Some((proposed_at, id)),
        _ => {
            warn_unreadable(&row.try_get::<String, _>("id").unwrap_or_default(), warned);
            None
        }
    }
}

/// At most `n` rows of the listing `filter` asks for, newest proposal
/// first, ties by id descending, after the row standing at `after`.
fn listing(filter: &RunFilter, after: Option<&(String, String)>, n: usize) -> QueryBuilder<Sqlite> {
    listing_as("SELECT", filter, after, n)
}

/// [`listing`], its statement begun with `select`: `SELECT`, or what asks
/// the database how it would run that `SELECT`.
fn listing_as(
    select: &str,
    filter: &RunFilter,
    after: Option<&(String, String)>,
    n: usize,
) -> QueryBuilder<Sqlite> {
    let mut sql = QueryBuilder::<Sqlite>::new(format!(
        "{select} id, proposed_at, run_json FROM action_runs WHERE 1"
    ));
    if let Some(state) = filter.state {
        sql.push(" AND state = ").push_bind(state.name());
    }
    if let Some(plugin) = &filter.plugin {
        sql.push(" AND plugin_id = ").push_bind(plugin.as_str());
    }
    if let Some(action) = &filter.action {
        sql.push(" AND action = ").push_bind(action.as_str());
    }
    if let Some(resource) = &filter.resource {
        sql.push(" AND resource = ").push_bind(resource.as_str());
    }
    if let Some(target) = &filter.target {
        sql.push(" AND target = ").push_bind(target.as_str());
    }
    if let Some(batch) = filter.batch {
        sql.push(" AND batch_id = ").push_bind(batch.to_string());
    }
    match filter.approved {
        // `ActionRun::approvable`, in SQL. An approvable run is always
        // open, and saying so lets the index of the open runs serve it.
        Some(false) => {
            sql.push(" AND open = 1 AND awaits_decision = 1 AND state IN (")
                .push_bind(RunState::Proposed.name())
                .push(", ")
                .push_bind(RunState::Conflict.name())
                .push(")");
        }
        Some(true) => {
            sql.push(" AND approved_at IS NOT NULL");
        }
        None => {}
    }
    if let Some((proposed_at, id)) = after {
        // Proposed earlier, or at the same moment with a smaller id: as a
        // comparison of the two together, the form an index's range serves.
        sql.push(" AND (proposed_at, id) < (")
            .push_bind(proposed_at.as_str())
            .push(", ")
            .push_bind(id.as_str())
            .push(")");
    }
    sql.push(" ORDER BY proposed_at DESC, id DESC LIMIT ")
        .push_bind(i64::try_from(n).unwrap_or(i64::MAX));
    sql
}

/// One row of `action_runs`, each column written from the record.
struct Columns {
    id: String,
    batch_id: String,
    plugin_id: String,
    action: String,
    resource: Option<String>,
    target: Option<String>,
    state: &'static str,
    awaits_decision: bool,
    open: bool,
    approved_at: Option<String>,
    proposed_at: String,
    updated_at: String,
    run_json: String,
}

impl Columns {
    /// The row that keeps `record`, or the member over its bound. A run
    /// that is not open is kept without its send plan's request bodies.
    fn of(record: &RunRecord) -> Result<Columns, StoreError> {
        if let Some(member) = over_bound(record) {
            return Err(StoreError::OverBound(member));
        }
        let run = &record.run;
        let open = run.is_open();
        let run_json = serde_json::to_string(&as_kept(record)).map_err(corrupt)?;
        Ok(Columns {
            id: run.id.to_string(),
            batch_id: run.batch_id.to_string(),
            plugin_id: run.plugin_id.clone(),
            action: run.action.clone(),
            resource: run.resource.clone(),
            target: run.target.as_ref().map(|t| t.id.clone()),
            state: run.state.name(),
            awaits_decision: run.awaits_decision,
            open,
            approved_at: run.approved_at.map(ts),
            proposed_at: ts(run.proposed_at),
            updated_at: ts(run.updated_at),
            run_json,
        })
    }
}

/// `record` as the store keeps it: the run's `inputs` none (the record's
/// own `inputs` hold them), and, once the run is no longer open, its send
/// plan's request bodies dropped, the rest, what was shown among it, whole.
fn as_kept(record: &RunRecord) -> Cow<'_, RunRecord> {
    let open = record.run.is_open();
    if open && record.run.inputs.is_none() {
        return Cow::Borrowed(record);
    }
    let mut kept = record.clone();
    kept.run.inputs = None;
    if let (false, Some(PlanToSend::Requests { plan })) = (open, &mut kept.plan) {
        for request in &mut plan.requests {
            request.body = None;
        }
    }
    Cow::Owned(kept)
}

/// The record a row of `id` and `run_json` holds, or `None` when it cannot
/// be read (edited by hand, or written by a later build), is the record
/// of another run than the row's, or holds a member over a bound of what
/// is stored ([`over_bound`]: a record this store could never save again,
/// so a run that could never be changed or ended), so that one such row
/// neither fails a listing nor stops the daemon's start, and is never read
/// as another run. The warning names the run by its id, never by what the row holds,
/// once while the store is open ([`UnreadableRuns`]).
fn record_of(row: &SqliteRow, warned: &UnreadableRuns) -> Option<RunRecord> {
    let id = row.try_get::<String, _>("id").unwrap_or_default();
    let record = row
        .try_get::<String, _>("run_json")
        .ok()
        .and_then(|json| serde_json::from_str::<RunRecord>(&json).ok())
        .filter(|record| record.run.id.to_string() == id && over_bound(record).is_none());
    if record.is_none() {
        warn_unreadable(&id, warned);
    }
    record
}

/// Warns that the run `id`'s row cannot be read and is left out, naming
/// it by its id only, once while the store is open ([`UnreadableRuns::first_sight`]).
fn warn_unreadable(id: &str, warned: &UnreadableRuns) {
    if warned.first_sight(id) {
        tracing::warn!(run_id = ?id, "the stored record of an action run cannot be read, so it is left out");
    }
}

/// Whether `text` has more than `max` characters, read no further than
/// the one past them.
fn longer(text: &str, max: usize) -> bool {
    text.chars().nth(max).is_some()
}

/// The first member of `record` over the bound the plan gives what is
/// stored about a run, by name, or `None`. A text is measured as it is
/// shown: a line (a target's title, a summary, a detail, a header's value,
/// an argument, the directory) in characters, a shown body in characters
/// of its first 8 KiB, a message in bytes as the manager cuts one. What is
/// sent is held by the contract's own limits ([`ActionPlan::validate`]),
/// and a command line, each argument whole, by its count of arguments and
/// by [`MAX_COMMAND_LINE_BYTES`] (as [`command_line_bytes`] measures it)
/// and [`MAX_COMMAND_CWD_BYTES`]. What the daemon writes from a manifest
/// it checked (ids, the label, a credential's secret keys, the command's
/// name) is not measured again; the header a credential fills is the
/// plan's, and is.
fn over_bound(record: &RunRecord) -> Option<&'static str> {
    let run = &record.run;
    if let Some(target) = &run.target {
        if target.id.len() > MAX_TARGET_ID_BYTES {
            return Some("target id");
        }
        if longer(&target.title, MAX_LINE_CHARS) {
            return Some("target title");
        }
    }
    match &run.plan {
        Some(RunPlan::Requests {
            summary,
            details,
            requests,
        }) => {
            if longer(summary, MAX_LINE_CHARS) {
                return Some("summary");
            }
            if details.len() > MAX_PLAN_DETAILS || details.iter().any(|d| longer(d, MAX_LINE_CHARS))
            {
                return Some("details");
            }
            if requests.len() > MAX_PLAN_REQUESTS {
                return Some("requests");
            }
            if let Some(member) = requests.iter().find_map(shown_request_over_bound) {
                return Some(member);
            }
        }
        Some(RunPlan::Command { args, cwd, .. }) => {
            if args.len() > MAX_COMMAND_ARGS || args.iter().any(|a| longer(a, MAX_SHOWN_ARG_CHARS))
            {
                return Some("arguments");
            }
            if longer(cwd, MAX_SHOWN_CWD_CHARS) {
                return Some("directory");
            }
        }
        None => {}
    }
    if let Some(outcome) = &run.outcome {
        if outcome
            .message
            .as_ref()
            .is_some_and(|m| m.len() > MAX_MESSAGE_BYTES)
        {
            return Some("outcome message");
        }
        if outcome
            .url
            .as_ref()
            .is_some_and(|u| u.len() > MAX_PLAN_URL_BYTES)
        {
            return Some("outcome url");
        }
    }
    if run
        .error
        .as_ref()
        .is_some_and(|e| e.len() > MAX_MESSAGE_BYTES)
    {
        return Some("error");
    }
    if run.history.len() > MAX_HISTORY {
        return Some("history");
    }
    // The run's own `inputs` are not stored (`as_kept`), so not measured.
    if serde_json::to_vec(&record.inputs).map_or(usize::MAX, |j| j.len()) > MAX_INPUTS_BYTES {
        return Some("inputs");
    }
    match &record.plan {
        Some(PlanToSend::Requests { plan }) if plan.validate().is_err() => Some("plan to send"),
        Some(PlanToSend::Command { args, cwd, .. }) => {
            if args.len() > MAX_COMMAND_ARGS || command_line_bytes(args) > MAX_COMMAND_LINE_BYTES {
                Some("command line")
            } else if cwd.as_os_str().len() > MAX_COMMAND_CWD_BYTES {
                Some("command folder")
            } else {
                None
            }
        }
        _ => None,
    }
}

/// The first member of a shown request over its bound, by name: its host
/// and its path come from a URL of at most 4 KiB, it has at most 32
/// headers whose names are at most 8 KiB together, each value one line,
/// its body's text is at most its first 8 KiB, and its credential fills a
/// header of at most 256 bytes.
fn shown_request_over_bound(request: &PlannedRequest) -> Option<&'static str> {
    if request.host.len() > MAX_PLAN_URL_BYTES {
        return Some("request host");
    }
    if request.path.len() > MAX_PLAN_URL_BYTES {
        return Some("request path");
    }
    if request.headers.len() > MAX_PLAN_HEADERS {
        return Some("request headers");
    }
    if request
        .headers
        .iter()
        .map(|(name, _)| name.len())
        .sum::<usize>()
        > MAX_PLAN_HEADER_BYTES
    {
        return Some("request header names");
    }
    if request
        .headers
        .iter()
        .any(|(_, value)| longer(value, MAX_LINE_CHARS))
    {
        return Some("request header value");
    }
    if request
        .body
        .as_ref()
        .is_some_and(|b| longer(&b.text, MAX_SHOWN_BODY_BYTES))
    {
        return Some("request body");
    }
    if request
        .credential
        .as_ref()
        .is_some_and(|c| c.header.len() > MAX_CREDENTIAL_HEADER_BYTES)
    {
        return Some("request credential header");
    }
    None
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use chrono::{DateTime, TimeDelta, Utc};
    use serde_json::json;
    use smithagents_core::action::{
        Actor, Credential, PlannedRequest, RequestBody, RunFilter, RunOutcome, RunPlan, RunState,
        RunStep, RunTarget, StepKind,
    };
    use smithagents_core::ids::{ActionBatchId, ActionRunId};
    use smithagents_plugin_protocol::{
        Auth, HttpRequest, MAX_PLAN_BODY_BYTES, MAX_PLAN_DETAILS, MAX_PLAN_HEADERS,
        MAX_PLAN_HEADER_BYTES, MAX_PLAN_REQUESTS, MAX_PLAN_TEXT_BYTES, MAX_PLAN_URL_BYTES,
        MAX_SOURCE_VERSION_BYTES,
    };
    use sqlx::Row;

    use super::*;
    use crate::store::{ts, Store, StoreError};

    const EVERY_STATE: [RunState; 7] = [
        RunState::Proposed,
        RunState::Running,
        RunState::Done,
        RunState::Refused,
        RunState::Failed,
        RunState::Conflict,
        RunState::Cancelled,
    ];

    /// Minute `n` of a made-up morning.
    fn at(n: usize) -> DateTime<Utc> {
        let start: DateTime<Utc> = "2026-11-30T09:00:00Z".parse().unwrap();
        start + TimeDelta::minutes(i64::try_from(n).unwrap())
    }

    /// A made-up digest in a digest's form. The store keeps a digest as
    /// text and computes none; the manager's own test computes the real one
    /// again from a run read back from a store
    /// (`a_stored_runs_digest_is_the_digest_of_what_it_shows_and_sends`).
    fn made_up_digest() -> String {
        "5e".repeat(32)
    }

    /// A remote run of `note` by `plugin` on `item-1`, proposed at `when`,
    /// in `state` and awaiting a decision when proposed. It sends one
    /// `POST` whose body is 3 bytes, the last of them not UTF-8, and shows
    /// it with its header, its credential and its body's text.
    fn record(plugin: &str, state: RunState, when: DateTime<Utc>) -> RunRecord {
        let send = ActionPlan::new(
            "Add a note to Item item-1",
            vec![HttpRequest::post("https://fixture.invalid/note?draft=1")
                .with_headers(vec![("X-Fixture".into(), "note".into())])
                .with_body(Some(vec![b'h', b'i', 0xff]))
                .with_auth(Some(Auth::Bearer {
                    secret: "token".into(),
                }))],
        )
        .with_details(vec!["3 bytes".into()])
        .with_source_version(Some("2026-11-30T08:59:00Z".into()));
        let shown = RunPlan::Requests {
            summary: "Add a note to Item item-1".into(),
            details: vec!["3 bytes".into()],
            requests: vec![PlannedRequest {
                method: "POST".into(),
                host: "fixture.invalid".into(),
                path: "/note?draft=1".into(),
                headers: vec![("X-Fixture".into(), "note".into())],
                credential: Some(Credential {
                    header: "Authorization".into(),
                    secrets: vec!["token".into()],
                }),
                body: Some(RequestBody {
                    text: "hi\u{fffd}".into(),
                    size: 3,
                }),
                hidden_characters: true,
            }],
        };
        let mut record = RunRecord {
            run: ActionRun {
                id: ActionRunId::new(),
                batch_id: ActionBatchId::new(),
                plugin_id: plugin.into(),
                action: "note".into(),
                label: "Note".into(),
                effect: "remote".into(),
                resource: Some("items".into()),
                target: Some(RunTarget {
                    id: "item-1".into(),
                    title: "Item item-1".into(),
                }),
                state,
                awaits_decision: state == RunState::Proposed,
                plan: Some(shown),
                plan_digest: None,
                proposed_by: Actor::User,
                proposed_at: when,
                approved_by: None,
                approved_at: None,
                requests_sent: 0,
                outcome: None,
                error: None,
                history: vec![RunStep {
                    kind: StepKind::Proposed,
                    at: when,
                }],
                updated_at: when,
                inputs: None,
            },
            inputs: json!({"text": "hi", "count": 0.1}),
            plan: Some(PlanToSend::Requests { plan: send }),
        };
        record.run.plan_digest = Some(made_up_digest());
        record
    }

    /// The bodies of the requests `record` sends.
    fn send_bodies(record: &RunRecord) -> Vec<Option<Vec<u8>>> {
        let Some(PlanToSend::Requests { plan }) = &record.plan else {
            panic!("a plan of requests: {:?}", record.plan)
        };
        plan.requests.iter().map(|r| r.body.clone()).collect()
    }

    fn ids(records: &[RunRecord]) -> Vec<ActionRunId> {
        records.iter().map(|r| r.run.id).collect()
    }

    /// The runs a listing gives for `filter`, which names no unknown run.
    async fn list(store: &Store, filter: RunFilter) -> Vec<ActionRunId> {
        ids(&store.action_runs(&filter).await.unwrap().unwrap())
    }

    /// The runs of `runs` that `keep` keeps, newest proposal first, ties by
    /// id descending: what a listing should give, before its limit.
    fn newest_first(runs: &[RunRecord], keep: impl Fn(&ActionRun) -> bool) -> Vec<ActionRunId> {
        let mut kept: Vec<&ActionRun> = runs.iter().map(|r| &r.run).filter(|r| keep(r)).collect();
        kept.sort_by_key(|r| std::cmp::Reverse((r.proposed_at, r.id.to_string())));
        kept.iter().map(|r| r.id).collect()
    }

    /// The columns the queries read, as the row of `id` holds them.
    async fn columns(store: &Store, id: ActionRunId) -> (String, bool, bool, Option<String>) {
        let row = sqlx::query(
            "SELECT state, awaits_decision, open, target FROM action_runs WHERE id = ?",
        )
        .bind(id.to_string())
        .fetch_one(store.state.reader())
        .await
        .unwrap();
        (
            row.get("state"),
            row.get("awaits_decision"),
            row.get("open"),
            row.get("target"),
        )
    }

    #[tokio::test]
    async fn a_run_is_stored_whole_and_read_back() {
        let store = Store::open_in_memory().await.unwrap();
        let run = record("fixture", RunState::Proposed, at(1));
        store
            .insert_action_runs(std::slice::from_ref(&run))
            .await
            .unwrap();
        assert_eq!(
            store.action_run(run.run.id).await.unwrap(),
            Some(run.clone())
        );

        // Both plans and the digest, byte for byte, so that the digest
        // computed again from what was read is the one computed when the
        // run was made (the manager's test computes it with the real one).
        let read = store.action_run(run.run.id).await.unwrap().unwrap();
        assert_eq!(
            serde_json::to_vec(&read.run.plan).unwrap(),
            serde_json::to_vec(&run.run.plan).unwrap()
        );
        assert_eq!(
            serde_json::to_vec(&read.plan).unwrap(),
            serde_json::to_vec(&run.plan).unwrap()
        );
        assert_eq!(send_bodies(&read), [Some(vec![b'h', b'i', 0xff])]);
        assert_eq!(read.run.plan_digest, run.run.plan_digest);
        assert_eq!(
            columns(&store, run.run.id).await,
            ("proposed".into(), true, true, Some("item-1".into()))
        );

        // Approved and waiting for a place: still open, so it keeps what it
        // sends.
        let mut approved = run.clone();
        approved.run.awaits_decision = false;
        approved.run.approved_by = Some(Actor::User);
        approved.run.approved_at = Some(at(2));
        store.save_action_run(&approved).await.unwrap();
        assert_eq!(store.action_run(run.run.id).await.unwrap(), Some(approved));

        let mut later = run.clone();
        later.run.state = RunState::Done;
        later.run.awaits_decision = false;
        later.run.requests_sent = 1;
        later.run.outcome = Some(RunOutcome {
            message: Some("Noted".into()),
            url: Some("https://fixture.invalid/notes/1".into()),
        });
        store.save_action_run(&later).await.unwrap();
        let read = store.action_run(run.run.id).await.unwrap().unwrap();
        assert_eq!(read.run.state, RunState::Done);
        assert_eq!(read.run.plan, later.run.plan, "what was shown is kept");
        assert_eq!(read.run, later.run);
        assert_eq!(read.inputs, later.inputs);
        assert!(
            send_bodies(&read).iter().all(Option::is_none),
            "an ended run's send bodies are dropped"
        );
        let Some(PlanToSend::Requests { plan: sent }) = &read.plan else {
            panic!("{read:?}")
        };
        let Some(PlanToSend::Requests { plan: planned }) = &later.plan else {
            panic!("{later:?}")
        };
        assert_eq!(
            (
                &sent.requests[0].url,
                &sent.requests[0].headers,
                &sent.requests[0].auth
            ),
            (
                &planned.requests[0].url,
                &planned.requests[0].headers,
                &planned.requests[0].auth
            ),
            "only the bodies are dropped"
        );
        assert_eq!(
            columns(&store, run.run.id).await,
            ("done".into(), false, false, Some("item-1".into()))
        );

        // A command line is kept whole when its run ends.
        let mut command = record("fixture", RunState::Failed, at(3));
        command.run.awaits_decision = false;
        command.plan = Some(PlanToSend::Command {
            program: "work".into(),
            args: vec!["finish".into(), "--note=hi".into()],
            cwd: "/path/to/project".into(),
        });
        store.insert_action_runs(&[command.clone()]).await.unwrap();
        assert_eq!(
            store.action_run(command.run.id).await.unwrap(),
            Some(command)
        );

        // A run's own `inputs` are never stored, open or ended: the
        // record's own hold them.
        let mut given = record("fixture", RunState::Proposed, at(4));
        given.run.inputs = Some(given.inputs.clone());
        store
            .insert_action_runs(std::slice::from_ref(&given))
            .await
            .unwrap();
        let mut kept = given.clone();
        kept.run.inputs = None;
        assert_eq!(store.action_run(given.run.id).await.unwrap(), Some(kept));
        given.run.state = RunState::Cancelled;
        given.run.awaits_decision = false;
        store.save_action_run(&given).await.unwrap();
        let read = store.action_run(given.run.id).await.unwrap().unwrap();
        assert_eq!((read.run.inputs, &read.inputs), (None, &given.inputs));

        assert!(matches!(
            store
                .save_action_run(&record("x", RunState::Done, at(2)))
                .await,
            Err(StoreError::Conflict(_))
        ));
        assert_eq!(store.action_run(ActionRunId::new()).await.unwrap(), None);
    }

    #[tokio::test]
    async fn a_number_input_reads_back_exactly() {
        let store = Store::open_in_memory().await.unwrap();
        // One unit in the last place above 499.674, a value arithmetic
        // makes, which a parse that is not exact reads back as 499.674.
        let amount: f64 = 499.67400000000004;
        assert_ne!(amount.to_bits(), 499.674_f64.to_bits());
        let mut run = record("fixture", RunState::Proposed, at(1));
        run.inputs = json!({"text": "hi", "amount": amount});
        store
            .insert_action_runs(std::slice::from_ref(&run))
            .await
            .unwrap();
        let read = store.action_run(run.run.id).await.unwrap().unwrap();
        assert_eq!(
            read.inputs["amount"].as_f64().map(f64::to_bits),
            Some(amount.to_bits())
        );
        assert_eq!(read, run);
    }

    #[tokio::test]
    async fn runs_are_inserted_all_or_none() {
        let store = Store::open_in_memory().await.unwrap();
        let first = record("fixture", RunState::Proposed, at(1));
        store
            .insert_action_runs(std::slice::from_ref(&first))
            .await
            .unwrap();
        // The second's id is the first's, so the insert fails as a whole.
        let other = record("fixture", RunState::Proposed, at(2));
        let mut again = record("fixture", RunState::Proposed, at(3));
        again.run.id = first.run.id;
        assert!(store
            .insert_action_runs(&[other.clone(), again])
            .await
            .is_err());
        assert_eq!(store.action_run(other.run.id).await.unwrap(), None);
        assert_eq!(
            store.action_run(first.run.id).await.unwrap(),
            Some(first.clone())
        );
        assert_eq!(list(&store, RunFilter::default()).await, [first.run.id]);
        store.insert_action_runs(&[]).await.unwrap();
    }

    #[tokio::test]
    async fn runs_are_saved_together_all_or_none() {
        let store = Store::open_in_memory().await.unwrap();
        let a = record("fixture", RunState::Proposed, at(1));
        let b = record("fixture", RunState::Proposed, at(2));
        store
            .insert_action_runs(&[a.clone(), b.clone()])
            .await
            .unwrap();
        let approved = |r: &RunRecord| {
            let mut r = r.clone();
            r.run.awaits_decision = false;
            r.run.approved_by = Some(Actor::User);
            r.run.approved_at = Some(at(4));
            r
        };
        let (a2, b2) = (approved(&a), approved(&b));

        // One of them over a bound, or not stored: neither is saved.
        let mut over = b2.clone();
        over.run.error = Some("e".repeat(1025));
        let refused = store.save_action_runs(&[a2.clone(), over]).await;
        assert!(
            matches!(refused, Err(StoreError::OverBound("error"))),
            "{refused:?}"
        );
        let unknown = record("fixture", RunState::Proposed, at(3));
        let refused = store.save_action_runs(&[a2.clone(), unknown]).await;
        assert!(
            matches!(refused, Err(StoreError::Conflict(_))),
            "{refused:?}"
        );
        assert_eq!(store.action_run(a.run.id).await.unwrap(), Some(a.clone()));
        assert_eq!(store.action_run(b.run.id).await.unwrap(), Some(b.clone()));

        // Both: each written as one save writes it.
        store
            .save_action_runs(&[a2.clone(), b2.clone()])
            .await
            .unwrap();
        assert_eq!(store.action_run(a.run.id).await.unwrap(), Some(a2));
        assert_eq!(store.action_run(b.run.id).await.unwrap(), Some(b2));
        assert_eq!(
            columns(&store, a.run.id).await,
            ("proposed".into(), false, true, Some("item-1".into()))
        );
        store.save_action_runs(&[]).await.unwrap();
    }

    #[tokio::test]
    async fn a_listing_is_newest_first_filtered_paged_and_capped() {
        let store = Store::open_in_memory().await.unwrap();
        let batches = [
            ActionBatchId::new(),
            ActionBatchId::new(),
            ActionBatchId::new(),
        ];
        // 205 runs of two plugins and two actions, states mixed, some
        // approved, three batches, three targets; three runs are proposed
        // at each moment, so ties go by id.
        let runs: Vec<RunRecord> = (0..205)
            .map(|i| {
                let state = EVERY_STATE[i % 7];
                let approved = i % 4 == 0;
                let mut r = record(["alpha", "beta"][i % 2], state, at(i / 3));
                r.run.action = ["note", "close"][(i / 2) % 2].into();
                r.run.batch_id = batches[i % 3];
                r.run.target = Some(RunTarget {
                    id: format!("item-{}", (i / 5) % 3 + 1),
                    title: "Item".into(),
                });
                r.run.awaits_decision = match state {
                    RunState::Proposed => !approved,
                    RunState::Conflict => i % 3 == 0,
                    _ => false,
                };
                if approved {
                    r.run.approved_by = Some(Actor::User);
                    r.run.approved_at = Some(at(i / 3 + 1));
                }
                r
            })
            .collect();
        store.insert_action_runs(&runs).await.unwrap();
        let all = newest_first(&runs, |_| true);

        assert_eq!(list(&store, RunFilter::default()).await.len(), 50);
        assert_eq!(list(&store, RunFilter::default()).await, all[..50]);
        assert_eq!(
            list(
                &store,
                RunFilter {
                    limit: Some(1000),
                    ..Default::default()
                }
            )
            .await
            .len(),
            200
        );
        assert_eq!(
            list(
                &store,
                RunFilter {
                    limit: Some(0),
                    ..Default::default()
                }
            )
            .await,
            all[..1]
        );

        // Each filter alone, then together: each keeps some runs and not all.
        type Keep = Box<dyn Fn(&ActionRun) -> bool>;
        let cases: Vec<(RunFilter, Keep)> = vec![
            (
                RunFilter {
                    state: Some(RunState::Conflict),
                    ..Default::default()
                },
                Box::new(|r: &ActionRun| r.state == RunState::Conflict),
            ),
            (
                RunFilter {
                    plugin: Some("beta".into()),
                    ..Default::default()
                },
                Box::new(|r: &ActionRun| r.plugin_id == "beta"),
            ),
            (
                RunFilter {
                    action: Some("close".into()),
                    ..Default::default()
                },
                Box::new(|r: &ActionRun| r.action == "close"),
            ),
            (
                RunFilter {
                    target: Some("item-2".into()),
                    ..Default::default()
                },
                Box::new(|r: &ActionRun| r.target.as_ref().is_some_and(|t| t.id == "item-2")),
            ),
            (
                RunFilter {
                    batch: Some(batches[1]),
                    ..Default::default()
                },
                Box::new(move |r: &ActionRun| r.batch_id == batches[1]),
            ),
            (
                RunFilter {
                    approved: Some(false),
                    ..Default::default()
                },
                Box::new(ActionRun::approvable),
            ),
            (
                RunFilter {
                    approved: Some(true),
                    ..Default::default()
                },
                Box::new(|r: &ActionRun| r.approved_at.is_some()),
            ),
            (
                RunFilter {
                    plugin: Some("alpha".into()),
                    state: Some(RunState::Proposed),
                    approved: Some(false),
                    ..Default::default()
                },
                Box::new(|r: &ActionRun| {
                    r.plugin_id == "alpha" && r.state == RunState::Proposed && r.approvable()
                }),
            ),
            (
                RunFilter {
                    action: Some("note".into()),
                    target: Some("item-3".into()),
                    batch: Some(batches[0]),
                    approved: Some(true),
                    ..Default::default()
                },
                Box::new(move |r: &ActionRun| {
                    r.action == "note"
                        && r.target.as_ref().is_some_and(|t| t.id == "item-3")
                        && r.batch_id == batches[0]
                        && r.approved_at.is_some()
                }),
            ),
        ];
        for (filter, keep) in cases {
            let want = newest_first(&runs, keep);
            assert!(!want.is_empty() && want.len() < 200, "{filter:?}");
            let filter = RunFilter {
                limit: Some(200),
                ..filter
            };
            assert_eq!(list(&store, filter.clone()).await, want, "{filter:?}");
        }
        assert!(list(
            &store,
            RunFilter {
                plugin: Some("gamma".into()),
                ..Default::default()
            }
        )
        .await
        .is_empty());

        // `before` the 50th run gives the 51st onwards.
        let first_page = list(&store, RunFilter::default()).await;
        assert_eq!(
            list(
                &store,
                RunFilter {
                    before: Some(first_page[49]),
                    ..Default::default()
                }
            )
            .await,
            all[50..100]
        );
        // Paged to the end: every run once, in order.
        let mut paged = Vec::new();
        loop {
            let page = list(
                &store,
                RunFilter {
                    before: paged.last().copied(),
                    limit: Some(200),
                    ..Default::default()
                },
            )
            .await;
            if page.is_empty() {
                break;
            }
            paged.extend(page);
        }
        assert_eq!(paged, all);
        // With a filter too.
        let beta = newest_first(&runs, |r| r.plugin_id == "beta");
        assert_eq!(
            list(
                &store,
                RunFilter {
                    plugin: Some("beta".into()),
                    before: Some(beta[9]),
                    limit: Some(10),
                    ..Default::default()
                }
            )
            .await,
            beta[10..20]
        );
        // `before` an unknown run gives none.
        assert_eq!(
            store
                .action_runs(&RunFilter {
                    before: Some(ActionRunId::new()),
                    ..Default::default()
                })
                .await
                .unwrap(),
            None
        );
    }

    #[tokio::test]
    async fn open_runs_are_those_is_open_says() {
        let store = Store::open_in_memory().await.unwrap();
        // Every state, awaiting a decision and not, proposed in an order
        // that is not the listing's; the two running at the same moment.
        let mut runs = Vec::new();
        for state in EVERY_STATE {
            for awaits in [true, false] {
                let when = if state == RunState::Running {
                    at(50)
                } else {
                    at(100 - runs.len())
                };
                let mut r = record("fixture", state, when);
                r.run.awaits_decision = awaits;
                if state == RunState::Proposed && !awaits {
                    r.run.approved_by = Some(Actor::User);
                    r.run.approved_at = Some(when);
                }
                runs.push(r);
            }
        }
        store.insert_action_runs(&runs).await.unwrap();

        let oldest_first = |runs: &[RunRecord]| {
            let mut want = newest_first(runs, ActionRun::is_open);
            want.reverse();
            want
        };
        let open = ids(&store.open_action_runs().await.unwrap());
        assert_eq!(open, oldest_first(&runs));
        // Proposed (approved or not), running, and a conflict that awaits a
        // decision; not a conflict that does not (reported after a send),
        // done, refused, failed or cancelled.
        let mut listed: Vec<(RunState, bool)> = open
            .iter()
            .map(|id| {
                let r = &runs.iter().find(|r| r.run.id == *id).unwrap().run;
                (r.state, r.awaits_decision)
            })
            .collect();
        listed.sort_by_key(|(state, awaits)| (state.name(), *awaits));
        assert_eq!(
            listed,
            [
                (RunState::Conflict, true),
                (RunState::Proposed, false),
                (RunState::Proposed, true),
                (RunState::Running, false),
                (RunState::Running, true),
            ]
        );
        for r in &runs {
            assert_eq!(
                columns(&store, r.run.id).await.2,
                r.run.is_open(),
                "{:?} {}",
                r.run.state,
                r.run.awaits_decision
            );
        }
        // `approved: false` lists what `approvable` names, for every pair:
        // the proposal and the conflict that await a decision.
        let awaiting = RunFilter {
            approved: Some(false),
            limit: Some(200),
            ..Default::default()
        };
        let approvable = newest_first(&runs, ActionRun::approvable);
        assert_eq!(approvable.len(), 2);
        assert_eq!(list(&store, awaiting.clone()).await, approvable);

        // The column follows each save: a proposal that ends leaves the
        // listing, and a conflict that comes to await a decision joins it.
        runs[0].run.state = RunState::Cancelled;
        runs[0].run.awaits_decision = false;
        runs[11].run.awaits_decision = true;
        assert_eq!(runs[11].run.state, RunState::Conflict);
        store.save_action_run(&runs[0]).await.unwrap();
        store.save_action_run(&runs[11]).await.unwrap();
        assert_eq!(
            ids(&store.open_action_runs().await.unwrap()),
            oldest_first(&runs)
        );
        assert!(!ids(&store.open_action_runs().await.unwrap()).contains(&runs[0].run.id));
        assert!(ids(&store.open_action_runs().await.unwrap()).contains(&runs[11].run.id));
        assert_eq!(
            list(&store, awaiting).await,
            newest_first(&runs, ActionRun::approvable)
        );

        // A column set by hand makes no run open: its record decides.
        assert!(!runs[4].run.is_open());
        sqlx::query("UPDATE action_runs SET open = 1 WHERE id = ?")
            .bind(runs[4].run.id.to_string())
            .execute(store.state.writer())
            .await
            .unwrap();
        assert_eq!(
            ids(&store.open_action_runs().await.unwrap()),
            oldest_first(&runs)
        );
    }

    /// A log writer that keeps everything written to it.
    #[derive(Clone, Default)]
    struct Captured(Arc<Mutex<Vec<u8>>>);

    impl std::io::Write for Captured {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(bytes);
            Ok(bytes.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    /// A second live dispatcher, held beside a test's own capture for as
    /// long as it reads its log.
    ///
    /// `tracing` remembers per log line whether anyone listens. While one
    /// dispatcher is alive in the whole process it asks only the thread
    /// that reaches a line first, so a test running beside this one, with
    /// no subscriber of its own, has the line remembered as unheard and
    /// the capture then gets nothing. With two alive it asks every live
    /// dispatcher, the capture among them.
    fn second_dispatcher() -> tracing::Dispatch {
        tracing::Dispatch::new(tracing::subscriber::NoSubscriber::new())
    }

    /// Whether the store holds the run `id` as warned about: a later
    /// unreadable read of it does not warn again.
    fn warned_about(store: &Store, id: ActionRunId) -> bool {
        let key = id.to_string();
        store.unreadable_runs.contains(&key) && !store.unreadable_runs.first_sight(&key)
    }

    /// Inserts by hand an open row of plugin `fixture` for `id`, proposed
    /// at `when`, holding `run_json` as its record.
    async fn row_by_hand(store: &Store, id: ActionRunId, when: DateTime<Utc>, run_json: &str) {
        sqlx::query(
            "INSERT INTO action_runs (id, batch_id, plugin_id, action, resource, target, \
             state, awaits_decision, open, approved_at, proposed_at, updated_at, run_json) \
             VALUES (?, ?, 'fixture', 'note', 'items', 'item-2', 'proposed', 1, 1, NULL, \
             ?, ?, ?)",
        )
        .bind(id.to_string())
        .bind(ActionBatchId::new().to_string())
        .bind(ts(when))
        .bind(ts(when))
        .bind(run_json)
        .execute(store.state.writer())
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn a_row_that_cannot_be_read_is_left_out() {
        let store = Store::open_in_memory().await.unwrap();
        let good = record("fixture", RunState::Proposed, at(1));
        store
            .insert_action_runs(std::slice::from_ref(&good))
            .await
            .unwrap();
        // Rows inserted by hand, newer than the good one and open: one cut
        // short, one JSON that is not a run's record, and one holding the
        // good run's record under another id.
        let (cut_short, not_a_record, elsewhere) =
            (ActionRunId::new(), ActionRunId::new(), ActionRunId::new());
        let good_json = serde_json::to_string(&good).unwrap();
        for (id, run_json) in [
            (cut_short, "{"),
            (not_a_record, r#"{"run":{"plugin_id":"s3cr3t-row-text"}}"#),
            (elsewhere, good_json.as_str()),
        ] {
            row_by_hand(&store, id, at(2), run_json).await;
            // Not read yet, so not warned about.
            assert!(!warned_about(&store, id));
        }

        let captured = Captured::default();
        let writer = captured.clone();
        let subscriber = tracing_subscriber::fmt()
            .with_max_level(tracing::Level::TRACE)
            .with_ansi(false)
            .with_writer(move || writer.clone())
            .finish();
        let second = second_dispatcher();
        let logging = tracing::subscriber::set_default(subscriber);
        for round in 0..3 {
            // After the first round each is held as warned about, so the
            // reads of the later rounds warn of none again.
            for id in [cut_short, not_a_record, elsewhere] {
                assert_eq!(warned_about(&store, id), round > 0, "round {round}");
            }
            assert_eq!(list(&store, RunFilter::default()).await, [good.run.id]);
            assert_eq!(ids(&store.open_action_runs().await.unwrap()), [good.run.id]);
            assert_eq!(store.action_run(cut_short).await.unwrap(), None);
            assert_eq!(store.action_run(not_a_record).await.unwrap(), None);
            assert_eq!(store.action_run(elsewhere).await.unwrap(), None);
            assert_eq!(
                store.action_run(good.run.id).await.unwrap().as_ref(),
                Some(&good)
            );
        }
        // `before` an unreadable run still pages from where it stands.
        assert_eq!(
            list(
                &store,
                RunFilter {
                    before: Some(cut_short),
                    ..Default::default()
                }
            )
            .await,
            [good.run.id]
        );
        drop(logging);
        drop(second);

        // Each is named by its id, never by what it holds, and once,
        // however often it is read.
        let logs = String::from_utf8(captured.0.lock().unwrap().clone()).unwrap();
        for id in [cut_short, not_a_record, elsewhere] {
            assert!(warned_about(&store, id));
            let warnings = logs
                .lines()
                .filter(|l| {
                    l.contains("WARN")
                        && l.contains("cannot be read")
                        && l.contains(&id.to_string())
                })
                .count();
            assert_eq!(warnings, 1, "{logs}");
        }
        assert!(!logs.contains("s3cr3t-row-text"), "{logs}");
        assert!(!logs.contains("Add a note"), "{logs}");
    }

    #[tokio::test]
    async fn a_listing_steps_over_rows_it_cannot_read_to_fill_its_page() {
        let store = Store::open_in_memory().await.unwrap();
        // Readable runs and unreadable rows mixed, the newest unreadable.
        let mut good = Vec::new();
        for n in 0..30 {
            let when = at(100 - n);
            if n % 3 == 0 {
                row_by_hand(&store, ActionRunId::new(), when, "{").await;
            } else {
                good.push(record("fixture", RunState::Proposed, when));
            }
        }
        store.insert_action_runs(&good).await.unwrap();
        let all = newest_first(&good, |_| true);

        let one = RunFilter {
            limit: Some(1),
            ..Default::default()
        };
        assert_eq!(list(&store, one).await, all[..1]);
        assert_eq!(list(&store, RunFilter::default()).await, all);
        // Paged three at a time to the end: every readable run once, in
        // order.
        let mut paged = Vec::new();
        loop {
            let page = list(
                &store,
                RunFilter {
                    before: paged.last().copied(),
                    limit: Some(3),
                    ..Default::default()
                },
            )
            .await;
            assert!(page.len() == 3 || paged.len() + page.len() == all.len());
            if page.is_empty() {
                break;
            }
            paged.extend(page);
        }
        assert_eq!(paged, all);
    }

    #[tokio::test]
    async fn a_listing_reads_at_most_its_bound_of_rows() {
        let store = Store::open_in_memory().await.unwrap();
        // The newest run, then one more unreadable row than a listing
        // reads, then the oldest run, of another plugin.
        let newest = record("fixture", RunState::Proposed, at(MAX_ROWS_READ + 10));
        let oldest = record("other", RunState::Proposed, at(0));
        store
            .insert_action_runs(&[newest.clone(), oldest.clone()])
            .await
            .unwrap();
        for n in 0..=MAX_ROWS_READ {
            row_by_hand(&store, ActionRunId::new(), at(n + 1), "{").await;
        }

        // The listing stops where its bound is, with what it kept.
        assert_eq!(list(&store, RunFilter::default()).await, [newest.run.id]);
        let past_newest = RunFilter {
            before: Some(newest.run.id),
            ..Default::default()
        };
        assert!(list(&store, past_newest).await.is_empty());
        // A filter that leaves those rows out finds the oldest.
        let other = RunFilter {
            plugin: Some("other".into()),
            ..Default::default()
        };
        assert_eq!(list(&store, other).await, [oldest.run.id]);
    }

    #[tokio::test]
    async fn a_row_whose_place_cannot_be_read_ends_the_page() {
        let store = Store::open_in_memory().await.unwrap();
        // Readable runs of `fixture` on either side of a row whose id is
        // stored as a BLOB, holding a readable record, and one of another
        // plugin among them.
        let newer = record("fixture", RunState::Proposed, at(5));
        let older = record("fixture", RunState::Proposed, at(1));
        let other = record("other", RunState::Proposed, at(2));
        store
            .insert_action_runs(&[newer.clone(), older.clone(), other.clone()])
            .await
            .unwrap();
        let hidden = record("fixture", RunState::Proposed, at(3));
        sqlx::query(
            "INSERT INTO action_runs (id, batch_id, plugin_id, action, resource, target, \
             state, awaits_decision, open, approved_at, proposed_at, updated_at, run_json) \
             VALUES (?, ?, 'fixture', 'note', 'items', 'item-1', 'proposed', 1, 1, NULL, \
             ?, ?, ?)",
        )
        .bind(hidden.run.id.to_string().into_bytes())
        .bind(hidden.run.batch_id.to_string())
        .bind(ts(at(3)))
        .bind(ts(at(3)))
        .bind(serde_json::to_string(&hidden).unwrap())
        .execute(store.state.writer())
        .await
        .unwrap();
        let kind: String = sqlx::query("SELECT typeof(id) FROM action_runs WHERE proposed_at = ?")
            .bind(ts(at(3)))
            .fetch_one(store.state.reader())
            .await
            .unwrap()
            .get(0);
        assert_eq!(kind, "blob");

        // The listing answers what it kept before the row, and the page after
        // the newer run is empty: the cursor cannot step past it.
        assert_eq!(list(&store, RunFilter::default()).await, [newer.run.id]);
        let past_newer = RunFilter {
            before: Some(newer.run.id),
            ..Default::default()
        };
        assert!(list(&store, past_newer).await.is_empty());
        // A listing its filter leaves out is unaffected.
        let others = RunFilter {
            plugin: Some("other".into()),
            ..Default::default()
        };
        assert_eq!(list(&store, others).await, [other.run.id]);

        // A row whose time is stored as a BLOB is first in every listing
        // that keeps it (SQLite orders a BLOB after all text), so such a
        // listing is empty, and is warned about once, by its id.
        let late = record("fixture", RunState::Proposed, at(4));
        store
            .insert_action_runs(std::slice::from_ref(&late))
            .await
            .unwrap();
        sqlx::query("UPDATE action_runs SET proposed_at = ? WHERE id = ?")
            .bind(ts(at(4)).into_bytes())
            .bind(late.run.id.to_string())
            .execute(store.state.writer())
            .await
            .unwrap();
        let captured = Captured::default();
        let writer = captured.clone();
        let subscriber = tracing_subscriber::fmt()
            .with_max_level(tracing::Level::TRACE)
            .with_ansi(false)
            .with_writer(move || writer.clone())
            .finish();
        let second = second_dispatcher();
        let logging = tracing::subscriber::set_default(subscriber);
        for _ in 0..2 {
            assert!(list(&store, RunFilter::default()).await.is_empty());
        }
        assert!(warned_about(&store, late.run.id));
        let latest = RunFilter {
            before: Some(late.run.id),
            ..Default::default()
        };
        assert!(list(&store, latest).await.is_empty());
        let others = RunFilter {
            plugin: Some("other".into()),
            ..Default::default()
        };
        assert_eq!(list(&store, others).await, [other.run.id]);
        drop(logging);
        drop(second);
        let logs = String::from_utf8(captured.0.lock().unwrap().clone()).unwrap();
        let warnings = logs
            .lines()
            .filter(|l| l.contains("WARN") && l.contains(&late.run.id.to_string()))
            .count();
        assert_eq!(warnings, 1, "{logs}");
        assert!(!logs.contains("Add a note"), "{logs}");
    }

    /// A run of `note` with every member that has a bound at it: in
    /// characters where a text is shown as a line or a body (each character
    /// of more than one byte), in bytes where the plan counts bytes, and a
    /// plan to send at the contract's limits with 1 MiB of body.
    fn at_every_bound() -> RunRecord {
        let line = "é".repeat(200);
        let mut r = record("fixture", RunState::Proposed, at(1));
        r.run.target = Some(RunTarget {
            id: "i".repeat(4096),
            title: line.clone(),
        });
        let shown = PlannedRequest {
            method: "POST".into(),
            host: "h".repeat(4096),
            path: "/".repeat(4096),
            // 32 names of 256 bytes: 8 KiB of names.
            headers: (0..MAX_PLAN_HEADERS)
                .map(|n| (format!("X-{n:0>254}"), line.clone()))
                .collect(),
            // A header name of 256 bytes, which the plan names.
            credential: Some(Credential {
                header: "c".repeat(256),
                secrets: vec!["token".into()],
            }),
            // 8 KiB of bytes that are not UTF-8, each read as U+FFFD.
            body: Some(RequestBody {
                text: "\u{fffd}".repeat(8 * 1024),
                size: 8 * 1024,
            }),
            hidden_characters: true,
        };
        r.run.plan = Some(RunPlan::Requests {
            summary: line.clone(),
            details: vec![line.clone(); MAX_PLAN_DETAILS],
            requests: vec![shown; MAX_PLAN_REQUESTS],
        });
        let base = "https://fixture.invalid/";
        let request = HttpRequest::post(format!(
            "{base}{}",
            "n".repeat(MAX_PLAN_URL_BYTES - base.len())
        ))
        .with_headers(
            (0..MAX_PLAN_HEADERS)
                .map(|n| {
                    let value = "v".repeat(MAX_PLAN_HEADER_BYTES / MAX_PLAN_HEADERS - 4);
                    (format!("X-{n:0>2}"), value)
                })
                .collect(),
        )
        .with_auth(Some(Auth::Bearer {
            secret: "token".into(),
        }));
        let mut requests = vec![request; MAX_PLAN_REQUESTS];
        requests[0].body = Some(vec![0xff; MAX_PLAN_BODY_BYTES]);
        r.plan = Some(PlanToSend::Requests {
            plan: ActionPlan::new("s".repeat(MAX_PLAN_TEXT_BYTES), requests)
                .with_details(vec!["d".repeat(MAX_PLAN_TEXT_BYTES); MAX_PLAN_DETAILS])
                .with_source_version(Some("v".repeat(MAX_SOURCE_VERSION_BYTES))),
        });
        r.run.plan_digest = Some(made_up_digest());
        r.run.outcome = Some(RunOutcome {
            message: Some("m".repeat(1024)),
            url: Some("u".repeat(4096)),
        });
        r.run.error = Some("e".repeat(1024));
        r.run.history = vec![
            RunStep {
                kind: StepKind::Proposed,
                at: at(1),
            };
            64
        ];
        // `{"text":"…"}`: 256 KiB of compact JSON.
        r.inputs = json!({"text": "x".repeat(256 * 1024 - r#"{"text":""}"#.len())});
        r
    }

    /// A run of a command with every member that has a bound at it.
    fn command_at_every_bound() -> RunRecord {
        let mut r = record("fixture", RunState::Proposed, at(2));
        r.run.plan = Some(RunPlan::Command {
            program: "work".into(),
            args: vec!["é".repeat(512); 64],
            cwd: "é".repeat(1024),
            hidden_characters: false,
        });
        // 64 arguments of 4 KiB: 256 KiB together; a folder of 4 KiB.
        r.plan = Some(PlanToSend::Command {
            program: "work".into(),
            args: vec!["a".repeat(MAX_COMMAND_LINE_BYTES / 64); 64],
            cwd: format!("/{}", "f".repeat(MAX_COMMAND_CWD_BYTES - 1)).into(),
        });
        r.run.plan_digest = Some(made_up_digest());
        r
    }

    fn shown_requests(
        r: &mut RunRecord,
    ) -> (&mut String, &mut Vec<String>, &mut Vec<PlannedRequest>) {
        let Some(RunPlan::Requests {
            summary,
            details,
            requests,
        }) = &mut r.run.plan
        else {
            panic!("a plan of requests")
        };
        (summary, details, requests)
    }

    fn shown_command(r: &mut RunRecord) -> (&mut Vec<String>, &mut String) {
        let Some(RunPlan::Command { args, cwd, .. }) = &mut r.run.plan else {
            panic!("a command")
        };
        (args, cwd)
    }

    fn to_send(r: &mut RunRecord) -> &mut ActionPlan {
        let Some(PlanToSend::Requests { plan }) = &mut r.plan else {
            panic!("a plan of requests")
        };
        plan
    }

    fn command_to_send(r: &mut RunRecord) -> (&mut Vec<String>, &mut PathBuf) {
        let Some(PlanToSend::Command { args, cwd, .. }) = &mut r.plan else {
            panic!("a command")
        };
        (args, cwd)
    }

    #[tokio::test]
    async fn a_run_over_a_bound_is_refused_and_one_at_its_bounds_is_kept_whole() {
        let store = Store::open_in_memory().await.unwrap();
        let requests = at_every_bound();
        let command = command_at_every_bound();
        store
            .insert_action_runs(&[requests.clone(), command.clone()])
            .await
            .unwrap();
        assert_eq!(
            store.action_run(requests.run.id).await.unwrap(),
            Some(requests.clone())
        );
        assert_eq!(
            store.action_run(command.run.id).await.unwrap(),
            Some(command.clone())
        );

        type Past = fn(&mut RunRecord);
        let past_a_bound: [(&RunRecord, &str, Past); 25] = [
            (&requests, "target id", |r| {
                r.run.target.as_mut().unwrap().id.push('i')
            }),
            (&requests, "target title", |r| {
                r.run.target.as_mut().unwrap().title.push('é')
            }),
            (&requests, "summary", |r| shown_requests(r).0.push('é')),
            (&requests, "details", |r| {
                shown_requests(r).1.push("one more".into())
            }),
            (&requests, "details", |r| shown_requests(r).1[19].push('é')),
            (&requests, "requests", |r| {
                let requests = shown_requests(r).2;
                requests.push(requests[0].clone());
            }),
            (&requests, "request host", |r| {
                shown_requests(r).2[9].host.push('h')
            }),
            (&requests, "request path", |r| {
                shown_requests(r).2[9].path.push('/')
            }),
            (&requests, "request headers", |r| {
                shown_requests(r).2[9]
                    .headers
                    .push(("Y".into(), "y".into()))
            }),
            (&requests, "request header names", |r| {
                shown_requests(r).2[9].headers[31].0.push('9')
            }),
            (&requests, "request header value", |r| {
                shown_requests(r).2[9].headers[31].1.push('é')
            }),
            (&requests, "request body", |r| {
                shown_requests(r).2[9].body.as_mut().unwrap().text.push('b')
            }),
            (&requests, "request credential header", |r| {
                let credential = shown_requests(r).2[9].credential.as_mut().unwrap();
                credential.header.push('c')
            }),
            (&requests, "outcome message", |r| {
                r.run
                    .outcome
                    .as_mut()
                    .unwrap()
                    .message
                    .as_mut()
                    .unwrap()
                    .push('m')
            }),
            (&requests, "outcome url", |r| {
                r.run
                    .outcome
                    .as_mut()
                    .unwrap()
                    .url
                    .as_mut()
                    .unwrap()
                    .push('u')
            }),
            (&requests, "error", |r| {
                r.run.error.as_mut().unwrap().push('e')
            }),
            (&requests, "history", |r| {
                r.run.history.push(r.run.history[0].clone())
            }),
            (
                &requests,
                "inputs",
                |r| r.inputs = json!({"text": format!("{}x", r.inputs["text"].as_str().unwrap())}),
            ),
            (&requests, "plan to send", |r| {
                to_send(r).requests[0].body.as_mut().unwrap().push(0xff)
            }),
            (&command, "arguments", |r| {
                shown_command(r).0.push("one more".into())
            }),
            (&command, "arguments", |r| shown_command(r).0[63].push('é')),
            (&command, "directory", |r| shown_command(r).1.push('é')),
            (&command, "command line", |r| {
                command_to_send(r).0.push("one more".into())
            }),
            (&command, "command line", |r| {
                command_to_send(r).0[63].push('a')
            }),
            (&command, "command folder", |r| {
                command_to_send(r).1.as_mut_os_string().push("f")
            }),
        ];
        for (at_bound, member, past) in past_a_bound {
            // Inserted beside a run within its bounds: neither is stored.
            let mut over = at_bound.clone();
            over.run.id = ActionRunId::new();
            past(&mut over);
            let within = record("fixture", RunState::Proposed, at(5));
            let refused = store.insert_action_runs(&[within.clone(), over]).await;
            assert!(
                matches!(&refused, Err(StoreError::OverBound(m)) if *m == member),
                "{member}: {refused:?}"
            );
            assert_eq!(store.action_run(within.run.id).await.unwrap(), None);
            // Saved over the run at its bounds: refused, the row as it was.
            let mut over = at_bound.clone();
            past(&mut over);
            let refused = store.save_action_run(&over).await;
            assert!(
                matches!(&refused, Err(StoreError::OverBound(m)) if *m == member),
                "{member}: {refused:?}"
            );
            assert_eq!(
                store.action_run(at_bound.run.id).await.unwrap().as_ref(),
                Some(at_bound)
            );
        }
        assert_eq!(list(&store, RunFilter::default()).await.len(), 2);
        assert_eq!(
            StoreError::OverBound("error").to_string(),
            "an action run's error is over its bound, so it is not stored"
        );
    }

    /// How the database would run the listing `filter` asks for, after
    /// `after` when one is given: each step's text, as `EXPLAIN QUERY PLAN`
    /// gives it.
    async fn how(
        store: &Store,
        filter: &RunFilter,
        after: Option<&(String, String)>,
    ) -> Vec<String> {
        listing_as("EXPLAIN QUERY PLAN SELECT", filter, after, 50)
            .build()
            .fetch_all(store.state.reader())
            .await
            .unwrap()
            .iter()
            .map(|row| row.get::<String, _>("detail"))
            .collect()
    }

    /// The migration's indexes serve every listing the daemon and the app
    /// ask for: none reads the whole table without an index, and each that
    /// names a plugin, a record, a batch, a state or "awaiting a decision"
    /// goes straight to its rows through the index made for it, with
    /// `before` as a range of that index and not a test of every row.
    #[tokio::test]
    async fn every_listing_is_served_by_an_index() {
        let store = Store::open_in_memory().await.unwrap();
        let none = RunFilter::default();
        let plugin = RunFilter {
            plugin: Some("fixture".into()),
            ..RunFilter::default()
        };
        let record = RunFilter {
            plugin: Some("fixture".into()),
            resource: Some("items".into()),
            target: Some("item-1".into()),
            ..RunFilter::default()
        };
        let batch = RunFilter {
            batch: Some(ActionBatchId::new()),
            ..RunFilter::default()
        };
        let state = RunFilter {
            state: Some(RunState::Done),
            ..RunFilter::default()
        };
        let awaiting = RunFilter {
            approved: Some(false),
            ..RunFilter::default()
        };
        let shapes: [(&str, &RunFilter, &[&str]); 6] = [
            ("no filter", &none, &["action_runs_order"]),
            ("plugin", &plugin, &["action_runs_plugin"]),
            ("a record", &record, &["action_runs_record"]),
            ("batch", &batch, &["action_runs_batch"]),
            ("state", &state, &["action_runs_state"]),
            // Either serves it: the open runs, or the two states it names.
            (
                "awaiting a decision",
                &awaiting,
                &["action_runs_open", "action_runs_state"],
            ),
        ];
        let place = (ts(at(3)), ActionRunId::new().to_string());
        for (what, filter, indexes) in shapes {
            for after in [None, Some(&place)] {
                let steps = how(&store, filter, after).await;
                let reads: Vec<&String> =
                    steps.iter().filter(|s| s.contains("action_runs")).collect();
                assert!(!reads.is_empty(), "{what}: {steps:?}");
                for read in reads {
                    assert!(
                        indexes
                            .iter()
                            .any(|index| read.contains(&format!("USING INDEX {index} "))
                                || read.ends_with(&format!("USING INDEX {index}"))),
                        "{what}, before {after:?}: {steps:?}"
                    );
                    // Only the listing with no filter and no `before` walks
                    // its index from the end; every other goes to a range.
                    let whole = *filter == none && after.is_none();
                    assert_eq!(read.starts_with("SCAN"), whole, "{what}: {steps:?}");
                    assert_eq!(read.starts_with("SEARCH"), !whole, "{what}: {steps:?}");
                }
            }
        }
        // `before` is a range of the order's index, on both its columns.
        let steps = how(&store, &none, Some(&place)).await;
        assert!(
            steps
                .iter()
                .any(|s| s.contains("(proposed_at,id)<(?,?)") || s.contains("proposed_at<?")),
            "{steps:?}"
        );
        // The sweep's read and the read of the open runs use the open runs'
        // index.
        for sql in [
            "SELECT id FROM action_runs WHERE open = 1 AND proposed_at <= ? \
             AND awaits_decision = 1 ORDER BY proposed_at, id",
            "SELECT id, run_json FROM action_runs WHERE open = 1 ORDER BY proposed_at, id",
        ] {
            let steps: Vec<String> =
                sqlx::query(sqlx::AssertSqlSafe(format!("EXPLAIN QUERY PLAN {sql}")))
                    .fetch_all(store.state.reader())
                    .await
                    .unwrap()
                    .iter()
                    .map(|row| row.get::<String, _>("detail"))
                    .collect();
            assert!(
                steps
                    .iter()
                    .any(|s| s.starts_with("SEARCH action_runs USING INDEX action_runs_open ")),
                "{steps:?}"
            );
        }
    }

    /// A listing can name a record whole: its plugin, its resource and its
    /// id. Two resources of one plugin can hold a record of the same id.
    #[tokio::test]
    async fn a_listing_names_a_record_by_its_resource_too() {
        let store = Store::open_in_memory().await.unwrap();
        let of_items = record("fixture", RunState::Proposed, at(0));
        let mut of_notes = record("fixture", RunState::Proposed, at(1));
        of_notes.run.resource = Some("notes".into());
        let mut of_none = record("fixture", RunState::Proposed, at(2));
        of_none.run.resource = None;
        of_none.run.target = None;
        store
            .insert_action_runs(&[of_items.clone(), of_notes.clone(), of_none.clone()])
            .await
            .unwrap();
        let by = |resource: Option<&str>, target: Option<&str>| RunFilter {
            plugin: Some("fixture".into()),
            resource: resource.map(str::to_owned),
            target: target.map(str::to_owned),
            ..RunFilter::default()
        };
        assert_eq!(
            list(&store, by(Some("items"), Some("item-1"))).await,
            [of_items.run.id]
        );
        assert_eq!(
            list(&store, by(Some("notes"), Some("item-1"))).await,
            [of_notes.run.id]
        );
        assert_eq!(
            list(&store, by(Some("notes"), None)).await,
            [of_notes.run.id]
        );
        assert_eq!(
            list(&store, by(None, Some("item-1"))).await,
            [of_notes.run.id, of_items.run.id]
        );
        assert_eq!(list(&store, by(Some("other"), Some("item-1"))).await, []);
    }

    /// The sweep's read: the ids of the open runs that await a decision,
    /// proposed at the moment named or earlier, oldest first.
    #[tokio::test]
    async fn the_runs_awaiting_since_a_moment_are_read_by_id_alone() {
        let store = Store::open_in_memory().await.unwrap();
        let old = record("fixture", RunState::Proposed, at(0));
        let at_it = record("fixture", RunState::Proposed, at(2));
        let newer = record("fixture", RunState::Proposed, at(3));
        // Approved and waiting for a place: open, awaiting no decision.
        let mut approved = record("fixture", RunState::Proposed, at(1));
        approved.run.awaits_decision = false;
        approved.run.approved_at = Some(at(1));
        approved.run.approved_by = Some(Actor::User);
        let approved_id = approved.run.id;
        let ended = record("fixture", RunState::Cancelled, at(0));
        let mut conflict = record("fixture", RunState::Conflict, at(1));
        conflict.run.awaits_decision = true;
        store
            .insert_action_runs(&[
                newer.clone(),
                at_it.clone(),
                old.clone(),
                approved,
                ended,
                conflict.clone(),
            ])
            .await
            .unwrap();
        assert_eq!(
            store.action_runs_awaiting_since(at(2)).await.unwrap(),
            [old.run.id, conflict.run.id, at_it.run.id]
        );
        assert_eq!(
            store.action_runs_awaiting_since(at(0)).await.unwrap(),
            [old.run.id]
        );
        // In flight: approved and waiting for a place, or running.
        let mut going = record("fixture", RunState::Running, at(4));
        going.run.approved_at = Some(at(4));
        going.run.approved_by = Some(Actor::User);
        store.insert_action_runs(&[going.clone()]).await.unwrap();
        assert_eq!(
            store.action_runs_in_flight().await.unwrap(),
            [approved_id, going.run.id]
        );
        // A row whose id is no id is left out, as an unreadable row is.
        sqlx::query("UPDATE action_runs SET id = 'not-an-id' WHERE id = ?")
            .bind(old.run.id.to_string())
            .execute(store.state.writer())
            .await
            .unwrap();
        assert_eq!(
            store.action_runs_awaiting_since(at(1)).await.unwrap(),
            [conflict.run.id]
        );
    }

    /// A row whose record is over a bound (written by a build with larger
    /// bounds, or by hand) could never be saved again, so never changed or
    /// ended: it is unreadable, like a row that does not parse.
    #[tokio::test]
    async fn a_stored_record_over_a_bound_is_unreadable() {
        let store = Store::open_in_memory().await.unwrap();
        let kept = record("fixture", RunState::Proposed, at(0));
        let over = record("fixture", RunState::Proposed, at(1));
        store
            .insert_action_runs(&[kept.clone(), over.clone()])
            .await
            .unwrap();
        let mut past = over.clone();
        past.run.error = Some("e".repeat(MAX_MESSAGE_BYTES + 1));
        assert_eq!(past.over_bound(), Some("error"));
        sqlx::query("UPDATE action_runs SET run_json = ? WHERE id = ?")
            .bind(serde_json::to_string(&past).unwrap())
            .bind(over.run.id.to_string())
            .execute(store.state.writer())
            .await
            .unwrap();
        assert_eq!(store.action_run(over.run.id).await.unwrap(), None);
        assert_eq!(list(&store, RunFilter::default()).await, [kept.run.id]);
        assert_eq!(ids(&store.open_action_runs().await.unwrap()), [kept.run.id]);
    }

    /// A store on a file of its own folder.
    async fn on_disk() -> (tempfile::TempDir, Store) {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(&dir.path().join("state.db")).await.unwrap();
        (dir, store)
    }

    /// `PRAGMA synchronous`, `PRAGMA fullfsync` and `PRAGMA
    /// checkpoint_fullfsync` as `conn` has them.
    async fn safety(conn: &mut sqlx::SqliteConnection) -> (i64, i64, i64) {
        let mut read = Vec::new();
        for pragma in [
            "PRAGMA synchronous",
            "PRAGMA fullfsync",
            "PRAGMA checkpoint_fullfsync",
        ] {
            let value: i64 = sqlx::query_scalar(pragma)
                .fetch_one(&mut *conn)
                .await
                .unwrap();
            read.push(value);
        }
        (read[0], read[1], read[2])
    }

    /// The writers sync a checkpoint fully (`checkpoint_fullfsync`, both the
    /// state's and the cache's), and a flushed save switches the state's
    /// writer to `FULL` and `fullfsync` and back.
    #[tokio::test]
    async fn the_flushed_pragmas_are_full_and_fullfsync_and_set_back() {
        let (_dir, store) = on_disk().await;
        let mut cache = store.cache.writer().acquire().await.unwrap();
        assert_eq!(
            safety(&mut cache).await,
            (1, 0, 1),
            "the cache's writer: NORMAL, OFF, ON"
        );
        drop(cache);
        let mut conn = store.state.writer().acquire().await.unwrap();
        assert_eq!(
            safety(&mut conn).await,
            (1, 0, 1),
            "the store's own: NORMAL, OFF, ON"
        );
        set_all(&mut conn, FLUSHED).await.unwrap();
        assert_eq!(safety(&mut conn).await, (2, 1, 1), "FULL, ON, ON");
        set_all(&mut conn, NOT_FLUSHED).await.unwrap();
        assert_eq!(safety(&mut conn).await, (1, 0, 1));
    }

    /// A flushed save dropped after the writer was switched (the runtime
    /// shutting down) must not hand the pool a writer that still flushes
    /// every commit.
    #[tokio::test]
    async fn a_flushed_save_dropped_after_the_switch_leaves_no_flushing_writer() {
        let (_dir, store) = on_disk().await;
        let run = record("fixture", RunState::Running, at(1));
        store
            .insert_action_runs(std::slice::from_ref(&run))
            .await
            .unwrap();
        // The save signals once the writer is switched, waits there, and is
        // dropped only after the signal.
        let deadline = std::time::Duration::from_secs(30);
        let (switched, signal) = tokio::sync::oneshot::channel();
        let mut save = Box::pin(store.save_flushed_after(&run, async move {
            let _ = switched.send(());
            std::future::pending::<()>().await;
        }));
        tokio::select! {
            _ = &mut save => panic!("the save was meant to wait"),
            got = tokio::time::timeout(deadline, signal) => {
                assert!(matches!(got, Ok(Ok(()))), "the switch was never signalled");
            }
        }
        drop(save);
        let mut conn = tokio::time::timeout(deadline, store.state.writer().acquire())
            .await
            .expect("the writer came back to the pool")
            .unwrap();
        assert_eq!(
            safety(&mut conn).await,
            (1, 0, 1),
            "the next writer is the store's own, not FULL and ON"
        );
    }

    #[tokio::test]
    async fn a_flushed_save_is_saved_and_leaves_the_writer_as_the_store_set_it() {
        let (_dir, store) = on_disk().await;
        let run = record("fixture", RunState::Proposed, at(1));
        store
            .insert_action_runs(std::slice::from_ref(&run))
            .await
            .unwrap();
        let mut sent = run.clone();
        sent.run.state = RunState::Running;
        sent.run.requests_sent = 1;
        store.save_action_run_flushed(&sent).await.unwrap();
        assert_eq!(store.action_run(run.run.id).await.unwrap(), Some(sent));
        let mut conn = store.state.writer().acquire().await.unwrap();
        assert_eq!(safety(&mut conn).await, (1, 0, 1));
        drop(conn);
        // A run with no row: a conflict, as for `save_action_run`, and the
        // writer is set back all the same.
        let unknown = record("fixture", RunState::Proposed, at(2));
        assert!(matches!(
            store.save_action_run_flushed(&unknown).await,
            Err(StoreError::Conflict(_))
        ));
        let mut conn = store.state.writer().acquire().await.unwrap();
        assert_eq!(safety(&mut conn).await, (1, 0, 1));
    }
}
