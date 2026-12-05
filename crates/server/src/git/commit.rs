use super::*;

/// What git prints, in the C locale, when it knows no identity to commit as.
pub(super) const IDENTITY_MISSING: &str = "Please tell me who you are";

/// Configuration for storing and committing feedback files: Git LFS is named
/// and turned off, the global attributes file is not read, and line endings
/// are never converted. (The files themselves are stored without any
/// attribute; this covers the commit's own reading of the index.)
pub(super) const NO_ATTRIBUTES_CONFIG: [&str; 14] = [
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

pub(super) fn commit_io(e: GitError) -> CommitError {
    match e {
        GitError::Io(e) => CommitError::Io(e),
        GitError::Failed { status } => CommitError::Failed { status },
        _ => CommitError::Failed { status: None },
    }
}

/// A branch was refused: not a fast-forward, or declined by the remote.
pub(super) const PUSH_REJECTED: [&str; 2] = ["[rejected]", "[remote rejected]"];
/// How git's own `[rejected]` line ends when `origin`'s branch holds commits
/// the pushed commit does not contain: they are in this repository, or not.
pub(super) const PUSH_NOT_FAST_FORWARD: [&str; 2] = ["(non-fast-forward)", "(fetch first)"];
/// The start of a line `origin` printed (a hook's, say), never git's own.
pub(super) const REMOTE_LINE: &str = "remote:";
/// No credential, or a wrong one, over HTTPS or SSH.
pub(super) const PUSH_AUTH: [&str; 8] = [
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
pub(super) const PUSH_NO_REMOTE: &str = "'origin' does not appear to be a git repository";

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
pub(super) async fn require_push_name(repo_root: &Path, name: &str) -> Result<(), PushError> {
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
pub(super) async fn push_refspec(
    repo_root: &Path,
    refspec: &str,
    timeout: Duration,
) -> Result<(), PushError> {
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

pub(super) fn push_command(repo_root: &Path, hooks: &HooksOff, refspec: &str) -> Command {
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
pub(super) fn classify_push_failure(output: &str, status: Option<i32>) -> PushError {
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
