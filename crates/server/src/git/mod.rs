//! Repository validation and worktree management via the `git` CLI.
//!
//! All commands are spawned directly (never through a shell) with arguments
//! passed separately, so paths containing spaces or unicode need no escaping.

#[cfg(unix)]
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::{ExitStatus, Stdio};
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::OnceLock;
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};
use tokio::process::Command;

use crate::child_env::{kill_group, remove_plugin_secrets, GroupKiller};

/// A validated repository.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepoInfo {
    pub root: PathBuf,
    pub default_branch: String,
}

#[derive(Debug, thiserror::Error)]
pub enum GitError {
    /// Nothing exists at the path, or it is not a directory.
    #[error("no directory at {}", .0.display())]
    PathNotFound(PathBuf),
    #[error("not a git repository")]
    NotAGitRepo,
    #[error("bare repositories are not supported")]
    BareRepo,
    #[error("could not determine the default branch")]
    NoDefaultBranch,
    #[error("branch already exists: {0}")]
    BranchExists(String),
    /// Something is already in the folder a new worktree would be made in.
    #[error("the worktree folder {} is already in use", .0.display())]
    WorktreeExists(PathBuf),
    #[error("git command failed: {stderr}")]
    Command { stderr: String },
    /// git exited unsuccessfully. What it printed is not kept.
    #[error("git failed ({})", exit_status_text(.status))]
    Failed { status: Option<i32> },
    /// A name or revision starting with `-`, refused before git runs so it is
    /// never read as an option.
    #[error("a name passed to git must not start with -")]
    UnsafeArgument,
    /// git did not finish in its time and was killed with its process group.
    #[error("git did not finish in time")]
    TimedOut,
    /// The git program could not be started: there is none (see
    /// [`set_program`]).
    #[error("not installed (the git program could not be started)")]
    NotInstalled,
    /// git knows no name and email to make a new repository's first commit
    /// with.
    #[error("no name and email to commit with: set user.name and user.email")]
    IdentityMissing,
    /// A new repository was asked for where a folder holds something, or
    /// something that is not a folder is.
    #[error("a new repository needs an empty folder, and {} is not one", .0.display())]
    FolderNotEmpty(PathBuf),
    /// The folder is inside a git repository but not its root.
    #[error("the folder is inside a git repository, not its root")]
    NotRepoRoot,
    #[error(transparent)]
    Io(#[from] std::io::Error),
    /// A checkout of a partial clone needed files that are not in the
    /// repository, and was not allowed to fetch them
    /// ([`Checkout::Untrusted`]).
    #[error("the commit's files are not all in the repository, and none may be fetched")]
    NotFetched,
    /// The git in use could run a hook on the files of a checkout of
    /// someone else's content, or could not be asked whether it would
    /// ([`Checkout::Untrusted`]).
    #[error("git could run a hook on the files of the checkout")]
    NotSafe,
}

/// `exit status <n>`, or `no exit status` for a process killed by a signal.
pub(crate) fn exit_status_text(status: &Option<i32>) -> String {
    match status {
        Some(n) => format!("exit status {n}"),
        None => "no exit status".to_string(),
    }
}

/// Why [`commit_paths`] failed. Nothing git printed is kept.
#[derive(Debug, thiserror::Error)]
pub enum CommitError {
    /// git knows no user name or email for the repository.
    #[error("git has no identity for this repository")]
    IdentityMissing,
    #[error("git could not commit ({})", exit_status_text(.status))]
    Failed { status: Option<i32> },
    #[error(transparent)]
    Io(std::io::Error),
}

/// Why [`push_commit`] failed, classified from git's C-locale messages, which
/// are not kept.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PushError {
    #[error("the repository has no remote named origin")]
    NoRemote,
    #[error("authentication failed")]
    Auth,
    /// `origin`'s branch holds commits the pushed commit does not contain:
    /// git's `[rejected]` with `(non-fast-forward)` or `(fetch first)`.
    #[error("origin's branch has other commits")]
    NotFastForward,
    /// Any other refusal: declined by `origin` (`[remote rejected]`: a hook,
    /// a protected branch) or another `[rejected]`.
    #[error("the remote rejected the branch")]
    Rejected,
    #[error("the push did not finish in time")]
    Timeout,
    #[error("git could not push ({})", exit_status_text(.status))]
    Failed { status: Option<i32> },
}

mod branch;
mod clone;
mod commit;
mod credential;
mod exec;
mod inspect;
mod repo;
mod sandbox;
mod worktree;

#[cfg(test)]
mod clone_tests;
#[cfg(test)]
mod tests;

#[allow(unused_imports)]
pub use branch::*;
#[allow(unused_imports)]
pub use clone::*;
#[allow(unused_imports)]
pub use commit::*;
#[allow(unused_imports)]
pub use credential::*;
#[allow(unused_imports)]
pub use exec::*;
#[allow(unused_imports)]
pub use inspect::*;
#[allow(unused_imports)]
pub use repo::*;
#[allow(unused_imports)]
pub use sandbox::*;
#[allow(unused_imports)]
pub use worktree::*;
