//! The start page's texts and rows ([`workspace_rows`]): one row per
//! Workspace, the open one saying "Back to it", one of a newer kind with no
//! way to open it; each row's menu ([`row_menu`]); how a name is checked
//! ([`validate_name`]) and shown ([`shown_name`]); the Workspace card
//! ([`card_vm`]) and its menu ([`card_choices`]). Pure: no GPUI. Every list
//! is read from a scratch app home.

use std::fs;
use std::io;
use std::path::Path;

use serde_json::{json, Value};
use smithagents_app::link::{LinkErrorKind, LinkFailure};
use smithagents_app::model::Connection;
use smithagents_app::views::settings::REPO_PATH_LABEL;
use smithagents_app::workspace_vm::{
    back_label, card_choices, card_dot, card_status, card_status_text, card_vm, edit_title,
    folder_failed_text, remote_failure_text, remove_local_text, remove_ssh_text, remove_title,
    row_menu, runtime_line, save_failed_text, shown_name, shown_name_or_id, validate_address,
    validate_destination, validate_listen, validate_name, validate_port, validate_remote_home,
    workspace_rows, CardChoiceVm, CardStatus, RowMenuVm, WorkspaceRowVm, ADDRESS_INVALID,
    ADDRESS_LABEL, ADDRESS_PLACEHOLDER, ADVANCED_LABEL, ANOTHER_MACHINE, BACK_TO_IT_LABEL,
    CANCEL_LABEL, CONNECTION_LABEL, CREATE_LABEL, DESTINATION_HELP, DESTINATION_INVALID,
    DESTINATION_LABEL, DESTINATION_PLACEHOLDER, DESTINATION_REQUIRED, DESTINATION_TOO_LONG,
    EDIT_LABEL, FORWARD_CHOICE, FORWARD_HELP, HOME_CHARACTERS_INVALID, HOME_HELP, HOME_INVALID,
    HOME_LABEL, HOME_TOO_LONG, HTTPS_CHOICE, HTTPS_HELP, HTTPS_PORT_LABEL, LISTEN_INVALID,
    LISTEN_LABEL, NAME_LABEL, NAME_REQUIRED, NAME_TOO_LONG, NEWER_KIND_TEXT, NEWER_REMOVE_TEXT,
    NEW_WORKSPACE_ITEM, NEW_WORKSPACE_LABEL, OPEN_ANOTHER_FIRST, OPEN_LABEL, PAGE_INTRO,
    PAGE_TITLE, PORT_INVALID, REMOVE_BUTTON, REMOVE_LABEL, RUNTIME_LABEL, SAVE_LABEL,
    SSH_PORT_LABEL, THIS_COMPUTER, UNREADABLE_TEXT, WORKSPACES_ITEM,
};
use smithagents_app::workspace_vm::{
    forward_reason_text, machine_kind_text, repo_path_label, size_text,
};
use smithagents_app::workspaces::{
    Runtime, SshRuntime, Workspace, WorkspaceId, WorkspaceList, WorkspacesStore, WORKSPACES_FILE,
};
use smithagents_client::remote::{Destination, ForwardReason, PathInUse, RemoteError, RemoteHome};
use smithagents_core::daemon::DaemonVersion;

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
    (line, runtime): (&str, Option<Runtime>),
    (is_open, open_label): (bool, Option<&'static str>),
    menu: RowMenuVm,
) -> WorkspaceRowVm {
    WorkspaceRowVm {
        id: id.clone(),
        name: name.to_owned(),
        edit_name: name.to_owned(),
        line: line.to_owned(),
        runtime,
        is_open,
        open_label,
        menu,
    }
}

/// A row's menu: `Edit…` and `Remove…` (`None`: not in it; `Some(enabled)`),
/// and the line above them.
fn menu(edit: Option<bool>, remove: Option<bool>, reason: Option<&'static str>) -> RowMenuVm {
    RowMenuVm {
        edit,
        remove,
        reason,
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
    let here = || ("This computer", Some(Runtime::Local));
    assert_eq!(
        workspace_rows(&list, &studio),
        vec![
            row(
                &local,
                "Local",
                here(),
                (false, Some("Open")),
                menu(Some(true), None, None)
            ),
            row(
                &studio,
                "Studio",
                here(),
                (true, Some("Back to it")),
                menu(Some(false), Some(false), Some(OPEN_ANOTHER_FIRST))
            ),
            row(
                &newer,
                "build box",
                ("Needs a newer SmithAgents", None),
                (false, None),
                menu(None, Some(true), None)
            ),
        ]
    );
    // A row shows its runtime's line after the word; an entry of a newer
    // kind, its own sentence alone.
    let rows = workspace_rows(&list, &studio);
    assert_eq!(
        [rows[0].shown_line(), rows[2].shown_line()],
        ["Runtime: This computer", "Needs a newer SmithAgents"]
    );
    assert_eq!(back_label("build box"), "Back to build box");
}

#[test]
fn the_page_says_what_a_workspace_is() {
    assert_eq!(PAGE_TITLE, "Workspaces");
    assert_eq!(
        PAGE_INTRO,
        "A Workspace groups repositories, agents, a queue and routines. Its agents run on its \
         runtime: this computer, or another machine."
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

#[test]
fn the_edit_form_of_a_name_shown_as_its_id_starts_empty() {
    // A hand-edited name of control characters only: not blank to the
    // file's check, empty once shown.
    let list = list_of(json!([
        {"id": "local", "name": "Local", "runtime": {"kind": "local"}},
        {"id": STUDIO, "name": "\u{7}\u{1b}", "runtime": {"kind": "local"}},
        {"id": NEWER, "name": "  Studio\nnorth ", "runtime": {"kind": "local"}},
    ]));
    let rows = workspace_rows(&list, &WorkspaceId::local());
    let shown: Vec<(&str, &str)> = rows
        .iter()
        .map(|row| (row.name.as_str(), row.edit_name.as_str()))
        .collect();
    assert_eq!(
        shown,
        [
            ("Local", "Local"),
            (STUDIO, ""),
            ("Studio north", "Studio north")
        ]
    );
}

#[test]
fn a_name_is_trimmed_and_1_to_60_characters() {
    assert_eq!(validate_name("  Studio "), Ok("Studio".to_owned()));
    assert_eq!(validate_name(" \t "), Err(NAME_REQUIRED));
    assert_eq!(validate_name(&"é".repeat(60)), Ok("é".repeat(60)));
    assert_eq!(validate_name(&"é".repeat(61)), Err(NAME_TOO_LONG));
}

#[test]
fn a_name_is_one_line() {
    // Its lines are joined by a space, a tab is a space: the banner shows
    // the name on its first line.
    assert_eq!(
        validate_name(" Studio \r\n\r\n north\twing \n"),
        Ok("Studio north wing".to_owned())
    );
    assert_eq!(validate_name("\n\r\n"), Err(NAME_REQUIRED));
    // Counted as it is stored: 30, a space, 30.
    let two_lines = format!("{}\n{}", "é".repeat(30), "é".repeat(30));
    assert_eq!(validate_name(&two_lines), Err(NAME_TOO_LONG));
    let two_lines = format!("{}\n{}", "é".repeat(30), "é".repeat(29));
    assert_eq!(
        validate_name(&two_lines),
        Ok(format!("{} {}", "é".repeat(30), "é".repeat(29)))
    );
}

#[test]
fn the_form_says_what_the_plan_says() {
    assert_eq!(
        (NEW_WORKSPACE_LABEL, NAME_LABEL, RUNTIME_LABEL),
        ("New Workspace", "Name", "Runtime")
    );
    assert_eq!((CREATE_LABEL, CANCEL_LABEL), ("Create Workspace", "Cancel"));
    assert_eq!(
        (NAME_REQUIRED, NAME_TOO_LONG),
        ("Enter a name", "A name has at most 60 characters.")
    );
    assert_eq!(
        save_failed_text(&io::Error::other("the disk is full")),
        "Could not save the list of Workspaces: the disk is full"
    );
    assert_eq!(
        folder_failed_text(
            Path::new("/path/to/home/app-workspaces/x"),
            &io::Error::other("permission denied")
        ),
        "Could not create the folder /path/to/home/app-workspaces/x: permission denied"
    );
}

#[test]
fn a_hand_edited_name_is_shown_trimmed_on_one_line_and_cut_to_60_characters() {
    assert_eq!(shown_name("  Studio "), "Studio");
    assert_eq!(shown_name("Studio\n  north\r\nwing"), "Studio north wing");
    assert_eq!(shown_name(&"é".repeat(70)), "é".repeat(60));
    // Cut where a space would end it: no space is left at the end.
    assert_eq!(shown_name(&format!("{} x", "é".repeat(59))), "é".repeat(59));

    let long = format!("  Studio\nnorth {}  ", "é".repeat(60));
    let list = list_of(json!([
        {"id": "local", "name": "Local", "runtime": {"kind": "local"}},
        {"id": STUDIO, "name": long, "runtime": {"kind": "local"}},
        {"id": NEWER, "name": "\n\t", "runtime": {"kind": "orbital"}},
    ]));
    let names: Vec<String> = workspace_rows(&list, &WorkspaceId::local())
        .into_iter()
        .map(|row| row.name)
        .collect();
    let shown = format!("Studio north {}", "é".repeat(47));
    assert_eq!(shown.chars().count(), 60);
    assert_eq!(names, ["Local", shown.as_str(), NEWER]);
    // The list keeps the name as read: only what is shown changes.
    assert_eq!(list.entries()[1].name(), long);
}

#[test]
fn a_name_that_shows_as_nothing_shows_the_id() {
    // The file's check takes a name that is not blank once trimmed, as
    // control characters are not.
    let studio = id(STUDIO);
    assert_eq!(shown_name_or_id("  Studio\n", &studio), "Studio");
    assert_eq!(shown_name_or_id("\u{7}\u{1b}", &studio), STUDIO);
    assert_eq!(shown_name_or_id("", &studio), STUDIO);
    let list = list_of(json!([
        {"id": "local", "name": "Local", "runtime": {"kind": "local"}},
        {"id": STUDIO, "name": "\u{7}", "runtime": {"kind": "local"}},
    ]));
    assert_eq!(workspace_rows(&list, &studio)[1].name, STUDIO);
}

#[test]
fn the_row_menu_follows_the_open_workspace_and_local() {
    let list = list_of(json!([
        {"id": "local", "name": "Local", "runtime": {"kind": "local"}},
        {"id": STUDIO, "name": "Studio", "runtime": {"kind": "local"}},
        {"id": NEWER, "name": "build box", "runtime": {"kind": "orbital"}},
    ]));
    let [local, studio, newer] = list.entries() else {
        panic!("three entries: {:?}", list.entries());
    };
    let (local_id, studio_id) = (WorkspaceId::local(), id(STUDIO));
    assert_eq!(row_menu(local, &studio_id), menu(Some(true), None, None));
    assert_eq!(
        row_menu(local, &local_id),
        menu(Some(false), None, Some(OPEN_ANOTHER_FIRST))
    );
    assert_eq!(
        row_menu(studio, &local_id),
        menu(Some(true), Some(true), None)
    );
    assert_eq!(
        row_menu(studio, &studio_id),
        menu(Some(false), Some(false), Some(OPEN_ANOTHER_FIRST))
    );
    assert_eq!(row_menu(newer, &local_id), menu(None, Some(true), None));
    assert_eq!(row_menu(newer, &studio_id), menu(None, Some(true), None));
}

#[test]
fn the_remove_question_names_what_stays() {
    assert_eq!(remove_title("Studio"), "Remove Studio from this app?");
    assert_eq!(
        remove_local_text(Path::new("/path/to/folder")),
        "Its folder, /path/to/folder, stays on disk with its intents and chats. \
         Work it has queued keeps running until it is done."
    );
    assert_eq!(NEWER_REMOVE_TEXT, "Nothing on disk is deleted.");
    assert_eq!(edit_title("Studio"), "Edit Studio");
    assert_eq!(
        (EDIT_LABEL, REMOVE_LABEL, OPEN_ANOTHER_FIRST),
        ("Edit…", "Remove…", "Open another Workspace first.")
    );
    assert_eq!((SAVE_LABEL, REMOVE_BUTTON), ("Save", "Remove"));
}

// ---- The Workspace card ------------------------------------------------------

/// A link failure other than a version mismatch.
fn failed(message: &str) -> LinkFailure {
    LinkFailure::Other {
        message: message.into(),
        kind: LinkErrorKind::Unreachable,
    }
}

#[test]
fn the_card_says_where_the_workspace_runs_and_how_it_is() {
    let vm = card_vm(
        &Workspace::local(),
        &Connection::Connected,
        None,
        None,
        false,
    );
    assert_eq!(
        (vm.name.as_str(), vm.line.as_str(), vm.initial.as_str()),
        ("Local", "This computer", "L")
    );
    assert_eq!(vm.shown_line(), "Runtime: This computer");
    assert_eq!(vm.tooltip, "Local\nRuntime: This computer");
    assert_eq!(
        vm.a11y_label,
        "Workspace Local, Runtime: This computer, connected"
    );
    assert_eq!(vm.status, CardStatus::Connected);
    assert_eq!(
        card_status(&Connection::Reconnecting, Some(&failed("refused"))),
        CardStatus::Connecting
    );
    assert_eq!(
        card_status(
            &Connection::Connecting,
            Some(&LinkFailure::VersionMismatch {
                running: "0.0.9".into(),
                expected: "0.1.0".into()
            })
        ),
        CardStatus::Failed
    );
    assert_eq!(
        [
            card_dot(CardStatus::Connected).token,
            card_dot(CardStatus::Connecting).token,
            card_dot(CardStatus::Failed).token
        ],
        ["status-ok", "status-warn", "status-error"]
    );
}

#[test]
fn a_held_queue_is_said_in_the_cards_names() {
    let vm = card_vm(
        &Workspace::local(),
        &Connection::Connected,
        None,
        None,
        true,
    );
    assert!(vm.held);
    assert_eq!(
        vm.a11y_label,
        "Workspace Local, Runtime: This computer, connected, queue held"
    );
    assert_eq!(vm.runtime_a11y_label, "Runtime: This computer, queue held");
    // The line and the tooltip are as they were.
    assert_eq!(
        (vm.line.as_str(), vm.tooltip.as_str()),
        ("This computer", "Local\nRuntime: This computer")
    );
    let vm = card_vm(
        &Workspace::local(),
        &Connection::Connected,
        None,
        None,
        false,
    );
    assert!(!vm.held);
    assert_eq!(vm.runtime_a11y_label, "Runtime: This computer");
    // Each state's own word, as the card's name says it.
    assert_eq!(
        [
            card_status_text(CardStatus::Connected),
            card_status_text(CardStatus::Connecting),
            card_status_text(CardStatus::Failed),
        ],
        ["connected", "connecting", "not connected"]
    );
}

#[test]
fn the_card_says_each_state_of_the_connection() {
    let mismatch = LinkFailure::VersionMismatch {
        running: "0.0.9".into(),
        expected: "0.1.0".into(),
    };
    let label = |connection: Connection, failure: Option<&LinkFailure>| {
        card_vm(&Workspace::local(), &connection, failure, None, false).a11y_label
    };
    assert_eq!(
        label(Connection::Connecting, None),
        "Workspace Local, Runtime: This computer, connecting"
    );
    assert_eq!(
        label(Connection::Reconnecting, Some(&failed("refused"))),
        "Workspace Local, Runtime: This computer, connecting"
    );
    assert_eq!(
        label(Connection::Reconnecting, Some(&mismatch)),
        "Workspace Local, Runtime: This computer, not connected"
    );
    // Connected, a failure left over from before says nothing.
    assert_eq!(
        card_status(&Connection::Connected, Some(&mismatch)),
        CardStatus::Connected
    );
    for status in [
        CardStatus::Connected,
        CardStatus::Connecting,
        CardStatus::Failed,
    ] {
        let dot = card_dot(status);
        assert!(dot.filled && !dot.dimmed, "{status:?}: {dot:?}");
    }
}

#[test]
fn the_card_shows_a_hand_edited_name_on_one_line() {
    let studio = Workspace {
        id: id(STUDIO),
        name: format!("  Studio\nnorth {}  ", "é".repeat(300)),
        runtime: Runtime::Local,
    };
    let vm = card_vm(&studio, &Connection::Connected, None, None, false);
    let shown = format!("Studio north {}", "é".repeat(47));
    assert_eq!(vm.name, shown);
    assert_eq!(vm.initial, "S");
    assert_eq!(vm.tooltip, format!("{shown}\nRuntime: This computer"));
    assert_eq!(
        vm.a11y_label,
        format!("Workspace {shown}, Runtime: This computer, connected")
    );
    // Nothing of the name left: the id, as everywhere else.
    let blank = Workspace {
        name: "\u{7}".into(),
        ..studio
    };
    let vm = card_vm(&blank, &Connection::Connected, None, None, false);
    assert_eq!((vm.name.as_str(), vm.initial.as_str()), (STUDIO, "7"));
}

#[test]
fn the_card_menu_lists_the_workspaces_this_version_opens() {
    let list = list_of(json!([
        {"id": "local", "name": "Local", "runtime": {"kind": "local"}},
        {"id": STUDIO, "name": " Studio\nnorth ", "runtime": {"kind": "local"}},
        {"id": NEWER, "name": "build box", "runtime": {"kind": "orbital"}},
    ]));
    let choice = |id: &WorkspaceId, name: &str, checked: bool| CardChoiceVm {
        id: id.clone(),
        name: name.to_owned(),
        checked,
    };
    let (local, studio) = (WorkspaceId::local(), id(STUDIO));
    assert_eq!(
        card_choices(&list, &local),
        [
            choice(&local, "Local", true),
            choice(&studio, "Studio north", false)
        ]
    );
    assert_eq!(
        card_choices(&list, &studio),
        [
            choice(&local, "Local", false),
            choice(&studio, "Studio north", true)
        ]
    );
    assert_eq!(
        (NEW_WORKSPACE_ITEM, WORKSPACES_ITEM),
        ("New Workspace…", "Workspaces…")
    );
}

// ---- A Workspace on another machine -----------------------------------------

#[test]
fn every_remote_failure_has_its_sentence() {
    let t = |e| remote_failure_text("build box", "dev@build.example", &e);
    let ssh_failed = |line: &str| RemoteError::SshFailed {
        last_line: line.into(),
    };
    assert_eq!(
        t(RemoteError::SshMissing),
        "The ssh program was not found on this computer."
    );
    assert_eq!(
        t(ssh_failed("Connection timed out")),
        "SSH to dev@build.example failed: Connection timed out"
    );
    assert_eq!(
        t(ssh_failed("Host key verification failed.")),
        "SSH to dev@build.example failed: Host key verification failed. Run \"ssh dev@build.example\" once in a terminal to accept that machine's host key."
    );
    assert_eq!(
        t(ssh_failed(
            "dev@build.example: Permission denied (publickey)."
        )),
        "SSH to dev@build.example failed: dev@build.example: Permission denied (publickey). \
         SmithAgents uses your SSH keys and agent and never asks for a password. Check that \
         \"ssh dev@build.example\" works in a terminal without asking anything."
    );
    // A program that cannot be started is not a refused key: no hint.
    assert_eq!(
        t(ssh_failed(
            "ssh could not be started: Permission denied (os error 13)"
        )),
        "SSH to dev@build.example failed: ssh could not be started: Permission denied (os error 13)"
    );
    assert_eq!(
        t(RemoteError::SshTimedOut),
        "SSH to dev@build.example did not answer in time."
    );
    assert_eq!(
        t(RemoteError::NoCheck),
        "dev@build.example answered, but SmithAgents could not run its check there. It needs a \
         POSIX sh on that machine."
    );
    assert_eq!(
        t(RemoteError::NotInstalled),
        "SmithAgents is not installed on build box."
    );
    assert_eq!(
        t(RemoteError::Unusable),
        "The SmithAgents daemon on build box cannot be used by this app."
    );
    let v = |version: &str, protocol| DaemonVersion {
        version: version.into(),
        protocol,
    };
    assert_eq!(
        t(RemoteError::Older {
            running: v("0.1.0", 2),
            needed: v("0.1.0", 3)
        }),
        "build box runs an older SmithAgents daemon (0.1.0, protocol 2; this app needs 0.1.0, protocol 3)."
    );
    assert_eq!(
        t(RemoteError::Newer {
            running: v("0.1.0", 4),
            needed: v("0.1.0", 3)
        }),
        "build box runs a newer SmithAgents daemon (0.1.0, protocol 4; this app has 0.1.0, protocol 3). Update this app to open it."
    );
    // The daemon's log's last line on a second line; none, no second line.
    let did_not_start = |exit, log: &[&str]| RemoteError::DidNotStart {
        exit,
        log: log.iter().map(|line| line.to_string()).collect(),
    };
    assert_eq!(
        t(did_not_start(Some(1), &["starting", "boom: no database"])),
        "The daemon did not start on build box.\nboom: no database"
    );
    assert_eq!(
        t(did_not_start(None, &["still migrating"])),
        "The daemon did not start on build box.\nstill migrating"
    );
    assert_eq!(
        t(did_not_start(Some(127), &[])),
        "The daemon did not start on build box."
    );
    assert_eq!(
        t(RemoteError::PortInUse { port: 7443 }),
        "Port 7443 is already in use on build box. Choose another HTTPS port for this Workspace."
    );
    // Exit 4 for another reason: the port from the daemon's own line, which
    // follows on a second line.
    let cannot = "smithagentsd: could not listen on 192.0.2.1:7443: Cannot assign requested address (os error 49)";
    assert_eq!(
        t(did_not_start(Some(4), &["earlier", cannot])),
        format!(
            "The daemon on build box could not listen on port 7443. Choose another HTTPS port \
             for this Workspace.\n{cannot}"
        )
    );
    let cannot_v6 = "smithagentsd: could not listen on [::]:8443: Permission denied (os error 13)";
    assert_eq!(
        t(did_not_start(Some(4), &[cannot_v6])),
        format!(
            "The daemon on build box could not listen on port 8443. Choose another HTTPS port \
             for this Workspace.\n{cannot_v6}"
        )
    );
    // Exit 4 without the daemon's line: it did not start.
    assert_eq!(
        t(did_not_start(Some(4), &["boom"])),
        "The daemon did not start on build box.\nboom"
    );
    assert_eq!(t(RemoteError::NotAnswering { in_a_row: 1 }), "");
    assert_eq!(t(RemoteError::NotAnswering { in_a_row: 2 }), "");
    for in_a_row in [3, 4, 40] {
        assert_eq!(
            t(RemoteError::NotAnswering { in_a_row }),
            "The daemon on build box is not answering."
        );
    }
    assert_eq!(
        t(RemoteError::ForwardFailed {
            last_line: "channel 0: open failed".into()
        }),
        "The SSH port-forward to dev@build.example failed: channel 0: open failed"
    );
    assert_eq!(
        t(RemoteError::ForwardFailed {
            last_line: "Host key verification failed.".into()
        }),
        "The SSH port-forward to dev@build.example failed: Host key verification failed. Run \
         \"ssh dev@build.example\" once in a terminal to accept that machine's host key."
    );
    assert_eq!(
        t(RemoteError::BadAnswer(
            "the start printed no exit code or no log".into()
        )),
        "dev@build.example answered, but SmithAgents could not read the answer: the start \
         printed no exit code or no log"
    );
}

#[test]
fn every_copy_failure_has_its_sentence() {
    let t = |e| remote_failure_text("build box", "dev@build.example", &e);
    assert_eq!(
        t(RemoteError::CopyFailed {
            last_line: "tar: write error".into()
        }),
        "Copying the daemon to build box failed: tar: write error"
    );
    assert_eq!(
        t(RemoteError::CopyFailed {
            last_line: "the copy was cut short".into()
        }),
        "Copying the daemon to build box failed: the copy was cut short"
    );
    let needed = DaemonVersion {
        version: "0.1.0".into(),
        protocol: 5,
    };
    assert_eq!(
        t(RemoteError::WrongBundle {
            folder: "/path/to/daemons/linux-x86_64".into(),
            got: None,
            needed: needed.clone()
        }),
        "The daemon in /path/to/daemons/linux-x86_64 is not a program that machine can run; \
         this app needs smithagentsd 0.1.0 protocol 5."
    );
    assert_eq!(
        t(RemoteError::WrongBundle {
            folder: "/path/to/daemons/linux-x86_64".into(),
            got: Some("smithagentsd 0.1.0 protocol 99".into()),
            needed
        }),
        "The daemon in /path/to/daemons/linux-x86_64 is smithagentsd 0.1.0 protocol 99; this \
         app needs smithagentsd 0.1.0 protocol 5."
    );
    assert_eq!(
        t(RemoteError::DidNotStop),
        "The daemon on build box did not stop."
    );
}

#[test]
fn every_install_stop_has_its_sentence() {
    let t = |e| remote_failure_text("build box", "dev@build.example", &e);
    let no_bundle = |os: &str, arch: &str, folder: Option<&str>| RemoteError::NoBundle {
        os: os.into(),
        arch: arch.into(),
        folder: folder.map(Into::into),
    };
    assert_eq!(
        t(no_bundle(
            "linux",
            "x86_64",
            Some("/path/to/daemons/linux-x86_64")
        )),
        "There is no SmithAgents daemon for Linux x86_64 on this computer. Put smithagentsd for \
         that kind of machine in /path/to/daemons/linux-x86_64, then try again."
    );
    assert_eq!(
        t(no_bundle("Plan9", "x86_64", None)),
        "There is no SmithAgents daemon for Plan9 x86_64, a kind of machine SmithAgents does not \
         know."
    );
    assert_eq!(
        t(RemoteError::NoTar),
        "tar is not installed on build box. SmithAgents needs it to copy the daemon."
    );
    assert_eq!(
        t(RemoteError::NoRoom {
            free: 120_000_000,
            needed: 148_000_000
        }),
        "Only 120 MB free on build box; the daemon needs 148 MB."
    );
    assert_eq!(
        t(RemoteError::BadBundle {
            path: "/path/to/daemons/linux-x86_64".into(),
            reason: "plugins/x: is a link or a special file".into()
        }),
        "The daemon in /path/to/daemons/linux-x86_64 cannot be copied: plugins/x: is a link or a \
         special file"
    );
    assert_eq!(
        t(RemoteError::NotWritable),
        "The daemon's folder on build box cannot be written, so the daemon cannot be put there. \
         Choose another folder with Edit…, or make it writable there."
    );
    assert_eq!(
        t(RemoteError::ForeignBin),
        "The daemon's folder on build box has a bin folder that is not SmithAgents' own, so the \
         daemon cannot be put there. Choose another folder with Edit…."
    );
    // The other machine's words for its kind, bounded and cleaned.
    let hostile = format!("os\u{1b}[31m\u{202e}{}", "x".repeat(100));
    let text = t(no_bundle(&hostile, "arch\nnext", None));
    assert_eq!(
        text,
        format!(
            "There is no SmithAgents daemon for os [31m {}\u{2026} arch next, a kind of machine \
             SmithAgents does not know.",
            "x".repeat(23)
        )
    );
    // Their texts for logs name no path, and no word of the other machine.
    for e in [
        RemoteError::NoTar,
        no_bundle("linux", "x86_64", Some("/path/to/daemons/linux-x86_64")),
        RemoteError::BadBundle {
            path: "/path/to/daemons/linux-x86_64".into(),
            reason: "plugins/x: is a link or a special file".into(),
        },
        RemoteError::NotWritable,
        RemoteError::NoRoom {
            free: 120_000_000,
            needed: 148_000_000,
        },
        RemoteError::ForeignBin,
    ] {
        let log = e.to_string();
        for word in ["/path", "plugins", "linux", "x86_64"] {
            assert!(!log.contains(word), "{word} in {log}");
        }
    }
}

#[test]
fn a_kind_of_machine_is_named_as_people_know_it() {
    assert_eq!(machine_kind_text("linux", "x86_64"), "Linux x86_64");
    assert_eq!(machine_kind_text("linux", "aarch64"), "Linux aarch64");
    assert_eq!(machine_kind_text("macos", "aarch64"), "macOS aarch64");
    assert_eq!(machine_kind_text("macos", "x86_64"), "macOS x86_64");
    assert_eq!(machine_kind_text("freebsd", "riscv64"), "freebsd riscv64");
    let long = "y".repeat(40);
    assert_eq!(
        machine_kind_text(&long, &long),
        format!("{}\u{2026} {}\u{2026}", "y".repeat(31), "y".repeat(31))
    );
    // A word with nothing left of it is not left out.
    assert_eq!(machine_kind_text("", "\u{7}"), "unknown unknown");
}

#[test]
fn a_size_is_whole_megabytes_then_whole_gigabytes() {
    for (bytes, text) in [
        (0, "1 MB"),
        (1, "1 MB"),
        (999_999, "1 MB"),
        (1_000_000, "1 MB"),
        (1_499_999, "1 MB"),
        (1_500_000, "2 MB"),
        (48_000_000, "48 MB"),
        (850_000_000, "850 MB"),
        (999_499_999, "999 MB"),
        (999_500_000, "1 GB"),
        (1_000_000_000, "1 GB"),
        (1_499_999_999, "1 GB"),
        (1_500_000_000, "2 GB"),
        (12_000_000_000, "12 GB"),
        (u64::MAX, "18446744074 GB"),
    ] {
        assert_eq!(size_text(bytes), text, "{bytes}");
    }
}

/// The not-enough-room sentence rounds the free space down and what the
/// daemon needs up, so the two figures never read the same while there is
/// less free than needed.
#[test]
fn the_room_sentence_never_shows_one_figure_twice() {
    let t = |free, needed| {
        remote_failure_text(
            "build box",
            "dev@build.example",
            &RemoteError::NoRoom { free, needed },
        )
    };
    for (free, needed, text) in [
        (
            120_000_000,
            148_000_000,
            "Only 120 MB free on build box; the daemon needs 148 MB.",
        ),
        (
            147_999_999,
            148_000_000,
            "Only 147 MB free on build box; the daemon needs 148 MB.",
        ),
        (
            147_000_000,
            148_000_001,
            "Only 147 MB free on build box; the daemon needs 149 MB.",
        ),
        // Each to the nearest, both read 2 GB.
        (
            1_500_000_000,
            2_400_000_000,
            "Only 1 GB free on build box; the daemon needs 3 GB.",
        ),
        // Under 1 MB free.
        (
            999_999,
            148_000_000,
            "Only 0 MB free on build box; the daemon needs 148 MB.",
        ),
        // About the edge of the units: never "1000 MB", never "0 GB".
        (
            999_999_999,
            1_000_000_000,
            "Only 999 MB free on build box; the daemon needs 1 GB.",
        ),
        (
            999_000_001,
            999_999_999,
            "Only 999 MB free on build box; the daemon needs 1 GB.",
        ),
    ] {
        assert_eq!(t(free, needed), text, "{free} {needed}");
    }

    // Each power of ten, each edge of a unit and of rounding to the
    // nearest, the edge of the figure rounded up into GB (999 MB), and the
    // least a daemon needs (100 MB): one below, at, and one above, for both
    // figures.
    let mut edges = vec![
        500_000,
        100_000_000,
        500_000_000,
        999_000_000,
        999_500_000,
        u64::MAX,
    ];
    edges.extend((0..=19).map(|power| 10u64.pow(power)));
    let mut sizes: Vec<u64> = edges
        .iter()
        .flat_map(|edge| [edge.saturating_sub(1), *edge, edge.saturating_add(1)])
        .collect();
    sizes.sort_unstable();
    sizes.dedup();
    for &free in &sizes {
        for &needed in sizes.iter().filter(|needed| free < **needed) {
            let text = t(free, needed);
            let rest = text.strip_prefix("Only ").unwrap();
            let (shown_free, rest) = rest
                .split_once(" free on build box; the daemon needs ")
                .unwrap();
            let shown_needed = rest.strip_suffix('.').unwrap();
            assert_ne!(shown_free, shown_needed, "{text}");
            assert!(bytes_shown(shown_free) <= u128::from(free), "{text}");
            assert!(bytes_shown(shown_needed) >= u128::from(needed), "{text}");
        }
    }
}

/// The bytes a figure of the room sentence stands for: `<n> MB` below 1000,
/// or `<n> GB` from 1.
fn bytes_shown(figure: &str) -> u128 {
    let (number, unit) = figure.split_once(' ').unwrap();
    let number: u128 = number.parse().unwrap();
    match unit {
        "MB" => {
            assert!(number < 1000, "{figure}");
            number * 1_000_000
        }
        "GB" => {
            assert!(number >= 1, "{figure}");
            number * 1_000_000_000
        }
        other => panic!("{other} in {figure}"),
    }
}

/// The port-forward signs in on a connection of its own (no shared
/// connection): its sentence names the command that tests exactly that.
#[test]
fn a_refused_port_forward_says_what_to_try() {
    let text = remote_failure_text(
        "build box",
        "dev@build.example",
        &RemoteError::ForwardFailed {
            last_line: "dev@build.example: Permission denied (publickey).".into(),
        },
    );
    assert_eq!(
        text,
        "The SSH port-forward to dev@build.example failed: dev@build.example: Permission denied \
         (publickey). The port-forward signs in on a connection of its own: check that \"ssh -o \
         ControlMaster=no -o ControlPath=none dev@build.example true\" works in a terminal \
         without asking anything."
    );
}

// ---- A Workspace on another machine: the form and the page ---------------------

fn build_example() -> SshRuntime {
    SshRuntime::new(Destination::parse("dev@build.example").unwrap())
}

#[test]
fn the_ssh_fields_refuse_with_the_designs_sentences() {
    assert_eq!(validate_destination(" "), Err(DESTINATION_REQUIRED));
    assert_eq!(validate_destination(""), Err(DESTINATION_REQUIRED));
    assert_eq!(
        validate_destination("-oProxyCommand=x"),
        Err(DESTINATION_INVALID)
    );
    assert_eq!(
        validate_destination("dev@build example"),
        Err(DESTINATION_INVALID)
    );
    assert_eq!(validate_destination("dev@-x"), Err(DESTINATION_INVALID));
    assert_eq!(validate_destination("dev@"), Err(DESTINATION_INVALID));
    assert_eq!(
        validate_destination(&"b".repeat(256)),
        Err(DESTINATION_TOO_LONG)
    );
    assert_eq!(
        validate_destination(" dev@build.example "),
        Ok(Destination::parse("dev@build.example").unwrap()),
        "trimmed"
    );
    assert_eq!(
        validate_destination("build-box"),
        Ok(Destination::parse("build-box").unwrap()),
        "a Host of the SSH configuration"
    );

    assert_eq!(validate_port("", true), Ok(None));
    assert_eq!(validate_port("  ", true), Ok(None));
    for p in ["0", "65536", "x", "-1", "22.5"] {
        assert_eq!(validate_port(p, true), Err(PORT_INVALID), "{p}");
        assert_eq!(validate_port(p, false), Err(PORT_INVALID), "{p}");
    }
    assert_eq!(validate_port("", false), Err(PORT_INVALID));
    assert_eq!(validate_port(" 2222 ", true), Ok(Some(2222)));
    assert_eq!(validate_port("65535", false), Ok(Some(65535)));
    assert_eq!(validate_port("1", false), Ok(Some(1)));

    // RemoteHome's own refusals, each with its sentence.
    for h in ["relative", "~user", "", "  ", ".smithagents"] {
        assert_eq!(validate_remote_home(h), Err(HOME_INVALID), "{h:?}");
    }
    for h in ["~/it's", "~/wow!", "/path/to/a\\b", "~/two\nlines", "it's"] {
        assert_eq!(
            validate_remote_home(h),
            Err(HOME_CHARACTERS_INVALID),
            "{h:?}"
        );
    }
    assert_eq!(
        validate_remote_home(&format!("/{}", "d".repeat(1024))),
        Err(HOME_TOO_LONG)
    );
    assert_eq!(
        validate_remote_home(" ~/.smithagents "),
        Ok(RemoteHome::parse("~/.smithagents").unwrap())
    );
    assert_eq!(
        validate_remote_home("/path/to/a folder"),
        Ok(RemoteHome::parse("/path/to/a folder").unwrap())
    );

    assert_eq!(validate_listen("0.0.0.0"), Ok("0.0.0.0".parse().unwrap()));
    assert_eq!(validate_listen(" :: "), Ok("::".parse().unwrap()));
    for l in ["", "nowhere", "0.0.0.0:7443", "256.0.0.1"] {
        assert_eq!(validate_listen(l), Err(LISTEN_INVALID), "{l:?}");
    }

    assert_eq!(validate_address(" "), Ok(None));
    assert_eq!(
        validate_address(" build.example "),
        Ok(Some("build.example".to_owned()))
    );
    assert_eq!(
        validate_address("10.0.0.7"),
        Ok(Some("10.0.0.7".to_owned()))
    );
    for a in ["-x", "dev@build.example", "build example"] {
        assert_eq!(validate_address(a), Err(ADDRESS_INVALID), "{a:?}");
    }

    // The sentences, as the design and the plan word them.
    assert_eq!(DESTINATION_REQUIRED, "Enter an SSH destination");
    assert_eq!(
        DESTINATION_INVALID,
        "An SSH destination is user@host or a host name, without spaces."
    );
    assert_eq!(PORT_INVALID, "Enter a port from 1 to 65535");
    assert_eq!(
        HOME_INVALID,
        "Enter an absolute path, or one that starts with ~/"
    );
    assert_eq!(
        HOME_CHARACTERS_INVALID,
        "Enter a path without a single quote, a backslash, an exclamation mark or a line break."
    );
    assert_eq!(LISTEN_INVALID, "Enter an IP address, such as 0.0.0.0.");
    assert_eq!(ADDRESS_INVALID, "Enter a host name or an IP address.");

    let ssh = build_example();
    assert_eq!(
        remove_ssh_text(&ssh),
        "The daemon and everything in ~/.smithagents on dev@build.example stay as they are. \
         The daemon keeps running there until you stop it."
    );
}

#[test]
fn the_form_has_the_designs_labels_and_texts() {
    assert_eq!(RUNTIME_LABEL, "Runtime");
    assert_eq!(
        (THIS_COMPUTER, ANOTHER_MACHINE),
        ("This computer", "Another machine, over SSH")
    );
    assert_eq!(
        (DESTINATION_LABEL, DESTINATION_PLACEHOLDER),
        ("SSH destination", "user@host")
    );
    assert_eq!(
        DESTINATION_HELP,
        "What you would type after \"ssh\": user@host, or a Host from your SSH config. \
         SmithAgents uses your SSH keys and agent. It never asks for a password and stores none."
    );
    assert_eq!(SSH_PORT_LABEL, "SSH port");
    assert_eq!(HOME_LABEL, "Folder on that machine");
    assert_eq!(
        HOME_HELP,
        "SmithAgents keeps the daemon, its database and agent worktrees here."
    );
    assert_eq!(CONNECTION_LABEL, "Connection");
    assert_eq!(
        HTTPS_CHOICE,
        "HTTPS, with an SSH port-forward when the port cannot be reached"
    );
    assert_eq!(
        HTTPS_HELP,
        "The daemon listens on this port on every network address of that machine (0.0.0.0) \
         unless you change Listen address. It answers nothing without this Workspace's token."
    );
    assert_eq!(HTTPS_PORT_LABEL, "HTTPS port");
    assert_eq!(FORWARD_CHOICE, "Always an SSH port-forward");
    assert_eq!(
        FORWARD_HELP,
        "From its next start, the daemon opens no network port. It depends on the SSH \
         connection staying up."
    );
    assert_eq!(ADVANCED_LABEL, "Advanced");
    assert_eq!(LISTEN_LABEL, "Listen address");
    assert_eq!(ADDRESS_LABEL, "Address this computer connects to");
    assert_eq!(ADDRESS_PLACEHOLDER, "the SSH host");
}

#[test]
fn an_ssh_workspace_is_listed_by_its_destination() {
    let list = list_of(json!([
        {"id": "local", "name": "Local", "runtime": {"kind": "local"}},
        {"id": STUDIO, "name": "build box", "runtime": {"kind": "ssh",
            "destination": "dev@build.example", "port": null, "home": "~/.smithagents",
            "data_path": "auto", "https_port": 7443, "https_listen": "0.0.0.0",
            "https_address": null}},
    ]));
    let ssh = build_example();
    assert_eq!(
        runtime_line(&Runtime::Ssh(ssh.clone())),
        "dev@build.example"
    );
    assert_eq!(runtime_line(&Runtime::Local), "This computer");
    let rows = workspace_rows(&list, &WorkspaceId::local());
    assert_eq!(
        rows[1],
        row(
            &id(STUDIO),
            "build box",
            ("dev@build.example", Some(Runtime::Ssh(ssh.clone()))),
            (false, Some("Open")),
            menu(Some(true), Some(true), None)
        )
    );
    let workspace = Workspace {
        id: id(STUDIO),
        name: "build box".into(),
        runtime: Runtime::Ssh(ssh),
    };
    let vm = card_vm(&workspace, &Connection::Connected, None, None, false);
    assert_eq!(vm.line, "dev@build.example");
    assert_eq!(vm.tooltip, "build box\nRuntime: dev@build.example");
}

#[test]
fn an_ssh_entry_this_version_cannot_read_has_its_own_line_and_only_remove() {
    let list = list_of(json!([
        {"id": "local", "name": "Local", "runtime": {"kind": "local"}},
        {"id": STUDIO, "name": "build box", "runtime": {"kind": "ssh",
            "destination": "dev@build.example", "port": 0, "home": "~/.smithagents",
            "data_path": "auto", "https_port": 7443, "https_listen": "0.0.0.0",
            "https_address": null}},
        {"id": NEWER, "name": "far", "runtime": {"kind": "orbital"}},
    ]));
    assert_eq!(
        UNREADABLE_TEXT,
        "This version of SmithAgents cannot read this Workspace."
    );
    let rows = workspace_rows(&list, &WorkspaceId::local());
    assert_eq!(
        rows[1],
        row(
            &id(STUDIO),
            "build box",
            (UNREADABLE_TEXT, None),
            (false, None),
            menu(None, Some(true), None)
        )
    );
    // An unknown kind keeps its own sentence.
    assert_eq!(rows[2].line, NEWER_KIND_TEXT);
    let choices: Vec<WorkspaceId> = card_choices(&list, &WorkspaceId::local())
        .into_iter()
        .map(|choice| choice.id)
        .collect();
    assert_eq!(choices, [WorkspaceId::local()], "neither is offered");
}

/// `build box`, a Workspace on `dev@build.example`.
fn build_box() -> Workspace {
    Workspace {
        id: id(STUDIO),
        name: "build box".into(),
        runtime: Runtime::Ssh(build_example()),
    }
}

#[test]
fn the_card_says_how_a_remote_workspace_is_reached() {
    let ssh_ws = build_box();
    let https = PathInUse::Https {
        host: "build.example".into(),
        port: 7443,
    };
    let vm = card_vm(&ssh_ws, &Connection::Connected, None, Some(&https), false);
    assert_eq!(vm.line, "dev@build.example · HTTPS");
    assert_eq!(vm.tooltip, "build box\nRuntime: dev@build.example · HTTPS");
    assert_eq!(vm.reason, None, "HTTPS needs no reason");
    assert_eq!(
        vm.a11y_label,
        "Workspace build box, Runtime: dev@build.example · HTTPS, connected"
    );
    assert_eq!(vm.runtime_a11y_label, "Runtime: dev@build.example · HTTPS");

    let fwd = PathInUse::PortForward(ForwardReason::Unreachable {
        host: "build.example".into(),
        port: 7443,
    });
    let vm = card_vm(&ssh_ws, &Connection::Connected, None, Some(&fwd), false);
    assert_eq!(vm.line, "dev@build.example · SSH port-forward");
    // The reason is said once, by the runtime's popover and its line's
    // description: not by the tooltip on the name.
    assert_eq!(
        vm.tooltip,
        "build box\nRuntime: dev@build.example · SSH port-forward"
    );
    assert_eq!(
        vm.reason.as_deref(),
        Some("Port 7443 on build.example cannot be reached from this computer.")
    );
    assert_eq!(
        vm.a11y_label,
        "Workspace build box, Runtime: dev@build.example · SSH port-forward, connected"
    );
    assert_eq!(
        vm.runtime_a11y_label,
        "Runtime: dev@build.example · SSH port-forward"
    );

    // Not connected: only the destination, and no reason of a path that
    // may be gone.
    for (connection, failure) in [
        (Connection::Reconnecting, None),
        (Connection::Connecting, None),
        (
            Connection::Reconnecting,
            Some(LinkFailure::Stopped {
                message: "SmithAgents is not installed on build box.".into(),
                kind: LinkErrorKind::NotInstalled,
            }),
        ),
    ] {
        for path in [Some(&https), Some(&fwd), None] {
            let vm = card_vm(&ssh_ws, &connection, failure.as_ref(), path, false);
            assert_eq!(vm.line, "dev@build.example", "{connection:?} {path:?}");
            assert_eq!(vm.tooltip, "build box\nRuntime: dev@build.example");
            assert_eq!(vm.reason, None, "{connection:?} {path:?}");
            assert_eq!(vm.runtime_a11y_label, "Runtime: dev@build.example");
        }
    }
    assert_eq!(
        card_vm(
            &ssh_ws,
            &Connection::Reconnecting,
            None,
            Some(&https),
            false
        )
        .line,
        "dev@build.example"
    );
    // Connected before the link has said its path: the destination.
    assert_eq!(
        card_vm(&ssh_ws, &Connection::Connected, None, None, false).line,
        "dev@build.example"
    );
    // A Workspace on this computer has no path to say.
    let vm = card_vm(
        &Workspace::local(),
        &Connection::Connected,
        None,
        Some(&fwd),
        false,
    );
    assert_eq!(
        (vm.line.as_str(), vm.tooltip.as_str()),
        ("This computer", "Local\nRuntime: This computer")
    );
    assert_eq!(vm.reason, None);
    assert_eq!(vm.runtime_a11y_label, "Runtime: This computer");

    assert_eq!(
        forward_reason_text(
            "build box",
            &ForwardReason::Impostor {
                host: "build.example".into(),
                port: 7443
            }
        ),
        "Port 7443 on build.example is answered by something other than this Workspace's daemon."
    );
    assert_eq!(
        forward_reason_text(
            "build box",
            &ForwardReason::Always {
                still_listens: None
            }
        ),
        "This Workspace always uses an SSH port-forward."
    );
    // The Workspace always uses the forward while its daemon, started with
    // HTTPS, still listens there: said under the reason, with the port read
    // over SSH and nothing else of that machine.
    for (still_listens, said) in [
        (
            Some(7443),
            Some(
                "Its daemon still listens for HTTPS on port 7443, as it was started. Stop it on \
                 that machine to close the port.",
            ),
        ),
        (None, None),
    ] {
        let always = PathInUse::PortForward(ForwardReason::Always { still_listens });
        let vm = card_vm(&ssh_ws, &Connection::Connected, None, Some(&always), false);
        assert_eq!(
            vm.reason.as_deref(),
            Some("This Workspace always uses an SSH port-forward.")
        );
        assert_eq!(vm.still_listens.as_deref(), said);
        assert_eq!(vm.line, "dev@build.example · SSH port-forward");
        // Not connected: neither.
        let vm = card_vm(
            &ssh_ws,
            &Connection::Reconnecting,
            None,
            Some(&always),
            false,
        );
        assert_eq!((vm.reason, vm.still_listens), (None, None));
    }
    // No other path says it.
    for path in [&https, &fwd] {
        let vm = card_vm(&ssh_ws, &Connection::Connected, None, Some(path), false);
        assert_eq!(vm.still_listens, None, "{path:?}");
    }
    assert_eq!(
        forward_reason_text(
            "build box",
            &ForwardReason::Unreachable {
                host: "build.example".into(),
                port: 7443
            }
        ),
        "Port 7443 on build.example cannot be reached from this computer."
    );
    assert_eq!(
        forward_reason_text(
            "build box",
            &ForwardReason::Proxied {
                host: "build.example".into()
            }
        ),
        "build.example is reached through another machine, so this Workspace uses an SSH \
         port-forward."
    );
    assert_eq!(
        forward_reason_text("build box", &ForwardReason::NoHttps),
        "The daemon on build box was started without HTTPS. It uses HTTPS after its next start."
    );
    // The reason names the Workspace as shown.
    let renamed = Workspace {
        name: " north\nbox ".into(),
        ..build_box()
    };
    let no_https = PathInUse::PortForward(ForwardReason::NoHttps);
    assert_eq!(
        card_vm(
            &renamed,
            &Connection::Connected,
            None,
            Some(&no_https),
            false
        )
        .reason
        .as_deref(),
        Some(
            "The daemon on north box was started without HTTPS. It uses HTTPS after its next \
             start."
        )
    );

    assert_eq!(
        repo_path_label("build box", true),
        "Repository path on build box"
    );
    assert_eq!(repo_path_label("Local", false), "Repository path");
    assert_eq!(repo_path_label("Local", false), REPO_PATH_LABEL);
}
