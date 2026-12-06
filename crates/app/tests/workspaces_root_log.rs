//! What the root logs while a Workspace is created, renamed, its runtime
//! edited and opened, through the page's forms: ids and fixed words, never
//! a name the owner typed, an SSH destination or a folder on that machine.
//! Headless (`#[gpui_kit::test]`): no real window, no daemon, no `ssh` (the
//! shells are offline). Every test passes a scratch app home; none touches
//! the real one.
//!
//! A test binary of its own, with one test, for the reason
//! `start_page_log.rs` gives: a log line a test of another binary reads
//! without a subscriber could be lost to this one.
//!
//! Kit names are imported one by one: with `test-support` on, a glob import
//! would bring in GPUI's `test` attribute and shadow the built-in `#[test]`.

mod common;

use std::fs;
use std::sync::{Arc, Mutex};

use common::root::{no_remote, offline_shells, open_root_sized, recording_engine};
use gpui_kit::base::Root;
use gpui_kit::test::{TestEventExt as _, TestWindowExt as _};
use gpui_kit::{AppContext as _, ElementId, Entity, MouseButton, TestAppContext, WindowHandle};
use serde_json::Value;
use smithagents_app::app_root::{AppRoot, AppRootOptions};
use smithagents_app::views::workspaces::{
    runtime_menu_id, workspace_menu_id, workspace_open_id, CREATE_ID, DAEMON_QUESTION_CANCEL_ID,
    DESTINATION_INPUT_ID, FORM_ID, HOME_INPUT_ID, NAME_INPUT_ID, NEW_WORKSPACE_ID,
    RUNTIME_NAME_INPUT_ID, SAVE_ID, WHERE_SSH_ID,
};
use smithagents_app::workspace_vm::{EDIT_LABEL, RENAME_LABEL};
use smithagents_app::workspaces::{WorkspaceId, WORKSPACES_FILE};

/// What the owner types, each with a word no log line has otherwise.
const NAME: &str = "Quokka Workspace";
const RUNTIME_NAME: &str = "Narwhal runtime";
const DESTINATION: &str = "dev@wombat.example";
const FOLDER: &str = "~/ibis-folder";
const NEW_NAME: &str = "Pangolin Workspace";
const NEW_RUNTIME_NAME: &str = "Axolotl runtime";
const NEW_FOLDER: &str = "~/heron-folder";
/// The words of those texts that no log line may hold, in any case.
const TYPED: [&str; 7] = [
    "quokka", "narwhal", "wombat", "ibis", "pangolin", "axolotl", "heron",
];

/// Log lines written while the test runs.
#[derive(Clone, Default)]
struct Captured(Arc<Mutex<Vec<u8>>>);

impl std::io::Write for Captured {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl Captured {
    fn text(&self) -> String {
        String::from_utf8_lossy(&self.0.lock().unwrap()).into_owned()
    }
}

fn frame(cx: &mut TestAppContext, window: WindowHandle<Root>) {
    cx.update_window(window.into(), |_, window, cx| window.render_frame(cx))
        .unwrap();
}

fn press(cx: &mut TestAppContext, window: WindowHandle<Root>, key: &str) {
    cx.update_window(window.into(), |_, window, cx| window.press(key, cx))
        .unwrap();
    cx.run_until_parked();
    frame(cx, window);
}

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

/// Clicks the field `id` and replaces what it holds with `text`.
fn fill(cx: &mut TestAppContext, window: WindowHandle<Root>, id: &'static str, text: &str) {
    click(cx, window, id);
    press(cx, window, "cmd-a");
    cx.update_window(window.into(), |_, window, cx| window.input(text, cx))
        .unwrap();
    frame(cx, window);
}

/// Chooses the item `label` of the open menu with the pointer.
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

/// Makes the window the active one, as the app's is.
fn activate(cx: &mut TestAppContext, window: WindowHandle<Root>) {
    cx.update_window(window.into(), |_, window, _| window.activate_window())
        .unwrap();
    cx.run_until_parked();
    frame(cx, window);
}

fn drawn(cx: &mut TestAppContext, window: WindowHandle<Root>, id: &'static str) -> bool {
    let mut found = false;
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        found = window.try_find(id).is_some();
    })
    .unwrap();
    found
}

fn open_id(cx: &mut TestAppContext, root: &Entity<AppRoot>) -> WorkspaceId {
    root.read_with(cx, |root, _| root.open_id().clone())
}

fn page_shown(cx: &mut TestAppContext, root: &Entity<AppRoot>) -> bool {
    root.read_with(cx, |root, _| root.page_shown())
}

/// Shows the page when it is not shown.
fn show_page(cx: &mut TestAppContext, window: WindowHandle<Root>, root: &Entity<AppRoot>) {
    if !page_shown(cx, root) {
        press(cx, window, "cmd-shift-o");
    }
    assert!(page_shown(cx, root));
}

#[gpui_kit::test]
fn the_root_logs_no_name_destination_or_folder_that_was_typed(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    let captured = Captured::default();
    let writer = captured.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::TRACE)
        .with_writer(move || writer.clone())
        .finish();
    let _log = tracing::subscriber::set_default(subscriber);

    // A window tall enough for the New form with its SSH fields.
    let (tab_host, _, _) = recording_engine();
    let (shells, _) = offline_shells(&home, |_| vec![]);
    let (window, root) = open_root_sized(
        cx,
        AppRootOptions {
            app_home: home.clone(),
            tab_host: Some(tab_host),
            shells,
            list_read_only: false,
            remote: no_remote(&home),
        },
        (1200., 1600.),
    );
    frame(cx, window);
    activate(cx, window);

    // Create: a Workspace's name, a runtime's name, a destination and a
    // folder on that machine, all typed. It opens.
    show_page(cx, window, &root);
    click(cx, window, NEW_WORKSPACE_ID);
    fill(cx, window, NAME_INPUT_ID, NAME);
    fill(cx, window, RUNTIME_NAME_INPUT_ID, RUNTIME_NAME);
    click(cx, window, WHERE_SSH_ID);
    fill(cx, window, DESTINATION_INPUT_ID, DESTINATION);
    fill(cx, window, HOME_INPUT_ID, FOLDER);
    // First a file where the Workspaces' folders go: the folder cannot be
    // made, which the root logs without the folder or the error's text.
    fs::write(home.join("app-workspaces"), "").unwrap();
    click(cx, window, CREATE_ID);
    assert!(drawn(cx, window, FORM_ID), "the form stays");
    fs::remove_file(home.join("app-workspaces")).unwrap();
    click(cx, window, CREATE_ID);
    // Install's question follows the create: Cancel leaves it as built.
    click(cx, window, DAEMON_QUESTION_CANCEL_ID);
    let id = open_id(cx, &root);
    assert!(!id.is_local(), "the new Workspace is open");

    // Rename, on the open Workspace.
    show_page(cx, window, &root);
    click(cx, window, workspace_menu_id(&id));
    choose_in_menu(cx, window, RENAME_LABEL);
    assert!(drawn(cx, window, FORM_ID), "the Rename form is open");
    fill(cx, window, NAME_INPUT_ID, NEW_NAME);
    click(cx, window, SAVE_ID);

    // Open the built-in Workspace, then edit the runtime of the one created:
    // a new name and another folder on that machine.
    show_page(cx, window, &root);
    click(cx, window, workspace_open_id(&WorkspaceId::local()));
    assert_eq!(open_id(cx, &root), WorkspaceId::local());
    show_page(cx, window, &root);
    click(cx, window, runtime_menu_id(&id, &id.to_string()));
    choose_in_menu(cx, window, EDIT_LABEL);
    assert!(drawn(cx, window, FORM_ID), "the Edit form is open");
    fill(cx, window, RUNTIME_NAME_INPUT_ID, NEW_RUNTIME_NAME);
    fill(cx, window, HOME_INPUT_ID, NEW_FOLDER);
    click(cx, window, SAVE_ID);

    // Open it again.
    show_page(cx, window, &root);
    click(cx, window, workspace_open_id(&id));
    assert_eq!(open_id(cx, &root), id);

    // Each step did what it says.
    let file: Value =
        serde_json::from_str(&fs::read_to_string(home.join(WORKSPACES_FILE)).unwrap()).unwrap();
    let entry = &file["workspaces"][1];
    assert_eq!(entry["id"], id.as_str());
    assert_eq!(entry["name"], NEW_NAME);
    assert_eq!(entry["runtime"]["name"], NEW_RUNTIME_NAME);
    assert_eq!(entry["runtime"]["destination"], DESTINATION);
    assert_eq!(entry["runtime"]["home"], NEW_FOLDER);

    // The capture works: the root's own lines of each step are in it.
    let log = captured.text();
    for line in [
        "creating a Workspace with a runtime on another machine",
        "renaming a Workspace",
        "editing a runtime",
        "opening the Workspace",
        "cannot create the Workspace's folder",
    ] {
        assert!(log.contains(line), "{line} in:\n{log}");
    }
    // The folder that could not be made, and what the error said of it, are
    // not in the root's line of it.
    let folder = home.to_string_lossy().into_owned();
    let failed = log
        .lines()
        .find(|line| line.contains("cannot create the Workspace's folder"))
        .unwrap();
    assert!(!failed.contains(&folder), "the folder in:\n{failed}");
    assert!(
        !failed.contains("something that is not a folder"),
        "the error's text in:\n{failed}"
    );
    assert!(log.contains(id.as_str()), "the Workspace's id in:\n{log}");
    // And nothing typed is.
    let lower = log.to_lowercase();
    for word in TYPED {
        assert!(!lower.contains(word), "{word} in:\n{log}");
    }
}
