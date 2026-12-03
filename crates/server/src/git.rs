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

/// The git program every command runs; see [`set_program`].
static PROGRAM: OnceLock<PathBuf> = OnceLock::new();

/// Sets the git program the daemon runs (its `--git-bin`), once, when it
/// starts and before any git runs. Until then, and without it, the program
/// is `git` found on `PATH`. A later call changes nothing.
pub fn set_program(program: PathBuf) {
    let _ = PROGRAM.set(program);
}

/// The git program as the daemon runs it, from [`program`] (which knows
/// `--git-bin` and the tests' hook): a value that holds `/` is that file,
/// made absolute against the working directory when it is relative; else the
/// first `git` in an absolute folder of `PATH` (a relative entry is skipped)
/// that is a file with an execute bit; `None` when there is none.
pub fn program_file() -> Option<PathBuf> {
    let program = program();
    if program.as_os_str().as_encoded_bytes().contains(&b'/') {
        return Some(std::path::absolute(&program).unwrap_or(program));
    }
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .filter(|dir| dir.is_absolute())
        .map(|dir| dir.join(&program))
        .find(|file| is_executable_file(file))
}

/// A file (links followed) with an execute bit.
fn is_executable_file(file: &Path) -> bool {
    let Ok(meta) = std::fs::metadata(file) else {
        return false;
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.is_file() && meta.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        meta.is_file()
    }
}

fn program() -> PathBuf {
    #[cfg(feature = "test-util")]
    if let Ok(program) = PROGRAM_OVERRIDE.try_with(PathBuf::clone) {
        return program;
    }
    PROGRAM
        .get()
        .cloned()
        .unwrap_or_else(|| PathBuf::from("git"))
}

#[cfg(feature = "test-util")]
tokio::task_local! {
    /// Another git program for one task (see [`with_git_program`]).
    static PROGRAM_OVERRIDE: PathBuf;
}

/// Runs `f` with every git command of this task run by `program`.
#[cfg(feature = "test-util")]
pub async fn with_git_program<F: std::future::Future>(program: PathBuf, f: F) -> F::Output {
    PROGRAM_OVERRIDE.scope(program, f).await
}

/// The git programs a test that proves no hook ran is run with, each with
/// what its `--version` says: `git` on `PATH`, and `/usr/bin/git` when it
/// is there and says another version. On macOS `/usr/bin/git` stands for
/// the developer tools' git and asks to install them when there are none,
/// so it is used only when `xcode-select -p` names them: no test opens that
/// dialog.
#[cfg(feature = "test-util")]
pub fn programs_to_test() -> Vec<(PathBuf, String)> {
    let version = |program: &Path| -> Option<String> {
        let out = std::process::Command::new(program)
            .arg("--version")
            .output()
            .ok()?;
        out.status
            .success()
            .then(|| String::from_utf8_lossy(&out.stdout).trim().to_owned())
    };
    let mut programs = Vec::new();
    let on_path = PathBuf::from("git");
    if let Some(said) = version(&on_path) {
        programs.push((on_path, said));
    }
    let system = PathBuf::from("/usr/bin/git");
    let usable = system.exists()
        && (!cfg!(target_os = "macos")
            || std::process::Command::new("/usr/bin/xcode-select")
                .arg("-p")
                .output()
                .is_ok_and(|out| out.status.success()));
    if usable {
        if let Some(said) = version(&system) {
            if programs.iter().all(|(_, seen)| *seen != said) {
                programs.push((system, said));
            }
        }
    }
    programs
}

/// Whether a git whose `--version` says `version` runs hooks defined in
/// configuration (2.54 and later).
#[cfg(feature = "test-util")]
pub fn runs_hooks_from_configuration(version: &str) -> bool {
    parse_version(version).is_some_and(|v| v >= HOOKS_FROM_CONFIGURATION)
}

/// A git version: major, minor and patch.
type Version = (u32, u32, u32);

/// The first git that runs hooks defined in configuration
/// (`hook.<name>.command`, `git help hook`). It knows no
/// `hook.<event>.enabled`, which came in a later version (2.56.1 has it).
const HOOKS_FROM_CONFIGURATION: Version = (2, 54, 0);

/// The version a `git --version` line says, as major, minor and patch:
/// `git version 2.56.1`, `git version 2.54.0 (Apple Git-157)`,
/// `git version 2.45.1.windows.1`. A missing patch is 0.
fn parse_version(text: &str) -> Option<Version> {
    let number = text
        .trim()
        .strip_prefix("git version ")?
        .split_whitespace()
        .next()?;
    let mut parts = number.split('.').map(|part| {
        let end = part
            .find(|c: char| !c.is_ascii_digit())
            .unwrap_or(part.len());
        part[..end].parse::<u32>().ok()
    });
    let major = parts.next()??;
    let minor = parts.next()??;
    let patch = parts.next().flatten().unwrap_or(0);
    Some((major, minor, patch))
}

/// The version of the git program in use, as its `--version` says now;
/// `None` when it says nothing [`parse_version`] reads. Asked at every call
/// and never kept: the git at a path can change while the daemon runs (on
/// macOS `/usr/bin/git` is the selected developer tools' git, and an update
/// of them changes it), and what it said before would then decide for
/// another git.
async fn program_version() -> Result<Option<Version>, GitError> {
    let ran = run(
        git_command(Path::new("/"), &["--version"]),
        local_timeout(),
        None,
        ERROR_OUTPUT_MAX,
    )
    .await?;
    ran.ok()?;
    Ok(parse_version(&ran.stdout_text()))
}

/// What git was last found to be: not looked for yet, missing, or there.
static INSTALLED: AtomicU8 = AtomicU8::new(NOT_CHECKED);
const NOT_CHECKED: u8 = 0;
const MISSING: u8 = 1;
const FOUND: u8 = 2;

fn remember_installed(found: bool) {
    INSTALLED.store(if found { FOUND } else { MISSING }, Ordering::Relaxed);
}

/// Whether git can be run: `<program> --version` starts and succeeds. The
/// answer is kept for [`installed_as_last_found`].
pub async fn is_installed() -> bool {
    // `--version` needs no repository: any folder that exists will do.
    let ran = run(
        git_command(Path::new("/"), &["--version"]),
        local_timeout(),
        None,
        ERROR_OUTPUT_MAX,
    )
    .await;
    let found = matches!(ran, Ok(ran) if ran.status.success());
    remember_installed(found);
    found
}

/// What git was found to be the last time [`is_installed`] ran, or when it
/// could not be started since; `None` before either. Runs no git, for
/// `GET /v1/health`: the daemon looks for git only when something asks for
/// it, since where git is not installed, running it can open the system's
/// dialog offering to install it.
pub fn installed_as_last_found() -> Option<bool> {
    match INSTALLED.load(Ordering::Relaxed) {
        FOUND => Some(true),
        MISSING => Some(false),
        _ => None,
    }
}

/// [`GitError::NotInstalled`] for `e` that says the git program itself was
/// not found, else `e`. Only for a command run in a folder known to exist:
/// a missing working folder fails the same way.
fn missing_program(e: GitError) -> GitError {
    match e {
        GitError::Io(io) if io.kind() == std::io::ErrorKind::NotFound => {
            remember_installed(false);
            GitError::NotInstalled
        }
        e => e,
    }
}

/// Builds a git command with a sanitized environment. `LC_ALL`/`LANGUAGE` are
/// pinned to `C` so the stderr patterns we match are never localized, and no
/// plugin secret is passed on.
fn git_command(cwd: &Path, args: &[&str]) -> Command {
    let mut cmd = Command::new(program());
    cmd.args(args)
        .current_dir(cwd)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("LC_ALL", "C")
        .env("LANGUAGE", "C")
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .kill_on_drop(true);
    remove_plugin_secrets(&mut cmd);
    cmd
}

/// Runs git for at most [`local_timeout`]; see [`git_within`].
async fn git_raw(cwd: &Path, args: &[&str]) -> Result<Ran, GitError> {
    git_within(cwd, args, local_timeout()).await
}

/// Runs git for at most `timeout`, in a process group of its own: when the
/// time is up (`TimedOut`) or the future is dropped, git is killed together
/// with whatever it started (a hook, a filter).
async fn git_within(cwd: &Path, args: &[&str], timeout: Duration) -> Result<Ran, GitError> {
    run(git_command(cwd, args), timeout, None, OUTPUT_MAX).await
}

fn stderr_of(out: &Ran) -> String {
    String::from_utf8_lossy(&out.stderr).trim().to_string()
}

fn stdout_of(out: &Ran) -> String {
    out.stdout_text()
}

/// Runs git and returns trimmed stdout, mapping failures to typed errors.
async fn git(cwd: &Path, args: &[&str]) -> Result<String, GitError> {
    let out = git_raw(cwd, args).await?;
    if out.status.success() {
        return Ok(stdout_of(&out));
    }
    let stderr = stderr_of(&out);
    if stderr.contains("not a git repository") {
        Err(GitError::NotAGitRepo)
    } else {
        Err(GitError::Command { stderr })
    }
}

/// Runs git and reports only whether it exited successfully.
async fn git_ok(cwd: &Path, args: &[&str]) -> Result<bool, GitError> {
    Ok(git_raw(cwd, args).await?.status.success())
}

/// Resolves `path` to its repository root and default branch. A path that is
/// not an existing directory is [`GitError::PathNotFound`]; git that cannot
/// be started is [`GitError::NotInstalled`].
///
/// The default branch is the one named by `origin/HEAD`, else the checked-out
/// branch, else (detached HEAD) a local `main` or `master`.
pub async fn validate_repo(path: &Path) -> Result<RepoInfo, GitError> {
    // The folder exists by then, so a git that cannot start is not there.
    repo_info(path).await.map_err(missing_program)
}

async fn repo_info(path: &Path) -> Result<RepoInfo, GitError> {
    // git runs in `path`, so without this a missing directory would surface
    // as an I/O error from starting git rather than as a bad path.
    match tokio::fs::metadata(path).await {
        Ok(meta) if meta.is_dir() => {}
        Ok(_) => return Err(GitError::PathNotFound(path.to_owned())),
        Err(e)
            if matches!(
                e.kind(),
                std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
            ) =>
        {
            return Err(GitError::PathNotFound(path.to_owned()));
        }
        Err(e) => return Err(e.into()),
    }
    if git(path, &["rev-parse", "--is-bare-repository"]).await? == "true" {
        return Err(GitError::BareRepo);
    }
    let root = PathBuf::from(git(path, &["rev-parse", "--show-toplevel"]).await?);
    let default_branch = default_branch(&root).await?;
    Ok(RepoInfo {
        root,
        default_branch,
    })
}

async fn default_branch(root: &Path) -> Result<String, GitError> {
    let origin = git_raw(
        root,
        &["symbolic-ref", "--short", "refs/remotes/origin/HEAD"],
    )
    .await?;
    if origin.status.success() {
        let name = stdout_of(&origin);
        let name = name.strip_prefix("origin/").unwrap_or(&name);
        if !name.is_empty() {
            return Ok(name.to_string());
        }
    }
    let head = git_raw(root, &["symbolic-ref", "--short", "HEAD"]).await?;
    if head.status.success() {
        let name = stdout_of(&head);
        if !name.is_empty() {
            return Ok(name);
        }
    }
    for candidate in ["main", "master"] {
        let reference = format!("refs/heads/{candidate}");
        if git_ok(root, &["show-ref", "--verify", "--quiet", &reference]).await? {
            return Ok(candidate.to_string());
        }
    }
    Err(GitError::NoDefaultBranch)
}

/// The branch of a new repository ([`init_repo`]).
const NEW_REPO_BRANCH: &str = "main";
/// The message of a new repository's first commit ([`init_repo`]).
const FIRST_COMMIT_MESSAGE: &str = "Initial commit";

/// Makes a new git repository at `path`: the folder, which must be missing
/// or empty (else [`GitError::FolderNotEmpty`]), then `git init` on the
/// branch [`NEW_REPO_BRANCH`] and one empty commit, [`FIRST_COMMIT_MESSAGE`],
/// so that worktrees have something to branch from.
///
/// It is the user's repository and their first commit, so git runs with the
/// user's own configuration and identity, not the isolated one of the
/// feedback tool. Only an identity git would guess from the user and host
/// names is refused (`user.useConfigOnly`): with none configured the answer
/// is [`GitError::IdentityMissing`]. When anything fails, what was made is
/// removed again: the folder, when it was missing, else what git put in it.
///
/// A path with a `..` part is refused before anything is made: after a
/// missing folder, `..` names one folder to these checks and another to git
/// once the missing one exists. The service passes a canonical path.
pub async fn init_repo(path: &Path) -> Result<RepoInfo, GitError> {
    let path = std::path::absolute(path)?;
    if path
        .components()
        .any(|part| part == std::path::Component::ParentDir)
    {
        return Err(GitError::Io(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "a new repository's path must not hold `..`",
        )));
    }
    // The first folder this makes: the topmost one of `path` that is missing.
    let made = match tokio::fs::symlink_metadata(&path).await {
        Ok(_) if is_empty_folder(&path).await => None,
        Ok(_) => return Err(GitError::FolderNotEmpty(path)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Some(first_missing(&path).await),
        Err(e) => return Err(e.into()),
    };
    let created = async {
        if made.is_some() {
            tokio::fs::create_dir_all(&path).await?;
        }
        init_and_commit(&path).await.map_err(missing_program)
    }
    .await;
    if created.is_err() {
        take_back_init(&path, made.as_deref()).await;
    }
    created
}

/// Whether `path` is a folder (or a link to one) that holds nothing.
async fn is_empty_folder(path: &Path) -> bool {
    match tokio::fs::read_dir(path).await {
        Ok(mut entries) => matches!(entries.next_entry().await, Ok(None)),
        Err(_) => false,
    }
}

/// The topmost of `path` and its parents that does not exist; `path` is
/// absolute and missing.
async fn first_missing(path: &Path) -> PathBuf {
    let mut top = path;
    for parent in path.ancestors().skip(1) {
        if tokio::fs::symlink_metadata(parent).await.is_ok() {
            break;
        }
        top = parent;
    }
    top.to_owned()
}

async fn init_and_commit(path: &Path) -> Result<RepoInfo, GitError> {
    let init = git_raw(path, &["init", "--quiet", "-b", NEW_REPO_BRANCH]).await?;
    if !init.status.success() {
        return Err(GitError::Command {
            stderr: stderr_of(&init),
        });
    }
    let commit = git_raw(
        path,
        &[
            "-c",
            "user.useConfigOnly=true",
            "commit",
            "--quiet",
            "--allow-empty",
            "-m",
            FIRST_COMMIT_MESSAGE,
        ],
    )
    .await?;
    if !commit.status.success() {
        let stderr = stderr_of(&commit);
        return Err(if stderr.contains(IDENTITY_MISSING) {
            GitError::IdentityMissing
        } else {
            GitError::Command { stderr }
        });
    }
    repo_info(path).await
}

/// Removes what a failed [`init_repo`] made: `made`, the first folder it
/// created, or else everything in `path`, which was an empty folder. Best
/// effort: what cannot be removed stays, and is logged.
async fn take_back_init(path: &Path, made: Option<&Path>) {
    let removed = match made {
        Some(made) => match tokio::fs::remove_dir_all(made).await {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            other => other,
        },
        None => empty_out(path).await,
    };
    if let Err(e) = removed {
        tracing::warn!("could not remove what a new repository that failed left behind: {e}");
    }
}

/// Removes everything in the folder `path`, but not the folder.
async fn empty_out(path: &Path) -> std::io::Result<()> {
    let mut entries = tokio::fs::read_dir(path).await?;
    while let Some(entry) = entries.next_entry().await? {
        if entry.file_type().await?.is_dir() {
            tokio::fs::remove_dir_all(entry.path()).await?;
        } else {
            tokio::fs::remove_file(entry.path()).await?;
        }
    }
    Ok(())
}

/// Branch an intent's agent works on.
pub fn branch_name_for_intent(slug: &str) -> String {
    format!("intent/{slug}")
}

/// Whether `name` is usable as the name of a local branch. Refused before
/// git runs: an empty name, `@`, a leading `-`, whitespace or control
/// characters, `..`, `@{`, and a trailing `/` or `.lock`. Anything else must
/// pass `git check-ref-format --branch`, of which only the exit status is read.
pub async fn is_valid_branch_name(repo_root: &Path, name: &str) -> Result<bool, GitError> {
    let refused = name.is_empty()
        || name == "@"
        || name.starts_with('-')
        || name.chars().any(|c| c.is_whitespace() || c.is_control())
        || name.contains("..")
        || name.contains("@{")
        || name.ends_with('/')
        || name.ends_with(".lock");
    if refused {
        return Ok(false);
    }
    git_ok(repo_root, &["check-ref-format", "--branch", name]).await
}

/// Whether the local branch `refs/heads/<branch>` exists. Nothing is fetched,
/// and tags and remote-tracking branches of the same name do not count.
pub async fn branch_exists(repo_root: &Path, branch: &str) -> Result<bool, GitError> {
    let reference = format!("refs/heads/{branch}");
    git_ok(repo_root, &["show-ref", "--verify", "--quiet", &reference]).await
}

/// The commit the local branch spelled exactly `name` points at; `None`
/// when there is no such branch. One `git for-each-ref` of
/// `refs/heads/<name>`, which names each ref it lists as the ref is kept,
/// and only the ref `refs/heads/<name>`, byte for byte, counts. So, unlike
/// [`branch_exists`], another spelling is never taken for the branch: on a
/// file system that ignores case a loose ref's file also answers for
/// `refs/heads/MAIN`, and the answer would change once the refs are packed.
/// Nothing is fetched. The caller checks `name` with
/// [`is_valid_branch_name`] first.
pub async fn local_branch_commit(repo_root: &Path, name: &str) -> Result<Option<String>, GitError> {
    let reference = format!("refs/heads/{name}");
    let ran = isolated(
        repo_root,
        &[
            "for-each-ref",
            "--format=%(objectname) %(refname)",
            &reference,
        ],
    )
    .await?;
    ran.ok()?;
    // Each line: `<commit id> <ref>`. A ref's name holds no space.
    Ok(ran.stdout_text().lines().find_map(|line| {
        let (commit, listed) = line.split_once(' ')?;
        (listed == reference && is_commit_id(commit)).then(|| commit.to_owned())
    }))
}

/// How the checkout of a new worktree runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Checkout {
    /// As the repository's configuration says: its hooks run, and its
    /// filters, Git LFS's included.
    Configured,
    /// For content someone else may have written ([`untrusted_worktree`]),
    /// on every git from 2.36 up. Nothing of the repository's runs on the
    /// content but its filters, or reaches outside:
    /// - No hook runs on the branch's files. The hooks folder is
    ///   `/dev/null`, a device and never a folder, so no hook can be in it.
    ///   The worktree is made with no files first, and git is asked, in it
    ///   and with the settings that fill it, whether any hook defined in
    ///   configuration would run (git 2.54 and later run such hooks; 2.54
    ///   knows no switch for a whole event, only one per hook's name). When
    ///   it cannot say none would, nothing is checked out
    ///   ([`GitError::NotSafe`]).
    /// - No file-system monitor is started (`core.fsmonitor=false`).
    /// - No git transport runs. A partial clone that lacks some of the
    ///   commit's files is told before anything is made
    ///   ([`GitError::NotFetched`]): the check reads the promisor remote
    ///   from the repository's configuration, and `GIT_NO_LAZY_FETCH=1`,
    ///   which git 2.45 and later know, is a second guard. On git 2.36 to
    ///   2.44 the check alone stands: a promisor remote set only through
    ///   inherited `GIT_CONFIG_*` variables, or written as an integer
    ///   (`promisor = 2`), is not seen by it, and those gits do not know
    ///   `GIT_NO_LAZY_FETCH`, so there such a clone can fetch what it lacks.
    /// - Git LFS downloads nothing (`GIT_LFS_SKIP_SMUDGE=1`): its files stay
    ///   pointer files until someone runs `git lfs pull`.
    ///
    /// What still runs on the content: the filters the repository's
    /// configuration defines and its `.gitattributes` choose (each is
    /// given a file's content; Git LFS's passes pointers through), and
    /// git's own conversions (line endings, `ident`, encodings). Making the
    /// worktree can run a `reference-transaction` hook of the owner's in
    /// the owner's repository, as for any branch made there: it is given
    /// the daemon's branch name and commit ids, nothing of the content.
    Untrusted,
}

impl Checkout {
    /// The git command `args` for a checkout of this kind.
    fn command(self, cwd: &Path, args: &[&str]) -> Command {
        match self {
            Checkout::Configured => git_command(cwd, args),
            Checkout::Untrusted => untrusted_command(cwd, &[], args),
        }
    }
}

/// The git command `args` with the settings and environment of
/// [`Checkout::Untrusted`], and `extra` settings after them (the switches
/// [`switched_off`] makes).
fn untrusted_command(cwd: &Path, extra: &[String], args: &[&str]) -> Command {
    let hooks_off = configured_hooks_off();
    let all: Vec<&str> = [
        "-c",
        "core.hooksPath=/dev/null",
        "-c",
        "core.fsmonitor=false",
    ]
    .into_iter()
    .chain(hooks_off.iter().map(String::as_str))
    .chain(extra.iter().map(String::as_str))
    .chain(args.iter().copied())
    .collect();
    let mut cmd = git_command(cwd, &all);
    cmd.env("GIT_LFS_SKIP_SMUDGE", "1")
        .env("GIT_NO_LAZY_FETCH", "1");
    cmd
}

/// The longest name of a hook defined in configuration that goes into an
/// argument.
const MAX_HOOK_NAME_BYTES: usize = 128;

/// Whether `name`, a hook's name read from configuration, may go into
/// `-c hook.<name>.enabled=false`. Such a name is a configuration
/// subsection, which can hold almost any character; this takes 1 to
/// [`MAX_HOOK_NAME_BYTES`] ASCII letters, digits, `.`, `_` and `-`, so git
/// reads the setting back as that hook's and nothing else: no `=` ends the
/// name early, and no space, quote or line break changes how it is read.
fn is_hook_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= MAX_HOOK_NAME_BYTES
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

/// `-c hook.<name>.enabled=false` for each of `names`, which pass
/// [`is_hook_name`]: git 2.54 and later then run none of those hooks.
fn switched_off<'a>(names: impl IntoIterator<Item = &'a String>) -> Vec<String> {
    names
        .into_iter()
        .flat_map(|name| ["-c".to_owned(), format!("hook.{name}.enabled=false")])
        .collect()
}

/// Every name `cmd`, a `git config -z --name-only --get-regexp ^hook\.`,
/// lists in a key `hook.<name>.<key>`, once each, in git's order; a
/// `hook.<key>` names none. A failed read is an error.
async fn hook_names(cmd: Command) -> Result<Vec<String>, GitError> {
    let ran = run(cmd, local_timeout(), None, OUTPUT_MAX).await?;
    match ran.status.code() {
        Some(0) => {}
        // No key matches.
        Some(1) => return Ok(Vec::new()),
        status => return Err(GitError::Failed { status }),
    }
    let mut names: Vec<String> = Vec::new();
    for key in ran.stdout.split(|b| *b == 0).filter(|key| !key.is_empty()) {
        let key = String::from_utf8_lossy(key);
        let Some((name, _)) = key
            .strip_prefix("hook.")
            .and_then(|rest| rest.rsplit_once('.'))
        else {
            continue;
        };
        if !names.iter().any(|seen| seen == name) {
            names.push(name.to_owned());
        }
    }
    Ok(names)
}

/// The arguments of `git config` that list a configuration's hook keys.
const HOOK_KEYS: [&str; 4] = ["config", "-z", "--name-only", "--get-regexp"];
const HOOK_KEYS_PATTERN: &str = r"^hook\.";

/// The events the filling of an untrusted worktree ([`FILL`]) can fire, as
/// git 2.54.0 and 2.56.1 run it: tried with a configured hook for every
/// event of [`HOOK_EVENTS`], these two ran, and no other.
const FILL_EVENTS: [&str; 2] = ["reference-transaction", "post-index-change"];

/// What fills a worktree made with no files: the command `git worktree add`
/// runs inside a new worktree to check it out, so the worktree ends as the
/// one-step command leaves it (the same `HEAD`, index, files and
/// `ORIG_HEAD`), never recursing into submodules.
const FILL: [&str; 4] = ["reset", "--hard", "--no-recurse-submodules", "--quiet"];

/// What git says when it lists no hook for an event (git 2.54.0 and 2.56.1,
/// in the C locale `git_command` pins).
const NO_HOOKS_FOUND: &str = "no hooks found for event";

/// Whether git, asked in `dir` with the filling's settings (`switches`
/// after [`untrusted_command`]'s), would run no hook for `event`: every
/// entry of `git hook list -z <event>` is `disabled` or `event-disabled`,
/// or git says it found none. Anything else (a hook listed as it is, an
/// answer of another form, a failure) is not sure, and so false.
async fn no_hook_would_run(dir: &Path, switches: &[String], event: &str) -> bool {
    let asked = run(
        untrusted_command(dir, switches, &["hook", "list", "-z", event]),
        local_timeout(),
        None,
        OUTPUT_MAX,
    )
    .await;
    let Ok(ran) = asked else {
        return false;
    };
    match ran.status.code() {
        Some(0) => {
            let entries: Vec<&[u8]> = ran
                .stdout
                .split(|b| *b == 0)
                .filter(|entry| !entry.is_empty())
                .collect();
            !entries.is_empty()
                && entries.iter().all(|entry| {
                    entry.starts_with(b"disabled\t") || entry.starts_with(b"event-disabled\t")
                })
        }
        Some(1) => {
            ran.stdout.is_empty() && String::from_utf8_lossy(&ran.stderr).contains(NO_HOOKS_FOUND)
        }
        _ => false,
    }
}

/// Whether the repository lacks some of `commit`'s files, read without
/// fetching any. Only a partial clone can: one with a promisor remote
/// (`remote.<name>.promisor` true, or `extensions.partialClone` set). There
/// `git rev-list --objects --missing=print --no-walk <commit>` lists every
/// object of the commit's tree, each one the repository does not hold
/// marked `?`; it fetches nothing (tried on git 2.50.1, 2.54.0 and 2.56.1),
/// and runs with the untrusted settings and environment. A list cut at
/// [`OUTPUT_MAX`] cannot be known to be whole, so it counts as lacking.
async fn lacks_objects(repo_root: &Path, commit: &str) -> Result<bool, GitError> {
    let ran = isolated(
        repo_root,
        &[
            "config",
            "-z",
            "--get-regexp",
            r"^(extensions\.partialclone|remote\..*\.promisor)$",
        ],
    )
    .await?;
    let promisor = match ran.status.code() {
        Some(0) => ran.stdout.split(|b| *b == 0).any(|entry| {
            let entry = String::from_utf8_lossy(entry);
            // `<key>\n<value>`; a key with no value is true.
            match entry.split_once('\n') {
                Some(("extensions.partialclone", value)) => !value.is_empty(),
                Some((_, value)) => {
                    matches!(
                        value.to_ascii_lowercase().as_str(),
                        "true" | "yes" | "on" | "1"
                    )
                }
                None => !entry.is_empty(),
            }
        }),
        Some(1) => false,
        status => return Err(GitError::Failed { status }),
    };
    if !promisor {
        return Ok(false);
    }
    let ran = run(
        untrusted_command(
            repo_root,
            &[],
            &[
                "rev-list",
                "--objects",
                "--missing=print",
                "--no-walk",
                commit,
            ],
        ),
        local_timeout(),
        None,
        OUTPUT_MAX,
    )
    .await?;
    ran.ok()?;
    if ran.stdout.len() as u64 >= OUTPUT_MAX {
        return Ok(true);
    }
    Ok(ran
        .stdout
        .split(|b| *b == b'\n')
        .any(|line| line.first() == Some(&b'?')))
}

/// [`create_worktree_with`] for [`Checkout::Untrusted`], in steps, so that
/// no hook runs on the files of `commit`, a commit someone else may have
/// written:
/// 0. Before anything is made, the version of the git in use is read (at
///    every checkout, never from an earlier one: [`program_version`]); one
///    that cannot be read is [`GitError::NotSafe`]. A partial clone that
///    lacks some of the commit's files is [`GitError::NotFetched`]
///    ([`lacks_objects`]).
/// 1. The worktree is made with no files (`worktree add --no-checkout`), so
///    git runs no `post-checkout` hook for it.
/// 2. On git 2.54 and later, the names of the hooks the configuration
///    defines are read inside the new worktree (so an include that applies
///    only there is seen), each is switched off ([`switched_off`]), and git
///    is asked, with exactly the settings that fill the worktree, whether
///    any hook would still run for an event the filling fires
///    ([`FILL_EVENTS`], [`no_hook_would_run`]). A name that breaks
///    [`is_hook_name`], a hook that would run, or a question that cannot be
///    asked or answered is [`GitError::NotSafe`]. Before 2.54 git runs no
///    hook from configuration and there is nothing to ask.
/// 3. The worktree is filled ([`FILL`]) with those settings.
///
/// Whatever fails from step 1 on takes back what it made, but a time-out
/// (discarded as every agent's is) and a branch that was there before: the
/// folder, its registration and the branch ([`take_back_worktree`]). When
/// step 1 itself fails, git has removed what it made of the folder and its
/// registration, and keeps the branch it made first: only that is taken
/// back ([`delete_branch_made_from`]).
async fn untrusted_worktree(
    repo_root: &Path,
    dir: PathBuf,
    branch: &str,
    commit: &str,
) -> Result<PathBuf, GitError> {
    let Some(version) = program_version().await? else {
        return Err(GitError::NotSafe);
    };
    if lacks_objects(repo_root, commit).await? {
        return Err(GitError::NotFetched);
    }
    let dir_arg = dir.to_string_lossy().into_owned();
    let added = run(
        untrusted_command(
            repo_root,
            &[],
            &[
                "worktree",
                "add",
                "--no-checkout",
                "--no-track",
                "-b",
                branch,
                "--",
                &dir_arg,
                commit,
            ],
        ),
        checkout_timeout(),
        None,
        OUTPUT_MAX,
    )
    .await;
    let out = match added {
        Ok(out) => out,
        Err(GitError::TimedOut) => {
            discard_unfinished_worktree(repo_root, &dir, branch, commit).await;
            return Err(GitError::TimedOut);
        }
        Err(e) => {
            // git did not run, or its run could not be read: never the
            // branch that was there before (that is a failed status, below).
            let _ = delete_branch_made_from(repo_root, branch, commit).await;
            return Err(e);
        }
    };
    if !out.status.success() {
        let failed = worktree_add_failure(stderr_of(&out), branch, &dir);
        if !matches!(failed, GitError::BranchExists(_)) {
            let _ = delete_branch_made_from(repo_root, branch, commit).await;
        }
        return Err(failed);
    }
    match fill_untrusted(&dir, version).await {
        Ok(()) => Ok(dir),
        Err(e) => {
            take_back_worktree(repo_root, &dir, branch, commit).await;
            Err(e)
        }
    }
}

/// Steps 2 and 3 of [`untrusted_worktree`], in `dir`, a new worktree that
/// holds no file yet.
async fn fill_untrusted(dir: &Path, version: Version) -> Result<(), GitError> {
    let mut switches = Vec::new();
    if version >= HOOKS_FROM_CONFIGURATION {
        let mut read = HOOK_KEYS.to_vec();
        read.push(HOOK_KEYS_PATTERN);
        let names = hook_names(untrusted_command(dir, &[], &read))
            .await
            .map_err(|_| GitError::NotSafe)?;
        if !names.iter().all(|name| is_hook_name(name)) {
            return Err(GitError::NotSafe);
        }
        switches = switched_off(&names);
        for event in FILL_EVENTS {
            if !no_hook_would_run(dir, &switches, event).await {
                return Err(GitError::NotSafe);
            }
        }
    }
    let ran = run(
        untrusted_command(dir, &switches, &FILL),
        checkout_timeout(),
        None,
        OUTPUT_MAX,
    )
    .await?;
    if ran.status.success() {
        Ok(())
    } else {
        Err(GitError::Command {
            stderr: stderr_of(&ran),
        })
    }
}

/// [`create_worktree_with`] a checkout as the repository's configuration
/// says ([`Checkout::Configured`]).
pub async fn create_worktree(
    repo_root: &Path,
    worktrees_dir: &Path,
    branch: &str,
    base: &str,
) -> Result<PathBuf, GitError> {
    create_worktree_with(repo_root, worktrees_dir, branch, base, Checkout::Configured).await
}

/// Creates `branch` from `base` in a new worktree under `worktrees_dir`,
/// tracking nothing (`--no-track`: with `branch.autoSetupMerge=always` a
/// local `base` would otherwise become the branch's upstream, and a bare
/// `git push` would go there).
///
/// The directory is `worktrees_dir/<branch with '/' replaced by '-'>`, and
/// its checkout runs as `checkout` says.
pub async fn create_worktree_with(
    repo_root: &Path,
    worktrees_dir: &Path,
    branch: &str,
    base: &str,
    checkout: Checkout,
) -> Result<PathBuf, GitError> {
    let reference = format!("refs/heads/{branch}");
    if git_ok(repo_root, &["show-ref", "--verify", "--quiet", &reference]).await? {
        return Err(GitError::BranchExists(branch.to_string()));
    }
    tokio::fs::create_dir_all(worktrees_dir).await?;
    let dir = worktrees_dir.join(branch.replace('/', "-"));
    // git makes the branch before it looks at the folder, so a taken folder
    // is refused here: no branch is left behind for a worktree never made.
    if is_taken(&dir).await? {
        return Err(GitError::WorktreeExists(dir));
    }
    if checkout == Checkout::Untrusted {
        return untrusted_worktree(repo_root, dir, branch, base).await;
    }
    let dir_arg = dir.to_string_lossy().into_owned();
    let added = run(
        checkout.command(
            repo_root,
            &[
                "worktree",
                "add",
                "--no-track",
                "-b",
                branch,
                "--",
                &dir_arg,
                base,
            ],
        ),
        checkout_timeout(),
        None,
        OUTPUT_MAX,
    )
    .await;
    let out = match added {
        Ok(out) => out,
        Err(GitError::TimedOut) => {
            discard_unfinished_worktree(repo_root, &dir, branch, base).await;
            return Err(GitError::TimedOut);
        }
        Err(e) => return Err(e),
    };
    if out.status.success() {
        return Ok(dir);
    }
    Err(worktree_add_failure(stderr_of(&out), branch, &dir))
}

/// Whether `git worktree add` would refuse `dir`: a file, a link to nothing,
/// a folder that cannot be read, or one that holds anything. Nothing there,
/// or an empty folder, is free.
async fn is_taken(dir: &Path) -> Result<bool, GitError> {
    // The entry itself, not what a link points to: a dangling link is there.
    match tokio::fs::symlink_metadata(dir).await {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(e.into()),
        Ok(_) => {}
    }
    match tokio::fs::read_dir(dir).await {
        Ok(mut entries) => Ok(entries.next_entry().await?.is_some()),
        Err(_) => Ok(true),
    }
}

/// What a failed `git worktree add -b <branch> -- <dir>` printed, as an
/// error. git announces the branch it is about to make (`Preparing worktree
/// (new branch '…')`) before anything can fail, so the word "branch" alone
/// tells nothing: only git's own sentence about a taken branch does.
fn worktree_add_failure(stderr: String, branch: &str, dir: &Path) -> GitError {
    if stderr.contains("not a git repository") {
        GitError::NotAGitRepo
    // "a branch named", or "A branch named" from an older git.
    } else if stderr.contains("branch named") && stderr.contains("already exists") {
        GitError::BranchExists(branch.to_string())
    // The folder holds something, or is gone but still registered.
    } else if stderr.contains(&format!("'{}' already exists", dir.display()))
        || stderr.contains("is a missing but")
    {
        GitError::WorktreeExists(dir.to_path_buf())
    } else {
        GitError::Command { stderr }
    }
}

/// Removes what a `git worktree add` that was stopped left behind, with
/// [`take_back_worktree`].
async fn discard_unfinished_worktree(repo_root: &Path, dir: &Path, branch: &str, base: &str) {
    take_back_worktree(repo_root, dir, branch, base).await;
    tracing::warn!("a checkout for a new worktree did not finish in time and was stopped");
}

/// Removes a new worktree and what made it: the folder, its registration,
/// and the new branch while it holds nothing that `base` does not (so
/// nothing committed on it is lost). Best effort: what cannot be removed
/// stays, and a later start uses another branch and folder.
async fn take_back_worktree(repo_root: &Path, dir: &Path, branch: &str, base: &str) {
    let dir_arg = dir.to_string_lossy().into_owned();
    // `--force` twice: a worktree stopped before its checkout ended is
    // still locked.
    let removed = git_ok(
        repo_root,
        &["worktree", "remove", "--force", "--force", "--", &dir_arg],
    )
    .await;
    if !matches!(removed, Ok(true)) {
        // git does not know the folder (yet): it was free before this
        // checkout, so what is in it now is the checkout's.
        let _ = tokio::fs::remove_dir_all(dir).await;
        // Then this one registration, should there be one after all. Never
        // `prune`: it would drop every worktree whose folder is missing, a
        // user's on a volume that is not mounted included.
        let _ = git_ok(
            repo_root,
            &["worktree", "remove", "--force", "--force", "--", &dir_arg],
        )
        .await;
    }
    let _ = delete_branch_made_from(repo_root, branch, base).await;
}

/// Removes a worktree (and its directory), discarding uncommitted changes.
pub async fn remove_worktree(repo_root: &Path, worktree: &Path) -> Result<(), GitError> {
    let wt = worktree.to_string_lossy().into_owned();
    let out = git_within(
        repo_root,
        &["worktree", "remove", "--force", "--", &wt],
        checkout_timeout(),
    )
    .await?;
    if out.status.success() {
        return Ok(());
    }
    let stderr = stderr_of(&out);
    if stderr.contains("not a git repository") {
        Err(GitError::NotAGitRepo)
    } else {
        Err(GitError::Command { stderr })
    }
}

// What follows is used by the feedback tool in a user's repository.
//
// Every command is isolated (see [`isolated_command`]) and runs in a process
// group of its own for a bounded time (see [`run`]): the whole group is
// killed when the time is up or the future is dropped. None returns or logs
// what git printed. A value from the user is passed after `--` or where git
// cannot read it as an option, and one starting with `-` is refused before
// git runs. Over SSH, ssh itself may still prompt on a terminal the daemon
// has (an unknown host key, a passphrase); a push then waits until its
// timeout.

/// The longest a local git command may take, for the feedback tool and for
/// an agent's quick commands (checking a branch, reading a name).
pub const LOCAL_TIMEOUT: Duration = Duration::from_secs(60);
/// The longest making or removing an agent's worktree may take. A checkout
/// runs the repository's hooks and filters (Git LFS downloads files), so it
/// gets far longer than [`LOCAL_TIMEOUT`]. It is still bounded: while one
/// runs, no other agent or intent can start.
pub const CHECKOUT_TIMEOUT: Duration = Duration::from_secs(600);
/// The most of stdout a command keeps; the rest is read and dropped.
const OUTPUT_MAX: u64 = 16 * 1024 * 1024;
/// The most of stderr a command keeps, only ever to classify a failure.
const ERROR_OUTPUT_MAX: u64 = 64 * 1024;

tokio::task_local! {
    /// Another [`LOCAL_TIMEOUT`] and [`CHECKOUT_TIMEOUT`] for one task (see
    /// [`with_git_timeout`]).
    static TIMEOUT_OVERRIDE: Duration;
}

/// The time a local command may take in this task.
pub(crate) fn local_timeout() -> Duration {
    TIMEOUT_OVERRIDE
        .try_with(|timeout| *timeout)
        .unwrap_or(LOCAL_TIMEOUT)
}

/// The time making or removing a worktree may take in this task.
fn checkout_timeout() -> Duration {
    TIMEOUT_OVERRIDE
        .try_with(|timeout| *timeout)
        .unwrap_or(CHECKOUT_TIMEOUT)
}

/// Runs `f` with every local git command, a checkout included, limited to
/// `timeout` instead of [`LOCAL_TIMEOUT`] or [`CHECKOUT_TIMEOUT`].
#[cfg(feature = "test-util")]
pub async fn with_git_timeout<F: std::future::Future>(timeout: Duration, f: F) -> F::Output {
    TIMEOUT_OVERRIDE.scope(timeout, f).await
}

/// `f` (a git call not made through [`run`]) limited to [`local_timeout`];
/// git is killed when the time is up.
pub(crate) async fn bounded<T>(
    f: impl std::future::Future<Output = Result<T, GitError>>,
) -> Result<T, GitError> {
    tokio::time::timeout(local_timeout(), f)
        .await
        .unwrap_or(Err(GitError::TimedOut))
}

/// Configuration given ahead of the repository's own: no hook from the
/// hooks folder, file-system monitor or signing program runs, no background
/// maintenance starts, and a sparse checkout of the user's does not narrow
/// what is committed. Hooks defined in configuration are switched off by
/// event ([`configured_hooks_off`], which [`isolated_command`] adds; git
/// 2.56 honours it, 2.54 does not), and for the feedback tool's commands
/// that write, also by name ([`HooksOff`]).
const ISOLATED_CONFIG: [&str; 14] = [
    "-c",
    "core.hooksPath=/dev/null",
    "-c",
    "core.fsmonitor=false",
    "-c",
    "commit.gpgSign=false",
    "-c",
    "gc.auto=0",
    "-c",
    "maintenance.auto=false",
    "-c",
    "core.sparseCheckout=false",
    "-c",
    "index.sparse=false",
];

/// Variables the daemon may have inherited that would point git at other
/// objects or refs, put another identity or date on a commit, or add or
/// replace configuration (the numbered `GIT_CONFIG_KEY_<n>` and
/// `GIT_CONFIG_VALUE_<n>` are removed as well, see
/// [`INHERITED_CONFIG_PREFIXES`]).
const UNWANTED_ENV: [&str; 18] = [
    "GIT_CONFIG_PARAMETERS",
    "GIT_CONFIG_COUNT",
    "GIT_CONFIG_GLOBAL",
    "GIT_CONFIG_SYSTEM",
    "GIT_CONFIG_NOSYSTEM",
    "GIT_CONFIG",
    "GIT_COMMON_DIR",
    "GIT_OBJECT_DIRECTORY",
    "GIT_ALTERNATE_OBJECT_DIRECTORIES",
    "GIT_NAMESPACE",
    "GIT_CEILING_DIRECTORIES",
    "GIT_AUTHOR_NAME",
    "GIT_AUTHOR_EMAIL",
    "GIT_AUTHOR_DATE",
    "GIT_COMMITTER_NAME",
    "GIT_COMMITTER_EMAIL",
    "GIT_COMMITTER_DATE",
    "SSH_ASKPASS",
];

/// The numbered configuration variables (`GIT_CONFIG_KEY_0`, …), found by
/// looking through the daemon's environment.
const INHERITED_CONFIG_PREFIXES: [&[u8]; 2] = [b"GIT_CONFIG_KEY_", b"GIT_CONFIG_VALUE_"];

/// Every hook event git documents, in the order of `githooks(5)` of git
/// 2.56.1. A hook runs for one of these from the hooks folder
/// (`core.hooksPath`) or from git's configuration (`hook.<name>.event` and
/// `hook.<name>.command`, `git help hook`, from git 2.54);
/// [`configured_hooks_off`] switches the second kind off for each, on a git
/// that knows that switch (2.56 does, 2.54 does not).
const HOOK_EVENTS: [&str; 28] = [
    "applypatch-msg",
    "pre-applypatch",
    "post-applypatch",
    "pre-commit",
    "pre-merge-commit",
    "prepare-commit-msg",
    "commit-msg",
    "post-commit",
    "pre-rebase",
    "post-checkout",
    "post-merge",
    "pre-push",
    "pre-receive",
    "update",
    "proc-receive",
    "post-receive",
    "post-update",
    "reference-transaction",
    "push-to-checkout",
    "pre-auto-gc",
    "post-rewrite",
    "sendemail-validate",
    "fsmonitor-watchman",
    "p4-changelist",
    "p4-prepare-changelist",
    "p4-post-changelist",
    "p4-pre-submit",
    "post-index-change",
];

/// `-c hook.<event>.enabled=false` for every event of [`HOOK_EVENTS`]. Git
/// 2.56 documents it as "no hooks fire for that event, regardless of any
/// per-hook settings", and there no hook defined in any configuration (the
/// system's, the user's or the repository's) runs. It is not enough on
/// every git: 2.54 runs hooks from configuration but knows no such switch,
/// and runs them all (Apple Git-157, a 2.54.0 that `/usr/bin/git` runs on
/// macOS, is one);
/// before 2.54 git runs no hook from configuration and ignores the setting.
/// So a checkout of someone else's content does not rest on it
/// ([`untrusted_worktree`]). The hooks folder is another setting
/// (`core.hooksPath`), and both are needed.
fn configured_hooks_off() -> Vec<String> {
    HOOK_EVENTS
        .iter()
        .flat_map(|event| ["-c".to_owned(), format!("hook.{event}.enabled=false")])
        .collect()
}

/// [`git_command`] with [`ISOLATED_CONFIG`] and [`configured_hooks_off`],
/// and without [`UNWANTED_ENV`]; no
/// editor (`GIT_EDITOR=:` is git's "start none"); paths are never patterns
/// (`GIT_LITERAL_PATHSPECS`); no replacement or graft the user made
/// (`git replace`) changes what a commit's history is
/// (`GIT_NO_REPLACE_OBJECTS`: a push always sends the real one); and no
/// program asks a person for a credential: an empty `GIT_ASKPASS` stops git
/// looking for one, and Git Credential Manager is told not to open a window.
fn isolated_command(cwd: &Path, args: &[&str]) -> Command {
    isolated_command_with(cwd, &HooksOff::default(), args)
}

/// [`isolated_command`] with `hooks` switched off by name as well.
fn isolated_command_with(cwd: &Path, hooks: &HooksOff, args: &[&str]) -> Command {
    let hooks_off = configured_hooks_off();
    let all: Vec<&str> = ISOLATED_CONFIG
        .iter()
        .copied()
        .chain(hooks_off.iter().map(String::as_str))
        .chain(hooks.0.iter().map(String::as_str))
        .chain(args.iter().copied())
        .collect();
    let mut cmd = git_command(cwd, &all);
    cmd.env("GIT_EDITOR", ":")
        .env("GIT_ASKPASS", "")
        .env("GCM_INTERACTIVE", "never")
        .env("GIT_LITERAL_PATHSPECS", "1")
        .env("GIT_NO_REPLACE_OBJECTS", "1");
    for name in UNWANTED_ENV {
        cmd.env_remove(name);
    }
    for (name, _) in std::env::vars_os() {
        let bytes = name.as_encoded_bytes();
        if INHERITED_CONFIG_PREFIXES
            .iter()
            .any(|prefix| bytes.starts_with(prefix))
        {
            cmd.env_remove(&name);
        }
    }
    cmd
}

/// What a command printed (the start of it) and how it ended.
struct Ran {
    status: ExitStatus,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
}

impl Ran {
    fn ok(&self) -> Result<(), GitError> {
        if self.status.success() {
            Ok(())
        } else {
            Err(GitError::Failed {
                status: self.status.code(),
            })
        }
    }

    fn stdout_text(&self) -> String {
        String::from_utf8_lossy(&self.stdout).trim().to_string()
    }
}

/// How long the pipes of a git that has ended are still read. Everything git
/// wrote is in them by then; only something it left running (a process a
/// hook started) can keep them open, and that is not waited for.
const PIPES_AFTER_EXIT: Duration = Duration::from_secs(2);

/// Runs `cmd` in a process group of its own for at most `timeout`, with
/// `input` (or nothing) on stdin. When the time is up (`TimedOut`) the whole
/// group is asked to stop, so git removes its lock files, then killed; when
/// the future is dropped it is killed at once. Once git has ended on its
/// own, what it left running is left alone and not waited for.
async fn run(
    mut cmd: Command,
    timeout: Duration,
    input: Option<&[u8]>,
    stdout_max: u64,
) -> Result<Ran, GitError> {
    cmd.stdin(if input.is_some() {
        Stdio::piped()
    } else {
        Stdio::null()
    })
    .stdout(Stdio::piped())
    .stderr(Stdio::piped());
    #[cfg(unix)]
    cmd.process_group(0);
    let mut child = cmd.spawn()?;
    // Declared after `child`, so it is dropped first: the group is killed
    // while its leader is not yet reaped and its id cannot be reused.
    let mut group = GroupKiller::of(child.id());
    let (stdin, stdout, stderr) = (child.stdin.take(), child.stdout.take(), child.stderr.take());
    let write = async move {
        if let (Some(mut pipe), Some(bytes)) = (stdin, input) {
            // git may stop reading early; its exit status tells.
            let _ = pipe.write_all(bytes).await;
        }
    };
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let status = {
        let pipes = async {
            tokio::join!(
                write,
                read_capped(stdout, stdout_max, &mut out),
                read_capped(stderr, ERROR_OUTPUT_MAX, &mut err),
            );
        };
        tokio::pin!(pipes);
        let mut read = false;
        // The limit is on git itself: the pipes are read meanwhile, but
        // their end is not what is waited for.
        let ended = tokio::time::timeout(timeout, async {
            loop {
                tokio::select! {
                    () = &mut pipes, if !read => read = true,
                    status = child.wait() => break status,
                }
            }
        })
        .await;
        match ended {
            Err(_) => {
                // Asked to stop first, so git removes its lock files. It is
                // not reaped meanwhile, so the group's id stays its own;
                // dropping `group` then kills whatever did not stop.
                group.stop().await;
                return Err(GitError::TimedOut);
            }
            Ok(Err(e)) => return Err(GitError::Io(e)),
            Ok(Ok(status)) => {
                // Reaped: the group's id may be reused from here on.
                group.disarm();
                if !read {
                    let _ = tokio::time::timeout(PIPES_AFTER_EXIT, &mut pipes).await;
                }
                status
            }
        }
    };
    Ok(Ran {
        status,
        stdout: out,
        stderr: err,
    })
}

/// Reads `pipe` to its end into `kept`, keeping at most `max` bytes. What
/// was read so far is in `kept` even when this is dropped before the end.
async fn read_capped<R: AsyncRead + Unpin>(pipe: Option<R>, max: u64, kept: &mut Vec<u8>) {
    let Some(mut pipe) = pipe else {
        return;
    };
    let _ = (&mut pipe).take(max).read_to_end(kept).await;
    let _ = tokio::io::copy(&mut pipe, &mut tokio::io::sink()).await;
}

/// [`run`] for a `Drop`: blocking, output discarded, at most `timeout`; only
/// whether git succeeded.
fn run_blocking(cmd: Command, timeout: Duration) -> bool {
    let mut cmd = cmd.into_std();
    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut cmd, 0);
    let Ok(mut child) = cmd.spawn() else {
        return false;
    };
    let deadline = std::time::Instant::now() + timeout;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return status.success(),
            Ok(None) if std::time::Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(10));
            }
            _ => {
                kill_group(Some(child.id()));
                let _ = child.kill();
                let _ = child.wait();
                return false;
            }
        }
    }
}

/// Runs an isolated command for at most [`local_timeout`].
async fn isolated(cwd: &Path, args: &[&str]) -> Result<Ran, GitError> {
    run(
        isolated_command(cwd, args),
        local_timeout(),
        None,
        OUTPUT_MAX,
    )
    .await
}

/// Runs an isolated command and keeps only whether it succeeded.
async fn isolated_ok(cwd: &Path, args: &[&str]) -> Result<(), GitError> {
    isolated(cwd, args).await?.ok()
}

/// [`isolated_ok`] with `hooks` switched off by name as well.
async fn isolated_ok_with(cwd: &Path, hooks: &HooksOff, args: &[&str]) -> Result<(), GitError> {
    run(
        isolated_command_with(cwd, hooks, args),
        local_timeout(),
        None,
        OUTPUT_MAX,
    )
    .await?
    .ok()
}

/// The hooks a repository's configuration defines by name, each switched
/// off (`-c hook.<name>.enabled=false`), for the feedback tool's commands
/// that write there: the worktree, its index, the commit and the branch,
/// and its push ([`push_commit`]). Read once for that sequence
/// ([`HooksOff::read`]), in the repository's own folder: a hook defined
/// only through an `includeIf "gitdir:…"` that matches the tool's worktree
/// and not the repository is not seen, and runs on 2.54. Git 2.54 runs
/// hooks defined in configuration and knows no switch for a whole event,
/// only one per name, so without these its hooks would run on the tool's
/// commit. The tool commits the owner's own feedback, not someone else's
/// content, so when the names cannot be read the commit goes on as before,
/// with the switches by event only; nothing is refused.
#[derive(Debug, Clone, Default)]
pub struct HooksOff(Vec<String>);

impl HooksOff {
    /// The names `repo_root`'s configuration defines, read with an
    /// isolated `git config`. A name an argument cannot hold
    /// ([`is_hook_name`]) is left out, and that hook is not switched off by
    /// name; a configuration that cannot be read gives none.
    pub async fn read(repo_root: &Path) -> HooksOff {
        let mut read = HOOK_KEYS.to_vec();
        read.push(HOOK_KEYS_PATTERN);
        match hook_names(isolated_command(repo_root, &read)).await {
            Ok(names) => {
                let held: Vec<&String> = names.iter().filter(|name| is_hook_name(name)).collect();
                if held.len() < names.len() {
                    tracing::debug!("a hook's name is not one an argument can hold, so it is not switched off by name");
                }
                HooksOff(switched_off(held))
            }
            Err(_) => {
                tracing::debug!("the hooks a repository's configuration names could not be read, so none is switched off by name");
                HooksOff::default()
            }
        }
    }
}

fn refuse_option_like(value: &str) -> Result<(), GitError> {
    if value.starts_with('-') {
        Err(GitError::UnsafeArgument)
    } else {
        Ok(())
    }
}

/// `rev` as a commit id (40 or 64 hex digits) or a local branch: any other
/// name is read as `refs/heads/<name>`, so a tag of the same name never wins.
fn branch_or_commit(rev: &str) -> Result<String, GitError> {
    refuse_option_like(rev)?;
    Ok(if is_commit_id(rev) || rev.starts_with("refs/heads/") {
        rev.to_string()
    } else {
        format!("refs/heads/{rev}")
    })
}

/// Whether `origin` has a branch `branch` as far as this repository knows:
/// the remote-tracking branch `refs/remotes/origin/<branch>` exists. Nothing
/// is fetched.
pub async fn tracking_branch_exists(repo_root: &Path, branch: &str) -> Result<bool, GitError> {
    refuse_option_like(branch)?;
    let reference = format!("refs/remotes/origin/{branch}");
    let ran = isolated(repo_root, &["show-ref", "--verify", "--quiet", &reference]).await?;
    match ran.status.code() {
        Some(0) => Ok(true),
        Some(1) => Ok(false),
        status => Err(GitError::Failed { status }),
    }
}

/// What `path` is at `rev` (a local branch or a commit id, see
/// [`show_file`]): `blob` (a file or a link), `tree` (a folder) or `commit`
/// (a submodule, mode 160000); `None` when nothing is there or `rev` names
/// nothing. Read from the tree entry (`git ls-tree -z --full-tree <rev> --
/// <path>`), not from the object, which a submodule's commit is not in this
/// repository to have.
pub async fn path_kind(
    repo_root: &Path,
    rev: &str,
    path: &str,
) -> Result<Option<String>, GitError> {
    let rev = branch_or_commit(rev)?;
    let ran = isolated(
        repo_root,
        &["ls-tree", "-z", "--full-tree", &rev, "--", path],
    )
    .await?;
    if !ran.status.success() {
        return Ok(None);
    }
    // Each entry: `<mode> SP <type> SP <id> TAB <path>`, ended by NUL.
    Ok(ran.stdout.split(|b| *b == 0).find_map(|entry| {
        let tab = entry.iter().position(|b| *b == b'\t')?;
        if entry[tab + 1..] != *path.as_bytes() {
            return None;
        }
        let kind = entry[..tab].split(|b| *b == b' ').nth(1)?;
        Some(String::from_utf8_lossy(kind).into_owned())
    }))
}

/// The URL pushes to `origin` go to, as configured: `remote.origin.pushurl`
/// when set, else `remote.origin.url`, with any user name and password
/// removed (`https://user:token@host/…` is `https://host/…`). It is read
/// with `git config`, so a `url.<base>.insteadOf` rewrite is not applied.
/// `None` when neither is set. A folder that is not a git repository (any
/// more) is an error, not `None`: `git rev-parse --git-dir` must succeed
/// first, since outside a repository `git config` reads only the user's and
/// the system's configuration.
pub async fn origin_url(repo_root: &Path) -> Result<Option<String>, GitError> {
    isolated_ok(repo_root, &["rev-parse", "--git-dir"]).await?;
    for key in ["remote.origin.pushurl", "remote.origin.url"] {
        let ran = isolated(repo_root, &["config", "--get-all", key]).await?;
        match ran.status.code() {
            Some(0) => {
                let text = String::from_utf8_lossy(&ran.stdout);
                if let Some(url) = text.lines().map(str::trim).find(|l| !l.is_empty()) {
                    return Ok(Some(without_userinfo(url)));
                }
            }
            // The key is not set.
            Some(1) => {}
            status => return Err(GitError::Failed { status }),
        }
    }
    Ok(None)
}

/// `url` without the user name and password of its authority:
/// `scheme://user:pass@host/path` and the scp-like `user@host:path`.
pub(crate) fn without_userinfo(url: &str) -> String {
    if let Some((scheme, rest)) = url.split_once("://") {
        let end = rest.find('/').unwrap_or(rest.len());
        let (authority, path) = rest.split_at(end);
        let host = authority
            .rsplit_once('@')
            .map_or(authority, |(_, host)| host);
        return format!("{scheme}://{host}{path}");
    }
    match url.split_once(':') {
        Some((before, after)) if !before.contains('/') => match before.rsplit_once('@') {
            Some((_, host)) => format!("{host}:{after}"),
            None => url.to_string(),
        },
        _ => url.to_string(),
    }
}

/// The id of the commit `rev` names; `None` when it names no commit. `rev`
/// is a full commit id or a local branch (`refs/heads/<name>` or `<name>`,
/// never a tag of that name), as in [`show_file`].
pub async fn rev_parse(repo_root: &Path, rev: &str) -> Result<Option<String>, GitError> {
    let commit = format!("{}^{{commit}}", branch_or_commit(rev)?);
    let ran = isolated(repo_root, &["rev-parse", "--verify", "--quiet", &commit]).await?;
    match ran.status.code() {
        Some(0) => Ok(Some(ran.stdout_text()).filter(|id| !id.is_empty())),
        Some(1) => Ok(None),
        status => Err(GitError::Failed { status }),
    }
}

/// Whether the commit `commit` (a full commit id) is the tip of the local
/// branch `branch` or in its history: `git merge-base --is-ancestor <commit>
/// <tip>`. `false` when the branch is gone, or the commit is not in the
/// repository.
pub async fn is_on_branch(repo_root: &Path, commit: &str, branch: &str) -> Result<bool, GitError> {
    if !is_commit_id(commit) {
        return Err(GitError::UnsafeArgument);
    }
    let Some(tip) = rev_parse(repo_root, &format!("refs/heads/{branch}")).await? else {
        return Ok(false);
    };
    if rev_parse(repo_root, commit).await?.as_deref() != Some(commit) {
        return Ok(false);
    }
    let ran = isolated(repo_root, &["merge-base", "--is-ancestor", commit, &tip]).await?;
    match ran.status.code() {
        Some(0) => Ok(true),
        Some(1) => Ok(false),
        status => Err(GitError::Failed { status }),
    }
}

/// The repository's common git directory, absolute (where `refs/` is).
pub async fn common_dir(repo_root: &Path) -> Result<PathBuf, GitError> {
    let ran = isolated(
        repo_root,
        &["rev-parse", "--path-format=absolute", "--git-common-dir"],
    )
    .await?;
    ran.ok()?;
    Ok(PathBuf::from(ran.stdout_text()))
}

/// Deletes the local branch `branch` only while it points at `commit` (a
/// full commit id): `git update-ref -d refs/heads/<branch> <commit>`. A
/// branch that moved on, or is gone, is not touched (`Failed`).
pub async fn delete_branch_at(
    repo_root: &Path,
    branch: &str,
    commit: &str,
) -> Result<(), GitError> {
    refuse_option_like(branch)?;
    let is_id = matches!(commit.len(), 40 | 64) && commit.bytes().all(|b| b.is_ascii_hexdigit());
    if !is_id {
        return Err(GitError::UnsafeArgument);
    }
    let reference = format!("refs/heads/{branch}");
    isolated_ok(repo_root, &["update-ref", "-d", &reference, commit]).await
}

/// Deletes the local branch `branch`, made from `base` (a local branch or a
/// full commit id) and not used since: only while everything on it is on
/// `base` too, so that no commit is lost with it. `base` may have gained
/// commits meanwhile. `false` when the branch was kept: it has a commit of
/// its own, or `base` is gone, or the branch is.
pub async fn delete_branch_made_from(
    repo_root: &Path,
    branch: &str,
    base: &str,
) -> Result<bool, GitError> {
    let Some(tip) = rev_parse(repo_root, &format!("refs/heads/{branch}")).await? else {
        return Ok(false);
    };
    let Some(base_tip) = rev_parse(repo_root, base).await? else {
        return Ok(false);
    };
    let ran = isolated(repo_root, &["merge-base", "--is-ancestor", &tip, &base_tip]).await?;
    match ran.status.code() {
        Some(0) => {}
        Some(1) => return Ok(false),
        status => return Err(GitError::Failed { status }),
    }
    // Only while it still points there: a commit made since is not lost.
    delete_branch_at(repo_root, branch, &tip).await?;
    Ok(true)
}

/// A local branch's tip and the values of one trailer of its message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrailerTip {
    /// Without `refs/heads/`.
    pub branch: String,
    pub commit: String,
    pub values: Vec<String>,
}

/// The tips of the local branches under `refs/heads/<namespace>/`, each with
/// the values of the trailer `key` in its message, as git reads trailers
/// (the last paragraph, never the subject; folded lines unfolded). One
/// `git for-each-ref`. `key` and each namespace are letters, digits and `-`.
pub async fn branch_tips_with_trailer(
    repo_root: &Path,
    namespaces: &[&str],
    key: &str,
) -> Result<Vec<TrailerTip>, GitError> {
    let plain =
        |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-');
    if !plain(key) || !namespaces.iter().all(|n| plain(n)) {
        return Err(GitError::UnsafeArgument);
    }
    let format = format!(
        "--format=%(objectname)%00%(refname)%00%(trailers:key={key},valueonly,unfold,separator=%x00)"
    );
    let patterns: Vec<String> = namespaces
        .iter()
        .map(|n| format!("refs/heads/{n}"))
        .collect();
    let mut args = vec!["for-each-ref", format.as_str()];
    args.extend(patterns.iter().map(String::as_str));
    let ran = isolated(repo_root, &args).await?;
    ran.ok()?;
    let mut tips = Vec::new();
    for record in ran.stdout.split(|b| *b == b'\n').filter(|r| !r.is_empty()) {
        let mut fields = record.split(|b| *b == 0);
        let (Some(commit), Some(refname)) = (fields.next(), fields.next()) else {
            continue;
        };
        let refname = String::from_utf8_lossy(refname);
        let Some(branch) = refname.strip_prefix("refs/heads/") else {
            continue;
        };
        // `refs/heads/feedback` itself matches the pattern too.
        if !namespaces.iter().any(|n| {
            branch
                .strip_prefix(n)
                .is_some_and(|rest| rest.starts_with('/'))
        }) {
            continue;
        }
        tips.push(TrailerTip {
            branch: branch.to_string(),
            commit: String::from_utf8_lossy(commit).into_owned(),
            values: fields
                .filter(|v| !v.is_empty())
                .map(|v| String::from_utf8_lossy(v).into_owned())
                .collect(),
        });
    }
    Ok(tips)
}

/// The paths `commit` (a full commit id) changes against its parent: `git
/// diff-tree -r --name-only`. Nothing is read through a filter.
pub async fn commit_changed_paths(repo_root: &Path, commit: &str) -> Result<Vec<String>, GitError> {
    let is_id = matches!(commit.len(), 40 | 64) && commit.bytes().all(|b| b.is_ascii_hexdigit());
    if !is_id {
        return Err(GitError::UnsafeArgument);
    }
    let ran = isolated(
        repo_root,
        &[
            "diff-tree",
            "--no-commit-id",
            "-r",
            "--name-only",
            "--no-renames",
            "-z",
            commit,
        ],
    )
    .await?;
    ran.ok()?;
    Ok(ran
        .stdout
        .split(|b| *b == 0)
        .filter(|p| !p.is_empty())
        .map(|p| String::from_utf8_lossy(p).into_owned())
        .collect())
}

/// What this repository knows `origin` has of some commits: see
/// [`publication`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Publication {
    /// All of them and their history are on remote-tracking branches of
    /// `origin`.
    Published,
    /// At least one commit is on none of them.
    Unpushed,
    /// There is no `refs/remotes/origin/*` at all, so nothing is known.
    NeverFetched,
}

/// Whether every commit `revs` stands for, with its history, is on a
/// remote-tracking branch of `origin`: `git rev-list --max-count=1 <revs>
/// --not --remotes=origin` prints nothing. Only local refs are read; nothing
/// is fetched. Each rev is a full commit id, a full commit id's parents
/// (`<id>^@`) or a local branch (`refs/heads/<name>`).
pub async fn publication(repo_root: &Path, revs: &[&str]) -> Result<Publication, GitError> {
    let valid = |rev: &str| {
        let id = rev.strip_suffix("^@").unwrap_or(rev);
        is_commit_id(id)
            || rev
                .strip_prefix("refs/heads/")
                .is_some_and(|name| !name.is_empty() && !name.starts_with('-'))
    };
    if revs.is_empty() || !revs.iter().all(|rev| valid(rev)) {
        return Err(GitError::UnsafeArgument);
    }
    let tracking = isolated(
        repo_root,
        &[
            "for-each-ref",
            "--count=1",
            "--format=%(refname)",
            "refs/remotes/origin",
        ],
    )
    .await?;
    tracking.ok()?;
    if tracking.stdout_text().is_empty() {
        return Ok(Publication::NeverFetched);
    }
    let mut args = vec!["rev-list", "--max-count=1"];
    args.extend_from_slice(revs);
    args.extend(["--not", "--remotes=origin", "--"]);
    let listed = isolated(repo_root, &args).await?;
    listed.ok()?;
    Ok(if listed.stdout_text().is_empty() {
        Publication::Published
    } else {
        Publication::Unpushed
    })
}

/// What the commits on top of a base change: see [`changes_since`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Changes {
    /// The paths, as many times as commits change them, in no useful order.
    Paths(Vec<String>),
    /// The head does not have the base in its history.
    NotOnBase,
    /// More commits than were to be looked at.
    TooMany,
}

/// Every path a commit after `base` up to `head` (both full commit ids)
/// changes: each commit of `git rev-list <base>..<head>` against each of its
/// parents (`git diff-tree --stdin -r -m --root --name-only --no-renames
/// -z`), so a file changed and changed back, or one a merge brings in, is
/// there too. `NotOnBase` unless `git merge-base --is-ancestor <base>
/// <head>` holds; `TooMany` past `max_commits` commits, or when the paths do
/// not fit the output git may print here. Nothing is read through a filter.
pub async fn changes_since(
    repo_root: &Path,
    base: &str,
    head: &str,
    max_commits: usize,
) -> Result<Changes, GitError> {
    let commits = match commits_since(repo_root, base, head, max_commits).await? {
        CommitsSince::Commits(commits) => commits,
        CommitsSince::NotOnBase => return Ok(Changes::NotOnBase),
        CommitsSince::TooMany => return Ok(Changes::TooMany),
    };
    if commits.is_empty() {
        return Ok(Changes::Paths(Vec::new()));
    }
    let input = format!("{}\n", commits.join("\n"));
    let ran = run(
        isolated_command(
            repo_root,
            &[
                "diff-tree",
                "--stdin",
                "-r",
                "-m",
                "--root",
                "--no-commit-id",
                "--name-only",
                "--no-renames",
                "-z",
            ],
        ),
        local_timeout(),
        Some(input.as_bytes()),
        OUTPUT_MAX + 1,
    )
    .await?;
    ran.ok()?;
    if ran.stdout.len() as u64 > OUTPUT_MAX {
        return Ok(Changes::TooMany);
    }
    Ok(Changes::Paths(
        ran.stdout
            .split(|b| *b == 0)
            .filter(|p| !p.is_empty())
            .map(|p| String::from_utf8_lossy(p).into_owned())
            .collect(),
    ))
}

/// The commits after `base` up to `head`: see [`commits_since`].
enum CommitsSince {
    Commits(Vec<String>),
    NotOnBase,
    TooMany,
}

/// `git rev-list <base>..<head>` (both full commit ids), at most
/// `max_commits` of them, else `TooMany`; `NotOnBase` unless `git merge-base
/// --is-ancestor <base> <head>` holds. Two git processes.
async fn commits_since(
    repo_root: &Path,
    base: &str,
    head: &str,
    max_commits: usize,
) -> Result<CommitsSince, GitError> {
    if !is_commit_id(base) || !is_commit_id(head) {
        return Err(GitError::UnsafeArgument);
    }
    let ancestor = isolated(repo_root, &["merge-base", "--is-ancestor", base, head]).await?;
    match ancestor.status.code() {
        Some(0) => {}
        Some(1) => return Ok(CommitsSince::NotOnBase),
        status => return Err(GitError::Failed { status }),
    }
    let max = format!("--max-count={}", max_commits.saturating_add(1));
    let range = format!("{base}..{head}");
    let listed = isolated(repo_root, &["rev-list", &max, &range, "--"]).await?;
    listed.ok()?;
    let commits: Vec<String> = String::from_utf8_lossy(&listed.stdout)
        .lines()
        .filter(|l| !l.is_empty())
        .map(str::to_owned)
        .collect();
    Ok(if commits.len() > max_commits {
        CommitsSince::TooMany
    } else {
        CommitsSince::Commits(commits)
    })
}

/// What a Git LFS pointer file starts with.
const LFS_POINTER_START: &[u8] = b"version https://git-lfs.github.com/spec/v1";
/// The largest file Git LFS writes as a pointer.
const LFS_POINTER_MAX: u64 = 1024;
/// The modes `git diff-tree --raw` gives what is no blob: nothing (a file
/// deleted) and a submodule.
const NO_BLOB_MODES: [&str; 2] = ["000000", "160000"];

/// What the commits on top of a base hold under a folder: see
/// [`lfs_pointer_since`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LfsCheck {
    /// No Git LFS pointer in any of them.
    Clean,
    /// One of them has one.
    Pointer,
    /// The head does not have the base in its history.
    NotOnBase,
    /// More commits than were to be looked at, or more than git may print
    /// here.
    TooMany,
}

/// Whether a commit after `base` up to `head` (both full commit ids) has a
/// Git LFS pointer under `folder`: a blob of at most 1024 bytes that starts
/// with `version https://git-lfs.github.com/spec/v1`. Every blob such a
/// commit puts under the folder (against each of its parents, as
/// [`changes_since`] reads them) is looked at, so a pointer committed and
/// replaced later is found too: the push publishes the whole history.
///
/// Bounded as [`changes_since`] is: `NotOnBase`, and `TooMany` past
/// `max_commits` commits or when what git prints does not fit the output it
/// may print here. Five git processes at most (`merge-base`, `rev-list`, one
/// `diff-tree --stdin --raw` over the whole range, one `cat-file
/// --batch-check` for the sizes, one `cat-file --batch` for the blobs of at
/// most 1024 bytes); nothing is read through a filter, and no larger blob is
/// read at all.
pub async fn lfs_pointer_since(
    repo_root: &Path,
    base: &str,
    head: &str,
    folder: &str,
    max_commits: usize,
) -> Result<LfsCheck, GitError> {
    let commits = match commits_since(repo_root, base, head, max_commits).await? {
        CommitsSince::Commits(commits) => commits,
        CommitsSince::NotOnBase => return Ok(LfsCheck::NotOnBase),
        CommitsSince::TooMany => return Ok(LfsCheck::TooMany),
    };
    if commits.is_empty() {
        return Ok(LfsCheck::Clean);
    }
    let diff = [
        "diff-tree",
        "--stdin",
        "-r",
        "-m",
        "--root",
        "--no-commit-id",
        "--raw",
        "--no-renames",
        "-z",
        "--",
        folder,
    ];
    let Some(changed) = run_capped(repo_root, &diff, &lines(&commits), OUTPUT_MAX).await? else {
        return Ok(LfsCheck::TooMany);
    };
    let blobs = blobs_put(&changed);
    if blobs.is_empty() {
        return Ok(LfsCheck::Clean);
    }
    let check = ["cat-file", "--batch-check"];
    let Some(sizes) = run_capped(repo_root, &check, &lines(&blobs), OUTPUT_MAX).await? else {
        return Ok(LfsCheck::TooMany);
    };
    let small = small_blobs(&sizes)?;
    if small.is_empty() {
        return Ok(LfsCheck::Clean);
    }
    // Each one comes as `<id> blob <size>` LF, the blob, LF.
    let expected: u64 = small
        .iter()
        .map(|(id, size)| format!("{id} blob {size}\n").len() as u64 + size + 1)
        .sum();
    if expected > OUTPUT_MAX {
        return Ok(LfsCheck::TooMany);
    }
    let ids: Vec<&str> = small.iter().map(|(id, _)| id.as_str()).collect();
    let Some(read) =
        run_capped(repo_root, &["cat-file", "--batch"], &lines(&ids), expected).await?
    else {
        return Err(GitError::Failed { status: None });
    };
    let mut rest = read.as_slice();
    for (id, size) in &small {
        let header = format!("{id} blob {size}\n");
        let blob = rest
            .strip_prefix(header.as_bytes())
            .and_then(|after| after.get(..usize::try_from(*size).ok()?))
            .ok_or(GitError::Failed { status: None })?;
        if blob.starts_with(LFS_POINTER_START) {
            return Ok(LfsCheck::Pointer);
        }
        rest = &rest[header.len() + blob.len()..];
        rest = rest
            .strip_prefix(b"\n")
            .ok_or(GitError::Failed { status: None })?;
    }
    Ok(LfsCheck::Clean)
}

/// `items`, one per line, for a git command's stdin.
fn lines<S: AsRef<str>>(items: &[S]) -> String {
    items
        .iter()
        .map(|item| format!("{}\n", item.as_ref()))
        .collect()
}

/// What the isolated command `args` printed with `input` on stdin; `None`
/// when that is more than `max` bytes.
async fn run_capped(
    repo_root: &Path,
    args: &[&str],
    input: &str,
    max: u64,
) -> Result<Option<Vec<u8>>, GitError> {
    let ran = run(
        isolated_command(repo_root, args),
        local_timeout(),
        Some(input.as_bytes()),
        max.saturating_add(1),
    )
    .await?;
    ran.ok()?;
    Ok((ran.stdout.len() as u64 <= max).then_some(ran.stdout))
}

/// The blobs `git diff-tree --raw -z` output puts in place, once each: the
/// new side of every entry, but a deletion's or a submodule's. Each entry is
/// `:<old mode> SP <new mode> SP <old id> SP <new id> SP <status>` NUL, then
/// its path and NUL (no renames, so one path).
fn blobs_put(raw: &[u8]) -> Vec<String> {
    let mut blobs = std::collections::BTreeSet::new();
    for field in raw.split(|b| *b == 0) {
        let Some(entry) = field.strip_prefix(b":") else {
            continue;
        };
        let Ok(entry) = std::str::from_utf8(entry) else {
            continue;
        };
        let fields: Vec<&str> = entry.split(' ').collect();
        if let [_, mode, _, id, _] = fields.as_slice() {
            if !NO_BLOB_MODES.contains(mode) && is_commit_id(id) && id.bytes().any(|b| b != b'0') {
                blobs.insert((*id).to_owned());
            }
        }
    }
    blobs.into_iter().collect()
}

/// The blobs of at most [`LFS_POINTER_MAX`] bytes in `git cat-file
/// --batch-check` output (`<id> <type> <size>` per line), with their sizes.
/// An object that is missing, or is no blob, is a failure: the commits that
/// name it are not whole here.
fn small_blobs(listed: &[u8]) -> Result<Vec<(String, u64)>, GitError> {
    let mut small = Vec::new();
    for line in listed.split(|b| *b == b'\n').filter(|l| !l.is_empty()) {
        let line = std::str::from_utf8(line).map_err(|_| GitError::Failed { status: None })?;
        let fields: Vec<&str> = line.split(' ').collect();
        let [id, "blob", size] = fields.as_slice() else {
            return Err(GitError::Failed { status: None });
        };
        let size: u64 = size
            .parse()
            .map_err(|_| GitError::Failed { status: None })?;
        if is_commit_id(id) && size <= LFS_POINTER_MAX {
            small.push(((*id).to_owned(), size));
        }
    }
    Ok(small)
}

/// Creates the local branch `branch` at `commit`, without tracking anything,
/// with `hooks` switched off. Fails when the branch exists.
pub async fn create_branch(
    repo_root: &Path,
    branch: &str,
    commit: &str,
    hooks: &HooksOff,
) -> Result<(), GitError> {
    refuse_option_like(branch)?;
    refuse_option_like(commit)?;
    isolated_ok_with(
        repo_root,
        hooks,
        &["branch", "--no-track", "--", branch, commit],
    )
    .await
}

/// Adds a worktree at `dir` (which must not exist), locked with
/// `lock_reason`, with `HEAD` detached at `commit` and the index read from it
/// but no file checked out. A commit made there keeps every other file of
/// `commit`, and nothing the repository holds (a checkout hook, a smudge
/// filter, a symbolic link) runs or is followed. The lock keeps a prune by
/// anyone else from removing the worktree while it is used, and names it.
/// `hooks` are switched off by name.
pub async fn add_detached_worktree(
    repo_root: &Path,
    dir: &Path,
    commit: &str,
    lock_reason: &str,
    hooks: &HooksOff,
) -> Result<(), GitError> {
    refuse_option_like(commit)?;
    refuse_option_like(lock_reason)?;
    let dir_arg = dir.to_string_lossy().into_owned();
    isolated_ok_with(
        repo_root,
        hooks,
        &[
            "worktree",
            "add",
            "--detach",
            "--no-checkout",
            "--lock",
            "--reason",
            lock_reason,
            "--",
            &dir_arg,
            commit,
        ],
    )
    .await?;
    isolated_ok_with(dir, hooks, &["read-tree", "HEAD"]).await
}

fn remove_worktree_command(repo_root: &Path, dir: &Path) -> Command {
    let dir_arg = dir.to_string_lossy().into_owned();
    isolated_command(
        repo_root,
        &["worktree", "remove", "--force", "--force", "--", &dir_arg],
    )
}

/// Removes the one worktree registered at `dir`, locked or not, with its
/// directory if there is one: `git worktree remove --force --force`. Nothing
/// else is pruned: a worktree of the user's whose folder is missing (moved,
/// on a volume not mounted) keeps its data.
pub async fn remove_worktree_at(repo_root: &Path, dir: &Path) -> Result<(), GitError> {
    run(
        remove_worktree_command(repo_root, dir),
        local_timeout(),
        None,
        OUTPUT_MAX,
    )
    .await?
    .ok()
}

/// [`remove_worktree_at`] for a `Drop`: blocking, at most `timeout`.
pub(crate) fn remove_worktree_at_blocking(repo_root: &Path, dir: &Path, timeout: Duration) -> bool {
    run_blocking(remove_worktree_command(repo_root, dir), timeout)
}

/// A worktree the repository knows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorktreeEntry {
    pub path: PathBuf,
    /// The lock's reason (empty when it has none); `None` when not locked.
    pub locked: Option<String>,
}

/// The repository's worktrees, the main one first: `git worktree list
/// --porcelain -z`.
pub async fn list_worktrees(repo_root: &Path) -> Result<Vec<WorktreeEntry>, GitError> {
    let ran = isolated(repo_root, &["worktree", "list", "--porcelain", "-z"]).await?;
    ran.ok()?;
    let mut entries: Vec<WorktreeEntry> = Vec::new();
    for field in ran.stdout.split(|b| *b == 0) {
        if let Some(path) = field.strip_prefix(b"worktree ") {
            entries.push(WorktreeEntry {
                path: PathBuf::from(std::ffi::OsStr::from_bytes(path)),
                locked: None,
            });
        } else if let Some(entry) = entries.last_mut() {
            if field == b"locked" {
                entry.locked = Some(String::new());
            } else if let Some(reason) = field.strip_prefix(b"locked ") {
                entry.locked = Some(String::from_utf8_lossy(reason).into_owned());
            }
        }
    }
    Ok(entries)
}

/// What git prints, in the C locale, when it knows no identity to commit as.
const IDENTITY_MISSING: &str = "Please tell me who you are";

/// Configuration for storing and committing feedback files: Git LFS is named
/// and turned off, the global attributes file is not read, and line endings
/// are never converted. (The files themselves are stored without any
/// attribute; this covers the commit's own reading of the index.)
const NO_ATTRIBUTES_CONFIG: [&str; 14] = [
    "-c",
    "filter.lfs.clean=",
    "-c",
    "filter.lfs.smudge=",
    "-c",
    "filter.lfs.process=",
    "-c",
    "filter.lfs.required=false",
    "-c",
    "core.attributesFile=/dev/null",
    "-c",
    "core.autocrlf=false",
    "-c",
    "core.safecrlf=false",
];

/// Stores `paths` (files in `worktree`) and commits them with `message`,
/// then returns the new commit's id, with `hooks` switched off by name.
///
/// The files are committed byte for byte as plain blobs, whatever the
/// repository's attributes say (in-tree `.gitattributes`, `info/attributes`,
/// global or system): each is stored with `git hash-object -w --no-filters`
/// and put in the index with `git update-index --add --cacheinfo 100644,…`,
/// so no filter (Git LFS, git-crypt, …), `ident`, `working-tree-encoding` or
/// line-ending conversion runs or changes it, and ignore rules do not apply.
/// Its working copy is then removed, so `git commit --no-verify` never reads
/// it again through a filter.
///
/// The author is the identity configured for the repository, never one git
/// guesses from the user and host names (`user.useConfigOnly`). The commit is
/// never signed: a signing program could wait for a passphrase no one is
/// there to type. The message goes on stdin, and `--cleanup=whitespace` keeps
/// a configured comment character from eating it.
pub async fn commit_paths(
    worktree: &Path,
    paths: &[&str],
    message: &str,
    hooks: &HooksOff,
) -> Result<String, CommitError> {
    if paths.is_empty() || paths.iter().any(|p| p.is_empty() || p.starts_with('-')) {
        return Err(CommitError::Io(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "a path to commit is empty or starts with -",
        )));
    }
    let command = |args: &[&str]| {
        let mut all: Vec<&str> = NO_ATTRIBUTES_CONFIG.to_vec();
        all.extend_from_slice(args);
        isolated_command_with(worktree, hooks, &all)
    };
    for path in paths {
        let hash = ["hash-object", "-w", "--no-filters", "--", path];
        let ran = run(command(&hash), local_timeout(), None, OUTPUT_MAX)
            .await
            .map_err(commit_io)?;
        ran.ok().map_err(commit_io)?;
        let entry = format!("100644,{},{path}", ran.stdout_text());
        let update = ["update-index", "--add", "--cacheinfo", &entry];
        run(command(&update), local_timeout(), None, OUTPUT_MAX)
            .await
            .and_then(|ran| ran.ok())
            .map_err(commit_io)?;
        tokio::fs::remove_file(worktree.join(path))
            .await
            .map_err(CommitError::Io)?;
    }

    let commit = [
        "-c",
        "user.useConfigOnly=true",
        "commit",
        "--quiet",
        "--no-verify",
        "--no-gpg-sign",
        "--cleanup=whitespace",
        "-F",
        "-",
    ];
    let ran = run(
        command(&commit),
        local_timeout(),
        Some(message.as_bytes()),
        OUTPUT_MAX,
    )
    .await
    .map_err(commit_io)?;
    if !ran.status.success() {
        return Err(
            if String::from_utf8_lossy(&ran.stderr).contains(IDENTITY_MISSING) {
                CommitError::IdentityMissing
            } else {
                CommitError::Failed {
                    status: ran.status.code(),
                }
            },
        );
    }
    let ran = isolated(worktree, &["rev-parse", "--verify", "HEAD^{commit}"])
        .await
        .map_err(commit_io)?;
    let id = ran.stdout_text();
    if !ran.status.success() || id.is_empty() {
        return Err(CommitError::Failed {
            status: ran.status.code(),
        });
    }
    Ok(id)
}

fn commit_io(e: GitError) -> CommitError {
    match e {
        GitError::Io(e) => CommitError::Io(e),
        GitError::Failed { status } => CommitError::Failed { status },
        _ => CommitError::Failed { status: None },
    }
}

/// A branch was refused: not a fast-forward, or declined by the remote.
const PUSH_REJECTED: [&str; 2] = ["[rejected]", "[remote rejected]"];
/// How git's own `[rejected]` line ends when `origin`'s branch holds commits
/// the pushed commit does not contain: they are in this repository, or not.
const PUSH_NOT_FAST_FORWARD: [&str; 2] = ["(non-fast-forward)", "(fetch first)"];
/// The start of a line `origin` printed (a hook's, say), never git's own.
const REMOTE_LINE: &str = "remote:";
/// No credential, or a wrong one, over HTTPS or SSH.
const PUSH_AUTH: [&str; 8] = [
    "Authentication failed",
    "could not read Username",
    "could not read Password",
    "terminal prompts disabled",
    "Invalid username or password",
    "Permission denied (publickey",
    "The requested URL returned error: 401",
    "The requested URL returned error: 403",
];
/// git takes a remote name it does not know for a path.
const PUSH_NO_REMOTE: &str = "'origin' does not appear to be a git repository";

/// `git push origin <commit>:refs/heads/<remote_branch>`, at most `timeout`
/// long: that commit, whatever any local branch points at now. Only for
/// `feedback::repo::push_commit`, which first checks what the push would
/// publish.
///
/// Never forced, and the repository's settings add nothing: no hook,
/// signature, tag or submodule. The hooks the configuration defines by name
/// are switched off by name too ([`HooksOff`]): a push updates the
/// repository's own remote-tracking branch, which a `reference-transaction`
/// hook sees, and git 2.54 knows no switch for a whole event. A credential that is not stored fails at once
/// (`GIT_TERMINAL_PROMPT=0` and no askpass program) instead of waiting for a
/// person. `origin` must have a URL to push to as git sees it (`git remote
/// get-url --push`: a `pushurl` alone will do), else `NoRemote`. `commit`
/// must be a full commit id (40 or 64 hex digits) and `remote_branch` a
/// valid branch name that starts with neither `-` nor `+`, else `Failed`
/// with no exit status before git runs.
pub(crate) async fn push_commit(
    repo_root: &Path,
    commit: &str,
    remote_branch: &str,
    timeout: Duration,
) -> Result<(), PushError> {
    if !is_commit_id(commit) {
        return Err(PushError::Failed { status: None });
    }
    require_push_name(repo_root, remote_branch).await?;
    push_refspec(
        repo_root,
        &format!("{commit}:refs/heads/{remote_branch}"),
        timeout,
    )
    .await
}

/// A full commit id: 40 (SHA-1) or 64 (SHA-256) hex digits.
pub fn is_commit_id(text: &str) -> bool {
    matches!(text.len(), 40 | 64) && text.bytes().all(|b| b.is_ascii_hexdigit())
}

/// `Failed` with no exit status unless `name` is a branch name git takes
/// that starts with neither `-` nor `+`.
async fn require_push_name(repo_root: &Path, name: &str) -> Result<(), PushError> {
    let valid = !name.starts_with(['-', '+'])
        && bounded(is_valid_branch_name(repo_root, name))
            .await
            .unwrap_or(false);
    if valid {
        Ok(())
    } else {
        Err(PushError::Failed { status: None })
    }
}

/// `git push origin <refspec>` once `origin` has a URL to push to.
async fn push_refspec(repo_root: &Path, refspec: &str, timeout: Duration) -> Result<(), PushError> {
    match isolated(repo_root, &["remote", "get-url", "--push", "origin"]).await {
        Ok(ran) if ran.status.success() => {}
        // "No such remote".
        Ok(ran) if ran.status.code() == Some(2) => return Err(PushError::NoRemote),
        Ok(ran) => {
            return Err(PushError::Failed {
                status: ran.status.code(),
            })
        }
        Err(GitError::TimedOut) => return Err(PushError::Timeout),
        Err(_) => return Err(PushError::Failed { status: None }),
    }
    let hooks = HooksOff::read(repo_root).await;
    match run(
        push_command(repo_root, &hooks, refspec),
        timeout,
        None,
        ERROR_OUTPUT_MAX,
    )
    .await
    {
        Ok(ran) if ran.status.success() => Ok(()),
        Ok(ran) => {
            let mut output = String::from_utf8_lossy(&ran.stdout).into_owned();
            output.push('\n');
            output.push_str(&String::from_utf8_lossy(&ran.stderr));
            Err(classify_push_failure(&output, ran.status.code()))
        }
        Err(GitError::TimedOut) => Err(PushError::Timeout),
        Err(_) => Err(PushError::Failed { status: None }),
    }
}

fn push_command(repo_root: &Path, hooks: &HooksOff, refspec: &str) -> Command {
    isolated_command_with(
        repo_root,
        hooks,
        &[
            "push",
            "--no-verify",
            "--no-signed",
            "--no-follow-tags",
            "--recurse-submodules=no",
            "--",
            "origin",
            refspec,
        ],
    )
}

/// `NotFastForward` when one of git's own lines (not one `origin` printed)
/// is a `[rejected]` ending in [`PUSH_NOT_FAST_FORWARD`]; else `Rejected`
/// for any refusal, then `Auth`, `NoRemote` or `Failed`.
fn classify_push_failure(output: &str, status: Option<i32>) -> PushError {
    let has = |markers: &[&str]| markers.iter().any(|m| output.contains(m));
    let not_fast_forward = output
        .lines()
        .filter(|line| !line.trim_start().starts_with(REMOTE_LINE))
        .any(|line| {
            let line = line.trim_end();
            line.contains("[rejected]") && PUSH_NOT_FAST_FORWARD.iter().any(|m| line.ends_with(m))
        });
    if not_fast_forward {
        PushError::NotFastForward
    } else if has(&PUSH_REJECTED) {
        PushError::Rejected
    } else if has(&PUSH_AUTH) {
        PushError::Auth
    } else if output.contains(PUSH_NO_REMOTE) {
        PushError::NoRemote
    } else {
        PushError::Failed { status }
    }
}

/// The type of the object `object` (`<rev>:<path>`) names, `None` when it
/// names nothing.
async fn object_type(repo_root: &Path, object: &str) -> Result<Option<String>, GitError> {
    let ran = isolated(repo_root, &["cat-file", "-t", object]).await?;
    Ok(ran.status.success().then(|| ran.stdout_text()))
}

/// The file `path` at `rev` as text (`git cat-file blob <rev>:<path>`): at
/// most `max_bytes` of it, cut at a character boundary. `rev` is a commit id
/// or a local branch (`refs/heads/<name>` or `<name>`, never a tag of that
/// name). `None` when `rev` names nothing or holds no file at `path`.
pub async fn show_file(
    repo_root: &Path,
    rev: &str,
    path: &str,
    max_bytes: usize,
) -> Result<Option<String>, GitError> {
    let object = format!("{}:{path}", branch_or_commit(rev)?);
    if object_type(repo_root, &object).await?.as_deref() != Some("blob") {
        return Ok(None);
    }
    let limit = u64::try_from(max_bytes)
        .unwrap_or(u64::MAX)
        .saturating_add(1);
    let ran = run(
        isolated_command(repo_root, &["cat-file", "blob", &object]),
        local_timeout(),
        None,
        limit,
    )
    .await?;
    ran.ok()?;
    let mut bytes = ran.stdout;
    if bytes.len() > max_bytes {
        bytes.truncate(max_bytes);
        // Drop a character the cut split.
        if let Err(e) = std::str::from_utf8(&bytes) {
            if e.error_len().is_none() {
                bytes.truncate(e.valid_up_to());
            }
        }
    }
    Ok(Some(String::from_utf8_lossy(&bytes).into_owned()))
}

/// The names of the files directly in `folder` at `rev` (as in
/// [`show_file`]), in git's order: no subfolder, no submodule. Empty when
/// `rev` names nothing or holds no folder at `folder`.
pub async fn list_folder(
    repo_root: &Path,
    rev: &str,
    folder: &str,
) -> Result<Vec<String>, GitError> {
    let object = format!("{}:{folder}", branch_or_commit(rev)?);
    if object_type(repo_root, &object).await?.as_deref() != Some("tree") {
        return Ok(Vec::new());
    }
    let ran = isolated(repo_root, &["ls-tree", "-z", &object]).await?;
    ran.ok()?;
    // Each entry: `<mode> SP <type> SP <id> TAB <name>`, ended by NUL.
    Ok(ran
        .stdout
        .split(|b| *b == 0)
        .filter_map(|entry| {
            let tab = entry.iter().position(|b| *b == b'\t')?;
            let kind = entry[..tab].split(|b| *b == b' ').nth(1)?;
            (kind == b"blob").then(|| String::from_utf8_lossy(&entry[tab + 1..]).into_owned())
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    /// Synchronous git helper for building fixtures, independent of user config.
    fn g(cwd: &Path, args: &[&str]) -> String {
        let out = std::process::Command::new("git")
            .args([
                "-c",
                "user.name=Test",
                "-c",
                "user.email=test@example.com",
                "-c",
                "commit.gpgsign=false",
            ])
            .args(args)
            .current_dir(cwd)
            .env("LC_ALL", "C")
            .env("LANGUAGE", "C")
            .env_remove("GIT_DIR")
            .env_remove("GIT_WORK_TREE")
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "git {args:?} failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    }

    fn init_repo(dir: &Path, branch: &str) {
        std::fs::create_dir_all(dir).unwrap();
        g(dir, &["init", "-b", branch]);
        g(dir, &["commit", "--allow-empty", "-m", "init"]);
    }

    #[tokio::test]
    async fn changes_since_lists_what_a_merge_commit_adds_of_its_own() {
        let tmp = TempDir::new().unwrap();
        let dir = tmp.path().join("r");
        init_repo(&dir, "main");
        let write = |path: &str| {
            let file = dir.join(path);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, path).unwrap();
            g(&dir, &["add", "-A"]);
        };
        write("f/a");
        g(&dir, &["commit", "-q", "-m", "base"]);
        let base = g(&dir, &["rev-parse", "HEAD"]);
        g(&dir, &["checkout", "-q", "-b", "side"]);
        write("f/s");
        g(&dir, &["commit", "-q", "-m", "side"]);
        g(&dir, &["checkout", "-q", "main"]);
        write("f/m");
        g(&dir, &["commit", "-q", "-m", "main"]);
        // The merge commit itself brings a file no parent has.
        g(&dir, &["merge", "-q", "--no-ff", "--no-commit", "side"]);
        write("evil");
        g(&dir, &["commit", "-q", "-m", "merge"]);
        let head = g(&dir, &["rev-parse", "HEAD"]);

        let Changes::Paths(paths) = changes_since(&dir, &base, &head, 10).await.unwrap() else {
            panic!("paths expected");
        };
        assert!(paths.iter().any(|p| p == "evil"), "{paths:?}");
        assert!(
            paths.iter().all(|p| p == "evil" || p.starts_with("f/")),
            "{paths:?}"
        );
    }

    #[tokio::test]
    async fn changes_since_lists_every_commits_paths_against_each_parent() {
        let tmp = TempDir::new().unwrap();
        let dir = tmp.path().join("r");
        init_repo(&dir, "main");
        let commit = |path: &str, rm: bool| {
            if rm {
                g(&dir, &["rm", "-q", path]);
            } else {
                let file = dir.join(path);
                std::fs::create_dir_all(file.parent().unwrap()).unwrap();
                std::fs::write(file, path).unwrap();
                g(&dir, &["add", "-A"]);
            }
            g(&dir, &["commit", "-q", "-m", path]);
            g(&dir, &["rev-parse", "HEAD"])
        };
        let base = commit("f/a", false);
        // Changed and changed back: still there.
        commit("b", false);
        commit("b", true);
        g(&dir, &["checkout", "-q", "-b", "side", &base]);
        commit("s", false);
        g(&dir, &["checkout", "-q", "main"]);
        g(&dir, &["merge", "-q", "--no-edit", "side"]);
        let head = g(&dir, &["rev-parse", "HEAD"]);

        let Changes::Paths(mut paths) = changes_since(&dir, &base, &head, 10).await.unwrap() else {
            panic!("paths expected");
        };
        paths.sort();
        paths.dedup();
        assert_eq!(paths, ["b", "s"], "the base's own change is not listed");
        assert_eq!(
            changes_since(&dir, &head, &head, 10).await.unwrap(),
            Changes::Paths(Vec::new())
        );
        assert_eq!(
            changes_since(&dir, &base, &head, 3).await.unwrap(),
            Changes::TooMany
        );
        // A head without the base in its history.
        g(&dir, &["checkout", "-q", "--orphan", "other"]);
        g(&dir, &["commit", "-q", "--allow-empty", "-m", "other"]);
        let other = g(&dir, &["rev-parse", "HEAD"]);
        assert_eq!(
            changes_since(&dir, &base, &other, 10).await.unwrap(),
            Changes::NotOnBase
        );
        assert!(matches!(
            changes_since(&dir, "main", &head, 10).await,
            Err(GitError::UnsafeArgument)
        ));
    }

    fn canon(p: &Path) -> PathBuf {
        std::fs::canonicalize(p).unwrap()
    }

    #[test]
    fn git_command_pins_locale_and_clears_git_env() {
        let cmd = git_command(Path::new("."), &["status"]);
        let envs: std::collections::HashMap<_, _> = cmd.as_std().get_envs().collect();
        let val = |k: &str| envs.get(std::ffi::OsStr::new(k)).copied();
        assert_eq!(val("LC_ALL"), Some(Some(std::ffi::OsStr::new("C"))));
        assert_eq!(val("LANGUAGE"), Some(Some(std::ffi::OsStr::new("C"))));
        assert_eq!(val("GIT_DIR"), Some(None));
        assert_eq!(val("GIT_WORK_TREE"), Some(None));
    }

    #[test]
    fn git_command_does_not_inherit_plugin_secrets() {
        // Set once and never removed: a name no other test uses.
        std::env::set_var("SMITHAGENTS_SECRET_GIT_TEST__TOKEN", "not-for-git");
        let cmd = git_command(Path::new("."), &["status"]);
        let envs: std::collections::HashMap<_, _> = cmd.as_std().get_envs().collect();
        let name = std::ffi::OsStr::new("SMITHAGENTS_SECRET_GIT_TEST__TOKEN");
        assert_eq!(envs.get(name).copied(), Some(None));
    }

    fn args_of(cmd: &Command) -> Vec<String> {
        cmd.as_std()
            .get_args()
            .map(|a| a.to_string_lossy().into_owned())
            .collect()
    }

    #[test]
    fn isolated_commands_run_no_hook_monitor_signer_editor_or_askpass() {
        let cmd = isolated_command(Path::new("."), &["commit"]);
        let args = args_of(&cmd);
        for setting in [
            "core.hooksPath=/dev/null",
            "core.fsmonitor=false",
            "commit.gpgSign=false",
            "gc.auto=0",
            "maintenance.auto=false",
            "core.sparseCheckout=false",
            "index.sparse=false",
        ] {
            let at = args.iter().position(|a| a == setting).expect(setting);
            assert_eq!(args[at - 1], "-c");
        }
        // No hook defined in configuration either, for any event.
        for event in HOOK_EVENTS {
            let setting = format!("hook.{event}.enabled=false");
            let at = args.iter().position(|a| *a == setting).expect(&setting);
            assert_eq!(args[at - 1], "-c");
        }
        assert_eq!(args.last().map(String::as_str), Some("commit"));
        let envs: std::collections::HashMap<_, _> = cmd.as_std().get_envs().collect();
        let val = |k: &str| envs.get(std::ffi::OsStr::new(k)).copied();
        let set = |v: &'static str| Some(Some(std::ffi::OsStr::new(v)));
        assert_eq!(val("GIT_EDITOR"), set(":"));
        assert_eq!(val("GIT_ASKPASS"), set(""));
        assert_eq!(val("GCM_INTERACTIVE"), set("never"));
        assert_eq!(val("GIT_TERMINAL_PROMPT"), set("0"));
        assert_eq!(val("GIT_LITERAL_PATHSPECS"), set("1"));
        assert_eq!(val("GIT_NO_REPLACE_OBJECTS"), set("1"));
        assert_eq!(val("LC_ALL"), set("C"));
        for name in [
            "SSH_ASKPASS",
            "GIT_DIR",
            "GIT_WORK_TREE",
            "GIT_INDEX_FILE",
            "GIT_COMMON_DIR",
            "GIT_OBJECT_DIRECTORY",
            "GIT_ALTERNATE_OBJECT_DIRECTORIES",
            "GIT_NAMESPACE",
            "GIT_CEILING_DIRECTORIES",
            "GIT_AUTHOR_NAME",
            "GIT_AUTHOR_EMAIL",
            "GIT_AUTHOR_DATE",
            "GIT_COMMITTER_NAME",
            "GIT_COMMITTER_EMAIL",
            "GIT_COMMITTER_DATE",
        ] {
            assert_eq!(val(name), Some(None), "{name} is removed");
        }
    }

    #[test]
    fn isolated_commands_inherit_no_configuration_from_the_environment() {
        // Set once and never removed: names no other test uses, and without
        // `GIT_CONFIG_COUNT` git ignores them.
        std::env::set_var("GIT_CONFIG_KEY_93", "user.name");
        std::env::set_var("GIT_CONFIG_VALUE_93", "Injected");
        let cmd = isolated_command(Path::new("."), &["commit"]);
        let envs: std::collections::HashMap<_, _> = cmd.as_std().get_envs().collect();
        for name in [
            "GIT_CONFIG_PARAMETERS",
            "GIT_CONFIG_COUNT",
            "GIT_CONFIG_KEY_93",
            "GIT_CONFIG_VALUE_93",
            "GIT_CONFIG_GLOBAL",
            "GIT_CONFIG_SYSTEM",
            "GIT_CONFIG_NOSYSTEM",
        ] {
            assert_eq!(
                envs.get(std::ffi::OsStr::new(name)).copied(),
                Some(None),
                "{name} is removed"
            );
        }
    }

    #[test]
    fn credentials_are_removed_from_a_url() {
        for (url, expected) in [
            (
                "https://user:LEAK@github.com/o/r.git",
                "https://github.com/o/r.git",
            ),
            (
                "https://LEAK@github.com/o/r.git",
                "https://github.com/o/r.git",
            ),
            ("ssh://git@github.com/o/r.git", "ssh://github.com/o/r.git"),
            ("https://github.com/o/r.git", "https://github.com/o/r.git"),
            ("https://u:p@host", "https://host"),
            ("git@github.com:o/r.git", "github.com:o/r.git"),
            ("github.com:o/r.git", "github.com:o/r.git"),
            ("/srv/repos/a@b/r.git", "/srv/repos/a@b/r.git"),
            ("./a@b:c", "./a@b:c"),
        ] {
            assert_eq!(without_userinfo(url), expected, "{url}");
        }
    }

    #[test]
    fn a_rev_is_a_commit_id_or_a_local_branch() {
        let id = "0123456789abcdef0123456789abcdef01234567";
        assert_eq!(branch_or_commit(id).unwrap(), id);
        assert_eq!(branch_or_commit("main").unwrap(), "refs/heads/main");
        assert_eq!(
            branch_or_commit("feedback/x").unwrap(),
            "refs/heads/feedback/x"
        );
        assert_eq!(branch_or_commit("refs/heads/x").unwrap(), "refs/heads/x");
        assert_eq!(
            branch_or_commit("refs/tags/v1").unwrap(),
            "refs/heads/refs/tags/v1"
        );
        assert!(matches!(
            branch_or_commit("-x"),
            Err(GitError::UnsafeArgument)
        ));
    }

    #[tokio::test]
    async fn files_are_committed_byte_for_byte_whatever_the_attributes() {
        let tmp = TempDir::new().unwrap();
        let repo = tmp.path().join("repo");
        init_repo(&repo, "main");
        let ran = tmp.path().join("filter-ran");
        let filter = tmp.path().join("filter");
        std::fs::write(
            &filter,
            format!("#!/bin/sh\ntouch '{}'\nexit 1\n", ran.display()),
        )
        .unwrap();
        std::fs::set_permissions(&filter, std::os::unix::fs::PermissionsExt::from_mode(0o755))
            .unwrap();
        std::fs::write(
            repo.join(".gitattributes"),
            "*.png filter=lfs\n*.md filter=custom ident working-tree-encoding=UTF-16\n",
        )
        .unwrap();
        g(&repo, &["add", ".gitattributes"]);
        g(&repo, &["commit", "-q", "-m", "attributes"]);
        std::fs::write(repo.join(".git/info/attributes"), "* filter=info ident\n").unwrap();
        for driver in ["lfs", "custom", "info"] {
            for key in ["clean", "smudge", "process"] {
                g(
                    &repo,
                    &[
                        "config",
                        &format!("filter.{driver}.{key}"),
                        filter.to_str().unwrap(),
                    ],
                );
            }
            g(
                &repo,
                &["config", &format!("filter.{driver}.required"), "true"],
            );
        }
        g(&repo, &["config", "user.name", "Test User"]);
        g(&repo, &["config", "user.email", "test@example.invalid"]);
        let dir = tmp.path().join("wt");
        let tip = g(&repo, &["rev-parse", "main"]);
        add_detached_worktree(&repo, &dir, &tip, "a test", &HooksOff::default())
            .await
            .unwrap();
        std::fs::create_dir_all(dir.join("d")).unwrap();
        let text = "a $Id: 0 $\r\nb\n";
        std::fs::write(dir.join("d/i.md"), text).unwrap();
        std::fs::write(dir.join("d/s.png"), b"\x89PNG\r\n").unwrap();
        let commit = commit_paths(&dir, &["d/i.md", "d/s.png"], "m", &HooksOff::default())
            .await
            .unwrap();
        assert_eq!(
            g(&repo, &["cat-file", "-p", &format!("{commit}:d/i.md")]),
            text.trim()
        );
        let out = std::process::Command::new("git")
            .args(["cat-file", "blob", &format!("{commit}:d/s.png")])
            .current_dir(&repo)
            .output()
            .unwrap();
        assert_eq!(out.stdout, b"\x89PNG\r\n");
        assert_eq!(
            g(&repo, &["show", "--name-only", "--format=", &commit]),
            "d/i.md\nd/s.png"
        );
        assert!(!ran.exists(), "a filter of the repository ran");
    }

    /// A repository on `main` whose `origin` is a new bare repository; both.
    fn repo_with_bare_origin(tmp: &Path) -> (PathBuf, PathBuf) {
        let repo = tmp.join("repo");
        init_repo(&repo, "main");
        let bare = tmp.join("origin.git");
        g(
            tmp,
            &["init", "-q", "--bare", "-b", "main", bare.to_str().unwrap()],
        );
        g(&repo, &["remote", "add", "origin", bare.to_str().unwrap()]);
        (repo, bare)
    }

    #[tokio::test]
    async fn a_push_refuses_option_like_names_before_git_runs() {
        let tmp = TempDir::new().unwrap();
        let (repo, bare) = repo_with_bare_origin(tmp.path());
        let tip = g(&repo, &["rev-parse", "main"]);
        for (commit, remote) in [
            (tip.as_str(), "--force"),
            (tip.as_str(), "+main"),
            (tip.as_str(), "-f"),
            ("-f", "main"),
            ("main", "main"),
        ] {
            let err = push_commit(&repo, commit, remote, Duration::from_secs(30))
                .await
                .unwrap_err();
            assert_eq!(err, PushError::Failed { status: None }, "{commit} {remote}");
        }
        assert_eq!(g(&bare, &["for-each-ref"]), "", "nothing was pushed");
    }

    #[tokio::test]
    async fn a_push_that_does_not_finish_is_stopped() {
        let tmp = TempDir::new().unwrap();
        let (repo, bare) = repo_with_bare_origin(tmp.path());
        // The remote accepts the branch once its hook has slept for 2 seconds.
        let hook = bare.join("hooks/pre-receive");
        std::fs::write(&hook, "#!/bin/sh\nsleep 2\n").unwrap();
        std::fs::set_permissions(&hook, std::os::unix::fs::PermissionsExt::from_mode(0o755))
            .unwrap();
        let tip = g(&repo, &["rev-parse", "main"]);
        let started = std::time::Instant::now();
        let err = push_commit(&repo, &tip, "feedback/x", Duration::from_secs(1))
            .await
            .unwrap_err();
        assert_eq!(err, PushError::Timeout);
        assert!(
            started.elapsed() < Duration::from_secs(8),
            "{:?}",
            started.elapsed()
        );
        // The whole push was killed, the remote side included: the branch
        // never arrives, even after the hook would have finished.
        tokio::time::sleep(Duration::from_secs(3)).await;
        assert_eq!(g(&bare, &["for-each-ref"]), "");
    }

    #[tokio::test]
    async fn an_lfs_pointer_in_any_commit_on_top_of_the_base_is_found() {
        const FOLDER: &str = "docs/issues/x";
        let pointer = b"version https://git-lfs.github.com/spec/v1\noid sha256:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef\nsize 12345\n";
        let tmp = TempDir::new().unwrap();
        let dir = tmp.path().join("r");
        init_repo(&dir, "main");
        // Writes each file and commits; the commit.
        let commit = |files: &[(&str, &[u8])], message: &str| {
            for (path, bytes) in files {
                let file = dir.join(path);
                std::fs::create_dir_all(file.parent().unwrap()).unwrap();
                std::fs::write(file, bytes).unwrap();
            }
            g(&dir, &["add", "-A"]);
            g(&dir, &["commit", "-q", "--allow-empty", "-m", message]);
            g(&dir, &["rev-parse", "HEAD"])
        };
        let base = commit(&[("docs/issues/x/issue.md", b"# x\n")], "base");
        let check = |head: String, max_commits: usize| {
            let (dir, base) = (dir.clone(), base.clone());
            async move { lfs_pointer_since(&dir, &base, &head, FOLDER, max_commits).await }
        };
        let branch = |name: &str| g(&dir, &["checkout", "-q", "-b", name, &base]);

        // A pointer added in one commit and replaced by the real file in
        // the next is still published with the branch's history.
        branch("history");
        commit(
            &[("docs/issues/x/demo.mp4", pointer)],
            "the demo, through LFS",
        );
        let replaced = commit(
            &[("docs/issues/x/demo.mp4", b"\0\0\0\x18ftypmp42")],
            "the demo",
        );
        assert_eq!(check(replaced, 10).await.unwrap(), LfsCheck::Pointer);

        // A pointer in the tip, in a subfolder, whatever the file is called.
        branch("tip");
        commit(&[("docs/issues/x/notes.md", b"notes\n")], "notes");
        let tip = commit(&[("docs/issues/x/sub/clip", pointer)], "a clip");
        assert_eq!(check(tip, 10).await.unwrap(), LfsCheck::Pointer);

        // No pointer in any commit under the folder: a large file that
        // starts like one (no pointer is over 1024 bytes), a small file that
        // only mentions the line later, a pointer outside the folder.
        branch("clean");
        let mut large = pointer.to_vec();
        large.resize(4096, b'v');
        commit(&[("docs/issues/x/big.bin", large.as_slice())], "large");
        commit(
            &[(
                "docs/issues/x/explainer.md",
                b"How LFS files look:\n\nversion https://git-lfs.github.com/spec/v1\n",
            )],
            "explainer",
        );
        commit(&[("elsewhere/demo.mp4", pointer)], "elsewhere");
        let clean = commit(&[("docs/issues/x/explainer.md", b"# Explainer\n")], "again");
        assert_eq!(check(clean.clone(), 10).await.unwrap(), LfsCheck::Clean);
        // Nothing on top of the base.
        assert_eq!(check(base.clone(), 10).await.unwrap(), LfsCheck::Clean);

        // Bounded as `changes_since` is.
        assert_eq!(check(clean, 3).await.unwrap(), LfsCheck::TooMany);
        g(&dir, &["checkout", "-q", "--orphan", "other"]);
        let other = commit(&[], "other");
        assert_eq!(check(other, 10).await.unwrap(), LfsCheck::NotOnBase);
        assert!(matches!(
            lfs_pointer_since(&dir, &base, "main", FOLDER, 10).await,
            Err(GitError::UnsafeArgument)
        ));
    }

    #[test]
    fn a_push_is_never_forced_and_never_prompts() {
        let cmd = push_command(
            Path::new("."),
            &HooksOff::default(),
            "refs/heads/a:refs/heads/b",
        );
        let args = args_of(&cmd);
        let push = args.iter().position(|a| a == "push").unwrap();
        assert_eq!(
            args[push..],
            [
                "push",
                "--no-verify",
                "--no-signed",
                "--no-follow-tags",
                "--recurse-submodules=no",
                "--",
                "origin",
                "refs/heads/a:refs/heads/b",
            ]
        );
        assert!(args.contains(&"core.hooksPath=/dev/null".to_string()));
        assert!(!args
            .iter()
            .any(|a| a.contains("force") || a.starts_with('+')));
        let envs: std::collections::HashMap<_, _> = cmd.as_std().get_envs().collect();
        assert_eq!(
            envs.get(std::ffi::OsStr::new("GIT_TERMINAL_PROMPT"))
                .copied(),
            Some(Some(std::ffi::OsStr::new("0")))
        );
    }

    /// Writes an executable `pre-receive` hook into `bare` with this body.
    fn pre_receive(bare: &Path, script: &str) {
        let hook = bare.join("hooks/pre-receive");
        std::fs::write(&hook, format!("#!/bin/sh\n{script}")).unwrap();
        std::fs::set_permissions(&hook, std::os::unix::fs::PermissionsExt::from_mode(0o755))
            .unwrap();
    }

    #[tokio::test]
    async fn a_branch_origin_has_with_other_commits_is_not_a_fast_forward() {
        let tmp = TempDir::new().unwrap();
        let (repo, bare) = repo_with_bare_origin(tmp.path());
        let push = |commit: String, branch: &'static str| {
            let repo = repo.clone();
            async move { push_commit(&repo, &commit, branch, Duration::from_secs(30)).await }
        };
        let first = g(&repo, &["rev-parse", "main"]);
        push(first.clone(), "idea/x").await.unwrap();

        // The earlier commit is here: git says "non-fast-forward".
        g(
            &repo,
            &["commit", "-q", "--amend", "--allow-empty", "-m", "amended"],
        );
        let amended = g(&repo, &["rev-parse", "main"]);
        assert_eq!(
            push(amended.clone(), "idea/x").await,
            Err(PushError::NotFastForward)
        );
        assert_eq!(g(&bare, &["rev-parse", "refs/heads/idea/x"]), first);

        // It is not (another clone pushed it): git says "fetch first".
        let other = tmp.path().join("other");
        init_repo(&other, "main");
        g(&other, &["commit", "-q", "--allow-empty", "-m", "theirs"]);
        let theirs = g(&other, &["rev-parse", "main"]);
        g(
            &other,
            &[
                "push",
                "-q",
                bare.to_str().unwrap(),
                "main:refs/heads/idea/y",
            ],
        );
        assert!(
            std::process::Command::new("git")
                .args(["cat-file", "-e", &format!("{theirs}^{{commit}}")])
                .current_dir(&repo)
                .output()
                .is_ok_and(|out| !out.status.success()),
            "not in this repository"
        );
        assert_eq!(
            push(amended.clone(), "idea/y").await,
            Err(PushError::NotFastForward)
        );
        assert_eq!(g(&bare, &["rev-parse", "refs/heads/idea/y"]), theirs);

        // A hook that declines a fast-forward (and prints what looks like
        // git's own line) is a rejection like any other.
        push(amended.clone(), "idea/z").await.unwrap();
        pre_receive(
            &bare,
            "echo ' ! [rejected] main -> x (non-fast-forward)' >&2\nexit 1\n",
        );
        g(&repo, &["commit", "-q", "--allow-empty", "-m", "on top"]);
        let on_top = g(&repo, &["rev-parse", "main"]);
        assert_eq!(push(on_top, "idea/z").await, Err(PushError::Rejected));
        assert_eq!(g(&bare, &["rev-parse", "refs/heads/idea/z"]), amended);
    }

    #[test]
    fn push_failures_are_classified_from_gits_messages() {
        let cases = [
            (
                " ! [rejected]        main -> x (non-fast-forward)",
                PushError::NotFastForward,
            ),
            (
                "To ../bare.git\n ! [rejected]        0123abc -> x (fetch first)\nerror: failed to push some refs",
                PushError::NotFastForward,
            ),
            (" ! [rejected]        v1 -> v1 (already exists)", PushError::Rejected),
            (
                " ! [remote rejected] main -> x (pre-receive hook declined)",
                PushError::Rejected,
            ),
            (
                "remote:  ! [rejected] main -> x (non-fast-forward)        \n ! [remote rejected] main -> x (pre-receive hook declined)",
                PushError::Rejected,
            ),
            (
                "fatal: could not read Username for 'https://github.com': terminal prompts disabled",
                PushError::Auth,
            ),
            ("remote: Invalid username or password.", PushError::Auth),
            ("fatal: Authentication failed for 'https://github.com/o/r.git/'", PushError::Auth),
            ("git@github.com: Permission denied (publickey).", PushError::Auth),
            (
                "fatal: unable to access 'https://x/': The requested URL returned error: 403",
                PushError::Auth,
            ),
            (
                "fatal: 'origin' does not appear to be a git repository",
                PushError::NoRemote,
            ),
            (
                "fatal: '/x/LEAK' does not appear to be a git repository",
                PushError::Failed { status: Some(128) },
            ),
        ];
        for (output, expected) in cases {
            assert_eq!(
                classify_push_failure(output, Some(128)),
                expected,
                "{output}"
            );
        }
    }

    #[test]
    fn git_errors_of_the_feedback_tool_hold_no_output() {
        assert_eq!(
            GitError::Failed { status: Some(128) }.to_string(),
            "git failed (exit status 128)"
        );
        assert_eq!(
            CommitError::Failed { status: None }.to_string(),
            "git could not commit (no exit status)"
        );
    }

    #[tokio::test]
    async fn validate_repo_returns_root_and_default_branch() {
        let tmp = TempDir::new().unwrap();
        init_repo(tmp.path(), "main");
        let sub = tmp.path().join("sub");
        std::fs::create_dir(&sub).unwrap();
        let info = validate_repo(&sub).await.unwrap();
        assert_eq!(canon(&info.root), canon(tmp.path()));
        assert_eq!(info.default_branch, "main");
    }

    #[tokio::test]
    async fn validate_repo_uses_origin_head_when_present() {
        let tmp = TempDir::new().unwrap();
        let upstream = tmp.path().join("up");
        init_repo(&upstream, "trunk");
        let clone = tmp.path().join("clone");
        g(
            tmp.path(),
            &["clone", upstream.to_str().unwrap(), clone.to_str().unwrap()],
        );
        g(&clone, &["checkout", "-b", "feature"]);
        let info = validate_repo(&clone).await.unwrap();
        assert_eq!(info.default_branch, "trunk");
    }

    #[tokio::test]
    async fn validate_repo_handles_spaces_and_unicode_paths() {
        let tmp = TempDir::new().unwrap();
        let repo = tmp.path().join("répo é 1");
        init_repo(&repo, "main");
        let info = validate_repo(&repo).await.unwrap();
        assert_eq!(canon(&info.root), canon(&repo));
        assert_eq!(info.default_branch, "main");
    }

    #[tokio::test]
    async fn validate_repo_rejects_non_git_dir() {
        let tmp = TempDir::new().unwrap();
        let err = validate_repo(tmp.path()).await.unwrap_err();
        assert!(matches!(err, GitError::NotAGitRepo), "{err:?}");
    }

    #[tokio::test]
    async fn validate_repo_rejects_a_path_that_is_not_a_directory() {
        let tmp = TempDir::new().unwrap();
        let missing = tmp.path().join("nope");
        let err = validate_repo(&missing).await.unwrap_err();
        assert!(
            matches!(&err, GitError::PathNotFound(p) if *p == missing),
            "{err:?}"
        );
        let file = tmp.path().join("file.txt");
        std::fs::write(&file, "x").unwrap();
        let err = validate_repo(&file).await.unwrap_err();
        assert!(
            matches!(&err, GitError::PathNotFound(p) if *p == file),
            "{err:?}"
        );
    }

    #[tokio::test]
    async fn a_new_repository_is_not_made_at_a_path_with_dot_dot() {
        // `missing/..` names `tmp` to git once `missing` is made, so the
        // checks and git would see different folders: nothing runs.
        let tmp = TempDir::new().unwrap();
        let full = tmp.path().join("full");
        std::fs::create_dir(&full).unwrap();
        std::fs::write(full.join("notes.txt"), "keep me").unwrap();
        let missing = tmp.path().join("missing");
        let err = super::init_repo(&missing.join("..").join("full"))
            .await
            .unwrap_err();
        assert!(
            matches!(&err, GitError::Io(e) if e.kind() == std::io::ErrorKind::InvalidInput),
            "{err:?}"
        );
        assert!(!missing.exists());
        assert!(!full.join(".git").exists());
    }

    #[tokio::test]
    async fn validate_repo_rejects_bare_repo() {
        let tmp = TempDir::new().unwrap();
        g(tmp.path(), &["init", "--bare", "-b", "main"]);
        let err = validate_repo(tmp.path()).await.unwrap_err();
        assert!(matches!(err, GitError::BareRepo), "{err:?}");
    }

    #[tokio::test]
    async fn validate_repo_detached_head_without_main_errors() {
        let tmp = TempDir::new().unwrap();
        init_repo(tmp.path(), "trunk");
        g(tmp.path(), &["checkout", "--detach"]);
        let err = validate_repo(tmp.path()).await.unwrap_err();
        assert!(matches!(err, GitError::NoDefaultBranch), "{err:?}");
    }

    #[tokio::test]
    async fn validate_repo_detached_head_with_local_main_returns_main() {
        let tmp = TempDir::new().unwrap();
        init_repo(tmp.path(), "main");
        g(tmp.path(), &["checkout", "--detach"]);
        let info = validate_repo(tmp.path()).await.unwrap();
        assert_eq!(info.default_branch, "main");
    }

    #[tokio::test]
    async fn create_worktree_checks_out_new_branch_from_base() {
        let tmp = TempDir::new().unwrap();
        let repo = tmp.path().join("repo");
        init_repo(&repo, "main");
        let wts = tmp.path().join("wts").join("nested");
        let dir = create_worktree(&repo, &wts, "agent/x", "main")
            .await
            .unwrap();
        assert_eq!(dir, wts.join("agent-x"));
        assert!(dir.is_dir());
        assert_eq!(g(&dir, &["rev-parse", "--abbrev-ref", "HEAD"]), "agent/x");
        // The main checkout is untouched.
        assert_eq!(g(&repo, &["rev-parse", "--abbrev-ref", "HEAD"]), "main");
    }

    #[tokio::test]
    async fn create_worktree_existing_branch_errors() {
        let tmp = TempDir::new().unwrap();
        let repo = tmp.path().join("repo");
        init_repo(&repo, "main");
        let wts = tmp.path().join("wts");
        create_worktree(&repo, &wts, "agent/x", "main")
            .await
            .unwrap();
        let err = create_worktree(&repo, &wts, "agent/x", "main")
            .await
            .unwrap_err();
        assert!(
            matches!(&err, GitError::BranchExists(b) if b == "agent/x"),
            "{err:?}"
        );
    }

    #[tokio::test]
    async fn remove_worktree_deletes_directory() {
        let tmp = TempDir::new().unwrap();
        let repo = tmp.path().join("repo");
        init_repo(&repo, "main");
        let dir = create_worktree(&repo, &tmp.path().join("wts"), "agent/y", "main")
            .await
            .unwrap();
        std::fs::write(dir.join("dirty.txt"), "uncommitted").unwrap();
        remove_worktree(&repo, &dir).await.unwrap();
        assert!(!dir.exists());
    }

    #[tokio::test]
    async fn create_worktree_refuses_a_taken_folder_before_git_makes_a_branch() {
        let tmp = TempDir::new().unwrap();
        let repo = tmp.path().join("repo");
        init_repo(&repo, "main");
        let wts = tmp.path().join("wts");
        let taken = wts.join("intent-x");
        std::fs::create_dir_all(&taken).unwrap();
        std::fs::write(taken.join("theirs.txt"), "in the way").unwrap();

        let err = create_worktree(&repo, &wts, "intent/x", "main")
            .await
            .unwrap_err();

        assert!(
            matches!(&err, GitError::WorktreeExists(dir) if dir == &taken),
            "{err:?}"
        );
        // git never ran: it would have made the branch before failing.
        assert_eq!(g(&repo, &["branch", "--list", "intent/x"]), "");
        assert_eq!(
            std::fs::read_to_string(taken.join("theirs.txt")).unwrap(),
            "in the way"
        );
    }

    #[tokio::test]
    async fn create_worktree_uses_a_folder_that_is_empty() {
        let tmp = TempDir::new().unwrap();
        let repo = tmp.path().join("repo");
        init_repo(&repo, "main");
        let wts = tmp.path().join("wts");
        std::fs::create_dir_all(wts.join("agent-x")).unwrap();

        let dir = create_worktree(&repo, &wts, "agent/x", "main")
            .await
            .unwrap();

        assert_eq!(g(&dir, &["rev-parse", "--abbrev-ref", "HEAD"]), "agent/x");
    }

    #[test]
    fn worktree_add_failures_are_classified_from_gits_messages() {
        let dir = Path::new("/home/worktrees/app/intent-x");
        let classify = |stderr: &str| worktree_add_failure(stderr.to_owned(), "intent/x", dir);
        // git names the branch it is about to make before it finds the
        // folder taken: that alone must not read as a taken branch.
        let folder_taken = "Preparing worktree (new branch 'intent/x')\n\
                            fatal: '/home/worktrees/app/intent-x' already exists";
        assert!(
            matches!(classify(folder_taken), GitError::WorktreeExists(d) if d == dir),
            "{:?}",
            classify(folder_taken)
        );
        let branch_taken = "Preparing worktree (new branch 'intent/x')\n\
                            fatal: a branch named 'intent/x' already exists";
        assert!(
            matches!(classify(branch_taken), GitError::BranchExists(b) if b == "intent/x"),
            "{:?}",
            classify(branch_taken)
        );
        // Older gits start the sentence with a capital.
        assert!(matches!(
            classify("fatal: A branch named 'intent/x' already exists."),
            GitError::BranchExists(_)
        ));
        // A folder that is gone but still registered as a worktree is taken too.
        let registered = "Preparing worktree (new branch 'intent/x')\n\
                          fatal: '/home/worktrees/app/intent-x' is a missing but already \
                          registered worktree;\nuse 'add -f' to override, or 'prune' or 'remove' to clear";
        assert!(
            matches!(classify(registered), GitError::WorktreeExists(d) if d == dir),
            "{:?}",
            classify(registered)
        );
        assert!(matches!(
            classify("fatal: not a git repository (or any of the parent directories): .git"),
            GitError::NotAGitRepo
        ));
        assert!(matches!(
            classify("fatal: invalid reference: nope"),
            GitError::Command { stderr } if stderr == "fatal: invalid reference: nope"
        ));
    }

    /// The pid a hook wrote to `file`, once it is there.
    async fn pid_in(file: &Path) -> String {
        for _ in 0..100 {
            if let Ok(pid) = std::fs::read_to_string(file) {
                if !pid.trim().is_empty() {
                    return pid.trim().to_owned();
                }
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("{} was never written", file.display());
    }

    /// Makes `script` the repository's hook `name`, in a hooks folder of the
    /// test's own (whatever the user's git is configured to use).
    fn hook(tmp: &Path, repo: &Path, name: &str, script: &str) {
        let hooks = tmp.join("hooks");
        std::fs::create_dir_all(&hooks).unwrap();
        let file = hooks.join(name);
        std::fs::write(&file, format!("#!/bin/sh\n{script}\n")).unwrap();
        std::fs::set_permissions(&file, std::os::unix::fs::PermissionsExt::from_mode(0o755))
            .unwrap();
        g(repo, &["config", "core.hooksPath", hooks.to_str().unwrap()]);
    }

    #[tokio::test]
    async fn discarding_an_unfinished_worktree_leaves_other_registrations_alone() {
        let tmp = TempDir::new().unwrap();
        let repo = tmp.path().join("repo");
        init_repo(&repo, "main");
        // A worktree of the user's whose folder is missing (moved, or on a
        // volume that is not mounted): git would prune it, with what was
        // staged there.
        let theirs = tmp.path().join("elsewhere").join("theirs");
        g(
            &repo,
            &[
                "worktree",
                "add",
                "-q",
                "-b",
                "theirs",
                theirs.to_str().unwrap(),
            ],
        );
        std::fs::remove_dir_all(&theirs).unwrap();
        // What a checkout that was stopped before git knew the folder left.
        let wts = tmp.path().join("wts");
        let ours = wts.join("agent-x");
        std::fs::create_dir_all(&ours).unwrap();
        std::fs::write(ours.join("half.txt"), "half a checkout").unwrap();

        discard_unfinished_worktree(&repo, &ours, "agent/x", "main").await;

        assert!(!ours.exists());
        let listed = g(&repo, &["worktree", "list", "--porcelain"]);
        assert!(listed.contains("branch refs/heads/theirs"), "{listed}");
    }

    #[tokio::test]
    async fn a_process_a_hook_left_holding_the_pipes_does_not_hold_up_the_checkout() {
        let tmp = TempDir::new().unwrap();
        let repo = tmp.path().join("repo");
        init_repo(&repo, "main");
        // The hook returns at once, but what it started keeps git's stderr.
        let pid_file = tmp.path().join("left.pid");
        hook(
            tmp.path(),
            &repo,
            "post-checkout",
            &format!("sleep 30 &\necho $! > '{}'", pid_file.display()),
        );
        let wts = tmp.path().join("wts");

        let started = std::time::Instant::now();
        let made = TIMEOUT_OVERRIDE
            .scope(
                Duration::from_secs(12),
                create_worktree(&repo, &wts, "agent/x", "main"),
            )
            .await;
        let took = started.elapsed();
        let left = pid_in(&pid_file).await;
        // What git left running is left alone; the test stops it itself.
        let was_alive = alive(&left);
        let _ = std::process::Command::new("kill").arg(&left).status();

        let dir = made.expect("git itself had finished");
        assert!(took < Duration::from_secs(8), "{took:?}");
        assert_eq!(g(&dir, &["rev-parse", "--abbrev-ref", "HEAD"]), "agent/x");
        assert!(was_alive, "the process git left was stopped");
    }

    #[tokio::test]
    async fn a_git_that_is_stopped_gets_to_remove_its_lock_files() {
        let tmp = TempDir::new().unwrap();
        let repo = tmp.path().join("repo");
        init_repo(&repo, "main");
        // git holds `refs/heads/agent/x.lock` while this hook runs.
        hook(
            tmp.path(),
            &repo,
            "reference-transaction",
            "if [ \"$1\" = prepared ]; then sleep 30; fi",
        );
        let wts = tmp.path().join("wts");

        let err = TIMEOUT_OVERRIDE
            .scope(
                Duration::from_secs(3),
                create_worktree(&repo, &wts, "agent/x", "main"),
            )
            .await
            .unwrap_err();

        assert!(matches!(err, GitError::TimedOut), "{err:?}");
        let lock = repo.join(".git/refs/heads/agent/x.lock");
        assert!(!lock.exists(), "git was killed holding its lock");
        // So the same branch can be made once the hook is out of the way.
        g(&repo, &["config", "--unset", "core.hooksPath"]);
        create_worktree(&repo, &wts, "agent/x", "main")
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn create_worktree_refuses_a_dangling_link_before_git_makes_a_branch() {
        let tmp = TempDir::new().unwrap();
        let repo = tmp.path().join("repo");
        init_repo(&repo, "main");
        let wts = tmp.path().join("wts");
        std::fs::create_dir_all(&wts).unwrap();
        std::os::unix::fs::symlink(tmp.path().join("nowhere"), wts.join("intent-x")).unwrap();

        let err = create_worktree(&repo, &wts, "intent/x", "main")
            .await
            .unwrap_err();

        assert!(matches!(err, GitError::WorktreeExists(_)), "{err:?}");
        assert_eq!(g(&repo, &["branch", "--list", "intent/x"]), "");
    }

    /// Whether a process with this id exists.
    fn alive(pid: &str) -> bool {
        std::process::Command::new("kill")
            .args(["-0", pid])
            .stderr(Stdio::null())
            .status()
            .unwrap()
            .success()
    }

    #[tokio::test]
    async fn a_checkout_that_does_not_finish_is_stopped_with_what_it_started() {
        let tmp = TempDir::new().unwrap();
        let repo = tmp.path().join("repo");
        init_repo(&repo, "main");
        // The repository's checkout hook outlives the time a checkout gets.
        let hooks = tmp.path().join("hooks");
        std::fs::create_dir(&hooks).unwrap();
        let pid_file = tmp.path().join("hook.pid");
        let hook = hooks.join("post-checkout");
        std::fs::write(
            &hook,
            format!("#!/bin/sh\necho $$ > '{}'\nsleep 30\n", pid_file.display()),
        )
        .unwrap();
        std::fs::set_permissions(&hook, std::os::unix::fs::PermissionsExt::from_mode(0o755))
            .unwrap();
        g(
            &repo,
            &["config", "core.hooksPath", hooks.to_str().unwrap()],
        );
        let wts = tmp.path().join("wts");

        let started = std::time::Instant::now();
        let err = TIMEOUT_OVERRIDE
            .scope(
                Duration::from_secs(5),
                create_worktree(&repo, &wts, "agent/x", "main"),
            )
            .await
            .unwrap_err();

        assert!(matches!(err, GitError::TimedOut), "{err:?}");
        assert!(
            started.elapsed() < Duration::from_secs(25),
            "{:?}",
            started.elapsed()
        );
        // The hook was stopped with git, not left running on its own.
        let pid = pid_in(&pid_file).await;
        let pid = pid.as_str();
        for _ in 0..50 {
            if !alive(pid) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        assert!(!alive(pid), "the checkout hook is still running");
        // Nothing of the unfinished worktree is left: no folder, no
        // registration, no branch.
        assert!(!wts.join("agent-x").exists());
        let listed = g(&repo, &["worktree", "list", "--porcelain"]);
        assert_eq!(listed.matches("worktree ").count(), 1, "{listed}");
        assert_eq!(g(&repo, &["branch", "--list", "agent/x"]), "");
        // The same branch can be made once the hook is out of the way.
        g(&repo, &["config", "--unset", "core.hooksPath"]);
        let dir = create_worktree(&repo, &wts, "agent/x", "main")
            .await
            .unwrap();
        assert!(dir.is_dir());
    }

    #[tokio::test]
    async fn a_local_branch_is_its_exact_spelling_whether_its_ref_is_loose_or_packed() {
        let tmp = TempDir::new().unwrap();
        let repo = tmp.path().join("repo");
        init_repo(&repo, "main");
        g(&repo, &["checkout", "-q", "-b", "feat/x"]);
        g(&repo, &["commit", "-q", "--allow-empty", "-m", "feat x"]);
        g(&repo, &["checkout", "-q", "main"]);
        g(&repo, &["branch", "feat/xy"]);
        g(&repo, &["tag", "only-a-tag"]);
        let main = g(&repo, &["rev-parse", "refs/heads/main"]);
        let feat = g(&repo, &["rev-parse", "refs/heads/feat/x"]);
        assert_ne!(main, feat);
        for packed in [false, true] {
            if packed {
                g(&repo, &["pack-refs", "--all"]);
                assert!(!repo.join(".git/refs/heads/feat/x").exists());
            }
            for (name, want) in [
                ("main", Some(&main)),
                ("feat/x", Some(&feat)),
                ("feat/xy", Some(&main)),
                // Another spelling of a branch: on a file system that
                // ignores case, a loose ref's file answers for it.
                ("MAIN", None),
                ("Main", None),
                ("FEAT/X", None),
                ("FEAT/x", None),
                ("feat/X", None),
                // Part of a branch's name, or more than it.
                ("feat", None),
                ("x", None),
                ("feat/x/y", None),
                // Not a branch.
                ("only-a-tag", None),
                ("gone", None),
            ] {
                assert_eq!(
                    local_branch_commit(&repo, name).await.unwrap().as_ref(),
                    want,
                    "{name}, packed: {packed}"
                );
            }
        }
    }

    #[test]
    fn an_untrusted_checkout_runs_no_hook_monitor_or_fetch() {
        let args = ["worktree", "add", "--", "dir", "commit"];
        let cmd = Checkout::Untrusted.command(Path::new("."), &args);
        let mut want: Vec<String> = [
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "core.fsmonitor=false",
        ]
        .map(String::from)
        .into();
        for event in HOOK_EVENTS {
            want.extend(["-c".to_owned(), format!("hook.{event}.enabled=false")]);
        }
        want.extend(args.map(String::from));
        assert_eq!(args_of(&cmd), want);
        let envs: std::collections::HashMap<_, _> = cmd.as_std().get_envs().collect();
        let val = |k: &str| envs.get(std::ffi::OsStr::new(k)).copied();
        let set = |v: &'static str| Some(Some(std::ffi::OsStr::new(v)));
        assert_eq!(val("GIT_LFS_SKIP_SMUDGE"), set("1"));
        assert_eq!(val("GIT_NO_LAZY_FETCH"), set("1"));
        assert_eq!(val("GIT_TERMINAL_PROMPT"), set("0"));
        // Every other checkout is the command it always was.
        let envs_of = |cmd: &Command| -> Vec<(std::ffi::OsString, Option<std::ffi::OsString>)> {
            cmd.as_std()
                .get_envs()
                .map(|(k, v)| (k.to_owned(), v.map(ToOwned::to_owned)))
                .collect()
        };
        let configured = Checkout::Configured.command(Path::new("."), &args);
        let plain = git_command(Path::new("."), &args);
        assert_eq!(args_of(&configured), args.map(String::from));
        assert_eq!(envs_of(&configured), envs_of(&plain));
        // The list of githooks(5): each event once, the checkout's among them.
        let events: std::collections::HashSet<&str> = HOOK_EVENTS.into_iter().collect();
        assert_eq!(events.len(), HOOK_EVENTS.len());
        for event in [
            "post-checkout",
            "reference-transaction",
            "post-index-change",
        ] {
            assert!(events.contains(event), "{event}");
        }
    }

    #[tokio::test]
    async fn the_feedback_tools_commit_runs_no_hook_defined_in_configuration() {
        on_each_git(
            "the_feedback_tools_commit_runs_no_hook_defined_in_configuration",
            |program, version| async move {
                let tmp = TempDir::new().unwrap();
                let repo = tmp.path().join("repo");
                init_repo(&repo, "main");
                g(&repo, &["config", "user.name", "Test User"]);
                g(&repo, &["config", "user.email", "test@example.invalid"]);
                // Hooks defined in the repository's own configuration, each
                // noting that it ran. `--no-verify` already keeps
                // `pre-commit` and `commit-msg` from the tool's commit; the
                // others it does not.
                let events = [
                    "pre-commit",
                    "prepare-commit-msg",
                    "commit-msg",
                    "post-commit",
                    "reference-transaction",
                    "post-index-change",
                ];
                let ran = |event: &str| tmp.path().join(format!("{event}-ran"));
                for event in events {
                    g(
                        &repo,
                        &["config", &format!("hook.note-{event}.event"), event],
                    );
                    g(
                        &repo,
                        &[
                            "config",
                            &format!("hook.note-{event}.command"),
                            &format!("touch '{}'; :", ran(event).display()),
                        ],
                    );
                }
                // The tool's sequence: the names read once, then the
                // worktree, its index, the files and the commit.
                let hooks = HooksOff::read(&repo).await;
                let dir = tmp.path().join("wt");
                let tip = g(&repo, &["rev-parse", "main"]);
                add_detached_worktree(&repo, &dir, &tip, "a test", &hooks)
                    .await
                    .unwrap();
                std::fs::write(dir.join("f.txt"), "f\n").unwrap();
                let commit = commit_paths(&dir, &["f.txt"], "m", &hooks).await.unwrap();
                create_branch(&repo, "docs/f", &commit, &hooks)
                    .await
                    .unwrap();
                let by_the_tool: Vec<&str> =
                    events.into_iter().filter(|e| ran(e).exists()).collect();
                assert!(by_the_tool.is_empty(), "{version}: {by_the_tool:?} ran");
                // A commit made by hand there, with the same git, runs them
                // where that git runs hooks defined in configuration at all.
                let by_hand = std::process::Command::new(&program)
                    .args([
                        "-c",
                        "user.name=Test",
                        "-c",
                        "user.email=test@example.invalid",
                    ])
                    .args(["commit", "-q", "--allow-empty", "-m", "by hand"])
                    .current_dir(&dir)
                    .env_remove("GIT_DIR")
                    .status()
                    .unwrap();
                assert!(by_hand.success());
                if runs_hooks_from_configuration(&version) {
                    for event in [
                        "pre-commit",
                        "prepare-commit-msg",
                        "commit-msg",
                        "post-commit",
                        "reference-transaction",
                    ] {
                        assert!(
                            ran(event).exists(),
                            "{version}: {event} did not run on a commit by hand"
                        );
                    }
                } else {
                    assert!(!ran("post-commit").exists(), "{version}");
                    println!("{version} runs no hook defined in configuration");
                }
            },
        )
        .await;
    }

    #[tokio::test]
    async fn the_feedback_tools_push_runs_no_hook_defined_in_configuration() {
        on_each_git(
            "the_feedback_tools_push_runs_no_hook_defined_in_configuration",
            |program, version| async move {
                let tmp = TempDir::new().unwrap();
                let (repo, bare) = repo_with_bare_origin(tmp.path());
                // Hooks defined in the repository's own configuration, each
                // noting that it ran. `--no-verify` keeps `pre-push` from
                // the push; a push also updates the repository's own
                // remote-tracking branch, which `reference-transaction` sees.
                let events = ["pre-push", "reference-transaction"];
                let ran = |event: &str| tmp.path().join(format!("{event}-ran"));
                for event in events {
                    g(
                        &repo,
                        &["config", &format!("hook.note-{event}.event"), event],
                    );
                    g(
                        &repo,
                        &[
                            "config",
                            &format!("hook.note-{event}.command"),
                            &format!("touch '{}'; :", ran(event).display()),
                        ],
                    );
                }
                let tip = g(&repo, &["rev-parse", "main"]);
                push_commit(&repo, &tip, "feedback/x", Duration::from_secs(30))
                    .await
                    .unwrap();
                assert_eq!(
                    g(&bare, &["rev-parse", "refs/heads/feedback/x"]),
                    tip,
                    "{version}"
                );
                let by_the_tool: Vec<&str> =
                    events.into_iter().filter(|e| ran(e).exists()).collect();
                assert!(by_the_tool.is_empty(), "{version}: {by_the_tool:?} ran");
                // A push made by hand with the same git runs them where that
                // git runs hooks defined in configuration at all.
                let by_hand = std::process::Command::new(&program)
                    .args(["push", "-q", "origin", "main:refs/heads/by-hand"])
                    .current_dir(&repo)
                    .env_remove("GIT_DIR")
                    .status()
                    .unwrap();
                assert!(by_hand.success(), "{version}");
                for event in events {
                    assert_eq!(
                        ran(event).exists(),
                        runs_hooks_from_configuration(&version),
                        "{version}: {event}"
                    );
                }
            },
        )
        .await;
    }

    /// Runs `test` with each git program [`programs_to_test`] finds, its
    /// version beside it, and says which versions it ran on.
    async fn on_each_git<F, Fut>(name: &str, test: F)
    where
        F: Fn(PathBuf, String) -> Fut,
        Fut: std::future::Future<Output = ()>,
    {
        let mut ran_on = Vec::new();
        for (program, version) in programs_to_test() {
            with_git_program(program.clone(), test(program, version.clone())).await;
            ran_on.push(version);
        }
        println!("{name} ran on: {}", ran_on.join("; "));
    }

    /// The names of the files in `marks` whose lines (folders, from `pwd`)
    /// name `dir`.
    fn ran_in(marks: &Path, dir: &Path) -> Vec<String> {
        let dir = canon(dir);
        let mut names: Vec<String> = std::fs::read_dir(marks)
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|file| {
                std::fs::read_to_string(file)
                    .unwrap()
                    .lines()
                    .any(|line| std::fs::canonicalize(line).ok().as_deref() == Some(dir.as_path()))
            })
            .map(|file| file.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    /// A repository on `main` with files (one in a folder, one that may be
    /// run, a link), and the commit that holds them.
    fn repo_with_files(tmp: &Path) -> (PathBuf, String) {
        let repo = tmp.join("repo");
        init_repo(&repo, "main");
        std::fs::write(repo.join("a.txt"), "a\n").unwrap();
        std::fs::create_dir(repo.join("d")).unwrap();
        std::fs::write(repo.join("d/b.txt"), "b\n").unwrap();
        std::fs::write(repo.join("run.sh"), "#!/bin/sh\n").unwrap();
        std::fs::set_permissions(
            repo.join("run.sh"),
            std::os::unix::fs::PermissionsExt::from_mode(0o755),
        )
        .unwrap();
        std::os::unix::fs::symlink("a.txt", repo.join("link")).unwrap();
        g(&repo, &["add", "a.txt", "d/b.txt", "run.sh", "link"]);
        g(&repo, &["commit", "-q", "-m", "files"]);
        let commit = g(&repo, &["rev-parse", "HEAD"]);
        (repo, commit)
    }

    #[tokio::test]
    async fn an_untrusted_checkout_runs_no_hook_on_the_branchs_files() {
        on_each_git(
            "an_untrusted_checkout_runs_no_hook_on_the_branchs_files",
            |_program, version| async move {
                let tmp = TempDir::new().unwrap();
                let (repo, commit) = repo_with_files(tmp.path());
                let marks = tmp.path().join("marks");
                std::fs::create_dir(&marks).unwrap();
                // Each hook notes the folder it ran in.
                let note = |name: &str| format!("pwd >> '{}'; :", marks.join(name).display());
                // Hooks of the repository's configuration for each event the
                // filling fires, and the same through an include that
                // applies only on an agent's branch, so only in the new
                // worktree.
                let include = tmp.path().join("on-agent-branches.inc");
                let mut included = String::new();
                for event in FILL_EVENTS {
                    g(
                        &repo,
                        &["config", &format!("hook.repo-{event}.event"), event],
                    );
                    g(
                        &repo,
                        &[
                            "config",
                            &format!("hook.repo-{event}.command"),
                            &note(&format!("repo-{event}")),
                        ],
                    );
                    included += &format!(
                        "[hook \"branch-{event}\"]\n\tevent = {event}\n\tcommand = \"{}\"\n",
                        note(&format!("branch-{event}"))
                    );
                }
                std::fs::write(&include, included).unwrap();
                g(
                    &repo,
                    &[
                        "config",
                        "includeIf.onbranch:agent/**.path",
                        include.to_str().unwrap(),
                    ],
                );
                // And the hooks folder.
                hook(
                    tmp.path(),
                    &repo,
                    "post-checkout",
                    &format!("pwd >> '{}'", marks.join("folder-post-checkout").display()),
                );

                let wts = tmp.path().join("wts");
                let dir =
                    create_worktree_with(&repo, &wts, "agent/x", &commit, Checkout::Untrusted)
                        .await
                        .unwrap();
                assert_eq!(std::fs::read_to_string(dir.join("d/b.txt")).unwrap(), "b\n");
                assert_eq!(
                    ran_in(&marks, &dir),
                    Vec::<String>::new(),
                    "{version}: a hook ran on the branch's files"
                );
                // Only now: a `git status` of the test's own refreshes the
                // index, which runs `post-index-change` hooks there.
                assert_eq!(g(&dir, &["status", "--porcelain"]), "");

                // An ordinary checkout runs them in its worktree.
                let other = create_worktree(&repo, &wts, "agent/y", &commit)
                    .await
                    .unwrap();
                let mut want = vec!["folder-post-checkout".to_owned()];
                if runs_hooks_from_configuration(&version) {
                    for event in FILL_EVENTS {
                        want.push(format!("branch-{event}"));
                        want.push(format!("repo-{event}"));
                    }
                } else {
                    println!("{version} runs no hook defined in configuration");
                }
                want.sort();
                assert_eq!(ran_in(&marks, &other), want, "{version}");
            },
        )
        .await;
    }

    #[tokio::test]
    async fn an_untrusted_checkout_leaves_the_worktree_the_old_command_left() {
        on_each_git(
            "an_untrusted_checkout_leaves_the_worktree_the_old_command_left",
            |_program, version| async move {
                let tmp = TempDir::new().unwrap();
                let (repo, commit) = repo_with_files(tmp.path());
                let wts = tmp.path().join("wts");
                let new =
                    create_worktree_with(&repo, &wts, "agent/x", &commit, Checkout::Untrusted)
                        .await
                        .unwrap();
                let old = create_worktree(&repo, &wts, "agent/y", &commit)
                    .await
                    .unwrap();
                let state = |dir: &Path, branch: &str| {
                    assert_eq!(
                        g(dir, &["symbolic-ref", "HEAD"]),
                        format!("refs/heads/{branch}")
                    );
                    let reflog = |rev: &str| g(dir, &["reflog", "show", "--format=%gs", rev]);
                    let mut files: Vec<(String, u32, String)> = Vec::new();
                    for line in g(dir, &["ls-files"]).lines() {
                        let path = dir.join(line);
                        let meta = std::fs::symlink_metadata(&path).unwrap();
                        let content = if meta.file_type().is_symlink() {
                            format!("-> {}", std::fs::read_link(&path).unwrap().display())
                        } else {
                            std::fs::read_to_string(&path).unwrap()
                        };
                        let mode = std::os::unix::fs::PermissionsExt::mode(&meta.permissions());
                        files.push((line.to_owned(), mode & 0o111, content));
                    }
                    (
                        g(dir, &["rev-parse", "HEAD"]),
                        g(dir, &["status", "--porcelain", "--ignored"]),
                        g(dir, &["ls-files", "--stage"]),
                        files,
                        g(dir, &["rev-parse", "ORIG_HEAD"]),
                        reflog(&format!("refs/heads/{branch}")),
                        reflog("HEAD"),
                    )
                };
                assert_eq!(state(&new, "agent/x"), state(&old, "agent/y"), "{version}");
                assert_eq!(g(&new, &["rev-parse", "HEAD"]), commit);
            },
        )
        .await;
    }

    /// A git program that is the one on `PATH` but says it is `version`
    /// and answers `hook …` with `hook_answer`, a shell command.
    fn fake_git(tmp: &Path, version: &str, hook_answer: &str) -> PathBuf {
        let path = tmp.join("fake-git");
        std::fs::write(
            &path,
            format!(
                "#!/bin/sh\n\
                 [ \"$1\" = --version ] && {{ echo '{version}'; exit 0; }}\n\
                 for arg in \"$@\"; do [ \"$arg\" = hook ] && {{ {hook_answer}; }}; done\n\
                 exec git \"$@\"\n"
            ),
        )
        .unwrap();
        std::fs::set_permissions(&path, std::os::unix::fs::PermissionsExt::from_mode(0o755))
            .unwrap();
        path
    }

    #[tokio::test]
    async fn an_untrusted_checkout_that_cannot_be_made_safe_leaves_nothing() {
        for (case, version, hook_answer, name) in [
            (
                "a hook is still on",
                "git version 2.99.0",
                "printf 'on-anyway\\000'; exit 0",
                "plain",
            ),
            (
                "the question cannot be asked",
                "git version 2.99.0",
                "exit 3",
                "plain",
            ),
            (
                "the answer cannot be read",
                "git version 2.99.0",
                "printf 'disabled'; exit 0",
                "plain",
            ),
            (
                "a name breaks the rule",
                "git version 2.99.0",
                "exit 1",
                "bad name",
            ),
            (
                "the version cannot be read",
                "a git of some kind",
                "exit 1",
                "plain",
            ),
        ] {
            let tmp = TempDir::new().unwrap();
            let (repo, commit) = repo_with_files(tmp.path());
            g(
                &repo,
                &["config", &format!("hook.{name}.event"), "post-index-change"],
            );
            g(&repo, &["config", &format!("hook.{name}.command"), "true"]);
            let program = fake_git(tmp.path(), version, hook_answer);
            let wts = tmp.path().join("wts");
            let made = with_git_program(
                program,
                create_worktree_with(&repo, &wts, "agent/x", &commit, Checkout::Untrusted),
            )
            .await;
            assert!(matches!(made, Err(GitError::NotSafe)), "{case}: {made:?}");
            // Nothing is left: no folder, no registration, no branch.
            assert!(!wts.join("agent-x").exists(), "{case}");
            let listed = g(&repo, &["worktree", "list", "--porcelain"]);
            assert_eq!(listed.matches("worktree ").count(), 1, "{case}: {listed}");
            assert_eq!(g(&repo, &["branch", "--list", "agent/x"]), "", "{case}");
        }
    }

    /// A git program that is `real`, but answers the first `--version` it
    /// is asked with `old`: a git that was changed at its path after it was
    /// first asked. Beside it, the file where it notes each command it is
    /// given, a line of arguments each.
    fn git_that_was_older(tmp: &Path, real: &Path, old: &str) -> (PathBuf, PathBuf) {
        let path = tmp.join("git-that-was-older");
        let asked = tmp.join("asked");
        std::fs::write(
            &path,
            format!(
                "#!/bin/sh\n\
                 printf '%s\\n' \"$*\" >> '{asked}'\n\
                 if [ \"$1\" = --version ] && [ ! -e '{answered}' ]; then\n\
                 \t: > '{answered}'; echo '{old}'; exit 0\n\
                 fi\n\
                 exec '{real}' \"$@\"\n",
                asked = asked.display(),
                answered = tmp.join("answered-as-older").display(),
                real = real.display(),
            ),
        )
        .unwrap();
        std::fs::set_permissions(&path, std::os::unix::fs::PermissionsExt::from_mode(0o755))
            .unwrap();
        (path, asked)
    }

    // The git at a path can change while the daemon runs (on macOS
    // `/usr/bin/git` is the selected developer tools' git, and an update of
    // them changes it): what it said at an earlier checkout decides nothing.
    #[tokio::test]
    async fn an_untrusted_checkout_reads_the_gits_version_every_time() {
        on_each_git(
            "an_untrusted_checkout_reads_the_gits_version_every_time",
            |real, version| async move {
                let tmp = TempDir::new().unwrap();
                let (repo, commit) = repo_with_files(tmp.path());
                let marks = tmp.path().join("marks");
                std::fs::create_dir(&marks).unwrap();
                // A hook of the repository's configuration for each event
                // the filling fires, noting the folder it ran in.
                let mut hooks = Vec::new();
                for event in FILL_EVENTS {
                    let name = format!("repo-{event}");
                    g(&repo, &["config", &format!("hook.{name}.event"), event]);
                    g(
                        &repo,
                        &[
                            "config",
                            &format!("hook.{name}.command"),
                            &format!("pwd >> '{}'; :", marks.join(&name).display()),
                        ],
                    );
                    hooks.push(name);
                }
                hooks.sort();
                let (program, asked) = git_that_was_older(tmp.path(), &real, "git version 2.50.1");
                let asked = || -> Vec<String> {
                    let noted = std::fs::read_to_string(&asked).unwrap();
                    noted.lines().map(str::to_owned).collect()
                };
                let wts = tmp.path().join("wts");
                with_git_program(program, async {
                    // The first checkout is told the older version.
                    create_worktree_with(&repo, &wts, "agent/x", &commit, Checkout::Untrusted)
                        .await
                        .unwrap();
                    let before = asked().len();
                    let dir =
                        create_worktree_with(&repo, &wts, "agent/y", &commit, Checkout::Untrusted)
                            .await
                            .unwrap();
                    assert_eq!(std::fs::read_to_string(dir.join("d/b.txt")).unwrap(), "b\n");
                    // The second asked again, and so was told the truth.
                    let second = asked().split_off(before);
                    let ran = |command: &str| second.iter().any(|line| line.ends_with(command));
                    assert!(
                        ran("--version"),
                        "{version}: the version was not asked again: {second:#?}"
                    );
                    if !runs_hooks_from_configuration(&version) {
                        println!("{version} runs no hook defined in configuration");
                        return;
                    }
                    // So it made the check: the names read, and the
                    // question asked for each event the filling fires.
                    let names = format!(" {} {HOOK_KEYS_PATTERN}", HOOK_KEYS.join(" "));
                    assert!(ran(&names), "{version}: no name was read: {second:#?}");
                    for event in FILL_EVENTS {
                        assert!(
                            ran(&format!(" hook list -z {event}")),
                            "{version}: git was not asked about {event}: {second:#?}"
                        );
                    }
                    assert_eq!(
                        ran_in(&marks, &dir),
                        Vec::<String>::new(),
                        "{version}: a hook ran on the branch's files"
                    );
                    // An ordinary checkout runs them in its worktree.
                    let other = create_worktree(&repo, &wts, "agent/z", &commit)
                        .await
                        .unwrap();
                    assert_eq!(ran_in(&marks, &other), hooks, "{version}");
                })
                .await;
            },
        )
        .await;
    }

    #[test]
    fn a_git_version_is_read_in_every_form() {
        for (text, want) in [
            ("git version 2.56.1", Some((2, 56, 1))),
            ("git version 2.54.0 (Apple Git-157)", Some((2, 54, 0))),
            ("git version 2.50.1 (Apple Git-155)\n", Some((2, 50, 1))),
            ("git version 2.45.1.windows.1", Some((2, 45, 1))),
            ("git version 2.36", Some((2, 36, 0))),
            ("git version 3.0.0-rc1", Some((3, 0, 0))),
            ("git version x.y", None),
            ("version 2.56.1", None),
            ("", None),
        ] {
            assert_eq!(parse_version(text), want, "{text:?}");
        }
        assert!(Some((2, 54, 0)) >= Some(HOOKS_FROM_CONFIGURATION));
        assert!(Some((2, 53, 9)) < Some(HOOKS_FROM_CONFIGURATION));
    }

    #[test]
    fn a_hook_name_goes_into_an_argument_only_by_the_rule() {
        for name in ["plain", "my.dotted", "pre_commit-2", "A1", &"a".repeat(128)] {
            assert!(is_hook_name(name), "{name}");
        }
        for name in [
            "",
            "bad name",
            "a=b",
            "a\nb",
            "a\"b",
            "ünï",
            "a;b",
            "a/b",
            &"a".repeat(129),
        ] {
            assert!(!is_hook_name(name), "{name:?}");
        }
    }
}
