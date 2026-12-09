//! The root opens a Workspace at one of its runtimes (the one it showed last,
//! or its first usable one) and can show another of them: the shell is built
//! again at that runtime, and no other. Headless (`#[gpui_kit::test]`): no
//! daemon, no `ssh`, no network; another machine is a scripted remote that
//! the root never has to reach, or `common::root::no_remote`. Every app home
//! is a scratch folder.
//!
//! Studio's runtimes are "Laptop" (this computer, with Studio's own id) and
//! "build box" (another machine): the Workspace and its runtimes have
//! different names, so a sentence that names the wrong one fails.
//!
//! Kit names are imported one by one: with `test-support` on, a glob import
//! would bring in GPUI's `test` attribute and shadow the built-in `#[test]`.

mod common;

use std::cell::RefCell;
use std::fs;
use std::path::Path;
use std::rc::Rc;
use std::time::Duration;

use common::intents::intent;
use common::page::{
    choose_in_menu, click, current_shell, dialog_open, disabled, drawn, fill, frame, has_focus,
    label, menu_lines, name, open_id, open_menu_of, open_runtime_menu, open_with, open_with_host,
    press, read_json, shell_state, status_text, until,
};
use common::remote::{scripted_config, Asked, ScriptedRemote};
use common::root::{
    linked_shells, no_remote, offline_shells_at, offline_shells_at_with_sign_ins, scripted_remote,
};
use common::secrets::api_error;
use common::sign_ins::{held, one_row, sign_ins_overview, SignInReply};
use common::ui::{agent, allow_link_threads};
use gpui_kit::base::{test_support, Root};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AppContext as _, ElementId, Entity, Role, TestAppContext, WindowHandle};
use serde_json::{json, Value};
use smithagents_app::app_root::AppRoot;
use smithagents_app::app_state::AppStateStore;
use smithagents_app::check_vm::ONE_OPERATION_TEXT;
use smithagents_app::install_vm::NOT_FOLLOWED_RUNTIME_TEXT;
use smithagents_app::link::AssignError;
use smithagents_app::model::Action;
use smithagents_app::view_models::LeftPaneMode;
use smithagents_app::views::intents::{intent_card_id, QUEUED_REASON_ID};
use smithagents_app::views::rail::RailEntry;
use smithagents_app::views::settings::{
    ASSIGN_ERROR_ID, ASSIGN_FORM_ID, ASSIGN_HALF_DONE_ID, ASSIGN_SAVE_ID,
};
use smithagents_app::views::sign_ins::assign_open_id;
use smithagents_app::views::status_bar::STATUS_BAR_ID;
use smithagents_app::views::workspaces::{
    check_line_id, runtime_choice_id, runtime_menu_id, runtime_row_id, step_row_id,
    workspace_choice_id, workspace_menu_id, workspace_open_id, PageEvent, ADD_RUNTIME_ID,
    ADD_RUNTIME_ITEM_ID, BACK_ID, CANCEL_FORM_ID, CARD_ID, CARD_MARKER_ID, CARD_RUNTIME_ID,
    CARD_RUNTIME_MARKER_ID, CARD_RUNTIME_MARK_ID, CHECK_BUTTON_ID, CHECK_RUNNING_ID, CREATE_ID,
    DAEMON_QUESTION_CANCEL_ID, DAEMON_QUESTION_CONFIRM_ID, DAEMON_QUESTION_TEXT_ID,
    DAEMON_QUESTION_TITLE_ID, DESTINATION_ERROR_ID, DESTINATION_INPUT_ID, FORM_BUSY_ID,
    FORM_ERROR_ID, FORM_ID, FORM_ISOLATION_CONTAINER_ID, FORM_ISOLATION_WORKTREE_ID, FORM_TITLE_ID,
    HOME_ERROR_ID, HOME_INPUT_ID, HTTPS_PORT_INPUT_ID, INTRO_ID, NAME_INPUT_ID, NEW_WORKSPACE_ID,
    PANEL_CLOSE_ID, REMOVE_CANCEL_ID, REMOVE_CONFIRM_ID, REMOVE_DESCRIPTION_ID, REMOVE_ERROR_ID,
    REMOVE_TITLE_ID, RUNTIMES_CAPTION_ID, RUNTIMES_ITEM_ID, RUNTIME_GROUP_ID,
    RUNTIME_GROUP_NOTE_ID, RUNTIME_INFO_ID, RUNTIME_NAME_ERROR_ID, RUNTIME_NAME_INPUT_ID, SAVE_ID,
    SSH_FIELDS_ID, SSH_FIELDS_REASON_ID, SSH_PORT_INPUT_ID, STEPS_ID, STEPS_TITLE_ID, WHERE_ID,
    WHERE_LOCAL_ID, WHERE_LOCAL_REASON_ID, WHERE_SSH_ID,
};
use smithagents_app::workspace_vm::{
    card_choices, remove_folders_text, workspace_rows, LAST_RUNTIME_TEXT, SHOW_ANOTHER_FIRST,
};
use smithagents_app::workspaces::{
    workspace_folder, Place, RuntimeId, RuntimeRef, SignInFolders, SshRuntime, WorkspaceId,
    LIST_READ_ONLY_TEXT, MORE_RUNTIMES_UNREADABLE_TEXT,
};
use smithagents_center_host::{HostCall, RecordingHost};
use smithagents_client::remote::{BinFolder, DaemonFound, Destination, RemoteError};
use smithagents_core::daemon::{DaemonInfo, DaemonToken, DaemonVersion};
use smithagents_core::intent::{IntentState, Phase};
use smithagents_core::limits::LimitsStatus;
use smithagents_core::sign_ins::SignInHoldReason;
use smithagents_test_support::machine_check;

const STUDIO: &str = "7c0e6c1e-6f0b-4c53-9d0b-1f6f0f5e2a11";
/// Build box's runtime, the second of Studio.
const BUILD_BOX_RUNTIME: &str = "0d3f8a52-9a4e-4f1b-8c2d-5e6f7a8b9c0e";
/// A runtime of a kind this version does not know, the third of Studio.
const ORBITAL_RUNTIME: &str = "9a8b7c6d-5e4f-4a3b-8c2d-1e0f9a8b7c6d";
/// Laptop's runtime where Laptop is not the first.
const LAPTOP_RUNTIME: &str = "5b1c2d3e-4f5a-4b6c-8d7e-9f0a1b2c3d4e";
const LAB: &str = "8c3d4e5f-6a7b-4c8d-9e0f-1a2b3c4d5e6f";

/// The Connect row once the runtime it followed was no longer shown.
fn not_followed() -> String {
    format!("Connect: done, {NOT_FOLLOWED_RUNTIME_TEXT}")
}

fn studio() -> WorkspaceId {
    WorkspaceId::parse(STUDIO).unwrap_or_else(|| panic!("STUDIO is a Workspace id"))
}

fn laptop() -> RuntimeId {
    RuntimeId::of_workspace(&studio())
}

fn build_box() -> RuntimeId {
    RuntimeId::parse(BUILD_BOX_RUNTIME)
        .unwrap_or_else(|| panic!("BUILD_BOX_RUNTIME is a runtime id"))
}

/// Build box, as the file has it.
fn build_box_runtime(id: &str) -> Value {
    json!({"id": id, "kind": "ssh", "name": "build box", "destination": "dev@build.example",
        "port": null, "home": "~/.smithagents", "data_path": "auto", "https_port": 7443,
        "https_listen": "0.0.0.0", "https_address": null})
}

/// Studio (STUDIO) with "Laptop" on this computer, "build box"
/// (BUILD_BOX_RUNTIME) on dev@build.example and a runtime of a kind this
/// version does not know (ORBITAL_RUNTIME); Main. Studio was opened last.
fn two_runtimes() -> Value {
    json!({"version": 1, "last_opened": STUDIO, "workspaces": [
        {"id": "local", "name": "Main", "runtime": {"kind": "local"}},
        {"id": STUDIO, "name": "Studio", "runtime": {"kind": "local", "name": "Laptop"},
            "more_runtimes": [
                build_box_runtime(BUILD_BOX_RUNTIME),
                {"id": ORBITAL_RUNTIME, "kind": "orbital"},
            ]},
    ]})
}

/// The Workspace's and the runtime's ids the factory was asked for last.
fn asked_last(asked: &common::root::Asked<(WorkspaceId, RuntimeId)>) -> (String, String) {
    let asked = asked.borrow();
    let Some((workspace, runtime)) = asked.last() else {
        panic!("no shell was built");
    };
    (workspace.to_string(), runtime.to_string())
}

/// How many shells the factory was asked for.
fn built(asked: &common::root::Asked<(WorkspaceId, RuntimeId)>) -> usize {
    asked.borrow().len()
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

fn shown(cx: &mut TestAppContext, root: &Entity<AppRoot>) -> String {
    root.read_with(cx, |root, _| root.shown_runtime().to_string())
}

/// Writes Studio's `app-state.json` as `file` says it, in its folder.
fn write_studio_state(home: &Path, file: &Value) -> std::path::PathBuf {
    let folder = workspace_folder(home, &studio());
    fs::create_dir_all(&folder).unwrap_or_else(|e| panic!("cannot make Studio's folder: {e}"));
    let path = folder.join("app-state.json");
    let bytes = serde_json::to_vec(file).unwrap_or_else(|e| panic!("not JSON: {e}"));
    fs::write(&path, bytes).unwrap_or_else(|e| panic!("cannot write the app state: {e}"));
    path
}

#[gpui_kit::test]
fn a_workspace_opens_at_its_first_usable_runtime_and_the_root_shows_another(
    cx: &mut TestAppContext,
) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    let (shells, asked) = offline_shells_at(&home, |_| vec![]);
    let (window, root) = open_with(cx, &home, two_runtimes(), no_remote(&home), shells, false);
    let studio_folder = workspace_folder(&home, &studio());
    let before_list = read_json(&home.join("app-workspaces.json"));

    assert_eq!(
        asked_last(&asked),
        (STUDIO.into(), STUDIO.into()),
        "its first runtime has the Workspace's id"
    );
    assert_eq!(shown(cx, &root), STUDIO);
    assert_eq!(
        label(cx, window, CARD_RUNTIME_ID),
        "Runtime: Laptop, connected"
    );
    assert!(
        !studio_folder.join("app-state.json").exists(),
        "opening writes nothing to app-state.json"
    );

    let first_shell = current_shell(cx, &root);
    show(cx, window, &root, &build_box());
    assert_ne!(
        current_shell(cx, &root),
        first_shell,
        "the shell is built again"
    );
    assert_eq!(
        asked_last(&asked),
        (STUDIO.into(), BUILD_BOX_RUNTIME.into())
    );
    assert_eq!(shown(cx, &root), BUILD_BOX_RUNTIME);
    assert_eq!(
        label(cx, window, CARD_RUNTIME_ID),
        "Runtime: build box, connected"
    );
    assert_eq!(open_id(cx, &root).as_str(), STUDIO, "the same Workspace");
    assert_eq!(
        read_json(&home.join("app-workspaces.json")),
        before_list,
        "the list is not written for it"
    );
    assert_eq!(
        read_json(&studio_folder.join("app-state.json"))["shown_runtime"],
        BUILD_BOX_RUNTIME
    );

    // Shown again, it builds nothing; a runtime of another Workspace, a kept
    // one and one nobody has build nothing either.
    let built_so_far = built(&asked);
    let shell = current_shell(cx, &root);
    for nothing in [
        build_box(),
        RuntimeId::of_workspace(&WorkspaceId::local()),
        RuntimeId::parse(ORBITAL_RUNTIME).unwrap(),
        RuntimeId::parse("9a8b7c6d-0000-4a3b-9c2d-1e0f9a8b7c6d").unwrap(),
    ] {
        show(cx, window, &root, &nothing);
        assert_eq!(built(&asked), built_so_far, "{nothing}");
        assert_eq!(current_shell(cx, &root), shell, "{nothing}");
        assert_eq!(shown(cx, &root), BUILD_BOX_RUNTIME, "{nothing}");
    }

    // Main opened and Studio opened again: it opens at build box.
    open_workspace(cx, window, &root, &WorkspaceId::local());
    assert_eq!(open_id(cx, &root), WorkspaceId::local());
    assert_eq!(asked_last(&asked), ("local".into(), "local".into()));
    open_workspace(cx, window, &root, &studio());
    assert_eq!(
        asked_last(&asked),
        (STUDIO.into(), BUILD_BOX_RUNTIME.into())
    );
    assert_eq!(shown(cx, &root), BUILD_BOX_RUNTIME);

    // The app started again on the same home: Studio opens at build box.
    let (shells, started_again) = offline_shells_at(&home, |_| vec![]);
    let (_window, again) = open_with(cx, &home, Value::Null, no_remote(&home), shells, false);
    assert_eq!(open_id(cx, &again), studio());
    assert_eq!(
        asked_last(&started_again),
        (STUDIO.into(), BUILD_BOX_RUNTIME.into())
    );
    assert_eq!(shown(cx, &again), BUILD_BOX_RUNTIME);
}

#[gpui_kit::test]
fn a_runtime_switch_drops_the_sign_ins_of_the_runtime_it_leaves(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("no home: {e}"));
    let home = dir.path().to_owned();
    let (shells, _asked) = offline_shells_at(&home, |_| vec![]);
    let (window, root) = open_with(cx, &home, two_runtimes(), no_remote(&home), shells, false);
    let shown_runtime = |cx: &mut TestAppContext, root: &Entity<AppRoot>| {
        current_shell(cx, root).read_with(cx, |shell, cx| {
            shell
                .services()
                .meta
                .read(cx)
                .shown_runtime()
                .map(|runtime| runtime.id.to_string())
        })
    };
    assert_eq!(shown_runtime(cx, &root), Some(STUDIO.to_owned()));

    // The runtime shown has said how it is signed in.
    shell_state(cx, &root).update(cx, |state, cx| {
        state.dispatch(Action::SignInsLoaded(one_row()), cx);
    });
    cx.run_until_parked();
    assert!(
        current_shell(cx, &root).read_with(cx, |shell, cx| shell
            .services()
            .sign_ins
            .read(cx)
            .sign_ins()
            .is_some()),
        "the runtime shown holds its sign-ins"
    );

    show(cx, window, &root, &build_box());

    assert_eq!(shown(cx, &root), BUILD_BOX_RUNTIME);
    assert_eq!(
        shown_runtime(cx, &root),
        Some(BUILD_BOX_RUNTIME.to_owned()),
        "the new shell knows its runtime"
    );
    assert!(
        current_shell(cx, &root).read_with(cx, |shell, cx| shell
            .services()
            .sign_ins
            .read(cx)
            .sign_ins()
            .is_none()),
        "nothing of the runtime left is shown"
    );
    assert!(
        shell_state(cx, &root).read_with(cx, |state, _| state.model().sign_ins().is_none()),
        "the new shell's model starts with no overview"
    );
}

/// The reason the queued intent's card gives, on the Intents pane of the
/// shell shown (none while the card is not drawn).
fn queued_reason(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    root: &Entity<AppRoot>,
    id: smithagents_core::ids::IntentId,
) -> Vec<String> {
    shell_state(cx, root).update(cx, |state, cx| {
        state.set_right_entry(RailEntry::Intents, cx)
    });
    frame(cx, window);
    click(cx, window, intent_card_id(id));
    let mut texts = Vec::new();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        texts = test_support::texts(window)
            .iter()
            .filter(|text| text.path().contains(&ElementId::from(QUEUED_REASON_ID)))
            .map(|text| text.text().to_owned())
            .collect();
    })
    .unwrap_or_else(|e| panic!("the window is gone: {e}"));
    texts
}

#[gpui_kit::test]
fn a_runtime_switch_shows_the_new_runtimes_holds_only(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("no home: {e}"));
    let home = dir.path().to_owned();
    let (shells, _asked) = offline_shells_at(&home, |_| vec![]);
    let (window, root) = open_with(cx, &home, two_runtimes(), no_remote(&home), shells, false);
    let queued = intent("me", IntentState::Queued, Phase::Review);
    let held_overview = || {
        let mut overview = one_row();
        overview.sign_ins[0] = held(overview.sign_ins[0].clone(), SignInHoldReason::SignedOut);
        overview
    };
    let load = |cx: &mut TestAppContext, action: Action| {
        shell_state(cx, &root).update(cx, |state, cx| state.dispatch(action, cx));
        frame(cx, window);
    };

    // Laptop holds Claude Code: the line and the queued intent's reason say so.
    load(cx, Action::IntentsLoaded(vec![queued.clone()]));
    load(cx, Action::SignInsLoaded(held_overview()));
    assert!(drawn(cx, window, CARD_RUNTIME_MARK_ID));
    assert_eq!(
        queued_reason(cx, window, &root, queued.id),
        ["Waiting: Claude Code is not signed in. Sign-ins says how."]
    );

    // Build box has said nothing yet: neither is shown, though the intent is.
    show(cx, window, &root, &build_box());
    load(cx, Action::IntentsLoaded(vec![queued.clone()]));
    assert!(!drawn(cx, window, CARD_RUNTIME_MARK_ID));
    assert_eq!(
        queued_reason(cx, window, &root, queued.id),
        ["Waiting for a free agent slot."]
    );

    // Laptop again: nothing until its overview is read, then shown again.
    show(cx, window, &root, &laptop());
    load(cx, Action::IntentsLoaded(vec![queued.clone()]));
    assert!(!drawn(cx, window, CARD_RUNTIME_MARK_ID));
    load(cx, Action::SignInsLoaded(held_overview()));
    assert!(drawn(cx, window, CARD_RUNTIME_MARK_ID));
    assert_eq!(
        queued_reason(cx, window, &root, queued.id),
        ["Waiting: Claude Code is not signed in. Sign-ins says how."]
    );
}

#[gpui_kit::test]
fn a_runtime_switch_closes_an_open_assign_form_and_its_late_answer_changes_nothing(
    cx: &mut TestAppContext,
) {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("no home: {e}"));
    let home = dir.path().to_owned();
    let (shells, _asked, sign_ins) = offline_shells_at_with_sign_ins(&home, |_| vec![]);
    let (window, root) = open_with(cx, &home, two_runtimes(), no_remote(&home), shells, false);
    // The runtime shown has said how it is signed in; Settings shows the
    // Assign form of Claude Code's row, and its Save waits for the daemon.
    shell_state(cx, &root).update(cx, |state, cx| {
        state.dispatch(Action::SignInsLoaded(sign_ins_overview()), cx);
        state.reveal(RailEntry::Settings, cx);
    });
    frame(cx, window);
    click(cx, window, assign_open_id("agents:claude_code"));
    assert!(drawn(cx, window, ASSIGN_FORM_ID), "the form is open");
    click(cx, window, ASSIGN_SAVE_ID);
    let left = sign_ins.borrow()[0].clone();
    assert_eq!(left.calls.borrow().len(), 1, "the save waits");

    show(cx, window, &root, &build_box());
    assert_eq!(shown(cx, &root), BUILD_BOX_RUNTIME);
    shell_state(cx, &root).update(cx, |state, cx| state.reveal(RailEntry::Settings, cx));
    frame(cx, window);
    assert!(!drawn(cx, window, ASSIGN_FORM_ID), "no form is left");

    // The left runtime's daemon refuses the save now: nothing of it shows.
    left.answer(SignInReply::AssignFailed(AssignError {
        done: 0,
        error: api_error(400, "invalid_label", "A label is 1 to 60 characters."),
    }));
    cx.run_until_parked();
    frame(cx, window);
    for id in [ASSIGN_FORM_ID, ASSIGN_ERROR_ID, ASSIGN_HALF_DONE_ID] {
        assert!(!drawn(cx, window, id), "{id} after the late answer");
    }
    let shown_now = sign_ins.borrow()[1].clone();
    assert!(
        shown_now.calls.borrow().is_empty(),
        "the new shell's daemon saw no call"
    );
}

#[gpui_kit::test]
fn each_runtime_keeps_its_own_remembered_values(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    let (shells, _) = offline_shells_at(&home, |_| vec![]);
    let (window, root) = open_with(cx, &home, two_runtimes(), no_remote(&home), shells, false);
    let state_file = workspace_folder(&home, &studio()).join("app-state.json");

    // At Laptop: a tool, and the right pane.
    shell_state(cx, &root).update(cx, |state, cx| {
        state.set_bottom_tool("github:issues".into(), cx);
        state.set_right_entry(RailEntry::Intents, cx);
    });
    show(cx, window, &root, &build_box());
    assert_eq!(
        shell_state(cx, &root).read_with(cx, |state, _| state.bottom_tool().map(str::to_owned)),
        None,
        "build box has no tool of its own yet"
    );
    assert_eq!(
        shell_state(cx, &root).read_with(cx, |state, _| state.right_entry()),
        RailEntry::Intents,
        "the right pane chosen at Laptop is the one build box's shell opens with"
    );
    shell_state(cx, &root).update(cx, |state, cx| {
        state.set_bottom_tool("linear:issues".into(), cx)
    });
    show(cx, window, &root, &laptop());
    assert_eq!(
        shell_state(cx, &root).read_with(cx, |state, _| state.bottom_tool().map(str::to_owned)),
        Some("github:issues".to_owned())
    );
    let file = read_json(&state_file);
    assert_eq!(file["bottom_tool"], "github:issues");
    assert_eq!(
        file["runtimes"][BUILD_BOX_RUNTIME]["bottom_tool"],
        "linear:issues"
    );
    assert_eq!(file["shown_runtime"], STUDIO);
    // The store of each says the same.
    let at_laptop = AppStateStore::for_runtime(state_file.parent().unwrap(), &studio(), &laptop());
    let at_build_box =
        AppStateStore::for_runtime(state_file.parent().unwrap(), &studio(), &build_box());
    assert_eq!(
        at_laptop.load().bottom_tool.as_deref(),
        Some("github:issues")
    );
    assert_eq!(
        at_build_box.load().bottom_tool.as_deref(),
        Some("linear:issues")
    );
}

#[gpui_kit::test]
fn a_remembered_runtime_that_is_gone_falls_back_to_the_first_usable_and_writes_nothing(
    cx: &mut TestAppContext,
) {
    // Studio's app-state.json, written by hand, in turn: "all" (which a later
    // version may write), an id no runtime has, a kept runtime's id, a number.
    for remembered in [
        json!("all"),
        json!("9a8b7c6d-0000-4a3b-9c2d-1e0f9a8b7c6d"),
        json!(ORBITAL_RUNTIME),
        json!(7),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().to_owned();
        let state_file = write_studio_state(&home, &json!({"shown_runtime": remembered}));
        let written = fs::read(&state_file).unwrap();
        let (shells, asked) = offline_shells_at(&home, |_| vec![]);
        let (_window, root) = open_with(cx, &home, two_runtimes(), no_remote(&home), shells, false);
        assert_eq!(open_id(cx, &root), studio(), "{remembered}");
        assert_eq!(
            asked_last(&asked),
            (STUDIO.into(), STUDIO.into()),
            "{remembered}"
        );
        assert_eq!(shown(cx, &root), STUDIO, "{remembered}");
        assert_eq!(
            fs::read(&state_file).unwrap(),
            written,
            "launching writes nothing: {remembered}"
        );
    }
}

#[gpui_kit::test]
fn a_workspace_whose_first_runtime_cannot_be_used_opens_at_the_next(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    // Lab: a first runtime of a kind this version does not know, then build box.
    let lab_runtime = json!({"kind": "orbital"});
    let lab_more = json!([build_box_runtime(BUILD_BOX_RUNTIME)]);
    let list = json!({"version": 1, "workspaces": [
        {"id": "local", "name": "Main", "runtime": {"kind": "local"}},
        {"id": LAB, "name": "Lab", "runtime": lab_runtime, "more_runtimes": lab_more},
    ]});
    let (shells, asked) = offline_shells_at(&home, |_| vec![]);
    let (window, root) = open_with(cx, &home, list, no_remote(&home), shells, false);
    let lab = WorkspaceId::parse(LAB).unwrap();
    assert_eq!(open_id(cx, &root), WorkspaceId::local());

    // Its card has Open, and Open builds the shell at build box.
    press(cx, window, "cmd-shift-o");
    click(cx, window, workspace_open_id(&lab));
    assert_eq!(open_id(cx, &root), lab);
    assert_eq!(asked_last(&asked), (LAB.into(), BUILD_BOX_RUNTIME.into()));
    assert_eq!(shown(cx, &root), BUILD_BOX_RUNTIME);
    assert_eq!(
        label(cx, window, CARD_RUNTIME_ID),
        "Runtime: build box, connected"
    );

    // The card's menu lists Lab.
    let choices = root.read_with(cx, |root, _| card_choices(root.list(), root.open_id()));
    assert_eq!(
        choices
            .iter()
            .map(|choice| (choice.name.as_str(), choice.checked))
            .collect::<Vec<_>>(),
        [("Main", false), ("Lab", true)]
    );

    // The list's file after the switch holds Lab's runtimes exactly as read.
    let after = read_json(&home.join("app-workspaces.json"));
    assert_eq!(after["workspaces"][1]["runtime"], lab_runtime);
    assert_eq!(after["workspaces"][1]["more_runtimes"], lab_more);
    assert_eq!(after["last_opened"], LAB);
}

/// The lockfile of a daemon running there.
fn a_daemon_running() -> DaemonInfo {
    DaemonInfo {
        pid: 4242,
        port: 7000,
        token: DaemonToken::new("a-token"),
        version: "0.2.0".to_owned(),
        tls: None,
    }
}

/// Every row of the steps shown, each as its name says it, on a fresh frame.
fn row_names(cx: &mut TestAppContext, window: WindowHandle<Root>) -> Vec<String> {
    let mut names = Vec::new();
    while drawn(cx, window, step_row_id(names.len())) {
        names.push(name(cx, window, step_row_id(names.len())));
    }
    names
}

#[gpui_kit::test]
fn a_switch_of_the_runtime_shown_ends_the_connect_row_as_a_switch_of_workspaces_does(
    cx: &mut TestAppContext,
) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    // Studio: build box first, Laptop second; Studio was opened last, so it
    // opens at build box, and its link does not get through.
    let list = json!({"version": 1, "last_opened": STUDIO, "workspaces": [
        {"id": "local", "name": "Main", "runtime": {"kind": "local"}},
        {"id": STUDIO, "name": "Studio", "runtime": {
            "kind": "ssh", "name": "build box", "destination": "dev@build.example",
            "port": null, "home": "~/.smithagents", "data_path": "auto",
            "https_port": 7443, "https_listen": "0.0.0.0", "https_address": null},
            "more_runtimes": [{"id": LAPTOP_RUNTIME, "kind": "local", "name": "Laptop"}]},
    ]});
    let scripted = ScriptedRemote::new(scripted_config(None, None));
    scripted.answer_machine_checks(vec![Ok(machine_check(
        DaemonFound::Found(DaemonVersion::this_build()),
        Some(a_daemon_running()),
    ))]);
    scripted.answer_stops(vec![Ok(())]);
    scripted.answer_starts(vec![Ok(a_daemon_running())]);
    let link_remote = ScriptedRemote::new(scripted_config(None, None));
    link_remote.answer_checks(vec![Err(RemoteError::SshTimedOut)]);
    allow_link_threads(cx);
    let (remote, _) = scripted_remote(&home, scripted.clone());
    let shells = linked_shells(&home, link_remote.clone());
    let (window, root) = open_with(cx, &home, list, remote, shells, false);
    press(cx, window, "cmd-shift-o");
    let studio_id = studio();

    // A Restart of build box, run to its end: its steps have the "Connect"
    // row, which follows the shell built again and runs while it connects.
    open_runtime_menu(cx, window, &studio_id);
    choose_in_menu(cx, window, "Restart daemon…");
    click(cx, window, DAEMON_QUESTION_CONFIRM_ID);
    until(cx, "the steps to end", |cx| {
        scripted.asked().len() == 4 && row_names(cx, window).len() == 4
    });
    until(cx, "Connect to run", |cx| {
        row_names(cx, window)[3].starts_with("Connect: running")
    });
    assert_eq!(shown(cx, &root), STUDIO);
    let before = current_shell(cx, &root);

    // Laptop is shown: the shell it followed went, and the row says so.
    show(
        cx,
        window,
        &root,
        &RuntimeId::parse(LAPTOP_RUNTIME).unwrap(),
    );
    assert_ne!(current_shell(cx, &root), before);
    assert_eq!(shown(cx, &root), LAPTOP_RUNTIME);
    assert_eq!(row_names(cx, window)[3], not_followed());
    // It does not say another Workspace was opened: none was.
    assert!(!row_names(cx, window)[3].contains("another Workspace"));
    // Nothing follows it any more: time passing changes nothing.
    cx.executor().advance_clock(Duration::from_secs(3));
    cx.run_until_parked();
    assert_eq!(row_names(cx, window)[3], not_followed());
    assert_eq!(
        scripted
            .asked()
            .iter()
            .filter(|asked| **asked == Asked::Stop)
            .count(),
        1,
        "the switch stopped no daemon"
    );
}

/// What the question of a run that holds this window's link ends with.
const TABS_CLOSE: &str = " This window's chat tabs of Studio close, and this app connects to \
                          the daemon there again when the steps end.";

/// Lab's runtime: the machine and folder of build box, as another Workspace
/// has them.
fn spare_box() -> Value {
    json!({"kind": "ssh", "name": "spare box", "destination": "dev@build.example",
        "port": null, "home": "~/.smithagents", "data_path": "auto", "https_port": 7443,
        "https_listen": "0.0.0.0", "https_address": null})
}

/// Main; Lab, whose runtime is build box's machine and folder; Studio, with
/// "Laptop" then "build box" (BUILD_BOX_RUNTIME). `last` was opened last.
fn held_machine_list(last: &str) -> Value {
    json!({"version": 1, "last_opened": last, "workspaces": [
        {"id": "local", "name": "Main", "runtime": {"kind": "local"}},
        {"id": LAB, "name": "Lab", "runtime": spare_box()},
        {"id": STUDIO, "name": "Studio", "runtime": {"kind": "local", "name": "Laptop"},
            "more_runtimes": [build_box_runtime(BUILD_BOX_RUNTIME)]},
    ]})
}

fn lab() -> WorkspaceId {
    WorkspaceId::parse(LAB).unwrap_or_else(|| panic!("LAB is a Workspace id"))
}

/// A machine that answers `runs` upgrades: no daemon there, a copy, a start.
fn upgrades(runs: usize) -> std::sync::Arc<ScriptedRemote> {
    let scripted = ScriptedRemote::new(scripted_config(None, None));
    scripted.answer_machine_checks(
        (0..runs)
            .map(|_| Ok(machine_check(DaemonFound::Missing, None)))
            .collect(),
    );
    scripted.answer_copies((0..runs).map(|_| Ok(())).collect());
    scripted.answer_activates((0..runs).map(|_| Ok(a_daemon_running())).collect());
    scripted
}

/// The Upgrade… of the first runtime of Workspace `id`, asked on the page.
fn ask_upgrade(cx: &mut TestAppContext, window: WindowHandle<Root>, id: &WorkspaceId) {
    open_runtime_menu(cx, window, id);
    choose_in_menu(cx, window, "Upgrade…");
}

/// Waits until the machine was asked `asked` things in all and the steps
/// shown have ended: their Close is drawn.
fn until_ended(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    scripted: &std::sync::Arc<ScriptedRemote>,
    asked: usize,
) {
    until(cx, "the steps to end", |cx| {
        scripted.asked().len() == asked
            && drawn(cx, window, STEPS_ID)
            && drawn(cx, window, PANEL_CLOSE_ID)
    });
}

#[gpui_kit::test]
fn a_workspace_remembered_at_a_runtime_that_steps_hold_is_not_opened(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    // Studio's first runtime is Laptop, which reaches nothing there, but it
    // remembers build box: that is where it would open.
    write_studio_state(&home, &json!({"shown_runtime": BUILD_BOX_RUNTIME}));
    let scripted = upgrades(1);
    let release = scripted.hold(Asked::CheckMachine);
    allow_link_threads(cx);
    let (remote, _) = scripted_remote(&home, scripted.clone());
    let (shells, asked) = offline_shells_at(&home, |_| vec![]);
    let list = held_machine_list("local");
    let (window, root) = open_with(cx, &home, list, remote, shells, false);
    press(cx, window, "cmd-shift-o");
    assert_eq!(open_id(cx, &root), WorkspaceId::local());
    let built_so_far = built(&asked);
    let shell = current_shell(cx, &root);

    // Lab's run on that machine and folder is under way.
    ask_upgrade(cx, window, &lab());
    click(cx, window, DAEMON_QUESTION_CONFIRM_ID);
    until(cx, "the run's check", |_| {
        scripted.times(Asked::CheckMachine) == 1
    });

    // Studio is not opened meanwhile: not by the root, and not from the
    // page, whose Open is disabled. No shell is built, so no link starts.
    assert!(disabled(cx, window, workspace_open_id(&studio())));
    open_workspace(cx, window, &root, &studio());
    click(cx, window, workspace_open_id(&studio()));
    assert_eq!(open_id(cx, &root), WorkspaceId::local());
    assert_eq!(built(&asked), built_so_far, "no shell was built");
    assert!(current_shell(cx, &root) == shell);

    // The run ends: Studio opens, at build box.
    release();
    until_ended(cx, window, &scripted, 3);
    assert!(!disabled(cx, window, workspace_open_id(&studio())));
    click(cx, window, workspace_open_id(&studio()));
    assert_eq!(open_id(cx, &root), studio());
    assert_eq!(
        asked_last(&asked),
        (STUDIO.into(), BUILD_BOX_RUNTIME.into())
    );
}

#[gpui_kit::test]
fn a_switch_to_a_runtime_that_steps_hold_is_refused(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    let scripted = upgrades(1);
    let release = scripted.hold(Asked::CheckMachine);
    allow_link_threads(cx);
    let (remote, _) = scripted_remote(&home, scripted.clone());
    let (shells, asked) = offline_shells_at(&home, |_| vec![]);
    let list = held_machine_list(STUDIO);
    let (window, root) = open_with(cx, &home, list, remote, shells, false);
    press(cx, window, "cmd-shift-o");
    // Studio is shown at its runtime Laptop.
    assert_eq!(shown(cx, &root), STUDIO);
    let built_so_far = built(&asked);
    let shell = current_shell(cx, &root);
    let state_file = workspace_folder(&home, &studio()).join("app-state.json");

    // Lab's run on build box's machine and folder is under way.
    ask_upgrade(cx, window, &lab());
    click(cx, window, DAEMON_QUESTION_CONFIRM_ID);
    until(cx, "the run's check", |_| {
        scripted.times(Asked::CheckMachine) == 1
    });

    // Build box cannot be shown meanwhile: the status bar says why, and the
    // shell, the runtime shown and the file are as they were. (The page is
    // put away, so the status bar shows.)
    press(cx, window, "cmd-shift-o");
    show(cx, window, &root, &build_box());
    assert_eq!(status_text(cx, window), ONE_OPERATION_TEXT);
    assert_eq!(shown(cx, &root), STUDIO);
    assert!(current_shell(cx, &root) == shell, "no reopen");
    assert_eq!(built(&asked), built_so_far);
    assert!(!state_file.exists(), "nothing was remembered");

    // The run ended: build box is shown.
    press(cx, window, "cmd-shift-o");
    release();
    until_ended(cx, window, &scripted, 3);
    show(cx, window, &root, &build_box());
    assert_eq!(shown(cx, &root), BUILD_BOX_RUNTIME);
    assert!(current_shell(cx, &root) != shell);
    assert_eq!(read_json(&state_file)["shown_runtime"], BUILD_BOX_RUNTIME);
}

#[gpui_kit::test]
fn a_run_on_a_runtime_that_is_not_shown_holds_nothing_and_reopens_nothing(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    // Studio: build box first, then Laptop, which it remembers: it opens at
    // Laptop.
    let list = json!({"version": 1, "last_opened": STUDIO, "workspaces": [
        {"id": "local", "name": "Main", "runtime": {"kind": "local"}},
        {"id": STUDIO, "name": "Studio", "runtime": {
            "kind": "ssh", "name": "build box", "destination": "dev@build.example",
            "port": null, "home": "~/.smithagents", "data_path": "auto",
            "https_port": 7443, "https_listen": "0.0.0.0", "https_address": null},
            "more_runtimes": [{"id": LAPTOP_RUNTIME, "kind": "local", "name": "Laptop"}]},
    ]});
    write_studio_state(&home, &json!({"shown_runtime": LAPTOP_RUNTIME}));
    let scripted = upgrades(2);
    let link_remote = ScriptedRemote::new(scripted_config(None, None));
    link_remote.answer_checks(vec![Err(RemoteError::SshTimedOut)]);
    allow_link_threads(cx);
    let (remote, _) = scripted_remote(&home, scripted.clone());
    let shells = linked_shells(&home, link_remote.clone());
    let (window, root) = open_with(cx, &home, list, remote, shells, false);
    press(cx, window, "cmd-shift-o");
    assert_eq!(shown(cx, &root), LAPTOP_RUNTIME);

    // An upgrade of build box, which is not shown: its question does not
    // end with the chat tabs' clause, and the shell is the same entity
    // before and after the run.
    let shell = current_shell(cx, &root);
    ask_upgrade(cx, window, &studio());
    let text = label(cx, window, DAEMON_QUESTION_TEXT_ID);
    assert!(!text.ends_with(TABS_CLOSE), "{text}");
    assert!(!text.contains("chat tabs"), "{text}");
    click(cx, window, DAEMON_QUESTION_CONFIRM_ID);
    until_ended(cx, window, &scripted, 3);
    assert!(current_shell(cx, &root) == shell, "never built again");
    assert_eq!(shown(cx, &root), LAPTOP_RUNTIME);

    // Build box is shown, with its link; the same run holds it from its
    // start, and its question says what happens to this window.
    show(cx, window, &root, &RuntimeId::of_workspace(&studio()));
    assert_eq!(shown(cx, &root), STUDIO);
    ask_upgrade(cx, window, &studio());
    let text = label(cx, window, DAEMON_QUESTION_TEXT_ID);
    assert!(text.ends_with(TABS_CLOSE), "{text}");
    let check = scripted.hold(Asked::CheckMachine);
    click(cx, window, DAEMON_QUESTION_CONFIRM_ID);
    assert!(
        shell_state(cx, &root).read_with(cx, |state, _| state.link().is_none()),
        "held from the start"
    );
    until(cx, "the run's check", |_| {
        scripted.times(Asked::CheckMachine) == 2
    });
    let link = link_remote.times(Asked::Check);

    // Laptop is shown during the run (it reaches nothing there: allowed).
    // When the run ends, the shell is not built again: the runtime shown
    // changed, and the row says so, not that another Workspace was opened.
    let laptop = RuntimeId::parse(LAPTOP_RUNTIME).unwrap();
    show(cx, window, &root, &laptop);
    assert_eq!(shown(cx, &root), LAPTOP_RUNTIME);
    let laptop_shell = current_shell(cx, &root);
    let asks = link_remote.times(Asked::Check);
    assert_eq!(
        asks, link,
        "the held link asks nothing while the run is under way"
    );
    check();
    until_ended(cx, window, &scripted, 6);
    assert_eq!(shown(cx, &root), LAPTOP_RUNTIME);
    assert!(current_shell(cx, &root) == laptop_shell, "not built again");
    assert_eq!(
        link_remote.times(Asked::Check),
        asks,
        "no link of build box asked again"
    );
    let rows = row_names(cx, window);
    assert_eq!(rows.last().unwrap(), &not_followed());
}

/// Studio's other machine, as a hand wrote it.
const GPU_RUNTIME: &str = "2f4e6a8c-1b3d-4f5a-9c7e-0d2b4f6a8c1e";

/// Every line of the check shown, by section, each as its name says it, on a
/// fresh frame.
fn check_lines(cx: &mut TestAppContext, window: WindowHandle<Root>) -> Vec<String> {
    let mut names = Vec::new();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        for section in 0.. {
            if window.try_find(check_line_id(section, 0)).is_none() {
                break;
            }
            for line in 0.. {
                let Some(found) = window.try_find(check_line_id(section, line)) else {
                    break;
                };
                names.push(found.label().unwrap_or_default().to_owned());
            }
        }
    })
    .unwrap_or_else(|e| panic!("the window is gone: {e}"));
    names
}

/// Waits until the check shown has ended: its lines are drawn.
fn until_checked(cx: &mut TestAppContext, window: WindowHandle<Root>) {
    until(cx, "the check's lines", |cx| {
        drawn(cx, window, check_line_id(0, 0)) && !drawn(cx, window, CHECK_RUNNING_ID)
    });
}

/// The window's root on `list`, the page shown.
fn open_page(
    cx: &mut TestAppContext,
    home: &Path,
    list: Value,
    scripted: &std::sync::Arc<ScriptedRemote>,
) -> (WindowHandle<Root>, Entity<AppRoot>) {
    allow_link_threads(cx);
    let (remote, _) = scripted_remote(home, scripted.clone());
    let (shells, _) = offline_shells_at(home, |_| vec![]);
    let (window, root) = open_with(cx, home, list, remote, shells, false);
    press(cx, window, "cmd-shift-o");
    (window, root)
}

/// The Edit form of the row `key` of Studio, from its menu.
fn edit_row(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    workspace: &WorkspaceId,
    key: &str,
) {
    open_menu_of(cx, window, workspace, key);
    choose_in_menu(cx, window, "Edit…");
    assert!(drawn(cx, window, FORM_ID), "the form is open");
}

#[gpui_kit::test]
fn a_runtime_the_shell_does_not_show_is_edited_freely(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    let scripted = ScriptedRemote::new(scripted_config(None, None));
    let (window, root) = open_page(cx, &home, two_runtimes(), &scripted);
    let list_file = home.join("app-workspaces.json");
    assert_eq!(shown(cx, &root), STUDIO, "Studio is shown at Laptop");

    // Build box's menu: Edit…, Remove…, then the daemon's items.
    open_menu_of(cx, window, &studio(), BUILD_BOX_RUNTIME);
    assert_eq!(
        menu_lines(cx, window),
        [
            "Edit…",
            "Remove…",
            "Check the machine",
            "Upgrade…",
            "Restart daemon…",
            "Reinstall daemon…",
            "Show daemon log"
        ]
    );
    press(cx, window, "escape");

    // Its SSH fields are enabled: HTTPS port 8443 is saved, and the shell
    // is the same entity.
    let shell = current_shell(cx, &root);
    edit_row(cx, window, &studio(), BUILD_BOX_RUNTIME);
    assert!(!drawn(cx, window, SSH_FIELDS_REASON_ID));
    fill(cx, window, HTTPS_PORT_INPUT_ID, "8443");
    click(cx, window, SAVE_ID);
    assert!(!drawn(cx, window, FORM_ID), "saved");
    assert_eq!(
        read_json(&list_file)["workspaces"][1]["more_runtimes"][0]["https_port"],
        8443
    );
    assert!(current_shell(cx, &root) == shell, "the shell is the same");

    // The root shows build box: its Edit… has the SSH fields disabled, under
    // the design's sentence.
    show(cx, window, &root, &build_box());
    assert_eq!(shown(cx, &root), BUILD_BOX_RUNTIME);
    edit_row(cx, window, &studio(), BUILD_BOX_RUNTIME);
    assert_eq!(label(cx, window, SSH_FIELDS_REASON_ID), SHOW_ANOTHER_FIRST);
    // Its runtime name still saves: the card's line reads it at once.
    fill(cx, window, RUNTIME_NAME_INPUT_ID, "gpu box");
    click(cx, window, SAVE_ID);
    assert!(!drawn(cx, window, FORM_ID), "saved");
    assert!(
        label(cx, window, CARD_RUNTIME_ID).starts_with("Runtime: gpu box"),
        "{}",
        label(cx, window, CARD_RUNTIME_ID)
    );

    // The root refuses another place for it, whatever asks, and the list is
    // as it was.
    let before = root.read_with(cx, |root, _| root.list().clone());
    let written = fs::read(&list_file).unwrap();
    let elsewhere = Place::Ssh(SshRuntime::new(
        Destination::parse("dev@other.example").unwrap(),
    ));
    let refused = cx
        .update_window(window.into(), |_, _, cx| {
            root.update(cx, |root, cx| {
                root.edit_runtime(&studio(), &build_box(), None, elsewhere, cx)
            })
        })
        .unwrap();
    assert_eq!(refused, Err(SHOW_ANOTHER_FIRST.to_owned()));
    assert_eq!(root.read_with(cx, |root, _| root.list().clone()), before);
    assert_eq!(fs::read(&list_file).unwrap(), written);

    // Laptop's Edit… while build box is shown: only its name field; Save
    // works.
    edit_row(cx, window, &studio(), STUDIO);
    assert!(
        !drawn(cx, window, SSH_FIELDS_ID),
        "no SSH fields on this computer"
    );
    fill(cx, window, RUNTIME_NAME_INPUT_ID, "Desk");
    click(cx, window, SAVE_ID);
    assert!(!drawn(cx, window, FORM_ID), "saved");
    assert_eq!(
        read_json(&list_file)["workspaces"][1]["runtime"]["name"],
        "Desk"
    );
}

#[gpui_kit::test]
fn a_runtime_whose_place_steps_hold_is_not_edited(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    let scripted = upgrades(1);
    let release = scripted.hold(Asked::CheckMachine);
    allow_link_threads(cx);
    let (remote, _) = scripted_remote(&home, scripted.clone());
    let (shells, _) = offline_shells_at(&home, |_| vec![]);
    let (window, root) = open_with(cx, &home, held_machine_list(STUDIO), remote, shells, false);
    press(cx, window, "cmd-shift-o");
    let list_file = home.join("app-workspaces.json");

    // Lab's run on build box's machine and folder is under way.
    ask_upgrade(cx, window, &lab());
    click(cx, window, DAEMON_QUESTION_CONFIRM_ID);
    until(cx, "the run's check", |_| scripts_checked(&scripted) == 1);

    // Build box's Edit form, which Studio does not show, says why its save
    // is refused: the list and the file are as they were.
    let before = root.read_with(cx, |root, _| root.list().clone());
    let written = fs::read(&list_file).unwrap();
    edit_row(cx, window, &studio(), BUILD_BOX_RUNTIME);
    fill(cx, window, HTTPS_PORT_INPUT_ID, "8443");
    click(cx, window, SAVE_ID);
    assert!(drawn(cx, window, FORM_ID), "the form stays");
    assert_eq!(label(cx, window, FORM_ERROR_ID), ONE_OPERATION_TEXT);
    assert_eq!(root.read_with(cx, |root, _| root.list().clone()), before);
    assert_eq!(fs::read(&list_file).unwrap(), written);
    release();
}

fn scripts_checked(scripted: &std::sync::Arc<ScriptedRemote>) -> usize {
    scripted.times(Asked::CheckMachine)
}

#[gpui_kit::test]
fn only_the_runtime_shown_is_told_to_show_another_before_its_ssh_fields_change(
    cx: &mut TestAppContext,
) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    // The machine's bin folder is not SmithAgents' own: a Blocker whose
    // sentence ends "Choose another folder with Edit…", in the check and in
    // the steps' "Copy the daemon" row; four answers in all.
    let scripted = ScriptedRemote::new(scripted_config(None, None));
    scripted.answer_machine_checks(
        (0..4)
            .map(|_| {
                let mut not_ours = machine_check(DaemonFound::Missing, None);
                not_ours.machine.bin = Some(BinFolder::NotOurs);
                Ok(not_ours)
            })
            .collect(),
    );
    let (window, root) = open_page(cx, &home, two_runtimes(), &scripted);
    let clause = " To change its SSH fields, show another runtime of this Workspace first, or open another Workspace.";
    assert_eq!(shown(cx, &root), STUDIO);

    // Check the machine on build box's row, which the shell does not show.
    open_menu_of(cx, window, &studio(), BUILD_BOX_RUNTIME);
    choose_in_menu(cx, window, "Check the machine");
    until_checked(cx, window);
    let lines = check_lines(cx, window);
    assert!(
        lines
            .iter()
            .any(|line| line.ends_with("Choose another folder with Edit….")),
        "the Blocker is there: {lines:?}"
    );
    assert!(lines
        .iter()
        .all(|line| !line.contains("To change its SSH fields")));
    click(cx, window, PANEL_CLOSE_ID);

    // Upgrade… → Upgrade on it: the failed row does not say it either.
    open_menu_of(cx, window, &studio(), BUILD_BOX_RUNTIME);
    choose_in_menu(cx, window, "Upgrade…");
    click(cx, window, DAEMON_QUESTION_CONFIRM_ID);
    until_ended(cx, window, &scripted, 2);
    let rows = row_names(cx, window);
    assert!(
        rows[2].ends_with("Choose another folder with Edit…."),
        "{rows:?}"
    );
    assert!(
        rows.iter()
            .all(|row| !row.contains("To change its SSH fields")),
        "{rows:?}"
    );
    click(cx, window, PANEL_CLOSE_ID);

    // The root shows build box: the same check's Blocker ends with the
    // clause, and so does the same Upgrade's row.
    show(cx, window, &root, &build_box());
    assert_eq!(shown(cx, &root), BUILD_BOX_RUNTIME);
    open_menu_of(cx, window, &studio(), BUILD_BOX_RUNTIME);
    choose_in_menu(cx, window, "Check the machine");
    until_checked(cx, window);
    assert!(check_lines(cx, window)
        .iter()
        .any(|line| line.ends_with(clause)));
    click(cx, window, PANEL_CLOSE_ID);
    open_menu_of(cx, window, &studio(), BUILD_BOX_RUNTIME);
    choose_in_menu(cx, window, "Upgrade…");
    click(cx, window, DAEMON_QUESTION_CONFIRM_ID);
    until_ended(cx, window, &scripted, 4);
    assert!(row_names(cx, window)[2].ends_with(clause));
}

#[gpui_kit::test]
fn an_edit_that_leaves_a_shared_name_as_it_was_is_saved(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    // Lab (not open): two unnamed runtimes on dev@build.example, the second
    // on SSH port 2222, as a hand wrote the list. Both read as the
    // destination.
    let lab_first = json!({"kind": "ssh", "destination": "dev@build.example",
        "port": null, "home": "~/.smithagents", "data_path": "auto",
        "https_port": 7443, "https_listen": "0.0.0.0", "https_address": null});
    let mut lab_second = lab_first.clone();
    lab_second["id"] = json!(GPU_RUNTIME);
    lab_second["port"] = json!(2222);
    let list = json!({"version": 1, "workspaces": [
        {"id": "local", "name": "Main", "runtime": {"kind": "local"}},
        {"id": LAB, "name": "Lab", "runtime": lab_first, "more_runtimes": [lab_second]},
    ]});
    let scripted = ScriptedRemote::new(scripted_config(None, None));
    let (window, _root) = open_page(cx, &home, list, &scripted);
    let list_file = home.join("app-workspaces.json");
    let second = || read_json(&list_file)["workspaces"][1]["more_runtimes"][0].clone();

    // The second: SSH port 2200, saved, with no refusal under the name.
    edit_row(cx, window, &lab(), GPU_RUNTIME);
    fill(cx, window, SSH_PORT_INPUT_ID, "2200");
    click(cx, window, SAVE_ID);
    assert!(!drawn(cx, window, FORM_ID), "saved");
    assert_eq!(second()["port"], 2200);

    // The name left blank, the destination unchanged: saved again.
    edit_row(cx, window, &lab(), GPU_RUNTIME);
    click(cx, window, SAVE_ID);
    assert!(!drawn(cx, window, FORM_ID), "saved again");

    // Renamed "one": saved.
    edit_row(cx, window, &lab(), GPU_RUNTIME);
    fill(cx, window, RUNTIME_NAME_INPUT_ID, "one");
    click(cx, window, SAVE_ID);
    assert!(!drawn(cx, window, FORM_ID), "renamed");
    assert_eq!(second()["name"], "one");

    // The first, renamed "ONE": it is not what it was shown by, and the
    // second is shown as one.
    edit_row(cx, window, &lab(), LAB);
    fill(cx, window, RUNTIME_NAME_INPUT_ID, "ONE");
    click(cx, window, SAVE_ID);
    assert_eq!(
        label(cx, window, RUNTIME_NAME_ERROR_ID),
        "Another runtime of this Workspace is shown as one. Give this one another name."
    );
    assert!(drawn(cx, window, FORM_ID), "the form stays");
}

/// Every file directly in `folder`, by name, with its bytes.
fn files_of(folder: &Path) -> Vec<(String, Vec<u8>)> {
    let mut files: Vec<_> = fs::read_dir(folder)
        .unwrap_or_else(|e| panic!("cannot list the folder: {e}"))
        .map(|entry| {
            let entry = entry.unwrap_or_else(|e| panic!("cannot read an entry: {e}"));
            (
                entry.file_name().to_string_lossy().into_owned(),
                fs::read(entry.path()).unwrap_or_default(),
            )
        })
        .collect();
    files.sort();
    files
}

/// The row keys of `workspace`'s runtimes as the page has them now.
fn keys_of(
    cx: &mut TestAppContext,
    root: &Entity<AppRoot>,
    home: &Path,
    workspace: &WorkspaceId,
) -> Vec<String> {
    root.read_with(cx, |root, _| {
        workspace_rows(root.list(), root.open_id(), root.shown_runtime(), home)
            .into_iter()
            .find(|row| row.id == *workspace)
            .unwrap_or_else(|| panic!("the Workspace has no row"))
            .runtimes
            .into_iter()
            .map(|runtime| runtime.key)
            .collect()
    })
}

/// The root's own `remove_runtime`, called as a caller other than the page.
fn remove_runtime_of(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    root: &Entity<AppRoot>,
    workspace: &WorkspaceId,
    runtime: &RuntimeRef,
) -> Result<(), String> {
    let result = cx
        .update_window(window.into(), |_, _, cx| {
            root.update(cx, |root, cx| root.remove_runtime(workspace, runtime, cx))
        })
        .unwrap_or_else(|e| panic!("the window is gone: {e}"));
    cx.run_until_parked();
    frame(cx, window);
    result
}

/// Opens the question of the runtime `key` of `workspace` from its menu.
fn ask_remove(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    workspace: &WorkspaceId,
    key: &str,
) {
    open_menu_of(cx, window, workspace, key);
    choose_in_menu(cx, window, "Remove…");
}

#[gpui_kit::test]
fn removing_a_runtime_asks_first_and_takes_it_out_of_the_list_only(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    // Studio, shown at its runtime Laptop, with build box and gpu box.
    let mut gpu = build_box_runtime(GPU_RUNTIME);
    gpu["name"] = json!("gpu box");
    gpu["destination"] = json!("dev@gpu.example");
    let list = json!({"version": 1, "last_opened": STUDIO, "workspaces": [
        {"id": "local", "name": "Main", "runtime": {"kind": "local"}},
        {"id": STUDIO, "name": "Studio", "runtime": {"kind": "local", "name": "Laptop"},
            "more_runtimes": [build_box_runtime(BUILD_BOX_RUNTIME), gpu]},
    ]});
    let state = write_studio_state(&home, &json!({"shown_runtime": STUDIO}));
    let studio_folder = workspace_folder(&home, &studio());
    let scripted = ScriptedRemote::new(scripted_config(None, None));
    let (window, root) = open_page(cx, &home, list, &scripted);
    let list_file = home.join("app-workspaces.json");
    assert_eq!(shown(cx, &root), STUDIO);

    // Build box's menu, its question and Enter, which is Cancel.
    open_menu_of(cx, window, &studio(), BUILD_BOX_RUNTIME);
    assert_eq!(
        menu_lines(cx, window),
        [
            "Edit…",
            "Remove…",
            "Check the machine",
            "Upgrade…",
            "Restart daemon…",
            "Reinstall daemon…",
            "Show daemon log"
        ]
    );
    choose_in_menu(cx, window, "Remove…");
    assert_eq!(
        label(cx, window, REMOVE_TITLE_ID),
        "Remove build box from Studio?"
    );
    assert!(label(cx, window, REMOVE_DESCRIPTION_ID).starts_with(
        "The daemon and everything in ~/.smithagents on dev@build.example stay as they are."
    ));
    assert!(has_focus(cx, window, REMOVE_CANCEL_ID));
    let before = read_json(&list_file);
    let shell_before = current_shell(cx, &root);
    let state_before = fs::read(&state).unwrap();
    press(cx, window, "enter");
    assert!(!dialog_open(cx, window));
    assert_eq!(read_json(&list_file), before, "Enter is Cancel");

    // Again, and Remove.
    ask_remove(cx, window, &studio(), BUILD_BOX_RUNTIME);
    click(cx, window, REMOVE_CONFIRM_ID);
    let listed = read_json(&list_file)["workspaces"][1].clone();
    assert_eq!(listed["more_runtimes"].as_array().unwrap().len(), 1);
    assert_eq!(listed["more_runtimes"][0]["id"], GPU_RUNTIME);
    assert!(!drawn(
        cx,
        window,
        runtime_row_id(&studio(), BUILD_BOX_RUNTIME)
    ));
    assert!(
        drawn(cx, window, runtime_row_id(&studio(), GPU_RUNTIME)),
        "the row that stays keeps its id"
    );
    assert!(
        scripted.asked().is_empty(),
        "nothing was asked of any machine"
    );
    assert!(
        current_shell(cx, &root) == shell_before,
        "the shell, its tabs and its link are as they were"
    );
    assert_eq!(
        fs::read(&state).unwrap(),
        state_before,
        "the app's state is not touched"
    );
    assert!(studio_folder.is_dir());

    // Laptop's Remove… is disabled while it is shown.
    open_menu_of(cx, window, &studio(), STUDIO);
    assert_eq!(
        menu_lines(cx, window),
        [SHOW_ANOTHER_FIRST, "Edit…", "Remove…"]
    );
    choose_in_menu(cx, window, "Remove…");
    assert!(!dialog_open(cx, window), "disabled");
    assert!(
        drawn(cx, window, "popup-menu"),
        "the menu stays open over a disabled item"
    );
    press(cx, window, "escape");
    assert!(!drawn(cx, window, "popup-menu"), "Escape closes it");

    // Once gpu box is shown, Laptop's Remove… removes the first runtime:
    // gpu box takes its place with its own id, and Studio's folder and
    // every file in it are as they were.
    show(cx, window, &root, &RuntimeId::parse(GPU_RUNTIME).unwrap());
    let files_before = files_of(&studio_folder);
    ask_remove(cx, window, &studio(), STUDIO);
    click(cx, window, REMOVE_CONFIRM_ID);
    let listed = read_json(&list_file)["workspaces"][1].clone();
    assert_eq!(listed["runtime"]["id"], GPU_RUNTIME);
    assert_eq!(listed["runtime"]["kind"], "ssh");
    assert!(listed.get("more_runtimes").is_none());
    assert_eq!(files_of(&studio_folder), files_before);
    assert!(scripted.asked().is_empty());
}

#[gpui_kit::test]
fn a_workspaces_remove_question_puts_the_sign_in_folder_sentences_on_their_own_line(
    cx: &mut TestAppContext,
) {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("no home: {e}"));
    let home = dir.path().to_owned();
    // Studio: Laptop on this computer and build box, with an agents'
    // sign-in folder in Studio's folder when the question opens. Main is
    // the open one: the open Workspace is not removed.
    let list = json!({"version": 1, "last_opened": "local", "workspaces": [
        {"id": "local", "name": "Main", "runtime": {"kind": "local"}},
        {"id": STUDIO, "name": "Studio", "runtime": {"kind": "local", "name": "Laptop"},
            "more_runtimes": [build_box_runtime(BUILD_BOX_RUNTIME)]},
    ]});
    let sign_in_folder = workspace_folder(&home, &studio()).join("claude-config");
    fs::create_dir_all(&sign_in_folder).unwrap_or_else(|e| panic!("no folder: {e}"));
    let scripted = ScriptedRemote::new(scripted_config(None, None));
    let (window, _root) = open_page(cx, &home, list, &scripted);

    open_workspace_menu(cx, window, &studio());
    choose_in_menu(cx, window, "Remove…");
    let text = label(cx, window, REMOVE_DESCRIPTION_ID);
    let found = SignInFolders {
        claude_config: true,
        ..SignInFolders::default()
    };
    let sentence = remove_folders_text(found, cfg!(target_os = "macos"))
        .unwrap_or_else(|| panic!("a folder was found"));
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines.len(), 3, "{text}");
    assert!(lines[0].starts_with("Laptop: Its folder, "), "{text}");
    assert!(lines[1].starts_with("build box: The daemon"), "{text}");
    assert_eq!(lines[2], sentence, "{text}");
    click(cx, window, REMOVE_CANCEL_ID);
}

/// Lab, not open: Laptop 2, build box, gpu box and two ssh items that took
/// no id (their values cannot be read); Annex: Laptop 3, then two usable
/// runtimes; Studio, open.
fn stale_list(item5: &Value, item6: &Value) -> Value {
    let mut gpu = build_box_runtime(GPU_RUNTIME);
    gpu["name"] = json!("gpu box");
    gpu["destination"] = json!("dev@gpu.example");
    let mut annex_one = build_box_runtime(ANNEX_ONE);
    annex_one["destination"] = json!("dev@one.example");
    let mut annex_two = build_box_runtime(ANNEX_TWO);
    annex_two["destination"] = json!("dev@two.example");
    annex_two["name"] = json!("box two");
    json!({"version": 1, "last_opened": STUDIO, "workspaces": [
        {"id": "local", "name": "Main", "runtime": {"kind": "local"}},
        {"id": STUDIO, "name": "Studio", "runtime": {"kind": "local", "name": "Laptop"}},
        {"id": LAB, "name": "Lab", "runtime": {"kind": "local", "name": "Laptop 2"},
            "more_runtimes": [build_box_runtime(BUILD_BOX_RUNTIME), gpu, item5, item6]},
        {"id": ANNEX, "name": "Annex", "runtime": {"kind": "local", "name": "Laptop 3"},
            "more_runtimes": [annex_one, annex_two]},
    ]})
}

const ANNEX: &str = "4e5f6a7b-8c9d-4e0f-9a1b-2c3d4e5f6a7b";
const ANNEX_ONE: &str = "6a7b8c9d-0e1f-4a2b-8c3d-4e5f6a7b8c9d";
const ANNEX_TWO: &str = "8c9d0e1f-2a3b-4c4d-8e5f-6a7b8c9d0e1f";

#[gpui_kit::test]
fn a_remove_confirmed_after_the_list_changed_removes_only_what_was_asked(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    let item5 = json!({"kind": "ssh", "destination": 5, "n": 1});
    let item6 = json!({"kind": "ssh", "destination": 6, "n": 2});
    let scripted = ScriptedRemote::new(scripted_config(None, None));
    let (window, root) = open_page(cx, &home, stale_list(&item5, &item6), &scripted);
    let list_file = home.join("app-workspaces.json");
    let lab = lab();
    let annex = WorkspaceId::parse(ANNEX).unwrap();
    let more = |index: usize| read_json(&list_file)["workspaces"][index]["more_runtimes"].clone();

    // The first kept row ("Runtime 4"): its question is open while build box
    // is removed, so every place after it shifted.
    let keys = keys_of(cx, &root, &home, &lab);
    assert_eq!(keys.len(), 5);
    ask_remove(cx, window, &lab, &keys[3]);
    assert_eq!(
        label(cx, window, REMOVE_TITLE_ID),
        "Remove Runtime 4 from Lab?"
    );
    let r1 = RuntimeRef::Id(build_box());
    assert_eq!(remove_runtime_of(cx, window, &root, &lab, &r1), Ok(()));
    click(cx, window, REMOVE_CONFIRM_ID);
    assert_eq!(
        label(cx, window, REMOVE_ERROR_ID),
        "That runtime is no longer in the list."
    );
    assert_eq!(
        more(2).as_array().unwrap().len(),
        3,
        "gpu box and both kept items are there"
    );

    // Its menu now ("Runtime 3"): Remove… removes that item and no other;
    // the last kept item is in the file byte for byte.
    let keys = keys_of(cx, &root, &home, &lab);
    assert_eq!(keys.len(), 4);
    ask_remove(cx, window, &lab, &keys[2]);
    assert_eq!(
        label(cx, window, REMOVE_TITLE_ID),
        "Remove Runtime 3 from Lab?"
    );
    click(cx, window, REMOVE_CONFIRM_ID);
    let left = more(2);
    assert_eq!(left.as_array().unwrap().len(), 2);
    assert_eq!(left[0]["id"], GPU_RUNTIME);
    assert_eq!(left[1], item6);

    // A question open on a runtime with an id while another is removed: its
    // Remove removes the one it named.
    let keys = keys_of(cx, &root, &home, &annex);
    ask_remove(cx, window, &annex, &keys[2]);
    assert_eq!(
        label(cx, window, REMOVE_TITLE_ID),
        "Remove box two from Annex?"
    );
    let one = RuntimeRef::Id(RuntimeId::parse(ANNEX_ONE).unwrap());
    assert_eq!(remove_runtime_of(cx, window, &root, &annex, &one), Ok(()));
    click(cx, window, REMOVE_CONFIRM_ID);
    let annex_listed = read_json(&list_file)["workspaces"][3].clone();
    assert!(
        annex_listed.get("more_runtimes").is_none(),
        "both are gone, and only Laptop 3 is left"
    );
    assert_eq!(annex_listed["runtime"]["name"], "Laptop 3");
}

#[gpui_kit::test]
fn what_must_stay_is_not_removed_whatever_asks(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    let mut gpu = build_box_runtime(GPU_RUNTIME);
    gpu["name"] = json!("gpu box");
    gpu["destination"] = json!("dev@gpu.example");
    let mut main_box = build_box_runtime(LAPTOP_RUNTIME);
    main_box["destination"] = json!("dev@main.example");
    let mut lab_box = spare_box();
    lab_box["destination"] = json!("dev@lab.example");
    let list = json!({"version": 1, "last_opened": STUDIO, "workspaces": [
        {"id": "local", "name": "Main", "runtime": {"kind": "local"},
            "more_runtimes": [main_box]},
        {"id": STUDIO, "name": "Studio", "runtime": {"kind": "local", "name": "Laptop"},
            "more_runtimes": [build_box_runtime(BUILD_BOX_RUNTIME), gpu]},
        {"id": LAB, "name": "Lab", "runtime": lab_box},
    ]});
    let scripted = ScriptedRemote::new(scripted_config(None, None));
    scripted.answer_machine_checks(vec![Ok(machine_check(DaemonFound::Missing, None))]);
    let release = scripted.hold(Asked::CheckMachine);
    let (window, root) = open_page(cx, &home, list, &scripted);
    let list_file = home.join("app-workspaces.json");
    let written = fs::read(&list_file).unwrap();
    let before = root.read_with(cx, |root, _| root.list().clone());
    let unchanged = |cx: &mut TestAppContext| {
        assert_eq!(root.read_with(cx, |root, _| root.list().clone()), before);
        assert_eq!(fs::read(&list_file).unwrap(), written);
    };

    // The runtime the shell shows; the built-in Workspace's first; a
    // Workspace's only runtime.
    let laptop = RuntimeRef::Id(laptop());
    let local = WorkspaceId::local();
    let local_first = RuntimeRef::Id(RuntimeId::of_workspace(&local));
    let lab_only = RuntimeRef::Id(RuntimeId::of_workspace(&lab()));
    assert_eq!(
        remove_runtime_of(cx, window, &root, &studio(), &laptop),
        Err(SHOW_ANOTHER_FIRST.to_owned())
    );
    assert_eq!(
        remove_runtime_of(cx, window, &root, &local, &local_first),
        Err(
            "The built-in Workspace's first runtime is this computer and cannot be removed."
                .to_owned()
        )
    );
    assert_eq!(
        remove_runtime_of(cx, window, &root, &lab(), &lab_only),
        Err(LAST_RUNTIME_TEXT.to_owned())
    );
    unchanged(cx);

    // A runtime whose check is held: its Remove… is disabled meanwhile and
    // another runtime's is not.
    let build = RuntimeRef::Id(build_box());
    open_menu_of(cx, window, &studio(), BUILD_BOX_RUNTIME);
    choose_in_menu(cx, window, "Check the machine");
    until(cx, "the check", |_| {
        scripted.times(Asked::CheckMachine) == 1
    });
    assert_eq!(
        remove_runtime_of(cx, window, &root, &studio(), &build),
        Err(ONE_OPERATION_TEXT.to_owned())
    );
    unchanged(cx);
    ask_remove(cx, window, &studio(), BUILD_BOX_RUNTIME);
    assert!(!dialog_open(cx, window), "build box's Remove… is disabled");
    assert!(
        drawn(cx, window, "popup-menu"),
        "the menu stays open over a disabled item"
    );
    press(cx, window, "escape");
    assert!(!drawn(cx, window, "popup-menu"), "Escape closes it");
    ask_remove(cx, window, &studio(), GPU_RUNTIME);
    assert!(dialog_open(cx, window), "gpu box's Remove… is not");
    click(cx, window, REMOVE_CANCEL_ID);
    unchanged(cx);

    // After it ended: enabled, and Ok.
    release();
    until_checked(cx, window);
    click(cx, window, PANEL_CLOSE_ID);
    ask_remove(cx, window, &studio(), BUILD_BOX_RUNTIME);
    assert!(dialog_open(cx, window), "enabled again");
    click(cx, window, REMOVE_CANCEL_ID);
    assert_eq!(
        remove_runtime_of(cx, window, &root, &studio(), &build),
        Ok(())
    );

    // A list that cannot be saved: the runtime is listed where it was.
    let listed = root.read_with(cx, |root, _| root.list().clone());
    let blocked = home.join("app-workspaces.json");
    fs::remove_file(&blocked).unwrap();
    fs::create_dir(&blocked).unwrap();
    fs::write(blocked.join("kept"), "").unwrap();
    let gpu_ref = RuntimeRef::Id(RuntimeId::parse(GPU_RUNTIME).unwrap());
    let said = remove_runtime_of(cx, window, &root, &studio(), &gpu_ref).unwrap_err();
    assert!(
        said.starts_with("Could not save the list of Workspaces: "),
        "{said}"
    );
    assert_eq!(root.read_with(cx, |root, _| root.list().clone()), listed);
}

#[gpui_kit::test]
fn escape_closes_the_remove_question_and_removes_nothing(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    let scripted = ScriptedRemote::new(scripted_config(None, None));
    let (window, root) = open_page(cx, &home, two_runtimes(), &scripted);
    let list_file = home.join("app-workspaces.json");
    let written = fs::read(&list_file).unwrap();
    let before = root.read_with(cx, |root, _| root.list().clone());

    ask_remove(cx, window, &studio(), BUILD_BOX_RUNTIME);
    assert!(dialog_open(cx, window));
    press(cx, window, "escape");
    assert!(!dialog_open(cx, window), "Escape closes the question");
    assert_eq!(fs::read(&list_file).unwrap(), written);
    assert_eq!(root.read_with(cx, |root, _| root.list().clone()), before);
    assert!(drawn(
        cx,
        window,
        runtime_row_id(&studio(), BUILD_BOX_RUNTIME)
    ));
    assert!(scripted.asked().is_empty());
}

#[gpui_kit::test]
fn a_remove_while_steps_run_on_that_runtime_is_refused_as_during_a_check(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    let scripted = upgrades(1);
    let release = scripted.hold(Asked::CheckMachine);
    let (window, root) = open_page(cx, &home, two_runtimes(), &scripted);
    let list_file = home.join("app-workspaces.json");

    // Build box's upgrade is under way, held at its check.
    open_menu_of(cx, window, &studio(), BUILD_BOX_RUNTIME);
    choose_in_menu(cx, window, "Upgrade…");
    click(cx, window, DAEMON_QUESTION_CONFIRM_ID);
    until(cx, "the run's check", |_| scripts_checked(&scripted) == 1);

    // The root refuses, and the menu's Remove… is disabled meanwhile.
    let written = fs::read(&list_file).unwrap();
    let before = root.read_with(cx, |root, _| root.list().clone());
    assert_eq!(
        remove_runtime_of(cx, window, &root, &studio(), &RuntimeRef::Id(build_box())),
        Err(ONE_OPERATION_TEXT.to_owned())
    );
    ask_remove(cx, window, &studio(), BUILD_BOX_RUNTIME);
    assert!(!dialog_open(cx, window), "Remove… is disabled");
    press(cx, window, "escape");
    assert_eq!(fs::read(&list_file).unwrap(), written);
    assert_eq!(root.read_with(cx, |root, _| root.list().clone()), before);

    // Once the steps ended it is removed.
    release();
    until_ended(cx, window, &scripted, 3);
    assert_eq!(
        remove_runtime_of(cx, window, &root, &studio(), &RuntimeRef::Id(build_box())),
        Ok(())
    );
}

#[gpui_kit::test]
fn a_remove_in_a_process_that_does_not_hold_the_list_is_refused(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    let scripted = ScriptedRemote::new(scripted_config(None, None));
    allow_link_threads(cx);
    let (remote, _) = scripted_remote(&home, scripted.clone());
    let (shells, _) = offline_shells_at(&home, |_| vec![]);
    let (window, root) = open_with(cx, &home, two_runtimes(), remote, shells, true);
    let written = fs::read(home.join("app-workspaces.json")).unwrap();
    assert_eq!(
        remove_runtime_of(cx, window, &root, &studio(), &RuntimeRef::Id(build_box())),
        Err(LIST_READ_ONLY_TEXT.to_owned())
    );
    assert_eq!(fs::read(home.join("app-workspaces.json")).unwrap(), written);
}

#[gpui_kit::test]
fn a_runtime_this_version_cannot_use_has_remove_alone(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    // Studio: Laptop, build box and "far", which this version cannot use;
    // Lab (not open): Laptop 2 and "far" too.
    let far = json!({"id": ORBITAL_RUNTIME, "kind": "orbital", "name": "far", "zone": [1, 2]});
    let lab_far = json!({"id": ANNEX_ONE, "kind": "orbital", "name": "far", "zone": [1, 2]});
    let list = json!({"version": 1, "last_opened": STUDIO, "workspaces": [
        {"id": "local", "name": "Main", "runtime": {"kind": "local"}},
        {"id": STUDIO, "name": "Studio", "runtime": {"kind": "local", "name": "Laptop"},
            "more_runtimes": [build_box_runtime(BUILD_BOX_RUNTIME), far]},
        {"id": LAB, "name": "Lab", "runtime": {"kind": "local", "name": "Laptop 2"},
            "more_runtimes": [lab_far]},
    ]});
    let scripted = ScriptedRemote::new(scripted_config(None, None));
    let (window, root) = open_page(cx, &home, list, &scripted);
    let list_file = home.join("app-workspaces.json");

    // Its menu reads Remove… alone; its button is named for a screen reader,
    // reached by Tab and opened by Enter.
    assert_eq!(
        name(cx, window, runtime_menu_id(&studio(), ORBITAL_RUNTIME)),
        "far menu, a runtime of Studio"
    );
    for _ in 0..40 {
        if has_focus(cx, window, workspace_open_id(&studio())) {
            break;
        }
        press(cx, window, "tab");
    }
    for stop in [
        workspace_menu_id(&studio()),
        runtime_menu_id(&studio(), STUDIO),
        runtime_menu_id(&studio(), BUILD_BOX_RUNTIME),
        runtime_menu_id(&studio(), ORBITAL_RUNTIME),
    ] {
        press(cx, window, "tab");
        assert!(has_focus(cx, window, stop.clone()), "Tab to {stop:?}");
    }
    press(cx, window, "enter");
    assert_eq!(menu_lines(cx, window), ["Remove…"]);
    choose_in_menu(cx, window, "Remove…");
    assert_eq!(
        label(cx, window, REMOVE_TITLE_ID),
        "Remove far from Studio?"
    );
    assert_eq!(
        label(cx, window, REMOVE_DESCRIPTION_ID),
        "Nothing on disk is deleted."
    );
    click(cx, window, REMOVE_CANCEL_ID);

    // Studio's build box (Studio has Laptop too): no sentence about what
    // is left to open.
    ask_remove(cx, window, &studio(), BUILD_BOX_RUNTIME);
    assert!(
        !label(cx, window, REMOVE_DESCRIPTION_ID).contains("then has no runtime"),
        "{}",
        label(cx, window, REMOVE_DESCRIPTION_ID)
    );
    click(cx, window, REMOVE_CANCEL_ID);

    // Remove: the file keeps build box.
    ask_remove(cx, window, &studio(), ORBITAL_RUNTIME);
    click(cx, window, REMOVE_CONFIRM_ID);
    let studio_listed = read_json(&list_file)["workspaces"][1].clone();
    assert_eq!(studio_listed["more_runtimes"].as_array().unwrap().len(), 1);
    assert_eq!(studio_listed["more_runtimes"][0]["id"], BUILD_BOX_RUNTIME);

    // Lab's Laptop 2 is the only runtime it has that this version can use:
    // its question says what is left. Once removed, Lab has no Open and is
    // not in the card's menu.
    let lab_key = lab().to_string();
    // Its folder holds an agents' sign-in when the question opens: the
    // sentence is the question's last.
    let sign_in_folder = workspace_folder(&home, &lab()).join("codex-home");
    fs::create_dir_all(&sign_in_folder).unwrap_or_else(|e| panic!("no folder: {e}"));
    ask_remove(cx, window, &lab(), &lab_key);
    let text = label(cx, window, REMOVE_DESCRIPTION_ID);
    let found = SignInFolders {
        codex_home: true,
        ..SignInFolders::default()
    };
    let sentence = remove_folders_text(found, cfg!(target_os = "macos"))
        .unwrap_or_else(|| panic!("a folder was found"));
    assert!(text.ends_with(&format!(" {sentence}")), "{text}");
    click(cx, window, REMOVE_CANCEL_ID);
    fs::remove_dir(&sign_in_folder).unwrap_or_else(|e| panic!("no removal: {e}"));
    ask_remove(cx, window, &lab(), &lab_key);
    let text = label(cx, window, REMOVE_DESCRIPTION_ID);
    assert!(
        text.ends_with(" Lab then has no runtime this version of SmithAgents can open."),
        "{text}"
    );
    click(cx, window, REMOVE_CONFIRM_ID);
    assert!(drawn(cx, window, runtime_row_id(&lab(), ANNEX_ONE)));
    assert!(!drawn(cx, window, workspace_open_id(&lab())));
    let choices = root.read_with(cx, |root, _| card_choices(root.list(), root.open_id()));
    assert!(choices.iter().all(|choice| choice.id != lab()));
}

#[gpui_kit::test]
fn a_rows_element_ids_carry_its_runtimes_id(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    // Studio: Laptop, build box and gpu box.
    let mut gpu = build_box_runtime(GPU_RUNTIME);
    gpu["name"] = json!("gpu box");
    gpu["destination"] = json!("dev@gpu.example");
    let list = json!({"version": 1, "last_opened": STUDIO, "workspaces": [
        {"id": "local", "name": "Main", "runtime": {"kind": "local"}},
        {"id": STUDIO, "name": "Studio", "runtime": {"kind": "local", "name": "Laptop"},
            "more_runtimes": [build_box_runtime(BUILD_BOX_RUNTIME), gpu]},
    ]});
    let scripted = ScriptedRemote::new(scripted_config(None, None));
    let (window, _root) = open_page(cx, &home, list, &scripted);
    for key in [STUDIO, BUILD_BOX_RUNTIME, GPU_RUNTIME] {
        assert!(drawn(cx, window, runtime_row_id(&studio(), key)), "{key}");
        assert!(drawn(cx, window, runtime_menu_id(&studio(), key)), "{key}");
    }
    assert_eq!(
        name(cx, window, runtime_menu_id(&studio(), GPU_RUNTIME)),
        "gpu box menu, a runtime of Studio"
    );

    // Tab from Studio's Open: its Workspace menu, then Laptop's, build box's
    // and gpu box's menu buttons, in that order.
    for _ in 0..30 {
        if has_focus(cx, window, workspace_open_id(&studio())) {
            break;
        }
        press(cx, window, "tab");
    }
    assert!(has_focus(cx, window, workspace_open_id(&studio())));
    for stop in [
        workspace_menu_id(&studio()),
        runtime_menu_id(&studio(), STUDIO),
        runtime_menu_id(&studio(), BUILD_BOX_RUNTIME),
        runtime_menu_id(&studio(), GPU_RUNTIME),
    ] {
        press(cx, window, "tab");
        assert!(has_focus(cx, window, stop.clone()), "Tab to {stop:?}");
    }
}

fn annex() -> WorkspaceId {
    WorkspaceId::parse(ANNEX).unwrap_or_else(|| panic!("ANNEX is a Workspace id"))
}

/// A first runtime on another machine, as a file holds one that took no id.
fn first_ssh(name: Option<&str>, destination: &str) -> Value {
    let mut runtime = json!({"kind": "ssh", "destination": destination,
        "port": null, "home": "~/.smithagents", "data_path": "auto", "https_port": 7443,
        "https_listen": "0.0.0.0", "https_address": null});
    if let Some(name) = name {
        runtime["name"] = json!(name);
    }
    runtime
}

/// What the radio group `id` reads as chosen, on a fresh frame.
fn chosen(cx: &mut TestAppContext, window: WindowHandle<Root>, id: &'static str) -> String {
    let mut text = String::new();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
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
    .unwrap_or_else(|e| panic!("the window is gone: {e}"));
    text
}

/// Workspace `id`'s menu, from its button on the page.
fn open_workspace_menu(cx: &mut TestAppContext, window: WindowHandle<Root>, id: &WorkspaceId) {
    click(cx, window, workspace_menu_id(id));
}

/// The Add form of Workspace `id`, from its menu.
fn add_form(cx: &mut TestAppContext, window: WindowHandle<Root>, id: &WorkspaceId) {
    open_workspace_menu(cx, window, id);
    choose_in_menu(cx, window, "Add runtime…");
    assert!(drawn(cx, window, FORM_ID), "the Add form is open");
}

/// The root's own `add_runtime`, called as a caller other than the page.
fn add_runtime_of(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    root: &Entity<AppRoot>,
    workspace: &WorkspaceId,
    name: Option<&str>,
    place: Place,
) -> Result<RuntimeId, String> {
    let name = name.map(str::to_owned);
    let result = cx
        .update_window(window.into(), |_, _, cx| {
            root.update(cx, |root, cx| {
                root.add_runtime(workspace, name, place, None, cx)
            })
        })
        .unwrap_or_else(|e| panic!("the window is gone: {e}"));
    cx.run_until_parked();
    frame(cx, window);
    result
}

/// The lines of the rows of Workspace `id`, as the root's list gives them.
fn lines_of(
    cx: &mut TestAppContext,
    root: &Entity<AppRoot>,
    home: &Path,
    id: &WorkspaceId,
) -> Vec<String> {
    root.read_with(cx, |root, _| {
        workspace_rows(root.list(), root.open_id(), root.shown_runtime(), home)
            .into_iter()
            .find(|row| row.id == *id)
            .unwrap_or_else(|| panic!("the Workspace has no row"))
            .runtimes
            .into_iter()
            .map(|runtime| runtime.line)
            .collect()
    })
}

#[gpui_kit::test]
fn a_runtime_is_added_to_the_open_workspace_and_nothing_else_changes(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    // Lab is open, its one runtime "gpu box" on another machine.
    let list = json!({"version": 1, "last_opened": LAB, "workspaces": [
        {"id": "local", "name": "Main", "runtime": {"kind": "local"}},
        {"id": LAB, "name": "Lab", "runtime": first_ssh(Some("gpu box"), "dev@gpu.example")},
    ]});
    let scripted = ScriptedRemote::new(scripted_config(None, None));
    let (window, root) = open_page(cx, &home, list, &scripted);
    let list_file = home.join("app-workspaces.json");
    let before = read_json(&list_file);
    let shell_before = current_shell(cx, &root);
    assert_eq!(shown(cx, &root), LAB);

    // Lab's menu offers it, between Rename… and Remove….
    open_workspace_menu(cx, window, &lab());
    assert_eq!(
        menu_lines(cx, window),
        [
            "Open another Workspace first.",
            "Rename…",
            "Add runtime…",
            "Remove…"
        ]
    );
    choose_in_menu(cx, window, "Add runtime…");
    assert_eq!(label(cx, window, FORM_TITLE_ID), "Add a runtime to Lab");
    assert!(!drawn(cx, window, NAME_INPUT_ID), "no Workspace name in it");
    assert!(
        !drawn(cx, window, RUNTIME_GROUP_NOTE_ID),
        "no caption either"
    );
    assert!(chosen(cx, window, WHERE_ID).contains("This computer"));
    assert_eq!(name(cx, window, ADD_RUNTIME_ID), "Add runtime");
    fill(cx, window, RUNTIME_NAME_INPUT_ID, "Laptop");
    click(cx, window, ADD_RUNTIME_ID);
    assert!(!drawn(cx, window, FORM_ID), "saved: the form closed");

    // Its first runtime is as it was; the new one follows it.
    let after = read_json(&list_file);
    let lab_listed = &after["workspaces"][1];
    assert_eq!(lab_listed["runtime"], before["workspaces"][1]["runtime"]);
    assert_eq!(lab_listed["more_runtimes"].as_array().unwrap().len(), 1);
    let added = &lab_listed["more_runtimes"][0];
    assert_eq!(
        (&added["kind"], &added["name"]),
        (&json!("local"), &json!("Laptop"))
    );
    let added_id = added["id"].as_str().unwrap().to_owned();
    assert_ne!(
        added_id, LAB,
        "a runtime that is added has an id of its own"
    );
    assert_eq!(after["workspaces"][0], before["workspaces"][0]);

    // Nothing else changed: the shell, what it shows, no question, no ssh.
    assert!(
        current_shell(cx, &root) == shell_before,
        "the shell is the same"
    );
    assert_eq!(shown(cx, &root), LAB);
    assert!(!dialog_open(cx, window), "this computer asks nothing");
    assert!(scripted.asked().is_empty());

    // The card of Lab lists both.
    assert_eq!(
        lines_of(cx, &root, &home, &lab()),
        ["gpu box · dev@gpu.example", "Laptop · This computer"]
    );
    assert!(drawn(cx, window, RUNTIMES_CAPTION_ID));
    assert!(drawn(cx, window, runtime_row_id(&lab(), &added_id)));
    assert!(drawn(cx, window, runtime_row_id(&lab(), LAB)));
}

#[gpui_kit::test]
fn adding_a_runtime_on_another_machine_saves_it_then_asks_to_install(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    // Studio is shown at its runtime Laptop.
    let list = json!({"version": 1, "last_opened": STUDIO, "workspaces": [
        {"id": "local", "name": "Main", "runtime": {"kind": "local"}},
        {"id": STUDIO, "name": "Studio", "runtime": {"kind": "local", "name": "Laptop"}},
    ]});
    let scripted = ScriptedRemote::new(scripted_config(None, None));
    scripted.answer_machine_checks(vec![
        Ok(machine_check(DaemonFound::Missing, None)),
        Ok(machine_check(DaemonFound::Missing, None)),
    ]);
    scripted.answer_copies(vec![Ok(())]);
    scripted.answer_activates(vec![Ok(a_daemon_running())]);
    let (window, root) = open_page(cx, &home, list, &scripted);
    let list_file = home.join("app-workspaces.json");
    let shell = current_shell(cx, &root);

    // Check the machine works from this form as from the New form: its list
    // shows under the SSH fields.
    add_form(cx, window, &studio());
    fill(cx, window, DESTINATION_INPUT_ID, "dev@build.example");
    fill(cx, window, RUNTIME_NAME_INPUT_ID, "build box");
    click(cx, window, CHECK_BUTTON_ID);
    until_checked(cx, window);
    assert_eq!(scripted.times(Asked::CheckMachine), 1);

    // Add runtime saves it, then asks Install's question; nothing of this
    // window closes, the runtime shown being another.
    click(cx, window, ADD_RUNTIME_ID);
    assert!(!drawn(cx, window, FORM_ID));
    assert_eq!(
        read_json(&list_file)["workspaces"][1]["more_runtimes"][0]["destination"],
        "dev@build.example",
        "saved before the question"
    );
    assert_eq!(
        label(cx, window, DAEMON_QUESTION_TITLE_ID),
        "Install the daemon on build box?"
    );
    assert!(
        !label(cx, window, DAEMON_QUESTION_TEXT_ID).contains("chat tabs"),
        "the runtime shown is another: nothing of this window closes"
    );
    click(cx, window, DAEMON_QUESTION_CANCEL_ID);
    assert_eq!(scripted.times(Asked::Copy), 0);
    assert_eq!(
        read_json(&list_file)["workspaces"][1]["more_runtimes"]
            .as_array()
            .unwrap()
            .len(),
        1,
        "Cancel leaves it listed"
    );

    // Again on another machine, and Install: the steps, held at their check.
    let release = scripted.hold(Asked::CheckMachine);
    add_form(cx, window, &studio());
    fill(cx, window, DESTINATION_INPUT_ID, "dev@gpu.example");
    fill(cx, window, RUNTIME_NAME_INPUT_ID, "gpu box");
    click(cx, window, ADD_RUNTIME_ID);
    assert_eq!(
        label(cx, window, DAEMON_QUESTION_TITLE_ID),
        "Install the daemon on gpu box?"
    );
    click(cx, window, DAEMON_QUESTION_CONFIRM_ID);
    assert_eq!(label(cx, window, STEPS_TITLE_ID), "Installing on gpu box");
    until(cx, "the run's check", |_| {
        scripted.times(Asked::CheckMachine) == 2
    });

    // While that run is held, Add runtime with "Another machine, over SSH"
    // is disabled, under the line that says why.
    add_form(cx, window, &studio());
    fill(cx, window, DESTINATION_INPUT_ID, "dev@spare.example");
    assert!(disabled(cx, window, ADD_RUNTIME_ID));
    assert_eq!(label(cx, window, FORM_BUSY_ID), ONE_OPERATION_TEXT);
    click(cx, window, ADD_RUNTIME_ID);
    press(cx, window, "enter");
    assert_eq!(
        read_json(&list_file)["workspaces"][1]["more_runtimes"]
            .as_array()
            .unwrap()
            .len(),
        2,
        "nothing was added while the run is held"
    );
    click(cx, window, CANCEL_FORM_ID);

    release();
    until_ended(cx, window, &scripted, 4);
    assert!(
        current_shell(cx, &root) == shell,
        "the shell is the same throughout"
    );
    assert_eq!(shown(cx, &root), STUDIO);
}

#[gpui_kit::test]
fn an_add_over_runtimes_another_version_wrote_is_refused(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    // Studio's `more_runtimes` is a value this version cannot read.
    let list = json!({"version": 1, "last_opened": STUDIO, "workspaces": [
        {"id": "local", "name": "Main", "runtime": {"kind": "local"}},
        {"id": STUDIO, "name": "Studio", "runtime": {"kind": "local", "name": "Laptop"},
            "more_runtimes": {"newer": "shape"}},
    ]});
    write_studio_state(&home, &json!({"shown_runtime": STUDIO}));
    let scripted = ScriptedRemote::new(scripted_config(None, None));
    let (window, root) = open_page(cx, &home, list, &scripted);
    let list_file = home.join("app-workspaces.json");
    let written = fs::read(&list_file).unwrap();
    let place = Place::Ssh(SshRuntime::new(
        Destination::parse("dev@spare.example").unwrap(),
    ));
    assert_eq!(
        add_runtime_of(cx, window, &root, &studio(), None, place),
        Err(MORE_RUNTIMES_UNREADABLE_TEXT.to_owned())
    );
    assert_eq!(
        MORE_RUNTIMES_UNREADABLE_TEXT,
        "This Workspace's runtimes were saved by another version of SmithAgents \
         that this one cannot read, so no runtime is added here."
    );
    assert_eq!(fs::read(&list_file).unwrap(), written, "nothing is written");
}

#[gpui_kit::test]
fn this_computer_is_offered_once_per_workspace(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    // Studio has Laptop, first, and build box.
    let list = json!({"version": 1, "last_opened": STUDIO, "workspaces": [
        {"id": "local", "name": "Main", "runtime": {"kind": "local"}},
        {"id": STUDIO, "name": "Studio", "runtime": {"kind": "local", "name": "Laptop"},
            "more_runtimes": [build_box_runtime(BUILD_BOX_RUNTIME)]},
    ]});
    let studio_folder = workspace_folder(&home, &studio());
    write_studio_state(&home, &json!({"shown_runtime": STUDIO}));
    let scripted = ScriptedRemote::new(scripted_config(None, None));
    let (window, root) = open_page(cx, &home, list, &scripted);
    let list_file = home.join("app-workspaces.json");

    // Laptop is a runtime of Studio: "This computer" is drawn disabled, under
    // its sentence, and "Another machine, over SSH" is the choice.
    add_form(cx, window, &studio());
    assert!(disabled(cx, window, WHERE_LOCAL_ID));
    assert_eq!(
        label(cx, window, WHERE_LOCAL_REASON_ID),
        "This computer is already a runtime of this Workspace."
    );
    assert!(chosen(cx, window, WHERE_ID).contains("Another machine, over SSH"));
    // The choice that cannot be made is not a Tab stop: from the runtime's
    // name, Tab goes on to the choice that can.
    click(cx, window, RUNTIME_NAME_INPUT_ID);
    press(cx, window, "tab");
    assert!(
        !has_focus(cx, window, WHERE_LOCAL_ID),
        "a disabled choice is skipped"
    );
    assert!(has_focus(cx, window, WHERE_SSH_ID));
    click(cx, window, CANCEL_FORM_ID);
    let written = fs::read(&list_file).unwrap();
    assert_eq!(
        add_runtime_of(cx, window, &root, &studio(), None, Place::ThisComputer),
        Err("This computer is already a runtime of this Workspace.".to_owned())
    );
    assert_eq!(
        fs::read(&list_file).unwrap(),
        written,
        "the file is as it was"
    );

    // Laptop is removed (the shell shows build box first): This computer is
    // offered again, and adding it makes no new folder.
    show(cx, window, &root, &build_box());
    ask_remove(cx, window, &studio(), STUDIO);
    click(cx, window, REMOVE_CONFIRM_ID);
    assert_eq!(
        read_json(&list_file)["workspaces"][1]["runtime"]["id"],
        BUILD_BOX_RUNTIME
    );
    let files_before = files_of(&studio_folder);
    add_form(cx, window, &studio());
    assert!(!disabled(cx, window, WHERE_LOCAL_ID));
    assert!(!drawn(cx, window, WHERE_LOCAL_REASON_ID));
    assert!(chosen(cx, window, WHERE_ID).contains("This computer"));
    click(cx, window, ADD_RUNTIME_ID);
    assert!(!drawn(cx, window, FORM_ID), "saved");
    let listed = read_json(&list_file)["workspaces"][1].clone();
    let added = &listed["more_runtimes"][0];
    assert_eq!(added["kind"], "local");
    assert_ne!(added["id"], STUDIO, "the new runtime has a new id");
    assert!(added["id"]
        .as_str()
        .is_some_and(|id| RuntimeId::parse(id).is_some()));
    assert_eq!(
        files_of(&studio_folder),
        files_before,
        "Studio's folder is as it was"
    );
    assert!(scripted.asked().is_empty());
}

#[gpui_kit::test]
fn a_machine_and_a_daemon_are_each_one_runtime(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    // Studio has build box (dev@build.example, ~/.smithagents); Lab has gpu
    // box (dev@gpu.example, ~/.smithagents).
    let list = json!({"version": 1, "last_opened": STUDIO, "workspaces": [
        {"id": "local", "name": "Main", "runtime": {"kind": "local"}},
        {"id": STUDIO, "name": "Studio", "runtime": {"kind": "local", "name": "Laptop"},
            "more_runtimes": [build_box_runtime(BUILD_BOX_RUNTIME)]},
        {"id": LAB, "name": "Lab", "runtime": first_ssh(Some("gpu box"), "dev@gpu.example")},
    ]});
    let scripted = ScriptedRemote::new(scripted_config(None, None));
    let (window, root) = open_page(cx, &home, list, &scripted);
    let list_file = home.join("app-workspaces.json");
    let written = fs::read(&list_file).unwrap();
    let taken = "~/.smithagents on dev@gpu.example is already the runtime gpu box of Lab. \
                 A daemon belongs to one Workspace: choose another folder on that machine.";

    // The machine build box is on, in another folder: refused under the
    // destination.
    add_form(cx, window, &studio());
    fill(cx, window, DESTINATION_INPUT_ID, "dev@build.example");
    fill(cx, window, HOME_INPUT_ID, "~/second");
    click(cx, window, ADD_RUNTIME_ID);
    assert_eq!(
        label(cx, window, DESTINATION_ERROR_ID),
        "dev@build.example is already a runtime of this Workspace."
    );
    assert_eq!(
        fs::read(&list_file).unwrap(),
        written,
        "nothing was written"
    );

    // Another Workspace's machine and folder: refused under the folder.
    fill(cx, window, DESTINATION_INPUT_ID, "dev@gpu.example");
    assert!(
        !drawn(cx, window, DESTINATION_ERROR_ID),
        "it goes once its field changes"
    );
    fill(cx, window, HOME_INPUT_ID, "~/.smithagents");
    click(cx, window, ADD_RUNTIME_ID);
    assert_eq!(label(cx, window, HOME_ERROR_ID), taken);
    assert_eq!(
        fs::read(&list_file).unwrap(),
        written,
        "nothing was written"
    );

    // Another folder there: saved.
    fill(cx, window, HOME_INPUT_ID, "~/second");
    assert!(!drawn(cx, window, HOME_ERROR_ID));
    click(cx, window, ADD_RUNTIME_ID);
    assert!(!drawn(cx, window, FORM_ID), "saved");
    assert_eq!(
        read_json(&list_file)["workspaces"][1]["more_runtimes"][1]["home"],
        "~/second"
    );
    click(cx, window, DAEMON_QUESTION_CANCEL_ID);

    // The New form: a first runtime on Lab's machine and folder, the same
    // sentence under its folder, and nothing is created.
    let written = fs::read(&list_file).unwrap();
    click(cx, window, NEW_WORKSPACE_ID);
    fill(cx, window, NAME_INPUT_ID, "Annex");
    click(cx, window, WHERE_SSH_ID);
    fill(cx, window, DESTINATION_INPUT_ID, "dev@gpu.example");
    click(cx, window, CREATE_ID);
    assert_eq!(label(cx, window, HOME_ERROR_ID), taken);
    assert!(drawn(cx, window, FORM_ID), "the form stays");
    assert_eq!(
        fs::read(&list_file).unwrap(),
        written,
        "nothing was created"
    );
    assert_eq!(
        root.read_with(cx, |root, _| root.list().workspaces().len()),
        3
    );
    click(cx, window, CANCEL_FORM_ID);

    // Edit… of Lab's gpu box (Lab is not open) to build box's machine and
    // folder of Studio: refused under the folder, naming build box of
    // Studio; its HTTPS port alone changed is saved.
    edit_row(cx, window, &lab(), LAB);
    fill(cx, window, DESTINATION_INPUT_ID, "dev@build.example");
    click(cx, window, SAVE_ID);
    assert_eq!(
        label(cx, window, HOME_ERROR_ID),
        "~/.smithagents on dev@build.example is already the runtime build box of Studio. \
         A daemon belongs to one Workspace: choose another folder on that machine."
    );
    assert_eq!(
        fs::read(&list_file).unwrap(),
        written,
        "nothing was written"
    );
    click(cx, window, CANCEL_FORM_ID);
    edit_row(cx, window, &lab(), LAB);
    fill(cx, window, HTTPS_PORT_INPUT_ID, "8443");
    click(cx, window, SAVE_ID);
    assert!(!drawn(cx, window, FORM_ID), "saved");
    assert_eq!(
        read_json(&list_file)["workspaces"][2]["runtime"]["https_port"],
        8443
    );
}

#[gpui_kit::test]
fn a_second_runtime_with_the_same_default_name_must_be_named(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    // Studio has an unnamed runtime on dev@build.example.
    let list = json!({"version": 1, "last_opened": STUDIO, "workspaces": [
        {"id": "local", "name": "Main", "runtime": {"kind": "local"}},
        {"id": STUDIO, "name": "Studio", "runtime": first_ssh(None, "dev@build.example")},
    ]});
    let scripted = ScriptedRemote::new(scripted_config(None, None));
    scripted.answer_machine_checks(vec![Ok(machine_check(DaemonFound::Missing, None))]);
    let (window, root) = open_page(cx, &home, list, &scripted);
    let list_file = home.join("app-workspaces.json");
    let written = fs::read(&list_file).unwrap();

    // The same machine on another SSH port and folder, no name.
    add_form(cx, window, &studio());
    assert!(chosen(cx, window, WHERE_ID).contains("This computer"));
    click(cx, window, WHERE_SSH_ID);
    fill(cx, window, DESTINATION_INPUT_ID, "dev@build.example");
    fill(cx, window, SSH_PORT_INPUT_ID, "2222");
    fill(cx, window, HOME_INPUT_ID, "~/second");
    click(cx, window, ADD_RUNTIME_ID);
    assert_eq!(
        label(cx, window, RUNTIME_NAME_ERROR_ID),
        "Another runtime of this Workspace is shown as dev@build.example. Give this one another name."
    );
    assert!(
        has_focus(cx, window, RUNTIME_NAME_INPUT_ID),
        "the first field refused takes the focus"
    );
    assert_eq!(fs::read(&list_file).unwrap(), written);

    // Named, it is saved, with its SSH port.
    fill(cx, window, RUNTIME_NAME_INPUT_ID, "build box 2");
    click(cx, window, ADD_RUNTIME_ID);
    assert!(!drawn(cx, window, FORM_ID), "saved");
    let added = read_json(&list_file)["workspaces"][1]["more_runtimes"][0].clone();
    assert_eq!(
        (&added["name"], &added["port"]),
        (&json!("build box 2"), &json!(2222))
    );
    // The root's own add refuses the same, whatever calls it.
    let place = root.read_with(cx, |root, _| {
        let listed = root.list().get(&studio()).unwrap();
        match &listed.usable().next().unwrap().place {
            Place::Ssh(ssh) => {
                let mut other = ssh.clone();
                other.port = Some(2223);
                other.home = smithagents_client::remote::RemoteHome::parse("~/third").unwrap();
                Place::Ssh(other)
            }
            Place::ThisComputer => unreachable!("the first runtime is on another machine"),
        }
    });
    assert_eq!(
        add_runtime_of(cx, window, &root, &studio(), None, place),
        Err("Another runtime of this Workspace is shown as dev@build.example. Give this one another name."
            .to_owned())
    );
}

#[gpui_kit::test]
fn the_new_form_captions_its_first_runtime(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    let scripted = ScriptedRemote::new(scripted_config(None, None));
    let (window, _root) = open_page(cx, &home, two_runtimes(), &scripted);
    click(cx, window, NEW_WORKSPACE_ID);
    assert_eq!(name(cx, window, RUNTIME_GROUP_ID), "First runtime");
    assert_eq!(
        label(cx, window, RUNTIME_GROUP_NOTE_ID),
        "You can add more runtimes later."
    );
    assert_eq!(
        label(cx, window, INTRO_ID),
        "A Workspace groups repositories, agents, queues and routines in this app. Its agents \
         run on its runtimes: this computer, and other machines you add."
    );
    // Tab goes Name, Runtime name, This computer, Another machine, Worktree,
    // Container, Cancel, Create Workspace.
    assert!(has_focus(cx, window, NAME_INPUT_ID));
    for stop in [
        RUNTIME_NAME_INPUT_ID,
        WHERE_LOCAL_ID,
        WHERE_SSH_ID,
        FORM_ISOLATION_WORKTREE_ID,
        FORM_ISOLATION_CONTAINER_ID,
        CANCEL_FORM_ID,
        CREATE_ID,
    ] {
        press(cx, window, "tab");
        assert!(has_focus(cx, window, stop), "Tab to {stop}");
    }
}

#[gpui_kit::test]
fn an_add_that_cannot_be_kept_adds_nothing(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    // Studio, open; its runtime is on another machine.
    let list = json!({"version": 1, "last_opened": STUDIO, "workspaces": [
        {"id": "local", "name": "Main", "runtime": {"kind": "local"}},
        {"id": STUDIO, "name": "Studio", "runtime": first_ssh(Some("build box"), "dev@build.example")},
    ]});
    let scripted = ScriptedRemote::new(scripted_config(None, None));

    // A process that does not hold the app home's lock: the form says so
    // under its buttons and the file is as it was.
    allow_link_threads(cx);
    let (remote, _) = scripted_remote(&home, scripted.clone());
    let (shells, _) = offline_shells_at(&home, |_| vec![]);
    let (window, root) = open_with(cx, &home, list, remote, shells, true);
    press(cx, window, "cmd-shift-o");
    let list_file = home.join("app-workspaces.json");
    let written = fs::read(&list_file).unwrap();
    add_form(cx, window, &studio());
    click(cx, window, ADD_RUNTIME_ID);
    assert_eq!(label(cx, window, FORM_ERROR_ID), LIST_READ_ONLY_TEXT);
    assert!(drawn(cx, window, FORM_ID), "the form stays");
    assert_eq!(fs::read(&list_file).unwrap(), written);
    let place = Place::Ssh(SshRuntime::new(
        Destination::parse("dev@spare.example").unwrap(),
    ));
    assert_eq!(
        add_runtime_of(cx, window, &root, &studio(), None, place),
        Err(LIST_READ_ONLY_TEXT.to_owned())
    );
    assert_eq!(fs::read(&list_file).unwrap(), written);
}

#[gpui_kit::test]
fn a_workspace_with_sixteen_runtimes_adds_no_more(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    // Annex: this computer and fifteen others, sixteen in all.
    let mut more: Vec<Value> = Vec::new();
    for n in 0..15 {
        let mut runtime = first_ssh(None, &format!("dev@box{n}.example"));
        runtime["id"] = json!(format!("00000000-0000-4000-8000-{n:012}"));
        more.push(runtime);
    }
    let list = json!({"version": 1, "last_opened": STUDIO, "workspaces": [
        {"id": "local", "name": "Main", "runtime": {"kind": "local"}},
        {"id": STUDIO, "name": "Studio", "runtime": {"kind": "local", "name": "Laptop"}},
        {"id": ANNEX, "name": "Annex", "runtime": {"kind": "local", "name": "Laptop 3"},
            "more_runtimes": more},
    ]});
    let scripted = ScriptedRemote::new(scripted_config(None, None));
    let (window, root) = open_page(cx, &home, list, &scripted);

    // The menu's item is disabled under the line that says why, and the root
    // refuses the same.
    open_workspace_menu(cx, window, &annex());
    assert_eq!(
        menu_lines(cx, window),
        [
            "Rename…",
            "A Workspace has at most 16 runtimes.",
            "Add runtime…",
            "Remove…"
        ]
    );
    choose_in_menu(cx, window, "Add runtime…");
    assert!(!drawn(cx, window, FORM_ID), "disabled");
    press(cx, window, "escape");
    let before = root.read_with(cx, |root, _| root.list().clone());
    assert_eq!(
        add_runtime_of(
            cx,
            window,
            &root,
            &annex(),
            None,
            Place::Ssh(SshRuntime::new(
                Destination::parse("dev@box99.example").unwrap()
            ))
        ),
        Err("A Workspace has at most 16 runtimes.".to_owned())
    );
    assert_eq!(root.read_with(cx, |root, _| root.list().clone()), before);
}

#[gpui_kit::test]
fn a_save_that_fails_takes_the_add_back_and_the_folder_it_made(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    // Studio, open, has no folder yet and one runtime on another machine.
    let list = json!({"version": 1, "last_opened": STUDIO, "workspaces": [
        {"id": "local", "name": "Main", "runtime": {"kind": "local"}},
        {"id": STUDIO, "name": "Studio", "runtime": first_ssh(Some("build box"), "dev@build.example")},
    ]});
    let scripted = ScriptedRemote::new(scripted_config(None, None));
    let (window, root) = open_page(cx, &home, list, &scripted);
    let studio_folder = workspace_folder(&home, &studio());
    assert!(!studio_folder.exists(), "nothing made it");

    // The list's file cannot be written: the page lists what it listed, the
    // form says why under its buttons, and a folder the add made is gone.
    let blocked = home.join("app-workspaces.json");
    fs::remove_file(&blocked).unwrap();
    fs::create_dir(&blocked).unwrap();
    fs::write(blocked.join("kept"), "").unwrap();
    let before = root.read_with(cx, |root, _| root.list().clone());
    add_form(cx, window, &studio());
    click(cx, window, ADD_RUNTIME_ID);
    assert!(
        label(cx, window, FORM_ERROR_ID).starts_with("Could not save the list of Workspaces: "),
        "{}",
        label(cx, window, FORM_ERROR_ID)
    );
    assert_eq!(root.read_with(cx, |root, _| root.list().clone()), before);
    assert_eq!(
        lines_of(cx, &root, &home, &studio()),
        ["Runtime: build box · dev@build.example"]
    );
    assert!(
        !studio_folder.exists(),
        "the folder this add made is removed again"
    );
}

#[test]
fn an_add_event_prints_its_workspace_alone() {
    let event = PageEvent::AddRuntime {
        workspace: studio(),
        name: Some("secret name".to_owned()),
        place: Place::Ssh(SshRuntime::new(
            Destination::parse("dev@secret.example").unwrap(),
        )),
        isolation: None,
    };
    let printed = format!("{event:?}");
    assert!(
        printed.contains("AddRuntime") && printed.contains(STUDIO),
        "{printed}"
    );
    assert!(
        !printed.contains("secret"),
        "no name and no place in an event's log: {printed}"
    );
}

/// Studio (open, its runtime "Laptop" on this computer) and Lab (not open,
/// its runtime "gpu box" on another machine).
fn lab_and_studio_list() -> Value {
    json!({"version": 1, "last_opened": STUDIO, "workspaces": [
        {"id": "local", "name": "Main", "runtime": {"kind": "local"}},
        {"id": STUDIO, "name": "Studio", "runtime": {"kind": "local", "name": "Laptop"}},
        {"id": LAB, "name": "Lab", "runtime": first_ssh(Some("gpu box"), "dev@gpu.example")},
    ]})
}

#[gpui_kit::test]
fn enter_on_the_add_form_adds_as_its_button_does(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    let scripted = ScriptedRemote::new(scripted_config(None, None));
    let (window, _root) = open_page(cx, &home, lab_and_studio_list(), &scripted);
    let list_file = home.join("app-workspaces.json");

    // Studio's one runtime is this computer, so the form adds another
    // machine's: Enter in a field saves it, and the form closes.
    add_form(cx, window, &studio());
    click(cx, window, WHERE_SSH_ID);
    fill(cx, window, RUNTIME_NAME_INPUT_ID, "build box");
    fill(cx, window, DESTINATION_INPUT_ID, "dev@build.example");
    press(cx, window, "enter");
    assert!(
        !drawn(cx, window, FORM_ID),
        "Enter saved it, as the button does"
    );
    let added = read_json(&list_file)["workspaces"][1]["more_runtimes"][0].clone();
    assert_eq!(
        (&added["kind"], &added["name"], &added["destination"]),
        (
            &json!("ssh"),
            &json!("build box"),
            &json!("dev@build.example")
        )
    );
}

#[gpui_kit::test]
fn an_add_form_closes_when_its_workspace_leaves_the_list(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    let scripted = ScriptedRemote::new(scripted_config(None, None));
    let (window, root) = open_page(cx, &home, lab_and_studio_list(), &scripted);

    // Lab's Add form is open while Studio stays open.
    add_form(cx, window, &lab());
    assert_eq!(label(cx, window, FORM_TITLE_ID), "Add a runtime to Lab");
    let removed = cx
        .update_window(window.into(), |_, _, cx| {
            root.update(cx, |root, cx| root.remove_workspace(&lab(), cx))
        })
        .unwrap();
    assert_eq!(removed, Ok(()));
    cx.run_until_parked();
    frame(cx, window);
    assert!(
        !drawn(cx, window, FORM_ID),
        "the form of a Workspace that is gone closes"
    );
}

#[gpui_kit::test]
fn a_name_the_form_would_have_refused_is_refused_under_the_name_by_the_root(
    cx: &mut TestAppContext,
) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    let scripted = ScriptedRemote::new(scripted_config(None, None));
    let (window, root) = open_page(cx, &home, lab_and_studio_list(), &scripted);
    let list_file = home.join("app-workspaces.json");
    let written = fs::read(&list_file).unwrap();

    // An event that reaches the root with a name of 61 characters (the form
    // never sends one) adds nothing, and the name's own refusal shows under
    // the name.
    add_form(cx, window, &lab());
    let page = root.read_with(cx, |root, _| root.page().clone());
    page.update(cx, |_, cx| {
        cx.emit(PageEvent::AddRuntime {
            workspace: lab(),
            name: Some("n".repeat(61)),
            place: Place::ThisComputer,
            isolation: None,
        })
    });
    cx.run_until_parked();
    frame(cx, window);
    assert_eq!(
        label(cx, window, RUNTIME_NAME_ERROR_ID),
        "A name has at most 60 characters."
    );
    assert!(drawn(cx, window, FORM_ID), "the form stays");
    assert_eq!(fs::read(&list_file).unwrap(), written, "nothing was added");
}

// ---- The Runtime selector ------------------------------------------------------

/// How long the pointer rests on the selector before its popover shows, and
/// how long after it has left the popover goes: the card's own delays.
const OPEN_DELAY: Duration = Duration::from_millis(600);
const CLOSE_DELAY: Duration = Duration::from_millis(300);

/// Each item of the open menu as `(text, checked)`, top to bottom; a
/// separator reads nothing and is left out.
fn menu_items(cx: &mut TestAppContext, window: WindowHandle<Root>) -> Vec<(String, bool)> {
    let mut items = Vec::new();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        let texts = test_support::texts(window);
        items = window
            .within("popup-menu")
            .find_all_by_role(Role::MenuItem)
            .into_iter()
            .filter_map(|item| {
                let text: Vec<&str> = texts
                    .iter()
                    .filter(|text| text.path().starts_with(item.path()))
                    .map(|text| text.text())
                    .collect();
                let text = text.join(" ");
                (!text.is_empty()).then(|| (text, item.checked() == Some(true)))
            })
            .collect();
    })
    .unwrap_or_else(|e| panic!("the window is gone: {e}"));
    items
}

/// One line of a menu, as [`menu_items`] reads it.
fn item(text: &str, checked: bool) -> (String, bool) {
    (text.to_owned(), checked)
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
    .unwrap_or_else(|e| panic!("the window is gone: {e}"));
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
        .unwrap_or_else(|e| panic!("the window is gone: {e}"));
    cx.run_until_parked();
}

/// Presses Tab until the element `id` has the focus.
fn tab_to(cx: &mut TestAppContext, window: WindowHandle<Root>, id: &'static str) {
    for _ in 0..40 {
        if has_focus(cx, window, id) {
            return;
        }
        press(cx, window, "tab");
    }
    panic!("Tab never reached {id}");
}

/// The shell's model says its queue is held (CPU use over its limit).
fn hold_the_queue(cx: &mut TestAppContext, root: &Entity<AppRoot>) {
    let status: LimitsStatus = serde_json::from_value(json!({
        "at": "2026-11-28T15:04:05Z",
        "machine": {"cpu_percent": 91.3,
            "memory": {"available_bytes": 6549825126u64, "total_bytes": 17179869184u64},
            "disks": []},
        "usage": {
            "day": {"from": "2026-11-28T05:00:00Z", "to": "2026-11-29T05:00:00Z",
                "counted_tokens": 0, "input_tokens": 0, "output_tokens": 0,
                "cache_creation_tokens": 0, "cache_read_tokens": 0, "cost_usd": 0.0, "runs": 0},
            "week": {"from": "2026-11-23T05:00:00Z", "to": "2026-11-30T05:00:00Z",
                "counted_tokens": 0, "input_tokens": 0, "output_tokens": 0,
                "cache_creation_tokens": 0, "cache_read_tokens": 0, "cost_usd": 0.0, "runs": 0}
        },
        "plan": [],
        "holds": [{"kind": "cpu", "percent": 91.3, "max_percent": 85}]
    }))
    .unwrap_or_else(|e| panic!("not a limits status: {e}"));
    shell_state(cx, root).update(cx, |state, cx| {
        // A hold shows on a queued intent.
        state.dispatch(
            Action::IntentsLoaded(vec![intent("me", IntentState::Queued, Phase::Review)]),
            cx,
        );
        state.dispatch(Action::LimitsLoaded(status), cx)
    });
}

/// How many tabs the engine was told to close.
fn closes(host: &Rc<RefCell<RecordingHost>>) -> usize {
    host.borrow()
        .calls()
        .iter()
        .filter(|call| matches!(call, HostCall::Close(_)))
        .count()
}

#[gpui_kit::test]
fn the_runtime_selector_switches_the_runtime_shown(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    // Studio's agent "Mercury", whose chat tab is open while Laptop is shown.
    let mercury = agent("Mercury");
    let agents = vec![mercury.clone()];
    let (shells, asked) = offline_shells_at(&home, move |_| agents.clone());
    // Studio is shown at its runtime Laptop, with build box and a runtime
    // this version cannot use, "far".
    let list = json!({"version": 1, "last_opened": STUDIO, "workspaces": [
        {"id": "local", "name": "Main", "runtime": {"kind": "local"}},
        {"id": STUDIO, "name": "Studio", "runtime": {"kind": "local", "name": "Laptop"},
            "more_runtimes": [
                build_box_runtime(BUILD_BOX_RUNTIME),
                {"id": ORBITAL_RUNTIME, "kind": "orbital", "name": "far"},
            ]},
    ]});
    let (window, root, host) = open_with_host(cx, &home, list, no_remote(&home), shells, false);
    let studio_folder = workspace_folder(&home, &studio());
    assert_eq!(
        name(cx, window, CARD_RUNTIME_ID),
        "Runtime: Laptop, connected"
    );
    shell_state(cx, &root).update(cx, |state, cx| {
        state.dispatch(Action::OpenTab(mercury.id), cx)
    });
    cx.run_until_parked();
    frame(cx, window);
    let closed_before = closes(&host);
    let first_shell = current_shell(cx, &root);

    click(cx, window, CARD_RUNTIME_ID);
    assert_eq!(
        menu_items(cx, window),
        [
            item("Laptop", true),
            item("build box", false),
            item("far · Needs a newer SmithAgents", false),
            item("Add runtime…", false),
            item("Runtimes…", false),
        ]
    );
    for id in [
        runtime_choice_id(STUDIO),
        runtime_choice_id(BUILD_BOX_RUNTIME),
        runtime_choice_id(ORBITAL_RUNTIME),
        ADD_RUNTIME_ITEM_ID.into(),
        RUNTIMES_ITEM_ID.into(),
    ] {
        assert!(drawn(cx, window, id.clone()), "{id:?}");
    }
    // A runtime this version cannot use is not choosable: a click on it
    // changes nothing and builds nothing, and the menu stays open.
    let built_so_far = built(&asked);
    click(cx, window, runtime_choice_id(ORBITAL_RUNTIME));
    assert_eq!(built(&asked), built_so_far);
    assert_eq!(shown(cx, &root), STUDIO);
    assert!(current_shell(cx, &root) == first_shell);
    assert!(drawn(cx, window, "popup-menu"), "the menu stays open");
    assert_eq!(closes(&host), closed_before, "no chat was closed yet");
    click(cx, window, runtime_choice_id(BUILD_BOX_RUNTIME));
    assert_eq!(
        closes(&host),
        closed_before + 1,
        "the chat tab opened while Laptop was shown is closed on the engine"
    );
    assert_eq!(
        asked_last(&asked),
        (STUDIO.into(), BUILD_BOX_RUNTIME.into())
    );
    assert!(
        current_shell(cx, &root) != first_shell,
        "the shell is built again"
    );
    assert_eq!(shown(cx, &root), BUILD_BOX_RUNTIME);
    assert_eq!(
        name(cx, window, CARD_RUNTIME_ID),
        "Runtime: build box, connected"
    );
    assert_eq!(name(cx, window, CARD_ID), "Workspace Studio, connected");
    assert_eq!(
        read_json(&studio_folder.join("app-state.json"))["shown_runtime"],
        BUILD_BOX_RUNTIME
    );

    // The menu again: build box is the one checked.
    click(cx, window, CARD_RUNTIME_ID);
    assert_eq!(
        menu_items(cx, window)[..2],
        [item("Laptop", false), item("build box", true)]
    );
    press(cx, window, "escape");
    assert!(!drawn(cx, window, "popup-menu"));

    // Main, opened from the Workspace's menu, has one runtime: the line
    // again, and a click on it opens no menu.
    click(cx, window, CARD_ID);
    click(cx, window, workspace_choice_id(&WorkspaceId::local()));
    assert_eq!(open_id(cx, &root), WorkspaceId::local());
    assert_eq!(
        name(cx, window, CARD_RUNTIME_ID),
        "Runtime: This computer, connected"
    );
    click(cx, window, CARD_RUNTIME_ID);
    assert!(!drawn(cx, window, "popup-menu"), "a line opens no menu");
}

#[gpui_kit::test]
fn the_selector_is_worked_by_the_keyboard_and_carries_the_popover(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    let (shells, asked) = offline_shells_at(&home, |_| vec![]);
    let (window, root) = open_with(cx, &home, two_runtimes(), no_remote(&home), shells, false);

    // Tab reaches the Workspace's button, then the selector. While the
    // selector has the focus the popover shows, with the runtime's line
    // first.
    tab_to(cx, window, CARD_ID);
    assert!(!has_focus(cx, window, CARD_RUNTIME_ID));
    assert_eq!(popover(cx, window), None);
    press(cx, window, "tab");
    assert!(has_focus(cx, window, CARD_RUNTIME_ID));
    assert!(drawn(cx, window, RUNTIME_INFO_ID));
    assert_eq!(popover(cx, window).unwrap()[0], "Runtime: Laptop");
    // Escape closes it and nothing else; the focus stays.
    press(cx, window, "escape");
    assert_eq!(popover(cx, window), None);
    assert!(has_focus(cx, window, CARD_RUNTIME_ID));
    assert!(!drawn(cx, window, "popup-menu"));
    // Enter opens the menu; the popover is not drawn over it.
    press(cx, window, "enter");
    assert!(drawn(cx, window, "popup-menu"), "Enter opens the menu");
    assert_eq!(popover(cx, window), None, "nothing over the menu");
    // The arrow keys and Enter choose build box.
    press(cx, window, "down");
    press(cx, window, "down");
    press(cx, window, "enter");
    cx.run_until_parked();
    frame(cx, window);
    assert_eq!(
        asked_last(&asked),
        (STUDIO.into(), BUILD_BOX_RUNTIME.into()),
        "the shell is built again at build box"
    );
    assert_eq!(shown(cx, &root), BUILD_BOX_RUNTIME);

    // With the pointer: the popover shows after the delay and goes after the
    // pointer has left.
    point_at(cx, window, CARD_RUNTIME_ID);
    wait(cx, window, OPEN_DELAY);
    assert_eq!(popover(cx, window).unwrap()[0], "Runtime: build box");
    point_at(cx, window, STATUS_BAR_ID);
    wait(cx, window, CLOSE_DELAY);
    assert_eq!(popover(cx, window), None);

    // A held queue: the mark is on the selector and its name says so.
    assert!(!drawn(cx, window, CARD_RUNTIME_MARK_ID));
    hold_the_queue(cx, &root);
    frame(cx, window);
    assert!(drawn(cx, window, CARD_RUNTIME_MARK_ID));
    assert_eq!(
        name(cx, window, CARD_RUNTIME_ID),
        "Runtime: build box, connected, queue held"
    );
}

#[gpui_kit::test]
fn the_compact_pane_has_a_marker_for_the_runtime_shown(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    let (shells, asked) = offline_shells_at(&home, |_| vec![]);
    let (window, root) = open_with(cx, &home, two_runtimes(), no_remote(&home), shells, false);
    let compact = |cx: &mut TestAppContext, root: &Entity<AppRoot>| {
        shell_state(cx, root).update(cx, |state, cx| {
            state.set_left_pane_mode(LeftPaneMode::Compact, cx)
        });
        frame(cx, window);
    };

    // Studio has two usable runtimes: a second marker, for the runtime
    // shown, under the Workspace's.
    compact(cx, &root);
    assert_eq!(
        name(cx, window, CARD_MARKER_ID),
        "Workspace Studio, connected"
    );
    assert_eq!(
        name(cx, window, CARD_RUNTIME_MARKER_ID),
        "Runtime: Laptop, connected"
    );
    assert!(!drawn(cx, window, CARD_RUNTIME_ID), "no line when compact");
    // A held queue marks the runtime's marker and not the Workspace's.
    hold_the_queue(cx, &root);
    frame(cx, window);
    assert_eq!(
        name(cx, window, CARD_RUNTIME_MARKER_ID),
        "Runtime: Laptop, connected, queue held"
    );
    assert_eq!(
        name(cx, window, CARD_MARKER_ID),
        "Workspace Studio, connected"
    );
    // The popover is the runtime marker's.
    point_at(cx, window, CARD_RUNTIME_MARKER_ID);
    wait(cx, window, OPEN_DELAY);
    assert!(popover(cx, window).is_some());
    point_at(cx, window, STATUS_BAR_ID);
    wait(cx, window, CLOSE_DELAY);
    point_at(cx, window, CARD_MARKER_ID);
    wait(cx, window, OPEN_DELAY);
    assert_eq!(popover(cx, window), None, "not the Workspace's marker's");

    // The runtime marker opens the selector's menu; choosing build box
    // switches.
    click(cx, window, CARD_RUNTIME_MARKER_ID);
    assert_eq!(
        menu_items(cx, window)[..2],
        [item("Laptop", true), item("build box", false)]
    );
    click(cx, window, runtime_choice_id(BUILD_BOX_RUNTIME));
    assert_eq!(
        asked_last(&asked),
        (STUDIO.into(), BUILD_BOX_RUNTIME.into())
    );

    // Main has one runtime: no runtime marker, and its one marker is named
    // as it was.
    click(cx, window, CARD_ID);
    click(cx, window, workspace_choice_id(&WorkspaceId::local()));
    assert_eq!(open_id(cx, &root), WorkspaceId::local());
    compact(cx, &root);
    assert!(!drawn(cx, window, CARD_RUNTIME_MARKER_ID));
    assert_eq!(
        name(cx, window, CARD_MARKER_ID),
        "Workspace Main, Runtime: This computer, connected"
    );
}

#[gpui_kit::test]
fn the_selector_reaches_add_runtime_and_the_page(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    let (shells, _) = offline_shells_at(&home, |_| vec![]);
    let (window, root) = open_with(cx, &home, two_runtimes(), no_remote(&home), shells, false);

    // Add runtime…: the page shows with the form "Add a runtime to Studio"
    // focused; Escape closes the form, and Escape again returns.
    click(cx, window, CARD_RUNTIME_ID);
    click(cx, window, ADD_RUNTIME_ITEM_ID);
    assert!(root.read_with(cx, |root, _| root.page_shown()));
    assert_eq!(label(cx, window, FORM_TITLE_ID), "Add a runtime to Studio");
    assert!(has_focus(cx, window, RUNTIME_NAME_INPUT_ID));
    press(cx, window, "escape");
    assert!(!drawn(cx, window, FORM_ID), "the first Escape closes it");
    press(cx, window, "escape");
    assert!(!root.read_with(cx, |root, _| root.page_shown()));

    // Runtimes…: the page shows, with no form.
    click(cx, window, CARD_RUNTIME_ID);
    click(cx, window, RUNTIMES_ITEM_ID);
    assert!(root.read_with(cx, |root, _| root.page_shown()));
    assert!(!drawn(cx, window, FORM_ID));
    click(cx, window, BACK_ID);
    assert!(!root.read_with(cx, |root, _| root.page_shown()));
}

#[gpui_kit::test]
fn a_runtime_added_to_or_removed_from_the_open_workspace_changes_its_line_and_its_menu(
    cx: &mut TestAppContext,
) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    // Lab is open, its one runtime "gpu box".
    let list = json!({"version": 1, "last_opened": LAB, "workspaces": [
        {"id": "local", "name": "Main", "runtime": {"kind": "local"}},
        {"id": LAB, "name": "Lab", "runtime": first_ssh(Some("gpu box"), "dev@gpu.example")},
    ]});
    let scripted = ScriptedRemote::new(scripted_config(None, None));
    let (window, root) = open_page(cx, &home, list, &scripted);
    let page_shown = |cx: &mut TestAppContext| root.read_with(cx, |root, _| root.page_shown());

    // One runtime: a line. A runtime added on the page, and Back: a menu
    // button listing both.
    add_form(cx, window, &lab());
    fill(cx, window, RUNTIME_NAME_INPUT_ID, "Laptop");
    click(cx, window, ADD_RUNTIME_ID);
    assert!(!drawn(cx, window, FORM_ID), "saved");
    let added = read_json(&home.join("app-workspaces.json"))["workspaces"][1]["more_runtimes"][0]
        ["id"]
        .as_str()
        .unwrap()
        .to_owned();
    click(cx, window, BACK_ID);
    assert!(!page_shown(cx));
    click(cx, window, CARD_RUNTIME_ID);
    assert_eq!(
        menu_items(cx, window)[..2],
        [item("gpu box", true), item("Laptop", false)]
    );
    press(cx, window, "escape");

    // The added one removed again: a line again.
    press(cx, window, "cmd-shift-o");
    let removed = remove_runtime_of(
        cx,
        window,
        &root,
        &lab(),
        &RuntimeRef::Id(RuntimeId::parse(&added).unwrap()),
    );
    assert_eq!(removed, Ok(()));
    click(cx, window, BACK_ID);
    assert!(!page_shown(cx));
    click(cx, window, CARD_RUNTIME_ID);
    assert!(!drawn(cx, window, "popup-menu"), "a line opens no menu");
    assert_eq!(
        name(cx, window, CARD_RUNTIME_ID),
        "Runtime: gpu box, connected"
    );
}

#[gpui_kit::test]
fn the_selectors_add_runtime_is_disabled_under_its_reason_at_sixteen(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    // Annex, shown at this computer, has sixteen runtimes: this computer and
    // fifteen other machines.
    let mut more: Vec<Value> = Vec::new();
    for n in 0..15 {
        let mut runtime = first_ssh(None, &format!("dev@box{n}.example"));
        runtime["id"] = json!(format!("00000000-0000-4000-8000-{n:012}"));
        more.push(runtime);
    }
    let list = json!({"version": 1, "last_opened": ANNEX, "workspaces": [
        {"id": "local", "name": "Main", "runtime": {"kind": "local"}},
        {"id": ANNEX, "name": "Annex", "runtime": {"kind": "local", "name": "Laptop 3"},
            "more_runtimes": more},
    ]});
    let (shells, asked) = offline_shells_at(&home, |_| vec![]);
    let (window, root) = open_with(cx, &home, list, no_remote(&home), shells, false);
    assert_eq!(open_id(cx, &root), annex());

    // The line that says why is in the menu, above "Add runtime…", which
    // comes before "Runtimes…".
    click(cx, window, CARD_RUNTIME_ID);
    let lines = menu_lines(cx, window);
    assert!(
        lines.contains(&"A Workspace has at most 16 runtimes.".to_owned()),
        "{lines:?}"
    );
    let items = menu_items(cx, window);
    assert_eq!(
        items[items.len() - 2..],
        [item("Add runtime…", false), item("Runtimes…", false)]
    );
    // A click on the disabled item changes nothing: no page, no form, no
    // shell built, and the menu stays open.
    let built_so_far = built(&asked);
    click(cx, window, ADD_RUNTIME_ITEM_ID);
    assert!(!root.read_with(cx, |root, _| root.page_shown()));
    assert!(!drawn(cx, window, FORM_ID));
    assert_eq!(built(&asked), built_so_far);
    assert!(drawn(cx, window, "popup-menu"), "the menu stays open");
    // "Runtimes…" is not disabled.
    click(cx, window, RUNTIMES_ITEM_ID);
    assert!(root.read_with(cx, |root, _| root.page_shown()));
}

#[gpui_kit::test]
fn the_selector_cannot_switch_to_a_runtime_that_steps_hold(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    let scripted = upgrades(1);
    let release = scripted.hold(Asked::CheckMachine);
    allow_link_threads(cx);
    let (remote, _) = scripted_remote(&home, scripted.clone());
    let (shells, asked) = offline_shells_at(&home, |_| vec![]);
    let (window, root) = open_with(cx, &home, held_machine_list(STUDIO), remote, shells, false);
    press(cx, window, "cmd-shift-o");
    // Studio is shown at its runtime Laptop.
    assert_eq!(shown(cx, &root), STUDIO);
    let built_so_far = built(&asked);
    let shell = current_shell(cx, &root);
    let state_file = workspace_folder(&home, &studio()).join("app-state.json");

    // Lab's run on build box's machine and folder is under way.
    ask_upgrade(cx, window, &lab());
    click(cx, window, DAEMON_QUESTION_CONFIRM_ID);
    until(cx, "the run's check", |_| {
        scripted.times(Asked::CheckMachine) == 1
    });

    // The selector, with the page put away, chooses build box: the status
    // bar says to wait, and the shell, the runtime shown and the file are as
    // they were.
    click(cx, window, BACK_ID);
    assert!(!root.read_with(cx, |root, _| root.page_shown()));
    click(cx, window, CARD_RUNTIME_ID);
    assert!(drawn(cx, window, "popup-menu"));
    click(cx, window, runtime_choice_id(BUILD_BOX_RUNTIME));
    assert_eq!(status_text(cx, window), ONE_OPERATION_TEXT);
    assert_eq!(shown(cx, &root), STUDIO);
    assert!(current_shell(cx, &root) == shell, "no reopen");
    assert_eq!(built(&asked), built_so_far);
    assert!(!state_file.exists(), "nothing was remembered");

    // The run ended: the selector switches.
    press(cx, window, "cmd-shift-o");
    release();
    until_ended(cx, window, &scripted, 3);
    press(cx, window, "escape");
    click(cx, window, CARD_RUNTIME_ID);
    click(cx, window, runtime_choice_id(BUILD_BOX_RUNTIME));
    assert_eq!(shown(cx, &root), BUILD_BOX_RUNTIME);
    assert_eq!(read_json(&state_file)["shown_runtime"], BUILD_BOX_RUNTIME);
}
