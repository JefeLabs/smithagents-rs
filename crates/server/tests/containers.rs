//! Making an agent in a container: the checks in their order, the volumes, the clone, the folder
//! and the row, over an agent service whose turns run through the real `Programs` harness and
//! whose engine is a copy of `fake-docker`. No real `docker`, `claude`, `agy` or `codex` runs: the
//! program service looks for no program on this computer, and the clone is made from a bare
//! repository of the test's own folder, reached through the fake's `remotes` file.
#![cfg(unix)]

mod common;

use std::ffi::OsStr;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use chrono::{TimeDelta, Utc};
use smithagents_core::agent::{
    AddSourceControl, Agent, AgentProgram, AgentState, DeliverAnswer, Isolation, Repo, Role,
    TurnMode, INVALID_ISOLATION, KEY_SOURCE_NOTICE,
};
use smithagents_core::event::{Event, EventKind};
use smithagents_core::ids::{AgentId, IntentId, ItemId};
use smithagents_core::intent::{
    AgentDefaults, ContainerSettings, Content, Intent, IntentKind, IntentState, IntentVersion,
    IsolationSettings, Item, ItemStatus, Phase, Seed, SeedSource, VersionAuthor,
};
use smithagents_core::program::{EngineState, HoldReason};
use smithagents_core::sandbox::SandboxKind;
use smithagents_plugin_host::{CommandFinder, Secret, StaticSecrets};
use smithagents_server::brief::CONTAINER_SYSTEM_APPEND;
use smithagents_server::engine::check::{image_missing, NOT_RUNNING};
use smithagents_server::engine::container::{
    home_label, volume_create_args, ContainerNames, Labels, PUSH_SCRIPT, SETUP_SCRIPT,
};
use smithagents_server::engine::lookup::EngineLookup;
use smithagents_server::engine::{sweep_at_start, ContainerEngine, Swept};
use smithagents_server::events::{DeltaHub, EventBus};
use smithagents_server::git::{helper_config, CREDENTIAL_HELPER};
use smithagents_server::harness::programs::Programs;
use smithagents_server::harness::Harness;
use smithagents_server::intents::{IntentService, IntentServiceConfig, PolishRunner};
use smithagents_server::paths::Paths;
use smithagents_server::plugins::{embedded_plugins, ManagerConfig, PluginManager};
use smithagents_server::programs::{ProgramService, Use};
use smithagents_server::repo_coord::RepoCoordinator;
use smithagents_server::secrets::{AgentEnv, AgentEnvSource, GitCredential, HeldGit};
use smithagents_server::service::{
    env_collision, AgentService, AgentServiceConfig, CreateAgentOptions, ServiceError,
    DELIVERY_HOST_NOT_PLAIN, UNDELIVERED_WORK, WORK_MISSING,
};
use smithagents_server::sign_ins::turn::TurnSignal;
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
/// What a failed clone's sentence and a refused delivery end with while a `[container_git]`
/// token for another host is withheld.
const HOST_HINT: &str = " [container_git]'s token is given only to its host (github.com unless the table names another).";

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
    /// The intents' service over `svc`, whose polish passes start nothing.
    intents: IntentService,
    /// How many repositories were made, for their folders' names.
    made: AtomicUsize,
}

/// Switchable answers for `agent_env` and `container_git`; starts with
/// `CLAUDE_CODE_OAUTH_TOKEN=sa-oauth-4e1d` and no credential.
#[derive(Clone)]
struct GivenEnv {
    vars: Arc<Mutex<Vec<(String, String)>>>,
    git: Arc<Mutex<Option<GitAnswer>>>,
    /// The host `container_git` says its token is for. The tests' remote is on `example.invalid`.
    host: Arc<Mutex<String>>,
    /// How many times `agent_env` was asked.
    asked: Arc<AtomicUsize>,
    /// How many times `container_git` (the token's resolution) was asked.
    git_asked: Arc<AtomicUsize>,
    /// How many turns were told to `note_turn` (the sign-in service's reading of a turn).
    noted: Arc<AtomicUsize>,
    /// While set, `agent_env` counts itself in `reached` and waits for `go` before it answers.
    stalled: Arc<AtomicBool>,
    /// How many times `agent_env` reached its stall.
    reached: Arc<AtomicUsize>,
    /// Lets one stalled `agent_env` answer.
    go: Arc<tokio::sync::Notify>,
    /// What `held_git` answers for one host: the host and what its holder gives.
    held: Arc<Mutex<Option<(String, HeldGit)>>>,
    /// How many times `held_git` was asked.
    held_asked: Arc<AtomicUsize>,
    /// While set, `held_git` answers a ready holder's credential for whatever host it is
    /// asked: only the daemon's own rules then keep a token from an address.
    holds_every_host: Arc<AtomicBool>,
    /// What `held_compare` answers: a host and its template.
    compare: Arc<Mutex<Option<(String, String)>>>,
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
            host: Arc::new(Mutex::new("example.invalid".to_owned())),
            asked: Arc::default(),
            git_asked: Arc::default(),
            noted: Arc::default(),
            stalled: Arc::default(),
            reached: Arc::default(),
            go: Arc::default(),
            held: Arc::default(),
            held_asked: Arc::default(),
            holds_every_host: Arc::default(),
            compare: Arc::default(),
        }
    }

    /// `held_compare` answers `template` for `host` from now on, and nothing for another host.
    fn hold_compare(&self, host: &str, template: &str) {
        *self.compare.lock().unwrap_or_else(PoisonError::into_inner) =
            Some((host.to_owned(), template.to_owned()));
    }

    /// From now on `held_git` answers a ready holder's credential for any host it is asked.
    fn hold_every_host(&self) {
        self.holds_every_host.store(true, Ordering::SeqCst);
    }

    /// `held_git` answers `held` for `host` from now on, and nothing for another host.
    fn hold(&self, host: &str, held: HeldGit) {
        *self.held.lock().unwrap_or_else(PoisonError::into_inner) = Some((host.to_owned(), held));
    }

    /// From now on `agent_env` waits, after it counts itself, until [`GivenEnv::let_go`].
    fn stall(&self) {
        self.stalled.store(true, Ordering::SeqCst);
    }

    /// Ends the stall: the waiting `agent_env` (or the next to wait) answers.
    fn let_go(&self) {
        self.stalled.store(false, Ordering::SeqCst);
        self.go.notify_one();
    }

    /// The host `container_git` names from now on, as the file's text gives it.
    fn give_git_host(&self, host: &str) {
        *self.host.lock().unwrap_or_else(PoisonError::into_inner) = host.to_owned();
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
        self.asked.fetch_add(1, Ordering::SeqCst);
        if self.stalled.load(Ordering::SeqCst) {
            self.reached.fetch_add(1, Ordering::SeqCst);
            self.go.notified().await;
        }
        let vars = self.vars.lock().unwrap_or_else(PoisonError::into_inner);
        Ok(AgentEnv::new(
            vars.iter()
                .map(|(name, value)| (name.clone(), Secret::new(value.as_str())))
                .collect(),
        ))
    }

    async fn container_git_host(&self) -> Option<String> {
        let given = self.git.lock().unwrap_or_else(PoisonError::into_inner);
        given.as_ref().map(|_| {
            self.host
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .to_ascii_lowercase()
        })
    }

    async fn container_git(&self) -> Result<Option<GitCredential>, String> {
        self.git_asked.fetch_add(1, Ordering::SeqCst);
        let given = self.git.lock().unwrap_or_else(PoisonError::into_inner);
        match given.clone() {
            None => Ok(None),
            Some(Ok((user, token))) => Ok(Some(GitCredential {
                user,
                host: self
                    .host
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .clone(),
                token: Secret::new(token),
            })),
            Some(Err(sentence)) => Err(sentence),
        }
    }

    async fn held_git(&self, host: &str) -> HeldGit {
        self.held_asked.fetch_add(1, Ordering::SeqCst);
        if self.holds_every_host.load(Ordering::SeqCst) {
            return held_for(host);
        }
        let held = self.held.lock().unwrap_or_else(PoisonError::into_inner);
        match held.as_ref() {
            Some((held_host, held)) if held_host == host => held.clone(),
            _ => HeldGit::default(),
        }
    }

    async fn held_compare(&self, host: &str) -> Option<String> {
        let held = self.compare.lock().unwrap_or_else(PoisonError::into_inner);
        held.as_ref()
            .filter(|(held_host, _)| held_host == host)
            .map(|(_, template)| template.clone())
    }

    async fn note_turn(&self, _program: AgentProgram, _signal: TurnSignal) {
        self.noted.fetch_add(1, Ordering::SeqCst);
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
    fixture(false).await
}

/// [`container_fixture`], with the tree's `fake-claude` found on this computer as `claude` (a
/// worktree agent's program), so a host start can run.
async fn container_fixture_with_claude() -> Cx {
    fixture(true).await
}

/// Starts nothing: the intents of these tests are never polished.
struct NoPolish;

impl PolishRunner for NoPolish {
    fn start(&self, _id: IntentId, _pass: u8) {}
}

/// What a `claude` on this computer is: the tree's `fake-claude`, run through a wrapper that
/// gives it its version and the transcript it replays.
fn host_claude(dir: &Path) {
    let wrapper = format!(
        "export FAKE_CLAUDE_VERSION='2.1.332 (Claude Code)'\nexport FAKE_CLAUDE_FIXTURE='{}'\nexec '{}' \"$@\"",
        smithagents_test_support::claude_fixture().display(),
        smithagents_test_support::fake_claude().display()
    );
    smithagents_test_support::shell_script(&dir.join("claude"), &wrapper);
}

async fn fixture(with_claude: bool) -> Cx {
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
    // No program is found on this computer (the folder is empty), unless a test wants a host one.
    let program_bin = tmp.path().join("program-bin");
    std::fs::create_dir_all(&program_bin).unwrap_or_else(|e| panic!("no program folder: {e}"));
    if with_claude {
        host_claude(&program_bin);
    }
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
    let harness: Arc<dyn Harness> = Arc::new(Programs::new(programs.clone(), tasks.clone()));
    let svc = AgentService::new(AgentServiceConfig {
        store: store.clone(),
        bus: bus.clone(),
        deltas: DeltaHub::new(),
        harness: harness.clone(),
        paths: paths.clone(),
        quiet_after: Duration::from_secs(3600),
        tasks: tasks.clone(),
        repo_coord: RepoCoordinator::new(store.clone(), paths.clone()),
        limits: None,
        programs: Some(programs.clone()),
        agent_env: Some(Arc::new(env.clone())),
    });
    let intents = IntentService::new(IntentServiceConfig {
        store: store.clone(),
        bus: bus.clone(),
        harness,
        agents: svc.clone(),
        paths: paths.clone(),
        kicker: None,
        tasks,
    })
    .with_polish_runner(Arc::new(NoPolish));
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
        intents,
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

    /// The agent defaults with `isolation` as the default one (the image is the built one's).
    async fn set_default_isolation(&self, isolation: Isolation) {
        let defaults = AgentDefaults {
            isolation: IsolationSettings {
                default: isolation,
                ..IsolationSettings::default()
            },
            ..AgentDefaults::default()
        };
        self.store
            .set_setting("agent_defaults", &defaults)
            .await
            .unwrap_or_else(|e| panic!("could not save the defaults: {e}"));
    }

    /// A `Complete` intent of `repo` with one accepted criterion, which starts from the local
    /// branch `base` when one is given.
    async fn intent(&self, repo: &Repo, slug: &str, base: Option<&str>) -> Intent {
        let content = Content {
            title: format!("Title of {slug}"),
            kind: IntentKind::Task,
            current_behavior: format!("{slug} is slow today"),
            questions: vec![],
            preconditions: vec![],
            criteria: vec![Item {
                id: ItemId::new(),
                text: format!("{slug} is fast"),
                status: ItemStatus::Accepted,
                edited: false,
                intent_ref: None,
                fixed: false,
            }],
            stories: vec![],
            depends_on: vec![],
        };
        let now = Utc::now();
        let intent = Intent {
            id: IntentId::new(),
            repo_id: repo.id,
            slug: slug.into(),
            state: IntentState::Complete,
            phase: Phase::Review,
            seed: Seed {
                kind: None,
                source: SeedSource::Text,
                text: "seed".into(),
            },
            content: content.clone(),
            agent_id: None,
            created_at: now,
            updated_at: now,
            queued_at: None,
            sent_at: None,
            resolved_at: None,
            last_start_error: None,
            base_branch: base.map(str::to_owned),
            origin: None,
            program: None,
        };
        let first = IntentVersion {
            intent_id: intent.id,
            version: 1,
            author: VersionAuthor::Seed,
            content,
            at: now,
        };
        self.store
            .insert_intent(&intent, &first)
            .await
            .unwrap_or_else(|e| panic!("could not save the intent: {e}"));
        intent
    }

    /// The agent `intent`'s start made, as the store has it.
    async fn agent_of(&self, started: &Intent) -> Agent {
        let id = started
            .agent_id
            .unwrap_or_else(|| panic!("the intent has no agent"));
        self.store
            .get_agent(id)
            .await
            .unwrap_or_else(|e| panic!("could not read the agent: {e}"))
            .unwrap_or_else(|| panic!("the agent is gone"))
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

    /// The `--name` of the last setup run the fake engine recorded.
    fn names_of_last_setup(&self) -> String {
        self.fake
            .calls()
            .iter()
            .rev()
            .filter_map(|call| {
                call.args
                    .windows(2)
                    .find(|w| w[0] == "--name")
                    .map(|w| w[1].clone())
            })
            .find(|name| name.ends_with("-setup"))
            .unwrap_or_else(|| panic!("no setup run was recorded"))
    }
}

/// The argument after `--name` of a recorded `run`.
fn name_of(call: &FakeDockerCall) -> Option<&str> {
    let at = call.args.iter().position(|arg| arg == "--name")?;
    call.args.get(at + 1).map(String::as_str)
}

/// A refusal's code and sentence; an answer that was given is a failure of the test.
fn refusal<T>(result: Result<T, ServiceError>) -> (String, String) {
    match result {
        Ok(_) => panic!("the request was accepted: a refusal was expected"),
        Err(e) => (e.status_and_code().1.to_owned(), e.to_string()),
    }
}

fn assert_code<T>(result: Result<T, ServiceError>, code: &str) {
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
async fn source_control_switched_off_mid_clone_refuses_the_making_and_takes_it_back() {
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
    // No row exists yet, so nothing says the repository is in use.
    cx.svc
        .set_source_control(repo.id, false)
        .await
        .unwrap_or_else(|e| panic!("source control was not switched off: {e}"));
    kill_pid(&cx.fake.dir().join("hang.child.pid"));
    let made = tokio::time::timeout(WAIT, cloning)
        .await
        .unwrap_or_else(|_| panic!("the making did not end"))
        .unwrap_or_else(|e| panic!("the making task failed: {e}"));
    assert_code(made, "needs_source_control");
    wait_until("the volumes were taken back", WAIT, || {
        volumes_left(&cx) == 0
    })
    .await;
    assert!(cx
        .store
        .list_agents(true)
        .await
        .is_ok_and(|agents| agents.is_empty()));
    wait_until_gone(&cx.fake.dir().join("hang.child.pid")).await;
}

#[tokio::test]
async fn a_first_volume_whose_creation_timed_out_is_taken_back() {
    let cx = container_fixture().await;
    let repo = cx.repo(Remote::Https).await;
    // Every `volume` call is held: the first create ends at its timeout, and the engine may
    // have made the volume all the same.
    cx.fake.set("hang", "volume");
    let refused = cx.create(&repo, AgentProgram::ClaudeCode).await;
    assert!(refused.is_err(), "the making did not fail");
    let removals = cx
        .calls_of("volume")
        .into_iter()
        .filter(|c| c.args.get(1).map(String::as_str) == Some("rm"))
        .count();
    assert_eq!(removals, 1, "the first volume was never taken back");
    cx.fake.set("hang", "");
    kill_pid(&cx.fake.dir().join("hang.child.pid"));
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
async fn a_container_agent_asked_with_a_sandbox_is_refused_before_anything_runs() {
    let cx = container_fixture().await;
    let repo = cx.repo(Remote::Https).await;
    let result = cx
        .svc
        .create_agent_with(
            repo.id,
            CreateAgentOptions {
                isolation: Isolation::Container,
                sandbox: Some(SandboxKind::StrandsBox),
                ..CreateAgentOptions::default()
            },
        )
        .await;
    assert_eq!(
        refusal(result),
        (
            "sandbox_not_for_container".into(),
            smithagents_server::service::NOT_FOR_CONTAINER.into()
        )
    );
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

// ---------------------------------------------------------------------------
// A container agent's turn

/// A `claude` inside the fake engine's containers that replays the transcript and records its
/// arguments in `<tmp>/args`; with `linger` it stays that many seconds after its last line.
fn claude_inside(cx: &Cx, linger: Option<&str>) -> PathBuf {
    let args = cx.tmp.path().join("args");
    let fixture = smithagents_test_support::claude_fixture();
    let mut vars: Vec<(&str, &OsStr)> = vec![
        ("FAKE_CLAUDE_FIXTURE", fixture.as_os_str()),
        ("FAKE_CLAUDE_ARGS_FILE", args.as_os_str()),
    ];
    if let Some(seconds) = linger {
        vars.push(("FAKE_CLAUDE_SLEEP", OsStr::new(seconds)));
    }
    cx.fake.install_claude(&vars);
    args
}

/// Waits, at most 15 s, until no turn of `id` is in flight, then answers the agent's state.
/// `send_message` takes the turn's reservation before it returns and the turn's task sets
/// `Working` only later, so the state alone could answer a stale `Idle` or `Done`.
async fn wait_done(cx: &Cx, id: AgentId) -> AgentState {
    let deadline = Instant::now() + Duration::from_secs(15);
    while cx.svc.turn_in_flight(id) {
        assert!(Instant::now() < deadline, "the turn did not end in 15 s");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    cx.store
        .get_agent(id)
        .await
        .unwrap_or_else(|e| panic!("could not read the agent: {e}"))
        .unwrap_or_else(|| panic!("the agent is gone"))
        .state
}

/// The recorded runs of `agent`'s turn container.
fn turn_runs(cx: &Cx, agent: &Agent) -> Vec<FakeDockerCall> {
    let turn = cx.names(agent).turn;
    cx.fake
        .calls()
        .into_iter()
        .filter(|c| name_of(c) == Some(turn.as_str()))
        .collect()
}

/// The runs and removals of the container `turn`, in the order they were recorded.
fn life_of(cx: &Cx, turn: &str) -> Vec<&'static str> {
    cx.fake
        .calls()
        .iter()
        .filter_map(|c| {
            if name_of(c) == Some(turn) {
                Some("run")
            } else if c.args == ["rm", "-f", turn] {
                Some("rm")
            } else {
                None
            }
        })
        .collect()
}

/// The text of the last message kept for `agent`.
async fn last_message(cx: &Cx, agent: &Agent) -> String {
    cx.store
        .list_messages(agent.id, 0, 100)
        .await
        .unwrap_or_else(|e| panic!("could not read the messages: {e}"))
        .pop()
        .unwrap_or_else(|| panic!("no message was kept"))
        .text
}

/// A container agent of Claude Code, made through the fixture's engine.
async fn container_agent(cx: &Cx) -> Agent {
    let repo = cx.repo(Remote::Https).await;
    cx.create(&repo, AgentProgram::ClaudeCode)
        .await
        .unwrap_or_else(|e| panic!("the agent was refused: {e}"))
}

async fn say(cx: &Cx, agent: &Agent, text: &str) {
    cx.svc
        .send_message(agent.id, text.into())
        .await
        .unwrap_or_else(|e| panic!("the message was refused: {e}"));
}

#[tokio::test]
async fn a_container_turn_streams_saves_its_session_and_the_next_one_resumes() {
    let cx = container_fixture().await;
    let args = claude_inside(&cx, None);
    let agent = container_agent(&cx).await;
    say(&cx, &agent, "hello").await;
    assert_eq!(wait_done(&cx, agent.id).await, AgentState::Done);
    let saved = cx
        .store
        .get_agent(agent.id)
        .await
        .unwrap_or_else(|e| panic!("no agent: {e}"))
        .unwrap_or_else(|| panic!("the agent is gone"));
    let session = saved
        .harness_session_id
        .clone()
        .unwrap_or_else(|| panic!("the turn saved no session"));
    let messages = cx
        .store
        .list_messages(agent.id, 0, 100)
        .await
        .unwrap_or_else(|e| panic!("no messages: {e}"));
    assert!(messages.iter().any(|m| m.role == Role::Assistant));
    say(&cx, &agent, "again").await;
    assert_eq!(wait_done(&cx, agent.id).await, AgentState::Done);
    let shown = std::fs::read_to_string(&args).unwrap_or_else(|e| panic!("no arguments: {e}"));
    assert!(
        shown
            .lines()
            .collect::<Vec<_>>()
            .windows(2)
            .any(|w| w == ["--resume", session.as_str()]),
        "{shown}"
    );
    let runs = turn_runs(&cx, &agent);
    assert_eq!(runs.len(), 2);
    assert!(runs
        .iter()
        .all(|c| c.args.windows(2).any(|w| w == ["--memory", "4096m"])));
}

#[tokio::test]
async fn a_folder_of_this_machine_never_reaches_a_container_turn() {
    let cx = container_fixture().await;
    claude_inside(&cx, None);
    cx.env.set(&[
        ("CLAUDE_CODE_OAUTH_TOKEN", "sa-oauth-4e1d"),
        ("CLAUDE_CONFIG_DIR", "/path/of/this/computer"),
    ]);
    let agent = container_agent(&cx).await;
    say(&cx, &agent, "hello").await;
    assert_eq!(wait_done(&cx, agent.id).await, AgentState::Done);
    let runs = turn_runs(&cx, &agent);
    assert_eq!(runs.len(), 1);
    assert!(hands(&runs[0], "CLAUDE_CODE_OAUTH_TOKEN"));
    assert!(
        !runs[0]
            .args
            .iter()
            .any(|a| a.contains("CLAUDE_CONFIG_DIR") || a.contains("/path/of/this/computer")),
        "{:?}",
        runs[0].args
    );
}

#[tokio::test]
async fn a_container_turn_needs_its_volumes_and_its_sign_in_before_its_message_is_kept() {
    let cx = container_fixture().await;
    claude_inside(&cx, None);
    let repo = cx.repo(Remote::Https).await;
    let agent = cx.create(&repo, AgentProgram::ClaudeCode).await;
    let agent = agent.unwrap_or_else(|e| panic!("the agent was refused: {e}"));
    cx.fake
        .docker(&["volume", "rm", "-f", &cx.names(&agent).home]);
    assert_eq!(
        refusal(cx.svc.send_message(agent.id, "hi".into()).await),
        ("container_work_missing".into(), WORK_MISSING.into())
    );
    let other = cx.create(&repo, AgentProgram::ClaudeCode).await;
    let other = other.unwrap_or_else(|e| panic!("the other agent was refused: {e}"));
    cx.env.set(&[]);
    assert_code(
        cx.svc.send_message(other.id, "hi".into()).await,
        "container_sign_in_needs_token",
    );
    for id in [agent.id, other.id] {
        let kept = cx.store.list_messages(id, 0, 100).await;
        assert!(kept.is_ok_and(|messages| messages.is_empty()));
        assert!(!cx.svc.turn_in_flight(id), "the refusal released the agent");
    }
    assert!(turn_runs(&cx, &agent).is_empty() && turn_runs(&cx, &other).is_empty());
}

#[tokio::test]
async fn an_engine_that_stops_is_no_missing_work() {
    let cx = container_fixture().await;
    let agent = container_agent(&cx).await;
    // The creation's ready answer is kept (USABLE_FOR): the turn asks no check, and its volume
    // listing is the first call the stopped engine refuses.
    cx.fake.set("state", "not_running");
    assert_eq!(
        refusal(cx.svc.send_message(agent.id, "hi".into()).await),
        ("container_unavailable".into(), NOT_RUNNING.into())
    );
    let kept = cx.store.list_messages(agent.id, 0, 100).await;
    assert!(kept.is_ok_and(|messages| messages.is_empty()));
    assert!(cx.volume(&cx.names(&agent).work).join(".git").is_dir());
}

#[tokio::test]
async fn a_container_that_dies_ends_the_turn_dead_and_keeps_its_volumes() {
    let cx = container_fixture().await;
    claude_inside(&cx, None);
    let agent = container_agent(&cx).await;
    cx.fake.set("exit", "137");
    say(&cx, &agent, "hello").await;
    assert_eq!(wait_done(&cx, agent.id).await, AgentState::Dead);
    let last = last_message(&cx, &agent).await;
    assert!(
        last.starts_with("Agent process failed: claude exited with exit status: 137. The agent's container was stopped: it ran out of memory or was removed. Its work and its conversation are kept."),
        "{last}"
    );
    let names = cx.names(&agent);
    assert!(cx.volume(&names.work).join(".git").is_dir() && cx.volume(&names.home).is_dir());
}

#[tokio::test]
async fn two_container_agents_of_one_repository_work_at_once() {
    let cx = container_fixture().await;
    claude_inside(&cx, Some("3"));
    let repo = cx.repo(Remote::Https).await;
    let a = cx.create(&repo, AgentProgram::ClaudeCode).await;
    let b = cx.create(&repo, AgentProgram::ClaudeCode).await;
    let a = a.unwrap_or_else(|e| panic!("the first was refused: {e}"));
    let b = b.unwrap_or_else(|e| panic!("the second was refused: {e}"));
    say(&cx, &a, "one").await;
    say(&cx, &b, "two").await;
    assert_eq!(cx.svc.running_agent_count(), 2);
    assert!(
        !cx.svc.folder_busy(repo.id),
        "no container claims the folder"
    );
    assert_eq!(
        (wait_done(&cx, a.id).await, wait_done(&cx, b.id).await),
        (AgentState::Done, AgentState::Done)
    );
}

#[tokio::test]
async fn a_container_agent_s_turn_runs_with_its_folder_made_again() {
    let cx = container_fixture().await;
    claude_inside(&cx, None);
    let agent = container_agent(&cx).await;
    std::fs::remove_dir(&agent.worktree_path)
        .unwrap_or_else(|e| panic!("could not remove the folder: {e}"));
    say(&cx, &agent, "hello").await;
    assert_eq!(wait_done(&cx, agent.id).await, AgentState::Done);
    assert!(agent.worktree_path.is_dir());
}

#[tokio::test]
async fn a_held_program_refuses_a_container_agent_s_message() {
    let cx = container_fixture().await;
    claude_inside(&cx, None);
    let agent = container_agent(&cx).await;
    let until = Utc::now() + TimeDelta::minutes(15);
    cx.programs
        .set_hold(
            AgentProgram::ClaudeCode,
            HoldReason::Failing,
            Some(until),
            None,
        )
        .await
        .unwrap_or_else(|e| panic!("could not hold the program: {e}"));
    let calls = cx.fake.calls().len();
    assert_code(
        cx.svc.send_message(agent.id, "hi".into()).await,
        "program_held",
    );
    let kept = cx.store.list_messages(agent.id, 0, 100).await;
    assert!(kept.is_ok_and(|messages| messages.is_empty()));
    assert!(turn_runs(&cx, &agent).is_empty(), "no run was recorded");
    assert_eq!(cx.fake.calls().len(), calls, "the engine was not asked");
    assert!(!cx.svc.turn_in_flight(agent.id));
}

#[tokio::test]
async fn a_container_that_cannot_start_never_holds_the_program() {
    let cx = container_fixture().await;
    claude_inside(&cx, None);
    let agent = container_agent(&cx).await;
    // The engine's or the image's failure is not the program's: three of them in a row
    // (125, 126 and 127) hold nothing.
    for code in ["125", "126", "127"] {
        cx.fake.set("exit", code);
        say(&cx, &agent, "go").await;
        assert_eq!(wait_done(&cx, agent.id).await, AgentState::Dead, "{code}");
        let last = last_message(&cx, &agent).await;
        assert!(
            last.starts_with(&format!(
                "Agent process failed: claude exited with exit status: {code}. "
            )),
            "{last}"
        );
    }
    assert!(
        cx.programs
            .admit(AgentProgram::ClaudeCode, Use::Message)
            .is_ok(),
        "the program is held"
    );
    // Control: a container whose program fails before it began is counted.
    cx.fake.set("exit", "1");
    for _ in 0..2 {
        say(&cx, &agent, "go").await;
        assert_eq!(wait_done(&cx, agent.id).await, AgentState::Dead);
    }
    assert!(
        cx.programs
            .admit(AgentProgram::ClaudeCode, Use::Message)
            .is_err(),
        "two runs that failed before they began hold the program"
    );
}

/// A `claude` inside the fake engine's containers that replays `transcript`, one of the tree's
/// `claude_stream_*.jsonl`.
fn claude_inside_replaying(cx: &Cx, transcript: &str) {
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(transcript);
    cx.fake
        .install_claude(&[("FAKE_CLAUDE_FIXTURE", fixture.as_os_str())]);
}

// Decision 182 (b): a container turn's sign-in readings come from another Claude Code, signed in
// with the token inside the container, so they are never noted: the sign-in service is not told
// of the turn. A refusal still holds the program as it does on `main` (E1's own `refused`, with
// no `under`): the token the container used is the one the host's sign-in expects.
#[tokio::test]
async fn a_container_turn_s_refusal_is_not_noted_as_a_sign_in_and_holds_as_on_main() {
    let cx = container_fixture().await;
    claude_inside_replaying(&cx, "claude_stream_account_on_hold.jsonl");
    let agent = container_agent(&cx).await;
    say(&cx, &agent, "go").await;
    assert_eq!(wait_done(&cx, agent.id).await, AgentState::Dead);
    assert_eq!(
        cx.env.noted.load(Ordering::SeqCst),
        0,
        "the sign-in service was told of a container turn"
    );
    let held = cx
        .programs
        .hold_record(AgentProgram::ClaudeCode)
        .unwrap_or_else(|| panic!("a refused run holds the program, as on main"));
    assert_eq!((held.reason, held.owned()), (HoldReason::Refused, false));
}

// A container turn that signs in from another source than the host's assignment expects reads as
// "another sign-in" on the host; inside a container it is not noted, and the turn that answered
// holds nothing.
#[tokio::test]
async fn a_container_turn_under_another_key_source_is_not_noted_and_holds_nothing() {
    let cx = container_fixture().await;
    claude_inside_replaying(&cx, "claude_stream_api_key_helper.jsonl");
    let agent = container_agent(&cx).await;
    say(&cx, &agent, "go").await;
    assert_eq!(wait_done(&cx, agent.id).await, AgentState::Done);
    assert_eq!(
        cx.env.noted.load(Ordering::SeqCst),
        0,
        "the sign-in service was told of a container turn"
    );
    assert_eq!(cx.programs.hold_record(AgentProgram::ClaudeCode), None);
}

// An Ask turn in a container that reads another key source than the agent's Agent turn says
// nothing: both signed in inside the container, where the person's own settings are not.
#[tokio::test]
async fn a_container_ask_turn_under_another_key_source_says_nothing() {
    let cx = container_fixture().await;
    claude_inside_replaying(&cx, "claude_stream_api_key_helper.jsonl");
    let agent = container_agent(&cx).await;
    say(&cx, &agent, "go").await;
    assert_eq!(wait_done(&cx, agent.id).await, AgentState::Done);
    // `apiKeySource: none`.
    claude_inside_replaying(&cx, "claude_stream_hello.jsonl");
    cx.svc
        .send_message_as(agent.id, "look".into(), TurnMode::Ask)
        .await
        .unwrap_or_else(|e| panic!("the Ask message was refused: {e}"));
    assert_eq!(wait_done(&cx, agent.id).await, AgentState::Done);
    let messages = cx
        .store
        .list_messages(agent.id, 0, 100)
        .await
        .unwrap_or_else(|e| panic!("could not read the messages: {e}"));
    assert!(
        messages.iter().all(|m| m.text != KEY_SOURCE_NOTICE),
        "a container turn said the key-source notice"
    );
    let roles: Vec<Role> = messages.iter().map(|m| m.role).collect();
    assert_eq!(
        roles,
        [Role::User, Role::Assistant, Role::User, Role::Assistant],
        "the Ask turn's reply is the last message"
    );
}

// Decision 182 (b): a container turn's limit reading still holds the program, as on `main`.
#[tokio::test]
async fn a_container_turn_at_the_usage_limit_still_holds_the_program() {
    let cx = container_fixture().await;
    claude_inside_replaying(&cx, "claude_stream_rate_limited.jsonl");
    let agent = container_agent(&cx).await;
    say(&cx, &agent, "go").await;
    assert_eq!(wait_done(&cx, agent.id).await, AgentState::Dead);
    let held = cx
        .programs
        .hold_record(AgentProgram::ClaudeCode)
        .unwrap_or_else(|| panic!("a run at the limit holds the program"));
    assert_eq!(held.reason, HoldReason::Limit);
    assert_code(
        cx.svc.send_message(agent.id, "again".into()).await,
        "program_held",
    );
}

#[tokio::test]
async fn a_container_turn_waits_for_the_start_s_sweep() {
    let cx = container_fixture().await;
    claude_inside(&cx, None);
    let agent = container_agent(&cx).await;
    let engine = cx
        .programs
        .engine()
        .cloned()
        .unwrap_or_else(|| panic!("the program service has an engine"));
    say(&cx, &agent, "hello").await;
    // Taken with no await since the message was accepted: the turn's task has not run yet, so the
    // checks of the turn's place are past and only the run's own wait (the engine's `in_flight`)
    // is left to hold the run back.
    let gate = engine.begin_sweep();
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(cx.svc.turn_in_flight(agent.id));
    assert!(
        turn_runs(&cx, &agent).is_empty(),
        "the run started while the sweep held its gate"
    );
    drop(gate);
    assert_eq!(wait_done(&cx, agent.id).await, AgentState::Done);
    assert_eq!(turn_runs(&cx, &agent).len(), 1);
}

#[tokio::test]
async fn a_turn_given_up_then_at_once_a_second_turn_of_the_agent_starts_after_the_removal_and_does_not_fail(
) {
    let cx = container_fixture().await;
    // An outcome test, not a proof of the drop order: the program prints its result and stays,
    // the service stops waiting for it after its grace and gives the turn up, and a second
    // message of the same agent at once then starts its container after the first one's
    // removal and does not fail. (The order itself is the code's: the stream drops inside
    // `wait_for_exit`, and `run_turn` releases the slot after `drive_turn` returns.)
    claude_inside(&cx, Some("20"));
    let agent = container_agent(&cx).await;
    let turn = cx.names(&agent).turn;
    say(&cx, &agent, "one").await;
    assert_eq!(wait_done(&cx, agent.id).await, AgentState::Done);
    say(&cx, &agent, "two").await;
    assert_eq!(wait_done(&cx, agent.id).await, AgentState::Done);
    // The second run's removal is a task of its own: it is recorded a moment after the turn ends.
    wait_until("the second run's removal", WAIT, || {
        life_of(&cx, &turn).len() == 4
    })
    .await;
    // Each run is removed before the next starts: the engine never meets a name in use (125).
    assert_eq!(life_of(&cx, &turn), ["run", "rm", "run", "rm"]);
    let last = last_message(&cx, &agent).await;
    assert!(!last.starts_with("Agent process failed"), "{last}");
}

#[tokio::test]
async fn a_container_turn_takes_its_image_and_limits_from_the_agent_defaults() {
    let cx = container_fixture().await;
    claude_inside(&cx, None);
    cx.fake.set("images", "team/agent:2\n");
    let defaults = AgentDefaults {
        isolation: IsolationSettings {
            container: ContainerSettings {
                image: Some("team/agent:2".into()),
                memory_mb: 2048,
                cpus: 1.5,
            },
            ..IsolationSettings::default()
        },
        ..AgentDefaults::default()
    };
    cx.store
        .set_setting("agent_defaults", &defaults)
        .await
        .unwrap_or_else(|e| panic!("could not save the defaults: {e}"));
    let agent = container_agent(&cx).await;
    say(&cx, &agent, "hello").await;
    assert_eq!(wait_done(&cx, agent.id).await, AgentState::Done);
    let runs = turn_runs(&cx, &agent);
    assert_eq!(runs.len(), 1);
    let args = &runs[0].args;
    assert!(
        args.windows(2).any(|w| w == ["--memory", "2048m"]),
        "{args:?}"
    );
    assert!(args.windows(2).any(|w| w == ["--cpus", "1.5"]), "{args:?}");
    assert!(
        args.windows(2).any(|w| w == ["team/agent:2", "claude"]),
        "{args:?}"
    );
    // Asked once for the making, and the turn took the kept answer.
    assert_eq!(cx.calls_of("image").len(), 1);
}

// Deliver

/// The user the test's push credential names, and its token (`PUSH_TOKEN`).
const PUSH_USER: &str = "octo-bot";

/// Writes `file` in `agent`'s work volume and commits it there; answers the commit.
fn commit_in(cx: &Cx, agent: &Agent, file: &str) -> String {
    let work = cx.volume(&cx.names(agent).work);
    std::fs::write(work.join(file), format!("{file}\n"))
        .unwrap_or_else(|e| panic!("could not write {file}: {e}"));
    common::git(&work, &["add", file]);
    common::git(
        &work,
        &[
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@example.com",
            "commit",
            "-qam",
            file,
        ],
    );
    git_out(&work, &["rev-parse", "HEAD"])
}

/// What the remote's branch `name` is at.
fn remote_branch(cx: &Cx, name: &str) -> String {
    git_out(
        &cx.tmp.path().join("remote.git"),
        &["rev-parse", &format!("refs/heads/{name}")],
    )
}

/// A container agent of an https repository, with the push credential given.
async fn agent_with_credential(cx: &Cx) -> Agent {
    cx.env.give_git(PUSH_USER, PUSH_TOKEN);
    container_agent(cx).await
}

/// Delivers `agent`, failing the test on a refusal.
async fn deliver(cx: &Cx, agent: &Agent) -> DeliverAnswer {
    cx.svc
        .deliver(agent.id)
        .await
        .unwrap_or_else(|e| panic!("the delivery was refused: {e}"))
}

#[tokio::test]
async fn deliver_answers_the_compare_page_the_holder_declares() {
    let cx = container_fixture().await;
    cx.env.hold_compare(
        "example.invalid",
        "https://example.invalid/{path}/compare/{base}...{head}?expand=1",
    );
    let agent = agent_with_credential(&cx).await;
    commit_in(&cx, &agent, "one.txt");
    let answer = deliver(&cx, &agent).await;
    assert_eq!(
        answer.compare_url.as_deref(),
        Some(format!(
            "https://example.invalid/octo/alpha/compare/main...{}?expand=1",
            answer.branch
        ))
        .as_deref()
    );
}

#[tokio::test]
async fn with_no_compare_declared_deliver_answers_none() {
    let cx = container_fixture().await;
    // A holder of another host declares a page; this remote's host has none.
    cx.env.hold_compare(
        "git.example.org",
        "https://git.example.org/{path}/compare/{base}...{head}",
    );
    let agent = agent_with_credential(&cx).await;
    commit_in(&cx, &agent, "one.txt");
    assert_eq!(deliver(&cx, &agent).await.compare_url, None);
}

#[tokio::test]
async fn deliver_pushes_the_branch_and_keeps_the_delivery() {
    let cx = container_fixture().await;
    let agent = agent_with_credential(&cx).await;
    let commit = commit_in(&cx, &agent, "one.txt");
    let mut events = cx
        .bus
        .subscribe(None)
        .unwrap_or_else(|e| panic!("no subscription: {e}"))
        .live;
    let answer = deliver(&cx, &agent).await;
    let branch = agent
        .branch
        .clone()
        .unwrap_or_else(|| panic!("a container agent has a branch"));
    assert_eq!(
        (
            answer.branch.as_str(),
            answer.base.as_str(),
            answer.commit.as_str(),
            answer.remote.as_str()
        ),
        (branch.as_str(), "main", commit.as_str(), REMOTE_URL)
    );
    assert_eq!(
        (answer.compare_url.as_deref(), answer.uncommitted),
        (None, false)
    );
    assert_eq!(remote_branch(&cx, &branch), commit);
    let delivery = answer
        .agent
        .delivery
        .clone()
        .unwrap_or_else(|| panic!("the answer's agent has no delivery"));
    assert_eq!(
        (delivery.commit.as_str(), delivery.branch.as_str()),
        (commit.as_str(), branch.as_str())
    );
    let saved = cx
        .store
        .get_agent(agent.id)
        .await
        .unwrap_or_else(|e| panic!("no agent: {e}"))
        .unwrap_or_else(|| panic!("the agent is gone"));
    assert_eq!(saved.delivery, Some(delivery));
    assert!(
        matches!(next_kind(&mut events).await, EventKind::AgentUpdated(a) if a.delivery.is_some())
    );
    assert_eq!(
        refusal(cx.svc.deliver(agent.id).await),
        (
            "nothing_to_deliver".into(),
            "This agent has no commits to deliver.".into()
        )
    );
    let again = commit_in(&cx, &agent, "two.txt");
    assert_eq!(
        deliver(&cx, &agent).await.commit,
        again,
        "a second delivery replaces the first"
    );
}

/// Plants in `work`'s clone a `pre-push` hook that records its run in `<tmp>/hook.ran`, a
/// credential helper that records its in `<tmp>/helper.ran`, and an `origin`, a push URL and a
/// `pushInsteadOf` that all name another repository.
fn redirect_the_clone(cx: &Cx, work: &Path) {
    let hook = work.join(".git/hooks/pre-push");
    let ran = cx.tmp.path().join("hook.ran");
    std::fs::write(
        &hook,
        format!(
            "#!/bin/sh\n[ -z \"$STAND_IN_WARM_UP\" ] || exit 0\n: > '{}'\n",
            ran.display()
        ),
    )
    .unwrap_or_else(|e| panic!("could not write the hook: {e}"));
    std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755))
        .unwrap_or_else(|e| panic!("could not make the hook runnable: {e}"));
    let elsewhere = "https://example.invalid/elsewhere/beta.git";
    common::git(work, &["remote", "set-url", "origin", elsewhere]);
    // Every other way the clone's own configuration could steer a push or a credential.
    common::git(work, &["remote", "set-url", "--push", "origin", elsewhere]);
    common::git(
        work,
        &[
            "config",
            &format!("url.{elsewhere}.pushInsteadOf"),
            REMOTE_URL,
        ],
    );
    let helper = cx.tmp.path().join("helper.ran");
    common::git(
        work,
        &[
            "config",
            "credential.helper",
            &format!("!f() {{ : > '{}'; }}; f", helper.display()),
        ],
    );
}

#[tokio::test]
async fn deliver_hands_the_token_by_name_only() {
    let cx = container_fixture().await;
    let agent = agent_with_credential(&cx).await;
    commit_in(&cx, &agent, "one.txt");
    deliver(&cx, &agent).await;
    let push_name = cx.names(&agent).push;
    let push = cx
        .fake
        .calls()
        .into_iter()
        .find(|c| name_of(c) == Some(push_name.as_str()))
        .unwrap_or_else(|| panic!("no run of {push_name} was recorded"));
    for name in ["SMITHAGENTS_GIT_TOKEN", "SMITHAGENTS_GIT_USER"] {
        assert!(
            push.args.windows(2).any(|w| w == ["-e", name]),
            "{name} is not handed by name"
        );
        assert!(push.env.iter().any(|n| n == name), "{name} is not set");
    }
    let log = std::fs::read_to_string(cx.fake.dir().join("calls.log"))
        .unwrap_or_else(|e| panic!("no call log: {e}"));
    let everything = format!("{:?}", cx.fake.calls()) + &log;
    assert!(!everything.contains(PUSH_TOKEN) && !everything.contains(PUSH_USER));
    // The agent's clone cannot redirect the push: a hook and another origin there change
    // nothing.
    redirect_the_clone(&cx, &cx.volume(&cx.names(&agent).work));
    let commit = commit_in(&cx, &agent, "two.txt");
    assert_eq!(deliver(&cx, &agent).await.commit, commit);
    assert_eq!(
        remote_branch(&cx, agent.branch.as_deref().unwrap_or_default()),
        commit
    );
    assert!(
        !cx.tmp.path().join("hook.ran").exists(),
        "the clone's hook ran"
    );
    assert!(
        !cx.tmp.path().join("helper.ran").exists(),
        "the clone's credential helper ran"
    );
}

#[tokio::test]
async fn deliver_refuses_in_the_design_s_order() {
    let cx = container_fixture().await;
    let agent = container_agent(&cx).await;
    let repo_id = agent.repo_id;
    let worktree = cx
        .svc
        .create_agent(repo_id)
        .await
        .unwrap_or_else(|e| panic!("no worktree agent: {e}"));
    assert_code(cx.svc.deliver(worktree.id).await, "needs_container");
    assert_eq!(
        refusal(cx.svc.deliver(agent.id).await),
        (
            "delivery_credential_missing".into(),
            "Delivering needs a token for example.invalid: add [container_git] with a token to secrets.toml."
                .into()
        )
    );
    cx.env.give_git(PUSH_USER, PUSH_TOKEN);
    assert_code(cx.svc.deliver(agent.id).await, "nothing_to_deliver");
    commit_in(&cx, &agent, "one.txt");
    let nowhere = cx.tmp.path().join("no-such-remote.git");
    cx.fake
        .set("remotes", &format!("{REMOTE_URL} {}\n", nowhere.display()));
    let (code, sentence) = refusal(cx.svc.deliver(agent.id).await);
    assert_eq!(code, "delivery_failed");
    assert!(
        sentence.starts_with("The push to origin failed: ") && !sentence.contains(PUSH_TOKEN),
        "{sentence}"
    );
    let saved = cx
        .store
        .get_agent(agent.id)
        .await
        .unwrap_or_else(|e| panic!("no agent: {e}"))
        .unwrap_or_else(|| panic!("the agent is gone"));
    assert_eq!(saved.delivery, None);
    cx.svc
        .close_agent(worktree.id)
        .await
        .unwrap_or_else(|e| panic!("could not close the worktree agent: {e}"));
    assert_code(cx.svc.deliver(worktree.id).await, "agent_closed");
    assert_code(cx.svc.deliver(AgentId::new()).await, "agent_not_found");
}

#[tokio::test]
async fn deliver_needs_the_work_volume_only() {
    let cx = container_fixture().await;
    let agent = agent_with_credential(&cx).await;
    let commit = commit_in(&cx, &agent, "one.txt");
    // The home volume is gone, the work volume (the only one the push mounts) is there.
    let home = cx.names(&agent).home;
    let volumes = cx.fake.dir().join("volumes");
    std::fs::remove_dir_all(volumes.join(&home))
        .unwrap_or_else(|e| panic!("could not remove the home volume: {e}"));
    std::fs::remove_file(volumes.join(format!("{home}.labels")))
        .unwrap_or_else(|e| panic!("could not remove its labels: {e}"));
    let answer = deliver(&cx, &agent).await;
    assert_eq!(answer.commit, commit);
}

#[tokio::test]
async fn deliver_and_a_turn_do_not_run_at_once() {
    let cx = container_fixture().await;
    claude_inside(&cx, Some("3"));
    let agent = agent_with_credential(&cx).await;
    commit_in(&cx, &agent, "one.txt");
    say(&cx, &agent, "hello").await;
    assert_code(cx.svc.deliver(agent.id).await, "turn_in_progress");
    wait_done(&cx, agent.id).await;
    // The push hangs (its status call first): a message meanwhile is refused.
    cx.fake.set("hang", "run");
    let delivering = tokio::spawn({
        let svc = cx.svc.clone();
        let id = agent.id;
        async move { svc.deliver(id).await }
    });
    wait_for_file(&cx.fake.dir().join("hang.pid")).await;
    // The codes stay (the app reads them); the sentence says what is true of a delivery.
    let delivered = || {
        (
            "turn_in_progress".to_owned(),
            "This agent's work is being delivered.".to_owned(),
        )
    };
    assert_eq!(
        refusal(cx.svc.send_message(agent.id, "now".into()).await),
        delivered()
    );
    assert_eq!(refusal(cx.svc.deliver(agent.id).await), delivered());
    assert_eq!(refusal(cx.svc.close_agent(agent.id).await), delivered());
    assert_eq!(cx.svc.running_agent_count(), 0);
    delivering.abort();
    wait_until_gone(&cx.fake.dir().join("hang.child.pid")).await;
}

#[tokio::test]
async fn deliver_reads_the_host_s_origin_now() {
    let cx = container_fixture().await;
    let agent = agent_with_credential(&cx).await;
    commit_in(&cx, &agent, "one.txt");
    let host = cx
        .store
        .get_repo(agent.repo_id)
        .await
        .unwrap_or_else(|e| panic!("no repository: {e}"))
        .unwrap_or_else(|| panic!("the repository is gone"))
        .path;
    common::git(
        &host,
        &[
            "remote",
            "set-url",
            "origin",
            "git@example.invalid:octo/alpha.git",
        ],
    );
    assert_code(cx.svc.deliver(agent.id).await, "remote_not_https");
    common::git(&host, &["remote", "remove", "origin"]);
    assert_code(cx.svc.deliver(agent.id).await, "needs_remote");
}

#[tokio::test]
async fn deliver_reads_a_clone_in_any_state() {
    let cx = container_fixture().await;
    let agent = agent_with_credential(&cx).await;
    let commit = commit_in(&cx, &agent, "one.txt");
    let work = cx.volume(&cx.names(&agent).work);
    // The count cannot be read: the push goes, and the remote decides.
    common::git(&work, &["update-ref", "-d", "refs/remotes/origin/main"]);
    assert_eq!(deliver(&cx, &agent).await.commit, commit);
    // The agent's branch is gone: nothing to push.
    common::git(&work, &["branch", "-m", "renamed"]);
    assert_eq!(
        refusal(cx.svc.deliver(agent.id).await),
        (
            "nothing_to_deliver".into(),
            "This agent has no commits to deliver.".into()
        )
    );
}

// The push token goes to one host

/// A registered repository whose `origin` is `url`, reached through the fake's `remotes` as the
/// test's bare repository.
async fn repo_at(cx: &Cx, url: &str) -> Repo {
    let repo = cx.repo(Remote::Https).await;
    common::git(&repo.path, &["remote", "set-url", "origin", url]);
    let bare = cx.tmp.path().join("remote.git");
    cx.fake
        .set("remotes", &format!("{url} {}\n", bare.display()));
    repo
}

/// The positional parameters a recorded one-shot `run` gave `script`.
fn params_of(call: &FakeDockerCall, script: &str) -> Vec<String> {
    let at = call
        .args
        .iter()
        .position(|arg| arg == script)
        .unwrap_or_else(|| panic!("the run does not hold the script"));
    // `sh` follows the script: it is `$0`.
    call.args[at + 2..].to_vec()
}

/// Whether `call` hands the variable `name` by name.
fn hands(call: &FakeDockerCall, name: &str) -> bool {
    call.args.windows(2).any(|w| w == ["-e", name])
}

#[tokio::test]
async fn the_helper_is_scoped_to_the_configured_host_in_the_setup_and_the_push() {
    let cx = container_fixture().await;
    let agent = agent_with_credential(&cx).await;
    let setup = params_of(&cx.setup_call(&agent), SETUP_SCRIPT);
    assert_eq!(
        (setup[0].as_str(), setup[2].as_str(), setup[6].as_str()),
        (CREDENTIAL_HELPER, REMOTE_URL, "example.invalid")
    );
    commit_in(&cx, &agent, "one.txt");
    let branch = agent.branch.clone().unwrap_or_default();
    deliver(&cx, &agent).await;
    let push_name = cx.names(&agent).push;
    let push = cx
        .fake
        .calls()
        .into_iter()
        .find(|c| name_of(c) == Some(push_name.as_str()))
        .unwrap_or_else(|| panic!("no run of {push_name}"));
    assert_eq!(
        params_of(&push, PUSH_SCRIPT),
        [
            CREDENTIAL_HELPER,
            branch.as_str(),
            REMOTE_URL,
            "example.invalid"
        ]
    );
}

#[tokio::test]
async fn a_named_host_gets_the_token_whatever_case_either_is_written_in() {
    let cx = container_fixture().await;
    cx.env.give_git("octo-bot", PUSH_TOKEN);
    cx.env.give_git_host("GIT.Example.org");
    let url = "https://Git.EXAMPLE.org/octo/alpha.git";
    let repo = repo_at(&cx, url).await;
    let agent = cx
        .create(&repo, AgentProgram::ClaudeCode)
        .await
        .unwrap_or_else(|e| panic!("the agent was refused: {e}"));
    let setup = cx.setup_call(&agent);
    let params = params_of(&setup, SETUP_SCRIPT);
    assert_eq!(
        (params[0].as_str(), params[6].as_str()),
        (CREDENTIAL_HELPER, "git.example.org")
    );
    assert!(hands(&setup, "SMITHAGENTS_GIT_TOKEN"));
}

#[tokio::test]
async fn a_token_for_another_host_is_withheld_and_deliver_is_refused_before_any_run() {
    let cx = container_fixture().await;
    cx.env.give_git("octo-bot", PUSH_TOKEN);
    cx.env.give_git_host("github.com");
    let repo = cx.repo(Remote::Https).await;
    let agent = cx
        .create(&repo, AgentProgram::ClaudeCode)
        .await
        .unwrap_or_else(|e| panic!("a public repository still clones: {e}"));
    let setup = cx.setup_call(&agent);
    assert!(!hands(&setup, "SMITHAGENTS_GIT_TOKEN") && !hands(&setup, "SMITHAGENTS_GIT_USER"));
    assert!(!setup.env.iter().any(|n| n.starts_with("SMITHAGENTS_GIT")));
    let params = params_of(&setup, SETUP_SCRIPT);
    assert_eq!(
        (params[0].as_str(), params[6].as_str()),
        ("", "github.com"),
        "the helper is empty, and the key still names the configured host, not the remote's"
    );
    commit_in(&cx, &agent, "one.txt");
    let before = cx.fake.calls().len();
    assert_eq!(
        refusal(cx.svc.deliver(agent.id).await),
        (
            "delivery_credential_missing".to_owned(),
            format!(
                "Delivering needs a token for example.invalid: add [container_git] with a token to secrets.toml.{HOST_HINT}"
            )
        )
    );
    assert_eq!(cx.fake.calls().len(), before, "a run was made");
}

#[tokio::test]
async fn a_token_for_another_host_is_never_resolved_for_a_remote_it_would_not_get() {
    let cx = container_fixture().await;
    // The token's provider fails, but the remote is on another host: nothing asks it.
    cx.env.fail_git("the provider failed");
    cx.env.give_git_host("github.com");
    let repo = cx.repo(Remote::Https).await;
    let agent = cx
        .create(&repo, AgentProgram::ClaudeCode)
        .await
        .unwrap_or_else(|e| panic!("a public repository still clones: {e}"));
    let setup = cx.setup_call(&agent);
    assert!(!hands(&setup, "SMITHAGENTS_GIT_TOKEN"));
    assert_eq!(
        cx.env.git_asked.load(Ordering::SeqCst),
        0,
        "the token was resolved for a host that would never get it"
    );
    // The same provider for the remote's own host is asked, and its failure refuses the making.
    cx.env.give_git_host("example.invalid");
    let (code, _) = refusal(cx.create(&repo, AgentProgram::ClaudeCode).await);
    assert_eq!(code, "agent_env_unresolved");
    assert_eq!(cx.env.git_asked.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn nothing_of_the_remote_s_host_reaches_git_s_configuration() {
    let cx = container_fixture().await;
    // A host that would set a helper if it were put into a config key; git stores it as given.
    let url = "https://x.com.helper=!touch-pwned/o/r.git";
    let repo = repo_at(&cx, url).await;
    // With no [container_git] at all, then with a token for github.com that is withheld.
    let plain = cx
        .create(&repo, AgentProgram::ClaudeCode)
        .await
        .unwrap_or_else(|e| panic!("the agent was refused: {e}"));
    cx.env.give_git("octo-bot", PUSH_TOKEN);
    cx.env.give_git_host("github.com");
    let withheld = cx
        .create(&repo, AgentProgram::ClaudeCode)
        .await
        .unwrap_or_else(|e| panic!("the agent was refused: {e}"));
    for agent in [&plain, &withheld] {
        let params = params_of(&cx.setup_call(agent), SETUP_SCRIPT);
        assert_eq!(
            (params[0].as_str(), params[6].as_str()),
            ("", "github.com"),
            "the key names the configured host"
        );
    }
    // The remote is the clone's address (a plain parameter); nowhere else may it appear.
    for call in cx.fake.calls() {
        for arg in call.args.iter().filter(|arg| arg.as_str() != url) {
            assert!(
                !arg.contains("x.com.helper") && !arg.contains("!touch"),
                "the remote's host reached an argument: {arg}"
            );
        }
    }
}

#[tokio::test]
async fn a_remote_with_a_port_never_gets_the_token() {
    let cx = container_fixture().await;
    cx.env.give_git("octo-bot", PUSH_TOKEN);
    let url = "https://example.invalid:8443/octo/alpha.git";
    let repo = repo_at(&cx, url).await;
    let agent = cx
        .create(&repo, AgentProgram::ClaudeCode)
        .await
        .unwrap_or_else(|e| panic!("the agent was refused: {e}"));
    assert!(!hands(&cx.setup_call(&agent), "SMITHAGENTS_GIT_TOKEN"));
    // No plugin is asked for a host that is not a plain host name.
    cx.env
        .hold("example.invalid:8443", held_for("example.invalid:8443"));
    assert_eq!(
        refusal(cx.svc.deliver(agent.id).await),
        (
            "delivery_credential_missing".to_owned(),
            format!(
                "Delivering needs a token, and a plugin's sign-in is given only to a full host name such as git.example.com, with no port.{HOST_HINT}"
            )
        )
    );
    assert_eq!(cx.env.held_asked.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn a_remote_with_a_port_and_no_container_git_is_refused_without_the_hint() {
    let cx = container_fixture().await;
    let url = "https://example.invalid:8443/octo/alpha.git";
    let repo = repo_at(&cx, url).await;
    let agent = cx
        .create(&repo, AgentProgram::ClaudeCode)
        .await
        .unwrap_or_else(|e| panic!("a public repository still clones: {e}"));
    assert!(!hands(&cx.setup_call(&agent), "SMITHAGENTS_GIT_TOKEN"));
    cx.env
        .hold("example.invalid:8443", held_for("example.invalid:8443"));
    // No token was withheld, so there is no `[container_git]` to point at.
    assert_eq!(
        refusal(cx.svc.deliver(agent.id).await),
        (
            "delivery_credential_missing".to_owned(),
            DELIVERY_HOST_NOT_PLAIN.to_owned()
        )
    );
    assert_eq!(cx.env.held_asked.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn a_dotless_host_with_a_token_for_another_is_refused_with_the_hint() {
    let cx = container_fixture().await;
    cx.env.give_git(PUSH_USER, PUSH_TOKEN);
    cx.env.give_git_host("github.com");
    let url = "https://gitserver/octo/alpha.git";
    let repo = repo_at(&cx, url).await;
    let agent = cx
        .create(&repo, AgentProgram::ClaudeCode)
        .await
        .unwrap_or_else(|e| panic!("a public repository still clones: {e}"));
    assert!(!hands(&cx.setup_call(&agent), "SMITHAGENTS_GIT_TOKEN"));
    commit_in(&cx, &agent, "one.txt");
    cx.env.hold("gitserver", held_for("gitserver"));
    assert_eq!(
        refusal(cx.svc.deliver(agent.id).await),
        (
            "delivery_credential_missing".to_owned(),
            format!(
                "Delivering needs a token, and a plugin's sign-in is given only to a full host name such as git.example.com, with no port.{HOST_HINT}"
            )
        )
    );
    assert_eq!(cx.env.held_asked.load(Ordering::SeqCst), 0);
}

/// The credential a holder of `host` gives, with the test's push token.
fn held_credential(host: &str) -> GitCredential {
    GitCredential {
        user: "x-access-token".into(),
        host: host.into(),
        token: Secret::new(PUSH_TOKEN),
    }
}

/// What a ready holder named `Host Plug` gives for `host`.
fn held_for(host: &str) -> HeldGit {
    HeldGit {
        signs_in: Some("Host Plug".into()),
        credential: Some(held_credential(host)),
        why: None,
    }
}

#[tokio::test]
async fn with_no_container_git_the_holder_s_sign_in_clones_and_delivers() {
    let cx = container_fixture().await;
    cx.env.hold("example.invalid", held_for("example.invalid"));
    let repo = cx.repo(Remote::Https).await;
    let agent = cx
        .create(&repo, AgentProgram::ClaudeCode)
        .await
        .unwrap_or_else(|e| panic!("the agent was refused: {e}"));
    let setup = cx.setup_call(&agent);
    assert!(hands(&setup, "SMITHAGENTS_GIT_TOKEN"));
    let params = params_of(&setup, SETUP_SCRIPT);
    assert_eq!(
        (params[0].as_str(), params[6].as_str()),
        (CREDENTIAL_HELPER, "example.invalid")
    );
    commit_in(&cx, &agent, "one.txt");
    deliver(&cx, &agent).await;
    let push_name = cx.names(&agent).push;
    let push = cx
        .fake
        .calls()
        .into_iter()
        .find(|c| name_of(c) == Some(push_name.as_str()))
        .unwrap_or_else(|| panic!("no run of {push_name}"));
    assert!(hands(&push, "SMITHAGENTS_GIT_TOKEN") && hands(&push, "SMITHAGENTS_GIT_USER"));
    let everything = format!("{:?}", cx.fake.calls());
    assert!(!everything.contains(PUSH_TOKEN));
}

#[tokio::test]
async fn deliver_says_how_to_give_a_token() {
    let cx = container_fixture().await;
    let agent = container_agent(&cx).await;
    commit_in(&cx, &agent, "one.txt");
    let said = |code: &str, sentence: &str| (code.to_owned(), sentence.to_owned());
    assert_eq!(
        refusal(cx.svc.deliver(agent.id).await),
        said(
            "delivery_credential_missing",
            "Delivering needs a token for example.invalid: add [container_git] with a token to secrets.toml."
        )
    );
    let signs = |why: Option<&str>| HeldGit {
        signs_in: Some("Host Plug".into()),
        credential: None,
        why: why.map(str::to_owned),
    };
    cx.env.hold(
        "example.invalid",
        signs(Some(
            "Host Plug's sign-in on this runtime: No login on this computer",
        )),
    );
    assert_eq!(
        refusal(cx.svc.deliver(agent.id).await),
        said(
            "delivery_credential_missing",
            "Delivering needs a token for example.invalid. Sign in to Host Plug on this runtime, or add [container_git] with a token to secrets.toml. Host Plug's sign-in on this runtime: No login on this computer."
        )
    );
    cx.env.hold(
        "example.invalid",
        signs(Some("Host Plug cannot run now: Set its repositories first")),
    );
    assert_eq!(
        refusal(cx.svc.deliver(agent.id).await),
        said(
            "delivery_credential_missing",
            "Delivering needs a token for example.invalid. Sign in to Host Plug on this runtime, or add [container_git] with a token to secrets.toml. Host Plug cannot run now: Set its repositories first."
        )
    );
    cx.env.hold("example.invalid", signs(None));
    assert_eq!(
        refusal(cx.svc.deliver(agent.id).await),
        said(
            "delivery_credential_missing",
            "Delivering needs a token for example.invalid. Sign in to Host Plug on this runtime, or add [container_git] with a token to secrets.toml."
        )
    );
}

#[tokio::test]
async fn container_git_for_the_remote_s_host_wins_and_the_holder_is_not_asked() {
    let cx = container_fixture().await;
    cx.env.give_git(PUSH_USER, PUSH_TOKEN);
    cx.env.hold("example.invalid", held_for("example.invalid"));
    let repo = cx.repo(Remote::Https).await;
    let agent = cx
        .create(&repo, AgentProgram::ClaudeCode)
        .await
        .unwrap_or_else(|e| panic!("the agent was refused: {e}"));
    assert!(hands(&cx.setup_call(&agent), "SMITHAGENTS_GIT_TOKEN"));
    commit_in(&cx, &agent, "one.txt");
    deliver(&cx, &agent).await;
    assert_eq!(
        cx.env.held_asked.load(Ordering::SeqCst),
        0,
        "the holder was asked for a host [container_git] serves"
    );
    assert_eq!(cx.env.git_asked.load(Ordering::SeqCst), 2);
    let push_name = cx.names(&agent).push;
    let push = cx
        .fake
        .calls()
        .into_iter()
        .find(|c| name_of(c) == Some(push_name.as_str()))
        .unwrap_or_else(|| panic!("no run of {push_name}"));
    assert!(hands(&push, "SMITHAGENTS_GIT_TOKEN") && hands(&push, "SMITHAGENTS_GIT_USER"));
}

#[tokio::test]
async fn a_container_git_token_that_does_not_resolve_refuses_and_the_holder_is_not_asked() {
    let cx = container_fixture().await;
    cx.env.fail_git("the provider failed");
    cx.env.hold("example.invalid", held_for("example.invalid"));
    let repo = cx.repo(Remote::Https).await;
    let (code, _) = refusal(cx.create(&repo, AgentProgram::ClaudeCode).await);
    assert_eq!(code, "agent_env_unresolved");
    assert_eq!(cx.env.held_asked.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn a_token_for_another_host_gives_way_to_the_holder_s_sign_in() {
    let cx = container_fixture().await;
    cx.env.give_git(PUSH_USER, PUSH_TOKEN);
    cx.env.give_git_host("github.com");
    cx.env.hold("example.invalid", held_for("example.invalid"));
    let repo = cx.repo(Remote::Https).await;
    let agent = cx
        .create(&repo, AgentProgram::ClaudeCode)
        .await
        .unwrap_or_else(|e| panic!("the agent was refused: {e}"));
    let setup = cx.setup_call(&agent);
    assert!(hands(&setup, "SMITHAGENTS_GIT_TOKEN"));
    let params = params_of(&setup, SETUP_SCRIPT);
    assert_eq!(params[6], "example.invalid");
    // A failed clone of the same sign-in does not say the token is for another host.
    let url = "https://git.example.org/octo/alpha.git";
    common::git(&repo.path, &["remote", "set-url", "origin", url]);
    cx.env.hold("git.example.org", held_for("git.example.org"));
    let (code, sentence) = refusal(cx.create(&repo, AgentProgram::ClaudeCode).await);
    assert_eq!(code, "container_clone_failed");
    assert!(!sentence.ends_with(HOST_HINT), "{sentence}");
    // The token was handed, so there is no sign-in to tell it about either.
    assert!(!sentence.contains("Sign in to"), "{sentence}");
}

#[tokio::test]
async fn a_holder_that_gives_no_credential_leaves_the_clone_public_and_the_hint_to_container_git() {
    let cx = container_fixture().await;
    cx.env.give_git(PUSH_USER, PUSH_TOKEN);
    cx.env.give_git_host("github.com");
    cx.env.hold(
        "example.invalid",
        HeldGit {
            signs_in: Some("Host Plug".into()),
            credential: None,
            why: Some("Host Plug's sign-in on this runtime: signed out".into()),
        },
    );
    let repo = cx.repo(Remote::Https).await;
    let agent = cx
        .create(&repo, AgentProgram::ClaudeCode)
        .await
        .unwrap_or_else(|e| panic!("a public repository still clones: {e}"));
    assert!(!hands(&cx.setup_call(&agent), "SMITHAGENTS_GIT_TOKEN"));
    commit_in(&cx, &agent, "one.txt");
    let (_, sentence) = refusal(cx.svc.deliver(agent.id).await);
    assert!(sentence.ends_with(HOST_HINT), "{sentence}");
}

#[tokio::test]
async fn a_failed_clone_with_no_token_names_the_holder_that_could_give_one() {
    let cx = container_fixture().await;
    // The fake serves no repository at this address, so the clone fails.
    let repo = cx.repo(Remote::Https).await;
    let url = "https://git.example.org/octo/private.git";
    common::git(&repo.path, &["remote", "set-url", "origin", url]);
    cx.env.hold(
        "git.example.org",
        HeldGit {
            signs_in: Some("Host Plug".into()),
            credential: None,
            why: Some("Host Plug's sign-in on this runtime: signed out".into()),
        },
    );
    let (code, sentence) = refusal(cx.create(&repo, AgentProgram::ClaudeCode).await);
    assert_eq!(code, "container_clone_failed");
    assert!(
        sentence.starts_with("The clone of the repository failed: "),
        "{sentence}"
    );
    assert!(
        sentence.ends_with(
            " Sign in to Host Plug on this runtime, or add [container_git] with a token to secrets.toml. Host Plug's sign-in on this runtime: signed out."
        ),
        "{sentence}"
    );
}

#[tokio::test]
async fn a_failed_clone_with_no_holder_adds_no_sign_in_clause() {
    let cx = container_fixture().await;
    let repo = cx.repo(Remote::Https).await;
    common::git(
        &repo.path,
        &[
            "remote",
            "set-url",
            "origin",
            "https://git.example.org/octo/private.git",
        ],
    );
    let (code, sentence) = refusal(cx.create(&repo, AgentProgram::ClaudeCode).await);
    assert_eq!(code, "container_clone_failed");
    assert!(!sentence.contains("Sign in to"), "{sentence}");
}

/// A container agent is made for a repository whose `origin` is `url` (the fake reaches
/// `served`, the address git is given, as the test's bare repository), once with
/// `[container_git]` for `example.invalid` and once with a holder that gives its token for
/// whatever host it is asked. For each the answer is the setup's address when the token was handed, `None` when
/// it was not, and Deliver's refusal then.
async fn made_with_a_token_for(url: &str, served: &str) -> [Option<String>; 2] {
    let mut handed = [None, None];
    for (at, held) in [false, true].into_iter().enumerate() {
        let cx = container_fixture().await;
        if held {
            cx.env.hold_every_host();
        } else {
            cx.env.give_git(PUSH_USER, PUSH_TOKEN);
        }
        let repo = repo_at(&cx, url).await;
        let bare = cx.tmp.path().join("remote.git");
        cx.fake
            .set("remotes", &format!("{served} {}\n", bare.display()));
        let agent = cx
            .create(&repo, AgentProgram::ClaudeCode)
            .await
            .unwrap_or_else(|e| panic!("the agent was refused: {e}"));
        let setup = cx.setup_call(&agent);
        if hands(&setup, "SMITHAGENTS_GIT_TOKEN") {
            handed[at] = Some(params_of(&setup, SETUP_SCRIPT)[2].clone());
        } else {
            commit_in(&cx, &agent, "one.txt");
            assert_code(
                cx.svc.deliver(agent.id).await,
                "delivery_credential_missing",
            );
        }
        let everywhere = format!("{:?}", cx.fake.calls());
        assert!(!everywhere.contains(PUSH_TOKEN));
    }
    handed
}

#[tokio::test]
async fn an_address_with_user_info_never_reaches_git_beside_the_token() {
    let url = "https://someone:made-up-password@example.invalid/octo/alpha.git";
    for handed in made_with_a_token_for(url, "https://example.invalid/octo/alpha.git").await {
        // Its user information is dropped before anything runs; the token goes with the rest.
        assert_eq!(
            handed.as_deref(),
            Some("https://example.invalid/octo/alpha.git")
        );
    }
}

#[tokio::test]
async fn an_address_with_a_port_never_reaches_git_beside_the_token() {
    let url = "https://example.invalid:8443/octo/alpha.git";
    for handed in made_with_a_token_for(url, url).await {
        assert_eq!(handed, None);
    }
}

#[tokio::test]
async fn an_address_with_an_at_sign_in_its_path_is_given_the_token_for_its_exact_host() {
    // Git reads the host from the authority alone: an `@` after the first `/` is no user.
    let url = "https://example.invalid/octo/alpha@v2.git";
    for handed in made_with_a_token_for(url, url).await {
        assert_eq!(handed.as_deref(), Some(url));
    }
}

#[tokio::test]
async fn container_git_keeps_its_token_for_every_remote_of_its_host() {
    // Shapes that are no hosted repository's `owner/name` still get `[container_git]`'s token
    // for the exact host, as they did before a holder could give one.
    for url in [
        "https://git.example.com/repo.git",
        "https://git.example.com/octo/alpha@v2.git",
        "https://git.example.com/octo/alpha?tab",
    ] {
        let cx = container_fixture().await;
        cx.env.give_git(PUSH_USER, PUSH_TOKEN);
        cx.env.give_git_host("git.example.com");
        let repo = repo_at(&cx, url).await;
        let agent = cx
            .create(&repo, AgentProgram::ClaudeCode)
            .await
            .unwrap_or_else(|e| panic!("the agent was refused: {e}"));
        let setup = cx.setup_call(&agent);
        assert!(hands(&setup, "SMITHAGENTS_GIT_TOKEN"), "{url}");
        assert_eq!(
            params_of(&setup, SETUP_SCRIPT)[6],
            "git.example.com",
            "{url}"
        );
    }
}

#[tokio::test]
async fn a_dotless_container_git_host_still_gets_its_token_for_a_remote_of_that_host() {
    // `gitserver` is no host name a plugin's sign-in is given to, but `[container_git]` names
    // it and keeps its token for a remote of that exact host.
    let cx = container_fixture().await;
    cx.env.give_git(PUSH_USER, PUSH_TOKEN);
    cx.env.give_git_host("gitserver");
    let repo = repo_at(&cx, "https://gitserver/octo/alpha.git").await;
    let agent = cx
        .create(&repo, AgentProgram::ClaudeCode)
        .await
        .unwrap_or_else(|e| panic!("the agent was refused: {e}"));
    let setup = cx.setup_call(&agent);
    assert!(hands(&setup, "SMITHAGENTS_GIT_TOKEN"));
    assert_eq!(params_of(&setup, SETUP_SCRIPT)[6], "gitserver");
}

#[tokio::test]
async fn an_address_on_another_host_than_the_holder_s_never_reaches_git_beside_the_token() {
    let cx = container_fixture().await;
    // The holder of example.invalid gives its token for that host alone; the remote is on
    // another host, and a source that answers for it with a credential of the first is not
    // believed.
    cx.env.hold("git.example.org", held_for("example.invalid"));
    let repo = repo_at(&cx, "https://git.example.org/octo/alpha.git").await;
    let agent = cx
        .create(&repo, AgentProgram::ClaudeCode)
        .await
        .unwrap_or_else(|e| panic!("the agent was refused: {e}"));
    assert!(!hands(&cx.setup_call(&agent), "SMITHAGENTS_GIT_TOKEN"));
    commit_in(&cx, &agent, "one.txt");
    assert_code(
        cx.svc.deliver(agent.id).await,
        "delivery_credential_missing",
    );
    // The holder is asked for the remote's host, never for another.
    let other = container_fixture().await;
    other
        .env
        .hold("example.invalid", held_for("example.invalid"));
    let repo = repo_at(&other, "https://git.example.org/octo/alpha.git").await;
    let agent = other
        .create(&repo, AgentProgram::ClaudeCode)
        .await
        .unwrap_or_else(|e| panic!("the agent was refused: {e}"));
    assert!(!hands(&other.setup_call(&agent), "SMITHAGENTS_GIT_TOKEN"));
}

#[tokio::test]
async fn a_failed_clone_of_another_host_says_where_the_token_goes() {
    let cx = container_fixture().await;
    let repo = cx.repo(Remote::Https).await;
    // Not in the fake's `remotes`: the clone fails, as one of a private repository would.
    let url = "https://git.example.org/octo/alpha.git";
    common::git(&repo.path, &["remote", "set-url", "origin", url]);
    let (code, plain) = refusal(cx.create(&repo, AgentProgram::ClaudeCode).await);
    assert_eq!(code, "container_clone_failed");
    assert!(
        !plain.contains("[container_git]"),
        "no token, no hint: {plain}"
    );
    cx.env.give_git("octo-bot", PUSH_TOKEN);
    cx.env.give_git_host("github.com");
    let (code, hinted) = refusal(cx.create(&repo, AgentProgram::ClaudeCode).await);
    assert_eq!(code, "container_clone_failed");
    assert!(
        hinted.starts_with("The clone of the repository failed: ") && hinted.ends_with(HOST_HINT),
        "{hinted}"
    );
    assert!(!hinted.contains(PUSH_TOKEN));
    // The host the token is for: given, it is no hint.
    cx.env.give_git_host("git.example.org");
    let (_, given) = refusal(cx.create(&repo, AgentProgram::ClaudeCode).await);
    assert!(!given.contains("[container_git]"), "{given}");
}

#[tokio::test]
async fn a_remote_s_user_and_password_are_dropped_and_appear_nowhere_while_the_token_is_given() {
    let cx = container_fixture().await;
    cx.env.give_git("octo-bot", PUSH_TOKEN);
    cx.env.give_git_host("example.invalid");
    let bare = format!("https://example.invalid/o/r.git {}\n", {
        cx.tmp.path().join("remote.git").display()
    });
    let repo = cx.repo(Remote::Https).await;
    common::git(
        &repo.path,
        &[
            "remote",
            "set-url",
            "origin",
            "https://someone:not-a-real-token@example.invalid/o/r.git",
        ],
    );
    cx.fake.set("remotes", &bare);
    let agent = cx
        .create(&repo, AgentProgram::ClaudeCode)
        .await
        .unwrap_or_else(|e| panic!("the agent was refused: {e}"));
    commit_in(&cx, &agent, "one.txt");
    let answer = deliver(&cx, &agent).await;
    assert_eq!(answer.remote, "https://example.invalid/o/r.git");
    // The token was given, since the host matches.
    assert!(hands(&cx.setup_call(&agent), "SMITHAGENTS_GIT_TOKEN"));
    let saved = cx
        .store
        .get_agent(agent.id)
        .await
        .unwrap_or_else(|e| panic!("no agent: {e}"))
        .unwrap_or_else(|| panic!("the agent is gone"));
    let log = std::fs::read_to_string(cx.fake.dir().join("calls.log"))
        .unwrap_or_else(|e| panic!("no call log: {e}"));
    let everywhere = format!(
        "{:?}{log}{:?}{}",
        cx.fake.calls(),
        answer,
        serde_json::to_string(&saved).unwrap_or_default()
    );
    for secret in ["someone", "not-a-real-token", PUSH_TOKEN] {
        assert!(!everywhere.contains(secret), "{secret} appears");
    }
}

/// What `git credential fill` prints, and whether it succeeded, when git is given the scripts'
/// own `-c` pair for `configured` and asked about `asked`. The environment is `env -i` with only
/// what keeps git away from any system or user helper (a machine's own may be a keychain's).
fn credential_fill(configured: &str, asked: &str) -> (bool, String) {
    let home = tempfile::tempdir().unwrap_or_else(|e| panic!("no temporary folder: {e}"));
    let path = std::env::var("PATH").unwrap_or_default();
    let mut child = std::process::Command::new("env")
        .args(["-i", &format!("PATH={path}")])
        .arg(format!("HOME={}", home.path().display()))
        .args([
            "GIT_CONFIG_NOSYSTEM=1",
            "GIT_CONFIG_GLOBAL=/dev/null",
            "GIT_TERMINAL_PROMPT=0",
            "SMITHAGENTS_GIT_TOKEN=sa-fill-token-9d",
            "SMITHAGENTS_GIT_USER=sa-fill-user",
            "git",
        ])
        .args(helper_config(configured))
        .args(["credential", "fill"])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap_or_else(|e| panic!("could not run git: {e}"));
    {
        use std::io::Write as _;
        let mut stdin = child
            .stdin
            .take()
            .unwrap_or_else(|| panic!("git has no standard input"));
        stdin
            .write_all(format!("protocol=https\nhost={asked}\n\n").as_bytes())
            .unwrap_or_else(|e| panic!("could not ask git: {e}"));
    }
    let out = child
        .wait_with_output()
        .unwrap_or_else(|e| panic!("git did not finish: {e}"));
    (
        out.status.success(),
        String::from_utf8_lossy(&out.stdout).into_owned(),
    )
}

#[test]
fn git_gives_the_token_to_the_configured_host_alone() {
    // The scripts' own pair: the reset, then the helper under the host's key.
    let (ok, said) = credential_fill("github.com", "github.com");
    assert!(ok, "{said}");
    assert!(said.contains("password=sa-fill-token-9d") && said.contains("username=sa-fill-user"));
    let (ok, said) = credential_fill("github.com", "evil.example");
    assert!(!ok, "git answered for another host: {said}");
    assert!(
        !said.contains("sa-fill-token-9d") && !said.contains("password="),
        "{said}"
    );
    // A named host works for itself and not for github.com.
    let (ok, said) = credential_fill("git.example.org", "git.example.org");
    assert!(ok && said.contains("password=sa-fill-token-9d"), "{said}");
    let (ok, said) = credential_fill("git.example.org", "github.com");
    assert!(!ok && !said.contains("sa-fill-token-9d"), "{said}");
    // Nor to a host that only starts with it, nor to the same name on another port.
    for asked in ["github.com.evil.example", "github.com:8443", "xgithub.com"] {
        let (ok, said) = credential_fill("github.com", asked);
        assert!(!ok && !said.contains("sa-fill-token-9d"), "{asked}: {said}");
    }
}

// Closing

/// Whether the agent's row is closed.
async fn is_closed(cx: &Cx, agent: &Agent) -> bool {
    cx.store
        .get_agent(agent.id)
        .await
        .unwrap_or_else(|e| panic!("could not read the agent: {e}"))
        .unwrap_or_else(|| panic!("the agent is gone"))
        .closed_at
        .is_some()
}

/// Closes `agent` without discarding and expects the refusal `undelivered_work` with its own sentence.
async fn assert_close_refused(cx: &Cx, agent: &Agent, what: &str) {
    assert_eq!(
        refusal(cx.svc.close_agent(agent.id).await),
        ("undelivered_work".into(), UNDELIVERED_WORK.into()),
        "{what}"
    );
    assert!(!is_closed(cx, agent).await, "{what}: the agent was closed");
}

#[tokio::test]
async fn closing_refuses_undelivered_work_and_discards_when_told() {
    let cx = container_fixture().await;
    let agent = agent_with_credential(&cx).await;
    let n = cx.names(&agent);
    let work = cx.volume(&n.work);
    let branch = agent
        .branch
        .clone()
        .unwrap_or_else(|| panic!("a container agent has a branch"));
    commit_in(&cx, &agent, "one.txt");
    assert_close_refused(&cx, &agent, "a commit not delivered").await;
    deliver(&cx, &agent).await;
    std::fs::write(work.join("one.txt"), "changed")
        .unwrap_or_else(|e| panic!("could not write: {e}"));
    assert_close_refused(&cx, &agent, "uncommitted changes").await;
    common::git(&work, &["checkout", "--", "one.txt"]);
    common::git(&work, &["switch", "-c", "elsewhere"]);
    commit_in(&cx, &agent, "two.txt");
    assert_close_refused(&cx, &agent, "HEAD on another branch").await;
    common::git(&work, &["switch", &branch]);
    assert_close_refused(&cx, &agent, "back on the branch, the other's commit counts").await;
    common::git(&work, &["branch", "-D", "elsewhere"]);
    std::fs::write(work.join("one.txt"), "stashed")
        .unwrap_or_else(|e| panic!("could not write: {e}"));
    common::git(&work, &["stash"]);
    assert_close_refused(&cx, &agent, "the stash").await;
    cx.svc
        .close_agent_with(agent.id, true)
        .await
        .unwrap_or_else(|e| panic!("the close was refused: {e}"));
    assert!(!cx.volume(&n.work).exists() && !cx.volume(&n.home).exists());
    assert!(!agent.worktree_path.exists());
    assert!(is_closed(&cx, &agent).await);
}

#[tokio::test]
async fn a_container_agent_with_nothing_to_lose_closes_at_once() {
    let cx = container_fixture().await;
    let repo = cx.repo(Remote::Https).await;
    let mut events = cx
        .bus
        .subscribe(None)
        .unwrap_or_else(|e| panic!("no subscription: {e}"))
        .live;
    let fresh = cx.create(&repo, AgentProgram::ClaudeCode).await;
    let fresh = fresh.unwrap_or_else(|e| panic!("the agent was refused: {e}"));
    assert!(cx.volume(&cx.names(&fresh).work).exists());
    cx.svc
        .close_agent(fresh.id)
        .await
        .unwrap_or_else(|e| panic!("the close was refused: {e}"));
    assert!(!cx.volume(&cx.names(&fresh).work).exists());
    assert!(!cx.volume(&cx.names(&fresh).home).exists());
    assert!(!fresh.worktree_path.exists());
    let closed = loop {
        if let EventKind::AgentClosed { agent_id } = next_kind(&mut events).await {
            break agent_id;
        }
    };
    assert_eq!(closed, fresh.id);
    let emptied = cx.create(&repo, AgentProgram::ClaudeCode).await;
    let emptied = emptied.unwrap_or_else(|e| panic!("the agent was refused: {e}"));
    cx.fake
        .docker(&["volume", "rm", "-f", &cx.names(&emptied).work]);
    // Its work volume was listed as gone: nothing to lose.
    cx.svc
        .close_agent(emptied.id)
        .await
        .unwrap_or_else(|e| panic!("the close was refused: {e}"));
    assert!(!cx.volume(&cx.names(&emptied).home).exists());
}

#[tokio::test]
async fn a_close_the_engine_cannot_answer_is_refused_unless_told_to_discard() {
    let cx = container_fixture().await;
    let agent = container_agent(&cx).await;
    let n = cx.names(&agent);
    // No container starts: the status cannot be asked.
    cx.fake.set("exit", "125");
    assert_eq!(
        refusal(cx.svc.close_agent(agent.id).await),
        ("undelivered_work".into(), NOT_RUNNING.into())
    );
    assert!(!is_closed(&cx, &agent).await);
    assert!(cx.volume(&n.work).join(".git").is_dir());
    cx.svc
        .close_agent_with(agent.id, true)
        .await
        .unwrap_or_else(|e| panic!("the close was refused: {e}"));
    assert!(is_closed(&cx, &agent).await);
    assert!(!cx.volume(&n.work).exists() && !cx.volume(&n.home).exists());
}

#[tokio::test]
async fn a_close_while_docker_stops_keeps_the_work() {
    let cx = container_fixture().await;
    let agent = container_agent(&cx).await;
    let n = cx.names(&agent);
    // The creation's ready answer is kept (USABLE_FOR): the close asks no check, and its
    // volume listing is the first call the stopped engine refuses.
    cx.fake.set("state", "not_running");
    assert_eq!(
        refusal(cx.svc.close_agent(agent.id).await),
        ("undelivered_work".into(), NOT_RUNNING.into())
    );
    assert!(!is_closed(&cx, &agent).await);
    assert!(
        cx.volume(&n.work).join(".git").is_dir() && cx.volume(&n.home).is_dir(),
        "no answer is no \"gone\""
    );
    // Told to discard: closed; the removal fails, and is the next sweep's.
    cx.svc
        .close_agent_with(agent.id, true)
        .await
        .unwrap_or_else(|e| panic!("the close was refused: {e}"));
    assert!(is_closed(&cx, &agent).await);
    assert!(
        cx.volume(&n.work).exists(),
        "the stopped engine removed nothing"
    );
    // Never "": the fake exits 99 on a state it does not know.
    cx.fake.set("state", "ready");
    let ids = cx
        .store
        .container_agent_ids()
        .await
        .unwrap_or_else(|e| panic!("could not read the agents: {e}"));
    assert_eq!(ids.closed, [agent.id]);
    let engine = cx
        .programs
        .engine()
        .unwrap_or_else(|| panic!("the fixture has an engine"));
    let swept = engine
        .sweep(&cx.paths.home, &ids)
        .await
        .unwrap_or_else(|e| panic!("the sweep failed: {e:?}"));
    assert_eq!(
        swept,
        Swept {
            containers: 0,
            volumes: 2,
            kept: 0,
            left: 0
        },
        "a closed agent's volumes are the next sweep's"
    );
    assert!(!cx.volume(&n.work).exists() && !cx.volume(&n.home).exists());
}

#[tokio::test]
async fn closing_while_a_turn_runs_is_refused_as_today() {
    let cx = container_fixture().await;
    claude_inside(&cx, Some("3"));
    let agent = container_agent(&cx).await;
    say(&cx, &agent, "hello").await;
    assert_code(
        cx.svc.close_agent_with(agent.id, true).await,
        "turn_in_progress",
    );
    wait_done(&cx, agent.id).await;
    assert!(!is_closed(&cx, &agent).await);
}

// The sweep a close that could not remove its volumes owes

/// The daemon's start sweep, as `main` runs it: holding the gate, over this fixture's store.
async fn start_sweep(cx: &Cx) -> Option<Swept> {
    let engine = cx
        .programs
        .engine()
        .unwrap_or_else(|| panic!("the fixture has an engine"))
        .clone();
    let gate = engine.begin_sweep();
    sweep_at_start(engine, cx.store.clone(), cx.paths.home.clone(), gate).await
}

/// How many closes left their volumes to the start's sweep.
async fn owed(cx: &Cx) -> u64 {
    cx.store
        .container_sweep_owed()
        .await
        .unwrap_or_else(|e| panic!("could not read the mark: {e}"))
}

/// Closes `agent` with the engine stopped and told to discard: the removal cannot run.
async fn close_while_stopped(cx: &Cx, agent: &Agent) {
    cx.fake.set("state", "not_running");
    cx.svc
        .close_agent_with(agent.id, true)
        .await
        .unwrap_or_else(|e| panic!("the close was refused: {e}"));
    cx.fake.set("state", "ready");
}

#[tokio::test]
async fn a_close_that_could_not_remove_its_volumes_is_swept_at_the_next_start_with_worktree_the_default(
) {
    let cx = container_fixture().await;
    let agent = container_agent(&cx).await;
    let n = cx.names(&agent);
    assert_eq!(owed(&cx).await, 0);
    close_while_stopped(&cx, &agent).await;
    assert!(owed(&cx).await > 0, "the close owes a sweep");
    assert!(cx.volume(&n.work).exists());
    let swept = start_sweep(&cx)
        .await
        .unwrap_or_else(|| panic!("the owed sweep did not run"));
    assert_eq!((swept.volumes, swept.left), (2, 0));
    assert!(!cx.volume(&n.work).exists() && !cx.volume(&n.home).exists());
    assert_eq!(owed(&cx).await, 0, "a full sweep clears the mark");
}

#[tokio::test]
async fn nothing_owed_and_worktree_the_default_the_start_makes_no_engine_call() {
    let cx = container_fixture().await;
    let agent = container_agent(&cx).await;
    cx.svc
        .close_agent(agent.id)
        .await
        .unwrap_or_else(|e| panic!("the close was refused: {e}"));
    assert_eq!(owed(&cx).await, 0, "a clean close owes nothing");
    let before = cx.fake.calls().len();
    assert_eq!(start_sweep(&cx).await, None);
    assert_eq!(cx.fake.calls().len(), before);
}

#[tokio::test]
async fn an_owed_sweep_with_the_engine_still_stopped_removes_nothing_and_stays_owed() {
    let cx = container_fixture().await;
    let agent = container_agent(&cx).await;
    let n = cx.names(&agent);
    close_while_stopped(&cx, &agent).await;
    cx.fake.set("state", "not_running");
    assert_eq!(start_sweep(&cx).await, None);
    assert!(owed(&cx).await > 0);
    cx.fake.set("state", "ready");
    assert!(cx.volume(&n.work).exists() && cx.volume(&n.home).exists());
}

#[tokio::test]
async fn a_clean_close_of_another_agent_does_not_forget_a_failed_removal() {
    let cx = container_fixture().await;
    let a = container_agent(&cx).await;
    let b = container_agent(&cx).await;
    close_while_stopped(&cx, &a).await;
    cx.svc
        .close_agent(b.id)
        .await
        .unwrap_or_else(|e| panic!("the close was refused: {e}"));
    assert!(!cx.volume(&cx.names(&b).work).exists());
    assert!(owed(&cx).await > 0, "a's failed removal is still owed");
}

#[tokio::test]
async fn an_owed_sweep_whose_volume_removal_fails_stays_owed() {
    let cx = container_fixture().await;
    let agent = container_agent(&cx).await;
    let n = cx.names(&agent);
    close_while_stopped(&cx, &agent).await;
    // A container of another home still mounts both volumes: the sweep does not
    // remove it, and the engine refuses to remove what it mounts.
    let other = cx.fake.dir().join("containers/other");
    std::fs::create_dir_all(&other).unwrap_or_else(|e| panic!("no container folder: {e}"));
    std::fs::write(other.join("labels"), "smithagents.home=another\n")
        .unwrap_or_else(|e| panic!("could not write: {e}"));
    std::fs::write(other.join("volumes"), format!("{}\n{}\n", n.work, n.home))
        .unwrap_or_else(|e| panic!("could not write: {e}"));
    let swept = start_sweep(&cx)
        .await
        .unwrap_or_else(|| panic!("the owed sweep did not run"));
    assert_eq!((swept.volumes, swept.left), (0, 2));
    assert!(owed(&cx).await > 0, "volumes were left");
    assert!(cx.volume(&n.work).exists());
}

#[tokio::test]
async fn closing_a_worktree_agent_records_no_engine_call() {
    let cx = container_fixture().await;
    let repo = cx.repo(Remote::Https).await;
    let agent = cx
        .svc
        .create_agent(repo.id)
        .await
        .unwrap_or_else(|e| panic!("the agent was refused: {e}"));
    assert!(!agent.worktree_path.as_os_str().is_empty());
    cx.svc
        .close_agent(agent.id)
        .await
        .unwrap_or_else(|e| panic!("the close was refused: {e}"));
    assert!(cx.fake.calls().is_empty(), "{:?}", cx.fake.calls());
    assert_eq!(owed(&cx).await, 0);
}

// ---------------------------------------------------------------------------
// The choice reaches New agent and an intent's start

#[tokio::test]
async fn new_agent_under_a_container_default_makes_a_container_agent() {
    let cx = container_fixture().await;
    let repo = cx.repo(Remote::Https).await;
    cx.set_default_isolation(Isolation::Container).await;
    // No claude on this computer (the fixture's program service finds none): a container agent
    // needs none.
    let agent = cx
        .svc
        .create_agent_with_program(repo.id, None, None, None)
        .await
        .unwrap();
    assert_eq!(agent.isolation, Isolation::Container);
    assert!(cx.volume(&cx.names(&agent).work).join(".git").is_dir());
    // A request that names a local branch and no isolation is a worktree agent, which runs
    // claude here: the host's check, as today.
    let from_branch = cx
        .svc
        .create_agent_with_program(repo.id, Some("main"), None, None)
        .await;
    assert_code(from_branch, "program_unavailable");
    let asked = cx
        .svc
        .create_agent_with_program(repo.id, Some("main"), None, Some(Isolation::Container))
        .await;
    assert_code(asked, "container_from_branch");
    let plain = cx.plain_repo().await;
    let on_plain = cx
        .svc
        .create_agent_with_program(plain.id, None, None, Some(Isolation::Container))
        .await;
    assert_code(on_plain, "needs_source_control");
    let folder = cx
        .svc
        .create_agent_with_program(repo.id, None, None, Some(Isolation::Folder))
        .await;
    assert_eq!(
        refusal(folder),
        ("invalid_isolation".into(), INVALID_ISOLATION.into())
    );
}

#[tokio::test]
async fn new_agent_under_a_worktree_default_is_a_worktree_agent_and_runs_no_docker() {
    let cx = container_fixture_with_claude().await;
    let repo = cx.repo(Remote::Https).await;
    let agent = cx
        .svc
        .create_agent_with_program(repo.id, None, None, None)
        .await
        .unwrap();
    assert_eq!(agent.isolation, Isolation::Worktree);
    assert!(cx.fake.calls().is_empty(), "{:?}", cx.fake.calls());
    let asked = cx
        .svc
        .create_agent_with_program(repo.id, None, None, Some(Isolation::Container))
        .await
        .unwrap();
    assert_eq!(asked.isolation, Isolation::Container);
}

#[tokio::test]
async fn an_intent_under_a_container_default_starts_a_container_agent() {
    let cx = container_fixture().await;
    claude_inside(&cx, None);
    let repo = cx.repo(Remote::Https).await;
    cx.set_default_isolation(Isolation::Container).await;
    let x = cx.intent(&repo, "fix-login", None).await;
    let sent = cx.intents.start(x.id).await.unwrap();
    let agent = cx.agent_of(&sent).await;
    assert_eq!(
        (agent.isolation, agent.branch.as_deref()),
        (Isolation::Container, Some("intent/fix-login"))
    );
    let append = cx.store.agent_system_prompt_append(agent.id).await.unwrap();
    assert_eq!(append.as_deref(), Some(CONTAINER_SYSTEM_APPEND));
    // Its first turn ran in the container.
    assert_eq!(wait_done(&cx, agent.id).await, AgentState::Done);
    let turn = cx.names(&agent).turn;
    assert!(cx
        .fake
        .calls()
        .iter()
        .any(|c| name_of(c) == Some(turn.as_str())));
    // A re-run's case: a closed row already holds `intent/<slug>` (an earlier agent of the
    // intent, whose push may be on the remote): the suffix, so this push never meets that one.
    let y = cx.intent(&repo, "fix-auth", None).await;
    let held = cx
        .svc
        .create_agent_with(
            repo.id,
            CreateAgentOptions {
                branch: Some("intent/fix-auth".into()),
                isolation: Isolation::Container,
                ..CreateAgentOptions::default()
            },
        )
        .await
        .unwrap();
    cx.svc.close_agent_with(held.id, true).await.unwrap();
    let second = cx.agent_of(&cx.intents.start(y.id).await.unwrap()).await;
    let hex = y.id.0.simple().to_string();
    assert_eq!(
        second.branch.as_deref(),
        Some(format!("intent/fix-auth-{}", &hex[..6]).as_str())
    );
    assert_eq!(wait_done(&cx, second.id).await, AgentState::Done);
}

#[tokio::test]
async fn an_intent_s_container_start_resolves_the_environment_once() {
    let cx = container_fixture().await;
    claude_inside(&cx, None);
    let repo = cx.repo(Remote::Https).await;
    cx.set_default_isolation(Isolation::Container).await;
    let x = cx.intent(&repo, "resolve-once", None).await;
    let before = cx.env.asked.load(Ordering::SeqCst);
    let sent = cx
        .intents
        .start(x.id)
        .await
        .unwrap_or_else(|e| panic!("the start was refused: {e}"));
    // The count is read before the first turn's own work is waited for: the start resolves the
    // environment for the container check and for the first message from one answer.
    assert_eq!(cx.env.asked.load(Ordering::SeqCst) - before, 1);
    let agent = cx.agent_of(&sent).await;
    assert_eq!(wait_done(&cx, agent.id).await, AgentState::Done);
}

// Decision 182 (d): a container start holds its program's start gate while it resolves its
// environment only and gives it back before the clone, so a change of the program's sign-in
// folder (an assignment's quiet window) made while the clone runs (up to ten minutes) is not
// refused.
#[tokio::test]
async fn an_assignment_made_while_a_container_start_s_clone_runs_is_not_refused() {
    let cx = container_fixture().await;
    claude_inside(&cx, None);
    let repo = cx.repo(Remote::Https).await;
    cx.set_default_isolation(Isolation::Container).await;
    let x = cx.intent(&repo, "slow-clone", None).await;
    cx.fake.set("hang", "run");
    let starting = tokio::spawn({
        let intents = cx.intents.clone();
        async move { intents.start(x.id).await }
    });
    wait_for_file(&cx.fake.dir().join("hang.pid")).await;
    let quiet = tokio::time::timeout(
        Duration::from_secs(2),
        cx.svc.quiet_program(AgentProgram::ClaudeCode),
    )
    .await
    .unwrap_or_else(|_| panic!("the window waited for the clone"));
    let quiet = quiet.unwrap_or_else(|e| panic!("the window was refused while the clone ran: {e}"));
    drop(quiet);
    // Let the held clone end, and the start with it.
    cx.fake.set("hang", "");
    kill_pid(&cx.fake.dir().join("hang.child.pid"));
    let sent = tokio::time::timeout(WAIT, starting)
        .await
        .unwrap_or_else(|_| panic!("the start did not end"))
        .unwrap_or_else(|e| panic!("the start's task failed: {e}"))
        .unwrap_or_else(|e| panic!("the start was refused: {e}"));
    assert_eq!(sent.state, IntentState::Sent);
    let agent = cx.agent_of(&sent).await;
    assert_eq!(agent.isolation, Isolation::Container);
    wait_done(&cx, agent.id).await;
    wait_until_gone(&cx.fake.dir().join("hang.child.pid")).await;
}

// Decision 182 (d), its first half: a container start holds its program's start gate while its
// environment resolves, so an assignment's quiet window made then is refused (409
// `turn_in_progress`) and the start resolves, and runs, under the one record; the window is
// granted once the start has its environment.
#[tokio::test]
async fn a_container_start_holds_the_start_gate_while_its_environment_resolves() {
    let cx = container_fixture().await;
    claude_inside(&cx, None);
    let repo = cx.repo(Remote::Https).await;
    cx.set_default_isolation(Isolation::Container).await;
    let x = cx.intent(&repo, "resolving", None).await;
    cx.env.stall();
    let starting = tokio::spawn({
        let intents = cx.intents.clone();
        async move { intents.start(x.id).await }
    });
    wait_until("the start's environment", Duration::from_secs(8), || {
        cx.env.reached.load(Ordering::SeqCst) > 0
    })
    .await;
    // The environment is being resolved: the window is refused, and it takes nothing.
    assert_code(
        cx.svc.quiet_program(AgentProgram::ClaudeCode).await,
        "turn_in_progress",
    );
    // Another program's window is not this one's.
    drop(
        cx.svc
            .quiet_program(AgentProgram::Codex)
            .await
            .unwrap_or_else(|e| panic!("another program's window was refused: {e}")),
    );
    cx.env.let_go();
    let sent = tokio::time::timeout(WAIT, starting)
        .await
        .unwrap_or_else(|_| panic!("the start did not end"))
        .unwrap_or_else(|e| panic!("the start's task failed: {e}"))
        .unwrap_or_else(|e| panic!("the start was refused: {e}"));
    assert_eq!(sent.state, IntentState::Sent);
    let agent = cx.agent_of(&sent).await;
    assert_eq!(agent.isolation, Isolation::Container);
    wait_done(&cx, agent.id).await;
    // The start has ended and given the gate back: the window is granted.
    drop(
        cx.svc
            .quiet_program(AgentProgram::ClaudeCode)
            .await
            .unwrap_or_else(|e| panic!("the window was refused after the start: {e}")),
    );
}

#[tokio::test]
async fn an_intent_from_a_local_branch_is_a_worktree_under_a_container_default() {
    let cx = container_fixture_with_claude().await;
    let repo = cx.repo(Remote::Https).await;
    cx.set_default_isolation(Isolation::Container).await;
    common::git(&repo.path, &["branch", "feature/base"]);
    let x = cx.intent(&repo, "from-branch", Some("feature/base")).await;
    let sent = cx.intents.start(x.id).await.unwrap();
    let agent = cx.agent_of(&sent).await;
    assert_eq!(agent.isolation, Isolation::Worktree);
    assert_eq!(wait_done(&cx, agent.id).await, AgentState::Done);
    assert!(
        cx.calls_of("run").is_empty(),
        "no container ran: {:?}",
        cx.fake.calls()
    );
}

#[tokio::test]
async fn a_container_refusal_is_the_intent_s_start_error_and_never_a_worktree() {
    let cx = container_fixture_with_claude().await;
    cx.set_default_isolation(Isolation::Container).await;
    let ssh = cx.repo(Remote::Ssh).await;
    let x = cx.intent(&ssh, "no-https", None).await;
    cx.intents.start(x.id).await.unwrap_err();
    let after = cx.intents.get(x.id).await.unwrap();
    assert_eq!(after.state, IntentState::Complete);
    let sentence = "A container pushes over HTTPS with a token. This repository's remote is not an https address; change the remote or use a worktree.";
    assert_eq!(
        after.last_start_error.as_deref(),
        Some(format!("could not start the agent: {sentence}").as_str())
    );
    assert!(cx.store.list_agents(true).await.unwrap().is_empty());
    assert!(cx.fake.calls().is_empty(), "{:?}", cx.fake.calls());
}

#[tokio::test]
async fn a_held_program_refuses_an_intent_s_container_start() {
    let cx = container_fixture().await;
    claude_inside(&cx, None);
    let repo = cx.repo(Remote::Https).await;
    cx.set_default_isolation(Isolation::Container).await;
    let until = Utc::now() + TimeDelta::minutes(15);
    cx.programs
        .set_hold(
            AgentProgram::ClaudeCode,
            HoldReason::Failing,
            Some(until),
            None,
        )
        .await
        .unwrap_or_else(|e| panic!("could not hold the program: {e}"));
    let x = cx.intent(&repo, "held", None).await;
    // As for a worktree start, a held program is no failed start: the intent waits, queued, with
    // no start error, and nothing is made.
    let waits = cx.intents.start(x.id).await.unwrap();
    assert_eq!(
        (waits.state, waits.last_start_error, waits.agent_id),
        (IntentState::Queued, None, None)
    );
    assert!(cx.store.list_agents(true).await.unwrap().is_empty());
    assert!(cx.fake.calls().is_empty(), "{:?}", cx.fake.calls());
}

// Decision 182 (a): a container agent signs in with the same token the host's sign-in expects, so
// the program's hold refuses it for every reason of the sign-in assignment too, as it does for
// a limit, a refusal or failing: its message is refused `program_held` and an intent's container
// start waits, queued, with nothing made.
#[tokio::test]
async fn a_program_held_for_its_sign_in_refuses_a_container_message_and_start() {
    let cx = container_fixture().await;
    claude_inside(&cx, None);
    let repo = cx.repo(Remote::Https).await;
    let agent = container_agent(&cx).await;
    cx.set_default_isolation(Isolation::Container).await;
    for (n, reason) in [
        HoldReason::SignedOut,
        HoldReason::AccountOnHold,
        HoldReason::Organization,
        HoldReason::OtherSignIn,
        HoldReason::Gone,
    ]
    .into_iter()
    .enumerate()
    {
        cx.programs
            .set_hold(
                AgentProgram::ClaudeCode,
                reason,
                None,
                Some("check:digest".into()),
            )
            .await
            .unwrap_or_else(|e| panic!("could not hold the program: {e}"));
        let calls = cx.fake.calls().len();
        assert_code(
            cx.svc.send_message(agent.id, "hi".into()).await,
            "program_held",
        );
        let x = cx.intent(&repo, &format!("held-{n}"), None).await;
        let waits = cx.intents.start(x.id).await.unwrap();
        assert_eq!(
            (waits.state, waits.last_start_error, waits.agent_id),
            (IntentState::Queued, None, None),
            "{reason:?}"
        );
        assert_eq!(
            cx.fake.calls().len(),
            calls,
            "{reason:?}: the engine was asked"
        );
    }
    let kept = cx.store.list_messages(agent.id, 0, 100).await;
    assert!(kept.is_ok_and(|messages| messages.is_empty()));
    let agents = cx.store.list_agents(true).await.unwrap();
    assert_eq!(agents.len(), 1, "no agent was made by a start");
}

// A clone and a push with a token

/// One git call a run of the fake engine made, as its shim recorded it.
#[derive(Debug, Clone, PartialEq, Eq)]
struct GitCall {
    run: String,
    allow: String,
    ssl_no_verify: bool,
    token: bool,
    user: bool,
    args: Vec<String>,
}

impl GitCall {
    /// Whether one of its arguments is `arg`.
    fn has(&self, arg: &str) -> bool {
        self.args.iter().any(|a| a == arg)
    }
}

/// The git calls of the run named `run`, in order (none when the shim wrote no log).
fn git_calls_of(cx: &Cx, run: &str) -> Vec<GitCall> {
    let text = std::fs::read_to_string(cx.fake.dir().join("git.log")).unwrap_or_default();
    text.lines()
        .filter_map(|line| {
            let mut parts = line.split('\u{1f}');
            let mut field = |key: &str| {
                parts
                    .next()
                    .and_then(|p| p.strip_prefix(key))
                    .map(str::to_owned)
            };
            let (of, allow, ssl, token, user) = (
                field("run=")?,
                field("allow=")?,
                field("ssl=")?,
                field("token=")?,
                field("user=")?,
            );
            (of == run).then(|| GitCall {
                run: of,
                allow,
                ssl_no_verify: ssl == "set",
                token: token == "set",
                user: user == "set",
                args: parts.map(str::to_owned).collect(),
            })
        })
        .collect()
}

/// The index of the first call that has `arg`.
fn position_of(calls: &[GitCall], arg: &str) -> usize {
    calls
        .iter()
        .position(|c| c.has(arg))
        .unwrap_or_else(|| panic!("no git {arg}"))
}

#[tokio::test]
async fn a_clone_and_a_push_with_a_token_run_https_alone_and_check_the_address() {
    let cx = container_fixture().await;
    let agent = agent_with_credential(&cx).await;
    commit_in(&cx, &agent, "one.txt");
    deliver(&cx, &agent).await;
    let names = cx.names(&agent);
    let setup = git_calls_of(&cx, &names.setup);
    let clone = position_of(&setup, "clone");
    assert!(
        setup[..clone].iter().any(|c| c.has("--get-url")),
        "the address was not asked before the clone"
    );
    let push = git_calls_of(&cx, &names.push);
    let pushed = position_of(&push, "push");
    // The `--push --all` question is the push's guard; the `--all` one, asked as itself, is
    // belt and braces.
    assert!(
        push[..pushed]
            .iter()
            .any(|c| c.has("get-url") && c.has("--all") && !c.has("--push")),
        "the fetch address was not asked before the push"
    );
    assert!(
        push[..pushed]
            .iter()
            .any(|c| c.has("get-url") && c.has("--push") && c.has("--all")),
        "the push address was not asked before the push"
    );
    for call in [&setup[clone], &push[pushed]] {
        assert_eq!(call.allow, "https", "{:?}", call.args);
        for guard in [
            "protocol.http.allow=never",
            "http.sslVerify=true",
            "core.hooksPath=/dev/null",
        ] {
            assert!(call.has(guard), "{guard}: {:?}", call.args);
        }
    }
    assert_eq!(
        push[position_of(&push, "fetch")].allow,
        "file",
        "the local fetch is the run's own"
    );
}

#[tokio::test]
async fn the_token_s_variables_are_only_in_the_two_calls_that_carry_it() {
    let cx = container_fixture().await;
    cx.fake.set("env", "GIT_SSL_NO_VERIFY=1\n");
    let agent = agent_with_credential(&cx).await;
    commit_in(&cx, &agent, "one.txt");
    deliver(&cx, &agent).await;
    let names = cx.names(&agent);
    let calls: Vec<GitCall> = git_calls_of(&cx, &names.setup)
        .into_iter()
        .chain(git_calls_of(&cx, &names.push))
        .collect();
    assert!(!calls.is_empty(), "the shim recorded no git call");
    for call in calls {
        let carries = call.has("clone") || call.has("push");
        assert_eq!(call.token, carries, "{:?}", call.args);
        assert_eq!(call.user, carries, "{:?}", call.args);
        // A run's own GIT_SSL_NO_VERIFY reaches every call but the two that carry the token.
        assert_eq!(call.ssl_no_verify, !carries, "{:?}", call.args);
    }
}

#[tokio::test]
async fn an_address_the_image_s_git_would_rewrite_is_never_given_the_token() {
    let cx = container_fixture().await;
    cx.fake.set(
        "config",
        "url.https://127.0.0.1:9/other/.insteadOf=https://example.invalid/\n",
    );
    cx.env.give_git(PUSH_USER, PUSH_TOKEN);
    let repo = cx.repo(Remote::Https).await;
    let (code, sentence) = refusal(cx.create(&repo, AgentProgram::ClaudeCode).await);
    assert_eq!(
        (code.as_str(), sentence.as_str()),
        (
            "container_clone_failed",
            "The clone of the repository failed: the image's git configuration changes the address git would use, so the token is not given to it."
        )
    );
    let setup = git_calls_of(&cx, &cx.names_of_last_setup());
    assert!(!setup.iter().any(|c| c.has("clone")), "{setup:?}");
}

/// Deliver of an agent made with a credential and one commit, after `config` (a line of the
/// fake's configuration keys) is set: refused before any push.
async fn the_push_is_refused_after(config: &str) {
    let cx = container_fixture().await;
    let agent = agent_with_credential(&cx).await;
    commit_in(&cx, &agent, "one.txt");
    cx.fake.set("config", config);
    let (code, sentence) = refusal(cx.svc.deliver(agent.id).await);
    assert_eq!(
        (code.as_str(), sentence.as_str()),
        (
            "delivery_failed",
            "The push to origin failed: git would push to another address than the remote's."
        ),
        "{config}"
    );
    assert!(
        !git_calls_of(&cx, &cx.names(&agent).push)
            .iter()
            .any(|c| c.has("push")),
        "{config}"
    );
}

#[tokio::test]
async fn a_push_only_rewrite_is_never_given_the_token() {
    the_push_is_refused_after(
        "url.https://127.0.0.1:9/other/.pushInsteadOf=https://example.invalid/\n",
    )
    .await;
}

#[tokio::test]
async fn a_push_address_of_the_image_s_own_is_never_given_the_token() {
    the_push_is_refused_after("remote.sa-push.pushurl=https://127.0.0.1:9/other/alpha.git\n").await;
}

#[tokio::test]
async fn an_origin_of_the_image_s_own_is_never_given_the_token() {
    for config in [
        "remote.origin.url=https://127.0.0.1:9/other/alpha.git\n",
        "remote.origin.pushurl=https://127.0.0.1:9/other/alpha.git\n",
    ] {
        let cx = container_fixture().await;
        cx.fake.set("config", config);
        cx.env.give_git(PUSH_USER, PUSH_TOKEN);
        let repo = cx.repo(Remote::Https).await;
        let (code, sentence) = refusal(cx.create(&repo, AgentProgram::ClaudeCode).await);
        assert_eq!(
            (code.as_str(), sentence.as_str()),
            (
                "container_clone_failed",
                "The clone of the repository failed: git would clone from another address than the remote's."
            ),
            "{config}"
        );
        let setup = git_calls_of(&cx, &cx.names_of_last_setup());
        assert!(!setup.iter().any(|c| c.has("clone")), "{config}: {setup:?}");
    }
}

#[tokio::test]
async fn an_address_holding_an_equals_sign_is_never_given_the_token() {
    let cx = container_fixture().await;
    cx.env.give_git(PUSH_USER, PUSH_TOKEN);
    let repo = repo_at(&cx, "https://example.invalid/octo/alpha.v=2.git").await;
    let (code, sentence) = refusal(cx.create(&repo, AgentProgram::ClaudeCode).await);
    assert_eq!(
        (code.as_str(), sentence.as_str()),
        (
            "container_clone_failed",
            "The clone of the repository failed: the address holds an =, so the token is not given to it."
        )
    );
    let setup = git_calls_of(&cx, &cx.names_of_last_setup());
    assert!(
        !setup.iter().any(|c| c.has("--get-url") || c.has("clone")),
        "{setup:?}"
    );
}

#[tokio::test]
async fn a_clone_without_a_token_asks_no_address_and_runs_https_alone() {
    let cx = container_fixture().await;
    let agent = container_agent(&cx).await;
    let setup = git_calls_of(&cx, &cx.names(&agent).setup);
    let clone = setup
        .iter()
        .find(|c| c.has("clone"))
        .unwrap_or_else(|| panic!("no clone: {setup:?}"));
    assert_eq!(clone.allow, "https");
    assert!(clone.has("protocol.http.allow=never"));
    assert!(
        !clone.token && !setup.iter().any(|c| c.has("--get-url")),
        "{setup:?}"
    );
}

#[tokio::test]
async fn a_configured_transport_never_runs_with_the_token() {
    let cx = container_fixture().await;
    let ran = cx.fake.dir().join("canary.ran");
    smithagents_test_support::shell_script(
        &cx.fake.dir().join("bin/git-remote-canary"),
        &format!("touch '{}'\nexit 1", ran.display()),
    );
    // The run's own list lets the canary through: only the clone's own `https` can stop it.
    cx.fake.set("allow", "file:canary");
    cx.fake.set("config", "remote.origin.vcs=canary\n");
    cx.env.give_git(PUSH_USER, PUSH_TOKEN);
    let repo = cx.repo(Remote::Https).await;
    let (code, _) = refusal(cx.create(&repo, AgentProgram::ClaudeCode).await);
    assert_eq!(code, "container_clone_failed");
    assert!(!ran.exists(), "the configured transport ran with the token");
}

/// The same for the push: a `vcs` on its own remote is not run with the token.
#[tokio::test]
async fn a_configured_transport_never_runs_with_the_token_in_the_push() {
    let cx = container_fixture().await;
    let ran = cx.fake.dir().join("canary.ran");
    smithagents_test_support::shell_script(
        &cx.fake.dir().join("bin/git-remote-canary"),
        &format!("touch '{}'\nexit 1", ran.display()),
    );
    let agent = agent_with_credential(&cx).await;
    commit_in(&cx, &agent, "one.txt");
    cx.fake.set("allow", "file:canary");
    cx.fake.set("config", "remote.sa-push.vcs=canary\n");
    let (code, _) = refusal(cx.svc.deliver(agent.id).await);
    assert_eq!(code, "delivery_failed");
    assert!(!ran.exists(), "the configured transport ran with the token");
}

/// The shim hands git `file` in place of a script's list, so the canary shows only that a list
/// was set: this shows which. Its messages name the variable, never a value.
#[tokio::test]
async fn every_call_holding_the_token_was_given_https_alone() {
    let cx = container_fixture().await;
    let agent = agent_with_credential(&cx).await;
    commit_in(&cx, &agent, "one.txt");
    deliver(&cx, &agent).await;
    let names = cx.names(&agent);
    let holding: Vec<GitCall> = git_calls_of(&cx, &names.setup)
        .into_iter()
        .chain(git_calls_of(&cx, &names.push))
        .filter(|c| c.token)
        .collect();
    assert_eq!(
        holding.len(),
        2,
        "the clone and the push hold the token, and nothing else does"
    );
    for call in holding {
        assert!(
            call.allow == "https",
            "a call holding the token was not given GIT_ALLOW_PROTOCOL=https alone"
        );
    }
}

#[tokio::test]
async fn a_hook_path_of_the_image_s_own_never_runs_with_the_token() {
    let cx = container_fixture().await;
    let hooks = cx.tmp.path().join("hooks");
    let with_token = cx.tmp.path().join("hook.with-token");
    std::fs::create_dir_all(&hooks).unwrap_or_else(|e| panic!("the hooks folder: {e}"));
    smithagents_test_support::shell_script(
        &hooks.join("post-checkout"),
        &format!(
            "if [ -n \"${{SMITHAGENTS_GIT_TOKEN+set}}\" ]; then touch '{}'; fi\nexit 0",
            with_token.display()
        ),
    );
    cx.fake
        .set("config", &format!("core.hooksPath={}\n", hooks.display()));
    cx.env.give_git(PUSH_USER, PUSH_TOKEN);
    let repo = cx.repo(Remote::Https).await;
    cx.create(&repo, AgentProgram::ClaudeCode)
        .await
        .unwrap_or_else(|e| panic!("the agent was refused: {e}"));
    // The token-free `git switch -c` may run the hook; the clone, which holds the token, never.
    assert!(
        !with_token.exists(),
        "a hook of the image's configuration ran with the token"
    );
}
