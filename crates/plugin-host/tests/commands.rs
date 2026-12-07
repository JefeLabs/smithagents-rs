//! Command-line programs: finding them on an injected search path, checking
//! their version, installing them through a fake `mise`, using one as a
//! secret source, running one with its secrets, and a secrets provider's
//! answer. Every executable here is a shell script the test writes into a
//! temporary directory; nothing installed on the machine is found or run
//! (beyond `sh`, `env`, `head`, `tr`, `sleep` and `yes`, which the scripts
//! call). Each test that sets an environment variable uses a name no other
//! test reads or writes.
#![cfg(unix)]

mod common;

use std::collections::HashMap;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use smithagents_plugin_host::ActionOutput;
use smithagents_plugin_host::{
    secret_from_argv, CommandFinder, CommandOverride, CommandRun, CommandRunError, CommandState,
    InstallError, MissingReason, OverrideTo, ProviderAnswer, Secret, SecretSource, StaticSecrets,
    MISE_INSTALL_URL,
};
use smithagents_plugin_protocol::{CommandDecl, PluginId, MAX_PAGE_BYTES};
use tempfile::TempDir;

use common::stand_in::{names_in, release_of, served_mise, Reply, StandIn};
use smithagents_core::plugin::InstallItem;
use smithagents_plugin_host::{MiseInstallError, MiseInstaller, MISE_PLACE, MISE_VERSION};

fn set_mode(path: &Path, mode: u32) {
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
}

/// Writes an executable shell script `name` into `dir`.
fn script(dir: &Path, name: &str, body: &str) -> PathBuf {
    let path = dir.join(name);
    fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
    set_mode(&path, 0o755);
    path
}

/// A fake `gh` that appends its arguments to `<dir>/gh.log` and prints `out`.
fn fake_gh(dir: &Path, out: &str) -> PathBuf {
    let log = dir.join("gh.log");
    script(
        dir,
        "gh",
        &format!("echo \"$*\" >> '{}'\nprintf '{out}'", log.display()),
    )
}

/// Every invocation the fake `gh` logged, one argument string per run.
fn gh_runs(dir: &Path) -> Vec<String> {
    fs::read_to_string(dir.join("gh.log"))
        .map(|s| s.lines().map(str::to_owned).collect())
        .unwrap_or_default()
}

/// A command as a manifest declares it. `CommandDecl` can gain fields, so it is
/// read here, as a manifest is, and not written out.
fn decl(name: &str, min_version: Option<&str>, install: &[(&str, &str)]) -> CommandDecl {
    let install: HashMap<&str, &str> = install.iter().copied().collect();
    serde_json::from_value(serde_json::json!({
        "name": name,
        "label": "GitHub CLI",
        "min_version": min_version,
        "install_url": "https://cli.github.com",
        "install": install,
    }))
    .unwrap()
}

fn finder(dir: &TempDir) -> CommandFinder {
    CommandFinder::new(vec![dir.path().to_path_buf()])
}

// ---------------------------------------------------------------- finding

#[test]
fn a_command_is_found_only_in_the_listed_directories_first_match_first() {
    let (a, b) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    let in_b = script(b.path(), "gh", "exit 0");

    let both = CommandFinder::new(vec![a.path().into(), b.path().into()]);
    assert_eq!(both.find("gh"), Some(in_b));
    assert_eq!(finder(&a).find("gh"), None);

    let in_a = script(a.path(), "gh", "exit 0");
    assert_eq!(both.find("gh"), Some(in_a));
}

#[test]
fn a_name_that_is_not_a_bare_executable_name_is_never_resolved() {
    let dir = TempDir::new().unwrap();
    fs::create_dir(dir.path().join("sub")).unwrap();
    script(&dir.path().join("sub"), "gh", "exit 0");
    script(dir.path(), "GH", "exit 0");
    script(dir.path(), "gh.exe", "exit 0");
    let f = finder(&dir);
    for name in ["sub/gh", "../gh", "/bin/sh", "", "GH", "gh.exe", ".", ".."] {
        assert_eq!(f.find(name), None, "{name:?}");
    }
}

#[test]
fn only_a_regular_executable_file_not_writable_by_others_counts() {
    let dir = TempDir::new().unwrap();
    let f = finder(&dir);

    let plain = dir.path().join("plain");
    fs::write(&plain, "#!/bin/sh\n").unwrap();
    set_mode(&plain, 0o644);
    assert_eq!(f.find("plain"), None, "not executable");

    fs::create_dir(dir.path().join("folder")).unwrap();
    assert_eq!(f.find("folder"), None, "a directory");

    let open = script(dir.path(), "open", "exit 0");
    set_mode(&open, 0o777);
    assert_eq!(f.find("open"), None, "writable by others");

    std::os::unix::fs::symlink(dir.path().join("nowhere"), dir.path().join("dangling")).unwrap();
    assert_eq!(f.find("dangling"), None, "a broken link");

    // A link to an executable is found under the link's own name: shims
    // such as mise's decide what to run from the name they were called by.
    let target = script(dir.path(), "real", "exit 0");
    let link = dir.path().join("shim");
    std::os::unix::fs::symlink(&target, &link).unwrap();
    assert_eq!(f.find("shim"), Some(link));
}

#[test]
fn relative_directories_are_never_searched() {
    let dir = TempDir::new().unwrap();
    let f = CommandFinder::new(vec![
        PathBuf::from("."),
        PathBuf::from(""),
        PathBuf::from("bin"),
        dir.path().into(),
    ]);
    assert_eq!(f.dirs(), [dir.path().to_path_buf()]);
}

// ---------------------------------------------------------------- checking

#[tokio::test]
async fn a_missing_command_is_missing() {
    let dir = TempDir::new().unwrap();
    assert_eq!(
        finder(&dir).check(&decl("gh", Some("2.40.0"), &[])).await,
        CommandState::Missing {
            reason: MissingReason::NotFound
        }
    );
}

#[tokio::test]
async fn without_a_min_version_a_found_command_is_ready_and_is_not_run() {
    let dir = TempDir::new().unwrap();
    let path = fake_gh(dir.path(), "gh version 2.41.0\\n");
    assert_eq!(
        finder(&dir).check(&decl("gh", None, &[])).await,
        CommandState::Ready {
            path,
            version: None
        }
    );
    assert_eq!(gh_runs(dir.path()), Vec::<String>::new());
}

#[tokio::test]
async fn the_first_semver_of_the_version_line_is_compared() {
    let dir = TempDir::new().unwrap();
    let path = fake_gh(
        dir.path(),
        "gh version 2.41.0 (2024-01-09)\\nhttps://github.com/cli/cli/releases/tag/v9.9.9\\n",
    );
    assert_eq!(
        finder(&dir).check(&decl("gh", Some("2.40.0"), &[])).await,
        CommandState::Ready {
            path,
            version: Some(semver::Version::new(2, 41, 0))
        }
    );
    assert_eq!(gh_runs(dir.path()), ["--version"]);
}

#[tokio::test]
async fn a_leading_v_is_read_and_an_equal_version_is_enough() {
    let dir = TempDir::new().unwrap();
    fake_gh(dir.path(), "command v2.40.0, built today\\n");
    assert!(matches!(
        finder(&dir).check(&decl("gh", Some("2.40.0"), &[])).await,
        CommandState::Ready { version: Some(v), .. } if v == semver::Version::new(2, 40, 0)
    ));
}

#[tokio::test]
async fn an_older_version_is_too_old() {
    let dir = TempDir::new().unwrap();
    fake_gh(dir.path(), "gh version 2.30.1 (2023-05-01)\\n");
    assert_eq!(
        finder(&dir).check(&decl("gh", Some("2.40.0"), &[])).await,
        CommandState::TooOld {
            found: semver::Version::new(2, 30, 1)
        }
    );
}

#[tokio::test]
async fn a_version_that_cannot_be_read_is_unknown_only_when_a_minimum_is_set() {
    let dir = TempDir::new().unwrap();
    let path = fake_gh(dir.path(), "gh development build\\n");
    let f = finder(&dir);
    assert_eq!(
        f.check(&decl("gh", Some("2.40.0"), &[])).await,
        CommandState::UnknownVersion { path: path.clone() }
    );
    assert_eq!(
        f.check(&decl("gh", None, &[])).await,
        CommandState::Ready {
            path: path.clone(),
            version: None
        }
    );

    // Neither is a version the command failed to print.
    script(dir.path(), "gh", "echo 'gh version 2.41.0'; exit 1");
    assert_eq!(
        f.check(&decl("gh", Some("2.40.0"), &[])).await,
        CommandState::UnknownVersion { path }
    );
}

// ---------------------------------------------------------------- installing

/// A fake `mise` that logs its arguments, one per line, to `<dir>/mise.log`
/// and then runs `then`.
fn fake_mise(dir: &Path, then: &str) {
    let log = dir.join("mise.log");
    script(
        dir,
        "mise",
        &format!(
            "for a in \"$@\"; do echo \"$a\" >> '{}'; done\n{then}",
            log.display()
        ),
    );
}

fn mise_args(dir: &Path) -> Option<String> {
    fs::read_to_string(dir.join("mise.log")).ok()
}

/// What the fake `mise` runs to "install" the fake `gh`.
fn creates_gh(dir: &Path) -> String {
    let gh = dir.join("gh");
    format!(
        "printf '#!/bin/sh\\necho gh version 2.41.0\\n' > '{0}'; chmod 755 '{0}'",
        gh.display()
    )
}

#[tokio::test]
async fn install_runs_mise_use_global_with_the_spec_then_checks_again() {
    let dir = TempDir::new().unwrap();
    fake_mise(dir.path(), &creates_gh(dir.path()));

    let state = finder(&dir)
        .install(&decl(
            "gh",
            Some("2.40.0"),
            &[("mise", "gh"), ("brew", "gh")],
        ))
        .await
        .unwrap();

    assert_eq!(
        mise_args(dir.path()).as_deref(),
        Some("use\n--global\ngh\n")
    );
    assert_eq!(
        state,
        CommandState::Ready {
            path: dir.path().join("gh"),
            version: Some(semver::Version::new(2, 41, 0))
        }
    );
}

#[tokio::test]
async fn the_spec_reaches_mise_as_one_argument() {
    let dir = TempDir::new().unwrap();
    fake_mise(dir.path(), "exit 0");
    let state = finder(&dir)
        .install(&decl("gh", None, &[("mise", "aqua:cli/cli@2.41.0")]))
        .await
        .unwrap();
    assert_eq!(
        mise_args(dir.path()).as_deref(),
        Some("use\n--global\naqua:cli/cli@2.41.0\n")
    );
    // mise succeeded but put nothing on the search path.
    assert_eq!(
        state,
        CommandState::Missing {
            reason: MissingReason::NotFound
        }
    );
}

#[tokio::test]
async fn without_a_valid_mise_spec_nothing_runs() {
    let dir = TempDir::new().unwrap();
    fake_mise(dir.path(), "exit 0");
    let f = finder(&dir);
    for install in [
        vec![("brew", "gh")],
        vec![],
        vec![("mise", "-g")],
        vec![("mise", "")],
    ] {
        assert_eq!(
            f.install(&decl("gh", None, &install)).await,
            Err(InstallError::NoMiseSpec),
            "{install:?}"
        );
    }
    assert_eq!(mise_args(dir.path()), None, "mise ran");
}

#[tokio::test]
async fn without_mise_the_error_names_its_install_page() {
    let dir = TempDir::new().unwrap();
    let err = finder(&dir)
        .install(&decl("gh", None, &[("mise", "gh")]))
        .await
        .unwrap_err();
    assert_eq!(
        err,
        InstallError::MiseMissing {
            install_url: "https://mise.jdx.dev".into()
        }
    );
    assert_eq!(err.to_string(), format!("mise is not installed, and SmithAgents has no mise for this kind of machine ({} {}); see https://mise.jdx.dev", std::env::consts::OS, std::env::consts::ARCH));
    assert_eq!(MISE_INSTALL_URL, "https://mise.jdx.dev");
}

#[tokio::test]
async fn a_failing_install_reports_its_exit_status_and_nothing_it_printed() {
    let dir = TempDir::new().unwrap();
    fake_mise(dir.path(), "echo out-5ecret; echo err-5ecret >&2; exit 3");
    let err = finder(&dir)
        .install(&decl("gh", None, &[("mise", "gh")]))
        .await
        .unwrap_err();
    assert_eq!(err, InstallError::Failed { status: Some(3) });
    for text in [format!("{err:?}"), err.to_string()] {
        assert!(!text.contains("5ecret"), "{text}");
    }
    assert!(err.to_string().contains('3'), "{err}");
}

#[tokio::test(start_paused = true)]
async fn an_install_that_runs_for_ten_minutes_is_stopped() {
    let dir = TempDir::new().unwrap();
    // `exec`, so the process that is killed is the one sleeping.
    fake_mise(dir.path(), "exec sleep 600");
    let started = std::time::Instant::now();
    let virtual_start = tokio::time::Instant::now();

    let err = finder(&dir)
        .install(&decl("gh", None, &[("mise", "gh")]))
        .await
        .unwrap_err();

    assert_eq!(err, InstallError::Timeout);
    // The paused clock moved the ten minutes; the test did not wait them.
    assert!(virtual_start.elapsed() >= Duration::from_secs(600));
    assert!(
        virtual_start.elapsed() < Duration::from_secs(601),
        "{:?}",
        virtual_start.elapsed()
    );
    assert!(
        started.elapsed() < Duration::from_secs(60),
        "{:?}",
        started.elapsed()
    );
}

// ---------------------------------------------------------------- fix round 1

/// Whether `pid` is still a live process (a zombie counts as gone).
fn alive(pid: &str) -> bool {
    let out = std::process::Command::new("ps")
        .args(["-o", "stat=", "-p", pid.trim()])
        .output()
        .unwrap();
    let stat = String::from_utf8_lossy(&out.stdout);
    let stat = stat.trim();
    !stat.is_empty() && !stat.starts_with('Z')
}

/// Waits on a blocking thread (so a paused clock stays still) until every
/// file in `paths` exists.
async fn files_appear(paths: Vec<PathBuf>) {
    let found = tokio::task::spawn_blocking(move || {
        for _ in 0..2000 {
            if paths.iter().all(|p| p.exists()) {
                return true;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        false
    })
    .await
    .unwrap();
    assert!(found, "gave up waiting for the files");
}

/// The variable names in an `env` dump.
fn env_names(path: &Path) -> Vec<String> {
    fs::read_to_string(path)
        .unwrap_or_else(|e| panic!("{}: {e}", path.display()))
        .lines()
        .filter_map(|l| l.split_once('=').map(|(k, _)| k.to_string()))
        .collect()
}

// J1: no SMITHAGENTS_* variable reaches a program the daemon runs.
#[tokio::test]
async fn no_smithagents_variable_reaches_a_command_or_mise() {
    std::env::set_var("SMITHAGENTS_SECRET_ENV_LEAK__TOKEN", "leak-5ecret");
    std::env::set_var("SMITHAGENTS_TEST_OTHER_J1", "other-5ecret");
    let dir = TempDir::new().unwrap();
    let d = dir.path().display();
    script(
        dir.path(),
        "gh",
        &format!(
            "case \"$1\" in\n\
             --version) env > '{d}/gh-version.env'; echo gh version 2.41.0 ;;\n\
             auth) env > '{d}/gh-auth.env'; echo command-token ;;\n\
             esac"
        ),
    );
    fake_mise(dir.path(), &format!("env > '{d}/mise.env'"));
    let f = finder(&dir);

    f.check(&decl("gh", Some("2.40.0"), &[])).await;
    let token = f
        .secret("gh", &["auth".into(), "token".into()])
        .await
        .unwrap()
        .unwrap();
    assert_eq!(token.expose(), "command-token");
    f.install(&decl("gh", None, &[("mise", "gh")]))
        .await
        .unwrap();

    for file in ["gh-version.env", "gh-auth.env", "mise.env"] {
        let names = env_names(&dir.path().join(file));
        assert!(names.iter().any(|n| n == "HOME"), "{file}: no HOME");
        assert!(names.iter().any(|n| n == "PATH"), "{file}: no PATH");
        let leaked: Vec<_> = names
            .iter()
            .filter(|n| n.starts_with("SMITHAGENTS_"))
            .collect();
        assert!(leaked.is_empty(), "{file}: {leaked:?}");
    }
}

// J3: search directories and executables others could have written.
#[test]
fn a_directory_others_can_write_is_not_searched() {
    let root = TempDir::new().unwrap();
    for (name, mode) in [("open", 0o777), ("sticky", 0o1777)] {
        let dir = root.path().join(name);
        fs::create_dir(&dir).unwrap();
        script(&dir, "gh", "exit 0");
        set_mode(&dir, mode);
        assert_eq!(
            CommandFinder::new(vec![dir.clone()]).find("gh"),
            None,
            "{mode:o}"
        );
    }
    // Group-writable is allowed only in the user's private group (`uid == gid`).
    let mine = root.path().join("mine");
    fs::create_dir(&mine).unwrap();
    let gh = script(&mine, "gh", "exit 0");
    set_mode(&mine, 0o775);
    let kept = group_writable_is_kept(&mine).then(|| gh.clone());
    assert_eq!(CommandFinder::new(vec![mine.clone()]).find("gh"), kept);
    set_mode(&mine, 0o755);
    assert_eq!(CommandFinder::new(vec![mine]).find("gh"), Some(gh));
}

/// Whether a file of the test's own that its group can write is kept: only
/// when the user is not root, its group is this process's own and that
/// group's id is the user's id (taken as the user's private group, as a
/// Linux with private groups gives). On a Mac, whose group is the shared
/// `staff`, it is not.
///
/// The kept branch of the two tests that ask this runs only on a Linux with
/// private groups (uid == gid) and never on a Mac: there only their refused
/// branch runs, and the unit test of the rule holds the kept case.
fn group_writable_is_kept(file: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    let (me, mine) = (
        rustix::process::geteuid().as_raw(),
        rustix::process::getegid().as_raw(),
    );
    me != 0 && fs::metadata(file).unwrap().gid() == mine && mine == me
}

#[test]
fn a_quiet_finder_says_nothing_of_a_folder_it_skips() {
    let logs = logs();
    let root = tempfile::tempdir().unwrap();
    let dir = root.path().join("shared_775_quiet");
    fs::create_dir_all(&dir).unwrap();
    script(&dir, "quiet_engine_tool", "exit 0");
    set_mode(&dir, 0o775);
    if group_writable_is_kept(&dir) {
        return;
    }
    assert_eq!(
        CommandFinder::new(vec![dir.clone()])
            .quiet()
            .find("quiet_engine_tool"),
        None
    );
    let text = String::from_utf8_lossy(&logs.0.lock().unwrap()).into_owned();
    assert!(!text.contains("quiet_engine_tool"), "{text}");
    assert_eq!(
        CommandFinder::new(vec![dir]).find("quiet_engine_tool"),
        None
    );
    let text = String::from_utf8_lossy(&logs.0.lock().unwrap()).into_owned();
    assert!(
        text.contains("quiet_engine_tool"),
        "a finder that is not quiet still warns: {text}"
    );
}

#[test]
fn an_executable_its_group_can_write_is_found_only_in_the_user_s_own_group() {
    let dir = TempDir::new().unwrap();
    let gh = script(dir.path(), "gh", "exit 0");
    set_mode(&gh, 0o775);
    // Refused where the group is shared (a Mac); kept in a group whose id is
    // the user's id, which runs on a Linux with private groups (uid == gid)
    // and never on a Mac. The unit test of the rule holds both cases on
    // every machine.
    let kept = group_writable_is_kept(&gh).then(|| gh.clone());
    assert_eq!(finder(&dir).find("gh"), kept);
    set_mode(&gh, 0o757);
    assert_eq!(finder(&dir).find("gh"), None, "others can write it");
    set_mode(&gh, 0o755);
    assert_eq!(finder(&dir).find("gh"), Some(gh));
}

// Where Claude Code's installers put it

/// A stand-in `claude` at `path`: `--version` prints Claude Code's line and
/// appends `version` to `<dir of path>/claude.runs`. Never the real program.
fn claude_at(path: &Path) -> PathBuf {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let runs = path.parent().unwrap().join("claude.runs");
    fs::write(
        path,
        format!(
            "#!/bin/sh\necho version >> '{}'\necho '2.1.332 (Claude Code)'\n",
            runs.display()
        ),
    )
    .unwrap();
    set_mode(path, 0o755);
    path.to_owned()
}

/// Claude Code's command, through the file's own `decl` helper.
fn claude_decl() -> CommandDecl {
    decl("claude", Some("2.1.331"), &[("mise", "claude")])
}

/// Found by a finder of `bin` alone, and run: Ready at `bin/claude`, version 2.1.332.
async fn found_and_run(bin: &Path, target: &Path) {
    let state = CommandFinder::new(vec![bin.to_path_buf()])
        .check(&claude_decl())
        .await;
    assert_eq!(
        state,
        CommandState::Ready {
            path: bin.join("claude"),
            version: Some(semver::Version::new(2, 1, 332))
        },
        "{}",
        bin.display()
    );
    let runs = fs::read_to_string(target.parent().unwrap().join("claude.runs")).unwrap();
    assert_eq!(runs, "version\n", "it ran, once");
}

#[tokio::test]
async fn claude_where_its_installers_put_it_is_found_and_run() {
    let root = TempDir::new().unwrap();
    let r = root.path();
    // Its native installer: ~/.local/bin/claude, a link to a file of its
    // versions folder; every folder 0755.
    let target = claude_at(&r.join("home/.local/share/claude/versions/2.1.332"));
    fs::create_dir_all(r.join("home/.local/bin")).unwrap();
    // The modes that installer gives, whatever the umask of the test's run.
    for folder in [
        "home/.local/bin",
        "home/.local/share/claude/versions",
        "home/.local/share/claude",
    ] {
        set_mode(&r.join(folder), 0o755);
    }
    std::os::unix::fs::symlink(&target, r.join("home/.local/bin/claude")).unwrap();
    found_and_run(&r.join("home/.local/bin"), &target).await;
    // npm's global bin folder on PATH: a relative link to the package's
    // script (`#!/usr/bin/env node` there; a shell stand-in here).
    let target = claude_at(&r.join("npm/lib/node_modules/@anthropic-ai/claude-code/cli.js"));
    fs::create_dir_all(r.join("npm/bin")).unwrap();
    set_mode(&r.join("npm/bin"), 0o755); // a umask of 022
    std::os::unix::fs::symlink(
        "../lib/node_modules/@anthropic-ai/claude-code/cli.js",
        r.join("npm/bin/claude"),
    )
    .unwrap();
    found_and_run(&r.join("npm/bin"), &target).await;
    // Folders laid out as Homebrew's /opt/homebrew/bin and /usr/local/bin, but
    // 0775 in the test's own group: on a shared group (macOS staff) refused
    // until tightened (`chmod g-w`), while private-group Linux keeps it. (The
    // real ones are in `admin`, which the rule keeps on macOS: see the unit
    // test of `dir_mode_ok`.)
    for prefix in ["opt-homebrew", "usr-local"] {
        let target = claude_at(&r.join(format!("{prefix}/Caskroom/claude-code/2.1.332/claude")));
        let bin = r.join(format!("{prefix}/bin"));
        fs::create_dir_all(&bin).unwrap();
        std::os::unix::fs::symlink("../Caskroom/claude-code/2.1.332/claude", bin.join("claude"))
            .unwrap();
        set_mode(&bin, 0o775);
        if group_writable_is_kept(&bin) {
            found_and_run(&bin, &target).await;
        } else {
            let state = CommandFinder::new(vec![bin.clone()])
                .check(&claude_decl())
                .await;
            assert_eq!(
                state,
                CommandState::Missing {
                    reason: MissingReason::NotFound
                }
            );
            set_mode(&bin, 0o755);
            found_and_run(&bin, &target).await;
        }
    }
}

#[tokio::test]
async fn claude_that_npm_installed_under_a_umask_of_002_is_kept_only_in_the_user_s_own_group() {
    let root = TempDir::new().unwrap();
    let r = root.path();
    let target = claude_at(&r.join("npm/lib/node_modules/@anthropic-ai/claude-code/cli.js"));
    set_mode(&target, 0o775);
    let bin = r.join("npm/bin");
    fs::create_dir_all(&bin).unwrap();
    std::os::unix::fs::symlink(
        "../lib/node_modules/@anthropic-ai/claude-code/cli.js",
        bin.join("claude"),
    )
    .unwrap();
    set_mode(&bin, 0o775);
    // The file is this process's own, with its own group. On a Linux with
    // private groups (uid == gid: the group's id is the user's id) it is
    // kept, found and run; that branch never runs on a Mac. Where the group
    // is shared (macOS's `staff`, which every account is in) it is refused,
    // and nothing runs. The unit test of the rule holds the kept case on
    // every machine.
    if group_writable_is_kept(&target) {
        found_and_run(&bin, &target).await;
    } else {
        let state = CommandFinder::new(vec![bin.clone()])
            .check(&claude_decl())
            .await;
        assert_eq!(
            state,
            CommandState::Missing {
                reason: MissingReason::NotFound
            }
        );
        assert!(!target.parent().unwrap().join("claude.runs").exists());
    }
}

// J4: a timeout kills the command's whole process group.
#[tokio::test(start_paused = true)]
async fn a_timed_out_install_leaves_no_process_behind() {
    let dir = TempDir::new().unwrap();
    let (child, me) = (dir.path().join("child.pid"), dir.path().join("mise.pid"));
    fake_mise(
        dir.path(),
        &format!(
            "sleep 600 &\necho $! > '{}'\necho $$ > '{}'\nwait",
            child.display(),
            me.display()
        ),
    );
    let install = {
        let f = finder(&dir);
        tokio::spawn(async move { f.install(&decl("gh", None, &[("mise", "gh")])).await })
    };
    files_appear(vec![child.clone(), me.clone()]).await;
    let (child, me) = (
        fs::read_to_string(child).unwrap(),
        fs::read_to_string(me).unwrap(),
    );
    assert!(alive(&child) && alive(&me));

    assert_eq!(install.await.unwrap(), Err(InstallError::Timeout));

    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    while alive(&child) || alive(&me) {
        assert!(
            std::time::Instant::now() < deadline,
            "left running: mise {me} {}, its child {child} {}",
            alive(&me),
            alive(&child)
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

// J4: at most 64 KiB of output is read.
#[tokio::test]
async fn more_than_64_kib_of_output_is_refused() {
    let dir = TempDir::new().unwrap();
    // 70 000 bytes: "gh version 2.41.0" then filler on the same line.
    script(
        dir.path(),
        "gh",
        "printf 'gh version 2.41.0 '; head -c 70000 /dev/zero | tr '\\0' 'x'; echo",
    );
    assert_eq!(
        finder(&dir).check(&decl("gh", Some("2.40.0"), &[])).await,
        CommandState::UnknownVersion {
            path: dir.path().join("gh")
        }
    );
    let err = finder(&dir)
        .secret("gh", &["auth".into(), "token".into()])
        .await
        .unwrap_err();
    assert_eq!(err, CommandRunError::TooMuchOutput { limit: 64 * 1024 });
    assert_eq!(err.to_string(), "the command printed more than 64 KiB");
    assert!(!format!("{err:?} {err}").contains("xxxx"), "{err}");

    // Exactly 64 KiB is fine.
    script(
        dir.path(),
        "gh",
        "printf 'gh version 2.41.0 '; head -c 65517 /dev/zero | tr '\\0' 'x'; echo",
    );
    assert!(matches!(
        finder(&dir).check(&decl("gh", Some("2.40.0"), &[])).await,
        CommandState::Ready { .. }
    ));
}

// J7: a mise that cannot start is logged with the OS error kind.
#[derive(Clone, Default)]
struct Logs(Arc<std::sync::Mutex<Vec<u8>>>);

impl std::io::Write for Logs {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Everything this test binary logs (global: see the server tests).
fn logs() -> &'static Logs {
    static LOGS: std::sync::OnceLock<Logs> = std::sync::OnceLock::new();
    LOGS.get_or_init(|| {
        let logs = Logs::default();
        let sink = logs.clone();
        let subscriber = tracing_subscriber::fmt()
            .with_writer(move || sink.clone())
            .with_ansi(false)
            .with_max_level(tracing::Level::TRACE)
            .finish();
        tracing::subscriber::set_global_default(subscriber).expect("the only global subscriber");
        logs
    })
}

#[tokio::test]
async fn a_mise_that_cannot_start_is_logged_with_its_error_kind() {
    let logs = logs();
    let dir = TempDir::new().unwrap();
    // Executable, but its interpreter does not exist: exec fails.
    let mise = dir.path().join("mise");
    fs::write(&mise, "#!/nonexistent/smithagents-no-shell\n").unwrap();
    set_mode(&mise, 0o755);

    let err = finder(&dir)
        .install(&decl("gh", None, &[("mise", "gh")]))
        .await
        .unwrap_err();

    assert_eq!(err, InstallError::Failed { status: None });
    let text = String::from_utf8_lossy(&logs.0.lock().unwrap()).into_owned();
    assert!(
        text.contains("mise could not be started") && text.contains("kind=NotFound"),
        "{text}"
    );
}

// ---------------------------------------------------------------- running

/// A run of `args` in `cwd` with the given variables and a 10 s timeout.
fn run_in<'a>(args: &'a [String], cwd: &'a Path, env: &'a [(&'a str, &'a str)]) -> CommandRun<'a> {
    CommandRun {
        args,
        cwd,
        env,
        timeout: Duration::from_secs(10),
    }
}

#[tokio::test]
async fn run_returns_the_first_line_and_runs_in_the_given_directory() {
    let (commands, work) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    script(commands.path(), "here", "pwd; echo second");
    let f = finder(&commands);

    let line = f.run("here", run_in(&[], work.path(), &[])).await;

    let want = fs::canonicalize(work.path()).unwrap();
    assert_eq!(line, Ok(Some(want.display().to_string())));

    // Printing nothing is no line.
    script(commands.path(), "quiet", "exit 0");
    assert_eq!(
        f.run("quiet", run_in(&[], work.path(), &[])).await,
        Ok(None)
    );
}

#[tokio::test]
async fn run_passes_each_argument_as_it_is_without_a_shell() {
    let (commands, work) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    script(commands.path(), "args", "printf '%s|' \"$@\"; echo");
    let args: Vec<String> = ["a b", "$HOME", "--title=x; rm -rf ~", "*"]
        .map(String::from)
        .to_vec();

    let line = finder(&commands)
        .run("args", run_in(&args, work.path(), &[]))
        .await;

    assert_eq!(
        line.as_ref().map(|l| l.as_deref()),
        Ok(Some("a b|$HOME|--title=x; rm -rf ~|*|"))
    );
}

#[tokio::test]
async fn run_refuses_a_directory_that_is_not_absolute() {
    let commands = TempDir::new().unwrap();
    let ran = commands.path().join("ran");
    script(
        commands.path(),
        "mark",
        &format!("touch '{}'", ran.display()),
    );
    let f = finder(&commands);

    for cwd in ["", ".", "work", "./work", "../work"] {
        assert_eq!(
            f.run("mark", run_in(&[], Path::new(cwd), &[])).await,
            Err(CommandRunError::NotStarted),
            "{cwd:?}"
        );
    }
    assert!(!ran.exists(), "the command ran");
}

/// An environment variable set for one test's length, under a name no
/// other test uses.
struct EnvVar(&'static str);

impl EnvVar {
    fn set(name: &'static str, value: &str) -> EnvVar {
        std::env::set_var(name, value);
        EnvVar(name)
    }
}

impl Drop for EnvVar {
    fn drop(&mut self) {
        std::env::remove_var(self.0);
    }
}

// Review Focus 3: a command the daemon runs never sees a `SMITHAGENTS_*`
// variable, neither the daemon's own nor one a caller passes.
#[tokio::test]
async fn run_strips_smithagents_variables_and_passes_the_given_ones() {
    let _secret = EnvVar::set(
        "SMITHAGENTS_SECRET_COMMAND_RUN_TEST_Q7__LEAK",
        "LEAK-secret",
    );
    let (commands, work) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    let out = work.path().join("env.txt");
    script(
        commands.path(),
        "dump",
        &format!("env > '{}'", out.display()),
    );
    let given = [
        ("GH_PROMPT_DISABLED", "1"),
        ("SMITHAGENTS_GIVEN_RUN_TEST", "LEAK-given"),
    ];

    finder(&commands)
        .run("dump", run_in(&[], work.path(), &given))
        .await
        .unwrap();

    let text = fs::read_to_string(&out).unwrap();
    assert!(text.lines().any(|l| l == "GH_PROMPT_DISABLED=1"), "{text}");
    assert!(text.lines().any(|l| l.starts_with("PATH=")), "{text}");
    let leaked: Vec<_> = text
        .lines()
        .filter(|l| l.starts_with("SMITHAGENTS_"))
        .collect();
    assert!(leaked.is_empty(), "{leaked:?}");
    assert!(!text.contains("LEAK"), "{text}");
}

#[tokio::test]
async fn run_errors_carry_no_output() {
    let (commands, work) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    script(
        commands.path(),
        "noisy",
        "echo LEAK-out; echo LEAK-err >&2; exit 3",
    );
    let f = finder(&commands);

    let err = f
        .run("noisy", run_in(&[], work.path(), &[]))
        .await
        .unwrap_err();
    assert_eq!(err, CommandRunError::Failed { status: Some(3) });
    for text in [format!("{err:?}"), err.to_string()] {
        assert!(!text.contains("LEAK"), "{text}");
    }
    assert!(err.to_string().contains("exit status 3"), "{err}");

    // Not found, or not a bare command name: nothing runs.
    for name in ["absent", "../noisy", "/bin/sh", ""] {
        assert_eq!(
            f.run(name, run_in(&[], work.path(), &[])).await,
            Err(CommandRunError::NotFound),
            "{name:?}"
        );
    }

    // A directory that does not exist: the command cannot start there.
    let gone = work.path().join("gone");
    assert_eq!(
        f.run("noisy", run_in(&[], &gone, &[])).await,
        Err(CommandRunError::NotStarted)
    );

    // More than 64 KiB of output.
    script(
        commands.path(),
        "big",
        "head -c 70000 /dev/zero | tr '\\0' 'x'; echo",
    );
    let err = f
        .run("big", run_in(&[], work.path(), &[]))
        .await
        .unwrap_err();
    assert_eq!(err, CommandRunError::TooMuchOutput { limit: 64 * 1024 });
    assert!(!format!("{err:?} {err}").contains("xxxx"), "{err}");

    // Too slow.
    script(commands.path(), "slow", "sleep 5");
    let started = std::time::Instant::now();
    let slow = CommandRun {
        timeout: Duration::from_millis(100),
        ..run_in(&[], work.path(), &[])
    };
    assert_eq!(f.run("slow", slow).await, Err(CommandRunError::Timeout));
    assert!(
        started.elapsed() < Duration::from_secs(4),
        "{:?}",
        started.elapsed()
    );
}

// ---------------------------------------------------------------- a secret's command

/// What an `env` dump at `path`, written in `round`, must hold: `PATH` and
/// `HOME`, no name that starts with `SMITHAGENTS_` and no `race-5ecret`, and
/// `GIVEN_A1=yes` exactly when the command was `given` it.
fn assert_clean(path: &Path, round: usize, given: bool) {
    let text = fs::read_to_string(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let names: Vec<&str> = text
        .lines()
        .filter_map(|l| l.split_once('=').map(|(k, _)| k))
        .collect();
    assert!(
        names.contains(&"PATH") && names.contains(&"HOME"),
        "round {round}: {names:?}"
    );
    let leaked: Vec<_> = names
        .iter()
        .filter(|n| n.starts_with("SMITHAGENTS_"))
        .collect();
    assert!(leaked.is_empty(), "round {round}: {leaked:?}");
    assert!(
        !text.contains("race-5ecret"),
        "round {round}: a value reached the command"
    );
    assert_eq!(
        text.lines().any(|l| l == "GIVEN_A1=yes"),
        given,
        "round {round}: GIVEN_A1"
    );
}

/// A thread that sets the two `SMITHAGENTS_*` variables `names` (names of one
/// test only) to `race-5ecret` and removes them, until it is dropped: then it
/// is stopped and joined, also when an assertion fails first, so it never
/// spins on the environment's lock for the rest of the test binary. Each pass
/// removes both before it looks at `stop`.
struct Setter {
    stop: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Setter {
    fn start(names: [&'static str; 2]) -> Setter {
        assert!(names.iter().all(|n| n.starts_with("SMITHAGENTS_")));
        let stop = Arc::new(AtomicBool::new(false));
        let thread = std::thread::spawn({
            let stop = Arc::clone(&stop);
            move || {
                while !stop.load(Ordering::Relaxed) {
                    for name in names {
                        std::env::set_var(name, "race-5ecret");
                    }
                    for name in names {
                        std::env::remove_var(name);
                    }
                }
            }
        });
        Setter {
            stop,
            thread: Some(thread),
        }
    }
}

impl Drop for Setter {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

// Review Focus 2; the design's "while another thread sets one".
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_command_never_sees_a_smithagents_variable_while_another_thread_sets_one() {
    let setter = Setter::start([
        "SMITHAGENTS_SECRET_RACE_A1__TOKEN",
        "SMITHAGENTS_TEST_RACE_A1",
    ]);
    let (commands, work) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    let dump = work.path().join("env.txt");
    script(
        commands.path(),
        "dump",
        &format!("env > '{}'; echo dumped", dump.display()),
    );
    let argv = vec![
        "/bin/sh".to_string(),
        "-c".into(),
        format!("env > '{}'; echo dumped", dump.display()),
    ];
    // Each step's dump is removed before it, so a check reads only the dump
    // that step wrote.
    let fresh = || match fs::remove_file(&dump) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => panic!("{e}"),
        _ => {}
    };
    for round in 0..30 {
        let given = [("GIVEN_A1", "yes"), ("SMITHAGENTS_GIVEN_A1", "race-5ecret")];
        fresh();
        finder(&commands)
            .run("dump", run_in(&[], work.path(), &given))
            .await
            .unwrap();
        assert_clean(&dump, round, true);
        fresh();
        assert_eq!(
            secret_from_argv(&argv)
                .await
                .unwrap()
                .map(|s| s.expose().to_owned())
                .as_deref(),
            Some("dumped")
        );
        assert_clean(&dump, round, false);
        fresh();
        assert!(finder(&commands)
            .secret("dump", &[])
            .await
            .unwrap()
            .is_some());
        assert_clean(&dump, round, false);
    }
    drop(setter);
}

/// Removes a variable the test set when dropped, also when an assertion
/// fails first.
struct Unset(&'static str);

impl Drop for Unset {
    fn drop(&mut self) {
        std::env::remove_var(self.0);
    }
}

#[tokio::test]
async fn a_secret_command_gives_its_first_line_and_errors_carry_no_output() {
    // Set for the whole test, by a name no other test uses: one
    // `secret_from_argv` run's environment never holds it.
    const SET_ALL_ALONG: &str = "SMITHAGENTS_TEST_ARGV_S4";
    std::env::set_var(SET_ALL_ALONG, "argv-5ecret");
    let _unset = Unset(SET_ALL_ALONG);
    let logs = logs();
    let dir = TempDir::new().unwrap();
    let sh = |body: &str| vec!["/bin/sh".to_string(), "-c".into(), body.to_string()];
    let line =
        |r: Result<Option<Secret>, CommandRunError>| r.map(|s| s.map(|s| s.expose().to_owned()));
    // The names only: no value of the test's environment is written down.
    let dump = dir.path().join("argv.names");
    let names_only = format!("env | cut -d= -f1 > '{}'; echo dumped", dump.display());
    assert_eq!(
        line(secret_from_argv(&sh(&names_only)).await),
        Ok(Some("dumped".into()))
    );
    let text = fs::read_to_string(&dump).unwrap();
    let names: Vec<&str> = text.lines().collect();
    assert!(names.contains(&"PATH"), "{names:?}");
    assert!(!names.contains(&SET_ALL_ALONG), "{names:?}");
    assert_eq!(
        line(secret_from_argv(&sh("printf '  cmd-5ecret  \\nsecond\\n'")).await),
        Ok(Some("cmd-5ecret".into()))
    );
    assert_eq!(line(secret_from_argv(&sh("exit 0")).await), Ok(None));
    assert_eq!(
        line(secret_from_argv(&sh("echo out-5ecret; echo err-5ecret >&2; exit 3")).await),
        Err(CommandRunError::Failed { status: Some(3) })
    );
    assert_eq!(
        line(secret_from_argv(&sh("head -c 70000 /dev/zero | tr '\\0' x")).await),
        Err(CommandRunError::TooMuchOutput { limit: 64 * 1024 })
    );
    assert_eq!(
        line(secret_from_argv(&["/nonexistent/smithagents-no-such-program".into()]).await),
        Err(CommandRunError::NotStarted)
    );
    // Logged with the error's kind only: the program is the file's text.
    let text = String::from_utf8_lossy(&logs.0.lock().unwrap()).into_owned();
    assert!(
        text.lines()
            .any(|l| l.contains("a command could not be started")
                && l.contains("kind=NotFound")
                && !l.contains("command=")),
        "{text}"
    );
    assert!(!text.contains("smithagents-no-such-program"), "{text}");
    assert_eq!(
        line(secret_from_argv(&[]).await),
        Err(CommandRunError::NotStarted)
    );
    // Without a shell, `$HOME;` reaches the program as it is.
    assert_eq!(
        line(secret_from_argv(&["echo".into(), "$HOME;".into(), "x".into()]).await),
        Ok(Some("$HOME; x".into()))
    );
    script(dir.path(), "gh", "echo gh-5ecret");
    assert!(finder(&dir)
        .secret("gh", &["auth".into(), "token".into()])
        .await
        .unwrap()
        .is_some());
    assert_eq!(
        finder(&dir).secret("absent", &[]).await.unwrap_err(),
        CommandRunError::NotFound
    );
    let secret = finder(&dir).secret("gh", &[]).await.unwrap().unwrap();
    assert_eq!(format!("{secret:?}"), "Secret(..)");
}

// ---------------------------------------------------------------- a command's secrets

/// Removes `path` when it is there, so a check reads only what the next step
/// wrote.
fn fresh(path: &Path) {
    match fs::remove_file(path) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => panic!("{e}"),
        _ => {}
    }
}

/// The lines of an `env` dump that set `name`.
fn lines_of(dump: &str, name: &str) -> Vec<String> {
    let prefix = format!("{name}=");
    dump.lines()
        .filter(|l| l.starts_with(&prefix))
        .map(str::to_owned)
        .collect()
}

/// What an `env` dump at `path`, written in `round` by a command given the
/// declared layer, must hold: `PATH` and `HOME`; no `SMITHAGENTS_*` name and
/// no value of one (`sneaky-5ecret`, `race-5ecret`); and `FAKE_VAULT_CONFIG`
/// once, set to `config`. A message shows names, or the one variable the test
/// gave: the dump is the test process's environment, values included.
fn assert_given(path: &Path, round: usize, config: &str) {
    let text = fs::read_to_string(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let names: Vec<&str> = text
        .lines()
        .filter_map(|l| l.split_once('=').map(|(k, _)| k))
        .collect();
    assert!(
        names.contains(&"PATH") && names.contains(&"HOME"),
        "round {round}: {names:?}"
    );
    let leaked: Vec<_> = names
        .iter()
        .filter(|n| n.starts_with("SMITHAGENTS_"))
        .collect();
    assert!(leaked.is_empty(), "round {round}: {leaked:?}");
    for value in ["sneaky-5ecret", "race-5ecret"] {
        assert!(
            !text.contains(value),
            "round {round}: {value} reached the command"
        );
    }
    assert_eq!(
        lines_of(&text, "FAKE_VAULT_CONFIG"),
        [format!("FAKE_VAULT_CONFIG={config}")],
        "round {round}"
    );
}

// Review Focus 2; the design's "while another thread sets one", for a command
// given secrets and for a provider's command.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_command_given_secrets_sees_them_and_never_a_smithagents_variable() {
    let setter = Setter::start([
        "SMITHAGENTS_SECRET_RACE_B2__TOKEN",
        "SMITHAGENTS_TEST_RACE_B2",
    ]);
    let (commands, work) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    let (dump, args) = (work.path().join("env.txt"), work.path().join("args.txt"));
    script(
        commands.path(),
        "dump",
        &format!("env > '{}'; echo dumped", dump.display()),
    );
    script(
        commands.path(),
        "dump-one",
        &format!(
            "printf '%s\\n' \"$@\" > '{}'; env > '{}'; echo dumped",
            args.display(),
            dump.display()
        ),
    );
    // `SMITHAGENTS_SNEAKY` is a name the manifest refuses, given on purpose:
    // the environment is built the same whatever its caller.
    let declared = vec![
        ("FAKE_VAULT_CONFIG".to_string(), Secret::new("cfg-5ecret")),
        (
            "SMITHAGENTS_SNEAKY".to_string(),
            Secret::new("sneaky-5ecret"),
        ),
    ];
    let own = [("FAKE_VAULT_CONFIG", "own-wins")];
    let reference = ["get".to_string(), "team/x".to_string()];
    let f = finder(&commands);
    for round in 0..30 {
        fresh(&dump);
        assert_eq!(
            f.run_with_secrets("dump", run_in(&[], work.path(), &[]), &declared)
                .await,
            Ok(Some("dumped".to_string())),
            "round {round}"
        );
        assert_given(&dump, round, "cfg-5ecret");
        fresh(&dump);
        assert_eq!(
            f.run_with_secrets("dump", run_in(&[], work.path(), &own), &declared)
                .await,
            Ok(Some("dumped".to_string())),
            "round {round}"
        );
        assert_given(&dump, round, "own-wins");
        fresh(&dump);
        fresh(&args);
        let answer = f
            .run_provider("dump-one", run_in(&reference, work.path(), &[]), &declared)
            .await;
        assert!(
            matches!(&answer, Ok(ProviderAnswer::Value(v)) if v.expose() == "dumped"),
            "round {round}: {answer:?}"
        );
        assert_given(&dump, round, "cfg-5ecret");
        // Its arguments are the run's and nothing else: the value is never
        // one of them.
        assert_eq!(
            fs::read_to_string(&args).unwrap(),
            "get\nteam/x\n",
            "round {round}"
        );
    }
    drop(setter);
}

// A declared variable replaces the daemon's of the same name (the plugin's
// secret, not the daemon's variable), and what the run itself sets wins over
// both: a manifest cannot override one of the feedback plugin's fixed
// variables (`GH_FORCE_TTY`, set to empty there).
#[tokio::test]
async fn a_declared_variable_replaces_the_daemon_s_and_the_run_s_own_wins() {
    struct RestoreEnv {
        name: &'static str,
        prev: Option<std::ffi::OsString>,
    }
    impl RestoreEnv {
        fn set(name: &'static str, value: &str) -> Self {
            let prev = std::env::var_os(name);
            std::env::set_var(name, value);
            Self { name, prev }
        }
    }
    impl Drop for RestoreEnv {
        fn drop(&mut self) {
            match &self.prev {
                Some(v) => std::env::set_var(self.name, v),
                None => std::env::remove_var(self.name),
            }
        }
    }

    let _daemon_allowed = RestoreEnv::set("XDG_STATE_HOME", "/daemon-state");
    let _daemon_ambient = EnvVar::set("A2_DECLARED_OVER_DAEMON_D4", "daemon-secret");
    let (commands, work) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    let dump = work.path().join("env.txt");
    script(
        commands.path(),
        "dump",
        &format!("env > '{}'; echo dumped", dump.display()),
    );
    let declared = vec![
        ("XDG_STATE_HOME".to_string(), Secret::new("/declared-state")),
        (
            "A2_DECLARED_OVER_DAEMON_D4".to_string(),
            Secret::new("declared-5ecret"),
        ),
        ("GH_FORCE_TTY".to_string(), Secret::new("tty-5ecret")),
    ];
    let own = [("GH_FORCE_TTY", "")];
    let layered = || {
        let text = fs::read_to_string(&dump).unwrap();
        assert_eq!(
            lines_of(&text, "XDG_STATE_HOME"),
            ["XDG_STATE_HOME=/declared-state"]
        );
        assert_eq!(
            lines_of(&text, "A2_DECLARED_OVER_DAEMON_D4"),
            ["A2_DECLARED_OVER_DAEMON_D4=declared-5ecret"]
        );
        assert_eq!(lines_of(&text, "GH_FORCE_TTY"), ["GH_FORCE_TTY="]);
        assert!(
            !text.contains("tty-5ecret"),
            "the declared GH_FORCE_TTY won"
        );
    };
    let f = finder(&commands);

    assert_eq!(
        f.run_with_secrets("dump", run_in(&[], work.path(), &own), &declared)
            .await,
        Ok(Some("dumped".to_string()))
    );
    layered();
    // A provider's command is given its environment the same way.
    fresh(&dump);
    let answer = f
        .run_provider("dump", run_in(&[], work.path(), &own), &declared)
        .await;
    assert!(
        matches!(&answer, Ok(ProviderAnswer::Value(_))),
        "{answer:?}"
    );
    layered();
    // Without a declared layer the daemon's allowlisted variable is inherited,
    // while non-allowlisted ambient variables are dropped.
    fresh(&dump);
    f.run("dump", run_in(&[], work.path(), &[])).await.unwrap();
    let text = fs::read_to_string(&dump).unwrap();
    assert_eq!(
        lines_of(&text, "XDG_STATE_HOME"),
        ["XDG_STATE_HOME=/daemon-state"]
    );
    assert!(
        lines_of(&text, "A2_DECLARED_OVER_DAEMON_D4").is_empty(),
        "non-allowlisted ambient variable reached the command: {text}"
    );
}

// The design: a command is given its variables "except to read its version
// or to install it".
#[tokio::test]
async fn a_version_check_and_an_install_run_without_the_command_s_secrets() {
    let dir = TempDir::new().unwrap();
    let d = dir.path().display();
    script(
        dir.path(),
        "acme-cli",
        &format!(
            "case \"$1\" in\n\
             --version) env > '{d}/version.env'; echo acme-cli 1.2.0 ;;\n\
             *) env > '{d}/run.env'; echo ran ;;\n\
             esac"
        ),
    );
    fake_mise(dir.path(), &format!("env > '{d}/mise.env'"));
    let decl: CommandDecl = serde_json::from_value(serde_json::json!({
        "name": "acme-cli",
        "label": "Acme CLI",
        "min_version": "1.0.0",
        "install": { "mise": "acme-cli" },
        "env": { "ACME_CONFIG_C3": "config" },
    }))
    .unwrap();
    let source = StaticSecrets(HashMap::from([(
        ("acme-plug".to_string(), "config".to_string()),
        "acme-5ecret".to_string(),
    )]));
    let plugin: PluginId = "acme-plug".parse().unwrap();
    let secrets = source.command_env(&plugin, &decl).await.unwrap();
    let f = finder(&dir);
    let dumped = |file: &str| fs::read_to_string(dir.path().join(file)).unwrap();
    let without = |file: &str| {
        let text = dumped(file);
        assert_eq!(
            lines_of(&text, "ACME_CONFIG_C3"),
            Vec::<String>::new(),
            "{file}"
        );
        assert!(!text.contains("acme-5ecret"), "{file}");
    };

    assert!(matches!(
        f.check(&decl).await,
        CommandState::Ready {
            version: Some(_),
            ..
        }
    ));
    without("version.env");
    fresh(&dir.path().join("version.env"));
    // An install runs mise, then checks the command again.
    assert!(matches!(
        f.install(&decl).await,
        Ok(CommandState::Ready { .. })
    ));
    without("mise.env");
    without("version.env");
    // Any other run of the command is given them.
    assert_eq!(
        f.run_with_secrets("acme-cli", run_in(&[], dir.path(), &[]), &secrets)
            .await,
        Ok(Some("ran".to_string()))
    );
    assert_eq!(
        lines_of(&dumped("run.env"), "ACME_CONFIG_C3"),
        ["ACME_CONFIG_C3=acme-5ecret"]
    );
}

// A run for its exit status alone (a sign-in check): neither stream is read,
// so more than 64 KiB on each is no error, and nothing it printed is kept.
#[tokio::test]
async fn a_status_run_reads_neither_stream_and_answers_its_exit_status() {
    let (commands, work) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    let dump = work.path().join("env.txt");
    script(
        commands.path(),
        "loud",
        &format!(
            "env > '{}'\n\
             i=0; while [ $i -lt 2000 ]; do echo LEAK-out-0123456789abcdef0123456789; \
             echo LEAK-err-0123456789abcdef0123456789 >&2; i=$((i+1)); done\n\
             exit \"${{1:-0}}\"",
            dump.display()
        ),
    );
    let f = finder(&commands);
    let given = [("LOUD_GIVEN_S1".to_string(), Secret::new("loud-5ecret"))];

    assert_eq!(
        f.run_status("loud", run_in(&[], work.path(), &[]), &given)
            .await,
        Ok(())
    );
    let text = fs::read_to_string(&dump).unwrap();
    assert_eq!(
        lines_of(&text, "LOUD_GIVEN_S1"),
        ["LOUD_GIVEN_S1=loud-5ecret"]
    );

    let six = ["6".to_string()];
    let err = f
        .run_status("loud", run_in(&six, work.path(), &[]), &given)
        .await
        .unwrap_err();
    assert_eq!(err, CommandRunError::Failed { status: Some(6) });
    assert!(!format!("{err:?} {err}").contains("LEAK"), "{err}");
    assert_eq!(
        f.run_status("absent", run_in(&[], work.path(), &[]), &[])
            .await,
        Err(CommandRunError::NotFound)
    );
}

// ---------------------------------------------------------------- a provider's answer

/// A provider's answer as text: `Value(<the value>)`, another answer's name,
/// or `Err(<the error>)`.
fn shown(answer: Result<ProviderAnswer, CommandRunError>) -> String {
    match answer {
        Ok(ProviderAnswer::Value(value)) => format!("Value({})", value.expose()),
        Ok(other) => format!("{other:?}"),
        Err(e) => format!("Err({e:?})"),
    }
}

/// `name get team/x` run as a provider's command in `cwd`, with a time limit
/// of 60 s (no case here is meant to reach it), shown.
async fn provider(f: &CommandFinder, name: &str, cwd: &Path) -> String {
    let reference = ["get".to_string(), "team/x".to_string()];
    let run = CommandRun {
        timeout: Duration::from_secs(60),
        ..run_in(&reference, cwd, &[])
    };
    shown(f.run_provider(name, run, &[]).await)
}

// Decision 5: the output is split into lines at each `\n`, each line is
// trimmed of ASCII white space, and empty lines are ignored; exactly one line
// is the value. What is not UTF-8 or holds a NUL is no value.
#[tokio::test]
async fn a_provider_s_answer_is_one_line_or_why_not() {
    let (commands, work) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    let f = finder(&commands);
    let x = |n: usize| "x".repeat(n);
    let cases: Vec<(&str, String)> = vec![
        // The brief's.
        ("printf 'vault-5ecret\\n'", "Value(vault-5ecret)".into()),
        (
            "printf '\\n  vault-5ecret  \\n\\n'",
            "Value(vault-5ecret)".into(),
        ),
        ("exit 0", "Nothing".into()),
        ("printf 'a\\nb\\n'", "MoreThanOneLine".into()),
        // However the one line ends.
        ("printf 'vault-5ecret'", "Value(vault-5ecret)".into()),
        ("printf 'vault-5ecret\\r\\n'", "Value(vault-5ecret)".into()),
        // A line that is empty, or white space only, is no line: first,
        // second or alone.
        (
            "printf '\\n\\nvault-5ecret\\n'",
            "Value(vault-5ecret)".into(),
        ),
        ("printf 'vault-5ecret\\n\\n'", "Value(vault-5ecret)".into()),
        (
            "printf 'vault-5ecret\\n \\t \\r\\n'",
            "Value(vault-5ecret)".into(),
        ),
        ("printf '   \\n'", "Nothing".into()),
        ("printf '\\n\\r\\n\\t\\n'", "Nothing".into()),
        ("printf ' a \\n b \\n'", "MoreThanOneLine".into()),
        // Inside the line nothing changes, and only ASCII white space is
        // trimmed: a no-break space (C2 A0) is kept.
        (
            "printf 'va ult\\t5ecret \\n'",
            "Value(va ult\t5ecret)".into(),
        ),
        ("printf 'a\\rb\\n'", "Value(a\rb)".into()),
        (
            "printf '\\302\\240vault-5ecret\\n'",
            "Value(\u{a0}vault-5ecret)".into(),
        ),
        // Not text: no value can be made of it as it is.
        ("printf 'vault-\\377-5ecret\\n'", "NotText".into()),
        ("printf 'vault-\\000-5ecret\\n'", "NotText".into()),
        ("printf 'a\\n\\377\\n'", "NotText".into()),
        // At most 64 KiB is read: one line of 65 535 bytes and its line
        // break is a value, one byte more is too much.
        (
            "head -c 65535 /dev/zero | tr '\\0' x; echo",
            format!("Value({})", x(65_535)),
        ),
        (
            "head -c 65536 /dev/zero | tr '\\0' x; echo",
            "Err(TooMuchOutput { limit: 65536 })".into(),
        ),
        (
            "head -c 70000 /dev/zero | tr '\\0' x",
            "Err(TooMuchOutput { limit: 65536 })".into(),
        ),
        // A failure is its exit status, and nothing it printed.
        (
            "echo out-5ecret; echo err-5ecret >&2; exit 4",
            "Err(Failed { status: Some(4) })".into(),
        ),
        ("kill -9 $$", "Err(Failed { status: None })".into()),
    ];
    for (n, (body, want)) in cases.iter().enumerate() {
        let name = format!("vault-{n}");
        script(commands.path(), &name, body);
        let got = provider(&f, &name, work.path()).await;
        assert!(
            got == *want,
            "{body}: {}",
            got.chars().take(80).collect::<String>()
        );
    }
    let failed = CommandRunError::Failed { status: Some(4) };
    assert_eq!(failed.to_string(), "the command failed (exit status 4)");
    assert_eq!(provider(&f, "absent", work.path()).await, "Err(NotFound)");

    // `Debug` shows no value.
    let value = ProviderAnswer::Value(Secret::new("v-5ecret"));
    assert_eq!(format!("{value:?}"), "Value(Secret(..))");
    assert!(!format!("{value:#?}").contains("5ecret"));
}

/// On a failure of the test, kills what is left of the process group led by
/// the first of `pids` (a run's command leads a group of its own), so a
/// failed assertion leaves nothing running. The group is signalled only while
/// one of `pids`, processes this test's scripts started, is alive.
struct StopOnFailure(Vec<String>);

impl Drop for StopOnFailure {
    fn drop(&mut self) {
        if !std::thread::panicking() || !self.0.iter().any(|pid| alive(pid)) {
            return;
        }
        let leader = self.0[0].trim().parse().ok();
        if let Some(leader) = leader.and_then(rustix::process::Pid::from_raw) {
            let _ = rustix::process::kill_process_group(leader, rustix::process::Signal::KILL);
        }
    }
}

/// Waits, for at most 10 s on the real clock, until none of `pids` is alive.
fn until_gone(pids: &[String]) {
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    while pids.iter().any(|pid| alive(pid)) {
        assert!(
            std::time::Instant::now() < deadline,
            "left running: {pids:?}"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Waits on a blocking thread (so a paused clock stays still) until each of
/// `paths` holds a whole line, a pid and its line break; answers the pids.
async fn pids_in(paths: Vec<PathBuf>) -> Vec<String> {
    tokio::task::spawn_blocking(move || {
        for _ in 0..2000 {
            let lines: Vec<String> = paths
                .iter()
                .filter_map(|p| fs::read_to_string(p).ok())
                .filter(|text| text.ends_with('\n'))
                .map(|text| text.trim().to_owned())
                .collect();
            if lines.len() == paths.len() {
                return lines;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("gave up waiting for the pids");
    })
    .await
    .unwrap()
}

// The bound holds while reading: a command that prints without end is stopped
// at 64 KiB and one byte, long before its time limit, and killed with its
// group.
#[tokio::test]
async fn a_provider_s_command_that_prints_without_end_is_stopped_at_64_kib() {
    let (commands, work) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    let pid = work.path().join("vault.pid");
    script(
        commands.path(),
        "vault",
        &format!("echo $$ > '{}'; exec yes vault-5ecret", pid.display()),
    );
    let answer = provider(&finder(&commands), "vault", work.path()).await;
    let pids = vec![fs::read_to_string(&pid).unwrap().trim().to_owned()];
    let _stop = StopOnFailure(pids.clone());
    assert_eq!(answer, "Err(TooMuchOutput { limit: 65536 })");
    until_gone(&pids);
}

// Review Focus 3: past its time limit, the provider's command and all it
// started are killed. The paused clock moves the second only once the test
// has seen both processes run: the test waits for none of it.
#[tokio::test(start_paused = true)]
async fn a_provider_s_command_past_its_time_limit_is_stopped_with_its_group() {
    let (commands, work) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    let (me, child) = (work.path().join("vault.pid"), work.path().join("child.pid"));
    script(
        commands.path(),
        "vault",
        &format!(
            "echo $$ > '{}'\nsleep 600 &\necho $! > '{}'\nwait",
            me.display(),
            child.display()
        ),
    );
    let answer = {
        let (f, work) = (finder(&commands), work.path().to_path_buf());
        tokio::spawn(async move {
            let run = CommandRun {
                args: &[],
                cwd: &work,
                env: &[],
                timeout: Duration::from_secs(1),
            };
            f.run_provider("vault", run, &[]).await
        })
    };
    let pids = pids_in(vec![me, child]).await;
    let _stop = StopOnFailure(pids.clone());
    assert!(pids.iter().all(|pid| alive(pid)), "{pids:?}");

    assert_eq!(shown(answer.await.unwrap()), "Err(Timeout)");
    until_gone(&pids);
}

// A provider's command gets no standard input, so one that would read a
// password from it finds its end at once and fails, and does not wait for its
// time limit.
#[tokio::test]
async fn a_provider_s_command_has_no_input_to_wait_on() {
    let (commands, work) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    script(
        commands.path(),
        "vault",
        "if [ -t 0 ]; then exit 7; fi\nif read -r line; then exit 8; fi\nexit 9",
    );
    assert_eq!(
        provider(&finder(&commands), "vault", work.path()).await,
        "Err(Failed { status: Some(9) })"
    );
}

// ---------------------------------------------------------------- overrides

fn at(path: &Path) -> CommandOverride {
    CommandOverride {
        flag: "--gh-bin".into(),
        to: OverrideTo::Path(path.to_owned()),
    }
}

#[test]
fn an_overridden_file_is_run_as_given_and_nothing_is_looked_up() {
    let (dir, elsewhere) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    script(dir.path(), "gh", "exit 0"); // in the folders: never used
    let given = script(elsewhere.path(), "my-gh", "exit 0");
    let f = |p: &Path| finder(&dir).with_override("gh", at(p));
    assert_eq!(f(&given).find("gh"), Some(given.clone()));
    assert_eq!(
        f(&given).overridden("gh").map(|o| o.flag.as_str()),
        Some("--gh-bin")
    );
    set_mode(&given, 0o777);
    assert_eq!(
        f(&given).find("gh"),
        Some(given.clone()),
        "no check of who can write it"
    );
    set_mode(&given, 0o644);
    assert_eq!(f(&given).find("gh"), None, "not executable");
    let link = elsewhere.path().join("link");
    std::os::unix::fs::symlink(&given, &link).unwrap();
    set_mode(&given, 0o755);
    assert_eq!(
        f(&link).find("gh"),
        Some(link.clone()),
        "a link is followed"
    );
    let missing = elsewhere.path().join("nothing-here");
    assert_eq!(
        f(&missing).find("gh"),
        None,
        "never the folders' gh instead"
    );
    assert_eq!(f(elsewhere.path()).find("gh"), None, "a folder is no file");
    // Other commands are looked up as before.
    script(dir.path(), "jq", "exit 0");
    assert_eq!(f(&missing).find("jq"), Some(dir.path().join("jq")));
}

#[test]
fn an_overriding_name_is_looked_up_in_place_of_the_command_s() {
    let dir = TempDir::new().unwrap();
    script(dir.path(), "gh", "exit 0");
    let dev = script(dir.path(), "gh-dev", "exit 0");
    let named = |n: &str| {
        finder(&dir).with_override(
            "gh",
            CommandOverride {
                flag: "--gh-bin".into(),
                to: OverrideTo::Name(n.into()),
            },
        )
    };
    assert_eq!(named("gh-dev").find("gh"), Some(dev));
    // Both are there to be found: only the name rule refuses them.
    script(dir.path(), "Gh Dev", "exit 0");
    assert_eq!(named("Gh Dev").find("gh"), None);
    let sub = dir.path().join("sub");
    fs::create_dir(&sub).unwrap();
    let from_sub = CommandFinder::new(vec![sub]).with_override(
        "gh",
        CommandOverride {
            flag: "--gh-bin".into(),
            to: OverrideTo::Name("../gh".into()),
        },
    );
    assert_eq!(from_sub.find("gh"), None, "<dir>/sub/../gh is <dir>/gh");
}

#[tokio::test]
async fn a_version_check_is_given_the_caller_s_variables_and_never_a_smithagents_one() {
    let dir = TempDir::new().unwrap();
    // `--version` writes the two variables a test names, then the version.
    script(
        dir.path(),
        "agy",
        "printf '%s %s\\n' \"${T3_FIXED-unset}\" \"${SMITHAGENTS_T3-unset}\" > \"$(dirname \"$0\")/seen\"; echo 1.5.18",
    );
    let d = decl("agy", Some("1.5.18"), &[]);
    let seen = || fs::read_to_string(dir.path().join("seen")).unwrap();
    assert_eq!(
        finder(&dir)
            .check_with(&d, &[("T3_FIXED", "true"), ("SMITHAGENTS_T3", "x")])
            .await,
        CommandState::Ready {
            path: dir.path().join("agy"),
            version: Some(semver::Version::new(1, 5, 18))
        }
    );
    assert_eq!(seen(), "true unset\n");
    finder(&dir).check(&d).await;
    assert_eq!(seen(), "unset unset\n", "check gives none");
}

#[tokio::test]
async fn an_overridden_command_is_never_installed() {
    let (dir, elsewhere) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    fake_mise(dir.path(), "exit 0");
    let f = finder(&dir).with_override("gh", at(&elsewhere.path().join("gh")));
    assert_eq!(
        f.install_with(&decl("gh", None, &[("mise", "gh")]), &[])
            .await,
        Err(InstallError::Overridden {
            flag: "--gh-bin".into()
        })
    );
    assert_eq!(
        f.install(&decl("gh", None, &[("brew", "gh")])).await,
        Err(InstallError::NoMiseSpec),
        "no mise package is said first"
    );
    assert_eq!(mise_args(dir.path()), None, "mise never ran");
    let e = InstallError::Overridden {
        flag: "--gh-bin".into(),
    };
    assert_eq!(
        e.to_string(),
        "this daemon was started with --gh-bin, so it runs that file; an install would not change what runs"
    );
}

#[tokio::test]
async fn an_override_is_refused_before_mise_is_looked_for() {
    let (dir, elsewhere) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    // No mise in the folders: the flag is named, not mise's absence.
    let f = finder(&dir).with_override("gh", at(&elsewhere.path().join("gh")));
    assert_eq!(
        f.install(&decl("gh", None, &[("mise", "gh")])).await,
        Err(InstallError::Overridden {
            flag: "--gh-bin".into()
        })
    );
}

#[tokio::test]
async fn the_check_after_an_install_is_given_the_caller_s_variables_and_mise_none() {
    let dir = TempDir::new().unwrap();
    let seen = |name: &str| fs::read_to_string(dir.path().join(name)).unwrap();
    script(
        dir.path(),
        "gh",
        "printf '%s\\n' \"${T3_AFTER-unset}\" > \"$(dirname \"$0\")/gh.seen\"; echo gh version 2.41.0",
    );
    fake_mise(
        dir.path(),
        &format!(
            "printf '%s\\n' \"${{T3_AFTER-unset}}\" > '{}/mise.seen'",
            dir.path().display()
        ),
    );
    let state = finder(&dir)
        .install_with(
            &decl("gh", Some("2.40.0"), &[("mise", "gh")]),
            &[("T3_AFTER", "1")],
        )
        .await
        .unwrap();
    assert!(matches!(state, CommandState::Ready { .. }), "{state:?}");
    assert_eq!(seen("mise.seen"), "unset\n", "mise gets none of it");
    assert_eq!(seen("gh.seen"), "1\n", "the check after it does");
}

#[test]
fn a_link_a_flag_gives_is_judged_by_what_it_points_to() {
    let (dir, elsewhere) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    script(dir.path(), "gh", "exit 0"); // in the folders: never used
    let plain = elsewhere.path().join("plain");
    fs::write(&plain, "#!/bin/sh\n").unwrap();
    set_mode(&plain, 0o644);
    fs::create_dir(elsewhere.path().join("folder")).unwrap();
    for (target, why) in [
        ("nothing-here", "a link to nothing"),
        ("plain", "a link to a file without an execute bit"),
        ("folder", "a link to a folder"),
    ] {
        let link = elsewhere.path().join(format!("to-{target}"));
        std::os::unix::fs::symlink(elsewhere.path().join(target), &link).unwrap();
        let f = finder(&dir).with_override("gh", at(&link));
        assert_eq!(f.find("gh"), None, "{why}");
    }
}

#[test]
fn an_overriding_name_is_a_bare_name_held_to_the_trust_rule() {
    let dir = TempDir::new().unwrap();
    script(dir.path(), "gh", "exit 0");
    fs::create_dir(dir.path().join("sub")).unwrap();
    script(&dir.path().join("sub"), "gh", "exit 0");
    let open = script(dir.path(), "gh-open", "exit 0");
    set_mode(&open, 0o777);
    let named = |n: &str| {
        finder(&dir).with_override(
            "gh",
            CommandOverride {
                flag: "--gh-bin".into(),
                to: OverrideTo::Name(n.into()),
            },
        )
    };
    assert_eq!(named("sub/gh").find("gh"), None, "a path is no name");
    assert_eq!(named("gh-open").find("gh"), None, "writable by others");
    assert_eq!(
        named("nothing-here").find("gh"),
        None,
        "never the folders' gh instead"
    );
}

#[test]
fn a_finder_s_debug_never_prints_an_override_s_file() {
    let file = Path::new("/made-up-root/someone-s-folder/claude-build-7");
    let f = CommandFinder::new(vec![]).with_override(
        "claude",
        CommandOverride {
            flag: "--claude-bin".into(),
            to: OverrideTo::Path(file.to_owned()),
        },
    );
    for text in [format!("{f:?}"), format!("{f:#?}")] {
        assert!(text.contains("--claude-bin"), "{text}");
        for part in ["made-up-root", "someone-s-folder", "claude-build-7"] {
            assert!(!text.contains(part), "{part} in {text}");
        }
    }
}

#[tokio::test]
async fn a_command_never_looked_up_is_not_found_in_the_folders_and_never_runs() {
    let dir = TempDir::new().unwrap();
    // A stand-in that marks each run.
    let ran = dir.path().join("ran");
    let claude = script(
        dir.path(),
        "claude",
        &format!("touch '{}'\necho 9.9.9", ran.display()),
    );
    let agy = script(dir.path(), "agy", "echo 9.9.9");
    assert_eq!(finder(&dir).find("claude"), Some(claude));
    let guarded = finder(&dir).never_looked_up("claude");
    assert!(!guarded.looks_up("claude"));
    assert_eq!(guarded.find("claude"), None);
    assert_eq!(
        guarded.check(&decl("claude", Some("1.0.0"), &[])).await,
        CommandState::Missing {
            reason: MissingReason::NotFound
        }
    );
    assert!(!ran.exists(), "the stand-in never ran");
    // Every other command is looked up as before.
    assert!(guarded.looks_up("agy"));
    assert_eq!(guarded.find("agy"), Some(agy));
}

#[test]
fn an_override_still_answers_for_a_command_never_looked_up() {
    let (dir, elsewhere) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    script(dir.path(), "claude", "exit 0"); // in the folders: never used
    let given = script(elsewhere.path(), "my-claude", "exit 0");
    let dev = script(dir.path(), "claude-dev", "exit 0");
    let file = CommandOverride {
        flag: "--claude-bin".into(),
        to: OverrideTo::Path(given.clone()),
    };
    let name = CommandOverride {
        flag: "--claude-bin".into(),
        to: OverrideTo::Name("claude-dev".into()),
    };
    // Whichever is said first.
    for f in [
        finder(&dir)
            .never_looked_up("claude")
            .with_override("claude", file.clone()),
        finder(&dir)
            .with_override("claude", file)
            .never_looked_up("claude"),
    ] {
        assert_eq!(f.find("claude"), Some(given.clone()));
    }
    let named = finder(&dir)
        .never_looked_up("claude")
        .with_override("claude", name);
    assert_eq!(named.find("claude"), Some(dev));
}

// ---------------------------------------------------------------- an action's command

/// A stand-in `work` in `commands`: it writes its arguments, one per line,
/// to `<work>/args.txt` and its environment to `<work>/env.txt`, then does
/// what its first argument says.
fn fake_work(commands: &Path, work: &Path) {
    let body = r#"printf '%s\n' "$@" > '{work}/args.txt'
env > '{work}/env.txt'
case "$1" in
busy) printf '%s' '{"code":"busy","message":"the area is busy"}'; exit 2 ;;
exact) head -c 262144 /dev/zero | tr '\0' x ;;
over) head -c 262145 /dev/zero | tr '\0' x ;;
signal) kill -9 $$ ;;
leak) printf 'token %s, short %s.' "$ACTION_TOKEN_R8" "$ACTION_SHORT_R8" ;;
esac"#;
    script(
        commands,
        "work",
        &body.replace("{work}", &work.display().to_string()),
    );
}

/// A run of `work` with the one argument `what` and `secrets`.
async fn run_work(
    f: &CommandFinder,
    work: &Path,
    what: &str,
    secrets: &[(String, Secret)],
) -> Result<ActionOutput, CommandRunError> {
    let args = [what.to_string()];
    f.run_action("work", run_in(&args, work, &[]), secrets)
        .await
}

#[tokio::test]
async fn run_action_keeps_the_output_and_the_exit_status() {
    let _secret = EnvVar::set("SMITHAGENTS_SECRET_RUN_ACTION_R8__LEAK", "LEAK-secret");
    let (commands, work) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    fake_work(commands.path(), work.path());
    let f = finder(&commands);

    // A refusal it printed and its exit code: an answer, not an error. Each
    // argument arrives whole, as it is.
    let args: Vec<String> = ["busy", "a b", "$HOME", "`id`", "--title=x; rm -rf ~", "*"]
        .map(String::from)
        .to_vec();
    let out = f
        .run_action("work", run_in(&args, work.path(), &[]), &[])
        .await
        .unwrap();
    assert_eq!(
        (out.status, out.stdout.as_slice()),
        (
            Some(2),
            &br#"{"code":"busy","message":"the area is busy"}"#[..]
        )
    );
    assert_eq!(
        fs::read_to_string(work.path().join("args.txt")).unwrap(),
        "busy\na b\n$HOME\n`id`\n--title=x; rm -rf ~\n*\n"
    );

    // 256 KiB exactly is kept; one byte more is too much.
    let out = run_work(&f, work.path(), "exact", &[]).await.unwrap();
    assert_eq!((out.status, out.stdout.len()), (Some(0), 256 * 1024));
    let err = run_work(&f, work.path(), "over", &[]).await.unwrap_err();
    assert_eq!(err, CommandRunError::TooMuchOutput { limit: 256 * 1024 });
    assert_eq!(err.to_string(), "the command printed more than 256 KiB");

    // Ended by a signal: no exit code.
    let out = run_work(&f, work.path(), "signal", &[]).await.unwrap();
    assert_eq!(out.status, None);

    // The secrets given arrive as variables, no `SMITHAGENTS_*` one does,
    // and a value of 8 bytes or more it prints comes back as `[secret]`.
    let given = [
        (
            "ACTION_TOKEN_R8".to_string(),
            Secret::new("act-5ecret-value"),
        ),
        ("ACTION_SHORT_R8".to_string(), Secret::new("7-bytes")),
    ];
    let out = run_work(&f, work.path(), "leak", &given).await.unwrap();
    assert_eq!(
        (out.status, out.stdout.as_slice()),
        (Some(0), &b"token [secret], short 7-bytes."[..])
    );
    let dump = fs::read_to_string(work.path().join("env.txt")).unwrap();
    assert_eq!(
        lines_of(&dump, "ACTION_TOKEN_R8"),
        ["ACTION_TOKEN_R8=act-5ecret-value"]
    );
    assert!(!dump.contains("LEAK"), "a SMITHAGENTS_ variable arrived");
    // Its `Debug` shows no output.
    assert!(!format!("{out:?}").contains("token"), "{out:?}");

    // Not found: nothing runs.
    assert_eq!(
        f.run_action("absent", run_in(&[], work.path(), &[]), &[])
            .await,
        Err(CommandRunError::NotFound)
    );
}

// The bound holds while reading: a command that prints without end is
// stopped at 256 KiB and one byte, and killed.
#[tokio::test]
async fn an_action_s_command_that_prints_without_end_is_stopped_at_256_kib() {
    let (commands, work) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    let pid = work.path().join("loud.pid");
    script(
        commands.path(),
        "loud",
        &format!("echo $$ > '{}'; exec yes loud-5ecret", pid.display()),
    );
    let answer = finder(&commands)
        .run_action("loud", run_in(&[], work.path(), &[]), &[])
        .await;
    let pids = vec![fs::read_to_string(&pid).unwrap().trim().to_owned()];
    let _stop = StopOnFailure(pids.clone());
    assert_eq!(
        answer,
        Err(CommandRunError::TooMuchOutput { limit: 256 * 1024 })
    );
    until_gone(&pids);
}

// Past its time limit, the command and all it started are killed. The
// paused clock moves the second only once the test has seen both run.
#[tokio::test(start_paused = true)]
async fn an_action_s_command_past_its_time_limit_is_stopped_with_its_group() {
    let (commands, work) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    let f = finder(&commands);
    let (me, child) = (work.path().join("slow.pid"), work.path().join("child.pid"));
    script(
        commands.path(),
        "slow",
        &format!(
            "echo $$ > '{}'\nsleep 600 &\necho $! > '{}'\nwait",
            me.display(),
            child.display()
        ),
    );
    let answer = {
        let (f, work) = (f.clone(), work.path().to_path_buf());
        tokio::spawn(async move {
            let run = CommandRun {
                args: &[],
                cwd: &work,
                env: &[],
                timeout: Duration::from_secs(1),
            };
            f.run_action("slow", run, &[]).await
        })
    };
    let pids = pids_in(vec![me, child]).await;
    let _stop = StopOnFailure(pids.clone());
    assert!(pids.iter().all(|pid| alive(pid)), "{pids:?}");
    assert_eq!(answer.await.unwrap(), Err(CommandRunError::Timeout));
    until_gone(&pids);
}

// ---------------------------------------------------------------- a page's command

/// A stand-in `work` for a page: `exact` prints `MAX_PAGE_BYTES` bytes,
/// `over` one more, `refuse` a line and exits 2, `leak` prints two secrets,
/// the count of `SMITHAGENTS_` variables and mise's variable.
fn page_work(commands: &Path) {
    let body = r#"case "$1" in
exact) head -c 5242880 /dev/zero | tr '\0' x ;;
over) head -c 5242881 /dev/zero | tr '\0' x ;;
refuse) echo "no page"; exit 2 ;;
leak) printf 'token %s short %s count %s mise %s\n' "$WORK_TOKEN_P3" "$WORK_SHORT_P3" "$(env | grep -c '^SMITHAGENTS_')" "$MISE_NOT_FOUND_AUTO_INSTALL" ;;
esac"#;
    script(commands, "work", body);
}

#[tokio::test]
async fn run_page_keeps_five_mebibytes_and_the_exit_status() {
    let (commands, work) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    page_work(commands.path());
    let f = finder(&commands);
    let run = |what: &str| {
        let f = f.clone();
        let (args, dir) = ([what.to_string()], work.path().to_path_buf());
        async move { f.run_page("work", run_in(&args, &dir, &[]), &[]).await }
    };

    let out = run("exact").await.unwrap();
    assert_eq!((out.status, out.stdout.len()), (Some(0), MAX_PAGE_BYTES));
    let err = run("over").await.unwrap_err();
    assert_eq!(
        err,
        CommandRunError::TooMuchOutput {
            limit: MAX_PAGE_BYTES as u64
        }
    );
    assert_eq!(err.to_string(), "the command printed more than 5 MiB");
    let out = run("refuse").await.unwrap();
    assert_eq!(out.status, Some(2));
}

#[tokio::test]
async fn a_page_command_that_prints_without_end_is_stopped_at_the_bound_and_killed() {
    let (commands, work) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    let pid = work.path().join("loud.pid");
    script(
        commands.path(),
        "loud",
        &format!("echo $$ > '{}'; exec yes loud-5ecret", pid.display()),
    );
    let answer = finder(&commands)
        .run_page("loud", run_in(&[], work.path(), &[]), &[])
        .await;
    let pids = vec![fs::read_to_string(&pid).unwrap().trim().to_owned()];
    let _stop = StopOnFailure(pids.clone());
    assert_eq!(
        answer,
        Err(CommandRunError::TooMuchOutput {
            limit: MAX_PAGE_BYTES as u64
        })
    );
    until_gone(&pids);
}

#[tokio::test(start_paused = true)]
async fn a_page_command_past_its_time_limit_is_stopped_with_its_group() {
    let (commands, work) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    let f = finder(&commands);
    let (me, child) = (work.path().join("slow.pid"), work.path().join("child.pid"));
    script(
        commands.path(),
        "slow",
        &format!(
            "echo $$ > '{}'\nsleep 600 &\necho $! > '{}'\nwait",
            me.display(),
            child.display()
        ),
    );
    let answer = {
        let (f, work) = (f.clone(), work.path().to_path_buf());
        tokio::spawn(async move {
            let run = CommandRun {
                args: &[],
                cwd: &work,
                env: &[],
                timeout: Duration::from_secs(1),
            };
            f.run_page("slow", run, &[]).await
        })
    };
    let pids = pids_in(vec![me, child]).await;
    let _stop = StopOnFailure(pids.clone());
    assert!(pids.iter().all(|pid| alive(pid)), "{pids:?}");
    assert_eq!(answer.await.unwrap(), Err(CommandRunError::Timeout));
    until_gone(&pids);
}

#[tokio::test]
async fn a_page_command_is_given_its_secrets_as_variables_only_and_what_it_prints_of_them_is_masked(
) {
    let (commands, work) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    page_work(commands.path());
    let f = finder(&commands);
    // A `SMITHAGENTS_` name, in the declared layer and in the run's own, is
    // left out of the command's environment.
    let given = [
        (
            "WORK_TOKEN_P3".to_string(),
            Secret::new("w0rk/5ecret-page-value"),
        ),
        ("WORK_SHORT_P3".to_string(), Secret::new("7-bytes")),
        (
            "SMITHAGENTS_SECRET_PAGE_DECLARED_P3".to_string(),
            Secret::new("declared-5ecret"),
        ),
    ];
    let own = [
        ("SMITHAGENTS_SECRET_PAGE_OWN_P3", "own-value"),
        ("MISE_NOT_FOUND_AUTO_INSTALL", "true"),
    ];
    let args = ["leak".to_string()];
    // Only a secret printed as it is gets masked here. One a JSON writer
    // escaped (`\/`, `é`) is masked when the page is parsed, by the
    // manager's `command_page`.

    let out = f
        .run_page("work", run_in(&args, work.path(), &own), &given)
        .await
        .unwrap();

    assert_eq!(
        String::from_utf8(out.stdout).unwrap(),
        "token [secret] short 7-bytes count 0 mise false\n"
    );
}

#[tokio::test]
async fn a_page_command_that_is_not_found_or_has_a_relative_folder_runs_nothing() {
    let (commands, work) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    let ran = work.path().join("ran");
    script(
        commands.path(),
        "work",
        &format!("echo ran > '{}'", ran.display()),
    );
    let f = finder(&commands);

    assert_eq!(
        f.run_page("absent", run_in(&[], work.path(), &[]), &[])
            .await,
        Err(CommandRunError::NotFound)
    );
    assert_eq!(
        f.run_page("work", run_in(&[], Path::new("relative"), &[]), &[])
            .await,
        Err(CommandRunError::NotStarted)
    );
    assert!(!ran.exists(), "a command started");
}

// ---------------------------------------------------------------- mise when it is missing

/// `gh` as the install tests declare it: labelled `GitHub CLI`, mise's spec `gh`.
fn gh() -> CommandDecl {
    decl("gh", Some("2.40.0"), &[("mise", "gh")])
}

/// A stand-in for mise's release host that serves the fake mise it is given,
/// and a loopback installer for `home` whose table holds that file.
async fn serving(bytes: Vec<u8>, home: &Path) -> (StandIn, MiseInstaller) {
    let file = bytes.clone();
    let stand = StandIn::start(move |_| Reply::File(file.clone())).await;
    let mise = MiseInstaller::loopback(stand.port, vec![release_of(&bytes)], home.into());
    (stand, mise)
}

#[tokio::test]
async fn with_mise_found_nothing_is_downloaded() {
    let (dir, home) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    fake_mise(dir.path(), &creates_gh(dir.path()));
    let stand = StandIn::start(|_| Reply::Status(500, "Internal Server Error")).await;
    let mise = MiseInstaller::loopback(stand.port, vec![release_of(b"unused")], home.path().into());

    let done = finder(&dir).install_all(&gh(), &[], &mise).await.unwrap();

    assert_eq!(done.installed, [InstallItem::command("GitHub CLI", "gh")]);
    assert!(
        matches!(done.state, CommandState::Ready { .. }),
        "{:?}",
        done.state
    );
    assert_eq!(
        mise_args(dir.path()).as_deref(),
        Some("use\n--global\ngh\n")
    );
    assert!(stand.paths().is_empty());
    assert!(!home.path().join(".local").exists());
}

#[tokio::test]
async fn without_mise_the_pinned_one_is_installed_first_and_then_used() {
    let (dir, home, work) = (
        TempDir::new().unwrap(),
        TempDir::new().unwrap(),
        TempDir::new().unwrap(),
    );
    let log = work.path().join("mise.log");
    let (stand, mise) = serving(
        served_mise(&log, MISE_VERSION, &creates_gh(dir.path())),
        home.path(),
    )
    .await;

    let done = finder(&dir).install_all(&gh(), &[], &mise).await.unwrap();

    assert_eq!(
        done.installed,
        [
            InstallItem::mise(MISE_VERSION, MISE_PLACE),
            InstallItem::command("GitHub CLI", "gh")
        ]
    );
    assert!(
        matches!(done.state, CommandState::Ready { .. }),
        "{:?}",
        done.state
    );
    assert_eq!(
        fs::read_to_string(&log).unwrap(),
        "--version\nuse\n--global\ngh\n"
    );
    // The next install finds the mise it placed, and downloads nothing.
    let both = CommandFinder::new(vec![dir.path().into(), home.path().join(".local/bin")]);
    let again = both.install_all(&gh(), &[], &mise).await.unwrap();
    assert_eq!(again.installed, [InstallItem::command("GitHub CLI", "gh")]);
    assert_eq!(stand.paths().len(), 1);
}

#[tokio::test]
async fn without_mise_and_without_a_release_for_this_machine_mise_is_missing() {
    let (dir, home) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    let stand = StandIn::start(|_| Reply::Status(500, "Internal Server Error")).await;
    let mise = MiseInstaller::loopback(stand.port, Vec::new(), home.path().into());

    let err = finder(&dir)
        .install_all(&gh(), &[], &mise)
        .await
        .unwrap_err();

    assert_eq!(
        err,
        InstallError::MiseMissing {
            install_url: "https://mise.jdx.dev".into()
        }
    );
    assert_eq!(
        err.to_string(),
        format!(
            "mise is not installed, and SmithAgents has no mise for this kind of machine ({} {}); see https://mise.jdx.dev",
            std::env::consts::OS,
            std::env::consts::ARCH
        )
    );
    assert!(stand.paths().is_empty());
    assert!(!home.path().join(".local").exists());
}

#[tokio::test]
async fn a_mise_that_cannot_be_installed_installs_nothing_else() {
    let (dir, home) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    let stand = StandIn::start(|_| Reply::Status(404, "Not Found")).await;
    let mise = MiseInstaller::loopback(stand.port, vec![release_of(b"unused")], home.path().into());

    assert_eq!(
        finder(&dir).install_all(&gh(), &[], &mise).await,
        Err(InstallError::MiseInstall(MiseInstallError::Status(404)))
    );
    assert!(!dir.path().join("gh").exists());
}

#[tokio::test]
async fn a_failure_after_mise_was_installed_names_it_and_mise_stays() {
    let (dir, home, work) = (
        TempDir::new().unwrap(),
        TempDir::new().unwrap(),
        TempDir::new().unwrap(),
    );
    let log = work.path().join("mise.log");
    let (_stand, mise) = serving(served_mise(&log, MISE_VERSION, "exit 3"), home.path()).await;

    let err = finder(&dir)
        .install_all(&gh(), &[], &mise)
        .await
        .unwrap_err();

    assert_eq!(
        err,
        InstallError::AfterInstalling {
            installed: vec![InstallItem::mise(MISE_VERSION, MISE_PLACE)],
            error: Box::new(InstallError::Failed { status: Some(3) }),
        }
    );
    assert_eq!(
        err.to_string(),
        "mise failed (exit status 3). Installed before it failed: mise 2026.11.9."
    );
    assert!(home.path().join(".local/bin/mise").is_file());
}

// A second daemon of the same user placed its verified mise while this one
// downloaded: the link finds a name already there, the install looks mise up
// again, and goes on with the one it now finds.
#[tokio::test]
async fn a_mise_another_daemon_placed_meanwhile_is_used_not_refused() {
    let (dir, home, work) = (
        TempDir::new().unwrap(),
        TempDir::new().unwrap(),
        TempDir::new().unwrap(),
    );
    let bin = home.path().join(".local/bin");
    let both = CommandFinder::new(vec![dir.path().into(), bin.clone()]);
    let bytes = served_mise(&work.path().join("mise.log"), MISE_VERSION, "exit 0");
    let (file, at, other) = (
        bytes.clone(),
        bin.join("mise"),
        format!(
            "#!/bin/sh\nfor a in \"$@\"; do echo \"$a\" >> '{}'; done\n{}\n",
            dir.path().join("mise.log").display(),
            creates_gh(dir.path())
        ),
    );
    let stand = StandIn::start(move |_| {
        fs::write(&at, &other).unwrap();
        set_mode(&at, 0o755);
        Reply::File(file.clone())
    })
    .await;
    let mise = MiseInstaller::loopback(stand.port, vec![release_of(&bytes)], home.path().into());

    let done = both.install_all(&gh(), &[], &mise).await.unwrap();

    assert_eq!(
        done.installed,
        [InstallItem::command("GitHub CLI", "gh")],
        "this install placed no mise"
    );
    assert_eq!(
        mise_args(dir.path()).as_deref(),
        Some("use\n--global\ngh\n"),
        "the other mise was used"
    );
    assert_eq!(names_in(&bin), ["mise"], "no .part left");
    assert!(
        !work.path().join("mise.log").exists(),
        "this install's never ran"
    );
}

// Something named mise that the lookup does not accept (here, one others
// can write) is there before the install: the installer refuses it, the
// install looks mise up again, finds none, and answers the refusal.
#[tokio::test]
async fn a_mise_the_lookup_refuses_is_answered_and_left_as_it_is() {
    let (dir, home, work) = (
        TempDir::new().unwrap(),
        TempDir::new().unwrap(),
        TempDir::new().unwrap(),
    );
    let bin = home.path().join(".local/bin");
    fs::create_dir_all(&bin).unwrap();
    let theirs = script(&bin, "mise", "echo anyone's");
    set_mode(&theirs, 0o777);
    let both = CommandFinder::new(vec![dir.path().into(), bin.clone()]);
    let (stand, mise) = serving(
        served_mise(&work.path().join("mise.log"), MISE_VERSION, "exit 0"),
        home.path(),
    )
    .await;

    assert_eq!(
        both.install_all(&gh(), &[], &mise).await,
        Err(InstallError::MiseInstall(MiseInstallError::Write(
            smithagents_plugin_host::WriteReason::NotOurs
        )))
    );
    assert_eq!(
        fs::read_to_string(&theirs).unwrap(),
        "#!/bin/sh\necho anyone's\n"
    );
    assert_eq!(names_in(&bin), ["mise"]);
    assert!(stand.paths().is_empty());
}

#[tokio::test]
async fn no_installer_and_an_override_come_before_mise_is_looked_for_or_installed() {
    let (dir, home, work) = (
        TempDir::new().unwrap(),
        TempDir::new().unwrap(),
        TempDir::new().unwrap(),
    );
    let (stand, mise) = serving(
        served_mise(&work.path().join("mise.log"), MISE_VERSION, "exit 0"),
        home.path(),
    )
    .await;

    assert_eq!(
        finder(&dir)
            .install_all(&decl("gh", None, &[("brew", "gh")]), &[], &mise)
            .await,
        Err(InstallError::NoMiseSpec)
    );
    let over = CommandOverride {
        flag: "--gh-bin".into(),
        to: OverrideTo::Path("/path/to/gh".into()),
    };
    assert_eq!(
        finder(&dir)
            .with_override("gh", over)
            .install_all(&gh(), &[], &mise)
            .await,
        Err(InstallError::Overridden {
            flag: "--gh-bin".into()
        })
    );
    assert!(stand.paths().is_empty());
    assert!(!home.path().join(".local").exists());
}

// The daemon's switch: a finder that never looks mise up and an installer
// that installs none. A mise in the folders is never run.
#[tokio::test]
async fn a_mise_never_looked_up_is_never_run() {
    let dir = TempDir::new().unwrap();
    fake_mise(dir.path(), &creates_gh(dir.path()));

    let err = finder(&dir)
        .never_looked_up("mise")
        .install_all(&gh(), &[], &MiseInstaller::none())
        .await
        .unwrap_err();

    assert_eq!(
        err,
        InstallError::MiseMissing {
            install_url: "https://mise.jdx.dev".into()
        }
    );
    assert_eq!(mise_args(dir.path()), None, "mise ran");
}

// ---------------------------------------------------------------- a check never makes mise install
//
// A command found through mise's shims is mise itself: a shim whose pinned
// version is not installed begins an install when it is run, also with
// `--version`, unless `MISE_NOT_FOUND_AUTO_INSTALL` is `false`.

/// The shell that writes the three variables every check gives a command,
/// on one line (`unset` for each it was not given), to `<dir>/<name>.seen`.
fn writes_mise_variables(dir: &Path, name: &str) -> String {
    format!(
        "printf '%s %s %s\\n' \"${{MISE_NOT_FOUND_AUTO_INSTALL-unset}}\" \
         \"${{MISE_DISABLE_UPDATE_WARNING-unset}}\" \"${{MISE_STATE_DIR-unset}}\" > '{}'",
        dir.join(format!("{name}.seen")).display()
    )
}

/// What a stand-in wrote of the three.
fn mise_variables_seen(dir: &Path, name: &str) -> String {
    fs::read_to_string(dir.join(format!("{name}.seen"))).unwrap()
}

/// The three as a program the host gives none of them sees them: the test
/// process's own values, `unset` for each it does not have.
fn mise_variables_inherited() -> String {
    let names = [
        "MISE_NOT_FOUND_AUTO_INSTALL",
        "MISE_DISABLE_UPDATE_WARNING",
        "MISE_STATE_DIR",
    ];
    let values = names.map(|name| std::env::var(name).unwrap_or_else(|_| "unset".into()));
    format!("{}\n", values.join(" "))
}

#[tokio::test]
async fn a_version_check_gives_mise_s_three_variables() {
    let dir = TempDir::new().unwrap();
    script(
        dir.path(),
        "example-cli",
        &format!(
            "{}\necho example-cli 1.2.3",
            writes_mise_variables(dir.path(), "example-cli")
        ),
    );
    let state = finder(&dir)
        .check(&decl("example-cli", Some("1.0.0"), &[]))
        .await;
    assert!(
        matches!(&state, CommandState::Ready { version: Some(v), .. } if *v == semver::Version::new(1, 2, 3)),
        "{state:?}"
    );
    assert_eq!(
        mise_variables_seen(dir.path(), "example-cli"),
        "false 1 /dev/null/mise\n"
    );
}

#[tokio::test]
async fn a_caller_s_variable_does_not_win_over_the_check_s_three() {
    let dir = TempDir::new().unwrap();
    script(
        dir.path(),
        "example-cli",
        &format!(
            "{}\nprintf '%s\\n' \"${{T5_KEPT-unset}}\" >> '{}'\necho example-cli 1.2.3",
            writes_mise_variables(dir.path(), "example-cli"),
            dir.path().join("example-cli.seen").display()
        ),
    );
    finder(&dir)
        .check_with(
            &decl("example-cli", Some("1.0.0"), &[]),
            &[
                ("MISE_NOT_FOUND_AUTO_INSTALL", "true"),
                ("MISE_STATE_DIR", "/path/to/state"),
                ("T5_KEPT", "kept"),
            ],
        )
        .await;
    assert_eq!(
        mise_variables_seen(dir.path(), "example-cli"),
        "false 1 /dev/null/mise\nkept\n",
        "the caller's other variables still reach it"
    );
}

#[tokio::test]
async fn an_install_s_mise_use_is_no_check_and_is_given_none_of_them() {
    let dir = TempDir::new().unwrap();
    // `gh` is there already: the check after the install runs it.
    script(
        dir.path(),
        "gh",
        &format!(
            "{}\necho gh version 2.41.0",
            writes_mise_variables(dir.path(), "gh")
        ),
    );
    fake_mise(dir.path(), &writes_mise_variables(dir.path(), "mise"));
    let state = finder(&dir).install(&gh()).await.unwrap();
    assert!(matches!(state, CommandState::Ready { .. }), "{state:?}");
    assert_eq!(
        mise_variables_seen(dir.path(), "mise"),
        mise_variables_inherited(),
        "mise use --global is run as built"
    );
    assert_eq!(
        mise_variables_seen(dir.path(), "gh"),
        "false 1 /dev/null/mise\n",
        "the check after it is a check"
    );
}

// Not only a check: every program the host runs is given
// `MISE_NOT_FOUND_AUTO_INSTALL=false`, over the run's own variables and
// the declared ones, so that a command that is a mise shim never begins an
// install on a run, a secrets provider's run or a secret's command (a
// `from_command` secret's, as GitHub's `gh auth token` on a scheduled
// sync). Only an install's own `mise
// use` is not (`an_install_s_mise_use_is_no_check_and_is_given_none_of_them`,
// `both_runs_of_mise_use_are_given_none_of_the_check_s_three`).
#[tokio::test]
async fn every_command_the_host_runs_is_told_mise_may_not_install() {
    let (dir, work) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    let seen = work.path().join("seen");
    // Appends its first argument and the variable's value to `seen`.
    let example = script(
        dir.path(),
        "example-cli",
        &format!(
            "printf '%s %s\\n' \"$1\" \"${{MISE_NOT_FOUND_AUTO_INSTALL-unset}}\" >> '{}'\n\
             echo example-value",
            seen.display()
        ),
    );
    let f = finder(&dir);
    let declared = vec![(
        "MISE_NOT_FOUND_AUTO_INSTALL".to_string(),
        Secret::new("true"),
    )];
    let own = [("MISE_NOT_FOUND_AUTO_INSTALL", "true")];
    let args = |word: &str| vec![word.to_string()];

    let provider = args("provider");
    f.run_provider(
        "example-cli",
        run_in(&provider, work.path(), &own),
        &declared,
    )
    .await
    .unwrap();
    let secrets = args("secrets");
    f.run_with_secrets(
        "example-cli",
        run_in(&secrets, work.path(), &own),
        &declared,
    )
    .await
    .unwrap();
    let plain = args("run");
    f.run("example-cli", run_in(&plain, work.path(), &[]))
        .await
        .unwrap();
    let status = args("status");
    f.run_status("example-cli", run_in(&status, work.path(), &own), &declared)
        .await
        .unwrap();
    f.secret("example-cli", &args("secret")).await.unwrap();
    secret_from_argv(&[example.display().to_string(), "argv".into()])
        .await
        .unwrap();
    // An action's command: the one run whose directory a record chooses.
    let action = args("action");
    f.run_action("example-cli", run_in(&action, work.path(), &own), &declared)
        .await
        .unwrap();

    assert_eq!(
        fs::read_to_string(&seen).unwrap(),
        "provider false\nsecrets false\nrun false\nstatus false\nsecret false\nargv false\n\
         action false\n",
        "a caller's or a declared `true` does not win"
    );
}

// ---------------------------------------------------------------- Node.js first for an npm: package

/// A fake `node` that appends its arguments to `<dir>/node.log` and prints `prints`.
fn fake_node(dir: &Path, prints: &str) -> PathBuf {
    let log = dir.join("node.log");
    script(
        dir,
        "node",
        &format!(
            "for a in \"$@\"; do echo \"$a\" >> '{}'; done\nprintf '%s\\n' '{prints}'",
            log.display()
        ),
    )
}

/// An `npm:` package as the install tests declare it: labelled `GitHub CLI`
/// by [`decl`], mise's spec `npm:example-cli`.
fn npm() -> CommandDecl {
    decl("example-cli", None, &[("mise", "npm:example-cli")])
}

#[tokio::test]
async fn an_npm_spec_gets_node_lts_first_when_no_node_new_enough_is_found() {
    for node in [None, Some("v16.20.0"), Some("")] {
        let dir = TempDir::new().unwrap();
        fake_mise(dir.path(), "exit 0");
        if let Some(prints) = node {
            fake_node(dir.path(), prints);
        }
        let done = finder(&dir)
            .install_all(&npm(), &[], &MiseInstaller::none())
            .await
            .unwrap();
        assert_eq!(
            mise_args(dir.path()).as_deref(),
            Some("use\n--global\nnode@lts\nuse\n--global\nnpm:example-cli\n"),
            "{node:?}"
        );
        if node.is_some() {
            assert_eq!(
                fs::read_to_string(dir.path().join("node.log")).unwrap(),
                "--version\n",
                "{node:?}"
            );
        }
        assert_eq!(
            done.installed,
            [
                InstallItem::node("node@lts"),
                InstallItem::command("GitHub CLI", "npm:example-cli")
            ],
            "{node:?}"
        );
    }
}

#[tokio::test]
async fn a_node_new_enough_is_left_as_it_is() {
    for prints in ["v22.11.0", "v18.0.0"] {
        let dir = TempDir::new().unwrap();
        fake_mise(dir.path(), "exit 0");
        fake_node(dir.path(), prints);
        let done = finder(&dir)
            .install_all(&npm(), &[], &MiseInstaller::none())
            .await
            .unwrap();
        assert_eq!(
            mise_args(dir.path()).as_deref(),
            Some("use\n--global\nnpm:example-cli\n"),
            "{prints}"
        );
        assert_eq!(
            fs::read_to_string(dir.path().join("node.log")).unwrap(),
            "--version\n"
        );
        assert_eq!(
            done.installed,
            [InstallItem::command("GitHub CLI", "npm:example-cli")]
        );
    }
}

// `node` is usually a mise shim: its version is read as a check reads one.
#[tokio::test]
async fn node_s_version_is_read_as_a_check_reads_one() {
    let dir = TempDir::new().unwrap();
    fake_mise(dir.path(), "exit 0");
    script(
        dir.path(),
        "node",
        &format!(
            "{}\necho v22.11.0",
            writes_mise_variables(dir.path(), "node")
        ),
    );
    finder(&dir)
        .install_all(&npm(), &[], &MiseInstaller::none())
        .await
        .unwrap();
    assert_eq!(
        mise_variables_seen(dir.path(), "node"),
        "false 1 /dev/null/mise\n"
    );
    assert_eq!(
        mise_args(dir.path()).as_deref(),
        Some("use\n--global\nnpm:example-cli\n")
    );
}

#[tokio::test]
async fn a_node_install_that_fails_stops_the_program_s() {
    let dir = TempDir::new().unwrap();
    fake_mise(dir.path(), "case \"$3\" in node@lts) exit 4 ;; esac");
    let err = finder(&dir)
        .install_all(&npm(), &[], &MiseInstaller::none())
        .await
        .unwrap_err();
    assert_eq!(
        err,
        InstallError::NodeFailed {
            label: "GitHub CLI".into(),
            status: Some(4)
        }
    );
    assert_eq!(
        err.to_string(),
        "mise could not install Node.js (exit status 4), so GitHub CLI was not installed"
    );
    assert_eq!(
        mise_args(dir.path()).as_deref(),
        Some("use\n--global\nnode@lts\n"),
        "never the spec"
    );
    // Ended by a signal: no exit status.
    let killed = TempDir::new().unwrap();
    fake_mise(killed.path(), "case \"$3\" in node@lts) kill -9 $$ ;; esac");
    let err = finder(&killed)
        .install_all(&npm(), &[], &MiseInstaller::none())
        .await
        .unwrap_err();
    assert_eq!(
        err.to_string(),
        "mise could not install Node.js (no exit status), so GitHub CLI was not installed"
    );
}

#[tokio::test(start_paused = true)]
async fn a_node_install_that_runs_ten_minutes_is_stopped() {
    let dir = TempDir::new().unwrap();
    // `exec`, so the process that is killed is the one sleeping.
    fake_mise(
        dir.path(),
        "case \"$3\" in node@lts) exec sleep 600 ;; esac",
    );
    let started = std::time::Instant::now();
    let virtual_start = tokio::time::Instant::now();

    let err = finder(&dir)
        .install_all(&npm(), &[], &MiseInstaller::none())
        .await
        .unwrap_err();

    assert_eq!(
        err,
        InstallError::NodeTimeout {
            label: "GitHub CLI".into()
        }
    );
    assert_eq!(
        err.to_string(),
        "mise could not install Node.js (it did not finish within 10 minutes), so GitHub CLI was not installed"
    );
    assert!(virtual_start.elapsed() >= Duration::from_secs(600));
    assert!(
        virtual_start.elapsed() < Duration::from_secs(601),
        "{:?}",
        virtual_start.elapsed()
    );
    assert!(
        started.elapsed() < Duration::from_secs(60),
        "{:?}",
        started.elapsed()
    );
}

// The built installs' specs (Task 4's list): no `node` is looked for, so
// their mise logs are as they were.
#[tokio::test]
async fn a_spec_that_is_not_npm_looks_for_no_node() {
    for spec in ["gh", "fail", "slow", "jq", "aqua:cli/cli@2.41.0"] {
        let dir = TempDir::new().unwrap();
        fake_mise(dir.path(), "exit 0");
        fake_node(dir.path(), "v16.20.0");
        let done = finder(&dir)
            .install_all(
                &decl("gh", None, &[("mise", spec)]),
                &[],
                &MiseInstaller::none(),
            )
            .await
            .unwrap();
        assert!(!dir.path().join("node.log").exists(), "{spec}");
        assert_eq!(
            mise_args(dir.path()),
            Some(format!("use\n--global\n{spec}\n")),
            "{spec}"
        );
        assert_eq!(done.installed, [InstallItem::command("GitHub CLI", spec)]);
    }
}

// Under the daemon's switch the mise step answers before `node` is looked
// up: `node`, usually a mise shim, is never run.
#[tokio::test]
async fn without_mise_looked_up_an_npm_spec_runs_no_node() {
    let dir = TempDir::new().unwrap();
    fake_mise(dir.path(), "exit 0");
    fake_node(dir.path(), "v16.20.0");

    let err = finder(&dir)
        .never_looked_up("mise")
        .install_all(&npm(), &[], &MiseInstaller::none())
        .await
        .unwrap_err();

    assert_eq!(
        err,
        InstallError::MiseMissing {
            install_url: "https://mise.jdx.dev".into()
        }
    );
    assert!(!dir.path().join("node.log").exists(), "node ran");
    assert_eq!(mise_args(dir.path()), None, "mise ran");
}

#[tokio::test]
async fn mise_then_node_then_the_program_in_one_install() {
    let (dir, home, work) = (
        TempDir::new().unwrap(),
        TempDir::new().unwrap(),
        TempDir::new().unwrap(),
    );
    let log = work.path().join("mise.log");
    let (_stand, mise) = serving(served_mise(&log, MISE_VERSION, "exit 0"), home.path()).await;

    let done = finder(&dir).install_all(&npm(), &[], &mise).await.unwrap();

    assert_eq!(
        done.installed,
        [
            InstallItem::mise(MISE_VERSION, MISE_PLACE),
            InstallItem::node("node@lts"),
            InstallItem::command("GitHub CLI", "npm:example-cli")
        ]
    );
    assert_eq!(
        fs::read_to_string(&log).unwrap(),
        "--version\nuse\n--global\nnode@lts\nuse\n--global\nnpm:example-cli\n"
    );

    // A fresh home, with a stand-in of its own serving a mise that exits 4
    // for node@lts (`finder(&dir)` does not search the first home, whose
    // mise would answer Write(NotOurs)).
    let (home, work) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    let log = work.path().join("mise.log");
    let (_stand, mise) = serving(
        served_mise(
            &log,
            MISE_VERSION,
            "case \"$3\" in node@lts) exit 4 ;; esac",
        ),
        home.path(),
    )
    .await;

    let err = finder(&dir)
        .install_all(&npm(), &[], &mise)
        .await
        .unwrap_err();

    assert_eq!(
        err,
        InstallError::AfterInstalling {
            installed: vec![InstallItem::mise(MISE_VERSION, MISE_PLACE)],
            error: Box::new(InstallError::NodeFailed {
                label: "GitHub CLI".into(),
                status: Some(4)
            }),
        }
    );
    assert_eq!(
        err.to_string(),
        "mise could not install Node.js (exit status 4), so GitHub CLI was not installed. Installed before it failed: mise 2026.11.9."
    );
    assert_eq!(
        fs::read_to_string(&log).unwrap(),
        "--version\nuse\n--global\nnode@lts\n"
    );
    assert!(home.path().join(".local/bin/mise").is_file(), "mise stays");
}

// ---------------------------------------------------------------- the review of Node.js first

// Both runs of `mise use`, Node.js's and the command's, are installs, not
// checks: neither is given the three variables a check gives.
#[tokio::test]
async fn both_runs_of_mise_use_are_given_none_of_the_check_s_three() {
    let dir = TempDir::new().unwrap();
    fake_node(dir.path(), "v16.20.0");
    let seen = dir.path().join("mise.seen");
    fake_mise(
        dir.path(),
        &format!(
            "printf '%s %s %s %s\\n' \"$3\" \"${{MISE_NOT_FOUND_AUTO_INSTALL-unset}}\" \
             \"${{MISE_DISABLE_UPDATE_WARNING-unset}}\" \"${{MISE_STATE_DIR-unset}}\" >> '{}'",
            seen.display()
        ),
    );
    let done = finder(&dir)
        .install_all(&npm(), &[], &MiseInstaller::none())
        .await
        .unwrap();
    assert_eq!(
        done.installed,
        [
            InstallItem::node("node@lts"),
            InstallItem::command("GitHub CLI", "npm:example-cli")
        ]
    );
    let inherited = mise_variables_inherited();
    assert_eq!(
        fs::read_to_string(&seen).unwrap(),
        format!("node@lts {inherited}npm:example-cli {inherited}")
    );
}

#[tokio::test]
async fn npm_alone_names_no_package_and_gets_no_node() {
    let dir = TempDir::new().unwrap();
    fake_mise(dir.path(), "exit 0");
    fake_node(dir.path(), "v16.20.0");
    let done = finder(&dir)
        .install_all(
            &decl("example-cli", None, &[("mise", "npm:")]),
            &[],
            &MiseInstaller::none(),
        )
        .await
        .unwrap();
    assert!(!dir.path().join("node.log").exists(), "node ran");
    assert_eq!(
        mise_args(dir.path()).as_deref(),
        Some("use\n--global\nnpm:\n")
    );
    assert_eq!(done.installed, [InstallItem::command("GitHub CLI", "npm:")]);
}

#[tokio::test]
async fn a_spec_that_fails_after_node_js_was_installed_names_it() {
    let fails = "case \"$3\" in npm:example-cli) exit 3 ;; esac";
    let dir = TempDir::new().unwrap();
    fake_mise(dir.path(), fails);
    let err = finder(&dir)
        .install_all(&npm(), &[], &MiseInstaller::none())
        .await
        .unwrap_err();
    assert_eq!(
        err,
        InstallError::AfterInstalling {
            installed: vec![InstallItem::node("node@lts")],
            error: Box::new(InstallError::Failed { status: Some(3) }),
        }
    );
    assert_eq!(
        err.to_string(),
        "mise failed (exit status 3). Installed before it failed: Node.js."
    );
    assert_eq!(
        mise_args(dir.path()).as_deref(),
        Some("use\n--global\nnode@lts\nuse\n--global\nnpm:example-cli\n")
    );

    // With mise installed by the same install: the two, in order.
    let (dir, home, work) = (
        TempDir::new().unwrap(),
        TempDir::new().unwrap(),
        TempDir::new().unwrap(),
    );
    let log = work.path().join("mise.log");
    let (_stand, mise) = serving(served_mise(&log, MISE_VERSION, fails), home.path()).await;
    let err = finder(&dir)
        .install_all(&npm(), &[], &mise)
        .await
        .unwrap_err();
    assert_eq!(
        err,
        InstallError::AfterInstalling {
            installed: vec![
                InstallItem::mise(MISE_VERSION, MISE_PLACE),
                InstallItem::node("node@lts")
            ],
            error: Box::new(InstallError::Failed { status: Some(3) }),
        }
    );
    assert_eq!(
        err.to_string(),
        "mise failed (exit status 3). Installed before it failed: mise 2026.11.9, Node.js."
    );
    assert!(home.path().join(".local/bin/mise").is_file(), "mise stays");
}

#[tokio::test]
async fn a_node_that_prints_a_new_version_but_fails_is_not_there() {
    let dir = TempDir::new().unwrap();
    fake_mise(dir.path(), "exit 0");
    let log = dir.path().join("node.log");
    script(
        dir.path(),
        "node",
        &format!("echo \"$*\" >> '{}'\necho v22.11.0\nexit 1", log.display()),
    );
    let done = finder(&dir)
        .install_all(&npm(), &[], &MiseInstaller::none())
        .await
        .unwrap();
    assert_eq!(fs::read_to_string(&log).unwrap(), "--version\n");
    assert_eq!(
        mise_args(dir.path()).as_deref(),
        Some("use\n--global\nnode@lts\nuse\n--global\nnpm:example-cli\n")
    );
    assert_eq!(
        done.installed,
        [
            InstallItem::node("node@lts"),
            InstallItem::command("GitHub CLI", "npm:example-cli")
        ]
    );
}

// A `node --version` that never ends is cut at the check's own 10 seconds
// and counts as not there: Node.js's install comes next (here one that runs
// past its 10 minutes, so the answer says which step it was).
#[tokio::test(start_paused = true)]
async fn a_node_whose_version_never_ends_is_not_there_after_the_check_s_limit() {
    let dir = TempDir::new().unwrap();
    // `exec`, so the processes that are killed are the ones sleeping.
    script(dir.path(), "node", "exec sleep 600");
    fake_mise(
        dir.path(),
        "case \"$3\" in node@lts) exec sleep 600 ;; esac",
    );
    let started = std::time::Instant::now();
    let virtual_start = tokio::time::Instant::now();

    let err = finder(&dir)
        .install_all(&npm(), &[], &MiseInstaller::none())
        .await
        .unwrap_err();

    assert_eq!(
        err,
        InstallError::NodeTimeout {
            label: "GitHub CLI".into()
        }
    );
    // The check's 10 seconds, then Node.js's 10 minutes.
    let elapsed = virtual_start.elapsed();
    assert!(
        elapsed >= Duration::from_secs(610) && elapsed < Duration::from_secs(611),
        "{elapsed:?}"
    );
    assert!(
        started.elapsed() < Duration::from_secs(60),
        "{:?}",
        started.elapsed()
    );
}

// The log tells a `mise use` that could not start for Node.js from one for
// the command.
#[tokio::test]
async fn a_mise_use_that_cannot_start_is_logged_with_its_step() {
    let logs = logs();
    let dir = TempDir::new().unwrap();
    // Executable, but its interpreter does not exist: exec fails.
    let mise = dir.path().join("mise");
    fs::write(&mise, "#!/nonexistent/smithagents-no-shell\n").unwrap();
    set_mode(&mise, 0o755);

    let node = finder(&dir)
        .install_all(&npm(), &[], &MiseInstaller::none())
        .await
        .unwrap_err();
    let command = finder(&dir)
        .install_all(&gh(), &[], &MiseInstaller::none())
        .await
        .unwrap_err();

    assert_eq!(
        node,
        InstallError::NodeFailed {
            label: "GitHub CLI".into(),
            status: None
        }
    );
    assert_eq!(command, InstallError::Failed { status: None });
    let text = String::from_utf8_lossy(&logs.0.lock().unwrap()).into_owned();
    for step in ["step=node", "step=command"] {
        assert!(
            text.lines().any(
                |line| line.contains("mise could not be started or followed")
                    && line.contains(step)
                    && line.contains("kind=NotFound")
            ),
            "{step}: {text}"
        );
    }
}

// ---------------------------------------------------------------- what an install would install
//
// The plan is asked of the same folders an install would search, and of an
// installer whose stand-in would fail any download: it runs nothing but
// `node --version`, downloads nothing and writes nothing.

/// Every name under `dir`, as a path relative to it, sorted; links are not
/// followed, and a folder that cannot be read is not looked into. A test's
/// own folder only.
fn tree(dir: &Path) -> Vec<String> {
    let mut names = Vec::new();
    let mut folders = vec![dir.to_path_buf()];
    while let Some(folder) = folders.pop() {
        let Ok(entries) = fs::read_dir(&folder) else {
            continue;
        };
        for entry in entries {
            let entry = entry.unwrap();
            let path = entry.path();
            names.push(path.strip_prefix(dir).unwrap().display().to_string());
            if entry.file_type().unwrap().is_dir() {
                folders.push(path);
            }
        }
    }
    names.sort();
    names
}

#[tokio::test]
async fn the_plan_names_what_an_install_would_install_and_installs_nothing() {
    let (dir, home) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    let stand = StandIn::start(|_| Reply::Status(500, "Internal Server Error")).await;
    let mise = MiseInstaller::loopback(stand.port, vec![release_of(b"unused")], home.path().into());
    // No mise in `dir`, and a node too old.
    fake_node(dir.path(), "v16.20.0");
    let before = (listing(home.path()), mise_args(dir.path()));

    assert_eq!(
        finder(&dir).install_plan(&npm(), &mise).await.unwrap(),
        [
            InstallItem::mise(MISE_VERSION, MISE_PLACE),
            InstallItem::node("node@lts"),
            InstallItem::command("GitHub CLI", "npm:example-cli")
        ]
    );
    assert_eq!(
        (listing(home.path()), mise_args(dir.path())),
        before,
        "the home's listing, its modes and mise's log are as they were"
    );

    fake_mise(dir.path(), "exit 0");
    fake_node(dir.path(), "v22.11.0");
    assert_eq!(
        finder(&dir).install_plan(&npm(), &mise).await.unwrap(),
        [InstallItem::command("GitHub CLI", "npm:example-cli")]
    );
    assert_eq!(
        finder(&dir).install_plan(&gh(), &mise).await.unwrap(),
        [InstallItem::command("GitHub CLI", "gh")]
    );
    assert_eq!(mise_args(dir.path()), None, "mise never ran");
    assert_eq!(
        fs::read_to_string(dir.path().join("node.log")).unwrap(),
        "--version\n--version\n",
        "gh's plan ran no node"
    );
    assert!(stand.paths().is_empty());
    assert!(!home.path().join(".local").exists());
    assert_eq!(tree(home.path()), Vec::<String>::new());
}

// `node` is usually a mise shim: the plan reads its version as a check does.
#[tokio::test]
async fn the_plan_reads_node_s_version_as_a_check_reads_one() {
    let dir = TempDir::new().unwrap();
    fake_mise(dir.path(), "exit 0");
    script(
        dir.path(),
        "node",
        &format!(
            "{}\necho v22.11.0",
            writes_mise_variables(dir.path(), "node")
        ),
    );
    let plan = finder(&dir)
        .install_plan(&npm(), &MiseInstaller::none())
        .await
        .unwrap();
    assert_eq!(
        plan,
        [InstallItem::command("GitHub CLI", "npm:example-cli")]
    );
    assert_eq!(
        mise_variables_seen(dir.path(), "node"),
        "false 1 /dev/null/mise\n"
    );
    assert_eq!(mise_args(dir.path()), None, "mise never ran");
}

#[tokio::test]
async fn the_plan_refuses_as_the_install_does_in_the_same_order() {
    // No mise; an installer with an empty table.
    let (dir, home) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    let stand = StandIn::start(|_| Reply::Status(500, "Internal Server Error")).await;
    let mise = MiseInstaller::loopback(stand.port, Vec::new(), home.path().into());
    let over = CommandOverride {
        flag: "--gh-bin".into(),
        to: OverrideTo::Path("/path/to/gh".into()),
    };
    let unspecified = decl("gh", None, &[("brew", "gh")]);

    assert_eq!(
        finder(&dir).install_plan(&unspecified, &mise).await,
        Err(InstallError::NoMiseSpec)
    );
    assert_eq!(
        finder(&dir)
            .with_override("gh", over.clone())
            .install_plan(&gh(), &mise)
            .await,
        Err(InstallError::Overridden {
            flag: "--gh-bin".into()
        })
    );
    assert_eq!(
        finder(&dir).install_plan(&gh(), &mise).await,
        Err(InstallError::MiseMissing {
            install_url: "https://mise.jdx.dev".into()
        })
    );
    // In that order: no spec before the flag, the flag before mise.
    assert_eq!(
        finder(&dir)
            .with_override("gh", over)
            .install_plan(&unspecified, &mise)
            .await,
        Err(InstallError::NoMiseSpec)
    );
    assert!(stand.paths().is_empty());
    assert_eq!(tree(home.path()), Vec::<String>::new());
}

// Under the daemon's switch the plan answers before `node` is looked up:
// `node`, usually a mise shim, is never run.
#[tokio::test]
async fn without_mise_looked_up_the_plan_runs_no_node() {
    let dir = TempDir::new().unwrap();
    fake_mise(dir.path(), "exit 0");
    fake_node(dir.path(), "v16.20.0");
    assert_eq!(
        finder(&dir)
            .never_looked_up("mise")
            .install_plan(&npm(), &MiseInstaller::none())
            .await,
        Err(InstallError::MiseMissing {
            install_url: "https://mise.jdx.dev".into()
        })
    );
    assert!(!dir.path().join("node.log").exists(), "node ran");
    assert_eq!(mise_args(dir.path()), None, "mise ran");
}

#[tokio::test]
async fn the_plan_refuses_as_the_post_would_where_the_daemon_has_no_home_folder() {
    // No mise; an installer whose table has this machine's release and whose
    // home is not there (then is a file).
    let (dir, place) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    let stand = StandIn::start(|_| Reply::Status(500, "Internal Server Error")).await;
    let home = place.path().join("home");
    let mise = MiseInstaller::loopback(stand.port, vec![release_of(b"unused")], home.clone());
    let no_home = InstallError::MiseInstall(MiseInstallError::Write(
        smithagents_plugin_host::WriteReason::NoHome,
    ));

    assert_eq!(
        finder(&dir).install_plan(&gh(), &mise).await,
        Err(no_home.clone())
    );
    fs::write(&home, "not a folder").unwrap();
    assert_eq!(
        finder(&dir).install_plan(&gh(), &mise).await,
        Err(no_home.clone())
    );
    assert_eq!(
        no_home.to_string(),
        "mise could not be written to ~/.local/bin (the daemon has no home folder); nothing was installed"
    );
    assert!(stand.paths().is_empty());
    assert_eq!(tree(place.path()), ["home"]);
    // The destination is asked before `node`: a refused one runs no node.
    fake_node(dir.path(), "v16.20.0");
    assert_eq!(
        finder(&dir).install_plan(&npm(), &mise).await,
        Err(no_home.clone())
    );
    assert!(!dir.path().join("node.log").exists(), "node ran");

    // With mise found, the home is not looked at: the plan is the command alone.
    fake_mise(dir.path(), "exit 0");
    assert_eq!(
        finder(&dir).install_plan(&gh(), &mise).await,
        Ok(vec![InstallItem::command("GitHub CLI", "gh")])
    );
    assert_eq!(mise_args(dir.path()), None, "mise never ran");
}

/// What a test sets up before it asks for a plan and then for the install.
#[derive(Debug, Clone, Copy)]
enum Situation {
    /// The command has no mise spec.
    NoSpec,
    /// A daemon flag gives the command's file.
    Overridden,
    /// No mise, and no release for this machine.
    NoRelease,
    /// No mise, and a home that is not there.
    NoHome,
    /// No mise, and no node.
    NoMise,
    /// mise, and a node too old.
    OldNode,
    /// mise, and a node new enough.
    NewNode,
}

// The plan and the install, in the same situations, say the same: what the
// plan says would be installed is what the install then installed, and a
// plan's refusal is the install's.
#[tokio::test]
async fn the_plan_says_what_the_install_then_installs() {
    use Situation::*;
    let command = InstallItem::command("GitHub CLI", "npm:example-cli");
    let node = InstallItem::node("node@lts");
    let cases = [
        (NoSpec, Err(InstallError::NoMiseSpec)),
        (
            Overridden,
            Err(InstallError::Overridden {
                flag: "--example-cli-bin".into(),
            }),
        ),
        (
            NoRelease,
            Err(InstallError::MiseMissing {
                install_url: "https://mise.jdx.dev".into(),
            }),
        ),
        (
            NoHome,
            Err(InstallError::MiseInstall(MiseInstallError::Write(
                smithagents_plugin_host::WriteReason::NoHome,
            ))),
        ),
        (
            NoMise,
            Ok(vec![
                InstallItem::mise(MISE_VERSION, MISE_PLACE),
                node.clone(),
                command.clone(),
            ]),
        ),
        (OldNode, Ok(vec![node.clone(), command.clone()])),
        (NewNode, Ok(vec![command.clone()])),
    ];
    for (situation, want) in cases {
        let (dir, home, work) = (
            TempDir::new().unwrap(),
            TempDir::new().unwrap(),
            TempDir::new().unwrap(),
        );
        let log = work.path().join("mise.log");
        let (stand, mut mise) =
            serving(served_mise(&log, MISE_VERSION, "exit 0"), home.path()).await;
        let mut asked = npm();
        let mut folders = finder(&dir);
        match situation {
            NoSpec => asked = decl("example-cli", None, &[("brew", "example-cli")]),
            Overridden => {
                folders = folders.with_override(
                    "example-cli",
                    CommandOverride {
                        flag: "--example-cli-bin".into(),
                        to: OverrideTo::Path("/path/to/example-cli".into()),
                    },
                )
            }
            NoRelease => mise = MiseInstaller::loopback(stand.port, Vec::new(), home.path().into()),
            NoHome => {
                let release = mise.release().into_iter().copied().collect();
                mise = MiseInstaller::loopback(stand.port, release, home.path().join("gone"))
            }
            NoMise => {}
            OldNode => {
                fake_mise(dir.path(), "exit 0");
                fake_node(dir.path(), "v16.20.0");
            }
            NewNode => {
                fake_mise(dir.path(), "exit 0");
                fake_node(dir.path(), "v22.11.0");
            }
        }
        let unchanged = || {
            (
                listing(home.path()),
                mise_args(dir.path()),
                fs::read_to_string(&log).ok(),
                stand.paths(),
            )
        };
        let before = unchanged();

        let plan = folders.install_plan(&asked, &mise).await;

        assert_eq!(
            unchanged(),
            before,
            "{situation:?}: the plan changed nothing"
        );
        assert_eq!(plan, want, "{situation:?}: the plan");
        let done = folders
            .install_all(&asked, &[], &mise)
            .await
            .map(|done| done.installed);
        assert_eq!(done, want, "{situation:?}: the install");
    }
}

/// `dir` itself and every name under it ([`tree`]), each with its kind, its
/// mode and a link's target: what a plan must leave as it was.
fn listing(dir: &Path) -> Vec<String> {
    std::iter::once(String::new())
        .chain(tree(dir))
        .map(|name| {
            let path = dir.join(&name);
            let meta = fs::symlink_metadata(&path).unwrap();
            format!(
                "{name} {:?} {:o} {:?}",
                meta.file_type(),
                meta.permissions().mode(),
                fs::read_link(&path).ok()
            )
        })
        .collect()
}

/// `<home>/.local/bin`, made.
fn made_bin(home: &Path) -> PathBuf {
    let bin = home.join(".local/bin");
    fs::create_dir_all(&bin).unwrap();
    bin
}

/// Gives the test's home (or the folder holding it), its `~/.local` and its
/// `~/.local/bin` modes a test can remove again.
fn removable(place: &Path) {
    set_mode(place, 0o700);
    let local = place.join(".local");
    for folder in [local.clone(), local.join("bin")] {
        if fs::symlink_metadata(&folder).is_ok_and(|meta| meta.is_dir()) {
            set_mode(&folder, 0o755);
        }
    }
}

// Where mise would be installed, the plan answers what the install would
// answer before it asks the network, with the same refusal, and changes
// nothing: no folder made, no mode changed, no request made. A home with no
// `~/.local` at all, or no `~/.local/bin`, is planned as an install of mise.
#[tokio::test]
async fn the_plan_refuses_as_the_install_does_before_it_asks_the_network() {
    use smithagents_plugin_host::{MiseFolder, WriteReason};
    type Setup = fn(&Path) -> PathBuf;
    type Planned = Result<Vec<InstallItem>, InstallError>;

    let refused = |reason| Err(InstallError::MiseInstall(MiseInstallError::Write(reason)));
    let planned = Ok(vec![
        InstallItem::mise(MISE_VERSION, MISE_PLACE),
        InstallItem::command("GitHub CLI", "gh"),
    ]);
    let cases: Vec<(&str, Setup, Planned)> = vec![
        (
            "no home",
            |place| place.join("gone"),
            refused(WriteReason::NoHome),
        ),
        (
            "a file named mise",
            |home| {
                fs::write(made_bin(home).join("mise"), "#!/bin/sh\n").unwrap();
                home.into()
            },
            refused(WriteReason::NotOurs),
        ),
        (
            "a link named mise",
            |home| {
                fs::write(home.join("elsewhere"), "#!/bin/sh\n").unwrap();
                std::os::unix::fs::symlink(home.join("elsewhere"), made_bin(home).join("mise"))
                    .unwrap();
                home.into()
            },
            refused(WriteReason::NotOurs),
        ),
        (
            "a dangling link named mise",
            |home| {
                std::os::unix::fs::symlink("/path/to/nothing", made_bin(home).join("mise"))
                    .unwrap();
                home.into()
            },
            refused(WriteReason::NotOurs),
        ),
        (
            "a folder named mise",
            |home| {
                fs::create_dir(made_bin(home).join("mise")).unwrap();
                home.into()
            },
            refused(WriteReason::NotOurs),
        ),
        (
            "a home others can write",
            |home| {
                set_mode(home, 0o777);
                home.into()
            },
            refused(WriteReason::OthersCanWrite(MiseFolder::Home)),
        ),
        (
            "a ~/.local others can write",
            |home| {
                made_bin(home);
                set_mode(&home.join(".local"), 0o777);
                home.into()
            },
            refused(WriteReason::OthersCanWrite(MiseFolder::Local)),
        ),
        (
            "a ~/.local/bin others can write",
            |home| {
                set_mode(&made_bin(home), 0o777);
                home.into()
            },
            refused(WriteReason::OthersCanWrite(MiseFolder::Bin)),
        ),
        (
            "a ~/.local that is a file",
            |home| {
                fs::write(home.join(".local"), "").unwrap();
                home.into()
            },
            refused(WriteReason::FileSystem),
        ),
        (
            "a ~/.local/bin that is a dangling link",
            |home| {
                fs::create_dir(home.join(".local")).unwrap();
                std::os::unix::fs::symlink("/path/to/nothing", home.join(".local/bin")).unwrap();
                home.into()
            },
            refused(WriteReason::FileSystem),
        ),
        (
            "a ~/.local no one can search",
            |home| {
                made_bin(home);
                set_mode(&home.join(".local"), 0o000);
                home.into()
            },
            refused(WriteReason::PermissionDenied),
        ),
        (
            "a dangling link for ~/.local",
            |home| {
                std::os::unix::fs::symlink("/path/to/nothing", home.join(".local")).unwrap();
                home.into()
            },
            refused(WriteReason::FileSystem),
        ),
        (
            "a home no one can write, with no ~/.local",
            |home| {
                set_mode(home, 0o500);
                home.into()
            },
            refused(WriteReason::PermissionDenied),
        ),
        (
            "a ~/.local no one can write, with no bin",
            |home| {
                fs::create_dir(home.join(".local")).unwrap();
                set_mode(&home.join(".local"), 0o555);
                home.into()
            },
            refused(WriteReason::PermissionDenied),
        ),
        (
            "a ~/.local/bin no one can write",
            |home| {
                set_mode(&made_bin(home), 0o555);
                home.into()
            },
            refused(WriteReason::PermissionDenied),
        ),
        ("no ~/.local", |home| home.into(), planned.clone()),
        (
            "a ~/.local without bin",
            |home| {
                fs::create_dir(home.join(".local")).unwrap();
                home.into()
            },
            planned.clone(),
        ),
        // The install's `make_folder` sets a mode only on a folder it made:
        // the plan never sets one.
        (
            "a ~/.local and a ~/.local/bin at 0700",
            |home| {
                let bin = made_bin(home);
                set_mode(&home.join(".local"), 0o700);
                set_mode(&bin, 0o700);
                home.into()
            },
            planned,
        ),
    ];
    // Root may search and write any folder: these refusals cannot be made.
    let needs_rights = [
        "a ~/.local no one can search",
        "a home no one can write, with no ~/.local",
        "a ~/.local no one can write, with no bin",
        "a ~/.local/bin no one can write",
    ];
    for (what, setup, want) in cases {
        if needs_rights.contains(&what) && rustix::process::geteuid().is_root() {
            eprintln!("skipped, the tests run as root: {what}");
            continue;
        }
        let (dir, place, work) = (
            TempDir::new().unwrap(),
            TempDir::new().unwrap(),
            TempDir::new().unwrap(),
        );
        let home = setup(place.path());
        let bytes = served_mise(&work.path().join("mise.log"), MISE_VERSION, "exit 0");
        let file = bytes.clone();
        let stand = StandIn::start(move |_| Reply::File(file.clone())).await;
        let mise = MiseInstaller::loopback(stand.port, vec![release_of(&bytes)], home);
        let before = listing(place.path());

        let plan = finder(&dir).install_plan(&gh(), &mise).await;
        let (after, asked) = (listing(place.path()), stand.paths());
        let done = finder(&dir)
            .install_all(&gh(), &[], &mise)
            .await
            .map(|done| done.installed);
        // Before any assertion, so that a failing one leaves nothing behind.
        removable(place.path());

        assert_eq!(after, before, "{what}: the plan changed nothing");
        assert!(asked.is_empty(), "{what}: the plan asked the network");
        assert_eq!(plan, want, "{what}: the plan");
        assert_eq!(done, want, "{what}: the install");
        if want.is_err() {
            assert!(
                stand.paths().is_empty(),
                "{what}: the install asked the network"
            );
        }
    }
}

// After "something named mise is there" the install looks mise up again and
// goes on with a mise the lookup now finds; the plan looks mise up first.
// The two agree when nothing is named mise, when a mise the lookup accepts is
// there, and when a file the lookup refuses is.
#[tokio::test]
async fn the_plan_and_the_install_agree_on_what_is_named_mise() {
    let command = InstallItem::command("GitHub CLI", "gh");
    for (what, mode, want) in [
        (
            "nothing there",
            None,
            Ok(vec![
                InstallItem::mise(MISE_VERSION, MISE_PLACE),
                command.clone(),
            ]),
        ),
        (
            "a mise the lookup accepts",
            Some(0o755),
            Ok(vec![command.clone()]),
        ),
        (
            "a file the lookup refuses",
            Some(0o777),
            Err(InstallError::MiseInstall(MiseInstallError::Write(
                smithagents_plugin_host::WriteReason::NotOurs,
            ))),
        ),
    ] {
        let (dir, home, work) = (
            TempDir::new().unwrap(),
            TempDir::new().unwrap(),
            TempDir::new().unwrap(),
        );
        let bin = home.path().join(".local/bin");
        let theirs = work.path().join("theirs.log");
        if let Some(mode) = mode {
            let at = made_bin(home.path()).join("mise");
            fs::write(
                &at,
                format!("#!/bin/sh\necho \"$*\" >> '{}'\n", theirs.display()),
            )
            .unwrap();
            set_mode(&at, mode);
        }
        let both = CommandFinder::new(vec![dir.path().into(), bin]);
        let (_stand, mise) = serving(
            served_mise(&work.path().join("mise.log"), MISE_VERSION, "exit 0"),
            home.path(),
        )
        .await;
        let before = listing(home.path());

        let plan = both.install_plan(&gh(), &mise).await;

        assert_eq!(
            listing(home.path()),
            before,
            "{what}: the plan changed nothing"
        );
        assert!(!theirs.exists(), "{what}: the plan ran a mise");
        assert_eq!(plan, want, "{what}: the plan");
        let done = both
            .install_all(&gh(), &[], &mise)
            .await
            .map(|done| done.installed);
        assert_eq!(done, want, "{what}: the install");
    }
}

#[tokio::test]
async fn ambient_secrets_are_stripped_and_extra_allowlists_are_strictly_scoped() {
    let _aws = EnvVar::set("AWS_SECRET_ACCESS_KEY", "aws-ambient-5ecret");
    let _openai = EnvVar::set("OPENAI_API_KEY", "sk-openai-ambient-5ecret");
    let _anthropic = EnvVar::set("ANTHROPIC_API_KEY", "sk-ant-ambient-5ecret");
    let _npm = EnvVar::set("NPM_TOKEN", "npm-ambient-5ecret");
    let _gh_tok = EnvVar::set("GH_TOKEN", "ghp-ambient-5ecret");
    let _github_tok = EnvVar::set("GITHUB_TOKEN", "ghs-ambient-5ecret");
    let _gh_host = EnvVar::set("GH_HOST", "ambient.github.example");
    let _gh_cfg = EnvVar::set("GH_CONFIG_DIR", "/ambient/gh-cfg");
    let _op_tok = EnvVar::set("OP_SERVICE_ACCOUNT_TOKEN", "ops-ambient-5ecret");
    let _op_acct = EnvVar::set("OP_ACCOUNT", "acme.1password.com");
    let _mise_data = EnvVar::set("MISE_DATA_DIR", "/ambient/mise-data");
    let _smith = EnvVar::set("SMITHAGENTS_SECRET_ALLOW__TOK", "smith-ambient-5ecret");

    let (dir, work, home) = (
        TempDir::new().unwrap(),
        TempDir::new().unwrap(),
        TempDir::new().unwrap(),
    );
    let d = dir.path().display();

    script(
        dir.path(),
        "work",
        &format!("env > '{d}/work.env'; echo ok"),
    );
    script(
        dir.path(),
        "gh",
        &format!(
            "case \"$1\" in\n\
             --version) env > '{d}/gh-ver.env'; echo gh version 2.41.0 ;;\n\
             *) env > '{d}/gh-run.env'; echo ok ;;\n\
             esac"
        ),
    );
    script(
        dir.path(),
        "op",
        &format!(
            "case \"$1\" in\n\
             whoami) env > '{d}/op-provider.env'; echo signed-in ;;\n\
             read) env > '{d}/op-secret.env'; echo op-resolved-5ecret ;;\n\
             esac"
        ),
    );
    fake_mise(dir.path(), &format!("env > '{d}/mise-install.env'"));

    let f = finder(&dir);
    let declared = vec![("PLUGIN_SECRET".to_string(), Secret::new("declared-5ecret"))];

    // 1. Unrelated plugin command (`work`): gets baseline + declared, never AWS/OPENAI/GH/OP/MISE ambient.
    f.run_with_secrets("work", run_in(&[], work.path(), &[]), &declared)
        .await
        .unwrap();
    let work_env = fs::read_to_string(dir.path().join("work.env")).unwrap();
    let work_names = env_names(&dir.path().join("work.env"));
    assert!(work_names.iter().any(|n| n == "PATH"));
    assert!(work_names.iter().any(|n| n == "HOME"));
    assert!(work_env.contains("PLUGIN_SECRET=declared-5ecret"));
    for forbidden in [
        "AWS_SECRET_ACCESS_KEY",
        "OPENAI_API_KEY",
        "ANTHROPIC_API_KEY",
        "NPM_TOKEN",
        "GH_TOKEN",
        "GITHUB_TOKEN",
        "GH_HOST",
        "GH_CONFIG_DIR",
        "OP_SERVICE_ACCOUNT_TOKEN",
        "OP_ACCOUNT",
        "MISE_DATA_DIR",
        "SMITHAGENTS_SECRET_ALLOW__TOK",
    ] {
        assert!(
            !work_names.iter().any(|n| n == forbidden),
            "work leaked {forbidden}"
        );
    }

    // 2. `gh`: gets GH_CONFIG_DIR (and declared GH_TOKEN when explicitly supplied), never ambient tokens or OP_*.
    let gh_declared = vec![("GH_TOKEN".to_string(), Secret::new("explicit-gh-5ecret"))];
    f.run_with_secrets("gh", run_in(&[], work.path(), &[]), &gh_declared)
        .await
        .unwrap();
    let gh_env = fs::read_to_string(dir.path().join("gh-run.env")).unwrap();
    let gh_names = env_names(&dir.path().join("gh-run.env"));
    assert!(gh_env.contains("GH_CONFIG_DIR=/ambient/gh-cfg"));
    assert!(gh_env.contains("GH_TOKEN=explicit-gh-5ecret"));
    for forbidden in [
        "AWS_SECRET_ACCESS_KEY",
        "OPENAI_API_KEY",
        "GITHUB_TOKEN",
        "GH_HOST",
        "OP_SERVICE_ACCOUNT_TOKEN",
        "OP_ACCOUNT",
        "MISE_DATA_DIR",
    ] {
        assert!(
            !gh_names.iter().any(|n| n == forbidden),
            "gh leaked {forbidden}"
        );
    }

    // 3. Secret provider & secret() & secret_from_argv(): get OP_* allowlist, never AWS/GH_CONFIG_DIR.
    f.run_provider("op", run_in(&["whoami".into()], work.path(), &[]), &[])
        .await
        .unwrap();
    let op_prov_env = fs::read_to_string(dir.path().join("op-provider.env")).unwrap();
    let op_prov_names = env_names(&dir.path().join("op-provider.env"));
    assert!(op_prov_env.contains("OP_SERVICE_ACCOUNT_TOKEN=ops-ambient-5ecret"));
    assert!(op_prov_env.contains("OP_ACCOUNT=acme.1password.com"));
    for forbidden in ["AWS_SECRET_ACCESS_KEY", "GH_CONFIG_DIR", "GH_TOKEN"] {
        assert!(
            !op_prov_names.iter().any(|n| n == forbidden),
            "op provider leaked {forbidden}"
        );
    }

    let sec = f
        .secret("op", &["read".into(), "op://v/i/f".into()])
        .await
        .unwrap()
        .unwrap();
    assert_eq!(sec.expose(), "op-resolved-5ecret");
    let op_sec_env = fs::read_to_string(dir.path().join("op-secret.env")).unwrap();
    let op_sec_names = env_names(&dir.path().join("op-secret.env"));
    assert!(op_sec_env.contains("OP_SERVICE_ACCOUNT_TOKEN=ops-ambient-5ecret"));
    assert!(!op_sec_names.iter().any(|n| n == "AWS_SECRET_ACCESS_KEY"));
    assert!(!op_sec_names.iter().any(|n| n == "GH_CONFIG_DIR"));

    let argv_dump = dir.path().join("argv.env");
    let cmd = vec![
        "/bin/sh".into(),
        "-c".into(),
        format!("env > '{}'; echo argv-tok", argv_dump.display()),
    ];
    assert_eq!(
        secret_from_argv(&cmd).await.unwrap().unwrap().expose(),
        "argv-tok"
    );
    let argv_env = fs::read_to_string(&argv_dump).unwrap();
    let argv_names = env_names(&argv_dump);
    assert!(argv_env.contains("OP_SERVICE_ACCOUNT_TOKEN=ops-ambient-5ecret"));
    assert!(!argv_names.iter().any(|n| n == "AWS_SECRET_ACCESS_KEY"));
    assert!(!argv_names.iter().any(|n| n == "OPENAI_API_KEY"));
    assert!(!argv_names.iter().any(|n| n == "GH_CONFIG_DIR"));

    // 4. `gh --version` and `mise use`: never see GH_CONFIG_DIR, OP_*, AWS_*, or ambient MISE_DATA_DIR.
    f.check(&decl("gh", Some("2.40.0"), &[])).await;
    let gh_ver_names = env_names(&dir.path().join("gh-ver.env"));
    for forbidden in [
        "AWS_SECRET_ACCESS_KEY",
        "GH_CONFIG_DIR",
        "OP_SERVICE_ACCOUNT_TOKEN",
        "MISE_DATA_DIR",
    ] {
        assert!(
            !gh_ver_names.iter().any(|n| n == forbidden),
            "gh --version leaked {forbidden}"
        );
    }

    let (_stand, _mise) = serving(
        served_mise(&work.path().join("mise.log"), MISE_VERSION, "exit 0"),
        home.path(),
    )
    .await;
    f.install(&decl("gh", None, &[("mise", "gh")]))
        .await
        .unwrap();
    let mise_names = env_names(&dir.path().join("mise-install.env"));
    for forbidden in [
        "AWS_SECRET_ACCESS_KEY",
        "GH_CONFIG_DIR",
        "OP_SERVICE_ACCOUNT_TOKEN",
    ] {
        assert!(
            !mise_names.iter().any(|n| n == forbidden),
            "mise leaked {forbidden}"
        );
    }
    let mise_env = fs::read_to_string(dir.path().join("mise-install.env")).unwrap();
    assert!(!mise_env.contains("MISE_DATA_DIR=/ambient/mise-data"));
}

#[test]
fn trust_checks_enforce_ancestors_symlink_targets_and_sticky_tmp() {
    let root = TempDir::new().unwrap();
    let r = root.path();

    // 1. A 0755 leaf directory under a 0777 ancestor is untrusted.
    let bad_parent = r.join("bad_parent");
    let nested_bin = bad_parent.join("bin");
    fs::create_dir_all(&nested_bin).unwrap();
    script(&nested_bin, "tool", "exit 0");
    set_mode(&nested_bin, 0o755);
    set_mode(&bad_parent, 0o777);
    assert_eq!(
        CommandFinder::new(vec![nested_bin]).find("tool"),
        None,
        "world-writable ancestor must taint child bin"
    );

    // 2. A symlink in a trusted 0755 bin pointing into an untrusted 0777 target dir is rejected.
    let trusted_bin = r.join("trusted_bin");
    let attacker_dir = r.join("attacker_777");
    fs::create_dir_all(&trusted_bin).unwrap();
    fs::create_dir_all(&attacker_dir).unwrap();
    set_mode(&trusted_bin, 0o755);
    let attacker_exe = script(&attacker_dir, "foo_755", "exit 0");
    set_mode(&attacker_dir, 0o777);
    std::os::unix::fs::symlink(&attacker_exe, trusted_bin.join("gh")).unwrap();
    assert_eq!(
        CommandFinder::new(vec![trusted_bin.clone()]).find("gh"),
        None,
        "symlink into untrusted target directory must be rejected"
    );

    // 3. Symlink loops are rejected cleanly within hop limit.
    let link_a = trusted_bin.join("loop_a");
    let link_b = trusted_bin.join("loop_b");
    std::os::unix::fs::symlink(&link_b, &link_a).unwrap();
    std::os::unix::fs::symlink(&link_a, &link_b).unwrap();
    assert_eq!(
        CommandFinder::new(vec![trusted_bin.clone()]).find("loop_a"),
        None
    );

    // 4. Shared-group 0775 directory emits actionable chmod g-w diagnostic when skipped.
    let logs = logs();
    let group_dir = r.join("shared_775");
    fs::create_dir_all(&group_dir).unwrap();
    let g_exe = script(&group_dir, "brew_tool", "exit 0");
    set_mode(&group_dir, 0o775);
    if !group_writable_is_kept(&group_dir) {
        assert_eq!(
            CommandFinder::new(vec![group_dir.clone()]).find("brew_tool"),
            None
        );
        let text = String::from_utf8_lossy(&logs.0.lock().unwrap()).into_owned();
        assert!(
            text.contains(
                "found in a group-writable directory; tighten permissions with chmod g-w"
            ),
            "missing chmod g-w diagnostic: {text}"
        );
        set_mode(&group_dir, 0o755);
        assert_eq!(
            CommandFinder::new(vec![group_dir]).find("brew_tool"),
            Some(g_exe)
        );
    }

    // 5. Root-owned sticky `/tmp` works as an ancestor for a user-owned dir, never as leaf itself.
    let tmp_dir = tempfile::TempDir::new_in("/tmp").unwrap();
    let tmp_bin = tmp_dir.path().join("bin");
    fs::create_dir_all(&tmp_bin).unwrap();
    set_mode(&tmp_bin, 0o755);
    let tmp_exe = script(&tmp_bin, "tmp_ok", "exit 0");
    assert_eq!(
        CommandFinder::new(vec![tmp_bin]).find("tmp_ok"),
        Some(tmp_exe)
    );
    // `/tmp` itself as a search directory must be refused even if an executable exists there.
    let leaf_in_tmp = PathBuf::from("/tmp");
    assert_eq!(
        CommandFinder::new(vec![leaf_in_tmp]).find("definitely_not_trusted_leaf"),
        None
    );
}

#[tokio::test]
async fn private_mise_home_isolates_config_and_searches_private_shims_first() {
    use std::os::unix::fs::PermissionsExt;

    let root = TempDir::new().unwrap();
    let smith_home = root.path().join("smith-home");
    let user_shims = root.path().join("user-home/.local/share/mise/shims");
    let tools_bin = root.path().join("bin");
    fs::create_dir_all(&user_shims).unwrap();
    fs::create_dir_all(&tools_bin).unwrap();
    let user_gh = script(&user_shims, "gh", "echo user-gh");

    let env_dump = root.path().join("mise-use.env");
    fake_mise(
        &tools_bin,
        &format!(
            "env > '{}'\n\
             mkdir -p \"$MISE_DATA_DIR/shims\"\n\
             printf '#!/bin/sh\\necho gh version 2.41.0\\n' > \"$MISE_DATA_DIR/shims/gh\"\n\
             chmod 0755 \"$MISE_DATA_DIR/shims/gh\"",
            env_dump.display()
        ),
    );

    let f = CommandFinder::new(vec![tools_bin.clone(), user_shims.clone()])
        .with_mise_home(smith_home.clone());
    assert_eq!(f.find("gh"), Some(user_gh));

    let state = f
        .install(&decl("gh", Some("2.40.0"), &[("mise", "gh")]))
        .await
        .unwrap();
    let expected_shims = smith_home.join("mise/data/shims");
    assert_eq!(
        state,
        CommandState::Ready {
            path: expected_shims.join("gh"),
            version: Some(semver::Version::new(2, 41, 0)),
        }
    );
    assert_eq!(f.find("gh"), Some(expected_shims.join("gh")));

    // Verify 0700 isolated directory permissions and MISE_* env vars.
    let mise_root = smith_home.join("mise");
    assert_eq!(
        fs::metadata(&mise_root).unwrap().permissions().mode() & 0o777,
        0o700
    );
    for sub in ["data", "config", "cache", "state"] {
        assert_eq!(
            fs::metadata(mise_root.join(sub))
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o700,
            "{sub}"
        );
    }
    let dumped = fs::read_to_string(&env_dump).unwrap();
    assert!(dumped.contains(&format!("MISE_DATA_DIR={}/data\n", mise_root.display())));
    assert!(dumped.contains(&format!("MISE_CONFIG_DIR={}/config\n", mise_root.display())));
    assert!(dumped.contains(&format!("MISE_CACHE_DIR={}/cache\n", mise_root.display())));
    assert!(dumped.contains(&format!("MISE_STATE_DIR={}/state\n", mise_root.display())));
    assert!(dumped.contains(&format!(
        "MISE_GLOBAL_CONFIG_FILE={}/config/config.toml\n",
        mise_root.display()
    )));
    assert!(!root.path().join("user-home/.config/mise").exists());

    // Failing mise_use drains large stdout/stderr concurrently without deadlocking
    // and logs a sanitized stderr tail while keeping InstallError output-free.
    let logs = logs();
    fake_mise(
        &tools_bin,
        "head -c 100000 /dev/zero | tr '\\0' 'o'\n\
         head -c 10000 /dev/zero | tr '\\0' 'e' >&2\n\
         printf '\\033[31mMARKER_STDERR_TAIL\\n' >&2\n\
         exit 7",
    );
    let fail_finder = CommandFinder::new(vec![tools_bin]).with_mise_home(smith_home);
    let err = fail_finder
        .install(&decl("gh", None, &[("mise", "gh")]))
        .await
        .unwrap_err();
    assert_eq!(err, InstallError::Failed { status: Some(7) });
    assert!(!err.to_string().contains("MARKER_STDERR_TAIL"));
    let log_text = String::from_utf8_lossy(&logs.0.lock().unwrap()).into_owned();
    assert!(log_text.contains("mise use failed"), "{log_text}");
    assert!(log_text.contains("MARKER_STDERR_TAIL"), "{log_text}");
    assert!(
        !log_text.contains('\x1b'),
        "control char leaked: {log_text}"
    );
}
