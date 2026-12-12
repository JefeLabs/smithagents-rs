//! A message's mode, through an agent service whose turns run through the real `Programs`
//! harness over the embedded plugins: `claude` is the tree's `fake-claude`, found in the test's
//! own folder, and no other program is found or run.
#![cfg(unix)]

mod common;

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use smithagents_core::agent::{
    AddSourceControl, Agent, AgentProgram, AgentState, Role, TurnMode, KEY_SOURCE_NOTICE,
    MODE_UNSUPPORTED,
};
use smithagents_core::event::{Event, EventKind};
use smithagents_core::ids::AgentId;
use smithagents_core::program::HoldReason;
use smithagents_plugin_host::{CommandFinder, StaticSecrets};
use smithagents_server::events::{DeltaHub, EventBus};
use smithagents_server::harness::programs::Programs;
use smithagents_server::harness::Harness;
use smithagents_server::paths::Paths;
use smithagents_server::plugins::{embedded_plugins, ManagerConfig, PluginManager};
use smithagents_server::programs::ProgramService;
use smithagents_server::repo_coord::RepoCoordinator;
use smithagents_server::secrets::{AgentEnv, AgentEnvSource, GitCredential};
use smithagents_server::service::{AgentService, AgentServiceConfig, ServiceError};
use smithagents_server::sign_ins::turn::{TurnRefusal, TurnSignal};
use smithagents_server::store::Store;
use smithagents_server::tasks::TaskScope;
use tempfile::TempDir;

/// Upper bound for anything the tests wait on; only guards against a hang.
const WAIT: Duration = Duration::from_secs(10);
/// What Claude Code says of an option it does not know, as the refused Ask turns print it.
const REFUSED_TOOLS: &str = "error: unknown option '--tools'";

struct Mx {
    tmp: TempDir,
    store: Store,
    bus: EventBus,
    programs: ProgramService,
    svc: AgentService,
}

/// The agents' source, standing in for the sign-in service: an empty environment, and the
/// signal of each turn it was told of, in order.
#[derive(Default)]
struct Noted(Mutex<Vec<TurnSignal>>);

impl Noted {
    fn signals(&self) -> Vec<TurnSignal> {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
}

#[async_trait]
impl AgentEnvSource for Noted {
    async fn container_git(&self) -> Result<Option<GitCredential>, String> {
        Ok(None)
    }

    async fn container_git_host(&self) -> Option<String> {
        None
    }

    async fn agent_env(&self) -> Result<AgentEnv, String> {
        Ok(AgentEnv::default())
    }

    async fn note_turn(&self, _program: AgentProgram, signal: TurnSignal) {
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(signal);
    }
}

/// The service, with `claude` a wrapper that gives `fake-claude` its version, the hello
/// transcript, an args file, a control folder and, when given, a line on stderr.
async fn fixture(stderr: Option<&str>) -> Mx {
    fixture_with(stderr, None).await
}

/// As [`fixture`], with `agent_env` as the agents' source.
async fn fixture_with(stderr: Option<&str>, agent_env: Option<Arc<dyn AgentEnvSource>>) -> Mx {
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
    let program_bin = tmp.path().join("program-bin");
    let control = tmp.path().join("control");
    for dir in [&program_bin, &control] {
        std::fs::create_dir_all(dir).unwrap_or_else(|e| panic!("no folder: {e}"));
    }
    let stderr = stderr
        .map(|line| format!("export FAKE_CLAUDE_STDERR=\"{line}\"\n"))
        .unwrap_or_default();
    let wrapper = format!(
        "export FAKE_CLAUDE_VERSION='2.1.332 (Claude Code)'\n\
         export FAKE_CLAUDE_FIXTURE='{}'\n\
         export FAKE_CLAUDE_ARGS_FILE='{}'\n\
         export FAKE_CLAUDE_CONTROL_DIR='{}'\n\
         {stderr}exec '{}' \"$@\"",
        smithagents_test_support::claude_fixture().display(),
        tmp.path().join("args").display(),
        control.display(),
        smithagents_test_support::fake_claude().display()
    );
    smithagents_test_support::shell_script(&program_bin.join("claude"), &wrapper);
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
    let programs = ProgramService::new(plugins);
    let harness: Arc<dyn Harness> = Arc::new(Programs::new(programs.clone(), tasks.clone()));
    let svc = AgentService::new(AgentServiceConfig {
        store: store.clone(),
        bus: bus.clone(),
        deltas: DeltaHub::new(),
        harness,
        paths: paths.clone(),
        quiet_after: Duration::from_secs(3600),
        tasks,
        repo_coord: RepoCoordinator::new(store.clone(), paths),
        limits: None,
        programs: Some(programs.clone()),
        agent_env,
    });
    Mx {
        tmp,
        store,
        bus,
        programs,
        svc,
    }
}

impl Mx {
    /// A Claude Code agent of a git repository of the test's own.
    async fn claude_agent(&self) -> Agent {
        let dir = self.tmp.path().join("alpha");
        common::init_repo(&dir);
        let repo = self
            .svc
            .add_repo(&dir, AddSourceControl::Git)
            .await
            .unwrap_or_else(|e| panic!("the repository was not added: {e}"));
        self.svc
            .create_agent(repo.id)
            .await
            .unwrap_or_else(|e| panic!("the agent was not made: {e}"))
    }

    fn args_file(&self) -> PathBuf {
        self.tmp.path().join("args")
    }

    fn args(&self) -> Vec<String> {
        std::fs::read_to_string(self.args_file())
            .unwrap_or_else(|e| panic!("fake-claude never ran: {e}"))
            .lines()
            .map(str::to_owned)
            .collect()
    }

    /// What the next runs of fake-claude read from the control folder (`exit`, `fixture`);
    /// `None` takes the file away.
    fn control(&self, name: &str, value: Option<&str>) {
        let file = self.tmp.path().join("control").join(name);
        match value {
            Some(value) => {
                std::fs::write(&file, value).unwrap_or_else(|e| panic!("no control file: {e}"))
            }
            None => {
                if file.exists() {
                    std::fs::remove_file(&file).unwrap_or_else(|e| panic!("not removed: {e}"));
                }
            }
        }
    }

    /// Why Claude Code is held, as the programs status says; `None` while it is not.
    async fn claude_hold(&self) -> Option<HoldReason> {
        let status = self.programs.status().await;
        status
            .programs
            .iter()
            .find(|p| p.program == AgentProgram::ClaudeCode)
            .unwrap_or_else(|| panic!("no Claude Code in the status"))
            .hold
            .as_ref()
            .map(|hold| hold.reason)
    }

    async fn messages(&self, id: AgentId) -> Vec<(Role, String, Option<TurnMode>)> {
        self.store
            .list_messages(id, 0, 1000)
            .await
            .unwrap_or_else(|e| panic!("no messages: {e}"))
            .into_iter()
            .map(|m| (m.role, m.text, m.mode))
            .collect()
    }

    /// Sends `text` in `mode` and waits for the turn's end state.
    async fn say(&self, id: AgentId, text: &str, mode: TurnMode) -> AgentState {
        let mut rx = self
            .bus
            .subscribe(None)
            .unwrap_or_else(|e| panic!("no events: {e}"))
            .live;
        self.svc
            .send_message_as(id, text.into(), mode)
            .await
            .unwrap_or_else(|e| panic!("the message was refused: {e}"));
        turn_end(&mut rx, id).await
    }
}

async fn turn_end(rx: &mut tokio::sync::broadcast::Receiver<Event>, id: AgentId) -> AgentState {
    tokio::time::timeout(WAIT, async {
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
                Err(e) => panic!("the events ended: {e}"),
            }
        }
    })
    .await
    .unwrap_or_else(|_| panic!("the turn did not end in time"))
}

fn fixture_file(name: &str) -> String {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name)
        .display()
        .to_string()
}

#[tokio::test]
async fn a_mode_the_program_does_not_declare_is_refused_and_nothing_is_kept() {
    let mx = fixture(None).await;
    let host = mx.claude_agent().await;
    // The service makes no agy agent while agy cannot run: it is stored as one.
    let agy = Agent {
        id: AgentId::new(),
        name: format!("{}-agy", host.name),
        program: AgentProgram::Agy,
        ..host
    };
    mx.store
        .insert_agent(&agy)
        .await
        .unwrap_or_else(|e| panic!("the agy agent was not stored: {e}"));

    let refused = mx
        .svc
        .send_message_as(agy.id, "hi".into(), TurnMode::Ask)
        .await
        .err();
    let Some(refused) = refused else {
        panic!("an Ask message to an agy agent was taken");
    };
    assert!(
        matches!(refused, ServiceError::ModeUnsupported),
        "{refused}"
    );
    assert_eq!(
        (
            refused.status_and_code().0.as_u16(),
            refused.status_and_code().1
        ),
        (400, "mode_unsupported")
    );
    assert_eq!(refused.to_string(), MODE_UNSUPPORTED);
    assert!(mx.messages(agy.id).await.is_empty(), "nothing was kept");
    assert!(!mx.args_file().exists(), "fake-claude never ran a turn");
    assert!(!mx.svc.turn_in_flight(agy.id));
}

#[tokio::test]
async fn a_refused_mode_is_logged_by_its_code_and_its_word() {
    let logs = common::logs::logs();
    let mx = fixture(None).await;
    let host = mx.claude_agent().await;
    let agy = Agent {
        id: AgentId::new(),
        name: format!("{}-agy", host.name),
        program: AgentProgram::Agy,
        ..host
    };
    mx.store
        .insert_agent(&agy)
        .await
        .unwrap_or_else(|e| panic!("the agy agent was not stored: {e}"));

    let refused = mx
        .svc
        .send_message_as(agy.id, "hi".into(), TurnMode::Plan)
        .await;
    assert!(refused.is_err(), "a Plan message to an agy agent was taken");
    let lines = logs.lines_with(&[&agy.id.to_string()]);
    assert_eq!(lines.len(), 1, "{lines:?}");
    let line = &lines[0];
    for wanted in ["DEBUG", "mode_unsupported", "plan"] {
        assert!(line.contains(wanted), "{wanted} not in {line}");
    }
    assert!(!line.contains(MODE_UNSUPPORTED), "the sentence in {line}");
}

#[tokio::test]
async fn an_ask_message_runs_ask_s_line() {
    let mx = fixture(None).await;
    let agent = mx.claude_agent().await;
    let state = mx.say(agent.id, "hi", TurnMode::Ask).await;
    assert_eq!(state, AgentState::Done);
    let args = mx.args();
    assert!(args.iter().any(|a| a == "--tools"), "{args:?}");
    assert!(args.iter().any(|a| a == "Read,Grep,Glob"), "{args:?}");
    assert!(
        !args.iter().any(|a| a == "--dangerously-skip-permissions"),
        "{args:?}"
    );
    assert_eq!(
        mx.messages(agent.id).await[0],
        (Role::User, "hi".to_string(), Some(TurnMode::Ask))
    );
}

#[tokio::test]
async fn two_refused_ask_turns_never_hold_claude_code() {
    let mx = fixture(Some(REFUSED_TOOLS)).await;
    let agent = mx.claude_agent().await;
    // A refusal prints nothing on stdout and exits 1.
    let empty = mx.tmp.path().join("empty.jsonl");
    std::fs::write(&empty, "").unwrap_or_else(|e| panic!("no empty transcript: {e}"));
    mx.control("exit", Some("1"));
    mx.control("fixture", Some(&empty.display().to_string()));
    for _ in 0..2 {
        assert_eq!(
            mx.say(agent.id, "look", TurnMode::Ask).await,
            AgentState::Dead
        );
    }
    let status = mx.programs.status().await;
    let claude = status
        .programs
        .iter()
        .find(|p| p.program == AgentProgram::ClaudeCode)
        .unwrap_or_else(|| panic!("no Claude Code in the status"));
    assert_eq!(claude.hold, None, "two refused options hold nothing");

    mx.control("exit", None);
    mx.control("fixture", None);
    assert_eq!(
        mx.say(agent.id, "go", TurnMode::Agent).await,
        AgentState::Done
    );
    let args = mx.args();
    assert!(
        args.iter().any(|a| a == "--dangerously-skip-permissions"),
        "{args:?}"
    );
}

#[tokio::test]
async fn the_key_source_notice_from_fake_init_lines() {
    let mx = fixture(None).await;
    let agent = mx.claude_agent().await;
    mx.control(
        "fixture",
        Some(&fixture_file("claude_stream_api_key_helper.jsonl")),
    );
    assert_eq!(
        mx.say(agent.id, "go", TurnMode::Agent).await,
        AgentState::Done
    );
    // `apiKeySource: none`.
    mx.control("fixture", Some(&fixture_file("claude_stream_hello.jsonl")));
    assert_eq!(
        mx.say(agent.id, "look", TurnMode::Ask).await,
        AgentState::Done
    );
    let messages = mx.messages(agent.id).await;
    let roles: Vec<Role> = messages.iter().map(|m| m.0).collect();
    assert_eq!(
        roles,
        [
            Role::User,
            Role::Assistant,
            Role::User,
            Role::Assistant,
            Role::Assistant
        ],
        "{messages:?}"
    );
    assert_eq!(messages[3].1, "Hi! How can I help you today?");
    assert_eq!(
        messages[4].1, KEY_SOURCE_NOTICE,
        "after the Ask turn's reply"
    );
    assert_eq!(messages[4].2, None);
}

#[tokio::test]
async fn an_ask_turn_without_a_sign_in_holds_nothing_and_tells_the_sign_ins_nothing() {
    let noted = Arc::new(Noted::default());
    let mx = fixture_with(None, Some(noted.clone())).await;
    let agent = mx.claude_agent().await;
    mx.control(
        "fixture",
        Some(&fixture_file("claude_stream_not_signed_in.jsonl")),
    );
    // Twice: neither one refusal nor two runs that failed before they began hold it.
    for _ in 0..2 {
        assert_eq!(
            mx.say(agent.id, "look", TurnMode::Ask).await,
            AgentState::Dead
        );
    }
    assert_eq!(mx.claude_hold().await, None, "an Ask turn held Claude Code");
    let signals = noted.signals();
    assert!(signals.is_empty(), "the sign-ins were told: {signals:?}");
    // The chat's own end of each turn says why it failed, in the program's words.
    let messages = mx.messages(agent.id).await;
    let roles: Vec<Role> = messages.iter().map(|m| m.0).collect();
    assert_eq!(
        roles,
        [Role::User, Role::Assistant, Role::User, Role::Assistant],
        "{messages:?}"
    );
    assert!(
        messages[3].1.ends_with("Not logged in · Please run /login"),
        "{messages:?}"
    );

    mx.control("fixture", None);
    assert_eq!(
        mx.say(agent.id, "go", TurnMode::Agent).await,
        AgentState::Done
    );
    assert_eq!(noted.signals().len(), 1, "the Agent turn told the sign-ins");
}

#[tokio::test]
async fn an_ask_turn_without_a_sign_in_stores_no_key_source_notice() {
    let mx = fixture(None).await;
    let agent = mx.claude_agent().await;
    mx.control(
        "fixture",
        Some(&fixture_file("claude_stream_api_key_helper.jsonl")),
    );
    assert_eq!(
        mx.say(agent.id, "go", TurnMode::Agent).await,
        AgentState::Done
    );
    // The recorded stream with no sign-in, its init line naming `apiKeySource: none`.
    let recorded = std::fs::read_to_string(fixture_file("claude_stream_not_signed_in.jsonl"))
        .unwrap_or_else(|e| panic!("no recorded stream: {e}"));
    let init = r#"{"type":"system","subtype":"init","#;
    assert!(recorded.starts_with(init), "the stream's first line moved");
    let written = recorded.replacen(init, &format!(r#"{init}"apiKeySource":"none","#), 1);
    let signed_out = mx.tmp.path().join("signed-out.jsonl");
    std::fs::write(&signed_out, written).unwrap_or_else(|e| panic!("not written: {e}"));
    mx.control("fixture", Some(&signed_out.display().to_string()));
    assert_eq!(
        mx.say(agent.id, "look", TurnMode::Ask).await,
        AgentState::Dead
    );
    let messages = mx.messages(agent.id).await;
    let roles: Vec<Role> = messages.iter().map(|m| m.0).collect();
    assert_eq!(
        roles,
        [Role::User, Role::Assistant, Role::User, Role::Assistant],
        "{messages:?}"
    );
    assert!(
        !messages.iter().any(|m| m.1 == KEY_SOURCE_NOTICE),
        "a turn that never signed in said it signed in another way: {messages:?}"
    );
}

#[tokio::test]
async fn an_agent_turn_without_a_sign_in_still_holds_claude_code() {
    let noted = Arc::new(Noted::default());
    let mx = fixture_with(None, Some(noted.clone())).await;
    let agent = mx.claude_agent().await;
    mx.control(
        "fixture",
        Some(&fixture_file("claude_stream_not_signed_in.jsonl")),
    );
    assert_eq!(
        mx.say(agent.id, "go", TurnMode::Agent).await,
        AgentState::Dead
    );
    assert_eq!(mx.claude_hold().await, Some(HoldReason::Refused));
    let refusals: Vec<Option<TurnRefusal>> = noted
        .signals()
        .iter()
        .map(|signal| signal.refusal)
        .collect();
    assert_eq!(refusals, [Some(TurnRefusal::Refused)]);
    let refused = mx
        .svc
        .send_message_as(agent.id, "again".into(), TurnMode::Agent)
        .await
        .err();
    let Some(refused) = refused else {
        panic!("a message to a held program was taken");
    };
    assert_eq!(refused.status_and_code().1, "program_held", "{refused}");
}
