//! Docker Sandboxes' adapter: its environment, its runner and its check,
//! against the stand-in `fake-sbx`. No real `sbx`, `docker` or `box` is ever
//! run.
#![cfg(unix)]

mod common;

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use smithagents_core::agent::{AgentProgram, Isolation};
use smithagents_core::ids::AgentId;
use smithagents_core::limits::MemoryReading;
use smithagents_core::sandbox::{AgentSandbox, RouteHeader, SandboxKind, SandboxState};
use smithagents_server::engine::container::{DEFAULT_EMAIL, DEFAULT_NAME};
use smithagents_server::limits::{MachineProbe, ScriptedProbe};
use smithagents_server::paths::Paths;
use smithagents_server::repo_lock::RepoLocks;
use smithagents_server::sandbox::docker_sandboxes::check::check_sbx;
use smithagents_server::sandbox::docker_sandboxes::create::{
    create_args, git_args, ls_args, make_sandbox, remove_sandbox, rm_args, sandbox_size,
    start_args, stop_args, SandboxSize,
};
use smithagents_server::sandbox::docker_sandboxes::env::{SbxConfig, SbxEnv};
use smithagents_server::sandbox::docker_sandboxes::name::sandbox_name;
use smithagents_server::sandbox::docker_sandboxes::record::{policy_log_args, read_totals};
use smithagents_server::sandbox::docker_sandboxes::runner::{
    args, call_sbx, SbxCall, SbxCallError, SbxOut, Wiped, SBX_CALL_FOR, SBX_CREATE_FOR,
};
use smithagents_server::sandbox::docker_sandboxes::state::{self, AgentFile};
use smithagents_server::sandbox::docker_sandboxes::turn::{
    exec_args, give_key, set_custom, start_sandbox,
};
use smithagents_server::sandbox::routes::{InjectRoute, SBX_ENV_ALLOWLIST, SBX_LINUX_ENV};
use smithagents_server::sandbox::{SandboxCode, SandboxedAgent};
use smithagents_test_support::{FakeSbx, FakeSbxCall};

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
        ]
        .map(|(n, v)| (OsString::from(n), OsString::from(v)));
        let paths = Paths { home };
        let config = SbxConfig {
            paths: paths.clone(),
            env: SbxEnv::from_snapshot(snapshot, false),
            probe,
            cpus,
            repo_wait: Duration::from_millis(300),
        };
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

/// Whether `pid` still runs: a process that ended and is not yet reaped does
/// not count.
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
async fn a_failed_switch_removes_the_sandbox() {
    let t = T::with_repo();
    t.sbx.set("exec-git-exit", "1");
    let agent = t.worktree_agent();
    let refused = make_sandbox(t.sbx.file(), &t.config, &t.locks, &agent)
        .await
        .err()
        .unwrap_or_else(|| panic!("a failed switch was accepted"));
    assert_eq!(refused.code, SandboxCode::SetupFailed);
    assert_eq!(
        refused.sentence,
        "Docker Sandboxes could not set up this agent: its branch could not be made in its sandbox."
    );
    let name = sandbox_name(&t.paths.home, agent.id);
    assert_eq!(
        t.sbx.calls().pop().map(|call| call.args),
        Some(rm_args(&name))
    );
    assert!(
        t.sbx.calls_named("stop").is_empty(),
        "a stop was made: rm ends the sandbox itself"
    );
    assert!(state::read(&t.paths, agent.id).await.is_none());
    assert!(!t.sbx.clone_of(&name).exists(), "the sandbox's clone stays");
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
    t.sbx.set("exec-git-exit", "1");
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
