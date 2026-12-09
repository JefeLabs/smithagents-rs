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
    std::fs::set_permissions(&filter, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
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
    std::fs::set_permissions(&hook, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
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
    std::fs::set_permissions(&hook, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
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
    std::fs::set_permissions(&file, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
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
    std::fs::set_permissions(&hook, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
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
            let by_the_tool: Vec<&str> = events.into_iter().filter(|e| ran(e).exists()).collect();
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
            let by_the_tool: Vec<&str> = events.into_iter().filter(|e| ran(e).exists()).collect();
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
            let dir = create_worktree_with(&repo, &wts, "agent/x", &commit, Checkout::Untrusted)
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
            let new = create_worktree_with(&repo, &wts, "agent/x", &commit, Checkout::Untrusted)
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
    std::fs::set_permissions(&path, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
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
    std::fs::set_permissions(&path, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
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

/// A git program whose `rev-parse` echoes any `--path-format` flag as an old
/// git does, then prints `answer`.
fn echoing_git(tmp: &Path, answer: &str) -> PathBuf {
    let path = tmp.join("echoing-git");
    std::fs::write(
        &path,
        format!(
            "#!/bin/sh\n\
             for arg in \"$@\"; do case \"$arg\" in --path-format=*) echo \"$arg\";; esac; done\n\
             printf '{answer}'\n"
        ),
    )
    .unwrap();
    std::fs::set_permissions(&path, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    path
}

#[tokio::test]
async fn the_common_dir_is_one_existing_folder_and_a_relative_answer_is_joined() {
    let tmp = TempDir::new().unwrap();
    let dir = tmp.path().join("r");
    init_repo(&dir, "main");
    let same = |got: PathBuf| {
        assert_eq!(
            std::fs::canonicalize(got).unwrap(),
            std::fs::canonicalize(dir.join(".git")).unwrap()
        );
    };
    same(common_dir(&dir).await.unwrap());

    // An old git echoes the flag it does not know and answers `.git`.
    let program = echoing_git(tmp.path(), ".git\\n");
    same(with_git_program(program, common_dir(&dir)).await.unwrap());

    // More than one line, or a folder that is not there, is an error.
    for answer in [
        ".git\\nextra\\n",
        "missing\\n",
        "\\n",
        // What a git older than 2.5 echoes for the option it does not know.
        "--git-common-dir\\n",
    ] {
        let program = echoing_git(tmp.path(), answer);
        let got = with_git_program(program, common_dir(&dir)).await;
        assert!(got.is_err(), "{answer:?}: {got:?}");
    }
}

#[tokio::test]
async fn the_common_dir_of_a_linked_worktree_is_the_main_repository_s() {
    let tmp = TempDir::new().unwrap();
    let dir = tmp.path().join("r");
    init_repo(&dir, "main");
    let linked = tmp.path().join("w");
    g(
        &dir,
        &["worktree", "add", "-b", "w", &linked.to_string_lossy()],
    );
    let got = common_dir(&linked).await.unwrap();
    assert_eq!(
        std::fs::canonicalize(got).unwrap(),
        std::fs::canonicalize(dir.join(".git")).unwrap()
    );
}

#[tokio::test]
async fn the_commit_identity_is_the_repository_s_first() {
    let tmp = TempDir::new().unwrap();
    let dir = tmp.path().join("r");
    init_repo(&dir, "main");
    g(&dir, &["config", "user.name", "Octo Repo"]);
    let (name, _email) = commit_identity(&dir).await.unwrap();
    assert_eq!(name.as_deref(), Some("Octo Repo"));
    // Not a repository (any more): an error, as `origin_url` gives one.
    let outside = tmp.path().join("not-a-repository");
    std::fs::create_dir_all(&outside).unwrap();
    assert!(commit_identity(&outside).await.is_err());
}
