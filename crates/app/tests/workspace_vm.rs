//! The start page's texts and rows ([`workspace_rows`]): one row per
//! Workspace, the open one saying "Back to it", one of a newer kind with no
//! way to open it. Pure: no GPUI. Every list is read from a scratch app home.

use std::fs;

use serde_json::{json, Value};
use smithagents_app::workspace_vm::{
    back_label, runtime_line, workspace_rows, WorkspaceRowVm, BACK_TO_IT_LABEL, NEWER_KIND_TEXT,
    OPEN_LABEL, PAGE_INTRO, PAGE_TITLE, THIS_COMPUTER,
};
use smithagents_app::workspaces::{
    Runtime, WorkspaceId, WorkspaceList, WorkspacesStore, WORKSPACES_FILE,
};

const STUDIO: &str = "7c0e6c1e-6f0b-4c53-9d0b-1f6f0f5e2a11";
const NEWER: &str = "3b2f1a9e-5c4d-4e6f-8a7b-9c0d1e2f3a4b";
const BLANK: &str = "0d3f8a52-9a4e-4f1b-8c2d-5e6f7a8b9c0d";

fn id(text: &str) -> WorkspaceId {
    WorkspaceId::parse(text).unwrap()
}

/// The list `workspaces` makes, as the app reads it from its file.
fn list_of(workspaces: Value) -> WorkspaceList {
    let home = tempfile::tempdir().unwrap();
    let file = json!({"version": 1, "workspaces": workspaces});
    fs::write(home.path().join(WORKSPACES_FILE), file.to_string()).unwrap();
    let loaded = WorkspacesStore::new(home.path()).load();
    assert_eq!(loaded.notice, None, "the list is readable");
    loaded.list
}

fn row(
    id: &WorkspaceId,
    name: &str,
    line: &str,
    is_open: bool,
    open_label: Option<&'static str>,
) -> WorkspaceRowVm {
    WorkspaceRowVm {
        id: id.clone(),
        name: name.to_owned(),
        line: line.to_owned(),
        is_open,
        open_label,
    }
}

#[test]
fn the_rows_say_which_workspace_is_open_and_which_cannot_be() {
    let list = list_of(json!([
        {"id": "local", "name": "Local", "runtime": {"kind": "local"}},
        {"id": STUDIO, "name": "Studio", "runtime": {"kind": "local"}},
        {"id": NEWER, "name": "build box", "runtime": {"kind": "orbital"}},
    ]));
    let (local, studio, newer) = (WorkspaceId::local(), id(STUDIO), id(NEWER));
    assert_eq!(
        workspace_rows(&list, &studio),
        vec![
            row(&local, "Local", "This computer", false, Some("Open")),
            row(&studio, "Studio", "This computer", true, Some("Back to it")),
            row(
                &newer,
                "build box",
                "Needs a newer SmithAgents",
                false,
                None
            ),
        ]
    );
    assert_eq!(back_label("build box"), "Back to build box");
}

#[test]
fn the_page_says_what_a_workspace_is() {
    assert_eq!(PAGE_TITLE, "Workspaces");
    assert_eq!(
        PAGE_INTRO,
        "A Workspace is one runtime with its repositories, agents, queue and routines."
    );
    assert_eq!(
        (OPEN_LABEL, BACK_TO_IT_LABEL, NEWER_KIND_TEXT),
        ("Open", "Back to it", "Needs a newer SmithAgents")
    );
    assert_eq!(runtime_line(&Runtime::Local), THIS_COMPUTER);
    assert_eq!(THIS_COMPUTER, "This computer");
}

#[test]
fn a_row_whose_name_is_blank_shows_its_id() {
    // Only an entry of a newer kind can have a blank name: the file is
    // the owner's, and such an entry is kept as read.
    let list = list_of(json!([
        {"id": "local", "name": "Local", "runtime": {"kind": "local"}},
        {"id": BLANK, "name": "", "runtime": {"kind": "orbital"}},
        {"id": NEWER, "name": " \n\t ", "runtime": {"kind": "orbital"}},
    ]));
    let names: Vec<String> = workspace_rows(&list, &WorkspaceId::local())
        .into_iter()
        .map(|row| row.name)
        .collect();
    assert_eq!(names, ["Local", BLANK, NEWER]);
}
