//! The sign-in service: what this daemon knows of each sign-in it holds or
//! uses, one row each, and how often it looks again.
//!
//! A sign-in is a pointer, never a credential: the daemon persists none.
//! What the service keeps in the database is its own record of settings
//! ([`record`]), under one key of the `settings` table. The rows themselves
//! are derived from what the daemon already reads ([`rows`]).

pub mod assignment;
pub mod claude;
pub mod declared;
pub mod folders;
pub mod found;
pub mod hold_rules;
pub mod record;
pub mod rows;
pub mod schedule;
pub mod sources;
pub mod turn;

mod assign;
mod sign_out;
pub use assign::{AgentSessions, AgentsBusy, QuietAgents};

use std::collections::{HashMap, HashSet};
use std::panic::AssertUnwindSafe;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use futures::future::{join_all, BoxFuture, FutureExt, Shared};
use smithagents_core::agent::AgentProgram;
use smithagents_core::event::{Event, EventKind};
use smithagents_core::ids::AgentId;
use smithagents_core::program::HoldReason;
use smithagents_core::sign_ins::{
    Account, AgentsSignIn, EndsBy, LastTurn, SignIn, SignInChoice, SignInKind, SignInState,
    SignInsOverview, DEFAULT_INTERVAL_MINS, INTERVAL_CHOICES,
};
use tokio::sync::broadcast::error::RecvError;
use tokio::sync::{broadcast, Notify, Semaphore};
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;
use tokio_util::task::TaskTracker;

use crate::events::{EventBus, WeakEventBus};
use crate::program_hold::{hold_sentence, HoldRecord};
use crate::secrets::{AgentEnv, AgentEnvSource, EnvRefusal, GitCredential, HeldGit, SkipFn};
use crate::store::StoreError;
use assignment::{under, LabelError, Origin};
use found::{found_of, hold_for, other_source_sentence, ExpectedSource, Found};
use hold_rules::{decide, Basis, Found3, HoldFacts, HoldMove};
use record::SignInsRecord;
use rows::{hold_state, refusal_sentence, HoldView};
use schedule::{next_check, next_wait, RowTimes, Trigger};
use turn::TurnSignal;

/// How many rows are checked at once.
const AT_ONCE: usize = 4;

/// The interval before the record is read.
const DEFAULT_INTERVAL: Duration = Duration::from_secs(DEFAULT_INTERVAL_MINS as u64 * 60);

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

/// Two readings a real run can still change, each a switch of the service
/// rather than a constant, so a test runs both sides and a run's findings
/// flip one default. Both default to holding (real runs R3 and R6).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SignInOptions {
    /// Claude Code printed a `configDirectory` that resolves to another
    /// folder than the daemon's own: another login was read, so the row reads
    /// `other_sign_in` and holds. Off, it reads `unknown` and holds nothing.
    pub hold_on_other_folder: bool,
    /// A turn under the daemon's own folder printed an `apiKeySource` other
    /// than `none`: a subscription login under the folder reports `none`, so
    /// another source means another credential was used.
    pub hold_on_other_key_under_own_folder: bool,
}

impl Default for SignInOptions {
    fn default() -> SignInOptions {
        SignInOptions {
            hold_on_other_folder: true,
            hold_on_other_key_under_own_folder: true,
        }
    }
}

/// What the service reads of the daemon, and where it keeps its record. The
/// daemon's own is [`sources::DaemonSources`]; the timing tests give a fake.
#[async_trait]
pub trait SignInSources: Send + Sync + 'static {
    /// Every row now, [`rows::ordered`], with what `record` assigns and
    /// what holds each program; runs nothing.
    async fn rows(&self, record: &SignInsRecord) -> Vec<RowPlan>;

    /// Runs `row`'s check against what `record` assigns, with the service's
    /// `options`. `None` when it has nothing of its own to remember (a plugin
    /// row with A1's check alone: the next `rows` shows it). Never signs in
    /// or out.
    async fn check(
        &self,
        row: &RowPlan,
        record: &SignInsRecord,
        options: &SignInOptions,
    ) -> Option<Checked>;

    /// The environment an agent of `program` runs in under what `record`
    /// assigns it: the secrets service's answer for the program, the
    /// program's own sign-in folder added for the choice `own_folder`; and,
    /// for the choice `secrets` with none of the program's variables left in
    /// `[agent_env]`, no environment at all but a hold ([`EnvRefusal::Held`]).
    /// Runs no program and waits on nothing of the service's own loop.
    ///
    /// # Errors
    /// [`EnvRefusal::Unresolved`] when the environment cannot be put
    /// together or the folder cannot be made; [`EnvRefusal::Held`] when what
    /// was assigned is gone.
    async fn agent_env(
        &self,
        record: &SignInsRecord,
        program: AgentProgram,
        skip: &SkipFn<'_>,
    ) -> Result<AgentEnv, EnvRefusal>;

    /// The environment of no program in particular, as the secrets service
    /// answers it: no folder is added and nothing is held.
    ///
    /// # Errors
    /// The sentence that says why the environment could not be put together.
    async fn agent_env_plain(&self, skip: &SkipFn<'_>) -> Result<AgentEnv, String>;

    /// `[container_git]`'s push credential, as the secrets service resolves
    /// it ([`AgentEnvSource::container_git`]): a container agent's, which no
    /// sign-in assignment changes. Required, so no source of the service
    /// answers "none" by forgetting it.
    ///
    /// # Errors
    /// The sentence that says why the token does not resolve, for the holder
    /// of the daemon's token only, never logged.
    async fn container_git(&self) -> Result<Option<GitCredential>, String>;

    /// The host `[container_git]`'s token is for, as the secrets service
    /// reads it ([`AgentEnvSource::container_git_host`]). Runs nothing.
    async fn container_git_host(&self) -> Option<String>;

    /// What the plugin holding `host` gives a container's git for it, as
    /// [`AgentEnvSource::held_git`] says; `sign_ins` are the overview's rows,
    /// for the row's words when the holder's secret does not resolve. Required,
    /// as `container_git` is.
    async fn held_git(&self, host: &str, sign_ins: &[SignIn]) -> HeldGit;

    /// The `compare` template of the plugin holding `host`, whatever its state, as
    /// [`AgentEnvSource::held_compare`] says. Required, as `held_git` is.
    async fn held_compare(&self, host: &str) -> Option<String>;

    /// The `apiKeySource` a turn of `program` is expected to name under what
    /// `record` assigns it, from the choice and the names `[agent_env]`
    /// holds. Runs nothing.
    async fn expected_source(
        &self,
        record: &SignInsRecord,
        program: AgentProgram,
    ) -> ExpectedSource;

    /// The digest of what `record` assigns `program` now (its choice and its
    /// sign-in variables as pointers): what a hold the service sets
    /// remembers. Holds no value and runs nothing.
    async fn assigned_digest(&self, record: &SignInsRecord, program: AgentProgram) -> String;

    /// `program`'s hold as the program service keeps it.
    fn hold(&self, program: AgentProgram) -> Option<HoldRecord>;

    /// Whether plugin `plugin_id` is an agent provider the daemon honours:
    /// what it says of a program (its command, its label) is read by the
    /// agents rows.
    fn is_agent_provider(&self, plugin_id: &str) -> bool;

    /// Holds `program` for `reason`, remembering `under`, with no end, only
    /// when its hold is still `read` (the record the caller decided from),
    /// so a hold another setter put in between is never replaced from a
    /// stale read. False when it was not, or nothing changed.
    ///
    /// # Errors
    /// The store's, when the hold cannot be written; nothing is set then.
    async fn set_hold_if(
        &self,
        program: AgentProgram,
        read: Option<HoldRecord>,
        reason: HoldReason,
        under: String,
    ) -> Result<bool, StoreError>;

    /// Ends `program`'s hold, only when it is still `read` (the record the
    /// caller decided from): a hold another setter put in between is never
    /// lifted from a stale read. False when it was not, or there was none.
    ///
    /// # Errors
    /// The store's, when the hold cannot be removed; it stands then.
    async fn lift_hold_if(
        &self,
        program: AgentProgram,
        read: HoldRecord,
    ) -> Result<bool, StoreError>;

    /// The record of the service's settings.
    async fn load(&self) -> SignInsRecord;

    /// Writes the record.
    ///
    /// # Errors
    /// The store's, when the record cannot be written.
    async fn save(&self, record: &SignInsRecord) -> Result<(), StoreError>;

    /// Writes the record and forgets the CLI session of each open agent of
    /// `sessions` in the same step: both are done or neither is, so no
    /// session made under the old assignment outlives the record that names
    /// the new.
    ///
    /// # Errors
    /// The store's, when either cannot be written; nothing is written or
    /// forgotten then.
    async fn save_forgetting(
        &self,
        record: &SignInsRecord,
        sessions: &[AgentId],
    ) -> Result<(), StoreError>;

    /// Whether the daemon can give `program` a sign-in folder of its own
    /// (agy keeps its login for the whole user, so it cannot).
    fn offers_own_folder(&self, program: AgentProgram) -> bool;

    /// Makes `program`'s own sign-in folder (private), as an assignment of
    /// `own_folder` needs it before it is kept. Reads, writes and removes
    /// nothing inside it.
    ///
    /// # Errors
    /// An error that names no path, when the program has no folder or the
    /// folder cannot be made.
    fn make_own_folder(&self, program: AgentProgram) -> std::io::Result<()>;

    /// Signs `program` out of its own sign-in folder: Claude Code's
    /// `auth logout`, run as the program's agents run it, in an environment
    /// that names the folder variable with exactly the daemon's own folder
    /// (so the machine's own login is never the one signed out), with its
    /// output dropped unread, within a limit. Nothing runs when the program
    /// cannot be run or the environment does not name the own folder.
    ///
    /// # Errors
    /// [`SignInError::ProgramUnavailable`] for a program the daemon cannot
    /// run (E1's sentence); [`SignInError::EnvUnresolved`];
    /// [`SignInError::FolderNotMade`] when the folder cannot be made or the
    /// environment does not name it; [`SignInError::CommandFailed`],
    /// [`SignInError::TimedOut`] and [`SignInError::ProgramNotFound`] for
    /// the run's own ends.
    async fn sign_out(&self, program: AgentProgram) -> Result<(), SignInError>;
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
    /// The label is refused; the sentence never holds the label.
    #[error("{0}")]
    InvalidLabel(LabelError),
    #[error("The date is YYYY-MM-DD and not after today.")]
    InvalidDate,
    /// `[agent_env]` names one of the program's sign-in variables, and an
    /// own folder would not be the sign-in its agents use.
    #[error("{}'s sign-in is assigned in secrets.toml ({name}). Remove it in Settings, Secrets first.", .program.name())]
    AssignedInFile { program: AgentProgram, name: String },
    #[error("agy keeps its login for the whole user, so a daemon cannot have an agy sign-in folder of its own. Give it a Gemini API key (GEMINI_API_KEY) instead.")]
    OwnFolderNotOffered,
    #[error("A turn of a {} agent is running. Change {}'s sign-in folder when none is running.", .program.name(), .program.name())]
    TurnInProgress { program: AgentProgram },
    #[error("This daemon's sign-in folder could not be made.")]
    FolderNotMade(#[source] std::io::Error),
    /// A sign-out of a program whose sign-in is not the daemon's own folder.
    #[error("Only this daemon's own sign-in folder can be signed out from here.")]
    NotOwnFolder,
    /// A sign-out of a program the daemon cannot run (E1's sentence).
    #[error("{0}")]
    ProgramUnavailable(String),
    /// The environment of the sign-out could not be put together: the
    /// secrets service's own sentence.
    #[error("{0}")]
    EnvUnresolved(String),
    /// The program's sign-out ended with this exit status (none when it
    /// ended without one or could not be read).
    #[error("{}", sign_out_failed(*.program, *.status))]
    CommandFailed {
        program: AgentProgram,
        status: Option<i32>,
    },
    /// The program's sign-out did not end in time.
    #[error("{} did not sign out within {} s.", .program.name(), claude::LOGOUT_TIMEOUT.as_secs())]
    TimedOut { program: AgentProgram },
    /// The program's file was not there when it was run.
    #[error("{}", claude::not_found_sentence(*.program))]
    ProgramNotFound { program: AgentProgram },
}

/// The sentence of a sign-out that ended badly: a fixed one, with the exit
/// status at most, never what the program printed.
fn sign_out_failed(program: AgentProgram, status: Option<i32>) -> String {
    match status {
        Some(code) => format!(
            "{} could not sign out (exit status {code}).",
            program.name()
        ),
        None => format!("{} could not sign out.", program.name()),
    }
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
    /// What the schedule remembers of each row.
    times: HashMap<String, RowTimes>,
    /// What started the check of each row that is under way.
    triggers: HashMap<String, Trigger>,
    /// The rows as the loop last derived them; `None` until it has.
    plans: Option<Vec<RowPlan>>,
    /// Something the rows are derived from changed: the loop derives them
    /// again.
    stale: bool,
    /// What the last turn of each program read of its sign-in. Memory only:
    /// nothing is there after a restart, and until a turn of the program
    /// ended.
    turns: HashMap<AgentProgram, TurnNote>,
    /// How many times something was asked of each row (an assignment, a
    /// sign-out): what a check records when it begins, to tell whether it
    /// read what was asked.
    asked: HashMap<String, u64>,
    /// What `asked` was for each row when its check under way began.
    begun: HashMap<String, u64>,
}

/// What one program's last turn found, as the row tells it.
#[derive(Debug, Clone, Copy, PartialEq)]
struct TurnNote {
    /// When the turn ended.
    at: DateTime<Utc>,
    found: Found,
    /// When the program said the login it ran under ends.
    login_ends_at: Option<DateTime<Utc>>,
}

struct Inner {
    sources: Arc<dyn SignInSources>,
    options: SignInOptions,
    bus: WeakEventBus,
    /// Cancelled by the daemon's token, or by [`SignInServiceHandle::shutdown`]
    /// (a child of the daemon's: cancelling it never cancels the daemon).
    cancel: CancellationToken,
    /// Wakes the loop: a check ended, a change came, the interval was set.
    wake: Notify,
    /// Every check runs on it, never on the daemon's own task scope: a check
    /// never keeps the daemon from its idle exit.
    tracker: TaskTracker,
    permits: Semaphore,
    /// How many checks wait for one of the places.
    waiting: AtomicUsize,
    state: Mutex<State>,
    /// One settings change at a time.
    settings: tokio::sync::Mutex<()>,
    /// One reading, deciding and writing of a hold at a time: a turn's end
    /// takes it, and so does the reconcile of a check. The order is
    /// `settings`, then `holds` (inside `reconcile_every_row`, after an
    /// assignment is kept): never `holds` first and `settings` inside it,
    /// and a turn's end takes `holds` alone, so it never waits on a sign-out
    /// that holds `settings` across `claude auth logout`.
    holds: tokio::sync::Mutex<()>,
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
                options: SignInOptions::default(),
                bus: bus.downgrade(),
                cancel: cancel.child_token(),
                wake: Notify::new(),
                tracker: TaskTracker::new(),
                permits: Semaphore::new(AT_ONCE),
                waiting: AtomicUsize::new(0),
                state: Mutex::new(State::default()),
                settings: tokio::sync::Mutex::new(()),
                holds: tokio::sync::Mutex::new(()),
            }),
        }
    }

    /// This service with `options` (the default when this is not called).
    /// Called on a service no one else holds yet: before [`start`](Self::start)
    /// and before the service is cloned; a service that is shared keeps the
    /// options it has.
    pub fn with_options(mut self, options: SignInOptions) -> SignInService {
        if let Some(inner) = Arc::get_mut(&mut self.inner) {
            inner.options = options;
        } else {
            tracing::warn!("the sign-in service's options were set after it was shared");
        }
        self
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
        let flights = self.inner.begin(id, Trigger::Request).await?;
        join_all(flights).await;
        Ok(())
    }

    /// Marks the rows `checking`, publishes, and returns; the checks run in
    /// tasks of their own.
    ///
    /// # Errors
    /// [`SignInError::NotFound`], before anything is marked.
    pub async fn request_check(&self, id: Option<&str>) -> Result<(), SignInError> {
        self.inner.begin(id, Trigger::Request).await.map(drop)
    }

    /// Starts the service's own work: the start's checks of the agents rows,
    /// the interval and change checks of every row, and the follower of
    /// `bus` that tells it what changed. Everything runs on the service's
    /// own tracker, never on the daemon's task scope, so none of it keeps
    /// the daemon from its idle exit.
    pub fn start(&self, bus: &EventBus) -> SignInServiceHandle {
        let inner = &self.inner;
        // Subscribed before the loop's baseline is taken: no change between
        // the two is missed.
        match bus.subscribe(None) {
            Ok(subscription) => {
                inner
                    .tracker
                    .spawn(follow(inner.clone(), subscription.live));
            }
            Err(_) => tracing::warn!("the sign-in service cannot follow the daemon's events"),
        }
        inner.tracker.spawn(run_loop(inner.clone(), Instant::now()));
        SignInServiceHandle {
            cancel: inner.cancel.clone(),
            tracker: inner.tracker.clone(),
        }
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
        {
            let mut state = self.inner.lock();
            state.record = Some(record);
            // Each row's back-off restarts from the new interval.
            for times in state.times.values_mut() {
                times.wait = None;
            }
        }
        self.inner.current().await;
        // Every row's next interval check is due at another time.
        self.inner.wake.notify_one();
        Ok(())
    }
}

/// The service is the agents' environment source: every turn, start and
/// polish pass of every program asks it, and it answers what the secrets
/// service does for the program, with the daemon's own sign-in folder added
/// for the choice `own_folder` and a hold for an assignment that has gone.
/// It reads the record the service holds and never waits on its loop.
///
/// A container agent's push credential (`container_git` and its host) is
/// the secrets service's answer, and what the plugin holding the remote's host
/// gives (`held_git`) is that plugin's, both through the service's sources:
/// the trait has no default for them, so a source that forgets them does not
/// compile.
#[async_trait]
impl AgentEnvSource for SignInService {
    /// No program asked: the secrets service's answer, no folder, no hold.
    async fn agent_env(&self) -> Result<AgentEnv, String> {
        self.inner.sources.agent_env_plain(&|_| false).await
    }

    /// No program asked: the secrets service's answer, no folder, no hold.
    async fn agent_env_except(
        &self,
        skip: &(dyn for<'a> Fn(&'a str) -> bool + Send + Sync),
    ) -> Result<AgentEnv, String> {
        self.inner.sources.agent_env_plain(skip).await
    }

    /// The checked answer with its refusal told as its sentence, so a caller
    /// of this older method never runs under the machine's sign-in for a
    /// pointer that is gone.
    async fn agent_env_for(
        &self,
        program: AgentProgram,
        skip: &(dyn for<'a> Fn(&'a str) -> bool + Send + Sync),
    ) -> Result<AgentEnv, String> {
        self.agent_env_checked(program, skip)
            .await
            .map_err(EnvRefusal::into_sentence)
    }

    async fn agent_env_checked(
        &self,
        program: AgentProgram,
        skip: &SkipFn<'_>,
    ) -> Result<AgentEnv, EnvRefusal> {
        let record = self.inner.record().await;
        self.inner.sources.agent_env(&record, program, skip).await
    }

    /// What a turn read of its sign-in: remembered for the row and, for a
    /// refusal or another source, the program's hold. Called before the
    /// agent's reservation is released, so it only stores and holds: it
    /// derives no rows, publishes nothing of its own and never waits on a
    /// sign-out. (The program service publishes `programs_updated` when a
    /// hold it sets changes.)
    async fn note_turn(&self, program: AgentProgram, signal: TurnSignal) {
        self.inner.note_turn(program, signal).await;
    }

    async fn container_git(&self) -> Result<Option<GitCredential>, String> {
        self.inner.sources.container_git().await
    }

    async fn container_git_host(&self) -> Option<String> {
        self.inner.sources.container_git_host().await
    }

    /// The plugin holding `host`, with the overview's rows for the row's own words (the
    /// overview is the derivation as it stands: no check starts).
    async fn held_git(&self, host: &str) -> HeldGit {
        let rows = self.overview().await.sign_ins;
        self.inner.sources.held_git(host, &rows).await
    }

    async fn held_compare(&self, host: &str) -> Option<String> {
        self.inner.sources.held_compare(host).await
    }
}

/// What stops the service's own work: [`SignInService::start`] gives it.
pub struct SignInServiceHandle {
    cancel: CancellationToken,
    tracker: TaskTracker,
}

impl SignInServiceHandle {
    /// Cancels, closes the service's `TaskTracker` and waits for every task
    /// on it: the loop, the follower, each `request_check` and each row's
    /// check in flight (which, cancelled, ends at once and records nothing,
    /// its process group killed with it), so nothing of the service runs
    /// once it returns.
    pub async fn shutdown(self) {
        self.cancel.cancel();
        self.tracker.close();
        self.tracker.wait().await;
    }
}

/// Whether the plan made the row say its pointer is gone (the row's own
/// sentence is the gone sentence of its program). It compares with
/// [`hold_sentence`], the one place that sentence is written (the plan's row
/// takes it from there too), so rewording it cannot drop the arm.
fn plan_says_gone(row: &SignIn) -> bool {
    row.program.is_some_and(|program| {
        row.message.as_deref() == Some(hold_sentence(program, HoldReason::Gone, true).as_str())
    })
}

/// An agents row with its last check merged in: the worse of what the check
/// found and what the program's hold says (a hold of a reason that says
/// nothing of the sign-in changes nothing), the check's time and readings.
/// The sentence is the check's, unless the hold is the worse: then it is
/// the program's refusal for a refusal, else the hold's own sentence, which
/// the plan's row already holds.
fn merge_agents(row: &mut SignIn, last: &Checked) {
    let held = row
        .agents
        .as_ref()
        .and_then(|agents| agents.hold.as_ref())
        .map(|hold| HoldReason::from(hold.reason))
        .and_then(|reason| Some((reason, hold_state(reason)?)));
    // What the plan made of the row before any check: worse than unchecked
    // only for a hold or a pointer that is gone, which a check made earlier
    // cannot have seen.
    let planned = row.state;
    // A row whose sign-in is gone names no account: the readings of a check
    // that could not have seen the pointer go are not copied onto it.
    // A `gone` hold says so whichever arm wins below.
    let mut readings_apply = !matches!(held, Some((HoldReason::Gone, _)));
    match held {
        // A `gone` hold beside a check that reads the same state still wins:
        // its sentence tells the owner to assign a sign-in again, where the
        // check's "signed out" would send them to sign in.
        Some((reason, state))
            if (state != last.state && state.worse(last.state) == state)
                || (reason == HoldReason::Gone && state == last.state) =>
        {
            row.state = state;
            if let Some(sentence) = refusal_sentence(&row.name, reason) {
                row.message = Some(sentence);
            }
        }
        // The plan's own state and sentence (a pointer that is gone, told
        // before any hold stands) stay when they are worse than the check's,
        // and a gone pointer's also when the check reads the same state: its
        // sentence says to assign a sign-in again, not to sign in.
        _ if planned.counts_as_signed_out()
            && ((planned != last.state && planned.worse(last.state) == planned)
                || (planned == last.state && plan_says_gone(row))) =>
        {
            readings_apply = false;
        }
        _ => {
            row.state = last.state;
            row.message = last.message.clone();
        }
    }
    row.checked_at = Some(last.at);
    if let Some(agents) = row.agents.as_mut() {
        let readings = if readings_apply {
            last.readings.clone().unwrap_or_default()
        } else {
            Readings::default()
        };
        agents.auth_method = readings.auth_method;
        agents.account = readings.account;
        agents.ends_at = readings.ends_at;
        agents.ends_by = readings.ends_by;
    }
}

/// The row as a person reads it: the plan's row with its last check merged
/// in. An agents row takes the worse of its last check and its hold
/// ([`merge_agents`]). A plugin or provider row is the worse of what its secrets say
/// and what its check said, with the worse one's sentence (the secrets' on a
/// tie) and the newer time; secrets nothing has looked at say nothing.
fn merged(plan: &RowPlan, last: Option<&Checked>, checking: bool) -> SignIn {
    let mut row = plan.row.clone();
    row.checking = checking;
    let Some(last) = last else {
        return row;
    };
    if row.kind == SignInKind::Agents {
        merge_agents(&mut row, last);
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

/// [`merged`] with what the program's last turn found: the row says so in
/// `last_turn`, and a turn newer than the check can say more.
fn merged_with_turn(
    plan: &RowPlan,
    last: Option<&Checked>,
    turn: Option<&TurnNote>,
    checking: bool,
) -> SignIn {
    let mut row = merged(plan, last, checking);
    if let Some(note) = turn {
        apply_turn(&mut row, plan, last, note);
    }
    row
}

/// Tells the row what the last turn found. A turn that answered after the
/// check made the row `signed_in` at the turn's end, unless something worse
/// stands (a hold, a pointer that is gone); another source than the assigned
/// one says which, while the hold for it stands. Nothing else of the row
/// changes: a refusal is the hold's, and a turn that said nothing of the
/// sign-in is `last_turn` alone.
fn apply_turn(row: &mut SignIn, plan: &RowPlan, last: Option<&Checked>, note: &TurnNote) {
    let held = {
        let Some(agents) = row.agents.as_mut() else {
            return;
        };
        agents.last_turn = Some(LastTurn {
            at: note.at,
            found: note.found.word(),
        });
        agents
            .hold
            .as_ref()
            .map(|hold| HoldReason::from(hold.reason))
            .filter(|reason| hold_state(*reason).is_some())
    };
    let newer = last.is_none_or(|check| note.at >= check.at);
    match note.found {
        Found::Assigned | Found::Ran
            if newer && held.is_none() && plan.row.state == SignInState::Unchecked =>
        {
            if row.state != SignInState::SignedIn {
                row.state = SignInState::SignedIn;
                row.message.clone_from(&plan.row.message);
            }
            row.checked_at = Some(note.at);
            if let (Some(agents), Some(ends_at)) = (row.agents.as_mut(), note.login_ends_at) {
                agents.ends_at = Some(ends_at);
                agents.ends_by = Some(EndsBy::Login);
            }
        }
        Found::Other(source)
            if newer
                && held == Some(HoldReason::OtherSignIn)
                && row.state == SignInState::OtherSignIn =>
        {
            if let Some(sentence) = other_source_sentence(source) {
                row.message = Some(sentence);
            }
        }
        _ => {}
    }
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

    /// What a turn of `program` read of its sign-in: remembered for the row,
    /// and, for a refusal or another source than the assigned one, held. Takes
    /// the hold lock and writes the hold through the sources, nothing else:
    /// it never waits on `settings` (a sign-out holds that across `claude
    /// auth logout`), asks for no rows and publishes nothing. The rows are
    /// marked stale without waking the loop: the agent's release, which comes
    /// next, wakes it, so the publish is after the release. (A hold that
    /// changes publishes `programs_updated` at once, and the loop hears that
    /// one too: then the publish may come inside the reservation. Accepted: a
    /// turn whose `persist_state` fails, or a polish pass that changes
    /// nothing, wakes nothing, and the overview waits for the next wake; a
    /// `GET` always derives fresh rows.)
    async fn note_turn(&self, program: AgentProgram, signal: TurnSignal) {
        let _one_hold_at_a_time = self.holds.lock().await;
        let record = self.record().await;
        // A refusal says what it found whatever was expected, and only
        // Claude Code names a source.
        let expected = if signal.refusal.is_some() || program != AgentProgram::ClaudeCode {
            ExpectedSource::Any
        } else {
            self.sources.expected_source(&record, program).await
        };
        let found = found_of(&signal, expected, program);
        {
            let mut state = self.lock();
            state.turns.insert(
                program,
                TurnNote {
                    at: Utc::now(),
                    found,
                    login_ends_at: signal.credential_expires_at,
                },
            );
            state.stale = true;
        }
        if matches!(found, Found::Refused(_) | Found::Other(_)) {
            self.hold_for_turn(program, found, &record).await;
        }
    }

    /// Holds `program` for what its turn found, if the table says so, only
    /// while the hold is still the one read. The log says the program and
    /// the reason, never a source's or an account's text, and a store that
    /// cannot keep the hold says so in a fixed sentence.
    async fn hold_for_turn(&self, program: AgentProgram, found: Found, record: &SignInsRecord) {
        let read = self.sources.hold(program);
        let digest = self.sources.assigned_digest(record, program).await;
        let choice = record.assignment(program).choice;
        let switch = self.options.hold_on_other_key_under_own_folder;
        let Some(reason) = hold_for(found, read.as_ref(), &digest, choice, switch) else {
            return;
        };
        let under = under(Origin::Turn, &digest);
        match self.sources.set_hold_if(program, read, reason, under).await {
            // The program service's own line ("a program is held") is the
            // one `warn` of a new hold.
            Ok(true) => tracing::debug!(
                program = program.name(),
                reason = reason.word(),
                "a turn held a program"
            ),
            Ok(false) => tracing::debug!(
                program = program.name(),
                reason = reason.word(),
                "a turn's hold was already there"
            ),
            Err(_) => tracing::warn!(
                program = program.name(),
                "a program's hold could not be kept"
            ),
        }
    }

    /// Whether the check of `id` that is under way was asked for by a
    /// person (or joined by one).
    fn asked_by_person(&self, id: &str) -> bool {
        self.lock().triggers.get(id) == Some(&Trigger::Request)
    }

    /// The digest of what is assigned to the program of an agents row, as the
    /// check of it begins: the source's own ([`SignInSources::assigned_digest`]),
    /// never worked out here. `None` for any other row.
    async fn digest_before(&self, plan: &RowPlan) -> Option<String> {
        let program = plan
            .row
            .program
            .filter(|_| plan.row.kind == SignInKind::Agents)?;
        let record = self.record().await;
        Some(self.sources.assigned_digest(&record, program).await)
    }

    /// Holds or lifts the program of the agents row `id` for what its check
    /// found, as the rule table says ([`hold_rules`]). Takes the hold lock.
    /// `checked_under` is the digest of what was assigned when the check
    /// began: a check that read the sign-in under another assignment than the
    /// one now says nothing of this one (a change check follows it), so only
    /// the rules that read the facts of now apply.
    async fn reconcile_check(
        &self,
        id: &str,
        found: Found3,
        by_person: bool,
        checked_under: Option<&str>,
    ) {
        let _one_hold_at_a_time = self.holds.lock().await;
        let record = self.record().await;
        let rows = self.sources.rows(&record).await;
        if let Some(plan) = rows.iter().find(|plan| plan.row.id == id) {
            let reading = (found, by_person, Basis::Reading);
            self.reconcile_row(&record, plan, reading, checked_under)
                .await;
        }
    }

    /// The `gone` rule for every agents row, checked or not (agy and Codex
    /// are never checked): the rows' own facts decide, with no reading.
    /// Takes the hold lock.
    ///
    /// `assigned` is the program an assignment was just kept for: its `gone`
    /// hold is not lifted here while the program is still assigned, for no
    /// check has read the new assignment (the check that follows does), so
    /// the queue is not woken to start under it unchecked. A program that no
    /// check ever reads (agy, Codex) has nothing to wait for: it reads
    /// `unknown` at once, which lifts the hold.
    async fn reconcile_every_row(&self, assigned: Option<AgentProgram>) {
        let _one_hold_at_a_time = self.holds.lock().await;
        let record = self.record().await;
        let rows = self.sources.rows(&record).await;
        let agents = rows
            .iter()
            .filter(|plan| plan.row.kind == SignInKind::Agents);
        for plan in agents {
            let after_assignment = assigned.is_some() && plan.row.program == assigned;
            let reading = match (after_assignment, &plan.check) {
                (true, RowCheck::None) => (Found3::Unknown, false, Basis::Reading),
                (true, _) => (Found3::Unknown, false, Basis::Assignment),
                // Another program's assignment changes no fact of this row:
                // a `gone` waiting for its own check keeps waiting. A row no
                // check reads, and every row after a Secrets change, lifts
                // by its pointer.
                (false, check) if assigned.is_some() && *check != RowCheck::None => {
                    (Found3::Unknown, false, Basis::Assignment)
                }
                (false, _) => (Found3::Unknown, false, Basis::Pointer),
            };
            self.reconcile_row(&record, plan, reading, None).await;
        }
    }

    /// One program's hold, read and decided and written with the record it
    /// was read as, so a hold another setter put in between is left alone.
    /// `reading` is what the check found, whether a person asked for it and
    /// what the reconcile goes on (a reading made under another assignment
    /// than the one now is no reading: the check that follows it reads the
    /// new one); `checked_under` the digest it was made under, if any. The hold lock is
    /// held by the caller. The log says the program and the reason, never an
    /// assignment's text, and a store that cannot keep the hold says so in a
    /// fixed sentence: the check's result is stored all the same.
    async fn reconcile_row(
        &self,
        record: &SignInsRecord,
        plan: &RowPlan,
        reading: (Found3, bool, Basis),
        checked_under: Option<&str>,
    ) {
        let (Some(program), Some(agents)) = (plan.row.program, plan.row.agents.as_ref()) else {
            return;
        };
        let (assigned, gone_now) = assignment_facts(agents);
        let read = self.sources.hold(program);
        let current = read.as_ref().map(HoldView::of);
        let digest_now = self.sources.assigned_digest(record, program).await;
        let (found, by_person, basis) = reading;
        let stale = checked_under.is_some_and(|digest| digest != digest_now);
        let (found, basis) = match (stale, basis) {
            (true, Basis::Reading) => (Found3::Unknown, Basis::Assignment),
            (_, basis) => (found, basis),
        };
        let moved = decide(&HoldFacts {
            basis,
            current: current.as_ref(),
            found,
            by_person,
            assigned,
            gone_now,
            digest_now: &digest_now,
        });
        let written = match (moved, read) {
            (HoldMove::Keep, _) | (HoldMove::Lift, None) => return,
            (HoldMove::Set(reason), read) => {
                let remembered = under(Origin::Check, &digest_now);
                let set = self
                    .sources
                    .set_hold_if(program, read, reason, remembered)
                    .await;
                set.map(|changed| (changed, Some(reason)))
            }
            (HoldMove::Lift, Some(read)) => self
                .sources
                .lift_hold_if(program, read)
                .await
                .map(|changed| (changed, None)),
        };
        say_written(program, written);
    }

    /// The overview of `rows`, published when it differs from the one last
    /// published; the first one only sets the baseline. A row that is no
    /// longer derived loses its last check.
    fn publish(&self, rows: &[RowPlan], record: &SignInsRecord) -> SignInsOverview {
        let mut guard = self.lock();
        let state = &mut *guard;
        let derived = |id: &String| rows.iter().any(|plan| plan.row.id == *id);
        state.lasts.retain(|id, _| derived(id));
        state.times.retain(|id, _| derived(id));
        let programs: HashSet<AgentProgram> = rows
            .iter()
            .filter(|plan| plan.row.kind == SignInKind::Agents)
            .filter_map(|plan| plan.row.program)
            .collect();
        state.turns.retain(|program, _| programs.contains(program));
        let overview = SignInsOverview {
            interval_mins: record.interval_mins(),
            sign_ins: rows
                .iter()
                .map(|plan| {
                    let id = &plan.row.id;
                    let turn = plan
                        .row
                        .program
                        .and_then(|program| state.turns.get(&program));
                    merged_with_turn(plan, state.lasts.get(id), turn, state.checking.contains(id))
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
        let record = self.record().await;
        let rows = self.sources.rows(&record).await;
        self.publish(&rows, &record)
    }

    /// Marks the rows to check `checking`, publishes, and starts the check
    /// of each that is not under way; answers what to wait for.
    async fn begin(
        self: &Arc<Self>,
        id: Option<&str>,
        trigger: Trigger,
    ) -> Result<Vec<Flight>, SignInError> {
        let record = self.record().await;
        let rows = self.sources.rows(&record).await;
        let targets: Vec<&RowPlan> = match id {
            Some(id) => vec![rows
                .iter()
                .find(|plan| plan.row.id == id)
                .ok_or(SignInError::NotFound)?],
            None => rows.iter().collect(),
        };
        let targets = targets.into_iter().map(|plan| (plan, trigger)).collect();
        Ok(self.start_checks(&rows, &record, targets))
    }

    /// Marks the rows among `rows` that `targets` name (each with what
    /// starts its check) `checking`, publishes, and starts the check of each
    /// that has one and is not under way. The baseline is published first,
    /// so that the marking is a change.
    fn start_checks(
        self: &Arc<Self>,
        rows: &[RowPlan],
        record: &SignInsRecord,
        targets: Vec<(&RowPlan, Trigger)>,
    ) -> Vec<Flight> {
        self.publish(rows, record);
        let flights = {
            let mut state = self.lock();
            targets
                .into_iter()
                .filter(|(plan, _)| plan.check != RowCheck::None)
                .map(|(plan, trigger)| self.flight(&mut state, plan, trigger))
                .collect()
        };
        self.publish(rows, record);
        flights
    }

    /// The check of `plan`'s row that is under way, or a new one, run on
    /// the tracker so that it ends even when nobody waits for it. A new one
    /// sees what is there now, so a change that waits for a check is
    /// answered by it.
    fn flight(self: &Arc<Self>, state: &mut State, plan: &RowPlan, trigger: Trigger) -> Flight {
        let id = &plan.row.id;
        if let Some(flight) = state.flights.get(id) {
            // A person who joins a check asked for it.
            if trigger == Trigger::Request {
                state.triggers.insert(id.clone(), trigger);
            }
            return flight.clone();
        }
        state.checking.insert(id.clone());
        state.triggers.insert(id.clone(), trigger);
        // What was asked of the row up to now is what this check reads.
        let asked = state.asked.get(id).copied().unwrap_or(0);
        state.begun.insert(id.clone(), asked);
        state.times.entry(id.clone()).or_default().changed_at = None;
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
        let record = self.record().await;
        Some(self.sources.check(plan, &record, &self.options).await)
    }
}

/// Whether something is assigned to the program of an agents row, and
/// whether what was assigned is gone, from the row's own facts: a choice
/// other than the machine's or a sign-in variable in `[agent_env]`; the
/// choice `secrets` with no variable left. The second is what made the row
/// say its pointer is gone ([`plan_says_gone`]).
fn assignment_facts(agents: &AgentsSignIn) -> (bool, bool) {
    let variables = !agents.variables.is_empty();
    (
        agents.choice != SignInChoice::Machine || variables,
        agents.choice == SignInChoice::Secrets && !variables,
    )
}

/// Says what the writing of a hold came to: whether it changed anything and
/// which reason it set (`None` for a lift). The program service's own lines
/// ("a program is held" with its reason, "is no longer held") are the ones of
/// a change; this names the program and what was done, never an assignment's
/// text, and a store that cannot keep the hold says so in a fixed sentence.
fn say_written(program: AgentProgram, written: Result<(bool, Option<HoldReason>), StoreError>) {
    let Ok((changed, set)) = written else {
        tracing::warn!(
            program = program.name(),
            "a program's hold could not be kept"
        );
        return;
    };
    let said = match (changed, set) {
        (false, _) => "a program's hold was as asked",
        (true, Some(_)) => "a check held a program",
        (true, None) => "a check lifted a program's hold",
    };
    tracing::debug!(
        program = program.name(),
        said,
        "a program's hold was reconciled"
    );
}

/// Clears a row's `checking` and its flight when its check's task ends in
/// any way: normally through [`Clearing::finish`], else (a panic, a task
/// dropped) when it is dropped, so a row is never left `checking` with a
/// dead flight that every later check would join.
struct Clearing {
    inner: Arc<Inner>,
    id: String,
    done: bool,
    /// Something was asked of the row while its check was under way (a new
    /// assignment, a sign-out): the check read what was there before, so it
    /// is run once more, as a person's.
    asked_since: bool,
}

impl Clearing {
    /// Stores `checked` (if any), then clears the row, in one step. A check
    /// that `ended` (it was not cancelled or lost) is also what the schedule
    /// counts from, and the loop is woken either way. Answers what started
    /// the check, the last word of it: a person who joined it counts.
    fn finish(&mut self, checked: Option<Checked>, ended: bool) -> Option<Trigger> {
        let mut state = self.inner.lock();
        let trigger = state.triggers.remove(&self.id);
        let asked = state.asked.get(&self.id).copied().unwrap_or(0);
        let begun = state.begun.remove(&self.id).unwrap_or(0);
        self.asked_since = asked > begun;
        if ended {
            let state_found = checked.as_ref().map_or(SignInState::Unchecked, |c| c.state);
            state.record_end(&self.id, state_found, trigger.unwrap_or(Trigger::Request));
        }
        if let Some(checked) = checked {
            state.lasts.insert(self.id.clone(), checked);
        }
        state.checking.remove(&self.id);
        state.flights.remove(&self.id);
        self.done = true;
        drop(state);
        self.inner.wake.notify_one();
        trigger
    }
}

impl Drop for Clearing {
    fn drop(&mut self) {
        if !self.done {
            self.finish(None, false);
        }
    }
}

impl State {
    /// How often the daemon checks: the record's, the default before the
    /// record is read; `None` is only when asked.
    fn interval(&self) -> Option<Duration> {
        self.record
            .as_ref()
            .map_or(Some(DEFAULT_INTERVAL), SignInsRecord::interval)
    }

    /// Remembers when the row's check ended and how long to wait for the
    /// next interval check after it.
    fn record_end(&mut self, id: &str, ended: SignInState, trigger: Trigger) {
        // With no interval nothing is due by it, and any wait will do.
        let interval = self.interval().unwrap_or(DEFAULT_INTERVAL);
        let now = Instant::now();
        let times = self.times.entry(id.to_owned()).or_default();
        times.wait = Some(next_wait(interval, times.wait, ended, trigger));
        times.last_end = Some(now);
        if trigger == Trigger::Change {
            times.last_change_check = Some(now);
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
        asked_since: false,
    };
    // What was assigned when the check began: a reading made under another
    // assignment holds nothing.
    let before = inner.digest_before(&plan).await;
    let ended = tokio::select! {
        biased;
        () = inner.cancel.cancelled() => None,
        ended = checked_or_crashed(&inner, &plan) => ended,
    };
    let published = ended.is_some();
    // What an agents row's check found holds or lifts its program, while the
    // row still reads `checking`, so the overview that says it ended says
    // the hold too.
    // A check that ended with nothing to store (it crashed) reads `unknown`,
    // so a `gone` hold that waits for a reading is never left for good.
    let found = ended
        .as_ref()
        .filter(|_| plan.row.kind == SignInKind::Agents)
        .map(|checked| {
            checked
                .as_ref()
                .map_or(Found3::Unknown, |c| Found3::from(c.state))
        });
    let id = plan.row.id.as_str();
    let mut by_person = false;
    if let Some(found) = found {
        by_person = inner.asked_by_person(id);
        let digest = before.as_deref();
        inner.reconcile_check(id, found, by_person, digest).await;
    }
    let trigger = clearing.finish(ended.flatten(), published);
    // A person who joined the check while it was reconciled asked for it
    // too: their reading counts.
    if let (Some(found), Some(Trigger::Request), false) = (found, trigger, by_person) {
        inner
            .reconcile_check(id, found, true, before.as_deref())
            .await;
    }
    if published {
        inner.current().await;
    }
    // What was asked of the row while it was checked changed what the check
    // reads: once more, as a person's, so the row never keeps the answer of
    // the old assignment. (A cancelled check asks for nothing: the service
    // is going away.)
    if published && clearing.asked_since {
        if let Err(SignInError::NotFound) = inner.begin(Some(id), Trigger::Request).await {
            tracing::debug!("a row asked of is gone");
        }
    }
}

/// The agents rows with a check of their own, by id.
fn agents_with_checks(rows: &[RowPlan]) -> HashSet<String> {
    rows.iter()
        .filter(|plan| plan.row.kind == SignInKind::Agents && plan.check != RowCheck::None)
        .map(|plan| plan.row.id.clone())
        .collect()
}

impl Inner {
    /// Something the rows are derived from changed: the loop derives them
    /// again.
    fn mark_stale(&self) {
        self.lock().stale = true;
        self.wake.notify_one();
    }

    /// What Claude Code is signed in with may have changed: every agents row
    /// with a check is to be checked after a quiet moment, and the rows are
    /// derived again.
    fn changed(&self) {
        let now = Instant::now();
        let mut state = self.lock();
        let agents = state.plans.as_deref().map(agents_with_checks);
        for id in agents.into_iter().flatten() {
            state.times.entry(id).or_default().changed_at = Some(now);
        }
        drop(state);
        self.mark_stale();
    }

    /// What Secrets say may have changed: the agents rows are checked after a
    /// quiet moment ([`changed`](Self::changed)), and a pointer that went or
    /// came back is held or lifted at once, for every agents row, checked or
    /// not. The task is on the service's own tracker, so it never keeps the
    /// daemon from its idle exit.
    fn secrets_changed(self: &Arc<Self>) {
        self.changed();
        let inner = self.clone();
        self.tracker.spawn(async move {
            tokio::select! {
                biased;
                () = inner.cancel.cancelled() => {}
                () = inner.reconcile_every_row(None) => {}
            }
        });
    }

    /// What one event of the bus means for the schedule. Only the events
    /// that change what a row reads count; the service's own
    /// (`sign_ins_updated`) is ignored.
    ///
    /// `programs_updated` and an agent provider's `plugin_updated` mark the
    /// agents rows changed, as `secrets_updated` does: a hold or a
    /// provider's command can change what they read or what the digest of
    /// the assignment is. An agent provider's event needs only `changed()`,
    /// not `secrets_changed`: the rules (`program_of`) are built once when
    /// the program service starts and never change, and `gone` comes from
    /// the secrets overview and those rules, so such an event cannot flip
    /// `gone`. A hold this service sets publishes
    /// `programs_updated` itself, and the check it causes finds the same and
    /// sets nothing, so nothing is published and the chain ends there.
    fn heard(self: &Arc<Self>, kind: &EventKind) {
        match kind {
            EventKind::SecretsUpdated {} => self.secrets_changed(),
            EventKind::ProgramsUpdated {} => self.changed(),
            EventKind::PluginUpdated(plugin) if self.sources.is_agent_provider(&plugin.id) => {
                self.changed();
            }
            EventKind::PluginUpdated(_)
            | EventKind::AgentCreated(_)
            | EventKind::AgentUpdated(_)
            | EventKind::AgentClosed { .. }
            | EventKind::IntentCreated(_)
            | EventKind::IntentUpdated(_) => self.mark_stale(),
            _ => {}
        }
    }

    /// Derives the rows, publishes when they changed and remembers them. An
    /// agents row with a check that was not there before (a first agent of
    /// another program) counts as a change.
    async fn rederive(self: &Arc<Self>) -> Vec<RowPlan> {
        self.lock().stale = false;
        let record = self.record().await;
        let rows = self.sources.rows(&record).await;
        self.publish(&rows, &record);
        let now = Instant::now();
        let mut state = self.lock();
        if let Some(before) = state.plans.replace(rows.clone()) {
            let known = agents_with_checks(&before);
            for id in agents_with_checks(&rows).difference(&known) {
                state.times.entry(id.clone()).or_default().changed_at = Some(now);
            }
        }
        rows
    }

    /// The rows whose check is due now, each with what starts it, and when
    /// the next of the others is due. A row whose check is under way is in
    /// neither: its end wakes the loop.
    fn due_and_next(&self, started: Instant) -> (Vec<(String, Trigger)>, Option<Instant>) {
        let now = Instant::now();
        let state = self.lock();
        let interval = state.interval();
        let (mut due, mut next) = (Vec::new(), None::<Instant>);
        let rows = state.plans.as_deref().unwrap_or_default();
        for plan in rows.iter().filter(|plan| plan.check != RowCheck::None) {
            let id = &plan.row.id;
            if state.flights.contains_key(id) {
                continue;
            }
            let times = state.times.get(id).cloned().unwrap_or_default();
            match next_check(&times, interval, started) {
                Some((at, trigger)) if at <= now => due.push((id.clone(), trigger)),
                Some((at, _)) => next = Some(next.map_or(at, |soonest| soonest.min(at))),
                None => {}
            }
        }
        (due, next)
    }

    /// Starts the checks of `due`, as every check starts: the rows read
    /// `checking`, and the daemon says so.
    async fn launch(self: &Arc<Self>, due: &[(String, Trigger)]) {
        if due.is_empty() {
            return;
        }
        let rows = self.lock().plans.clone().unwrap_or_default();
        let record = self.record().await;
        let targets = due
            .iter()
            .filter_map(|(id, trigger)| {
                let plan = rows.iter().find(|plan| plan.row.id == *id)?;
                Some((plan, *trigger))
            })
            .collect();
        self.start_checks(&rows, &record, targets);
    }
}

/// Tells the schedule what the daemon's bus says changed. It ends with the
/// service, or with the bus.
async fn follow(inner: Arc<Inner>, mut events: broadcast::Receiver<Event>) {
    loop {
        let heard = tokio::select! {
            biased;
            () = inner.cancel.cancelled() => return,
            heard = events.recv() => heard,
        };
        match heard {
            Ok(event) => inner.heard(&event.kind),
            // Events were missed, and one of them may have been a
            // `secrets_updated`: a change, as that would be.
            Err(RecvError::Lagged(_)) => inner.secrets_changed(),
            Err(RecvError::Closed) => return,
        }
    }
}

/// The service's loop: the start's checks of the agents rows, then, until
/// the service stops, each row's check when its interval or a change
/// says.
async fn run_loop(inner: Arc<Inner>, started: Instant) {
    let rows = inner.rederive().await;
    let record = inner.record().await;
    let at_start = rows
        .iter()
        .filter(|plan| plan.row.kind == SignInKind::Agents)
        .map(|plan| (plan, Trigger::Start))
        .collect();
    inner.start_checks(&rows, &record, at_start);
    loop {
        let stale = inner.lock().stale;
        if stale {
            inner.rederive().await;
        }
        let (due, next) = inner.due_and_next(started);
        inner.launch(&due).await;
        let next = async {
            match next {
                Some(at) => tokio::time::sleep_until(at).await,
                None => std::future::pending().await,
            }
        };
        tokio::select! {
            biased;
            () = inner.cancel.cancelled() => return,
            () = inner.wake.notified() => {}
            () = next => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::Duration;

    use smithagents_core::agent::AgentProgram;
    use smithagents_core::event::EventKind;
    use smithagents_core::program::HoldReason;
    use smithagents_core::sign_ins::{SignInHoldReason, SignInKind};
    use tokio::sync::{broadcast, watch};
    use tokio::time::Instant;

    use super::assignment::Assignment;
    use super::rows::{agents_row, AgentsFacts, HoldView};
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
        /// When each check of each row started.
        starts: Mutex<HashMap<String, Vec<Instant>>>,
        /// The ids whose check waits for ever (until dropped).
        held: Mutex<HashSet<String>>,
        /// The id of every check that started, in order.
        started: watch::Sender<Vec<String>>,
        /// The ids whose check's future was dropped before it answered.
        dropped: Mutex<HashSet<String>>,
        /// How many checks of each row answered.
        answered: Mutex<HashMap<String, usize>>,
        /// The source a turn is expected to name, as the test sets it.
        expected: Mutex<ExpectedSource>,
        /// The program of each ask for the expected source and for the digest.
        expected_asked: Mutex<Vec<AgentProgram>>,
        digest_asked: Mutex<Vec<AgentProgram>>,
        /// The hold of each program, as the test sets it.
        holds: Mutex<HashMap<AgentProgram, HoldRecord>>,
        /// Each `set_hold_if` asked: the program, the record it read, the
        /// reason and the `under`.
        set_asked: Mutex<Vec<SetAsked>>,
        /// Each `lift_hold_if` asked: the program and the record it read.
        lift_asked: Mutex<Vec<(AgentProgram, HoldRecord)>>,
        /// The digest of what is assigned, as the test sets it.
        digest: Mutex<String>,
        /// A hold can be neither set nor lifted: the store refuses.
        holds_fail: AtomicBool,
        /// The plugins that are agent providers, as the test sets them.
        providers: Mutex<HashSet<String>>,
        /// When set, the fake keeps a hold like the program service does:
        /// a set or a lift that changes `holds` says so and publishes
        /// `programs_updated` on this bus; one that changes nothing says no
        /// and publishes nothing.
        store_bus: Mutex<Option<EventBus>>,
        /// Each `held_git` asked: the host and the rows it was given.
        held_asked: Mutex<Vec<(String, Vec<SignIn>)>>,
    }

    /// One `set_hold_if` the fake was asked.
    type SetAsked = (AgentProgram, Option<HoldRecord>, HoldReason, String);

    /// Says, when dropped before it is `done`, that a check's future was
    /// dropped before it answered.
    struct DropGuard<'a> {
        dropped: &'a Mutex<HashSet<String>>,
        id: String,
        done: bool,
    }

    impl Drop for DropGuard<'_> {
        fn drop(&mut self) {
            if !self.done {
                self.dropped.lock().unwrap().insert(self.id.clone());
            }
        }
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
                starts: Mutex::default(),
                held: Mutex::default(),
                started: watch::channel(Vec::new()).0,
                dropped: Mutex::default(),
                answered: Mutex::default(),
                expected: Mutex::new(ExpectedSource::Any),
                expected_asked: Mutex::default(),
                digest_asked: Mutex::default(),
                holds: Mutex::default(),
                set_asked: Mutex::default(),
                lift_asked: Mutex::default(),
                digest: Mutex::new("d".repeat(64)),
                holds_fail: AtomicBool::new(false),
                providers: Mutex::default(),
                store_bus: Mutex::new(None),
                held_asked: Mutex::default(),
            })
        }

        fn calls(&self, id: &str) -> usize {
            let calls = self.calls.lock().unwrap();
            calls.get(id).copied().unwrap_or(0)
        }

        /// The row's check answers `state` from now on.
        fn answer(&self, id: &str, state: SignInState) {
            self.answer_with(
                id,
                Checked {
                    state,
                    message: None,
                    at: at(),
                    readings: None,
                },
            );
        }

        /// How long after `t0` each check of the row started.
        fn since(&self, id: &str, t0: Instant) -> Vec<Duration> {
            let starts = self.starts.lock().unwrap();
            let at = starts.get(id).cloned().unwrap_or_default();
            at.into_iter().map(|at| at - t0).collect()
        }

        /// [`since`](Self::since) in whole seconds.
        fn offsets(&self, id: &str, t0: Instant) -> Vec<u64> {
            let since = self.since(id, t0);
            since.iter().map(Duration::as_secs).collect()
        }

        /// The minutes from `t0` to the first check of the row, then from
        /// each check to the next, whole.
        fn minutes_between_calls(&self, id: &str, t0: Instant) -> Vec<u64> {
            let since = self.since(id, t0);
            let before = std::iter::once(&Duration::ZERO).chain(since.iter());
            before
                .zip(since.iter())
                .map(|(a, b)| (*b - *a).as_secs() / 60)
                .collect()
        }

        /// The minutes from `asked` to each check of the row that started at
        /// or after it, whole.
        fn minutes_since(&self, asked: Instant, id: &str) -> Vec<u64> {
            let starts = self.starts.lock().unwrap();
            let at = starts.get(id).cloned().unwrap_or_default();
            at.into_iter()
                .filter(|at| *at >= asked)
                .map(|at| (at - asked).as_secs() / 60)
                .collect()
        }

        /// The row's check waits for ever, until it is dropped.
        fn hold(&self, id: &str) {
            self.held.lock().unwrap().insert(id.to_owned());
        }

        /// Until a check of the row has started.
        async fn until_started(&self, id: &str) {
            let mut rx = self.started.subscribe();
            rx.wait_for(|ids| ids.iter().any(|started| started == id))
                .await
                .unwrap_or_else(|e| panic!("the record ended: {e}"));
        }

        /// Whether a check of the row was dropped before it answered.
        fn dropped(&self, id: &str) -> bool {
            self.dropped.lock().unwrap().contains(id)
        }

        /// How many checks of the row answered.
        fn answers(&self, id: &str) -> usize {
            self.answered.lock().unwrap().get(id).copied().unwrap_or(0)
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
        async fn rows(&self, _record: &SignInsRecord) -> Vec<RowPlan> {
            self.rows_asked.add();
            self.rows.lock().unwrap().clone()
        }

        async fn check(
            &self,
            row: &RowPlan,
            _record: &SignInsRecord,
            _options: &SignInOptions,
        ) -> Option<Checked> {
            let id = row.row.id.clone();
            *self.calls.lock().unwrap().entry(id.clone()).or_default() += 1;
            self.starts
                .lock()
                .unwrap()
                .entry(id.clone())
                .or_default()
                .push(Instant::now());
            self.started.send_modify(|ids| ids.push(id.clone()));
            let mut guard = DropGuard {
                dropped: &self.dropped,
                id: id.clone(),
                done: false,
            };
            let held = self.held.lock().unwrap().contains(&id);
            if held {
                std::future::pending::<()>().await;
            }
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
            guard.done = true;
            *self.answered.lock().unwrap().entry(id).or_default() += 1;
            answer
                .or_else(|| self.fallback.lock().unwrap().clone())
                .or_else(|| Some(signed_in(at())))
        }

        async fn agent_env(
            &self,
            _record: &SignInsRecord,
            _program: AgentProgram,
            _skip: &SkipFn<'_>,
        ) -> Result<AgentEnv, EnvRefusal> {
            Ok(AgentEnv::default())
        }

        async fn agent_env_plain(&self, _skip: &SkipFn<'_>) -> Result<AgentEnv, String> {
            Ok(AgentEnv::default())
        }

        async fn container_git(&self) -> Result<Option<GitCredential>, String> {
            Ok(None)
        }

        async fn container_git_host(&self) -> Option<String> {
            None
        }

        async fn held_git(&self, host: &str, sign_ins: &[SignIn]) -> HeldGit {
            self.held_asked
                .lock()
                .unwrap()
                .push((host.to_owned(), sign_ins.to_vec()));
            HeldGit {
                signs_in: Some("Held".into()),
                ..HeldGit::default()
            }
        }

        async fn held_compare(&self, _host: &str) -> Option<String> {
            None
        }

        async fn expected_source(
            &self,
            _record: &SignInsRecord,
            program: AgentProgram,
        ) -> ExpectedSource {
            self.expected_asked.lock().unwrap().push(program);
            *self.expected.lock().unwrap()
        }

        async fn assigned_digest(&self, _record: &SignInsRecord, program: AgentProgram) -> String {
            self.digest_asked.lock().unwrap().push(program);
            self.digest.lock().unwrap().clone()
        }

        fn hold(&self, program: AgentProgram) -> Option<HoldRecord> {
            self.holds.lock().unwrap().get(&program).cloned()
        }

        fn is_agent_provider(&self, plugin_id: &str) -> bool {
            self.providers.lock().unwrap().contains(plugin_id)
        }

        async fn set_hold_if(
            &self,
            program: AgentProgram,
            read: Option<HoldRecord>,
            reason: HoldReason,
            under: String,
        ) -> Result<bool, StoreError> {
            self.set_asked
                .lock()
                .unwrap()
                .push((program, read, reason, under.clone()));
            if self.holds_fail.load(Ordering::SeqCst) {
                return Err(StoreError::Corrupt("a made-up failure".into()));
            }
            let bus = self.store_bus.lock().unwrap().clone();
            let Some(bus) = bus else {
                return Ok(true);
            };
            let next = hold_of(reason, Some(under));
            let before = self.holds.lock().unwrap().insert(program, next.clone());
            let changed = before.as_ref() != Some(&next);
            if changed {
                bus.publish(EventKind::ProgramsUpdated {});
            }
            Ok(changed)
        }

        async fn lift_hold_if(
            &self,
            program: AgentProgram,
            read: HoldRecord,
        ) -> Result<bool, StoreError> {
            self.lift_asked.lock().unwrap().push((program, read));
            if self.holds_fail.load(Ordering::SeqCst) {
                return Err(StoreError::Corrupt("a made-up failure".into()));
            }
            let bus = self.store_bus.lock().unwrap().clone();
            let Some(bus) = bus else {
                return Ok(true);
            };
            let changed = self.holds.lock().unwrap().remove(&program).is_some();
            if changed {
                bus.publish(EventKind::ProgramsUpdated {});
            }
            Ok(changed)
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

        async fn save_forgetting(
            &self,
            record: &SignInsRecord,
            _sessions: &[AgentId],
        ) -> Result<(), StoreError> {
            self.save(record).await
        }

        fn offers_own_folder(&self, program: AgentProgram) -> bool {
            program != AgentProgram::Agy
        }

        fn make_own_folder(&self, _program: AgentProgram) -> std::io::Result<()> {
            Ok(())
        }

        async fn sign_out(&self, _program: AgentProgram) -> Result<(), SignInError> {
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
        agents_row(&claude_facts())
    }

    fn claude_facts() -> AgentsFacts<'static> {
        AgentsFacts {
            program: AgentProgram::ClaudeCode,
            label: "Claude Code",
            command: "claude",
            variables: Vec::new(),
            assignment: Assignment::default(),
            folder: None,
            hold: None,
            gone: false,
        }
    }

    /// The row of Claude Code as the service derives it while the program is
    /// held for `reason` by the sign-in service itself.
    fn plan_with_hold(reason: HoldReason) -> RowPlan {
        agents_row(&AgentsFacts {
            hold: Some(HoldView {
                reason,
                since: at(),
                owned: true,
                origin: assignment::Origin::Check,
                digest: Some("a".repeat(64)),
            }),
            ..claude_facts()
        })
    }

    fn signed_in_check() -> Checked {
        signed_in(at())
    }

    #[test]
    fn a_row_is_the_worse_of_its_check_and_its_hold_and_says_the_holds_design_sentence_when_made_from_it(
    ) {
        use SignInState::*;
        for (reason, state) in [
            (HoldReason::Refused, Refused),
            (HoldReason::AccountOnHold, Refused),
            (HoldReason::Organization, Refused),
            (HoldReason::SignedOut, SignedOut),
            (HoldReason::Gone, SignedOut),
            (HoldReason::OtherSignIn, OtherSignIn),
        ] {
            let merged = merged(&plan_with_hold(reason), Some(&signed_in_check()), false);
            assert_eq!(merged.state, state, "{reason:?}");
            assert_eq!(
                merged.agents.unwrap().hold.unwrap().reason,
                SignInHoldReason::from(reason)
            );
        }
        for reason in [
            HoldReason::Limit,
            HoldReason::Failing,
            HoldReason::Unrecognised,
        ] {
            let merged = merged(&plan_with_hold(reason), Some(&signed_in_check()), false);
            assert_eq!(merged.state, SignedIn, "{reason:?}");
            assert!(merged.agents.unwrap().hold.is_some(), "{reason:?}");
        }
        let said =
            |reason, last: Option<&Checked>| merged(&plan_with_hold(reason), last, false).message;
        let check = signed_in_check();
        assert_eq!(
            said(HoldReason::Refused, Some(&check)).as_deref(),
            Some("Claude Code refused the agents' sign-in.")
        );
        assert_eq!(
            said(HoldReason::AccountOnHold, Some(&check)).as_deref(),
            Some("Claude Code refused the agents' sign-in: the account is on hold.")
        );
        assert_eq!(
            said(HoldReason::Organization, Some(&check)).as_deref(),
            Some("Claude Code refused the agents' sign-in: its organization does not allow it.")
        );
        // Made from the hold alone (no check yet: a restart): the hold's design sentence.
        assert_eq!(
            said(HoldReason::OtherSignIn, None).as_deref(),
            Some("Claude Code runs with another sign-in than the one assigned to its agents, so they wait. Sign-ins says which; fix it, then Check now.")
        );
        // A check that is as bad as the hold keeps its own sentence.
        let signed_out = Checked {
            state: SignedOut,
            message: Some("a check's own sentence".into()),
            ..signed_in_check()
        };
        assert_eq!(
            said(HoldReason::SignedOut, Some(&signed_out)).as_deref(),
            Some("a check's own sentence")
        );
        assert!(!format!("{:?}", plan_with_hold(HoldReason::Refused)).contains("digest"));
    }

    #[test]
    fn a_check_made_before_a_pointer_was_removed_reads_the_gone_state_and_not_the_stale_check() {
        let gone = agents_row(&AgentsFacts {
            gone: true,
            assignment: Assignment {
                choice: smithagents_core::sign_ins::SignInChoice::Secrets,
                ..Assignment::default()
            },
            ..claude_facts()
        });
        // No hold has been set yet (it comes with the next check or the next
        // start): the row says what is true now.
        let stale = merged(&gone, Some(&signed_in_check()), false);
        assert_eq!(stale.state, SignInState::SignedOut);
        assert!(stale
            .message
            .as_deref()
            .is_some_and(|m| m.starts_with("the sign-in assigned to Claude Code cannot be found")));
        // A check that is as bad does not take the sentence: the gone one
        // tells the owner to assign a sign-in again; a worse check wins.
        let signed_out = Checked {
            state: SignInState::SignedOut,
            message: Some("a check's own sentence".into()),
            ..signed_in_check()
        };
        assert_eq!(
            merged(&gone, Some(&signed_out), false).message,
            gone.row.message
        );
        let refused = Checked {
            state: SignInState::Refused,
            message: Some("a refusal".into()),
            ..signed_in_check()
        };
        assert_eq!(
            merged(&gone, Some(&refused), false).state,
            SignInState::Refused
        );
    }

    #[test]
    fn a_row_whose_sign_in_is_gone_names_no_account_from_a_stale_check() {
        let gone = agents_row(&AgentsFacts {
            gone: true,
            assignment: Assignment {
                choice: smithagents_core::sign_ins::SignInChoice::Secrets,
                ..Assignment::default()
            },
            ..claude_facts()
        });
        let stale = Checked {
            readings: Some(readings()),
            ..signed_in_check()
        };
        let row = merged(&gone, Some(&stale), false);
        assert_eq!(row.state, SignInState::SignedOut);
        let agents = row.agents.expect("an agents row");
        assert_eq!(
            (agents.auth_method, agents.account, agents.ends_at),
            (None, None, None)
        );
        assert!(agents.ends_by.is_none());
    }

    #[test]
    fn a_gone_hold_beating_a_stale_signed_in_check_names_no_account_either() {
        let held = agents_row(&AgentsFacts {
            hold: Some(HoldView {
                reason: HoldReason::Gone,
                since: at(),
                owned: true,
                origin: assignment::Origin::Check,
                digest: Some("a".repeat(64)),
            }),
            assignment: Assignment {
                choice: smithagents_core::sign_ins::SignInChoice::Secrets,
                ..Assignment::default()
            },
            ..claude_facts()
        });
        let stale = Checked {
            readings: Some(readings()),
            ..signed_in_check()
        };
        let row = merged(&held, Some(&stale), false);
        assert_eq!(row.state, SignInState::SignedOut);
        let agents = row.agents.expect("an agents row");
        assert_eq!(
            (agents.auth_method, agents.account, agents.ends_at),
            (None, None, None)
        );
        assert!(agents.ends_by.is_none());
    }

    #[test]
    fn a_gone_pointer_with_no_hold_yet_beside_a_signed_out_check_says_the_gone_sentence() {
        let gone = agents_row(&AgentsFacts {
            gone: true,
            assignment: Assignment {
                choice: smithagents_core::sign_ins::SignInChoice::Secrets,
                ..Assignment::default()
            },
            ..claude_facts()
        });
        let planned = gone.row.message.clone();
        assert!(planned
            .as_deref()
            .is_some_and(|sentence| sentence.contains("cannot be found in Secrets")));
        let signed_out = Checked {
            state: SignInState::SignedOut,
            message: Some("Claude Code is signed out.".into()),
            at: at(),
            readings: Some(readings()),
        };
        let row = merged(&gone, Some(&signed_out), false);
        assert_eq!(row.state, SignInState::SignedOut);
        assert_eq!(row.message, planned, "assign a sign-in again, not sign in");
        let agents = row.agents.expect("an agents row");
        assert_eq!(
            (agents.auth_method, agents.account, agents.ends_at),
            (None, None, None)
        );
    }

    #[test]
    fn a_gone_hold_beside_a_signed_out_check_says_the_gone_sentence_and_names_no_account() {
        let gone = plan_with_hold(HoldReason::Gone);
        let planned = gone.row.message.clone();
        assert!(
            planned
                .as_deref()
                .is_some_and(|sentence| sentence.contains("cannot be found in Secrets")),
            "{planned:?}"
        );
        let signed_out = Checked {
            state: SignInState::SignedOut,
            message: Some("Claude Code is signed out.".into()),
            at: at(),
            readings: Some(readings()),
        };
        let row = merged(&gone, Some(&signed_out), false);
        assert_eq!(row.state, SignInState::SignedOut);
        assert_eq!(
            row.message, planned,
            "the owner is told to assign a sign-in again, not to sign in"
        );
        let agents = row.agents.expect("an agents row");
        assert_eq!(
            (agents.auth_method, agents.account, agents.ends_at),
            (None, None, None)
        );
        // A plain `signed_out` hold keeps the check's own sentence.
        let plain = merged(
            &plan_with_hold(HoldReason::SignedOut),
            Some(&signed_out),
            false,
        );
        assert_eq!(plain.message.as_deref(), Some("Claude Code is signed out."));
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

    #[test]
    fn the_options_hold_on_both_switches_by_default_and_each_switch_is_its_own() {
        let held = SignInOptions::default();
        assert!(held.hold_on_other_folder && held.hold_on_other_key_under_own_folder);
        let folder_off = SignInOptions {
            hold_on_other_folder: false,
            ..held
        };
        let key_off = SignInOptions {
            hold_on_other_key_under_own_folder: false,
            ..held
        };
        assert!(!folder_off.hold_on_other_folder && folder_off.hold_on_other_key_under_own_folder);
        assert!(key_off.hold_on_other_folder && !key_off.hold_on_other_key_under_own_folder);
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

    /// The agents row of Codex, as a daemon that cannot run it derives it.
    fn codex_row() -> RowPlan {
        let mut plan = agents_row(&AgentsFacts {
            program: AgentProgram::Codex,
            label: "Codex",
            command: "codex",
            ..claude_facts()
        });
        plan.check = RowCheck::None;
        plan.row.state = SignInState::Unknown;
        plan
    }

    // Everything below waits on the paused tokio clock: the fake answers at
    // once and records the instant of each call.

    /// What `check_plugin` hands the service for a plugin row with no check
    /// of its own is the row re-read from the secrets: the `Checked` the
    /// service counts. An `unknown` one doubles the wait before the next
    /// interval check, and a known one resets it. (A check that left
    /// nothing counts as an end with no state, which never doubles: the
    /// mutation of `finish` that drops the state shows it.)
    #[tokio::test(start_paused = true)]
    async fn a_plugin_row_read_again_as_unknown_doubles_the_wait_and_a_known_reading_resets_it() {
        let (fake, svc, bus) = service(vec![plugin_row_with_check("p")]);
        fake.answer("plugin:p", SignInState::Unknown);
        let handle = svc.start(&bus);
        let t0 = Instant::now();
        tokio::time::sleep(Duration::from_secs((15 + 30 + 60) * 60 + 1)).await;
        assert_eq!(fake.minutes_between_calls("plugin:p", t0), [15, 30, 60]);
        fake.answer("plugin:p", SignInState::SignedIn);
        tokio::time::sleep(Duration::from_secs((120 + 15) * 60)).await;
        assert_eq!(
            fake.minutes_between_calls("plugin:p", t0),
            [15, 30, 60, 120, 15],
            "the known reading ends the doubling"
        );
        handle.shutdown().await;
    }

    #[tokio::test(start_paused = true)]
    async fn an_unknown_row_backs_off_to_four_hours_and_a_person_resets_it() {
        let (fake, svc, bus) = service(vec![plugin_row_with_check("p")]);
        fake.answer("plugin:p", SignInState::Unknown);
        let handle = svc.start(&bus);
        let t0 = Instant::now();
        tokio::time::sleep(Duration::from_secs(
            (15 + 30 + 60 + 120 + 240 + 240) * 60 + 1,
        ))
        .await;
        assert_eq!(
            fake.minutes_between_calls("plugin:p", t0),
            [15, 30, 60, 120, 240, 240]
        );
        svc.check_now(Some("plugin:p")).await.unwrap();
        let asked = Instant::now();
        tokio::time::sleep(Duration::from_secs(16 * 60)).await;
        assert_eq!(fake.minutes_since(asked, "plugin:p"), [0, 15]); // the person's, then one interval later
        handle.shutdown().await;
    }

    #[tokio::test(start_paused = true)]
    async fn the_start_checks_the_agents_at_once_and_the_rest_one_interval_later() {
        let (fake, svc, bus) = service(vec![claude_row(), plugin_row_with_check("p")]);
        let t0 = Instant::now();
        let handle = svc.start(&bus);
        tokio::time::sleep(Duration::from_secs(1)).await;
        assert_eq!(
            (
                fake.offsets("agents:claude_code", t0),
                fake.offsets("plugin:p", t0)
            ),
            (vec![0], vec![])
        );
        tokio::time::sleep_until(t0 + Duration::from_secs(15 * 60 + 1)).await;
        assert_eq!(
            (
                fake.offsets("agents:claude_code", t0),
                fake.offsets("plugin:p", t0)
            ),
            (vec![0, 900], vec![900])
        );
        handle.shutdown().await;
    }

    /// A `plugin_updated` of plugin `id`, as the bus carries one.
    fn plugin_updated(id: &str) -> EventKind {
        EventKind::PluginUpdated(smithagents_core::plugin::PluginStatus {
            id: id.to_owned(),
            name: id.to_owned(),
            version: "0.1.0".to_owned(),
            host: "in-process".to_owned(),
            builtin: true,
            enabled: true,
            state: smithagents_core::plugin::PluginState::Ready,
            hosts: Vec::new(),
            secrets: Vec::new(),
            settings: Vec::new(),
            resources: Vec::new(),
            icon: None,
            tools: Vec::new(),
            views: Vec::new(),
            not_honoured: Vec::new(),
            provides: Vec::new(),
            git_hosts: Vec::new(),
            actions: Vec::new(),
        })
    }

    #[tokio::test(start_paused = true)]
    async fn programs_updated_and_an_agent_providers_plugin_updated_check_the_agents_rows() {
        let (fake, svc, bus) = service(vec![claude_row()]);
        fake.providers
            .lock()
            .unwrap()
            .insert("claude-plugin".into());
        let t0 = Instant::now();
        let handle = svc.start(&bus);
        tokio::time::sleep_until(t0 + Duration::from_secs(70)).await;
        bus.publish(EventKind::ProgramsUpdated {});
        tokio::time::sleep_until(t0 + Duration::from_secs(75)).await;
        assert_eq!(
            fake.offsets("agents:claude_code", t0),
            [0, 72],
            "programs_updated checks the row once, as a change"
        );
        tokio::time::sleep_until(t0 + Duration::from_secs(140)).await;
        bus.publish(plugin_updated("some-other-plugin"));
        tokio::time::sleep_until(t0 + Duration::from_secs(150)).await;
        assert_eq!(
            fake.offsets("agents:claude_code", t0),
            [0, 72],
            "a plugin that is no agent provider changes nothing"
        );
        bus.publish(plugin_updated("claude-plugin"));
        tokio::time::sleep_until(t0 + Duration::from_secs(155)).await;
        assert_eq!(
            fake.offsets("agents:claude_code", t0),
            [0, 72, 152],
            "an agent provider's plugin_updated checks the row once"
        );
        handle.shutdown().await;
    }

    #[tokio::test(start_paused = true)]
    async fn a_hold_this_service_sets_does_not_start_a_loop_of_rechecks() {
        let claude = AgentProgram::ClaudeCode;
        let (fake, svc, bus) = service(vec![assigned_row(claude, SignInChoice::OwnFolder, &[])]);
        *fake.store_bus.lock().unwrap() = Some(bus.clone());
        fake.answer(CLAUDE_ROW, SignInState::SignedOut);
        let t0 = Instant::now();
        let handle = svc.start(&bus);
        // The start's check holds the program signed_out and the hold's
        // programs_updated re-checks the row once; that check finds the same
        // and publishes nothing.
        tokio::time::sleep_until(t0 + Duration::from_secs(600)).await;
        assert_eq!(
            fake.calls(CLAUDE_ROW),
            2,
            "one check, one re-check, no more"
        );
        assert_eq!(fake.set_asked.lock().unwrap().len(), 1, "set once");
        // A person's check that lifts the hold re-checks once, and stops.
        fake.answer(CLAUDE_ROW, SignInState::SignedIn);
        must_check(&svc).await;
        assert_eq!(fake.lift_asked.lock().unwrap().len(), 1, "lifted once");
        tokio::time::sleep_until(t0 + Duration::from_secs(1200)).await;
        assert_eq!(
            fake.calls(CLAUDE_ROW),
            4,
            "the person's check and one re-check, no more"
        );
        assert_eq!(fake.lift_asked.lock().unwrap().len(), 1, "no second lift");
        handle.shutdown().await;
    }

    #[tokio::test(start_paused = true)]
    async fn a_change_checks_the_agents_once_after_two_quiet_seconds() {
        let (fake, svc, bus) = service(vec![claude_row()]);
        let t0 = Instant::now();
        let handle = svc.start(&bus);
        for at_ms in [70_000, 70_500, 71_000] {
            tokio::time::sleep_until(t0 + Duration::from_millis(at_ms)).await;
            bus.publish(EventKind::SecretsUpdated {});
        }
        tokio::time::sleep_until(t0 + Duration::from_secs(74)).await;
        assert_eq!(
            fake.offsets("agents:claude_code", t0),
            [0, 73],
            "one check, two seconds after the last change"
        );
        tokio::time::sleep_until(t0 + Duration::from_secs(80)).await;
        bus.publish(EventKind::SecretsUpdated {});
        tokio::time::sleep_until(t0 + Duration::from_secs(132)).await;
        assert_eq!(
            fake.offsets("agents:claude_code", t0),
            [0, 73],
            "within 60 seconds of a check it waits"
        );
        tokio::time::sleep_until(t0 + Duration::from_secs(134)).await;
        assert_eq!(
            fake.offsets("agents:claude_code", t0),
            [0, 73, 133],
            "deferred to the 60-second mark, not dropped"
        );
        handle.shutdown().await;
    }

    #[tokio::test(start_paused = true)]
    async fn only_when_asked_runs_no_interval_check() {
        let (fake, svc, bus) = service(vec![claude_row(), plugin_row_with_check("p")]);
        let t0 = Instant::now();
        let handle = svc.start(&bus);
        svc.set_interval(None).await.unwrap();
        tokio::time::sleep(Duration::from_secs(24 * 60 * 60)).await;
        assert_eq!(
            (
                fake.offsets("agents:claude_code", t0),
                fake.offsets("plugin:p", t0)
            ),
            (vec![0], vec![])
        );
        svc.check_now(Some("plugin:p")).await.unwrap();
        assert_eq!(
            fake.offsets("plugin:p", t0),
            [24 * 60 * 60],
            "a person's check still runs"
        );
        handle.shutdown().await;
    }

    #[tokio::test(start_paused = true)]
    async fn a_new_program_s_row_appears_on_its_event_and_shutdown_stops_everything() {
        let (fake, svc, bus) = service(vec![claude_row()]);
        let mut events = bus.subscribe(None).unwrap().live;
        let t0 = Instant::now();
        let handle = svc.start(&bus);
        tokio::time::sleep(Duration::from_secs(1)).await;
        while events.try_recv().is_ok() {}
        fake.set_rows(vec![claude_row(), codex_row()]); // codex_row: RowCheck::None, unknown
        bus.publish(EventKind::ProgramsUpdated {});
        tokio::time::sleep(Duration::from_secs(1)).await;
        // the event first: `overview()` itself re-derives and publishes, so it is read only after
        assert!(
            std::iter::from_fn(|| events.try_recv().ok())
                .any(|e| e.kind == EventKind::SignInsUpdated {}),
            "the follower re-derived and announced the new row"
        );
        let ids: Vec<String> = svc
            .overview()
            .await
            .sign_ins
            .into_iter()
            .map(|r| r.id)
            .collect();
        assert_eq!(ids, ["agents:claude_code", "agents:codex"]);
        handle.shutdown().await;
        let before = fake.offsets("agents:claude_code", t0);
        bus.publish(EventKind::SecretsUpdated {});
        tokio::time::sleep(Duration::from_secs(24 * 60 * 60)).await;
        assert_eq!(
            fake.offsets("agents:claude_code", t0),
            before,
            "nothing runs after shutdown"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn shutdown_waits_for_a_check_in_flight_and_drops_it() {
        // `fake.hold(id)`: that row's check waits for ever; `fake.dropped(id)`: its check's
        // future was dropped before it answered (a guard in the fake's future sets it on drop).
        // That the check's child process dies with it is proved on a real one, in
        // `tests/sign_ins.rs` (`shutdown_kills_what_a_check_started`).
        let (fake, svc, bus) = service(vec![claude_row(), plugin_row_with_check("p")]);
        fake.hold("plugin:p");
        let handle = svc.start(&bus);
        svc.request_check(Some("plugin:p")).await.unwrap();
        fake.until_started("plugin:p").await;
        tokio::time::timeout(Duration::from_secs(5), handle.shutdown())
            .await
            .unwrap_or_else(|_| panic!("shutdown did not return with a check held"));
        assert!(fake.dropped("plugin:p"), "the held check was not dropped");
        assert_eq!(
            fake.answers("plugin:p"),
            0,
            "a cancelled check records nothing"
        );
        assert!(
            !svc.overview().await.sign_ins[1].checking,
            "no row is left checking"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn an_interval_check_comes_at_the_interval_and_not_a_moment_before() {
        let (fake, svc, bus) = service(vec![plugin_row_with_check("p")]);
        fake.answer("plugin:p", SignInState::Unknown);
        let t0 = Instant::now();
        let handle = svc.start(&bus);
        let ms = Duration::from_millis(10);
        let calls = || fake.calls("plugin:p");
        tokio::time::sleep_until(t0 + Duration::from_secs(15 * 60) - ms).await;
        assert_eq!(calls(), 0, "just before the interval");
        tokio::time::sleep_until(t0 + Duration::from_secs(15 * 60) + ms).await;
        assert_eq!(calls(), 1, "just after it");
        // it ended unknown: the next wait is twice the interval
        tokio::time::sleep_until(t0 + Duration::from_secs(45 * 60) - ms).await;
        assert_eq!(calls(), 1, "just before the doubled wait");
        tokio::time::sleep_until(t0 + Duration::from_secs(45 * 60) + ms).await;
        assert_eq!(calls(), 2, "just after it");
        handle.shutdown().await;
    }

    #[tokio::test(start_paused = true)]
    async fn a_change_waits_for_the_sixty_second_mark_to_the_millisecond() {
        let (fake, svc, bus) = service(vec![claude_row()]);
        let t0 = Instant::now();
        let handle = svc.start(&bus);
        tokio::time::sleep_until(t0 + Duration::from_secs(50)).await;
        bus.publish(EventKind::SecretsUpdated {});
        let ms = Duration::from_millis(10);
        tokio::time::sleep_until(t0 + Duration::from_secs(60) - ms).await;
        assert_eq!(fake.calls("agents:claude_code"), 1, "just before the mark");
        tokio::time::sleep_until(t0 + Duration::from_secs(60) + ms).await;
        assert_eq!(fake.calls("agents:claude_code"), 2, "just after it");
        handle.shutdown().await;
    }

    #[tokio::test(start_paused = true)]
    async fn a_lagged_bus_rederives_and_the_loop_keeps_going() {
        let fake = Fake::new(vec![claude_row()], true);
        let bus = EventBus::new(2);
        let svc = SignInService::new(fake.clone(), &bus, CancellationToken::new());
        let t0 = Instant::now();
        let handle = svc.start(&bus);
        tokio::time::sleep(Duration::from_secs(1)).await;
        let asked = fake.rows_asked.get();
        // more events than the bus keeps, with no chance to read between them
        for _ in 0..5 {
            bus.publish(EventKind::SignInsUpdated {});
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
        assert!(
            fake.rows_asked.get() > asked,
            "a receiver that lagged derived the rows again"
        );
        // A lost event may have been a `secrets_updated`: the lag counts as
        // a change, checked at the 60-second mark.
        tokio::time::sleep_until(t0 + Duration::from_secs(61)).await;
        assert_eq!(
            fake.offsets("agents:claude_code", t0),
            [0, 60],
            "a lag is a change"
        );
        tokio::time::sleep_until(t0 + Duration::from_secs(100)).await;
        bus.publish(EventKind::SecretsUpdated {});
        tokio::time::sleep_until(t0 + Duration::from_secs(121)).await;
        assert_eq!(
            fake.offsets("agents:claude_code", t0),
            [0, 60, 120],
            "the follower and the loop still work"
        );
        handle.shutdown().await;
    }

    #[tokio::test(start_paused = true)]
    async fn a_new_interval_moves_the_next_check_of_a_row_already_checked() {
        let (fake, svc, bus) = service(vec![claude_row()]);
        let t0 = Instant::now();
        let handle = svc.start(&bus);
        tokio::time::sleep(Duration::from_secs(10)).await;
        svc.set_interval(Some(5)).await.unwrap();
        tokio::time::sleep_until(t0 + Duration::from_secs(301)).await;
        assert_eq!(
            fake.offsets("agents:claude_code", t0),
            [0, 300],
            "15 to 5 minutes: five minutes after the last check"
        );
        handle.shutdown().await;
    }

    #[tokio::test(start_paused = true)]
    async fn an_interval_set_after_only_when_asked_counts_from_the_last_check() {
        let (fake, svc, bus) = service(vec![claude_row()]);
        let t0 = Instant::now();
        let handle = svc.start(&bus);
        tokio::time::sleep(Duration::from_secs(10)).await;
        svc.set_interval(None).await.unwrap();
        tokio::time::sleep(Duration::from_secs(90)).await;
        svc.set_interval(Some(5)).await.unwrap();
        tokio::time::sleep_until(t0 + Duration::from_secs(301)).await;
        assert_eq!(fake.offsets("agents:claude_code", t0), [0, 300]);
        handle.shutdown().await;
    }

    #[tokio::test(start_paused = true)]
    async fn a_person_who_joins_a_check_under_way_asked_for_it() {
        let (fake, svc, bus) = gated(vec![plugin_row_with_check("p")]);
        fake.answer("plugin:p", SignInState::Unknown);
        let t0 = Instant::now();
        let handle = svc.start(&bus);
        tokio::time::sleep_until(t0 + Duration::from_secs(15 * 60 + 1)).await;
        fake.running.until(1).await; // the interval's check, held
        let joiner = tokio::spawn({
            let svc = svc.clone();
            async move { svc.check_now(Some("plugin:p")).await }
        });
        until(|| async { svc.askers("plugin:p") >= 2 }).await;
        fake.open_gate();
        joiner.await.unwrap().unwrap();
        let ended = Instant::now();
        // the interval, not the back-off of an interval check that ended unknown
        tokio::time::sleep_until(ended + Duration::from_secs(15 * 60) - Duration::from_millis(100))
            .await;
        assert_eq!(fake.calls("plugin:p"), 1);
        tokio::time::sleep_until(ended + Duration::from_secs(15 * 60) + Duration::from_millis(100))
            .await;
        assert_eq!(fake.calls("plugin:p"), 2);
        handle.shutdown().await;
    }

    #[tokio::test(start_paused = true)]
    async fn a_change_while_a_check_is_under_way_is_checked_after_it() {
        let (fake, svc, bus) = gated(vec![claude_row()]);
        let t0 = Instant::now();
        let handle = svc.start(&bus);
        tokio::time::sleep_until(t0 + Duration::from_secs(10)).await;
        fake.running.until(1).await; // the start's check, held
        bus.publish(EventKind::SecretsUpdated {});
        tokio::time::sleep(Duration::from_secs(1)).await;
        fake.open_gate();
        tokio::time::sleep_until(t0 + Duration::from_secs(69)).await;
        assert_eq!(fake.calls("agents:claude_code"), 1);
        tokio::time::sleep_until(t0 + Duration::from_secs(72)).await;
        assert_eq!(
            fake.offsets("agents:claude_code", t0),
            [0, 71],
            "a minute after the check that was under way ended"
        );
        handle.shutdown().await;
    }

    #[tokio::test(start_paused = true)]
    async fn a_new_agents_row_with_a_check_is_checked_as_after_a_change() {
        let (fake, svc, bus) = service(vec![claude_row()]);
        let t0 = Instant::now();
        let handle = svc.start(&bus);
        tokio::time::sleep(Duration::from_secs(5)).await;
        let mut agy = claude_row();
        agy.row.id = "agents:agy".into();
        fake.set_rows(vec![claude_row(), agy]);
        bus.publish(EventKind::ProgramsUpdated {});
        tokio::time::sleep_until(t0 + Duration::from_secs(8)).await;
        assert_eq!(
            fake.offsets("agents:agy", t0),
            [7],
            "two quiet seconds after it appeared, not a whole interval"
        );
        handle.shutdown().await;
    }

    #[tokio::test(start_paused = true)]
    async fn a_steady_stream_of_changes_is_checked_once_a_minute() {
        let (fake, svc, bus) = service(vec![claude_row()]);
        let t0 = Instant::now();
        let handle = svc.start(&bus);
        for n in 0..20 {
            tokio::time::sleep_until(t0 + Duration::from_secs(3 + 10 * n)).await;
            bus.publish(EventKind::SecretsUpdated {});
        }
        tokio::time::sleep_until(t0 + Duration::from_secs(200)).await;
        assert_eq!(fake.offsets("agents:claude_code", t0), [0, 60, 120, 180]);
        handle.shutdown().await;
    }

    #[tokio::test(start_paused = true)]
    async fn a_closed_bus_ends_the_follower_and_the_loop_goes_on() {
        let (fake, svc, bus) = service(vec![claude_row()]);
        let t0 = Instant::now();
        let handle = svc.start(&bus);
        tokio::time::sleep(Duration::from_secs(1)).await;
        assert_eq!(svc.inner.tracker.len(), 2, "the loop and the follower");
        drop(bus);
        tokio::time::sleep(Duration::from_secs(1)).await;
        assert_eq!(
            svc.inner.tracker.len(),
            1,
            "the follower ended, the loop did not"
        );
        tokio::time::sleep_until(t0 + Duration::from_secs(15 * 60 + 1)).await;
        assert_eq!(fake.offsets("agents:claude_code", t0), [0, 900]);
        handle.shutdown().await;
    }

    fn signal(
        key_source: Option<crate::harness::KeySource>,
        refusal: Option<turn::TurnRefusal>,
        ended: turn::TurnEnded,
    ) -> TurnSignal {
        TurnSignal {
            key_source,
            refusal,
            ended,
            credential_expires_at: None,
        }
    }

    fn e1_hold(reason: HoldReason) -> HoldRecord {
        HoldRecord {
            reason,
            since: at(),
            until: None,
            backoff_mins: 15,
            probing: false,
            under: None,
        }
    }

    #[tokio::test]
    async fn a_refusal_asks_for_no_expected_source_and_holds_with_the_record_it_read() {
        use turn::{TurnEnded, TurnRefusal};
        let (fake, svc, _bus) = service(vec![claude_row()]);
        let read = e1_hold(HoldReason::Refused);
        fake.holds
            .lock()
            .unwrap()
            .insert(AgentProgram::ClaudeCode, read.clone());
        let refused = signal(
            Some(crate::harness::KeySource::ApiKeyHelper),
            Some(TurnRefusal::AccountOnHold),
            TurnEnded::Failed { status_key: true },
        );
        svc.note_turn(AgentProgram::ClaudeCode, refused).await;
        assert!(
            fake.expected_asked.lock().unwrap().is_empty(),
            "a refusal says what it found whatever was expected"
        );
        let asked = fake.set_asked.lock().unwrap().clone();
        assert_eq!(asked.len(), 1, "{asked:?}");
        let (program, got, reason, under) = &asked[0];
        assert_eq!(
            (program, got.as_ref(), reason),
            (
                &AgentProgram::ClaudeCode,
                Some(&read),
                &HoldReason::AccountOnHold
            )
        );
        assert_eq!(under, &format!("turn:{}", "d".repeat(64)));
    }

    #[tokio::test]
    async fn a_completed_turn_as_expected_holds_nothing_and_another_source_holds() {
        use crate::harness::KeySource;
        use turn::TurnEnded;
        let (fake, svc, _bus) = service(vec![claude_row()]);
        *fake.expected.lock().unwrap() = ExpectedSource::Is(KeySource::None);
        let asked_of = |fake: &Fake| fake.set_asked.lock().unwrap().len();
        let claude = AgentProgram::ClaudeCode;
        svc.note_turn(
            claude,
            signal(Some(KeySource::None), None, TurnEnded::Completed),
        )
        .await;
        assert_eq!(*fake.expected_asked.lock().unwrap(), [claude]);
        assert_eq!(asked_of(&fake), 0);
        svc.note_turn(
            claude,
            signal(Some(KeySource::AnthropicApiKey), None, TurnEnded::Completed),
        )
        .await;
        let asked = fake.set_asked.lock().unwrap().clone();
        assert_eq!(asked.len(), 1);
        assert_eq!(asked[0].2, HoldReason::OtherSignIn);
        // agy and Codex name no source: it is not asked for, and they hold
        // nothing for one.
        svc.note_turn(
            AgentProgram::Codex,
            signal(Some(KeySource::ApiKeyHelper), None, TurnEnded::Completed),
        )
        .await;
        assert_eq!(*fake.expected_asked.lock().unwrap(), [claude, claude]);
        assert_eq!(asked_of(&fake), 1);
    }

    #[tokio::test]
    async fn an_end_of_e1s_own_limit_or_failing_hold_is_never_replaced_by_a_turn() {
        use turn::{TurnEnded, TurnRefusal};
        let (fake, svc, _bus) = service(vec![claude_row()]);
        for reason in [HoldReason::Limit, HoldReason::Failing] {
            fake.holds
                .lock()
                .unwrap()
                .insert(AgentProgram::ClaudeCode, e1_hold(reason));
            let refused = signal(
                None,
                Some(TurnRefusal::Refused),
                TurnEnded::Failed { status_key: true },
            );
            svc.note_turn(AgentProgram::ClaudeCode, refused).await;
        }
        assert!(fake.set_asked.lock().unwrap().is_empty());
    }

    /// Whether the loop's wake holds a stored permit (`notify_one` leaves
    /// one when nobody waits).
    async fn wake_is_stored(svc: &SignInService) -> bool {
        tokio::time::timeout(Duration::ZERO, svc.inner.wake.notified())
            .await
            .is_ok()
    }

    #[tokio::test]
    async fn note_turn_marks_the_rows_stale_wakes_nothing_and_reads_no_rows() {
        use turn::TurnEnded;
        let (fake, svc, _bus) = service(vec![claude_row()]);
        svc.overview().await;
        assert!(!svc.inner.lock().stale && !wake_is_stored(&svc).await);
        let rows_before = fake.rows_asked.get();
        svc.note_turn(
            AgentProgram::ClaudeCode,
            signal(
                Some(crate::harness::KeySource::None),
                None,
                TurnEnded::Completed,
            ),
        )
        .await;
        assert!(svc.inner.lock().stale, "the rows are to be derived again");
        assert!(
            !wake_is_stored(&svc).await,
            "the loop is woken by the agent's release, not here"
        );
        assert_eq!(fake.rows_asked.get(), rows_before, "no rows were read");
    }

    #[tokio::test]
    async fn note_turn_reads_no_rows_and_publishes_nothing_and_the_overview_says_so_once() {
        use turn::TurnEnded;
        let (fake, svc, bus) = service(vec![claude_row()]);
        // The baseline: from here on a published overview is a change.
        svc.overview().await;
        let rows_before = fake.rows_asked.get();
        let mut events = bus
            .subscribe(None)
            .unwrap_or_else(|e| panic!("a subscription: {e}"))
            .live;
        svc.note_turn(
            AgentProgram::ClaudeCode,
            signal(
                Some(crate::harness::KeySource::None),
                None,
                TurnEnded::Completed,
            ),
        )
        .await;
        assert_eq!(fake.rows_asked.get(), rows_before, "no rows were read");
        assert!(
            no_event_within(&mut events, Duration::from_millis(50)).await,
            "nothing was published"
        );
        let row = svc.overview().await.sign_ins.remove(0);
        let last_turn = row.agents.and_then(|agents| agents.last_turn);
        assert_eq!(
            last_turn.map(|turn| turn.found),
            Some(smithagents_core::sign_ins::TurnFound::Assigned)
        );
        assert_eq!(row.state, SignInState::SignedIn);
        assert!(matches!(
            next_kind(&mut events).await,
            EventKind::SignInsUpdated {}
        ));
    }

    // What a check holds and what lifts it: the table is `hold_rules`'s; the
    // tests below pin what the service reads, asks and writes around it.

    const CLAUDE_ROW: &str = "agents:claude_code";

    fn digest_text() -> String {
        "d".repeat(64)
    }

    /// A hold as the program service keeps it, with `under` as given.
    fn hold_of(reason: HoldReason, under: Option<String>) -> HoldRecord {
        HoldRecord {
            under,
            ..e1_hold(reason)
        }
    }

    /// A hold this service set, under the fake's digest.
    fn set_by(reason: HoldReason, origin: assignment::Origin) -> HoldRecord {
        hold_of(reason, Some(under(origin, &digest_text())))
    }

    /// The agents row of `program` with `choice` assigned and `variables`
    /// in `[agent_env]`; the rows of agy and Codex have no check.
    fn assigned_row(program: AgentProgram, choice: SignInChoice, variables: &[&str]) -> RowPlan {
        let mut plan = agents_row(&AgentsFacts {
            program,
            label: program.name(),
            command: program.adapter(),
            variables: variables.iter().map(|name| (*name).to_owned()).collect(),
            assignment: Assignment {
                choice,
                ..Assignment::default()
            },
            gone: choice == SignInChoice::Secrets && variables.is_empty(),
            ..claude_facts()
        });
        if program != AgentProgram::ClaudeCode {
            plan.check = RowCheck::None;
        }
        plan
    }

    fn hold_in(fake: &Fake, program: AgentProgram, hold: HoldRecord) {
        fake.holds.lock().unwrap().insert(program, hold);
    }

    fn nothing_was_set_or_lifted(fake: &Fake) -> bool {
        fake.set_asked.lock().unwrap().is_empty() && fake.lift_asked.lock().unwrap().is_empty()
    }

    #[tokio::test(start_paused = true)]
    async fn an_interval_check_never_lifts_a_turns_refusal_or_e1s_own_but_a_persons_check_does() {
        use assignment::Origin;
        let claude = AgentProgram::ClaudeCode;
        let (fake, svc, bus) = service(vec![claude_row()]);
        let turns = set_by(HoldReason::Refused, Origin::Turn);
        hold_in(&fake, claude, turns.clone());
        let t0 = Instant::now();
        let handle = svc.start(&bus);
        // The start's check and ten interval checks all find `signed_in`.
        tokio::time::sleep_until(t0 + Duration::from_secs(10 * 15 * 60 + 60)).await;
        assert!(fake.calls(CLAUDE_ROW) >= 11, "{}", fake.calls(CLAUDE_ROW));
        assert!(nothing_was_set_or_lifted(&fake));
        // A person's check lifts it, with the record it read.
        must_check(&svc).await;
        assert_eq!(*fake.lift_asked.lock().unwrap(), [(claude, turns.clone())]);
        // E1's own refusal, with no `under`, stays across ten more.
        fake.lift_asked.lock().unwrap().clear();
        let own = e1_hold(HoldReason::Refused);
        hold_in(&fake, claude, own.clone());
        let before = fake.calls(CLAUDE_ROW);
        tokio::time::sleep(Duration::from_secs(10 * 15 * 60 + 60)).await;
        assert!(fake.calls(CLAUDE_ROW) >= before + 10);
        assert!(nothing_was_set_or_lifted(&fake));
        must_check(&svc).await;
        assert_eq!(*fake.lift_asked.lock().unwrap(), [(claude, own)]);
        // A new digest (the pointer changed) is an assignment that changed:
        // the next change check lifts a turn's refusal.
        fake.lift_asked.lock().unwrap().clear();
        hold_in(&fake, claude, turns.clone());
        *fake.digest.lock().unwrap() = "e".repeat(64);
        bus.publish(EventKind::SecretsUpdated {});
        tokio::time::sleep(Duration::from_secs(120)).await;
        assert_eq!(*fake.lift_asked.lock().unwrap(), [(claude, turns)]);
        handle.shutdown().await;
    }

    async fn must_check(svc: &SignInService) {
        svc.check_now(Some(CLAUDE_ROW))
            .await
            .unwrap_or_else(|e| panic!("the check: {e}"));
    }

    #[tokio::test]
    async fn a_check_holds_what_is_assigned_with_the_record_and_the_digest_it_read() {
        use assignment::Origin;
        let claude = AgentProgram::ClaudeCode;
        let (fake, svc, _bus) = service(vec![assigned_row(claude, SignInChoice::OwnFolder, &[])]);
        fake.answer(CLAUDE_ROW, SignInState::SignedOut);
        must_check(&svc).await;
        let under_check = under(Origin::Check, &digest_text());
        let held = (claude, None, HoldReason::SignedOut, under_check.clone());
        assert_eq!(*fake.set_asked.lock().unwrap(), [held]);
        // The digest is the source's, asked for, never worked out here.
        assert!(fake.digest_asked.lock().unwrap().contains(&claude));
        // Another reading replaces it, asked with the record that was read.
        let read = set_by(HoldReason::SignedOut, Origin::Check);
        hold_in(&fake, claude, read.clone());
        fake.answer(CLAUDE_ROW, SignInState::OtherSignIn);
        must_check(&svc).await;
        let asked = fake.set_asked.lock().unwrap().clone();
        let replaced = (claude, Some(read), HoldReason::OtherSignIn, under_check);
        assert_eq!(asked[1..], [replaced]);
        // `signed_in` lifts what a check made, with the record it read.
        let read = set_by(HoldReason::OtherSignIn, Origin::Check);
        hold_in(&fake, claude, read.clone());
        fake.answer(CLAUDE_ROW, SignInState::SignedIn);
        must_check(&svc).await;
        assert_eq!(*fake.lift_asked.lock().unwrap(), [(claude, read)]);
    }

    #[tokio::test]
    async fn an_unassigned_machine_holds_nothing_and_a_check_made_hold_ends_with_the_assignment() {
        use assignment::Origin;
        let claude = AgentProgram::ClaudeCode;
        let (fake, svc, _bus) = service(vec![claude_row()]);
        fake.answer(CLAUDE_ROW, SignInState::SignedOut);
        must_check(&svc).await;
        assert!(nothing_was_set_or_lifted(&fake), "nothing is assigned");
        // A hold a check made earlier ends, whatever this check found.
        let read = set_by(HoldReason::SignedOut, Origin::Check);
        hold_in(&fake, claude, read.clone());
        must_check(&svc).await;
        assert_eq!(*fake.lift_asked.lock().unwrap(), [(claude, read)]);
        assert!(fake.set_asked.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn a_hold_the_store_cannot_keep_leaves_the_checks_result_stored() {
        let claude = AgentProgram::ClaudeCode;
        let (fake, svc, _bus) = service(vec![assigned_row(claude, SignInChoice::OwnFolder, &[])]);
        fake.holds_fail.store(true, Ordering::SeqCst);
        fake.answer(CLAUDE_ROW, SignInState::SignedOut);
        must_check(&svc).await;
        assert_eq!(fake.set_asked.lock().unwrap().len(), 1, "it was tried");
        let row = svc.overview().await.sign_ins.remove(0);
        assert_eq!(row.state, SignInState::SignedOut);
        assert!(row.checked_at.is_some(), "the check was stored");
    }

    /// The three agents rows with `choice` and `variables` assigned.
    fn three_rows(choice: SignInChoice, variables: &[&str]) -> Vec<RowPlan> {
        AgentProgram::ALL
            .iter()
            .map(|program| assigned_row(*program, choice, variables))
            .collect()
    }

    async fn until_asked(fake: &Fake, n: usize, lifts: bool) {
        until(|| async {
            let asked = if lifts {
                fake.lift_asked.lock().unwrap().len()
            } else {
                fake.set_asked.lock().unwrap().len()
            };
            asked >= n
        })
        .await;
    }

    #[tokio::test]
    async fn secrets_updated_holds_and_lifts_gone_for_every_agents_row_checked_or_not() {
        use assignment::Origin;
        // The check of Claude Code never answers: only the event's own
        // reconcile can have held anything.
        let (fake, svc, bus) = gated(three_rows(SignInChoice::Secrets, &[]));
        let handle = svc.start(&bus);
        fake.until_started(CLAUDE_ROW).await;
        bus.publish(EventKind::SecretsUpdated {});
        until_asked(&fake, 3, false).await;
        let asked = fake.set_asked.lock().unwrap().clone();
        let under_check = under(Origin::Check, &digest_text());
        for program in AgentProgram::ALL {
            let held = (program, None, HoldReason::Gone, under_check.clone());
            assert!(asked.contains(&held), "{program:?}: {asked:?}");
        }
        assert_eq!(fake.calls("agents:codex") + fake.calls("agents:agy"), 0);
        // The pointers come back: every `gone` hold is lifted.
        for program in AgentProgram::ALL {
            hold_in(&fake, program, set_by(HoldReason::Gone, Origin::Check));
        }
        fake.set_rows(three_rows(SignInChoice::Secrets, &["SOME_VARIABLE"]));
        bus.publish(EventKind::SecretsUpdated {});
        until_asked(&fake, 3, true).await;
        let lifted: HashSet<AgentProgram> = fake
            .lift_asked
            .lock()
            .unwrap()
            .iter()
            .map(|(program, _)| *program)
            .collect();
        assert_eq!(lifted, AgentProgram::ALL.into_iter().collect());
        // The machine chosen again lifts it too, with no variable left.
        fake.lift_asked.lock().unwrap().clear();
        fake.set_rows(three_rows(SignInChoice::Machine, &[]));
        bus.publish(EventKind::SecretsUpdated {});
        until_asked(&fake, 3, true).await;
        handle.shutdown().await;
    }

    #[tokio::test]
    async fn a_check_made_under_another_assignment_holds_nothing_and_the_next_one_does() {
        let claude = AgentProgram::ClaudeCode;
        let (fake, svc, _bus) = gated(vec![assigned_row(claude, SignInChoice::OwnFolder, &[])]);
        fake.answer(CLAUDE_ROW, SignInState::SignedOut);
        let check = tokio::spawn({
            let svc = svc.clone();
            async move { svc.check_now(Some(CLAUDE_ROW)).await }
        });
        fake.until_started(CLAUDE_ROW).await;
        // What is assigned changes while the check runs: its reading says
        // nothing of the new assignment.
        *fake.digest.lock().unwrap() = "e".repeat(64);
        fake.open_gate();
        tokio::time::timeout(Duration::from_secs(5), check)
            .await
            .unwrap_or_else(|_| panic!("the check did not end after its gate was opened"))
            .unwrap_or_else(|e| panic!("the check task: {e}"))
            .unwrap_or_else(|e| panic!("the check: {e}"));
        assert!(nothing_was_set_or_lifted(&fake));
        // The check that follows is made under the new one, and holds.
        must_check(&svc).await;
        assert_eq!(fake.set_asked.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn a_check_made_under_the_old_assignment_leaves_gone_and_the_next_one_reconciles_it() {
        use assignment::Origin;
        let claude = AgentProgram::ClaudeCode;
        let (fake, svc, _bus) = gated(vec![assigned_row(claude, SignInChoice::OwnFolder, &[])]);
        hold_in(&fake, claude, set_by(HoldReason::Gone, Origin::Check));
        fake.answer(CLAUDE_ROW, SignInState::SignedOut);
        let check = tokio::spawn({
            let svc = svc.clone();
            async move { svc.check_now(Some(CLAUDE_ROW)).await }
        });
        fake.until_started(CLAUDE_ROW).await;
        // The assignment changed while the check ran: its reading is
        // discarded, and says nothing of `gone`.
        *fake.digest.lock().unwrap() = "e".repeat(64);
        fake.open_gate();
        tokio::time::timeout(Duration::from_secs(5), check)
            .await
            .unwrap_or_else(|_| panic!("the check did not end after its gate was opened"))
            .unwrap_or_else(|e| panic!("the check task: {e}"))
            .unwrap_or_else(|e| panic!("the check: {e}"));
        assert!(nothing_was_set_or_lifted(&fake), "gone stands");
        // The check under the new assignment reads signed out: it sets that.
        must_check(&svc).await;
        let asked = fake.set_asked.lock().unwrap().clone();
        let reasons: Vec<HoldReason> = asked.iter().map(|(_, _, reason, _)| *reason).collect();
        assert_eq!(reasons, [HoldReason::SignedOut]);
        assert!(fake.lift_asked.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn a_check_made_under_the_old_assignment_keeps_other_sign_in_and_the_next_one_lifts_it() {
        use assignment::Origin;
        let claude = AgentProgram::ClaudeCode;
        let (fake, svc, _bus) = gated(vec![assigned_row(claude, SignInChoice::OwnFolder, &[])]);
        let turns = set_by(HoldReason::OtherSignIn, Origin::Turn);
        hold_in(&fake, claude, turns.clone());
        // The check cannot tell, and a person asked for it.
        fake.answer(CLAUDE_ROW, SignInState::Unknown);
        let check = tokio::spawn({
            let svc = svc.clone();
            async move { svc.check_now(Some(CLAUDE_ROW)).await }
        });
        fake.until_started(CLAUDE_ROW).await;
        // What is assigned changes while the check runs: its reading is the
        // old assignment's, so it is made the reading of an assignment that
        // changed, which keeps a hold that spoke of the old one.
        *fake.digest.lock().unwrap() = "e".repeat(64);
        fake.open_gate();
        tokio::time::timeout(Duration::from_secs(5), check)
            .await
            .unwrap_or_else(|_| panic!("the check did not end after its gate was opened"))
            .unwrap_or_else(|e| panic!("the check task: {e}"))
            .unwrap_or_else(|e| panic!("the check: {e}"));
        assert!(nothing_was_set_or_lifted(&fake), "the hold stands");
        // The check made under the new assignment reads the same, and lifts.
        must_check(&svc).await;
        assert_eq!(*fake.lift_asked.lock().unwrap(), [(claude, turns)]);
        assert!(fake.set_asked.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn a_check_that_reads_unknown_or_signed_in_lifts_gone_and_the_other_two_set_theirs() {
        use assignment::Origin;
        let claude = AgentProgram::ClaudeCode;
        // A check that timed out, whose program could not be started or that
        // could not tell reads `unknown` (the reading of `claude.rs`).
        for state in [SignInState::Unknown, SignInState::SignedIn] {
            let (fake, svc, _bus) =
                service(vec![assigned_row(claude, SignInChoice::OwnFolder, &[])]);
            hold_in(&fake, claude, set_by(HoldReason::Gone, Origin::Check));
            fake.answer(CLAUDE_ROW, state);
            must_check(&svc).await;
            assert_eq!(fake.lift_asked.lock().unwrap().len(), 1, "{state:?}");
            assert!(fake.set_asked.lock().unwrap().is_empty(), "{state:?}");
        }
        for (state, reason) in [
            (SignInState::SignedOut, HoldReason::SignedOut),
            (SignInState::OtherSignIn, HoldReason::OtherSignIn),
        ] {
            let (fake, svc, _bus) =
                service(vec![assigned_row(claude, SignInChoice::OwnFolder, &[])]);
            hold_in(&fake, claude, set_by(HoldReason::Gone, Origin::Check));
            fake.answer(CLAUDE_ROW, state);
            must_check(&svc).await;
            let asked = fake.set_asked.lock().unwrap().clone();
            let reasons: Vec<HoldReason> = asked.iter().map(|(_, _, reason, _)| *reason).collect();
            assert_eq!(reasons, [reason], "{state:?}");
            assert!(fake.lift_asked.lock().unwrap().is_empty(), "{state:?}");
        }
    }

    #[tokio::test]
    async fn the_service_hands_its_rows_to_held_git() {
        let (fake, svc, _bus) = service(vec![
            claude_row(),
            derived("plugin:p0", SignInState::SignedOut, Some("No login."), None),
        ]);
        let held = AgentEnvSource::held_git(&svc, "git.example.com").await;
        assert_eq!(
            held.signs_in.as_deref(),
            Some("Held"),
            "the answer is passed on"
        );
        let rows = svc.overview().await.sign_ins;
        assert_eq!(rows.len(), 2);
        let asked = fake.held_asked.lock().unwrap().clone();
        assert_eq!(asked.len(), 1);
        assert_eq!(asked[0].0, "git.example.com");
        assert_eq!(asked[0].1, rows, "the rows of the overview, as they are");
    }

    #[test]
    fn assigned_and_gone_now_agree_with_what_the_row_says_of_its_pointer() {
        for choice in [
            SignInChoice::Machine,
            SignInChoice::OwnFolder,
            SignInChoice::Secrets,
        ] {
            for variables in [&[][..], &["SOME_VARIABLE"][..]] {
                let plan = assigned_row(AgentProgram::ClaudeCode, choice, variables);
                let agents = plan.row.agents.as_ref().unwrap();
                let (assigned, gone_now) = assignment_facts(agents);
                let says = plan_says_gone(&plan.row);
                assert_eq!(gone_now, says, "{choice:?} {variables:?}");
                let expected = choice != SignInChoice::Machine || !variables.is_empty();
                assert_eq!(assigned, expected, "{choice:?} {variables:?}");
            }
        }
    }

    #[tokio::test]
    async fn a_gone_hold_stays_over_e1s_limit_and_a_check_that_finds_gone_sets_it() {
        use assignment::Origin;
        let claude = AgentProgram::ClaudeCode;
        let (fake, svc, _bus) = service(vec![assigned_row(claude, SignInChoice::Secrets, &[])]);
        hold_in(&fake, claude, e1_hold(HoldReason::Limit));
        must_check(&svc).await;
        assert!(nothing_was_set_or_lifted(&fake), "E1's limit is not ours");
        hold_in(&fake, claude, set_by(HoldReason::SignedOut, Origin::Check));
        must_check(&svc).await;
        let asked = fake.set_asked.lock().unwrap().clone();
        assert_eq!(asked.len(), 1);
        assert_eq!((asked[0].0, asked[0].2), (claude, HoldReason::Gone));
    }
}
