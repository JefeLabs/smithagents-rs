//! Command-line programs: finding them on an injected search path, checking
//! their version, installing them through a fake `mise`, and using one as a
//! secret source. Every executable here is a shell script the test writes
//! into a temporary directory; nothing installed on the machine is found or
//! run. Each test that sets an environment variable uses a name no other test
//! reads or writes.
#![cfg(unix)]

use std::collections::HashMap;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use smithagents_plugin_host::{
    secret_from_argv, CommandFinder, CommandRun, CommandRunError, CommandState, InstallError,
    MissingReason, Secret, MISE_INSTALL_URL,
};
use smithagents_plugin_protocol::CommandDecl;
use tempfile::TempDir;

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
async fn a_version_that_cannot_be_read_is_missing_only_when_a_minimum_is_set() {
    let dir = TempDir::new().unwrap();
    let path = fake_gh(dir.path(), "gh development build\\n");
    let f = finder(&dir);
    assert_eq!(
        f.check(&decl("gh", Some("2.40.0"), &[])).await,
        CommandState::Missing {
            reason: MissingReason::UnreadableVersion
        }
    );
    assert_eq!(
        f.check(&decl("gh", None, &[])).await,
        CommandState::Ready {
            path,
            version: None
        }
    );

    // Neither is a version the command failed to print.
    script(dir.path(), "gh", "echo 'gh version 2.41.0'; exit 1");
    assert_eq!(
        f.check(&decl("gh", Some("2.40.0"), &[])).await,
        CommandState::Missing {
            reason: MissingReason::UnreadableVersion
        }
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
    // Group-writable is allowed for a directory the current user owns.
    let mine = root.path().join("mine");
    fs::create_dir(&mine).unwrap();
    let gh = script(&mine, "gh", "exit 0");
    set_mode(&mine, 0o775);
    assert_eq!(CommandFinder::new(vec![mine]).find("gh"), Some(gh));
}

#[test]
fn an_executable_its_group_can_write_is_refused() {
    let dir = TempDir::new().unwrap();
    let gh = script(dir.path(), "gh", "exit 0");
    set_mode(&gh, 0o775);
    assert_eq!(finder(&dir).find("gh"), None);
    set_mode(&gh, 0o755);
    assert_eq!(finder(&dir).find("gh"), Some(gh));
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
        CommandState::Missing {
            reason: MissingReason::UnreadableVersion
        }
    );
    let err = finder(&dir)
        .secret("gh", &["auth".into(), "token".into()])
        .await
        .unwrap_err();
    assert_eq!(err, CommandRunError::TooMuchOutput);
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
    assert_eq!(err, CommandRunError::TooMuchOutput);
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

/// A thread that sets and removes two `SMITHAGENTS_*` variables until it is
/// dropped: then it is stopped and joined, also when an assertion fails
/// first, so it never spins on the environment's lock for the rest of the
/// test binary. Each pass removes both before it looks at `stop`.
struct Setter {
    stop: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Setter {
    fn start() -> Setter {
        let stop = Arc::new(AtomicBool::new(false));
        let thread = std::thread::spawn({
            let stop = Arc::clone(&stop);
            move || {
                while !stop.load(Ordering::Relaxed) {
                    std::env::set_var("SMITHAGENTS_SECRET_RACE_A1__TOKEN", "race-5ecret");
                    std::env::set_var("SMITHAGENTS_TEST_RACE_A1", "race-5ecret");
                    std::env::remove_var("SMITHAGENTS_SECRET_RACE_A1__TOKEN");
                    std::env::remove_var("SMITHAGENTS_TEST_RACE_A1");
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
    let setter = Setter::start();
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
        Err(CommandRunError::TooMuchOutput)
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
