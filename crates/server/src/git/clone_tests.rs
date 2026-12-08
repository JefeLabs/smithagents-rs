use super::*;

#[test]
fn failed_keeps_the_last_line_and_knows_a_refusal_and_a_missing_repository() {
    let missing = "remote: Repository not found.\nfatal: repository 'https://git.example.com/octo/alpha.git/' not found\n";
    assert!(matches!(
        failed(missing, Some(128)),
        CloneError::Failed { ref line, not_found: true }
            if line == "fatal: repository 'https://git.example.com/octo/alpha.git/' not found"
    ));
    assert!(matches!(
        failed(
            "fatal: Authentication failed for 'https://git.example.com/'\n",
            Some(128)
        ),
        CloneError::Refused
    ));
    assert!(matches!(
        failed("", Some(128)),
        CloneError::Failed { ref line, not_found: false } if line == "git ended with exit status 128"
    ));
    let CloneError::Failed { line, .. } = failed(&"x".repeat(500), Some(1)) else {
        panic!("a long line was not a failure")
    };
    assert_eq!(line.chars().count(), LINE_MAX);
}

#[test]
fn the_error_prints_its_variant_and_nothing_a_line_holds() {
    let failed = CloneError::Failed {
        line: "https://git.example.com/octo/alpha.git".into(),
        not_found: true,
    };
    assert_eq!(format!("{failed:?}"), "Failed");
    assert_eq!(format!("{:?}", CloneError::HooksWouldRun), "HooksWouldRun");
    assert_eq!(format!("{:?}", CloneError::Refused), "Refused");
}

/// Runs the real `git` of `program` in `dir` with the scratch `home`, as a test of the
/// clone's own, never reading the developer's configuration.
fn run_git(program: &Path, version: &str, home: &Path, dir: &Path, args: &[&str]) {
    let out = std::process::Command::new(program)
        .current_dir(dir)
        .env("HOME", home)
        .env("XDG_CONFIG_HOME", home.join(".config"))
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("LC_ALL", "C")
        .env_remove("GIT_CONFIG_GLOBAL")
        .env_remove("GIT_DIR")
        .args([
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.invalid",
        ])
        .args(ISOLATED_CONFIG)
        .args(args)
        .output()
        .unwrap_or_else(|e| panic!("{version}: git {args:?} did not start: {e}"));
    assert!(
        out.status.success(),
        "{version}: git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn the_clone_events_are_every_event_its_calls_fire() {
    for (git, version) in programs_to_test() {
        if !runs_hooks_from_configuration(&version) {
            println!("{git:?} ({version}) runs no hook from configuration: nothing to find");
            continue;
        }
        let tmp = tempfile::tempdir().unwrap_or_else(|e| panic!("no scratch folder: {e}"));
        let root = tmp
            .path()
            .canonicalize()
            .unwrap_or_else(|e| panic!("no canonical path: {e}"));
        let home = root.join("home");
        std::fs::create_dir(&home).unwrap_or_else(|e| panic!("no home: {e}"));
        let run = |dir: &Path, args: &[&str]| run_git(&git, &version, &home, dir, args);
        run(&root, &["init", "--quiet", "-b", "trunk", "work"]);
        run(
            &root.join("work"),
            &["commit", "--quiet", "--allow-empty", "-m", "one"],
        );
        run(&root, &["clone", "--quiet", "--bare", "work", "remote.git"]);
        run(&root, &["init", "--quiet", "-b", "main", "repo"]);
        let repo = root.join("repo");
        let marks = root.join("marks");
        for event in HOOK_EVENTS {
            run(
                &repo,
                &["config", &format!("hook.mark-{event}.event"), event],
            );
            run(
                &repo,
                &[
                    "config",
                    &format!("hook.mark-{event}.command"),
                    &format!("echo {event} >> '{}'", marks.display()),
                ],
            );
        }
        run(
            &repo,
            &[
                "config",
                "remote.origin.url",
                &root.join("remote.git").display().to_string(),
            ],
        );
        run(
            &repo,
            &[
                "config",
                "remote.origin.fetch",
                "+refs/heads/*:refs/remotes/origin/*",
            ],
        );
        for call in [
            &["ls-remote", "--symref", "origin", "HEAD"][..],
            &["fetch", "--no-recurse-submodules", "origin"],
            &["branch", "--track", "trunk", "refs/remotes/origin/trunk"],
            &[
                "symbolic-ref",
                "refs/remotes/origin/HEAD",
                "refs/remotes/origin/trunk",
            ],
            &["symbolic-ref", "HEAD", "refs/heads/trunk"],
        ] {
            run(&repo, call);
        }
        let fired = std::fs::read_to_string(&marks).unwrap_or_default();
        // Git appends the transaction's state to a hook's command: the first word is the event.
        let fired: std::collections::BTreeSet<&str> = fired
            .lines()
            .filter_map(|line| line.split_whitespace().next())
            .collect();
        println!("{version}: the events that fired: {fired:?}");
        assert!(
            fired.contains("reference-transaction"),
            "{version}: no configured hook ran: {fired:?}"
        );
        assert!(
            fired.iter().all(|event| CLONE_EVENTS.contains(event)),
            "{version}: an event the clone does not ask about fired: {fired:?}"
        );
    }
}

/// A scratch world for one git: its own `HOME` (the global file the test writes), a stand-in
/// the code under test runs as git (it exports that `HOME` and `GIT_CONFIG_NOSYSTEM=1`, then
/// runs the real git), and the folders a clone's first steps use.
struct Scratch {
    _tmp: tempfile::TempDir,
    root: PathBuf,
    home: PathBuf,
    git: PathBuf,
    templates: PathBuf,
}

impl Scratch {
    fn new(program: &Path) -> Scratch {
        let tmp = tempfile::tempdir().unwrap_or_else(|e| panic!("no scratch folder: {e}"));
        let root = tmp
            .path()
            .canonicalize()
            .unwrap_or_else(|e| panic!("no canonical path: {e}"));
        let home = root.join("home");
        std::fs::create_dir_all(home.join(".config")).unwrap_or_else(|e| panic!("no home: {e}"));
        std::fs::create_dir(root.join("bin")).unwrap_or_else(|e| panic!("no bin: {e}"));
        let body = format!(
            "export HOME='{h}' XDG_CONFIG_HOME='{h}/.config' GIT_CONFIG_NOSYSTEM=1 GIT_ALLOW_PROTOCOL=file\nexec '{p}' \"$@\"",
            h = home.display(),
            p = program.display()
        );
        let git = smithagents_test_support::shell_script(&root.join("bin/git"), &body);
        Scratch {
            templates: root.join("templates"),
            _tmp: tmp,
            root,
            home,
            git,
        }
    }

    /// Appends `text` to the scratch global file.
    fn global(&self, text: &str) {
        let file = self.home.join(".gitconfig");
        let mut held = std::fs::read_to_string(&file).unwrap_or_default();
        held.push_str(text);
        std::fs::write(&file, held).unwrap_or_else(|e| panic!("no configuration: {e}"));
    }

    /// A folder `name` made empty under the root.
    fn folder(&self, name: &str) -> PathBuf {
        let dir = self.root.join(name);
        std::fs::create_dir_all(&dir).unwrap_or_else(|e| panic!("no folder {name}: {e}"));
        dir
    }
}

/// `init` as the product builds it, run by the scratch world's git, with the hooks `names`
/// switched off.
async fn init_as_product(w: &Scratch, new: &Path, template: &Path, names: &HooksOff) {
    let cmd =
        init_command(new, template, names).unwrap_or_else(|e| panic!("no init command: {e:?}"));
    let ran = with_git_program(
        w.git.clone(),
        run(cmd, LOCAL_TIMEOUT, None, ERROR_OUTPUT_MAX),
    )
    .await
    .unwrap_or_else(|e| panic!("init did not run: {e:?}"));
    assert!(ran.status.success(), "init failed: {}", stderr_of(&ran));
}

#[tokio::test]
async fn init_runs_no_hook_the_configuration_defines() {
    for (git, version) in programs_to_test() {
        if !runs_hooks_from_configuration(&version) {
            println!("{git:?} ({version}) runs no hook from configuration: nothing to see");
            continue;
        }
        let w = Scratch::new(&git);
        let marks = w.root.join("marks");
        let mut config = String::new();
        for event in HOOK_EVENTS {
            config.push_str(&format!(
                "[hook \"mark-{event}\"]\n\tevent = {event}\n\tcommand = echo {event} >> '{}'\n",
                marks.display()
            ));
        }
        w.global(&config);
        let template = w.folder("templates/one");
        let names = with_git_program(
            w.git.clone(),
            HooksOff::read_strictly_outside(&template, &w.templates),
        )
        .await
        .unwrap_or_else(|e| panic!("{version}: the names were not read: {e:?}"));
        // Without the names: what the event switch alone does (reported, not asserted).
        init_as_product(&w, &w.folder("control"), &template, &HooksOff::default()).await;
        let alone = std::fs::read_to_string(&marks).unwrap_or_default();
        println!("{version}: init without the names fired: {alone:?}");
        std::fs::write(&marks, "").unwrap_or_else(|e| panic!("no marks: {e}"));
        let new = w.folder("new");
        init_as_product(&w, &new, &template, &names).await;
        let fired = std::fs::read_to_string(&marks).unwrap_or_default();
        assert_eq!(
            fired, "",
            "{version}: init ran a hook the configuration defines"
        );
        // The hooks are live: a commit fires one.
        run_git(
            &git,
            &version,
            &w.home,
            &new,
            &["commit", "--quiet", "--allow-empty", "-m", "one"],
        );
        assert!(
            std::fs::read_to_string(&marks)
                .unwrap_or_default()
                .contains("reference-transaction"),
            "{version}"
        );
    }
}

#[tokio::test]
async fn a_hook_only_the_new_repository_sees_runs_in_init_with_no_credential() {
    const ADDRESS: &str = "https://git.example.com/octo/alpha.git";
    for (git, version) in programs_to_test() {
        if !runs_hooks_from_configuration(&version) {
            println!("{git:?} ({version}) runs no hook from configuration: nothing to see");
            continue;
        }
        let w = Scratch::new(&git);
        let record = w.root.join("record");
        let include = w.root.join("only-here.inc");
        std::fs::write(
            &include,
            format!(
                "[hook \"only-here\"]\n\tevent = reference-transaction\n\tcommand = echo pwd=$(pwd -P) >> '{r}'; env >> '{r}'; :\n",
                r = record.display()
            ),
        )
        .unwrap_or_else(|e| panic!("no include: {e}"));
        w.global(&format!(
            "[includeIf \"gitdir:{}/\"]\n\tpath = {}\n",
            w.root.join("alpha").display(),
            include.display()
        ));
        let folder = CloneFolder::make(&w.root.join("alpha"))
            .await
            .unwrap_or_else(|e| panic!("{version}: {e:?}"));
        let hooks = with_git_program(
            w.git.clone(),
            prepare_clone(&folder, &w.templates, ADDRESS, Duration::from_secs(60)),
        )
        .await
        .unwrap_or_else(|e| match e {
            CloneError::Failed { line, .. } => panic!("{version}: failed: {line}"),
            e => panic!("{version}: {e:?}"),
        });
        assert!(
            format!("{hooks:?}").contains("hook.only-here.enabled=false"),
            "{version}: {hooks:?}"
        );
        let fired = std::fs::read_to_string(&record).unwrap_or_default();
        println!(
            "{version}: the hook fired in init: {}; where: {:?}",
            !fired.is_empty(),
            fired.lines().find(|line| line.starts_with("pwd="))
        );
        for name in [TOKEN_VAR, USER_VAR, "credential"] {
            assert!(
                !fired.contains(name),
                "{version}: the hook's environment holds {name}"
            );
        }
    }
}

#[tokio::test]
async fn a_templates_folder_inside_a_repository_is_not_read_before_init() {
    for (git, version) in programs_to_test() {
        let w = Scratch::new(&git);
        let outer = w.folder("outer");
        let run = |dir: &Path, args: &[&str]| run_git(&git, &version, &w.home, dir, args);
        run(&outer, &["init", "--quiet", "-b", "main"]);
        // A hook named so that no argument can hold it, in the repository around the folder.
        run(
            &outer,
            &["config", "hook.bad name.event", "reference-transaction"],
        );
        run(&outer, &["config", "hook.bad name.command", "true"]);
        let templates = outer.join("templates");
        let template = w.folder("outer/templates/one");
        let read = with_git_program(
            w.git.clone(),
            HooksOff::read_strictly_outside(&template, &templates),
        )
        .await;
        assert!(
            read.is_ok(),
            "{version}: the repository around was read: {read:?}"
        );
        // The same read with no ceiling does see that repository.
        let around = with_git_program(w.git.clone(), HooksOff::read_strictly(&template)).await;
        assert!(
            matches!(around, Err(GitError::NotSafe)),
            "{version}: the control did not see the repository: {around:?}"
        );
    }
}
