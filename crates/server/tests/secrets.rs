//! The secrets service: the order a plugin's secret is looked for in, the
//! file read when it changes, the states and the overview, checks, forgets,
//! and the edits the app asks for.
//!
//! Every program a test runs is `sh`, a standard tool, or a script the test
//! wrote into its own scratch folders; the service's `CommandFinder` looks in
//! the test's own `bin` only. A variable a test sets has a name no other test
//! uses, and a guard removes it also when an assertion fails; a test that
//! sets a daemon variable (`SMITHAGENTS_SECRET_<PLUGIN>__<KEY>`) gives it a
//! plugin id no other test uses.
#![cfg(unix)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use chrono::{DateTime, Utc};
use smithagents_core::event::EventKind;
use smithagents_core::secrets::{
    AgentVariable, FileState, FileStatus, PointerInput, SecretOrigin, SecretState, SecretStatus,
    SecretsOverview, UnusedEntry,
};
use smithagents_plugin_host::{CommandFinder, SecretSource, Unresolved};
use smithagents_plugin_protocol::{Manifest, PluginId};
use smithagents_server::events::EventBus;
use smithagents_server::paths::Paths;
use smithagents_server::plugins::{LoadedPlugin, Origin};
use smithagents_server::secrets::{
    AgentEnvSource, CheckScope, EnvFailure, SecretsError, SecretsService,
};
use tempfile::TempDir;
use tracing::Instrument;

const HEADER: &str = "# Where SmithAgents finds secrets. Pointers only: never put a value here.";

const GH_COMMAND: &str = "[[commands]]\nname = \"gh\"\nlabel = \"GitHub CLI\"\n";
const GH_TOKEN: &str = "[[secrets]]\nkey = \"token\"\nlabel = \"GitHub sign-in\"\n\
                        help = \"Run: gh auth login\"\n\
                        from_command = { command = \"gh\", args = [\"auth\", \"token\"] }\n";

fn id(text: &str) -> PluginId {
    text.parse().unwrap()
}

fn manifest(id: &str, name: &str, extra: &str) -> Manifest {
    Manifest::parse(&format!(
        "id = \"{id}\"\nname = \"{name}\"\nversion = \"1.0.0\"\ncontract = 1\n\
         host = \"in-process\"\nhosts = [\"api.example.com\"]\n{extra}"
    ))
    .unwrap()
}

/// A plugin whose runtime never loads: the service reads only its manifest.
fn loaded(manifest: Manifest, origin: Origin) -> LoadedPlugin {
    LoadedPlugin {
        manifest,
        origin,
        backend: Err("never runs".into()),
        icons: Vec::new(),
        notes: Vec::new(),
    }
}

/// A built-in plugin like the GitHub one: its `token` comes from
/// `gh auth token` when nothing else points anywhere.
fn gh_plugin(id: &str) -> LoadedPlugin {
    loaded(
        manifest(
            id,
            &format!("Plugin {id}"),
            &format!("{GH_COMMAND}{GH_TOKEN}"),
        ),
        Origin::Builtin,
    )
}

/// An installed plugin that declares `keys`.
fn plain_plugin(id: &str, keys: &[&str]) -> LoadedPlugin {
    let secrets: String = keys
        .iter()
        .map(|key| format!("[[secrets]]\nkey = \"{key}\"\nlabel = \"Token {key}\"\n"))
        .collect();
    loaded(
        manifest(id, &format!("Plugin {id}"), &secrets),
        Origin::Installed,
    )
}

/// Writes an executable shell script at `path`.
fn script(path: &Path, body: &str) {
    fs::write(path, format!("#!/bin/sh\n{body}\n")).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
}

/// The lines of a file, none when it is missing.
fn lines(path: &Path) -> Vec<String> {
    fs::read_to_string(path)
        .map(|text| text.lines().map(str::to_owned).collect())
        .unwrap_or_default()
}

/// Removes a variable the test set when dropped, also when an assertion
/// fails first.
struct Unset(&'static str);

impl Drop for Unset {
    fn drop(&mut self) {
        std::env::remove_var(self.0);
    }
}

fn set_var(name: &'static str, value: impl AsRef<std::ffi::OsStr>) -> Unset {
    std::env::set_var(name, value);
    Unset(name)
}

/// A scratch home with its `secrets.toml`, a scratch `bin` that only the
/// service's `CommandFinder` searches, a folder for logs and value files,
/// and the bus the service publishes on.
struct Fixture {
    _dir: TempDir,
    home: PathBuf,
    bin: PathBuf,
    scratch: PathBuf,
    bus: EventBus,
    svc: SecretsService,
}

impl Fixture {
    /// `fixture-gh` (built in, its token from `gh auth token`), `plain-plug`
    /// (installed, declaring `token`), and a built-in plugin like
    /// `fixture-gh` for each of `extra`.
    fn new(extra: &[&str]) -> Fixture {
        let mut plugins = vec![
            gh_plugin("fixture-gh"),
            plain_plugin("plain-plug", &["token"]),
        ];
        plugins.extend(extra.iter().map(|id| gh_plugin(id)));
        Fixture::with(plugins)
    }

    fn with(plugins: Vec<LoadedPlugin>) -> Fixture {
        let dir = TempDir::new().unwrap();
        let path = |name: &str| {
            let path = dir.path().join(name);
            fs::create_dir(&path).unwrap();
            path
        };
        let (home, bin, scratch) = (path("home"), path("bin"), path("scratch"));
        let bus = EventBus::new(1024);
        let svc = SecretsService::new(
            &Paths { home: home.clone() },
            &plugins,
            CommandFinder::new(vec![bin.clone()]),
            bus.clone(),
            None,
        );
        Fixture {
            _dir: dir,
            home,
            bin,
            scratch,
            bus,
            svc,
        }
    }

    fn file(&self) -> PathBuf {
        self.home.join("secrets.toml")
    }

    /// Replaces `secrets.toml` with `text` and `mode`, as an editor that
    /// saves to a new file and renames it does.
    fn write(&self, text: &str, mode: u32) {
        let new = self.home.join("secrets.toml.new");
        fs::write(&new, text).unwrap();
        fs::set_permissions(&new, fs::Permissions::from_mode(mode)).unwrap();
        fs::rename(&new, self.file()).unwrap();
    }

    fn read(&self) -> String {
        fs::read_to_string(self.file()).unwrap()
    }

    fn chmod_file(&self, mode: u32) {
        fs::set_permissions(self.file(), fs::Permissions::from_mode(mode)).unwrap();
    }

    /// Writes `bin/gh`, which logs each run's arguments and then runs `body`.
    fn gh(&self, body: &str) {
        let log = self.scratch.join("gh.log");
        script(
            &self.bin.join("gh"),
            &format!("printf '%s\\n' \"$*\" >> '{}'\n{body}", log.display()),
        );
    }

    /// Every run of `bin/gh`, as its arguments.
    fn gh_runs(&self) -> Vec<String> {
        lines(&self.scratch.join("gh.log"))
    }

    /// Every event the service published, oldest first.
    fn events(&self) -> Vec<EventKind> {
        self.bus
            .subscribe(Some(0))
            .unwrap()
            .backlog
            .into_iter()
            .map(|event| event.kind)
            .collect()
    }

    fn updates(&self) -> usize {
        self.events()
            .iter()
            .filter(|kind| **kind == EventKind::SecretsUpdated {})
            .count()
    }
}

async fn value(fx: &Fixture, plugin: &str, key: &str) -> Option<String> {
    fx.svc
        .resolve(&id(plugin), key)
        .await
        .ok()
        .map(|secret| secret.expose().to_string())
}

fn secret<'a>(o: &'a SecretsOverview, plugin: &str, key: &str) -> &'a SecretStatus {
    o.plugins
        .iter()
        .find(|p| p.plugin_id == plugin)
        .and_then(|p| p.secrets.iter().find(|s| s.key == key))
        .unwrap_or_else(|| panic!("{plugin}.{key} is in the overview"))
}

fn secret_mut<'a>(o: &'a mut SecretsOverview, plugin: &str, key: &str) -> &'a mut SecretStatus {
    o.plugins
        .iter_mut()
        .find(|p| p.plugin_id == plugin)
        .and_then(|p| p.secrets.iter_mut().find(|s| s.key == key))
        .unwrap_or_else(|| panic!("{plugin}.{key} is in the overview"))
}

fn env_in(name: &str) -> PointerInput {
    PointerInput::Env { name: name.into() }
}

fn provider_in(provider: &str, reference: &str) -> PointerInput {
    PointerInput::Provider {
        provider: provider.into(),
        reference: reference.into(),
    }
}

fn plugin_command() -> SecretOrigin {
    SecretOrigin::PluginCommand {
        command: "gh".into(),
        label: "GitHub CLI".into(),
    }
}

/// The variant's name, to compare refusals in a table.
fn variant(err: &SecretsError) -> &'static str {
    match err {
        SecretsError::UnknownPlugin => "UnknownPlugin",
        SecretsError::NotDeclared => "NotDeclared",
        SecretsError::InvalidPointer(_) => "InvalidPointer",
        SecretsError::UnknownProvider => "UnknownProvider",
        SecretsError::FileUnusable(_) => "FileUnusable",
        SecretsError::Io => "Io",
        SecretsError::InvalidVariable(_) => "InvalidVariable",
        SecretsError::VariableNotFound => "VariableNotFound",
    }
}

/// What the check warns of an `env` pointer whose variable every agent
/// inherits.
const INHERITED_POINTER: &str = "Agents of every daemon started from the same environment can \
                                 read the variable this points at. Point at a variable named \
                                 SMITHAGENTS_SECRET_…, a command or a provider.";

/// A variable of `[agent_env]` as the overview lists it before anything
/// resolved it. Every `env` pointer of these tests reads an `A1_…` variable,
/// which agents inherit: it is warned of.
fn unchecked(name: &str, origin: SecretOrigin) -> AgentVariable {
    let warning = matches!(origin, SecretOrigin::Env { .. }).then(|| INHERITED_POINTER.to_owned());
    AgentVariable {
        name: name.into(),
        origin,
        state: SecretState::Unchecked,
        message: None,
        checked_at: None,
        warning,
    }
}

fn env_origin(name: &str) -> SecretOrigin {
    SecretOrigin::Env { name: name.into() }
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

/// Everything this test binary logs, from every test and every thread, at
/// every level. Global on purpose, as in `plugin_manager.rs`: a subscriber
/// set for one thread misses events whose call site another test's thread
/// reached first, and a line logged off the test's thread (a blocking task,
/// another worker) is seen too.
fn logs() -> &'static Logs {
    static LOGS: OnceLock<Logs> = OnceLock::new();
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

#[tokio::test]
async fn a_plugin_secret_follows_its_entry_then_the_daemon_variable_then_its_command() {
    let mut plugins = vec![
        gh_plugin("order-plug"),
        plain_plugin("plain-plug", &["token"]),
    ];
    // An installed plugin's `from_command` is never run.
    plugins.push(loaded(
        manifest(
            "installed-gh",
            "Installed",
            &format!("{GH_COMMAND}{GH_TOKEN}"),
        ),
        Origin::Installed,
    ));
    let fx = Fixture::with(plugins);
    let _unset = (
        Unset("SMITHAGENTS_SECRET_ORDER_PLUG__TOKEN"),
        Unset("A1_SVC_ENTRY_V1"),
    );
    fx.gh("echo gh-5ecret");
    assert_eq!(
        value(&fx, "order-plug", "token").await.as_deref(),
        Some("gh-5ecret")
    );
    std::env::set_var("SMITHAGENTS_SECRET_ORDER_PLUG__TOKEN", "daemon-5ecret");
    assert_eq!(
        value(&fx, "order-plug", "token").await.as_deref(),
        Some("daemon-5ecret")
    );
    std::env::set_var("A1_SVC_ENTRY_V1", "entry-5ecret");
    fx.write(
        "[order-plug]\ntoken = { env = \"A1_SVC_ENTRY_V1\" }\n",
        0o600,
    );
    assert_eq!(
        value(&fx, "order-plug", "token").await.as_deref(),
        Some("entry-5ecret")
    );
    assert_eq!(fx.gh_runs(), ["auth token"]);

    let nothing = Unresolved("nothing is configured for it".into());
    assert_eq!(
        fx.svc
            .resolve(&id("plain-plug"), "token")
            .await
            .unwrap_err(),
        nothing
    );
    assert_eq!(
        fx.svc
            .resolve(&id("installed-gh"), "token")
            .await
            .unwrap_err(),
        nothing
    );
    assert_eq!(
        fx.gh_runs(),
        ["auth token"],
        "an installed plugin's command"
    );
    let o = fx.svc.overview().await;
    assert_eq!(
        secret(&o, "installed-gh", "token").origin,
        SecretOrigin::None
    );
    assert_eq!(
        secret(&o, "order-plug", "token").origin,
        SecretOrigin::Env {
            name: "A1_SVC_ENTRY_V1".into()
        }
    );

    // A key or a plugin the service does not know follows nothing.
    assert_eq!(
        fx.svc
            .resolve(&id("order-plug"), "other")
            .await
            .unwrap_err(),
        nothing
    );
    assert_eq!(
        fx.svc.resolve(&id("no-such"), "token").await.unwrap_err(),
        nothing
    );
    // `get` gives the value, or none, and never an error.
    assert_eq!(
        fx.svc
            .get(&id("order-plug"), "token")
            .await
            .unwrap()
            .map(|s| s.expose().to_string())
            .as_deref(),
        Some("entry-5ecret")
    );
    assert!(fx
        .svc
        .get(&id("plain-plug"), "token")
        .await
        .unwrap()
        .is_none());
}

#[tokio::test]
async fn an_entry_decides_alone_even_when_it_gives_nothing() {
    let fx = Fixture::new(&["decide-plug"]);
    let _unset = set_var("SMITHAGENTS_SECRET_DECIDE_PLUG__TOKEN", "daemon-5ecret");
    fx.gh("echo gh-5ecret");
    fx.write(
        "[decide-plug]\ntoken = { env = \"A1_SVC_NEVER_SET_V2\" }\n",
        0o600,
    );
    assert_eq!(
        fx.svc
            .resolve(&id("decide-plug"), "token")
            .await
            .unwrap_err(),
        Unresolved("the variable A1_SVC_NEVER_SET_V2 is not set".into())
    );
    fx.write("[decide-plug]\ntoken = { command = [\"true\"] }\n", 0o600);
    assert_eq!(
        fx.svc
            .resolve(&id("decide-plug"), "token")
            .await
            .unwrap_err(),
        Unresolved("its command printed nothing".into())
    );
    assert_eq!(fx.gh_runs(), Vec::<String>::new());
}

// The order says "when it is set and not empty": a daemon variable that is
// set and not UTF-8 is the source, and its sentence is the answer.
#[tokio::test]
async fn a_daemon_variable_that_is_not_utf8_is_the_source_and_fails_with_its_sentence() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;

    let fx = Fixture::new(&["utf-plug"]);
    let _unset = set_var(
        "SMITHAGENTS_SECRET_UTF_PLUG__TOKEN",
        OsStr::from_bytes(b"bad-5ecret-\xff"),
    );
    fx.gh("echo gh-5ecret");
    let err = fx.svc.resolve(&id("utf-plug"), "token").await.unwrap_err();
    assert_eq!(
        err,
        Unresolved("the variable SMITHAGENTS_SECRET_UTF_PLUG__TOKEN is not valid UTF-8".into())
    );
    assert_eq!(fx.gh_runs(), Vec::<String>::new(), "its own command");
    let o = fx.svc.overview().await;
    let status = secret(&o, "utf-plug", "token");
    assert_eq!(
        status.origin,
        SecretOrigin::DaemonVariable {
            name: "SMITHAGENTS_SECRET_UTF_PLUG__TOKEN".into()
        }
    );
    assert_eq!(status.state, SecretState::Failed);
}

// Review Focus 1.
#[tokio::test]
async fn a_file_with_a_mistake_resolves_nothing_until_it_is_fixed() {
    let fx = Fixture::new(&["fallback-plug"]);
    fx.gh("echo gh-5ecret");
    let _unset = set_var("SMITHAGENTS_SECRET_FALLBACK_PLUG__TOKEN", "daemon-5ecret");
    let large = format!("# {}\n", "x".repeat(1024 * 1024));
    for (text, mode, sentence) in [
        (
            "[fixture-gh]\ntoken = { env = \"X\" }\n",
            0o666,
            "secrets.toml cannot be used: it is writable by group or others",
        ),
        (
            "[fixture-gh]\n\ntoken = \"literal-5ecret\n",
            0o600,
            "secrets.toml cannot be used: it is not valid TOML (line 3)",
        ),
        (
            large.as_str(),
            0o600,
            "secrets.toml cannot be used: it cannot be read",
        ),
        // A FIFO is opened without waiting for a writer, and refused.
        (
            "fifo",
            0o600,
            "secrets.toml cannot be used: it cannot be read",
        ),
    ] {
        if text == "fifo" {
            fs::remove_file(fx.file()).unwrap();
            let made = std::process::Command::new("mkfifo")
                .arg(fx.file())
                .status()
                .unwrap();
            assert!(made.success());
        } else {
            fx.write(text, mode);
        }
        for plugin in ["fixture-gh", "fallback-plug"] {
            assert_eq!(
                fx.svc.resolve(&id(plugin), "token").await.unwrap_err(),
                Unresolved(sentence.into()),
                "{plugin}"
            );
        }
        let o = fx.svc.overview().await;
        assert_eq!(
            (o.file.state, o.file.message.as_deref()),
            (FileState::Unusable, Some(sentence))
        );
        // Shown as if the file had no entries, with the file's sentence.
        let gh = secret(&o, "fixture-gh", "token");
        assert_eq!(
            (&gh.origin, gh.state, gh.message.as_deref()),
            (&plugin_command(), SecretState::Failed, Some(sentence))
        );
        assert_eq!(
            secret(&o, "fallback-plug", "token").origin,
            SecretOrigin::DaemonVariable {
                name: "SMITHAGENTS_SECRET_FALLBACK_PLUG__TOKEN".into()
            }
        );
        assert!(o.unused.is_empty());
        assert!(!serde_json::to_string(&o).unwrap().contains("5ecret"));
    }
    assert_eq!(
        fx.gh_runs(),
        Vec::<String>::new(),
        "no fallback to the plugin's command"
    );
    let updates = fx.updates();
    fx.write("[other-plug]\nkey = { env = \"X\" }\n", 0o600); // fixed: no restart
    assert_eq!(
        value(&fx, "fixture-gh", "token").await.as_deref(),
        Some("gh-5ecret")
    );
    assert_eq!(
        value(&fx, "fallback-plug", "token").await.as_deref(),
        Some("daemon-5ecret")
    );
    assert!(
        fx.updates() > updates,
        "the fixed file is read and published"
    );
}

// Review Focus 4.
#[tokio::test]
async fn an_entry_changed_by_hand_is_used_at_the_next_resolution() {
    let fx = Fixture::new(&[]);
    fx.write(
        "[fixture-gh]\ntoken = { command = [\"sh\", \"-c\", \"echo old-5ecret\"] }\n",
        0o600,
    );
    assert_eq!(
        value(&fx, "fixture-gh", "token").await.as_deref(),
        Some("old-5ecret")
    );
    fx.write(
        "[fixture-gh]\ntoken = { command = [\"sh\", \"-c\", \"echo new-5ecret\"] }\n",
        0o600,
    );
    assert_eq!(
        value(&fx, "fixture-gh", "token").await.as_deref(),
        Some("new-5ecret")
    );

    // The same pointer in a file that was replaced: what it answered under
    // the old file is not used, and nothing had to age first.
    let value_file = fx.scratch.join("value");
    let text = format!(
        "[fixture-gh]\ntoken = {{ command = [\"sh\", \"-c\", \"cat '{}'\"] }}\n",
        value_file.display()
    );
    fs::write(&value_file, "a-5ecret\n").unwrap();
    fx.write(&text, 0o600);
    assert_eq!(
        value(&fx, "fixture-gh", "token").await.as_deref(),
        Some("a-5ecret")
    );
    fs::write(&value_file, "b-5ecret\n").unwrap();
    assert_eq!(
        value(&fx, "fixture-gh", "token").await.as_deref(),
        Some("a-5ecret"),
        "remembered while the file is the same"
    );
    fx.write(&text, 0o600);
    assert_eq!(
        value(&fx, "fixture-gh", "token").await.as_deref(),
        Some("b-5ecret")
    );
}

#[tokio::test]
async fn the_overview_runs_nothing_and_shows_origins_and_last_states() {
    let fx = Fixture::new(&[]);
    fx.gh("echo gh-5ecret");
    fx.write(
        "[plain-plug]\ntoken = { command = [\"/bin/sh\", \"-c\", \"echo pasted-5ecret\"] }\n\
         [gihub]\ntoken = { env = \"X\" }\n",
        0o600,
    );
    let o = fx.svc.overview().await;
    assert_eq!(fx.gh_runs(), Vec::<String>::new());
    let gh = secret(&o, "fixture-gh", "token");
    assert_eq!(gh.origin, plugin_command());
    assert_eq!((gh.state, gh.checked_at), (SecretState::Unchecked, None));
    assert_eq!(gh.message, None);
    assert_eq!(gh.help.as_deref(), Some("Run: gh auth login"));
    assert_eq!(gh.label, "GitHub sign-in");
    assert_eq!(
        secret(&o, "plain-plug", "token").origin,
        SecretOrigin::Command {
            program: "/bin/sh".into(),
            args: 2
        }
    );
    assert_eq!(
        o.unused,
        [UnusedEntry {
            table: "gihub".into(),
            key: "token".into()
        }]
    );
    assert_eq!(
        o.file,
        FileStatus {
            state: FileState::Ok,
            message: None
        }
    );
    assert!(o.providers.is_empty());
    assert!(!serde_json::to_string(&o).unwrap().contains("5ecret"));
    assert!(!format!("{o:?}").contains("5ecret"));

    fx.svc.resolve(&id("fixture-gh"), "token").await.unwrap();
    let gh = secret(&fx.svc.overview().await, "fixture-gh", "token").clone();
    assert_eq!(gh.state, SecretState::Ok);
    assert!(gh.checked_at.is_some());
    // A new entry for it: its origin is now env, and its state unchecked
    // again.
    fx.write("[fixture-gh]\ntoken = { env = \"A1_SVC_OV_V5\" }\n", 0o600);
    let gh = secret(&fx.svc.overview().await, "fixture-gh", "token").clone();
    assert_eq!(
        gh.origin,
        SecretOrigin::Env {
            name: "A1_SVC_OV_V5".into()
        }
    );
    assert_eq!(
        (gh.state, gh.message, gh.checked_at),
        (SecretState::Unchecked, None, None)
    );
    assert_eq!(fx.gh_runs(), ["auth token"]);
}

#[tokio::test]
async fn the_overview_lists_the_first_plugin_of_an_id_and_only_those_with_secrets() {
    let fx = Fixture::with(vec![
        plain_plugin("plain-plug", &["token"]),
        plain_plugin("plain-plug", &["other"]),
        plain_plugin("no-secrets", &[]),
        plain_plugin("an-early-id", &["second", "first"]),
    ]);
    fx.write(
        "[no-secrets]\nkey = { env = \"X\" }\n[plain-plug]\nother = { env = \"X\" }\n",
        0o600,
    );
    let o = fx.svc.overview().await;
    let listed: Vec<(&str, Vec<&str>)> = o
        .plugins
        .iter()
        .map(|p| {
            (
                p.plugin_id.as_str(),
                p.secrets.iter().map(|s| s.key.as_str()).collect(),
            )
        })
        .collect();
    assert_eq!(
        listed,
        [
            ("an-early-id", vec!["second", "first"]),
            ("plain-plug", vec!["token"])
        ]
    );
    assert_eq!(o.plugins[1].name, "Plugin plain-plug");
    assert!(o.agent_env.is_empty());
    assert_eq!(
        o.unused,
        [
            UnusedEntry {
                table: "no-secrets".into(),
                key: "key".into()
            },
            UnusedEntry {
                table: "plain-plug".into(),
                key: "other".into()
            }
        ]
    );
    assert!(matches!(
        fx.svc
            .set_pointer("plain-plug", "other", &env_in("X"))
            .await,
        Err(SecretsError::NotDeclared)
    ));
    // A loaded plugin that declares no secret is checked, with nothing to do.
    assert!(fx
        .svc
        .check(CheckScope::Plugin("no-secrets".into()))
        .await
        .is_ok());
}

// `[agent_env]` is no plugin's table: none of its entries is unused, even
// one whose name a plugin id could be mistaken for. A table named
// `agent-env` is a plugin's (a plugin id), and no plugin of that id is
// loaded. The variables are listed in `agent_env` instead.
#[tokio::test]
async fn an_agent_environment_entry_is_never_unused() {
    let fx = Fixture::new(&[]);
    fx.gh("echo gh-5ecret");
    let (agent, runs) = (fx.scratch.join("agent.sh"), fx.scratch.join("agent.log"));
    script(
        &agent,
        &format!("echo run >> '{}'\necho agent-5ecret", runs.display()),
    );
    fx.write(
        &format!(
            "[agent_env]\nGH_TOKEN = {{ env = \"A1_SVC_AGENT_ENV_V1\" }}\n\
             token = {{ command = [\"sh\", \"{}\"] }}\n\
             [gihub]\ntoken = {{ env = \"X\" }}\n\
             [agent-env]\nGH_TOKEN = {{ env = \"X\" }}\n",
            agent.display()
        ),
        0o600,
    );
    let o = fx.svc.overview().await;
    assert_eq!(
        o.file,
        FileStatus {
            state: FileState::Ok,
            message: None
        }
    );
    let unused = |table: &str, key: &str| UnusedEntry {
        table: table.into(),
        key: key.into(),
    };
    assert_eq!(
        o.unused,
        [unused("agent-env", "GH_TOKEN"), unused("gihub", "token")]
    );
    let command = SecretOrigin::Command {
        program: "sh".into(),
        args: 1,
    };
    assert_eq!(
        o.agent_env,
        [
            unchecked("GH_TOKEN", env_origin("A1_SVC_AGENT_ENV_V1")),
            unchecked("token", command.clone())
        ]
    );
    assert_eq!(
        lines(&runs),
        Vec::<String>::new(),
        "the overview runs nothing"
    );
    // A check of everything resolves the plugins' secrets and the variables
    // of `[agent_env]`, and lists none of them as unused.
    let o = fx.svc.check(CheckScope::All).await.unwrap();
    assert_eq!(secret(&o, "fixture-gh", "token").state, SecretState::Ok);
    assert_eq!(fx.gh_runs(), ["auth token"]);
    assert_eq!(lines(&runs), ["run"]);
    let found: Vec<(&str, SecretState)> = o
        .agent_env
        .iter()
        .map(|v| (v.name.as_str(), v.state))
        .collect();
    assert_eq!(
        found,
        [("GH_TOKEN", SecretState::Empty), ("token", SecretState::Ok)]
    );
    assert_eq!(
        o.unused,
        [unused("agent-env", "GH_TOKEN"), unused("gihub", "token")]
    );
    assert!(!format!("{o:?}").contains("5ecret"));
}

#[tokio::test]
async fn a_variable_the_caller_skips_is_never_resolved_and_never_refuses() {
    let fx = Fixture::new(&[]);
    let marker = fx.scratch.join("skipped-command-ran");
    fx.write(
        &format!(
            "[agent_env]\nA_ONE = {{ command = [\"sh\", \"-c\", \"echo one-5ecret\"] }}\n\
             A1_OTHER_KEY = {{ command = [\"sh\", \"-c\", \"touch {}; exit 3\"] }}\n",
            marker.display()
        ),
        0o600,
    );
    let skip = |name: &str| name == "A1_OTHER_KEY";
    let env = fx.svc.agent_env_except(&skip).await.unwrap();
    assert_eq!(env.names().collect::<Vec<_>>(), ["A_ONE"]);
    assert!(!marker.exists(), "a skipped variable's command never runs");

    // Asked for everything, the same entry refuses, and its command runs.
    let sentence = fx.svc.agent_env().await.unwrap_err();
    assert!(sentence.contains("A1_OTHER_KEY"), "{sentence}");
    assert!(marker.exists());
}

#[tokio::test]
async fn the_agent_environment_is_every_variable_resolved_or_why_not() {
    let fx = Fixture::new(&[]);
    let _unset = set_var("A1_AGENT_ENV_V1", "one-5ecret");
    assert!(
        fx.svc.agent_env().await.unwrap().is_empty(),
        "no file: no variables"
    );
    fx.write(
        "[plain-plug]\ntoken = { env = \"A1_AGENT_ENV_V1\" }\n",
        0o600,
    );
    assert!(
        fx.svc.agent_env().await.unwrap().is_empty(),
        "no table: no variables, and no plugin's secret"
    );
    fx.write(
        "[agent_env]\nB_TWO = { command = [\"sh\", \"-c\", \"echo two-5ecret\"] }\n\
         A_ONE = { env = \"A1_AGENT_ENV_V1\" }\n",
        0o600,
    );
    let env = fx.svc.agent_env().await.unwrap();
    assert_eq!(env.names().collect::<Vec<_>>(), ["A_ONE", "B_TWO"]);
    assert_eq!(env.get("A_ONE").unwrap().expose(), "one-5ecret");
    assert_eq!(env.get("B_TWO").unwrap().expose(), "two-5ecret");
    assert!(env.get("C_THREE").is_none());
    assert_eq!(format!("{env:?}"), r#"AgentEnv(["A_ONE", "B_TWO"])"#);
    assert!(!format!("{env:#?}").contains("5ecret"));

    // Every variable that does not resolve is named, by name, with its
    // sentence; one that resolves is not.
    fx.write(
        "[agent_env]\nB_TWO = { command = [\"sh\", \"-c\", \"exit 3\"] }\n\
         A_ONE = { env = \"A1_AGENT_ENV_UNSET_V1\" }\n",
        0o600,
    );
    assert_eq!(
        fx.svc.agent_env().await.unwrap_err(),
        "the agent's environment could not be put together: A_ONE (the variable \
         A1_AGENT_ENV_UNSET_V1 is not set); B_TWO (its command failed (exit status 3)). \
         See Settings, Secrets."
    );
    fx.write(
        "[agent_env]\nA_ONE = { env = \"A1_AGENT_ENV_V1\" }\n\
         B_TWO = { command = [\"sh\", \"-c\", \"exit 3\"] }\n",
        0o600,
    );
    assert_eq!(
        fx.svc.agent_env().await.unwrap_err(),
        "the agent's environment could not be put together: B_TWO (its command failed \
         (exit status 3)). See Settings, Secrets."
    );

    // While the file cannot be used, nothing resolves: the file's sentence.
    fx.write("[agent_env]\nA_ONE = { env = \"X\" }\n", 0o666);
    assert_eq!(
        fx.svc.agent_env().await.unwrap_err(),
        "the agent's environment could not be put together: secrets.toml cannot be used: \
         it is writable by group or others. See Settings, Secrets."
    );
    // A key that is not a variable's name says so, apart from an entry
    // whose `env` names no variable.
    fx.write("[agent_env]\nGH-TOKEN = { env = \"X\" }\n", 0o600);
    assert_eq!(
        fx.svc.agent_env().await.unwrap_err(),
        "the agent's environment could not be put together: secrets.toml cannot be used: \
         agent_env.GH-TOKEN: this name is not a variable's name (a letter or _, then up to \
         127 letters, digits or _). See Settings, Secrets."
    );
    fx.write("[agent_env]\nGH_TOKEN = { env = \"GH-TOKEN\" }\n", 0o600);
    assert_eq!(
        fx.svc.agent_env().await.unwrap_err(),
        "the agent's environment could not be put together: secrets.toml cannot be used: \
         agent_env.GH_TOKEN: a variable's name is a letter or _, then up to 127 letters, \
         digits or _. See Settings, Secrets."
    );
}

#[tokio::test]
async fn the_agent_environment_s_failure_comes_in_parts_and_its_sentence_is_unchanged() {
    let fx = Fixture::new(&[]);
    let _good = set_var("A1_AGENT_PARTS_GOOD_V1", "good-5ecret");
    assert!(
        fx.svc.agent_env_parts(&|_| false).await.unwrap().is_empty(),
        "no file: no variables"
    );
    fx.write(
        "[agent_env]\nNPM_TOKEN = { env = \"A1_AGENT_PARTS_UNSET_V1\" }\n\
         GOOD = { env = \"A1_AGENT_PARTS_GOOD_V1\" }\n\
         CLAUDE_CODE_OAUTH_TOKEN = { env = \"A1_AGENT_PARTS_UNSET_V2\" }\n",
        0o600,
    );
    let parts = fx.svc.agent_env_parts(&|_| false).await.unwrap_err();
    let EnvFailure::Variables(failed) = &parts else {
        panic!("{parts:?}")
    };
    assert_eq!(
        failed.iter().map(|(n, _)| n.as_str()).collect::<Vec<_>>(),
        ["CLAUDE_CODE_OAUTH_TOKEN", "NPM_TOKEN"]
    );
    assert_eq!(
        failed[0].1,
        "the variable A1_AGENT_PARTS_UNSET_V2 is not set"
    );
    assert_eq!(
        fx.svc.agent_env_except(&|_| false).await.unwrap_err(),
        parts.sentence()
    );
    assert_eq!(
        parts.sentence(),
        "the agent's environment could not be put together: CLAUDE_CODE_OAUTH_TOKEN (the \
         variable A1_AGENT_PARTS_UNSET_V2 is not set); NPM_TOKEN (the variable \
         A1_AGENT_PARTS_UNSET_V1 is not set). See Settings, Secrets."
    );
    // A skipped variable is not resolved, so it is not a failure.
    let parts = fx
        .svc
        .agent_env_parts(&|name| name == "CLAUDE_CODE_OAUTH_TOKEN")
        .await
        .unwrap_err();
    assert!(
        matches!(&parts, EnvFailure::Variables(failed) if failed.len() == 1 && failed[0].0 == "NPM_TOKEN"),
        "{parts:?}"
    );
    // A file that cannot be used.
    fx.write("[agent_env]\nA_ONE = { env = \"X\" }\n", 0o666);
    let parts = fx.svc.agent_env_parts(&|_| false).await.unwrap_err();
    let EnvFailure::File(file) = &parts else {
        panic!("{parts:?}")
    };
    assert_eq!(
        file,
        "secrets.toml cannot be used: it is writable by group or others"
    );
    assert_eq!(
        fx.svc.agent_env().await.unwrap_err(),
        parts.sentence(),
        "the sentence is the one the other tests pin"
    );
    assert_eq!(
        parts.sentence(),
        "the agent's environment could not be put together: secrets.toml cannot be used: \
         it is writable by group or others. See Settings, Secrets."
    );
}

#[tokio::test]
async fn the_overview_and_a_check_cover_the_variables() {
    let fx = Fixture::new(&[]);
    fx.gh("echo gh-5ecret");
    let (agent, runs) = (fx.scratch.join("agent.sh"), fx.scratch.join("agent.log"));
    script(
        &agent,
        &format!("echo run >> '{}'\necho two-5ecret", runs.display()),
    );
    // Written out of order: the overview lists them by name.
    let file = |a_one: &str| {
        format!(
            "[agent_env]\nB_TWO = {{ command = [\"sh\", \"{}\"] }}\n\
             A_ONE = {{ env = \"{a_one}\" }}\n",
            agent.display()
        )
    };
    fx.write(&file("A1_AGENT_CHECK_UNSET_V2"), 0o600);
    let command = SecretOrigin::Command {
        program: "sh".into(),
        args: 1,
    };
    let o = fx.svc.overview().await;
    assert_eq!(
        o.agent_env,
        [
            unchecked("A_ONE", env_origin("A1_AGENT_CHECK_UNSET_V2")),
            unchecked("B_TWO", command.clone())
        ]
    );
    assert_eq!(lines(&runs).len(), 0, "the overview runs nothing");
    let updates = fx.updates();

    let before = Utc::now();
    let o = fx.svc.check(CheckScope::AgentEnv).await.unwrap();
    let after = Utc::now();
    let [a, b] = &o.agent_env[..] else {
        panic!("two variables: {:?}", o.agent_env)
    };
    assert_eq!(
        (a.name.as_str(), &a.origin, a.state, a.message.as_deref()),
        (
            "A_ONE",
            &env_origin("A1_AGENT_CHECK_UNSET_V2"),
            SecretState::Empty,
            Some("the variable A1_AGENT_CHECK_UNSET_V2 is not set")
        )
    );
    assert_eq!(
        (b.name.as_str(), &b.origin, b.state, b.message.as_deref()),
        ("B_TWO", &command, SecretState::Ok, None)
    );
    for v in [a, b] {
        let at = v.checked_at.expect("checked");
        assert!(before <= at && at <= after, "{}: {at}", v.name);
    }
    assert_eq!(lines(&runs).len(), 1, "the command ran once");
    assert_eq!(fx.updates(), updates + 2, "two states changed");
    // It resolves no plugin's secret.
    assert_eq!(
        secret(&o, "fixture-gh", "token").state,
        SecretState::Unchecked
    );
    assert!(fx.gh_runs().is_empty());
    assert_eq!(fx.svc.overview().await.agent_env, o.agent_env);
    assert!(!serde_json::to_string(&o).unwrap().contains("5ecret"));
    assert!(!format!("{o:?}").contains("5ecret"));

    // A check of one plugin runs no command of `[agent_env]`.
    fx.svc
        .check(CheckScope::Plugin("fixture-gh".into()))
        .await
        .unwrap();
    assert_eq!(fx.gh_runs(), ["auth token"]);
    assert_eq!(lines(&runs).len(), 1);
    // A use takes the command's remembered answer; a check of the agent's
    // environment drops it and runs the command again. No state changed:
    // nothing is published.
    let updates = fx.updates();
    fx.svc.agent_env().await.unwrap_err();
    assert_eq!(lines(&runs).len(), 1);
    fx.svc.check(CheckScope::AgentEnv).await.unwrap();
    assert_eq!(lines(&runs).len(), 2);
    assert_eq!(fx.updates(), updates, "no state changed");
    // A check of everything runs it again, beside every plugin's secret.
    let o = fx.svc.check(CheckScope::All).await.unwrap();
    assert_eq!(lines(&runs).len(), 3);
    assert_eq!(fx.gh_runs().len(), 2);
    assert_eq!(secret(&o, "plain-plug", "token").state, SecretState::NotSet);
    assert_eq!(o.agent_env[1].state, SecretState::Ok);

    // A pointer changed by hand: its variable is unchecked until it is
    // found again; the other keeps what was found.
    fx.write(&file("A1_AGENT_CHECK_OTHER_V2"), 0o600);
    let o = fx.svc.overview().await;
    assert_eq!(
        o.agent_env[0],
        unchecked("A_ONE", env_origin("A1_AGENT_CHECK_OTHER_V2"))
    );
    assert_eq!(o.agent_env[1].state, SecretState::Ok);
    // While the file cannot be used, no variable is listed, and a check
    // finds none to resolve.
    fx.chmod_file(0o620);
    let o = fx.svc.check(CheckScope::AgentEnv).await.unwrap();
    assert_eq!(o.file.state, FileState::Unusable);
    assert!(o.agent_env.is_empty(), "{:?}", o.agent_env);
    assert_eq!(lines(&runs).len(), 3);
}

/// `set_variable(name, input)` is refused as the variant `want` with
/// `message`, and writes nothing.
async fn refused(fx: &Fixture, name: &str, input: PointerInput, want: &str, message: &str) {
    let before = fx.read();
    let err = fx.svc.set_variable(name, &input).await.expect_err(want);
    assert_eq!(
        (variant(&err), err.to_string().as_str()),
        (want, message),
        "{name:?}"
    );
    assert_eq!(fx.read(), before, "{name:?}: nothing written");
}

#[tokio::test]
async fn a_variable_is_set_and_removed_and_each_refusal_has_its_sentence() {
    let fx = Fixture::new(&[]);
    let _unset = Unset("A1_AGENT_SET_V3");
    assert!(matches!(
        fx.svc.remove_variable("GH_TOKEN").await,
        Err(SecretsError::VariableNotFound)
    ));
    assert!(!fx.file().exists(), "nothing to remove: nothing written");

    let v = fx
        .svc
        .set_variable("GH_TOKEN", &env_in("A1_AGENT_SET_V3"))
        .await
        .unwrap();
    assert_eq!(
        (v.name.as_str(), &v.origin, v.state, v.message.as_deref()),
        (
            "GH_TOKEN",
            &env_origin("A1_AGENT_SET_V3"),
            SecretState::Empty,
            Some("the variable A1_AGENT_SET_V3 is not set")
        )
    );
    assert!(v.checked_at.is_some());
    let text = fx.read();
    assert!(text.starts_with(&format!("{HEADER}\n\n")), "{text}");
    assert!(
        text.contains("[agent_env]") && text.contains("GH_TOKEN = { env = \"A1_AGENT_SET_V3\" }"),
        "{text}"
    );
    assert!(fx.events().contains(&EventKind::SecretsUpdated {}));
    assert_eq!(fx.svc.overview().await.agent_env, [v]);
    std::env::set_var("A1_AGENT_SET_V3", "set-5ecret");
    let v = fx
        .svc
        .set_variable("GH_TOKEN", &env_in("A1_AGENT_SET_V3"))
        .await
        .unwrap();
    assert_eq!((v.state, v.message), (SecretState::Ok, None));
    assert!(!fx.read().contains("5ecret"));

    let not_a_name = "A variable's name is a letter or _, then up to 127 letters, digits or _.";
    let reserved = "The names SMITHAGENTS_*, LD_*, DYLD_*, PATH and HOME are the daemon's: \
                    an agent's variable cannot have one.";
    let too_many = "This daemon's agents are given at most 64 variables.";
    let long = "A".repeat(129);
    for name in ["1X", "GH-TOKEN", "", long.as_str()] {
        refused(&fx, name, env_in("X"), "InvalidVariable", not_a_name).await;
    }
    for name in [
        "PATH",
        "HOME",
        "LD_PRELOAD",
        "DYLD_INSERT_LIBRARIES",
        "SMITHAGENTS_HOME",
    ] {
        refused(&fx, name, env_in("X"), "InvalidVariable", reserved).await;
    }
    // The name first, then the pointer, then its provider.
    refused(&fx, "PATH", env_in("1X"), "InvalidVariable", reserved).await;
    refused(&fx, "NPM_TOKEN", env_in("1X"), "InvalidPointer", not_a_name).await;
    refused(
        &fx,
        "NPM_TOKEN",
        provider_in("Fake_Vault", "team/x"),
        "InvalidPointer",
        "A provider is named by its plugin id.",
    )
    .await;
    refused(
        &fx,
        "NPM_TOKEN",
        provider_in("fake-vault", "team/x"),
        "UnknownProvider",
        "no plugin by that name provides secrets",
    )
    .await;

    // 64 in all: a 65th new name is refused, after its pointer and its
    // provider are; one of the 64 is replaced.
    for n in 0..63 {
        fx.svc
            .set_variable(&format!("V{n:02}"), &env_in("X"))
            .await
            .unwrap();
    }
    assert_eq!(fx.svc.overview().await.agent_env.len(), 64);
    refused(&fx, "V63", env_in("X"), "InvalidVariable", too_many).await;
    refused(&fx, "V63", env_in("1X"), "InvalidPointer", not_a_name).await;
    refused(
        &fx,
        "V63",
        provider_in("fake-vault", "team/x"),
        "UnknownProvider",
        "no plugin by that name provides secrets",
    )
    .await;
    fx.svc.set_variable("V00", &env_in("Y")).await.unwrap();
    assert!(fx.read().contains("V00 = { env = \"Y\" }"));

    fx.svc.remove_variable("GH_TOKEN").await.unwrap();
    assert!(!fx.read().contains("GH_TOKEN"));
    assert!(matches!(
        fx.svc.remove_variable("GH_TOKEN").await,
        Err(SecretsError::VariableNotFound)
    ));
    assert_eq!(
        SecretsError::VariableNotFound.to_string(),
        "no variable of that name"
    );
    assert!(!fx
        .svc
        .overview()
        .await
        .agent_env
        .iter()
        .any(|v| v.name == "GH_TOKEN"));
    // There is room again.
    fx.svc.set_variable("V63", &env_in("X")).await.unwrap();

    // A file that cannot be used is never written.
    fx.chmod_file(0o620);
    let before = fx.read();
    let unusable = "secrets.toml cannot be used: it is writable by group or others";
    assert!(matches!(
        fx.svc.set_variable("NEW_ONE", &env_in("X")).await,
        Err(SecretsError::FileUnusable(s)) if s == unusable
    ));
    assert!(matches!(
        fx.svc.remove_variable("V00").await,
        Err(SecretsError::FileUnusable(s)) if s == unusable
    ));
    assert_eq!(fx.read(), before);
}

// Decision 7: a failure found again for the same variable or the same
// plugin's secret is a debug line; a new state or sentence is a warning. The
// lines counted are this test's: it runs inside a span of its own, which the
// log prints on every line logged under it, and on a current-thread runtime.
// The log searched for what the file holds is the whole log, every test's
// and every thread's, at every level.
#[tokio::test(flavor = "current_thread")]
async fn a_repeated_failure_is_logged_at_warn_once() {
    let logs = logs();
    let fx = Fixture::new(&["warn-once-plug"]);
    let _unset = Unset("A1_AGENT_LOG_V4");
    const SPAN: &str = "a1_agent_env_warn_once";
    let mine = |level: &str, said: &str| {
        logs.text()
            .lines()
            .filter(|line| {
                line.contains(SPAN) && line.contains(&format!("{level} ")) && line.contains(said)
            })
            .count()
    };
    let variable = "a variable of the agent's environment did not resolve: \
                    its entry's variable is not set state=empty";
    async {
        fx.write(
            "[agent_env]\nA_ONE = { env = \"A1_AGENT_LOG_V4\" }\n",
            0o600,
        );
        for _ in 0..3 {
            fx.svc.agent_env().await.unwrap_err();
        }
        assert_eq!((mine("WARN", variable), mine("DEBUG", variable)), (1, 2));
        // Found resolving, then failing again: a warning again.
        std::env::set_var("A1_AGENT_LOG_V4", "log-5ecret");
        fx.svc.agent_env().await.unwrap();
        std::env::remove_var("A1_AGENT_LOG_V4");
        fx.svc.agent_env().await.unwrap_err();
        assert_eq!((mine("WARN", variable), mine("DEBUG", variable)), (2, 2));

        // A plugin's secret alike.
        fx.gh("exit 1");
        for _ in 0..2 {
            fx.svc
                .resolve(&id("warn-once-plug"), "token")
                .await
                .unwrap_err();
        }
        let secret = "a secret did not resolve: GitHub CLI is not signed in. Run: gh auth login \
                      plugin=warn-once-plug key=token state=signed_out";
        assert_eq!((mine("WARN", secret), mine("DEBUG", secret)), (1, 1));

        // A token pasted as a variable's name, and where its variable's
        // name belongs: the sentence names both, the log neither.
        let pasted = "ghp_fake5ecret0000000000000000000000000000";
        fx.write(
            &format!("[agent_env]\n{pasted} = {{ env = \"{pasted}_POINTED\" }}\n"),
            0o600,
        );
        let sentence = fx.svc.agent_env().await.unwrap_err();
        assert!(
            sentence.starts_with(&format!(
                "the agent's environment could not be put together: {pasted} (the variable \
                 {pasted}_POINTED is not set)"
            )),
            "{sentence}"
        );
        assert_eq!(mine("WARN", variable), 3, "a new consumer's failure");

        // The file cannot be used: its reason's class, once at warn. A
        // token pasted as a key that is no variable's name is not logged
        // either.
        fx.write("[agent_env]\nA_ONE = { env = \"X\" }\n", 0o666);
        for _ in 0..2 {
            fx.svc.agent_env().await.unwrap_err();
        }
        let file = "the agent's environment could not be put together: secrets.toml cannot be \
                    used: it is writable by group or others";
        assert_eq!((mine("WARN", file), mine("DEBUG", file)), (1, 1));
        let pasted_key = "ghp-fake5ecret0000000000000000000000000000";
        fx.write(
            &format!("[agent_env]\n{pasted_key} = {{ env = \"X\" }}\n"),
            0o600,
        );
        let sentence = fx.svc.agent_env().await.unwrap_err();
        assert!(sentence.contains(pasted_key), "{sentence}");
        let class = "the agent's environment could not be put together: secrets.toml cannot be \
                     used: an agent variable's name is not valid";
        assert_eq!(mine("WARN", class), 1);
    }
    .instrument(tracing::info_span!(SPAN))
    .await;

    let text = logs.text();
    for held in ["5ecret", "ghp", "A_ONE", "A1_AGENT_LOG_V4"] {
        assert!(!text.contains(held), "{held:?} is in the log: {text}");
    }
}

// A variable removed forgets what was found for it: added back by hand with
// the same pointer, it is unchecked, and its next failure is a warning
// again, not a repeat. Counted as `a_repeated_failure_is_logged_at_warn_once`
// counts, in a span of its own on a current-thread runtime.
#[tokio::test(flavor = "current_thread")]
async fn a_removed_variable_forgets_what_was_found_for_it() {
    let logs = logs();
    let fx = Fixture::new(&[]);
    let _unset = Unset("A1_AGENT_FORGET_V5");
    const SPAN: &str = "a1_agent_env_forget";
    let failed = "a variable of the agent's environment did not resolve: \
                  its entry's variable is not set state=empty";
    let mine = |level: &str| {
        logs.text()
            .lines()
            .filter(|line| {
                line.contains(SPAN) && line.contains(&format!("{level} ")) && line.contains(failed)
            })
            .count()
    };
    async {
        let v = fx
            .svc
            .set_variable("GH_TOKEN", &env_in("A1_AGENT_FORGET_V5"))
            .await
            .unwrap();
        assert_eq!(
            (v.state, v.checked_at.is_some()),
            (SecretState::Empty, true)
        );
        fx.svc.agent_env().await.unwrap_err();
        assert_eq!((mine("WARN"), mine("DEBUG")), (1, 1));
        let entry = fx.read();
        fx.svc.remove_variable("GH_TOKEN").await.unwrap();

        fx.write(&entry, 0o600);
        assert_eq!(
            fx.svc.overview().await.agent_env,
            [unchecked("GH_TOKEN", env_origin("A1_AGENT_FORGET_V5"))]
        );
        fx.svc.agent_env().await.unwrap_err();
        assert_eq!((mine("WARN"), mine("DEBUG")), (2, 1), "a warning again");
        let o = fx.svc.overview().await;
        assert_eq!(o.agent_env[0].state, SecretState::Empty);
    }
    .instrument(tracing::info_span!(SPAN))
    .await;
}

// A file of the owner's whose `[agent_env]` breaks a rule of its own (a
// 65th variable; a reserved name): the service neither sets nor removes a
// variable in it, and each answers the file's sentence.
#[tokio::test]
async fn a_hand_made_agent_env_that_breaks_a_rule_is_never_written() {
    let fx = Fixture::new(&[]);
    let full: String = (0..65)
        .map(|n| format!("V{n:02} = {{ env = \"X\" }}\n"))
        .collect();
    for (text, reason) in [
        (
            format!("[agent_env]\n{full}"),
            "agent_env has more than 64 variables",
        ),
        (
            "[agent_env]\nV00 = { env = \"X\" }\nLD_PRELOAD = { env = \"X\" }\n".to_owned(),
            "agent_env.LD_PRELOAD: the name is reserved (SMITHAGENTS_*, LD_*, DYLD_*, PATH \
             and HOME)",
        ),
    ] {
        fx.write(&text, 0o600);
        let sentence = format!("secrets.toml cannot be used: {reason}");
        // A name the file holds and a new one alike.
        for name in ["V00", "NEW_ONE"] {
            match fx.svc.set_variable(name, &env_in("Y")).await {
                Err(SecretsError::FileUnusable(s)) => assert_eq!(s, sentence, "{name}"),
                other => panic!("{name}: {other:?}"),
            }
        }
        match fx.svc.remove_variable("V00").await {
            Err(SecretsError::FileUnusable(s)) => assert_eq!(s, sentence),
            other => panic!("{other:?}"),
        }
        assert_eq!(fx.read(), text, "nothing written");
    }
}

// Its last variable removed, `[agent_env]` goes; the rest of the file stays
// as the owner wrote it.
#[tokio::test]
async fn removing_the_last_variable_removes_the_table() {
    let fx = Fixture::new(&[]);
    let plugin = "# The owner's note.\n[plain-plug]\ntoken = { env = \"X\" }\n";
    fx.write(
        &format!(
            "{plugin}\n[agent_env]\nGH_TOKEN = {{ env = \"X\" }}\nNPM_TOKEN = {{ env = \"Y\" }}\n"
        ),
        0o600,
    );
    fx.svc.remove_variable("NPM_TOKEN").await.unwrap();
    assert_eq!(
        fx.read(),
        format!("{plugin}\n[agent_env]\nGH_TOKEN = {{ env = \"X\" }}\n"),
        "a variable is left: the table stays"
    );
    fx.svc.remove_variable("GH_TOKEN").await.unwrap();
    // The blank line the owner left before the table stays.
    assert_eq!(fx.read(), format!("{plugin}\n"));
    assert!(fx.svc.overview().await.agent_env.is_empty());
}

// The wire spellings of the overview: one plugin, one secret in each state
// the service reaches in this plan, and the file's three states.
#[tokio::test]
async fn the_overview_s_json_is_pinned_for_each_state() {
    let fx = Fixture::with(vec![loaded(
        manifest(
            "states-plug",
            "States",
            &format!(
                "{GH_COMMAND}\
                 [[secrets]]\nkey = \"a-unchecked\"\nlabel = \"Never asked for\"\n\
                 [[secrets]]\nkey = \"b-ok\"\nlabel = \"Ok\"\nhelp = \"A variable of the daemon\"\n\
                 [[secrets]]\nkey = \"c-not-set\"\nlabel = \"Not set\"\n\
                 [[secrets]]\nkey = \"d-empty\"\nlabel = \"Empty\"\n\
                 [[secrets]]\nkey = \"e-signed-out\"\nlabel = \"Signed out\"\nhelp = \"Run: gh auth login\"\n\
                 from_command = {{ command = \"gh\", args = [\"auth\", \"token\"] }}\n\
                 [[secrets]]\nkey = \"f-unavailable\"\nlabel = \"Unavailable\"\n\
                 [[secrets]]\nkey = \"g-failed\"\nlabel = \"Failed\"\n\
                 [[secrets]]\nkey = \"h-daemon\"\nlabel = \"Daemon\"\n"
            ),
        ),
        Origin::Builtin,
    )]);
    let _unset = (
        set_var("A1_SVC_STATES_OK_V9", "states-5ecret"),
        set_var(
            "SMITHAGENTS_SECRET_STATES_PLUG__H_DAEMON",
            "daemon-states-5ecret",
        ),
    );
    assert_eq!(
        serde_json::to_string(&fx.svc.overview().await).unwrap(),
        concat!(
            r#"{"file":{"state":"missing","message":null},"providers":[],"plugins":[{"plugin_id":"states-plug","name":"States","secrets":["#,
            r#"{"key":"a-unchecked","label":"Never asked for","help":null,"origin":{"kind":"none"},"state":"unchecked","message":null,"checked_at":null,"git_hosts":[]},"#,
            r#"{"key":"b-ok","label":"Ok","help":"A variable of the daemon","origin":{"kind":"none"},"state":"unchecked","message":null,"checked_at":null,"git_hosts":[]},"#,
            r#"{"key":"c-not-set","label":"Not set","help":null,"origin":{"kind":"none"},"state":"unchecked","message":null,"checked_at":null,"git_hosts":[]},"#,
            r#"{"key":"d-empty","label":"Empty","help":null,"origin":{"kind":"none"},"state":"unchecked","message":null,"checked_at":null,"git_hosts":[]},"#,
            r#"{"key":"e-signed-out","label":"Signed out","help":"Run: gh auth login","origin":{"kind":"plugin_command","command":"gh","label":"GitHub CLI"},"state":"unchecked","message":null,"checked_at":null,"git_hosts":[]},"#,
            r#"{"key":"f-unavailable","label":"Unavailable","help":null,"origin":{"kind":"none"},"state":"unchecked","message":null,"checked_at":null,"git_hosts":[]},"#,
            r#"{"key":"g-failed","label":"Failed","help":null,"origin":{"kind":"none"},"state":"unchecked","message":null,"checked_at":null,"git_hosts":[]},"#,
            r#"{"key":"h-daemon","label":"Daemon","help":null,"origin":{"kind":"daemon_variable","name":"SMITHAGENTS_SECRET_STATES_PLUG__H_DAEMON"},"state":"unchecked","message":null,"checked_at":null,"git_hosts":[]}"#,
            r#"]}],"agent_env":[],"unused":[]}"#
        )
    );

    fx.gh("exit 1");
    fx.write(
        "[states-plug]\n\
         b-ok = { env = \"A1_SVC_STATES_OK_V9\" }\n\
         d-empty = { env = \"A1_SVC_STATES_UNSET_V9\" }\n\
         f-unavailable = { provider = \"fake-vault\", reference = \"team/x\" }\n\
         g-failed = { command = [\"sh\", \"-c\", \"exit 3\"] }\n\
         [gihub]\ntoken = { env = \"X\" }\n",
        0o600,
    );
    let before = Utc::now();
    for key in [
        "b-ok",
        "c-not-set",
        "d-empty",
        "e-signed-out",
        "f-unavailable",
        "g-failed",
        "h-daemon",
    ] {
        let _ = fx.svc.resolve(&id("states-plug"), key).await;
    }
    let after = Utc::now();
    let mut o = fx.svc.overview().await;
    let pinned: DateTime<Utc> = "2026-11-28T10:15:00Z".parse().unwrap();
    for status in &mut o.plugins[0].secrets {
        if let Some(at) = status.checked_at {
            assert!(before <= at && at <= after, "{}: {at}", status.key);
            status.checked_at = Some(pinned);
        }
    }
    assert_eq!(
        serde_json::to_string(&o).unwrap(),
        concat!(
            r#"{"file":{"state":"ok","message":null},"providers":[],"plugins":[{"plugin_id":"states-plug","name":"States","secrets":["#,
            r#"{"key":"a-unchecked","label":"Never asked for","help":null,"origin":{"kind":"none"},"state":"unchecked","message":null,"checked_at":null,"git_hosts":[]},"#,
            r#"{"key":"b-ok","label":"Ok","help":"A variable of the daemon","origin":{"kind":"env","name":"A1_SVC_STATES_OK_V9"},"state":"ok","message":null,"checked_at":"2026-11-28T10:15:00Z","git_hosts":[]},"#,
            r#"{"key":"c-not-set","label":"Not set","help":null,"origin":{"kind":"none"},"state":"not_set","message":"nothing is configured for it","checked_at":"2026-11-28T10:15:00Z","git_hosts":[]},"#,
            r#"{"key":"d-empty","label":"Empty","help":null,"origin":{"kind":"env","name":"A1_SVC_STATES_UNSET_V9"},"state":"empty","message":"the variable A1_SVC_STATES_UNSET_V9 is not set","checked_at":"2026-11-28T10:15:00Z","git_hosts":[]},"#,
            r#"{"key":"e-signed-out","label":"Signed out","help":"Run: gh auth login","origin":{"kind":"plugin_command","command":"gh","label":"GitHub CLI"},"state":"signed_out","message":"GitHub CLI is not signed in. Run: gh auth login","checked_at":"2026-11-28T10:15:00Z","git_hosts":[]},"#,
            r#"{"key":"f-unavailable","label":"Unavailable","help":null,"origin":{"kind":"provider","provider":"fake-vault","reference":"team/x"},"state":"unavailable","message":"no plugin named fake-vault provides secrets","checked_at":"2026-11-28T10:15:00Z","git_hosts":[]},"#,
            r#"{"key":"g-failed","label":"Failed","help":null,"origin":{"kind":"command","program":"sh","args":2},"state":"failed","message":"its command failed (exit status 3)","checked_at":"2026-11-28T10:15:00Z","git_hosts":[]},"#,
            r#"{"key":"h-daemon","label":"Daemon","help":null,"origin":{"kind":"daemon_variable","name":"SMITHAGENTS_SECRET_STATES_PLUG__H_DAEMON"},"state":"ok","message":null,"checked_at":"2026-11-28T10:15:00Z","git_hosts":[]}"#,
            r#"]}],"agent_env":[],"unused":[{"table":"gihub","key":"token"}]}"#
        )
    );

    fx.chmod_file(0o620);
    let o = fx.svc.overview().await;
    assert_eq!(
        serde_json::to_string(&o.file).unwrap(),
        r#"{"state":"unusable","message":"secrets.toml cannot be used: it is writable by group or others"}"#
    );
    assert!(o.unused.is_empty());
}

// Review Focus 5.
#[tokio::test]
async fn a_check_runs_a_remembered_command_again_and_a_scope_runs_only_its_own() {
    let fx = Fixture::new(&[]);
    fx.gh("exit 1"); // signed out: remembered 30 s
    fx.svc
        .resolve(&id("fixture-gh"), "token")
        .await
        .unwrap_err();
    fx.svc
        .resolve(&id("fixture-gh"), "token")
        .await
        .unwrap_err();
    assert_eq!(fx.gh_runs().len(), 1);
    let o = fx
        .svc
        .check(CheckScope::Plugin("fixture-gh".into()))
        .await
        .unwrap();
    assert_eq!(fx.gh_runs().len(), 2);
    let gh = secret(&o, "fixture-gh", "token");
    assert_eq!(
        (gh.state, gh.message.as_deref()),
        (
            SecretState::SignedOut,
            Some("GitHub CLI is not signed in. Run: gh auth login")
        )
    );
    let o = fx
        .svc
        .check(CheckScope::Plugin("plain-plug".into()))
        .await
        .unwrap();
    assert_eq!(fx.gh_runs().len(), 2);
    let plain = secret(&o, "plain-plug", "token");
    assert_eq!(
        (plain.state, plain.message.as_deref()),
        (SecretState::NotSet, Some("nothing is configured for it"))
    );
    fx.svc.check(CheckScope::All).await.unwrap();
    assert_eq!(fx.gh_runs().len(), 3);
    assert!(matches!(
        fx.svc.check(CheckScope::Plugin("no-such".into())).await,
        Err(SecretsError::UnknownPlugin)
    ));
}

// One check at a time: a second waits for the first, so a check never runs
// a command another check is running. Each step waits on a file the test
// writes, never on time passing.
#[tokio::test]
async fn a_second_check_waits_for_the_first() {
    let fx = Fixture::new(&[]);
    let (runs, go) = (fx.scratch.join("runs.log"), fx.scratch.join("go"));
    fx.write(
        &format!(
            "[fixture-gh]\ntoken = {{ command = [\"sh\", \"-c\", \
             \"echo start >> '{runs}'; until [ -e '{go}' ]; do sleep 0.02; done; \
             echo end >> '{runs}'; echo held-5ecret\"] }}\n\
             [plain-plug]\ntoken = {{ env = \"A1_SVC_CHECK_UNSET_V10\" }}\n",
            runs = runs.display(),
            go = go.display()
        ),
        0o600,
    );
    let svc = fx.svc.clone();
    let first =
        tokio::spawn(async move { svc.check(CheckScope::Plugin("fixture-gh".into())).await });
    while lines(&runs).is_empty() {
        assert!(
            !first.is_finished(),
            "the first check ended before its command started"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    // Its only secret is a variable: alone, this check ends at its first
    // turn.
    let svc = fx.svc.clone();
    let second =
        tokio::spawn(async move { svc.check(CheckScope::Plugin("plain-plug".into())).await });
    for _ in 0..100 {
        tokio::task::yield_now().await;
    }
    assert!(
        !second.is_finished(),
        "the second check waits for the first"
    );
    // The overview runs nothing and waits for no check.
    let o = fx.svc.overview().await;
    assert_eq!(
        secret(&o, "fixture-gh", "token").state,
        SecretState::Unchecked
    );

    fs::write(&go, "").unwrap();
    let o = first.await.unwrap().unwrap();
    assert_eq!(secret(&o, "fixture-gh", "token").state, SecretState::Ok);
    let o = second.await.unwrap().unwrap();
    assert_eq!(secret(&o, "plain-plug", "token").state, SecretState::Empty);
    assert_eq!(lines(&runs), ["start", "end"]);
}

// Checks of everything asked while one runs are merged: a request that
// waited for a check that began after it asked answers that check's overview,
// so three asked together run two. Each step waits on a file the test writes,
// never on time passing.
#[tokio::test]
async fn checks_of_everything_asked_together_run_at_most_two() {
    let fx = Fixture::new(&[]);
    let (runs, go) = (fx.scratch.join("runs.log"), fx.scratch.join("go"));
    fx.write(
        &format!(
            "[fixture-gh]\ntoken = {{ command = [\"sh\", \"-c\", \
             \"echo run >> '{runs}'; until [ -e '{go}' ]; do sleep 0.02; done; \
             echo held-5ecret\"] }}\n\
             [plain-plug]\ntoken = {{ env = \"A1_SVC_MERGED_UNSET_W1\" }}\n",
            runs = runs.display(),
            go = go.display()
        ),
        0o600,
    );
    let svc = fx.svc.clone();
    let first = tokio::spawn(async move { svc.check(CheckScope::All).await });
    while lines(&runs).is_empty() {
        assert!(
            !first.is_finished(),
            "the first check ended before its command started"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    // Asked while the first runs: each has looked before it waits.
    let mut second = Box::pin(fx.svc.check(CheckScope::All));
    let mut third = Box::pin(fx.svc.check(CheckScope::All));
    assert!(futures::poll!(&mut second).is_pending());
    assert!(futures::poll!(&mut third).is_pending());

    fs::write(&go, "").unwrap();
    let (first, second, third) = tokio::join!(first, second, third);
    for o in [first.unwrap().unwrap(), second.unwrap(), third.unwrap()] {
        assert_eq!(secret(&o, "fixture-gh", "token").state, SecretState::Ok);
        assert_eq!(secret(&o, "plain-plug", "token").state, SecretState::Empty);
    }
    assert_eq!(lines(&runs), ["run", "run"]);

    // A check of one plugin is merged with nothing.
    fx.svc
        .check(CheckScope::Plugin("fixture-gh".into()))
        .await
        .unwrap();
    assert_eq!(lines(&runs).len(), 3);
}

// The overview shows what was found under the pointer as it is now, not
// under its shape on the wire: an argument edited by hand, the count
// unchanged, shows `unchecked` until it is found again.
#[tokio::test]
async fn an_argument_edited_by_hand_shows_unchecked_until_it_is_found_again() {
    let fx = Fixture::new(&[]);
    let entry = |word: &str| {
        format!(
            "[plain-plug]\ntoken = {{ command = [\"/bin/sh\", \"-c\", \"echo {word}-5ecret\"] }}\n"
        )
    };
    fx.write(&entry("old"), 0o600);
    assert_eq!(
        value(&fx, "plain-plug", "token").await.as_deref(),
        Some("old-5ecret")
    );
    let o = fx.svc.overview().await;
    assert_eq!(secret(&o, "plain-plug", "token").state, SecretState::Ok);

    fx.write(&entry("new"), 0o600);
    let o = fx.svc.overview().await;
    let token = secret(&o, "plain-plug", "token");
    assert_eq!(
        token.origin,
        SecretOrigin::Command {
            program: "/bin/sh".into(),
            args: 2
        }
    );
    assert_eq!(
        (token.state, token.message.as_deref(), token.checked_at),
        (SecretState::Unchecked, None, None)
    );
    assert_eq!(
        value(&fx, "plain-plug", "token").await.as_deref(),
        Some("new-5ecret")
    );
    let o = fx.svc.overview().await;
    assert_eq!(secret(&o, "plain-plug", "token").state, SecretState::Ok);
}

// Review Focus 5.
#[tokio::test]
async fn two_plugins_with_one_pointer_asked_at_once_run_it_once() {
    let fx = Fixture::new(&[]);
    let runs = fx.scratch.join("runs.log");
    let pointer = format!(
        "{{ command = [\"sh\", \"-c\", \"echo run >> '{}'; echo shared-5ecret\"] }}",
        runs.display()
    );
    fx.write(
        &format!("[fixture-gh]\ntoken = {pointer}\n[plain-plug]\ntoken = {pointer}\n"),
        0o600,
    );
    let (a, b) = tokio::join!(
        value(&fx, "fixture-gh", "token"),
        value(&fx, "plain-plug", "token")
    );
    assert_eq!(a.as_deref(), Some("shared-5ecret"));
    assert_eq!(b.as_deref(), Some("shared-5ecret"));
    assert_eq!(lines(&runs).len(), 1);
}

#[tokio::test]
async fn setting_a_pointer_writes_the_file_and_answers_its_state() {
    let fx = Fixture::new(&[]);
    let _unset = set_var("A1_SVC_SET_V7", "set-5ecret");
    let status = fx
        .svc
        .set_pointer("plain-plug", "token", &env_in("A1_SVC_SET_V7"))
        .await
        .unwrap();
    assert_eq!(
        status.origin,
        SecretOrigin::Env {
            name: "A1_SVC_SET_V7".into()
        }
    );
    assert_eq!(
        (status.state, status.message.as_deref()),
        (SecretState::Ok, None)
    );
    assert_eq!(
        (status.key.as_str(), status.label.as_str()),
        ("token", "Token token")
    );
    assert!(status.checked_at.is_some());
    let text = fx.read();
    assert!(text.starts_with(&format!("{HEADER}\n\n")), "{text}");
    assert!(
        text.contains("token = { env = \"A1_SVC_SET_V7\" }"),
        "{text}"
    );
    assert!(!text.contains("set-5ecret"));
    assert_eq!(
        fs::metadata(fx.file()).unwrap().permissions().mode() & 0o777,
        0o600
    );
    assert!(fx.events().contains(&EventKind::SecretsUpdated {}));
    // The overview shows what the write resolved.
    let o = fx.svc.overview().await;
    assert_eq!(secret(&o, "plain-plug", "token"), &status);

    let before = fx.read();
    for (plugin, key, input, want, message) in [
        (
            "no-such",
            "nope",
            env_in("1X"),
            "UnknownPlugin",
            "no such plugin",
        ),
        (
            "plain-plug",
            "nope",
            env_in("1X"),
            "NotDeclared",
            "the plugin declares no secret with that key",
        ),
        (
            "plain-plug",
            "token",
            env_in("1X"),
            "InvalidPointer",
            "A variable's name is a letter or _, then up to 127 letters, digits or _.",
        ),
        (
            "plain-plug",
            "token",
            provider_in("fake-vault", "-x"),
            "InvalidPointer",
            "A reference is 1 to 1024 characters, holds no control character and does not begin with -.",
        ),
        (
            "plain-plug",
            "token",
            provider_in("Fake_Vault", "team/x"),
            "InvalidPointer",
            "A provider is named by its plugin id.",
        ),
        (
            "plain-plug",
            "token",
            provider_in("fake-vault", "team/x"),
            "UnknownProvider",
            // Fixed: the id is the app's own text. A provider pointer in
            // the file is `unavailable` with a sentence naming it.
            "no plugin by that name provides secrets",
        ),
    ] {
        let err = fx
            .svc
            .set_pointer(plugin, key, &input)
            .await
            .expect_err(want);
        assert_eq!((variant(&err), err.to_string().as_str()), (want, message));
        assert_eq!(fx.read(), before, "{want}: the file is unchanged");
    }

    fx.chmod_file(0o666);
    let before = fx.read();
    let unusable = "secrets.toml cannot be used: it is writable by group or others";
    assert!(matches!(
        fx.svc.set_pointer("plain-plug", "token", &env_in("Y")).await,
        Err(SecretsError::FileUnusable(s)) if s == unusable
    ));
    assert!(matches!(
        fx.svc.remove_pointer("plain-plug", "token").await,
        Err(SecretsError::FileUnusable(s)) if s == unusable
    ));
    assert_eq!(fx.read(), before);
    assert_eq!(
        fs::metadata(fx.file()).unwrap().permissions().mode() & 0o777,
        0o666
    );
}

// A write drops everything remembered, a command of another plugin too, and
// is published on its own, also when it is the service's first sight of the
// file.
#[tokio::test]
async fn a_write_drops_every_memory_and_is_published() {
    let fx = Fixture::new(&[]);
    let unset = env_in("A1_SVC_WRITE_V13");
    fx.svc
        .set_pointer("plain-plug", "token", &unset)
        .await
        .unwrap();
    assert_eq!(fx.updates(), 2, "the write, then unchecked -> empty");

    let value_file = fx.scratch.join("value");
    fx.gh(&format!("cat '{}'", value_file.display()));
    fs::write(&value_file, "old-5ecret\n").unwrap();
    assert_eq!(
        value(&fx, "fixture-gh", "token").await.as_deref(),
        Some("old-5ecret")
    );
    fs::write(&value_file, "new-5ecret\n").unwrap();
    assert_eq!(
        value(&fx, "fixture-gh", "token").await.as_deref(),
        Some("old-5ecret"),
        "remembered"
    );
    let updates = fx.updates();
    fx.svc
        .set_pointer("plain-plug", "token", &unset)
        .await
        .unwrap();
    assert_eq!(
        fx.updates(),
        updates + 1,
        "the write; the state is the same"
    );
    assert_eq!(
        value(&fx, "fixture-gh", "token").await.as_deref(),
        Some("new-5ecret")
    );
    assert_eq!(fx.gh_runs().len(), 2);
}

// The temporary file beside `secrets.toml` has one name: two writes at once
// would lose one of the edits without the service's one write lock.
#[tokio::test]
async fn two_edits_at_once_both_reach_the_file() {
    let fx = Fixture::with(vec![plain_plugin("two-keys", &["first", "second"])]);
    let (first, second) = (env_in("A1_SVC_FIRST_V11"), env_in("A1_SVC_SECOND_V11"));
    let (first, second) = tokio::join!(
        fx.svc.set_pointer("two-keys", "first", &first),
        fx.svc.set_pointer("two-keys", "second", &second)
    );
    assert_eq!(first.unwrap().state, SecretState::Empty);
    assert_eq!(second.unwrap().state, SecretState::Empty);
    let text = fx.read();
    assert!(
        text.contains("first = { env = \"A1_SVC_FIRST_V11\" }"),
        "{text}"
    );
    assert!(
        text.contains("second = { env = \"A1_SVC_SECOND_V11\" }"),
        "{text}"
    );
}

#[tokio::test]
async fn removing_a_pointer_lets_the_variable_or_the_command_apply() {
    let fx = Fixture::new(&["remove-plug"]);
    fx.gh("echo gh-5ecret");
    let set = fx
        .svc
        .set_pointer("fixture-gh", "token", &env_in("A1_SVC_NEVER_SET_V8"))
        .await
        .unwrap();
    assert_eq!(
        (set.state, set.message.as_deref()),
        (
            SecretState::Empty,
            Some("the variable A1_SVC_NEVER_SET_V8 is not set")
        )
    );
    let status = fx.svc.remove_pointer("fixture-gh", "token").await.unwrap();
    assert_eq!(status.origin, plugin_command());
    assert_eq!(
        (status.state, status.message.as_deref()),
        (SecretState::Ok, None)
    );
    assert!(!fx.read().contains("fixture-gh"));

    // Removing again writes nothing and answers the same status.
    let (bytes, modified) = (
        fx.read(),
        fs::metadata(fx.file()).unwrap().modified().unwrap(),
    );
    let updates = fx.updates();
    let again = fx.svc.remove_pointer("fixture-gh", "token").await.unwrap();
    assert_eq!(
        (&again.origin, again.state, &again.message),
        (&status.origin, status.state, &status.message)
    );
    assert_eq!(fx.read(), bytes);
    assert_eq!(
        fs::metadata(fx.file()).unwrap().modified().unwrap(),
        modified
    );
    assert_eq!(fx.updates(), updates, "nothing written, nothing changed");

    // The daemon variable applies when it is set.
    let _unset = set_var("SMITHAGENTS_SECRET_REMOVE_PLUG__TOKEN", "daemon-5ecret");
    fx.svc
        .set_pointer("remove-plug", "token", &env_in("A1_SVC_NEVER_SET_V8"))
        .await
        .unwrap();
    let status = fx.svc.remove_pointer("remove-plug", "token").await.unwrap();
    assert_eq!(
        (status.origin, status.state),
        (
            SecretOrigin::DaemonVariable {
                name: "SMITHAGENTS_SECRET_REMOVE_PLUG__TOKEN".into()
            },
            SecretState::Ok
        )
    );
    // And with neither, nothing is configured.
    let status = fx.svc.remove_pointer("plain-plug", "token").await.unwrap();
    assert_eq!(
        (status.origin, status.state, status.message.as_deref()),
        (
            SecretOrigin::None,
            SecretState::NotSet,
            Some("nothing is configured for it")
        )
    );
    assert!(matches!(
        fx.svc.remove_pointer("plain-plug", "nope").await,
        Err(SecretsError::NotDeclared)
    ));
    assert!(matches!(
        fx.svc.remove_pointer("no-such", "token").await,
        Err(SecretsError::UnknownPlugin)
    ));
}

// Review Focus 5: a forget runs the plugin's commands again at once, and no
// other plugin's.
#[tokio::test]
async fn forgetting_a_plugin_drops_only_its_values() {
    let fx = Fixture::new(&[]);
    let value_file = fx.scratch.join("value");
    let cat = format!("cat '{}'", value_file.display());
    let plain =
        format!("[plain-plug]\ntoken = {{ command = [\"sh\", \"-c\", \"{cat} # plain\"] }}\n");
    fs::write(&value_file, "old-5ecret\n").unwrap();
    fx.write(
        &format!("[fixture-gh]\ntoken = {{ command = [\"sh\", \"-c\", \"{cat}\"] }}\n{plain}"),
        0o600,
    );
    assert_eq!(
        value(&fx, "fixture-gh", "token").await.as_deref(),
        Some("old-5ecret")
    );
    assert_eq!(
        value(&fx, "plain-plug", "token").await.as_deref(),
        Some("old-5ecret")
    );
    fs::write(&value_file, "new-5ecret\n").unwrap();
    fx.svc.forget(&id("fixture-gh"));
    assert_eq!(
        value(&fx, "fixture-gh", "token").await.as_deref(),
        Some("new-5ecret")
    );
    assert_eq!(
        value(&fx, "plain-plug", "token").await.as_deref(),
        Some("old-5ecret")
    );

    // The plugin's own command is forgotten too.
    fx.gh(&cat);
    fx.write(&plain, 0o600);
    assert_eq!(
        value(&fx, "fixture-gh", "token").await.as_deref(),
        Some("new-5ecret")
    );
    assert_eq!(
        value(&fx, "plain-plug", "token").await.as_deref(),
        Some("new-5ecret")
    );
    fs::write(&value_file, "newer-5ecret\n").unwrap();
    assert_eq!(
        value(&fx, "fixture-gh", "token").await.as_deref(),
        Some("new-5ecret"),
        "remembered"
    );
    fx.svc.forget(&id("fixture-gh"));
    assert_eq!(
        value(&fx, "fixture-gh", "token").await.as_deref(),
        Some("newer-5ecret")
    );
    assert_eq!(
        value(&fx, "plain-plug", "token").await.as_deref(),
        Some("new-5ecret")
    );
    assert_eq!(fx.gh_runs().len(), 2);
}

// Decision 15: a plugin's own command that is not installed is looked for
// again at the next use, so an install shows without a forget.
#[tokio::test]
async fn a_plugin_s_command_that_is_not_installed_is_looked_for_at_each_use() {
    let fx = Fixture::new(&[]);
    assert_eq!(
        fx.svc
            .resolve(&id("fixture-gh"), "token")
            .await
            .unwrap_err(),
        Unresolved("needs GitHub CLI (gh): not installed".into())
    );
    let o = fx.svc.overview().await;
    assert_eq!(
        secret(&o, "fixture-gh", "token").state,
        SecretState::Unavailable
    );
    fx.gh("echo gh-5ecret");
    assert_eq!(
        value(&fx, "fixture-gh", "token").await.as_deref(),
        Some("gh-5ecret")
    );
}

#[tokio::test]
async fn a_state_change_publishes_once() {
    let fx = Fixture::new(&["publish-plug"]);
    for _ in 0..3 {
        fx.svc
            .resolve(&id("plain-plug"), "token")
            .await
            .unwrap_err();
    }
    // unchecked -> not_set; the first read of the file is no change.
    assert_eq!(fx.events(), [EventKind::SecretsUpdated {}]);

    let code = fx.scratch.join("code");
    fs::write(&code, "3").unwrap();
    fx.write(
        &format!(
            "[fixture-gh]\ntoken = {{ command = [\"sh\", \"-c\", \"exit $(cat '{}')\"] }}\n",
            code.display()
        ),
        0o600,
    );
    let failed = |status: u8| Unresolved(format!("its command failed (exit status {status})"));
    let gh = id("fixture-gh");
    let resolve = || fx.svc.resolve(&gh, "token");
    assert_eq!(resolve().await.unwrap_err(), failed(3));
    assert_eq!(
        fx.updates(),
        3,
        "the changed file, then unchecked -> failed"
    );
    fx.svc.forget(&id("fixture-gh"));
    assert_eq!(resolve().await.unwrap_err(), failed(3));
    assert_eq!(fx.updates(), 3, "the same state and sentence");
    // A new sentence in the same state is a change.
    fs::write(&code, "4").unwrap();
    fx.svc.forget(&id("fixture-gh"));
    assert_eq!(resolve().await.unwrap_err(), failed(4));
    assert_eq!(fx.updates(), 4);

    // The same state under a new origin, with no file read between: the
    // overview showed it unchecked.
    let _unset = Unset("SMITHAGENTS_SECRET_PUBLISH_PLUG__TOKEN");
    fx.gh("echo gh-5ecret");
    fx.svc.resolve(&id("publish-plug"), "token").await.unwrap();
    assert_eq!(fx.updates(), 5);
    std::env::set_var("SMITHAGENTS_SECRET_PUBLISH_PLUG__TOKEN", "daemon-5ecret");
    fx.svc.resolve(&id("publish-plug"), "token").await.unwrap();
    assert_eq!(
        fx.updates(),
        6,
        "plugin_command -> daemon_variable, both ok"
    );
    fx.svc.resolve(&id("publish-plug"), "token").await.unwrap();
    assert_eq!(fx.updates(), 6);
}

// Review Focus 2: a command pointer whose program's path and arguments hold
// a pasted token, and which prints on both streams before it fails. The
// design shows a command's program on the wire, in its origin, and nowhere
// else; its arguments are counted.
#[tokio::test]
async fn a_failing_command_s_program_and_output_reach_no_sentence_event_or_log() {
    let logs = logs();
    let fx = Fixture::new(&[]);
    let dir = fx.scratch.join("path/with");
    fs::create_dir_all(&dir).unwrap();
    let program = dir.join("a-5ecret-in-it");
    script(&program, "echo out-5ecret; echo err-5ecret >&2; exit 7");
    let gone = "/nonexistent/a-5ecret-in-it";
    fx.write(
        &format!(
            "[fixture-gh]\ntoken = {{ command = [\"{}\", \"--token\", \"arg-5ecret\"] }}\n\
             [plain-plug]\ntoken = {{ command = [\"{gone}\", \"--token\", \"arg-5ecret\"] }}\n",
            program.display()
        ),
        0o600,
    );
    assert_eq!(
        fx.svc
            .resolve(&id("fixture-gh"), "token")
            .await
            .unwrap_err(),
        Unresolved("its command failed (exit status 7)".into())
    );
    assert_eq!(
        fx.svc
            .resolve(&id("plain-plug"), "token")
            .await
            .unwrap_err(),
        Unresolved("its command could not be started".into())
    );
    let mut o = fx.svc.check(CheckScope::All).await.unwrap();
    for (plugin, program) in [
        ("fixture-gh", program.display().to_string()),
        ("plain-plug", gone.to_string()),
    ] {
        let status = secret_mut(&mut o, plugin, "token");
        assert_eq!(status.origin, SecretOrigin::Command { program, args: 2 });
        status.origin = SecretOrigin::None;
    }
    let shown = serde_json::to_string(&o).unwrap();
    assert!(!shown.contains("5ecret"), "{shown}");
    assert!(!format!("{o:?}").contains("5ecret"));
    let events = serde_json::to_string(&fx.events()).unwrap();
    assert!(!events.contains("5ecret"), "{events}");

    let text = logs.text();
    let failed = text.lines().filter(|line| {
        line.contains("a secret did not resolve: its command failed (exit status 7)")
            && line.contains("plugin=fixture-gh key=token state=failed")
    });
    assert_eq!(failed.count(), 2, "the use and the check: {text}");
    assert!(!text.contains("5ecret"), "{text}");
}

// A write the file module refuses, for its size or for the file system, is
// `Io`; the log names the error's kind only.
#[tokio::test]
async fn a_write_that_fails_is_io_and_logs_its_kind() {
    let logs = logs();
    let fx = Fixture::new(&[]);
    // One byte short of the most the daemon reads: any entry makes it too
    // large.
    let comment = format!("# {}\n", "x".repeat(1024 * 1024 - 3));
    assert_eq!(comment.len(), 1024 * 1024);
    fx.write(&comment, 0o600);
    assert!(matches!(
        fx.svc
            .set_pointer("plain-plug", "token", &env_in("A1_SVC_IO_V12"))
            .await,
        Err(SecretsError::Io)
    ));
    assert_eq!(fx.read(), comment);
    let text = logs.text();
    let lines: Vec<&str> = text
        .lines()
        .filter(|line| {
            line.contains("secrets.toml could not be written") && line.contains("FileTooLarge")
        })
        .collect();
    assert!(!lines.is_empty(), "{text}");

    // A home the daemon cannot write in.
    fs::remove_file(fx.file()).unwrap();
    fs::set_permissions(&fx.home, fs::Permissions::from_mode(0o500)).unwrap();
    struct Restore<'a>(&'a Path);
    impl Drop for Restore<'_> {
        fn drop(&mut self) {
            let _ = fs::set_permissions(self.0, fs::Permissions::from_mode(0o700));
        }
    }
    let _restore = Restore(&fx.home);
    // A user the file system lets write anyway (root) has nothing to test.
    let probe = fx.home.join("probe");
    if fs::write(&probe, "").is_ok() {
        fs::remove_file(&probe).unwrap();
        return;
    }
    assert!(matches!(
        fx.svc
            .set_pointer("plain-plug", "token", &env_in("A1_SVC_IO_V12"))
            .await,
        Err(SecretsError::Io)
    ));
    assert!(!fx.file().exists());
    assert!(logs
        .text()
        .lines()
        .any(|line| line.contains("secrets.toml could not be written")
            && line.contains("PermissionDenied")));
    assert_eq!(
        SecretsError::Io.to_string(),
        "secrets.toml could not be written."
    );
}

// The routes run the service's answers on any worker of the runtime.
#[test]
fn the_service_s_futures_can_be_sent() {
    fn sendable<T: Send>(_: T) {}
    let fx = Fixture::new(&[]);
    let input = env_in("A1_SVC_SEND_V14");
    sendable(fx.svc.overview());
    sendable(fx.svc.check(CheckScope::All));
    sendable(fx.svc.set_pointer("plain-plug", "token", &input));
    sendable(fx.svc.remove_pointer("plain-plug", "token"));
    sendable(fx.svc.check(CheckScope::AgentEnv));
    sendable(fx.svc.agent_env());
    sendable(fx.svc.set_variable("GH_TOKEN", &input));
    sendable(fx.svc.remove_variable("GH_TOKEN"));
    sendable(fx.svc.clone());
}

/// Waits until `log` has `n` lines while `task` runs. No deadline of its
/// own: a command that never starts ends by its own 10 s limit, and then
/// `task` does, which fails the test.
async fn until_lines<T>(log: &Path, n: usize, task: &tokio::task::JoinHandle<T>) {
    while lines(log).len() < n {
        assert!(!task.is_finished(), "it ended before {n} lines were logged");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

// Fix round 1, F1: the resolution that began last sets the state. A run
// waits on a slow, signed-out command; the owner signs in and checks; the
// check answers ok; then the old run ends signed out, and changes nothing.
#[tokio::test]
async fn a_resolution_that_began_before_a_newer_one_does_not_overwrite_its_state() {
    let fx = Fixture::new(&[]);
    let (go, first) = (fx.scratch.join("go"), fx.scratch.join("first"));
    let waiting = fx.scratch.join("waiting.log");
    // Only the first run (the one that makes `first`) waits, and is signed
    // out; every later one is signed in. The run that made `first` says so
    // in `waiting.log`.
    fx.gh(&format!(
        "if mkdir '{first}' 2>/dev/null; then\n\
         echo waiting >> '{waiting}'\n\
         until [ -e '{go}' ]; do sleep 0.02; done\nexit 1\nfi\necho gh-5ecret",
        first = first.display(),
        waiting = waiting.display(),
        go = go.display()
    ));
    let svc = fx.svc.clone();
    let old = tokio::spawn(async move { svc.resolve(&id("fixture-gh"), "token").await });
    // Once the old run is the one that waits: its line in `gh.log` comes
    // before its `mkdir`, and a check started at that line could make
    // `first` itself and wait until its command's limit.
    until_lines(&waiting, 1, &old).await;

    let o = fx
        .svc
        .check(CheckScope::Plugin("fixture-gh".into()))
        .await
        .unwrap();
    assert_eq!(secret(&o, "fixture-gh", "token").state, SecretState::Ok);
    let updates = fx.updates();

    fs::write(&go, "").unwrap();
    // The old run's caller gets its own answer.
    assert_eq!(
        old.await.unwrap().unwrap_err(),
        Unresolved("GitHub CLI is not signed in. Run: gh auth login".into())
    );
    let o = fx.svc.overview().await;
    assert_eq!(secret(&o, "fixture-gh", "token").state, SecretState::Ok);
    assert_eq!(fx.updates(), updates, "nothing follows the old run's end");
    assert_eq!(fx.gh_runs().len(), 2);
}

// Fix round 1, F2 (a ruling): what the file's sentence decided is not shown
// once the file can be used, or cannot for another reason; the next
// resolution replaces it as usual.
#[tokio::test]
async fn a_secret_failed_by_the_file_is_unchecked_once_the_file_is_fixed() {
    let fx = Fixture::new(&[]);
    let others_can_write = "secrets.toml cannot be used: it is writable by group or others";
    fx.write("[other-plug]\nkey = { env = \"X\" }\n", 0o666);
    assert_eq!(
        fx.svc
            .resolve(&id("fixture-gh"), "token")
            .await
            .unwrap_err(),
        Unresolved(others_can_write.into())
    );
    let gh = secret(&fx.svc.overview().await, "fixture-gh", "token").clone();
    assert_eq!(
        (gh.state, gh.message.as_deref()),
        (SecretState::Failed, Some(others_can_write))
    );
    assert!(gh.checked_at.is_some());

    // Unusable for another reason: the old reason is not shown.
    fx.write("[other-plug]\nkey = \"x\n", 0o600);
    let o = fx.svc.overview().await;
    assert_eq!(o.file.state, FileState::Unusable);
    let gh = secret(&o, "fixture-gh", "token");
    assert_eq!(
        (gh.state, gh.message.as_deref(), gh.checked_at),
        (SecretState::Unchecked, None, None)
    );
    fx.svc
        .resolve(&id("fixture-gh"), "token")
        .await
        .unwrap_err();

    // Fixed, and the same origin: unchecked, beside a file that is ok.
    let updates = fx.updates();
    fx.write("[other-plug]\nkey = { env = \"X\" }\n", 0o600);
    let o = fx.svc.overview().await;
    assert_eq!(o.file.state, FileState::Ok);
    let gh = secret(&o, "fixture-gh", "token");
    assert_eq!(gh.origin, plugin_command());
    assert_eq!(
        (gh.state, gh.message.as_deref(), gh.checked_at),
        (SecretState::Unchecked, None, None)
    );
    assert_eq!(fx.updates(), updates + 1, "the change of the file");
    // The next resolution is shown.
    fx.svc
        .resolve(&id("fixture-gh"), "token")
        .await
        .unwrap_err();
    let gh = secret(&fx.svc.overview().await, "fixture-gh", "token").clone();
    assert_eq!(
        (gh.state, gh.message.as_deref()),
        (
            SecretState::Unavailable,
            Some("needs GitHub CLI (gh): not installed")
        )
    );
}

// Fix round 1, F3: a check resolves four secrets at a time. Each command
// logs its start and waits for a file of its own; each step waits on what
// the commands logged, never on time passing.
#[tokio::test]
async fn a_check_resolves_four_secrets_at_a_time() {
    let keys = ["k1", "k2", "k3", "k4", "k5"];
    let fx = Fixture::with(vec![plain_plugin("five-keys", &keys)]);
    let log = fx.scratch.join("starts.log");
    let go = |key: &str| fx.scratch.join(format!("go-{key}"));
    let mut text = String::from("[five-keys]\n");
    for key in keys {
        text.push_str(&format!(
            "{key} = {{ command = [\"sh\", \"-c\", \"echo start-{key} >> '{log}'; \
             until [ -e '{go}' ]; do sleep 0.02; done; echo end-{key} >> '{log}'; echo {key}-5ecret\"] }}\n",
            log = log.display(),
            go = go(key).display()
        ));
    }
    fx.write(&text, 0o600);
    let svc = fx.svc.clone();
    let check =
        tokio::spawn(async move { svc.check(CheckScope::Plugin("five-keys".into())).await });

    until_lines(&log, 4, &check).await;
    let started = lines(&log);
    assert_eq!(started.len(), 4, "{started:?}");
    let released = started[0].trim_start_matches("start-").to_string();
    fs::write(go(&released), "").unwrap();
    until_lines(&log, 6, &check).await;
    let logged = lines(&log);
    assert_eq!(
        logged[4..],
        [format!("end-{released}"), "start-k5".to_string()],
        "the fifth starts when one of the four has ended: {logged:?}"
    );

    for key in keys {
        fs::write(go(key), "").unwrap();
    }
    let o = check.await.unwrap().unwrap();
    for key in keys {
        assert_eq!(secret(&o, "five-keys", key).state, SecretState::Ok, "{key}");
    }
}

// Decision 8: the agent's environment is resolved four at a time, as a check
// resolves, and in the order of its names. Each step waits on what the
// commands logged, never on time passing.
#[tokio::test]
async fn the_agent_environment_is_resolved_four_at_a_time() {
    let names = ["V1", "V2", "V3", "V4", "V5"];
    let fx = Fixture::new(&[]);
    let log = fx.scratch.join("starts.log");
    let go = |name: &str| fx.scratch.join(format!("go-{name}"));
    let mut text = String::from("[agent_env]\n");
    for name in names {
        text.push_str(&format!(
            "{name} = {{ command = [\"sh\", \"-c\", \"echo start-{name} >> '{log}'; \
             until [ -e '{go}' ]; do sleep 0.02; done; echo end-{name} >> '{log}'; echo {name}-5ecret\"] }}\n",
            log = log.display(),
            go = go(name).display()
        ));
    }
    fx.write(&text, 0o600);
    let svc = fx.svc.clone();
    let env = tokio::spawn(async move { svc.agent_env().await });

    until_lines(&log, 4, &env).await;
    let started = lines(&log);
    assert_eq!(started.len(), 4, "{started:?}");
    let released = started[0].trim_start_matches("start-").to_string();
    fs::write(go(&released), "").unwrap();
    until_lines(&log, 6, &env).await;
    let logged = lines(&log);
    assert_eq!(
        logged[4..],
        [format!("end-{released}"), "start-V5".to_string()],
        "the fifth starts when one of the four has ended: {logged:?}"
    );

    for name in names {
        fs::write(go(name), "").unwrap();
    }
    let env = env.await.unwrap().unwrap();
    assert_eq!(env.names().collect::<Vec<_>>(), names);
    assert_eq!(env.get("V5").unwrap().expose(), "V5-5ecret");
}
