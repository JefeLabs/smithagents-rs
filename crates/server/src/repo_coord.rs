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
use crate::service::ServiceError;
use crate::store::{Store, StoreError};

struct Inner {
    store: Store,
    paths: Paths,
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
                repos_lock: tokio::sync::Mutex::new(()),
                create_lock: tokio::sync::Mutex::new(()),
            }),
        }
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
                // No sandboxed folder agent can work in a folder that
                // `refuse_overlap` lets a new repository take, so there is
                // nothing to check against them.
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
            refuse_repo_under_folder_agents(&self.inner.store, None, &path, GIT_FOLDER_OPEN_ADDING)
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
            refuse_repo_under_folder_agents(store, Some(id), &repo.path, GIT_FOLDER_OPEN_SWITCHING)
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

/// The sentence of `sandbox_folder_refused` for a folder that holds, or lies inside, a registered repository's git folder or folder.
pub(crate) const GIT_FOLDER_HELD: &str = "This folder holds, or lies inside, the git folder or the folder of a repository registered with source control, which an agent in a sandbox could change. Choose another folder, or choose no sandbox.";

/// The sentence of `sandbox_folder_refused` when a registered repository cannot be read.
pub(crate) const COULD_NOT_CHECK: &str = "A repository registered with source control could not be read. Check that its folder is there, or turn its source control off.";

/// The sentence of `sandbox_folder_refused` for a repository whose git folder or folder an open sandboxed folder agent holds or lies inside, at a creation.
pub(crate) const GIT_FOLDER_OPEN: &str = "An agent in a sandbox works in a folder that holds, or lies inside, this repository's git folder or folder. Close that agent before making an agent here.";

/// The same, at a registration.
pub(crate) const GIT_FOLDER_OPEN_ADDING: &str = "An agent in a sandbox works in a folder that holds, or lies inside, this repository's git folder or folder. Close that agent before adding the repository with source control.";

/// The same, when source control is turned on for a repository already added.
pub(crate) const GIT_FOLDER_OPEN_SWITCHING: &str = "An agent in a sandbox works in a folder that holds, or lies inside, this repository's git folder or folder. Close that agent before turning source control on.";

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

/// The git folder a linked worktree's `.git` file names, made absolute
/// lexically; `None` when `.git` is a folder (it lies inside `repo_path`) or
/// not there.
async fn named_git_dir(repo_path: &Path) -> Result<Option<PathBuf>, GitError> {
    let file = repo_path.join(".git");
    match tokio::fs::metadata(&file).await {
        Ok(meta) if meta.is_file() => {}
        Ok(_) => return Ok(None),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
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
    Ok(Some(lexical(repo_path, Path::new(named))))
}

/// Every folder whose content decides what the git of the repository at
/// `repo_path` runs: its own folder, the git folder it names, resolves to
/// and shares, and the hooks folder git uses. The common folder and the one
/// git resolves lie under files an agent in the repository's folder can
/// write, so the one the repository's own `.git` file names is compared too.
async fn git_folders(repo_path: &Path) -> Result<Vec<PathBuf>, GitError> {
    let repo_path = canonical(repo_path).await;
    let mut folders = vec![
        repo_path.clone(),
        canonical(&git::common_dir(&repo_path).await?).await,
        canonical(&git::git_dir(&repo_path).await?).await,
        canonical(&git::hooks_dir(&repo_path).await?).await,
    ];
    if let Some(named) = named_git_dir(&repo_path).await? {
        folders.push(canonical(&named).await);
        folders.push(named);
    }
    Ok(folders)
}

fn overlaps_any(folder: &Path, folders: &[PathBuf]) -> bool {
    folders.iter().any(|other| overlaps(folder, other))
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
        let Ok(folders) = git_folders(&other.path).await else {
            tracing::warn!(repo_id = %other.id, "a repository's git folders could not be read");
            return Err(folder_refused(COULD_NOT_CHECK));
        };
        if overlaps_any(&folder, &folders) {
            return Err(folder_refused(GIT_FOLDER_HELD));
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
) -> Result<(), ServiceError> {
    let open = open_sandboxed_folder_agents(store).await?;
    if open.is_empty() {
        return Ok(());
    }
    // Empty at a registration, which has no id yet.
    let repo = repo_id.map(|id| id.to_string()).unwrap_or_default();
    let Ok(folders) = git_folders(repo_path).await else {
        tracing::warn!(repo_id = %repo, "a repository's git folders could not be read");
        return Err(folder_refused(COULD_NOT_CHECK));
    };
    if let Some((agent_id, _)) = open.iter().find(|(_, at)| overlaps_any(at, &folders)) {
        tracing::debug!(agent_id = %agent_id, repo_id = %repo, "a sandboxed folder agent holds the repository");
        return Err(folder_refused(sentence));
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
