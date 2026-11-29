//! `DaemonLink` against the real `smithagentsd`.

mod common;

use std::future::Future;
use std::time::Duration;

use common::{daemon_bin, fake_claude, init_repo, TestHome};
use smithagents_app::link::{DaemonLink, IntentCommands, LinkConfig, LinkError, LinkErrorKind};
use smithagents_app::model::{Action, Connection};
use smithagents_app::view_models::repo_error_text;
use smithagents_client::{Client, ClientError, SpawnOptions};
use smithagents_core::agent::{AddSourceControl, AgentState, Repo};
use smithagents_core::daemon::{lockfile_path, read_lockfile};
use smithagents_core::event::EventKind;
use smithagents_core::feedback::FeedbackSettings;
use smithagents_core::ids::IntentId;
use smithagents_core::intent::{
    AgentDefaults, CreateIntentRequest, Intent, IntentKind, IntentState, SeedInput,
};
use smithagents_core::limits::{Limits, LimitsStatus};
use smithagents_core::plugin::{PluginState, PluginStatus, ToolInfo};
use tokio::sync::mpsc::Receiver;

const WAIT: Duration = Duration::from_secs(20);

fn config(home: &TestHome) -> LinkConfig {
    let mut config = LinkConfig::new(
        home.path().to_owned(),
        daemon_bin().to_owned(),
        env!("CARGO_PKG_VERSION").to_owned(),
    );
    config.spawn = SpawnOptions {
        args: vec![
            "--claude-bin".into(),
            fake_claude().into(),
            "--idle-timeout-secs".into(),
            "120".into(),
        ],
        env: Vec::new(),
    };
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
);

/// What follows a snapshot: the intent list, the agent defaults, the feedback
/// settings, the limits status, the plugins and their tools, then
/// `Connected`. Returns the six loads.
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
    assert_eq!(
        next(rx, "connected").await,
        Action::ConnectionChanged(Connection::Connected)
    );
    (intents, defaults, feedback, limits, plugins, tools)
}

async fn connected(home: &TestHome) -> (DaemonLink, Receiver<Action>) {
    let (link, mut rx) = DaemonLink::start(config(home));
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
    let (link, mut rx) = DaemonLink::start(config(&home));
    match next(&mut rx, "snapshot").await {
        Action::Snapshot { agents, repos, .. } => {
            assert!(agents.is_empty() && repos.is_empty());
        }
        other => panic!("expected a snapshot, got {other:?}"),
    }
    let (intents, defaults, feedback, limits, plugins, tools) = loads_then_connected(&mut rx).await;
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

    let (_link, mut rx) = DaemonLink::start(config(&home));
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
    let (_link, mut rx) = connected(&home).await;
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
    // The plugins are known, so the link reads the tools again, at once.
    let tools = match next(&mut rx, "the tools").await {
        Action::ToolsLoaded(tools) => tools,
        other => panic!("expected the tools, got {other:?}"),
    };
    assert_eq!(tools, other.tools().await.unwrap());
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
    let (_link, mut rx) = DaemonLink::start(cfg);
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

#[tokio::test]
async fn intent_commands_need_a_connection() {
    let home = TestHome::new();
    let mut cfg = config(&home);
    cfg.daemon_bin = home.scratch().join("no-such-daemon");
    let (link, _rx) = DaemonLink::start(cfg);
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

#[tokio::test]
async fn an_unstartable_daemon_stays_reconnecting_with_an_error_and_drop_is_prompt() {
    let home = TestHome::new();
    let mut cfg = config(&home);
    cfg.daemon_bin = home.scratch().join("no-such-daemon");
    let (link, mut rx) = DaemonLink::start(cfg);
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
    // A folder where the lockfile belongs: the lockfile cannot be read, and
    // the daemon binary has nothing to do with it.
    let home = TestHome::new();
    let lockfile = lockfile_path(home.path());
    std::fs::create_dir_all(&lockfile).unwrap();
    let cfg = config(&home);
    let daemon = cfg.daemon_bin.display().to_string();
    let (link, mut rx) = DaemonLink::start(cfg);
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
    cfg.spawn.env = vec![
        ("FAKE_CLAUDE_SLEEP".into(), "30".into()),
        ("FAKE_CLAUDE_PID_FILE".into(), pid_file.clone().into()),
    ];
    let (_link, mut rx) = DaemonLink::start(cfg);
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
    let (link, mut rx2) = DaemonLink::start(cfg);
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
    let mut cfg = config(&home);
    cfg.daemon_bin = home.scratch().join("no-such-daemon");
    let (link, mut rx) = DaemonLink::start(cfg);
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
    let mut cfg = config(&home);
    cfg.daemon_bin = script;
    let (link, _rx) = DaemonLink::start(cfg);
    within("the sleeper to start", async {
        while std::fs::read_to_string(&pid_file).map_or(true, |t| t.trim().is_empty()) {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;
    drop_promptly(link).await;
}
