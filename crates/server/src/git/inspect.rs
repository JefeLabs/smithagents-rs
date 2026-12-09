use super::*;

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
///
/// Asked without `--path-format` (a git older than 2.31 echoes a flag it does
/// not know and exits 0): a relative answer is joined onto `repo_root`, and
/// only one line that names an existing folder is accepted.
pub async fn common_dir(repo_root: &Path) -> Result<PathBuf, GitError> {
    let ran = isolated(repo_root, &["rev-parse", "--git-common-dir"]).await?;
    ran.ok()?;
    folder_answer(repo_root, &ran.stdout_text(), true)
}

/// The repository's own git directory, absolute: for a linked worktree, the
/// folder under the main repository's `worktrees/`. Read as [`common_dir`].
pub(crate) async fn git_dir(repo_root: &Path) -> Result<PathBuf, GitError> {
    let ran = isolated(repo_root, &["rev-parse", "--git-dir"]).await?;
    ran.ok()?;
    folder_answer(repo_root, &ran.stdout_text(), true)
}

/// The folder git runs the repository's hooks from as the person's own git
/// is configured (`core.hooksPath` is followed; the isolated calls switch it
/// off), absolute. The folder may not exist.
pub(crate) async fn hooks_dir(repo_root: &Path) -> Result<PathBuf, GitError> {
    let ran = git_raw(repo_root, &["rev-parse", "--git-path", "hooks"]).await?;
    ran.ok()?;
    folder_answer(repo_root, &ran.stdout_text(), false)
}

/// The one line `answer` as an absolute path (a relative one is joined onto
/// `repo_root`); several lines, an empty answer or an echoed flag is an
/// error, and so is a folder that is not there when `must_exist`.
fn folder_answer(repo_root: &Path, answer: &str, must_exist: bool) -> Result<PathBuf, GitError> {
    let answer = answer.trim_end_matches(['\r', '\n']);
    if answer.is_empty() || answer.contains('\n') || answer.starts_with("--") {
        return Err(GitError::Failed { status: None });
    }
    let path = repo_root.join(answer);
    if must_exist && !path.is_dir() {
        return Err(GitError::PathNotFound(path));
    }
    Ok(path)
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
pub(super) enum CommitsSince {
    Commits(Vec<String>),
    NotOnBase,
    TooMany,
}

/// `git rev-list <base>..<head>` (both full commit ids), at most
/// `max_commits` of them, else `TooMany`; `NotOnBase` unless `git merge-base
/// --is-ancestor <base> <head>` holds. Two git processes.
pub(super) async fn commits_since(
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
pub(super) const LFS_POINTER_START: &[u8] = b"version https://git-lfs.github.com/spec/v1";
/// The largest file Git LFS writes as a pointer.
pub(super) const LFS_POINTER_MAX: u64 = 1024;
/// The modes `git diff-tree --raw` gives what is no blob: nothing (a file
/// deleted) and a submodule.
pub(super) const NO_BLOB_MODES: [&str; 2] = ["000000", "160000"];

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
pub(super) fn lines<S: AsRef<str>>(items: &[S]) -> String {
    items
        .iter()
        .map(|item| format!("{}\n", item.as_ref()))
        .collect()
}

/// What the isolated command `args` printed with `input` on stdin; `None`
/// when that is more than `max` bytes.
pub(super) async fn run_capped(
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
pub(super) fn blobs_put(raw: &[u8]) -> Vec<String> {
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
pub(super) fn small_blobs(listed: &[u8]) -> Result<Vec<(String, u64)>, GitError> {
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

/// The type of the object `object` (`<rev>:<path>`) names, `None` when it
/// names nothing.
pub(super) async fn object_type(
    repo_root: &Path,
    object: &str,
) -> Result<Option<String>, GitError> {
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
