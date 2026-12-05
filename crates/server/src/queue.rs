//! The start queue for sent intents: a `Queued` intent starts once every
//! dependency it accepted is `Resolved`, a slot under the queue limit is
//! free, and, for an intent on a repository with no source control, its
//! folder is not held (`IntentService::held_folders`); oldest `queued_at`
//! first. An intent that waits for its folder takes no slot meanwhile.
//!
//! The limits ([`crate::limits`]) are a second reason an intent waits: it
//! starts only when its accepted dependencies are resolved, its plain folder
//! is not held, no hold is on every intent, its repository's disk is not
//! under the floor, and a slot is free; an intent held by its folder or by
//! its repository's disk takes no slot. The scheduler and Send decide alike,
//! through `IntentService::startable`.
//!
//! One background task ([`Scheduler`]) makes those decisions in passes. A pass
//! runs at startup, on [`SchedulerHandle::kick`] (or a [`Kicker`] clone), and
//! after `AgentUpdated` bus events, since an agent leaving `Working`/`Quiet`
//! frees a slot and the folder its turn held, `AgentClosed` events, since
//! closing an agent left attached to an intent lets that intent start, and
//! closing the agent of a sent intent frees its folder, and `SecretsUpdated`
//! events, since a start that failed because the agent's environment did
//! not resolve succeeds once a check, a write or a changed file finds it
//! resolving. A start that fails again for it finds the variables as they
//! were found before, so the secrets service publishes nothing and no pass
//! is woken: a queued intent whose environment does not resolve is tried
//! once a pass, never in a loop. A pass tells the limits monitor how many
//! intents a limit kept waiting (a pass that fails, that it failed); while
//! any do, the monitor kicks the scheduler after each sample, so an intent
//! starts within a sample of its hold's end with no other call. Triggers
//! that arrive while a pass runs coalesce into one more pass after it, so
//! none is lost and passes never overlap. Each pass also holds the intent
//! service's start lock, which `IntentService::send` takes too, so the
//! limit is checked and used atomically by both. A pass that panics is
//! logged, as a fixed text, and the scheduler keeps running.
//!
//! The slot rule (spec: "Agents working at once"): `running` counts every
//! agent with a turn in flight (`Working` or `Quiet`), whatever started it:
//! an intent (`Sent`, or already `Resolved` while its agent still works) or
//! the user directly. Only intent starts wait for a slot; an agent the user
//! messages directly is never held back, but takes a slot while it replies.

use std::collections::HashSet;
use std::panic::AssertUnwindSafe;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use futures::FutureExt;
use smithagents_core::event::{Event, EventKind};
use smithagents_core::ids::{IntentId, RepoId};
use smithagents_core::intent::{Intent, IntentState, ItemStatus};
use tokio::sync::broadcast::{self, error::RecvError, error::TryRecvError};
use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinHandle;

use crate::events::EventBus;
use crate::intents::{IntentError, IntentService};
use crate::service::AgentService;
use crate::store::{Store, StoreError};

/// The ids of the `Queued` intents to start now, oldest `queued_at` first: those
/// whose accepted dependencies are all in `resolved` and whose repository is
/// not in `held`, at most `limit - running` of them. `limit` `None` (or
/// `Some(0)`) means no limit. Intents in other states are ignored.
pub fn next_startable(
    queued: &[Intent],
    resolved: &HashSet<IntentId>,
    running: usize,
    limit: Option<u32>,
    held: &HashSet<RepoId>,
) -> Vec<IntentId> {
    let free = match limit.filter(|&n| n > 0) {
        Some(n) => usize::try_from(n)
            .unwrap_or(usize::MAX)
            .saturating_sub(running),
        None => usize::MAX,
    };
    let mut ready: Vec<&Intent> = queued
        .iter()
        .filter(|i| i.state == IntentState::Queued && dependencies_resolved(i, resolved))
        .filter(|i| !held.contains(&i.repo_id))
        .collect();
    ready.sort_by_key(|i| (i.queued_at, i.id.0));
    ready.into_iter().take(free).map(|i| i.id).collect()
}

/// Every accepted depends-on item points at a resolved intent. Dropped items
/// are ignored (pending ones cannot exist once an intent is complete), and so
/// is an item without a target, which review never lets anyone accept.
pub fn dependencies_resolved(intent: &Intent, resolved: &HashSet<IntentId>) -> bool {
    intent
        .content
        .depends_on
        .iter()
        .filter(|d| d.status == ItemStatus::Accepted)
        .filter_map(|d| d.intent_ref)
        .all(|target| resolved.contains(&target))
}

/// Ids of every `Resolved` intent.
pub(crate) async fn resolved_ids(store: &Store) -> Result<HashSet<IntentId>, StoreError> {
    store.resolved_intent_ids().await
}

/// Agents with a turn in flight, intent-started or not. An agent counts from
/// the moment its message is accepted (before the turn's task records
/// `Working`) until the turn's final state is recorded, so a start is counted
/// at once and the slot frees exactly when the turn ends.
pub(crate) fn running_count(agents: &AgentService) -> usize {
    agents.running_agent_count()
}

enum Msg {
    Kick,
    /// Run a pass and report when it has finished.
    Pass(oneshot::Sender<()>),
    Shutdown,
}

/// Receiver half of [`channel`], handed to [`Scheduler::spawn`].
pub struct SchedulerRx {
    kicker: Kicker,
    rx: mpsc::UnboundedReceiver<Msg>,
}

/// Pre-creates the scheduler channel so [`LimitsMonitor::new`] and
/// [`IntentService::new`] can receive [`Kicker`] at construction time.
pub fn channel() -> (Kicker, SchedulerRx) {
    let (tx, rx) = mpsc::unbounded_channel();
    let kicker = Kicker { tx };
    (kicker.clone(), SchedulerRx { kicker, rx })
}

/// Wakes the scheduler for a pass; cheap to clone, never blocks. Kicks that
/// arrive while a pass runs coalesce into one more pass.
#[derive(Clone)]
pub struct Kicker {
    tx: mpsc::UnboundedSender<Msg>,
}

impl Kicker {
    pub fn kick(&self) {
        // An error only means the scheduler has stopped.
        let _ = self.tx.send(Msg::Kick);
    }
}

/// Owns the scheduler task: dropping it stops the task, as does
/// [`Self::shutdown`], which also waits for a pass in progress to finish.
pub struct SchedulerHandle {
    kicker: Kicker,
    passing: Arc<AtomicBool>,
    task: Option<JoinHandle<()>>,
}

impl SchedulerHandle {
    /// Returns a shared flag that is `true` while a scheduler pass is active
    /// (including the initial startup pass before its first poll).
    pub fn busy_flag(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.passing)
    }

    pub fn kick(&self) {
        self.kicker.kick();
    }

    pub fn kicker(&self) -> Kicker {
        self.kicker.clone()
    }

    /// Runs a pass after any in progress, and returns once it has finished.
    pub async fn run_pass(&self) {
        let (tx, rx) = oneshot::channel();
        if self.kicker.tx.send(Msg::Pass(tx)).is_ok() {
            // An error only means the scheduler stopped meanwhile.
            let _ = rx.await;
        }
    }

    /// Stops the task once any pass in progress has finished.
    pub async fn shutdown(mut self) {
        let _ = self.kicker.tx.send(Msg::Shutdown);
        if let Some(task) = self.task.take() {
            if let Err(e) = task.await {
                // A panic's message can hold anything the task held.
                if e.is_panic() {
                    tracing::error!("queue scheduler panicked");
                }
            }
        }
    }
}

impl Drop for SchedulerHandle {
    fn drop(&mut self) {
        if let Some(task) = self.task.take() {
            // A start in progress runs on its own task and is not cut short.
            task.abort();
        }
    }
}

/// What woke the scheduler.
enum Wake {
    Msg(Option<Msg>),
    /// An agent was updated or closed, or the secrets changed.
    AgentChanged,
    BusClosed,
}

pub struct Scheduler {
    intents: IntentService,
    agents: AgentService,
    store: Store,
    passing: Arc<AtomicBool>,
    /// Whether the last pass failed, so a run of failed passes is logged
    /// once.
    failing: bool,
}

struct PassGuard<'a>(&'a AtomicBool);

impl Drop for PassGuard<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

impl Scheduler {
    /// Pre-creates the scheduler channel so [`LimitsMonitor::new`] and
    /// [`IntentService::new`] can receive [`Kicker`] at construction time.
    pub fn channel() -> (Kicker, SchedulerRx) {
        channel()
    }

    /// Spawns the scheduler task using a pre-created [`SchedulerRx`] from [`channel`],
    /// running a first pass at once.
    pub fn spawn(
        rx: SchedulerRx,
        intents: IntentService,
        agents: AgentService,
        store: Store,
        bus: EventBus,
    ) -> SchedulerHandle {
        let SchedulerRx { kicker, rx } = rx;
        // Subscribed before the first pass, so no agent update after it is missed.
        let events = match bus.subscribe(None) {
            Ok(sub) => Some(sub.live),
            Err(e) => {
                tracing::error!("queue scheduler cannot follow agent updates: {e}");
                None
            }
        };
        let passing = Arc::new(AtomicBool::new(true));
        let scheduler = Scheduler {
            intents,
            agents,
            store,
            passing: Arc::clone(&passing),
            failing: false,
        };
        let task = tokio::spawn(scheduler.run(rx, events));
        SchedulerHandle {
            kicker,
            passing,
            task: Some(task),
        }
    }

    async fn run(
        mut self,
        mut rx: mpsc::UnboundedReceiver<Msg>,
        mut events: Option<broadcast::Receiver<Event>>,
    ) {
        self.pass().await;
        let mut waiters: Vec<oneshot::Sender<()>> = Vec::new();
        loop {
            let wake = tokio::select! {
                msg = rx.recv() => Wake::Msg(msg),
                wake = next_agent_update(events.as_mut()) => wake,
            };
            match wake {
                // Every sender gone, or asked to stop.
                Wake::Msg(None | Some(Msg::Shutdown)) => return,
                Wake::Msg(Some(Msg::Pass(waiter))) => waiters.push(waiter),
                Wake::Msg(Some(Msg::Kick)) | Wake::AgentChanged => {}
                Wake::BusClosed => {
                    events = None;
                    continue;
                }
            }
            // Fold everything already waiting into this one pass.
            loop {
                match rx.try_recv() {
                    Ok(Msg::Kick) => {}
                    Ok(Msg::Pass(waiter)) => waiters.push(waiter),
                    Ok(Msg::Shutdown) => return,
                    Err(_) => break,
                }
            }
            if let Some(live) = events.as_mut() {
                loop {
                    match live.try_recv() {
                        Ok(_) | Err(TryRecvError::Lagged(_)) => {}
                        Err(TryRecvError::Empty) => break,
                        Err(TryRecvError::Closed) => {
                            events = None;
                            break;
                        }
                    }
                }
            }
            self.pass().await;
            for waiter in waiters.drain(..) {
                let _ = waiter.send(());
            }
        }
    }

    /// One pass; errors are logged ([`IntentError::logged`]), and the next
    /// trigger tries again. A panic (in a start, say) is caught and logged
    /// too, so it cannot end the scheduler task; the locks the pass held are
    /// released as it unwinds. A panic is logged as a fixed text: its
    /// message can hold anything the start held.
    /// A run of failed passes is logged once, at its first (the others at
    /// `debug`), and once when a pass succeeds again: while a limit is on,
    /// each sample runs the pass again. A pass that fails tells the limits
    /// monitor so, since the count it would have reported is not known.
    async fn pass(&mut self) {
        self.passing.store(true, Ordering::Release);
        let _guard = PassGuard(&self.passing);
        let _starts = self.intents.lock_starts().await;
        let outcome = AssertUnwindSafe(self.start_ready()).catch_unwind().await;
        let was_failing = self.failing;
        self.failing = !matches!(outcome, Ok(Ok(())));
        match outcome {
            Ok(Ok(())) => {
                if was_failing {
                    tracing::info!("queue passes succeed again");
                }
                return;
            }
            Ok(Err(e)) if was_failing => tracing::debug!("queue pass failed: {}", e.logged()),
            Ok(Err(e)) => tracing::warn!(
                "queue pass failed: {}; until a pass succeeds, failures are logged at debug",
                e.logged()
            ),
            Err(_panic) if was_failing => tracing::debug!("queue pass panicked"),
            Err(_panic) => tracing::error!(
                "queue pass panicked; until a pass succeeds, failures are logged at debug"
            ),
        }
        if let Some(limits) = self.agents.limits() {
            limits.pass_failed().await;
        }
    }

    /// Starts the ready intents one by one, and tells the limits monitor how
    /// many a limit kept waiting (0 when nothing is queued).
    async fn start_ready(&self) -> Result<(), IntentError> {
        let mut queued = self.store.queued_intents().await?;
        if queued.is_empty() {
            self.report_waiting(0);
            return Ok(());
        }
        let resolved = resolved_ids(&self.store).await?;
        loop {
            // Decided afresh for each start: the agent just started holds its
            // slot (and, in place, its folder) already, its start spaces the
            // next while starts are spaced, and any turn that ended meanwhile
            // has freed a slot.
            let startable = self.intents.startable(&queued, &resolved).await?;
            let Some(&id) = startable.now.first() else {
                self.report_waiting(startable.waiting);
                return Ok(());
            };
            queued.retain(|i| i.id != id);
            // A failed start keeps the intent queued; the next candidate may
            // still take the slot. A failure the start recorded as the
            // intent's error it has logged itself: at warn, and at debug
            // while the same error repeats.
            match self.intents.try_start(id).await {
                Ok(_) => {}
                Err(failure) if failure.recorded => tracing::debug!(
                    intent_id = %id,
                    "could not start a queued intent: {}",
                    failure.error.logged()
                ),
                Err(failure) => tracing::warn!(
                    intent_id = %id,
                    "could not start a queued intent: {}",
                    failure.error.logged()
                ),
            }
        }
    }

    /// Tells the limits monitor, when one is connected, how many intents a
    /// limit kept waiting: while any do, it wakes the scheduler after each
    /// sample.
    fn report_waiting(&self, intents: usize) {
        if let Some(limits) = self.agents.limits() {
            limits.set_waiting(intents);
        }
    }
}

/// Waits for an `AgentUpdated`, `AgentClosed` or `SecretsUpdated` event (or
/// a lag, which may have hidden one).
async fn next_agent_update(events: Option<&mut broadcast::Receiver<Event>>) -> Wake {
    let Some(live) = events else {
        return std::future::pending().await;
    };
    loop {
        match live.recv().await {
            Ok(Event {
                kind:
                    EventKind::AgentUpdated(_)
                    | EventKind::AgentClosed { .. }
                    | EventKind::SecretsUpdated {}
                    | EventKind::ProgramsUpdated {},
                ..
            }) => return Wake::AgentChanged,
            Ok(_) => {}
            Err(RecvError::Lagged(_)) => return Wake::AgentChanged,
            Err(RecvError::Closed) => return Wake::BusClosed,
        }
    }
}

#[cfg(test)]
mod tests {
    use chrono::{DateTime, TimeDelta, Utc};
    use smithagents_core::ids::{ItemId, RepoId};
    use smithagents_core::intent::{Content, IntentKind, Item, Phase, Seed, SeedSource};

    use super::*;

    fn t0() -> DateTime<Utc> {
        "2026-11-24T10:00:00Z".parse().unwrap()
    }

    fn dep(target: IntentId, status: ItemStatus) -> Item {
        Item {
            id: ItemId::new(),
            text: "dep".into(),
            status,
            edited: false,
            intent_ref: Some(target),
            fixed: false,
        }
    }

    /// A queued intent, queued `secs` after `t0`.
    fn queued(secs: i64, deps: Vec<Item>) -> Intent {
        Intent {
            id: IntentId::new(),
            repo_id: RepoId::new(),
            slug: format!("q{secs}"),
            state: IntentState::Queued,
            phase: Phase::Review,
            seed: Seed {
                kind: None,
                source: SeedSource::Text,
                text: "s".into(),
            },
            content: Content {
                title: "T".into(),
                kind: IntentKind::Task,
                current_behavior: String::new(),
                questions: vec![],
                preconditions: vec![],
                criteria: vec![],
                stories: vec![],
                depends_on: deps,
            },
            agent_id: None,
            created_at: t0(),
            updated_at: t0(),
            queued_at: Some(t0() + TimeDelta::seconds(secs)),
            sent_at: None,
            resolved_at: None,
            last_start_error: None,
            base_branch: None,
            origin: None,
            program: None,
        }
    }

    fn ids(intents: &[&Intent]) -> Vec<IntentId> {
        intents.iter().map(|i| i.id).collect()
    }

    /// No folder held.
    fn free() -> HashSet<RepoId> {
        HashSet::new()
    }

    #[test]
    fn oldest_ready_first_up_to_the_free_slots() {
        let (a, b, c) = (queued(3, vec![]), queued(1, vec![]), queued(2, vec![]));
        let all = [a.clone(), b.clone(), c.clone()];
        let none = HashSet::new();
        let held = free();
        assert_eq!(
            next_startable(&all, &none, 0, None, &held),
            ids(&[&b, &c, &a])
        );
        assert_eq!(
            next_startable(&all, &none, 0, Some(2), &held),
            ids(&[&b, &c])
        );
        assert_eq!(next_startable(&all, &none, 1, Some(2), &held), ids(&[&b]));
        assert!(next_startable(&all, &none, 2, Some(2), &held).is_empty());
        assert!(next_startable(&all, &none, 5, Some(2), &held).is_empty());
        // Some(0) is no limit, like None.
        assert_eq!(next_startable(&all, &none, 9, Some(0), &held).len(), 3);
        assert!(next_startable(&[], &none, 0, None, &held).is_empty());
    }

    #[test]
    fn only_accepted_dependencies_must_be_resolved() {
        let (done, open) = (IntentId::new(), IntentId::new());
        let resolved: HashSet<IntentId> = [done].into();
        let waits = queued(
            1,
            vec![
                dep(done, ItemStatus::Accepted),
                dep(open, ItemStatus::Accepted),
            ],
        );
        let ready = queued(2, vec![dep(done, ItemStatus::Accepted)]);
        let dropped = queued(3, vec![dep(open, ItemStatus::Dropped)]);
        let all = [waits.clone(), ready.clone(), dropped.clone()];
        assert_eq!(
            next_startable(&all, &resolved, 0, None, &free()),
            ids(&[&ready, &dropped])
        );
        // A waiting intent never takes a slot from a ready one behind it.
        assert_eq!(
            next_startable(&all, &resolved, 0, Some(1), &free()),
            ids(&[&ready])
        );
        let both: HashSet<IntentId> = [done, open].into();
        assert_eq!(next_startable(&all, &both, 0, None, &free()).len(), 3);
    }

    #[test]
    fn intents_not_queued_are_ignored() {
        let mut sent = queued(1, vec![]);
        sent.state = IntentState::Sent;
        let q = queued(2, vec![]);
        assert_eq!(
            next_startable(&[sent, q.clone()], &HashSet::new(), 0, None, &free()),
            ids(&[&q])
        );
    }

    #[test]
    fn equal_queue_times_keep_a_stable_order() {
        let a = queued(1, vec![]);
        let mut b = queued(1, vec![]);
        b.queued_at = a.queued_at;
        let first = next_startable(&[a.clone(), b.clone()], &HashSet::new(), 0, None, &free());
        let second = next_startable(&[b, a], &HashSet::new(), 0, None, &free());
        assert_eq!(first, second);
    }

    #[test]
    fn an_intent_on_a_held_folder_waits_and_takes_no_slot() {
        let (p, g) = (RepoId::new(), RepoId::new());
        let on = |repo: RepoId, secs: i64| Intent {
            repo_id: repo,
            ..queued(secs, vec![])
        };
        // Oldest first: a and b on the plain folder P, c on repository G.
        let (a, b, c) = (on(p, 1), on(p, 2), on(g, 3));
        let all = [a.clone(), b, c.clone()];
        let resolved = HashSet::new();
        assert_eq!(
            next_startable(&all, &resolved, 0, Some(1), &HashSet::from([p])),
            vec![c.id]
        );
        assert_eq!(
            next_startable(&all, &resolved, 0, Some(1), &free()),
            vec![a.id]
        );
    }
}
