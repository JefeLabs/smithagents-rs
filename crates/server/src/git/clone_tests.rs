use std::collections::HashMap;
use std::ffi::{OsStr, OsString};

use smithagents_plugin_host::Secret;

use super::*;
use crate::secrets::GitCredential;

/// A command's arguments, as text.
fn args_of(cmd: &Command) -> Vec<String> {
    cmd.as_std()
        .get_args()
        .map(|a| a.to_string_lossy().into_owned())
        .collect()
}

/// A command's environment changes: a name with its value, or `None` for one removed.
fn envs_of(cmd: &Command) -> HashMap<OsString, Option<OsString>> {
    cmd.as_std()
        .get_envs()
        .map(|(k, v)| (k.to_owned(), v.map(OsStr::to_owned)))
        .collect()
}

#[test]
fn a_call_that_may_hold_the_credential_has_it_only_by_name() {
    let credential = GitCredential {
        user: "x-access-token".into(),
        host: "git.example.com".into(),
        token: Secret::new("made-up-clone-token-0123"),
    };
    let address = "https://git.example.com/octo/alpha.git";
    let carried = Carried {
        credential: &credential,
        address,
    };
    let cmd = clone_command(
        Path::new("/"),
        &HooksOff::default(),
        Some(&carried),
        &["ls-remote", "--symref", "origin", "HEAD"],
    );
    let args = args_of(&cmd);
    let at = args
        .iter()
        .position(|a| a == "ls-remote")
        .unwrap_or_else(|| panic!("no ls-remote in the arguments"));
    assert!(
        args.iter().all(|a| !a.contains("made-up-clone-token-0123")),
        "an argument holds the token"
    );
    assert!(
        args[at - 4..at] == helper_config("git.example.com"),
        "the helper pair does not sit just before the sub-command"
    );
    let envs = envs_of(&cmd);
    assert!(
        envs[OsStr::new(TOKEN_VAR)] == Some("made-up-clone-token-0123".into()),
        "the token variable does not hold the credential's token"
    );
    assert!(
        envs[OsStr::new(USER_VAR)] == Some("x-access-token".into()),
        "the user variable does not hold the credential's user"
    );
    assert_eq!(envs[OsStr::new("GIT_TERMINAL_PROMPT")], Some("0".into()));
    assert_eq!(envs[OsStr::new("GIT_ASKPASS")], Some("".into()));
    assert_eq!(envs[OsStr::new("GIT_TRACE_REDACT")], Some("1".into()));
    for name in [
        "GIT_CONFIG_GLOBAL",
        "GIT_CONFIG_SYSTEM",
        "GIT_CONFIG_NOSYSTEM",
        "GIT_CONFIG_PARAMETERS",
        "GIT_CONFIG_COUNT",
        "GIT_CURL_VERBOSE",
        "GIT_TRACE_CURL",
        "GIT_SSL_NO_VERIFY",
    ] {
        assert_eq!(
            envs.get(OsStr::new(name)),
            Some(&None),
            "{name} is not removed"
        );
    }
    // The only transport the call may use is https, whatever the person's configuration or
    // an inherited list says: a program a configuration names would be given the token.
    assert!(
        envs[OsStr::new("GIT_ALLOW_PROTOCOL")] == Some("https".into()),
        "GIT_ALLOW_PROTOCOL is not exactly https"
    );
    // No plain http, and nothing that outlives the fetch with the token in its environment.
    assert!(
        args.windows(2).any(|pair| pair == NO_PLAIN_HTTP),
        "{args:?}"
    );
    for setting in ["gc.auto=0", "maintenance.auto=false"] {
        assert!(args.iter().any(|a| a == setting), "{setting}: {args:?}");
    }
    // The host's certificate is checked whatever the configuration says, for the address
    // itself too: a file's setting for that address would win over the generic one.
    let verify = verify_host(address);
    assert_eq!(verify[1], "http.sslVerify=true");
    assert_eq!(verify[3], format!("http.{address}.sslVerify=true"));
    assert!(
        args.windows(4).any(|window| window == verify),
        "the verification settings are missing"
    );
    let bare = clone_command(Path::new("/"), &HooksOff::default(), None, &["fetch"]);
    let bare_args = args_of(&bare);
    assert!(bare_args.iter().all(|a| !a.starts_with("credential.")));
    assert!(
        bare_args.windows(2).any(|pair| pair == NO_PLAIN_HTTP),
        "{bare_args:?}"
    );
    let bare_envs = envs_of(&bare);
    for name in [TOKEN_VAR, USER_VAR] {
        assert_eq!(
            bare_envs.get(OsStr::new(name)),
            Some(&None),
            "{name} is not removed"
        );
    }
    assert_eq!(bare_envs.get(OsStr::new("GIT_ALLOW_PROTOCOL")), Some(&None));
    // A call that carries no credential verifies nothing of its own: no setting for it.
    assert!(!bare_args.iter().any(|a| a.contains("sslVerify")));
}

#[test]
fn the_clone_goes_on_only_when_git_names_the_address_itself() {
    let address = "https://git.example.com/octo/alpha.git";
    // The control: the address, one line.
    assert!(names_the_address(
        b"https://git.example.com/octo/alpha.git\n",
        address
    ));
    for (what, answer) in [
        (
            "another URL",
            &b"https://git.example.com/other/alpha.git\n"[..],
        ),
        (
            "a rewrite target with user info",
            b"https://u:t@git.example.com/octo/alpha.git\n",
        ),
        ("nothing", b""),
        ("an empty line", b"\n"),
        (
            "two lines",
            b"https://git.example.com/octo/alpha.git\nhttps://git.example.com/octo/alpha.git\n",
        ),
        (
            "the address and a blank line",
            b"https://git.example.com/octo/alpha.git\n\n",
        ),
        ("no line end", b"https://git.example.com/octo/alpha.git"),
        (
            "a carriage return",
            b"https://git.example.com/octo/alpha.git\r\n",
        ),
        (
            "a different case",
            b"https://git.example.com/octo/Alpha.git\n",
        ),
    ] {
        assert!(!names_the_address(answer, address), "{what} was taken");
    }
    // An address holding `=` is refused even when git names it back.
    let with_equals = "https://git.example.com/octo/alpha.v=2.git";
    assert!(
        !names_the_address(format!("{with_equals}\n").as_bytes(), with_equals),
        "an address holding `=` was taken"
    );
}

#[test]
fn an_address_holding_a_control_byte_is_not_taken_even_when_git_names_it_back() {
    let control = |byte: u8| format!("https://git.example.com/octo/alpha{}.git", char::from(byte));
    // The control: a byte just above the controls and just below DEL is an ordinary one.
    for byte in [0x20, 0x7e] {
        let address = control(byte);
        assert!(
            names_the_address(format!("{address}\n").as_bytes(), &address),
            "byte {byte:#04x} was refused"
        );
    }
    // Each byte below 0x20 (LF, CR, TAB and NUL among them) and DEL.
    for byte in (0x00..0x20).chain([0x7f]) {
        let address = control(byte);
        assert!(
            !names_the_address(format!("{address}\n").as_bytes(), &address),
            "byte {byte:#04x} was taken"
        );
    }
}

#[test]
fn no_git_command_inherits_the_token_variables() {
    let dir = Path::new("/");
    let commands = [
        ("git_command", git_command(dir, &["--version"])),
        (
            "isolated_command_with",
            isolated_command_with(dir, &HooksOff::default(), &["status"]),
        ),
        (
            "untrusted_command",
            untrusted_command(dir, &[], &["status"]),
        ),
        (
            "clone_command",
            clone_command(dir, &HooksOff::default(), None, &["status"]),
        ),
    ];
    for (builder, cmd) in commands {
        let envs = envs_of(&cmd);
        for name in [TOKEN_VAR, USER_VAR] {
            assert_eq!(
                envs.get(OsStr::new(name)),
                Some(&None),
                "{builder}: {name} is not removed"
            );
        }
    }
}

#[test]
fn the_head_is_read_only_from_a_whole_answer() {
    let oid = "0123456789abcdef0123456789abcdef01234567";
    assert_eq!(
        head_branch(&format!("ref: refs/heads/trunk\tHEAD\n{oid}\tHEAD\n")),
        Some("trunk".into())
    );
    assert_eq!(
        head_branch(&format!(
            "ref: refs/heads/a/b\tHEAD\n{oid}\tHEAD\nref: refs/heads/x\tHEAD\n"
        )),
        Some("a/b".into())
    );
    assert_eq!(head_branch(&format!("{oid}\tHEAD\n")), None);
    assert_eq!(head_branch("ref: refs/heads/trunk\tHEAD\n"), None);
    assert_eq!(
        head_branch(&format!("ref: refs/remotes/x\tHEAD\n{oid}\tHEAD\n")),
        None
    );
}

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
    assert_eq!(
        format!("{:?}", CloneError::AddressNotUsable),
        "AddressNotUsable"
    );
    assert_eq!(
        format!("{:?}", CloneError::AddressNotRead),
        "AddressNotRead"
    );
}

/// Runs the real `git` of `program` in `dir` with the scratch `home`, as a test of the
/// clone's own, never reading the developer's configuration.
fn run_git(program: &Path, version: &str, home: &Path, dir: &Path, args: &[&str]) {
    let out = std::process::Command::new(program)
        .current_dir(dir)
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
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

/// Whether a git whose `--version` said `version` runs hooks from configuration. A version
/// that does not parse fails the test: the product treats such a git as one that runs them,
/// so skipping it would skip what the product guards.
fn runs_hooks(version: &str) -> bool {
    assert!(
        parse_version(version).is_some(),
        "the version does not parse, and the product treats that git as running hooks: {version}"
    );
    runs_hooks_from_configuration(version)
}

#[test]
fn the_clone_events_are_every_event_its_calls_fire() {
    for (git, version) in programs_to_test() {
        if !runs_hooks(&version) {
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
        // The `git` of `PATH` is run by its own path, as the stand-in's `PATH` could name another.
        let program = if program.is_absolute() {
            program.to_owned()
        } else {
            let path = std::env::var_os("PATH").unwrap_or_default();
            std::env::split_paths(&path)
                .filter(|dir| dir.is_absolute())
                .map(|dir| dir.join(program))
                .find(|file| file.is_file())
                .unwrap_or_else(|| panic!("no {} on PATH", program.display()))
        };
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
/// switched off. The command is built inside the seam, where the scratch git is the program.
async fn init_as_product(w: &Scratch, new: &Path, template: &Path, names: &HooksOff) {
    let ran = with_git_program(w.git.clone(), async {
        let cmd =
            init_command(new, template, names).unwrap_or_else(|e| panic!("no init command: {e:?}"));
        run(cmd, LOCAL_TIMEOUT, None, ERROR_OUTPUT_MAX).await
    })
    .await
    .unwrap_or_else(|e| panic!("init did not run: {e:?}"));
    assert!(ran.status.success(), "init failed: {}", stderr_of(&ran));
}

#[tokio::test]
async fn init_runs_no_hook_the_configuration_defines() {
    for (git, version) in programs_to_test() {
        if !runs_hooks(&version) {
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
        assert!(
            format!("{names:?}").contains("hook.mark-reference-transaction.enabled=false"),
            "{version}: the names read before init: {names:?}"
        );
        // Baseline: with no switch at all, `init` fires a configured hook on every git.
        run_git(
            &git,
            &version,
            &w.home,
            &w.folder("baseline"),
            &[
                "init",
                "--quiet",
                &format!("--template={}", template.display()),
            ],
        );
        let baseline = std::fs::read_to_string(&marks).unwrap_or_default();
        assert!(
            baseline.contains("reference-transaction"),
            "{version}: init with no switch fired nothing"
        );
        std::fs::write(&marks, "").unwrap_or_else(|e| panic!("no marks: {e}"));
        // Without the names only the event switch is left: it holds on a git that knows it
        // (2.56), and a hook of the user's file runs in `init` on 2.54, which does not.
        init_as_product(&w, &w.folder("control"), &template, &HooksOff::default()).await;
        let alone = std::fs::read_to_string(&marks).unwrap_or_default();
        println!("{version}: init without the names fired: {alone:?}");
        let knows_the_switch = parse_version(&version).is_some_and(|v| v >= EVENT_SWITCH_SINCE);
        assert_eq!(
            alone.is_empty(),
            knows_the_switch,
            "{version}: init without the names fired {alone:?}"
        );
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

/// The residual on a git whose event switch does not stop an include's hook: it runs in
/// the new folder, in the one reference transaction `init` makes, holding no credential.
/// `fired` is the hook's record, `wheres` its `pwd=` lines; a failure names a variable,
/// never a value.
fn residual_in_alpha(version: &str, alpha: &Path, fired: &str, wheres: &[&str]) {
    let alpha = format!("pwd={}", alpha.display());
    assert!(
        wheres.iter().all(|line| *line == alpha),
        "{version}: it fired outside alpha: {wheres:?}"
    );
    // One firing for each phase of one reference transaction (`HEAD`'s).
    assert_eq!(wheres.len(), 3, "{version}: {wheres:?}");
    let homes = fired.lines().filter(|l| l.starts_with("HOME=")).count();
    assert_eq!(
        homes,
        wheres.len(),
        "{version}: a firing recorded no environment"
    );
    // Positive control: every firing's own settings are in the record, one line each.
    let settings: Vec<&str> = fired
        .lines()
        .filter(|l| l.starts_with("GIT_CONFIG_PARAMETERS="))
        .collect();
    assert_eq!(
        settings.len(),
        wheres.len(),
        "{version}: a firing recorded no settings"
    );
    for line in settings {
        assert!(
            line.contains("hook.reference-transaction.enabled"),
            "{version}: the record does not show the calls' settings"
        );
        assert!(
            !line.to_lowercase().contains("credential"),
            "{version}: a hook's settings hold a credential setting"
        );
    }
    for name in [TOKEN_VAR, USER_VAR] {
        assert!(
            !fired.contains(name),
            "{version}: the hook's environment holds {name}"
        );
    }
}

#[tokio::test]
async fn a_hook_only_the_new_repository_sees_runs_in_init_with_no_credential() {
    const ADDRESS: &str = "https://git.example.com/octo/alpha.git";
    for (git, version) in programs_to_test() {
        if !runs_hooks(&version) {
            println!("{git:?} ({version}) runs no hook from configuration: nothing to see");
            continue;
        }
        let w = Scratch::new(&git);
        let record = w.root.join("record");
        let include = w.root.join("only-here.inc");
        std::fs::write(
            &include,
            format!(
                "[hook \"only-here\"]\n\tevent = reference-transaction\n\tcommand = \"echo pwd=$(pwd -P) >> '{r}'; env >> '{r}'; :\"\n",
                r = record.display()
            ),
        )
        .unwrap_or_else(|e| panic!("no include: {e}"));
        for folder in ["alpha", "baseline"] {
            w.global(&format!(
                "[includeIf \"gitdir:{}/\"]\n\tpath = {}\n",
                w.root.join(folder).display(),
                include.display()
            ));
        }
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
        // The record holds the hook's whole environment: only its `pwd=` lines are ever shown.
        let fired = std::fs::read_to_string(&record).unwrap_or_default();
        let wheres: Vec<&str> = fired.lines().filter(|l| l.starts_with("pwd=")).collect();
        println!("{version}: the includeIf hook fired in init at: {wheres:?}");
        if parse_version(&version).is_some_and(|v| v >= EVENT_SWITCH_SINCE) {
            assert!(
                wheres.is_empty(),
                "{version}: the hook fired in init: {wheres:?}"
            );
        } else {
            residual_in_alpha(&version, &w.root.join("alpha"), &fired, &wheres);
        }
        // The include matches and the command runs: a commit in the new folder fires it.
        let before = fired.len();
        run_git(
            &git,
            &version,
            &w.home,
            &w.root.join("alpha"),
            &["commit", "--quiet", "--allow-empty", "-m", "one"],
        );
        let after = std::fs::read_to_string(&record).unwrap_or_default();
        assert!(after.len() > before, "{version}: the hook is not live");
        // Baseline: with no switch, `init` fires the include's hook on every git.
        run_git(
            &git,
            &version,
            &w.home,
            &w.folder("baseline"),
            &["init", "--quiet"],
        );
        let last = std::fs::read_to_string(&record).unwrap_or_default();
        assert!(
            last.len() > after.len(),
            "{version}: init with no switch fired nothing"
        );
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
