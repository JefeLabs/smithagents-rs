use super::*;

/// Branch an intent's agent works on.
pub fn branch_name_for_intent(slug: &str) -> String {
    format!("intent/{slug}")
}

/// The rules a branch name must meet before git is asked: not empty, not
/// `@`, no leading `-`, no whitespace or control character, no `..` or `@{`,
/// and no trailing `/` or `.lock`. The one place they are written, so the
/// unguarded check and the guarded one cannot drift apart.
pub(super) fn branch_name_refused(name: &str) -> bool {
    name.is_empty()
        || name == "@"
        || name.starts_with('-')
        || name.chars().any(|c| c.is_whitespace() || c.is_control())
        || name.contains("..")
        || name.contains("@{")
        || name.ends_with('/')
        || name.ends_with(".lock")
}

/// Whether `name` is usable as the name of a local branch. Refused before
/// git runs: an empty name, `@`, a leading `-`, whitespace or control
/// characters, `..`, `@{`, and a trailing `/` or `.lock`. Anything else must
/// pass `git check-ref-format --branch`, of which only the exit status is read.
pub async fn is_valid_branch_name(repo_root: &Path, name: &str) -> Result<bool, GitError> {
    if branch_name_refused(name) {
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
