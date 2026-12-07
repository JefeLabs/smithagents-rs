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
            None => self.inner.store.agent_defaults().await?.program,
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
    pub(super) async fn create_agent_at(
        &self,
        repo_id: RepoId,
        opts: CreateAgentOptions,
        commit: Option<String>,
    ) -> Result<Agent, ServiceError> {
        // Held from name/color selection through the insert.
        self.inner
            .repo_coord
            .with_create_lock(|| async {
                let store = &self.inner.store;
                let repo = store
                    .get_repo(repo_id)
                    .await?
                    .ok_or(ServiceError::RepoNotFound)?;
                let open = store.list_agents(false).await?;
                // The container agents being made count as taken too.
                let (names, colors) = self.inner.taken(&open);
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
                        crate::repo_coord::require_folder(&repo.path).await?;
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
                        let worktree_path = git::create_worktree_with(
                            &repo.path, &worktrees, &branch, &base, checkout,
                        )
                        .await?;
                        (worktree_path, Some(branch), Some(base))
                    }
                };
                // Where plan 2 puts its choice of isolation.
                let isolation = if branch.is_some() {
                    Isolation::Worktree
                } else {
                    Isolation::Folder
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
                    isolation,
                    delivery: None,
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
            })
            .await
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
        self.inner.store.close_agent(id, Utc::now()).await?;
        self.inner
            .bus
            .publish(EventKind::AgentClosed { agent_id: id });
        if in_container {
            self.remove_container_work(&agent, engine_file.as_deref())
                .await;
        }
        Ok(())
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

/// `agent/<lowercase name, spaces as dashes>-<first 8 hex digits of the id>`.
pub(super) fn agent_branch(name: &str, id: AgentId) -> String {
    let slug = name.to_lowercase().replace(' ', "-");
    let hex = id.0.simple().to_string();
    format!("agent/{slug}-{}", &hex[..8])
}
