//! One lock per repository, so a Docker Sandboxes agent's sandbox start in
//! one repository holds that repository's other writers and no other
//! repository's.
//!
//! Lock order: a repository's lock, then the coordinator's `repos_lock`,
//! then its `create_lock`. No repository's lock is taken while either of
//! those two is held.
//!
//! Who waits for a lock, and for how long:
//!
//! - A worktree's creation (`lock`) waits as long as the holders take; every
//!   holder is bounded, and the request is dropped when the daemon stops.
//! - A sandboxed agent's placement, its take-back and the tool's set-up
//!   (`lock`) wait in the making's own task, which is raced with the daemon's
//!   stop.
//! - A turn's start, a turn's after-steps, a retry of the clean-up, the
//!   close's last step, a removal and the start sweep (`lock_within`) give
//!   up after a time of their own and say so or skip the step.
//! - The path the daemon takes while it stops (`try_lock`) never waits for
//!   the lock: when it is held the step is skipped and the next start's
//!   sweep does it.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, MutexGuard, PoisonError};
use std::time::Duration;

use crate::git::HostGit;

/// The locks, one per repository, keyed by the repository's own git folder.
#[derive(Clone, Default)]
pub struct RepoLocks {
    inner: Arc<std::sync::Mutex<LockTable>>,
}

#[derive(Default)]
struct LockTable {
    /// A repository's path and its own git folder, once read.
    keys: HashMap<PathBuf, PathBuf>,
    /// A mutex per key, made on first use and never removed.
    locks: HashMap<PathBuf, Arc<tokio::sync::Mutex<()>>>,
}

/// A repository's lock, held until this is dropped.
#[must_use]
pub struct RepoGuard {
    _held: tokio::sync::OwnedMutexGuard<()>,
}

impl RepoLocks {
    #[must_use]
    pub fn new() -> RepoLocks {
        RepoLocks::default()
    }

    /// The table, never held across an await.
    fn table(&self) -> MutexGuard<'_, LockTable> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The repository's own git folder, read once per path and kept. `None`
    /// when the guarded git is refused (older than 2.45, or a configuration
    /// that cannot be read) or git cannot read the folder: nothing is kept
    /// then, so a later call asks again.
    pub async fn git_folder_of(&self, repo_root: &Path) -> Option<PathBuf> {
        if let Some(known) = self.table().keys.get(repo_root) {
            return Some(known.clone());
        }
        let host = HostGit::open(repo_root, None).await.ok()?;
        let folder = host.git_folder().await.ok()?;
        self.table()
            .keys
            .insert(repo_root.to_path_buf(), folder.clone());
        Some(folder)
    }

    /// What the repository's lock is keyed by: its own git folder, else the
    /// path itself. Two worktrees of one repository share a key, except
    /// where the guarded git is refused or cannot read the folder.
    pub async fn key_of(&self, repo_root: &Path) -> PathBuf {
        self.git_folder_of(repo_root)
            .await
            .unwrap_or_else(|| repo_root.to_path_buf())
    }

    /// The repository's mutex, made on first use.
    async fn mutex_of(&self, repo_root: &Path) -> Arc<tokio::sync::Mutex<()>> {
        let key = self.key_of(repo_root).await;
        Arc::clone(self.table().locks.entry(key).or_default())
    }

    /// The repository's lock, waited for.
    pub async fn lock(&self, repo_root: &Path) -> RepoGuard {
        RepoGuard {
            _held: self.mutex_of(repo_root).await.lock_owned().await,
        }
    }

    /// The repository's lock, or `None` when `wait` passes first.
    pub async fn lock_within(&self, repo_root: &Path, wait: Duration) -> Option<RepoGuard> {
        let mutex = self.mutex_of(repo_root).await;
        let held = tokio::time::timeout(wait, mutex.lock_owned()).await.ok()?;
        Some(RepoGuard { _held: held })
    }

    /// The repository's lock when it is free now, else `None`. Never waits
    /// for the lock (the key's lookup may still run git once).
    pub async fn try_lock(&self, repo_root: &Path) -> Option<RepoGuard> {
        let held = self.mutex_of(repo_root).await.try_lock_owned().ok()?;
        Some(RepoGuard { _held: held })
    }
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};
    use std::time::Duration;

    use tempfile::TempDir;

    use super::*;

    fn tmp() -> TempDir {
        tempfile::tempdir().unwrap_or_else(|e| panic!("no folder: {e}"))
    }

    /// Runs the real git in `dir` on a scratch home with no system file, so
    /// no helper of this computer's can be asked.
    fn git(dir: &Path, args: &[&str]) {
        let home = dir.parent().unwrap_or(dir).join("scratch-home");
        std::fs::create_dir_all(&home).unwrap_or_else(|e| panic!("no home: {e}"));
        let out = std::process::Command::new("git")
            .args([
                "-c",
                "user.name=Test User",
                "-c",
                "user.email=test@example.invalid",
            ])
            .args(args)
            .current_dir(dir)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("HOME", &home)
            .env("LC_ALL", "C")
            .env_remove("GIT_DIR")
            .env_remove("GIT_WORK_TREE")
            .output()
            .unwrap_or_else(|e| panic!("git did not start: {e}"));
        assert!(
            out.status.success(),
            "git {args:?} failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    fn repo(tmp: &TempDir, name: &str) -> PathBuf {
        let dir = tmp.path().join(name);
        std::fs::create_dir(&dir).unwrap_or_else(|e| panic!("no folder: {e}"));
        git(&dir, &["init", "-b", "main"]);
        git(&dir, &["commit", "--allow-empty", "-m", "init"]);
        dir
    }

    #[tokio::test]
    async fn a_repository_and_its_linked_worktree_share_one_key_and_others_do_not() {
        let tmp = tmp();
        let a = repo(&tmp, "alpha");
        let b = repo(&tmp, "beta");
        let linked = tmp.path().join("alpha-linked");
        let linked_arg = linked.to_str().unwrap_or_else(|| panic!("no path"));
        git(&a, &["worktree", "add", "-b", "side", linked_arg]);
        let locks = RepoLocks::new();
        let key = locks.key_of(&a).await;
        assert_eq!(
            key,
            std::fs::canonicalize(a.join(".git")).unwrap_or_else(|e| panic!("{e}"))
        );
        assert_eq!(locks.key_of(&linked).await, key);
        assert_ne!(locks.key_of(&b).await, key);
        // A folder git cannot read is its own key.
        let plain = tmp.path().join("plain");
        std::fs::create_dir(&plain).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(locks.git_folder_of(&plain).await, None);
        assert_eq!(locks.key_of(&plain).await, plain);
    }

    #[tokio::test]
    async fn one_repository_s_lock_waits_and_another_s_does_not() {
        let tmp = tmp();
        let (a, b) = (repo(&tmp, "alpha"), repo(&tmp, "beta"));
        let locks = RepoLocks::new();
        let held = locks.lock(&a).await;
        let other = tokio::time::timeout(Duration::from_secs(10), locks.lock(&b)).await;
        assert!(other.is_ok(), "another repository's lock waited");
        // Given back, so the last lines read b's lock free.
        drop(other);
        let again = tokio::time::timeout(Duration::from_millis(200), locks.lock(&a)).await;
        assert!(again.is_err(), "the held repository's lock was given twice");
        assert!(locks.try_lock(&a).await.is_none());
        assert!(locks
            .lock_within(&a, Duration::from_millis(200))
            .await
            .is_none());
        assert!(locks.try_lock(&b).await.is_some());
        drop(held);
        assert!(
            tokio::time::timeout(Duration::from_secs(10), locks.lock(&a))
                .await
                .is_ok()
        );
    }
}
