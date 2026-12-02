//! An agent program's state from its plugin's, and the one function that
//! names the file a run runs.
//!
//! Every program here is a script a test writes into its own temporary
//! folder, the only place the manager's `CommandFinder` looks: no real
//! `claude`, `agy`, `codex`, `mise` or other installed program is found or
//! run.
#![cfg(unix)]

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use smithagents_core::agent::AgentProgram;
use smithagents_core::plugin::AGENT_COMMAND_LOOKED_UP;
use smithagents_core::secrets::CLAUDE_CODE_SIGN_IN_VARIABLES;
use smithagents_plugin_host::{
    CallError, CallHandle, CommandFinder, CommandOverride, OverrideTo, PluginRuntime, StaticSecrets,
};
use smithagents_plugin_protocol::{HostMode, Manifest, SyncPage, SyncRequest};
use smithagents_server::events::EventBus;
use smithagents_server::plugins::{
    embedded_plugins, LoadedPlugin, ManagerConfig, Origin, PluginManager,
};
use smithagents_server::programs::{
    unknown_version_sentence, MissingWhy, ProgramService, Unusable, REFUSES_FOR, USABLE_FOR,
};
use smithagents_server::store::Store;
use tempfile::TempDir;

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
        runtime: Ok(Arc::new(Refusing)),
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
