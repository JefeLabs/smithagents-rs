//! Headless checks of `Clone to <runtime>…` on a repository's record: the button, the
//! dialog that asks for a folder of the runtime, a folder the app does not take, what the
//! clone sends and says while it runs, a refusal, a wait longer than the command timeout,
//! and a record whose address changed before the press.
//!
//! Every shell here is offline and connected, its host commands a [`FakeHosts`]; a wait is
//! the test executor's clock.
//!
//! Kit names are imported one by one: with `test-support` on, a glob import would bring in
//! GPUI's `test` attribute and shadow the built-in `#[test]`.

mod common;

use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use common::hosts::{git_repo, host_plugin_status, FakeHosts};
use common::steps::{click, dialog_open, frame, label_of, type_into, with_window};
use common::tools::item;
use common::ui::open_shell_options;
use gpui_kit::base::Root;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    Entity, InputEvent as _, Modifiers, MouseButton, MouseDownEvent, MouseUpEvent, Pixels, Point,
    TestAppContext, WindowHandle,
};
use serde_json::json;
use smithagents_app::hosts_vm::{
    CLONE_ADDRESS_IN_FOLDER_TEXT, CLONE_RECORD_CHANGED_TEXT, CLONE_WAIT,
};
use smithagents_app::model::{Action, Connection, ShellModel};
use smithagents_app::record_actions_vm::CLONE_FOLDER_HELP;
use smithagents_app::shell::ShellOptions;
use smithagents_app::shell_state::{SelectedRecord, ShellState};
use smithagents_app::view_models::ABSOLUTE_PATH_TEXT;
use smithagents_app::views::record_pane::{
    CLONE_CANCEL_ID, CLONE_CONFIRM_ID, CLONE_FOLDER_ID, CLONE_HELP_ID, CLONE_SAID_ID,
    CLONE_TITLE_ID, RECORD_NOTICE_ID,
};
use smithagents_core::agent::Repo;
use smithagents_core::ids::RepoId;
use smithagents_core::plugin::ResourceItem;

const TIMEOUT: Duration = Duration::from_secs(5);
const ALPHA: &str = "git.example.com/octo/alpha";
const ALPHA_URL: &str = "https://git.example.com/octo/alpha.git";

struct Opened {
    window: WindowHandle<Root>,
    state: Entity<ShellState>,
    fake: Rc<FakeHosts>,
}

fn repository_item(clone_url: &str) -> ResourceItem {
    item(
        ALPHA,
        ALPHA,
        json!({ "repository": ALPHA, "clone_url": clone_url }),
    )
}

/// An offline shell on the runtime `build box`, connected, whose hosts are known and hold
/// no repository, with `Host Plug`'s repository record `alpha` selected.
fn shown(cx: &mut TestAppContext, clone_url: &str) -> Opened {
    let fake = Rc::new(FakeHosts::default());
    fake.answer_hosts(Ok(vec![]));
    let mut model = ShellModel::new();
    model.apply(Action::ConnectionChanged(Connection::Connected));
    let (window, shell) = open_shell_options(
        cx,
        ShellOptions {
            model,
            host_commands: Some(fake.clone()),
            command_timeout: Some(TIMEOUT),
            workspace_is_remote: true,
            runtime_name: Some("build box".to_owned()),
            ..Default::default()
        },
        (1200., 800.),
    );
    let state = shell.read_with(cx, |shell, _| shell.state().clone());
    let status = host_plugin_status();
    let tools = status.tools.clone();
    state.update(cx, |state, cx| {
        state.dispatch(
            Action::PluginsLoaded {
                plugins: vec![status],
                tools,
            },
            cx,
        )
    });
    let record = SelectedRecord {
        tool_id: "hostplug:repos".into(),
        plugin_id: "hostplug".into(),
        resource: "repos".into(),
        item: repository_item(clone_url),
    };
    state.update(cx, |state, cx| state.select_record(record, cx));
    frame(cx, window);
    Opened {
        window,
        state,
        fake,
    }
}

fn cloned_repo() -> Repo {
    git_repo(RepoId::new(), "/path/to/alpha")
}

#[gpui_kit::test]
fn the_dialog_asks_for_a_folder_and_clones_the_record_s_address(cx: &mut TestAppContext) {
    let opened = shown(cx, ALPHA_URL);
    let w = opened.window;
    assert_eq!(
        label_of(cx, w, "record-clone").as_deref(),
        Some("Clone to build box…")
    );
    click(cx, w, "record-clone");
    assert!(dialog_open(cx, w));
    assert_eq!(
        label_of(cx, w, CLONE_TITLE_ID).as_deref(),
        Some("Clone git.example.com/octo/alpha")
    );
    // An empty box's value is "": its accessible name is read, not `label_of`'s value.
    let folder = with_window(cx, w, |window, _| {
        window.find(CLONE_FOLDER_ID).label().map(str::to_owned)
    });
    assert_eq!(folder.as_deref(), Some("Folder on build box"));
    assert_eq!(
        label_of(cx, w, CLONE_HELP_ID).as_deref(),
        Some(CLONE_FOLDER_HELP)
    );
    click(cx, w, CLONE_CANCEL_ID);
    assert!(!dialog_open(cx, w) && opened.fake.clones().is_empty());
    click(cx, w, "record-clone");
    type_into(cx, w, CLONE_FOLDER_ID, "/path/to/alpha");
    click(cx, w, CLONE_CONFIRM_ID);
    assert!(!dialog_open(cx, w));
    assert_eq!(
        opened.fake.clones(),
        [(PathBuf::from("/path/to/alpha"), ALPHA_URL.to_owned())]
    );
    assert_eq!(
        label_of(cx, w, "record-clone").as_deref(),
        Some("Cloning git.example.com/octo/alpha…")
    );
    opened.fake.release_clone(Ok(cloned_repo()));
    frame(cx, w);
    assert_eq!(
        label_of(cx, w, RECORD_NOTICE_ID).as_deref(),
        Some("Cloned git.example.com/octo/alpha into /path/to/alpha.")
    );
}

#[gpui_kit::test]
fn a_folder_the_app_does_not_take_is_said_in_the_dialog(cx: &mut TestAppContext) {
    let opened = shown(cx, ALPHA_URL);
    let w = opened.window;
    click(cx, w, "record-clone");
    type_into(cx, w, CLONE_FOLDER_ID, "relative/path");
    click(cx, w, CLONE_CONFIRM_ID);
    assert!(dialog_open(cx, w));
    assert_eq!(
        label_of(cx, w, CLONE_SAID_ID).as_deref(),
        Some(ABSOLUTE_PATH_TEXT)
    );
    assert!(opened.fake.clones().is_empty());
}

#[gpui_kit::test]
fn a_refused_clone_is_a_notification(cx: &mut TestAppContext) {
    let opened = shown(cx, ALPHA_URL);
    let w = opened.window;
    let sentence =
        "git.example.com refused the clone: it needs a sign-in that can read the repository.";
    opened
        .fake
        .answer_clone(Err(FakeHosts::api_error(502, "clone_refused", sentence)));
    click(cx, w, "record-clone");
    type_into(cx, w, CLONE_FOLDER_ID, "/path/to/alpha");
    click(cx, w, CLONE_CONFIRM_ID);
    assert_eq!(label_of(cx, w, RECORD_NOTICE_ID).as_deref(), Some(sentence));
}

#[gpui_kit::test]
fn the_record_s_clone_waits_longer_than_the_command_timeout(cx: &mut TestAppContext) {
    let opened = shown(cx, ALPHA_URL);
    let w = opened.window;
    click(cx, w, "record-clone");
    type_into(cx, w, CLONE_FOLDER_ID, "/path/to/alpha");
    click(cx, w, CLONE_CONFIRM_ID);
    cx.executor()
        .advance_clock(TIMEOUT + Duration::from_secs(1));
    frame(cx, w);
    assert_eq!(
        label_of(cx, w, RECORD_NOTICE_ID),
        None,
        "still waiting after the command timeout"
    );
    // To the end of the clone's wait and no further: a notification that stays on screen while
    // the clock runs on goes away by itself.
    cx.executor()
        .advance_clock(CLONE_WAIT - TIMEOUT - Duration::from_secs(1));
    frame(cx, w);
    assert!(label_of(cx, w, RECORD_NOTICE_ID)
        .is_some_and(|said| said.starts_with("The daemon did not answer")));
}

#[gpui_kit::test]
fn a_record_whose_clone_address_changed_before_the_press_is_not_cloned(cx: &mut TestAppContext) {
    let opened = shown(cx, ALPHA_URL);
    let w = opened.window;
    click(cx, w, "record-clone");
    type_into(cx, w, CLONE_FOLDER_ID, "/path/to/alpha");
    // A newer copy of the record names another repository's address before Clone is pressed.
    let mut newer = repository_item("https://git.example.com/octo/beta.git");
    newer.synced_at += chrono::TimeDelta::seconds(1);
    opened.state.update(cx, |state, cx| {
        state.refresh_selected("hostplug", "repos", &newer, cx)
    });
    click(cx, w, CLONE_CONFIRM_ID);
    assert!(
        opened.fake.clones().is_empty(),
        "the address is checked again at the send"
    );
    // It says so, under its folder box, and stays open until the person closes it.
    assert!(dialog_open(cx, w), "the dialog stays open");
    assert_eq!(
        label_of(cx, w, CLONE_SAID_ID).as_deref(),
        Some(CLONE_RECORD_CHANGED_TEXT)
    );
    click(cx, w, CLONE_CANCEL_ID);
    assert!(!dialog_open(cx, w));
}

#[test]
fn the_dialog_s_two_sentences_are_pinned() {
    assert_eq!(
        CLONE_RECORD_CHANGED_TEXT,
        "Nothing was cloned: this record no longer offers the same clone. Close this and try again once it does."
    );
    assert_eq!(
        CLONE_ADDRESS_IN_FOLDER_TEXT,
        "This box takes a folder on the runtime; the address comes from the record."
    );
}

#[gpui_kit::test]
fn an_address_typed_in_the_folder_box_is_answered_for_this_dialog(cx: &mut TestAppContext) {
    let opened = shown(cx, ALPHA_URL);
    let w = opened.window;
    click(cx, w, "record-clone");
    type_into(cx, w, CLONE_FOLDER_ID, ALPHA_URL);
    click(cx, w, CLONE_CONFIRM_ID);
    assert!(dialog_open(cx, w));
    assert_eq!(
        label_of(cx, w, CLONE_SAID_ID).as_deref(),
        Some(CLONE_ADDRESS_IN_FOLDER_TEXT)
    );
    assert!(opened.fake.clones().is_empty());
}

#[gpui_kit::test]
fn enter_in_the_folder_box_clones_nothing(cx: &mut TestAppContext) {
    let opened = shown(cx, ALPHA_URL);
    let w = opened.window;
    click(cx, w, "record-clone");
    click(cx, w, CLONE_FOLDER_ID);
    with_window(cx, w, |window, cx| window.press("enter", cx));
    frame(cx, w);
    assert!(dialog_open(cx, w), "Enter does not close the dialog");
    assert!(
        opened.fake.clones().is_empty(),
        "an empty folder is not cloned"
    );
    // Nor with a folder in the box: only a click on Clone sends.
    type_into(cx, w, CLONE_FOLDER_ID, "/path/to/alpha");
    with_window(cx, w, |window, cx| window.press("enter", cx));
    frame(cx, w);
    assert!(dialog_open(cx, w));
    assert!(opened.fake.clones().is_empty());
}

/// A left click at `at` on the frame as last drawn.
fn click_at(window: &mut gpui_kit::Window, at: Point<Pixels>, cx: &mut gpui_kit::App) {
    let modifiers = Modifiers::default();
    window.dispatch_event(
        MouseDownEvent {
            button: MouseButton::Left,
            position: at,
            modifiers,
            click_count: 1,
            first_mouse: false,
        }
        .to_platform_input(),
        cx,
    );
    window.dispatch_event(
        MouseUpEvent {
            button: MouseButton::Left,
            position: at,
            modifiers,
            click_count: 1,
        }
        .to_platform_input(),
        cx,
    );
}

#[gpui_kit::test]
fn a_click_outside_the_dialog_keeps_it(cx: &mut TestAppContext) {
    let opened = shown(cx, ALPHA_URL);
    let w = opened.window;
    click(cx, w, "record-clone");
    type_into(cx, w, CLONE_FOLDER_ID, "/path/to/alpha");
    // Well left of the dialog, which is centred in a window 1200 wide: on its backdrop.
    with_window(cx, w, |window, cx| {
        click_at(
            window,
            Point::new(Pixels::from(100.), Pixels::from(400.)),
            cx,
        );
    });
    frame(cx, w);
    assert!(dialog_open(cx, w), "a stray click does not close it");
    assert!(opened.fake.clones().is_empty());
    click(cx, w, CLONE_CONFIRM_ID);
    assert_eq!(
        opened.fake.clones(),
        [(PathBuf::from("/path/to/alpha"), ALPHA_URL.to_owned())],
        "what was typed is still there"
    );
}
