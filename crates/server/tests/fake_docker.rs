//! The stand-in engine on its own: what it records and answers. A daemon's
//! use of it is in `tests/engine.rs` and the daemon's process tests.
use smithagents_test_support::FakeDocker;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::time::{Duration, Instant};

fn docker(fake: &FakeDocker, args: &[&str]) -> Output {
    Command::new(fake.file())
        .args(args)
        .stdin(Stdio::null())
        .output()
        .unwrap_or_else(|e| panic!("fake-docker did not run: {e}"))
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

fn read(path: &std::path::Path) -> String {
    std::fs::read_to_string(path)
        .unwrap_or_else(|e| panic!("could not read {}: {e}", path.display()))
}

#[test]
fn the_fake_is_a_guarded_stand_in_and_its_warm_up_records_nothing() {
    let source = read(&FakeDocker::source());
    let head: Vec<&str> = source.lines().take(5).collect();
    assert!(head[0].starts_with("#!"));
    assert!(head
        .iter()
        .any(|l| l.contains("STAND_IN_WARM_UP") && l.contains("exit")));
    let tmp = tempfile::tempdir().unwrap_or_else(|e| panic!("no temporary folder: {e}"));
    let fake = FakeDocker::new(tmp.path());
    assert!(fake.calls().is_empty(), "warming it ran nothing");
    assert_eq!(fake.file(), tmp.path().join("bin/docker"));
}

#[test]
fn each_call_is_one_json_line_of_its_arguments_and_variable_names() {
    let tmp = tempfile::tempdir().unwrap_or_else(|e| panic!("no temporary folder: {e}"));
    let fake = FakeDocker::new(tmp.path());
    let out = Command::new(fake.file())
        .args([
            "version",
            "--format",
            "{{.Server.Version}}",
            "a \"quoted\" \\ word",
        ])
        .env("SA_FAKE_DOCKER_MARK", "LEAK-mark-5ecret")
        .output()
        .unwrap_or_else(|e| panic!("fake-docker did not run: {e}"));
    assert!(out.status.success(), "{}", text(&out.stderr));
    let calls = fake.calls();
    assert_eq!(calls.len(), 1);
    assert_eq!(
        calls[0].args,
        [
            "version",
            "--format",
            "{{.Server.Version}}",
            "a \"quoted\" \\ word"
        ]
    );
    assert!(calls[0].env.iter().any(|n| n == "SA_FAKE_DOCKER_MARK"));
    let mut sorted = calls[0].env.clone();
    sorted.sort();
    assert_eq!(calls[0].env, sorted);
    let log = read(&fake.dir().join("calls.log"));
    assert!(!log.contains("LEAK-mark-5ecret"), "a value was recorded");
}

#[test]
fn version_answers_by_its_state() {
    let tmp = tempfile::tempdir().unwrap_or_else(|e| panic!("no temporary folder: {e}"));
    let fake = FakeDocker::new(tmp.path());
    let version = |fake: &FakeDocker| docker(fake, &["version", "--format", "{{.Server.Version}}"]);
    let out = version(&fake);
    assert_eq!(
        (out.status.code(), text(&out.stdout)),
        (Some(0), "27.3.1\n".to_owned())
    );
    fake.set("version", "20.10.24+dfsg1\n");
    assert_eq!(text(&version(&fake).stdout), "20.10.24+dfsg1\n");
    fake.set("state", "too_old");
    assert_eq!(text(&version(&fake).stdout), "19.03.12\n");
    fake.set("state", "not_running");
    let out = version(&fake);
    assert_eq!(
        (out.status.code(), text(&out.stdout)),
        (Some(1), String::new())
    );
}

#[test]
fn image_inspect_finds_only_the_images_listed() {
    let tmp = tempfile::tempdir().unwrap_or_else(|e| panic!("no temporary folder: {e}"));
    let fake = FakeDocker::new(tmp.path());
    let inspect = |fake: &FakeDocker| {
        docker(
            fake,
            &[
                "image",
                "inspect",
                "--format",
                "{{.Id}}",
                "smithagents-agent:1",
            ],
        )
    };
    assert_eq!(inspect(&fake).status.code(), Some(1));
    fake.set("images", "example/agent:2\nsmithagents-agent:1\n");
    let out = inspect(&fake);
    assert_eq!(out.status.code(), Some(0));
    assert!(text(&out.stdout).starts_with("sha256:"));
    fake.set("images", "smithagents-agent:10\n");
    assert_eq!(
        inspect(&fake).status.code(),
        Some(1),
        "a whole line, not a prefix"
    );
}

#[test]
fn an_argument_with_a_control_character_fails_loudly_and_is_not_recorded() {
    let tmp = tempfile::tempdir().unwrap_or_else(|e| panic!("no temporary folder: {e}"));
    let fake = FakeDocker::new(tmp.path());
    for bad in ["a\tb", "a\u{1b}b"] {
        let out = docker(&fake, &["version", bad]);
        assert_eq!(out.status.code(), Some(97), "{bad:?}");
        assert!(text(&out.stderr).contains("control character"));
    }
    assert!(fake.calls().is_empty());
}

#[test]
fn an_argument_may_hold_a_newline_and_the_call_stays_one_line() {
    let tmp = tempfile::tempdir().unwrap_or_else(|e| panic!("no temporary folder: {e}"));
    let fake = with_image(tmp.path());
    let out = docker(
        &fake,
        &[
            "run",
            "--rm",
            "-i",
            "smithagents-agent:1",
            "sh",
            "-c",
            "echo one\necho two",
        ],
    );
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    assert_eq!(text(&out.stdout), "one\ntwo\n");
    // A real backslash then `n` is not a newline: the escape order decides.
    let sent = ["version", "a\nb \"q\" \\ c\n", "\n", "a\\nb", "\\\n\\n"];
    assert!(docker(&fake, &sent).status.success());
    let log = read(&fake.dir().join("calls.log"));
    assert_eq!(log.lines().count(), 2, "one line a call: {log}");
    let calls = fake.calls();
    assert_eq!(calls[0].args[6], "echo one\necho two");
    assert_eq!(calls[1].args, sent, "a final newline survives");
}

/// Waits until `path` is a file, or panics after ten seconds.
fn wait_for_file(path: &std::path::Path) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while !path.is_file() {
        assert!(
            std::time::Instant::now() < deadline,
            "no {}",
            path.display()
        );
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

/// True while process `pid` is alive and not a zombie.
fn running(pid: &str) -> bool {
    let out = Command::new("ps")
        .args(["-o", "stat=", "-p", pid])
        .output()
        .unwrap_or_else(|e| panic!("ps did not run: {e}"));
    let stat = text(&out.stdout);
    let stat = stat.trim();
    !stat.is_empty() && !stat.starts_with('Z')
}

/// What a test started and must end, also when one of its asserts fails
/// first: the children it spawned, the processes whose ids files hold and
/// the process groups whose leaders' ids files hold. It never signals an id
/// it did not read from a file of the fake: a test that ends what it started
/// itself calls `disarm` first, so an id that is free again is never signalled.
#[derive(Default)]
struct Reaper {
    children: Vec<Child>,
    pids: Vec<PathBuf>,
    groups: Vec<PathBuf>,
}

impl Reaper {
    /// Spawns `command` and keeps it; the number says where to find it.
    fn start(&mut self, command: &mut Command) -> usize {
        let child = command
            .spawn()
            .unwrap_or_else(|e| panic!("fake-docker did not start: {e}"));
        self.children.push(child);
        self.children.len() - 1
    }

    fn child(&mut self, index: usize) -> &mut Child {
        &mut self.children[index]
    }

    /// Forgets the files: what they name has ended, and its id may be used again.
    fn disarm(&mut self) {
        self.pids.clear();
        self.groups.clear();
    }
}

impl Drop for Reaper {
    fn drop(&mut self) {
        for child in &mut self.children {
            let _ = child.kill();
            let _ = child.wait();
        }
        for (files, group) in [(&self.groups, true), (&self.pids, false)] {
            for file in files {
                let Ok(text) = std::fs::read_to_string(file) else {
                    continue;
                };
                let id = text.trim();
                if id.is_empty() || !id.bytes().all(|b| b.is_ascii_digit()) {
                    continue;
                }
                let target = if group {
                    format!("-{id}")
                } else {
                    id.to_owned()
                };
                let _ = Command::new("kill").args(["-9", "--", &target]).status();
            }
        }
    }
}

#[test]
fn a_hang_records_its_shell_and_its_sleeping_child_and_waits() {
    let tmp = tempfile::tempdir().unwrap_or_else(|e| panic!("no temporary folder: {e}"));
    let fake = FakeDocker::new(tmp.path());
    fake.set("hang", "version");
    let mut reaper = Reaper::default();
    let run = reaper.start(
        Command::new(fake.file())
            .arg("version")
            .stdout(Stdio::null()),
    );
    reaper.pids.push(fake.dir().join("hang.child.pid"));
    let pid_file = fake.dir().join("hang.pid");
    wait_for_file(&pid_file);
    let pid: u32 = read(&pid_file)
        .trim()
        .parse()
        .unwrap_or_else(|e| panic!("hang.pid is not a number: {e}"));
    // hang.pid is written last: hang.child.pid is there, whole.
    let sleep = read(&fake.dir().join("hang.child.pid")).trim().to_owned();
    let parent = Command::new("ps")
        .args(["-o", "ppid=", "-p", &sleep])
        .output()
        .unwrap_or_else(|e| panic!("ps did not run: {e}"));
    let parent = text(&parent.stdout).trim().to_owned();
    let child = reaper.child(run);
    let leader = child.id();
    let waiting = child
        .try_wait()
        .unwrap_or_else(|e| panic!("could not look at the child: {e}"))
        .is_none();
    // The leader first, then its sleep, which a kill of the leader alone
    // leaves running; both are killed before any assert, so no `sleep 600`
    // is left behind (the reaper does the same when a step above fails).
    let _ = child.kill();
    let _ = child.wait();
    let sleep_still_ran = running(&sleep);
    let _ = Command::new("kill").args(["-9", &sleep]).status();
    let deadline = Instant::now() + Duration::from_secs(10);
    while running(&sleep) && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
    }
    reaper.disarm();
    assert!(
        waiting,
        "the hang's shell had ended instead of waiting on its sleep"
    );
    assert_eq!(pid, leader, "hang.pid is the fake's own shell");
    assert_eq!(
        parent,
        pid.to_string(),
        "hang.child.pid is the shell's child"
    );
    assert!(
        sleep_still_ran,
        "the sleep ended with its leader: the hang no longer needs a group kill"
    );
    assert!(!running(&sleep), "the sleep was left running");
}

fn with_image(root: &Path) -> FakeDocker {
    let fake = FakeDocker::new(root);
    fake.set("images", "smithagents-agent:1\n");
    fake
}

#[test]
fn every_subcommand_fails_while_not_running() {
    let tmp = tempfile::tempdir().unwrap_or_else(|e| panic!("no temporary folder: {e}"));
    let fake = with_image(tmp.path());
    fake.set("state", "not_running");
    let calls: [&[&str]; 10] = [
        &["version", "--format", "{{.Server.Version}}"],
        &[
            "image",
            "inspect",
            "--format",
            "{{.Id}}",
            "smithagents-agent:1",
        ],
        &["volume", "create", "sa-1-work"],
        &["volume", "ls", "-q"],
        &["volume", "inspect", "sa-1-work"],
        &["ps", "-aq"],
        &["rm", "-f", "sa-1"],
        &["build", "-t", "smithagents-agent:1", "-"],
        &["run", "--rm", "-i", "smithagents-agent:1", "true"],
        &[
            "run",
            "--rm",
            "-i",
            "--name",
            "sa-1",
            "smithagents-agent:1",
            "true",
        ],
    ];
    for args in calls {
        let out = docker(&fake, args);
        assert_eq!(out.status.code(), Some(1), "{args:?}");
        assert!(
            text(&out.stderr)
                .contains("Cannot connect to the Docker daemon. Is the docker daemon running?"),
            "{args:?}: {}",
            text(&out.stderr)
        );
    }
    assert_eq!(fake.calls().len(), calls.len(), "each call was recorded");
    assert!(!fake.dir().join("volumes/sa-1-work").exists());
    assert!(!fake.dir().join("containers").exists());
}

#[test]
fn volumes_are_folders_made_listed_and_removed() {
    let tmp = tempfile::tempdir().unwrap_or_else(|e| panic!("no temporary folder: {e}"));
    let fake = FakeDocker::new(tmp.path());
    let created = docker(
        &fake,
        &[
            "volume",
            "create",
            "--label",
            "smithagents.home=h1",
            "sa-1-work",
        ],
    );
    assert_eq!(text(&created.stdout), "sa-1-work\n");
    assert!(docker(&fake, &["volume", "create", "sa-2-work"])
        .status
        .success());
    assert!(fake.dir().join("volumes/sa-1-work").is_dir());
    assert_eq!(
        read(&fake.dir().join("volumes/sa-1-work.labels")),
        "smithagents.home=h1\n"
    );
    let inspect = docker(&fake, &["volume", "inspect", "sa-1-work", "sa-2-work"]);
    assert_eq!(
        (inspect.status.code(), text(&inspect.stdout)),
        (Some(0), "sa-1-work\nsa-2-work\n".to_owned())
    );
    let missing = docker(&fake, &["volume", "inspect", "sa-1-work", "sa-9-work"]);
    assert_eq!(missing.status.code(), Some(1));
    assert!(text(&missing.stderr).contains("Error: No such volume: sa-9-work"));
    let by_label = [
        "volume",
        "ls",
        "-q",
        "--filter",
        "label=smithagents.home=h1",
    ];
    assert_eq!(text(&docker(&fake, &by_label).stdout), "sa-1-work\n");
    assert_eq!(
        text(&docker(&fake, &["volume", "ls", "-q"]).stdout),
        "sa-1-work\nsa-2-work\n"
    );
    assert_eq!(
        docker(&fake, &["volume", "rm", "sa-9-work"]).status.code(),
        Some(1)
    );
    let forced = docker(&fake, &["volume", "rm", "-f", "sa-1-work", "sa-9-work"]);
    assert!(forced.status.success());
    assert!(!fake.dir().join("volumes/sa-1-work").exists());
    assert!(!fake.dir().join("volumes/sa-1-work.labels").exists());
    assert_eq!(
        text(&docker(&fake, &["volume", "ls", "-q"]).stdout),
        "sa-2-work\n"
    );
}

#[test]
fn run_runs_its_command_in_the_work_volume_with_only_the_handed_variables() {
    let tmp = tempfile::tempdir().unwrap_or_else(|e| panic!("no temporary folder: {e}"));
    let fake = with_image(tmp.path());
    let script = "pwd -P; printf '%s|%s|%s\\n' \"$SA_HANDED\" \"${SA_NOT_HANDED-unset}\" \"$HOME\"";
    let out = Command::new(fake.file())
        .args([
            "run",
            "--rm",
            "-i",
            "--pull",
            "never",
            "-v",
            "w:/work",
            "-v",
            "h:/home/agent",
            "-w",
            "/work",
            "-e",
            "HOME=/home/agent",
            "-e",
            "SA_HANDED",
            "smithagents-agent:1",
            "sh",
            "-c",
            script,
        ])
        .env("SA_HANDED", "handed value")
        .env("SA_NOT_HANDED", "not handed")
        .stdin(Stdio::null())
        .output()
        .unwrap_or_else(|e| panic!("fake-docker did not run: {e}"));
    assert!(out.status.success(), "{}", text(&out.stderr));
    let volumes = std::fs::canonicalize(fake.dir())
        .unwrap_or_else(|e| panic!("no control folder: {e}"))
        .join("volumes");
    assert_eq!(
        text(&out.stdout),
        format!(
            "{}\nhanded value|unset|{}\n",
            volumes.join("w").display(),
            volumes.join("h").display()
        )
    );
}

/// The exit status of a `run` of the fake with `extra` after a work volume.
fn run_with(fake: &FakeDocker, extra: &[&str]) -> Option<i32> {
    let mut args = vec![
        "run", "--rm", "-i", "--pull", "never", "-v", "w:/work", "-w", "/work",
    ];
    args.extend_from_slice(extra);
    Command::new(fake.file())
        .args(&args)
        .env_remove("SA_UNSET")
        .stdin(Stdio::null())
        .output()
        .unwrap_or_else(|e| panic!("fake-docker did not run: {e}"))
        .status
        .code()
}

#[test]
fn run_refuses_a_value_on_the_command_line_a_name_it_was_not_given_and_what_it_does_not_know() {
    let tmp = tempfile::tempdir().unwrap_or_else(|e| panic!("no temporary folder: {e}"));
    let fake = with_image(tmp.path());
    let image = "smithagents-agent:1";
    assert_eq!(
        run_with(&fake, &["-e", "TOKEN=LEAK-5ecret", image, "true"]),
        Some(97)
    );
    assert_eq!(
        run_with(&fake, &["-e", "HOME=/somewhere", image, "true"]),
        Some(97),
        "not a mount"
    );
    assert_eq!(
        run_with(&fake, &["-e", "SA_UNSET", image, "true"]),
        Some(97)
    );
    assert_eq!(run_with(&fake, &["--privileged", image, "true"]), Some(125));
    assert_eq!(
        run_with(&fake, &["-e"]),
        Some(125),
        "an option without its value"
    );
    assert_eq!(
        run_with(&fake, &["example/missing:1", "true"]),
        Some(125),
        "the fake pulls nothing"
    );
    assert_eq!(
        run_with(&fake, &["-v", "/tmp:/x", image, "true"]),
        Some(125),
        "named volumes only"
    );
    assert_eq!(
        run_with(&fake, &["-w", "/elsewhere", image, "true"]),
        Some(125),
        "a working folder that is not a mount"
    );
    assert_eq!(run_with(&fake, &[image]), Some(125), "no command");
    assert_eq!(run_with(&fake, &[image, "true"]), Some(0));
}

#[test]
fn run_reads_no_name_that_is_not_a_name() {
    let tmp = tempfile::tempdir().unwrap_or_else(|e| panic!("no temporary folder: {e}"));
    let fake = with_image(tmp.path());
    let mark = tmp.path().join("evaluated");
    let mark = mark.display().to_string();
    for bad in [
        format!("X;touch {mark}"),
        format!("X$(touch {mark})"),
        format!("`touch {mark}`"),
        "1X".to_owned(),
        "a b".to_owned(),
        "a-b".to_owned(),
        String::new(),
    ] {
        let status = run_with(&fake, &["-e", &bad, "smithagents-agent:1", "true"]);
        assert_eq!(status, Some(97), "{bad:?}");
    }
    assert!(
        !std::path::Path::new(&mark).exists(),
        "a name was read as code"
    );
}

#[test]
fn run_exits_as_the_exit_file_says_and_runs_nothing() {
    let tmp = tempfile::tempdir().unwrap_or_else(|e| panic!("no temporary folder: {e}"));
    let fake = with_image(tmp.path());
    let mark = tmp.path().join("ran");
    let mark_arg = mark.display().to_string();
    for code in [125, 126, 127, 137] {
        fake.set("exit", &code.to_string());
        let out = docker(
            &fake,
            &[
                "run",
                "--rm",
                "-i",
                "smithagents-agent:1",
                "touch",
                &mark_arg,
            ],
        );
        assert_eq!(out.status.code(), Some(code));
    }
    assert!(!mark.exists());
    fake.set("exit", "");
    let out = docker(&fake, &["run", "--rm", "-i", "smithagents-agent:1", "true"]);
    assert!(out.status.success());
}

#[test]
fn what_run_runs_finds_no_docker_or_agent_program_of_the_machine() {
    let tmp = tempfile::tempdir().unwrap_or_else(|e| panic!("no temporary folder: {e}"));
    let fake = with_image(tmp.path());
    let canaries = tmp.path().join("canaries");
    std::fs::create_dir_all(&canaries).unwrap_or_else(|e| panic!("no canary folder: {e}"));
    let mark = tmp.path().join("a-canary-ran");
    for name in ["docker", "claude", "gh"] {
        let file = canaries.join(name);
        let body = format!("#!/bin/sh\n: > '{}'\n", mark.display());
        std::fs::write(&file, body).unwrap_or_else(|e| panic!("no canary: {e}"));
        smithagents_test_support::chmod(&file, 0o755);
    }
    let path = format!("{}:/usr/bin:/bin", canaries.display());
    let script = "docker; echo \"docker $?\"; claude; echo \"claude $?\"; gh; echo \"gh $?\"";
    let out = Command::new(fake.file())
        .args([
            "run",
            "--rm",
            "-i",
            "smithagents-agent:1",
            "sh",
            "-c",
            script,
        ])
        .env("PATH", path)
        .stdin(Stdio::null())
        .output()
        .unwrap_or_else(|e| panic!("fake-docker did not run: {e}"));
    assert!(!mark.exists(), "a program of the machine ran in a run");
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert_eq!(text(&out.stdout), "docker 127\nclaude 127\ngh 127\n");
}

#[test]
fn run_clones_and_pushes_the_mapped_remote_through_the_file_system() {
    use smithagents_test_support::git;
    let tmp = tempfile::tempdir().unwrap_or_else(|e| panic!("no temporary folder: {e}"));
    let fake = with_image(tmp.path());
    let bare = tmp.path().join("alpha.git");
    let seed = tmp.path().join("seed");
    std::fs::create_dir_all(&seed).unwrap_or_else(|e| panic!("no seed folder: {e}"));
    git(
        tmp.path(),
        &["init", "--bare", "-b", "main", &bare.display().to_string()],
    );
    git(&seed, &["init", "-b", "main"]);
    git(&seed, &["commit", "--allow-empty", "-m", "init"]);
    git(&seed, &["push", &bare.display().to_string(), "main"]);
    fake.set(
        "remotes",
        &format!("https://example.test/octo/alpha.git {}\n", bare.display()),
    );
    let base = [
        "run",
        "--rm",
        "-i",
        "--pull",
        "never",
        "-v",
        "sa-1-work:/work",
        "-v",
        "sa-1-home:/home/agent",
        "-w",
        "/work",
        "-e",
        "HOME=/home/agent",
        "smithagents-agent:1",
    ];
    let url = "https://example.test/octo/alpha.git";
    let clone = [
        &base[..],
        &[
            "git",
            "clone",
            "--single-branch",
            "--branch",
            "main",
            url,
            ".",
        ],
    ]
    .concat();
    let out = docker(&fake, &clone);
    assert!(out.status.success(), "{}", text(&out.stderr));
    let script = "git switch -c agent/x && echo hi > f && git add f && \
        git -c user.name=Test -c user.email=test@example.com commit -m x && \
        git push origin agent/x";
    let push = [&base[..], &["sh", "-c", script]].concat();
    let out = docker(&fake, &push);
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert!(fake.dir().join("volumes/sa-1-work/f").is_file());
    git(&bare, &["rev-parse", "--verify", "agent/x"]);
}

#[test]
fn a_fetch_of_a_url_not_in_remotes_fails_at_once_before_any_lookup() {
    let tmp = tempfile::tempdir().unwrap_or_else(|e| panic!("no temporary folder: {e}"));
    let fake = with_image(tmp.path());
    fake.set(
        "remotes",
        "https://example.test/octo/alpha.git /nonexistent/alpha.git\n",
    );
    // An `example.invalid` name never resolves; git refuses the protocol
    // before it makes a DNS query, so the refusal names the protocol.
    for url in [
        "https://example.invalid/octo/beta.git",
        "ssh://git@example.invalid/octo/beta.git",
    ] {
        let out = docker(
            &fake,
            &[
                "run",
                "--rm",
                "-i",
                "--pull",
                "never",
                "smithagents-agent:1",
                "git",
                "ls-remote",
                url,
            ],
        );
        assert_ne!(out.status.code(), Some(0), "{url}");
        let err = text(&out.stderr);
        assert!(err.contains("not allowed"), "{url}: {err}");
        assert!(!err.contains("resolve"), "{url}: {err}");
    }
    let out = docker(
        &fake,
        &[
            "run",
            "--rm",
            "-i",
            "--pull",
            "never",
            "smithagents-agent:1",
            "sh",
            "-c",
            "GIT_ALLOW_PROTOCOL=https git ls-remote https://example.invalid/octo/beta.git",
        ],
    );
    assert_ne!(out.status.code(), Some(0));
    let err = text(&out.stderr);
    assert!(
        err.contains("not allowed") && !err.contains("resolve"),
        "a list the script sets: {err}"
    );
}

/// Starts `docker run --name NAME` of `command` in a work volume `w`, in a
/// process group of its own (so a kill of that group is the end of the
/// `docker` command alone), and waits until the container's `pid` is there.
fn start_named(reaper: &mut Reaper, fake: &FakeDocker, name: &str, command: &[&str]) -> usize {
    let mut args = vec![
        "run",
        "--rm",
        "-i",
        "--name",
        name,
        "--label",
        "smithagents.home=h1",
        "-v",
        "w:/work",
        "-w",
        "/work",
        "smithagents-agent:1",
    ];
    args.extend_from_slice(command);
    let run = reaper.start(
        Command::new(fake.file())
            .args(&args)
            .stdin(Stdio::null())
            .process_group(0),
    );
    let pid = fake.dir().join("containers").join(name).join("pid");
    reaper.groups.push(pid.clone());
    wait_for_file(&pid);
    run
}

#[test]
fn rm_f_stops_a_running_container_and_its_run_ends_137() {
    let tmp = tempfile::tempdir().unwrap_or_else(|e| panic!("no temporary folder: {e}"));
    let fake = with_image(tmp.path());
    let mut reaper = Reaper::default();
    // `sleep 30` itself, not under `sh -c`: the container's own command.
    let run = start_named(&mut reaper, &fake, "sa-1", &["sleep", "30"]);
    let by_label = |home: &str| {
        let filter = format!("label=smithagents.home={home}");
        text(&docker(&fake, &["ps", "-aq", "--filter", &filter]).stdout)
    };
    assert_eq!(by_label("h1"), "sa-1\n");
    assert_eq!(by_label("h2"), "");
    assert!(docker(&fake, &["rm", "-f", "sa-1"]).status.success());
    let deadline = Instant::now() + Duration::from_secs(10);
    let status = loop {
        let waited = reaper
            .child(run)
            .try_wait()
            .unwrap_or_else(|e| panic!("could not look at the run: {e}"));
        if let Some(status) = waited {
            break status;
        }
        assert!(Instant::now() < deadline, "the run did not end");
        std::thread::sleep(Duration::from_millis(20));
    };
    reaper.disarm();
    assert_eq!(status.code(), Some(137));
    assert_eq!(text(&docker(&fake, &["ps", "-aq"]).stdout), "");
    let again = docker(&fake, &["rm", "-f", "sa-1"]);
    assert_eq!(again.status.code(), Some(1));
    assert!(text(&again.stderr).contains("Error: No such container: sa-1"));
}

/// Both forms of `volume rm w` are refused (exit 1, "volume is in use") and
/// leave the volume.
fn assert_volume_w_is_refused(fake: &FakeDocker) {
    let forms: [&[&str]; 2] = [&["volume", "rm", "w"], &["volume", "rm", "-f", "w"]];
    for args in forms {
        let out = docker(fake, args);
        assert_eq!(out.status.code(), Some(1), "{args:?}");
        assert!(
            text(&out.stderr).contains("volume is in use"),
            "{args:?}: {}",
            text(&out.stderr)
        );
        assert!(fake.dir().join("volumes/w").is_dir(), "{args:?}");
    }
}

#[test]
fn a_named_run_s_command_reads_the_standard_input_it_was_sent() {
    // Under `dash` an asynchronous command's standard input is /dev/null
    // unless the script keeps it on another descriptor first. This Mac's
    // /bin/sh is bash, which keeps it either way: the test cannot go red here.
    use std::io::Write;
    let tmp = tempfile::tempdir().unwrap_or_else(|e| panic!("no temporary folder: {e}"));
    let fake = with_image(tmp.path());
    let mut reaper = Reaper::default();
    let script = "read line; echo \"$line\" > got.tmp && mv got.tmp got.txt";
    let run = reaper.start(
        Command::new(fake.file())
            .args([
                "run",
                "-i",
                "--name",
                "sa-1",
                "-v",
                "w:/work",
                "-w",
                "/work",
                "smithagents-agent:1",
                "sh",
                "-c",
                script,
            ])
            .stdin(Stdio::piped()),
    );
    reaper.groups.push(fake.dir().join("containers/sa-1/pid"));
    let mut stdin = reaper
        .child(run)
        .stdin
        .take()
        .unwrap_or_else(|| panic!("the run has no standard input"));
    stdin
        .write_all(b"the prompt\n")
        .unwrap_or_else(|e| panic!("the prompt was not sent: {e}"));
    let got = fake.dir().join("volumes/w/got.txt");
    wait_for_file(&got);
    assert_eq!(read(&got), "the prompt\n");
    drop(stdin);
    let status = reaper
        .child(run)
        .wait()
        .unwrap_or_else(|e| panic!("the run did not end: {e}"));
    reaper.disarm();
    assert_eq!(status.code(), Some(0));
}

#[test]
fn the_stubs_a_run_gets_are_guarded_stand_ins() {
    let tmp = tempfile::tempdir().unwrap_or_else(|e| panic!("no temporary folder: {e}"));
    let fake = with_image(tmp.path());
    assert!(
        docker(&fake, &["run", "--rm", "-i", "smithagents-agent:1", "true"])
            .status
            .success()
    );
    for name in ["docker", "claude", "gh", "mise", "git"] {
        let stub = read(&fake.dir().join("bin").join(name));
        let head: Vec<&str> = stub.lines().take(2).collect();
        assert_eq!(
            head,
            ["#!/bin/sh", "[ -z \"$STAND_IN_WARM_UP\" ] || exit 0"],
            "{name}"
        );
    }
}

#[test]
fn a_volume_a_running_container_mounts_is_not_removed() {
    let tmp = tempfile::tempdir().unwrap_or_else(|e| panic!("no temporary folder: {e}"));
    let fake = with_image(tmp.path());
    let mut reaper = Reaper::default();
    start_named(&mut reaper, &fake, "sa-1", &["sleep", "30"]);
    assert_volume_w_is_refused(&fake);
    assert!(docker(&fake, &["volume", "create", "other"])
        .status
        .success());
    let removed = docker(&fake, &["volume", "rm", "-f", "other"]);
    assert_eq!(text(&removed.stdout), "other\n", "an unmounted volume goes");
    assert!(!fake.dir().join("volumes/other").exists());
    assert!(docker(&fake, &["rm", "-f", "sa-1"]).status.success());
    reaper.disarm();
}

#[test]
fn a_volume_a_stopped_container_mounts_is_not_removed() {
    let tmp = tempfile::tempdir().unwrap_or_else(|e| panic!("no temporary folder: {e}"));
    let fake = with_image(tmp.path());
    let out = docker(
        &fake,
        &[
            "run",
            "-i",
            "--name",
            "sa-1",
            "-v",
            "w:/work",
            "smithagents-agent:1",
            "true",
        ],
    );
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert!(fake.dir().join("containers/sa-1").is_dir(), "stopped, kept");
    assert!(!fake.dir().join("containers/sa-1/pid").exists());
    assert_volume_w_is_refused(&fake);
}

#[test]
fn a_volume_is_removed_once_its_container_is() {
    let tmp = tempfile::tempdir().unwrap_or_else(|e| panic!("no temporary folder: {e}"));
    let fake = with_image(tmp.path());
    let out = docker(
        &fake,
        &[
            "run",
            "-i",
            "--name",
            "sa-1",
            "-v",
            "w:/work",
            "smithagents-agent:1",
            "true",
        ],
    );
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert_volume_w_is_refused(&fake);
    assert!(docker(&fake, &["rm", "-f", "sa-1"]).status.success());
    let removed = docker(&fake, &["volume", "rm", "w"]);
    assert_eq!(text(&removed.stdout), "w\n");
    assert!(removed.status.success(), "{}", text(&removed.stderr));
    assert!(!fake.dir().join("volumes/w").exists());
}

#[test]
fn rm_ends_a_named_container_s_children() {
    let tmp = tempfile::tempdir().unwrap_or_else(|e| panic!("no temporary folder: {e}"));
    let fake = with_image(tmp.path());
    let mut reaper = Reaper::default();
    let script = "sleep 600 & echo $! > child.tmp && mv child.tmp child.pid; wait";
    let run = start_named(&mut reaper, &fake, "sa-1", &["sh", "-c", script]);
    let child_file = fake.dir().join("volumes/w/child.pid");
    reaper.pids.push(child_file.clone());
    wait_for_file(&child_file);
    let leader = read(&fake.dir().join("containers/sa-1/pid"))
        .trim()
        .to_owned();
    let child = read(&child_file).trim().to_owned();
    // The end of the `docker run` command's own group leaves the container.
    let run_group = reaper.child(run).id().to_string();
    let _ = Command::new("kill")
        .args(["-9", "--", &format!("-{run_group}")])
        .status();
    let _ = reaper.child(run).wait();
    let both_run_after_the_run_ended = running(&leader) && running(&child);
    let removed = docker(&fake, &["rm", "-f", "sa-1"]);
    let deadline = Instant::now() + Duration::from_secs(10);
    while (running(&leader) || running(&child)) && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
    }
    let (leader_ran, child_ran) = (running(&leader), running(&child));
    reaper.disarm();
    assert!(
        both_run_after_the_run_ended,
        "the container ended with its run"
    );
    assert!(removed.status.success(), "{}", text(&removed.stderr));
    assert!(!leader_ran, "the container's command was left running");
    assert!(!child_ran, "the container's child was left running");
}

#[test]
fn build_reads_the_dockerfile_and_adds_the_image_unless_told_to_fail() {
    use std::io::Write;
    let tmp = tempfile::tempdir().unwrap_or_else(|e| panic!("no temporary folder: {e}"));
    let fake = FakeDocker::new(tmp.path());
    let build = |fake: &FakeDocker| {
        let mut child = Command::new(fake.file())
            .args([
                "build",
                "-t",
                "smithagents-agent:1",
                "--label",
                "smithagents.image=1",
                "-",
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap_or_else(|e| panic!("fake-docker did not start: {e}"));
        let mut stdin = child
            .stdin
            .take()
            .unwrap_or_else(|| panic!("the build has no standard input"));
        stdin
            .write_all(b"FROM example\n")
            .unwrap_or_else(|e| panic!("the Dockerfile was not read: {e}"));
        drop(stdin);
        child
            .wait_with_output()
            .unwrap_or_else(|e| panic!("the build did not end: {e}"))
    };
    fake.set("build", "1");
    let failed = build(&fake);
    assert_eq!(failed.status.code(), Some(1));
    assert!(text(&failed.stderr).contains("the build failed"));
    let images = std::fs::read_to_string(fake.dir().join("images")).unwrap_or_default();
    assert!(!images.contains("smithagents-agent:1"));
    fake.set("build", "0");
    let built = build(&fake);
    assert!(built.status.success());
    assert!(text(&built.stdout).contains("naming to smithagents-agent:1 done"));
    assert_eq!(read(&fake.dir().join("build.dockerfile")), "FROM example\n");
    let inspect = [
        "image",
        "inspect",
        "--format",
        "{{.Id}}",
        "smithagents-agent:1",
    ];
    assert!(docker(&fake, &inspect).status.success());
}

#[test]
fn no_kill_of_the_script_takes_a_double_dash() {
    // dash's `kill` builtin refuses `--` ("Illegal number"); macOS's sh
    // (bash) accepts it, so only the script's text can guard this here.
    let source = read(&FakeDocker::source());
    for (number, line) in source.lines().enumerate() {
        if let Some(at) = line.find("kill") {
            assert!(
                !line[at..].contains("--"),
                "line {} has a kill with --: {line}",
                number + 1
            );
        }
    }
}

#[test]
fn the_end_of_a_container_s_command_ends_what_it_left_running() {
    let tmp = tempfile::tempdir().unwrap_or_else(|e| panic!("no temporary folder: {e}"));
    let fake = with_image(tmp.path());
    let mut reaper = Reaper::default();
    let script = "sleep 600 & echo $! > child.tmp && mv child.tmp child.pid; exit 0";
    let run = reaper.start(
        Command::new(fake.file())
            .args([
                "run",
                "-i",
                "--name",
                "sa-1",
                "-v",
                "w:/work",
                "-w",
                "/work",
                "smithagents-agent:1",
                "sh",
                "-c",
                script,
            ])
            .stdin(Stdio::null()),
    );
    let child_file = fake.dir().join("volumes/w/child.pid");
    reaper.pids.push(child_file.clone());
    wait_for_file(&child_file);
    let child = read(&child_file).trim().to_owned();
    let status = reaper
        .child(run)
        .wait()
        .unwrap_or_else(|e| panic!("the run did not end: {e}"));
    let deadline = Instant::now() + Duration::from_secs(10);
    while running(&child) && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
    }
    // The reaper stays armed while an assert can still fail.
    assert_eq!(status.code(), Some(0));
    assert!(
        !running(&child),
        "the container's command ended and left its child"
    );
    reaper.disarm();
}

#[test]
fn a_finished_run_keeps_no_pid_and_rm_still_removes_its_folder() {
    let tmp = tempfile::tempdir().unwrap_or_else(|e| panic!("no temporary folder: {e}"));
    let fake = with_image(tmp.path());
    let out = docker(
        &fake,
        &["run", "-i", "--name", "sa-1", "smithagents-agent:1", "true"],
    );
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert!(fake.dir().join("containers/sa-1").is_dir());
    assert!(
        !fake.dir().join("containers/sa-1/pid").exists(),
        "a stopped container's group id may be another process group's now"
    );
    assert!(docker(&fake, &["rm", "-f", "sa-1"]).status.success());
    assert!(!fake.dir().join("containers/sa-1").exists());
}
