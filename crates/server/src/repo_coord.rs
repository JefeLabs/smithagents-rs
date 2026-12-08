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
    /// `set_source_control` checks open agents. Lock order: `repos_lock` -> `create_lock`.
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
                require_git().await?;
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
