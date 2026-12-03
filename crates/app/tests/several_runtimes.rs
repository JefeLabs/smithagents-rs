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

use std::fs;
use std::path::Path;
use std::time::Duration;

use common::page::{
    choose_in_menu, click, current_shell, disabled, drawn, frame, label, name, open_id,
    open_runtime_menu, open_with, press, read_json, shell_state, status_text, until,
};
use common::remote::{scripted_config, Asked, ScriptedRemote};
use common::root::{linked_shells, no_remote, offline_shells_at, scripted_remote};
use common::ui::allow_link_threads;
use gpui_kit::base::Root;
use gpui_kit::{AppContext as _, Entity, TestAppContext, WindowHandle};
use serde_json::{json, Value};
use smithagents_app::app_root::AppRoot;
use smithagents_app::app_state::AppStateStore;
use smithagents_app::check_vm::ONE_OPERATION_TEXT;
use smithagents_app::install_vm::NOT_FOLLOWED_RUNTIME_TEXT;
use smithagents_app::views::rail::RailEntry;
use smithagents_app::views::workspaces::{
    step_row_id, workspace_open_id, CARD_RUNTIME_ID, DAEMON_QUESTION_CONFIRM_ID,
    DAEMON_QUESTION_TEXT_ID, PANEL_CLOSE_ID, STEPS_ID,
};
use smithagents_app::workspace_vm::card_choices;
use smithagents_app::workspaces::{workspace_folder, RuntimeId, WorkspaceId};
use smithagents_client::remote::{DaemonFound, RemoteError};
use smithagents_core::daemon::{DaemonInfo, DaemonToken, DaemonVersion};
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
    WorkspaceId::parse(STUDIO).unwrap()
}

fn laptop() -> RuntimeId {
    RuntimeId::of_workspace(&studio())
}

fn build_box() -> RuntimeId {
    RuntimeId::parse(BUILD_BOX_RUNTIME).unwrap()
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
    let (workspace, runtime) = asked.last().expect("a shell was built");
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
    .unwrap();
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
    .unwrap();
    cx.run_until_parked();
    frame(cx, window);
}

fn shown(cx: &mut TestAppContext, root: &Entity<AppRoot>) -> String {
    root.read_with(cx, |root, _| root.shown_runtime().to_string())
}

/// Writes Studio's `app-state.json` as `file` says it, in its folder.
fn write_studio_state(home: &Path, file: &Value) -> std::path::PathBuf {
    let folder = workspace_folder(home, &studio());
    fs::create_dir_all(&folder).unwrap();
    let path = folder.join("app-state.json");
    fs::write(&path, serde_json::to_vec(file).unwrap()).unwrap();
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
    WorkspaceId::parse(LAB).unwrap()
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
    // Studio is open at Laptop, its first runtime.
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
    assert_eq!(asks, link, "the held link asks nothing while the run is under way");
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
