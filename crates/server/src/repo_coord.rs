//! Repository mutation coordinator shared across services.
//!
//! Serializes repository additions, source-control switches, and cross-service
//! checks (e.g., feedback settings / feedback-intent creation) without exposing
//! raw lock guards across service boundaries.

use std::future::Future;
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, PoisonError};

use chrono::Utc;
use smithagents_core::agent::{AddSourceControl, Repo, SourceControl};
use smithagents_core::ids::RepoId;

use crate::git::{self, CloneError, CloneFolder, GitError, CLONE_TIMEOUT};
use crate::hosts::{CloneCode, CloneRefusal, CLONE_IN_PROGRESS, INVALID_CLONE_SOURCE};
use crate::paths::Paths;
use crate::secrets::GitCredential;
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
    /// The folders (canonical) clones are being made in. Read and changed only for a moment,
    /// never across an `.await`; a path is added under `repos_lock` and removed by its
    /// [`InFlight`] guard.
    cloning: std::sync::Mutex<Vec<PathBuf>>,
}

/// A folder a clone is being made in, in [`Inner::cloning`] until this is dropped.
struct InFlight {
    inner: Arc<Inner>,
    path: PathBuf,
}

impl Drop for InFlight {
    fn drop(&mut self) {
        let mut cloning = self
            .inner
            .cloning
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if let Some(at) = cloning.iter().position(|held| *held == self.path) {
            cloning.remove(at);
        }
    }
}

/// Why a clone was not registered.
#[derive(Debug)]
pub enum CloneFailure {
    /// Refused before git ran, or at the registration: the folder's codes, the store's.
    Service(ServiceError),
    /// git's steps failed.
    Git(CloneError),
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
                cloning: std::sync::Mutex::new(Vec::new()),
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
                self.refuse_in_flight(&path)?;
                require_folder(&path).await?;
                self.refuse_overlap(&path, true, None).await?;
                (path, None)
            }
            AddSourceControl::Git => {
                self.refuse_in_flight(&path)?;
                require_git().await?;
                let info = git::validate_repo(&path).await?;
                self.refuse_in_flight(&canonical(&info.root).await)?;
                self.refuse_overlap(&info.root, false, None).await?;
                (info.root, Some(git_of(info.default_branch)))
            }
            AddSourceControl::NewGit => {
                self.refuse_in_flight(&path)?;
                require_git().await?;
                self.refuse_overlap(&path, false, None).await?;
                let info = git::init_repo(&path).await?;
                (info.root, Some(git_of(info.default_branch)))
            }
            // A clone needs its address, which only `add_clone` takes.
            AddSourceControl::Clone => {
                return Err(ServiceError::Clone(CloneRefusal::new(
                    CloneCode::InvalidCloneSource,
                    INVALID_CLONE_SOURCE,
                )));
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
        self.refuse_in_flight(&canonical(&repo.path).await)?;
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

    /// Clones `address` into the folder at `path` and registers it as an existing git
    /// repository: under `repos_lock`, the clones in flight, the folder table and the folder
    /// made; then, with the lock let go and the folder in flight, `git::clone_into` for at
    /// most `CLONE_TIMEOUT`; then, under the lock again, the overlap checked again and the
    /// repository registered. Every failure after the folder was made takes back what the
    /// clone made, unless that is or holds a stored repository's folder. A daemon stopped
    /// during a clone leaves the folder as far as the clone got (a retry into it reads
    /// `folder_not_empty`). The same is left when the stored repositories cannot be read at
    /// the take-back (the made folder chain, or what the clone put in the empty folder),
    /// and when the call is dropped before it ends (a caller that gave up). No credential
    /// is on disk in any of them, since `.git/config` holds only `origin`.
    ///
    /// # Errors
    ///
    /// `Service`: `clone_in_progress`, `repo_exists`, `repo_overlaps`, `folder_not_empty`,
    /// `git_not_installed`, the store's; `Git`: the clone's.
    pub async fn add_clone(
        &self,
        path: &Path,
        address: &str,
        credential: Option<&GitCredential>,
    ) -> Result<Repo, CloneFailure> {
        require_git().await.map_err(CloneFailure::Service)?;
        let (folder, _in_flight) = self
            .begin_clone(path)
            .await
            .map_err(CloneFailure::Service)?;
        let templates = self.inner.paths.clone_templates_dir();
        let cloned = git::clone_into(&folder, &templates, address, credential, CLONE_TIMEOUT).await;
        if let Err(e) = cloned {
            self.take_back_clone(folder, "a failed clone").await;
            return Err(CloneFailure::Git(e));
        }
        match self.register_clone(folder.path()).await {
            Ok(repo) => Ok(repo),
            Err(e) => {
                self.take_back_clone(folder, "a finished clone whose registration failed")
                    .await;
                Err(CloneFailure::Service(e))
            }
        }
    }

    /// Removes `<home>/clone-templates`, which only a daemon stopped during a clone leaves
    /// anything in; a link there is removed, never followed. A failure is logged without a
    /// path.
    pub async fn remove_clone_templates(&self) {
        match tokio::fs::remove_dir_all(self.inner.paths.clone_templates_dir()).await {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => tracing::warn!(
                kind = ?e.kind(),
                "the clone templates a stopped clone left could not be removed"
            ),
        }
    }

    /// The folder for a clone at `path`, made and in flight: under `repos_lock`, the clones in
    /// flight, the folder table (the stored repositories, then the daemon's home) and the
    /// folder's own state, in that order.
    async fn begin_clone(&self, path: &Path) -> Result<(CloneFolder, InFlight), ServiceError> {
        let _serialized = self.inner.repos_lock.lock().await;
        let path = canonical(path).await;
        self.refuse_in_flight(&path)?;
        self.refuse_overlap(&path, false, None).await?;
        self.refuse_home_overlap(&path).await?;
        let folder = CloneFolder::make(&path).await?;
        self.inner
            .cloning
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(path.clone());
        let in_flight = InFlight {
            inner: Arc::clone(&self.inner),
            path,
        };
        Ok((folder, in_flight))
    }

    /// The finished clone at `path` stored as `Git`'s arm of `add_repo` stores a repository.
    async fn register_clone(&self, path: &Path) -> Result<Repo, ServiceError> {
        let _serialized = self.inner.repos_lock.lock().await;
        self.refuse_overlap(path, false, None).await?;
        self.refuse_home_overlap(path).await?;
        let info = git::validate_repo(path).await?;
        // The root stored is the one git names, and only the folder was checked above: a
        // folder whose git folder went away would name a repository around it.
        if canonical(&info.root).await != canonical(path).await {
            return Err(GitError::NotRepoRoot.into());
        }
        let repo = Repo {
            id: RepoId::new(),
            path: info.root,
            source_control: Some(git_of(info.default_branch)),
            created_at: Utc::now(),
        };
        self.inner.store.insert_repo(&repo).await?;
        Ok(repo)
    }

    /// Removes what a failed clone made (its own folder, then each folder above it that it
    /// made while that is empty, or what is in the empty folder it was given), unless the
    /// topmost of them is or holds a stored repository's folder: then it is left. A folder
    /// inside a stored git repository is taken back. The clone's folder is still in flight,
    /// so no registration or other clone is in it meanwhile. `case` says which ending it is
    /// for the log: `"a failed clone"`, or `"a finished clone whose registration failed"`.
    async fn take_back_clone(&self, folder: CloneFolder, case: &'static str) {
        let _serialized = self.inner.repos_lock.lock().await;
        let doomed = canonical(folder.made().unwrap_or_else(|| folder.path())).await;
        let stored = self.stored_repository_in(&doomed).await;
        if let Ok(false) = stored {
            tracing::debug!(case, "a clone's folder was taken back");
            folder.take_back().await;
        } else {
            log_left(case, stored.is_ok());
        }
    }

    /// Whether a stored repository's folder is `doomed` or inside it. `doomed` is canonical.
    async fn stored_repository_in(&self, doomed: &Path) -> Result<bool, StoreError> {
        for repo in self.inner.store.list_repos().await? {
            if canonical(&repo.path).await.starts_with(doomed) {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// `clone_in_progress` when a clone is being made in `path`'s folder, or in one inside or
    /// around it. `path` is canonical.
    fn refuse_in_flight(&self, path: &Path) -> Result<(), ServiceError> {
        let cloning = self
            .inner
            .cloning
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if cloning.iter().any(|held| overlaps(path, held)) {
            return Err(ServiceError::Clone(CloneRefusal::new(
                CloneCode::CloneInProgress,
                CLONE_IN_PROGRESS,
            )));
        }
        Ok(())
    }

    /// `repo_overlaps` when `path` is, holds or lies inside the daemon's home.
    async fn refuse_home_overlap(&self, path: &Path) -> Result<(), ServiceError> {
        if overlaps(path, &canonical(&self.inner.paths.home).await) {
            return Err(ServiceError::RepoOverlaps);
        }
        Ok(())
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
        if plain {
            self.refuse_home_overlap(&path).await?;
        }
        Ok(())
    }
}

/// Logs why a clone's folder was left, naming no path: a stored repository is in it
/// (`readable`), or the stored repositories could not be read.
fn log_left(case: &'static str, readable: bool) {
    if readable {
        tracing::debug!(
            case,
            "a clone's folder was left: a stored repository is in it"
        );
    } else {
        tracing::warn!(
            case,
            "a clone's folder was left: the stored repositories could not be read"
        );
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

fn overlaps(a: &Path, b: &Path) -> bool {
    a.starts_with(b) || b.starts_with(a)
}
