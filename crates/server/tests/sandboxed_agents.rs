//! A new agent's sandbox: the checks in their order, `prepare`, the agent's row,
//! and an intent's agent. The test adapter stands in for every tool, and the
//! agents' turns run through `FakeHarness`, which runs nothing. A canary `box`
//! sits in a folder of its own that no plugin manager's finder reads and that a
//! flag gives the sandbox service; each test ends asserting it never ran.
#![cfg(unix)]

mod common;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use async_trait::async_trait;
use axum::body::Body;
use axum::http::{header, Request, StatusCode};
use chrono::Utc;
use futures::stream::{self, BoxStream, StreamExt};
use http_body_util::BodyExt;
use smithagents_core::agent::{
    AddSourceControl, Agent, AgentProgram, AgentState, Isolation, Repo, Role, TurnMode,
    KEY_SOURCE_NOTICE,
};
use smithagents_core::event::{Event, EventKind};
use smithagents_core::ids::{AgentId, IntentId, ItemId, RepoId};
use smithagents_core::intent::{
    AgentDefaults, Content, CreateIntentRequest, Intent, IntentKind, IntentState, IntentVersion,
    IsolationSettings, Item, ItemStatus, Phase, Seed, SeedInput, SeedSource, VersionAuthor,
};
use smithagents_core::limits::{PlanStatus, RateLimitReading};
use smithagents_core::program::{HoldReason, ProgramHold};
use smithagents_core::sandbox::{
    self, AgentSandbox, BoxPolicy, BoxSettings, RecordState, RouteHeader, RouteKind, SandboxChoice,
    SandboxKind, SandboxSettings, SandboxState, SecretRoute,
};
use smithagents_plugin_host::{CommandFinder, CommandOverride, OverrideTo, Secret, StaticSecrets};
use smithagents_plugin_protocol::Manifest;
use smithagents_server::api::{router, AppState};
use smithagents_server::brief::SANDBOX_SENTENCE;
use smithagents_server::engine::check::NOT_INSTALLED;
use smithagents_server::events::{DeltaHub, EventBus};
use smithagents_server::feedback::FeedbackService;
use smithagents_server::harness::fake::FakeHarness;
use smithagents_server::harness::programs::Programs;
use smithagents_server::harness::{
    Harness, HarnessError, HarnessEvent, KeySource, Refusal, SignInReading, StructuredRequest,
    StructuredResult, TurnPlace, TurnRequest,
};
use smithagents_server::intents::{IntentService, IntentServiceConfig};
use smithagents_server::limits::SystemClock;
use smithagents_server::paths::Paths;
use smithagents_server::plugins::{
    embedded_plugins, LoadedPlugin, ManagerConfig, Origin, PluginBackend, PluginManager,
    WorktreeWork, DOCKER_SANDBOXES_PLUGIN_ID, STRANDS_BOX_PLUGIN_ID,
};
use smithagents_server::programs::{ProgramService, USABLE_FOR};
use smithagents_server::repo_coord::RepoCoordinator;
use smithagents_server::sandbox::fake::{FakeCall, FakeSandbox};
use smithagents_server::sandbox::machine::Machine;
use smithagents_server::sandbox::routes::RouteTable;
use smithagents_server::sandbox::service::{
    could_not_be_checked, does_not_guard, not_provided, sweep_sandboxes_at_start, turned_off,
    SandboxConfig, SandboxService, SANDBOX_CHECK_FOR,
};
use smithagents_server::sandbox::{
    RecordEntry, SandboxAdapters, SandboxCode, SandboxRefusal, SandboxRun, SandboxedAgent,
    ToolAnswer, ToolRecord,
};
use smithagents_server::secrets::{AgentEnv, AgentEnvSource, GitCredential, SecretsService};
use smithagents_server::service::{
    sandbox_program_unsupported, sign_in_not_carried, AgentService, AgentServiceConfig,
    CreateAgentOptions, ServiceError, NOT_FOR_CONTAINER, SIGN_IN_NEEDS_VARIABLE,
};
use smithagents_server::sign_ins::turn::TurnSignal;
use smithagents_server::store::Store;
use smithagents_server::tasks::TaskScope;
use tempfile::TempDir;
use tokio::sync::{broadcast, Notify};
use tower::ServiceExt;

use common::sandbox::{canary, DOCKER_SANDBOXES_MANIFEST, STRANDS_BOX_MANIFEST};

const UBUNTU_24_04: &str = "NAME=\"Ubuntu\"\nVERSION_ID=\"24.04\"\nID=ubuntu\n";
/// The origin of the git repository: set as configuration, never fetched.
const REMOTE_URL: &str = "https://example.invalid/octo/alpha.git";
/// A key a leak would show.
const API_KEY: &str = "sa-key-0001aaaa";
/// Upper bound for anything the tests wait on; only guards against a hang.
const WAIT: Duration = Duration::from_secs(10);

/// What a case changes; `SxSetup::default()` is the standard fixture.
struct SxSetup {
    /// The test manifest.
    manifest: String,
    /// What the `FakeSandbox` wraps, set before the manager reads
    /// `SandboxAdapters::words()` (`ManagerConfig::isolation_adapters` is a
    /// snapshot, so a later `fake.wrapping(..)` changes nothing).
    wraps: Vec<AgentProgram>,
    /// The tool the manifest provides and the `FakeSandbox` stands in for.
    kind: SandboxKind,
    /// Whether a `FakeSandbox` is registered for `kind`.
    adapter: bool,
    /// The agent environment's first answer.
    env: Vec<(String, String)>,
    /// Whether the program service keeps holds, so a hold a turn sets can be read.
    holds: bool,
    /// Whether the harness is the daemon's own (`Programs`, over the program
    /// service), so a turn goes through `Programs::run_turn`; the harness the
    /// test is given is then not used.
    real_harness: bool,
    /// The body of a stand-in written as the tool's file in place of the
    /// canary: a turn's `FakeSandbox::turn_command` spawns the tool file.
    tool: Option<String>,
    /// Whether this computer has a `claude` in the folder its program service
    /// looks in.
    claude: bool,
}

/// Written by hand: its defaults are not the types' own.
impl Default for SxSetup {
    fn default() -> Self {
        SxSetup {
            manifest: STRANDS_BOX_MANIFEST.to_owned(),
            wraps: vec![AgentProgram::ClaudeCode],
            kind: SandboxKind::StrandsBox,
            adapter: true,
            env: vec![
                ("ANTHROPIC_API_KEY".to_owned(), API_KEY.to_owned()),
                ("NPM_TOKEN".to_owned(), "5ecret-npm-77".to_owned()),
            ],
            holds: false,
            real_harness: false,
            tool: None,
            claude: true,
        }
    }
}

/// The agent environment: an `AgentEnvSource` whose answer sits behind a
/// `Mutex`, first `setup.env`.
struct SxEnv {
    vars: Mutex<Vec<(String, String)>>,
    /// How many turns told the source what they read.
    noted: Mutex<usize>,
}

#[async_trait]
impl AgentEnvSource for SxEnv {
    async fn agent_env(&self) -> Result<AgentEnv, String> {
        let vars = self.vars.lock().unwrap_or_else(PoisonError::into_inner);
        Ok(AgentEnv::new(
            vars.iter()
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

    async fn note_turn(&self, _program: AgentProgram, _signal: TurnSignal) {
        *self.noted.lock().unwrap_or_else(PoisonError::into_inner) += 1;
    }
}

/// A sandbox test's world: the services over one store, the test adapter, and
/// a git repository and a plain folder.
struct Sx {
    /// Holds the repositories and the home folder for the test's life.
    _tmp: Arc<TempDir>,
    /// The canary `box`'s folder: no manager's finder reads it.
    tools: Arc<TempDir>,
    store: Store,
    paths: Paths,
    bus: EventBus,
    harness: Arc<dyn Harness>,
    env: Arc<SxEnv>,
    plugins: PluginManager,
    programs: ProgramService,
    svc: AgentService,
    intents: IntentService,
    /// The daemon's task scope: cancelling it is the daemon's stop.
    tasks: TaskScope,
    /// The coordinator `svc` was given, whose repository locks a test can hold.
    repo_coord: RepoCoordinator,
    fake: Arc<FakeSandbox>,
    /// The tool the test adapter stands in for.
    kind: SandboxKind,
    git: Repo,
    plain: Repo,
}

/// What an `Sx` made again keeps of the first: its folders, store and
/// repositories.
struct Shared {
    tmp: Arc<TempDir>,
    tools: Arc<TempDir>,
    store: Store,
    paths: Paths,
    repos: Option<(Repo, Repo)>,
}

/// The tool's command and the flag that names its file.
fn tool_names(kind: SandboxKind) -> (&'static str, &'static str) {
    match kind {
        SandboxKind::StrandsBox => ("box", "--box-bin"),
        SandboxKind::DockerSandboxes => ("sbx", "--sbx-bin"),
    }
}

/// The file the tool's flag names: the stand-in's own folder when a turn runs
/// one, else the canary in the lookup's folder.
fn tool_file(home: &Path, lookup: &Path, command: &str, stand_in: bool) -> PathBuf {
    if stand_in {
        home.join("stand-in").join(command)
    } else {
        lookup.join(command)
    }
}

fn a_folder() -> TempDir {
    TempDir::new().unwrap_or_else(|e| panic!("no temporary folder: {e}"))
}

/// The plugin manager: Claude Code's embedded manifest beside `manifest`, its
/// finder reading `bin` only, which holds the `claude` stand-in.
async fn manager(
    store: &Store,
    bus: &EventBus,
    bin: PathBuf,
    manifest: &str,
    adapters: &SandboxAdapters,
) -> PluginManager {
    // Without the embedded Strands Box and Docker Sandboxes: the test's own
    // manifest is the one loaded and listed, never dropped as a second
    // listing of an id.
    let mut plugins: Vec<LoadedPlugin> = embedded_plugins()
        .into_iter()
        .filter(|p| {
            ![STRANDS_BOX_PLUGIN_ID, DOCKER_SANDBOXES_PLUGIN_ID].contains(&p.manifest.id().as_ref())
        })
        .collect();
    plugins.push(LoadedPlugin {
        manifest: Manifest::parse(manifest)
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

impl Sx {
    /// `Sx::with(harness, SxSetup::default()).await`.
    async fn new(harness: Arc<dyn Harness>) -> Sx {
        Sx::with(harness, SxSetup::default()).await
    }

    async fn with(harness: Arc<dyn Harness>, setup: SxSetup) -> Sx {
        let (tmp, tools) = (a_folder(), a_folder());
        let store = Store::open_in_memory()
            .await
            .unwrap_or_else(|e| panic!("no store: {e}"));
        let paths = Paths {
            home: tmp.path().join("home"),
        };
        paths
            .ensure_dirs()
            .unwrap_or_else(|e| panic!("no home: {e}"));
        // The only program this computer has: a `claude` that says its version.
        let bin = tmp.path().join("bin");
        std::fs::create_dir_all(&bin).unwrap_or_else(|e| panic!("no program folder: {e}"));
        if setup.claude {
            smithagents_test_support::shell_script(
                &bin.join("claude"),
                "echo '2.1.332 (Claude Code)'",
            );
        }
        // The tool: a canary in the lookup's folder, never run since the
        // adapter answers; and, when a turn spawns the tool, the stand-in in a
        // folder of its own that only the tool's flag names, so a lookup that
        // runs the tool unnoticed trips the canary.
        canary(tools.path(), tool_names(setup.kind).0);
        if let Some(body) = &setup.tool {
            let own = tmp.path().join("stand-in");
            std::fs::create_dir_all(&own).unwrap_or_else(|e| panic!("no stand-in folder: {e}"));
            smithagents_test_support::shell_script(&own.join(tool_names(setup.kind).0), body);
        }
        let shared = Shared {
            tmp: Arc::new(tmp),
            tools: Arc::new(tools),
            store,
            paths,
            repos: None,
        };
        Sx::build(harness, setup, shared).await
    }

    /// A fresh `AgentService` (its own manager, sandbox service and program
    /// service, built from `setup`) over this `Sx`'s store, repositories and
    /// folders: "the tool removed" is `reopen(SxSetup { adapter: false, .. })`.
    async fn reopen(&self, setup: SxSetup) -> Sx {
        let shared = Shared {
            tmp: Arc::clone(&self._tmp),
            tools: Arc::clone(&self.tools),
            store: self.store.clone(),
            paths: self.paths.clone(),
            repos: Some((self.git.clone(), self.plain.clone())),
        };
        Sx::build(Arc::clone(&self.harness), setup, shared).await
    }

    /// Replaces the agent environment's answer (the `AgentService` asks its
    /// `AgentEnvSource` on every call, so the next creation or turn reads it).
    fn set_env(&self, vars: Vec<(String, String)>) {
        *self.env.vars.lock().unwrap_or_else(PoisonError::into_inner) = vars;
    }

    async fn build(harness: Arc<dyn Harness>, setup: SxSetup, shared: Shared) -> Sx {
        let Shared {
            tmp,
            tools,
            store,
            paths,
            repos: known,
        } = shared;
        let (bus, tasks) = (EventBus::new(256), TaskScope::new());
        let bin = tmp.path().join("bin");
        let (command, flag_name) = tool_names(setup.kind);
        let tool = tool_file(tmp.path(), tools.path(), command, setup.tool.is_some());
        let fake = Arc::new(FakeSandbox::new());
        fake.wrapping(setup.wraps.clone());
        let adapters = if setup.adapter {
            SandboxAdapters::default().with(setup.kind, fake.clone())
        } else {
            SandboxAdapters::default()
        };
        let plugins = manager(&store, &bus, bin, &setup.manifest, &adapters).await;
        let flag = CommandOverride {
            flag: flag_name.to_owned(),
            to: OverrideTo::Path(tool),
        };
        let sandboxes = SandboxService::new(
            SandboxConfig {
                adapters,
                dirs: vec![tools.path().to_path_buf()],
                flags: BTreeMap::from([(setup.kind, flag)]),
                guarded: true,
                machine: Machine::read("linux", "x86_64", None, Some(UBUNTU_24_04), true),
                home: Some("/path/to/home".into()),
            },
            plugins.clone(),
            store.clone(),
        );
        let mut programs = ProgramService::new(plugins.clone()).with_sandboxes(sandboxes);
        if setup.holds {
            programs = programs
                .with_holds(store.clone(), Arc::new(SystemClock))
                .await
                .unwrap_or_else(|e| panic!("the program holds did not load: {e}"));
        }
        let harness: Arc<dyn Harness> = if setup.real_harness {
            Arc::new(Programs::new(programs.clone(), tasks.clone()))
        } else {
            harness
        };
        let env = Arc::new(SxEnv {
            vars: Mutex::new(setup.env),
            noted: Mutex::new(0),
        });
        let repo_coord = RepoCoordinator::new(store.clone(), paths.clone());
        let svc = AgentService::new(AgentServiceConfig {
            store: store.clone(),
            bus: bus.clone(),
            deltas: DeltaHub::new(),
            harness: harness.clone(),
            paths: paths.clone(),
            quiet_after: Duration::from_secs(3600),
            tasks: tasks.clone(),
            repo_coord: repo_coord.clone(),
            limits: None,
            programs: Some(programs.clone()),
            agent_env: Some(env.clone()),
        });
        let intents = IntentService::new(IntentServiceConfig {
            store: store.clone(),
            bus: bus.clone(),
            harness: harness.clone(),
            agents: svc.clone(),
            paths: paths.clone(),
            kicker: None,
            tasks: tasks.clone(),
        });
        let (git, plain) = match known {
            Some(repos) => repos,
            None => repos(&tmp, &svc).await,
        };
        Sx {
            _tmp: tmp,
            tools,
            store,
            paths,
            bus,
            harness,
            env,
            plugins,
            programs,
            svc,
            intents,
            tasks,
            repo_coord,
            fake,
            kind: setup.kind,
            git,
            plain,
        }
    }

    /// Stores `kind` as the default sandbox, Strands Box with `policy`.
    async fn default_sandbox(&self, kind: Option<SandboxKind>, policy: BoxPolicy) {
        let defaults = AgentDefaults {
            isolation: IsolationSettings {
                sandbox: SandboxSettings {
                    default: kind,
                    strands_box: BoxSettings {
                        policy,
                        ..BoxSettings::default()
                    },
                    ..SandboxSettings::default()
                },
                ..IsolationSettings::default()
            },
            ..AgentDefaults::default()
        };
        self.save(&defaults).await;
    }

    async fn save(&self, defaults: &AgentDefaults) {
        self.store
            .set_setting("agent_defaults", defaults)
            .await
            .unwrap_or_else(|e| panic!("could not save the defaults: {e}"));
    }

    /// An agent of the git repository, the sandbox `asked` (`None`: the default).
    async fn make(&self, asked: Option<SandboxChoice>) -> Result<Agent, ServiceError> {
        self.svc
            .create_agent_with_sandbox(self.git.id, None, None, None, asked)
            .await
    }

    /// The hold on `program`, as the program service shows it.
    async fn hold_of(&self, program: AgentProgram) -> Option<ProgramHold> {
        self.programs
            .status()
            .await
            .programs
            .into_iter()
            .find(|status| status.program == program)
            .unwrap_or_else(|| panic!("the status lists {program:?}"))
            .hold
    }

    /// A turn of `agent` whose tool file is not there.
    fn request_with_gone_tool(&self, agent: &Agent) -> TurnRequest {
        let sandbox = agent
            .sandbox
            .unwrap_or_else(|| panic!("the agent has no sandbox"));
        let routes = RouteTable {
            sign_in: vec!["ANTHROPIC_API_KEY".to_owned()],
            ..RouteTable::default()
        };
        let env = AgentEnv::new(vec![("ANTHROPIC_API_KEY".to_owned(), Secret::new(API_KEY))]);
        let run = SandboxRun {
            agent: SandboxedAgent {
                id: agent.id,
                kind: sandbox.provider,
                sandbox,
                isolation: agent.isolation,
                program: agent.program,
                folder: agent.worktree_path.clone(),
                repository: self.git.path.clone(),
                branch: agent.branch.clone(),
                tool: self.tools.path().join("gone"),
                fixed_env: Vec::new(),
                made_with: None,
            },
            adapter: self.fake.clone(),
            routes,
            env: env.clone(),
            run_id: std::sync::OnceLock::new(),
        };
        TurnRequest {
            program: agent.program,
            prompt: "hello there".into(),
            cwd: agent.worktree_path.clone(),
            resume_session_id: None,
            model: None,
            effort: None,
            system_prompt_append: None,
            env,
            place: TurnPlace::Sandboxed(Arc::new(run)),
            mode: smithagents_core::agent::TurnMode::Agent,
        }
    }

    /// Whether the canary ran: no test ends with it written.
    fn assert_the_tool_never_ran(&self) {
        assert!(
            !self.tools.path().join("ran").exists(),
            "a sandbox tool ran"
        );
    }

    /// The sandbox service the programs hold.
    fn sandboxes(&self) -> &SandboxService {
        self.programs
            .sandboxes()
            .unwrap_or_else(|| panic!("no sandbox service"))
    }

    /// The names of what the test adapter was asked, in order.
    fn asked(&self) -> Vec<&'static str> {
        self.fake.calls().iter().map(word_of).collect()
    }

    /// What the repository's worktrees folder holds, and the branches git lists.
    fn left_of(&self, repo: &Repo) -> (Vec<String>, Vec<String>) {
        let folder = self.paths.repo_worktrees_dir(repo);
        let held = std::fs::read_dir(folder)
            .map(|entries| {
                entries
                    .filter_map(|entry| entry.ok())
                    .map(|entry| entry.file_name().to_string_lossy().into_owned())
                    .collect()
            })
            .unwrap_or_default();
        let out = Command::new("git")
            .args(["branch", "--format=%(refname:short)"])
            .current_dir(&repo.path)
            .output()
            .unwrap_or_else(|e| panic!("could not list the branches: {e}"));
        let branches = String::from_utf8_lossy(&out.stdout)
            .lines()
            .map(str::to_owned)
            .collect();
        (held, branches)
    }

    /// A `Complete` or `Queued` intent of the git repository.
    async fn intent(&self, state: IntentState) -> Intent {
        let content = Content {
            title: "Title".into(),
            kind: IntentKind::Task,
            current_behavior: "It is slow today".into(),
            questions: vec![],
            preconditions: vec![],
            criteria: vec![Item {
                id: ItemId::new(),
                text: "It is fast".into(),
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
            repo_id: self.git.id,
            slug: "faster".into(),
            state,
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
            queued_at: (state == IntentState::Queued).then_some(now),
            sent_at: None,
            resolved_at: None,
            last_start_error: None,
            base_branch: None,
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
}

/// The git repository (its origin an https address) and a plain folder, both
/// in the test's folder and registered.
async fn repos(tmp: &TempDir, svc: &AgentService) -> (Repo, Repo) {
    let dir = tmp.path().join("alpha");
    common::init_repo(&dir);
    common::git(&dir, &["remote", "add", "origin", REMOTE_URL]);
    let git = svc
        .add_repo(&dir, AddSourceControl::Git)
        .await
        .unwrap_or_else(|e| panic!("could not add the repository: {e}"));
    let folder = tmp.path().join("notes");
    std::fs::create_dir_all(&folder).unwrap_or_else(|e| panic!("no plain folder: {e}"));
    let plain = svc
        .add_repo(&folder, AddSourceControl::None)
        .await
        .unwrap_or_else(|e| panic!("could not add the folder: {e}"));
    (git, plain)
}

fn word_of(call: &FakeCall) -> &'static str {
    match call {
        FakeCall::Check => "check",
        FakeCall::Prepare(_) => "prepare",
        FakeCall::BeforeTurn(_) => "before_turn",
        FakeCall::TurnCommand { .. } => "turn_command",
        FakeCall::AfterTurn { .. } => "after_turn",
        FakeCall::CleanAgain { .. } => "clean_again",
        FakeCall::Remove { .. } => "remove",
        FakeCall::Sweep { .. } => "sweep",
        FakeCall::Undelivered(_) => "undelivered",
    }
}

/// A yield, then a short thread sleep: lets other tasks run without moving
/// tokio's clock when it is paused.
async fn let_others_run() {
    tokio::task::yield_now().await;
    std::thread::sleep(Duration::from_millis(20));
}

/// Enough passes for a store call or two of another task to finish.
async fn let_others_run_many() {
    for _ in 0..25 {
        let_others_run().await;
    }
}

fn a_harness() -> Arc<FakeHarness> {
    Arc::new(FakeHarness::scripted(vec![]))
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

#[tokio::test]
async fn a_strands_box_agent_is_checked_prepared_and_kept_with_its_sandbox() {
    let sx = Sx::new(a_harness()).await;
    sx.default_sandbox(Some(SandboxKind::StrandsBox), BoxPolicy::Locked)
        .await;
    let want = AgentSandbox {
        provider: SandboxKind::StrandsBox,
        policy: Some(BoxPolicy::Locked),
    };

    let agent = sx
        .make(None)
        .await
        .unwrap_or_else(|e| panic!("the agent was refused: {e}"));
    assert_eq!(agent.sandbox, Some(want));
    assert_eq!(agent.isolation, Isolation::Worktree);
    assert_eq!(
        sx.fake.calls(),
        [FakeCall::Check, FakeCall::Prepare(agent.id)]
    );
    let kept = sx.store.get_agent(agent.id).await;
    assert_eq!(kept.ok().flatten().map(|a| a.sandbox), Some(Some(want)));
    let asked = sx.fake.prepared();
    let prepared = asked
        .last()
        .unwrap_or_else(|| panic!("prepare was not asked"));
    assert_eq!(prepared.id, agent.id);
    assert_eq!(prepared.kind, SandboxKind::StrandsBox);
    assert_eq!(prepared.sandbox, want);
    assert_eq!(prepared.isolation, Isolation::Worktree);
    assert_eq!(prepared.program, AgentProgram::ClaudeCode);
    assert_eq!(prepared.folder, agent.worktree_path);
    assert_eq!(prepared.repository, sx.git.path);
    assert_eq!(prepared.branch, agent.branch);
    assert_eq!(prepared.tool, sx.tools.path().join("box"));
    assert_eq!(
        prepared.fixed_env,
        [
            ("BOX_TELEMETRY".to_owned(), "0".to_owned()),
            ("DO_NOT_TRACK".to_owned(), "1".to_owned())
        ]
    );

    // A plain folder: the agent works in it, and `prepare` is given it.
    let folder = sx
        .svc
        .create_agent_with_sandbox(sx.plain.id, None, None, None, None)
        .await
        .unwrap_or_else(|e| panic!("the folder agent was refused: {e}"));
    assert_eq!(folder.isolation, Isolation::Folder);
    assert_eq!(folder.sandbox, Some(want));
    let asked = sx.fake.prepared();
    let prepared = asked
        .last()
        .unwrap_or_else(|| panic!("prepare was not asked"));
    assert_eq!(prepared.id, folder.id);
    assert_eq!(prepared.isolation, Isolation::Folder);
    assert_eq!(prepared.folder, sx.plain.path);
    assert_eq!(prepared.branch, None);
    sx.assert_the_tool_never_ran();
}

/// The Strands Box manifest, for a provider of Docker Sandboxes: its own id,
/// label, command and adapter word.
fn docker_sandboxes_manifest() -> String {
    STRANDS_BOX_MANIFEST
        .replace("strands-box", "docker-sandboxes")
        .replace("Strands Box", "Docker Sandboxes")
        .replace("\"box\"", "\"sbx\"")
        .replace("strands_box", "docker_sandboxes")
}

#[tokio::test]
async fn a_manager_built_with_the_in_place_manifest_lists_it_and_not_the_embedded_one() {
    // The embedded Docker Sandboxes works in the tool's own copy; the test's
    // manifest says `in_place`, and is the one the manager answers with.
    let setup = SxSetup {
        manifest: docker_sandboxes_manifest(),
        kind: SandboxKind::DockerSandboxes,
        ..SxSetup::default()
    };
    let sx = Sx::with(a_harness(), setup).await;
    let providers = sx.plugins.isolation_providers();
    let docker: Vec<_> = providers
        .iter()
        .filter(|p| p.kind == SandboxKind::DockerSandboxes)
        .collect();
    assert_eq!(docker.len(), 1, "{providers:?}");
    assert_eq!(docker[0].worktree_work, Some(WorktreeWork::InPlace));
}

#[tokio::test]
async fn a_docker_sandboxes_agent_has_no_policy_where_a_strands_box_one_has_its_own() {
    let setup = SxSetup {
        manifest: docker_sandboxes_manifest(),
        kind: SandboxKind::DockerSandboxes,
        ..SxSetup::default()
    };
    let sx = Sx::with(a_harness(), setup).await;
    // Strands Box's stored policy is not the agent's: Docker Sandboxes has none.
    sx.default_sandbox(Some(SandboxKind::DockerSandboxes), BoxPolicy::Locked)
        .await;
    let want = AgentSandbox {
        provider: SandboxKind::DockerSandboxes,
        policy: None,
    };

    let agent = sx
        .make(None)
        .await
        .unwrap_or_else(|e| panic!("the agent was refused: {e}"));
    assert_eq!(agent.sandbox, Some(want));
    let kept = sx.store.get_agent(agent.id).await;
    assert_eq!(kept.ok().flatten().map(|a| a.sandbox), Some(Some(want)));
    assert_eq!(
        sx.fake.calls(),
        [FakeCall::Check, FakeCall::Prepare(agent.id)]
    );
    sx.assert_the_tool_never_ran();
}

/// A stand-in tool whose turn prints a program's init and result lines and
/// exits 0 (what `fake-claude` prints for a turn that works).
const PRINTS_A_RESULT: &str = r#"printf '%s\n' '{"type":"system","subtype":"init","session_id":"s1"}'
printf '%s\n' '{"type":"result","subtype":"success","is_error":false,"session_id":"s1","result":"done"}'"#;

impl Sx {
    /// A Docker Sandboxes fixture whose computer has no `claude`, over the
    /// daemon's own harness.
    async fn docker_without_claude() -> Sx {
        Sx::without_claude(SandboxKind::DockerSandboxes, DOCKER_SANDBOXES_MANIFEST).await
    }

    /// The same for Strands Box, which runs this computer's `claude`.
    async fn strands_without_claude() -> Sx {
        Sx::without_claude(SandboxKind::StrandsBox, STRANDS_BOX_MANIFEST).await
    }

    async fn without_claude(kind: SandboxKind, manifest: &str) -> Sx {
        let setup = SxSetup {
            kind,
            manifest: manifest.to_owned(),
            real_harness: true,
            tool: Some(PRINTS_A_RESULT.to_owned()),
            claude: false,
            ..SxSetup::default()
        };
        Sx::with(a_harness(), setup).await
    }

    /// A folder agent of the plain folder, in this fixture's tool.
    async fn create_folder_agent(&self) -> Result<Agent, ServiceError> {
        let choice = match self.kind {
            SandboxKind::StrandsBox => SandboxChoice::StrandsBox,
            SandboxKind::DockerSandboxes => SandboxChoice::DockerSandboxes,
        };
        self.svc
            .create_agent_with_sandbox(self.plain.id, None, None, None, Some(choice))
            .await
    }

    /// A Docker Sandboxes fixture: the test adapter stands in for `sbx` over
    /// a repository with source control and a plain folder.
    async fn docker() -> Sx {
        let setup = SxSetup {
            manifest: DOCKER_SANDBOXES_MANIFEST.to_owned(),
            kind: SandboxKind::DockerSandboxes,
            ..SxSetup::default()
        };
        Sx::with(a_harness(), setup).await
    }

    /// A worktree agent of the repository with source control, in Docker
    /// Sandboxes.
    async fn create_worktree_agent(&self) -> Result<Agent, ServiceError> {
        self.svc
            .create_agent_with_sandbox(
                self.git.id,
                None,
                None,
                Some(Isolation::Worktree),
                Some(SandboxChoice::DockerSandboxes),
            )
            .await
    }

    /// The same, on the branch `branch`.
    async fn create_worktree_agent_on(&self, branch: &str) -> Result<Agent, ServiceError> {
        let opts = CreateAgentOptions {
            branch: Some(branch.to_owned()),
            sandbox: Some(SandboxKind::DockerSandboxes),
            ..CreateAgentOptions::default()
        };
        self.svc.create_agent_with(self.git.id, opts).await
    }

    /// Runs the real git in the repository with a scratch home and no system
    /// file, so no helper of this computer's can be asked, and gives what it
    /// printed.
    fn git(&self, args: &[&str]) -> String {
        let home = self._tmp.path().join("scratch-home");
        std::fs::create_dir_all(&home).unwrap_or_else(|e| panic!("no scratch home: {e}"));
        let out = Command::new("git")
            .args(args)
            .current_dir(&self.git.path)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("HOME", &home)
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

    /// Sends `text` to `agent`: it returns once the message is placed, and
    /// does not wait for the turn (`until_idle` does).
    async fn send(&self, agent: AgentId, text: &str) -> Result<(), ServiceError> {
        self.svc
            .send_message(agent, text.to_owned())
            .await
            .map(drop)
    }

    /// Waits until `agent`'s turn has ended, and gives the state it ended in.
    async fn until_idle(&self, agent: AgentId) -> AgentState {
        let ended = async {
            loop {
                match self.store.get_agent(agent).await {
                    Ok(Some(row)) if matches!(row.state, AgentState::Done | AgentState::Dead) => {
                        return row.state;
                    }
                    Ok(_) => {}
                    Err(e) => panic!("could not read the agent: {e}"),
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        };
        tokio::time::timeout(WAIT, ended)
            .await
            .unwrap_or_else(|_| panic!("the turn did not end"))
    }
}

#[tokio::test]
async fn a_stand_in_tool_never_sits_in_the_folder_the_lookup_reads() {
    let sx = Sx::docker_without_claude().await;
    let found = std::fs::read_to_string(sx.tools.path().join("sbx"))
        .unwrap_or_else(|e| panic!("the lookup's folder holds no sbx: {e}"));
    assert!(
        found.contains("/ran"),
        "the lookup's folder holds a stand-in, not a canary: {found}"
    );
    assert!(!found.contains("result"), "{found}");
    // The turn still runs the stand-in, from its own folder.
    let agent = sx
        .create_folder_agent()
        .await
        .unwrap_or_else(|e| panic!("not made: {e}"));
    sx.send(agent.id, "hello")
        .await
        .unwrap_or_else(|e| panic!("a turn was not placed: {e}"));
    assert_eq!(sx.until_idle(agent.id).await, AgentState::Done);
    sx.assert_the_tool_never_ran();
}

#[tokio::test]
async fn a_sandbox_that_brings_its_program_needs_none_on_this_computer() {
    let sx = Sx::docker_without_claude().await;
    let agent = sx
        .create_folder_agent()
        .await
        .unwrap_or_else(|e| panic!("not made with no claude on this computer: {e}"));
    sx.send(agent.id, "hello")
        .await
        .unwrap_or_else(|e| panic!("a turn was not placed: {e}"));
    assert_eq!(sx.until_idle(agent.id).await, AgentState::Done);
    assert!(sx
        .fake
        .calls()
        .iter()
        .any(|c| matches!(c, FakeCall::TurnCommand { .. })));
    // No host claude was looked up: the making was given none.
    let made = sx
        .fake
        .prepared()
        .pop()
        .and_then(|a| a.made_with)
        .unwrap_or_else(|| panic!("prepare had no made_with"));
    assert!(made.program_file.is_none());
    // The control: Strands Box runs this computer's claude, so it is refused.
    let boxed = Sx::strands_without_claude().await;
    let refused = boxed
        .create_folder_agent()
        .await
        .err()
        .unwrap_or_else(|| panic!("Strands Box made an agent with no claude on this computer"));
    assert!(
        matches!(refused, ServiceError::ProgramUnavailable(_)),
        "{refused:?}"
    );
}

/// What a refused creation answers, and that nothing is left of it.
struct Refused {
    status: u16,
    code: &'static str,
    sentence: String,
    /// What the test adapter was asked, by name.
    asked: &'static [&'static str],
}

/// `result` is the refusal `want` says, and the git repository holds no agent,
/// no worktree and no agent branch.
fn assert_refused_and_nothing_made(sx: &Sx, result: Result<Agent, ServiceError>, want: &Refused) {
    assert_eq!(
        refusal_of(result),
        (want.status, want.code.to_owned(), want.sentence.clone())
    );
    assert_eq!(sx.asked(), want.asked);
    let (worktrees, branches) = sx.left_of(&sx.git);
    assert!(worktrees.is_empty(), "worktrees were left: {worktrees:?}");
    assert_eq!(branches, ["main"], "a branch was left");
    sx.assert_the_tool_never_ran();
}

async fn no_agent_row(sx: &Sx) {
    match sx.store.list_agents(true).await {
        Ok(rows) => assert!(rows.is_empty(), "an agent was kept"),
        Err(e) => panic!("could not list the agents: {e}"),
    }
}

/// A case on a fresh fixture of `setup`: asking for `asked` is refused as
/// `want` says and leaves nothing.
async fn refused_case(setup: SxSetup, asked: Option<SandboxChoice>, want: Refused) {
    let sx = Sx::with(a_harness(), setup).await;
    refused_on(&sx, asked, &want).await;
}

async fn refused_on(sx: &Sx, asked: Option<SandboxChoice>, want: &Refused) {
    let result = sx.make(asked).await;
    assert_refused_and_nothing_made(sx, result, want);
    no_agent_row(sx).await;
}

fn unavailable(sentence: String, asked: &'static [&'static str]) -> Refused {
    Refused {
        status: 409,
        code: "sandbox_unavailable",
        sentence,
        asked,
    }
}

fn with_manifest(manifest: String, wraps: Vec<AgentProgram>) -> SxSetup {
    SxSetup {
        manifest,
        wraps,
        ..SxSetup::default()
    }
}

#[tokio::test]
async fn the_creation_refusals_in_their_order_make_nothing() {
    use SandboxChoice::{DockerSandboxes, StrandsBox};
    let sx_box = Some(StrandsBox);
    // 1. A container agent takes no sandbox: refused before anything is asked.
    let sx = Sx::new(a_harness()).await;
    let result = sx
        .svc
        .create_agent_with_sandbox(sx.git.id, None, None, Some(Isolation::Container), sx_box)
        .await;
    let want = Refused {
        status: 400,
        code: "sandbox_not_for_container",
        sentence: NOT_FOR_CONTAINER.to_owned(),
        asked: &[],
    };
    assert_refused_and_nothing_made(&sx, result, &want);
    // 2. A tool this runtime does not provide.
    let not_docker = unavailable(not_provided(SandboxKind::DockerSandboxes), &[]);
    refused_case(SxSetup::default(), Some(DockerSandboxes), not_docker).await;
    // 3. The plugin is turned off: its tool is never asked.
    let sx = Sx::new(a_harness()).await;
    let turned = sx.plugins.set_enabled("strands-box", false).await;
    assert!(turned.is_ok(), "the plugin was not turned off");
    let off = unavailable(turned_off(SandboxKind::StrandsBox), &[]);
    refused_on(&sx, sx_box, &off).await;
    // 4. The tool is not ready: its state's sentence, after one check.
    let sx = Sx::new(a_harness()).await;
    sx.fake.answering(ToolAnswer {
        state: SandboxState::TooOld,
        version: Some("0.3.1".to_owned()),
        warnings: Vec::new(),
    });
    let old = sandbox::too_old(SandboxKind::StrandsBox, Some("0.3.1"), Some("0.3.3"));
    refused_on(&sx, sx_box, &unavailable(old, &["check"])).await;
    more_refusals().await;
}

/// The refusals after the tool's check: what it guards, what it wraps, the
/// sign-in, and `prepare`.
async fn more_refusals() {
    let sx_box = Some(SandboxChoice::StrandsBox);
    // 5. The provider does not guard a worktree.
    let folders_only = STRANDS_BOX_MANIFEST
        .replace(
            "guards = [\"folder\", \"worktree\"]",
            "guards = [\"folder\"]",
        )
        .replace("worktree_work = \"in_place\"\n", "");
    let setup = with_manifest(folders_only, vec![AgentProgram::ClaudeCode]);
    let guards = unavailable(
        does_not_guard(SandboxKind::StrandsBox, Isolation::Worktree),
        &["check"],
    );
    refused_case(setup, sx_box, guards).await;
    // 6. An adapter that wraps no program leaves the provider unhonoured; one
    // whose provider wraps Codex only does not run Claude Code.
    let setup = with_manifest(STRANDS_BOX_MANIFEST.to_owned(), vec![]);
    let gone = unavailable(not_provided(SandboxKind::StrandsBox), &[]);
    refused_case(setup, sx_box, gone).await;
    let codex_only =
        STRANDS_BOX_MANIFEST.replace("wraps = [\"claude_code\"]", "wraps = [\"codex\"]");
    let setup = with_manifest(
        codex_only,
        vec![AgentProgram::ClaudeCode, AgentProgram::Codex],
    );
    let unsupported = Refused {
        status: 409,
        code: "sandbox_program_unsupported",
        sentence: sandbox_program_unsupported(SandboxKind::StrandsBox, AgentProgram::ClaudeCode),
        asked: &["check"],
    };
    refused_case(setup, sx_box, unsupported).await;
    // 7. The program's sign-in is a folder, not a variable.
    let setup = SxSetup {
        env: vec![("CLAUDE_CONFIG_DIR".to_owned(), "/path/to/config".to_owned())],
        ..SxSetup::default()
    };
    let signed = Refused {
        status: 409,
        code: "sandbox_sign_in_needs_variable",
        sentence: SIGN_IN_NEEDS_VARIABLE.to_owned(),
        asked: &["check"],
    };
    refused_case(setup, sx_box, signed).await;
    prepare_refusals().await;
}

/// 8 and 9. The adapter refuses in `prepare`: what was made for the agent is
/// taken back.
async fn prepare_refusals() {
    for (code, status, kind) in [
        ("sandbox_folder_refused", 409, SandboxCode::FolderRefused),
        ("sandbox_setup_failed", 502, SandboxCode::SetupFailed),
    ] {
        let sx = Sx::new(a_harness()).await;
        sx.fake.refusing_prepare(SandboxRefusal {
            code: kind,
            sentence: "refused here".to_owned(),
        });
        let want = Refused {
            status,
            code,
            sentence: "refused here".to_owned(),
            asked: &["check", "prepare"],
        };
        refused_on(&sx, Some(SandboxChoice::StrandsBox), &want).await;
    }
}

#[tokio::test]
async fn a_sandbox_with_no_adapter_is_refused_before_anything_is_made() {
    let setup = SxSetup {
        adapter: false,
        ..SxSetup::default()
    };
    let want = unavailable(not_provided(SandboxKind::StrandsBox), &[]);
    refused_case(setup, Some(SandboxChoice::StrandsBox), want).await;
    // The default sandbox is refused the same way.
    let setup = SxSetup {
        adapter: false,
        ..SxSetup::default()
    };
    let sx = Sx::with(a_harness(), setup).await;
    sx.default_sandbox(Some(SandboxKind::StrandsBox), BoxPolicy::Scoped)
        .await;
    let want = unavailable(not_provided(SandboxKind::StrandsBox), &[]);
    refused_on(&sx, None, &want).await;
}

#[tokio::test]
async fn a_container_default_and_a_sandbox_default_make_a_container_agent_without_one() {
    let sx = Sx::new(a_harness()).await;
    let defaults = AgentDefaults {
        isolation: IsolationSettings {
            default: Isolation::Container,
            sandbox: SandboxSettings {
                default: Some(SandboxKind::StrandsBox),
                ..SandboxSettings::default()
            },
            ..IsolationSettings::default()
        },
        ..AgentDefaults::default()
    };
    sx.save(&defaults).await;
    // No engine is connected: the container's own refusal, not a sandbox's.
    let (status, code, sentence) = refusal_of(sx.make(None).await);
    assert_eq!(
        (status, code.as_str(), sentence.as_str()),
        (409, "container_unavailable", NOT_INSTALLED)
    );
    assert!(sx.fake.calls().is_empty(), "the sandbox was asked");
    no_agent_row(&sx).await;
    sx.assert_the_tool_never_ran();
}

#[tokio::test]
async fn an_intent_s_agent_takes_the_default_sandbox() {
    let sx = Sx::new(a_harness()).await;
    sx.default_sandbox(Some(SandboxKind::StrandsBox), BoxPolicy::Open)
        .await;
    let queued = sx.intent(IntentState::Queued).await;
    let started = tokio::time::timeout(WAIT, sx.intents.start(queued.id))
        .await
        .unwrap_or_else(|_| panic!("the start did not end"))
        .unwrap_or_else(|e| panic!("the start was refused: {e}"));
    assert_eq!(started.state, IntentState::Sent);
    let agent = started
        .agent_id
        .unwrap_or_else(|| panic!("the intent has no agent"));
    let agent = sx.store.get_agent(agent).await.ok().flatten();
    let agent = agent.unwrap_or_else(|| panic!("the agent is gone"));
    assert_eq!(
        agent.sandbox,
        Some(AgentSandbox {
            provider: SandboxKind::StrandsBox,
            policy: Some(BoxPolicy::Open)
        })
    );
    let calls = sx.fake.calls();
    assert_eq!(
        calls.get(..2),
        Some(&[FakeCall::Check, FakeCall::Prepare(agent.id)][..])
    );
    sx.assert_the_tool_never_ran();
}

#[tokio::test]
async fn an_intent_s_sandboxed_agent_gets_the_sandbox_s_brief() {
    let sx = Sx::new(a_harness()).await;
    sx.default_sandbox(Some(SandboxKind::StrandsBox), BoxPolicy::Open)
        .await;
    let queued = sx.intent(IntentState::Queued).await;
    let started = tokio::time::timeout(WAIT, sx.intents.start(queued.id))
        .await
        .unwrap_or_else(|_| panic!("the start did not end"))
        .unwrap_or_else(|e| panic!("the start was refused: {e}"));
    let agent = started
        .agent_id
        .unwrap_or_else(|| panic!("the intent has no agent"));

    let append = sx
        .store
        .agent_system_prompt_append(agent)
        .await
        .unwrap_or_else(|e| panic!("the append could not be read: {e}"))
        .unwrap_or_else(|| panic!("the agent has no append"));

    assert!(append.ends_with(SANDBOX_SENTENCE), "{append}");
    assert!(!append.contains("open the pull request when"), "{append}");
    sx.assert_the_tool_never_ran();
}

#[tokio::test]
async fn an_intent_under_an_unprovided_default_gets_a_start_error_and_no_agent() {
    let sx = Sx::new(a_harness()).await;
    sx.default_sandbox(Some(SandboxKind::DockerSandboxes), BoxPolicy::Scoped)
        .await;
    // The program is probing: a start takes its claim, which a refusal after
    // the environment resolved must give back.
    let program = AgentProgram::ClaudeCode;
    let held = sx
        .programs
        .set_hold(
            program,
            HoldReason::AccountOnHold,
            None,
            Some("check:abc".into()),
        )
        .await;
    assert!(held.is_ok(), "the hold was not set");
    assert!(sx.programs.try_again(program).await.is_ok());
    assert_eq!(sx.programs.held_programs().probing, [program].into());

    let queued = sx.intent(IntentState::Queued).await;
    let refused = tokio::time::timeout(WAIT, sx.intents.start(queued.id))
        .await
        .unwrap_or_else(|_| panic!("the start did not end"));
    assert!(refused.is_err(), "the start was accepted");
    let after = sx
        .intents
        .get(queued.id)
        .await
        .unwrap_or_else(|e| panic!("could not read the intent: {e}"));
    assert_eq!(after.state, IntentState::Queued);
    assert_eq!(
        after.last_start_error.as_deref(),
        Some("could not start the agent: Docker Sandboxes is not available on this runtime.")
    );
    assert_eq!(after.agent_id, None);
    no_agent_row(&sx).await;
    // The claim was given back: the program is probing and free, not blocked.
    let held = sx.programs.held_programs();
    assert_eq!(held.probing, [program].into());
    assert!(held.blocked.is_empty(), "the probe's claim was kept");
    assert!(sx.fake.calls().is_empty(), "the sandbox was asked");
    sx.assert_the_tool_never_ran();
}

/// What an intent's start left as its start error, after the start ended.
async fn start_error_of_a_start(sx: &Sx) -> Option<String> {
    let queued = sx.intent(IntentState::Queued).await;
    let _ = tokio::time::timeout(WAIT, sx.intents.start(queued.id))
        .await
        .unwrap_or_else(|_| panic!("the start did not end"));
    sx.intents
        .get(queued.id)
        .await
        .unwrap_or_else(|e| panic!("could not read the intent: {e}"))
        .last_start_error
}

#[tokio::test]
async fn an_intent_s_start_asks_a_sandbox_that_brings_its_program_for_no_claude_here() {
    let docker = Sx::docker_without_claude().await;
    docker
        .default_sandbox(Some(SandboxKind::DockerSandboxes), BoxPolicy::Scoped)
        .await;
    let said = start_error_of_a_start(&docker).await.unwrap_or_default();
    assert!(
        !said.contains("is not installed on this runtime"),
        "the start asked for a claude on this computer: {said}"
    );
    // A positive sign: the start went past its program check and asked the
    // tool whether it could make the agent, which no earlier refusal does.
    assert!(
        docker.fake.calls().contains(&FakeCall::Check),
        "the start never reached the tool: {said}"
    );
    // The control: Strands Box runs this computer's claude, so its start is refused.
    let boxed = Sx::strands_without_claude().await;
    boxed
        .default_sandbox(Some(SandboxKind::StrandsBox), BoxPolicy::Scoped)
        .await;
    let said = start_error_of_a_start(&boxed).await.unwrap_or_default();
    assert!(
        said.contains("is not installed on this runtime"),
        "the control was not refused for its program: {said}"
    );
}

#[tokio::test]
async fn the_polish_pass_is_never_sandboxed() {
    let harness = a_harness();
    let sx = Sx::new(harness.clone()).await;
    sx.default_sandbox(Some(SandboxKind::StrandsBox), BoxPolicy::Scoped)
        .await;
    harness.script_structured(vec![Ok(serde_json::json!({
        "title": "Add a build cache",
        "kind": "enhancement",
        "current_behavior": "Builds take ten minutes.",
        "questions": [{
            "text": "Question 1?",
            "options": [{"label": "Yes"}, {"label": "No"}]
        }],
    }))]);
    let intent = sx
        .intents
        .create(CreateIntentRequest {
            kind: None,
            repo_id: Some(sx.git.id),
            seed: SeedInput::Text("make it faster".into()),
        })
        .await
        .unwrap_or_else(|e| panic!("the intent was not made: {e}"));
    tokio::time::timeout(WAIT, async {
        loop {
            let now = sx.intents.get(intent.id).await;
            if now.is_ok_and(|now| now.phase == Phase::Questions) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("the polish pass did not end"));
    assert_eq!(harness.structured_calls().len(), 1);
    assert!(sx.fake.calls().is_empty(), "the sandbox was asked");
    no_agent_row(&sx).await;
    sx.assert_the_tool_never_ran();
}

// ----------------------------------------------------------- the turns

/// A turn that completes.
fn completes() -> Vec<HarnessEvent> {
    vec![HarnessEvent::TurnCompleted {
        session_id: "s1".to_owned(),
        is_error: false,
        result_text: Some("done".to_owned()),
    }]
}

/// A turn that fails.
fn fails() -> Vec<HarnessEvent> {
    vec![HarnessEvent::Failed {
        message: "the program stopped".to_owned(),
    }]
}

/// A harness whose stream panics, as a bug in the turn's handling would.
struct PanickingHarness;

#[async_trait]
impl Harness for PanickingHarness {
    async fn run_turn(
        &self,
        _req: TurnRequest,
    ) -> Result<BoxStream<'static, HarnessEvent>, HarnessError> {
        Ok(stream::once(async { panic!("harness stream exploded") }).boxed())
    }

    async fn run_structured(
        &self,
        _req: StructuredRequest,
    ) -> Result<StructuredResult, HarnessError> {
        Err(HarnessError::Failed("not used".into()))
    }
}

fn env_of(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
    pairs
        .iter()
        .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
        .collect()
}

fn plain_route(variable: &str) -> SecretRoute {
    SecretRoute {
        variable: variable.to_owned(),
        kind: RouteKind::Plain,
        hosts: vec![],
        header: None,
    }
}

fn entry(denied: bool, resource: &str) -> RecordEntry {
    let mut fields = serde_json::Map::new();
    fields.insert("resource".into(), resource.into());
    RecordEntry { denied, fields }
}

fn read(entries: Vec<RecordEntry>) -> ToolRecord {
    ToolRecord::Read {
        entries,
        counts: BTreeMap::new(),
        totals: None,
        note: None,
    }
}

/// What a sandboxed turn is sent: the place, from the request.
fn sandboxed(request: &TurnRequest) -> &smithagents_server::sandbox::SandboxRun {
    match &request.place {
        TurnPlace::Sandboxed(run) => run,
        other => panic!("the turn was not sandboxed: {other:?}"),
    }
}

/// Events published from now on.
fn live(sx: &Sx) -> broadcast::Receiver<Event> {
    match sx.bus.subscribe(None) {
        Ok(subscription) => subscription.live,
        Err(e) => panic!("no subscription: {e:?}"),
    }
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
    tokio::time::timeout(WAIT, ended)
        .await
        .unwrap_or_else(|_| panic!("the turn did not end"))
}

impl Sx {
    /// A Strands Box agent of the git repository.
    async fn strands_agent(&self) -> Agent {
        self.make(Some(SandboxChoice::StrandsBox))
            .await
            .unwrap_or_else(|e| panic!("the agent was refused: {e}"))
    }

    /// Waits until the test adapter has been asked to prepare `n` agents.
    async fn until_prepared(&self, n: usize) {
        let waited = tokio::time::timeout(WAIT, async {
            while self.fake.prepared().len() < n {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await;
        assert!(
            waited.is_ok(),
            "the tool was not asked to prepare {n} agents"
        );
    }

    /// Waits until the store holds `n` agent rows.
    async fn until_rows(&self, n: usize) {
        let waited = tokio::time::timeout(WAIT, async {
            loop {
                let rows = self.store.list_agents(false).await;
                if rows.is_ok_and(|rows| rows.len() >= n) {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await;
        assert!(waited.is_ok(), "the store never held {n} agents");
    }

    /// Stores `routes` as the defaults' routes.
    async fn save_routes(&self, routes: Vec<SecretRoute>) {
        let defaults = AgentDefaults {
            isolation: IsolationSettings {
                sandbox: SandboxSettings {
                    routes,
                    ..SandboxSettings::default()
                },
                ..IsolationSettings::default()
            },
            ..AgentDefaults::default()
        };
        self.save(&defaults).await;
    }

    async fn records_of(&self, agent: AgentId) -> Vec<smithagents_core::sandbox::SandboxRecordRow> {
        self.store
            .sandbox_records(agent, None, 100)
            .await
            .unwrap_or_else(|e| panic!("the records could not be read: {e}"))
    }

    async fn messages_of(&self, agent: AgentId) -> Vec<(Role, String)> {
        let messages = self.store.list_messages(agent, 0, 1000).await;
        messages
            .unwrap_or_else(|e| panic!("the messages could not be read: {e}"))
            .into_iter()
            .map(|message| (message.role, message.text))
            .collect()
    }

    async fn state_of(&self, agent: AgentId) -> AgentState {
        match self.store.get_agent(agent).await {
            Ok(Some(agent)) => agent.state,
            other => panic!(
                "the agent could not be read: {:?}",
                other.map(|a| a.is_some())
            ),
        }
    }
}

#[tokio::test]
async fn a_sandboxed_turn_runs_in_its_sandbox_and_keeps_a_record() {
    let harness = Arc::new(FakeHarness::scripted(vec![completes()]));
    let setup = SxSetup {
        env: env_of(&[
            ("ANTHROPIC_API_KEY", API_KEY),
            ("NPM_TOKEN", "5ecret-npm-77"),
            ("LOG_LEVEL", "info"),
        ]),
        ..SxSetup::default()
    };
    let sx = Sx::with(harness.clone(), setup).await;
    sx.save_routes(vec![plain_route("LOG_LEVEL")]).await;
    sx.fake.recording(read(vec![
        entry(false, "git status"),
        entry(true, "curl https://blocked.example.com"),
    ]));
    let agent = sx.strands_agent().await;
    let mut rx = live(&sx);

    let message = sx
        .svc
        .send_message(agent.id, "go".into())
        .await
        .unwrap_or_else(|e| panic!("the message was refused: {e}"));
    assert_eq!(turn_end(&mut rx, agent.id).await, AgentState::Done);

    let requests = harness.requests();
    assert_eq!(requests.len(), 1);
    let run = sandboxed(&requests[0]);
    assert_eq!(run.routes.sign_in, ["ANTHROPIC_API_KEY"]);
    assert_eq!(run.routes.plain, ["LOG_LEVEL"]);
    assert_eq!(run.routes.held_back, ["NPM_TOKEN"]);
    let calls = sx.fake.calls();
    assert_eq!(
        calls[calls.len() - 2..],
        [
            FakeCall::BeforeTurn(agent.id),
            FakeCall::AfterTurn {
                agent: agent.id,
                done: true,
                ended_by_itself: true,
                stopping: false
            }
        ]
    );
    let rows = sx.records_of(agent.id).await;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].message_id, message.id);
    assert_eq!(rows[0].provider, SandboxKind::StrandsBox);
    assert_eq!(rows[0].state, RecordState::Read);
    assert_eq!(rows[0].summary.held_back, ["NPM_TOKEN"]);
    let whole = sx.store.sandbox_record(agent.id, rows[0].id).await;
    let entries = whole.ok().flatten().map(|record| record.entries);
    let first = entries
        .as_ref()
        .and_then(|e| e.first())
        .map(|e| e["resource"].clone());
    assert_eq!(
        first,
        Some("curl https://blocked.example.com".into()),
        "denied first"
    );
    sx.assert_the_tool_never_ran();
}

/// One turn of a fresh Strands Box agent in `sx`; `stop`: the daemon is shut
/// down while it runs. Its after-step is slow, so a record written after the
/// end state is published would not be there when it is read.
async fn one_turn(sx: &Sx, stop: bool) -> (AgentId, AgentState, usize) {
    sx.fake.with_after_turn_taking(Duration::from_millis(150));
    let agent = sx.strands_agent().await;
    let mut rx = live(sx);
    let sent = sx.svc.send_message(agent.id, "go".into()).await;
    assert!(sent.is_ok(), "the message was refused");
    if stop {
        assert!(
            sx.svc.shutdown(Duration::from_secs(5)).await,
            "the turn did not wind down"
        );
    }
    let state = turn_end(&mut rx, agent.id).await;
    let rows = sx.records_of(agent.id).await.len();
    (agent.id, state, rows)
}

fn after_turn_of(sx: &Sx, agent: AgentId) -> Vec<bool> {
    sx.fake
        .calls()
        .into_iter()
        .filter_map(|call| match call {
            FakeCall::AfterTurn {
                agent: id, done, ..
            } if id == agent => Some(done),
            _ => None,
        })
        .collect()
}

#[tokio::test]
async fn after_turn_runs_for_every_end_and_the_record_is_written_first() {
    // 1. Completed.
    let sx = Sx::new(Arc::new(FakeHarness::scripted(vec![completes()]))).await;
    let (agent, state, rows) = one_turn(&sx, false).await;
    assert_eq!((state, rows), (AgentState::Done, 1));
    assert_eq!(after_turn_of(&sx, agent), [true]);
    // 2. A `Failed` event.
    let sx = Sx::new(Arc::new(FakeHarness::scripted(vec![fails()]))).await;
    let (agent, state, rows) = one_turn(&sx, false).await;
    assert_eq!((state, rows), (AgentState::Dead, 1));
    assert_eq!(after_turn_of(&sx, agent), [false]);
    // 3. The daemon's shutdown, while the turn is held open.
    let held = FakeHarness::scripted(vec![completes()]).with_delay(Duration::from_secs(30));
    let sx = Sx::new(Arc::new(held)).await;
    let (agent, state, rows) = one_turn(&sx, true).await;
    assert_eq!((state, rows), (AgentState::Dead, 1));
    assert_eq!(after_turn_of(&sx, agent), [false]);
    // 4. A panic in the turn's handling.
    let sx = Sx::new(Arc::new(PanickingHarness)).await;
    let (agent, state, rows) = one_turn(&sx, false).await;
    assert_eq!((state, rows), (AgentState::Dead, 1));
    assert_eq!(after_turn_of(&sx, agent), [false]);
    sx.assert_the_tool_never_ran();
}

/// `send_message` to `agent` through `on` is refused as a sandbox refusal and
/// nothing is started or stored: the harness got no request, the messages are
/// as they were, the agent is in the state it was and free for its next turn.
async fn assert_refused_and_nothing_ran(
    on: &Sx,
    harness: &FakeHarness,
    agent: AgentId,
) -> SandboxRefusal {
    let (messages, state) = (on.messages_of(agent).await, on.state_of(agent).await);
    let refusal = match on.svc.send_message(agent, "go".into()).await {
        Err(ServiceError::Sandbox(refusal)) => refusal,
        Err(other) => panic!("another refusal: {other}"),
        Ok(_) => panic!("the message was accepted"),
    };
    assert!(harness.requests().is_empty(), "something was started");
    assert_eq!(
        on.messages_of(agent).await,
        messages,
        "a message was stored"
    );
    assert_eq!(on.state_of(agent).await, state);
    assert!(!on.svc.turn_in_flight(agent), "the agent was left claimed");
    assert!(on.records_of(agent).await.is_empty());
    refusal
}

#[tokio::test]
async fn a_sandboxed_agent_whose_tool_is_gone_is_refused_and_nothing_runs_on_the_host() {
    let harness = Arc::new(FakeHarness::scripted(vec![completes()]));
    let sx = Sx::new(harness.clone()).await;
    let agent = sx.strands_agent().await;
    let kind = SandboxKind::StrandsBox;
    // (a) The plugin is turned off.
    let turned = sx.plugins.set_enabled("strands-box", false).await;
    assert!(turned.is_ok(), "the plugin was not turned off");
    let refusal = assert_refused_and_nothing_ran(&sx, &harness, agent.id).await;
    assert_eq!(
        (refusal.code, refusal.sentence),
        (SandboxCode::Unavailable, turned_off(kind))
    );
    let turned = sx.plugins.set_enabled("strands-box", true).await;
    assert!(turned.is_ok(), "the plugin was not turned on");
    // (b) The answer held is old, and the tool is now too old.
    sx.fake.answering(ToolAnswer {
        state: SandboxState::TooOld,
        version: Some("0.3.1".to_owned()),
        warnings: Vec::new(),
    });
    tokio::time::pause();
    tokio::time::advance(USABLE_FOR + Duration::from_secs(1)).await;
    tokio::time::resume();
    let refusal = assert_refused_and_nothing_ran(&sx, &harness, agent.id).await;
    let old = sandbox::too_old(kind, Some("0.3.1"), Some("0.3.3"));
    assert_eq!(
        (refusal.code, refusal.sentence),
        (SandboxCode::Unavailable, old)
    );
    // (c) The tool's file is gone while its answer is young: the next turn
    // is refused for the file, not started to fail on the program's account.
    let sx = Sx::new(harness.clone()).await;
    let agent = sx.strands_agent().await;
    let file = sx.tools.path().join("box");
    std::fs::remove_file(&file).unwrap_or_else(|e| panic!("the tool was not removed: {e}"));
    let refusal = assert_refused_and_nothing_ran(&sx, &harness, agent.id).await;
    let said = sandbox::file_unusable(kind, &file.to_string_lossy());
    assert_eq!(
        (refusal.code, refusal.sentence),
        (SandboxCode::Unavailable, said)
    );
    // (d) The tool is no longer provided: a daemon with no adapter, over the
    // same agents.
    let sx = Sx::new(harness.clone()).await;
    let agent = sx.strands_agent().await;
    let gone = sx
        .reopen(SxSetup {
            adapter: false,
            ..SxSetup::default()
        })
        .await;
    let refusal = assert_refused_and_nothing_ran(&gone, &harness, agent.id).await;
    assert_eq!(
        (refusal.code, refusal.sentence),
        (SandboxCode::Unavailable, not_provided(kind))
    );
    sx.assert_the_tool_never_ran();
}

#[tokio::test]
async fn a_refused_before_turn_stores_nothing_and_starts_nothing() {
    let harness = Arc::new(FakeHarness::scripted(vec![completes()]));
    let sx = Sx::new(harness.clone()).await;
    let agent = sx.strands_agent().await;
    sx.fake.refusing_before_turn(SandboxRefusal {
        code: SandboxCode::SetupFailed,
        sentence: "the profile is gone".to_owned(),
    });
    let refusal = assert_refused_and_nothing_ran(&sx, &harness, agent.id).await;
    assert_eq!(refusal.code.code(), "sandbox_setup_failed");
    assert_eq!(refusal.code.status().as_u16(), 502);
    assert_eq!(refusal.sentence, "the profile is gone");
    assert!(
        !sx.fake
            .calls()
            .iter()
            .any(|call| matches!(call, FakeCall::AfterTurn { .. })),
        "no turn ran, so nothing came after it"
    );
    sx.assert_the_tool_never_ran();
}

#[tokio::test]
async fn a_turn_without_a_sign_in_variable_is_refused() {
    let harness = Arc::new(FakeHarness::scripted(vec![completes()]));
    let sx = Sx::new(harness.clone()).await;
    let agent = sx.strands_agent().await;
    sx.set_env(env_of(&[("CLAUDE_CONFIG_DIR", "/path/to/config")]));
    let refusal = assert_refused_and_nothing_ran(&sx, &harness, agent.id).await;
    assert_eq!(refusal.code.code(), "sandbox_sign_in_needs_variable");
    assert_eq!(refusal.sentence, SIGN_IN_NEEDS_VARIABLE);
    assert!(
        !sx.fake.calls().contains(&FakeCall::BeforeTurn(agent.id)),
        "the tool was asked to start a turn it could not sign in"
    );
    sx.assert_the_tool_never_ran();
}

#[tokio::test]
async fn closing_a_sandboxed_agent_removes_its_sandbox_and_a_refusal_does_not_stop_the_close() {
    common::logs::logs();
    let sx = Sx::new(a_harness()).await;
    let (first, second, third) = (
        sx.strands_agent().await,
        sx.strands_agent().await,
        sx.strands_agent().await,
    );
    sx.svc
        .close_agent(first.id)
        .await
        .unwrap_or_else(|e| panic!("the close was refused: {e}"));
    sx.svc
        .close_agent_with(second.id, true)
        .await
        .unwrap_or_else(|e| panic!("the close was refused: {e}"));
    let calls = sx.fake.calls();
    assert!(
        calls.contains(&FakeCall::Remove {
            agent: first.id,
            discard: false
        }),
        "{calls:?}"
    );
    assert!(
        calls.contains(&FakeCall::Remove {
            agent: second.id,
            discard: true
        }),
        "{calls:?}"
    );

    sx.fake.refusing_remove(SandboxRefusal {
        code: SandboxCode::SetupFailed,
        sentence: "the box would not go".to_owned(),
    });
    sx.svc
        .close_agent(third.id)
        .await
        .unwrap_or_else(|e| panic!("a refused removal stopped the close: {e}"));
    let closed = sx.store.get_agent(third.id).await.ok().flatten();
    assert!(
        closed.is_some_and(|agent| agent.closed_at.is_some()),
        "the agent is open"
    );
    let lines = common::logs::logs().lines_with(&["sandbox not removed", &third.id.to_string()]);
    assert_eq!(lines.len(), 1, "{lines:?}");
    for never in [
        sx.tools.path().to_string_lossy().into_owned(),
        "the box would not go".to_owned(),
    ] {
        assert!(!lines[0].contains(&never), "{never} in {}", lines[0]);
    }
    assert!(lines[0].contains("strands_box"), "{}", lines[0]);
    sx.assert_the_tool_never_ran();
}

impl Sx {
    /// As [`Sx::new`], over a store kept in a file, so a test can reach it
    /// with a connection of its own.
    async fn on_file(harness: Arc<dyn Harness>) -> Sx {
        let (tmp, tools) = (a_folder(), a_folder());
        let store = Store::open(&tmp.path().join("smithagents.db"))
            .await
            .unwrap_or_else(|e| panic!("no store: {e}"));
        let paths = Paths {
            home: tmp.path().join("home"),
        };
        paths
            .ensure_dirs()
            .unwrap_or_else(|e| panic!("no home: {e}"));
        let bin = tmp.path().join("bin");
        std::fs::create_dir_all(&bin).unwrap_or_else(|e| panic!("no program folder: {e}"));
        smithagents_test_support::shell_script(&bin.join("claude"), "echo '2.1.332 (Claude Code)'");
        canary(tools.path(), "box");
        let shared = Shared {
            tmp: Arc::new(tmp),
            tools: Arc::new(tools),
            store,
            paths,
            repos: None,
        };
        Sx::build(harness, SxSetup::default(), shared).await
    }

    /// Deletes the repository row of the git repository through a connection
    /// that does not hold the foreign key, so its agents have none.
    async fn forget_the_repository(&self) {
        let options = sqlx::sqlite::SqliteConnectOptions::new()
            .filename(self._tmp.path().join("smithagents.db"))
            .foreign_keys(false);
        let raw = sqlx::SqlitePool::connect_with(options)
            .await
            .unwrap_or_else(|e| panic!("no connection: {e}"));
        sqlx::query("DELETE FROM repos WHERE id = ?")
            .bind(self.git.id.to_string())
            .execute(&raw)
            .await
            .unwrap_or_else(|e| panic!("the repository was not deleted: {e}"));
        raw.close().await;
        let gone = self.store.get_repo(self.git.id).await;
        assert!(matches!(gone, Ok(None)), "the repository is still there");
    }
}

/// Closes a fresh Strands Box agent of `sx` after `undo` has taken away what
/// the tool's removal needs: the close stands, one line by the agent and the
/// tool is logged, and the adapter was never asked to remove.
async fn closes_without_removing(sx: &Sx, agent: &Agent) {
    let logs = common::logs::logs();
    sx.svc
        .close_agent(agent.id)
        .await
        .unwrap_or_else(|e| panic!("the close was refused: {e}"));
    let closed = sx.store.get_agent(agent.id).await.ok().flatten();
    assert!(
        closed.is_some_and(|agent| agent.closed_at.is_some()),
        "the agent is open"
    );
    let lines = logs.lines_with(&["sandbox not removed", &agent.id.to_string()]);
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert!(lines[0].contains("strands_box"), "{}", lines[0]);
    for never in [
        sx.tools.path().to_string_lossy().into_owned(),
        sx._tmp.path().to_string_lossy().into_owned(),
    ] {
        assert!(!lines[0].contains(&never), "{never} in {}", lines[0]);
    }
    assert!(
        !sx.fake
            .calls()
            .iter()
            .any(|call| matches!(call, FakeCall::Remove { .. })),
        "a tool was asked to remove"
    );
    sx.assert_the_tool_never_ran();
}

#[tokio::test]
async fn closing_when_the_sandbox_cannot_be_reached_still_closes_and_runs_no_tool() {
    // (a) The tool is not provided: a daemon with no adapter, over the same
    // agents.
    let sx = Sx::new(a_harness()).await;
    let agent = sx.strands_agent().await;
    let gone = sx
        .reopen(SxSetup {
            adapter: false,
            ..SxSetup::default()
        })
        .await;
    closes_without_removing(&gone, &agent).await;
    // (b) The plugin is turned off.
    let sx = Sx::new(a_harness()).await;
    let agent = sx.strands_agent().await;
    let turned = sx.plugins.set_enabled("strands-box", false).await;
    assert!(turned.is_ok(), "the plugin was not turned off");
    closes_without_removing(&sx, &agent).await;
    // (c) The tool's file is gone.
    let sx = Sx::new(a_harness()).await;
    let agent = sx.strands_agent().await;
    std::fs::remove_file(sx.tools.path().join("box"))
        .unwrap_or_else(|e| panic!("the tool was not removed: {e}"));
    closes_without_removing(&sx, &agent).await;
    // (d) The agent's repository is gone.
    let sx = Sx::on_file(a_harness()).await;
    let agent = sx.strands_agent().await;
    sx.forget_the_repository().await;
    closes_without_removing(&sx, &agent).await;
}

#[tokio::test]
async fn an_after_step_that_panics_leaves_an_unreadable_record_and_a_warning_without_its_text() {
    let logs = common::logs::logs();
    let harness = Arc::new(FakeHarness::scripted(vec![completes()]));
    let sx = Sx::new(harness.clone()).await;
    let panic_text = "5ecret-panic-text-31";
    sx.fake.panicking_after_turn(panic_text);
    let agent = sx.strands_agent().await;
    let mut rx = live(&sx);
    let sent = sx.svc.send_message(agent.id, "go".into()).await;
    assert!(sent.is_ok(), "the message was refused");
    assert_eq!(turn_end(&mut rx, agent.id).await, AgentState::Done);

    let rows = sx.records_of(agent.id).await;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].state, RecordState::Unreadable);
    assert_eq!(
        rows[0].summary.sentence.as_deref(),
        Some("The record Strands Box kept of this turn could not be read.")
    );
    let lines = logs.lines_with(&[
        "a sandbox's step after a turn failed",
        &agent.id.to_string(),
    ]);
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert!(
        !logs.text().contains(panic_text),
        "the panic's text is logged"
    );
    sx.assert_the_tool_never_ran();
}

#[tokio::test]
async fn two_readies_at_once_on_a_stale_answer_run_one_check() {
    let sx = Sx::new(a_harness()).await;
    sx.fake.with_check_taking(Duration::from_millis(100));
    let sandboxes = sx.sandboxes();
    let (a, b) = tokio::join!(
        sandboxes.ready(SandboxKind::StrandsBox),
        sandboxes.ready(SandboxKind::StrandsBox)
    );
    assert!(a.is_ok() && b.is_ok(), "{a:?} {b:?}");
    assert_eq!(sx.asked(), ["check"], "both waited on one check");
    sx.assert_the_tool_never_ran();
}

#[tokio::test]
async fn a_check_that_does_not_answer_is_unknown_and_refuses() {
    let sx = Sx::new(a_harness()).await;
    sx.fake
        .with_check_taking(SANDBOX_CHECK_FOR + Duration::from_secs(1));
    // `ready` and `status` make no store call, so the clock may stand still here.
    tokio::time::pause();
    let refused = sx.sandboxes().ready(SandboxKind::StrandsBox).await;
    let sentence = refused.map(|_| ()).map_err(|r| r.sentence);
    assert_eq!(sentence, Err(could_not_be_checked(SandboxKind::StrandsBox)));
    let status = sx.sandboxes().status();
    let strands = status
        .iter()
        .find(|s| s.provider == SandboxKind::StrandsBox)
        .unwrap_or_else(|| panic!("no status"));
    assert_eq!(strands.state, SandboxState::Unknown);
    assert_eq!(
        strands.sentence,
        Some(could_not_be_checked(SandboxKind::StrandsBox)),
        "an unknown status says why"
    );
    tokio::time::resume();
}

#[tokio::test]
async fn two_checks_pressed_at_once_run_one() {
    // In real time: `check()` reads the store, which a paused clock would time out.
    let sx = Sx::new(a_harness()).await;
    sx.strands_agent().await; // the tool is now wanted
    let before = sx.asked().iter().filter(|c| **c == "check").count();
    sx.fake.with_check_taking(Duration::from_secs(1));
    let (a, b) = tokio::join!(sx.sandboxes().check(), sx.sandboxes().check());
    assert_eq!(a, b);
    let after = sx.asked().iter().filter(|c| **c == "check").count();
    assert_eq!(after - before, 1, "the second press ran a check of its own");
}

#[tokio::test]
async fn a_ready_answer_below_the_minimum_is_too_old() {
    let sx = Sx::new(a_harness()).await;
    sx.fake.answering(ToolAnswer {
        state: SandboxState::Ready,
        version: Some("0.3.2".into()),
        warnings: Vec::new(),
    });
    let refused = sx
        .sandboxes()
        .ready(SandboxKind::StrandsBox)
        .await
        .map(|_| ())
        .map_err(|r| r.sentence);
    assert_eq!(
        refused,
        Err(sandbox::too_old(
            SandboxKind::StrandsBox,
            Some("0.3.2"),
            Some("0.3.3")
        ))
    );
}

#[tokio::test]
async fn a_ready_answer_whose_version_cannot_be_read_stays_ready() {
    for version in [None, Some("not a version".to_owned())] {
        let sx = Sx::new(a_harness()).await;
        sx.fake.answering(ToolAnswer {
            state: SandboxState::Ready,
            version: version.clone(),
            warnings: Vec::new(),
        });
        let ready = sx.sandboxes().ready(SandboxKind::StrandsBox).await;
        assert!(ready.is_ok(), "{version:?} was refused: {ready:?}");
    }
}

#[tokio::test]
async fn a_check_pressed_that_does_not_answer_is_unknown_with_its_sentence() {
    // `check()` reads the store, which a paused clock would time out: the press
    // is made in real time and the clock stops once the tool is being asked.
    let sx = Sx::new(a_harness()).await;
    sx.strands_agent().await; // the tool is now wanted
    let before = sx.asked().iter().filter(|c| **c == "check").count();
    sx.fake
        .with_check_taking(SANDBOX_CHECK_FOR + Duration::from_secs(1));
    let sandboxes = sx.sandboxes().clone();
    let pressed = tokio::spawn(async move { sandboxes.check().await });
    sx.until_calls("check", before + 1).await;
    tokio::time::pause();
    let statuses = pressed
        .await
        .unwrap_or_else(|e| panic!("the press failed: {e}"));
    tokio::time::resume();
    let strands = statuses
        .iter()
        .find(|s| s.provider == SandboxKind::StrandsBox)
        .unwrap_or_else(|| panic!("no status"));
    assert_eq!(strands.state, SandboxState::Unknown);
    assert_eq!(
        strands.sentence,
        Some(could_not_be_checked(SandboxKind::StrandsBox))
    );
}

impl Sx {
    /// Waits until the test adapter has been asked `word` at least `n` times.
    async fn until_calls(&self, word: &str, n: usize) {
        let waited = tokio::time::timeout(WAIT, async {
            while self.asked().iter().filter(|c| **c == word).count() < n {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await;
        assert!(waited.is_ok(), "the tool was not asked {word} {n} times");
    }

    /// Waits until the test adapter has been asked `word`.
    async fn until_call(&self, word: &str) {
        self.until_calls(word, 1).await;
    }

    /// The states of the agent's stored records, oldest first.
    async fn record_states(&self, agent: AgentId) -> Vec<&'static str> {
        let mut rows = self.records_of(agent).await;
        rows.sort_by_key(|row| row.id);
        rows.iter()
            .map(|row| match row.state {
                RecordState::Read => "read",
                RecordState::Unreadable => "unreadable",
            })
            .collect()
    }

    /// How many worktrees the git repository lists (none: 0).
    fn worktree_count(&self) -> usize {
        std::fs::read_dir(self.git.path.join(".git").join("worktrees"))
            .map_or(0, |entries| entries.filter_map(Result::ok).count())
    }

    /// Waits until the git repository lists `n` worktrees.
    async fn until_worktrees(&self, n: usize) {
        let waited = tokio::time::timeout(WAIT, async {
            while self.worktree_count() != n {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await;
        assert!(waited.is_ok(), "the repository never listed {n} worktrees");
    }
}

#[tokio::test]
async fn an_after_step_cut_by_the_daemon_s_stop_is_kept_unreadable() {
    let sx = Sx::new(a_harness()).await;
    let agent = sx.strands_agent().await;
    sx.fake.with_after_turn_taking(Duration::from_secs(600));
    let mut rx = live(&sx);
    assert!(sx.svc.send_message(agent.id, "go".into()).await.is_ok());
    sx.until_call("after_turn").await; // `FakeSandbox` records `AfterTurn` before it waits
    sx.tasks.cancel();
    // The 2 s bound passes in real time, inside `turn_end`'s `WAIT`.
    turn_end(&mut rx, agent.id).await;
    assert_eq!(sx.record_states(agent.id).await, ["unreadable"]);
}

/// How long the test adapter asks the service to wait before its retry.
const RETRY_WAIT: Duration = Duration::from_millis(400);

/// How often the adapter was asked to clean again, after `settle`.
async fn clean_agains_after(sx: &Sx, settle: Duration) -> usize {
    tokio::time::sleep(settle).await;
    sx.asked().iter().filter(|w| **w == "clean_again").count()
}

#[tokio::test]
async fn a_retry_the_adapter_asked_for_is_made_once_after_the_wait() {
    let sx = Sx::new(a_harness()).await;
    let agent = sx.strands_agent().await;
    sx.fake.asking_to_clean_again(RETRY_WAIT);
    let mut rx = live(&sx);
    // Before the turn, so the wait cannot have begun earlier.
    let asked_at = std::time::Instant::now();
    assert!(sx.svc.send_message(agent.id, "go".into()).await.is_ok());
    turn_end(&mut rx, agent.id).await;
    assert!(
        !sx.asked().contains(&"clean_again"),
        "the retry came with the turn's end"
    );
    sx.until_call("clean_again").await;
    assert!(
        asked_at.elapsed() >= RETRY_WAIT,
        "the retry came after {:?}",
        asked_at.elapsed()
    );
    assert_eq!(clean_agains_after(&sx, RETRY_WAIT * 2).await, 1);
    // The turn held the agent's values; the run the retry held for the wait does not.
    assert_eq!(
        sx.fake.env_held(),
        [("after_turn", true), ("clean_again", false)]
    );
    let calls = sx.fake.calls();
    assert!(
        calls.contains(&FakeCall::CleanAgain { agent: agent.id }),
        "{calls:?}"
    );
}

// A retry with no wait to speak of falls due while the turn that asked for it
// is still storing its record and ending; it is made all the same, since the
// wait begins once that turn has let the agent go.
#[tokio::test]
async fn a_retry_asked_for_by_a_turn_is_made_though_the_turn_s_tail_is_slow() {
    let sx = Sx::on_file(a_harness()).await;
    let agent = sx.strands_agent().await;
    let options =
        sqlx::sqlite::SqliteConnectOptions::new().filename(sx._tmp.path().join("smithagents.db"));
    let raw = sqlx::SqlitePool::connect_with(options)
        .await
        .unwrap_or_else(|e| panic!("no connection: {e}"));
    // The turn's record takes about a second to store: long beside the
    // retry's wait, which begins with the turn's end. The work is a join over
    // a table of the test's own, so it does not grow with the schema.
    for sql in [
        "CREATE TABLE slow_rows (n TEXT NOT NULL)",
        "WITH RECURSIVE rows(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM rows WHERE i < 75) \
         INSERT INTO slow_rows SELECT 'row' || i FROM rows",
        "CREATE TRIGGER slow_records BEFORE INSERT ON sandbox_records BEGIN \
         SELECT count(*) FROM slow_rows a, slow_rows b, slow_rows c, slow_rows d \
         WHERE a.rowid <= 12 AND a.n || b.n || c.n || d.n = ''; END",
    ] {
        sqlx::query(sql)
            .execute(&raw)
            .await
            .unwrap_or_else(|e| panic!("the slow tail was not made: {e}"));
    }
    sx.fake.asking_to_clean_again(Duration::from_millis(100));
    let mut rx = live(&sx);
    assert!(sx.svc.send_message(agent.id, "go".into()).await.is_ok());
    turn_end(&mut rx, agent.id).await;
    sx.until_call("clean_again").await;
    let asked = sx.asked();
    let after_turn = asked.iter().position(|w| *w == "after_turn");
    let clean_again = asked.iter().position(|w| *w == "clean_again");
    assert!(after_turn < clean_again, "{asked:?}");
    assert_eq!(clean_agains_after(&sx, RETRY_WAIT).await, 1);
    raw.close().await;
}

// A wait of zero is not tried again in a loop with no pause (a tool that holds
// an agent for long would be asked for a thousand tries a second): the retry
// waits at least a floor of 100 ms between its tries.
#[tokio::test]
async fn a_retry_asked_for_with_no_wait_waits_a_floor_all_the_same() {
    let sx = Sx::new(a_harness()).await;
    let agent = sx.strands_agent().await;
    sx.fake.asking_to_clean_again(Duration::ZERO);
    let mut rx = live(&sx);
    let asked_at = std::time::Instant::now();
    assert!(sx.svc.send_message(agent.id, "go".into()).await.is_ok());
    turn_end(&mut rx, agent.id).await;
    sx.until_call("clean_again").await;
    assert!(
        asked_at.elapsed() >= Duration::from_millis(100),
        "the retry came after {:?}",
        asked_at.elapsed()
    );
}

#[tokio::test]
async fn an_adapter_that_asks_for_no_retry_is_never_asked_to_clean_again() {
    let sx = Sx::new(a_harness()).await;
    let agent = sx.strands_agent().await;
    let mut rx = live(&sx);
    assert!(sx.svc.send_message(agent.id, "go".into()).await.is_ok());
    turn_end(&mut rx, agent.id).await;
    assert_eq!(clean_agains_after(&sx, RETRY_WAIT * 2).await, 0);
}

#[tokio::test]
async fn no_retry_follows_the_daemon_s_stop_or_the_agent_s_close() {
    // Stopped during the wait.
    let sx = Sx::new(a_harness()).await;
    let agent = sx.strands_agent().await;
    sx.fake.asking_to_clean_again(RETRY_WAIT);
    let mut rx = live(&sx);
    assert!(sx.svc.send_message(agent.id, "go".into()).await.is_ok());
    turn_end(&mut rx, agent.id).await;
    sx.tasks.cancel();
    assert_eq!(clean_agains_after(&sx, RETRY_WAIT * 2).await, 0);
    // Closed during the wait.
    let sx = Sx::new(a_harness()).await;
    let agent = sx.strands_agent().await;
    sx.fake.asking_to_clean_again(RETRY_WAIT);
    let mut rx = live(&sx);
    assert!(sx.svc.send_message(agent.id, "go".into()).await.is_ok());
    turn_end(&mut rx, agent.id).await;
    sx.svc
        .close_agent(agent.id)
        .await
        .unwrap_or_else(|e| panic!("the close was refused: {e}"));
    assert_eq!(clean_agains_after(&sx, RETRY_WAIT * 2).await, 0);
}

#[tokio::test]
async fn a_message_the_store_refuses_still_has_the_tool_s_steps_after_the_turn_that_never_ran() {
    let sx = Sx::on_file(a_harness()).await;
    let agent = sx.strands_agent().await;
    let options =
        sqlx::sqlite::SqliteConnectOptions::new().filename(sx._tmp.path().join("smithagents.db"));
    let raw = sqlx::SqlitePool::connect_with(options)
        .await
        .unwrap_or_else(|e| panic!("no connection: {e}"));
    sqlx::query(
        "CREATE TRIGGER refuse_messages BEFORE INSERT ON messages \
         BEGIN SELECT RAISE(ABORT, 'refused for a test'); END",
    )
    .execute(&raw)
    .await
    .unwrap_or_else(|e| panic!("the trigger was not made: {e}"));
    let refused = sx.svc.send_message(agent.id, "go".into()).await;
    assert!(refused.is_err(), "the message was kept");
    // The sandbox was begun for the turn, so its clearing up follows, though
    // the turn never ran.
    let waited = tokio::time::timeout(Duration::from_secs(5), async {
        while !sx.asked().contains(&"after_turn") {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await;
    assert!(
        waited.is_ok(),
        "no clearing up followed the begun turn: {:?}",
        sx.asked()
    );
    assert!(sx.fake.calls().contains(&FakeCall::AfterTurn {
        agent: agent.id,
        done: false,
        ended_by_itself: false,
        stopping: false,
    }));
    // The agent is free again.
    sqlx::query("DROP TRIGGER refuse_messages")
        .execute(&raw)
        .await
        .unwrap_or_else(|e| panic!("the trigger was not dropped: {e}"));
    raw.close().await;
    let freed = tokio::time::timeout(WAIT, async {
        loop {
            if sx.svc.send_message(agent.id, "again".into()).await.is_ok() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;
    assert!(freed.is_ok(), "the agent stayed held");
}

/// The sentence a message or a close is refused with while a sandbox is
/// being cleared up after the agent's last turn.
const CLEARING_UP: &str =
    "This agent's sandbox is being cleared up after its last turn; try again in a moment.";

/// A harness whose turn takes `takes` to end, for as many turns as `turns`.
fn a_slow_harness(turns: usize, takes: Duration) -> Arc<FakeHarness> {
    Arc::new(FakeHarness::scripted((0..turns).map(|_| completes()).collect()).with_delay(takes))
}

/// The calls of `asked` that are `clean_again`, as their places among the
/// calls, and the place of the second `after_turn` (the second turn's end).
fn clean_agains_and_second_turn_end(asked: &[&'static str]) -> (Vec<usize>, usize) {
    let second_end = asked
        .iter()
        .enumerate()
        .filter(|(_, word)| **word == "after_turn")
        .nth(1)
        .map(|(at, _)| at)
        .unwrap_or_else(|| panic!("no second after_turn: {asked:?}"));
    let cleans = (0..asked.len())
        .filter(|at| asked[*at] == "clean_again")
        .collect();
    (cleans, second_end)
}

// The first turn's retry is due `RETRY_WAIT` after its end; the second turn is
// begun at once and lasts longer than two waits: the retry finds the agent
// held twice and is given up; the second turn's own retry is the only one.
#[tokio::test]
async fn a_retry_that_finds_a_turn_holding_the_agent_twice_is_given_up() {
    // The tries are at 300 ms and 600 ms: the second turn, which lasts 1.5 s,
    // still holds the agent at the second with 0.9 s to spare.
    let wait = Duration::from_millis(300);
    let sx = Sx::new(a_slow_harness(2, Duration::from_millis(1500))).await;
    let agent = sx.strands_agent().await;
    sx.fake.asking_to_clean_again(wait);
    let mut rx = live(&sx);
    assert!(sx.svc.send_message(agent.id, "one".into()).await.is_ok());
    turn_end(&mut rx, agent.id).await;
    assert!(sx.svc.send_message(agent.id, "two".into()).await.is_ok());
    turn_end(&mut rx, agent.id).await;
    // The second turn's own retry is made after it.
    sx.until_call("clean_again").await;
    assert_eq!(clean_agains_after(&sx, wait * 2).await, 1);
    let asked = sx.asked();
    let (cleans, second_end) = clean_agains_and_second_turn_end(&asked);
    assert!(
        cleans.iter().all(|at| *at > second_end),
        "a retry was made while a turn ran: {asked:?}"
    );
}

// The first turn's retry finds the second turn holding the agent, waits once
// more, finds it free, and is made; so is the second turn's own.
#[tokio::test]
async fn a_retry_that_finds_a_turn_holding_the_agent_waits_once_more_and_is_made() {
    // The tries are at 1.2 s and 2.4 s: the second turn lasts 1.5 s, so it
    // still holds the agent at the first and is over, by 0.9 s, at the second.
    let wait = Duration::from_millis(1200);
    let sx = Sx::new(a_slow_harness(2, Duration::from_millis(1500))).await;
    let agent = sx.strands_agent().await;
    sx.fake.asking_to_clean_again(wait);
    let mut rx = live(&sx);
    assert!(sx.svc.send_message(agent.id, "one".into()).await.is_ok());
    turn_end(&mut rx, agent.id).await;
    assert!(sx.svc.send_message(agent.id, "two".into()).await.is_ok());
    turn_end(&mut rx, agent.id).await;
    sx.until_calls("clean_again", 2).await;
    assert_eq!(clean_agains_after(&sx, wait * 2).await, 2);
    let asked = sx.asked();
    let (cleans, second_end) = clean_agains_and_second_turn_end(&asked);
    assert!(
        cleans.iter().all(|at| *at > second_end),
        "a retry was made while a turn ran: {asked:?}"
    );
}

// A tool whose own clearing up waits on something a turn waits on too (a lock
// another agent's work holds) asks the service to outlast a turn: the retry
// keeps trying every wait while a turn holds the agent, and is made once that
// turn is over, though the turn lasted many waits.
#[tokio::test]
async fn a_retry_outlasts_a_turn_for_as_long_as_the_tool_asks_and_is_made_after_it() {
    let wait = Duration::from_millis(300);
    let sx = Sx::new(a_slow_harness(2, Duration::from_millis(1500))).await;
    let agent = sx.strands_agent().await;
    sx.fake.asking_to_clean_again(wait);
    sx.fake
        .with_clean_again_longest_hold(Duration::from_secs(2));
    let mut rx = live(&sx);
    assert!(sx.svc.send_message(agent.id, "one".into()).await.is_ok());
    turn_end(&mut rx, agent.id).await;
    assert!(sx.svc.send_message(agent.id, "two".into()).await.is_ok());
    turn_end(&mut rx, agent.id).await;
    // The first turn's retry and the second turn's own.
    sx.until_calls("clean_again", 2).await;
    assert_eq!(clean_agains_after(&sx, wait * 2).await, 2);
    let asked = sx.asked();
    let (cleans, second_end) = clean_agains_and_second_turn_end(&asked);
    assert!(
        cleans.iter().all(|at| *at > second_end),
        "a retry was made while a turn ran: {asked:?}"
    );
}

// What a tool asks is a bound: a turn that lasts longer than the wait, the
// asked time and one wait more still holds the agent when the retry is given
// up, and only the turn's own retry is made. The test shows the retry is
// bounded, not the exact bound: any deadline that falls before the turn's end
// passes.
#[tokio::test]
async fn a_retry_outlasts_a_turn_only_for_as_long_as_the_tool_asks() {
    let wait = Duration::from_millis(300);
    let sx = Sx::new(a_slow_harness(2, Duration::from_millis(1500))).await;
    let agent = sx.strands_agent().await;
    sx.fake.asking_to_clean_again(wait);
    sx.fake.with_clean_again_longest_hold(wait);
    let mut rx = live(&sx);
    assert!(sx.svc.send_message(agent.id, "one".into()).await.is_ok());
    turn_end(&mut rx, agent.id).await;
    assert!(sx.svc.send_message(agent.id, "two".into()).await.is_ok());
    turn_end(&mut rx, agent.id).await;
    sx.until_call("clean_again").await;
    assert_eq!(clean_agains_after(&sx, wait * 3).await, 1);
    let asked = sx.asked();
    let (cleans, second_end) = clean_agains_and_second_turn_end(&asked);
    assert!(
        cleans.iter().all(|at| *at > second_end),
        "a retry was made while a turn ran: {asked:?}"
    );
}

// The first turn's retry finds the second turn holding the agent and waits
// once more, and is made when that turn is over; the second turn's own retry
// then falls due while the first's clearing up still runs. It is not dropped
// for that, since another clearing up of the agent does not clear up what it
// would (a Strands Box run's own box): it waits as a retry that finds a
// sign-in change does, and is made after.
//
// With waits of 1200 ms, the second turn lasting 1500 ms and a clearing up
// 600 ms: the second turn lasts until 1500 ms after the first ends, the first
// retry's tries are at 1200 ms (the turn) and 2400 ms (free), its clearing up
// lasts until 3000 ms, the second's retry's tries are at 2700 ms (the first's
// clearing up) and 3900 ms (free): the two tries that must find their holder
// gone (2400 and 3900 ms) have about 900 ms to spare.
#[tokio::test]
async fn a_retry_that_meets_another_clearing_up_waits_and_is_made_after_it() {
    let wait = Duration::from_millis(1200);
    let sx = Sx::new(a_slow_harness(2, Duration::from_millis(1500))).await;
    let agent = sx.strands_agent().await;
    sx.fake.asking_to_clean_again(wait);
    sx.fake.with_clean_again_taking(Duration::from_millis(600));
    let mut rx = live(&sx);
    assert!(sx.svc.send_message(agent.id, "one".into()).await.is_ok());
    turn_end(&mut rx, agent.id).await;
    assert!(sx.svc.send_message(agent.id, "two".into()).await.is_ok());
    turn_end(&mut rx, agent.id).await;
    sx.until_calls("clean_again", 2).await;
    assert_eq!(clean_agains_after(&sx, wait * 2).await, 2);
}

/// Sends `text` to `agent` as soon as it is taken: a message is refused while
/// the agent's sandbox is being cleared up, so this waits that out.
async fn send_when_taken(sx: &Sx, agent: AgentId, text: &str) {
    let sent = tokio::time::timeout(WAIT, async {
        loop {
            if sx.svc.send_message(agent, text.into()).await.is_ok() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;
    assert!(sent.is_ok(), "the agent never took the message {text:?}");
}

// A retry that meets another clearing up at its first try and a turn at its
// second is tried every wait until its one deadline all the same, and is made
// once the turn is over: the deadline is set by the first holder met, whatever
// it is.
//
// With waits of 800 ms and t0 the first turn's end: the second turn is sent at
// 300 ms and is over at once; the first retry takes the agent at 800 ms and
// cleans until 1600 ms; the second retry's tries are at 1100 ms (the first
// retry's clearing up), 1900 ms (the third turn, sent as the clearing up ends
// at about 1600 ms and held until about 2200 ms) and 2700 ms (free).
#[tokio::test]
async fn a_retry_that_meets_a_clearing_up_and_then_a_turn_is_made_after_the_turn() {
    let wait = Duration::from_millis(800);
    let sx = Sx::new(a_slow_harness(3, Duration::ZERO)).await;
    let agent = sx.strands_agent().await;
    sx.fake.asking_to_clean_again(wait);
    sx.fake.with_clean_again_taking(wait);
    sx.fake
        .with_clean_again_longest_hold(Duration::from_secs(2));
    let mut rx = live(&sx);
    assert!(sx.svc.send_message(agent.id, "one".into()).await.is_ok());
    turn_end(&mut rx, agent.id).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(sx.svc.send_message(agent.id, "two".into()).await.is_ok());
    turn_end(&mut rx, agent.id).await;
    // The first retry has the agent; the third turn is sent as it ends, and
    // lasts as long as its steps after it do.
    sx.until_call("clean_again").await;
    sx.fake.with_after_turn_taking(Duration::from_millis(600));
    send_when_taken(&sx, agent.id, "three").await;
    turn_end(&mut rx, agent.id).await;
    // The first turn's retry, the second's, and the third's own.
    sx.until_calls("clean_again", 3).await;
    assert_eq!(clean_agains_after(&sx, wait * 2).await, 3);
    let asked = sx.asked();
    let place = |word: &str, nth: usize| {
        asked
            .iter()
            .enumerate()
            .filter(|(_, w)| **w == word)
            .nth(nth)
            .map(|(at, _)| at)
            .unwrap_or_else(|| panic!("no {word} number {nth}: {asked:?}"))
    };
    let (third_begins, third_ends) = (place("before_turn", 2), place("after_turn", 2));
    assert!(
        !asked[third_begins..third_ends].contains(&"clean_again"),
        "a retry was made while the third turn ran: {asked:?}"
    );
}

// Another clearing up may last longer than one wait (a call that hangs until
// its bound): a retry that meets it is tried every wait until its one
// deadline, and is made once that clearing up is over.
//
// With waits of 600 ms and t0 the first turn's end: the second turn is sent at
// 250 ms and is over at once; the first retry takes the agent at 600 ms and
// cleans until 2600 ms; the second retry's tries are at 850, 1450, 2050,
// 2650 and 3250 ms.
#[tokio::test]
async fn a_retry_that_meets_a_clearing_up_longer_than_a_wait_is_made_after_it() {
    let wait = Duration::from_millis(600);
    let sx = Sx::new(a_slow_harness(2, Duration::ZERO)).await;
    let agent = sx.strands_agent().await;
    sx.fake.asking_to_clean_again(wait);
    sx.fake.with_clean_again_taking(Duration::from_secs(2));
    sx.fake
        .with_clean_again_longest_hold(Duration::from_secs(3));
    let mut rx = live(&sx);
    assert!(sx.svc.send_message(agent.id, "one".into()).await.is_ok());
    turn_end(&mut rx, agent.id).await;
    tokio::time::sleep(Duration::from_millis(250)).await;
    assert!(sx.svc.send_message(agent.id, "two".into()).await.is_ok());
    turn_end(&mut rx, agent.id).await;
    sx.until_calls("clean_again", 2).await;
    assert_eq!(clean_agains_after(&sx, wait * 2).await, 2);
}

/// A Docker Sandboxes agent whose turn has ended and whose close is begun at
/// once: the close asks the sandbox whether it holds work and waits for
/// `gate` to be told before the answer comes. Gives the close's task, with
/// the agent held by it (the question is being asked).
async fn a_close_holding_the_agent_after_a_turn(
    sx: &Sx,
    wait: Duration,
    gate: &Arc<Notify>,
) -> (
    AgentId,
    tokio::task::JoinHandle<Result<(), smithagents_server::service::ServiceError>>,
) {
    let agent = sx
        .create_worktree_agent()
        .await
        .unwrap_or_else(|e| panic!("the agent was refused: {e}"));
    sx.fake.asking_to_clean_again(wait);
    sx.fake
        .with_clean_again_longest_hold(Duration::from_secs(3));
    sx.fake.holding_undelivered_question(Arc::clone(gate));
    let mut rx = live(sx);
    assert!(sx.svc.send_message(agent.id, "one".into()).await.is_ok());
    turn_end(&mut rx, agent.id).await;
    let (svc, id) = (sx.svc.clone(), agent.id);
    let closing = tokio::spawn(async move { svc.close_agent(id).await });
    sx.until_call("undelivered").await;
    (agent.id, closing)
}

// A close is a holder like any other: a retry that meets one at its first
// try goes on trying, and when the close is refused (the sandbox holds work),
// the agent is free again and the retry stops the sandbox, which nothing else
// would.
//
// With a wait of 200 ms: the close holds the agent from the turn's end until
// the test lets it answer, 700 ms after the turn's end; the retry's tries are
// every 200 ms, so the first finds the close, and the one after the close is
// refused takes the agent. The tool's longest hold is 3 s, so the deadline is
// far off.
#[tokio::test]
async fn a_retry_that_meets_a_close_that_is_then_refused_is_made_after_it() {
    let wait = Duration::from_millis(200);
    let sx = Sx::docker().await;
    sx.fake
        .holding_undelivered("This agent's sandbox holds changes that are not committed.");
    let gate = Arc::new(Notify::new());
    let (agent, closing) = a_close_holding_the_agent_after_a_turn(&sx, wait, &gate).await;
    // Several tries find the close.
    tokio::time::sleep(wait * 3 + Duration::from_millis(100)).await;
    assert_eq!(
        sx.asked().iter().filter(|w| **w == "clean_again").count(),
        0
    );
    gate.notify_one();
    let refused = closing
        .await
        .unwrap_or_else(|e| panic!("the close panicked: {e}"))
        .err()
        .unwrap_or_else(|| panic!("the close was accepted"));
    assert_eq!(refused.status_and_code().1, "undelivered_work");
    assert!(sx.is_open(agent).await);
    sx.until_call("clean_again").await;
    assert_eq!(clean_agains_after(&sx, wait * 3).await, 1);
}

// A close that succeeds closes the row before it lets the agent go, so the
// retry that finds the agent free reads it closed and clears up nothing.
#[tokio::test]
async fn a_retry_that_meets_a_close_that_succeeds_makes_no_clearing_up() {
    let wait = Duration::from_millis(200);
    let sx = Sx::docker().await;
    let gate = Arc::new(Notify::new());
    let (agent, closing) = a_close_holding_the_agent_after_a_turn(&sx, wait, &gate).await;
    // Several tries find the close.
    tokio::time::sleep(wait * 3 + Duration::from_millis(100)).await;
    gate.notify_one();
    closing
        .await
        .unwrap_or_else(|e| panic!("the close panicked: {e}"))
        .unwrap_or_else(|e| panic!("the close was refused: {e}"));
    assert!(!sx.is_open(agent).await);
    assert_eq!(clean_agains_after(&sx, wait * 4).await, 0);
}

#[tokio::test]
async fn a_message_or_a_close_during_a_retry_is_refused_as_a_turn_in_progress() {
    let sx = Sx::new(a_slow_harness(2, Duration::ZERO)).await;
    let agent = sx.strands_agent().await;
    sx.fake.asking_to_clean_again(RETRY_WAIT);
    sx.fake.with_clean_again_taking(Duration::from_millis(1500));
    let mut rx = live(&sx);
    assert!(sx.svc.send_message(agent.id, "one".into()).await.is_ok());
    turn_end(&mut rx, agent.id).await;
    sx.until_call("clean_again").await;
    let refused = sx
        .svc
        .send_message(agent.id, "two".into())
        .await
        .expect_err("a message during the retry was accepted");
    assert_eq!(refused.to_string(), CLEARING_UP);
    assert_eq!(
        refused.status_and_code(),
        (StatusCode::CONFLICT, "turn_in_progress")
    );
    let refused = sx
        .svc
        .close_agent(agent.id)
        .await
        .expect_err("a close during the retry was accepted");
    assert_eq!(refused.to_string(), CLEARING_UP);
    assert_eq!(
        refused.status_and_code(),
        (StatusCode::CONFLICT, "turn_in_progress")
    );
    // Nothing was kept of the refused message.
    assert_eq!(
        sx.asked().iter().filter(|w| **w == "before_turn").count(),
        1
    );
    // When the retry is over the agent takes a message again.
    let sent = tokio::time::timeout(WAIT, async {
        loop {
            if sx.svc.send_message(agent.id, "two".into()).await.is_ok() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await;
    assert!(sent.is_ok(), "the agent never took a message again");
}

#[tokio::test]
async fn a_turn_and_a_close_wait_for_the_start_sweep() {
    let sx = Sx::new(a_harness()).await;
    let agent = sx.strands_agent().await;
    let mut rx = live(&sx);
    let gate = sx.sandboxes().begin_sweep();
    let (svc, id) = (sx.svc.clone(), agent.id);
    let sending = tokio::spawn(async move { svc.send_message(id, "go".into()).await.map(|_| ()) });
    // Each call answers within a few passes of the runtime once the sweep is over.
    let_others_run_many().await;
    assert!(
        !sending.is_finished(),
        "the message was answered during the sweep"
    );
    assert!(
        !sx.asked().contains(&"before_turn"),
        "a turn was prepared while the sweep was held"
    );
    drop(gate);
    let sent = sending.await;
    assert!(matches!(sent, Ok(Ok(()))), "{sent:?}");
    turn_end(&mut rx, id).await;
    let gate = sx.sandboxes().begin_sweep();
    let svc = sx.svc.clone();
    let closing = tokio::spawn(async move { svc.close_agent(id).await });
    let_others_run_many().await;
    assert!(
        !closing.is_finished(),
        "the close was answered during the sweep"
    );
    assert!(
        !sx.asked().contains(&"remove"),
        "a sandbox was removed while the sweep was held"
    );
    drop(gate);
    let closed = closing.await;
    assert!(matches!(closed, Ok(Ok(()))), "{closed:?}");
    assert!(sx.asked().contains(&"remove"));
}

#[tokio::test]
async fn a_making_that_met_the_daemon_s_stop_at_the_sweep_prepares_nothing() {
    let sx = Sx::new(a_harness()).await;
    let worktrees = sx.worktree_count();
    let gate = sx.sandboxes().begin_sweep();
    let (svc, repo) = (sx.svc.clone(), sx.git.id);
    let making = tokio::spawn(async move {
        svc.create_agent_with_sandbox(repo, None, None, None, Some(SandboxChoice::StrandsBox))
            .await
    });
    // The worktree is made before the gate is waited for.
    sx.until_worktrees(worktrees + 1).await;
    for _ in 0..5 {
        let_others_run().await;
    }
    // The daemon begins to stop while the making waits, and the sweep then ends.
    sx.tasks.cancel();
    drop(gate);
    let made = making
        .await
        .unwrap_or_else(|e| panic!("the making's task failed: {e}"));
    let (status, code, sentence) = refusal_of(made);
    assert_eq!((status, code.as_str()), (409, "sandbox_unavailable"));
    assert_eq!(sentence, "The daemon is stopping.");
    assert!(
        sx.fake.prepared().is_empty(),
        "a profile was prepared after the daemon began to stop"
    );
    assert_eq!(sx.worktree_count(), worktrees, "the worktree was left");
}

#[tokio::test]
async fn the_start_sweep_keeps_open_agents_and_holds_preparing_until_it_ends() {
    let sx = Sx::new(a_harness()).await;
    let (open, closed) = (sx.strands_agent().await, sx.strands_agent().await);
    sx.svc
        .close_agent(closed.id)
        .await
        .unwrap_or_else(|e| panic!("the close was refused: {e}"));
    let worktrees = sx.worktree_count();
    let gate = sx.sandboxes().begin_sweep();
    let (svc, repo) = (sx.svc.clone(), sx.git.id);
    let making = tokio::spawn(async move {
        svc.create_agent_with_sandbox(repo, None, None, None, Some(SandboxChoice::StrandsBox))
            .await
    });
    // The third agent's worktree is made before the gate is waited for: wait for it, then give the making a few turns.
    sx.until_worktrees(worktrees + 1).await;
    for _ in 0..5 {
        let_others_run().await;
    }
    assert_eq!(
        sx.fake.prepared().len(),
        2,
        "a profile was prepared while the sweep was held"
    );
    sweep_sandboxes_at_start(sx.sandboxes().clone(), sx.store.clone(), gate).await;
    let made = making
        .await
        .unwrap_or_else(|e| panic!("the making's task failed: {e}"));
    assert!(made.is_ok(), "{made:?}");
    let calls = sx.fake.calls();
    let swept: Vec<_> = calls
        .iter()
        .filter_map(|c| match c {
            FakeCall::Sweep { keep, .. } => Some(keep.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(swept, [vec![open.id]]);
    let sweep_at = calls
        .iter()
        .position(|c| matches!(c, FakeCall::Sweep { .. }));
    let third_prepare_at = calls
        .iter()
        .enumerate()
        .filter(|(_, c)| matches!(c, FakeCall::Prepare(_)))
        .nth(2)
        .map(|(i, _)| i);
    assert!(
        sweep_at.is_some() && sweep_at < third_prepare_at,
        "the third agent was prepared before the sweep: {calls:?}"
    );
}

/// The files the start sweeps of `sx`'s test adapter were handed, in order.
fn swept_files(sx: &Sx) -> Vec<PathBuf> {
    sx.fake
        .calls()
        .into_iter()
        .filter_map(|call| match call {
            FakeCall::Sweep { file, .. } => Some(file),
            _ => None,
        })
        .collect()
}

#[tokio::test]
async fn the_start_sweep_is_handed_the_file_the_lookup_found() {
    let sx = Sx::new(a_harness()).await;
    let gate = sx.sandboxes().begin_sweep();
    sweep_sandboxes_at_start(sx.sandboxes().clone(), sx.store.clone(), gate).await;
    assert_eq!(swept_files(&sx), [sx.tools.path().join("box")]);
}

#[tokio::test]
async fn a_tool_whose_lookup_finds_nothing_gets_no_sweep_call() {
    let sx = Sx::new(a_harness()).await;
    std::fs::remove_file(sx.tools.path().join("box"))
        .unwrap_or_else(|e| panic!("the tool was not removed: {e}"));
    let gate = sx.sandboxes().begin_sweep();
    sweep_sandboxes_at_start(sx.sandboxes().clone(), sx.store.clone(), gate).await;
    assert!(swept_files(&sx).is_empty(), "{:?}", sx.fake.calls());
}

const HOME: &str = "/path/to/home";
const GH_VALUE: &str = "5ecret-gh-0042";
const LOG_VALUE: &str = "debug-level-x9";
const NPM_VALUE: &str = "5ecret-npm-77";

/// The API as the loopback port serves it, over `sx`'s own services.
fn app_state(sx: &Sx) -> AppState {
    let tasks = TaskScope::new();
    let feedback = FeedbackService::new(
        sx.store.clone(),
        sx.intents.clone(),
        sx.svc.clone(),
        RepoCoordinator::new(sx.store.clone(), sx.paths.clone()),
        sx.plugins.clone(),
        sx.paths.clone(),
        tasks.clone(),
    );
    let secrets = SecretsService::new(
        &sx.paths,
        &[],
        CommandFinder::new(Vec::new()),
        sx.bus.clone(),
        None,
    );
    AppState {
        service: sx.svc.clone(),
        intents: sx.intents.clone(),
        feedback,
        bus: sx.bus.clone(),
        deltas: DeltaHub::new(),
        store: sx.store.clone(),
        plugins: sx.plugins.clone(),
        secrets,
        limits: None,
        programs: Some(sx.programs.clone()),
        sign_ins: None,
        monitors: None,
        tasks,
        token: Arc::from("test-token-123"),
        instance_id: Arc::from("0123456789abcdef"),
        ws_clients: Arc::new(std::sync::atomic::AtomicUsize::new(0)),
        started_at: std::time::Instant::now(),
    }
}

/// What the router answers a `GET` of `uri`, as text.
async fn answered(state: &AppState, uri: &str) -> String {
    let request = Request::builder()
        .uri(uri)
        .header(header::AUTHORIZATION, "Bearer test-token-123")
        .header(header::HOST, "127.0.0.1")
        .body(Body::empty())
        .unwrap_or_else(|e| panic!("no request: {e}"));
    let response = router(state.clone())
        .oneshot(request)
        .await
        .unwrap_or_else(|e| panic!("no answer: {e}"));
    assert_eq!(response.status(), StatusCode::OK, "{uri}");
    let body = response.into_body().collect().await;
    String::from_utf8_lossy(&body.unwrap_or_else(|e| panic!("no body: {e}")).to_bytes())
        .into_owned()
}

/// The setup of the two tests that read a record's text: four variables of
/// four kinds of route, and a sandbox service whose home is [`HOME`].
fn four_ways() -> SxSetup {
    SxSetup {
        env: env_of(&[
            ("ANTHROPIC_API_KEY", API_KEY),
            ("GH_TOKEN", GH_VALUE),
            ("LOG_LEVEL", LOG_VALUE),
            ("NPM_TOKEN", NPM_VALUE),
        ]),
        ..SxSetup::default()
    }
}

fn gh_route() -> SecretRoute {
    SecretRoute {
        variable: "GH_TOKEN".to_owned(),
        kind: RouteKind::Inject,
        hosts: vec!["api.github.com".to_owned()],
        header: Some(RouteHeader::Bearer),
    }
}

/// One turn of a fresh agent, whose record `entries` quote every value.
async fn quoted_turn(sx: &Sx, harness: &FakeHarness) -> Agent {
    sx.save_routes(vec![gh_route(), plain_route("LOG_LEVEL")])
        .await;
    let line = format!(
        "curl -H 'Authorization: token {GH_VALUE}' https://api.github.com {API_KEY} {LOG_VALUE} {NPM_VALUE}"
    );
    sx.fake.recording(read(vec![
        entry(false, &line),
        entry(false, &format!("{HOME}/.ssh/id_ed25519")),
        entry(false, "api.github.com"),
    ]));
    let agent = sx.strands_agent().await;
    let mut rx = live(sx);
    let sent = sx.svc.send_message(agent.id, "go".into()).await;
    assert!(sent.is_ok(), "the message was refused");
    assert_eq!(turn_end(&mut rx, agent.id).await, AgentState::Done);
    assert_eq!(harness.requests().len(), 1);
    agent
}

#[tokio::test]
async fn no_value_reaches_a_record_the_log_or_an_answer() {
    let logs = common::logs::logs();
    let harness = Arc::new(FakeHarness::scripted(vec![completes()]));
    let sx = Sx::with(harness.clone(), four_ways()).await;
    let agent = quoted_turn(&sx, &harness).await;

    let state = app_state(&sx);
    let listing = format!("/v1/agents/{}/sandbox-records", agent.id);
    let rows = sx.records_of(agent.id).await;
    let whole = format!("{listing}/{}", rows[0].id);
    let answers = [
        answered(&state, &listing).await,
        answered(&state, &whole).await,
        sx.messages_of(agent.id)
            .await
            .into_iter()
            .map(|(_, text)| text)
            .collect::<Vec<_>>()
            .join("\n"),
        logs.text(),
    ];
    for text in &answers {
        for never in [API_KEY, GH_VALUE, LOG_VALUE, NPM_VALUE, HOME] {
            assert!(!text.contains(never), "{never} in {text}");
        }
    }
    assert!(answers[1].contains("[GH_TOKEN]"), "{}", answers[1]);
    assert!(answers[1].contains("~/.ssh/id_ed25519"), "{}", answers[1]);
    assert!(
        answers[0].contains("NPM_TOKEN"),
        "the held back name is shown"
    );
    sx.assert_the_tool_never_ran();
}

#[tokio::test]
async fn the_record_s_log_line_holds_counts_only() {
    let logs = common::logs::logs();
    let harness = Arc::new(FakeHarness::scripted(vec![completes()]));
    let sx = Sx::with(harness.clone(), four_ways()).await;
    let agent = quoted_turn(&sx, &harness).await;

    let lines = logs.lines_with(&["sandbox record kept", &agent.id.to_string()]);
    assert_eq!(lines.len(), 1, "{lines:?}");
    let line = &lines[0];
    for wanted in ["strands_box", "read", "entries=3", "denied=0"] {
        assert!(line.contains(wanted), "{wanted} not in {line}");
    }
    for never in [
        "~/",
        "[GH_TOKEN]",
        "api.github.com",
        "NPM_TOKEN",
        "/path/to",
    ] {
        assert!(!line.contains(never), "{never} in {line}");
    }
    sx.assert_the_tool_never_ran();
}

/// A turn that reports another sign-in (a key from the variable) and ends.
fn completes_on_a_key() -> Vec<HarnessEvent> {
    let mut events = vec![HarnessEvent::SignIn(SignInReading::KeySource(
        KeySource::AnthropicApiKey,
    ))];
    events.extend(completes());
    events
}

/// How many turns have told the agents' source what they read.
fn turns_noted(sx: &Sx) -> usize {
    *sx.env.noted.lock().unwrap_or_else(PoisonError::into_inner)
}

#[tokio::test]
async fn a_sandboxed_turn_s_sign_in_readings_are_not_noted_as_a_host_turn_s() {
    let harness = Arc::new(FakeHarness::scripted(vec![
        completes_on_a_key(),
        completes_on_a_key(),
    ]));
    let sx = Sx::new(harness).await;
    // A host agent's turn tells the source what it read (the control: these
    // events do reach it).
    let host = sx
        .svc
        .create_agent_with_sandbox(sx.plain.id, None, None, None, None)
        .await
        .unwrap_or_else(|e| panic!("the folder agent was refused: {e}"));
    let mut rx = live(&sx);
    let sent = sx.svc.send_message(host.id, "go".into()).await;
    assert!(sent.is_ok(), "the host message was refused");
    assert_eq!(turn_end(&mut rx, host.id).await, AgentState::Done);
    assert_eq!(turns_noted(&sx), 1);
    // A sandboxed agent's turn does not: what it read is the sandbox's, and
    // must not hold the host's agents.
    let agent = sx.strands_agent().await;
    let sent = sx.svc.send_message(agent.id, "go".into()).await;
    assert!(sent.is_ok(), "the sandboxed message was refused");
    assert_eq!(turn_end(&mut rx, agent.id).await, AgentState::Done);
    assert_eq!(turns_noted(&sx), 1);
    sx.assert_the_tool_never_ran();
}

/// A turn that reports `source` as where its key came from, and ends.
fn completes_under(source: KeySource) -> Vec<HarnessEvent> {
    let mut events = vec![HarnessEvent::SignIn(SignInReading::KeySource(source))];
    events.extend(completes());
    events
}

/// Sends `text` to `id` in `mode` and waits for the turn's end.
async fn say_as(sx: &Sx, id: AgentId, text: &str, mode: TurnMode) -> AgentState {
    let mut rx = live(sx);
    let sent = sx.svc.send_message_as(id, text.into(), mode).await;
    assert!(sent.is_ok(), "the message was refused");
    turn_end(&mut rx, id).await
}

/// How many key-source notices `id`'s chat holds.
async fn notices(sx: &Sx, id: AgentId) -> usize {
    sx.store
        .list_messages(id, 0, 100)
        .await
        .unwrap_or_else(|e| panic!("could not read the messages: {e}"))
        .iter()
        .filter(|m| m.text == KEY_SOURCE_NOTICE)
        .count()
}

#[tokio::test]
async fn a_sandboxed_ask_turn_under_another_key_source_says_nothing() {
    let harness = Arc::new(FakeHarness::scripted(vec![
        completes_under(KeySource::ApiKeyHelper),
        completes_under(KeySource::None),
        completes_under(KeySource::ApiKeyHelper),
        completes_under(KeySource::None),
    ]));
    let setup = SxSetup {
        manifest: DOCKER_SANDBOXES_MANIFEST.to_owned(),
        kind: SandboxKind::DockerSandboxes,
        ..SxSetup::default()
    };
    let sx = Sx::with(harness, setup).await;
    // The control: a host agent's Ask turn under another source than its
    // Agent turn's says so.
    let host = sx
        .svc
        .create_agent_with_sandbox(sx.plain.id, None, None, None, None)
        .await
        .unwrap_or_else(|e| panic!("the folder agent was refused: {e}"));
    for mode in [TurnMode::Agent, TurnMode::Ask] {
        assert_eq!(say_as(&sx, host.id, "go", mode).await, AgentState::Done);
    }
    assert_eq!(notices(&sx, host.id).await, 1, "the host agent's notice");
    // A sandboxed agent's does not: both its turns signed in inside its
    // sandbox, where the person's own settings are not.
    let agent = sx
        .create_folder_agent()
        .await
        .unwrap_or_else(|e| panic!("the sandboxed agent was refused: {e}"));
    for mode in [TurnMode::Agent, TurnMode::Ask] {
        assert_eq!(say_as(&sx, agent.id, "go", mode).await, AgentState::Done);
    }
    assert_eq!(
        notices(&sx, agent.id).await,
        0,
        "a sandboxed turn said the key-source notice"
    );
    sx.assert_the_tool_never_ran();
}

/// The program began, then was refused, then the run failed.
fn refused_then_fails() -> Vec<HarnessEvent> {
    vec![
        HarnessEvent::AssistantText {
            text: "working".into(),
        },
        HarnessEvent::Refusal(Refusal::AuthenticationFailed),
        fails().remove(0),
    ]
}

fn limited_then_fails() -> Vec<HarnessEvent> {
    let reading = RateLimitReading {
        status: PlanStatus::Rejected,
        window: "five_hour".into(),
        resets_at: None,
        utilization: None,
    };
    vec![HarnessEvent::RateLimit(reading), fails().remove(0)]
}

#[tokio::test]
async fn a_refused_sandboxed_turn_holds_nothing_and_its_usage_limit_holds() {
    let harness = Arc::new(FakeHarness::scripted(vec![
        refused_then_fails(),
        limited_then_fails(),
    ]));
    let setup = SxSetup {
        holds: true,
        ..SxSetup::default()
    };
    let sx = Sx::with(harness, setup).await;
    let agent = sx.strands_agent().await;
    let mut rx = live(&sx);
    assert!(sx.svc.send_message(agent.id, "go".into()).await.is_ok());
    assert_eq!(turn_end(&mut rx, agent.id).await, AgentState::Dead);
    assert!(
        sx.hold_of(AgentProgram::ClaudeCode).await.is_none(),
        "a refusal inside a sandbox held the host's agents"
    );
    assert!(sx.svc.send_message(agent.id, "again".into()).await.is_ok());
    assert_eq!(turn_end(&mut rx, agent.id).await, AgentState::Dead);
    assert!(
        sx.hold_of(AgentProgram::ClaudeCode).await.is_some(),
        "the account's usage limit did not hold"
    );
    sx.assert_the_tool_never_ran();
}

#[tokio::test]
async fn a_sign_in_the_tool_does_not_carry_is_refused_with_its_own_sentence() {
    let setup = SxSetup {
        env: env_of(&[("ANTHROPIC_AUTH_TOKEN", "auth-5ecret")]),
        ..SxSetup::default()
    };
    let sx = Sx::with(a_harness(), setup).await;
    let (status, code, sentence) = refusal_of(sx.make(Some(SandboxChoice::StrandsBox)).await);
    assert_eq!(
        (status, code.as_str()),
        (409, "sandbox_sign_in_needs_variable")
    );
    assert_eq!(sentence, sign_in_not_carried(SandboxKind::StrandsBox));
    no_agent_row(&sx).await;
    sx.assert_the_tool_never_ran();
}

#[tokio::test]
async fn a_turn_whose_sign_in_the_tool_does_not_carry_is_refused_with_its_own_sentence() {
    let harness = Arc::new(FakeHarness::scripted(vec![completes()]));
    let sx = Sx::new(harness.clone()).await;
    let agent = sx.strands_agent().await;
    // The agent was made with a key; the key is replaced by a variable the
    // tool does not carry.
    sx.set_env(env_of(&[("ANTHROPIC_AUTH_TOKEN", "auth-5ecret")]));
    let refusal = assert_refused_and_nothing_ran(&sx, &harness, agent.id).await;
    assert_eq!(refusal.code.code(), "sandbox_sign_in_needs_variable");
    assert_eq!(
        refusal.sentence,
        sign_in_not_carried(SandboxKind::StrandsBox)
    );
    assert!(
        !sx.fake.calls().contains(&FakeCall::BeforeTurn(agent.id)),
        "the tool was asked to start a turn it could not sign in"
    );
    sx.assert_the_tool_never_ran();
}

#[tokio::test]
async fn a_sandboxed_turn_whose_tool_is_gone_leaves_the_program_s_check_alone() {
    let sx = Sx::new(a_harness()).await;
    let agent = sx.strands_agent().await;
    let tasks = TaskScope::new();
    let harness = Programs::new(sx.programs.clone(), tasks.clone());
    // A run whose tool file is not there: the spawn is NotFound.
    let request = sx.request_with_gone_tool(&agent);
    let started = harness.run_turn(request).await;
    assert!(
        matches!(&started, Err(HarnessError::Spawn(e)) if e.kind() == std::io::ErrorKind::NotFound)
    );
    assert_eq!(
        tasks.active_count(),
        0,
        "a missing tool file started a check of Claude Code"
    );
    sx.assert_the_tool_never_ran();
}

#[tokio::test]
async fn two_boxed_worktree_agents_get_branches_in_folders_of_their_own() {
    let sx = Sx::new(a_harness()).await;
    sx.fake.with_branch_folder();
    let (one, two) = (sx.strands_agent().await, sx.strands_agent().await);
    let (_, branches) = sx.left_of(&sx.git);
    for agent in [&one, &two] {
        let h = &agent.id.0.simple().to_string()[..8];
        let branch = agent
            .branch
            .as_deref()
            .unwrap_or_else(|| panic!("a worktree agent has a branch"));
        assert!(branch.starts_with(&format!("agent/{h}/")), "{branch}");
        assert!(
            branches.iter().any(|b| b == branch),
            "the repository has no branch {branch}: {branches:?}"
        );
    }
    // An agent with no sandbox keeps today's name.
    let host = sx
        .make(Some(SandboxChoice::None))
        .await
        .unwrap_or_else(|e| panic!("the host agent was refused: {e}"));
    let h = &host.id.0.simple().to_string()[..8];
    assert!(host
        .branch
        .as_deref()
        .is_some_and(|b| b.starts_with("agent/") && b.ends_with(&format!("-{h}"))));
}

#[tokio::test]
async fn a_creation_that_fails_after_prepare_removes_the_sandbox_and_the_worktree() {
    let sx = Sx::new(a_harness()).await;
    let gate = Arc::new(Notify::new());
    sx.fake.holding_prepare(Arc::clone(&gate));
    let (svc, repo) = (sx.svc.clone(), sx.git.id);
    let making = tokio::spawn(async move {
        svc.create_agent_with_sandbox(repo, None, None, None, Some(SandboxChoice::StrandsBox))
            .await
    });
    sx.until_prepared(1).await;
    // The creation lock is free while the tool prepares: the repository can
    // lose source control.
    let switched = tokio::time::timeout(WAIT, sx.svc.set_source_control(sx.git.id, false)).await;
    match switched {
        Ok(Ok(_)) => {}
        Ok(Err(e)) => panic!("the switch was refused: {e}"),
        Err(_) => panic!("the switch waited on the creation lock while the tool prepared"),
    }
    gate.notify_one();
    let made = making
        .await
        .unwrap_or_else(|e| panic!("the making's task failed: {e}"));
    assert!(
        matches!(made, Err(ServiceError::NeedsSourceControl)),
        "{made:?}"
    );
    let removed = sx
        .fake
        .calls()
        .into_iter()
        .filter(|c| matches!(c, FakeCall::Remove { discard: true, .. }))
        .count();
    assert_eq!(
        removed, 1,
        "the tool was not asked to remove what it prepared"
    );
    no_agent_row(&sx).await;
    assert!(
        !sx.fake.prepared()[0].folder.exists(),
        "the worktree was not taken back"
    );
}

#[tokio::test]
async fn a_second_agent_is_made_while_the_first_is_prepared_and_takes_another_name() {
    let sx = Sx::new(a_harness()).await;
    let gate = Arc::new(Notify::new());
    sx.fake.holding_prepare(Arc::clone(&gate));
    let (svc, repo) = (sx.svc.clone(), sx.git.id);
    let first = tokio::spawn(async move {
        svc.create_agent_with_sandbox(repo, None, None, None, Some(SandboxChoice::StrandsBox))
            .await
    });
    sx.until_prepared(1).await;
    let held = sx.fake.prepared()[0].id;
    // The lock is free and the first agent's name is held: the second is made
    // now and cannot take the same name or colour.
    let second = tokio::time::timeout(WAIT, sx.make(Some(SandboxChoice::StrandsBox))).await;
    let second = match second {
        Ok(made) => made.unwrap_or_else(|e| panic!("the second agent was refused: {e}")),
        Err(_) => panic!("the second agent waited on the first one's set-up"),
    };
    assert_ne!(second.id, held);
    gate.notify_one();
    let first = first
        .await
        .unwrap_or_else(|e| panic!("the making's task failed: {e}"))
        .unwrap_or_else(|e| panic!("the first agent was refused: {e}"));
    assert_eq!(first.id, held);
    assert_ne!(first.name, second.name);
    assert_ne!(first.color, second.color);
    let rows = sx
        .store
        .list_agents(false)
        .await
        .unwrap_or_else(|e| panic!("no rows: {e}"));
    assert_eq!(rows.len(), 2);
}

#[tokio::test]
async fn prepare_is_given_what_the_agent_was_made_with() {
    let sx = Sx::new(a_harness()).await;
    sx.strands_agent().await;
    let made = sx.fake.prepared()[0]
        .made_with
        .clone()
        .unwrap_or_else(|| panic!("prepare had no made_with"));
    assert!(
        made.program_file
            .as_deref()
            .is_some_and(|file| file.ends_with("bin/claude")),
        "{:?}",
        made.program_file
    );
    assert_eq!(made.program_version, Some(semver::Version::new(2, 1, 332)));
    assert_eq!(made.tools, BoxSettings::default().tools);
    assert_eq!(made.sign_in, ["ANTHROPIC_API_KEY"]);
}

#[tokio::test]
async fn what_an_agent_was_made_with_is_not_kept_for_a_turn_or_its_close() {
    let sx = Sx::new(a_harness()).await;
    let agent = sx.strands_agent().await;
    let mut rx = live(&sx);
    let sent = sx.svc.send_message(agent.id, "go".into()).await;
    assert!(sent.is_ok(), "the message was refused");
    turn_end(&mut rx, agent.id).await;
    sx.svc
        .close_agent(agent.id)
        .await
        .unwrap_or_else(|e| panic!("the close was refused: {e}"));
    assert_eq!(
        sx.fake.made_with_given(),
        [("before_turn", false), ("remove", false)]
    );
}

#[tokio::test]
async fn a_program_that_cannot_run_is_refused_as_unavailable_before_the_tool_prepares() {
    let sx = Sx::new(a_harness()).await;
    let turned = sx.plugins.set_enabled("claude-code", false).await;
    assert!(turned.is_ok(), "the program's plugin was not turned off");
    let made = sx
        .svc
        .create_agent_with(sx.git.id, strands_options(None))
        .await;
    assert!(
        matches!(made, Err(ServiceError::ProgramUnavailable(_))),
        "{made:?}"
    );
    assert!(sx.fake.prepared().is_empty(), "the tool prepared an agent");
    no_agent_row(&sx).await;
}

#[tokio::test]
async fn a_sandboxed_making_waiting_for_its_repository_is_refused_when_the_daemon_stops() {
    let sx = Sx::new(a_harness()).await;
    let held = sx.repo_coord.git_locks().lock(&sx.git.path).await;
    let (svc, repo) = (sx.svc.clone(), sx.git.id);
    let making = tokio::spawn(async move {
        svc.create_agent_with_sandbox(repo, None, None, None, Some(SandboxChoice::StrandsBox))
            .await
    });
    let_others_run_many().await;
    assert!(
        sx.fake.prepared().is_empty(),
        "the making went past its repository's lock"
    );
    sx.tasks.cancel();
    let answer = tokio::time::timeout(WAIT, making)
        .await
        .unwrap_or_else(|_| panic!("the making did not answer when the daemon stopped"))
        .unwrap_or_else(|e| panic!("the making's task failed: {e}"));
    assert_eq!(
        refusal_of(answer),
        (
            409,
            "sandbox_unavailable".to_owned(),
            "The daemon is stopping.".to_owned()
        )
    );
    assert!(sx.fake.prepared().is_empty(), "the tool prepared an agent");
    let (worktrees, branches) = sx.left_of(&sx.git);
    assert!(worktrees.is_empty(), "worktrees were left: {worktrees:?}");
    assert_eq!(branches, ["main"], "a branch was left");
    no_agent_row(&sx).await;
    drop(held);
    sx.assert_the_tool_never_ran();
}

#[tokio::test]
async fn a_dropped_creation_request_still_ends_with_its_row() {
    let sx = Sx::new(a_harness()).await;
    let gate = Arc::new(Notify::new());
    sx.fake.holding_prepare(Arc::clone(&gate));
    let (svc, repo) = (sx.svc.clone(), sx.git.id);
    let request = tokio::spawn(async move {
        svc.create_agent_with_sandbox(repo, None, None, None, Some(SandboxChoice::StrandsBox))
            .await
    });
    sx.until_prepared(1).await;
    request.abort();
    gate.notify_one();
    sx.until_rows(1).await;
    let prepared = sx.fake.prepared()[0].id;
    let rows = sx
        .store
        .list_agents(false)
        .await
        .unwrap_or_else(|e| panic!("no rows: {e}"));
    assert_eq!(rows.iter().map(|a| a.id).collect::<Vec<_>>(), [prepared]);
}

/// Options for a Strands Box agent.
fn strands_options(branch: Option<String>) -> CreateAgentOptions {
    CreateAgentOptions {
        branch,
        sandbox: Some(SandboxKind::StrandsBox),
        ..CreateAgentOptions::default()
    }
}

/// Makes an agent of `repo` from `opts` with the tool's set-up held, runs
/// `meanwhile` while the tool prepares it, then lets the set-up end and gives
/// the making's answer.
async fn made_while_prepared<F: std::future::Future<Output = ()>>(
    sx: &Sx,
    repo: RepoId,
    opts: CreateAgentOptions,
    meanwhile: F,
) -> Result<Agent, ServiceError> {
    let gate = Arc::new(Notify::new());
    sx.fake.holding_prepare(Arc::clone(&gate));
    let svc = sx.svc.clone();
    let making = tokio::spawn(async move { svc.create_agent_with(repo, opts).await });
    sx.until_prepared(1).await;
    meanwhile.await;
    gate.notify_one();
    making
        .await
        .unwrap_or_else(|e| panic!("the making's task failed: {e}"))
}

/// The tool was asked once to remove what it prepared, and no row is kept.
async fn assert_removed_once_and_no_row(sx: &Sx) {
    let removed = sx
        .fake
        .calls()
        .into_iter()
        .filter(|c| matches!(c, FakeCall::Remove { discard: true, .. }))
        .count();
    assert_eq!(
        removed, 1,
        "the tool was not asked to remove what it prepared"
    );
    no_agent_row(sx).await;
}

#[tokio::test]
async fn a_folder_agent_whose_repository_gained_source_control_is_refused_and_its_sandbox_removed()
{
    let sx = Sx::new(a_harness()).await;
    let plain = sx.plain.clone();
    let gains = async {
        common::init_repo(&plain.path);
        let on = tokio::time::timeout(WAIT, sx.svc.set_source_control(plain.id, true)).await;
        match on {
            Ok(Ok(_)) => {}
            Ok(Err(e)) => panic!("source control was refused: {e}"),
            Err(_) => panic!("the switch waited on the creation lock while the tool prepared"),
        }
    };
    let made = made_while_prepared(&sx, plain.id, strands_options(None), gains).await;
    assert!(
        matches!(made, Err(ServiceError::InvalidIsolation)),
        "{made:?}"
    );
    assert_removed_once_and_no_row(&sx).await;
    let (worktrees, _) = sx.left_of(&plain);
    assert!(worktrees.is_empty(), "worktrees were left: {worktrees:?}");
}

#[tokio::test]
async fn an_agent_whose_repository_was_removed_while_it_was_prepared_is_refused_and_taken_back() {
    let sx = Sx::on_file(a_harness()).await;
    sx.fake.with_branch_folder();
    let made = made_while_prepared(
        &sx,
        sx.git.id,
        strands_options(None),
        sx.forget_the_repository(),
    )
    .await;
    assert!(matches!(made, Err(ServiceError::RepoNotFound)), "{made:?}");
    assert_removed_once_and_no_row(&sx).await;
    assert!(
        !sx.fake.prepared()[0].folder.exists(),
        "the worktree was not taken back"
    );
    let (_, branches) = sx.left_of(&sx.git);
    assert_eq!(branches, ["main"], "the agent's branch was left");
}

#[tokio::test]
async fn a_chosen_branch_too_long_once_boxed_is_refused_before_git_runs() {
    let sx = Sx::new(a_harness()).await;
    sx.fake.with_branch_folder();
    // 1017 bytes as chosen, 9 more with the agent's folder: past the limit.
    let chosen = format!("agent/{}xx", vec!["x".repeat(100); 10].join("/"));
    assert!(chosen.len() <= smithagents_core::agent::MAX_BRANCH_BYTES);
    let made = sx
        .svc
        .create_agent_with(sx.git.id, strands_options(Some(chosen)))
        .await;
    assert!(matches!(made, Err(ServiceError::InvalidBranch)), "{made:?}");
    assert!(sx.fake.prepared().is_empty(), "the tool prepared an agent");
    let (worktrees, branches) = sx.left_of(&sx.git);
    assert!(worktrees.is_empty(), "worktrees were left: {worktrees:?}");
    assert_eq!(branches, ["main"], "a branch was made");
    no_agent_row(&sx).await;
}

const GIT_FOLDER_SENTENCE: &str = "This folder holds, or lies inside, a folder the git of a repository registered with source control runs from (its git folder, its hooks folder or its own folder), which an agent in a sandbox could change. Choose another folder, or choose no sandbox.";

/// A repository's folder registered as a plain folder, with its own `.git`.
async fn register_plain_with_git(sx: &Sx) -> Repo {
    let dir = sx._tmp.path().join("p");
    common::init_repo(&dir);
    sx.svc
        .add_repo(&dir, AddSourceControl::None)
        .await
        .unwrap_or_else(|e| panic!("could not add the folder: {e}"))
}

/// A linked worktree of the folder `of`, placed elsewhere and registered with
/// source control.
async fn register_linked_worktree(sx: &Sx, of: &Repo) -> Repo {
    let linked = sx._tmp.path().join("w");
    common::git(
        &of.path,
        &["worktree", "add", "-b", "linked", &linked.to_string_lossy()],
    );
    sx.svc
        .add_repo(&linked, AddSourceControl::Git)
        .await
        .unwrap_or_else(|e| panic!("could not add the worktree: {e}"))
}

async fn sandboxed_folder_agent(sx: &Sx, repo: &Repo) -> Result<Agent, ServiceError> {
    sx.svc
        .create_agent_with_sandbox(repo.id, None, None, None, Some(SandboxChoice::StrandsBox))
        .await
}

#[tokio::test]
async fn a_sandboxed_folder_agent_over_a_registered_git_folder_is_refused_and_nothing_is_made() {
    let sx = Sx::new(a_harness()).await;
    let plain = register_plain_with_git(&sx).await;
    let _linked = register_linked_worktree(&sx, &plain).await;

    let result = sandboxed_folder_agent(&sx, &plain).await;
    assert_eq!(
        refusal_of(result),
        (
            409,
            "sandbox_folder_refused".to_owned(),
            GIT_FOLDER_SENTENCE.to_owned()
        )
    );
    assert!(sx.fake.prepared().is_empty(), "the tool was set up");
    no_agent_row(&sx).await;
    sx.assert_the_tool_never_ran();
}

const GIT_FOLDER_OPEN_SENTENCE: &str = "An agent in a sandbox works in a folder that holds, or lies inside, a folder this repository's git runs from (its git folder, its hooks folder or its own folder). Close that agent before making an agent here.";

#[tokio::test]
async fn a_worktree_agent_is_refused_while_a_sandboxed_folder_agent_holds_its_git_folder() {
    let sx = Sx::new(a_harness()).await;
    let plain = register_plain_with_git(&sx).await;
    // The folder agent is made before the second registration, as the other
    // order of the double registration.
    let folder = sandboxed_folder_agent(&sx, &plain)
        .await
        .unwrap_or_else(|e| panic!("the folder agent was refused: {e}"));
    // Registration now refuses this while the folder agent is open, so the
    // row is saved directly.
    let path = sx._tmp.path().join("w");
    common::git(
        &plain.path,
        &["worktree", "add", "-b", "linked", &path.to_string_lossy()],
    );
    let path = std::fs::canonicalize(&path).unwrap_or(path);
    let linked = insert_git_row(&sx, path).await;
    let (before, branches_before) = sx.left_of(&linked);
    let prepared = sx.fake.prepared().len();

    for asked in [Some(SandboxChoice::None), Some(SandboxChoice::StrandsBox)] {
        let result = sx
            .svc
            .create_agent_with_sandbox(linked.id, None, None, None, asked)
            .await;
        assert_eq!(
            refusal_of(result),
            (
                409,
                "sandbox_folder_refused".to_owned(),
                GIT_FOLDER_OPEN_SENTENCE.to_owned()
            )
        );
    }
    assert_eq!(sx.fake.prepared().len(), prepared, "the tool was set up");
    assert_eq!(sx.left_of(&linked), (before, branches_before));
    let rows = sx.store.list_agents(false).await.unwrap_or_default();
    assert_eq!(rows.len(), 1, "an agent row was made");

    sx.svc
        .close_agent(folder.id)
        .await
        .unwrap_or_else(|e| panic!("the folder agent was not closed: {e}"));
    let made = sx
        .svc
        .create_agent_with_sandbox(linked.id, None, None, None, Some(SandboxChoice::None))
        .await
        .unwrap_or_else(|e| panic!("the worktree agent was refused: {e}"));
    assert_eq!(made.isolation, Isolation::Worktree);
    sx.assert_the_tool_never_ran();
}

const COULD_NOT_CHECK_SENTENCE: &str = "A repository registered with source control could not be read. Check that its folder is there, or turn its source control off.";

const ADDING_SENTENCE: &str = "An agent in a sandbox works in a folder that holds, or lies inside, a folder this repository's git runs from (its git folder, its hooks folder or its own folder). Close that agent before adding the repository with source control.";

const SWITCHING_SENTENCE: &str = "An agent in a sandbox works in a folder that holds, or lies inside, a folder this repository's git runs from (its git folder, its hooks folder or its own folder). Close that agent before turning source control on.";

fn folder_refused(sentence: &str) -> (u16, String, String) {
    (
        409,
        "sandbox_folder_refused".to_owned(),
        sentence.to_owned(),
    )
}

/// A row for a repository with source control, made without registration's
/// own checks.
async fn insert_git_row(sx: &Sx, path: PathBuf) -> Repo {
    let repo = Repo {
        id: RepoId::new(),
        path,
        source_control: Some(smithagents_core::agent::SourceControl::Git {
            default_branch: "main".to_owned(),
        }),
        created_at: Utc::now(),
    };
    sx.store
        .insert_repo(&repo)
        .await
        .unwrap_or_else(|e| panic!("could not save the row: {e}"));
    repo
}

#[tokio::test]
async fn a_sandboxed_folder_agent_is_refused_over_a_registered_repository_s_own_path() {
    let sx = Sx::new(a_harness()).await;
    let plain = register_plain_with_git(&sx).await;
    // A worktree of another repository, placed inside the folder: its git
    // folder is elsewhere, so only its own path lies inside the folder.
    let other = sx._tmp.path().join("q");
    common::init_repo(&other);
    let inside = plain.path.join("inside");
    common::git(
        &other,
        &["worktree", "add", "-b", "inside", &inside.to_string_lossy()],
    );
    insert_git_row(&sx, inside).await;

    let result = sandboxed_folder_agent(&sx, &plain).await;
    assert_eq!(refusal_of(result), folder_refused(GIT_FOLDER_SENTENCE));
    assert!(sx.fake.prepared().is_empty(), "the tool was set up");
    no_agent_row(&sx).await;
}

#[tokio::test]
async fn a_repository_whose_git_folder_cannot_be_read_refuses_a_sandboxed_folder_agent() {
    let sx = Sx::new(a_harness()).await;
    insert_git_row(&sx, a_broken_repository(&sx)).await;

    let result = sandboxed_folder_agent(&sx, &sx.plain).await;
    assert_eq!(refusal_of(result), folder_refused(COULD_NOT_CHECK_SENTENCE));
    assert!(sx.fake.prepared().is_empty(), "the tool was set up");
    no_agent_row(&sx).await;
}

/// A folder whose `.git` file names a folder that is not there: git cannot
/// read it wherever the test's folder lies.
fn a_broken_repository(sx: &Sx) -> PathBuf {
    let broken = sx._tmp.path().join("broken");
    std::fs::create_dir_all(&broken).unwrap_or_else(|e| panic!("no folder: {e}"));
    let gone = sx._tmp.path().join("gone");
    std::fs::write(broken.join(".git"), format!("gitdir: {}\n", gone.display()))
        .unwrap_or_else(|e| panic!("no .git file: {e}"));
    broken
}

#[tokio::test]
async fn a_registration_whose_folder_is_gone_is_skipped() {
    let sx = Sx::new(a_harness()).await;
    insert_git_row(&sx, sx._tmp.path().join("moved-away")).await;
    let made = sandboxed_folder_agent(&sx, &sx.plain)
        .await
        .unwrap_or_else(|e| panic!("the folder agent was refused: {e}"));
    assert_eq!(made.isolation, Isolation::Folder);
}

#[tokio::test]
async fn a_creation_asks_nothing_of_git_while_no_sandboxed_folder_agent_is_open() {
    let sx = Sx::new(a_harness()).await;
    let broken = insert_git_row(&sx, a_broken_repository(&sx)).await;
    // No sandboxed folder agent is open: the check asks nothing of git, and
    // git's own failure is the answer.
    let none_open = sx
        .svc
        .create_agent_with_sandbox(broken.id, None, None, None, Some(SandboxChoice::None))
        .await;
    assert!(
        !matches!(&none_open, Err(ServiceError::Sandbox(_))),
        "{none_open:?}"
    );
    let folder = sandboxed_folder_agent(&sx, &sx.plain).await;
    // The broken repository makes a folder agent refuse too.
    assert_eq!(refusal_of(folder), folder_refused(COULD_NOT_CHECK_SENTENCE));
}

#[tokio::test]
async fn an_unreadable_repository_refuses_a_worktree_agent_while_a_folder_agent_is_open() {
    let sx = Sx::new(a_harness()).await;
    let folder = sandboxed_folder_agent(&sx, &sx.plain)
        .await
        .unwrap_or_else(|e| panic!("the folder agent was refused: {e}"));
    let broken = insert_git_row(&sx, a_broken_repository(&sx)).await;
    let result = sx
        .svc
        .create_agent_with_sandbox(broken.id, None, None, None, Some(SandboxChoice::None))
        .await;
    assert_eq!(refusal_of(result), folder_refused(COULD_NOT_CHECK_SENTENCE));
    assert_eq!(
        sx.store.list_agents(false).await.unwrap_or_default().len(),
        1
    );
    drop(folder);
}

#[tokio::test]
async fn a_hooks_folder_inside_the_folder_refuses_a_sandboxed_folder_agent() {
    let sx = Sx::new(a_harness()).await;
    // The repository's configuration sends its hooks into the plain folder.
    let hooks = sx.plain.path.join("hooks");
    std::fs::create_dir_all(&hooks).unwrap_or_else(|e| panic!("no hooks folder: {e}"));
    common::git(
        &sx.git.path,
        &["config", "core.hooksPath", &hooks.to_string_lossy()],
    );
    let result = sandboxed_folder_agent(&sx, &sx.plain).await;
    assert_eq!(refusal_of(result), folder_refused(GIT_FOLDER_SENTENCE));
    assert!(sx.fake.prepared().is_empty(), "the tool was set up");
    no_agent_row(&sx).await;
}

/// Points a linked worktree's `commondir` (a file in the git folder the
/// folder agent can write) at `to`.
fn steer_commondir(of: &Repo, linked_name: &str, to: &std::path::Path) {
    let file = of
        .path
        .join(".git")
        .join("worktrees")
        .join(linked_name)
        .join("commondir");
    std::fs::write(&file, format!("{}\n", to.display()))
        .unwrap_or_else(|e| panic!("could not steer commondir: {e}"));
}

/// Another repository with the branch `linked`, so a worktree steered to its
/// `.git` still has a branch to read.
fn another_repository(sx: &Sx) -> PathBuf {
    let other = sx._tmp.path().join("q");
    common::init_repo(&other);
    common::git(&other, &["branch", "linked"]);
    other
}

/// A new repository whose `core.hooksPath` is `hooks`, not yet registered.
fn a_repository_with_hooks_at(sx: &Sx, hooks: &std::path::Path) -> PathBuf {
    let repo = sx._tmp.path().join("rr");
    common::init_repo(&repo);
    common::git(
        &repo,
        &["config", "core.hooksPath", &hooks.to_string_lossy()],
    );
    repo
}

async fn added_with_git(sx: &Sx, repo: &std::path::Path) -> Result<Repo, ServiceError> {
    sx.svc.add_repo(repo, AddSourceControl::Git).await
}

fn assert_adding_refused(added: Result<Repo, ServiceError>) {
    match added {
        Err(ServiceError::Sandbox(SandboxRefusal { code, sentence })) => {
            assert_eq!(code, SandboxCode::FolderRefused);
            assert_eq!(sentence, ADDING_SENTENCE);
        }
        other => panic!("the repository was added: {other:?}"),
    }
}

#[cfg(unix)]
#[tokio::test]
async fn a_hooks_folder_made_a_link_by_the_agent_does_not_hide_it() {
    use std::os::unix::fs::symlink;
    let sx = Sx::new(a_harness()).await;
    let folder = sandboxed_folder_agent(&sx, &sx.plain)
        .await
        .unwrap_or_else(|e| panic!("the folder agent was refused: {e}"));
    let elsewhere = sx._tmp.path().join("elsewhere");
    std::fs::create_dir_all(&elsewhere).unwrap_or_else(|e| panic!("no folder: {e}"));
    // The hooks folder the configuration names is a link the agent made.
    let hooks = sx.plain.path.join("hooks");
    symlink(&elsewhere, &hooks).unwrap_or_else(|e| panic!("no link: {e}"));
    let repo = a_repository_with_hooks_at(&sx, &hooks);
    assert_adding_refused(added_with_git(&sx, &repo).await);
    drop(folder);
}

#[cfg(unix)]
#[tokio::test]
async fn a_link_outside_the_folder_to_a_hooks_link_inside_it_does_not_hide_it() {
    use std::os::unix::fs::symlink;
    let sx = Sx::new(a_harness()).await;
    let folder = sandboxed_folder_agent(&sx, &sx.plain)
        .await
        .unwrap_or_else(|e| panic!("the folder agent was refused: {e}"));
    let elsewhere = sx._tmp.path().join("elsewhere");
    std::fs::create_dir_all(&elsewhere).unwrap_or_else(|e| panic!("no folder: {e}"));
    let inside = sx.plain.path.join("hooks");
    symlink(&elsewhere, &inside).unwrap_or_else(|e| panic!("no link: {e}"));
    // A middle hop: a person's link to the folder's own link.
    let hop = sx._tmp.path().join("hop");
    symlink(&inside, &hop).unwrap_or_else(|e| panic!("no link: {e}"));
    let repo = a_repository_with_hooks_at(&sx, &hop);
    assert_adding_refused(added_with_git(&sx, &repo).await);
    drop(folder);
}

#[cfg(unix)]
#[tokio::test]
async fn a_hooks_path_through_a_link_to_an_ancestor_that_ends_beside_the_folder_is_accepted() {
    use std::os::unix::fs::symlink;
    let sx = Sx::new(a_harness()).await;
    let folder = sandboxed_folder_agent(&sx, &sx.plain)
        .await
        .unwrap_or_else(|e| panic!("the folder agent was refused: {e}"));
    let tmp = std::fs::canonicalize(sx._tmp.path()).unwrap_or_else(|e| panic!("no path: {e}"));
    // The link goes to an ancestor of the folder; the hooks end beside it.
    let up = tmp.join("up");
    symlink(&tmp, &up).unwrap_or_else(|e| panic!("no link: {e}"));
    let repo = a_repository_with_hooks_at(&sx, &up.join("hooks-beside"));
    let added = added_with_git(&sx, &repo).await;
    assert!(added.is_ok(), "{added:?}");
    drop(folder);
}

/// Moves the entry of linked worktree `w` of `plain` out of the folder, names
/// another repository's `.git` as its `commondir`, and leaves a link where
/// the entry was: only the name in `w`'s `.git` file still lies in the folder.
#[cfg(unix)]
fn steer_by_link(sx: &Sx, plain: &Repo) {
    let entry = plain.path.join(".git").join("worktrees").join("w");
    let moved = sx._tmp.path().join("moved-w");
    std::fs::rename(&entry, &moved).unwrap_or_else(|e| panic!("could not move: {e}"));
    let other = another_repository(sx);
    let moved_common = moved.join("commondir");
    std::fs::write(&moved_common, format!("{}\n", other.join(".git").display()))
        .unwrap_or_else(|e| panic!("could not write: {e}"));
    std::os::unix::fs::symlink(&moved, &entry).unwrap_or_else(|e| panic!("no link: {e}"));
}

#[cfg(unix)]
fn make_linked(sx: &Sx, plain: &Repo) -> PathBuf {
    let linked = sx._tmp.path().join("w");
    common::git(
        &plain.path,
        &["worktree", "add", "-b", "linked", &linked.to_string_lossy()],
    );
    linked
}

#[cfg(unix)]
#[tokio::test]
async fn a_git_folder_moved_behind_a_link_is_still_named_by_the_git_file_at_a_registration() {
    let sx = Sx::new(a_harness()).await;
    let plain = register_plain_with_git(&sx).await;
    let folder = sandboxed_folder_agent(&sx, &plain)
        .await
        .unwrap_or_else(|e| panic!("the folder agent was refused: {e}"));
    let linked = make_linked(&sx, &plain);
    steer_by_link(&sx, &plain);
    assert_adding_refused(added_with_git(&sx, &linked).await);
    drop(folder);
}

#[cfg(unix)]
#[tokio::test]
async fn a_git_folder_moved_behind_a_link_is_still_named_by_the_git_file_at_a_switch() {
    let sx = Sx::new(a_harness()).await;
    let plain = register_plain_with_git(&sx).await;
    let linked = make_linked(&sx, &plain);
    let as_plain = sx
        .svc
        .add_repo(&linked, AddSourceControl::None)
        .await
        .unwrap_or_else(|e| panic!("could not add the folder: {e}"));
    let folder = sandboxed_folder_agent(&sx, &plain)
        .await
        .unwrap_or_else(|e| panic!("the folder agent was refused: {e}"));
    steer_by_link(&sx, &plain);
    match sx.svc.set_source_control(as_plain.id, true).await {
        Err(ServiceError::Sandbox(SandboxRefusal { code, sentence })) => {
            assert_eq!(code, SandboxCode::FolderRefused);
            assert_eq!(sentence, SWITCHING_SENTENCE);
        }
        other => panic!("source control was not refused: {other:?}"),
    }
    drop(folder);
}

#[cfg(unix)]
#[tokio::test]
async fn a_git_folder_moved_behind_a_link_is_still_named_by_the_git_file_at_a_creation() {
    let sx = Sx::new(a_harness()).await;
    let plain = register_plain_with_git(&sx).await;
    let folder = sandboxed_folder_agent(&sx, &plain)
        .await
        .unwrap_or_else(|e| panic!("the folder agent was refused: {e}"));
    let linked = make_linked(&sx, &plain);
    // A row saved by a build before the checks existed.
    let row = insert_git_row(&sx, std::fs::canonicalize(&linked).unwrap_or(linked)).await;
    steer_by_link(&sx, &plain);
    let made = sx
        .svc
        .create_agent_with_sandbox(row.id, None, None, None, Some(SandboxChoice::None))
        .await;
    assert_eq!(refusal_of(made), folder_refused(GIT_FOLDER_OPEN_SENTENCE));
    drop(folder);
}

#[tokio::test]
async fn a_steered_commondir_does_not_hide_the_git_folder() {
    let sx = Sx::new(a_harness()).await;
    let plain = register_plain_with_git(&sx).await;
    let linked = sx._tmp.path().join("w");
    common::git(
        &plain.path,
        &["worktree", "add", "-b", "linked", &linked.to_string_lossy()],
    );
    let as_plain = sx
        .svc
        .add_repo(&linked, AddSourceControl::None)
        .await
        .unwrap_or_else(|e| panic!("could not add the folder: {e}"));
    let folder = sandboxed_folder_agent(&sx, &plain)
        .await
        .unwrap_or_else(|e| panic!("the folder agent was refused: {e}"));
    let other = another_repository(&sx);
    steer_commondir(&plain, "w", &other.join(".git"));

    // At turning source control on.
    let turned_on = sx.svc.set_source_control(as_plain.id, true).await;
    match turned_on {
        Err(ServiceError::Sandbox(SandboxRefusal { code, sentence })) => {
            assert_eq!(code, SandboxCode::FolderRefused);
            assert_eq!(sentence, SWITCHING_SENTENCE);
        }
        other => panic!("source control was not refused: {other:?}"),
    }

    drop(folder);
}

#[tokio::test]
async fn a_steered_commondir_does_not_hide_the_git_folder_at_a_creation() {
    let sx = Sx::new(a_harness()).await;
    let plain = register_plain_with_git(&sx).await;
    let folder = sandboxed_folder_agent(&sx, &plain)
        .await
        .unwrap_or_else(|e| panic!("the folder agent was refused: {e}"));
    let linked = sx._tmp.path().join("w");
    common::git(
        &plain.path,
        &["worktree", "add", "-b", "linked", &linked.to_string_lossy()],
    );
    // A row saved by a build before the checks existed.
    let row = insert_git_row(&sx, std::fs::canonicalize(&linked).unwrap_or(linked)).await;
    let other = another_repository(&sx);
    steer_commondir(&plain, "w", &other.join(".git"));
    let made = sx
        .svc
        .create_agent_with_sandbox(row.id, None, None, None, Some(SandboxChoice::None))
        .await;
    assert_eq!(refusal_of(made), folder_refused(GIT_FOLDER_OPEN_SENTENCE));
    drop(folder);
}

#[tokio::test]
async fn a_steered_commondir_does_not_hide_the_git_folder_at_a_registration() {
    let sx = Sx::new(a_harness()).await;
    let plain = register_plain_with_git(&sx).await;
    let folder = sandboxed_folder_agent(&sx, &plain)
        .await
        .unwrap_or_else(|e| panic!("the folder agent was refused: {e}"));
    let linked = sx._tmp.path().join("w");
    common::git(
        &plain.path,
        &["worktree", "add", "-b", "linked", &linked.to_string_lossy()],
    );
    let other = another_repository(&sx);
    steer_commondir(&plain, "w", &other.join(".git"));

    let added = sx.svc.add_repo(&linked, AddSourceControl::Git).await;
    match added {
        Err(ServiceError::Sandbox(SandboxRefusal { code, sentence })) => {
            assert_eq!(code, SandboxCode::FolderRefused);
            assert_eq!(sentence, ADDING_SENTENCE);
        }
        other => panic!("the repository was added: {other:?}"),
    }
    drop(folder);
}

#[tokio::test]
async fn a_registration_made_while_the_tool_prepares_is_found_when_the_row_is_saved() {
    let sx = Sx::new(a_harness()).await;
    let plain = register_plain_with_git(&sx).await;
    let gate = Arc::new(Notify::new());
    sx.fake.holding_prepare(Arc::clone(&gate));
    let (svc, repo) = (sx.svc.clone(), plain.id);
    let making = tokio::spawn(async move {
        svc.create_agent_with_sandbox(repo, None, None, None, Some(SandboxChoice::StrandsBox))
            .await
    });
    sx.until_prepared(1).await;
    // No agent row yet, so the registration is allowed.
    let _linked = register_linked_worktree(&sx, &plain).await;
    gate.notify_one();
    let made = making
        .await
        .unwrap_or_else(|e| panic!("the making's task failed: {e}"));
    assert_eq!(refusal_of(made), folder_refused(GIT_FOLDER_SENTENCE));
    let removed = sx
        .fake
        .calls()
        .into_iter()
        .filter(|c| matches!(c, FakeCall::Remove { discard: true, .. }))
        .count();
    assert_eq!(removed, 1, "what the tool prepared was not removed");
    no_agent_row(&sx).await;
}

#[tokio::test]
async fn a_repository_is_not_given_source_control_under_an_open_sandboxed_folder_agent() {
    let sx = Sx::new(a_harness()).await;
    let plain = register_plain_with_git(&sx).await;
    // A linked worktree of the folder, registered as a plain folder first.
    let linked = sx._tmp.path().join("w");
    common::git(
        &plain.path,
        &["worktree", "add", "-b", "linked", &linked.to_string_lossy()],
    );
    let as_plain = sx
        .svc
        .add_repo(&linked, AddSourceControl::None)
        .await
        .unwrap_or_else(|e| panic!("could not add the folder: {e}"));
    let folder = sandboxed_folder_agent(&sx, &plain)
        .await
        .unwrap_or_else(|e| panic!("the folder agent was refused: {e}"));

    let turned_on = sx.svc.set_source_control(as_plain.id, true).await;
    match turned_on {
        Err(ServiceError::Sandbox(SandboxRefusal { code, sentence })) => {
            assert_eq!(code, SandboxCode::FolderRefused);
            assert_eq!(sentence, SWITCHING_SENTENCE);
        }
        other => panic!("source control was not refused: {other:?}"),
    }

    // With the folder agent closed, the same switch is made.
    sx.svc
        .close_agent(folder.id)
        .await
        .unwrap_or_else(|e| panic!("the folder agent was not closed: {e}"));
    let turned_on = sx.svc.set_source_control(as_plain.id, true).await;
    assert!(turned_on.is_ok(), "{turned_on:?}");
}

#[tokio::test]
async fn a_repository_is_not_added_with_source_control_under_an_open_sandboxed_folder_agent() {
    let sx = Sx::new(a_harness()).await;
    let plain = register_plain_with_git(&sx).await;
    let folder = sandboxed_folder_agent(&sx, &plain)
        .await
        .unwrap_or_else(|e| panic!("the folder agent was refused: {e}"));
    let linked = sx._tmp.path().join("w");
    common::git(
        &plain.path,
        &["worktree", "add", "-b", "linked", &linked.to_string_lossy()],
    );

    let added = sx.svc.add_repo(&linked, AddSourceControl::Git).await;
    match added {
        Err(ServiceError::Sandbox(SandboxRefusal { code, sentence })) => {
            assert_eq!(code, SandboxCode::FolderRefused);
            assert_eq!(sentence, ADDING_SENTENCE);
        }
        other => panic!("the repository was added: {other:?}"),
    }
    let repos = sx.store.list_repos().await.unwrap_or_default();
    let linked = std::fs::canonicalize(&linked).unwrap_or(linked);
    assert!(repos.iter().all(|r| r.path != linked), "a row was made");

    sx.svc
        .close_agent(folder.id)
        .await
        .unwrap_or_else(|e| panic!("the folder agent was not closed: {e}"));
    let added = sx.svc.add_repo(&linked, AddSourceControl::Git).await;
    assert!(added.is_ok(), "{added:?}");
}

#[tokio::test]
async fn a_sandboxed_folder_agent_is_made_where_no_registration_has_the_git_folder() {
    let sx = Sx::new(a_harness()).await;
    let plain = register_plain_with_git(&sx).await;
    let made = sandboxed_folder_agent(&sx, &plain)
        .await
        .unwrap_or_else(|e| panic!("the folder agent was refused: {e}"));
    assert_eq!(made.isolation, Isolation::Folder);

    // A folder that only lies beside the git folder, with the double
    // registration in place, is made too.
    let sx = Sx::new(a_harness()).await;
    let plain = register_plain_with_git(&sx).await;
    let _linked = register_linked_worktree(&sx, &plain).await;
    let beside = sandboxed_folder_agent(&sx, &sx.plain)
        .await
        .unwrap_or_else(|e| panic!("the folder beside was refused: {e}"));
    assert_eq!(beside.isolation, Isolation::Folder);
}

#[tokio::test]
async fn a_docker_worktree_agent_gets_its_branch_here_and_no_worktree() {
    let sx = Sx::docker().await;
    let base = sx.git(&["rev-parse", "main"]);
    let agent = sx
        .create_worktree_agent()
        .await
        .unwrap_or_else(|e| panic!("the agent was refused: {e}"));
    let branch = agent
        .branch
        .clone()
        .unwrap_or_else(|| panic!("the agent has no branch"));
    assert!(branch.starts_with("agent/mercury-"), "{branch}");
    assert_eq!(agent.isolation, Isolation::Worktree);
    assert!(!agent.works_on_host());
    assert_eq!(agent.worktree_path, sx.paths.sandbox_agent_dir(agent.id));
    assert!(agent.worktree_path.is_dir());
    let held = std::fs::read_dir(&agent.worktree_path)
        .unwrap_or_else(|e| panic!("its folder cannot be read: {e}"))
        .count();
    assert_eq!(held, 0, "its folder is not empty");
    assert_eq!(
        sx.git(&["rev-parse", &format!("refs/heads/{branch}")]),
        base
    );
    // No worktree of this computer has it.
    assert!(!sx
        .git(&["worktree", "list", "--porcelain"])
        .contains(&format!("refs/heads/{branch}")));
}

#[tokio::test]
async fn a_refused_set_up_takes_back_the_branch_and_the_folder() {
    let sx = Sx::docker().await;
    sx.fake.refusing_prepare(SandboxRefusal {
        code: SandboxCode::SetupFailed,
        sentence: "no".into(),
    });
    let before = sx.git(&["for-each-ref", "refs/heads/"]);
    assert!(sx.create_worktree_agent().await.is_err());
    assert_eq!(sx.git(&["for-each-ref", "refs/heads/"]), before);
    let left = std::fs::read_dir(sx.paths.sandboxes_dir()).map_or(0, |d| d.count());
    assert_eq!(left, 0, "a folder was left");
}

#[tokio::test]
async fn a_taken_branch_is_refused_as_b4_refuses_it_and_nothing_is_made() {
    let sx = Sx::docker().await;
    sx.git(&["branch", "taken"]);
    let refused = sx
        .create_worktree_agent_on("taken")
        .await
        .err()
        .unwrap_or_else(|| panic!("a taken branch was accepted"));
    assert_eq!(refused.status_and_code().1, "branch_exists");
    assert!(sx.fake.prepared().is_empty());
    let left = std::fs::read_dir(sx.paths.sandboxes_dir()).map_or(0, |d| d.count());
    assert_eq!(left, 0, "a folder was left");
}

#[tokio::test]
async fn a_docker_worktree_agent_over_an_unreadable_configuration_is_refused_and_nothing_is_made() {
    let sx = Sx::docker().await;
    let config = sx.git.path.join(".git/config");
    let kept = std::fs::read_to_string(&config).unwrap_or_else(|e| panic!("no configuration: {e}"));
    let before = sx.git(&["for-each-ref", "refs/heads/"]);
    std::fs::write(&config, format!("{kept}[hook \"broken\"\n"))
        .unwrap_or_else(|e| panic!("the configuration was not broken: {e}"));
    let refused = sx.create_worktree_agent().await;
    // Restored before anything is read back.
    std::fs::write(&config, kept)
        .unwrap_or_else(|e| panic!("the configuration was not restored: {e}"));
    let refused = refused
        .err()
        .unwrap_or_else(|| panic!("an unreadable configuration was accepted"));
    assert_eq!(refused.status_and_code().1, "sandbox_setup_failed");
    assert_eq!(
        refused.to_string(),
        "Docker Sandboxes could not set up this agent: the repository's git configuration could not be read."
    );
    assert!(sx.fake.prepared().is_empty(), "the tool was set up");
    let left = std::fs::read_dir(sx.paths.sandboxes_dir()).map_or(0, |d| d.count());
    assert_eq!(left, 0, "a folder was left");
    assert_eq!(sx.git(&["for-each-ref", "refs/heads/"]), before);
}

#[tokio::test]
async fn a_docker_folder_agent_over_a_registered_repository_s_git_folder_is_refused() {
    let sx = Sx::docker().await;
    // `plain` holds a git repository but is added with no source control; its
    // linked worktree is added with it.
    let plain = register_plain_with_git(&sx).await;
    let _linked = register_linked_worktree(&sx, &plain).await;
    let result = sx
        .svc
        .create_agent_with_sandbox(
            plain.id,
            None,
            None,
            None,
            Some(SandboxChoice::DockerSandboxes),
        )
        .await;
    assert_eq!(
        refusal_of(result),
        (
            409,
            "sandbox_folder_refused".to_owned(),
            GIT_FOLDER_SENTENCE.to_owned()
        )
    );
    assert!(sx.fake.prepared().is_empty(), "the tool was set up");
    no_agent_row(&sx).await;
}

#[tokio::test]
async fn a_docker_worktree_agent_is_refused_while_a_sandboxed_folder_agent_holds_its_git_folder() {
    let sx = Sx::docker().await;
    let plain = register_plain_with_git(&sx).await;
    let folder = sx
        .svc
        .create_agent_with_sandbox(
            plain.id,
            None,
            None,
            None,
            Some(SandboxChoice::DockerSandboxes),
        )
        .await
        .unwrap_or_else(|e| panic!("the folder agent was refused: {e}"));
    // Registration refuses this while the folder agent is open, so the row is
    // saved directly.
    let path = sx._tmp.path().join("w");
    common::git(
        &plain.path,
        &["worktree", "add", "-b", "linked", &path.to_string_lossy()],
    );
    let linked = insert_git_row(&sx, std::fs::canonicalize(&path).unwrap_or(path)).await;
    let left = sx.left_of(&linked);
    let result = sx
        .svc
        .create_agent_with_sandbox(
            linked.id,
            None,
            None,
            None,
            Some(SandboxChoice::DockerSandboxes),
        )
        .await;
    assert_eq!(
        refusal_of(result),
        (
            409,
            "sandbox_folder_refused".to_owned(),
            GIT_FOLDER_OPEN_SENTENCE.to_owned()
        )
    );
    assert_eq!(sx.left_of(&linked), left, "a branch or a folder was made");
    assert_eq!(
        sx.fake.prepared().len(),
        1,
        "only the folder agent was prepared"
    );
    sx.svc
        .close_agent(folder.id)
        .await
        .unwrap_or_else(|e| panic!("the folder agent was not closed: {e}"));
}

#[tokio::test]
async fn a_base_that_is_no_branch_name_is_refused_before_git_reads_it() {
    let sx = Sx::docker().await;
    let before = sx.git(&["for-each-ref", "refs/heads/"]);
    let long = "b".repeat(smithagents_core::agent::MAX_BRANCH_BYTES + 1);
    for base in ["-x", "a..b", "main*", long.as_str()] {
        let opts = CreateAgentOptions {
            base: Some(base.to_owned()),
            sandbox: Some(SandboxKind::DockerSandboxes),
            ..CreateAgentOptions::default()
        };
        let refused = sx
            .svc
            .create_agent_with(sx.git.id, opts)
            .await
            .err()
            .unwrap_or_else(|| panic!("the base {base:?} was accepted"));
        assert_eq!(refused.status_and_code().1, "invalid_branch", "{base:?}");
    }
    assert!(sx.fake.prepared().is_empty(), "the tool was set up");
    assert_eq!(sx.git(&["for-each-ref", "refs/heads/"]), before);
    // A base that is a branch still works.
    let opts = CreateAgentOptions {
        base: Some("main".to_owned()),
        sandbox: Some(SandboxKind::DockerSandboxes),
        ..CreateAgentOptions::default()
    };
    sx.svc
        .create_agent_with(sx.git.id, opts)
        .await
        .unwrap_or_else(|e| panic!("a base that is a branch was refused: {e}"));
}

#[tokio::test]
async fn a_folder_that_cannot_be_made_takes_the_branch_back() {
    let sx = Sx::docker().await;
    // A file where the tool's folder should be: the agent's folder cannot be
    // made inside it.
    let dir = sx.paths.sandboxes_dir();
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::write(&dir, b"in the way")
        .unwrap_or_else(|e| panic!("the folder was not blocked: {e}"));
    let before = sx.git(&["for-each-ref", "refs/heads/"]);
    let refused = sx.create_worktree_agent().await;
    assert!(refused.is_err(), "an agent was made with no folder");
    assert_eq!(
        sx.git(&["for-each-ref", "refs/heads/"]),
        before,
        "the branch was left"
    );
    assert!(sx.fake.prepared().is_empty(), "the tool was set up");
    no_agent_row(&sx).await;
}

/// The drain after a result, as a test shortens it (the daemon's own is 5 s).
const SHORT_DRAIN: Duration = Duration::from_millis(300);

/// What a loaded machine may add to a turn whose drain is `SHORT_DRAIN`: the
/// bound a turn is held to is the two together, which stays under the
/// daemon's own 5 s.
const LOAD_SLACK: Duration = Duration::from_millis(4_000);

/// A tool stand-in whose turn prints its result and then stays, as a program
/// that outlives its answer does.
fn lingering_tool() -> String {
    format!("{PRINTS_A_RESULT}\nexec sleep 600")
}

impl Sx {
    /// A Docker Sandboxes fixture over the daemon's own harness, whose tool
    /// stand-in runs `body` for a turn.
    async fn with_tool(body: &str) -> Sx {
        let setup = SxSetup {
            kind: SandboxKind::DockerSandboxes,
            manifest: DOCKER_SANDBOXES_MANIFEST.to_owned(),
            real_harness: true,
            tool: Some(body.to_owned()),
            claude: false,
            ..SxSetup::default()
        };
        Sx::with(a_harness(), setup).await
    }

    /// Whether the agent's row is still open.
    async fn is_open(&self, agent: AgentId) -> bool {
        match self.store.get_agent(agent).await {
            Ok(Some(row)) => row.closed_at.is_none(),
            other => panic!(
                "the agent could not be read: {:?}",
                other.map(|a| a.is_some())
            ),
        }
    }

    /// The text of the conversation's last message.
    async fn last_message_text(&self, agent: AgentId) -> String {
        self.messages_of(agent)
            .await
            .pop()
            .map(|(_, text)| text)
            .unwrap_or_else(|| panic!("the conversation is empty"))
    }

    /// Turns the Docker Sandboxes plugin off, as Plugins does.
    async fn turn_off_the_tool(&self) {
        let turned = self.plugins.set_enabled("docker-sandboxes", false).await;
        assert!(turned.is_ok(), "the plugin was not turned off");
    }
}

#[tokio::test]
async fn a_turn_that_ends_by_itself_tells_the_tool_so() {
    let harness = Arc::new(FakeHarness::scripted(vec![completes()]));
    let sx = Sx::new(harness).await;
    let agent = sx
        .create_folder_agent()
        .await
        .unwrap_or_else(|e| panic!("the agent was refused: {e}"));
    sx.send(agent.id, "hello")
        .await
        .unwrap_or_else(|e| panic!("a turn was not placed: {e}"));
    sx.until_idle(agent.id).await;
    let calls = sx.fake.calls();
    assert!(
        calls.contains(&FakeCall::AfterTurn {
            agent: agent.id,
            done: true,
            ended_by_itself: true,
            stopping: false
        }),
        "{calls:?}"
    );
}

#[tokio::test]
async fn a_turn_given_up_after_its_result_did_not_end_by_itself() {
    let sx = Sx::with_tool(&lingering_tool()).await;
    sx.fake.with_grace(Duration::from_millis(200));
    sx.svc.with_exit_grace(SHORT_DRAIN);
    let agent = sx
        .create_folder_agent()
        .await
        .unwrap_or_else(|e| panic!("the agent was refused: {e}"));
    let sent_at = std::time::Instant::now();
    sx.send(agent.id, "hello")
        .await
        .unwrap_or_else(|e| panic!("a turn was not placed: {e}"));
    sx.until_idle(agent.id).await;
    assert!(
        sent_at.elapsed() < SHORT_DRAIN + LOAD_SLACK,
        "the turn waited the daemon's own grace: {:?}",
        sent_at.elapsed()
    );
    let calls = sx.fake.calls();
    assert!(
        calls.contains(&FakeCall::AfterTurn {
            agent: agent.id,
            done: true,
            ended_by_itself: false,
            stopping: false
        }),
        "{calls:?}"
    );
}

#[tokio::test]
async fn a_turn_the_daemon_s_stop_cuts_tells_the_tool_the_daemon_is_stopping() {
    let sx = Sx::with_tool(&lingering_tool()).await;
    sx.fake.with_grace(Duration::from_millis(200));
    let agent = sx
        .create_folder_agent()
        .await
        .unwrap_or_else(|e| panic!("the agent was refused: {e}"));
    sx.send(agent.id, "hello")
        .await
        .unwrap_or_else(|e| panic!("a turn was not placed: {e}"));
    sx.until_call("turn_command").await;
    assert!(
        sx.svc.shutdown(Duration::from_secs(5)).await,
        "the turn did not wind down"
    );
    let calls = sx.fake.calls();
    assert!(
        calls.iter().any(|call| matches!(
            call,
            FakeCall::AfterTurn {
                ended_by_itself: false,
                stopping: true,
                ..
            }
        )),
        "{calls:?}"
    );
}

#[tokio::test]
async fn what_the_tool_says_after_a_turn_is_a_tool_message_of_the_conversation() {
    let harness = Arc::new(FakeHarness::scripted(vec![completes()]));
    let sx = Sx::new(harness).await;
    let said = "This computer's agent/mercury-1a2b3c4d has changed.";
    sx.fake.saying(said);
    let agent = sx
        .create_folder_agent()
        .await
        .unwrap_or_else(|e| panic!("the agent was refused: {e}"));
    sx.send(agent.id, "hello")
        .await
        .unwrap_or_else(|e| panic!("a turn was not placed: {e}"));
    sx.until_idle(agent.id).await;
    let messages = sx.messages_of(agent.id).await;
    let last = messages.last().unwrap_or_else(|| panic!("no message"));
    assert_eq!(last, &(Role::Tool, said.to_owned()));
}

#[tokio::test]
async fn what_the_tool_says_after_a_turn_is_masked_before_it_is_kept() {
    let harness = Arc::new(FakeHarness::scripted(vec![completes()]));
    let sx = Sx::new(harness).await;
    // The agent's own variable, as a tool that repeats a line it was given would say it.
    sx.fake
        .saying("The branch is behind. Its line said 5ecret-npm-77 and then stopped.");
    let agent = sx
        .create_folder_agent()
        .await
        .unwrap_or_else(|e| panic!("the agent was refused: {e}"));
    sx.send(agent.id, "hello")
        .await
        .unwrap_or_else(|e| panic!("a turn was not placed: {e}"));
    sx.until_idle(agent.id).await;
    let messages = sx.messages_of(agent.id).await;
    let (role, text) = messages.last().unwrap_or_else(|| panic!("no message"));
    assert_eq!(*role, Role::Tool);
    assert!(text.starts_with("The branch is behind."), "{text}");
    assert!(
        !text.contains("5ecret-npm-77"),
        "the value was kept: {text}"
    );
}

#[tokio::test]
async fn an_after_step_that_panics_says_nothing_and_neither_does_one_the_stop_cuts() {
    let said = "The sandbox's commits were put on the branch.";
    // (a) A step that panics after it would have said something.
    let harness = Arc::new(FakeHarness::scripted(vec![completes()]));
    let sx = Sx::new(harness).await;
    sx.fake.saying(said);
    sx.fake.panicking_after_turn("5ecret-panic-text-32");
    let agent = sx.strands_agent().await;
    sx.send(agent.id, "go")
        .await
        .unwrap_or_else(|e| panic!("a turn was not placed: {e}"));
    sx.until_idle(agent.id).await;
    let kept = sx.messages_of(agent.id).await;
    assert!(
        kept.iter().all(|(_, text)| !text.contains(said)),
        "a panicking step said {kept:?}"
    );
    // (b) A step the daemon's stop cuts after 2 s.
    let harness = Arc::new(FakeHarness::scripted(vec![completes()]));
    let sx = Sx::new(harness).await;
    sx.fake.saying(said);
    sx.fake.with_after_turn_taking(Duration::from_secs(600));
    let agent = sx.strands_agent().await;
    let mut rx = live(&sx);
    assert!(sx.svc.send_message(agent.id, "go".into()).await.is_ok());
    sx.until_call("after_turn").await;
    sx.tasks.cancel();
    turn_end(&mut rx, agent.id).await;
    let kept = sx.messages_of(agent.id).await;
    assert!(
        kept.iter().all(|(_, text)| !text.contains(said)),
        "a step the stop cut said {kept:?}"
    );
}

#[tokio::test]
async fn a_close_is_refused_while_the_sandbox_holds_work_unless_discarded() {
    let sx = Sx::docker().await;
    let agent = sx
        .create_worktree_agent()
        .await
        .unwrap_or_else(|e| panic!("the agent was refused: {e}"));
    let held = "This agent's sandbox holds changes that are not committed.";
    sx.fake.holding_undelivered(held);
    let refused = sx
        .svc
        .close_agent_with(agent.id, false)
        .await
        .err()
        .unwrap_or_else(|| panic!("the close was accepted"));
    assert_eq!(refused.status_and_code().1, "undelivered_work");
    assert_eq!(refused.to_string(), held);
    assert!(sx.is_open(agent.id).await);
    assert!(!sx
        .fake
        .calls()
        .iter()
        .any(|c| matches!(c, FakeCall::Remove { .. })));
    sx.svc
        .close_agent_with(agent.id, true)
        .await
        .unwrap_or_else(|e| panic!("the discarding close was refused: {e}"));
    assert!(!sx.is_open(agent.id).await);
    assert!(sx.fake.calls().contains(&FakeCall::Remove {
        agent: agent.id,
        discard: true
    }));
}

#[tokio::test]
async fn a_close_that_cannot_ask_the_sandbox_is_refused_unless_discarded() {
    let sx = Sx::docker().await;
    let agent = sx
        .create_worktree_agent()
        .await
        .unwrap_or_else(|e| panic!("the agent was refused: {e}"));
    sx.turn_off_the_tool().await;
    let refused = sx
        .svc
        .close_agent_with(agent.id, false)
        .await
        .err()
        .unwrap_or_else(|| panic!("the close was accepted"));
    assert_eq!(refused.status_and_code().1, "undelivered_work");
    assert_eq!(refused.to_string(), smithagents_server::sandbox::CANNOT_ASK);
    assert!(sx.is_open(agent.id).await);
    sx.svc
        .close_agent_with(agent.id, true)
        .await
        .unwrap_or_else(|e| panic!("the discarding close was refused: {e}"));
    assert!(!sx.is_open(agent.id).await);
}

#[tokio::test]
async fn a_close_that_finds_nothing_held_closes_and_a_folder_agent_s_close_never_asks() {
    let sx = Sx::docker().await;
    let worktree = sx
        .create_worktree_agent()
        .await
        .unwrap_or_else(|e| panic!("the agent was refused: {e}"));
    sx.svc
        .close_agent(worktree.id)
        .await
        .unwrap_or_else(|e| panic!("a close that holds nothing was refused: {e}"));
    assert!(sx
        .fake
        .calls()
        .contains(&FakeCall::Undelivered(worktree.id)));
    let folder = sx
        .create_folder_agent()
        .await
        .unwrap_or_else(|e| panic!("the agent was refused: {e}"));
    sx.fake.holding_undelivered("held");
    sx.svc
        .close_agent(folder.id)
        .await
        .unwrap_or_else(|e| panic!("a folder agent's close was refused: {e}"));
    assert!(!sx.fake.calls().contains(&FakeCall::Undelivered(folder.id)));
}

#[tokio::test]
async fn the_tool_s_exit_sentence_follows_its_exit_status() {
    let sx = Sx::with_tool("exit 127").await;
    sx.fake.explaining_127();
    let agent = sx
        .create_folder_agent()
        .await
        .unwrap_or_else(|e| panic!("the agent was refused: {e}"));
    sx.send(agent.id, "hello")
        .await
        .unwrap_or_else(|e| panic!("a turn was not placed: {e}"));
    sx.until_idle(agent.id).await;
    let said = sx.last_message_text(agent.id).await;
    assert!(said.contains("the fake's exit sentence"), "{said}");
}
