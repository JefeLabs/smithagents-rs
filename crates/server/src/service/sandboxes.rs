//! The sandbox of a new agent: what the request asked for, what the runtime's
//! default gives, and the refusals that need no tool to be looked at.

use std::panic::AssertUnwindSafe;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use chrono::{DateTime, Utc};
use futures::FutureExt;
use smithagents_core::agent::{
    next_agent_name, next_color, Agent, AgentProgram, AgentState, Isolation, Repo, Role,
    MAX_BRANCH_BYTES, PLANETS,
};
use smithagents_core::event::EventKind;
use smithagents_core::ids::{AgentId, MessageId, RepoId};
use smithagents_core::sandbox::{AgentSandbox, SandboxChoice, SandboxKind};

use super::agents::{agent_branch, Placed};
use super::containers::{refuse, Making, DAEMON_STOPPING};
use super::ContainerCode;
use super::{discard_unsaved, AgentService, CreateAgentOptions, Reservation, ServiceError, Slot};
use crate::git::{GitError, HostGit};
use crate::harness::TurnPlace;
use crate::paths::ensure_private_dir;
use crate::plugins::WorktreeWork;
use crate::programs::Unusable;
use crate::repo_coord::{
    refuse_folder_over_registered, refuse_repo_under_folder_agents, COULD_NOT_CHECK,
    GIT_FOLDER_OPEN,
};
use crate::sandbox::record::{keep, log_kept};
use crate::sandbox::routes::{route_table, RouteTable};
use crate::sandbox::service::{does_not_guard, not_provided, ReadySandbox};
use crate::sandbox::{
    MadeWith, SandboxCode, SandboxRefusal, SandboxRun, SandboxTurnEnd, SandboxedAgent, ToolRecord,
    Undelivered, CANNOT_ASK,
};
use crate::secrets::{AgentEnv, Masker};
use crate::store::NewSandboxRecord;

/// How long a turn's after-steps may run once the daemon has begun to stop.
pub const AFTER_TURN_WHEN_STOPPING: Duration = Duration::from_secs(2);

/// Where a clearing up again stands ([`AgentService::slot_for_cleaning`]).
pub(super) enum CleaningSlot {
    /// The agent is reserved for it, until this drops.
    Taken(Reservation),
    /// Another clearing up holds the agent, and does what this one would.
    NotMade,
    /// Something else holds the agent: wait and try again.
    WaitMore(Holder),
}

/// What holds an agent a clearing up again wants.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Holder {
    /// A turn: waited for as long as the tool asks.
    Turn,
    /// A close.
    Close,
    /// A sign-in change, a delivery, or nothing now (it was freed since the
    /// reservation was refused).
    Other,
}

/// A clearing up again that a sandbox tool asked for after a turn: made by
/// [`AgentService::clean_again_later`] once the turn has let the agent go,
/// `wait` after that, so the wait never begins while the turn that asked for
/// it still holds the agent.
pub(super) struct CleanAgainAsked {
    /// The run, with none of the turn's secret values.
    pub run: Arc<SandboxRun>,
    pub wait: Duration,
    /// How long beyond one more wait the retry keeps trying while a turn
    /// holds the agent ([`SandboxAdapter::clean_again_outlasts_turn`]).
    pub outlasts_turn: Duration,
}

/// What a sandbox tool's steps after a turn give: the record, what the tool
/// says for the conversation, and the clearing up again it asked for.
pub(super) struct AfterSteps {
    pub record: ToolRecord,
    pub said: Option<String>,
    pub again: Option<CleanAgainAsked>,
}

impl AfterSteps {
    /// A step that failed or was cut: an unreadable record, nothing said,
    /// no clearing up again.
    fn unreadable() -> Self {
        Self {
            record: ToolRecord::Unreadable,
            said: None,
            again: None,
        }
    }
}

/// The sentence of `sandbox_not_for_container`.
pub const NOT_FOR_CONTAINER: &str =
    "A container already keeps the agent apart; a sandbox guards a folder or a worktree.";

/// The sentence of `sandbox_sign_in_needs_variable`.
pub const SIGN_IN_NEEDS_VARIABLE: &str = "Claude Code's sign-in on this runtime is kept in a folder or in the machine's own login, which a sandbox cannot use. In Settings, Sign-ins, assign Claude Code a token from claude setup-token (Strands Box only), or choose the machine's own sign-in there and add ANTHROPIC_API_KEY in Settings, Secrets; every Claude Code agent of this runtime then uses that key.";

/// The sentence of `sandbox_sign_in_needs_variable` when Claude Code's sign-in
/// is a variable the tool does not carry, with the warning that a key added to
/// Secrets reaches every Claude Code agent of the runtime.
pub fn sign_in_not_carried(kind: SandboxKind) -> String {
    match kind {
        SandboxKind::StrandsBox => "Claude Code's sign-in on this runtime is a variable Strands Box does not carry: it carries ANTHROPIC_API_KEY or CLAUDE_CODE_OAUTH_TOKEN only. In Settings, Sign-ins, assign Claude Code a token from claude setup-token, or add ANTHROPIC_API_KEY in Settings, Secrets; every Claude Code agent of this runtime then uses that key.",
        SandboxKind::DockerSandboxes => "Claude Code's sign-in on this runtime is a variable Docker Sandboxes does not carry: it carries ANTHROPIC_API_KEY only. Add ANTHROPIC_API_KEY in Settings, Secrets; every Claude Code agent of this runtime then uses that key.",
    }
    .to_owned()
}

/// Whether the tool has a sign-in to carry: one it carries passes; else a
/// variable it does not carry is refused with the tool's own sentence; else
/// the sign-in is kept in a folder or in the machine's own login.
fn sign_in_check(kind: SandboxKind, table: &RouteTable) -> Result<(), ServiceError> {
    if !table.sign_in.is_empty() {
        return Ok(());
    }
    let sentence = if table.uncarried.is_empty() {
        SIGN_IN_NEEDS_VARIABLE.to_owned()
    } else {
        sign_in_not_carried(kind)
    };
    Err(refused(SandboxCode::SignInNeedsVariable, sentence))
}

/// `PROVIDER does not run PROGRAM here yet. Choose Claude Code, or no
/// sandbox.`
pub fn program_unsupported(kind: SandboxKind, program: AgentProgram) -> String {
    format!(
        "{} does not run {} here yet. Choose Claude Code, or no sandbox.",
        kind.label(),
        program.name()
    )
}

/// The sandbox of a new agent: a named one for a container agent is
/// `sandbox_not_for_container`; `none` is none; absent is `default` for a
/// folder or worktree agent and none for a container agent.
pub(crate) fn new_agent_sandbox(
    asked: Option<SandboxChoice>,
    isolation: Isolation,
    default: Option<SandboxKind>,
) -> Result<Option<SandboxKind>, ServiceError> {
    let named = match asked {
        Some(SandboxChoice::None) => return Ok(None),
        Some(SandboxChoice::StrandsBox) => Some(SandboxKind::StrandsBox),
        Some(SandboxChoice::DockerSandboxes) => Some(SandboxKind::DockerSandboxes),
        None => None,
    };
    if isolation == Isolation::Container {
        return match named {
            Some(_) => Err(not_for_container()),
            None => Ok(None),
        };
    }
    Ok(named.or(default))
}

/// A container agent is never made in a sandbox.
pub(super) fn not_for_container() -> ServiceError {
    ServiceError::Sandbox(SandboxRefusal {
        code: SandboxCode::NotForContainer,
        sentence: NOT_FOR_CONTAINER.to_owned(),
    })
}

/// What a sandboxed agent is answered when no sandbox service is connected:
/// the tool is not available, so nothing is made.
fn not_available(kind: SandboxKind) -> ServiceError {
    refused(SandboxCode::Unavailable, not_provided(kind))
}

fn refused(code: SandboxCode, sentence: String) -> ServiceError {
    ServiceError::Sandbox(SandboxRefusal { code, sentence })
}

/// The refusal for a program that cannot be given to a new agent, logged as
/// the creation's other refusals are.
fn program_refused(unusable: &Unusable) -> ServiceError {
    let refused = ServiceError::ProgramUnavailable(unusable.for_new_agent());
    tracing::debug!("{}", refused.logged());
    refused
}

/// What creation made of the checks: the tool and the agent's record.
pub(crate) struct NewSandbox {
    pub ready: ReadySandbox,
    pub sandbox: AgentSandbox,
    /// What the agent is made with, given to the tool's `prepare`.
    pub made_with: MadeWith,
}

impl AgentService {
    /// The creation checks of `opts.sandbox`, run before anything is made:
    /// `None` when the agent is made in none, else what
    /// [`Self::check_new_sandbox`] says of the repository's isolation.
    pub(super) async fn check_sandbox_of(
        &self,
        repo_id: RepoId,
        opts: &CreateAgentOptions,
    ) -> Result<Option<NewSandbox>, ServiceError> {
        let Some(kind) = opts.sandbox else {
            return Ok(None);
        };
        let repo = self
            .inner
            .store
            .get_repo(repo_id)
            .await?
            .ok_or(ServiceError::RepoNotFound)?;
        let isolation = if repo.is_plain() {
            Isolation::Folder
        } else {
            Isolation::Worktree
        };
        let checked = self
            .check_new_sandbox(kind, isolation, opts.program, opts.env.as_ref())
            .await?;
        Ok(Some(checked))
    }

    /// The creation checks, in a fixed order, before anything is made: the
    /// tool is provided, enabled and ready, it guards `isolation`, it wraps
    /// `program`, and the program's sign-in is a variable (`env`, else the
    /// agent environment `program` is given). The agent's `policy` is the
    /// stored defaults' Strands Box policy, for a Strands Box agent only.
    /// With no program service, or one with no sandbox service, connected,
    /// the tool is not provided: a check is never skipped.
    pub(super) async fn check_new_sandbox(
        &self,
        kind: SandboxKind,
        isolation: Isolation,
        program: AgentProgram,
        env: Option<&AgentEnv>,
    ) -> Result<NewSandbox, ServiceError> {
        let Some(programs) = self.programs() else {
            return Err(not_available(kind));
        };
        let Some(sandboxes) = programs.sandboxes() else {
            return Err(not_available(kind));
        };
        let ready = sandboxes.ready(kind).await.map_err(ServiceError::Sandbox)?;
        if !ready.provider.guards.contains(&isolation) {
            let sentence = does_not_guard(kind, isolation);
            return Err(refused(SandboxCode::Unavailable, sentence));
        }
        if !ready.provider.wraps.contains(&program) {
            let sentence = program_unsupported(kind, program);
            return Err(refused(SandboxCode::ProgramUnsupported, sentence));
        }
        let settings = self.inner.store.agent_defaults().await?.isolation.sandbox;
        let resolved;
        let env = match env {
            Some(env) => env,
            None => {
                resolved = self.agent_env(program).await?;
                &resolved
            }
        };
        let rules = programs.rules();
        let table = route_table(kind, program, env.names(), &rules, &settings.routes);
        sign_in_check(kind, &table)?;
        // A tool that brings its own program needs none on this computer: the
        // program's binding is checked, and no file is looked for.
        let (program_file, program_version) = if kind.runs_its_own_program() {
            match programs.binding(program) {
                Ok(_) => (None, None),
                Err(unusable) => return Err(program_refused(&unusable)),
            }
        } else {
            match programs.runnable(program).await {
                Ok(run) => (Some(run.file), run.version),
                Err(unusable) => return Err(program_refused(&unusable)),
            }
        };
        let strands = kind == SandboxKind::StrandsBox;
        let made_with = MadeWith {
            program_file,
            program_version,
            tools: if strands {
                settings.strands_box.tools.clone()
            } else {
                Vec::new()
            },
            sign_in: table.sign_in,
        };
        let policy = strands.then_some(settings.strands_box.policy);
        Ok(NewSandbox {
            ready,
            sandbox: AgentSandbox {
                provider: kind,
                policy,
            },
            made_with,
        })
    }

    /// Makes a sandboxed agent in a task of its own, so a request that is
    /// dropped (a client that disconnects) cannot leave a profile or a
    /// worktree with no row: the making ends with its row or takes back what
    /// it made.
    pub(super) async fn create_sandboxed_agent(
        &self,
        repo_id: RepoId,
        opts: CreateAgentOptions,
        commit: Option<String>,
        new: NewSandbox,
    ) -> Result<Agent, ServiceError> {
        let service = self.clone();
        tokio::spawn(async move {
            service
                .make_sandboxed_agent(repo_id, opts, commit, new)
                .await
        })
        .await
        .unwrap_or_else(sandboxed_join_failed)
    }

    /// The name, the folder or worktree and the agent, under the creation
    /// lock; then, outside it, the tool's set-up; then the row, under the lock
    /// again. A failure before the set-up takes back the folder or worktree
    /// only; one after it asks the tool to remove what it prepared first.
    async fn make_sandboxed_agent(
        &self,
        repo_id: RepoId,
        opts: CreateAgentOptions,
        commit: Option<String>,
        new: NewSandbox,
    ) -> Result<Agent, ServiceError> {
        // The repository's own lock comes first (a repository's lock, then
        // the creation lock), held around the placement only, so a sandbox's
        // start in this repository holds this repository's other writers and
        // no other repository's. The wait is raced with the daemon's stop.
        let repo = self
            .inner
            .store
            .get_repo(repo_id)
            .await?
            .ok_or(ServiceError::RepoNotFound)?;
        let git_lock = tokio::select! {
            biased;
            () = self.inner.tasks.token().cancelled() => {
                return Err(refused(SandboxCode::Unavailable, DAEMON_STOPPING.to_owned()));
            }
            held = self.inner.repo_coord.git_lock_of(&repo) => held,
        };
        let placed = self
            .place_sandboxed_agent(repo_id, &opts, commit, &new)
            .await;
        // Given back before the take-backs below, which take it again.
        drop(git_lock);
        let Made {
            agent,
            repository,
            base,
            own_copy,
            making,
        } = placed?;
        let base = base.as_deref();
        // The isolation made can differ from the one the checks read, since
        // the repository was read again under the lock.
        if !new.ready.provider.guards.contains(&agent.isolation) {
            let sentence = does_not_guard(new.sandbox.provider, agent.isolation);
            self.take_back_unsaved(&repository, &agent, base, own_copy)
                .await;
            return Err(refused(SandboxCode::Unavailable, sentence));
        }
        // A profile being made must not meet the start sweep.
        self.after_sandbox_sweep().await;
        // The daemon may have begun to stop during the waits above (the
        // sweep's, the creation lock's): the tool's own making can take
        // minutes, so it is not begun now.
        if self.inner.tasks.token().is_cancelled() {
            self.take_back_unsaved(&repository, &agent, base, own_copy)
                .await;
            return Err(refused(
                SandboxCode::Unavailable,
                DAEMON_STOPPING.to_owned(),
            ));
        }
        let prepared = match prepare_sandbox(&new, &agent, &repository).await {
            Ok(prepared) => prepared,
            Err(e) => {
                self.take_back_unsaved(&repository, &agent, base, own_copy)
                    .await;
                return Err(e);
            }
        };
        let append = opts.system_prompt_append.as_deref();
        if let Err(e) = self.save_sandboxed_agent(&agent, append).await {
            if new.ready.adapter.remove(&prepared, true).await.is_err() {
                left_to_the_sweep(agent.id, new.sandbox.provider);
            }
            self.take_back_unsaved(&repository, &agent, base, own_copy)
                .await;
            return Err(e);
        }
        self.inner
            .bus
            .publish(EventKind::AgentCreated(agent.clone()));
        drop(making);
        Ok(agent)
    }

    /// Under the creation lock: the repository is read, the name, colour and
    /// id are chosen and held in [`Inner::making`], and the folder or worktree
    /// is made (with a branch folder of its own when the tool asks for one).
    async fn place_sandboxed_agent(
        &self,
        repo_id: RepoId,
        opts: &CreateAgentOptions,
        commit: Option<String>,
        new: &NewSandbox,
    ) -> Result<Made, ServiceError> {
        self.inner
            .repo_coord
            .with_create_lock(|| async {
                let store = &self.inner.store;
                let repo = store
                    .get_repo(repo_id)
                    .await?
                    .ok_or(ServiceError::RepoNotFound)?;
                if repo.is_plain() {
                    refuse_folder_over_registered(store, &repo.path).await?;
                } else {
                    refuse_repo_under_folder_agents(
                        store,
                        Some(repo.id),
                        &repo.path,
                        GIT_FOLDER_OPEN,
                        COULD_NOT_CHECK,
                    )
                    .await?;
                }
                let open = store.list_agents(false).await?;
                let (names, colors) = self.inner.taken(&open);
                let name = next_agent_name(&PLANETS, &names);
                let color = next_color(&colors);
                let id = AgentId::new();
                let making = Making::reserve(&self.inner, id, name.clone(), color);
                let own_copy = new.ready.provider.worktree_work == Some(WorktreeWork::OwnCopy)
                    && !repo.is_plain();
                let placed = if own_copy {
                    self.place_own_copy(&repo, opts, commit, id, &name).await?
                } else {
                    let own_folder = new.ready.adapter.own_branch_folder();
                    self.place_new_agent(&repo, opts, commit, id, &name, own_folder)
                        .await?
                };
                let agent = Agent {
                    id,
                    name,
                    color,
                    repo_id,
                    isolation: placed.isolation(),
                    worktree_path: placed.worktree_path,
                    branch: placed.branch,
                    harness_session_id: None,
                    state: AgentState::Idle,
                    created_at: Utc::now(),
                    closed_at: None,
                    intent_id: opts.intent_id,
                    program: opts.program,
                    delivery: None,
                    sandbox: Some(new.sandbox),
                };
                Ok(Made {
                    agent,
                    repository: repo.path,
                    base: placed.base,
                    own_copy: placed.own_copy,
                    making,
                })
            })
            .await
    }

    /// The placement of a worktree agent whose working copy is its tool's
    /// own, under the creation lock with the repository's lock held by the
    /// caller: no worktree is made. Its branch is made here, at the commit it
    /// starts from (`commit`, else the local `opts.base`, else the default
    /// branch), and an empty folder of its own is the agent's `worktree_path`.
    /// Every git call is guarded ([`HostGit`]); an opening that is refused
    /// makes nothing and is `sandbox_setup_failed`.
    async fn place_own_copy(
        &self,
        repo: &Repo,
        opts: &CreateAgentOptions,
        commit: Option<String>,
        id: AgentId,
        name: &str,
    ) -> Result<Placed, ServiceError> {
        let host = HostGit::open(&repo.path, None).await.map_err(|e| {
            let label = SandboxKind::DockerSandboxes.label();
            let sentence = format!("{label} could not set up this agent: {}.", e.line());
            refused(SandboxCode::SetupFailed, sentence)
        })?;
        let branch = opts
            .branch
            .clone()
            .unwrap_or_else(|| agent_branch(name, id));
        if branch.len() > MAX_BRANCH_BYTES || !host.valid_branch_name(&branch).await? {
            return Err(ServiceError::InvalidBranch);
        }
        if host.branch_commit(&branch).await?.is_some() {
            return Err(GitError::BranchExists(branch).into());
        }
        let base = match (&commit, &opts.base) {
            (Some(commit), _) => host.commit_of(commit).await.map_err(|e| match e {
                GitError::Failed { .. } => ServiceError::BranchNotFound,
                e => e.into(),
            })?,
            (None, Some(base)) => {
                // A base can be a stranger's choice: checked before git reads it.
                if base.len() > MAX_BRANCH_BYTES || !host.valid_branch_name(base).await? {
                    return Err(ServiceError::InvalidBranch);
                }
                host.branch_commit(base)
                    .await?
                    .ok_or(ServiceError::BranchNotFound)?
            }
            (None, None) => match repo.default_branch() {
                Some(default) => host.branch_commit(default).await?,
                None => None,
            }
            .ok_or(ServiceError::BranchNotFound)?,
        };
        host.create_branch(&branch, &base).await?;
        let paths = &self.inner.paths;
        let folder = paths.sandbox_agent_dir(id);
        let made =
            ensure_private_dir(&paths.sandboxes_dir()).and_then(|()| ensure_private_dir(&folder));
        if let Err(e) = made {
            if host.delete_branch_at(&branch, &base).await.is_err() {
                tracing::warn!(agent_id = %id, "the branch of an agent whose folder was not made was left");
            }
            return Err(ServiceError::Git(GitError::Io(e)));
        }
        Ok(Placed {
            worktree_path: folder,
            branch: Some(branch),
            base: Some(base),
            own_copy: true,
        })
    }

    /// Under the creation lock: the repository is read again (it can lose or
    /// gain source control while the tool prepares) and the row is saved.
    async fn save_sandboxed_agent(
        &self,
        agent: &Agent,
        system_prompt_append: Option<&str>,
    ) -> Result<(), ServiceError> {
        self.inner
            .repo_coord
            .with_create_lock(|| async {
                let store = &self.inner.store;
                let repo = store
                    .get_repo(agent.repo_id)
                    .await?
                    .ok_or(ServiceError::RepoNotFound)?;
                match (agent.isolation, repo.is_plain()) {
                    (Isolation::Worktree, true) => return Err(ServiceError::NeedsSourceControl),
                    (Isolation::Folder, false) => return Err(ServiceError::InvalidIsolation),
                    _ => {}
                }
                // A repository can have been registered with source control
                // while the tool prepared.
                if agent.isolation == Isolation::Folder {
                    refuse_folder_over_registered(store, &agent.worktree_path).await?;
                }
                store
                    .insert_agent_with_append(agent, system_prompt_append)
                    .await?;
                Ok(())
            })
            .await
    }

    /// Takes back what placing an agent whose row was not saved made, under
    /// the repository's own lock; a folder agent made nothing. The
    /// repository is never plain here: it has a base. What was placed
    /// decides how (`own_copy`, as [`Self::place_own_copy`] made it): the
    /// agent's branch only while it still is at its base commit, and its empty
    /// folder; else the worktree is taken back, under the creation lock too.
    async fn take_back_unsaved(
        &self,
        repository: &Path,
        agent: &Agent,
        base: Option<&str>,
        own_copy: bool,
    ) {
        let Some(base) = base else {
            return;
        };
        let _git = self.inner.repo_coord.git_locks().lock(repository).await;
        if own_copy {
            take_back_own_copy(repository, agent, base).await;
        } else {
            self.inner
                .repo_coord
                .with_create_lock(|| discard_unsaved(repository, agent, base))
                .await;
        }
    }

    /// A sandboxed agent's turn place, in the order of the checks: the tool
    /// is provided, enabled and ready, it guards the agent's isolation, it
    /// wraps its program, the program's sign-in is a variable (the route
    /// table's `sign_in` is not empty), then the tool's `before_turn`. Every
    /// refusal is [`ServiceError::Sandbox`] and starts nothing; none answers
    /// [`TurnPlace::Host`]. With no program service, or one with no sandbox
    /// service, connected the tool is not provided: a check is never skipped.
    pub(super) async fn sandbox_place(
        &self,
        agent: &Agent,
        sandbox: AgentSandbox,
        env: &AgentEnv,
    ) -> Result<TurnPlace, ServiceError> {
        let kind = sandbox.provider;
        let Some(programs) = self.programs() else {
            return Err(not_available(kind));
        };
        let Some(sandboxes) = programs.sandboxes() else {
            return Err(not_available(kind));
        };
        let ready = sandboxes.ready(kind).await.map_err(ServiceError::Sandbox)?;
        if !ready.provider.guards.contains(&agent.isolation) {
            let sentence = does_not_guard(kind, agent.isolation);
            return Err(refused(SandboxCode::Unavailable, sentence));
        }
        if !ready.provider.wraps.contains(&agent.program) {
            let sentence = program_unsupported(kind, agent.program);
            return Err(refused(SandboxCode::ProgramUnsupported, sentence));
        }
        let settings = self.inner.store.agent_defaults().await?.isolation.sandbox;
        let rules = programs.rules();
        let routes = route_table(kind, agent.program, env.names(), &rules, &settings.routes);
        sign_in_check(kind, &routes)?;
        let repository = self
            .inner
            .store
            .get_repo(agent.repo_id)
            .await?
            .ok_or(ServiceError::RepoNotFound)?
            .path;
        let run = SandboxRun {
            agent: sandboxed_agent(
                agent,
                sandbox,
                repository,
                ready.file,
                ready.provider.fixed_env(),
                None,
            ),
            adapter: ready.adapter,
            routes,
            env: env.clone(),
            run_id: OnceLock::new(),
        };
        sandboxes.after_sweep().await;
        run.adapter
            .before_turn(&run)
            .await
            .map_err(ServiceError::Sandbox)?;
        Ok(TurnPlace::Sandboxed(Arc::new(run)))
    }

    /// What follows a sandboxed turn however it ended: the tool's
    /// `after_turn` (one that panics leaves an unreadable record), the record
    /// kept (masked by `masker`, with the home folder as `~`) and stored, then
    /// the log line of its counts. A store error is logged by the agent and
    /// its class and the turn ends as it did.
    ///
    /// Gives the clearing up again the tool asked for, if it did: the turn
    /// makes it once it has released the agent, never before.
    pub(super) async fn after_sandboxed_turn(
        &self,
        message_id: MessageId,
        run: Arc<SandboxRun>,
        started_at: DateTime<Utc>,
        turn: SandboxTurnEnd,
        masker: &Masker,
    ) -> Option<CleanAgainAsked> {
        let (agent, kind) = (run.agent.id, run.agent.kind);
        let AfterSteps {
            record,
            said,
            again,
        } = self.record_after(&run, &turn).await;
        let home = self.programs().and_then(|programs| {
            let sandboxes = programs.sandboxes()?;
            sandboxes.home().map(Path::to_path_buf)
        });
        let kept = keep(
            kind,
            record,
            masker,
            home.as_deref(),
            run.routes.held_back.clone(),
        );
        let stored = NewSandboxRecord {
            agent_id: agent,
            message_id,
            provider: kind,
            started_at,
            ended_at: Utc::now(),
            state: kept.state,
            summary: &kept.summary,
            entries: &kept.entries,
            totals: kept.totals.as_ref(),
        };
        match self.inner.store.insert_sandbox_record(&stored).await {
            Ok(_) => log_kept(agent, kind, &kept),
            Err(e) => tracing::error!(
                agent_id = %agent,
                class = e.class(),
                "a sandbox record could not be stored"
            ),
        }
        // After the turn's own messages and before its end state is published.
        if let Some(said) = said {
            if let Err(e) = self.append(agent, Role::Tool, &masker.mask(&said)).await {
                tracing::error!(
                    agent_id = %agent,
                    "what a sandbox said after a turn could not be kept: {}",
                    masker.mask_for_log(&e.logged())
                );
            }
        }
        again
    }

    /// The record the tool's `after_turn` gives, what it says for the
    /// conversation, and the clearing up again it asked for. One that
    /// panics, or that is still running [`AFTER_TURN_WHEN_STOPPING`] after
    /// the daemon's stop began, leaves an unreadable record and says nothing
    /// (the tool's box is then left to the next start's sweep); otherwise the
    /// step runs as long as the tool lets it. The clearing up again is not
    /// begun here: its caller makes it after the agent is let go.
    pub(super) async fn record_after(
        &self,
        run: &Arc<SandboxRun>,
        turn: &SandboxTurnEnd,
    ) -> AfterSteps {
        let (agent, kind) = (run.agent.id, run.agent.kind);
        let after = AssertUnwindSafe(run.adapter.after_turn(run, turn)).catch_unwind();
        tokio::pin!(after);
        let finished = tokio::select! {
            done = &mut after => Some(done),
            () = self.inner.tasks.cancelled() => {
                tokio::time::timeout(AFTER_TURN_WHEN_STOPPING, &mut after).await.ok()
            }
        };
        match finished {
            Some(Ok(after)) => {
                // The retry reads the agent and the run's name only: the
                // turn's secret values are not kept for the wait.
                let again = after.clean_again_after.map(|wait| CleanAgainAsked {
                    run: Arc::new(SandboxRun {
                        env: AgentEnv::default(),
                        ..(**run).clone()
                    }),
                    wait,
                    outlasts_turn: run.adapter.clean_again_outlasts_turn(),
                });
                AfterSteps {
                    record: after.record,
                    said: after.said,
                    again,
                }
            }
            // The panic's text is not logged: it may hold a value.
            Some(Err(_)) => {
                tracing::warn!(agent_id = %agent, "a sandbox's step after a turn failed");
                AfterSteps::unreadable()
            }
            None => {
                tracing::warn!(
                    agent_id = %agent,
                    provider = %kind.word(),
                    "a sandbox's after-steps were cut by the daemon's stop"
                );
                AfterSteps::unreadable()
            }
        }
    }

    /// The tool's steps after a turn whose message the store refused: the
    /// tool had begun it (`before_turn`) and no turn follows, so its
    /// after-steps run as for a turn that did not complete, on the daemon's
    /// own task scope, with the agent held until they end. Their record is
    /// not kept: no turn ran.
    pub(super) fn clear_up_unsent_turn(&self, run: Arc<SandboxRun>, reservation: Reservation) {
        let svc = self.clone();
        self.inner.tasks.spawn(async move {
            let turn = SandboxTurnEnd {
                done: false,
                ended_by_itself: false,
                stopping: svc.inner.tasks.token().is_cancelled(),
            };
            let after = svc.record_after(&run, &turn).await;
            drop(reservation);
            if let Some(again) = after.again {
                svc.clean_again_later(again);
            }
        });
    }

    /// What stands in the way of a clearing up again of agent `id`: the
    /// agent is reserved for it, or it is not to be made, or it waits once
    /// more.
    pub(super) fn slot_for_cleaning(&self, id: AgentId) -> CleaningSlot {
        match self.reserve(id, Slot::Cleaning) {
            Ok(held) => CleaningSlot::Taken(held),
            Err(_) => match self.slot_of(id) {
                // Another clearing up is the one that stops the sandbox and
                // takes its secrets away.
                Some(Slot::Cleaning) => CleaningSlot::NotMade,
                // A turn or a close that holds the agent may end first, and
                // it is not known to take away what an earlier turn left:
                // wait for it.
                Some(Slot::Turn) => CleaningSlot::WaitMore(Holder::Turn),
                Some(Slot::Closing) => CleaningSlot::WaitMore(Holder::Close),
                // Neither a sign-in change nor a delivery stops anything; an
                // agent freed since the reservation was refused is tried
                // again after the wait, as they are.
                Some(Slot::SignInChange | Slot::Delivering) | None => {
                    CleaningSlot::WaitMore(Holder::Other)
                }
            },
        }
    }

    /// The tool's `clean_again` for `run`, once, after `wait`, on the
    /// daemon's own task scope: nothing follows the daemon's stop (the next
    /// start's sweep clears what is left), and an agent closed meanwhile is
    /// skipped quietly, since closing it took its sandbox away.
    ///
    /// The agent is reserved for the clearing up ([`Slot::Cleaning`]) before
    /// its row is read and until it is over, so no turn begins meanwhile (a
    /// message is refused, [`ServiceError::SandboxCleaning`]) and it never
    /// takes a turn's secrets or stops a turn's sandbox. An agent held by
    /// another clearing up is skipped: that one does the same. One held by a
    /// close, a sign-in change or a delivery is waited for once more, and
    /// tried once more. One held by a turn is tried every wait for as long as
    /// the tool asks ([`SandboxAdapter::clean_again_outlasts_turn`]) and one
    /// wait more, so a turn that waits on what the clearing up waits on is
    /// outlasted. When the agent is still held the clearing up is given up,
    /// left to the turn or the close that holds it, or to the agent's next
    /// turn or the start sweep.
    pub(super) fn clean_again_later(&self, again: CleanAgainAsked) {
        let svc = self.clone();
        self.inner.tasks.spawn(async move {
            let CleanAgainAsked {
                run,
                wait,
                outlasts_turn,
            } = again;
            let agent = run.agent.id;
            let mut waited_more = false;
            // When a turn found holding the agent at the first try is no
            // longer waited for.
            let mut outlast_until = None;
            let held = loop {
                // Each wait is raced with the stop, which is looked at first:
                // a stop that lands with a step being ready ends the retry
                // before the next step starts.
                tokio::select! {
                    biased;
                    () = svc.inner.tasks.cancelled() => return,
                    () = tokio::time::sleep(wait) => {}
                }
                match svc.slot_for_cleaning(agent) {
                    CleaningSlot::Taken(held) => break held,
                    CleaningSlot::NotMade => {
                        tracing::info!(agent_id = %agent, "a sandbox is not cleared up again: another clearing up of the agent is under way");
                        return;
                    }
                    CleaningSlot::WaitMore(holder) if !waited_more => {
                        waited_more = true;
                        if holder == Holder::Turn {
                            outlast_until =
                                Some(tokio::time::Instant::now() + outlasts_turn + wait);
                        }
                    }
                    // A turn found at the first try is outlasted for as long
                    // as the tool asked: it may be waiting on what the
                    // clearing up waits on, and ends only then.
                    CleaningSlot::WaitMore(Holder::Turn)
                        if outlast_until.is_some_and(|until| tokio::time::Instant::now() < until) => {}
                    CleaningSlot::WaitMore(Holder::Turn | Holder::Close) => {
                        tracing::warn!(agent_id = %agent, "a sandbox was not cleared up again: left to the turn or the close that holds the agent");
                        return;
                    }
                    CleaningSlot::WaitMore(Holder::Other) => {
                        tracing::warn!(agent_id = %agent, "a sandbox was not cleared up again: left to the next turn or the start sweep");
                        return;
                    }
                }
            };
            let row = tokio::select! {
                biased;
                () = svc.inner.tasks.cancelled() => return,
                row = svc.inner.store.get_agent(agent) => row,
            };
            let open = match row {
                Ok(row) => row.is_some_and(|row| row.closed_at.is_none()),
                // Cleaning a run that may be gone is harmless.
                Err(_) => true,
            };
            if !open {
                return;
            }
            let again = AssertUnwindSafe(run.adapter.clean_again(&run)).catch_unwind();
            let finished = tokio::select! {
                biased;
                () = svc.inner.tasks.cancelled() => None,
                done = again => Some(done),
            };
            // The panic's text is not logged: it may hold a value.
            if matches!(finished, Some(Err(_))) {
                tracing::warn!(agent_id = %agent, "a sandbox's step after a turn failed");
            }
            drop(held);
        });
    }

    /// Answers once the daemon's start sweep of the sandbox tools is over
    /// (at once when none was begun, or no sandbox service is connected).
    async fn after_sandbox_sweep(&self) {
        if let Some(sandboxes) = self
            .programs()
            .and_then(|programs| programs.sandboxes().cloned())
        {
            sandboxes.after_sweep().await;
        }
    }

    /// Before a close: asks the tool whether `agent`'s sandbox holds work
    /// this computer lacks. Nothing is asked when `discard` is set, when the
    /// agent has no sandbox, or when its work is on this computer. A tool
    /// that cannot be resolved (not provided, turned off, no file, no
    /// repository) cannot be asked, and the close is refused.
    ///
    /// # Errors
    /// `undelivered_work`, with the tool's sentence or [`CANNOT_ASK`].
    pub(super) async fn sandbox_undelivered(
        &self,
        agent: &Agent,
        discard: bool,
    ) -> Result<(), ServiceError> {
        let Some(sandbox) = agent.sandbox else {
            return Ok(());
        };
        if discard || agent.works_on_host() {
            return Ok(());
        }
        let cannot_ask = || refuse(ContainerCode::UndeliveredWork, CANNOT_ASK);
        let kind = sandbox.provider;
        let Some(sandboxes) = self
            .programs()
            .and_then(|programs| programs.sandboxes().cloned())
        else {
            return Err(cannot_ask());
        };
        let (Ok((provider, adapter)), Some(tool)) =
            (sandboxes.provided(kind), sandboxes.tool_file(kind))
        else {
            return Err(cannot_ask());
        };
        let Ok(Some(repo)) = self.inner.store.get_repo(agent.repo_id).await else {
            return Err(cannot_ask());
        };
        let run = sandboxed_agent(agent, sandbox, repo.path, tool, provider.fixed_env(), None);
        sandboxes.after_sweep().await;
        match adapter.undelivered(&run).await {
            Undelivered::Nothing => Ok(()),
            Undelivered::Held(sentence) => Err(refuse(ContainerCode::UndeliveredWork, sentence)),
        }
    }

    /// At close: the tool's `remove` of `agent`'s sandbox (`discard`: its
    /// undelivered work may go). A tool that is not provided, is turned off,
    /// has no file or refuses is logged by the agent and the tool and left
    /// to the sweep; the close stands.
    pub(super) async fn remove_sandbox(&self, agent: &Agent, discard: bool) {
        let Some(sandbox) = agent.sandbox else {
            return;
        };
        let kind = sandbox.provider;
        let Some(programs) = self.programs() else {
            return left_to_the_sweep(agent.id, kind);
        };
        let Some(sandboxes) = programs.sandboxes() else {
            return left_to_the_sweep(agent.id, kind);
        };
        let (Ok((provider, adapter)), Some(tool)) =
            (sandboxes.provided(kind), sandboxes.tool_file(kind))
        else {
            return left_to_the_sweep(agent.id, kind);
        };
        let repository = match self.inner.store.get_repo(agent.repo_id).await {
            Ok(Some(repo)) => repo.path,
            _ => return left_to_the_sweep(agent.id, kind),
        };
        let run = sandboxed_agent(agent, sandbox, repository, tool, provider.fixed_env(), None);
        sandboxes.after_sweep().await;
        if adapter.remove(&run, discard).await.is_err() {
            left_to_the_sweep(agent.id, kind);
        }
    }
}

/// Takes back an own-copy placement whose row was not saved: the branch
/// only while it still is at `base`, and the empty folder. The caller holds
/// the repository's lock. What cannot be taken back stays, logged by agent
/// id and never with a path.
async fn take_back_own_copy(repository: &Path, agent: &Agent, base: &str) {
    take_back_own_branch(repository, agent, base).await;
    if let Err(e) = tokio::fs::remove_dir(&agent.worktree_path).await {
        tracing::warn!(agent_id = %agent.id, kind = ?e.kind(), "could not remove the folder of an unsaved agent");
    }
}

/// The branch of [`take_back_own_copy`].
async fn take_back_own_branch(repository: &Path, agent: &Agent, base: &str) {
    let (id, Some(branch)) = (agent.id, agent.branch.as_deref()) else {
        return;
    };
    let host = match HostGit::open(repository, None).await {
        Ok(host) => host,
        Err(e) => {
            tracing::warn!(agent_id = %id, "the branch of an unsaved agent was left: {}", e.line());
            return;
        }
    };
    if let Err(e) = host.delete_branch_at(branch, base).await {
        let logged = ServiceError::Git(e).logged().into_owned();
        tracing::warn!(agent_id = %id, "could not delete the branch of an unsaved agent: {logged}");
    }
}

/// An agent whose folder or worktree is made, with what its making needs
/// until its row is saved.
struct Made {
    agent: Agent,
    /// The repository's path, kept for taking the worktree back.
    repository: PathBuf,
    /// The branch or commit the worktree was cut from.
    base: Option<String>,
    /// Whether the working copy is the tool's own ([`Placed::own_copy`]).
    own_copy: bool,
    /// Holds the agent's name and colour; dropped when the making ends.
    making: Making,
}

/// The tool's `prepare` for `agent`, whose folder or worktree is made and
/// whose row is not yet saved: the agent as the tool will be given it to
/// remove again if the row is not saved (what it was made with goes to
/// `prepare` only). A refusal is the answer as the adapter gave it, and the
/// tool leaves nothing of the agent behind.
async fn prepare_sandbox(
    new: &NewSandbox,
    agent: &Agent,
    repository: &Path,
) -> Result<SandboxedAgent, ServiceError> {
    let run = sandboxed_agent(
        agent,
        new.sandbox,
        repository.to_path_buf(),
        new.ready.file.clone(),
        new.ready.provider.fixed_env(),
        Some(new.made_with.clone()),
    );
    match new.ready.adapter.prepare(&run).await {
        Ok(()) => Ok(SandboxedAgent {
            made_with: None,
            ..run
        }),
        Err(refusal) => Err(ServiceError::Sandbox(refusal)),
    }
}

/// What a making's task that did not return its answer ends as. A panic is
/// raised again (it is a bug); a cancelled task (only at the runtime's
/// shutdown) answers that the daemon is stopping.
fn sandboxed_join_failed(e: tokio::task::JoinError) -> Result<Agent, ServiceError> {
    match e.try_into_panic() {
        Ok(panic) => std::panic::resume_unwind(panic),
        Err(_cancelled) => Err(refused(
            SandboxCode::Unavailable,
            DAEMON_STOPPING.to_owned(),
        )),
    }
}

/// `agent` as the tool's adapter is given it.
fn sandboxed_agent(
    agent: &Agent,
    sandbox: AgentSandbox,
    repository: PathBuf,
    tool: PathBuf,
    fixed_env: Vec<(String, String)>,
    made_with: Option<MadeWith>,
) -> SandboxedAgent {
    SandboxedAgent {
        id: agent.id,
        kind: sandbox.provider,
        sandbox,
        isolation: agent.isolation,
        program: agent.program,
        folder: agent.worktree_path.clone(),
        repository,
        branch: agent.branch.clone(),
        tool,
        fixed_env,
        made_with,
    }
}

/// A sandbox that could not be removed at close: logged by the agent and the
/// tool, never by a path or the tool's sentence.
fn left_to_the_sweep(agent: AgentId, kind: SandboxKind) {
    tracing::warn!(
        agent_id = %agent,
        provider = %kind.word(),
        "sandbox not removed; left to the sweep"
    );
}

#[cfg(test)]
mod tests {
    use axum::http::StatusCode;

    use super::*;

    #[tokio::test]
    async fn a_cancelled_making_answers_that_the_daemon_is_stopping() {
        let task = tokio::spawn(std::future::pending::<()>());
        task.abort();
        let Err(e) = task.await else {
            panic!("a task that never ends returned");
        };
        match sandboxed_join_failed(e) {
            Err(ServiceError::Sandbox(refusal)) => {
                assert_eq!(refusal.code, SandboxCode::Unavailable);
                assert_eq!(refusal.sentence, DAEMON_STOPPING);
            }
            other => panic!("another answer: {:?}", other.map(|a| a.name)),
        }
    }

    #[tokio::test]
    async fn a_making_that_panicked_panics_again() {
        // `resume_unwind` panics the task without printing a message.
        let task = tokio::spawn(async { std::panic::resume_unwind(Box::new("a bug")) });
        let e = task
            .await
            .err()
            .unwrap_or_else(|| panic!("a task that panics returned"));
        let raised = std::panic::catch_unwind(AssertUnwindSafe(|| sandboxed_join_failed(e)));
        let payload = raised
            .err()
            .unwrap_or_else(|| panic!("the panic was turned into an answer"));
        assert_eq!(
            payload.downcast_ref::<&str>().copied(),
            Some("a bug"),
            "another panic was raised"
        );
    }

    #[test]
    fn a_sign_in_the_tool_does_not_carry_is_said_with_the_usual_warning() {
        assert_eq!(
            sign_in_not_carried(SandboxKind::StrandsBox),
            "Claude Code's sign-in on this runtime is a variable Strands Box does not carry: it carries ANTHROPIC_API_KEY or CLAUDE_CODE_OAUTH_TOKEN only. In Settings, Sign-ins, assign Claude Code a token from claude setup-token, or add ANTHROPIC_API_KEY in Settings, Secrets; every Claude Code agent of this runtime then uses that key."
        );
        assert_eq!(
            sign_in_not_carried(SandboxKind::DockerSandboxes),
            "Claude Code's sign-in on this runtime is a variable Docker Sandboxes does not carry: it carries ANTHROPIC_API_KEY only. Add ANTHROPIC_API_KEY in Settings, Secrets; every Claude Code agent of this runtime then uses that key."
        );
    }

    #[test]
    fn the_program_unsupported_sentence() {
        assert_eq!(
            program_unsupported(SandboxKind::StrandsBox, AgentProgram::Agy),
            "Strands Box does not run agy here yet. Choose Claude Code, or no sandbox."
        );
    }

    #[test]
    fn a_new_agent_s_sandbox() {
        use {Isolation::*, SandboxChoice as C, SandboxKind::*};
        assert_eq!(
            new_agent_sandbox(None, Worktree, Some(StrandsBox)).unwrap(),
            Some(StrandsBox)
        );
        assert_eq!(
            new_agent_sandbox(None, Folder, Some(DockerSandboxes)).unwrap(),
            Some(DockerSandboxes)
        );
        assert_eq!(
            new_agent_sandbox(None, Container, Some(StrandsBox)).unwrap(),
            None
        );
        assert_eq!(
            new_agent_sandbox(Some(C::None), Worktree, Some(StrandsBox)).unwrap(),
            None
        );
        assert_eq!(
            new_agent_sandbox(Some(C::DockerSandboxes), Worktree, None).unwrap(),
            Some(DockerSandboxes)
        );
        let refused = new_agent_sandbox(Some(C::StrandsBox), Container, None).unwrap_err();
        assert_eq!(
            refused.status_and_code(),
            (StatusCode::BAD_REQUEST, "sandbox_not_for_container")
        );
        assert_eq!(refused.to_string(), NOT_FOR_CONTAINER);
        assert_eq!(
            new_agent_sandbox(Some(C::None), Container, None).unwrap(),
            None
        );
    }
}
