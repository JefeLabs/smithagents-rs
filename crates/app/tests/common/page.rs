//! Helpers for the headless tests of the start page and its operations on
//! another machine (`another_machine`): opening the root on a list the test
//! writes, with how it reaches another machine, and reading and working the
//! page as a person does, with the pointer, the keyboard or a screen reader.
//! Written after `app_root.rs`'s own helpers of the same names, which stay
//! where they are.

use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui_kit::base::Root;
use gpui_kit::component::WindowExt as _;
use gpui_kit::test::{TestEventExt as _, TestWindowExt as _};
use gpui_kit::{
    AppContext as _, ElementId, Entity, MouseButton, Role, TestAppContext, WindowHandle,
};
use serde_json::Value;
use smithagents_app::app_root::{AppRoot, AppRootOptions, RemoteOptions, ShellFactory};
use smithagents_app::shell::Shell;
use smithagents_app::shell_state::ShellState;
use smithagents_app::views::banner::BANNER_ID;
use smithagents_app::views::status_bar::STATUS_MESSAGE_ID;
use smithagents_app::views::workspaces::runtime_menu_id;
use smithagents_app::workspaces::{WorkspaceId, WORKSPACES_FILE};
use smithagents_center_host::RecordingHost;

use super::remote::READY_PATIENCE;
use super::root::{open_root_sized, recording_engine};

/// Writes `list` as `<home>/app-workspaces.json` (none when it is null),
/// then opens the root on `home` with `remote` and `shells`, in an active
/// 1200x2400 test window (the New form with its SSH fields and a check's
/// list, a panel and the cards all fit in it: a click needs its target
/// drawn), and draws a frame.
pub fn open_with(
    cx: &mut TestAppContext,
    home: &Path,
    list: Value,
    remote: RemoteOptions,
    shells: ShellFactory,
    list_read_only: bool,
) -> (WindowHandle<Root>, Entity<AppRoot>) {
    let (window, root, _) = open_with_host(cx, home, list, remote, shells, list_read_only);
    (window, root)
}

/// [`open_with`], and the recording engine the shells' tabs are opened on.
pub fn open_with_host(
    cx: &mut TestAppContext,
    home: &Path,
    list: Value,
    remote: RemoteOptions,
    shells: ShellFactory,
    list_read_only: bool,
) -> (
    WindowHandle<Root>,
    Entity<AppRoot>,
    Rc<RefCell<RecordingHost>>,
) {
    if !list.is_null() {
        std::fs::write(home.join(WORKSPACES_FILE), list.to_string()).unwrap();
    }
    let (tab_host, host, _) = recording_engine();
    let (window, root) = open_root_sized(
        cx,
        AppRootOptions {
            app_home: home.to_owned(),
            tab_host: Some(tab_host),
            shells,
            list_read_only,
            remote,
        },
        (1200., 2400.),
    );
    frame(cx, window);
    // Focus listeners hear only an active window's focus.
    cx.update_window(window.into(), |_, window, _| window.activate_window())
        .unwrap();
    cx.run_until_parked();
    frame(cx, window);
    (window, root, host)
}

/// Draws a frame.
pub fn frame(cx: &mut TestAppContext, window: WindowHandle<Root>) {
    cx.update_window(window.into(), |_, window, cx| window.render_frame(cx))
        .unwrap();
}

/// Clicks the element `id` on a fresh frame, then draws the next one.
pub fn click(cx: &mut TestAppContext, window: WindowHandle<Root>, id: impl Into<ElementId>) {
    let id = id.into();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click(id, cx);
    })
    .unwrap();
    cx.run_until_parked();
    frame(cx, window);
}

/// Presses `key` on a fresh frame, then draws the next one.
pub fn press(cx: &mut TestAppContext, window: WindowHandle<Root>, key: &str) {
    cx.update_window(window.into(), |_, window, cx| window.press(key, cx))
        .unwrap();
    cx.run_until_parked();
    frame(cx, window);
}

/// Clicks the field `id` and replaces what it holds with `text`.
pub fn fill(cx: &mut TestAppContext, window: WindowHandle<Root>, id: &'static str, text: &str) {
    click(cx, window, id);
    press(cx, window, "cmd-a");
    cx.update_window(window.into(), |_, window, cx| window.input(text, cx))
        .unwrap();
    frame(cx, window);
}

/// Types `text` into the field `id` in place of what it holds (clicking it
/// first, which gives it the focus); an empty `text` clears it.
pub fn type_into(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    id: &'static str,
    text: &str,
) {
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click(id, cx);
        window.press("cmd-a", cx);
        window.press("backspace", cx);
        if !text.is_empty() {
            window.input(text, cx);
        }
    })
    .unwrap_or_else(|e| panic!("no window: {e}"));
    cx.run_until_parked();
    frame(cx, window);
}

/// The text the field `id` holds, on a fresh frame.
pub fn value_of(cx: &mut TestAppContext, window: WindowHandle<Root>, id: &'static str) -> String {
    let mut value = String::new();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        value = window.find(id).value().unwrap_or_default().to_owned();
    })
    .unwrap_or_else(|e| panic!("no window: {e}"));
    value
}

/// What the element `id` reads on a fresh frame: a `Label`'s text (its
/// value), else its accessible name.
pub fn label(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    id: impl Into<ElementId>,
) -> String {
    let id = id.into();
    let mut text = String::new();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        let element = window.find(id);
        text = element
            .value()
            .or(element.label())
            .unwrap_or_default()
            .to_owned();
    })
    .unwrap();
    text
}

/// The accessible name of the element `id` on a fresh frame: what a screen
/// reader says of it.
pub fn name(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    id: impl Into<ElementId>,
) -> String {
    let id = id.into();
    let mut text = String::new();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        text = window.find(id).label().unwrap_or_default().to_owned();
    })
    .unwrap();
    text
}

/// Whether the element `id` is drawn, on a fresh frame.
pub fn drawn(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    id: impl Into<ElementId>,
) -> bool {
    let id = id.into();
    let mut found = false;
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        found = window.try_find(id).is_some();
    })
    .unwrap();
    found
}

/// Whether the element `id` says it is disabled, on a fresh frame.
pub fn disabled(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    id: impl Into<ElementId>,
) -> bool {
    let id = id.into();
    let mut off = false;
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        off = window.find(id).disabled() == Some(true);
    })
    .unwrap();
    off
}

/// Whether the element `id` has the focus, on a fresh frame.
pub fn has_focus(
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

/// What the open menu reads, top to bottom: its lines and its items. A
/// separator reads nothing and is left out.
pub fn menu_lines(cx: &mut TestAppContext, window: WindowHandle<Root>) -> Vec<String> {
    let mut lines = Vec::new();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        lines = window
            .within("popup-menu")
            .find_all_by_role(Role::MenuItem)
            .into_iter()
            .map(|item| item.value().or(item.label()).unwrap_or_default().to_owned())
            .filter(|line| !line.is_empty())
            .collect();
    })
    .unwrap();
    lines
}

/// Chooses the item `label` of the open menu: a click where it is drawn.
pub fn choose_in_menu(cx: &mut TestAppContext, window: WindowHandle<Root>, label: &str) {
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

/// Opens the menu of Workspace `id`'s first runtime, by its button on the
/// runtime's row (its key is the Workspace's id while it has that id).
pub fn open_runtime_menu(cx: &mut TestAppContext, window: WindowHandle<Root>, id: &WorkspaceId) {
    open_menu_of(cx, window, id, &id.to_string());
}

/// Opens the menu of the row `key` of Workspace `id`, by its button.
pub fn open_menu_of(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    id: &WorkspaceId,
    key: &str,
) {
    click(cx, window, runtime_menu_id(id, key));
}

/// Whether a dialog is open over the window, on a fresh frame.
pub fn dialog_open(cx: &mut TestAppContext, window: WindowHandle<Root>) -> bool {
    let mut open = false;
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        open = window.has_active_dialog(cx);
    })
    .unwrap();
    open
}

/// The Workspace the root has open.
pub fn open_id(cx: &mut TestAppContext, root: &Entity<AppRoot>) -> WorkspaceId {
    root.read_with(cx, |root, _| root.open_id().clone())
}

/// The open shell's state.
pub fn shell_state(cx: &mut TestAppContext, root: &Entity<AppRoot>) -> Entity<ShellState> {
    root.read_with(cx, |root, cx| root.shell().read(cx).state().clone())
}

/// The open shell.
pub fn current_shell(cx: &mut TestAppContext, root: &Entity<AppRoot>) -> Entity<Shell> {
    root.read_with(cx, |root, _| root.shell().clone())
}

/// The JSON file at `path`.
pub fn read_json(path: &Path) -> Value {
    let text =
        std::fs::read_to_string(path).unwrap_or_else(|e| panic!("cannot read the file: {e}"));
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("the file is not JSON: {e}"))
}

/// The status bar's message as the last frame drew it.
pub fn status_text(cx: &mut TestAppContext, window: WindowHandle<Root>) -> String {
    let mut text = String::new();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        text = window
            .find(STATUS_MESSAGE_ID)
            .label()
            .unwrap_or_default()
            .to_owned();
    })
    .unwrap_or_else(|e| panic!("the window is gone: {e}"));
    text
}

/// The banner's text as a new frame draws it; empty when there is none.
pub fn banner_text(cx: &mut TestAppContext, window: WindowHandle<Root>) -> String {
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

/// Runs what is ready until `done` says so, for a test whose runner or link
/// thread hands it results (it calls `allow_link_threads` first): within
/// `READY_PATIENCE`, else the test fails, naming `what`.
pub fn until(cx: &mut TestAppContext, what: &str, done: impl Fn(&mut TestAppContext) -> bool) {
    let deadline = Instant::now() + READY_PATIENCE;
    while !done(cx) {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        cx.run_until_parked();
        std::thread::sleep(Duration::from_millis(20));
    }
}
