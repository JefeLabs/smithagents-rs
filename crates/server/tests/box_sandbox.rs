//! Strands Box's adapter: its environment, its runner and its check, against
//! the stand-in `fake-box`. No real `box` is ever run.
#![cfg(unix)]

mod common;

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use semver::Version;
use smithagents_core::agent::{
    AddSourceControl, Agent, AgentProgram, AgentState, Isolation, Repo, Role,
};
use smithagents_core::event::{Event, EventKind};
use smithagents_core::ids::AgentId;
use smithagents_core::intent::{AgentDefaults, IsolationSettings};
use smithagents_core::sandbox::{
    AgentSandbox, BoxPolicy, RouteHeader, RouteKind, SandboxChoice, SandboxKind, SandboxSettings,
    SandboxState, SecretRoute,
};
use smithagents_plugin_host::{
    CommandFinder, CommandOverride, CommandState, OverrideTo, Secret, StaticSecrets,
};
use smithagents_plugin_protocol::Manifest;
use smithagents_server::events::{DeltaHub, EventBus};
use smithagents_server::harness::claude::ClaudeCodeHarness;
use smithagents_server::harness::programs::Programs;
use smithagents_server::harness::{Harness, TurnPlace, TurnRequest};
use smithagents_server::paths::Paths;
use smithagents_server::plugins::{
    embedded_plugins, LoadedPlugin, ManagerConfig, Origin, PluginBackend, PluginManager,
    STRANDS_BOX_PLUGIN_ID,
};
use smithagents_server::programs::ProgramService;
use smithagents_server::repo_coord::RepoCoordinator;
use smithagents_server::sandbox::fake::FakeSandbox;
use smithagents_server::sandbox::machine::Machine;
use smithagents_server::sandbox::service::{SandboxConfig, SandboxService};
use smithagents_server::sandbox::strands_box::StrandsBox;
use smithagents_server::sandbox::{SandboxAdapters, SANDBOX_STOP_GRACE};
use smithagents_server::secrets::{AgentEnvSource, GitCredential};
use smithagents_server::service::{AgentService, AgentServiceConfig, ServiceError};
use smithagents_server::sign_ins::turn::TurnSignal;
use smithagents_server::store::Store;
use smithagents_server::tasks::TaskScope;
use tokio::sync::broadcast;

use common::sandbox::STRANDS_BOX_MANIFEST;
use smithagents_server::sandbox::routes::{InjectRoute, RouteTable};
use smithagents_server::sandbox::strands_box::check::check_box;
use smithagents_server::sandbox::strands_box::env::{BoxConfig, BoxEnv};
use smithagents_server::sandbox::strands_box::grant::grant_of;
use smithagents_server::sandbox::strands_box::history::{
    after_box_turn, clean_box, clean_box_again, CleanEnd, CLEAN_AGAIN_AFTER,
};
use smithagents_server::sandbox::strands_box::profile::{
    create_args, create_profile, delete_args, delete_profile, profile_name,
};
use smithagents_server::sandbox::strands_box::rewrite::prepare_turn;
use smithagents_server::sandbox::strands_box::runner::{
    call_box, BoxCall, BoxCallError, BOX_CALL_FOR,
};
use smithagents_server::sandbox::strands_box::sweep::{
    clean_all_args, clean_profile_args, sweep_box,
};
use smithagents_server::sandbox::strands_box::turn::BoxSorter;
use smithagents_server::sandbox::{
    AdapterWords, MadeWith, SandboxAdapter, SandboxCode, SandboxRun, SandboxedAgent, StderrLine,
    StderrSorter, ToolRecord,
};
use smithagents_server::secrets::AgentEnv;
use smithagents_test_support::{
    claude_fixture, fake_claude, git, init_repo, shell_script, FakeBox, FakeBoxCall,
};

/// Box 0.3.3's host: what the sandbox service's machine reads.
const UBUNTU_24_04: &str = "NAME=\"Ubuntu\"\nVERSION_ID=\"24.04\"\nID=ubuntu\n";

/// How long a test waits for what it is about to happen; reaching it means
/// the thing did not happen.
const PATIENCE: Duration = Duration::from_secs(60);

fn a_dir() -> tempfile::TempDir {
    tempfile::Builder::new()
        .tempdir_in(env!("CARGO_TARGET_TMPDIR"))
        .unwrap_or_else(|e| panic!("no temporary folder: {e}"))
}

fn snapshot(pairs: &[(&str, &str)]) -> Vec<(OsString, OsString)> {
    pairs
        .iter()
        .map(|(name, value)| (OsString::from(name), OsString::from(value)))
        .collect()
}

/// The names a call was given, less what a shell sets itself.
fn names_of(call: &FakeBoxCall) -> Vec<&str> {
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

async fn until_gone(pid: &str) {
    let start = Instant::now();
    while is_running(pid) {
        assert!(start.elapsed() < PATIENCE, "{pid} still runs");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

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

fn a_call(dir: &Path, args: &[&str], timeout: Duration) -> BoxCall {
    BoxCall {
        args: args.iter().map(|a| (*a).to_owned()).collect(),
        cwd: dir.to_path_buf(),
        env: snapshot(&[("PATH", "/usr/bin:/bin")]),
        timeout,
        max_out: 4096,
    }
}

#[tokio::test]
async fn every_box_call_carries_box_s_environment_only() {
    let dir = a_dir();
    let fake = FakeBox::new(dir.path());
    let config = BoxConfig {
        home: dir.path().join("home"),
        user_home: Some("/path/to/person".into()),
        env: snapshot(&[
            ("PATH", "/usr/bin:/bin"),
            ("USER", "someone"),
            ("LANG", "C"),
            ("HOME", "/path/to/person"),
            ("SSH_AUTH_SOCK", "/path/to/agent.sock"),
            ("AWS_SECRET_ACCESS_KEY", "aws-5ecret"),
            ("SMITHAGENTS_NO_SANDBOX_LOOKUP", "1"),
            ("DOCKER_HOST", "unix:///path/to/docker.sock"),
            ("RUSTUP_HOME", "/path/to/rustup"),
        ]),
    };
    let env = BoxEnv::new(&config, |_| false);
    let answer = check_box(fake.file(), &env, &config).await;
    assert_eq!(
        (answer.state, answer.version.as_deref()),
        (SandboxState::Ready, Some("0.3.3"))
    );
    let calls = fake.calls();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].args, ["--version"]);
    assert_eq!(
        names_of(&calls[0]),
        [
            "BOX_HOME",
            "BOX_TELEMETRY",
            "DO_NOT_TRACK",
            "HOME",
            "LANG",
            "NO_COLOR",
            "PATH",
            "RUSTUP_HOME",
            "USER"
        ]
    );
    let set = &calls[0].set;
    assert_eq!(
        (set["BOX_TELEMETRY"].as_str(), set["DO_NOT_TRACK"].as_str()),
        ("0", "1")
    );
    assert_eq!(PathBuf::from(&set["HOME"]), config.home.join("box/home"));
    assert_eq!(PathBuf::from(&set["BOX_HOME"]), config.home.join("box"));
    assert_eq!(set["RUSTUP_HOME"], "/path/to/rustup");
}

#[tokio::test]
async fn box_s_own_names_win_over_what_it_is_given() {
    let dir = a_dir();
    let fake = FakeBox::new(dir.path());
    let config = BoxConfig {
        home: dir.path().join("home"),
        user_home: None,
        env: snapshot(&[("PATH", "/usr/bin:/bin")]),
    };
    let env = BoxEnv::new(&config, |_| false);
    // Straight to `with`, never through `route_table`, which would hide the order.
    let given = env.with(snapshot(&[
        ("BOX_TELEMETRY", "1"),
        ("BOX_HOME", "/path/to/elsewhere"),
        ("DO_NOT_TRACK", "0"),
        ("PATH", "/path/to/elsewhere/bin"),
        ("LOG_LEVEL", "debug"),
    ]));
    let call = BoxCall {
        args: vec!["--version".into()],
        cwd: dir.path().to_path_buf(),
        env: given,
        timeout: BOX_CALL_FOR,
        max_out: 4096,
    };
    assert!(call_box(fake.file(), call).await.is_ok());
    let calls = fake.calls();
    let set = &calls[0].set;
    assert_eq!(
        (set["BOX_TELEMETRY"].as_str(), set["DO_NOT_TRACK"].as_str()),
        ("0", "1")
    );
    assert_eq!(PathBuf::from(&set["BOX_HOME"]), config.home.join("box"));
    assert!(
        names_of(&calls[0]).contains(&"LOG_LEVEL"),
        "a name box does not set was dropped"
    );
}

#[tokio::test]
async fn a_version_box_does_not_say_is_unknown() {
    let dir = a_dir();
    let fake = FakeBox::new(dir.path());
    fake.set("version", "strands box, a build of the day");
    let config = BoxConfig {
        home: dir.path().join("home"),
        user_home: None,
        env: snapshot(&[("PATH", "/usr/bin:/bin")]),
    };
    let answer = check_box(fake.file(), &BoxEnv::new(&config, |_| false), &config).await;
    assert_eq!(
        (answer.state, answer.version),
        (SandboxState::Unknown, None)
    );
}

#[tokio::test]
async fn a_call_that_outlasts_its_time_is_cut_and_its_group_ends() {
    let dir = a_dir();
    let fake = FakeBox::new(dir.path());
    fake.set("hang", "--version");
    let call = a_call(dir.path(), &["--version"], Duration::from_secs(2));
    let file = fake.file().to_path_buf();
    let running = tokio::spawn(async move { call_box(&file, call).await });
    // The pids are read once box has written them, however slow its start.
    until_file(&fake.dir().join("hang.pid")).await;
    let (leader, child) = (fake.pid_of("hang.pid"), fake.pid_of("hang.child.pid"));
    let answer = running
        .await
        .unwrap_or_else(|e| panic!("the call's task failed: {e}"));
    assert_eq!(answer.map(|_| ()), Err(BoxCallError::TimedOut));
    until_gone(&leader).await;
    until_gone(&child).await;
}

/// `answer` bounds a check by dropping its future before the call's own time
/// is up: the group has to end with the future, `sleep` and all.
#[tokio::test]
async fn a_dropped_call_ends_box_s_whole_group() {
    let dir = a_dir();
    let fake = FakeBox::new(dir.path());
    fake.set("hang", "--version");
    let call = a_call(dir.path(), &["--version"], Duration::from_secs(60));
    let running = call_box(fake.file(), call);
    let pid_file = fake.dir().join("hang.pid");
    let started = until_file(&pid_file);
    // The future is given up once box has written its pids, not before.
    tokio::select! {
        done = running => panic!("the call ended by itself: {:?}", done.map(|_| ())),
        () = started => {}
    }
    let (leader, child) = (fake.pid_of("hang.pid"), fake.pid_of("hang.child.pid"));
    until_gone(&leader).await;
    until_gone(&child).await;
}

/// A stand-in box, its config over `dir/home` and its environment.
fn a_box() -> (tempfile::TempDir, FakeBox, BoxConfig, BoxEnv) {
    let dir = a_dir();
    let (fake, config, env) = a_box_in(dir.path());
    (dir, fake, config, env)
}

/// [`a_box`] over a folder the caller holds.
fn a_box_in(dir: &Path) -> (FakeBox, BoxConfig, BoxEnv) {
    let fake = FakeBox::new(dir);
    let config = BoxConfig {
        home: dir.join("home"),
        user_home: None,
        env: snapshot(&[("PATH", "/usr/bin:/bin")]),
    };
    let env = BoxEnv::new(&config, |_| false);
    (fake, config, env)
}

/// An agent in `dir/work` whose program is a file with an ELF header that
/// nothing runs.
fn an_agent(dir: &Path, isolation: Isolation) -> SandboxedAgent {
    let (folder, repository) = (dir.join("work"), dir.join("repository"));
    for made in [&folder, &repository] {
        std::fs::create_dir_all(made)
            .unwrap_or_else(|e| panic!("could not make {}: {e}", made.display()));
    }
    let program = dir.join("claude");
    let mut head = b"\x7fELF".to_vec();
    head.resize(64, 0);
    std::fs::write(&program, head)
        .unwrap_or_else(|e| panic!("could not write {}: {e}", program.display()));
    SandboxedAgent {
        id: AgentId::new(),
        kind: SandboxKind::StrandsBox,
        sandbox: AgentSandbox {
            provider: SandboxKind::StrandsBox,
            policy: Some(BoxPolicy::Scoped),
        },
        isolation,
        program: AgentProgram::ClaudeCode,
        folder,
        repository,
        branch: None,
        tool: PathBuf::from("/path/to/box"),
        fixed_env: vec![
            ("BOX_TELEMETRY".to_owned(), "0".to_owned()),
            ("DO_NOT_TRACK".to_owned(), "1".to_owned()),
        ],
        made_with: Some(MadeWith {
            program_file: Some(program),
            program_version: Some(Version::new(2, 1, 339)),
            tools: vec!["git".to_owned()],
            sign_in: vec!["ANTHROPIC_API_KEY".to_owned()],
        }),
    }
}

#[tokio::test]
async fn a_profile_is_made_in_the_daemon_s_box_home_with_every_import_off() {
    let (dir, fake, config, env) = a_box();
    let agent = an_agent(dir.path(), Isolation::Folder);
    create_profile(fake.file(), &env, &config, &agent)
        .await
        .unwrap_or_else(|r| panic!("refused: {:?}", r.code));
    let calls = fake.calls();
    // Not a shim, so the file is given as the program check found it (never canonicalised).
    let claude = agent
        .made_with
        .as_ref()
        .and_then(|m| m.program_file.clone())
        .unwrap_or_default();
    assert_eq!(
        calls[0].args,
        create_args(
            &profile_name(agent.id),
            "anthropic",
            BoxPolicy::Scoped,
            &["git".into()],
            &claude
        )
    );
    assert!(fake
        .profile_text(&config.box_home(), &profile_name(agent.id))
        .contains("\"@box/anthropic\""));
}

#[tokio::test]
async fn box_s_refusal_is_the_setup_sentence_and_nothing_is_left() {
    let (dir, fake, mut config, _) = a_box();
    config.user_home = Some(dir.path().to_path_buf());
    let env = BoxEnv::new(&config, |_| false);
    fake.set("create-exit", "1");
    fake.set(
        "create-error",
        &format!(
            "could not start Claude Code at {}/claude",
            dir.path().display()
        ),
    );
    let agent = an_agent(dir.path(), Isolation::Folder);
    let refused = create_profile(fake.file(), &env, &config, &agent)
        .await
        .err()
        .unwrap_or_else(|| panic!("box's refusal was not said"));
    assert_eq!(refused.code, SandboxCode::SetupFailed);
    assert_eq!(
        refused.sentence,
        "Strands Box could not set up this agent: could not start Claude Code at ~/claude."
    );
    assert!(!config
        .box_home()
        .join("profiles")
        .join(profile_name(agent.id))
        .exists());
}

#[tokio::test]
async fn a_create_that_wrote_the_profile_and_failed_deletes_the_profile_it_made() {
    let (dir, fake, config, env) = a_box();
    fake.set("create-after", "1");
    let agent = an_agent(dir.path(), Isolation::Folder);
    let refused = create_profile(fake.file(), &env, &config, &agent)
        .await
        .err()
        .unwrap_or_else(|| panic!("box's refusal was not said"));
    assert_eq!(refused.code, SandboxCode::SetupFailed);
    let name = profile_name(agent.id);
    assert!(
        !config.box_home().join("profiles").join(&name).exists(),
        "the profile of a failed create is left"
    );
    let calls = fake.calls();
    let words: Vec<_> = calls.iter().map(|c| c.args[..2].join(" ")).collect();
    assert_eq!(words, ["profile create", "profile delete"]);
    assert_eq!(calls[1].args[2], name);
}

#[tokio::test]
async fn a_create_refused_for_a_profile_that_was_there_leaves_it_in_place() {
    let (dir, fake, config, env) = a_box();
    let agent = an_agent(dir.path(), Isolation::Folder);
    create_profile(fake.file(), &env, &config, &agent)
        .await
        .unwrap_or_else(|r| panic!("refused: {:?}", r.code));
    let name = profile_name(agent.id);
    let made = fake.profile_text(&config.box_home(), &name);
    // Box refuses the second create, having written the file again.
    fake.set("create-after", "1");
    let calls = fake.calls().len();
    assert!(create_profile(fake.file(), &env, &config, &agent)
        .await
        .is_err());
    assert!(config.box_home().join("profiles").join(&name).exists());
    assert_eq!(fake.profile_text(&config.box_home(), &name), made);
    let calls = fake.calls().split_off(calls);
    let words: Vec<_> = calls.iter().map(|c| c.args[..2].join(" ")).collect();
    assert_eq!(words, ["profile create"], "a profile that was there");
}

#[tokio::test]
async fn a_folder_under_tmp_is_refused_before_box_runs() {
    let (dir, fake, config, env) = a_box();
    let mut agent = an_agent(dir.path(), Isolation::Folder);
    // The refusal's own subject: a folder under /tmp, made here and removed with `under`.
    let under = tempfile::Builder::new()
        .tempdir_in("/tmp")
        .unwrap_or_else(|e| panic!("no folder under /tmp: {e}"));
    agent.folder = under.path().to_path_buf();
    let refused = create_profile(fake.file(), &env, &config, &agent)
        .await
        .err()
        .unwrap_or_else(|| panic!("a folder under /tmp was accepted"));
    assert_eq!(refused.code, SandboxCode::FolderRefused);
    assert_eq!(
        refused.sentence,
        "Strands Box cannot guard a folder under /tmp or the home folder itself. Move the repository, or choose no sandbox."
    );
    assert!(fake.calls().is_empty());
}

#[tokio::test]
async fn a_script_is_not_given_to_box() {
    let (dir, fake, config, env) = a_box();
    let mut agent = an_agent(dir.path(), Isolation::Folder);
    let script = shell_script(
        &dir.path().join("claude-script"),
        "echo '2.1.339 (Claude Code)'",
    );
    if let Some(made) = agent.made_with.as_mut() {
        made.program_file = Some(script);
    }
    let refused = create_profile(fake.file(), &env, &config, &agent)
        .await
        .err()
        .unwrap_or_else(|| panic!("a script was given to box"));
    assert_eq!(refused.code, SandboxCode::ProgramUnusable);
    assert!(fake.calls().is_empty());
}

#[tokio::test]
async fn an_agent_made_with_no_program_file_is_refused_as_one_made_with_nothing_is() {
    let (dir, fake, config, env) = a_box();
    let mut agent = an_agent(dir.path(), Isolation::Folder);
    if let Some(made) = agent.made_with.as_mut() {
        made.program_file = None;
    }
    let refused = create_profile(fake.file(), &env, &config, &agent)
        .await
        .err()
        .unwrap_or_else(|| panic!("an agent with no program file was given a profile"));
    assert_eq!(refused.code, SandboxCode::ProgramUnusable);
    assert!(fake.calls().is_empty());
}

#[tokio::test]
async fn a_profile_is_deleted_with_no_ask_and_its_runs_with_it() {
    let (dir, fake, config, env) = a_box();
    let agent = an_agent(dir.path(), Isolation::Folder);
    create_profile(fake.file(), &env, &config, &agent)
        .await
        .unwrap_or_else(|r| panic!("refused: {:?}", r.code));
    let (own_run, other_run) = (
        config.box_home().join("r/b-0000000000000001"),
        config.box_home().join("r/b-0000000000000002"),
    );
    for (run, owner) in [
        (&own_run, profile_name(agent.id)),
        (&other_run, "sa-ffffffffffff".to_owned()),
    ] {
        std::fs::create_dir_all(run)
            .and_then(|()| std::fs::write(run.join("profile"), owner))
            .unwrap_or_else(|e| panic!("could not make a run: {e}"));
    }
    delete_profile(fake.file(), &env, &config, &profile_name(agent.id))
        .await
        .unwrap_or_else(|r| panic!("refused: {:?}", r.code));
    assert!(!own_run.exists(), "a run of the profile stayed");
    assert!(other_run.exists(), "a run of another profile was removed");
    assert_eq!(fake.calls()[1].args, delete_args(&profile_name(agent.id)));
    assert!(!config
        .box_home()
        .join("profiles")
        .join(profile_name(agent.id))
        .exists());
}

#[tokio::test]
async fn a_name_that_is_not_a_profile_is_never_given_to_box() {
    let (_dir, fake, config, env) = a_box();
    for name in ["--help", "-sa-0123456789ab", "sa-0123456789AB"] {
        let refused = delete_profile(fake.file(), &env, &config, name)
            .await
            .err()
            .unwrap_or_else(|| panic!("{name:?} was deleted"));
        assert_eq!(refused.code, SandboxCode::SetupFailed);
        assert_eq!(
            refused.sentence,
            "Strands Box could not set up this agent: box could not be started."
        );
    }
    assert!(fake.calls().is_empty(), "box was run for a name");
}

#[tokio::test]
async fn a_refused_delete_is_refused_and_the_profile_stays() {
    let (dir, fake, config, env) = a_box();
    let agent = an_agent(dir.path(), Isolation::Folder);
    create_profile(fake.file(), &env, &config, &agent)
        .await
        .unwrap_or_else(|r| panic!("refused: {:?}", r.code));
    fake.set("delete-exit", "1");
    let refused = delete_profile(fake.file(), &env, &config, &profile_name(agent.id))
        .await
        .err()
        .unwrap_or_else(|| panic!("a refused delete was not said"));
    assert_eq!(refused.code, SandboxCode::SetupFailed);
    assert!(
        config
            .box_home()
            .join("profiles")
            .join(profile_name(agent.id))
            .exists(),
        "box refused, so nothing was deleted"
    );
}

/// A worktree agent: a real repository, and a worktree of it on
/// `agent/1a2b3c4d/mercury`, made by real `git`.
fn a_worktree_agent(dir: &Path) -> SandboxedAgent {
    let mut agent = an_agent(dir, Isolation::Worktree);
    init_repo(&agent.repository);
    let branch = "agent/1a2b3c4d/mercury";
    let folder = agent.folder.to_string_lossy().into_owned();
    git(
        &agent.repository,
        &["worktree", "add", "-b", branch, &folder],
    );
    agent.branch = Some(branch.to_owned());
    agent
}

/// Routes of the given names: the inject routes carry `bearer` to
/// `api.github.com`.
fn routes_of(sign_in: &[&str], inject: &[&str], plain: &[&str]) -> RouteTable {
    let owned = |names: &[&str]| names.iter().map(|name| (*name).to_owned()).collect();
    RouteTable {
        sign_in: owned(sign_in),
        inject: inject
            .iter()
            .map(|name| InjectRoute {
                variable: (*name).to_owned(),
                hosts: vec!["api.github.com".to_owned()],
                header: RouteHeader::Bearer,
            })
            .collect(),
        plain: owned(plain),
        ..RouteTable::default()
    }
}

fn a_run(agent: SandboxedAgent, routes: RouteTable) -> SandboxRun {
    let adapter: Arc<dyn SandboxAdapter> = Arc::new(FakeSandbox::new());
    SandboxRun {
        agent,
        adapter,
        routes,
        env: AgentEnv::default(),
        run_id: OnceLock::new(),
    }
}

/// A run whose routes are `ANTHROPIC_API_KEY` (the sign-in), `GH_TOKEN`
/// (inject) and `LOG_LEVEL` (plain), and whose environment holds `pairs`.
fn a_run_with_values(agent: SandboxedAgent, pairs: &[(&str, &str)]) -> SandboxRun {
    let mut run = a_run(
        agent,
        routes_of(&["ANTHROPIC_API_KEY"], &["GH_TOKEN"], &["LOG_LEVEL"]),
    );
    run.env = pairs
        .iter()
        .fold(AgentEnv::default(), |env, (name, value)| {
            env.with(*name, Secret::new(*value))
        });
    run
}

#[tokio::test]
async fn the_ref_folders_are_made_again_before_a_turn() {
    let (dir, fake, config, env) = a_box();
    let agent = a_worktree_agent(dir.path());
    create_profile(fake.file(), &env, &config, &agent)
        .await
        .unwrap_or_else(|r| panic!("refused: {:?}", r.code));
    let grant = grant_of(&agent)
        .await
        .unwrap_or_else(|r| panic!("refused: {:?}", r.code))
        .unwrap_or_else(|| panic!("no grant"));
    let (refs, logs) = (grant.write[1].clone(), grant.write[2].clone());
    git(&agent.repository, &["pack-refs", "--all"]);
    // Git can remove an empty folder itself; here it is removed whatever it did.
    for folder in [&refs, &logs] {
        let _ = std::fs::remove_dir_all(folder);
        assert!(!folder.exists(), "{} was not removed", folder.display());
    }
    prepare_turn(
        &config.box_home(),
        &a_run(agent, routes_of(&["ANTHROPIC_API_KEY"], &[], &[])),
    )
    .await
    .unwrap_or_else(|r| panic!("refused: {:?}", r.code));
    assert!(refs.is_dir() && logs.is_dir());
}

#[tokio::test]
async fn a_turn_never_reads_the_agent_s_own_git_file() {
    let (dir, fake, config, env) = a_box();
    let agent = a_worktree_agent(dir.path());
    create_profile(fake.file(), &env, &config, &agent)
        .await
        .unwrap_or_else(|r| panic!("refused: {:?}", r.code));
    let grant = grant_of(&agent)
        .await
        .unwrap_or_else(|r| panic!("refused: {:?}", r.code))
        .unwrap_or_else(|| panic!("no grant"));
    let (refs, logs) = (grant.write[1].clone(), grant.write[2].clone());
    for folder in [&refs, &logs] {
        let _ = std::fs::remove_dir_all(folder);
    }
    // The file sits in the folder the boxed agent writes: it may be anything.
    std::fs::write(agent.folder.join(".git"), "garbage, with no gitdir line\n")
        .unwrap_or_else(|e| panic!("could not write: {e}"));
    let id = agent.id;
    prepare_turn(
        &config.box_home(),
        &a_run(agent, routes_of(&["ANTHROPIC_API_KEY"], &["GH_TOKEN"], &[])),
    )
    .await
    .unwrap_or_else(|r| panic!("refused: {:?}", r.code));
    assert!(refs.is_dir() && logs.is_dir());
    let text = fake.profile_text(&config.box_home(), &profile_name(id));
    assert!(text.contains("env://GH_TOKEN"), "{text}");
}

#[tokio::test]
async fn the_rewrite_names_variables_and_never_a_value() {
    let (dir, fake, config, env) = a_box();
    let agent = an_agent(dir.path(), Isolation::Folder);
    create_profile(fake.file(), &env, &config, &agent)
        .await
        .unwrap_or_else(|r| panic!("refused: {:?}", r.code));
    let run = a_run_with_values(
        agent,
        &[
            ("ANTHROPIC_API_KEY", "key-5ecret"),
            ("GH_TOKEN", "gh-5ecret"),
            ("LOG_LEVEL", "plain-5ecret"),
        ],
    );
    prepare_turn(&config.box_home(), &run)
        .await
        .unwrap_or_else(|r| panic!("refused: {:?}", r.code));
    let text = fake.profile_text(&config.box_home(), &profile_name(run.agent.id));
    assert!(!text.contains("5ecret"), "{text}");
    assert!(
        text.contains("env://GH_TOKEN") && text.contains("env:LOG_LEVEL"),
        "{text}"
    );
    assert!(text.contains("\"@box/anthropic\""), "{text}");
    // Making the profile was the only call: the rewrite runs no box.
    assert_eq!(fake.calls().len(), 1);
}

#[tokio::test]
async fn a_boxed_worktree_s_grant_is_pinned_path_by_path() {
    let dir = a_dir();
    let first = a_worktree_agent(dir.path());
    let common = PathBuf::from(git(
        &first.repository,
        &["rev-parse", "--path-format=absolute", "--git-common-dir"],
    ));
    let grant = grant_of(&first)
        .await
        .unwrap_or_else(|r| panic!("refused: {:?}", r.code))
        .unwrap_or_else(|| panic!("no grant"));
    assert_eq!(grant.read, std::slice::from_ref(&common));
    assert_eq!(grant.write.len(), 4, "{:?}", grant.write);
    assert_eq!(grant.write[0], common.join("objects"));
    assert_eq!(grant.write[1], common.join("refs/heads/agent/1a2b3c4d"));
    assert_eq!(
        grant.write[2],
        common.join("logs/refs/heads/agent/1a2b3c4d")
    );
    // The entry as the daemon wrote it; only the expectation is canonical.
    let own =
        std::fs::canonicalize(common.join("worktrees/work")).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(grant.write[3], own);
    // Never the git folder, `refs/heads` or the config or hooks, for writing.
    for path in &grant.write {
        assert!(path.starts_with(&common), "{} is outside", path.display());
        for whole in [
            common.clone(),
            common.join("refs"),
            common.join("refs/heads"),
            common.join("refs/heads/agent"),
            common.join("logs"),
            common.join("config"),
            common.join("hooks"),
            common.join("packed-refs"),
            common.join("HEAD"),
        ] {
            assert_ne!(path, &whole, "{} is granted", whole.display());
        }
    }
    // A second boxed agent of the repository gets folders of its own.
    let mut second = first.clone();
    second.id = AgentId::new();
    second.folder = dir.path().join("work-two");
    second.branch = Some("agent/5e6f7a8b/venus".to_owned());
    let folder = second.folder.to_string_lossy().into_owned();
    git(
        &first.repository,
        &["worktree", "add", "-b", "agent/5e6f7a8b/venus", &folder],
    );
    let other = grant_of(&second)
        .await
        .unwrap_or_else(|r| panic!("refused: {:?}", r.code))
        .unwrap_or_else(|| panic!("no grant"));
    assert_eq!(other.write[1], common.join("refs/heads/agent/5e6f7a8b"));
    for at in 1..4 {
        assert_ne!(other.write[at], grant.write[at]);
        assert!(!other.write[at].starts_with(&grant.write[at]));
        assert!(!grant.write[at].starts_with(&other.write[at]));
    }
}

#[tokio::test]
async fn an_agent_without_a_branch_folder_of_its_own_has_no_grant() {
    let dir = a_dir();
    let folder_agent = an_agent(dir.path(), Isolation::Folder);
    assert_eq!(
        grant_of(&folder_agent).await.map_err(|r| r.sentence),
        Ok(None)
    );
    let mut shared = a_worktree_agent(dir.path());
    shared.branch = Some("agent/mercury-1a2b3c4d".to_owned());
    let refused = grant_of(&shared)
        .await
        .err()
        .unwrap_or_else(|| panic!("a branch in the shared folder was granted"));
    assert_eq!(refused.code, SandboxCode::SetupFailed);
    assert_eq!(
        refused.sentence,
        "Strands Box could not set up this agent: its branch has no folder of its own."
    );
    // A folder that is not a worktree has no entry in a git folder.
    let not_a_worktree = an_agent(&dir.path().join("elsewhere"), Isolation::Worktree);
    let refused = grant_of(&not_a_worktree)
        .await
        .err()
        .unwrap_or_else(|| panic!("a folder with no worktree was granted"));
    assert_eq!(
        refused.sentence,
        "Strands Box could not set up this agent: its repository could not be read."
    );
}

#[tokio::test]
async fn a_profile_that_is_not_there_is_refused_and_no_box_runs() {
    let (dir, fake, config, _) = a_box();
    let agent = an_agent(dir.path(), Isolation::Folder);
    let refused = prepare_turn(
        &config.box_home(),
        &a_run(agent, routes_of(&["ANTHROPIC_API_KEY"], &[], &[])),
    )
    .await
    .err()
    .unwrap_or_else(|| panic!("a missing profile was accepted"));
    assert_eq!(refused.code, SandboxCode::SetupFailed);
    assert_eq!(
        refused.sentence,
        "Strands Box could not set up this agent: its profile could not be read."
    );
    assert!(fake.calls().is_empty());
}

/// The stderr shape of the recorded runs, every path a placeholder.
fn box_stderr(profile: &str) -> [String; 9] {
    [
        format!("box: running profile {profile} with box ID b-0000000000000001 (records: /path/to/home/box/r/b-0000000000000001/records.jsonl)"),
        format!("box: to reuse this box run: box run {profile} --box-id b-0000000000000001"),
        "box: policy history: BOX_HOME=/path/to/home/box box runs history b-0000000000000001".to_owned(),
        "strands-box: note[B0301]: box b-0000000000000001 created · config /path/to/home/box/r/b-0000000000000001/box.toml".to_owned(),
        "strands-box: note[B0201]: [tool.git] runs /path/to/git with no policy decision over these paths:".to_owned(),
        "  read        /path/to/work  (read-write)".to_owned(),
        "  exec        /path/to/git  (command, implicit)".to_owned(),
        "strands-box: note[B0302]: starting workload".to_owned(),
        "a line of the program's own".to_owned(),
    ]
}

/// A sorter for a turn of a folder agent, and the run it names a box in.
fn a_sorter(dir: &Path) -> (BoxSorter, Arc<SandboxRun>) {
    let routes = routes_of(&["ANTHROPIC_API_KEY"], &[], &[]);
    let run = Arc::new(a_run(an_agent(dir, Isolation::Folder), routes));
    let sorter = BoxSorter::new(Arc::clone(&run), Some("/path/to/person".into()));
    (sorter, run)
}

#[test]
fn box_s_notes_and_their_indented_lines_are_dropped() {
    let dir = a_dir();
    let (mut sorter, run) = a_sorter(dir.path());
    let lines = box_stderr(&profile_name(run.agent.id));
    let sorted: Vec<StderrLine> = lines.iter().map(|line| sorter.line(line)).collect();
    assert_eq!(sorted[..8], [StderrLine::Dropped; 8]);
    assert_eq!(sorted[8], StderrLine::Program);
    assert_eq!(sorter.sentence(), None);
    assert_eq!(
        run.run_id.get().map(String::as_str),
        Some("b-0000000000000001")
    );
}

#[test]
fn box_s_first_error_is_the_sentence() {
    let dir = a_dir();
    let (mut sorter, _run) = a_sorter(dir.path());
    assert_eq!(
        sorter.line("strands-box: error[B0119]: containment setup failed at /path/to/person/work"),
        StderrLine::ToolError
    );
    assert_eq!(
        sorter.line("error[H0401]: apply failed: grant is too broad"),
        StderrLine::ToolError
    );
    assert_eq!(sorter.line("  /path/to/person/work"), StderrLine::Dropped);
    assert_eq!(
        sorter.sentence().as_deref(),
        Some("error[B0119]: containment setup failed at ~/work")
    );
}

#[test]
fn a_line_of_the_program_ends_box_s_lines_and_the_first_box_named_stays() {
    let dir = a_dir();
    let (mut sorter, run) = a_sorter(dir.path());
    assert_eq!(
        sorter.line("box: error: the box could not start"),
        StderrLine::ToolError
    );
    // Once the program has written, an indented line is the program's own.
    assert_eq!(sorter.line("the program's own"), StderrLine::Program);
    assert_eq!(
        sorter.line("  indented, the program's"),
        StderrLine::Program
    );
    // A line that only mentions box is the program's, and names no box.
    assert_eq!(
        sorter.line("the program said box: running profile x with box ID b-0000000000000009 (r)"),
        StderrLine::Program
    );
    assert_eq!(run.run_id.get(), None);
    let profile = profile_name(run.agent.id);
    let named = |id: &str| format!("box: running profile {profile} with box ID {id} (r)");
    assert_eq!(
        sorter.line(&named("b-0000000000000001")),
        StderrLine::Dropped
    );
    assert_eq!(
        sorter.line(&named("b-0000000000000002")),
        StderrLine::Dropped
    );
    // An ID that is not one is never kept.
    assert_eq!(
        run.run_id.get().map(String::as_str),
        Some("b-0000000000000001")
    );
    // A code of the wrong shape is not an error line.
    assert_eq!(sorter.line("error[b0119]: no"), StderrLine::Program);
    assert_eq!(sorter.line("error[B119]: no"), StderrLine::Program);
    // The sentence is cut at 300 characters, with the home written `~`.
    let (mut long, _run) = a_sorter(dir.path());
    let said = format!("box: error: /path/to/person/{}", "x".repeat(400));
    long.line(&said);
    let sentence = long.sentence().unwrap_or_default();
    assert_eq!(sentence.chars().count(), 300);
    assert!(
        sentence.starts_with("~/xxx"),
        "the home was not written as ~"
    );
}

#[test]
fn a_line_that_names_another_profile_names_no_box() {
    let dir = a_dir();
    let (mut sorter, run) = a_sorter(dir.path());
    let other = "box: running profile sa-ffffffffffff with box ID b-0000000000000009 (r)";
    assert_eq!(sorter.line(other), StderrLine::Dropped);
    assert_eq!(run.run_id.get(), None);
    let own = format!(
        "box: running profile {} with box ID b-0000000000000001 (r)",
        profile_name(run.agent.id)
    );
    assert_eq!(sorter.line(&own), StderrLine::Dropped);
    assert_eq!(
        run.run_id.get().map(String::as_str),
        Some("b-0000000000000001")
    );
}

#[test]
fn a_forged_line_after_box_s_own_does_not_replace_it() {
    let dir = a_dir();
    let (mut sorter, run) = a_sorter(dir.path());
    let profile = profile_name(run.agent.id);
    let line = |id: &str| format!("box: running profile {profile} with box ID {id} (r)");
    sorter.line(&line("b-0000000000000001"));
    // The program prints a line of box's own form, with this profile's name:
    // the first line wins. A forgery printed before box's own would win; box
    // writes its line before the program starts.
    sorter.line("the program's own");
    sorter.line(&line("b-0000000000000002"));
    assert_eq!(
        run.run_id.get().map(String::as_str),
        Some("b-0000000000000001")
    );
}

#[test]
fn a_program_s_coded_error_after_its_own_output_stays_the_program_s() {
    let dir = a_dir();
    let (mut sorter, _run) = a_sorter(dir.path());
    assert_eq!(sorter.line("the program's own"), StderrLine::Program);
    assert_eq!(
        sorter.line("error[E0308]: mismatched types"),
        StderrLine::Program
    );
    assert_eq!(sorter.sentence(), None);
    // Before any line of the program, the coded form is box's.
    let (mut early, _run) = a_sorter(dir.path());
    assert_eq!(
        early.line("error[B0119]: containment setup failed"),
        StderrLine::ToolError
    );
}

const BOX_ID: &str = "b-0000000000000001";

/// A profile made, and a run of it that no sorter has named a box for.
async fn a_profiled_run(
    dir: &Path,
    config: &BoxConfig,
    fake: &FakeBox,
    env: &BoxEnv,
) -> SandboxRun {
    let agent = an_agent(dir, Isolation::Folder);
    create_profile(fake.file(), env, config, &agent)
        .await
        .unwrap_or_else(|r| panic!("refused: {:?}", r.code));
    a_run(agent, routes_of(&["ANTHROPIC_API_KEY"], &[], &[]))
}

/// The run's folder as box's `run` writes it, for `box_id` of `run`'s profile.
fn a_box_folder(config: &BoxConfig, run: &SandboxRun, box_id: &str) {
    let folder = config.box_home().join("r").join(box_id);
    std::fs::create_dir_all(&folder)
        .unwrap_or_else(|e| panic!("could not make {}: {e}", folder.display()));
    std::fs::write(folder.join("profile"), profile_name(run.agent.id))
        .unwrap_or_else(|e| panic!("could not write the run's profile: {e}"));
}

/// A profile made, and a run whose box `box_id` the sorter named, with the
/// run's folder as box's `run` writes it.
async fn a_finished_turn(
    dir: &Path,
    config: &BoxConfig,
    fake: &FakeBox,
    env: &BoxEnv,
    box_id: &str,
) -> SandboxRun {
    let run = a_profiled_run(dir, config, fake, env).await;
    assert!(run.run_id.set(box_id.to_owned()).is_ok());
    a_box_folder(config, &run, box_id);
    run
}

#[tokio::test]
async fn a_turn_s_box_is_read_then_cleaned() {
    let (dir, fake, config, env) = a_box();
    let run = a_finished_turn(dir.path(), &config, &fake, &env, BOX_ID).await;
    let after = after_box_turn(fake.file(), &env, &config, &run).await;
    assert!(matches!(after.record, ToolRecord::Read { .. }));
    let words: Vec<_> = fake
        .calls()
        .iter()
        .skip(1)
        .map(|c| c.args[..2].join(" "))
        .collect();
    assert_eq!(words, ["runs history", "profile clean"]);
    assert!(!config.box_home().join("r").join(BOX_ID).exists());
}

#[tokio::test]
async fn a_clean_refused_while_box_runs_is_asked_again_and_then_left_to_the_sweep() {
    let logs = common::logs::logs();
    let (dir, fake, config, env) = a_box();
    let run = a_finished_turn(dir.path(), &config, &fake, &env, BOX_ID).await;
    fake.set("running", &profile_name(run.agent.id));
    let after = after_box_turn(fake.file(), &env, &config, &run).await;
    assert!(
        matches!(after.record, ToolRecord::Read { .. }),
        "a refused clean does not change the record"
    );
    assert_eq!(after.clean_again_after, Some(CLEAN_AGAIN_AFTER));
    assert_eq!(
        CLEAN_AGAIN_AFTER,
        SANDBOX_STOP_GRACE + Duration::from_secs(5)
    );
    assert!(
        config.box_home().join("r").join(BOX_ID).exists(),
        "box refused, so nothing was removed"
    );
    let said = || {
        logs.lines_with(&[
            "a Strands Box run was not cleaned",
            &run.agent.id.to_string(),
        ])
    };
    assert!(said().is_empty(), "said before the retry: {:?}", said());
    // Box still runs at the retry.
    clean_box_again(fake.file(), &env, &config, &run).await;
    let lines = said();
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert!(config.box_home().join("r").join(BOX_ID).exists());
    let words: Vec<_> = fake
        .calls()
        .iter()
        .skip(1)
        .map(|c| c.args[..2].join(" "))
        .collect();
    assert_eq!(words, ["runs history", "profile clean", "profile clean"]);
    // Every test of the binary shares the box ID, so it is read on this agent's line only.
    assert!(
        !lines[0].contains(BOX_ID) && !lines[0].contains('/'),
        "{}",
        lines[0]
    );
    assert!(
        !logs.text().contains(&dir.path().display().to_string()),
        "a path of this test was logged"
    );
}

#[tokio::test]
async fn a_clean_that_works_the_second_time_is_not_said_to_have_failed() {
    let logs = common::logs::logs();
    let (dir, fake, config, env) = a_box();
    let run = a_finished_turn(dir.path(), &config, &fake, &env, BOX_ID).await;
    fake.set("running", &profile_name(run.agent.id));
    let after = after_box_turn(fake.file(), &env, &config, &run).await;
    assert_eq!(after.clean_again_after, Some(CLEAN_AGAIN_AFTER));
    fake.set("running", "");
    clean_box_again(fake.file(), &env, &config, &run).await;
    assert!(!config.box_home().join("r").join(BOX_ID).exists());
    let said = logs.lines_with(&[
        "a Strands Box run was not cleaned",
        &run.agent.id.to_string(),
    ]);
    assert!(said.is_empty(), "{said:?}");
}

#[tokio::test]
async fn a_clean_that_worked_and_a_run_with_no_box_ask_for_no_retry() {
    let (dir, fake, config, env) = a_box();
    let run = a_finished_turn(dir.path(), &config, &fake, &env, BOX_ID).await;
    let after = after_box_turn(fake.file(), &env, &config, &run).await;
    assert_eq!(after.clean_again_after, None);
    let none = a_run(
        an_agent(dir.path(), Isolation::Folder),
        routes_of(&["ANTHROPIC_API_KEY"], &[], &[]),
    );
    let after = after_box_turn(fake.file(), &env, &config, &none).await;
    assert_eq!(after.clean_again_after, None);
    // A retry of a run that named no box asks box nothing.
    let before = fake.calls().len();
    clean_box_again(fake.file(), &env, &config, &none).await;
    assert_eq!(fake.calls().len(), before);
}

#[tokio::test]
async fn an_unreadable_history_still_cleans_its_box() {
    let (dir, fake, config, env) = a_box();
    let run = a_finished_turn(dir.path(), &config, &fake, &env, BOX_ID).await;
    fake.set("history-exit", "1");
    let after = after_box_turn(fake.file(), &env, &config, &run).await;
    assert_eq!(after.record, ToolRecord::Unreadable);
    assert!(!config.box_home().join("r").join(BOX_ID).exists());
}

#[tokio::test]
async fn a_turn_with_no_box_id_runs_no_box() {
    let (dir, fake, config, env) = a_box();
    let run = a_run(
        an_agent(dir.path(), Isolation::Folder),
        routes_of(&["ANTHROPIC_API_KEY"], &[], &[]),
    );
    let after = after_box_turn(fake.file(), &env, &config, &run).await;
    assert_eq!(after.record, ToolRecord::Unreadable);
    assert!(fake.calls().is_empty());
}

#[tokio::test]
async fn a_turn_with_no_box_id_says_so_by_the_agent_id_only() {
    let logs = common::logs::logs();
    let (dir, fake, config, env) = a_box();
    let run = a_run(
        an_agent(dir.path(), Isolation::Folder),
        routes_of(&["ANTHROPIC_API_KEY"], &[], &[]),
    );
    after_box_turn(fake.file(), &env, &config, &run).await;
    let lines = logs.lines_with(&["named no box", &run.agent.id.to_string()]);
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert!(
        lines[0].contains("left to the start sweep") && !lines[0].contains('/'),
        "{}",
        lines[0]
    );
    assert!(
        !logs.text().contains(&dir.path().display().to_string()),
        "a path of this test was logged"
    );
}

#[tokio::test]
async fn a_clean_of_what_is_not_a_box_or_a_profile_runs_no_box() {
    let logs = common::logs::logs();
    let (_dir, fake, config, env) = a_box();
    // Box's home is there, so a call that was made would start and be recorded.
    std::fs::create_dir_all(config.box_home()).unwrap_or_else(|e| panic!("{e}"));
    let agent = AgentId::new();
    let own = profile_name(agent);
    for (profile, box_id) in [
        (own.as_str(), "--all"),
        (own.as_str(), "b-00000000000000010"),
        (own.as_str(), "B-0000000000000001"),
        ("--all", BOX_ID),
        ("sa-0123456789AB", BOX_ID),
        ("someone-else", BOX_ID),
    ] {
        let cleaned = clean_box(fake.file(), &env, &config, agent, profile, box_id).await;
        assert_eq!(
            cleaned,
            CleanEnd::NotAsked,
            "{profile} {box_id} was cleaned"
        );
    }
    assert!(fake.calls().is_empty(), "{:?}", fake.calls());
    let lines = logs.lines_with(&["a Strands Box run was not cleaned", &agent.to_string()]);
    assert_eq!(lines.len(), 6, "{lines:?}");
}

#[tokio::test]
async fn a_clean_that_never_reached_box_is_said_at_once_and_not_asked_again() {
    let logs = common::logs::logs();
    let (dir, fake, config, env) = a_box();
    let run = a_finished_turn(dir.path(), &config, &fake, &env, BOX_ID).await;
    // A file that is not there: the call cannot start.
    let gone = dir.path().join("no-such-box");
    let after = after_box_turn(&gone, &env, &config, &run).await;
    assert_eq!(after.record, ToolRecord::Unreadable);
    assert_eq!(after.clean_again_after, None);
    let said = logs.lines_with(&[
        "a Strands Box run was not cleaned",
        &run.agent.id.to_string(),
    ]);
    assert_eq!(said.len(), 1, "{said:?}");
    // The same file, once box is there, is refused and asked again: the control.
    fake.set("running", &profile_name(run.agent.id));
    let after = after_box_turn(fake.file(), &env, &config, &run).await;
    assert_eq!(after.clean_again_after, Some(CLEAN_AGAIN_AFTER));
}

// Another clearing up again of the agent holds it for as long as box's call
// may last: a retry keeps trying for that long.
#[tokio::test]
async fn a_retry_keeps_trying_for_as_long_as_a_box_call_may_last() {
    let (_dir, _fake, config, _env) = a_box();
    assert_eq!(
        StrandsBox::new(config).clean_again_longest_hold(),
        BOX_CALL_FOR
    );
}

#[tokio::test]
async fn a_clean_that_hangs_is_cut_at_its_bound_the_record_is_kept_and_it_is_asked_again() {
    let logs = common::logs::logs();
    let (dir, fake, config, env) = a_box();
    let run = a_finished_turn(dir.path(), &config, &fake, &env, BOX_ID).await;
    fake.set("hang", "clean");
    let hung = fake.dir().join("hang.pid");
    // The clock stands still once box has hung, so the bound is shown by
    // what the clock was moved by, not by waiting for it.
    let (after, started) = tokio::join!(after_box_turn(fake.file(), &env, &config, &run), async {
        until_file(&hung).await;
        tokio::time::pause();
        let started = tokio::time::Instant::now();
        tokio::time::advance(BOX_CALL_FOR + Duration::from_secs(1)).await;
        started
    });
    let waited = started.elapsed();
    tokio::time::resume();
    assert!(
        waited >= BOX_CALL_FOR && waited < BOX_CALL_FOR + Duration::from_secs(5),
        "the clean was cut after {waited:?}"
    );
    assert!(matches!(after.record, ToolRecord::Read { .. }));
    assert!(!is_running(&fake.pid_of("hang.pid")), "box still runs");
    // A clean that did not answer is asked again, and nothing is said yet.
    assert_eq!(after.clean_again_after, Some(CLEAN_AGAIN_AFTER));
    let said = || {
        logs.lines_with(&[
            "a Strands Box run was not cleaned",
            &run.agent.id.to_string(),
        ])
    };
    assert!(said().is_empty(), "{:?}", said());
    // Box answers the second time.
    fake.set("hang", "");
    clean_box_again(fake.file(), &env, &config, &run).await;
    assert!(!config.box_home().join("r").join(BOX_ID).exists());
    assert!(said().is_empty(), "{:?}", said());
}

#[tokio::test]
async fn the_sweep_deletes_closed_and_unknown_profiles_and_keeps_open_ones() {
    let (dir, fake, config, env) = a_box();
    let [open, closed, unknown] =
        [1, 2, 3].map(|n| an_agent(&dir.path().join(format!("a{n}")), Isolation::Folder));
    for agent in [&open, &closed, &unknown] {
        create_profile(fake.file(), &env, &config, agent)
            .await
            .unwrap_or_else(|r| panic!("refused: {:?}", r.code));
    }
    std::fs::create_dir_all(config.box_home().join("profiles/someone-else"))
        .unwrap_or_else(|e| panic!("{e}"));
    let before = fake.calls().len();
    sweep_box(fake.file(), &env, &config, &[open.id]).await;
    let calls = &fake.calls()[before..];
    let mut deleted: Vec<String> = calls
        .iter()
        .filter(|c| c.args[1] == "delete")
        .map(|c| c.args[2].clone())
        .collect();
    deleted.sort();
    let mut want = vec![profile_name(closed.id), profile_name(unknown.id)];
    want.sort();
    assert_eq!(deleted, want);
    assert_eq!(
        calls.last().map(|c| c.args.clone()),
        Some(clean_all_args()),
        "the kept profile's boxes were not cleaned"
    );
    assert!(config
        .box_home()
        .join("profiles")
        .join(profile_name(open.id))
        .exists());
    assert!(config.box_home().join("profiles/someone-else").exists());
}

#[tokio::test]
async fn the_sweep_cleans_every_finished_box_in_one_call() {
    let (dir, fake, config, env) = a_box();
    // One box whose ID the daemon read, and one whose ID line it never read:
    // the run's `run_id` is unset, yet its folder is in box's home.
    let named = a_finished_turn(
        &dir.path().join("one"),
        &config,
        &fake,
        &env,
        "b-0000000000000001",
    )
    .await;
    let unnamed = a_profiled_run(&dir.path().join("two"), &config, &fake, &env).await;
    a_box_folder(&config, &unnamed, "b-0000000000000002");
    assert!(unnamed.run_id.get().is_none(), "the run named its box");
    let before = fake.calls().len();
    sweep_box(
        fake.file(),
        &env,
        &config,
        &[named.agent.id, unnamed.agent.id],
    )
    .await;
    let calls = &fake.calls()[before..];
    assert_eq!(
        calls.iter().map(|c| c.args.clone()).collect::<Vec<_>>(),
        [clean_all_args()]
    );
    assert!(!config.box_home().join("r/b-0000000000000001").exists());
    assert!(!config.box_home().join("r/b-0000000000000002").exists());
    assert!(
        config
            .box_home()
            .join("profiles")
            .join(profile_name(named.agent.id))
            .exists(),
        "a kept profile was deleted"
    );
}

#[tokio::test]
async fn a_refused_clean_all_falls_back_to_each_kept_profile_in_order() {
    let logs = common::logs::logs();
    let (dir, fake, config, env) = a_box();
    let mut runs = Vec::new();
    for (n, id) in [
        "b-0000000000000001",
        "b-0000000000000002",
        "b-0000000000000003",
    ]
    .into_iter()
    .enumerate()
    {
        runs.push(
            a_finished_turn(&dir.path().join(format!("a{n}")), &config, &fake, &env, id).await,
        );
    }
    runs.sort_by_key(|run| profile_name(run.agent.id));
    // The second profile's box still runs: a daemon that was killed left it.
    fake.set("running", &profile_name(runs[1].agent.id));
    let keep: Vec<AgentId> = runs.iter().map(|run| run.agent.id).collect();
    let before = fake.calls().len();
    sweep_box(fake.file(), &env, &config, &keep).await;
    let all = fake.calls();
    let recorded = &all[before..];
    for call in recorded {
        assert_eq!(
            (
                call.set["BOX_TELEMETRY"].as_str(),
                call.set["DO_NOT_TRACK"].as_str()
            ),
            ("0", "1"),
            "{:?}",
            call.args
        );
    }
    // The refused `--all` is shown here, by the calls: its log line names no agent.
    let calls: Vec<Vec<String>> = recorded.iter().map(|c| c.args.clone()).collect();
    let mut want = vec![clean_all_args()];
    want.extend(
        runs.iter()
            .map(|run| clean_profile_args(&profile_name(run.agent.id))),
    );
    assert_eq!(calls, want);
    let left: Vec<bool> = runs
        .iter()
        .map(|run| {
            config
                .box_home()
                .join("r")
                .join(run.run_id.get().map(String::as_str).unwrap_or_default())
                .exists()
        })
        .collect();
    assert_eq!(
        left,
        [false, true, false],
        "only the running box's profile kept its boxes"
    );
    // Each kept profile's refusal is said by its agent id, and only the refused one's.
    let ids: Vec<String> = runs.iter().map(|run| run.agent.id.to_string()).collect();
    let refused = logs.lines_with(&["were not cleaned", &ids[1]]);
    assert_eq!(refused.len(), 1, "{refused:?}");
    assert!(
        !refused[0].contains('/') && !refused[0].contains("still running"),
        "{}",
        refused[0]
    );
    for cleaned in [&ids[0], &ids[2]] {
        assert!(
            logs.lines_with(&["were not cleaned", cleaned]).is_empty(),
            "a cleaned profile was said not cleaned"
        );
    }
}

#[tokio::test]
async fn a_sweep_with_nothing_to_do_runs_no_box() {
    let (_dir, fake, config, env) = a_box();
    sweep_box(fake.file(), &env, &config, &[]).await;
    assert!(fake.calls().is_empty());
}

/// A daemon's world with Strands Box guarding its agents: the services over
/// one store, the real adapter over `fake-box`, and one git repository. Every
/// folder is under the test's own, which holds the person's home too.
struct Bx {
    /// The test's folder: the person's home, the daemon's home, the repository.
    dir: tempfile::TempDir,
    store: Store,
    paths: Paths,
    bus: EventBus,
    svc: AgentService,
    fake: FakeBox,
    git: Repo,
}

/// The agent environment: the three variables of `Bx::values`.
struct BxEnv(Vec<(String, String)>);

#[async_trait]
impl AgentEnvSource for BxEnv {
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

/// The plugin manager: Strands Box's manifest and Claude Code's, its finder
/// reading `bin` only, which holds the `claude` stand-in.
async fn manager_over(
    store: &Store,
    bus: &EventBus,
    bin: PathBuf,
    adapters: &SandboxAdapters,
) -> PluginManager {
    // Without the embedded Strands Box: the test's own manifest is the one
    // loaded.
    let mut plugins: Vec<LoadedPlugin> = embedded_plugins()
        .into_iter()
        .filter(|p| p.manifest.id().as_ref() != STRANDS_BOX_PLUGIN_ID)
        .collect();
    plugins.push(LoadedPlugin {
        manifest: Manifest::parse(STRANDS_BOX_MANIFEST)
            .unwrap_or_else(|e| panic!("the manifest is not valid: {e}")),
        origin: Origin::Builtin,
        backend: Ok(PluginBackend::ManifestOnly),
        icons: Vec::new(),
        notes: Vec::new(),
    });
    let config = ManagerConfig {
        isolation_adapters: adapters.words(),
        commands: CommandFinder::new(vec![bin]),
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

/// The program check's `claude`: a stand-in shim that says its version,
/// beside the native file of that version that nothing runs.
fn a_claude_in(data: &Path) -> PathBuf {
    let shims = data.join("shims");
    let installed = data.join("installs/claude/2.1.339");
    for folder in [&shims, &installed] {
        std::fs::create_dir_all(folder)
            .unwrap_or_else(|e| panic!("could not make {}: {e}", folder.display()));
    }
    shell_script(&shims.join("claude"), "echo '2.1.339 (Claude Code)'");
    let mut head = b"\x7fELF".to_vec();
    head.resize(64, 0);
    std::fs::write(installed.join("claude"), head)
        .unwrap_or_else(|e| panic!("could not write the native program: {e}"));
    shims
}

impl Bx {
    async fn new() -> Bx {
        let dir = a_dir();
        let root = dir.path().to_path_buf();
        let fake = FakeBox::new(&root);
        fake.set_agent(
            &fake_claude(),
            &[("FAKE_CLAUDE_FIXTURE", claude_fixture().as_os_str())],
        );
        let paths = Paths {
            home: root.join("home"),
        };
        paths
            .ensure_dirs()
            .unwrap_or_else(|e| panic!("no home: {e}"));
        let shims = a_claude_in(&root.join("data"));
        let tools = root.join("tools");
        std::fs::create_dir_all(&tools).unwrap_or_else(|e| panic!("no tools folder: {e}"));
        let store = Store::open_in_memory()
            .await
            .unwrap_or_else(|e| panic!("no store: {e}"));
        let (bus, tasks) = (EventBus::new(256), TaskScope::new());
        let adapter = StrandsBox::new(BoxConfig {
            home: paths.home.clone(),
            user_home: Some(root.clone()),
            env: snapshot(&[
                ("PATH", "/usr/bin:/bin"),
                ("USER", "someone"),
                ("SSH_AUTH_SOCK", "/path/to/agent.sock"),
            ]),
        });
        let adapters = SandboxAdapters::default().with(SandboxKind::StrandsBox, Arc::new(adapter));
        let plugins = manager_over(&store, &bus, shims, &adapters).await;
        let flag = CommandOverride {
            flag: "--box-bin".to_owned(),
            to: OverrideTo::Path(fake.file().to_path_buf()),
        };
        let sandboxes = SandboxService::new(
            SandboxConfig {
                adapters,
                dirs: vec![tools],
                flags: BTreeMap::from([(SandboxKind::StrandsBox, flag)]),
                guarded: true,
                machine: Machine::read("linux", "x86_64", None, Some(UBUNTU_24_04), true),
                home: Some(root.clone()),
            },
            plugins.clone(),
            store.clone(),
        );
        let programs = ProgramService::new(plugins).with_sandboxes(sandboxes);
        let harness: Arc<dyn Harness> = Arc::new(Programs::new(programs.clone(), tasks.clone()));
        let mark = mark_of(&root);
        let svc = AgentService::new(AgentServiceConfig {
            store: store.clone(),
            bus: bus.clone(),
            deltas: DeltaHub::new(),
            harness,
            paths: paths.clone(),
            quiet_after: Duration::from_secs(3600),
            tasks,
            repo_coord: RepoCoordinator::new(store.clone(), paths.clone()),
            limits: None,
            programs: Some(programs),
            agent_env: Some(Arc::new(BxEnv(values_of(&mark)))),
        });
        let repository = root.join("alpha");
        init_repo(&repository);
        let git = svc
            .add_repo(&repository, AddSourceControl::Git)
            .await
            .unwrap_or_else(|e| panic!("could not add the repository: {e}"));
        let bx = Bx {
            dir,
            store,
            paths,
            bus,
            svc,
            fake,
            git,
        };
        bx.save_routes().await;
        bx
    }

    /// `GH_TOKEN` is injected for `api.github.com` as a bearer, `LOG_LEVEL`
    /// is passed as it is.
    async fn save_routes(&self) {
        let route = |variable: &str, kind, hosts: &[&str], header| SecretRoute {
            variable: variable.to_owned(),
            kind,
            hosts: hosts.iter().map(|host| (*host).to_owned()).collect(),
            header,
        };
        let defaults = AgentDefaults {
            isolation: IsolationSettings {
                sandbox: SandboxSettings {
                    routes: vec![
                        route(
                            "GH_TOKEN",
                            RouteKind::Inject,
                            &["api.github.com"],
                            Some(RouteHeader::Bearer),
                        ),
                        route("LOG_LEVEL", RouteKind::Plain, &[], None),
                    ],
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

    /// The name of the test's own folder, which no other test of the binary has.
    fn mark(&self) -> String {
        mark_of(self.dir.path())
    }

    /// The three values of the agent's environment, each made with the mark.
    fn values(&self) -> [String; 3] {
        let mut values = values_of(&self.mark()).into_iter().map(|(_, value)| value);
        let mut next = || values.next().unwrap_or_default();
        [next(), next(), next()]
    }

    /// The person's home: the test's own folder.
    fn person(&self) -> &Path {
        self.dir.path()
    }

    async fn try_boxed_agent(&self) -> Result<Agent, ServiceError> {
        self.svc
            .create_agent_with_sandbox(
                self.git.id,
                None,
                None,
                Some(Isolation::Worktree),
                Some(SandboxChoice::StrandsBox),
            )
            .await
    }

    async fn boxed_agent(&self) -> Agent {
        self.try_boxed_agent()
            .await
            .unwrap_or_else(|e| panic!("the agent was refused: {e}"))
    }

    /// One turn of `agent`, and the state it ends in.
    async fn one_turn(&self, agent: &Agent) -> AgentState {
        let mut live = match self.bus.subscribe(None) {
            Ok(subscription) => subscription.live,
            Err(e) => panic!("no subscription: {e:?}"),
        };
        self.svc
            .send_message(agent.id, "go".into())
            .await
            .unwrap_or_else(|e| panic!("the message was refused: {e}"));
        turn_end(&mut live, agent.id).await
    }

    /// The failure a turn that ends `Dead` says, without the daemon's prefix.
    async fn failure_of_turn(&self, agent: &Agent) -> String {
        assert_eq!(self.one_turn(agent).await, AgentState::Dead);
        let messages = self
            .store
            .list_messages(agent.id, 0, 1000)
            .await
            .unwrap_or_else(|e| panic!("the messages could not be read: {e}"));
        let last = messages
            .into_iter()
            .rev()
            .find(|message| message.role == Role::Assistant)
            .unwrap_or_else(|| panic!("the agent said nothing"));
        match last.text.strip_prefix("Agent process failed: ") {
            Some(failure) => failure.to_owned(),
            None => panic!("not a failure: {}", last.text),
        }
    }

    async fn close(&self, agent: &Agent) {
        self.svc
            .close_agent(agent.id)
            .await
            .unwrap_or_else(|e| panic!("the agent was not closed: {e}"));
    }
}

fn mark_of(folder: &Path) -> String {
    folder
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or_default()
        .to_owned()
}

/// The agent's variables for a test whose mark is `mark`.
fn values_of(mark: &str) -> Vec<(String, String)> {
    [
        ("ANTHROPIC_API_KEY", "key"),
        ("GH_TOKEN", "gh"),
        ("LOG_LEVEL", "plain"),
    ]
    .iter()
    .map(|(name, kind)| ((*name).to_owned(), format!("{kind}-5ecret-{mark}")))
    .collect()
}

/// The state the turn of agent `id` ends in, read at the event that says so.
async fn turn_end(rx: &mut broadcast::Receiver<Event>, id: AgentId) -> AgentState {
    let ended = async {
        loop {
            match rx.recv().await {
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

fn refusal_of(result: Result<Agent, ServiceError>) -> (u16, String, String) {
    match result {
        Ok(agent) => panic!("the request was accepted: agent {}", agent.name),
        Err(e) => {
            let (status, code) = e.status_and_code();
            (status.as_u16(), code.to_owned(), e.to_string())
        }
    }
}

/// A run of `agent` over `adapter` whose tool is `tool`, signed in with
/// `ANTHROPIC_API_KEY`.
fn a_run_of(
    adapter: Arc<dyn SandboxAdapter>,
    mut agent: SandboxedAgent,
    tool: &Path,
) -> SandboxRun {
    agent.tool = tool.to_path_buf();
    SandboxRun {
        agent,
        adapter,
        routes: routes_of(&["ANTHROPIC_API_KEY"], &[], &[]),
        env: AgentEnv::default().with("ANTHROPIC_API_KEY", Secret::new("key-5ecret-1")),
        run_id: OnceLock::new(),
    }
}

fn request_of(run: &Arc<SandboxRun>) -> TurnRequest {
    TurnRequest {
        program: AgentProgram::ClaudeCode,
        prompt: "hello there".into(),
        cwd: run.agent.folder.clone(),
        resume_session_id: None,
        model: None,
        effort: None,
        system_prompt_append: None,
        env: run.env.clone(),
        place: TurnPlace::Sandboxed(Arc::clone(run)),
        mode: smithagents_core::agent::TurnMode::Agent,
    }
}

/// Gives other tasks a turn and the processes real time, without moving
/// tokio's clock when it is paused.
async fn let_others_run() {
    tokio::task::yield_now().await;
    std::thread::sleep(Duration::from_millis(20));
}

#[tokio::test]
async fn every_call_of_an_agent_s_life_carries_box_s_environment() {
    let bx = Bx::new().await;
    let agent = bx.boxed_agent().await;
    let h = &agent.id.0.simple().to_string()[..8];
    assert!(agent
        .branch
        .as_deref()
        .is_some_and(|b| b.starts_with(&format!("agent/{h}/"))));
    assert_eq!(bx.one_turn(&agent).await, AgentState::Done);
    bx.close(&agent).await;
    let calls = bx.fake.calls();
    let words: Vec<String> = calls
        .iter()
        .map(|c| c.args.iter().take(2).cloned().collect::<Vec<_>>().join(" "))
        .collect();
    assert_eq!(words[0], "--version", "the tool was checked first");
    let run_word = format!("run {}", profile_name(agent.id));
    let life: Vec<&str> = words
        .iter()
        .map(String::as_str)
        .filter(|w| *w != "--version")
        .collect();
    assert_eq!(
        life,
        [
            "profile create",
            run_word.as_str(),
            "runs history",
            "profile clean",
            "profile delete"
        ]
    );
    for call in &calls {
        assert_eq!(
            (
                call.set["BOX_TELEMETRY"].as_str(),
                call.set["DO_NOT_TRACK"].as_str()
            ),
            ("0", "1"),
            "{:?}",
            call.args
        );
        assert_eq!(
            PathBuf::from(&call.set["HOME"]),
            bx.paths.home.join("box/home")
        );
        assert_eq!(
            PathBuf::from(&call.set["BOX_HOME"]),
            bx.paths.home.join("box"),
            "{:?}",
            call.args
        );
        assert!(
            !call.env.iter().any(|n| n == "SSH_AUTH_SOCK"),
            "{:?}",
            call.args
        );
    }
    let run = calls
        .iter()
        .find(|c| c.args.first().map(String::as_str) == Some("run"))
        .unwrap_or_else(|| panic!("box never ran"));
    for name in ["ANTHROPIC_API_KEY", "GH_TOKEN", "LOG_LEVEL"] {
        assert!(
            run.env.iter().any(|n| n == name),
            "{name} did not reach box's run"
        );
    }
    let create = calls
        .iter()
        .find(|c| c.args.get(1).map(String::as_str) == Some("create"))
        .unwrap_or_else(|| panic!("no profile create"));
    assert!(
        !create.env.iter().any(|n| n == "ANTHROPIC_API_KEY"),
        "a value reached profile create"
    );
}

#[tokio::test]
async fn no_value_or_box_path_reaches_the_log_an_argument_or_the_profile() {
    let logs = common::logs::logs();
    let bx = Bx::new().await;
    let agent = bx.boxed_agent().await;
    assert_eq!(bx.one_turn(&agent).await, AgentState::Done);
    let profile = bx
        .fake
        .profile_text(&bx.paths.home.join("box"), &profile_name(agent.id));
    assert!(
        profile.contains(&format!(
            "refs/heads/agent/{}",
            &agent.id.0.simple().to_string()[..8]
        )),
        "{profile}"
    );
    // The arguments and the profile: no value, and none of the paths box writes.
    let arguments = bx.fake.calls().into_iter().flat_map(|c| c.args);
    let values = bx.values();
    for text in arguments.chain([profile.clone()]) {
        let never = values.iter().map(String::as_str).chain([
            "5ecret",
            "/path/to/home/box",
            "/path/to/work",
        ]);
        for never in never {
            assert!(!text.contains(never), "{never} in {text}");
        }
    }
    // The box ID is an argument of the history and the clean by design; never in the profile.
    assert!(!profile.contains("b-0000000000000001"), "{profile}");
    // The whole log: this test's own values and folder, which no other test has.
    let all = logs.text();
    for never in bx
        .values()
        .into_iter()
        .chain([bx.person().display().to_string()])
    {
        assert!(!all.contains(&never), "{never} was logged");
    }
    // This agent's lines: no path box writes and no box ID, which every boxed test shares.
    for line in logs.lines_with(&[agent.id.to_string().as_str()]) {
        assert!(
            !line.contains("/path/to/") && !line.contains("b-0000000000000001"),
            "{line}"
        );
    }
}

#[tokio::test]
async fn a_box_error_is_the_turn_s_failure_sentence() {
    let logs = common::logs::logs();
    let bx = Bx::new().await;
    let agent = bx.boxed_agent().await;
    let place = format!("work-{}", bx.mark());
    bx.fake.set(
        "run-error",
        &format!(
            "containment setup failed at {}/{place}",
            bx.person().display()
        ),
    );
    let message = bx.failure_of_turn(&agent).await;
    assert!(message.starts_with("claude exited with "), "{message}");
    assert!(
        message.contains(&format!(
            ". error[B0119]: containment setup failed at ~/{place}"
        )),
        "{message}"
    );
    assert!(
        !message.contains("note[") && !message.contains("/path/to/"),
        "{message}"
    );
    // box's line never reaches the log, masked or not: its place is this test's own, read on the whole log.
    let all = logs.text();
    assert!(
        !all.contains(&place) && !all.contains(&bx.person().display().to_string()),
        "box's line was logged"
    );
    assert!(logs
        .lines_with(&["containment setup failed", &agent.id.to_string()])
        .is_empty());
}

#[tokio::test]
async fn a_refused_profile_is_said_with_the_home_as_tilde_and_never_logged() {
    let logs = common::logs::logs();
    let bx = Bx::new().await;
    bx.fake.set("create-exit", "1");
    let place = format!("claude-{}", bx.mark());
    bx.fake.set(
        "create-error",
        &format!(
            "could not start Claude Code at {}/{place}",
            bx.person().display()
        ),
    );
    let (status, code, sentence) = refusal_of(bx.try_boxed_agent().await);
    assert_eq!((status, code.as_str()), (502, "sandbox_setup_failed"));
    assert_eq!(
        sentence,
        format!(
            "Strands Box could not set up this agent: could not start Claude Code at ~/{place}."
        )
    );
    // No agent was made, so no id keys a line: box's line, masked or not, holds this test's own place.
    let all = logs.text();
    assert!(
        !all.contains(&place) && !all.contains(&bx.person().display().to_string()),
        "box's line was logged"
    );
    assert!(bx
        .store
        .list_agents(false)
        .await
        .unwrap_or_else(|e| panic!("{e}"))
        .is_empty());
}

#[tokio::test]
async fn a_dropped_boxed_turn_terms_box_and_kills_it_after_the_grace() {
    let dir = a_dir();
    let (fake, config, env) = a_box_in(dir.path());
    fake.set("hold-term", "");
    let adapter: Arc<dyn SandboxAdapter> = Arc::new(StrandsBox::new(config.clone()));
    let run = Arc::new(a_run_of(
        adapter,
        an_agent(dir.path(), Isolation::Folder),
        fake.file(),
    ));
    create_profile(fake.file(), &env, &config, &run.agent)
        .await
        .unwrap_or_else(|r| panic!("refused: {:?}", r.code));
    let harness = ClaudeCodeHarness::new(fake_claude());
    let stream = harness
        .run_turn(request_of(&run))
        .await
        .unwrap_or_else(|e| panic!("no turn: {e}"));
    let (boxed, held) = (fake.pid_of("hold.pid"), fake.pid_of("hold.child.pid"));
    // tokio's clock stands still from here until the test moves it; the waits below are real.
    tokio::time::pause();
    drop(stream);
    let start = Instant::now();
    while fake.read("term.log").is_empty() {
        assert!(is_running(&boxed), "box ended before it was asked to stop");
        assert!(start.elapsed() < PATIENCE, "box was never sent TERM");
        let_others_run().await;
    }
    // The clock moves in small steps, each followed by a turn of the others,
    // so the runner's timer is there to be moved whenever it is made. Box
    // ignores TERM: it must be running at every step before its grace has
    // passed. Once the grace and one step have passed the clock stands
    // still, and the KILL and the reaping of both processes are waited for
    // in real time.
    let step = Duration::from_millis(500);
    let mut moved = Duration::ZERO;
    while is_running(&boxed) || is_running(&held) {
        assert!(start.elapsed() < PATIENCE, "box was not killed in time");
        if moved < SANDBOX_STOP_GRACE + step {
            tokio::time::advance(step).await;
            moved += step;
        }
        let_others_run().await;
    }
    assert!(
        moved >= SANDBOX_STOP_GRACE,
        "box was killed after {moved:?}, before its grace of {SANDBOX_STOP_GRACE:?}"
    );
    assert_eq!(
        fake.read("term.log").lines().count(),
        1,
        "TERM came once, first"
    );
    tokio::time::resume();
}

/// The state agent `id`'s turn has ended in, when `live` holds the event
/// that says so.
fn turn_ended(live: &mut broadcast::Receiver<Event>, id: AgentId) -> Option<AgentState> {
    use broadcast::error::TryRecvError;
    loop {
        match live.try_recv() {
            Ok(Event {
                kind: EventKind::AgentUpdated(agent),
                ..
            }) if agent.id == id && matches!(agent.state, AgentState::Done | AgentState::Dead) => {
                return Some(agent.state);
            }
            Ok(_) | Err(TryRecvError::Lagged(_)) => {}
            Err(TryRecvError::Empty) => return None,
            Err(TryRecvError::Closed) => panic!("the bus closed"),
        }
    }
}

/// A boxed agent whose turn gave its result, and whose box then lingers: it
/// ignores TERM, so the daemon's give-up stops it after the grace. Tokio's
/// clock is paused when this returns, and the test moves it.
struct Lingering {
    agent: Agent,
    live: broadcast::Receiver<Event>,
    boxed: String,
    held: String,
    /// The run's folder in box's home.
    folder: PathBuf,
}

async fn a_lingering_turn(bx: &Bx) -> Lingering {
    bx.fake.set("hold-term", "agent");
    let agent = bx.boxed_agent().await;
    let live = match bx.bus.subscribe(None) {
        Ok(subscription) => subscription.live,
        Err(e) => panic!("no subscription: {e:?}"),
    };
    bx.svc
        .send_message(agent.id, "go".into())
        .await
        .unwrap_or_else(|e| panic!("the message was refused: {e}"));
    until_file(&bx.fake.dir().join("hold.pid")).await;
    let (boxed, held) = (bx.fake.pid_of("hold.pid"), bx.fake.pid_of("hold.child.pid"));
    // tokio's clock stands still from here until the test moves it; the waits are real.
    tokio::time::pause();
    Lingering {
        agent,
        live,
        boxed,
        held,
        folder: bx.paths.home.join("box/r/b-0000000000000001"),
    }
}

impl Lingering {
    fn runs(&self) -> bool {
        is_running(&self.boxed) || is_running(&self.held)
    }

    /// Moves the clock by `step`, then gives the others a turn; `moved` says
    /// how far it has been moved. While box runs its folder must be there.
    async fn step(&self, moved: &mut Duration, since: Instant) {
        assert!(
            since.elapsed() < PATIENCE,
            "the clock was moved for too long"
        );
        assert!(
            self.folder.exists() || !self.runs(),
            "a running box's folder was removed"
        );
        let step = Duration::from_millis(500);
        tokio::time::advance(step).await;
        *moved += step;
        let_others_run().await;
    }

    /// Whether either process can still be signalled: one that ended and is
    /// not yet reaped can, and box's own check for a running box can too.
    fn alive(&self) -> bool {
        use rustix::process::{test_kill_process, Pid};
        [&self.boxed, &self.held].iter().any(|pid| {
            let parsed = pid.parse().ok().and_then(Pid::from_raw);
            parsed.is_some_and(|parsed| test_kill_process(parsed).is_ok())
        })
    }

    /// The turn's end, in two phases. The clock moves only until box has
    /// been sent TERM (the stream was given up on). It then stands still
    /// while the after-steps run their real calls and the turn ends, so the
    /// grace cannot pass under them and the first clean always meets a box
    /// that is still being stopped. Returns how far the clock had moved when
    /// TERM was seen.
    async fn until_turn_ends(
        &mut self,
        fake: &FakeBox,
        moved: &mut Duration,
        since: Instant,
    ) -> Duration {
        while fake.read("term.log").is_empty() {
            self.step(moved, since).await;
        }
        let at_term = *moved;
        while turn_ended(&mut self.live, self.agent.id).is_none() {
            assert!(since.elapsed() < PATIENCE, "the turn did not end");
            let_others_run().await;
        }
        at_term
    }

    /// The kill: the clock moves to the grace after TERM and one step more,
    /// then stands still while both processes end and are reaped, in real
    /// time.
    async fn until_killed(&self, moved: &mut Duration, since: Instant, at_term: Duration) {
        while *moved < at_term + SANDBOX_STOP_GRACE + Duration::from_millis(500) {
            self.step(moved, since).await;
        }
        while self.alive() {
            assert!(since.elapsed() < PATIENCE, "box was not killed in time");
            let_others_run().await;
        }
    }
}

fn clean_calls(fake: &FakeBox) -> usize {
    let cleans = fake.calls().into_iter().filter(|call| {
        call.args.first().map(String::as_str) == Some("profile")
            && call.args.get(1).map(String::as_str) == Some("clean")
    });
    cleans.count()
}

#[tokio::test]
async fn a_clean_box_refused_while_a_given_up_program_lingers_is_tried_once_more_after_the_stop() {
    let logs = common::logs::logs();
    let bx = Bx::new().await;
    let mut turn = a_lingering_turn(&bx).await;
    let (mut moved, since) = (Duration::ZERO, Instant::now());
    let at_term = turn.until_turn_ends(&bx.fake, &mut moved, since).await;
    // The clean ran while box was still being stopped, and was refused.
    assert!(turn.runs(), "box had ended with the turn");
    assert!(turn.folder.exists());
    assert_eq!(clean_calls(&bx.fake), 1);
    // Box is killed after its grace; the retry waits from the turn's end,
    // which the clock has not left since TERM.
    turn.until_killed(&mut moved, since, at_term).await;
    let due = CLEAN_AGAIN_AFTER + Duration::from_secs(1);
    while moved - at_term < due {
        turn.step(&mut moved, since).await;
    }
    // The rest is real time: the retry's call is a process.
    let start = Instant::now();
    while turn.folder.exists() {
        assert!(
            start.elapsed() < PATIENCE,
            "the run's folder was never cleaned"
        );
        let_others_run().await;
    }
    assert_eq!(clean_calls(&bx.fake), 2, "one clean, then one more");
    let said = logs.lines_with(&[
        "a Strands Box run was not cleaned",
        &turn.agent.id.to_string(),
    ]);
    assert!(
        said.is_empty(),
        "a clean that worked was said to have failed: {said:?}"
    );
    tokio::time::resume();
}

#[tokio::test]
async fn a_daemon_stop_during_the_wait_ends_the_retry_and_no_box_call_follows() {
    let logs = common::logs::logs();
    let bx = Bx::new().await;
    let mut turn = a_lingering_turn(&bx).await;
    let (mut moved, since) = (Duration::ZERO, Instant::now());
    let at_term = turn.until_turn_ends(&bx.fake, &mut moved, since).await;
    assert_eq!(clean_calls(&bx.fake), 1);
    let calls = bx.fake.calls().len();
    // The stop's own bound is 5 s of tokio's clock, which the idle runtime
    // moves by itself while `shutdown` waits, and the retry's wait is 15 s: a
    // retry that did not end at the stop would make `shutdown` give up and
    // answer false.
    assert!(
        bx.svc.shutdown(Duration::from_secs(5)).await,
        "the stop left a task running"
    );
    assert_eq!(bx.svc.tasks().active_count(), 0);
    // Past the grace and the wait.
    turn.until_killed(&mut moved, since, at_term).await;
    let due = CLEAN_AGAIN_AFTER + Duration::from_secs(1);
    while moved - at_term < due {
        turn.step(&mut moved, since).await;
    }
    // A call that a retry had begun would be a process: give it a second of real time.
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(1) {
        let_others_run().await;
    }
    assert_eq!(bx.fake.calls().len(), calls, "a box call followed the stop");
    assert!(turn.folder.exists(), "the run was cleaned after the stop");
    let said = logs.lines_with(&[
        "a Strands Box run was not cleaned",
        &turn.agent.id.to_string(),
    ]);
    assert!(said.is_empty(), "a stop said more: {said:?}");
    tokio::time::resume();
}

#[tokio::test]
async fn a_refused_grant_deletes_the_profile_it_made_and_runs_no_box_after() {
    let dir = a_dir();
    let (fake, config, _env) = a_box_in(dir.path());
    // A table where the grant writes a key: the grant cannot be written.
    fake.set("profile-extra", "\n[tool.git]\nfilesystem = \"none\"\n");
    let mut agent = a_worktree_agent(dir.path());
    agent.tool = fake.file().to_path_buf();
    let adapter = StrandsBox::new(config.clone());
    let refusal = match adapter.prepare(&agent).await {
        Ok(()) => panic!("the grant was written over a key that is not a table"),
        Err(refusal) => refusal,
    };
    assert_eq!(refusal.code, SandboxCode::SetupFailed);
    assert_eq!(
        refusal.sentence,
        "Strands Box could not set up this agent: its profile could not be read."
    );
    let words: Vec<String> = fake.calls().iter().map(|c| c.args[..2].join(" ")).collect();
    assert_eq!(words, ["profile create", "profile delete"]);
    assert!(!config
        .box_home()
        .join("profiles")
        .join(profile_name(agent.id))
        .exists());
}

#[tokio::test]
async fn the_adapter_s_sweep_is_the_start_sweep_over_the_file_it_was_given() {
    let dir = a_dir();
    let (fake, mut config, env) = a_box_in(dir.path());
    let closed = an_agent(dir.path(), Isolation::Folder);
    create_profile(fake.file(), &env, &config, &closed)
        .await
        .unwrap_or_else(|r| panic!("refused: {:?}", r.code));
    let before = fake.calls().len();
    // The adapter runs the file it is handed, never a `box` it finds on the
    // PATH it gives box.
    let on_path = fake.file().parent().map(Path::to_path_buf);
    let on_path = on_path.unwrap_or_else(|| panic!("fake-box has no folder"));
    config.env = snapshot(&[("PATH", &format!("{}:/usr/bin:/bin", on_path.display()))]);
    StrandsBox::new(config.clone())
        .sweep(fake.file(), &[])
        .await;
    let calls = fake.calls();
    assert_eq!(
        calls[before].args,
        ["profile", "delete", &profile_name(closed.id), "--no-ask"]
    );
    assert!(!config
        .box_home()
        .join("profiles")
        .join(profile_name(closed.id))
        .exists());
}

/// A plugin manager over the embedded plugins alone (the real Strands Box
/// manifest among them), its finder reading `bin`, which may hold a stand-in
/// `box`; given the adapters' words.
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

/// Strands Box's adapter words, as the daemon's adapter gives them. The
/// adapter is never called here.
fn strands_box_adapters() -> Vec<AdapterWords> {
    let dir = a_dir();
    let config = BoxConfig {
        home: dir.path().join("home"),
        user_home: None,
        env: Vec::new(),
    };
    SandboxAdapters::default()
        .with(SandboxKind::StrandsBox, Arc::new(StrandsBox::new(config)))
        .words()
}

#[tokio::test]
async fn the_plugin_manager_never_runs_box() {
    let dir = a_dir();
    let fake = FakeBox::new(dir.path());
    let plugins =
        a_manager_with_embedded_plugins(dir.path().join("bin"), strands_box_adapters()).await;
    let state = plugins
        .command_state(STRANDS_BOX_PLUGIN_ID, "box")
        .await
        .unwrap_or_else(|e| panic!("the state was refused: {e}"));
    assert_eq!(
        state,
        CommandState::UnknownVersion {
            path: fake.file().to_path_buf()
        }
    );
    let checked = plugins
        .checked_commands(STRANDS_BOX_PLUGIN_ID, Duration::ZERO)
        .await
        .unwrap_or_else(|e| panic!("the check was refused: {e}"));
    assert!(
        matches!(
            checked.states.as_slice(),
            [(name, CommandState::UnknownVersion { .. })] if name == "box"
        ),
        "{:?}",
        checked.states
    );
    assert!(fake.calls().is_empty(), "the plugin manager ran box");
}
