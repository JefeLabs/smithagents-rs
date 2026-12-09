//! The main window's root view ([`AppRoot`]): it builds the web engine once,
//! attaches it to the window, builds the one shell on it, and shuts the
//! shell and then the engine down when the window closes or the app quits.
//! It switches Workspaces, shows the start page (the list of Workspaces)
//! over the open one, and creates, renames and removes Workspaces from it.
//! Each shell has the Workspace card at the top of its left pane, whose
//! menu opens a Workspace or the page.
//! Headless (`#[gpui_kit::test]`): no real window, no
//! daemon.
//!
//! Kit names are imported one by one: with `test-support` on, a glob import
//! would bring in GPUI's `test` attribute and shadow the built-in `#[test]`.

mod common;

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use chrono::{DateTime, Utc};
use common::feedback::{act, capture_now, FeedbackSetup};
use common::feedback_submit::{outcome_with_issue, targets, FakeFeedback};
use common::intents::{intent, model_with, FakeIntents, IntentCall};
use common::remote::{FakeRemote, READY_PATIENCE};
use common::root::{
    engine_on, no_remote, offline_shells, offline_shells_asked, offline_shells_with_sign_ins,
    offline_shells_with_tools, open_root, open_root_sized, recording_engine, Asked, BuiltSignIns,
    BuiltTools, NoWindowHost,
};
use common::secrets::{api_error, design_overview};
use common::sign_ins::{one_row, sign_ins_overview, SignInReply};
use common::tools::{github_status, github_tools, item, page};
use common::ui::{
    agent, allow_link_threads, dark_native, open_shell_options, painted_at, theme_state,
    token_background, FakeAppearance,
};
use gpui_kit::base::{test_support, Root};
use gpui_kit::component::WindowExt as _;
use gpui_kit::test::{TestEventExt as _, TestWindowExt as _};
use gpui_kit::{
    point, px, size, App, AppContext as _, Bounds, ElementId, Entity, KeyDownEvent, KeyUpEvent,
    Keystroke, MouseButton, Pixels, PlatformInput, RenderImage, Role, ScrollDelta, TestAppContext,
    VisualTestContext, WindowHandle,
};
use serde_json::{json, Value};
use smithagents_app::app_root::{AppRoot, AppRootOptions, ShellFactory, ShowWorkspaces};
use smithagents_app::app_state::AppStateStore;
use smithagents_app::feedback::draft::DraftStore;
use smithagents_app::layout_store::{saved_left_pane, LayoutStore, MIN_WINDOW_SIZE};
use smithagents_app::limits_vm::NO_READINGS_TEXT;
use smithagents_app::link::{
    AssignError, DaemonPlace, LinkConfig, LinkError, LinkErrorKind, LinkFailure,
};
use smithagents_app::model::{Action, Connection, ShellModel};
use smithagents_app::secrets_vm::{RowTarget, NOT_SAID_YET_TEXT};
use smithagents_app::shell::{Quit, Shell, ShellOptions, ToggleAgentsPane, LEFT_PANE_ID};
use smithagents_app::shell_state::{RightView, ShellState};
use smithagents_app::tabs::SharedHost;
use smithagents_app::tools_vm::tool_button_id;
use smithagents_app::view_models::LeftPaneMode;
use smithagents_app::views::agents::{
    EXPANDED_TITLE_ID, NEW_AGENT_ID, NOTICE_ID as AGENTS_NOTICE_ID,
};
use smithagents_app::views::banner::BANNER_ID;
use smithagents_app::views::bottom_pane::BOTTOM_PANE_ID;
use smithagents_app::views::center::CHAT_NOTICE_ID;
use smithagents_app::views::feedback::{FEEDBACK_SUBMIT_ID, SUBMIT_CONFIRM_ID, SUBMIT_IDEA_ID};
use smithagents_app::views::intents::{CREATE_INPUT_ID, INTENTS_NEW_ID};
use smithagents_app::views::rail::RailEntry;
use smithagents_app::views::record_pane::{record_field_id, RECORD_TITLE_ID};
use smithagents_app::views::settings::{
    secret_row_id, AGENT_ENV_GROUP_ID, ASSIGN_ERROR_ID, ASSIGN_FORM_ID, ASSIGN_HALF_DONE_ID,
    ASSIGN_SAVE_ID, SECRETS_UNKNOWN_ID,
};
use smithagents_app::views::sign_ins::{
    assign_open_id, sign_in_check_id, sign_in_row_error_id, SignInPlace,
};
use smithagents_app::views::status_bar::{STATUS_BAR_ID, STATUS_MESSAGE_ID};
use smithagents_app::views::title_bar::{TITLE_BAR_ID, TITLE_TEXT_ID};
use smithagents_app::views::tool_table::TOOL_TABLE_ID;
use smithagents_app::views::tool_view::{ToolView, TOOL_TITLE_ID};
use smithagents_app::views::workspaces::CHECK_BUTTON_ID;
use smithagents_app::views::workspaces::DAEMON_QUESTION_CANCEL_ID;
use smithagents_app::views::workspaces::{
    form_isolation_id, FORM_ISOLATION_CONTAINER_ID, FORM_ISOLATION_ID, FORM_ISOLATION_WORKTREE_ID,
};
use smithagents_app::views::workspaces::{
    runtime_menu_id, runtime_row_id, PageEvent, ROW_NOTE_ID, RUNTIMES_CAPTION_ID,
    RUNTIME_NAME_ERROR_ID, RUNTIME_NAME_INPUT_ID,
};
use smithagents_app::views::workspaces::{
    workspace_choice_id, workspace_menu_id, workspace_open_id, workspace_row_id, BACK_ID,
    CANCEL_FORM_ID, CARD_DOT_ID, CARD_ID, CREATE_ID, FORM_ERROR_ID, FORM_ID, FORM_TITLE_ID,
    HEADING_ID, INTRO_ID, NAME_ERROR_ID, NAME_INPUT_ID, NEW_WORKSPACE_ID, NEW_WORKSPACE_ITEM_ID,
    NOTICE_ID, PAGE_ID, REMOVE_CANCEL_ID, REMOVE_CONFIRM_ID, REMOVE_DESCRIPTION_ID,
    REMOVE_ERROR_ID, REMOVE_TITLE_ID, ROW_LINE_ID, ROW_NAME_ID, SAVE_ID, WHERE_ID,
    WORKSPACES_ITEM_ID,
};
use smithagents_app::views::workspaces::{
    ADDRESS_ERROR_ID, ADDRESS_INPUT_ID, CONNECTION_FORWARD_ID, CONNECTION_HTTPS_ID, CONNECTION_ID,
    DESTINATION_ERROR_ID, DESTINATION_HELP_ID, DESTINATION_INPUT_ID, FORWARD_HELP_ID,
    HOME_ERROR_ID, HOME_HELP_ID, HOME_INPUT_ID, HTTPS_HELP_ID, HTTPS_PORT_ERROR_ID,
    HTTPS_PORT_INPUT_ID, LISTEN_ERROR_ID, LISTEN_INPUT_ID, SSH_FIELDS_ID, SSH_FIELDS_REASON_ID,
    SSH_PORT_ERROR_ID, SSH_PORT_INPUT_ID, WHERE_LOCAL_ID, WHERE_SSH_ID,
};
use smithagents_app::views::workspaces::{
    CARD_MARKER_ID, CARD_NAME_ID, CARD_RUNTIME_ID, CARD_RUNTIME_MARK_ID, CARD_SIGN_INS_ID,
    RUNTIME_INFO_ID,
};
use smithagents_app::workspace_vm::{
    isolation_push, remove_folders_text, workspace_rows, ANOTHER_MACHINE, RENAME_LABEL,
};
use smithagents_app::workspace_vm::{
    ADDRESS_INVALID, DESTINATION_HELP, DESTINATION_INVALID, DESTINATION_REQUIRED, EDIT_LABEL,
    FORWARD_CHOICE, FORWARD_HELP, HOME_CHARACTERS_INVALID, HOME_HELP, HOME_INVALID, HTTPS_CHOICE,
    HTTPS_HELP, LAST_RUNTIME_TEXT, LISTEN_INVALID, NAME_TOO_LONG, NEWER_KIND_TEXT,
    OPEN_ANOTHER_FIRST, PAGE_INTRO, PORT_INVALID, REMOVE_LABEL, SHOW_ANOTHER_FIRST,
    UNREADABLE_TEXT,
};
use smithagents_app::workspaces::{
    workspace_folder, DataPathChoice, Place, SignInFolders, SshRuntime, Workspace, WorkspaceId,
    LIST_READ_ONLY_TEXT, LIST_SET_ASIDE_TEXT, SET_ASIDE_FILE, WORKSPACES_FILE,
};
use smithagents_app::workspaces::{RuntimeId, WorkspacesStore};
use smithagents_app::{shell_options, AppConfig};
use smithagents_center_host::{CenterTabHost, HostCall, PixelRect, RecordingHost, TabId};
use smithagents_client::remote::{Destination, ForwardReason, PathInUse, Remote, RemoteHome};
use smithagents_core::agent::{Agent, Isolation, Repo, SourceControl};
use smithagents_core::daemon::HostInfo;
use smithagents_core::feedback::FeedbackSettings;
use smithagents_core::ids::RepoId;
use smithagents_core::intent::{AgentDefaults, IntentState, Phase};
use smithagents_core::limits::LimitsStatus;
use smithagents_core::plugin::ResourceItem;
use smithagents_core::{PROTOCOL, VERSION};
use smithagents_theme::state::{AppearanceSettings, ThemeChoice};
use smithagents_theme::tokens::Appearance;

/// Studio's id in the lists the tests write.
const STUDIO: &str = "7c0e6c1e-6f0b-4c53-9d0b-1f6f0f5e2a11";
/// The id of an entry of a kind this version does not know.
const NEWER: &str = "3b2f1a9e-5c4d-4e6f-8a7b-9c0d1e2f3a4b";

fn studio() -> WorkspaceId {
    WorkspaceId::parse(STUDIO).unwrap()
}

/// Writes `<home>/app-workspaces.json`: local, then Studio; `last_opened` as given.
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
            list_read_only: false,
            remote: no_remote(home),
        },
    );
    frame(cx, window);
    Opened { window, root, host }
}

/// Shells as the app builds them ([`shell_options`]) with a daemon that does
/// not exist: each link fails to start it on its own thread, then waits an
/// hour before it tries again.
fn missing_daemon_shells(home: &Path) -> ShellFactory {
    let app = AppConfig {
        app_home: home.to_owned(),
        daemon_bin: home.join("bin").join("smithagentsd"),
        version: smithagents_core::VERSION.to_owned(),
        ssh_program: home.join("bin").join("no-ssh"),
    };
    Box::new(move |workspace, runtime, folder| {
        let mut options = shell_options(&app, workspace, runtime, folder);
        let link = options.link.as_mut().expect("a Workspace has a link");
        // One failed start, then a long wait: the test never sees a retry.
        link.backoff_min = Duration::from_secs(3600);
        link.backoff_max = Duration::from_secs(3600);
        options.system_appearance = Some(FakeAppearance::new(Appearance::Dark));
        options
    })
}

/// The list local (agent Mercury) and Studio (agent Venus), with local open,
/// in a root over a recording engine with offline shells.
struct TwoOpened {
    window: WindowHandle<Root>,
    root: Entity<AppRoot>,
    host: Rc<RefCell<RecordingHost>>,
    /// The folders the factory was asked for, in order.
    folders: Rc<RefCell<Vec<PathBuf>>>,
    mercury: Agent,
    venus: Agent,
}

fn open_two(cx: &mut TestAppContext, home: &Path) -> TwoOpened {
    write_list(home, Value::Null);
    open_listed(cx, home)
}

/// [`open_two`] on the list already in `home`.
fn open_listed(cx: &mut TestAppContext, home: &Path) -> TwoOpened {
    open_listed_with(cx, home, false)
}

/// [`open_listed`]; `list_read_only` as `run` passes it when another app
/// process holds the app home's lock.
fn open_listed_with(cx: &mut TestAppContext, home: &Path, list_read_only: bool) -> TwoOpened {
    let (mercury, venus) = (agent("Mercury"), agent("Venus"));
    let local = home.to_owned();
    let (in_local, in_studio) = (mercury.clone(), venus.clone());
    let (shells, folders) = offline_shells(home, move |folder| {
        if folder == local {
            vec![in_local.clone()]
        } else {
            vec![in_studio.clone()]
        }
    });
    let (tab_host, host, _) = recording_engine();
    let (window, root) = open_root(
        cx,
        AppRootOptions {
            app_home: home.to_owned(),
            tab_host: Some(tab_host),
            shells,
            list_read_only,
            remote: no_remote(home),
        },
    );
    frame(cx, window);
    TwoOpened {
        window,
        root,
        host,
        folders,
        mercury,
        venus,
    }
}

/// Opens Workspace `id` in the root's window, then draws a frame.
fn open_workspace(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    root: &Entity<AppRoot>,
    id: &WorkspaceId,
) {
    cx.update_window(window.into(), |_, window, cx| {
        root.update(cx, |root, cx| root.open_workspace(id, window, cx))
    })
    .unwrap();
    cx.run_until_parked();
    frame(cx, window);
}

/// Each call in a few words: `open 1 Mercury`, `show 1`, `close 1`.
fn kinds(calls: Vec<HostCall>) -> Vec<String> {
    calls
        .iter()
        .map(|call| match call {
            HostCall::Attach => "attach".to_owned(),
            HostCall::Open { spec, .. } => format!("open {} {}", spec.id.0, spec.title),
            HostCall::Close(id) => format!("close {}", id.0),
            HostCall::Show(id) => format!("show {}", id.0),
            HostCall::SetHidden(hidden) => format!("hidden {hidden}"),
            HostCall::SetBounds(_) => "bounds".to_owned(),
            HostCall::PushTheme(_) => "theme".to_owned(),
            HostCall::PushEvent { id, .. } => format!("event {}", id.0),
            HostCall::OpenExternal(url) => format!("external {}", url.as_str()),
            HostCall::Shutdown => "shutdown".to_owned(),
        })
        .collect()
}

fn read_json(path: &Path) -> Value {
    serde_json::from_str(&fs::read_to_string(path).unwrap()).unwrap()
}

fn right_entry(cx: &mut TestAppContext, root: &Entity<AppRoot>) -> RailEntry {
    shell_state(cx, root).read_with(cx, |state, _| state.right_entry())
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
            list_read_only: false,
            remote: no_remote(&app_home),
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
            list_read_only: false,
            remote: no_remote(home.path()),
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
    // No `allow_link_threads`: nothing runs the scheduler while the link's
    // thread lives, so the thread wakes no task of the shell's.
    let state = shell.read_with(cx, |shell, _| shell.state().clone());
    assert!(state.read_with(cx, |state, _| state.link().is_some()));

    shell.update(cx, |shell, cx| shell.shut_down(None, cx));
    shell.update(cx, |shell, cx| shell.shut_down(None, cx));

    assert!(state.read_with(cx, |state, _| state.link().is_none()));
    assert_eq!(
        shutdowns(&handle),
        1,
        "a shell built alone still owns its host"
    );
}

#[gpui_kit::test]
fn the_app_opens_the_workspace_it_had_open_last(cx: &mut TestAppContext) {
    allow_link_threads(cx);
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    write_list(&home, json!(STUDIO));
    let (tab_host, _, _) = recording_engine();
    let (window, root) = open_root(
        cx,
        AppRootOptions {
            app_home: home.clone(),
            tab_host: Some(tab_host),
            shells: missing_daemon_shells(&home),
            list_read_only: false,
            remote: no_remote(&home),
        },
    );
    assert_eq!(open_id(cx, &root), studio());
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
        if label.starts_with("Reconnecting to the daemon on this computer…\ncould not start ") {
            assert!(label.contains("smithagentsd"), "{label}");
            break;
        }
        assert!(Instant::now() < deadline, "the banner reads {label:?}");
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(home
        .join("app-workspaces")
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
            list_read_only: false,
            remote: no_remote(&home),
        },
    );
    assert_eq!(open_id(cx, &root), WorkspaceId::local());
    assert_eq!(*folders.borrow(), vec![home.clone()]);
    assert_eq!(
        shell_state(cx, &root).read_with(cx, |state, _| state.workspace_name().to_owned()),
        "Main"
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
            list_read_only: false,
            remote: no_remote(&home),
        },
    );
    assert_eq!(open_id(cx, &root), WorkspaceId::local());
    assert_eq!(*folders.borrow(), vec![home.clone()]);
    assert_eq!(
        root.read_with(cx, |root, _| root.list().workspaces().len()),
        2
    );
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
    let shells: ShellFactory = Box::new(move |workspace, runtime, folder| ShellOptions {
        model: ShellModel::new(),
        ..offline(workspace, runtime, folder)
    });
    let (tab_host, _, _) = recording_engine();
    let (window, root) = open_root(
        cx,
        AppRootOptions {
            app_home: home.clone(),
            tab_host: Some(tab_host),
            shells,
            list_read_only: false,
            remote: no_remote(&home),
        },
    );
    assert_eq!(
        status_text(cx, window),
        "Connecting to the daemon on this computer…"
    );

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

#[gpui_kit::test]
fn switching_closes_the_first_workspaces_tabs_and_never_reuses_an_id(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let TwoOpened {
        window,
        root,
        host,
        mercury,
        venus,
        ..
    } = open_two(cx, dir.path());
    shell_state(cx, &root).update(cx, |state, cx| {
        state.dispatch(Action::OpenTab(mercury.id), cx)
    });

    open_workspace(cx, window, &root, &studio());
    let state = shell_state(cx, &root);
    state.update(cx, |state, cx| {
        state.dispatch(Action::OpenTab(venus.id), cx)
    });
    // The new shell numbers its tabs from 1 again, as the old one did.
    assert_eq!(
        state.read_with(cx, |state, _| state.tab_id(venus.id)),
        Some(TabId(1))
    );

    let after_attach = || {
        let calls = host.borrow().calls().to_vec();
        assert_eq!(calls[0], HostCall::Attach, "attached once, by the root");
        kinds(without_bounds(calls[1..].to_vec()))
    };
    assert_eq!(
        after_attach(),
        [
            "open 1 Mercury",
            "show 1",
            "close 1",
            "open 2 Venus",
            "show 2"
        ]
    );
    assert_eq!(shutdowns(&host), 0);

    drop((state, root));
    cx.quit();
    // Venus's tab, the new shell's tab 1, closes as the engine's tab 2:
    // the old page, the engine's tab 1, hears nothing more.
    assert_eq!(after_attach()[5..], ["close 2", "shutdown"]);
    assert_eq!(shutdowns(&host), 1);
    assert_eq!(host.borrow().calls().last(), Some(&HostCall::Shutdown));
}

#[gpui_kit::test]
fn switching_drops_the_first_shell_and_stops_its_link(cx: &mut TestAppContext) {
    allow_link_threads(cx);
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    write_list(&home, Value::Null);
    let (tab_host, _, _) = recording_engine();
    let (window, root) = open_root(
        cx,
        AppRootOptions {
            app_home: home.clone(),
            tab_host: Some(tab_host),
            shells: missing_daemon_shells(&home),
            list_read_only: false,
            remote: no_remote(&home),
        },
    );
    frame(cx, window);
    let first = root.read_with(cx, |root, cx| root.shell().read(cx).state().downgrade());
    // The first link fails to start the missing daemon, then waits an hour
    // before it tries again: the switch does not wait for that.
    let deadline = Instant::now() + Duration::from_secs(10);
    while first.upgrade().unwrap().read_with(cx, |state, _| {
        state.link().expect("a link").last_failure().is_none()
    }) {
        assert!(Instant::now() < deadline, "the first link never failed");
        std::thread::sleep(Duration::from_millis(20));
    }

    let started = Instant::now();
    open_workspace(cx, window, &root, &studio());
    // Generous: it tells local work from a wait for the hour-long backoff.
    assert!(
        started.elapsed() < Duration::from_secs(30),
        "the switch took {:?}",
        started.elapsed()
    );

    assert!(
        first.upgrade().is_none(),
        "the first shell's state, and its link, are gone"
    );
    assert_eq!(open_id(cx, &root), studio());
    let new_state = shell_state(cx, &root);
    assert_eq!(
        new_state.read_with(cx, |state, _| state.workspace_name().to_owned()),
        "Studio"
    );
    assert!(!new_state.read_with(cx, |state, _| state.link().unwrap().is_finished()));
}

#[gpui_kit::test]
fn the_layout_is_saved_before_the_next_workspace_opens(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let TwoOpened { window, root, .. } = open_two(cx, dir.path());
    // A change whose save is still debounced when the switch comes: only
    // the root's shutdown of the shell, before the next one is built,
    // writes it in time (the old shell's own release comes after).
    shell_state(cx, &root).update(cx, |state, cx| {
        state.set_left_pane_mode(LeftPaneMode::Compact, cx)
    });

    open_workspace(cx, window, &root, &studio());

    let new_state = shell_state(cx, &root);
    assert_eq!(
        new_state.read_with(cx, |state, _| state.left_pane_mode()),
        LeftPaneMode::Compact
    );
}

#[gpui_kit::test]
fn each_workspace_keeps_its_own_app_state(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    let TwoOpened { window, root, .. } = open_two(cx, &home);
    shell_state(cx, &root).update(cx, |state, cx| {
        state.set_right_entry(RailEntry::Intents, cx)
    });

    open_workspace(cx, window, &root, &studio());
    assert_eq!(right_entry(cx, &root), RailEntry::Settings);

    open_workspace(cx, window, &root, &WorkspaceId::local());
    assert_eq!(right_entry(cx, &root), RailEntry::Intents);
    assert_eq!(
        AppStateStore::new(&home).load().right_pane,
        Some(RailEntry::Intents)
    );
    let studio_folder = workspace_folder(&home, &studio());
    assert_eq!(AppStateStore::new(&studio_folder).load().right_pane, None);
}

#[gpui_kit::test]
fn a_switch_drops_the_limits_status_of_the_workspace_it_leaves(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let TwoOpened { window, root, .. } = open_two(cx, dir.path());
    // Local's daemon has said its limits: its machine, none held.
    let status: LimitsStatus = serde_json::from_value(json!({
        "at": "2026-11-28T15:04:05Z",
        "machine": {
            "cpu_percent": 12.0,
            "memory": {"available_bytes": 6549825126u64, "total_bytes": 17179869184u64},
            "disks": [{"repo_id": null, "available_bytes": 128849018880u64,
                       "total_bytes": 494384795648u64}]
        },
        "usage": {
            "day": {"from": "2026-11-28T05:00:00Z", "to": "2026-11-29T05:00:00Z",
                    "counted_tokens": 0, "input_tokens": 0, "output_tokens": 0,
                    "cache_creation_tokens": 0, "cache_read_tokens": 0,
                    "cost_usd": 0.0, "runs": 0},
            "week": {"from": "2026-11-23T05:00:00Z", "to": "2026-11-30T05:00:00Z",
                     "counted_tokens": 0, "input_tokens": 0, "output_tokens": 0,
                     "cache_creation_tokens": 0, "cache_read_tokens": 0,
                     "cost_usd": 0.0, "runs": 0}
        },
        "plan": [],
        "holds": []
    }))
    .unwrap();
    shell_state(cx, &root).update(cx, |state, cx| {
        state.dispatch(Action::LimitsLoaded(status), cx)
    });
    let version = version_line();
    assert_eq!(
        rested_popover(cx, window, CARD_RUNTIME_ID),
        [
            "Runtime: This computer",
            "Connected",
            version.as_str(),
            "CPU 12%",
            "Memory 6.1 GB free",
            "Disk 120 GB free"
        ],
        "local's limits are shown"
    );

    open_workspace(cx, window, &root, &studio());

    assert_eq!(open_id(cx, &root), studio());
    assert_eq!(
        rested_popover(cx, window, CARD_RUNTIME_ID),
        [
            "Runtime: This computer",
            "Connected",
            version.as_str(),
            NO_READINGS_TEXT
        ],
        "Studio's daemon has said nothing yet"
    );
    assert!(shell_state(cx, &root).read_with(cx, |state, _| state.runtime_info().is_none()));
}

#[gpui_kit::test]
fn a_switch_drops_the_plugins_of_the_workspace_it_leaves(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let TwoOpened { window, root, .. } = open_two(cx, dir.path());
    // Local's daemon has listed its GitHub plugin and its tools.
    shell_state(cx, &root).update(cx, |state, cx| {
        state.dispatch(
            Action::PluginsLoaded {
                plugins: vec![github_status()],
                tools: github_tools(),
            },
            cx,
        )
    });
    assert!(
        shell_state(cx, &root).read_with(cx, |state, _| state.model().plugins().known()),
        "local's plugins are held"
    );

    open_workspace(cx, window, &root, &studio());

    assert_eq!(open_id(cx, &root), studio());
    shell_state(cx, &root).read_with(cx, |state, _| {
        let plugins = state.model().plugins();
        assert!(!plugins.known(), "Studio's daemon has listed nothing yet");
        assert!(plugins.tools().is_empty());
        assert!(plugins.plugin("github").is_none());
    });
}

#[gpui_kit::test]
fn a_switch_drops_the_secrets_of_the_workspace_it_leaves(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let TwoOpened { window, root, .. } = open_two(cx, dir.path());
    let gh_token = secret_row_id(&RowTarget::Variable {
        name: "GH_TOKEN".into(),
    });
    // Local's daemon has said where its secrets point; Settings shows them.
    shell_state(cx, &root).update(cx, |state, cx| {
        state.dispatch(Action::SecretsLoaded(design_overview()), cx);
        state.reveal(RailEntry::Settings, cx);
    });
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find(gh_token.clone()).is_some(), "local's row");
        assert!(window.try_find(SECRETS_UNKNOWN_ID).is_none());
    })
    .unwrap();

    open_workspace(cx, window, &root, &studio());

    assert_eq!(open_id(cx, &root), studio());
    shell_state(cx, &root).update(cx, |state, cx| state.reveal(RailEntry::Settings, cx));
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        let unknown = window.find(SECRETS_UNKNOWN_ID);
        assert_eq!(
            unknown.value().or(unknown.label()),
            Some(NOT_SAID_YET_TEXT),
            "Studio's daemon has said nothing yet"
        );
        assert!(window.try_find(gh_token.clone()).is_none());
        assert!(window.try_find(AGENT_ENV_GROUP_ID).is_none());
    })
    .unwrap();
    assert!(
        shell_state(cx, &root).read_with(cx, |state, _| state.model().secrets().is_none()),
        "the new shell's model starts with no overview"
    );
}

#[gpui_kit::test]
fn a_switch_drops_the_sign_ins_of_the_workspace_it_leaves(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("no home: {e}"));
    let TwoOpened { window, root, .. } = open_two(cx, dir.path());
    // Local's daemon has said how it is signed in.
    shell_state(cx, &root).update(cx, |state, cx| {
        state.dispatch(Action::SignInsLoaded(one_row()), cx);
    });
    cx.run_until_parked();
    let left = current_shell(cx, &root);
    assert!(
        left.read_with(cx, |shell, cx| shell
            .services()
            .sign_ins
            .read(cx)
            .sign_ins()
            .is_some()),
        "local's sign-ins are held"
    );

    open_workspace(cx, window, &root, &studio());

    assert_eq!(open_id(cx, &root), studio());
    let opened = current_shell(cx, &root);
    assert!(
        opened.read_with(cx, |shell, cx| shell
            .services()
            .sign_ins
            .read(cx)
            .sign_ins()
            .is_none()),
        "Studio's daemon has said nothing yet"
    );
    assert!(
        shell_state(cx, &root).read_with(cx, |state, _| state.model().sign_ins().is_none()),
        "the new shell's model starts with no overview"
    );
}

#[gpui_kit::test]
fn a_check_answered_after_a_switch_changes_nothing(cx: &mut TestAppContext) {
    cx.update(|cx| cx.set_reduce_motion(true));
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("no home: {e}"));
    let (Opened { window, root, .. }, sign_ins) = open_two_with_sign_ins(cx, dir.path());
    // Local's daemon has said how it is signed in; its popover is open.
    shell_state(cx, &root).update(cx, |state, cx| {
        state.dispatch(Action::ConnectionChanged(Connection::Connected), cx);
        state.dispatch(Action::SignInsLoaded(sign_ins_overview()), cx);
    });
    frame(cx, window);
    click(cx, window, CARD_SIGN_INS_ID);
    // Check now on GitHub: the one call waits for the daemon.
    click(
        cx,
        window,
        sign_in_check_id(SignInPlace::Popover, "plugin:github"),
    );
    let local = sign_ins.borrow()[0].clone();
    assert_eq!(local.calls.borrow().len(), 1, "the one check waits");
    let left_state = shell_state(cx, &root).downgrade();

    open_workspace(cx, window, &root, &studio());
    assert_eq!(open_id(cx, &root), studio());
    shell_state(cx, &root).update(cx, |state, cx| {
        state.dispatch(Action::ConnectionChanged(Connection::Connected), cx)
    });
    frame(cx, window);

    // The new shell has no overview yet, so it draws no Sign-ins button.
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(
            window.try_find(CARD_SIGN_INS_ID).is_none(),
            "connected, so only an overview could draw the button"
        );
    })
    .unwrap_or_else(|e| panic!("no window: {e}"));
    assert!(
        shell_state(cx, &root).read_with(cx, |state, _| state.model().sign_ins().is_none()),
        "the new shell starts with no overview"
    );
    assert!(
        current_shell(cx, &root).read_with(cx, |shell, cx| shell
            .services()
            .sign_ins
            .read(cx)
            .sign_ins()
            .is_none()),
        "and holds none"
    );

    // Studio's daemon now says how it is signed in, and its popover is
    // open, so a line meant for a row would be drawn.
    shell_state(cx, &root).update(cx, |state, cx| {
        state.dispatch(Action::SignInsLoaded(sign_ins_overview()), cx)
    });
    frame(cx, window);
    click(cx, window, CARD_SIGN_INS_ID);
    // Studio's popover is open and its GitHub row is drawn, so the test can
    // see a line if one is drawn.
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(
            window
                .try_find(sign_in_check_id(SignInPlace::Popover, "plugin:github"))
                .is_some(),
            "Studio's GitHub row is drawn"
        );
    })
    .unwrap_or_else(|e| panic!("no window: {e}"));

    // The old shell's daemon refuses its check now; the receiver went with
    // the shell, and Studio's row has no line for it.
    local.answer(SignInReply::Failed(api_error(
        409,
        "some_code",
        "The daemon cannot check that now.",
    )));
    cx.run_until_parked();
    frame(cx, window);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(
            window
                .try_find(sign_in_row_error_id(SignInPlace::Popover, "plugin:github"))
                .is_none(),
            "no line under a row"
        );
    })
    .unwrap_or_else(|e| panic!("no window: {e}"));
    let studio_commands = sign_ins.borrow()[1].clone();
    assert!(
        studio_commands.calls.borrow().is_empty(),
        "the new shell's daemon saw no call"
    );
    assert!(left_state.upgrade().is_none(), "local's state is gone");
}

#[gpui_kit::test]
fn a_switch_closes_an_open_assign_form_and_its_late_answer_changes_nothing(
    cx: &mut TestAppContext,
) {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("no home: {e}"));
    let (Opened { window, root, .. }, sign_ins) = open_two_with_sign_ins(cx, dir.path());
    // Tall enough for every section, so the rows' buttons are drawn.
    cx.simulate_window_resize(window.into(), size(px(1200.), px(2600.)));
    // Local's daemon has said how it is signed in; Settings shows the
    // Assign form of Claude Code's row, and its Save waits for the daemon.
    shell_state(cx, &root).update(cx, |state, cx| {
        state.dispatch(Action::ConnectionChanged(Connection::Connected), cx);
        state.dispatch(Action::SignInsLoaded(sign_ins_overview()), cx);
        state.reveal(RailEntry::Settings, cx);
    });
    frame(cx, window);
    click(cx, window, assign_open_id("agents:claude_code"));
    cx.update_window(window.into(), |_, window, _| {
        assert!(
            window.try_find(ASSIGN_FORM_ID).is_some(),
            "the form is open"
        );
    })
    .unwrap_or_else(|e| panic!("no window: {e}"));
    click(cx, window, ASSIGN_SAVE_ID);
    let local = sign_ins.borrow()[0].clone();
    assert_eq!(local.calls.borrow().len(), 1, "the save waits");

    open_workspace(cx, window, &root, &studio());
    assert_eq!(open_id(cx, &root), studio());
    shell_state(cx, &root).update(cx, |state, cx| {
        state.dispatch(Action::ConnectionChanged(Connection::Connected), cx);
        state.reveal(RailEntry::Settings, cx);
    });
    frame(cx, window);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find(ASSIGN_FORM_ID).is_none(), "no form is left");
    })
    .unwrap_or_else(|e| panic!("no window: {e}"));

    // The old shell's daemon answers its save now, and refuses it: the new
    // shell shows neither a form nor a line of it.
    local.answer(SignInReply::AssignFailed(AssignError {
        done: 0,
        error: api_error(400, "invalid_label", "A label is 1 to 60 characters."),
    }));
    cx.run_until_parked();
    frame(cx, window);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find(ASSIGN_FORM_ID).is_none());
        assert!(window.try_find(ASSIGN_ERROR_ID).is_none());
        assert!(window.try_find(ASSIGN_HALF_DONE_ID).is_none());
    })
    .unwrap_or_else(|e| panic!("no window: {e}"));
    let studio_commands = sign_ins.borrow()[1].clone();
    assert!(
        studio_commands.calls.borrow().is_empty(),
        "the new shell's daemon saw no call"
    );
}

#[gpui_kit::test]
fn a_switch_drops_the_tools_and_the_bottom_pane_of_the_workspace_it_leaves(
    cx: &mut TestAppContext,
) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    let TwoOpened { window, root, .. } = open_two(cx, &home);
    // Local's daemon has listed its GitHub plugin; Issues is open below.
    shell_state(cx, &root).update(cx, |state, cx| {
        state.dispatch(
            Action::PluginsLoaded {
                plugins: vec![github_status()],
                tools: github_tools(),
            },
            cx,
        )
    });
    frame(cx, window);
    click(cx, window, tool_button_id("github:issues"));
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(
            window.try_find(BOTTOM_PANE_ID).is_some(),
            "local shows Issues"
        );
        assert_eq!(window.find(TOOL_TITLE_ID).label(), Some("Issues"));
    })
    .unwrap();
    let left_shell = current_shell(cx, &root).downgrade();
    let left_state = shell_state(cx, &root).downgrade();

    open_workspace(cx, window, &root, &studio());

    assert_eq!(open_id(cx, &root), studio());
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find(tool_button_id("github:issues")).is_none());
        assert!(window.try_find(BOTTOM_PANE_ID).is_none());
        assert!(window.try_find(TOOL_TITLE_ID).is_none());
    })
    .unwrap();
    let studio_state = shell_state(cx, &root);
    assert_eq!(
        studio_state.read_with(cx, |state, _| state.bottom_tool().map(str::to_owned)),
        None
    );
    // The pane's open state and height are the app's, kept in the app
    // home's layout as the right dock's width is: Studio has them, but no
    // tool of its own to show, so it draws no pane.
    let studio_shell = current_shell(cx, &root);
    assert!(studio_shell.read_with(cx, |shell, _| shell.bottom_layout().open));
    assert!(!studio_shell.read_with(cx, |shell, cx| shell.bottom_pane_shown(cx)));
    assert!(
        left_shell.upgrade().is_none() && left_state.upgrade().is_none(),
        "local's shell, its state and the tool views holding it are gone"
    );
    // Nothing of local's tools is written into Studio's files.
    let studio_folder = workspace_folder(&home, &studio());
    assert_eq!(AppStateStore::new(&studio_folder).load().bottom_tool, None);
    assert_eq!(
        AppStateStore::new(&home).load().bottom_tool.as_deref(),
        Some("github:issues"),
        "local keeps its own"
    );
}

/// The root over a recording engine, the list local then Studio with local
/// open, each shell's tool commands a `FakeTools` (in the order the shells
/// were built) and its clock fixed.
fn open_two_with_tools(cx: &mut TestAppContext, home: &Path) -> (Opened, BuiltTools) {
    write_list(home, Value::Null);
    let (tab_host, host, _) = recording_engine();
    let (shells, _, tools) = offline_shells_with_tools(home, |_| vec![]);
    let (window, root) = open_root(
        cx,
        AppRootOptions {
            app_home: home.to_owned(),
            tab_host: Some(tab_host),
            shells,
            list_read_only: false,
            remote: no_remote(home),
        },
    );
    frame(cx, window);
    (Opened { window, root, host }, tools)
}

/// [`open_two_with_tools`]' twin: each shell's sign-in commands are a
/// `FakeSignIns` (in the order the shells were built) and its clock fixed.
fn open_two_with_sign_ins(cx: &mut TestAppContext, home: &Path) -> (Opened, BuiltSignIns) {
    write_list(home, Value::Null);
    let (tab_host, host, _) = recording_engine();
    let (shells, _, sign_ins) = offline_shells_with_sign_ins(home, |_| vec![]);
    let (window, root) = open_root(
        cx,
        AppRootOptions {
            app_home: home.to_owned(),
            tab_host: Some(tab_host),
            shells,
            list_read_only: false,
            remote: no_remote(home),
        },
    );
    frame(cx, window);
    (Opened { window, root, host }, sign_ins)
}

/// The open shell's daemon lists the GitHub plugin; its Issues tool opens
/// in the bottom pane. Its view.
fn open_issues(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    root: &Entity<AppRoot>,
) -> Entity<ToolView> {
    shell_state(cx, root).update(cx, |state, cx| {
        state.dispatch(
            Action::PluginsLoaded {
                plugins: vec![github_status()],
                tools: github_tools(),
            },
            cx,
        )
    });
    frame(cx, window);
    click(cx, window, tool_button_id("github:issues"));
    current_shell(cx, root)
        .read_with(cx, |shell, cx| shell.tool_view("github:issues", cx))
        .expect("the Issues view")
}

fn an_issue(n: u64, title: &str) -> ResourceItem {
    item(
        &format!("github.com/octo/alpha#{n}"),
        title,
        json!({"reference": format!("#{n}"), "status": "open"}),
    )
}

#[gpui_kit::test]
fn a_switch_drops_the_tables_of_the_workspace_it_leaves_and_their_reads(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (Opened { window, root, .. }, tools) = open_two_with_tools(cx, dir.path());
    let local = open_issues(cx, window, &root);
    let local_tools = tools.borrow()[0].clone();
    assert_eq!(
        local_tools.items_params().len(),
        1,
        "local reads its issues"
    );
    let local_table = local.read_with(cx, |view, _| view.table().downgrade());
    let local_view = local.downgrade();
    drop(local);

    open_workspace(cx, window, &root, &studio());
    assert_eq!(open_id(cx, &root), studio());
    assert!(
        local_view.upgrade().is_none() && local_table.upgrade().is_none(),
        "local's view and table are gone"
    );
    // Local's page comes after the switch: it goes nowhere.
    local_tools.answer_items(Ok(page(vec![an_issue(1, "Local's issue")], None)));
    cx.run_until_parked();
    frame(cx, window);
    let studio_tools = tools.borrow()[1].clone();
    assert!(studio_tools.calls.borrow().is_empty());
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find(TOOL_TABLE_ID).is_none());
    })
    .unwrap();

    // Studio's own table reads Studio's daemon only.
    let studio = open_issues(cx, window, &root);
    assert_eq!(studio_tools.items_params().len(), 1);
    assert_eq!(local_tools.items_params().len(), 1);
    studio_tools.answer_items(Ok(page(vec![an_issue(2, "Studio's issue")], None)));
    cx.run_until_parked();
    frame(cx, window);
    let (_, rows) = studio.read_with(cx, |view, cx| view.table().read(cx).dump(cx));
    let titles: Vec<&str> = rows.iter().map(|row| row[1].as_str()).collect();
    assert_eq!(titles, ["Studio's issue"]);
}

#[gpui_kit::test]
fn keys_do_not_reach_a_tool_under_the_start_page(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (Opened { window, root, .. }, tools) = open_two_with_tools(cx, dir.path());
    activate(cx, window);
    let view = open_issues(cx, window, &root);
    let local_tools = tools.borrow()[0].clone();
    local_tools.answer_items(Ok(page(
        vec![an_issue(1, "One"), an_issue(2, "Two"), an_issue(3, "Three")],
        None,
    )));
    cx.run_until_parked();
    frame(cx, window);
    let selected = |cx: &mut TestAppContext| {
        view.read_with(cx, |view, cx| view.table().read(cx).selected_row())
    };
    click(cx, window, "table-cell-0:1");
    assert_eq!(selected(cx), Some(0));
    // With the table focused, the keys move its selection.
    press(cx, window, "down");
    assert_eq!(selected(cx), Some(1));
    press(cx, window, "up");
    assert_eq!(selected(cx), Some(0));

    press(cx, window, "cmd-shift-o");
    assert!(page_shown(cx, &root));
    press(cx, window, "down");
    press(cx, window, "down");
    press(cx, window, "escape");
    assert!(!page_shown(cx, &root));
    assert_eq!(selected(cx), Some(0), "the keys went to the page");
}

#[gpui_kit::test]
fn a_switch_drops_the_detail(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    let (Opened { window, root, .. }, tools) = open_two_with_tools(cx, &home);
    let local = open_issues(cx, window, &root);
    let local_tools = tools.borrow()[0].clone();
    local_tools.answer_items(Ok(page(vec![an_issue(7, "Local's issue")], None)));
    cx.run_until_parked();
    frame(cx, window);
    click(cx, window, "table-cell-0:1");
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(window.find(RECORD_TITLE_ID).label(), Some("Local's issue"));
        assert!(window.try_find(record_field_id("reference")).is_some());
    })
    .unwrap();
    let local_state = shell_state(cx, &root).downgrade();
    drop(local);

    open_workspace(cx, window, &root, &studio());

    assert_eq!(open_id(cx, &root), studio());
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find(RECORD_TITLE_ID).is_none());
        assert!(window.try_find(record_field_id("reference")).is_none());
    })
    .unwrap();
    shell_state(cx, &root).read_with(cx, |state, _| {
        assert!(state.selected_record().is_none());
        assert!(matches!(state.right_view(), RightView::Entry(_)));
    });
    assert!(
        local_state.upgrade().is_none(),
        "local's state, and the record it held, are gone"
    );
    // Nothing of the record is written, in Studio's folder (none yet) or
    // the app's.
    let studio_folder = workspace_folder(&home, &studio());
    for folder in [studio_folder.as_path(), home.as_path()] {
        for entry in fs::read_dir(folder).into_iter().flatten() {
            let path = entry.unwrap().path();
            if path.is_file() {
                let text = String::from_utf8_lossy(&fs::read(&path).unwrap()).into_owned();
                assert!(
                    !text.contains("Local's issue") && !text.contains("alpha#7"),
                    "{} holds the record",
                    path.display()
                );
            }
        }
    }
}

/// A repository with git at `path`.
fn git_repo(path: &str) -> Repo {
    let at: DateTime<Utc> = "2026-11-20T09:00:00Z".parse().unwrap();
    Repo {
        id: RepoId::new(),
        path: path.into(),
        source_control: Some(SourceControl::Git {
            default_branch: "main".into(),
        }),
        created_at: at,
    }
}

/// Clicks the element `id` on a fresh frame, then draws the next one.
fn click(cx: &mut TestAppContext, window: WindowHandle<Root>, id: impl Into<ElementId>) {
    let id = id.into();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click(id, cx);
    })
    .unwrap();
    cx.run_until_parked();
    frame(cx, window);
}

/// Offline shells whose feedback draft is in their own folder, with
/// `setup`'s capturer, picker and frame hops, and its commands sent to
/// `fake`; `repo` is their one repository, the meta repository.
fn feedback_shells(
    home: &Path,
    setup: &Rc<FeedbackSetup>,
    fake: &Rc<FakeFeedback>,
    repo: &Repo,
) -> ShellFactory {
    let (mut offline, _) = offline_shells(home, |_| vec![]);
    let (repo, commands, feedback_setup) = (repo.clone(), fake.clone(), setup.clone());
    Box::new(move |workspace, runtime, folder| {
        let mut model = model_with(vec![], vec![], vec![repo.clone()]);
        model.apply(Action::FeedbackSettingsLoaded(FeedbackSettings {
            meta_repo_id: Some(repo.id),
        }));
        let mut feedback = feedback_setup.options().feedback.expect("feedback options");
        feedback.store = Some(DraftStore::new(folder));
        ShellOptions {
            model,
            feedback: Some(feedback),
            feedback_commands: Some(commands.clone()),
            intent_commands: Some(Rc::new(FakeIntents::default())),
            ..offline(workspace, runtime, folder)
        }
    })
}

/// The runtime's popover never shows over the feedback annotator, which
/// covers the window: one the pointer opened is hidden while a screenshot
/// is annotated (and Escape, the card's while its popover shows, is the
/// annotator's).
#[gpui_kit::test]
fn the_runtimes_popover_is_hidden_while_a_screenshot_is_annotated(cx: &mut TestAppContext) {
    let setup = Rc::new(FeedbackSetup::new());
    let home = setup.home.path().to_owned();
    write_list(&home, Value::Null);
    let shells = feedback_shells(
        &home,
        &setup,
        &Rc::new(FakeFeedback::default()),
        &git_repo("/work/alpha"),
    );
    let (tab_host, _, _) = recording_engine();
    let (window, root) = open_root(
        cx,
        AppRootOptions {
            app_home: home.clone(),
            tab_host: Some(tab_host),
            shells,
            list_read_only: false,
            remote: no_remote(&home),
        },
    );
    frame(cx, window);
    assert!(
        !root.read_with(cx, |root, _| root.engine().is_hidden()),
        "webview starts unoccluded"
    );
    point_at(cx, window, CARD_RUNTIME_ID);
    wait(cx, window, OPEN_DELAY);
    assert!(popover(cx, window).is_some(), "the popover shows");
    assert!(
        root.read_with(cx, |root, _| root.engine().is_hidden()),
        "popover occludes the webview"
    );

    let feedback = root.read_with(cx, |root, cx| root.shell().read(cx).feedback().clone());
    capture_now(cx, window, &feedback, &setup);
    frame(cx, window);
    let annotating = |cx: &mut TestAppContext| {
        root.read_with(cx, |root, cx| root.shell().read(cx).annotator().is_some())
    };
    assert!(annotating(cx), "the annotator is open");
    assert!(
        root.read_with(cx, |root, _| root.engine().is_hidden()),
        "annotator keeps webview occluded"
    );
    assert_eq!(
        popover(cx, window),
        None,
        "the popover shows over the annotator"
    );
    // Once it is done, the popover is the pointer's again.
    act(cx, window, &feedback, |feedback, _, cx| {
        feedback.finish_annotating(cx)
    });
    frame(cx, window);
    assert!(!annotating(cx));
    assert!(
        popover(cx, window).is_some(),
        "the popover did not come back"
    );
    assert!(
        root.read_with(cx, |root, _| root.engine().is_hidden()),
        "popover still keeps webview occluded after annotator closes"
    );

    // Opening the Workspaces page while popover is still open stacks another
    // occlusion guard, and closing the page leaves webview hidden until
    // everything closes.
    cx.update_window(window.into(), |_, window, cx| {
        root.update(cx, |root, cx| root.show_page(window, cx))
    })
    .unwrap();
    frame(cx, window);
    assert!(root.read_with(cx, |root, _| root.engine().is_hidden()));
    cx.update_window(window.into(), |_, window, cx| {
        root.update(cx, |root, cx| root.hide_page(window, cx))
    })
    .unwrap();
    frame(cx, window);
    assert!(
        root.read_with(cx, |root, _| root.engine().is_hidden()),
        "popover still keeps webview occluded after page closes"
    );
    point_at(cx, window, STATUS_BAR_ID);
    wait(cx, window, CLOSE_DELAY);
    assert_eq!(popover(cx, window), None);
    assert!(
        !root.read_with(cx, |root, _| root.engine().is_hidden()),
        "once page and popover are both closed, webview unhides"
    );
}

/// Whether `image` is in the window's atlas.
fn in_atlas(cx: &mut TestAppContext, window: WindowHandle<Root>, image: &Arc<RenderImage>) -> bool {
    cx.update_window(window.into(), |_, window, _| {
        window.has_image_atlas_entry(image)
    })
    .unwrap()
}

#[gpui_kit::test]
fn a_switch_takes_the_old_shells_pictures_out_of_the_atlas(cx: &mut TestAppContext) {
    let setup = Rc::new(FeedbackSetup::new());
    let home = setup.home.path().to_owned();
    write_list(&home, Value::Null);
    let shells = feedback_shells(
        &home,
        &setup,
        &Rc::new(FakeFeedback::default()),
        &git_repo("/work/alpha"),
    );
    let (tab_host, _, _) = recording_engine();
    let (window, root) = open_root(
        cx,
        AppRootOptions {
            app_home: home.clone(),
            tab_host: Some(tab_host),
            shells,
            list_read_only: false,
            remote: no_remote(&home),
        },
    );
    frame(cx, window);

    // In local: a screenshot, its card's thumbnail drawn.
    click(cx, window, RailEntry::Feedback.element_id());
    let feedback = root.read_with(cx, |root, cx| root.shell().read(cx).feedback().clone());
    capture_now(cx, window, &feedback, &setup);
    act(cx, window, &feedback, |feedback, _, cx| {
        feedback.finish_annotating(cx)
    });
    frame(cx, window);
    let shot = feedback.read_with(cx, |feedback, _| feedback.draft().attachments[0].id.clone());
    let thumbnail = feedback
        .read_with(cx, |feedback, _| feedback.thumbnail(&shot))
        .expect("a thumbnail");
    assert!(in_atlas(cx, window, &thumbnail), "the card drew it");
    // Then the annotator open on it again, its picture drawn.
    act(cx, window, &feedback, |feedback, _, cx| {
        feedback.open_annotator(&shot, cx)
    });
    frame(cx, window);
    let annotator = root
        .read_with(cx, |root, cx| root.shell().read(cx).annotator().cloned())
        .expect("the annotator is open");
    let picture = annotator
        .read_with(cx, |annotator, _| annotator.image())
        .expect("the picture is decoded");
    assert!(in_atlas(cx, window, &picture));
    drop((feedback, annotator));

    open_workspace(cx, window, &root, &studio());

    assert!(
        !in_atlas(cx, window, &picture),
        "the annotator's picture left the atlas"
    );
    assert!(
        !in_atlas(cx, window, &thumbnail),
        "the thumbnail left the atlas"
    );
}

#[gpui_kit::test]
fn a_feedback_upload_cut_off_by_a_switch_leaves_its_draft(cx: &mut TestAppContext) {
    let setup = Rc::new(FeedbackSetup::new());
    let home = setup.home.path().to_owned();
    write_list(&home, Value::Null);
    let alpha = git_repo("/work/alpha");
    // Every shell sends its feedback to one fake, which answers a submit
    // only when the test does.
    let fake = Rc::new(FakeFeedback::default());
    let shells = feedback_shells(&home, &setup, &fake, &alpha);
    let (tab_host, _, _) = recording_engine();
    let (window, root) = open_root(
        cx,
        AppRootOptions {
            app_home: home.clone(),
            tab_host: Some(tab_host),
            shells,
            list_read_only: false,
            remote: no_remote(&home),
        },
    );
    // Tall enough for the whole Submit screen.
    cx.simulate_window_resize(window.into(), size(px(1200.), px(1400.)));
    frame(cx, window);

    // In local: one screenshot, then the Submit screen, "Fix the zoom", sent.
    click(cx, window, RailEntry::Feedback.element_id());
    let feedback = root.read_with(cx, |root, cx| root.shell().read(cx).feedback().clone());
    capture_now(cx, window, &feedback, &setup);
    act(cx, window, &feedback, |feedback, _, cx| {
        feedback.finish_annotating(cx)
    });
    drop(feedback);
    frame(cx, window);
    fake.queue_targets(Ok(targets(&[(alpha.id, false, None)], true, false)));
    click(cx, window, FEEDBACK_SUBMIT_ID);
    click(cx, window, SUBMIT_IDEA_ID);
    cx.update_window(window.into(), |_, window, cx| {
        window.input("Fix the zoom", cx)
    })
    .unwrap();
    frame(cx, window);
    click(cx, window, SUBMIT_CONFIRM_ID);
    assert_eq!(fake.outcomes_waiting(), 1);
    let sent = fake.submits()[0].0.submission_id;

    open_workspace(cx, window, &root, &studio());
    // A complete answer naming the issue made: had it reached local's
    // Submit screen, the draft would be deleted.
    fake.answer_outcome(Ok(outcome_with_issue(
        sent,
        alpha.id,
        "https://github.com/octo/alpha/issues/1",
    )));
    cx.run_until_parked();
    let draft = home.join("feedback").join("draft");
    assert!(
        draft.join("draft.json").is_file() && draft.join("submission.json").is_file(),
        "an answer that reached no shell deleted nothing"
    );

    open_workspace(cx, window, &root, &WorkspaceId::local());
    let feedback = root.read_with(cx, |root, cx| root.shell().read(cx).feedback().clone());
    feedback.read_with(cx, |feedback, _| {
        assert!(!feedback.submitting());
        assert_eq!(feedback.draft().main_idea, "Fix the zoom");
        assert_eq!(
            feedback.pending().map(|pending| pending.submission_id),
            Some(sent),
            "Submit sends it again under the same id"
        );
    });
}

#[gpui_kit::test]
fn opening_records_last_opened_and_the_open_one_rebuilds_nothing(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    write_list(&home, Value::Null);
    // An entry of a kind this version does not know, listed after them.
    let mut list = read_json(&home.join(WORKSPACES_FILE));
    list["workspaces"]
        .as_array_mut()
        .unwrap()
        .push(json!({"id": NEWER, "name": "Far away", "runtime": {"kind": "orbital"}}));
    fs::write(home.join(WORKSPACES_FILE), list.to_string()).unwrap();
    let TwoOpened {
        window,
        root,
        folders,
        ..
    } = open_listed(cx, &home);
    assert_eq!(
        root.read_with(cx, |root, _| root.list().workspaces().len()),
        3
    );
    let written = fs::read_to_string(home.join(WORKSPACES_FILE)).unwrap();
    let shell = root.read_with(cx, |root, _| root.shell().clone());

    open_workspace(cx, window, &root, &WorkspaceId::local());
    assert_eq!(root.read_with(cx, |root, _| root.shell().clone()), shell);
    assert_eq!(folders.borrow().len(), 1);

    // An id the list does not hold, and a listed one of a newer kind.
    for id in [WorkspaceId::random(), WorkspaceId::parse(NEWER).unwrap()] {
        open_workspace(cx, window, &root, &id);
        assert_eq!(root.read_with(cx, |root, _| root.shell().clone()), shell);
        assert_eq!(open_id(cx, &root), WorkspaceId::local());
        assert_eq!(folders.borrow().len(), 1);
        assert_eq!(
            fs::read_to_string(home.join(WORKSPACES_FILE)).unwrap(),
            written,
            "nothing is written"
        );
    }

    open_workspace(cx, window, &root, &studio());
    assert_eq!(
        *folders.borrow(),
        vec![home.clone(), workspace_folder(&home, &studio())]
    );
    let json = read_json(&home.join(WORKSPACES_FILE));
    assert_eq!(json["last_opened"], STUDIO);
    assert_eq!(
        json["workspaces"][2],
        json!({"id": NEWER, "name": "Far away", "runtime": {"kind": "orbital"}}),
        "the newer kind is kept as read"
    );
}

#[gpui_kit::test]
fn a_list_that_cannot_be_saved_still_switches_and_says_so(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    write_list(&home, Value::Null);
    // Shells that start out connecting, as the app's do.
    let (mut offline, _) = offline_shells(&home, |_| vec![]);
    let shells: ShellFactory = Box::new(move |workspace, runtime, folder| ShellOptions {
        model: ShellModel::new(),
        ..offline(workspace, runtime, folder)
    });
    let (tab_host, _, _) = recording_engine();
    let (window, root) = open_root(
        cx,
        AppRootOptions {
            app_home: home.clone(),
            tab_host: Some(tab_host),
            shells,
            list_read_only: false,
            remote: no_remote(&home),
        },
    );
    // The list's file becomes a folder holding a file: no save can replace it.
    let file = home.join(WORKSPACES_FILE);
    fs::remove_file(&file).unwrap();
    fs::create_dir(&file).unwrap();
    fs::write(file.join("kept"), "").unwrap();

    open_workspace(cx, window, &root, &studio());

    assert_eq!(open_id(cx, &root), studio());
    assert_eq!(
        status_text(cx, window),
        "Connecting to the daemon on this computer…"
    );
    shell_state(cx, &root).update(cx, |state, cx| {
        state.dispatch(Action::ConnectionChanged(Connection::Connected), cx)
    });
    let shown = status_text(cx, window);
    assert!(
        shown.starts_with("Could not save the list of Workspaces: "),
        "{shown}"
    );
    assert!(file.join("kept").is_file());
}

// ---- The start page -------------------------------------------------------

/// The id of an entry of a newer kind whose name is blank.
const BLANK: &str = "5e6f7a8b-9c0d-4e1f-8a2b-3c4d5e6f7a8b";

/// Presses `key` on a fresh frame, then draws the next one.
fn press(cx: &mut TestAppContext, window: WindowHandle<Root>, key: &str) {
    cx.update_window(window.into(), |_, window, cx| window.press(key, cx))
        .unwrap();
    cx.run_until_parked();
    frame(cx, window);
}

fn page_shown(cx: &mut TestAppContext, root: &Entity<AppRoot>) -> bool {
    root.read_with(cx, |root, _| root.page_shown())
}

/// What a drawn element reads: a `Label`'s text (its value), else its name.
fn reads(element: gpui_kit::test::ElementSnapshot) -> String {
    element
        .value()
        .or(element.label())
        .unwrap_or_default()
        .to_owned()
}

/// What the element `id` reads on a fresh frame.
fn label(cx: &mut TestAppContext, window: WindowHandle<Root>, id: impl Into<ElementId>) -> String {
    let id = id.into();
    let mut text = String::new();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        text = reads(window.find(id));
    })
    .unwrap();
    text
}

/// What the choice made in the radio group `id` reads, on a fresh frame:
/// exactly one of its radios is checked.
fn chosen(cx: &mut TestAppContext, window: WindowHandle<Root>, id: &'static str) -> String {
    let mut text = String::new();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(window.find(id).role(), Some(Role::RadioGroup), "{id}");
        let checked: Vec<String> = window
            .within(id)
            .find_all_by_role(Role::RadioButton)
            .into_iter()
            .filter(|radio| radio.checked() == Some(true))
            .map(|radio| radio.label().unwrap_or_default().to_owned())
            .collect();
        assert_eq!(checked.len(), 1, "one choice in {id}: {checked:?}");
        text = checked[0].clone();
    })
    .unwrap();
    text
}

/// What the card of Workspace `id` reads on a fresh frame: its name, its
/// open button's label when it has one, then each runtime row's line and
/// its note when it has one, in order.
fn row_texts(cx: &mut TestAppContext, window: WindowHandle<Root>, id: &WorkspaceId) -> Vec<String> {
    let mut texts = Vec::new();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        let card = window.within(workspace_row_id(id));
        let name = card.try_find(ROW_NAME_ID).map(reads);
        texts.extend(name.clone());
        // The button is named "<label> <name>" (`open_buttons_name_their_workspace`):
        // its label is what it shows.
        if let Some(open) = card.try_find(workspace_open_id(id)) {
            let said = reads(open);
            let suffix = format!(" {}", name.unwrap_or_default());
            let label = said
                .strip_suffix(&suffix)
                .unwrap_or_else(|| panic!("{said:?} does not end with {suffix:?}"));
            texts.push(label.to_owned());
        }
        // Rows are found by their runtime's id, which this helper does not
        // know: the lines and notes of the card, top to bottom, are the rows'.
        let mut parts: Vec<_> = [ROW_LINE_ID, ROW_NOTE_ID]
            .into_iter()
            .flat_map(|part| card.find_all(part))
            .collect();
        parts.sort_by(|a, b| a.bounds().top().partial_cmp(&b.bounds().top()).unwrap());
        texts.extend(parts.into_iter().map(reads));
    })
    .unwrap();
    texts
}

fn host_calls(host: &Rc<RefCell<RecordingHost>>) -> Vec<HostCall> {
    host.borrow().calls().to_vec()
}

/// The rectangle the engine was told last.
fn last_bounds(host: &Rc<RefCell<RecordingHost>>) -> PixelRect {
    host_calls(host)
        .into_iter()
        .rev()
        .find_map(|call| match call {
            HostCall::SetBounds(rect) => Some(rect),
            _ => None,
        })
        .expect("the engine was told a rectangle")
}

fn closes(host: &Rc<RefCell<RecordingHost>>) -> usize {
    host_calls(host)
        .iter()
        .filter(|call| matches!(call, HostCall::Close(_)))
        .count()
}

fn current_shell(cx: &mut TestAppContext, root: &Entity<AppRoot>) -> Entity<Shell> {
    root.read_with(cx, |root, _| root.shell().clone())
}

/// The center's rectangle, as the shell last reported it.
fn center_rect(cx: &mut TestAppContext, root: &Entity<AppRoot>) -> PixelRect {
    shell_state(cx, root)
        .read_with(cx, |state, _| state.center_rect())
        .expect("the center was laid out")
}

fn action_available(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    action: &dyn gpui_kit::Action,
) -> bool {
    let mut available = false;
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        available = window.is_action_available(action, cx);
    })
    .unwrap();
    available
}

/// Whether the focus is in the shell: its own keys act (it handles the pane
/// toggles on its own element only).
fn shell_has_focus(cx: &mut TestAppContext, window: WindowHandle<Root>) -> bool {
    action_available(cx, window, &ToggleAgentsPane)
}

/// Makes the window the active one, as the app's is: focus listeners hear
/// only an active window's focus. The test platform activates a window in a
/// task of its own, which is run here, so the window is active on return.
fn activate(cx: &mut TestAppContext, window: WindowHandle<Root>) {
    cx.update_window(window.into(), |_, window, _| window.activate_window())
        .unwrap();
    cx.run_until_parked();
    frame(cx, window);
}

/// [`open`], with Mercury's chat open and drawn, in the active window.
fn open_with_a_chat(cx: &mut TestAppContext, home: &Path) -> Opened {
    let mercury = agent("Mercury");
    let opened = open(cx, home, vec![mercury.clone()]);
    activate(cx, opened.window);
    shell_state(cx, &opened.root).update(cx, |state, cx| {
        state.dispatch(Action::OpenTab(mercury.id), cx)
    });
    cx.run_until_parked();
    frame(cx, opened.window);
    opened
}

#[gpui_kit::test]
fn cmd_shift_o_shows_the_page_over_the_open_workspace_and_escape_returns(cx: &mut TestAppContext) {
    let home = tempfile::tempdir().unwrap();
    let Opened { window, root, host } = open_with_a_chat(cx, home.path());
    let shell = current_shell(cx, &root);
    let before = last_bounds(&host);
    assert_eq!(before, center_rect(cx, &root));
    assert!(shell_has_focus(cx, window));

    press(cx, window, "cmd-shift-o");
    assert!(page_shown(cx, &root));
    assert_eq!(label(cx, window, HEADING_ID), "Workspaces");
    assert_eq!(label(cx, window, INTRO_ID), PAGE_INTRO);
    assert_eq!(label(cx, window, BACK_ID), "Back to Main");
    // The button shows "Back to it" and is named with its Workspace.
    assert_eq!(
        label(cx, window, workspace_open_id(&WorkspaceId::local())),
        "Back to it Main"
    );
    assert_eq!(
        row_texts(cx, window, &WorkspaceId::local()),
        ["Main", "Back to it", "Runtime: This computer"]
    );
    assert_eq!(
        last_bounds(&host),
        PixelRect {
            w: 0.0,
            h: 0.0,
            ..before
        }
    );
    assert_eq!(closes(&host), 0);
    assert_eq!(
        current_shell(cx, &root),
        shell,
        "the open Workspace stays underneath"
    );
    assert!(
        !shell_has_focus(cx, window),
        "the shell under the page takes no keys"
    );
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        // From the title bar's bottom to the window's.
        let page = window.find(PAGE_ID).bounds();
        let bar = window.find(TITLE_BAR_ID).bounds();
        assert_eq!(
            (page.origin.y, page.bottom(), page.left(), page.right()),
            (bar.bottom(), px(800.), px(0.), px(1200.))
        );
        assert!(window.try_find(NOTICE_ID).is_none(), "the list is saved");
    })
    .unwrap();

    press(cx, window, "escape");
    assert!(!page_shown(cx, &root));
    assert_eq!(last_bounds(&host), before, "the rectangle of before");
    assert_eq!(last_bounds(&host), center_rect(cx, &root));
    assert!(shell_has_focus(cx, window));
}

#[gpui_kit::test]
fn a_click_on_the_title_bar_leaves_the_keys_with_the_page(cx: &mut TestAppContext) {
    let home = tempfile::tempdir().unwrap();
    let Opened { window, root, host } = open_with_a_chat(cx, home.path());
    press(cx, window, "cmd-shift-o");

    // The title bar is the shell's: a click there would give the shell
    // under the page the focus, and ⌘W would close a chat no one sees.
    click(cx, window, TITLE_TEXT_ID);
    assert!(page_shown(cx, &root));
    assert!(!shell_has_focus(cx, window));
    press(cx, window, "cmd-w");
    assert_eq!(closes(&host), 0);

    press(cx, window, "escape");
    assert!(!page_shown(cx, &root));
    assert!(shell_has_focus(cx, window));
}

fn dialog_open(cx: &mut TestAppContext, window: WindowHandle<Root>) -> bool {
    let mut open = false;
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        open = window.has_active_dialog(cx);
    })
    .unwrap();
    open
}

#[gpui_kit::test]
fn a_dialog_over_the_page_keeps_the_focus_and_its_keys(cx: &mut TestAppContext) {
    let home = tempfile::tempdir().unwrap();
    let Opened { window, root, .. } = open_with_a_chat(cx, home.path());
    press(cx, window, "cmd-shift-o");

    // A confirmation drawn by the Kit's dialog layer, beside the root's view,
    // as the page's own Remove… will be.
    let confirmed = Rc::new(Cell::new(0));
    for key in ["enter", "escape"] {
        let ok = confirmed.clone();
        cx.update_window(window.into(), |_, window, cx| {
            window.open_alert_dialog(cx, move |alert, _, _| {
                let ok = ok.clone();
                alert
                    .title("Remove Studio from this app?")
                    .on_ok(move |_, _, _| {
                        ok.set(ok.get() + 1);
                        true
                    })
            })
        })
        .unwrap();
        cx.run_until_parked();
        frame(cx, window);
        assert!(dialog_open(cx, window), "{key}");

        press(cx, window, key);
        assert!(!dialog_open(cx, window), "{key} closed the dialog");
        assert!(page_shown(cx, &root), "{key} left the page shown");
        assert!(!shell_has_focus(cx, window), "{key}");
    }
    assert_eq!(confirmed.get(), 1, "Enter confirmed in the dialog");

    // The dialog gave the focus back to the page: Escape closes it now.
    press(cx, window, "escape");
    assert!(!page_shown(cx, &root));
}

/// Presses `key` as the platform sends it, a key down then a key up, and
/// draws no frame of its own: only those GPUI draws itself when the key
/// changed what is shown, as it does in the app.
fn press_alone(cx: &mut TestAppContext, window: WindowHandle<Root>, key: &str) {
    cx.update_window(window.into(), |_, window, cx| {
        let keystroke = Keystroke::parse_with_os(key, cx.platform_info().os).unwrap();
        window.dispatch_event(
            PlatformInput::KeyDown(KeyDownEvent {
                keystroke: keystroke.clone(),
                is_held: false,
                prefer_character_input: false,
            }),
            cx,
        );
        window.dispatch_event(PlatformInput::KeyUp(KeyUpEvent { keystroke }), cx);
    })
    .unwrap();
}

/// Whether the shell's keys act on the frame last drawn, without drawing
/// another: what a key pressed now would reach.
fn shell_has_keys_now(cx: &mut TestAppContext, window: WindowHandle<Root>) -> bool {
    cx.update_window(window.into(), |_, window, cx| {
        window.is_action_available(&ToggleAgentsPane, cx)
    })
    .unwrap()
}

/// This passes without the root's focus-lost guard too: this Kit draws a
/// second frame after an alert dialog closes, and in it the guard on the
/// focus entering the shell's area already acts. The test that pins the
/// focus-lost guard is `the_form_going_away_leaves_the_keys_with_the_page`.
#[gpui_kit::test]
fn enter_in_a_dialog_over_the_page_leaves_the_keys_with_the_page(cx: &mut TestAppContext) {
    let home = tempfile::tempdir().unwrap();
    let Opened { window, root, .. } = open_with_a_chat(cx, home.path());
    // The dialog closes at once: no frame of its exit follows.
    cx.update(|cx| cx.set_reduce_motion(true));
    press(cx, window, "cmd-shift-o");
    cx.update_window(window.into(), |_, window, cx| {
        window.open_alert_dialog(cx, |alert, _, _| {
            alert
                .title("Remove Studio from this app?")
                .on_ok(|_, _, _| true)
        })
    })
    .unwrap();
    cx.run_until_parked();
    frame(cx, window);
    assert!(dialog_open(cx, window));

    press_alone(cx, window, "enter");

    assert!(
        !shell_has_keys_now(cx, window),
        "the shell under the page has the keys"
    );
    assert!(page_shown(cx, &root));
    assert!(!dialog_open(cx, window));
}

#[gpui_kit::test]
fn a_chat_opened_under_the_page_has_no_size_until_it_closes(cx: &mut TestAppContext) {
    let home = tempfile::tempdir().unwrap();
    let mercury = agent("Mercury");
    let Opened { window, root, host } = open(cx, home.path(), vec![mercury.clone()]);
    activate(cx, window);
    press(cx, window, "cmd-shift-o");

    shell_state(cx, &root).update(cx, |state, cx| {
        state.dispatch(Action::OpenTab(mercury.id), cx)
    });
    cx.run_until_parked();
    frame(cx, window);

    assert!(page_shown(cx, &root));
    assert_eq!(host.borrow().opened_ids(), [TabId(1)]);
    let hidden = last_bounds(&host);
    assert_eq!((hidden.w, hidden.h), (0.0, 0.0), "{hidden:?}");
    press(cx, window, "escape");
    assert_eq!(last_bounds(&host), center_rect(cx, &root));
}

#[gpui_kit::test]
fn back_and_back_to_it_return_to_the_open_workspace(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    let TwoOpened {
        window,
        root,
        host,
        folders,
        mercury,
        ..
    } = open_two(cx, &home);
    activate(cx, window);
    shell_state(cx, &root).update(cx, |state, cx| {
        state.dispatch(Action::OpenTab(mercury.id), cx)
    });
    cx.run_until_parked();
    frame(cx, window);
    let written = fs::read_to_string(home.join(WORKSPACES_FILE)).unwrap();
    let shell = current_shell(cx, &root);
    let before = last_bounds(&host);

    for way_back in [
        ElementId::from(BACK_ID),
        workspace_open_id(&WorkspaceId::local()),
    ] {
        press(cx, window, "cmd-shift-o");
        assert!(page_shown(cx, &root));
        click(cx, window, way_back.clone());
        assert!(!page_shown(cx, &root), "{way_back:?}");
        assert_eq!(current_shell(cx, &root), shell, "{way_back:?}");
        assert_eq!(last_bounds(&host), before, "{way_back:?}");
        assert!(shell_has_focus(cx, window), "{way_back:?}");
    }
    assert_eq!(folders.borrow().len(), 1, "no shell was built");
    assert_eq!(closes(&host), 0, "no chat was closed");
    assert_eq!(
        fs::read_to_string(home.join(WORKSPACES_FILE)).unwrap(),
        written,
        "nothing was saved"
    );
}

#[gpui_kit::test]
fn open_buttons_name_their_workspace(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let TwoOpened { window, .. } = open_two(cx, dir.path());
    activate(cx, window);
    press(cx, window, "cmd-shift-o");
    // Local is open; each button reads its label, and is named with its
    // Workspace, as the menu buttons beside it are.
    assert_eq!(
        row_texts(cx, window, &WorkspaceId::local())[1],
        "Back to it"
    );
    assert_eq!(row_texts(cx, window, &studio())[1], "Open");
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        for (id, name) in [
            (WorkspaceId::local(), "Back to it Local"),
            (studio(), "Open Studio"),
        ] {
            let button = window.find(workspace_open_id(&id));
            assert_eq!(
                (button.role(), button.label()),
                (Some(Role::Button), Some(name))
            );
        }
    })
    .unwrap();
}

#[gpui_kit::test]
fn open_on_another_row_opens_that_workspace(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let TwoOpened { window, root, .. } = open_two(cx, dir.path());
    activate(cx, window);
    press(cx, window, "cmd-shift-o");
    assert_eq!(
        row_texts(cx, window, &studio()),
        ["Studio", "Open", "Runtime: This computer"]
    );

    click(cx, window, workspace_open_id(&studio()));

    assert_eq!(open_id(cx, &root), studio());
    assert!(!page_shown(cx, &root));
    assert!(!root.read_with(cx, |root, _| root.engine().is_hidden()));
    assert!(shell_has_focus(cx, window));
    assert_eq!(
        read_json(&dir.path().join(WORKSPACES_FILE))["last_opened"],
        STUDIO
    );
    press(cx, window, "cmd-shift-o");
    assert_eq!(label(cx, window, BACK_ID), "Back to Studio");
    assert_eq!(
        row_texts(cx, window, &WorkspaceId::local()),
        ["Local", "Open", "Runtime: This computer"]
    );
}

/// The root on the list in `home`, in the active window, with offline shells
/// that have one repository and send their intent commands to the returned
/// fake (which answers only when the test does); local's Intents pane is on
/// its create screen, the focus in its text box.
fn open_on_an_intent_draft(
    cx: &mut TestAppContext,
    home: &Path,
) -> (WindowHandle<Root>, Entity<AppRoot>, Rc<FakeIntents>) {
    let fake = Rc::new(FakeIntents::default());
    let (mut offline, _) = offline_shells(home, |_| vec![]);
    let (commands, repo) = (fake.clone(), git_repo("/work/alpha"));
    let shells: ShellFactory = Box::new(move |workspace, runtime, folder| ShellOptions {
        model: model_with(vec![], vec![], vec![repo.clone()]),
        intent_commands: Some(commands.clone()),
        ..offline(workspace, runtime, folder)
    });
    let (tab_host, _, _) = recording_engine();
    let (window, root) = open_root(
        cx,
        AppRootOptions {
            app_home: home.to_owned(),
            tab_host: Some(tab_host),
            shells,
            list_read_only: false,
            remote: no_remote(home),
        },
    );
    activate(cx, window);
    click(cx, window, RailEntry::Intents.element_id());
    click(cx, window, INTENTS_NEW_ID);
    (window, root, fake)
}

/// Types `text` into what has the focus, then draws a frame.
fn type_text(cx: &mut TestAppContext, window: WindowHandle<Root>, text: &str) {
    cx.update_window(window.into(), |_, window, cx| window.input(text, cx))
        .unwrap();
    frame(cx, window);
}

/// The intent draft's text box: its text, and whether it has the focus.
fn draft(cx: &mut TestAppContext, window: WindowHandle<Root>) -> (String, bool) {
    let mut draft = (String::new(), false);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        let field = window
            .within(CREATE_INPUT_ID)
            .find_by_label("Describe what you want");
        draft = (
            field.value().unwrap_or_default().to_owned(),
            field.focused() == Some(true),
        );
    })
    .unwrap();
    draft
}

#[gpui_kit::test]
fn the_way_back_gives_the_focus_back_to_where_it_was(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (window, root, _) = open_on_an_intent_draft(cx, dir.path());
    type_text(cx, window, "Fix the");
    assert_eq!(draft(cx, window), ("Fix the".to_owned(), true));

    for way_back in ["escape", "back"] {
        press(cx, window, "cmd-shift-o");
        assert!(!draft(cx, window).1, "{way_back}: the page has the focus");
        if way_back == "escape" {
            press(cx, window, "escape");
        } else {
            click(cx, window, BACK_ID);
        }
        assert!(!page_shown(cx, &root), "{way_back}");
        assert!(draft(cx, window).1, "{way_back}: the caret is back");
    }
    type_text(cx, window, " zoom");
    assert_eq!(draft(cx, window), ("Fix the zoom".to_owned(), true));
}

#[gpui_kit::test]
fn open_on_the_page_switches_while_a_command_is_in_flight(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    write_list(&home, Value::Null);
    let (window, root, fake) = open_on_an_intent_draft(cx, &home);
    // In local: a new intent, sent and not answered yet, the focus in its
    // draft's text box.
    type_text(cx, window, "Fix the zoom");
    press(cx, window, "alt-b");
    assert_eq!(fake.calls.borrow().len(), 1, "the create was sent");
    assert!(draft(cx, window).1);
    let first = shell_state(cx, &root).downgrade();

    press(cx, window, "cmd-shift-o");
    click(cx, window, workspace_open_id(&studio()));

    assert_eq!(open_id(cx, &root), studio());
    assert!(!page_shown(cx, &root));
    assert!(
        shell_has_focus(cx, window),
        "the new shell has the focus, not local's text box"
    );
    assert!(first.upgrade().is_none(), "local's shell is gone");
    // The answer comes after the switch: it reaches no shell.
    fake.answer(Ok(intent(
        "fix-the-zoom",
        IntentState::Draft,
        Phase::Questions,
    )));
    cx.run_until_parked();
    frame(cx, window);
    assert!(shell_state(cx, &root).read_with(cx, |state, _| state.model().intents().is_empty()));
    assert_eq!(open_id(cx, &root), studio());
}

#[gpui_kit::test]
fn the_page_does_not_open_over_the_annotator(cx: &mut TestAppContext) {
    let setup = Rc::new(FeedbackSetup::new());
    let home = setup.home.path().to_owned();
    let shells = feedback_shells(
        &home,
        &setup,
        &Rc::new(FakeFeedback::default()),
        &git_repo("/work/alpha"),
    );
    let (tab_host, _, _) = recording_engine();
    let (window, root) = open_root(
        cx,
        AppRootOptions {
            app_home: home.clone(),
            tab_host: Some(tab_host),
            shells,
            list_read_only: false,
            remote: no_remote(&home),
        },
    );
    activate(cx, window);
    assert!(action_available(cx, window, &ShowWorkspaces));
    click(cx, window, RailEntry::Feedback.element_id());
    let feedback = root.read_with(cx, |root, cx| root.shell().read(cx).feedback().clone());
    capture_now(cx, window, &feedback, &setup);
    frame(cx, window);
    assert!(root.read_with(cx, |root, cx| root.shell().read(cx).annotator().is_some()));

    assert!(!action_available(cx, window, &ShowWorkspaces));
    press(cx, window, "cmd-shift-o");
    assert!(!page_shown(cx, &root));

    act(cx, window, &feedback, |feedback, _, cx| {
        feedback.finish_annotating(cx)
    });
    frame(cx, window);
    assert!(
        action_available(cx, window, &ShowWorkspaces),
        "once the annotator is closed"
    );
}

#[gpui_kit::test]
fn a_theme_change_under_the_page_reaches_the_chat_pages(cx: &mut TestAppContext) {
    let home = tempfile::tempdir().unwrap();
    let Opened { window, root, host } = open_with_a_chat(cx, home.path());
    press(cx, window, "cmd-shift-o");
    let shown_at = host_calls(&host).len();

    let light = theme_state(Appearance::Light);
    shell_state(cx, &root).update(cx, |state, cx| {
        state.set_appearance(
            AppearanceSettings {
                theme: ThemeChoice::Id(light.theme.clone()),
                ..AppearanceSettings::default()
            },
            cx,
        )
    });
    frame(cx, window);

    assert!(page_shown(cx, &root));
    let pushed: Vec<String> = host_calls(&host)[shown_at..]
        .iter()
        .filter_map(|call| match call {
            HostCall::PushTheme(state) => Some(state.theme.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(pushed, [light.theme]);
}

#[gpui_kit::test]
fn a_newer_kind_is_listed_without_open_and_a_blank_name_shows_its_id(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    write_list(&home, Value::Null);
    let mut list = read_json(&home.join(WORKSPACES_FILE));
    let workspaces = list["workspaces"].as_array_mut().unwrap();
    workspaces.push(json!({"id": NEWER, "name": "build box", "runtime": {"kind": "orbital"}}));
    workspaces.push(json!({"id": BLANK, "name": " ", "runtime": {"kind": "orbital"}}));
    fs::write(home.join(WORKSPACES_FILE), list.to_string()).unwrap();
    let TwoOpened { window, .. } = open_listed(cx, &home);
    activate(cx, window);

    press(cx, window, "cmd-shift-o");

    let newer_line = "Needs a newer SmithAgents";
    assert_eq!(
        row_texts(cx, window, &WorkspaceId::parse(NEWER).unwrap()),
        ["build box", newer_line],
        "no Open"
    );
    assert_eq!(
        row_texts(cx, window, &WorkspaceId::parse(BLANK).unwrap()),
        [BLANK, newer_line]
    );
}

#[gpui_kit::test]
fn a_held_list_still_lists_local_and_says_once_that_it_is_not_saved(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    fs::write(home.join(WORKSPACES_FILE), "{not json").unwrap();
    // Something at the set-aside name: the file cannot be set aside.
    fs::create_dir(home.join(SET_ASIDE_FILE)).unwrap();
    let Opened { window, root, .. } = open(cx, &home, vec![]);
    activate(cx, window);

    for _ in 0..2 {
        press(cx, window, "cmd-shift-o");
        assert!(page_shown(cx, &root));
        assert_eq!(
            row_texts(cx, window, &WorkspaceId::local()),
            ["Main", "Back to it", "Runtime: This computer"]
        );
        let mut notices = Vec::new();
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            notices = window.find_all(NOTICE_ID).into_iter().map(reads).collect();
        })
        .unwrap();
        assert_eq!(notices.len(), 1, "said once: {notices:?}");
        assert!(
            notices[0].starts_with("The list of Workspaces could not be read or set aside ("),
            "{}",
            notices[0]
        );
        assert!(
            notices[0].ends_with("). Changes to the list are not saved."),
            "{}",
            notices[0]
        );
        press(cx, window, "escape");
        assert!(!page_shown(cx, &root));
    }
}

/// The notices the start page draws, on a fresh frame.
fn page_notices(cx: &mut TestAppContext, window: WindowHandle<Root>) -> Vec<String> {
    let mut notices = Vec::new();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        notices = window.find_all(NOTICE_ID).into_iter().map(reads).collect();
    })
    .unwrap();
    notices
}

#[gpui_kit::test]
fn a_list_set_aside_is_said_on_the_page_for_the_whole_run(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    fs::write(home.join(WORKSPACES_FILE), "{not json").unwrap();
    let TwoOpened { window, root, .. } = open_listed(cx, &home);
    activate(cx, window);

    press(cx, window, "cmd-shift-o");
    assert_eq!(page_notices(cx, window), [LIST_SET_ASIDE_TEXT], "at launch");

    // A switch, to a Workspace made on the page, and back.
    click(cx, window, NEW_WORKSPACE_ID);
    type_text(cx, window, "Studio");
    click(cx, window, CREATE_ID);
    let created = open_id(cx, &root);
    assert!(!created.is_local());
    assert!(!page_shown(cx, &root));
    press(cx, window, "cmd-shift-o");
    assert_eq!(
        page_notices(cx, window),
        [LIST_SET_ASIDE_TEXT],
        "after a switch"
    );
    click(cx, window, workspace_open_id(&WorkspaceId::local()));
    assert_eq!(open_id(cx, &root), WorkspaceId::local());
    press(cx, window, "cmd-shift-o");
    assert_eq!(page_notices(cx, window), [LIST_SET_ASIDE_TEXT], "and back");
}

// ---- A new Workspace ------------------------------------------------------

fn mode(path: &Path) -> u32 {
    fs::metadata(path).unwrap().permissions().mode() & 0o777
}

fn workspace_name(cx: &mut TestAppContext, root: &Entity<AppRoot>) -> String {
    shell_state(cx, root).read_with(cx, |state, _| state.workspace_name().to_owned())
}

/// Whether the element `id` is drawn, on a fresh frame.
fn drawn(cx: &mut TestAppContext, window: WindowHandle<Root>, id: impl Into<ElementId>) -> bool {
    let id = id.into();
    let mut found = false;
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        found = window.try_find(id).is_some();
    })
    .unwrap();
    found
}

/// The name field `id` (a Workspace's or a runtime's) on a fresh frame: its
/// text, and whether it has the focus.
fn name_field(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    id: &'static str,
) -> (String, bool) {
    let mut field = (String::new(), false);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        let input = window.find(id);
        field = (
            input.value().unwrap_or_default().to_owned(),
            input.focused() == Some(true),
        );
    })
    .unwrap();
    field
}

/// [`open_listed`] (local alone when `home` has no list), in the active
/// window, with the page shown and its New form opened by its button.
fn open_form(cx: &mut TestAppContext, home: &Path) -> TwoOpened {
    let opened = open_listed(cx, home);
    activate(cx, opened.window);
    press(cx, opened.window, "cmd-shift-o");
    click(cx, opened.window, NEW_WORKSPACE_ID);
    opened
}

/// What `<home>/app-workspaces/` holds, by name.
fn folder_names(home: &Path) -> Vec<String> {
    fs::read_dir(home.join("app-workspaces"))
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect()
}

/// How many rows the page draws, on a fresh frame.
fn rows_drawn(cx: &mut TestAppContext, window: WindowHandle<Root>) -> usize {
    let mut rows = 0;
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        rows = window.find_all(ROW_NAME_ID).len();
    })
    .unwrap();
    rows
}

/// The list's file becomes a folder holding a file: no save can replace it.
fn block_the_list(home: &Path) {
    let file = home.join(WORKSPACES_FILE);
    let _ = fs::remove_file(&file);
    fs::create_dir(&file).unwrap();
    fs::write(file.join("kept"), "").unwrap();
}

#[gpui_kit::test]
fn creating_a_workspace_makes_its_folder_and_saves_it_then_opens_it(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    let TwoOpened {
        window,
        root,
        folders,
        ..
    } = open_form(cx, &home);
    assert_eq!(label(cx, window, FORM_TITLE_ID), "New Workspace");
    assert_eq!(chosen(cx, window, WHERE_ID), "This computer");
    assert_eq!(label(cx, window, CREATE_ID), "Create Workspace");
    assert_eq!(label(cx, window, CANCEL_FORM_ID), "Cancel");
    assert!(
        !drawn(cx, window, NEW_WORKSPACE_ID),
        "the form takes its place"
    );

    type_text(cx, window, " Studio ");
    click(cx, window, CREATE_ID);

    let id = open_id(cx, &root);
    assert!(!id.is_local());
    let json = read_json(&home.join(WORKSPACES_FILE));
    assert_eq!(
        json["workspaces"][1],
        json!({"id": id.as_str(), "name": "Studio", "runtime": {"kind": "local"}})
    );
    assert_eq!(json["last_opened"], id.as_str());
    let folder = home.join("app-workspaces").join(id.as_str());
    assert_eq!(mode(&folder), 0o700);
    assert_eq!(mode(&home.join("app-workspaces")), 0o700);
    assert_eq!(folders.borrow().last(), Some(&folder));
    assert_eq!(workspace_name(cx, &root), "Studio");
    assert!(!page_shown(cx, &root));
    assert!(shell_has_focus(cx, window), "the new Workspace's shell");

    // Shown again, the page lists it as the open one, and the form is gone.
    press(cx, window, "cmd-shift-o");
    assert_eq!(
        row_texts(cx, window, &id),
        ["Studio", "Back to it", "Runtime: This computer"]
    );
    assert!(!drawn(cx, window, FORM_ID));
    assert_eq!(label(cx, window, NEW_WORKSPACE_ID), "New Workspace");
}

#[gpui_kit::test]
fn enter_in_the_name_field_creates_the_workspace(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let TwoOpened { window, root, .. } = open_form(cx, dir.path());
    type_text(cx, window, "Studio");

    press(cx, window, "enter");

    assert!(!open_id(cx, &root).is_local());
    assert_eq!(workspace_name(cx, &root), "Studio");
    assert!(!page_shown(cx, &root));
}

#[gpui_kit::test]
fn a_blank_name_is_refused_under_the_field(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    let TwoOpened {
        window,
        root,
        folders,
        ..
    } = open_form(cx, &home);
    type_text(cx, window, "   ");

    click(cx, window, CREATE_ID);

    assert_eq!(label(cx, window, NAME_ERROR_ID), "Enter a name");
    assert!(!home.join(WORKSPACES_FILE).exists());
    assert!(!home.join("app-workspaces").exists());
    assert!(page_shown(cx, &root));
    assert_eq!(folders.borrow().len(), 1, "nothing opened");
    // The sentence goes once the name changes.
    click(cx, window, NAME_INPUT_ID);
    type_text(cx, window, "S");
    assert!(!drawn(cx, window, NAME_ERROR_ID));
}

#[gpui_kit::test]
fn a_name_longer_than_60_characters_is_refused_under_the_field(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    let TwoOpened { window, root, .. } = open_form(cx, &home);
    type_text(cx, window, &"é".repeat(61));

    press(cx, window, "enter");

    assert_eq!(
        label(cx, window, NAME_ERROR_ID),
        "A name has at most 60 characters."
    );
    assert!(!home.join(WORKSPACES_FILE).exists());
    assert_eq!(open_id(cx, &root), WorkspaceId::local());
    assert_eq!(
        name_field(cx, window, NAME_INPUT_ID),
        ("é".repeat(61), true),
        "kept"
    );
}

#[gpui_kit::test]
fn a_list_that_cannot_be_saved_opens_nothing(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    let TwoOpened {
        window,
        root,
        folders,
        ..
    } = open_form(cx, &home);
    // After the root opened: the save's rename fails.
    block_the_list(&home);
    type_text(cx, window, "Studio");

    click(cx, window, CREATE_ID);

    let said = label(cx, window, FORM_ERROR_ID);
    assert!(
        said.starts_with("Could not save the list of Workspaces: "),
        "{said}"
    );
    assert_eq!(
        root.read_with(cx, |root, _| root.list().workspaces().len()),
        1
    );
    assert_eq!(open_id(cx, &root), WorkspaceId::local());
    assert_eq!(folders.borrow().len(), 1, "no shell was built");
    assert_eq!(
        folder_names(&home),
        Vec::<String>::new(),
        "its folder went again"
    );
    assert!(home.join(WORKSPACES_FILE).join("kept").is_file());
    // The page and the form stay, with what was typed.
    assert!(page_shown(cx, &root));
    assert_eq!(name_field(cx, window, NAME_INPUT_ID).0, "Studio");
    assert_eq!(
        row_texts(cx, window, &WorkspaceId::local()),
        ["Main", "Back to it", "Runtime: This computer"]
    );
}

#[gpui_kit::test]
fn a_list_that_could_not_be_set_aside_creates_nothing(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    fs::write(home.join(WORKSPACES_FILE), "{not json").unwrap();
    // Something at the set-aside name: the file cannot be set aside.
    fs::create_dir(home.join(SET_ASIDE_FILE)).unwrap();
    let TwoOpened {
        window,
        root,
        folders,
        ..
    } = open_form(cx, &home);
    type_text(cx, window, "Studio");

    click(cx, window, CREATE_ID);

    let said = label(cx, window, FORM_ERROR_ID);
    assert!(
        said.starts_with("Could not save the list of Workspaces: "),
        "{said}"
    );
    assert_eq!(
        root.read_with(cx, |root, _| root.list().workspaces().len()),
        1
    );
    assert_eq!(open_id(cx, &root), WorkspaceId::local());
    assert_eq!(folders.borrow().len(), 1);
    assert!(
        !home.join("app-workspaces").exists(),
        "refused before any folder is made"
    );
    assert_eq!(
        fs::read_to_string(home.join(WORKSPACES_FILE)).unwrap(),
        "{not json",
        "the owner's file is never written over"
    );
    assert!(page_shown(cx, &root));
}

#[gpui_kit::test]
fn a_folder_that_cannot_be_made_creates_nothing(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    let TwoOpened {
        window,
        root,
        folders,
        ..
    } = open_form(cx, &home);
    // A file where the Workspaces' folders go.
    fs::write(home.join("app-workspaces"), "").unwrap();
    type_text(cx, window, "Studio");

    click(cx, window, CREATE_ID);

    let said = label(cx, window, FORM_ERROR_ID);
    let expected = format!(
        "Could not create the folder {}: something that is not a folder is there",
        home.join("app-workspaces").display()
    );
    assert_eq!(said, expected);
    assert_eq!(
        root.read_with(cx, |root, _| root.list().workspaces().len()),
        1
    );
    assert!(!home.join(WORKSPACES_FILE).exists(), "nothing was saved");
    assert_eq!(open_id(cx, &root), WorkspaceId::local());
    assert_eq!(folders.borrow().len(), 1, "nothing opened");
    // The page and the form stay, with what was typed, and no new row.
    assert!(page_shown(cx, &root));
    assert_eq!(name_field(cx, window, NAME_INPUT_ID).0, "Studio");
    assert_eq!(
        row_texts(cx, window, &WorkspaceId::local()),
        ["Main", "Back to it", "Runtime: This computer"]
    );
    assert_eq!(rows_drawn(cx, window), 1);
}

#[gpui_kit::test]
fn a_workspaces_folder_of_the_owners_keeps_its_mode(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    let workspaces = home.join("app-workspaces");
    fs::create_dir(&workspaces).unwrap();
    fs::set_permissions(&workspaces, fs::Permissions::from_mode(0o755)).unwrap();
    let TwoOpened { window, root, .. } = open_form(cx, &home);
    type_text(cx, window, "Studio");

    click(cx, window, CREATE_ID);

    let id = open_id(cx, &root);
    assert!(!id.is_local());
    assert_eq!(mode(&workspaces), 0o755);
    assert_eq!(mode(&workspaces.join(id.as_str())), 0o700);
    assert!(!page_shown(cx, &root));
}

#[gpui_kit::test]
fn escape_closes_the_form_then_the_page(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let TwoOpened { window, root, .. } = open_form(cx, dir.path());
    type_text(cx, window, "Stu");

    press(cx, window, "escape");
    assert!(!drawn(cx, window, FORM_ID));
    assert!(page_shown(cx, &root));
    assert!(drawn(cx, window, NEW_WORKSPACE_ID));

    press(cx, window, "escape");
    assert!(!page_shown(cx, &root));
}

#[gpui_kit::test]
fn cancel_closes_the_form_and_forgets_the_name(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    let TwoOpened { window, root, .. } = open_form(cx, &home);
    type_text(cx, window, "Stu");

    click(cx, window, CANCEL_FORM_ID);

    assert!(!drawn(cx, window, FORM_ID));
    assert!(page_shown(cx, &root));
    assert!(!home.join(WORKSPACES_FILE).exists());
    click(cx, window, NEW_WORKSPACE_ID);
    assert_eq!(name_field(cx, window, NAME_INPUT_ID), (String::new(), true));
}

#[gpui_kit::test]
fn the_name_field_takes_what_is_typed(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let TwoOpened { window, root, .. } = open_listed(cx, dir.path());
    activate(cx, window);

    // As the card's "New Workspace…" opens it.
    cx.update_window(window.into(), |_, window, cx| {
        root.update(cx, |root, cx| root.show_page_with_form(window, cx))
    })
    .unwrap();
    frame(cx, window);
    assert!(page_shown(cx, &root));
    assert_eq!(name_field(cx, window, NAME_INPUT_ID), (String::new(), true));

    type_text(cx, window, "Studio b");
    press(cx, window, "backspace");
    type_text(cx, window, "B");
    assert_eq!(
        name_field(cx, window, NAME_INPUT_ID),
        ("Studio B".to_owned(), true)
    );
    assert!(!shell_has_focus(cx, window));
}

#[gpui_kit::test]
fn cmd_shift_o_keeps_the_form_and_what_was_typed(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let TwoOpened { window, root, .. } = open_form(cx, dir.path());
    type_text(cx, window, "Stu");

    press(cx, window, "cmd-shift-o");

    assert!(page_shown(cx, &root));
    assert_eq!(
        name_field(cx, window, NAME_INPUT_ID),
        ("Stu".to_owned(), true)
    );
    type_text(cx, window, "dio");
    assert_eq!(
        name_field(cx, window, NAME_INPUT_ID),
        ("Studio".to_owned(), true)
    );
}

#[gpui_kit::test]
fn the_form_going_away_leaves_the_keys_with_the_page(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let TwoOpened { window, root, .. } = open_form(cx, dir.path());

    // Escape in the name field.
    press_alone(cx, window, "escape");
    assert!(!shell_has_keys_now(cx, window), "after Escape");
    assert!(page_shown(cx, &root));

    // Cancel: pressing it leaves the focus in the field, which goes away.
    click(cx, window, NEW_WORKSPACE_ID);
    cx.update_window(window.into(), |_, window, cx| {
        window.click(CANCEL_FORM_ID, cx)
    })
    .unwrap();
    assert!(!shell_has_keys_now(cx, window), "after Cancel");
    assert!(page_shown(cx, &root));

    // The page has the keys: Escape closes it.
    press(cx, window, "escape");
    assert!(!page_shown(cx, &root));
}

#[gpui_kit::test]
fn a_hand_edited_name_is_shown_on_one_line_and_cut_and_its_file_kept(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    let edited = format!("  Studio\nnorth {}  ", "é".repeat(60));
    let list = json!({"version": 1, "last_opened": STUDIO,
        "workspaces": [{"id": "local", "name": "Local", "runtime": {"kind": "local"}},
                       {"id": STUDIO, "name": edited, "runtime": {"kind": "local"}}]});
    fs::write(home.join(WORKSPACES_FILE), list.to_string()).unwrap();
    let written = fs::read_to_string(home.join(WORKSPACES_FILE)).unwrap();
    let TwoOpened { window, root, .. } = open_listed(cx, &home);
    activate(cx, window);
    let shown = format!("Studio north {}", "é".repeat(47));

    assert_eq!(workspace_name(cx, &root), shown, "the Workspace's name");
    press(cx, window, "cmd-shift-o");
    assert_eq!(label(cx, window, BACK_ID), format!("Back to {shown}"));
    assert_eq!(row_texts(cx, window, &studio())[0], shown);
    assert_eq!(
        fs::read_to_string(home.join(WORKSPACES_FILE)).unwrap(),
        written,
        "showing it changes nothing in the file"
    );

    // Opening another Workspace saves the list: the name stays as read.
    click(cx, window, workspace_open_id(&WorkspaceId::local()));
    assert_eq!(open_id(cx, &root), WorkspaceId::local());
    let json = read_json(&home.join(WORKSPACES_FILE));
    assert_eq!(json["workspaces"][1]["name"], edited.as_str());
}

#[gpui_kit::test]
fn a_name_of_only_control_characters_shows_the_id_everywhere(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    // Not blank to the file's check, empty once shown.
    let list = json!({"version": 1, "last_opened": STUDIO,
        "workspaces": [{"id": "local", "name": "Local", "runtime": {"kind": "local"}},
                       {"id": STUDIO, "name": "\u{7}\u{1b}", "runtime": {"kind": "local"}}]});
    fs::write(home.join(WORKSPACES_FILE), list.to_string()).unwrap();
    // Shells that start out connecting, as the app's do.
    let (mut offline, _) = offline_shells(&home, |_| vec![]);
    let shells: ShellFactory = Box::new(move |workspace, runtime, folder| ShellOptions {
        model: ShellModel::new(),
        ..offline(workspace, runtime, folder)
    });
    let (tab_host, _, _) = recording_engine();
    let (window, root) = open_root(
        cx,
        AppRootOptions {
            app_home: home.clone(),
            tab_host: Some(tab_host),
            shells,
            list_read_only: false,
            remote: no_remote(&home),
        },
    );
    activate(cx, window);

    assert_eq!(open_id(cx, &root), studio());
    assert_eq!(workspace_name(cx, &root), STUDIO);
    assert_eq!(
        status_text(cx, window),
        "Connecting to the daemon on this computer…"
    );
    press(cx, window, "cmd-shift-o");
    assert_eq!(label(cx, window, BACK_ID), format!("Back to {STUDIO}"));
    assert_eq!(row_texts(cx, window, &studio())[0], STUDIO);
}

#[gpui_kit::test]
fn the_guards_give_the_focus_back_to_the_open_form(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let TwoOpened { window, root, .. } = open_form(cx, dir.path());
    type_text(cx, window, "Stu");

    // The focus enters the shell's area: the title bar is the shell's.
    click(cx, window, TITLE_TEXT_ID);
    assert_eq!(
        name_field(cx, window, NAME_INPUT_ID),
        ("Stu".to_owned(), true)
    );

    // The focus is lost: a dialog over the page closes on Enter.
    cx.update_window(window.into(), |_, window, cx| {
        window.open_alert_dialog(cx, |alert, _, _| {
            alert
                .title("Remove Studio from this app?")
                .on_ok(|_, _, _| true)
        })
    })
    .unwrap();
    cx.run_until_parked();
    frame(cx, window);
    assert!(dialog_open(cx, window));
    press_alone(cx, window, "enter");
    assert!(!shell_has_keys_now(cx, window));
    assert_eq!(
        name_field(cx, window, NAME_INPUT_ID),
        ("Stu".to_owned(), true)
    );

    // Escape closes the form only.
    press(cx, window, "escape");
    assert!(!drawn(cx, window, FORM_ID));
    assert!(page_shown(cx, &root));
}

// ---- Another app process holds the list --------------------------------------

/// Local, then Studio, opened last: the list a second app process reads.
fn write_studio_last(home: &Path) -> Vec<u8> {
    write_list(home, json!(STUDIO));
    fs::read(home.join(WORKSPACES_FILE)).unwrap()
}

#[gpui_kit::test]
fn a_second_app_process_shows_the_list_and_says_once_that_it_is_not_saved(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    let written = write_studio_last(&home);

    let TwoOpened { window, root, .. } = open_listed_with(cx, &home, true);
    activate(cx, window);

    assert_eq!(open_id(cx, &root), studio(), "the list is read as always");
    assert_eq!(status_text(cx, window), LIST_READ_ONLY_TEXT);
    shell_state(cx, &root).update(cx, |state, cx| {
        state.dispatch(Action::ConnectionChanged(Connection::Connected), cx)
    });
    assert_eq!(status_text(cx, window), LIST_READ_ONLY_TEXT, "it lasts");
    press(cx, window, "cmd-shift-o");
    let mut notices = Vec::new();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        notices = window.find_all(NOTICE_ID).into_iter().map(reads).collect();
    })
    .unwrap();
    assert_eq!(notices, [LIST_READ_ONLY_TEXT]);
    assert_eq!(rows_drawn(cx, window), 2);
    assert_eq!(fs::read(home.join(WORKSPACES_FILE)).unwrap(), written);
}

#[gpui_kit::test]
fn a_create_in_a_second_app_process_is_refused_and_changes_nothing(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    let written = write_studio_last(&home);
    let TwoOpened {
        window,
        root,
        folders,
        ..
    } = open_listed_with(cx, &home, true);
    activate(cx, window);
    press(cx, window, "cmd-shift-o");
    click(cx, window, NEW_WORKSPACE_ID);
    type_text(cx, window, "Annex");

    click(cx, window, CREATE_ID);

    assert_eq!(label(cx, window, FORM_ERROR_ID), LIST_READ_ONLY_TEXT);
    assert_eq!(
        root.read_with(cx, |root, _| root.list().workspaces().len()),
        2
    );
    assert_eq!(rows_drawn(cx, window), 2);
    assert!(!home.join("app-workspaces").exists(), "no folder was made");
    assert_eq!(fs::read(home.join(WORKSPACES_FILE)).unwrap(), written);
    assert_eq!(open_id(cx, &root), studio());
    assert_eq!(folders.borrow().len(), 1);
    assert!(page_shown(cx, &root));
}

#[gpui_kit::test]
fn a_switch_in_a_second_app_process_works_and_writes_nothing(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    let written = write_studio_last(&home);
    let TwoOpened {
        window,
        root,
        folders,
        ..
    } = open_listed_with(cx, &home, true);

    open_workspace(cx, window, &root, &WorkspaceId::local());

    assert_eq!(open_id(cx, &root), WorkspaceId::local());
    assert_eq!(
        *folders.borrow(),
        vec![workspace_folder(&home, &studio()), home.clone()]
    );
    assert_eq!(
        fs::read(home.join(WORKSPACES_FILE)).unwrap(),
        written,
        "not remembered as last opened"
    );
    assert_eq!(
        status_text(cx, window),
        LIST_READ_ONLY_TEXT,
        "the new shell says it"
    );
}

// ---- Rename, Edit and Remove ----------------------------------------------

/// Opens the menu of Workspace `id`, by its button on its card.
fn open_row_menu(cx: &mut TestAppContext, window: WindowHandle<Root>, id: &WorkspaceId) {
    click(cx, window, workspace_menu_id(id));
}

/// Opens the menu of Workspace `id`'s first runtime, by its button on the
/// runtime's row.
fn open_runtime_menu(cx: &mut TestAppContext, window: WindowHandle<Root>, id: &WorkspaceId) {
    click(cx, window, runtime_menu_id(id, &id.to_string()));
}

/// The key of each runtime row of Workspace `id`, in order, as the root's
/// list gives them ([`RuntimeRowVm::key`]).
fn row_keys_of(
    root: &Entity<AppRoot>,
    cx: &mut TestAppContext,
    home: &Path,
    id: &WorkspaceId,
) -> Vec<String> {
    root.read_with(cx, |root, _| {
        workspace_rows(root.list(), root.open_id(), root.shown_runtime(), home)
    })
    .into_iter()
    .find(|row| &row.id == id)
    .map(|row| {
        row.runtimes
            .into_iter()
            .map(|runtime| runtime.key)
            .collect()
    })
    .unwrap_or_default()
}

/// What the open menu reads, top to bottom: its line above the items, when
/// it has one, then its items.
fn menu_lines(cx: &mut TestAppContext, window: WindowHandle<Root>) -> Vec<String> {
    let mut lines = Vec::new();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        lines = window
            .within("popup-menu")
            .find_all_by_role(Role::MenuItem)
            .into_iter()
            .map(reads)
            .collect();
    })
    .unwrap();
    lines
}

/// Chooses the item `label` of the open menu: a click where it is drawn.
fn choose_in_menu(cx: &mut TestAppContext, window: WindowHandle<Root>, label: &str) {
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        let at = window
            .within("popup-menu")
            .find_by_label(label)
            .bounds()
            .center();
        window.pointer_down(at, MouseButton::Left, cx);
        window.pointer_up(at, MouseButton::Left, cx);
    })
    .unwrap();
    cx.run_until_parked();
    frame(cx, window);
}

fn menu_open(cx: &mut TestAppContext, window: WindowHandle<Root>) -> bool {
    drawn(cx, window, "popup-menu")
}

/// `Remove…` in Workspace `id`'s menu: the question is open.
fn ask_to_remove(cx: &mut TestAppContext, window: WindowHandle<Root>, id: &WorkspaceId) {
    open_row_menu(cx, window, id);
    choose_in_menu(cx, window, REMOVE_LABEL);
    assert!(dialog_open(cx, window), "the question is asked");
}

/// [`rename`] or [`edit`]: what opens a form on a Workspace's card.
type OpenForm = fn(&mut TestAppContext, WindowHandle<Root>, &WorkspaceId);

/// `Rename…` in Workspace `id`'s menu: the Rename form is open.
fn rename(cx: &mut TestAppContext, window: WindowHandle<Root>, id: &WorkspaceId) {
    open_row_menu(cx, window, id);
    choose_in_menu(cx, window, RENAME_LABEL);
    assert!(drawn(cx, window, FORM_ID), "the form is open");
}

/// `Edit…` in the menu of Workspace `id`'s first runtime: its Edit form is
/// open.
fn edit(cx: &mut TestAppContext, window: WindowHandle<Root>, id: &WorkspaceId) {
    open_runtime_menu(cx, window, id);
    choose_in_menu(cx, window, EDIT_LABEL);
    assert!(drawn(cx, window, FORM_ID), "the form is open");
}

/// The id of the first runtime of Workspace `id`, in the root's list.
fn first_runtime(cx: &mut TestAppContext, root: &Entity<AppRoot>, id: &WorkspaceId) -> RuntimeId {
    root.read_with(cx, |root, _| {
        root.list()
            .get(id)
            .and_then(|workspace| workspace.first().id().cloned())
            .unwrap_or_else(|| RuntimeId::of_workspace(id))
    })
}

/// Whether the element `id` has the focus, on a fresh frame.
fn has_focus(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    id: impl Into<ElementId>,
) -> bool {
    let id = id.into();
    let mut focused = false;
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        focused = window.find(id).focused() == Some(true);
    })
    .unwrap();
    focused
}

/// The names in a list's file, in its order.
fn names(json: &Value) -> Vec<String> {
    json["workspaces"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| entry["name"].as_str().unwrap().to_owned())
        .collect()
}

/// The names in the root's list, in its order.
fn listed_names(cx: &mut TestAppContext, root: &Entity<AppRoot>) -> Vec<String> {
    root.read_with(cx, |root, _| {
        root.list()
            .workspaces()
            .iter()
            .map(|workspace| workspace.name.clone())
            .collect()
    })
}

/// Everything under `dir` but the list's own file, by its path from `dir`:
/// a file with its bytes, a folder with `None`.
fn every_file_with_its_bytes(dir: &Path) -> BTreeMap<PathBuf, Option<Vec<u8>>> {
    fn walk(base: &Path, dir: &Path, found: &mut BTreeMap<PathBuf, Option<Vec<u8>>>) {
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            let name = path.strip_prefix(base).unwrap().to_owned();
            if path.is_dir() {
                found.insert(name, None);
                walk(base, &path, found);
            } else {
                found.insert(name, Some(fs::read(&path).unwrap()));
            }
        }
    }
    let mut found = BTreeMap::new();
    walk(dir, dir, &mut found);
    found.remove(Path::new(WORKSPACES_FILE));
    found
}

/// The list local, Studio, then two entries of a newer kind: `build box`
/// and one whose name is empty.
fn write_list_with_newer(home: &Path) -> [Value; 2] {
    write_list(home, Value::Null);
    let newer = [
        json!({"id": NEWER, "name": "build box", "runtime": {"kind": "orbital", "at": "x"}}),
        json!({"id": BLANK, "name": "", "runtime": {"kind": "orbital"}}),
    ];
    let mut list = read_json(&home.join(WORKSPACES_FILE));
    list["workspaces"]
        .as_array_mut()
        .unwrap()
        .extend(newer.iter().cloned());
    fs::write(home.join(WORKSPACES_FILE), list.to_string()).unwrap();
    newer
}

#[gpui_kit::test]
fn removing_a_workspace_deletes_nothing_on_disk(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    write_list(&home, Value::Null);
    let studio_folder = workspace_folder(&home, &studio());
    for (file, bytes) in [
        ("app-state.json", "{}"),
        ("feedback/draft/draft.json", "{}"),
        ("run/daemon.log", "a line\n"),
        ("marker", "kept"),
    ] {
        let path = studio_folder.join(file);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, bytes).unwrap();
    }
    let TwoOpened { window, root, .. } = open_listed(cx, &home);
    activate(cx, window);
    let before = every_file_with_its_bytes(&home);
    assert!(before.contains_key(
        Path::new("app-workspaces")
            .join(STUDIO)
            .join("marker")
            .as_path()
    ));

    press(cx, window, "cmd-shift-o");
    ask_to_remove(cx, window, &studio());
    assert_eq!(
        label(cx, window, REMOVE_TITLE_ID),
        "Remove Studio from this app?"
    );
    assert_eq!(
        label(cx, window, REMOVE_DESCRIPTION_ID),
        format!(
            "Its folder, {}, stays on disk with its intents and chats. \
             Work it has queued keeps running until it is done.",
            studio_folder.display()
        )
    );
    assert_eq!(label(cx, window, REMOVE_CANCEL_ID), "Cancel");
    assert_eq!(label(cx, window, REMOVE_CONFIRM_ID), "Remove");
    click(cx, window, REMOVE_CONFIRM_ID);

    assert!(!dialog_open(cx, window));
    assert_eq!(names(&read_json(&home.join(WORKSPACES_FILE))), ["Local"]);
    assert_eq!(every_file_with_its_bytes(&home), before);
    assert_eq!(listed_names(cx, &root), ["Local"]);
    // The page stays, and lists what is left.
    assert!(page_shown(cx, &root));
    assert_eq!(rows_drawn(cx, window), 1);
    assert_eq!(open_id(cx, &root), WorkspaceId::local());
}

#[gpui_kit::test]
fn the_remove_question_names_the_sign_in_folder_it_finds_when_it_opens(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("no home: {e}"));
    let home = dir.path().to_owned();
    write_list(&home, Value::Null);
    let studio_folder = workspace_folder(&home, &studio());
    let claude = studio_folder.join("claude-config");
    fs::create_dir_all(&claude).unwrap();
    let TwoOpened { window, .. } = open_listed(cx, &home);
    activate(cx, window);
    cx.update(|cx| cx.set_reduce_motion(true));
    press(cx, window, "cmd-shift-o");
    let plain = format!(
        "Its folder, {}, stays on disk with its intents and chats. \
         Work it has queued keeps running until it is done.",
        studio_folder.display()
    );
    let found = SignInFolders {
        claude_config: true,
        ..SignInFolders::default()
    };

    // The folder is there when the question opens: its sentence follows.
    ask_to_remove(cx, window, &studio());
    let sentence = remove_folders_text(found, cfg!(target_os = "macos")).unwrap();
    assert_eq!(
        label(cx, window, REMOVE_DESCRIPTION_ID),
        format!("{plain} {sentence}")
    );
    click(cx, window, REMOVE_CANCEL_ID);
    assert!(!dialog_open(cx, window));

    // The folder is gone the next time it opens: the sentence with it.
    fs::remove_dir(&claude).unwrap();
    ask_to_remove(cx, window, &studio());
    assert_eq!(label(cx, window, REMOVE_DESCRIPTION_ID), plain);
}

#[gpui_kit::test]
fn remove_asks_first_and_enter_cancels(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    let TwoOpened { window, root, .. } = open_two(cx, &home);
    let written = fs::read(home.join(WORKSPACES_FILE)).unwrap();
    // The question closes at once: no frame of its exit follows.
    cx.update(|cx| cx.set_reduce_motion(true));
    activate(cx, window);
    press(cx, window, "cmd-shift-o");
    ask_to_remove(cx, window, &studio());
    cx.run_until_parked();
    assert!(
        has_focus(cx, window, REMOVE_CANCEL_ID),
        "the question keeps the focus, on Cancel"
    );

    press_alone(cx, window, "enter");

    assert!(
        !shell_has_keys_now(cx, window),
        "the shell under the page has the keys"
    );
    assert!(page_shown(cx, &root));
    assert!(!dialog_open(cx, window));
    assert_eq!(
        row_texts(cx, window, &studio()),
        ["Studio", "Open", "Runtime: This computer"]
    );
    assert_eq!(listed_names(cx, &root), ["Local", "Studio"]);
    assert_eq!(fs::read(home.join(WORKSPACES_FILE)).unwrap(), written);
}

#[gpui_kit::test]
fn escape_closes_the_remove_question_and_not_the_page(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    let TwoOpened { window, root, .. } = open_two(cx, &home);
    let written = fs::read(home.join(WORKSPACES_FILE)).unwrap();
    cx.update(|cx| cx.set_reduce_motion(true));
    activate(cx, window);
    press(cx, window, "cmd-shift-o");
    ask_to_remove(cx, window, &studio());

    press_alone(cx, window, "escape");

    assert!(
        !shell_has_keys_now(cx, window),
        "the shell under the page has the keys"
    );
    assert!(page_shown(cx, &root));
    assert!(!dialog_open(cx, window));
    assert_eq!(fs::read(home.join(WORKSPACES_FILE)).unwrap(), written);
    // The page has the keys: the next Escape closes it.
    press(cx, window, "escape");
    assert!(!page_shown(cx, &root));
    assert_eq!(listed_names(cx, &root), ["Local", "Studio"]);
}

#[gpui_kit::test]
fn the_open_workspace_can_be_renamed_but_not_removed_and_local_is_never_removed(
    cx: &mut TestAppContext,
) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    let written = write_studio_last(&home);
    let TwoOpened { window, root, .. } = open_listed(cx, &home);
    activate(cx, window);
    assert_eq!(open_id(cx, &root), studio());
    press(cx, window, "cmd-shift-o");

    open_row_menu(cx, window, &studio());
    assert_eq!(
        menu_lines(cx, window),
        [OPEN_ANOTHER_FIRST, "Rename…", "Add runtime…", "Remove…"]
    );
    // Remove… is disabled: choosing it does nothing, and the menu stays.
    choose_in_menu(cx, window, REMOVE_LABEL);
    assert!(menu_open(cx, window));
    assert!(!drawn(cx, window, FORM_ID));
    assert!(!dialog_open(cx, window));
    press(cx, window, "escape");
    assert!(!menu_open(cx, window));
    assert!(page_shown(cx, &root), "Escape closed the menu only");
    // Rename… works: a name is a label.
    open_row_menu(cx, window, &studio());
    choose_in_menu(cx, window, RENAME_LABEL);
    assert_eq!(label(cx, window, FORM_TITLE_ID), "Rename Studio");
    click(cx, window, CANCEL_FORM_ID);
    assert!(!drawn(cx, window, FORM_ID));

    // Its runtime's menu: Edit…, which works, and a Remove… that is
    // disabled under the line that says it is the Workspace's only runtime.
    open_runtime_menu(cx, window, &studio());
    assert_eq!(
        menu_lines(cx, window),
        [LAST_RUNTIME_TEXT, "Edit…", "Remove…"]
    );
    press(cx, window, "escape");
    assert!(!menu_open(cx, window));
    assert!(page_shown(cx, &root), "Escape closed the menu only");
    open_runtime_menu(cx, window, &studio());
    choose_in_menu(cx, window, EDIT_LABEL);
    assert_eq!(label(cx, window, FORM_TITLE_ID), "Edit This computer");
    click(cx, window, CANCEL_FORM_ID);

    // Local's menu: Rename…, which works, and no Remove…; its runtime's
    // Edit… works too.
    open_row_menu(cx, window, &WorkspaceId::local());
    assert_eq!(menu_lines(cx, window), ["Rename…", "Add runtime…"]);
    choose_in_menu(cx, window, RENAME_LABEL);
    assert_eq!(label(cx, window, FORM_TITLE_ID), "Rename Local");
    open_runtime_menu(cx, window, &WorkspaceId::local());
    assert_eq!(menu_lines(cx, window), ["Edit…"]);
    choose_in_menu(cx, window, EDIT_LABEL);
    assert_eq!(label(cx, window, FORM_TITLE_ID), "Edit This computer");

    assert!(root
        .update(cx, |root, cx| root.remove_workspace(&studio(), cx))
        .is_err());
    assert!(root
        .update(cx, |root, cx| root
            .remove_workspace(&WorkspaceId::local(), cx))
        .is_err());
    assert_eq!(
        root.read_with(cx, |root, _| root.list().workspaces().len()),
        2
    );
    assert_eq!(listed_names(cx, &root), ["Local", "Studio"]);
    assert_eq!(fs::read(home.join(WORKSPACES_FILE)).unwrap(), written);
    assert_eq!(rows_drawn(cx, window), 2);
}

#[gpui_kit::test]
fn renaming_checks_the_name_and_saves(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    let TwoOpened { window, root, .. } = open_two(cx, &home);
    let written = fs::read(home.join(WORKSPACES_FILE)).unwrap();
    activate(cx, window);
    press(cx, window, "cmd-shift-o");

    rename(cx, window, &studio());
    assert_eq!(label(cx, window, FORM_TITLE_ID), "Rename Studio");
    assert_eq!(
        name_field(cx, window, NAME_INPUT_ID),
        ("Studio".to_owned(), true)
    );
    assert_eq!(label(cx, window, SAVE_ID), "Save");
    assert_eq!(label(cx, window, CANCEL_FORM_ID), "Cancel");
    // A rename says nothing of a runtime: neither its line nor its fields.
    for id in [
        WHERE_ID,
        WHERE_SSH_ID,
        RUNTIME_NAME_INPUT_ID,
        DESTINATION_INPUT_ID,
    ] {
        assert!(!drawn(cx, window, id), "{id} is drawn");
    }
    assert!(
        !drawn(cx, window, NEW_WORKSPACE_ID),
        "the form takes its place"
    );

    // A blank name is refused under the field, and nothing is saved.
    press(cx, window, "cmd-a");
    type_text(cx, window, "   ");
    click(cx, window, SAVE_ID);
    assert_eq!(label(cx, window, NAME_ERROR_ID), "Enter a name");
    assert_eq!(fs::read(home.join(WORKSPACES_FILE)).unwrap(), written);
    assert_eq!(listed_names(cx, &root), ["Local", "Studio"]);

    // ⇧⌘O keeps the form and what was typed.
    press(cx, window, "cmd-shift-o");
    assert_eq!(
        name_field(cx, window, NAME_INPUT_ID),
        ("   ".to_owned(), true)
    );

    press(cx, window, "cmd-a");
    type_text(cx, window, " Lab ");
    click(cx, window, SAVE_ID);

    assert_eq!(
        names(&read_json(&home.join(WORKSPACES_FILE))),
        ["Local", "Lab"]
    );
    assert_eq!(listed_names(cx, &root), ["Local", "Lab"]);
    assert_eq!(
        row_texts(cx, window, &studio()),
        ["Lab", "Open", "Runtime: This computer"]
    );
    assert!(!drawn(cx, window, FORM_ID));
    assert!(page_shown(cx, &root));
    assert_eq!(open_id(cx, &root), WorkspaceId::local());
    // The keys are with the page: Escape closes it.
    press(cx, window, "escape");
    assert!(!page_shown(cx, &root));

    // The root checks the name again, with Create's check.
    let renamed = root.update(cx, |root, cx| {
        root.rename_workspace(&studio(), " \n ".into(), cx)
    });
    assert_eq!(renamed, Err("Enter a name".to_owned()));
    let renamed = root.update(cx, |root, cx| {
        root.rename_workspace(&studio(), " Annex\n wing ".into(), cx)
    });
    assert_eq!(renamed, Ok(()));
    assert_eq!(
        names(&read_json(&home.join(WORKSPACES_FILE))),
        ["Local", "Annex wing"]
    );
}

#[gpui_kit::test]
fn escape_closes_the_edit_form_then_the_page(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    let TwoOpened { window, root, .. } = open_two(cx, &home);
    let written = fs::read(home.join(WORKSPACES_FILE)).unwrap();
    activate(cx, window);
    // The Rename form, then a runtime's Edit form.
    for open in [rename as OpenForm, edit] {
        press(cx, window, "cmd-shift-o");
        open(cx, window, &studio());
        type_text(cx, window, " B");

        press(cx, window, "escape");
        assert!(!drawn(cx, window, FORM_ID));
        assert!(page_shown(cx, &root));
        assert!(drawn(cx, window, NEW_WORKSPACE_ID));
        assert_eq!(fs::read(home.join(WORKSPACES_FILE)).unwrap(), written);

        press(cx, window, "escape");
        assert!(!page_shown(cx, &root));
    }
}

#[gpui_kit::test]
fn the_rename_form_of_a_name_shown_as_its_id_starts_empty(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    // Not blank to the file's check, empty once shown: the row shows the id.
    let list = json!({"version": 1, "last_opened": null,
        "workspaces": [{"id": "local", "name": "Local", "runtime": {"kind": "local"}},
                       {"id": STUDIO, "name": "\u{7}\u{1b}", "runtime": {"kind": "local"}}]});
    fs::write(home.join(WORKSPACES_FILE), list.to_string()).unwrap();
    let written = fs::read(home.join(WORKSPACES_FILE)).unwrap();
    let TwoOpened { window, .. } = open_listed(cx, &home);
    activate(cx, window);
    press(cx, window, "cmd-shift-o");
    assert_eq!(row_texts(cx, window, &studio())[0], STUDIO);

    rename(cx, window, &studio());

    assert_eq!(label(cx, window, FORM_TITLE_ID), format!("Rename {STUDIO}"));
    assert_eq!(
        name_field(cx, window, NAME_INPUT_ID),
        (String::new(), true),
        "the id is not a name"
    );
    // Save cannot store the id as the name.
    click(cx, window, SAVE_ID);
    assert_eq!(label(cx, window, NAME_ERROR_ID), "Enter a name");
    assert_eq!(fs::read(home.join(WORKSPACES_FILE)).unwrap(), written);
}

#[gpui_kit::test]
fn edit_on_the_row_being_edited_keeps_its_form_and_what_was_typed(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let TwoOpened { window, root, .. } = open_two(cx, dir.path());
    activate(cx, window);
    press(cx, window, "cmd-shift-o");
    rename(cx, window, &studio());
    press(cx, window, "cmd-a");
    type_text(cx, window, "Lab");

    rename(cx, window, &studio());

    assert_eq!(label(cx, window, FORM_TITLE_ID), "Rename Studio");
    assert_eq!(
        name_field(cx, window, NAME_INPUT_ID),
        ("Lab".to_owned(), true)
    );
    type_text(cx, window, "s");
    assert_eq!(
        name_field(cx, window, NAME_INPUT_ID),
        ("Labs".to_owned(), true)
    );

    // The runtime's Edit… takes the Rename form's place; chosen again on
    // the runtime being edited, it keeps its form and what was typed.
    edit(cx, window, &studio());
    assert_eq!(label(cx, window, FORM_TITLE_ID), "Edit This computer");
    assert_eq!(
        name_field(cx, window, RUNTIME_NAME_INPUT_ID),
        (String::new(), true)
    );
    type_text(cx, window, "Laptop");
    edit(cx, window, &studio());
    assert_eq!(label(cx, window, FORM_TITLE_ID), "Edit This computer");
    assert_eq!(
        name_field(cx, window, RUNTIME_NAME_INPUT_ID),
        ("Laptop".to_owned(), true)
    );
    type_text(cx, window, "s");
    assert_eq!(
        name_field(cx, window, RUNTIME_NAME_INPUT_ID),
        ("Laptops".to_owned(), true)
    );

    // Rename… takes the Edit form's place, with nothing of before.
    rename(cx, window, &studio());
    assert_eq!(label(cx, window, FORM_TITLE_ID), "Rename Studio");
    assert_eq!(
        name_field(cx, window, NAME_INPUT_ID),
        ("Studio".to_owned(), true)
    );
    assert!(!drawn(cx, window, RUNTIME_NAME_INPUT_ID));
    assert_eq!(
        listed_names(cx, &root),
        ["Local", "Studio"],
        "nothing saved"
    );
}

#[gpui_kit::test]
fn edit_over_the_new_form_takes_its_place(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    write_list(dir.path(), Value::Null);
    let TwoOpened { window, root, .. } = open_form(cx, dir.path());

    // Rename…, then a runtime's Edit…, each over a New form.
    let forms: [(OpenForm, &str, &'static str, &str); 2] = [
        (rename, "Rename Studio", NAME_INPUT_ID, "Studio"),
        (edit, "Edit This computer", RUNTIME_NAME_INPUT_ID, ""),
    ];
    for (open, title, first, value) in forms {
        type_text(cx, window, "Annex");

        open(cx, window, &studio());

        assert_eq!(label(cx, window, FORM_TITLE_ID), title);
        assert_eq!(field(cx, window, first).0, value, "{title}");
        assert!(has_focus(cx, window, first), "{title}");
        assert!(!drawn(cx, window, WHERE_SSH_ID), "not the New form");
        assert_eq!(
            root.read_with(cx, |root, _| root.list().workspaces().len()),
            2
        );
        // What was typed in the New form is gone with it.
        click(cx, window, CANCEL_FORM_ID);
        click(cx, window, NEW_WORKSPACE_ID);
        assert_eq!(name_field(cx, window, NAME_INPUT_ID), (String::new(), true));
    }
}

#[gpui_kit::test]
fn new_workspace_over_an_edit_form_takes_its_place(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    let TwoOpened { window, root, .. } = open_two(cx, &home);
    let written = fs::read(home.join(WORKSPACES_FILE)).unwrap();
    activate(cx, window);
    press(cx, window, "cmd-shift-o");
    // A Rename form, then a runtime's Edit form, each with something typed.
    for open in [rename as OpenForm, edit] {
        open(cx, window, &studio());
        press(cx, window, "cmd-a");
        type_text(cx, window, "Lab");

        // As the card's "New Workspace…" opens it.
        cx.update_window(window.into(), |_, window, cx| {
            root.update(cx, |root, cx| root.show_page_with_form(window, cx))
        })
        .unwrap();
        frame(cx, window);

        assert_eq!(label(cx, window, FORM_TITLE_ID), "New Workspace");
        assert_eq!(chosen(cx, window, WHERE_ID), "This computer");
        assert_eq!(name_field(cx, window, NAME_INPUT_ID), (String::new(), true));
        assert_eq!(
            listed_names(cx, &root),
            ["Local", "Studio"],
            "nothing saved"
        );
        assert_eq!(fs::read(home.join(WORKSPACES_FILE)).unwrap(), written);
    }
}

#[gpui_kit::test]
fn the_edit_form_and_the_question_name_a_workspace_as_its_row_does(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    // Hand-edited names: the Workspace's on two lines, its runtime's with
    // spaces and a line break around it.
    let list = json!({"version": 1, "last_opened": null,
        "workspaces": [{"id": "local", "name": "Local", "runtime": {"kind": "local"}},
                       {"id": STUDIO, "name": "  Studio\nnorth ",
                        "runtime": {"kind": "local", "name": " Laptop\n"}}]});
    fs::write(home.join(WORKSPACES_FILE), list.to_string()).unwrap();
    let TwoOpened { window, .. } = open_listed(cx, &home);
    activate(cx, window);
    press(cx, window, "cmd-shift-o");
    assert_eq!(
        row_texts(cx, window, &studio()),
        ["Studio north", "Open", "Runtime: Laptop · This computer"]
    );

    rename(cx, window, &studio());
    assert_eq!(label(cx, window, FORM_TITLE_ID), "Rename Studio north");
    assert_eq!(name_field(cx, window, NAME_INPUT_ID).0, "Studio north");
    ask_to_remove(cx, window, &studio());
    assert_eq!(
        label(cx, window, REMOVE_TITLE_ID),
        "Remove Studio north from this app?"
    );
    press(cx, window, "escape");

    // The runtime's Edit form names it as its row does, and says its kind
    // as a line, not a choice; its placeholder is the default it would
    // have.
    edit(cx, window, &studio());
    assert_eq!(label(cx, window, FORM_TITLE_ID), "Edit Laptop");
    assert_eq!(
        field(cx, window, RUNTIME_NAME_INPUT_ID),
        ("Laptop".to_owned(), Some("This computer".to_owned()))
    );
    assert_eq!(label(cx, window, WHERE_ID), "Runtime: This computer");
    assert_ne!(
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            window.find(WHERE_ID).role()
        })
        .unwrap(),
        Some(Role::RadioGroup),
        "not a choice"
    );
    for id in [NAME_INPUT_ID, WHERE_SSH_ID, DESTINATION_INPUT_ID] {
        assert!(!drawn(cx, window, id), "{id} is drawn");
    }
    // The menu buttons are named after what they open.
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(
            window.find(workspace_menu_id(&studio())).label(),
            Some("Studio north menu")
        );
        assert_eq!(
            window
                .find(runtime_menu_id(&studio(), &studio().to_string()))
                .label(),
            Some("Laptop menu, a runtime of Studio north")
        );
    })
    .unwrap();
}

#[gpui_kit::test]
fn an_entry_of_a_newer_kind_can_be_renamed_and_removed(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    let [_, blank_entry] = write_list_with_newer(&home);
    let (newer, blank) = (
        WorkspaceId::parse(NEWER).unwrap(),
        WorkspaceId::parse(BLANK).unwrap(),
    );
    let TwoOpened { window, root, .. } = open_listed(cx, &home);
    activate(cx, window);
    press(cx, window, "cmd-shift-o");
    assert_eq!(
        row_texts(cx, window, &newer),
        ["build box", "Needs a newer SmithAgents"],
        "no Open"
    );
    let key = row_keys_of(&root, cx, &home, &newer).remove(0);
    assert!(drawn(cx, window, runtime_row_id(&newer, &key)), "its row");
    assert!(
        drawn(cx, window, runtime_menu_id(&newer, &key)),
        "its runtime has a menu: Remove… alone"
    );

    open_row_menu(cx, window, &newer);
    assert_eq!(
        menu_lines(cx, window),
        ["Rename…", "Add runtime…", "Remove…"]
    );
    choose_in_menu(cx, window, REMOVE_LABEL);
    assert_eq!(
        label(cx, window, REMOVE_TITLE_ID),
        "Remove build box from this app?"
    );
    assert_eq!(
        label(cx, window, REMOVE_DESCRIPTION_ID),
        "Nothing on disk is deleted."
    );
    click(cx, window, REMOVE_CONFIRM_ID);

    let json = read_json(&home.join(WORKSPACES_FILE));
    let ids: Vec<&str> = json["workspaces"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| entry["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, ["local", STUDIO, BLANK]);
    assert_eq!(json["workspaces"][2], blank_entry, "kept as read");
    assert_eq!(rows_drawn(cx, window), 3);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find(workspace_row_id(&newer)).is_none());
    })
    .unwrap();

    // An empty name: the card and the question show its id. Its runtime is
    // never edited.
    assert_eq!(row_texts(cx, window, &blank)[0], BLANK);
    ask_to_remove(cx, window, &blank);
    assert_eq!(
        label(cx, window, REMOVE_TITLE_ID),
        format!("Remove {BLANK} from this app?")
    );
    press(cx, window, "escape");
    assert!(!dialog_open(cx, window));
    let runtime = first_runtime(cx, &root, &blank);
    assert_eq!(
        root.update(cx, |root, cx| root.edit_runtime(
            &blank,
            &runtime,
            Some("Annex".into()),
            Place::ThisComputer,
            cx
        )),
        Err(NEWER_KIND_TEXT.to_owned())
    );
    assert_eq!(
        read_json(&home.join(WORKSPACES_FILE))["workspaces"][2],
        blank_entry
    );

    // Renamed, from its menu: the name, and nothing else, changes.
    rename(cx, window, &blank);
    assert_eq!(label(cx, window, FORM_TITLE_ID), format!("Rename {BLANK}"));
    assert_eq!(name_field(cx, window, NAME_INPUT_ID), (String::new(), true));
    type_text(cx, window, "Annex");
    click(cx, window, SAVE_ID);
    let mut renamed = blank_entry.clone();
    renamed["name"] = json!("Annex");
    assert_eq!(
        read_json(&home.join(WORKSPACES_FILE))["workspaces"][2],
        renamed
    );
    assert_eq!(row_texts(cx, window, &blank), ["Annex", NEWER_KIND_TEXT]);
}

#[gpui_kit::test]
fn the_remove_question_gives_the_focus_back_to_the_open_form(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    write_list(&home, Value::Null);
    cx.update(|cx| cx.set_reduce_motion(true));
    let TwoOpened { window, root, .. } = open_form(cx, &home);
    type_text(cx, window, "Stu");

    for key in ["enter", "escape"] {
        ask_to_remove(cx, window, &studio());
        press_alone(cx, window, key);
        assert!(!shell_has_keys_now(cx, window), "{key}");
        assert_eq!(
            name_field(cx, window, NAME_INPUT_ID),
            ("Stu".to_owned(), true),
            "{key}"
        );
    }
    ask_to_remove(cx, window, &studio());
    click(cx, window, REMOVE_CONFIRM_ID);
    assert_eq!(listed_names(cx, &root), ["Local"]);
    assert_eq!(
        name_field(cx, window, NAME_INPUT_ID),
        ("Stu".to_owned(), true),
        "removed"
    );

    // Escape closes the form only.
    press(cx, window, "escape");
    assert!(!drawn(cx, window, FORM_ID));
    assert!(page_shown(cx, &root));
}

#[gpui_kit::test]
fn removing_the_workspace_being_edited_closes_its_form(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    // local, Studio and Lab, each with this computer as its runtime.
    write_list(&home, Value::Null);
    let mut list = read_json(&home.join(WORKSPACES_FILE));
    list["workspaces"]
        .as_array_mut()
        .unwrap()
        .push(json!({"id": LAB, "name": "Lab", "runtime": {"kind": "local"}}));
    fs::write(home.join(WORKSPACES_FILE), list.to_string()).unwrap();
    let lab = WorkspaceId::parse(LAB).unwrap();
    let TwoOpened { window, root, .. } = open_listed(cx, &home);
    activate(cx, window);
    press(cx, window, "cmd-shift-o");
    let page = root.read_with(cx, |root, _| root.page().clone());
    let lab_runtime = first_runtime(cx, &root, &lab);

    // Studio's Rename form, then the Edit form of Lab's runtime, each with
    // something typed, and what its Save says.
    let forms: [(OpenForm, WorkspaceId, PageEvent, &[&str]); 2] = [
        (
            rename,
            studio(),
            PageEvent::Rename {
                id: studio(),
                name: "Studios".into(),
            },
            &["Local", "Lab"],
        ),
        (
            edit,
            lab.clone(),
            PageEvent::EditRuntime {
                workspace: lab.clone(),
                runtime: lab_runtime,
                name: Some("Laptop".into()),
                place: Place::ThisComputer,
            },
            &["Local"],
        ),
    ];
    for (open, id, save, left) in forms {
        open(cx, window, &id);
        type_text(cx, window, "s");

        // Removed through the root: its list changes, and the page with it.
        ask_to_remove(cx, window, &id);
        click(cx, window, REMOVE_CONFIRM_ID);

        assert_eq!(listed_names(cx, &root), left);
        assert!(!drawn(cx, window, FORM_ID), "nothing left to edit");
        assert!(page_shown(cx, &root));

        // A Save after the entry has gone: Enter, the form's primary button
        // in its fields, then what its Save says, reaching the root. Nothing
        // is saved, to that entry or another, and nothing panics. That the
        // root refuses an id no longer listed is pinned by
        // `an_edit_refused_changes_nothing_in_the_list`.
        let written = fs::read(home.join(WORKSPACES_FILE)).unwrap();
        let listed = root.read_with(cx, |root, _| root.list().clone());
        press(cx, window, "enter");
        page.update(cx, |_, cx| cx.emit(save));
        frame(cx, window);
        assert_eq!(fs::read(home.join(WORKSPACES_FILE)).unwrap(), written);
        assert_eq!(root.read_with(cx, |root, _| root.list().clone()), listed);
        assert!(!drawn(cx, window, FORM_ID));
        assert!(!drawn(cx, window, FORM_ERROR_ID));
        assert!(page_shown(cx, &root));
    }
    press(cx, window, "escape");
    assert!(!page_shown(cx, &root), "the page has the keys");
}

#[gpui_kit::test]
fn a_rename_that_cannot_be_saved_is_taken_back(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    let TwoOpened { window, root, .. } = open_two(cx, &home);
    activate(cx, window);
    let before = root.read_with(cx, |root, _| root.list().clone());
    // After the root opened: the save's rename fails.
    block_the_list(&home);
    press(cx, window, "cmd-shift-o");
    rename(cx, window, &studio());
    press(cx, window, "cmd-a");
    type_text(cx, window, "Lab");

    click(cx, window, SAVE_ID);

    let said = label(cx, window, FORM_ERROR_ID);
    assert!(
        said.starts_with("Could not save the list of Workspaces: "),
        "{said}"
    );
    assert_eq!(listed_names(cx, &root), ["Local", "Studio"]);
    assert_eq!(row_texts(cx, window, &studio())[0], "Studio");
    assert!(home.join(WORKSPACES_FILE).join("kept").is_file());
    // The form stays, with what was typed.
    assert_eq!(name_field(cx, window, NAME_INPUT_ID).0, "Lab");
    assert!(page_shown(cx, &root));

    // A runtime's edit, the same: taken back in memory too.
    edit(cx, window, &studio());
    type_text(cx, window, "Laptop");
    click(cx, window, SAVE_ID);
    let said = label(cx, window, FORM_ERROR_ID);
    assert!(
        said.starts_with("Could not save the list of Workspaces: "),
        "{said}"
    );
    assert_eq!(root.read_with(cx, |root, _| root.list().clone()), before);
    assert_eq!(
        row_texts(cx, window, &studio()),
        ["Studio", "Open", "Runtime: This computer"]
    );
    assert_eq!(
        name_field(cx, window, RUNTIME_NAME_INPUT_ID),
        ("Laptop".to_owned(), true)
    );
    assert!(home.join(WORKSPACES_FILE).join("kept").is_file());
}

#[gpui_kit::test]
fn a_remove_that_cannot_be_saved_is_taken_back(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    let TwoOpened { window, root, .. } = open_two(cx, &home);
    activate(cx, window);
    block_the_list(&home);
    press(cx, window, "cmd-shift-o");
    ask_to_remove(cx, window, &studio());

    click(cx, window, REMOVE_CONFIRM_ID);

    let said = label(cx, window, REMOVE_ERROR_ID);
    assert!(
        said.starts_with("Could not save the list of Workspaces: "),
        "{said}"
    );
    assert_eq!(listed_names(cx, &root), ["Local", "Studio"]);
    assert_eq!(rows_drawn(cx, window), 2);
    assert_eq!(
        row_texts(cx, window, &studio()),
        ["Studio", "Open", "Runtime: This computer"]
    );
    assert!(home.join(WORKSPACES_FILE).join("kept").is_file());
    // The sentence goes with the page.
    press(cx, window, "escape");
    press(cx, window, "cmd-shift-o");
    assert!(!drawn(cx, window, REMOVE_ERROR_ID));
}

#[gpui_kit::test]
fn an_edit_in_a_second_app_process_is_refused_and_changes_nothing(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    write_list(&home, Value::Null);
    let written = fs::read(home.join(WORKSPACES_FILE)).unwrap();
    let TwoOpened { window, root, .. } = open_listed_with(cx, &home, true);
    activate(cx, window);
    let before = root.read_with(cx, |root, _| root.list().clone());
    press(cx, window, "cmd-shift-o");
    // A rename, then a runtime's edit.
    for open in [rename as OpenForm, edit] {
        open(cx, window, &studio());
        press(cx, window, "cmd-a");
        type_text(cx, window, "Lab");

        click(cx, window, SAVE_ID);

        assert_eq!(label(cx, window, FORM_ERROR_ID), LIST_READ_ONLY_TEXT);
        assert_eq!(listed_names(cx, &root), ["Local", "Studio"]);
        assert_eq!(root.read_with(cx, |root, _| root.list().clone()), before);
        assert_eq!(
            row_texts(cx, window, &studio()),
            ["Studio", "Open", "Runtime: This computer"]
        );
        assert_eq!(fs::read(home.join(WORKSPACES_FILE)).unwrap(), written);
        assert!(drawn(cx, window, FORM_ID), "the form stays");
    }
}

#[gpui_kit::test]
fn a_remove_in_a_second_app_process_is_refused_and_changes_nothing(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    write_list(&home, Value::Null);
    let written = fs::read(home.join(WORKSPACES_FILE)).unwrap();
    let TwoOpened { window, root, .. } = open_listed_with(cx, &home, true);
    activate(cx, window);
    press(cx, window, "cmd-shift-o");
    ask_to_remove(cx, window, &studio());

    click(cx, window, REMOVE_CONFIRM_ID);

    assert_eq!(label(cx, window, REMOVE_ERROR_ID), LIST_READ_ONLY_TEXT);
    assert_eq!(listed_names(cx, &root), ["Local", "Studio"]);
    assert_eq!(rows_drawn(cx, window), 2);
    assert_eq!(fs::read(home.join(WORKSPACES_FILE)).unwrap(), written);
    assert!(root
        .update(cx, |root, cx| root.remove_workspace(&studio(), cx))
        .is_err());
    assert_eq!(listed_names(cx, &root), ["Local", "Studio"]);
}

// ---- The Workspace card ---------------------------------------------------

/// The element `id`'s bounds on a fresh frame.
fn bounds(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    id: impl Into<ElementId>,
) -> Bounds<Pixels> {
    let id = id.into();
    let mut found = Bounds::default();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        found = window.find(id).bounds();
    })
    .unwrap();
    found
}

/// The texts painted inside the element `id`, in paint order, on a fresh
/// frame.
fn texts_in(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    id: impl Into<ElementId>,
) -> Vec<String> {
    let id = id.into();
    let mut found = Vec::new();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        let within = window.find(id).path().to_vec();
        found = test_support::texts(window)
            .iter()
            .filter(|text| text.path().starts_with(&within))
            .map(|text| text.text().to_owned())
            .collect();
    })
    .unwrap();
    found
}

/// What the open menu reads, top to bottom: each item's text, a checked one
/// with "✓ " before it, and "---" for the separator, which has none.
fn card_menu(cx: &mut TestAppContext, window: WindowHandle<Root>) -> Vec<String> {
    let mut lines = Vec::new();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        let texts = test_support::texts(window);
        lines = window
            .within("popup-menu")
            .find_all_by_role(Role::MenuItem)
            .into_iter()
            .map(|item| {
                let text: Vec<&str> = texts
                    .iter()
                    .filter(|text| text.path().starts_with(item.path()))
                    .map(|text| text.text())
                    .collect();
                match (text.join(" "), item.checked()) {
                    (text, _) if text.is_empty() => "---".to_owned(),
                    (text, Some(true)) => format!("✓ {text}"),
                    (text, _) => text,
                }
            })
            .collect();
    })
    .unwrap();
    lines
}

/// Opens the card's menu by a click on the card.
fn open_card_menu(cx: &mut TestAppContext, window: WindowHandle<Root>) {
    click(cx, window, CARD_ID);
    assert!(menu_open(cx, window), "the card's menu is open");
}

/// The card's label, which ends with the connection's state.
fn card_label(cx: &mut TestAppContext, window: WindowHandle<Root>) -> String {
    label(cx, window, CARD_ID)
}

#[gpui_kit::test]
fn the_card_sits_above_the_agents(cx: &mut TestAppContext) {
    let home = tempfile::tempdir().unwrap();
    let Opened { window, .. } = open(cx, home.path(), vec![agent("Mercury")]);

    assert_eq!(card_label(cx, window), "Workspace Main, connected");
    assert_eq!(texts_in(cx, window, CARD_ID), ["Main"]);
    assert_eq!(
        texts_in(cx, window, CARD_RUNTIME_ID),
        ["Runtime: This computer"]
    );
    let card = bounds(cx, window, CARD_ID);
    let line = bounds(cx, window, CARD_RUNTIME_ID);
    let left = bounds(cx, window, LEFT_PANE_ID);
    let agents = bounds(cx, window, EXPANDED_TITLE_ID);
    for element in [card, line] {
        assert!(
            element.bottom() <= agents.top(),
            "{element:?} above {agents:?}"
        );
        assert!(
            element.top() >= left.top()
                && element.left() >= left.left()
                && element.right() <= left.right(),
            "in the left pane: {element:?} in {left:?}"
        );
    }
    // The dot, inside the card.
    let dot = bounds(cx, window, CARD_DOT_ID);
    assert!(card.contains(&dot.center()), "{dot:?} in {card:?}");
}

#[gpui_kit::test]
fn the_runtimes_line_is_its_own_element_under_the_workspaces_button(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    write_list(&home, json!(STUDIO));
    let TwoOpened { window, root, .. } = open_listed(cx, &home);
    assert_eq!(open_id(cx, &root), studio());

    // The Workspace's button holds its name; the runtime's line is drawn
    // apart from it.
    assert_eq!(texts_in(cx, window, CARD_ID), ["Studio"]);
    assert_eq!(
        texts_in(cx, window, CARD_RUNTIME_ID),
        ["Runtime: This computer"]
    );
    // Under the button and not inside it; in the card, above the agents.
    let (button, line) = (
        bounds(cx, window, CARD_ID),
        bounds(cx, window, CARD_RUNTIME_ID),
    );
    assert!(line.top() >= button.bottom(), "{line:?} under {button:?}");
    assert!(
        !button.contains(&line.center()),
        "{line:?} out of {button:?}"
    );
    let left = bounds(cx, window, LEFT_PANE_ID);
    assert!(
        line.left() >= left.left() && line.right() <= left.right(),
        "{line:?} in {left:?}"
    );
    assert!(line.bottom() <= bounds(cx, window, EXPANDED_TITLE_ID).top());

    // Each has its own name, and each says the connection.
    assert_eq!(card_label(cx, window), "Workspace Studio, connected");
    let node_of_line = node(cx, window, CARD_RUNTIME_ID);
    assert_eq!(node_of_line.role(), Some(Role::Group));
    assert_eq!(
        node_of_line.label(),
        Some("Runtime: This computer, connected")
    );
    let version = format!("Daemon {VERSION}, protocol {PROTOCOL}");
    assert_eq!(
        node_of_line.description(),
        Some(format!("Connected. {version}. {NO_READINGS_TEXT}").as_str())
    );
    // The popover shows in an active window, as in the app: the activation
    // has completed before the pointer rests on the line.
    activate(cx, window);
    assert_eq!(
        rested_popover(cx, window, CARD_RUNTIME_ID),
        [
            "Runtime: This computer",
            "Connected",
            version.as_str(),
            NO_READINGS_TEXT
        ]
    );

    // A click on the line opens nothing, and takes no focus.
    click(cx, window, CARD_RUNTIME_ID);
    assert!(!menu_open(cx, window), "a click on the line");
    assert!(!line_has_focus(cx, window));
    assert!(!page_shown(cx, &root));
    point_at(cx, window, STATUS_BAR_ID);
    wait(cx, window, CLOSE_DELAY);

    // Tab reaches the button, then the line; Enter and Space on the line
    // open nothing either.
    tab_to(cx, window, CARD_ID);
    assert!(card_has_focus(cx, window));
    press(cx, window, "tab");
    assert!(line_has_focus(cx, window), "then the line");
    for key in ["enter", "space"] {
        press(cx, window, key);
        assert!(!menu_open(cx, window), "{key} on the line");
        assert!(!page_shown(cx, &root), "{key}");
        assert!(line_has_focus(cx, window), "{key}: the focus stays");
    }

    // A click on the button opens the Workspace's menu.
    open_card_menu(cx, window);
    assert_eq!(
        card_menu(cx, window),
        ["Local", "✓ Studio", "---", "New Workspace…", "Workspaces…"]
    );
}

#[gpui_kit::test]
fn the_card_menu_lists_the_workspaces_and_opens_the_one_chosen(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    write_list(&home, Value::Null);
    let mut list = read_json(&home.join(WORKSPACES_FILE));
    list["workspaces"]
        .as_array_mut()
        .unwrap()
        .push(json!({"id": NEWER, "name": "build box", "runtime": {"kind": "orbital"}}));
    fs::write(home.join(WORKSPACES_FILE), list.to_string()).unwrap();
    let TwoOpened {
        window,
        root,
        folders,
        ..
    } = open_listed(cx, &home);
    activate(cx, window);
    let first = shell_state(cx, &root).downgrade();

    open_card_menu(cx, window);
    assert_eq!(
        card_menu(cx, window),
        ["✓ Local", "Studio", "---", "New Workspace…", "Workspaces…"],
        "no build box"
    );
    assert_eq!(label(cx, window, workspace_choice_id(&studio())), "Studio");
    assert_eq!(label(cx, window, NEW_WORKSPACE_ITEM_ID), "New Workspace…");
    assert_eq!(label(cx, window, WORKSPACES_ITEM_ID), "Workspaces…");

    click(cx, window, workspace_choice_id(&studio()));

    assert_eq!(open_id(cx, &root), studio());
    assert_eq!(card_label(cx, window), "Workspace Studio, connected");
    assert!(!menu_open(cx, window));
    assert!(!page_shown(cx, &root));
    assert!(shell_has_focus(cx, window), "the new Workspace's shell");
    assert!(
        first.upgrade().is_none(),
        "the old shell's state is gone: its card does not keep it"
    );
    assert_eq!(
        *folders.borrow(),
        vec![home.clone(), workspace_folder(&home, &studio())]
    );
    assert_eq!(
        read_json(&home.join(WORKSPACES_FILE))["last_opened"],
        STUDIO
    );
    // The new card's menu checks the new one.
    open_card_menu(cx, window);
    assert_eq!(
        card_menu(cx, window),
        ["Local", "✓ Studio", "---", "New Workspace…", "Workspaces…"]
    );
}

#[gpui_kit::test]
fn choosing_the_open_workspace_in_the_card_menu_does_nothing(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    let TwoOpened {
        window,
        root,
        folders,
        ..
    } = open_two(cx, &home);
    activate(cx, window);
    let written = fs::read(home.join(WORKSPACES_FILE)).unwrap();
    let shell = current_shell(cx, &root);

    open_card_menu(cx, window);
    click(cx, window, workspace_choice_id(&WorkspaceId::local()));

    assert_eq!(current_shell(cx, &root), shell, "nothing was torn down");
    assert_eq!(folders.borrow().len(), 1, "no shell was built");
    assert_eq!(fs::read(home.join(WORKSPACES_FILE)).unwrap(), written);
    assert!(!menu_open(cx, window));
    assert!(!page_shown(cx, &root));
}

#[gpui_kit::test]
fn new_workspace_and_workspaces_open_the_page(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let TwoOpened { window, root, .. } = open_two(cx, dir.path());
    activate(cx, window);

    open_card_menu(cx, window);
    click(cx, window, NEW_WORKSPACE_ITEM_ID);
    assert!(page_shown(cx, &root));
    assert!(drawn(cx, window, FORM_ID));
    assert_eq!(name_field(cx, window, NAME_INPUT_ID), (String::new(), true));
    assert!(!menu_open(cx, window));

    press(cx, window, "escape");
    assert!(page_shown(cx, &root), "the first Escape closes the form");
    press(cx, window, "escape");
    assert!(!page_shown(cx, &root));
    assert!(shell_has_focus(cx, window));

    open_card_menu(cx, window);
    click(cx, window, WORKSPACES_ITEM_ID);
    assert!(page_shown(cx, &root));
    assert!(!drawn(cx, window, FORM_ID));
    assert!(!shell_has_focus(cx, window), "the page has the keys");
    press(cx, window, "escape");
    assert!(!page_shown(cx, &root));
    assert!(shell_has_focus(cx, window));
}

#[gpui_kit::test]
fn a_compact_card_is_the_initial_with_its_dot(cx: &mut TestAppContext) {
    let home = tempfile::tempdir().unwrap();
    let Opened { window, root, .. } = open(cx, home.path(), vec![agent("Mercury")]);
    shell_state(cx, &root).update(cx, |state, cx| {
        state.set_left_pane_mode(LeftPaneMode::Compact, cx)
    });
    frame(cx, window);

    assert_eq!(texts_in(cx, window, CARD_ID), ["M"]);
    assert_eq!(
        card_label(cx, window),
        "Workspace Main, Runtime: This computer, connected"
    );
    let card = bounds(cx, window, CARD_ID);
    assert!(card.contains(&bounds(cx, window, CARD_DOT_ID).center()));
    let left = bounds(cx, window, LEFT_PANE_ID);
    assert!(card.left() >= left.left() && card.right() <= left.right());

    // The runtime's popover is on the card itself, and names the Workspace
    // first: the compact card shows only its initial.
    assert_eq!(popover(cx, window), None, "nothing before hovering");
    let version = version_line();
    assert_eq!(
        rested_popover(cx, window, CARD_ID),
        [
            "Main",
            "Runtime: This computer",
            "Connected",
            version.as_str(),
            NO_READINGS_TEXT
        ]
    );

    // Its menu is the same.
    open_card_menu(cx, window);
    assert_eq!(
        card_menu(cx, window),
        ["✓ Main", "---", "New Workspace…", "Workspaces…"]
    );
}

/// The color the card's dot is painted with, on a fresh frame.
fn dot_paint(cx: &mut TestAppContext, window: WindowHandle<Root>) -> gpui_kit::Background {
    let at = bounds(cx, window, CARD_DOT_ID).center();
    let mut paint = None;
    cx.update_window(window.into(), |_, window, _| {
        paint = Some(painted_at(window, at));
    })
    .unwrap();
    paint.unwrap()
}

#[gpui_kit::test]
fn the_dot_follows_the_connection(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    // The link's last failure, as the shell reads it.
    let mismatch = Rc::new(Cell::new(false));
    let (mut offline, _) = offline_shells(&home, |_| vec![]);
    let failing = mismatch.clone();
    let shells: ShellFactory = Box::new(move |workspace, runtime, folder| {
        let failing = failing.clone();
        ShellOptions {
            link_failure: Some(Rc::new(move || {
                failing.get().then(|| LinkFailure::VersionMismatch {
                    running: "0.0.9".into(),
                    expected: "0.1.0".into(),
                })
            })),
            ..offline(workspace, runtime, folder)
        }
    });
    let (tab_host, _, _) = recording_engine();
    let (window, root) = open_root(
        cx,
        AppRootOptions {
            app_home: home.clone(),
            tab_host: Some(tab_host),
            shells,
            list_read_only: false,
            remote: no_remote(&home),
        },
    );
    let native = dark_native();
    let connection = |cx: &mut TestAppContext, connection: Connection| {
        shell_state(cx, &root).update(cx, |state, cx| {
            state.dispatch(Action::ConnectionChanged(connection), cx)
        });
        frame(cx, window);
    };
    // What the dot shows is said in words: in the Workspace's button's name
    // and in the runtime's line's.
    let names =
        |cx: &mut TestAppContext| [card_label(cx, window), label(cx, window, CARD_RUNTIME_ID)];
    assert_eq!(
        names(cx),
        [
            "Workspace Main, connected",
            "Runtime: This computer, connected"
        ]
    );
    assert_eq!(
        dot_paint(cx, window),
        token_background(&native, "status-ok")
    );

    connection(cx, Connection::Reconnecting);
    assert_eq!(
        names(cx),
        [
            "Workspace Main, connecting",
            "Runtime: This computer, connecting"
        ]
    );
    assert_eq!(
        dot_paint(cx, window),
        token_background(&native, "status-warn")
    );

    // Another daemon version runs: the one failure a local link does not
    // get over by itself.
    mismatch.set(true);
    connection(cx, Connection::Reconnecting);
    assert_eq!(
        names(cx),
        [
            "Workspace Main, not connected",
            "Runtime: This computer, not connected"
        ]
    );
    assert_eq!(
        dot_paint(cx, window),
        token_background(&native, "status-error")
    );

    mismatch.set(false);
    connection(cx, Connection::Connected);
    assert_eq!(
        names(cx),
        [
            "Workspace Main, connected",
            "Runtime: This computer, connected"
        ]
    );
    assert_eq!(
        dot_paint(cx, window),
        token_background(&native, "status-ok")
    );
}

/// Whether either kind of notification the shell pushes is on screen: a
/// chat that did not open, or one of the agents pane's.
fn notices_drawn(cx: &mut TestAppContext, window: WindowHandle<Root>) -> [bool; 2] {
    [
        drawn(cx, window, CHAT_NOTICE_ID),
        drawn(cx, window, AGENTS_NOTICE_ID),
    ]
}

/// The open shell pushes both notifications: `agent`'s chat does not open
/// (the shell has no daemon to open it on), and New agent, with no
/// repository, says to add one.
fn push_both_notices(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    root: &Entity<AppRoot>,
    agent: &Agent,
) {
    shell_state(cx, root).update(cx, |state, cx| {
        state.dispatch(Action::OpenTab(agent.id), cx)
    });
    cx.run_until_parked();
    click(cx, window, NEW_AGENT_ID);
    assert_eq!(notices_drawn(cx, window), [true, true]);
}

#[gpui_kit::test]
fn a_switch_takes_the_old_shells_notifications_away(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    write_list(&home, Value::Null);
    let (mercury, venus) = (agent("Mercury"), agent("Venus"));
    let (in_local, in_studio, local) = (mercury.clone(), venus.clone(), home.clone());
    let (mut offline, _) = offline_shells(&home, move |folder| {
        if folder == local {
            vec![in_local.clone()]
        } else {
            vec![in_studio.clone()]
        }
    });
    // No daemon to open a chat on.
    let shells: ShellFactory = Box::new(move |workspace, runtime, folder| ShellOptions {
        connection_info: Some(Rc::new(|| None)),
        ..offline(workspace, runtime, folder)
    });
    let (tab_host, _, _) = recording_engine();
    let (window, root) = open_root(
        cx,
        AppRootOptions {
            app_home: home.clone(),
            tab_host: Some(tab_host),
            shells,
            list_read_only: false,
            remote: no_remote(&home),
        },
    );
    activate(cx, window);
    // Past the exit of a notification taken away, well short of the five
    // seconds after which one goes by itself.
    let settle = |cx: &mut TestAppContext| {
        cx.executor().advance_clock(Duration::from_millis(300));
        cx.run_until_parked();
        frame(cx, window);
    };

    // From the card's menu.
    push_both_notices(cx, window, &root, &mercury);
    open_card_menu(cx, window);
    click(cx, window, workspace_choice_id(&studio()));
    settle(cx);
    assert_eq!(open_id(cx, &root), studio());
    assert_eq!(notices_drawn(cx, window), [false, false], "from the card");

    // From the page's Open.
    push_both_notices(cx, window, &root, &venus);
    press(cx, window, "cmd-shift-o");
    click(cx, window, workspace_open_id(&WorkspaceId::local()));
    settle(cx);
    assert_eq!(open_id(cx, &root), WorkspaceId::local());
    assert_eq!(notices_drawn(cx, window), [false, false], "from the page");
}

#[gpui_kit::test]
fn the_card_menu_cannot_be_opened_under_the_page(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let TwoOpened { window, root, .. } = open_two(cx, dir.path());
    activate(cx, window);
    let shell = current_shell(cx, &root);
    press(cx, window, "cmd-shift-o");

    // Where the card is drawn, the page takes the click (what the page has
    // there, its way back, may act on it).
    click(cx, window, CARD_ID);

    assert!(!menu_open(cx, window));
    assert_eq!(open_id(cx, &root), WorkspaceId::local());
    assert_eq!(current_shell(cx, &root), shell);
}

#[gpui_kit::test]
fn the_card_menu_reads_the_list_when_it_opens(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let TwoOpened { window, root, .. } = open_two(cx, dir.path());
    activate(cx, window);
    open_card_menu(cx, window);
    assert_eq!(
        card_menu(cx, window),
        ["✓ Local", "Studio", "---", "New Workspace…", "Workspaces…"]
    );
    press(cx, window, "escape");
    assert!(!menu_open(cx, window));

    // Renamed on the page.
    press(cx, window, "cmd-shift-o");
    rename(cx, window, &studio());
    press(cx, window, "cmd-a");
    type_text(cx, window, "Lab");
    click(cx, window, SAVE_ID);
    press(cx, window, "escape");
    assert!(!page_shown(cx, &root));
    open_card_menu(cx, window);
    assert_eq!(
        card_menu(cx, window),
        ["✓ Local", "Lab", "---", "New Workspace…", "Workspaces…"]
    );
    press(cx, window, "escape");

    // Removed on the page.
    press(cx, window, "cmd-shift-o");
    ask_to_remove(cx, window, &studio());
    click(cx, window, REMOVE_CONFIRM_ID);
    press(cx, window, "escape");
    assert!(!page_shown(cx, &root));
    open_card_menu(cx, window);
    assert_eq!(
        card_menu(cx, window),
        ["✓ Local", "---", "New Workspace…", "Workspaces…"]
    );
}

#[gpui_kit::test]
fn new_workspace_keeps_a_new_form_already_open(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let TwoOpened { window, root, .. } = open_two(cx, dir.path());
    activate(cx, window);
    // The card's menu stays drawn when ⇧⌘O shows the page from it.
    open_card_menu(cx, window);
    press(cx, window, "cmd-shift-o");
    assert!(page_shown(cx, &root));
    assert!(menu_open(cx, window));
    cx.update_window(window.into(), |_, window, cx| {
        root.update(cx, |root, cx| root.show_page_with_form(window, cx))
    })
    .unwrap();
    type_text(cx, window, "Stu");
    assert!(menu_open(cx, window));

    click(cx, window, NEW_WORKSPACE_ITEM_ID);

    assert!(page_shown(cx, &root));
    assert_eq!(
        name_field(cx, window, NAME_INPUT_ID),
        ("Stu".to_owned(), true)
    );
    type_text(cx, window, "dio");
    assert_eq!(
        name_field(cx, window, NAME_INPUT_ID),
        ("Studio".to_owned(), true)
    );
}

#[gpui_kit::test]
fn a_workspace_chosen_in_a_menu_left_over_the_page_opens_and_closes_the_page(
    cx: &mut TestAppContext,
) {
    let dir = tempfile::tempdir().unwrap();
    let TwoOpened { window, root, .. } = open_two(cx, dir.path());
    activate(cx, window);
    open_card_menu(cx, window);
    press(cx, window, "cmd-shift-o");
    assert!(page_shown(cx, &root));

    click(cx, window, workspace_choice_id(&studio()));

    assert_eq!(open_id(cx, &root), studio());
    assert!(!page_shown(cx, &root), "as the page's own Open does");
    assert!(!root.read_with(cx, |root, _| root.engine().is_hidden()));
    assert!(shell_has_focus(cx, window));
    press(cx, window, "cmd-shift-o");
    assert_eq!(label(cx, window, BACK_ID), "Back to Studio");
}

#[gpui_kit::test]
fn a_workspace_removed_on_the_page_is_not_opened_from_a_menu_left_over_it(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let TwoOpened {
        window,
        root,
        folders,
        ..
    } = open_two(cx, dir.path());
    activate(cx, window);
    open_card_menu(cx, window);
    press(cx, window, "cmd-shift-o");
    cx.update_window(window.into(), |_, window, cx| {
        root.update(cx, |root, cx| root.show_page_with_form(window, cx))
    })
    .unwrap();
    type_text(cx, window, "Stu");
    // Removed on the page while the menu, built before, still lists it.
    root.update(cx, |root, cx| root.remove_workspace(&studio(), cx))
        .unwrap();
    assert!(menu_open(cx, window));

    click(cx, window, workspace_choice_id(&studio()));

    assert!(page_shown(cx, &root), "the page stays");
    assert!(drawn(cx, window, FORM_ID), "and its form");
    assert_eq!(
        name_field(cx, window, NAME_INPUT_ID).0,
        "Stu",
        "with what was typed"
    );
    assert!(!shell_has_focus(cx, window));
    assert_eq!(open_id(cx, &root), WorkspaceId::local());
    assert_eq!(folders.borrow().len(), 1, "nothing opened");
}

#[gpui_kit::test]
fn back_to_the_open_workspace_from_a_menu_left_over_the_page_gives_the_shell_the_keys(
    cx: &mut TestAppContext,
) {
    let dir = tempfile::tempdir().unwrap();
    let TwoOpened { window, root, .. } = open_two(cx, dir.path());
    activate(cx, window);
    let shell = current_shell(cx, &root);
    open_card_menu(cx, window);
    press(cx, window, "cmd-shift-o");
    assert!(page_shown(cx, &root));

    click(cx, window, workspace_choice_id(&WorkspaceId::local()));

    assert!(!page_shown(cx, &root), "as the page's own Back to it does");
    assert_eq!(current_shell(cx, &root), shell, "nothing was rebuilt");
    assert!(!menu_open(cx, window));
    assert!(shell_has_focus(cx, window), "the shell has the keys");
}

#[gpui_kit::test]
fn new_workspace_in_a_second_app_process_opens_the_form_and_the_create_is_refused(
    cx: &mut TestAppContext,
) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    let written = write_studio_last(&home);
    let TwoOpened { window, root, .. } = open_listed_with(cx, &home, true);
    activate(cx, window);
    open_card_menu(cx, window);
    assert_eq!(
        card_menu(cx, window),
        ["Local", "✓ Studio", "---", "New Workspace…", "Workspaces…"]
    );

    // As the page's own New Workspace does there.
    click(cx, window, NEW_WORKSPACE_ITEM_ID);
    assert!(page_shown(cx, &root));
    assert_eq!(name_field(cx, window, NAME_INPUT_ID), (String::new(), true));
    type_text(cx, window, "Annex");
    click(cx, window, CREATE_ID);

    assert_eq!(label(cx, window, FORM_ERROR_ID), LIST_READ_ONLY_TEXT);
    assert_eq!(
        root.read_with(cx, |root, _| root.list().workspaces().len()),
        2
    );
    assert!(!home.join("app-workspaces").exists(), "no folder was made");
    assert_eq!(fs::read(home.join(WORKSPACES_FILE)).unwrap(), written);
    assert_eq!(open_id(cx, &root), studio());
}

#[gpui_kit::test]
fn a_held_list_lists_local_in_the_card_menu_and_new_workspace_creates_nothing(
    cx: &mut TestAppContext,
) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    fs::write(home.join(WORKSPACES_FILE), "{not json").unwrap();
    // Something at the set-aside name: the file cannot be set aside.
    fs::create_dir(home.join(SET_ASIDE_FILE)).unwrap();
    let TwoOpened {
        window,
        root,
        folders,
        ..
    } = open_listed(cx, &home);
    activate(cx, window);
    open_card_menu(cx, window);
    assert_eq!(
        card_menu(cx, window),
        ["✓ Main", "---", "New Workspace…", "Workspaces…"]
    );

    // As the page's own New Workspace does there.
    click(cx, window, NEW_WORKSPACE_ITEM_ID);
    assert!(page_shown(cx, &root));
    assert_eq!(name_field(cx, window, NAME_INPUT_ID), (String::new(), true));
    type_text(cx, window, "Studio");
    click(cx, window, CREATE_ID);

    let said = label(cx, window, FORM_ERROR_ID);
    assert!(
        said.starts_with("Could not save the list of Workspaces: "),
        "{said}"
    );
    assert_eq!(
        root.read_with(cx, |root, _| root.list().workspaces().len()),
        1
    );
    assert_eq!(folders.borrow().len(), 1, "nothing opened");
    assert!(!home.join("app-workspaces").exists(), "no folder was made");
    assert_eq!(
        fs::read_to_string(home.join(WORKSPACES_FILE)).unwrap(),
        "{not json",
        "the owner's file is never written over"
    );
}

#[gpui_kit::test]
fn a_hand_edited_name_keeps_the_card_on_two_lines(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    let edited = format!("  Studio\nnorth {}  ", "é".repeat(300));
    let list = json!({"version": 1, "last_opened": STUDIO,
        "workspaces": [{"id": "local", "name": "Local", "runtime": {"kind": "local"}},
                       {"id": STUDIO, "name": edited, "runtime": {"kind": "local"}}]});
    fs::write(home.join(WORKSPACES_FILE), list.to_string()).unwrap();
    let TwoOpened { window, root, .. } = open_listed(cx, &home);
    activate(cx, window);
    let shown = format!("Studio north {}", "é".repeat(47));

    assert_eq!(
        card_label(cx, window),
        format!("Workspace {shown}, connected")
    );
    assert_eq!(texts_in(cx, window, CARD_ID), [shown.as_str()]);
    assert_eq!(
        texts_in(cx, window, CARD_RUNTIME_ID),
        ["Runtime: This computer"]
    );
    let long = bounds(cx, window, CARD_ID);
    let long_line = bounds(cx, window, CARD_RUNTIME_ID);
    let left = bounds(cx, window, LEFT_PANE_ID);
    assert!(long.right() <= left.right(), "{long:?} in {left:?}");
    // The name is cut to the card's width, not drawn past it.
    let mut name = Bounds::default();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        name = test_support::texts(window)
            .iter()
            .find(|text| text.text() == shown)
            .expect("the name is drawn")
            .bounds();
    })
    .unwrap();
    assert!(name.right() <= long.right(), "{name:?} in {long:?}");
    open_card_menu(cx, window);
    assert_eq!(label(cx, window, workspace_choice_id(&studio())), shown);
    click(cx, window, workspace_choice_id(&WorkspaceId::local()));

    assert_eq!(open_id(cx, &root), WorkspaceId::local());
    // The button and the line under it, one line each either way.
    let short = bounds(cx, window, CARD_ID);
    assert_eq!(long.size.height, short.size.height, "the button");
    let short_line = bounds(cx, window, CARD_RUNTIME_ID);
    assert_eq!(long_line.size.height, short_line.size.height, "the line");
}

// ---- Another tool's files in the app home ---------------------------------

/// What `home` holds of another tool that shares it: its `workspaces.json`
/// and its `workspaces/` folder, by path from `home`, each with its bytes
/// (`None` for a folder), the names it holds (a folder's) and when it was
/// last modified.
type Foreign = Vec<(PathBuf, Option<Vec<u8>>, Vec<String>, std::time::SystemTime)>;

fn foreign_files(home: &Path) -> Foreign {
    ["workspaces.json", "workspaces", "workspaces/notes.txt"]
        .into_iter()
        .map(|name| {
            let path = home.join(name);
            let meta = fs::metadata(&path).unwrap();
            let (bytes, names) = if meta.is_dir() {
                let mut names: Vec<String> = fs::read_dir(&path)
                    .unwrap()
                    .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
                    .collect();
                names.sort();
                (None, names)
            } else {
                (Some(fs::read(&path).unwrap()), Vec::new())
            };
            (PathBuf::from(name), bytes, names, meta.modified().unwrap())
        })
        .collect()
}

/// Writes another tool's `workspaces.json` (one object mapping a name to a
/// string, of no shape this app reads) and its `workspaces/` folder with a
/// file in it, all last modified long ago.
fn write_foreign_files(home: &Path) -> Foreign {
    fs::write(
        home.join("workspaces.json"),
        r#"{"default": "/path/to/project", "scratch": "/path/to/scratch"}"#,
    )
    .unwrap();
    fs::create_dir(home.join("workspaces")).unwrap();
    fs::write(home.join("workspaces").join("notes.txt"), "kept").unwrap();
    let long_ago = std::time::UNIX_EPOCH + Duration::from_secs(1_000_000_000);
    for name in ["workspaces/notes.txt", "workspaces.json", "workspaces"] {
        fs::File::open(home.join(name))
            .unwrap()
            .set_modified(long_ago)
            .unwrap();
    }
    foreign_files(home)
}

#[gpui_kit::test]
fn another_tools_workspaces_file_and_folder_are_left_as_they_are(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    let before = write_foreign_files(&home);

    // A launch.
    let TwoOpened { window, root, .. } = open_listed(cx, &home);
    assert_eq!(open_id(cx, &root), WorkspaceId::local());
    assert_eq!(listed_names(cx, &root), ["Main"]);
    assert_eq!(foreign_files(&home), before, "after the launch");
    assert!(!home.join("workspaces.json.unreadable").exists());

    // A create, which opens the new Workspace.
    let created = cx
        .update_window(window.into(), |_, window, cx| {
            root.update(cx, |root, cx| {
                root.create_workspace("Studio".into(), None, Place::ThisComputer, None, window, cx)
            })
        })
        .unwrap()
        .expect("created");
    cx.run_until_parked();
    assert_eq!(open_id(cx, &root), created);
    assert_eq!(foreign_files(&home), before, "after the create");

    // A switch.
    open_workspace(cx, window, &root, &WorkspaceId::local());
    assert_eq!(open_id(cx, &root), WorkspaceId::local());
    assert_eq!(foreign_files(&home), before, "after the switch");

    // A rename and a remove.
    root.update(cx, |root, cx| {
        root.rename_workspace(&created, "Lab".into(), cx)
    })
    .unwrap();
    assert_eq!(listed_names(cx, &root), ["Main", "Lab"]);
    assert_eq!(foreign_files(&home), before, "after the rename");
    root.update(cx, |root, cx| root.remove_workspace(&created, cx))
        .unwrap();
    assert_eq!(listed_names(cx, &root), ["Main"]);
    assert_eq!(foreign_files(&home), before, "after the remove");

    // The app's own list and folder, beside them.
    assert_eq!(
        names(&read_json(&home.join("app-workspaces.json"))),
        ["Main"]
    );
    assert!(home.join("app-workspaces").join(created.as_str()).is_dir());
    assert!(!home.join("workspaces.json.unreadable").exists());
}

// ---- A runtime on another machine ---------------------------------------------

/// The id of a Workspace whose runtime is another machine, in the lists
/// these tests write.
const FAR: &str = "5a1b2c3d-4e5f-4a6b-8c7d-9e0f1a2b3c4d";

fn far() -> WorkspaceId {
    WorkspaceId::parse(FAR).unwrap()
}

fn build_example() -> Destination {
    Destination::parse("dev@build.example").unwrap()
}

/// The list local, Studio, then `build box`, whose runtime is another
/// machine, with `runtime` as its runtime in the file; `last_opened` as
/// given.
fn write_list_with_far(home: &Path, runtime: Value, last_opened: Value) {
    write_list(home, last_opened);
    let mut list = read_json(&home.join(WORKSPACES_FILE));
    list["workspaces"]
        .as_array_mut()
        .unwrap()
        .push(json!({"id": FAR, "name": "build box", "runtime": runtime}));
    fs::write(home.join(WORKSPACES_FILE), list.to_string()).unwrap();
}

/// The runtime `build box` has in the lists these tests write.
fn far_runtime() -> Value {
    json!({"kind": "ssh", "destination": "dev@build.example", "port": 2222,
           "home": "~/.smithagents", "data_path": "auto", "https_port": 7443,
           "https_listen": "0.0.0.0", "https_address": "build.example"})
}

/// The list already in `home` (local alone when there is none), local
/// open, in a 1200x1600 test window: the New form with its SSH fields is
/// taller than the page in an 800-high one, and a click needs its target
/// drawn. Offline shells, which record the Workspaces they were asked for.
/// The page is shown.
fn open_tall(
    cx: &mut TestAppContext,
    home: &Path,
) -> (WindowHandle<Root>, Entity<AppRoot>, Asked<Workspace>) {
    let (shells, _, asked) = offline_shells_asked(home, |_| vec![]);
    let (tab_host, _, _) = recording_engine();
    let (window, root) = open_root_sized(
        cx,
        AppRootOptions {
            app_home: home.to_owned(),
            tab_host: Some(tab_host),
            shells,
            list_read_only: false,
            remote: no_remote(home),
        },
        (1200., 1600.),
    );
    frame(cx, window);
    activate(cx, window);
    press(cx, window, "cmd-shift-o");
    (window, root, asked)
}

/// Clicks the field `id` and replaces what it holds with `text`.
fn fill(cx: &mut TestAppContext, window: WindowHandle<Root>, id: &'static str, text: &str) {
    click(cx, window, id);
    press(cx, window, "cmd-a");
    type_text(cx, window, text);
}

/// The field `id` on a fresh frame: its text, and its placeholder.
fn field(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    id: &'static str,
) -> (String, Option<String>) {
    let mut field = (String::new(), None);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        let input = window.find(id);
        field = (
            input.value().unwrap_or_default().to_owned(),
            input.placeholder().map(str::to_owned),
        );
    })
    .unwrap();
    field
}

/// How far down the element `id` is drawn, on a fresh frame.
fn top(cx: &mut TestAppContext, window: WindowHandle<Root>, id: &'static str) -> Pixels {
    let mut top = px(0.);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        top = window.find(id).bounds().origin.y;
    })
    .unwrap();
    top
}

/// Lab's id in the list of [`the_banner_names_the_runtime_and_never_the_workspace`].
const LAB: &str = "8c3d4e5f-6a7b-4c8d-9e0f-1a2b3c4d5e6f";

#[gpui_kit::test]
fn the_banner_names_the_runtime_and_never_the_workspace(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    // No Workspace is named as its runtime is shown: Studio's runtime is
    // this computer, Lab's this computer named "Laptop", build box's
    // dev@build.example, unnamed.
    let list = json!({"version": 1, "last_opened": STUDIO,
        "workspaces": [{"id": "local", "name": "Local", "runtime": {"kind": "local"}},
                       {"id": STUDIO, "name": "Studio", "runtime": {"kind": "local"}},
                       {"id": LAB, "name": "Lab", "runtime": {"kind": "local", "name": "Laptop"}},
                       {"id": FAR, "name": "build box", "runtime": far_runtime()}]});
    fs::write(home.join(WORKSPACES_FILE), list.to_string()).unwrap();
    // Shells that stay connecting: no link ever connects them.
    let (mut offline, _) = offline_shells(&home, |_| vec![]);
    let shells: ShellFactory = Box::new(move |workspace, runtime, folder| ShellOptions {
        model: ShellModel::new(),
        ..offline(workspace, runtime, folder)
    });
    let (tab_host, _, _) = recording_engine();
    let (window, root) = open_root(
        cx,
        AppRootOptions {
            app_home: home.clone(),
            tab_host: Some(tab_host),
            shells,
            list_read_only: false,
            remote: no_remote(&home),
        },
    );
    frame(cx, window);
    assert_eq!(open_id(cx, &root), studio());

    let lab = WorkspaceId::parse(LAB).unwrap();
    for (opened, runtime) in [
        (None, "this computer"),
        (Some(lab), "Laptop"),
        (Some(far()), "dev@build.example"),
    ] {
        if let Some(id) = opened {
            open_workspace(cx, window, &root, &id);
            assert_eq!(open_id(cx, &root), id);
        }
        assert_eq!(
            shell_state(cx, &root).read_with(cx, |state, _| state.runtime_name().to_owned()),
            runtime
        );
        let headline = format!("Connecting to the daemon on {runtime}…");
        let (banner, status) = (banner_text(cx, window), status_text(cx, window));
        assert_eq!((banner.as_str(), status.as_str()), (&*headline, &*headline));
        for workspace in ["Studio", "Lab", "build box"] {
            assert!(
                !banner.contains(workspace) && !status.contains(workspace),
                "{banner:?} {status:?}"
            );
        }
    }
}

#[gpui_kit::test]
fn a_new_workspace_whose_runtime_is_another_machine_is_saved_then_opened(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    let (window, root, asked) = open_tall(cx, &home);
    click(cx, window, NEW_WORKSPACE_ID);
    assert_eq!(chosen(cx, window, WHERE_ID), "This computer");
    assert!(
        !drawn(cx, window, DESTINATION_INPUT_ID),
        "SSH fields only for SSH"
    );

    click(cx, window, WHERE_SSH_ID);

    // The SSH fields, with the design's defaults, placeholders and texts.
    assert_eq!(chosen(cx, window, WHERE_ID), "Another machine, over SSH");
    assert_eq!(
        field(cx, window, DESTINATION_INPUT_ID),
        (String::new(), Some("user@host".to_owned()))
    );
    assert_eq!(label(cx, window, DESTINATION_HELP_ID), DESTINATION_HELP);
    assert_eq!(field(cx, window, SSH_PORT_INPUT_ID).0, "");
    assert_eq!(field(cx, window, HOME_INPUT_ID).0, "~/.smithagents");
    assert_eq!(label(cx, window, HOME_HELP_ID), HOME_HELP);
    assert_eq!(chosen(cx, window, CONNECTION_ID), HTTPS_CHOICE);
    assert_eq!(label(cx, window, HTTPS_HELP_ID), HTTPS_HELP);
    assert_eq!(field(cx, window, HTTPS_PORT_INPUT_ID).0, "7443");
    assert_eq!(label(cx, window, FORWARD_HELP_ID), FORWARD_HELP);
    assert_eq!(field(cx, window, LISTEN_INPUT_ID).0, "0.0.0.0");
    assert_eq!(
        field(cx, window, ADDRESS_INPUT_ID),
        (String::new(), Some("the SSH host".to_owned()))
    );
    // In the design's order, top to bottom.
    let order = [
        NAME_INPUT_ID,
        RUNTIME_NAME_INPUT_ID,
        WHERE_ID,
        DESTINATION_INPUT_ID,
        SSH_PORT_INPUT_ID,
        HOME_INPUT_ID,
        CONNECTION_HTTPS_ID,
        HTTPS_PORT_INPUT_ID,
        CONNECTION_FORWARD_ID,
        LISTEN_INPUT_ID,
        ADDRESS_INPUT_ID,
        CREATE_ID,
    ];
    let tops: Vec<Pixels> = order.iter().map(|id| top(cx, window, id)).collect();
    assert!(
        tops.windows(2).all(|pair| pair[0] < pair[1]),
        "{order:?} at {tops:?}"
    );

    fill(cx, window, NAME_INPUT_ID, "build box");
    fill(cx, window, DESTINATION_INPUT_ID, "dev@build.example");
    // The runtime's name is left blank: its default is only a hint.
    assert_eq!(
        field(cx, window, RUNTIME_NAME_INPUT_ID),
        (String::new(), Some("dev@build.example".to_owned()))
    );
    click(cx, window, CREATE_ID);
    // Install's question follows the create: Cancel leaves it as built.
    click(cx, window, DAEMON_QUESTION_CANCEL_ID);

    let id = open_id(cx, &root);
    assert!(!id.is_local());
    let json = read_json(&home.join(WORKSPACES_FILE));
    assert_eq!(
        json["workspaces"][1],
        json!({"id": id.as_str(), "name": "build box",
            "runtime": {"kind": "ssh", "destination": "dev@build.example", "port": null,
                        "home": "~/.smithagents", "data_path": "auto", "https_port": 7443,
                        "https_listen": "0.0.0.0", "https_address": null}})
    );
    assert_eq!(json["last_opened"], id.as_str());
    // Its folder on this computer holds its app files.
    assert_eq!(mode(&home.join("app-workspaces").join(id.as_str())), 0o700);
    let opened = asked.borrow().last().cloned().expect("a shell was built");
    assert_eq!(opened.id, id);
    assert_eq!(
        opened.first_usable().unwrap().place,
        Place::Ssh(SshRuntime::new(build_example()))
    );
    assert_eq!(workspace_name(cx, &root), "build box");
    assert!(!page_shown(cx, &root));

    press(cx, window, "cmd-shift-o");
    assert_eq!(
        row_texts(cx, window, &id),
        ["build box", "Back to it", "Runtime: dev@build.example"]
    );
}

#[gpui_kit::test]
fn the_form_refuses_under_each_field_and_sends_nothing(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    write_list(&home, Value::Null);
    let written = fs::read(home.join(WORKSPACES_FILE)).unwrap();
    let (window, root, asked) = open_tall(cx, &home);
    click(cx, window, NEW_WORKSPACE_ID);
    click(cx, window, WHERE_SSH_ID);
    fill(cx, window, NAME_INPUT_ID, "build box");
    fill(cx, window, RUNTIME_NAME_INPUT_ID, &"é".repeat(61));
    fill(cx, window, DESTINATION_INPUT_ID, "-x");
    fill(cx, window, SSH_PORT_INPUT_ID, "0");
    fill(cx, window, HOME_INPUT_ID, "src");
    fill(cx, window, HTTPS_PORT_INPUT_ID, "70000");
    fill(cx, window, LISTEN_INPUT_ID, "nowhere");
    fill(cx, window, ADDRESS_INPUT_ID, "-x");

    click(cx, window, CREATE_ID);

    let refusals = [
        (RUNTIME_NAME_ERROR_ID, NAME_TOO_LONG),
        (DESTINATION_ERROR_ID, DESTINATION_INVALID),
        (SSH_PORT_ERROR_ID, PORT_INVALID),
        (HOME_ERROR_ID, HOME_INVALID),
        (HTTPS_PORT_ERROR_ID, PORT_INVALID),
        (LISTEN_ERROR_ID, LISTEN_INVALID),
        (ADDRESS_ERROR_ID, ADDRESS_INVALID),
    ];
    for (id, text) in refusals {
        assert_eq!(label(cx, window, id), text, "{id}");
    }
    assert_eq!(
        label(cx, window, DESTINATION_ERROR_ID),
        "An SSH destination is user@host or a host name, without spaces."
    );
    assert_eq!(
        label(cx, window, HTTPS_PORT_ERROR_ID),
        "Enter a port from 1 to 65535"
    );
    assert_eq!(
        label(cx, window, HOME_ERROR_ID),
        "Enter an absolute path, or one that starts with ~/"
    );
    // Each refusal sits under its own field.
    for (error, input) in [
        (RUNTIME_NAME_ERROR_ID, RUNTIME_NAME_INPUT_ID),
        (DESTINATION_ERROR_ID, DESTINATION_INPUT_ID),
        (HOME_ERROR_ID, HOME_INPUT_ID),
        (HTTPS_PORT_ERROR_ID, HTTPS_PORT_INPUT_ID),
    ] {
        assert!(top(cx, window, input) < top(cx, window, error), "{error}");
    }
    let nothing_sent = |cx: &mut TestAppContext| {
        assert_eq!(fs::read(home.join(WORKSPACES_FILE)).unwrap(), written);
        assert!(!home.join("app-workspaces").exists());
        assert!(page_shown(cx, &root));
        assert_eq!(asked.borrow().len(), 1, "nothing opened");
    };
    nothing_sent(cx);

    // A refusal goes once its field changes; the others stay.
    fill(cx, window, DESTINATION_INPUT_ID, " ");
    assert!(!drawn(cx, window, DESTINATION_ERROR_ID));
    assert!(drawn(cx, window, HOME_ERROR_ID));
    fill(cx, window, HOME_INPUT_ID, "~/it's");
    press(cx, window, "enter");
    assert_eq!(
        label(cx, window, DESTINATION_ERROR_ID),
        DESTINATION_REQUIRED
    );
    assert_eq!(label(cx, window, HOME_ERROR_ID), HOME_CHARACTERS_INVALID);
    nothing_sent(cx);

    // Always an SSH port-forward: no HTTPS port and no Advanced fields, and
    // what they hold is not refused.
    click(cx, window, CONNECTION_FORWARD_ID);
    assert_eq!(chosen(cx, window, CONNECTION_ID), FORWARD_CHOICE);
    for id in [
        HTTPS_PORT_INPUT_ID,
        HTTPS_PORT_ERROR_ID,
        LISTEN_INPUT_ID,
        LISTEN_ERROR_ID,
        ADDRESS_INPUT_ID,
        ADDRESS_ERROR_ID,
    ] {
        assert!(!drawn(cx, window, id), "{id} is drawn");
    }
    fill(cx, window, DESTINATION_INPUT_ID, "dev@build.example");
    fill(cx, window, SSH_PORT_INPUT_ID, "2222");
    fill(cx, window, HOME_INPUT_ID, "/path/to/smithagents");
    // A blank runtime name is no name.
    assert!(drawn(cx, window, RUNTIME_NAME_ERROR_ID));
    fill(cx, window, RUNTIME_NAME_INPUT_ID, " ");
    assert!(!drawn(cx, window, RUNTIME_NAME_ERROR_ID));
    click(cx, window, CREATE_ID);

    let id = open_id(cx, &root);
    assert!(!id.is_local(), "created");
    assert_eq!(
        read_json(&home.join(WORKSPACES_FILE))["workspaces"][2]["runtime"],
        json!({"kind": "ssh", "destination": "dev@build.example", "port": 2222,
               "home": "/path/to/smithagents", "data_path": "port_forward",
               "https_port": 7443, "https_listen": "0.0.0.0", "https_address": null}),
        "the hidden fields keep what the form started with"
    );
}

#[gpui_kit::test]
fn this_computer_hides_the_ssh_fields_and_their_refusals(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    let (window, root, _) = open_tall(cx, &home);
    click(cx, window, NEW_WORKSPACE_ID);
    click(cx, window, WHERE_SSH_ID);
    fill(cx, window, NAME_INPUT_ID, "Studio");
    click(cx, window, CREATE_ID);
    assert_eq!(
        label(cx, window, DESTINATION_ERROR_ID),
        DESTINATION_REQUIRED
    );

    click(cx, window, WHERE_LOCAL_ID);
    assert_eq!(chosen(cx, window, WHERE_ID), "This computer");
    for id in [DESTINATION_INPUT_ID, DESTINATION_ERROR_ID, CONNECTION_ID] {
        assert!(!drawn(cx, window, id), "{id} is drawn");
    }
    // The runtime's name is not an SSH field: it stays, its default this
    // computer's.
    assert_eq!(
        field(cx, window, RUNTIME_NAME_INPUT_ID),
        (String::new(), Some("This computer".to_owned()))
    );
    click(cx, window, CREATE_ID);
    let id = open_id(cx, &root);
    assert!(!id.is_local());
    assert_eq!(
        read_json(&home.join(WORKSPACES_FILE))["workspaces"][1]["runtime"],
        json!({"kind": "local"})
    );
}

#[gpui_kit::test]
fn a_new_workspace_can_name_its_first_runtime(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    let (window, root, asked) = open_tall(cx, &home);
    click(cx, window, NEW_WORKSPACE_ID);

    // The Workspace's name, then its runtime's group: the runtime's name,
    // then the choice. Each is named as its caption reads, top to bottom.
    let mut tops = Vec::new();
    for (id, name) in [
        (NAME_INPUT_ID, "Name"),
        (RUNTIME_NAME_INPUT_ID, "Runtime name"),
        (WHERE_ID, "Runtime"),
    ] {
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(window.find(id).label(), Some(name), "{id}");
        })
        .unwrap();
        tops.push(top(cx, window, id));
    }
    assert!(tops.windows(2).all(|pair| pair[0] < pair[1]), "{tops:?}");
    // The keyboard goes the same way.
    assert!(has_focus(cx, window, NAME_INPUT_ID));
    for (key, to) in [
        ("tab", RUNTIME_NAME_INPUT_ID),
        ("tab", WHERE_LOCAL_ID),
        ("shift-tab", RUNTIME_NAME_INPUT_ID),
        ("shift-tab", NAME_INPUT_ID),
    ] {
        press(cx, window, key);
        assert!(has_focus(cx, window, to), "{key} to {to}");
    }

    // The runtime name's placeholder is the default the runtime would have
    // with what the form holds: this computer's; on another machine none
    // while the SSH destination is blank, then the destination as typed
    // and trimmed.
    let placeholder = |cx: &mut TestAppContext| field(cx, window, RUNTIME_NAME_INPUT_ID).1;
    assert_eq!(
        field(cx, window, RUNTIME_NAME_INPUT_ID),
        (String::new(), Some("This computer".to_owned()))
    );
    click(cx, window, WHERE_SSH_ID);
    assert_eq!(placeholder(cx), None);
    fill(cx, window, DESTINATION_INPUT_ID, " dev@build.example ");
    assert_eq!(placeholder(cx).as_deref(), Some("dev@build.example"));
    // It follows the choice, made with the pointer or the arrow keys.
    click(cx, window, WHERE_LOCAL_ID);
    assert_eq!(placeholder(cx).as_deref(), Some("This computer"));
    click(cx, window, NAME_INPUT_ID);
    press(cx, window, "tab");
    press(cx, window, "tab");
    assert!(has_focus(cx, window, WHERE_LOCAL_ID));
    press(cx, window, "down");
    assert_eq!(chosen(cx, window, WHERE_ID), "Another machine, over SSH");
    assert_eq!(placeholder(cx).as_deref(), Some("dev@build.example"));
    press(cx, window, "up");
    assert_eq!(chosen(cx, window, WHERE_ID), "This computer");
    assert_eq!(placeholder(cx).as_deref(), Some("This computer"));

    fill(cx, window, NAME_INPUT_ID, "Studio");
    fill(cx, window, RUNTIME_NAME_INPUT_ID, " Laptop ");
    click(cx, window, CREATE_ID);

    // Saved as typed and trimmed, and opened with it.
    let studio = open_id(cx, &root);
    assert!(!studio.is_local());
    assert_eq!(
        read_json(&home.join(WORKSPACES_FILE))["workspaces"][1],
        json!({"id": studio.as_str(), "name": "Studio",
            "runtime": {"kind": "local", "name": "Laptop"}})
    );
    let opened = asked.borrow().last().cloned().expect("a shell was built");
    assert_eq!(
        (
            opened.id.clone(),
            opened.first_usable().unwrap().name.as_deref()
        ),
        (studio.clone(), Some("Laptop"))
    );
    assert_eq!(
        shell_state(cx, &root).read_with(cx, |state, _| state.runtime_name().to_owned()),
        "Laptop"
    );
    press(cx, window, "cmd-shift-o");
    assert_eq!(
        row_texts(cx, window, &studio),
        ["Studio", "Back to it", "Runtime: Laptop · This computer"]
    );

    // Without a runtime name the placeholder is not saved: the file is
    // written exactly as an app without runtime names writes it.
    click(cx, window, NEW_WORKSPACE_ID);
    fill(cx, window, NAME_INPUT_ID, "Lab");
    assert_eq!(
        field(cx, window, RUNTIME_NAME_INPUT_ID),
        (String::new(), Some("This computer".to_owned()))
    );
    click(cx, window, CREATE_ID);
    let lab = open_id(cx, &root);
    assert!(!lab.is_local() && lab != studio);
    let expected = json!({"version": 1, "last_opened": lab.as_str(), "workspaces": [
        {"id": "local", "name": "Main", "runtime": {"kind": "local"}},
        {"id": studio.as_str(), "name": "Studio", "runtime": {"kind": "local", "name": "Laptop"}},
        {"id": lab.as_str(), "name": "Lab", "runtime": {"kind": "local"}},
    ]});
    assert_eq!(
        fs::read_to_string(home.join(WORKSPACES_FILE)).unwrap(),
        serde_json::to_string_pretty(&expected).unwrap()
    );
}

#[gpui_kit::test]
fn a_runtime_name_longer_than_60_characters_is_refused(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    let TwoOpened {
        window,
        root,
        folders,
        ..
    } = open_form(cx, &home);
    type_text(cx, window, "Studio");
    press(cx, window, "tab");
    type_text(cx, window, &"é".repeat(61));

    press(cx, window, "enter");

    // Under its own field, and announced as every field's refusal is; the
    // field keeps what was typed, and the focus.
    assert_eq!(
        label(cx, window, RUNTIME_NAME_ERROR_ID),
        "A name has at most 60 characters."
    );
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(
            window.find(RUNTIME_NAME_ERROR_ID).role(),
            Some(Role::Status)
        );
    })
    .unwrap();
    let tops =
        [RUNTIME_NAME_INPUT_ID, RUNTIME_NAME_ERROR_ID, WHERE_ID].map(|id| top(cx, window, id));
    assert!(tops[0] < tops[1] && tops[1] < tops[2], "{tops:?}");
    assert!(
        !drawn(cx, window, NAME_ERROR_ID),
        "the Workspace's name passes"
    );
    assert_eq!(
        name_field(cx, window, RUNTIME_NAME_INPUT_ID),
        ("é".repeat(61), true)
    );
    // Nothing is created.
    assert!(!home.join(WORKSPACES_FILE).exists());
    assert!(!home.join("app-workspaces").exists());
    assert_eq!(open_id(cx, &root), WorkspaceId::local());
    assert_eq!(folders.borrow().len(), 1, "nothing opened");
    assert!(page_shown(cx, &root));

    // The root checks it again: nothing is created either.
    let created = cx
        .update_window(window.into(), |_, window, cx| {
            root.update(cx, |root, cx| {
                root.create_workspace(
                    "Studio".into(),
                    Some("é".repeat(61)),
                    Place::ThisComputer,
                    None,
                    window,
                    cx,
                )
            })
        })
        .unwrap();
    assert_eq!(created, Err("A name has at most 60 characters.".to_owned()));
    assert!(!home.join(WORKSPACES_FILE).exists());
    assert!(!home.join("app-workspaces").exists());
    assert_eq!(folders.borrow().len(), 1, "nothing opened");

    // The sentence goes once the name changes; sixty characters are taken.
    press(cx, window, "backspace");
    assert!(!drawn(cx, window, RUNTIME_NAME_ERROR_ID));
    press(cx, window, "enter");
    let id = open_id(cx, &root);
    assert!(!id.is_local());
    assert_eq!(
        read_json(&home.join(WORKSPACES_FILE))["workspaces"][1]["runtime"],
        json!({"kind": "local", "name": "é".repeat(60)})
    );
}

#[gpui_kit::test]
fn editing_a_runtime_on_another_machine_keeps_its_kind(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    write_list_with_far(&home, far_runtime(), Value::Null);
    let (window, root, _) = open_tall(cx, &home);
    assert_eq!(
        row_texts(cx, window, &far()),
        ["build box", "Open", "Runtime: dev@build.example"]
    );

    edit(cx, window, &far());

    assert_eq!(label(cx, window, FORM_TITLE_ID), "Edit dev@build.example");
    assert_eq!(
        label(cx, window, WHERE_ID),
        "Runtime: Another machine, over SSH"
    );
    assert_ne!(
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            window.find(WHERE_ID).role()
        })
        .unwrap(),
        Some(Role::RadioGroup),
        "not a choice"
    );
    assert!(!drawn(cx, window, WHERE_LOCAL_ID) && !drawn(cx, window, WHERE_SSH_ID));
    assert_eq!(
        field(cx, window, DESTINATION_INPUT_ID).0,
        "dev@build.example"
    );
    assert_eq!(field(cx, window, SSH_PORT_INPUT_ID).0, "2222");
    assert_eq!(field(cx, window, HOME_INPUT_ID).0, "~/.smithagents");
    assert_eq!(chosen(cx, window, CONNECTION_ID), HTTPS_CHOICE);
    assert_eq!(field(cx, window, HTTPS_PORT_INPUT_ID).0, "7443");
    assert_eq!(field(cx, window, LISTEN_INPUT_ID).0, "0.0.0.0");
    assert_eq!(field(cx, window, ADDRESS_INPUT_ID).0, "build.example");

    fill(cx, window, HTTPS_PORT_INPUT_ID, "8443");
    click(cx, window, SAVE_ID);

    let mut expected = far_runtime();
    expected["https_port"] = json!(8443);
    let json = read_json(&home.join(WORKSPACES_FILE));
    assert_eq!(
        json["workspaces"][2],
        json!({"id": FAR, "name": "build box", "runtime": expected})
    );
    assert!(!drawn(cx, window, FORM_ID));
    assert_eq!(open_id(cx, &root), WorkspaceId::local(), "nothing opened");

    // The root takes no other kind of runtime for it, and checks the ports
    // again.
    let runtime = first_runtime(cx, &root, &far());
    let moved = root.update(cx, |root, cx| {
        root.edit_runtime(&far(), &runtime, None, Place::ThisComputer, cx)
    });
    assert_eq!(
        moved,
        Err("A runtime cannot be changed from this computer to another machine, or back.".into())
    );
    let port_zero = Place::Ssh(SshRuntime {
        https_port: 0,
        ..SshRuntime::new(build_example())
    });
    let refused = root.update(cx, |root, cx| {
        root.edit_runtime(&far(), &runtime, None, port_zero.clone(), cx)
    });
    assert_eq!(refused, Err(PORT_INVALID.to_owned()));
    let created = cx
        .update_window(window.into(), |_, window, cx| {
            root.update(cx, |root, cx| {
                root.create_workspace("again".into(), None, port_zero, None, window, cx)
            })
        })
        .unwrap();
    assert_eq!(created, Err(PORT_INVALID.to_owned()));
    assert_eq!(read_json(&home.join(WORKSPACES_FILE)), json, "unchanged");

    // Its Remove question says what stays on that machine.
    ask_to_remove(cx, window, &far());
    assert_eq!(
        label(cx, window, REMOVE_DESCRIPTION_ID),
        "The daemon and everything in ~/.smithagents on dev@build.example stay as they are. \
         The daemon keeps running there until you stop it. If its agents have a sign-in folder \
         of their own on dev@build.example, it stays signed in there. Its agy-home and \
         logs/agy folders, if it has them, stay there too."
    );
}

/// A second Workspace whose runtime is on the same machine as `build
/// box`'s, for the reopen test: a switch between two Workspaces whose
/// runtimes are on another machine.
const NEAR: &str = "6b2c3d4e-5f60-4b7c-9d8e-0f1a2b3c4d5e";

#[gpui_kit::test]
fn reopening_a_stopped_workspace_drops_its_old_link_first(cx: &mut TestAppContext) {
    // Two Workspaces whose runtimes are on the fake remote, over fake-ssh
    // and the SSH port-forward (the daemon opens no network port), with the
    // links the app builds for them; `build box` is opened at launch.
    allow_link_threads(cx);
    let fake = FakeRemote::new();
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    let mut runtime = far_runtime();
    runtime["port"] = Value::Null;
    runtime["data_path"] = json!("port_forward");
    runtime["https_address"] = Value::Null;
    write_list_with_far(&home, runtime.clone(), json!(FAR));
    let mut list = read_json(&home.join(WORKSPACES_FILE));
    list["workspaces"]
        .as_array_mut()
        .unwrap()
        .push(json!({"id": NEAR, "name": "near box", "runtime": runtime}));
    fs::write(home.join(WORKSPACES_FILE), list.to_string()).unwrap();
    let near = WorkspaceId::parse(NEAR).unwrap();
    let app = AppConfig {
        app_home: home.clone(),
        daemon_bin: home.join("bin").join("smithagentsd"),
        version: smithagents_core::VERSION.to_owned(),
        ssh_program: fake.ssh().program().to_owned(),
    };
    type Remotes = Asked<std::sync::Weak<dyn Remote>>;
    fn alive(remotes: &Remotes) -> usize {
        remotes
            .borrow()
            .iter()
            .filter(|remote| remote.upgrade().is_some())
            .count()
    }
    // Every remote a link was built with: one alive is one link. As each
    // SSH shell is asked for: how many links were still alive, and whether
    // the first link's relay port (once known) was free.
    let remotes: Remotes = Rc::default();
    let at_each_build: Asked<(usize, Option<bool>)> = Rc::default();
    let first_relay: Rc<Cell<Option<u16>>> = Rc::default();
    let (built, seen, relay_port) = (remotes.clone(), at_each_build.clone(), first_relay.clone());
    let (mut offline, _) = offline_shells(&home, |_| vec![]);
    let shells: ShellFactory = Box::new(move |workspace, runtime, folder| match &runtime.place {
        Place::ThisComputer => offline(workspace, runtime, folder),
        Place::Ssh(_) => {
            let free = relay_port
                .get()
                .map(|port| std::net::TcpListener::bind(("127.0.0.1", port)).is_ok());
            seen.borrow_mut().push((alive(&built), free));
            let mut options = shell_options(&app, workspace, runtime, folder);
            let link = options.link.as_ref().expect("a link");
            let DaemonPlace::Remote { remote, .. } = &link.daemon else {
                panic!("not a remote link: {:?}", link.daemon);
            };
            built.borrow_mut().push(Arc::downgrade(remote));
            options.system_appearance = Some(FakeAppearance::new(Appearance::Dark));
            options
        }
    });
    let (tab_host, _, _) = recording_engine();
    let (window, root) = open_root(
        cx,
        AppRootOptions {
            app_home: home.clone(),
            tab_host: Some(tab_host),
            shells,
            list_read_only: false,
            remote: no_remote(&home),
        },
    );
    frame(cx, window);
    assert_eq!(open_id(cx, &root), far());
    let until =
        |cx: &mut TestAppContext, what: &str, done: &dyn Fn(&mut TestAppContext) -> bool| {
            let deadline = Instant::now() + READY_PATIENCE;
            while !done(cx) {
                assert!(Instant::now() < deadline, "timed out waiting for {what}");
                cx.run_until_parked();
                std::thread::sleep(Duration::from_millis(20));
            }
        };

    // Connected through the relay, then the daemon and its program go: the
    // link stops, and its relay keeps its port while the Workspace is open.
    let first = shell_state(cx, &root);
    until(cx, "connected", &|cx| {
        first.read_with(cx, |state, _| {
            state.link().expect("a link").connection_info().is_some()
        })
    });
    let (relay, token) = first.read_with(cx, |state, _| {
        state.link().unwrap().connection_info().unwrap()
    });
    first_relay.set(Some(relay));
    fake.remove_daemon();
    common::stop_daemon(&fake.daemon_home());
    until(cx, "the link to stop", &|cx| {
        first.read_with(cx, |state, _| {
            matches!(
                state.link().unwrap().last_failure(),
                Some(LinkFailure::Stopped { .. })
            )
        })
    });
    assert!(
        std::net::TcpListener::bind(("127.0.0.1", relay)).is_err(),
        "the relay keeps its port while the Workspace is open"
    );
    assert_eq!(alive(&remotes), 1);

    // Away to the other Workspace, whose runtime is on that machine: the old
    // shell's link teardown detaches off the UI thread while the new shell
    // opens cleanly, and finishes dropping the old remote + relay port in the
    // background.
    open_workspace(cx, window, &root, &near);
    assert_eq!(open_id(cx, &root), near);
    assert_eq!(at_each_build.borrow()[0], (0, None));
    assert!(
        at_each_build.borrow()[1].0 <= 1,
        "at most the stopped link's background teardown remained: {:?}",
        *at_each_build.borrow()
    );
    until(cx, "only one link exists and first relay closes", &|_| {
        alive(&remotes) == 1 && std::net::TcpListener::bind(("127.0.0.1", relay)).is_ok()
    });
    assert_eq!(alive(&remotes), 1, "one link exists");

    // Opened again: teardown runs off the UI thread, so at_each_build[2].0 is
    // at most 1 when ShellFactory runs and drops back to 1 (the new link only)
    // once the background join completes.
    open_workspace(cx, window, &root, &far());
    let at = at_each_build.borrow();
    assert_eq!(at.len(), 3);
    assert!(
        at[2].0 <= 1,
        "at most the previous link's background teardown remained: {:?}",
        *at
    );
    assert_eq!(at[2].1, Some(true), "the first relay's port is free");
    drop(at);
    assert_eq!(remotes.borrow().len(), 3, "a new link was built");
    until(cx, "the old link to drop", &|_| alive(&remotes) == 1);
    assert_eq!(alive(&remotes), 1, "one link exists");
    assert!(remotes.borrow()[2].upgrade().is_some(), "it is the new one");
    assert!(!shell_state(cx, &root).read_with(cx, |state, _| state.link().unwrap().is_finished()));

    // Nothing the app wrote holds the daemon's token.
    for (path, bytes) in every_file_with_its_bytes(&home) {
        if let Some(bytes) = bytes {
            assert!(
                !String::from_utf8_lossy(&bytes).contains(token.expose()),
                "the token in {}",
                path.display()
            );
        }
    }
    let list = fs::read_to_string(home.join(WORKSPACES_FILE)).unwrap();
    assert!(!list.contains(token.expose()));
}

#[gpui_kit::test]
fn ssh_entries_this_version_cannot_read_are_kept_and_never_reach_ssh(cx: &mut TestAppContext) {
    // Local, a good Workspace whose runtime is on the fake remote (no daemon
    // there: its link checks, then stops), and eight SSH entries this
    // version cannot read, each marked with "wrong" where a leak to ssh would
    // show it. The word is not hex: every check call carries a random hex
    // nonce, which can hold "bad" but never "wrong".
    allow_link_threads(cx);
    let fake = FakeRemote::without_daemon();
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    let mut runtime = far_runtime();
    runtime["port"] = Value::Null;
    runtime["data_path"] = json!("port_forward");
    runtime["https_address"] = Value::Null;
    write_list_with_far(&home, runtime.clone(), Value::Null);
    let variant = |destination: Value, key: &str, value: Value| {
        let mut bad = runtime.clone();
        bad["destination"] = destination;
        if !key.is_empty() {
            bad[key] = value;
        }
        bad
    };
    let mut missing = variant(Value::Null, "home", json!("~/wrong-missing"));
    missing.as_object_mut().unwrap().remove("destination");
    let bad_runtimes = [
        variant(json!("dev@wrong-port-zero.example"), "port", json!(0)),
        variant(json!("dev@wrong-port-big.example"), "port", json!(70000)),
        variant(json!("dev@wrong-port-text.example"), "port", json!("22")),
        variant(json!("-oProxyCommand=wrong"), "", Value::Null),
        variant(json!("dev@wrong example"), "", Value::Null),
        variant(json!("dev@wrong-home.example"), "home", json!("~/wrong's")),
        variant(
            json!("dev@wrong-path.example"),
            "data_path",
            json!("sometimes"),
        ),
        missing,
    ];
    let bad: Vec<(WorkspaceId, Value)> = bad_runtimes
        .into_iter()
        .enumerate()
        .map(|(n, runtime)| {
            let id = WorkspaceId::random();
            let entry = json!({"id": id.as_str(), "name": format!("bad {n}"), "runtime": runtime});
            (id, entry)
        })
        .collect();
    let mut list = read_json(&home.join(WORKSPACES_FILE));
    list["workspaces"]
        .as_array_mut()
        .unwrap()
        .extend(bad.iter().map(|(_, entry)| entry.clone()));
    fs::write(home.join(WORKSPACES_FILE), list.to_string()).unwrap();

    let app = AppConfig {
        app_home: home.clone(),
        daemon_bin: home.join("bin").join("smithagentsd"),
        version: smithagents_core::VERSION.to_owned(),
        ssh_program: fake.ssh().program().to_owned(),
    };
    let (mut offline, _) = offline_shells(&home, |_| vec![]);
    let shells: ShellFactory = Box::new(move |workspace, runtime, folder| match &runtime.place {
        Place::ThisComputer => offline(workspace, runtime, folder),
        Place::Ssh(_) => ShellOptions {
            system_appearance: Some(FakeAppearance::new(Appearance::Dark)),
            ..shell_options(&app, workspace, runtime, folder)
        },
    });
    let (tab_host, _, _) = recording_engine();
    let (window, root) = open_root(
        cx,
        AppRootOptions {
            app_home: home.clone(),
            tab_host: Some(tab_host),
            shells,
            list_read_only: false,
            remote: no_remote(&home),
        },
    );
    frame(cx, window);
    assert_eq!(open_id(cx, &root), WorkspaceId::local());
    assert_eq!(
        root.read_with(cx, |root, _| root.list().workspaces().len()),
        11
    );

    // Each is listed with its line, and has no way to open it.
    activate(cx, window);
    press(cx, window, "cmd-shift-o");
    for (n, (id, _)) in bad.iter().enumerate() {
        assert_eq!(
            row_texts(cx, window, id),
            [format!("bad {n}"), UNREADABLE_TEXT.to_owned()]
        );
    }
    assert_eq!(
        row_texts(cx, window, &far()),
        ["build box", "Open", "Runtime: dev@build.example"]
    );
    press(cx, window, "escape");

    // The good ones open; a bad one never does, nor is it edited.
    open_workspace(cx, window, &root, &far());
    assert_eq!(open_id(cx, &root), far());
    let state = shell_state(cx, &root);
    let deadline = Instant::now() + READY_PATIENCE;
    while !state.read_with(cx, |state, _| {
        matches!(
            state.link().expect("a link").last_failure(),
            Some(LinkFailure::Stopped { .. })
        )
    }) {
        assert!(Instant::now() < deadline, "the good link never checked");
        cx.run_until_parked();
        std::thread::sleep(Duration::from_millis(20));
    }
    for (id, _) in &bad {
        open_workspace(cx, window, &root, id);
        assert_eq!(open_id(cx, &root), far(), "a bad entry is never opened");
        let runtime = first_runtime(cx, &root, id);
        let edited = root.update(cx, |root, cx| {
            root.edit_runtime(
                id,
                &runtime,
                Some("x".into()),
                Place::Ssh(SshRuntime::new(build_example())),
                cx,
            )
        });
        assert!(edited.is_err(), "{edited:?}");
    }
    open_workspace(cx, window, &root, &WorkspaceId::local());
    let created = cx
        .update_window(window.into(), |_, window, cx| {
            root.update(cx, |root, cx| {
                root.create_workspace("New".into(), None, Place::ThisComputer, None, window, cx)
            })
        })
        .unwrap()
        .expect("created");

    // Every bad entry is still in the file, as it was, after the switches
    // and the create.
    let json = read_json(&home.join(WORKSPACES_FILE));
    let written = json["workspaces"].as_array().unwrap();
    assert_eq!(written.len(), 12);
    for (id, entry) in &bad {
        let kept = written
            .iter()
            .find(|written| written["id"] == id.as_str())
            .expect("the bad entry is kept");
        assert_eq!(kept, entry);
        let keys =
            |value: &Value| -> Vec<String> { value.as_object().unwrap().keys().cloned().collect() };
        assert_eq!(keys(kept), keys(entry));
        assert_eq!(keys(&kept["runtime"]), keys(&entry["runtime"]));
    }
    assert_eq!(json["last_opened"], created.as_str());

    // ssh was run for the good one, and never with anything of a bad one.
    let calls = fake.ssh().calls();
    assert!(!calls.is_empty(), "the good Workspace was checked");
    for call in &calls {
        assert!(
            call.iter().any(|argument| argument == "dev@build.example"),
            "{call:?}"
        );
        assert!(
            !call.iter().any(|argument| argument.contains("wrong")),
            "{call:?}"
        );
    }
}

/// The element `id` on a fresh frame: whether it has the focus, and whether
/// it is drawn wholly inside the page's visible part.
fn focused_and_shown(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    id: &'static str,
) -> (bool, bool) {
    let mut seen = (false, false);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        let Some(element) = window.try_find(id) else {
            return;
        };
        let page = window.find(PAGE_ID).bounds();
        let bounds = element.bounds();
        let inside = bounds.top() >= page.top() && bounds.bottom() <= page.bottom();
        seen = (element.focused() == Some(true), inside);
    })
    .unwrap();
    seen
}

/// The Rename form, then a runtime's Edit form, opened with the pointer from
/// a card the page was scrolled down to: the form is drawn above the cards,
/// out of view, so it is scrolled into view once, its first field shown with
/// the focus.
#[gpui_kit::test]
fn the_edit_form_opened_with_the_pointer_is_scrolled_into_view(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    write_list(&home, Value::Null);
    let mut list = read_json(&home.join(WORKSPACES_FILE));
    let ids: Vec<String> = (0..30)
        .map(|n| format!("7c0e6c1e-6f0b-4c53-9d0b-{n:012x}"))
        .collect();
    list["workspaces"]
        .as_array_mut()
        .unwrap()
        .extend(ids.iter().map(
            |id| json!({"id": id, "name": format!("box {id}"), "runtime": {"kind": "local"}}),
        ));
    fs::write(home.join(WORKSPACES_FILE), list.to_string()).unwrap();
    let (shells, _, _) = offline_shells_asked(&home, |_| vec![]);
    let (tab_host, _, _) = recording_engine();
    let (window, _root) = open_root_sized(
        cx,
        AppRootOptions {
            app_home: home.clone(),
            tab_host: Some(tab_host),
            shells,
            list_read_only: false,
            remote: no_remote(&home),
        },
        (1200., 560.),
    );
    frame(cx, window);
    activate(cx, window);
    press(cx, window, "cmd-shift-o");
    let last = WorkspaceId::parse(ids.last().unwrap()).unwrap();
    let forms: [(OpenForm, ElementId, &'static str); 2] = [
        (rename, workspace_menu_id(&last), NAME_INPUT_ID),
        (
            edit,
            runtime_menu_id(&last, &last.to_string()),
            RUNTIME_NAME_INPUT_ID,
        ),
    ];
    for (open, menu, first) in forms {
        wheel(cx, window, -100_000.);
        let page = bounds_of(cx, window, PAGE_ID);
        let row = bounds(cx, window, menu.clone());
        assert!(
            row.bottom() <= page.bottom() && row.top() >= page.top(),
            "set-up: the last card's menu in view: {menu:?}"
        );

        open(cx, window, &last);

        assert_eq!(
            focused_and_shown(cx, window, first),
            (true, true),
            "the form's first field, focused and in view: {first}"
        );
        click(cx, window, CANCEL_FORM_ID);
    }
}

/// The form's two choices take the arrow keys, as the Settings pane's radio
/// groups do: up or left, down or right move the focus to the other choice
/// and choose it. Each choice is still a Tab stop.
#[gpui_kit::test]
fn the_forms_choices_take_the_arrow_keys(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    let (shells, _, _) = offline_shells_asked(&home, |_| vec![]);
    let (tab_host, _, _) = recording_engine();
    let (window, _root) = open_root_sized(
        cx,
        AppRootOptions {
            app_home: home.clone(),
            tab_host: Some(tab_host),
            shells,
            list_read_only: false,
            remote: no_remote(&home),
        },
        (1200., 760.),
    );
    frame(cx, window);
    activate(cx, window);
    press(cx, window, "cmd-shift-o");
    click(cx, window, NEW_WORKSPACE_ID);
    fill(cx, window, NAME_INPUT_ID, "build box");
    press(cx, window, "tab");
    assert!(has_focus(cx, window, RUNTIME_NAME_INPUT_ID));
    press(cx, window, "tab");
    assert!(has_focus(cx, window, WHERE_LOCAL_ID));
    assert!(!drawn(cx, window, DESTINATION_INPUT_ID));

    // The runtime's choice: each key moves to the other choice and chooses it.
    for (key, on, ssh) in [
        ("down", WHERE_SSH_ID, true),
        ("up", WHERE_LOCAL_ID, false),
        ("right", WHERE_SSH_ID, true),
        ("left", WHERE_LOCAL_ID, false),
        ("left", WHERE_SSH_ID, true),
    ] {
        press(cx, window, key);
        assert!(has_focus(cx, window, on), "{key}: the focus on {on}");
        assert_eq!(
            drawn(cx, window, DESTINATION_INPUT_ID),
            ssh,
            "{key}: chosen"
        );
    }

    // The connection, the same.
    tab_to(cx, window, CONNECTION_HTTPS_ID);
    assert!(drawn(cx, window, HTTPS_PORT_INPUT_ID));
    for (key, on, https) in [
        ("down", CONNECTION_FORWARD_ID, false),
        ("up", CONNECTION_HTTPS_ID, true),
        ("right", CONNECTION_FORWARD_ID, false),
        ("left", CONNECTION_HTTPS_ID, true),
    ] {
        press(cx, window, key);
        assert!(has_focus(cx, window, on), "{key}: the focus on {on}");
        assert_eq!(
            drawn(cx, window, HTTPS_PORT_INPUT_ID),
            https,
            "{key}: chosen"
        );
    }
}

#[gpui_kit::test]
fn at_the_apps_window_size_the_page_shows_the_focused_field_and_the_first_refusal(
    cx: &mut TestAppContext,
) {
    // 1200x760, the app's own size: the New form with its SSH fields is
    // taller than the page.
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    let (shells, _, _) = offline_shells_asked(&home, |_| vec![]);
    let (tab_host, _, _) = recording_engine();
    let (window, _root) = open_root_sized(
        cx,
        AppRootOptions {
            app_home: home.clone(),
            tab_host: Some(tab_host),
            shells,
            list_read_only: false,
            remote: no_remote(&home),
        },
        (1200., 760.),
    );
    frame(cx, window);
    activate(cx, window);
    press(cx, window, "cmd-shift-o");
    click(cx, window, NEW_WORKSPACE_ID);
    click(cx, window, WHERE_SSH_ID);
    assert!(
        !focused_and_shown(cx, window, CREATE_ID).1,
        "Create Workspace starts below the page's visible part"
    );

    // From the name to Create Workspace by Tab: each stop is drawn in view.
    fill(cx, window, NAME_INPUT_ID, "build box");
    let stops = [
        RUNTIME_NAME_INPUT_ID,
        WHERE_LOCAL_ID,
        WHERE_SSH_ID,
        FORM_ISOLATION_WORKTREE_ID,
        FORM_ISOLATION_CONTAINER_ID,
        DESTINATION_INPUT_ID,
        SSH_PORT_INPUT_ID,
        HOME_INPUT_ID,
        CONNECTION_HTTPS_ID,
        HTTPS_PORT_INPUT_ID,
        CONNECTION_FORWARD_ID,
        LISTEN_INPUT_ID,
        ADDRESS_INPUT_ID,
        CANCEL_FORM_ID,
        CHECK_BUTTON_ID,
        CREATE_ID,
    ];
    for id in stops {
        press(cx, window, "tab");
        assert_eq!(
            focused_and_shown(cx, window, id),
            (true, true),
            "{id}: focused, and in view"
        );
        match id {
            DESTINATION_INPUT_ID => type_text(cx, window, "dev@build.example"),
            ADDRESS_INPUT_ID => type_text(cx, window, "-x"),
            _ => {}
        }
    }

    // Back up to the name by Shift-Tab, each stop in view again.
    for id in stops.iter().rev().skip(1).copied().chain([NAME_INPUT_ID]) {
        press(cx, window, "shift-tab");
        assert_eq!(
            focused_and_shown(cx, window, id),
            (true, true),
            "{id}: focused, and in view"
        );
    }
    assert!(!focused_and_shown(cx, window, ADDRESS_INPUT_ID).1);

    // Enter in the name: the only refusal is under the address, below the
    // page's visible part. The page shows it, and the address has the focus.
    press(cx, window, "enter");
    assert_eq!(label(cx, window, ADDRESS_ERROR_ID), ADDRESS_INVALID);
    assert!(
        focused_and_shown(cx, window, ADDRESS_ERROR_ID).1,
        "the refusal is in view"
    );
    assert_eq!(
        focused_and_shown(cx, window, ADDRESS_INPUT_ID),
        (true, true)
    );
}

/// At 1200x760: the page with the New form open and its SSH fields shown.
fn open_ssh_form_at_the_apps_size(cx: &mut TestAppContext, home: &Path) -> WindowHandle<Root> {
    let (shells, _, _) = offline_shells_asked(home, |_| vec![]);
    let (tab_host, _, _) = recording_engine();
    let (window, _root) = open_root_sized(
        cx,
        AppRootOptions {
            app_home: home.to_owned(),
            tab_host: Some(tab_host),
            shells,
            list_read_only: false,
            remote: no_remote(home),
        },
        (1200., 760.),
    );
    frame(cx, window);
    activate(cx, window);
    press(cx, window, "cmd-shift-o");
    click(cx, window, NEW_WORKSPACE_ID);
    click(cx, window, WHERE_SSH_ID);
    window
}

/// The bounds of the element `id`, on a fresh frame.
fn bounds_of(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    id: &'static str,
) -> Bounds<Pixels> {
    let mut bounds = Bounds::default();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        bounds = window.find(id).bounds();
    })
    .unwrap();
    bounds
}

/// The wheel over the page, `dy` as GPUI counts it (negative: toward the
/// bottom of the page).
fn wheel(cx: &mut TestAppContext, window: WindowHandle<Root>, dy: f32) {
    cx.update_window(window.into(), |_, window, cx| {
        window.scroll(
            PAGE_ID,
            ScrollDelta::Pixels(gpui_kit::point(px(0.), px(dy))),
            cx,
        )
    })
    .unwrap();
    cx.run_until_parked();
    frame(cx, window);
}

#[gpui_kit::test]
fn a_click_on_a_choice_half_out_of_view_chooses_it_and_scrolls_nothing(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let window = open_ssh_form_at_the_apps_size(cx, dir.path());
    // The port-forward choice: its middle in view, its text past the
    // page's edge, so its part is partly out of view.
    let page = bounds_of(cx, window, PAGE_ID);
    let radio = bounds_of(cx, window, CONNECTION_FORWARD_ID);
    if radio.center().y > page.bottom() - px(4.) {
        let past = radio.center().y - (page.bottom() - px(4.));
        wheel(cx, window, -f32::from(past));
    }
    let radio = bounds_of(cx, window, CONNECTION_FORWARD_ID);
    let help = bounds_of(cx, window, FORWARD_HELP_ID);
    assert!(
        radio.center().y < page.bottom() && help.bottom() > page.bottom(),
        "set-up: the choice at the page's edge: {radio:?} {help:?} {page:?}"
    );
    let home_top = top(cx, window, HOME_INPUT_ID);

    click(cx, window, CONNECTION_FORWARD_ID);

    assert_eq!(
        chosen(cx, window, CONNECTION_ID),
        FORWARD_CHOICE,
        "the first click"
    );
    assert_eq!(
        top(cx, window, HOME_INPUT_ID),
        home_top,
        "the mouse moved the focus: the page did not scroll"
    );
}

#[gpui_kit::test]
fn coming_back_to_the_window_leaves_the_page_where_it_was(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let window = open_ssh_form_at_the_apps_size(cx, dir.path());
    fill(cx, window, NAME_INPUT_ID, "build box");
    assert_eq!(focused_and_shown(cx, window, NAME_INPUT_ID), (true, true));
    // Scrolled away with the wheel, then a key that moves no focus: the
    // last input is the keyboard again.
    wheel(cx, window, -400.);
    assert_eq!(focused_and_shown(cx, window, NAME_INPUT_ID), (true, false));
    press(cx, window, "right");
    let where_the_person_put_it = top(cx, window, NAME_INPUT_ID);

    VisualTestContext::from_window(window.into(), cx).deactivate_window();
    frame(cx, window);
    activate(cx, window);
    frame(cx, window);

    assert_eq!(
        top(cx, window, NAME_INPUT_ID),
        where_the_person_put_it,
        "the window coming back did not scroll the page"
    );
    assert_eq!(focused_and_shown(cx, window, NAME_INPUT_ID), (true, false));
    // The keyboard still does.
    press(cx, window, "tab");
    assert_eq!(
        focused_and_shown(cx, window, RUNTIME_NAME_INPUT_ID),
        (true, true)
    );
}

#[gpui_kit::test]
fn enter_in_the_field_refused_shows_its_refusal(cx: &mut TestAppContext) {
    // The focus does not move: only the submit itself can show the refusal.
    let dir = tempfile::tempdir().unwrap();
    let window = open_ssh_form_at_the_apps_size(cx, dir.path());
    fill(cx, window, NAME_INPUT_ID, "build box");
    let to_the_address = [
        RUNTIME_NAME_INPUT_ID,
        WHERE_LOCAL_ID,
        WHERE_SSH_ID,
        FORM_ISOLATION_WORKTREE_ID,
        FORM_ISOLATION_CONTAINER_ID,
        DESTINATION_INPUT_ID,
        SSH_PORT_INPUT_ID,
        HOME_INPUT_ID,
        CONNECTION_HTTPS_ID,
        HTTPS_PORT_INPUT_ID,
        CONNECTION_FORWARD_ID,
        LISTEN_INPUT_ID,
        ADDRESS_INPUT_ID,
    ];
    for id in to_the_address {
        press(cx, window, "tab");
        if id == DESTINATION_INPUT_ID {
            type_text(cx, window, "dev@build.example");
        }
    }
    assert_eq!(
        focused_and_shown(cx, window, ADDRESS_INPUT_ID),
        (true, true)
    );
    type_text(cx, window, "-x");

    press(cx, window, "enter");

    assert_eq!(label(cx, window, ADDRESS_ERROR_ID), ADDRESS_INVALID);
    assert!(
        focused_and_shown(cx, window, ADDRESS_ERROR_ID).1,
        "the refusal is in view"
    );
    assert_eq!(
        focused_and_shown(cx, window, ADDRESS_INPUT_ID),
        (true, true)
    );
}

// ---- The card's runtime line --------------------------------------------------

/// Every text the window draws, on a fresh frame.
fn drawn_texts(cx: &mut TestAppContext, window: WindowHandle<Root>) -> Vec<String> {
    let mut texts = Vec::new();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        texts = test_support::texts(window)
            .iter()
            .map(|text| text.text().to_owned())
            .collect();
    })
    .unwrap();
    texts
}

/// The card's tooltip once the pointer has rested on the Workspace's name:
/// the drawn texts whose first line is the Workspace's `name` and that have
/// more lines (the card's own are one line each). The runtime's popover is
/// not shown with it. The pointer then leaves the card, and the tooltip
/// goes.
fn card_tooltip(cx: &mut TestAppContext, window: WindowHandle<Root>, name: &str) -> Vec<String> {
    let first_line = format!("{name}\n");
    let several_lines = |cx: &mut TestAppContext| -> Vec<String> {
        drawn_texts(cx, window)
            .into_iter()
            .filter(|text| text.starts_with(&first_line))
            .collect()
    };
    assert_eq!(several_lines(cx), Vec::<String>::new(), "no tooltip before");
    cx.update_window(window.into(), |_, window, cx| {
        window.hover(CARD_NAME_ID, cx)
    })
    .unwrap();
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();
    let shown = several_lines(cx);
    assert_eq!(popover(cx, window), None, "one of the two at a time");
    cx.update_window(window.into(), |_, window, cx| {
        window.hover(EXPANDED_TITLE_ID, cx)
    })
    .unwrap();
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();
    assert_eq!(several_lines(cx), Vec::<String>::new(), "the tooltip went");
    shown
}

#[gpui_kit::test]
fn the_card_follows_the_path_to_a_runtime_on_another_machine(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    write_list_with_far(&home, far_runtime(), json!(FAR));
    // The link's last failure, as the shell reads it.
    let stopped = Rc::new(Cell::new(false));
    let (mut offline, _) = offline_shells(&home, |_| vec![]);
    let failing = stopped.clone();
    let shells: ShellFactory = Box::new(move |workspace, runtime, folder| {
        let failing = failing.clone();
        ShellOptions {
            link_failure: Some(Rc::new(move || {
                failing.get().then(|| LinkFailure::Stopped {
                    message: "SmithAgents is not installed on build box.".into(),
                    kind: LinkErrorKind::NotInstalled,
                })
            })),
            ..offline(workspace, runtime, folder)
        }
    });
    let (tab_host, _, _) = recording_engine();
    let (window, root) = open_root(
        cx,
        AppRootOptions {
            app_home: home.clone(),
            tab_host: Some(tab_host),
            shells,
            list_read_only: false,
            remote: no_remote(&home),
        },
    );
    frame(cx, window);
    assert_eq!(open_id(cx, &root), far());
    assert!(shell_state(cx, &root).read_with(cx, |state, _| state.workspace_is_remote()));
    let dispatch = |cx: &mut TestAppContext, action: Action| {
        shell_state(cx, &root).update(cx, |state, cx| state.dispatch(action, cx));
        frame(cx, window);
    };
    // The runtime's line as drawn, and its name, which says the connection.
    let line = |cx: &mut TestAppContext| texts_in(cx, window, CARD_RUNTIME_ID);
    let runtime = |cx: &mut TestAppContext| label(cx, window, CARD_RUNTIME_ID);
    let version = version_line();
    const LINE: &str = "Runtime: dev@build.example";

    // Connected (the offline shell) before the link said its path: the
    // word alone.
    assert_eq!(card_label(cx, window), "Workspace build box, connected");
    assert_eq!(runtime(cx), "Runtime: dev@build.example, connected");
    assert_eq!(line(cx), [LINE]);

    // A connect's last actions, in the link's order.
    dispatch(
        cx,
        Action::DaemonHostLoaded(Some(HostInfo {
            os: "linux".into(),
            arch: "x86_64".into(),
            user_home: Some("/path/to/home".into()),
        })),
    );
    dispatch(
        cx,
        Action::DataPathChanged(Some(PathInUse::PortForward(ForwardReason::Always {
            still_listens: None,
        }))),
    );
    dispatch(cx, Action::ConnectionChanged(Connection::Connected));
    assert_eq!(card_label(cx, window), "Workspace build box, connected");
    assert_eq!(runtime(cx), "Runtime: dev@build.example, connected");
    // Its own element, under the Workspace's button and out of it, in the
    // card; it says the runtime, not the path.
    assert_eq!(texts_in(cx, window, CARD_ID), ["build box"]);
    assert_eq!(line(cx), [LINE]);
    let (card, line_bounds) = (
        bounds(cx, window, CARD_ID),
        bounds(cx, window, CARD_RUNTIME_ID),
    );
    assert!(
        line_bounds.top() >= card.bottom(),
        "{line_bounds:?} under {card:?}"
    );
    assert_eq!(
        card_tooltip(cx, window, "build box"),
        ["build box\nRuntime: dev@build.example"]
    );
    // The path and why the port-forward: said once, by the runtime's
    // popover.
    assert_eq!(
        rested_popover(cx, window, CARD_RUNTIME_ID),
        [
            LINE,
            "Connected through an SSH port-forward",
            "This runtime always uses an SSH port-forward.",
            version.as_str(),
            NO_READINGS_TEXT
        ]
    );
    // Its daemon was started with HTTPS and still listens there: the
    // popover says so under the reason, and so does the line's description.
    dispatch(
        cx,
        Action::DataPathChanged(Some(PathInUse::PortForward(ForwardReason::Always {
            still_listens: Some(7443),
        }))),
    );
    let listens = "Its daemon still listens for HTTPS on port 7443, as it was started. Stop it on \
                   that machine to close the port.";
    assert_eq!(
        rested_popover(cx, window, CARD_RUNTIME_ID),
        [
            LINE,
            "Connected through an SSH port-forward",
            "This runtime always uses an SSH port-forward.",
            listens,
            version.as_str(),
            NO_READINGS_TEXT
        ]
    );
    assert_eq!(
        node(cx, window, CARD_RUNTIME_ID).description(),
        Some(
            format!(
                "Connected through an SSH port-forward. This runtime always uses an SSH \
                 port-forward. {listens} {version}. {NO_READINGS_TEXT}"
            )
            .as_str()
        )
    );
    assert_eq!(line(cx), [LINE]);

    // HTTPS comes back: the popover follows at once, and says no reason.
    dispatch(
        cx,
        Action::DataPathChanged(Some(PathInUse::Https {
            host: "build.example".into(),
            port: 7443,
        })),
    );
    assert_eq!(line(cx), [LINE]);
    assert_eq!(runtime(cx), "Runtime: dev@build.example, connected");
    assert_eq!(card_label(cx, window), "Workspace build box, connected");
    assert_eq!(
        card_tooltip(cx, window, "build box"),
        ["build box\nRuntime: dev@build.example"]
    );
    assert_eq!(
        rested_popover(cx, window, CARD_RUNTIME_ID),
        [
            LINE,
            "Connected over HTTPS, port 7443",
            version.as_str(),
            NO_READINGS_TEXT
        ]
    );

    // The link drops: the path it had may be gone, so only the
    // connection's word.
    dispatch(cx, Action::ConnectionChanged(Connection::Reconnecting));
    assert_eq!(line(cx), [LINE]);
    assert_eq!(runtime(cx), "Runtime: dev@build.example, connecting");
    assert_eq!(card_label(cx, window), "Workspace build box, connecting");
    assert_eq!(
        card_tooltip(cx, window, "build box"),
        ["build box\nRuntime: dev@build.example"]
    );
    assert_eq!(
        rested_popover(cx, window, CARD_RUNTIME_ID),
        [LINE, "Reconnecting…"]
    );
    // It connects again over the port-forward: said from the connect on.
    dispatch(
        cx,
        Action::DataPathChanged(Some(PathInUse::PortForward(ForwardReason::Unreachable {
            host: "build.example".into(),
            port: 7443,
        }))),
    );
    assert_eq!(
        rested_popover(cx, window, CARD_RUNTIME_ID),
        [LINE, "Reconnecting…"],
        "not connected yet"
    );
    dispatch(cx, Action::ConnectionChanged(Connection::Connected));
    assert_eq!(line(cx), [LINE]);
    assert_eq!(runtime(cx), "Runtime: dev@build.example, connected");
    assert_eq!(
        card_tooltip(cx, window, "build box"),
        ["build box\nRuntime: dev@build.example"]
    );
    assert_eq!(
        rested_popover(cx, window, CARD_RUNTIME_ID),
        [
            LINE,
            "Connected through an SSH port-forward",
            "Port 7443 on build.example cannot be reached from this computer.",
            version.as_str(),
            NO_READINGS_TEXT
        ]
    );

    // The link stops: nothing of the path is said; the failure is.
    stopped.set(true);
    dispatch(cx, Action::ConnectionChanged(Connection::Reconnecting));
    assert_eq!(card_label(cx, window), "Workspace build box, not connected");
    assert_eq!(runtime(cx), "Runtime: dev@build.example, not connected");
    assert_eq!(texts_in(cx, window, CARD_ID), ["build box"]);
    assert_eq!(line(cx), [LINE]);
    assert_eq!(
        card_tooltip(cx, window, "build box"),
        ["build box\nRuntime: dev@build.example"]
    );
    assert_eq!(
        rested_popover(cx, window, CARD_RUNTIME_ID),
        [
            LINE,
            "Not connected",
            "SmithAgents is not installed on build box."
        ]
    );

    // A switch: nothing of build box's path or machine is drawn, or kept,
    // for the Workspace opened.
    let left = shell_state(cx, &root).downgrade();
    open_workspace(cx, window, &root, &WorkspaceId::local());
    assert_eq!(card_label(cx, window), "Workspace Local, connected");
    assert_eq!(runtime(cx), "Runtime: This computer, connected");
    assert_eq!(line(cx), ["Runtime: This computer"]);
    let drawn = drawn_texts(cx, window);
    assert!(
        drawn.iter().all(|text| !text.contains("build.example")
            && !text.contains("port-forward")
            && !text.contains("HTTPS")),
        "{drawn:?}"
    );
    assert!(left.upgrade().is_none(), "build box's state is gone");
    let local_state = shell_state(cx, &root);
    local_state.read_with(cx, |state, _| {
        assert!(!state.workspace_is_remote());
        assert_eq!(state.model().data_path(), None);
        assert_eq!(state.model().daemon_host(), None);
        assert_eq!(state.repo_path_home(), std::env::home_dir());
    });

    // Back to build box: a new shell, whose link has said nothing yet.
    stopped.set(false);
    open_workspace(cx, window, &root, &far());
    assert_eq!(line(cx), [LINE]);
    assert_eq!(runtime(cx), "Runtime: dev@build.example, connected");
    assert_eq!(card_label(cx, window), "Workspace build box, connected");
    assert_eq!(
        rested_popover(cx, window, CARD_RUNTIME_ID),
        [LINE, "Connected", version.as_str(), NO_READINGS_TEXT],
        "no path said yet"
    );
    shell_state(cx, &root).read_with(cx, |state, _| {
        assert!(state.workspace_is_remote());
        assert_eq!(state.model().data_path(), None);
        assert_eq!(
            state.repo_path_home(),
            None,
            "its machine's home is not known yet"
        );
    });
}

/// The id of `gpu box`, a second Workspace, whose runtime is another
/// machine, in [`a_long_runtime_line_is_cut_to_the_card`]'s list.
const GPU_BOX: &str = "6b2c3d4e-5f6a-4b7c-8d9e-0f1a2b3c4d5e";

#[gpui_kit::test]
fn a_long_runtime_line_is_cut_to_the_card(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    // The longest destination the file reads: 255 characters, build box's.
    let destination = format!("dev@{}.example", "b".repeat(243));
    write_list_with_far(
        &home,
        json!({"kind": "ssh", "destination": destination, "port": null,
               "home": "~/.smithagents", "data_path": "port_forward", "https_port": 7443,
               "https_listen": "0.0.0.0", "https_address": null}),
        json!(FAR),
    );
    // The longest name a runtime has: 60 characters, gpu box's.
    let name = "w".repeat(60);
    let mut list = read_json(&home.join(WORKSPACES_FILE));
    list["workspaces"].as_array_mut().unwrap().push(json!({
        "id": GPU_BOX, "name": "gpu box",
        "runtime": {"kind": "ssh", "destination": "dev@gpu.example", "port": null,
                    "home": "~/.smithagents", "data_path": "auto", "https_port": 7443,
                    "https_listen": "0.0.0.0", "https_address": null, "name": name}}));
    fs::write(home.join(WORKSPACES_FILE), list.to_string()).unwrap();
    let TwoOpened { window, root, .. } = open_listed(cx, &home);
    assert_eq!(open_id(cx, &root), far());

    let left = bounds(cx, window, LEFT_PANE_ID);
    let mut heights = Vec::new();
    for (workspace, shown) in [("build box", &destination), ("gpu box", &name)] {
        if workspace == "gpu box" {
            open_workspace(cx, window, &root, &WorkspaceId::parse(GPU_BOX).unwrap());
        }
        let line = format!("Runtime: {shown}");
        // (a) The whole text is in the line's name.
        assert_eq!(
            label(cx, window, CARD_RUNTIME_ID),
            format!("{line}, connected"),
            "{workspace}"
        );
        // (b) The line is cut to the card's width, not drawn past it.
        let (button, runtime) = (
            bounds(cx, window, CARD_ID),
            bounds(cx, window, CARD_RUNTIME_ID),
        );
        for element in [button, runtime] {
            assert!(element.right() <= left.right(), "{element:?} in {left:?}");
        }
        let mut drawn = Bounds::default();
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            drawn = test_support::texts(window)
                .iter()
                .find(|text| text.text() == line)
                .expect("the line is drawn")
                .bounds();
        })
        .unwrap();
        assert!(drawn.right() <= left.right(), "{drawn:?} in {left:?}");
        assert!(drawn.right() <= runtime.right(), "{drawn:?} in {runtime:?}");
        heights.push((button.size.height, runtime.size.height));
        // (d) The tooltip and the popover's first line say it whole.
        assert_eq!(
            card_tooltip(cx, window, workspace),
            [format!("{workspace}\n{line}")]
        );
        assert_eq!(rested_popover(cx, window, CARD_RUNTIME_ID)[0], line);
    }

    // (c) One line either way: as high as a short line, and the button too.
    open_workspace(cx, window, &root, &WorkspaceId::local());
    assert_eq!(
        texts_in(cx, window, CARD_RUNTIME_ID),
        ["Runtime: This computer"]
    );
    let short = (
        bounds(cx, window, CARD_ID).size.height,
        bounds(cx, window, CARD_RUNTIME_ID).size.height,
    );
    assert_eq!(heights, [short, short], "one line either way");
}

// ---- The runtime's popover ----------------------------------------------------

/// The kit's hover card: the popover opens once the pointer has rested this
/// long on the runtime's line...
const OPEN_DELAY: Duration = Duration::from_millis(600);
/// ...and closes this long after the pointer has left the line and the
/// popover.
const CLOSE_DELAY: Duration = Duration::from_millis(300);
/// A step of the test's clock well under either delay.
const A_MOMENT: Duration = Duration::from_millis(50);

/// What a daemon says of its machine: CPU use at `cpu` percent, 6.1 GB of
/// memory and 120 GB of disk free, and `holds` (as the daemon writes them).
fn machine_status(cpu: f64, holds: Value) -> LimitsStatus {
    let period = |from: &str, to: &str| {
        json!({"from": from, "to": to, "counted_tokens": 0, "input_tokens": 0,
               "output_tokens": 0, "cache_creation_tokens": 0, "cache_read_tokens": 0,
               "cost_usd": 0.0, "runs": 0})
    };
    serde_json::from_value(json!({
        "at": "2026-11-28T15:04:05Z",
        "machine": {
            "cpu_percent": cpu,
            "memory": {"available_bytes": 6549825126u64, "total_bytes": 17179869184u64},
            "disks": [{"repo_id": null, "available_bytes": 128849018880u64,
                       "total_bytes": 494384795648u64}]
        },
        "usage": {
            "day": period("2026-11-28T05:00:00Z", "2026-11-29T05:00:00Z"),
            "week": period("2026-11-23T05:00:00Z", "2026-11-30T05:00:00Z")
        },
        "plan": [],
        "holds": holds
    }))
    .unwrap()
}

/// The daemon's hold of a queue while CPU use is at 91.3 % over 85 %.
fn cpu_hold() -> Value {
    json!([{"kind": "cpu", "percent": 91.3, "max_percent": 85}])
}

/// The texts of the runtime's popover, top to bottom, on a fresh frame;
/// `None` while it is not drawn.
fn popover(cx: &mut TestAppContext, window: WindowHandle<Root>) -> Option<Vec<String>> {
    let mut found = None;
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        found = window.try_find(RUNTIME_INFO_ID).map(|popover| {
            let within = popover.path().to_vec();
            test_support::texts(window)
                .iter()
                .filter(|text| text.path().starts_with(&within))
                .map(|text| text.text().to_owned())
                .collect()
        });
    })
    .unwrap();
    found
}

/// Lets `time` pass on the test's clock, then draws a frame.
fn wait(cx: &mut TestAppContext, window: WindowHandle<Root>, time: Duration) {
    cx.executor().advance_clock(time);
    cx.run_until_parked();
    frame(cx, window);
}

/// Moves the pointer to the middle of the element `id`.
fn point_at(cx: &mut TestAppContext, window: WindowHandle<Root>, id: impl Into<ElementId>) {
    let id = id.into();
    cx.update_window(window.into(), |_, window, cx| window.hover(id, cx))
        .unwrap();
    cx.run_until_parked();
}

/// Moves the pointer to `at`, in the window.
fn pointer_to(cx: &mut TestAppContext, window: WindowHandle<Root>, at: gpui_kit::Point<Pixels>) {
    cx.update_window(window.into(), |_, window, cx| {
        window.pointer_move(at, None, cx)
    })
    .unwrap();
    cx.run_until_parked();
}

/// The runtime's popover once the pointer has rested on the element `id`
/// for the kit's delay. The pointer then leaves for the status bar, and the
/// popover goes.
fn rested_popover(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    id: impl Into<ElementId>,
) -> Vec<String> {
    assert_eq!(popover(cx, window), None, "no popover before");
    point_at(cx, window, id);
    wait(cx, window, OPEN_DELAY);
    let shown = popover(cx, window).expect("the popover shows");
    point_at(cx, window, STATUS_BAR_ID);
    wait(cx, window, CLOSE_DELAY);
    assert_eq!(popover(cx, window), None, "the popover went");
    shown
}

/// The element `id` as the last frame drew it, on a fresh frame.
fn node(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    id: impl Into<ElementId>,
) -> gpui_kit::test::ElementSnapshot {
    let id = id.into();
    let mut found = None;
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        found = Some(window.find(id));
    })
    .unwrap();
    found.unwrap()
}

/// Presses Tab until the element `id` holds the focus.
fn tab_to(cx: &mut TestAppContext, window: WindowHandle<Root>, id: &'static str) {
    for _ in 0..40 {
        if has_focus(cx, window, id) {
            return;
        }
        press(cx, window, "tab");
    }
    panic!("Tab never reached {id}");
}

/// Whether the runtime's line holds the focus.
fn line_has_focus(cx: &mut TestAppContext, window: WindowHandle<Root>) -> bool {
    has_focus(cx, window, CARD_RUNTIME_ID)
}

/// Whether the Workspace's button holds the focus, and not the line.
fn card_has_focus(cx: &mut TestAppContext, window: WindowHandle<Root>) -> bool {
    has_focus(cx, window, CARD_ID) && !line_has_focus(cx, window)
}

#[gpui_kit::test]
fn a_runtimes_readings_show_in_a_popover_on_its_line(cx: &mut TestAppContext) {
    let home = tempfile::tempdir().unwrap();
    let Opened { window, root, .. } = open(cx, home.path(), vec![agent("Mercury")]);
    let dispatch = |cx: &mut TestAppContext, action: Action| {
        shell_state(cx, &root).update(cx, |state, cx| state.dispatch(action, cx));
        frame(cx, window);
    };
    dispatch(cx, Action::LimitsLoaded(machine_status(42.0, json!([]))));
    let readings = readings_now(42);
    let focus_before = shell_has_focus(cx, window);

    // Nothing until the pointer has rested on the line for the kit's delay.
    assert_eq!(popover(cx, window), None);
    point_at(cx, window, CARD_RUNTIME_ID);
    wait(cx, window, OPEN_DELAY - A_MOMENT);
    assert_eq!(popover(cx, window), None, "not before the delay");
    wait(cx, window, A_MOMENT);
    assert_eq!(popover(cx, window).unwrap(), readings);
    assert_eq!(
        shell_has_focus(cx, window),
        focus_before,
        "it takes no focus"
    );
    assert!(!line_has_focus(cx, window));

    // Under the card: it covers neither the name nor the card's menu button.
    let (card, info) = (
        bounds(cx, window, CARD_ID),
        bounds(cx, window, RUNTIME_INFO_ID),
    );
    assert!(info.top() >= card.bottom(), "{info:?} under {card:?}");
    let runtime = bounds(cx, window, CARD_RUNTIME_ID);
    assert!(
        info.top() >= runtime.bottom(),
        "{info:?} under the runtime's line {runtime:?}"
    );

    // What assistive technology is given: the line's name, and what the
    // popover adds as its description, each line said as drawn and ended
    // with a full stop; the popover is a tooltip that says the same.
    let line = node(cx, window, CARD_RUNTIME_ID);
    assert_eq!(line.role(), Some(Role::Group));
    assert_eq!(line.label(), Some("Runtime: This computer, connected"));
    assert_eq!(
        line.description(),
        Some(
            format!(
                "Connected. Daemon {VERSION}, protocol {PROTOCOL}. CPU 42%. Memory 6.1 GB free. \
                 Disk 120 GB free."
            )
            .as_str()
        )
    );
    let tip = node(cx, window, RUNTIME_INFO_ID);
    assert_eq!(tip.role(), Some(Role::Tooltip));
    assert_eq!(tip.label(), line.description());

    // While it is open it says what the daemon says now.
    dispatch(cx, Action::LimitsLoaded(machine_status(57.0, json!([]))));
    assert_eq!(popover(cx, window).unwrap(), readings_now(57));

    // The pointer crosses the gap into the popover: it stays.
    let line = bounds(cx, window, CARD_RUNTIME_ID);
    let info = bounds(cx, window, RUNTIME_INFO_ID);
    pointer_to(
        cx,
        window,
        point(line.center().x, (line.bottom() + info.top()) / 2.),
    );
    wait(cx, window, CLOSE_DELAY - A_MOMENT);
    assert!(popover(cx, window).is_some(), "no flicker in the gap");
    point_at(cx, window, RUNTIME_INFO_ID);
    wait(cx, window, Duration::from_secs(2));
    assert!(popover(cx, window).is_some(), "the pointer is on it");
    // Leaving both closes it, after the kit's delay.
    point_at(cx, window, STATUS_BAR_ID);
    wait(cx, window, CLOSE_DELAY - A_MOMENT);
    assert!(popover(cx, window).is_some());
    wait(cx, window, A_MOMENT);
    assert_eq!(popover(cx, window), None, "the pointer left");

    // Escape closes one the pointer opened, wherever the focus is, and
    // moves no focus.
    point_at(cx, window, CARD_RUNTIME_ID);
    wait(cx, window, OPEN_DELAY);
    assert!(popover(cx, window).is_some());
    press(cx, window, "escape");
    assert_eq!(popover(cx, window), None, "Escape closed it");
    assert_eq!(shell_has_focus(cx, window), focus_before);
    wait(cx, window, Duration::from_secs(2));
    assert_eq!(popover(cx, window), None, "it stays closed");
    point_at(cx, window, STATUS_BAR_ID);
    wait(cx, window, CLOSE_DELAY);

    // Tab reaches the Workspace's button, then the runtime's line: the
    // popover shows at once and the focus stays on the line; Escape closes
    // it.
    tab_to(cx, window, CARD_ID);
    assert!(card_has_focus(cx, window), "the button first");
    assert_eq!(
        popover(cx, window),
        None,
        "the button's own stop shows none"
    );
    press(cx, window, "tab");
    assert!(line_has_focus(cx, window), "then the line");
    assert_eq!(popover(cx, window).unwrap(), readings_now(57));
    press(cx, window, "escape");
    assert_eq!(popover(cx, window), None);
    assert!(line_has_focus(cx, window), "the focus stays on the line");

    assert_eq!(
        label(cx, window, CARD_RUNTIME_ID),
        "Runtime: This computer, connected"
    );
}

/// The daemon's line of the runtime's popover while connected.
fn version_line() -> String {
    format!("Daemon {VERSION}, protocol {PROTOCOL}")
}

/// The local popover of [`machine_status`] at `cpu` percent.
fn readings_now(cpu: u32) -> Vec<String> {
    vec![
        "Runtime: This computer".to_owned(),
        "Connected".to_owned(),
        version_line(),
        format!("CPU {cpu}%"),
        "Memory 6.1 GB free".to_owned(),
        "Disk 120 GB free".to_owned(),
    ]
}

#[gpui_kit::test]
fn the_runtimes_line_is_a_keyboard_stop_inside_the_card(cx: &mut TestAppContext) {
    let home = tempfile::tempdir().unwrap();
    let Opened { window, root, .. } = open(cx, home.path(), vec![agent("Mercury")]);
    shell_state(cx, &root).update(cx, |state, cx| {
        state.dispatch(Action::LimitsLoaded(machine_status(42.0, json!([]))), cx)
    });
    frame(cx, window);

    // A click on the line opens nothing, and takes no focus.
    click(cx, window, CARD_RUNTIME_ID);
    assert!(!menu_open(cx, window), "a click on the line opens no menu");
    assert!(
        !line_has_focus(cx, window),
        "the press gave the line no focus"
    );
    point_at(cx, window, STATUS_BAR_ID);
    wait(cx, window, CLOSE_DELAY);
    // A click on the Workspace's button opens its menu; the pointer then
    // rests on the line while the menu is open: nothing shows over the
    // menu.
    open_card_menu(cx, window);
    point_at(cx, window, CARD_NAME_ID);
    point_at(cx, window, CARD_RUNTIME_ID);
    wait(cx, window, Duration::from_secs(1));
    assert!(menu_open(cx, window));
    assert_eq!(popover(cx, window), None, "nothing over the menu");
    press(cx, window, "escape");
    assert!(!menu_open(cx, window));
    assert!(!line_has_focus(cx, window));
    point_at(cx, window, STATUS_BAR_ID);
    wait(cx, window, CLOSE_DELAY);

    // The Workspace's button, then the line.
    tab_to(cx, window, CARD_ID);
    assert!(card_has_focus(cx, window));
    press(cx, window, "tab");
    assert!(line_has_focus(cx, window));
    assert_eq!(popover(cx, window).unwrap(), readings_now(42));

    // Enter and Space on the line open nothing: no menu, and the focus and
    // the popover stay.
    for key in ["enter", "space"] {
        press(cx, window, key);
        assert!(!menu_open(cx, window), "{key} opens no menu");
        assert!(!page_shown(cx, &root), "{key}");
        assert!(line_has_focus(cx, window), "{key}: still on the line");
        assert_eq!(popover(cx, window).unwrap(), readings_now(42), "{key}");
    }

    // Escape closes the popover only, and a second one changes nothing.
    press(cx, window, "escape");
    assert_eq!(popover(cx, window), None);
    press(cx, window, "escape");
    assert_eq!(popover(cx, window), None);
    assert!(line_has_focus(cx, window), "the focus stays on the line");
    assert!(!menu_open(cx, window));
    assert!(!page_shown(cx, &root));

    // Shift-Tab goes back to the Workspace's button, which shows no
    // popover; Tab comes back to the line, and the popover with it.
    press(cx, window, "shift-tab");
    assert!(card_has_focus(cx, window));
    assert_eq!(popover(cx, window), None);
    press(cx, window, "tab");
    assert!(line_has_focus(cx, window));
    assert_eq!(popover(cx, window).unwrap(), readings_now(42));

    // The next Tab leaves the card: the popover goes.
    press(cx, window, "tab");
    assert!(
        !has_focus(cx, window, CARD_ID) && !line_has_focus(cx, window),
        "the next stop is out of the card"
    );
    assert_eq!(popover(cx, window), None);
}

#[gpui_kit::test]
fn a_held_queue_marks_the_runtimes_line(cx: &mut TestAppContext) {
    let home = tempfile::tempdir().unwrap();
    let Opened { window, root, .. } = open(cx, home.path(), vec![agent("Mercury")]);
    let native = dark_native();
    let dispatch = |cx: &mut TestAppContext, action: Action| {
        shell_state(cx, &root).update(cx, |state, cx| state.dispatch(action, cx));
        frame(cx, window);
    };
    dispatch(
        cx,
        Action::IntentsLoaded(vec![intent("me", IntentState::Queued, Phase::Review)]),
    );
    dispatch(cx, Action::LimitsLoaded(machine_status(91.3, cpu_hold())));

    // Seen without any hover: a dot in status-warn at the line's end, and
    // the words in the line's name; the Workspace's button says the
    // Workspace, whose runtime's queue it is not.
    assert_eq!(popover(cx, window), None);
    let (mark, line) = (
        bounds(cx, window, CARD_RUNTIME_MARK_ID),
        bounds(cx, window, CARD_RUNTIME_ID),
    );
    assert!(line.contains(&mark.center()), "{mark:?} in {line:?}");
    assert_eq!((mark.size.width, mark.size.height), (px(6.), px(6.)));
    let mut paint = None;
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        paint = Some(painted_at(window, mark.center()));
    })
    .unwrap();
    assert_eq!(paint.unwrap(), token_background(&native, "status-warn"));
    assert_eq!(
        label(cx, window, CARD_RUNTIME_ID),
        "Runtime: This computer, connected, queue held"
    );
    assert_eq!(card_label(cx, window), "Workspace Main, connected");
    let version = version_line();
    assert_eq!(
        node(cx, window, CARD_RUNTIME_ID).description(),
        Some(
            format!(
                "Connected. {version}. Queue held: CPU use is at 91%. CPU 91%. Memory 6.1 GB \
                 free. Disk 120 GB free."
            )
            .as_str()
        )
    );

    // The hold's sentence comes after the daemon's line.
    assert_eq!(
        rested_popover(cx, window, CARD_RUNTIME_ID),
        [
            "Runtime: This computer",
            "Connected",
            version.as_str(),
            "Queue held: CPU use is at 91%",
            "CPU 91%",
            "Memory 6.1 GB free",
            "Disk 120 GB free"
        ]
    );

    // The hold ends: no mark.
    dispatch(cx, Action::LimitsLoaded(machine_status(40.0, json!([]))));
    assert!(!drawn(cx, window, CARD_RUNTIME_MARK_ID));
    assert_eq!(
        label(cx, window, CARD_RUNTIME_ID),
        "Runtime: This computer, connected"
    );
    assert_eq!(card_label(cx, window), "Workspace Main, connected");
    // A hold with nothing queued holds nothing yet: no mark either.
    dispatch(cx, Action::IntentsLoaded(vec![]));
    dispatch(cx, Action::LimitsLoaded(machine_status(91.3, cpu_hold())));
    assert!(!drawn(cx, window, CARD_RUNTIME_MARK_ID));
}

#[gpui_kit::test]
fn the_compact_card_carries_the_popover_and_the_mark(cx: &mut TestAppContext) {
    let home = tempfile::tempdir().unwrap();
    let Opened { window, root, .. } = open(cx, home.path(), vec![agent("Mercury")]);
    let native = dark_native();
    shell_state(cx, &root).update(cx, |state, cx| {
        state.set_left_pane_mode(LeftPaneMode::Compact, cx);
        state.dispatch(
            Action::IntentsLoaded(vec![intent("me", IntentState::Queued, Phase::Review)]),
            cx,
        );
        state.dispatch(Action::LimitsLoaded(machine_status(91.3, cpu_hold())), cx);
    });
    frame(cx, window);
    assert!(
        !drawn(cx, window, CARD_RUNTIME_ID),
        "no line in the compact card"
    );

    // The mark is on the card, and the word in its name.
    let (mark, card) = (
        bounds(cx, window, CARD_RUNTIME_MARK_ID),
        bounds(cx, window, CARD_ID),
    );
    assert!(card.contains(&mark.center()), "{mark:?} in {card:?}");
    let mut paint = None;
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        paint = Some(painted_at(window, mark.center()));
    })
    .unwrap();
    assert_eq!(paint.unwrap(), token_background(&native, "status-warn"));
    assert_eq!(
        card_label(cx, window),
        "Workspace Main, Runtime: This computer, connected, queue held"
    );
    // The square is the card's node for assistive technology: a button,
    // named as the card and described by what the popover says; the kit's
    // button around it is not in the tree.
    let marker = node(cx, window, CARD_MARKER_ID);
    assert_eq!(marker.role(), Some(Role::Button));
    assert_eq!(
        marker.label(),
        Some("Workspace Main, Runtime: This computer, connected, queue held")
    );
    assert_eq!(
        marker.description(),
        Some(
            format!(
                "Runtime: This computer. Connected. Daemon {VERSION}, protocol {PROTOCOL}. \
                 Queue held: CPU use is at 91%. CPU 91%. Memory 6.1 GB free. Disk 120 GB free."
            )
            .as_str()
        )
    );
    assert_eq!(node(cx, window, CARD_ID).role(), None);

    // The popover is on the card itself, under it, and names the Workspace
    // first.
    let version = version_line();
    let lines = [
        "Main",
        "Runtime: This computer",
        "Connected",
        version.as_str(),
        "Queue held: CPU use is at 91%",
        "CPU 91%",
        "Memory 6.1 GB free",
        "Disk 120 GB free",
    ];
    point_at(cx, window, CARD_ID);
    wait(cx, window, OPEN_DELAY);
    assert_eq!(popover(cx, window).unwrap(), lines);
    let info = bounds(cx, window, RUNTIME_INFO_ID);
    assert!(info.top() >= card.bottom(), "{info:?} under {card:?}");
    point_at(cx, window, STATUS_BAR_ID);
    wait(cx, window, CLOSE_DELAY);
    assert_eq!(popover(cx, window), None);

    // With the keyboard: one stop, the square; the popover shows while it
    // has the focus, and Escape closes it and leaves the focus there.
    tab_to(cx, window, CARD_ID);
    assert!(has_focus(cx, window, CARD_MARKER_ID));
    assert_eq!(popover(cx, window).unwrap(), lines);
    press(cx, window, "escape");
    assert_eq!(popover(cx, window), None);
    assert!(has_focus(cx, window, CARD_MARKER_ID));
    // Enter and Space open the card's menu; nothing shows over it; Escape
    // closes it and the focus is back.
    for key in ["enter", "space"] {
        press(cx, window, key);
        assert!(menu_open(cx, window), "{key} opens the card's menu");
        assert_eq!(popover(cx, window), None, "{key}: nothing over the menu");
        press(cx, window, "escape");
        assert!(!menu_open(cx, window), "{key}");
        assert!(has_focus(cx, window, CARD_MARKER_ID), "{key}: back on it");
    }
    // The next Tab leaves the card.
    press(cx, window, "tab");
    assert!(!has_focus(cx, window, CARD_ID));
    assert_eq!(popover(cx, window), None);
}

#[gpui_kit::test]
fn enter_and_space_on_the_expanded_cards_button_open_its_menu(cx: &mut TestAppContext) {
    let home = tempfile::tempdir().unwrap();
    let Opened { window, root, .. } = open(cx, home.path(), vec![agent("Mercury")]);
    // Tab reaches the Workspace's button; Enter and Space on it open the
    // Workspace's menu, as a click does; Escape closes it and the focus is
    // back on the button.
    tab_to(cx, window, CARD_ID);
    assert!(card_has_focus(cx, window));
    for key in ["enter", "space"] {
        press(cx, window, key);
        assert!(menu_open(cx, window), "{key} opens the Workspace's menu");
        assert_eq!(
            card_menu(cx, window),
            ["✓ Main", "---", "New Workspace…", "Workspaces…"],
            "{key}"
        );
        assert!(!page_shown(cx, &root), "{key}");
        press(cx, window, "escape");
        assert!(!menu_open(cx, window), "{key}");
        assert!(card_has_focus(cx, window), "{key}: back on the button");
    }
}

#[gpui_kit::test]
fn a_switch_shows_the_other_workspaces_readings(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let TwoOpened { window, root, .. } = open_two(cx, dir.path());
    shell_state(cx, &root).update(cx, |state, cx| {
        state.dispatch(Action::LimitsLoaded(machine_status(42.0, json!([]))), cx)
    });
    frame(cx, window);

    open_workspace(cx, window, &root, &studio());
    shell_state(cx, &root).update(cx, |state, cx| {
        state.dispatch(Action::LimitsLoaded(machine_status(7.0, json!([]))), cx)
    });
    frame(cx, window);
    point_at(cx, window, CARD_RUNTIME_ID);
    wait(cx, window, OPEN_DELAY);
    assert_eq!(popover(cx, window).unwrap(), readings_now(7));
    let drawn = drawn_texts(cx, window);
    assert!(
        drawn.iter().all(|text| !text.contains("CPU 42%")),
        "{drawn:?}"
    );
}

#[gpui_kit::test]
fn the_open_popover_says_what_is_true_now(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    write_list_with_far(&home, far_runtime(), json!(FAR));
    // The link's last failure, as the shell reads it.
    let stopped = Rc::new(Cell::new(false));
    let (mut offline, _) = offline_shells(&home, |_| vec![]);
    let failing = stopped.clone();
    let shells: ShellFactory = Box::new(move |workspace, runtime, folder| {
        let failing = failing.clone();
        ShellOptions {
            link_failure: Some(Rc::new(move || {
                failing.get().then(|| LinkFailure::Stopped {
                    message: "SmithAgents is not installed on build box.".into(),
                    kind: LinkErrorKind::NotInstalled,
                })
            })),
            ..offline(workspace, runtime, folder)
        }
    });
    let (tab_host, _, _) = recording_engine();
    let (window, root) = open_root(
        cx,
        AppRootOptions {
            app_home: home.clone(),
            tab_host: Some(tab_host),
            shells,
            list_read_only: false,
            remote: no_remote(&home),
        },
    );
    frame(cx, window);
    assert_eq!(open_id(cx, &root), far());
    let dispatch = |cx: &mut TestAppContext, action: Action| {
        shell_state(cx, &root).update(cx, |state, cx| state.dispatch(action, cx));
        frame(cx, window);
    };
    let unreachable = || {
        Action::DataPathChanged(Some(PathInUse::PortForward(ForwardReason::Unreachable {
            host: "build.example".into(),
            port: 7443,
        })))
    };
    const LINE: &str = "Runtime: dev@build.example";
    const FORWARD: &str = "Connected through an SSH port-forward";
    const WHY: &str = "Port 7443 on build.example cannot be reached from this computer.";
    let version = version_line();
    let version = version.as_str();
    dispatch(cx, unreachable());
    dispatch(cx, Action::ConnectionChanged(Connection::Connected));
    dispatch(cx, Action::LimitsLoaded(machine_status(42.0, json!([]))));
    let description = |cx: &mut TestAppContext| {
        node(cx, window, CARD_RUNTIME_ID)
            .description()
            .map(str::to_owned)
    };

    // Held open by the keyboard's focus on the line.
    tab_to(cx, window, CARD_ID);
    press(cx, window, "tab");
    assert!(line_has_focus(cx, window));
    assert_eq!(
        popover(cx, window).unwrap(),
        [
            LINE,
            FORWARD,
            WHY,
            version,
            "CPU 42%",
            "Memory 6.1 GB free",
            "Disk 120 GB free"
        ]
    );
    assert_eq!(
        description(cx),
        Some(format!(
            "{FORWARD}. Port 7443 on build.example cannot be reached from this computer. \
             {version}. CPU 42%. Memory 6.1 GB free. Disk 120 GB free."
        ))
    );

    // New readings, then a hold: shown at once.
    dispatch(cx, Action::LimitsLoaded(machine_status(57.0, json!([]))));
    assert_eq!(popover(cx, window).unwrap()[4], "CPU 57%");
    dispatch(
        cx,
        Action::IntentsLoaded(vec![intent("me", IntentState::Queued, Phase::Review)]),
    );
    dispatch(cx, Action::LimitsLoaded(machine_status(91.3, cpu_hold())));
    assert_eq!(
        popover(cx, window).unwrap(),
        [
            LINE,
            FORWARD,
            WHY,
            version,
            "Queue held: CPU use is at 91%",
            "CPU 91%",
            "Memory 6.1 GB free",
            "Disk 120 GB free"
        ]
    );
    assert!(drawn(cx, window, CARD_RUNTIME_MARK_ID));

    // HTTPS again: no reason.
    dispatch(
        cx,
        Action::DataPathChanged(Some(PathInUse::Https {
            host: "build.example".into(),
            port: 7443,
        })),
    );
    assert_eq!(
        popover(cx, window).unwrap(),
        [
            LINE,
            "Connected over HTTPS, port 7443",
            version,
            "Queue held: CPU use is at 91%",
            "CPU 91%",
            "Memory 6.1 GB free",
            "Disk 120 GB free"
        ]
    );

    // The link drops: nothing of the machine, the hold, the daemon or the
    // path.
    dispatch(cx, Action::ConnectionChanged(Connection::Reconnecting));
    assert_eq!(popover(cx, window).unwrap(), [LINE, "Reconnecting…"]);
    assert_eq!(description(cx).as_deref(), Some("Reconnecting…"));
    assert!(!drawn(cx, window, CARD_RUNTIME_MARK_ID));
    // It connects again over the forward, before any reading.
    dispatch(cx, unreachable());
    dispatch(cx, Action::LimitsUnknown);
    dispatch(cx, Action::ConnectionChanged(Connection::Connected));
    assert_eq!(
        popover(cx, window).unwrap(),
        [LINE, FORWARD, WHY, version, NO_READINGS_TEXT]
    );
    assert_eq!(
        description(cx),
        Some(format!(
            "{FORWARD}. Port 7443 on build.example cannot be reached from this computer. \
             {version}. No readings yet."
        ))
    );

    // The link stops.
    stopped.set(true);
    dispatch(cx, Action::ConnectionChanged(Connection::Reconnecting));
    assert_eq!(
        popover(cx, window).unwrap(),
        [
            LINE,
            "Not connected",
            "SmithAgents is not installed on build box."
        ]
    );
    assert_eq!(
        description(cx).as_deref(),
        Some("Not connected. SmithAgents is not installed on build box.")
    );
    assert!(line_has_focus(cx, window), "held open all along");

    // A switch: nothing of build box is drawn.
    open_workspace(cx, window, &root, &WorkspaceId::local());
    assert_eq!(popover(cx, window), None);
    let drawn = drawn_texts(cx, window);
    assert!(
        drawn.iter().all(|text| !text.contains("build.example")
            && !text.contains("port-forward")
            && !text.contains("CPU")
            && !text.contains("Queue held")),
        "{drawn:?}"
    );
}

#[gpui_kit::test]
fn the_popover_stays_in_the_smallest_window_under_the_card(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    // The longest destination the file reads: 255 characters.
    let destination = format!("dev@{}.example", "b".repeat(243));
    write_list_with_far(
        &home,
        json!({"kind": "ssh", "destination": destination, "port": null,
               "home": "~/.smithagents", "data_path": "auto", "https_port": 7443,
               "https_listen": "0.0.0.0", "https_address": null}),
        json!(FAR),
    );
    let (shells, _) = offline_shells(&home, |_| vec![]);
    let (tab_host, _, _) = recording_engine();
    let (window, root) = open_root_sized(
        cx,
        AppRootOptions {
            app_home: home.clone(),
            tab_host: Some(tab_host),
            shells,
            list_read_only: false,
            remote: no_remote(&home),
        },
        (
            f32::from(MIN_WINDOW_SIZE.width),
            f32::from(MIN_WINDOW_SIZE.height),
        ),
    );
    frame(cx, window);
    assert_eq!(open_id(cx, &root), far());
    shell_state(cx, &root).update(cx, |state, cx| {
        state.dispatch(
            Action::DataPathChanged(Some(PathInUse::PortForward(ForwardReason::Impostor {
                host: "build.example".into(),
                port: 7443,
            }))),
            cx,
        );
        state.dispatch(
            Action::IntentsLoaded(vec![intent("me", IntentState::Queued, Phase::Review)]),
            cx,
        );
        state.dispatch(Action::LimitsLoaded(machine_status(91.3, cpu_hold())), cx);
    });
    frame(cx, window);

    point_at(cx, window, CARD_RUNTIME_ID);
    wait(cx, window, OPEN_DELAY);
    let line = format!("Runtime: {destination}");
    let version = version_line();
    assert_eq!(
        popover(cx, window).unwrap(),
        [
            line.as_str(),
            "Connected through an SSH port-forward",
            "Port 7443 on build.example is answered by something other than this runtime's \
             daemon.",
            version.as_str(),
            "Queue held: CPU use is at 91%",
            "CPU 91%",
            "Memory 6.1 GB free",
            "Disk 120 GB free"
        ]
    );
    let in_the_window = |cx: &mut TestAppContext| {
        let card = bounds(cx, window, CARD_ID);
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            let view = window.viewport_size();
            assert_eq!(
                (view.width, view.height),
                (MIN_WINDOW_SIZE.width, MIN_WINDOW_SIZE.height)
            );
            let info = window.find(RUNTIME_INFO_ID);
            let within = info.path().to_vec();
            let info = info.bounds();
            assert!(info.top() >= card.bottom(), "{info:?} under {card:?}");
            assert!(
                info.left() >= px(0.) && info.right() <= view.width && info.bottom() <= view.height,
                "{info:?} in {view:?}"
            );
            // Every line is drawn to its whole width, inside it.
            for text in test_support::texts(window)
                .iter()
                .filter(|text| text.path().starts_with(&within))
            {
                let drawn = text.bounds();
                assert!(
                    drawn.left() >= info.left() && drawn.right() <= info.right(),
                    "{:?}: {drawn:?} in {info:?}",
                    text.text()
                );
            }
        })
        .unwrap();
    };
    in_the_window(cx);

    // Taller than the room under the card: still under it and in the
    // window (it scrolls).
    let far_host = format!("{}.example", "h".repeat(248));
    shell_state(cx, &root).update(cx, |state, cx| {
        state.dispatch(
            Action::DataPathChanged(Some(PathInUse::PortForward(ForwardReason::Proxied {
                host: far_host.clone(),
            }))),
            cx,
        )
    });
    frame(cx, window);
    assert_eq!(
        popover(cx, window).unwrap()[2],
        format!(
            "{far_host} is reached through another machine, so this runtime uses an SSH \
             port-forward."
        )
    );
    in_the_window(cx);
}

#[gpui_kit::test]
fn the_popover_never_shows_over_the_start_page(cx: &mut TestAppContext) {
    let home = tempfile::tempdir().unwrap();
    let Opened { window, root, .. } = open(cx, home.path(), vec![agent("Mercury")]);
    shell_state(cx, &root).update(cx, |state, cx| {
        state.dispatch(Action::LimitsLoaded(machine_status(42.0, json!([]))), cx)
    });
    frame(cx, window);
    point_at(cx, window, CARD_RUNTIME_ID);
    wait(cx, window, OPEN_DELAY);
    assert_eq!(popover(cx, window).unwrap(), readings_now(42));

    // The page comes over the window while the pointer still rests where
    // the line was: the popover goes, and stays gone.
    press(cx, window, "cmd-shift-o");
    assert!(page_shown(cx, &root));
    assert_eq!(popover(cx, window), None);
    wait(cx, window, Duration::from_secs(2));
    assert_eq!(popover(cx, window), None);
    // The page's Escape closes the page: the popover had none to take.
    press(cx, window, "escape");
    assert!(!page_shown(cx, &root));
}

#[gpui_kit::test]
fn an_edit_refused_changes_nothing_in_the_list(cx: &mut TestAppContext) {
    // A Workspace whose first runtime is of a kind this version does not
    // know, and one whose first runtime it cannot read, both not open.
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    write_list(&home, Value::Null);
    let newer_entry = json!({"name": "Far away", "id": NEWER, "pinned": 1,
        "runtime": {"kind": "orbital", "at": "x"}});
    let unreadable = WorkspaceId::random();
    let unreadable_entry = json!({"id": unreadable.as_str(), "name": "Bad box",
        "runtime": {"kind": "ssh", "destination": "-dev@build.example"}});
    let mut list = read_json(&home.join(WORKSPACES_FILE));
    list["workspaces"]
        .as_array_mut()
        .unwrap()
        .extend([newer_entry.clone(), unreadable_entry.clone()]);
    fs::write(home.join(WORKSPACES_FILE), list.to_string()).unwrap();
    let TwoOpened { window, root, .. } = open_listed(cx, &home);
    assert_eq!(open_id(cx, &root), WorkspaceId::local());
    let newer = WorkspaceId::parse(NEWER).unwrap();
    let before = root.read_with(cx, |root, _| root.list().clone());

    for (id, place, refusal) in [
        (&newer, Place::ThisComputer, NEWER_KIND_TEXT),
        (
            &newer,
            Place::Ssh(SshRuntime::new(build_example())),
            NEWER_KIND_TEXT,
        ),
        (&unreadable, Place::ThisComputer, UNREADABLE_TEXT),
        (
            &unreadable,
            Place::Ssh(SshRuntime::new(build_example())),
            UNREADABLE_TEXT,
        ),
    ] {
        let runtime = first_runtime(cx, &root, id);
        let edited = root.update(cx, |root, cx| {
            root.edit_runtime(id, &runtime, Some("Lab".into()), place, cx)
        });
        assert_eq!(edited, Err(refusal.to_owned()));
        assert_eq!(
            listed_names(cx, &root),
            ["Local", "Studio", "Far away", "Bad box"]
        );
        assert_eq!(root.read_with(cx, |root, _| root.list().clone()), before);
    }
    // Studio's runtime is this computer: it never moves to another machine,
    // and its name stays.
    let runtime = first_runtime(cx, &root, &studio());
    let moved = root.update(cx, |root, cx| {
        root.edit_runtime(
            &studio(),
            &runtime,
            Some("Lab".into()),
            Place::Ssh(SshRuntime::new(build_example())),
            cx,
        )
    });
    assert!(moved.is_err(), "{moved:?}");
    assert_eq!(root.read_with(cx, |root, _| root.list().clone()), before);
    // A runtime that is not listed, of a Workspace that is or is not.
    let gone = RuntimeId::random();
    for (id, refusal) in [
        (&studio(), "That runtime is no longer in the list."),
        (
            &WorkspaceId::random(),
            "That Workspace is no longer in the list.",
        ),
    ] {
        let edited = root.update(cx, |root, cx| {
            root.edit_runtime(id, &gone, None, Place::ThisComputer, cx)
        });
        assert_eq!(edited, Err(refusal.to_owned()));
        assert_eq!(root.read_with(cx, |root, _| root.list().clone()), before);
    }

    // A create that saves afterwards writes both entries exactly as they
    // were read: the refused renames are not in memory either.
    let created = cx
        .update_window(window.into(), |_, window, cx| {
            root.update(cx, |root, cx| {
                root.create_workspace("New".into(), None, Place::ThisComputer, None, window, cx)
            })
        })
        .unwrap()
        .expect("created");
    let json = read_json(&home.join(WORKSPACES_FILE));
    assert_eq!(
        names(&json),
        ["Local", "Studio", "Far away", "Bad box", "New"]
    );
    let keys =
        |value: &Value| -> Vec<String> { value.as_object().unwrap().keys().cloned().collect() };
    for (written, entry) in [
        (&json["workspaces"][2], &newer_entry),
        (&json["workspaces"][3], &unreadable_entry),
    ] {
        assert_eq!(written, entry);
        assert_eq!(keys(written), keys(entry));
        assert_eq!(keys(&written["runtime"]), keys(&entry["runtime"]));
    }
    assert_eq!(json["workspaces"][4]["id"], created.as_str());
}

// ---- A Workspace's runtimes on the page -----------------------------------

/// The id of build box's runtime, after a Workspace's first.
const BUILD_BOX_RUNTIME: &str = "0d3f8a52-9a4e-4f1b-8c2d-5e6f7a8b9c0e";
/// The id of a runtime of a kind this version does not know.
const ORBITAL_RUNTIME: &str = "9a8b7c6d-5e4f-4a3b-8c2d-1e0f9a8b7c6d";
/// The id of a first runtime that has one of its own.
const LAPTOP_RUNTIME: &str = "5b1c2d3e-4f5a-4b6c-8d7e-9f0a1b2c3d4e";

/// `build box` on dev@build.example, with its own id and name, as the
/// runtime after a Workspace's first.
fn build_box_runtime() -> Value {
    let mut runtime = far_runtime();
    runtime["id"] = json!(BUILD_BOX_RUNTIME);
    runtime["name"] = json!("build box");
    runtime
}

/// Writes local, then Studio, its first runtime `first` and its others
/// `more`, then build box, whose runtime is dev@build.example;
/// `last_opened` null.
fn write_list_with_runtimes(home: &Path, first: Value, more: Value) {
    let list = json!({"version": 1, "last_opened": null,
        "workspaces": [{"id": "local", "name": "Local", "runtime": {"kind": "local"}},
                       {"id": STUDIO, "name": "Studio", "runtime": first,
                        "more_runtimes": more},
                       {"id": FAR, "name": "build box", "runtime": far_runtime()}]});
    fs::write(home.join(WORKSPACES_FILE), list.to_string()).unwrap();
}

#[gpui_kit::test]
fn a_workspace_on_the_page_has_its_runtimes_rows_and_two_menus(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    write_list(&home, Value::Null);
    // Lab: its first runtime this computer named "Laptop", then build box
    // on dev@build.example, then a runtime of a kind this version does not
    // know.
    let mut list = read_json(&home.join(WORKSPACES_FILE));
    list["workspaces"].as_array_mut().unwrap().push(json!({
        "id": LAB, "name": "Lab", "runtime": {"kind": "local", "name": "Laptop"},
        "more_runtimes": [build_box_runtime(), {"id": ORBITAL_RUNTIME, "kind": "orbital"}]}));
    fs::write(home.join(WORKSPACES_FILE), list.to_string()).unwrap();
    let written = fs::read(home.join(WORKSPACES_FILE)).unwrap();
    let lab = WorkspaceId::parse(LAB).unwrap();
    let TwoOpened { window, root, .. } = open_listed(cx, &home);
    activate(cx, window);
    press(cx, window, "cmd-shift-o");

    // One runtime: its row says it after the word, under no caption.
    assert_eq!(
        row_texts(cx, window, &studio()),
        ["Studio", "Open", "Runtime: This computer"]
    );
    open_row_menu(cx, window, &studio());
    assert_eq!(
        menu_lines(cx, window),
        ["Rename…", "Add runtime…", "Remove…"]
    );
    press(cx, window, "escape");
    assert!(!menu_open(cx, window));
    open_runtime_menu(cx, window, &studio());
    assert_eq!(
        menu_lines(cx, window),
        [LAST_RUNTIME_TEXT, "Edit…", "Remove…"]
    );
    press(cx, window, "escape");
    assert!(!menu_open(cx, window));
    assert!(page_shown(cx, &root), "Escape closed the menus only");

    // Several: the caption, then every row in the file's order, each note
    // in words; every row of a runtime this version uses has a menu
    // button, the one of a kind it does not know has none.
    let keys = row_keys_of(&root, cx, &home, &lab);
    assert_eq!(keys.len(), 3);
    assert_eq!(
        row_texts(cx, window, &lab),
        [
            "Lab",
            "Open",
            "Laptop · This computer",
            "build box · dev@build.example",
            "Runtime 3",
            NEWER_KIND_TEXT,
        ]
    );
    let mut tops = Vec::new();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(
            window.find_all(RUNTIMES_CAPTION_ID).len(),
            1,
            "only Lab has a caption"
        );
        let card = window.within(workspace_row_id(&lab));
        let caption = card.find(RUNTIMES_CAPTION_ID);
        assert_eq!(reads(caption.clone()), "Runtimes");
        tops.push(caption.bounds().top());
        for key in &keys {
            tops.push(card.find(runtime_row_id(&lab, key)).bounds().top());
        }
    })
    .unwrap();
    assert!(
        tops.windows(2).all(|pair| pair[0] < pair[1]),
        "top to bottom: {tops:?}"
    );
    assert!(drawn(cx, window, runtime_menu_id(&lab, &keys[0])));
    assert!(drawn(cx, window, runtime_menu_id(&lab, &keys[1])));
    assert!(
        drawn(cx, window, runtime_menu_id(&lab, &keys[2])),
        "the kind it does not know has a menu: Remove…"
    );
    open_runtime_menu(cx, window, &lab);
    assert_eq!(menu_lines(cx, window), ["Edit…", "Remove…"]);
    choose_in_menu(cx, window, EDIT_LABEL);
    assert_eq!(label(cx, window, FORM_TITLE_ID), "Edit Laptop");

    // Showing the rows changes nothing in the file.
    assert_eq!(fs::read(home.join(WORKSPACES_FILE)).unwrap(), written);
}

#[gpui_kit::test]
fn the_keyboard_goes_through_a_card_open_then_its_menu_then_its_runtimes(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let TwoOpened { window, .. } = open_two(cx, dir.path());
    activate(cx, window);
    press(cx, window, "cmd-shift-o");
    let local = WorkspaceId::local();
    let stops: [ElementId; 8] = [
        BACK_ID.into(),
        NEW_WORKSPACE_ID.into(),
        workspace_open_id(&local),
        workspace_menu_id(&local),
        runtime_menu_id(&local, &local.to_string()),
        workspace_open_id(&studio()),
        workspace_menu_id(&studio()),
        runtime_menu_id(&studio(), &studio().to_string()),
    ];
    for stop in &stops {
        press(cx, window, "tab");
        assert!(has_focus(cx, window, stop.clone()), "Tab to {stop:?}");
    }
    for stop in stops.iter().rev().skip(1) {
        press(cx, window, "shift-tab");
        assert!(has_focus(cx, window, stop.clone()), "Shift-Tab to {stop:?}");
    }
    // Enter on the runtime's menu button opens its menu; Escape gives the
    // focus back to the button.
    for _ in 0..4 {
        press(cx, window, "tab");
    }
    assert!(has_focus(
        cx,
        window,
        runtime_menu_id(&local, &local.to_string())
    ));
    press(cx, window, "enter");
    assert!(menu_open(cx, window));
    assert_eq!(menu_lines(cx, window), ["Edit…"]);
    press(cx, window, "escape");
    assert!(!menu_open(cx, window));
    assert!(has_focus(
        cx,
        window,
        runtime_menu_id(&local, &local.to_string())
    ));
}

#[gpui_kit::test]
fn rename_saves_the_name_and_nothing_else(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    // Studio with a key this version does not know on its entry and in its
    // runtime, and a runtime it cannot use after its first.
    let list = json!({"version": 1, "last_opened": null, "pinned": [STUDIO],
        "workspaces": [{"id": "local", "name": "Local", "runtime": {"kind": "local"}},
                       {"name": "Studio", "id": STUDIO, "colour": "teal",
                        "runtime": {"kind": "local", "nice": 1},
                        "more_runtimes": [{"id": ORBITAL_RUNTIME, "kind": "orbital", "zone": 1}]},
                       {"id": FAR, "name": "build box", "runtime": far_runtime()}]});
    fs::write(home.join(WORKSPACES_FILE), list.to_string()).unwrap();
    let TwoOpened { window, root, .. } = open_listed(cx, &home);
    activate(cx, window);
    // The app writes the list once in its own way, changing nothing: build
    // box keeps its name.
    root.update(cx, |root, cx| {
        root.rename_workspace(&far(), "build box".into(), cx)
    })
    .unwrap();
    let before = fs::read_to_string(home.join(WORKSPACES_FILE)).unwrap();
    assert_eq!(before.matches(r#""name": "Studio""#).count(), 1);
    assert_eq!(read_json(&home.join(WORKSPACES_FILE)), list);
    press(cx, window, "cmd-shift-o");

    rename(cx, window, &studio());
    assert_eq!(label(cx, window, FORM_TITLE_ID), "Rename Studio");
    assert_eq!(
        name_field(cx, window, NAME_INPUT_ID),
        ("Studio".to_owned(), true)
    );
    press(cx, window, "cmd-a");
    type_text(cx, window, " Lab ");
    click(cx, window, SAVE_ID);

    // The name, trimmed, and not one other byte.
    assert_eq!(
        fs::read_to_string(home.join(WORKSPACES_FILE)).unwrap(),
        before.replace(r#""name": "Studio""#, r#""name": "Lab""#)
    );
    assert_eq!(
        row_texts(cx, window, &studio()),
        ["Lab", "Open", "This computer", "Runtime 2", NEWER_KIND_TEXT]
    );
    assert!(!drawn(cx, window, FORM_ID));
    assert_eq!(listed_names(cx, &root), ["Local", "Lab", "build box"]);
}

#[gpui_kit::test]
fn an_edit_saves_the_runtime_and_nothing_else(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    // Studio with a key this version does not know on its entry and in its
    // runtime, and a runtime it cannot use after its first.
    let list = json!({"version": 1, "last_opened": null, "pinned": [STUDIO],
        "workspaces": [{"id": "local", "name": "Local", "runtime": {"kind": "local"}},
                       {"name": "Studio", "id": STUDIO, "colour": "teal",
                        "runtime": {"kind": "local", "nice": 1},
                        "more_runtimes": [{"id": ORBITAL_RUNTIME, "kind": "orbital", "zone": 1}]},
                       {"id": FAR, "name": "build box", "runtime": far_runtime()}]});
    fs::write(home.join(WORKSPACES_FILE), list.to_string()).unwrap();
    let TwoOpened { window, root, .. } = open_listed(cx, &home);
    activate(cx, window);
    // The app writes the list once in its own way, changing nothing: build
    // box keeps its name.
    root.update(cx, |root, cx| {
        root.rename_workspace(&far(), "build box".into(), cx)
    })
    .unwrap();
    let before = fs::read_to_string(home.join(WORKSPACES_FILE)).unwrap();
    let nice = "\"nice\": 1\n";
    assert_eq!(before.matches(nice).count(), 1);
    assert_eq!(read_json(&home.join(WORKSPACES_FILE)), list);
    press(cx, window, "cmd-shift-o");

    edit(cx, window, &studio());
    assert_eq!(label(cx, window, FORM_TITLE_ID), "Edit This computer");
    type_text(cx, window, " Laptop ");
    click(cx, window, SAVE_ID);

    // The name, trimmed, after the runtime's own keys, and not one other
    // byte: the key it does not know, its kept runtime and every other
    // entry are as they were.
    assert_eq!(
        fs::read_to_string(home.join(WORKSPACES_FILE)).unwrap(),
        before.replace(nice, "\"nice\": 1,\n        \"name\": \"Laptop\"\n")
    );
    assert_eq!(
        row_texts(cx, window, &studio()),
        [
            "Studio",
            "Open",
            "Laptop · This computer",
            "Runtime 2",
            NEWER_KIND_TEXT
        ]
    );
    assert!(!drawn(cx, window, FORM_ID));
    // The keys are with the page: Escape closes it.
    press(cx, window, "escape");
    assert!(!page_shown(cx, &root));

    // Cancel saves nothing, and leaves the keys with the page too.
    let saved = fs::read(home.join(WORKSPACES_FILE)).unwrap();
    press(cx, window, "cmd-shift-o");
    edit(cx, window, &studio());
    press(cx, window, "cmd-a");
    type_text(cx, window, "Lab");
    click(cx, window, CANCEL_FORM_ID);
    assert!(!drawn(cx, window, FORM_ID));
    assert_eq!(fs::read(home.join(WORKSPACES_FILE)).unwrap(), saved);
    press(cx, window, "escape");
    assert!(!page_shown(cx, &root));
}

#[gpui_kit::test]
fn a_save_that_leaves_a_name_as_shown_keeps_the_name_the_file_holds(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    // Names of 80 characters, edited by hand, which the forms show cut to
    // 60; the runtime's on two lines.
    let name = format!("build box {}", "x".repeat(70));
    let runtime_name = format!("gpu\nbox {}", "y".repeat(72));
    assert_eq!(
        (name.chars().count(), runtime_name.chars().count()),
        (80, 80)
    );
    let mut runtime = far_runtime();
    runtime["name"] = json!(runtime_name);
    write_list_with_far(&home, runtime, Value::Null);
    let mut list = read_json(&home.join(WORKSPACES_FILE));
    list["workspaces"][2]["name"] = json!(name);
    fs::write(home.join(WORKSPACES_FILE), list.to_string()).unwrap();
    let file = || fs::read_to_string(home.join(WORKSPACES_FILE)).unwrap();
    let in_file = |text: &str| serde_json::to_string(text).unwrap();
    let (window, root, _) = open_tall(cx, &home);
    assert_eq!(open_id(cx, &root), WorkspaceId::local());

    // The Rename form saved as it opened: the name stays, byte for byte.
    rename(cx, window, &far());
    click(cx, window, SAVE_ID);
    assert!(!drawn(cx, window, FORM_ID), "saved");
    assert!(file().contains(&in_file(&name)), "{}", file());
    assert_eq!(
        read_json(&home.join(WORKSPACES_FILE))["workspaces"][2]["name"],
        name.as_str()
    );

    // The runtime's Edit form saved with its HTTPS port changed and its
    // name as it opened: the port is saved, the name stays, byte for byte.
    edit(cx, window, &far());
    fill(cx, window, HTTPS_PORT_INPUT_ID, "8443");
    click(cx, window, SAVE_ID);
    assert!(!drawn(cx, window, FORM_ID), "saved");
    let json = read_json(&home.join(WORKSPACES_FILE));
    assert_eq!(json["workspaces"][2]["runtime"]["https_port"], 8443);
    assert_eq!(
        json["workspaces"][2]["runtime"]["name"],
        runtime_name.as_str()
    );
    assert!(file().contains(&in_file(&runtime_name)), "{}", file());
    assert_eq!(json["workspaces"][2]["name"], name.as_str());

    // A name changed in the form is the one saved.
    edit(cx, window, &far());
    fill(cx, window, RUNTIME_NAME_INPUT_ID, "gpu box");
    click(cx, window, SAVE_ID);
    rename(cx, window, &far());
    fill(cx, window, NAME_INPUT_ID, "build box");
    click(cx, window, SAVE_ID);
    let json = read_json(&home.join(WORKSPACES_FILE));
    assert_eq!(
        (
            &json["workspaces"][2]["name"],
            &json["workspaces"][2]["runtime"]["name"]
        ),
        (&json!("build box"), &json!("gpu box"))
    );
}

#[gpui_kit::test]
fn editing_a_runtime_changes_its_name_and_how_it_is_reached(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    write_list_with_far(&home, far_runtime(), Value::Null);
    let (window, root, asked) = open_tall(cx, &home);

    edit(cx, window, &far());
    assert_eq!(label(cx, window, FORM_TITLE_ID), "Edit dev@build.example");
    assert_eq!(
        label(cx, window, WHERE_ID),
        "Runtime: Another machine, over SSH"
    );
    // Its name is empty, its default in grey.
    assert_eq!(
        field(cx, window, RUNTIME_NAME_INPUT_ID),
        (String::new(), Some("dev@build.example".to_owned()))
    );
    assert!(has_focus(cx, window, RUNTIME_NAME_INPUT_ID));
    assert!(
        !drawn(cx, window, NAME_INPUT_ID),
        "not the Workspace's name"
    );
    // The default follows the SSH destination as it is typed; while that
    // is blank there is none.
    fill(cx, window, DESTINATION_INPUT_ID, "dev@gpu.example");
    assert_eq!(
        field(cx, window, RUNTIME_NAME_INPUT_ID).1.as_deref(),
        Some("dev@gpu.example")
    );
    click(cx, window, DESTINATION_INPUT_ID);
    press(cx, window, "cmd-a");
    press(cx, window, "backspace");
    assert_eq!(field(cx, window, DESTINATION_INPUT_ID).0, "");
    assert_eq!(field(cx, window, RUNTIME_NAME_INPUT_ID).1, None);
    fill(cx, window, DESTINATION_INPUT_ID, "dev@build.example");
    assert_eq!(
        field(cx, window, RUNTIME_NAME_INPUT_ID).1.as_deref(),
        Some("dev@build.example")
    );

    fill(cx, window, RUNTIME_NAME_INPUT_ID, "gpu box");
    fill(cx, window, HTTPS_PORT_INPUT_ID, "8443");
    click(cx, window, SAVE_ID);

    let mut expected = far_runtime();
    expected["name"] = json!("gpu box");
    expected["https_port"] = json!(8443);
    let json = read_json(&home.join(WORKSPACES_FILE));
    assert_eq!(
        json["workspaces"][2],
        json!({"id": FAR, "name": "build box", "runtime": expected})
    );
    assert_eq!(json["workspaces"][1]["name"], "Studio");
    assert!(!drawn(cx, window, FORM_ID));
    assert_eq!(
        row_texts(cx, window, &far()),
        ["build box", "Open", "Runtime: gpu box · dev@build.example"]
    );
    assert_eq!(open_id(cx, &root), WorkspaceId::local(), "nothing opened");
    assert_eq!(asked.borrow().len(), 1, "no shell was built");

    // Opened again, the form starts with the name it has now, and a blank
    // name takes it away.
    edit(cx, window, &far());
    assert_eq!(label(cx, window, FORM_TITLE_ID), "Edit gpu box");
    assert_eq!(
        field(cx, window, RUNTIME_NAME_INPUT_ID),
        ("gpu box".to_owned(), Some("dev@build.example".to_owned()))
    );
    fill(cx, window, RUNTIME_NAME_INPUT_ID, "  ");
    click(cx, window, SAVE_ID);
    expected.as_object_mut().unwrap().remove("name");
    assert_eq!(
        read_json(&home.join(WORKSPACES_FILE))["workspaces"][2]["runtime"],
        expected
    );
    assert_eq!(
        row_texts(cx, window, &far()),
        ["build box", "Open", "Runtime: dev@build.example"]
    );
}

#[gpui_kit::test]
fn a_runtime_name_another_runtime_shows_is_refused_under_the_field(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    // build box, then "Laptop" on dev@gpu.example.
    write_list_with_far(&home, far_runtime(), Value::Null);
    let mut list = read_json(&home.join(WORKSPACES_FILE));
    let mut laptop = far_runtime();
    laptop["id"] = json!(BUILD_BOX_RUNTIME);
    laptop["name"] = json!("Laptop");
    laptop["destination"] = json!("dev@gpu.example");
    list["workspaces"][2]["more_runtimes"] = json!([laptop]);
    fs::write(home.join(WORKSPACES_FILE), list.to_string()).unwrap();
    let written = fs::read(home.join(WORKSPACES_FILE)).unwrap();
    let (window, root, _) = open_tall(cx, &home);
    let before = root.read_with(cx, |root, _| root.list().clone());

    edit(cx, window, &far());
    fill(cx, window, RUNTIME_NAME_INPUT_ID, "laptop");
    click(cx, window, SAVE_ID);

    let taken = "Another runtime of this Workspace is shown as Laptop. Give this one another name.";
    assert_eq!(label(cx, window, RUNTIME_NAME_ERROR_ID), taken);
    assert!(has_focus(cx, window, RUNTIME_NAME_INPUT_ID));
    assert_eq!(fs::read(home.join(WORKSPACES_FILE)).unwrap(), written);
    assert!(drawn(cx, window, FORM_ID), "the form stays");
    // The sentence goes once the name changes.
    type_text(cx, window, "s");
    assert!(!drawn(cx, window, RUNTIME_NAME_ERROR_ID));

    // The root checks it again.
    let (runtime, place) = root.read_with(cx, |root, _| {
        let first = root
            .list()
            .get(&far())
            .unwrap()
            .first_usable()
            .unwrap()
            .clone();
        (first.id, first.place)
    });
    let edited = root.update(cx, |root, cx| {
        root.edit_runtime(&far(), &runtime, Some("laptop".into()), place, cx)
    });
    assert_eq!(edited, Err(taken.to_owned()));
    assert_eq!(root.read_with(cx, |root, _| root.list().clone()), before);
    assert_eq!(fs::read(home.join(WORKSPACES_FILE)).unwrap(), written);
}

#[gpui_kit::test]
fn a_workspace_whose_first_runtime_cannot_be_used_can_be_renamed_and_never_opens(
    cx: &mut TestAppContext,
) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    // build box: an SSH destination this version refuses; Far away: a kind
    // it does not know.
    let mut bad = far_runtime();
    bad["destination"] = json!("-wrong");
    write_list_with_far(&home, bad.clone(), Value::Null);
    let mut list = read_json(&home.join(WORKSPACES_FILE));
    let newer_entry = json!({"id": NEWER, "name": "Far away",
        "runtime": {"kind": "orbital", "zone": 1}});
    list["workspaces"]
        .as_array_mut()
        .unwrap()
        .push(newer_entry.clone());
    fs::write(home.join(WORKSPACES_FILE), list.to_string()).unwrap();
    let newer = WorkspaceId::parse(NEWER).unwrap();
    let TwoOpened {
        window,
        root,
        folders,
        ..
    } = open_listed(cx, &home);
    activate(cx, window);

    // The card's menu lists neither.
    open_card_menu(cx, window);
    let lines = card_menu(cx, window);
    assert!(
        !lines
            .iter()
            .any(|line| line.contains("build box") || line.contains("Far away")),
        "{lines:?}"
    );
    press(cx, window, "escape");

    press(cx, window, "cmd-shift-o");
    for (id, name, line) in [
        (far(), "build box", UNREADABLE_TEXT),
        (newer.clone(), "Far away", NEWER_KIND_TEXT),
    ] {
        assert_eq!(row_texts(cx, window, &id), [name, line], "no Open");
        let key = row_keys_of(&root, cx, &home, &id).remove(0);
        assert!(drawn(cx, window, runtime_row_id(&id, &key)), "{name}: row");
        assert!(drawn(cx, window, runtime_menu_id(&id, &key)), "{name}");
        open_row_menu(cx, window, &id);
        assert_eq!(
            menu_lines(cx, window),
            ["Rename…", "Add runtime…", "Remove…"],
            "{name}"
        );
        press(cx, window, "escape");
    }

    // Renamed from the page: its runtime is written back exactly as read.
    rename(cx, window, &newer);
    press(cx, window, "cmd-a");
    type_text(cx, window, "Lab");
    click(cx, window, SAVE_ID);
    let keys =
        |value: &Value| -> Vec<String> { value.as_object().unwrap().keys().cloned().collect() };
    let json = read_json(&home.join(WORKSPACES_FILE));
    let mut renamed = newer_entry.clone();
    renamed["name"] = json!("Lab");
    assert_eq!(json["workspaces"][3], renamed);
    assert_eq!(keys(&json["workspaces"][3]), keys(&newer_entry));
    assert_eq!(json["workspaces"][3]["runtime"], newer_entry["runtime"]);
    assert_eq!(row_texts(cx, window, &newer), ["Lab", NEWER_KIND_TEXT]);
    // And by the root: the same for the one whose destination is refused.
    root.update(cx, |root, cx| {
        root.rename_workspace(&far(), "Lab box".into(), cx)
    })
    .unwrap();
    let json = read_json(&home.join(WORKSPACES_FILE));
    assert_eq!(json["workspaces"][2]["name"], "Lab box");
    assert_eq!(json["workspaces"][2]["runtime"], bad);
    assert_eq!(keys(&json["workspaces"][2]["runtime"]), keys(&bad));
    press(cx, window, "escape");

    // Neither opens: no shell is built, and local stays open.
    for id in [far(), newer] {
        open_workspace(cx, window, &root, &id);
        assert_eq!(open_id(cx, &root), WorkspaceId::local());
    }
    assert_eq!(*folders.borrow(), vec![home.clone()], "no shell was built");
}

#[gpui_kit::test]
fn a_runtime_never_changes_kind(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    write_list_with_far(&home, far_runtime(), Value::Null);
    let written = fs::read(home.join(WORKSPACES_FILE)).unwrap();
    let TwoOpened { root, .. } = open_listed(cx, &home);
    let before = root.read_with(cx, |root, _| root.list().clone());
    let never =
        Err("A runtime cannot be changed from this computer to another machine, or back.".into());

    let runtime = first_runtime(cx, &root, &studio());
    let edited = root.update(cx, |root, cx| {
        root.edit_runtime(
            &studio(),
            &runtime,
            None,
            Place::Ssh(SshRuntime::new(build_example())),
            cx,
        )
    });
    assert_eq!(edited, never);
    let runtime = first_runtime(cx, &root, &far());
    let edited = root.update(cx, |root, cx| {
        root.edit_runtime(&far(), &runtime, None, Place::ThisComputer, cx)
    });
    assert_eq!(edited, never);
    assert_eq!(root.read_with(cx, |root, _| root.list().clone()), before);
    assert_eq!(fs::read(home.join(WORKSPACES_FILE)).unwrap(), written);
}

#[gpui_kit::test]
fn a_form_whose_workspace_or_runtime_leaves_the_list_closes(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    // Studio: this computer, with an id of its own, then build box.
    let laptop = json!({"kind": "local", "id": LAPTOP_RUNTIME});
    write_list_with_runtimes(&home, laptop.clone(), json!([build_box_runtime()]));
    let written = fs::read(home.join(WORKSPACES_FILE)).unwrap();
    let TwoOpened { window, root, .. } = open_listed(cx, &home);
    activate(cx, window);
    let before = root.read_with(cx, |root, _| root.list().clone());
    press(cx, window, "cmd-shift-o");
    let page = root.read_with(cx, |root, _| root.page().clone());
    // Gives the page the cards of the list of `workspaces`, local first.
    let give = |cx: &mut TestAppContext, workspaces: Value| {
        let other = tempfile::tempdir().unwrap();
        let local = json!({"id": "local", "name": "Local", "runtime": {"kind": "local"}});
        let mut all = vec![local];
        all.extend(workspaces.as_array().unwrap().iter().cloned());
        let file = json!({"version": 1, "workspaces": all});
        fs::write(other.path().join(WORKSPACES_FILE), file.to_string()).unwrap();
        let list = WorkspacesStore::new(other.path()).load().list;
        let local = WorkspaceId::local();
        let rows = workspace_rows(&list, &local, &RuntimeId::of_workspace(&local), &home);
        page.update(cx, |page, cx| page.set_list(rows, "Local".into(), cx));
        frame(cx, window);
    };
    let studio_with = |first: &Value, more: Value| json!([{"id": STUDIO, "name": "Studio", "runtime": first, "more_runtimes": more}]);

    // The other runtimes change: the Edit form stays, with what was typed,
    // and checks its name against them as they are now. Laptop is the first
    // row, found by the id it has.
    click(cx, window, runtime_menu_id(&studio(), LAPTOP_RUNTIME));
    choose_in_menu(cx, window, EDIT_LABEL);
    assert!(drawn(cx, window, FORM_ID), "the form is open");
    type_text(cx, window, "laptop");
    let mut renamed = build_box_runtime();
    renamed["name"] = json!("Laptop");
    give(cx, studio_with(&laptop, json!([renamed])));
    assert_eq!(
        name_field(cx, window, RUNTIME_NAME_INPUT_ID),
        ("laptop".to_owned(), true)
    );
    click(cx, window, SAVE_ID);
    assert_eq!(
        label(cx, window, RUNTIME_NAME_ERROR_ID),
        "Another runtime of this Workspace is shown as Laptop. Give this one another name."
    );

    // The runtime it edits is listed and one this version can use, though no
    // longer the first (build box came first): every usable runtime carries
    // its runtime now, so the form stays, with what was typed. (It closed
    // when only the first runtime was one this version used.)
    give(
        cx,
        studio_with(&build_box_runtime(), json!([laptop.clone()])),
    );
    assert!(drawn(cx, window, FORM_ID), "the form stays");
    assert_eq!(
        name_field(cx, window, RUNTIME_NAME_INPUT_ID),
        ("laptop".to_owned(), true)
    );
    assert!(page_shown(cx, &root));

    // The runtime it edits is gone, Studio staying: the same. Here the
    // Edit form of build box, the first row now, found by its id.
    click(cx, window, runtime_menu_id(&studio(), BUILD_BOX_RUNTIME));
    choose_in_menu(cx, window, EDIT_LABEL);
    assert!(drawn(cx, window, FORM_ID), "the form is open");
    assert_eq!(label(cx, window, FORM_TITLE_ID), "Edit build box");
    give(cx, studio_with(&laptop, json!([])));
    assert!(!drawn(cx, window, FORM_ID), "the form closed");

    // Studio is gone: its Rename form closes.
    rename(cx, window, &studio());
    type_text(cx, window, " north");
    give(cx, json!([]));
    assert!(!drawn(cx, window, FORM_ID), "the form closed");
    assert!(page_shown(cx, &root));
    // The keys are with the page: Escape closes it.
    press(cx, window, "escape");
    assert!(!page_shown(cx, &root));

    // Nothing was saved, to them or to another.
    assert_eq!(root.read_with(cx, |root, _| root.list().clone()), before);
    assert_eq!(fs::read(home.join(WORKSPACES_FILE)).unwrap(), written);
}

// ---- Renaming the open Workspace and its runtime ------------------------------

#[gpui_kit::test]
fn the_open_workspace_can_be_renamed_and_shows_it_at_once(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    write_list(&home, json!(STUDIO));
    let TwoOpened {
        window,
        root,
        folders,
        ..
    } = open_listed(cx, &home);
    activate(cx, window);
    assert_eq!(open_id(cx, &root), studio());
    // The app writes the list once in its own way, changing nothing.
    root.update(cx, |root, cx| {
        root.rename_workspace(&WorkspaceId::local(), "Local".into(), cx)
    })
    .unwrap();
    let before = fs::read_to_string(home.join(WORKSPACES_FILE)).unwrap();
    assert_eq!(before.matches(r#""name": "Studio""#).count(), 1);
    let (shell, state) = (current_shell(cx, &root), shell_state(cx, &root));
    let built = folders.borrow().len();
    assert_eq!(card_label(cx, window), "Workspace Studio, connected");

    press(cx, window, "cmd-shift-o");
    rename(cx, window, &studio());
    assert_eq!(label(cx, window, FORM_TITLE_ID), "Rename Studio");
    press(cx, window, "cmd-a");
    type_text(cx, window, "Lab");
    click(cx, window, SAVE_ID);

    // The name, and not one other byte.
    assert_eq!(
        fs::read_to_string(home.join(WORKSPACES_FILE)).unwrap(),
        before.replace(r#""name": "Studio""#, r#""name": "Lab""#)
    );
    // The page: its row and its way back.
    assert!(!drawn(cx, window, FORM_ID));
    assert_eq!(
        row_texts(cx, window, &studio()),
        ["Lab", "Back to it", "Runtime: This computer"]
    );
    assert_eq!(label(cx, window, BACK_ID), "Back to Lab");
    // The card, on the next frame: its name, drawn and said.
    assert_eq!(texts_in(cx, window, CARD_ID), ["Lab"]);
    assert_eq!(card_label(cx, window), "Workspace Lab, connected");
    press(cx, window, "escape");
    assert!(!page_shown(cx, &root));
    assert_eq!(
        card_tooltip(cx, window, "Lab"),
        ["Lab\nRuntime: This computer"]
    );
    open_card_menu(cx, window);
    assert_eq!(
        card_menu(cx, window),
        ["Local", "✓ Lab", "---", "New Workspace…", "Workspaces…"]
    );
    press(cx, window, "escape");
    // The compact card: its initial and its name.
    state.update(cx, |state, cx| {
        state.set_left_pane_mode(LeftPaneMode::Compact, cx)
    });
    frame(cx, window);
    assert_eq!(texts_in(cx, window, CARD_ID), ["L"]);
    assert_eq!(
        card_label(cx, window),
        "Workspace Lab, Runtime: This computer, connected"
    );

    // Nothing else of the shell changed: no shell was built, and the one
    // shown keeps its state, which names the Workspace anew.
    assert_eq!(folders.borrow().len(), built, "no shell was built");
    assert_eq!(current_shell(cx, &root), shell);
    assert_eq!(shell_state(cx, &root), state);
    assert_eq!(workspace_name(cx, &root), "Lab");
    assert_eq!(open_id(cx, &root), studio());
}

#[gpui_kit::test]
fn a_rename_of_the_open_workspace_that_cannot_be_saved_shows_the_old_name(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    write_list(&home, json!(STUDIO));
    let TwoOpened { window, root, .. } = open_listed(cx, &home);
    activate(cx, window);
    assert_eq!(open_id(cx, &root), studio());
    let before = root.read_with(cx, |root, _| root.list().clone());
    // After the root opened: the save's rename fails.
    block_the_list(&home);
    press(cx, window, "cmd-shift-o");
    // A rename of the Workspace, then of its runtime: each is taken back,
    // in the list, on the page and on the card.
    for (open, field, typed) in [
        (rename as OpenForm, NAME_INPUT_ID, "Lab"),
        (edit, RUNTIME_NAME_INPUT_ID, "Laptop"),
    ] {
        open(cx, window, &studio());
        fill(cx, window, field, typed);
        click(cx, window, SAVE_ID);

        let said = label(cx, window, FORM_ERROR_ID);
        assert!(
            said.starts_with("Could not save the list of Workspaces: "),
            "{said}"
        );
        assert_eq!(root.read_with(cx, |root, _| root.list().clone()), before);
        assert_eq!(
            row_texts(cx, window, &studio()),
            ["Studio", "Back to it", "Runtime: This computer"]
        );
        assert_eq!(label(cx, window, BACK_ID), "Back to Studio");
        assert_eq!(texts_in(cx, window, CARD_ID), ["Studio"]);
        assert_eq!(
            texts_in(cx, window, CARD_RUNTIME_ID),
            ["Runtime: This computer"]
        );
        assert_eq!(card_label(cx, window), "Workspace Studio, connected");
        assert_eq!(workspace_name(cx, &root), "Studio");
        // The form stays, with what was typed.
        assert_eq!(name_field(cx, window, field).0, typed);
        click(cx, window, CANCEL_FORM_ID);
    }
    assert!(home.join(WORKSPACES_FILE).join("kept").is_file());
}

/// build box, whose runtime is dev@build.example, unnamed, open in a
/// 1200x1600 test window, the active one, its shell reconnecting after its
/// link failed on `failure`. Offline shells, which record the folders they
/// were asked for.
fn open_far_failing(
    cx: &mut TestAppContext,
    home: &Path,
    failure: LinkFailure,
) -> (WindowHandle<Root>, Entity<AppRoot>, Asked<PathBuf>) {
    write_list_with_far(home, far_runtime(), json!(FAR));
    let (mut offline, folders) = offline_shells(home, |_| vec![]);
    let shells: ShellFactory = Box::new(move |workspace, runtime, folder| {
        let failure = failure.clone();
        ShellOptions {
            link_failure: Some(Rc::new(move || Some(failure.clone()))),
            ..offline(workspace, runtime, folder)
        }
    });
    let (tab_host, _, _) = recording_engine();
    let (window, root) = open_root_sized(
        cx,
        AppRootOptions {
            app_home: home.to_owned(),
            tab_host: Some(tab_host),
            shells,
            list_read_only: false,
            remote: no_remote(home),
        },
        (1200., 1600.),
    );
    frame(cx, window);
    activate(cx, window);
    shell_state(cx, &root).update(cx, |state, cx| {
        state.dispatch(Action::ConnectionChanged(Connection::Reconnecting), cx)
    });
    frame(cx, window);
    (window, root, folders)
}

#[gpui_kit::test]
fn a_runtime_renamed_while_its_link_fails_shows_its_new_name_where_it_is_a_label(
    cx: &mut TestAppContext,
) {
    let not_installed = "SmithAgents is not installed on dev@build.example.";
    let reconnecting = "Reconnecting to the daemon on dev@build.example…";
    // The link reconnects after a failure (a warning), or has stopped on
    // one (an error, the design's own case): the banner, the status bar and
    // the popover's connection lines, and the card's state.
    for (failure, banner, status, connection, said) in [
        (
            LinkFailure::Other {
                message: "no answer".into(),
                kind: LinkErrorKind::Unreachable,
            },
            format!("{reconnecting}\nno answer"),
            format!("{reconnecting}: no answer"),
            ["Reconnecting…", "no answer"],
            "connecting",
        ),
        (
            LinkFailure::Stopped {
                message: not_installed.into(),
                kind: LinkErrorKind::NotInstalled,
            },
            not_installed.to_owned(),
            not_installed.to_owned(),
            ["Not connected", not_installed],
            "not connected",
        ),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().to_owned();
        let (window, root, folders) = open_far_failing(cx, &home, failure);
        assert_eq!(open_id(cx, &root), far());
        assert_eq!(
            (banner_text(cx, window), status_text(cx, window)),
            (banner.clone(), status.clone())
        );
        assert_eq!(
            label(cx, window, CARD_RUNTIME_ID),
            format!("Runtime: dev@build.example, {said}")
        );
        // The app writes the list once in its own way, changing nothing.
        root.update(cx, |root, cx| {
            root.rename_workspace(&studio(), "Studio".into(), cx)
        })
        .unwrap();
        let before = fs::read_to_string(home.join(WORKSPACES_FILE)).unwrap();
        let address = "\"https_address\": \"build.example\"\n";
        assert_eq!(before.matches(address).count(), 1);
        let (shell, state) = (current_shell(cx, &root), shell_state(cx, &root));
        let built = folders.borrow().len();

        press(cx, window, "cmd-shift-o");
        edit(cx, window, &far());
        assert_eq!(label(cx, window, FORM_TITLE_ID), "Edit dev@build.example");
        // How it is reached cannot change while its Workspace is open: the
        // SSH fields and the Connection choice are disabled, under the line
        // that says why, which assistive technology reads too.
        let reason = node(cx, window, SSH_FIELDS_REASON_ID);
        assert_eq!(
            (reason.role(), reason.value()),
            (Some(Role::Label), Some(SHOW_ANOTHER_FIRST))
        );
        assert!(top(cx, window, SSH_FIELDS_REASON_ID) < top(cx, window, DESTINATION_INPUT_ID));
        for id in [CONNECTION_HTTPS_ID, CONNECTION_FORWARD_ID] {
            assert_eq!(node(cx, window, id).disabled(), Some(true), "{id}");
        }
        // A click takes no focus there and types nothing there; the
        // choice stays.
        click(cx, window, DESTINATION_INPUT_ID);
        type_text(cx, window, "x");
        assert_eq!(
            field(cx, window, DESTINATION_INPUT_ID).0,
            "dev@build.example"
        );
        assert_eq!(
            name_field(cx, window, RUNTIME_NAME_INPUT_ID),
            ("x".to_owned(), true),
            "the focus stayed on the runtime's name"
        );
        click(cx, window, CONNECTION_FORWARD_ID);
        assert_eq!(chosen(cx, window, CONNECTION_ID), HTTPS_CHOICE);
        // Tab goes from the runtime's name to the buttons, and back: no
        // disabled field is a Tab stop.
        for stop in [CANCEL_FORM_ID, SAVE_ID] {
            press(cx, window, "tab");
            assert!(has_focus(cx, window, stop), "Tab to {stop}");
        }
        for stop in [CANCEL_FORM_ID, RUNTIME_NAME_INPUT_ID] {
            press(cx, window, "shift-tab");
            assert!(has_focus(cx, window, stop), "Shift-Tab to {stop}");
        }

        fill(cx, window, RUNTIME_NAME_INPUT_ID, "gpu box");
        click(cx, window, SAVE_ID);

        // The name, after the runtime's own keys, and not one other byte.
        assert_eq!(
            fs::read_to_string(home.join(WORKSPACES_FILE)).unwrap(),
            before.replace(
                address,
                "\"https_address\": \"build.example\",\n        \"name\": \"gpu box\"\n"
            )
        );
        // Where the name is a label, the new one at once: the page's row,
        // the card's line and its names, its tooltip, the popover's first
        // lines.
        assert!(!drawn(cx, window, FORM_ID));
        assert_eq!(
            row_texts(cx, window, &far()),
            [
                "build box",
                "Back to it",
                "Runtime: gpu box · dev@build.example"
            ]
        );
        assert_eq!(texts_in(cx, window, CARD_RUNTIME_ID), ["Runtime: gpu box"]);
        assert_eq!(
            label(cx, window, CARD_RUNTIME_ID),
            format!("Runtime: gpu box, {said}")
        );
        assert_eq!(
            card_label(cx, window),
            format!("Workspace build box, {said}")
        );
        press(cx, window, "escape");
        assert!(!page_shown(cx, &root));
        assert_eq!(
            card_tooltip(cx, window, "build box"),
            ["build box\nRuntime: gpu box"]
        );
        let mut popover = vec!["Runtime: gpu box", "dev@build.example"];
        popover.extend(connection);
        assert_eq!(rested_popover(cx, window, CARD_RUNTIME_ID), popover);
        // Every sentence about the connection keeps the name its link was
        // started with: the banner, the status bar, the failure.
        assert_eq!(
            (banner_text(cx, window), status_text(cx, window)),
            (banner, status)
        );
        assert_eq!(
            state.read_with(cx, |state, _| state.runtime_name().to_owned()),
            "dev@build.example"
        );
        // No new shell, and no link restarted.
        assert_eq!(folders.borrow().len(), built, "no shell was built");
        assert_eq!(current_shell(cx, &root), shell);
        assert_eq!(shell_state(cx, &root), state);
        // The compact card's name says the runtime's new name too.
        state.update(cx, |state, cx| {
            state.set_left_pane_mode(LeftPaneMode::Compact, cx)
        });
        frame(cx, window);
        assert_eq!(
            card_label(cx, window),
            format!("Workspace build box, Runtime: gpu box, {said}")
        );
    }
}

#[gpui_kit::test]
fn the_open_workspaces_runtime_keeps_how_it_is_reached(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    write_list_with_far(&home, far_runtime(), json!(FAR));
    let TwoOpened { window, root, .. } = open_listed(cx, &home);
    activate(cx, window);
    assert_eq!(open_id(cx, &root), far());
    // Connected over the port-forward, its daemon started without HTTPS:
    // the reason names the runtime as the link was started with it.
    shell_state(cx, &root).update(cx, |state, cx| {
        state.dispatch(
            Action::DataPathChanged(Some(PathInUse::PortForward(ForwardReason::NoHttps))),
            cx,
        )
    });
    frame(cx, window);
    let no_https = "The daemon on dev@build.example was started without HTTPS. It uses HTTPS \
                    after its next start.";
    let (version, connected) = (version_line(), "Connected through an SSH port-forward");
    assert_eq!(
        rested_popover(cx, window, CARD_RUNTIME_ID),
        [
            "Runtime: dev@build.example",
            connected,
            no_https,
            version.as_str(),
            NO_READINGS_TEXT
        ]
    );
    // The app writes the list once in its own way, changing nothing.
    root.update(cx, |root, cx| {
        root.rename_workspace(&studio(), "Studio".into(), cx)
    })
    .unwrap();
    let written = fs::read_to_string(home.join(WORKSPACES_FILE)).unwrap();
    let before = root.read_with(cx, |root, _| root.list().clone());
    let (runtime, place) = root.read_with(cx, |root, _| {
        let first = root
            .list()
            .get(&far())
            .unwrap()
            .first_usable()
            .unwrap()
            .clone();
        (first.id, first.place)
    });
    let Place::Ssh(ssh) = place.clone() else {
        panic!("build box's runtime is another machine: {place:?}");
    };

    // Any other place, whatever a form sends, is refused, and nothing
    // changes: another port, machine, folder, connection, listen address or
    // address this computer connects to, a value the file would not read
    // back, or this computer.
    for other in [
        SshRuntime {
            https_port: 8443,
            ..ssh.clone()
        },
        SshRuntime {
            destination: Destination::parse("dev@gpu.example").unwrap(),
            ..ssh.clone()
        },
        SshRuntime {
            port: None,
            ..ssh.clone()
        },
        SshRuntime {
            home: RemoteHome::parse("/path/to/smithagents").unwrap(),
            ..ssh.clone()
        },
        SshRuntime {
            data_path: DataPathChoice::PortForward,
            ..ssh.clone()
        },
        SshRuntime {
            https_listen: "127.0.0.1".parse().unwrap(),
            ..ssh.clone()
        },
        SshRuntime {
            https_address: None,
            ..ssh.clone()
        },
        SshRuntime {
            https_port: 0,
            ..ssh.clone()
        },
    ]
    .map(Place::Ssh)
    .into_iter()
    .chain([Place::ThisComputer])
    {
        let edited = root.update(cx, |root, cx| {
            root.edit_runtime(&far(), &runtime, Some("gpu box".into()), other.clone(), cx)
        });
        assert_eq!(edited, Err(SHOW_ANOTHER_FIRST.to_owned()), "{other:?}");
        assert_eq!(root.read_with(cx, |root, _| root.list().clone()), before);
        assert_eq!(
            fs::read_to_string(home.join(WORKSPACES_FILE)).unwrap(),
            written
        );
    }

    // The same place: only the name changes.
    let edited = root.update(cx, |root, cx| {
        root.edit_runtime(&far(), &runtime, Some("gpu box".into()), place, cx)
    });
    assert_eq!(edited, Ok(()));
    let address = "\"https_address\": \"build.example\"\n";
    assert_eq!(written.matches(address).count(), 1);
    assert_eq!(
        fs::read_to_string(home.join(WORKSPACES_FILE)).unwrap(),
        written.replace(
            address,
            "\"https_address\": \"build.example\",\n        \"name\": \"gpu box\"\n"
        )
    );
    // The popover's first lines say the new name; the reason, a sentence,
    // still names the runtime as the link was started with it.
    assert_eq!(
        rested_popover(cx, window, CARD_RUNTIME_ID),
        [
            "Runtime: gpu box",
            "dev@build.example",
            connected,
            no_https,
            version.as_str(),
            NO_READINGS_TEXT
        ]
    );

    // Remove… on the open Workspace is still refused.
    let saved = fs::read(home.join(WORKSPACES_FILE)).unwrap();
    assert_eq!(
        root.update(cx, |root, cx| root.remove_workspace(&far(), cx)),
        Err(OPEN_ANOTHER_FIRST.to_owned())
    );
    assert_eq!(listed_names(cx, &root), ["Local", "Studio", "build box"]);
    assert_eq!(fs::read(home.join(WORKSPACES_FILE)).unwrap(), saved);
}

#[gpui_kit::test]
fn the_ssh_fields_say_why_they_are_disabled_only_on_the_open_workspace(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    write_list_with_far(&home, far_runtime(), Value::Null);
    let (window, root, _) = open_tall(cx, &home);
    // Whether the element `id` is drawn inside the SSH fields' group.
    let in_group = |cx: &mut TestAppContext, id: &'static str| {
        let group = node(cx, window, SSH_FIELDS_ID);
        node(cx, window, id).path().starts_with(group.path())
    };

    // build box is not open: its SSH fields are a group named as the
    // choice above it that says nothing more, under no line.
    edit(cx, window, &far());
    let group = node(cx, window, SSH_FIELDS_ID);
    assert_eq!(
        (group.role(), group.label(), group.description()),
        (Some(Role::Group), Some(ANOTHER_MACHINE), None)
    );
    assert!(!drawn(cx, window, SSH_FIELDS_REASON_ID));
    assert!(in_group(cx, DESTINATION_INPUT_ID));
    click(cx, window, CANCEL_FORM_ID);
    press(cx, window, "escape");
    assert!(!page_shown(cx, &root));

    // Open: entering the group says why its fields are disabled, as the
    // line over them does.
    open_workspace(cx, window, &root, &far());
    press(cx, window, "cmd-shift-o");
    edit(cx, window, &far());
    let group = node(cx, window, SSH_FIELDS_ID);
    assert_eq!(
        (group.role(), group.label(), group.description()),
        (
            Some(Role::Group),
            Some(ANOTHER_MACHINE),
            Some(SHOW_ANOTHER_FIRST)
        )
    );
    for id in [SSH_FIELDS_REASON_ID, DESTINATION_INPUT_ID, ADDRESS_INPUT_ID] {
        assert!(in_group(cx, id), "{id} in the group");
    }
}

// ---- A runtime's isolation, kept by the form and sent at its first connect

#[gpui_kit::test]
fn the_form_keeps_container_with_the_new_runtime(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    let TwoOpened { window, root, .. } = open_form(cx, &home);
    assert_eq!(
        chosen(cx, window, FORM_ISOLATION_ID),
        "Worktree",
        "Worktree first"
    );
    click(cx, window, WHERE_SSH_ID);
    assert!(
        drawn(cx, window, form_isolation_id(Isolation::Container)),
        "for another machine too"
    );
    click(cx, window, WHERE_LOCAL_ID);
    click(cx, window, form_isolation_id(Isolation::Container));
    assert_eq!(chosen(cx, window, FORM_ISOLATION_ID), "Container");
    click(cx, window, NAME_INPUT_ID);
    type_text(cx, window, "Studio");
    click(cx, window, CREATE_ID);
    let id = open_id(cx, &root);
    assert_eq!(
        read_json(&home.join(WORKSPACES_FILE))["workspaces"][1],
        json!({"id": id.as_str(), "name": "Studio",
            "runtime": {"kind": "local", "isolation": "container"}})
    );

    // The first choice, Worktree, keeps nothing.
    press(cx, window, "cmd-shift-o");
    click(cx, window, NEW_WORKSPACE_ID);
    type_text(cx, window, "Annex");
    click(cx, window, CREATE_ID);
    assert_eq!(
        read_json(&home.join(WORKSPACES_FILE))["workspaces"][2]["runtime"],
        json!({"kind": "local"})
    );
}

/// The list local, then Studio, `last_opened` Studio, each runtime object
/// holding `"isolation"` when it is given.
fn write_list_keeping(home: &Path, local: Option<&str>, studio: Option<&str>) {
    let runtime = |kept: Option<&str>| match kept {
        Some(kept) => json!({"kind": "local", "isolation": kept}),
        None => json!({"kind": "local"}),
    };
    let list = json!({"version": 1, "last_opened": STUDIO,
        "workspaces": [{"id": "local", "name": "Local", "runtime": runtime(local)},
                       {"id": STUDIO, "name": "Studio", "runtime": runtime(studio)}]});
    fs::write(home.join(WORKSPACES_FILE), list.to_string())
        .unwrap_or_else(|e| panic!("the list was not written: {e}"));
}

/// Local, and Studio (`last_opened`): its first runtime is this computer and
/// its `more_runtimes` holds build box, each keeping Container.
fn write_two_runtimes_keeping(home: &Path) {
    let mut build_box = build_box_runtime();
    build_box["isolation"] = json!("container");
    let list = json!({"version": 1, "last_opened": STUDIO,
        "workspaces": [{"id": "local", "name": "Local", "runtime": {"kind": "local"}},
                       {"id": STUDIO, "name": "Studio",
                        "runtime": {"kind": "local", "isolation": "container"},
                        "more_runtimes": [build_box]}]});
    fs::write(home.join(WORKSPACES_FILE), list.to_string())
        .unwrap_or_else(|e| panic!("the list was not written: {e}"));
}

fn build_box() -> RuntimeId {
    RuntimeId::parse(BUILD_BOX_RUNTIME)
        .unwrap_or_else(|| panic!("BUILD_BOX_RUNTIME is a runtime id"))
}

/// Shells whose model holds `stored` as the agent defaults and is not
/// connected, their intent commands sent to `fake`.
fn isolation_shells(home: &Path, stored: &AgentDefaults, fake: &Rc<FakeIntents>) -> ShellFactory {
    let (mut offline, _) = offline_shells(home, |_| vec![]);
    let (stored, fake) = (stored.clone(), fake.clone());
    Box::new(move |workspace, runtime, folder| {
        let mut model = ShellModel::new();
        model.apply(Action::AgentDefaultsLoaded(stored.clone()));
        ShellOptions {
            model,
            intent_commands: Some(fake.clone()),
            ..offline(workspace, runtime, folder)
        }
    })
}

/// [`isolation_shells`] whose model has read no defaults yet, as a real shell's
/// has before its link has sent them.
fn unseeded_isolation_shells(home: &Path, fake: &Rc<FakeIntents>) -> ShellFactory {
    let (mut offline, _) = offline_shells(home, |_| vec![]);
    let fake = fake.clone();
    Box::new(move |workspace, runtime, folder| ShellOptions {
        model: ShellModel::new(),
        intent_commands: Some(fake.clone()),
        ..offline(workspace, runtime, folder)
    })
}

/// A root over `shells` on a recording engine, `list_read_only` as `run`
/// passes it.
fn open_root_with(
    cx: &mut TestAppContext,
    home: &Path,
    shells: ShellFactory,
    list_read_only: bool,
) -> (WindowHandle<Root>, Entity<AppRoot>) {
    let (tab_host, _, _) = recording_engine();
    let (window, root) = open_root(
        cx,
        AppRootOptions {
            app_home: home.to_owned(),
            tab_host: Some(tab_host),
            shells,
            list_read_only,
            remote: no_remote(home),
        },
    );
    frame(cx, window);
    (window, root)
}

/// The shown shell's connection becomes `to`.
fn connection(cx: &mut TestAppContext, root: &Entity<AppRoot>, to: Connection) {
    shell_state(cx, root).update(cx, |state, cx| {
        state.dispatch(Action::ConnectionChanged(to), cx)
    });
    cx.run_until_parked();
}

fn show(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    root: &Entity<AppRoot>,
    runtime: &RuntimeId,
) {
    cx.update_window(window.into(), |_, window, cx| {
        root.update(cx, |root, cx| root.show_runtime(runtime, window, cx))
    })
    .unwrap_or_else(|e| panic!("the window is gone: {e}"));
    cx.run_until_parked();
    frame(cx, window);
}

fn stored() -> AgentDefaults {
    let mut stored = AgentDefaults {
        queue_limit: Some(2),
        ..AgentDefaults::default()
    };
    stored.isolation.container.memory_mb = 8192;
    stored
}

#[gpui_kit::test]
fn the_runtime_s_isolation_is_sent_once_at_its_first_connect(cx: &mut TestAppContext) {
    let home = tempfile::tempdir().unwrap();
    write_list_keeping(home.path(), None, Some("container"));
    let fake = Rc::new(FakeIntents::default());
    fake.queue(Ok(intent("fix-zoom", IntentState::Draft, Phase::Review))); // any Ok: saved
    let (_window, root) = open_root_with(
        cx,
        home.path(),
        isolation_shells(home.path(), &stored(), &fake),
        false,
    );
    connection(cx, &root, Connection::Connected);
    let sent = isolation_push(Some(Isolation::Container), Some(&stored()))
        .unwrap_or_else(|| panic!("a push for Container"));
    assert_eq!(*fake.calls.borrow(), [IntentCall::SetDefaults(sent)]);
    let saved = read_json(&home.path().join(WORKSPACES_FILE));
    assert!(!saved.to_string().contains("isolation"), "{saved}");
    connection(cx, &root, Connection::Reconnecting);
    connection(cx, &root, Connection::Connected);
    assert_eq!(fake.calls.borrow().len(), 1, "sent once");
}

/// A real connect: the link sends the stored defaults and then `Connected`,
/// in one batch, to a shell that has read nothing yet. The push still finds
/// the defaults.
#[gpui_kit::test]
fn the_first_connect_push_finds_the_defaults_the_link_sends_just_before(cx: &mut TestAppContext) {
    let home = tempfile::tempdir().unwrap();
    write_list_keeping(home.path(), None, Some("container"));
    let fake = Rc::new(FakeIntents::default());
    fake.queue(Ok(intent("fix-zoom", IntentState::Draft, Phase::Review)));
    let (_window, root) = open_root_with(
        cx,
        home.path(),
        unseeded_isolation_shells(home.path(), &fake),
        false,
    );
    shell_state(cx, &root).update(cx, |state, cx| {
        state.dispatch_all(
            vec![
                Action::AgentDefaultsLoaded(stored()),
                Action::ConnectionChanged(Connection::Connected),
            ],
            cx,
        )
    });
    cx.run_until_parked();
    let sent = isolation_push(Some(Isolation::Container), Some(&stored()))
        .unwrap_or_else(|| panic!("a push for Container"));
    assert_eq!(*fake.calls.borrow(), [IntentCall::SetDefaults(sent)]);
}

#[gpui_kit::test]
fn a_failed_send_keeps_the_runtime_s_isolation(cx: &mut TestAppContext) {
    let home = tempfile::tempdir().unwrap();
    write_list_keeping(home.path(), None, Some("container"));
    let fake = Rc::new(FakeIntents::default());
    fake.queue(Err(FakeIntents::api_error(503, "store_unavailable", "x")));
    fake.queue(Ok(intent("fix-zoom", IntentState::Draft, Phase::Review)));
    let (_window, root) = open_root_with(
        cx,
        home.path(),
        isolation_shells(home.path(), &stored(), &fake),
        false,
    );
    connection(cx, &root, Connection::Connected);
    assert_eq!(fake.calls.borrow().len(), 1);
    let kept = read_json(&home.path().join(WORKSPACES_FILE));
    assert!(
        kept.to_string().contains("\"isolation\":\"container\""),
        "{kept}"
    );
    connection(cx, &root, Connection::Reconnecting);
    connection(cx, &root, Connection::Connected);
    assert_eq!(
        fake.calls.borrow().len(),
        2,
        "sent again at the next connect"
    );
    let saved = read_json(&home.path().join(WORKSPACES_FILE));
    assert!(!saved.to_string().contains("isolation"), "{saved}");
}

#[gpui_kit::test]
fn a_runtime_with_no_isolation_sends_nothing(cx: &mut TestAppContext) {
    let home = tempfile::tempdir().unwrap();
    write_list_keeping(home.path(), None, None);
    let fake = Rc::new(FakeIntents::default());
    let (_window, root) = open_root_with(
        cx,
        home.path(),
        isolation_shells(home.path(), &stored(), &fake),
        false,
    );
    connection(cx, &root, Connection::Connected);
    assert!(fake.calls.borrow().is_empty());
}

/// An Isolation choice is made in Settings, but the list cannot be saved:
/// the key is gone from memory all the same, so the runtime's next connect
/// never pushes Container over the choice.
#[gpui_kit::test]
fn a_choice_whose_list_cannot_be_saved_is_not_undone_at_the_next_connect(cx: &mut TestAppContext) {
    let home = tempfile::tempdir().unwrap();
    write_list_keeping(home.path(), None, Some("container"));
    let fake = Rc::new(FakeIntents::default());
    let (_window, root) = open_root_with(
        cx,
        home.path(),
        isolation_shells(home.path(), &stored(), &fake),
        false,
    );
    let hook = root
        .read_with(cx, |root, cx| {
            root.shell()
                .read(cx)
                .services()
                .connection
                .read(cx)
                .isolation_chosen()
        })
        .unwrap_or_else(|| panic!("the root hands each shell its hook"));
    // The app home cannot be written.
    fs::set_permissions(home.path(), fs::Permissions::from_mode(0o500))
        .unwrap_or_else(|e| panic!("no mode: {e}"));
    cx.update(|cx| hook(cx));
    cx.run_until_parked();
    connection(cx, &root, Connection::Connected);
    fs::set_permissions(home.path(), fs::Permissions::from_mode(0o700))
        .unwrap_or_else(|e| panic!("no mode back: {e}"));
    assert!(
        fake.calls.borrow().is_empty(),
        "nothing is pushed over the choice"
    );
}

#[gpui_kit::test]
fn a_read_only_list_sends_nothing(cx: &mut TestAppContext) {
    let home = tempfile::tempdir().unwrap();
    write_list_keeping(home.path(), None, Some("container"));
    let fake = Rc::new(FakeIntents::default());
    let (_window, root) = open_root_with(
        cx,
        home.path(),
        isolation_shells(home.path(), &stored(), &fake),
        true,
    );
    connection(cx, &root, Connection::Connected);
    assert!(
        fake.calls.borrow().is_empty(),
        "another app process holds the list"
    );
}

/// Studio's two runtimes each keep Container. Build box's push gets no answer
/// (in flight); its Settings sends an Isolation choice (the shell calls its
/// hook at the send: `agent_defaults.rs` pins that call); the person goes
/// back to Laptop, within the same Workspace. Build box's key is gone and
/// Laptop's kept, whatever answer comes later (`Stopped` included), and
/// Laptop's own push is sent while build box's is in flight: the in-flight
/// mark is per runtime.
#[gpui_kit::test]
fn an_isolation_choice_sent_from_settings_forgets_only_its_own_runtime_s_key(
    cx: &mut TestAppContext,
) {
    let home = tempfile::tempdir().unwrap();
    write_two_runtimes_keeping(home.path());
    let fake = Rc::new(FakeIntents::default());
    let (window, root) = open_root_with(
        cx,
        home.path(),
        isolation_shells(home.path(), &stored(), &fake),
        false,
    );
    show(cx, window, &root, &build_box());
    connection(cx, &root, Connection::Connected);
    assert_eq!(fake.calls.borrow().len(), 1, "build box's push, in flight");
    let hook = root
        .read_with(cx, |root, cx| {
            root.shell()
                .read(cx)
                .services()
                .connection
                .read(cx)
                .isolation_chosen()
        })
        .unwrap_or_else(|| panic!("the root hands each shell its hook"));
    cx.update(|cx| hook(cx));
    cx.run_until_parked();
    show(cx, window, &root, &RuntimeId::of_workspace(&studio()));
    let saved = read_json(&home.path().join(WORKSPACES_FILE));
    assert!(
        saved["workspaces"][1]["more_runtimes"][0]
            .get("isolation")
            .is_none(),
        "build box's key, the choice's runtime, is forgotten: {saved}"
    );
    assert_eq!(
        saved["workspaces"][1]["runtime"]["isolation"], "container",
        "Laptop's, the runtime shown now, is kept: {saved}"
    );
    fake.queue(Ok(intent("fix-zoom", IntentState::Draft, Phase::Review)));
    connection(cx, &root, Connection::Connected);
    assert_eq!(
        fake.calls.borrow().len(),
        2,
        "Laptop's push is sent: the in-flight mark is per runtime"
    );
    fake.answer(Err(LinkError::Stopped)); // build box's push ends as a stopped link ends it
    cx.run_until_parked();
    let saved = read_json(&home.path().join(WORKSPACES_FILE));
    assert!(
        saved["workspaces"][1]["more_runtimes"][0]
            .get("isolation")
            .is_none(),
        "{saved}"
    );
    assert!(
        saved["workspaces"][1]["runtime"].get("isolation").is_none(),
        "Laptop's push was answered: {saved}"
    );
    let pushed = isolation_push(Some(Isolation::Container), Some(&stored()))
        .unwrap_or_else(|| panic!("a push"));
    assert_eq!(
        *fake.calls.borrow(),
        [
            IntentCall::SetDefaults(pushed.clone()),
            IntentCall::SetDefaults(pushed)
        ]
    );
}
