//! Agent service: repos, agent lifecycle and turn orchestration.
//!
//! Each agent has at most one operation in flight that excludes others (a turn
//! or a close), tracked in a reservation map behind a `std::sync::Mutex` that is
//! never held across an `await`. A turn runs in its own task; its reservation is
//! released by a drop guard, so neither a panic nor an early return can leave
//! the agent unable to take another message. A turn of an agent that works in
//! place in a plain folder claims that folder in the same map, and the same
//! guard frees it: one such turn runs in a folder at a time.
//!
//! A message is kept only once the agent environment resolves: the source
//! connected with [`AgentService::set_agent_env`] is asked again at each
//! message. The turn's process is given those variables, and each value is
//! masked ([`Masker`]) in everything the turn prints before it is kept,
//! published or logged.

use std::any::Any;
use std::borrow::Cow;
use std::collections::hash_map::Entry;
use std::collections::{HashMap, HashSet};
use std::panic::AssertUnwindSafe;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use axum::http::StatusCode;
use chrono::Utc;
use futures::stream::BoxStream;
use futures::{FutureExt, StreamExt};
use smithagents_core::agent::{
    next_agent_name, next_color, AddSourceControl, Agent, AgentProgram, AgentState, ChatMessage,
    Repo, Role, SourceControl, PLANETS,
};
use smithagents_core::event::EventKind;
use smithagents_core::ids::{AgentId, IntentId, RepoId};
use smithagents_core::intent::{IntentFilter, IntentState};
use smithagents_core::limits::{RateLimitReading, TurnUsage};
use smithagents_core::palette::AgentColor;

use crate::events::EventBus;
use crate::git::{self, GitError};
use crate::harness::{Harness, HarnessEvent, TurnRequest};
use crate::limits::LimitsMonitor;
use crate::paths::Paths;
use crate::programs::ProgramService;
use crate::secrets::{masked_events, AgentEnv, AgentEnvSource, Masker, AGENT_ENV_CLASS};
use crate::store::{Store, StoreError};

/// Prefix of the assistant message recorded when a turn fails.
const FAILURE_PREFIX: &str = "Agent process failed: ";
const STREAM_ENDED: &str = "stream ended before the turn completed";
/// After `TurnCompleted`, how long to let the harness process exit on its own
/// (so it can finish writing its session) before dropping, and so killing, it.
const EXIT_GRACE: Duration = Duration::from_secs(5);

#[derive(Debug, thiserror::Error)]
pub enum ServiceError {
    #[error("repo not found")]
    RepoNotFound,
    #[error("agent not found")]
    AgentNotFound,
    #[error("agent is closed")]
    AgentClosed,
    #[error("a turn is already in progress for this agent")]
    TurnInProgress,
    #[error("this repository has no source control")]
    NeedsSourceControl,
    /// A turn of another agent that works in the same plain folder is in
    /// flight: one agent works in a folder at a time.
    #[error("Another agent is working in this folder.")]
    FolderBusy,
    /// Source control cannot be switched while an agent of the repository
    /// is open.
    #[error("this repository has an agent that is not closed")]
    RepoInUse,
    /// A plain folder would contain, or lie inside, another repository's
    /// folder or the daemon's home.
    #[error("the folder overlaps another repository of this daemon, or the daemon's home")]
    RepoOverlaps,
    /// Source control cannot be turned off while an intent Feedback made for
    /// the repository is not Resolved: it starts from a branch.
    #[error("this repository has feedback intents that are not resolved")]
    FeedbackIntentsOpen,
    #[error("git: {0}")]
    Git(#[from] GitError),
    #[error("store: {0}")]
    Store(#[from] StoreError),
    /// A branch to start from is not a name a local branch can have.
    #[error("that is not a valid branch name")]
    InvalidBranch,
    /// The repository has no local branch of the name to start from.
    #[error("the repository has no local branch of that name")]
    BranchNotFound,
    /// The branch to start from is in a partial clone that lacks some of
    /// its files, and they are not fetched for it.
    #[error(
        "some of the branch's files are not in the repository (a partial clone), and nothing is downloaded for a start"
    )]
    BranchNotFetched,
    /// The git in use could run a hook on the files of the branch to start
    /// from, or could not be asked whether it would.
    #[error(
        "the daemon could not make sure that no git hook would run on that branch's files, so nothing was checked out"
    )]
    CheckoutNotSafe,
    /// A variable of the agent environment does not resolve: the message is
    /// not kept. The source's sentence, unchanged: it names the variables of
    /// `[agent_env]`, keys of `secrets.toml`, so it is never logged
    /// ([`ServiceError::logged`]).
    #[error("{0}")]
    AgentEnvUnresolved(String),
    /// The agent's program cannot run on this runtime: nothing is kept (a
    /// message), nothing is made (New agent). The program's own sentence,
    /// unchanged: it can name the file a flag gave, so it is never logged
    /// ([`ServiceError::logged`]).
    #[error("{0}")]
    ProgramUnavailable(String),
}

/// What the log says of a refusal for a program that is not usable: never
/// its sentence.
pub(crate) const PROGRAM_UNAVAILABLE_CLASS: &str = "the program cannot run here";

impl ServiceError {
    /// The error as the daemon's log gives it: its message, but for
    /// `AgentEnvUnresolved` only its class, `the agent's environment could
    /// not be put together`, which names no variable; and for a git error
    /// `git failed: ` and its code, since git's words quote a branch or a
    /// folder named after an intent's slug, which a model's title made.
    pub(crate) fn logged(&self) -> Cow<'_, str> {
        match self {
            Self::AgentEnvUnresolved(_) => Cow::Borrowed(AGENT_ENV_CLASS),
            Self::ProgramUnavailable(_) => Cow::Borrowed(PROGRAM_UNAVAILABLE_CLASS),
            Self::Git(_) => Cow::Owned(format!("git failed: {}", self.status_and_code().1)),
            // Every other variant by name, so that a new one is logged only
            // once someone decides how: these are fixed texts, and the
            // store's error.
            Self::RepoNotFound
            | Self::AgentNotFound
            | Self::AgentClosed
            | Self::TurnInProgress
            | Self::NeedsSourceControl
            | Self::FolderBusy
            | Self::RepoInUse
            | Self::RepoOverlaps
            | Self::FeedbackIntentsOpen
            | Self::InvalidBranch
            | Self::BranchNotFound
            | Self::BranchNotFetched
            | Self::CheckoutNotSafe
            | Self::Store(_) => Cow::Owned(self.to_string()),
        }
    }

    /// The HTTP status and the stable code this error is answered with.
    pub fn status_and_code(&self) -> (StatusCode, &'static str) {
        use StatusCode as S;
        match self {
            Self::RepoNotFound => (S::NOT_FOUND, "repo_not_found"),
            Self::AgentNotFound => (S::NOT_FOUND, "agent_not_found"),
            Self::AgentClosed => (S::CONFLICT, "agent_closed"),
            Self::TurnInProgress => (S::CONFLICT, "turn_in_progress"),
            Self::NeedsSourceControl => (S::CONFLICT, "needs_source_control"),
            Self::FolderBusy => (S::CONFLICT, "folder_busy"),
            Self::RepoInUse => (S::CONFLICT, "repo_in_use"),
            Self::RepoOverlaps => (S::CONFLICT, "repo_overlaps"),
            Self::FeedbackIntentsOpen => (S::CONFLICT, "repo_has_feedback_intents"),
            Self::AgentEnvUnresolved(_) => (S::CONFLICT, "agent_env_unresolved"),
            Self::ProgramUnavailable(_) => (S::CONFLICT, "program_unavailable"),
            Self::Git(GitError::NotInstalled) => (S::BAD_REQUEST, "git_not_installed"),
            Self::Git(GitError::IdentityMissing) => (S::BAD_REQUEST, "git_identity_missing"),
            Self::Git(GitError::FolderNotEmpty(_)) => (S::CONFLICT, "folder_not_empty"),
            Self::Git(GitError::NotRepoRoot) => (S::BAD_REQUEST, "not_repo_root"),
            Self::Git(GitError::PathNotFound(_)) => (S::BAD_REQUEST, "path_not_found"),
            Self::Git(GitError::NotAGitRepo) => (S::BAD_REQUEST, "not_a_git_repo"),
            Self::Git(GitError::BareRepo) => (S::BAD_REQUEST, "bare_repo"),
            Self::Git(GitError::NoDefaultBranch) => (S::BAD_REQUEST, "no_default_branch"),
            Self::Git(GitError::BranchExists(_)) => (S::CONFLICT, "branch_exists"),
            Self::Git(GitError::WorktreeExists(_)) => (S::CONFLICT, "worktree_exists"),
            Self::Git(_) => (S::INTERNAL_SERVER_ERROR, "git_error"),
            Self::Store(StoreError::DuplicateRepoPath) => (S::CONFLICT, "repo_exists"),
            Self::Store(_) => (S::INTERNAL_SERVER_ERROR, "store_error"),
            Self::InvalidBranch => (S::BAD_REQUEST, "invalid_branch"),
            Self::BranchNotFound => (S::CONFLICT, "branch_not_found"),
            Self::BranchNotFetched => (S::CONFLICT, "branch_not_fetched"),
            Self::CheckoutNotSafe => (S::CONFLICT, "checkout_not_safe"),
        }
    }
}

/// Takes back what creating `agent` made in the user's repository, for an
/// agent whose row could not be saved: its worktree, then its branch, while
/// that holds no commit `base` does not. Left alone, the branch would take
/// the name the next start wants. Best effort: what cannot be removed stays,
/// and is logged.
async fn discard_unsaved(repo_root: &Path, agent: &Agent, base: &str) {
    let id = agent.id;
    // An agent that works in place made nothing: its folder is the repository's.
    let Some(branch) = agent.branch.as_deref() else {
        return;
    };
    if let Err(e) = git::remove_worktree(repo_root, &agent.worktree_path).await {
        // The branch is still checked out there, so it stays too.
        let logged = ServiceError::Git(e).logged().into_owned();
        tracing::warn!(agent_id = %id, "could not remove worktree of unsaved agent: {logged}");
        return;
    }
    match git::delete_branch_made_from(repo_root, branch, base).await {
        Ok(true) => {}
        Ok(false) => {
            tracing::warn!(agent_id = %id, "the branch of an unsaved agent holds a commit of its own, and was kept");
        }
        Err(e) => {
            let logged = ServiceError::Git(e).logged().into_owned();
            tracing::warn!(agent_id = %id, "could not delete the branch of an unsaved agent: {logged}");
        }
    }
}

/// Optional settings for `create_agent_with`.
#[derive(Debug, Default, Clone)]
pub struct CreateAgentOptions {
    pub branch: Option<String>,
    pub intent_id: Option<IntentId>,
    pub system_prompt_append: Option<String>,
    /// The local branch to start from (read as `refs/heads/<base>`, never
    /// fetched); `None`: the repository's default branch. The caller checks
    /// the name first.
    pub base: Option<String>,
    /// The agent program the agent runs as, for its whole life; the default
    /// is Claude Code.
    pub program: AgentProgram,
}

/// What an agent is reserved for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Slot {
    Turn,
    Closing,
}

struct Inner {
    store: Store,
    bus: EventBus,
    harness: Arc<dyn Harness>,
    paths: Paths,
    quiet_after: Duration,
    /// Serializes `create_agent` so concurrent creates never pick the same name or color.
    create_lock: tokio::sync::Mutex<()>,
    /// Serializes adding repositories and switching their source control,
    /// so two cannot both pass the overlap check. Feedback holds it too
    /// ([`AgentService::hold_repos`]) around its check of a repository's
    /// source control and the insert of an intent with a feedback origin there, or
    /// the store of the META choice.
    repos_lock: tokio::sync::Mutex<()>,
    reserved: Mutex<Reserved>,
    /// The limits monitor; `None` until one is connected.
    limits: Mutex<Option<LimitsMonitor>>,
    /// The programs' status; `None` until one is connected.
    programs: Mutex<Option<ProgramService>>,
    /// The source of agent environments; `None` until one is connected.
    agent_env: Mutex<Option<Arc<dyn AgentEnvSource>>>,
    /// A message refused for its environment was logged at `warn`, and no
    /// environment has resolved since: the next refusal is a `debug` line.
    /// One for the service, not one for each agent.
    refusal_warned: AtomicBool,
    /// The same for a message refused for its program: its own flag, so
    /// neither refusal hides the other's first warning. Reset when a program
    /// was usable for a message.
    program_refusal_warned: AtomicBool,
}

impl Inner {
    fn reserved(&self) -> MutexGuard<'_, Reserved> {
        // Map and set operations cannot leave it inconsistent, so a poisoned lock is still usable.
        self.reserved.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn limits(&self) -> MutexGuard<'_, Option<LimitsMonitor>> {
        // Only ever replaced whole.
        self.limits.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn programs(&self) -> MutexGuard<'_, Option<ProgramService>> {
        // Only ever replaced whole.
        self.programs.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn agent_env(&self) -> MutexGuard<'_, Option<Arc<dyn AgentEnvSource>>> {
        // Only ever replaced whole.
        self.agent_env.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// What is claimed now: agents, and the plain folders their turns work in.
#[derive(Default)]
struct Reserved {
    /// What each agent is reserved for.
    agents: HashMap<AgentId, Slot>,
    /// The plain repositories with a turn of one of their in-place agents in
    /// flight: one agent works in a folder at a time.
    folders: HashSet<RepoId>,
}

impl Reserved {
    fn release(&mut self, id: AgentId, folder: Option<RepoId>) {
        self.agents.remove(&id);
        if let Some(repo) = folder {
            self.folders.remove(&repo);
        }
    }
}

/// Exclusive claim on one agent, and for a turn of an agent that works in
/// place on its folder too; both are released when it is dropped.
struct Reservation {
    inner: Arc<Inner>,
    id: AgentId,
    /// The plain repository whose folder this claim holds.
    folder: Option<RepoId>,
    armed: bool,
}

impl Reservation {
    /// Claims the folder of plain repository `repo` as well; `FolderBusy`
    /// while another agent's turn holds it.
    fn claim_folder(&mut self, repo: RepoId) -> Result<(), ServiceError> {
        // A second claim would overwrite the first, which then never frees.
        debug_assert!(self.folder.is_none(), "a reservation holds one folder");
        if !self.inner.reserved().folders.insert(repo) {
            return Err(ServiceError::FolderBusy);
        }
        self.folder = Some(repo);
        Ok(())
    }

    /// Releases the reservation and publishes `kind` under the same lock, so a
    /// new reservation of this agent or its folder (and everything it
    /// publishes) comes after `kind`.
    fn release_with(mut self, kind: EventKind) {
        self.armed = false;
        let mut reserved = self.inner.reserved();
        reserved.release(self.id, self.folder);
        self.inner.bus.publish(kind);
    }
}

impl Drop for Reservation {
    fn drop(&mut self) {
        if self.armed {
            self.inner.reserved().release(self.id, self.folder);
        }
    }
}

/// How a turn ended.
enum TurnEnd {
    Done,
    Dead,
}

/// Records what a turn reports for the limits through the monitor, when one
/// is connected: the run's usage, and every reading of the plan. A record
/// that cannot be saved is logged and the turn goes on.
struct TurnRecorder {
    monitor: Option<LimitsMonitor>,
    agent_id: AgentId,
    /// The intent the agent was started for, read at the turn's start.
    intent_id: Option<IntentId>,
    /// The run reported its usage already: it is recorded once.
    usage_reported: bool,
}

impl TurnRecorder {
    async fn usage(&mut self, usage: &TurnUsage) {
        if std::mem::replace(&mut self.usage_reported, true) {
            tracing::debug!(agent_id = %self.agent_id, "a run's second usage report is not recorded");
            return;
        }
        let Some(monitor) = &self.monitor else {
            return;
        };
        if let Err(e) = monitor
            .record_turn(self.agent_id, self.intent_id, usage)
            .await
        {
            tracing::warn!(agent_id = %self.agent_id, "could not record the usage of a turn: {e}");
        }
    }

    async fn plan(&self, reading: &RateLimitReading) {
        let Some(monitor) = &self.monitor else {
            return;
        };
        if let Err(e) = monitor.record_plan(reading).await {
            tracing::warn!(agent_id = %self.agent_id, "could not record the plan's reading: {e}");
        }
    }
}

/// Assistant text of the running turn that is not saved yet.
///
/// Text is saved as its own message whenever a tool call follows it, so the
/// transcript keeps the order in which things happened. Separate text blocks
/// within one saved message are joined by a blank line.
#[derive(Default)]
struct Reply {
    pending: String,
    /// A text block started after the pending text.
    new_block: bool,
    /// Some assistant text of this turn has been taken for saving.
    taken_any: bool,
}

impl Reply {
    fn start_block(&mut self) {
        self.new_block = !self.pending.is_empty();
    }

    fn push(&mut self, text: &str) {
        if text.is_empty() {
            return;
        }
        if std::mem::take(&mut self.new_block) {
            self.pending.push_str("\n\n");
        }
        self.pending.push_str(text);
    }

    /// The pending text, if there is any worth saving; empties the buffer.
    fn take(&mut self) -> Option<String> {
        self.new_block = false;
        let text = std::mem::take(&mut self.pending);
        if text.trim().is_empty() {
            return None;
        }
        self.taken_any = true;
        Some(text)
    }
}

#[derive(Clone)]
pub struct AgentService {
    inner: Arc<Inner>,
}

impl AgentService {
    pub fn new(
        store: Store,
        bus: EventBus,
        harness: Arc<dyn Harness>,
        paths: Paths,
        quiet_after: Duration,
    ) -> Self {
        AgentService {
            inner: Arc::new(Inner {
                store,
                bus,
                harness,
                paths,
                quiet_after,
                create_lock: tokio::sync::Mutex::new(()),
                repos_lock: tokio::sync::Mutex::new(()),
                reserved: Mutex::default(),
                limits: Mutex::default(),
                programs: Mutex::default(),
                agent_env: Mutex::default(),
                refusal_warned: AtomicBool::new(false),
                program_refusal_warned: AtomicBool::new(false),
            }),
        }
    }

    /// Connects the limits monitor, which records usage and which the queue asks
    /// (the daemon does this before the scheduler starts).
    pub fn set_limits(&self, monitor: LimitsMonitor) {
        *self.inner.limits() = Some(monitor);
    }

    /// The limits monitor, once one is connected.
    pub fn limits(&self) -> Option<LimitsMonitor> {
        self.inner.limits().clone()
    }

    /// Connects the programs' status (the daemon does this before it serves).
    pub fn set_programs(&self, programs: ProgramService) {
        *self.inner.programs() = Some(programs);
    }

    /// The programs' status, once one is connected.
    pub fn programs(&self) -> Option<ProgramService> {
        self.inner.programs().clone()
    }

    /// Connects the source of agent environments (the daemon does this before
    /// the scheduler starts). Without one, every turn is given no variables.
    pub fn set_agent_env(&self, source: Arc<dyn AgentEnvSource>) {
        *self.inner.agent_env() = Some(source);
    }

    /// The agent environment now, or `AgentEnvUnresolved` with its sentence.
    ///
    /// The source is asked each time: nothing of an environment is kept from
    /// one call to the next. Without a source, no variables.
    ///
    /// Resolved for `program`'s agents: a variable the sign-in rules give to
    /// ANOTHER program is not resolved at all (its command or reference
    /// never runs, and its failure refuses nothing here).
    pub(crate) async fn agent_env(&self, program: AgentProgram) -> Result<AgentEnv, ServiceError> {
        let source = self.inner.agent_env().clone();
        let Some(source) = source else {
            return Ok(AgentEnv::default());
        };
        let rules = self.programs().map(|programs| programs.rules());
        let skip = move |name: &str| {
            rules
                .as_ref()
                .and_then(|rules| rules.program_of(name))
                .is_some_and(|owner| owner != program)
        };
        match source.agent_env_except(&skip).await {
            Ok(env) => {
                self.inner.refusal_warned.store(false, Ordering::Relaxed);
                Ok(env)
            }
            Err(sentence) => Err(ServiceError::AgentEnvUnresolved(sentence)),
        }
    }

    /// Registers the folder at `path` as a repository, as `choice` says:
    ///
    /// - `None`: the folder as it is, at its [`canonical`] path (no
    ///   repository root is looked for above it), with no source control.
    ///   No git runs.
    /// - `Git`: the git repository the folder is in, at its root, with its
    ///   default branch.
    /// - `NewGit`: a new git repository made at the canonical path
    ///   ([`git::init_repo`]).
    ///
    /// Every check and what is made use that one canonical path. A folder
    /// that is already a repository is `repo_exists`, however it is spelled.
    /// A plain folder may not contain or lie inside another repository's
    /// folder, nor the daemon's home (`RepoOverlaps`); two git repositories
    /// may nest, as before. The git choices ask first whether git can be run
    /// at all.
    pub async fn add_repo(
        &self,
        path: &Path,
        choice: AddSourceControl,
    ) -> Result<Repo, ServiceError> {
        let _serialized = self.inner.repos_lock.lock().await;
        let path = canonical(path).await;
        let (path, source_control) = match choice {
            AddSourceControl::None => {
                require_folder(&path).await?;
                self.refuse_overlap(&path, true, None).await?;
                (path, None)
            }
            AddSourceControl::Git => {
                require_git().await?;
                let info = git::validate_repo(&path).await?;
                self.refuse_overlap(&info.root, false, None).await?;
                (info.root, Some(git_of(info.default_branch)))
            }
            AddSourceControl::NewGit => {
                require_git().await?;
                // Before anything is made.
                self.refuse_overlap(&path, false, None).await?;
                let info = git::init_repo(&path).await?;
                (info.root, Some(git_of(info.default_branch)))
            }
        };
        let repo = Repo {
            id: RepoId::new(),
            path,
            source_control,
            created_at: Utc::now(),
        };
        self.inner.store.insert_repo(&repo).await?;
        Ok(repo)
    }

    /// Turns source control on (`on`) or off for repository `id`, and
    /// returns the repository as it then is; asking for what it already has
    /// changes nothing.
    ///
    /// Refused while an agent of the repository is not closed (`RepoInUse`).
    /// Turning on needs the folder to be the root of a git repository
    /// (`NotRepoRoot` for one inside it). Turning off is refused when the
    /// folder would then overlap another repository or the daemon's home, as
    /// a plain folder may not, and while an intent Feedback made for it is
    /// not Resolved (`FeedbackIntentsOpen`): such an intent starts from a
    /// branch. Turning it off for the META repository is allowed: the route
    /// then has the feedback service clear that choice
    /// ([`crate::feedback::FeedbackService::clear_plain_meta_repo`]). The
    /// worktrees and branches of closed agents stay.
    pub async fn set_source_control(&self, id: RepoId, on: bool) -> Result<Repo, ServiceError> {
        let _serialized = self.inner.repos_lock.lock().await;
        // No agent can be made between the check below and the change.
        let _no_new_agent = self.inner.create_lock.lock().await;
        let store = &self.inner.store;
        let repo = store
            .get_repo(id)
            .await?
            .ok_or(ServiceError::RepoNotFound)?;
        let has_source_control = !repo.is_plain();
        if has_source_control == on {
            return Ok(repo);
        }
        let open = store.list_agents(false).await?;
        if open.iter().any(|agent| agent.repo_id == id) {
            return Err(ServiceError::RepoInUse);
        }
        let source_control = if on {
            require_git().await?;
            let info = git::validate_repo(&repo.path).await?;
            if canonical(&info.root).await != canonical(&repo.path).await {
                return Err(GitError::NotRepoRoot.into());
            }
            Some(git_of(info.default_branch))
        } else {
            self.refuse_overlap(&repo.path, true, Some(id)).await?;
            let intents = store
                .list_intents(IntentFilter {
                    state: None,
                    repo_id: Some(id),
                })
                .await?;
            let feedback_open = intents
                .iter()
                .any(|i| i.feedback_origin().is_some() && i.state != IntentState::Resolved);
            if feedback_open {
                return Err(ServiceError::FeedbackIntentsOpen);
            }
            None
        };
        store
            .set_repo_source_control(id, source_control.as_ref())
            .await?;
        Ok(Repo {
            source_control,
            ..repo
        })
    }

    /// Waits until no repository is being added or switched, and keeps it
    /// so while the guard lives: what a caller finds of a repository's
    /// source control under it stays true until the guard is dropped. The
    /// feedback service holds it while it checks a repository and makes an
    /// intent with a feedback origin there, or stores the META choice.
    pub(crate) async fn hold_repos(&self) -> tokio::sync::MutexGuard<'_, ()> {
        self.inner.repos_lock.lock().await
    }

    /// Refuses a repository at `path` (`plain`: with no source control) that
    /// would overlap another one, `except` aside (the repository itself, when
    /// it is switched). The same folder is `repo_exists`, as it always was.
    /// A folder inside or around another is `RepoOverlaps` when either of
    /// the two is plain, and a plain folder inside or around the daemon's
    /// home is too. Paths are compared as [`canonical`] spells them.
    async fn refuse_overlap(
        &self,
        path: &Path,
        plain: bool,
        except: Option<RepoId>,
    ) -> Result<(), ServiceError> {
        let path = canonical(path).await;
        for other in self.inner.store.list_repos().await? {
            if Some(other.id) == except {
                continue;
            }
            let at = canonical(&other.path).await;
            if at == path {
                return Err(StoreError::DuplicateRepoPath.into());
            }
            if (plain || other.is_plain()) && overlaps(&path, &at) {
                return Err(ServiceError::RepoOverlaps);
            }
        }
        if plain && overlaps(&path, &canonical(&self.inner.paths.home).await) {
            return Err(ServiceError::RepoOverlaps);
        }
        Ok(())
    }

    /// Creates an idle agent with the first free planet name and palette color,
    /// in a new worktree on its own branch off the repo's default branch. On a
    /// repository with no source control the agent works in the folder
    /// itself, with no branch, and no git runs.
    pub async fn create_agent(&self, repo_id: RepoId) -> Result<Agent, ServiceError> {
        self.create_agent_with(repo_id, CreateAgentOptions::default())
            .await
    }

    /// Like `create_agent`, with an explicit branch (which must not exist yet),
    /// a branch to start from, an owning intent and a system prompt append
    /// saved with the agent row. A branch or a base on a repository with no
    /// source control is `NeedsSourceControl`; a plain folder that is gone is
    /// `PathNotFound`.
    pub async fn create_agent_with(
        &self,
        repo_id: RepoId,
        opts: CreateAgentOptions,
    ) -> Result<Agent, ServiceError> {
        self.create_agent_at(repo_id, opts, None).await
    }

    /// An agent of `program`, or of the runtime's default program: refused
    /// with `ProgramUnavailable` (the New agent sentence) before anything is
    /// made when the program status says it cannot run, and not asked at
    /// all when none is connected. Then the agent is made as
    /// [`Self::create_agent`] (no `base`) or
    /// [`Self::create_agent_from_branch`] (`base`) makes one, with that
    /// program.
    pub async fn create_agent_with_program(
        &self,
        repo_id: RepoId,
        base: Option<&str>,
        program: Option<AgentProgram>,
    ) -> Result<Agent, ServiceError> {
        let program = match program {
            Some(program) => program,
            None => {
                crate::intents::stored_agent_defaults(&self.inner.store)
                    .await?
                    .program
            }
        };
        if let Some(programs) = self.programs() {
            if let Err(unusable) = programs.runnable(program).await {
                let refused = ServiceError::ProgramUnavailable(unusable.for_new_agent());
                tracing::debug!("{}", refused.logged());
                return Err(refused);
            }
        }
        let opts = CreateAgentOptions {
            program,
            ..Default::default()
        };
        match base {
            Some(base) => {
                self.create_agent_from_branch_with(repo_id, base, opts)
                    .await
            }
            None => self.create_agent_with(repo_id, opts).await,
        }
    }

    /// [`Self::create_agent_with`]; with `commit` (a commit id: what a
    /// branch someone else may have written pointed at), the agent's branch
    /// is cut from that commit, whatever `opts.base` says, in a checkout
    /// that runs no hook on its files, starts no file-system monitor, runs
    /// no git transport and downloads nothing through Git LFS, on every git
    /// from 2.36 up, or refuses ([`git::Checkout::Untrusted`]). On a
    /// repository with no source control it is `NeedsSourceControl`.
    async fn create_agent_at(
        &self,
        repo_id: RepoId,
        opts: CreateAgentOptions,
        commit: Option<String>,
    ) -> Result<Agent, ServiceError> {
        // Held from name/color selection through the insert.
        let _serialized = self.inner.create_lock.lock().await;
        let store = &self.inner.store;
        let repo = store
            .get_repo(repo_id)
            .await?
            .ok_or(ServiceError::RepoNotFound)?;
        let open = store.list_agents(false).await?;
        let names: HashSet<String> = open.iter().map(|a| a.name.clone()).collect();
        let colors: Vec<AgentColor> = open.iter().map(|a| a.color).collect();
        let name = next_agent_name(&PLANETS, &names);
        let color = next_color(&colors);
        let id = AgentId::new();
        // Where the agent works, its branch, and the branch that one was made
        // from.
        let (worktree_path, branch, base) = match repo.default_branch() {
            // A plain repository: the agent works in the folder itself, and
            // no git runs.
            None => {
                if opts.branch.is_some() || opts.base.is_some() || commit.is_some() {
                    return Err(ServiceError::NeedsSourceControl);
                }
                require_folder(&repo.path).await?;
                (repo.path.clone(), None, None)
            }
            Some(default_branch) => {
                let branch = opts.branch.unwrap_or_else(|| agent_branch(&name, id));
                let worktrees = self.inner.paths.repo_worktrees_dir(&repo);
                // Fully qualified, so a tag or remote-tracking ref of the same
                // name is never taken instead.
                let base = match (&commit, &opts.base) {
                    (Some(commit), _) => commit.clone(),
                    (None, Some(base)) => format!("refs/heads/{base}"),
                    (None, None) => default_branch.to_owned(),
                };
                let checkout = match commit {
                    Some(_) => git::Checkout::Untrusted,
                    None => git::Checkout::Configured,
                };
                let worktree_path =
                    git::create_worktree_with(&repo.path, &worktrees, &branch, &base, checkout)
                        .await?;
                (worktree_path, Some(branch), Some(base))
            }
        };
        let agent = Agent {
            id,
            name,
            color,
            repo_id,
            worktree_path,
            branch,
            harness_session_id: None,
            state: AgentState::Idle,
            created_at: Utc::now(),
            closed_at: None,
            intent_id: opts.intent_id,
            program: opts.program,
        };
        let inserted = store
            .insert_agent_with_append(&agent, opts.system_prompt_append.as_deref())
            .await;
        if let Err(e) = inserted {
            if let Some(base) = &base {
                discard_unsaved(&repo.path, &agent, base).await;
            }
            return Err(e.into());
        }
        self.inner
            .bus
            .publish(EventKind::AgentCreated(agent.clone()));
        Ok(agent)
    }

    /// An idle agent on a new branch cut from the local `refs/heads/<base>`, made by
    /// `create_agent_with` as every agent is (so on the program a new agent gets); nothing is
    /// fetched. RepoNotFound, NeedsSourceControl (a plain folder), InvalidBranch, BranchNotFound.
    ///
    /// `base` can be a stranger's choice (a pull request's head branch), so
    /// no git runs for a plain folder, and otherwise the name is checked by
    /// [`git::is_valid_branch_name`] (and is at most
    /// [`MAX_BRANCH_BYTES`](smithagents_core::agent::MAX_BRANCH_BYTES)) before
    /// git reads it. git reads it once, as `refs/heads/<base>` spelled
    /// exactly so ([`git::local_branch_commit`]): a tag, a remote-tracking
    /// branch, a commit id or another spelling of a branch is never taken.
    /// The agent's branch is cut from the commit read then, so git never
    /// reads the name again. The content is someone else's, so its checkout
    /// ([`git::Checkout::Untrusted`]), on every git from 2.36 up, runs no
    /// hook on its files (from the hooks folder or from configuration),
    /// starts no file-system monitor, runs no git transport and downloads
    /// nothing through Git LFS. It is made with no files first, and git is
    /// asked whether a hook would run when it is filled: when git cannot
    /// say none would (2.54 and later run hooks from configuration), it is
    /// `CheckoutNotSafe`. A partial clone that lacks some of the branch's
    /// files is `BranchNotFetched`, told before anything is made. After
    /// any failure, what was made is taken back; only a daemon stopped in
    /// the middle, or a lock git holds, can leave the agent's folder and
    /// branch, and nothing of them has run. What
    /// still runs on the content is the repository's own filters (each
    /// given a file's content) and git's own conversions; making the
    /// worktree can run a `reference-transaction` hook of the owner's in
    /// the owner's repository, given the daemon's branch name and commit
    /// ids only. The local branch does not move and is checked out
    /// nowhere; the agent's branch and folder are named as every agent's,
    /// with nothing of `base`. What git prints when the worktree cannot be
    /// made can quote the content's paths: the answer is a fixed sentence,
    /// and the log names the repository and the error's code
    /// ([`ServiceError::logged`]), never git's words.
    pub async fn create_agent_from_branch(
        &self,
        repo_id: RepoId,
        base: &str,
    ) -> Result<Agent, ServiceError> {
        self.create_agent_from_branch_with(repo_id, base, CreateAgentOptions::default())
            .await
    }

    /// [`Self::create_agent_from_branch`] with the options the agent is made
    /// with (its program); `opts.base` is set from `base`.
    async fn create_agent_from_branch_with(
        &self,
        repo_id: RepoId,
        base: &str,
        opts: CreateAgentOptions,
    ) -> Result<Agent, ServiceError> {
        let repo = self
            .inner
            .store
            .get_repo(repo_id)
            .await?
            .ok_or(ServiceError::RepoNotFound)?;
        if repo.is_plain() {
            return Err(ServiceError::NeedsSourceControl);
        }
        if base.len() > smithagents_core::agent::MAX_BRANCH_BYTES
            || !git::is_valid_branch_name(&repo.path, base).await?
        {
            return Err(ServiceError::InvalidBranch);
        }
        let Some(commit) = git::local_branch_commit(&repo.path, base).await? else {
            return Err(ServiceError::BranchNotFound);
        };
        self.create_agent_at(repo_id, opts, Some(commit))
            .await
            .map_err(|e| match e {
                ServiceError::Git(GitError::NotFetched) => ServiceError::BranchNotFetched,
                ServiceError::Git(GitError::NotSafe) => ServiceError::CheckoutNotSafe,
                e @ ServiceError::Git(GitError::Command { .. }) => {
                    // git's words quote the branch's file names, which its
                    // author chose: the log gives the repository and the
                    // error's code, as every git error is logged.
                    let logged = e.logged();
                    tracing::debug!(%repo_id, "the agent's worktree could not be made from a branch: {logged}");
                    ServiceError::Git(GitError::Command {
                        stderr: "the agent's worktree could not be made from that branch"
                            .to_owned(),
                    })
                }
                e => e,
            })
    }

    /// Marks the agent closed, freeing its name and color; the worktree is kept.
    /// Closing while a turn runs is not supported and returns `TurnInProgress`.
    pub async fn close_agent(&self, id: AgentId) -> Result<(), ServiceError> {
        let _reservation = self.reserve(id, Slot::Closing)?;
        self.open_agent(id).await?;
        self.inner.store.close_agent(id, Utc::now()).await?;
        self.inner
            .bus
            .publish(EventKind::AgentClosed { agent_id: id });
        Ok(())
    }

    /// Records the user's message and starts a turn, returning the message.
    /// Agents in any open state may be messaged (a `Dead` agent resumes its
    /// session); only one turn per agent runs at a time, and only one among
    /// the agents that work in place in one plain folder: while another's
    /// runs, the message is refused with `FolderBusy` and not kept.
    ///
    /// Once the agent (and its folder) is claimed, the agent environment is
    /// resolved ([`Self::agent_env`]); while it does not resolve, the message
    /// is refused with `AgentEnvUnresolved` and not kept. The turn is given
    /// its variables, and what it prints is masked.
    pub async fn send_message(
        &self,
        id: AgentId,
        text: String,
    ) -> Result<ChatMessage, ServiceError> {
        let (agent, reservation) = self.reserve_turn(id).await?;
        // Once the agent is claimed and before its environment resolves: a
        // program that cannot run keeps nothing, and the dropped reservation
        // releases the agent and its folder.
        if let Some(programs) = self.programs() {
            if let Err(unusable) = programs.runnable(agent.program).await {
                let refused = ServiceError::ProgramUnavailable(unusable.for_message());
                self.log_refusal(id, &refused);
                return Err(refused);
            }
            self.inner
                .program_refusal_warned
                .store(false, Ordering::Relaxed);
        }
        let env = match self.agent_env(agent.program).await {
            Ok(env) => env,
            Err(e) => {
                self.log_refusal(id, &e);
                return Err(e);
            }
        };
        self.start_turn(id, text, env, reservation).await
    }

    /// `send_message` with an environment resolved already: an intent's
    /// start resolves it once, before it makes anything, and gives it to its
    /// agent's first message, which does not ask the source again.
    pub(crate) async fn send_message_with(
        &self,
        id: AgentId,
        text: String,
        env: AgentEnv,
    ) -> Result<ChatMessage, ServiceError> {
        let (_, reservation) = self.reserve_turn(id).await?;
        self.start_turn(id, text, env, reservation).await
    }

    /// Claims open agent `id` for a turn, and the folder too for an agent
    /// that works in place; the agent it loaded comes beside the claim.
    async fn reserve_turn(&self, id: AgentId) -> Result<(Agent, Reservation), ServiceError> {
        let mut reservation = self.reserve(id, Slot::Turn)?;
        let agent = self.open_agent(id).await?;
        // An agent made while its repository had source control keeps its
        // own worktree, so only one that works in place takes the folder.
        if agent.works_in_place() {
            reservation.claim_folder(agent.repo_id)?;
        }
        Ok((agent, reservation))
    }

    /// Records the user's message and spawns its turn, given `env`.
    async fn start_turn(
        &self,
        id: AgentId,
        text: String,
        env: AgentEnv,
        reservation: Reservation,
    ) -> Result<ChatMessage, ServiceError> {
        let message = self.append(id, Role::User, &text).await?;
        // Nothing below awaits before the spawn, so a caller that stops waiting
        // cannot leave a recorded message without a turn. The task sets `Working`.
        let svc = self.clone();
        tokio::spawn(async move { svc.run_turn(id, text, env, reservation).await });
        Ok(message)
    }

    /// Logs a message refused for its environment by the failure's class and
    /// the agent, never its sentence: at `warn` for the first refusal since
    /// an environment last resolved, else at `debug`.
    fn log_refusal(&self, id: AgentId, e: &ServiceError) {
        let logged = e.logged();
        let flag = match e {
            ServiceError::ProgramUnavailable(_) => &self.inner.program_refusal_warned,
            _ => &self.inner.refusal_warned,
        };
        if flag.swap(true, Ordering::Relaxed) {
            tracing::debug!(agent_id = %id, "{logged}");
        } else {
            tracing::warn!(agent_id = %id, "{logged}");
        }
    }

    /// Number of agents with a turn in flight (state `Working` or `Quiet`).
    pub fn running_agent_count(&self) -> usize {
        self.inner
            .reserved()
            .agents
            .values()
            .filter(|slot| **slot == Slot::Turn)
            .count()
    }

    /// Whether a turn is in flight for agent `id`: from the moment
    /// `send_message` accepts the message until the turn's final state is
    /// recorded. That is state `Working` or `Quiet`, plus the instant before
    /// the turn's task records `Working`.
    pub fn turn_in_flight(&self, id: AgentId) -> bool {
        self.inner.reserved().agents.get(&id) == Some(&Slot::Turn)
    }

    /// A turn is in flight among the in-place agents of `repo`: from the
    /// moment `send_message` accepts its message until its final state is
    /// recorded, as [`Self::turn_in_flight`] says of the agent.
    pub fn folder_busy(&self, repo: RepoId) -> bool {
        self.inner.reserved().folders.contains(&repo)
    }

    /// Atomically claims `id` for `slot`, failing if it is already claimed.
    fn reserve(&self, id: AgentId, slot: Slot) -> Result<Reservation, ServiceError> {
        match self.inner.reserved().agents.entry(id) {
            Entry::Occupied(held) => Err(match held.get() {
                Slot::Turn => ServiceError::TurnInProgress,
                Slot::Closing => ServiceError::AgentClosed,
            }),
            Entry::Vacant(free) => {
                free.insert(slot);
                Ok(Reservation {
                    inner: Arc::clone(&self.inner),
                    id,
                    folder: None,
                    armed: true,
                })
            }
        }
    }

    /// Loads an agent that exists and is not closed.
    async fn open_agent(&self, id: AgentId) -> Result<Agent, ServiceError> {
        let agent = self
            .inner
            .store
            .get_agent(id)
            .await?
            .ok_or(ServiceError::AgentNotFound)?;
        if agent.closed_at.is_some() {
            return Err(ServiceError::AgentClosed);
        }
        Ok(agent)
    }

    async fn append(
        &self,
        id: AgentId,
        role: Role,
        text: &str,
    ) -> Result<ChatMessage, ServiceError> {
        let message = self.inner.store.append_message(id, role, text).await?;
        self.inner
            .bus
            .publish(EventKind::MessageAppended(message.clone()));
        Ok(message)
    }

    /// Persists `state` and returns the updated agent, without publishing.
    async fn persist_state(&self, id: AgentId, state: AgentState) -> Result<Agent, ServiceError> {
        self.inner.store.update_agent_state(id, state).await?;
        self.inner
            .store
            .get_agent(id)
            .await?
            .ok_or(ServiceError::AgentNotFound)
    }

    async fn set_state(&self, id: AgentId, state: AgentState) -> Result<(), ServiceError> {
        let agent = self.persist_state(id, state).await?;
        self.inner.bus.publish(EventKind::AgentUpdated(agent));
        Ok(())
    }

    /// Owns the turn from start to final state. Store errors and panics inside
    /// the turn are recorded as a failure, so the agent always ends `Done` or `Dead`.
    ///
    /// The turn has one [`Masker`], made from `env`: it masks the turn's
    /// stream, and each failure that does not come through it, before that
    /// is kept or logged.
    async fn run_turn(self, id: AgentId, prompt: String, env: AgentEnv, reservation: Reservation) {
        let masker = Arc::new(Masker::new(&env));
        let end = match AssertUnwindSafe(self.drive_turn(id, prompt, env, &masker))
            .catch_unwind()
            .await
        {
            Ok(Ok(end)) => end,
            Ok(Err(e)) => {
                self.abort_turn(id, &e.to_string(), &e.logged(), &masker)
                    .await
            }
            Err(panic) => {
                let cause = panic_message(&*panic);
                self.abort_turn(id, &cause, &cause, &masker).await
            }
        };
        let state = match end {
            TurnEnd::Done => AgentState::Done,
            TurnEnd::Dead => AgentState::Dead,
        };
        match self.persist_state(id, state).await {
            Ok(agent) => reservation.release_with(EventKind::AgentUpdated(agent)),
            // The reservation is still released when it drops here.
            Err(e) => tracing::error!(
                agent_id = %id,
                "could not record the end of a turn: {}",
                masker.mask_for_log(&e.logged())
            ),
        }
    }

    async fn drive_turn(
        &self,
        id: AgentId,
        prompt: String,
        env: AgentEnv,
        masker: &Arc<Masker>,
    ) -> Result<TurnEnd, ServiceError> {
        self.set_state(id, AgentState::Working).await?;
        // Read fresh: the previous turn may have recorded a new session id.
        let agent = self
            .inner
            .store
            .get_agent(id)
            .await?
            .ok_or(ServiceError::AgentNotFound)?;
        let mut session = agent.harness_session_id.clone();
        let mut recorder = TurnRecorder {
            monitor: self.limits(),
            agent_id: id,
            intent_id: agent.intent_id,
            usage_reported: false,
        };
        // Its program's model and effort, as they are now: a change of the
        // agent defaults reaches the next turn. A stored model that is not
        // a model name is no model, and is logged by its kind alone.
        let defaults = crate::intents::stored_agent_defaults(&self.inner.store).await?;
        let settings = defaults.programs.of(agent.program);
        let request = TurnRequest {
            program: agent.program,
            prompt,
            cwd: agent.worktree_path,
            resume_session_id: agent.harness_session_id,
            model: crate::harness::programs::read_model(settings.model.clone(), "a turn"),
            effort: settings.effort,
            system_prompt_append: self.inner.store.agent_system_prompt_append(id).await?,
            env,
        };
        // Everything that reads the turn's events reads them masked: the loop
        // below, and `wait_for_exit` after the turn's end.
        let mut stream = match self.inner.harness.run_turn(request).await {
            Ok(stream) => masked_events(stream, Arc::clone(masker)),
            // Before any event: the error's text, masked on its own.
            Err(e) => {
                return self
                    .record_failure(id, None, &masker.mask(&e.to_string()))
                    .await
            }
        };
        let mut reply = Reply::default();
        let mut quiet = false;
        loop {
            let next = if quiet {
                stream.next().await
            } else {
                match tokio::time::timeout(self.inner.quiet_after, stream.next()).await {
                    Ok(next) => next,
                    Err(_silent) => {
                        quiet = true;
                        self.set_state(id, AgentState::Quiet).await?;
                        continue;
                    }
                }
            };
            let Some(event) = next else {
                return self.record_failure(id, reply.take(), STREAM_ENDED).await;
            };
            if quiet {
                quiet = false;
                self.set_state(id, AgentState::Working).await?;
            }
            match event {
                HarnessEvent::SessionStarted { session_id } => {
                    self.save_session(id, &mut session, session_id).await?;
                }
                HarnessEvent::TextBlockStarted => reply.start_block(),
                HarnessEvent::AssistantText { text } => {
                    reply.push(&text);
                    self.inner
                        .bus
                        .publish(EventKind::TurnDelta { agent_id: id, text });
                }
                HarnessEvent::ToolUse { name, summary } => {
                    // The text so far came before this call.
                    self.save_reply(id, &mut reply).await?;
                    let text = if summary.is_empty() {
                        name
                    } else {
                        format!("{name}: {summary}")
                    };
                    self.append(id, Role::Tool, &text).await?;
                }
                HarnessEvent::TurnCompleted {
                    session_id,
                    is_error,
                    result_text,
                } => {
                    self.save_session(id, &mut session, session_id).await?;
                    if is_error {
                        let reason = result_text
                            .filter(|t| !t.is_empty())
                            .unwrap_or_else(|| "the turn ended with an error".into());
                        let end = self.record_failure(id, reply.take(), &reason).await?;
                        wait_for_exit(id, stream, &mut recorder).await;
                        return Ok(end);
                    }
                    self.save_reply(id, &mut reply).await?;
                    // The result repeats the final text, which normally
                    // streamed already; it is only used when nothing did.
                    if !reply.taken_any {
                        if let Some(text) = result_text.filter(|t| !t.trim().is_empty()) {
                            self.append(id, Role::Assistant, &text).await?;
                        }
                    }
                    // The reply is complete, but a process that then fails still failed.
                    return match wait_for_exit(id, stream, &mut recorder).await {
                        Some(failure) => self.record_failure(id, None, &failure).await,
                        None => Ok(TurnEnd::Done),
                    };
                }
                HarnessEvent::Failed { message } => {
                    return self.record_failure(id, reply.take(), &message).await;
                }
                HarnessEvent::Usage(usage) => recorder.usage(&usage).await,
                HarnessEvent::RateLimit(reading) => recorder.plan(&reading).await,
            }
        }
    }

    async fn save_session(
        &self,
        id: AgentId,
        current: &mut Option<String>,
        session_id: String,
    ) -> Result<(), ServiceError> {
        if session_id.is_empty() || current.as_deref() == Some(session_id.as_str()) {
            return Ok(());
        }
        self.inner
            .store
            .set_harness_session(id, &session_id)
            .await?;
        *current = Some(session_id);
        Ok(())
    }

    /// Saves the pending assistant text, if any, as its own message.
    async fn save_reply(&self, id: AgentId, reply: &mut Reply) -> Result<(), ServiceError> {
        if let Some(text) = reply.take() {
            self.append(id, Role::Assistant, &text).await?;
        }
        Ok(())
    }

    /// Keeps the text streamed but not yet saved (`partial`), then records the
    /// failure. The session id is kept.
    ///
    /// Both are masked already, each on its own (never the two joined: a
    /// failure's stderr tail is found by the harness's words, which an agent
    /// can write too); the daemon's prefix goes before `reason` after that.
    async fn record_failure(
        &self,
        id: AgentId,
        partial: Option<String>,
        reason: &str,
    ) -> Result<TurnEnd, ServiceError> {
        if let Some(partial) = partial {
            self.append(id, Role::Assistant, &partial).await?;
        }
        self.append(id, Role::Assistant, &format!("{FAILURE_PREFIX}{reason}"))
            .await?;
        Ok(TurnEnd::Dead)
    }

    /// Best-effort failure record for a turn that could not finish normally,
    /// of `cause` (an error's text, or a panic's): kept masked by name, and
    /// logged as `logged` (the error's [`ServiceError::logged`]) masked for
    /// the log, which names no variable. Each is masked on its own, before
    /// the daemon's words go before it.
    async fn abort_turn(&self, id: AgentId, cause: &str, logged: &str, masker: &Masker) -> TurnEnd {
        tracing::error!(agent_id = %id, "turn aborted: {}", masker.mask_for_log(logged));
        let reason = format!("turn aborted: {}", masker.mask(cause));
        if let Err(e) = self.record_failure(id, None, &reason).await {
            tracing::error!(
                agent_id = %id,
                "could not record turn failure: {}",
                masker.mask_for_log(&e.logged())
            );
        }
        TurnEnd::Dead
    }
}

/// Drains the rest of a completed turn's stream, bounded by [`EXIT_GRACE`], and
/// returns the first failure reported (such as a non-zero exit). The order of
/// the CLI's lines is not documented, so a usage report or a reading of the
/// plan that comes after the result is recorded too. Only the wait for the
/// next event is bounded, so a record is never cut off half saved.
async fn wait_for_exit(
    id: AgentId,
    mut stream: BoxStream<'static, HarnessEvent>,
    recorder: &mut TurnRecorder,
) -> Option<String> {
    let deadline = tokio::time::Instant::now() + EXIT_GRACE;
    let mut failure = None;
    loop {
        match tokio::time::timeout_at(deadline, stream.next()).await {
            Ok(Some(HarnessEvent::Failed { message })) => {
                failure.get_or_insert(message);
            }
            Ok(Some(HarnessEvent::Usage(usage))) => recorder.usage(&usage).await,
            Ok(Some(HarnessEvent::RateLimit(reading))) => recorder.plan(&reading).await,
            Ok(Some(_)) => {}
            Ok(None) => return failure,
            Err(_) => {
                tracing::warn!(agent_id = %id, "harness still running {EXIT_GRACE:?} after the turn; stopping it");
                return None;
            }
        }
    }
}

fn git_of(default_branch: String) -> SourceControl {
    SourceControl::Git { default_branch }
}

/// Refuses a git choice before anything is made when git cannot be run.
/// This is the only place git is looked for: asked each time, so git
/// installed meanwhile is noticed, and the answer is what `GET /v1/health`
/// reports from then on.
async fn require_git() -> Result<(), ServiceError> {
    if git::is_installed().await {
        Ok(())
    } else {
        Err(GitError::NotInstalled.into())
    }
}

/// `PathNotFound` unless `path` is a folder, for a repository with no source
/// control.
async fn require_folder(path: &Path) -> Result<(), ServiceError> {
    match tokio::fs::metadata(path).await {
        Ok(meta) if meta.is_dir() => Ok(()),
        Ok(_) => Err(GitError::PathNotFound(path.to_owned()).into()),
        Err(e)
            if matches!(
                e.kind(),
                std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
            ) =>
        {
            Err(GitError::PathNotFound(path.to_owned()).into())
        }
        Err(e) => Err(GitError::Io(e).into()),
    }
}

/// `path` made absolute with links, `.` and `..` resolved (on macOS also in
/// the letter case the disk has). The longest leading part the system can
/// resolve, it resolves. The rest is resolved as written, a `..` there
/// dropping the part before it: what does not exist cannot be a link. Two
/// spellings of one folder come out the same, also where some is missing,
/// and what is checked is what gets made.
async fn canonical(path: &Path) -> PathBuf {
    let Ok(path) = std::path::absolute(path) else {
        return path.to_owned();
    };
    let parts: Vec<Component<'_>> = path.components().collect();
    let (mut at, mut rest) = (PathBuf::new(), &parts[..]);
    for end in (1..=parts.len()).rev() {
        let leading: PathBuf = parts[..end].iter().collect();
        if let Ok(real) = tokio::fs::canonicalize(&leading).await {
            (at, rest) = (real, &parts[end..]);
            break;
        }
    }
    for part in rest {
        match part {
            Component::ParentDir => {
                at.pop();
            }
            Component::CurDir => {}
            part => at.push(part),
        }
    }
    at
}

/// Whether one of two folders is, or lies inside, the other.
fn overlaps(a: &Path, b: &Path) -> bool {
    a.starts_with(b) || b.starts_with(a)
}

/// `agent/<lowercase name, spaces as dashes>-<first 8 hex digits of the id>`.
fn agent_branch(name: &str, id: AgentId) -> String {
    let slug = name.to_lowercase().replace(' ', "-");
    let hex = id.0.simple().to_string();
    format!("agent/{slug}-{}", &hex[..8])
}

fn panic_message(payload: &(dyn Any + Send)) -> String {
    if let Some(s) = payload.downcast_ref::<&str>() {
        format!("panic: {s}")
    } else if let Some(s) = payload.downcast_ref::<String>() {
        format!("panic: {s}")
    } else {
        "panic".into()
    }
}

#[cfg(all(test, feature = "test-util"))]
mod tests {
    use std::os::unix::fs::PermissionsExt;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicUsize, Ordering as AtomicOrdering};

    use async_trait::async_trait;
    use chrono::{DateTime, FixedOffset};
    use futures::stream::{self, BoxStream, StreamExt};
    use smithagents_core::agent::{AddSourceControl, AgentState, Role};
    use smithagents_core::event::{Event, EventKind};
    use smithagents_core::feedback::FeedbackOrigin;
    use smithagents_core::intent::{
        Content, Intent, IntentKind, IntentState, IntentVersion, Phase, Seed, SeedSource,
        VersionAuthor,
    };
    use smithagents_core::limits::{PlanStatus, PlanWindow, RateLimitReading, TurnUsage};
    use smithagents_core::palette::palette;
    use smithagents_plugin_host::Secret;
    use tempfile::TempDir;
    use tokio::sync::broadcast;

    use super::*;
    use crate::harness::claude::ClaudeCodeHarness;
    use crate::harness::fake::FakeHarness;
    use crate::harness::run::STDERR_TAIL;
    use crate::harness::{
        HarnessError, HarnessEvent, StructuredRequest, StructuredResult, TurnRequest,
    };
    use crate::limits::{FixedClock, LimitsMonitor, ScriptedProbe, WallClock};
    use crate::secrets::AgentEnvSource;
    use crate::store::{RunKind, RunUsageRow};
    use crate::test_log::Log;

    /// A `quiet_after` long enough that no test without a delay ever goes quiet.
    const NEVER_QUIET: Duration = Duration::from_secs(60);
    const TURN_TIMEOUT: Duration = Duration::from_secs(10);

    struct Fx {
        svc: AgentService,
        store: Store,
        bus: EventBus,
        harness: FakeHarness,
        paths: Paths,
        repo: Repo,
        repo_dir: PathBuf,
        tmp: TempDir,
        /// The clock of the limits monitor connected to `svc`.
        clock: Arc<FixedClock>,
    }

    impl Fx {
        async fn messages(&self, id: AgentId) -> Vec<(Role, String)> {
            self.store
                .list_messages(id, 0, 1000)
                .await
                .unwrap()
                .into_iter()
                .map(|m| (m.role, m.text))
                .collect()
        }

        async fn agent(&self, id: AgentId) -> Agent {
            self.store.get_agent(id).await.unwrap().unwrap()
        }

        fn live(&self) -> broadcast::Receiver<Event> {
            self.bus.subscribe(None).unwrap().live
        }
    }

    /// Runs git with a fixed identity and locale, independent of user config.
    fn git(cwd: &Path, args: &[&str]) -> String {
        let out = std::process::Command::new("git")
            .args([
                "-c",
                "user.name=Test",
                "-c",
                "user.email=test@example.com",
                "-c",
                "commit.gpgsign=false",
            ])
            .args(args)
            .current_dir(cwd)
            .env("LC_ALL", "C")
            .env("LANGUAGE", "C")
            .env_remove("GIT_DIR")
            .env_remove("GIT_WORK_TREE")
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "git {args:?} failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    }

    async fn fixture_with(harness: FakeHarness, quiet_after: Duration) -> Fx {
        let tmp = TempDir::new().unwrap();
        let repo_dir = tmp.path().join("my-repo");
        std::fs::create_dir(&repo_dir).unwrap();
        git(&repo_dir, &["init", "-b", "main"]);
        git(&repo_dir, &["commit", "--allow-empty", "-m", "init"]);
        let store = Store::open_in_memory().await.unwrap();
        let bus = EventBus::new(1024);
        let paths = Paths {
            home: tmp.path().join("home"),
        };
        let svc = AgentService::new(
            store.clone(),
            bus.clone(),
            Arc::new(harness.clone()),
            paths.clone(),
            quiet_after,
        );
        let clock = Arc::new(FixedClock::new(
            t("2026-11-28T15:04:05Z"),
            FixedOffset::west_opt(5 * 3600).unwrap(),
        ));
        svc.set_limits(LimitsMonitor::new(
            store.clone(),
            bus.clone(),
            paths.home.clone(),
            Arc::new(ScriptedProbe::plenty()),
            clock.clone(),
        ));
        let repo = svc
            .add_repo(&repo_dir, AddSourceControl::Git)
            .await
            .unwrap();
        Fx {
            svc,
            store,
            bus,
            harness,
            paths,
            repo,
            repo_dir,
            tmp,
            clock,
        }
    }

    fn t(rfc3339: &str) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339(rfc3339)
            .unwrap()
            .with_timezone(&Utc)
    }

    async fn fixture(turns: Vec<Vec<HarnessEvent>>) -> Fx {
        fixture_with(FakeHarness::scripted(turns), NEVER_QUIET).await
    }

    fn started(session_id: &str) -> HarnessEvent {
        HarnessEvent::SessionStarted {
            session_id: session_id.into(),
        }
    }

    fn text(t: &str) -> HarnessEvent {
        HarnessEvent::AssistantText { text: t.into() }
    }

    fn completed(session_id: &str, result: Option<&str>) -> HarnessEvent {
        HarnessEvent::TurnCompleted {
            session_id: session_id.into(),
            is_error: false,
            result_text: result.map(Into::into),
        }
    }

    fn failed(message: &str) -> HarnessEvent {
        HarnessEvent::Failed {
            message: message.into(),
        }
    }

    /// One readable line per event, so whole sequences can be compared.
    fn describe(kind: &EventKind) -> String {
        match kind {
            EventKind::AgentCreated(a) => format!("created {}", a.name),
            EventKind::AgentUpdated(a) => format!("state {:?}", a.state),
            EventKind::AgentClosed { .. } => "closed".into(),
            EventKind::MessageAppended(m) => format!("{:?}: {}", m.role, m.text),
            EventKind::TurnDelta { text, .. } => format!("delta {text}"),
            other => format!("{other:?}"),
        }
    }

    fn describe_all(kinds: &[EventKind]) -> Vec<String> {
        kinds.iter().map(describe).collect()
    }

    /// Receives events until `pred` matches one; returns everything seen, in order.
    async fn recv_until(
        rx: &mut broadcast::Receiver<Event>,
        mut pred: impl FnMut(&EventKind) -> bool,
    ) -> Vec<EventKind> {
        tokio::time::timeout(TURN_TIMEOUT, async {
            let mut seen = Vec::new();
            loop {
                let kind = rx.recv().await.expect("bus closed or lagged").kind;
                let done = pred(&kind);
                seen.push(kind);
                if done {
                    return seen;
                }
            }
        })
        .await
        .expect("expected event did not arrive in time")
    }

    /// Receives events until agent `id` reaches `Done` or `Dead`.
    async fn until_turn_ends(rx: &mut broadcast::Receiver<Event>, id: AgentId) -> Vec<EventKind> {
        recv_until(rx, |k| {
            matches!(k, EventKind::AgentUpdated(a)
                if a.id == id && matches!(a.state, AgentState::Done | AgentState::Dead))
        })
        .await
    }

    /// Receives events until every agent of `ids` has reached `Done` or
    /// `Dead`, in whatever order.
    async fn until_turns_end(rx: &mut broadcast::Receiver<Event>, ids: &[AgentId]) {
        let mut running: HashSet<AgentId> = ids.iter().copied().collect();
        recv_until(rx, |k| {
            if let EventKind::AgentUpdated(a) = k {
                if matches!(a.state, AgentState::Done | AgentState::Dead) {
                    running.remove(&a.id);
                }
            }
            running.is_empty()
        })
        .await;
    }

    fn is_state(kind: &EventKind, state: AgentState) -> bool {
        matches!(kind, EventKind::AgentUpdated(a) if a.state == state)
    }

    #[tokio::test]
    async fn create_agent_assigns_planet_names_in_order() {
        let fx = fixture(vec![]).await;
        let mut names = Vec::new();
        for _ in 0..3 {
            names.push(fx.svc.create_agent(fx.repo.id).await.unwrap().name);
        }
        assert_eq!(names, ["Mercury", "Venus", "Earth"]);
    }

    #[tokio::test]
    async fn create_agent_assigns_distinct_palette_colors() {
        let fx = fixture(vec![]).await;
        let mut colors = Vec::new();
        for _ in 0..3 {
            colors.push(fx.svc.create_agent(fx.repo.id).await.unwrap().color);
        }
        assert_eq!(colors, palette()[0..3]);
    }

    #[tokio::test]
    async fn closing_agent_frees_name_and_color() {
        let fx = fixture(vec![]).await;
        let mercury = fx.svc.create_agent(fx.repo.id).await.unwrap();
        fx.svc.create_agent(fx.repo.id).await.unwrap();
        let mut rx = fx.live();
        fx.svc.close_agent(mercury.id).await.unwrap();
        assert_eq!(
            rx.recv().await.unwrap().kind,
            EventKind::AgentClosed {
                agent_id: mercury.id
            }
        );
        assert!(fx.agent(mercury.id).await.closed_at.is_some());
        // The worktree is kept.
        assert!(mercury.worktree_path.is_dir());

        let next = fx.svc.create_agent(fx.repo.id).await.unwrap();
        assert_eq!(next.name, "Mercury");
        assert_eq!(next.color, palette()[0]);
        assert_ne!(next.id, mercury.id);
        assert_ne!(next.branch, mercury.branch);
    }

    #[tokio::test]
    async fn create_agent_makes_worktree_on_agent_branch() {
        let fx = fixture(vec![]).await;
        let mut rx = fx.live();
        let agent = fx.svc.create_agent(fx.repo.id).await.unwrap();

        let branch = agent.branch.as_deref().unwrap();
        let suffix = branch.strip_prefix("agent/mercury-").unwrap();
        assert_eq!(suffix, &agent.id.0.simple().to_string()[..8]);
        assert!(agent.worktree_path.is_dir());
        assert!(agent
            .worktree_path
            .starts_with(fx.paths.repo_worktrees_dir(&fx.repo)));
        assert_eq!(
            git(&agent.worktree_path, &["rev-parse", "--abbrev-ref", "HEAD"]),
            branch
        );
        // The user's checkout is untouched.
        assert_eq!(
            git(&fx.repo_dir, &["rev-parse", "--abbrev-ref", "HEAD"]),
            "main"
        );
        assert_eq!(agent.state, AgentState::Idle);
        assert_eq!(agent.harness_session_id, None);
        assert_eq!(fx.agent(agent.id).await, agent);
        assert_eq!(
            rx.recv().await.unwrap().kind,
            EventKind::AgentCreated(agent)
        );
    }

    #[tokio::test]
    async fn create_agent_with_saves_branch_intent_and_append() {
        let fx = fixture(vec![]).await;
        let intent_id = IntentId::new();
        let agent = fx
            .svc
            .create_agent_with(
                fx.repo.id,
                CreateAgentOptions {
                    branch: Some(git::branch_name_for_intent("fix-it")),
                    intent_id: Some(intent_id),
                    system_prompt_append: Some("do the thing".into()),
                    base: None,
                    program: AgentProgram::ClaudeCode,
                },
            )
            .await
            .unwrap();
        assert_eq!(agent.branch.as_deref(), Some("intent/fix-it"));
        assert_eq!(agent.intent_id, Some(intent_id));
        assert_eq!(fx.agent(agent.id).await, agent);
        assert_eq!(
            git(&agent.worktree_path, &["rev-parse", "--abbrev-ref", "HEAD"]),
            "intent/fix-it"
        );
        assert_eq!(
            fx.store
                .agent_system_prompt_append(agent.id)
                .await
                .unwrap()
                .as_deref(),
            Some("do the thing")
        );
    }

    #[tokio::test]
    async fn every_turn_passes_the_saved_system_prompt_append() {
        let fx = fixture(vec![
            vec![started("s1"), completed("s1", Some("one"))],
            vec![completed("s1", Some("two"))],
        ])
        .await;
        let agent = fx
            .svc
            .create_agent_with(
                fx.repo.id,
                CreateAgentOptions {
                    system_prompt_append: Some("rules".into()),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        let mut rx = fx.live();
        fx.svc.send_message(agent.id, "a".into()).await.unwrap();
        until_turn_ends(&mut rx, agent.id).await;
        fx.svc.send_message(agent.id, "b".into()).await.unwrap();
        until_turn_ends(&mut rx, agent.id).await;
        let reqs = fx.harness.requests();
        assert_eq!(reqs.len(), 2);
        assert_eq!(reqs[0].system_prompt_append.as_deref(), Some("rules"));
        assert_eq!(reqs[1].system_prompt_append.as_deref(), Some("rules"));
        assert_eq!(reqs[1].resume_session_id.as_deref(), Some("s1"));
    }

    #[tokio::test]
    async fn a_turn_s_request_carries_its_agent_s_program() {
        let fx = fixture(vec![
            vec![completed("s1", Some("one"))],
            vec![completed("s2", Some("two"))],
        ])
        .await;
        let claude = fx.svc.create_agent(fx.repo.id).await.unwrap();
        let codex = fx
            .svc
            .create_agent_with(
                fx.repo.id,
                CreateAgentOptions {
                    program: AgentProgram::Codex,
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        let mut rx = fx.live();
        fx.svc.send_message(claude.id, "a".into()).await.unwrap();
        until_turn_ends(&mut rx, claude.id).await;
        fx.svc.send_message(codex.id, "b".into()).await.unwrap();
        until_turn_ends(&mut rx, codex.id).await;
        let reqs = fx.harness.requests();
        assert_eq!(reqs[0].program, AgentProgram::ClaudeCode);
        assert_eq!(reqs[1].program, AgentProgram::Codex);
        assert_eq!(reqs[0].effort, None);
    }

    fn claude_defaults(
        model: &str,
        effort: smithagents_core::agent::Effort,
    ) -> smithagents_core::intent::AgentDefaults {
        use smithagents_core::intent::{AgentDefaults, ProgramDefaults, ProgramSettings};
        AgentDefaults {
            programs: ProgramSettings {
                claude_code: ProgramDefaults {
                    model: Some(model.into()),
                    effort: Some(effort),
                },
                ..Default::default()
            },
            ..Default::default()
        }
    }

    #[tokio::test]
    async fn a_turn_takes_its_program_s_model_and_effort_as_they_are_at_its_start() {
        use smithagents_core::agent::Effort;
        let fx = fixture(vec![
            vec![completed("s1", Some("one"))],
            vec![completed("s2", Some("two"))],
        ])
        .await;
        let agent = fx.svc.create_agent(fx.repo.id).await.unwrap();
        let mut rx = fx.live();
        fx.store
            .set_setting(
                crate::intents::AGENT_DEFAULTS_KEY,
                &claude_defaults("opus", Effort::High),
            )
            .await
            .unwrap();
        fx.svc.send_message(agent.id, "one".into()).await.unwrap();
        until_turn_ends(&mut rx, agent.id).await;
        fx.store
            .set_setting(
                crate::intents::AGENT_DEFAULTS_KEY,
                &claude_defaults("sonnet", Effort::Low),
            )
            .await
            .unwrap();
        fx.svc.send_message(agent.id, "two".into()).await.unwrap();
        until_turn_ends(&mut rx, agent.id).await;
        let seen: Vec<_> = fx
            .harness
            .requests()
            .iter()
            .map(|r| (r.model.clone(), r.effort))
            .collect();
        assert_eq!(
            seen,
            [
                (Some("opus".into()), Some(Effort::High)),
                (Some("sonnet".into()), Some(Effort::Low))
            ]
        );
    }

    #[tokio::test]
    async fn a_stored_model_that_is_not_a_model_name_is_no_model_for_a_turn() {
        use smithagents_core::agent::Effort;
        let fx = fixture(vec![vec![completed("s1", Some("one"))]]).await;
        let agent = fx.svc.create_agent(fx.repo.id).await.unwrap();
        let mut rx = fx.live();
        fx.store
            .set_setting(
                crate::intents::AGENT_DEFAULTS_KEY,
                &claude_defaults("--dangerous flag", Effort::Low),
            )
            .await
            .unwrap();
        let (log, _capturing) = Log::capture();
        fx.svc.send_message(agent.id, "one".into()).await.unwrap();
        until_turn_ends(&mut rx, agent.id).await;
        let reqs = fx.harness.requests();
        assert_eq!(reqs[0].model, None);
        assert_eq!(reqs[0].effort, Some(Effort::Low));
        // The log says it by kind alone: the capture is proved by finding the
        // line before anything is said of its content.
        assert_eq!(
            log.lines("a model that is not a model name was left out of a turn's request")
                .len(),
            1
        );
        assert!(log.lines("dangerous").is_empty());
    }

    #[tokio::test]
    async fn a_stored_model_that_is_not_a_model_name_warns_once_until_it_changes() {
        use smithagents_core::agent::Effort;
        let fx = fixture(vec![
            vec![completed("s1", Some("one"))],
            vec![completed("s1", Some("two"))],
            vec![completed("s1", Some("three"))],
        ])
        .await;
        let agent = fx.svc.create_agent(fx.repo.id).await.unwrap();
        let (log, _capturing) = Log::capture();
        let warned = |log: &Log| {
            log.lines("a model that is not a model name was left out of a turn's request")
                .iter()
                .filter(|line| line.contains("WARN"))
                .count()
        };
        for (stored, text, warns) in [
            ("--first flag", "one", 1),
            ("--first flag", "two", 1),
            ("--second flag", "three", 2),
        ] {
            fx.store
                .set_setting(
                    crate::intents::AGENT_DEFAULTS_KEY,
                    &claude_defaults(stored, Effort::Low),
                )
                .await
                .unwrap();
            run_one_turn(&fx, &fx.svc, agent.id).await;
            assert_eq!(warned(&log), warns, "after the turn {text}");
        }
        assert!(log.lines("flag").is_empty(), "the value was logged");
    }

    #[tokio::test]
    async fn existing_branch_is_branch_exists_and_leaves_nothing_behind() {
        let fx = fixture(vec![]).await;
        git(&fx.repo_dir, &["branch", "intent/taken"]);
        let err = fx
            .svc
            .create_agent_with(
                fx.repo.id,
                CreateAgentOptions {
                    branch: Some("intent/taken".into()),
                    intent_id: Some(IntentId::new()),
                    system_prompt_append: Some("x".into()),
                    base: None,
                    program: AgentProgram::ClaudeCode,
                },
            )
            .await
            .unwrap_err();
        assert!(matches!(err, ServiceError::Git(GitError::BranchExists(b)) if b == "intent/taken"));
        assert!(fx.store.list_agents(true).await.unwrap().is_empty());
        assert!(!fx
            .paths
            .repo_worktrees_dir(&fx.repo)
            .join("intent-taken")
            .exists());
    }

    #[tokio::test]
    async fn a_plain_folder_is_added_as_it_is() {
        let fx = fixture(vec![]).await;
        // `notes/` is not a repository.
        let notes_dir = fx.tmp.path().join("notes");
        std::fs::create_dir(&notes_dir).unwrap();
        let notes = fx
            .svc
            .add_repo(&notes_dir, AddSourceControl::None)
            .await
            .unwrap();
        assert_eq!(notes.source_control, None);
        assert_eq!(notes.path, std::fs::canonicalize(&notes_dir).unwrap());
        assert_eq!(fx.store.get_repo(notes.id).await.unwrap(), Some(notes));

        // A folder inside a git repository that is not one of the
        // daemon's keeps its own path: no root is looked for above it.
        let other = fx.tmp.path().join("other-repo");
        std::fs::create_dir(&other).unwrap();
        git(&other, &["init", "-b", "main"]);
        let docs = other.join("docs");
        std::fs::create_dir(&docs).unwrap();
        let inside = fx
            .svc
            .add_repo(&docs, AddSourceControl::None)
            .await
            .unwrap();
        assert_eq!(
            (inside.path, inside.source_control),
            (std::fs::canonicalize(&docs).unwrap(), None)
        );

        let gone = fx
            .svc
            .add_repo(&fx.tmp.path().join("nowhere"), AddSourceControl::None)
            .await
            .unwrap_err();
        assert!(
            matches!(gone, ServiceError::Git(GitError::PathNotFound(_))),
            "{gone:?}"
        );
        let file = fx.tmp.path().join("a-file");
        std::fs::write(&file, "not a folder").unwrap();
        let err = fx
            .svc
            .add_repo(&file, AddSourceControl::None)
            .await
            .unwrap_err();
        assert!(
            matches!(err, ServiceError::Git(GitError::PathNotFound(_))),
            "{err:?}"
        );
    }

    #[tokio::test]
    async fn a_new_git_repository_needs_an_empty_folder() {
        let fx = fixture(vec![]).await;
        let full = fx.tmp.path().join("full");
        std::fs::create_dir(&full).unwrap();
        std::fs::write(full.join("notes.txt"), "keep me").unwrap();
        let err = fx
            .svc
            .add_repo(&full, AddSourceControl::NewGit)
            .await
            .unwrap_err();
        assert!(
            matches!(err, ServiceError::Git(GitError::FolderNotEmpty(_))),
            "{err:?}"
        );
        assert_eq!(
            std::fs::read_to_string(full.join("notes.txt")).unwrap(),
            "keep me"
        );
        assert!(!full.join(".git").exists());

        // The same folder reached through `..` after a folder that does not
        // exist: nothing is made, not even the missing folder.
        let missing = fx.tmp.path().join("missing");
        let err = fx
            .svc
            .add_repo(&missing.join("..").join("full"), AddSourceControl::NewGit)
            .await
            .unwrap_err();
        assert!(
            matches!(err, ServiceError::Git(GitError::FolderNotEmpty(_))),
            "{err:?}"
        );
        assert!(!full.join(".git").exists());
        assert!(!missing.exists());
        assert_eq!(fx.store.list_repos().await.unwrap(), vec![fx.repo.clone()]);
    }

    #[tokio::test]
    async fn a_plain_folder_may_not_overlap_another_repository() {
        let fx = fixture(vec![]).await;
        // x/ is a plain repository; every folder below exists.
        let x = fx.tmp.path().join("x");
        std::fs::create_dir_all(x.join("sub")).unwrap();
        fx.svc.add_repo(&x, AddSourceControl::None).await.unwrap();
        std::fs::create_dir_all(fx.paths.home.join("worktrees")).unwrap();
        std::fs::create_dir_all(fx.repo_dir.join("docs")).unwrap();
        let with_slash = PathBuf::from(format!("{}/", x.display()));

        let missing = fx.tmp.path().join("missing");
        #[allow(unused_mut)]
        let mut refused = vec![
            x.join("sub"),
            x.parent().unwrap().to_owned(),
            x.join("sub").join(".."),
            missing.join("..").join("x"),
            with_slash,
            fx.paths.home.clone(),
            fx.paths.home.join("worktrees"),
            fx.repo_dir.join("docs"),
        ];
        #[cfg(unix)]
        {
            let link_to_x = fx.tmp.path().join("link-to-x");
            std::os::unix::fs::symlink(&x, &link_to_x).unwrap();
            refused.push(link_to_x);
        }
        for path in refused {
            let err = fx
                .svc
                .add_repo(&path, AddSourceControl::None)
                .await
                .unwrap_err();
            assert!(
                matches!(
                    err,
                    ServiceError::RepoOverlaps | ServiceError::Store(StoreError::DuplicateRepoPath)
                ),
                "{path:?}: {err:?}"
            );
        }
        // Where the disk ignores letter case, the upper-cased path of x/
        // names the same folder, and that spelling is refused too.
        let upper = fx.tmp.path().join("X");
        if upper.is_dir() {
            let err = fx
                .svc
                .add_repo(&upper, AddSourceControl::None)
                .await
                .unwrap_err();
            assert!(
                matches!(
                    err,
                    ServiceError::RepoOverlaps | ServiceError::Store(StoreError::DuplicateRepoPath)
                ),
                "{err:?}"
            );
        }

        // A git repository may not lie inside the plain folder either, and a
        // new one there is refused before anything is made.
        let inner = x.join("inner");
        std::fs::create_dir(&inner).unwrap();
        git(&inner, &["init", "-b", "main"]);
        git(&inner, &["commit", "--allow-empty", "-m", "init"]);
        let err = fx
            .svc
            .add_repo(&inner, AddSourceControl::Git)
            .await
            .unwrap_err();
        assert!(matches!(err, ServiceError::RepoOverlaps), "{err:?}");
        let fresh = x.join("fresh");
        let err = fx
            .svc
            .add_repo(&fresh, AddSourceControl::NewGit)
            .await
            .unwrap_err();
        assert!(matches!(err, ServiceError::RepoOverlaps), "{err:?}");
        assert!(!fresh.exists());
        // Nor through `..` after a folder that does not exist: git never
        // runs in the plain folder.
        let err = fx
            .svc
            .add_repo(&missing.join("..").join("x"), AddSourceControl::NewGit)
            .await
            .unwrap_err();
        assert!(
            matches!(
                err,
                ServiceError::RepoOverlaps | ServiceError::Store(StoreError::DuplicateRepoPath)
            ),
            "{err:?}"
        );
        assert!(!x.join(".git").exists());
        assert!(!missing.exists());

        // A git repository inside another git repository is still added, as
        // before; neither may then become a plain folder.
        let nested = fx.repo_dir.join("nested");
        std::fs::create_dir(&nested).unwrap();
        git(&nested, &["init", "-b", "main"]);
        git(&nested, &["commit", "--allow-empty", "-m", "init"]);
        let nested = fx
            .svc
            .add_repo(&nested, AddSourceControl::Git)
            .await
            .unwrap();
        assert_eq!(nested.default_branch(), Some("main"));
        for id in [nested.id, fx.repo.id] {
            let err = fx.svc.set_source_control(id, false).await.unwrap_err();
            assert!(matches!(err, ServiceError::RepoOverlaps), "{err:?}");
            let kept = fx.store.get_repo(id).await.unwrap().unwrap();
            assert_eq!(kept.default_branch(), Some("main"));
        }
    }

    #[tokio::test]
    async fn source_control_is_switched_only_with_no_open_agent() {
        let fx = fixture(vec![]).await;
        let agent = fx.svc.create_agent(fx.repo.id).await.unwrap();
        assert!(matches!(
            fx.svc.set_source_control(fx.repo.id, false).await,
            Err(ServiceError::RepoInUse)
        ));
        fx.svc.close_agent(agent.id).await.unwrap();
        let off = fx.svc.set_source_control(fx.repo.id, false).await.unwrap();
        assert_eq!(off.source_control, None);
        assert_eq!(fx.store.get_repo(fx.repo.id).await.unwrap(), Some(off));

        // An open agent holds the plain repository too.
        let in_place = fx.svc.create_agent(fx.repo.id).await.unwrap();
        assert!(in_place.works_in_place());
        assert!(matches!(
            fx.svc.set_source_control(fx.repo.id, true).await,
            Err(ServiceError::RepoInUse)
        ));
        fx.svc.close_agent(in_place.id).await.unwrap();
        let on = fx.svc.set_source_control(fx.repo.id, true).await.unwrap();
        assert_eq!(on.default_branch(), Some("main"));
        assert_eq!(fx.store.get_repo(fx.repo.id).await.unwrap(), Some(on));

        // The closed agent's worktree folder and branch are still there.
        assert!(agent.worktree_path.is_dir());
        assert!(branches(&fx).contains(agent.branch.as_ref().unwrap()));

        let err = fx
            .svc
            .set_source_control(RepoId::new(), true)
            .await
            .unwrap_err();
        assert!(matches!(err, ServiceError::RepoNotFound), "{err:?}");
    }

    #[tokio::test]
    async fn a_folder_inside_a_git_repository_cannot_be_turned_into_one() {
        let fx = fixture(vec![]).await;
        // docs/ inside the fixture's repository, added as plain, is refused
        // by the overlap rule; so: a plain repository at other-repo/docs,
        // other-repo not added.
        let other = fx.tmp.path().join("other-repo");
        std::fs::create_dir(&other).unwrap();
        git(&other, &["init", "-b", "main"]);
        git(&other, &["commit", "--allow-empty", "-m", "init"]);
        let docs = other.join("docs");
        std::fs::create_dir(&docs).unwrap();
        let plain = fx
            .svc
            .add_repo(&docs, AddSourceControl::None)
            .await
            .unwrap();
        let err = fx.svc.set_source_control(plain.id, true).await.unwrap_err();
        assert!(
            matches!(err, ServiceError::Git(GitError::NotRepoRoot)),
            "{err:?}"
        );
        assert_eq!(fx.store.get_repo(plain.id).await.unwrap(), Some(plain));

        // A folder in no git repository at all is not one either.
        let loose = fx.tmp.path().join("loose");
        std::fs::create_dir(&loose).unwrap();
        let loose = fx
            .svc
            .add_repo(&loose, AddSourceControl::None)
            .await
            .unwrap();
        let err = fx.svc.set_source_control(loose.id, true).await.unwrap_err();
        assert!(
            matches!(err, ServiceError::Git(GitError::NotAGitRepo)),
            "{err:?}"
        );
    }

    /// An intent of `repo_id` in `state`, made by Feedback when `feedback`.
    fn intent_in(repo_id: RepoId, slug: &str, state: IntentState, feedback: bool) -> Intent {
        let now = Utc::now();
        Intent {
            id: IntentId::new(),
            repo_id,
            slug: slug.into(),
            state,
            phase: Phase::Review,
            seed: Seed {
                source: SeedSource::Text,
                text: "seed".into(),
                kind: None,
            },
            content: Content {
                title: slug.into(),
                kind: IntentKind::Bug,
                current_behavior: String::new(),
                questions: vec![],
                preconditions: vec![],
                criteria: vec![],
                stories: vec![],
                depends_on: vec![],
            },
            agent_id: None,
            created_at: now,
            updated_at: now,
            queued_at: None,
            sent_at: None,
            resolved_at: None,
            last_start_error: None,
            base_branch: feedback.then(|| format!("feedback/{slug}")),
            origin: feedback.then(|| {
                FeedbackOrigin {
                    folder: format!("docs/issues/{slug}"),
                    branch: format!("feedback/{slug}"),
                    commit: "0".repeat(40),
                    idea: None,
                }
                .into()
            }),
            program: None,
        }
    }

    async fn insert_intent(store: &Store, intent: &Intent) {
        let first = IntentVersion {
            intent_id: intent.id,
            version: 1,
            author: VersionAuthor::Seed,
            content: intent.content.clone(),
            at: intent.created_at,
        };
        store.insert_intent(intent, &first).await.unwrap();
    }

    #[tokio::test]
    async fn source_control_stays_on_while_a_feedback_intent_is_unresolved() {
        let fx = fixture(vec![]).await;
        // An intent the user wrote does not hold it; one Feedback made does.
        let own = intent_in(fx.repo.id, "own", IntentState::Queued, false);
        insert_intent(&fx.store, &own).await;
        let mut fed = intent_in(fx.repo.id, "fed", IntentState::Complete, true);
        insert_intent(&fx.store, &fed).await;
        assert!(matches!(
            fx.svc.set_source_control(fx.repo.id, false).await,
            Err(ServiceError::FeedbackIntentsOpen)
        ));
        assert!(!fx
            .store
            .get_repo(fx.repo.id)
            .await
            .unwrap()
            .unwrap()
            .is_plain());

        fed.state = IntentState::Resolved;
        fed.resolved_at = Some(Utc::now());
        fx.store.save_intent(&fed).await.unwrap();
        let off = fx.svc.set_source_control(fx.repo.id, false).await.unwrap();
        assert_eq!(off.source_control, None);
    }

    #[tokio::test]
    async fn an_intent_from_a_record_does_not_hold_source_control_on() {
        use smithagents_core::intent::IntentOrigin;
        use smithagents_core::plugin::RecordRef;

        let fx = fixture(vec![]).await;
        // Nothing of a record is on a branch of the repository.
        let mut from_record = intent_in(fx.repo.id, "record", IntentState::Complete, false);
        from_record.origin = Some(IntentOrigin::Record(RecordRef {
            plugin_id: "github".into(),
            resource: "issue".into(),
            id: "github.com/octo/alpha#7".into(),
        }));
        insert_intent(&fx.store, &from_record).await;

        let off = fx.svc.set_source_control(fx.repo.id, false).await.unwrap();

        assert_eq!(off.source_control, None);
        assert!(fx
            .store
            .get_repo(fx.repo.id)
            .await
            .unwrap()
            .unwrap()
            .is_plain());
    }

    #[test]
    fn the_refusals_of_adding_and_switching_have_codes_of_their_own() {
        use StatusCode as S;
        let code = |e: ServiceError| e.status_and_code();
        let git = |e: GitError| ServiceError::Git(e).status_and_code();
        assert_eq!(code(ServiceError::RepoInUse), (S::CONFLICT, "repo_in_use"));
        assert_eq!(
            code(ServiceError::RepoOverlaps),
            (S::CONFLICT, "repo_overlaps")
        );
        assert_eq!(
            code(ServiceError::FeedbackIntentsOpen),
            (S::CONFLICT, "repo_has_feedback_intents")
        );
        assert_eq!(
            git(GitError::NotInstalled),
            (S::BAD_REQUEST, "git_not_installed")
        );
        assert_eq!(
            git(GitError::IdentityMissing),
            (S::BAD_REQUEST, "git_identity_missing")
        );
        assert_eq!(
            git(GitError::FolderNotEmpty("/src/full".into())),
            (S::CONFLICT, "folder_not_empty")
        );
        assert_eq!(
            git(GitError::NotRepoRoot),
            (S::BAD_REQUEST, "not_repo_root")
        );
    }

    /// The local branches of the fixture's repository, sorted.
    fn branches(fx: &Fx) -> Vec<String> {
        git(
            &fx.repo_dir,
            &["for-each-ref", "--format=%(refname:short)", "refs/heads"],
        )
        .lines()
        .map(str::to_owned)
        .collect()
    }

    #[tokio::test]
    async fn an_agent_that_cannot_be_saved_leaves_no_worktree_and_no_branch() {
        let fx = fixture(vec![]).await;
        let opts = || CreateAgentOptions {
            branch: Some("intent/unsaved".into()),
            intent_id: Some(IntentId::new()),
            system_prompt_append: Some("x".into()),
            base: None,
            program: AgentProgram::ClaudeCode,
        };
        fx.store.refuse_new_agents(true).await;

        // A branch that was asked for, and one the daemon names itself.
        let err = fx
            .svc
            .create_agent_with(fx.repo.id, opts())
            .await
            .unwrap_err();
        assert!(matches!(err, ServiceError::Store(_)), "{err:?}");
        let err = fx.svc.create_agent(fx.repo.id).await.unwrap_err();
        assert!(matches!(err, ServiceError::Store(_)), "{err:?}");

        assert_eq!(
            branches(&fx),
            ["main"],
            "only the user's own branch is left"
        );
        let worktrees = git(&fx.repo_dir, &["worktree", "list", "--porcelain"]);
        assert_eq!(worktrees.matches("worktree ").count(), 1, "{worktrees}");
        let folder = fx.paths.repo_worktrees_dir(&fx.repo);
        assert!(!folder.join("intent-unsaved").exists());
        assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 0);
        assert!(fx.store.list_agents(true).await.unwrap().is_empty());

        // So the same branch is free for the next try.
        fx.store.refuse_new_agents(false).await;
        let agent = fx.svc.create_agent_with(fx.repo.id, opts()).await.unwrap();
        assert_eq!(agent.branch.as_deref(), Some("intent/unsaved"));
        assert_eq!(branches(&fx), ["intent/unsaved", "main"]);
    }

    #[tokio::test]
    async fn an_unsaved_agents_branch_is_kept_once_it_holds_work() {
        // Only a branch with nothing of its own is deleted: one that moved
        // on has commits nothing else may hold.
        let fx = fixture(vec![]).await;
        git(&fx.repo_dir, &["branch", "moved-on"]);
        git(&fx.repo_dir, &["checkout", "-q", "moved-on"]);
        git(&fx.repo_dir, &["commit", "--allow-empty", "-m", "work"]);
        git(&fx.repo_dir, &["checkout", "-q", "main"]);

        let made_from = |branch: &'static str, base: &'static str| {
            let repo = fx.repo_dir.clone();
            async move {
                git::delete_branch_made_from(&repo, branch, base)
                    .await
                    .unwrap()
            }
        };

        assert!(!made_from("moved-on", "main").await, "it has a commit");
        assert!(!made_from("moved-on", "no-such-base").await, "no base");
        assert!(!made_from("no-such-branch", "main").await, "no branch");
        assert_eq!(branches(&fx), ["main", "moved-on"]);

        git(&fx.repo_dir, &["branch", "untouched"]);
        assert!(made_from("untouched", "refs/heads/main").await);
        assert_eq!(branches(&fx), ["main", "moved-on"]);

        // The base gaining a commit since does not make the branch's own:
        // everything on it is still on the base.
        git(&fx.repo_dir, &["branch", "left-behind"]);
        git(&fx.repo_dir, &["commit", "--allow-empty", "-m", "later"]);
        assert!(made_from("left-behind", "main").await);
        assert_eq!(branches(&fx), ["main", "moved-on"]);
    }

    #[test]
    fn a_taken_worktree_folder_is_a_conflict_like_a_taken_branch() {
        let taken = |e: GitError| ServiceError::Git(e).status_and_code();
        assert_eq!(
            taken(GitError::WorktreeExists("/home/worktrees/app/a-b".into())),
            (StatusCode::CONFLICT, "worktree_exists")
        );
        assert_eq!(
            taken(GitError::BranchExists("a/b".into())),
            (StatusCode::CONFLICT, "branch_exists")
        );
    }

    #[tokio::test]
    async fn two_repositories_with_the_same_folder_name_keep_their_worktrees_apart() {
        let fx = fixture(vec![]).await;
        // A second repository whose folder is also called `my-repo`.
        let other_dir = fx.tmp.path().join("elsewhere").join("my-repo");
        std::fs::create_dir_all(&other_dir).unwrap();
        git(&other_dir, &["init", "-b", "main"]);
        git(&other_dir, &["commit", "--allow-empty", "-m", "init"]);
        let other = fx
            .svc
            .add_repo(&other_dir, AddSourceControl::Git)
            .await
            .unwrap();
        let on = |branch: &str| CreateAgentOptions {
            branch: Some(branch.into()),
            ..CreateAgentOptions::default()
        };

        let first = fx
            .svc
            .create_agent_with(fx.repo.id, on("intent/same"))
            .await
            .unwrap();
        let second = fx
            .svc
            .create_agent_with(other.id, on("intent/same"))
            .await
            .unwrap();

        assert_eq!(first.branch.as_deref(), Some("intent/same"));
        assert_eq!(second.branch.as_deref(), Some("intent/same"));
        assert_ne!(first.worktree_path, second.worktree_path);
        for (agent, repo_dir) in [(&first, &fx.repo_dir), (&second, &other_dir)] {
            assert_eq!(
                git(&agent.worktree_path, &["rev-parse", "--abbrev-ref", "HEAD"]),
                "intent/same"
            );
            // The worktree belongs to its own repository.
            let listed = git(repo_dir, &["worktree", "list", "--porcelain"]);
            assert_eq!(listed.matches("worktree ").count(), 2, "{listed}");
        }
    }

    #[tokio::test]
    async fn an_agent_can_start_from_another_branch() {
        let fx = fixture(vec![]).await;
        let main_tip = git(&fx.repo_dir, &["rev-parse", "main"]);
        git(&fx.repo_dir, &["switch", "-c", "feedback/x"]);
        let folder = fx.repo_dir.join("docs/issues/x");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("issue.md"), "# Fix the zoom\n").unwrap();
        git(&fx.repo_dir, &["add", "--", "docs/issues/x/issue.md"]);
        git(
            &fx.repo_dir,
            &["commit", "-m", "docs(issues): Fix the zoom"],
        );
        git(&fx.repo_dir, &["switch", "main"]);
        // A tag of the same name on `main`: the base is read as a local branch.
        git(&fx.repo_dir, &["tag", "feedback/x", "main"]);

        let agent = fx
            .svc
            .create_agent_with(
                fx.repo.id,
                CreateAgentOptions {
                    base: Some("feedback/x".into()),
                    branch: Some("intent/y".into()),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        assert_eq!(agent.branch.as_deref(), Some("intent/y"));
        assert!(agent.worktree_path.join("docs/issues/x/issue.md").is_file());
        // Succeeds only when the base is an ancestor of the agent's branch.
        git(
            &fx.repo_dir,
            &[
                "merge-base",
                "--is-ancestor",
                "refs/heads/feedback/x",
                "intent/y",
            ],
        );
        assert_eq!(
            git(&fx.repo_dir, &["rev-parse", "--abbrev-ref", "HEAD"]),
            "main"
        );

        // Without a base the agent starts from the default branch.
        let plain = fx.svc.create_agent(fx.repo.id).await.unwrap();
        assert!(!plain.worktree_path.join("docs/issues/x").exists());
        assert_eq!(
            git(
                &fx.repo_dir,
                &["rev-parse", plain.branch.as_deref().unwrap()]
            ),
            main_tip
        );
    }

    #[tokio::test]
    async fn send_message_persists_and_streams_reply() {
        let fx = fixture(vec![vec![
            started("s1"),
            text("Hello"),
            text(", world"),
            completed("s1", Some("Hello, world")),
        ]])
        .await;
        let agent = fx.svc.create_agent(fx.repo.id).await.unwrap();
        let mut rx = fx.live();

        let user = fx.svc.send_message(agent.id, "hi".into()).await.unwrap();
        assert_eq!(
            (user.role, user.text.as_str(), user.seq),
            (Role::User, "hi", 1)
        );
        assert_eq!(user.agent_id, agent.id);

        let events = until_turn_ends(&mut rx, agent.id).await;
        assert_eq!(
            describe_all(&events),
            [
                "User: hi",
                "state Working",
                "delta Hello",
                "delta , world",
                "Assistant: Hello, world",
                "state Done",
            ]
        );
        assert!(matches!(&events[0], EventKind::MessageAppended(m) if *m == user));
        assert_eq!(
            fx.messages(agent.id).await,
            [
                (Role::User, "hi".to_string()),
                (Role::Assistant, "Hello, world".to_string())
            ]
        );
        let stored = fx.agent(agent.id).await;
        assert_eq!(stored.state, AgentState::Done);
        assert_eq!(stored.harness_session_id.as_deref(), Some("s1"));
        let reqs = fx.harness.requests();
        assert_eq!(reqs.len(), 1);
        assert_eq!(reqs[0].prompt, "hi");
        assert_eq!(reqs[0].cwd, agent.worktree_path);
        assert_eq!(reqs[0].resume_session_id, None);
        assert_eq!(fx.svc.running_agent_count(), 0);
    }

    #[tokio::test]
    async fn second_send_while_running_is_turn_in_progress() {
        let harness = FakeHarness::scripted(vec![vec![
            started("s1"),
            text("slow"),
            completed("s1", None),
        ]])
        .with_delay(Duration::from_millis(100));
        let fx = fixture_with(harness, NEVER_QUIET).await;
        let agent = fx.svc.create_agent(fx.repo.id).await.unwrap();
        let mut rx = fx.live();

        assert!(!fx.svc.turn_in_flight(agent.id));
        fx.svc.send_message(agent.id, "first".into()).await.unwrap();
        assert_eq!(fx.svc.running_agent_count(), 1);
        // In flight from the moment the message is accepted.
        assert!(fx.svc.turn_in_flight(agent.id));
        let err = fx
            .svc
            .send_message(agent.id, "second".into())
            .await
            .unwrap_err();
        assert!(matches!(err, ServiceError::TurnInProgress), "{err:?}");

        until_turn_ends(&mut rx, agent.id).await;
        assert_eq!(fx.harness.requests().len(), 1);
        assert_eq!(
            fx.messages(agent.id).await,
            [
                (Role::User, "first".to_string()),
                (Role::Assistant, "slow".to_string())
            ]
        );
        assert_eq!(fx.svc.running_agent_count(), 0);
        assert!(!fx.svc.turn_in_flight(agent.id));
    }

    #[tokio::test]
    async fn session_id_is_saved_and_reused_on_next_turn() {
        let fx = fixture(vec![
            vec![started("s1"), text("one"), completed("s1", Some("one"))],
            // No deltas: the reply falls back to the result text.
            vec![completed("s1", Some("two"))],
        ])
        .await;
        let agent = fx.svc.create_agent(fx.repo.id).await.unwrap();
        let mut rx = fx.live();

        fx.svc.send_message(agent.id, "a".into()).await.unwrap();
        until_turn_ends(&mut rx, agent.id).await;
        assert_eq!(
            fx.agent(agent.id).await.harness_session_id.as_deref(),
            Some("s1")
        );
        fx.svc.send_message(agent.id, "b".into()).await.unwrap();
        until_turn_ends(&mut rx, agent.id).await;

        let reqs = fx.harness.requests();
        assert_eq!(reqs.len(), 2);
        assert_eq!(reqs[0].resume_session_id, None);
        assert_eq!(reqs[1].resume_session_id.as_deref(), Some("s1"));
        assert_eq!(
            fx.messages(agent.id).await.last().unwrap(),
            &(Role::Assistant, "two".to_string())
        );
    }

    #[tokio::test]
    async fn harness_failure_marks_agent_dead_and_keeps_session_id() {
        let fx = fixture(vec![vec![started("s1"), text("partial"), failed("boom")]]).await;
        let agent = fx.svc.create_agent(fx.repo.id).await.unwrap();
        let mut rx = fx.live();

        fx.svc.send_message(agent.id, "go".into()).await.unwrap();
        let events = until_turn_ends(&mut rx, agent.id).await;
        assert_eq!(
            describe_all(&events),
            [
                "User: go",
                "state Working",
                "delta partial",
                "Assistant: partial",
                "Assistant: Agent process failed: boom",
                "state Dead",
            ]
        );
        let stored = fx.agent(agent.id).await;
        assert_eq!(stored.state, AgentState::Dead);
        assert_eq!(stored.harness_session_id.as_deref(), Some("s1"));
        assert_eq!(fx.messages(agent.id).await.len(), 3);
        assert_eq!(fx.svc.running_agent_count(), 0);
    }

    #[tokio::test]
    async fn stream_end_without_completion_marks_agent_dead() {
        let fx = fixture(vec![vec![started("s1"), text("half")]]).await;
        let agent = fx.svc.create_agent(fx.repo.id).await.unwrap();
        let mut rx = fx.live();

        fx.svc.send_message(agent.id, "go".into()).await.unwrap();
        until_turn_ends(&mut rx, agent.id).await;
        let stored = fx.agent(agent.id).await;
        assert_eq!(stored.state, AgentState::Dead);
        assert_eq!(stored.harness_session_id.as_deref(), Some("s1"));
        assert_eq!(
            fx.messages(agent.id).await,
            [
                (Role::User, "go".to_string()),
                (Role::Assistant, "half".to_string()),
                (
                    Role::Assistant,
                    "Agent process failed: stream ended before the turn completed".to_string()
                ),
            ]
        );
    }

    #[tokio::test]
    async fn error_result_marks_agent_dead() {
        let fx = fixture(vec![vec![
            started("s1"),
            HarnessEvent::TurnCompleted {
                session_id: "s1".into(),
                is_error: true,
                result_text: Some("Credit balance is too low".into()),
            },
        ]])
        .await;
        let agent = fx.svc.create_agent(fx.repo.id).await.unwrap();
        let mut rx = fx.live();

        fx.svc.send_message(agent.id, "go".into()).await.unwrap();
        until_turn_ends(&mut rx, agent.id).await;
        let stored = fx.agent(agent.id).await;
        assert_eq!(stored.state, AgentState::Dead);
        assert_eq!(stored.harness_session_id.as_deref(), Some("s1"));
        assert_eq!(
            fx.messages(agent.id).await.last().unwrap(),
            &(
                Role::Assistant,
                "Agent process failed: Credit balance is too low".to_string()
            )
        );
    }

    #[tokio::test]
    async fn failure_after_completed_reply_marks_agent_dead() {
        // What the Claude harness emits when the CLI prints a result, then exits non-zero.
        let fx = fixture(vec![vec![
            started("s1"),
            text("hi"),
            completed("s1", Some("hi")),
            failed("claude exited with exit status: 3"),
        ]])
        .await;
        let agent = fx.svc.create_agent(fx.repo.id).await.unwrap();
        let mut rx = fx.live();

        fx.svc.send_message(agent.id, "go".into()).await.unwrap();
        let events = until_turn_ends(&mut rx, agent.id).await;
        assert_eq!(
            describe_all(&events),
            [
                "User: go",
                "state Working",
                "delta hi",
                "Assistant: hi",
                "Assistant: Agent process failed: claude exited with exit status: 3",
                "state Dead",
            ]
        );
        assert_eq!(
            fx.agent(agent.id).await.harness_session_id.as_deref(),
            Some("s1")
        );
    }

    #[tokio::test]
    async fn dead_agent_can_be_messaged_again_and_resumes() {
        let fx = fixture(vec![
            vec![started("s1"), failed("crashed")],
            vec![started("s1"), text("back"), completed("s1", Some("back"))],
        ])
        .await;
        let agent = fx.svc.create_agent(fx.repo.id).await.unwrap();
        let mut rx = fx.live();

        fx.svc.send_message(agent.id, "one".into()).await.unwrap();
        until_turn_ends(&mut rx, agent.id).await;
        assert_eq!(fx.agent(agent.id).await.state, AgentState::Dead);

        fx.svc.send_message(agent.id, "two".into()).await.unwrap();
        let events = until_turn_ends(&mut rx, agent.id).await;
        assert_eq!(
            describe_all(&events),
            [
                "User: two",
                "state Working",
                "delta back",
                "Assistant: back",
                "state Done"
            ]
        );
        assert_eq!(fx.agent(agent.id).await.state, AgentState::Done);
        assert_eq!(
            fx.harness.requests()[1].resume_session_id.as_deref(),
            Some("s1")
        );
    }

    #[tokio::test]
    async fn silent_turn_becomes_quiet_then_working_on_next_event() {
        // Every event arrives 400ms after the previous one; quiet after 50ms.
        let harness = FakeHarness::scripted(vec![vec![text("hello"), completed("s1", None)]])
            .with_delay(Duration::from_millis(400));
        let fx = fixture_with(harness, Duration::from_millis(50)).await;
        let agent = fx.svc.create_agent(fx.repo.id).await.unwrap();
        let mut rx = fx.live();

        fx.svc.send_message(agent.id, "hi".into()).await.unwrap();
        let mut events = recv_until(&mut rx, |k| is_state(k, AgentState::Quiet)).await;
        assert_eq!(fx.agent(agent.id).await.state, AgentState::Quiet);
        assert_eq!(fx.svc.running_agent_count(), 1);

        events.extend(until_turn_ends(&mut rx, agent.id).await);
        assert_eq!(
            describe_all(&events),
            [
                "User: hi",
                "state Working",
                "state Quiet",
                "state Working",
                "delta hello",
                "state Quiet",
                "state Working",
                "Assistant: hello",
                "state Done",
            ]
        );
        assert_eq!(fx.svc.running_agent_count(), 0);
    }

    #[tokio::test]
    async fn closed_agent_rejects_messages() {
        let fx = fixture(vec![vec![completed("s1", Some("never"))]]).await;
        let agent = fx.svc.create_agent(fx.repo.id).await.unwrap();
        fx.svc.close_agent(agent.id).await.unwrap();

        let err = fx
            .svc
            .send_message(agent.id, "hello?".into())
            .await
            .unwrap_err();
        assert!(matches!(err, ServiceError::AgentClosed), "{err:?}");
        let err = fx.svc.close_agent(agent.id).await.unwrap_err();
        assert!(matches!(err, ServiceError::AgentClosed), "{err:?}");
        assert!(fx.messages(agent.id).await.is_empty());
        assert!(fx.harness.requests().is_empty());
        assert_eq!(fx.svc.running_agent_count(), 0);
    }

    #[tokio::test]
    async fn close_while_turn_running_is_turn_in_progress() {
        let harness = FakeHarness::scripted(vec![vec![started("s1"), completed("s1", Some("ok"))]])
            .with_delay(Duration::from_millis(100));
        let fx = fixture_with(harness, NEVER_QUIET).await;
        let agent = fx.svc.create_agent(fx.repo.id).await.unwrap();
        let mut rx = fx.live();

        fx.svc.send_message(agent.id, "go".into()).await.unwrap();
        let err = fx.svc.close_agent(agent.id).await.unwrap_err();
        assert!(matches!(err, ServiceError::TurnInProgress), "{err:?}");
        assert!(fx.agent(agent.id).await.closed_at.is_none());

        until_turn_ends(&mut rx, agent.id).await;
        fx.svc.close_agent(agent.id).await.unwrap();
        assert!(fx.agent(agent.id).await.closed_at.is_some());
    }

    #[tokio::test]
    async fn concurrent_creates_get_distinct_names_and_colors() {
        let fx = fixture(vec![]).await;
        let (a, b, c) = tokio::join!(
            fx.svc.create_agent(fx.repo.id),
            fx.svc.create_agent(fx.repo.id),
            fx.svc.create_agent(fx.repo.id),
        );
        let agents = [a.unwrap(), b.unwrap(), c.unwrap()];
        let mut names: Vec<_> = agents.iter().map(|a| a.name.as_str()).collect();
        names.sort_unstable();
        assert_eq!(names, ["Earth", "Mercury", "Venus"]);
        for (i, x) in agents.iter().enumerate() {
            for y in &agents[i + 1..] {
                assert_ne!(x.color, y.color);
            }
        }
    }

    #[tokio::test]
    async fn tool_use_appends_tool_message() {
        let fx = fixture(vec![vec![
            started("s1"),
            HarnessEvent::ToolUse {
                name: "Bash".into(),
                summary: "ls -la".into(),
            },
            text("listed"),
            completed("s1", Some("listed")),
        ]])
        .await;
        let agent = fx.svc.create_agent(fx.repo.id).await.unwrap();
        let mut rx = fx.live();

        fx.svc.send_message(agent.id, "ls".into()).await.unwrap();
        let events = until_turn_ends(&mut rx, agent.id).await;
        assert!(describe_all(&events).contains(&"Tool: Bash: ls -la".to_string()));
        assert_eq!(
            fx.messages(agent.id).await,
            [
                (Role::User, "ls".to_string()),
                (Role::Tool, "Bash: ls -la".to_string()),
                (Role::Assistant, "listed".to_string()),
            ]
        );
    }

    fn block() -> HarnessEvent {
        HarnessEvent::TextBlockStarted
    }

    fn tool(name: &str, summary: &str) -> HarnessEvent {
        HarnessEvent::ToolUse {
            name: name.into(),
            summary: summary.into(),
        }
    }

    #[tokio::test]
    async fn text_around_a_tool_call_is_saved_in_order() {
        let fx = fixture(vec![vec![
            started("s1"),
            block(),
            text("I'll check."),
            tool("Bash", "ls"),
            block(),
            text("Done."),
            completed("s1", Some("Done.")),
        ]])
        .await;
        let agent = fx.svc.create_agent(fx.repo.id).await.unwrap();
        let mut rx = fx.live();

        fx.svc.send_message(agent.id, "go".into()).await.unwrap();
        let events = until_turn_ends(&mut rx, agent.id).await;
        assert_eq!(
            describe_all(&events),
            [
                "User: go",
                "state Working",
                "delta I'll check.",
                "Assistant: I'll check.",
                "Tool: Bash: ls",
                "delta Done.",
                "Assistant: Done.",
                "state Done",
            ]
        );
        assert_eq!(
            fx.messages(agent.id).await,
            [
                (Role::User, "go".to_string()),
                (Role::Assistant, "I'll check.".to_string()),
                (Role::Tool, "Bash: ls".to_string()),
                (Role::Assistant, "Done.".to_string()),
            ]
        );
    }

    #[tokio::test]
    async fn separate_text_blocks_are_saved_as_paragraphs() {
        let fx = fixture(vec![vec![
            started("s1"),
            block(),
            text("One"),
            text(" more."),
            block(),
            text("Two."),
            completed("s1", Some("Two.")),
        ]])
        .await;
        let agent = fx.svc.create_agent(fx.repo.id).await.unwrap();
        let mut rx = fx.live();

        fx.svc.send_message(agent.id, "go".into()).await.unwrap();
        let events = until_turn_ends(&mut rx, agent.id).await;
        // Live deltas are passed on as they came.
        assert_eq!(
            describe_all(&events),
            [
                "User: go",
                "state Working",
                "delta One",
                "delta  more.",
                "delta Two.",
                "Assistant: One more.\n\nTwo.",
                "state Done",
            ]
        );
    }

    #[tokio::test]
    async fn result_text_is_not_saved_again_after_streamed_text() {
        // The result repeats the last text; it was already saved before the tool.
        let fx = fixture(vec![vec![
            started("s1"),
            text("Checking."),
            tool("Read", "a.txt"),
            completed("s1", Some("Checking.")),
        ]])
        .await;
        let agent = fx.svc.create_agent(fx.repo.id).await.unwrap();
        let mut rx = fx.live();

        fx.svc.send_message(agent.id, "go".into()).await.unwrap();
        until_turn_ends(&mut rx, agent.id).await;
        assert_eq!(
            fx.messages(agent.id).await,
            [
                (Role::User, "go".to_string()),
                (Role::Assistant, "Checking.".to_string()),
                (Role::Tool, "Read: a.txt".to_string()),
            ]
        );
    }

    #[tokio::test]
    async fn turn_without_any_text_saves_no_assistant_message() {
        let fx = fixture(vec![vec![started("s1"), block(), completed("s1", None)]]).await;
        let agent = fx.svc.create_agent(fx.repo.id).await.unwrap();
        let mut rx = fx.live();

        fx.svc.send_message(agent.id, "go".into()).await.unwrap();
        let events = until_turn_ends(&mut rx, agent.id).await;
        assert_eq!(
            describe_all(&events),
            ["User: go", "state Working", "state Done"]
        );
        assert_eq!(
            fx.messages(agent.id).await,
            [(Role::User, "go".to_string())]
        );
        assert_eq!(fx.agent(agent.id).await.state, AgentState::Done);
    }

    #[tokio::test]
    async fn failure_after_a_tool_keeps_text_in_order() {
        let fx = fixture(vec![vec![
            started("s1"),
            text("I'll check."),
            tool("Bash", "ls"),
            text("half"),
            failed("boom"),
        ]])
        .await;
        let agent = fx.svc.create_agent(fx.repo.id).await.unwrap();
        let mut rx = fx.live();

        fx.svc.send_message(agent.id, "go".into()).await.unwrap();
        until_turn_ends(&mut rx, agent.id).await;
        assert_eq!(
            fx.messages(agent.id).await,
            [
                (Role::User, "go".to_string()),
                (Role::Assistant, "I'll check.".to_string()),
                (Role::Tool, "Bash: ls".to_string()),
                (Role::Assistant, "half".to_string()),
                (Role::Assistant, "Agent process failed: boom".to_string()),
            ]
        );
        assert_eq!(fx.agent(agent.id).await.state, AgentState::Dead);
    }

    /// A harness whose stream panics, standing in for a bug in turn handling.
    struct PanickingHarness;

    #[async_trait]
    impl Harness for PanickingHarness {
        async fn run_turn(
            &self,
            _req: TurnRequest,
        ) -> Result<BoxStream<'static, HarnessEvent>, HarnessError> {
            Ok(stream::once(async { panic!("harness stream exploded") }).boxed())
        }

        async fn run_structured(
            &self,
            _req: StructuredRequest,
        ) -> Result<StructuredResult, HarnessError> {
            Err(HarnessError::Failed("not used".into()))
        }
    }

    #[tokio::test]
    async fn panicking_turn_marks_agent_dead_and_frees_the_agent() {
        let fx = fixture(vec![]).await;
        let svc = AgentService::new(
            fx.store.clone(),
            fx.bus.clone(),
            Arc::new(PanickingHarness),
            fx.paths.clone(),
            NEVER_QUIET,
        );
        let agent = svc.create_agent(fx.repo.id).await.unwrap();
        let mut rx = fx.live();

        svc.send_message(agent.id, "go".into()).await.unwrap();
        until_turn_ends(&mut rx, agent.id).await;
        assert_eq!(fx.agent(agent.id).await.state, AgentState::Dead);
        let (role, last) = fx.messages(agent.id).await.pop().unwrap();
        assert_eq!(role, Role::Assistant);
        assert!(
            last.starts_with("Agent process failed:") && last.contains("harness stream exploded"),
            "{last}"
        );
        assert_eq!(svc.running_agent_count(), 0);
        // The agent is not stuck: it accepts the next message.
        svc.send_message(agent.id, "again".into()).await.unwrap();
        until_turn_ends(&mut rx, agent.id).await;
    }

    #[tokio::test]
    async fn unknown_ids_are_not_found() {
        let fx = fixture(vec![]).await;
        let err = fx.svc.create_agent(RepoId::new()).await.unwrap_err();
        assert!(matches!(err, ServiceError::RepoNotFound), "{err:?}");
        let err = fx
            .svc
            .send_message(AgentId::new(), "x".into())
            .await
            .unwrap_err();
        assert!(matches!(err, ServiceError::AgentNotFound), "{err:?}");
        let err = fx.svc.close_agent(AgentId::new()).await.unwrap_err();
        assert!(matches!(err, ServiceError::AgentNotFound), "{err:?}");
        assert_eq!(fx.svc.running_agent_count(), 0);
        assert!(fx.harness.requests().is_empty());
    }

    #[tokio::test]
    async fn add_repo_validates_and_records_root() {
        let fx = fixture(vec![]).await;
        assert_eq!(fx.repo.default_branch(), Some("main"));
        assert_eq!(
            std::fs::canonicalize(&fx.repo.path).unwrap(),
            std::fs::canonicalize(&fx.repo_dir).unwrap()
        );
        assert_eq!(fx.store.list_repos().await.unwrap(), vec![fx.repo.clone()]);

        let sub = fx.repo_dir.join("sub");
        std::fs::create_dir(&sub).unwrap();
        let err = fx
            .svc
            .add_repo(&sub, AddSourceControl::Git)
            .await
            .unwrap_err();
        assert!(
            matches!(err, ServiceError::Store(StoreError::DuplicateRepoPath)),
            "{err:?}"
        );
        let plain = fx.tmp.path().join("plain");
        std::fs::create_dir(&plain).unwrap();
        let err = fx
            .svc
            .add_repo(&plain, AddSourceControl::Git)
            .await
            .unwrap_err();
        assert!(
            matches!(err, ServiceError::Git(GitError::NotAGitRepo)),
            "{err:?}"
        );
    }

    /// A plain repository at `<tmp>/<name>`, a folder added with no source
    /// control.
    async fn add_plain(fx: &Fx, name: &str) -> Repo {
        let dir = fx.tmp.path().join(name);
        std::fs::create_dir_all(&dir).unwrap();
        fx.svc.add_repo(&dir, AddSourceControl::None).await.unwrap()
    }

    /// One turn that completes, for a harness with a delay.
    fn a_turn() -> Vec<HarnessEvent> {
        vec![started("s1"), completed("s1", Some("ok"))]
    }

    #[tokio::test]
    async fn an_agent_on_a_plain_repository_works_in_the_folder_itself() {
        let fx = fixture(vec![a_turn()]).await;
        // The folder is a git repository of its own, added as a plain
        // folder: no worktree and no branch may be made in it.
        let dir = fx.tmp.path().join("notes");
        std::fs::create_dir(&dir).unwrap();
        git(&dir, &["init", "-b", "main"]);
        git(&dir, &["commit", "--allow-empty", "-m", "init"]);
        let plain = fx.svc.add_repo(&dir, AddSourceControl::None).await.unwrap();
        let untouched = |dir: &Path| {
            let heads = git(
                dir,
                &["for-each-ref", "--format=%(refname:short)", "refs/heads"],
            );
            assert_eq!(heads, "main");
            let listed = git(dir, &["worktree", "list", "--porcelain"]);
            assert_eq!(listed.matches("worktree ").count(), 1, "{listed}");
        };
        let mut rx = fx.live();

        let agent = fx.svc.create_agent(plain.id).await.unwrap();
        assert_eq!(agent.worktree_path, plain.path);
        assert_eq!(agent.branch, None);
        assert!(agent.works_in_place());
        assert_eq!(agent.state, AgentState::Idle);
        assert_eq!(fx.agent(agent.id).await, agent);
        assert_eq!(
            rx.recv().await.unwrap().kind,
            EventKind::AgentCreated(agent.clone())
        );
        assert!(!fx.paths.repo_worktrees_dir(&plain).exists());
        untouched(&dir);

        // One turn: the harness runs in the folder itself.
        fx.svc.send_message(agent.id, "go".into()).await.unwrap();
        until_turn_ends(&mut rx, agent.id).await;
        assert_eq!(fx.agent(agent.id).await.state, AgentState::Done);
        let reqs = fx.harness.requests();
        assert_eq!(reqs.len(), 1);
        assert_eq!(reqs[0].cwd, plain.path);

        // Options that name a branch or a base need source control.
        for opts in [
            CreateAgentOptions {
                branch: Some("intent/x".into()),
                ..Default::default()
            },
            CreateAgentOptions {
                base: Some("main".into()),
                ..Default::default()
            },
        ] {
            let err = fx.svc.create_agent_with(plain.id, opts).await.unwrap_err();
            assert!(matches!(err, ServiceError::NeedsSourceControl), "{err:?}");
        }
        // An agent that cannot be saved takes nothing away: the folder is
        // the user's own.
        fx.store.refuse_new_agents(true).await;
        let err = fx.svc.create_agent(plain.id).await.unwrap_err();
        assert!(matches!(err, ServiceError::Store(_)), "{err:?}");
        fx.store.refuse_new_agents(false).await;
        assert!(dir.join(".git").is_dir());
        assert_eq!(
            fx.store.list_agents(true).await.unwrap(),
            vec![fx.agent(agent.id).await]
        );
        assert!(!fx.paths.repo_worktrees_dir(&plain).exists());
        untouched(&dir);

        // A folder that is gone has no directory to work in.
        let gone = add_plain(&fx, "gone").await;
        std::fs::remove_dir(&gone.path).unwrap();
        let err = fx.svc.create_agent(gone.id).await.unwrap_err();
        assert!(
            matches!(&err, ServiceError::Git(GitError::PathNotFound(p)) if *p == gone.path),
            "{err:?}"
        );
        assert_eq!(fx.store.list_agents(true).await.unwrap().len(), 1);
    }

    #[tokio::test]
    async fn one_agent_works_in_a_plain_folder_at_a_time() {
        let harness = FakeHarness::scripted(vec![a_turn(), a_turn(), a_turn()])
            .with_delay(Duration::from_millis(500));
        let fx = fixture_with(harness, NEVER_QUIET).await;
        let plain = add_plain(&fx, "notes").await;
        let a = fx.svc.create_agent(plain.id).await.unwrap();
        let b = fx.svc.create_agent(plain.id).await.unwrap();
        let c = fx.svc.create_agent(fx.repo.id).await.unwrap();
        let mut rx = fx.live();

        assert!(!fx.svc.folder_busy(plain.id));
        fx.svc.send_message(a.id, "go".into()).await.unwrap();
        assert!(fx.svc.folder_busy(plain.id));
        // The agent's own turn is answered first.
        let err = fx.svc.send_message(a.id, "again".into()).await.unwrap_err();
        assert!(matches!(err, ServiceError::TurnInProgress), "{err:?}");

        let err = fx.svc.send_message(b.id, "go".into()).await.unwrap_err();
        assert!(matches!(err, ServiceError::FolderBusy), "{err:?}");
        assert_eq!(err.status_and_code(), (StatusCode::CONFLICT, "folder_busy"));
        assert_eq!(err.to_string(), "Another agent is working in this folder.");
        assert!(
            fx.messages(b.id).await.is_empty(),
            "the refused message is not kept"
        );
        assert!(!fx.svc.turn_in_flight(b.id));
        assert_eq!(fx.agent(b.id).await.state, AgentState::Idle);

        // Another repository is free.
        fx.svc.send_message(c.id, "go".into()).await.unwrap();
        assert!(!fx.svc.folder_busy(fx.repo.id));
        assert_eq!(fx.svc.running_agent_count(), 2);
        // A turn always ends before its folder is free.
        let err = fx.svc.close_agent(a.id).await.unwrap_err();
        assert!(matches!(err, ServiceError::TurnInProgress), "{err:?}");
        assert!(fx.svc.folder_busy(plain.id));

        until_turns_end(&mut rx, &[a.id, c.id]).await;
        assert!(!fx.svc.folder_busy(plain.id));
        fx.svc.send_message(b.id, "go".into()).await.unwrap();
        assert!(fx.svc.folder_busy(plain.id));
        until_turn_ends(&mut rx, b.id).await;
        assert!(!fx.svc.folder_busy(plain.id));
        assert_eq!(fx.harness.requests().len(), 3);
        for id in [a.id, b.id, c.id] {
            assert_eq!(fx.agent(id).await.state, AgentState::Done);
        }
        assert_eq!(
            fx.messages(b.id).await,
            [
                (Role::User, "go".to_string()),
                (Role::Assistant, "ok".to_string())
            ]
        );
    }

    /// A harness that cannot start a turn at all.
    struct UnstartableHarness;

    #[async_trait]
    impl Harness for UnstartableHarness {
        async fn run_turn(
            &self,
            _req: TurnRequest,
        ) -> Result<BoxStream<'static, HarnessEvent>, HarnessError> {
            Err(HarnessError::Failed("could not start".into()))
        }

        async fn run_structured(
            &self,
            _req: StructuredRequest,
        ) -> Result<StructuredResult, HarnessError> {
            Err(HarnessError::Failed("not used".into()))
        }
    }

    #[tokio::test]
    async fn a_reservation_dropped_with_its_folder_frees_both() {
        let fx = fixture(vec![a_turn()]).await;
        let plain = add_plain(&fx, "notes").await;
        let a = fx.svc.create_agent(plain.id).await.unwrap();
        let b = fx.svc.create_agent(plain.id).await.unwrap();
        // A turn's claim given up before the turn runs (an early return, or
        // a caller that stops waiting) is released by its `Drop`.
        let mut r = fx.svc.reserve(a.id, Slot::Turn).unwrap();
        r.claim_folder(plain.id).unwrap();
        assert!(fx.svc.folder_busy(plain.id) && fx.svc.turn_in_flight(a.id));
        drop(r);
        assert!(!fx.svc.folder_busy(plain.id), "the folder is free");
        assert!(!fx.svc.turn_in_flight(a.id), "and so is the agent");
        // Another agent of the folder can send at once.
        let mut rx = fx.live();
        fx.svc.send_message(b.id, "go".into()).await.unwrap();
        until_turn_ends(&mut rx, b.id).await;
        assert!(!fx.svc.folder_busy(plain.id));
        assert_eq!(fx.agent(b.id).await.state, AgentState::Done);
    }

    #[tokio::test]
    async fn a_turn_that_fails_frees_its_folder() {
        let fx = fixture(vec![vec![failed("boom")], a_turn()]).await;
        let plain = add_plain(&fx, "notes").await;
        let a = fx.svc.create_agent(plain.id).await.unwrap().id;
        let b = fx.svc.create_agent(plain.id).await.unwrap().id;
        // A turn that reports a failure, one whose harness cannot start, and
        // one that panics.
        let failing: [Arc<dyn Harness>; 3] = [
            Arc::new(fx.harness.clone()),
            Arc::new(UnstartableHarness),
            Arc::new(PanickingHarness),
        ];
        for harness in failing {
            let svc = AgentService::new(
                fx.store.clone(),
                fx.bus.clone(),
                harness,
                fx.paths.clone(),
                NEVER_QUIET,
            );
            let mut rx = fx.live();
            svc.send_message(a, "go".into()).await.unwrap();
            assert!(svc.folder_busy(plain.id));
            until_turn_ends(&mut rx, a).await;
            assert_eq!(fx.agent(a).await.state, AgentState::Dead);
            assert!(!svc.folder_busy(plain.id));
            svc.send_message(b, "go".into()).await.unwrap();
            until_turn_ends(&mut rx, b).await;
            assert!(!svc.folder_busy(plain.id));
        }
    }

    #[tokio::test]
    async fn two_agents_on_a_git_repository_still_work_at_once() {
        let harness =
            FakeHarness::scripted(vec![a_turn(), a_turn()]).with_delay(Duration::from_millis(200));
        let fx = fixture_with(harness, NEVER_QUIET).await;
        let a = fx.svc.create_agent(fx.repo.id).await.unwrap();
        let b = fx.svc.create_agent(fx.repo.id).await.unwrap();
        let mut rx = fx.live();

        fx.svc.send_message(a.id, "go".into()).await.unwrap();
        fx.svc.send_message(b.id, "go".into()).await.unwrap();
        assert!(fx.svc.turn_in_flight(a.id) && fx.svc.turn_in_flight(b.id));
        assert_eq!(fx.svc.running_agent_count(), 2);
        assert!(!fx.svc.folder_busy(fx.repo.id));
        until_turns_end(&mut rx, &[a.id, b.id]).await;
        for id in [a.id, b.id] {
            assert_eq!(fx.agent(id).await.state, AgentState::Done);
        }
        assert!(!fx.svc.folder_busy(fx.repo.id));
    }

    // ------------------------------------------------------------ recording

    fn usage(input_tokens: u64) -> TurnUsage {
        TurnUsage {
            input_tokens,
            output_tokens: 13,
            cache_creation_tokens: 22_678,
            cache_read_tokens: 12_067,
            cost_usd: Some(0.0920527),
        }
    }

    fn turn_row(fx: &Fx, agent: &Agent, usage: TurnUsage) -> RunUsageRow {
        RunUsageRow {
            kind: RunKind::Turn,
            agent_id: Some(agent.id),
            intent_id: agent.intent_id,
            ended_at: fx.clock.now(),
            usage,
        }
    }

    /// A `rejected` reading of the five-hour window.
    fn refused() -> RateLimitReading {
        RateLimitReading {
            status: PlanStatus::Rejected,
            window: "five_hour".into(),
            resets_at: Some(t("2026-11-28T17:40:00Z")),
            utilization: Some(1.0),
        }
    }

    /// `reading` as the store keeps it when the monitor's clock saw it.
    fn window(fx: &Fx, reading: RateLimitReading) -> PlanWindow {
        PlanWindow {
            window: reading.window,
            status: reading.status,
            utilization: reading.utilization,
            resets_at: reading.resets_at,
            seen_at: fx.clock.now(),
        }
    }

    /// Sends a message to `agent` through `svc`, waits for the end of its
    /// turn and returns the state the agent ended in.
    async fn run_one_turn(fx: &Fx, svc: &AgentService, agent: AgentId) -> AgentState {
        let mut rx = fx.live();
        svc.send_message(agent, "go".into()).await.unwrap();
        until_turn_ends(&mut rx, agent).await;
        fx.agent(agent).await.state
    }

    #[tokio::test]
    async fn a_turn_records_its_usage_and_the_plans_reading() {
        let usage = usage(2);
        let reading = RateLimitReading {
            status: PlanStatus::AllowedWarning,
            window: "five_hour".into(),
            resets_at: Some(t("2026-11-28T17:40:00Z")),
            utilization: Some(0.82),
        };
        let fx = fixture(vec![vec![
            started("s1"),
            HarnessEvent::RateLimit(reading),
            text("Hi"),
            HarnessEvent::Usage(usage),
            completed("s1", Some("Hi")),
        ]])
        .await;
        // A chat agent: started for no intent.
        let agent = fx.svc.create_agent(fx.repo.id).await.unwrap();

        assert_eq!(run_one_turn(&fx, &fx.svc, agent.id).await, AgentState::Done);
        assert_eq!(
            fx.store.run_usage_rows().await.unwrap(),
            [RunUsageRow {
                kind: RunKind::Turn,
                agent_id: Some(agent.id),
                intent_id: None,
                ended_at: fx.clock.now(),
                usage,
            }]
        );
        assert_eq!(
            fx.store.plan_windows().await.unwrap(),
            [PlanWindow {
                window: "five_hour".into(),
                status: PlanStatus::AllowedWarning,
                utilization: Some(0.82),
                resets_at: Some(t("2026-11-28T17:40:00Z")),
                seen_at: fx.clock.now(),
            }]
        );
        assert_eq!(
            fx.messages(agent.id).await.last().unwrap(),
            &(Role::Assistant, "Hi".to_string())
        );
    }

    #[tokio::test]
    async fn a_turn_that_ends_in_an_error_records_its_usage_too() {
        // The reading that follows the error result is recorded as well.
        let fx = fixture(vec![vec![
            started("s1"),
            HarnessEvent::Usage(usage(3)),
            HarnessEvent::TurnCompleted {
                session_id: "s1".into(),
                is_error: true,
                result_text: Some("The plan's limit is reached.".into()),
            },
            HarnessEvent::RateLimit(refused()),
        ]])
        .await;
        // An intent's agent: its row names the intent.
        let intent_id = IntentId::new();
        let agent = fx
            .svc
            .create_agent_with(
                fx.repo.id,
                CreateAgentOptions {
                    intent_id: Some(intent_id),
                    ..CreateAgentOptions::default()
                },
            )
            .await
            .unwrap();

        assert_eq!(run_one_turn(&fx, &fx.svc, agent.id).await, AgentState::Dead);
        let rows = fx.store.run_usage_rows().await.unwrap();
        assert_eq!(rows, [turn_row(&fx, &agent, usage(3))]);
        assert_eq!(rows[0].intent_id, Some(intent_id));
        assert_eq!(
            fx.store.plan_windows().await.unwrap(),
            [window(&fx, refused())]
        );
    }

    #[tokio::test]
    async fn a_result_without_a_session_id_still_records_its_usage_once() {
        // What the harness yields for a `result` line with no session id: its
        // usage, and no `TurnCompleted`; the stream then ends.
        let fx = fixture(vec![vec![started("s1"), HarnessEvent::Usage(usage(5))]]).await;
        let agent = fx.svc.create_agent(fx.repo.id).await.unwrap();

        assert_eq!(run_one_turn(&fx, &fx.svc, agent.id).await, AgentState::Dead);
        assert_eq!(
            fx.messages(agent.id).await.last().unwrap(),
            &(Role::Assistant, format!("{FAILURE_PREFIX}{STREAM_ENDED}"))
        );
        assert_eq!(
            fx.store.run_usage_rows().await.unwrap(),
            [turn_row(&fx, &agent, usage(5))]
        );
    }

    #[tokio::test]
    async fn a_report_after_the_result_is_recorded_and_usage_once_per_run() {
        let fx = fixture(vec![
            // The usage comes only after the result.
            vec![
                started("s1"),
                completed("s1", Some("one")),
                HarnessEvent::Usage(usage(1)),
            ],
            // A second usage report of one run is not recorded.
            vec![
                started("s1"),
                HarnessEvent::Usage(usage(2)),
                completed("s1", Some("two")),
                HarnessEvent::Usage(usage(3)),
                HarnessEvent::RateLimit(refused()),
            ],
        ])
        .await;
        let agent = fx.svc.create_agent(fx.repo.id).await.unwrap();

        for _ in 0..2 {
            assert_eq!(run_one_turn(&fx, &fx.svc, agent.id).await, AgentState::Done);
        }
        assert_eq!(
            fx.store.run_usage_rows().await.unwrap(),
            [
                turn_row(&fx, &agent, usage(1)),
                turn_row(&fx, &agent, usage(2))
            ]
        );
        assert_eq!(
            fx.store.plan_windows().await.unwrap(),
            [window(&fx, refused())]
        );
    }

    /// A turn the CLI ends with its `result` line, then a rate-limit line,
    /// written by hand.
    const RATE_LIMIT_AFTER_RESULT: &str = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/claude_stream_rate_limit_after_result.jsonl"
    );

    /// The claude harness over `tests/bin/fake-claude`, printing `fixture`.
    fn fake_claude(dir: &Path, fixture: &str) -> ClaudeCodeHarness {
        let fake = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/bin/fake-claude");
        let wrapper = dir.join("claude");
        std::fs::write(
            &wrapper,
            format!("#!/bin/sh\nexport FAKE_CLAUDE_FIXTURE='{fixture}'\nexec '{fake}' \"$@\"\n"),
        )
        .unwrap();
        std::fs::set_permissions(&wrapper, std::fs::Permissions::from_mode(0o755)).unwrap();
        ClaudeCodeHarness::new(wrapper)
    }

    #[tokio::test]
    async fn a_rate_limit_line_after_the_result_line_is_recorded() {
        let fx = fixture(vec![]).await;
        let svc = AgentService::new(
            fx.store.clone(),
            fx.bus.clone(),
            Arc::new(fake_claude(fx.tmp.path(), RATE_LIMIT_AFTER_RESULT)),
            fx.paths.clone(),
            NEVER_QUIET,
        );
        svc.set_limits(fx.svc.limits().unwrap());
        let agent = svc.create_agent(fx.repo.id).await.unwrap();

        svc.send_message(agent.id, "go".into()).await.unwrap();
        // The turn starts a process: the bound only guards against a hang,
        // however slow a loaded machine is to start one.
        let deadline = tokio::time::Instant::now() + Duration::from_secs(60);
        while svc.turn_in_flight(agent.id) {
            assert!(tokio::time::Instant::now() < deadline, "the turn hangs");
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert_eq!(fx.agent(agent.id).await.state, AgentState::Done);
        assert_eq!(
            fx.messages(agent.id).await.last().unwrap(),
            &(Role::Assistant, "Done for now.".to_string())
        );
        assert_eq!(
            fx.store.run_usage_rows().await.unwrap(),
            [turn_row(
                &fx,
                &agent,
                TurnUsage {
                    input_tokens: 4,
                    output_tokens: 9,
                    cache_creation_tokens: 120,
                    cache_read_tokens: 11_800,
                    cost_usd: Some(0.0031),
                }
            )]
        );
        assert_eq!(
            fx.store.plan_windows().await.unwrap(),
            [window(
                &fx,
                RateLimitReading {
                    status: PlanStatus::AllowedWarning,
                    window: "seven_day".into(),
                    resets_at: Some(t("2026-11-28T17:40:00Z")),
                    utilization: Some(0.91),
                }
            )]
        );
    }

    #[tokio::test]
    async fn without_a_monitor_a_turn_records_nothing() {
        let fx = fixture(vec![vec![
            started("s1"),
            HarnessEvent::RateLimit(refused()),
            HarnessEvent::Usage(usage(2)),
            completed("s1", Some("Hi")),
        ]])
        .await;
        let svc = AgentService::new(
            fx.store.clone(),
            fx.bus.clone(),
            Arc::new(fx.harness.clone()),
            fx.paths.clone(),
            NEVER_QUIET,
        );
        assert!(svc.limits().is_none());
        let agent = svc.create_agent(fx.repo.id).await.unwrap();

        assert_eq!(run_one_turn(&fx, &svc, agent.id).await, AgentState::Done);
        let rows = fx.store.run_usage_rows().await.unwrap();
        assert!(rows.is_empty(), "{rows:?}");
        let plan = fx.store.plan_windows().await.unwrap();
        assert!(plan.is_empty(), "{plan:?}");
    }

    #[tokio::test]
    async fn a_start_from_a_commit_needs_source_control() {
        let fx = fixture(vec![]).await;
        // A repository that lost its source control after its branch was
        // read: no agent may work in the folder in its place.
        let dir = fx.tmp.path().join("notes");
        std::fs::create_dir(&dir).unwrap();
        git(&dir, &["init", "-b", "main"]);
        git(&dir, &["commit", "--allow-empty", "-m", "init"]);
        let commit = git(&dir, &["rev-parse", "HEAD"]);
        let plain = fx.svc.add_repo(&dir, AddSourceControl::None).await.unwrap();
        let err = fx
            .svc
            .create_agent_at(plain.id, CreateAgentOptions::default(), Some(commit))
            .await
            .unwrap_err();
        assert!(matches!(err, ServiceError::NeedsSourceControl), "{err:?}");
        assert!(fx.store.list_agents(true).await.unwrap().is_empty());
        assert!(!fx.paths.repo_worktrees_dir(&plain).exists());
    }

    // ------------------------------------------------- the agent's environment

    /// A made-up value, and the variable that holds it.
    const VALUE: &str = "ghx-12345-5ecret";
    /// What a source says while GH_TOKEN does not resolve.
    const UNRESOLVED: &str = "the agent's environment could not be put together: GH_TOKEN (Fake \
                              Vault is not signed in). See Settings, Secrets.";
    /// What the log gives for a message refused for its environment.
    const CLASS: &str = "the agent's environment could not be put together";

    /// A source of agent environments whose answer a test switches; it
    /// counts how often it is asked. It answers no variables until switched.
    #[derive(Clone)]
    struct SwitchedEnv {
        answer: Arc<Mutex<Result<AgentEnv, String>>>,
        asked: Arc<AtomicUsize>,
    }

    impl SwitchedEnv {
        fn new() -> SwitchedEnv {
            SwitchedEnv {
                answer: Arc::new(Mutex::new(Ok(AgentEnv::default()))),
                asked: Arc::default(),
            }
        }

        fn fail(&self, sentence: &str) {
            *self.answer.lock().unwrap() = Err(sentence.into());
        }

        fn give(&self, vars: &[(&str, &str)]) {
            *self.answer.lock().unwrap() = Ok(env_of(vars));
        }

        fn asked(&self) -> usize {
            self.asked.load(AtomicOrdering::SeqCst)
        }
    }

    #[async_trait]
    impl AgentEnvSource for SwitchedEnv {
        async fn agent_env(&self) -> Result<AgentEnv, String> {
            self.asked.fetch_add(1, AtomicOrdering::SeqCst);
            self.answer.lock().unwrap().clone()
        }
    }

    fn env_of(vars: &[(&str, &str)]) -> AgentEnv {
        AgentEnv::new(
            vars.iter()
                .map(|(name, value)| ((*name).to_owned(), Secret::new(*value)))
                .collect(),
        )
    }

    /// The names of a request's environment, and the value of each.
    fn given(env: &AgentEnv) -> Vec<(String, String)> {
        env.names()
            .map(|name| {
                let value = env.get(name).map(Secret::expose).unwrap_or_default();
                (name.to_owned(), value.to_owned())
            })
            .collect()
    }

    fn given_one(name: &str, value: &str) -> Vec<(String, String)> {
        vec![(name.to_owned(), value.to_owned())]
    }

    /// The lines of `log` at `WARN` that give `CLASS` for agent `id`.
    fn refusals_warned(log: &Log, id: AgentId) -> usize {
        log.lines(CLASS)
            .iter()
            .filter(|line| line.contains("WARN") && line.contains(&id.to_string()))
            .count()
    }

    #[tokio::test]
    async fn a_message_is_refused_and_not_kept_while_a_variable_does_not_resolve() {
        let fx = fixture(vec![a_turn()]).await;
        let agent = fx.svc.create_agent(fx.repo.id).await.unwrap();
        let source = SwitchedEnv::new();
        fx.svc.set_agent_env(Arc::new(source.clone()));
        source.fail(UNRESOLVED);
        let mut rx = fx.live();

        let err = fx
            .svc
            .send_message(agent.id, "hi".into())
            .await
            .unwrap_err();
        assert!(
            matches!(&err, ServiceError::AgentEnvUnresolved(s)
                if s.contains("GH_TOKEN (Fake Vault is not signed in)")),
            "{err:?}"
        );
        assert_eq!(
            err.to_string(),
            UNRESOLVED,
            "the source's sentence, unchanged"
        );
        assert_eq!(
            err.status_and_code(),
            (StatusCode::CONFLICT, "agent_env_unresolved")
        );
        assert!(
            fx.messages(agent.id).await.is_empty(),
            "the refused message is not kept"
        );
        assert!(fx.harness.requests().is_empty());
        assert!(!fx.svc.turn_in_flight(agent.id));
        assert_eq!(fx.agent(agent.id).await.state, AgentState::Idle);
        assert!(
            matches!(rx.try_recv(), Err(broadcast::error::TryRecvError::Empty)),
            "nothing is published"
        );

        source.give(&[("GH_TOKEN", VALUE)]);
        fx.svc.send_message(agent.id, "hi".into()).await.unwrap();
        until_turn_ends(&mut rx, agent.id).await;
        let reqs = fx.harness.requests();
        assert_eq!(reqs.len(), 1);
        assert_eq!(given(&reqs[0].env), given_one("GH_TOKEN", VALUE));
        assert_eq!(
            fx.messages(agent.id).await,
            [
                (Role::User, "hi".to_string()),
                (Role::Assistant, "ok".to_string())
            ]
        );
        assert_eq!(source.asked(), 2);
    }

    /// A source that refuses unless the caller skips `CODEX_API_KEY`, as a
    /// secrets file whose command for it fails does.
    #[derive(Clone, Default)]
    struct CodexKeyFails {
        asked: Arc<AtomicUsize>,
    }

    #[async_trait]
    impl AgentEnvSource for CodexKeyFails {
        async fn agent_env(&self) -> Result<AgentEnv, String> {
            self.asked.fetch_add(1, AtomicOrdering::SeqCst);
            Err("CODEX_API_KEY (its command failed)".into())
        }

        async fn agent_env_except(
            &self,
            skip: &(dyn for<'a> Fn(&'a str) -> bool + Send + Sync),
        ) -> Result<AgentEnv, String> {
            self.asked.fetch_add(1, AtomicOrdering::SeqCst);
            if skip("CODEX_API_KEY") {
                Ok(AgentEnv::default())
            } else {
                Err("CODEX_API_KEY (its command failed)".into())
            }
        }
    }

    #[tokio::test]
    async fn another_program_s_unresolved_variable_does_not_refuse_this_agent() {
        use crate::plugins::{embedded_plugins, ManagerConfig, PluginManager};
        use smithagents_plugin_host::{CommandFinder, StaticSecrets};
        let fx = fixture(vec![a_turn()]).await;
        let bin = TempDir::new().unwrap();
        let claude = bin.path().join("claude");
        std::fs::write(
            &claude,
            "#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then echo '2.1.332 (Claude Code)'; fi\n",
        )
        .unwrap();
        std::fs::set_permissions(&claude, std::fs::Permissions::from_mode(0o755)).unwrap();
        let manager = PluginManager::start(
            fx.store.clone(),
            fx.bus.clone(),
            Arc::new(StaticSecrets(Default::default())),
            embedded_plugins(),
            ManagerConfig {
                commands: CommandFinder::new(vec![bin.path().into()]),
                ..ManagerConfig::default()
            },
        )
        .await
        .unwrap();
        fx.svc.set_programs(ProgramService::new(manager));
        fx.svc.set_agent_env(Arc::new(CodexKeyFails::default()));
        let agent = fx.svc.create_agent(fx.repo.id).await.unwrap();
        let mut rx = fx.live();
        fx.svc.send_message(agent.id, "hi".into()).await.unwrap();
        until_turn_ends(&mut rx, agent.id).await;
        assert!(fx.harness.requests()[0].env.is_empty());
    }

    #[tokio::test]
    async fn the_environment_is_asked_for_again_at_each_message() {
        let fx = fixture(vec![a_turn(), a_turn(), a_turn()]).await;
        let agent = fx.svc.create_agent(fx.repo.id).await.unwrap();
        // Without a source, a turn is given no variables.
        assert_eq!(run_one_turn(&fx, &fx.svc, agent.id).await, AgentState::Done);
        assert!(fx.harness.requests()[0].env.is_empty());

        let source = SwitchedEnv::new();
        fx.svc.set_agent_env(Arc::new(source.clone()));
        source.give(&[("GH_TOKEN", VALUE)]);
        assert_eq!(run_one_turn(&fx, &fx.svc, agent.id).await, AgentState::Done);
        // Nothing of the last turn's environment is kept for the next.
        source.give(&[("NPM_TOKEN", "npm-5ecret-other")]);
        assert_eq!(run_one_turn(&fx, &fx.svc, agent.id).await, AgentState::Done);

        let reqs = fx.harness.requests();
        assert_eq!(given(&reqs[1].env), given_one("GH_TOKEN", VALUE));
        assert_eq!(
            given(&reqs[2].env),
            given_one("NPM_TOKEN", "npm-5ecret-other")
        );
        assert_eq!(source.asked(), 2);
    }

    #[tokio::test]
    async fn the_turn_and_the_folder_are_claimed_before_the_environment_is_asked_for() {
        let harness =
            FakeHarness::scripted(vec![a_turn(), a_turn()]).with_delay(Duration::from_millis(200));
        let fx = fixture_with(harness, NEVER_QUIET).await;
        let plain = add_plain(&fx, "notes").await;
        let a = fx.svc.create_agent(plain.id).await.unwrap();
        let b = fx.svc.create_agent(plain.id).await.unwrap();
        let source = SwitchedEnv::new();
        fx.svc.set_agent_env(Arc::new(source.clone()));
        let mut rx = fx.live();

        fx.svc.send_message(a.id, "go".into()).await.unwrap();
        assert_eq!(source.asked(), 1);
        // A message refused for its turn or its folder never asks.
        let err = fx.svc.send_message(a.id, "again".into()).await.unwrap_err();
        assert!(matches!(err, ServiceError::TurnInProgress), "{err:?}");
        let err = fx.svc.send_message(b.id, "go".into()).await.unwrap_err();
        assert!(matches!(err, ServiceError::FolderBusy), "{err:?}");
        assert_eq!(source.asked(), 1);
        until_turn_ends(&mut rx, a.id).await;

        // A message refused for its environment frees the agent and the
        // folder it claimed.
        source.fail(UNRESOLVED);
        let err = fx.svc.send_message(b.id, "go".into()).await.unwrap_err();
        assert!(
            matches!(err, ServiceError::AgentEnvUnresolved(_)),
            "{err:?}"
        );
        assert_eq!(source.asked(), 2);
        assert!(!fx.svc.turn_in_flight(b.id));
        assert!(!fx.svc.folder_busy(plain.id));
        assert!(fx.messages(b.id).await.is_empty());

        source.give(&[]);
        fx.svc.send_message(a.id, "next".into()).await.unwrap();
        until_turn_ends(&mut rx, a.id).await;
        assert_eq!(fx.harness.requests().len(), 2);
    }

    #[tokio::test]
    async fn send_message_with_gives_the_turn_the_environment_it_is_handed() {
        let fx = fixture(vec![vec![
            started("s1"),
            text("the brief's ghx-12345-5ecret"),
            completed("s1", None),
        ]])
        .await;
        let agent = fx.svc.create_agent(fx.repo.id).await.unwrap();
        let source = SwitchedEnv::new();
        fx.svc.set_agent_env(Arc::new(source.clone()));
        // The source is not asked: the environment was resolved already.
        source.fail(UNRESOLVED);
        let mut rx = fx.live();

        let message = fx
            .svc
            .send_message_with(agent.id, "brief".into(), env_of(&[("GH_TOKEN", VALUE)]))
            .await
            .unwrap();
        assert_eq!((message.role, message.text.as_str()), (Role::User, "brief"));
        until_turn_ends(&mut rx, agent.id).await;
        assert_eq!(source.asked(), 0);
        assert_eq!(
            given(&fx.harness.requests()[0].env),
            given_one("GH_TOKEN", VALUE)
        );
        // Its turn is masked with what it was handed.
        assert_eq!(
            fx.messages(agent.id).await.last().unwrap(),
            &(Role::Assistant, "the brief's [GH_TOKEN]".to_string())
        );
    }

    // Review Focus 2.
    #[tokio::test]
    async fn what_a_turn_prints_is_masked_before_it_is_kept_or_published() {
        let fx = fixture(vec![
            vec![
                started("s1"),
                text("token ghx-123"),
                text("45-5ecret"),
                tool("Bash", "echo ghx-12345-5ecret"),
                completed("s1", Some("ghx-12345-5ecret")),
            ],
            vec![started("s1"), failed("stderr ghx-12345-5ecret")],
            // Nothing streamed: the result is the reply.
            vec![
                started("s1"),
                completed("s1", Some("only ghx-12345-5ecret")),
            ],
            // A failure after the turn's end, read by the drain.
            vec![
                started("s1"),
                text("done"),
                completed("s1", Some("done")),
                failed(&format!(
                    "claude exited with exit status: 1{STDERR_TAIL}ghx-12345-5ecret"
                )),
            ],
            vec![
                started("s1"),
                text("half ghx-12345-5ecret"),
                HarnessEvent::TurnCompleted {
                    session_id: "s1".into(),
                    is_error: true,
                    result_text: Some("refused ghx-12345-5ecret".into()),
                },
            ],
        ])
        .await;
        let agent = fx.svc.create_agent(fx.repo.id).await.unwrap();
        let source = SwitchedEnv::new();
        fx.svc.set_agent_env(Arc::new(source.clone()));
        source.give(&[("GH_TOKEN", VALUE)]);
        let mut rx = fx.live();

        let mut events = Vec::new();
        for prompt in ["one", "two", "three", "four", "five"] {
            fx.svc.send_message(agent.id, prompt.into()).await.unwrap();
            events.extend(until_turn_ends(&mut rx, agent.id).await);
        }
        for event in &events {
            if matches!(
                event,
                EventKind::TurnDelta { .. } | EventKind::MessageAppended(_)
            ) {
                assert!(!describe(event).contains("5ecret"), "{event:?}");
            }
        }
        let deltas: Vec<String> = events
            .iter()
            .filter_map(|event| match event {
                EventKind::TurnDelta { text, .. } => Some(text.clone()),
                _ => None,
            })
            .collect();
        assert_eq!(deltas, ["token ", "[GH_TOKEN]", "done", "half [GH_TOKEN]"]);
        let failure = |text: &str| (Role::Assistant, format!("{FAILURE_PREFIX}{text}"));
        let said = |role: Role, text: &str| (role, text.to_string());
        assert_eq!(
            fx.messages(agent.id).await,
            [
                said(Role::User, "one"),
                said(Role::Assistant, "token [GH_TOKEN]"),
                said(Role::Tool, "Bash: echo [GH_TOKEN]"),
                said(Role::User, "two"),
                failure("stderr [GH_TOKEN]"),
                said(Role::User, "three"),
                said(Role::Assistant, "only [GH_TOKEN]"),
                said(Role::User, "four"),
                said(Role::Assistant, "done"),
                failure(&format!(
                    "claude exited with exit status: 1{STDERR_TAIL}[GH_TOKEN]"
                )),
                said(Role::User, "five"),
                said(Role::Assistant, "half [GH_TOKEN]"),
                failure("refused [GH_TOKEN]"),
            ]
        );
    }

    #[tokio::test]
    async fn a_failure_is_masked_on_its_own_and_not_with_the_text_before_it() {
        // The agent wrote the harness's stderr words; the harness's own
        // failure then has a tail cut through the value. Masked together,
        // the agent's words would be taken for the tail's start, and the
        // value's end at the real cut would show.
        let fx = fixture(vec![vec![
            started("s1"),
            text(&format!("see{STDERR_TAIL}")),
            failed(&format!(
                "claude exited with exit status: 1{STDERR_TAIL}…5ecret tail"
            )),
        ]])
        .await;
        let agent = fx.svc.create_agent(fx.repo.id).await.unwrap();
        let source = SwitchedEnv::new();
        fx.svc.set_agent_env(Arc::new(source.clone()));
        source.give(&[("GH_TOKEN", VALUE)]);

        assert_eq!(run_one_turn(&fx, &fx.svc, agent.id).await, AgentState::Dead);
        assert_eq!(
            fx.messages(agent.id).await[1..],
            [
                (Role::Assistant, format!("see{STDERR_TAIL}")),
                (
                    Role::Assistant,
                    format!(
                        "{FAILURE_PREFIX}claude exited with exit status: 1{STDERR_TAIL}…[GH_TOKEN] \
                         tail"
                    )
                ),
            ]
        );
    }

    /// A harness whose turn cannot start, with an error that says `0`.
    struct FailsToStart(&'static str);

    #[async_trait]
    impl Harness for FailsToStart {
        async fn run_turn(
            &self,
            _req: TurnRequest,
        ) -> Result<BoxStream<'static, HarnessEvent>, HarnessError> {
            Err(HarnessError::Failed(self.0.into()))
        }

        async fn run_structured(
            &self,
            _req: StructuredRequest,
        ) -> Result<StructuredResult, HarnessError> {
            Err(HarnessError::Failed("not used".into()))
        }
    }

    /// A harness whose stream panics with `0`.
    struct PanicsWith(&'static str);

    #[async_trait]
    impl Harness for PanicsWith {
        async fn run_turn(
            &self,
            _req: TurnRequest,
        ) -> Result<BoxStream<'static, HarnessEvent>, HarnessError> {
            let said = self.0;
            Ok(stream::once(async move { panic!("{said}") }).boxed())
        }

        async fn run_structured(
            &self,
            _req: StructuredRequest,
        ) -> Result<StructuredResult, HarnessError> {
            Err(HarnessError::Failed("not used".into()))
        }
    }

    // Every line of a turn is logged on this test's thread: a
    // current-thread runtime runs the turn's task there.
    #[tokio::test(flavor = "current_thread")]
    async fn a_failure_outside_the_stream_is_masked_before_it_is_kept_or_logged() {
        let fx = fixture(vec![]).await;
        let source = SwitchedEnv::new();
        source.give(&[("GH_TOKEN", VALUE)]);
        let (log, _capturing) = Log::capture();
        let harnesses: [(Arc<dyn Harness>, &str); 2] = [
            (
                Arc::new(FailsToStart("could not start ghx-12345-5ecret")),
                "harness run failed: could not start [GH_TOKEN]",
            ),
            (
                Arc::new(PanicsWith("exploded ghx-12345-5ecret")),
                "turn aborted: panic: exploded [GH_TOKEN]",
            ),
        ];
        for (harness, kept) in harnesses {
            let svc = AgentService::new(
                fx.store.clone(),
                fx.bus.clone(),
                harness,
                fx.paths.clone(),
                NEVER_QUIET,
            );
            svc.set_agent_env(Arc::new(source.clone()));
            let agent = svc.create_agent(fx.repo.id).await.unwrap();
            assert_eq!(run_one_turn(&fx, &svc, agent.id).await, AgentState::Dead);
            assert_eq!(
                fx.messages(agent.id).await.last().unwrap(),
                &(Role::Assistant, format!("{FAILURE_PREFIX}{kept}"))
            );
        }
        // The log masks the value too, and names no variable.
        assert_eq!(log.lines("turn aborted: panic: exploded [secret]").len(), 1);
        let logged = log.lines("");
        assert!(!logged.is_empty());
        for line in logged {
            assert!(
                !line.contains("5ecret") && !line.contains("GH_TOKEN"),
                "{line}"
            );
        }
    }

    // Every line is logged on this test's thread (a current-thread
    // runtime); `crate::test_log` captures `info` and above, so the `debug`
    // line of a repeated refusal is not seen here: `tests/api.rs` counts
    // both levels.
    #[tokio::test(flavor = "current_thread")]
    async fn the_program_s_refusal_and_the_environment_s_each_warn_on_their_own() {
        use crate::plugins::{embedded_plugins, ManagerConfig, PluginManager};
        use smithagents_plugin_host::{CommandFinder, StaticSecrets};
        let fx = fixture(vec![a_turn()]).await;
        let bin = TempDir::new().unwrap();
        let claude = bin.path().join("claude");
        std::fs::write(
            &claude,
            "#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then echo '2.1.332 (Claude Code)'; fi\n",
        )
        .unwrap();
        std::fs::set_permissions(&claude, std::fs::Permissions::from_mode(0o755)).unwrap();
        let manager = PluginManager::start(
            fx.store.clone(),
            fx.bus.clone(),
            Arc::new(StaticSecrets(Default::default())),
            embedded_plugins(),
            ManagerConfig {
                commands: CommandFinder::new(vec![bin.path().into()]),
                ..ManagerConfig::default()
            },
        )
        .await
        .unwrap();
        fx.svc.set_programs(ProgramService::new(manager.clone()));
        let source = SwitchedEnv::new();
        fx.svc.set_agent_env(Arc::new(source.clone()));
        source.fail(UNRESOLVED);
        let agent = fx.svc.create_agent(fx.repo.id).await.unwrap();
        let (log, _capturing) = Log::capture();

        // The program's refusal warns first ...
        manager.set_enabled("claude-code", false).await.unwrap();
        let err = fx
            .svc
            .send_message(agent.id, "hi".into())
            .await
            .unwrap_err();
        assert!(
            matches!(err, ServiceError::ProgramUnavailable(_)),
            "{err:?}"
        );
        // ... and does not hide the environment's first warning after it.
        manager.set_enabled("claude-code", true).await.unwrap();
        let err = fx
            .svc
            .send_message(agent.id, "hi".into())
            .await
            .unwrap_err();
        assert!(
            matches!(err, ServiceError::AgentEnvUnresolved(_)),
            "{err:?}"
        );
        let id = agent.id.to_string();
        let warned = |class: &str| {
            log.lines(class)
                .iter()
                .filter(|line| line.contains("WARN") && line.contains(&id))
                .count()
        };
        assert_eq!(warned(PROGRAM_UNAVAILABLE_CLASS), 1);
        assert_eq!(warned(CLASS), 1);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_refusal_is_logged_by_its_class_at_warn_once_until_the_environment_resolves() {
        let fx = fixture(vec![a_turn()]).await;
        let a = fx.svc.create_agent(fx.repo.id).await.unwrap();
        let b = fx.svc.create_agent(fx.repo.id).await.unwrap();
        let source = SwitchedEnv::new();
        fx.svc.set_agent_env(Arc::new(source.clone()));
        // A token pasted as a variable's name: the sentence names it, the
        // log never does.
        let pasted = "ghp_fake5ecret0000000000000000000000000000";
        source.fail(&format!(
            "the agent's environment could not be put together: {pasted} (the variable \
             {pasted}_POINTED is not set). See Settings, Secrets."
        ));
        let (log, _capturing) = Log::capture();

        // One flag for the service, not one for each agent.
        for id in [a.id, a.id, b.id] {
            let err = fx.svc.send_message(id, "hi".into()).await.unwrap_err();
            assert!(err.to_string().contains(pasted), "{err}");
            assert_eq!(err.logged(), CLASS);
        }
        assert_eq!(
            (refusals_warned(&log, a.id), refusals_warned(&log, b.id)),
            (1, 0)
        );

        // An environment resolves: the next refusal is a warning again.
        source.give(&[]);
        assert_eq!(run_one_turn(&fx, &fx.svc, a.id).await, AgentState::Done);
        source.fail(&format!(
            "the agent's environment could not be put together: {pasted} (the variable \
             {pasted}_POINTED is not set). See Settings, Secrets."
        ));
        fx.svc.send_message(b.id, "hi".into()).await.unwrap_err();
        assert_eq!(refusals_warned(&log, b.id), 1);

        for line in log.lines("") {
            for held in ["ghp", "5ecret", "POINTED", "See Settings"] {
                assert!(!line.contains(held), "{held:?} is in the log: {line}");
            }
        }
    }

    // A branch or a folder of an intent's agent is named after text a model
    // wrote, and git's own words quote it: the log gives a git error by its
    // code. What a person reads is the error's message, as before.
    #[test]
    fn a_git_error_is_logged_by_its_code() {
        let named = "intent/a1-model-named-slug";
        let errors = [
            (GitError::BranchExists(named.into()), "branch_exists"),
            (
                GitError::WorktreeExists(PathBuf::from(format!("/path/to/{named}"))),
                "worktree_exists",
            ),
            (
                GitError::Command {
                    stderr: format!("fatal: a branch named '{named}' already exists"),
                },
                "git_error",
            ),
            (GitError::NotInstalled, "git_not_installed"),
        ];
        for (error, code) in errors {
            let e = ServiceError::Git(error);
            assert_eq!(e.logged(), format!("git failed: {code}"));
            assert_eq!(e.status_and_code().1, code);
        }
        let e = ServiceError::Git(GitError::BranchExists(named.into()));
        assert!(e.to_string().contains(named), "the message is as before");
        // Another error is logged as its message.
        assert_eq!(
            ServiceError::TurnInProgress.logged(),
            "a turn is already in progress for this agent"
        );
    }

    #[test]
    fn a_program_that_cannot_run_is_logged_by_class() {
        use crate::intents::IntentError;
        // The sentence of a flag's file that is gone names that file.
        let refused = ServiceError::ProgramUnavailable(
            "Claude Code is not installed on this runtime: nothing can run at /path/to/claude-dev, which the \
             daemon was given with --claude-bin. Install it there, then Check again in Settings, Agent defaults.".into());
        assert_eq!(refused.logged(), "the program cannot run here");
        assert_eq!(
            refused.status_and_code(),
            (StatusCode::CONFLICT, "program_unavailable")
        );
        assert_eq!(
            IntentError::from(refused).logged(),
            "the program cannot run here"
        );
        // An intent's own refusal is logged by its class too.
        let start = IntentError::ProgramUnavailable(
            "Claude Code is not installed on this runtime: nothing can run at /path/to/claude-dev."
                .into(),
        );
        assert_eq!(start.logged(), "the program cannot run here");
    }

    #[tokio::test]
    async fn an_agent_is_made_with_the_program_asked() {
        use crate::plugins::{embedded_plugins, ManagerConfig, PluginManager};
        use smithagents_plugin_host::{CommandFinder, StaticSecrets};
        let fx = fixture(vec![]).await;
        let bin = TempDir::new().unwrap();
        let claude = bin.path().join("claude");
        std::fs::write(
            &claude,
            "#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then echo '2.1.332 (Claude Code)'; fi\n",
        )
        .unwrap();
        std::fs::set_permissions(&claude, std::fs::Permissions::from_mode(0o755)).unwrap();
        let manager = PluginManager::start(
            fx.store.clone(),
            fx.bus.clone(),
            Arc::new(StaticSecrets(Default::default())),
            embedded_plugins(),
            ManagerConfig {
                commands: CommandFinder::new(vec![bin.path().into()]),
                ..ManagerConfig::default()
            },
        )
        .await
        .unwrap();
        fx.svc.set_programs(ProgramService::new(manager));
        for base in [None, Some("main")] {
            let agent = fx
                .svc
                .create_agent_with_program(fx.repo.id, base, Some(AgentProgram::ClaudeCode))
                .await
                .unwrap();
            assert_eq!(agent.program, AgentProgram::ClaudeCode);
            assert_eq!(fx.agent(agent.id).await.program, AgentProgram::ClaudeCode);
        }
        // A program other than the default is kept too: with no program
        // status connected nothing is refused, so a Codex agent is made and
        // its stored row names Codex.
        let bare = fixture(vec![]).await;
        for base in [None, Some("main")] {
            let agent = bare
                .svc
                .create_agent_with_program(bare.repo.id, base, Some(AgentProgram::Codex))
                .await
                .unwrap();
            assert_eq!(agent.program, AgentProgram::Codex);
            assert_eq!(bare.agent(agent.id).await.program, AgentProgram::Codex);
        }
        // A program this build cannot run is refused before anything is made.
        let before = fx.store.list_agents(true).await.unwrap().len();
        let err = fx
            .svc
            .create_agent_with_program(fx.repo.id, None, Some(AgentProgram::Codex))
            .await
            .unwrap_err();
        assert!(
            matches!(err, ServiceError::ProgramUnavailable(_)),
            "{err:?}"
        );
        assert_eq!(fx.store.list_agents(true).await.unwrap().len(), before);
    }
}
