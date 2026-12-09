//! The page's runtime operations, and the runtime shown, through the app's
//! own persistence worker, installed as `AppPersistence` as the app installs
//! it. The worker is `PersistenceWorker::held`: the same queue and writes as
//! the app's, held until the test runs them on its own thread, so each write
//! lands where the test says and no other thread wakes GPUI's test
//! scheduler. Headless: no daemon, no `ssh`; another machine is a scripted
//! remote that is never reached. Every app home is a scratch folder.
//!
//! Kit names are imported one by one: with `test-support` on, a glob import
//! would bring in GPUI's `test` attribute and shadow the built-in `#[test]`.

mod common;

use std::fs;
use std::os::unix::fs::PermissionsExt as _;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;

use common::intents::FakeIntents;
use common::page::{
    choose_in_menu, click, dialog_open, drawn, fill, frame, label, open_menu_of, open_with, press,
    read_json, shell_state, status_text,
};
use common::remote::{scripted_config, Asked, ScriptedRemote};
use common::root::{offline_shells_at, scripted_remote};
use common::ui::allow_link_threads;
use gpui_kit::base::Root;
use gpui_kit::{AppContext as _, Entity, TestAppContext, WindowHandle};
use serde_json::{json, Value};
use smithagents_app::app_root::{AppRoot, ShellFactory};
use smithagents_app::model::{Action, Connection, ShellModel};
use smithagents_app::persistence::{PersistenceWorker, QueuedFile};
use smithagents_app::shell::ShellOptions;
use smithagents_app::views::rail::RailEntry;
use smithagents_app::views::workspaces::{
    runtime_row_id, workspace_menu_id, PageEvent, ADD_RUNTIME_ID, DAEMON_QUESTION_CANCEL_ID,
    DAEMON_QUESTION_TITLE_ID, DESTINATION_INPUT_ID, FORM_ERROR_ID, FORM_ID, FORM_TITLE_ID,
    NAME_INPUT_ID, REMOVE_CONFIRM_ID, REMOVE_ERROR_ID, RUNTIME_NAME_INPUT_ID, SAVE_ID,
};
use smithagents_app::workspaces::{
    workspace_folder, Place, RuntimeId, SshRuntime, WorkspaceId, WorkspacesStore,
    LIST_READ_ONLY_TEXT, MORE_RUNTIMES_UNREADABLE_TEXT, WORKSPACES_FILE,
};
use smithagents_app::AppPersistence;
use smithagents_client::remote::Destination;
use smithagents_core::intent::AgentDefaults;

const STUDIO: &str = "7c0e6c1e-6f0b-4c53-9d0b-1f6f0f5e2a11";
/// Build box's runtime, the second of Studio.
const BUILD_BOX_RUNTIME: &str = "0d3f8a52-9a4e-4f1b-8c2d-5e6f7a8b9c0e";

fn studio() -> WorkspaceId {
    WorkspaceId::parse(STUDIO).unwrap_or_else(|| panic!("STUDIO is a Workspace id"))
}

fn build_box() -> RuntimeId {
    RuntimeId::parse(BUILD_BOX_RUNTIME)
        .unwrap_or_else(|| panic!("BUILD_BOX_RUNTIME is a runtime id"))
}

/// Build box (BUILD_BOX_RUNTIME), on dev@build.example, as the file has it.
fn build_box_runtime() -> Value {
    json!({"id": BUILD_BOX_RUNTIME, "kind": "ssh", "name": "build box",
        "destination": "dev@build.example", "port": null, "home": "~/.smithagents",
        "data_path": "auto", "https_port": 7443, "https_listen": "0.0.0.0",
        "https_address": null})
}

/// Main, and Studio (opened last) with `first` as its first runtime and
/// `more` as its `more_runtimes`, left out when it is null.
fn studio_list(first: Value, more: Value) -> Value {
    let mut studio = json!({"id": STUDIO, "name": "Studio", "runtime": first});
    if !more.is_null() {
        studio["more_runtimes"] = more;
    }
    json!({"version": 1, "last_opened": STUDIO, "workspaces": [
        {"id": "local", "name": "Main", "runtime": {"kind": "local"}},
        studio,
    ]})
}

/// Studio's first runtime "Laptop", on this computer.
fn laptop() -> Value {
    json!({"kind": "local", "name": "Laptop"})
}

/// The root on `list`, with a held worker installed as the app installs
/// it, and what that worker held as the root opened written.
fn open_root(
    cx: &mut TestAppContext,
    home: &Path,
    list: Value,
    scripted: &Arc<ScriptedRemote>,
    list_read_only: bool,
) -> (WindowHandle<Root>, Entity<AppRoot>, Arc<PersistenceWorker>) {
    let (shells, _) = offline_shells_at(home, |_| vec![]);
    open_root_on(cx, home, list, scripted, shells, list_read_only)
}

/// [`open_root`] on the shells `shells` makes.
fn open_root_on(
    cx: &mut TestAppContext,
    home: &Path,
    list: Value,
    scripted: &Arc<ScriptedRemote>,
    shells: ShellFactory,
    list_read_only: bool,
) -> (WindowHandle<Root>, Entity<AppRoot>, Arc<PersistenceWorker>) {
    allow_link_threads(cx);
    let worker = Arc::new(PersistenceWorker::held());
    let installed = worker.clone();
    cx.update(|cx| cx.set_global(AppPersistence(installed)));
    let (remote, _) = scripted_remote(home, scripted.clone());
    let (window, root) = open_with(cx, home, list, remote, shells, list_read_only);
    settle(cx, window, &worker);
    (window, root, worker)
}

/// [`open_root`] on a list this process holds, the page shown.
fn open_page(
    cx: &mut TestAppContext,
    home: &Path,
    list: Value,
    scripted: &Arc<ScriptedRemote>,
) -> (WindowHandle<Root>, Entity<AppRoot>, Arc<PersistenceWorker>) {
    let (window, root, worker) = open_root(cx, home, list, scripted, false);
    press(cx, window, "cmd-shift-o");
    (window, root, worker)
}

/// Runs what is ready, then what the worker holds, on this thread, then
/// what waited on its writes, and draws a frame.
fn settle(cx: &mut TestAppContext, window: WindowHandle<Root>, worker: &PersistenceWorker) {
    cx.run_until_parked();
    worker.drain();
    cx.run_until_parked();
    frame(cx, window);
}

/// The Add form of Workspace `id`, from its menu.
fn add_form(cx: &mut TestAppContext, window: WindowHandle<Root>, id: &WorkspaceId) {
    click(cx, window, workspace_menu_id(id));
    choose_in_menu(cx, window, "Add runtime…");
    assert!(drawn(cx, window, FORM_ID), "the Add form is open");
}

/// Studio's `more_runtimes` as the list's file holds it now.
fn listed_more(home: &Path) -> Value {
    read_json(&home.join(WORKSPACES_FILE))["workspaces"][1]["more_runtimes"].clone()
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

#[gpui_kit::test]
fn an_add_over_ssh_is_saved_by_the_worker_then_asks_to_install(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("no scratch folder: {e}"));
    let home = dir.path().to_owned();
    let scripted = ScriptedRemote::new(scripted_config(None, None));
    let list = studio_list(laptop(), Value::Null);
    let (window, _root, worker) = open_page(cx, &home, list, &scripted);

    add_form(cx, window, &studio());
    fill(cx, window, DESTINATION_INPUT_ID, "dev@build.example");
    fill(cx, window, RUNTIME_NAME_INPUT_ID, "build box");
    click(cx, window, ADD_RUNTIME_ID);
    // Queued, not written yet: nothing is asked before the list is saved.
    assert!(listed_more(&home).is_null(), "the list is not written yet");
    assert!(!dialog_open(cx, window), "no question before the save");

    settle(cx, window, &worker);
    assert_eq!(listed_more(&home)[0]["destination"], "dev@build.example");
    assert_eq!(
        label(cx, window, DAEMON_QUESTION_TITLE_ID),
        "Install the daemon on build box?"
    );
    click(cx, window, DAEMON_QUESTION_CANCEL_ID);
    assert_eq!(scripted.times(Asked::Copy), 0);
    assert_eq!(
        listed_more(&home).as_array().map(Vec::len),
        Some(1),
        "Cancel leaves it listed"
    );
}

#[gpui_kit::test]
fn an_add_over_runtimes_another_version_wrote_queues_nothing(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("no scratch folder: {e}"));
    let home = dir.path().to_owned();
    let scripted = ScriptedRemote::new(scripted_config(None, None));
    // Studio's `more_runtimes` is a value this version cannot read.
    let list = studio_list(laptop(), json!({"newer": "shape"}));
    let (window, root, worker) = open_page(cx, &home, list, &scripted);
    let list_file = home.join(WORKSPACES_FILE);
    let written = fs::read(&list_file).unwrap_or_else(|e| panic!("no list: {e}"));
    let before = root.read_with(cx, |root, _| root.list().clone());

    add_form(cx, window, &studio());
    fill(cx, window, DESTINATION_INPUT_ID, "dev@spare.example");
    click(cx, window, ADD_RUNTIME_ID);
    assert_eq!(
        label(cx, window, FORM_ERROR_ID),
        MORE_RUNTIMES_UNREADABLE_TEXT
    );
    assert!(
        worker
            .queued()
            .iter()
            .all(|queued| queued.file_name != WORKSPACES_FILE),
        "nothing is queued for the list: {:?}",
        worker.queued()
    );
    settle(cx, window, &worker);
    assert_eq!(root.read_with(cx, |root, _| root.list().clone()), before);
    assert_eq!(
        fs::read(&list_file).unwrap_or_else(|e| panic!("no list: {e}")),
        written,
        "nothing is written"
    );
}

#[gpui_kit::test]
fn an_add_whose_write_fails_is_taken_back_with_the_folder_it_made(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("no scratch folder: {e}"));
    let home = dir.path().to_owned();
    let scripted = ScriptedRemote::new(scripted_config(None, None));
    // Studio has no folder yet, and its one runtime is on another machine.
    let mut first = build_box_runtime();
    if let Some(first) = first.as_object_mut() {
        first.remove("id");
    }
    let (window, root, worker) = open_page(cx, &home, studio_list(first, Value::Null), &scripted);
    let studio_folder = workspace_folder(&home, &studio());
    assert!(!studio_folder.exists(), "nothing made it");

    // The list's file cannot be written: a folder with a file in it stands
    // in its place.
    let blocked = home.join(WORKSPACES_FILE);
    fs::remove_file(&blocked).unwrap_or_else(|e| panic!("cannot remove the list: {e}"));
    fs::create_dir(&blocked).unwrap_or_else(|e| panic!("cannot make the folder: {e}"));
    fs::write(blocked.join("kept"), "").unwrap_or_else(|e| panic!("cannot write: {e}"));
    let before = root.read_with(cx, |root, _| root.list().clone());
    add_form(cx, window, &studio());
    click(cx, window, ADD_RUNTIME_ID);
    assert!(studio_folder.is_dir(), "the Add made Studio's folder");

    // The write fails on the worker: the list is as it was, the form says
    // why under its buttons, and the folder the Add made is gone.
    settle(cx, window, &worker);
    assert!(
        label(cx, window, FORM_ERROR_ID).starts_with("Could not save the list of Workspaces: "),
        "{}",
        label(cx, window, FORM_ERROR_ID)
    );
    assert_eq!(root.read_with(cx, |root, _| root.list().clone()), before);
    assert!(
        !studio_folder.exists(),
        "the folder this Add made is removed again"
    );
}

#[gpui_kit::test]
fn a_runtime_is_removed_through_the_worker(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("no scratch folder: {e}"));
    let home = dir.path().to_owned();
    let scripted = ScriptedRemote::new(scripted_config(None, None));
    let list = studio_list(laptop(), json!([build_box_runtime()]));
    let (window, _root, worker) = open_page(cx, &home, list, &scripted);

    open_menu_of(cx, window, &studio(), BUILD_BOX_RUNTIME);
    choose_in_menu(cx, window, "Remove…");
    click(cx, window, REMOVE_CONFIRM_ID);
    assert_eq!(
        listed_more(&home)[0]["id"],
        BUILD_BOX_RUNTIME,
        "the list is not written yet"
    );

    settle(cx, window, &worker);
    assert_eq!(
        listed_more(&home).as_array().map_or(0, Vec::len),
        0,
        "{}",
        listed_more(&home)
    );
    assert!(!drawn(
        cx,
        window,
        runtime_row_id(&studio(), BUILD_BOX_RUNTIME)
    ));
}

fn open_workspace(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    root: &Entity<AppRoot>,
    id: &WorkspaceId,
) {
    cx.update_window(window.into(), |_, window, cx| {
        root.update(cx, |root, cx| root.open_workspace(id, window, cx))
    })
    .unwrap_or_else(|e| panic!("the window is gone: {e}"));
    cx.run_until_parked();
    frame(cx, window);
}

#[gpui_kit::test]
fn every_shell_on_a_list_another_process_holds_says_its_notice(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("no scratch folder: {e}"));
    let home = dir.path().to_owned();
    let scripted = ScriptedRemote::new(scripted_config(None, None));
    let list = studio_list(laptop(), json!([build_box_runtime()]));
    let (window, root, worker) = open_root(cx, &home, list, &scripted, true);
    let list_file = home.join(WORKSPACES_FILE);
    let written = fs::read(&list_file).unwrap_or_else(|e| panic!("no list: {e}"));
    assert_eq!(status_text(cx, window), LIST_READ_ONLY_TEXT);

    // Another Workspace: its shell says the notice again, and the list is
    // neither saved nor queued.
    open_workspace(cx, window, &root, &WorkspaceId::local());
    assert_eq!(status_text(cx, window), LIST_READ_ONLY_TEXT);
    assert!(
        worker
            .queued()
            .iter()
            .all(|queued| queued.file_name != WORKSPACES_FILE),
        "{:?}",
        worker.queued()
    );

    // Back to Studio, then another of its runtimes: each shell says it.
    open_workspace(cx, window, &root, &studio());
    assert_eq!(status_text(cx, window), LIST_READ_ONLY_TEXT);
    show(cx, window, &root, &build_box());
    assert_eq!(status_text(cx, window), LIST_READ_ONLY_TEXT);
    settle(cx, window, &worker);
    assert_eq!(
        fs::read(&list_file).unwrap_or_else(|e| panic!("no list: {e}")),
        written,
        "the list is never written"
    );
}

#[gpui_kit::test]
fn a_change_queued_before_a_switch_is_not_written_back_by_the_next_shell(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("no scratch folder: {e}"));
    let home = dir.path().to_owned();
    let scripted = ScriptedRemote::new(scripted_config(None, None));
    let list = studio_list(laptop(), json!([build_box_runtime()]));
    let (window, root, worker) = open_root(cx, &home, list, &scripted, false);

    // A value of the Workspace's, changed while Laptop is shown, is still
    // queued when build box is shown: the new shell reads the file without
    // it.
    shell_state(cx, &root).update(cx, |state, cx| {
        state.set_right_entry(RailEntry::Intents, cx);
    });
    assert!(
        worker
            .queued()
            .iter()
            .any(|queued| queued.file_name == "app-state.json"),
        "the change is still queued"
    );
    show(cx, window, &root, &build_box());

    // The new shell's own change writes its own value, and nothing of what
    // it read stale.
    shell_state(cx, &root).update(cx, |state, cx| {
        state.set_bottom_tool("github:issues".to_owned(), cx);
    });
    settle(cx, window, &worker);
    let file = read_json(&workspace_folder(&home, &studio()).join("app-state.json"));
    assert_eq!(
        file["right_pane"], "intents",
        "the change made before the switch stays: {file}"
    );
    assert_eq!(
        file["runtimes"][BUILD_BOX_RUNTIME]["bottom_tool"], "github:issues",
        "{file}"
    );
    assert_eq!(file["shown_runtime"], BUILD_BOX_RUNTIME, "{file}");
}

#[gpui_kit::test]
fn the_runtime_shown_and_the_shells_state_are_both_kept(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("no scratch folder: {e}"));
    let home = dir.path().to_owned();
    let scripted = ScriptedRemote::new(scripted_config(None, None));
    let list = studio_list(laptop(), json!([build_box_runtime()]));
    let (window, root, worker) = open_root(cx, &home, list, &scripted, false);

    // Build box is shown, then the shell's state changes: a value of the
    // Workspace's and one of build box's own.
    show(cx, window, &root, &build_box());
    shell_state(cx, &root).update(cx, |state, cx| {
        state.set_right_entry(RailEntry::Intents, cx);
        state.set_bottom_tool("github:issues".to_owned(), cx);
    });
    // Each of the file's writers queued an update, never whole bytes, which
    // would stand over the updates queued before them.
    let queued: Vec<QueuedFile> = worker
        .queued()
        .into_iter()
        .filter(|queued| queued.file_name == "app-state.json")
        .collect();
    assert_eq!(
        queued,
        [QueuedFile {
            file_name: "app-state.json".to_owned(),
            bytes: false,
            updates: 3,
        }],
        "the runtime shown, then the two values"
    );
    settle(cx, window, &worker);

    let file = read_json(&workspace_folder(&home, &studio()).join("app-state.json"));
    assert_eq!(file["shown_runtime"], BUILD_BOX_RUNTIME, "{file}");
    assert_eq!(file["right_pane"], "intents", "{file}");
    assert_eq!(
        file["runtimes"][BUILD_BOX_RUNTIME]["bottom_tool"], "github:issues",
        "{file}"
    );
}

/// A Workspace of the list that Studio's tests remove, with a key this
/// version does not know.
const OTHER: &str = "3b1f6e0a-2c4d-4e8a-9f10-6a7b8c9d0e21";

/// Says `event` on the page, as the page does.
fn emit(cx: &mut TestAppContext, root: &Entity<AppRoot>, event: PageEvent) {
    let page = root.read_with(cx, |root, _| root.page().clone());
    page.update(cx, |_, cx| cx.emit(event));
}

/// Says an Add of a runtime on `destination` to Studio.
fn emit_add(cx: &mut TestAppContext, root: &Entity<AppRoot>, destination: &str, name: &str) {
    let place = Place::Ssh(SshRuntime::new(
        Destination::parse(destination).unwrap_or_else(|e| panic!("a destination: {e:?}")),
    ));
    let event = PageEvent::AddRuntime {
        workspace: studio(),
        name: Some(name.to_owned()),
        place,
        isolation: None,
    };
    emit(cx, root, event);
}

/// Says a rename of Studio.
fn emit_rename(cx: &mut TestAppContext, root: &Entity<AppRoot>, name: &str) {
    let event = PageEvent::Rename {
        id: studio(),
        name: name.to_owned(),
    };
    emit(cx, root, event);
}

/// Studio's name in `root`'s list.
fn studio_name(cx: &mut TestAppContext, root: &Entity<AppRoot>) -> String {
    root.read_with(cx, |root, _| {
        root.list()
            .get(&studio())
            .map(|studio| studio.name.clone())
            .unwrap_or_default()
    })
}

/// How many runtimes Studio has in `root`'s list.
fn studio_runtime_count(cx: &mut TestAppContext, root: &Entity<AppRoot>) -> usize {
    root.read_with(cx, |root, _| {
        root.list()
            .get(&studio())
            .map_or(0, |studio| studio.runtimes().len())
    })
}

/// The list's file as it is now.
fn list_file(home: &Path) -> Value {
    read_json(&home.join(WORKSPACES_FILE))
}

/// Whether a write into the app home can land: the folder is read-only
/// while it cannot, so the list's file stays readable and a save fails.
fn writes_land(home: &Path, lands: bool) {
    let mode = if lands { 0o755 } else { 0o555 };
    fs::set_permissions(home, fs::Permissions::from_mode(mode))
        .unwrap_or_else(|e| panic!("cannot change the folder: {e}"));
}

/// Makes the app home writable again when it drops, whatever a test left
/// it as, so a failed assertion never leaves a read-only folder behind.
/// Declare it after the `TempDir` it is in: it then drops first.
struct HomeGuard(std::path::PathBuf);

impl Drop for HomeGuard {
    fn drop(&mut self) {
        let _ = fs::set_permissions(&self.0, fs::Permissions::from_mode(0o755));
    }
}

/// Asserts the list's file holds `root`'s whole list, as `save_bytes` would
/// write it (compared as JSON, so a file the test wrote and no save has
/// replaced counts): the invariant after every completion of a save.
fn the_file_is_the_list(cx: &mut TestAppContext, root: &Entity<AppRoot>, home: &Path) {
    let list = root.read_with(cx, |root, _| root.list().clone());
    let saved = WorkspacesStore::new(home)
        .save_bytes(&list)
        .unwrap_or_else(|e| panic!("cannot serialise the list: {e}"));
    let saved: Value =
        serde_json::from_slice(&saved).unwrap_or_else(|e| panic!("the list is not JSON: {e}"));
    assert_eq!(list_file(home), saved, "the file is not the list");
}

/// [`open_page`] with Studio's folder made, so an Add makes none.
fn open_studio(
    cx: &mut TestAppContext,
    home: &Path,
    list: Value,
) -> (WindowHandle<Root>, Entity<AppRoot>, Arc<PersistenceWorker>) {
    let scripted = ScriptedRemote::new(scripted_config(None, None));
    fs::create_dir_all(workspace_folder(home, &studio()))
        .unwrap_or_else(|e| panic!("cannot make Studio's folder: {e}"));
    open_page(cx, home, list, &scripted)
}

#[gpui_kit::test]
fn a_change_sent_while_a_save_is_in_flight_waits_for_it(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("no scratch folder: {e}"));
    let home = dir.path().to_owned();
    let (window, root, worker) = open_studio(cx, &home, studio_list(laptop(), Value::Null));

    emit_add(cx, &root, "dev@first.example", "first box");
    emit_rename(cx, &root, "Renamed");
    assert_eq!(studio_name(cx, &root), "Studio", "the rename waits");

    // The Add is written; then the rename is applied and saved.
    settle(cx, window, &worker);
    assert_eq!(studio_name(cx, &root), "Renamed");
    assert_eq!(list_file(&home)["workspaces"][1]["name"], "Studio");
    assert_eq!(listed_more(&home).as_array().map(Vec::len), Some(1));
    settle(cx, window, &worker);
    let file = list_file(&home);
    assert_eq!(file["workspaces"][1]["name"], "Renamed", "{file}");
    assert_eq!(listed_more(&home).as_array().map(Vec::len), Some(1));
    assert_eq!(studio_runtime_count(cx, &root), 2);
    the_file_is_the_list(cx, &root, &home);
}

#[gpui_kit::test]
fn a_failed_save_restores_the_list_and_the_waiting_change_applies_to_it(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("no scratch folder: {e}"));
    let home = dir.path().to_owned();
    let (window, root, worker) = open_studio(cx, &home, studio_list(laptop(), Value::Null));

    emit_add(cx, &root, "dev@first.example", "first box");
    emit_rename(cx, &root, "Renamed");
    let _restore = HomeGuard(home.clone());
    writes_land(&home, false);
    settle(cx, window, &worker);
    assert_eq!(studio_runtime_count(cx, &root), 1, "the Add is taken back");
    assert_eq!(studio_name(cx, &root), "Renamed", "the rename applies");

    writes_land(&home, true);
    settle(cx, window, &worker);
    let file = list_file(&home);
    assert_eq!(file["workspaces"][1]["name"], "Renamed", "{file}");
    assert!(listed_more(&home).is_null(), "no Add in the file: {file}");
    assert_eq!(studio_runtime_count(cx, &root), 1);
    the_file_is_the_list(cx, &root, &home);
}

#[gpui_kit::test]
fn two_adds_in_a_row_both_land(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("no scratch folder: {e}"));
    let home = dir.path().to_owned();
    let (window, root, worker) = open_studio(cx, &home, studio_list(laptop(), Value::Null));

    emit_add(cx, &root, "dev@first.example", "first box");
    emit_add(cx, &root, "dev@second.example", "second box");
    assert_eq!(studio_runtime_count(cx, &root), 2, "the second waits");

    // The first is written and asks its question; then the second.
    settle(cx, window, &worker);
    assert_eq!(listed_more(&home).as_array().map(Vec::len), Some(1));
    assert_eq!(
        label(cx, window, DAEMON_QUESTION_TITLE_ID),
        "Install the daemon on first box?"
    );
    click(cx, window, DAEMON_QUESTION_CANCEL_ID);
    settle(cx, window, &worker);
    assert_eq!(listed_more(&home).as_array().map(Vec::len), Some(2));
    assert_eq!(studio_runtime_count(cx, &root), 3);
    assert_eq!(
        label(cx, window, DAEMON_QUESTION_TITLE_ID),
        "Install the daemon on second box?"
    );
    the_file_is_the_list(cx, &root, &home);
}

#[gpui_kit::test]
fn a_failed_remove_keeps_the_keys_this_version_does_not_know(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("no scratch folder: {e}"));
    let home = dir.path().to_owned();
    let mut list = studio_list(laptop(), Value::Null);
    if let Some(workspaces) = list["workspaces"].as_array_mut() {
        workspaces.push(
            json!({"id": OTHER, "name": "Other", "runtime": {"kind": "local"},
            "newer_key": {"kept": true}}),
        );
    }
    let (window, root, worker) = open_studio(cx, &home, list);
    let other = WorkspaceId::parse(OTHER).unwrap_or_else(|| panic!("OTHER is a Workspace id"));

    emit(cx, &root, PageEvent::Remove(other.clone()));
    let _restore = HomeGuard(home.clone());
    writes_land(&home, false);
    settle(cx, window, &worker);
    assert!(
        root.read_with(cx, |root, _| root.list().get(&other).is_some()),
        "the Workspace is back"
    );

    // A later save writes the key back.
    writes_land(&home, true);
    emit_rename(cx, &root, "Renamed");
    settle(cx, window, &worker);
    let file = list_file(&home);
    assert_eq!(file["workspaces"][1]["name"], "Renamed", "{file}");
    assert_eq!(
        file["workspaces"][2]["newer_key"],
        json!({"kept": true}),
        "{file}"
    );
    the_file_is_the_list(cx, &root, &home);
}

#[gpui_kit::test]
fn two_failed_renames_end_at_the_first_name(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("no scratch folder: {e}"));
    let home = dir.path().to_owned();
    let (window, root, worker) = open_studio(cx, &home, studio_list(laptop(), Value::Null));

    emit_rename(cx, &root, "Y");
    emit_rename(cx, &root, "Z");
    let _restore = HomeGuard(home.clone());
    writes_land(&home, false);
    settle(cx, window, &worker);
    settle(cx, window, &worker);
    assert_eq!(studio_name(cx, &root), "Studio");
    assert_eq!(list_file(&home)["workspaces"][1]["name"], "Studio");
    the_file_is_the_list(cx, &root, &home);
}

#[gpui_kit::test]
fn opening_a_workspace_during_a_save_is_written_after_it(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("no scratch folder: {e}"));
    let home = dir.path().to_owned();
    let (window, root, worker) = open_studio(cx, &home, studio_list(laptop(), Value::Null));

    emit_add(cx, &root, "dev@first.example", "first box");
    open_workspace(cx, window, &root, &WorkspaceId::local());
    let at_launch = root.read_with(cx, |root, _| root.list().at_launch().id.clone());
    assert_eq!(at_launch, studio(), "last_opened waits for the save");

    // The Add is written, without last_opened; then last_opened is.
    settle(cx, window, &worker);
    let file = list_file(&home);
    assert_eq!(file["last_opened"], STUDIO, "{file}");
    assert_eq!(listed_more(&home).as_array().map(Vec::len), Some(1));
    settle(cx, window, &worker);
    let file = list_file(&home);
    assert_eq!(file["last_opened"], "local", "{file}");
    assert_eq!(listed_more(&home).as_array().map(Vec::len), Some(1));
    the_file_is_the_list(cx, &root, &home);
}

#[gpui_kit::test]
fn opening_a_workspace_during_a_failed_save_writes_it_without_the_change(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("no scratch folder: {e}"));
    let home = dir.path().to_owned();
    let (window, root, worker) = open_studio(cx, &home, studio_list(laptop(), Value::Null));

    emit_add(cx, &root, "dev@first.example", "first box");
    open_workspace(cx, window, &root, &WorkspaceId::local());
    let _restore = HomeGuard(home.clone());
    writes_land(&home, false);
    settle(cx, window, &worker);
    assert_eq!(studio_runtime_count(cx, &root), 1, "the Add is taken back");

    writes_land(&home, true);
    settle(cx, window, &worker);
    let file = list_file(&home);
    assert_eq!(file["last_opened"], "local", "{file}");
    assert!(
        listed_more(&home).is_null(),
        "the failed Add is not in: {file}"
    );
    the_file_is_the_list(cx, &root, &home);
}

#[gpui_kit::test]
fn three_held_changes_apply_in_order_and_a_refused_one_is_skipped(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("no scratch folder: {e}"));
    let home = dir.path().to_owned();
    let (window, root, worker) = open_studio(cx, &home, studio_list(laptop(), Value::Null));

    emit_add(cx, &root, "dev@first.example", "first box");
    emit_rename(cx, &root, "R1");
    // The same machine again: refused when its turn comes.
    emit_add(cx, &root, "dev@first.example", "again");
    emit_add(cx, &root, "dev@second.example", "second box");
    emit_rename(cx, &root, "R2");
    assert_eq!(studio_name(cx, &root), "Studio", "all three wait");

    settle(cx, window, &worker);
    assert_eq!(studio_name(cx, &root), "R1", "the rename is next");
    assert_eq!(studio_runtime_count(cx, &root), 2);
    settle(cx, window, &worker);
    assert_eq!(
        studio_runtime_count(cx, &root),
        3,
        "the refused one is skipped"
    );
    settle(cx, window, &worker);
    assert_eq!(studio_name(cx, &root), "R2");
    settle(cx, window, &worker);
    let file = list_file(&home);
    assert_eq!(file["workspaces"][1]["name"], "R2", "{file}");
    assert_eq!(listed_more(&home).as_array().map(Vec::len), Some(2));
    the_file_is_the_list(cx, &root, &home);
}

#[gpui_kit::test]
fn a_second_submit_while_the_form_is_saving_queues_nothing(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("no scratch folder: {e}"));
    let home = dir.path().to_owned();
    let (window, root, worker) = open_studio(cx, &home, studio_list(laptop(), Value::Null));

    let page = root.read_with(cx, |root, _| root.page().clone());
    cx.update_window(window.into(), |_, window, cx| {
        page.update(cx, |page, cx| {
            page.open_rename(&studio(), "Studio", "Studio", window, cx)
        })
    })
    .unwrap_or_else(|e| panic!("the window is gone: {e}"));
    fill(cx, window, NAME_INPUT_ID, "First");
    click(cx, window, SAVE_ID);
    assert_eq!(label(cx, window, SAVE_ID), "Saving…");

    // Another name, then Enter, the button and Escape: nothing is sent,
    // and the form stays until its own change is answered.
    fill(cx, window, NAME_INPUT_ID, "Second");
    press(cx, window, "enter");
    click(cx, window, SAVE_ID);
    press(cx, window, "escape");
    assert!(drawn(cx, window, FORM_ID), "the form is not closed");
    settle(cx, window, &worker);
    assert!(!drawn(cx, window, FORM_ID), "its answer closes it");
    assert_eq!(studio_name(cx, &root), "First");
    settle(cx, window, &worker);
    assert_eq!(studio_name(cx, &root), "First", "nothing was held");
    assert_eq!(list_file(&home)["workspaces"][1]["name"], "First");
    the_file_is_the_list(cx, &root, &home);
}

#[gpui_kit::test]
fn the_workspace_open_at_the_end_is_the_one_written_as_last_opened(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("no scratch folder: {e}"));
    let home = dir.path().to_owned();
    let (window, root, worker) = open_studio(cx, &home, studio_list(laptop(), Value::Null));

    // A Create is in flight; Main is opened meanwhile; the Create's
    // completion opens the new Workspace.
    let far = SshRuntime::new(
        Destination::parse("dev@far.example").unwrap_or_else(|e| panic!("a destination: {e:?}")),
    );
    let create = PageEvent::Create {
        name: "Far".to_owned(),
        runtime_name: Some("far box".to_owned()),
        place: Place::Ssh(far),
        isolation: None,
    };
    emit(cx, &root, create);
    open_workspace(cx, window, &root, &WorkspaceId::local());
    settle(cx, window, &worker);
    settle(cx, window, &worker);
    let open = root.read_with(cx, |root, _| root.open_id().clone());
    assert_ne!(
        open,
        WorkspaceId::local(),
        "the Create opened its Workspace"
    );
    let file = list_file(&home);
    assert_eq!(file["last_opened"], open.to_string(), "{file}");
    the_file_is_the_list(cx, &root, &home);
}

/// Opens Studio's Rename form, fills it with `name` and presses Save.
fn send_rename_from_the_form(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    root: &Entity<AppRoot>,
    name: &str,
) {
    let page = root.read_with(cx, |root, _| root.page().clone());
    cx.update_window(window.into(), |_, window, cx| {
        page.update(cx, |page, cx| {
            page.open_rename(&studio(), "Studio", "Studio", window, cx)
        })
    })
    .unwrap_or_else(|e| panic!("the window is gone: {e}"));
    fill(cx, window, NAME_INPUT_ID, name);
    click(cx, window, SAVE_ID);
}

/// Hides or shows the start page, as its shortcut does.
fn set_page_shown(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    root: &Entity<AppRoot>,
    shown: bool,
) {
    cx.update_window(window.into(), |_, window, cx| {
        root.update(cx, |root, cx| {
            if shown {
                root.show_page(window, cx)
            } else {
                root.hide_page(window, cx)
            }
        })
    })
    .unwrap_or_else(|e| panic!("the window is gone: {e}"));
    cx.run_until_parked();
    frame(cx, window);
}

#[gpui_kit::test]
fn a_saving_form_survives_the_page_being_hidden_and_is_answered(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("no scratch folder: {e}"));
    let home = dir.path().to_owned();
    let mut list = studio_list(laptop(), Value::Null);
    if let Some(workspaces) = list["workspaces"].as_array_mut() {
        workspaces.push(json!({"id": OTHER, "name": "Other", "runtime": {"kind": "local"}}));
    }
    let (window, root, worker) = open_studio(cx, &home, list);
    let other = WorkspaceId::parse(OTHER).unwrap_or_else(|| panic!("OTHER is a Workspace id"));

    // A Rename from the real form waits behind a removal's save (which has
    // no form of its own to answer).
    emit(cx, &root, PageEvent::Remove(other));
    send_rename_from_the_form(cx, window, &root, "Renamed");
    assert_eq!(label(cx, window, SAVE_ID), "Saving…");
    set_page_shown(cx, window, &root, false);
    set_page_shown(cx, window, &root, true);
    assert_eq!(label(cx, window, SAVE_ID), "Saving…", "still saving");

    // Another form is refused while it saves.
    let page = root.read_with(cx, |root, _| root.page().clone());
    cx.update_window(window.into(), |_, window, cx| {
        page.update(cx, |page, cx| page.open_form(window, cx))
    })
    .unwrap_or_else(|e| panic!("the window is gone: {e}"));
    cx.run_until_parked();
    assert_eq!(label(cx, window, FORM_TITLE_ID), "Rename Studio");

    settle(cx, window, &worker);
    assert!(drawn(cx, window, FORM_ID), "the Rename is still held");
    settle(cx, window, &worker);
    assert!(!drawn(cx, window, FORM_ID), "its own answer closes it");
    assert_eq!(studio_name(cx, &root), "Renamed");
    the_file_is_the_list(cx, &root, &home);
}

#[gpui_kit::test]
fn a_failed_write_lets_the_form_save_again(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("no scratch folder: {e}"));
    let home = dir.path().to_owned();
    let (window, root, worker) = open_studio(cx, &home, studio_list(laptop(), Value::Null));

    send_rename_from_the_form(cx, window, &root, "Renamed");
    assert_eq!(label(cx, window, SAVE_ID), "Saving…");
    let _restore = HomeGuard(home.clone());
    writes_land(&home, false);
    settle(cx, window, &worker);
    assert!(drawn(cx, window, FORM_ERROR_ID), "the form says why");
    assert_eq!(label(cx, window, SAVE_ID), "Save", "Save is usable again");
    assert_eq!(studio_name(cx, &root), "Studio");

    writes_land(&home, true);
    click(cx, window, SAVE_ID);
    settle(cx, window, &worker);
    assert!(!drawn(cx, window, FORM_ID), "the second try closes it");
    assert_eq!(list_file(&home)["workspaces"][1]["name"], "Renamed");
    the_file_is_the_list(cx, &root, &home);
}

/// Shells whose model is not connected, holds the default agent defaults and
/// sends its intent commands to `fake`.
fn isolation_shells(home: &Path, fake: &Rc<FakeIntents>) -> ShellFactory {
    let (mut offline, _) = offline_shells_at(home, |_| vec![]);
    let fake = fake.clone();
    Box::new(move |workspace, runtime, folder| {
        let mut model = ShellModel::new();
        model.apply(Action::AgentDefaultsLoaded(AgentDefaults::default()));
        ShellOptions {
            model,
            intent_commands: Some(fake.clone()),
            ..offline(workspace, runtime, folder)
        }
    })
}

/// Studio's runtime keeps Container. An Add is in flight when an Isolation
/// choice is made in Settings (the key is forgotten in memory), and the Add's
/// write fails: its restored list holds the key again. The next connect sends
/// nothing, and the next list saved holds no key.
#[gpui_kit::test]
fn a_failed_save_never_brings_back_a_key_a_choice_forgot(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("no scratch folder: {e}"));
    let home = dir.path().to_owned();
    let list = studio_list(
        json!({"kind": "local", "name": "Laptop", "isolation": "container"}),
        Value::Null,
    );
    let fake = Rc::new(FakeIntents::default());
    let scripted = ScriptedRemote::new(scripted_config(None, None));
    fs::create_dir_all(workspace_folder(&home, &studio()))
        .unwrap_or_else(|e| panic!("cannot make Studio's folder: {e}"));
    let shells = isolation_shells(&home, &fake);
    let (window, root, worker) = open_root_on(cx, &home, list, &scripted, shells, false);
    press(cx, window, "cmd-shift-o");

    emit_add(cx, &root, "dev@first.example", "first box");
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
    let _restore = HomeGuard(home.clone());
    writes_land(&home, false);
    settle(cx, window, &worker);
    assert_eq!(studio_runtime_count(cx, &root), 1, "the Add is taken back");

    shell_state(cx, &root).update(cx, |state, cx| {
        state.dispatch(Action::ConnectionChanged(Connection::Connected), cx)
    });
    cx.run_until_parked();
    assert!(
        fake.calls.borrow().is_empty(),
        "nothing is pushed over the choice"
    );

    writes_land(&home, true);
    settle(cx, window, &worker);
    let file = list_file(&home);
    assert!(
        !file.to_string().contains("isolation"),
        "the next saved list holds no key: {file}"
    );
    the_file_is_the_list(cx, &root, &home);

    reconnect(cx, &root);
    assert!(worker.queued().is_empty(), "the connect's save was spent");
}

/// The open shell drops its connection and connects again.
fn reconnect(cx: &mut TestAppContext, root: &Entity<AppRoot>) {
    for connection in [Connection::Reconnecting, Connection::Connected] {
        shell_state(cx, root).update(cx, |state, cx| {
            state.dispatch(Action::ConnectionChanged(connection), cx)
        });
        cx.run_until_parked();
    }
}

/// The same failure, and no connect before the next save: a rename saved
/// first writes a list without the key, so a restart cannot push it either.
#[gpui_kit::test]
fn a_save_after_a_failed_one_writes_no_key_a_choice_forgot(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("no scratch folder: {e}"));
    let home = dir.path().to_owned();
    let list = studio_list(
        json!({"kind": "local", "name": "Laptop", "isolation": "container"}),
        Value::Null,
    );
    let fake = Rc::new(FakeIntents::default());
    let scripted = ScriptedRemote::new(scripted_config(None, None));
    fs::create_dir_all(workspace_folder(&home, &studio()))
        .unwrap_or_else(|e| panic!("cannot make Studio's folder: {e}"));
    let shells = isolation_shells(&home, &fake);
    let (window, root, worker) = open_root_on(cx, &home, list, &scripted, shells, false);
    press(cx, window, "cmd-shift-o");

    emit_add(cx, &root, "dev@first.example", "first box");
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
    let _restore = HomeGuard(home.clone());
    writes_land(&home, false);
    settle(cx, window, &worker);
    assert_eq!(studio_runtime_count(cx, &root), 1, "the Add is taken back");

    writes_land(&home, true);
    emit_rename(cx, &root, "Renamed");
    settle(cx, window, &worker);
    settle(cx, window, &worker);
    let file = list_file(&home);
    assert_eq!(file["workspaces"][1]["name"], "Renamed", "{file}");
    assert!(
        !file.to_string().contains("isolation"),
        "the rename's save holds no key: {file}"
    );
    the_file_is_the_list(cx, &root, &home);
}

/// The same failure through a change that is not an Add: a rename is in
/// flight when the write fails, so the restored list holds the key again,
/// and the next rename's save writes none.
#[gpui_kit::test]
fn a_rename_that_fails_never_brings_back_a_key_a_choice_forgot(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("no scratch folder: {e}"));
    let home = dir.path().to_owned();
    let list = studio_list(
        json!({"kind": "local", "name": "Laptop", "isolation": "container"}),
        Value::Null,
    );
    let fake = Rc::new(FakeIntents::default());
    let scripted = ScriptedRemote::new(scripted_config(None, None));
    fs::create_dir_all(workspace_folder(&home, &studio()))
        .unwrap_or_else(|e| panic!("cannot make Studio's folder: {e}"));
    let shells = isolation_shells(&home, &fake);
    let (window, root, worker) = open_root_on(cx, &home, list, &scripted, shells, false);
    press(cx, window, "cmd-shift-o");

    let _restore = HomeGuard(home.clone());
    writes_land(&home, false);
    emit_rename(cx, &root, "First");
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
    settle(cx, window, &worker);
    assert_ne!(studio_name(cx, &root), "First", "the rename is taken back");

    writes_land(&home, true);
    emit_rename(cx, &root, "Renamed");
    settle(cx, window, &worker);
    settle(cx, window, &worker);
    let file = list_file(&home);
    assert_eq!(file["workspaces"][1]["name"], "Renamed", "{file}");
    assert!(
        !file.to_string().contains("isolation"),
        "the second rename's save holds no key: {file}"
    );
    the_file_is_the_list(cx, &root, &home);
}

/// A runtime whose Isolation was chosen in Settings and whose list was never
/// put back with its key has nothing to save at a connect: two connects with
/// no failure between them queue no write.
#[gpui_kit::test]
fn a_connect_with_no_failed_save_before_it_queues_nothing(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("no scratch folder: {e}"));
    let home = dir.path().to_owned();
    let list = studio_list(
        json!({"kind": "local", "name": "Laptop", "isolation": "container"}),
        Value::Null,
    );
    let fake = Rc::new(FakeIntents::default());
    let scripted = ScriptedRemote::new(scripted_config(None, None));
    fs::create_dir_all(workspace_folder(&home, &studio()))
        .unwrap_or_else(|e| panic!("cannot make Studio's folder: {e}"));
    let shells = isolation_shells(&home, &fake);
    let (window, root, worker) = open_root_on(cx, &home, list, &scripted, shells, false);
    press(cx, window, "cmd-shift-o");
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
    settle(cx, window, &worker);
    assert!(worker.queued().is_empty(), "the choice's own save landed");

    for _ in 0..2 {
        shell_state(cx, &root).update(cx, |state, cx| {
            state.dispatch(Action::ConnectionChanged(Connection::Connected), cx)
        });
        cx.run_until_parked();
        assert!(worker.queued().is_empty(), "a connect queues no write");
        shell_state(cx, &root).update(cx, |state, cx| {
            state.dispatch(Action::ConnectionChanged(Connection::Reconnecting), cx)
        });
        cx.run_until_parked();
    }
    assert!(fake.calls.borrow().is_empty(), "nothing is pushed");
}

/// A connect, after a failed save put the key back, saves the list without
/// it, but not while a save is in flight: it waits for that save to end.
#[gpui_kit::test]
fn a_connect_while_a_save_is_in_flight_saves_after_it(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("no scratch folder: {e}"));
    let home = dir.path().to_owned();
    let list = studio_list(
        json!({"kind": "local", "name": "Laptop", "isolation": "container"}),
        Value::Null,
    );
    let fake = Rc::new(FakeIntents::default());
    let scripted = ScriptedRemote::new(scripted_config(None, None));
    fs::create_dir_all(workspace_folder(&home, &studio()))
        .unwrap_or_else(|e| panic!("cannot make Studio's folder: {e}"));
    let shells = isolation_shells(&home, &fake);
    let (window, root, worker) = open_root_on(cx, &home, list, &scripted, shells, false);
    press(cx, window, "cmd-shift-o");

    emit_add(cx, &root, "dev@first.example", "first box");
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
    let _restore = HomeGuard(home.clone());
    writes_land(&home, false);
    settle(cx, window, &worker);
    assert_eq!(studio_runtime_count(cx, &root), 1, "the Add is taken back");

    writes_land(&home, true);
    emit_rename(cx, &root, "Renamed");
    shell_state(cx, &root).update(cx, |state, cx| {
        state.dispatch(Action::ConnectionChanged(Connection::Connected), cx)
    });
    cx.run_until_parked();
    assert_eq!(
        worker.queued().len(),
        1,
        "only the rename's write is queued"
    );

    worker.drain();
    cx.run_until_parked();
    assert_eq!(
        worker.queued().len(),
        1,
        "the connect's save is queued once the rename's save has ended"
    );
    settle(cx, window, &worker);
    let file = list_file(&home);
    assert_eq!(file["workspaces"][1]["name"], "Renamed", "{file}");
    assert!(
        !file.to_string().contains("isolation"),
        "the saved list holds no key: {file}"
    );
    the_file_is_the_list(cx, &root, &home);

    reconnect(cx, &root);
    assert!(
        worker.queued().is_empty(),
        "the deferred save was spent: a later connect queues nothing"
    );
}

#[gpui_kit::test]
fn a_second_remove_while_the_first_waits_is_dropped_without_an_error(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("no scratch folder: {e}"));
    let home = dir.path().to_owned();
    let mut list = studio_list(laptop(), Value::Null);
    if let Some(workspaces) = list["workspaces"].as_array_mut() {
        workspaces.push(json!({"id": OTHER, "name": "Other", "runtime": {"kind": "local"}}));
    }
    let (window, root, worker) = open_studio(cx, &home, list);
    let other = WorkspaceId::parse(OTHER).unwrap_or_else(|| panic!("OTHER is a Workspace id"));

    emit(cx, &root, PageEvent::Remove(other.clone()));
    emit(cx, &root, PageEvent::Remove(other.clone()));
    emit(cx, &root, PageEvent::Remove(other.clone()));
    settle(cx, window, &worker);
    settle(cx, window, &worker);
    assert!(root.read_with(cx, |root, _| root.list().get(&other).is_none()));
    assert!(!drawn(cx, window, REMOVE_ERROR_ID), "no error is shown");
    the_file_is_the_list(cx, &root, &home);
}
