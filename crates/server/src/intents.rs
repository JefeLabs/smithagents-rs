//! Intent service: create, read, edit, version listing and the polish
//! pipeline (pass 1, steering questions, pass 2, retry, restart recovery).
//!
//! Mutations of one intent are serialized through [`IntentService::reserve`].
//! The choice is a per-intent `tokio::sync::Mutex`: a second mutation waits
//! its turn instead of failing. `update` and `retry_polish` refuse an intent
//! whose stored phase is `Polishing` with [`IntentError::Polishing`]; `answer`
//! is valid only in the questions phase and refuses every other phase with
//! [`IntentError::InvalidState`], naming the phase. The polish job itself
//! holds the reservation only while it applies results, never across harness
//! calls. A review that confirms a dependency also takes a service-wide
//! dependency lock across its cycle check and save. Locks are always taken in
//! one order: the start lock, then a reservation, then the dependency lock.
//!
//! A polish pass runs as a background job whose claim on the intent is the
//! stored `Polishing{pass}` phase. The job always moves the intent on: to its
//! result, or to `Failed{pass, message}` on an error or a (caught) panic, with
//! a drop guard as the backstop when the job ends any other way. Jobs lost
//! with a daemon restart are failed by [`IntentService::recover`]. The calls
//! that write `Polishing{pass}` (`create`, `answer`, `retry_polish`) run on
//! their own task, so a caller that stops waiting cannot separate that write
//! from the start of the pass.
//!
//! Execution: [`IntentService::send`] accepts a `Complete` intent and either
//! starts its agent at once or leaves it `Queued` for the scheduler
//! ([`crate::queue`]), which calls [`IntentService::start`] when its
//! dependencies are `Resolved`, no limit holds it and a slot is free; both
//! decide through one helper, `IntentService::startable`. Deciding to start
//! and starting happen under one service-wide start lock (`send` and every
//! scheduler pass take it), so intent starts never overrun the queue limit
//! by a race (agents the user messages directly may; they never wait).
//! A start re-reads the intent under its reservation, does nothing to an
//! intent already `Sent`, and refuses (recording why in `last_start_error`)
//! while an open agent is attached to the intent, as a start interrupted
//! between creating the agent and saving `Sent` leaves it; so an intent never
//! gets a second agent. `send`, `start`, `resolve` and `set_agent_defaults`
//! run detached like `create`.
//!
//! A start and a polish pass each ask the agent service for the agent's
//! environment, again for each one (`AgentService::agent_env`): a start
//! first, before git runs or anything of it is made, and its agent's first
//! message is given what it resolved; a pass before it runs. While the
//! environment does not resolve a start fails as any other (its sentence in
//! `last_start_error`, Send answering 409 `agent_env_unresolved`) and a
//! pass fails with `polish pass N could not start: ` and the sentence; the
//! log gives only the failure's class, since the sentence names variables
//! of `secrets.toml`. What a pass's program answers is masked before
//! anything reads it, and what is logged of a pass is masked for the log.
//!
//! On a repository with no source control the agent works in the folder
//! itself, so its intents take turns: the queue starts none on a folder
//! that `IntentService::held_folders` names, and Send on such a folder
//! queues the intent.
//!
//! The limits ([`crate::limits`]) are a second reason an intent waits: it
//! starts only when its accepted dependencies are resolved, its plain folder
//! is not held, no hold is on every intent, its repository's disk is not
//! under the floor, and a slot is free; an intent held by its folder or by
//! its repository's disk takes no slot. With every limit off a start asks
//! the limits nothing, so nothing there can fail or hold it; while starts
//! are spaced, the oldest ready intent is the one that may start. A chat
//! message, an agent the owner starts, a polish pass and a turn in flight
//! are never held.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::panic::AssertUnwindSafe;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::http::StatusCode;
use chrono::{DateTime, TimeDelta, Utc};
use futures::FutureExt;
use serde::{Deserialize, Deserializer};
use smithagents_core::agent::{
    is_model_name, AgentProgram, AgentState, Effort, Repo, Role, INVALID_MODEL,
};
use smithagents_core::event::{Event, EventKind};
use smithagents_core::feedback::IdeaPackage;
use smithagents_core::ids::{AgentId, IntentId, ItemId, QuestionId, RepoId};
use smithagents_core::intent::IntentOrigin;
use smithagents_core::intent::{
    slugify, AgentDefaults, Answer, AnswerInput, Content, CreateIntentRequest, Intent,
    IntentFilter, IntentKind, IntentState, IntentVersion, Item, ItemStatus, Patch, Phase,
    ProgramSettings, ReviewAction, Seed, SeedInput, SeedSource, VersionAuthor,
};
use smithagents_core::limits::{Limits, TurnUsage};
use tokio::sync::broadcast::{self, error::RecvError};
use tokio::sync::{Mutex as AsyncMutex, MutexGuard as AsyncMutexGuard, OwnedMutexGuard};
use tokio_util::sync::CancellationToken;

use crate::brief::{self, DepSummary};
use crate::events::EventBus;
use crate::git::{self, GitError};
use crate::harness::{Harness, HarnessError};
use crate::paths::Paths;
use crate::polish::{
    apply_pass1, apply_pass2, pass1_request, pass2_request, seed_from_transcript,
    would_create_cycle, Candidate, DepContext, PolishError, SeedError, MAX_SEED_BYTES,
};
use crate::queue::{self, Kicker};
use crate::secrets::{AgentEnv, Masker, AGENT_ENV_CLASS};
use crate::service::{AgentService, CreateAgentOptions, ServiceError, PROGRAM_UNAVAILABLE_CLASS};
use crate::store::{Store, StoreError, AGENT_DEFAULTS_KEY};
use crate::tasks::{DetachedError, TaskScope};

/// Highest queue limit accepted (0 or none means no limit).
const QUEUE_LIMIT_MAX: u32 = 64;
/// Hex digits of the intent id appended to an intent branch name that is taken.
const BRANCH_SUFFIX_HEX: usize = 6;
/// Why a start fails when the stored base branch is not a usable branch name
/// (the name is not repeated).
const BASE_BRANCH_INVALID: &str = "the branch this intent starts from no longer exists";
/// How long to wait for a turn to end before trying again to close the agent
/// of a failed start (in case the end of the turn was never published).
const CLOSE_RETRY: Duration = Duration::from_secs(30);

const TITLE_MAX: usize = 120;
const ITEM_MAX: usize = 2000;
/// Characters allowed in a current behavior set through `update`: what
/// polish holds the model to as well.
const BEHAVIOR_MAX: usize = crate::polish::MAX_BEHAVIOR_CHARS;
const DEFAULT_TITLE: &str = "Untitled intent";
/// The length limit `slugify` applies; numbered slugs keep to it too.
const SLUG_MAX: usize = 48;
/// Saves tried when concurrent writers keep taking the slug picked for a title.
const SLUG_SAVE_ATTEMPTS: usize = 8;
/// Attempts at recording a polish failure before leaving it to `recover`.
const FAIL_ATTEMPTS: u32 = 3;
const RESTART_MESSAGE: &str = "polish was interrupted by a daemon restart; retry";
/// Why a fixed item cannot be reviewed away.
const FIXED_ITEM: &str = "this item is fixed: it cannot be edited or dropped";

/// Starts a polish pass for an intent in the background. Without one set,
/// the service runs passes itself (see [`IntentService::set_polish_runner`]).
pub trait PolishRunner: Send + Sync {
    fn start(&self, id: IntentId, pass: u8);
}

#[derive(Debug, thiserror::Error)]
pub enum IntentError {
    #[error("intent not found")]
    NotFound,
    #[error("repo not found")]
    RepoNotFound,
    #[error("agent not found")]
    AgentNotFound,
    /// Wrong state, or (`phase` set) a draft in the wrong phase.
    #[error("intent is {}, expected {expected}", state_text(.actual, .phase))]
    InvalidState {
        expected: &'static str,
        actual: IntentState,
        phase: Option<Phase>,
    },
    #[error("intent is being polished")]
    Polishing,
    /// The question was answered or skipped before (HTTP 409).
    #[error("question already answered")]
    AlreadyAnswered,
    #[error("{0}")]
    Invalid(String),
    /// A model of the agent defaults is not a model name (HTTP 400).
    #[error("{INVALID_MODEL}")]
    InvalidModel,
    #[error("dependency would create a cycle")]
    DependencyCycle,
    #[error("dependency is in a different repository")]
    DependencyCrossRepo,
    /// The intent has a feedback origin: the files it was made from are on
    /// a branch of its repository, so it cannot move to another one (HTTP
    /// 409).
    #[error("This intent's evidence is in its repository, so the repository cannot be changed.")]
    EvidenceInRepo,
    /// The intent has a fixed dependency, which must stay in its repository
    /// (HTTP 409).
    #[error(
        "This intent depends on another intent in its repository, so the repository cannot be changed."
    )]
    FixedDependency,
    /// The agent's worktree could not be made from the intent's base branch
    /// (HTTP 409); what git said is not kept.
    #[error("The intent's base branch could not be checked out.")]
    BaseBranchFailed,
    /// The intent names a branch to start from, or files on one, and its
    /// repository has no source control (HTTP 409).
    #[error("This intent needs a repository with source control.")]
    NeedsSourceControl,
    /// The intent's program cannot run on this runtime (HTTP 409); the
    /// message is the program's sentence for a start. Nothing is made.
    #[error("{0}")]
    ProgramUnavailable(String),
    #[error(transparent)]
    Service(ServiceError),
    #[error(transparent)]
    Store(#[from] StoreError),
    /// A detached intent operation panicked or was cancelled.
    #[error("internal error")]
    Panicked,
}

impl From<ServiceError> for IntentError {
    fn from(e: ServiceError) -> Self {
        match e {
            ServiceError::RepoNotFound => IntentError::RepoNotFound,
            ServiceError::AgentNotFound => IntentError::AgentNotFound,
            ServiceError::Store(s) => IntentError::Store(s),
            other => IntentError::Service(other),
        }
    }
}

impl IntentError {
    /// Stable machine code for the API.
    pub fn code(&self) -> &'static str {
        match self {
            IntentError::NotFound => "intent_not_found",
            IntentError::RepoNotFound => "repo_not_found",
            IntentError::AgentNotFound => "agent_not_found",
            IntentError::InvalidState { .. } => "invalid_state",
            IntentError::Polishing => "polishing",
            IntentError::AlreadyAnswered => "already_answered",
            IntentError::Invalid(_) => "invalid",
            IntentError::InvalidModel => "invalid_model",
            IntentError::DependencyCycle => "dependency_cycle",
            IntentError::DependencyCrossRepo => "dependency_cross_repo",
            IntentError::EvidenceInRepo => "evidence_in_repo",
            IntentError::FixedDependency => "fixed_dependency",
            IntentError::BaseBranchFailed => "base_branch_failed",
            IntentError::NeedsSourceControl => "needs_source_control",
            IntentError::ProgramUnavailable(_) => "program_unavailable",
            IntentError::Service(_) => "service_error",
            IntentError::Store(_) => "store_error",
            IntentError::Panicked => "internal",
        }
    }

    /// The error as the daemon's log gives it: its message, but for a
    /// wrapped agent-service error what [`ServiceError::logged`] gives (the
    /// class only of an agent environment that did not resolve, whose
    /// sentence names variables of `secrets.toml`).
    pub(crate) fn logged(&self) -> Cow<'_, str> {
        match self {
            IntentError::Service(inner) => inner.logged(),
            // Its sentence can name a file a flag gave: the class only.
            IntentError::ProgramUnavailable(_) => Cow::Borrowed(PROGRAM_UNAVAILABLE_CLASS),
            IntentError::Panicked => Cow::Borrowed("service task failed"),
            // Every other variant by name, so that a new one is logged only
            // once someone decides how.
            IntentError::NotFound
            | IntentError::RepoNotFound
            | IntentError::AgentNotFound
            | IntentError::InvalidState { .. }
            | IntentError::Polishing
            | IntentError::AlreadyAnswered
            | IntentError::Invalid(_)
            | IntentError::InvalidModel
            | IntentError::DependencyCycle
            | IntentError::DependencyCrossRepo
            | IntentError::EvidenceInRepo
            | IntentError::FixedDependency
            | IntentError::BaseBranchFailed
            | IntentError::NeedsSourceControl
            | IntentError::Store(_) => Cow::Owned(self.to_string()),
        }
    }

    /// The HTTP status and the code this error is answered with, wherever it
    /// is answered: a wrapped agent-service error keeps that error's own.
    pub fn status_and_code(&self) -> (StatusCode, &'static str) {
        use StatusCode as S;
        let status = match self {
            IntentError::Service(inner) => return inner.status_and_code(),
            IntentError::NotFound | IntentError::RepoNotFound | IntentError::AgentNotFound => {
                S::NOT_FOUND
            }
            IntentError::InvalidState { .. }
            | IntentError::Polishing
            | IntentError::AlreadyAnswered
            | IntentError::DependencyCycle
            | IntentError::DependencyCrossRepo
            | IntentError::EvidenceInRepo
            | IntentError::FixedDependency
            | IntentError::BaseBranchFailed
            | IntentError::NeedsSourceControl
            | IntentError::ProgramUnavailable(_) => S::CONFLICT,
            IntentError::Invalid(_) | IntentError::InvalidModel => S::BAD_REQUEST,
            IntentError::Store(_) | IntentError::Panicked => S::INTERNAL_SERVER_ERROR,
        };
        (status, self.code())
    }
}

/// What [`IntentService::create_with`] adds to a new intent beyond the
/// request.
///
/// The fixed items are accepted from the start and stay as they are: polish
/// pass 2 keeps them first ([`crate::polish::apply_pass2`]) and a review
/// cannot edit or drop them.
#[derive(Debug, Clone, Default)]
pub struct CreateExtras {
    /// The branch the intent's agent starts from.
    pub base_branch: Option<String>,
    /// Where the intent came from: where a Submit-made intent's files are,
    /// or the plugin's record it was made from.
    pub origin: Option<IntentOrigin>,
    /// Acceptance criteria, in order (an idea package's).
    pub fixed_criteria: Vec<String>,
    /// An intent of the same repository this one depends on (an
    /// implementation intent's idea intent); the item's text is its title.
    pub fixed_dependency: Option<IntentId>,
}

/// The agent defaults as a request gives them
/// ([`IntentService::put_agent_defaults`]): the record, with the program and
/// each program's model and effort optional. A body without one of them
/// keeps what is stored (an app from before the programs sends the queue
/// limit and the limits alone); a body with one replaces it whole. Neither
/// may be null.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
pub struct AgentDefaultsRequest {
    pub queue_limit: Option<u32>,
    #[serde(default)]
    pub limits: Limits,
    #[serde(default, deserialize_with = "present")]
    pub program: Option<AgentProgram>,
    #[serde(default, deserialize_with = "present")]
    pub programs: Option<ProgramSettings>,
}

impl From<AgentDefaults> for AgentDefaultsRequest {
    /// The whole record: nothing stored is kept.
    fn from(defaults: AgentDefaults) -> Self {
        AgentDefaultsRequest {
            queue_limit: defaults.queue_limit,
            limits: defaults.limits,
            program: Some(defaults.program),
            programs: Some(defaults.programs),
        }
    }
}

/// A member that is in the body, read as its own type (so a null is refused
/// as it is where the member is not optional).
fn present<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    T::deserialize(deserializer).map(Some)
}

/// Exclusive right to mutate one intent; released on drop.
pub struct Reservation {
    _guard: OwnedMutexGuard<()>,
}

struct Inner {
    store: Store,
    bus: EventBus,
    harness: Arc<dyn Harness>,
    agents: AgentService,
    paths: Paths,
    /// `None`: the service's own background runner.
    polish: Mutex<Option<Arc<dyn PolishRunner>>>,
    /// Model for polish runs; `None` leaves the CLI's default.
    polish_model: Mutex<Option<String>>,
    locks: Mutex<HashMap<IntentId, Arc<AsyncMutex<()>>>>,
    /// Wakes the queue scheduler, when connected.
    scheduler: Option<Kicker>,
    tasks: TaskScope,
    /// Held while deciding whether to start intents and starting them (by
    /// `send` and by each scheduler pass). Taken before any reservation.
    starts: AsyncMutex<()>,
    /// Held by a review that confirms a depends-on item, from its cycle
    /// check (which reads other intents' edges) through its save, so two
    /// confirmations cannot each pass the check and close a cycle together.
    /// Taken after the intent's reservation.
    dependencies: AsyncMutex<()>,
    /// Held by a save of the agent defaults from its read of what is stored
    /// through its write, so two saves at once never lose one's settings.
    /// Taken with no other lock held.
    agent_defaults: AsyncMutex<()>,
    /// Runs at the beginning of every start (see [`IntentService::set_start_hook`]).
    #[cfg(feature = "test-util")]
    start_hook: Mutex<Option<StartHook>>,
}

/// Configuration for [`IntentService::new`].
pub struct IntentServiceConfig {
    pub store: Store,
    pub bus: EventBus,
    pub harness: Arc<dyn Harness>,
    pub agents: AgentService,
    pub paths: Paths,
    pub kicker: Option<Kicker>,
    pub tasks: TaskScope,
}

/// A test hook run with the intent's id at the beginning of every start.
#[cfg(feature = "test-util")]
pub type StartHook = Arc<dyn Fn(IntentId) + Send + Sync>;

/// What [`IntentService::startable`] decides.
#[derive(Debug)]
pub(crate) struct Startable {
    /// The queued intents that may start now, oldest first.
    pub now: Vec<IntentId>,
    /// Of the intents that would start now if no limit were set, how many
    /// may not.
    pub waiting: usize,
}

#[derive(Clone)]
pub struct IntentService {
    inner: Arc<Inner>,
}

impl IntentService {
    pub fn new(cfg: IntentServiceConfig) -> Self {
        IntentService {
            inner: Arc::new(Inner {
                store: cfg.store,
                bus: cfg.bus,
                harness: cfg.harness,
                agents: cfg.agents,
                paths: cfg.paths,
                polish: Mutex::new(None),
                polish_model: Mutex::new(None),
                locks: Mutex::new(HashMap::new()),
                scheduler: cfg.kicker,
                tasks: cfg.tasks,
                starts: AsyncMutex::new(()),
                dependencies: AsyncMutex::new(()),
                agent_defaults: AsyncMutex::new(()),
                #[cfg(feature = "test-util")]
                start_hook: Mutex::new(None),
            }),
        }
    }

    async fn detached<T, F>(&self, op: F) -> Result<T, IntentError>
    where
        T: Send + 'static,
        F: Future<Output = Result<T, IntentError>> + Send + 'static,
    {
        self.inner.tasks.run_detached(op).await.map_err(|e| match e {
            DetachedError::Service(e) => e,
            DetachedError::Panicked | DetachedError::Cancelled => IntentError::Panicked,
        })
    }

    /// Test hook: `hook` runs at the beginning of every start, before the
    /// agent is made (tests use it to make a start panic). `None` removes it.
    #[cfg(feature = "test-util")]
    pub fn set_start_hook(&self, hook: Option<StartHook>) {
        *self
            .inner
            .start_hook
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = hook;
    }

    #[cfg(feature = "test-util")]
    fn run_start_hook(&self, id: IntentId) {
        let hook = self
            .inner
            .start_hook
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        if let Some(hook) = hook {
            hook(id);
        }
    }

    fn kick_scheduler(&self) {
        if let Some(kicker) = self.inner.scheduler.as_ref() {
            kicker.kick();
        }
    }

    /// The start lock (see the module docs).
    pub(crate) async fn lock_starts(&self) -> AsyncMutexGuard<'_, ()> {
        self.inner.starts.lock().await
    }

    /// Sets the model polish passes ask the harness for (shared by all
    /// clones of this service).
    pub fn with_polish_model(self, model: Option<String>) -> Self {
        *self
            .inner
            .polish_model
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = model;
        self
    }

    fn polish_model(&self) -> Option<String> {
        self.inner
            .polish_model
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// Replaces the polish runner (builder form of [`Self::set_polish_runner`]).
    pub fn with_polish_runner(self, runner: Arc<dyn PolishRunner>) -> Self {
        self.set_polish_runner(runner);
        self
    }

    /// Hands polish starts to `runner` instead of the service's own
    /// background runner (tests use this to observe or suppress passes).
    pub fn set_polish_runner(&self, runner: Arc<dyn PolishRunner>) {
        *self.inner.polish.lock().unwrap_or_else(|e| e.into_inner()) = Some(runner);
    }

    pub fn store(&self) -> &Store {
        &self.inner.store
    }

    pub fn bus(&self) -> &EventBus {
        &self.inner.bus
    }

    pub fn harness(&self) -> &Arc<dyn Harness> {
        &self.inner.harness
    }

    pub fn agents(&self) -> &AgentService {
        &self.inner.agents
    }

    pub fn paths(&self) -> &Paths {
        &self.inner.paths
    }

    /// Waits for and takes the per-intent mutation lock.
    pub async fn reserve(&self, id: IntentId) -> Reservation {
        let lock = {
            let mut locks = self.inner.locks.lock().unwrap_or_else(|e| e.into_inner());
            // Drop entries nobody holds or waits on, so the map stays small.
            locks.retain(|k, l| *k == id || Arc::strong_count(l) > 1);
            locks.entry(id).or_default().clone()
        };
        Reservation {
            _guard: lock.lock_owned().await,
        }
    }

    /// Starts `pass` for an intent whose stored phase is `Polishing{pass}`.
    fn start_polish(&self, id: IntentId, pass: u8) {
        let runner = self
            .inner
            .polish
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        match runner {
            Some(runner) => runner.start(id, pass),
            None => {
                self.inner.tasks.spawn(self.clone().polish_job(id, pass));
            }
        }
    }

    pub async fn get(&self, id: IntentId) -> Result<Intent, IntentError> {
        self.inner
            .store
            .get_intent(id)
            .await?
            .ok_or(IntentError::NotFound)
    }

    pub async fn list(&self, filter: IntentFilter) -> Result<Vec<Intent>, IntentError> {
        Ok(self.inner.store.list_intents(filter).await?)
    }

    pub async fn list_page(
        &self,
        filter: IntentFilter,
        after: Option<(DateTime<Utc>, IntentId)>,
        limit: u32,
    ) -> Result<Vec<Intent>, IntentError> {
        Ok(self
            .inner
            .store
            .list_intents_page(filter, after, limit)
            .await?)
    }

    pub async fn versions(&self, id: IntentId) -> Result<Vec<IntentVersion>, IntentError> {
        self.get(id).await?;
        Ok(self.inner.store.list_versions(id).await?)
    }

    /// Creates a draft from a chat or text seed and starts polish pass 1.
    pub async fn create(&self, req: CreateIntentRequest) -> Result<Intent, IntentError> {
        self.create_with(req, CreateExtras::default()).await
    }

    /// [`Self::create`], with what the daemon's own callers (Submit) add to
    /// the new intent: its base branch and origin are stored with it, and
    /// its fixed items are in its content from the first version on. A
    /// fixed dependency on an intent that does not exist is `Invalid`; on
    /// one in another repository, `DependencyCrossRepo`.
    pub async fn create_with(
        &self,
        req: CreateIntentRequest,
        extras: CreateExtras,
    ) -> Result<Intent, IntentError> {
        let svc = self.clone();
        self.detached(async move { svc.create_now(req, extras).await })
            .await
    }

    /// Runs [`Self::create_with`] inline when the caller already executes inside
    /// a detached [`TaskScope`] task (avoiding a redundant spawn).
    pub(crate) async fn create_inline(
        &self,
        req: CreateIntentRequest,
        extras: CreateExtras,
    ) -> Result<Intent, IntentError> {
        self.create_now(req, extras).await
    }

    /// Body of [`Self::create_with`], run detached from the caller.
    async fn create_now(
        &self,
        req: CreateIntentRequest,
        extras: CreateExtras,
    ) -> Result<Intent, IntentError> {
        let store = &self.inner.store;
        let (repo_id, seed) = match req.seed {
            SeedInput::Chat {
                agent_id,
                from_seq,
                to_seq,
            } => {
                let agent = store
                    .get_agent(agent_id)
                    .await?
                    .ok_or(IntentError::AgentNotFound)?;
                let messages = load_messages(store, agent_id, from_seq, to_seq).await?;
                let text = seed_from_transcript(&messages, from_seq, to_seq, MAX_SEED_BYTES)
                    .map_err(|e| match e {
                        SeedError::Empty => {
                            IntentError::Invalid("no user or assistant messages in range".into())
                        }
                        SeedError::BadRange => {
                            IntentError::Invalid("from_seq is greater than to_seq".into())
                        }
                    })?;
                let source = SeedSource::Chat {
                    agent_id,
                    session_id: agent.harness_session_id.clone(),
                    from_seq,
                    to_seq,
                };
                (
                    req.repo_id.unwrap_or(agent.repo_id),
                    Seed {
                        source,
                        text,
                        kind: req.kind,
                    },
                )
            }
            SeedInput::Text(text) => {
                let repo_id = req.repo_id.ok_or_else(|| {
                    IntentError::Invalid("a repository is required for a text seed".into())
                })?;
                if text.trim().is_empty() {
                    return Err(IntentError::Invalid("seed text is empty".into()));
                }
                // A chat seed is cut to this size; typed text is refused instead.
                if text.len() > MAX_SEED_BYTES {
                    return Err(IntentError::Invalid(format!(
                        "seed text must be at most {MAX_SEED_BYTES} bytes"
                    )));
                }
                (
                    repo_id,
                    Seed {
                        source: SeedSource::Text,
                        text,
                        kind: req.kind,
                    },
                )
            }
        };
        store
            .get_repo(repo_id)
            .await?
            .ok_or(IntentError::RepoNotFound)?;
        let CreateExtras {
            base_branch,
            origin,
            fixed_criteria,
            fixed_dependency,
        } = extras;
        let depends_on = match fixed_dependency {
            None => vec![],
            Some(target) => {
                let other = store.get_intent(target).await?.ok_or_else(|| {
                    IntentError::Invalid("the intent this one depends on does not exist".into())
                })?;
                if other.repo_id != repo_id {
                    return Err(IntentError::DependencyCrossRepo);
                }
                vec![fixed_item(other.content.title, Some(target))]
            }
        };

        let id = IntentId::new();
        let now = Utc::now();
        let content = Content {
            title: DEFAULT_TITLE.into(),
            kind: seed.kind.unwrap_or(IntentKind::Task),
            current_behavior: String::new(),
            questions: vec![],
            preconditions: vec![],
            criteria: fixed_criteria
                .into_iter()
                .map(|text| fixed_item(text, None))
                .collect(),
            stories: vec![],
            depends_on,
        };
        let intent = Intent {
            id,
            repo_id,
            slug: self.provisional_slug(repo_id, id).await?,
            state: IntentState::Draft,
            phase: Phase::Polishing { pass: 1 },
            seed,
            content: content.clone(),
            agent_id: None,
            created_at: now,
            updated_at: now,
            queued_at: None,
            sent_at: None,
            resolved_at: None,
            last_start_error: None,
            base_branch,
            origin,
            program: None,
        };
        let first = IntentVersion {
            intent_id: id,
            version: 1,
            author: VersionAuthor::Seed,
            content,
            at: now,
        };
        store.insert_intent(&intent, &first).await?;
        self.inner
            .bus
            .publish(EventKind::IntentCreated(intent.clone()));
        self.start_polish(id, 1);
        Ok(intent)
    }

    pub async fn update(&self, id: IntentId, patch: Patch) -> Result<Intent, IntentError> {
        let svc = self.clone();
        self.detached(async move { svc.update_now(id, patch).await })
            .await
    }

    async fn update_now(&self, id: IntentId, patch: Patch) -> Result<Intent, IntentError> {
        let _reservation = self.reserve(id).await;
        let store = &self.inner.store;
        let mut intent = self.get(id).await?;
        match intent.state {
            IntentState::Draft => {
                if matches!(intent.phase, Phase::Polishing { .. }) {
                    return Err(IntentError::Polishing);
                }
            }
            IntentState::Complete => {}
            actual => {
                return Err(IntentError::InvalidState {
                    expected: "draft or complete",
                    actual,
                    phase: None,
                })
            }
        }
        // Validate everything before touching the intent.
        let title = match patch.title {
            Some(t) => {
                let t = t.trim().to_string();
                if t.is_empty() || t.chars().count() > TITLE_MAX {
                    return Err(IntentError::Invalid(format!(
                        "title must be 1 to {TITLE_MAX} characters"
                    )));
                }
                Some(t)
            }
            None => None,
        };
        if patch
            .current_behavior
            .as_ref()
            .is_some_and(|b| b.chars().count() > BEHAVIOR_MAX)
        {
            return Err(IntentError::Invalid(format!(
                "current behavior must be at most {BEHAVIOR_MAX} characters"
            )));
        }
        let new_repo = patch.repo_id.filter(|r| *r != intent.repo_id);
        // A fixed dependency (which a move would clear) is on an intent of
        // this repository; checked first, origin or not.
        if new_repo.is_some() && intent.content.depends_on.iter().any(|d| d.fixed) {
            return Err(IntentError::FixedDependency);
        }
        // Its agent starts from a branch of this repository that holds its
        // files: in another repository that branch is not there, or is not
        // the same.
        if new_repo.is_some() && intent.feedback_origin().is_some() {
            return Err(IntentError::EvidenceInRepo);
        }
        if title.is_none()
            && new_repo.is_none()
            && patch.kind.is_none()
            && patch.current_behavior.is_none()
        {
            return Ok(intent);
        }
        if let Some(repo_id) = new_repo {
            store
                .get_repo(repo_id)
                .await?
                .ok_or(IntentError::RepoNotFound)?;
            // Keep the slug unless the new repository already uses it.
            if store.slug_exists(repo_id, &intent.slug).await? {
                intent.slug = self.free_slug(repo_id, &intent.slug, "").await?;
            }
            intent.repo_id = repo_id;
            // Dependencies must live in the same repository.
            intent.content.depends_on.clear();
        }
        if let Some(t) = title {
            intent.content.title = t;
        }
        if let Some(k) = patch.kind {
            intent.content.kind = k;
            // Pass 1 (and its retry) keeps the seed's kind, so the user's
            // choice must land there too.
            intent.seed.kind = Some(k);
        }
        if let Some(b) = patch.current_behavior {
            intent.content.current_behavior = b;
        }
        recompute_state(&mut intent);
        touch(&mut intent);
        store.save_intent(&intent).await?;
        self.publish_updated(&intent);
        Ok(intent)
    }

    /// Sets the intent's program (`None`: the runtime's default one) while it
    /// is a draft that is not being polished, Complete or Queued; else
    /// `InvalidState`. Publishes the intent and wakes the scheduler (a Queued
    /// intent that waited on a program is tried again). A polish pass is not
    /// the intent's: it runs under the runtime's default program.
    pub async fn set_program(
        &self,
        id: IntentId,
        program: Option<AgentProgram>,
    ) -> Result<Intent, IntentError> {
        let svc = self.clone();
        self.detached(async move { svc.set_program_now(id, program).await })
            .await
    }

    async fn set_program_now(
        &self,
        id: IntentId,
        program: Option<AgentProgram>,
    ) -> Result<Intent, IntentError> {
        let reservation = self.reserve(id).await;
        let mut intent = self.get(id).await?;
        match intent.state {
            IntentState::Draft => {
                if matches!(intent.phase, Phase::Polishing { .. }) {
                    return Err(IntentError::Polishing);
                }
            }
            IntentState::Complete | IntentState::Queued => {}
            actual => {
                return Err(IntentError::InvalidState {
                    expected: "draft, complete or queued",
                    actual,
                    phase: None,
                })
            }
        }
        if intent.program != program {
            intent.program = program;
            touch(&mut intent);
            self.inner.store.save_intent(&intent).await?;
            self.publish_updated(&intent);
        }
        drop(reservation);
        self.kick_scheduler();
        Ok(intent)
    }

    /// Accepts, edits or drops one item. Valid in a draft's review phase and
    /// in a complete intent (a changed decision reopens or keeps it). A
    /// fixed item cannot be edited or dropped (`Invalid`); accepting it
    /// again changes nothing.
    pub async fn review(
        &self,
        id: IntentId,
        item_id: ItemId,
        action: ReviewAction,
    ) -> Result<Intent, IntentError> {
        let svc = self.clone();
        self.detached(async move { svc.review_now(id, item_id, action).await })
            .await
    }

    /// Body of [`Self::review`], run detached from the caller.
    async fn review_now(
        &self,
        id: IntentId,
        item_id: ItemId,
        action: ReviewAction,
    ) -> Result<Intent, IntentError> {
        let _reservation = self.reserve(id).await;
        let mut intent = self.get(id).await?;
        let open = match intent.state {
            IntentState::Draft => intent.phase == Phase::Review,
            IntentState::Complete => true,
            _ => false,
        };
        if !open {
            return Err(wrong_state_or_phase(&intent, "the review phase"));
        }
        let c = &intent.content;
        let fixed = c
            .preconditions
            .iter()
            .chain(&c.criteria)
            .chain(&c.stories)
            .chain(&c.depends_on)
            .any(|i| i.id == item_id && i.fixed);
        if fixed {
            return match action {
                ReviewAction::Accept => Ok(intent),
                ReviewAction::Edit(_) | ReviewAction::Drop => {
                    Err(IntentError::Invalid(FIXED_ITEM.into()))
                }
            };
        }
        let text = match &action {
            ReviewAction::Edit(t) => {
                let t = t.trim();
                if t.is_empty() || t.chars().count() > ITEM_MAX {
                    return Err(IntentError::Invalid(format!(
                        "text must be 1 to {ITEM_MAX} characters"
                    )));
                }
                Some(t.to_string())
            }
            _ => None,
        };
        let is_dep = intent.content.depends_on.iter().any(|d| d.id == item_id);
        // Held until the save below (see `Inner::dependencies`).
        let _confirming = if is_dep && !matches!(action, ReviewAction::Drop) {
            let guard = self.inner.dependencies.lock().await;
            let target = intent
                .content
                .depends_on
                .iter()
                .find(|d| d.id == item_id)
                .and_then(|d| d.intent_ref);
            self.check_dependency(&intent, target).await?;
            Some(guard)
        } else {
            None
        };
        let c = &mut intent.content;
        let item = c
            .preconditions
            .iter_mut()
            .chain(c.criteria.iter_mut())
            .chain(c.stories.iter_mut())
            .chain(c.depends_on.iter_mut())
            .find(|i| i.id == item_id)
            .ok_or_else(|| IntentError::Invalid("unknown item".into()))?;
        match (action, text) {
            (ReviewAction::Accept, _) => item.status = ItemStatus::Accepted,
            (ReviewAction::Drop, _) => item.status = ItemStatus::Dropped,
            (ReviewAction::Edit(_), t) => {
                item.text = t.unwrap_or_default();
                item.edited = true;
                item.status = ItemStatus::Accepted;
            }
        }
        recompute_state(&mut intent);
        touch(&mut intent);
        self.inner.store.save_intent(&intent).await?;
        self.publish_updated(&intent);
        Ok(intent)
    }

    /// A dependency about to be confirmed: the target must still exist, be in
    /// the intent's repository, and not close a cycle with the confirmed edges.
    async fn check_dependency(
        &self,
        intent: &Intent,
        target: Option<IntentId>,
    ) -> Result<(), IntentError> {
        let target =
            target.ok_or_else(|| IntentError::Invalid("dependency has no target".into()))?;
        let other = self
            .inner
            .store
            .get_intent(target)
            .await?
            .ok_or_else(|| IntentError::Invalid("the dependency no longer exists".into()))?;
        if other.repo_id != intent.repo_id {
            return Err(IntentError::DependencyCrossRepo);
        }
        let same_repo = self
            .inner
            .store
            .list_intents(IntentFilter {
                state: None,
                repo_id: Some(intent.repo_id),
            })
            .await?;
        let edges: HashMap<IntentId, Vec<IntentId>> = same_repo
            .into_iter()
            .filter(|o| o.id != intent.id)
            .filter_map(|o| {
                let confirmed: Vec<IntentId> = o
                    .content
                    .depends_on
                    .iter()
                    .filter(|d| d.status == ItemStatus::Accepted)
                    .filter_map(|d| d.intent_ref)
                    .collect();
                (!confirmed.is_empty()).then_some((o.id, confirmed))
            })
            .collect();
        if would_create_cycle(&edges, intent.id, target) {
            return Err(IntentError::DependencyCycle);
        }
        Ok(())
    }

    /// Records the answer to one steering question; only in the questions
    /// phase. The answer that closes the last open question also moves the
    /// intent to `Polishing{pass: 2}` in the same store write, under the
    /// reservation, so exactly one caller starts pass 2.
    pub async fn answer(
        &self,
        id: IntentId,
        question_id: QuestionId,
        answer: AnswerInput,
    ) -> Result<Intent, IntentError> {
        let svc = self.clone();
        self.detached(async move { svc.answer_now(id, question_id, answer).await })
            .await
    }

    /// Body of [`Self::answer`], run detached from the caller.
    async fn answer_now(
        &self,
        id: IntentId,
        question_id: QuestionId,
        answer: AnswerInput,
    ) -> Result<Intent, IntentError> {
        let reservation = self.reserve(id).await;
        let mut intent = self.get(id).await?;
        if intent.phase != Phase::Questions || intent.state != IntentState::Draft {
            return Err(wrong_state_or_phase(&intent, "the questions phase"));
        }
        let question = intent
            .content
            .questions
            .iter_mut()
            .find(|q| q.id == question_id)
            .ok_or_else(|| IntentError::Invalid("unknown question".into()))?;
        if question.answer != Answer::Unanswered {
            return Err(IntentError::AlreadyAnswered);
        }
        question.answer = match answer {
            AnswerInput::Skip => Answer::Skipped,
            AnswerInput::Option(option_id) => {
                if !question.options.iter().any(|o| o.id == option_id) {
                    return Err(IntentError::Invalid("unknown option".into()));
                }
                Answer::Option { option_id }
            }
        };
        let start_pass2 = intent.content.questions_open() == 0;
        if start_pass2 {
            intent.phase = Phase::Polishing { pass: 2 };
        }
        touch(&mut intent);
        self.inner.store.save_intent(&intent).await?;
        self.publish_updated(&intent);
        drop(reservation);
        if start_pass2 {
            self.start_polish(id, 2);
        }
        Ok(intent)
    }

    /// Re-runs the pass recorded in `Phase::Failed`.
    pub async fn retry_polish(&self, id: IntentId) -> Result<Intent, IntentError> {
        let svc = self.clone();
        self.detached(async move { svc.retry_polish_now(id).await })
            .await
    }

    /// Body of [`Self::retry_polish`], run detached from the caller.
    async fn retry_polish_now(&self, id: IntentId) -> Result<Intent, IntentError> {
        let reservation = self.reserve(id).await;
        let mut intent = self.get(id).await?;
        let pass = match (intent.state, &intent.phase) {
            (IntentState::Draft, Phase::Failed { pass: 2, .. }) => 2,
            (IntentState::Draft, Phase::Failed { .. }) => 1,
            (IntentState::Draft, Phase::Polishing { .. }) => return Err(IntentError::Polishing),
            _ => return Err(wrong_state_or_phase(&intent, "a failed polish")),
        };
        intent.phase = Phase::Polishing { pass };
        touch(&mut intent);
        self.inner.store.save_intent(&intent).await?;
        self.publish_updated(&intent);
        drop(reservation);
        self.start_polish(id, pass);
        Ok(intent)
    }

    /// For daemon start, before anything else runs: every intent still in
    /// `Polishing` lost its job with the previous daemon and becomes
    /// `Failed`, ready for a retry. Returns how many were changed.
    pub async fn recover(&self) -> Result<u64, IntentError> {
        let mut changed = 0;
        for (id, pass) in self.inner.store.polishing_intent_ids().await? {
            if self
                .record_failure(id, pass, RESTART_MESSAGE.into())
                .await?
            {
                changed += 1;
            }
        }
        Ok(changed)
    }

    // ------------------------------------------------------------- execution

    /// Sends a `Complete` intent to a new agent, writing its `Send` version.
    /// It starts now when every accepted dependency is `Resolved`, the queue
    /// has a slot for it (older ready intents go first), its folder is not
    /// held and no limit holds it; otherwise it becomes `Queued` for the
    /// scheduler. So it does when another agent's turn takes its plain folder
    /// before the new agent's first message: `folder_busy` is answered only
    /// to a chat message. A failed immediate start returns the error and
    /// leaves the intent `Complete` with `last_start_error` set. A gate that
    /// cannot read the store returns the store's error and leaves the intent
    /// `Complete`, with no start error.
    pub async fn send(&self, id: IntentId) -> Result<Intent, IntentError> {
        let svc = self.clone();
        self.detached(async move { svc.send_now(id).await }).await
    }

    /// Body of [`Self::send`], run detached from the caller.
    async fn send_now(&self, id: IntentId) -> Result<Intent, IntentError> {
        let starts = self.lock_starts().await;
        let reservation = self.reserve(id).await;
        let mut intent = self.get(id).await?;
        if intent.state != IntentState::Complete {
            return Err(wrong_state_or_phase(&intent, "complete"));
        }
        let store = &self.inner.store;
        let now = Utc::now();
        // Decide as the scheduler would, with this intent queued last.
        let mut candidate = intent.clone();
        candidate.state = IntentState::Queued;
        candidate.queued_at = Some(now);
        let mut queued = store.queued_intents().await?;
        queued.push(candidate);
        let resolved = queue::resolved_ids(store).await?;
        if self.startable(&queued, &resolved).await?.now.contains(&id) {
            return self
                .start_reserved(intent)
                .await
                .map_err(|failure| failure.error);
        }
        self.save_queued(&mut intent, now).await?;
        drop(reservation);
        drop(starts);
        self.kick_scheduler();
        Ok(intent)
    }

    /// Saves a `Complete` intent as `Queued` at `queued_at`, with its `Send`
    /// version and no start error, as Send leaves an intent that cannot start
    /// now, and publishes it.
    async fn save_queued(
        &self,
        intent: &mut Intent,
        queued_at: DateTime<Utc>,
    ) -> Result<(), IntentError> {
        intent.state = IntentState::Queued;
        intent.queued_at = Some(queued_at);
        intent.last_start_error = None;
        touch(intent);
        self.inner
            .store
            .save_intent_with_version(intent, &snapshot(intent, VersionAuthor::Send))
            .await?;
        self.publish_updated(intent);
        Ok(())
    }

    /// Which of `queued` may start now, as both the scheduler and Send decide
    /// it: `next_startable` with the held folders (no limits); with every
    /// limit off (or no monitor) that is all, and `waiting` is 0: the gate is
    /// not asked, so nothing in the limits can fail or hold a start. Else,
    /// when the gate has no hold on every intent, `next_startable` with the
    /// held folders and the gate's repositories, of which only the first
    /// while starts are spaced (so Send and the scheduler start the same,
    /// oldest intent); with a hold on every intent, none. `waiting` counts
    /// the ids of the first list that are not in the second. A gate that
    /// cannot read the store is the store's error, and nothing starts.
    pub(crate) async fn startable(
        &self,
        queued: &[Intent],
        resolved: &HashSet<IntentId>,
    ) -> Result<Startable, IntentError> {
        let running = queue::running_count(&self.inner.agents);
        let AgentDefaults {
            queue_limit: limit,
            limits,
            ..
        } = self.agent_defaults().await?;
        let mut held = self.held_folders().await?;
        let free = queue::next_startable(queued, resolved, running, limit, &held);
        let Some(monitor) = self.inner.agents.limits().filter(|_| !limits.is_off()) else {
            return Ok(Startable {
                now: free,
                waiting: 0,
            });
        };
        let gate = monitor.gate().await?;
        let mut now = if gate.all.is_empty() {
            // A repository whose disk is under the floor waits as a held
            // folder does: its intents take no slot.
            held.extend(gate.repos);
            queue::next_startable(queued, resolved, running, limit, &held)
        } else {
            Vec::new()
        };
        if limits.spaces_starts() {
            // One start, then a minute: the oldest ready intent is the one,
            // whoever asks, and the others count as waiting.
            now.truncate(1);
        }
        let waiting = free.iter().filter(|id| !now.contains(id)).count();
        Ok(Startable { now, waiting })
    }

    /// Plain repositories the queue may not start an intent on now. Their
    /// agents work in the folder itself, so one intent has it at a time: a
    /// plain repository is held while a turn is in flight in it, or while
    /// one of its intents is `Sent` and that intent's agent is not closed.
    /// Resolving the intent or closing its agent frees the folder.
    pub(crate) async fn held_folders(&self) -> Result<HashSet<RepoId>, IntentError> {
        let store = &self.inner.store;
        let plain = store.plain_repo_ids().await?;
        if plain.is_empty() {
            return Ok(HashSet::new());
        }
        let mut held: HashSet<RepoId> = plain
            .iter()
            .copied()
            .filter(|&repo| self.inner.agents.folder_busy(repo))
            .collect();
        held.extend(store.held_plain_repo_ids().await?);
        Ok(held)
    }

    /// Starts the intent's agent now, from `Complete` (writing the `Send`
    /// version, as `send` does) or `Queued`. An intent already `Sent` is
    /// returned unchanged, so repeated or concurrent starts make one agent.
    /// Dependencies, the queue limit, held folders and the limits are not
    /// checked here: the scheduler and [`Self::send`] decide when to start.
    /// An intent whose plain folder another agent's turn takes before its
    /// agent's first message is returned `Queued` (a `Complete` one queued
    /// as `send` queues it), with no start error.
    pub async fn start(&self, id: IntentId) -> Result<Intent, IntentError> {
        let svc = self.clone();
        self.inner
            .tasks
            .run_detached(async move { svc.try_start(id).await })
            .await
            .map_err(|e| match e {
                DetachedError::Service(failure) => failure.error,
                DetachedError::Panicked | DetachedError::Cancelled => IntentError::Panicked,
            })
    }

    /// Runs [`Self::start`] inline (for the queue's scheduler, which already
    /// runs in its own task and catches panics per pass).
    pub(crate) async fn try_start(&self, id: IntentId) -> Result<Intent, StartFailure> {
        let _reservation = self.reserve(id).await;
        let intent = self.get(id).await?;
        match intent.state {
            IntentState::Sent => Ok(intent),
            IntentState::Complete | IntentState::Queued => self.start_reserved(intent).await,
            _ => Err(wrong_state_or_phase(&intent, "complete or queued").into()),
        }
    }

    /// The start itself; the caller holds the intent's reservation and has
    /// checked that it is `Complete` or `Queued`. In order: the agent's
    /// environment, the agent (its branch and worktree), its first message
    /// (the brief), the limits monitor told of the start (spacing counts
    /// from it), then the intent saved as `Sent`. On a failure the intent
    /// keeps its state, with the error in `last_start_error`; an agent
    /// already made is closed. A failure recorded so is logged here
    /// ([`IntentError::logged`]), at warn, or at debug when it is the error
    /// the intent has recorded already: a queued start that fails is tried
    /// again at every pass, and while another intent waits for a limit that
    /// is every sample.
    ///
    /// A first message refused with `FolderBusy` is no failed start: another
    /// agent's turn took the plain folder after the decision to start, so the
    /// folder is held. The agent is closed, and the intent waits `Queued`
    /// with no start error for the scheduler, which that turn's end wakes.
    ///
    /// An open agent already attached to the intent (left by a start that
    /// stopped between creating it and saving `Sent`, or by a failed start
    /// whose agent could not be closed) blocks the start until it is closed,
    /// so an intent never has two agents. Closing it wakes the scheduler.
    async fn start_reserved(&self, mut intent: Intent) -> Result<Intent, StartFailure> {
        #[cfg(feature = "test-util")]
        self.run_start_hook(intent.id);
        let open = self.inner.store.list_agents(false).await?;
        if let Some(attached) = open.iter().find(|a| a.intent_id == Some(intent.id)) {
            let message = format!(
                "agent {} is already attached to this intent; close it to start again",
                attached.name
            );
            if repeats_start_error(&intent, &message) {
                tracing::debug!(intent_id = %intent.id, agent_id = %attached.id, "not starting the intent: {message}");
            } else {
                tracing::warn!(intent_id = %intent.id, agent_id = %attached.id, "not starting the intent: {message}");
            }
            self.record_start_error(&mut intent, message.clone()).await;
            return Err(StartFailure::recorded(IntentError::Invalid(message)));
        }
        let agent_id = match self.launch_agent(&intent).await {
            Ok(id) => id,
            Err(IntentError::Service(ServiceError::FolderBusy)) => {
                tracing::debug!(intent_id = %intent.id, "another agent's turn took the folder; the intent waits");
                if intent.state == IntentState::Complete {
                    self.save_queued(&mut intent, Utc::now()).await?;
                    self.kick_scheduler();
                }
                return Ok(intent);
            }
            Err(e) => {
                let message = agent_start_error(&e);
                let logged = e.logged();
                if repeats_start_error(&intent, &message) {
                    tracing::debug!(intent_id = %intent.id, "could not start the intent's agent: {logged}");
                } else {
                    tracing::warn!(intent_id = %intent.id, "could not start the intent's agent: {logged}");
                }
                self.record_start_error(&mut intent, message).await;
                return Err(StartFailure::recorded(e));
            }
        };
        if let Some(limits) = self.inner.agents.limits() {
            limits.note_start().await;
        }
        let mut sent = intent.clone();
        sent.state = IntentState::Sent;
        sent.agent_id = Some(agent_id);
        sent.sent_at = Some(Utc::now());
        sent.last_start_error = None;
        touch(&mut sent);
        let store = &self.inner.store;
        let saved = if intent.state == IntentState::Complete {
            // Sent straight from `Complete`: the Send version goes in with it.
            store
                .save_intent_with_version(&sent, &snapshot(&sent, VersionAuthor::Send))
                .await
                .map(|_version| ())
        } else {
            store.save_intent(&sent).await
        };
        if let Err(e) = saved {
            tracing::error!(intent_id = %intent.id, agent_id = %agent_id, "started an agent but could not save its intent: {e}");
            self.discard_agent(agent_id).await;
            self.record_start_error(
                &mut intent,
                format!("could not save the intent after starting its agent: {e}"),
            )
            .await;
            return Err(StartFailure::recorded(e.into()));
        }
        self.publish_updated(&sent);
        Ok(sent)
    }

    /// Creates the intent's agent and sends it the brief. On a repository
    /// with source control the agent works on `intent/<slug>` (or, if that
    /// branch or its worktree folder is taken, `intent/<slug>-<6 hex of the
    /// id>`) from the intent's base branch (else the repository's default
    /// branch). On a plain repository it works in the folder itself, on no
    /// branch, and no git runs; an intent there that names a base branch or
    /// has a feedback origin is `NeedsSourceControl`, before anything is made.
    /// An agent whose first message is refused is closed again.
    ///
    /// The agent's environment is resolved once, after the plain-folder
    /// check (which runs no git and makes nothing, so a lasting setup error
    /// is not hidden behind the environment's) and before git runs or
    /// anything is made: while it does not resolve the start fails with
    /// `AgentEnvUnresolved`, and the environment resolved is the one the
    /// first message's turn is given.
    async fn launch_agent(&self, intent: &Intent) -> Result<AgentId, IntentError> {
        let repo = self
            .inner
            .store
            .get_repo(intent.repo_id)
            .await?
            .ok_or(IntentError::RepoNotFound)?;
        let in_place = repo.is_plain();
        if in_place && (intent.base_branch.is_some() || intent.feedback_origin().is_some()) {
            return Err(IntentError::NeedsSourceControl);
        }
        // The intent's program, else the runtime's default one. Asked before
        // the environment resolves and before git runs, so a program that
        // cannot run makes nothing. With no program status connected nothing
        // is refused.
        let program = match intent.program {
            Some(program) => program,
            None => self.inner.store.agent_defaults().await?.program,
        };
        if let Some(programs) = self.inner.agents.programs() {
            if let Err(unusable) = programs.runnable(program).await {
                return Err(IntentError::ProgramUnavailable(unusable.for_start()));
            }
        }
        let env = self.inner.agents.agent_env(program).await?;
        let base = if in_place {
            None
        } else {
            self.checked_base_branch(intent, &repo).await?
        };
        let brief = brief::compose(intent, &self.dep_summaries(intent).await?, in_place);
        let agents = &self.inner.agents;
        let options = |branch: Option<String>| CreateAgentOptions {
            branch,
            intent_id: Some(intent.id),
            system_prompt_append: Some(brief.system_append.clone()),
            base: base.clone(),
            program,
        };
        let created = if in_place {
            agents.create_agent_with(repo.id, options(None)).await
        } else {
            let branch = git::branch_name_for_intent(&intent.slug);
            match agents
                .create_agent_with(repo.id, options(Some(branch.clone())))
                .await
            {
                Err(ServiceError::Git(GitError::BranchExists(_) | GitError::WorktreeExists(_))) => {
                    let hex = intent.id.0.simple().to_string();
                    let suffixed = format!("{branch}-{}", &hex[..BRANCH_SUFFIX_HEX]);
                    agents
                        .create_agent_with(repo.id, options(Some(suffixed)))
                        .await
                }
                other => other,
            }
        };
        let agent = match created {
            Ok(agent) => agent,
            // What git said of a branch the user's repository holds is never
            // kept: the start error is a fixed sentence, the log a code.
            Err(ServiceError::Git(_)) if base.is_some() => {
                let e = IntentError::BaseBranchFailed;
                if repeats_start_error(intent, &agent_start_error(&e)) {
                    tracing::debug!(intent_id = %intent.id, code = e.code(), "the agent's worktree could not be made");
                } else {
                    tracing::warn!(intent_id = %intent.id, code = e.code(), "the agent's worktree could not be made");
                }
                return Err(e);
            }
            Err(e) => return Err(e.into()),
        };
        if let Err(e) = agents
            .send_message_with(agent.id, brief.first_message, env)
            .await
        {
            self.discard_agent(agent.id).await;
            return Err(e.into());
        }
        Ok(agent.id)
    }

    /// The intent's base branch, once it is known to be a valid branch name
    /// that exists locally; `None` when the intent has none. Checked before
    /// anything is made, and never replaced by the default branch: a name
    /// that is not valid, or a branch that is gone, is `Invalid` with a fixed
    /// sentence. Nothing is fetched, and nothing git prints is kept.
    async fn checked_base_branch(
        &self,
        intent: &Intent,
        repo: &Repo,
    ) -> Result<Option<String>, IntentError> {
        let Some(name) = &intent.base_branch else {
            return Ok(None);
        };
        let git_error = |e: GitError| IntentError::from(ServiceError::Git(e));
        if !git::is_valid_branch_name(&repo.path, name)
            .await
            .map_err(git_error)?
        {
            return Err(IntentError::Invalid(BASE_BRANCH_INVALID.into()));
        }
        if !git::branch_exists(&repo.path, name)
            .await
            .map_err(git_error)?
        {
            return Err(IntentError::Invalid(format!(
                "the base branch {name} no longer exists, so the intent cannot start from it"
            )));
        }
        Ok(Some(name.clone()))
    }

    /// Title, slug and current behavior of each accepted dependency's target.
    async fn dep_summaries(&self, intent: &Intent) -> Result<Vec<DepSummary>, StoreError> {
        let mut deps = Vec::new();
        let targets = intent
            .content
            .depends_on
            .iter()
            .filter(|d| d.status == ItemStatus::Accepted)
            .filter_map(|d| d.intent_ref);
        for target in targets {
            if let Some(t) = self.inner.store.get_intent(target).await? {
                deps.push(DepSummary {
                    from_record: t.record_origin().is_some(),
                    slug: t.slug,
                    title: t.content.title,
                    current_behavior: t.content.current_behavior,
                });
            }
        }
        Ok(deps)
    }

    /// Closes the agent of a failed start (its worktree is kept, as for any
    /// closed agent). An agent whose turn already runs cannot be closed
    /// yet; it is closed in the background as soon as that turn ends.
    async fn discard_agent(&self, id: AgentId) {
        // Subscribed before the close, so the end of the turn cannot be missed.
        let live = self.inner.bus.subscribe(None).map(|s| s.live);
        match self.inner.agents.close_agent(id).await {
            Ok(()) => {}
            Err(ServiceError::TurnInProgress) => match live {
                Ok(live) => {
                    tracing::warn!(agent_id = %id, "the agent of a failed start is busy; closing it when its turn ends");
                    let cancel = self.inner.tasks.child_token();
                    self.inner.tasks.spawn(close_after_turn(
                        self.inner.agents.clone(),
                        id,
                        live,
                        cancel,
                    ));
                }
                Err(e) => {
                    tracing::error!(agent_id = %id, "could not close the agent of a failed start: {e}");
                }
            },
            Err(e) => {
                let logged = e.logged();
                tracing::error!(agent_id = %id, "could not close the agent of a failed start: {logged}");
            }
        }
    }

    /// Saves `message` as the intent's `last_start_error`, leaving its state.
    /// The same error again (a queued start retried on every pass) is not
    /// written or published again.
    async fn record_start_error(&self, intent: &mut Intent, message: String) {
        if repeats_start_error(intent, &message) {
            return;
        }
        intent.last_start_error = Some(message);
        touch(intent);
        match self.inner.store.save_intent(intent).await {
            Ok(()) => self.publish_updated(intent),
            Err(e) => {
                tracing::error!(intent_id = %intent.id, "could not record a start failure: {e}");
            }
        }
    }

    /// Changes what an idea intent's origin records about its package
    /// (what "Open pull request" and "Create implementation intent" made)
    /// under the intent's reservation, then saves and publishes the intent;
    /// nothing else of it changes. `Invalid` for an intent that is not an
    /// idea package.
    pub async fn update_idea(
        &self,
        id: IntentId,
        change: impl FnOnce(&mut IdeaPackage),
    ) -> Result<Intent, IntentError> {
        let _reservation = self.reserve(id).await;
        let mut intent = self.get(id).await?;
        let idea = intent
            .feedback_origin_mut()
            .and_then(|origin| origin.idea.as_mut())
            .ok_or_else(|| IntentError::Invalid("this intent is not an idea package".into()))?;
        change(idea);
        touch(&mut intent);
        self.inner.store.save_intent(&intent).await?;
        self.publish_updated(&intent);
        Ok(intent)
    }

    /// Marks a `Sent` intent `Resolved` (whatever its agent is doing), which
    /// may let intents depending on it start.
    pub async fn resolve(&self, id: IntentId) -> Result<Intent, IntentError> {
        let svc = self.clone();
        self.detached(async move { svc.resolve_now(id).await })
            .await
    }

    /// Body of [`Self::resolve`], run detached from the caller.
    async fn resolve_now(&self, id: IntentId) -> Result<Intent, IntentError> {
        let reservation = self.reserve(id).await;
        let mut intent = self.get(id).await?;
        if intent.state != IntentState::Sent {
            return Err(wrong_state_or_phase(&intent, "sent"));
        }
        intent.state = IntentState::Resolved;
        intent.resolved_at = Some(Utc::now());
        touch(&mut intent);
        self.inner.store.save_intent(&intent).await?;
        self.publish_updated(&intent);
        drop(reservation);
        self.kick_scheduler();
        Ok(intent)
    }

    /// The stored agent defaults (see [`Store::agent_defaults`]), with a
    /// stored model that is not a model name reported as absent: the app's
    /// whole-record save sends it back, which then writes it away instead of
    /// being refused with 400 `invalid_model`. A run still reads the stored
    /// value itself (and logs it once).
    pub async fn agent_defaults(&self) -> Result<AgentDefaults, IntentError> {
        let mut defaults = self.inner.store.agent_defaults().await?;
        let settings = &mut defaults.programs;
        for model in [
            &mut settings.claude_code.model,
            &mut settings.agy.model,
            &mut settings.codex.model,
        ] {
            if model.as_deref().is_some_and(|m| !is_model_name(m)) {
                *model = None;
            }
        }
        Ok(defaults)
    }

    /// Stores the agent defaults, has the limits monitor publish its status
    /// at once, and wakes the scheduler (a limit turned off starts the
    /// intents it held without waiting for a sample). A queue limit or a
    /// limit of 0 is stored as none (off); a queue limit above
    /// [`QUEUE_LIMIT_MAX`], or a limit outside its range, is `Invalid`, a
    /// program's model that is not a model name is `InvalidModel`, and
    /// nothing is stored. The record is replaced whole. Returns what was
    /// stored.
    pub async fn set_agent_defaults(
        &self,
        defaults: AgentDefaults,
    ) -> Result<AgentDefaults, IntentError> {
        self.put_agent_defaults(defaults.into()).await
    }

    /// [`set_agent_defaults`](Self::set_agent_defaults) for a request's
    /// record: the queue limit and the limits are replaced whole (a body
    /// without `limits` turns every limit off), and the program and the
    /// programs' models and efforts each only when the request has them,
    /// else what is stored stays. Its read of what is stored and its write
    /// are one step: two saves at once never lose one's settings.
    pub async fn put_agent_defaults(
        &self,
        request: AgentDefaultsRequest,
    ) -> Result<AgentDefaults, IntentError> {
        let svc = self.clone();
        self.detached(async move {
            let queue_limit = request.queue_limit.filter(|&n| n > 0);
            if queue_limit.is_some_and(|n| n > QUEUE_LIMIT_MAX) {
                return Err(IntentError::Invalid(format!(
                    "queue limit must be 0 to {QUEUE_LIMIT_MAX} (0 or none means no limit)"
                )));
            }
            let limits = request.limits.validated().map_err(IntentError::Invalid)?;
            // A model given is a model name, in every program, whichever
            // one runs; one that stays as stored was checked when it came.
            if let Some(given) = &request.programs {
                let named = |p: AgentProgram| given.of(p).model.as_deref();
                if AgentProgram::ALL
                    .into_iter()
                    .filter_map(named)
                    .any(|model| !is_model_name(model))
                {
                    return Err(IntentError::InvalidModel);
                }
            }
            // The read of what is stored and the write are one step: a save
            // that leaves a member out never writes back what another save
            // replaced meanwhile.
            let saving = svc.inner.agent_defaults.lock().await;
            // The program and each program's model and effort: as given,
            // and what is stored for the one a request leaves out.
            let (program, programs) = match (request.program, request.programs) {
                (Some(program), Some(programs)) => (program, programs),
                (program, programs) => {
                    let stored = svc.inner.store.agent_defaults().await?;
                    (
                        program.unwrap_or(stored.program),
                        programs.unwrap_or(stored.programs),
                    )
                }
            };
            let defaults = AgentDefaults {
                queue_limit,
                limits,
                program,
                programs,
            };
            svc.inner
                .store
                .set_setting(AGENT_DEFAULTS_KEY, &defaults)
                .await?;
            drop(saving);
            if let Some(limits) = svc.inner.agents.limits() {
                limits.refresh().await;
            }
            svc.kick_scheduler();
            Ok(defaults)
        })
        .await
    }

    fn publish_updated(&self, intent: &Intent) {
        self.inner
            .bus
            .publish(EventKind::IntentUpdated(intent.clone()));
    }

    // ------------------------------------------------------------ polish job

    /// Runs one pass to its end: its result, or `Failed` on an error or a
    /// panic. The guard covers every other way out (task cancelled, a panic
    /// while recording the failure).
    ///
    /// A failure is logged as [`PassFailure::logged`] gives it, masked for
    /// the log by the pass's own masker once its environment is resolved
    /// (what the harness or the model wrote can hold a value, and an error
    /// that quotes the masked answer a variable's mark). A panic is logged
    /// as a fixed text: its message can hold anything the pass held.
    async fn polish_job(self, id: IntentId, pass: u8) {
        let guard = PolishGuard {
            svc: Some(self.clone()),
            id,
            pass,
        };
        let mut masker = None;
        // The pass's program, set once the pass has read the agent defaults;
        // a failure before that names the default program.
        let mut program = AgentProgram::default();
        let failed = tokio::select! {
            () = self.inner.tasks.cancelled() => {
                tracing::info!(intent_id = %id, pass, "polish pass cancelled for shutdown");
                Some(stopped_message(pass))
            }
            outcome = AssertUnwindSafe(self.run_pass(id, pass, &mut masker, &mut program))
                .catch_unwind() =>
            {
                match outcome {
                    Ok(Ok(())) => None,
                    Ok(Err(e)) => {
                        let logged = match &masker {
                            Some(masker) => masker.mask_for_log(&e.logged()),
                            None => e.logged().into_owned(),
                        };
                        tracing::warn!(intent_id = %id, pass, "polish pass failed: {logged}");
                        Some(e.user_message(pass, program))
                    }
                    Err(_panic) => {
                        tracing::error!(intent_id = %id, pass, "polish pass panicked");
                        Some(stopped_message(pass))
                    }
                }
            }
        };
        if let Some(message) = failed {
            self.fail_polish(id, pass, message).await;
        }
        guard.disarm();
    }

    /// Runs `pass`, leaving in `masker` the masker of its environment once
    /// that is resolved, and in `program` the program it runs under once
    /// the agent defaults are read.
    async fn run_pass(
        &self,
        id: IntentId,
        pass: u8,
        masker: &mut Option<Masker>,
        program: &mut AgentProgram,
    ) -> Result<(), PassFailure> {
        if pass == 2 {
            self.run_pass2(id, masker, program).await
        } else {
            self.run_pass1(id, masker, program).await
        }
    }

    /// The program a pass runs under, with its model and effort, read from
    /// the agent defaults as the pass starts (so a change reaches the next
    /// pass). `SMITHAGENTS_POLISH_MODEL` wins for Claude Code only. A model
    /// that is not a model name is no model, logged by its kind alone.
    async fn pass_program(
        &self,
    ) -> Result<(AgentProgram, Option<String>, Option<Effort>), PassFailure> {
        let defaults = self.inner.store.agent_defaults().await?;
        let program = defaults.program;
        let settings = defaults.programs.of(program);
        let model = match program {
            AgentProgram::ClaudeCode => self.polish_model().or_else(|| settings.model.clone()),
            _ => settings.model.clone(),
        };
        let model = crate::harness::programs::read_model(model, "a polish pass");
        Ok((program, model, settings.effort))
    }

    /// The agent's environment for one pass under `program`, asked for again
    /// for each.
    async fn pass_env(&self, program: AgentProgram) -> Result<AgentEnv, PassFailure> {
        self.inner
            .agents
            .agent_env(program)
            .await
            .map_err(|e| match e {
                ServiceError::AgentEnvUnresolved(sentence) => PassFailure::AgentEnv(sentence),
                // `agent_env` answers no other error today; one would keep the
                // pass from starting and be logged as itself.
                other => PassFailure::Service(other),
            })
    }

    async fn run_pass1(
        &self,
        id: IntentId,
        masker: &mut Option<Masker>,
        program: &mut AgentProgram,
    ) -> Result<(), PassFailure> {
        let Some(intent) = self.polishing(id, 1).await? else {
            return Ok(());
        };
        let root = self.repo_root(&intent).await?;
        let (pass_program, model, effort) = self.pass_program().await?;
        let env = self.pass_env(pass_program).await?;
        let masker = masker.insert(Masker::new(&env));
        *program = pass_program;
        let request = pass1_request(&intent, &root, pass_program, model, effort, env);
        let result = self.inner.harness.run_structured(request).await?;
        self.record_polish(id, result.usage.as_ref()).await;
        // The program's output: masked before anything reads it.
        let mut raw = result.value;
        masker.mask_json(&mut raw);
        // The title makes the slug, which names the agent's branch and
        // folder: it holds no variable's name, as the log does not.
        if let Some(serde_json::Value::String(title)) = raw.get_mut("title") {
            *title = masker.mask_for_log(title);
        }
        let mut polished = intent.content.clone();
        apply_pass1(&mut polished, &raw)?;

        let reservation = self.reserve(id).await;
        // Nothing else changes an intent while it polishes; re-read anyway so
        // a superseded job (e.g. failed by `recover`) cannot overwrite it.
        let Some(mut intent) = self.polishing(id, 1).await? else {
            return Ok(());
        };
        let intent_seed_kind = intent.seed.kind;
        let c = &mut intent.content;
        c.title = polished.title;
        c.kind = intent_seed_kind.unwrap_or(polished.kind);
        c.current_behavior = polished.current_behavior;
        c.questions = polished.questions;
        let start_pass2 = c.questions.is_empty();
        intent.phase = if start_pass2 {
            Phase::Polishing { pass: 2 }
        } else {
            Phase::Questions
        };
        touch(&mut intent);
        self.save_with_title_slug(&mut intent, VersionAuthor::Polish1)
            .await?;
        self.publish_updated(&intent);
        drop(reservation);
        if start_pass2 {
            self.start_polish(id, 2);
        }
        Ok(())
    }

    async fn run_pass2(
        &self,
        id: IntentId,
        masker: &mut Option<Masker>,
        program: &mut AgentProgram,
    ) -> Result<(), PassFailure> {
        let Some(intent) = self.polishing(id, 2).await? else {
            return Ok(());
        };
        let root = self.repo_root(&intent).await?;
        let ctx = self.dep_context(&intent).await?;
        let (pass_program, model, effort) = self.pass_program().await?;
        let env = self.pass_env(pass_program).await?;
        let masker = masker.insert(Masker::new(&env));
        *program = pass_program;
        let request = pass2_request(
            &intent,
            &root,
            pass_program,
            model,
            effort,
            &ctx.candidates,
            env,
        );
        let result = self.inner.harness.run_structured(request).await?;
        self.record_polish(id, result.usage.as_ref()).await;
        // The program's output: masked before anything reads it.
        let mut raw = result.value;
        masker.mask_json(&mut raw);
        let mut polished = intent.content.clone();
        let report = apply_pass2(&mut polished, &raw, &ctx)?;
        for (given, why) in &report.dropped_dependencies {
            // What the model gave, masked first (a cut could split a value),
            // then one cleaned line of at most 64 characters: the model may
            // have written what a stranger's ticket asked for, line breaks
            // included. `why` is the daemon's own words.
            let given = smithagents_core::text::line(&masker.mask_for_log(given), 64);
            tracing::debug!(intent_id = %id, candidate = %given, "dropped a proposed dependency: {why}");
        }

        let _reservation = self.reserve(id).await;
        let Some(mut intent) = self.polishing(id, 2).await? else {
            return Ok(());
        };
        let c = &mut intent.content;
        c.preconditions = polished.preconditions;
        c.criteria = polished.criteria;
        c.stories = polished.stories;
        c.depends_on = polished.depends_on;
        intent.phase = Phase::Review;
        // Every item the model adds is pending (fixed items are accepted), so
        // this is Complete only when the model added none.
        intent.state = if intent.is_complete_content() {
            IntentState::Complete
        } else {
            IntentState::Draft
        };
        touch(&mut intent);
        // The intent and its Polish2 version are stored together or not at all.
        self.inner
            .store
            .save_intent_with_version(&intent, &snapshot(&intent, VersionAuthor::Polish2))
            .await?;
        self.publish_updated(&intent);
        Ok(())
    }

    /// Records the usage a pass reported, when it reported any, through the
    /// limits monitor, as soon as its run returns: a pass whose output is
    /// then refused still counts. A record that cannot be saved is logged
    /// and the pass goes on.
    async fn record_polish(&self, id: IntentId, usage: Option<&TurnUsage>) {
        let (Some(usage), Some(monitor)) = (usage, self.inner.agents.limits()) else {
            return;
        };
        if let Err(e) = monitor.record_polish(id, usage).await {
            tracing::warn!(intent_id = %id, "could not record the usage of a polish pass: {e}");
        }
    }

    /// The intent, if it still exists and is in `Polishing{pass}`.
    async fn polishing(&self, id: IntentId, pass: u8) -> Result<Option<Intent>, StoreError> {
        let intent = self.inner.store.get_intent(id).await?;
        Ok(intent.filter(|i| i.phase == Phase::Polishing { pass }))
    }

    async fn repo_root(&self, intent: &Intent) -> Result<PathBuf, PassFailure> {
        let repo = self.inner.store.get_repo(intent.repo_id).await?;
        Ok(repo.ok_or(PassFailure::RepoMissing)?.path)
    }

    /// Candidates are the other intents of the same repository, in any state;
    /// edges are their confirmed (accepted) depends-on items.
    async fn dep_context(&self, intent: &Intent) -> Result<DepContext, StoreError> {
        let same_repo = self
            .inner
            .store
            .list_intents(IntentFilter {
                state: None,
                repo_id: Some(intent.repo_id),
            })
            .await?;
        let mut candidates = Vec::new();
        let mut edges = HashMap::new();
        for other in same_repo.into_iter().filter(|o| o.id != intent.id) {
            let confirmed: Vec<IntentId> = other
                .content
                .depends_on
                .iter()
                .filter(|d| d.status == ItemStatus::Accepted)
                .filter_map(|d| d.intent_ref)
                .collect();
            if !confirmed.is_empty() {
                edges.insert(other.id, confirmed);
            }
            candidates.push(Candidate {
                id: other.id,
                slug: other.slug,
                title: other.content.title,
                state: other.state,
            });
        }
        Ok(DepContext {
            self_id: intent.id,
            candidates,
            edges,
        })
    }

    /// Saves the intent together with a version of its content by `author`
    /// (both stored or neither). While it has never been sent, its slug first
    /// follows the title: `slugify(title)`, then `-2`, `-3`... until unique in
    /// the repository. A concurrent writer taking the slug between the check
    /// and the save makes the save conflict, which rolls the version back too,
    /// and the slug is picked again.
    async fn save_with_title_slug(
        &self,
        intent: &mut Intent,
        author: VersionAuthor,
    ) -> Result<(), StoreError> {
        let store = &self.inner.store;
        if intent.sent_at.is_some() {
            store
                .save_intent_with_version(intent, &snapshot(intent, author))
                .await?;
            return Ok(());
        }
        let stored_slug = intent.slug.clone();
        let base = slugify(&intent.content.title);
        let mut attempt = 1;
        loop {
            intent.slug = self.free_slug(intent.repo_id, &base, &stored_slug).await?;
            match store
                .save_intent_with_version(intent, &snapshot(intent, author))
                .await
            {
                Ok(_version) => return Ok(()),
                Err(StoreError::Conflict(_)) if attempt < SLUG_SAVE_ATTEMPTS => attempt += 1,
                Err(e) => return Err(e),
            }
        }
    }

    /// The first of `base`, `base-2`, `base-3`... not taken in the repository
    /// by another intent (`own` is the intent's current slug).
    async fn free_slug(
        &self,
        repo_id: RepoId,
        base: &str,
        own: &str,
    ) -> Result<String, StoreError> {
        let mut n = 1;
        loop {
            let slug = numbered_slug(base, n);
            if slug == own || !self.inner.store.slug_exists(repo_id, &slug).await? {
                return Ok(slug);
            }
            n += 1;
        }
    }

    /// Records `Failed{pass, message}`, retrying a failing store a few times;
    /// if it still fails, the next daemon start's [`Self::recover`] does it.
    async fn fail_polish(&self, id: IntentId, pass: u8, message: String) {
        for attempt in 1..=FAIL_ATTEMPTS {
            match self.record_failure(id, pass, message.clone()).await {
                Ok(_) => return,
                Err(e) => {
                    tracing::error!(intent_id = %id, pass, attempt, "could not record a polish failure: {e}");
                    if attempt < FAIL_ATTEMPTS {
                        tokio::time::sleep(Duration::from_millis(100 * u64::from(attempt))).await;
                    }
                }
            }
        }
    }

    /// Sets `Failed{pass, message}` if the intent is still in
    /// `Polishing{pass}`; true when it did.
    async fn record_failure(
        &self,
        id: IntentId,
        pass: u8,
        message: String,
    ) -> Result<bool, StoreError> {
        let _reservation = self.reserve(id).await;
        let Some(mut intent) = self.polishing(id, pass).await? else {
            return Ok(false);
        };
        intent.phase = Phase::Failed { pass, message };
        touch(&mut intent);
        self.inner.store.save_intent(&intent).await?;
        self.publish_updated(&intent);
        Ok(true)
    }

    /// `intent-<first 8 hex of the id>`, lengthened one step at a time in the
    /// (practically impossible) case that the repository already has it.
    async fn provisional_slug(&self, repo_id: RepoId, id: IntentId) -> Result<String, IntentError> {
        let hex = id.0.simple().to_string();
        for len in (8..=hex.len()).step_by(4) {
            let slug = format!("intent-{}", &hex[..len]);
            if !self.inner.store.slug_exists(repo_id, &slug).await? {
                return Ok(slug);
            }
        }
        // A full id is unique, so this only trips on a corrupted store.
        Err(IntentError::Store(StoreError::Conflict(
            "slug collision".into(),
        )))
    }
}

async fn load_messages(
    store: &Store,
    agent_id: AgentId,
    from_seq: Option<u64>,
    to_seq: Option<u64>,
) -> Result<Vec<smithagents_core::agent::ChatMessage>, StoreError> {
    if let (Some(f), Some(t)) = (from_seq, to_seq) {
        if f > t {
            return Ok(Vec::new());
        }
    }
    store
        .list_messages_range(
            agent_id,
            from_seq,
            to_seq,
            Some(&[Role::User, Role::Assistant]),
            None,
        )
        .await
}

/// An item the daemon sets (see [`CreateExtras`]): accepted, and kept as it
/// is by polish and review.
fn fixed_item(text: String, intent_ref: Option<IntentId>) -> Item {
    Item {
        id: ItemId::new(),
        text,
        status: ItemStatus::Accepted,
        edited: false,
        intent_ref,
        fixed: true,
    }
}

/// The intent's current content as a version by `author`; the store numbers it.
fn snapshot(intent: &Intent, author: VersionAuthor) -> IntentVersion {
    IntentVersion {
        intent_id: intent.id,
        version: 0,
        author,
        content: intent.content.clone(),
        at: intent.updated_at,
    }
}

/// Closes an agent whose turn is running once that turn ends. `live` must
/// have been subscribed before the refused close, so the end of the turn
/// cannot be missed; without an event it tries again every [`CLOSE_RETRY`].
async fn close_after_turn(
    agents: AgentService,
    id: AgentId,
    mut live: broadcast::Receiver<Event>,
    cancel: CancellationToken,
) {
    loop {
        let turn_over = async {
            loop {
                match live.recv().await {
                    Ok(Event {
                        kind: EventKind::AgentUpdated(a),
                        ..
                    }) if a.id == id
                        && !matches!(a.state, AgentState::Working | AgentState::Quiet) =>
                    {
                        return;
                    }
                    Ok(_) => {}
                    Err(RecvError::Lagged(_)) => return,
                    // The bus is gone: fall back to the periodic retry.
                    Err(RecvError::Closed) => std::future::pending::<()>().await,
                }
            }
        };
        tokio::select! {
            () = cancel.cancelled() => return,
            _ = tokio::time::timeout(CLOSE_RETRY, turn_over) => {}
        }
        match agents.close_agent(id).await {
            Ok(()) => {
                tracing::info!(agent_id = %id, "closed the agent of a failed start");
                return;
            }
            Err(ServiceError::TurnInProgress) => {}
            Err(e) => {
                let logged = e.logged();
                tracing::error!(agent_id = %id, "could not close the agent of a failed start: {logged}");
                return;
            }
        }
    }
}

/// A start that failed, as [`IntentService::try_start`] answers it.
pub(crate) struct StartFailure {
    pub(crate) error: IntentError,
    /// The start saved the error as the intent's `last_start_error` and
    /// logged it itself.
    pub(crate) recorded: bool,
}

impl StartFailure {
    fn recorded(error: IntentError) -> Self {
        StartFailure {
            error,
            recorded: true,
        }
    }
}

impl From<IntentError> for StartFailure {
    fn from(error: IntentError) -> Self {
        StartFailure {
            error,
            recorded: false,
        }
    }
}

impl From<StoreError> for StartFailure {
    fn from(e: StoreError) -> Self {
        IntentError::from(e).into()
    }
}

/// The start error saved when an intent's agent could not be started.
fn agent_start_error(e: &IntentError) -> String {
    format!("could not start the agent: {e}")
}

/// Whether `message` is the start error `intent` has recorded already.
fn repeats_start_error(intent: &Intent, message: &str) -> bool {
    intent.last_start_error.as_deref() == Some(message)
}

/// `InvalidState` for an intent outside `expected_phase`: names the phase
/// for a draft, the state otherwise (phases only matter in Draft).
fn wrong_state_or_phase(intent: &Intent, expected_phase: &'static str) -> IntentError {
    let draft = intent.state == IntentState::Draft;
    IntentError::InvalidState {
        expected: expected_phase,
        actual: intent.state,
        phase: draft.then(|| intent.phase.clone()),
    }
}

/// `Queued`, or `in the polishing phase (pass 2)` for a draft in a phase.
fn state_text(actual: &IntentState, phase: &Option<Phase>) -> String {
    match phase {
        None => format!("{actual:?}"),
        Some(Phase::Polishing { pass }) => format!("in the polishing phase (pass {pass})"),
        Some(Phase::Questions) => "in the questions phase".into(),
        Some(Phase::Review) => "in the review phase".into(),
        Some(Phase::Failed { pass, .. }) => format!("in the failed phase (pass {pass})"),
    }
}

/// `Complete` iff everything is decided, else `Draft`; other states stay.
fn recompute_state(intent: &mut Intent) {
    if matches!(intent.state, IntentState::Draft | IntentState::Complete) {
        intent.state = if intent.is_complete_content() {
            IntentState::Complete
        } else {
            IntentState::Draft
        };
    }
}

/// Sets `updated_at` to now, and strictly after its previous value, so the
/// updates published for one intent are ordered in time even on a coarse clock.
fn touch(intent: &mut Intent) {
    let now = Utc::now();
    intent.updated_at = if now > intent.updated_at {
        now
    } else {
        intent.updated_at + TimeDelta::microseconds(1)
    };
}

/// `base` for 1, else `base-n` with `base` shortened so the result stays
/// within the slug limit (`base` is a `slugify` result, so ASCII).
fn numbered_slug(base: &str, n: u32) -> String {
    if n <= 1 {
        return base.to_string();
    }
    let suffix = format!("-{n}");
    let keep = SLUG_MAX.saturating_sub(suffix.len()).min(base.len());
    let stem = base[..keep].trim_end_matches('-');
    let stem = if stem.is_empty() { "intent" } else { stem };
    format!("{stem}{suffix}")
}

/// Why a polish pass produced no result. Only [`Self::user_message`] reaches
/// the intent; the details (which may quote model output) go to the log, as
/// [`Self::logged`] gives them, masked.
#[derive(Debug, thiserror::Error)]
enum PassFailure {
    #[error(transparent)]
    Harness(#[from] HarnessError),
    #[error(transparent)]
    Output(#[from] PolishError),
    #[error("the intent's repository is not registered")]
    RepoMissing,
    #[error(transparent)]
    Store(#[from] StoreError),
    /// The agent's environment did not resolve, so the pass did not start:
    /// the source's sentence, which names variables of `secrets.toml`.
    #[error("{0}")]
    AgentEnv(String),
    /// The agent service could not answer for the environment, for another
    /// reason than the environment's (none today), so the pass did not start.
    #[error(transparent)]
    Service(ServiceError),
}

impl PassFailure {
    /// The failure as the daemon's log gives it: its message, but for
    /// `AgentEnv` only its class, which names no variable, and for `Service`
    /// what [`ServiceError::logged`] gives.
    fn logged(&self) -> Cow<'_, str> {
        match self {
            PassFailure::AgentEnv(_) => Cow::Borrowed(AGENT_ENV_CLASS),
            PassFailure::Service(e) => e.logged(),
            // The program and its class only: the sentence of a flag's file
            // that is gone names that file.
            PassFailure::Harness(HarnessError::ProgramUnavailable { program, .. }) => {
                Cow::Owned(format!("{} cannot run here", program.name()))
            }
            // By name, so that a new variant is logged only once someone
            // decides how; the caller masks these with the pass's masker.
            PassFailure::Harness(_)
            | PassFailure::Output(_)
            | PassFailure::RepoMissing
            | PassFailure::Store(_) => Cow::Owned(self.to_string()),
        }
    }

    /// A fixed, user-readable sentence: never prompt text or model output.
    /// A pass whose environment did not resolve says why, in its source's
    /// sentence.
    fn user_message(&self, pass: u8, program: AgentProgram) -> String {
        match self {
            PassFailure::Harness(HarnessError::Timeout) => {
                format!("polish pass {pass} timed out; retry")
            }
            PassFailure::Harness(HarnessError::Spawn(_)) => format!(
                "polish pass {pass} could not start {}; check that it is installed, then retry",
                program.name()
            ),
            PassFailure::Harness(HarnessError::MissingCwd(_)) => format!(
                "polish pass {pass} could not find the repository's folder; check that it is still there, then retry"
            ),
            PassFailure::Harness(HarnessError::Failed(_)) => {
                format!("polish pass {pass} failed in {}; retry", program.name())
            }
            PassFailure::Harness(HarnessError::InvalidOutput(_)) => {
                format!("polish pass {pass} got unreadable output from the model; retry")
            }
            PassFailure::Harness(HarnessError::ProgramTooOld { program, needs, .. }) => format!(
                "polish pass {pass} could not run: {program} is older than this version of \
                 SmithAgents needs ({needs} or later) and must be updated"
            ),
            PassFailure::Harness(HarnessError::ProgramLacksOption { program, option }) => {
                format!(
                    "polish pass {pass} could not run: this version of {program} lacks an \
                     option SmithAgents needs ({option})"
                )
            }
            PassFailure::Harness(HarnessError::ProgramUnavailable { sentence, .. }) => {
                format!("polish pass {pass} could not start: {sentence}")
            }
            PassFailure::Output(_) => {
                format!("polish pass {pass} got output from the model that could not be used; retry")
            }
            PassFailure::RepoMissing => {
                format!("polish pass {pass} could not find the intent's repository")
            }
            PassFailure::Store(_) => format!("polish pass {pass} could not save its result; retry"),
            PassFailure::AgentEnv(sentence) => {
                format!("polish pass {pass} could not start: {sentence}")
            }
            PassFailure::Service(_) => format!("polish pass {pass} could not start; retry"),
        }
    }
}

fn stopped_message(pass: u8) -> String {
    format!("polish pass {pass} stopped unexpectedly; retry")
}

/// Armed for the life of a polish job; dropped armed (the job was cancelled,
/// or a panic escaped it), it records the failure from a new task so the
/// intent does not stay `Polishing`.
struct PolishGuard {
    svc: Option<IntentService>,
    id: IntentId,
    pass: u8,
}

impl PolishGuard {
    fn disarm(mut self) {
        self.svc = None;
    }
}

impl Drop for PolishGuard {
    fn drop(&mut self) {
        let Some(svc) = self.svc.take() else {
            return;
        };
        let (id, pass) = (self.id, self.pass);
        tracing::warn!(intent_id = %id, pass, "polish job ended without an outcome");
        // A runtime that is shutting down drops the task; `recover` then
        // fails the intent at the next start.
        if let Ok(rt) = tokio::runtime::Handle::try_current() {
            rt.spawn(async move { svc.fail_polish(id, pass, stopped_message(pass)).await });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pass_failure_is_logged_as_its_own_error() {
        let env = PassFailure::AgentEnv(
            "the agent's environment could not be put together: GH_TOKEN (its command printed \
             nothing). See Settings, Secrets."
                .into(),
        );
        assert_eq!(env.logged(), AGENT_ENV_CLASS);
        // Another error of the agent service is logged as what it is, never
        // by the environment's class.
        let other = PassFailure::Service(ServiceError::Git(GitError::NotInstalled));
        assert_eq!(other.logged(), "git failed: git_not_installed");
        assert_eq!(
            other.user_message(1, AgentProgram::ClaudeCode),
            "polish pass 1 could not start; retry"
        );
    }

    #[test]
    fn a_program_that_cannot_run_is_logged_by_class_and_never_with_its_sentence() {
        // The sentence of a flag's file that is gone names that file.
        let sentence = "Claude Code is not installed on this runtime: nothing can run at /path/to/claude-dev, \
                        which the daemon was given with --claude-bin. Install it there, then Check again in \
                        Settings, Agent defaults.";
        let refused = PassFailure::Harness(HarnessError::ProgramUnavailable {
            program: AgentProgram::ClaudeCode,
            sentence: sentence.into(),
        });
        assert_eq!(
            refused.user_message(2, AgentProgram::ClaudeCode),
            format!("polish pass 2 could not start: {sentence}")
        );
        assert_eq!(refused.logged(), "Claude Code cannot run here");
        assert!(
            !refused.logged().contains("/path/to") && !refused.logged().contains("--claude-bin")
        );
    }
}
