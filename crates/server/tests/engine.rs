//! The container engine through the stand-in: which file is the engine's, what a check
//! runs and finds, and (Task 7) when the daemon checks it.
mod common;

use smithagents_core::program::{ContainerEngineStatus, EngineState, ImageState, ImageStatus};
use smithagents_plugin_host::{CommandOverride, OverrideTo};
use smithagents_server::engine::check::{
    check_engine, image_missing, BUILT_IMAGE, GUARDED, NOT_INSTALLED, NOT_RUNNING,
};
use smithagents_server::engine::lookup::{EngineFile, EngineLookup};
use smithagents_test_support::FakeDocker;
use std::ffi::OsString;
use std::path::Path;
use std::time::{Duration, Instant};

/// What a shell adds to the variables it was given.
const SHELL_S_OWN: [&str; 4] = ["OLDPWD", "PWD", "SHLVL", "_"];

/// The test process's `PATH` and nothing else: the fake's own tools need it.
fn path_only() -> Vec<(OsString, OsString)> {
    std::env::var_os("PATH")
        .map(|p| vec![("PATH".into(), p)])
        .unwrap_or_default()
}

fn flag(file: &Path) -> Option<CommandOverride> {
    Some(CommandOverride {
        flag: "--docker-bin".into(),
        to: OverrideTo::Path(file.to_path_buf()),
    })
}

async fn check(fake: &FakeDocker) -> ContainerEngineStatus {
    check_engine(
        &EngineLookup::flagged(fake.file()),
        BUILT_IMAGE,
        Duration::from_secs(10),
        path_only(),
    )
    .await
    .status
}

#[test]
fn the_file_is_the_flag_s_else_the_folders_and_under_the_guard_the_flag_s_only() {
    let tmp = tempfile::tempdir().unwrap();
    let fake = FakeDocker::new(tmp.path());
    let bin = tmp.path().join("bin");
    let found = |path: &Path, flagged| EngineFile::Found {
        path: path.to_path_buf(),
        flagged,
    };
    assert!(EngineLookup::new(vec![bin.clone()], None, false).file() == found(fake.file(), false));
    assert!(EngineLookup::new(vec![bin.clone()], None, true).file() == EngineFile::Guarded);
    assert!(EngineLookup::new(Vec::new(), None, false).file() == EngineFile::NotFound);
    assert!(
        EngineLookup::new(vec![bin.clone()], flag(fake.file()), true).file()
            == found(fake.file(), true)
    );
    let missing = tmp.path().join("no-docker");
    assert!(
        EngineLookup::new(vec![bin.clone()], flag(&missing), false).file()
            == EngineFile::FlagUnusable(missing.clone())
    );
    let plain = tmp.path().join("plain-docker");
    std::fs::copy(fake.file(), &plain).unwrap();
    smithagents_test_support::chmod(&plain, 0o644);
    assert!(
        EngineLookup::new(Vec::new(), flag(&plain), true).file()
            == EngineFile::FlagUnusable(plain.clone())
    );
    let named = Some(CommandOverride {
        flag: "--docker-bin".into(),
        to: OverrideTo::Name("docker-dev".into()),
    });
    assert!(EngineLookup::new(vec![bin], named, true).file() == EngineFile::NotFound);
    assert!(EngineLookup::flagged(fake.file()).is_guarded());
    assert!(!format!("{:?}", EngineLookup::flagged(fake.file()))
        .contains(&tmp.path().display().to_string()));
    assert!(!format!("{:?}", EngineFile::FlagUnusable(missing)).contains("no-docker"));
    assert!(fake.calls().is_empty(), "a lookup runs nothing");
}

#[tokio::test]
async fn under_the_guard_docker_named_by_the_flag_is_never_looked_up() {
    let tmp = tempfile::tempdir().unwrap();
    let bin = tmp.path().join("bin");
    std::fs::create_dir(&bin).unwrap();
    let marker = tmp.path().join("ran");
    let docker = smithagents_test_support::shell_script(
        &bin.join("docker"),
        &format!("echo ran > '{}'", marker.display()),
    );
    let named = || {
        Some(CommandOverride {
            flag: "--docker-bin".into(),
            to: OverrideTo::Name("docker".into()),
        })
    };
    let guarded = EngineLookup::new(vec![bin.clone()], named(), true);
    assert!(guarded.file() == EngineFile::Guarded);
    let answer = check_engine(&guarded, BUILT_IMAGE, Duration::from_secs(10), path_only()).await;
    assert_eq!(
        (answer.status.state, answer.file),
        (EngineState::Guarded, None)
    );
    assert!(!marker.exists(), "the guarded lookup ran a docker");
    // The guard off: the same name is looked up as `docker` itself is (it runs nothing here).
    let open = EngineLookup::new(vec![bin], named(), false);
    assert!(
        open.file()
            == EngineFile::Found {
                path: docker,
                flagged: true
            }
    );
}

#[tokio::test]
async fn the_engine_s_answers_and_their_states() {
    let tmp = tempfile::tempdir().unwrap();
    let fake = FakeDocker::new(tmp.path());
    let path = Some(fake.file().display().to_string());
    let ready = |version: &str, image: ImageStatus| ContainerEngineStatus {
        state: EngineState::Ready,
        version: Some(version.into()),
        sentence: None,
        path: path.clone(),
        image: Some(image),
    };
    let missing = ImageStatus {
        name: BUILT_IMAGE.into(),
        state: ImageState::Missing,
        sentence: Some(image_missing(BUILT_IMAGE)),
    };
    assert_eq!(check(&fake).await, ready("27.3.1", missing.clone()));
    let calls = fake.calls();
    assert_eq!(
        calls.iter().map(|c| c.args.clone()).collect::<Vec<_>>(),
        [
            vec!["version", "--format", "{{.Server.Version}}"],
            vec![
                "image",
                "inspect",
                "--format",
                "{{.Id}}",
                "smithagents-agent:1"
            ],
        ]
    );
    fake.set("images", "smithagents-agent:1\n");
    let present = ImageStatus {
        name: BUILT_IMAGE.into(),
        state: ImageState::Present,
        sentence: None,
    };
    assert_eq!(check(&fake).await, ready("27.3.1", present.clone()));
    for (printed, shown) in [
        ("20.10.24+dfsg1\n", "20.10.24"),
        ("28.0.0-rc.1\n", "28.0.0"),
        ("20.10\n", "20.10.0"),
    ] {
        fake.set("version", printed);
        assert_eq!(
            check(&fake).await,
            ready(shown, present.clone()),
            "{printed:?}"
        );
    }
    let not_running = ContainerEngineStatus {
        state: EngineState::NotRunning,
        version: None,
        sentence: Some(NOT_RUNNING.into()),
        path: path.clone(),
        image: None,
    };
    for printed in ["", "\n", "v27.3.1\n", "27\n", "Cannot connect\n"] {
        fake.set("version", printed);
        assert_eq!(check(&fake).await, not_running, "{printed:?}");
    }
    std::fs::remove_file(fake.dir().join("version")).unwrap();
    fake.set("state", "not_running");
    let before = fake.calls().len();
    assert_eq!(check(&fake).await, not_running);
    assert_eq!(
        fake.calls().len(),
        before + 1,
        "no image inspect when not ready"
    );
    fake.set("state", "too_old");
    assert_eq!(
        check(&fake).await,
        ContainerEngineStatus {
            state: EngineState::TooOld,
            version: Some("19.3.12".into()),
            sentence: Some(
                "Docker 19.3.12 is older than SmithAgents needs (20.10 or later).".into()
            ),
            path,
            image: None,
        }
    );
}

#[tokio::test]
async fn the_states_that_run_nothing() {
    let tmp = tempfile::tempdir().unwrap();
    let fake = FakeDocker::new(tmp.path());
    let at = |lookup: EngineLookup| async move {
        check_engine(&lookup, BUILT_IMAGE, Duration::from_secs(10), path_only()).await
    };
    let guarded = at(EngineLookup::new(vec![tmp.path().join("bin")], None, true)).await;
    assert_eq!(
        (
            guarded.status.state,
            guarded.status.sentence.as_deref(),
            guarded.file
        ),
        (EngineState::Guarded, Some(GUARDED), None)
    );
    let none = at(EngineLookup::new(Vec::new(), None, false)).await;
    assert_eq!(
        (none.status.state, none.status.sentence.as_deref()),
        (EngineState::NotInstalled, Some(NOT_INSTALLED))
    );
    let missing = tmp.path().join("no-docker");
    let unusable = at(EngineLookup::flagged(&missing)).await;
    assert_eq!(
        unusable.status,
        ContainerEngineStatus {
            state: EngineState::FileUnusable,
            sentence: Some(format!(
                "The Docker program --docker-bin gives ({}) is not a file that can be run. Start the daemon with another --docker-bin.",
                missing.display()
            )),
            ..ContainerEngineStatus::default()
        }
    );
    assert_eq!(unusable.file, None);
    // Its sentence names the file; neither its Debug nor the status's prints it.
    assert!(
        !format!("{unusable:?}").contains("no-docker"),
        "EngineAnswer's Debug printed the file"
    );
    assert!(
        !format!("{:?}", unusable.status).contains("no-docker"),
        "the status's Debug printed the file"
    );
    assert!(fake.calls().is_empty());
}

#[tokio::test]
async fn a_file_that_cannot_start_is_not_installed_from_the_folders_and_unusable_from_the_flag() {
    let tmp = tempfile::tempdir().unwrap();
    let bin = tmp.path().join("bin");
    std::fs::create_dir(&bin).unwrap();
    let docker = bin.join("docker");
    // Never runs: its interpreter is not there, so the start itself fails.
    std::fs::write(
        &docker,
        "#!/nonexistent/sh\n[ -z \"$STAND_IN_WARM_UP\" ] || exit 0\n",
    )
    .unwrap();
    smithagents_test_support::chmod(&docker, 0o755);
    let from_folders = check_engine(
        &EngineLookup::new(vec![bin], None, false),
        BUILT_IMAGE,
        Duration::from_secs(10),
        path_only(),
    )
    .await;
    assert_eq!(
        (
            from_folders.status.state,
            from_folders.status.sentence.as_deref()
        ),
        (EngineState::NotInstalled, Some(NOT_INSTALLED))
    );
    let from_flag = check_engine(
        &EngineLookup::flagged(&docker),
        BUILT_IMAGE,
        Duration::from_secs(10),
        path_only(),
    )
    .await;
    assert_eq!(from_flag.status.state, EngineState::FileUnusable);
    // Neither ran: no `path` and no `file`, as for a flag whose file is not there (Decision 10).
    for answer in [&from_folders, &from_flag] {
        assert_eq!(
            (answer.status.path.as_deref(), answer.file.as_deref()),
            (None, None)
        );
    }
}

#[tokio::test]
async fn the_engine_sees_only_its_allowed_names() {
    let tmp = tempfile::tempdir().unwrap();
    let fake = FakeDocker::new(tmp.path());
    let mut snapshot = path_only();
    for (name, value) in [
        ("HOME", "/path/to/home"),
        ("DOCKER_HOST", "unix:///path/to/docker.sock"),
        ("DOCKER_PASSWORD", "LEAK-docker-5ecret"),
        ("AWS_SECRET_ACCESS_KEY", "LEAK-aws-5ecret"),
        ("SMITHAGENTS_SECRET_VAULT__TOKEN", "LEAK-vault-5ecret"),
        ("SMITHAGENTS_NO_ENGINE_LOOKUP", "1"),
        ("SSH_AUTH_SOCK", "/path/to/agent.sock"),
    ] {
        snapshot.push((name.into(), value.into()));
    }
    let answer = check_engine(
        &EngineLookup::flagged(fake.file()),
        BUILT_IMAGE,
        Duration::from_secs(10),
        snapshot,
    )
    .await;
    assert_eq!(answer.status.state, EngineState::Ready);
    for call in fake.calls() {
        let names: Vec<&str> = call
            .env
            .iter()
            .map(String::as_str)
            .filter(|n| !SHELL_S_OWN.contains(n))
            .collect();
        assert_eq!(
            names,
            ["DOCKER_HOST", "HOME", "PATH", "SSH_AUTH_SOCK"],
            "{:?}",
            call.args
        );
    }
    let log = std::fs::read_to_string(fake.dir().join("calls.log")).unwrap();
    assert!(!log.contains("LEAK-"), "{log}");
}

#[tokio::test]
async fn a_hung_engine_is_not_running_within_its_time() {
    let tmp = tempfile::tempdir().unwrap();
    let fake = FakeDocker::new(tmp.path());
    fake.set("hang", "version");
    let started = Instant::now();
    // 2 s: the fake records its call before it hangs, which takes a while under the gate's load.
    let answer = check_engine(
        &EngineLookup::flagged(fake.file()),
        BUILT_IMAGE,
        Duration::from_secs(2),
        path_only(),
    )
    .await;
    assert_eq!(answer.status.state, EngineState::NotRunning);
    // 2 s, then the group's stop (at most STOP_GRACE before its kill): well under 8 s.
    assert!(
        started.elapsed() < Duration::from_secs(8),
        "{:?}",
        started.elapsed()
    );
    // hang.pid is written last, whole: when it is there, hang.child.pid is too.
    let leader = std::fs::read_to_string(fake.dir().join("hang.pid"))
        .unwrap_or_else(|e| panic!("the fake never reached its hang within the check's 2 s: {e}"));
    let child = std::fs::read_to_string(fake.dir().join("hang.child.pid")).unwrap();
    // Both were killed: the leader (the fake's shell) and its `sleep 600`, which only a kill of
    // the whole process group reaches. Each is gone, or a zombie not reaped yet.
    for pid in [leader.trim(), child.trim()] {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let out = std::process::Command::new("ps")
                .args(["-o", "stat=", "-p", pid])
                .output()
                .unwrap();
            let stat = String::from_utf8_lossy(&out.stdout).trim().to_owned();
            if stat.is_empty() || stat.starts_with('Z') {
                break;
            }
            if Instant::now() >= deadline {
                // Leave no `sleep 600` behind, then fail.
                let _ = std::process::Command::new("kill")
                    .args(["-9", pid])
                    .status();
                panic!("process {pid} of the hung engine is still running: {stat}");
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }
}
