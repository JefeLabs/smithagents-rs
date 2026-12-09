//! Repository mutation coordinator shared across services.
//!
//! Serializes repository additions, source-control switches, and cross-service
//! checks (e.g., feedback settings / feedback-intent creation) without exposing
//! raw lock guards across service boundaries.

use std::future::Future;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use chrono::Utc;
use smithagents_core::agent::{AddSourceControl, Repo, SourceControl};
use smithagents_core::ids::RepoId;

use crate::git::{self, GitError};
use crate::paths::Paths;
use crate::repo_lock::{RepoGuard, RepoLocks};
use crate::service::ServiceError;
use crate::store::{Store, StoreError};

/// Lock order: a repository's git lock (`git_locks`), then `repos_lock`, then
/// `create_lock`. No git lock is taken while either of the two is held.
struct Inner {
    store: Store,
    paths: Paths,
    /// One lock per repository (see [`RepoLocks`]), held by every writer of a
    /// repository's own git folder that can run long: a worktree's creation
    /// and its take-back, and a Docker Sandboxes agent's sandbox calls. Taken
    /// before `repos_lock` and `create_lock`, never while either is held.
    git_locks: RepoLocks,
    /// Serializes adding repositories and switching their source control, so
    /// two callers cannot both pass the overlap check or switch while feedback
    /// checks source control.
    repos_lock: tokio::sync::Mutex<()>,
    /// Serializes `create_agent` so concurrent creates never pick the same name
    /// or color, and prevents an agent from being created while
    /// `set_source_control` checks open agents. Held by every agent creation
    /// (host, sandboxed, container: choosing, placing and saving), by
    /// `set_source_control`, and by `add_repo` around its folder check and the
    /// insert, so a sandboxed folder agent's save and a registration with
    /// source control meet either each other's check or each other's row.
    /// Lock order: `repos_lock` -> `create_lock`; nothing holding
    /// `create_lock` takes `repos_lock`.
    create_lock: tokio::sync::Mutex<()>,
}

/// Shared coordinator for repository mutations and lock-protected checks.
#[derive(Clone)]
pub struct RepoCoordinator {
    inner: Arc<Inner>,
}

impl RepoCoordinator {
    pub fn new(store: Store, paths: Paths) -> Self {
        Self {
            inner: Arc::new(Inner {
                store,
                paths,
                git_locks: RepoLocks::new(),
                repos_lock: tokio::sync::Mutex::new(()),
                create_lock: tokio::sync::Mutex::new(()),
            }),
        }
    }

    /// The per-repository locks, for a writer that holds one for a call.
    #[must_use]
    pub fn git_locks(&self) -> RepoLocks {
        self.inner.git_locks.clone()
    }

    /// `repo`'s git lock, waited for; `None` for a repository with no source
    /// control, where no git runs. Taken before [`Self::with_repo_lock`] and
    /// [`Self::with_create_lock`], never inside either.
    pub(crate) async fn git_lock_of(&self, repo: &Repo) -> Option<RepoGuard> {
        if repo.is_plain() {
            return None;
        }
        Some(self.inner.git_locks.lock(&repo.path).await)
    }

    /// Runs `f` while holding the repository mutation lock.
    pub async fn with_repo_lock<F, Fut, T>(&self, f: F) -> T
    where
        F: FnOnce() -> Fut,
        Fut: Future<Output = T>,
    {
        let _guard = self.inner.repos_lock.lock().await;
        f().await
    }

    /// Runs `f` while holding the agent-creation lock.
    pub(crate) async fn with_create_lock<F, Fut, T>(&self, f: F) -> T
    where
        F: FnOnce() -> Fut,
        Fut: Future<Output = T>,
    {
        let _guard = self.inner.create_lock.lock().await;
        f().await
    }

    /// Registers the folder at `path` as a repository under `choice`.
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
                // The folder itself cannot be one a sandboxed folder agent
                // works in: `refuse_overlap` keeps a new repository off every
                // plain registration. Not checked here is what the person's
                // own configured hooks do at the first commit.
                require_git().await?;
                self.refuse_overlap(&path, false, None).await?;
                let info = git::init_repo(&path).await?;
                (info.root, Some(git_of(info.default_branch)))
            }
        };
        // Taken once git has answered, around the check and the insert only,
        // so a sandboxed folder agent being saved meets either the check or
        // the new row.
        let _no_new_agent = self.inner.create_lock.lock().await;
        if choice == AddSourceControl::Git {
            refuse_repo_under_folder_agents(
                &self.inner.store,
                None,
                &path,
                GIT_FOLDER_OPEN_ADDING,
                COULD_NOT_READ_NEW,
            )
            .await?;
        }
        let repo = Repo {
            id: RepoId::new(),
            path,
            source_control,
            created_at: Utc::now(),
        };
        self.inner.store.insert_repo(&repo).await?;
        Ok(repo)
    }

    /// Turns source control on (`on`) or off for repository `id`.
    pub async fn set_source_control(&self, id: RepoId, on: bool) -> Result<Repo, ServiceError> {
        let _serialized = self.inner.repos_lock.lock().await;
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
        if store.has_open_agent_in_repo(id).await? {
            return Err(ServiceError::RepoInUse);
        }
        let source_control = if on {
            require_git().await?;
            let info = git::validate_repo(&repo.path).await?;
            if canonical(&info.root).await != canonical(&repo.path).await {
                return Err(GitError::NotRepoRoot.into());
            }
            refuse_repo_under_folder_agents(
                store,
                Some(id),
                &repo.path,
                GIT_FOLDER_OPEN_SWITCHING,
                COULD_NOT_READ_NEW,
            )
            .await?;
            Some(git_of(info.default_branch))
        } else {
            self.refuse_overlap(&repo.path, true, Some(id)).await?;
            if store.has_open_feedback_intent_in_repo(id).await? {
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
}

fn git_of(default_branch: String) -> SourceControl {
    SourceControl::Git { default_branch }
}

async fn require_git() -> Result<(), ServiceError> {
    if git::is_installed().await {
        Ok(())
    } else {
        Err(GitError::NotInstalled.into())
    }
}

pub(crate) async fn require_folder(path: &Path) -> Result<(), ServiceError> {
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

pub(crate) async fn canonical(path: &Path) -> PathBuf {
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

fn overlaps(a: &Path, b: &Path) -> bool {
    a.starts_with(b) || b.starts_with(a)
}

/// The sentence of `sandbox_folder_refused` for a folder that holds, or lies inside, a folder the git of a registered repository runs from.
pub(crate) const GIT_FOLDER_HELD: &str = "This folder holds, or lies inside, a folder the git of a repository registered with source control runs from (its git folder, its hooks folder or its own folder), which an agent in a sandbox could change. Choose another folder, or choose no sandbox.";

/// The sentence of `sandbox_folder_refused` when a registered repository cannot be read.
pub(crate) const COULD_NOT_CHECK: &str = "A repository registered with source control could not be read. Check that its folder is there, or turn its source control off.";

/// The same, for a repository being added or given source control.
pub(crate) const COULD_NOT_READ_NEW: &str = "This repository's git folder could not be read, so it could not be checked against the agents in a sandbox. Check the repository, or close those agents first.";

/// The sentence of `sandbox_folder_refused` for a repository one of whose git folders an open sandboxed folder agent holds or lies inside, at a creation.
pub(crate) const GIT_FOLDER_OPEN: &str = "An agent in a sandbox works in a folder that holds, or lies inside, a folder this repository's git runs from (its git folder, its hooks folder or its own folder). Close that agent before making an agent here.";

/// The same, at a registration.
pub(crate) const GIT_FOLDER_OPEN_ADDING: &str = "An agent in a sandbox works in a folder that holds, or lies inside, a folder this repository's git runs from (its git folder, its hooks folder or its own folder). Close that agent before adding the repository with source control.";

/// The same, when source control is turned on for a repository already added.
pub(crate) const GIT_FOLDER_OPEN_SWITCHING: &str = "An agent in a sandbox works in a folder that holds, or lies inside, a folder this repository's git runs from (its git folder, its hooks folder or its own folder). Close that agent before turning source control on.";

fn folder_refused(sentence: &str) -> ServiceError {
    ServiceError::Sandbox(crate::sandbox::SandboxRefusal {
        code: crate::sandbox::SandboxCode::FolderRefused,
        sentence: sentence.to_owned(),
    })
}

/// A path made absolute without following links: `.` is dropped and `..`
/// goes up, as written.
fn lexical(base: &Path, path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for part in base.join(path).components() {
        match part {
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir => {}
            part => out.push(part),
        }
    }
    out
}

/// One part of a path being walked.
enum Part {
    Root(PathBuf),
    Up,
    Name(std::ffi::OsString),
}

fn parts_of(path: &Path) -> Vec<Part> {
    path.components()
        .filter_map(|part| match part {
            Component::Prefix(_) | Component::RootDir => Some(Part::Root(PathBuf::from("/"))),
            Component::CurDir => None,
            Component::ParentDir => Some(Part::Up),
            Component::Normal(name) => Some(Part::Name(name.to_owned())),
        })
        .collect()
}

/// How a [`walk`] ended.
#[derive(Debug)]
pub(crate) enum Walked {
    /// A step lay inside one of the folders asked about.
    Entered,
    /// Every step lay outside them; this is where the path ends.
    Ends(PathBuf),
}

/// A walk that could not finish: a link loop, too many links, or a link or
/// folder that could not be read.
#[derive(Debug)]
pub(crate) struct WalkFailed;

/// The most links a walk follows.
const MAX_LINKS: usize = 40;

/// Resolves the absolute `path` the way `realpath` does, one part and one
/// link at a time, and stops at the first step that lies inside one of
/// `inside` (the folder itself included): what a link inside a folder says is
/// never read, so the answer depends on nothing the agent in it can change.
/// `..` is never collapsed before walking (it goes up from where the walk is,
/// after any link); a relative link is joined onto its own parent folder. A
/// missing part ends the checking of links and the rest is taken as written.
/// A step that only holds a folder (an ancestor reached through a link) does
/// not stop the walk.
pub(crate) async fn walk(path: &Path, inside: &[PathBuf]) -> Result<Walked, WalkFailed> {
    let entered = |at: &Path| inside.iter().any(|folder| at.starts_with(folder));
    let mut cur = PathBuf::new();
    let mut pending: std::collections::VecDeque<Part> = parts_of(path).into();
    let (mut links, mut missing) = (0, false);
    while let Some(part) = pending.pop_front() {
        match part {
            Part::Root(root) => cur = root,
            Part::Up => {
                cur.pop();
                if entered(&cur) {
                    return Ok(Walked::Entered);
                }
            }
            Part::Name(name) => {
                cur.push(name);
                if entered(&cur) {
                    return Ok(Walked::Entered);
                }
                if missing {
                    continue;
                }
                match tokio::fs::symlink_metadata(&cur).await {
                    Ok(meta) if meta.file_type().is_symlink() => {
                        links += 1;
                        if links > MAX_LINKS {
                            return Err(WalkFailed);
                        }
                        let target = tokio::fs::read_link(&cur).await.map_err(|_| WalkFailed)?;
                        cur.pop();
                        for part in parts_of(&target).into_iter().rev() {
                            pending.push_front(part);
                        }
                    }
                    Ok(_) => {}
                    Err(e)
                        if matches!(
                            e.kind(),
                            std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
                        ) =>
                    {
                        missing = true;
                    }
                    Err(_) => return Err(WalkFailed),
                }
            }
        }
    }
    Ok(Walked::Ends(cur))
}

/// The paths a repository's `.git` names, as written and joined onto the
/// repository's folder: the git folder a linked worktree's `.git` FILE names,
/// and the target of a `.git` that is itself a link. Nothing for a `.git`
/// folder (it lies inside `repo_path`) or none.
async fn dot_git_names(repo_path: &Path) -> Result<Vec<PathBuf>, GitError> {
    let file = repo_path.join(".git");
    let mut names = Vec::new();
    match tokio::fs::symlink_metadata(&file).await {
        Ok(meta) if meta.file_type().is_symlink() => {
            let target = tokio::fs::read_link(&file).await.map_err(GitError::Io)?;
            names.push(repo_path.join(target));
        }
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(names),
        Err(e) => return Err(GitError::Io(e)),
    }
    match tokio::fs::metadata(&file).await {
        Ok(meta) if meta.is_file() => {}
        Ok(_) => return Ok(names),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(names),
        Err(e) => return Err(GitError::Io(e)),
    }
    let text = tokio::fs::read_to_string(&file)
        .await
        .map_err(GitError::Io)?;
    let named = text
        .lines()
        .next()
        .and_then(|line| line.strip_prefix("gitdir:"))
        .map(str::trim)
        .filter(|named| !named.is_empty())
        .ok_or(GitError::Failed { status: None })?;
    names.push(repo_path.join(named));
    Ok(names)
}

/// The folders whose content decides what the git of one repository runs.
struct GitFolders {
    /// Compared with a folder agent's folder: held or lain inside.
    compared: Vec<PathBuf>,
    /// Walked link by link ([`walk`]), as written.
    walked: Vec<PathBuf>,
}

/// Every folder whose content decides what the git of the repository at
/// `repo_path` runs: its own folder, the git folder it resolves to and
/// shares, and the hooks folder git uses; and, as written, the hooks folder
/// and what its `.git` names. The common folder and the one git resolves lie
/// under files an agent in the repository's folder can write, and a link in
/// that folder can hide the rest, so the names are walked ([`walk`]) and
/// compared lexically too.
async fn git_folders(repo_path: &Path) -> Result<GitFolders, GitError> {
    let repo_path = canonical(repo_path).await;
    let hooks = git::hooks_dir(&repo_path).await?;
    let mut walked = dot_git_names(&repo_path).await?;
    walked.push(hooks);
    let mut compared = vec![
        repo_path.clone(),
        canonical(&git::common_dir(&repo_path).await?).await,
        canonical(&git::git_dir(&repo_path).await?).await,
    ];
    for name in &walked {
        compared.push(canonical(name).await);
        compared.push(lexical(&repo_path, name));
    }
    Ok(GitFolders { compared, walked })
}

fn overlaps_any(folder: &Path, folders: &[PathBuf]) -> bool {
    folders.iter().any(|other| overlaps(folder, other))
}

/// Whether the git folders of `git` touch `folders`: one is held, or lain
/// inside, by a compared folder, or a walk enters one or ends holding or
/// inside one. A walk that fails is an error.
async fn touches(folders: &[PathBuf], git: &GitFolders) -> Result<bool, WalkFailed> {
    if folders.iter().any(|f| overlaps_any(f, &git.compared)) {
        return Ok(true);
    }
    for name in &git.walked {
        match walk(name, folders).await? {
            Walked::Entered => return Ok(true),
            Walked::Ends(end) => {
                if folders.iter().any(|f| overlaps(&end, f)) {
                    return Ok(true);
                }
            }
        }
    }
    Ok(false)
}

/// Refuses a folder for a sandboxed folder agent when it holds, or lies
/// inside, a folder the git of a repository registered with source control
/// runs from (see [`git_folders`]): the agent works in its folder read-write
/// and could change what that git then runs. A registration whose folder is
/// not there is skipped, since no git can run there; one that git cannot read
/// refuses (logged by id), since it cannot be ruled out. The caller holds the
/// creation lock.
pub(crate) async fn refuse_folder_over_registered(
    store: &Store,
    folder: &Path,
) -> Result<(), ServiceError> {
    let folder = canonical(folder).await;
    for other in store.list_repos().await? {
        if other.is_plain() || matches!(tokio::fs::try_exists(&other.path).await, Ok(false)) {
            continue;
        }
        let touched = match git_folders(&other.path).await {
            Ok(git) => touches(std::slice::from_ref(&folder), &git).await.ok(),
            Err(_) => None,
        };
        match touched {
            Some(true) => return Err(folder_refused(GIT_FOLDER_HELD)),
            Some(false) => {}
            None => {
                tracing::warn!(repo_id = %other.id, "a repository's git folders could not be read");
                return Err(folder_refused(COULD_NOT_CHECK));
            }
        }
    }
    Ok(())
}

/// Refuses, with `sentence`, while an open sandboxed folder agent works in a
/// folder that holds, or lies inside, a folder the git of the repository at
/// `repo_path` runs from. With no such agent open nothing is asked of git;
/// with one, a repository git cannot read refuses. The caller holds the
/// creation lock.
pub(crate) async fn refuse_repo_under_folder_agents(
    store: &Store,
    repo_id: Option<RepoId>,
    repo_path: &Path,
    sentence: &str,
    unreadable: &str,
) -> Result<(), ServiceError> {
    let open = open_sandboxed_folder_agents(store).await?;
    if open.is_empty() {
        return Ok(());
    }
    // Recorded only when known: a registration has no id yet.
    let repo = repo_id.map(tracing::field::display);
    let Ok(git) = git_folders(repo_path).await else {
        tracing::warn!(
            repo_id = repo.as_ref(),
            "a repository's git folders could not be read"
        );
        return Err(folder_refused(unreadable));
    };
    for (agent_id, folder) in &open {
        match touches(std::slice::from_ref(folder), &git).await {
            Ok(false) => {}
            Ok(true) => {
                tracing::debug!(agent_id = %agent_id, repo_id = repo.as_ref(), "a sandboxed folder agent holds the repository");
                return Err(folder_refused(sentence));
            }
            Err(WalkFailed) => {
                tracing::warn!(
                    repo_id = repo.as_ref(),
                    "a repository's git folders could not be walked"
                );
                return Err(folder_refused(unreadable));
            }
        }
    }
    Ok(())
}

/// The open agents in a sandbox that work in a folder, with their folders.
async fn open_sandboxed_folder_agents(
    store: &Store,
) -> Result<Vec<(smithagents_core::ids::AgentId, PathBuf)>, ServiceError> {
    let mut open = Vec::new();
    for agent in store.list_agents(false).await? {
        if agent.sandbox.is_some() && agent.isolation == smithagents_core::agent::Isolation::Folder
        {
            open.push((agent.id, canonical(&agent.worktree_path).await));
        }
    }
    Ok(open)
}

#[cfg(all(test, unix))]
mod walk_tests {
    use std::os::unix::fs::symlink;

    use super::*;

    /// A test folder, resolved, so no step of a test's own path is a link.
    fn a_folder() -> (tempfile::TempDir, PathBuf) {
        let tmp = tempfile::TempDir::new().unwrap_or_else(|e| panic!("no folder: {e}"));
        let at = std::fs::canonicalize(tmp.path()).unwrap_or_else(|e| panic!("no path: {e}"));
        (tmp, at)
    }

    fn dir(path: &Path) {
        std::fs::create_dir_all(path).unwrap_or_else(|e| panic!("no folder: {e}"));
    }

    fn ends(walked: Result<Walked, WalkFailed>) -> PathBuf {
        match walked {
            Ok(Walked::Ends(end)) => end,
            Ok(Walked::Entered) => panic!("the walk entered the folder"),
            Err(_) => panic!("the walk failed"),
        }
    }

    #[tokio::test]
    async fn a_relative_link_is_joined_onto_its_own_parent() {
        let (_tmp, at) = a_folder();
        dir(&at.join("a/b"));
        symlink("b", at.join("a/l")).unwrap_or_else(|e| panic!("no link: {e}"));
        let end = ends(walk(&at.join("a/l/x"), &[at.join("f")]).await);
        assert_eq!(end, at.join("a/b/x"));
    }

    #[tokio::test]
    async fn an_absolute_link_goes_to_its_target() {
        let (_tmp, at) = a_folder();
        dir(&at.join("t"));
        symlink(at.join("t"), at.join("l")).unwrap_or_else(|e| panic!("no link: {e}"));
        let end = ends(walk(&at.join("l/x"), &[at.join("f")]).await);
        assert_eq!(end, at.join("t/x"));
    }

    #[tokio::test]
    async fn dot_dot_after_a_link_goes_up_from_the_target() {
        let (_tmp, at) = a_folder();
        dir(&at.join("deep/target"));
        symlink(at.join("deep/target"), at.join("l")).unwrap_or_else(|e| panic!("no link: {e}"));
        let end = ends(walk(&at.join("l/../hooks"), &[at.join("f")]).await);
        assert_eq!(end, at.join("deep/hooks"));
    }

    #[tokio::test]
    async fn a_loop_and_more_than_forty_links_fail() {
        let (_tmp, at) = a_folder();
        symlink(at.join("two"), at.join("one")).unwrap_or_else(|e| panic!("no link: {e}"));
        symlink(at.join("one"), at.join("two")).unwrap_or_else(|e| panic!("no link: {e}"));
        assert!(walk(&at.join("one/x"), &[at.join("f")]).await.is_err());

        // A chain of links ending in a folder: 40 are followed, 41 are not.
        dir(&at.join("end"));
        let chain = |n: usize| {
            let root = at.join(format!("chain{n}"));
            dir(&root);
            let name = |i: usize| root.join(format!("l{i}"));
            for i in 0..n {
                let target = if i + 1 == n {
                    at.join("end")
                } else {
                    name(i + 1)
                };
                symlink(target, name(i)).unwrap_or_else(|e| panic!("no link: {e}"));
            }
            name(0)
        };
        assert_eq!(
            ends(walk(&chain(40), &[at.join("f")]).await),
            at.join("end")
        );
        assert!(walk(&chain(41), &[at.join("f")]).await.is_err());
    }

    #[tokio::test]
    async fn a_missing_tail_is_taken_as_written() {
        let (_tmp, at) = a_folder();
        dir(&at.join("here"));
        let end = ends(walk(&at.join("here/missing/x"), &[at.join("f")]).await);
        assert_eq!(end, at.join("here/missing/x"));
    }

    #[tokio::test]
    async fn a_step_entering_the_folder_is_refused_though_a_link_leaves_it() {
        let (_tmp, at) = a_folder();
        dir(&at.join("f"));
        dir(&at.join("elsewhere"));
        symlink(at.join("elsewhere"), at.join("f/l")).unwrap_or_else(|e| panic!("no link: {e}"));
        let walked = walk(&at.join("f/l/x"), &[at.join("f")]).await;
        assert!(matches!(walked, Ok(Walked::Entered)));

        // A link outside the folder whose target lies inside it.
        symlink(at.join("f/hooks"), at.join("out")).unwrap_or_else(|e| panic!("no link: {e}"));
        let walked = walk(&at.join("out"), &[at.join("f")]).await;
        assert!(matches!(walked, Ok(Walked::Entered)));
    }

    #[tokio::test]
    async fn a_step_that_only_holds_the_folder_does_not_refuse() {
        let (_tmp, at) = a_folder();
        dir(&at.join("f"));
        dir(&at.join("beside"));
        // A link to an ancestor of the folder, then a folder beside it.
        symlink(&at, at.join("up")).unwrap_or_else(|e| panic!("no link: {e}"));
        let end = ends(walk(&at.join("up/beside/hooks"), &[at.join("f")]).await);
        assert_eq!(end, at.join("beside/hooks"));
    }
}
