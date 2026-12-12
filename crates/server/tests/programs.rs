//! An agent program's state from its plugin's, and the one function that
//! names the file a run runs.
//!
//! Every program here is a script a test writes into its own temporary
//! folder, the only place the manager's `CommandFinder` looks: no real
//! `claude`, `agy`, `codex`, `mise` or other installed program is found or
//! run.
#![cfg(unix)]

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use futures::stream::BoxStream;
use futures::StreamExt;
use smithagents_core::agent::{AgentProgram, TurnMode, MODE_UNSUPPORTED};
use smithagents_core::event::{Event, EventKind};
use smithagents_core::plugin::AGENT_COMMAND_LOOKED_UP;
use smithagents_core::program::{GitState, ProgramState, ProgramsStatus};
use smithagents_core::secrets::CLAUDE_CODE_SIGN_IN_VARIABLES;
use smithagents_plugin_host::{
    CallError, CallHandle, CommandFinder, CommandOverride, OverrideTo, PluginRuntime, Secret,
    StaticSecrets,
};
use smithagents_plugin_protocol::{HostMode, Manifest, SyncPage, SyncRequest, MODE_WORDS};
use smithagents_server::engine::container::{InFlight, Labels, Limits};
use smithagents_server::engine::lookup::EngineLookup;
use smithagents_server::engine::ContainerEngine;
use smithagents_server::events::EventBus;
use smithagents_server::harness::programs::Programs;
use smithagents_server::harness::{
    ContainerRun, Harness, HarnessError, HarnessEvent, StructuredRequest, TurnPlace, TurnRequest,
};
use smithagents_server::plugins::{
    embedded_plugins, LoadedPlugin, ManagerConfig, Origin, PluginBackend, PluginManager,
};
use smithagents_server::programs::{
    unknown_version_sentence, MissingWhy, ProgramService, Unusable, REFUSES_FOR, USABLE_FOR,
};
use smithagents_server::secrets::AgentEnv;
use smithagents_server::store::Store;
use smithagents_server::tasks::TaskScope;
use smithagents_test_support::FakeDocker;
use tempfile::TempDir;
use tokio_util::sync::CancellationToken;

// ---------------------------------------------------------------------------
// Environment

/// A runtime that answers every sync with a contract error: no plugin here
/// is meant to sync.
struct Refusing;

#[async_trait]
impl PluginRuntime for Refusing {
    fn mode(&self) -> HostMode {
        HostMode::InProcess
    }

    async fn sync(&self, _call: CallHandle, _req: SyncRequest) -> Result<SyncPage, CallError> {
        Err(CallError::Contract {
            message: "these tests never sync".into(),
        })
    }
}

/// A manager over `plugins`, with a fresh in-memory store, no secrets and
/// `finder` for its commands.
async fn manager_of(plugins: Vec<LoadedPlugin>, finder: CommandFinder) -> PluginManager {
    PluginManager::start(
        Store::open_in_memory().await.unwrap(),
        EventBus::new(256),
        Arc::new(StaticSecrets(Default::default())),
        plugins,
        ManagerConfig {
            commands: finder,
            ..ManagerConfig::default()
        },
    )
    .await
    .unwrap()
}

/// A manager over the embedded plugins.
async fn manager(finder: CommandFinder) -> PluginManager {
    manager_of(embedded_plugins(), finder).await
}

/// The built-in plugin of the manifest `text`, with a [`Refusing`] runtime
/// and no icons or notes.
fn builtin(text: &str) -> LoadedPlugin {
    LoadedPlugin {
        manifest: Manifest::parse(text).unwrap(),
        origin: Origin::Builtin,
        backend: Ok(PluginBackend::Code(Arc::new(Refusing))),
        icons: Vec::new(),
        notes: Vec::new(),
    }
}

/// A made-up agent provider: one command `<id>-cli` (label `<id> CLI`,
/// `min_version = "1.0.0"`), `[provides.agent]` naming `variables` and
/// `folder`, and a binding to `adapter`.
fn agent(id: &str, adapter: &str, variables: &[&str], folder: Option<&str>) -> String {
    let vars = variables
        .iter()
        .map(|v| format!("\"{v}\""))
        .collect::<Vec<_>>()
        .join(", ");
    let folder = folder
        .map(|f| format!("sign_in_folder = \"{f}\"\n"))
        .unwrap_or_default();
    format!(
        "id = \"{id}\"\nname = \"Agent {id}\"\nversion = \"0.1.0\"\ncontract = 1\nhost = \"in-process\"\n\n\
         [[commands]]\nname = \"{id}-cli\"\nlabel = \"{id} CLI\"\nmin_version = \"1.0.0\"\n\n\
         [provides.agent]\nsign_in_variables = [{vars}]\n{folder}\n\
         [provides.agent.command]\nadapter = \"{adapter}\"\ncommand = \"{id}-cli\"\n"
    )
}

/// A made-up built-in agent provider `id` bound to `adapter`; its sign-in
/// variable is `<ID>_KEY`.
fn provider(id: &str, adapter: &str) -> LoadedPlugin {
    let key = format!("{}_KEY", id.to_uppercase());
    builtin(&agent(id, adapter, &[&key], None))
}

/// Captured log output.
#[derive(Clone, Default)]
struct Logs(Arc<Mutex<Vec<u8>>>);

impl std::io::Write for Logs {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl Logs {
    fn text(&self) -> String {
        String::from_utf8_lossy(&self.0.lock().unwrap()).into_owned()
    }
}

/// Everything this test binary logs, from every test. Global on purpose: a
/// subscriber set for one thread misses events whose call site another
/// test's thread reached first (tracing caches the interest per call site).
/// Shared by every test, so a test asserts only that a line of its own is
/// there, never that a line is absent from the whole log.
fn logs() -> &'static Logs {
    static LOGS: std::sync::OnceLock<Logs> = std::sync::OnceLock::new();
    LOGS.get_or_init(|| {
        let logs = Logs::default();
        let sink = logs.clone();
        let subscriber = tracing_subscriber::fmt()
            .with_writer(move || sink.clone())
            .with_ansi(false)
            .with_max_level(tracing::Level::TRACE)
            .finish();
        tracing::subscriber::set_global_default(subscriber).expect("the only global subscriber");
        logs
    })
}

/// Writes an executable stand-in `name` into `bin` (over an older one):
/// `--version` prints `version_line` and appends `version` to
/// `<bin>/<name>.runs`; anything else appends `run`.
fn stand_in(bin: &Path, name: &str, version_line: &str) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let path = bin.join(name);
    let runs = bin.join(format!("{name}.runs"));
    let body = format!(
        "#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then\n  echo version >> '{runs}'\n  echo '{version_line}'\nelse\n  echo run >> '{runs}'\nfi\n",
        runs = runs.display(),
    );
    std::fs::write(&path, body).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    path
}

/// What the stand-in `name` of `bin` was asked, one word per run, in order;
/// none when it never ran.
fn runs_of(bin: &Path, name: &str) -> Vec<String> {
    std::fs::read_to_string(bin.join(format!("{name}.runs")))
        .map(|text| text.lines().map(str::to_owned).collect())
        .unwrap_or_default()
}

/// Keeps a paused tokio clock still while held: tokio does not auto-advance
/// it while a blocking task runs, so it moves only when a test calls
/// `advance`.
struct Frozen {
    _release: std::sync::mpsc::Sender<()>,
}

fn freeze() -> Frozen {
    let (tx, rx) = std::sync::mpsc::channel::<()>();
    tokio::task::spawn_blocking(move || {
        let _ = rx.recv();
    });
    Frozen { _release: tx }
}

// ---------------------------------------------------------------------------
// The states

#[tokio::test]
async fn a_program_found_and_new_enough_runs_the_file_found() {
    let bin = TempDir::new().unwrap();
    let claude = stand_in(bin.path(), "claude", "2.1.332 (Claude Code)");
    let programs = ProgramService::new(manager(CommandFinder::new(vec![bin.path().into()])).await);
    let run = programs.runnable(AgentProgram::ClaudeCode).await.unwrap();
    assert_eq!(
        (run.file, run.version),
        (claude, Some(semver::Version::new(2, 1, 332)))
    );
    assert_eq!((run.fixed_env, run.default_model), (vec![], None));
    let rule = run.rules.rule(AgentProgram::ClaudeCode).unwrap();
    assert_eq!(
        rule.variables,
        CLAUDE_CODE_SIGN_IN_VARIABLES.map(String::from).to_vec()
    );
    assert_eq!(
        run.rules.program_of("CODEX_HOME"),
        Some(AgentProgram::Codex)
    );
    assert_eq!(
        run.rules.program_of("GEMINI_API_KEY"),
        Some(AgentProgram::Agy)
    );
    // Trusted a minute: a second run checks nothing.
    programs.runnable(AgentProgram::ClaudeCode).await.unwrap();
    assert_eq!(runs_of(bin.path(), "claude"), ["version"]);
}

#[tokio::test]
async fn each_state_refuses_with_its_sentence() {
    let bin = TempDir::new().unwrap();
    let finder = || CommandFinder::new(vec![bin.path().into()]);
    let refused = |finder: CommandFinder| async move {
        ProgramService::new(manager(finder).await)
            .runnable(AgentProgram::ClaudeCode)
            .await
            .unwrap_err()
    };
    // missing, looked up by name, installable
    let missing = refused(finder()).await;
    assert_eq!(missing.for_message(), "Claude Code is not installed on this runtime: no claude where the daemon looks for it. Install it in Settings, Agent defaults, then Check again there.");
    assert_eq!(missing.for_start(), missing.for_message());
    // a flag's file that is not there
    let gone = bin.path().join("nothing");
    let flagged = refused(finder().with_override(
        "claude",
        CommandOverride {
            flag: "--claude-bin".into(),
            to: OverrideTo::Path(gone.clone()),
        },
    ))
    .await;
    assert_eq!(flagged.for_message(), format!("Claude Code is not installed on this runtime: nothing can run at {}, which the daemon was given with --claude-bin. Install it there, then Check again in Settings, Agent defaults.", gone.display()));
    // a flag's name that is not found: by hand
    let named = refused(finder().with_override(
        "claude",
        CommandOverride {
            flag: "--claude-bin".into(),
            to: OverrideTo::Name("claude-dev".into()),
        },
    ))
    .await;
    assert_eq!(named.for_message(), "Claude Code is not installed on this runtime: no claude-dev where the daemon looks for it. Install it there by hand (https://code.claude.com/docs/en/setup), then Check again in Settings, Agent defaults.");
    // too old
    stand_in(bin.path(), "claude", "2.1.330 (Claude Code)");
    let old = refused(finder()).await;
    assert_eq!(old.for_message(), "Claude Code 2.1.330 is older than 2.1.331, the oldest version SmithAgents works with. Update it on this runtime, then Check again in Settings, Agent defaults.");
    assert_eq!(old.for_polish(), old.for_message());
    // turned off
    stand_in(bin.path(), "claude", "2.1.332 (Claude Code)");
    let m = manager(finder()).await;
    m.set_enabled("claude-code", false).await.unwrap();
    let off = ProgramService::new(m)
        .runnable(AgentProgram::ClaudeCode)
        .await
        .unwrap_err();
    assert_eq!(off.for_message(), "Claude Code is turned off on this runtime (its plugin, claude-code, is disabled), so this agent cannot run until it is turned on again. Turn the plugin on, then send again.");
    assert_eq!(off.for_start(), "Claude Code is turned off on this runtime (its plugin, claude-code, is disabled). The intent starts once the plugin is turned on.");
    assert_eq!(
        off.for_polish(),
        "Claude Code is turned off on this runtime (its plugin, claude-code, is disabled)."
    );
    assert_eq!(off.for_new_agent(), "Claude Code is turned off on this runtime, so a new agent cannot be given it. Turn its plugin on, or choose another program.");
    assert_eq!(
        runs_of(bin.path(), "claude"),
        ["version"],
        "only the old one ran: a turned-off program is not checked"
    );
}

#[tokio::test]
async fn a_command_with_no_install_url_and_no_mise_package_is_installed_by_hand() {
    // A made-up provider: its command has neither.
    let bin = TempDir::new().unwrap();
    let programs = ProgramService::new(
        manager_of(
            vec![provider("plain", "claude_code")],
            CommandFinder::new(vec![bin.path().into()]),
        )
        .await,
    );
    let refused = programs
        .runnable(AgentProgram::ClaudeCode)
        .await
        .unwrap_err();
    assert_eq!(
        refused,
        Unusable::Missing {
            program: AgentProgram::ClaudeCode,
            why: MissingWhy::NotFound {
                command: "plain-cli".into(),
                installable: false,
                install_url: None,
            },
        }
    );
    assert_eq!(refused.for_message(), "Claude Code is not installed on this runtime: no plain-cli where the daemon looks for it. Install it there by hand, then Check again in Settings, Agent defaults.");
}

#[tokio::test]
async fn agy_and_codex_are_unsupported_and_never_run() {
    let bin = TempDir::new().unwrap();
    stand_in(bin.path(), "agy", "1.5.18");
    stand_in(bin.path(), "codex", "codex-cli 0.151.0");
    let programs = ProgramService::new(manager(CommandFinder::new(vec![bin.path().into()])).await);
    for (program, sentence) in [
        (AgentProgram::Agy, "This daemon cannot run agy yet."),
        (AgentProgram::Codex, "This daemon cannot run Codex yet."),
    ] {
        let refused = programs.runnable(program).await.unwrap_err();
        assert_eq!(
            (refused.for_message(), refused.for_polish()),
            (sentence.to_owned(), sentence.to_owned())
        );
    }
    assert!(runs_of(bin.path(), "agy").is_empty() && runs_of(bin.path(), "codex").is_empty());
}

#[tokio::test]
async fn a_program_refused_under_the_guard_says_no_check_time() {
    // agy and Codex are refused as unsupported, and under the guard nothing
    // of theirs is looked up: no check time either, as for Claude Code.
    let bin = TempDir::new().unwrap();
    stand_in(bin.path(), "claude", "2.1.332 (Claude Code)");
    let finder = CommandFinder::new(vec![bin.path().into()])
        .never_looked_up("agy")
        .never_looked_up("codex");
    let m = manager(finder).await;
    m.list().await; // a plugin list holds an answer for each plugin
    let service = ProgramService::new(m);
    let status = checked(&service, bin.path()).await;
    for program in &status.programs[1..] {
        assert_eq!(program.state, ProgramState::Unsupported);
        assert!(program.checked_at.is_none(), "{program:?}");
    }
    assert!(status.programs[0].checked_at.is_some());
}

#[tokio::test]
async fn under_the_guard_nothing_is_looked_up_or_run() {
    const GUARD: &str = "Claude Code does not run here: this daemon was started with SMITHAGENTS_NO_PROGRAM_LOOKUP=1 and no --claude-bin (the repository sets that variable for everything cargo runs). Start it with SMITHAGENTS_NO_PROGRAM_LOOKUP=0 to run Claude Code.";
    // The built-in provider: its sentence, and nothing run. No assertion on the log here.
    let bin = TempDir::new().unwrap();
    stand_in(bin.path(), "claude", "2.1.332 (Claude Code)");
    let guarded = CommandFinder::new(vec![bin.path().into()]).never_looked_up("claude");
    let refused = ProgramService::new(manager(guarded).await)
        .runnable(AgentProgram::ClaudeCode)
        .await
        .unwrap_err();
    assert_eq!(
        refused,
        Unusable::Missing {
            program: AgentProgram::ClaudeCode,
            why: MissingWhy::Guarded {
                flag: "--claude-bin"
            }
        }
    );
    assert_eq!(refused.for_message(), GUARD);
    assert_eq!(
        (
            refused.for_start(),
            refused.for_polish(),
            refused.for_new_agent()
        ),
        (GUARD.to_owned(), GUARD.to_owned(), GUARD.to_owned())
    );
    assert!(!refused.for_message().contains("not installed"));
    assert!(runs_of(bin.path(), "claude").is_empty(), "nothing ran");
    // "Nothing was looked up", by a line of this test's own: a made-up
    // provider of Claude Code's adapter, alone in its manager, whose id no
    // other test of this binary has.
    let logs = logs();
    let bin = TempDir::new().unwrap();
    stand_in(bin.path(), "guarded-cli", "1.2.3");
    let finder = CommandFinder::new(vec![bin.path().into()]).never_looked_up("guarded-cli");
    let m = manager_of(vec![provider("guarded", "claude_code")], finder).await;
    let service = ProgramService::new(m.clone());
    for _ in 0..2 {
        assert_eq!(
            service
                .runnable(AgentProgram::ClaudeCode)
                .await
                .unwrap_err()
                .for_message(),
            GUARD
        );
    }
    m.list().await; // a status read under the guard
    assert!(runs_of(bin.path(), "guarded-cli").is_empty(), "nothing ran");
    assert!(
        !logs
            .text()
            .contains(&format!("{AGENT_COMMAND_LOOKED_UP} plugin=guarded")),
        "{}",
        logs.text()
    );
}

#[tokio::test]
async fn a_version_that_cannot_be_read_runs_with_one_warning() {
    // A made-up provider, so the warning counted is this test's own.
    let logs = logs();
    let bin = TempDir::new().unwrap();
    let file = stand_in(bin.path(), "mute-cli", "a build of its own");
    let programs = ProgramService::new(
        manager_of(
            vec![provider("mute", "claude_code")],
            CommandFinder::new(vec![bin.path().into()]),
        )
        .await,
    );
    for _ in 0..2 {
        let run = programs.runnable(AgentProgram::ClaudeCode).await.unwrap();
        assert_eq!((run.file, run.version), (file.clone(), None));
    }
    assert_eq!(
        unknown_version_sentence(AgentProgram::ClaudeCode),
        "Claude Code did not say its version; SmithAgents runs it anyway."
    );
    let own: Vec<String> = logs
        .text()
        .lines()
        .filter(|l| {
            l.contains("Claude Code did not say its version; SmithAgents runs it anyway.")
                && l.contains("plugin=mute")
        })
        .map(str::to_owned)
        .collect();
    assert_eq!(own.len(), 1, "once for the two runs: {own:?}");
    assert!(
        own[0].contains("WARN") && !own[0].contains(&bin.path().display().to_string()),
        "at warn, and no path: {own:?}"
    );
}

#[tokio::test]
async fn turned_off_is_said_only_of_a_disabled_plugin() {
    let bin = TempDir::new().unwrap();
    stand_in(bin.path(), "stopped-cli", "1.2.3");
    let m = manager_of(
        vec![provider("stopped", "claude_code")],
        CommandFinder::new(vec![bin.path().into()]),
    )
    .await;
    let programs = ProgramService::new(m.clone());
    assert!(!m.view().disabled("stopped") && !m.view().disabled("no-such-plugin"));
    m.set_enabled("stopped", false).await.unwrap();
    assert!(m.view().disabled("stopped"));
    assert!(matches!(
        programs.runnable(AgentProgram::ClaudeCode).await,
        Err(Unusable::TurnedOff { .. })
    ));
    // Enabled again, and the manager shut down: its commands may not run,
    // and no plugin is disabled.
    m.set_enabled("stopped", true).await.unwrap();
    m.shutdown().await;
    let refused = programs
        .runnable(AgentProgram::ClaudeCode)
        .await
        .unwrap_err();
    assert_eq!(
        refused.for_message(),
        "This daemon cannot run Claude Code yet."
    );
    assert_eq!(refused.for_new_agent(), refused.for_message());
}

#[tokio::test]
async fn a_program_installed_after_a_refusal_runs_once_ten_seconds_have_passed() {
    let bin = TempDir::new().unwrap();
    let programs = ProgramService::new(manager(CommandFinder::new(vec![bin.path().into()])).await);
    assert!(programs.runnable(AgentProgram::ClaudeCode).await.is_err());
    stand_in(bin.path(), "claude", "2.1.332 (Claude Code)");
    assert!(
        programs.runnable(AgentProgram::ClaudeCode).await.is_err(),
        "the refusal is 10 s fresh"
    );
    // The manager's clock (`tokio::time::Instant`) is what ages the answer.
    tokio::time::pause();
    tokio::time::advance(REFUSES_FOR + Duration::from_secs(1)).await;
    tokio::time::resume();
    assert!(programs.runnable(AgentProgram::ClaudeCode).await.is_ok());
}

// ---------------------------------------------------------------------------
// The status, and the check that fills it

/// `service.check()` with git run by a stand-in of the test's own, never
/// this computer's: `<dir>/git`, whose `--version` prints `git version 2.47.1`.
async fn checked(service: &ProgramService, dir: &Path) -> ProgramsStatus {
    let git = stand_in(dir, "git", "git version 2.47.1");
    smithagents_server::git::with_git_program(git, service.check()).await
}

// ---------------------------------------------------------------------------
// `programs_updated`

/// A manager over the embedded plugins that publishes on `bus`.
async fn manager_on(bus: &EventBus, finder: CommandFinder) -> PluginManager {
    PluginManager::start(
        Store::open_in_memory().await.unwrap(),
        bus.clone(),
        Arc::new(StaticSecrets(Default::default())),
        embedded_plugins(),
        ManagerConfig {
            commands: finder,
            ..ManagerConfig::default()
        },
    )
    .await
    .unwrap()
}

/// The next `programs_updated` within 60 s, other events skipped.
async fn next_programs_updated(events: &mut tokio::sync::broadcast::Receiver<Event>) {
    tokio::time::timeout(Duration::from_secs(60), async {
        loop {
            if let Ok(Event {
                kind: EventKind::ProgramsUpdated {},
                ..
            }) = events.recv().await
            {
                return;
            }
        }
    })
    .await
    .expect("a programs_updated within 60 s");
}

/// Whether no `programs_updated` is waiting now. The publishing is done in
/// the caller's task before its call returns, so nothing can be on its way.
fn no_programs_updated(events: &mut tokio::sync::broadcast::Receiver<Event>) -> bool {
    loop {
        match events.try_recv() {
            Ok(Event {
                kind: EventKind::ProgramsUpdated {},
                ..
            }) => return false,
            Ok(_) | Err(tokio::sync::broadcast::error::TryRecvError::Lagged(_)) => {}
            Err(_) => return true,
        }
    }
}

#[tokio::test]
async fn a_change_of_the_engine_s_status_is_published_as_any_other_change_is() {
    use smithagents_core::agent::Isolation;
    use smithagents_core::intent::{AgentDefaults, IsolationSettings};
    use smithagents_server::engine::lookup::EngineLookup;
    use smithagents_server::engine::ContainerEngine;
    let (bin, engine_dir) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    let fake = smithagents_test_support::FakeDocker::new(engine_dir.path());
    let bus = EventBus::new(64);
    let store = Store::open_in_memory().await.unwrap();
    let service =
        ProgramService::new(manager_on(&bus, CommandFinder::new(vec![bin.path().into()])).await)
            .with_engine(ContainerEngine::new(
                EngineLookup::flagged(fake.file()),
                store.clone(),
            ));
    let mut events = bus.subscribe(None).unwrap().live;
    let _handle = service.start(bus.clone(), CancellationToken::new());
    next_programs_updated(&mut events).await;
    // Nothing wanted: a check changes git's state, and the engine stays unknown.
    checked(&service, bin.path()).await;
    tokio::task::yield_now().await;
    while !no_programs_updated(&mut events) {}
    let defaults = AgentDefaults {
        isolation: IsolationSettings {
            default: Isolation::Container,
            ..IsolationSettings::default()
        },
        ..AgentDefaults::default()
    };
    store
        .set_setting("agent_defaults", &defaults)
        .await
        .unwrap();
    // A read settles that the engine is wanted and runs nothing: still unknown, no event.
    service.status().await;
    assert!(no_programs_updated(&mut events), "unknown stays unknown");
    assert!(fake.calls().is_empty());
    let status = checked(&service, bin.path()).await;
    assert_eq!(
        status.container_engine.state,
        smithagents_core::program::EngineState::Ready
    );
    next_programs_updated(&mut events).await;
    // Nothing changed since: the same check publishes nothing.
    checked(&service, bin.path()).await;
    tokio::task::yield_now().await;
    assert!(no_programs_updated(&mut events), "no change, no event");
}

#[tokio::test]
async fn a_build_s_start_and_its_end_are_published() {
    use smithagents_core::agent::Isolation;
    use smithagents_core::intent::{AgentDefaults, IsolationSettings};
    use smithagents_core::program::ImageState;
    let (bin, engine_dir) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    let fake = FakeDocker::new(engine_dir.path());
    fake.set("images", "");
    let bus = EventBus::new(64);
    let store = Store::open_in_memory().await.unwrap();
    let defaults = AgentDefaults {
        isolation: IsolationSettings {
            default: Isolation::Container,
            ..IsolationSettings::default()
        },
        ..AgentDefaults::default()
    };
    store
        .set_setting("agent_defaults", &defaults)
        .await
        .unwrap();
    let service =
        ProgramService::new(manager_on(&bus, CommandFinder::new(vec![bin.path().into()])).await)
            .with_engine(ContainerEngine::new(
                EngineLookup::flagged(fake.file()),
                store.clone(),
            ));
    let mut events = bus.subscribe(None).unwrap().live;
    let _handle = service.start(bus.clone(), CancellationToken::new());
    next_programs_updated(&mut events).await;
    let before = checked(&service, bin.path()).await;
    assert_eq!(
        before.container_engine.image.unwrap().state,
        ImageState::Missing
    );
    tokio::task::yield_now().await;
    while !no_programs_updated(&mut events) {}
    let tasks = TaskScope::new();
    let started = service
        .build_image(&tasks, engine_dir.path().to_path_buf())
        .await
        .unwrap_or_else(|e| panic!("the build was refused: {e:?}"));
    assert_eq!(
        started.container_engine.image.unwrap().state,
        ImageState::Building
    );
    // Building, then present after the build's own check.
    next_programs_updated(&mut events).await;
    next_programs_updated(&mut events).await;
    assert_eq!(
        service.status().await.container_engine.image.unwrap().state,
        ImageState::Present
    );
    assert!(
        tasks.shutdown(Duration::from_secs(5)).await,
        "the build's task ended"
    );
}

#[tokio::test]
async fn programs_updated_is_published_on_a_change_only() {
    let bin = TempDir::new().unwrap();
    stand_in(bin.path(), "claude", "2.1.332 (Claude Code)");
    let bus = EventBus::new(64);
    let m = manager_on(&bus, CommandFinder::new(vec![bin.path().into()])).await;
    let service = ProgramService::new(m.clone());
    let mut events = bus.subscribe(None).unwrap().live;
    let _handle = service.start(bus.clone(), CancellationToken::new());
    // The start's check: unchecked to ok.
    next_programs_updated(&mut events).await;
    // The first check a person asks for checks git too, which the start did
    // not: git's line goes from unchecked to ok, and that is a change.
    checked(&service, bin.path()).await;
    next_programs_updated(&mut events).await;
    assert_eq!(service.status().await.git.state, GitState::Ok);
    // The same answers again: nothing.
    checked(&service, bin.path()).await;
    service.status().await;
    tokio::task::yield_now().await;
    assert!(no_programs_updated(&mut events), "the same answer again");
    m.set_enabled("claude-code", false).await.unwrap();
    // Ok to turned_off.
    next_programs_updated(&mut events).await;
    assert_eq!(
        service.status().await.programs[0].state,
        ProgramState::TurnedOff
    );
}

#[tokio::test]
async fn a_program_installed_by_hand_is_published_when_a_message_finds_it() {
    let bin = TempDir::new().unwrap();
    let bus = EventBus::new(64);
    let service =
        ProgramService::new(manager_on(&bus, CommandFinder::new(vec![bin.path().into()])).await);
    let mut events = bus.subscribe(None).unwrap().live;
    let _handle = service.start(bus.clone(), CancellationToken::new());
    // Nothing to find: the start's check ends in `missing`, a change from
    // unchecked.
    next_programs_updated(&mut events).await;
    assert!(service.runnable(AgentProgram::ClaudeCode).await.is_err());
    tokio::task::yield_now().await;
    assert!(no_programs_updated(&mut events), "still missing");
    stand_in(bin.path(), "claude", "2.1.332 (Claude Code)");
    tokio::time::pause();
    tokio::time::advance(REFUSES_FOR + Duration::from_secs(1)).await;
    tokio::time::resume();
    // No `check`, no plugin event: the run's own refresh finds it.
    assert!(service.runnable(AgentProgram::ClaudeCode).await.is_ok());
    next_programs_updated(&mut events).await;
    assert_eq!(service.status().await.programs[0].state, ProgramState::Ok);
}

#[tokio::test]
async fn a_turn_that_finds_no_file_fails_at_once_and_the_program_is_checked_again() {
    let (bin, records) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    let claude = wrapped_claude(bin.path(), records.path());
    let bus = EventBus::new(64);
    let service =
        ProgramService::new(manager_on(&bus, CommandFinder::new(vec![bin.path().into()])).await);
    let mut events = bus.subscribe(None).unwrap().live;
    let _handle = service.start(bus.clone(), CancellationToken::new());
    next_programs_updated(&mut events).await;
    assert!(service.runnable(AgentProgram::ClaudeCode).await.is_ok());
    let programs = Programs::new(service.clone(), TaskScope::new());
    std::fs::remove_file(&claude).unwrap();
    let cwd = TempDir::new().unwrap();
    // Two turns at once: both fail at once, and one re-check follows. The
    // first finds no file (`Spawn`); the second reads the answer either
    // before the first one's re-check forgets it (`Spawn` too) or after
    // (`ProgramUnavailable`, the answer then missing): both are allowed,
    // whichever the schedule gives.
    let (a, b) = tokio::join!(
        programs.run_turn(turn(AgentProgram::ClaudeCode, cwd.path())),
        programs.run_turn(turn(AgentProgram::ClaudeCode, cwd.path())),
    );
    for result in [a, b] {
        assert!(
            matches!(
                result,
                Err(HarnessError::Spawn(_) | HarnessError::ProgramUnavailable { .. })
            ),
            "{:?}",
            result.err()
        );
    }
    next_programs_updated(&mut events).await;
    assert_eq!(
        service.status().await.programs[0].state,
        ProgramState::Missing
    );
    tokio::task::yield_now().await;
    assert!(no_programs_updated(&mut events), "one change, one event");
}

#[tokio::test]
async fn the_status_runs_nothing_and_says_unchecked_until_a_check_ends() {
    let bin = TempDir::new().unwrap();
    stand_in(bin.path(), "claude", "2.1.332 (Claude Code)");
    // A stand-in codex too: a program this build cannot run is still checked
    // on request, and shown with what was found.
    let codex = stand_in(bin.path(), "codex", "codex-cli 0.151.0");
    let service = ProgramService::new(manager(CommandFinder::new(vec![bin.path().into()])).await);
    let read = service.status().await;
    assert_eq!(
        read.programs
            .iter()
            .map(|p| (p.program, p.state))
            .collect::<Vec<_>>(),
        [
            (AgentProgram::ClaudeCode, ProgramState::Unchecked),
            (AgentProgram::Agy, ProgramState::Unsupported),
            (AgentProgram::Codex, ProgramState::Unsupported)
        ]
    );
    assert_eq!(read.git.state, GitState::Unchecked);
    assert!(
        runs_of(bin.path(), "claude").is_empty(),
        "a status read runs nothing"
    );
    let checked = checked(&service, bin.path()).await;
    let found = &checked.programs[2];
    assert_eq!(
        (
            found.state,
            found.path.as_deref(),
            found.version.as_deref(),
            found.message.as_deref()
        ),
        (
            ProgramState::Unsupported,
            codex.to_str(),
            Some("0.151.0"),
            Some("This daemon cannot run Codex yet.")
        )
    );
    assert_eq!(
        (checked.git.state, checked.git.version.as_deref()),
        (GitState::Ok, Some("2.47.1"))
    );
    assert_eq!(checked.git.path.as_deref(), bin.path().join("git").to_str());
    let claude = &checked.programs[0];
    assert_eq!(
        (
            claude.state,
            claude.version.as_deref(),
            claude.minimum.as_deref()
        ),
        (ProgramState::Ok, Some("2.1.332"), Some("2.1.331"))
    );
    assert_eq!(
        claude.path.as_deref(),
        Some(bin.path().join("claude").to_str().unwrap())
    );
    assert_eq!(
        (
            claude.plugin_id.as_deref(),
            claude.command.as_deref(),
            claude.message.as_deref()
        ),
        (Some("claude-code"), Some("claude"), None)
    );
    assert!(claude.installable && claude.checked_at.is_some());
    assert_eq!(
        service.status().await.programs[0],
        checked.programs[0],
        "the held answer"
    );
}

#[test]
fn only_claude_code_declares_ask_or_plan() {
    let ids: Vec<String> = embedded_plugins()
        .iter()
        .filter(|plugin| {
            plugin
                .manifest
                .provides()
                .agent
                .as_ref()
                .is_some_and(|role| {
                    role.mode_words()
                        .iter()
                        .any(|word| *word == "ask" || *word == "plan")
                })
        })
        .map(|plugin| plugin.manifest.id().to_string())
        .collect();
    assert_eq!(ids, ["claude-code"]);
}

#[tokio::test]
async fn each_program_s_status_lists_its_modes() {
    let want = |program| match program {
        AgentProgram::ClaudeCode => vec![TurnMode::Ask, TurnMode::Plan, TurnMode::Agent],
        _ => vec![TurnMode::Agent],
    };
    let bin = TempDir::new().unwrap();
    let finder = || CommandFinder::new(vec![bin.path().into()]);
    // Nothing checked yet, then nothing found.
    let service = ProgramService::new(manager(finder()).await);
    let unchecked = service.status().await;
    let missing = checked(&service, bin.path()).await;
    // Each one installed.
    stand_in(bin.path(), "claude", "2.1.332 (Claude Code)");
    stand_in(bin.path(), "agy", "1.5.18");
    stand_in(bin.path(), "codex", "codex-cli 0.151.0");
    let service = ProgramService::new(manager(finder()).await);
    let installed = checked(&service, bin.path()).await;
    for program in AgentProgram::ALL {
        assert_eq!(service.modes_of(program), want(program), "{program:?}");
    }
    // Each one turned off.
    let m = manager(finder()).await;
    for id in ["claude-code", "agy", "codex"] {
        m.set_enabled(id, false).await.unwrap();
    }
    let off = ProgramService::new(m).status().await;
    let mut states = Vec::new();
    for status in [unchecked, missing, installed, off] {
        for p in &status.programs {
            assert_eq!(p.modes, want(p.program), "{:?} {:?}", p.program, p.state);
            states.push((p.program, p.state));
        }
    }
    for state in [
        ProgramState::Unchecked,
        ProgramState::Missing,
        ProgramState::Ok,
        ProgramState::TurnedOff,
    ] {
        assert!(
            states.contains(&(AgentProgram::ClaudeCode, state)),
            "{state:?}"
        );
    }
    for program in [AgentProgram::Agy, AgentProgram::Codex] {
        for state in [ProgramState::Unsupported, ProgramState::TurnedOff] {
            assert!(states.contains(&(program, state)), "{program:?} {state:?}");
        }
    }

    // With no agent provider, Agent alone.
    let none = ProgramService::new(manager_of(Vec::new(), finder()).await);
    for program in AgentProgram::ALL {
        assert_eq!(none.modes_of(program), [TurnMode::Agent], "{program:?}");
    }
    for p in none.status().await.programs {
        assert_eq!(
            (p.state, p.modes),
            (ProgramState::Unsupported, vec![TurnMode::Agent]),
            "{:?}",
            p.program
        );
    }
}

#[tokio::test]
async fn a_manifest_naming_every_mode_word_gives_every_mode() {
    // The manifest's mode words and the daemon's modes are two lists: a
    // manifest that names every word of the daemon's gives back every mode.
    let words = TurnMode::ALL
        .map(|mode| format!("\"{}\"", mode.word()))
        .join(", ");
    let text = agent("every", "claude_code", &["EVERY_KEY"], None).replace(
        "[provides.agent]\n",
        &format!("[provides.agent]\nmodes = [{words}]\n"),
    );
    let m = manager_of(vec![builtin(&text)], CommandFinder::new(Vec::new())).await;
    let providers = m.agent_providers();
    assert_eq!(providers.len(), 1, "{text}");
    assert_eq!(providers[0].modes(), TurnMode::ALL);
    // And the other way: every word a manifest may name is one of the
    // daemon's modes.
    for word in MODE_WORDS {
        assert!(
            TurnMode::ALL.iter().any(|mode| mode.word() == word),
            "{word} is no mode of the daemon's"
        );
    }
}

#[tokio::test]
async fn installable_is_false_under_a_flag_or_the_guard() {
    let bin = TempDir::new().unwrap();
    let flagged = CommandFinder::new(vec![bin.path().into()]).with_override(
        "claude",
        CommandOverride {
            flag: "--claude-bin".into(),
            to: OverrideTo::Path(bin.path().join("nothing")),
        },
    );
    let status = checked(&ProgramService::new(manager(flagged).await), bin.path()).await;
    assert_eq!(
        (status.programs[0].state, status.programs[0].installable),
        (ProgramState::Missing, false)
    );
    let guarded = CommandFinder::new(vec![bin.path().into()]).never_looked_up("claude");
    let status = checked(&ProgramService::new(manager(guarded).await), bin.path()).await;
    assert_eq!(
        (
            status.programs[0].state,
            status.programs[0].installable,
            status.programs[0].checked_at
        ),
        (ProgramState::Missing, false, None)
    );
    assert!(status.programs[0]
        .message
        .as_deref()
        .unwrap()
        .starts_with("Claude Code does not run here:"));
}

#[tokio::test]
async fn git_is_checked_only_on_request_and_never_this_computer_s() {
    let bin = TempDir::new().unwrap();
    let service = ProgramService::new(manager(CommandFinder::new(vec![bin.path().into()])).await);
    assert_eq!(service.status().await.git.state, GitState::Unchecked);

    // A git that nothing made: missing, with the sentence and nothing else.
    let nothing = bin.path().join("nothing-here");
    let missing = smithagents_server::git::with_git_program(nothing, service.check())
        .await
        .git;
    assert_eq!(missing.state, GitState::Missing);
    assert_eq!(
        missing.message.as_deref(),
        Some("git is not installed on this runtime: no git on the daemon's PATH. Agents need it for every repository that is not a plain folder. Install it there with the system's own installer, then Check again in Settings, Agent defaults.")
    );
    assert_eq!((&missing.path, &missing.version), (&None, &None));
    assert!(missing.checked_at.is_some());
    assert_eq!(service.status().await.git, missing, "what the check found");

    // A git that says its version.
    let ok = checked(&service, bin.path()).await.git;
    assert_eq!(
        (ok.state, ok.version.as_deref(), ok.message.as_deref()),
        (GitState::Ok, Some("2.47.1"), None)
    );
    assert_eq!(ok.path.as_deref(), bin.path().join("git").to_str());
    assert_eq!(service.status().await.git, ok);
    assert_eq!(
        runs_of(bin.path(), "git"),
        ["version"],
        "one check, one run"
    );

    // A git that ran and printed a line with no version in it still runs.
    let own = TempDir::new().unwrap();
    let odd = stand_in(own.path(), "git", "git, a build of its own");
    let found = smithagents_server::git::with_git_program(odd.clone(), service.check())
        .await
        .git;
    assert_eq!(
        (found.state, found.version, found.message),
        (GitState::Ok, None, None)
    );
    assert_eq!(found.path.as_deref(), odd.to_str());
    assert_eq!(runs_of(own.path(), "git"), ["version"]);
    // The status after it runs nothing more.
    service.status().await;
    assert_eq!(runs_of(own.path(), "git"), ["version"]);
    assert_eq!(runs_of(bin.path(), "git"), ["version"]);

    // `program_file`: a value that holds `/` is that path; a relative one
    // comes back absolute.
    let given = bin.path().join("some").join("git");
    let seen = smithagents_server::git::with_git_program(given.clone(), async {
        smithagents_server::git::program_file()
    })
    .await;
    assert_eq!(seen, Some(given));
    let relative = smithagents_server::git::with_git_program(PathBuf::from("bin/git"), async {
        smithagents_server::git::program_file()
    })
    .await
    .unwrap();
    assert!(
        relative.is_absolute() && relative.ends_with("bin/git"),
        "{relative:?}"
    );
}

// ---------------------------------------------------------------------------
// The edge of the two limits: an answer is used only while it is younger
// than the limit, so one exactly that old asks again.

#[tokio::test]
async fn an_answer_exactly_usable_for_old_is_not_used() {
    let bin = TempDir::new().unwrap();
    stand_in(bin.path(), "claude", "2.1.332 (Claude Code)");
    let programs = ProgramService::new(manager(CommandFinder::new(vec![bin.path().into()])).await);
    tokio::time::pause();
    let _frozen = freeze();
    programs.runnable(AgentProgram::ClaudeCode).await.unwrap();
    tokio::time::advance(USABLE_FOR - Duration::from_millis(1)).await;
    programs.runnable(AgentProgram::ClaudeCode).await.unwrap();
    assert_eq!(
        runs_of(bin.path(), "claude"),
        ["version"],
        "1 ms short of the limit: used"
    );
    tokio::time::advance(Duration::from_millis(1)).await;
    programs.runnable(AgentProgram::ClaudeCode).await.unwrap();
    assert_eq!(
        runs_of(bin.path(), "claude"),
        ["version", "version"],
        "exactly the limit: asks again"
    );
}

#[tokio::test]
async fn a_refusal_exactly_refuses_for_old_asks_again() {
    let bin = TempDir::new().unwrap();
    let programs = ProgramService::new(manager(CommandFinder::new(vec![bin.path().into()])).await);
    tokio::time::pause();
    let _frozen = freeze();
    assert!(programs.runnable(AgentProgram::ClaudeCode).await.is_err());
    stand_in(bin.path(), "claude", "2.1.332 (Claude Code)");
    tokio::time::advance(REFUSES_FOR - Duration::from_millis(1)).await;
    assert!(
        programs.runnable(AgentProgram::ClaudeCode).await.is_err(),
        "1 ms short of the limit: still refused"
    );
    tokio::time::advance(Duration::from_millis(1)).await;
    assert!(
        programs.runnable(AgentProgram::ClaudeCode).await.is_ok(),
        "exactly the limit: checks again"
    );
}

// ---------------------------------------------------------------------------
// The seam: `Programs`

const FIXTURE: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/fixtures/claude_stream_hello.jsonl"
);

fn sh_quoted(value: &str) -> String {
    format!("'{}'", value.replace('\'', r"'\''"))
}

/// Writes `<bin>/claude`, a wrapper that exports the fixture, the record
/// files in `records` and `FAKE_CLAUDE_VERSION=2.1.332 (Claude Code)`, then
/// `exec`s fake-claude; `extra` is exported too. A `--version` is also
/// counted, one line in `<records>/versions`.
fn wrapped_claude_with(bin: &Path, records: &Path, extra: &[(&str, &str)]) -> PathBuf {
    wrapped_named_with(bin, "claude", records, extra)
}

/// [`wrapped_claude_with`] under the command name `name`.
fn wrapped_named_with(bin: &Path, name: &str, records: &Path, extra: &[(&str, &str)]) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let fake = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/bin/fake-claude");
    let mut script = String::from("#!/bin/sh\n");
    script.push_str(&format!(
        "if [ \"$1\" = \"--version\" ]; then echo version >> {}; fi\n",
        sh_quoted(records.join("versions").to_str().unwrap())
    ));
    let mut vars = vec![
        ("FAKE_CLAUDE_FIXTURE", FIXTURE.to_owned()),
        (
            "FAKE_CLAUDE_ARGS_FILE",
            records.join("args").to_str().unwrap().to_owned(),
        ),
        (
            "FAKE_CLAUDE_CWD_FILE",
            records.join("cwd").to_str().unwrap().to_owned(),
        ),
        ("FAKE_CLAUDE_VERSION", "2.1.332 (Claude Code)".to_owned()),
    ];
    vars.extend(extra.iter().map(|(k, v)| (*k, (*v).to_owned())));
    for (name, value) in vars {
        script.push_str(&format!("export {name}={}\n", sh_quoted(&value)));
    }
    script.push_str(&format!("exec {} \"$@\"\n", sh_quoted(fake)));
    let path = bin.join(name);
    std::fs::write(&path, script).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    path
}

fn wrapped_claude(bin: &Path, records: &Path) -> PathBuf {
    wrapped_claude_with(bin, records, &[])
}

fn turn(program: AgentProgram, cwd: &Path) -> TurnRequest {
    TurnRequest {
        program,
        prompt: "hello".into(),
        cwd: cwd.to_path_buf(),
        resume_session_id: None,
        model: None,
        effort: None,
        system_prompt_append: None,
        env: AgentEnv::default(),
        place: TurnPlace::Host,
        mode: TurnMode::Agent,
    }
}

fn structured(program: AgentProgram, cwd: &Path) -> StructuredRequest {
    StructuredRequest {
        program,
        prompt: "hello".into(),
        cwd: cwd.to_path_buf(),
        schema: serde_json::json!({"type": "object"}),
        model: None,
        effort: None,
        system_prompt_append: None,
        timeout: Duration::from_secs(10),
        env: AgentEnv::default(),
    }
}

#[tokio::test]
async fn the_seam_runs_the_file_the_check_found_with_the_pinned_command_line() {
    let (bin, records) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    wrapped_claude(bin.path(), records.path());
    let programs = Programs::new(
        ProgramService::new(manager(CommandFinder::new(vec![bin.path().into()])).await),
        TaskScope::new(),
    );
    let cwd = TempDir::new().unwrap();
    let events: Vec<_> = programs
        .run_turn(turn(AgentProgram::ClaudeCode, cwd.path()))
        .await
        .unwrap()
        .collect()
        .await;
    assert!(
        matches!(
            events.last(),
            Some(HarnessEvent::TurnCompleted {
                is_error: false,
                ..
            })
        ),
        "{events:?}"
    );
    let argv = std::fs::read_to_string(records.path().join("args")).unwrap();
    assert_eq!(
        argv.lines().collect::<Vec<_>>(),
        [
            "-p",
            "--output-format",
            "stream-json",
            "--verbose",
            "--include-partial-messages",
            "--dangerously-skip-permissions"
        ]
    );
    assert!(
        records.path().join("cwd").exists(),
        "the wrapper the check found ran"
    );
    for program in [AgentProgram::Agy, AgentProgram::Codex] {
        let err = programs
            .run_turn(turn(program, cwd.path()))
            .await
            .err()
            .unwrap();
        assert_eq!(
            err.to_string(),
            format!("This daemon cannot run {} yet.", program.name())
        );
    }
}

#[tokio::test]
async fn without_agent_providers_a_run_says_this_daemon_cannot_run_the_program_yet() {
    let programs = Programs::new(
        ProgramService::new(manager_of(vec![], CommandFinder::new(Vec::new())).await),
        TaskScope::new(),
    );
    let cwd = TempDir::new().unwrap();
    let err = programs
        .run_turn(turn(AgentProgram::ClaudeCode, cwd.path()))
        .await
        .err()
        .unwrap();
    assert!(matches!(
        err,
        HarnessError::ProgramUnavailable {
            program: AgentProgram::ClaudeCode,
            ..
        }
    ));
    assert_eq!(err.to_string(), "This daemon cannot run Claude Code yet.");
    let err = programs
        .run_structured(structured(AgentProgram::Codex, cwd.path()))
        .await
        .unwrap_err();
    assert_eq!(err.to_string(), "This daemon cannot run Codex yet.");
}

#[tokio::test]
async fn programs_refuses_a_mode_before_it_looks_for_the_program() {
    let bin = TempDir::new().unwrap();
    for (name, version_line) in [
        ("claude", "2.1.332 (Claude Code)"),
        ("agy", "1.5.18"),
        ("codex", "codex-cli 0.151.0"),
    ] {
        stand_in(bin.path(), name, version_line);
    }
    let programs = Programs::new(
        ProgramService::new(manager(CommandFinder::new(vec![bin.path().into()])).await),
        TaskScope::new(),
    );
    let cwd = TempDir::new().unwrap();
    let ask = TurnRequest {
        mode: TurnMode::Ask,
        ..turn(AgentProgram::Agy, cwd.path())
    };
    let err = programs.run_turn(ask).await.err().unwrap();
    // The mode's refusal, not the one agy gets for having no adapter.
    assert!(
        matches!(
            err,
            HarnessError::ModeRefused {
                sentence: MODE_UNSUPPORTED
            }
        ),
        "{err}"
    );
    assert_eq!(err.to_string(), MODE_UNSUPPORTED);
    for name in ["claude", "agy", "codex"] {
        assert!(runs_of(bin.path(), name).is_empty(), "{name} was run");
    }
}

#[tokio::test]
async fn under_the_guard_a_turn_and_a_pass_run_nothing_and_say_why() {
    let bin = TempDir::new().unwrap();
    stand_in(bin.path(), "claude", "2.1.332 (Claude Code)");
    let programs = Programs::new(
        ProgramService::new(
            manager(CommandFinder::new(vec![bin.path().into()]).never_looked_up("claude")).await,
        ),
        TaskScope::new(),
    );
    let cwd = TempDir::new().unwrap();
    let turn_err = programs
        .run_turn(turn(AgentProgram::ClaudeCode, cwd.path()))
        .await
        .err()
        .unwrap();
    let pass_err = programs
        .run_structured(structured(AgentProgram::ClaudeCode, cwd.path()))
        .await
        .unwrap_err();
    for err in [turn_err, pass_err] {
        assert!(
            err.to_string().starts_with("Claude Code does not run here: this daemon was started with SMITHAGENTS_NO_PROGRAM_LOOKUP=1"),
            "{err}"
        );
    }
    assert!(runs_of(bin.path(), "claude").is_empty());
}

#[tokio::test]
async fn a_pass_says_its_polish_sentence_when_the_plugin_is_turned_off() {
    let (bin, records) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    wrapped_claude(bin.path(), records.path());
    let m = manager(CommandFinder::new(vec![bin.path().into()])).await;
    let service = ProgramService::new(m.clone());
    let programs = Programs::new(service, TaskScope::new());
    let id = m
        .agent_providers()
        .into_iter()
        .find(|p| p.program() == Some(AgentProgram::ClaudeCode))
        .unwrap()
        .plugin_id;
    m.set_enabled(&id, false).await.unwrap();
    let cwd = TempDir::new().unwrap();
    let pass = programs
        .run_structured(structured(AgentProgram::ClaudeCode, cwd.path()))
        .await
        .unwrap_err();
    assert_eq!(
        pass.to_string(),
        format!("Claude Code is turned off on this runtime (its plugin, {id}, is disabled).")
    );
    let turn = programs
        .run_turn(turn(AgentProgram::ClaudeCode, cwd.path()))
        .await
        .err()
        .unwrap();
    assert!(
        turn.to_string()
            .ends_with("Turn the plugin on, then send again."),
        "{turn}"
    );
    assert!(!records.path().join("args").exists(), "nothing ran");
}

#[tokio::test]
async fn the_seam_gives_the_harness_the_version_its_status_read() {
    let (bin, records) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    wrapped_claude_with(
        bin.path(),
        records.path(),
        &[
            (
                "FAKE_CLAUDE_STDERR",
                "error: unknown option '--permission-prompts'",
            ),
            ("FAKE_CLAUDE_EXIT", "1"),
        ],
    );
    let programs = Programs::new(
        ProgramService::new(manager(CommandFinder::new(vec![bin.path().into()])).await),
        TaskScope::new(),
    );
    let cwd = TempDir::new().unwrap();
    let err = programs
        .run_structured(structured(AgentProgram::ClaudeCode, cwd.path()))
        .await
        .unwrap_err();
    // 2.1.332 is not older than 2.1.259.
    assert!(
        matches!(err, HarnessError::ProgramLacksOption { .. }),
        "{err:?}"
    );
    let versions = std::fs::read_to_string(records.path().join("versions")).unwrap();
    assert_eq!(versions.lines().count(), 1, "one --version, for the status");
}

#[tokio::test]
async fn a_provider_s_default_model_is_given_when_the_runtime_names_none() {
    let (bin, records) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    wrapped_named_with(bin.path(), "modelled-cli", records.path(), &[]);
    let text = agent("modelled", "claude_code", &["MODELLED_KEY"], None).replace(
        "[provides.agent]\n",
        "[provides.agent]\ndefault_model = \"example-model\"\n",
    );
    let programs = Programs::new(
        ProgramService::new(
            manager_of(
                vec![builtin(&text)],
                CommandFinder::new(vec![bin.path().into()]),
            )
            .await,
        ),
        TaskScope::new(),
    );
    let cwd = TempDir::new().unwrap();
    let args = || std::fs::read_to_string(records.path().join("args")).unwrap();
    programs
        .run_turn(turn(AgentProgram::ClaudeCode, cwd.path()))
        .await
        .unwrap()
        .collect::<Vec<_>>()
        .await;
    let first = args();
    assert!(first.contains("--model\nexample-model"), "{first:?}");
    let mut named = turn(AgentProgram::ClaudeCode, cwd.path());
    named.model = Some("opus".into());
    programs
        .run_turn(named)
        .await
        .unwrap()
        .collect::<Vec<_>>()
        .await;
    let second = args();
    assert!(second.contains("--model\nopus"), "{second:?}");
    assert!(!second.contains("example-model"), "{second:?}");
    assert!(!first.contains("opus"), "{first:?}");
}

/// A model that is not a model name reaches no command line, for a turn and
/// for a polish pass alike, whichever way it was read.
#[tokio::test]
async fn a_stored_model_that_is_not_a_model_name_is_no_model_for_a_turn_and_a_pass() {
    // The only test of this binary that gives a run a bad model, so the
    // seam's lines in the shared log are this test's own.
    let logs = logs();
    let (bin, records) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    wrapped_claude(bin.path(), records.path());
    let programs = Programs::new(
        ProgramService::new(manager(CommandFinder::new(vec![bin.path().into()])).await),
        TaskScope::new(),
    );
    let cwd = TempDir::new().unwrap();
    let args = || std::fs::read_to_string(records.path().join("args")).unwrap();
    for bad in ["-p rm", "opus plan", "-x"] {
        let mut t = turn(AgentProgram::ClaudeCode, cwd.path());
        t.model = Some(bad.into());
        programs
            .run_turn(t)
            .await
            .unwrap()
            .collect::<Vec<_>>()
            .await;
        let line = args();
        assert!(
            !line.lines().any(|a| a == "--model" || a == bad),
            "{bad}: {line:?}"
        );
        // The run still ran with its own options.
        assert!(line.lines().any(|a| a == "-p"), "{line:?}");

        let mut s = structured(AgentProgram::ClaudeCode, cwd.path());
        s.model = Some(bad.into());
        let _ = programs.run_structured(s).await;
        let line = args();
        assert!(
            !line.lines().any(|a| a == "--model" || a == bad),
            "{bad}: {line:?}"
        );
        assert!(line.lines().any(|a| a == "--restricted"), "{line:?}");
    }
    // A real name still passes, through both.
    let mut t = turn(AgentProgram::ClaudeCode, cwd.path());
    t.model = Some("example-model".into());
    programs
        .run_turn(t)
        .await
        .unwrap()
        .collect::<Vec<_>>()
        .await;
    assert!(args().contains("--model\nexample-model"), "{}", args());

    // A provider with a model of its own. A STORED model that is not a model
    // name reaches the seam as no model (the service reads it so), and the
    // provider's own then applies; a REQUEST's own bad model is no model and
    // is not replaced by the provider's.
    let (bin, records) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    wrapped_named_with(bin.path(), "modelled-cli", records.path(), &[]);
    let text = agent("modelled", "claude_code", &["MODELLED_KEY"], None).replace(
        "[provides.agent]\n",
        "[provides.agent]\ndefault_model = \"example-model\"\n",
    );
    let modelled = Programs::new(
        ProgramService::new(
            manager_of(
                vec![builtin(&text)],
                CommandFinder::new(vec![bin.path().into()]),
            )
            .await,
        ),
        TaskScope::new(),
    );
    let args = || std::fs::read_to_string(records.path().join("args")).unwrap();
    let stored_bad_as_the_service_reads_it = turn(AgentProgram::ClaudeCode, cwd.path());
    modelled
        .run_turn(stored_bad_as_the_service_reads_it)
        .await
        .unwrap()
        .collect::<Vec<_>>()
        .await;
    assert!(args().contains("--model\nexample-model"), "{}", args());
    let mut own_bad = turn(AgentProgram::ClaudeCode, cwd.path());
    own_bad.model = Some("-q bad".into());
    modelled
        .run_turn(own_bad)
        .await
        .unwrap()
        .collect::<Vec<_>>()
        .await;
    let line = args();
    assert!(
        !line.lines().any(|a| a == "--model") && !line.contains("example-model"),
        "{line:?}"
    );
    assert!(line.lines().any(|a| a == "-p"), "{line:?}");

    // The seam's own warning, once per run and by kind only: the capture is
    // proved by finding the line before anything is said of its content.
    let text = logs.text();
    for (whose, runs) in [("a turn's", 4), ("a polish pass's", 3)] {
        let line = format!("a model that is not a model name was left out of {whose} request");
        let found: Vec<&str> = text.lines().filter(|l| l.contains(&line)).collect();
        assert_eq!(found.len(), runs, "{whose}:\n{text}");
        for l in found {
            assert!(
                !l.contains("-p rm")
                    && !l.contains("opus plan")
                    && !l.contains("-x")
                    && !l.contains("-q bad"),
                "{l}"
            );
        }
    }
}

// ---------------------------------------------------------------------------
// A service with holds

/// How many `programs_updated` a service publishes from its start until its
/// start's check has ended and a few turns of the runtime passed: with
/// holds kept in an empty store when `with_holds`.
async fn updates_at_start(with_holds: bool) -> usize {
    let bin = TempDir::new().unwrap_or_else(|e| panic!("makes a folder: {e}"));
    stand_in(bin.path(), "claude", "2.1.332 (Claude Code)");
    let bus = EventBus::new(64);
    let m = manager_on(&bus, CommandFinder::new(vec![bin.path().into()])).await;
    let mut service = ProgramService::new(m);
    if with_holds {
        let clock = Arc::new(smithagents_server::limits::SystemClock);
        let store = Store::open_in_memory()
            .await
            .unwrap_or_else(|e| panic!("opens a store: {e}"));
        service = service
            .with_holds(store, clock)
            .await
            .unwrap_or_else(|e| panic!("opens the holds: {e}"));
    }
    let mut events = bus
        .subscribe(None)
        .unwrap_or_else(|e| panic!("subscribes: {e:?}"))
        .live;
    let _handle = service.start(bus.clone(), CancellationToken::new());
    next_programs_updated(&mut events).await;
    let mut count = 1;
    // A bounded real wait, half a second in all: a store await or a thread
    // that publishes late lands inside it, which twenty `yield_now`s do not
    // promise.
    for _ in 0..50 {
        tokio::time::sleep(Duration::from_millis(10)).await;
        while !no_programs_updated(&mut events) {
            count += 1;
        }
    }
    count
}

#[tokio::test]
async fn a_service_with_no_holds_publishes_nothing_more_at_its_start() {
    let plain = updates_at_start(false).await;
    assert_eq!(updates_at_start(true).await, plain);
}

#[tokio::test]
async fn a_binding_needs_no_file_on_this_computer() {
    let empty = tempfile::tempdir().unwrap();
    let service =
        ProgramService::new(manager(CommandFinder::new(vec![empty.path().to_owned()])).await);
    assert!(matches!(
        service.runnable(AgentProgram::ClaudeCode).await,
        Err(Unusable::Missing { .. })
    ));
    let binding = service.binding(AgentProgram::ClaudeCode).unwrap();
    assert_eq!(
        (binding.program, binding.fixed_env.is_empty()),
        (AgentProgram::ClaudeCode, true)
    );
    assert!(binding
        .rules
        .rule(AgentProgram::ClaudeCode)
        .is_some_and(|r| r.variables.iter().any(|v| v == "CLAUDE_CODE_OAUTH_TOKEN")));
    // agy has a provider and no adapter: its binding is given; the container check refuses it.
    assert!(service.binding(AgentProgram::Agy).is_ok());
}

#[tokio::test]
async fn a_binding_is_refused_only_for_a_turned_off_or_unsupported_program() {
    let empty = tempfile::tempdir().unwrap();
    let m = manager(CommandFinder::new(vec![empty.path().to_owned()])).await;
    let service = ProgramService::new(m.clone());
    m.set_enabled("claude-code", false).await.unwrap();
    assert!(matches!(
        service.binding(AgentProgram::ClaudeCode),
        Err(Unusable::TurnedOff { .. })
    ));
    let none = ProgramService::new(manager_of(Vec::new(), CommandFinder::new(Vec::new())).await);
    assert!(matches!(
        none.binding(AgentProgram::ClaudeCode),
        Err(Unusable::Unsupported { .. })
    ));
    assert!(none.engine().is_none());
}

/// One turn of Claude Code in a container of `fake`, as `Programs` runs it
/// with no `claude` on this computer: its events, or why it did not start.
/// With `turned_off` its plugin is turned off first.
async fn container_turn(
    fake: &FakeDocker,
    root: &Path,
    given: &[(&str, &str)],
    turned_off: bool,
) -> Result<Vec<HarnessEvent>, HarnessError> {
    container_turn_of(AgentProgram::ClaudeCode, fake, root, given, turned_off).await
}

/// [`container_turn`] of `program`.
async fn container_turn_of(
    program: AgentProgram,
    fake: &FakeDocker,
    root: &Path,
    given: &[(&str, &str)],
    turned_off: bool,
) -> Result<Vec<HarnessEvent>, HarnessError> {
    let stream =
        container_stream_of(program, fake, root, given, turned_off, InFlight::default()).await?;
    Ok(stream.collect().await)
}

/// The stream of one turn of Claude Code in a container of `fake`, its
/// containers in flight noted in `in_flight`.
async fn container_turn_stream(
    fake: &FakeDocker,
    root: &Path,
    given: &[(&str, &str)],
    in_flight: &InFlight,
) -> Result<BoxStream<'static, HarnessEvent>, HarnessError> {
    container_stream_of(
        AgentProgram::ClaudeCode,
        fake,
        root,
        given,
        false,
        in_flight.clone(),
    )
    .await
}

/// The stream of a turn of `program` in a container of `fake`.
async fn container_stream_of(
    program: AgentProgram,
    fake: &FakeDocker,
    root: &Path,
    given: &[(&str, &str)],
    turned_off: bool,
    in_flight: InFlight,
) -> Result<BoxStream<'static, HarnessEvent>, HarnessError> {
    let none = root.join("no-programs");
    std::fs::create_dir_all(&none).unwrap_or_else(|e| panic!("no empty folder: {e}"));
    let cwd = root.join("cwd");
    std::fs::create_dir_all(&cwd).unwrap_or_else(|e| panic!("no working folder: {e}"));
    let plugins = manager(CommandFinder::new(vec![none])).await;
    if turned_off {
        plugins
            .set_enabled("claude-code", false)
            .await
            .unwrap_or_else(|e| panic!("could not turn the plugin off: {e}"));
    }
    let programs = Programs::new(ProgramService::new(plugins), TaskScope::new());
    let agent = "1a2b3c4d-5e6f-4a8b-9c0d-112233445566"
        .parse()
        .unwrap_or_else(|e| panic!("not an agent id: {e}"));
    let env = AgentEnv::new(
        given
            .iter()
            .map(|&(name, value)| (name.to_owned(), Secret::new(value)))
            .collect(),
    );
    let req = TurnRequest {
        env,
        place: TurnPlace::Container(ContainerRun {
            file: fake.file().into(),
            image: "smithagents-agent:1".into(),
            labels: Labels {
                home: "0123456789abcdef".into(),
                agent,
            },
            limits: Limits {
                memory_mb: 4096,
                cpus: 2.0,
            },
            in_flight,
        }),
        prompt: "hello".into(),
        cwd,
        ..turn(program, root)
    };
    programs.run_turn(req).await
}

#[tokio::test]
async fn a_container_turn_of_another_program_is_refused_and_runs_nothing() {
    let tmp = tempfile::tempdir().unwrap();
    let fake = FakeDocker::new(tmp.path());
    claude_in_container(&fake, tmp.path());
    for program in [AgentProgram::Agy, AgentProgram::Codex] {
        let started = container_turn_of(program, &fake, tmp.path(), &[], false).await;
        assert!(
            matches!(started, Err(HarnessError::ProgramUnavailable { .. })),
            "{program:?}"
        );
    }
    assert!(fake.calls().is_empty());
}

#[tokio::test]
async fn a_container_turn_given_a_variable_the_engine_needs_is_refused_and_runs_nothing() {
    let tmp = tempfile::tempdir().unwrap();
    let fake = FakeDocker::new(tmp.path());
    claude_in_container(&fake, tmp.path());
    for name in ["DOCKER_HOST", "HOME", "PATH"] {
        let started =
            container_turn(&fake, tmp.path(), &[(name, "tcp://other.invalid:1")], false).await;
        let Err(refused) = started else {
            panic!("{name} was not refused")
        };
        assert!(matches!(refused, HarnessError::Failed(_)), "{name}");
        assert!(!refused.to_string().contains("other.invalid"));
    }
    assert!(fake.calls().is_empty());
}

/// A fake engine holding the image, and a `claude` in its containers that
/// records its arguments and `CLAUDE_CODE_OAUTH_TOKEN` in `tmp`: the
/// two files, `(args, values)`.
fn claude_in_container(fake: &FakeDocker, tmp: &Path) -> (PathBuf, PathBuf) {
    let (args, values) = (tmp.join("args"), tmp.join("values"));
    fake.set("images", "smithagents-agent:1\n");
    let fixture = smithagents_test_support::claude_fixture();
    fake.install_claude(&[
        ("FAKE_CLAUDE_FIXTURE", fixture.as_os_str()),
        ("FAKE_CLAUDE_ARGS_FILE", args.as_os_str()),
        (
            "FAKE_CLAUDE_ENV_VALUES",
            OsStr::new("CLAUDE_CODE_OAUTH_TOKEN"),
        ),
        ("FAKE_CLAUDE_ENV_VALUES_FILE", values.as_os_str()),
    ]);
    (args, values)
}

#[tokio::test]
async fn a_container_turn_hands_its_values_by_name_only() {
    let tmp = tempfile::tempdir().unwrap();
    let fake = FakeDocker::new(tmp.path());
    let (args, values) = claude_in_container(&fake, tmp.path());
    let events = container_turn(
        &fake,
        tmp.path(),
        &[("CLAUDE_CODE_OAUTH_TOKEN", "sa-oauth-3b9f")],
        false,
    )
    .await
    .unwrap();
    assert!(events
        .iter()
        .any(|e| matches!(e, HarnessEvent::SessionStarted { .. })));
    assert!(
        !events
            .iter()
            .any(|e| matches!(e, HarnessEvent::Failed { .. })),
        "{events:?}"
    );
    // The program got the value by name; no argument the engine got holds it.
    assert_eq!(
        std::fs::read_to_string(&values).unwrap(),
        "CLAUDE_CODE_OAUTH_TOKEN=sa-oauth-3b9f\n"
    );
    let run = fake
        .calls()
        .into_iter()
        .find(|c| c.args.first().map(String::as_str) == Some("run"))
        .unwrap();
    assert!(run.args.iter().all(|a| !a.contains("sa-oauth-3b9f")));
    assert!(run
        .args
        .windows(2)
        .any(|w| w == ["-e", "CLAUDE_CODE_OAUTH_TOKEN"]));
    assert!(run.env.contains(&"CLAUDE_CODE_OAUTH_TOKEN".to_owned()));
    assert_eq!(
        std::fs::read_to_string(&args)
            .unwrap()
            .lines()
            .take(3)
            .collect::<Vec<_>>(),
        ["-p", "--output-format", "stream-json"]
    );
}

#[tokio::test]
async fn a_container_turn_s_exit_statuses_have_their_sentences() {
    let tmp = tempfile::tempdir().unwrap();
    let fake = FakeDocker::new(tmp.path());
    claude_in_container(&fake, tmp.path());
    for (code, sentence) in [
        ("125", "The container engine could not start the container."),
        ("127", "This version of the image has no claude. Build the image again in Settings, or name another."),
        ("137", "The agent's container was stopped: it ran out of memory or was removed. Its work and its conversation are kept."),
    ] {
        fake.set("exit", code);
        let events = container_turn(
            &fake,
            tmp.path(),
            &[("CLAUDE_CODE_OAUTH_TOKEN", "t")],
            false,
        )
        .await
        .unwrap();
        let Some(HarnessEvent::Failed { message }) = events.last() else {
            panic!("{events:?}")
        };
        assert!(
            message.starts_with(&format!("claude exited with exit status: {code}. {sentence}")),
            "{message}"
        );
    }
}

#[tokio::test]
async fn a_container_turn_of_a_turned_off_program_is_refused_and_runs_nothing() {
    let tmp = tempfile::tempdir().unwrap();
    let fake = FakeDocker::new(tmp.path());
    claude_in_container(&fake, tmp.path());
    let started =
        container_turn(&fake, tmp.path(), &[("CLAUDE_CODE_OAUTH_TOKEN", "t")], true).await;
    assert!(matches!(
        started,
        Err(HarnessError::ProgramUnavailable { .. })
    ));
    assert!(fake.calls().is_empty());
}

/// The name of the turn's container for the agent [`container_stream_of`] fixes.
const TURN_CONTAINER: &str = "sa-1a2b3c4d5e6f";
const SIGN_IN: [(&str, &str); 1] = [("CLAUDE_CODE_OAUTH_TOKEN", "t")];

/// A fake engine holding the image, whose `claude` sleeps 30 s, so its
/// container is still there when a test looks.
fn sleeping_claude_in_container(fake: &FakeDocker) {
    fake.set("images", "smithagents-agent:1\n");
    let fixture = smithagents_test_support::claude_fixture();
    fake.install_claude(&[
        ("FAKE_CLAUDE_FIXTURE", fixture.as_os_str()),
        ("FAKE_CLAUDE_SLEEP", OsStr::new("30")),
    ]);
}

/// Polls `done` every 50 ms for at most `within`; panics saying `what` it waited for.
async fn wait_until(what: &str, within: Duration, done: impl Fn() -> bool) {
    let deadline = std::time::Instant::now() + within;
    while !done() {
        assert!(
            std::time::Instant::now() < deadline,
            "waited {within:?} for {what}"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// Waits for the container's `pid` file and reads the process group leader in it.
async fn read_pid(file: &Path) -> i32 {
    wait_until("the container's pid file", Duration::from_secs(15), || {
        std::fs::read_to_string(file).is_ok_and(|text| text.trim().parse::<i32>().is_ok())
    })
    .await;
    std::fs::read_to_string(file)
        .unwrap_or_else(|e| panic!("could not read the pid file: {e}"))
        .trim()
        .parse()
        .unwrap_or_else(|e| panic!("the pid file holds no number: {e}"))
}

/// Whether any process of the group led by `leader` is left (a signal 0:
/// nothing is sent).
fn group_alive(leader: i32) -> bool {
    rustix::process::Pid::from_raw(leader)
        .is_some_and(|pid| rustix::process::test_kill_process_group(pid).is_ok())
}

/// Waits until no process of the group is left.
async fn wait_until_group_gone(leader: i32) {
    wait_until(
        "the container's process group to end",
        Duration::from_secs(15),
        || !group_alive(leader),
    )
    .await;
}

fn recorded_removal(fake: &FakeDocker) -> bool {
    fake.calls()
        .iter()
        .any(|c| c.args == ["rm", "-f", TURN_CONTAINER])
}

#[tokio::test]
async fn a_dropped_container_turn_removes_its_container() {
    let tmp = tempfile::tempdir().unwrap();
    let fake = FakeDocker::new(tmp.path());
    sleeping_claude_in_container(&fake);
    let in_flight = InFlight::default();
    let stream = container_turn_stream(&fake, tmp.path(), &SIGN_IN, &in_flight)
        .await
        .unwrap();
    let group = read_pid(&fake.dir().join(format!("containers/{TURN_CONTAINER}/pid"))).await;
    assert_eq!(in_flight.names(), [TURN_CONTAINER]);
    // The runner kills the `docker` command's group; the container's own
    // group lives on, as with the real engine.
    drop(stream);
    wait_until("the recorded rm -f", Duration::from_secs(15), || {
        recorded_removal(&fake)
    })
    .await;
    wait_until(
        "the container's folder gone",
        Duration::from_secs(15),
        || {
            !fake
                .dir()
                .join(format!("containers/{TURN_CONTAINER}"))
                .exists()
        },
    )
    .await;
    wait_until_group_gone(group).await;
    wait_until("the in-flight set empty", Duration::from_secs(5), || {
        in_flight.names().is_empty()
    })
    .await;
}

#[tokio::test]
async fn a_turn_sent_at_once_after_one_was_given_up_starts_after_the_removal() {
    let tmp = tempfile::tempdir().unwrap();
    let fake = FakeDocker::new(tmp.path());
    sleeping_claude_in_container(&fake);
    let in_flight = InFlight::default();
    let pid_file = fake.dir().join(format!("containers/{TURN_CONTAINER}/pid"));
    let first = container_turn_stream(&fake, tmp.path(), &SIGN_IN, &in_flight)
        .await
        .unwrap();
    let first_group = read_pid(&pid_file).await;
    drop(first);
    // The next message, at once: the engine refuses a name still in use
    // (125), so this turn may only start once the removal has ended.
    let mut second = container_turn_stream(&fake, tmp.path(), &SIGN_IN, &in_flight)
        .await
        .unwrap();
    let second_group = read_pid(&pid_file).await;
    assert_ne!(first_group, second_group, "a new container, not the old");
    // Its claude sleeps: events that arrive are the start of a turn, and
    // none of them is a failure.
    while let Ok(next) = tokio::time::timeout(Duration::from_millis(1500), second.next()).await {
        assert!(
            matches!(next, Some(ref event) if !matches!(event, HarnessEvent::Failed { .. })),
            "the second turn ended at once: the engine refused its start"
        );
    }
    drop(second);
    wait_until_group_gone(second_group).await;
    wait_until("the in-flight set empty", Duration::from_secs(15), || {
        in_flight.names().is_empty()
    })
    .await;
}

#[tokio::test]
async fn a_container_turn_waits_for_the_sweep_before_it_reaches_the_engine() {
    let tmp = tempfile::tempdir().unwrap();
    let fake = FakeDocker::new(tmp.path());
    sleeping_claude_in_container(&fake);
    let store = Store::open_in_memory()
        .await
        .unwrap_or_else(|e| panic!("store: {e}"));
    let engine = ContainerEngine::new(EngineLookup::flagged(fake.file()), store);
    let gate = engine.begin_sweep();
    let in_flight = engine.in_flight();
    let started = container_turn_stream(&fake, tmp.path(), &SIGN_IN, &in_flight);
    tokio::pin!(started);
    assert!(
        tokio::time::timeout(Duration::from_millis(800), &mut started)
            .await
            .is_err(),
        "the gate is held: the turn started"
    );
    let ran = |fake: &FakeDocker| fake.calls().iter().any(|c| c.args[0] == "run");
    assert!(!ran(&fake), "a run reached the engine behind the gate");
    drop(gate);
    let stream = started.await.unwrap();
    wait_until("the turn's run", Duration::from_secs(15), || ran(&fake)).await;
    drop(stream);
    wait_until("the in-flight set empty", Duration::from_secs(15), || {
        in_flight.names().is_empty()
    })
    .await;
}

#[tokio::test]
async fn a_container_turn_that_ends_well_is_left_alone_and_one_that_fails_is_removed() {
    let tmp = tempfile::tempdir().unwrap();
    let fake = FakeDocker::new(tmp.path());
    claude_in_container(&fake, tmp.path());
    let in_flight = InFlight::default();
    let events = container_turn_stream(&fake, tmp.path(), &SIGN_IN, &in_flight)
        .await
        .unwrap()
        .collect::<Vec<_>>()
        .await;
    assert!(!events
        .iter()
        .any(|e| matches!(e, HarnessEvent::Failed { .. })));
    assert!(!fake
        .calls()
        .iter()
        .any(|c| c.args.first().map(String::as_str) == Some("rm")));
    assert!(in_flight.names().is_empty());
    fake.set("exit", "137");
    let failed = container_turn_stream(&fake, tmp.path(), &SIGN_IN, &in_flight)
        .await
        .unwrap()
        .collect::<Vec<_>>()
        .await;
    assert!(matches!(failed.last(), Some(HarnessEvent::Failed { .. })));
    wait_until("the recorded rm -f", Duration::from_secs(15), || {
        recorded_removal(&fake)
    })
    .await;
    wait_until("the in-flight set empty", Duration::from_secs(5), || {
        in_flight.names().is_empty()
    })
    .await;
}

#[tokio::test]
async fn the_stop_path_removes_every_container_in_flight() {
    let tmp = tempfile::tempdir().unwrap();
    let fake = FakeDocker::new(tmp.path());
    sleeping_claude_in_container(&fake);
    let store = Store::open_in_memory()
        .await
        .unwrap_or_else(|e| panic!("store: {e}"));
    let engine = ContainerEngine::new(EngineLookup::flagged(fake.file()), store);
    let stream = container_turn_stream(&fake, tmp.path(), &SIGN_IN, &engine.in_flight())
        .await
        .unwrap();
    let group = read_pid(&fake.dir().join(format!("containers/{TURN_CONTAINER}/pid"))).await;
    assert_eq!(engine.remove_in_flight().await, 1);
    assert!(!fake
        .dir()
        .join(format!("containers/{TURN_CONTAINER}"))
        .exists());
    wait_until_group_gone(group).await;
    drop(stream);
}
