//! A new agent's sandbox: the checks in their order, `prepare`, the agent's row,
//! and an intent's agent. The test adapter stands in for every tool, and the
//! agents' turns run through `FakeHarness`, which runs nothing. A canary `box`
//! sits in a folder of its own that no plugin manager's finder reads and that a
//! flag gives the sandbox service; each test ends asserting it never ran.
#![cfg(unix)]

mod common;

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::process::Command;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use async_trait::async_trait;
use chrono::Utc;
use smithagents_core::agent::{AddSourceControl, Agent, AgentProgram, Isolation, Repo};
use smithagents_core::ids::{IntentId, ItemId};
use smithagents_core::intent::{
    AgentDefaults, Content, CreateIntentRequest, Intent, IntentKind, IntentState, IntentVersion,
    IsolationSettings, Item, ItemStatus, Phase, Seed, SeedInput, SeedSource, VersionAuthor,
};
use smithagents_core::program::HoldReason;
use smithagents_core::sandbox::{
    self, AgentSandbox, BoxPolicy, BoxSettings, SandboxChoice, SandboxKind, SandboxSettings,
    SandboxState,
};
use smithagents_plugin_host::{CommandFinder, CommandOverride, OverrideTo, Secret, StaticSecrets};
use smithagents_plugin_protocol::Manifest;
use smithagents_server::engine::check::NOT_INSTALLED;
use smithagents_server::events::{DeltaHub, EventBus};
use smithagents_server::harness::fake::FakeHarness;
use smithagents_server::harness::Harness;
use smithagents_server::intents::{IntentService, IntentServiceConfig};
use smithagents_server::paths::Paths;
use smithagents_server::plugins::{
    embedded_plugins, LoadedPlugin, ManagerConfig, Origin, PluginBackend, PluginManager,
};
use smithagents_server::programs::ProgramService;
use smithagents_server::repo_coord::RepoCoordinator;
use smithagents_server::sandbox::fake::{FakeCall, FakeSandbox};
use smithagents_server::sandbox::machine::Machine;
use smithagents_server::sandbox::service::{
    does_not_guard, not_provided, turned_off, SandboxConfig, SandboxService,
};
use smithagents_server::sandbox::{SandboxAdapters, SandboxCode, SandboxRefusal, ToolAnswer};
use smithagents_server::secrets::{AgentEnv, AgentEnvSource, GitCredential};
use smithagents_server::service::{
    sandbox_program_unsupported, AgentService, AgentServiceConfig, ServiceError, NOT_FOR_CONTAINER,
    SIGN_IN_NEEDS_VARIABLE,
};
use smithagents_server::store::Store;
use smithagents_server::tasks::TaskScope;
use tempfile::TempDir;

use common::sandbox::{canary, STRANDS_BOX_MANIFEST};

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
        }
    }
}

/// The agent environment: an `AgentEnvSource` whose answer sits behind a
/// `Mutex`, first `setup.env`.
struct SxEnv {
    vars: Mutex<Vec<(String, String)>>,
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
}

/// A sandbox test's world: the services over one store, the test adapter, and
/// a git repository and a plain folder.
struct Sx {
    /// Holds the repositories and the home folder for the test's life.
    _tmp: TempDir,
    /// The canary `box`'s folder: no manager's finder reads it.
    tools: TempDir,
    store: Store,
    paths: Paths,
    plugins: PluginManager,
    programs: ProgramService,
    svc: AgentService,
    intents: IntentService,
    fake: Arc<FakeSandbox>,
    git: Repo,
    plain: Repo,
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
    let mut plugins = embedded_plugins();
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
        let (bus, tasks) = (EventBus::new(256), TaskScope::new());
        let paths = Paths {
            home: tmp.path().join("home"),
        };
        paths
            .ensure_dirs()
            .unwrap_or_else(|e| panic!("no home: {e}"));
        // The only program this computer has: a `claude` that says its version.
        let bin = tmp.path().join("bin");
        std::fs::create_dir_all(&bin).unwrap_or_else(|e| panic!("no program folder: {e}"));
        smithagents_test_support::shell_script(&bin.join("claude"), "echo '2.1.332 (Claude Code)'");
        // The tool: a canary that is never run, since the adapter answers.
        let (command, flag_name) = match setup.kind {
            SandboxKind::StrandsBox => ("box", "--box-bin"),
            SandboxKind::DockerSandboxes => ("sbx", "--sbx-bin"),
        };
        let tool = canary(tools.path(), command);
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
        let programs = ProgramService::new(plugins.clone()).with_sandboxes(sandboxes);
        let env = SxEnv {
            vars: Mutex::new(setup.env),
        };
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
            agent_env: Some(Arc::new(env)),
        });
        let intents = IntentService::new(IntentServiceConfig {
            store: store.clone(),
            bus,
            harness,
            agents: svc.clone(),
            paths: paths.clone(),
            kicker: None,
            tasks,
        });
        let (git, plain) = repos(&tmp, &svc).await;
        Sx {
            _tmp: tmp,
            tools,
            store,
            paths,
            plugins,
            programs,
            svc,
            intents,
            fake,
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

    /// Whether the canary ran: no test ends with it written.
    fn assert_the_tool_never_ran(&self) {
        assert!(
            !self.tools.path().join("ran").exists(),
            "a sandbox tool ran"
        );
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
        FakeCall::Remove { .. } => "remove",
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
