//! What the app logs while a runtime is added to the open Workspace, another
//! of its runtimes is shown and a runtime is edited and removed: ids, kinds
//! and fixed words, never a name, an SSH destination or a folder, whether
//! the file held it or the owner typed it, and never a path. Headless
//! (`#[gpui_kit::test]`): no real window, no daemon, no `ssh` (the shells
//! are offline, and another machine is `common::root::no_remote`). The app
//! home is a scratch folder; the real one is never touched.
//!
//! A test binary of its own, with one test, for the reason
//! `workspaces_log.rs` gives: the subscriber is the process's, so a log
//! line another test reads could be lost to it, or to this one.
//!
//! Words of this binary's own, each marked so that no log line has them
//! otherwise ("logged …" is the plan before this one's).
//!
//! Kit names are imported one by one: with `test-support` on, a glob import
//! would bring in GPUI's `test` attribute and shadow the built-in `#[test]`.

mod common;

use std::fs;
use std::sync::{Arc, Mutex};

use common::page::{
    choose_in_menu, click, drawn, fill, open_id, open_menu_of, open_with, press, read_json,
};
use common::root::{no_remote, offline_shells_at};
use gpui_kit::base::Root;
use gpui_kit::{AppContext as _, Entity, TestAppContext, WindowHandle};
use serde_json::{json, Value};
use smithagents_app::app_root::AppRoot;
use smithagents_app::views::workspaces::{
    runtime_choice_id, workspace_menu_id, ADD_RUNTIME_ID, BACK_ID, CARD_RUNTIME_ID,
    DAEMON_QUESTION_CANCEL_ID, DESTINATION_ERROR_ID, DESTINATION_INPUT_ID, FORM_ID, HOME_ERROR_ID,
    HOME_INPUT_ID, REMOVE_CONFIRM_ID, RUNTIME_NAME_ERROR_ID, RUNTIME_NAME_INPUT_ID, SAVE_ID,
};
use smithagents_app::workspace_vm::workspace_rows;
use smithagents_app::workspaces::{
    workspace_folder, RuntimeId, RuntimeRef, WorkspaceId, WORKSPACES_FILE,
};

/// The Workspace, shown at its first runtime, which is this computer.
const MARKED: &str = "7c0e6c1e-6f0b-4c53-9d0b-1f6f0f5e2a11";
/// Its second runtime, on another machine.
const MARKED_SSH: &str = "0d3f8a52-9a4e-4f1b-8c2d-5e6f7a8b9c0e";
/// Its third, of a kind this version does not know, with an id.
const MARKED_KEPT: &str = "9a8b7c6d-5e4f-4a3b-8c2d-1e0f9a8b7c6d";
/// Another Workspace, whose runtime holds a machine and folder.
const OTHER: &str = "8c3d4e5f-6a7b-4c8d-9e0f-1a2b3c4d5e6f";

/// What the file holds and what the owner types, each with a word no log
/// line has otherwise; the log is compared in lower case.
const WORDS: [&str; 19] = [
    "marked workspace name",
    "marked runtime name",
    "marked-host",
    "marked-folder",
    "marked-kind",
    "marked kept name",
    "marked-shown",
    "marked-key",
    "marked-tool",
    "marked typed name",
    "marked-typed",
    "marked ssh name",
    "marked-second",
    "marked other name",
    "marked-other",
    "marked unnamed kept",
    "marked-unnamed",
    "marked edited name",
    "marked-edited",
];

/// Log lines written while the test runs.
#[derive(Clone, Default)]
struct Captured(Arc<Mutex<Vec<u8>>>);

impl std::io::Write for Captured {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl Captured {
    fn text(&self) -> String {
        let captured = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        String::from_utf8_lossy(&captured).into_owned()
    }
}

/// An `ssh` runtime object as a file holds one.
fn ssh(destination: &str, home: &str) -> Value {
    json!({"kind": "ssh", "destination": destination, "port": null, "home": home,
        "data_path": "auto", "https_port": 7443, "https_listen": "0.0.0.0",
        "https_address": null})
}

/// Shows the page when it is not shown.
fn show_page(cx: &mut TestAppContext, window: WindowHandle<Root>, root: &Entity<AppRoot>) {
    if !root.read_with(cx, |root, _| root.page_shown()) {
        press(cx, window, "cmd-shift-o");
    }
    assert!(root.read_with(cx, |root, _| root.page_shown()));
}

#[gpui_kit::test]
fn adding_switching_and_removing_log_no_name_destination_or_folder(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    let captured = Captured::default();
    let writer = captured.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::TRACE)
        .with_writer(move || writer.clone())
        .finish();
    // The process's own: a thread of the app is heard too.
    tracing::subscriber::set_global_default(subscriber).unwrap();

    // The capture works: a line logged here is in the buffer.
    tracing::info!("capture works");
    assert!(captured.text().contains("capture works"));

    // A Workspace with this computer, a machine, a kind this version does
    // not know with an id and one without; another Workspace holds a machine
    // and a folder. The Workspace's own state holds a remembered runtime
    // that is none, a runtime's values that are no object and a tool.
    let marked = WorkspaceId::parse(MARKED).unwrap();
    let list = json!({"version": 1, "last_opened": MARKED, "workspaces": [
        {"id": "local", "name": "Main", "runtime": {"kind": "local"}},
        {"id": MARKED, "name": "marked workspace name",
            "runtime": {"kind": "local", "name": "marked runtime name"},
            "more_runtimes": [
                {"id": MARKED_SSH, "name": "marked ssh name",
                    "kind": "ssh", "destination": "dev@marked-host.example", "port": null,
                    "home": "~/marked-folder", "data_path": "auto", "https_port": 7443,
                    "https_listen": "0.0.0.0", "https_address": null},
                {"id": MARKED_KEPT, "kind": "marked-kind", "name": "marked kept name"},
                {"kind": "marked-unnamed-kind", "name": "marked unnamed kept"},
            ]},
        {"id": OTHER, "name": "marked other name",
            "runtime": ssh("dev@marked-other.example", "~/marked-other-folder")},
    ]});
    let folder = workspace_folder(&home, &marked);
    fs::create_dir_all(&folder).unwrap();
    fs::write(
        folder.join("app-state.json"),
        json!({"shown_runtime": "marked-shown", "runtimes": {"marked-key": 1},
            "bottom_tool": "marked-tool"})
        .to_string(),
    )
    .unwrap();

    let (shells, _) = offline_shells_at(&home, |_| vec![]);
    let (window, root) = open_with(cx, &home, list, no_remote(&home), shells, false);
    assert_eq!(open_id(cx, &root), marked);

    // Add runtime…, as a person: refused for a machine the Workspace has,
    // for a daemon another Workspace has and for a name it has, then saved
    // with a name, a destination and a folder typed.
    show_page(cx, window, &root);
    click(cx, window, workspace_menu_id(&marked));
    choose_in_menu(cx, window, "Add runtime…");
    assert!(drawn(cx, window, FORM_ID), "the Add form is open");
    fill(cx, window, DESTINATION_INPUT_ID, "dev@marked-host.example");
    fill(cx, window, HOME_INPUT_ID, "~/marked-second");
    click(cx, window, ADD_RUNTIME_ID);
    assert!(drawn(cx, window, DESTINATION_ERROR_ID), "a taken machine");
    fill(cx, window, DESTINATION_INPUT_ID, "dev@marked-other.example");
    fill(cx, window, HOME_INPUT_ID, "~/marked-other-folder");
    click(cx, window, ADD_RUNTIME_ID);
    assert!(drawn(cx, window, HOME_ERROR_ID), "a taken daemon");
    fill(cx, window, DESTINATION_INPUT_ID, "dev@marked-typed.example");
    fill(cx, window, HOME_INPUT_ID, "~/marked-typed-folder");
    fill(cx, window, RUNTIME_NAME_INPUT_ID, "marked runtime name");
    click(cx, window, ADD_RUNTIME_ID);
    assert!(drawn(cx, window, RUNTIME_NAME_ERROR_ID), "a taken name");
    fill(cx, window, RUNTIME_NAME_INPUT_ID, "marked typed name");
    click(cx, window, ADD_RUNTIME_ID);
    assert!(!drawn(cx, window, FORM_ID), "saved");
    let file = read_json(&home.join(WORKSPACES_FILE));
    let more = file["workspaces"][1]["more_runtimes"].as_array().unwrap();
    assert_eq!(more.len(), 4, "the runtime was added");
    let added = more[3]["id"].as_str().unwrap().to_owned();
    // Its Install question is cancelled: the runtime stays listed.
    click(cx, window, DAEMON_QUESTION_CANCEL_ID);

    // The selector: the added runtime is shown, then the first again.
    click(cx, window, BACK_ID);
    assert!(!root.read_with(cx, |root, _| root.page_shown()));
    click(cx, window, CARD_RUNTIME_ID);
    click(cx, window, runtime_choice_id(&added));
    assert_eq!(
        root.read_with(cx, |root, _| root.shown_runtime().to_string()),
        added
    );
    click(cx, window, CARD_RUNTIME_ID);
    click(cx, window, runtime_choice_id(MARKED));
    assert_eq!(
        root.read_with(cx, |root, _| root.shown_runtime().to_string()),
        MARKED
    );

    // Edit… of a runtime the shell does not show: a name typed again.
    show_page(cx, window, &root);
    open_menu_of(cx, window, &marked, MARKED_SSH);
    choose_in_menu(cx, window, "Edit…");
    assert!(drawn(cx, window, FORM_ID), "the Edit form is open");
    fill(cx, window, RUNTIME_NAME_INPUT_ID, "marked edited name");
    fill(cx, window, HOME_INPUT_ID, "~/marked-edited-folder");
    click(cx, window, SAVE_ID);
    assert!(!drawn(cx, window, FORM_ID), "saved");

    // Remove… of the added runtime, then of the kept item that took no id,
    // as a person, after their questions.
    open_menu_of(cx, window, &marked, &added);
    choose_in_menu(cx, window, "Remove…");
    click(cx, window, REMOVE_CONFIRM_ID);
    let keys: Vec<String> = root.read_with(cx, |root, _| {
        workspace_rows(root.list(), root.open_id(), root.shown_runtime(), &home)
            .into_iter()
            .find(|row| row.id == marked)
            .unwrap()
            .runtimes
            .into_iter()
            .map(|runtime| runtime.key)
            .collect()
    });
    assert_eq!(keys.len(), 4, "the added runtime is gone: {keys:?}");
    let unnamed = keys.iter().find(|key| key.starts_with("kept-")).unwrap();
    open_menu_of(cx, window, &marked, unnamed);
    choose_in_menu(cx, window, "Remove…");
    click(cx, window, REMOVE_CONFIRM_ID);
    let file = read_json(&home.join(WORKSPACES_FILE));
    assert_eq!(
        file["workspaces"][1]["more_runtimes"]
            .as_array()
            .unwrap()
            .len(),
        2,
        "the kept item that took no id is gone"
    );

    // A remove the root refuses: the runtime the shell shows, and another
    // Workspace's runtime that is not the one the root is asked for.
    let refused = cx
        .update_window(window.into(), |_, _, cx| {
            root.update(cx, |root, cx| {
                root.remove_runtime(
                    &marked,
                    &RuntimeRef::Id(RuntimeId::of_workspace(&marked)),
                    cx,
                )
            })
        })
        .unwrap();
    assert!(refused.is_err(), "the runtime shown is not removed");
    cx.run_until_parked();

    // Every line of the run: its words are fixed, ids and kinds only.
    let log = captured.text();
    // The capture holds each step's own lines, or it proves nothing: a
    // missing one fails here, not by passing below.
    for line in [
        "opening the Workspace",
        "adding a runtime on another machine",
        "showing another runtime",
        "editing a runtime",
        "removing a runtime from the list; nothing else is touched",
        "a field of the form is refused",
    ] {
        assert!(log.contains(line), "{line:?} in:\n{log}");
    }
    let lower = log.to_lowercase();
    for word in WORDS {
        assert!(!lower.contains(word), "the log holds {word:?}:\n{log}");
    }
    let folder = home.to_string_lossy().to_lowercase();
    assert!(!lower.contains(&folder), "a path in the log:\n{log}");
    // And it does hold the ids: the Workspace's and the added runtime's.
    assert!(log.contains(MARKED), "the Workspace's id in:\n{log}");
    assert!(log.contains(&added), "the added runtime's id in:\n{log}");
}
