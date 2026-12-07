//! Making an agent in a container: the checks in their order, the volumes, the clone, the folder
//! and the row, over an agent service whose turns run through the real `Programs` harness and
//! whose engine is a copy of `fake-docker`. No real `docker`, `claude`, `agy` or `codex` runs: the
//! program service looks for no program on this computer, and the clone is made from a bare
//! repository of the test's own folder, reached through the fake's `remotes` file.
#![cfg(unix)]

mod common;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use smithagents_core::agent::{AddSourceControl, Agent, AgentProgram, Isolation, Repo};
use smithagents_core::event::{Event, EventKind};
use smithagents_core::intent::{AgentDefaults, ContainerSettings, IsolationSettings};
use smithagents_core::program::EngineState;
use smithagents_plugin_host::{CommandFinder, Secret, StaticSecrets};
use smithagents_server::engine::check::{image_missing, NOT_RUNNING};
use smithagents_server::engine::container::{
    home_label, volume_create_args, ContainerNames, Labels,
};
use smithagents_server::engine::lookup::EngineLookup;
use smithagents_server::engine::ContainerEngine;
use smithagents_server::events::{DeltaHub, EventBus};
use smithagents_server::harness::programs::Programs;
use smithagents_server::paths::Paths;
use smithagents_server::plugins::{embedded_plugins, ManagerConfig, PluginManager};
use smithagents_server::programs::ProgramService;
use smithagents_server::repo_coord::RepoCoordinator;
use smithagents_server::secrets::{AgentEnv, AgentEnvSource, GitCredential};
use smithagents_server::service::{
    env_collision, AgentService, AgentServiceConfig, CreateAgentOptions, ServiceError,
};
use smithagents_server::store::Store;
use smithagents_server::tasks::TaskScope;
use smithagents_test_support::{FakeDocker, FakeDockerCall};
use tempfile::TempDir;

/// Upper bound for anything the tests wait on; only guards against a hang.
const WAIT: Duration = Duration::from_secs(10);
/// The image the built-in default names.
const IMAGE: &str = "smithagents-agent:1";
/// The remote every `Remote::Https` repository names.
const REMOTE_URL: &str = "https://example.invalid/octo/alpha.git";
/// A push token a leak would show.
const PUSH_TOKEN: &str = "5ecret-push-token-77";

/// An agent service whose turns run through the real `Programs` harness, over a program service
/// with no program found on this computer and an engine on a copy of fake-docker; the agents'
/// environment and push credential come from `GivenEnv`. A repository whose origin is
/// `https://example.invalid/octo/alpha.git` is reached through the fake's `remotes` as the bare
/// repository `<tmp>/remote.git`.
struct Cx {
    tmp: TempDir,
    fake: FakeDocker,
    store: Store,
    bus: EventBus,
    paths: Paths,
    programs: ProgramService,
    plugins: PluginManager,
    env: GivenEnv,
    svc: AgentService,
    /// How many repositories were made, for their folders' names.
    made: AtomicUsize,
}

/// Switchable answers for `agent_env` and `container_git`; starts with
/// `CLAUDE_CODE_OAUTH_TOKEN=sa-oauth-4e1d` and no credential.
#[derive(Clone)]
struct GivenEnv {
    vars: Arc<Mutex<Vec<(String, String)>>>,
    git: Arc<Mutex<Option<GitAnswer>>>,
}

/// A push credential's user and token, or the sentence that says why it does not resolve.
type GitAnswer = Result<(String, String), String>;

impl GivenEnv {
    fn new() -> GivenEnv {
        GivenEnv {
            vars: Arc::new(Mutex::new(vec![(
                "CLAUDE_CODE_OAUTH_TOKEN".into(),
                "sa-oauth-4e1d".into(),
            )])),
            git: Arc::default(),
        }
    }

    /// The variables `agent_env` answers from now on.
    fn set(&self, vars: &[(&str, &str)]) {
        *self.vars.lock().unwrap_or_else(PoisonError::into_inner) = vars
            .iter()
            .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
            .collect();
    }

    /// `container_git` answers this credential from now on.
    fn give_git(&self, user: &str, token: &str) {
        *self.git.lock().unwrap_or_else(PoisonError::into_inner) =
            Some(Ok((user.to_owned(), token.to_owned())));
    }

    /// `container_git` fails with `sentence` from now on.
    fn fail_git(&self, sentence: &str) {
        *self.git.lock().unwrap_or_else(PoisonError::into_inner) = Some(Err(sentence.to_owned()));
    }
}

#[async_trait]
impl AgentEnvSource for GivenEnv {
    async fn agent_env(&self) -> Result<AgentEnv, String> {
        let vars = self.vars.lock().unwrap_or_else(PoisonError::into_inner);
        Ok(AgentEnv::new(
            vars.iter()
                .map(|(name, value)| (name.clone(), Secret::new(value.as_str())))
                .collect(),
        ))
    }

    async fn container_git(&self) -> Result<Option<GitCredential>, String> {
        let given = self.git.lock().unwrap_or_else(PoisonError::into_inner);
        match given.clone() {
            None => Ok(None),
            Some(Ok((user, token))) => Ok(Some(GitCredential {
                user,
                token: Secret::new(token),
            })),
            Some(Err(sentence)) => Err(sentence),
        }
    }
}

/// How a repository's `origin` is set.
#[derive(Clone, Copy, PartialEq)]
enum Remote {
    None,
    Https,
    Ssh,
}

async fn container_fixture() -> Cx {
    let tmp = TempDir::new().unwrap_or_else(|e| panic!("no temporary folder: {e}"));
    let store = Store::open_in_memory()
        .await
        .unwrap_or_else(|e| panic!("no store: {e}"));
    let bus = EventBus::new(256);
    let tasks = TaskScope::new();
    let paths = Paths {
        home: tmp.path().join("home"),
    };
    paths
        .ensure_dirs()
        .unwrap_or_else(|e| panic!("no home: {e}"));
    let fake = FakeDocker::new(&tmp.path().join("engine"));
    fake.set("images", &format!("{IMAGE}\n"));
    let bare = tmp.path().join("remote.git");
    std::fs::create_dir_all(&bare).unwrap_or_else(|e| panic!("no remote folder: {e}"));
    common::git(&bare, &["init", "--bare", "-b", "main"]);
    fake.set("remotes", &format!("{REMOTE_URL} {}\n", bare.display()));
    // No program is found on this computer: the folder is empty.
    let program_bin = tmp.path().join("program-bin");
    std::fs::create_dir_all(&program_bin).unwrap_or_else(|e| panic!("no program folder: {e}"));
    let plugins = PluginManager::start(
        store.clone(),
        bus.clone(),
        Arc::new(StaticSecrets(Default::default())),
        embedded_plugins(),
        ManagerConfig {
            commands: CommandFinder::new(vec![program_bin]),
            ..ManagerConfig::default()
        },
    )
    .await
    .unwrap_or_else(|e| panic!("no plugin manager: {e}"));
    let engine = ContainerEngine::new(EngineLookup::flagged(fake.file()), store.clone());
    let programs = ProgramService::new(plugins.clone()).with_engine(engine);
    let env = GivenEnv::new();
    let svc = AgentService::new(AgentServiceConfig {
        store: store.clone(),
        bus: bus.clone(),
        deltas: DeltaHub::new(),
        harness: Arc::new(Programs::new(programs.clone(), tasks.clone())),
        paths: paths.clone(),
        quiet_after: Duration::from_secs(3600),
        tasks,
        repo_coord: RepoCoordinator::new(store.clone(), paths.clone()),
        limits: None,
        programs: Some(programs.clone()),
        agent_env: Some(Arc::new(env.clone())),
    });
    Cx {
        tmp,
        fake,
        store,
        bus,
        paths,
        programs,
        plugins,
        env,
        svc,
        made: AtomicUsize::new(0),
    }
}

impl Cx {
    /// A git repository registered with source control, on `main`; `origin` per `remote`.
    async fn repo(&self, remote: Remote) -> Repo {
        self.repo_on(remote, "main").await
    }

    /// [`Cx::repo`] with `branch` checked out in place of `main` (the remote has `main` only).
    async fn repo_on(&self, remote: Remote, branch: &str) -> Repo {
        let n = self.made.fetch_add(1, Ordering::Relaxed);
        let dir = self.tmp.path().join(format!("alpha-{n}"));
        common::init_repo(&dir);
        common::git(&dir, &["config", "user.name", "Octo Repo"]);
        common::git(&dir, &["config", "user.email", "octo@example.com"]);
        let origin = match remote {
            Remote::None => None,
            Remote::Https => Some(REMOTE_URL),
            Remote::Ssh => Some("git@example.invalid:octo/alpha.git"),
        };
        if let Some(url) = origin {
            common::git(&dir, &["remote", "add", "origin", url]);
        }
        if remote == Remote::Https {
            let bare = self.tmp.path().join("remote.git");
            let bare = bare.to_string_lossy();
            common::git(&dir, &["push", "--force", bare.as_ref(), "main"]);
        }
        if branch != "main" {
            common::git(&dir, &["branch", "-m", "main", branch]);
        }
        self.svc
            .add_repo(&dir, AddSourceControl::Git)
            .await
            .unwrap_or_else(|e| panic!("could not add the repository: {e}"))
    }

    /// A folder with no source control.
    async fn plain_repo(&self) -> Repo {
        let dir = self.tmp.path().join("plain");
        std::fs::create_dir_all(&dir).unwrap_or_else(|e| panic!("no plain folder: {e}"));
        self.svc
            .add_repo(&dir, AddSourceControl::None)
            .await
            .unwrap_or_else(|e| panic!("could not add the folder: {e}"))
    }

    /// An agent of `program` in a container.
    async fn create(&self, repo: &Repo, program: AgentProgram) -> Result<Agent, ServiceError> {
        self.svc
            .create_agent_with(
                repo.id,
                CreateAgentOptions {
                    program,
                    isolation: Isolation::Container,
                    ..CreateAgentOptions::default()
                },
            )
            .await
    }

    /// A container agent that asks to start from the local branch `base`.
    async fn create_from(&self, repo: &Repo, base: &str) -> Result<Agent, ServiceError> {
        self.svc
            .create_agent_with(
                repo.id,
                CreateAgentOptions {
                    base: Some(base.into()),
                    isolation: Isolation::Container,
                    ..CreateAgentOptions::default()
                },
            )
            .await
    }

    fn names(&self, agent: &Agent) -> ContainerNames {
        ContainerNames::of(agent.id)
    }

    /// The folder of the fake's volume `name`.
    fn volume(&self, name: &str) -> PathBuf {
        self.fake.dir().join("volumes").join(name)
    }

    /// The recorded calls whose first word is `word`.
    fn calls_of(&self, word: &str) -> Vec<FakeDockerCall> {
        self.fake
            .calls()
            .into_iter()
            .filter(|call| call.args.first().map(String::as_str) == Some(word))
            .collect()
    }

    /// The setup container's recorded run for `agent`.
    fn setup_call(&self, agent: &Agent) -> FakeDockerCall {
        let name = self.names(agent).setup;
        self.fake
            .calls()
            .into_iter()
            .find(|call| name_of(call) == Some(name.as_str()))
            .unwrap_or_else(|| panic!("no run of {name} was recorded"))
    }
}

/// The argument after `--name` of a recorded `run`.
fn name_of(call: &FakeDockerCall) -> Option<&str> {
    let at = call.args.iter().position(|arg| arg == "--name")?;
    call.args.get(at + 1).map(String::as_str)
}

/// A refusal's code and sentence; an agent that was made is a failure of the test.
fn refusal(result: Result<Agent, ServiceError>) -> (String, String) {
    match result {
        Ok(agent) => panic!("an agent was made, {}: a refusal was expected", agent.name),
        Err(e) => (e.status_and_code().1.to_owned(), e.to_string()),
    }
}

fn assert_code(result: Result<Agent, ServiceError>, code: &str) {
    assert_eq!(refusal(result).0, code);
}

/// What git prints for `args` in `dir`, trimmed.
fn git_out(dir: &Path, args: &[&str]) -> String {
    let out = std::process::Command::new("git")
        .args(args)
        .current_dir(dir)
        .env("LC_ALL", "C")
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .output()
        .unwrap_or_else(|e| panic!("could not run git: {e}"));
    assert!(
        out.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_owned()
}

async fn next_kind(events: &mut tokio::sync::broadcast::Receiver<Event>) -> EventKind {
    tokio::time::timeout(WAIT, events.recv())
        .await
        .unwrap_or_else(|_| panic!("no event in time"))
        .unwrap_or_else(|e| panic!("the bus closed: {e}"))
        .kind
}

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

/// Waits for `pid_file`, reads the process id in it and waits, at most 5 s, until that process is
/// gone or a zombie not reaped yet. A process still running is killed before the test fails, so
/// no `sleep 600` is left behind.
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

/// The agent defaults naming `image` for a container.
async fn name_image(cx: &Cx, image: &str) {
    let defaults = AgentDefaults {
        isolation: IsolationSettings {
            container: ContainerSettings {
                image: Some(image.into()),
                ..ContainerSettings::default()
            },
            ..IsolationSettings::default()
        },
        ..AgentDefaults::default()
    };
    cx.store
        .set_setting("agent_defaults", &defaults)
        .await
        .unwrap_or_else(|e| panic!("could not save the defaults: {e}"));
}

/// The clone in `agent`'s work volume is the remote's default branch with the agent's branch
/// checked out, the repository's identity and the remote as the repository names it.
fn assert_cloned(cx: &Cx, agent: &Agent) {
    let work = cx.volume(&cx.names(agent).work);
    let branch = agent
        .branch
        .clone()
        .unwrap_or_else(|| panic!("a container agent has a branch"));
    assert!(branch.starts_with("agent/mercury-"), "{branch}");
    assert_eq!(
        git_out(&work, &["rev-parse", "--abbrev-ref", "HEAD"]),
        branch
    );
    // The repository's own identity, read from the clone's own configuration (the default
    // identity is `SmithAgents agent`).
    assert_eq!(
        git_out(&work, &["config", "--local", "user.name"]),
        "Octo Repo"
    );
    assert_eq!(
        git_out(&work, &["config", "--local", "user.email"]),
        "octo@example.com"
    );
    assert_eq!(git_out(&work, &["remote", "get-url", "origin"]), REMOTE_URL);
}

/// The volumes were created with the agent's labels, and the setup container ran by names alone.
fn assert_made_by_name(cx: &Cx, agent: &Agent) {
    let names = cx.names(agent);
    let labels = Labels {
        home: home_label(&cx.paths.home),
        agent: agent.id,
    };
    let calls = cx.fake.calls();
    for volume in [&names.work, &names.home] {
        assert!(
            calls
                .iter()
                .any(|c| c.args == volume_create_args(&labels, volume)),
            "no `volume create` of {volume}"
        );
    }
    assert!(cx.volume(&names.home).is_dir());
    let setup = cx.setup_call(agent);
    assert!(setup
        .args
        .windows(2)
        .any(|w| w == ["-e", "GIT_TERMINAL_PROMPT"]));
    assert!(
        !setup.args.iter().any(|a| a == "SMITHAGENTS_GIT_TOKEN"),
        "no credential, none handed"
    );
}

#[tokio::test]
async fn a_container_agent_is_made_with_its_volumes_its_clone_and_its_row() {
    let cx = container_fixture().await;
    let repo = cx.repo(Remote::Https).await;
    let mut events = cx
        .bus
        .subscribe(None)
        .unwrap_or_else(|e| panic!("no subscription: {e}"))
        .live;
    let agent = cx
        .create(&repo, AgentProgram::ClaudeCode)
        .await
        .unwrap_or_else(|e| panic!("the agent was refused: {e}"));
    assert_eq!(
        (agent.isolation, agent.delivery.as_ref()),
        (Isolation::Container, None)
    );
    assert_eq!(agent.worktree_path, cx.paths.agent_container_dir(agent.id));
    assert!(
        agent.worktree_path.is_dir()
            && agent
                .worktree_path
                .read_dir()
                .is_ok_and(|mut d| d.next().is_none())
    );
    assert_cloned(&cx, &agent);
    assert_made_by_name(&cx, &agent);
    let stored = cx
        .store
        .get_agent(agent.id)
        .await
        .unwrap_or_else(|e| panic!("no row: {e}"));
    assert_eq!(
        stored.map(|a| (a.isolation, a.branch)),
        Some((Isolation::Container, agent.branch.clone()))
    );
    assert!(matches!(next_kind(&mut events).await, EventKind::AgentCreated(a) if a.id == agent.id));
    // The engine is wanted now: the programs status shows what `ready` found.
    assert_eq!(
        cx.programs.status().await.container_engine.state,
        EngineState::Ready
    );
}

#[tokio::test]
async fn refusals_come_in_the_design_s_order_and_run_nothing_early() {
    let cx = container_fixture().await;
    let (plain, none) = (cx.plain_repo().await, cx.repo(Remote::None).await);
    let (ssh, https) = (cx.repo(Remote::Ssh).await, cx.repo(Remote::Https).await);
    // Every later condition is broken too: no image, the engine not running, no sign-in, a
    // collision.
    cx.fake.set("state", "not_running");
    cx.fake.set("images", "");
    cx.env
        .set(&[("DOCKER_HOST", "unix:///path/to/docker.sock")]);
    cx.plugins
        .set_enabled("claude-code", false)
        .await
        .unwrap_or_else(|e| panic!("could not turn the plugin off: {e}"));
    assert_code(
        cx.create(&plain, AgentProgram::ClaudeCode).await,
        "program_unavailable",
    );
    cx.plugins
        .set_enabled("claude-code", true)
        .await
        .unwrap_or_else(|e| panic!("could not turn the plugin on: {e}"));
    assert_code(
        cx.create(&plain, AgentProgram::ClaudeCode).await,
        "needs_source_control",
    );
    assert_code(
        cx.create_from(&https, "main").await,
        "container_from_branch",
    );
    assert_code(
        cx.create(&none, AgentProgram::ClaudeCode).await,
        "needs_remote",
    );
    assert_code(
        cx.create(&ssh, AgentProgram::ClaudeCode).await,
        "remote_not_https",
    );
    assert_eq!(
        refusal(cx.create(&https, AgentProgram::Agy).await),
        (
            "container_program_unsupported".into(),
            "agy does not run in a container yet. Choose Claude Code, or a worktree.".into()
        )
    );
    // While the engine is not running every call fails and is recorded: none was made.
    assert!(
        cx.fake.calls().is_empty(),
        "nothing before the engine's check runs docker"
    );
    refusals_after_the_engine_check(&cx, &https).await;
}

/// The refusals of checks 6 to 8, each with the one before it fixed.
async fn refusals_after_the_engine_check(cx: &Cx, https: &Repo) {
    assert_eq!(
        refusal(cx.create(https, AgentProgram::ClaudeCode).await),
        ("container_unavailable".into(), NOT_RUNNING.into())
    );
    // Never "": the fake exits 99 on a state it does not know.
    cx.fake.set("state", "ready");
    assert_eq!(
        refusal(cx.create(https, AgentProgram::ClaudeCode).await),
        ("container_image_missing".into(), image_missing(IMAGE))
    );
    cx.fake.set("images", &format!("{IMAGE}\n"));
    assert_code(
        cx.create(https, AgentProgram::ClaudeCode).await,
        "container_sign_in_needs_token",
    );
    cx.env.set(&[
        ("DOCKER_HOST", "unix:///path/to/docker.sock"),
        ("CLAUDE_CODE_OAUTH_TOKEN", "t"),
    ]);
    let collided = cx.create(https, AgentProgram::ClaudeCode).await;
    let shown = format!("{collided:?}");
    assert_eq!(refusal(collided).1, env_collision("DOCKER_HOST"));
    assert!(
        !shown.contains("DOCKER_HOST"),
        "a refusal's Debug prints its code only: {shown}"
    );
    let calls = cx.fake.calls();
    assert!(
        calls.iter().all(|c| matches!(
            c.args.first().map(String::as_str),
            Some("version" | "image")
        )),
        "only the engine's check ran: {calls:?}"
    );
    let open = cx.store.list_agents(true).await;
    assert!(open.is_ok_and(|agents| agents.is_empty()));
    let containers = cx.paths.containers_dir();
    assert!(!containers.exists() || containers.read_dir().is_ok_and(|mut d| d.next().is_none()));
}

#[tokio::test]
async fn a_clone_that_fails_takes_back_what_was_made() {
    let cx = container_fixture().await;
    let repo = cx.repo(Remote::Https).await;
    let missing = cx.tmp.path().join("no-such-remote.git");
    cx.fake
        .set("remotes", &format!("{REMOTE_URL} {}\n", missing.display()));
    let (code, sentence) = refusal(cx.create(&repo, AgentProgram::ClaudeCode).await);
    assert_eq!(code, "container_clone_failed");
    assert!(
        sentence.starts_with("The clone of the repository failed: ") && sentence.ends_with('.'),
        "{sentence}"
    );
    assert!(sentence.len() <= "The clone of the repository failed: .".len() + 200);
    assert!(
        cx.fake.calls().iter().any(|c| c.args.starts_with(&[
            "volume".into(),
            "rm".into(),
            "-f".into()
        ])),
        "the volumes were removed"
    );
    let volumes = std::fs::read_dir(cx.fake.dir().join("volumes"));
    assert!(volumes.is_ok_and(|mut d| d.next().is_none()));
    assert!(cx
        .store
        .list_agents(true)
        .await
        .is_ok_and(|agents| agents.is_empty()));
    let containers = cx.paths.containers_dir();
    assert!(!containers.exists() || containers.read_dir().is_ok_and(|mut d| d.next().is_none()));
    let bare = cx.tmp.path().join("remote.git");
    cx.fake
        .set("remotes", &format!("{REMOTE_URL} {}\n", bare.display()));
    let again = cx.create(&repo, AgentProgram::ClaudeCode).await;
    assert_eq!(
        again.map(|a| a.name).ok().as_deref(),
        Some("Mercury"),
        "the name was given back"
    );
    // Two agents of one image, one check of the engine: the second creation used the answer the
    // first one's check left.
    assert_eq!(cx.calls_of("version").len(), 1);
    assert_eq!(cx.calls_of("image").len(), 1);
}

#[tokio::test]
async fn the_creation_lock_is_not_held_while_a_clone_runs() {
    let cx = container_fixture().await;
    let repo = cx.repo(Remote::Https).await;
    cx.fake.set("hang", "run");
    let cloning = tokio::spawn({
        let (svc, id) = (cx.svc.clone(), repo.id);
        async move {
            svc.create_agent_with(
                id,
                CreateAgentOptions {
                    isolation: Isolation::Container,
                    ..CreateAgentOptions::default()
                },
            )
            .await
        }
    });
    wait_for_file(&cx.fake.dir().join("hang.pid")).await;
    let other = tokio::time::timeout(Duration::from_secs(5), cx.svc.create_agent(repo.id))
        .await
        .unwrap_or_else(|_| panic!("the creation lock is held while the clone runs"))
        .unwrap_or_else(|e| panic!("the second agent was refused: {e}"));
    assert_eq!(other.name, "Venus", "the name being made counts as taken");
    // The daemon's own engine holds the setup container while it runs, and a stop removes it.
    let engine = cx
        .programs
        .engine()
        .cloned()
        .unwrap_or_else(|| panic!("the program service has an engine"));
    let held = engine.in_flight().names();
    assert!(
        held.len() == 1 && held[0].ends_with("-setup"),
        "the setup container is in flight: {held:?}"
    );
    assert_eq!(engine.remove_in_flight().await, 1);
    assert!(engine.in_flight().names().is_empty());
    // Let the held clone end, so the making finishes.
    kill_pid(&cx.fake.dir().join("hang.child.pid"));
    let made = tokio::time::timeout(WAIT, cloning)
        .await
        .unwrap_or_else(|_| panic!("the making did not end"))
        .unwrap_or_else(|e| panic!("the making task failed: {e}"));
    assert_eq!(made.map(|a| a.name).ok().as_deref(), Some("Mercury"));
    wait_until_gone(&cx.fake.dir().join("hang.child.pid")).await;
}

/// Ends the process whose id `pid_file` holds.
fn kill_pid(pid_file: &Path) {
    let pid = std::fs::read_to_string(pid_file)
        .unwrap_or_else(|e| panic!("no process id: {e}"))
        .trim()
        .to_owned();
    let _ = std::process::Command::new("kill")
        .args(["-9", &pid])
        .status();
}

/// Starts a container making that the fake holds in its clone; returns once it is held, with the
/// request dropped (as a client that disconnects drops it).
async fn drop_the_request_mid_clone(cx: &Cx, repo: &Repo) {
    cx.fake.set("hang", "run");
    let request = tokio::spawn({
        let (svc, id) = (cx.svc.clone(), repo.id);
        async move {
            svc.create_agent_with(
                id,
                CreateAgentOptions {
                    isolation: Isolation::Container,
                    ..CreateAgentOptions::default()
                },
            )
            .await
        }
    });
    wait_for_file(&cx.fake.dir().join("hang.pid")).await;
    request.abort();
    assert!(request.await.is_err(), "the request was dropped");
}

async fn wait_for_agents(cx: &Cx, count: usize) {
    let deadline = Instant::now() + WAIT;
    loop {
        let agents = cx.store.list_agents(true).await.map(|a| a.len());
        if agents.is_ok_and(|n| n == count) {
            return;
        }
        assert!(Instant::now() < deadline, "no {count} agents in time");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

fn volumes_left(cx: &Cx) -> usize {
    std::fs::read_dir(cx.fake.dir().join("volumes")).map_or(0, |d| d.count())
}

#[tokio::test]
async fn a_dropped_request_does_not_cut_a_making_that_then_ends() {
    let cx = container_fixture().await;
    let repo = cx.repo(Remote::Https).await;
    drop_the_request_mid_clone(&cx, &repo).await;
    kill_pid(&cx.fake.dir().join("hang.child.pid"));
    wait_for_agents(&cx, 1).await;
    // Its row is stored and its two volumes (each with a labels file) are kept.
    assert_eq!(volumes_left(&cx), 4);
}

#[tokio::test]
async fn a_dropped_request_does_not_leave_the_volumes_of_a_making_that_fails() {
    let cx = container_fixture().await;
    let repo = cx.repo(Remote::Https).await;
    drop_the_request_mid_clone(&cx, &repo).await;
    wait_for_file(&cx.fake.dir().join("hang.child.pid")).await;
    kill_pid(&cx.fake.dir().join("hang.pid"));
    kill_pid(&cx.fake.dir().join("hang.child.pid"));
    wait_until("the volumes were taken back", WAIT, || {
        volumes_left(&cx) == 0
    })
    .await;
    assert!(cx
        .store
        .list_agents(true)
        .await
        .is_ok_and(|agents| agents.is_empty()));
    let third = cx.svc.create_agent(repo.id).await;
    assert_eq!(third.map(|a| a.name).ok().as_deref(), Some("Mercury"));
}

#[tokio::test]
async fn a_branch_that_is_not_a_branch_name_is_refused_before_anything_is_made() {
    let cx = container_fixture().await;
    let repo = cx.repo(Remote::Https).await;
    for branch in ["-x", "a..b", &"b".repeat(5000)] {
        let result = cx
            .svc
            .create_agent_with(
                repo.id,
                CreateAgentOptions {
                    branch: Some(branch.to_owned()),
                    isolation: Isolation::Container,
                    ..CreateAgentOptions::default()
                },
            )
            .await;
        assert_code(result, "invalid_branch");
    }
    assert!(cx.fake.calls().is_empty(), "nothing ran");
}

#[tokio::test]
async fn the_making_waits_for_the_start_s_sweep() {
    let cx = container_fixture().await;
    let repo = cx.repo(Remote::Https).await;
    let engine = cx
        .programs
        .engine()
        .cloned()
        .unwrap_or_else(|| panic!("the program service has an engine"));
    let gate = engine.begin_sweep();
    let making = tokio::spawn({
        let (svc, id) = (cx.svc.clone(), repo.id);
        async move {
            svc.create_agent_with(
                id,
                CreateAgentOptions {
                    isolation: Isolation::Container,
                    ..CreateAgentOptions::default()
                },
            )
            .await
        }
    });
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert!(!making.is_finished(), "the making waits for the sweep");
    assert!(
        cx.fake.calls().is_empty(),
        "nothing ran while the sweep held its gate"
    );
    drop(gate);
    let made = tokio::time::timeout(WAIT, making)
        .await
        .unwrap_or_else(|_| panic!("the making did not go on after the sweep"))
        .unwrap_or_else(|e| panic!("the making task failed: {e}"));
    assert!(made.is_ok(), "the agent was made after the sweep");
}

#[tokio::test]
async fn the_run_s_image_is_the_one_the_engine_answered_for() {
    let cx = container_fixture().await;
    let repo = cx.repo(Remote::Https).await;
    name_image(&cx, "team/agent:2").await;
    cx.fake.set("images", "team/agent:2\n");
    let first = cx.create(&repo, AgentProgram::ClaudeCode).await;
    let second = cx.create(&repo, AgentProgram::ClaudeCode).await;
    let (first, second) = (
        first.unwrap_or_else(|e| panic!("the first was refused: {e}")),
        second.unwrap_or_else(|e| panic!("the second was refused: {e}")),
    );
    for agent in [&first, &second] {
        let setup = cx.setup_call(agent);
        assert!(
            setup.args.windows(2).any(|w| w == ["team/agent:2", "sh"]),
            "the setup runs the named image: {:?}",
            setup.args
        );
    }
    // The engine was asked about the named image once, for both agents.
    let inspected: Vec<_> = cx.calls_of("image");
    assert_eq!(inspected.len(), 1);
    assert_eq!(
        inspected[0].args.last().map(String::as_str),
        Some("team/agent:2")
    );
    assert_eq!(cx.calls_of("version").len(), 1);
}

#[tokio::test]
async fn a_push_credential_reaches_the_clone_by_name_only() {
    let cx = container_fixture().await;
    let repo = cx.repo(Remote::Https).await;
    cx.env.give_git("octo-bot", PUSH_TOKEN);
    let agent = cx
        .create(&repo, AgentProgram::ClaudeCode)
        .await
        .unwrap_or_else(|e| panic!("the agent was refused: {e}"));
    let setup = cx.setup_call(&agent);
    for name in [
        "GIT_TERMINAL_PROMPT",
        "SMITHAGENTS_GIT_TOKEN",
        "SMITHAGENTS_GIT_USER",
    ] {
        assert!(
            setup.args.windows(2).any(|w| w == ["-e", name]),
            "{name} is handed by name"
        );
        assert!(
            setup.env.iter().any(|n| n == name),
            "{name} is in the run's environment"
        );
    }
    for arg in &setup.args {
        assert!(
            !arg.contains(PUSH_TOKEN) && !arg.contains("octo-bot"),
            "a value is on the command line: {arg}"
        );
    }
}

#[tokio::test]
async fn a_push_credential_that_does_not_resolve_refuses_before_anything_is_made() {
    let cx = container_fixture().await;
    let repo = cx.repo(Remote::Https).await;
    let sentence = "the push credential could not be put together: container_git.token (its \
                    variable is not set). See Settings, Secrets.";
    cx.env.fail_git(sentence);
    let (code, said) = refusal(cx.create(&repo, AgentProgram::ClaudeCode).await);
    assert_eq!(
        (code.as_str(), said.as_str()),
        ("agent_env_unresolved", sentence)
    );
    let calls = cx.fake.calls();
    assert!(
        calls.iter().all(|c| matches!(
            c.args.first().map(String::as_str),
            Some("version" | "image")
        )),
        "nothing was made: {calls:?}"
    );
}

#[tokio::test]
async fn a_failed_clone_s_line_is_masked_with_the_push_token() {
    let cx = container_fixture().await;
    // The remote has no branch of this name, and git says so in its last line.
    let repo = cx
        .repo_on(Remote::Https, &format!("gone-{PUSH_TOKEN}"))
        .await;
    cx.env.give_git("octo-bot", PUSH_TOKEN);
    let (code, sentence) = refusal(cx.create(&repo, AgentProgram::ClaudeCode).await);
    assert_eq!(code, "container_clone_failed");
    assert!(
        sentence.contains("gone-[SMITHAGENTS_GIT_TOKEN] not found"),
        "{sentence}"
    );
    assert!(!sentence.contains(PUSH_TOKEN), "{sentence}");
}
