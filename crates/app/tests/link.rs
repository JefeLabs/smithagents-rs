//! `DaemonLink` against the real `smithagentsd`: on this computer, and on
//! another machine through a scripted `Remote` (for its failures, and with a
//! daemon the test starts on this computer behind a scripted forward) or
//! through `fake-ssh` with the daemon put by hand on a fake remote. The real
//! `ssh` is never run, and nothing reads this machine's SSH configuration,
//! keys or agent.

mod common;

use std::future::Future;
use std::sync::Arc;
use std::time::{Duration, Instant};

use common::remote::{
    check_report, https_on, local_daemon, not_running, pid_alive, running, scripted_config, Asked,
    FakeRemote, Forwards, ScriptedRemote, Switch, READY_PATIENCE,
};
use common::{daemon_bin, fake_claude, init_repo, TestHome};
use smithagents_app::link::{
    DaemonLink, DaemonPlace, IntentCommands, LinkConfig, LinkError, LinkErrorKind, LinkFailure,
    SecretCommands,
};
use smithagents_app::model::{Action, Connection};
use smithagents_app::view_models::{banner_text, repo_error_text};
use smithagents_client::remote::{
    DaemonFound, ForwardReason, PathInUse, Remote, RemoteError, SshRemote,
};
use smithagents_client::{Client, ClientError, SpawnOptions};
use smithagents_core::agent::{AddSourceControl, AgentState, Isolation, Repo};
use smithagents_core::daemon::{
    lockfile_path, read_lockfile, DaemonInfo, DaemonVersion, HostInfo, TlsEndpoint,
};
use smithagents_core::event::EventKind;
use smithagents_core::feedback::FeedbackSettings;
use smithagents_core::ids::IntentId;
use smithagents_core::intent::{
    AgentDefaults, CreateIntentRequest, Intent, IntentKind, IntentState, SeedInput,
};
use smithagents_core::limits::{Limits, LimitsStatus};
use smithagents_core::plugin::{PluginState, PluginStatus, ToolInfo};
use smithagents_core::secrets::{
    FileState, PointerInput, SecretOrigin, SecretState, SecretsOverview,
};
use smithagents_core::{PROTOCOL, VERSION};
use tokio::sync::mpsc::Receiver;

const WAIT: Duration = Duration::from_secs(20);

fn config(home: &TestHome) -> LinkConfig {
    config_with_bin(home, daemon_bin())
}

/// [`config`] with the daemon's executable at `bin`.
fn config_with_bin(home: &TestHome, bin: &std::path::Path) -> LinkConfig {
    let mut config = LinkConfig::new(
        home.path().to_owned(),
        bin.to_owned(),
        env!("CARGO_PKG_VERSION").to_owned(),
    );
    *config.spawn_mut().unwrap() = SpawnOptions {
        args: vec![
            "--claude-bin".into(),
            fake_claude().into(),
            "--idle-timeout-secs".into(),
            "120".into(),
        ],
        env: Vec::new(),
    };
    let spawn = config.spawn_mut().unwrap();
    spawn.args.extend(common::no_agy_or_codex(home.path()));
    config.backoff_min = Duration::from_millis(50);
    config.backoff_max = Duration::from_millis(200);
    config
}

async fn within<T>(what: &str, fut: impl Future<Output = T>) -> T {
    tokio::time::timeout(WAIT, fut)
        .await
        .unwrap_or_else(|_| panic!("timed out waiting for {what}"))
}

async fn next(rx: &mut Receiver<Action>, what: &str) -> Action {
    within(what, rx.recv())
        .await
        .unwrap_or_else(|| panic!("link closed while waiting for {what}"))
}

/// Receives until `pick` returns something.
async fn until<T>(
    rx: &mut Receiver<Action>,
    what: &str,
    mut pick: impl FnMut(&Action) -> Option<T>,
) -> T {
    within(what, async {
        loop {
            let action = rx.recv().await.expect("link closed");
            if let Some(found) = pick(&action) {
                return found;
            }
        }
    })
    .await
}

fn client_for(home: &TestHome) -> Client {
    Client::new(&read_lockfile(home.path()).unwrap().expect("lockfile"))
}

/// What the link loads at connect, as [`loads_then_connected`] returns it.
type Loads = (
    Vec<Intent>,
    AgentDefaults,
    FeedbackSettings,
    LimitsStatus,
    Vec<PluginStatus>,
    Vec<ToolInfo>,
    SecretsOverview,
);

/// What follows a snapshot: the intent list, the agent defaults, the feedback
/// settings, the limits status, the plugins and their tools, the secrets
/// overview, the daemon's host (this computer's), no path (the daemon is on
/// this computer), then `Connected`. Returns the seven loads.
async fn loads_then_connected(rx: &mut Receiver<Action>) -> Loads {
    let intents = match next(rx, "intents").await {
        Action::IntentsLoaded(intents) => intents,
        other => panic!("expected the intents, got {other:?}"),
    };
    let defaults = match next(rx, "agent defaults").await {
        Action::AgentDefaultsLoaded(defaults) => defaults,
        other => panic!("expected the agent defaults, got {other:?}"),
    };
    let feedback = match next(rx, "feedback settings").await {
        Action::FeedbackSettingsLoaded(settings) => settings,
        other => panic!("expected the feedback settings, got {other:?}"),
    };
    let limits = match next(rx, "limits status").await {
        Action::LimitsLoaded(status) => status,
        other => panic!("expected the limits status, got {other:?}"),
    };
    let (plugins, tools) = match next(rx, "plugins").await {
        Action::PluginsLoaded { plugins, tools } => (plugins, tools),
        other => panic!("expected the plugins and their tools, got {other:?}"),
    };
    let secrets = match next(rx, "secrets overview").await {
        Action::SecretsLoaded(overview) => overview,
        other => panic!("expected the secrets overview, got {other:?}"),
    };
    match next(rx, "sign-ins overview").await {
        Action::SignInsLoaded(overview) => {
            assert!(overview
                .sign_ins
                .iter()
                .any(|row| row.id == "agents:claude_code"));
        }
        other => panic!("expected the sign-ins overview, got {other:?}"),
    }
    assert!(matches!(
        next(rx, "programs status").await,
        Action::ProgramsLoaded(_)
    ));
    assert_eq!(
        next(rx, "the daemon's host").await,
        Action::DaemonHostLoaded(Some(HostInfo::this_machine()))
    );
    assert_eq!(next(rx, "the path").await, Action::DataPathChanged(None));
    assert_eq!(
        next(rx, "connected").await,
        Action::ConnectionChanged(Connection::Connected)
    );
    (intents, defaults, feedback, limits, plugins, tools, secrets)
}

async fn connected(home: &TestHome) -> (DaemonLink, Receiver<Action>) {
    connected_with(config(home)).await
}

/// As [`connected`], with the limits read every second after the first tick
/// (the first stays at its default, so no tick can come between the loads at
/// connect). A plugin's status that missed its bound is read again at the
/// next tick, so a test that waits for it has room for several misses.
async fn connected_ticking(home: &TestHome) -> (DaemonLink, Receiver<Action>) {
    let mut cfg = config(home);
    cfg.limits_interval = Duration::from_secs(1);
    connected_with(cfg).await
}

async fn connected_with(cfg: LinkConfig) -> (DaemonLink, Receiver<Action>) {
    let (link, mut rx) = DaemonLink::start(cfg).expect("daemon link started");
    assert!(matches!(
        next(&mut rx, "snapshot").await,
        Action::Snapshot { .. }
    ));
    loads_then_connected(&mut rx).await;
    (link, rx)
}

#[tokio::test]
async fn snapshot_then_connected() {
    let home = TestHome::new();
    let (link, mut rx) = DaemonLink::start(config(&home)).expect("daemon link started");
    match next(&mut rx, "snapshot").await {
        Action::Snapshot { agents, repos, .. } => {
            assert!(agents.is_empty() && repos.is_empty());
        }
        other => panic!("expected a snapshot, got {other:?}"),
    }
    let (intents, defaults, feedback, limits, plugins, tools, secrets) =
        loads_then_connected(&mut rx).await;
    assert!(intents.is_empty());
    assert_eq!(defaults, AgentDefaults::default());
    assert_eq!(feedback, FeedbackSettings::default());
    // Only what does not depend on the machine: with every limit off
    // nothing holds, and nothing has run yet.
    assert!(limits.holds.is_empty() && limits.plan.is_empty());
    assert_eq!(limits.usage.day.runs, 0);
    // The built-in Feedback plugin is always there; every tool is a listed
    // plugin's.
    let ids: Vec<&str> = plugins.iter().map(|p| p.id.as_str()).collect();
    assert!(
        plugins.iter().any(|p| p.id == "feedback" && p.builtin),
        "{ids:?}"
    );
    for tool in &tools {
        assert!(
            plugins.iter().any(|p| p.id == tool.plugin_id),
            "{} is no listed plugin's",
            tool.id
        );
    }
    // The home has no secrets.toml: nothing is set and nothing is unused.
    assert_eq!(secrets.file.state, FileState::Missing);
    assert!(secrets.agent_env.is_empty() && secrets.unused.is_empty());
    let info = link.connection_info().expect("connection info");
    let lock = read_lockfile(home.path()).unwrap().unwrap();
    assert_eq!(info, (lock.port, lock.token));
    assert_eq!(link.last_error(), None);
}

#[tokio::test]
async fn agent_created_elsewhere_arrives_as_event() {
    let home = TestHome::new();
    let (_link, mut rx) = connected(&home).await;
    let repo_dir = home.scratch().join("repo");
    init_repo(&repo_dir);
    let other = client_for(&home);
    let repo = other
        .add_repo(&repo_dir, AddSourceControl::Git)
        .await
        .unwrap();
    let agent = other.create_agent(repo.id).await.unwrap();
    let seen = until(&mut rx, "AgentCreated", |a| match a {
        Action::Event(e) => match &e.kind {
            EventKind::AgentCreated(created) => Some(created.id),
            _ => None,
        },
        _ => None,
    })
    .await;
    assert_eq!(seen, agent.id);
}

#[tokio::test]
async fn killed_daemon_reconnects_with_a_fresh_snapshot() {
    use rustix::process::{kill_process, Pid, Signal};

    let home = TestHome::new();
    let repo_dir = home.scratch().join("repo");
    init_repo(&repo_dir);
    let (link, mut rx) = connected(&home).await;
    let repo = link
        .add_repo(&repo_dir, AddSourceControl::Git)
        .await
        .unwrap();
    let agent = link.create_agent(repo.id).await.unwrap();
    until(&mut rx, "AgentCreated", |a| match a {
        Action::Event(e) if matches!(e.kind, EventKind::AgentCreated(_)) => Some(()),
        _ => None,
    })
    .await;

    let old = read_lockfile(home.path()).unwrap().unwrap();
    kill_process(
        Pid::from_raw(i32::try_from(old.pid).unwrap()).unwrap(),
        Signal::KILL,
    )
    .unwrap();

    until(&mut rx, "Reconnecting", |a| {
        (*a == Action::ConnectionChanged(Connection::Reconnecting)).then_some(())
    })
    .await;
    let agents = until(&mut rx, "fresh snapshot", |a| match a {
        Action::Snapshot { agents, .. } => Some(agents.clone()),
        _ => None,
    })
    .await;
    assert!(agents.iter().any(|a| a.id == agent.id), "{agents:?}");
    loads_then_connected(&mut rx).await;
    let new = read_lockfile(home.path()).unwrap().unwrap();
    assert_ne!(new.pid, old.pid, "a new daemon was started");
    assert_eq!(link.connection_info(), Some((new.port, new.token)));
}

fn text_seed(repo: &Repo, text: &str) -> CreateIntentRequest {
    CreateIntentRequest {
        repo_id: Some(repo.id),
        kind: Some(IntentKind::Bug),
        seed: SeedInput::Text(text.into()),
    }
}

#[tokio::test]
async fn intents_and_defaults_arrive_before_connected() {
    let home = TestHome::new();
    let repo_dir = home.scratch().join("repo");
    init_repo(&repo_dir);
    let (first, _first_rx) = connected(&home).await;
    let other = client_for(&home);
    let repo = other
        .add_repo(&repo_dir, AddSourceControl::Git)
        .await
        .unwrap();
    let created = other
        .create_intent(text_seed(&repo, "The zoom is wrong"))
        .await
        .unwrap();
    let defaults = AgentDefaults {
        queue_limit: Some(2),
        ..AgentDefaults::default()
    };
    other.set_agent_defaults(defaults.clone()).await.unwrap();
    let chosen = FeedbackSettings {
        meta_repo_id: Some(repo.id),
    };
    other.set_feedback_settings(&chosen).await.unwrap();
    drop(first);

    let (_link, mut rx) = DaemonLink::start(config(&home)).expect("daemon link started");
    assert!(matches!(
        next(&mut rx, "snapshot").await,
        Action::Snapshot { .. }
    ));
    let (intents, loaded, feedback, ..) = loads_then_connected(&mut rx).await;
    let ids: Vec<IntentId> = intents.iter().map(|i| i.id).collect();
    assert_eq!(ids, [created.id]);
    assert_eq!(loaded, defaults);
    assert_eq!(feedback, chosen);
}

#[tokio::test]
async fn an_intent_command_answers_and_upserts() {
    let home = TestHome::new();
    let repo_dir = home.scratch().join("repo");
    init_repo(&repo_dir);
    let (link, mut rx) = connected(&home).await;
    let repo = link
        .add_repo(&repo_dir, AddSourceControl::Git)
        .await
        .unwrap();
    let intent = link
        .create_intent(text_seed(&repo, "The zoom is wrong"))
        .await
        .unwrap();
    assert_eq!(intent.state, IntentState::Draft);
    assert_eq!(intent.repo_id, repo.id);
    let upserted = until(&mut rx, "IntentUpserted", |a| match a {
        Action::IntentUpserted(upserted) => Some(upserted.id),
        _ => None,
    })
    .await;
    assert_eq!(upserted, intent.id);
}

#[tokio::test]
async fn setting_agent_defaults_answers_and_loads_them() {
    let home = TestHome::new();
    let (link, mut rx) = connected(&home).await;
    let defaults = AgentDefaults {
        queue_limit: Some(4),
        ..AgentDefaults::default()
    };
    let answer = link.set_agent_defaults(defaults.clone()).await.unwrap();
    assert_eq!(answer, defaults);
    let loaded = until(&mut rx, "AgentDefaultsLoaded", |a| match a {
        Action::AgentDefaultsLoaded(loaded) => Some(loaded.clone()),
        _ => None,
    })
    .await;
    assert_eq!(loaded, defaults);
}

#[tokio::test]
async fn changing_a_limit_brings_a_limits_event() {
    let home = TestHome::new();
    let (link, mut rx) = connected(&home).await;
    let defaults = AgentDefaults {
        limits: Limits {
            tokens_per_day: Some(5_000_000),
            ..Default::default()
        },
        ..Default::default()
    };
    link.set_agent_defaults(defaults).await.unwrap();
    until(&mut rx, "LimitsUpdated", |a| match a {
        Action::Event(e) if matches!(e.kind, EventKind::LimitsUpdated(_)) => Some(()),
        _ => None,
    })
    .await;
}

#[tokio::test]
async fn a_plugin_event_is_followed_by_the_tools_the_daemon_lists() {
    // The test daemon has the built-in Feedback plugin: turning it off
    // through its route publishes `plugin_updated`.
    let home = TestHome::new();
    let (_link, mut rx) = connected_ticking(&home).await;
    let other = client_for(&home);
    let off = other.set_plugin_enabled("feedback", false).await.unwrap();
    assert_eq!(off.state, PluginState::Disabled);
    until(&mut rx, "feedback turned off", |a| match a {
        Action::Event(e) => match &e.kind {
            EventKind::PluginUpdated(status)
                if status.id == "feedback" && status.state == PluginState::Disabled =>
            {
                Some(())
            }
            _ => None,
        },
        _ => None,
    })
    .await;
    // The plugins are known, so the link reads the tools again, at once. A
    // limits status may come between.
    let tools = until(&mut rx, "the tools", |a| match a {
        Action::ToolsLoaded(tools) => Some(tools.clone()),
        _ => None,
    })
    .await;
    assert_eq!(tools, other.tools().await.unwrap());
    // And the plugin's own status, which brings its resources' fields.
    let read = until(&mut rx, "the fields read again", |a| match a {
        Action::PluginFieldsRead(statuses) => Some(statuses.clone()),
        _ => None,
    })
    .await;
    let feedback = other.plugin("feedback").await.unwrap();
    assert_eq!(read.len(), 1);
    assert_eq!(read[0].id, "feedback");
    assert_eq!(read[0].resources, feedback.resources);
}

#[tokio::test]
async fn another_client_s_vocabulary_change_brings_the_plugin_s_fields_again() {
    use smithagents_core::overrides::VocabularyOverrides;

    let home = TestHome::new();
    let (_link, mut rx) = connected_ticking(&home).await;
    let other = client_for(&home);
    other
        .set_plugin_vocabulary("feedback", &VocabularyOverrides::default())
        .await
        .unwrap();
    let read = until(&mut rx, "the fields read again", |a| match a {
        Action::PluginFieldsRead(statuses) => Some(statuses.clone()),
        _ => None,
    })
    .await;
    assert_eq!(read.len(), 1);
    assert_eq!(read[0].id, "feedback");
}

#[tokio::test]
async fn a_save_of_this_app_brings_its_fields_through_the_plugin_event() {
    use smithagents_app::link::{VocabularyCommands, VocabularySaved};
    use smithagents_core::overrides::VocabularyOverrides;

    // The app's own save reads no status: the fields come because the daemon
    // published `plugin_updated` before it answered, on the one road every
    // read takes.
    let home = TestHome::new();
    let (link, mut rx) = connected_ticking(&home).await;
    let none = VocabularyOverrides::default();
    assert!(matches!(
        within(
            "saved",
            link.save_plugin_vocabulary("feedback", none.clone(), none)
        )
        .await,
        Ok(VocabularySaved::Saved(_))
    ));
    let read = until(&mut rx, "the fields read after the event", |a| match a {
        Action::PluginFieldsRead(statuses) => Some(statuses.clone()),
        _ => None,
    })
    .await;
    assert_eq!(
        read.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(),
        ["feedback"]
    );
}

#[tokio::test]
async fn the_limits_status_is_read_again_while_connected() {
    // No event says that the machine's numbers moved: the link reads the
    // status again on its own, here 100 ms after connecting and then every
    // 100 ms, instead of 5 s and then every 15 s.
    let home = TestHome::new();
    let mut cfg = config(&home);
    cfg.limits_first = Duration::from_millis(100);
    cfg.limits_interval = Duration::from_millis(100);
    let (_link, mut rx) = DaemonLink::start(cfg).expect("daemon link started");
    until(&mut rx, "connected", |a| {
        (*a == Action::ConnectionChanged(Connection::Connected)).then_some(())
    })
    .await;
    for read in ["a second read", "a third read"] {
        let status = until(&mut rx, read, |a| match a {
            Action::LimitsLoaded(status) => Some(status.clone()),
            _ => None,
        })
        .await;
        assert!(status.holds.is_empty(), "{status:?}");
    }
}

/// [`config`] for a home whose `secrets.toml` gives every agent
/// `A1_LINK_ONE`, pointing at the daemon's `SMITHAGENTS_SECRET_A1_LINK_ONE`,
/// which the daemon is given with a made-up value. The home is made 0700 and
/// the file 0600 before the start, as the daemon wants them.
fn config_with_agent_env(home: &TestHome) -> LinkConfig {
    use std::os::unix::fs::PermissionsExt;
    std::fs::create_dir(home.path()).unwrap();
    std::fs::set_permissions(home.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
    let file = home.path().join("secrets.toml");
    std::fs::write(
        &file,
        "[agent_env]\nA1_LINK_ONE = { env = \"SMITHAGENTS_SECRET_A1_LINK_ONE\" }\n",
    )
    .unwrap();
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600)).unwrap();
    let mut cfg = config(home);
    // The daemon's start sign-in check resolves `[agent_env]` for Claude Code
    // (Decision 6) and would record the variable's state before the app's
    // first overview, at a moment this test cannot fix. With no Claude Code
    // to run (`--claude-bin` names a file that is not there), `runnable`
    // refuses and nothing resolves it, so `Unchecked` stays the state at
    // connect.
    let spawn = cfg.spawn_mut().unwrap();
    assert_eq!(spawn.args[0], "--claude-bin");
    spawn.args[1] = home.path().join("no-claude").into();
    spawn.env.push((
        "SMITHAGENTS_SECRET_A1_LINK_ONE".into(),
        "a1-link-fake-5ecret".into(),
    ));
    cfg
}

/// Receives until `done` holds, keeping each action received as `{:?}`
/// prints it in `shown`.
async fn recorded_until(
    rx: &mut Receiver<Action>,
    shown: &mut Vec<String>,
    what: &str,
    mut done: impl FnMut(&Action) -> bool,
) {
    within(what, async {
        loop {
            let action = rx.recv().await.expect("link closed");
            shown.push(format!("{action:?}"));
            if done(&action) {
                return;
            }
        }
    })
    .await;
}

/// What is already queued, each action also kept in `shown` as `{:?}`
/// prints it.
fn recorded_queued(rx: &mut Receiver<Action>, shown: &mut Vec<String>) -> Vec<Action> {
    let mut queued = Vec::new();
    while let Ok(action) = rx.try_recv() {
        shown.push(format!("{action:?}"));
        queued.push(action);
    }
    queued
}

/// Whether `overview` lists the agent's variable `name`.
fn lists(overview: &SecretsOverview, name: &str) -> bool {
    overview.agent_env.iter().any(|v| v.name == name)
}

/// The overview comes at connect, after a change the link makes, after a
/// change made elsewhere (its event), and when it is asked for. Nothing the
/// link sends holds the variable's value. No check of everything is asked
/// for: a built-in plugin beside the daemon could run a real command.
#[tokio::test]
async fn the_overview_arrives_at_connect_and_again_after_a_change() {
    let home = TestHome::new();
    let (link, mut rx) =
        DaemonLink::start(config_with_agent_env(&home)).expect("daemon link started");
    // Every action received, as `{:?}` prints it. The host, the path and
    // `Connected` are compared whole by `loads_then_connected`.
    let mut shown = Vec::new();
    let snapshot = next(&mut rx, "snapshot").await;
    assert!(matches!(snapshot, Action::Snapshot { .. }));
    shown.push(format!("{snapshot:?}"));
    let loads = loads_then_connected(&mut rx).await;
    shown.push(format!("{loads:?}"));
    let overview = loads.6;
    let names: Vec<&str> = overview.agent_env.iter().map(|v| v.name.as_str()).collect();
    assert_eq!(names, ["A1_LINK_ONE"]);
    let one = &overview.agent_env[0];
    assert_eq!(
        one.origin,
        SecretOrigin::Env {
            name: "SMITHAGENTS_SECRET_A1_LINK_ONE".into()
        }
    );
    assert_eq!((one.state, &one.warning), (SecretState::Unchecked, &None));

    // A change the link makes: the overview after it is sent before the
    // answer comes (its event may bring another).
    let pointer = PointerInput::Env {
        name: "SMITHAGENTS_SECRET_A1_LINK_ONE".into(),
    };
    let two = within(
        "the variable set",
        link.set_agent_variable("A1_LINK_TWO", pointer),
    )
    .await
    .unwrap();
    shown.push(format!("{two:?}"));
    assert_eq!(two.name, "A1_LINK_TWO");
    assert_eq!((two.state, &two.warning), (SecretState::Ok, &None));
    let queued = recorded_queued(&mut rx, &mut shown);
    assert!(
        queued
            .iter()
            .any(|a| matches!(a, Action::SecretsLoaded(o) if lists(o, "A1_LINK_TWO"))),
        "no overview with A1_LINK_TWO before the answer"
    );

    // A change made elsewhere: its event brings the overview without it.
    client_for(&home)
        .remove_agent_variable("A1_LINK_TWO")
        .await
        .unwrap();
    let mut event = false;
    recorded_until(
        &mut rx,
        &mut shown,
        "an overview without A1_LINK_TWO",
        |a| match a {
            Action::Event(e) if matches!(e.kind, EventKind::SecretsUpdated {}) => {
                event = true;
                false
            }
            Action::SecretsLoaded(o) => event && !lists(o, "A1_LINK_TWO"),
            _ => false,
        },
    )
    .await;

    // Asked for: the answer, and the same overview sent before it.
    let refreshed = within("the overview read again", link.refresh_secrets())
        .await
        .unwrap();
    shown.push(format!("{refreshed:?}"));
    assert!(lists(&refreshed, "A1_LINK_ONE") && !lists(&refreshed, "A1_LINK_TWO"));
    let queued = recorded_queued(&mut rx, &mut shown);
    assert!(
        queued
            .iter()
            .any(|a| matches!(a, Action::SecretsLoaded(o) if *o == refreshed)),
        "the overview read again was not sent before the answer"
    );

    for (i, line) in shown.iter().enumerate() {
        assert!(!line.contains("5ecret"), "a value reached the app: {i}");
    }
}

#[tokio::test]
async fn a_link_error_is_logged_by_its_kind_and_code_only() {
    let answer = LinkError::Client(ClientError::Api {
        status: 409,
        code: "secrets_file_unusable".into(),
        message: "secrets.toml cannot be used: agent_env.A1_PASTED_5ecret: the name is reserved"
            .into(),
    });
    assert_eq!(answer.logged(), "daemon answered 409 secrets_file_unusable");
    assert_eq!(LinkError::NotConnected.logged(), "not connected");
    assert_eq!(LinkError::Stopped.logged(), "the link has stopped");

    // A request that could not be made: its text holds the request's
    // address, and the address a variable's name.
    let refused = LinkError::Client(ClientError::Connect(format!(
        "error sending request for url (http://127.0.0.1:{}/v1/secrets/agent-env/A1_PASTED_5ecret)",
        free_port()
    )));
    assert!(refused.to_string().contains("5ecret"), "{refused}");
    assert_eq!(refused.logged(), "the connection could not be made");

    // A code is one line of at most 64 characters.
    let long = LinkError::Client(ClientError::Api {
        status: 500,
        code: format!("a1-code\n{}", "x".repeat(92)),
        message: String::new(),
    });
    let logged = long.logged();
    let code = logged
        .strip_prefix("daemon answered 500 ")
        .unwrap_or_else(|| panic!("{logged}"));
    assert!(!logged.contains('\n'), "{logged}");
    assert!(code.starts_with("a1-code x"), "{code}");
    assert!(code.chars().count() <= 64, "{code}");
}

#[tokio::test]
async fn intent_commands_need_a_connection() {
    let home = TestHome::new();
    let cfg = config_with_bin(&home, &home.scratch().join("no-such-daemon"));
    let (link, _rx) = DaemonLink::start(cfg).expect("daemon link started");
    assert!(matches!(
        IntentCommands::send_intent(&link, IntentId::new()).await,
        Err(LinkError::NotConnected)
    ));
    assert!(matches!(
        link.send_intent(IntentId::new()).await,
        Err(LinkError::NotConnected)
    ));
}

/// Adds `path` expecting the daemon to refuse it with `code`; returns the
/// error and checks the daemon's raw message carries `prefix` (its internal
/// `ServiceError` prefix, which the Settings pane must never show).
async fn refused_add(
    link: &DaemonLink,
    path: &std::path::Path,
    code: &str,
    prefix: &str,
) -> LinkError {
    let err = link
        .add_repo(path, AddSourceControl::Git)
        .await
        .expect_err("the daemon refuses the add");
    match &err {
        LinkError::Client(ClientError::Api {
            code: got, message, ..
        }) => {
            assert_eq!(got, code, "{message}");
            assert!(message.starts_with(prefix), "{message}");
        }
        other => panic!("expected {code}, got {other:?}"),
    }
    err
}

#[tokio::test]
async fn add_repo_with_a_missing_path_returns_the_typed_error() {
    let home = TestHome::new();
    let (link, mut rx) = connected(&home).await;
    let missing = home.scratch().join("nope");
    let err = refused_add(&link, &missing, "path_not_found", "git: no directory at ").await;
    assert_eq!(repo_error_text(&err), "No directory at that path.");
    // A file is not a directory either.
    let file = home.scratch().join("a file.txt");
    std::fs::write(&file, "not a repository").unwrap();
    let err = refused_add(&link, &file, "path_not_found", "git: no directory at ").await;
    assert_eq!(repo_error_text(&err), "No directory at that path.");
    // A plain directory is not a git repository.
    let plain = home.scratch().join("plain dir ünï");
    std::fs::create_dir(&plain).unwrap();
    let err = refused_add(&link, &plain, "not_a_git_repo", "git: not a git repository").await;
    assert_eq!(
        repo_error_text(&err),
        "That directory is not a git repository."
    );

    // A good one succeeds and also reaches the model, since repos have no event.
    let repo_dir = home.scratch().join("My Repo ünïcode");
    init_repo(&repo_dir);
    let repo = link
        .add_repo(&repo_dir, AddSourceControl::Git)
        .await
        .unwrap();
    let added = until(&mut rx, "RepoAdded", |a| match a {
        Action::RepoAdded(r) => Some(r.id),
        _ => None,
    })
    .await;
    assert_eq!(added, repo.id);
    // Adding it again is refused.
    let err = refused_add(
        &link,
        &repo_dir,
        "repo_exists",
        "store: a repo with this path",
    )
    .await;
    assert_eq!(repo_error_text(&err), "That repository is already added.");
}

#[tokio::test]
async fn a_plain_folder_is_added_and_then_given_source_control() {
    let home = TestHome::new();
    // A git repository, added as a plain folder all the same.
    let repo_dir = home.scratch().join("plain then git ünï");
    init_repo(&repo_dir);
    let (link, mut rx) = connected(&home).await;
    let repo = link
        .add_repo(&repo_dir, AddSourceControl::None)
        .await
        .unwrap();
    assert_eq!(repo.source_control, None);
    let added = until(&mut rx, "RepoAdded", |a| match a {
        Action::RepoAdded(r) => Some(r.clone()),
        _ => None,
    })
    .await;
    assert_eq!(added, repo);

    // Turned on: git, with its default branch, and the model is told.
    let on = link.set_source_control(repo.id, true).await.unwrap();
    assert_eq!((on.id, on.default_branch()), (repo.id, Some("main")));
    let updated = until(&mut rx, "RepoUpdated", |a| match a {
        Action::RepoUpdated(r) => Some(r.clone()),
        _ => None,
    })
    .await;
    assert_eq!(updated, on);

    // Chosen for intents and feedback, then turned off: the daemon clears
    // the choice without saying so, so the link reads the settings again.
    let chosen = FeedbackSettings {
        meta_repo_id: Some(repo.id),
    };
    assert_eq!(
        link.set_feedback_settings(chosen.clone()).await.unwrap(),
        chosen
    );
    let off = link.set_source_control(repo.id, false).await.unwrap();
    assert!(off.is_plain());
    let updated = until(&mut rx, "RepoUpdated", |a| match a {
        Action::RepoUpdated(r) => Some(r.clone()),
        _ => None,
    })
    .await;
    assert_eq!(updated, off);
    let settings = until(&mut rx, "FeedbackSettingsLoaded", |a| match a {
        Action::FeedbackSettingsLoaded(s) => Some(s.clone()),
        _ => None,
    })
    .await;
    assert_eq!(settings, FeedbackSettings { meta_repo_id: None });

    // A refusal reads as its sentence: a subfolder of a git repository,
    // added as a plain folder, cannot be turned on.
    let other = home.scratch().join("other");
    init_repo(&other);
    let inner = other.join("inner");
    std::fs::create_dir(&inner).unwrap();
    let folder = link.add_repo(&inner, AddSourceControl::None).await.unwrap();
    let err = link
        .set_source_control(folder.id, true)
        .await
        .expect_err("a subfolder is not a repository's root");
    assert_eq!(
        repo_error_text(&err),
        "That folder is inside a git repository. Add the repository's own folder."
    );
}

#[tokio::test]
async fn close_agent_emits_an_event() {
    let home = TestHome::new();
    let repo_dir = home.scratch().join("repo");
    init_repo(&repo_dir);
    let (link, mut rx) = connected(&home).await;
    let repo = link
        .add_repo(&repo_dir, AddSourceControl::Git)
        .await
        .unwrap();
    let agent = link.create_agent(repo.id).await.unwrap();
    link.close_agent(agent.id).await.unwrap();
    until(&mut rx, "close event", |a| match a {
        Action::Event(e) if matches!(e.kind, EventKind::AgentClosed { .. }) => Some(()),
        _ => None,
    })
    .await;
}

/// The three container commands reach their daemon routes. The test daemon
/// never runs a container engine (its guard is on), and a repository with no
/// remote is refused before the engine is asked.
#[tokio::test]
async fn the_container_commands_reach_their_routes() {
    let home = TestHome::new();
    let repo_dir = home.scratch().join("repo");
    init_repo(&repo_dir);
    let (link, mut rx) = connected(&home).await;
    let repo = link
        .add_repo(&repo_dir, AddSourceControl::Git)
        .await
        .unwrap();

    // A container choice is sent: the daemon refuses it for want of a remote.
    let refused = link
        .create_agent_isolated(repo.id, Some(Isolation::Container))
        .await
        .map(|agent| agent.id);
    assert_eq!(
        refused.map_err(|e| e.logged()),
        Err("daemon answered 409 needs_remote".to_owned())
    );
    // No choice is the daemon's default: a worktree agent.
    let agent = link.create_agent_isolated(repo.id, None).await.unwrap();
    assert_eq!(agent.isolation, Isolation::Worktree);

    // Deliver reaches the deliver route, which wants a container agent.
    let delivered = link.deliver_agent(agent.id).await.map(|_| ());
    assert_eq!(
        delivered.map_err(|e| e.logged()),
        Err("daemon answered 409 needs_container".to_owned())
    );

    // Close and discard reaches the close route. This test cannot tell it
    // from a plain close: both close a worktree agent, and only a container
    // agent whose work is undelivered, or whose engine cannot answer, is
    // closed by the discarding one alone. That needs an engine, and no engine
    // runs here. The daemon's handling of the flag is pinned at the service
    // (`server/tests/containers.rs`).
    link.close_agent_discarding(agent.id).await.unwrap();
    until(&mut rx, "close event", |a| match a {
        Action::Event(e) if matches!(e.kind, EventKind::AgentClosed { .. }) => Some(()),
        _ => None,
    })
    .await;
}

#[tokio::test]
async fn an_unstartable_daemon_stays_reconnecting_with_an_error_and_drop_is_prompt() {
    let home = TestHome::new();
    let cfg = config_with_bin(&home, &home.scratch().join("no-such-daemon"));
    let (link, mut rx) = DaemonLink::start(cfg).expect("daemon link started");
    assert_eq!(
        next(&mut rx, "reconnecting").await,
        Action::ConnectionChanged(Connection::Reconnecting)
    );
    // The error is recorded before `Reconnecting` is sent.
    let error = link.last_error().expect("an error text");
    assert!(error.contains("could not start"), "{error}");
    assert_eq!(link.last_error_kind(), Some(LinkErrorKind::StartFailed));
    assert!(link.connection_info().is_none());
    assert!(matches!(
        link.create_agent(Default::default()).await,
        Err(LinkError::NotConnected)
    ));
    drop_promptly(link).await;
}

#[tokio::test]
async fn dropping_the_link_ends_its_thread_and_leaves_the_daemon_running() {
    let home = TestHome::new();
    let (link, _rx) = connected(&home).await;
    drop_promptly(link).await;
    let info = read_lockfile(home.path()).unwrap().unwrap();
    assert!(Client::new(&info).health().await.is_ok());
}

#[tokio::test]
async fn a_start_failure_names_what_failed_and_not_the_daemon_binary() {
    use fs2::FileExt;

    // An actively locked `daemon.lock` with a folder where `daemon.json`
    // belongs: reading `daemon.json` fails and the daemon binary has nothing
    // to do with it.
    let home = TestHome::new();
    let lockfile = lockfile_path(home.path());
    std::fs::create_dir_all(&lockfile).unwrap();
    let instance_lock = home.path().join("run").join("daemon.lock");
    let lock_guard = std::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(false)
        .open(&instance_lock)
        .unwrap();
    lock_guard.lock_exclusive().unwrap();
    let cfg = config(&home);
    let daemon = daemon_bin().display().to_string();
    let (link, mut rx) = DaemonLink::start(cfg).expect("daemon link started");
    assert_eq!(
        next(&mut rx, "reconnecting").await,
        Action::ConnectionChanged(Connection::Reconnecting)
    );
    let error = link.last_error().expect("an error text");
    assert!(
        error.starts_with(&format!("could not read {}: ", lockfile.display())),
        "{error}"
    );
    assert!(!error.contains(&daemon), "{error}");
    assert_eq!(link.last_error_kind(), Some(LinkErrorKind::StartFailed));
    drop_promptly(link).await;
    drop(lock_guard);
}

async fn drop_promptly(link: DaemonLink) {
    let (done, wait) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        drop(link);
        let _ = done.send(());
    });
    tokio::task::spawn_blocking(move || wait.recv_timeout(Duration::from_secs(5)))
        .await
        .unwrap()
        .expect("dropping the link hung");
}

/// Kills the process (and its group) whose pid `file` holds, on drop.
struct KillPidFile(std::path::PathBuf);

impl Drop for KillPidFile {
    fn drop(&mut self) {
        use rustix::process::{kill_process, kill_process_group, Pid, Signal};
        let Some(pid) = std::fs::read_to_string(&self.0)
            .ok()
            .and_then(|t| t.trim().parse::<i32>().ok())
            .and_then(Pid::from_raw)
        else {
            return;
        };
        // The script's `sleep` child would outlive it: kill children first.
        let _ = std::process::Command::new("pkill")
            .args(["-KILL", "-P", &pid.as_raw_nonzero().get().to_string()])
            .status();
        let _ = kill_process_group(pid, Signal::KILL);
        let _ = kill_process(pid, Signal::KILL);
    }
}

#[tokio::test]
async fn a_working_agent_is_dead_in_the_snapshot_after_the_daemon_is_killed() {
    use rustix::process::{kill_process, Pid, Signal};

    let home = TestHome::new();
    let repo_dir = home.scratch().join("repo");
    init_repo(&repo_dir);
    let pid_file = home.scratch().join("claude.pid");
    let _cleanup = KillPidFile(pid_file.clone());
    let mut cfg = config(&home);
    cfg.spawn_mut().unwrap().env = vec![
        ("FAKE_CLAUDE_SLEEP".into(), "30".into()),
        ("FAKE_CLAUDE_PID_FILE".into(), pid_file.clone().into()),
    ];
    let (_link, mut rx) = DaemonLink::start(cfg).expect("daemon link started");
    until(&mut rx, "connected", |a| {
        (*a == Action::ConnectionChanged(Connection::Connected)).then_some(())
    })
    .await;

    let other = client_for(&home);
    let repo = other
        .add_repo(&repo_dir, AddSourceControl::Git)
        .await
        .unwrap();
    let agent = other.create_agent(repo.id).await.unwrap();
    other.send_message(agent.id, "hello").await.unwrap();
    until(&mut rx, "Working", |a| match a {
        Action::Event(e) => match &e.kind {
            EventKind::AgentUpdated(u) if u.id == agent.id && u.state == AgentState::Working => {
                Some(())
            }
            _ => None,
        },
        _ => None,
    })
    .await;

    let old = read_lockfile(home.path()).unwrap().unwrap();
    kill_process(
        Pid::from_raw(i32::try_from(old.pid).unwrap()).unwrap(),
        Signal::KILL,
    )
    .unwrap();

    until(&mut rx, "Reconnecting", |a| {
        (*a == Action::ConnectionChanged(Connection::Reconnecting)).then_some(())
    })
    .await;
    let agents = until(&mut rx, "fresh snapshot", |a| match a {
        Action::Snapshot { agents, .. } => Some(agents.clone()),
        _ => None,
    })
    .await;
    let after = agents
        .iter()
        .find(|a| a.id == agent.id)
        .expect("agent listed");
    assert_eq!(after.state, AgentState::Dead, "{after:?}");
    loads_then_connected(&mut rx).await;
}

#[tokio::test]
async fn a_version_mismatch_is_reported_and_no_second_daemon_starts() {
    let home = TestHome::new();
    let (link, _rx) = connected(&home).await;
    let pid = read_lockfile(home.path()).unwrap().unwrap().pid;
    drop(link);

    let mut cfg = config(&home);
    cfg.version = "0.0.0-other".into();
    let (link, mut rx2) = DaemonLink::start(cfg).expect("daemon link started");
    assert_eq!(
        next(&mut rx2, "reconnecting").await,
        Action::ConnectionChanged(Connection::Reconnecting)
    );
    assert_eq!(link.last_error_kind(), Some(LinkErrorKind::VersionMismatch));
    assert!(link.last_error().unwrap().contains("0.0.0-other"));
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(read_lockfile(home.path()).unwrap().unwrap().pid, pid);
}

#[tokio::test]
async fn dropping_the_receiver_stops_the_link() {
    let home = TestHome::new();
    let cfg = config_with_bin(&home, &home.scratch().join("no-such-daemon"));
    let (link, mut rx) = DaemonLink::start(cfg).expect("daemon link started");
    next(&mut rx, "reconnecting").await;
    drop(rx);
    within("the link thread to end", async {
        while !link.is_finished() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;
}

#[tokio::test]
async fn dropping_the_link_while_the_daemon_never_becomes_ready_is_prompt() {
    use std::os::unix::fs::PermissionsExt;

    let home = TestHome::new();
    let pid_file = home.scratch().join("sleeper.pid");
    let _cleanup = KillPidFile(pid_file.clone());
    let script = home.scratch().join("sleeper");
    std::fs::write(
        &script,
        format!(
            "#!/bin/sh\necho $$ > {}\nexec sleep 60\n",
            pid_file.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    let cfg = config_with_bin(&home, &script);
    let (link, _rx) = DaemonLink::start(cfg).expect("daemon link started");
    within("the sleeper to start", async {
        while std::fs::read_to_string(&pid_file).map_or(true, |t| t.trim().is_empty()) {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;
    drop_promptly(link).await;
}

/// Receives what is already queued, and none of it may be one of a new
/// session's actions.
fn no_new_session(rx: &mut Receiver<Action>) {
    while let Ok(action) = rx.try_recv() {
        assert!(
            !matches!(
                action,
                Action::ConnectionChanged(Connection::Reconnecting) | Action::Snapshot { .. }
            ),
            "a new session: {action:?}"
        );
    }
}

#[tokio::test]
async fn a_local_events_stream_has_no_silence_limit() {
    // As on main: a daemon on this computer may send nothing on its events
    // socket for as long as it likes (one built before the pings sends
    // none). Here the limit is 300 ms, and the daemon pings every 20 s.
    let home = TestHome::new();
    let mut cfg = config(&home);
    cfg.events_silence = Duration::from_millis(300);
    let (link, mut rx) = DaemonLink::start(cfg).expect("daemon link started");
    until(&mut rx, "connected", |a| {
        (*a == Action::ConnectionChanged(Connection::Connected)).then_some(())
    })
    .await;
    tokio::time::sleep(Duration::from_millis(1500)).await;
    no_new_session(&mut rx);
    assert!(link.feedback_targets().await.is_ok(), "still connected");
    no_new_session(&mut rx);
}

/// A local link that reaches a daemon this test started in another home
/// through a [`Switch`]: its own home's lockfile names that daemon, at the
/// Switch's port. Returns both homes (each stops its own daemon on drop, and
/// only its own), the switch, and the link's configuration.
async fn local_behind_a_switch() -> (TestHome, TestHome, Switch, LinkConfig) {
    let runs = TestHome::new();
    let info = local_daemon(&runs).await;
    let switch = Switch::start(info.port).await;
    let home = TestHome::new();
    let lockfile = lockfile_path(home.path());
    std::fs::create_dir_all(lockfile.parent().unwrap()).unwrap();
    std::fs::hard_link(
        runs.path().join("run").join("daemon.lock"),
        home.path().join("run").join("daemon.lock"),
    )
    .unwrap();
    let through = DaemonInfo {
        port: switch.port,
        ..info
    };
    std::fs::write(&lockfile, serde_json::to_string(&through).unwrap()).unwrap();
    let cfg = config(&home);
    (runs, home, switch, cfg)
}

#[tokio::test]
async fn a_local_command_that_loses_its_connection_fails_and_the_session_goes_on() {
    // As on main: the command's failure is its own, and the link stays
    // connected (its events stream goes on).
    let (_runs, _home, switch, cfg) = local_behind_a_switch().await;
    let (link, mut rx) = DaemonLink::start(cfg).expect("daemon link started");
    until(&mut rx, "connected", |a| {
        (*a == Action::ConnectionChanged(Connection::Connected)).then_some(())
    })
    .await;
    switch.close_new();
    let failed = link.feedback_targets().await;
    assert!(
        matches!(
            failed,
            Err(LinkError::Client(
                ClientError::Connect(_) | ClientError::Transport(_)
            ))
        ),
        "{failed:?}"
    );
    tokio::time::sleep(Duration::from_millis(500)).await;
    no_new_session(&mut rx);
    assert!(link.connection_info().is_some(), "still connected");
    switch.carry();
    assert!(link.feedback_targets().await.is_ok());
    no_new_session(&mut rx);
}

// ---- A runtime on another machine -------------------------------------------

/// The link to the runtime named build box on `remote`, with a backoff of
/// 50 to 200 ms.
fn remote_config(remote: Arc<dyn Remote>) -> LinkConfig {
    let mut config = LinkConfig::remote(remote, "build box".into(), VERSION.into());
    config.backoff_min = Duration::from_millis(50);
    config.backoff_max = Duration::from_millis(200);
    config
}

/// A remote whose every check fails with one error, and which notes when
/// each check was asked.
struct FailingChecks {
    config: smithagents_client::remote::RemoteConfig,
    error: RemoteError,
    asked: std::sync::Mutex<Vec<Instant>>,
}

impl FailingChecks {
    fn new(error: RemoteError) -> Arc<Self> {
        Arc::new(Self {
            config: scripted_config(None, Some("127.0.0.1")),
            error,
            asked: std::sync::Mutex::new(Vec::new()),
        })
    }

    /// The waits between the checks so far.
    fn gaps(&self) -> Vec<Duration> {
        let asked = self.asked.lock().unwrap();
        asked.windows(2).map(|w| w[1] - w[0]).collect()
    }
}

impl Remote for FailingChecks {
    fn config(&self) -> &smithagents_client::remote::RemoteConfig {
        &self.config
    }

    fn check(
        &self,
    ) -> futures::future::BoxFuture<'_, Result<smithagents_client::remote::CheckReport, RemoteError>>
    {
        self.asked.lock().unwrap().push(Instant::now());
        let error = self.error.clone();
        Box::pin(async move { Err(error) })
    }

    fn start(&self) -> futures::future::BoxFuture<'_, Result<DaemonInfo, RemoteError>> {
        unreachable!("no check passes")
    }

    fn route(
        &self,
    ) -> futures::future::BoxFuture<'_, Result<smithagents_client::remote::Route, RemoteError>>
    {
        unreachable!("no check passes")
    }

    fn forward(
        &self,
        _remote_port: u16,
    ) -> futures::future::BoxFuture<'_, Result<smithagents_client::remote::Forward, RemoteError>>
    {
        unreachable!("no check passes")
    }

    fn copy<'a>(
        &'a self,
        _bundle: &'a smithagents_client::remote::Bundle,
        _expected: &'a DaemonVersion,
        _progress: &'a (dyn Fn(u64) + Send + Sync),
    ) -> futures::future::BoxFuture<'a, Result<(), RemoteError>> {
        unreachable!("the link copies nothing")
    }

    fn activate(&self) -> futures::future::BoxFuture<'_, Result<DaemonInfo, RemoteError>> {
        unreachable!("the link activates nothing")
    }

    fn stop(&self) -> futures::future::BoxFuture<'_, Result<(), RemoteError>> {
        unreachable!("the link stops nothing")
    }

    fn log(
        &self,
    ) -> futures::future::BoxFuture<'_, Result<smithagents_client::remote::DaemonLog, RemoteError>>
    {
        unreachable!("the link reads no log")
    }

    fn check_machine<'a>(
        &'a self,
        _connected: &'a (dyn Fn() + Send + Sync),
    ) -> futures::future::BoxFuture<'a, Result<smithagents_client::remote::MachineCheck, RemoteError>>
    {
        unreachable!("the link does not check the machine")
    }

    fn ask_running<'a>(
        &'a self,
        _info: &'a DaemonInfo,
    ) -> futures::future::BoxFuture<'a, Result<DaemonVersion, RemoteError>> {
        unreachable!("no check passes")
    }
}

/// A key refused or a host key not known needs the owner immediately, and
/// retrying automatically can lock the account (`fail2ban`), so the link stops
/// immediately with `LinkFailure::Stopped` and an actionable reconnect message.
/// Any other retried failure keeps the backoff it had.
#[tokio::test]
async fn a_refused_key_or_an_unknown_host_key_stops_the_link_immediately() {
    let remote = ScriptedRemote::new(scripted_config(None, Some("127.0.0.1")));
    let defaults = remote_config(remote);
    assert_eq!(
        (defaults.refused_backoff_min, defaults.refused_backoff_max),
        (Duration::from_secs(30), Duration::from_secs(600))
    );
    let ms = Duration::from_millis;
    for (line, hint) in [
        (
            "dev@build.example: Permission denied (publickey).",
            "never asks for a password",
        ),
        (
            "Host key verification failed.",
            "to accept that machine's host key",
        ),
    ] {
        let remote = FailingChecks::new(RemoteError::SshFailed {
            last_line: line.into(),
        });
        let mut cfg = remote_config(Arc::clone(&remote) as Arc<dyn Remote>);
        (cfg.backoff_min, cfg.backoff_max) = (ms(10), ms(20));
        (cfg.refused_backoff_min, cfg.refused_backoff_max) = (ms(150), ms(300));
        let (link, _rx) = DaemonLink::start(cfg).expect("daemon link started");
        until_true("stopped", || {
            matches!(link.last_failure(), Some(LinkFailure::Stopped { .. }))
        })
        .await;
        tokio::time::sleep(ms(50)).await;
        assert!(
            remote.gaps().is_empty(),
            "{line}: non-retryable auth/host-key error must not retry: {:?}",
            remote.gaps()
        );
        let message = link.last_error().unwrap();
        assert!(
            message.starts_with(&format!("SSH to dev@build.example failed: {line} "))
                && message.contains(hint),
            "{message}"
        );
        assert_eq!(link.last_error_kind(), Some(LinkErrorKind::Unreachable));
        drop_promptly(link).await;
    }

    // Any other retried failure: the backoff it had.
    for error in [
        RemoteError::SshTimedOut,
        RemoteError::SshFailed {
            last_line: "ssh: connect to host build.example port 22: Connection refused".into(),
        },
    ] {
        let remote = FailingChecks::new(error);
        let mut cfg = remote_config(Arc::clone(&remote) as Arc<dyn Remote>);
        (cfg.backoff_min, cfg.backoff_max) = (ms(10), ms(20));
        (cfg.refused_backoff_min, cfg.refused_backoff_max) =
            (Duration::from_secs(3600), Duration::from_secs(3600));
        let (_link, _rx) = DaemonLink::start(cfg).expect("daemon link started");
        until_true("four checks", || remote.gaps().len() >= 3).await;
    }
}

/// When each check of `remote` was asked, in order.
fn check_times(remote: &ScriptedRemote) -> Vec<Instant> {
    remote
        .asked_at()
        .into_iter()
        .filter(|(what, _)| *what == Asked::Check)
        .map(|(_, at)| at)
        .collect()
}

/// The waits between the checks of `remote` so far.
fn check_gaps(remote: &ScriptedRemote) -> Vec<Duration> {
    check_times(remote)
        .windows(2)
        .map(|w| w[1] - w[0])
        .collect()
}

/// The port-forward signs in on an SSH connection of its own: a key refused
/// there needs the owner immediately and stops the link with an actionable
/// reconnect sentence naming the forward's own test.
#[tokio::test]
async fn a_refused_sign_in_of_the_port_forward_stops_the_link_immediately() {
    let home = TestHome::new();
    let info = local_daemon(&home).await;
    assert!(info.tls.is_none(), "the daemon serves HTTPS");
    let remote = ScriptedRemote::new(scripted_config(None, Some("127.0.0.1")));
    remote.answer_checks(vec![running(&info)]);
    let line = "dev@build.example: Permission denied (publickey).";
    remote.forward_as(Forwards::Fails(RemoteError::ForwardFailed {
        last_line: line.into(),
    }));
    let ms = Duration::from_millis;
    let mut cfg = scripted_link(&remote);
    (cfg.backoff_min, cfg.backoff_max) = (ms(10), ms(10));
    (cfg.refused_backoff_min, cfg.refused_backoff_max) = (ms(150), ms(300));
    let (link, _rx) = DaemonLink::start(cfg).expect("daemon link started");
    until_true("stopped", || {
        matches!(link.last_failure(), Some(LinkFailure::Stopped { .. }))
    })
    .await;
    tokio::time::sleep(ms(50)).await;
    assert_eq!(remote.times(Asked::Check), 1);
    let sentence = format!(
        "The SSH port-forward to dev@build.example failed: {line} The port-forward signs in on a \
         connection of its own: check that \"ssh -o ControlMaster=no -o ControlPath=none \
         dev@build.example true\" works in a terminal without asking anything."
    );
    let failure = link.last_failure();
    assert_eq!(
        failure,
        Some(LinkFailure::Stopped {
            message: sentence.clone(),
            kind: LinkErrorKind::Unreachable
        })
    );
    assert_eq!(
        banner_text("build box", &Connection::Reconnecting, failure.as_ref()),
        Some(sentence)
    );
    drop_promptly(link).await;
}

/// [`remote_config`] on a scripted remote.
fn scripted_link(remote: &Arc<ScriptedRemote>) -> LinkConfig {
    remote_config(Arc::clone(remote) as Arc<dyn Remote>)
}

/// What follows a snapshot, as [`loads_then_connected`], with `path` the
/// path the link says it uses.
async fn loads_then_connected_on(rx: &mut Receiver<Action>, path: Option<PathInUse>) {
    for what in [
        "intents",
        "agent defaults",
        "feedback settings",
        "limits status",
        "plugins",
        "secrets overview",
        "sign-ins overview",
    ] {
        next(rx, what).await;
    }
    assert!(matches!(
        next(rx, "programs status").await,
        Action::ProgramsLoaded(_)
    ));
    assert!(matches!(
        next(rx, "the daemon's host").await,
        Action::DaemonHostLoaded(Some(_))
    ));
    assert_eq!(next(rx, "the path").await, Action::DataPathChanged(path));
    assert_eq!(
        next(rx, "connected").await,
        Action::ConnectionChanged(Connection::Connected)
    );
}

/// Until `ready` holds, a minute at most.
async fn until_true(what: &str, ready: impl Fn() -> bool) {
    let deadline = Instant::now() + READY_PATIENCE;
    while !ready() {
        assert!(
            Instant::now() < deadline,
            "{what} did not come within {READY_PATIENCE:?}"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

#[test]
fn a_link_config_shows_where_the_daemon_is_and_no_more() {
    let remote = ScriptedRemote::new(scripted_config(https_on(7443), Some("127.0.0.1")));
    let mut cfg = LinkConfig::remote(remote, "build box".into(), VERSION.into());
    assert_eq!(
        (cfg.backoff_min, cfg.backoff_max),
        (Duration::from_millis(500), Duration::from_secs(30))
    );
    assert_eq!(cfg.events_silence, Duration::from_secs(45));
    assert_eq!(cfg.home(), None);
    assert!(cfg.spawn_mut().is_none());
    for shown in [format!("{cfg:?}"), format!("{:?}", cfg.daemon)] {
        // A remote prints as its destination, with the runtime's name.
        assert!(
            shown.contains("dev@build.example") && shown.contains("build box"),
            "{shown}"
        );
        assert!(
            !shown.contains("no-ssh") && !shown.contains(".smithagents"),
            "{shown}"
        );
    }

    let mut local = LinkConfig::new(
        "/path/to/home".into(),
        "/path/to/smithagentsd".into(),
        VERSION.into(),
    );
    assert_eq!(
        (local.backoff_min, local.backoff_max),
        (Duration::from_millis(500), Duration::from_secs(10))
    );
    assert_eq!(local.home(), Some(std::path::Path::new("/path/to/home")));
    assert!(local.spawn_mut().is_some());
    let DaemonPlace::Local { daemon_bin, .. } = &local.daemon else {
        panic!("not a local daemon: {:?}", local.daemon);
    };
    assert_eq!(daemon_bin, std::path::Path::new("/path/to/smithagentsd"));
}

#[tokio::test]
async fn final_failures_stop_the_link_and_transient_ones_retry() {
    let this = DaemonVersion::this_build();
    let older = DaemonVersion {
        protocol: PROTOCOL - 1,
        ..this.clone()
    };
    // What the check answers, what the start answers, the sentence, its
    // kind, and all that is ever asked.
    type Case = (
        Result<smithagents_client::remote::CheckReport, RemoteError>,
        Option<Result<DaemonInfo, RemoteError>>,
        String,
        LinkErrorKind,
        Vec<Asked>,
    );
    let finals: Vec<Case> = vec![
        (
            Ok(check_report(DaemonFound::Missing, None)),
            None,
            "SmithAgents is not installed on build box.".into(),
            LinkErrorKind::NotInstalled,
            vec![Asked::Check],
        ),
        (
            Ok(check_report(DaemonFound::Unusable, None)),
            None,
            "The SmithAgents daemon on build box cannot be used by this app.".into(),
            LinkErrorKind::NotInstalled,
            vec![Asked::Check],
        ),
        (
            Ok(check_report(DaemonFound::Found(older.clone()), None)),
            None,
            format!(
                "build box runs an older SmithAgents daemon ({VERSION}, protocol {}; this app \
                 needs {VERSION}, protocol {PROTOCOL}).",
                PROTOCOL - 1
            ),
            LinkErrorKind::Older,
            vec![Asked::Check],
        ),
        (
            Err(RemoteError::SshMissing),
            None,
            "The ssh program was not found on this computer.".into(),
            LinkErrorKind::StartFailed,
            vec![Asked::Check],
        ),
        (
            Err(RemoteError::NoCheck),
            None,
            "dev@build.example answered, but SmithAgents could not run its check there. It \
             needs a POSIX sh on that machine."
                .into(),
            LinkErrorKind::StartFailed,
            vec![Asked::Check],
        ),
        (
            not_running(),
            Some(Err(RemoteError::DidNotStart {
                exit: Some(1),
                log: vec!["starting".into(), "boom: no database".into()],
            })),
            "The daemon did not start on build box.\nboom: no database".into(),
            LinkErrorKind::StartFailed,
            vec![Asked::Check, Asked::Start],
        ),
        (
            not_running(),
            Some(Err(RemoteError::PortInUse { port: 7443 })),
            "Port 7443 is already in use on build box. Choose another HTTPS port for this \
             runtime."
                .into(),
            LinkErrorKind::StartFailed,
            vec![Asked::Check, Asked::Start],
        ),
    ];
    let mut stopped = Vec::new();
    for (check, start, sentence, kind, asked) in finals {
        let remote = ScriptedRemote::new(scripted_config(None, Some("127.0.0.1")));
        remote.answer_checks(vec![check]);
        if let Some(start) = start {
            remote.answer_starts(vec![start]);
        }
        let (link, rx) = DaemonLink::start(scripted_link(&remote)).expect("daemon link started");
        stopped.push((link, rx, remote, sentence, kind, asked));
    }
    for (link, rx, _, sentence, kind, _) in &mut stopped {
        // The failure is recorded before `Reconnecting` is sent.
        assert_eq!(
            next(rx, "reconnecting").await,
            Action::ConnectionChanged(Connection::Reconnecting)
        );
        let failure = link.last_failure();
        assert_eq!(
            failure,
            Some(LinkFailure::Stopped {
                message: sentence.clone(),
                kind: *kind
            })
        );
        // An error banner, whatever the connection's state.
        assert_eq!(
            banner_text("build box", &Connection::Reconnecting, failure.as_ref()).as_deref(),
            Some(sentence.as_str())
        );
    }
    // A second, where the backoff is 50 to 200 ms: none asks again.
    tokio::time::sleep(Duration::from_secs(1)).await;
    for (link, _, remote, sentence, _, asked) in stopped {
        assert_eq!(remote.asked(), asked, "{sentence}");
        assert!(link.connection_info().is_none());
        drop_promptly(link).await;
    }

    // Each transient failure: its sentence, and the link asks again.
    let lockfile = DaemonInfo {
        pid: 4242,
        port: 50123,
        token: "a-token-for-the-test".into(),
        version: VERSION.into(),
        tls: None,
    };
    let transients = [
        (
            Err(RemoteError::SshFailed {
                last_line: "Connection timed out".into(),
            }),
            Forwards::AsAsked,
            "SSH to dev@build.example failed: Connection timed out",
        ),
        (
            Err(RemoteError::SshFailed {
                last_line: "ssh could not be started: Too many open files (os error 24)".into(),
            }),
            Forwards::AsAsked,
            "SSH to dev@build.example failed: ssh could not be started: Too many open files \
             (os error 24)",
        ),
        (
            Err(RemoteError::SshTimedOut),
            Forwards::AsAsked,
            "SSH to dev@build.example did not answer in time.",
        ),
        (
            running(&lockfile),
            Forwards::Fails(RemoteError::ForwardFailed {
                last_line: "channel 0: open failed".into(),
            }),
            "The SSH port-forward to dev@build.example failed: channel 0: open failed",
        ),
    ];
    for (check, forwards, sentence) in transients {
        let remote = ScriptedRemote::new(scripted_config(None, Some("127.0.0.1")));
        remote.answer_checks(vec![check]);
        remote.forward_as(forwards);
        let (link, mut rx) =
            DaemonLink::start(scripted_link(&remote)).expect("daemon link started");
        assert_eq!(
            next(&mut rx, "reconnecting").await,
            Action::ConnectionChanged(Connection::Reconnecting)
        );
        assert_eq!(
            link.last_failure(),
            Some(LinkFailure::Other {
                message: sentence.into(),
                kind: LinkErrorKind::Unreachable
            })
        );
        until_true("the check asked again", || remote.times(Asked::Check) >= 2).await;
        drop_promptly(link).await;
    }

    // A daemon that does not answer: nothing but the headline for the first
    // two in a row, then its sentence; asked again all the while.
    let remote = ScriptedRemote::new(scripted_config(None, Some("127.0.0.1")));
    let nothing_there = DaemonInfo {
        port: free_port(),
        ..lockfile
    };
    remote.answer_checks(vec![running(&nothing_there)]);
    let (link, _rx) = DaemonLink::start(scripted_link(&remote)).expect("daemon link started");
    let not_answering = Some(LinkFailure::Other {
        message: "The daemon on build box is not answering.".into(),
        kind: LinkErrorKind::Unreachable,
    });
    until_true("the third in a row", || {
        link.last_failure() == not_answering
    })
    .await;
    let checks = remote.times(Asked::Check);
    until_true("the check asked again", || {
        remote.times(Asked::Check) > checks
    })
    .await;
    drop_promptly(link).await;
}

#[tokio::test]
async fn a_daemon_still_starting_is_asked_again_then_the_link_stops() {
    let still = Err(RemoteError::DidNotStart {
        exit: None,
        log: vec!["migrating the store".into()],
    });
    // Within its patience: asked again and again, with nothing shown but
    // the headline.
    let remote = ScriptedRemote::new(scripted_config(None, Some("127.0.0.1")));
    remote.answer_checks(vec![not_running()]);
    remote.answer_starts(vec![still.clone()]);
    let mut cfg = scripted_link(&remote);
    cfg.still_starting = Duration::from_secs(3600);
    let (link, _rx) = DaemonLink::start(cfg).expect("daemon link started");
    until_true("three starts", || remote.times(Asked::Start) >= 3).await;
    assert_eq!(
        link.last_failure(),
        Some(LinkFailure::Other {
            message: String::new(),
            kind: LinkErrorKind::StartFailed
        })
    );
    assert_eq!(
        banner_text(
            "build box",
            &Connection::Reconnecting,
            link.last_failure().as_ref()
        )
        .as_deref(),
        Some("Reconnecting to the daemon on build box…")
    );
    drop_promptly(link).await;

    // Its patience spent: the sentence with the log's last line, and the
    // link asks nothing more.
    let remote = ScriptedRemote::new(scripted_config(None, Some("127.0.0.1")));
    remote.answer_checks(vec![not_running()]);
    remote.answer_starts(vec![still]);
    let mut cfg = scripted_link(&remote);
    cfg.still_starting = Duration::ZERO;
    let (link, mut rx) = DaemonLink::start(cfg).expect("daemon link started");
    assert_eq!(
        next(&mut rx, "reconnecting").await,
        Action::ConnectionChanged(Connection::Reconnecting)
    );
    assert_eq!(
        link.last_failure(),
        Some(LinkFailure::Stopped {
            message: "The daemon did not start on build box.\nmigrating the store".into(),
            kind: LinkErrorKind::StartFailed
        })
    );
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(remote.asked(), [Asked::Check, Asked::Start]);
    drop_promptly(link).await;
}

#[tokio::test]
async fn an_ssh_link_connects_through_the_relay_and_says_the_path() {
    let fake = FakeRemote::new();
    let remote = Arc::new(SshRemote::new(fake.config(https_on(0))));
    let cfg = remote_config(remote);
    let shown_config = format!("{cfg:?}");
    let (link, mut rx) = DaemonLink::start(cfg).expect("daemon link started");
    // A daemon still starting after the start's 10 s is asked again.
    let mut actions = Vec::new();
    within_patience("connected", async {
        loop {
            let action = rx.recv().await.expect("link closed");
            let connected = action == Action::ConnectionChanged(Connection::Connected);
            actions.push(action);
            if connected {
                break;
            }
        }
    })
    .await;
    let info = read_lockfile(&fake.daemon_home()).unwrap().unwrap();
    let tls = info.tls.clone().expect("the daemon serves HTTPS");

    // The connect that succeeded, in order.
    let from = actions
        .iter()
        .rposition(|a| matches!(a, Action::Snapshot { .. }))
        .expect("a snapshot");
    let kinds: Vec<&str> = actions[from..].iter().map(kind_of).collect();
    assert_eq!(
        kinds,
        [
            "Snapshot",
            "IntentsLoaded",
            "AgentDefaultsLoaded",
            "FeedbackSettingsLoaded",
            "LimitsLoaded",
            "PluginsLoaded",
            "SecretsLoaded",
            "SignInsLoaded",
            "ProgramsLoaded",
            "DaemonHostLoaded",
            "DataPathChanged",
            "Connected"
        ],
        "{:?}",
        actions.iter().map(kind_of).collect::<Vec<_>>()
    );
    let Action::DaemonHostLoaded(Some(host)) = &actions[from + 9] else {
        panic!("no host: {:?}", actions[from + 9]);
    };
    assert_eq!(
        (host.os.as_str(), host.arch.as_str()),
        (std::env::consts::OS, std::env::consts::ARCH)
    );
    assert_eq!(
        actions[from + 10],
        Action::DataPathChanged(Some(PathInUse::Https {
            host: "127.0.0.1".into(),
            port: tls.port
        }))
    );

    // The chat tabs get the relay's port, not the daemon's own, and the
    // daemon's token: they reach the daemon through it.
    let (port, token) = link.connection_info().unwrap();
    assert!(
        port != info.port && port != tls.port,
        "the daemon's own port"
    );
    assert_eq!(token, info.token);
    let page = Client::new(&DaemonInfo {
        port,
        ..info.clone()
    });
    assert_eq!(page.health().await.unwrap().pid, info.pid);

    // Commands go through the link.
    let folder = fake.scratch().join("project");
    std::fs::create_dir_all(&folder).unwrap();
    let repo = link
        .add_repo(&folder, AddSourceControl::None)
        .await
        .unwrap();
    let agent = link.create_agent(repo.id).await.unwrap();
    assert_eq!(agent.repo_id, repo.id);

    // No token in what the link shows.
    for shown in actions
        .iter()
        .map(|a| format!("{a:?}"))
        .chain([shown_config, format!("{:?}", link.last_failure())])
    {
        assert!(!shown.contains(info.token.expose()), "the token is shown");
    }
    drop_promptly(link).await;
}

#[tokio::test]
async fn a_remote_events_stream_silent_for_its_limit_counts_as_dropped() {
    // The daemon pings its events sockets every 20 s: with a limit of
    // 300 ms, a quiet daemon's stream is silent for longer than that, and
    // the link connects again as for a dropped connection. Over pinned
    // HTTPS that reconnect makes no SSH call; over the forward, a check.
    let fake = FakeRemote::new();
    for https in [https_on(0), None] {
        let mut cfg = remote_config(Arc::new(SshRemote::new(fake.config(https))));
        cfg.events_silence = Duration::from_millis(300);
        let (link, mut rx) = DaemonLink::start(cfg).expect("daemon link started");
        within_patience(
            "connected",
            until_on(&mut rx, Action::ConnectionChanged(Connection::Connected)),
        )
        .await;
        let calls = fake.ssh().calls().len();
        until(&mut rx, "Reconnecting", |a| {
            (*a == Action::ConnectionChanged(Connection::Reconnecting)).then_some(())
        })
        .await;
        until(&mut rx, "a fresh snapshot", |a| {
            matches!(a, Action::Snapshot { .. }).then_some(())
        })
        .await;
        let info = read_lockfile(&fake.daemon_home()).unwrap().unwrap();
        let path = match https {
            Some(_) => PathInUse::Https {
                host: "127.0.0.1".into(),
                port: info.tls.as_ref().unwrap().port,
            },
            // The same daemon, started with HTTPS by the first round: it
            // still listens there.
            None => PathInUse::PortForward(ForwardReason::Always {
                still_listens: info.tls.as_ref().map(|tls| tls.port),
            }),
        };
        loads_then_connected_on(&mut rx, Some(path)).await;
        let after = fake.ssh().calls();
        match https {
            Some(_) => assert_eq!(after.len(), calls, "an SSH call over HTTPS"),
            None => {
                assert!(after.len() > calls, "no check over the forward");
                assert!(
                    after[calls..]
                        .iter()
                        .all(|call| !call.iter().any(|a| a == "-N")),
                    "a new forward was opened"
                );
            }
        }
        drop_promptly(link).await;
    }
}

/// Receives until `action`.
async fn until_on(rx: &mut Receiver<Action>, action: Action) {
    while rx.recv().await.expect("link closed") != action {}
}

#[tokio::test]
async fn a_limits_read_that_finds_the_connection_closed_makes_the_link_connect_again() {
    // As a command's: through a relay the events socket can go on while new
    // connections fail. The limits status is read every 100 ms.
    let (_home, switch, remote, _) = behind_a_switch().await;
    let mut cfg = scripted_link(&remote);
    cfg.limits_first = Duration::from_millis(100);
    cfg.limits_interval = Duration::from_millis(100);
    let (link, mut rx) = DaemonLink::start(cfg).expect("daemon link started");
    until(&mut rx, "connected", |a| {
        (*a == Action::ConnectionChanged(Connection::Connected)).then_some(())
    })
    .await;
    switch.close_new();
    until(&mut rx, "Reconnecting", |a| {
        (*a == Action::ConnectionChanged(Connection::Reconnecting)).then_some(())
    })
    .await;
    switch.carry();
    until(&mut rx, "connected again", |a| {
        (*a == Action::ConnectionChanged(Connection::Connected)).then_some(())
    })
    .await;
    drop_promptly(link).await;
}

#[tokio::test]
async fn a_daemon_still_starting_shows_the_first_answers_log_line() {
    // Each start while the daemon is still starting launches another, which
    // exits and adds its own line to the log: the line shown is the one of
    // the first answer of the streak, the starting daemon's.
    let remote = ScriptedRemote::new(scripted_config(None, Some("127.0.0.1")));
    remote.answer_checks(vec![not_running()]);
    let still = |log: &[&str]| {
        Err(RemoteError::DidNotStart {
            exit: None,
            log: log.iter().map(|line| line.to_string()).collect(),
        })
    };
    remote.answer_starts(vec![
        still(&["migrating the store"]),
        still(&[
            "migrating the store",
            "smithagentsd: another daemon is already running for /path/to/home/.smithagents",
        ]),
    ]);
    let mut cfg = scripted_link(&remote);
    cfg.still_starting = Duration::from_millis(300);
    let (link, _rx) = DaemonLink::start(cfg).expect("daemon link started");
    let stopped = Some(LinkFailure::Stopped {
        message: "The daemon did not start on build box.\nmigrating the store".into(),
        kind: LinkErrorKind::StartFailed,
    });
    until_true("the link to stop", || {
        matches!(link.last_failure(), Some(LinkFailure::Stopped { .. }))
    })
    .await;
    assert_eq!(link.last_failure(), stopped);
    assert!(remote.times(Asked::Start) >= 2, "asked once");
    drop_promptly(link).await;
}

#[tokio::test]
async fn a_stopped_link_keeps_its_relay_port_and_holds_nothing_else() {
    // Connected, then the daemon goes and its program with it: the next
    // check finds none, and the link stops. The chat pages still send the
    // token to the relay's port, so it stays this process's, and carries
    // nothing, until the link is dropped.
    for https in [https_on(0), None] {
        let fake = FakeRemote::new();
        let config = fake.config(https);
        // The daemon is started there first, and its port (HTTPS, or the
        // loopback one the forward reaches) is put behind a Switch, which
        // counts every connection that comes to it.
        let started = start_patiently(&SshRemote::new(config.clone())).await;
        let (switch, through) = match &started.tls {
            Some(tls) => {
                let switch = Switch::start(tls.port).await;
                let tls = TlsEndpoint {
                    port: switch.port,
                    ..tls.clone()
                };
                let through = DaemonInfo {
                    tls: Some(tls),
                    ..started.clone()
                };
                (switch, through)
            }
            None => {
                let switch = Switch::start(started.port).await;
                let through = DaemonInfo {
                    port: switch.port,
                    ..started.clone()
                };
                (switch, through)
            }
        };
        std::fs::write(
            lockfile_path(&fake.daemon_home()),
            serde_json::to_string(&through).unwrap(),
        )
        .unwrap();
        let cfg = remote_config(Arc::new(SshRemote::new(config)));
        let (link, mut rx) = DaemonLink::start(cfg).expect("daemon link started");
        within_patience(
            "connected",
            until_on(&mut rx, Action::ConnectionChanged(Connection::Connected)),
        )
        .await;
        assert!(
            switch.accepted() > 0,
            "the link did not go through the Switch"
        );
        let (relay, _) = link.connection_info().unwrap();
        fake.remove_daemon();
        let home = fake.daemon_home();
        tokio::task::spawn_blocking(move || common::stop_daemon(&home))
            .await
            .unwrap();
        until_true("the link to stop", || {
            matches!(link.last_failure(), Some(LinkFailure::Stopped { .. }))
        })
        .await;
        assert_eq!(
            link.last_failure(),
            Some(LinkFailure::Stopped {
                message: "SmithAgents is not installed on build box.".into(),
                kind: LinkErrorKind::NotInstalled
            })
        );

        // The relay's port is still bound here.
        assert!(
            std::net::TcpListener::bind(("127.0.0.1", relay)).is_err(),
            "the relay's port was let go of"
        );
        // A page's request through it reaches nothing that stood for the
        // daemon's port.
        let before = switch.accepted();
        let page = Client::new(&DaemonInfo {
            port: relay,
            ..through.clone()
        });
        let answer = tokio::time::timeout(WAIT, page.health()).await;
        assert!(matches!(answer, Ok(Err(_))), "{answer:?}");
        assert_eq!(
            switch.accepted(),
            before,
            "the daemon's old port was reached"
        );

        // No ssh is left running, and no forward's folder.
        let calls = fake.ssh().calls();
        for n in 0..calls.len() {
            if let Some(pid) = fake.ssh().pid(n) {
                until_true("an ssh to end", || !pid_alive(pid)).await;
            }
        }
        for call in &calls {
            if let Some(at) = call.iter().position(|a| a == "-L") {
                let spec = &call[at + 1];
                let socket = spec.rsplitn(3, ':').nth(2).expect("<socket>:<host>:<port>");
                let folder = std::path::Path::new(socket).parent().unwrap();
                // The folder is removed on a blocking thread once the
                // forward's ssh has been seen to end, so it can go a moment
                // after the ssh's end shows here.
                until_true("a forward's folder to go", || !folder.exists()).await;
            }
        }
        assert_eq!(
            calls.iter().any(|call| call.iter().any(|a| a == "-N")),
            https.is_none(),
            "a forward only on the forward path"
        );

        drop_promptly(link).await;
        drop(bind_once_freed(relay).await);
    }
}

/// `port` bound on the loopback address again, once the socket that held
/// it here was dropped. The system handed it out and it has just been
/// freed, so any other socket of this computer can take it in between: it
/// is asked again every 20 ms for two seconds, and only then does the test
/// fail, saying what held it as far as that can be told (a listener
/// answers a connection; a connection's own end does not).
async fn bind_once_freed(port: u16) -> std::net::TcpListener {
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        match std::net::TcpListener::bind(("127.0.0.1", port)) {
            Ok(listener) => return listener,
            Err(_) if Instant::now() < deadline => {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            Err(e) => {
                let at = std::net::SocketAddr::from(([127, 0, 0, 1], port));
                let holder = match std::net::TcpStream::connect_timeout(&at, WAIT) {
                    Ok(_) => "a listener, which answered a connection",
                    Err(_) => "no listener: a connection's own end, or a socket not listening",
                };
                panic!("the relay's port is free once the link is dropped: {e}; it is held by {holder}");
            }
        }
    }
}

/// The lockfile of the daemon `remote` starts, asked again while it is
/// still starting, a minute at most.
async fn start_patiently(remote: &SshRemote) -> DaemonInfo {
    let deadline = Instant::now() + READY_PATIENCE;
    loop {
        match within_patience("the start", remote.start()).await {
            Ok(info) => return info,
            Err(RemoteError::DidNotStart { exit: None, .. }) if Instant::now() < deadline => {}
            Err(e) => panic!("the daemon did not start: {e:?}"),
        }
    }
}

/// The name of an action's variant (or `Connected`).
fn kind_of(action: &Action) -> &'static str {
    match action {
        Action::Snapshot { .. } => "Snapshot",
        Action::IntentsLoaded(_) => "IntentsLoaded",
        Action::AgentDefaultsLoaded(_) => "AgentDefaultsLoaded",
        Action::FeedbackSettingsLoaded(_) => "FeedbackSettingsLoaded",
        Action::LimitsLoaded(_) => "LimitsLoaded",
        Action::LimitsUnknown => "LimitsUnknown",
        Action::PluginsLoaded { .. } => "PluginsLoaded",
        Action::PluginsUnknown => "PluginsUnknown",
        Action::SecretsLoaded(_) => "SecretsLoaded",
        Action::SecretsUnknown => "SecretsUnknown",
        Action::SignInsLoaded(_) => "SignInsLoaded",
        Action::SignInsUnknown => "SignInsUnknown",
        Action::ProgramsLoaded(_) => "ProgramsLoaded",
        Action::ProgramsUnknown => "ProgramsUnknown",
        Action::DaemonHostLoaded(_) => "DaemonHostLoaded",
        Action::DataPathChanged(_) => "DataPathChanged",
        Action::ConnectionChanged(Connection::Connected) => "Connected",
        Action::ConnectionChanged(_) => "ConnectionChanged",
        _ => "other",
    }
}

async fn within_patience<T>(what: &str, fut: impl Future<Output = T>) -> T {
    tokio::time::timeout(READY_PATIENCE, fut)
        .await
        .unwrap_or_else(|_| panic!("timed out waiting for {what}"))
}

/// A port on 127.0.0.1 that nothing listens on: bound by the system's
/// choice, then closed.
fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

/// A link on the forward to a daemon this test started on this computer,
/// with a [`Switch`] standing for what answers the remote's port, between
/// the forward and the daemon. Returns the home (it stops the daemon on
/// drop), the switch, the scripted remote, and the lockfile it names.
async fn behind_a_switch() -> (TestHome, Switch, Arc<ScriptedRemote>, DaemonInfo) {
    let home = TestHome::new();
    let info = local_daemon(&home).await;
    let switch = Switch::start(info.port).await;
    let lockfile = DaemonInfo {
        port: switch.port,
        ..info
    };
    let remote = ScriptedRemote::new(scripted_config(None, Some("127.0.0.1")));
    remote.answer_checks(vec![running(&lockfile)]);
    (home, switch, remote, lockfile)
}

#[tokio::test]
async fn the_link_pauses_the_forward_the_moment_its_events_stream_ends() {
    let (_home, switch, remote, lockfile) = behind_a_switch().await;
    let mut cfg = scripted_link(&remote);
    // After the loss, a wait that outlasts the test: nothing connects again.
    cfg.backoff_min = Duration::from_secs(3600);
    cfg.backoff_max = Duration::from_secs(3600);
    let (link, mut rx) = DaemonLink::start(cfg).expect("daemon link started");
    until(&mut rx, "a snapshot", |a| {
        matches!(a, Action::Snapshot { .. }).then_some(())
    })
    .await;
    loads_then_connected_on(
        &mut rx,
        Some(PathInUse::PortForward(ForwardReason::Always {
            still_listens: None,
        })),
    )
    .await;
    let (relay, _) = link.connection_info().unwrap();
    assert_eq!(remote.asked(), [Asked::Check, Asked::Forward(switch.port)]);

    // The daemon is gone and another process took its port: the events
    // stream ends.
    switch.take_over();
    until(&mut rx, "Reconnecting", |a| {
        (*a == Action::ConnectionChanged(Connection::Reconnecting)).then_some(())
    })
    .await;
    // A page that holds the token asks through the relay: it reaches
    // nothing until the next connect has finished.
    let page = Client::new(&DaemonInfo {
        port: relay,
        ..lockfile
    });
    let answer = tokio::time::timeout(WAIT, page.health()).await;
    assert_eq!(switch.refused(), 0, "what took the port was sent a request");
    assert!(
        matches!(answer, Ok(Err(_))),
        "the relay did not close it: {answer:?}"
    );
    assert_eq!(remote.open_forwards(), 1, "the forward is kept");
    assert_eq!(
        remote.asked(),
        [Asked::Check, Asked::Forward(switch.port)],
        "asked again during the wait"
    );
    drop_promptly(link).await;
    assert_eq!(remote.open_forwards(), 0, "the forward went with the link");
}

/// A remote link whose session ends soon after its connect (a daemon that
/// drops each events stream at once) waits longer each time, as after a
/// failed connect; a session that stayed connected for `steady` resets the
/// wait.
#[tokio::test]
async fn a_session_that_ends_at_once_waits_longer_each_time() {
    let ms = Duration::from_millis;
    let (_home, switch, remote, lockfile) = behind_a_switch().await;
    switch.end_each_events_socket();
    let mut cfg = scripted_link(&remote);
    (cfg.backoff_min, cfg.backoff_max) = (ms(100), Duration::from_secs(2));
    cfg.steady = Duration::from_secs(3600);
    let (link, mut rx) = DaemonLink::start(cfg).expect("daemon link started");
    until_true("four checks", || remote.times(Asked::Check) >= 4).await;
    let gaps = check_gaps(&remote);
    // Each of the first three sessions connected before it ended: the waits
    // are not those of failed connects.
    let mut connected = 0;
    while let Ok(action) = rx.try_recv() {
        connected += usize::from(action == Action::ConnectionChanged(Connection::Connected));
    }
    assert!(connected >= 3, "{connected} sessions connected");
    assert!(gaps[0] >= ms(100), "{gaps:?}");
    assert!(gaps[1] >= ms(200), "{gaps:?}");
    assert!(gaps[2] >= ms(400), "{gaps:?}");
    drop_promptly(link).await;

    // A second link, steady after 300 ms. Five checks that fail first
    // double its wait to 3.2 s; then a session of more than 300 ms ends,
    // and the next wait is back to 100 ms. The two are far apart: the wait
    // is measured from before the session ends, so it holds the time the
    // link takes to notice the end too, which a busy machine stretches.
    switch.carry();
    let remote = ScriptedRemote::new(scripted_config(None, Some("127.0.0.1")));
    let timed_out = || Err(RemoteError::SshTimedOut);
    remote.answer_checks(vec![
        timed_out(),
        timed_out(),
        timed_out(),
        timed_out(),
        timed_out(),
        running(&lockfile),
    ]);
    let mut cfg = scripted_link(&remote);
    (cfg.backoff_min, cfg.backoff_max) = (ms(100), Duration::from_secs(10));
    cfg.steady = ms(300);
    let (link, mut rx) = DaemonLink::start(cfg).expect("daemon link started");
    until(&mut rx, "connected", |a| {
        (*a == Action::ConnectionChanged(Connection::Connected)).then_some(())
    })
    .await;
    let gaps = check_gaps(&remote);
    assert!(gaps[4] >= ms(1600), "{gaps:?}");
    tokio::time::sleep(ms(400)).await;
    let ended = Instant::now();
    switch.take_over();
    until(&mut rx, "Reconnecting", |a| {
        (*a == Action::ConnectionChanged(Connection::Reconnecting)).then_some(())
    })
    .await;
    switch.carry();
    until_true("the check after the session", || {
        remote.times(Asked::Check) >= 7
    })
    .await;
    let wait = check_times(&remote)[6] - ended;
    assert!(wait >= ms(100) && wait < ms(1600), "{wait:?}");
    drop_promptly(link).await;
}

#[tokio::test]
async fn a_request_that_finds_the_connection_closed_makes_the_link_connect_again() {
    let (_home, switch, remote, _) = behind_a_switch().await;
    let mut cfg = scripted_link(&remote);
    // Only the command's request is made while the switch closes.
    cfg.limits_first = Duration::from_secs(3600);
    cfg.limits_interval = Duration::from_secs(3600);
    let (link, mut rx) = DaemonLink::start(cfg).expect("daemon link started");
    until(&mut rx, "connected", |a| {
        (*a == Action::ConnectionChanged(Connection::Connected)).then_some(())
    })
    .await;

    // New connections to the daemon's port are closed, as a full HTTPS
    // listener closes them; the events socket goes on.
    switch.close_new();
    let failed = link.feedback_targets().await;
    assert!(
        matches!(
            failed,
            Err(LinkError::Client(
                ClientError::Connect(_) | ClientError::Transport(_)
            ))
        ),
        "{failed:?}"
    );
    until(&mut rx, "Reconnecting", |a| {
        (*a == Action::ConnectionChanged(Connection::Reconnecting)).then_some(())
    })
    .await;

    switch.carry();
    until(&mut rx, "connected again", |a| {
        (*a == Action::ConnectionChanged(Connection::Connected)).then_some(())
    })
    .await;
    assert!(link.feedback_targets().await.is_ok());
    drop_promptly(link).await;
}

#[tokio::test]
async fn a_link_dropped_during_a_connect_leaves_nothing_behind() {
    // Its forward takes the health's connection and answers nothing: each
    // connect waits there for the health's 5 s, with a backoff of 50 to
    // 200 ms between, so the link is dropped while a connect waits on it.
    let remote = ScriptedRemote::new(scripted_config(None, Some("127.0.0.1")));
    remote.answer_checks(vec![running(&DaemonInfo {
        pid: 4242,
        port: free_port(),
        token: "a-token-for-the-test".into(),
        version: VERSION.into(),
        tls: None,
    })]);
    remote.silence_forwards(true);
    let (link, _rx) = DaemonLink::start(scripted_link(&remote)).expect("daemon link started");
    until_true("the forward", || remote.open_forwards() == 1).await;
    drop_promptly(link).await;
    assert_eq!(remote.open_forwards(), 0, "a forward is left");

    // An ssh call in flight (the check hangs) is killed, not waited for.
    let fake = FakeRemote::without_daemon();
    fake.ssh().hang();
    let remote = Arc::new(SshRemote::new(fake.config(None)));
    let (link, _rx) = DaemonLink::start(remote_config(remote)).expect("daemon link started");
    until_true("the check", || fake.ssh().hang_pid().is_some()).await;
    let hanging = fake.ssh().hang_pid().unwrap();
    assert_eq!(fake.ssh().calls().len(), 1, "the check alone");
    drop_promptly(link).await;
    let deadline = Instant::now() + READY_PATIENCE;
    while pid_alive(hanging) {
        if Instant::now() >= deadline {
            // This test's own fake-ssh.
            if let Some(pid) = i32::try_from(hanging)
                .ok()
                .and_then(rustix::process::Pid::from_raw)
            {
                let _ = rustix::process::kill_process(pid, rustix::process::Signal::KILL);
            }
            panic!("the check's ssh was not stopped");
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

#[tokio::test]
async fn the_run_commands_reach_the_daemons_routes() {
    use smithagents_app::link::ToolCommands;
    use smithagents_core::action::{RunApproval, RunFilter, StartRunsRequest};
    use smithagents_core::ids::{ActionBatchId, ActionRunId};

    let home = TestHome::new();
    let (link, _rx) = connected(&home).await;
    let code = |error: LinkError| match error {
        LinkError::Client(ClientError::Api { code, message, .. }) => {
            // The sentence is shown to people: it must come with the code.
            assert!(!message.is_empty(), "{code} came without a sentence");
            code
        }
        other => panic!("expected the daemon's refusal, got {other:?}"),
    };
    let runs = within("the runs", link.action_runs(RunFilter::default()))
        .await
        .unwrap();
    assert!(runs.is_empty());
    let (run, batch) = (ActionRunId::new(), ActionBatchId::new());
    let zeros = "0".repeat(64);
    assert_eq!(
        code(within("a run", link.action_run(run)).await.unwrap_err()),
        "action_run_not_found"
    );
    assert_eq!(
        code(
            within("approve", link.approve_action_run(run, &zeros))
                .await
                .unwrap_err()
        ),
        "action_run_not_found"
    );
    assert_eq!(
        code(
            within("cancel", link.cancel_action_run(run))
                .await
                .unwrap_err()
        ),
        "action_run_not_found"
    );
    let named = vec![RunApproval {
        id: run,
        plan_digest: zeros.clone(),
    }];
    assert_eq!(
        code(
            within("approve a batch", link.approve_action_batch(batch, named))
                .await
                .unwrap_err()
        ),
        "action_batch_not_found"
    );
    assert_eq!(
        code(
            within("cancel a batch", link.cancel_action_batch(batch))
                .await
                .unwrap_err()
        ),
        "action_batch_not_found"
    );
    // The test daemon's built-in Feedback plugin declares no such action.
    let start = StartRunsRequest {
        resource: None,
        targets: Vec::new(),
        inputs: serde_json::json!({}),
    };
    assert_eq!(
        code(
            within(
                "start",
                link.start_action_runs("feedback", "no-such-action", start)
            )
            .await
            .unwrap_err()
        ),
        "action_not_found"
    );
}

#[tokio::test]
async fn the_vocabulary_and_link_commands_reach_the_daemons_routes() {
    use smithagents_app::link::{ToolCommands, VocabularyCommands, VocabularySaved};
    use smithagents_core::overrides::{PluginVocabulary, VocabularyOverrides};

    let home = TestHome::new();
    let (link, _rx) = connected(&home).await;
    let code = |error: LinkError| match error {
        LinkError::Client(ClientError::Api { code, message, .. }) => {
            // The sentence is shown to people: it must come with the code.
            assert!(!message.is_empty(), "{code} came without a sentence");
            code
        }
        other => panic!("expected the daemon's refusal, got {other:?}"),
    };
    let none = VocabularyOverrides::default();
    assert_eq!(
        within("read", link.plugin_vocabulary("feedback"))
            .await
            .unwrap(),
        PluginVocabulary::default()
    );
    let words = within("vocabulary", link.host_vocabulary()).await.unwrap();
    assert!(words
        .roles
        .iter()
        .any(|r| r.name == "status" && r.types == ["enum"]));
    assert_eq!(words.categories, ["todo", "doing", "done", "dropped"]);
    // The words the fake catalog of the other tests serves are the daemon's.
    assert_eq!(words, common::vocabulary::host_vocabulary());
    assert_eq!(
        code(
            within("links", link.record_links("feedback", "issue", "a/b#c"))
                .await
                .unwrap_err()
        ),
        "resource_not_found"
    );
    let team: VocabularyOverrides =
        serde_json::from_value(serde_json::json!({"resources": [{"kind": "issue",
        "fields": [{"key": "team", "label": "Team", "type": "text"}]}]}))
        .unwrap();
    // Read equals expected, so it is sent, and refused whole.
    assert_eq!(
        code(
            within(
                "save",
                link.save_plugin_vocabulary("feedback", none.clone(), team.clone())
            )
            .await
            .unwrap_err()
        ),
        "invalid_vocabulary"
    );
    assert_eq!(
        within(
            "saved",
            link.save_plugin_vocabulary("feedback", none.clone(), none.clone())
        )
        .await
        .unwrap(),
        VocabularySaved::Saved(PluginVocabulary::default())
    );
    assert_eq!(
        code(
            within("unknown", link.plugin_vocabulary("nope"))
                .await
                .unwrap_err()
        ),
        "plugin_not_found"
    );
}

#[tokio::test]
async fn a_save_over_a_set_changed_meanwhile_sends_nothing() {
    use smithagents_app::link::{VocabularyCommands, VocabularySaved};
    use smithagents_core::overrides::{PluginVocabulary, VocabularyOverrides};

    let home = TestHome::new();
    let (link, _rx) = connected(&home).await;
    // The daemon holds none; the caller read `team` and sends `other`. Sent, `other` would be
    // refused whole (`feedback` declares no resource), so `Changed` is proof nothing was sent.
    let team: VocabularyOverrides =
        serde_json::from_value(serde_json::json!({"resources": [{"kind": "issue",
        "fields": [{"key": "team", "label": "Team", "type": "text"}]}]}))
        .unwrap();
    let other: VocabularyOverrides = serde_json::from_value(
        serde_json::json!({"resources": [{"kind": "x", "fields": [{"key": "a", "role": "body"}]}]}),
    )
    .unwrap();
    assert_eq!(
        within(
            "changed",
            link.save_plugin_vocabulary("feedback", team, other)
        )
        .await
        .unwrap(),
        VocabularySaved::Changed(PluginVocabulary::default())
    );
}
