//! The stand-in engine on its own: what it records and answers. A daemon's
//! use of it is in `tests/engine.rs` and the daemon's process tests.
use smithagents_test_support::FakeDocker;
use std::process::{Command, Output, Stdio};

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
    for bad in ["a\nb", "a\tb", "a\u{1b}b"] {
        let out = docker(&fake, &["version", bad]);
        assert_eq!(out.status.code(), Some(97), "{bad:?}");
        assert!(text(&out.stderr).contains("control character"));
    }
    assert!(fake.calls().is_empty());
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

#[test]
fn a_hang_records_its_shell_and_its_sleeping_child_and_waits() {
    let tmp = tempfile::tempdir().unwrap_or_else(|e| panic!("no temporary folder: {e}"));
    let fake = FakeDocker::new(tmp.path());
    fake.set("hang", "version");
    let mut child = Command::new(fake.file())
        .arg("version")
        .stdout(Stdio::null())
        .spawn()
        .unwrap_or_else(|e| panic!("fake-docker did not start: {e}"));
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
    let waiting = child
        .try_wait()
        .unwrap_or_else(|e| panic!("could not look at the child: {e}"))
        .is_none();
    // The leader first, then its sleep, which a kill of the leader alone
    // leaves running; both are killed before any assert, so no `sleep 600`
    // is left behind.
    let _ = child.kill();
    let _ = child.wait();
    let sleep_still_ran = running(&sleep);
    let _ = Command::new("kill").args(["-9", &sleep]).status();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while running(&sleep) && std::time::Instant::now() < deadline {
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert!(
        waiting,
        "the hang's shell had ended instead of waiting on its sleep"
    );
    assert_eq!(pid, child.id(), "hang.pid is the fake's own shell");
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
