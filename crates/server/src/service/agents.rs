use std::path::PathBuf;

use smithagents_core::sandbox::SandboxChoice;

use super::sandboxes::new_agent_sandbox;
use super::*;

impl AgentService {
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
        if opts.isolation == Isolation::Container {
            return self.create_container_agent(repo_id, opts).await;
        }
        self.create_agent_at(repo_id, opts, None).await
    }

    /// An agent of `program`, or of the runtime's default program, with the
    /// isolation decided first ([`new_agent_isolation`]). A worktree or
    /// folder agent is refused with `ProgramUnavailable` (the New agent
    /// sentence) before anything is made when the program status says it
    /// cannot run, and the status is not asked at all when none is
    /// connected. A container agent's program is checked by its binding in
    /// `create_container_agent`, not by `runnable`: it needs no program on
    /// this computer. Then the agent is made as [`Self::create_agent`] (no
    /// `base`) or [`Self::create_agent_from_branch`] (`base`) makes one,
    /// with that program.
    ///
    /// # Errors
    ///
    /// As [`Self::create_agent_with`]; `invalid_isolation`; the container
    /// refusals.
    pub async fn create_agent_with_program(
        &self,
        repo_id: RepoId,
        base: Option<&str>,
        program: Option<AgentProgram>,
        isolation: Option<Isolation>,
    ) -> Result<Agent, ServiceError> {
        self.create_agent_with_sandbox(repo_id, base, program, isolation, None)
            .await
    }

    /// As [`Self::create_agent_with_program`], with the sandbox asked for
    /// (`None`: the default). The sandbox is decided right after the
    /// isolation, before the program is looked at: a named sandbox for a
    /// container agent is refused before anything else is.
    ///
    /// # Errors
    ///
    /// As [`Self::create_agent_with_program`]; the sandbox refusals
    /// (`sandbox_*`).
    pub async fn create_agent_with_sandbox(
        &self,
        repo_id: RepoId,
        base: Option<&str>,
        program: Option<AgentProgram>,
        isolation: Option<Isolation>,
        sandbox: Option<SandboxChoice>,
    ) -> Result<Agent, ServiceError> {
        let repo = self
            .inner
            .store
            .get_repo(repo_id)
            .await?
            .ok_or(ServiceError::RepoNotFound)?;
        let defaults = self.inner.store.agent_defaults().await?;
        let program = program.unwrap_or(defaults.program);
        let isolation = new_agent_isolation(
            isolation,
            repo.is_plain(),
            base.is_some(),
            defaults.isolation.default,
        )?;
        let in_container = isolation == Isolation::Container;
        let sandbox = new_agent_sandbox(sandbox, isolation, defaults.isolation.sandbox.default)?;
        if !in_container {
            if let Some(programs) = self.programs() {
                // A sandbox that brings its own program needs none on this
                // computer: only the program's binding must allow it.
                let checked = if sandbox.is_some_and(SandboxKind::runs_its_own_program) {
                    programs.binding(program).map(|_| ())
                } else {
                    programs.runnable(program).await.map(|_| ())
                };
                if let Err(unusable) = checked {
                    let refused = ServiceError::ProgramUnavailable(unusable.for_new_agent());
                    tracing::debug!("{}", refused.logged());
                    return Err(refused);
                }
            }
        }
        // A folder or worktree agent is decided by `create_agent_at`, by the
        // repository.
        let opts = CreateAgentOptions {
            program,
            isolation: if in_container {
                Isolation::Container
            } else {
                Isolation::Worktree
            },
            sandbox,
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
    pub(super) async fn create_agent_at(
        &self,
        repo_id: RepoId,
        opts: CreateAgentOptions,
        commit: Option<String>,
    ) -> Result<Agent, ServiceError> {
        // The sandbox's checks come before the lock and before anything is
        // made, and nothing unsandboxed is made under a sandbox that was
        // asked for: a refusal here leaves nothing behind.
        let sandbox = self.check_sandbox_of(repo_id, &opts).await?;
        // A sandboxed agent is made in a task of its own, and the tool's
        // set-up runs outside the creation lock.
        if let Some(new) = sandbox {
            return self
                .create_sandboxed_agent(repo_id, opts, commit, new)
                .await;
        }
        // The repository's own lock comes first (lock order: a repository's
        // lock, then the repositories' lock, then the creation lock), so a
        // sandbox's start in this repository holds this repository's
        // worktrees and no other repository's. It is read again under the
        // creation lock, as it must be.
        let repo = self
            .inner
            .store
            .get_repo(repo_id)
            .await?
            .ok_or(ServiceError::RepoNotFound)?;
        let _git = self.inner.repo_coord.git_lock_of(&repo).await;
        // Held from name/color selection through the insert.
        self.inner
            .repo_coord
            .with_create_lock(|| async {
                let store = &self.inner.store;
                let repo = store
                    .get_repo(repo_id)
                    .await?
                    .ok_or(ServiceError::RepoNotFound)?;
                if !repo.is_plain() {
                    crate::repo_coord::refuse_repo_under_folder_agents(
                        store,
                        Some(repo.id),
                        &repo.path,
                        crate::repo_coord::GIT_FOLDER_OPEN,
                        crate::repo_coord::COULD_NOT_CHECK,
                    )
                    .await?;
                }
                let open = store.list_agents(false).await?;
                // The container agents being made count as taken too.
                let (names, colors) = self.inner.taken(&open);
                let name = next_agent_name(&PLANETS, &names);
                let color = next_color(&colors);
                let id = AgentId::new();
                let placed = self
                    .place_new_agent(&repo, &opts, commit, id, &name, false)
                    .await?;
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
                    sandbox: None,
                };
                let inserted = store
                    .insert_agent_with_append(&agent, opts.system_prompt_append.as_deref())
                    .await;
                if let Err(e) = inserted {
                    if let Some(base) = &placed.base {
                        discard_unsaved(&repo.path, &agent, base).await;
                    }
                    return Err(e.into());
                }
                self.inner
                    .bus
                    .publish(EventKind::AgentCreated(agent.clone()));
                Ok(agent)
            })
            .await
    }

    /// Makes the folder or the worktree of the agent `id` named `name` in
    /// `repo`; the caller holds the creation lock. A repository with source
    /// control gets a worktree on a new branch: `opts.branch`, else
    /// [`agent_branch`], and with `branch_folder` the branch in a folder of
    /// the agent's own ([`boxed_branch`]), whose name is checked again before
    /// git runs. A plain repository's agent works in the folder itself and no
    /// git runs.
    pub(super) async fn place_new_agent(
        &self,
        repo: &Repo,
        opts: &CreateAgentOptions,
        commit: Option<String>,
        id: AgentId,
        name: &str,
        branch_folder: bool,
    ) -> Result<Placed, ServiceError> {
        let Some(default_branch) = repo.default_branch() else {
            // A plain repository: the agent works in the folder itself, and
            // no git runs.
            if opts.branch.is_some() || opts.base.is_some() || commit.is_some() {
                return Err(ServiceError::NeedsSourceControl);
            }
            crate::repo_coord::require_folder(&repo.path).await?;
            return Ok(Placed {
                worktree_path: repo.path.clone(),
                branch: None,
                base: None,
                own_copy: false,
            });
        };
        let branch = if branch_folder {
            let branch = boxed_branch(opts.branch.as_deref(), name, id);
            if branch.len() > smithagents_core::agent::MAX_BRANCH_BYTES
                || !git::is_valid_branch_name(&repo.path, &branch).await?
            {
                return Err(ServiceError::InvalidBranch);
            }
            branch
        } else {
            opts.branch
                .clone()
                .unwrap_or_else(|| agent_branch(name, id))
        };
        let worktrees = self.inner.paths.repo_worktrees_dir(repo);
        // Fully qualified, so a tag or remote-tracking ref of the same name is
        // never taken instead.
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
            git::create_worktree_with(&repo.path, &worktrees, &branch, &base, checkout).await?;
        Ok(Placed {
            worktree_path,
            branch: Some(branch),
            base: Some(base),
            own_copy: false,
        })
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
    pub(super) async fn create_agent_from_branch_with(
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
        if opts.isolation == Isolation::Container {
            return Err(super::containers::refuse(
                super::ContainerCode::FromBranch,
                super::FROM_BRANCH,
            ));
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

    /// Marks the agent closed, freeing its name and color. A worktree agent's
    /// worktree is kept; a container agent's volumes are removed (see
    /// [`Self::close_agent_with`]). Closing while a turn runs is not
    /// supported and returns `TurnInProgress`.
    ///
    /// This is `close_agent_with(id, false)`: the internal closers' and the
    /// old route's call.
    ///
    /// # Errors
    ///
    /// As [`Self::close_agent_with`].
    pub async fn close_agent(&self, id: AgentId) -> Result<(), ServiceError> {
        self.close_agent_with(id, false).await
    }

    /// Closes the agent. A container agent's volumes are asked first: work
    /// not delivered refuses `undelivered_work` unless `discard_undelivered`;
    /// an engine that cannot answer refuses with the code `undelivered_work`
    /// and the engine's sentence unless `discard_undelivered`; a work volume
    /// the engine positively did not list holds nothing and is no refusal.
    /// After the row is closed both volumes are removed (best effort, logged
    /// by agent id) and the agent's folder with them.
    ///
    /// # Errors
    ///
    /// `agent_not_found`, `agent_closed`, `turn_in_progress` as today;
    /// `undelivered_work`; the store's.
    pub async fn close_agent_with(
        &self,
        id: AgentId,
        discard_undelivered: bool,
    ) -> Result<(), ServiceError> {
        let _reservation = self.reserve(id, Slot::Closing)?;
        let agent = self.open_agent(id).await?;
        let in_container = super::containers::is_container(&agent);
        let engine_file = if in_container {
            self.ask_before_close(&agent, discard_undelivered).await?
        } else {
            None
        };
        self.sandbox_undelivered(&agent, discard_undelivered)
            .await?;
        self.inner.store.close_agent(id, Utc::now()).await?;
        self.inner.key_sources().forget(id);
        self.inner
            .bus
            .publish(EventKind::AgentClosed { agent_id: id });
        if in_container {
            self.remove_container_work(&agent, engine_file.as_deref())
                .await;
        }
        self.remove_sandbox(&agent, discard_undelivered).await;
        Ok(())
    }

    /// The gate of `program`'s starts, taken on its shared side: an intent's
    /// start or a polish pass holds the guard from before it resolves the
    /// program's environment until it has ended (a local, so every early
    /// return and a panic release it). It waits while
    /// [`Self::quiet_program`]'s window is open, and so does not resolve
    /// under one record and run under the next.
    pub(crate) async fn start_gate(&self, program: AgentProgram) -> StartGate {
        self.gate_of(program).read_owned().await
    }

    fn gate_of(&self, program: AgentProgram) -> Arc<tokio::sync::RwLock<()>> {
        self.inner.start_gates.of(program)
    }

    /// Closes `program`'s start gate and reserves every open host agent of it
    /// with [`Slot::SignInChange`], for a change of its sign-in folder (a
    /// container agent, which does not use this machine's sign-in folder and
    /// keeps its session in its own volume, is left out by
    /// `Store::open_agents_of`):
    /// a message to one of them is refused as for a turn in flight, and a
    /// start of the program waits at the gate. The window holds until the
    /// returned guard is dropped (on success, on an error, on a panic and
    /// when the caller's future is dropped), after the caller has kept its
    /// change and forgotten the sessions of [`QuietProgram::agents`] in the
    /// same transaction.
    ///
    /// Refused with `TurnInProgress`, and nothing taken, while a start or a
    /// polish pass of the program is in flight or a turn (or a close) of
    /// one of its agents is.
    ///
    /// Known gap: an agent made after the open agents were listed is not
    /// reserved, so a message to it in the window runs one turn under the
    /// old record.
    ///
    /// # Errors
    ///
    /// `TurnInProgress` when something of the program is in flight, and the
    /// store's error when the open agents cannot be read.
    pub async fn quiet_program(&self, program: AgentProgram) -> Result<QuietProgram, ServiceError> {
        let gate = self
            .gate_of(program)
            .try_write_owned()
            .map_err(|_| ServiceError::TurnInProgress)?;
        let open = self.inner.store.open_agents_of(program).await?;
        let mut reservations = Vec::with_capacity(open.len());
        for agent in &open {
            // A refusal drops what was taken, with the gate.
            let held = self
                .reserve(agent.id, Slot::SignInChange)
                .map_err(|_| ServiceError::TurnInProgress)?;
            reservations.push(held);
        }
        Ok(QuietProgram {
            agents: open.iter().map(|agent| agent.id).collect(),
            _reservations: reservations,
            _gate: gate,
        })
    }

    /// Loads an agent that exists and is not closed.
    pub(super) async fn open_agent(&self, id: AgentId) -> Result<Agent, ServiceError> {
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
}

/// What [`AgentService::place_new_agent`] made: where the agent works, its
/// branch, and the branch or commit that one was made from.
pub(super) struct Placed {
    pub(super) worktree_path: PathBuf,
    pub(super) branch: Option<String>,
    pub(super) base: Option<String>,
    /// The agent's working copy is its tool's own: only the branch (at
    /// `base`) and an empty folder were made here, and no worktree.
    pub(super) own_copy: bool,
}

impl Placed {
    /// A worktree on a branch, else the repository's folder itself.
    pub(super) fn isolation(&self) -> Isolation {
        if self.branch.is_some() {
            Isolation::Worktree
        } else {
            Isolation::Folder
        }
    }
}

/// The isolation of a new agent (decision 14). `asked` is the request's;
/// absent, a plain repository's agent works in its folder, one from a `base`
/// (`from_branch`) in a worktree, and any other as `default`, which a `folder`
/// stored by hand (plan 1 passes stored values through unchecked) reads as
/// `worktree` on a repository with source control. Asked, `folder` on a
/// repository with source control is `InvalidIsolation`, and `worktree` or
/// `container` on a plain one is `NeedsSourceControl`. A container agent
/// from a `base` is made here as asked and refused `container_from_branch`
/// by [`AgentService::create_agent_from_branch_with`].
///
/// # Errors
///
/// `InvalidIsolation` and `NeedsSourceControl`, as above.
pub(super) fn new_agent_isolation(
    asked: Option<Isolation>,
    plain: bool,
    from_branch: bool,
    default: Isolation,
) -> Result<Isolation, ServiceError> {
    if plain {
        return match asked {
            None | Some(Isolation::Folder) => Ok(Isolation::Folder),
            Some(_) => Err(ServiceError::NeedsSourceControl),
        };
    }
    match asked {
        Some(Isolation::Folder) => Err(ServiceError::InvalidIsolation),
        Some(chosen) => Ok(chosen),
        None if from_branch => Ok(Isolation::Worktree),
        None => Ok(match default {
            Isolation::Folder => Isolation::Worktree,
            other => other,
        }),
    }
}

/// `agent/<lowercase name, spaces as dashes>-<first 8 hex digits of the id>`.
pub(super) fn agent_branch(name: &str, id: AgentId) -> String {
    let hex = id.0.simple().to_string();
    format!("agent/{}-{}", name_slug(name), &hex[..8])
}

/// The lowercase name with its spaces as dashes.
fn name_slug(name: &str) -> String {
    name.to_lowercase().replace(' ', "-")
}

/// The branch of a worktree agent whose tool is given the branch's folder:
/// `agent/<h>/<slug of name>` when none is `chosen`, else the chosen name with
/// `<h>` as the folder after its first segment (`a/b` is `a/<h>/b`; one segment
/// `b` is `agent/<h>/b`). `h` is the first 8 hex digits of the agent id, so no
/// other agent's branch is in the folder.
pub(super) fn boxed_branch(chosen: Option<&str>, name: &str, id: AgentId) -> String {
    let hex = id.0.simple().to_string();
    let h = &hex[..8];
    match chosen {
        None => format!("agent/{h}/{}", name_slug(name)),
        Some(chosen) => match chosen.split_once('/') {
            Some((first, rest)) => format!("{first}/{h}/{rest}"),
            None => format!("agent/{h}/{chosen}"),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Isolation::{Container, Folder, Worktree};

    /// The row's answer: the isolation, or the refusal's code.
    fn decided(
        asked: Option<Isolation>,
        plain: bool,
        from_branch: bool,
        default: Isolation,
    ) -> Result<Isolation, &'static str> {
        new_agent_isolation(asked, plain, from_branch, default)
            .map_err(|refused| refused.status_and_code().1)
    }

    #[test]
    fn a_new_agent_s_isolation_is_decided_by_decision_14() {
        let invalid = Err("invalid_isolation");
        let needs = Err("needs_source_control");
        let rows = [
            (None, true, false, Container, Ok(Folder)),
            (None, false, false, Container, Ok(Container)),
            (None, false, true, Container, Ok(Worktree)),
            (None, false, false, Worktree, Ok(Worktree)),
            // A `folder` default stored by hand reads as a worktree.
            (None, false, false, Folder, Ok(Worktree)),
            (Some(Folder), true, false, Container, Ok(Folder)),
            (Some(Folder), false, false, Worktree, invalid),
            (Some(Worktree), false, false, Container, Ok(Worktree)),
            (Some(Worktree), true, false, Worktree, needs),
            (Some(Container), true, false, Worktree, needs),
            (Some(Container), false, false, Worktree, Ok(Container)),
            // `create_agent_from_branch_with` refuses this one `container_from_branch`, later.
            (Some(Container), false, true, Worktree, Ok(Container)),
        ];
        for (asked, plain, from_branch, default, answer) in rows {
            assert_eq!(
                decided(asked, plain, from_branch, default),
                answer,
                "{asked:?} plain {plain} from a branch {from_branch} default {default:?}"
            );
        }
    }

    #[test]
    fn a_boxed_branch_gets_a_folder_of_the_agent_s_own() {
        let id = AgentId::new();
        let h = &id.0.simple().to_string()[..8];
        assert_eq!(
            boxed_branch(None, "Mercury", id),
            format!("agent/{h}/mercury")
        );
        assert_eq!(
            boxed_branch(Some("intent/fix-login"), "Mercury", id),
            format!("intent/{h}/fix-login")
        );
        assert_eq!(
            boxed_branch(Some("intent/fix-login-1a2b"), "Mercury", id),
            format!("intent/{h}/fix-login-1a2b")
        );
        assert_eq!(
            boxed_branch(Some("fix"), "Mercury", id),
            format!("agent/{h}/fix")
        );
        // A name with a space is slugged as every agent's branch is.
        assert_eq!(
            boxed_branch(None, "Alpha Centauri", id),
            format!("agent/{h}/alpha-centauri")
        );
    }

    #[test]
    fn the_refusal_of_a_folder_carries_the_designs_sentence() {
        let refused = new_agent_isolation(Some(Folder), false, false, Worktree)
            .expect_err("a folder on a repository with source control is refused");
        assert_eq!(refused.to_string(), INVALID_ISOLATION);
        assert_eq!(refused.logged(), INVALID_ISOLATION);
    }
}
