//! The sign-in service: what this daemon knows of each sign-in it holds or
//! uses, one row each, and how often it looks again.
//!
//! A sign-in is a pointer, never a credential: the daemon persists none.
//! What the service keeps in the database is its own record of settings
//! ([`record`]), under one key of the `settings` table. The rows themselves
//! are derived from what the daemon already reads ([`rows`]).

pub mod claude;
pub mod declared;
pub mod record;
pub mod rows;
pub mod sources;

use std::collections::{HashMap, HashSet};
use std::panic::AssertUnwindSafe;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use futures::future::{join_all, BoxFuture, FutureExt, Shared};
use smithagents_core::event::EventKind;
use smithagents_core::sign_ins::{
    Account, EndsBy, SignIn, SignInKind, SignInState, SignInsOverview, INTERVAL_CHOICES,
};
use tokio::sync::Semaphore;
use tokio_util::sync::CancellationToken;
use tokio_util::task::TaskTracker;

use crate::events::{EventBus, WeakEventBus};
use crate::store::StoreError;
use record::SignInsRecord;

/// How many rows are checked at once.
const AT_ONCE: usize = 4;

/// What one check found: a state, the sentence that goes with it, when it
/// was made and, for a check that read an answer, what the answer held.
#[derive(Debug, Clone, PartialEq)]
pub struct Checked {
    pub state: SignInState,
    pub message: Option<String>,
    pub at: DateTime<Utc>,
    pub readings: Option<Readings>,
}

/// What a check read beyond the state. The account prints as `Some(..)`.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Readings {
    /// One of Claude Code's six spellings of `authMethod`.
    pub auth_method: Option<String>,
    pub account: Option<Account>,
    pub ends_at: Option<DateTime<Utc>>,
    pub ends_by: Option<EndsBy>,
}

/// One row of the overview, and what a check of it runs. A plan holds no
/// manifest and nothing that could put one on the wire: only the row and the
/// words of a check.
#[derive(Debug, Clone, PartialEq)]
pub struct RowPlan {
    pub row: SignIn,
    pub check: RowCheck,
}

/// What a check of one row runs.
#[derive(Debug, Clone, PartialEq)]
pub enum RowCheck {
    /// Nothing runs: the agents row of a program this daemon cannot run
    /// (agy and Codex).
    None,
    /// `claude auth status --json`.
    ClaudeCode,
    /// A1's check of these plugins' secrets, then the declared check, if
    /// any.
    Plugin {
        /// The ids of the plugins whose secrets are checked.
        secrets_of: Vec<String>,
        declared: Option<DeclaredCheck>,
    },
}

/// The check a built-in plugin declares in `[sign_in.command]`: one of its
/// commands, run with `args`, whose exit status alone is read.
#[derive(Debug, Clone, PartialEq)]
pub struct DeclaredCheck {
    pub plugin_id: String,
    /// What the sign-in is called (the row's name).
    pub name: String,
    /// The plugin command's name.
    pub command: String,
    /// The plugin command's label.
    pub label: String,
    pub args: Vec<String>,
    /// The exit codes that mean signed out.
    pub signed_out_exit: Vec<i32>,
}

/// What the service reads of the daemon, and where it keeps its record. The
/// daemon's own is [`sources::DaemonSources`]; the timing tests give a fake.
#[async_trait]
pub trait SignInSources: Send + Sync + 'static {
    /// Every row now, [`rows::ordered`]; runs nothing.
    async fn rows(&self) -> Vec<RowPlan>;

    /// Runs `row`'s check. `None` when it has nothing of its own to
    /// remember (a plugin row with A1's check alone: the next `rows` shows
    /// it). Never signs in or out.
    async fn check(&self, row: &RowPlan) -> Option<Checked>;

    /// The record of the service's settings.
    async fn load(&self) -> SignInsRecord;

    /// Writes the record.
    ///
    /// # Errors
    /// The store's, when the record cannot be written.
    async fn save(&self, record: &SignInsRecord) -> Result<(), StoreError>;
}

/// Why a request of the service was refused.
#[derive(Debug, thiserror::Error)]
pub enum SignInError {
    #[error("no sign-in by that id")]
    NotFound,
    #[error("The interval is 5, 15, 30, 60, 240 or 1440 minutes, or null for only when asked.")]
    InvalidInterval,
    #[error("The sign-in settings could not be saved.")]
    Save(#[source] StoreError),
}

/// The check of one row that is under way: every asker of it holds a clone.
type Flight = Shared<BoxFuture<'static, ()>>;

#[derive(Default)]
struct State {
    /// The last check of each row.
    lasts: HashMap<String, Checked>,
    /// The rows marked `checking`.
    checking: HashSet<String>,
    /// The check of each row that is under way.
    flights: HashMap<String, Flight>,
    /// The overview last published (or set as the baseline).
    published: Option<SignInsOverview>,
    /// The record, once read.
    record: Option<SignInsRecord>,
}

struct Inner {
    sources: Arc<dyn SignInSources>,
    bus: WeakEventBus,
    cancel: CancellationToken,
    /// Every check runs on it, never on the daemon's own task scope: a check
    /// never keeps the daemon from its idle exit.
    tracker: TaskTracker,
    permits: Semaphore,
    /// How many checks wait for one of the places.
    waiting: AtomicUsize,
    state: Mutex<State>,
    /// One settings change at a time.
    settings: tokio::sync::Mutex<()>,
}

/// The sign-in service: the overview of this daemon's sign-ins, a check of
/// one row or all, and the interval setting.
#[derive(Clone)]
pub struct SignInService {
    inner: Arc<Inner>,
}

impl SignInService {
    /// A service over `sources`, publishing on `bus` and stopping its checks
    /// when `cancel` is cancelled.
    pub fn new(
        sources: Arc<dyn SignInSources>,
        bus: &EventBus,
        cancel: CancellationToken,
    ) -> SignInService {
        SignInService {
            inner: Arc::new(Inner {
                sources,
                bus: bus.downgrade(),
                cancel,
                tracker: TaskTracker::new(),
                permits: Semaphore::new(AT_ONCE),
                waiting: AtomicUsize::new(0),
                state: Mutex::new(State::default()),
                settings: tokio::sync::Mutex::new(()),
            }),
        }
    }

    /// Derives the rows again, merges each with its last check, publishes
    /// when changed.
    pub async fn overview(&self) -> SignInsOverview {
        self.inner.current().await
    }

    /// Runs the checks of `id`, or of every row with one, and returns when
    /// they ended; a row already being checked is joined, not checked again.
    ///
    /// # Errors
    /// [`SignInError::NotFound`] for an id the overview does not hold.
    pub async fn check_now(&self, id: Option<&str>) -> Result<(), SignInError> {
        let flights = self.inner.begin(id).await?;
        join_all(flights).await;
        Ok(())
    }

    /// Marks the rows `checking`, publishes, and returns; the checks run in
    /// tasks of their own.
    ///
    /// # Errors
    /// [`SignInError::NotFound`], before anything is marked.
    pub async fn request_check(&self, id: Option<&str>) -> Result<(), SignInError> {
        self.inner.begin(id).await.map(drop)
    }

    /// How many askers hold the check of `id` that is under way (the
    /// service's own copy counts); 0 when none is.
    #[cfg(test)]
    fn askers(&self, id: &str) -> usize {
        let state = self.inner.lock();
        state
            .flights
            .get(id)
            .and_then(Shared::strong_count)
            .unwrap_or(0)
    }

    /// How many checks wait for one of the four places.
    #[cfg(test)]
    fn waiting(&self) -> usize {
        self.inner.waiting.load(Ordering::SeqCst)
    }

    /// Sets how often the daemon checks, in minutes; `None` is only when
    /// asked.
    ///
    /// # Errors
    /// [`SignInError::InvalidInterval`] for a number that is not a choice;
    /// [`SignInError::Save`].
    pub async fn set_interval(&self, interval_mins: Option<u32>) -> Result<(), SignInError> {
        if interval_mins.is_some_and(|mins| !INTERVAL_CHOICES.contains(&mins)) {
            return Err(SignInError::InvalidInterval);
        }
        let _one_change = self.inner.settings.lock().await;
        let mut record = self.inner.record().await;
        record.interval_mins = interval_mins;
        self.inner
            .sources
            .save(&record)
            .await
            .map_err(SignInError::Save)?;
        self.inner.lock().record = Some(record);
        self.inner.current().await;
        Ok(())
    }
}

/// The row as a person reads it: the plan's row with its last check merged
/// in. An agents row takes the last check's state, sentence, time and
/// readings. A plugin or provider row is the worse of what its secrets say
/// and what its check said, with the worse one's sentence (the secrets' on a
/// tie) and the newer time; secrets nothing has looked at say nothing.
fn merged(plan: &RowPlan, last: Option<&Checked>, checking: bool) -> SignIn {
    let mut row = plan.row.clone();
    row.checking = checking;
    let Some(last) = last else {
        return row;
    };
    if row.kind == SignInKind::Agents {
        row.state = last.state;
        row.message = last.message.clone();
        row.checked_at = Some(last.at);
        if let Some(agents) = row.agents.as_mut() {
            let readings = last.readings.clone().unwrap_or_default();
            agents.auth_method = readings.auth_method;
            agents.account = readings.account;
            agents.ends_at = readings.ends_at;
            agents.ends_by = readings.ends_by;
        }
        return row;
    }
    let check_wins = row.state == SignInState::Unchecked
        || (last.state != row.state && last.state.worse(row.state) == last.state);
    if check_wins {
        row.state = last.state;
        row.message = last.message.clone();
    }
    row.checked_at = row.checked_at.max(Some(last.at));
    row
}

impl Inner {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The record: the one held, else the one read now.
    async fn record(&self) -> SignInsRecord {
        let held = self.lock().record.clone();
        if let Some(record) = held {
            return record;
        }
        let loaded = self.sources.load().await;
        self.lock().record.get_or_insert(loaded).clone()
    }

    /// The overview of `rows`, published when it differs from the one last
    /// published; the first one only sets the baseline. A row that is no
    /// longer derived loses its last check.
    fn publish(&self, rows: &[RowPlan], record: &SignInsRecord) -> SignInsOverview {
        let mut guard = self.lock();
        let state = &mut *guard;
        state
            .lasts
            .retain(|id, _| rows.iter().any(|plan| plan.row.id == *id));
        let overview = SignInsOverview {
            interval_mins: record.interval_mins(),
            sign_ins: rows
                .iter()
                .map(|plan| {
                    let id = &plan.row.id;
                    merged(plan, state.lasts.get(id), state.checking.contains(id))
                })
                .collect(),
        };
        let changed = state
            .published
            .as_ref()
            .is_some_and(|published| *published != overview);
        state.published = Some(overview.clone());
        drop(guard);
        if changed {
            if let Some(bus) = self.bus.upgrade() {
                bus.publish(EventKind::SignInsUpdated {});
            }
        }
        overview
    }

    /// The overview now.
    async fn current(&self) -> SignInsOverview {
        let rows = self.sources.rows().await;
        let record = self.record().await;
        self.publish(&rows, &record)
    }

    /// Marks the rows to check `checking`, publishes, and starts the check
    /// of each that is not under way; answers what to wait for.
    async fn begin(self: &Arc<Self>, id: Option<&str>) -> Result<Vec<Flight>, SignInError> {
        let rows = self.sources.rows().await;
        let targets: Vec<&RowPlan> = match id {
            Some(id) => vec![rows
                .iter()
                .find(|plan| plan.row.id == id)
                .ok_or(SignInError::NotFound)?],
            None => rows.iter().collect(),
        };
        let record = self.record().await;
        // The baseline, before anything is marked.
        self.publish(&rows, &record);
        let flights = {
            let mut state = self.lock();
            targets
                .into_iter()
                .filter(|plan| plan.check != RowCheck::None)
                .map(|plan| self.flight(&mut state, plan))
                .collect()
        };
        self.publish(&rows, &record);
        Ok(flights)
    }

    /// The check of `plan`'s row that is under way, or a new one, run on
    /// the tracker so that it ends even when nobody waits for it.
    fn flight(self: &Arc<Self>, state: &mut State, plan: &RowPlan) -> Flight {
        let id = &plan.row.id;
        if let Some(flight) = state.flights.get(id) {
            return flight.clone();
        }
        state.checking.insert(id.clone());
        let task = self.tracker.spawn(run_row(self.clone(), plan.clone()));
        let flight = async move {
            // A task that panicked has nothing to say; its row is cleared
            // by `run_row` or not at all.
            let _ended = task.await;
        }
        .boxed()
        .shared();
        state.flights.insert(id.clone(), flight.clone());
        flight
    }

    /// One check, within one of the four places. `None` when none could be
    /// had.
    async fn checked_once(&self, plan: &RowPlan) -> Option<Option<Checked>> {
        self.waiting.fetch_add(1, Ordering::SeqCst);
        let place = self.permits.acquire().await;
        self.waiting.fetch_sub(1, Ordering::SeqCst);
        let _place = place.ok()?;
        Some(self.sources.check(plan).await)
    }
}

/// Clears a row's `checking` and its flight when its check's task ends in
/// any way: normally through [`Clearing::finish`], else (a panic, a task
/// dropped) when it is dropped, so a row is never left `checking` with a
/// dead flight that every later check would join.
struct Clearing {
    inner: Arc<Inner>,
    id: String,
    done: bool,
}

impl Clearing {
    /// Stores `checked` (if any), then clears the row, in one step.
    fn finish(&mut self, checked: Option<Checked>) {
        let mut state = self.inner.lock();
        if let Some(checked) = checked {
            state.lasts.insert(self.id.clone(), checked);
        }
        state.checking.remove(&self.id);
        state.flights.remove(&self.id);
        self.done = true;
    }
}

impl Drop for Clearing {
    fn drop(&mut self) {
        if !self.done {
            self.finish(None);
        }
    }
}

/// One check; a panic in it is an ordinary end with nothing to store (said
/// by the row's id and one fixed word), so the row is published like any
/// other end.
async fn checked_or_crashed(inner: &Inner, plan: &RowPlan) -> Option<Option<Checked>> {
    let ended = AssertUnwindSafe(inner.checked_once(plan))
        .catch_unwind()
        .await;
    ended.unwrap_or_else(|_| {
        tracing::warn!(row = %plan.row.id, end = "crashed", "a sign-in was checked");
        Some(None)
    })
}

/// Runs the check of one row, stores its result and clears `checking` in one
/// step, then publishes. A cancelled check records nothing.
async fn run_row(inner: Arc<Inner>, plan: RowPlan) {
    let mut clearing = Clearing {
        inner: inner.clone(),
        id: plan.row.id.clone(),
        done: false,
    };
    let ended = tokio::select! {
        biased;
        () = inner.cancel.cancelled() => None,
        ended = checked_or_crashed(&inner, &plan) => ended,
    };
    let published = ended.is_some();
    clearing.finish(ended.flatten());
    if published {
        inner.current().await;
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::Duration;

    use smithagents_core::agent::AgentProgram;
    use smithagents_core::event::EventKind;
    use smithagents_core::sign_ins::SignInKind;
    use tokio::sync::{broadcast, watch};

    use super::rows::{agents_row, AgentsFacts};
    use super::*;

    /// A count a test can wait on without a sleep.
    struct Counter(watch::Sender<usize>);

    impl Counter {
        fn new() -> Counter {
            Counter(watch::channel(0).0)
        }

        fn add(&self) {
            self.0.send_modify(|n| *n += 1);
        }

        fn sub(&self) {
            self.0.send_modify(|n| *n -= 1);
        }

        fn get(&self) -> usize {
            *self.0.borrow()
        }

        async fn until(&self, n: usize) {
            let mut rx = self.0.subscribe();
            rx.wait_for(|now| *now >= n)
                .await
                .unwrap_or_else(|e| panic!("the counter ended: {e}"));
        }
    }

    /// A [`SignInSources`] with no store and no process: its rows are set by
    /// the test, its check counts calls per id, waits on a gate the test
    /// opens, tracks the most checks running at once and answers what the
    /// test set; its record is kept in memory.
    struct Fake {
        rows: Mutex<Vec<RowPlan>>,
        answers: Mutex<HashMap<String, Checked>>,
        fallback: Mutex<Option<Checked>>,
        calls: Mutex<HashMap<String, usize>>,
        rows_asked: Counter,
        running: Counter,
        most: Counter,
        total: Counter,
        gate: watch::Sender<bool>,
        record: Mutex<SignInsRecord>,
        saves_fail: AtomicBool,
        /// The ids whose check panics when it gets past the gate.
        panics: Mutex<HashSet<String>>,
    }

    impl Fake {
        fn new(rows: Vec<RowPlan>, open: bool) -> Arc<Fake> {
            Arc::new(Fake {
                rows: Mutex::new(rows),
                answers: Mutex::default(),
                fallback: Mutex::new(None),
                calls: Mutex::default(),
                rows_asked: Counter::new(),
                running: Counter::new(),
                most: Counter::new(),
                total: Counter::new(),
                gate: watch::channel(open).0,
                record: Mutex::new(SignInsRecord::default()),
                saves_fail: AtomicBool::new(false),
                panics: Mutex::default(),
            })
        }

        fn calls(&self, id: &str) -> usize {
            let calls = self.calls.lock().unwrap();
            calls.get(id).copied().unwrap_or(0)
        }

        fn open_gate(&self) {
            self.gate.send_replace(true);
        }

        fn open_gate_with(&self, checked: Checked) {
            *self.fallback.lock().unwrap() = Some(checked);
            self.open_gate();
        }

        fn answer_with(&self, id: &str, checked: Checked) {
            self.answers.lock().unwrap().insert(id.to_owned(), checked);
        }

        fn set_rows(&self, rows: Vec<RowPlan>) {
            *self.rows.lock().unwrap() = rows;
        }

        fn saved(&self) -> SignInsRecord {
            self.record.lock().unwrap().clone()
        }

        fn panic_on(&self, id: &str, yes: bool) {
            let mut panics = self.panics.lock().unwrap();
            if yes {
                panics.insert(id.to_owned());
            } else {
                panics.remove(id);
            }
        }

        fn fail_saves(&self) {
            self.saves_fail.store(true, Ordering::SeqCst);
        }
    }

    #[async_trait]
    impl SignInSources for Fake {
        async fn rows(&self) -> Vec<RowPlan> {
            self.rows_asked.add();
            self.rows.lock().unwrap().clone()
        }

        async fn check(&self, row: &RowPlan) -> Option<Checked> {
            let id = row.row.id.clone();
            *self.calls.lock().unwrap().entry(id.clone()).or_default() += 1;
            self.total.add();
            self.running.add();
            let now = self.running.get();
            self.most.0.send_modify(|most| *most = (*most).max(now));
            let mut gate = self.gate.subscribe();
            gate.wait_for(|open| *open)
                .await
                .unwrap_or_else(|e| panic!("the gate ended: {e}"));
            self.running.sub();
            let panics = self.panics.lock().unwrap().contains(&id);
            assert!(!panics, "a made-up panic of the check of {id}");
            let answer = self.answers.lock().unwrap().get(&id).cloned();
            answer
                .or_else(|| self.fallback.lock().unwrap().clone())
                .or_else(|| Some(signed_in(at())))
        }

        async fn load(&self) -> SignInsRecord {
            self.record.lock().unwrap().clone()
        }

        async fn save(&self, record: &SignInsRecord) -> Result<(), StoreError> {
            if self.saves_fail.load(Ordering::SeqCst) {
                return Err(StoreError::Corrupt("a made-up failure".into()));
            }
            *self.record.lock().unwrap() = record.clone();
            Ok(())
        }
    }

    fn time(text: &str) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339(text)
            .unwrap()
            .with_timezone(&Utc)
    }

    fn at() -> DateTime<Utc> {
        time("2026-12-06T10:00:00Z")
    }

    fn signed_in(at: DateTime<Utc>) -> Checked {
        Checked {
            state: SignInState::SignedIn,
            message: None,
            at,
            readings: None,
        }
    }

    fn readings() -> Readings {
        Readings {
            auth_method: Some("claude.ai".into()),
            account: Some(Account {
                email: Some("owner@example.com".into()),
                organization: Some("Example Org".into()),
                subscription: Some("max".into()),
            }),
            ends_at: None,
            ends_by: None,
        }
    }

    fn claude_row() -> RowPlan {
        agents_row(&AgentsFacts {
            program: AgentProgram::ClaudeCode,
            label: "Claude Code",
            command: "claude",
            variables: Vec::new(),
        })
    }

    /// A plugin row whose check is declared, as `rows()` gives it.
    fn plugin_row_with_check(name: &str) -> RowPlan {
        let mut plan = claude_row();
        plan.row.id = format!("plugin:{name}");
        plan.row.kind = SignInKind::Plugin;
        plan.row.program = None;
        plan.row.plugin_id = Some(name.to_owned());
        plan.row.name = name.to_owned();
        plan.row.agents = None;
        plan.check = RowCheck::Plugin {
            secrets_of: Vec::new(),
            declared: None,
        };
        plan
    }

    /// The row of plugin `p` as its secrets and manifest say it.
    fn derived(
        id: &str,
        state: SignInState,
        message: Option<&str>,
        checked_at: Option<DateTime<Utc>>,
    ) -> RowPlan {
        let mut plan = plugin_row_with_check(id.trim_start_matches("plugin:"));
        plan.row.state = state;
        plan.row.message = message.map(str::to_owned);
        plan.row.checked_at = checked_at;
        plan
    }

    fn service(rows: Vec<RowPlan>) -> (Arc<Fake>, SignInService, EventBus) {
        build(rows, true)
    }

    fn gated(rows: Vec<RowPlan>) -> (Arc<Fake>, SignInService, EventBus) {
        build(rows, false)
    }

    fn build(rows: Vec<RowPlan>, open: bool) -> (Arc<Fake>, SignInService, EventBus) {
        let fake = Fake::new(rows, open);
        let bus = EventBus::new(64);
        let svc = SignInService::new(fake.clone(), &bus, CancellationToken::new());
        (fake, svc, bus)
    }

    async fn next_kind(
        events: &mut broadcast::Receiver<smithagents_core::event::Event>,
    ) -> EventKind {
        tokio::time::timeout(Duration::from_secs(5), events.recv())
            .await
            .unwrap_or_else(|e| panic!("no event came: {e}"))
            .unwrap_or_else(|e| panic!("the bus ended: {e}"))
            .kind
    }

    async fn no_event_within(
        events: &mut broadcast::Receiver<smithagents_core::event::Event>,
        within: Duration,
    ) -> bool {
        tokio::time::timeout(within, events.recv()).await.is_err()
    }

    async fn until<F, Fut>(mut ready: F)
    where
        F: FnMut() -> Fut,
        Fut: std::future::Future<Output = bool>,
    {
        for _ in 0..500 {
            if ready().await {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("the condition never held");
    }

    #[tokio::test]
    async fn two_check_nows_run_one_check() {
        let (fake, svc, _bus) = gated(vec![claude_row()]);
        let first = svc.check_now(Some("agents:claude_code"));
        let second = async {
            fake.running.until(1).await;
            svc.check_now(Some("agents:claude_code")).await
        };
        // The check is held by the service's copy, the first asker's and,
        // once it has joined, the second's: three.
        let opener = async {
            until(|| async { svc.askers("agents:claude_code") >= 3 }).await;
            fake.open_gate();
        };
        let (a, b, ()) = tokio::join!(first, second, opener);
        assert!(a.is_ok() && b.is_ok());
        assert_eq!(fake.calls("agents:claude_code"), 1);
    }

    fn seven_plugin_rows() -> Vec<RowPlan> {
        (0..7)
            .map(|i| plugin_row_with_check(&format!("p{i}")))
            .collect()
    }

    /// Until four checks run, the other three wait for a place and no
    /// place is free.
    async fn four_run_and_three_wait(fake: &Fake, svc: &SignInService) {
        until(|| async {
            fake.running.get() == 4
                && svc.waiting() == 3
                && svc.inner.permits.available_permits() == 0
        })
        .await;
    }

    #[tokio::test]
    async fn seven_rows_run_four_at_a_time() {
        let (fake, svc, _bus) = gated(seven_plugin_rows());
        let all = svc.check_now(None);
        let opener = async {
            four_run_and_three_wait(&fake, &svc).await;
            assert_eq!(fake.total.get(), 4, "a fifth waits for a place");
            fake.open_gate();
        };
        let (done, ()) = tokio::join!(all, opener);
        done.unwrap();
        assert_eq!((fake.most.get(), fake.total.get()), (4, 7));
    }

    #[tokio::test]
    async fn two_checks_of_every_row_at_once_never_run_more_than_four() {
        let (fake, svc, _bus) = gated(seven_plugin_rows());
        let (a, b) = (svc.check_now(None), svc.check_now(None));
        let opener = async {
            // Every row's check is held by the service, `a` and `b`.
            until(|| async { (0..7).all(|i| svc.askers(&format!("plugin:p{i}")) >= 3) }).await;
            four_run_and_three_wait(&fake, &svc).await;
            fake.open_gate();
        };
        let (a, b, ()) = tokio::join!(a, b, opener);
        assert!(a.is_ok() && b.is_ok());
        assert_eq!((fake.most.get(), fake.total.get()), (4, 7));
    }

    #[tokio::test]
    async fn a_check_that_panics_does_not_wedge_its_row() {
        let (fake, svc, bus) = service(vec![claude_row()]);
        let mut events = bus.subscribe(None).unwrap().live;
        svc.overview().await; // the baseline
        fake.panic_on("agents:claude_code", true);
        svc.check_now(None).await.unwrap();
        // One event for the row reading checking, one for its end: a client
        // that saw `checking` is told it is over, with no overview asked.
        assert_eq!(next_kind(&mut events).await, EventKind::SignInsUpdated {});
        assert_eq!(next_kind(&mut events).await, EventKind::SignInsUpdated {});
        let row = svc.overview().await.sign_ins[0].clone();
        assert_eq!((row.checking, row.state), (false, SignInState::Unchecked));
        fake.panic_on("agents:claude_code", false);
        svc.check_now(None).await.unwrap();
        assert_eq!(fake.calls("agents:claude_code"), 2, "a new check ran");
        assert_eq!(
            svc.overview().await.sign_ins[0].state,
            SignInState::SignedIn
        );
    }

    #[tokio::test]
    async fn a_check_whose_askers_are_all_gone_still_ends_and_is_recorded() {
        let (fake, svc, _bus) = gated(vec![claude_row()]);
        let asker = tokio::spawn({
            let svc = svc.clone();
            async move { svc.check_now(None).await }
        });
        fake.running.until(1).await;
        asker.abort();
        assert!(asker.await.is_err(), "the asker was aborted");
        fake.open_gate();
        until(|| async { svc.overview().await.sign_ins[0].state == SignInState::SignedIn }).await;
        assert!(!svc.overview().await.sign_ins[0].checking);
    }

    #[tokio::test(start_paused = true)]
    async fn a_row_reads_checking_until_its_result_and_each_change_is_announced() {
        let (fake, svc, bus) = gated(vec![claude_row()]);
        let mut events = bus.subscribe(None).unwrap().live;
        svc.overview().await; // the baseline: nothing sent
        svc.request_check(None).await.unwrap();
        assert!(svc.overview().await.sign_ins[0].checking);
        assert_eq!(next_kind(&mut events).await, EventKind::SignInsUpdated {});
        fake.open_gate_with(Checked {
            state: SignInState::SignedIn,
            message: None,
            at: at(),
            readings: Some(readings()),
        });
        until(|| async { !svc.overview().await.sign_ins[0].checking }).await;
        let overview = svc.overview().await;
        let row = &overview.sign_ins[0];
        assert_eq!(
            (row.state, row.agents.as_ref().unwrap().account.clone()),
            (SignInState::SignedIn, readings().account)
        );
        assert_eq!(next_kind(&mut events).await, EventKind::SignInsUpdated {});
        svc.overview().await;
        assert!(
            no_event_within(&mut events, Duration::from_millis(200)).await,
            "nothing changed, nothing sent"
        );
    }

    #[tokio::test]
    async fn a_plugin_row_is_the_worse_of_its_secrets_and_its_check() {
        let (t1, t2, t3) = (
            time("2026-12-05T10:00:00Z"),
            time("2026-12-05T10:01:00Z"),
            time("2026-12-05T10:02:00Z"),
        );
        let (fake, svc, _bus) = service(vec![derived(
            "plugin:p",
            SignInState::SignedIn,
            None,
            Some(t1),
        )]);
        fake.answer_with(
            "plugin:p",
            Checked {
                state: SignInState::Unknown,
                message: Some("P's check failed (exit status 1)".into()),
                at: t2,
                readings: None,
            },
        );
        svc.check_now(Some("plugin:p")).await.unwrap();
        let row = svc.overview().await.sign_ins[0].clone();
        assert_eq!(
            (row.state, row.message.as_deref(), row.checked_at),
            (
                SignInState::Unknown,
                Some("P's check failed (exit status 1)"),
                Some(t2)
            )
        );
        fake.set_rows(vec![derived(
            "plugin:p",
            SignInState::SignedOut,
            Some("token: nothing is set"),
            Some(t3),
        )]);
        let row = svc.overview().await.sign_ins[0].clone();
        assert_eq!(
            (row.state, row.message.as_deref(), row.checked_at),
            (
                SignInState::SignedOut,
                Some("token: nothing is set"),
                Some(t3)
            )
        );
        fake.set_rows(vec![derived(
            "plugin:p",
            SignInState::Unknown,
            Some("its secret could not be read"),
            Some(t1),
        )]);
        let tie = svc.overview().await.sign_ins[0].clone();
        assert_eq!(
            (tie.state, tie.message.as_deref(), tie.checked_at),
            (
                SignInState::Unknown,
                Some("its secret could not be read"),
                Some(t2)
            ),
            "a tie: the secrets' message, the newer time"
        );
    }

    #[tokio::test]
    async fn a_check_that_says_signed_in_is_not_held_back_by_secrets_nothing_has_looked_at() {
        let (_fake, svc, _bus) = service(vec![derived(
            "plugin:p",
            SignInState::Unchecked,
            None,
            None,
        )]);
        svc.check_now(None).await.unwrap();
        let row = svc.overview().await.sign_ins[0].clone();
        assert_eq!(
            (row.state, row.checked_at),
            (SignInState::SignedIn, Some(at()))
        );
    }

    #[tokio::test]
    async fn the_last_check_of_a_row_that_is_no_longer_derived_is_dropped() {
        let (fake, svc, _bus) = service(vec![claude_row()]);
        svc.check_now(None).await.unwrap();
        assert_eq!(
            svc.overview().await.sign_ins[0].state,
            SignInState::SignedIn
        );
        fake.set_rows(Vec::new());
        assert!(svc.overview().await.sign_ins.is_empty());
        fake.set_rows(vec![claude_row()]);
        assert_eq!(
            svc.overview().await.sign_ins[0].state,
            SignInState::Unchecked
        );
    }

    #[tokio::test]
    async fn an_unknown_id_is_not_found_and_the_interval_is_one_of_the_choices() {
        let (fake, svc, _bus) = service(vec![claude_row()]);
        assert!(matches!(
            svc.check_now(Some("plugin:nope")).await,
            Err(SignInError::NotFound)
        ));
        assert!(matches!(
            svc.request_check(Some("plugin:nope")).await,
            Err(SignInError::NotFound)
        ));
        assert!(matches!(
            svc.set_interval(Some(7)).await,
            Err(SignInError::InvalidInterval)
        ));
        svc.set_interval(None).await.unwrap();
        assert_eq!(
            (
                svc.overview().await.interval_mins,
                fake.saved().interval_mins
            ),
            (None, None)
        );
        fake.fail_saves();
        assert_eq!(
            svc.set_interval(Some(60)).await.unwrap_err().to_string(),
            "The sign-in settings could not be saved."
        );
        assert_eq!(
            svc.overview().await.interval_mins,
            None,
            "a failed save changes nothing"
        );
    }

    #[tokio::test]
    async fn a_cancelled_check_records_nothing_and_leaves_no_row_checking() {
        let fake = Fake::new(vec![claude_row()], false);
        let cancel = CancellationToken::new();
        let svc = SignInService::new(fake.clone(), &EventBus::new(8), cancel.clone());
        svc.request_check(None).await.unwrap();
        fake.running.until(1).await;
        cancel.cancel();
        until(|| async { !svc.overview().await.sign_ins[0].checking }).await;
        assert_eq!(
            svc.overview().await.sign_ins[0].state,
            SignInState::Unchecked
        );
    }
}
