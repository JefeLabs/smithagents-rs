//! Docker Sandboxes' adapter: its environment, its runner and its check,
//! against the stand-in `fake-sbx`. No real `sbx`, `docker` or `box` is ever
//! run.
#![cfg(unix)]

mod common;

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use axum::http::StatusCode;
use futures::StreamExt;
use smithagents_core::agent::{
    AddSourceControl, Agent, AgentProgram, AgentState, Isolation, Repo, Role, TurnMode,
};
use smithagents_core::event::{Event, EventKind};
use smithagents_core::ids::AgentId;
use smithagents_core::intent::{AgentDefaults, IsolationSettings};
use smithagents_core::limits::MemoryReading;
use smithagents_core::sandbox::{
    AgentSandbox, RouteHeader, RouteKind, SandboxChoice, SandboxKind, SandboxSettings,
    SandboxState, SecretRoute,
};
use smithagents_plugin_host::{
    CommandFinder, CommandOverride, CommandState, OverrideTo, Secret, StaticSecrets,
};
use smithagents_plugin_protocol::Manifest;
use smithagents_server::engine::container::{DEFAULT_EMAIL, DEFAULT_NAME};
use smithagents_server::events::{DeltaHub, EventBus};
use smithagents_server::git::GIT_OWN_ENV;
use smithagents_server::harness::claude::ClaudeCodeHarness;
use smithagents_server::harness::programs::Programs;
use smithagents_server::harness::{Harness, HarnessError, HarnessEvent, TurnPlace, TurnRequest};
use smithagents_server::limits::{MachineProbe, ScriptedProbe};
use smithagents_server::paths::Paths;
use smithagents_server::plugins::{
    embedded_plugins, LoadedPlugin, ManagerConfig, Origin, PluginBackend, PluginManager,
    DOCKER_SANDBOXES_PLUGIN_ID,
};
use smithagents_server::programs::ProgramService;
use smithagents_server::repo_coord::RepoCoordinator;
use smithagents_server::repo_lock::RepoLocks;
use smithagents_server::sandbox::docker_sandboxes::back::{
    after_steps, locked_call_until, said_left, AfterSteps, LockedUntil,
};
use smithagents_server::sandbox::docker_sandboxes::check::check_sbx;
use smithagents_server::sandbox::docker_sandboxes::close::{
    held_commits, held_not_copied, sweep, undelivered, HELD_UNCOMMITTED,
};
use smithagents_server::sandbox::docker_sandboxes::create::{
    create_args, git_args, ls_args, make_sandbox, remove_sandbox, rm_args, sandbox_size,
    start_args, stop_args, SandboxSize,
};
use smithagents_server::sandbox::docker_sandboxes::env::{SbxConfig, SbxEnv, System};
use smithagents_server::sandbox::docker_sandboxes::name::sandbox_name;
use smithagents_server::sandbox::docker_sandboxes::record::{policy_log_args, read_totals};
use smithagents_server::sandbox::docker_sandboxes::runner::{
    args, call_sbx, SbxCall, SbxCallError, SbxOut, Wiped, SBX_CALL_FOR, SBX_CREATE_FOR,
};
use smithagents_server::sandbox::docker_sandboxes::state::{self, AgentFile};
use smithagents_server::sandbox::docker_sandboxes::turn::{
    exec_args, give_key, set_custom, start_sandbox, NO_CLAUDE,
};
use smithagents_server::sandbox::docker_sandboxes::DockerSandboxes;
use smithagents_server::sandbox::machine::Machine;
use smithagents_server::sandbox::routes::{
    InjectRoute, RouteTable, SBX_ENV_ALLOWLIST, SBX_LINUX_ENV,
};
use smithagents_server::sandbox::service::{SandboxConfig, SandboxService};
use smithagents_server::sandbox::{
    AdapterWords, SandboxAdapter, SandboxAdapters, SandboxCode, SandboxRun, SandboxTurnEnd,
    SandboxedAgent, ToolRecord, Undelivered, CANNOT_ASK,
};
use smithagents_server::secrets::{AgentEnv, AgentEnvSource, GitCredential};
use smithagents_server::service::{
    AgentService, AgentServiceConfig, ServiceError, AFTER_TURN_WHEN_STOPPING,
};
use smithagents_server::sign_ins::turn::TurnSignal;
use smithagents_server::store::Store;
use smithagents_server::tasks::TaskScope;
use smithagents_test_support::{claude_fixture, fake_claude, shell_script, FakeSbx, FakeSbxCall};
use tokio::sync::broadcast;

use common::sandbox::DOCKER_SANDBOXES_MANIFEST;

/// The branch the test repository's agent works on.
const BRANCH: &str = "agent/mercury-1a2b3c4d";

/// How long a test waits for what it is about to happen; reaching it means
/// the thing did not happen.
const PATIENCE: Duration = Duration::from_secs(60);

/// `diagnose` on a machine whose daemon does not run: the daemon check fails
/// and the two after it are skipped.
const NO_DAEMON: &str = r#"{"version":"v0.55.0","checks":[
  {"id":"daemon","name":"d","status":"fail","message":"not reachable","hint":"","detail":""},
  {"id":"authentication","name":"a","status":"skip","message":"","hint":"","detail":""},
  {"id":"global-network-policy","name":"g","status":"skip","message":"","hint":"","detail":""}],
  "summary":{"pass":0,"warn":0,"fail":1,"skip":2}}"#;

/// The adapter's configuration as a test runs it: built by `SbxConfig::new`,
/// as the daemon builds it, with the waits and bounds a stand-in shell script
/// can meet on a loaded machine.
fn test_config<I: IntoIterator<Item = (OsString, OsString)>>(
    paths: &Paths,
    snapshot: I,
    probe: Arc<dyn MachineProbe>,
    cpus: Option<usize>,
) -> SbxConfig {
    let mut config = SbxConfig::new(
        paths.clone(),
        SbxEnv::from_snapshot(snapshot, false),
        probe,
        cpus,
    );
    // The socket's address is macOS's, and the stand-in ignores it: tests
    // name the system, whatever this one is.
    config.system = System::MacOs;
    config.repo_wait = Duration::from_millis(300);
    // Generous: the production bounds (2 s and 1 s) race a stand-in that is a
    // shell script on a loaded machine. One test pins them.
    config.stopping_for = Duration::from_secs(10);
    config.stopping_stop_for = Duration::from_secs(2);
    // Generous too; the tests that time the question give less.
    config.undelivered_for = Duration::from_secs(20);
    config
}

/// A test's world: the stand-in `sbx` and the adapter's configuration, all
/// under the target folder.
struct T {
    _dir: tempfile::TempDir,
    sbx: FakeSbx,
    config: SbxConfig,
    /// The daemon's own folders, as `config` holds them.
    paths: Paths,
    /// The repository locks, shared by every call of a test.
    locks: RepoLocks,
    /// The test repository `alpha`: made by [`T::with_repo`], else not there.
    repo: PathBuf,
    /// The person's home as sbx is told it: invented, never made.
    user_home: PathBuf,
}

impl T {
    fn new() -> T {
        T::on(Arc::new(ScriptedProbe::plenty()), Some(8))
    }

    /// A world with the repository `alpha`, its identity invented and its
    /// agent's branch made at `main`, over a machine of the size
    /// `ScriptedProbe::plenty()` and 8 CPUs.
    fn with_repo() -> T {
        T::with_repo_on(Arc::new(ScriptedProbe::plenty()), Some(8))
    }

    /// As [`T::with_repo`], over the machine `probe` reads and `cpus` CPUs.
    fn with_repo_on(probe: Arc<dyn MachineProbe>, cpus: Option<usize>) -> T {
        let t = T::on(probe, cpus);
        std::fs::create_dir_all(&t.repo)
            .unwrap_or_else(|e| panic!("could not make {}: {e}", t.repo.display()));
        for args in [
            &["init", "-b", "main"][..],
            &["config", "user.name", "Test User"],
            &["config", "user.email", "test@example.invalid"],
            &["commit", "--allow-empty", "-m", "init"],
            &["branch", BRANCH, "main"],
        ] {
            t.git(args);
        }
        t
    }

    fn on(probe: Arc<dyn MachineProbe>, cpus: Option<usize>) -> T {
        let dir = tempfile::Builder::new()
            .tempdir_in(env!("CARGO_TARGET_TMPDIR"))
            .unwrap_or_else(|e| panic!("no temporary folder: {e}"));
        let sbx = FakeSbx::new(dir.path());
        let home = dir.path().join("home");
        std::fs::create_dir_all(&home)
            .unwrap_or_else(|e| panic!("could not make {}: {e}", home.display()));
        // What a person's daemon would hold, secrets and a socket among it.
        let snapshot = [
            ("PATH", "/usr/bin:/bin"),
            ("HOME", "/path/to/home"),
            ("USER", "someone"),
            ("SSH_AUTH_SOCK", "/path/to/agent.sock"),
            ("DOCKER_PASSWORD", "5ecret-d0cker"),
            ("AWS_SECRET_ACCESS_KEY", "5ecret-aws"),
            ("GIT_SSH_COMMAND", "/path/to/ssh"),
        ]
        .map(|(n, v)| (OsString::from(n), OsString::from(v)));
        let paths = Paths { home };
        let config = test_config(&paths, snapshot, probe, cpus);
        let repo = dir.path().join("repos/alpha");
        T {
            _dir: dir,
            sbx,
            config,
            paths,
            locks: RepoLocks::new(),
            repo,
            user_home: PathBuf::from("/path/to/home"),
        }
    }

    /// The daemon's home folder, where a call runs.
    fn home(&self) -> PathBuf {
        self.config.paths.home.clone()
    }

    /// What the real git printed for `args` in `dir`, on a scratch home with
    /// no system file and no global one, so no helper of this computer's can
    /// be asked.
    fn git_in(&self, dir: &Path, args: &[&str]) -> String {
        let scratch = self._dir.path().join("git-home");
        std::fs::create_dir_all(&scratch)
            .unwrap_or_else(|e| panic!("could not make {}: {e}", scratch.display()));
        let out = std::process::Command::new("git")
            .args(args)
            .current_dir(dir)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("HOME", &scratch)
            .env("LC_ALL", "C")
            .env_remove("GIT_DIR")
            .env_remove("GIT_WORK_TREE")
            .output()
            .unwrap_or_else(|e| panic!("git did not start: {e}"));
        assert!(
            out.status.success(),
            "git {args:?} failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).trim().to_owned()
    }

    /// What the real git printed for `args` in the test repository.
    fn git(&self, args: &[&str]) -> String {
        self.git_in(&self.repo, args)
    }

    /// A linked worktree of the test repository, on a branch of its own.
    fn linked_worktree(&self, name: &str) -> PathBuf {
        let folder = self._dir.path().join("repos").join(name);
        self.git(&["worktree", "add", "-b", name, &folder.to_string_lossy()]);
        folder
    }

    /// An agent as the daemon places a worktree agent whose copy is the
    /// tool's: its folder the empty `<home>/sandboxes/<id>/`, its branch made
    /// at `main`.
    fn worktree_agent(&self) -> SandboxedAgent {
        let id = AgentId::new();
        let folder = self.paths.sandbox_agent_dir(id);
        std::fs::create_dir_all(&folder)
            .unwrap_or_else(|e| panic!("could not make {}: {e}", folder.display()));
        self.agent(
            id,
            Isolation::Worktree,
            folder,
            self.repo.clone(),
            Some(BRANCH.to_owned()),
        )
    }

    /// A folder agent over `folder`.
    fn folder_agent(&self, folder: &Path) -> SandboxedAgent {
        self.agent(
            AgentId::new(),
            Isolation::Folder,
            folder.to_path_buf(),
            folder.to_path_buf(),
            None,
        )
    }

    fn agent(
        &self,
        id: AgentId,
        isolation: Isolation,
        folder: PathBuf,
        repository: PathBuf,
        branch: Option<String>,
    ) -> SandboxedAgent {
        SandboxedAgent {
            id,
            kind: SandboxKind::DockerSandboxes,
            sandbox: AgentSandbox {
                provider: SandboxKind::DockerSandboxes,
                policy: None,
            },
            isolation,
            program: AgentProgram::ClaudeCode,
            folder,
            repository,
            branch,
            tool: self.sbx.file().to_path_buf(),
            fixed_env: Vec::new(),
            made_with: None,
        }
    }

    /// Waits until the process `pid` is gone; one still running is a
    /// failure.
    fn wait_until_gone(&self, pid: &str) {
        let start = Instant::now();
        while is_running(pid) {
            assert!(start.elapsed() < PATIENCE, "{pid} still runs");
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

/// The names a call was given, less what a shell sets itself.
fn names_of(call: &FakeSbxCall) -> Vec<&str> {
    call.env
        .iter()
        .map(String::as_str)
        .filter(|name| !matches!(*name, "PWD" | "OLDPWD" | "SHLVL" | "_"))
        .collect()
}

/// Whether `pid` still runs. A child of this process that ended and is not yet
/// reaped does not count; a process that is not this one's child counts until
/// whatever it is a child of has reaped it.
fn is_running(pid: &str) -> bool {
    use rustix::process::{test_kill_process, waitid, Pid, WaitId, WaitIdOptions};
    let parsed = pid.parse().ok().and_then(Pid::from_raw);
    let Some(parsed) = parsed else {
        panic!("{pid:?} is not a pid");
    };
    let peek = WaitIdOptions::EXITED | WaitIdOptions::NOHANG | WaitIdOptions::NOWAIT;
    match waitid(WaitId::Pid(parsed), peek) {
        Ok(ended) => ended.is_none(),
        // Not a child of this process.
        Err(_) => test_kill_process(parsed).is_ok(),
    }
}

#[tokio::test]
async fn every_sbx_call_carries_only_sbx_s_environment() {
    let t = T::new();
    assert_eq!(
        check_sbx(t.sbx.file(), &t.config).await.state,
        SandboxState::Ready
    );
    t.sbx.set("diagnose", NO_DAEMON);
    t.sbx.set(
        "policy-ls-err",
        "error: not signed in to Docker\n  try: sbx login\n",
    );
    assert_eq!(
        check_sbx(t.sbx.file(), &t.config).await.state,
        SandboxState::NotSignedIn
    );
    let calls = t.sbx.calls();
    assert!(!calls.is_empty(), "the stand-in was never called");
    for call in calls {
        assert_eq!(
            call.args.first().map(String::as_str),
            Some("--no-input"),
            "{:?}",
            call.args
        );
        for name in names_of(&call) {
            assert!(
                SBX_ENV_ALLOWLIST.contains(&name)
                    || SBX_LINUX_ENV.contains(&name)
                    || name == "SBX_NO_TELEMETRY",
                "{name}"
            );
        }
        assert_eq!(
            call.set.get("SBX_NO_TELEMETRY").map(String::as_str),
            Some("1")
        );
    }
    assert!(!t.sbx.forbidden_ran());
}

#[tokio::test]
async fn a_value_goes_on_stdin_and_a_dropped_stdout_is_never_read() {
    let t = T::new();
    let out = call_sbx(
        t.sbx.file(),
        SbxCall {
            args: args(&[
                "secret",
                "set",
                "anthropic",
                "--sandbox",
                "sa-000000-000000000000",
            ]),
            cwd: t.home(),
            env: t.config.env.call_env(&[]),
            stdin: Some(Wiped::new(b"5ecret-key-0042\n".to_vec())),
            stdout: SbxOut::Drop,
            timeout: SBX_CALL_FOR,
        },
    )
    .await
    .unwrap_or_else(|e| panic!("the call failed: {e:?}"));
    assert_eq!(out.code, Some(0));
    assert!(out.stdout.is_empty());
    let calls = t.sbx.calls();
    assert!(calls.last().unwrap().stdin);
    // The fake did answer on its stdout: it was not read.
    assert!(
        !calls
            .iter()
            .flat_map(|call| call.args.iter())
            .any(|arg| arg.contains("5ecret-key-0042")),
        "the value is on a command line"
    );
}

#[tokio::test]
async fn a_kept_stdout_is_read_up_to_its_limit_and_a_file_that_is_not_there_is_a_spawn_error() {
    let t = T::new();
    let version = |max| SbxCall {
        args: args(&["--version"]),
        cwd: t.home(),
        env: t.config.env.call_env(&[]),
        stdin: None,
        stdout: SbxOut::Keep { max },
        timeout: SBX_CALL_FOR,
    };
    let out = call_sbx(t.sbx.file(), version(1024))
        .await
        .unwrap_or_else(|e| panic!("the call failed: {e:?}"));
    assert_eq!(out.code, Some(0));
    assert_eq!(
        String::from_utf8_lossy(&out.stdout).trim(),
        "sbx version v0.55.0"
    );
    // One byte more than the call keeps is too much, not a cut answer.
    let line = "sbx version v0.55.0\n".len();
    let said_too_much = call_sbx(t.sbx.file(), version(line - 1)).await;
    assert_eq!(said_too_much.err(), Some(SbxCallError::TooLarge));
    let kept_whole = call_sbx(t.sbx.file(), version(line)).await;
    assert!(kept_whole.is_ok(), "a stdout of exactly its limit is kept");
    let missing = call_sbx(&t.home().join("no-such-sbx"), version(1024)).await;
    assert_eq!(
        missing.err(),
        Some(SbxCallError::Spawn(std::io::ErrorKind::NotFound))
    );
}

#[tokio::test]
async fn a_check_that_cannot_tell_says_unknown_and_never_a_guess() {
    // No version in the answer: nothing more is asked.
    let t = T::new();
    t.sbx.set("version", "no version here\n");
    let answer = check_sbx(t.sbx.file(), &t.config).await;
    assert_eq!(
        (answer.state, answer.version),
        (SandboxState::Unknown, None)
    );
    assert_eq!(t.sbx.calls().len(), 1, "a check without a version went on");
    // A daemon that does not run and a refusal that is not the sign-in's.
    let t = T::new();
    t.sbx.set("diagnose", NO_DAEMON);
    t.sbx
        .set("policy-ls-err", "error: something else\n  try: sbx login\n");
    let answer = check_sbx(t.sbx.file(), &t.config).await;
    assert_eq!(
        (answer.state, answer.version.as_deref()),
        (SandboxState::Unknown, Some("0.55.0"))
    );
    assert!(answer.warnings.is_empty());
    // A document that cannot be read, from a call that exits 1.
    let t = T::new();
    t.sbx.set("diagnose", "not json");
    t.sbx.set("diagnose-exit", "1");
    let answer = check_sbx(t.sbx.file(), &t.config).await;
    assert_eq!(answer.state, SandboxState::Unknown);
    // A ready machine is never asked about its policy.
    let t = T::new();
    assert_eq!(
        check_sbx(t.sbx.file(), &t.config).await.state,
        SandboxState::Ready
    );
    let asked: Vec<Vec<String>> = t.sbx.calls().into_iter().map(|call| call.args).collect();
    assert_eq!(
        asked,
        [
            args(&["--version"]),
            args(&["diagnose", "--format", "json"])
        ]
    );
    assert!(!t.sbx.forbidden_ran());
}

#[tokio::test]
async fn a_call_past_its_time_is_killed_with_its_group() {
    let t = T::new();
    t.sbx.set("hang", "--version");
    let started = Instant::now();
    let out = call_sbx(
        t.sbx.file(),
        SbxCall {
            args: args(&["--version"]),
            cwd: t.home(),
            env: t.config.env.call_env(&[]),
            stdin: None,
            stdout: SbxOut::Keep { max: 1024 },
            timeout: Duration::from_millis(500),
        },
    )
    .await;
    assert_eq!(out.err(), Some(SbxCallError::TimedOut));
    assert!(
        started.elapsed() < Duration::from_secs(10),
        "a time-out of 500 ms took longer than 10 s"
    );
    t.wait_until_gone(&t.sbx.pid_of("hang.child.pid"));
}

fn words(list: &[&str]) -> Vec<String> {
    args(list)
}

#[test]
fn the_create_and_exec_lists_are_exact() {
    let size = SandboxSize {
        cpus: 4,
        memory_mib: 8192,
    };
    assert_eq!(
        create_args(
            "sa-0a1b2c-0123456789ab",
            Path::new("/path/to/alpha"),
            true,
            size
        ),
        words(&[
            "create",
            "--name",
            "sa-0a1b2c-0123456789ab",
            "--cpus",
            "4",
            "--memory",
            "8192m",
            "--skills=off",
            "--clone",
            "claude",
            "/path/to/alpha"
        ])
    );
    assert_eq!(
        create_args(
            "sa-0a1b2c-0123456789ab",
            Path::new("/path/to/notes"),
            false,
            size
        ),
        words(&[
            "create",
            "--name",
            "sa-0a1b2c-0123456789ab",
            "--cpus",
            "4",
            "--memory",
            "8192m",
            "--skills=off",
            "claude",
            "/path/to/notes"
        ])
    );
    assert_eq!(
        git_args(
            "sa-0a1b2c-0123456789ab",
            Path::new("/path/to/alpha"),
            &["status", "--porcelain"]
        ),
        words(&[
            "exec",
            "-w",
            "/path/to/alpha",
            "sa-0a1b2c-0123456789ab",
            "--",
            "git",
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "core.fsmonitor=false",
            "status",
            "--porcelain"
        ])
    );
    assert_eq!(
        start_args("sa-0a1b2c-0123456789ab"),
        words(&["run", "-d", "--name", "sa-0a1b2c-0123456789ab"])
    );
    assert_eq!(
        stop_args("sa-0a1b2c-0123456789ab"),
        words(&["stop", "sa-0a1b2c-0123456789ab"])
    );
    assert_eq!(
        rm_args("sa-0a1b2c-0123456789ab"),
        words(&["rm", "--force", "sa-0a1b2c-0123456789ab"])
    );
}

#[test]
fn the_size_is_the_machine_s_under_the_caps() {
    const GIB: u64 = 1024 * 1024 * 1024;
    let reading = |total: u64| {
        Some(MemoryReading {
            available_bytes: total / 4,
            total_bytes: total,
        })
    };
    assert_eq!(
        sandbox_size(Some(16), reading(64 * GIB)),
        SandboxSize {
            cpus: 4,
            memory_mib: 8192
        }
    );
    assert_eq!(
        sandbox_size(Some(2), reading(6 * GIB)),
        SandboxSize {
            cpus: 2,
            memory_mib: 3072
        }
    );
    assert_eq!(
        sandbox_size(None, None),
        SandboxSize {
            cpus: 2,
            memory_mib: 4096
        }
    );
    assert_eq!(
        sandbox_size(Some(8), reading(0)),
        SandboxSize {
            cpus: 4,
            memory_mib: 4096
        }
    );
}

#[tokio::test]
async fn the_create_is_given_the_size_its_probe_reads() {
    // A large machine, a small one and no reading, each through a probe the
    // test gives.
    for (cpus, total, want) in [
        (Some(16), Some(64u64 << 30), ["4", "8192m"]),
        (Some(2), Some(6u64 << 30), ["2", "3072m"]),
        (None, None, ["2", "4096m"]),
    ] {
        let probe = ScriptedProbe::plenty();
        probe.set_memory(total.map(|total| MemoryReading {
            available_bytes: total / 4,
            total_bytes: total,
        }));
        let t = T::with_repo_on(Arc::new(probe), cpus);
        make_sandbox(t.sbx.file(), &t.config, &t.locks, &t.worktree_agent())
            .await
            .unwrap_or_else(|e| panic!("the sandbox was not made: {e:?}"));
        let create = t
            .sbx
            .calls_named("create")
            .pop()
            .unwrap_or_else(|| panic!("no create call"));
        let at = |flag: &str| {
            let place = create
                .args
                .iter()
                .position(|a| a == flag)
                .unwrap_or_else(|| panic!("no {flag} in the create call"));
            create.args[place + 1].clone()
        };
        assert_eq!([at("--cpus"), at("--memory")], want);
    }
}

#[tokio::test]
async fn a_worktree_agent_s_sandbox_is_a_clone_on_its_branch_with_the_person_s_identity_and_stopped(
) {
    let t = T::with_repo();
    let agent = t.worktree_agent();
    make_sandbox(t.sbx.file(), &t.config, &t.locks, &agent)
        .await
        .unwrap_or_else(|e| panic!("the sandbox was not made: {e:?}"));
    let name = sandbox_name(&t.paths.home, agent.id);
    let clone = t.sbx.clone_of(&name);
    assert!(
        clone.is_dir(),
        "the sandbox holds no clone of the repository"
    );
    assert_eq!(
        t.git_in(&clone, &["rev-parse", "--abbrev-ref", "HEAD"]),
        BRANCH
    );
    assert_eq!(
        t.git_in(&clone, &["config", "--local", "user.name"]),
        "Test User"
    );
    assert_eq!(
        t.git_in(&clone, &["config", "--local", "user.email"]),
        "test@example.invalid"
    );
    assert!(
        t.sbx.running().is_empty(),
        "the sandbox runs after its making"
    );
    assert!(!t
        .git(&["config", "--list"])
        .contains(&format!("remote.sandbox-{name}")));
    let file = state::read(&t.paths, agent.id)
        .await
        .unwrap_or_else(|| panic!("no file for the agent"));
    let main = t.git(&["rev-parse", "main"]);
    assert_eq!(file.last_fetch, Some(main.clone()));
    assert_eq!(file.name, name);
    assert_eq!(file.repository.as_deref(), Some(t.repo.as_path()));
    assert_eq!(file.branch.as_deref(), Some(BRANCH));
    // The repository's own config never gains an identity.
    assert_eq!(
        t.git(&["config", "--local", "--get-all", "user.name"]),
        "Test User"
    );
    // The calls, exactly: the clone, the identity, the branch, the stop.
    let size = SandboxSize {
        cpus: 4,
        memory_mib: 8192,
    };
    let asked: Vec<Vec<String>> = t.sbx.calls().into_iter().map(|call| call.args).collect();
    assert_eq!(
        asked,
        [
            create_args(&name, &t.repo, true, size),
            git_args(&name, &t.repo, &["config", "user.name", "Test User"]),
            git_args(
                &name,
                &t.repo,
                &["config", "user.email", "test@example.invalid"]
            ),
            git_args(&name, &t.repo, &["switch", "-c", BRANCH, &main]),
            stop_args(&name),
        ]
    );
    assert!(!t.sbx.forbidden_ran());
}

/// What a making says of a refusal for `line`.
fn set_up_refused_for(line: &str) -> String {
    format!("Docker Sandboxes could not set up this agent: {line}.")
}

#[tokio::test]
async fn off_macos_or_with_no_home_a_worktree_agent_is_refused_at_the_making() {
    let mut t = T::with_repo();
    t.config.system = System::Other;
    let agent = t.worktree_agent();
    let refused = make_sandbox(t.sbx.file(), &t.config, &t.locks, &agent)
        .await
        .err()
        .unwrap_or_else(|| panic!("a worktree agent was made off macOS"));
    assert_eq!(refused.code, SandboxCode::SetupFailed);
    assert_eq!(
        refused.sentence,
        set_up_refused_for("SmithAgents knows Docker Sandboxes' address only on macOS")
    );
    // Nothing ran, and no file was left.
    assert!(t.sbx.calls().is_empty());
    assert!(state::read(&t.paths, agent.id).await.is_none());
    // On macOS with no home folder the line is the home's.
    let no_home = [("PATH", "/usr/bin:/bin")].map(|(n, v)| (OsString::from(n), OsString::from(v)));
    t.config = test_config(
        &t.paths,
        no_home,
        Arc::new(ScriptedProbe::plenty()),
        Some(8),
    );
    let refused = make_sandbox(t.sbx.file(), &t.config, &t.locks, &t.worktree_agent())
        .await
        .err()
        .unwrap_or_else(|| panic!("a worktree agent was made with no home"));
    assert_eq!(
        refused.sentence,
        set_up_refused_for("SmithAgents does not know this computer's home folder")
    );
    assert!(t.sbx.calls().is_empty());
}

#[tokio::test]
async fn off_macos_a_folder_agent_is_made_as_ever() {
    let mut t = T::with_repo();
    t.config.system = System::Other;
    let folder = t._dir.path().join("notes");
    std::fs::create_dir_all(&folder).unwrap_or_else(|e| panic!("no folder: {e}"));
    make_sandbox(t.sbx.file(), &t.config, &t.locks, &t.folder_agent(&folder))
        .await
        .unwrap_or_else(|e| panic!("a folder agent was refused off macOS: {e:?}"));
    assert!(!t.sbx.calls().is_empty());
}

#[tokio::test]
async fn a_folder_that_is_not_text_is_refused_at_the_making_and_never_changed() {
    use std::os::unix::ffi::OsStrExt;
    let t = T::with_repo();
    let folder = t
        ._dir
        .path()
        .join(std::ffi::OsStr::from_bytes(b"not-text-\xff"));
    // Not made: some file systems refuse such a name, and the refusal
    // comes before anything looks at the folder.
    let agent = t.folder_agent(&folder);
    let refused = make_sandbox(t.sbx.file(), &t.config, &t.locks, &agent)
        .await
        .err()
        .unwrap_or_else(|| panic!("a folder that is not text was made"));
    assert_eq!(refused.code, SandboxCode::SetupFailed);
    assert_eq!(
        refused.sentence,
        set_up_refused_for("a path SmithAgents must give git is not valid text")
    );
    assert!(t.sbx.calls().is_empty());
    assert!(state::read(&t.paths, agent.id).await.is_none());
    // A worktree agent whose repository is not text is refused alike.
    let repository = t
        ._dir
        .path()
        .join(std::ffi::OsStr::from_bytes(b"repo-\xfe"));
    let worktree = t.agent(
        AgentId::new(),
        Isolation::Worktree,
        t.paths.sandbox_agent_dir(AgentId::new()),
        repository,
        Some(BRANCH.to_owned()),
    );
    let refused = make_sandbox(t.sbx.file(), &t.config, &t.locks, &worktree)
        .await
        .err()
        .unwrap_or_else(|| panic!("a repository that is not text was used"));
    assert_eq!(
        refused.sentence,
        set_up_refused_for("a path SmithAgents must give git is not valid text")
    );
    assert!(t.sbx.calls().is_empty());
}

#[tokio::test]
async fn a_linked_worktree_folder_is_refused_before_sbx_runs() {
    let t = T::with_repo();
    let linked = t.linked_worktree("side");
    let refused = make_sandbox(t.sbx.file(), &t.config, &t.locks, &t.folder_agent(&linked))
        .await
        .err()
        .unwrap_or_else(|| panic!("a linked worktree was accepted"));
    assert_eq!(refused.code, SandboxCode::FolderRefused);
    assert_eq!(
        refused.sentence,
        "Docker Sandboxes cannot guard this folder: it is a linked worktree, whose git folder is outside it. Choose the worktree isolation for this repository."
    );
    assert!(t.sbx.calls().is_empty());
}

#[tokio::test]
async fn a_failed_create_removes_what_it_made_and_says_sbx_s_line() {
    let t = T::with_repo();
    t.sbx.set("create-exit", "1");
    t.sbx.set(
        "create-err",
        &format!(
            "  ✓ workspace — Git repository at {}\nerror: no space left under {}/x\n",
            t.repo.display(),
            t.user_home.display()
        ),
    );
    let agent = t.worktree_agent();
    let refused = make_sandbox(t.sbx.file(), &t.config, &t.locks, &agent)
        .await
        .err()
        .unwrap_or_else(|| panic!("a failed create was accepted"));
    assert_eq!(refused.code, SandboxCode::SetupFailed);
    assert_eq!(
        refused.sentence,
        "Docker Sandboxes could not set up this agent: no space left under ~/x."
    );
    // The stand-in answers 1 to `rm` of a name it never made, as sbx does:
    // sbx's list does not hold the name, so it is gone and the file goes.
    let asked: Vec<Vec<String>> = t.sbx.calls().into_iter().map(|call| call.args).collect();
    let name = sandbox_name(&t.paths.home, agent.id);
    assert_eq!(asked[asked.len() - 2..], [rm_args(&name), ls_args()]);
    assert!(
        state::read(&t.paths, agent.id).await.is_none(),
        "a refused create left a stale file"
    );
}

#[tokio::test]
async fn removal_deletes_the_fetched_refs_only_after_rm_answered() {
    let t = T::with_repo();
    let agent = t.worktree_agent();
    make_sandbox(t.sbx.file(), &t.config, &t.locks, &agent)
        .await
        .unwrap_or_else(|e| panic!("the sandbox was not made: {e:?}"));
    let name = sandbox_name(&t.paths.home, agent.id);
    t.git(&[
        "update-ref",
        &format!("refs/sandboxes/{name}/{BRANCH}"),
        "main",
    ]);
    t.sbx.set("rm-exit", "1");
    let refused = remove_sandbox(t.sbx.file(), &t.config, &t.locks, agent.id)
        .await
        .err()
        .unwrap_or_else(|| panic!("a refused rm was taken for a removal"));
    assert_eq!(refused.code, SandboxCode::SetupFailed);
    assert_eq!(
        refused.sentence,
        "Docker Sandboxes could not remove its sandbox."
    );
    assert!(
        !t.git(&["for-each-ref", "refs/sandboxes/"]).is_empty(),
        "a refused rm took the refs"
    );
    assert!(state::read(&t.paths, agent.id).await.is_some());
    t.sbx.set("rm-exit", "");
    remove_sandbox(t.sbx.file(), &t.config, &t.locks, agent.id)
        .await
        .unwrap_or_else(|e| panic!("the sandbox was not removed: {e:?}"));
    assert!(t.git(&["for-each-ref", "refs/sandboxes/"]).is_empty());
    assert!(state::read(&t.paths, agent.id).await.is_none());
    assert_eq!(
        t.git(&["rev-parse", BRANCH]),
        t.git(&["rev-parse", "main"]),
        "the agent's branch stays"
    );
}

#[tokio::test]
async fn a_folder_agent_s_sandbox_mounts_its_folder() {
    let t = T::with_repo();
    let folder = t._dir.path().join("notes");
    std::fs::create_dir_all(&folder).unwrap_or_else(|e| panic!("no folder: {e}"));
    let agent = t.folder_agent(&folder);
    make_sandbox(t.sbx.file(), &t.config, &t.locks, &agent)
        .await
        .unwrap_or_else(|e| panic!("the sandbox was not made: {e:?}"));
    let name = sandbox_name(&t.paths.home, agent.id);
    let size = SandboxSize {
        cpus: 4,
        memory_mib: 8192,
    };
    let asked: Vec<Vec<String>> = t.sbx.calls().into_iter().map(|call| call.args).collect();
    // The folder is mounted: no clone, no identity, no branch; stopped after.
    assert_eq!(
        asked,
        [create_args(&name, &folder, false, size), stop_args(&name)]
    );
    assert!(t.sbx.running().is_empty());
    let file = state::read(&t.paths, agent.id)
        .await
        .unwrap_or_else(|| panic!("no file for the agent"));
    assert_eq!(
        (file.repository, file.branch, file.last_fetch),
        (None, None, None)
    );
    // No repository's lock is held for it: another's is taken meanwhile.
    let guard = t.locks.lock(&t.repo).await;
    let other = t.folder_agent(&folder);
    make_sandbox(t.sbx.file(), &t.config, &t.locks, &other)
        .await
        .unwrap_or_else(|e| panic!("a folder agent waited for a repository's lock: {e:?}"));
    drop(guard);
}

#[tokio::test]
async fn a_failed_switch_or_a_failed_identity_alone_removes_the_sandbox() {
    // Each of the steps in the clone fails alone: the switch (`switch`) and
    // the identity's two writes (`config`), whichever comes first.
    for word in ["switch", "config"] {
        let t = T::with_repo();
        t.sbx.set(&format!("exec-git-exit-{word}"), "1");
        let agent = t.worktree_agent();
        let refused = make_sandbox(t.sbx.file(), &t.config, &t.locks, &agent)
            .await
            .err()
            .unwrap_or_else(|| panic!("a failed {word} was accepted"));
        assert_eq!(refused.code, SandboxCode::SetupFailed, "{word}");
        assert_eq!(
            refused.sentence,
            "Docker Sandboxes could not set up this agent: its branch could not be made in its sandbox.",
            "{word}"
        );
        let name = sandbox_name(&t.paths.home, agent.id);
        assert_eq!(
            t.sbx.calls().pop().map(|call| call.args),
            Some(rm_args(&name)),
            "{word}"
        );
        assert!(
            t.sbx.calls_named("stop").is_empty(),
            "{word}: a stop was made: rm ends the sandbox itself"
        );
        // The step that failed ended the making: a failed switch is the third
        // step in the clone, a failed identity the first.
        let execs = t.sbx.calls_named("exec").len();
        assert_eq!(execs, if word == "switch" { 3 } else { 1 }, "{word}");
        assert!(state::read(&t.paths, agent.id).await.is_none(), "{word}");
        assert!(
            !t.sbx.clone_of(&name).exists(),
            "{word}: the sandbox's clone stays"
        );
    }
}

#[tokio::test]
async fn the_repository_lock_is_held_around_create() {
    let t = T::with_repo();
    let agent = t.worktree_agent();
    let guard = t.locks.lock(&t.repo).await;
    let making = make_sandbox(t.sbx.file(), &t.config, &t.locks, &agent);
    tokio::pin!(making);
    let early = tokio::time::timeout(Duration::from_millis(300), &mut making).await;
    assert!(early.is_err(), "the making went on without the lock");
    assert!(
        t.sbx.calls().is_empty(),
        "a call was made while another writer held the lock"
    );
    drop(guard);
    making
        .await
        .unwrap_or_else(|e| panic!("the sandbox was not made: {e:?}"));
    assert_eq!(t.sbx.calls_named("create").len(), 1);
    // The lock is let go at the end: it is free at once.
    assert!(t.locks.try_lock(&t.repo).await.is_some());
}

#[tokio::test]
async fn a_repository_that_borrows_objects_is_refused_before_sbx_runs() {
    let t = T::with_repo();
    let info = t.repo.join(".git/objects/info");
    std::fs::create_dir_all(&info).unwrap_or_else(|e| panic!("{e}"));
    std::fs::write(info.join("alternates"), "/path/to/other/objects\n")
        .unwrap_or_else(|e| panic!("{e}"));
    let agent = t.worktree_agent();
    let refused = make_sandbox(t.sbx.file(), &t.config, &t.locks, &agent)
        .await
        .err()
        .unwrap_or_else(|| panic!("a repository that borrows objects was accepted"));
    assert_eq!(refused.code, SandboxCode::SetupFailed);
    assert_eq!(
        refused.sentence,
        "Docker Sandboxes could not set up this agent: this repository borrows another repository's objects."
    );
    assert!(t.sbx.calls().is_empty());
    assert!(state::read(&t.paths, agent.id).await.is_none());
}

#[tokio::test]
async fn a_removal_gives_up_on_a_repository_that_stays_busy_and_keeps_the_file() {
    let t = T::with_repo();
    let agent = t.worktree_agent();
    make_sandbox(t.sbx.file(), &t.config, &t.locks, &agent)
        .await
        .unwrap_or_else(|e| panic!("the sandbox was not made: {e:?}"));
    let calls_before = t.sbx.calls().len();
    let guard = t.locks.lock(&t.repo).await;
    let refused = remove_sandbox(t.sbx.file(), &t.config, &t.locks, agent.id)
        .await
        .err()
        .unwrap_or_else(|| panic!("a removal went on without the lock"));
    assert_eq!(refused.code, SandboxCode::SetupFailed);
    assert_eq!(
        refused.sentence,
        "Docker Sandboxes could not remove its sandbox: its repository is busy with another sandbox."
    );
    assert_eq!(t.sbx.calls().len(), calls_before, "sbx was called");
    assert!(state::read(&t.paths, agent.id).await.is_some());
    drop(guard);
    remove_sandbox(t.sbx.file(), &t.config, &t.locks, agent.id)
        .await
        .unwrap_or_else(|e| panic!("the sandbox was not removed: {e:?}"));
    assert!(state::read(&t.paths, agent.id).await.is_none());
}

#[tokio::test]
async fn removing_a_sandbox_that_has_no_file_runs_nothing() {
    let t = T::with_repo();
    remove_sandbox(t.sbx.file(), &t.config, &t.locks, AgentId::new())
        .await
        .unwrap_or_else(|e| panic!("a removal with no file failed: {e:?}"));
    assert!(t.sbx.calls().is_empty());
}

#[tokio::test]
async fn a_folder_agent_s_removal_runs_rm_and_forgets_its_file_and_folder() {
    let t = T::with_repo();
    let folder = t._dir.path().join("notes");
    std::fs::create_dir_all(&folder).unwrap_or_else(|e| panic!("no folder: {e}"));
    let agent = t.folder_agent(&folder);
    make_sandbox(t.sbx.file(), &t.config, &t.locks, &agent)
        .await
        .unwrap_or_else(|e| panic!("the sandbox was not made: {e:?}"));
    remove_sandbox(t.sbx.file(), &t.config, &t.locks, agent.id)
        .await
        .unwrap_or_else(|e| panic!("the sandbox was not removed: {e:?}"));
    let name = sandbox_name(&t.paths.home, agent.id);
    assert_eq!(
        t.sbx.calls().pop().map(|call| call.args),
        Some(rm_args(&name))
    );
    assert!(state::read(&t.paths, agent.id).await.is_none());
    assert!(folder.exists(), "the person's folder was touched");
}

#[tokio::test]
async fn a_removal_of_a_file_that_cannot_be_read_runs_nothing_and_keeps_it() {
    let t = T::with_repo();
    let id = AgentId::new();
    std::fs::create_dir_all(t.paths.sandboxes_dir()).unwrap_or_else(|e| panic!("{e}"));
    let file = state::file_of(&t.paths, id);
    std::fs::write(&file, "not json").unwrap_or_else(|e| panic!("{e}"));
    let refused = remove_sandbox(t.sbx.file(), &t.config, &t.locks, id)
        .await
        .err()
        .unwrap_or_else(|| panic!("an unreadable file was taken for no sandbox"));
    assert_eq!(refused.code, SandboxCode::SetupFailed);
    assert_eq!(
        refused.sentence,
        "Docker Sandboxes could not remove its sandbox: its file could not be read."
    );
    assert!(t.sbx.calls().is_empty());
    assert!(file.exists(), "the unreadable file was removed");
}

#[tokio::test]
async fn a_removal_refuses_a_file_that_names_another_daemon_s_sandbox() {
    let t = T::with_repo();
    let agent = t.worktree_agent();
    make_sandbox(t.sbx.file(), &t.config, &t.locks, &agent)
        .await
        .unwrap_or_else(|e| panic!("the sandbox was not made: {e:?}"));
    let mut file = state::read(&t.paths, agent.id)
        .await
        .unwrap_or_else(|| panic!("no file"));
    file.name = sandbox_name(Path::new("/path/to/another/home"), agent.id);
    state::write(&t.paths, agent.id, &file)
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    let calls_before = t.sbx.calls().len();
    let refused = remove_sandbox(t.sbx.file(), &t.config, &t.locks, agent.id)
        .await
        .err()
        .unwrap_or_else(|| panic!("another sandbox was removed"));
    assert_eq!(
        refused.sentence,
        "Docker Sandboxes could not remove its sandbox: its file names another sandbox."
    );
    assert_eq!(t.sbx.calls().len(), calls_before, "sbx was called");
    assert!(state::read(&t.paths, agent.id).await.is_some());
}

#[tokio::test]
async fn a_making_whose_cleanup_rm_failed_keeps_its_file_for_the_sweep() {
    let t = T::with_repo();
    t.sbx.set("exec-git-exit-switch", "1");
    t.sbx.set("rm-exit", "1");
    let agent = t.worktree_agent();
    let refused = make_sandbox(t.sbx.file(), &t.config, &t.locks, &agent)
        .await
        .err()
        .unwrap_or_else(|| panic!("a failed switch was accepted"));
    assert_eq!(refused.code, SandboxCode::SetupFailed);
    assert!(
        state::read(&t.paths, agent.id).await.is_some(),
        "the file of a sandbox that could not be removed was forgotten"
    );
}

#[tokio::test]
async fn a_branch_this_computer_does_not_have_is_refused_before_sbx_runs() {
    let t = T::with_repo();
    let id = AgentId::new();
    let folder = t.paths.sandbox_agent_dir(id);
    std::fs::create_dir_all(&folder).unwrap_or_else(|e| panic!("{e}"));
    let agent = t.agent(
        id,
        Isolation::Worktree,
        folder,
        t.repo.clone(),
        Some("agent/not-made".to_owned()),
    );
    let refused = make_sandbox(t.sbx.file(), &t.config, &t.locks, &agent)
        .await
        .err()
        .unwrap_or_else(|| panic!("a missing branch was accepted"));
    assert_eq!(refused.code, SandboxCode::SetupFailed);
    assert_eq!(
        refused.sentence,
        "Docker Sandboxes could not set up this agent: its branch is not on this computer."
    );
    assert!(t.sbx.calls().is_empty());
    assert!(state::read(&t.paths, id).await.is_none());
}

/// Waits until `path` is there; reaching `PATIENCE` is a failure.
async fn until_file(path: &Path) {
    let start = Instant::now();
    while !path.exists() {
        assert!(
            start.elapsed() < PATIENCE,
            "{} was never written",
            path.display()
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

#[tokio::test]
async fn a_removal_whose_file_cannot_be_looked_at_runs_nothing_and_keeps_the_agent() {
    let t = T::with_repo();
    // `<home>/sandboxes` is a plain file: nothing under it can be looked at, and
    // that is not the same as a file that is not there.
    std::fs::write(t.paths.sandboxes_dir(), "x").unwrap_or_else(|e| panic!("{e}"));
    let refused = remove_sandbox(t.sbx.file(), &t.config, &t.locks, AgentId::new())
        .await
        .err()
        .unwrap_or_else(|| panic!("a file that could not be looked at was taken for no sandbox"));
    assert_eq!(
        refused.sentence,
        "Docker Sandboxes could not remove its sandbox: its file could not be read."
    );
    assert!(t.sbx.calls().is_empty());
}

#[tokio::test]
async fn a_failed_rm_of_a_name_sbx_does_not_list_is_a_removal() {
    let logs = common::logs::logs();
    let t = T::with_repo();
    let agent = t.worktree_agent();
    make_sandbox(t.sbx.file(), &t.config, &t.locks, &agent)
        .await
        .unwrap_or_else(|e| panic!("the sandbox was not made: {e:?}"));
    let name = sandbox_name(&t.paths.home, agent.id);
    t.git(&[
        "update-ref",
        &format!("refs/sandboxes/{name}/{BRANCH}"),
        "main",
    ]);
    // The sandbox was removed by hand, with `sbx rm`: sbx has no such name.
    std::fs::remove_dir_all(t.sbx.dir().join("sandboxes").join(&name))
        .unwrap_or_else(|e| panic!("{e}"));
    let calls_before = t.sbx.calls().len();
    remove_sandbox(t.sbx.file(), &t.config, &t.locks, agent.id)
        .await
        .unwrap_or_else(|e| panic!("a name sbx does not list kept its file: {e:?}"));
    let asked: Vec<Vec<String>> = t
        .sbx
        .calls()
        .into_iter()
        .skip(calls_before)
        .map(|call| call.args)
        .collect();
    assert_eq!(asked, [rm_args(&name), ls_args()]);
    assert!(state::read(&t.paths, agent.id).await.is_none());
    assert!(
        t.git(&["for-each-ref", "refs/sandboxes/"]).is_empty(),
        "the gone sandbox's refs stay"
    );
    let said = logs.lines_with(&["agent_id", &agent.id.to_string(), "sbx does not list"]);
    assert_eq!(said.len(), 1, "{said:?}");
    assert!(!said[0].contains(&name), "the log names the sandbox");
    assert!(!t.sbx.forbidden_ran());
}

#[tokio::test]
async fn a_failed_rm_of_a_name_sbx_lists_keeps_the_file() {
    let t = T::with_repo();
    let agent = t.worktree_agent();
    make_sandbox(t.sbx.file(), &t.config, &t.locks, &agent)
        .await
        .unwrap_or_else(|e| panic!("the sandbox was not made: {e:?}"));
    let name = sandbox_name(&t.paths.home, agent.id);
    t.git(&[
        "update-ref",
        &format!("refs/sandboxes/{name}/{BRANCH}"),
        "main",
    ]);
    t.sbx.set("rm-exit", "1");
    let refused = remove_sandbox(t.sbx.file(), &t.config, &t.locks, agent.id)
        .await
        .err()
        .unwrap_or_else(|| panic!("a sandbox sbx lists was taken as removed"));
    assert_eq!(
        refused.sentence,
        "Docker Sandboxes could not remove its sandbox."
    );
    let asked: Vec<Vec<String>> = t.sbx.calls().into_iter().map(|call| call.args).collect();
    assert_eq!(asked[asked.len() - 2..], [rm_args(&name), ls_args()]);
    assert!(state::read(&t.paths, agent.id).await.is_some());
    assert!(t.sbx.dir().join("sandboxes").join(&name).exists());
    assert!(
        t.git(&["for-each-ref", "refs/sandboxes/"])
            .contains(&format!("refs/sandboxes/{name}/{BRANCH}")),
        "the refs of a sandbox that still exists were deleted"
    );
}

#[tokio::test]
async fn a_list_that_cannot_be_read_leaves_the_file_and_is_logged() {
    let logs = common::logs::logs();
    let t = T::with_repo();
    let agent = t.worktree_agent();
    make_sandbox(t.sbx.file(), &t.config, &t.locks, &agent)
        .await
        .unwrap_or_else(|e| panic!("the sandbox was not made: {e:?}"));
    let name = sandbox_name(&t.paths.home, agent.id);
    std::fs::remove_dir_all(t.sbx.dir().join("sandboxes").join(&name))
        .unwrap_or_else(|e| panic!("{e}"));
    t.sbx.set("ls-exit", "1");
    let refused = remove_sandbox(t.sbx.file(), &t.config, &t.locks, agent.id)
        .await
        .err()
        .unwrap_or_else(|| panic!("a list that failed was taken for an empty one"));
    assert_eq!(
        refused.sentence,
        "Docker Sandboxes could not remove its sandbox."
    );
    assert!(
        state::read(&t.paths, agent.id).await.is_some(),
        "the file was forgotten"
    );
    let said = logs.lines_with(&["agent_id", &agent.id.to_string(), "could not be read"]);
    assert_eq!(said.len(), 1, "{said:?}");
    assert!(!said[0].contains(&name), "the log names the sandbox");
}

#[tokio::test]
async fn a_sandbox_that_cannot_be_stopped_is_removed_and_the_refusal_says_so() {
    let t = T::with_repo();
    t.sbx.set("stop-exit", "1");
    let agent = t.worktree_agent();
    let refused = make_sandbox(t.sbx.file(), &t.config, &t.locks, &agent)
        .await
        .err()
        .unwrap_or_else(|| panic!("a sandbox that would not stop was accepted"));
    assert_eq!(refused.code, SandboxCode::SetupFailed);
    assert_eq!(
        refused.sentence,
        "Docker Sandboxes could not set up this agent: its sandbox could not be stopped."
    );
    let name = sandbox_name(&t.paths.home, agent.id);
    assert_eq!(
        t.sbx.calls().pop().map(|call| call.args),
        Some(rm_args(&name))
    );
    assert!(state::read(&t.paths, agent.id).await.is_none());
}

#[tokio::test]
async fn a_file_that_cannot_be_written_refuses_the_making_before_sbx_runs() {
    let t = T::with_repo();
    let notes = t._dir.path().join("notes");
    std::fs::create_dir_all(&notes).unwrap_or_else(|e| panic!("{e}"));
    let worktree = t.worktree_agent();
    let folder = t.folder_agent(&notes);
    // `<home>/sandboxes` is a plain file, so no agent's file can be made.
    std::fs::remove_dir_all(t.paths.sandboxes_dir()).unwrap_or_else(|e| panic!("{e}"));
    std::fs::write(t.paths.sandboxes_dir(), "x").unwrap_or_else(|e| panic!("{e}"));
    for agent in [worktree, folder] {
        let refused = make_sandbox(t.sbx.file(), &t.config, &t.locks, &agent)
            .await
            .err()
            .unwrap_or_else(|| panic!("a file that could not be written was accepted"));
        assert_eq!(refused.code, SandboxCode::SetupFailed);
        assert_eq!(
            refused.sentence,
            "Docker Sandboxes could not set up this agent: its file could not be written."
        );
    }
    assert!(t.sbx.calls().is_empty(), "sbx ran with no file to name it");
}

#[tokio::test]
async fn a_create_that_never_answers_is_cut_at_its_bound_and_undone() {
    let t = T::with_repo();
    t.sbx.set("hang", "create");
    let agent = t.worktree_agent();
    let hung = t.sbx.dir().join("hang.pid");
    // The clock stands still once sbx has hung, so the bound is shown by what
    // the clock was moved by, not by waiting 300 seconds.
    let (made, rm_before_bound) = tokio::join!(
        make_sandbox(t.sbx.file(), &t.config, &t.locks, &agent),
        async {
            until_file(&hung).await;
            tokio::time::pause();
            // Past an ordinary call's bound the create is still waited for.
            tokio::time::advance(SBX_CALL_FOR + Duration::from_secs(1)).await;
            for _ in 0..10 {
                tokio::task::yield_now().await;
                std::thread::sleep(Duration::from_millis(20));
            }
            let early = !t.sbx.calls_named("rm").is_empty();
            tokio::time::advance(SBX_CREATE_FOR).await;
            tokio::time::resume();
            early
        }
    );
    assert!(
        !rm_before_bound,
        "the create was cut at an ordinary call's bound"
    );
    let refused = made
        .err()
        .unwrap_or_else(|| panic!("a create that never answered was accepted"));
    assert_eq!(refused.code, SandboxCode::SetupFailed);
    assert_eq!(
        refused.sentence,
        "Docker Sandboxes could not set up this agent: its sandbox did not answer in time."
    );
    t.wait_until_gone(&t.sbx.pid_of("hang.child.pid"));
    // What a create that was cut may have made is asked to be removed.
    // Nothing was made, so sbx answers 1 to `rm`, and its list is asked.
    let name = sandbox_name(&t.paths.home, agent.id);
    let asked: Vec<Vec<String>> = t.sbx.calls().into_iter().map(|call| call.args).collect();
    assert_eq!(asked[asked.len() - 2..], [rm_args(&name), ls_args()]);
}

/// A world with a made worktree sandbox: its agent and its file.
async fn a_made_sandbox() -> (T, SandboxedAgent, AgentFile) {
    let t = T::with_repo();
    let agent = t.worktree_agent();
    make_sandbox(t.sbx.file(), &t.config, &t.locks, &agent)
        .await
        .unwrap_or_else(|e| panic!("the sandbox was not made: {e:?}"));
    let state = state::read(&t.paths, agent.id)
        .await
        .unwrap_or_else(|| panic!("no file for the agent"));
    (t, agent, state)
}

fn a_github_route() -> InjectRoute {
    InjectRoute {
        variable: "GH_TOKEN".into(),
        hosts: vec!["api.github.com".into()],
        header: RouteHeader::Bearer,
    }
}

#[tokio::test]
async fn a_turn_s_start_gives_the_key_and_secrets_on_stdin_and_no_value_on_a_command_line() {
    let (t, agent, state) = a_made_sandbox().await;
    start_sandbox(t.sbx.file(), &t.config, &t.locks, &state)
        .await
        .unwrap_or_else(|e| panic!("the sandbox did not start: {e:?}"));
    give_key(t.sbx.file(), &t.config, &state.name, "5ecret-key-0042")
        .await
        .unwrap_or_else(|e| panic!("the key was refused: {e:?}"));
    let placeholder = set_custom(
        t.sbx.file(),
        &t.config,
        &state.name,
        agent.id,
        &a_github_route(),
        "5ecret-gh-0042",
    )
    .await
    .unwrap_or_else(|| panic!("no placeholder"));
    assert!(placeholder.starts_with(&format!("sa-{}-", &agent.id.0.simple().to_string()[..12])));
    assert_eq!(t.sbx.running(), std::slice::from_ref(&state.name));
    let secrets = t.sbx.secrets_of(&state.name);
    assert!(secrets.contains(&"anthropic".to_owned()), "{secrets:?}");
    assert!(
        secrets.contains(&format!("custom/{placeholder}")),
        "{secrets:?}"
    );
    for call in t.sbx.calls() {
        let line = call.args.join(" ");
        assert!(
            !line.contains("5ecret"),
            "a value on a command line: {:?}",
            call.args.get(1)
        );
    }
    // Both secrets came down a pipe.
    assert!(t.sbx.calls_named("secret").iter().all(|call| call.stdin));
    assert_eq!(t.sbx.calls_named("secret").len(), 2);
    let log =
        std::fs::read_to_string(t.sbx.dir().join("calls.log")).unwrap_or_else(|e| panic!("{e}"));
    assert!(!log.contains("5ecret"));
    assert!(!t.sbx.forbidden_ran());
}

#[tokio::test]
async fn the_key_comes_down_stdin_with_one_newline_and_a_custom_value_with_none() {
    let (t, agent, state) = a_made_sandbox().await;
    let key = "5ecret-key-0042";
    give_key(t.sbx.file(), &t.config, &state.name, key)
        .await
        .unwrap_or_else(|e| panic!("the key was refused: {e:?}"));
    // A value that ends in a newline of its own keeps it, and adds none.
    let value = "5ecret-gh-0042\n";
    set_custom(
        t.sbx.file(),
        &t.config,
        &state.name,
        agent.id,
        &a_github_route(),
        value,
    )
    .await
    .unwrap_or_else(|| panic!("no placeholder"));
    let plain = "5ecret-gh-0043";
    set_custom(
        t.sbx.file(),
        &t.config,
        &state.name,
        agent.id,
        &a_github_route(),
        plain,
    )
    .await
    .unwrap_or_else(|| panic!("no placeholder"));
    assert_eq!(
        t.sbx.stdin_shapes(),
        [
            (key.len() + 1, true),
            (value.len(), true),
            (plain.len(), false)
        ]
    );
}

#[tokio::test]
async fn a_refused_start_and_a_refused_key_say_sbx_s_line() {
    let (t, _agent, state) = a_made_sandbox().await;
    t.sbx.set("run-exit", "1");
    t.sbx.set(
        "run-err",
        "error: the sandbox's virtual machine did not start\n",
    );
    let refused = start_sandbox(t.sbx.file(), &t.config, &t.locks, &state)
        .await
        .err()
        .unwrap_or_else(|| panic!("a refused start was accepted"));
    assert_eq!(refused.code, SandboxCode::SetupFailed);
    assert_eq!(
        refused.sentence,
        "Docker Sandboxes could not start this agent's sandbox: the sandbox's virtual machine did not start."
    );
    t.sbx.set("secret-set-exit", "1");
    t.sbx
        .set("secret-set-err", "error: not signed in to Docker\n");
    let refused = give_key(t.sbx.file(), &t.config, &state.name, "5ecret-key-0042")
        .await
        .err()
        .unwrap_or_else(|| panic!("a refused key was accepted"));
    assert_eq!(
        refused.sentence,
        "Docker Sandboxes could not give this agent's sandbox its key: not signed in to Docker."
    );
    let calls = t.sbx.calls().len();
    let empty = give_key(t.sbx.file(), &t.config, &state.name, "")
        .await
        .err()
        .unwrap_or_else(|| panic!("an empty key was accepted"));
    assert_eq!(
        empty.sentence,
        "Docker Sandboxes could not give this agent's sandbox its key: no key was given."
    );
    assert_eq!(t.sbx.calls().len(), calls, "an empty key reached sbx");
}

#[tokio::test]
async fn a_start_past_its_bound_and_a_busy_repository_are_said_and_the_busy_one_runs_nothing() {
    let (t, _agent, state) = a_made_sandbox().await;
    let calls = t.sbx.calls().len();
    let guard = t.locks.lock(&t.repo).await;
    let refused = start_sandbox(t.sbx.file(), &t.config, &t.locks, &state)
        .await
        .err()
        .unwrap_or_else(|| panic!("a start went on without the lock"));
    assert_eq!(
        refused.sentence,
        "Docker Sandboxes could not start this agent's sandbox: its repository is busy with another sandbox."
    );
    assert_eq!(t.sbx.calls().len(), calls, "sbx was called");
    drop(guard);
    // A call that never answers is cut at the call's bound.
    t.sbx.set("hang", "run");
    let hung = t.sbx.dir().join("hang.pid");
    let (started, ()) = tokio::join!(
        start_sandbox(t.sbx.file(), &t.config, &t.locks, &state),
        async {
            until_file(&hung).await;
            tokio::time::pause();
            tokio::time::advance(SBX_CALL_FOR + Duration::from_secs(1)).await;
            tokio::time::resume();
        }
    );
    let refused = started
        .err()
        .unwrap_or_else(|| panic!("a start that never answered was accepted"));
    assert_eq!(
        refused.sentence,
        "Docker Sandboxes could not start this agent's sandbox: its sandbox did not answer in time."
    );
    t.wait_until_gone(&t.sbx.pid_of("hang.child.pid"));
}

#[tokio::test]
async fn a_folder_agent_s_start_takes_no_repository_lock() {
    let t = T::with_repo();
    let notes = t._dir.path().join("notes");
    std::fs::create_dir_all(&notes).unwrap_or_else(|e| panic!("{e}"));
    let agent = t.folder_agent(&notes);
    make_sandbox(t.sbx.file(), &t.config, &t.locks, &agent)
        .await
        .unwrap_or_else(|e| panic!("the sandbox was not made: {e:?}"));
    let state = state::read(&t.paths, agent.id)
        .await
        .unwrap_or_else(|| panic!("no file"));
    // Every lock a folder agent's start could take is held: the repository
    // beside it, its own folder (which the daemon's home shares a key with:
    // both lie in the one repository this test's folder is under, so holding
    // both would wait for itself) and its empty folder under the home.
    let agent_dir = t.paths.sandbox_agent_dir(agent.id);
    assert_ne!(
        t.locks.key_of(&notes).await,
        t.locks.key_of(&agent_dir).await,
        "the agent's folder shares the key of the folder: hold one of them only"
    );
    assert_eq!(
        t.locks.key_of(&notes).await,
        t.locks.key_of(&t.home()).await,
        "the home is not keyed with the folder: the test holds less than it says"
    );
    let guards = [
        t.locks.lock(&t.repo).await,
        t.locks.lock(&notes).await,
        t.locks.lock(&agent_dir).await,
    ];
    start_sandbox(t.sbx.file(), &t.config, &t.locks, &state)
        .await
        .unwrap_or_else(|e| panic!("a folder agent waited for a lock: {e:?}"));
    drop(guards);
    assert_eq!(t.sbx.running(), [state.name]);
}

#[tokio::test]
async fn the_stand_in_refuses_an_empty_value_and_a_path_as_a_value_reaching_exec() {
    let (t, agent, state) = a_made_sandbox().await;
    start_sandbox(t.sbx.file(), &t.config, &t.locks, &state)
        .await
        .unwrap_or_else(|e| panic!("the start was refused: {e:?}"));
    give_key(t.sbx.file(), &t.config, &state.name, "5ecret-key-0042")
        .await
        .unwrap_or_else(|e| panic!("the key was refused: {e:?}"));
    set_custom(
        t.sbx.file(),
        &t.config,
        &state.name,
        agent.id,
        &a_github_route(),
        "5ecret-token-0043",
    )
    .await
    .unwrap_or_else(|| panic!("the custom secret was refused"));
    // Only the existence of the program's file matters: a value is refused
    // before it runs.
    t.sbx.with_claude(Path::new("/path/to/claude"));
    let exec_with = |value: &str| {
        exec_args(
            &state.name,
            &agent.repository,
            &[("GH_TOKEN".to_owned(), value.to_owned())],
            &[],
            Vec::new(),
        )
    };
    for value in ["", "../anthropic", "sa-0123456789ab-nothere"] {
        let ran = call_sbx(
            t.sbx.file(),
            SbxCall {
                args: exec_with(value),
                cwd: t.home(),
                env: t.config.env.call_env(&[]),
                stdin: None,
                stdout: SbxOut::Drop,
                timeout: SBX_CALL_FOR,
            },
        )
        .await
        .unwrap_or_else(|e| panic!("the call did not end: {e:?}"));
        assert_eq!(ran.code, Some(3), "{value:?} was taken for a placeholder");
    }
}

#[tokio::test]
async fn a_refused_custom_secret_gives_the_turn_nothing_for_it() {
    let (t, agent, state) = a_made_sandbox().await;
    t.sbx.set("set-custom-exit", "1");
    assert_eq!(
        set_custom(
            t.sbx.file(),
            &t.config,
            &state.name,
            agent.id,
            &a_github_route(),
            "5ecret-gh-0042"
        )
        .await,
        None
    );
}

#[tokio::test]
async fn a_repository_with_no_identity_gives_its_sandbox_the_default_one() {
    let t = T::with_repo();
    t.git(&["config", "--unset", "user.name"]);
    t.git(&["config", "--unset", "user.email"]);
    let agent = t.worktree_agent();
    make_sandbox(t.sbx.file(), &t.config, &t.locks, &agent)
        .await
        .unwrap_or_else(|e| panic!("the sandbox was not made: {e:?}"));
    let clone = t.sbx.clone_of(&sandbox_name(&t.paths.home, agent.id));
    assert_eq!(
        t.git_in(&clone, &["config", "--local", "user.name"]),
        DEFAULT_NAME
    );
    assert_eq!(
        t.git_in(&clone, &["config", "--local", "user.email"]),
        DEFAULT_EMAIL
    );
}

#[tokio::test]
async fn the_record_is_read_with_its_exact_list_and_a_refusal_is_unreadable() {
    let t = T::new();
    let name = "sa-0a1b2c-0123456789ab";
    t.sbx.set(
        "policy-log",
        r#"{"allowed":[{"count":3,"first_seen":"t","last_seen":"t","host":"api.anthropic.com","proxy_type":"forward","sandbox_id":"s"}],
            "blocked":[{"count":1,"host":"telemetry.example.com","proxy_type":"forward","rule":"default","reason":"not allowed","sandbox_id":"s"}]}"#,
    );
    let (totals, unreadable) = read_totals(t.sbx.file(), &t.config, name)
        .await
        .unwrap_or_else(|| panic!("the record was not read"));
    assert_eq!(unreadable, 0);
    assert_eq!(totals.len(), 2);
    assert!(!totals[0].blocked && totals[1].blocked);
    assert_eq!(totals[0].host, "api.anthropic.com");
    assert_eq!(totals[1].count, 1);
    let calls = t.sbx.calls();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].args, policy_log_args(name));
    assert_eq!(
        calls[0].args,
        [
            "--no-input",
            "policy",
            "log",
            name,
            "--json",
            "--limit",
            "0"
        ]
    );
    // A refusal that still printed a list is unreadable, not read.
    t.sbx.set("policy-log-exit", "1");
    assert_eq!(read_totals(t.sbx.file(), &t.config, name).await, None);
    assert!(!t.sbx.forbidden_ran());
}

// The way back.

/// A world with a made worktree sandbox of `alpha`, stopped, and its agent.
struct Made {
    t: T,
    agent: SandboxedAgent,
}

impl std::ops::Deref for Made {
    type Target = T;
    fn deref(&self) -> &T {
        &self.t
    }
}

impl std::ops::DerefMut for Made {
    fn deref_mut(&mut self) -> &mut T {
        &mut self.t
    }
}

const IDENTITY: [&str; 4] = [
    "-c",
    "user.name=Test User",
    "-c",
    "user.email=test@example.invalid",
];

impl T {
    /// `alpha`'s worktree sandbox, made and stopped.
    async fn with_made_sandbox() -> Made {
        let t = T::with_repo();
        let agent = t.worktree_agent();
        make_sandbox(t.sbx.file(), &t.config, &t.locks, &agent)
            .await
            .unwrap_or_else(|e| panic!("the sandbox was not made: {e:?}"));
        Made { t, agent }
    }
}

impl Made {
    fn dir(&self) -> PathBuf {
        self.t._dir.path().to_path_buf()
    }

    async fn state(&self) -> AgentFile {
        state::read(&self.paths, self.agent.id)
            .await
            .unwrap_or_else(|| panic!("no file for the agent"))
    }

    /// Runs real git inside the sandbox through the stand-in's `exec` (which
    /// starts the sandbox when it is stopped).
    fn git_inside(&self, git: &[&str]) -> String {
        let name = sandbox_name(&self.paths.home, self.agent.id);
        let out = std::process::Command::new(self.sbx.file())
            .args(["--no-input", "exec", "-w"])
            .arg(&self.repo)
            .args([name.as_str(), "--", "git"])
            .args(git)
            .output()
            .unwrap_or_else(|e| panic!("the stand-in did not start: {e}"));
        assert!(
            out.status.success(),
            "git {git:?} inside failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).trim().to_owned()
    }

    /// An empty commit inside; gives its id.
    fn commit_inside(&self, message: &str) -> String {
        let mut git = IDENTITY.to_vec();
        git.extend(["commit", "--allow-empty", "-m", message]);
        self.git_inside(&git);
        self.git_inside(&["rev-parse", "HEAD"])
    }

    /// The head inside, amended; gives its id.
    fn amend_inside(&self, message: &str) -> String {
        let mut git = IDENTITY.to_vec();
        git.extend(["commit", "--amend", "--allow-empty", "-m", message]);
        self.git_inside(&git);
        self.git_inside(&["rev-parse", "HEAD"])
    }

    /// The sandbox's copy of the repository.
    fn clone_dir(&self) -> PathBuf {
        self.sbx
            .clone_of(&sandbox_name(&self.paths.home, self.agent.id))
    }

    /// This computer's branch, moved on by a commit made here; gives it.
    fn move_branch_here(&self) -> String {
        let now = self.git(&["rev-parse", BRANCH]);
        let here = self.git(&[
            "commit-tree",
            "-p",
            &now,
            "-m",
            "made here",
            &format!("{now}^{{tree}}"),
        ]);
        self.git(&["update-ref", &format!("refs/heads/{BRANCH}"), &here]);
        here
    }

    /// The close's question for the agent.
    async fn ask(&self) -> Undelivered {
        undelivered(
            self.sbx.file(),
            &self.config,
            &self.locks,
            &self.paths,
            self.agent.id,
        )
        .await
    }

    /// A linked worktree here with `branch` checked out.
    fn linked_worktree_on(&self, branch: &str) -> PathBuf {
        let folder = self.dir().join("repos/linked");
        self.git(&["worktree", "add", &folder.to_string_lossy(), branch]);
        folder
    }

    fn ended(&self) -> SandboxTurnEnd {
        SandboxTurnEnd {
            done: true,
            ended_by_itself: true,
            stopping: false,
        }
    }

    fn stopped(&self) -> SandboxTurnEnd {
        SandboxTurnEnd {
            done: false,
            ended_by_itself: false,
            stopping: false,
        }
    }

    fn stopping(&self) -> SandboxTurnEnd {
        SandboxTurnEnd {
            done: false,
            ended_by_itself: false,
            stopping: true,
        }
    }

    /// The sandbox's key and one custom secret, set as a turn sets them; the
    /// file says they may be held. Gives the placeholders.
    async fn set_turn_secrets(&self) -> Vec<(String, String)> {
        let mut file = self.state().await;
        start_sandbox(self.sbx.file(), &self.config, &self.locks, &file)
            .await
            .unwrap_or_else(|e| panic!("the start was refused: {e:?}"));
        give_key(self.sbx.file(), &self.config, &file.name, "5ecret-key-0042")
            .await
            .unwrap_or_else(|e| panic!("the key was refused: {e:?}"));
        let placeholder = set_custom(
            self.sbx.file(),
            &self.config,
            &file.name,
            self.agent.id,
            &a_github_route(),
            "5ecret-token-0043",
        )
        .await
        .unwrap_or_else(|| panic!("the custom secret was refused"));
        let placeholders = vec![("GH_TOKEN".to_owned(), placeholder)];
        file.placeholders.clone_from(&placeholders);
        file.secrets_held = true;
        state::write(&self.paths, self.agent.id, &file)
            .await
            .unwrap_or_else(|e| panic!("the file was not written: {e}"));
        placeholders
    }

    /// An exec whose program ignores TERM, its client then cut: the program
    /// runs on: sbx's own client being cut does not end it. Gives the
    /// program's pid.
    async fn lingering_exec(&self) -> String {
        let program = smithagents_test_support::shell_script(
            &self.dir().join("lingering-claude"),
            "trap '' TERM\nsleep 600",
        );
        self.sbx.with_claude(&program);
        let name = sandbox_name(&self.paths.home, self.agent.id);
        let cut = call_sbx(
            self.sbx.file(),
            SbxCall {
                args: exec_args(&name, &self.agent.repository, &[], &[], Vec::new()),
                cwd: self.home(),
                env: self.config.env.call_env(&[]),
                stdin: None,
                stdout: SbxOut::Drop,
                timeout: Duration::from_secs(2),
            },
        )
        .await;
        assert!(matches!(cut, Err(SbxCallError::TimedOut)), "the exec ended");
        let pids = self.sbx.dir().join("sandboxes").join(&name).join("pids");
        std::fs::read_to_string(&pids)
            .unwrap_or_else(|e| panic!("no pid was written: {e}"))
            .lines()
            .last()
            .unwrap_or_else(|| panic!("no pid was written"))
            .to_owned()
    }

    /// A script that writes `ran` when it is run.
    fn write_canary(&self, name: &str, ran: &Path) -> PathBuf {
        smithagents_test_support::shell_script(
            &self.dir().join(name),
            &format!("touch '{}'\nexit 1", ran.display()),
        )
    }

    /// As [`Made::write_canary`], but it writes nothing when the variable
    /// `var` is set in its environment.
    fn write_canary_skipping(&self, name: &str, ran: &Path, var: &str) -> PathBuf {
        smithagents_test_support::shell_script(
            &self.dir().join(name),
            &format!(
                "[ -z \"${{{var}+set}}\" ] || exit 0\ntouch '{}'\nexit 1",
                ran.display()
            ),
        )
    }

    /// The test's own plain git here, its exit code, not checked; with
    /// `GIT_SSH_COMMAND` and `GIT_SSH` removed from that command's own
    /// environment, so a control through ssh runs the configured command (a
    /// canary) and never a real ssh.
    fn git_exit(&self, args: &[&str]) -> i32 {
        let scratch = self.dir().join("git-home");
        std::fs::create_dir_all(&scratch).unwrap_or_else(|e| panic!("{e}"));
        std::process::Command::new("git")
            .args(args)
            .current_dir(&self.repo)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("HOME", &scratch)
            .env("LC_ALL", "C")
            .env("GIT_TERMINAL_PROMPT", "0")
            .env_remove("GIT_DIR")
            .env_remove("GIT_WORK_TREE")
            .env_remove("GIT_SSH_COMMAND")
            .env_remove("GIT_SSH")
            .output()
            .unwrap_or_else(|e| panic!("git did not start: {e}"))
            .status
            .code()
            .unwrap_or(-1)
    }

    /// Whether the test's own git is at least `x.y.z`.
    fn git_is_at_least(&self, x: u32, y: u32, z: u32) -> bool {
        let said = self.git(&["--version"]);
        let numbers: Vec<u32> = said
            .split_whitespace()
            .nth(2)
            .unwrap_or_default()
            .split('.')
            .map_while(|part| part.parse().ok())
            .collect();
        let found = (
            numbers.first().copied().unwrap_or(0),
            numbers.get(1).copied().unwrap_or(0),
            numbers.get(2).copied().unwrap_or(0),
        );
        found >= (x, y, z)
    }

    /// A repository beside `alpha`, one commit on `main`.
    fn other_repository(&self, name: &str) -> PathBuf {
        let folder = self.dir().join("repos").join(name);
        std::fs::create_dir_all(&folder).unwrap_or_else(|e| panic!("{e}"));
        for args in [
            &["init", "-b", "main"][..],
            &["config", "user.name", "Test User"],
            &["config", "user.email", "test@example.invalid"],
            &["commit", "--allow-empty", "-m", "init"],
        ] {
            self.git_in(&folder, args);
        }
        folder
    }
}

/// Whether `name` is `GIT_CONFIG_KEY_<n>` or `GIT_CONFIG_VALUE_<n>`, `n` digits only.
fn is_numbered_config(name: &str) -> bool {
    ["GIT_CONFIG_KEY_", "GIT_CONFIG_VALUE_"]
        .iter()
        .any(|prefix| {
            name.strip_prefix(prefix)
                .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
        })
}

#[tokio::test]
async fn the_branch_moves_from_where_the_daemon_left_it_only() {
    let t = T::with_made_sandbox().await;
    let branch = BRANCH;
    // A fast-forward, then an amend made inside (not a fast-forward): both moved.
    let first = t.commit_inside("one");
    let steps = after_steps(
        t.sbx.file(),
        &t.config,
        &t.locks,
        &t.paths,
        t.agent.id,
        &[],
        &t.ended(),
    )
    .await;
    assert_eq!(steps.said, None);
    assert_eq!(t.git(&["rev-parse", branch]), first);
    let amended = t.amend_inside("one, amended");
    after_steps(
        t.sbx.file(),
        &t.config,
        &t.locks,
        &t.paths,
        t.agent.id,
        &[],
        &t.ended(),
    )
    .await;
    assert_eq!(t.git(&["rev-parse", branch]), amended);
    assert!(
        t.git(&["reflog", "--format=%H", branch]).contains(&first),
        "the old head stays in the reflog"
    );
    // This computer's branch moved here: left alone, and said.
    let here = t.git(&[
        "commit-tree",
        "-p",
        &amended,
        "-m",
        "made here",
        &format!("{amended}^{{tree}}"),
    ]);
    t.git(&["update-ref", &format!("refs/heads/{branch}"), &here]);
    t.commit_inside("two");
    let steps = after_steps(
        t.sbx.file(),
        &t.config,
        &t.locks,
        &t.paths,
        t.agent.id,
        &[],
        &t.ended(),
    )
    .await;
    let name = t.state().await.name;
    assert_eq!(
        steps.said.unwrap_or_default(),
        format!("This computer's {branch} has changed or is checked out, so the sandbox's commits were not put on it. They are under refs/sandboxes/{name}/{branch}.")
    );
    assert_eq!(t.git(&["rev-parse", branch]), here);
    // Checked out by a worktree here: left alone too.
    t.git(&["update-ref", &format!("refs/heads/{branch}"), &amended]);
    let linked = t.linked_worktree_on(branch);
    let steps = after_steps(
        t.sbx.file(),
        &t.config,
        &t.locks,
        &t.paths,
        t.agent.id,
        &[],
        &t.ended(),
    )
    .await;
    assert!(steps
        .said
        .unwrap_or_default()
        .contains("has changed or is checked out"));
    drop(linked);
}

#[tokio::test]
async fn a_tag_made_in_the_sandbox_never_reaches_this_computer() {
    let t = T::with_made_sandbox().await;
    t.commit_inside("one");
    t.git_inside(&["tag", "v-made-inside"]);
    t.git_inside(&["branch", "another-branch"]);
    after_steps(
        t.sbx.file(),
        &t.config,
        &t.locks,
        &t.paths,
        t.agent.id,
        &[],
        &t.ended(),
    )
    .await;
    assert_eq!(t.git(&["tag", "--list"]), "");
    assert!(!t
        .git(&["for-each-ref", "--format=%(refname)"])
        .contains("another-branch"));
}

#[tokio::test]
async fn a_move_cut_after_update_ref_is_still_where_the_daemon_left_it() {
    let t = T::with_made_sandbox().await;
    let branch = BRANCH;
    let before = t.git(&["rev-parse", branch]);
    let cut = t.commit_inside("one");
    // The commit reached this computer by an earlier fetch of the daemon's.
    let clone = t.sbx.clone_of(&t.state().await.name);
    t.git(&[
        "fetch",
        "--no-tags",
        &clone.to_string_lossy(),
        &format!("+refs/heads/{branch}:refs/control/cut"),
    ]);
    // The daemon stopped after update-ref and before it wrote the file.
    t.git(&["update-ref", &format!("refs/heads/{branch}"), &cut, &before]);
    let mut state = t.state().await;
    state.moving_to = Some(cut.clone());
    state::write(&t.paths, t.agent.id, &state)
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    let next = t.commit_inside("two");
    let steps = after_steps(
        t.sbx.file(),
        &t.config,
        &t.locks,
        &t.paths,
        t.agent.id,
        &[],
        &t.ended(),
    )
    .await;
    assert_eq!(steps.said, None);
    assert_eq!(t.git(&["rev-parse", branch]), next);
    let state = t.state().await;
    assert_eq!(
        (state.last_fetch.as_deref(), state.moving_to.as_deref()),
        (Some(next.as_str()), None)
    );
}

/// The words of the calls after the `before`th, in order.
fn words_since(t: &T, before: usize) -> Vec<String> {
    t.sbx.calls()[before..]
        .iter()
        .map(FakeSbxCall::word)
        .collect()
}

#[tokio::test]
async fn a_stopped_turn_stops_the_sandbox_before_its_fetch_and_record() {
    let t = T::with_made_sandbox().await;
    t.commit_inside("one");
    // An exec whose program ignores TERM, its client then cut.
    let inner = t.lingering_exec().await;
    assert!(is_running(&inner));
    let before = t.sbx.calls().len();
    after_steps(
        t.sbx.file(),
        &t.config,
        &t.locks,
        &t.paths,
        t.agent.id,
        &[],
        &t.stopped(),
    )
    .await;
    assert_eq!(
        words_since(&t, before),
        ["stop", "run", "upload-pack", "policy", "secret", "stop"]
    );
    let run = t
        .sbx
        .calls_named("run")
        .pop()
        .unwrap_or_else(|| panic!("no run"));
    assert!(
        !run.inner_alive,
        "the program inside still ran when the sandbox was started again"
    );
    t.wait_until_gone(&inner);
}

#[tokio::test]
async fn a_turn_cut_by_the_daemon_s_stop_stops_its_sandbox_and_removes_its_key_inside_the_grace() {
    let t = T::with_made_sandbox().await;
    let placeholders = t.set_turn_secrets().await; // the key and one GH_TOKEN placeholder, as a turn sets them
    let before = t.sbx.calls().len();
    let started = std::time::Instant::now();
    let steps = after_steps(
        t.sbx.file(),
        &t.config,
        &t.locks,
        &t.paths,
        t.agent.id,
        &placeholders,
        &t.stopping(),
    )
    .await;
    assert_eq!(
        words_since(&t, before),
        ["secret", "secret", "stop"],
        "the key goes while the sandbox still runs"
    );
    // sbx keeps the key's name in its list and no longer uses the key;
    // nothing else stays.
    assert_eq!(t.sbx.secrets_of(&t.state().await.name), ["anthropic"]);
    assert!(
        !t.sbx.key_in_use(&t.state().await.name),
        "the key is in use"
    );
    assert!(!t.state().await.secrets_held);
    assert_eq!(steps.record, ToolRecord::Unreadable);
    assert!(started.elapsed() < t.config.stopping_for + Duration::from_secs(1));
}

#[test]
fn the_production_bounds_of_the_stopping_path_are_two_seconds_and_one() {
    use smithagents_server::sandbox::docker_sandboxes::back::STOPPING_STOP_FOR;
    assert_eq!(AFTER_TURN_WHEN_STOPPING, Duration::from_secs(2));
    assert_eq!(STOPPING_STOP_FOR, Duration::from_secs(1));
}

#[tokio::test]
async fn while_the_daemon_stops_a_held_lock_skips_the_stop_and_never_the_key() {
    let t = T::with_made_sandbox().await;
    let placeholders = t.set_turn_secrets().await;
    let held = t.locks.lock(&t.repo).await;
    let before = t.sbx.calls().len();
    after_steps(
        t.sbx.file(),
        &t.config,
        &t.locks,
        &t.paths,
        t.agent.id,
        &placeholders,
        &t.stopping(),
    )
    .await;
    assert_eq!(words_since(&t, before), ["secret", "secret"]);
    drop(held);
}

#[tokio::test]
async fn while_the_daemon_stops_a_hung_removal_is_cut_inside_the_grace() {
    let mut t = T::with_made_sandbox().await;
    // The removals have two seconds, the stop three: the cut is what is
    // timed, and the stop's stand-in has time to start on a loaded machine.
    t.config.stopping_for = Duration::from_secs(5);
    t.config.stopping_stop_for = Duration::from_secs(3);
    let placeholders = t.set_turn_secrets().await;
    t.sbx.set("hang", "secret");
    let before = t.sbx.calls().len();
    let started = std::time::Instant::now();
    after_steps(
        t.sbx.file(),
        &t.config,
        &t.locks,
        &t.paths,
        t.agent.id,
        &placeholders,
        &t.stopping(),
    )
    .await;
    assert!(started.elapsed() < t.config.stopping_for + Duration::from_secs(1));
    assert_eq!(
        words_since(&t, before),
        ["secret", "stop"],
        "the cut removal leaves the stop its second"
    );
    assert!(t.state().await.secrets_held, "a cut removal is the sweep's");
    t.wait_until_gone(&t.sbx.pid_of("hang.child.pid"));
}

#[tokio::test]
async fn a_held_repository_lock_skips_the_fetch_and_says_so() {
    let t = T::with_made_sandbox().await; // `config.repo_wait` is 300 ms in tests
    t.commit_inside("one");
    let held = t.locks.lock(&t.repo).await;
    let steps = after_steps(
        t.sbx.file(),
        &t.config,
        &t.locks,
        &t.paths,
        t.agent.id,
        &[],
        &t.ended(),
    )
    .await;
    assert!(steps.said.unwrap_or_default().ends_with("could not be copied to this computer: its repository was busy. SmithAgents tries again after the next turn and when the agent is closed."));
    assert!(
        !steps.cleaned,
        "a stop skipped for the lock must leave the sandbox to clean_again"
    );
    assert!(t.sbx.calls_named("upload-pack").is_empty());
    drop(held);
}

#[tokio::test]
async fn a_rewritten_uploadpack_in_the_repository_is_never_run() {
    let t = T::with_made_sandbox().await;
    t.commit_inside("one");
    let ran = t.dir().join("canary-ran");
    let canary = t.write_canary("canary", &ran); // a guarded script that writes `ran` when run
    start_sandbox(t.sbx.file(), &t.config, &t.locks, &t.state().await)
        .await
        .unwrap_or_else(|e| panic!("{e:?}"));
    let name = t.state().await.name;
    t.git(&[
        "config",
        &format!("remote.sandbox-{name}.uploadpack"),
        canary.to_str().unwrap_or_default(),
    ]);
    let steps = after_steps(
        t.sbx.file(),
        &t.config,
        &t.locks,
        &t.paths,
        t.agent.id,
        &[],
        &t.ended(),
    )
    .await;
    assert!(!ran.exists(), "the repository's stored command was run");
    assert_eq!(steps.said, None, "the daemon's own command fetched");
    // Positive control: the last stop removed the remote, so start again,
    // rewrite again, and the test's own git, fetching by the remote's name,
    // runs it.
    start_sandbox(t.sbx.file(), &t.config, &t.locks, &t.state().await)
        .await
        .unwrap_or_else(|e| panic!("{e:?}"));
    t.git(&[
        "config",
        &format!("remote.sandbox-{name}.uploadpack"),
        canary.to_str().unwrap_or_default(),
    ]);
    t.git_exit(&["fetch", &format!("sandbox-{name}")]);
    assert!(
        ran.exists(),
        "the canary does not run, so this test proves nothing"
    );
}

#[tokio::test]
async fn the_fetch_runs_sbx_with_its_environment_only() {
    let t = T::with_made_sandbox().await; // its snapshot holds SSH_AUTH_SOCK, DOCKER_PASSWORD and GIT_SSH_COMMAND
    t.commit_inside("one");
    after_steps(
        t.sbx.file(),
        &t.config,
        &t.locks,
        &t.paths,
        t.agent.id,
        &[],
        &t.ended(),
    )
    .await;
    let pack = t
        .sbx
        .calls_named("upload-pack")
        .pop()
        .unwrap_or_else(|| panic!("the fetch ran sbx's upload-pack"));
    // The guards' variables, and what git itself sets for the program it
    // runs; DOCKER_SANDBOXES_API is set by the words sbx's remote carries
    // (`env … DOCKER_SANDBOXES_API=… sbx`), and is the one name outside sbx's own.
    //
    // macOS's `/usr/bin/git` is a shim that sets the developer tools'
    // variables for the git it runs (`CPATH`, `LIBRARY_PATH`, `SDKROOT`,
    // `MANPATH`), and git passes them on to the program it runs.
    const GIT_GIVES: [&str; 11] = [
        "GIT_EXEC_PATH", // git sets it for every program it runs
        "GIT_ALLOW_PROTOCOL",
        "GIT_NO_LAZY_FETCH",
        "GIT_CONFIG_COUNT",
        "GIT_CONFIG_PARAMETERS",
        "GIT_PROTOCOL",
        "DOCKER_SANDBOXES_API",
        "CPATH",
        "LIBRARY_PATH",
        "SDKROOT",
        "MANPATH",
    ];
    for name in names_of(&pack) {
        assert!(
            SBX_ENV_ALLOWLIST.contains(&name)
                || SBX_LINUX_ENV.contains(&name)
                || name == "SBX_NO_TELEMETRY"
                || GIT_OWN_ENV.iter().any(|(own, _)| *own == name)
                || GIT_GIVES.contains(&name)
                // macOS puts it on a process it starts through a shim.
                || name == "__CF_USER_TEXT_ENCODING"
                || is_numbered_config(name),
            "{name}"
        );
    }
    for never in ["SSH_AUTH_SOCK", "DOCKER_PASSWORD", "GIT_SSH_COMMAND"] {
        assert!(!pack.env.contains(&never.to_owned()), "{never}");
    }
}

#[tokio::test]
async fn a_hook_by_name_never_runs_whatever_its_name() {
    let t = T::with_made_sandbox().await;
    let branch = BRANCH;
    let ran = t.dir().join("hook-ran");
    // A guarded script that writes `ran` when run, unless fake-sbx's own git runs it.
    let canary = t.write_canary_skipping("hook", &ran, "FAKE_SBX_OWN_GIT");
    for name in ["a=b", "plain"] {
        t.git(&[
            "config",
            &format!("hook.{name}.event"),
            "reference-transaction",
        ]);
        t.git(&[
            "config",
            &format!("hook.{name}.command"),
            canary.to_str().unwrap_or_default(),
        ]);
    }
    let first = t.commit_inside("one");
    let steps = after_steps(
        t.sbx.file(),
        &t.config,
        &t.locks,
        &t.paths,
        t.agent.id,
        &[],
        &t.ended(),
    )
    .await;
    assert_eq!(steps.said, None);
    assert_eq!(
        t.git(&["rev-parse", branch]),
        first,
        "the fetch and the move ran"
    );
    assert!(!ran.exists(), "a hook by name ran in the daemon's git");
    // Positive control: the test's own plain git runs it (hooks by name run from git 2.54).
    // (The canary exits 1, so a git that runs it refuses the write.)
    t.git_exit(&["update-ref", "refs/heads/control", &first]);
    if t.git_is_at_least(2, 54, 0) {
        assert!(
            ran.exists(),
            "the canary does not run, so this test proves nothing"
        );
    }
}

#[tokio::test]
async fn a_rewritten_sandbox_address_is_never_fetched() {
    let t = T::with_made_sandbox().await;
    let branch = BRANCH;
    let before = t.git(&["rev-parse", branch]);
    let name = t.state().await.name;
    let ran = t.dir().join("ssh-ran");
    let canary = t.write_canary("ssh", &ran);
    t.git(&[
        "config",
        "url.ssh://example.invalid/.insteadOf",
        "/sandbox/",
    ]);
    t.git(&[
        "config",
        "core.sshCommand",
        canary.to_str().unwrap_or_default(),
    ]);
    t.commit_inside("one");
    let steps = after_steps(
        t.sbx.file(),
        &t.config,
        &t.locks,
        &t.paths,
        t.agent.id,
        &[],
        &t.ended(),
    )
    .await;
    assert!(steps.said.unwrap_or_default().contains(
        "could not be copied to this computer: this repository's git configuration rewrites the sandbox's address."
    ));
    assert!(t.sbx.calls_named("upload-pack").is_empty());
    assert!(!ran.exists());
    assert_eq!(t.git(&["rev-parse", branch]), before);
    // Positive control: the test's own plain git follows the rewrite and runs the command.
    t.git_exit(&[
        "fetch",
        &format!("/sandbox/{name}"),
        "+refs/heads/main:refs/control/main",
    ]);
    assert!(
        ran.exists(),
        "the canary does not run, so this test proves nothing"
    );
}

#[tokio::test]
async fn a_repository_that_borrows_objects_is_never_fetched() {
    let t = T::with_made_sandbox().await;
    let other = t.other_repository("other"); // a repository of the test's, one commit on main
    let ran = t.dir().join("alternates-ran");
    let canary = t.write_canary("alternates", &ran);
    // Written after the making (the making refuses a repository that borrows objects).
    std::fs::write(
        t.repo.join(".git/objects/info/alternates"),
        format!("{}\n", other.join(".git/objects").display()),
    )
    .unwrap_or_else(|e| panic!("{e}"));
    t.git(&[
        "config",
        "core.alternateRefsCommand",
        canary.to_str().unwrap_or_default(),
    ]);
    t.commit_inside("one");
    let steps = after_steps(
        t.sbx.file(),
        &t.config,
        &t.locks,
        &t.paths,
        t.agent.id,
        &[],
        &t.ended(),
    )
    .await;
    assert!(steps.said.unwrap_or_default().contains(
        "could not be copied to this computer: this repository borrows another repository's objects."
    ));
    assert!(t.sbx.calls_named("upload-pack").is_empty());
    assert!(!ran.exists());
    // Positive control: the test's own plain fetch runs the command.
    t.git_exit(&[
        "fetch",
        "--no-tags",
        other.to_str().unwrap_or_default(),
        "+refs/heads/main:refs/control/main",
    ]);
    assert!(
        ran.exists(),
        "the canary does not run, so this test proves nothing"
    );
}

#[tokio::test]
async fn an_unreadable_configuration_stops_the_way_back() {
    let t = T::with_made_sandbox().await;
    let branch = BRANCH;
    let before = t.git(&["rev-parse", branch]);
    t.commit_inside("one");
    let config = t.repo.join(".git/config");
    let mut text = std::fs::read_to_string(&config).unwrap_or_else(|e| panic!("{e}"));
    text.push_str("[hook \"broken\"\n");
    std::fs::write(&config, text).unwrap_or_else(|e| panic!("{e}"));
    let steps = after_steps(
        t.sbx.file(),
        &t.config,
        &t.locks,
        &t.paths,
        t.agent.id,
        &[],
        &t.ended(),
    )
    .await;
    assert!(steps.said.unwrap_or_default().contains(
        "could not be copied to this computer: the repository's git configuration could not be read."
    ));
    assert!(t.sbx.calls_named("upload-pack").is_empty());
    // Positive control: the test's own plain git cannot read it either.
    assert!(![0, 1].contains(&t.git_exit(&[
        "config",
        "-z",
        "--name-only",
        "--get-regexp",
        "^hook\\."
    ])));
    std::fs::write(
        &config,
        std::fs::read_to_string(&config)
            .unwrap_or_else(|e| panic!("{e}"))
            .replace("[hook \"broken\"\n", ""),
    )
    .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(t.git(&["rev-parse", branch]), before);
}

#[tokio::test]
async fn a_fetch_that_fails_right_after_a_turn_starts_the_sandbox_once() {
    let t = T::with_made_sandbox().await;
    let first = t.commit_inside("one");
    // The sandbox stopped by itself behind the daemon's back (sbx stops an idle sandbox by itself).
    let name = t.state().await.name;
    let stopped = std::process::Command::new(t.sbx.file())
        .args(["--no-input", "stop", &name])
        .status()
        .unwrap_or_else(|e| panic!("{e}"));
    assert!(stopped.success());
    let before = t.sbx.calls().len();
    let steps = after_steps(
        t.sbx.file(),
        &t.config,
        &t.locks,
        &t.paths,
        t.agent.id,
        &[],
        &t.ended(),
    )
    .await;
    assert_eq!(steps.said, None);
    assert_eq!(t.git(&["rev-parse", BRANCH]), first);
    let words = words_since(&t, before);
    assert_eq!(words.iter().filter(|w| *w == "run").count(), 1, "{words:?}");
    // The first fetch found the sandbox stopped; the second one fetched.
    assert_eq!(
        words.iter().filter(|w| *w == "upload-pack").count(),
        2,
        "{words:?}"
    );
}

#[tokio::test]
async fn a_lost_file_s_branch_is_not_moved_and_said() {
    let t = T::with_made_sandbox().await;
    let before = t.git(&["rev-parse", BRANCH]);
    let mut state = t.state().await;
    state.last_fetch = None;
    state::write(&t.paths, t.agent.id, &state)
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    t.commit_inside("one");
    let steps = after_steps(
        t.sbx.file(),
        &t.config,
        &t.locks,
        &t.paths,
        t.agent.id,
        &[],
        &t.ended(),
    )
    .await;
    assert_eq!(
        steps.said.unwrap_or_default(),
        format!(
            "SmithAgents cannot tell where it last left this computer's {BRANCH}, so the sandbox's commits were not put on it. They are under refs/sandboxes/{}/{BRANCH}.",
            state.name
        )
    );
    assert_eq!(t.git(&["rev-parse", BRANCH]), before);
}

#[tokio::test]
async fn the_secrets_are_removed_after_the_turn_and_their_output_is_never_read() {
    let t = T::with_made_sandbox().await;
    let mut placeholders = t.set_turn_secrets().await;
    let name = t.state().await.name;
    let more = InjectRoute {
        variable: "NPM_TOKEN".into(),
        hosts: vec!["registry.example.invalid".into()],
        header: RouteHeader::Bearer,
    };
    let second = set_custom(
        t.sbx.file(),
        &t.config,
        &name,
        t.agent.id,
        &more,
        "5ecret-token-0044",
    )
    .await
    .unwrap_or_else(|| panic!("the second secret was refused"));
    placeholders.push(("NPM_TOKEN".to_owned(), second));
    assert_eq!(t.sbx.secrets_of(&name).len(), 3);
    let steps: AfterSteps = after_steps(
        t.sbx.file(),
        &t.config,
        &t.locks,
        &t.paths,
        t.agent.id,
        &placeholders,
        &t.ended(),
    )
    .await;
    assert!(steps.cleaned);
    // sbx keeps the key's name in its list and no longer uses the key; every
    // custom secret is gone.
    assert_eq!(t.sbx.secrets_of(&name), ["anthropic"]);
    assert!(!t.sbx.key_in_use(&name), "the key is in use");
    let state = t.state().await;
    assert!(state.placeholders.is_empty() && !state.secrets_held);
    // The table `secret rm` prints is never read: nothing the daemon's side
    // can read holds its part of a value.
    let file_text = std::fs::read_to_string(state::file_of(&t.paths, t.agent.id))
        .unwrap_or_else(|e| panic!("{e}"));
    for shown in [
        format!("{steps:?}"),
        format!("{:?}", steps.record),
        file_text,
    ] {
        assert!(
            !shown.contains("abcdef") && !shown.contains("wxyz"),
            "{shown}"
        );
    }
    assert!(!t.sbx.forbidden_ran());
}

#[tokio::test]
async fn a_folder_agent_s_way_back_fetches_nothing() {
    let t = T::with_repo();
    let notes = t._dir.path().join("notes");
    std::fs::create_dir_all(&notes).unwrap_or_else(|e| panic!("{e}"));
    let agent = t.folder_agent(&notes);
    make_sandbox(t.sbx.file(), &t.config, &t.locks, &agent)
        .await
        .unwrap_or_else(|e| panic!("the sandbox was not made: {e:?}"));
    let before = t.sbx.calls().len();
    let steps = after_steps(
        t.sbx.file(),
        &t.config,
        &t.locks,
        &t.paths,
        agent.id,
        &[],
        &SandboxTurnEnd {
            done: true,
            ended_by_itself: true,
            stopping: false,
        },
    )
    .await;
    let words: Vec<String> = t.sbx.calls()[before..]
        .iter()
        .map(FakeSbxCall::word)
        .collect();
    assert_eq!(words, ["policy", "secret", "stop"]);
    assert!(
        matches!(steps.record, ToolRecord::Read { .. }),
        "the record is read"
    );
    assert_eq!(steps.said, None);
    assert!(steps.cleaned);
    assert!(t.sbx.running().is_empty(), "the sandbox was left running");
}

/// What the steps said, with the line cut out of the sentence of a failed copy.
fn said_line(steps: &AfterSteps) -> String {
    let said = steps.said.clone().unwrap_or_default();
    let line = said
        .split_once("could not be copied to this computer: ")
        .and_then(|(_, rest)| rest.split_once(". SmithAgents tries again"))
        .map(|(line, _)| line.to_owned());
    line.unwrap_or_else(|| panic!("not a failed copy: {said:?}"))
}

#[tokio::test]
async fn a_failed_fetch_and_a_failed_start_each_say_their_own_line() {
    let t = T::with_made_sandbox().await; // stopped
    t.sbx.set("run-exit", "1");
    let ended = after_steps(
        t.sbx.file(),
        &t.config,
        &t.locks,
        &t.paths,
        t.agent.id,
        &[],
        &t.ended(),
    )
    .await;
    assert_eq!(said_line(&ended), "its sandbox could not be started");
    let stopped = after_steps(
        t.sbx.file(),
        &t.config,
        &t.locks,
        &t.paths,
        t.agent.id,
        &[],
        &t.stopped(),
    )
    .await;
    assert_eq!(said_line(&stopped), "its sandbox could not be started");
}

#[tokio::test]
async fn a_fetch_that_fails_while_the_sandbox_runs_says_the_fetch_failed() {
    let t = T::with_made_sandbox().await;
    // The branch is gone inside, so the fetch fails with the sandbox running
    // (and with the one start of a turn that ended by itself, which works).
    t.git_inside(&["switch", "--detach"]);
    t.git_inside(&["branch", "-D", BRANCH]);
    assert_eq!(t.sbx.running().len(), 1, "the sandbox runs");
    let steps = after_steps(
        t.sbx.file(),
        &t.config,
        &t.locks,
        &t.paths,
        t.agent.id,
        &[],
        &t.ended(),
    )
    .await;
    assert_eq!(said_line(&steps), "the fetch from the sandbox failed");
}

impl Made {
    /// A git that is the machine's own except that it fails every command
    /// holding the word `word` (its version and its hook names, which a
    /// guarded opening asks first, pass).
    fn git_failing_at(&self, word: &str) -> PathBuf {
        smithagents_test_support::shell_script(
            &self.dir().join("git-failing"),
            &format!(
                "for a in \"$@\"; do\n  [ \"$a\" != '{word}' ] || {{ echo 'fatal: a scripted failure' >&2; exit 1; }}\ndone\nexec git \"$@\""
            ),
        )
    }

    /// What the after-steps of an ended turn say when git fails at `word`.
    async fn said_with_git_failing_at(&self, word: &str) -> String {
        self.commit_inside("one");
        let stand_in = self.git_failing_at(word);
        let steps = smithagents_server::git::with_git_program(stand_in, async {
            after_steps(
                self.sbx.file(),
                &self.config,
                &self.locks,
                &self.paths,
                self.agent.id,
                &[],
                &self.ended(),
            )
            .await
        })
        .await;
        said_line(&steps)
    }
}

#[tokio::test]
async fn each_git_failure_of_the_way_back_says_its_own_line() {
    // The three failures that no sbx call can cause, caused for real by a git
    // that fails one command: the git folder's read, the address question and
    // the branch's read each say what failed, and none says another's.
    let branch_ref = format!("refs/heads/{BRANCH}");
    let lines = [
        (
            "--git-common-dir",
            "the repository's git folder could not be read",
            false,
        ),
        (
            "ls-remote",
            "git could not ask for the sandbox's address",
            false,
        ),
        // Only the read of this computer's branch fails: the fetch's own read
        // of the ref it brought is another ref's.
        (
            branch_ref.as_str(),
            "git could not read this computer's branch",
            true,
        ),
    ];
    for (word, line, fetched) in lines {
        let t = T::with_made_sandbox().await;
        assert_eq!(t.said_with_git_failing_at(word).await, line, "{word}");
        assert_eq!(
            !t.sbx.calls_named("upload-pack").is_empty(),
            fetched,
            "{word}: whether the fetch ran"
        );
    }
}

#[tokio::test]
async fn a_failed_first_stop_is_said_and_neither_fetches_nor_reads_the_record() {
    let t = T::with_made_sandbox().await;
    t.commit_inside("one");
    let placeholders = t.set_turn_secrets().await;
    t.sbx.set("stop-exit", "1");
    let before = t.sbx.calls().len();
    let steps = after_steps(
        t.sbx.file(),
        &t.config,
        &t.locks,
        &t.paths,
        t.agent.id,
        &placeholders,
        &t.stopped(),
    )
    .await;
    assert_eq!(said_line(&steps), "its sandbox could not be stopped");
    assert_eq!(steps.record, ToolRecord::Unreadable);
    assert!(t.sbx.calls_named("upload-pack").is_empty());
    assert!(t.sbx.calls_named("policy").is_empty());
    assert!(!steps.cleaned);
    // The key and the placeholders' removal still runs: a program that may
    // still run inside is the reason to take them away, not to leave them.
    assert_eq!(
        words_since(&t, before),
        ["stop", "secret", "secret", "stop"]
    );
    assert_eq!(t.sbx.secrets_of(&t.state().await.name), ["anthropic"]);
    assert!(
        !t.sbx.key_in_use(&t.state().await.name),
        "the key is in use"
    );
    assert!(!t.state().await.secrets_held);
}

#[tokio::test]
async fn a_first_stop_that_waits_for_a_busy_repository_is_said_and_the_key_still_goes() {
    let t = T::with_made_sandbox().await;
    t.commit_inside("one");
    let placeholders = t.set_turn_secrets().await;
    let held = t.locks.lock(&t.repo).await; // `config.repo_wait` is 300 ms in tests
    let before = t.sbx.calls().len();
    let steps = after_steps(
        t.sbx.file(),
        &t.config,
        &t.locks,
        &t.paths,
        t.agent.id,
        &placeholders,
        &t.stopped(),
    )
    .await;
    assert_eq!(said_line(&steps), "its repository was busy");
    assert_eq!(steps.record, ToolRecord::Unreadable);
    assert!(!steps.cleaned);
    // No stop, no start, no fetch and no record ran; the removals do not
    // write the repository and so do not wait for its lock.
    assert_eq!(words_since(&t, before), ["secret", "secret"]);
    assert!(!t.state().await.secrets_held);
    drop(held);
}

#[tokio::test]
async fn a_turn_that_changed_nothing_writes_no_file() {
    use std::os::unix::fs::MetadataExt;
    let t = T::with_made_sandbox().await;
    // The first turn's record fills the file's totals.
    after_steps(
        t.sbx.file(),
        &t.config,
        &t.locks,
        &t.paths,
        t.agent.id,
        &[],
        &t.ended(),
    )
    .await;
    let file = state::file_of(&t.paths, t.agent.id);
    let inode = |path: &Path| {
        std::fs::metadata(path)
            .unwrap_or_else(|e| panic!("no file: {e}"))
            .ino()
    };
    let written = inode(&file);
    // A second one finds the branch, the totals and the secrets as they were.
    after_steps(
        t.sbx.file(),
        &t.config,
        &t.locks,
        &t.paths,
        t.agent.id,
        &[],
        &t.ended(),
    )
    .await;
    assert_eq!(inode(&file), written, "the file was written again");
}

#[tokio::test]
async fn a_branch_that_is_gone_from_this_computer_is_said() {
    let t = T::with_made_sandbox().await;
    t.commit_inside("one");
    t.git(&["branch", "-D", BRANCH]);
    let steps = after_steps(
        t.sbx.file(),
        &t.config,
        &t.locks,
        &t.paths,
        t.agent.id,
        &[],
        &t.ended(),
    )
    .await;
    assert_eq!(said_line(&steps), "its branch is not on this computer");
}

#[tokio::test]
async fn a_branch_already_at_the_sandbox_s_head_rewrites_the_file_and_moves_nothing() {
    let t = T::with_made_sandbox().await;
    let head = t.git(&["rev-parse", BRANCH]);
    t.git_inside(&["rev-parse", "HEAD"]); // starts the sandbox
    let mut state = t.state().await;
    state.last_fetch = Some("1".repeat(40));
    state.moving_to = Some("2".repeat(40));
    state::write(&t.paths, t.agent.id, &state)
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    let steps = after_steps(
        t.sbx.file(),
        &t.config,
        &t.locks,
        &t.paths,
        t.agent.id,
        &[],
        &t.ended(),
    )
    .await;
    assert_eq!(steps.said, None);
    let state = t.state().await;
    assert_eq!(
        (state.last_fetch.as_deref(), state.moving_to.as_deref()),
        (Some(head.as_str()), None)
    );
    assert_eq!(t.git(&["rev-parse", BRANCH]), head);
}

#[tokio::test]
async fn a_refused_update_ref_leaves_the_branch_says_so_and_clears_the_move() {
    let t = T::with_made_sandbox().await;
    let before = t.git(&["rev-parse", BRANCH]);
    t.commit_inside("one");
    // Another writer holds the branch's lock file: git refuses the update.
    let lock = t.repo.join(format!(".git/refs/heads/{BRANCH}.lock"));
    std::fs::write(&lock, "").unwrap_or_else(|e| panic!("{e}"));
    let steps = after_steps(
        t.sbx.file(),
        &t.config,
        &t.locks,
        &t.paths,
        t.agent.id,
        &[],
        &t.ended(),
    )
    .await;
    std::fs::remove_file(&lock).unwrap_or_else(|e| panic!("{e}"));
    assert!(steps
        .said
        .unwrap_or_default()
        .contains("has changed or is checked out"));
    assert_eq!(t.git(&["rev-parse", BRANCH]), before);
    let state = t.state().await;
    assert_eq!(state.moving_to, None);
    assert_eq!(state.last_fetch.as_deref(), Some(before.as_str()));
}

#[tokio::test]
async fn a_system_other_than_macos_gives_no_address_and_no_fetch() {
    let mut t = T::with_made_sandbox().await;
    t.commit_inside("one");
    t.config.system = System::Other;
    let steps = after_steps(
        t.sbx.file(),
        &t.config,
        &t.locks,
        &t.paths,
        t.agent.id,
        &[],
        &t.ended(),
    )
    .await;
    assert_eq!(
        steps.said.unwrap_or_default(),
        "The sandbox's commits on agent/mercury-1a2b3c4d could not be copied to this computer: SmithAgents knows Docker Sandboxes' address only on macOS. SmithAgents tries again after the next turn and when the agent is closed."
    );
    assert!(t.sbx.calls_named("upload-pack").is_empty());
}

// The question before a close, and the start sweep.

#[tokio::test]
async fn a_close_asks_the_sandbox_and_stops_it_again() {
    let t = T::with_made_sandbox().await;
    assert_eq!(t.ask().await, Undelivered::Nothing);
    assert!(t.sbx.running().is_empty());
    let words: Vec<String> = t.sbx.calls().iter().map(FakeSbxCall::word).collect();
    assert_eq!(
        words.last().map(String::as_str),
        Some("stop"),
        "the sandbox the question started was not stopped: {words:?}"
    );
    assert!(words.iter().any(|word| word == "run"), "{words:?}");
    // Uncommitted changes inside.
    std::fs::write(t.clone_dir().join("notes.txt"), "draft").unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(
        t.ask().await,
        Undelivered::Held(HELD_UNCOMMITTED.to_owned())
    );
    assert!(t.sbx.running().is_empty());
    std::fs::remove_file(t.clone_dir().join("notes.txt")).unwrap_or_else(|e| panic!("{e}"));
    // A commit the question itself puts on this computer's branch is delivered.
    let first = t.commit_inside("zero");
    assert_eq!(t.ask().await, Undelivered::Nothing);
    assert_eq!(
        t.git(&["rev-parse", BRANCH]),
        first,
        "the question did not bring the commit here"
    );
    // Commits this computer's branch lacks, because the branch moved here.
    let here = t.move_branch_here();
    t.commit_inside("one");
    let name = t.state().await.name;
    assert_eq!(
        t.ask().await,
        Undelivered::Held(held_commits(BRANCH, &name))
    );
    assert_eq!(
        t.git(&["rev-parse", BRANCH]),
        here,
        "the question moved a branch that moved here"
    );
    assert!(
        !t.git(&["for-each-ref", &format!("refs/sandboxes/{name}/")])
            .is_empty(),
        "the commits are not kept under their ref"
    );
    assert!(t.sbx.running().is_empty());
    assert!(!t.sbx.forbidden_ran());
}

#[tokio::test]
async fn commits_that_could_not_be_copied_are_held_as_such() {
    let mut t = T::with_made_sandbox().await;
    t.commit_inside("one");
    // No address for the fetch: nothing arrives, and the sandbox says so.
    t.config.system = System::Other;
    assert_eq!(t.ask().await, Undelivered::Held(held_not_copied(BRANCH)));
    assert!(t.sbx.running().is_empty());
}

#[tokio::test]
async fn a_close_whose_question_fails_or_hangs_cannot_ask_and_still_stops() {
    let mut t = T::with_made_sandbox().await;
    t.sbx.set("exec-git-exit", "1");
    assert_eq!(t.ask().await, Undelivered::Held(CANNOT_ASK.to_owned()));
    assert!(t.sbx.running().is_empty());
    t.sbx.set("exec-git-exit", "");
    // A head that is no commit id is no answer.
    t.sbx.set("exec-git-out-rev-parse", "not a commit\n");
    assert_eq!(t.ask().await, Undelivered::Held(CANNOT_ASK.to_owned()));
    assert!(t.sbx.running().is_empty());
    std::fs::remove_file(t.sbx.dir().join("exec-git-out-rev-parse"))
        .unwrap_or_else(|e| panic!("{e}"));
    // A question that never answers is cut at its own bound.
    t.sbx.set("hang", "exec");
    // Long enough for the stand-in's dozen spawns before the hung call, on a
    // loaded machine, and shorter than the call's own bound.
    t.config.undelivered_for = Duration::from_secs(10);
    let started = Instant::now();
    assert_eq!(t.ask().await, Undelivered::Held(CANNOT_ASK.to_owned()));
    assert!(started.elapsed() < SBX_CALL_FOR, "the call's own bound ran");
    assert_eq!(
        t.sbx.calls().last().map(FakeSbxCall::word).as_deref(),
        Some("stop")
    );
    assert!(t.sbx.running().is_empty());
    t.wait_until_gone(&t.sbx.pid_of("hang.child.pid"));
}

#[tokio::test]
async fn a_close_that_cannot_start_the_sandbox_cannot_ask_and_stops_nothing() {
    let t = T::with_made_sandbox().await;
    t.sbx.set("run-exit", "1");
    let before = t.sbx.calls().len();
    assert_eq!(t.ask().await, Undelivered::Held(CANNOT_ASK.to_owned()));
    // Sbx still lists the sandbox, so it is not gone: nothing more ran.
    assert!(
        !words_since(&t, before).contains(&"stop".to_owned()),
        "a stop for a sandbox the question did not start"
    );
    // A repository that stays busy past the wait: nothing was started.
    t.sbx.set("run-exit", "");
    let held = t.locks.lock(&t.repo).await;
    let before = t.sbx.calls().len();
    assert_eq!(t.ask().await, Undelivered::Held(CANNOT_ASK.to_owned()));
    assert!(words_since(&t, before).is_empty());
    drop(held);
}

#[tokio::test]
async fn a_question_cut_while_it_waits_for_a_repository_starts_and_stops_nothing() {
    // In production the lock's wait (60 s) is longer than the question's
    // bound (20 s): the bound ends the wait, and no stop follows a start that
    // never was.
    let mut t = T::with_made_sandbox().await;
    t.config.repo_wait = Duration::from_secs(30);
    t.config.undelivered_for = Duration::from_secs(2);
    let held = t.locks.lock(&t.repo).await;
    let before = t.sbx.calls().len();
    let started = Instant::now();
    assert_eq!(t.ask().await, Undelivered::Held(CANNOT_ASK.to_owned()));
    assert!(
        started.elapsed() < Duration::from_secs(10),
        "the question waited past its own bound: {:?}",
        started.elapsed()
    );
    assert!(
        words_since(&t, before).is_empty(),
        "a call was made for a sandbox the question never started"
    );
    drop(held);
}

impl Made {
    /// The adapter over a configuration like the test's own, and the run of
    /// the agent that the service hands its `clean_again`.
    fn adapter_and_run(&self) -> (Arc<DockerSandboxes>, SandboxRun) {
        self.tuned_adapter_and_run(|_| {})
    }

    /// As [`Self::adapter_and_run`], over a configuration `tune` changed.
    fn tuned_adapter_and_run(
        &self,
        tune: impl FnOnce(&mut SbxConfig),
    ) -> (Arc<DockerSandboxes>, SandboxRun) {
        let snapshot = [("PATH", "/usr/bin:/bin"), ("HOME", "/path/to/home")]
            .map(|(n, v)| (OsString::from(n), OsString::from(v)));
        let mut config = test_config(
            &self.paths,
            snapshot,
            Arc::new(ScriptedProbe::plenty()),
            Some(8),
        );
        tune(&mut config);
        let adapter = Arc::new(DockerSandboxes::new(config, self.locks.clone()));
        let run = SandboxRun {
            agent: self.agent.clone(),
            adapter: adapter.clone(),
            routes: RouteTable::default(),
            env: AgentEnv::default(),
            run_id: OnceLock::new(),
        };
        (adapter, run)
    }
}

#[tokio::test]
async fn docker_sandboxes_leaves_a_refused_option_to_the_program() {
    let t = T::with_made_sandbox().await;
    // fake-sbx gives the program inside only PATH, HOME and the `-e`
    // variables, so a stand-in of its own refuses Ask's tools as an older
    // Claude Code would.
    let older = shell_script(
        &t.dir().join("older-claude"),
        "echo \"error: unknown option '--tools'\" >&2\nexit 1",
    );
    t.sbx.with_claude(&older);
    let (_adapter, run) = t.adapter_and_run();
    let request = TurnRequest {
        program: AgentProgram::ClaudeCode,
        prompt: "hello there".into(),
        cwd: t.agent.folder.clone(),
        resume_session_id: None,
        model: None,
        effort: None,
        system_prompt_append: None,
        env: AgentEnv::default(),
        place: TurnPlace::Sandboxed(Arc::new(run)),
        mode: TurnMode::Ask,
    };
    // The kit runs the word `claude` inside: no version of it is read.
    let harness = ClaudeCodeHarness::new(PathBuf::from("claude"));
    let turn = async {
        match harness.run_turn(request).await {
            Ok(events) => events.collect::<Vec<_>>().await,
            Err(e) => panic!("the turn did not start: {e}"),
        }
    };
    let events = tokio::time::timeout(PATIENCE, turn)
        .await
        .unwrap_or_else(|_| panic!("the turn did not end"));
    let failures: Vec<&str> = events
        .iter()
        .filter_map(|event| match event {
            HarnessEvent::Failed { message } => Some(message.as_str()),
            _ => None,
        })
        .collect();
    let sentence = HarnessError::ProgramLacksOption {
        program: "Claude Code",
        option: "--tools",
    }
    .to_string();
    assert_eq!(failures, [sentence.as_str()]);
    assert_eq!(
        events[events.len().saturating_sub(2)..],
        [
            HarnessEvent::OptionRefused,
            HarnessEvent::Failed { message: sentence }
        ]
    );
}

// The longest Docker Sandboxes' own work holds an agent in one run is another
// clearing up again (`clean_again_for`) and then a turn refused for the
// repository's lock (`repo_wait`) that began as it ended: a retry keeps
// trying for the sum of the two.
#[tokio::test]
async fn a_retry_keeps_trying_for_the_longest_the_tool_holds_an_agent() {
    let t = T::with_made_sandbox().await;
    let (adapter, _run) = t.tuned_adapter_and_run(|config| {
        config.repo_wait = Duration::from_secs(7);
        config.clean_again_for = Duration::from_secs(3);
    });
    assert_eq!(adapter.clean_again_longest_hold(), Duration::from_secs(10));
    let (adapter, _run) = t.tuned_adapter_and_run(|config| {
        config.repo_wait = Duration::from_secs(2);
        config.clean_again_for = Duration::from_secs(9);
    });
    assert_eq!(adapter.clean_again_longest_hold(), Duration::from_secs(11));
}

#[tokio::test]
async fn cleaning_again_has_sbx_stop_using_the_secrets_where_the_sandbox_is_then_stops_it() {
    let t = T::with_made_sandbox().await;
    t.set_turn_secrets().await; // the sandbox runs, the file says secrets are held
    let (adapter, run) = t.adapter_and_run();
    let before = t.sbx.calls().len();
    adapter.clean_again(&run).await;
    assert_eq!(
        words_since(&t, before),
        ["secret", "secret", "stop"],
        "the clean again started a sandbox, or did not stop the one that may still run"
    );
    assert!(!t.state().await.secrets_held);
    assert!(t.sbx.running().is_empty());
    assert!(!t.sbx.forbidden_ran());
}

#[tokio::test]
async fn cleaning_again_a_turn_whose_stop_failed_stops_the_sandbox_though_no_secret_is_held() {
    let t = T::with_made_sandbox().await;
    // The turn's sandbox runs (its stop failed), and the file holds no secret.
    let file = t.state().await;
    assert!(!file.secrets_held);
    start_sandbox(t.sbx.file(), &t.config, &t.locks, &file)
        .await
        .unwrap_or_else(|e| panic!("the start was refused: {e:?}"));
    assert!(!t.sbx.running().is_empty());
    let (adapter, run) = t.adapter_and_run();
    let before = t.sbx.calls().len();
    adapter.clean_again(&run).await;
    assert_eq!(
        words_since(&t, before),
        ["stop"],
        "the retry of the turn's stop was not made"
    );
    assert!(t.sbx.running().is_empty());
}

#[tokio::test]
async fn a_start_sbx_refuses_or_cuts_is_followed_by_a_stop_and_one_the_lock_refuses_is_not() {
    let t = T::with_made_sandbox().await;
    let (adapter, run) = t.adapter_and_run();
    // sbx refuses the start: it may have begun the sandbox, so it is stopped.
    t.sbx.set("run-exit", "1");
    let before = t.sbx.calls().len();
    let refused = adapter.before_turn(&run).await;
    assert!(refused.is_err(), "the turn was not refused");
    assert_eq!(words_since(&t, before), ["run", "stop"]);
    t.sbx.set("run-exit", "");
    // The repository's lock was not had: nothing was run, so nothing is
    // stopped or removed, though the file says a secret may be held.
    t.set_turn_secrets().await;
    let guard = t.locks.lock(&t.repo).await;
    let before = t.sbx.calls().len();
    let refused = adapter.before_turn(&run).await;
    assert!(refused.is_err(), "the turn was not refused");
    assert!(words_since(&t, before).is_empty());
    drop(guard);
}

#[tokio::test]
async fn a_turn_given_no_secret_still_has_sbx_stop_using_what_an_earlier_turn_left() {
    let t = T::with_made_sandbox().await;
    let name = t.state().await.name;
    t.set_turn_secrets().await; // the key and a placeholder, held and listed in the file
    assert!(t.sbx.key_in_use(&name));
    // A run whose routes carry no sign-in and no inject variable is given
    // nothing.
    let (adapter, run) = t.adapter_and_run();
    let before = t.sbx.calls().len();
    adapter
        .before_turn(&run)
        .await
        .unwrap_or_else(|e| panic!("the turn was refused: {e:?}"));
    assert_eq!(
        words_since(&t, before),
        ["run", "secret", "secret"],
        "what the earlier turn left held was not taken away"
    );
    assert!(!t.sbx.key_in_use(&name), "the earlier key is still in use");
    assert_eq!(t.sbx.secrets_of(&name), ["anthropic"]);
    let file = t.state().await;
    assert!(file.placeholders.is_empty() && !file.secrets_held);
}

#[tokio::test]
async fn cleaning_again_with_its_deadline_spent_makes_no_call() {
    let t = T::with_made_sandbox().await;
    t.set_turn_secrets().await;
    let (adapter, run) = t.tuned_adapter_and_run(|config| config.clean_again_for = Duration::ZERO);
    let before = t.sbx.calls().len();
    adapter.clean_again(&run).await;
    assert!(
        words_since(&t, before).is_empty(),
        "a call was made with nothing left of the deadline"
    );
    // What it could not do stays for the sweep.
    assert!(t.state().await.secrets_held);
}

#[tokio::test]
async fn cleaning_again_waits_for_the_repository_s_lock_only_as_long_as_its_deadline_has_left() {
    let t = T::with_made_sandbox().await;
    let (adapter, run) = t.tuned_adapter_and_run(|config| {
        config.repo_wait = Duration::from_secs(5);
        config.clean_again_for = Duration::from_millis(100);
    });
    let guard = t.locks.lock(&t.repo).await;
    let before = t.sbx.calls().len();
    let started = std::time::Instant::now();
    adapter.clean_again(&run).await;
    assert!(
        started.elapsed() < Duration::from_secs(3),
        "it waited for the lock past its deadline: {:?}",
        started.elapsed()
    );
    assert!(words_since(&t, before).is_empty());
    drop(guard);
}

#[tokio::test]
async fn a_question_whose_bound_is_spent_starts_nothing() {
    let mut t = T::with_made_sandbox().await;
    t.config.undelivered_for = Duration::ZERO;
    let before = t.sbx.calls().len();
    assert_eq!(t.ask().await, Undelivered::Held(CANNOT_ASK.to_owned()));
    assert!(
        words_since(&t, before).is_empty(),
        "a call was made with nothing left of the bound"
    );
}

#[tokio::test]
async fn the_stop_after_a_question_is_always_made_and_is_bounded_as_any_sbx_call_is() {
    // Nothing is shutting down: the stop of the sandbox the question started
    // is an ordinary call, given `SBX_CALL_FOR`, not the second the daemon's
    // own stopping path leaves (`stopping_stop_for`, 1 s here).
    let mut t = T::with_made_sandbox().await;
    t.config.repo_wait = Duration::from_secs(60);
    t.config.undelivered_for = Duration::from_secs(4);
    t.config.stopping_stop_for = Duration::from_secs(1);
    t.sbx.set("hang", "stop");
    let hung = t.sbx.dir().join("hang.pid");
    let done = std::sync::atomic::AtomicBool::new(false);
    let finished = || done.load(std::sync::atomic::Ordering::SeqCst);
    // Lets the question's task run until it waits on the clock again.
    let settle = || async {
        for _ in 0..10 {
            tokio::task::yield_now().await;
            std::thread::sleep(Duration::from_millis(20));
        }
    };
    // The clock stands still once the stop has hung, so the bounds are shown
    // by what the clock was moved by, not by waiting them out.
    let began = std::time::Instant::now();
    let (_, (cut_early, cut_late)) = tokio::join!(
        async {
            let asked = t.ask().await;
            done.store(true, std::sync::atomic::Ordering::SeqCst);
            asked
        },
        async {
            until_file(&hung).await;
            tokio::time::pause();
            // Past the question's own bound, and a second short of an
            // ordinary call's, the stop is still waited for: the hung call's
            // process still runs. A cut call's group is killed at once, so
            // this does not depend on how fast the question is answered.
            //
            // The call's bound began before the stop was spawned and the
            // clock was stopped, on real time: what has passed since the
            // question was asked is taken off the first advance and put on the
            // second, so a loaded machine cannot cut the call early.
            tokio::time::advance(
                SBX_CALL_FOR
                    .saturating_sub(Duration::from_secs(1))
                    .saturating_sub(began.elapsed()),
            )
            .await;
            settle().await;
            let early = !is_running(&t.sbx.pid_of("hang.child.pid"));
            // Two seconds more is past an ordinary call's bound: cut.
            tokio::time::advance(Duration::from_secs(2) + began.elapsed()).await;
            // Killing the hung call and answering take real time.
            for _ in 0..25 {
                settle().await;
                if finished() {
                    break;
                }
            }
            let late = finished();
            tokio::time::resume();
            (early, late)
        }
    );
    assert!(
        !cut_early,
        "the hung stop was cut before an ordinary call's bound, at the question's or the stopping path's"
    );
    assert!(
        cut_late,
        "the hung stop was not cut an ordinary call's bound after it began"
    );
    assert_eq!(
        t.sbx.calls().last().map(FakeSbxCall::word).as_deref(),
        Some("stop"),
        "the sandbox the question started was not stopped"
    );
    t.wait_until_gone(&t.sbx.pid_of("hang.child.pid"));
}

#[tokio::test]
async fn a_start_cut_by_its_bound_is_a_start_and_the_sandbox_is_stopped() {
    // `sbx run -d` that never answers may have started the sandbox: only an
    // exit it answered says it did not. The question has longer than a call
    // may take, so the start's own bound (`SBX_CALL_FOR`) is what cuts it,
    // while the question still has time left.
    let mut t = T::with_made_sandbox().await;
    t.sbx.set("hang", "run");
    t.config.undelivered_for = SBX_CALL_FOR + Duration::from_secs(10);
    let hung = t.sbx.dir().join("hang.pid");
    // The clock stands still once the start has hung, and is moved past the
    // call's bound only: the question has time left.
    let done = std::sync::atomic::AtomicBool::new(false);
    let (asked, ended) = tokio::join!(
        async {
            let asked = t.ask().await;
            done.store(true, std::sync::atomic::Ordering::SeqCst);
            asked
        },
        async {
            until_file(&hung).await;
            tokio::time::pause();
            tokio::time::advance(SBX_CALL_FOR + Duration::from_secs(1)).await;
            // Killing the hung start, then the stop that follows, take real
            // time.
            for _ in 0..250 {
                tokio::task::yield_now().await;
                std::thread::sleep(Duration::from_millis(20));
                if done.load(std::sync::atomic::Ordering::SeqCst) {
                    break;
                }
            }
            // The question had 10 s more: the call's own bound ended it.
            let ended = done.load(std::sync::atomic::Ordering::SeqCst);
            tokio::time::resume();
            ended
        }
    );
    assert!(
        ended,
        "the question had not ended once the start's bound had passed"
    );
    assert_eq!(asked, Undelivered::Held(CANNOT_ASK.to_owned()));
    assert_eq!(
        t.sbx.calls().last().map(FakeSbxCall::word).as_deref(),
        Some("stop"),
        "a start the bound cut was not stopped"
    );
    t.wait_until_gone(&t.sbx.pid_of("hang.child.pid"));
}

#[tokio::test]
async fn a_call_with_no_time_left_is_told_from_a_busy_repository() {
    let t = T::with_made_sandbox().await;
    let file = t.state().await;
    let spent = tokio::time::Instant::now();
    let before = t.sbx.calls().len();
    // The lock is free, the time is spent: nothing is run.
    assert_eq!(
        locked_call_until(
            t.sbx.file(),
            &t.config,
            &t.locks,
            &file,
            stop_args(&file.name),
            spent
        )
        .await,
        LockedUntil::NoTimeLeft
    );
    // The lock is held, and the time is spent: the lock is the answer.
    let held = t.locks.lock(&t.repo).await;
    assert_eq!(
        locked_call_until(
            t.sbx.file(),
            &t.config,
            &t.locks,
            &file,
            stop_args(&file.name),
            spent
        )
        .await,
        LockedUntil::Busy
    );
    drop(held);
    assert!(
        words_since(&t, before).is_empty(),
        "a call was made with nothing left"
    );
    // The lock is free and there is time: the call is made.
    let until = tokio::time::Instant::now() + Duration::from_secs(10);
    assert_eq!(
        locked_call_until(
            t.sbx.file(),
            &t.config,
            &t.locks,
            &file,
            stop_args(&file.name),
            until
        )
        .await,
        LockedUntil::Answered(true)
    );
    assert_eq!(words_since(&t, before), ["stop"]);
}

#[tokio::test]
async fn a_hung_check_after_the_start_still_gets_its_stop_past_the_bound() {
    let mut t = T::with_made_sandbox().await;
    t.sbx.set("hang", "exec");
    t.config.undelivered_for = Duration::from_secs(3);
    let started = Instant::now();
    assert_eq!(t.ask().await, Undelivered::Held(CANNOT_ASK.to_owned()));
    assert!(started.elapsed() < Duration::from_secs(3 + 3 + 3));
    assert_eq!(
        t.sbx.calls().last().map(FakeSbxCall::word).as_deref(),
        Some("stop")
    );
    assert!(t.sbx.running().is_empty());
    t.wait_until_gone(&t.sbx.pid_of("hang.child.pid"));
}

#[tokio::test]
async fn a_file_that_is_not_there_or_does_not_read_cannot_be_asked() {
    let t = T::with_made_sandbox().await;
    let file = state::file_of(&t.paths, t.agent.id);
    std::fs::write(&file, "not json").unwrap_or_else(|e| panic!("{e}"));
    let before = t.sbx.calls().len();
    assert_eq!(t.ask().await, Undelivered::Held(CANNOT_ASK.to_owned()));
    std::fs::remove_file(&file).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(t.ask().await, Undelivered::Held(CANNOT_ASK.to_owned()));
    assert_eq!(
        t.sbx.calls().len(),
        before,
        "a call was made without a file"
    );
}

#[tokio::test]
async fn a_folder_agent_is_never_asked() {
    let t = T::with_repo();
    let folder = t._dir.path().join("notes");
    std::fs::create_dir_all(&folder).unwrap_or_else(|e| panic!("{e}"));
    let agent = t.folder_agent(&folder);
    make_sandbox(t.sbx.file(), &t.config, &t.locks, &agent)
        .await
        .unwrap_or_else(|e| panic!("the sandbox was not made: {e:?}"));
    let before = t.sbx.calls().len();
    let answer = undelivered(t.sbx.file(), &t.config, &t.locks, &t.paths, agent.id).await;
    assert_eq!(answer, Undelivered::Nothing);
    assert_eq!(
        t.sbx.calls().len(),
        before,
        "a call was made for a folder agent"
    );
}

#[tokio::test]
async fn a_git_without_its_guards_cannot_be_asked() {
    let t = T::with_made_sandbox().await;
    t.commit_inside("one");
    // Only the daemon's git says 2.44: `fake-sbx` runs its own.
    let old_git = smithagents_test_support::shell_script(
        &t.dir().join("git-that-is-older"),
        "if [ \"$1\" = --version ]; then echo 'git version 2.44.9'; exit 0; fi\nGIT_CONFIG_NOSYSTEM=1 exec git \"$@\"",
    );
    let before = t.sbx.calls().len();
    let answer = smithagents_server::git::with_git_program(old_git, t.ask()).await;
    assert_eq!(
        words_since(&t, before).first().map(String::as_str),
        Some("run"),
        "the question's start was not made first"
    );
    assert_eq!(answer, Undelivered::Held(CANNOT_ASK.to_owned()));
    assert_eq!(
        t.sbx.calls().last().map(FakeSbxCall::word).as_deref(),
        Some("stop")
    );
    assert!(t.sbx.running().is_empty());
}

#[tokio::test]
async fn a_sandbox_that_is_gone_is_asked_about_through_the_refs_it_left() {
    let t = T::with_made_sandbox().await;
    let name = t.state().await.name;
    t.commit_inside("one");
    // The commit reached this computer by an earlier fetch of the daemon's.
    t.git(&[
        "fetch",
        "--no-tags",
        &t.clone_dir().to_string_lossy(),
        &format!("+refs/heads/{BRANCH}:refs/sandboxes/{name}/{BRANCH}"),
    ]);
    let kept = t.git(&["rev-parse", &format!("refs/sandboxes/{name}/{BRANCH}")]);
    t.move_branch_here();
    // Someone removed the sandbox by hand.
    std::fs::remove_dir_all(t.sbx.dir().join("sandboxes").join(&name))
        .unwrap_or_else(|e| panic!("{e}"));
    let before = t.sbx.calls().len();
    assert_eq!(
        t.ask().await,
        Undelivered::Held(held_commits(BRANCH, &name)),
        "the commits only the refs hold were not asked about"
    );
    assert_eq!(
        t.git(&["rev-parse", &format!("refs/sandboxes/{name}/{BRANCH}")]),
        kept,
        "the refs were removed before the person answered"
    );
    // Once this computer's branch has them, nothing is held.
    t.git(&["update-ref", &format!("refs/heads/{BRANCH}"), &kept]);
    assert_eq!(t.ask().await, Undelivered::Nothing);
    assert!(
        !words_since(&t, before).contains(&"stop".to_owned()),
        "stopped a sandbox it did not start"
    );
}

/// A world with two made worktree sandboxes of `alpha`, both stopped.
struct Two {
    t: T,
    kept: SandboxedAgent,
    gone: SandboxedAgent,
}

impl std::ops::Deref for Two {
    type Target = T;
    fn deref(&self) -> &T {
        &self.t
    }
}

impl T {
    async fn with_two_made_sandboxes() -> Two {
        let t = T::with_repo();
        t.git(&["branch", "agent/venus-00000000", "main"]);
        let kept = t.worktree_agent();
        let id = AgentId::new();
        let folder = t.paths.sandbox_agent_dir(id);
        std::fs::create_dir_all(&folder).unwrap_or_else(|e| panic!("{e}"));
        let gone = t.agent(
            id,
            Isolation::Worktree,
            folder,
            t.repo.clone(),
            Some("agent/venus-00000000".to_owned()),
        );
        for agent in [&kept, &gone] {
            make_sandbox(t.sbx.file(), &t.config, &t.locks, agent)
                .await
                .unwrap_or_else(|e| panic!("the sandbox was not made: {e:?}"));
        }
        Two { t, kept, gone }
    }
}

impl Two {
    async fn state_of(&self, id: AgentId) -> AgentFile {
        state::read(&self.paths, id)
            .await
            .unwrap_or_else(|| panic!("no file for the agent"))
    }
}

#[tokio::test]
async fn the_sweep_removes_unkept_sandboxes_with_their_refs_and_clears_kept_ones() {
    let t = T::with_two_made_sandboxes().await; // `kept` and `gone`, both of `alpha`
    let gone = t.state_of(t.gone.id).await;
    t.git(&[
        "update-ref",
        &format!("refs/sandboxes/{}/agent/venus-00000000", gone.name),
        "main",
    ]);
    let mut kept = t.state_of(t.kept.id).await;
    kept.placeholders = vec![("GH_TOKEN".into(), "sa-0123456789ab-0a1b2c".into())];
    kept.secrets_held = true;
    state::write(&t.paths, t.kept.id, &kept)
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    sweep(t.sbx.file(), &t.config, &t.locks, &t.paths, &[t.kept.id]).await;
    assert!(state::read(&t.paths, t.gone.id).await.is_none());
    assert!(t
        .git(&["for-each-ref", &format!("refs/sandboxes/{}/", gone.name)])
        .is_empty());
    let after = t.state_of(t.kept.id).await;
    assert!(after.placeholders.is_empty());
    assert!(!after.secrets_held);
    // sbx stops using a key and a placeholder's value from a stopped sandbox
    // too, so the sweep starts no sandbox to remove them.
    let words: Vec<String> = t.sbx.calls().iter().map(FakeSbxCall::word).collect();
    assert!(
        words.ends_with(&["rm".into(), "secret".into(), "secret".into(), "stop".into()]),
        "{words:?}"
    );
    assert!(
        !words.contains(&"run".to_owned()),
        "the sweep started a sandbox: {words:?}"
    );
    // A kept agent whose file holds nothing is only stopped: no start.
    let before = t.sbx.calls().len();
    sweep(t.sbx.file(), &t.config, &t.locks, &t.paths, &[t.kept.id]).await;
    assert_eq!(words_since(&t, before), ["stop"]);
    assert!(!t.sbx.forbidden_ran());
}

#[tokio::test]
async fn a_refused_rm_in_the_sweep_keeps_the_file_and_the_refs() {
    let t = T::with_made_sandbox().await;
    let name = t.state().await.name;
    t.git(&[
        "update-ref",
        &format!("refs/sandboxes/{name}/{BRANCH}"),
        "main",
    ]);
    t.sbx.set("rm-exit", "1");
    sweep(t.sbx.file(), &t.config, &t.locks, &t.paths, &[]).await;
    assert!(state::read(&t.paths, t.agent.id).await.is_some());
    assert!(!t.git(&["for-each-ref", "refs/sandboxes/"]).is_empty());
}

#[tokio::test]
async fn a_sweep_forgets_the_file_of_a_sandbox_sbx_never_had() {
    let t = T::with_repo();
    let id = AgentId::new();
    let never = AgentFile {
        name: sandbox_name(&t.paths.home, id),
        repository: Some(t.repo.clone()),
        branch: Some(BRANCH.to_owned()),
        last_fetch: None,
        moving_to: None,
        totals: None,
        placeholders: Vec::new(),
        secrets_held: false,
    };
    state::write(&t.paths, id, &never)
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    t.git(&[
        "update-ref",
        &format!("refs/sandboxes/{}/{BRANCH}", never.name),
        "main",
    ]);
    sweep(t.sbx.file(), &t.config, &t.locks, &t.paths, &[]).await;
    assert!(state::read(&t.paths, id).await.is_none());
    // sbx's list is read before the file is taken as removed.
    let words: Vec<String> = t.sbx.calls().iter().map(FakeSbxCall::word).collect();
    assert_eq!(words, ["rm", "ls"]);
    // The refs of a sandbox that is gone go with it, as a removal's do.
    assert!(t.git(&["for-each-ref", "refs/sandboxes/"]).is_empty());
    // A list that cannot be read is no answer: the file stays.
    t.sbx.set("ls-exit", "1");
    state::write(&t.paths, id, &never)
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    sweep(t.sbx.file(), &t.config, &t.locks, &t.paths, &[]).await;
    assert!(state::read(&t.paths, id).await.is_some());
}

#[tokio::test]
async fn a_sweep_leaves_a_file_it_cannot_read_and_runs_nothing_for_a_name_that_is_not_the_agent_s()
{
    let t = T::with_repo();
    // A file that does not read.
    let unreadable = AgentId::new();
    let file = state::file_of(&t.paths, unreadable);
    state::write(
        &t.paths,
        AgentId::new(),
        &sample_file("sa-000000-000000000000"),
    )
    .await
    .unwrap_or_else(|e| panic!("{e}"));
    std::fs::write(&file, "not json").unwrap_or_else(|e| panic!("{e}"));
    // A kept agent's file that names another daemon's sandbox: not run.
    let other = AgentId::new();
    let mut foreign = sample_file("sa-ffffff-000000000000");
    foreign.secrets_held = true;
    state::write(&t.paths, other, &foreign)
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    let own = AgentId::new();
    sweep(t.sbx.file(), &t.config, &t.locks, &t.paths, &[other, own]).await;
    assert!(file.exists(), "a file that does not read was dropped");
    assert!(
        t.sbx
            .calls()
            .iter()
            .all(|call| !call.args.iter().any(|arg| arg == "sa-ffffff-000000000000")),
        "sbx was asked about another daemon's sandbox"
    );
    assert!(state::read(&t.paths, other).await.is_some());
}

/// A worktree agent's file naming `name`, with nothing else in it.
fn sample_file(name: &str) -> AgentFile {
    AgentFile {
        name: name.to_owned(),
        repository: Some(PathBuf::from("/path/to/alpha")),
        branch: Some(BRANCH.to_owned()),
        last_fetch: None,
        moving_to: None,
        totals: None,
        placeholders: Vec::new(),
        secrets_held: false,
    }
}

#[tokio::test]
async fn a_sweep_removes_the_empty_folders_of_agents_that_are_neither_kept_nor_have_a_file() {
    let t = T::with_repo();
    let (kept, orphan, full, filed) = (
        AgentId::new(),
        AgentId::new(),
        AgentId::new(),
        AgentId::new(),
    );
    for id in [kept, orphan, full, filed] {
        std::fs::create_dir_all(t.paths.sandbox_agent_dir(id)).unwrap_or_else(|e| panic!("{e}"));
    }
    std::fs::write(t.paths.sandbox_agent_dir(full).join("work"), "x")
        .unwrap_or_else(|e| panic!("{e}"));
    state::write(
        &t.paths,
        filed,
        &sample_file(&sandbox_name(&t.paths.home, filed)),
    )
    .await
    .unwrap_or_else(|e| panic!("{e}"));
    // sbx's list cannot be read, so this agent's file (and folder) stays.
    t.sbx.set("ls-exit", "1");
    sweep(t.sbx.file(), &t.config, &t.locks, &t.paths, &[kept]).await;
    assert!(
        t.paths.sandbox_agent_dir(filed).exists(),
        "the folder of an agent whose file stays"
    );
    assert!(
        t.paths.sandbox_agent_dir(kept).exists(),
        "a kept agent's folder"
    );
    assert!(
        !t.paths.sandbox_agent_dir(orphan).exists(),
        "an orphan's empty folder"
    );
    assert!(
        t.paths.sandbox_agent_dir(full).exists(),
        "a folder with something in it"
    );
}

/// Docker Sandboxes' machine: what the sandbox service reads (Ubuntu 24.04
/// with KVM).
const UBUNTU_24_04: &str = "NAME=\"Ubuntu\"\nVERSION_ID=\"24.04\"\nID=ubuntu\n";

/// A daemon's world with Docker Sandboxes guarding its agents: the services
/// over one store, the real adapter over `fake-sbx`, one repository with
/// source control and one plain folder. Everything is under the test's own
/// folder; the person's home is a folder beside the repository's, never a
/// parent of it.
struct Dx {
    dir: tempfile::TempDir,
    store: Store,
    paths: Paths,
    bus: EventBus,
    svc: AgentService,
    sbx: FakeSbx,
    repo: Repo,
    plain: Repo,
    /// The repository locks the adapter takes its turns' and stops' locks from.
    locks: RepoLocks,
    /// The bus subscription of the message sent last, for `until_idle`.
    live: Mutex<Option<broadcast::Receiver<Event>>>,
}

/// The agent environment: the two variables of `Dx::values`.
struct DxEnv(Vec<(String, String)>);

#[async_trait]
impl AgentEnvSource for DxEnv {
    async fn agent_env(&self) -> Result<AgentEnv, String> {
        Ok(AgentEnv::new(
            self.0
                .iter()
                .map(|(name, value)| (name.clone(), Secret::new(value.as_str())))
                .collect(),
        ))
    }

    async fn container_git(&self) -> Result<Option<GitCredential>, String> {
        Ok(None)
    }

    async fn container_git_host(&self) -> Option<String> {
        None
    }

    async fn note_turn(&self, _program: AgentProgram, _signal: TurnSignal) {}
}

/// The test's folder's own name, which no other test of the binary has.
fn mark_of(folder: &Path) -> String {
    folder
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or_default()
        .to_owned()
}

/// The agent's variables for a test whose mark is `mark`: a key and a token.
fn values_of(mark: &str) -> Vec<(String, String)> {
    [("ANTHROPIC_API_KEY", "key"), ("GH_TOKEN", "gh")]
        .iter()
        .map(|(name, kind)| ((*name).to_owned(), format!("{kind}-5ecret-{mark}")))
        .collect()
}

/// The real git on `dir`, on a scratch home with no system file and no
/// global one, so no helper of this computer's can be asked.
fn scratch_git(scratch: &Path, dir: &Path, args: &[&str]) -> String {
    std::fs::create_dir_all(scratch)
        .unwrap_or_else(|e| panic!("could not make {}: {e}", scratch.display()));
    let out = std::process::Command::new("git")
        .args(args)
        .current_dir(dir)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("HOME", scratch)
        .env("LC_ALL", "C")
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .output()
        .unwrap_or_else(|e| panic!("git did not start: {e}"));
    assert!(
        out.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_owned()
}

/// A repository `dir` on `main` with one empty commit and an invented identity.
fn init_scratch_repo(scratch: &Path, dir: &Path) {
    std::fs::create_dir_all(dir)
        .unwrap_or_else(|e| panic!("could not make {}: {e}", dir.display()));
    for args in [
        &["init", "-b", "main"][..],
        &["config", "user.name", "Test User"],
        &["config", "user.email", "test@example.invalid"],
        &["commit", "--allow-empty", "-m", "init"],
    ] {
        scratch_git(scratch, dir, args);
    }
}

/// The program inside the sandboxes: the tree's fake-claude (copied and
/// warmed here) behind a script that names the fixture it prints and the file
/// where it records the values of two variables, never the whole environment.
fn claude_inside(root: &Path) -> PathBuf {
    let copy = root.join("fake-claude");
    std::fs::copy(fake_claude(), &copy)
        .unwrap_or_else(|e| panic!("could not copy fake-claude: {e}"));
    smithagents_test_support::chmod(&copy, 0o755);
    smithagents_test_support::warm(&copy);
    shell_script(
        &root.join("claude-inside"),
        &format!(
            "export FAKE_CLAUDE_FIXTURE='{}'\nexport FAKE_CLAUDE_ENV_VALUES='ANTHROPIC_API_KEY GH_TOKEN'\nexport FAKE_CLAUDE_ENV_VALUES_FILE='{}'\nexport FAKE_CLAUDE_CONTROL_DIR='{}'\nexec '{}' \"$@\"",
            claude_fixture().display(),
            root.join("inside-env").display(),
            root.join("inside-control").display(),
            copy.display()
        ),
    )
}

/// The plugin manager: the test's manifest of Docker Sandboxes beside the
/// embedded plugins, its finder reading `tools` only, which holds no tool.
async fn manager_over(
    store: &Store,
    bus: &EventBus,
    tools: PathBuf,
    adapters: &SandboxAdapters,
) -> PluginManager {
    let mut plugins: Vec<LoadedPlugin> = embedded_plugins()
        .into_iter()
        .filter(|p| p.manifest.id().as_ref() != "docker-sandboxes")
        .collect();
    plugins.push(LoadedPlugin {
        manifest: Manifest::parse(DOCKER_SANDBOXES_MANIFEST)
            .unwrap_or_else(|e| panic!("the manifest is not valid: {e}")),
        origin: Origin::Builtin,
        backend: Ok(PluginBackend::ManifestOnly),
        icons: Vec::new(),
        notes: Vec::new(),
    });
    let config = ManagerConfig {
        isolation_adapters: adapters.words(),
        commands: CommandFinder::new(vec![tools]),
        ..ManagerConfig::default()
    };
    PluginManager::start(
        store.clone(),
        bus.clone(),
        Arc::new(StaticSecrets(Default::default())),
        plugins,
        config,
    )
    .await
    .unwrap_or_else(|e| panic!("the manager did not start: {e}"))
}

/// A git repository and a plain folder under `root`, both added to the service.
async fn add_repos(svc: &AgentService, root: &Path) -> (Repo, Repo) {
    let (alpha, notes) = (root.join("repos/alpha"), root.join("repos/notes"));
    init_scratch_repo(&root.join("git-home"), &alpha);
    std::fs::create_dir_all(&notes).unwrap_or_else(|e| panic!("no plain folder: {e}"));
    let repo = svc
        .add_repo(&alpha, AddSourceControl::Git)
        .await
        .unwrap_or_else(|e| panic!("could not add the repository: {e}"));
    let plain = svc
        .add_repo(&notes, AddSourceControl::None)
        .await
        .unwrap_or_else(|e| panic!("could not add the folder: {e}"));
    (repo, plain)
}

impl Dx {
    async fn new() -> Dx {
        Dx::tuned(|_| {}).await
    }

    /// A world whose adapter's configuration `tune` changed.
    async fn tuned(tune: impl FnOnce(&mut SbxConfig)) -> Dx {
        // The log is captured from here on, whatever this test does.
        let _ = common::logs::logs();
        let dir = tempfile::Builder::new()
            .tempdir_in(env!("CARGO_TARGET_TMPDIR"))
            .unwrap_or_else(|e| panic!("no temporary folder: {e}"));
        let root = dir.path().to_path_buf();
        let person = root.join("person");
        let tools = root.join("tools");
        for made in [&person, &tools] {
            std::fs::create_dir_all(made)
                .unwrap_or_else(|e| panic!("could not make {}: {e}", made.display()));
        }
        let sbx = FakeSbx::new(&root);
        sbx.with_claude(&claude_inside(&root));
        let paths = Paths {
            home: root.join("home"),
        };
        paths
            .ensure_dirs()
            .unwrap_or_else(|e| panic!("no home: {e}"));
        let store = Store::open_in_memory()
            .await
            .unwrap_or_else(|e| panic!("no store: {e}"));
        let (bus, tasks) = (EventBus::new(256), TaskScope::new());
        let repo_coord = RepoCoordinator::new(store.clone(), paths.clone());
        // What a person's daemon would hold, secrets and a socket among it.
        let snapshot = [
            ("PATH", "/usr/bin:/bin"),
            ("HOME", person.to_str().unwrap_or_default()),
            ("USER", "someone"),
            ("SSH_AUTH_SOCK", "/path/to/agent.sock"),
            ("DOCKER_PASSWORD", "5ecret-d0cker"),
            ("AWS_SECRET_ACCESS_KEY", "5ecret-aws"),
        ]
        .map(|(n, v)| (OsString::from(n), OsString::from(v)));
        let mut config = SbxConfig::new(
            paths.clone(),
            SbxEnv::from_snapshot(snapshot, false),
            Arc::new(ScriptedProbe::plenty()),
            Some(8),
        );
        // The socket's address is macOS's, and the stand-in ignores it: the
        // test names the system, whatever this one is.
        config.system = System::MacOs;
        tune(&mut config);
        let locks = repo_coord.git_locks();
        let adapter = DockerSandboxes::new(config, locks.clone());
        let adapters =
            SandboxAdapters::default().with(SandboxKind::DockerSandboxes, Arc::new(adapter));
        let plugins = manager_over(&store, &bus, tools.clone(), &adapters).await;
        let flag = CommandOverride {
            flag: "--sbx-bin".to_owned(),
            to: OverrideTo::Path(sbx.file().to_path_buf()),
        };
        let sandboxes = SandboxService::new(
            SandboxConfig {
                adapters,
                dirs: vec![tools],
                flags: BTreeMap::from([(SandboxKind::DockerSandboxes, flag)]),
                guarded: true,
                machine: Machine::read("linux", "x86_64", None, Some(UBUNTU_24_04), true),
                home: Some(person),
            },
            plugins.clone(),
            store.clone(),
        );
        let programs = ProgramService::new(plugins).with_sandboxes(sandboxes);
        let harness: Arc<dyn Harness> = Arc::new(Programs::new(programs.clone(), tasks.clone()));
        let svc = AgentService::new(AgentServiceConfig {
            store: store.clone(),
            bus: bus.clone(),
            deltas: DeltaHub::new(),
            harness,
            paths: paths.clone(),
            quiet_after: Duration::from_secs(3600),
            tasks,
            repo_coord,
            limits: None,
            programs: Some(programs),
            agent_env: Some(Arc::new(DxEnv(values_of(&mark_of(&root))))),
        });
        let (repo, plain) = add_repos(&svc, &root).await;
        let dx = Dx {
            dir,
            store,
            paths,
            bus,
            svc,
            sbx,
            repo,
            plain,
            locks,
            live: Mutex::new(None),
        };
        dx.save_routes().await;
        dx
    }

    /// `GH_TOKEN` is injected for `api.github.com` as a bearer.
    async fn save_routes(&self) {
        let route = SecretRoute {
            variable: "GH_TOKEN".to_owned(),
            kind: RouteKind::Inject,
            hosts: vec!["api.github.com".to_owned()],
            header: Some(RouteHeader::Bearer),
        };
        let defaults = AgentDefaults {
            isolation: IsolationSettings {
                sandbox: SandboxSettings {
                    routes: vec![route],
                    ..SandboxSettings::default()
                },
                ..IsolationSettings::default()
            },
            ..AgentDefaults::default()
        };
        self.store
            .set_setting("agent_defaults", &defaults)
            .await
            .unwrap_or_else(|e| panic!("could not save the defaults: {e}"));
    }

    fn root(&self) -> &Path {
        self.dir.path()
    }

    /// The key and the token of the agent's environment.
    fn values(&self) -> Vec<String> {
        values_of(&mark_of(self.root()))
            .into_iter()
            .map(|(_, value)| value)
            .collect()
    }

    fn key(&self) -> String {
        self.values().remove(0)
    }

    fn gh_token(&self) -> String {
        self.values().remove(1)
    }

    /// The person's home, which sbx is told.
    fn user_home_text(&self) -> String {
        self.root().join("person").display().to_string()
    }

    fn repo_text(&self) -> String {
        self.repo.path.display().to_string()
    }

    fn sandbox_name(&self, id: AgentId) -> String {
        sandbox_name(&self.paths.home, id)
    }

    fn log(&self) -> String {
        common::logs::logs().text()
    }

    /// The real git in the test repository.
    fn git(&self, args: &[&str]) -> String {
        scratch_git(&self.root().join("git-home"), &self.repo.path, args)
    }

    async fn create_worktree_agent(&self) -> Result<Agent, ServiceError> {
        self.svc
            .create_agent_with_sandbox(
                self.repo.id,
                None,
                None,
                Some(Isolation::Worktree),
                Some(SandboxChoice::DockerSandboxes),
            )
            .await
    }

    async fn create_folder_agent(&self) -> Result<Agent, ServiceError> {
        self.svc
            .create_agent_with_sandbox(
                self.plain.id,
                None,
                None,
                None,
                Some(SandboxChoice::DockerSandboxes),
            )
            .await
    }

    /// Sends `text` to the agent; the turn's end is waited for by
    /// [`Dx::until_idle`].
    async fn send(&self, id: AgentId, text: &str) -> Result<(), ServiceError> {
        let live = match self.bus.subscribe(None) {
            Ok(subscription) => subscription.live,
            Err(e) => panic!("no subscription: {e:?}"),
        };
        *self.live.lock().unwrap_or_else(PoisonError::into_inner) = Some(live);
        self.svc.send_message(id, text.to_owned()).await.map(|_| ())
    }

    /// The state the turn sent last ends in, read at the event that says so.
    async fn until_idle(&self, id: AgentId) -> AgentState {
        let taken = self
            .live
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        let mut live = taken.unwrap_or_else(|| panic!("no message was sent"));
        let ended = async {
            loop {
                match live.recv().await {
                    Ok(Event {
                        kind: EventKind::AgentUpdated(agent),
                        ..
                    }) if agent.id == id
                        && matches!(agent.state, AgentState::Done | AgentState::Dead) =>
                    {
                        return agent.state;
                    }
                    Ok(_) => {}
                    Err(e) => panic!("the bus failed: {e}"),
                }
            }
        };
        tokio::time::timeout(PATIENCE, ended)
            .await
            .unwrap_or_else(|_| panic!("the turn did not end"))
    }

    async fn close(&self, id: AgentId, discard: bool) -> Result<(), ServiceError> {
        self.svc.close_agent_with(id, discard).await
    }

    async fn is_open(&self, id: AgentId) -> bool {
        let row = self.store.get_agent(id).await;
        row.ok()
            .flatten()
            .is_some_and(|agent| agent.closed_at.is_none())
    }

    /// What the agent's conversation holds, in order, of one role.
    async fn said(&self, id: AgentId, role: Role) -> Vec<String> {
        let messages = self
            .store
            .list_messages(id, 0, 1000)
            .await
            .unwrap_or_else(|e| panic!("the messages could not be read: {e}"));
        messages
            .into_iter()
            .filter(|message| message.role == role)
            .map(|message| message.text)
            .collect()
    }

    /// The failure the last turn says, without the daemon's prefix.
    async fn failure_text(&self, id: AgentId) -> String {
        let said = self.said(id, Role::Assistant).await;
        let last = said
            .last()
            .unwrap_or_else(|| panic!("the agent said nothing"));
        match last.strip_prefix("Agent process failed: ") {
            Some(failure) => failure.to_owned(),
            None => panic!("not a failure: {last}"),
        }
    }

    /// Real git inside the agent's sandbox, through the stand-in's `exec`
    /// (which starts the sandbox when it is stopped).
    fn git_inside(&self, agent: &Agent, git: &[&str]) -> String {
        let name = self.sandbox_name(agent.id);
        let out = std::process::Command::new(self.sbx.file())
            .args(["--no-input", "exec", "-w"])
            .arg(&self.repo.path)
            .args([name.as_str(), "--", "git"])
            .args(git)
            .output()
            .unwrap_or_else(|e| panic!("the stand-in did not start: {e}"));
        assert!(
            out.status.success(),
            "git {git:?} inside failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).trim().to_owned()
    }

    /// An empty commit inside the agent's sandbox; gives its id.
    fn commit_inside(&self, agent: &Agent, message: &str) -> String {
        let mut git = IDENTITY.to_vec();
        git.extend(["commit", "--allow-empty", "-m", message]);
        self.git_inside(agent, &git);
        self.git_inside(agent, &["rev-parse", "HEAD"])
    }

    /// This computer's branch of the agent, moved on by a commit made here.
    fn move_branch_here(&self, agent: &Agent) -> String {
        let branch = agent
            .branch
            .clone()
            .unwrap_or_else(|| panic!("the agent has no branch"));
        let now = self.git(&["rev-parse", &branch]);
        let here = self.git(&[
            "commit-tree",
            "-p",
            &now,
            "-m",
            "made here",
            &format!("{now}^{{tree}}"),
        ]);
        self.git(&["update-ref", &format!("refs/heads/{branch}"), &here]);
        here
    }

    /// The words of every call of sbx but the machine's checks.
    fn life(&self) -> Vec<String> {
        self.sbx
            .calls()
            .iter()
            .filter(|call| !is_check(call))
            .map(FakeSbxCall::word)
            .collect()
    }
}

/// Whether the call is one of the tool's checks (`--version`, `diagnose`,
/// `policy ls`), which the service makes by itself.
fn is_check(call: &FakeSbxCall) -> bool {
    match call.word().as_str() {
        "--version" | "diagnose" => true,
        "policy" => call.args.get(2).map(String::as_str) == Some("ls"),
        _ => false,
    }
}

#[tokio::test]
async fn a_whole_agent_life_runs_only_the_calls_it_names() {
    let dx = Dx::new().await;
    let agent = dx
        .create_worktree_agent()
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    dx.send(agent.id, "hello")
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    dx.until_idle(agent.id).await;
    dx.close(agent.id, false)
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(
        dx.life(),
        [
            "create",
            "exec",
            "exec",
            "exec",
            "stop", // made: identity, branch, stopped
            "run",
            "secret",
            "secret",
            "exec", // a turn: start, key, GH_TOKEN, claude
            "upload-pack",
            "policy",
            "secret",
            "secret",
            "stop", // its way back
            "run",
            "upload-pack",
            "exec",
            "exec",
            "stop", // the close's question
            "rm",   // removed
        ]
    );
    for call in dx.sbx.calls() {
        // The upload-pack command is git's to start, and it is given what git
        // passes it besides: the others carry `--no-input` and sbx's own
        // variables only.
        let by_git = call.word() == "upload-pack";
        if !by_git {
            assert_eq!(call.args[0], "--no-input", "{:?}", call.args);
        }
        for name in names_of(&call) {
            assert!(
                by_git || ["PATH", "HOME", "USER", "SBX_NO_TELEMETRY"].contains(&name),
                "{name} reached {:?}",
                call.args
            );
            assert!(
                ![
                    "SSH_AUTH_SOCK",
                    "DOCKER_PASSWORD",
                    "AWS_SECRET_ACCESS_KEY",
                    "ANTHROPIC_API_KEY",
                    "GH_TOKEN"
                ]
                .contains(&name),
                "{name} reached {:?}",
                call.args
            );
        }
    }
    assert!(!dx.sbx.forbidden_ran());
    // What the program inside was given: the stand-in key, and the token's
    // placeholder, never a value.
    let inside = std::fs::read_to_string(dx.root().join("inside-env"))
        .unwrap_or_else(|e| panic!("the program recorded nothing: {e}"));
    let id12 = &agent.id.0.simple().to_string()[..12];
    assert!(
        inside.contains("ANTHROPIC_API_KEY=sk-ant-api03-smithagents-stand-in"),
        "{inside}"
    );
    assert!(inside.contains(&format!("GH_TOKEN=sa-{id12}-")), "{inside}");
    let raw = std::fs::read_to_string(dx.sbx.dir().join("calls.log"))
        .unwrap_or_else(|e| panic!("no calls.log: {e}"));
    for never in [dx.key(), dx.gh_token(), dx.user_home_text()] {
        assert!(!raw.contains(&never), "calls.log holds {never}");
    }
    let log = dx.log();
    for never in [
        dx.key(),
        dx.gh_token(),
        dx.repo_text(),
        dx.sandbox_name(agent.id),
        "abcdef...wxyz".to_owned(),
    ] {
        assert!(!log.contains(&never), "the log holds {never}");
    }
}

#[tokio::test]
async fn closing_with_undelivered_work_is_refused_until_discarded() {
    let dx = Dx::new().await;
    let agent = dx
        .create_worktree_agent()
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    dx.send(agent.id, "hello")
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    dx.until_idle(agent.id).await;
    dx.move_branch_here(&agent);
    dx.commit_inside(&agent, "one");
    let refused = dx
        .close(agent.id, false)
        .await
        .err()
        .unwrap_or_else(|| panic!("a close with undelivered work was accepted"));
    assert_eq!(
        refused.status_and_code(),
        (StatusCode::CONFLICT, "undelivered_work")
    );
    assert!(dx.is_open(agent.id).await);
    assert!(
        dx.sbx.running().is_empty(),
        "the question left the sandbox running"
    );
    let name = dx.sandbox_name(agent.id);
    dx.close(agent.id, true)
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    assert!(!dx.is_open(agent.id).await);
    assert_eq!(
        dx.sbx.calls().last().map(FakeSbxCall::word).as_deref(),
        Some("rm")
    );
    assert!(dx
        .git(&["for-each-ref", &format!("refs/sandboxes/{name}/")])
        .is_empty());
    assert!(state::read(&dx.paths, agent.id).await.is_none());
}

impl Dx {
    /// The program inside prints its result and then ignores TERM: it lingers
    /// until the sandbox is stopped.
    fn lingering_inside(&self) {
        let program = shell_script(
            &self.root().join("lingering-claude"),
            &format!(
                "cat '{}'\ntrap '' TERM\ni=0\nwhile [ \"$i\" -lt 600 ]; do\n  sleep 1\n  i=$((i + 1))\ndone",
                claude_fixture().display()
            ),
        );
        self.sbx.with_claude(&program);
    }
}

#[tokio::test]
async fn a_turn_given_up_on_ends_the_program_inside_before_the_way_back() {
    let dx = Dx::new().await;
    dx.lingering_inside();
    // The service gives up on a program that outlives its answer after this.
    dx.svc.with_exit_grace(Duration::from_millis(500));
    let agent = dx
        .create_worktree_agent()
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    dx.send(agent.id, "hello")
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(dx.until_idle(agent.id).await, AgentState::Done);
    let calls = dx.sbx.calls();
    let at = calls
        .iter()
        .position(|c| c.word() == "exec" && c.args.contains(&"-i".to_owned()))
        .unwrap_or_else(|| panic!("the program never ran"));
    let words: Vec<String> = calls[at + 1..].iter().map(FakeSbxCall::word).collect();
    assert_eq!(words[..3], ["stop", "run", "upload-pack"], "{words:?}");
    let run = dx
        .sbx
        .calls_named("run")
        .pop()
        .unwrap_or_else(|| panic!("no run"));
    assert!(
        !run.inner_alive,
        "the program inside still ran when the sandbox was started again"
    );
}

#[tokio::test]
async fn sbx_s_error_is_the_turn_s_failure_and_a_missing_claude_says_so() {
    let dx = Dx::new().await;
    let agent = dx
        .create_worktree_agent()
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    dx.sbx.set("exec-exit", "1");
    dx.sbx
        .set("exec-err", "error: the sandbox lost its connection\n");
    dx.send(agent.id, "hello")
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(dx.until_idle(agent.id).await, AgentState::Dead);
    let failure = dx.failure_text(agent.id).await;
    assert!(
        failure.starts_with("claude exited with ")
            && failure.ends_with(
                "Docker Sandboxes could not run the agent: the sandbox lost its connection."
            ),
        "{failure}"
    );
    dx.sbx.set("exec-exit", "127");
    dx.sbx.set("exec-err", "");
    dx.send(agent.id, "again")
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(dx.until_idle(agent.id).await, AgentState::Dead);
    let failure = dx.failure_text(agent.id).await;
    assert!(failure.ends_with(NO_CLAUDE), "{failure}");
}

/// The calls of the stand-in from `from` on that remove a secret.
fn secret_removals_since(dx: &Dx, from: usize) -> usize {
    dx.sbx.calls()[from..]
        .iter()
        .filter(|call| call.word() == "secret" && call.args.iter().any(|a| a == "rm"))
        .count()
}

#[tokio::test]
async fn a_retry_due_during_the_next_turn_takes_neither_its_secrets_nor_its_sandbox() {
    // The retry of the first turn is due 1.5 s after its end; the second
    // turn is begun at once and lasts 4 s.
    let dx = Dx::tuned(|config| config.clean_again_after = Duration::from_millis(1500)).await;
    let agent = dx
        .create_worktree_agent()
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    // The first turn's last stop is refused, so its clearing up is asked for
    // again.
    dx.sbx.set("stop-exit", "1");
    dx.send(agent.id, "one")
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(dx.until_idle(agent.id).await, AgentState::Done);
    dx.sbx.set("stop-exit", "");
    let control = dx.root().join("inside-control");
    std::fs::create_dir_all(&control).unwrap_or_else(|e| panic!("{e}"));
    std::fs::write(control.join("sleep"), "4").unwrap_or_else(|e| panic!("{e}"));
    let before = dx.sbx.calls().len();
    dx.send(agent.id, "two")
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(dx.until_idle(agent.id).await, AgentState::Done);
    // The second turn took its key and its placeholder away once, and
    // stopped its sandbox once: nothing came from the first turn's retry.
    let words: Vec<String> = dx.sbx.calls()[before..]
        .iter()
        .map(FakeSbxCall::word)
        .collect();
    assert_eq!(
        words.iter().filter(|w| *w == "stop").count(),
        1,
        "{words:?}"
    );
    assert_eq!(secret_removals_since(&dx, before), 2, "{words:?}");
}

// A turn's last stop is refused, so a retry is asked for. The next turn is
// refused for the repository's lock, which another agent's work holds, after
// `repo_wait`: it ran nothing, so its own steps stop nothing, and it holds the
// agent for the whole wait, longer than the retry's first two tries. The retry
// keeps trying until the turn has let the agent go, and then stops the
// sandbox. A clearing up's bound is tuned below `repo_wait`, so the sum the
// retry keeps trying for (2 s and one wait) is mostly the turn's wait: a
// turn that held the agent past it would fail the test.
#[tokio::test]
async fn a_retry_made_while_a_turn_waits_for_the_repository_s_lock_stops_the_sandbox_after_it() {
    let dx = Dx::tuned(|config| {
        config.repo_wait = Duration::from_secs(3);
        config.clean_again_for = Duration::from_secs(1);
        config.clean_again_after = Duration::from_millis(300);
    })
    .await;
    let agent = dx
        .create_worktree_agent()
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    dx.sbx.set("stop-exit", "1");
    dx.send(agent.id, "one")
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(dx.until_idle(agent.id).await, AgentState::Done);
    dx.sbx.set("stop-exit", "");
    let calls_since = |word: &str, from: usize| {
        dx.sbx.calls()[from..]
            .iter()
            .filter(|call| call.word() == word)
            .count()
    };
    let stops_since = |from: usize| calls_since("stop", from);
    let before = dx.sbx.calls().len();
    let held = dx.locks.lock(&dx.repo.path).await;
    // The turn is refused after its wait for the lock, and has run nothing.
    let refused = dx.send(agent.id, "two").await;
    assert!(refused.is_err(), "the turn was not refused");
    assert_eq!(
        stops_since(before),
        0,
        "a refused turn or a retry stopped it"
    );
    assert_eq!(calls_since("run", before), 0, "the refused turn ran");
    // The lock let go, the retry's stop follows.
    drop(held);
    let stopped = tokio::time::timeout(Duration::from_secs(10), async {
        while stops_since(before) == 0 {
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await;
    assert!(
        stopped.is_ok(),
        "the retry never stopped the sandbox: {:?}",
        dx.sbx.calls()[before..]
            .iter()
            .map(FakeSbxCall::word)
            .collect::<Vec<_>>()
    );
}

// Two turns end with their last stop refused, so two retries are asked for.
// Another agent's work then holds the repository's lock. The first retry takes
// the agent and waits out the lock for its whole bound (`clean_again_for`);
// the second retry's first try finds it, and a turn sent as it lets go is
// refused after the whole `repo_wait` for the same lock. The second retry
// keeps trying through both holds, and stops the sandbox once the lock is
// let go.
//
// With a wait of 2 s, `repo_wait` and `clean_again_for` 4 s each, t0 the
// first turn's end and d the second turn's length (about a second, sent 0.2 s
// after t0): the first retry takes the agent at 2 s and lets it go at 6 s; the
// second retry's tries are at d + 2 s, d + 4 s and so on, and its first finds
// the first retry; the third turn is sent as the first retry lets go and is
// refused at 10 s; a retry that gave up at the larger of the two holds (its
// deadline d + 2 + 4 + 2 s, so its try at d + 8 s) did so with about a second
// to spare before that, and one that keeps on (deadline d + 2 + 8 + 2 s) takes
// the agent at its try at d + 10 s. The test says so itself when the second
// turn was not over before the first retry's try, or the third turn met no
// clearing up: it did not run the sequence it describes.
#[tokio::test]
async fn a_retry_that_meets_a_clearing_up_and_then_a_turn_waiting_for_the_lock_stops_the_sandbox() {
    let wait = Duration::from_secs(2);
    let dx = Dx::tuned(|config| {
        config.clean_again_after = wait;
        config.repo_wait = Duration::from_secs(4);
        config.clean_again_for = Duration::from_secs(4);
    })
    .await;
    let agent = dx
        .create_worktree_agent()
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    dx.sbx.set("stop-exit", "1");
    dx.send(agent.id, "one")
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(dx.until_idle(agent.id).await, AgentState::Done);
    let first_end = tokio::time::Instant::now();
    tokio::time::sleep(Duration::from_millis(200)).await;
    dx.send(agent.id, "two")
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(dx.until_idle(agent.id).await, AgentState::Done);
    assert!(
        tokio::time::Instant::now() < first_end + wait,
        "the second turn ended after the first retry's try: the sequence this test describes did not run"
    );
    dx.sbx.set("stop-exit", "");
    let held = dx.locks.lock(&dx.repo.path).await;
    let before = dx.sbx.calls().len();
    let words_since = |from: usize| -> Vec<String> {
        dx.sbx.calls()[from..]
            .iter()
            .map(FakeSbxCall::word)
            .collect()
    };
    // The first retry takes the agent at one wait after the first turn's end;
    // the third turn is sent as it lets the agent go (a message sent while it
    // holds it is refused as a clearing up), and is refused for the lock after
    // its whole wait.
    tokio::time::sleep_until(first_end + wait + Duration::from_millis(300)).await;
    let mut cleared_up = 0;
    let refused = loop {
        match dx.send(agent.id, "three").await {
            Err(e) if e.to_string().contains("being cleared up") => {
                cleared_up += 1;
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            other => break other,
        }
    };
    assert!(
        cleared_up > 0,
        "the third turn met no clearing up: the first retry had not taken the agent, so the sequence this test describes did not run"
    );
    assert!(refused.is_err(), "the third turn was not refused");
    let words = words_since(before);
    assert!(
        !words.iter().any(|w| w == "stop" || w == "run"),
        "a stop or a run came while the lock was held: {words:?}"
    );
    drop(held);
    let stopped = tokio::time::timeout(Duration::from_secs(5), async {
        while !words_since(before).iter().any(|w| w == "stop") {
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await;
    assert!(
        stopped.is_ok(),
        "the retry never stopped the sandbox: {:?}",
        words_since(before)
    );
}

#[tokio::test]
async fn a_start_refused_for_its_key_has_sbx_stop_using_what_it_may_hold_and_stops_the_sandbox() {
    let dx = Dx::new().await;
    let agent = dx
        .create_worktree_agent()
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    dx.sbx.set("secret-set-exit", "1");
    // sbx may have stored the key though it answered with an error.
    let name = dx.sandbox_name(agent.id);
    let held = dx.sbx.dir().join("secrets").join(&name);
    std::fs::create_dir_all(&held).unwrap_or_else(|e| panic!("no folder: {e}"));
    std::fs::write(held.join("anthropic"), "set\n").unwrap_or_else(|e| panic!("no key: {e}"));
    assert!(dx.sbx.key_in_use(&name));
    let before = dx.sbx.calls().len();
    let refused = dx.send(agent.id, "one").await;
    assert!(refused.is_err(), "the turn was not refused");
    assert!(
        !dx.sbx.key_in_use(&name),
        "the key that sbx may hold is in use"
    );
    let words: Vec<String> = dx.sbx.calls()[before..]
        .iter()
        .map(FakeSbxCall::word)
        .collect();
    assert_eq!(
        secret_removals_since(&dx, before),
        1,
        "the key that sbx may hold was not removed: {words:?}"
    );
    assert_eq!(words.last().map(String::as_str), Some("stop"), "{words:?}");
    let file = state::read(&dx.paths, agent.id)
        .await
        .unwrap_or_else(|| panic!("no file"));
    assert!(!file.secrets_held, "the file still says a secret is held");
}

/// The custom secrets sbx holds of the agent's sandbox.
fn custom_secrets(dx: &Dx, agent: &Agent) -> Vec<String> {
    dx.sbx
        .secrets_of(&dx.sandbox_name(agent.id))
        .into_iter()
        .filter(|secret| secret.starts_with("custom/"))
        .collect()
}

#[tokio::test]
async fn a_turn_takes_away_the_secrets_an_earlier_turn_left_held() {
    let dx = Dx::new().await;
    let agent = dx
        .create_worktree_agent()
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    // The first turn's removal is refused: its placeholder stays held.
    dx.sbx.set("secret-rm-exit", "1");
    dx.send(agent.id, "one")
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(dx.until_idle(agent.id).await, AgentState::Done);
    assert_eq!(custom_secrets(&dx, &agent).len(), 1);
    dx.sbx.set("secret-rm-exit", "");
    dx.send(agent.id, "two")
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(dx.until_idle(agent.id).await, AgentState::Done);
    assert_eq!(
        custom_secrets(&dx, &agent),
        Vec::<String>::new(),
        "an earlier turn's placeholder was never removed"
    );
    let file = state::read(&dx.paths, agent.id)
        .await
        .unwrap_or_else(|| panic!("no file"));
    assert!(file.placeholders.is_empty() && !file.secrets_held);
}

#[tokio::test]
async fn placeholders_not_confirmed_removed_stay_in_the_file_beside_the_new_ones() {
    let dx = Dx::new().await;
    let agent = dx
        .create_worktree_agent()
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    // Every removal is refused through two turns.
    dx.sbx.set("secret-rm-exit", "1");
    for text in ["one", "two"] {
        dx.send(agent.id, text)
            .await
            .unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(dx.until_idle(agent.id).await, AgentState::Done);
    }
    let file = state::read(&dx.paths, agent.id)
        .await
        .unwrap_or_else(|| panic!("no file"));
    assert_eq!(file.placeholders.len(), 2, "{:?}", file.placeholders.len());
    assert!(file.secrets_held);
    assert_eq!(custom_secrets(&dx, &agent).len(), 2);
    // Once removals are answered, all of them go.
    dx.sbx.set("secret-rm-exit", "");
    dx.send(agent.id, "three")
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(dx.until_idle(agent.id).await, AgentState::Done);
    assert_eq!(custom_secrets(&dx, &agent), Vec::<String>::new());
    let file = state::read(&dx.paths, agent.id)
        .await
        .unwrap_or_else(|| panic!("no file"));
    assert!(file.placeholders.is_empty() && !file.secrets_held);
}

#[tokio::test]
async fn the_turn_s_record_is_kept_as_the_rise_since_the_last_turn() {
    let dx = Dx::new().await;
    let agent = dx
        .create_worktree_agent()
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    let log = |anthropic: u64, registry: Option<u64>| {
        let entry = |host: &str, count: u64| {
            format!(
                r#"{{"sandbox_id":"x","host":"{host}","proxy_type":"forward","count":{count},"first_seen":"t","last_seen":"t"}}"#
            )
        };
        let mut allowed = vec![entry("api.anthropic.com", anthropic)];
        allowed.extend(registry.map(|count| entry("registry.npmjs.org", count)));
        format!(r#"{{"allowed":[{}],"blocked":[]}}"#, allowed.join(","))
    };
    dx.sbx.set("policy-log", &log(10, None));
    dx.send(agent.id, "one")
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    dx.until_idle(agent.id).await;
    dx.sbx.set("policy-log", &log(14, Some(3)));
    dx.send(agent.id, "two")
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    dx.until_idle(agent.id).await;
    let rows = dx
        .store
        .sandbox_records(agent.id, None, 10)
        .await
        .unwrap_or_else(|e| panic!("no records: {e}"));
    assert_eq!(rows.len(), 2);
    // Newest first: the second turn's entries are the rises, the first's are
    // the totals.
    let mut entries_of = Vec::new();
    for row in &rows {
        let record = dx
            .store
            .sandbox_record(agent.id, row.id)
            .await
            .unwrap_or_else(|e| panic!("no record: {e}"))
            .unwrap_or_else(|| panic!("the record is gone"));
        let seen: Vec<(String, u64)> = record
            .entries
            .iter()
            .map(|entry| {
                (
                    entry["host"].as_str().unwrap_or_default().to_owned(),
                    entry["count"].as_u64().unwrap_or_default(),
                )
            })
            .collect();
        entries_of.push(seen);
    }
    assert_eq!(
        entries_of[0],
        [
            ("api.anthropic.com".to_owned(), 4),
            ("registry.npmjs.org".to_owned(), 3)
        ]
    );
    assert_eq!(entries_of[1], [("api.anthropic.com".to_owned(), 10)]);
    assert_eq!(rows[0].summary.counts["hosts"]["allowed"], 2);
    assert_eq!(rows[1].summary.counts["hosts"]["allowed"], 1);
}

#[tokio::test]
async fn a_branch_moved_here_is_said_in_the_conversation() {
    let dx = Dx::new().await;
    let agent = dx
        .create_worktree_agent()
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    let branch = agent
        .branch
        .clone()
        .unwrap_or_else(|| panic!("the agent has no branch"));
    dx.send(agent.id, "one")
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    dx.until_idle(agent.id).await;
    assert!(
        dx.said(agent.id, Role::Tool).await.is_empty(),
        "a turn that moved nothing said something"
    );
    // The branch moves here, and the sandbox commits on: not put on it.
    dx.move_branch_here(&agent);
    dx.commit_inside(&agent, "one");
    dx.send(agent.id, "two")
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    dx.until_idle(agent.id).await;
    let said = dx.said(agent.id, Role::Tool).await;
    let name = dx.sandbox_name(agent.id);
    assert_eq!(said, [said_left(&branch, &name)]);
    assert!(said[0].contains(&format!("refs/sandboxes/{name}/{branch}")));
}

#[tokio::test]
async fn a_refused_key_refuses_the_turn_and_stops_the_sandbox() {
    let dx = Dx::new().await;
    let agent = dx
        .create_worktree_agent()
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    dx.sbx.set("secret-set-exit", "1");
    let refused = dx
        .send(agent.id, "hello")
        .await
        .err()
        .unwrap_or_else(|| panic!("a turn with a refused key was accepted"));
    assert_eq!(
        refused.status_and_code(),
        (StatusCode::BAD_GATEWAY, "sandbox_setup_failed")
    );
    assert!(
        refused
            .to_string()
            .starts_with("Docker Sandboxes could not give this agent's sandbox its key"),
        "{refused}"
    );
    assert!(dx.sbx.running().is_empty(), "the sandbox was left running");
    assert!(
        dx.sbx
            .calls_named("exec")
            .iter()
            .all(|call| !call.args.contains(&"-i".to_owned())),
        "the program was started"
    );
}

#[tokio::test]
async fn a_folder_agent_works_in_its_folder() {
    let dx = Dx::new().await;
    let agent = dx
        .create_folder_agent()
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    dx.send(agent.id, "hello")
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(dx.until_idle(agent.id).await, AgentState::Done);
    // The folder is the host's: a commit made inside is here at once.
    let name = dx.sandbox_name(agent.id);
    let folder = dx.plain.path.clone();
    let inside = |git: &[&str]| {
        let out = std::process::Command::new(dx.sbx.file())
            .args(["--no-input", "exec", "-w"])
            .arg(&folder)
            .args([name.as_str(), "--", "git"])
            .args(git)
            .output()
            .unwrap_or_else(|e| panic!("the stand-in did not start: {e}"));
        assert!(
            out.status.success(),
            "git {git:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    };
    inside(&["init", "-b", "main"]);
    let mut commit = IDENTITY.to_vec();
    commit.extend(["commit", "--allow-empty", "-m", "inside"]);
    inside(&commit);
    let here = scratch_git(
        &dx.root().join("git-home"),
        &folder,
        &["log", "--format=%s"],
    );
    assert_eq!(here, "inside");
    assert!(dx.sbx.calls_named("upload-pack").is_empty());
    let before = dx.sbx.calls().len();
    dx.close(agent.id, false)
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    let after: Vec<String> = dx.sbx.calls()[before..]
        .iter()
        .map(FakeSbxCall::word)
        .collect();
    assert_eq!(after, ["rm"], "the close asked the sandbox something");
}

fn a_dir() -> tempfile::TempDir {
    tempfile::Builder::new()
        .tempdir_in(env!("CARGO_TARGET_TMPDIR"))
        .unwrap_or_else(|e| panic!("no temporary folder: {e}"))
}

/// A plugin manager over the embedded plugins alone (the real Docker
/// Sandboxes manifest among them), its finder reading `bin`, which may hold a
/// stand-in `sbx`; given the adapters' words.
async fn a_manager_with_embedded_plugins(
    bin: PathBuf,
    adapters: Vec<AdapterWords>,
) -> PluginManager {
    let config = ManagerConfig {
        isolation_adapters: adapters,
        commands: CommandFinder::new(vec![bin]),
        ..ManagerConfig::default()
    };
    let store = Store::open_in_memory()
        .await
        .unwrap_or_else(|e| panic!("no store: {e}"));
    PluginManager::start(
        store,
        EventBus::new(256),
        Arc::new(StaticSecrets(Default::default())),
        embedded_plugins(),
        config,
    )
    .await
    .unwrap_or_else(|e| panic!("the manager did not start: {e}"))
}

/// Docker Sandboxes' adapter words, as the daemon's adapter gives them. The
/// adapter is never called here.
fn docker_sandboxes_adapters() -> Vec<AdapterWords> {
    let dir = a_dir();
    let config = test_config(
        &Paths {
            home: dir.path().join("home"),
        },
        Vec::new(),
        Arc::new(ScriptedProbe::plenty()),
        Some(2),
    );
    SandboxAdapters::default()
        .with(
            SandboxKind::DockerSandboxes,
            Arc::new(DockerSandboxes::new(config, RepoLocks::new())),
        )
        .words()
}

#[tokio::test]
async fn the_plugin_manager_never_runs_sbx() {
    let dir = a_dir();
    let fake = FakeSbx::new(dir.path());
    let plugins =
        a_manager_with_embedded_plugins(dir.path().join("bin"), docker_sandboxes_adapters()).await;
    let state = plugins
        .command_state(DOCKER_SANDBOXES_PLUGIN_ID, "sbx")
        .await
        .unwrap_or_else(|e| panic!("the state was refused: {e}"));
    assert_eq!(
        state,
        CommandState::UnknownVersion {
            path: fake.file().to_path_buf()
        }
    );
    let checked = plugins
        .checked_commands(DOCKER_SANDBOXES_PLUGIN_ID, Duration::ZERO)
        .await
        .unwrap_or_else(|e| panic!("the check was refused: {e}"));
    assert!(
        matches!(
            checked.states.as_slice(),
            [(name, CommandState::UnknownVersion { .. })] if name == "sbx"
        ),
        "{:?}",
        checked.states
    );
    assert!(fake.calls().is_empty(), "the plugin manager ran sbx");
}
