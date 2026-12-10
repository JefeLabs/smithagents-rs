//! The `feedback` built-in plugin: a manifest compiled into the daemon with two
//! command-line programs and no resources, whose state is advice from a command
//! check made when its status is read; and the manager's runner for the
//! declared commands of a built-in plugin.
//!
//! Every command is a fake from `tests/bin` on the manager's only search path
//! ([`FakeCommands`]): no real `gh`, `mise` or `agent-browser` is found or run.
#![cfg(unix)]

mod common;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use common::feedback::FakeCommands;
use smithagents_core::plugin::{MissingCommand, PluginState, PluginStatus};
use smithagents_plugin_host::{
    CallError, CallHandle, CommandRun, CommandRunError, CommandState, MissingReason, PluginRuntime,
    SecretSource, StaticSecrets,
};
use smithagents_plugin_protocol::{HostMode, Manifest, SyncPage, SyncRequest};
use smithagents_server::events::EventBus;
use smithagents_server::plugins::{
    embedded_first, embedded_plugins, LoadedPlugin, ManagerConfig, ManagerError, Origin,
    PluginBackend, PluginManager, FEEDBACK_PLUGIN_ID,
};
use smithagents_server::store::Store;
use tempfile::TempDir;

/// The text the daemon embeds.
const MANIFEST: &str = include_str!("../src/plugins/embedded/feedback.toml");
const FAKE_GH: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/bin/fake-gh");
const SECOND: Duration = Duration::from_secs(1);

// ---------------------------------------------------------------------------
// Environment

/// Keeps a paused clock still while held: tokio does not move a paused clock
/// on its own while a blocking task runs (see `plugin_manager.rs`).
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

/// A store opened before the clock is paused (its pool's connect has a
/// timer of its own), then the clock paused and frozen.
async fn paused_store() -> (Store, Frozen) {
    let store = Store::open_in_memory().await.unwrap();
    tokio::time::pause();
    (store, freeze())
}

fn no_secrets() -> Arc<dyn SecretSource> {
    Arc::new(StaticSecrets(Default::default()))
}

async fn start(store: Store, plugins: Vec<LoadedPlugin>, fake: &FakeCommands) -> PluginManager {
    PluginManager::start(
        store,
        EventBus::new(256),
        no_secrets(),
        plugins,
        ManagerConfig {
            commands: fake.finder(),
            ..ManagerConfig::default()
        },
    )
    .await
    .unwrap()
}

/// A manager holding the embedded plugins only.
async fn embedded_only(fake: &FakeCommands) -> PluginManager {
    let store = Store::open_in_memory().await.unwrap();
    start(store, embedded_plugins(), fake).await
}

async fn status(m: &PluginManager, id: &str) -> PluginStatus {
    m.get(id).await.expect("plugin listed")
}

/// The names of the commands a `NeedsSetup` state lists; empty for any other.
fn missing(state: &PluginState) -> Vec<String> {
    match state {
        PluginState::NeedsSetup { commands, .. } => {
            commands.iter().map(|c| c.name.clone()).collect()
        }
        _ => Vec::new(),
    }
}

/// Polls the plugin's status until `pred` holds; a paused clock stays still.
async fn until_status(
    m: &PluginManager,
    id: &str,
    what: &str,
    pred: impl Fn(&PluginStatus) -> bool,
) {
    for _ in 0..100_000 {
        if pred(&status(m, id).await) {
            return;
        }
        tokio::task::yield_now().await;
    }
    panic!("gave up waiting until {what}");
}

fn args(list: &[&str]) -> Vec<String> {
    list.iter().map(|a| a.to_string()).collect()
}

/// `args` in `cwd`, with no extra variables and a 10 s timeout.
fn run<'a>(args: &'a [String], cwd: &'a Path) -> CommandRun<'a> {
    CommandRun {
        args,
        cwd,
        env: &[],
        timeout: Duration::from_secs(10),
    }
}

/// Writes an executable shell script `name` into `dir`.
fn script(dir: &Path, name: &str, body: &str) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let path = dir.join(name);
    std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    path
}

fn hints(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
    pairs
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

fn missing_gh() -> MissingCommand {
    MissingCommand {
        name: "gh".into(),
        label: "GitHub CLI".into(),
        reason: "not installed".into(),
        install_url: Some("https://cli.github.com/".into()),
        install: hints(&[("mise", "gh"), ("brew", "gh")]),
    }
}

fn missing_agent_browser() -> MissingCommand {
    MissingCommand {
        name: "agent-browser".into(),
        label: "agent-browser".into(),
        reason: "not installed".into(),
        install_url: None,
        install: hints(&[("mise", "npm:agent-browser")]),
    }
}

// ---------------------------------------------------------------------------
// Other plugins beside it

/// A runtime that answers every sync with an empty last page.
#[derive(Default)]
struct Quiet {
    calls: AtomicUsize,
}

impl Quiet {
    fn calls(&self) -> usize {
        self.calls.load(Ordering::SeqCst)
    }
}

#[async_trait]
impl PluginRuntime for Quiet {
    fn mode(&self) -> HostMode {
        HostMode::InProcess
    }

    async fn sync(&self, _call: CallHandle, _req: SyncRequest) -> Result<SyncPage, CallError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        Ok(SyncPage::new(vec![]).with_done(true))
    }
}

const GH_COMMAND: &str = "[[commands]]\nname = \"gh\"\nlabel = \"GitHub CLI\"\n";

/// A manifest with one host, one resource `items` synced hourly, and `extra`.
fn manifest(id: &str, extra: &str) -> Manifest {
    Manifest::parse(&format!(
        "id = \"{id}\"\nname = \"Test {id}\"\nversion = \"1.0.0\"\ncontract = 1\n\
         host = \"in-process\"\nhosts = [\"api.example.com\"]\n{extra}\n\
         [[resources]]\nkind = \"items\"\nlabel = \"Items\"\ninterval_secs = 3600\n"
    ))
    .unwrap()
}

fn plugin(manifest: Manifest, origin: Origin, runtime: Arc<Quiet>) -> LoadedPlugin {
    LoadedPlugin {
        manifest,
        origin,
        backend: Ok(PluginBackend::Code(runtime)),
        icons: Vec::new(),
        notes: Vec::new(),
    }
}

/// The embedded plugins, then an installed plugin `third-party` that
/// declares `gh` too.
fn with_third_party() -> Vec<LoadedPlugin> {
    let mut plugins = embedded_plugins();
    plugins.push(plugin(
        manifest("third-party", GH_COMMAND),
        Origin::Installed,
        Arc::default(),
    ));
    plugins
}

// ---------------------------------------------------------------------------
// The plugin

#[test]
fn the_feedback_manifest_has_two_commands_and_no_resources() {
    let m = Manifest::parse(MANIFEST).unwrap();

    assert_eq!(m.id().as_ref(), FEEDBACK_PLUGIN_ID);
    assert_eq!(FEEDBACK_PLUGIN_ID, "feedback");
    assert_eq!(m.name(), "Feedback");
    assert_eq!(m.host(), HostMode::InProcess);
    assert_eq!(m.entry(), None);
    let names: Vec<&str> = m.commands().iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["gh", "agent-browser"]);
    let (gh, browser) = (&m.commands()[0], &m.commands()[1]);
    assert_eq!(gh.label, "GitHub CLI");
    assert_eq!(gh.install_url.as_deref(), Some("https://cli.github.com/"));
    assert_eq!(gh.install, hints(&[("mise", "gh"), ("brew", "gh")]));
    assert_eq!(browser.label, "agent-browser");
    assert_eq!(browser.install_url, None);
    assert_eq!(browser.install["mise"], "npm:agent-browser");
    assert_eq!(browser.install.len(), 1);
    assert!(m.commands().iter().all(|c| c.min_version.is_none()));
    assert!(m.resources().is_empty());
    assert!(m.hosts().is_empty());
    assert!(m.secrets().is_empty());
    assert!(m.settings().is_empty());

    // The daemon registers exactly this, as its first built-in plugin.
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
    assert_eq!(plugins[0].manifest, m);
    assert_eq!(plugins[0].origin, Origin::Builtin);
}

#[tokio::test]
async fn its_backend_is_manifest_only() {
    let plugins = embedded_plugins();
    assert!(matches!(
        plugins[0].backend.as_ref().expect("a backend"),
        PluginBackend::ManifestOnly
    ));
}

#[tokio::test]
async fn it_is_listed_as_a_ready_built_in_plugin() {
    let root = TempDir::new().unwrap();
    let fake = FakeCommands::new(root.path(), true, true);
    let m = embedded_only(&fake).await;

    let s = status(&m, FEEDBACK_PLUGIN_ID).await;

    assert_eq!(s.id, "feedback");
    assert_eq!(s.name, "Feedback");
    assert_eq!(s.version, "0.1.0");
    assert!(s.builtin);
    assert!(s.enabled);
    assert_eq!(s.host, "in-process");
    assert_eq!(s.resources, []);
    assert!(s.hosts.is_empty() && s.secrets.is_empty() && s.settings.is_empty());
    assert_eq!(s.state, PluginState::Ready);
    let all = m.list().await;
    let ids: Vec<&str> = all.iter().map(|p| p.id.as_str()).collect();
    assert_eq!(
        ids,
        [
            "agy",
            "claude-code",
            "codex",
            "docker-sandboxes",
            "feedback",
            "strands-box"
        ]
    );
    assert!(all.contains(&s), "{all:?}");
    // Reading the status only looks for the commands; none was run.
    assert_eq!(fake.calls(), Vec::<String>::new());
}

#[tokio::test]
async fn missing_commands_are_advice() {
    let root = TempDir::new().unwrap();
    let m = embedded_only(&FakeCommands::new(root.path(), false, false)).await;

    let s = status(&m, FEEDBACK_PLUGIN_ID).await;
    assert!(s.enabled);
    assert_eq!(
        s.state,
        PluginState::NeedsSetup {
            commands: vec![missing_gh(), missing_agent_browser()],
            message: "needs GitHub CLI (gh): not installed; \
                      needs agent-browser (agent-browser): not installed"
                .into(),
        }
    );
    // Disabled, it is only that.
    let s = m.set_enabled(FEEDBACK_PLUGIN_ID, false).await.unwrap();
    assert_eq!(s.state, PluginState::Disabled);

    // Only `gh`.
    let root = TempDir::new().unwrap();
    let fake = FakeCommands::new(root.path(), true, false);
    let m = embedded_only(&fake).await;
    assert_eq!(
        status(&m, FEEDBACK_PLUGIN_ID).await.state,
        PluginState::NeedsSetup {
            commands: vec![missing_agent_browser()],
            message: "needs agent-browser (agent-browser): not installed".into(),
        }
    );
    // Advice only: the command that is there runs.
    let work = TempDir::new().unwrap();
    m.run_command(
        FEEDBACK_PLUGIN_ID,
        "gh",
        run(&args(&["auth", "status"]), work.path()),
    )
    .await
    .unwrap();
    assert_eq!(fake.calls(), ["auth status"]);
}

#[tokio::test]
async fn the_state_follows_the_commands_without_a_restart() {
    let (store, _frozen) = paused_store().await;
    let root = TempDir::new().unwrap();
    let m = start(
        store,
        embedded_plugins(),
        &FakeCommands::new(root.path(), false, true),
    )
    .await;
    assert_eq!(missing(&status(&m, FEEDBACK_PLUGIN_ID).await.state), ["gh"]);

    // Installed by hand: the check is trusted for 60 s, then made again.
    FakeCommands::new(root.path(), true, true);
    assert_eq!(missing(&status(&m, FEEDBACK_PLUGIN_ID).await.state), ["gh"]);
    tokio::time::advance(61 * SECOND).await;
    assert_eq!(
        status(&m, FEEDBACK_PLUGIN_ID).await.state,
        PluginState::Ready
    );

    // And removed again.
    std::fs::remove_file(root.path().join("bin/gh")).unwrap();
    tokio::time::advance(61 * SECOND).await;
    assert_eq!(missing(&status(&m, FEEDBACK_PLUGIN_ID).await.state), ["gh"]);
}

#[tokio::test]
async fn installing_a_command_checks_again_at_once_and_leaves_no_problem_behind() {
    let (store, _frozen) = paused_store().await;
    let root = TempDir::new().unwrap();
    let fake = FakeCommands::new(root.path(), false, true);
    let log = root.path().join("mise.log");
    let mise = |then: &str| {
        script(
            &fake.bin,
            "mise",
            &format!("printf '%s\\n' \"$@\" >> '{}'\n{then}", log.display()),
        )
    };
    let m = start(store, embedded_plugins(), &fake).await;
    assert_eq!(missing(&status(&m, FEEDBACK_PLUGIN_ID).await.state), ["gh"]);

    // mise succeeds but puts nothing on the path: still missing...
    mise("exit 0");
    let s = m
        .install_command(FEEDBACK_PLUGIN_ID, "gh")
        .await
        .unwrap()
        .plugin;
    assert_eq!(missing(&s.state), ["gh"]);
    assert_eq!(
        std::fs::read_to_string(&log).unwrap(),
        "use\n--global\ngh\n"
    );
    // ... but nothing holds that answer: once `gh` is there, the next check
    // finds it.
    FakeCommands::new(root.path(), true, true);
    tokio::time::advance(61 * SECOND).await;
    assert_eq!(
        status(&m, FEEDBACK_PLUGIN_ID).await.state,
        PluginState::Ready
    );

    // An install that works shows at once, without waiting for the cache.
    std::fs::remove_file(root.path().join("bin/gh")).unwrap();
    tokio::time::advance(61 * SECOND).await;
    assert_eq!(missing(&status(&m, FEEDBACK_PLUGIN_ID).await.state), ["gh"]);
    let gh = fake.bin.join("gh");
    mise(&format!(
        "cp '{FAKE_GH}' '{0}'; chmod 755 '{0}'",
        gh.display()
    ));
    let s = m
        .install_command(FEEDBACK_PLUGIN_ID, "gh")
        .await
        .unwrap()
        .plugin;
    assert_eq!(s.state, PluginState::Ready);
    assert_eq!(fake.calls(), Vec::<String>::new());
}

#[tokio::test]
async fn an_embedded_id_wins_over_a_directory_plugin() {
    let root = TempDir::new().unwrap();
    let fake = FakeCommands::new(root.path(), true, true);
    // Nothing else, the embedded plugins come first.
    let ids = |plugins: &[LoadedPlugin]| -> Vec<String> {
        plugins
            .iter()
            .map(|p| p.manifest.id().to_string())
            .collect()
    };
    assert_eq!(
        ids(&embedded_first(Vec::new())),
        [
            "feedback",
            "claude-code",
            "agy",
            "codex",
            "strands-box",
            "docker-sandboxes"
        ]
    );

    // Discovery refuses a directory with an embedded id; should one get
    // through, the order the daemon starts with keeps the embedded plugin.
    let impostor = Arc::new(Quiet::default());
    let plugins = embedded_first(vec![plugin(
        manifest("feedback", ""),
        Origin::Installed,
        impostor.clone(),
    )]);
    assert_eq!(
        ids(&plugins),
        [
            "feedback",
            "claude-code",
            "agy",
            "codex",
            "strands-box",
            "docker-sandboxes",
            "feedback"
        ]
    );
    assert_eq!(plugins[0].origin, Origin::Builtin);
    let store = Store::open_in_memory().await.unwrap();
    let m = start(store, plugins, &fake).await;

    let all = m.list().await;

    let ids: Vec<&str> = all.iter().map(|p| p.id.as_str()).collect();
    assert_eq!(
        ids,
        [
            "agy",
            "claude-code",
            "codex",
            "docker-sandboxes",
            "feedback",
            "strands-box"
        ]
    );
    let feedback = all.iter().find(|p| p.id == "feedback").unwrap();
    assert!(feedback.builtin && feedback.enabled);
    assert_eq!(feedback.name, "Feedback");
    assert_eq!(feedback.host, "in-process");
    assert_eq!(feedback.resources, []);
    assert_eq!(feedback.state, PluginState::Ready);
    assert_eq!(impostor.calls(), 0);
}

// ---------------------------------------------------------------------------
// Running a declared command

/// Disabling the plugin is the user's off switch for its commands: none is run
/// or reported ready. Installing one still works.
#[tokio::test]
async fn a_disabled_plugin_runs_and_reports_no_command() {
    let root = TempDir::new().unwrap();
    let fake = FakeCommands::new(root.path(), true, true);
    let installs = root.path().join("mise.log");
    script(
        &fake.bin,
        "mise",
        &format!("printf '%s\\n' \"$@\" >> '{}'", installs.display()),
    );
    let m = embedded_only(&fake).await;
    let work = TempDir::new().unwrap();
    let auth = args(&["auth", "status"]);

    m.set_enabled(FEEDBACK_PLUGIN_ID, false).await.unwrap();

    let answer = m
        .run_command(FEEDBACK_PLUGIN_ID, "gh", run(&auth, work.path()))
        .await;
    assert!(matches!(answer, Err(ManagerError::Disabled)), "{answer:?}");
    let state = m.command_state(FEEDBACK_PLUGIN_ID, "gh").await;
    assert!(matches!(state, Err(ManagerError::Disabled)), "{state:?}");
    // What is never allowed is still refused as such.
    assert!(matches!(
        m.run_command(FEEDBACK_PLUGIN_ID, "mise", run(&auth, work.path()))
            .await,
        Err(ManagerError::UnknownCommand)
    ));
    assert_eq!(fake.calls(), Vec::<String>::new());
    // An install is the user's own request: it runs while disabled.
    let s = m
        .install_command(FEEDBACK_PLUGIN_ID, "gh")
        .await
        .unwrap()
        .plugin;
    assert_eq!(s.state, PluginState::Disabled);
    assert_eq!(
        std::fs::read_to_string(&installs).unwrap(),
        "use\n--global\ngh\n"
    );

    // Enabled again, both work.
    m.set_enabled(FEEDBACK_PLUGIN_ID, true).await.unwrap();
    m.run_command(FEEDBACK_PLUGIN_ID, "gh", run(&auth, work.path()))
        .await
        .unwrap();
    assert_eq!(
        m.command_state(FEEDBACK_PLUGIN_ID, "gh").await.unwrap(),
        CommandState::Ready {
            path: fake.bin.join("gh"),
            version: None
        }
    );
    assert_eq!(fake.calls(), ["auth status"]);

    // After shutdown nothing runs either.
    m.shutdown().await;
    assert!(matches!(
        m.run_command(FEEDBACK_PLUGIN_ID, "gh", run(&auth, work.path()))
            .await,
        Err(ManagerError::Disabled)
    ));
    assert_eq!(fake.calls(), ["auth status"]);
}

#[tokio::test]
async fn run_command_runs_only_declared_commands_of_built_in_plugins() {
    let root = TempDir::new().unwrap();
    let fake = FakeCommands::new(root.path(), true, true);
    // On the same path, but declared by no built-in plugin.
    let ran = root.path().join("mise-ran");
    script(&fake.bin, "mise", &format!("touch '{}'", ran.display()));
    let store = Store::open_in_memory().await.unwrap();
    let m = start(store, with_third_party(), &fake).await;
    let work = TempDir::new().unwrap();

    let auth = args(&["auth", "status"]);
    let answer = m
        .run_command(
            FEEDBACK_PLUGIN_ID,
            "gh",
            CommandRun {
                env: &[("GH_PROMPT_DISABLED", "1")],
                ..run(&auth, work.path())
            },
        )
        .await;
    assert!(matches!(answer, Ok(None)), "{answer:?}");
    assert_eq!(fake.calls(), ["auth status"]);
    let env = fake.read("env.log").unwrap();
    assert!(env.lines().any(|l| l == "GH_PROMPT_DISABLED=1"), "{env}");

    // The answer is the first line the command printed.
    fake.set("visibility", "PUBLIC");
    let answer = m
        .run_command(
            FEEDBACK_PLUGIN_ID,
            "gh",
            run(&args(&["repo", "view"]), work.path()),
        )
        .await;
    assert_eq!(answer.unwrap().as_deref(), Some("PUBLIC"));

    // Refused before anything runs.
    let refused = [
        (FEEDBACK_PLUGIN_ID, "mise", "UnknownCommand"),
        (FEEDBACK_PLUGIN_ID, "../bin/gh", "UnknownCommand"),
        ("nope", "gh", "UnknownPlugin"),
        ("third-party", "gh", "NotAllowed"),
    ];
    for (id, command, want) in refused {
        let err = m
            .run_command(id, command, run(&auth, work.path()))
            .await
            .unwrap_err();
        let got = match err {
            ManagerError::UnknownCommand => "UnknownCommand",
            ManagerError::UnknownPlugin => "UnknownPlugin",
            ManagerError::NotAllowed => "NotAllowed",
            other => panic!("{id} {command}: {other:?}"),
        };
        assert_eq!(got, want, "{id} {command}");
    }
    assert!(!ran.exists(), "mise ran");
    assert_eq!(fake.calls(), ["auth status", "repo view"]);

    // A failure carries an exit status, never what the command printed.
    fake.set("fail", "auth status");
    let err = m
        .run_command(FEEDBACK_PLUGIN_ID, "gh", run(&auth, work.path()))
        .await
        .unwrap_err();
    assert!(
        matches!(
            err,
            ManagerError::Command(CommandRunError::Failed { status: Some(1) })
        ),
        "{err:?}"
    );
    assert!(!format!("{err:?} {err}").contains("LEAK"), "{err}");
}

#[tokio::test]
async fn command_state_reports_a_missing_command() {
    let root = TempDir::new().unwrap();
    let fake = FakeCommands::new(root.path(), true, false);
    let store = Store::open_in_memory().await.unwrap();
    let m = start(store, with_third_party(), &fake).await;

    assert_eq!(
        m.command_state(FEEDBACK_PLUGIN_ID, "gh").await.unwrap(),
        CommandState::Ready {
            path: fake.bin.join("gh"),
            version: None
        }
    );
    assert_eq!(
        m.command_state(FEEDBACK_PLUGIN_ID, "agent-browser")
            .await
            .unwrap(),
        CommandState::Missing {
            reason: MissingReason::NotFound
        }
    );
    // A fresh check each time, not the status's cached one.
    let _ = status(&m, FEEDBACK_PLUGIN_ID).await;
    FakeCommands::new(root.path(), true, true);
    assert_eq!(
        m.command_state(FEEDBACK_PLUGIN_ID, "agent-browser")
            .await
            .unwrap(),
        CommandState::Ready {
            path: fake.bin.join("agent-browser"),
            version: None
        }
    );

    assert!(matches!(
        m.command_state(FEEDBACK_PLUGIN_ID, "mise").await,
        Err(ManagerError::UnknownCommand)
    ));
    assert!(matches!(
        m.command_state("nope", "gh").await,
        Err(ManagerError::UnknownPlugin)
    ));
    assert!(matches!(
        m.command_state("third-party", "gh").await,
        Err(ManagerError::NotAllowed)
    ));
    // Checking a command without a minimum version runs nothing.
    assert_eq!(fake.calls(), Vec::<String>::new());
}

// ---------------------------------------------------------------------------
// Plugins with resources

/// A plugin that syncs keeps checking its commands before its runs only: its
/// status is not a check. (The `plugin_manager` and `plugin_api` suites run
/// unchanged.)
#[tokio::test]
async fn plugins_with_resources_are_unchanged() {
    let (store, _frozen) = paused_store().await;
    let root = TempDir::new().unwrap();
    let fake = FakeCommands::new(root.path(), true, true);
    let synced = Arc::new(Quiet::default());
    let mut plugins = embedded_plugins();
    plugins.push(plugin(
        manifest("synced", GH_COMMAND),
        Origin::Builtin,
        synced.clone(),
    ));
    let m = start(store, plugins, &fake).await;
    until_status(&m, "synced", "its first run ends", |s| {
        s.resources[0].last_ok_at.is_some() && !s.resources[0].syncing
    })
    .await;
    assert_eq!(synced.calls(), 1);
    assert_eq!(status(&m, "synced").await.state, PluginState::Ready);

    // `gh` goes away. The feedback plugin says so when read; the syncing
    // plugin says so after its next run looks.
    std::fs::remove_file(root.path().join("bin/gh")).unwrap();
    tokio::time::advance(61 * SECOND).await;
    assert_eq!(missing(&status(&m, FEEDBACK_PLUGIN_ID).await.state), ["gh"]);
    assert_eq!(status(&m, "synced").await.state, PluginState::Ready);

    m.sync_now("synced", "items").await.unwrap();
    until_status(&m, "synced", "its run finds gh missing", |s| {
        missing(&s.state) == ["gh"]
    })
    .await;
    assert_eq!(synced.calls(), 1);
}
