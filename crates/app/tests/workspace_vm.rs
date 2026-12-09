//! The start page's texts and Workspaces ([`workspace_rows`]): one card per
//! Workspace, the open one saying "Back to it", one whose first runtime this
//! version cannot use with no way to open it, and one row per runtime; each
//! Workspace's menu ([`workspace_menu`]) and the menu of the runtime this
//! version uses; the question before a remove ([`remove_text`]); how a name
//! is checked ([`validate_name`]) and shown ([`shown_name`]); the Workspace
//! card ([`card_vm`]) and its menu ([`card_choices`]). Pure: no GPUI. Every
//! list is read from a scratch app home.

use std::fs;
use std::io;
use std::path::Path;

use serde_json::{json, Value};
use smithagents_app::link::{LinkErrorKind, LinkFailure};
use smithagents_app::model::Connection;
use smithagents_app::view_models::{
    connection_banner, BannerSeverity, BannerVm, NOT_CONNECTED_TEXT,
};
use smithagents_app::views::settings::REPO_PATH_LABEL;
use smithagents_app::workspace_vm::card_with_sign_ins;
use smithagents_app::workspace_vm::{
    add_runtime_title, place_refused_text, FormField, ADD_RUNTIME_BUTTON, ADD_RUNTIME_ITEM,
    FIRST_RUNTIME_CAPTION, MAX_RUNTIMES_TEXT, MORE_RUNTIMES_LATER_TEXT, THIS_COMPUTER_TAKEN_TEXT,
};
use smithagents_app::workspace_vm::{
    back_label, card_choices, card_dot, card_status, card_status_text, card_vm as card_vm_at,
    edit_title, entry_shown_name, folder_failed_text, kept_shown_name, name_to_store,
    no_runtime_left_text, other_shown_names, remote_failure_text, remove_folders_text,
    remove_local_text, remove_runtime_text, remove_runtime_title, remove_ssh_text, remove_text,
    remove_title, rename_title, runtime_default_name, runtime_in_sentence, runtime_menu_label,
    runtime_name_refused, runtime_name_taken, runtime_name_to_store, runtime_shown_name,
    runtime_to_show, save_failed_text, selector_vm, shown_name, shown_name_or_id, shown_names,
    validate_address, validate_destination, validate_listen, validate_name, validate_port,
    validate_remote_home, validate_runtime_name, with_folders_text, workspace_menu,
    workspace_menu_label, workspace_rows as workspace_rows_at, CardChoiceVm, CardStatus,
    RuntimeMenuVm, RuntimeRowVm, WorkspaceMenuVm, WorkspaceRowVm, ADDRESS_INVALID, ADDRESS_LABEL,
    ADDRESS_PLACEHOLDER, ADVANCED_LABEL, ANOTHER_MACHINE, BACK_TO_IT_LABEL, CANCEL_LABEL,
    CONNECTION_LABEL, CREATE_LABEL, DESTINATION_HELP, DESTINATION_INVALID, DESTINATION_LABEL,
    DESTINATION_PLACEHOLDER, DESTINATION_REQUIRED, DESTINATION_TOO_LONG, EDIT_LABEL,
    FORWARD_CHOICE, FORWARD_HELP, HOME_CHARACTERS_INVALID, HOME_HELP, HOME_INVALID, HOME_LABEL,
    HOME_TOO_LONG, HTTPS_CHOICE, HTTPS_HELP, HTTPS_PORT_LABEL, LAST_RUNTIME_TEXT, LISTEN_INVALID,
    LISTEN_LABEL, NAME_LABEL, NAME_REQUIRED, NAME_TOO_LONG, NEWER_KIND_TEXT, NEWER_REMOVE_TEXT,
    NEW_WORKSPACE_ITEM, NEW_WORKSPACE_LABEL, OPEN_ANOTHER_FIRST, OPEN_LABEL, PAGE_INTRO,
    PAGE_TITLE, PORT_INVALID, REMOVE_BUTTON, REMOVE_LABEL, RENAME_LABEL, RUNTIMES_CAPTION,
    RUNTIMES_ITEM, RUNTIME_LABEL, RUNTIME_NAME_LABEL, SAVE_LABEL, SHOW_ANOTHER_FIRST,
    SSH_PORT_LABEL, THIS_COMPUTER, THIS_COMPUTER_IN_SENTENCE, UNREADABLE_TEXT, WORKSPACES_ITEM,
};
use smithagents_app::workspace_vm::{
    connected_text, daemon_version_text, CardVm, CARD_NOT_CONNECTED_TEXT, CONNECTED_TEXT,
    CONNECTING_TEXT, FORWARD_CONNECTED_TEXT, RECONNECTING_TEXT,
};
use smithagents_app::workspace_vm::{
    forward_reason_text, isolation_push, machine_kind_text, repo_path_label, size_text,
};
use smithagents_app::workspaces::{
    workspace_folder, Place, PlaceRefused, Runtime, RuntimeEntry, RuntimeId, RuntimeRef,
    SignInFolders, SshRuntime, Workspace, WorkspaceId, WorkspaceList, WorkspacesStore,
    MAX_RUNTIMES, WORKSPACES_FILE,
};
use smithagents_client::remote::{Destination, ForwardReason, PathInUse, RemoteError, RemoteHome};
use smithagents_core::agent::Isolation;
use smithagents_core::daemon::DaemonVersion;
use smithagents_core::intent::{AgentDefaults, IsolationSettings};
use smithagents_core::sandbox::SandboxKind;
use smithagents_core::{PROTOCOL, VERSION};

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

/// The app home the rows are made with: only the question before a remove
/// names it.
const HOME: &str = "/path/to/home";

/// [`card_vm_at`] for the runtime the shell shows being the Workspace's first
/// usable one, which every card of these tests is of.
fn card_vm(
    workspace: &Workspace,
    runtime: &str,
    connection: &Connection,
    banner: Option<&BannerVm>,
    path: Option<&PathInUse>,
    held: bool,
) -> CardVm {
    let shown = first_shown(workspace);
    card_vm_at(workspace, &shown, runtime, connection, banner, path, held)
}

/// [`workspace_rows_at`] for the runtime the open Workspace's shell shows
/// being its first usable one, which every list of these tests is of.
fn workspace_rows(list: &WorkspaceList, open: &WorkspaceId, home: &Path) -> Vec<WorkspaceRowVm> {
    let shown = list
        .get(open)
        .map_or_else(|| RuntimeId::of_workspace(open), first_shown);
    workspace_rows_at(list, open, &shown, home)
}

/// The id of the first runtime of `workspace` this version can use.
fn first_shown(workspace: &Workspace) -> RuntimeId {
    workspace.first_usable().map_or_else(
        || RuntimeId::of_workspace(&workspace.id),
        |it| it.id.clone(),
    )
}

/// The card of Workspace `id`, named `name` (as shown, and in the Rename
/// form), with one runtime, `runtime`.
fn row(
    id: &WorkspaceId,
    name: &str,
    (is_open, open_label): (bool, Option<&'static str>),
    menu: WorkspaceMenuVm,
    mut runtime: RuntimeRowVm,
    remove_text: String,
) -> WorkspaceRowVm {
    // The runtime the shell shows is the open Workspace's usable one.
    runtime.is_shown = is_open && runtime.runtime.is_some();
    let has_this_computer = runtime
        .runtime
        .as_ref()
        .is_some_and(|it| it.place == Place::ThisComputer);
    // Its only runtime is never removed: no `Remove…` in the built-in
    // Workspace's menu, a disabled one under its line in any other.
    if id.is_local() {
        runtime.menu.remove = None;
        runtime.menu.reason = None;
    } else {
        runtime.menu.remove = Some(false);
        runtime.menu.reason = Some(LAST_RUNTIME_TEXT);
    }
    runtime.remove_title = remove_runtime_title(&runtime.shown, name);
    runtime.local_folder = has_this_computer.then(|| workspace_folder(Path::new(HOME), id));
    runtime.remove_text = match &runtime.runtime {
        Some(it) => remove_runtime_text(
            &RuntimeEntry::Known(it.clone()),
            &workspace_folder(Path::new(HOME), id),
        ),
        None => NEWER_REMOVE_TEXT.to_owned(),
    };
    WorkspaceRowVm {
        id: id.clone(),
        name: name.to_owned(),
        edit_name: name.to_owned(),
        is_open,
        open_label,
        menu,
        runtimes_caption: None,
        runtimes: vec![runtime],
        remove_text,
        local_folder: has_this_computer.then(|| workspace_folder(Path::new(HOME), id)),
        has_this_computer,
    }
}

/// A Workspace's menu: `Rename…` (enabled or not), `Remove…` (`None`: not
/// in it; `Some(enabled)`), and the line above them.
fn menu(rename: bool, remove: Option<bool>, reason: Option<&'static str>) -> WorkspaceMenuVm {
    WorkspaceMenuVm {
        rename,
        remove,
        reason,
        add_runtime: true,
        add_reason: None,
    }
}

/// The one runtime of a Workspace, which this version uses: shown as
/// `shown`, its line `line`, and its menu's `Edit…` (enabled or not) under
/// `reason`, with the daemon's items when it is on another machine.
fn in_use(
    shown: &str,
    line: &str,
    runtime: Runtime,
    (edit, reason): (bool, Option<&'static str>),
) -> RuntimeRowVm {
    let daemon = matches!(runtime.place, Place::Ssh(_));
    RuntimeRowVm {
        key: runtime.id.to_string(),
        target: RuntimeRef::Id(runtime.id.clone()),
        shown: shown.to_owned(),
        line: line.to_owned(),
        note: None,
        runtime: Some(runtime),
        is_shown: false,
        menu: RuntimeMenuVm {
            edit,
            remove: None,
            reason,
            daemon,
        },
        others: Vec::new(),
        remove_title: String::new(),
        remove_text: String::new(),
        local_folder: None,
    }
}

/// The one runtime of Workspace `workspace`, which this version cannot use
/// (it took the Workspace's id): its sentence is its line, and its menu has
/// no item.
fn kept(workspace: &WorkspaceId, line: &str) -> RuntimeRowVm {
    RuntimeRowVm {
        key: workspace.to_string(),
        target: RuntimeRef::Id(RuntimeId::of_workspace(workspace)),
        shown: "Runtime 1".to_owned(),
        line: line.to_owned(),
        note: None,
        runtime: None,
        is_shown: false,
        menu: runtime_menu(false, None, false),
        others: Vec::new(),
        remove_title: String::new(),
        remove_text: String::new(),
        local_folder: None,
    }
}

/// The question's text for Workspace `id` with one runtime on this computer.
fn stays_here(id: &WorkspaceId) -> String {
    remove_local_text(&workspace_folder(Path::new(HOME), id))
}

#[test]
fn the_rows_say_which_workspace_is_open_and_which_cannot_be() {
    let list = list_of(json!([
        {"id": "local", "name": "Local", "runtime": {"kind": "local"}},
        {"id": STUDIO, "name": "Studio", "runtime": {"kind": "local"}},
        {"id": NEWER, "name": "build box", "runtime": {"kind": "orbital"}},
        {"id": BLANK, "name": "Lab", "runtime": {"kind": "local", "name": "Laptop"}},
    ]));
    let (local, studio, newer) = (WorkspaceId::local(), id(STUDIO), id(NEWER));
    let lab = id(BLANK);
    let here = |id: &WorkspaceId| Runtime::first_of(id, Place::ThisComputer);
    let laptop = Runtime {
        name: Some("Laptop".into()),
        ..here(&lab)
    };
    let home = Path::new(HOME);
    assert_eq!(
        workspace_rows(&list, &studio, home),
        vec![
            row(
                &local,
                "Local",
                (false, Some("Open")),
                menu(true, None, None),
                in_use(
                    "This computer",
                    "Runtime: This computer",
                    here(&local),
                    (true, None)
                ),
                remove_local_text(home)
            ),
            row(
                &studio,
                "Studio",
                (true, Some("Back to it")),
                menu(true, Some(false), Some(OPEN_ANOTHER_FIRST)),
                in_use(
                    "This computer",
                    "Runtime: This computer",
                    here(&studio),
                    (true, None)
                ),
                stays_here(&studio)
            ),
            row(
                &newer,
                "build box",
                (false, None),
                menu(true, Some(true), None),
                kept(&newer, "Needs a newer SmithAgents"),
                NEWER_REMOVE_TEXT.to_owned()
            ),
            row(
                &lab,
                "Lab",
                (false, Some("Open")),
                menu(true, Some(true), None),
                in_use(
                    "Laptop",
                    "Runtime: Laptop · This computer",
                    laptop,
                    (true, None)
                ),
                stays_here(&lab)
            ),
        ]
    );
    // A runtime's row says it after the word; one of a newer kind, its own
    // sentence alone; a named runtime, its name and its default.
    let rows = workspace_rows(&list, &studio, home);
    assert_eq!(
        [
            rows[0].runtimes[0].line.as_str(),
            rows[2].runtimes[0].line.as_str(),
            rows[3].runtimes[0].line.as_str()
        ],
        [
            "Runtime: This computer",
            "Needs a newer SmithAgents",
            "Runtime: Laptop · This computer"
        ]
    );
    // The card shows a named first runtime by its name too, its default
    // under it in the popover.
    let vm = card_vm(
        &list.workspaces()[3],
        "Laptop",
        &Connection::Connected,
        None,
        None,
        false,
    );
    assert_eq!(
        (vm.runtime_line.as_str(), vm.default_name.as_deref()),
        ("Runtime: Laptop", Some("This computer"))
    );
    assert_eq!(back_label("build box"), "Back to build box");
}

#[test]
fn the_page_says_what_a_workspace_is() {
    assert_eq!(PAGE_TITLE, "Workspaces");
    assert_eq!(
        PAGE_INTRO,
        "A Workspace groups repositories, agents, queues and routines in this app. Its agents \
         run on its runtimes: this computer, and other machines you add."
    );
    assert_eq!(
        (OPEN_LABEL, BACK_TO_IT_LABEL, NEWER_KIND_TEXT),
        ("Open", "Back to it", "Needs a newer SmithAgents")
    );
    assert_eq!(
        (UNREADABLE_TEXT, RUNTIMES_CAPTION),
        (
            "This version of SmithAgents cannot read this runtime.",
            "Runtimes"
        )
    );
    assert_eq!(runtime_default_name(&Place::ThisComputer), THIS_COMPUTER);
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
    let names: Vec<String> = workspace_rows(&list, &WorkspaceId::local(), Path::new(HOME))
        .into_iter()
        .map(|row| row.name)
        .collect();
    assert_eq!(names, ["Local", BLANK, NEWER]);
}

#[test]
fn the_rename_form_of_a_name_shown_as_its_id_starts_empty() {
    // A hand-edited name of control characters only: not blank to the
    // file's check, empty once shown.
    let list = list_of(json!([
        {"id": "local", "name": "Local", "runtime": {"kind": "local"}},
        {"id": STUDIO, "name": "\u{7}\u{1b}", "runtime": {"kind": "local"}},
        {"id": NEWER, "name": "  Studio\nnorth ", "runtime": {"kind": "local"}},
    ]));
    let rows = workspace_rows(&list, &WorkspaceId::local(), Path::new(HOME));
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
fn a_name_of_characters_that_draw_nothing_is_no_name() {
    for hidden in [
        "\u{200b}",
        "\u{feff}",
        " \u{200b}\u{2060} ",
        "\u{200d}\u{fe0f}",
    ] {
        assert_eq!(validate_name(hidden), Err(NAME_REQUIRED), "{hidden:?}");
        assert_eq!(validate_runtime_name(hidden), Ok(None), "{hidden:?}");
        assert_eq!(shown_name(hidden), "", "{hidden:?}");
    }
}

#[test]
fn a_character_that_reorders_a_name_is_not_kept_in_it() {
    // A right-to-left override would draw "build box" as "xob dliub".
    for name in ["build\u{202e}box", "build \u{202e}box\u{202c}"] {
        assert_eq!(validate_name(name), Ok("build box".to_owned()), "{name:?}");
        assert_eq!(
            validate_runtime_name(name),
            Ok(Some("build box".to_owned())),
            "{name:?}"
        );
        assert_eq!(shown_name(name), "build box", "{name:?}");
    }
}

#[test]
fn a_name_that_only_looks_like_another_runtimes_is_taken() {
    let others = ["build box".to_owned()];
    for look_alike in [
        "build box\u{200b}",
        "\u{feff}build box",
        "build\u{200b} box",
    ] {
        let shown = validate_runtime_name(look_alike)
            .unwrap()
            .expect("a name is left");
        assert_eq!(shown, "build box", "{look_alike:?}");
        assert!(
            runtime_name_taken(&others, &shown).is_some(),
            "{look_alike:?}"
        );
        // A name the file holds is shown cleaned, so it is taken too.
        assert!(
            runtime_name_taken(&others, &shown_name(look_alike)).is_some(),
            "{look_alike:?}"
        );
    }
}

#[test]
fn a_name_sent_back_as_the_form_showed_it_keeps_the_one_stored() {
    let long = format!("Studio\nnorth {}", "é".repeat(70));
    assert_eq!(name_to_store(&long, shown_name(&long)), long);
    assert_eq!(name_to_store(&long, "Lab".into()), "Lab");
    assert_eq!(
        runtime_name_to_store(Some(&long), Some(shown_name(&long))),
        Some(long.clone())
    );
    assert_eq!(
        runtime_name_to_store(Some(&long), Some("Lab".into())),
        Some("Lab".to_owned())
    );
    // A stored name with nothing left once cleaned shows as no name.
    assert_eq!(
        runtime_name_to_store(Some("\u{200b}"), None),
        Some("\u{200b}".to_owned())
    );
    assert_eq!(runtime_name_to_store(Some("gpu box"), None), None);
    assert_eq!(
        runtime_name_to_store(None, Some("gpu box".into())),
        Some("gpu box".to_owned())
    );
    assert_eq!(runtime_name_to_store(None, None), None);
}

#[test]
fn a_name_with_an_emoji_or_accents_is_kept_as_typed() {
    // Accents precomposed and combining, an emoji, and another script.
    for name in ["Café Zürich", "Cafe\u{301} naïve", "Studio 🚀", "日本の箱"] {
        assert_eq!(validate_name(name), Ok(name.to_owned()), "{name:?}");
        assert_eq!(
            validate_runtime_name(name),
            Ok(Some(name.to_owned())),
            "{name:?}"
        );
        assert_eq!(shown_name(name), name, "{name:?}");
    }
    // A joined emoji is shown as its parts: the joiner and the variation
    // selector are hidden too.
    assert_eq!(
        validate_name("Team \u{1f468}\u{200d}\u{1f4bb}"),
        Ok("Team \u{1f468} \u{1f4bb}".to_owned())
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
    let names: Vec<String> = workspace_rows(&list, &WorkspaceId::local(), Path::new(HOME))
        .into_iter()
        .map(|row| row.name)
        .collect();
    let shown = format!("Studio north {}", "é".repeat(47));
    assert_eq!(shown.chars().count(), 60);
    assert_eq!(names, ["Local", shown.as_str(), NEWER]);
    // The list keeps the name as read: only what is shown changes.
    assert_eq!(list.workspaces()[1].name, long);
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
    assert_eq!(
        workspace_rows(&list, &studio, Path::new(HOME))[1].name,
        STUDIO
    );
}

/// A runtime's menu: `Edit…` in it or not, no `Remove…` (the built-in
/// Workspace's first runtime), the line above the items, and the daemon's
/// items when `daemon`.
fn runtime_menu(edit: bool, reason: Option<&'static str>, daemon: bool) -> RuntimeMenuVm {
    RuntimeMenuVm {
        edit,
        remove: None,
        reason,
        daemon,
    }
}

/// The menu of the only runtime of a Workspace that is not the built-in
/// one: `Remove…` disabled under [`LAST_RUNTIME_TEXT`].
fn last_runtime_menu(edit: bool, daemon: bool) -> RuntimeMenuVm {
    RuntimeMenuVm {
        edit,
        remove: Some(false),
        reason: Some(LAST_RUNTIME_TEXT),
        daemon,
    }
}

/// The menu of a runtime that may be removed.
fn removable_menu(edit: bool, daemon: bool) -> RuntimeMenuVm {
    RuntimeMenuVm {
        edit,
        remove: Some(true),
        reason: None,
        daemon,
    }
}

#[test]
fn the_workspace_menu_and_the_runtime_menu() {
    let list = list_of(json!([
        {"id": "local", "name": "Local", "runtime": {"kind": "local"}},
        {"id": STUDIO, "name": "Studio", "runtime": {"kind": "local"}},
        {"id": BLANK, "name": "build box", "runtime": ssh_runtime("dev@build.example")},
        {"id": NEWER, "name": "far", "runtime": {"kind": "orbital"}},
    ]));
    let [local, studio, build_box, newer] = list.workspaces() else {
        panic!("four entries: {:?}", list.workspaces());
    };
    let (local_id, studio_id) = (WorkspaceId::local(), id(STUDIO));
    let home = Path::new(HOME);

    // Studio open: Rename… enabled, a name being a label, and Remove…
    // disabled, under the reason; its runtime's Edit… enabled, under no
    // line.
    assert_eq!(
        workspace_menu(studio, &studio_id),
        menu(true, Some(false), Some(OPEN_ANOTHER_FIRST))
    );
    // local, not open: Rename…, and no Remove…; build box: both; a
    // Workspace whose first runtime this version cannot use: both.
    assert_eq!(workspace_menu(local, &studio_id), menu(true, None, None));
    assert_eq!(
        workspace_menu(build_box, &studio_id),
        menu(true, Some(true), None)
    );
    assert_eq!(
        workspace_menu(newer, &studio_id),
        menu(true, Some(true), None)
    );
    let rows = workspace_rows(&list, &studio_id, home);
    let menus: Vec<_> = rows.iter().map(|row| row.menu).collect();
    assert_eq!(
        menus,
        [
            menu(true, None, None),
            menu(true, Some(false), Some(OPEN_ANOTHER_FIRST)),
            menu(true, Some(true), None),
            menu(true, Some(true), None),
        ]
    );
    let runtime_menus: Vec<_> = rows.iter().map(|row| row.runtimes[0].menu).collect();
    assert_eq!(
        runtime_menus,
        [
            runtime_menu(true, None, false),
            last_runtime_menu(true, false),
            last_runtime_menu(true, true),
            last_runtime_menu(false, false),
        ]
    );

    // local open: its Rename… enabled, and still no Remove…, so no item is
    // disabled and no line says why; Studio's both enabled.
    assert_eq!(workspace_menu(local, &local_id), menu(true, None, None));
    assert_eq!(
        workspace_menu(studio, &local_id),
        menu(true, Some(true), None)
    );
    assert_eq!(
        workspace_menu(newer, &local_id),
        menu(true, Some(true), None)
    );
    let rows = workspace_rows(&list, &local_id, home);
    assert_eq!(
        (rows[0].runtimes[0].menu, rows[1].runtimes[0].menu),
        (
            runtime_menu(true, None, false),
            last_runtime_menu(true, false)
        )
    );

    // What the buttons are called by assistive technology.
    assert_eq!(workspace_menu_label("Studio"), "Studio menu");
    assert_eq!(
        runtime_menu_label("This computer", "Studio"),
        "This computer menu, a runtime of Studio"
    );
}

#[test]
fn only_a_runtime_on_another_machine_has_the_daemons_items() {
    // build box: one runtime on another machine; Studio: this computer,
    // then one on another machine it does not use; a Workspace whose
    // runtime this version cannot use.
    let list = list_of(json!([
        {"id": "local", "name": "Local", "runtime": {"kind": "local"}},
        {"id": STUDIO, "name": "Studio", "runtime": {"kind": "local"},
         "more_runtimes": [build_box_runtime()]},
        {"id": BLANK, "name": "build box", "runtime": ssh_runtime("dev@build.example")},
        {"id": NEWER, "name": "far", "runtime": {"kind": "orbital"}},
    ]));
    for open in [WorkspaceId::local(), id(BLANK)] {
        let rows = workspace_rows(&list, &open, Path::new(HOME));
        let menus: Vec<Vec<_>> = rows
            .iter()
            .map(|row| row.runtimes.iter().map(|runtime| runtime.menu).collect())
            .collect();
        assert_eq!(
            menus,
            [
                vec![runtime_menu(true, None, false)],
                vec![removable_menu(true, false), removable_menu(true, true)],
                vec![last_runtime_menu(true, true)],
                vec![last_runtime_menu(false, false)],
            ],
            "{open} open"
        );
    }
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
    assert_eq!(edit_title("This computer"), "Edit This computer");
    assert_eq!(rename_title("Studio"), "Rename Studio");
    assert_eq!(
        (RENAME_LABEL, EDIT_LABEL, REMOVE_LABEL, OPEN_ANOTHER_FIRST),
        (
            "Rename…",
            "Edit…",
            "Remove…",
            "Open another Workspace first."
        )
    );
    assert_eq!(
        SHOW_ANOTHER_FIRST,
        "Show another runtime of this Workspace first, or open another Workspace."
    );
    assert_eq!(
        (SAVE_LABEL, REMOVE_BUTTON, RUNTIME_NAME_LABEL),
        ("Save", "Remove", "Runtime name")
    );
}

/// The id of build box's runtime, in Studio's `more_runtimes`.
const BUILD_BOX_RUNTIME: &str = "0d3f8a52-9a4e-4f1b-8c2d-5e6f7a8b9c0e";
/// The id of a runtime of a kind this version does not know.
const ORBITAL_RUNTIME: &str = "9a8b7c6d-5e4f-4a3b-8c2d-1e0f9a8b7c6d";
/// Lab's and Annex's ids.
const LAB: &str = "8c3d4e5f-6a7b-4c8d-9e0f-1a2b3c4d5e6f";
const ANNEX: &str = "6b2c3d4e-5f60-4b7c-9d8e-0f1a2b3c4d5e";

/// `build box`, on dev@build.example, with its own id.
fn build_box_runtime() -> Value {
    let mut runtime = ssh_runtime("dev@build.example");
    runtime["id"] = json!(BUILD_BOX_RUNTIME);
    runtime["name"] = json!("build box");
    runtime
}

#[test]
fn a_workspace_is_listed_with_one_row_per_runtime() {
    // local; Studio: first this computer named "Laptop", then build box on
    // dev@build.example, an item of kind "orbital", and an item whose id
    // repeats build box's; Lab: one runtime, named; Annex: its first on
    // dev@gpu.example, unnamed, then an item whose id repeats build box's,
    // which came first in the file.
    let mut lab_runtime = ssh_runtime("dev@build.example");
    lab_runtime["name"] = json!("build box");
    let mut repeat = ssh_runtime("dev@gpu.example");
    repeat["id"] = json!(BUILD_BOX_RUNTIME);
    let list = list_of(json!([
        {"id": "local", "name": "Main", "runtime": {"kind": "local"}},
        {"id": STUDIO, "name": "Studio", "runtime": {"kind": "local", "name": "Laptop"},
            "more_runtimes": [
                build_box_runtime(),
                {"id": ORBITAL_RUNTIME, "kind": "orbital"},
                {"id": BUILD_BOX_RUNTIME, "kind": "local"},
            ]},
        {"id": LAB, "name": "Lab", "runtime": lab_runtime},
        {"id": ANNEX, "name": "Annex", "runtime": ssh_runtime("dev@gpu.example"),
            "more_runtimes": [repeat]},
    ]));
    let rows = workspace_rows(&list, &WorkspaceId::local(), Path::new(HOME));
    let studio = &rows[1];
    assert_eq!(studio.runtimes_caption, Some("Runtimes"));
    let lines: Vec<_> = studio
        .runtimes
        .iter()
        .map(|r| (r.line.as_str(), r.note))
        .collect();
    assert_eq!(
        lines,
        [
            ("Laptop · This computer", None),
            ("build box · dev@build.example", None),
            ("Runtime 3", Some("Needs a newer SmithAgents")),
            (
                "Runtime 4",
                Some("This version of SmithAgents cannot read this runtime.")
            ),
        ]
    );
    // Every runtime this version can use has a menu with `Edit…`; the two
    // it cannot use have no item.
    assert_eq!(
        studio
            .runtimes
            .iter()
            .map(|r| r.menu.edit)
            .collect::<Vec<_>>(),
        [true, true, false, false]
    );
    assert_eq!(rows[0].runtimes[0].line, "Runtime: This computer");
    assert_eq!(rows[0].runtimes_caption, None);
    assert_eq!(studio.open_label, Some("Open"));

    // In the file's order, each by its shown name, checked against the
    // others; every runtime this version can use carries its runtime and
    // has its own menu.
    let shown: Vec<&str> = studio.runtimes.iter().map(|r| r.shown.as_str()).collect();
    assert_eq!(shown, ["Laptop", "build box", "Runtime 3", "Runtime 4"]);
    assert_eq!(
        studio.runtimes[0].others,
        ["build box", "Runtime 3", "Runtime 4"]
    );
    assert_eq!(
        studio.runtimes[1].others,
        ["Laptop", "Runtime 3", "Runtime 4"]
    );
    assert_eq!(
        studio.runtimes[0].runtime,
        Some(Runtime {
            name: Some("Laptop".into()),
            ..Runtime::first_of(&id(STUDIO), Place::ThisComputer)
        })
    );
    assert_eq!(
        studio.runtimes[1]
            .runtime
            .as_ref()
            .map(|r| r.id.to_string()),
        Some(BUILD_BOX_RUNTIME.to_owned())
    );
    assert!(studio.runtimes[2..].iter().all(|r| r.runtime.is_none()));

    // One runtime, named: its line says the word, its name and its default.
    assert_eq!(
        (
            rows[2].runtimes_caption,
            rows[2].runtimes.len(),
            rows[2].runtimes[0].line.as_str(),
            rows[2].runtimes[0].note
        ),
        (None, 1, "Runtime: build box · dev@build.example", None)
    );
    // The id came first in Studio: Annex's item cannot be read.
    let annex: Vec<_> = rows[3]
        .runtimes
        .iter()
        .map(|r| (r.line.as_str(), r.note))
        .collect();
    assert_eq!(
        annex,
        [
            ("dev@gpu.example", None),
            ("Runtime 2", Some(UNREADABLE_TEXT))
        ]
    );
    assert_eq!(rows[3].runtimes_caption, Some(RUNTIMES_CAPTION));
}

#[test]
fn a_workspace_whose_first_runtime_cannot_be_used_is_listed_with_its_next_usable_runtimes() {
    // The ids of gpu box's runtime and of this computer, after the first.
    const GPU_BOX_RUNTIME: &str = "1e2f3a4b-5c6d-4e7f-8a9b-0c1d2e3f4a5b";
    const LAPTOP_RUNTIME: &str = "5b1c2d3e-4f5a-4b6c-8d7e-9f0a1b2c3d4e";
    // Far away: its first runtime of a kind this version does not know, then
    // gpu box on dev@gpu.example and this computer, which it could use.
    let mut gpu_box = ssh_runtime("dev@gpu.example");
    gpu_box["id"] = json!(GPU_BOX_RUNTIME);
    gpu_box["name"] = json!("gpu box");
    let list = list_of(json!([
        {"id": "local", "name": "Main", "runtime": {"kind": "local"}},
        {"id": NEWER, "name": "Far away", "runtime": {"kind": "orbital"},
            "more_runtimes": [gpu_box, {"id": LAPTOP_RUNTIME, "kind": "local"}]},
    ]));
    let rows = workspace_rows(&list, &WorkspaceId::local(), Path::new(HOME));
    let far = &rows[1];

    // It has Open (D10: it opens at its next usable runtime), though it is not
    // the open one; no row says "not used"; only the usable runtimes carry
    // their runtime for an Edit form, and none has a menu until every runtime's
    // row gets its own.
    assert_eq!((far.open_label, far.is_open), (Some(OPEN_LABEL), false));
    assert_eq!(far.runtimes_caption, Some(RUNTIMES_CAPTION));
    let lines: Vec<_> = far
        .runtimes
        .iter()
        .map(|r| (r.line.as_str(), r.note))
        .collect();
    assert_eq!(
        lines,
        [
            ("Runtime 1", Some(NEWER_KIND_TEXT)),
            ("gpu box · dev@gpu.example", None),
            ("This computer", None),
        ]
    );
    assert_eq!(
        far.runtimes.iter().map(|r| r.menu.edit).collect::<Vec<_>>(),
        [false, true, true],
        "an item only for the runtimes this version can use"
    );
    assert_eq!(
        far.runtimes
            .iter()
            .map(|r| r.runtime.is_some())
            .collect::<Vec<_>>(),
        [false, true, true]
    );
    // Its own menu renames and removes it.
    assert_eq!(far.menu, menu(true, Some(true), None));
}

#[test]
fn the_remove_question_names_each_runtime_when_there_are_several() {
    let mut gpu = ssh_runtime("dev@gpu.example");
    gpu["id"] = json!(BUILD_BOX_RUNTIME);
    let list = list_of(json!([
        {"id": "local", "name": "Main", "runtime": {"kind": "local"}},
        {"id": STUDIO, "name": "Studio", "runtime": {"kind": "local", "name": "Laptop"},
            "more_runtimes": [{"id": ORBITAL_RUNTIME, "kind": "ssh", "name": "build box",
                "destination": "dev@build.example", "port": null, "home": "~/.smithagents",
                "data_path": "auto", "https_port": 7443, "https_listen": "0.0.0.0",
                "https_address": null}]},
        {"id": ANNEX, "name": "Annex", "runtime": gpu,
            "more_runtimes": [{"kind": "orbital"}]},
        {"id": LAB, "name": "Lab", "runtime": ssh_runtime("dev@build.example")},
        {"id": NEWER, "name": "far", "runtime": {"kind": "orbital"}},
    ]));
    let [local, studio_with_build_box, annex, lab, newer] = list.workspaces() else {
        panic!("five entries: {:?}", list.workspaces());
    };
    let home = Path::new(HOME);
    let folder = workspace_folder(home, &id(STUDIO));
    assert_eq!(
        remove_text(studio_with_build_box, home),
        format!(
            "Laptop: Its folder, {}, stays on disk with its intents and chats. Work it has queued \
             keeps running until it is done.\nbuild box: The daemon and everything in \
             ~/.smithagents on dev@build.example stay as they are. The daemon keeps running there \
             until you stop it. If its agents have a sign-in folder of their own on \
             dev@build.example, it stays signed in there. Its agy-home and logs/agy folders, if \
             it has them, stay there too.",
            folder.display()
        )
    );
    assert_eq!(
        remove_text(annex, home),
        "dev@gpu.example: The daemon and everything in ~/.smithagents on dev@gpu.example stay \
         as they are. The daemon keeps running there until you stop it. If its agents have a \
         sign-in folder of their own on dev@gpu.example, it stays signed in there. Its agy-home \
         and logs/agy folders, if it has them, stay there too.\nRuntime 2: Nothing on disk is \
         deleted."
    );
    // One runtime: its sentence alone, as today.
    assert_eq!(remove_text(local, home), remove_local_text(home));
    assert_eq!(
        remove_text(lab, home),
        "The daemon and everything in ~/.smithagents on dev@build.example stay as they are. The \
         daemon keeps running there until you stop it. If its agents have a sign-in folder of \
         their own on dev@build.example, it stays signed in there. Its agy-home and logs/agy \
         folders, if it has them, stay there too."
    );
    assert_eq!(remove_text(newer, home), NEWER_REMOVE_TEXT);
    // Each card carries its question's text.
    let rows = workspace_rows(&list, &WorkspaceId::local(), home);
    let texts: Vec<&str> = rows.iter().map(|row| row.remove_text.as_str()).collect();
    let expected: Vec<String> = list
        .workspaces()
        .iter()
        .map(|workspace| remove_text(workspace, home))
        .collect();
    assert_eq!(texts, expected);
}

#[test]
fn the_remove_question_says_what_stays_signed_in() {
    let all = SignInFolders {
        claude_config: true,
        codex_home: true,
        agy: true,
    };
    assert_eq!(
        remove_folders_text(all, true).as_deref(),
        Some(
            "Its agents' own Claude Code sign-in, in claude-config in that folder, stays signed \
             in. To end it, open the Workspace and sign its agents out in Sign-ins first. \
             Deleting the folder later does not end it: the login is kept in the Keychain. \
             Its agents' own Codex sign-in, in codex-home in that folder, stays signed in. To \
             end it, open the Workspace and sign its Codex agents out in Sign-ins first, or \
             delete that folder. Its agents' agy conversations, in agy-home, and agy's logs, in \
             logs/agy, which name the Google account, stay in that folder until you delete them."
        )
    );
    // Off macOS there is no Keychain sentence; nothing found, nothing said.
    let without_keychain = remove_folders_text(all, false).unwrap_or_default();
    assert!(!without_keychain.contains("Keychain"), "{without_keychain}");
    assert!(without_keychain.starts_with(
        "Its agents' own Claude Code sign-in, in claude-config in that folder, stays signed in. \
         To end it, open the Workspace and sign its agents out in Sign-ins first. Its agents' \
         own Codex sign-in"
    ));
    assert_eq!(remove_folders_text(SignInFolders::default(), true), None);
    let only_agy = SignInFolders {
        agy: true,
        ..SignInFolders::default()
    };
    assert_eq!(
        remove_folders_text(only_agy, true).as_deref(),
        Some(
            "Its agents' agy conversations, in agy-home, and agy's logs, in logs/agy, which name \
             the Google account, stay in that folder until you delete them."
        )
    );

    // After a space on a one-line text, on a line of its own after several.
    let one = with_folders_text("A.".into(), all, false);
    assert!(
        one.starts_with("A. Its agents' own Claude Code sign-in"),
        "{one}"
    );
    let two = with_folders_text("A.\nB.".into(), all, false);
    assert!(
        two.starts_with("A.\nB.\nIts agents' own Claude Code sign-in"),
        "{two}"
    );
    assert_eq!(
        with_folders_text("A.".into(), SignInFolders::default(), true),
        "A."
    );

    // A runtime on another machine says it stays signed in there.
    assert_eq!(
        remove_ssh_text(&build_example()),
        "The daemon and everything in ~/.smithagents on dev@build.example stay as they are. \
         The daemon keeps running there until you stop it. If its agents have a sign-in folder \
         of their own on dev@build.example, it stays signed in there. Its agy-home and \
         logs/agy folders, if it has them, stay there too."
    );
}

#[test]
fn a_row_names_the_folder_to_look_in_only_when_it_is_on_this_computer() {
    let list = list_of(json!([
        {"id": "local", "name": "Main", "runtime": {"kind": "local"}},
        {"id": STUDIO, "name": "Studio", "runtime": {"kind": "local", "name": "Laptop"},
            "more_runtimes": [build_box_runtime()]},
        {"id": LAB, "name": "Lab", "runtime": ssh_runtime("dev@build.example")},
    ]));
    let rows = workspace_rows(&list, &WorkspaceId::local(), Path::new(HOME));
    let studio = workspace_folder(Path::new(HOME), &id(STUDIO));
    assert_eq!(rows[0].local_folder, Some(Path::new(HOME).to_path_buf()));
    assert_eq!(rows[1].local_folder, Some(studio.clone()));
    assert_eq!(rows[1].runtimes[0].local_folder, Some(studio));
    assert_eq!(rows[1].runtimes[1].local_folder, None);
    assert_eq!(rows[2].local_folder, None);
    assert_eq!(rows[2].runtimes[0].local_folder, None);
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
fn the_card_says_the_workspace_its_runtime_and_how_it_is() {
    let vm = card_vm(
        &Workspace::local(),
        THIS_COMPUTER_IN_SENTENCE,
        &Connection::Connected,
        None,
        None,
        false,
    );
    assert_eq!(
        (
            vm.name.as_str(),
            vm.runtime_line.as_str(),
            vm.initial.as_str()
        ),
        ("Main", "Runtime: This computer", "M")
    );
    assert_eq!(vm.default_name, None);
    assert_eq!(vm.tooltip, "Main\nRuntime: This computer");
    assert_eq!(vm.a11y_label, "Workspace Main, connected");
    assert_eq!(vm.runtime_a11y_label, "Runtime: This computer, connected");
    assert_eq!(
        vm.compact_a11y_label,
        "Workspace Main, Runtime: This computer, connected"
    );
    assert_eq!(vm.connection, [CONNECTED_TEXT]);
    assert_eq!(vm.version, Some(daemon_version_text()));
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
        THIS_COMPUTER_IN_SENTENCE,
        &Connection::Connected,
        None,
        None,
        true,
    );
    assert!(vm.held);
    assert_eq!(
        vm.compact_a11y_label,
        "Workspace Main, Runtime: This computer, connected, queue held"
    );
    assert_eq!(
        vm.runtime_a11y_label,
        "Runtime: This computer, connected, queue held"
    );
    // The Workspace's button says the Workspace: the hold is its runtime's.
    assert_eq!(vm.a11y_label, "Workspace Main, connected");
    // The line and the tooltip are as they were.
    assert_eq!(
        (vm.runtime_line.as_str(), vm.tooltip.as_str()),
        ("Runtime: This computer", "Main\nRuntime: This computer")
    );
    let vm = card_vm(
        &Workspace::local(),
        THIS_COMPUTER_IN_SENTENCE,
        &Connection::Connected,
        None,
        None,
        false,
    );
    assert!(!vm.held);
    assert_eq!(vm.runtime_a11y_label, "Runtime: This computer, connected");
    assert_eq!(
        vm.compact_a11y_label,
        "Workspace Main, Runtime: This computer, connected"
    );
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
    // The card of the banner the shell shows for `connection` and `failure`.
    let card = |connection: Connection, failure: Option<&LinkFailure>| {
        let banner = connection_banner(THIS_COMPUTER_IN_SENTENCE, &connection, failure);
        card_vm(
            &Workspace::local(),
            THIS_COMPUTER_IN_SENTENCE,
            &connection,
            banner.as_ref(),
            None,
            false,
        )
    };
    let names = |vm: &CardVm| {
        [
            vm.a11y_label.clone(),
            vm.runtime_a11y_label.clone(),
            vm.compact_a11y_label.clone(),
        ]
    };
    let vm = card(Connection::Connecting, None);
    assert_eq!(
        names(&vm),
        [
            "Workspace Main, connecting",
            "Runtime: This computer, connecting",
            "Workspace Main, Runtime: This computer, connecting"
        ]
    );
    assert_eq!(vm.connection, ["Connecting…"]);
    let vm = card(Connection::Reconnecting, Some(&failed("refused")));
    assert_eq!(
        names(&vm),
        [
            "Workspace Main, connecting",
            "Runtime: This computer, connecting",
            "Workspace Main, Runtime: This computer, connecting"
        ]
    );
    assert_eq!(vm.connection, ["Reconnecting…", "refused"]);
    let vm = card(Connection::Reconnecting, Some(&mismatch));
    assert_eq!(
        names(&vm),
        [
            "Workspace Main, not connected",
            "Runtime: This computer, not connected",
            "Workspace Main, Runtime: This computer, not connected"
        ]
    );
    assert_eq!(
        vm.connection,
        [
            "Not connected",
            "A different SmithAgents daemon version is running (0.0.9; this app needs 0.1.0). \
             Quit it to continue."
        ]
    );
    assert_eq!(vm.version, None);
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
    let studio = Workspace::new(
        id(STUDIO),
        format!("  Studio\nnorth {}  ", "é".repeat(300)),
        Runtime::first_of(&id(STUDIO), Place::ThisComputer),
    );
    let vm = card_vm(
        &studio,
        THIS_COMPUTER_IN_SENTENCE,
        &Connection::Connected,
        None,
        None,
        false,
    );
    let shown = format!("Studio north {}", "é".repeat(47));
    assert_eq!(vm.name, shown);
    assert_eq!(vm.initial, "S");
    assert_eq!(vm.tooltip, format!("{shown}\nRuntime: This computer"));
    assert_eq!(vm.a11y_label, format!("Workspace {shown}, connected"));
    assert_eq!(
        vm.compact_a11y_label,
        format!("Workspace {shown}, Runtime: This computer, connected")
    );
    // Nothing of the name left: the id, as everywhere else.
    let mut blank = studio;
    blank.name = "\u{7}".into();
    let vm = card_vm(
        &blank,
        THIS_COMPUTER_IN_SENTENCE,
        &Connection::Connected,
        None,
        None,
        false,
    );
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

// ---- A runtime on another machine -------------------------------------------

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
        schema_hash: None,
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
        "build box runs a newer SmithAgents daemon (0.1.0, protocol 4; this app has 0.1.0, protocol 3). Update this app to use it."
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
        "Port 7443 is already in use on build box. Choose another HTTPS port for this runtime."
    );
    // Exit 4 for another reason: the port from the daemon's own line, which
    // follows on a second line.
    let cannot = "smithagentsd: could not listen on 192.0.2.1:7443: Cannot assign requested address (os error 49)";
    assert_eq!(
        t(did_not_start(Some(4), &["earlier", cannot])),
        format!(
            "The daemon on build box could not listen on port 7443. Choose another HTTPS port \
             for this runtime.\n{cannot}"
        )
    );
    let cannot_v6 = "smithagentsd: could not listen on [::]:8443: Permission denied (os error 13)";
    assert_eq!(
        t(did_not_start(Some(4), &[cannot_v6])),
        format!(
            "The daemon on build box could not listen on port 8443. Choose another HTTPS port \
             for this runtime.\n{cannot_v6}"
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
        schema_hash: None,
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
    assert_eq!(
        t(RemoteError::CannotTellMounts),
        "SmithAgents cannot tell what is mounted in the daemon's folder on build box, so it does \
         not put a daemon there."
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
        RemoteError::StrayInBin {
            names: vec!["logged-entry".into()],
            count: 1,
        },
        RemoteError::CannotTellMounts,
        RemoteError::NoLocalRelay,
        RemoteError::RunsThere,
    ] {
        let log = e.to_string();
        for word in ["/path", "plugins", "linux", "x86_64", "logged-entry"] {
            assert!(!log.contains(word), "{word} in {log}");
        }
    }
}

/// An install that finds a daemon running whose program is missing or
/// cannot be used, a daemon that does not answer what it is, and a daemon
/// running where the question said none ran: each is said of the runtime
/// by its name.
#[test]
fn an_install_that_finds_a_daemon_running_says_how_to_replace_it() {
    assert_eq!(
        remote_failure_text(
            "build box",
            "dev@build.example",
            &RemoteError::RunsWithoutProgram
        ),
        "A SmithAgents daemon is running on build box, but its program there is missing or \
         cannot be used. Reinstall daemon… replaces it, after asking."
    );
    assert_eq!(
        remote_failure_text("build box", "dev@build.example", &RemoteError::DidNotAnswer),
        "The daemon on build box did not answer, so its version is not known."
    );
    assert_eq!(
        remote_failure_text("build box", "dev@build.example", &RemoteError::RunsThere),
        "A SmithAgents daemon is running on build box now."
    );
}

/// A relay this computer could not open is said of this computer: no name,
/// no destination.
#[test]
fn a_relay_that_cannot_open_here_is_said_of_this_computer() {
    assert_eq!(
        remote_failure_text("build box", "dev@build.example", &RemoteError::NoLocalRelay),
        "SmithAgents could not open its local relay."
    );
}

#[test]
fn a_stray_entry_in_the_daemons_bin_is_named_and_left_for_the_owner() {
    let stray = |names: &[&str], count| RemoteError::StrayInBin {
        names: names.iter().map(|n| n.to_string()).collect(),
        count,
    };
    let text = |e| remote_failure_text("build box", "dev@build.example", &e);
    assert_eq!(
        text(stray(&[".DS_Store"], 1)),
        "The daemon's bin folder on build box also holds \".DS_Store\", which is not \
         SmithAgents' own. Remove it there, then try again."
    );
    assert_eq!(
        text(stray(&["a", "b"], 2)),
        "The daemon's bin folder on build box also holds \"a\" and \"b\", which are not \
         SmithAgents' own. Remove them there, then try again."
    );
    assert_eq!(
        text(stray(&["a", "b", "c", "d", "e"], 7)),
        "The daemon's bin folder on build box also holds \"a\", \"b\", \"c\", \"d\", \"e\" and 2 \
         more, which are not SmithAgents' own. Remove them there, then try again."
    );
    assert_eq!(
        text(stray(&[], 1)),
        "The daemon's bin folder on build box also holds 1 entry, which is not SmithAgents' own. \
         Remove it there, then try again."
    );
    assert_eq!(
        text(stray(&[], 2)),
        "The daemon's bin folder on build box also holds 2 entries, which are not SmithAgents' \
         own. Remove them there, then try again."
    );
    // Three names: commas, and "and" before the last.
    assert_eq!(
        text(stray(&["a", "b", "c"], 3)),
        "The daemon's bin folder on build box also holds \"a\", \"b\" and \"c\", which are not \
         SmithAgents' own. Remove them there, then try again."
    );
    // A count below the names (an error built by hand: the library's is
    // never) is the names': two names are never "it".
    assert_eq!(
        text(stray(&["a", "b"], 1)),
        "The daemon's bin folder on build box also holds \"a\" and \"b\", which are not \
         SmithAgents' own. Remove them there, then try again."
    );
    // One name that holds a quote, a comma and a backslash never reads as
    // two: inside the quotes a `"` is `\"` and a backslash `\\`.
    assert_eq!(
        text(stray(&["a\", \"b"], 1)),
        "The daemon's bin folder on build box also holds \"a\\\", \\\"b\", which is not \
         SmithAgents' own. Remove it there, then try again."
    );
    assert_eq!(
        text(stray(&["a\\\"b"], 1)),
        "The daemon's bin folder on build box also holds \"a\\\\\\\"b\", which is not \
         SmithAgents' own. Remove it there, then try again."
    );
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

// ---- A runtime on another machine: the form and the page -----------------------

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
         The daemon keeps running there until you stop it. If its agents have a sign-in folder \
         of their own on dev@build.example, it stays signed in there. Its agy-home and \
         logs/agy folders, if it has them, stay there too."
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
         unless you change Listen address. It answers nothing without its daemon's token."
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
fn a_runtime_on_another_machine_is_listed_by_its_destination() {
    let list = list_of(json!([
        {"id": "local", "name": "Local", "runtime": {"kind": "local"}},
        {"id": STUDIO, "name": "build box", "runtime": {"kind": "ssh",
            "destination": "dev@build.example", "port": null, "home": "~/.smithagents",
            "data_path": "auto", "https_port": 7443, "https_listen": "0.0.0.0",
            "https_address": null}},
    ]));
    let ssh = build_example();
    assert_eq!(
        runtime_default_name(&Place::Ssh(ssh.clone())),
        "dev@build.example"
    );
    assert_eq!(runtime_default_name(&Place::ThisComputer), "This computer");
    let rows = workspace_rows(&list, &WorkspaceId::local(), Path::new(HOME));
    assert_eq!(
        rows[1],
        row(
            &id(STUDIO),
            "build box",
            (false, Some("Open")),
            menu(true, Some(true), None),
            in_use(
                "dev@build.example",
                "Runtime: dev@build.example",
                Runtime::first_of(&id(STUDIO), Place::Ssh(ssh.clone())),
                (true, None)
            ),
            remove_ssh_text(&ssh)
        )
    );
    let workspace = Workspace::new(
        id(STUDIO),
        "build box".into(),
        Runtime::first_of(&id(STUDIO), Place::Ssh(ssh)),
    );
    let vm = card_vm(
        &workspace,
        "dev@build.example",
        &Connection::Connected,
        None,
        None,
        false,
    );
    assert_eq!(vm.runtime_line, "Runtime: dev@build.example");
    assert_eq!(vm.default_name, None);
    assert_eq!(vm.tooltip, "build box\nRuntime: dev@build.example");
}

#[test]
fn an_ssh_entry_this_version_cannot_read_has_its_own_line_rename_and_remove() {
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
        "This version of SmithAgents cannot read this runtime."
    );
    let rows = workspace_rows(&list, &WorkspaceId::local(), Path::new(HOME));
    assert_eq!(
        rows[1],
        row(
            &id(STUDIO),
            "build box",
            (false, None),
            menu(true, Some(true), None),
            kept(&id(STUDIO), UNREADABLE_TEXT),
            NEWER_REMOVE_TEXT.to_owned()
        )
    );
    // An unknown kind keeps its own sentence.
    assert_eq!(rows[2].runtimes[0].line, NEWER_KIND_TEXT);
    let choices: Vec<WorkspaceId> = card_choices(&list, &WorkspaceId::local())
        .into_iter()
        .map(|choice| choice.id)
        .collect();
    assert_eq!(choices, [WorkspaceId::local()], "neither is offered");
}

/// `build box`, a Workspace whose runtime is `dev@build.example`.
fn build_box() -> Workspace {
    Workspace::new(
        id(STUDIO),
        "build box".into(),
        Runtime::first_of(&id(STUDIO), Place::Ssh(build_example())),
    )
}

#[test]
fn the_card_says_how_a_runtime_on_another_machine_is_reached() {
    let ssh_ws = build_box();
    let https = PathInUse::Https {
        host: "build.example".into(),
        port: 7443,
    };
    let vm = card_vm(
        &ssh_ws,
        "dev@build.example",
        &Connection::Connected,
        None,
        Some(&https),
        false,
    );
    // The line, the tooltip and the names say the runtime; how it is
    // reached is the popover's connection to say.
    assert_eq!(vm.runtime_line, "Runtime: dev@build.example");
    assert_eq!(vm.tooltip, "build box\nRuntime: dev@build.example");
    assert_eq!(
        vm.connection,
        ["Connected over HTTPS, port 7443"],
        "HTTPS needs no reason"
    );
    assert_eq!(vm.a11y_label, "Workspace build box, connected");
    assert_eq!(
        vm.runtime_a11y_label,
        "Runtime: dev@build.example, connected"
    );
    assert_eq!(
        vm.compact_a11y_label,
        "Workspace build box, Runtime: dev@build.example, connected"
    );

    let fwd = PathInUse::PortForward(ForwardReason::Unreachable {
        host: "build.example".into(),
        port: 7443,
    });
    let vm = card_vm(
        &ssh_ws,
        "dev@build.example",
        &Connection::Connected,
        None,
        Some(&fwd),
        false,
    );
    // The reason is said once, by the runtime's popover and its line's
    // description: not by the tooltip on the name.
    assert_eq!(vm.tooltip, "build box\nRuntime: dev@build.example");
    assert_eq!(
        vm.connection,
        [
            "Connected through an SSH port-forward",
            "Port 7443 on build.example cannot be reached from this computer."
        ]
    );
    assert_eq!(vm.a11y_label, "Workspace build box, connected");
    assert_eq!(
        vm.runtime_a11y_label,
        "Runtime: dev@build.example, connected"
    );

    // Not connected: the connection's word and the banner's sentence, and
    // nothing of a path that may be gone.
    for (connection, failure, said) in [
        (Connection::Reconnecting, None, vec!["Reconnecting…"]),
        (Connection::Connecting, None, vec!["Connecting…"]),
        (
            Connection::Reconnecting,
            Some(LinkFailure::Stopped {
                message: "SmithAgents is not installed on build box.".into(),
                kind: LinkErrorKind::NotInstalled,
            }),
            vec![
                "Not connected",
                "SmithAgents is not installed on build box.",
            ],
        ),
    ] {
        let banner = connection_banner("dev@build.example", &connection, failure.as_ref());
        for path in [Some(&https), Some(&fwd), None] {
            let vm = card_vm(
                &ssh_ws,
                "dev@build.example",
                &connection,
                banner.as_ref(),
                path,
                false,
            );
            assert_eq!(
                vm.runtime_line, "Runtime: dev@build.example",
                "{connection:?} {path:?}"
            );
            assert_eq!(vm.tooltip, "build box\nRuntime: dev@build.example");
            assert_eq!(vm.connection, said, "{connection:?} {path:?}");
            assert_eq!(vm.version, None, "{connection:?} {path:?}");
            let state = card_status_text(vm.status);
            assert_eq!(
                vm.runtime_a11y_label,
                format!("Runtime: dev@build.example, {state}")
            );
        }
    }
    // Connected before the link has said its path: the word alone.
    assert_eq!(
        card_vm(
            &ssh_ws,
            "dev@build.example",
            &Connection::Connected,
            None,
            None,
            false
        )
        .connection,
        [CONNECTED_TEXT]
    );
    // A runtime on this computer has no path to say.
    let vm = card_vm(
        &Workspace::local(),
        THIS_COMPUTER_IN_SENTENCE,
        &Connection::Connected,
        None,
        Some(&fwd),
        false,
    );
    assert_eq!(
        (vm.runtime_line.as_str(), vm.tooltip.as_str()),
        ("Runtime: This computer", "Main\nRuntime: This computer")
    );
    assert_eq!(vm.connection, [CONNECTED_TEXT]);
    assert_eq!(vm.runtime_a11y_label, "Runtime: This computer, connected");

    assert_eq!(
        forward_reason_text(
            "build box",
            &ForwardReason::Impostor {
                host: "build.example".into(),
                port: 7443
            }
        ),
        "Port 7443 on build.example is answered by something other than this runtime's daemon."
    );
    assert_eq!(
        forward_reason_text(
            "build box",
            &ForwardReason::Always {
                still_listens: None
            }
        ),
        "This runtime always uses an SSH port-forward."
    );
    // The runtime always uses the forward while its daemon, started with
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
        let vm = card_vm(
            &ssh_ws,
            "dev@build.example",
            &Connection::Connected,
            None,
            Some(&always),
            false,
        );
        let mut expected = vec![
            "Connected through an SSH port-forward",
            "This runtime always uses an SSH port-forward.",
        ];
        expected.extend(said);
        assert_eq!(vm.connection, expected);
        assert_eq!(vm.runtime_line, "Runtime: dev@build.example");
        // Not connected: neither.
        let reconnecting = connection_banner("dev@build.example", &Connection::Reconnecting, None);
        let vm = card_vm(
            &ssh_ws,
            "dev@build.example",
            &Connection::Reconnecting,
            reconnecting.as_ref(),
            Some(&always),
            false,
        );
        assert_eq!(vm.connection, [RECONNECTING_TEXT]);
    }
    // No other path says it.
    for (path, said) in [
        (&https, vec!["Connected over HTTPS, port 7443"]),
        (
            &fwd,
            vec![
                "Connected through an SSH port-forward",
                "Port 7443 on build.example cannot be reached from this computer.",
            ],
        ),
    ] {
        let vm = card_vm(
            &ssh_ws,
            "dev@build.example",
            &Connection::Connected,
            None,
            Some(path),
            false,
        );
        assert_eq!(vm.connection, said, "{path:?}");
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
        "build.example is reached through another machine, so this runtime uses an SSH \
         port-forward."
    );
    assert_eq!(
        forward_reason_text("build box", &ForwardReason::NoHttps),
        "The daemon on build box was started without HTTPS. It uses HTTPS after its next start."
    );
    // The reason names the runtime it is given, never the Workspace.
    let mut renamed = build_box();
    renamed.name = " north\nbox ".into();
    let no_https = PathInUse::PortForward(ForwardReason::NoHttps);
    assert_eq!(
        card_vm(
            &renamed,
            "dev@build.example",
            &Connection::Connected,
            None,
            Some(&no_https),
            false
        )
        .connection,
        [
            "Connected through an SSH port-forward",
            "The daemon on dev@build.example was started without HTTPS. It uses HTTPS after its \
             next start."
        ]
    );

    assert_eq!(
        repo_path_label("build box", true),
        "Repository path on build box"
    );
    assert_eq!(repo_path_label("Local", false), "Repository path");
    assert_eq!(repo_path_label("Local", false), REPO_PATH_LABEL);
}

/// [`build_box`], whose runtime is named "gpu box".
fn build_box_named_gpu_box() -> Workspace {
    Workspace::new(
        id(STUDIO),
        "build box".into(),
        Runtime {
            name: Some("gpu box".into()),
            ..Runtime::first_of(&id(STUDIO), Place::Ssh(build_example()))
        },
    )
}

/// A banner of `severity` reading `text`.
fn banner(text: &str, severity: BannerSeverity) -> BannerVm {
    BannerVm {
        text: text.into(),
        severity,
        hint: None,
    }
}

#[test]
fn the_card_says_the_workspace_and_its_runtime_apart() {
    let ws = build_box_named_gpu_box();
    let forward_always = PathInUse::PortForward(ForwardReason::Always {
        still_listens: None,
    });
    let vm = card_vm(
        &ws,
        "gpu box",
        &Connection::Connected,
        None,
        Some(&forward_always),
        false,
    );
    assert_eq!(vm.runtime_line, "Runtime: gpu box");
    assert_eq!(vm.default_name.as_deref(), Some("dev@build.example"));
    assert_eq!(
        vm.connection,
        [
            "Connected through an SSH port-forward",
            "This runtime always uses an SSH port-forward."
        ]
    );
    assert_eq!(
        vm.version,
        Some(format!("Daemon {}, protocol {}", VERSION, PROTOCOL))
    );
    assert_eq!(vm.version, Some(daemon_version_text()));
    assert_eq!(vm.a11y_label, "Workspace build box, connected");
    assert_eq!(vm.runtime_a11y_label, "Runtime: gpu box, connected");
    assert_eq!(
        vm.compact_a11y_label,
        "Workspace build box, Runtime: gpu box, connected"
    );
    assert_eq!(vm.tooltip, "build box\nRuntime: gpu box");
    assert_eq!(
        (vm.name.as_str(), vm.initial.as_str(), vm.status, vm.held),
        ("build box", "B", CardStatus::Connected, false)
    );

    // HTTPS: the port the daemon is reached on.
    let https = PathInUse::Https {
        host: "build.example".into(),
        port: 7443,
    };
    let vm = card_vm(
        &ws,
        "gpu box",
        &Connection::Connected,
        None,
        Some(&https),
        false,
    );
    assert_eq!(vm.connection, ["Connected over HTTPS, port 7443"]);
    // This computer: the word alone, and no default for a runtime with no
    // name of its own.
    let vm = card_vm(
        &Workspace::local(),
        THIS_COMPUTER_IN_SENTENCE,
        &Connection::Connected,
        None,
        None,
        false,
    );
    assert_eq!(vm.connection, ["Connected"]);
    assert_eq!(vm.default_name, None);
    assert_eq!(vm.runtime_line, "Runtime: This computer");

    // Reconnecting, under a warning banner: the connection's word, then the
    // banner's lines after its headline; no version.
    let warning = banner(
        "Reconnecting to the daemon on gpu box…\nno answer",
        BannerSeverity::Warning,
    );
    let vm = card_vm(
        &ws,
        "gpu box",
        &Connection::Reconnecting,
        Some(&warning),
        Some(&forward_always),
        false,
    );
    assert_eq!(vm.connection, ["Reconnecting…", "no answer"]);
    assert_eq!(vm.version, None);
    assert_eq!(vm.status, CardStatus::Connecting);
    assert_eq!(vm.a11y_label, "Workspace build box, connecting");
    assert_eq!(vm.runtime_a11y_label, "Runtime: gpu box, connecting");
    assert_eq!(
        vm.compact_a11y_label,
        "Workspace build box, Runtime: gpu box, connecting"
    );
    // The runtime is the same: its line, its default and the tooltip are.
    assert_eq!(
        (
            vm.runtime_line.as_str(),
            vm.default_name.as_deref(),
            vm.tooltip.as_str()
        ),
        (
            "Runtime: gpu box",
            Some("dev@build.example"),
            "build box\nRuntime: gpu box"
        )
    );
    let connecting = banner(
        "Connecting to the daemon on gpu box…",
        BannerSeverity::Warning,
    );
    let vm = card_vm(
        &ws,
        "gpu box",
        &Connection::Connecting,
        Some(&connecting),
        None,
        false,
    );
    assert_eq!(vm.connection, ["Connecting…"]);

    // Under an error banner: "Not connected", then the banner's text, one
    // line each.
    let error = banner(
        "SmithAgents is not installed on gpu box.",
        BannerSeverity::Error,
    );
    let vm = card_vm(
        &ws,
        "gpu box",
        &Connection::Reconnecting,
        Some(&error),
        Some(&https),
        false,
    );
    assert_eq!(
        vm.connection,
        ["Not connected", "SmithAgents is not installed on gpu box."]
    );
    assert_eq!(vm.version, None);
    assert_eq!(vm.status, CardStatus::Failed);
    assert_eq!(vm.a11y_label, "Workspace build box, not connected");
    assert_eq!(vm.runtime_a11y_label, "Runtime: gpu box, not connected");
    assert_eq!(
        vm.compact_a11y_label,
        "Workspace build box, Runtime: gpu box, not connected"
    );
    let two_lines = banner(
        "The daemon did not start on gpu box.\nsmithagentsd: no room left",
        BannerSeverity::Error,
    );
    assert_eq!(
        card_vm(
            &ws,
            "gpu box",
            &Connection::Reconnecting,
            Some(&two_lines),
            None,
            false
        )
        .connection,
        [
            "Not connected",
            "The daemon did not start on gpu box.",
            "smithagentsd: no room left"
        ]
    );

    // Held: the runtime's names say so; the Workspace's button's does not.
    let vm = card_vm(
        &ws,
        "gpu box",
        &Connection::Connected,
        None,
        Some(&forward_always),
        true,
    );
    assert!(vm.held);
    assert_eq!(
        vm.runtime_a11y_label,
        "Runtime: gpu box, connected, queue held"
    );
    assert_eq!(
        vm.compact_a11y_label,
        "Workspace build box, Runtime: gpu box, connected, queue held"
    );
    assert_eq!(vm.a11y_label, "Workspace build box, connected");

    // The texts, word for word.
    assert_eq!(
        (
            CONNECTED_TEXT,
            FORWARD_CONNECTED_TEXT,
            CONNECTING_TEXT,
            RECONNECTING_TEXT,
            CARD_NOT_CONNECTED_TEXT
        ),
        (
            "Connected",
            "Connected through an SSH port-forward",
            "Connecting…",
            "Reconnecting…",
            "Not connected"
        )
    );
    assert_eq!(connected_text(None), "Connected");
    assert_eq!(
        connected_text(Some(&https)),
        "Connected over HTTPS, port 7443"
    );
    assert_eq!(
        connected_text(Some(&forward_always)),
        FORWARD_CONNECTED_TEXT
    );
    assert_eq!(
        NOT_CONNECTED_TEXT, "Not connected to the daemon",
        "another text, as it is"
    );
}

// ---- A runtime's shown name --------------------------------------------------

/// A runtime at `place`, named `name`.
fn runtime(place: Place, name: Option<&str>) -> Runtime {
    Runtime {
        name: name.map(str::to_owned),
        ..Runtime::first_of(&id(STUDIO), place)
    }
}

#[test]
fn a_runtime_is_shown_by_its_name_or_its_default() {
    let here = |name: Option<&str>| runtime(Place::ThisComputer, name);
    let far = |name: Option<&str>| runtime(Place::Ssh(build_example()), name);
    assert_eq!(runtime_default_name(&Place::ThisComputer), THIS_COMPUTER);
    assert_eq!(
        runtime_default_name(&Place::Ssh(build_example())),
        "dev@build.example"
    );
    assert_eq!(THIS_COMPUTER_IN_SENTENCE, "this computer");
    assert_eq!(runtime_shown_name(&here(None)), "This computer");
    assert_eq!(runtime_in_sentence(&here(None)), "this computer");
    assert_eq!(runtime_shown_name(&far(None)), "dev@build.example");
    assert_eq!(runtime_in_sentence(&far(None)), "dev@build.example");
    assert_eq!(runtime_shown_name(&here(Some(" Laptop\n"))), "Laptop");
    assert_eq!(runtime_in_sentence(&here(Some("Laptop"))), "Laptop");
    assert_eq!(
        runtime_shown_name(&far(Some("\u{7}"))),
        "dev@build.example",
        "nothing left"
    );
    assert_eq!(
        runtime_in_sentence(&here(Some("\u{7}"))),
        "this computer",
        "nothing left"
    );
    assert_eq!(
        runtime_shown_name(&far(Some(&"é".repeat(70)))),
        "é".repeat(60)
    );
    assert_eq!(kept_shown_name(Some("old box"), 2), "old box");
    assert_eq!(kept_shown_name(None, 1), "Runtime 2");
    assert_eq!(kept_shown_name(Some(" "), 0), "Runtime 1");
    // What is stored is never the cleaned form.
    assert_eq!(here(Some(" Laptop\n")).name.as_deref(), Some(" Laptop\n"));
}

#[test]
fn a_runtime_name_is_optional_and_one_line() {
    assert_eq!(validate_runtime_name("  \t"), Ok(None));
    assert_eq!(validate_runtime_name(""), Ok(None));
    assert_eq!(
        validate_runtime_name(" build\nbox "),
        Ok(Some("build box".into()))
    );
    assert_eq!(
        validate_runtime_name(&"é".repeat(60)),
        Ok(Some("é".repeat(60)))
    );
    assert_eq!(validate_runtime_name(&"é".repeat(61)), Err(NAME_TOO_LONG));
}

/// Main, Studio (Laptop, an item of a kind this version does not know, build
/// box), Lab (its first runtime not usable, then a build box of its own) and
/// Annex (none usable).
fn four_workspaces() -> WorkspaceList {
    const LAB_BOX_RUNTIME: &str = "6b2c3d4e-5f60-4b7c-9d8e-0f1a2b3c4d99";
    let mut lab_box = build_box_runtime();
    lab_box["id"] = json!(LAB_BOX_RUNTIME);
    list_of(json!([
        {"id": "local", "name": "Main", "runtime": {"kind": "local"}},
        {"id": STUDIO, "name": "Studio", "runtime": {"kind": "local", "name": "Laptop"},
            "more_runtimes": [{"id": ORBITAL_RUNTIME, "kind": "orbital"}, build_box_runtime()]},
        {"id": LAB, "name": "Lab", "runtime": {"kind": "orbital"}, "more_runtimes": [lab_box]},
        {"id": ANNEX, "name": "Annex", "runtime": {"kind": "orbital"}},
    ]))
}

#[test]
fn a_workspace_is_opened_at_the_runtime_it_showed_last_or_its_first_usable_one() {
    let list = four_workspaces();
    let studio = list.get(&id(STUDIO)).unwrap();
    let shown = |remembered: Option<&str>| {
        runtime_to_show(studio, remembered).map(|runtime| runtime.id.to_string())
    };
    assert_eq!(shown(None).as_deref(), Some(STUDIO));
    assert_eq!(
        shown(Some(BUILD_BOX_RUNTIME)).as_deref(),
        Some(BUILD_BOX_RUNTIME)
    );
    // A remembered text that names no usable runtime falls back: "all", a
    // runtime this version cannot use, an id no runtime has, nothing.
    for gone in [
        "all",
        ORBITAL_RUNTIME,
        "9a8b7c6d-0000-4a3b-9c2d-1e0f9a8b7c6d",
        "",
    ] {
        assert_eq!(shown(Some(gone)).as_deref(), Some(STUDIO), "{gone}");
    }
    // A Workspace whose first runtime cannot be used opens at its next usable
    // one (D10).
    let lab = list.get(&id(LAB)).unwrap();
    assert_eq!(
        runtime_to_show(lab, None).map(|runtime| runtime.name.clone()),
        Some(Some("build box".to_owned()))
    );
    // None of whose runtimes can be used: no runtime, no Open, not in the
    // card's menu.
    let annex = list.get(&id(ANNEX)).unwrap();
    assert!(runtime_to_show(annex, None).is_none());
    let rows = workspace_rows(&list, &WorkspaceId::local(), Path::new(HOME));
    assert_eq!(
        rows.iter().map(|row| row.open_label).collect::<Vec<_>>(),
        [
            Some(BACK_TO_IT_LABEL),
            Some(OPEN_LABEL),
            Some(OPEN_LABEL),
            None
        ]
    );
    assert!(rows
        .iter()
        .flat_map(|row| &row.runtimes)
        .all(|runtime| !runtime
            .note
            .is_some_and(|note| note.starts_with("Not used"))));
    assert_eq!(
        card_choices(&list, &WorkspaceId::local())
            .iter()
            .map(|choice| choice.name.as_str())
            .collect::<Vec<_>>(),
        ["Main", "Studio", "Lab"]
    );
}

#[test]
fn the_card_says_the_runtime_shown_not_the_first() {
    let list = four_workspaces();
    let studio = list.get(&id(STUDIO)).unwrap();
    let build_box = RuntimeId::parse(BUILD_BOX_RUNTIME).unwrap();
    let vm = card_vm_at(
        studio,
        &build_box,
        "build box",
        &Connection::Connected,
        None,
        None,
        false,
    );
    assert_eq!(vm.runtime_line, "Runtime: build box");
    assert_eq!(vm.default_name.as_deref(), Some("dev@build.example"));
    assert_eq!(vm.runtime_a11y_label, "Runtime: build box, connected");
    assert_eq!(vm.tooltip, "Studio\nRuntime: build box");
    // The first runtime, shown, is the one the card said before.
    let first = card_vm(studio, "Laptop", &Connection::Connected, None, None, false);
    assert_eq!(first.runtime_line, "Runtime: Laptop");
    // A runtime the Workspace does not hold, or cannot use: the line is empty.
    for gone in [ORBITAL_RUNTIME, "9a8b7c6d-0000-4a3b-9c2d-1e0f9a8b7c6d"] {
        let gone = RuntimeId::parse(gone).unwrap();
        let vm = card_vm_at(
            studio,
            &gone,
            "build box",
            &Connection::Connected,
            None,
            None,
            false,
        );
        assert_eq!(vm.runtime_line, "Runtime: ", "{gone}");
    }
}

/// The keys of a runtime on another machine at `destination`, as the form
/// makes it.
fn ssh_runtime(destination: &str) -> Value {
    json!({"kind": "ssh", "destination": destination, "port": null,
        "home": "~/.smithagents", "data_path": "auto", "https_port": 7443,
        "https_listen": "0.0.0.0", "https_address": null})
}

#[test]
fn shown_names_differ_within_a_workspace() {
    // Studio: its first runtime on dev@build.example, unnamed; then "build
    // box" on dev@gpu.example; then a runtime this version cannot use, with
    // no name (index 2).
    let mut gpu = ssh_runtime("dev@gpu.example");
    gpu["id"] = json!("5b1c2d3e-4f5a-4b6c-8d7e-9f0a1b2c3d4e");
    gpu["name"] = json!("build box");
    let kept = json!({"id": "9a8b7c6d-5e4f-4a3b-8c2d-1e0f9a8b7c6d", "kind": "orbital"});
    let list = list_of(json!([
        {"id": "local", "name": "Main", "runtime": {"kind": "local"}},
        {"id": STUDIO, "name": "Studio", "runtime": ssh_runtime("dev@build.example"),
            "more_runtimes": [gpu, kept]},
    ]));
    let studio = &list.workspaces()[1];
    assert_eq!(studio.runtimes().len(), 3);
    assert_eq!(
        [0, 1, 2].map(|index| entry_shown_name(studio, index).unwrap()),
        ["dev@build.example", "build box", "Runtime 3"]
    );
    let others = other_shown_names(studio, 0);
    assert_eq!(others, ["build box", "Runtime 3"]);
    assert_eq!(
        other_shown_names(studio, 2),
        ["dev@build.example", "build box"]
    );
    assert_eq!(
        runtime_name_taken(&others, "Build Box").as_deref(),
        Some(
            "Another runtime of this Workspace is shown as build box. Give this one another name."
        )
    );
    assert_eq!(runtime_name_taken(&others, "Laptop"), None);
    // A kept runtime's shown name counts.
    assert_eq!(
        runtime_name_taken(&others, "runtime 3").as_deref(),
        Some(
            "Another runtime of this Workspace is shown as Runtime 3. Give this one another name."
        )
    );
}

/// Studio's runtime ids of the tests below.
const R1: &str = "0d3f8a52-9a4e-4f1b-8c2d-5e6f7a8b9c0e";
const R2: &str = "9a8b7c6d-5e4f-4a3b-8c2d-1e0f9a8b7c6d";

/// Studio, open at Laptop: this computer (the Workspace's id), build box
/// (`R1`), a runtime of a kind this version does not know (`R2`), and two
/// identical ssh items whose id cannot be used, so that they took none.
fn studio_with_kept_twins() -> WorkspaceList {
    let twin = json!({"id": 7, "kind": "ssh", "destination": "dev@gpu.example",
        "port": null, "home": "~/.smithagents", "data_path": "auto",
        "https_port": 7443, "https_listen": "0.0.0.0", "https_address": null});
    list_of(json!([
        {"id": "local", "name": "Main", "runtime": {"kind": "local"}},
        {"id": STUDIO, "name": "Studio", "runtime": {"kind": "local", "name": "Laptop"},
         "more_runtimes": [
            {"id": R1, "kind": "ssh", "name": "build box", "destination": "dev@build.example",
             "port": null, "home": "~/.smithagents", "data_path": "auto",
             "https_port": 7443, "https_listen": "0.0.0.0", "https_address": null},
            {"id": R2, "kind": "orbital", "name": "far"},
            twin.clone(),
            twin]},
    ]))
}

#[test]
fn every_runtime_has_a_row_found_by_its_id_and_a_menu() {
    let list = studio_with_kept_twins();
    let studio_id = id(STUDIO);
    let rows = workspace_rows_at(
        &list,
        &studio_id,
        &RuntimeId::of_workspace(&studio_id),
        Path::new(HOME),
    );
    let studio = &rows[1].runtimes;
    assert_eq!(
        studio
            .iter()
            .map(|row| row.shown.as_str())
            .collect::<Vec<_>>(),
        ["Laptop", "build box", "far", "Runtime 4", "Runtime 5"]
    );
    assert_eq!(studio[0].key, STUDIO);
    assert_eq!(studio[1].key, R1);
    assert_eq!(studio[2].key, R2);
    assert!(studio[3].key.starts_with("kept-") && studio[3].key.ends_with("-0"));
    assert!(
        studio[4].key.ends_with("-1"),
        "two that hold the same never share a key"
    );
    assert_eq!(studio[3].key[..21], studio[4].key[..21]);
    assert_eq!(
        studio[1].target,
        RuntimeRef::Id(RuntimeId::parse(R1).unwrap())
    );
    assert!(matches!(
        studio[3].target,
        RuntimeRef::Place { index: 3, .. }
    ));
    assert_eq!(
        studio.iter().map(|row| row.is_shown).collect::<Vec<_>>(),
        [true, false, false, false, false]
    );
    assert_eq!(
        studio[0].menu,
        RuntimeMenuVm {
            edit: true,
            remove: Some(false),
            reason: Some(SHOW_ANOTHER_FIRST),
            daemon: false
        }
    );
    assert_eq!(studio[1].menu, removable_menu(true, true));
    assert_eq!(studio[2].menu, removable_menu(false, false));
    assert!(studio[1].runtime.is_some() && studio[2].runtime.is_none());
    assert_eq!(studio[2].note, Some("Needs a newer SmithAgents"));

    // After build box is removed from the list, the others keep their keys.
    let keys: Vec<String> = studio.iter().map(|row| row.key.clone()).collect();
    let mut list = list;
    list.remove_runtime(&studio_id, &RuntimeRef::Id(RuntimeId::parse(R1).unwrap()))
        .unwrap();
    let rows = workspace_rows_at(
        &list,
        &studio_id,
        &RuntimeId::of_workspace(&studio_id),
        Path::new(HOME),
    );
    let after = &rows[1].runtimes;
    assert_eq!(
        after
            .iter()
            .map(|row| row.shown.as_str())
            .collect::<Vec<_>>(),
        ["Laptop", "far", "Runtime 3", "Runtime 4"]
    );
    assert_eq!(
        after.iter().map(|row| row.key.clone()).collect::<Vec<_>>(),
        [
            keys[0].clone(),
            keys[2].clone(),
            keys[3].clone(),
            keys[4].clone()
        ]
    );
}

#[test]
fn a_place_that_is_no_longer_there_names_nothing_and_never_panics() {
    let list = studio_with_kept_twins();
    let studio = &list.workspaces()[1];
    assert_eq!(entry_shown_name(studio, 9), None);
    assert_eq!(other_shown_names(studio, 9), shown_names(studio));
    assert_eq!(
        other_shown_names(studio, 0),
        ["build box", "far", "Runtime 4", "Runtime 5"]
    );
}

#[test]
fn a_name_a_runtime_already_shared_is_not_refused_again() {
    let others = ["dev@build.example".to_owned()];
    let taken = "Another runtime of this Workspace is shown as dev@build.example. Give this one another name.";
    assert_eq!(
        runtime_name_refused(&others, None, "dev@build.example").as_deref(),
        Some(taken),
        "a runtime being added"
    );
    assert_eq!(
        runtime_name_refused(&others, Some("dev@build.example"), "DEV@build.example"),
        None,
        "as it was"
    );
    assert_eq!(
        runtime_name_refused(&others, Some("gpu box"), "dev@build.example").as_deref(),
        Some(taken),
        "renamed into it"
    );
    assert_eq!(
        runtime_name_refused(&others, Some("gpu box"), "lab box"),
        None
    );
}

/// Main (built in): this computer, build box; Studio, open at Laptop:
/// Laptop, build box 2, "far" (kept, with an id); Lab: one runtime on
/// another machine; Annex: Laptop 2, then an item with no id (kept).
fn removable_list() -> WorkspaceList {
    let mut main_box = ssh_runtime("dev@main.example");
    main_box["id"] = json!("5b1c2d3e-4f5a-4b6c-8d7e-9f0a1b2c3d4e");
    main_box["name"] = json!("build box");
    let mut studio_box = ssh_runtime("dev@build.example");
    studio_box["id"] = json!(BUILD_BOX_RUNTIME);
    studio_box["name"] = json!("build box 2");
    list_of(json!([
        {"id": "local", "name": "Main", "runtime": {"kind": "local"},
         "more_runtimes": [main_box]},
        {"id": STUDIO, "name": "Studio", "runtime": {"kind": "local", "name": "Laptop"},
         "more_runtimes": [studio_box, {"id": R2, "kind": "orbital", "name": "far"}]},
        {"id": BLANK, "name": "Lab", "runtime": ssh_runtime("dev@lab.example")},
        {"id": ANNEX, "name": "Annex", "runtime": {"kind": "local", "name": "Laptop 2"},
         "more_runtimes": [{"kind": "ssh", "destination": 5}]},
    ]))
}

#[test]
fn a_runtimes_menu_offers_remove_by_the_designs_rules() {
    let list = removable_list();
    let rows = workspace_rows(&list, &id(STUDIO), Path::new(HOME));
    let menu = |workspace: usize, row: usize| rows[workspace].runtimes[row].menu;
    assert_eq!(
        menu(0, 0).remove,
        None,
        "the built-in Workspace's first runtime is never removed"
    );
    assert_eq!((menu(0, 1).remove, menu(0, 1).reason), (Some(true), None));
    assert_eq!(
        (menu(1, 0).remove, menu(1, 0).reason),
        (
            Some(false),
            Some("Show another runtime of this Workspace first, or open another Workspace.")
        )
    );
    assert_eq!(
        menu(1, 1).remove,
        Some(true),
        "a runtime of the open Workspace that is not shown"
    );
    assert_eq!(
        menu(1, 2),
        RuntimeMenuVm {
            edit: false,
            remove: Some(true),
            reason: None,
            daemon: false
        }
    );
    assert_eq!(
        (menu(2, 0).remove, menu(2, 0).reason),
        (
            Some(false),
            Some("A Workspace has at least one runtime. Add another runtime first, or remove the Workspace.")
        )
    );
    assert_eq!(
        (menu(3, 0).remove, menu(3, 0).reason),
        (
            Some(false),
            Some("The next runtime of this Workspace cannot take the first place in this version of SmithAgents. Remove that one first.")
        )
    );
    assert_eq!(menu(3, 1).remove, Some(true));
}

#[test]
fn the_question_before_a_runtime_is_removed_says_what_stays() {
    assert_eq!(
        remove_runtime_title("build box", "Studio"),
        "Remove build box from Studio?"
    );
    let list = removable_list();
    let studio = &list.workspaces()[1];
    let here = &studio.runtimes()[0];
    let build_box = &studio.runtimes()[1];
    let kept = &studio.runtimes()[2];
    let folder = Path::new("/path/to/folder");
    assert_eq!(
        remove_runtime_text(here, folder),
        "Its folder, /path/to/folder, stays on disk with its intents and chats. \
         Work it has queued keeps running until it is done. \
         Adding This computer to this Workspace again uses that folder again."
    );
    assert_eq!(
        remove_runtime_text(build_box, folder),
        "The daemon and everything in ~/.smithagents on dev@build.example stay as they are. \
         The daemon keeps running there until you stop it. If its agents have a sign-in folder \
         of their own on dev@build.example, it stays signed in there. Its agy-home and \
         logs/agy folders, if it has them, stay there too. \
         Adding that machine and folder again brings its agents and intents back."
    );
    assert_eq!(
        remove_runtime_text(kept, folder),
        "Nothing on disk is deleted."
    );
    assert_eq!(
        no_runtime_left_text("Lab"),
        " Lab then has no runtime this version of SmithAgents can open."
    );
    // The rows carry them: Laptop's text names Studio's folder; a runtime of
    // the built-in Workspace, the app home.
    let rows = workspace_rows(&list, &id(STUDIO), Path::new(HOME));
    assert_eq!(
        rows[1].runtimes[1].remove_title,
        "Remove build box 2 from Studio?"
    );
    assert_eq!(
        rows[1].runtimes[0].remove_text,
        remove_runtime_text(here, &workspace_folder(Path::new(HOME), &id(STUDIO)))
    );
    assert_eq!(
        rows[0].runtimes[1].remove_title,
        "Remove build box from Main?"
    );
}

#[test]
fn the_question_adds_a_sentence_when_the_runtime_is_the_last_one_this_version_can_use() {
    // Lab: Laptop 2, then "far" (kept): removing Laptop 2 leaves nothing
    // this version can open. Studio has Laptop too: build box's question
    // does not hold that sentence.
    let list = list_of(json!([
        {"id": "local", "name": "Main", "runtime": {"kind": "local"}},
        {"id": BLANK, "name": "Lab", "runtime": {"kind": "local", "name": "Laptop 2"},
         "more_runtimes": [{"id": R2, "kind": "orbital", "name": "far"}]},
        {"id": STUDIO, "name": "Studio", "runtime": {"kind": "local", "name": "Laptop"},
         "more_runtimes": [build_box_runtime()]},
    ]));
    let rows = workspace_rows(&list, &id(STUDIO), Path::new(HOME));
    let lab = &rows[1].runtimes[0];
    assert!(
        lab.remove_text
            .ends_with(" Lab then has no runtime this version of SmithAgents can open."),
        "{}",
        lab.remove_text
    );
    assert!(!rows[1].runtimes[1]
        .remove_text
        .contains("then has no runtime"));
    assert!(!rows[2].runtimes[1]
        .remove_text
        .contains("then has no runtime"));
    assert_eq!(rows[1].runtimes[1].remove_text, NEWER_REMOVE_TEXT);
}

#[test]
fn each_refusal_of_a_place_has_the_designs_sentence_and_its_field() {
    // Studio: Laptop and "build box" on dev@build.example; Lab: one runtime
    // on dev@gpu.example.
    let list = list_of(json!([
        {"id": "local", "name": "Main", "runtime": {"kind": "local"}},
        {"id": STUDIO, "name": "Studio", "runtime": {"kind": "local", "name": "Laptop"},
         "more_runtimes": [
            {"id": R1, "kind": "ssh", "name": "build box", "destination": "dev@build.example",
             "port": null, "home": "~/.smithagents", "data_path": "auto",
             "https_port": 7443, "https_listen": "0.0.0.0", "https_address": null}]},
        {"id": BLANK, "name": "Lab", "runtime": ssh_runtime("dev@gpu.example")},
    ]));
    let build_example = Place::Ssh(build_example());
    let text = |refused: PlaceRefused, place: &Place| place_refused_text(&list, &refused, place);
    assert_eq!(
        text(PlaceRefused::TooMany, &Place::ThisComputer),
        (
            FormField::Buttons,
            "A Workspace has at most 16 runtimes.".into()
        )
    );
    assert_eq!(
        text(PlaceRefused::ThisComputerTaken, &Place::ThisComputer),
        (
            FormField::Where,
            "This computer is already a runtime of this Workspace.".into()
        )
    );
    assert_eq!(
        text(PlaceRefused::MachineTaken, &build_example),
        (
            FormField::Destination,
            "dev@build.example is already a runtime of this Workspace.".into()
        )
    );
    let taken = PlaceRefused::DaemonTaken {
        workspace: id(STUDIO),
        runtime: RuntimeId::parse(R1).unwrap(),
    };
    assert_eq!(
        text(taken, &build_example),
        (
            FormField::Home,
            "~/.smithagents on dev@build.example is already the runtime build box of Studio. \
             A daemon belongs to one Workspace: choose another folder on that machine."
                .into()
        )
    );
    // A runtime that is shown by its default, in a Workspace shown by its id.
    let gpu = Place::Ssh(SshRuntime::new(
        Destination::parse("dev@gpu.example").unwrap(),
    ));
    let taken = PlaceRefused::DaemonTaken {
        workspace: id(BLANK),
        runtime: RuntimeId::of_workspace(&id(BLANK)),
    };
    assert_eq!(
        text(taken, &gpu).1,
        "~/.smithagents on dev@gpu.example is already the runtime dev@gpu.example of Lab. \
         A daemon belongs to one Workspace: choose another folder on that machine."
    );
    assert_eq!(add_runtime_title("Studio"), "Add a runtime to Studio");
    assert_eq!(
        (
            ADD_RUNTIME_ITEM,
            ADD_RUNTIME_BUTTON,
            FIRST_RUNTIME_CAPTION,
            MORE_RUNTIMES_LATER_TEXT
        ),
        (
            "Add runtime…",
            "Add runtime",
            "First runtime",
            "You can add more runtimes later."
        )
    );
    assert_eq!(
        PAGE_INTRO,
        "A Workspace groups repositories, agents, queues and routines in this app. Its agents \
         run on its runtimes: this computer, and other machines you add."
    );
}

#[test]
fn a_workspaces_menu_adds_a_runtime_until_it_has_sixteen() {
    // Main; Studio (open): Laptop and a runtime on another machine; Lab: one
    // runtime on another machine; Annex: this computer and fifteen others,
    // sixteen in all.
    let more: Vec<Value> = (0..15)
        .map(|n| {
            let mut runtime = ssh_runtime(&format!("dev@box{n}.example"));
            runtime["id"] = json!(format!("00000000-0000-4000-8000-{n:012}"));
            runtime
        })
        .collect();
    let annex = "6b2c3d4e-5f60-4b7c-9d8e-0f1a2b3c4d5e";
    let list = list_of(json!([
        {"id": "local", "name": "Main", "runtime": {"kind": "local"}},
        {"id": STUDIO, "name": "Studio", "runtime": {"kind": "local", "name": "Laptop"},
         "more_runtimes": [build_box_runtime()]},
        {"id": BLANK, "name": "Lab", "runtime": ssh_runtime("dev@gpu.example")},
        {"id": annex, "name": "Annex", "runtime": {"kind": "local"}, "more_runtimes": more},
    ]));
    let rows = workspace_rows(&list, &id(STUDIO), Path::new(HOME));
    assert_eq!(
        rows[1].menu,
        WorkspaceMenuVm {
            rename: true,
            remove: Some(false),
            reason: Some(OPEN_ANOTHER_FIRST),
            add_runtime: true,
            add_reason: None
        }
    );
    assert!(rows[0].menu.add_runtime, "the built-in Workspace too");
    assert!(rows[2].menu.add_runtime);
    assert_eq!(rows[3].runtimes.len(), 16);
    assert_eq!(
        (rows[3].menu.add_runtime, rows[3].menu.add_reason),
        (false, Some("A Workspace has at most 16 runtimes."))
    );
    assert_eq!(MAX_RUNTIMES_TEXT, "A Workspace has at most 16 runtimes.");
    // The text and the limit are one number.
    assert_eq!(
        MAX_RUNTIMES_TEXT,
        format!("A Workspace has at most {MAX_RUNTIMES} runtimes.")
    );
    assert_eq!(
        (
            rows[0].has_this_computer,
            rows[1].has_this_computer,
            rows[2].has_this_computer,
            rows[3].has_this_computer
        ),
        (true, true, false, true)
    );
    assert_eq!(
        THIS_COMPUTER_TAKEN_TEXT,
        "This computer is already a runtime of this Workspace."
    );
}

#[test]
fn the_selector_is_a_line_for_one_usable_runtime_and_a_menu_for_several() {
    // Main: this computer alone. Lab: gpu box and one it cannot use (a kind
    // this version does not know). Studio: Laptop; a runtime of an unknown
    // kind named "far"; build box; an SSH item whose port is refused, with
    // no name (kept, "Runtime 4").
    let mut refused = ssh_runtime("dev@spare.example");
    refused["port"] = json!(70000);
    let mut gpu = ssh_runtime("dev@gpu.example");
    gpu["name"] = json!("gpu box");
    let list = list_of(json!([
        {"id": "local", "name": "Main", "runtime": {"kind": "local"}},
        {"id": LAB, "name": "Lab", "runtime": gpu,
            "more_runtimes": [{"kind": "orbital"}]},
        {"id": STUDIO, "name": "Studio", "runtime": {"kind": "local", "name": "Laptop"},
            "more_runtimes": [
                {"id": ORBITAL_RUNTIME, "kind": "orbital", "name": "far"},
                build_box_runtime(),
                refused,
            ]},
    ]));
    let (main, lab, studio) = (
        list.get(&WorkspaceId::local()).unwrap(),
        list.get(&id(LAB)).unwrap(),
        list.get(&id(STUDIO)).unwrap(),
    );
    assert_eq!(selector_vm(main, &first_shown(main)), None);
    assert_eq!(
        selector_vm(lab, &first_shown(lab)),
        None,
        "one it can use: a runtime it cannot use does not make a menu"
    );
    let build_box = RuntimeId::parse(BUILD_BOX_RUNTIME).unwrap();
    let rows = selector_vm(studio, &build_box).unwrap().rows;
    assert_eq!(
        rows.iter()
            .map(|row| (row.label.as_str(), row.runtime.is_some(), row.checked))
            .collect::<Vec<_>>(),
        [
            ("Laptop", true, false),
            ("build box", true, true),
            ("far · Needs a newer SmithAgents", false, false),
            (
                "Runtime 4 · This version of SmithAgents cannot read this runtime.",
                false,
                false
            ),
        ]
    );
    assert_eq!(rows[1].key, BUILD_BOX_RUNTIME);
    assert_eq!(rows[1].runtime, Some(build_box.clone()));
    assert_eq!(rows[2].key, ORBITAL_RUNTIME);
    assert!(
        rows[3].key.starts_with("kept-"),
        "a kept runtime that took no id: {}",
        rows[3].key
    );
    assert_eq!(RUNTIMES_ITEM, "Runtimes…");
    let vm = card_vm_at(
        studio,
        &build_box,
        "build box",
        &Connection::Connected,
        None,
        None,
        true,
    );
    assert!(vm.selector.is_some());
    assert_eq!(vm.runtime_initial, "B");
    assert_eq!(
        vm.runtime_a11y_label,
        "Runtime: build box, connected, queue held"
    );
    assert_eq!(vm.a11y_label, "Workspace Studio, connected");
    // One usable runtime: no selector.
    let one = card_vm(
        main,
        "This computer",
        &Connection::Connected,
        None,
        None,
        false,
    );
    assert_eq!(one.selector, None);
}

#[test]
fn the_card_carries_the_default_programs_label_and_the_count() {
    let list = list_of(json!([{"id": "local", "name": "Main", "runtime": {"kind": "local"}}]));
    let main = &list.workspaces()[0];
    let card = |held| {
        card_vm(
            main,
            "This computer",
            &Connection::Connected,
            None,
            None,
            held,
        )
    };
    let plain = card(false);
    let card_of = card_with_sign_ins(plain.clone(), Some("Max (personal)"), 2);
    assert_eq!(
        card_of.runtime_line,
        "Runtime: This computer · Max (personal)"
    );
    assert_eq!(card_of.plain_runtime_line, "Runtime: This computer");
    // No count in the expanded card's names: its button says it.
    assert_eq!(
        card_of.tooltip,
        "Main\nRuntime: This computer · Max (personal)"
    );
    assert_eq!(
        card_of.runtime_a11y_label,
        "Runtime: This computer · Max (personal), connected"
    );
    assert_eq!(
        card_of.compact_a11y_label,
        "Workspace Main, Runtime: This computer · Max (personal), connected, 2 signed out"
    );
    assert_eq!(
        card_of.compact_runtime_a11y_label,
        "Runtime: This computer · Max (personal), connected, 2 signed out"
    );
    assert_eq!(card_of.a11y_label, plain.a11y_label);

    // Held: the queue's words come before the count.
    let held = card_with_sign_ins(card(true), Some("Max (personal)"), 2);
    assert_eq!(
        held.runtime_a11y_label,
        "Runtime: This computer · Max (personal), connected, queue held"
    );
    assert_eq!(
        held.compact_a11y_label,
        "Workspace Main, Runtime: This computer · Max (personal), connected, queue held, 2 signed out"
    );
    assert_eq!(
        held.compact_runtime_a11y_label,
        "Runtime: This computer · Max (personal), connected, queue held, 2 signed out"
    );

    // A count without a label, and a label without a count.
    let count_only = card_with_sign_ins(plain.clone(), None, 1);
    assert_eq!(count_only.runtime_line, "Runtime: This computer");
    assert_eq!(
        count_only.compact_a11y_label,
        "Workspace Main, Runtime: This computer, connected, 1 signed out"
    );
    let label_only = card_with_sign_ins(plain.clone(), Some("Max (personal)"), 0);
    assert_eq!(
        label_only.compact_a11y_label,
        "Workspace Main, Runtime: This computer · Max (personal), connected"
    );

    // No label and none signed out: the card as it was made.
    let untouched = card_with_sign_ins(plain.clone(), None, 0);
    assert_eq!(untouched, plain);
    assert_eq!(plain.plain_runtime_line, plain.runtime_line);
    assert_eq!(plain.compact_runtime_a11y_label, plain.runtime_a11y_label);
    // Applying it twice does not stack a label.
    assert_eq!(
        card_with_sign_ins(card_of.clone(), Some("Max (personal)"), 2),
        card_of
    );
}

#[test]
fn the_push_changes_only_the_default_isolation() {
    let mut stored = AgentDefaults {
        queue_limit: Some(2),
        ..AgentDefaults::default()
    };
    stored.isolation.container.memory_mb = 8192;
    stored.isolation.sandbox.default = Some(SandboxKind::StrandsBox);
    let sent = isolation_push(Some(Isolation::Container), Some(&stored))
        .unwrap_or_else(|| panic!("a push for Container"));
    assert_eq!(sent.isolation.default, Isolation::Container);
    assert_eq!(
        AgentDefaults {
            isolation: IsolationSettings {
                default: Isolation::Worktree,
                ..sent.isolation.clone()
            },
            ..sent
        },
        stored
    );
    assert_eq!(isolation_push(None, Some(&stored)), None);
    assert_eq!(
        isolation_push(Some(Isolation::Worktree), Some(&stored)),
        None,
        "only Container is ever sent"
    );
    assert_eq!(isolation_push(Some(Isolation::Container), None), None);
}
