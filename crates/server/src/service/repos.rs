use super::*;

/// Takes back what creating `agent` made in the user's repository, for an
/// agent whose row could not be saved: its worktree, then its branch, while
/// that holds no commit `base` does not. Left alone, the branch would take
/// the name the next start wants. Best effort: what cannot be removed stays,
/// and is logged. Its caller holds the repository's git lock
/// ([`crate::repo_coord::RepoCoordinator::git_lock_of`]): a tokio mutex is
/// not re-entrant, so this never takes it.
pub(super) async fn discard_unsaved(repo_root: &Path, agent: &Agent, base: &str) {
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

impl AgentService {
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
        self.inner.repo_coord.add_repo(path, choice).await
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
        self.inner.repo_coord.set_source_control(id, on).await
    }
}
