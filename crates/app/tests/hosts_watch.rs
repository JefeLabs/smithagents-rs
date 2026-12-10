//! Headless checks of the watch that reads each repository's host for the shell's model: a
//! read at connect, a read again when a repository is added or switched, when the plugins
//! are loaded and when a host plugin's status changes (never for another plugin's), one read
//! at a time with a gap between two, one more read for any number of asks made while one was
//! out, a refusal or a silence that drops what was held, and a connection that drops and
//! keeps what was held.
//!
//! Every shell here is offline and connected, its host commands a [`FakeHosts`]; a wait is
//! the test executor's clock.
//!
//! Kit names are imported one by one: with `test-support` on, a glob import would bring in
//! GPUI's `test` attribute and shadow the built-in `#[test]`.

mod common;

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use chrono::Utc;
use common::hosts::{git_repo, host_plugin_status, ready_host, FakeHosts, ALPHA_REPO};
use common::steps::frame;
use common::ui::open_shell_options;
use gpui_kit::base::Root;
use gpui_kit::{Entity, TestAppContext, WindowHandle};
use smithagents_app::model::{Action, Connection, ShellModel};
use smithagents_app::shell::{Shell, ShellOptions};
use smithagents_app::shell_state::{ShellDispatcher, ShellState};
use smithagents_app::views::hosts_watch::{HOSTS_READ_WAIT, HOSTS_REREAD_GAP};
use smithagents_core::agent::Repo;
use smithagents_core::event::{Event, EventKind};
use smithagents_core::hosts::RepoHost;
use smithagents_core::ids::RepoId;
use smithagents_core::plugin::PluginStatus;

const TIMEOUT: Duration = Duration::from_secs(5);

struct Opened {
    window: WindowHandle<Root>,
    shell: Entity<Shell>,
    state: Entity<ShellState>,
    fake: Rc<FakeHosts>,
}

/// An offline shell, connected, with one repository, whose host commands are `fake` and
/// whose command timeout is `TIMEOUT`.
fn open_with(cx: &mut TestAppContext, fake: Rc<FakeHosts>) -> Opened {
    open_with_timeout(cx, fake, TIMEOUT)
}

/// As [`open_with`], with the given command timeout.
fn open_with_timeout(cx: &mut TestAppContext, fake: Rc<FakeHosts>, timeout: Duration) -> Opened {
    let mut model = ShellModel::new();
    model.apply(Action::Snapshot {
        agents: vec![],
        repos: vec![alpha()],
        latest_seq: 1,
    });
    model.apply(Action::ConnectionChanged(Connection::Connected));
    let (window, shell) = open_shell_options(
        cx,
        ShellOptions {
            model,
            host_commands: Some(fake.clone()),
            command_timeout: Some(timeout),
            ..Default::default()
        },
        (1200., 800.),
    );
    let state = shell.read_with(cx, |shell, _| shell.state().clone());
    frame(cx, window);
    Opened {
        window,
        shell,
        state,
        fake,
    }
}

fn dispatch(cx: &mut TestAppContext, opened: &Opened, action: Action) {
    opened
        .state
        .update(cx, |state, cx| state.dispatch(action, cx));
    frame(cx, opened.window);
}

fn advance(cx: &mut TestAppContext, opened: &Opened, by: Duration) {
    cx.executor().advance_clock(by);
    frame(cx, opened.window);
}

fn held(cx: &mut TestAppContext, opened: &Opened) -> Option<Vec<RepoHost>> {
    opened.shell.read_with(cx, |shell, cx| {
        shell
            .services()
            .hosts
            .read(cx)
            .repo_hosts()
            .map(<[RepoHost]>::to_vec)
    })
}

/// The repository `alpha`, the same id each time, with source control.
fn alpha() -> Repo {
    let id = ALPHA_REPO
        .parse::<RepoId>()
        .unwrap_or_else(|e| panic!("an id: {e}"));
    git_repo(id, "/path/to/alpha")
}

fn plugin_updated(seq: u64, status: PluginStatus) -> Action {
    Action::Event(Event {
        seq,
        at: Utc::now(),
        kind: EventKind::PluginUpdated(status.for_event()),
    })
}

#[gpui_kit::test]
fn the_hosts_are_read_at_connect_and_kept(cx: &mut TestAppContext) {
    let fake = Rc::new(FakeHosts::default());
    let hosts = vec![ready_host(alpha().id, "git.example.com/octo/alpha")];
    fake.answer_hosts(Ok(hosts.clone()));
    let opened = open_with(cx, fake);
    assert_eq!(opened.fake.reads(), 1);
    assert_eq!(held(cx, &opened), Some(hosts));
}

#[gpui_kit::test]
fn an_added_repository_a_switch_and_a_plugins_load_read_them_again(cx: &mut TestAppContext) {
    let opened = open_with(cx, Rc::new(FakeHosts::default()));
    opened.fake.release_hosts(Ok(vec![]));
    frame(cx, opened.window);
    for (n, action) in [
        Action::RepoAdded(alpha()),
        Action::RepoUpdated(alpha()),
        Action::PluginsLoaded {
            plugins: vec![host_plugin_status()],
            tools: vec![],
        },
    ]
    .into_iter()
    .enumerate()
    {
        dispatch(cx, &opened, action);
        advance(cx, &opened, HOSTS_REREAD_GAP);
        assert_eq!(opened.fake.reads(), n + 2);
        opened.fake.release_hosts(Ok(vec![]));
        frame(cx, opened.window);
    }
}

#[gpui_kit::test]
fn only_a_host_plugin_s_update_reads_them_again(cx: &mut TestAppContext) {
    let fake = Rc::new(FakeHosts::default());
    fake.answer_hosts(Ok(vec![]));
    fake.answer_hosts(Ok(vec![]));
    let opened = open_with(cx, fake);
    let mut other = host_plugin_status();
    other.id = "notes".into();
    other.provides = vec!["context".into()];
    dispatch(
        cx,
        &opened,
        Action::PluginsLoaded {
            plugins: vec![host_plugin_status(), other.clone()],
            tools: vec![],
        },
    );
    advance(cx, &opened, HOSTS_REREAD_GAP);
    assert_eq!(opened.fake.reads(), 2);
    dispatch(cx, &opened, plugin_updated(2, other));
    advance(cx, &opened, HOSTS_REREAD_GAP);
    assert_eq!(
        opened.fake.reads(),
        2,
        "another plugin's sync reads nothing"
    );
    dispatch(cx, &opened, plugin_updated(3, host_plugin_status()));
    advance(cx, &opened, HOSTS_REREAD_GAP);
    assert_eq!(opened.fake.reads(), 3);
}

#[gpui_kit::test]
fn a_snapshot_reads_nothing_more(cx: &mut TestAppContext) {
    let fake = Rc::new(FakeHosts::default());
    fake.answer_hosts(Ok(vec![]));
    let opened = open_with(cx, fake);
    dispatch(
        cx,
        &opened,
        Action::Snapshot {
            agents: vec![],
            repos: vec![alpha()],
            latest_seq: 5,
        },
    );
    advance(cx, &opened, HOSTS_REREAD_GAP);
    assert_eq!(opened.fake.reads(), 1);
}

#[gpui_kit::test]
fn asks_while_a_read_is_out_read_once_more_only(cx: &mut TestAppContext) {
    // The connect's read is held.
    let opened = open_with(cx, Rc::new(FakeHosts::default()));
    for _ in 0..3 {
        dispatch(cx, &opened, Action::RepoAdded(alpha()));
    }
    assert_eq!(opened.fake.reads(), 1);
    // The gap is over, but the read is still out: an ask waits for it.
    advance(cx, &opened, HOSTS_REREAD_GAP);
    dispatch(cx, &opened, Action::RepoAdded(alpha()));
    assert_eq!(opened.fake.reads(), 1, "no second read while one is out");
    opened.fake.release_hosts(Ok(vec![]));
    advance(cx, &opened, HOSTS_REREAD_GAP);
    assert_eq!(opened.fake.reads(), 2);
    opened.fake.release_hosts(Ok(vec![]));
    advance(cx, &opened, HOSTS_REREAD_GAP);
    assert_eq!(opened.fake.reads(), 2, "the four asks made one read");
}

#[gpui_kit::test]
fn a_refused_read_drops_the_hosts_until_the_next_ask(cx: &mut TestAppContext) {
    let fake = Rc::new(FakeHosts::default());
    fake.answer_hosts(Ok(vec![ready_host(
        alpha().id,
        "git.example.com/octo/alpha",
    )]));
    fake.answer_hosts(Err(FakeHosts::api_error(
        503,
        "store_unavailable",
        "the store is busy",
    )));
    let opened = open_with(cx, fake);
    dispatch(cx, &opened, Action::RepoAdded(alpha()));
    advance(cx, &opened, HOSTS_REREAD_GAP);
    assert_eq!(held(cx, &opened), None);
    advance(cx, &opened, HOSTS_READ_WAIT);
    assert_eq!(
        opened.fake.reads(),
        2,
        "a refusal is not tried again by itself"
    );
}

#[gpui_kit::test]
fn a_read_waits_past_the_command_timeout_up_to_its_own(cx: &mut TestAppContext) {
    let opened = open_with(cx, Rc::new(FakeHosts::default()));
    advance(cx, &opened, TIMEOUT + Duration::from_secs(1));
    let hosts = vec![ready_host(alpha().id, "git.example.com/octo/alpha")];
    opened.fake.release_hosts(Ok(hosts.clone()));
    frame(cx, opened.window);
    assert_eq!(held(cx, &opened), Some(hosts));
    dispatch(cx, &opened, Action::RepoAdded(alpha()));
    advance(cx, &opened, HOSTS_REREAD_GAP + HOSTS_READ_WAIT);
    assert_eq!(
        held(cx, &opened),
        None,
        "no answer in its wait drops what was held"
    );
}

#[gpui_kit::test]
fn a_read_waits_a_command_timeout_longer_than_its_own_wait(cx: &mut TestAppContext) {
    let long = HOSTS_READ_WAIT + Duration::from_secs(10);
    let opened = open_with_timeout(cx, Rc::new(FakeHosts::default()), long);
    advance(cx, &opened, HOSTS_READ_WAIT + Duration::from_secs(5));
    let hosts = vec![ready_host(alpha().id, "git.example.com/octo/alpha")];
    opened.fake.release_hosts(Ok(hosts.clone()));
    frame(cx, opened.window);
    assert_eq!(
        held(cx, &opened),
        Some(hosts),
        "the read waited the command timeout, not its own wait"
    );
}

#[gpui_kit::test]
fn a_dropped_connection_keeps_the_hosts_it_held(cx: &mut TestAppContext) {
    let fake = Rc::new(FakeHosts::default());
    let hosts = vec![ready_host(alpha().id, "git.example.com/octo/alpha")];
    fake.answer_hosts(Ok(hosts.clone()));
    let opened = open_with(cx, fake);
    assert_eq!(held(cx, &opened), Some(hosts.clone()));
    dispatch(
        cx,
        &opened,
        Action::ConnectionChanged(Connection::Reconnecting),
    );
    assert_eq!(
        held(cx, &opened),
        Some(hosts),
        "a drop does not forget them"
    );
}

#[gpui_kit::test]
fn a_dropped_connection_gives_the_read_up_and_a_reconnect_reads_again(cx: &mut TestAppContext) {
    let opened = open_with(cx, Rc::new(FakeHosts::default()));
    dispatch(
        cx,
        &opened,
        Action::ConnectionChanged(Connection::Reconnecting),
    );
    opened.fake.release_hosts(Ok(vec![ready_host(
        alpha().id,
        "git.example.com/octo/alpha",
    )]));
    frame(cx, opened.window);
    assert_eq!(held(cx, &opened), None, "a read given up is not used");
    dispatch(
        cx,
        &opened,
        Action::ConnectionChanged(Connection::Connected),
    );
    assert_eq!(opened.fake.reads(), 2);
}

#[gpui_kit::test]
fn a_host_plugin_s_update_wakes_no_view(cx: &mut TestAppContext) {
    let fake = Rc::new(FakeHosts::default());
    fake.answer_hosts(Ok(vec![]));
    let opened = open_with(cx, fake);
    dispatch(
        cx,
        &opened,
        Action::PluginsLoaded {
            plugins: vec![host_plugin_status()],
            tools: vec![],
        },
    );
    let services = opened
        .shell
        .read_with(cx, |shell, _| shell.services().clone());
    let (hosts, agents, state) = (
        Rc::new(Cell::new(0usize)),
        Rc::new(Cell::new(0usize)),
        Rc::new(Cell::new(0usize)),
    );
    let _subs = cx.update(|cx| {
        let (h, a, s) = (hosts.clone(), agents.clone(), state.clone());
        vec![
            cx.observe(&services.hosts, move |_, _| h.set(h.get() + 1)),
            cx.observe(&services.agents, move |_, _| a.set(a.get() + 1)),
            cx.observe(&opened.state, move |_, _| s.set(s.get() + 1)),
        ]
    });
    // As the link's pump sends it, which is the path that wakes the compat `ShellState`.
    cx.update(|cx| {
        ShellDispatcher::dispatch(&services, plugin_updated(2, host_plugin_status()), cx);
    });
    frame(cx, opened.window);
    assert_eq!((hosts.get(), agents.get(), state.get()), (0, 0, 0));
}
