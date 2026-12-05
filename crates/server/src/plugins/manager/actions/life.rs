//! What time and the daemon's own life do to the runs of plugin actions.
//!
//! - At the daemon's start ([`start`]), before the scheduler or the
//!   sweep's task starts and before any route can answer: every run the
//!   last daemon left `running` is `failed`, and every run it left approved
//!   and not started is `cancelled`, each saved and announced; nothing is
//!   sent or run again, whatever a run says was sent. Then the sweep runs
//!   once, and only then does each open run hold its record again.
//! - The sweep ([`sweep`]), at start and once a minute on tokio's clock
//!   ([`start_sweeping`]), judged by the manager's wall clock: a run that
//!   has awaited a decision for 24 hours is `cancelled` ([`expire`]). An
//!   approval judges the run it approves by the same rule ([`expired`]),
//!   so a run is never approved after its 24 hours, whether or not the
//!   sweep has come to it. The sweep also ends each run in flight that no
//!   task carries any more ([`end_unfinished`]), so that a run whose task
//!   panicked or could not save its ending never needs a restart.
//! - A shutdown stops the sweep ([`stop_sweeping`]) and waits, within its
//!   grace, for the runs that are `running` ([`wait_for_running`]); one
//!   still running then is left so in the store, for the next start to
//!   fail.
//!
//! Each change is a read-change-save under `transitions`, judged on the run
//! as it is read under it, and held across nothing else. The daemon's lines
//! name a run's id, plugin, action and state, and an event carries the run
//! without its inputs.

use std::panic::AssertUnwindSafe;
use std::sync::atomic::Ordering;
use std::sync::{Arc, PoisonError};
use std::time::Duration;

use chrono::{DateTime, TimeDelta, Utc};
use futures::FutureExt;
use smithagents_core::action::{ActionRun, RunState, StepKind};
use smithagents_core::event::EventKind;
use smithagents_core::ids::ActionRunId;
use tokio::time::{Instant, MissedTickBehavior};

use super::{cut_short, end, CutShort, NothingDone};
use crate::plugins::manager::{Inner, ManagerError};
use crate::store::{PlanToSend, RunRecord};

/// How often the sweep runs after the daemon's start, on tokio's clock.
const SWEEP_EVERY: Duration = Duration::from_secs(60);
/// How long a run may await a decision, in seconds of the wall clock,
/// before the sweep cancels it.
const DECISION_WAIT_SECS: i64 = 24 * 60 * 60;

/// The daemon's start, as the module says: the runs the last daemon left
/// in flight ended ([`recover`]), the sweep once, then a claim for each run
/// still open. The manager calls it before it starts its scheduler and
/// before it is handed to anything that could change a run.
///
/// # Errors
///
/// A store that cannot list the open runs, which fails the start. A run
/// that cannot be read or saved is logged and left as it is stored.
pub(in crate::plugins::manager) async fn start(inner: &Inner) -> Result<(), ManagerError> {
    recover(inner).await?;
    sweep(inner).await;
    inner.actions.hold(&inner.store.open_action_runs().await?);
    Ok(())
}

/// Ends each run the last daemon left in flight, never carrying it out: one
/// `running` is `failed` ([`cut_short`]: `the daemon stopped while it ran`,
/// then what may have been done: `nothing was sent` when its
/// `requests_sent`, an upper bound, is 0, else `up to <k> of <m> requests
/// had been handed to the service`; `the command may have run part way`
/// for a command line), one approved and not started is `cancelled` (`the
/// daemon stopped before it ran; nothing was sent`, or `…; nothing was
/// run` for a command line). Each is saved and announced; one that had
/// started (a command line, or requests of which one was handed over) asks
/// for a sync of its resource, which the scheduler's first pass runs, a
/// plugin that is held asked for none. A run that awaits a decision is left
/// to the sweep.
async fn recover(inner: &Inner) -> Result<(), ManagerError> {
    for found in inner.store.open_action_runs().await? {
        if left_in_flight(&found.run) {
            end_unfinished(inner, found.run.id, LeftBy::TheLastDaemon).await;
        }
    }
    Ok(())
}

/// Who left a run in flight with nothing carrying it out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum LeftBy {
    /// The daemon that ran before this one: found at the start.
    TheLastDaemon,
    /// Its own task, which panicked: ended at once, while the task's guard
    /// still counts the run carried.
    ItsTask,
    /// No task carries it, as the sweep found: its task ended without
    /// saving how the run ended, or never read it.
    NoTask,
}

/// Ends the run `id`, read again under `transitions`, when it is in flight
/// ([`left_in_flight`]) and, for [`LeftBy::NoTask`], still carried by no
/// task (an approval between the sweep's read and this one gave it one):
/// one `running` is `failed`, one approved and not started is `cancelled`,
/// with the sentence of who left it. Saved, its record given back, and
/// announced; one that had started (a command line, or requests of which
/// one was handed over) asks for a sync of its resource. Nothing is sent
/// or run. A run that cannot be read or saved is logged and left as it is
/// stored, holding its record: the next sweep comes to it again.
pub(super) async fn end_unfinished(inner: &Inner, id: ActionRunId, left: LeftBy) {
    let _one_change = inner.actions.transitions.lock(id).await;
    if left == LeftBy::NoTask && inner.actions.is_carried(id) {
        return;
    }
    let mut record = match inner.store.action_run(id).await {
        Ok(Some(record)) if left_in_flight(&record.run) => record,
        Ok(_) => return,
        Err(e) => {
            tracing::error!(run_id = %id, "an action run left in flight could not be read, so it was not ended: {e}");
            return;
        }
    };
    let started = record.run.state == RunState::Running;
    let (short, nothing) = match left {
        LeftBy::TheLastDaemon => (CutShort::DaemonStopped, NothingDone::DaemonStopped),
        LeftBy::ItsTask | LeftBy::NoTask => (CutShort::NotFinished, NothingDone::NotFinished),
    };
    let (state, error) = if started {
        (RunState::Failed, cut_short(short, &record))
    } else {
        let error = nothing.sentence(record.plan.as_ref());
        (RunState::Cancelled, error)
    };
    end(&mut record.run, state, Some(error), inner.now());
    let run = &record.run;
    if let Err(e) = inner.store.save_action_run(&record).await {
        tracing::error!(run_id = %run.id, plugin = %run.plugin_id, action = %run.action, state = run.state.name(), "an action run left in flight could not be saved as ended: {e}");
        return;
    }
    inner.actions.release(run);
    match left {
        LeftBy::TheLastDaemon => {
            tracing::info!(run_id = %run.id, plugin = %run.plugin_id, action = %run.action, state = run.state.name(), "an action run left in flight by the daemon's last stop was ended");
        }
        LeftBy::ItsTask | LeftBy::NoTask => {
            tracing::warn!(run_id = %run.id, plugin = %run.plugin_id, action = %run.action, state = run.state.name(), "an action run in flight with no task carrying it out was ended");
        }
    }
    inner.bus.publish(EventKind::ActionRunUpdated(run.clone()));
    let command = matches!(record.plan, Some(PlanToSend::Command { .. }));
    let handed_over = started && (command || run.requests_sent > 0);
    if let (true, Some(kind), Some(plugin)) = (
        handed_over,
        run.resource.as_deref(),
        inner.plugins.get(&run.plugin_id),
    ) {
        inner.request_sync(plugin, kind);
    }
}

/// A run the daemon was carrying out, or was to: `running`, or `proposed`
/// with an approval.
fn left_in_flight(run: &ActionRun) -> bool {
    match run.state {
        RunState::Running => true,
        RunState::Proposed => run.approved_at.is_some(),
        RunState::Done
        | RunState::Refused
        | RunState::Failed
        | RunState::Conflict
        | RunState::Cancelled => false,
    }
}

/// Cancels each open run that has awaited a decision for 24 hours at the
/// manager's wall clock ([`expired`]): `not approved within 24 hours;
/// nothing was sent` (`…; nothing was run` for a command line), its record
/// given back, saved and announced. Each is judged on the run read again
/// under `transitions`, so a run approved, cancelled or ended a moment
/// before is left. Once the manager begins to stop, no further run is
/// cancelled. A run approved and waiting for a place, and a conflict that
/// awaits no decision, are never expired.
///
/// It reads only the ids of the runs that can have expired: the open runs
/// that await a decision and were proposed 24 hours ago or earlier, which
/// holds every expired one, since a conflict's wait began no earlier than
/// its proposal. No run is read whole but those.
///
/// Then it ends each run in flight that no task carries
/// ([`end_unfinished`], [`LeftBy::NoTask`]): one whose task could not save
/// how it ended, or could not read it or save it as `running`. Without
/// this such a run would stay open, holding its record, until the daemon
/// was restarted.
pub(in crate::plugins::manager) async fn sweep(inner: &Inner) {
    expire_waiting(inner).await;
    end_uncarried(inner).await;
}

/// The sweep's second half: every open run in flight that no task carries
/// is ended. Once the manager begins to stop, no further run is.
async fn end_uncarried(inner: &Inner) {
    let in_flight = match inner.store.action_runs_in_flight().await {
        Ok(in_flight) => in_flight,
        Err(e) => {
            tracing::error!("the action runs in flight could not be read, so none without a task was ended: {e}");
            return;
        }
    };
    for id in in_flight {
        if inner.stopping.load(Ordering::SeqCst) {
            return;
        }
        if !inner.actions.is_carried(id) {
            end_unfinished(inner, id, LeftBy::NoTask).await;
        }
    }
}

/// The sweep's first half: every run that has awaited a decision for 24
/// hours is cancelled.
async fn expire_waiting(inner: &Inner) {
    let by = inner.now() - TimeDelta::seconds(DECISION_WAIT_SECS);
    let waiting = match inner.store.action_runs_awaiting_since(by).await {
        Ok(waiting) => waiting,
        Err(e) => {
            tracing::error!("the open action runs could not be read, so none was expired: {e}");
            return;
        }
    };
    for id in waiting {
        if inner.stopping.load(Ordering::SeqCst) {
            return;
        }
        let _one_change = inner.actions.transitions.lock(id).await;
        let mut record = match inner.store.action_run(id).await {
            Ok(Some(record)) => record,
            Ok(None) => continue,
            Err(e) => {
                tracing::error!(run_id = %id, "an action run could not be read, so it was not expired: {e}");
                continue;
            }
        };
        if !expired(&record.run, inner.now()) {
            continue;
        }
        expire(inner, &mut record).await;
    }
}

/// Cancels `record`'s run, which has awaited a decision for 24 hours
/// ([`expired`]): `not approved within 24 hours; nothing was sent` (`…;
/// nothing was run` for a command line), its record given back, saved and
/// announced. The caller holds `transitions` and has judged the run, read
/// under it, expired. A run that cannot be saved is logged and left as it
/// is stored.
pub(super) async fn expire(inner: &Inner, record: &mut RunRecord) {
    let error = NothingDone::NotApprovedInTime.sentence(record.plan.as_ref());
    if let Err(e) = inner.cancel_with(record, Some(error)).await {
        let run = &record.run;
        tracing::error!(run_id = %run.id, plugin = %run.plugin_id, action = %run.action, state = run.state.name(), "an action run that awaited a decision for 24 hours could not be saved as cancelled: {e}");
    }
}

/// Whether `run` has awaited a decision for 24 hours at `now`: it awaits
/// one ([`ActionRun::approvable`]) and its wait began 24 hours before `now`
/// or earlier ([`waiting_since`]). A wait that would have begun after
/// `now`, as a wall clock set back makes it, has not lasted at all. The
/// sweep and an approval both judge by it.
pub(super) fn expired(run: &ActionRun, now: DateTime<Utc>) -> bool {
    run.approvable()
        && now.signed_duration_since(waiting_since(run)) >= TimeDelta::seconds(DECISION_WAIT_SECS)
}

/// When `run`'s wait for a decision began: its proposal; for a conflict,
/// the step that made it one, its last change when its history holds none.
fn waiting_since(run: &ActionRun) -> DateTime<Utc> {
    match run.state {
        RunState::Conflict => run
            .history
            .iter()
            .rev()
            .find(|step| step.kind == StepKind::Conflict)
            .map_or(run.updated_at, |step| step.at),
        RunState::Proposed
        | RunState::Running
        | RunState::Done
        | RunState::Refused
        | RunState::Failed
        | RunState::Cancelled => run.proposed_at,
    }
}

/// Starts the sweep's task: [`sweep`] once a minute on tokio's clock, the
/// first a minute from now, until [`stop_sweeping`], the manager stops or
/// is gone. It holds the manager weakly between sweeps. A sweep that
/// panics is logged, and the next runs a minute later.
pub(in crate::plugins::manager) fn start_sweeping(inner: &Arc<Inner>) {
    let manager = Arc::downgrade(inner);
    let stop = Arc::clone(&inner.actions.sweep_stop);
    let task = tokio::spawn(async move {
        let mut every = tokio::time::interval_at(Instant::now() + SWEEP_EVERY, SWEEP_EVERY);
        every.set_missed_tick_behavior(MissedTickBehavior::Delay);
        loop {
            tokio::select! {
                _ = every.tick() => {}
                () = stop.notified() => return,
            }
            let Some(inner) = manager.upgrade() else {
                return;
            };
            if inner.stopping.load(Ordering::SeqCst) {
                return;
            }
            if AssertUnwindSafe(sweep(&inner))
                .catch_unwind()
                .await
                .is_err()
            {
                // A panic's text can hold anything a run held: never logged.
                tracing::error!("a sweep of the action runs panicked; the next runs in a minute");
            }
        }
    });
    *inner
        .actions
        .sweeper
        .lock()
        .unwrap_or_else(PoisonError::into_inner) = Some(task);
}

/// Stops the sweep's task and waits for it to end: a cancellation it has
/// begun is saved and announced, and none begins after it. The manager is
/// stopping already, which the sweep reads before each run.
pub(in crate::plugins::manager) async fn stop_sweeping(inner: &Inner) {
    inner.actions.sweep_stop.notify_one();
    let task = inner
        .actions
        .sweeper
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .take();
    if let Some(task) = task {
        if task.await.is_err() {
            tracing::error!("the sweep of the action runs did not end as it should");
        }
    }
}

/// Waits until no run holds one of its plugin's places, or until `until`:
/// a run still `running` then is left so in the store, for the next start
/// to fail, and goes no further than the daemon's async runtime lets it. A
/// run approved and waiting for a place is not waited for: once the manager
/// stops, its place no longer starts it, and the next start cancels it.
pub(in crate::plugins::manager) async fn wait_for_running(inner: &Inner, until: Instant) {
    let mut running = inner.actions.running.subscribe();
    if tokio::time::timeout_at(until, running.wait_for(|n| *n == 0))
        .await
        .is_err()
    {
        let left = *inner.actions.running.borrow();
        tracing::warn!(
            running = left,
            "action runs still running at the end of the shutdown's grace are left so; the next start fails them"
        );
    }
}
