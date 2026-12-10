//! Built-in agent providers, the plugin categories, and how the manager
//! honours, checks and refuses agent providers.
//!
//! Every command is a script a test writes into its own temporary folder,
//! the only place the manager's `CommandFinder` looks: no real `claude`,
//! `agy`, `codex`, `mise` or other installed program is found or run.
#![cfg(unix)]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use smithagents_core::agent::AgentProgram;
use smithagents_core::plugin::{PluginState, PluginStatus, AGENT_COMMAND_LOOKED_UP};
use smithagents_core::secrets::{CLAUDE_CODE_SIGN_IN, CLAUDE_CODE_SIGN_IN_VARIABLES};
use smithagents_plugin_host::{
    CallError, CallHandle, CommandFinder, CommandOverride, CommandState, OverrideTo, PluginRuntime,
    StaticSecrets,
};
use smithagents_plugin_protocol::{HostMode, Manifest, PlanWindows, SyncPage, SyncRequest};
use smithagents_server::events::EventBus;
use smithagents_server::plugins::{
    embedded_plugins, LoadedPlugin, ManagerConfig, ManagerError, Origin, PluginBackend,
    PluginManager, AGY_PLUGIN_ID, CLAUDE_CODE_PLUGIN_ID, CODEX_PLUGIN_ID, FEEDBACK_PLUGIN_ID,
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

/// A manager over `plugins`, with a fresh in-memory store, no secrets, and
/// `bin` the only folder its commands are looked for in.
async fn start(plugins: Vec<LoadedPlugin>, bin: &Path) -> PluginManager {
    start_with(plugins, CommandFinder::new(vec![bin.to_path_buf()])).await
}

/// [`start`] with `commands` as the manager's finder.
async fn start_with(plugins: Vec<LoadedPlugin>, commands: CommandFinder) -> PluginManager {
    PluginManager::start(
        Store::open_in_memory().await.unwrap(),
        EventBus::new(256),
        Arc::new(StaticSecrets(Default::default())),
        plugins,
        ManagerConfig {
            commands,
            ..ManagerConfig::default()
        },
    )
    .await
    .unwrap()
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

async fn status(m: &PluginManager, id: &str) -> PluginStatus {
    m.get(id).await.expect("plugin listed")
}

/// As [`builtin`], an installed plugin.
fn installed(text: &str) -> LoadedPlugin {
    LoadedPlugin {
        origin: Origin::Installed,
        ..builtin(text)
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
/// there, never that a line is absent.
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

/// Writes an executable `#!/bin/sh` script `name` running `body` into `dir`.
fn script(dir: &Path, name: &str, body: &str) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let path = dir.join(name);
    std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    path
}

// ---------------------------------------------------------------------------
// The categories

#[tokio::test]
async fn each_plugin_says_what_it_provides_in_the_table_s_order() {
    let bin = TempDir::new().unwrap();
    let head = |id: &str| {
        format!(
            "id = \"{id}\"\nname = \"N {id}\"\nversion = \"0.1.0\"\ncontract = 1\nhost = \"in-process\"\n"
        )
    };
    let resource = "[[resources]]\nkind = \"items\"\nlabel = \"Items\"\ninterval_secs = 3600\n";
    let vault = "[[commands]]\nname = \"vault-cli\"\nlabel = \"Vault\"\n\
                 [provides.secrets]\n[provides.secrets.command]\nname = \"vault-cli\"\nargs = [\"get\", \"{reference}\"]\n";
    let agent = "[[commands]]\nname = \"agent-cli\"\nlabel = \"Agent\"\n\
                 [provides.agent]\n[provides.agent.command]\nadapter = \"codex\"\ncommand = \"agent-cli\"\n";
    // `Manifest::parse` refuses a tool that names no resource (its view
    // names one too), so only a manifest built without it declares tools and
    // no resources: this one's resource is dropped after parsing.
    let mut tools = builtin(&format!(
        "{}{resource}[[tools]]\nid = \"open\"\nlabel = \"Open\"\nresource = \"items\"\n",
        head("tools")
    ));
    tools.manifest.clear_resources_for_test();
    let m = start(
        vec![
            builtin(&format!("{}{resource}", head("records"))),
            builtin(&format!("{}{vault}", head("vault"))),
            builtin(&format!("{}{vault}{resource}", head("both"))),
            builtin(&format!("{}{agent}", head("agent"))),
            builtin(&format!(
                "{}[[commands]]\nname = \"plain-cli\"\nlabel = \"Plain\"\n",
                head("plain")
            )),
            tools,
        ],
        bin.path(),
    )
    .await;
    for (id, want) in [
        ("records", &["context"][..]),
        ("vault", &["secrets"]),
        ("both", &["context", "secrets"]),
        ("agent", &["agent"]),
        ("plain", &[]),
        ("tools", &["context"]),
    ] {
        assert_eq!(status(&m, id).await.provides, want, "{id}");
    }
    // Disabled, it still provides what it declares.
    assert_eq!(
        m.set_enabled("agent", false).await.unwrap().provides,
        ["agent"]
    );
}

// ---------------------------------------------------------------------------
// Which agent providers are honoured

#[tokio::test]
async fn the_first_plugin_to_provide_an_adapter_or_a_variable_keeps_it() {
    let bin = TempDir::new().unwrap();
    let m = start(
        vec![
            builtin(&agent("first", "codex", &["FIRST_KEY"], Some("FIRST_HOME"))),
            // Each of these two also names a taken variable: the first
            // refusal that applies, its adapter's, is the one it shows.
            builtin(&agent(
                "second",
                "codex",
                &["SECOND_KEY", "FIRST_HOME"],
                None,
            )),
            builtin(&agent("third", "agy", &["FIRST_HOME"], None)),
            builtin(&agent(
                "fourth",
                "copilot",
                &["FOURTH_KEY", "FIRST_KEY"],
                None,
            )),
            builtin(&agent("fifth", "agy", &["FIFTH_KEY"], Some("FIRST_KEY"))),
            // Two of first's names, in the reverse of first's order: the
            // sentence names the first in its own order.
            builtin(&agent(
                "reversed",
                "agy",
                &["FIRST_HOME", "FIRST_KEY"],
                None,
            )),
            builtin(&agent("sixth", "agy", &["SIXTH_KEY"], None)),
            // "second" was not honoured, so it claimed nothing: its variable is free.
            builtin(&agent("seventh", "claude_code", &["SECOND_KEY"], None)),
        ],
        bin.path(),
    )
    .await;
    let honoured: Vec<(String, String)> = m
        .agent_providers()
        .iter()
        .map(|p| (p.plugin_id.clone(), p.adapter().to_owned()))
        .collect();
    assert_eq!(
        honoured,
        [
            ("first".into(), "codex".into()),
            ("sixth".into(), "agy".into()),
            ("seventh".into(), "claude_code".into())
        ]
    );
    let first = &m.agent_providers()[0];
    assert_eq!(first.command().name, "first-cli");
    for (id, sentence) in [
        ("second", "[provides.agent.command] names the adapter \"codex\", which another plugin provides, so this one provides no agent program"),
        ("third", "[provides.agent] names FIRST_HOME, which is already another agent provider's sign-in variable, so this one provides no agent program"),
        ("fourth", "[provides.agent.command] names the adapter \"copilot\", which this daemon does not have, so it is unsupported here and provides no agent program"),
        ("fifth", "[provides.agent] names FIRST_KEY, which is already another agent provider's sign-in variable, so this one provides no agent program"),
        ("reversed", "[provides.agent] names FIRST_HOME, which is already another agent provider's sign-in variable, so this one provides no agent program"),
    ] {
        let s = status(&m, id).await;
        assert_eq!(s.not_honoured, [sentence], "{id}");
        assert!(s.builtin && s.enabled, "{id} still loads as a built-in plugin");
        assert_eq!(s.provides, ["agent"], "{id}");
    }
    assert!(status(&m, "first").await.not_honoured.is_empty());
    assert!(status(&m, "seventh").await.not_honoured.is_empty());
    // A disabled provider keeps what it claimed.
    m.set_enabled("first", false).await.unwrap();
    let ids: Vec<String> = m
        .agent_providers()
        .iter()
        .map(|p| p.plugin_id.clone())
        .collect();
    assert_eq!(ids, ["first", "sixth", "seventh"]);

    // Two providers with no sign-in names at all have none in common.
    let m = start(
        vec![
            builtin(&agent("bare-one", "codex", &[], None)),
            builtin(&agent("bare-two", "agy", &[], None)),
        ],
        bin.path(),
    )
    .await;
    let ids: Vec<String> = m
        .agent_providers()
        .iter()
        .map(|p| p.plugin_id.clone())
        .collect();
    assert_eq!(ids, ["bare-one", "bare-two"]);
    for id in ["bare-one", "bare-two"] {
        assert!(status(&m, id).await.not_honoured.is_empty(), "{id}");
    }
}

#[tokio::test]
async fn a_word_from_the_file_is_shown_back_as_one_short_line() {
    let bin = TempDir::new().unwrap();
    // Each in TOML's escapes: a line break, a right-to-left override, a
    // Braille blank (which `{:?}` leaves as it is) and 5,000 characters.
    let adapter = format!("ev\\nil\\u202E\\u2800{}", "x".repeat(5000));
    let word = format!("night\\nly\\u202E\\u2800{}", "y".repeat(5000));
    let text = agent("noisy", "codex", &["NOISY_KEY"], None)
        .replace("adapter = \"codex\"", &format!("adapter = \"{adapter}\""))
        .replace(
            "[provides.agent]\n",
            &format!("[provides.agent]\nplan_windows = \"{word}\"\n"),
        );
    let m = start(vec![builtin(&text)], bin.path()).await;
    let notes = status(&m, "noisy").await.not_honoured;
    // The word's note, then the adapter's.
    assert_eq!(notes.len(), 2, "{notes:?}");
    assert!(
        notes[0].starts_with("[provides.agent] plan_windows is \"night"),
        "{}",
        notes[0]
    );
    assert!(
        notes[1].starts_with("[provides.agent.command] names the adapter \"ev"),
        "{}",
        notes[1]
    );
    for note in &notes {
        assert!(
            !note.contains('\n') && !note.contains('\u{202E}') && !note.contains('\u{2800}'),
            "{note}"
        );
        assert!(note.len() <= 1024, "{}", note.len());
        assert!(note.ends_with('…'), "the long one is cut: {note}");
    }
}

#[tokio::test]
async fn an_installed_plugin_never_provides_an_agent_program() {
    let logs = logs();
    let bin = TempDir::new().unwrap();
    let m = start(
        vec![installed(&agent("theirs", "codex", &["THEIRS_KEY"], None))],
        bin.path(),
    )
    .await;
    assert!(m.get("theirs").await.is_none(), "not listed");
    assert!(m.list().await.is_empty() && m.agent_providers().is_empty());
    let logged = logs.text();
    assert!(
        logged.lines().any(|line| line.contains("plugin rejected")
            && line.contains("plugin=theirs")
            && line.contains("reason=plugin.toml is not valid here: an installed plugin cannot provide agent programs until approving a third party's commands is built")),
        "{logged}"
    );
}

// ---------------------------------------------------------------------------
// An agent provider's command

#[tokio::test]
async fn an_unreadable_version_holds_back_any_plugin_but_an_agent_provider() {
    let bin = TempDir::new().unwrap();
    script(bin.path(), "speechless", "exit 0"); // prints no version

    // Its command, with min_version 1.0.0.
    let provider =
        agent("talker", "codex", &["TALKER_KEY"], None).replace("talker-cli", "speechless");
    let plain = "id = \"plain\"\nname = \"Plain\"\nversion = \"0.1.0\"\ncontract = 1\nhost = \"in-process\"\n\
                 [[commands]]\nname = \"speechless\"\nlabel = \"Speechless\"\nmin_version = \"1.0.0\"\n";
    let m = start(vec![builtin(&provider), builtin(plain)], bin.path()).await;
    assert_eq!(status(&m, "talker").await.state, PluginState::Ready);
    assert!(matches!(status(&m, "plain").await.state,
        PluginState::NeedsSetup { ref commands, .. } if commands[0].reason == "could not read its version"));
    assert_eq!(
        m.command_state("talker", "speechless").await.unwrap(),
        CommandState::UnknownVersion {
            path: bin.path().join("speechless")
        }
    );
    // Too old is still too old.
    script(bin.path(), "speechless", "echo speechless 0.9.0");
    let m = start(vec![builtin(&provider)], bin.path()).await;
    assert!(matches!(status(&m, "talker").await.state,
        PluginState::NeedsSetup { ref commands, .. } if commands[0].reason == "older than the required version 1.0.0"));
}

#[tokio::test]
async fn an_agent_provider_s_command_is_checked_and_installed_with_its_fixed_env() {
    let bin = TempDir::new().unwrap();
    // `--version` adds the one variable the test names to its record, then
    // prints 1.0.0: each check is a line of its own.
    let records = |name: &str| {
        script(
            bin.path(),
            name,
            &format!("printf '%s\\n' \"${{T6_FIXED-unset}}\" >> \"$(dirname \"$0\")/{name}.seen\"; echo 1.0.0"),
        )
    };
    records("fixed-cli");
    records("other-cli");
    let provider = agent("fixed", "codex", &["FIXED_KEY"], None)
        .replace(
            "command = \"fixed-cli\"\n",
            "command = \"fixed-cli\"\nfixed_env = { T6_FIXED = \"on\" }\n",
        )
        .replace(
            "label = \"fixed CLI\"",
            "label = \"fixed CLI\"\ninstall = { mise = \"fixed-cli\" }",
        );
    let other = "id = \"other\"\nname = \"Other\"\nversion = \"0.1.0\"\ncontract = 1\nhost = \"in-process\"\n\
                 [[commands]]\nname = \"other-cli\"\nlabel = \"Other\"\nmin_version = \"1.0.0\"\n";
    let m = start(vec![builtin(&provider), builtin(other)], bin.path()).await;
    let seen =
        |name: &str| std::fs::read_to_string(bin.path().join(format!("{name}.seen"))).unwrap();
    assert_eq!(status(&m, "fixed").await.state, PluginState::Ready);
    assert_eq!(seen("fixed-cli"), "on\n");
    assert_eq!(status(&m, "other").await.state, PluginState::Ready);
    assert_eq!(
        seen("other-cli"),
        "unset\n",
        "only the binding's command gets it"
    );
    std::fs::remove_file(bin.path().join("fixed-cli.seen")).unwrap();
    m.command_state("fixed", "fixed-cli").await.unwrap();
    assert_eq!(seen("fixed-cli"), "on\n");
    // An install: mise gets none of it, the install's own check after it
    // does (the first line), and so does the status read that follows.
    script(
        bin.path(),
        "mise",
        "printf '%s\\n' \"${T6_FIXED-unset}\" > \"$(dirname \"$0\")/mise.seen\"; exit 0",
    );
    std::fs::remove_file(bin.path().join("fixed-cli.seen")).unwrap();
    m.install_command("fixed", "fixed-cli").await.unwrap();
    assert_eq!(seen("mise"), "unset\n");
    assert_eq!(seen("fixed-cli"), "on\non\n");
}

#[tokio::test]
async fn another_command_of_an_agent_provider_keeps_the_old_reading() {
    let bin = TempDir::new().unwrap();
    // Each writes the one variable the test names, and prints no version.
    for name in ["bound-cli", "helper-cli"] {
        script(
            bin.path(),
            name,
            &format!(
                "printf '%s\\n' \"${{T6_FIXED-unset}}\" > \"$(dirname \"$0\")/{name}.seen\"; exit 0"
            ),
        );
    }
    let provider = agent("bound", "codex", &["BOUND_KEY"], None)
        .replace(
            "[provides.agent]\n",
            "[[commands]]\nname = \"helper-cli\"\nlabel = \"Helper\"\nmin_version = \"1.0.0\"\n\n\
             [provides.agent]\n",
        )
        .replace(
            "command = \"bound-cli\"\n",
            "command = \"bound-cli\"\nfixed_env = { T6_FIXED = \"on\" }\n",
        );
    let m = start(vec![builtin(&provider)], bin.path()).await;
    let state = status(&m, "bound").await.state;
    let PluginState::NeedsSetup { commands, .. } = &state else {
        panic!("{state:?}");
    };
    let missing: Vec<(&str, &str)> = commands
        .iter()
        .map(|c| (c.name.as_str(), c.reason.as_str()))
        .collect();
    assert_eq!(missing, [("helper-cli", "could not read its version")]);
    let seen =
        |name: &str| std::fs::read_to_string(bin.path().join(format!("{name}.seen"))).unwrap();
    assert_eq!(seen("bound-cli"), "on\n");
    assert_eq!(seen("helper-cli"), "unset\n");
}

const THREE: [(&str, &str); 3] = [("one", "claude_code"), ("two", "agy"), ("three", "codex")];

fn three_providers() -> Vec<LoadedPlugin> {
    THREE
        .iter()
        .map(|(id, adapter)| {
            builtin(&agent(
                id,
                adapter,
                &[format!("{}_KEY", id.to_uppercase()).as_str()],
                None,
            ))
        })
        .collect()
}

#[tokio::test]
async fn reading_the_rail_checks_no_command_of_a_plugin_without_tools() {
    let bin = TempDir::new().unwrap();
    for (id, _) in THREE {
        script(
            bin.path(),
            &format!("{id}-cli"),
            "touch \"$0.ran\"; echo 1.0.0",
        );
    }
    let ran = |id: &str| bin.path().join(format!("{id}-cli.ran")).exists();
    let m = start(three_providers(), bin.path()).await;
    assert!(m.tools().await.is_empty());
    assert!(
        THREE.iter().all(|(id, _)| !ran(id)),
        "no version was asked for"
    );
    m.list().await;
    assert!(
        THREE.iter().all(|(id, _)| ran(id)),
        "the listing does check"
    );
}

// Not a clock: each stand-in waits (up to 3 s) until all three have started,
// and says a version too old when they did not. Checked one after another,
// the first would wait alone and print 0.0.1. The bound stays well under the
// 10 s command timeout: a stand-in killed by that timeout reads as an
// unknown version, which is ready for an agent command, so a wait that long
// would pass for the wrong reason.
#[tokio::test]
async fn listing_the_plugins_checks_their_commands_together() {
    let (bin, marks) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    let marks = marks.path().display().to_string();
    for (id, _) in THREE {
        script(
            bin.path(),
            &format!("{id}-cli"),
            &format!(
                "touch '{marks}/{id}'\ni=0\n\
                 while [ \"$(ls '{marks}' | wc -l | tr -d ' ')\" -lt 3 ] && [ \"$i\" -lt 30 ]; do sleep 0.1; i=$((i+1)); done\n\
                 if [ \"$i\" -lt 30 ]; then echo 1.0.0; else echo 0.0.1; fi"
            ),
        );
    }
    let m = start(three_providers(), bin.path()).await;
    let listed = m.list().await;
    for (id, _) in THREE {
        let s = listed.iter().find(|s| s.id == id).unwrap();
        assert_eq!(s.state, PluginState::Ready, "{id}: {s:?}");
    }
}

// ---------------------------------------------------------------------------
// The program flags

#[tokio::test]
async fn a_look_up_of_an_agent_provider_s_command_is_logged_once_and_never_under_a_flag() {
    let logs = logs();
    let bin = TempDir::new().unwrap();
    script(bin.path(), "looked-cli", "echo 1.0.0");
    let target = script(bin.path(), "flag-target", "echo 1.0.0");
    let finder = CommandFinder::new(vec![bin.path().to_path_buf()]).with_override(
        "flagged-cli",
        CommandOverride {
            flag: "--flagged-bin".into(),
            to: OverrideTo::Path(target),
        },
    );
    let m = start_with(
        vec![
            builtin(&agent("looked", "codex", &["LOOKED_KEY"], None)),
            builtin(&agent("flagged", "agy", &["FLAGGED_KEY"], None)),
        ],
        finder,
    )
    .await;
    for _ in 0..3 {
        m.list().await;
        m.command_state("looked", "looked-cli").await.unwrap();
        m.command_state("flagged", "flagged-cli").await.unwrap();
    }
    let logged = logs.text();
    let line = |id: &str| format!("{AGENT_COMMAND_LOOKED_UP} plugin={id}");
    assert_eq!(
        logged.matches(&line("looked")).count(),
        1,
        "once however often: {logged}"
    );
    assert_eq!(
        logged.matches(&line("flagged")).count(),
        0,
        "never under a flag: {logged}"
    );
    let at = bin.path().display().to_string();
    assert!(
        !logged
            .lines()
            .any(|l| l.contains(AGENT_COMMAND_LOOKED_UP) && l.contains(&at)),
        "no path"
    );
    assert_eq!(
        AGENT_COMMAND_LOOKED_UP,
        "an agent provider's command is looked up: no flag gives its file"
    );
}

#[tokio::test]
async fn a_flag_s_file_is_named_by_no_refusal_and_no_log_line() {
    let logs = logs();
    let bin = TempDir::new().unwrap();
    // As the daemon makes it from its flag: a file no other test names,
    // which nothing makes.
    let file = bin.path().join("t7-made-up").join("guarded-cli");
    let finder = CommandFinder::new(vec![bin.path().to_path_buf()]).with_override(
        "guarded-cli",
        CommandOverride::from_flag("--guarded-bin", &file, "guarded-cli").unwrap(),
    );
    let provider = agent("guarded", "codex", &["GUARDED_KEY"], None).replace(
        "label = \"guarded CLI\"",
        "label = \"guarded CLI\"\ninstall = { mise = \"guarded-cli\" }",
    );
    let m = start_with(vec![builtin(&provider)], finder).await;
    assert!(matches!(status(&m, "guarded").await.state,
        PluginState::NeedsSetup { ref commands, .. } if commands[0].reason == "not installed"));
    let refused = m
        .install_command("guarded", "guarded-cli")
        .await
        .unwrap_err()
        .to_string();
    assert_eq!(
        refused,
        "this daemon was started with --guarded-bin, so it runs that file; an install would not change what runs"
    );
    let logged = logs.text();
    assert!(
        logged
            .lines()
            .any(|l| l.contains("plugin=guarded") && l.contains("--guarded-bin")),
        "the refusal is logged, naming the flag: {logged}"
    );
    let at = file.display().to_string();
    assert!(!logged.contains(&at), "the file is never logged: {logged}");
}

// ---------------------------------------------------------------------------
// One check at a time

/// A command `<id>-cli` whose `--version` appends `run` to `<bin>/runs`,
/// then waits for `<bin>/go` before it prints `1.2.3`.
fn held_cli(bin: &Path, id: &str) {
    let (runs, go) = (bin.join("runs"), bin.join("go"));
    script(
        bin,
        &format!("{id}-cli"),
        &format!(
            "echo run >> '{}'\nwhile [ ! -e '{}' ]; do sleep 0.01; done\necho 1.2.3",
            runs.display(),
            go.display()
        ),
    );
}

fn runs(bin: &Path) -> usize {
    std::fs::read_to_string(bin.join("runs"))
        .map(|t| t.lines().count())
        .unwrap_or(0)
}

/// Waits until the script has started `n` times; panics after a minute.
async fn until_runs(bin: &Path, n: usize) {
    let wait = async {
        while runs(bin) < n {
            tokio::time::sleep(Duration::from_millis(10)).await
        }
    };
    tokio::time::timeout(Duration::from_secs(60), wait)
        .await
        .unwrap_or_else(|_| panic!("the check ran {} times, not {n}", runs(bin)));
}

#[tokio::test]
async fn two_readers_at_once_run_one_check() {
    let bin = TempDir::new().unwrap();
    held_cli(bin.path(), "held");
    let m = start(
        vec![builtin(&agent("held", "codex", &["HELD_KEY"], None))],
        bin.path(),
    )
    .await;
    let status = tokio::spawn({
        let m = m.clone();
        async move { m.get("held").await }
    });
    until_runs(bin.path(), 1).await;
    // A reader that would not take any held answer joins the running check.
    let fresh = tokio::spawn({
        let m = m.clone();
        async move { m.checked_commands("held", Duration::ZERO).await }
    });
    for _ in 0..3 {
        tokio::task::yield_now().await
    }
    std::fs::write(bin.path().join("go"), "").unwrap();
    let fresh = fresh.await.unwrap().unwrap();
    assert!(matches!(
        status.await.unwrap().unwrap().state,
        PluginState::Ready
    ));
    assert_eq!(runs(bin.path()), 1, "one --version for both");
    assert_eq!(fresh.states.len(), 1);
    assert!(matches!(&fresh.states[0], (name, CommandState::Ready { .. }) if name == "held-cli"));
    // Held now: a reader that takes a minute-old answer runs nothing; one
    // that takes none runs one check more.
    assert_eq!(m.held_commands("held").unwrap(), Some(fresh.clone()));
    m.checked_commands("held", Duration::from_secs(60))
        .await
        .unwrap();
    assert_eq!(runs(bin.path()), 1);
    m.checked_commands("held", Duration::ZERO).await.unwrap();
    assert_eq!(runs(bin.path()), 2);
    // Enabling forgets the answer, and its status read starts a check; a
    // list meanwhile has no answer to take and waits for that check.
    std::fs::remove_file(bin.path().join("go")).unwrap();
    let enabling = tokio::spawn({
        let m = m.clone();
        async move { m.set_enabled("held", true).await }
    });
    until_runs(bin.path(), 3).await;
    let list = tokio::spawn({
        let m = m.clone();
        async move { m.list().await }
    });
    for _ in 0..3 {
        tokio::task::yield_now().await
    }
    std::fs::write(bin.path().join("go"), "").unwrap();
    enabling.await.unwrap().unwrap();
    list.await.unwrap();
    assert_eq!(
        runs(bin.path()),
        3,
        "the list ran no check of its own: it waited for the one enabling started, or took its answer"
    );
}

#[tokio::test]
async fn readers_left_alone_when_the_check_s_caller_gave_up_run_one_check_between_them() {
    let bin = TempDir::new().unwrap();
    held_cli(bin.path(), "held");
    let m = start(
        vec![builtin(&agent("held", "codex", &["HELD_KEY"], None))],
        bin.path(),
    )
    .await;
    let reader = |m: &PluginManager| {
        tokio::spawn({
            let m = m.clone();
            async move { m.checked_commands("held", Duration::ZERO).await }
        })
    };
    let first = reader(&m);
    until_runs(bin.path(), 1).await;
    // Three readers join the check the first one runs.
    let joiners = [reader(&m), reader(&m), reader(&m)];
    for _ in 0..3 {
        tokio::task::yield_now().await
    }
    first.abort();
    until_runs(bin.path(), 2).await; // one of the three checks again
    for _ in 0..3 {
        tokio::task::yield_now().await
    }
    std::fs::write(bin.path().join("go"), "").unwrap();
    for joiner in joiners {
        assert!(joiner.await.unwrap().is_ok(), "every reader left answered");
    }
    assert_eq!(
        runs(bin.path()),
        2,
        "one check for the three, never one each"
    );
}

#[tokio::test]
async fn a_disabled_plugin_s_commands_are_not_checked_on_request() {
    let bin = TempDir::new().unwrap();
    script(bin.path(), "off-cli", "echo 1.2.3");
    let m = start(
        vec![builtin(&agent("off", "codex", &["OFF_KEY"], None))],
        bin.path(),
    )
    .await;
    m.set_enabled("off", false).await.unwrap();
    assert!(matches!(
        m.checked_commands("off", Duration::ZERO).await,
        Err(ManagerError::Disabled)
    ));
}

#[tokio::test]
async fn a_name_the_guard_denies_logs_no_look_up() {
    let logs = logs();
    let bin = TempDir::new().unwrap();
    script(bin.path(), "denied-cli", "echo 1.0.0");
    let finder = CommandFinder::new(vec![bin.path().to_path_buf()]).never_looked_up("denied-cli");
    let m = start_with(
        vec![builtin(&agent("denied", "codex", &["DENIED_KEY"], None))],
        finder,
    )
    .await;
    m.list().await;
    m.checked_commands("denied", Duration::ZERO).await.unwrap();
    assert!(
        !logs
            .text()
            .contains(&format!("{AGENT_COMMAND_LOOKED_UP} plugin=denied")),
        "{}",
        logs.text()
    );
}

// ---------------------------------------------------------------------------
// The Codex provider's check

/// A command `<id>-cli` whose `--version` appends the value it was given
/// for `CODEX_HOME` (`unset` when it has none) to `<bin>/<id>.home`, then
/// prints `1.2.3`. Never the real program.
fn home_cli(bin: &Path, id: &str) -> PathBuf {
    let seen = bin.join(format!("{id}.home"));
    script(
        bin,
        &format!("{id}-cli"),
        &format!(
            "echo \"${{CODEX_HOME-unset}}\" >> '{}'\necho 1.2.3",
            seen.display()
        ),
    );
    seen
}

#[tokio::test]
async fn the_codex_provider_s_check_is_given_a_codex_home_that_cannot_be_written() {
    let bin = TempDir::new().unwrap();
    let seen = home_cli(bin.path(), "boxed");
    let m = start(
        vec![builtin(&agent("boxed", "codex", &["BOXED_KEY"], None))],
        bin.path(),
    )
    .await;
    // The shared check, and the fresh one of `command_state`.
    m.checked_commands("boxed", Duration::ZERO).await.unwrap();
    assert!(matches!(
        m.command_state("boxed", "boxed-cli").await.unwrap(),
        CommandState::Ready { .. }
    ));
    assert_eq!(
        std::fs::read_to_string(&seen).unwrap(),
        "/dev/null/codex\n/dev/null/codex\n"
    );
}

#[tokio::test]
async fn a_provider_of_another_program_is_not_given_a_codex_home() {
    let bin = TempDir::new().unwrap();
    let seen = home_cli(bin.path(), "plain");
    let m = start(
        vec![builtin(&agent(
            "plain",
            "claude_code",
            &["PLAIN_KEY"],
            None,
        ))],
        bin.path(),
    )
    .await;
    m.checked_commands("plain", Duration::ZERO).await.unwrap();
    // A check inherits the environment of the process that runs it, so the
    // value is whatever this test run has (`unset` where it has none):
    // what is held is that the daemon did not set its own.
    assert_ne!(std::fs::read_to_string(&seen).unwrap(), "/dev/null/codex\n");
}

/// A runtime that answers every sync with an empty last page, and counts
/// them.
#[derive(Default)]
struct Quiet(AtomicUsize);

#[async_trait]
impl PluginRuntime for Quiet {
    fn mode(&self) -> HostMode {
        HostMode::InProcess
    }

    async fn sync(&self, _call: CallHandle, _req: SyncRequest) -> Result<SyncPage, CallError> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Ok(SyncPage::new(vec![]).with_done(true))
    }
}

/// Waits until `runtime` has answered `n` syncs and no run of `id` is left;
/// panics after a minute. A status read of a plugin with resources checks
/// no command.
async fn until_synced(m: &PluginManager, id: &str, runtime: &Quiet, n: usize) {
    let wait = async {
        loop {
            let resource = &status(m, id).await.resources[0];
            if runtime.0.load(Ordering::SeqCst) >= n
                && resource.last_ok_at.is_some()
                && !resource.syncing
            {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await
        }
    };
    tokio::time::timeout(Duration::from_secs(60), wait)
        .await
        .unwrap_or_else(|_| panic!("{id} did not end its run {n}"));
}

#[tokio::test]
async fn an_install_checks_the_codex_provider_in_its_boxed_home_and_holds_the_answer() {
    let bin = TempDir::new().unwrap();
    let seen = home_cli(bin.path(), "placed");
    // A stand-in mise that installs nothing and says it did.
    script(bin.path(), "mise", "exit 0");
    let provider = agent("placed", "codex", &["PLACED_KEY"], None).replace(
        "label = \"placed CLI\"",
        "label = \"placed CLI\"\ninstall = { mise = \"placed-cli\" }",
    )
        + "\n[[resources]]\nkind = \"items\"\nlabel = \"Items\"\ninterval_secs = 3600\n";
    let runtime = Arc::new(Quiet::default());
    let m = start(
        vec![LoadedPlugin {
            backend: Ok(PluginBackend::Code(runtime.clone())),
            ..builtin(&provider)
        }],
        bin.path(),
    )
    .await;
    let checks = || {
        let text = std::fs::read_to_string(&seen).unwrap();
        text.lines().map(str::to_owned).collect::<Vec<_>>()
    };
    // Its first run checked its commands, once.
    until_synced(&m, "placed", &runtime, 1).await;
    let before = checks().len();
    assert_eq!(before, 1);

    // The install runs two checks, each in the boxed home: the installer's
    // own after mise, then the manager's.
    let answer = m.install_command("placed", "placed-cli").await.unwrap();
    assert_eq!(answer.plugin.state, PluginState::Ready);
    // The install renewed the plugin, which makes a run due: that run takes
    // the answer the install holds and runs no `--version` of its own, and
    // neither does a status read.
    until_synced(&m, "placed", &runtime, 2).await;
    assert_eq!(status(&m, "placed").await.state, PluginState::Ready);
    assert_eq!(
        checks(),
        ["/dev/null/codex"; 3],
        "the first run's check, then the install's two, and none for the run after it"
    );
    assert!(m.held_commands("placed").unwrap().is_some());
}

// ---------------------------------------------------------------------------
// The built-in agent providers

#[test]
fn the_three_agent_providers_are_embedded_as_the_design_gives_them() {
    let plugins = embedded_plugins();
    let ids: Vec<&str> = plugins.iter().map(|p| p.manifest.id().as_ref()).collect();
    assert_eq!(
        ids,
        [
            "feedback",
            "claude-code",
            "agy",
            "codex",
            "strands-box",
            "docker-sandboxes"
        ]
    );
    let get = |id: &str| {
        plugins
            .iter()
            .find(|p| p.manifest.id().as_ref() == id)
            .unwrap()
    };
    for (id, name, command, label, min, url, mise) in [
        (
            CLAUDE_CODE_PLUGIN_ID,
            "Claude Code",
            "claude",
            "Claude Code",
            "2.1.331",
            "https://code.claude.com/docs/en/setup",
            "claude",
        ),
        (
            AGY_PLUGIN_ID,
            "agy",
            "agy",
            "agy",
            "1.5.18",
            "https://antigravity.google/docs/cli/install",
            "agy",
        ),
        (
            CODEX_PLUGIN_ID,
            "Codex",
            "codex",
            "Codex",
            "0.151.0",
            "https://github.com/openai/codex",
            "codex",
        ),
    ] {
        let p = get(id);
        let m = &p.manifest;
        assert_eq!(p.origin, Origin::Builtin);
        assert_eq!(
            (
                m.name(),
                m.version().to_string().as_str(),
                m.contract(),
                m.host()
            ),
            (name, "0.1.0", 1, HostMode::InProcess)
        );
        assert!(
            m.resources().is_empty()
                && m.tools().is_empty()
                && m.hosts().is_empty()
                && m.secrets().is_empty()
                && m.settings().is_empty()
                && m.provides().secrets.is_none()
        );
        assert_eq!(m.commands().len(), 1);
        let c = &m.commands()[0];
        assert_eq!((c.name.as_str(), c.label.as_str()), (command, label));
        assert_eq!(
            c.min_version.as_ref().map(ToString::to_string).as_deref(),
            Some(min)
        );
        assert_eq!(c.install_url.as_deref(), Some(url));
        // mise's own registry name: a native program, with no Node.js.
        assert_eq!(c.install.get("mise").map(String::as_str), Some(mise));
        assert_eq!(c.install.len(), 1);
        assert!(c.env.is_empty());
        let b = m
            .provides()
            .agent
            .as_ref()
            .unwrap()
            .command
            .as_ref()
            .unwrap();
        assert_eq!(b.command, command);
    }
    let role = |id: &str| get(id).manifest.provides().agent.clone().unwrap();
    let claude = role(CLAUDE_CODE_PLUGIN_ID);
    assert_eq!(
        claude.sign_in_variables, CLAUDE_CODE_SIGN_IN_VARIABLES,
        "in its order"
    );
    assert_eq!(claude.sign_in_folder.as_deref(), CLAUDE_CODE_SIGN_IN.folder);
    assert_eq!(
        (claude.default_model.as_deref(), claude.windows()),
        (None, PlanWindows::InTurn)
    );
    let b = claude.command.unwrap();
    assert_eq!(
        (b.adapter.as_str(), b.plan_windows_args, b.fixed_env.len()),
        ("claude_code", None, 0)
    );
    let agy = role(AGY_PLUGIN_ID);
    assert_eq!(
        agy.sign_in_variables,
        ["AGY_ADC_AUTH", "GEMINI_API_KEY", "GOOGLE_GEMINI_BASE_URL"]
    );
    assert_eq!(agy.sign_in_folder, None);
    assert_eq!(
        (agy.default_model.as_deref(), agy.windows()),
        (Some("gemini-3.8-flash-medium"), PlanWindows::OwnRun)
    );
    let b = agy.command.unwrap();
    assert_eq!(b.adapter, "agy");
    assert_eq!(
        b.plan_windows_args,
        Some(vec!["-p".to_owned(), "/usage".to_owned()])
    );
    assert_eq!(
        b.fixed_env,
        BTreeMap::from([("AGY_CLI_DISABLE_AUTO_UPDATE".to_owned(), "true".to_owned())])
    );
    let codex = role(CODEX_PLUGIN_ID);
    assert_eq!(
        codex.sign_in_variables,
        [
            "CODEX_API_KEY",
            "OPENAI_API_KEY",
            "CODEX_ACCESS_TOKEN",
            "OPENAI_BASE_URL"
        ]
    );
    assert_eq!(codex.sign_in_folder.as_deref(), Some("CODEX_HOME"));
    assert_eq!(
        (codex.default_model.as_deref(), codex.windows()),
        (None, PlanWindows::NotRead)
    );
    let b = codex.command.unwrap();
    assert_eq!(
        (b.adapter.as_str(), b.plan_windows_args, b.fixed_env.len()),
        ("codex", None, 0)
    );
}

#[test]
fn no_variable_is_in_two_agent_providers_rules() {
    let mut seen = std::collections::BTreeSet::new();
    for p in embedded_plugins() {
        if let Some(role) = &p.manifest.provides().agent {
            for name in role.sign_in_names() {
                assert!(seen.insert(name.to_owned()), "{name} twice");
            }
        }
    }
    assert_eq!(seen.len(), 20 + 3 + 5);
}

#[test]
fn each_program_s_name_and_adapter_are_its_built_in_plugin_s() {
    let mut programs = Vec::new();
    for plugin in embedded_plugins() {
        let Some(binding) = plugin
            .manifest
            .provides()
            .agent
            .as_ref()
            .and_then(|r| r.command.as_ref())
        else {
            continue;
        };
        let program = AgentProgram::from_adapter(&binding.adapter)
            .expect("a built-in provider's adapter is a program's");
        assert_eq!(
            program.name(),
            plugin.manifest.name(),
            "{}",
            plugin.manifest.id()
        );
        programs.push(program);
    }
    // Each program has its provider, so the loop above read all three.
    assert_eq!(programs, AgentProgram::ALL);
}

#[tokio::test]
async fn the_daemon_honours_its_three_agent_providers() {
    let bin = TempDir::new().unwrap(); // none of the three programs is there
    let m = start(embedded_plugins(), bin.path()).await;
    let honoured: Vec<(String, String)> = m
        .agent_providers()
        .iter()
        .map(|p| (p.plugin_id.clone(), p.adapter().to_owned()))
        .collect();
    assert_eq!(
        honoured,
        [
            ("claude-code".into(), "claude_code".into()),
            ("agy".into(), "agy".into()),
            ("codex".into(), "codex".into())
        ]
    );
    for id in [CLAUDE_CODE_PLUGIN_ID, AGY_PLUGIN_ID, CODEX_PLUGIN_ID] {
        let s = status(&m, id).await;
        assert!(s.builtin && s.enabled && s.not_honoured.is_empty(), "{s:?}");
        assert_eq!(s.provides, ["agent"]);
        assert!(
            matches!(&s.state, PluginState::NeedsSetup { commands, .. } if commands[0].reason == "not installed")
        );
    }
    assert_eq!(
        status(&m, FEEDBACK_PLUGIN_ID).await.provides,
        Vec::<String>::new()
    );
}
