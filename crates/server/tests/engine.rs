//! The container engine through the stand-in: which file is the engine's, what a check
//! runs and finds, and (Task 7) when the daemon checks it.
mod common;

use smithagents_core::agent::{Agent, AgentProgram, AgentState, Isolation, Repo, SourceControl};
use smithagents_core::ids::{AgentId, RepoId};
use smithagents_core::intent::{AgentDefaults, ContainerSettings, IsolationSettings};
use smithagents_core::palette::palette;
use smithagents_core::program::{ContainerEngineStatus, EngineState, ImageState, ImageStatus};
use smithagents_plugin_host::{CommandOverride, OverrideTo};
use smithagents_server::engine::call::{call, call_with_input, CallFailed, Input, CALL_TIMEOUT};
use smithagents_server::engine::check::{
    check_engine, image_missing, BUILT_IMAGE, GUARDED, NOT_INSTALLED, NOT_RUNNING,
};
use smithagents_server::engine::container::{
    home_label, one_shot_args, volume_ls_args, ContainerNames, Labels, PUSH_SCRIPT, SETUP_SCRIPT,
};
use smithagents_server::engine::guard::ContainerGuard;
use smithagents_server::engine::image::{build_args, DOCKERFILE};
use smithagents_server::engine::lookup::{EngineFile, EngineLookup};
use smithagents_server::engine::{
    sweep_after_read, sweep_at_start, BuildEnd, ContainerEngine, SweepFailed, Swept,
};
use smithagents_server::store::{ContainerAgentIds, Store, StoreError};
use smithagents_test_support::FakeDocker;
use std::collections::BTreeSet;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use tokio_util::sync::CancellationToken;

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
    assert!(
        EngineLookup::new(vec![bin.clone()], named.clone(), true).file() == EngineFile::Guarded
    );
    assert!(EngineLookup::new(vec![bin], named, false).file() == EngineFile::NotFound);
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
    let named = |name: &str| {
        Some(CommandOverride {
            flag: "--docker-bin".into(),
            to: OverrideTo::Name(name.into()),
        })
    };
    // `podman` is another command a flag can name: under the guard it is never looked up either.
    let podman = smithagents_test_support::shell_script(
        &bin.join("podman"),
        &format!("echo ran > '{}'", marker.display()),
    );
    for name in ["docker", "podman"] {
        let guarded = EngineLookup::new(vec![bin.clone()], named(name), true);
        assert!(guarded.file() == EngineFile::Guarded, "{name}");
        let answer =
            check_engine(&guarded, BUILT_IMAGE, Duration::from_secs(10), path_only()).await;
        assert_eq!(
            (answer.status.state, answer.file),
            (EngineState::Guarded, None),
            "{name}"
        );
        assert!(!marker.exists(), "the guarded lookup ran {name}");
    }
    // The guard off: the same name is looked up as `docker` itself is (it runs nothing here).
    for (name, path) in [("docker", docker), ("podman", podman)] {
        let open = EngineLookup::new(vec![bin.clone()], named(name), false);
        assert!(
            open.file()
                == EngineFile::Found {
                    path,
                    flagged: true
                },
            "{name}"
        );
    }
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
    // Both were killed: the leader (the fake's shell) and its `sleep 600`, which only a kill of
    // the whole process group reaches.
    for pid_file in ["hang.pid", "hang.child.pid"] {
        wait_until_gone(&fake.dir().join(pid_file)).await;
    }
}

/// Waits, at most 8 s, for `pid_file` (the fake writes `hang.pid` last, whole: when it is
/// there, `hang.child.pid` is too), reads the process id in it and waits, at most 5 s more,
/// until that process is gone or a zombie not reaped yet. A process still running is killed
/// before the test fails, so no `sleep 600` is left behind.
async fn wait_until_gone(pid_file: &Path) {
    let file_deadline = Instant::now() + Duration::from_secs(8);
    let pid = loop {
        match std::fs::read_to_string(pid_file) {
            Ok(text) if !text.trim().is_empty() => break text.trim().to_owned(),
            _ if Instant::now() >= file_deadline => {
                panic!("the fake never reached its hang: no process id in time")
            }
            _ => tokio::time::sleep(Duration::from_millis(50)).await,
        }
    };
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let out = std::process::Command::new("ps")
            .args(["-o", "stat=", "-p", &pid])
            .output()
            .unwrap_or_else(|e| panic!("could not run ps: {e}"));
        let stat = String::from_utf8_lossy(&out.stdout).trim().to_owned();
        if stat.is_empty() || stat.starts_with('Z') {
            return;
        }
        if Instant::now() >= deadline {
            let _ = std::process::Command::new("kill")
                .args(["-9", &pid])
                .status();
            panic!("process {pid} of the hung engine is still running: {stat}");
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// A store and an engine over the stand-in; the store's defaults as `default` says.
async fn engine_over(
    fake: &FakeDocker,
    default: Isolation,
    image: Option<&str>,
) -> (Store, ContainerEngine) {
    let store = Store::open_in_memory()
        .await
        .unwrap_or_else(|e| panic!("store: {e}"));
    let defaults = AgentDefaults {
        isolation: IsolationSettings {
            default,
            container: ContainerSettings {
                image: image.map(Into::into),
                ..ContainerSettings::default()
            },
            ..IsolationSettings::default()
        },
        ..AgentDefaults::default()
    };
    store
        .set_setting("agent_defaults", &defaults)
        .await
        .unwrap_or_else(|e| panic!("defaults: {e}"));
    let engine = ContainerEngine::new(EngineLookup::flagged(fake.file()), store.clone());
    (store, engine)
}

#[tokio::test]
async fn nothing_wanted_runs_nothing() {
    let tmp = tempfile::tempdir().unwrap();
    let fake = FakeDocker::new(tmp.path());
    let (_store, engine) = engine_over(&fake, Isolation::Worktree, None).await;
    assert!(!engine.settle().await);
    assert_eq!(engine.status(), ContainerEngineStatus::default());
    assert_eq!(engine.check().await, ContainerEngineStatus::default());
    assert_eq!(engine.status(), ContainerEngineStatus::default());
    assert!(fake.calls().is_empty(), "nothing wanted: nothing ran");
}

#[tokio::test]
async fn a_container_default_wants_the_engine_and_only_a_check_runs_it() {
    let tmp = tempfile::tempdir().unwrap();
    let fake = FakeDocker::new(tmp.path());
    let (_store, engine) = engine_over(&fake, Isolation::Container, None).await;
    assert!(engine.settle().await);
    assert_eq!(
        engine.status(),
        ContainerEngineStatus::default(),
        "nothing held: unknown"
    );
    assert!(fake.calls().is_empty(), "a read runs nothing");
    let checked = engine.check().await;
    assert_eq!(
        (checked.state, checked.version.as_deref()),
        (EngineState::Ready, Some("27.3.1"))
    );
    assert_eq!(engine.status(), checked);
    assert_eq!(fake.calls().len(), 2);
}

#[tokio::test]
async fn an_open_container_agent_wants_the_engine_and_a_closed_one_does_not() {
    let tmp = tempfile::tempdir().unwrap();
    let fake = FakeDocker::new(tmp.path());
    let (store, engine) = engine_over(&fake, Isolation::Worktree, None).await;
    let repo = Repo {
        id: RepoId::new(),
        path: "/repos/engine".into(),
        source_control: Some(SourceControl::Git {
            default_branch: "main".into(),
        }),
        created_at: chrono::Utc::now(),
    };
    store.insert_repo(&repo).await.unwrap();
    let agent = Agent {
        id: AgentId::new(),
        name: "Mars".into(),
        color: palette()[0],
        repo_id: repo.id,
        worktree_path: "/path/to/home/containers/mars".into(),
        branch: Some("agent/mars".into()),
        harness_session_id: None,
        state: AgentState::Idle,
        created_at: chrono::Utc::now(),
        closed_at: None,
        intent_id: None,
        program: AgentProgram::ClaudeCode,
        isolation: Isolation::Container,
        delivery: None,
        sandbox: None,
    };
    store.insert_agent(&agent).await.unwrap();
    assert!(engine.settle().await);
    store
        .close_agent(agent.id, chrono::Utc::now())
        .await
        .unwrap();
    assert!(!engine.settle().await);
    assert!(fake.calls().is_empty());
}

#[tokio::test]
async fn the_image_the_settings_name_is_the_one_inspected() {
    let tmp = tempfile::tempdir().unwrap();
    let fake = FakeDocker::new(tmp.path());
    let (_store, engine) = engine_over(&fake, Isolation::Container, Some("example/agent:2")).await;
    let checked = engine.check().await;
    assert_eq!(
        checked.image,
        Some(ImageStatus {
            name: "example/agent:2".into(),
            state: ImageState::Missing,
            sentence: Some(image_missing("example/agent:2")),
        })
    );
    assert_eq!(
        fake.calls()[1].args.last().map(String::as_str),
        Some("example/agent:2")
    );
}

#[tokio::test]
async fn ready_uses_an_answer_while_it_is_young_and_checks_again_after() {
    let tmp = tempfile::tempdir().unwrap();
    let fake = FakeDocker::new(tmp.path());
    fake.set("images", "smithagents-agent:1\n");
    // `ready` does not ask whether the engine is wanted: plan 2 calls it as it makes the first
    // container agent (ruling (c) in the Global Constraints). Nothing in the daemon calls it here.
    let (_store, engine) = engine_over(&fake, Isolation::Worktree, None).await;
    let ready = engine.ready(BUILT_IMAGE).await.unwrap();
    assert_eq!(
        (
            ready.file.as_path(),
            ready.version.as_str(),
            ready.image.state
        ),
        (fake.file(), "27.3.1", ImageState::Present)
    );
    assert!(
        !format!("{ready:?}").contains(&tmp.path().display().to_string()),
        "Debug prints no path"
    );
    let ran = fake.calls().len();
    let young = Duration::from_secs(60);
    let ten = Duration::from_secs(10);
    engine.ready_with(BUILT_IMAGE, young, ten).await.unwrap();
    assert_eq!(fake.calls().len(), ran, "a young answer is used");
    engine
        .ready_with(BUILT_IMAGE, Duration::ZERO, ten)
        .await
        .unwrap();
    assert_eq!(fake.calls().len(), ran + 2, "an old one is checked again");
    fake.set("state", "not_running");
    let refused = engine
        .ready_with(BUILT_IMAGE, Duration::ZERO, ten)
        .await
        .unwrap_err();
    assert_eq!(refused.state, EngineState::NotRunning);
    let ran = fake.calls().len();
    assert_eq!(
        engine
            .ready_with(BUILT_IMAGE, Duration::ZERO, ten)
            .await
            .unwrap_err(),
        refused
    );
    assert_eq!(fake.calls().len(), ran, "a young refusal is answered");
    assert_eq!(
        engine
            .ready_with("example/other:1", Duration::ZERO, ten)
            .await
            .unwrap_err(),
        refused,
        "a refusal that names no image is for any image"
    );
    assert_eq!(fake.calls().len(), ran, "and it is not checked again");
    fake.set("state", "ready");
    engine
        .ready_with(BUILT_IMAGE, Duration::ZERO, Duration::ZERO)
        .await
        .unwrap();
    assert_eq!(
        fake.calls().len(),
        ran + 2,
        "an old refusal is checked again"
    );
}

#[tokio::test]
async fn a_held_answer_is_used_only_for_the_image_it_was_made_for() {
    let tmp = tempfile::tempdir().unwrap();
    let fake = FakeDocker::new(tmp.path());
    fake.set("images", "example/agent:1\n");
    let (_store, engine) = engine_over(&fake, Isolation::Container, Some("example/agent:1")).await;
    let checked = engine.check().await;
    assert_eq!(
        checked.image.map(|image| image.state),
        Some(ImageState::Present)
    );
    let ran = fake.calls().len();
    let (young, ten) = (Duration::from_secs(60), Duration::from_secs(10));
    let b = engine
        .ready_with("example/agent:2", young, ten)
        .await
        .unwrap();
    assert_eq!(
        fake.calls().len(),
        ran + 2,
        "another image is checked again"
    );
    assert_eq!(
        (b.image.name.as_str(), b.image.state),
        ("example/agent:2", ImageState::Missing)
    );
    let a = engine
        .ready_with("example/agent:1", young, ten)
        .await
        .unwrap();
    assert_eq!(fake.calls().len(), ran + 4, "the answer for B is not A's");
    assert_eq!(
        (a.image.name.as_str(), a.image.state),
        ("example/agent:1", ImageState::Present)
    );
    engine
        .ready_with("example/agent:1", young, ten)
        .await
        .unwrap();
    assert_eq!(fake.calls().len(), ran + 4, "the same image is reused");
}

#[tokio::test]
async fn a_ready_answer_without_its_image_is_held_as_a_refusal_is() {
    let tmp = tempfile::tempdir().unwrap();
    let fake = FakeDocker::new(tmp.path());
    let (_store, engine) = engine_over(&fake, Isolation::Worktree, None).await;
    let (young, ten) = (Duration::from_secs(60), Duration::from_secs(10));
    let first = engine.ready(BUILT_IMAGE).await.unwrap();
    assert_eq!(first.image.state, ImageState::Missing);
    let ran = fake.calls().len();
    engine.ready_with(BUILT_IMAGE, young, ten).await.unwrap();
    assert_eq!(
        fake.calls().len(),
        ran,
        "held for refuses_for: used while young"
    );
    fake.set("images", "smithagents-agent:1\n");
    let again = engine
        .ready_with(BUILT_IMAGE, young, Duration::ZERO)
        .await
        .unwrap();
    assert_eq!(
        fake.calls().len(),
        ran + 2,
        "past refuses_for it is asked again"
    );
    assert_eq!(again.image.state, ImageState::Present);
}

#[tokio::test]
async fn an_image_name_that_is_not_valid_is_never_handed_to_the_engine() {
    let tmp = tempfile::tempdir().unwrap();
    let fake = FakeDocker::new(tmp.path());
    fake.set("images", "--help\n");
    let (_store, engine) = engine_over(&fake, Isolation::Container, Some("--help")).await;
    let checked = engine.check().await;
    assert_eq!(checked.state, EngineState::Ready);
    assert_eq!(
        checked.image,
        Some(ImageStatus {
            name: "--help".into(),
            state: ImageState::Missing,
            sentence: Some(image_missing("--help")),
        })
    );
    let ready = engine
        .ready_with("-v", Duration::ZERO, Duration::ZERO)
        .await
        .unwrap();
    assert_eq!(ready.image.state, ImageState::Missing);
    let calls = fake.calls();
    assert_eq!(calls.len(), 2, "two version calls and no inspect");
    assert!(
        calls
            .iter()
            .all(|call| call.args.first().map(String::as_str) == Some("version")),
        "{calls:?}"
    );
}

#[tokio::test]
async fn a_check_logs_its_state_word_and_nothing_the_engine_said() {
    let logs = common::logs::logs();
    let tmp = tempfile::tempdir().unwrap();
    let fake = FakeDocker::new(tmp.path());
    fake.set("version", "27.3.1-check-log-marker\n");
    let (_store, engine) =
        engine_over(&fake, Isolation::Container, Some("example/log-marker:1")).await;
    assert_eq!(engine.check().await.state, EngineState::Ready);
    let text = logs.text();
    assert!(
        text.lines()
            .any(|l| l.contains("container engine checked") && l.contains("state=ready")),
        "{text}"
    );
    assert!(
        !text.contains("check-log-marker"),
        "what the engine printed was logged"
    );
    assert!(
        !text.contains("example/log-marker"),
        "the image's name was logged"
    );
    assert!(
        !text.contains(&tmp.path().display().to_string()),
        "a path was logged"
    );
}

/// The test process's own variables, as the daemon's snapshot is.
fn snap() -> Vec<(OsString, OsString)> {
    std::env::vars_os().collect()
}

fn words(list: &[&str]) -> Vec<String> {
    list.iter().map(|w| (*w).to_owned()).collect()
}

#[tokio::test]
async fn a_call_hands_its_values_by_name() {
    let tmp = tempfile::tempdir().unwrap();
    let fake = FakeDocker::new(tmp.path());
    fake.set("images", "img\n");
    let args = words(&[
        "run",
        "--rm",
        "-e",
        "SA_CALL_VALUE",
        "img",
        "sh",
        "-c",
        "printf %s \"$SA_CALL_VALUE\"",
    ]);
    let values = [("SA_CALL_VALUE".into(), "sa-call-value-7c1e".into())];
    let called = call(
        fake.file(),
        tmp.path(),
        &args,
        &values,
        CALL_TIMEOUT,
        &snap(),
    )
    .await
    .unwrap();
    assert_eq!(
        (called.status, called.stdout.as_str()),
        (Some(0), "sa-call-value-7c1e")
    );
    let recorded = fake.calls();
    assert!(recorded[0].env.contains(&"SA_CALL_VALUE".to_owned()));
    assert!(recorded
        .iter()
        .all(|c| c.args.iter().all(|a| !a.contains("sa-call-value-7c1e"))));
}

#[tokio::test]
async fn a_call_keeps_the_last_line_of_its_errors() {
    let tmp = tempfile::tempdir().unwrap();
    let fake = FakeDocker::new(tmp.path());
    fake.set("images", "img\n");
    let args = words(&[
        "run",
        "--rm",
        "img",
        "sh",
        "-c",
        "echo one >&2; echo two >&2; echo >&2; exit 3",
    ]);
    let called = call(fake.file(), tmp.path(), &args, &[], CALL_TIMEOUT, &snap())
        .await
        .unwrap();
    assert_eq!(
        (called.status, called.last_line.as_deref()),
        (Some(3), Some("two"))
    );
}

#[tokio::test]
async fn a_hung_call_is_killed_with_its_group() {
    let tmp = tempfile::tempdir().unwrap();
    let fake = FakeDocker::new(tmp.path());
    fake.set("images", "img\n");
    fake.set("hang", "volume");
    let started = Instant::now();
    // 2 s, as the check's own hang test: the fake records its call before it hangs.
    let answer = call(
        fake.file(),
        tmp.path(),
        &volume_ls_args("h"),
        &[],
        Duration::from_secs(2),
        &snap(),
    )
    .await;
    assert_eq!(answer.err(), Some(CallFailed::TimedOut));
    assert!(
        started.elapsed() < Duration::from_secs(8),
        "{:?}",
        started.elapsed()
    );
    // hang.pid is the fake (the group's leader), hang.child.pid its sleep: both gone.
    for pid_file in ["hang.pid", "hang.child.pid"] {
        wait_until_gone(&fake.dir().join(pid_file)).await;
    }
}

/// Polls `done` every 50 ms for at most `within`; panics saying `what` it waited for.
async fn wait_until(what: &str, within: Duration, done: impl Fn() -> bool) {
    let deadline = Instant::now() + within;
    while !done() {
        assert!(Instant::now() < deadline, "waited {within:?} for {what}");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// Waits, at most 8 s, until `file` exists.
async fn wait_for_file(file: &Path) {
    wait_until("a file of the fake", Duration::from_secs(8), || {
        file.exists()
    })
    .await;
}

/// The labels of the agent whose id begins with `0123456789ab`.
fn labels() -> Labels {
    let agent = "01234567-89ab-4def-8123-456789abcdef"
        .parse()
        .unwrap_or_else(|e| panic!("not an agent id: {e}"));
    Labels {
        home: "0123456789abcdef".into(),
        agent,
    }
}

#[tokio::test]
async fn a_one_shot_call_that_times_out_is_removed() {
    let tmp = tempfile::tempdir().unwrap();
    let fake = FakeDocker::new(tmp.path());
    fake.set("images", "smithagents-agent:1\n");
    fake.set("hang", "run");
    let (_store, engine) = engine_over(&fake, Isolation::Container, None).await;
    let args = one_shot_args(
        "sa-0123456789ab-push",
        &labels(),
        "smithagents-agent:1",
        &[],
        PUSH_SCRIPT,
        &["", "agent/x", "https://example.invalid/octo/alpha.git"],
    );
    let answer = engine
        .one_shot(
            fake.file(),
            tmp.path(),
            "sa-0123456789ab-push",
            &args,
            &[],
            Duration::from_secs(2),
        )
        .await;
    assert_eq!(answer.err(), Some(CallFailed::TimedOut));
    // one_shot awaited its removal before it answered: no wait here.
    assert!(fake
        .calls()
        .iter()
        .any(|c| c.args == ["rm", "-f", "sa-0123456789ab-push"]));
    assert!(engine.in_flight().names().is_empty());
    for pid_file in ["hang.pid", "hang.child.pid"] {
        wait_until_gone(&fake.dir().join(pid_file)).await;
    }
}

#[tokio::test]
async fn a_dropped_one_shot_call_kills_its_group_and_removes_its_container() {
    let tmp = tempfile::tempdir().unwrap();
    let fake = FakeDocker::new(tmp.path());
    fake.set("images", "smithagents-agent:1\n");
    fake.set("hang", "run");
    let (_store, engine) = engine_over(&fake, Isolation::Container, None).await;
    let args = one_shot_args(
        "sa-0123456789ab-setup",
        &labels(),
        "smithagents-agent:1",
        &[],
        SETUP_SCRIPT,
        &["", "main", "r", "b", "n", "e"],
    );
    let running = tokio::spawn({
        let (engine, file, cwd) = (
            engine.clone(),
            fake.file().to_owned(),
            tmp.path().to_owned(),
        );
        async move {
            engine
                .one_shot(
                    &file,
                    &cwd,
                    "sa-0123456789ab-setup",
                    &args,
                    &[],
                    Duration::from_secs(600),
                )
                .await
        }
    });
    wait_for_file(&fake.dir().join("hang.pid")).await;
    assert_eq!(engine.in_flight().names(), ["sa-0123456789ab-setup"]);
    running.abort();
    for pid_file in ["hang.pid", "hang.child.pid"] {
        wait_until_gone(&fake.dir().join(pid_file)).await;
    }
    wait_until("the recorded rm -f", Duration::from_secs(15), || {
        fake.calls()
            .iter()
            .any(|c| c.args == ["rm", "-f", "sa-0123456789ab-setup"])
    })
    .await;
    wait_until("the in-flight set empty", Duration::from_secs(5), || {
        engine.in_flight().names().is_empty()
    })
    .await;
}

#[tokio::test]
async fn a_guard_that_ends_after_a_newer_one_armed_leaves_the_newer_entry() {
    let tmp = tempfile::tempdir().unwrap();
    let fake = FakeDocker::new(tmp.path());
    let (_store, engine) = engine_over(&fake, Isolation::Container, None).await;
    let in_flight = engine.in_flight();
    let name = "sa-0123456789ab";
    // The second turn of the agent is armed while the first guard's removal
    // has not ended.
    let first = ContainerGuard::arm(&in_flight, fake.file(), name);
    let second = ContainerGuard::arm(&in_flight, fake.file(), name);
    first.remove().await;
    assert_eq!(
        in_flight.names(),
        [name],
        "the first guard's end took the second's entry out"
    );
    // Its own end takes it out.
    second.disarm();
    assert!(in_flight.names().is_empty());
}

/// A container of the copy named `name`, labelled with `home_label`, left
/// running (its command sleeps); waits until the copy has made it. The
/// child is the `run` command, which the removal of the container ends.
async fn plant(fake: &FakeDocker, name: &str, home_label: &str) -> std::process::Child {
    let child = std::process::Command::new(fake.file())
        .args(["run", "--name", name, "--label"])
        .arg(format!("smithagents.home={home_label}"))
        .args(["smithagents-agent:1", "sleep", "600"])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap_or_else(|e| panic!("could not start the copy: {e}"));
    wait_for_file(&fake.dir().join(format!("containers/{name}/pid"))).await;
    child
}

/// A volume `name` of the copy, labelled with `home_label`.
fn volume(fake: &FakeDocker, name: &str, home_label: &str) {
    let made = fake.docker(&[
        "volume",
        "create",
        "--label",
        &format!("smithagents.home={home_label}"),
        name,
    ]);
    assert!(made.status.success(), "could not make the volume {name}");
}

fn ids(open: &[AgentId], closed: &[AgentId]) -> ContainerAgentIds {
    ContainerAgentIds {
        open: open.to_vec(),
        closed: closed.to_vec(),
    }
}

/// The names the copy lists as volumes, in a set.
fn volumes_left(fake: &FakeDocker) -> BTreeSet<String> {
    let listed = fake.docker(&["volume", "ls", "-q"]);
    String::from_utf8_lossy(&listed.stdout)
        .lines()
        .map(String::from)
        .collect()
}

#[tokio::test]
async fn the_sweep_removes_a_closed_agent_s_volumes_and_keeps_every_other() {
    let tmp = tempfile::tempdir().unwrap();
    let fake = FakeDocker::new(tmp.path());
    fake.set("images", "smithagents-agent:1\n");
    let (_store, engine) = engine_over(&fake, Isolation::Container, None).await;
    let home = tmp.path().join("home");
    std::fs::create_dir(&home).unwrap();
    let h = home_label(&home);
    // a is open (its row may be Dead), b is closed, c has no row at all.
    let (a, b, c) = (AgentId::new(), AgentId::new(), AgentId::new());
    let (na, nb, nc) = (
        ContainerNames::of(a),
        ContainerNames::of(b),
        ContainerNames::of(c),
    );
    for v in [&na.work, &na.home, &nb.work, &nb.home, &nc.work, &nc.home] {
        volume(&fake, v, &h);
    }
    volume(&fake, "other-volume", &h);
    volume(&fake, "sa-ffffffffffff-work", "another-home");
    let mut leftovers = [
        plant(&fake, &na.turn, &h).await,
        plant(&fake, &nb.push, &h).await,
    ];
    let mut elsewhere = plant(&fake, "sa-eeeeeeeeeeee", "another-home").await;
    let swept = engine.sweep(&home, &ids(&[a], &[b])).await.unwrap();
    assert_eq!(
        swept,
        Swept {
            containers: 2,
            volumes: 2,
            kept: 2,
            left: 0
        }
    );
    let kept: BTreeSet<String> = [
        na.home.clone(),
        na.work.clone(),
        nc.home.clone(),
        nc.work.clone(),
        "other-volume".into(),
        "sa-ffffffffffff-work".into(),
    ]
    .into();
    assert_eq!(
        volumes_left(&fake),
        kept,
        "a volume of no row is a person's work the daemon cannot place: kept (decision 151)"
    );
    for name in [&na.turn, &nb.push] {
        assert!(!fake.dir().join(format!("containers/{name}")).exists());
    }
    assert!(
        fake.dir().join("containers/sa-eeeeeeeeeeee").exists(),
        "another home's container is not this daemon's"
    );
    for child in &mut leftovers {
        child.wait().unwrap();
    }
    // Ends its group: no sleep is left.
    fake.docker(&["rm", "-f", "sa-eeeeeeeeeeee"]);
    elsewhere.wait().unwrap();
}

#[tokio::test]
async fn the_sweep_removes_nothing_when_the_agents_cannot_be_read() {
    let tmp = tempfile::tempdir().unwrap();
    let fake = FakeDocker::new(tmp.path());
    fake.set("images", "smithagents-agent:1\n");
    let (_store, engine) = engine_over(&fake, Isolation::Container, None).await;
    let home = tmp.path().join("home");
    std::fs::create_dir(&home).unwrap();
    let h = home_label(&home);
    let open = ContainerNames::of(AgentId::new());
    volume(&fake, &open.work, &h);
    let mut leftover = plant(&fake, &open.turn, &h).await;
    let before = fake.calls().len();
    assert_eq!(
        sweep_after_read(
            &engine,
            &home,
            Err(StoreError::Conflict("unreadable".into()))
        )
        .await,
        None
    );
    assert_eq!(
        fake.calls().len(),
        before,
        "nothing ran: no ps, no rm, no volume rm"
    );
    assert!(fake.dir().join(format!("volumes/{}", open.work)).is_dir());
    fake.docker(&["rm", "-f", &open.turn]);
    leftover.wait().unwrap();
}

#[tokio::test]
async fn container_paths_wait_for_the_sweep() {
    let tmp = tempfile::tempdir().unwrap();
    let fake = FakeDocker::new(tmp.path());
    let (_store, engine) = engine_over(&fake, Isolation::Container, None).await;
    // No sweep begun: at once.
    engine.after_sweep().await;
    let gate = engine.begin_sweep();
    assert!(
        tokio::time::timeout(Duration::from_millis(200), engine.after_sweep())
            .await
            .is_err(),
        "it waits while the gate is held"
    );
    drop(gate);
    assert!(
        tokio::time::timeout(Duration::from_secs(2), engine.after_sweep())
            .await
            .is_ok()
    );
}

#[tokio::test]
async fn the_start_s_sweep_runs_only_when_the_engine_is_wanted() {
    let tmp = tempfile::tempdir().unwrap();
    let fake = FakeDocker::new(tmp.path());
    fake.set("images", "smithagents-agent:1\n");
    let home = tmp.path().join("home");
    std::fs::create_dir(&home).unwrap();
    // Nothing wants the engine: nothing runs.
    let (store, engine) = engine_over(&fake, Isolation::Worktree, None).await;
    let gate = engine.begin_sweep();
    assert_eq!(
        sweep_at_start(engine.clone(), store, home.clone(), gate).await,
        None
    );
    assert!(fake.calls().is_empty());
    // A container default: it sweeps, and checks nothing.
    let (store, engine) = engine_over(&fake, Isolation::Container, None).await;
    let gate = engine.begin_sweep();
    assert_eq!(
        sweep_at_start(engine.clone(), store, home.clone(), gate).await,
        Some(Swept {
            containers: 0,
            volumes: 0,
            kept: 0,
            left: 0
        })
    );
    assert!(
        fake.calls()
            .iter()
            .all(|c| c.args[0] == "ps" || c.args[0] == "volume"),
        "no check at start: {:?}",
        fake.calls()
    );
    assert_eq!(
        engine.status().state,
        EngineState::Unknown,
        "the sweep keeps no status"
    );
}

fn ran(fake: &FakeDocker) -> bool {
    fake.calls().iter().any(|c| c.args[0] == "run")
}

#[tokio::test]
async fn a_one_shot_waits_for_the_sweep_before_it_reaches_the_engine() {
    let tmp = tempfile::tempdir().unwrap();
    let fake = FakeDocker::new(tmp.path());
    fake.set("images", "smithagents-agent:1\n");
    let (_store, engine) = engine_over(&fake, Isolation::Container, None).await;
    let args = one_shot_args(
        "sa-0123456789ab-status",
        &labels(),
        "smithagents-agent:1",
        &[],
        "true",
        &[],
    );
    let gate = engine.begin_sweep();
    let running = tokio::spawn({
        let (engine, file, cwd) = (
            engine.clone(),
            fake.file().to_owned(),
            tmp.path().to_owned(),
        );
        async move {
            engine
                .one_shot(
                    &file,
                    &cwd,
                    "sa-0123456789ab-status",
                    &args,
                    &[],
                    Duration::from_secs(30),
                )
                .await
        }
    });
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert!(!ran(&fake), "the gate is held: no run reached the engine");
    drop(gate);
    let answer = running.await.unwrap();
    assert!(answer.is_ok());
    assert!(ran(&fake), "the gate dropped: the call went through");
}

#[tokio::test]
async fn a_one_shot_retried_after_one_given_up_starts_after_the_removal() {
    let tmp = tempfile::tempdir().unwrap();
    // A stand-in whose `rm` takes a second and whose `run` refuses (125) a
    // name still in use, as the engine does.
    let marker = tmp.path().join("in-use");
    std::fs::write(&marker, "").unwrap();
    let body = format!(
        "M='{}'\ncase \"$1\" in\nrm) sleep 1; rm -f \"$M\" ;;\nrun) [ ! -e \"$M\" ] || exit 125; : > \"$M\" ;;\nesac",
        marker.display()
    );
    let file = smithagents_test_support::shell_script(&tmp.path().join("docker"), &body);
    let store = Store::open_in_memory()
        .await
        .unwrap_or_else(|e| panic!("store: {e}"));
    let engine = ContainerEngine::new(EngineLookup::flagged(&file), store);
    let name = "sa-0123456789ab-push";
    // The given-up one: its guard drops while its container still exists.
    drop(ContainerGuard::arm(&engine.in_flight(), &file, name));
    let args = vec!["run".to_owned(), "--name".to_owned(), name.to_owned()];
    let answer = engine
        .one_shot(&file, tmp.path(), name, &args, &[], Duration::from_secs(30))
        .await
        .unwrap();
    assert_eq!(
        answer.status,
        Some(0),
        "the engine refused the name still in use"
    );
    // Its own container is the one that is there now: the stale removal did not run after it.
    assert!(marker.exists());
}

/// A stand-in engine that logs each call's words to `log`, prints `ps_out`
/// for `ps` (a shell snippet), fails `volume` when `volume_fails`, and
/// prints the names it is given for `rm`.
fn listing_engine(dir: &Path, ps_out: &str, volume_fails: bool) -> (ContainerEngine, PathBuf) {
    let log = dir.join("stand.log");
    let volume = if volume_fails { "exit 1" } else { "exit 0" };
    let body = format!(
        "echo \"$*\" >> '{}'\ncase \"$1\" in\nps) {ps_out} ;;\nrm) shift 2; printf '%s\\n' \"$@\" ;;\nvolume) {volume} ;;\nesac",
        log.display()
    );
    let file = smithagents_test_support::shell_script(&dir.join("docker"), &body);
    let store = futures::executor::block_on(Store::open_in_memory())
        .unwrap_or_else(|e| panic!("store: {e}"));
    (
        ContainerEngine::new(EngineLookup::flagged(&file), store),
        log,
    )
}

#[tokio::test]
async fn a_listed_name_that_starts_with_a_dash_is_never_handed_to_rm() {
    let tmp = tempfile::tempdir().unwrap();
    let (engine, log) = listing_engine(tmp.path(), "printf '%s\\n' -bad sa-aaaaaaaaaaaa", false);
    let swept = engine
        .sweep(tmp.path(), &ContainerAgentIds::default())
        .await
        .unwrap();
    assert_eq!(swept.containers, 1);
    let calls = std::fs::read_to_string(log).unwrap();
    assert!(calls.contains("rm -f sa-aaaaaaaaaaaa\n"), "{calls}");
    assert!(!calls.contains("-bad"), "{calls}");
}

#[tokio::test]
async fn a_listing_cut_at_its_cap_drops_its_last_line() {
    let tmp = tempfile::tempdir().unwrap();
    // 18 bytes a line: the 4096-byte cap falls inside the 228th.
    let (engine, log) = listing_engine(
        tmp.path(),
        "i=0; while [ $i -lt 400 ]; do printf 'container-%07d\\n' $i; i=$((i+1)); done",
        false,
    );
    let swept = engine
        .sweep(tmp.path(), &ContainerAgentIds::default())
        .await
        .unwrap();
    assert_eq!(swept.containers, 227);
    assert_eq!(swept.left, 1, "a cut listing leaves something unseen");
    let calls = std::fs::read_to_string(log).unwrap();
    let rm = calls.lines().find(|l| l.starts_with("rm -f")).unwrap();
    assert!(rm.ends_with("container-0000226"), "half a name: {rm}");
}

#[tokio::test]
async fn an_owed_sweep_whose_listing_was_cut_keeps_its_mark() {
    let tmp = tempfile::tempdir().unwrap();
    let body = "case \"$1\" in\nps) i=0; while [ $i -lt 400 ]; do printf 'container-%07d\\n' $i; i=$((i+1)); done ;;\nrm) shift 2; printf '%s\\n' \"$@\" ;;\nesac";
    let file = smithagents_test_support::shell_script(&tmp.path().join("docker"), body);
    let store = Store::open_in_memory()
        .await
        .unwrap_or_else(|e| panic!("store: {e}"));
    store.owe_container_sweep().await.unwrap();
    let engine = ContainerEngine::new(EngineLookup::flagged(&file), store.clone());
    let gate = engine.begin_sweep();
    let swept = sweep_at_start(engine, store.clone(), tmp.path().to_owned(), gate)
        .await
        .unwrap_or_else(|| panic!("the sweep did not run"));
    assert_eq!(swept.left, 1);
    assert_eq!(
        store.container_sweep_owed().await.unwrap(),
        1,
        "the mark stays while a listing was cut"
    );
}

#[tokio::test]
async fn a_volume_listing_that_fails_after_ps_removes_nothing() {
    let tmp = tempfile::tempdir().unwrap();
    let (engine, log) = listing_engine(tmp.path(), "echo sa-aaaaaaaaaaaa", true);
    let swept = engine
        .sweep(tmp.path(), &ContainerAgentIds::default())
        .await;
    assert_eq!(swept, Err(SweepFailed::Call));
    let calls = std::fs::read_to_string(log).unwrap();
    assert!(!calls.contains("rm "), "{calls}");
}

#[tokio::test]
async fn a_call_with_input_hands_its_bytes_and_cuts_its_line_where_told() {
    let tmp = tempfile::tempdir().unwrap();
    let fake = FakeDocker::new(tmp.path());
    let given = Input {
        bytes: b"FROM scratch\n",
        line_max: 300,
    };
    let built = call_with_input(
        fake.file(),
        tmp.path(),
        &build_args("img:1"),
        &[],
        CALL_TIMEOUT,
        &snap(),
        given,
    )
    .await
    .unwrap();
    assert_eq!(built.status, Some(0));
    assert_eq!(
        std::fs::read_to_string(fake.dir().join("build.dockerfile")).unwrap(),
        "FROM scratch\n"
    );
    fake.set("images", "img\n");
    let loud = words(&[
        "run",
        "--rm",
        "img",
        "sh",
        "-c",
        "printf '%0400d' 0 >&2; exit 1",
    ]);
    let cut = |c: &smithagents_server::engine::call::Called| {
        c.last_line.as_ref().map(|l| l.chars().count())
    };
    let at_300 = call_with_input(
        fake.file(),
        tmp.path(),
        &loud,
        &[],
        CALL_TIMEOUT,
        &snap(),
        Input {
            bytes: &[],
            line_max: 300,
        },
    )
    .await
    .unwrap();
    assert_eq!(cut(&at_300), Some(300));
    let at_200 = call(fake.file(), tmp.path(), &loud, &[], CALL_TIMEOUT, &snap())
        .await
        .unwrap();
    assert_eq!(cut(&at_200), Some(200));
}

#[tokio::test]
async fn a_build_sends_the_dockerfile_and_leaves_the_image_present() {
    let tmp = tempfile::tempdir().unwrap();
    let fake = FakeDocker::new(tmp.path());
    let (_store, engine) = engine_over(&fake, Isolation::Container, None).await;
    assert_eq!(
        engine.check().await.image.unwrap().state,
        ImageState::Missing
    );
    let ticket = engine.try_begin_build().unwrap();
    assert_eq!(engine.status().image.unwrap().state, ImageState::Building);
    let ready = engine
        .ready_with(BUILT_IMAGE, Duration::ZERO, Duration::ZERO)
        .await
        .unwrap();
    let end = engine
        .build_image(ticket, &ready, tmp.path(), CancellationToken::new())
        .await;
    assert_eq!(end, BuildEnd::Built);
    assert_eq!(
        std::fs::read_to_string(fake.dir().join("build.dockerfile")).unwrap(),
        DOCKERFILE
    );
    assert!(fake
        .calls()
        .iter()
        .any(|c| c.args == build_args(BUILT_IMAGE)));
    assert!(!engine.building());
    assert_eq!(engine.status().image.unwrap().state, ImageState::Present);
}

#[tokio::test]
async fn a_failed_build_keeps_its_line_and_is_never_retried() {
    let tmp = tempfile::tempdir().unwrap();
    let fake = FakeDocker::new(tmp.path());
    fake.set("build", "22");
    let (_store, engine) = engine_over(&fake, Isolation::Container, None).await;
    engine.check().await;
    let ticket = engine.try_begin_build().unwrap();
    let ready = engine
        .ready_with(BUILT_IMAGE, Duration::ZERO, Duration::ZERO)
        .await
        .unwrap();
    assert_eq!(
        engine
            .build_image(ticket, &ready, tmp.path(), CancellationToken::new())
            .await,
        BuildEnd::Failed
    );
    engine.check().await;
    let image = engine.status().image.unwrap();
    assert_eq!(
        (image.state, image.sentence.as_deref()),
        (
            ImageState::Failed,
            Some("The image build failed: fake-docker: the build failed")
        )
    );
    let builds = fake
        .calls()
        .iter()
        .filter(|c| c.args.first().map(String::as_str) == Some("build"))
        .count();
    assert_eq!(builds, 1, "a failed build is never run again by itself");
}

#[tokio::test]
async fn after_a_build_the_status_is_about_the_owner_s_image_again() {
    let tmp = tempfile::tempdir().unwrap();
    let fake = FakeDocker::new(tmp.path());
    fake.set("images", "octo/agent:2\n");
    fake.set("build", "22");
    let (_store, engine) = engine_over(&fake, Isolation::Container, Some("octo/agent:2")).await;
    assert_eq!(engine.check().await.image.unwrap().name, "octo/agent:2");
    let ticket = engine.try_begin_build().unwrap();
    let ready = engine
        .ready_with(BUILT_IMAGE, Duration::ZERO, Duration::ZERO)
        .await
        .unwrap();
    assert_eq!(
        engine
            .build_image(ticket, &ready, tmp.path(), CancellationToken::new())
            .await,
        BuildEnd::Failed
    );
    let image = engine.status().image.unwrap();
    assert_eq!(
        (image.name.as_str(), image.state, image.sentence),
        ("octo/agent:2", ImageState::Present, None)
    );
}

#[tokio::test]
async fn a_check_during_a_build_keeps_it_building_and_a_cancel_kills_its_group() {
    let tmp = tempfile::tempdir().unwrap();
    let fake = FakeDocker::new(tmp.path());
    fake.set("hang", "build");
    let (_store, engine) = engine_over(&fake, Isolation::Container, None).await;
    engine.check().await;
    let ticket = engine.try_begin_build().unwrap();
    let ready = engine
        .ready_with(BUILT_IMAGE, Duration::ZERO, Duration::ZERO)
        .await
        .unwrap();
    let cancel = CancellationToken::new();
    let (building, token, dir) = (engine.clone(), cancel.clone(), tmp.path().to_path_buf());
    let task = tokio::spawn(async move { building.build_image(ticket, &ready, &dir, token).await });
    wait_for_file(&fake.dir().join("hang.pid")).await;
    engine.check().await;
    assert_eq!(engine.status().image.unwrap().state, ImageState::Building);
    assert!(engine.try_begin_build().is_none(), "one build at a time");
    cancel.cancel();
    assert_eq!(task.await.unwrap(), BuildEnd::Cancelled);
    wait_until_gone(&fake.dir().join("hang.pid")).await;
    wait_until_gone(&fake.dir().join("hang.child.pid")).await;
    assert!(!engine.building());
    assert_eq!(engine.status().image.unwrap().state, ImageState::Missing);
}

#[tokio::test]
async fn a_build_whose_future_is_dropped_kills_its_group_and_leaves_no_build() {
    let tmp = tempfile::tempdir().unwrap();
    let fake = FakeDocker::new(tmp.path());
    fake.set("hang", "build");
    let (_store, engine) = engine_over(&fake, Isolation::Container, None).await;
    engine.check().await;
    let ticket = engine.try_begin_build().unwrap();
    let ready = engine
        .ready_with(BUILT_IMAGE, Duration::ZERO, Duration::ZERO)
        .await
        .unwrap();
    let (building, dir) = (engine.clone(), tmp.path().to_path_buf());
    // The token is never cancelled: only the dropped future ends the build.
    let task = tokio::spawn(async move {
        building
            .build_image(ticket, &ready, &dir, CancellationToken::new())
            .await
    });
    wait_for_file(&fake.dir().join("hang.pid")).await;
    assert!(engine.building());
    task.abort();
    assert!(task.await.is_err(), "the task was aborted, not finished");
    wait_until_gone(&fake.dir().join("hang.pid")).await;
    wait_until_gone(&fake.dir().join("hang.child.pid")).await;
    wait_until("the state to be idle again", Duration::from_secs(5), || {
        !engine.building()
    })
    .await;
    assert_eq!(engine.status().image.unwrap().state, ImageState::Missing);
    assert!(engine.try_begin_build().is_some());
}

#[tokio::test]
async fn a_ticket_dropped_unused_leaves_no_build() {
    let tmp = tempfile::tempdir().unwrap();
    let fake = FakeDocker::new(tmp.path());
    let (_store, engine) = engine_over(&fake, Isolation::Container, None).await;
    drop(engine.try_begin_build().unwrap());
    assert!(!engine.building());
    assert!(engine.try_begin_build().is_some());
    assert!(fake.calls().is_empty(), "a ticket runs nothing");
}

#[tokio::test]
async fn a_build_logs_its_end_word_and_nothing_the_engine_said() {
    let logs = common::logs::logs();
    let tmp = tempfile::tempdir().unwrap();
    let fake = FakeDocker::new(tmp.path());
    fake.set("build", "3");
    let (_store, engine) = engine_over(&fake, Isolation::Container, None).await;
    engine.check().await;
    let ticket = engine.try_begin_build().unwrap();
    let ready = engine
        .ready_with(BUILT_IMAGE, Duration::ZERO, Duration::ZERO)
        .await
        .unwrap();
    engine
        .build_image(ticket, &ready, tmp.path(), CancellationToken::new())
        .await;
    let text = logs.text();
    assert!(
        text.lines()
            .any(|l| l.contains("container image build ended") && l.contains("end=failed")),
        "{text}"
    );
    assert!(
        !text.contains("the build failed"),
        "what the engine printed was logged"
    );
    assert!(
        !text.contains("smithagents-agent"),
        "the image's name was logged"
    );
    assert!(
        !text.contains(&tmp.path().display().to_string()),
        "a path was logged"
    );
}
