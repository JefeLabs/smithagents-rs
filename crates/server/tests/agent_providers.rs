//! Built-in agent providers, the plugin categories, and how the manager
//! honours, checks and refuses agent providers.
//!
//! Every command is a script a test writes into its own temporary folder,
//! the only place the manager's `CommandFinder` looks: no real `claude`,
//! `agy`, `codex`, `mise` or other installed program is found or run.
#![cfg(unix)]

use std::path::Path;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use smithagents_core::plugin::PluginStatus;
use smithagents_plugin_host::{CallError, CallHandle, CommandFinder, PluginRuntime, StaticSecrets};
use smithagents_plugin_protocol::{HostMode, Manifest, SyncPage, SyncRequest};
use smithagents_server::events::EventBus;
use smithagents_server::plugins::{LoadedPlugin, ManagerConfig, Origin, PluginManager};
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
    PluginManager::start(
        Store::open_in_memory().await.unwrap(),
        EventBus::new(256),
        Arc::new(StaticSecrets(Default::default())),
        plugins,
        ManagerConfig {
            commands: CommandFinder::new(vec![bin.to_path_buf()]),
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
        runtime: Ok(Arc::new(Refusing)),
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
    tools.manifest.resources.clear();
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
    assert_eq!(
        (first.binding.command.as_str(), first.command.name.as_str()),
        ("first-cli", "first-cli")
    );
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
            && line.contains("plugin.toml is not valid here: an installed plugin cannot provide agent programs until approving a third party's commands is built")),
        "{logged}"
    );
}
