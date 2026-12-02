//! One app process per app home may change the list of Workspaces.
//!
//! Every open, switch and create saves the whole list, so two app processes
//! on one app home would each write over what the other added. [`run`]
//! therefore takes `<app home>/app.lock` ([`AppLock::take`]) before the list
//! is read, and holds it until the process ends. A second process on the
//! same home still opens, reads and shows the list and switches Workspaces,
//! but saves nothing to it
//! ([`WorkspacesStore::read_only`](crate::workspaces::WorkspacesStore::read_only)).
//! The daemon's own lock file is another one.
//!
//! [`run`]: crate::run

use std::fs::{DirBuilder, File, OpenOptions, TryLockError};
use std::io;
use std::os::unix::fs::{DirBuilderExt as _, OpenOptionsExt as _};
use std::path::Path;

/// The lock's file, in the app home. It holds nothing: only its lock counts.
pub const APP_LOCK_FILE: &str = "app.lock";

/// What taking the app home's lock found.
#[derive(Debug)]
pub enum AppLock {
    /// This process holds the lock, until the file is dropped: it may change
    /// the list.
    Mine(File),
    /// Another process holds it: the list is read-only in this one.
    Elsewhere,
    /// It could not be taken for another reason, such as a file system
    /// without locks: nothing guards the list, as before there was a lock.
    Unavailable,
}

/// What an [`AppLock`] is, without its file: what `run` tells the window's
/// root once, as it builds it
/// ([`AppRoot::lock_is`](crate::app_root::AppRoot::lock_is)). A root that
/// was never told holds no lock as far as it knows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LockState {
    /// This process holds the lock.
    Held,
    /// Another process holds it.
    Elsewhere,
    /// It could not be taken for another reason: this process holds none.
    Unavailable,
}

impl AppLock {
    /// Takes the lock of `app_home` without waiting. A missing app home is
    /// made (mode 0700), the lock file too (mode 0600). A lock that cannot
    /// be taken, other than because another process holds it, is logged.
    pub fn take(app_home: &Path) -> Self {
        let path = app_home.join(APP_LOCK_FILE);
        let file = match open_lock_file(app_home, &path) {
            Ok(file) => file,
            Err(e) => {
                tracing::warn!(
                    kind = ?e.kind(),
                    "cannot open the app home's lock file; \
                     another app process could change the list of Workspaces"
                );
                return Self::Unavailable;
            }
        };
        match file.try_lock() {
            Ok(()) => Self::Mine(file),
            Err(TryLockError::WouldBlock) => {
                tracing::info!(
                    "another app process holds the app home's lock; \
                     the list of Workspaces is read-only here"
                );
                Self::Elsewhere
            }
            Err(TryLockError::Error(e)) => {
                tracing::warn!(
                    kind = ?e.kind(),
                    "cannot lock the app home's lock file; \
                     another app process could change the list of Workspaces"
                );
                Self::Unavailable
            }
        }
    }

    /// Whether another process holds the lock, so this one must not save the
    /// list.
    pub fn list_read_only(&self) -> bool {
        matches!(self, Self::Elsewhere)
    }

    /// Which of the three this is: only a process whose lock is
    /// [`LockState::Held`] changes a daemon on another machine.
    pub fn state(&self) -> LockState {
        match self {
            Self::Mine(_) => LockState::Held,
            Self::Elsewhere => LockState::Elsewhere,
            Self::Unavailable => LockState::Unavailable,
        }
    }

    /// Whether the lock could not be taken for another reason than another
    /// process holding it: this process holds no lock, and nothing tells
    /// whether another one works on the same app home. It still saves the
    /// list, as before there was a lock, but changes no daemon on another
    /// machine ([`AppRoot::lock_is`](crate::app_root::AppRoot::lock_is)).
    pub fn unavailable(&self) -> bool {
        matches!(self, Self::Unavailable)
    }
}

fn open_lock_file(app_home: &Path, path: &Path) -> io::Result<File> {
    if !app_home.is_dir() {
        DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(app_home)?;
    }
    OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .open(path)
}
