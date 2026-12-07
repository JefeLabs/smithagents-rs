use super::*;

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

pub(super) async fn repo_info(path: &Path) -> Result<RepoInfo, GitError> {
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

pub(super) async fn default_branch(root: &Path) -> Result<String, GitError> {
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
pub(super) const NEW_REPO_BRANCH: &str = "main";
/// The message of a new repository's first commit ([`init_repo`]).
pub(super) const FIRST_COMMIT_MESSAGE: &str = "Initial commit";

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
pub(super) async fn is_empty_folder(path: &Path) -> bool {
    match tokio::fs::read_dir(path).await {
        Ok(mut entries) => matches!(entries.next_entry().await, Ok(None)),
        Err(_) => false,
    }
}

/// The topmost of `path` and its parents that does not exist; `path` is
/// absolute and missing.
pub(super) async fn first_missing(path: &Path) -> PathBuf {
    let mut top = path;
    for parent in path.ancestors().skip(1) {
        if tokio::fs::symlink_metadata(parent).await.is_ok() {
            break;
        }
        top = parent;
    }
    top.to_owned()
}

pub(super) async fn init_and_commit(path: &Path) -> Result<RepoInfo, GitError> {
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
pub(super) async fn take_back_init(path: &Path, made: Option<&Path>) {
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
pub(super) async fn empty_out(path: &Path) -> std::io::Result<()> {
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
/// The URL pushes to `origin` go to, as configured: `remote.origin.pushurl`
/// when set, else `remote.origin.url`, with any user name and password
/// removed (`https://user:token@host/…` is `https://host/…`). It is read
/// with `git config`, so a `url.<base>.insteadOf` rewrite is not applied.
/// `None` when neither is set. A folder that is not a git repository (any
/// more) is an error, not `None`: `git rev-parse --git-dir` must succeed
/// first, since outside a repository `git config` reads only the user's and
/// the system's configuration.
pub async fn origin_url(repo_root: &Path) -> Result<Option<String>, GitError> {
    Ok(origin_url_as_set(repo_root)
        .await?
        .map(|url| without_userinfo(&url)))
}

/// [`origin_url`] as configured, user name and password and all: for the one
/// caller that refuses a remote that holds them. Never log or keep it.
///
/// # Errors
/// As [`origin_url`].
pub(crate) async fn origin_url_as_set(repo_root: &Path) -> Result<Option<String>, GitError> {
    isolated_ok(repo_root, &["rev-parse", "--git-dir"]).await?;
    for key in ["remote.origin.pushurl", "remote.origin.url"] {
        let ran = isolated(repo_root, &["config", "--get-all", key]).await?;
        match ran.status.code() {
            Some(0) => {
                let text = String::from_utf8_lossy(&ran.stdout);
                if let Some(url) = text.lines().map(str::trim).find(|l| !l.is_empty()) {
                    return Ok(Some(url.to_owned()));
                }
            }
            // The key is not set.
            Some(1) => {}
            status => return Err(GitError::Failed { status }),
        }
    }
    Ok(None)
}

/// `user.name` and `user.email` as git reads them in `repo_root` (the
/// repository's own, else the user's); `None` for one that is not set or
/// is empty.
///
/// # Errors
/// As [`origin_url`]: a folder that is not a git repository is an error.
pub async fn commit_identity(
    repo_root: &Path,
) -> Result<(Option<String>, Option<String>), GitError> {
    isolated_ok(repo_root, &["rev-parse", "--git-dir"]).await?;
    let read = |key: &'static str| async move {
        let ran = isolated(repo_root, &["config", "--get", key]).await?;
        match ran.status.code() {
            Some(0) => {
                let text = String::from_utf8_lossy(&ran.stdout);
                Ok(text
                    .lines()
                    .map(str::trim)
                    .find(|line| !line.is_empty())
                    .map(str::to_owned))
            }
            // The key is not set.
            Some(1) => Ok(None),
            status => Err(GitError::Failed { status }),
        }
    };
    Ok((read("user.name").await?, read("user.email").await?))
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
