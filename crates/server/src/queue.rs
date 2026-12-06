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
//! A held agent program ([`crate::programs::ProgramService::held_programs`])
//! is a third: its intents wait and take no slot, with every limit off too
//! ([`apply_program_holds`]); a program that is probing lets only its oldest
//! ready intent through, and a pass tells the program service how many
//! intents a timed hold keeps waiting, so the daemon does not exit idle.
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

use std::collections::{HashMap, HashSet};
use std::panic::AssertUnwindSafe;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use futures::FutureExt;
use smithagents_core::agent::AgentProgram;
use smithagents_core::event::{Event, EventKind};
use smithagents_core::ids::{IntentId, RepoId};
use smithagents_core::intent::{Intent, IntentState, ItemStatus};
use tokio::sync::broadcast::{self, error::RecvError, error::TryRecvError};
use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinHandle;

use crate::events::EventBus;
use crate::intents::{IntentError, IntentService};
use crate::programs::HeldPrograms;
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

/// The queued intents the program holds leave free to start, and how many of them a timed hold
/// keeps waiting. An intent's program is its own, else `default`. A held (`blocked`) program's
/// intents are removed; of a `probing` program only the oldest intent (by `queued_at`, then id)
/// that `ready` accepts stays, so the probe never stalls behind an intent that waits for
/// something else. `ready` is asked only of a probing program's intents.
pub fn apply_program_holds(
    queued: &[Intent],
    default: AgentProgram,
    held: &HeldPrograms,
    ready: impl Fn(&Intent) -> bool,
) -> (Vec<Intent>, usize) {
    let probes = probe_intents(queued, default, held, ready);
    let mut waiting = 0;
    let mut open = Vec::new();
    for intent in queued {
        let program = intent.program.unwrap_or(default);
        if held.blocked.contains(&program) {
            if intent.state == IntentState::Queued && held.timed.contains(&program) {
                waiting += 1;
            }
            continue;
        }
        if !held.probing.contains(&program) || probes.get(&program) == Some(&intent.id) {
            open.push(intent.clone());
        }
    }
    (open, waiting)
}

/// The one intent each probing program lets through: its oldest queued intent
/// (by `queued_at`, then id) that `ready` accepts. `ready` is asked only of
/// the intents of a probing program.
fn probe_intents(
    queued: &[Intent],
    default: AgentProgram,
    held: &HeldPrograms,
    ready: impl Fn(&Intent) -> bool,
) -> HashMap<AgentProgram, IntentId> {
    let age = |intent: &Intent| (intent.queued_at, intent.id.0);
    let mut oldest: HashMap<AgentProgram, &Intent> = HashMap::new();
    for intent in queued {
        let program = intent.program.unwrap_or(default);
        if intent.state != IntentState::Queued || !held.probing.contains(&program) || !ready(intent)
        {
            continue;
        }
        let kept = oldest.entry(program).or_insert(intent);
        if age(intent) < age(kept) {
            *kept = intent;
        }
    }
    oldest
        .into_iter()
        .map(|(program, intent)| (program, intent.id))
        .collect()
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
        // The count of what a timed program hold keeps waiting is not known
        // either: 0, so a count of an earlier pass never delays the idle
        // exit. The next pass that finishes reports it again.
        if let Some(programs) = self.agents.programs() {
            programs.set_waiting(0);
        }
    }

    /// Starts the ready intents one by one, and tells the limits monitor how
    /// many a limit kept waiting (0 when nothing is queued).
    async fn start_ready(&self) -> Result<(), IntentError> {
        let mut queued = self.store.queued_intents().await?;
        if queued.is_empty() {
            self.report_waiting(0, 0);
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
                self.report_waiting(startable.waiting, startable.program_waiting);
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
    /// sample. Tells the program service, when one is connected, how many a
    /// timed program hold kept waiting: the daemon does not exit idle while
    /// any do.
    fn report_waiting(&self, intents: usize, program_intents: usize) {
        if let Some(limits) = self.agents.limits() {
            limits.set_waiting(intents);
        }
        if let Some(programs) = self.agents.programs() {
            programs.set_waiting(program_intents);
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

    const CLAUDE: AgentProgram = AgentProgram::ClaudeCode;
    const CODEX: AgentProgram = AgentProgram::Codex;

    /// A queued intent of `program`, queued `secs` after `t0`.
    fn of(program: AgentProgram, secs: i64) -> Intent {
        Intent {
            program: Some(program),
            ..queued(secs, vec![])
        }
    }

    fn held(
        blocked: &[AgentProgram],
        probing: &[AgentProgram],
        timed: &[AgentProgram],
    ) -> HeldPrograms {
        HeldPrograms {
            blocked: blocked.iter().copied().collect(),
            probing: probing.iter().copied().collect(),
            timed: timed.iter().copied().collect(),
        }
    }

    fn ids_of(intents: &[Intent]) -> Vec<IntentId> {
        intents.iter().map(|i| i.id).collect()
    }

    #[test]
    fn held_programs_leave_their_intents_out_and_the_others_in() {
        let (a, b, c) = (of(CODEX, 1), of(CLAUDE, 2), of(CODEX, 3));
        let all = [a.clone(), b.clone(), c.clone()];
        // Held until a time: the two Codex intents wait, and are counted.
        let (open, waiting) =
            apply_program_holds(&all, CLAUDE, &held(&[CODEX], &[], &[CODEX]), |_| true);
        assert_eq!((ids_of(&open), waiting), (vec![b.id], 2));
        // Held until a person acts (not timed): they wait, and are not counted.
        let (open, waiting) =
            apply_program_holds(&all, CLAUDE, &held(&[CODEX], &[], &[]), |_| true);
        assert_eq!((ids_of(&open), waiting), (vec![b.id], 0));
        // Nothing held: every intent stays, in the order given.
        let (open, waiting) = apply_program_holds(&all, CLAUDE, &HeldPrograms::default(), |_| true);
        assert_eq!((ids_of(&open), waiting), (ids_of(&all), 0));
    }

    #[test]
    fn a_probing_program_keeps_only_its_oldest_intent() {
        // Given newest first, with another program's intent between them.
        let (newest, middle, oldest) = (of(CODEX, 3), of(CLAUDE, 2), of(CODEX, 1));
        let all = [newest, middle.clone(), oldest.clone()];
        let (open, waiting) =
            apply_program_holds(&all, CLAUDE, &held(&[], &[CODEX], &[]), |_| true);
        assert_eq!(ids_of(&open), vec![middle.id, oldest.id]);
        assert_eq!(
            waiting, 0,
            "a probing program's other intents are not a timed hold's"
        );
        // Equal queue times: the lower id.
        let mut twin = of(CODEX, 1);
        twin.queued_at = oldest.queued_at;
        let first = apply_program_holds(
            &[oldest.clone(), twin.clone()],
            CLAUDE,
            &held(&[], &[CODEX], &[]),
            |_| true,
        );
        let second = apply_program_holds(
            &[twin.clone(), oldest.clone()],
            CLAUDE,
            &held(&[], &[CODEX], &[]),
            |_| true,
        );
        assert_eq!(ids_of(&first.0), ids_of(&second.0));
        assert_eq!(first.0.len(), 1);
    }

    #[test]
    fn an_intent_that_names_no_program_follows_the_default() {
        let (none, codex) = (queued(1, vec![]), of(CODEX, 2));
        let all = [none.clone(), codex.clone()];
        let held_codex = held(&[CODEX], &[], &[CODEX]);
        // The default is Codex: the intent that names none is held with it.
        let (open, waiting) = apply_program_holds(&all, CODEX, &held_codex, |_| true);
        assert_eq!((ids_of(&open), waiting), (vec![], 2));
        // The default is Claude Code: only the Codex intent is.
        let (open, waiting) = apply_program_holds(&all, CLAUDE, &held_codex, |_| true);
        assert_eq!((ids_of(&open), waiting), (vec![none.id], 1));
        // The same for the one a probing program lets through.
        let (open, _) = apply_program_holds(&all, CODEX, &held(&[], &[CODEX], &[]), |_| true);
        assert_eq!(ids_of(&open), vec![none.id]);
    }

    #[test]
    fn a_probe_skips_an_intent_that_waits_for_its_dependency() {
        let open_dependency = IntentId::new();
        let mut oldest = of(CODEX, 1);
        oldest.content.depends_on = vec![dep(open_dependency, ItemStatus::Accepted)];
        let next = of(CODEX, 2);
        let newest = of(CODEX, 3);
        let all = [oldest.clone(), next.clone(), newest];
        let resolved = HashSet::new();
        let ready = |i: &Intent| dependencies_resolved(i, &resolved);
        let probing = held(&[], &[CODEX], &[]);
        let (open, _) = apply_program_holds(&all, CLAUDE, &probing, ready);
        assert_eq!(ids_of(&open), vec![next.id], "the next oldest, and only it");
        // With no intent ready, none stays.
        let (open, _) = apply_program_holds(&[oldest], CLAUDE, &probing, ready);
        assert!(open.is_empty());
        // `ready` is asked of a probing program's intents only.
        let asked = std::cell::Cell::new(0);
        let counting = |_: &Intent| {
            asked.set(asked.get() + 1);
            true
        };
        let others = [of(CLAUDE, 1), of(CODEX, 2)];
        apply_program_holds(&others, CLAUDE, &held(&[], &[CODEX], &[]), counting);
        assert_eq!(asked.get(), 1);
    }
}
