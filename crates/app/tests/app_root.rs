//! The main window's root view ([`AppRoot`]): it builds the web engine once,
//! attaches it to the window, builds the one shell on it, and shuts the
//! shell and then the engine down when the window closes or the app quits.
//! Headless (`#[gpui_kit::test]`): no real window, no daemon.
//!
//! Kit names are imported one by one: with `test-support` on, a glob import
//! would bring in GPUI's `test` attribute and shadow the built-in `#[test]`.

mod common;

use std::cell::RefCell;
use std::fs;
use std::path::Path;
use std::rc::Rc;
use std::time::{Duration, Instant};

use common::root::{engine_on, offline_shells, open_root, recording_engine, NoWindowHost};
use common::ui::{agent, open_shell_options, FakeAppearance};
use gpui_kit::base::Root;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{px, App, AppContext as _, Entity, TestAppContext, WindowHandle};
use serde_json::{json, Value};
use smithagents_app::app_root::{AppRoot, AppRootOptions, ShellFactory};
use smithagents_app::layout_store::{saved_left_pane, LayoutStore};
use smithagents_app::link::LinkConfig;
use smithagents_app::model::{Action, Connection, ShellModel};
use smithagents_app::shell::{Quit, ShellOptions};
use smithagents_app::shell_state::ShellState;
use smithagents_app::tabs::SharedHost;
use smithagents_app::view_models::LeftPaneMode;
use smithagents_app::views::banner::BANNER_ID;
use smithagents_app::views::status_bar::{STATUS_BAR_ID, STATUS_MESSAGE_ID};
use smithagents_app::workspaces::{
    WorkspaceId, LIST_SET_ASIDE_TEXT, SET_ASIDE_FILE, WORKSPACES_FILE,
};
use smithagents_app::{shell_options, AppConfig};
use smithagents_center_host::{CenterTabHost, HostCall, RecordingHost, TabId};
use smithagents_core::agent::Agent;
use smithagents_theme::tokens::Appearance;

/// Studio's id in the lists the tests write.
const STUDIO: &str = "7c0e6c1e-6f0b-4c53-9d0b-1f6f0f5e2a11";

/// Writes `<home>/workspaces.json`: local, then Studio; `last_opened` as given.
fn write_list(home: &Path, last_opened: Value) {
    let list = json!({"version": 1, "last_opened": last_opened,
        "workspaces": [{"id": "local", "name": "Local", "runtime": {"kind": "local"}},
                       {"id": STUDIO, "name": "Studio", "runtime": {"kind": "local"}}]});
    fs::write(home.join(WORKSPACES_FILE), list.to_string()).unwrap();
}

fn open_id(cx: &mut TestAppContext, root: &Entity<AppRoot>) -> WorkspaceId {
    root.read_with(cx, |root, _| root.open_id().clone())
}

/// The banner's text as a new frame draws it; empty when there is none.
fn banner_text(cx: &mut TestAppContext, window: WindowHandle<Root>) -> String {
    let mut text = String::new();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        text = window
            .try_find(BANNER_ID)
            .and_then(|banner| banner.label().map(str::to_owned))
            .unwrap_or_default();
    })
    .unwrap();
    text
}

fn shutdowns(host: &Rc<RefCell<RecordingHost>>) -> usize {
    host.borrow()
        .calls()
        .iter()
        .filter(|call| **call == HostCall::Shutdown)
        .count()
}

fn without_bounds(calls: Vec<HostCall>) -> Vec<HostCall> {
    calls
        .into_iter()
        .filter(|call| !matches!(call, HostCall::SetBounds(_)))
        .collect()
}

fn frame(cx: &mut TestAppContext, window: WindowHandle<Root>) {
    cx.update_window(window.into(), |_, window, cx| window.render_frame(cx))
        .unwrap();
}

fn shell_state(cx: &mut TestAppContext, root: &Entity<AppRoot>) -> Entity<ShellState> {
    root.read_with(cx, |root, cx| root.shell().read(cx).state().clone())
}

/// The status bar's message as the last frame drew it.
fn status_text(cx: &mut TestAppContext, window: WindowHandle<Root>) -> String {
    let mut text = String::new();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        text = window
            .find(STATUS_MESSAGE_ID)
            .label()
            .unwrap_or_default()
            .to_owned();
    })
    .unwrap();
    text
}

/// The root in a test window over a recording engine, with one offline
/// shell whose agents are `agents`, its app home `home`.
struct Opened {
    window: WindowHandle<Root>,
    root: Entity<AppRoot>,
    host: Rc<RefCell<RecordingHost>>,
}

fn open(cx: &mut TestAppContext, home: &Path, agents: Vec<Agent>) -> Opened {
    let (tab_host, host, _) = recording_engine();
    let (shells, _) = offline_shells(home, move |_| agents.clone());
    let (window, root) = open_root(
        cx,
        AppRootOptions {
            app_home: home.to_owned(),
            tab_host: Some(tab_host),
            shells,
        },
    );
    frame(cx, window);
    Opened { window, root, host }
}

#[gpui_kit::test]
fn the_root_builds_the_engine_once_and_one_shell_on_it(cx: &mut TestAppContext) {
    let home = tempfile::tempdir().unwrap();
    let app_home = home.path().to_owned();
    let mercury = agent("Mercury");
    let (tab_host, host, built) = recording_engine();
    let given = vec![mercury.clone()];
    let (shells, folders) = offline_shells(&app_home, move |_| given.clone());
    let (window, root) = open_root(
        cx,
        AppRootOptions {
            app_home: app_home.clone(),
            tab_host: Some(tab_host),
            shells,
        },
    );
    frame(cx, window);

    assert_eq!(built.get(), 1);
    assert_eq!(*folders.borrow(), vec![app_home.clone()]);
    assert_eq!(host.borrow().calls(), [HostCall::Attach]);

    shell_state(cx, &root).update(cx, |state, cx| {
        state.dispatch(Action::OpenTab(mercury.id), cx)
    });
    assert_eq!(host.borrow().opened_ids(), vec![TabId(1)]);

    // The shell fills the window: its status bar runs along the bottom edge.
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        let bar = window.find(STATUS_BAR_ID).bounds();
        assert_eq!((bar.left(), bar.right()), (px(0.), px(1200.)));
        assert_eq!(bar.bottom(), px(800.));
    })
    .unwrap();
}

#[gpui_kit::test]
fn closing_the_window_closes_the_tabs_then_shuts_the_engine_down_once(cx: &mut TestAppContext) {
    let home = tempfile::tempdir().unwrap();
    let mercury = agent("Mercury");
    let Opened { window, root, host } = open(cx, home.path(), vec![mercury.clone()]);
    let state = shell_state(cx, &root);
    state.update(cx, |state, cx| {
        state.dispatch(Action::OpenTab(mercury.id), cx)
    });
    let weak = state.downgrade();
    drop((state, root));

    cx.update_window(window.into(), |_, window, _| window.remove_window())
        .unwrap();
    cx.run_until_parked();

    let calls = without_bounds(host.borrow().calls().to_vec());
    assert_eq!(
        calls[calls.len() - 2..],
        [HostCall::Close(TabId(1)), HostCall::Shutdown]
    );
    assert!(weak.upgrade().is_none(), "the shell's state is gone");
    cx.quit();
    assert_eq!(shutdowns(&host), 1, "not again at quit");
}

#[gpui_kit::test]
fn quitting_with_the_window_open_shuts_the_engine_down_once(cx: &mut TestAppContext) {
    let home = tempfile::tempdir().unwrap();
    let mercury = agent("Mercury");
    let Opened { root, host, .. } = open(cx, home.path(), vec![mercury.clone()]);
    shell_state(cx, &root).update(cx, |state, cx| {
        state.dispatch(Action::OpenTab(mercury.id), cx)
    });
    drop(root);

    cx.quit();

    assert_eq!(shutdowns(&host), 1);
    let calls = without_bounds(host.borrow().calls().to_vec());
    assert_eq!(
        calls[calls.len() - 2..],
        [HostCall::Close(TabId(1)), HostCall::Shutdown]
    );
}

#[gpui_kit::test]
fn quit_saves_the_shells_layout(cx: &mut TestAppContext) {
    let home = tempfile::tempdir().unwrap();
    let Opened { root, .. } = open(cx, home.path(), vec![]);
    // A change whose save is still debounced when Quit comes.
    shell_state(cx, &root).update(cx, |state, cx| {
        state.set_left_pane_mode(LeftPaneMode::Compact, cx)
    });
    drop(root);

    cx.update(|cx| cx.dispatch_action(&Quit));
    cx.run_until_parked();

    let saved = LayoutStore::new(home.path())
        .load()
        .expect("the layout was saved");
    assert_eq!(
        saved_left_pane(&saved).map(|left| left.mode),
        Some(LeftPaneMode::Compact)
    );
}

#[gpui_kit::test]
fn an_engine_that_cannot_attach_is_said_in_the_status_bar(cx: &mut TestAppContext) {
    let home = tempfile::tempdir().unwrap();
    let (tab_host, host, _) = engine_on(NoWindowHost::default());
    let (shells, _) = offline_shells(home.path(), |_| vec![]);
    let (window, _root) = open_root(
        cx,
        AppRootOptions {
            app_home: home.path().to_owned(),
            tab_host: Some(tab_host),
            shells,
        },
    );
    assert_eq!(
        status_text(cx, window),
        "Chats cannot show: web engine error: no window"
    );
    assert_eq!(
        host.borrow().0.calls(),
        [HostCall::Attach],
        "attached once, by the root"
    );
}

#[gpui_kit::test]
fn shutting_a_shell_down_stops_its_link_and_does_it_once(cx: &mut TestAppContext) {
    let home = tempfile::tempdir().unwrap();
    let missing = home.path().join("bin").join("smithagentsd");
    let mut link = LinkConfig::new(
        home.path().join("home"),
        missing,
        smithagents_core::VERSION.to_owned(),
    );
    // One failed start, then a long wait: the test never sees a retry.
    link.backoff_min = Duration::from_secs(3600);
    link.backoff_max = Duration::from_secs(3600);
    let host = SharedHost::new(RecordingHost::default());
    let handle = host.handle();
    let (_window, shell) = open_shell_options(
        cx,
        ShellOptions {
            link: Some(link),
            tab_host: Some(Box::new(move |_: &mut App| {
                Box::new(host) as Box<dyn CenterTabHost>
            })),
            ..Default::default()
        },
        (1200., 800.),
    );
    let state = shell.read_with(cx, |shell, _| shell.state().clone());
    assert!(state.read_with(cx, |state, _| state.link().is_some()));

    shell.update(cx, |shell, cx| shell.shut_down(cx));
    shell.update(cx, |shell, cx| shell.shut_down(cx));

    assert!(state.read_with(cx, |state, _| state.link().is_none()));
    assert_eq!(
        shutdowns(&handle),
        1,
        "a shell built alone still owns its host"
    );
}

#[gpui_kit::test]
fn the_app_opens_the_workspace_it_had_open_last(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    write_list(&home, json!(STUDIO));
    let app = AppConfig {
        app_home: home.clone(),
        // A daemon that does not exist: the link fails to start it.
        daemon_bin: home.join("bin").join("smithagentsd"),
        version: smithagents_core::VERSION.to_owned(),
    };
    let shells: ShellFactory = Box::new(move |folder: &Path| {
        let mut options = shell_options(&app, folder);
        let link = options.link.as_mut().expect("a Workspace has a link");
        // One failed start, then a long wait: the test never sees a retry.
        link.backoff_min = Duration::from_secs(3600);
        link.backoff_max = Duration::from_secs(3600);
        options.system_appearance = Some(FakeAppearance::new(Appearance::Dark));
        options
    });
    let (tab_host, _, _) = recording_engine();
    let (window, root) = open_root(
        cx,
        AppRootOptions {
            app_home: home.clone(),
            tab_host: Some(tab_host),
            shells,
        },
    );
    assert_eq!(open_id(cx, &root), WorkspaceId::parse(STUDIO).unwrap());
    let state = shell_state(cx, &root);
    assert_eq!(
        state.read_with(cx, |state, _| state.workspace_name().to_owned()),
        "Studio"
    );

    // The link fails to start the missing daemon on its own thread, then
    // says it is reconnecting; the poll brings its error into the banner.
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        cx.executor().advance_clock(Duration::from_secs(2));
        cx.run_until_parked();
        let label = banner_text(cx, window);
        if label.starts_with("Reconnecting to Studio…\ncould not start ") {
            assert!(label.contains("smithagentsd"), "{label}");
            break;
        }
        assert!(Instant::now() < deadline, "the banner reads {label:?}");
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(home
        .join("workspaces")
        .join(STUDIO)
        .join("run")
        .join("daemon.log")
        .is_file());
    assert!(!home.join("run").exists(), "local's daemon was not started");
}

#[gpui_kit::test]
fn a_first_launch_opens_local_and_writes_no_list(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    let (tab_host, _, _) = recording_engine();
    let (shells, folders) = offline_shells(&home, |_| vec![]);
    let (_window, root) = open_root(
        cx,
        AppRootOptions {
            app_home: home.clone(),
            tab_host: Some(tab_host),
            shells,
        },
    );
    assert_eq!(open_id(cx, &root), WorkspaceId::local());
    assert_eq!(*folders.borrow(), vec![home.clone()]);
    assert_eq!(
        shell_state(cx, &root).read_with(cx, |state, _| state.workspace_name().to_owned()),
        "Local"
    );
    assert!(!home.join(WORKSPACES_FILE).exists());
}

#[gpui_kit::test]
fn a_last_opened_that_is_gone_opens_local(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    // An id that no entry has.
    write_list(&home, json!("0d3f8a52-9a4e-4f1b-8c2d-5e6f7a8b9c0d"));
    let written = fs::read_to_string(home.join(WORKSPACES_FILE)).unwrap();
    let (tab_host, _, _) = recording_engine();
    let (shells, folders) = offline_shells(&home, |_| vec![]);
    let (_window, root) = open_root(
        cx,
        AppRootOptions {
            app_home: home.clone(),
            tab_host: Some(tab_host),
            shells,
        },
    );
    assert_eq!(open_id(cx, &root), WorkspaceId::local());
    assert_eq!(*folders.borrow(), vec![home.clone()]);
    assert_eq!(root.read_with(cx, |root, _| root.list().entries().len()), 2);
    assert_eq!(
        fs::read_to_string(home.join(WORKSPACES_FILE)).unwrap(),
        written,
        "launching writes nothing"
    );
}

#[gpui_kit::test]
fn an_unreadable_list_is_said_in_the_status_bar_and_stays(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    fs::write(home.join(WORKSPACES_FILE), "{not json").unwrap();
    let Opened { window, root, .. } = open(cx, &home, vec![]);
    assert_eq!(open_id(cx, &root), WorkspaceId::local());
    assert_eq!(status_text(cx, window), LIST_SET_ASIDE_TEXT);
    assert_eq!(
        fs::read_to_string(home.join(SET_ASIDE_FILE)).unwrap(),
        "{not json"
    );

    let state = shell_state(cx, &root);
    for connection in [Connection::Reconnecting, Connection::Connected] {
        state.update(cx, |state, cx| {
            state.dispatch(Action::ConnectionChanged(connection), cx)
        });
    }
    assert_eq!(status_text(cx, window), LIST_SET_ASIDE_TEXT);
}

#[gpui_kit::test]
fn a_list_that_cannot_be_set_aside_is_said_once_connected_and_kept(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    fs::write(home.join(WORKSPACES_FILE), "{not json").unwrap();
    // Something at the set-aside name: the file cannot be set aside.
    fs::create_dir(home.join(SET_ASIDE_FILE)).unwrap();
    // Shells that start out connecting, as the app's do.
    let (mut offline, _) = offline_shells(&home, |_| vec![]);
    let shells: ShellFactory = Box::new(move |folder: &Path| ShellOptions {
        model: ShellModel::new(),
        ..offline(folder)
    });
    let (tab_host, _, _) = recording_engine();
    let (window, root) = open_root(
        cx,
        AppRootOptions {
            app_home: home.clone(),
            tab_host: Some(tab_host),
            shells,
        },
    );
    assert_eq!(status_text(cx, window), "Connecting to Local…");

    shell_state(cx, &root).update(cx, |state, cx| {
        state.dispatch(Action::ConnectionChanged(Connection::Connected), cx)
    });
    let shown = status_text(cx, window);
    assert!(
        shown.starts_with("The list of Workspaces could not be read or set aside ("),
        "{shown}"
    );
    assert!(
        shown.ends_with("). Changes to the list are not saved."),
        "{shown}"
    );
    assert_eq!(
        fs::read_to_string(home.join(WORKSPACES_FILE)).unwrap(),
        "{not json",
        "the owner's file stays where it was"
    );
}
