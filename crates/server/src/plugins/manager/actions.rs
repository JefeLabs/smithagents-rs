//! The runs of plugin actions: starting them (each target planned, shown
//! with the digest of what it shows and would send, stored and announced),
//! reading them, approving one or several of a batch by naming those
//! digests, carrying an approved run out ([`carry`]), and cancelling one
//! that has not started. An action is fulfilled by the plugin's code or by
//! one of its commands ([`command`]); a local action's run, always a
//! command's, is approved as it is proposed and carried out at once.
//!
//! Two guards keep runs from being changed twice at once, since the store
//! decides nothing about that (its save is last-writer-wins):
//!
//! - the claims: an open run holds its (plugin, action, resource, record),
//!   so a second start on it is refused. A start claims every record it
//!   names before it plans any, all or none, and gives back the claim of
//!   each run that ended, and all of them when it fails;
//! - `transitions`: one change at a time. Every read-change-save of a stored
//!   run holds it, and so does storing and announcing a start's runs, so
//!   that their events come out in the order the runs changed. It is never
//!   held across a call into a plugin, a request or a command.
//!
//! Every public call that changes a run runs on a task of its own
//! ([`detached`]), as a call into a plugin is never cancelled: a caller
//! that gives up changes nothing, and never leaves a plugin's call, a
//! claim or a stored run half done.
//!
//! What time and the daemon's own life do to runs, at its start, once a
//! minute and when it stops, is [`life`]'s.

mod carry;
mod command;
pub(super) mod life;
mod plan;

use std::collections::HashMap;
use std::future::Future;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use chrono::{DateTime, Utc};
use futures::StreamExt;
use smithagents_core::action::{
    ActionBatch, ActionRun, Actor, RunApproval, RunFilter, RunPlan, RunState, RunStep, RunTarget,
    StartRunsRequest, StepKind, MAX_HISTORY, MAX_LINE_CHARS,
};
use smithagents_core::event::EventKind;
use smithagents_core::ids::{ActionBatchId, ActionRunId};
use smithagents_core::plugin::ResourceItem;
use smithagents_plugin_protocol::text::line;
use smithagents_plugin_protocol::{ActionDecl, Effect};
use tokio::sync::{watch, Mutex as AsyncMutex, Notify, OwnedMutexGuard, Semaphore};
use tokio::task::JoinHandle;

use self::plan::Planned;
use super::{clean_message, Inner, Managed, ManagerError, PluginManager};
use crate::store::{PlanToSend, RunRecord};

/// Runs of one plugin carried out at once: its places.
const PLACES: usize = 4;
/// Targets of one start planned at once.
const PLANNED_AT_ONCE: usize = 4;
/// The most runs one batch has: a selection's most records.
const MAX_BATCH: u32 = smithagents_plugin_protocol::MAX_SELECTION as u32;

/// What an open run holds: its plugin, action, resource and record (none
/// for an action that applies to no record).
type ClaimKey = (String, String, Option<String>, Option<String>);

/// Per-run async lock table replacing the global transitions mutex.
#[derive(Default)]
pub(super) struct IdLocks(Mutex<HashMap<ActionRunId, Arc<AsyncMutex<()>>>>);

impl IdLocks {
    /// Acquires the per-run lock for `id`.
    pub(super) async fn lock(&self, id: ActionRunId) -> IdGuard<'_> {
        let lock = Arc::clone(
            self.0
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .entry(id)
                .or_default(),
        );
        let mut guard = IdGuard {
            locks: self,
            id,
            lock: Arc::clone(&lock),
            held: None,
        };
        guard.held = Some(lock.lock_owned().await);
        guard
    }

    /// Acquires per-run locks for all `ids` in ascending order to prevent
    /// deadlocks across concurrent batch operations.
    pub(super) async fn lock_all(
        &self,
        ids: impl IntoIterator<Item = ActionRunId>,
    ) -> Vec<IdGuard<'_>> {
        let mut sorted: Vec<ActionRunId> = ids.into_iter().collect();
        sorted.sort_unstable_by_key(|id| id.0);
        sorted.dedup();
        let mut guards = Vec::with_capacity(sorted.len());
        for id in sorted {
            guards.push(self.lock(id).await);
        }
        guards
    }
}

pub(super) struct IdGuard<'a> {
    locks: &'a IdLocks,
    id: ActionRunId,
    lock: Arc<AsyncMutex<()>>,
    held: Option<OwnedMutexGuard<()>>,
}

impl Drop for IdGuard<'_> {
    fn drop(&mut self) {
        self.held.take();
        let mut map = self.locks.0.lock().unwrap_or_else(PoisonError::into_inner);
        if Arc::strong_count(&self.lock) == 2 {
            map.remove(&self.id);
        }
    }
}

/// The manager's state for the runs of plugin actions.
pub(super) struct ActionsState {
    /// The run that holds each claim: an open run, or one a start is
    /// planning. Never held across an `.await`.
    claims: Mutex<HashMap<ClaimKey, ActionRunId>>,
    /// Each plugin's places, by plugin id: four runs of a plugin are
    /// carried out at once, the others wait, first come first served.
    places: HashMap<String, Arc<Semaphore>>,
    /// Runs approved and not ended: waiting for a place or running. Raised
    /// as a run is approved, by a guard that lowers it once, whatever ends
    /// the run ([`carry::carry_out_detached`]).
    busy: watch::Sender<usize>,
    /// The runs some task is carrying out, or is to, each with how many
    /// tasks hold it: from its approval until its task has ended, however
    /// it ended ([`carry::Busy`]). One run can have two holders for a
    /// moment: a conflict approved again gets a new task while the guard
    /// of the task that made it a conflict has not yet dropped. So the
    /// holders are counted, and a run is carried while any task holds it.
    /// An open run in flight that is not among them has no task behind it,
    /// and the sweep ends it ([`life::sweep`]). Never held across an
    /// `.await`.
    carried: Mutex<HashMap<ActionRunId, usize>>,
    /// Runs that hold one of their plugin's places: `running`, or a moment
    /// from it or from stopping as they are. What a shutdown waits for
    /// ([`life::wait_for_running`]); a run approved and waiting for a place
    /// is not counted.
    running: watch::Sender<usize>,
    /// Per-run transition locks (`IdLocks<ActionRunId>`).
    transitions: IdLocks,
    /// The folder an action's command runs in when its binding gives no
    /// absolute one: the daemon's home, or `/`.
    home: PathBuf,
    /// The sweep's task, once a minute ([`life::start_sweeping`]), until a
    /// shutdown takes it.
    sweeper: Mutex<Option<JoinHandle<()>>>,
    /// Tells the sweep's task to end.
    sweep_stop: Arc<Notify>,
}

impl ActionsState {
    /// Four places for each of `plugins`, and `home` (`/` when none) for
    /// the commands. No record is held yet: the open runs' claims are made
    /// only after the daemon's start has ended what the last daemon left
    /// ([`life::start`]).
    pub(super) fn new<'a>(
        plugins: impl IntoIterator<Item = &'a String>,
        home: Option<PathBuf>,
    ) -> ActionsState {
        ActionsState {
            claims: Mutex::new(HashMap::new()),
            places: plugins
                .into_iter()
                .map(|id| (id.clone(), Arc::new(Semaphore::new(PLACES))))
                .collect(),
            busy: watch::channel(0).0,
            carried: Mutex::new(HashMap::new()),
            running: watch::channel(0).0,
            transitions: IdLocks::default(),
            home: home.unwrap_or_else(|| PathBuf::from("/")),
            sweeper: Mutex::new(None),
            sweep_stop: Arc::new(Notify::new()),
        }
    }

    /// A claim for each of the `open` runs the store holds, as each held
    /// its record before the daemon stopped.
    fn hold(&self, open: &[RunRecord]) {
        self.claims().extend(
            open.iter()
                .map(|record| (claim_key(&record.run), record.run.id)),
        );
    }

    fn claims(&self) -> MutexGuard<'_, HashMap<ClaimKey, ActionRunId>> {
        // No code holding the lock leaves the map inconsistent if it panics.
        self.claims.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Claims each key for its run, all of them or none: `ActionInProgress`
    /// when a run holds any of them already.
    fn claim(&self, wanted: Vec<(ClaimKey, ActionRunId)>) -> Result<Claims<'_>, ManagerError> {
        let mut claims = self.claims();
        if wanted.iter().any(|(key, _)| claims.contains_key(key)) {
            return Err(ManagerError::ActionInProgress);
        }
        claims.extend(wanted.iter().cloned());
        Ok(Claims {
            state: self,
            held: wanted,
        })
    }

    fn carried(&self) -> MutexGuard<'_, HashMap<ActionRunId, usize>> {
        // No code holding the lock leaves the map inconsistent if it panics.
        self.carried.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// One more task holds `run` ([`carry::Busy`]).
    fn hold_carried(&self, run: ActionRunId) {
        *self.carried().entry(run).or_insert(0) += 1;
    }

    /// One task fewer holds `run`: it is carried no longer once none does.
    fn let_go_carried(&self, run: ActionRunId) {
        let mut carried = self.carried();
        if let Some(holders) = carried.get_mut(&run) {
            *holders -= 1;
            if *holders == 0 {
                carried.remove(&run);
            }
        }
    }

    /// Whether a task is carrying `run` out, or is to.
    fn is_carried(&self, run: ActionRunId) -> bool {
        self.carried().contains_key(&run)
    }

    /// Gives back the claim `run` holds, if it holds one.
    fn release(&self, run: &ActionRun) {
        let key = claim_key(run);
        let mut claims = self.claims();
        if claims.get(&key) == Some(&run.id) {
            claims.remove(&key);
        }
    }
}

/// The claims one start took. Dropping it gives back every one not kept,
/// so a start that fails, or is dropped half way, holds nothing.
struct Claims<'a> {
    state: &'a ActionsState,
    held: Vec<(ClaimKey, ActionRunId)>,
}

impl Claims<'_> {
    /// Keeps `run`'s claim past the start: the run is open.
    fn keep(&mut self, run: ActionRunId) {
        self.held.retain(|(_, id)| *id != run);
    }
}

impl Drop for Claims<'_> {
    fn drop(&mut self) {
        let mut claims = self.state.claims();
        for (key, run) in self.held.drain(..) {
            if claims.get(&key) == Some(&run) {
                claims.remove(&key);
            }
        }
    }
}

fn claim_key(run: &ActionRun) -> ClaimKey {
    (
        run.plugin_id.clone(),
        run.action.clone(),
        run.resource.clone(),
        run.target.as_ref().map(|target| target.id.clone()),
    )
}

impl PluginManager {
    /// Starts the action `action` of the plugin `id` on the records `req`
    /// names, a run each (one run for an action that applies to no record),
    /// and answers them in the order named.
    ///
    /// Refused before anything is planned or stored, in this order: the
    /// plugin (`UnknownPlugin`) and the action (`UnknownAction`); the plugin
    /// usable as for a sync (`Disabled`) and its settings valid
    /// (`InvalidSettings`); the records and the resource for the action's
    /// scope (`InvalidTargets`); the inputs (`InvalidInputs`); each record
    /// stored (`UnknownRecord`); no open run of the action on any of them
    /// (`ActionInProgress`), each claimed at once, all or none.
    ///
    /// Then each target is planned, four at a time; before each, the plugin
    /// is asked about again, and once it was turned off or stopped the
    /// targets not yet planned are `failed` with why, the plugin called no
    /// further. A remote run with a plan
    /// is `proposed` and awaits a decision, with the plan as shown and its
    /// digest; a local run with a plan (a command line) is `proposed` and
    /// approved in the same moment, since pressing it is the decision; a
    /// first plan that fails is `refused` or `failed` at once, and gives its
    /// record back. The runs are stored in one transaction, then announced,
    /// an `action_run_updated` each. Nothing is sent; each local run is
    /// then carried out as an approved run is, once one of its plugin's four
    /// places is free.
    ///
    /// It runs detached: a caller that gives up leaves the start to finish,
    /// its runs stored and its records held as if it had waited. While it
    /// plans it is counted busy ([`Self::busy_runs`]).
    pub async fn start_runs(
        &self,
        id: &str,
        action: &str,
        req: StartRunsRequest,
    ) -> Result<ActionBatch, ManagerError> {
        let (id, action) = (id.to_owned(), action.to_owned());
        detached(&self.inner, move |inner| async move {
            inner.start_runs(&id, &action, req).await
        })
        .await
    }

    /// Cancels `run`, which must not have started: `UnknownRun`, or
    /// `NotCancellable` unless it is open and not running
    /// ([`ActionRun::cancellable`]). It becomes `cancelled` with no error,
    /// gives its record back, and is announced. Nothing is sent. It runs
    /// detached, as a start does.
    pub async fn cancel_run(&self, run: ActionRunId) -> Result<ActionRun, ManagerError> {
        detached(&self.inner, move |inner| async move {
            let _one_change = inner.actions.transitions.lock(run).await;
            let mut record = inner
                .store
                .action_run(run)
                .await?
                .ok_or(ManagerError::UnknownRun)?;
            if !record.run.cancellable() {
                return Err(ManagerError::NotCancellable);
            }
            inner.cancel(&mut record).await?;
            Ok(record.run)
        })
        .await
    }

    /// Cancels each run of `batch` that has not started, as
    /// [`Self::cancel_run`] does, and leaves the others as they are:
    /// `UnknownBatch` when no run is of it. The answer is every run of the
    /// batch in the listing's order (newest proposal first), not the order
    /// its records were named in. It runs detached, as a start does.
    pub async fn cancel_batch(&self, batch: ActionBatchId) -> Result<ActionBatch, ManagerError> {
        detached(&self.inner, move |inner| async move {
            let initial = inner.batch_runs(batch).await?;
            if initial.is_empty() {
                return Err(ManagerError::UnknownBatch);
            }
            let _locks = inner
                .actions
                .transitions
                .lock_all(initial.iter().map(|r| r.run.id))
                .await;
            let mut records = inner.batch_runs(batch).await?;
            if records.is_empty() {
                return Err(ManagerError::UnknownBatch);
            }
            for record in &mut records {
                if record.run.cancellable() {
                    inner.cancel(record).await?;
                }
            }
            Ok(ActionBatch {
                id: batch,
                runs: records.into_iter().map(|record| record.run).collect(),
            })
        })
        .await
    }

    /// The runs `filter` asks for, by the store's rule, without their
    /// inputs: newest proposal first, at most 200 a page. A page can be
    /// short while runs remain, so a client pages on with `before` the last
    /// run returned until a page comes back empty.
    ///
    /// `UnknownRun` when `filter.before` names no run.
    pub async fn action_runs(&self, filter: &RunFilter) -> Result<Vec<ActionRun>, ManagerError> {
        let records = self
            .inner
            .store
            .action_runs(filter)
            .await?
            .ok_or(ManagerError::UnknownRun)?;
        Ok(records
            .into_iter()
            .map(|record| ActionRun {
                inputs: None,
                ..record.run
            })
            .collect())
    }

    /// With its inputs.
    pub async fn action_run(&self, run: ActionRunId) -> Result<ActionRun, ManagerError> {
        let record = self
            .inner
            .store
            .action_run(run)
            .await?
            .ok_or(ManagerError::UnknownRun)?;
        Ok(ActionRun {
            inputs: Some(record.inputs),
            ..record.run
        })
    }

    /// Approves `run`, naming `plan_digest`, the digest of the plan its
    /// approver was shown, and carries it out once one of its plugin's four
    /// places is free ([`carry::carry_out_detached`]).
    ///
    /// Refused, in this order, with nothing approved: no such run
    /// (`UnknownRun`); a run that does not await a decision
    /// (`NotApprovable`, [`ActionRun::approvable`]); a run that has awaited
    /// one for 24 hours, which is cancelled there as the sweep would cancel
    /// it (`NotApprovable`, [`life::expired`]); a digest that is missing or
    /// is not the run's plan's (`PlanChanged`); its plugin not usable as
    /// for a sync (`Disabled`). The approval is recorded, saved
    /// and announced, and the answer is the run as it then is: `proposed`,
    /// approved, waiting for a place, a conflict approved again included.
    ///
    /// The whole of it is one change under `transitions`, so of two
    /// approvals of one run one wins and the other is `NotApprovable`. It
    /// runs detached, as a start does.
    pub async fn approve_run(
        &self,
        run: ActionRunId,
        plan_digest: Option<&str>,
    ) -> Result<ActionRun, ManagerError> {
        let plan_digest = plan_digest.map(str::to_owned);
        detached(&self.inner, move |inner| async move {
            let _one_change = inner.actions.transitions.lock(run).await;
            let mut record = inner
                .store
                .action_run(run)
                .await?
                .ok_or(ManagerError::UnknownRun)?;
            inner
                .may_approve(&mut record, plan_digest.as_deref())
                .await?;
            record_approval(&mut record.run, inner.now());
            inner.store.save_action_run(&record).await?;
            carry_approved(&inner, &record.run);
            Ok(record.run)
        })
        .await
    }

    /// Approves the runs of `batch` that `runs` names, each with the digest
    /// of the plan its approver was shown, and no other: all of them or
    /// none.
    ///
    /// Refused with `BadApprovals` when `runs` names none (`name each run
    /// to approve with its plan's digest`) or names a run of another batch
    /// (`a run named is not of this batch`), `UnknownBatch` when no run is
    /// of `batch`; then each run named is checked as
    /// [`Self::approve_run`] checks one, in the order named (a run named
    /// twice is refused at its second naming, `NotApprovable`, as an
    /// approval of it would be after the first), and the first refusal is
    /// the answer. A run of the batch not named is never
    /// approved, a conflict included. The approvals are saved together,
    /// announced and carried out in the order named; the answer is every
    /// run of the batch after, in the listing's order. It runs detached.
    pub async fn approve_batch(
        &self,
        batch: ActionBatchId,
        runs: &[RunApproval],
    ) -> Result<ActionBatch, ManagerError> {
        let named = runs.to_vec();
        detached(&self.inner, move |inner| async move {
            if named.is_empty() {
                return Err(ManagerError::BadApprovals(NAME_EACH_RUN));
            }
            let initial = inner.batch_runs(batch).await?;
            if initial.is_empty() {
                return Err(ManagerError::UnknownBatch);
            }
            let _locks = inner
                .actions
                .transitions
                .lock_all(initial.iter().map(|r| r.run.id))
                .await;
            let mut records = inner.batch_runs(batch).await?;
            if records.is_empty() {
                return Err(ManagerError::UnknownBatch);
            }
            let chosen = named
                .iter()
                .map(|approval| {
                    records
                        .iter()
                        .position(|record| record.run.id == approval.id)
                        .ok_or(ManagerError::BadApprovals(NOT_OF_THIS_BATCH))
                })
                .collect::<Result<Vec<usize>, _>>()?;
            for (k, (approval, &i)) in named.iter().zip(&chosen).enumerate() {
                if chosen[..k].contains(&i) {
                    return Err(ManagerError::NotApprovable);
                }
                inner
                    .may_approve(&mut records[i], Some(&approval.plan_digest))
                    .await?;
            }
            let now = inner.now();
            for &i in &chosen {
                record_approval(&mut records[i].run, now);
            }
            let approved: Vec<RunRecord> = chosen.iter().map(|&i| records[i].clone()).collect();
            inner.store.save_action_runs(&approved).await?;
            for record in &approved {
                carry_approved(&inner, &record.run);
            }
            Ok(ActionBatch {
                id: batch,
                runs: records.into_iter().map(|record| record.run).collect(),
            })
        })
        .await
    }

    /// Runs approved and not ended (waiting for a place or running), and
    /// starts still planning their runs: what the daemon must not exit
    /// under while it is idle.
    pub fn busy_runs(&self) -> usize {
        *self.inner.actions.busy.borrow()
    }

    /// Until [`Self::busy_runs`] is 0: every run approved so far has ended,
    /// or stopped as it was, and no start is planning.
    ///
    /// # Panics
    ///
    /// After 30 seconds, naming how many are still busy, so that a run
    /// that never ends fails a test rather than hangs it.
    #[cfg(feature = "test-util")]
    pub async fn settle_runs(&self) {
        let mut busy = self.inner.actions.busy.subscribe();
        let settled = tokio::time::timeout(
            std::time::Duration::from_secs(30),
            busy.wait_for(|n| *n == 0),
        )
        .await;
        assert!(
            settled.is_ok(),
            "{} action runs still busy after 30 seconds",
            self.busy_runs()
        );
    }

    /// The sweep, now, at the manager's wall clock: each run that has
    /// awaited a decision for 24 hours is cancelled, and each run in flight
    /// that no task carries is ended ([`life::sweep`]). It runs detached,
    /// as a start does.
    ///
    /// # Panics
    ///
    /// When the sweep panicked.
    #[cfg(feature = "test-util")]
    pub async fn expire_runs_now(&self) {
        let swept = detached(&self.inner, |inner| async move {
            life::sweep(&inner).await;
            Ok(())
        })
        .await;
        assert!(swept.is_ok(), "the sweep panicked");
    }
}

/// A batch's approval that names no run.
const NAME_EACH_RUN: &str = "name each run to approve with its plan's digest";
/// A batch's approval that names a run of another batch.
const NOT_OF_THIS_BATCH: &str = "a run named is not of this batch";

/// Whether `given` names the plan whose digest is `stored`: both in a
/// digest's form, 64 lower-case hex digits, and the same text. Anything
/// else, none given included, names another plan.
fn names_the_plan(given: Option<&str>, stored: Option<&str>) -> bool {
    let is_digest =
        |d: &str| d.len() == 64 && d.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
    matches!((given, stored), (Some(given), Some(stored)) if is_digest(given) && is_digest(stored) && given == stored)
}

/// Records the user's approval on `run` at `at`: approved, awaiting no
/// decision, and `proposed` again when it was a conflict, so that it waits
/// for a place as any approved run does; a conflict's sentence no longer
/// holds.
fn record_approval(run: &mut ActionRun, at: DateTime<Utc>) {
    run.state = RunState::Proposed;
    run.awaits_decision = false;
    run.approved_by = Some(Actor::User);
    run.approved_at = Some(at);
    run.error = None;
    step(run, StepKind::Approved, at);
}

/// Announces `run`, approved and saved, and carries it out on a task of its
/// own, counted busy until it ends ([`carry::carry_out_detached`]). The
/// caller holds `transitions`.
fn carry_approved(inner: &Arc<Inner>, run: &ActionRun) {
    tracing::info!(run_id = %run.id, plugin = %run.plugin_id, action = %run.action, state = run.state.name(), "an action run was approved");
    inner.bus.publish(EventKind::ActionRunUpdated(run.clone()));
    carry::carry_out_detached(inner, run.id);
}

/// Runs `work` on a task of its own, given the manager, and answers what
/// it answers: a caller that gives up drops only its wait, and `work` goes
/// on to its end, so no call into a plugin is dropped and no change is cut
/// between what it changes and what it saves. A panic in `work` is
/// answered as [`ManagerError::Panicked`], which a route answers 500
/// `internal` as it answers a panic of its own detached work; it is logged
/// here without its text, which can hold anything the task held.
async fn detached<T, F>(
    inner: &Arc<Inner>,
    work: impl FnOnce(Arc<Inner>) -> F,
) -> Result<T, ManagerError>
where
    T: Send + 'static,
    F: Future<Output = Result<T, ManagerError>> + Send + 'static,
{
    on_a_task_of_its_own(work(Arc::clone(inner))).await
}

/// [`detached`]'s task: `work` run on a task of its own to its end, and a
/// panic of it answered as [`ManagerError::Panicked`].
async fn on_a_task_of_its_own<T, F>(work: F) -> Result<T, ManagerError>
where
    T: Send + 'static,
    F: Future<Output = Result<T, ManagerError>> + Send + 'static,
{
    match tokio::spawn(work).await {
        Ok(answer) => answer,
        Err(e) if e.is_panic() => {
            tracing::error!("a task changing an action run panicked");
            Err(ManagerError::Panicked)
        }
        // Only a runtime that shuts down cancels the task, and it drops
        // this caller with it: there is nothing to answer.
        Err(_) => std::future::pending().await,
    }
}

impl Inner {
    /// [`PluginManager::start_runs`], on its own task.
    async fn start_runs(
        self: &Arc<Self>,
        id: &str,
        action: &str,
        req: StartRunsRequest,
    ) -> Result<ActionBatch, ManagerError> {
        let inner = self;
        // Counted busy for its whole length: planning fifty records against
        // a slow service can outlast the daemon's idle time, and a daemon
        // that exited under it would answer a broken connection.
        let _planning = carry::Busy::planning(Arc::clone(inner));
        let plugin = inner.plugin(id)?;
        let decl = plugin
            .manifest
            .action(action)
            .ok_or(ManagerError::UnknownAction)?;
        let start = plan::check_start(inner, plugin, decl, &req).await?;
        let batch = ActionBatchId::new();
        let runs: Vec<ActionRunId> = start.targets.iter().map(|_| ActionRunId::new()).collect();
        let mut claims = inner.actions.claim(
            start
                .targets
                .iter()
                .zip(&runs)
                .map(|(target, run)| {
                    let key = (
                        plugin.id.clone(),
                        decl.id.clone(),
                        start.resource.clone(),
                        target.as_ref().map(|item| item.id.clone()),
                    );
                    (key, *run)
                })
                .collect(),
        )?;
        // Each plan's future is made here and run only as `buffered` polls
        // it, four at a time, its answer kept in the order of the targets.
        let plans: Vec<_> = start
            .targets
            .iter()
            .map(|target| {
                let (start, target) = (&start, target.as_ref());
                async move {
                    // Asked before each target's plan, as a sync asks
                    // between pages: a plugin turned off or stopped while
                    // the start plans is called no further, and the runs
                    // not yet planned fail with why.
                    if let Some(why) = inner.why_unusable(plugin) {
                        return Planned::Failed(why.sentence_for(decl.command.is_some()));
                    }
                    plan::plan_target(
                        inner,
                        plugin,
                        decl,
                        start.resource.as_deref(),
                        target,
                        &start.inputs,
                        &start.settings,
                    )
                    .await
                }
            })
            .collect();
        let planned: Vec<Planned> = futures::stream::iter(plans)
            .buffered(PLANNED_AT_ONCE)
            .collect()
            .await;
        let now = inner.now();
        let records: Vec<RunRecord> = start
            .targets
            .iter()
            .zip(runs)
            .zip(planned)
            .map(|((target, run), planned)| {
                let new = NewRun {
                    id: run,
                    batch,
                    decl,
                    plugin: &plugin.id,
                    resource: start.resource.as_deref(),
                    target: target.as_ref(),
                    inputs: &start.inputs,
                    at: now,
                };
                within_bounds(new_record(new, planned), now)
            })
            .collect();

        let _locks = inner
            .actions
            .transitions
            .lock_all(records.iter().map(|r| r.run.id))
            .await;
        // On an error the claims are all given back as `claims` drops.
        inner.store.insert_action_runs(&records).await?;
        for record in &records {
            let run = &record.run;
            if run.is_open() {
                claims.keep(run.id);
            }
            tracing::info!(run_id = %run.id, plugin = %run.plugin_id, action = %run.action, state = run.state.name(), "an action run was started");
            inner.bus.publish(EventKind::ActionRunUpdated(run.clone()));
        }
        drop(claims);
        // A local run, approved as it was proposed, goes on at once.
        for record in &records {
            if record.run.state == RunState::Proposed && record.run.approved_at.is_some() {
                carry::carry_out_detached(inner, record.run.id);
            }
        }
        Ok(ActionBatch {
            id: batch,
            runs: records.into_iter().map(|record| record.run).collect(),
        })
    }

    /// Whether `record`'s run may be approved naming `plan_digest`, in this
    /// order: it awaits a decision (`NotApprovable`), it has not awaited
    /// one for 24 hours by the manager's wall clock (`NotApprovable`), the
    /// digest is its plan's (`PlanChanged`), and its plugin is usable
    /// (`Disabled`). A run that has awaited a decision for 24 hours is
    /// expired here, as the sweep would expire it ([`life::expire`]),
    /// whether or not the sweep has come to it. The caller holds
    /// `transitions` and read `record` under it.
    async fn may_approve(
        &self,
        record: &mut RunRecord,
        plan_digest: Option<&str>,
    ) -> Result<(), ManagerError> {
        if !record.run.approvable() {
            return Err(ManagerError::NotApprovable);
        }
        if life::expired(&record.run, self.now()) {
            life::expire(self, record).await;
            return Err(ManagerError::NotApprovable);
        }
        let run = &record.run;
        if !names_the_plan(plan_digest, run.plan_digest.as_deref()) {
            return Err(ManagerError::PlanChanged);
        }
        match self.plugins.get(&run.plugin_id) {
            Some(plugin) if self.usable(plugin) => Ok(()),
            Some(_) | None => Err(ManagerError::Disabled),
        }
    }

    /// Whether `plugin` may carry out a run now: as for a sync, loaded and
    /// allowed to run, enabled, not stopped, and the manager not shutting
    /// down.
    fn usable(&self, plugin: &Managed) -> bool {
        // The same four conditions as for running its commands.
        self.commands_usable(plugin).is_ok()
    }

    /// Why `plugin` may not be called for a run that has not started, or
    /// `None` when it may ([`Self::usable`]): the daemon is stopping (read
    /// first, since a stopping daemon makes every plugin unusable), the
    /// plugin was turned off, or it cannot run for another reason.
    fn why_unusable(&self, plugin: &Managed) -> Option<NothingDone> {
        if self.stopping.load(std::sync::atomic::Ordering::SeqCst) {
            return Some(NothingDone::DaemonStopped);
        }
        if self.usable(plugin) {
            return None;
        }
        Some(if plugin.live().enabled {
            NothingDone::Stopped
        } else {
            NothingDone::TurnedOff
        })
    }

    /// Ends `record`'s run as `cancelled`, saves it, gives its record back
    /// and announces it. The caller holds `transitions` and has read it as
    /// cancellable. Whatever cancels a run, only carrying it out gives back
    /// a place it holds.
    async fn cancel(&self, record: &mut RunRecord) -> Result<(), ManagerError> {
        self.cancel_with(record, None).await
    }

    /// [`Self::cancel`], with `error` as the run's error: why it was
    /// cancelled when nobody asked for it.
    async fn cancel_with(
        &self,
        record: &mut RunRecord,
        error: Option<String>,
    ) -> Result<(), ManagerError> {
        end(&mut record.run, RunState::Cancelled, error, self.now());
        self.store.save_action_run(record).await?;
        let run = &record.run;
        self.actions.release(run);
        tracing::info!(run_id = %run.id, plugin = %run.plugin_id, action = %run.action, state = run.state.name(), "an action run was cancelled");
        self.bus.publish(EventKind::ActionRunUpdated(run.clone()));
        Ok(())
    }

    /// Every run of `batch` the store can read, paged until a page is
    /// empty.
    async fn batch_runs(&self, batch: ActionBatchId) -> Result<Vec<RunRecord>, ManagerError> {
        let mut runs: Vec<RunRecord> = Vec::new();
        loop {
            let filter = RunFilter {
                batch: Some(batch),
                before: runs.last().map(|record| record.run.id),
                limit: Some(MAX_BATCH),
                ..RunFilter::default()
            };
            let page = self.store.action_runs(&filter).await?.unwrap_or_default();
            if page.is_empty() {
                return Ok(runs);
            }
            runs.extend(page);
        }
    }
}

/// What a new run is made of, but how its planning went.
struct NewRun<'a> {
    id: ActionRunId,
    batch: ActionBatchId,
    decl: &'a ActionDecl,
    plugin: &'a str,
    resource: Option<&'a str>,
    target: Option<&'a ResourceItem>,
    /// As checked.
    inputs: &'a serde_json::Value,
    /// When it was proposed.
    at: DateTime<Utc>,
}

/// A new run, proposed by the user at `new.at`, as `planned` leaves it: a
/// plan is held ([`hold_plan`]) and awaits a decision, or, for a local
/// action whose plan is a command line, is approved by the user in the
/// same moment (pressing it is the decision); a refusal or a failure ends
/// the run at once, with no plan. A manifest is refused unless its local
/// actions are bound to a command; should a local action ever plan
/// requests all the same, they await a decision as a remote action's do,
/// and are never sent unapproved.
fn new_record(new: NewRun<'_>, planned: Planned) -> RunRecord {
    let NewRun {
        id,
        batch,
        decl,
        plugin,
        resource,
        target,
        inputs,
        at,
    } = new;
    let mut record = RunRecord {
        run: ActionRun {
            id,
            batch_id: batch,
            plugin_id: plugin.to_owned(),
            action: decl.id.clone(),
            label: decl.label.clone(),
            effect: decl.effect.name().to_owned(),
            resource: resource.map(str::to_owned),
            target: target.map(|item| RunTarget {
                id: item.id.clone(),
                title: line(&item.title, MAX_LINE_CHARS),
            }),
            state: RunState::Proposed,
            awaits_decision: false,
            plan: None,
            plan_digest: None,
            proposed_by: Actor::User,
            proposed_at: at,
            approved_by: None,
            approved_at: None,
            requests_sent: 0,
            outcome: None,
            error: None,
            history: Vec::new(),
            updated_at: at,
            inputs: None,
        },
        inputs: inputs.clone(),
        plan: None,
    };
    match planned {
        Planned::Plan {
            send,
            shown,
            digest,
        } => {
            hold_plan(&mut record, shown, send, digest);
            record.run.awaits_decision = true;
            step(&mut record.run, StepKind::Proposed, at);
            let command = matches!(record.plan, Some(PlanToSend::Command { .. }));
            if decl.effect == Effect::Local && command {
                record_approval(&mut record.run, at);
            }
        }
        Planned::Refused(error) => end(&mut record.run, RunState::Refused, Some(error), at),
        Planned::Failed(error) => end(&mut record.run, RunState::Failed, Some(error), at),
    }
    record
}

/// Puts on `record` a plan as it is shown, as it will be sent, and the
/// digest of the two, which [`plan::planned`] computed from exactly them:
/// the one place a run's three are set, always together, so that the
/// digest an approval names is the digest of what was shown and of what is
/// sent.
fn hold_plan(record: &mut RunRecord, shown: RunPlan, send: PlanToSend, digest: String) {
    record.run.plan = Some(shown);
    record.run.plan_digest = Some(digest);
    record.plan = Some(send);
}

/// `record`, or, when a member of it is over a bound of what is stored, the
/// run failed with no plan and a sentence that names the member: a slip of
/// the daemon's, which bounds every text as it makes a run, and so logged
/// as an error, naming the member and no text of the run. Its history is
/// kept (a conflict's tells that it was approved and started), unless the
/// history is the member over its bound.
fn within_bounds(mut record: RunRecord, at: DateTime<Utc>) -> RunRecord {
    let Some(member) = record.over_bound() else {
        return record;
    };
    let error = NothingDone::OverBound(member).sentence(record.plan.as_ref());
    let run = &mut record.run;
    tracing::error!(run_id = %run.id, plugin = %run.plugin_id, action = %run.action, member, "an action run is over a bound of what is stored, so it failed");
    record.plan = None;
    run.plan = None;
    run.plan_digest = None;
    if member == "history" {
        run.history.clear();
    }
    end(run, RunState::Failed, Some(error), at);
    record
}

/// Why a run ended, or awaits a decision, with nothing done: the first
/// clause of its sentence. [`Self::sentence`] ends it by the kind of the
/// run's plan, the one place that is decided.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum NothingDone {
    /// The plugin was turned off by the time the run's place came.
    TurnedOff,
    /// The plugin cannot run any more, for another reason than being
    /// turned off (stopped by a failure, no longer loaded or allowed), by
    /// the time the run's place came.
    Stopped,
    /// The record the run is on is gone.
    RecordGone,
    /// The record could not be read, which the daemon needs before it
    /// plans again or runs.
    RecordUnreadable,
    /// A conflict found when the plan is asked for again: it awaits a
    /// decision on the new plan.
    PlanChanged,
    /// A conflict whose new plan is shown the same as the approved one:
    /// what differs is sent and not shown (what the plan was made from, a
    /// body past its first 8 KiB, a header's value or an argument past what
    /// is shown of it).
    PlanChangedUnseen,
    /// The plugin was turned off or stopped after the run started, before
    /// its first request was handed over or its command ran.
    OffBeforeStart,
    /// The daemon began to stop after the run started, before its first
    /// request was handed over or its command ran.
    StoppedBeforeStart,
    /// No task carries the run any more, and it had not started
    /// ([`life::sweep`]).
    NotFinished,
    /// A member over a bound of what is stored ([`within_bounds`]).
    OverBound(&'static str),
    /// A plan the daemon could not write down as JSON.
    Unrecordable,
    /// Awaited a decision for 24 hours ([`life::sweep`]).
    NotApprovedInTime,
    /// Approved and not started when the daemon stopped, ended at its next
    /// start ([`life::start`]).
    DaemonStopped,
}

impl NothingDone {
    /// The sentence for a run whose plan is `plan`: ending `nothing was
    /// run` for a command line, `nothing was sent` for requests (or no
    /// plan), its first clause the same either way but before a command
    /// would have run.
    fn sentence(self, plan: Option<&PlanToSend>) -> String {
        self.sentence_for(matches!(plan, Some(PlanToSend::Command { .. })))
    }

    /// [`Self::sentence`], for a run that has no plan yet: `command` is
    /// whether its action is bound to a command.
    fn sentence_for(self, command: bool) -> String {
        let nothing = if command {
            "nothing was run"
        } else {
            "nothing was sent"
        };
        match self {
            NothingDone::TurnedOff => {
                format!("the plugin was turned off before the run started; {nothing}")
            }
            NothingDone::Stopped => {
                format!("the plugin stopped before the run started; {nothing}")
            }
            NothingDone::RecordGone => format!("the record is no longer stored; {nothing}"),
            NothingDone::RecordUnreadable => {
                format!("the daemon could not read the record; {nothing}")
            }
            NothingDone::PlanChanged => format!(
                "the plan changed since it was approved; {nothing}: approve the new plan or cancel"
            ),
            NothingDone::PlanChangedUnseen => format!(
                "the plan changed since it was approved, in what is not shown here (what it was \
                 made from, or a part past what is shown); {nothing}: approve the new plan or \
                 cancel"
            ),
            NothingDone::StoppedBeforeStart => {
                format!("the daemon stopped while it ran; {nothing}")
            }
            NothingDone::NotFinished => {
                format!("the daemon could not finish this run; {nothing}")
            }
            NothingDone::OffBeforeStart if command => {
                format!("the plugin was turned off or stopped before the command ran; {nothing}")
            }
            NothingDone::OffBeforeStart => {
                format!("the plugin was turned off or stopped before anything was sent; {nothing}")
            }
            NothingDone::OverBound(member) => clean_message(&format!(
                "the daemon could not keep this run ({member} over its bound); {nothing}"
            )),
            NothingDone::Unrecordable => format!("the daemon could not keep this plan; {nothing}"),
            NothingDone::NotApprovedInTime => format!("not approved within 24 hours; {nothing}"),
            NothingDone::DaemonStopped => format!("the daemon stopped before it ran; {nothing}"),
        }
    }
}

/// Why a run that was `running` is ended by something other than its own
/// carrying-out: the first clause of its sentence ([`cut_short`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CutShort {
    /// The daemon stopped while it ran; ended at the next start.
    DaemonStopped,
    /// No task carries it any more: its task panicked, or could not save
    /// how it ended.
    NotFinished,
}

/// The sentence of a run that was `running` when it was cut short, which
/// always says what may have been done, by the kind of its plan as
/// [`NothingDone::sentence`] decides it. For a command line: that the
/// command may have run part way. For requests (or no plan): `nothing was
/// sent` when `requests_sent` is 0, else `up to <k> of <m> requests had
/// been handed to the service`, `k` being `requests_sent`, an upper bound
/// (it is saved before each request is handed over).
fn cut_short(why: CutShort, record: &RunRecord) -> String {
    let first = match why {
        CutShort::DaemonStopped => "the daemon stopped while it ran",
        CutShort::NotFinished => "the daemon could not finish this run",
    };
    let sent = record.run.requests_sent;
    match &record.plan {
        Some(PlanToSend::Command { .. }) => {
            format!("{first}; the command may have run part way")
        }
        Some(PlanToSend::Requests { .. }) | None if sent == 0 => {
            format!("{first}; nothing was sent")
        }
        plan => {
            // A run that sent a request holds the plan it sent.
            let m = match plan {
                Some(PlanToSend::Requests { plan }) => plan.requests.len(),
                Some(PlanToSend::Command { .. }) | None => sent as usize,
            };
            format!("{first}; up to {sent} of {m} requests had been handed to the service")
        }
    }
}

/// Ends `run` in `state` at `at`, with `error` and no decision awaited.
fn end(run: &mut ActionRun, state: RunState, error: Option<String>, at: DateTime<Utc>) {
    run.state = state;
    run.awaits_decision = false;
    run.error = error;
    step(run, step_of(state), at);
}

/// Adds a step to `run`'s history, keeping its first step and its last
/// 63, and makes it the run's last change.
fn step(run: &mut ActionRun, kind: StepKind, at: DateTime<Utc>) {
    run.history.push(RunStep { kind, at });
    if run.history.len() > MAX_HISTORY {
        run.history.remove(1);
    }
    run.updated_at = at;
}

/// The step a run takes as it comes to `state`.
fn step_of(state: RunState) -> StepKind {
    match state {
        RunState::Proposed => StepKind::Proposed,
        RunState::Running => StepKind::Running,
        RunState::Done => StepKind::Done,
        RunState::Refused => StepKind::Refused,
        RunState::Failed => StepKind::Failed,
        RunState::Conflict => StepKind::Conflict,
        RunState::Cancelled => StepKind::Cancelled,
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use smithagents_core::action::{Credential, PlannedRequest, RequestBody};
    use smithagents_plugin_protocol::{Auth, HttpMethod, HttpRequest, Manifest};

    use super::plan::digest;
    use super::*;
    use crate::store::Store;

    fn note() -> ActionDecl {
        let manifest = Manifest::parse(
            "id = \"fixture\"\nname = \"Fixture\"\nversion = \"1.0.0\"\ncontract = 2\n\
             host = \"in-process\"\nhosts = [\"fixture.invalid\"]\n\
             [[resources]]\nkind = \"items\"\nlabel = \"Items\"\ninterval_secs = 60\n\
             [[actions]]\nid = \"note\"\nlabel = \"Note\"\neffect = \"remote\"\n\
             applies_to = { resource = \"items\", scope = \"row\" }\n",
        )
        .unwrap();
        manifest.action("note").unwrap().clone()
    }

    fn item() -> ResourceItem {
        ResourceItem {
            id: "item-1".into(),
            title: "Item\u{200b} item-1".into(),
            url: None,
            updated_at: None,
            version: None,
            fields: json!({}),
            synced_at: "2026-11-30T09:00:00Z".parse().unwrap(),
        }
    }

    /// A plan of one `POST` whose body is 3 bytes, the last not UTF-8, as
    /// it is shown and as it is sent.
    fn shown_and_sent() -> (RunPlan, PlanToSend) {
        let send = smithagents_plugin_protocol::ActionPlan {
            summary: "Add a note to Item item-1".into(),
            details: vec!["3 bytes".into()],
            requests: vec![HttpRequest {
                method: HttpMethod::Post,
                url: "https://fixture.invalid/note".into(),
                headers: vec![("X-Fixture".into(), "note".into())],
                body: Some(vec![b'h', b'i', 0xff]),
                auth: Some(Auth::Bearer {
                    secret: "token".into(),
                }),
            }],
            source_version: Some("v1".into()),
        };
        let shown = RunPlan::Requests {
            summary: "Add a note to Item item-1".into(),
            details: vec!["3 bytes".into()],
            requests: vec![PlannedRequest {
                method: "POST".into(),
                host: "fixture.invalid".into(),
                path: "/note".into(),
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
        (shown, PlanToSend::Requests { plan: send })
    }

    fn new_run<'a>(
        decl: &'a ActionDecl,
        item: &'a ResourceItem,
        inputs: &'a serde_json::Value,
    ) -> NewRun<'a> {
        NewRun {
            id: ActionRunId::new(),
            batch: ActionBatchId::new(),
            decl,
            plugin: "fixture",
            resource: Some("items"),
            target: Some(item),
            inputs,
            at: "2026-11-30T09:01:00Z".parse().unwrap(),
        }
    }

    #[tokio::test]
    async fn a_stored_runs_digest_is_the_digest_of_what_it_shows_and_sends() {
        let (decl, item, inputs) = (note(), item(), json!({"text": "hi"}));
        let (shown, send) = shown_and_sent();
        let record = new_record(new_run(&decl, &item, &inputs), plan::planned(shown, send));
        assert_eq!(
            (record.run.state, record.run.awaits_decision),
            (RunState::Proposed, true)
        );
        assert_eq!(record.run.target.as_ref().unwrap().title, "Item item-1");
        let store = Store::open_in_memory().await.unwrap();
        store
            .insert_action_runs(std::slice::from_ref(&record))
            .await
            .unwrap();

        // Read back, the digest computed again from the two plans it holds
        // is the one the run carries.
        let read = store.action_run(record.run.id).await.unwrap().unwrap();
        let again = digest(read.run.plan.as_ref().unwrap(), read.plan.as_ref().unwrap()).unwrap();
        assert_eq!(read.run.plan_digest.as_deref(), Some(again.as_str()));
        assert_eq!(read.run.plan_digest, record.run.plan_digest);
        assert_eq!(again.len(), 64);
        assert!(again
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)));

        // Anything sent and not shown changes it: a byte of the body.
        let (shown, mut send) = shown_and_sent();
        let PlanToSend::Requests { plan } = &mut send else {
            unreachable!()
        };
        plan.requests[0].body = Some(vec![b'h', b'i', 0xfe]);
        assert_ne!(digest(&shown, &send), Some(again.clone()));
        // And the credential named.
        let (shown, mut send) = shown_and_sent();
        let PlanToSend::Requests { plan } = &mut send else {
            unreachable!()
        };
        plan.requests[0].auth = Some(Auth::Bearer {
            secret: "other".into(),
        });
        assert_ne!(digest(&shown, &send), Some(again));
    }

    #[test]
    fn a_first_plan_that_fails_holds_no_plan() {
        let (decl, item, inputs) = (note(), item(), json!({}));
        for (planned, state) in [
            (Planned::Refused("no".into()), RunState::Refused),
            (Planned::Failed("broke".into()), RunState::Failed),
        ] {
            let record = new_record(new_run(&decl, &item, &inputs), planned);
            assert_eq!(record.run.state, state);
            assert!(!record.run.awaits_decision && !record.run.is_open());
            assert_eq!(
                (&record.run.plan, &record.run.plan_digest, &record.plan),
                (&None, &None, &None)
            );
            let kinds: Vec<StepKind> = record.run.history.iter().map(|s| s.kind).collect();
            assert_eq!(kinds, [step_of(state)]);
        }
    }

    #[tokio::test]
    async fn a_run_over_a_bound_is_failed_and_kept_without_its_plan() {
        let (decl, item, inputs) = (note(), item(), json!({"text": "hi"}));
        let (mut shown, send) = shown_and_sent();
        let RunPlan::Requests { summary, .. } = &mut shown else {
            unreachable!()
        };
        // One character more than a summary is shown with: only a slip of
        // the daemon's could make it.
        *summary = "s".repeat(MAX_LINE_CHARS + 1);
        let at = "2026-11-30T09:02:00Z".parse().unwrap();
        let record = new_record(new_run(&decl, &item, &inputs), plan::planned(shown, send));
        assert_eq!(record.over_bound(), Some("summary"));
        let kept = within_bounds(record, at);
        assert_eq!(kept.over_bound(), None);
        assert_eq!(
            (kept.run.state, kept.run.is_open()),
            (RunState::Failed, false)
        );
        assert_eq!(
            kept.run.error.as_deref(),
            Some("the daemon could not keep this run (summary over its bound); nothing was sent")
        );
        assert_eq!((&kept.run.plan, &kept.plan), (&None, &None));
        assert_eq!(
            steps_of(&kept.run),
            [StepKind::Proposed, StepKind::Failed],
            "its history kept"
        );
        let store = Store::open_in_memory().await.unwrap();
        store
            .insert_action_runs(std::slice::from_ref(&kept))
            .await
            .unwrap();
    }

    fn steps_of(run: &ActionRun) -> Vec<StepKind> {
        run.history.iter().map(|s| s.kind).collect()
    }

    #[test]
    fn a_command_runs_sentences_say_nothing_was_run_and_requests_still_sent() {
        let command = PlanToSend::Command {
            program: "work".into(),
            args: vec!["finish".into()],
            cwd: "/path/to/project".into(),
        };
        let (_, requests) = shown_and_sent();
        let cases = [
            (
                NothingDone::TurnedOff,
                "the plugin was turned off before the run started; nothing was run",
                "the plugin was turned off before the run started; nothing was sent",
            ),
            (
                NothingDone::Stopped,
                "the plugin stopped before the run started; nothing was run",
                "the plugin stopped before the run started; nothing was sent",
            ),
            (
                NothingDone::RecordGone,
                "the record is no longer stored; nothing was run",
                "the record is no longer stored; nothing was sent",
            ),
            (
                NothingDone::RecordUnreadable,
                "the daemon could not read the record; nothing was run",
                "the daemon could not read the record; nothing was sent",
            ),
            (
                NothingDone::PlanChanged,
                "the plan changed since it was approved; nothing was run: approve the new plan or cancel",
                "the plan changed since it was approved; nothing was sent: approve the new plan or cancel",
            ),
            (
                NothingDone::PlanChangedUnseen,
                "the plan changed since it was approved, in what is not shown here (what it was made from, or a part past what is shown); nothing was run: approve the new plan or cancel",
                "the plan changed since it was approved, in what is not shown here (what it was made from, or a part past what is shown); nothing was sent: approve the new plan or cancel",
            ),
            (
                NothingDone::OffBeforeStart,
                "the plugin was turned off or stopped before the command ran; nothing was run",
                "the plugin was turned off or stopped before anything was sent; nothing was sent",
            ),
            (
                NothingDone::StoppedBeforeStart,
                "the daemon stopped while it ran; nothing was run",
                "the daemon stopped while it ran; nothing was sent",
            ),
            (
                NothingDone::NotFinished,
                "the daemon could not finish this run; nothing was run",
                "the daemon could not finish this run; nothing was sent",
            ),
            (
                NothingDone::OverBound("arguments"),
                "the daemon could not keep this run (arguments over its bound); nothing was run",
                "the daemon could not keep this run (arguments over its bound); nothing was sent",
            ),
            (
                NothingDone::Unrecordable,
                "the daemon could not keep this plan; nothing was run",
                "the daemon could not keep this plan; nothing was sent",
            ),
            (
                NothingDone::NotApprovedInTime,
                "not approved within 24 hours; nothing was run",
                "not approved within 24 hours; nothing was sent",
            ),
            (
                NothingDone::DaemonStopped,
                "the daemon stopped before it ran; nothing was run",
                "the daemon stopped before it ran; nothing was sent",
            ),
        ];
        for (why, run, sent) in cases {
            assert_eq!(why.sentence(Some(&command)), run, "{why:?}");
            assert_eq!(why.sentence(Some(&requests)), sent, "{why:?}");
            assert_eq!(why.sentence(None), sent, "{why:?}");
            assert_eq!(why.sentence_for(true), run, "{why:?}");
            assert_eq!(why.sentence_for(false), sent, "{why:?}");
        }
    }

    /// A run cut short while it was `running` always says what may have
    /// been done: a command may have run part way; requests say how many
    /// had been handed over, an upper bound, or that nothing was sent.
    #[test]
    fn a_run_cut_short_says_what_was_handed_over() {
        let (decl, item, inputs) = (note(), item(), json!({}));
        let (shown, requests) = shown_and_sent();
        let planned = plan::planned(shown, requests);
        let mut of_requests = new_record(new_run(&decl, &item, &inputs), planned);
        of_requests.run.state = RunState::Running;
        let mut of_command = of_requests.clone();
        of_command.plan = Some(PlanToSend::Command {
            program: "work".into(),
            args: vec!["finish".into()],
            cwd: "/path/to/project".into(),
        });
        let mut of_none = of_requests.clone();
        of_none.plan = None;
        for (why, first) in [
            (CutShort::DaemonStopped, "the daemon stopped while it ran"),
            (
                CutShort::NotFinished,
                "the daemon could not finish this run",
            ),
        ] {
            assert_eq!(
                cut_short(why, &of_command),
                format!("{first}; the command may have run part way")
            );
            of_requests.run.requests_sent = 0;
            assert_eq!(
                cut_short(why, &of_requests),
                format!("{first}; nothing was sent")
            );
            assert_eq!(
                cut_short(why, &of_none),
                format!("{first}; nothing was sent")
            );
            of_requests.run.requests_sent = 1;
            assert_eq!(
                cut_short(why, &of_requests),
                format!("{first}; up to 1 of 1 requests had been handed to the service")
            );
        }
        // A plan of three requests, two handed over.
        if let Some(PlanToSend::Requests { plan }) = &mut of_requests.plan {
            let request = plan.requests[0].clone();
            plan.requests.extend([request.clone(), request]);
        }
        of_requests.run.requests_sent = 2;
        assert_eq!(
            cut_short(CutShort::DaemonStopped, &of_requests),
            "the daemon stopped while it ran; up to 2 of 3 requests had been handed to the service"
        );
    }

    /// A run is carried while any task holds it: a conflict approved again
    /// has two holders for a moment, and the first one's end must not make
    /// the sweep take the run for one with no task behind it.
    #[test]
    fn a_run_is_carried_until_its_last_holder_lets_go() {
        let state = ActionsState::new(std::iter::empty::<&String>(), None);
        let (run, other) = (ActionRunId::new(), ActionRunId::new());
        assert!(!state.is_carried(run));
        state.hold_carried(run);
        state.hold_carried(run);
        state.hold_carried(other);
        state.let_go_carried(run);
        assert!(state.is_carried(run), "the second task still holds it");
        state.let_go_carried(run);
        assert!(!state.is_carried(run));
        assert!(state.is_carried(other));
        // Letting go of a run nobody holds changes nothing.
        state.let_go_carried(run);
        assert!(!state.is_carried(run) && state.is_carried(other));
        state.let_go_carried(other);
        assert!(state.carried().is_empty());
    }

    /// A panic inside a change run on a task of its own is answered, not
    /// thrown on into the caller: a route then answers 500 `internal`.
    #[tokio::test]
    async fn a_panic_in_detached_work_is_answered_as_an_internal_error() {
        let answer: Result<(), ManagerError> = on_a_task_of_its_own(async {
            panic!("the test's work panics");
        })
        .await;
        assert!(matches!(answer, Err(ManagerError::Panicked)), "{answer:?}");
        assert_eq!(ManagerError::Panicked.to_string(), "internal error");
        assert_eq!(format!("{:?}", ManagerError::Panicked), "Panicked");
        let answer = on_a_task_of_its_own(async { Ok::<_, ManagerError>(7) }).await;
        assert!(matches!(answer, Ok(7)));
    }

    /// A local action's plan is approved as it is proposed only when it
    /// is a command line: requests are never approved by the declaration
    /// alone.
    #[test]
    fn a_local_action_is_approved_at_once_only_for_a_command_line() {
        let (mut decl, item, inputs) = (note(), item(), json!({}));
        decl.effect = Effect::Local;
        let (shown, requests) = shown_and_sent();
        let record = new_record(
            new_run(&decl, &item, &inputs),
            plan::planned(shown, requests),
        );
        assert_eq!(
            (
                record.run.state,
                record.run.awaits_decision,
                record.run.approved_at
            ),
            (RunState::Proposed, true, None)
        );
        assert_eq!(steps_of(&record.run), [StepKind::Proposed]);
        let shown = RunPlan::Command {
            program: "work".into(),
            args: vec!["finish".into()],
            cwd: "/path/to/project".into(),
            hidden_characters: false,
        };
        let send = PlanToSend::Command {
            program: "work".into(),
            args: vec!["finish".into()],
            cwd: "/path/to/project".into(),
        };
        let record = new_record(new_run(&decl, &item, &inputs), plan::planned(shown, send));
        assert_eq!(
            (record.run.state, record.run.awaits_decision),
            (RunState::Proposed, false)
        );
        assert!(record.run.approved_at.is_some());
        assert_eq!(
            steps_of(&record.run),
            [StepKind::Proposed, StepKind::Approved]
        );
    }

    #[test]
    fn a_command_run_over_a_bound_says_nothing_was_run() {
        let (decl, item, inputs) = (note(), item(), json!({}));
        let shown = RunPlan::Command {
            program: "work".into(),
            args: vec!["a".repeat(513)],
            cwd: "/path/to/project".into(),
            hidden_characters: false,
        };
        let send = PlanToSend::Command {
            program: "work".into(),
            args: vec!["a".repeat(513)],
            cwd: "/path/to/project".into(),
        };
        let record = new_record(new_run(&decl, &item, &inputs), plan::planned(shown, send));
        let at = "2026-11-30T09:02:00Z".parse().unwrap();
        let kept = within_bounds(record, at);
        assert_eq!(
            (kept.run.state, kept.run.error.as_deref()),
            (
                RunState::Failed,
                Some("the daemon could not keep this run (arguments over its bound); nothing was run")
            )
        );
        // A plan that cannot be written down as JSON: a folder whose name
        // is not UTF-8.
        let unwritable = PlanToSend::Command {
            program: "work".into(),
            args: Vec::new(),
            cwd: std::path::PathBuf::from(
                <std::ffi::OsString as std::os::unix::ffi::OsStringExt>::from_vec(vec![b'/', 0xff]),
            ),
        };
        let shown = RunPlan::Command {
            program: "work".into(),
            args: Vec::new(),
            cwd: "/\u{fffd}".into(),
            hidden_characters: true,
        };
        let Planned::Failed(error) = plan::planned(shown, unwritable) else {
            panic!("a plan that cannot be written down was kept")
        };
        assert_eq!(
            error,
            "the daemon could not keep this plan; nothing was run"
        );
    }

    #[test]
    fn a_conflict_over_a_bound_keeps_its_history_and_only_a_history_over_its_own_is_cleared() {
        let (decl, item, inputs) = (note(), item(), json!({"text": "hi"}));
        let at: DateTime<Utc> = "2026-11-30T09:02:00Z".parse().unwrap();
        // A run approved and started whose plan asked for again is over a
        // bound, as the conflict path keeps one.
        let (shown, send) = shown_and_sent();
        let mut record = new_record(new_run(&decl, &item, &inputs), plan::planned(shown, send));
        record_approval(&mut record.run, at);
        step(&mut record.run, StepKind::Running, at);
        end(&mut record.run, RunState::Conflict, None, at);
        let RunPlan::Requests { summary, .. } = record.run.plan.as_mut().unwrap() else {
            unreachable!()
        };
        *summary = "s".repeat(MAX_LINE_CHARS + 1);
        let kept = within_bounds(record, at);
        assert_eq!(kept.run.state, RunState::Failed);
        assert_eq!(
            steps_of(&kept.run),
            [
                StepKind::Proposed,
                StepKind::Approved,
                StepKind::Running,
                StepKind::Conflict,
                StepKind::Failed
            ]
        );
        // A history over its bound, which only a run made by hand can hold.
        let (shown, send) = shown_and_sent();
        let mut record = new_record(new_run(&decl, &item, &inputs), plan::planned(shown, send));
        record.run.history = vec![record.run.history[0].clone(); MAX_HISTORY + 1];
        assert_eq!(record.over_bound(), Some("history"));
        let kept = within_bounds(record, at);
        assert_eq!(steps_of(&kept.run), [StepKind::Failed]);
        assert_eq!(kept.over_bound(), None);
    }

    #[test]
    fn a_history_keeps_its_first_step_and_its_last_63() {
        let (decl, item, inputs) = (note(), item(), json!({}));
        let mut run = new_record(new_run(&decl, &item, &inputs), Planned::Failed("x".into())).run;
        let first = run.history[0].clone();
        let start: DateTime<Utc> = "2026-11-30T10:00:00Z".parse().unwrap();
        for n in 0..100 {
            step(
                &mut run,
                StepKind::Proposed,
                start + chrono::TimeDelta::seconds(n),
            );
        }
        assert_eq!(run.history.len(), 64);
        assert_eq!(run.history[0], first);
        assert_eq!(run.history[1].at, start + chrono::TimeDelta::seconds(37));
        assert_eq!(run.updated_at, start + chrono::TimeDelta::seconds(99));
    }
}
