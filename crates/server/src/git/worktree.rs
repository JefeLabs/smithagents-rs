use super::*;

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
    pub(super) fn command(self, cwd: &Path, args: &[&str]) -> Command {
        match self {
            Checkout::Configured => git_command(cwd, args),
            Checkout::Untrusted => untrusted_command(cwd, &[], args),
        }
    }
}

/// The git command `args` with the settings and environment of
/// [`Checkout::Untrusted`], and `extra` settings after them (the switches
/// [`switched_off`] makes).
pub(super) fn untrusted_command(cwd: &Path, extra: &[String], args: &[&str]) -> Command {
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
pub(super) const MAX_HOOK_NAME_BYTES: usize = 128;

/// Whether `name`, a hook's name read from configuration, may go into
/// `-c hook.<name>.enabled=false`. Such a name is a configuration
/// subsection, which can hold almost any character; this takes 1 to
/// [`MAX_HOOK_NAME_BYTES`] ASCII letters, digits, `.`, `_` and `-`, so git
/// reads the setting back as that hook's and nothing else: no `=` ends the
/// name early, and no space, quote or line break changes how it is read.
pub(super) fn is_hook_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= MAX_HOOK_NAME_BYTES
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

/// `-c hook.<name>.enabled=false` for each of `names`, which pass
/// [`is_hook_name`]: git 2.54 and later then run none of those hooks.
pub(super) fn switched_off<'a>(names: impl IntoIterator<Item = &'a String>) -> Vec<String> {
    names
        .into_iter()
        .flat_map(|name| ["-c".to_owned(), format!("hook.{name}.enabled=false")])
        .collect()
}

/// Every name `cmd`, a `git config -z --name-only --get-regexp ^hook\.`,
/// lists in a key `hook.<name>.<key>`, once each, in git's order; a
/// `hook.<key>` names none. A failed read is an error.
pub(super) async fn hook_names(cmd: Command) -> Result<Vec<String>, GitError> {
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
pub(super) const HOOK_KEYS: [&str; 4] = ["config", "-z", "--name-only", "--get-regexp"];
pub(super) const HOOK_KEYS_PATTERN: &str = r"^hook\.";

/// The events the filling of an untrusted worktree ([`FILL`]) can fire, as
/// git 2.54.0 and 2.56.1 run it: tried with a configured hook for every
/// event of [`HOOK_EVENTS`], these two ran, and no other.
pub(super) const FILL_EVENTS: [&str; 2] = ["reference-transaction", "post-index-change"];

/// What fills a worktree made with no files: the command `git worktree add`
/// runs inside a new worktree to check it out, so the worktree ends as the
/// one-step command leaves it (the same `HEAD`, index, files and
/// `ORIG_HEAD`), never recursing into submodules.
pub(super) const FILL: [&str; 4] = ["reset", "--hard", "--no-recurse-submodules", "--quiet"];

/// What git says when it lists no hook for an event (git 2.54.0 and 2.56.1,
/// in the C locale `git_command` pins).
pub(super) const NO_HOOKS_FOUND: &str = "no hooks found for event";

/// Whether git, asked in `dir` with the filling's settings (`switches`
/// after [`untrusted_command`]'s), would run no hook for `event`: every
/// entry of `git hook list -z <event>` is `disabled` or `event-disabled`,
/// or git says it found none. Anything else (a hook listed as it is, an
/// answer of another form, a failure) is not sure, and so false.
pub(super) async fn no_hook_would_run(dir: &Path, switches: &[String], event: &str) -> bool {
    no_hook_would_run_with(untrusted_command(
        dir,
        switches,
        &["hook", "list", "-z", event],
    ))
    .await
}

/// Whether git, asked with `cmd` (a `git hook list -z <event>` made by a command
/// builder), would run no hook for that event: every entry `disabled` or
/// `event-disabled`, or git says it found none. Anything else is not sure, and so false.
pub(super) async fn no_hook_would_run_with(cmd: Command) -> bool {
    let asked = run(cmd, local_timeout(), None, OUTPUT_MAX).await;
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
pub(super) async fn lacks_objects(repo_root: &Path, commit: &str) -> Result<bool, GitError> {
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
pub(super) async fn untrusted_worktree(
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
pub(super) async fn fill_untrusted(dir: &Path, version: Version) -> Result<(), GitError> {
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
pub(super) async fn is_taken(dir: &Path) -> Result<bool, GitError> {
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
pub(super) fn worktree_add_failure(stderr: String, branch: &str, dir: &Path) -> GitError {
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
pub(super) async fn discard_unfinished_worktree(
    repo_root: &Path,
    dir: &Path,
    branch: &str,
    base: &str,
) {
    take_back_worktree(repo_root, dir, branch, base).await;
    tracing::warn!("a checkout for a new worktree did not finish in time and was stopped");
}

/// Removes a new worktree and what made it: the folder, its registration,
/// and the new branch while it holds nothing that `base` does not (so
/// nothing committed on it is lost). Best effort: what cannot be removed
/// stays, and a later start uses another branch and folder.
pub(super) async fn take_back_worktree(repo_root: &Path, dir: &Path, branch: &str, base: &str) {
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

pub(super) fn remove_worktree_command(repo_root: &Path, dir: &Path) -> Command {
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
