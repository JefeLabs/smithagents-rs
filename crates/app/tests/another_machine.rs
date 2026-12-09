//! The start page's operations on another machine: "Check the machine" from
//! the New form and from a runtime's row, the page's panel, one operation
//! at a time, and Upgrade…, Restart daemon… and Reinstall daemon… from a
//! runtime's row: each asked first, run as steps shown in the panel, with
//! the open Workspace's link held off for the whole run. Headless (`#[gpui_kit::test]`): no real window, no
//! daemon, no `ssh`. Every machine is a scripted `Remote`
//! (`ScriptedRemote`), which records what it is asked; the root runs its
//! operations on its own runner, whose results each test waits for with
//! `until`. Every test passes a scratch app home; none touches the real one.
//!
//! Studio's runtime is "build box" at dev@build.example, ~/.smithagents:
//! the Workspace and its runtime have different names, so a sentence that
//! names the wrong one fails.
//!
//! Kit names are imported one by one: with `test-support` on, a glob import
//! would bring in GPUI's `test` attribute and shadow the built-in `#[test]`.

mod common;

use std::cell::{Cell, RefCell};
use std::fs;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use common::page::{
    banner_text, choose_in_menu, click, current_shell, dialog_open, disabled, drawn, fill,
    has_focus, label, menu_lines, name, open_id, open_runtime_menu, open_with, press, shell_state,
    until,
};
use common::remote::{check_report, scripted_config, Asked, ScriptedRemote};
use common::root::{
    daemons_with_bundle, linked_shells, offline_shells, offline_shells_asked, open_root_told,
    recording_engine, scripted_remote,
};
use common::ui::allow_link_threads;
use gpui_kit::base::Root;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AppContext as _, Entity, Role, TestAppContext, WindowHandle};
use serde_json::{json, Value};
use smithagents_app::app_lock::LockState;
use smithagents_app::app_root::AppRoot;
use smithagents_app::app_root::AppRootOptions;
use smithagents_app::app_root::ShellFactory;
use smithagents_app::check_vm::{CheckTarget, EDIT_ON_OPEN_TEXT, ONE_OPERATION_TEXT};
use smithagents_app::install_vm::{
    steps_vm, StepsContext, NOT_FOLLOWED_TEXT, RUNS_ELSEWHERE_TEXT, UNLOCKED_TEXT,
};
use smithagents_app::link::{LinkErrorKind, LinkFailure};
use smithagents_app::model::{Action, Connection, ShellModel};
use smithagents_app::shell::ShellOptions;
use smithagents_app::views::banner::BANNER_HINT_ID;
use smithagents_app::views::status_bar::STATUS_MESSAGE_ID;
use smithagents_app::views::workspaces::{
    check_line_id, runtime_menu_id, ADDRESS_INPUT_ID, CANCEL_FORM_ID, CHECK_AGAIN_ID,
    CHECK_BUTTON_ID, CHECK_ID, CHECK_RUNNING_ID, CHECK_TITLE_ID, CREATE_ID, DESTINATION_ERROR_ID,
    DESTINATION_INPUT_ID, FORM_BUSY_ID, HOME_INPUT_ID, NAME_INPUT_ID, NEW_WORKSPACE_ID,
    PANEL_CLOSE_ID, RUNTIME_NAME_INPUT_ID, WHERE_SSH_ID,
};
use smithagents_app::views::workspaces::{
    log_line_id, LOG_CAPTION_ID, LOG_ERROR_ID, LOG_ID, LOG_NOTE_ID, LOG_READING_ID, LOG_TITLE_ID,
    STEPS_LOG_ID,
};
use smithagents_app::views::workspaces::{
    step_row_id, workspace_choice_id, workspace_open_id, CARD_ID, DAEMON_QUESTION_CANCEL_ID,
    DAEMON_QUESTION_CONFIRM_ID, DAEMON_QUESTION_TEXT_ID, DAEMON_QUESTION_TITLE_ID, STEPS_ENDING_ID,
    STEPS_ID, STEPS_NOTE_ID, STEPS_TITLE_ID, STEPS_WARNINGS_ID, TRY_AGAIN_ID,
};
use smithagents_app::views::workspaces::{
    PageEvent, CANCEL_COPY_ID, CONNECTION_FORWARD_ID, NAME_ERROR_ID, OPERATION_ERROR_ID, PAGE_ID,
    WHERE_LOCAL_ID,
};
use smithagents_app::workspace_vm::{remote_failure_text, DESTINATION_INVALID, LAST_RUNTIME_TEXT};
use smithagents_app::workspaces::{Place, RuntimeId, SshRuntime, WorkspaceId, WORKSPACES_FILE};
use smithagents_client::remote::{
    Asked as RunAsked, BinFolder, BinOthers, DaemonFound, DaemonLog, Destination, InstallEvent,
    InstallKind, MachineCheck, PathInUse, RemoteError, Step, StepNote, Tool, ToolFound, Tools,
    Unanswered,
};
use smithagents_core::daemon::{DaemonInfo, DaemonToken, DaemonVersion};
use smithagents_test_support::machine_check;

/// Studio's id in the lists these tests write.
const STUDIO: &str = "7c0e6c1e-6f0b-4c53-9d0b-1f6f0f5e2a11";

fn studio() -> WorkspaceId {
    WorkspaceId::parse(STUDIO).unwrap()
}

/// Studio's runtime, as the file has it: its id is Studio's.
fn studio_runtime() -> RuntimeId {
    RuntimeId::of_workspace(&studio())
}

/// Studio's runtime's values as the root's list holds them now.
fn studio_place(cx: &mut TestAppContext, root: &Entity<AppRoot>) -> SshRuntime {
    root.read_with(cx, |root, _| {
        let runtime = root.list().get(&studio()).unwrap().runtimes()[0]
            .known()
            .unwrap()
            .clone();
        match runtime.place {
            Place::Ssh(ssh) => ssh,
            Place::ThisComputer => panic!("Studio's runtime is on another machine"),
        }
    })
}

/// Whether the last check of Studio's runtime found no daemon at its place
/// as it is now.
fn found_none(cx: &mut TestAppContext, root: &Entity<AppRoot>) -> bool {
    let now = studio_place(cx, root);
    root.read_with(cx, |root, _| root.found_no_daemon(&studio_runtime(), &now))
}

/// Gives Studio's runtime the destination `destination`, as its Edit form
/// would (Studio is not open).
fn move_studio_to(cx: &mut TestAppContext, root: &Entity<AppRoot>, destination: &str) {
    let mut ssh = studio_place(cx, root);
    ssh.destination = Destination::parse(destination).unwrap();
    root.update(cx, |root, cx| {
        root.edit_runtime(
            &studio(),
            &studio_runtime(),
            Some("build box".into()),
            Place::Ssh(ssh),
            cx,
        )
    })
    .unwrap();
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

/// The menu of the only runtime of Studio, on another machine, while
/// nothing runs: its `Remove…` is disabled under the line that says why.
const MENU: [&str; 8] = [
    LAST_RUNTIME_TEXT,
    "Edit…",
    "Remove…",
    "Check the machine",
    "Upgrade…",
    "Restart daemon…",
    "Reinstall daemon…",
    "Show daemon log",
];

/// That menu while an operation runs: the line that says why its items are
/// disabled, above them.
fn busy_menu() -> Vec<&'static str> {
    let mut lines = MENU[..3].to_vec();
    lines.push(ONE_OPERATION_TEXT);
    lines.extend(&MENU[3..]);
    lines
}

/// What SSH says first, which a check line quotes.
const FIRST_LINE: &str = "Fine: dev@build.example answers over SSH: its host key is known on \
                          this computer, and your key is accepted without a prompt.";

/// local, then Studio, whose runtime is "build box" on dev@build.example;
/// `last_opened` as given.
fn studio_list(last_opened: Value) -> Value {
    json!({"version": 1, "last_opened": last_opened,
        "workspaces": [
            {"id": "local", "name": "Local", "runtime": {"kind": "local"}},
            {"id": STUDIO, "name": "Studio", "runtime": {
                "kind": "ssh", "name": "build box", "destination": "dev@build.example",
                "port": null, "home": "~/.smithagents", "data_path": "auto",
                "https_port": 7443, "https_listen": "0.0.0.0", "https_address": null}}]})
}

/// A scripted machine whose checks answer `answer`.
fn machine(answer: Result<MachineCheck, RemoteError>) -> Arc<ScriptedRemote> {
    let scripted = ScriptedRemote::new(scripted_config(None, None));
    scripted.answer_machine_checks(vec![answer]);
    scripted
}

/// The root on `home` over `list`, reaching every machine through
/// `scripted`, with offline shells; the page shown.
fn open(
    cx: &mut TestAppContext,
    home: &Path,
    list: Value,
    scripted: &Arc<ScriptedRemote>,
) -> (WindowHandle<Root>, Entity<AppRoot>) {
    allow_link_threads(cx);
    let (remote, _) = scripted_remote(home, scripted.clone());
    let (shells, _) = offline_shells(home, |_| vec![]);
    let (window, root) = open_with(cx, home, list, remote, shells, false);
    press(cx, window, "cmd-shift-o");
    (window, root)
}

/// The New form, on another machine.
fn new_ssh_form(cx: &mut TestAppContext, window: WindowHandle<Root>) {
    click(cx, window, NEW_WORKSPACE_ID);
    click(cx, window, WHERE_SSH_ID);
}

/// Every line drawn of the one check shown, by section, each as its name
/// says it, on a fresh frame.
fn line_names(cx: &mut TestAppContext, window: WindowHandle<Root>) -> Vec<String> {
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
    .unwrap();
    names
}

/// Waits until the check shown has ended: its lines are drawn.
fn until_checked(cx: &mut TestAppContext, window: WindowHandle<Root>) {
    until(cx, "the check's lines", |cx| {
        drawn(cx, window, check_line_id(0, 0)) && !drawn(cx, window, CHECK_RUNNING_ID)
    });
}

/// Presses Tab until the element `id` has the focus, at most 30 times.
fn tab_to(cx: &mut TestAppContext, window: WindowHandle<Root>, id: impl Into<gpui_kit::ElementId>) {
    let id = id.into();
    for _ in 0..30 {
        if has_focus(cx, window, id.clone()) {
            return;
        }
        press(cx, window, "tab");
    }
    panic!("Tab never reached {id:?}");
}

#[gpui_kit::test]
fn the_new_form_checks_the_machine_only_when_asked(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    let scripted = machine(Ok(machine_check(DaemonFound::Missing, None)));
    let (window, root) = open(cx, &home, studio_list(Value::Null), &scripted);
    let written = fs::read(home.join(WORKSPACES_FILE)).unwrap();
    new_ssh_form(cx, window);

    // Typing asks nothing.
    fill(cx, window, DESTINATION_INPUT_ID, "-x");
    assert!(scripted.asked().is_empty());
    // A destination refused: its refusal under its field, nothing asked.
    click(cx, window, CHECK_BUTTON_ID);
    assert_eq!(label(cx, window, DESTINATION_ERROR_ID), DESTINATION_INVALID);
    assert!(!drawn(cx, window, CHECK_ID));
    assert!(scripted.asked().is_empty());

    // The Workspace's name is not the machine's: none is needed.
    fill(cx, window, DESTINATION_INPUT_ID, "dev@build.example");
    assert_eq!(
        name(cx, window, CHECK_BUTTON_ID),
        "Check the machine of dev@build.example"
    );
    click(cx, window, CHECK_BUTTON_ID);
    until_checked(cx, window);
    assert_eq!(scripted.asked(), [Asked::CheckMachine]);
    assert_eq!(name(cx, window, check_line_id(0, 0)), FIRST_LINE);
    // Under the fields, above the buttons.
    let top = |cx: &mut TestAppContext, id: &'static str| {
        let mut top = gpui_kit::px(0.);
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            top = window.find(id).bounds().origin.y;
        })
        .unwrap();
        top
    };
    assert!(top(cx, HOME_INPUT_ID) < top(cx, CHECK_ID));
    assert!(top(cx, CHECK_ID) < top(cx, CREATE_ID));

    // Nothing was saved or made.
    assert_eq!(fs::read(home.join(WORKSPACES_FILE)).unwrap(), written);
    assert!(!home.join("app-workspaces").exists());
    assert_eq!(open_id(cx, &root), WorkspaceId::local());
    assert_eq!(
        root.read_with(cx, |root, _| root.list().workspaces().len()),
        2
    );

    // A field changed: the list is gone, and nothing more is asked.
    fill(cx, window, HOME_INPUT_ID, "~/other");
    assert!(!drawn(cx, window, CHECK_ID));
    cx.run_until_parked();
    assert_eq!(scripted.asked(), [Asked::CheckMachine]);
}

#[gpui_kit::test]
fn a_runtimes_row_checks_its_machine_and_create_is_never_stopped(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    let scripted = machine(Ok(machine_check(DaemonFound::Missing, None)));
    // Studio is open: its runtime's row checks it too.
    let (window, root) = open(cx, &home, studio_list(json!(STUDIO)), &scripted);
    assert_eq!(open_id(cx, &root), studio());

    // Studio's runtime menu begins with these (later tasks add items after them).
    open_runtime_menu(cx, window, &studio());
    assert!(menu_lines(cx, window).starts_with(&[
        LAST_RUNTIME_TEXT.to_owned(),
        "Edit…".to_owned(),
        "Remove…".to_owned(),
        "Check the machine".to_owned()
    ]));
    assert_eq!(menu_lines(cx, window), MENU);
    // A runtime on this computer has none of them; the built-in
    // Workspace's first has no Remove… either.
    press(cx, window, "escape");
    open_runtime_menu(cx, window, &WorkspaceId::local());
    assert_eq!(menu_lines(cx, window), ["Edit…"]);
    press(cx, window, "escape");

    open_runtime_menu(cx, window, &studio());
    choose_in_menu(cx, window, "Check the machine");
    assert_eq!(
        label(cx, window, CHECK_TITLE_ID),
        "Check the machine: build box"
    );
    until_checked(cx, window);
    assert_eq!(scripted.asked(), [Asked::CheckMachine]);
    let lines = line_names(cx, window);
    assert_eq!(lines[0], FIRST_LINE);
    assert!(
        lines.contains(&"Fine: Linux x86_64. This app has a daemon for it.".to_owned()),
        "{lines:?}"
    );
    assert!(found_none(cx, &root));

    // What the list says was computed as the check ended: the bundles
    // going from this computer changes no line drawn after.
    fs::remove_dir_all(home.join("daemons")).unwrap();
    for _ in 0..3 {
        cx.executor().advance_clock(Duration::from_secs(1));
        cx.run_until_parked();
        assert_eq!(line_names(cx, window), lines);
    }

    // Close takes it away.
    click(cx, window, PANEL_CLOSE_ID);
    assert!(!drawn(cx, window, CHECK_TITLE_ID));
    assert!(!drawn(cx, window, CHECK_ID));

    // The New form's check says a Blocker (no tar): Create still saves the
    // Workspace, and asks nothing more.
    let mut no_tar = machine_check(DaemonFound::Missing, None);
    no_tar.machine.tar = false;
    scripted.answer_machine_checks(vec![Ok(no_tar)]);
    new_ssh_form(cx, window);
    fill(cx, window, NAME_INPUT_ID, "Lab");
    fill(cx, window, DESTINATION_INPUT_ID, "dev@build.example");
    // Studio's runtime has that machine and its default folder: another
    // folder, since a daemon belongs to one Workspace.
    fill(cx, window, HOME_INPUT_ID, "~/second");
    click(cx, window, CHECK_BUTTON_ID);
    until_checked(cx, window);
    let blocker = format!(
        "Blocker: {}",
        remote_failure_text(
            "dev@build.example",
            "dev@build.example",
            &RemoteError::NoTar
        )
    );
    assert!(line_names(cx, window).contains(&blocker), "{blocker}");
    click(cx, window, CREATE_ID);
    let created = open_id(cx, &root);
    assert!(
        !created.is_local() && created != studio(),
        "created and opened"
    );
    let file: Value =
        serde_json::from_str(&fs::read_to_string(home.join(WORKSPACES_FILE)).unwrap()).unwrap();
    assert_eq!(file["workspaces"][2]["name"], "Lab");
    assert_eq!(scripted.asked(), [Asked::CheckMachine, Asked::CheckMachine]);
}

#[gpui_kit::test]
fn one_operation_runs_at_a_time_and_says_how_long(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    let scripted = machine(Ok(machine_check(DaemonFound::Missing, None)));
    let release = scripted.hold(Asked::CheckMachine);
    let (window, root) = open(cx, &home, studio_list(Value::Null), &scripted);

    // A row's Check the machine: the running line once SSH got through (the
    // hold comes after it), and the time passed on GPUI's clock.
    open_runtime_menu(cx, window, &studio());
    choose_in_menu(cx, window, "Check the machine");
    until(cx, "SSH got through", |cx| {
        drawn(cx, window, CHECK_RUNNING_ID)
            && label(cx, window, CHECK_RUNNING_ID) == "Check the machine · 0 s"
    });
    cx.executor().advance_clock(Duration::from_secs(3));
    cx.run_until_parked();
    assert_eq!(
        label(cx, window, CHECK_RUNNING_ID),
        "Check the machine · 3 s"
    );
    assert!(disabled(cx, window, CHECK_AGAIN_ID));
    assert!(
        !drawn(cx, window, PANEL_CLOSE_ID),
        "Close once it has ended"
    );

    // The form's button and the row's items are disabled, and say why.
    new_ssh_form(cx, window);
    fill(cx, window, DESTINATION_INPUT_ID, "dev@build.example");
    assert!(disabled(cx, window, CHECK_BUTTON_ID));
    assert_eq!(label(cx, window, FORM_BUSY_ID), ONE_OPERATION_TEXT);
    click(cx, window, CHECK_BUTTON_ID);
    open_runtime_menu(cx, window, &studio());
    assert_eq!(menu_lines(cx, window), busy_menu());
    choose_in_menu(cx, window, "Check the machine");
    assert!(
        drawn(cx, window, "popup-menu"),
        "a disabled item does nothing"
    );
    press(cx, window, "escape");

    // The root refuses a second one, and asks nothing.
    let target = CheckTarget::Listed {
        workspace: studio(),
        runtime: studio_runtime(),
    };
    let refused = cx
        .update_window(window.into(), |_, window, cx| {
            root.update(cx, |root, cx| root.run_check(target.clone(), window, cx))
        })
        .unwrap();
    assert_eq!(refused, Err(ONE_OPERATION_TEXT.into()));
    assert_eq!(scripted.times(Asked::CheckMachine), 1);

    // Let it end: the list shows; the items are enabled again.
    release();
    until_checked(cx, window);
    assert_eq!(scripted.times(Asked::CheckMachine), 1);
    assert!(!disabled(cx, window, CHECK_AGAIN_ID));
    assert!(drawn(cx, window, PANEL_CLOSE_ID));
    assert!(!disabled(cx, window, CHECK_BUTTON_ID));
    assert!(!drawn(cx, window, FORM_BUSY_ID));
    open_runtime_menu(cx, window, &studio());
    assert_eq!(menu_lines(cx, window), MENU);
}

#[gpui_kit::test]
fn a_check_goes_on_while_the_page_is_closed_and_one_that_fails_says_why(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    let scripted = machine(Ok(machine_check(DaemonFound::Missing, None)));
    let release = scripted.hold(Asked::CheckMachine);
    let (window, root) = open(cx, &home, studio_list(Value::Null), &scripted);
    open_runtime_menu(cx, window, &studio());
    choose_in_menu(cx, window, "Check the machine");
    until(cx, "SSH got through", |cx| {
        drawn(cx, window, CHECK_RUNNING_ID)
            && label(cx, window, CHECK_RUNNING_ID) == "Check the machine · 0 s"
    });

    // The page is closed while it runs: the check goes on, its ending frees
    // the page, and the page shows it when it is shown again.
    press(cx, window, "escape");
    assert!(!root.read_with(cx, |root, _| root.page_shown()));
    release();
    until(cx, "the check ended", |cx| found_none(cx, &root));
    press(cx, window, "cmd-shift-o");
    assert!(drawn(cx, window, PANEL_CLOSE_ID));
    assert_eq!(name(cx, window, check_line_id(0, 0)), FIRST_LINE);
    assert!(!disabled(cx, window, CHECK_AGAIN_ID));

    // Check again, and SSH fails: the panel says why, nothing else is said,
    // the page is free again, and the record of no daemon goes.
    let failure = RemoteError::SshFailed {
        last_line: "dev@build.example: Permission denied (publickey).".into(),
    };
    scripted.answer_machine_checks(vec![Err(failure.clone())]);
    click(cx, window, CHECK_AGAIN_ID);
    until_checked(cx, window);
    assert_eq!(
        line_names(cx, window),
        [
            format!(
                "Blocker: {}",
                remote_failure_text("build box", "dev@build.example", &failure)
            ),
            "Fine: Nothing else could be checked until SSH gets through.".to_owned(),
        ]
    );
    assert_eq!(scripted.asked(), [Asked::CheckMachine, Asked::CheckMachine]);
    assert!(!disabled(cx, window, CHECK_AGAIN_ID));
    assert!(drawn(cx, window, PANEL_CLOSE_ID));
    assert!(!found_none(cx, &root));
    open_runtime_menu(cx, window, &studio());
    assert_eq!(menu_lines(cx, window), MENU);
}

/// A work that ends without an answer (here the scripted machine has none
/// to give, so the work panics on the runner's thread, as the runner going
/// first would end it): one Warning line says so where the check shows, and
/// the page is free.
#[gpui_kit::test]
fn a_check_that_ends_without_an_answer_says_so(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    let scripted = ScriptedRemote::new(scripted_config(None, None));
    let (window, root) = open(cx, &home, studio_list(Value::Null), &scripted);

    open_runtime_menu(cx, window, &studio());
    choose_in_menu(cx, window, "Check the machine");
    until_checked(cx, window);
    assert_eq!(scripted.asked(), [Asked::CheckMachine]);
    assert_eq!(
        line_names(cx, window),
        ["Warning: The check of build box ended without an answer. Nothing was changed there."]
    );
    assert_eq!(
        label(cx, window, CHECK_TITLE_ID),
        "Check the machine: build box"
    );
    assert!(!disabled(cx, window, CHECK_AGAIN_ID));
    assert!(drawn(cx, window, PANEL_CLOSE_ID));
    assert!(!found_none(cx, &root));
    open_runtime_menu(cx, window, &studio());
    assert_eq!(menu_lines(cx, window), MENU);
    press(cx, window, "escape");
    click(cx, window, PANEL_CLOSE_ID);

    new_ssh_form(cx, window);
    fill(cx, window, DESTINATION_INPUT_ID, "dev@build.example");
    click(cx, window, CHECK_BUTTON_ID);
    until_checked(cx, window);
    assert_eq!(
        line_names(cx, window),
        [
            "Warning: The check of dev@build.example ended without an answer. Nothing was changed \
          there."
        ]
    );
    assert!(!disabled(cx, window, CHECK_BUTTON_ID));
    assert!(!drawn(cx, window, FORM_BUSY_ID));
    assert_eq!(scripted.asked(), [Asked::CheckMachine, Asked::CheckMachine]);
}

#[gpui_kit::test]
fn the_record_of_no_daemon_is_of_a_place_where_none_runs(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    // A daemon runs there beside a missing program file: a daemon is there.
    let scripted = machine(Ok(machine_check(
        DaemonFound::Missing,
        Some(a_daemon_running()),
    )));
    let (window, root) = open(cx, &home, studio_list(Value::Null), &scripted);
    open_runtime_menu(cx, window, &studio());
    choose_in_menu(cx, window, "Check the machine");
    until_checked(cx, window);
    assert!(!found_none(cx, &root));

    // No program file and nothing running: none there, at that place.
    scripted.answer_machine_checks(vec![Ok(machine_check(DaemonFound::Missing, None))]);
    click(cx, window, CHECK_AGAIN_ID);
    until_checked(cx, window);
    assert!(found_none(cx, &root));
    let checked = studio_place(cx, &root);

    // The runtime edited to another machine: that one was never checked.
    move_studio_to(cx, &root, "dev@other.example");
    assert!(!found_none(cx, &root));
    assert!(root.read_with(cx, |root, _| root
        .found_no_daemon(&studio_runtime(), &checked)));

    // Edited while its check runs: the record is of the place checked, the
    // one before the edit.
    let release = scripted.hold(Asked::CheckMachine);
    click(cx, window, CHECK_AGAIN_ID);
    until(cx, "the check runs", |cx| {
        scripted.times(Asked::CheckMachine) == 3 && drawn(cx, window, CHECK_RUNNING_ID)
    });
    let in_flight = studio_place(cx, &root);
    move_studio_to(cx, &root, "dev@third.example");
    release();
    until_checked(cx, window);
    assert!(!found_none(cx, &root));
    assert!(root.read_with(cx, |root, _| root
        .found_no_daemon(&studio_runtime(), &in_flight)));
    assert_eq!(scripted.asked(), [Asked::CheckMachine; 3]);
}

#[gpui_kit::test]
fn the_time_passed_is_drawn_each_second_from_the_start(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    // SSH fails, after a hold: `connected` is never told.
    let failure = RemoteError::SshTimedOut;
    let scripted = machine(Err(failure));
    let release = scripted.hold(Asked::CheckMachine);
    let (window, root) = open(cx, &home, studio_list(Value::Null), &scripted);
    open_runtime_menu(cx, window, &studio());
    choose_in_menu(cx, window, "Check the machine");
    until(cx, "the check runs", |_| {
        scripted.times(Asked::CheckMachine) == 1
    });
    assert_eq!(
        label(cx, window, CHECK_RUNNING_ID),
        "Connect over SSH · 0 s"
    );

    // Each second of GPUI's clock notifies the page, with no frame drawn
    // by the test.
    let page = root.read_with(cx, |root, _| root.page().clone());
    let notified = Rc::new(Cell::new(0));
    let count = notified.clone();
    let _watch = cx.update(|cx| cx.observe(&page, move |_, _| count.set(count.get() + 1)));
    for second in 1..=3 {
        let before = notified.get();
        cx.executor().advance_clock(Duration::from_secs(1));
        cx.run_until_parked();
        assert!(
            notified.get() > before,
            "the page was notified at {second} s"
        );
    }
    assert_eq!(
        label(cx, window, CHECK_RUNNING_ID),
        "Connect over SSH · 3 s"
    );

    // Once it has ended, the clock notifies nothing.
    release();
    until_checked(cx, window);
    let after = notified.get();
    cx.executor().advance_clock(Duration::from_secs(5));
    cx.run_until_parked();
    assert_eq!(notified.get(), after);
    assert_eq!(scripted.asked(), [Asked::CheckMachine]);
}

#[gpui_kit::test]
fn the_forms_button_and_list_follow_its_fields(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    let scripted = machine(Ok(machine_check(DaemonFound::Missing, None)));
    let (window, _root) = open(cx, &home, studio_list(Value::Null), &scripted);

    // On this computer, no button; with the SSH fields blank, its name is
    // the label alone.
    click(cx, window, NEW_WORKSPACE_ID);
    assert!(!drawn(cx, window, CHECK_BUTTON_ID));
    click(cx, window, WHERE_SSH_ID);
    assert_eq!(name(cx, window, CHECK_BUTTON_ID), "Check the machine");

    // A Create refused leaves a refusal under the Workspace's name; a
    // check refused gives the focus to the runtime's field it refused.
    click(cx, window, CREATE_ID);
    assert!(drawn(cx, window, NAME_ERROR_ID));
    fill(cx, window, DESTINATION_INPUT_ID, "-x");
    click(cx, window, NAME_INPUT_ID);
    click(cx, window, CHECK_BUTTON_ID);
    assert_eq!(label(cx, window, DESTINATION_ERROR_ID), DESTINATION_INVALID);
    assert!(has_focus(cx, window, DESTINATION_INPUT_ID));
    assert!(scripted.asked().is_empty());

    // A change of the connection takes the list away.
    fill(cx, window, DESTINATION_INPUT_ID, "dev@build.example");
    click(cx, window, CHECK_BUTTON_ID);
    until_checked(cx, window);
    click(cx, window, CONNECTION_FORWARD_ID);
    assert!(!drawn(cx, window, CHECK_ID));

    // And so does a change of where the runtime is: on this computer the
    // button goes too, and back on another machine the list stays gone.
    click(cx, window, CHECK_BUTTON_ID);
    until(cx, "the second check", |cx| {
        scripted.times(Asked::CheckMachine) == 2
            && drawn(cx, window, check_line_id(0, 0))
            && !drawn(cx, window, CHECK_RUNNING_ID)
    });
    click(cx, window, WHERE_LOCAL_ID);
    assert!(!drawn(cx, window, CHECK_BUTTON_ID));
    assert!(!drawn(cx, window, CHECK_ID));
    click(cx, window, WHERE_SSH_ID);
    assert!(drawn(cx, window, CHECK_BUTTON_ID));
    assert!(!drawn(cx, window, CHECK_ID));
    assert_eq!(scripted.asked(), [Asked::CheckMachine, Asked::CheckMachine]);
}

#[gpui_kit::test]
fn a_check_refused_is_said_above_the_cards_until_the_one_under_way_ends(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    let scripted = machine(Ok(machine_check(DaemonFound::Missing, None)));
    let release = scripted.hold(Asked::CheckMachine);
    let (window, root) = open(cx, &home, studio_list(Value::Null), &scripted);
    open_runtime_menu(cx, window, &studio());
    choose_in_menu(cx, window, "Check the machine");
    until(cx, "the check runs", |_| {
        scripted.times(Asked::CheckMachine) == 1
    });

    // A second check from the page, as a menu left open over it would ask.
    let page = root.read_with(cx, |root, _| root.page().clone());
    page.update(cx, |_, cx| {
        cx.emit(PageEvent::Check(CheckTarget::Listed {
            workspace: studio(),
            runtime: studio_runtime(),
        }))
    });
    cx.run_until_parked();
    assert_eq!(label(cx, window, OPERATION_ERROR_ID), ONE_OPERATION_TEXT);
    assert_eq!(scripted.times(Asked::CheckMachine), 1);

    // It goes when the check under way ends: it is no longer true.
    release();
    until_checked(cx, window);
    assert!(!drawn(cx, window, OPERATION_ERROR_ID));
    assert_eq!(scripted.asked(), [Asked::CheckMachine]);
}

#[gpui_kit::test]
fn whether_the_runtime_is_the_open_workspaces_is_read_when_the_check_ends(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    let mut not_writable = machine_check(DaemonFound::Missing, None);
    not_writable.machine.writable = Some(false);
    let scripted = machine(Ok(not_writable));
    let release = scripted.hold(Asked::CheckMachine);
    // local is open as the check begins.
    let (window, root) = open(cx, &home, studio_list(Value::Null), &scripted);
    open_runtime_menu(cx, window, &studio());
    choose_in_menu(cx, window, "Check the machine");
    until(cx, "the check runs", |_| {
        scripted.times(Asked::CheckMachine) == 1
    });

    // Studio opens while it runs: its runtime is the open Workspace's as
    // the check ends, so the sentence that says "with Edit…" gains its
    // clause.
    cx.update_window(window.into(), |_, window, cx| {
        root.update(cx, |root, cx| root.open_workspace(&studio(), window, cx))
    })
    .unwrap();
    assert_eq!(open_id(cx, &root), studio());
    release();
    until_checked(cx, window);
    let line = format!(
        "Blocker: {}{EDIT_ON_OPEN_TEXT}",
        remote_failure_text("build box", "dev@build.example", &RemoteError::NotWritable)
    );
    let lines = line_names(cx, window);
    assert!(lines.contains(&line), "{line} in {lines:?}");
    assert_eq!(scripted.asked(), [Asked::CheckMachine]);
}

#[gpui_kit::test]
fn a_folder_that_is_not_smithagents_own_is_said_before_create(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    let mut not_ours = machine_check(DaemonFound::Missing, None);
    not_ours.machine.bin = Some(BinFolder::NotOurs);
    let scripted = machine(Ok(not_ours));
    let (window, _root) = open(cx, &home, studio_list(Value::Null), &scripted);
    new_ssh_form(cx, window);
    fill(cx, window, NAME_INPUT_ID, "Lab");
    fill(cx, window, RUNTIME_NAME_INPUT_ID, "build box");
    fill(cx, window, DESTINATION_INPUT_ID, "dev@build.example");
    assert_eq!(
        name(cx, window, CHECK_BUTTON_ID),
        "Check the machine of build box"
    );
    click(cx, window, CHECK_BUTTON_ID);
    until_checked(cx, window);
    let blocker = "Blocker: The daemon's folder on build box has a bin folder that is not \
                   SmithAgents' own, so the daemon cannot be put there. Choose another folder \
                   with Edit….";
    let lines = line_names(cx, window);
    assert!(lines.contains(&blocker.to_owned()), "{lines:?}");
    assert_eq!(scripted.asked(), [Asked::CheckMachine]);
}

#[gpui_kit::test]
fn the_check_is_reached_and_read_by_the_keyboard(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    let scripted = machine(Ok(machine_check(DaemonFound::Missing, None)));
    let (window, _root) = open(cx, &home, studio_list(Value::Null), &scripted);
    new_ssh_form(cx, window);
    fill(cx, window, DESTINATION_INPUT_ID, "dev@build.example");
    click(cx, window, ADDRESS_INPUT_ID);

    // Tab from the address field: Cancel, Check the machine, Create
    // Workspace; and back.
    for id in [CANCEL_FORM_ID, CHECK_BUTTON_ID, CREATE_ID] {
        press(cx, window, "tab");
        assert!(has_focus(cx, window, id), "Tab to {id}");
    }
    for id in [CHECK_BUTTON_ID, CANCEL_FORM_ID] {
        press(cx, window, "shift-tab");
        assert!(has_focus(cx, window, id), "Shift-Tab to {id}");
    }
    press(cx, window, "tab");
    assert!(has_focus(cx, window, CHECK_BUTTON_ID));
    assert_eq!(
        name(cx, window, CHECK_BUTTON_ID),
        "Check the machine of dev@build.example"
    );

    // Enter on the button runs it; each line says its weight in words; the
    // button keeps the focus when the list takes the running line's place.
    press(cx, window, "enter");
    until_checked(cx, window);
    assert_eq!(scripted.asked(), [Asked::CheckMachine]);
    let lines = line_names(cx, window);
    assert!(lines.len() > 5, "{lines:?}");
    for line in &lines {
        assert!(
            ["Fine: ", "Warning: ", "Blocker: "]
                .iter()
                .any(|weight| line.starts_with(weight)),
            "{line}"
        );
    }
    assert!(has_focus(cx, window, CHECK_BUTTON_ID));
    // Each section's title is a heading, which a screen reader's heading
    // keys reach.
    let mut headings = Vec::new();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        headings = window
            .within(CHECK_ID)
            .find_all_by_role(Role::Heading)
            .into_iter()
            .map(|heading| heading.label().unwrap_or_default().to_owned())
            .collect();
    })
    .unwrap();
    assert_eq!(
        headings,
        ["SSH", "The machine", "Tools", "SmithAgents there"]
    );
    click(cx, window, CANCEL_FORM_ID);

    // The runtime's menu: Enter on its button, Down to "Check the machine",
    // Enter: the panel, which takes the focus.
    tab_to(
        cx,
        window,
        runtime_menu_id(&studio(), &studio().to_string()),
    );
    press(cx, window, "enter");
    assert!(drawn(cx, window, "popup-menu"));
    let selected = |cx: &mut TestAppContext| {
        let mut chosen = false;
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            chosen = window
                .within("popup-menu")
                .find_by_label("Check the machine")
                .selected()
                == Some(true);
        })
        .unwrap();
        chosen
    };
    for _ in 0..3 {
        if selected(cx) {
            break;
        }
        press(cx, window, "down");
    }
    assert!(selected(cx), "Down reaches Check the machine");
    press(cx, window, "enter");
    assert_eq!(
        name(cx, window, CHECK_TITLE_ID),
        "Check the machine: build box"
    );
    until(cx, "the panel's check ended", |cx| {
        drawn(cx, window, PANEL_CLOSE_ID)
    });
    assert_eq!(scripted.asked(), [Asked::CheckMachine, Asked::CheckMachine]);

    // Tab reaches Check again, then Close, each named.
    press(cx, window, "tab");
    assert!(has_focus(cx, window, CHECK_AGAIN_ID));
    assert_eq!(
        name(cx, window, CHECK_AGAIN_ID),
        "Check the machine of build box again"
    );
    press(cx, window, "tab");
    assert!(has_focus(cx, window, PANEL_CLOSE_ID));
    assert_eq!(
        name(cx, window, PANEL_CLOSE_ID),
        "Close: Check the machine: build box"
    );

    // Check again from the keyboard: it keeps the focus while it runs and
    // after the list is back.
    press(cx, window, "shift-tab");
    assert!(has_focus(cx, window, CHECK_AGAIN_ID));
    press(cx, window, "enter");
    until(cx, "the third check ended", |cx| {
        scripted.times(Asked::CheckMachine) == 3 && drawn(cx, window, PANEL_CLOSE_ID)
    });
    assert!(has_focus(cx, window, CHECK_AGAIN_ID));
}

// ---- Upgrade…, Restart daemon… and Reinstall daemon… -------------------------

/// Lab's and Far's ids in the lists these tests write.
const LAB: &str = "2b1d7f0a-93c4-4d0e-8a51-6c2e9d0b7a22";
const FAR: &str = "9e4a1c57-0d2b-4f6a-b3c8-5a7d1e2f3b33";

fn lab() -> WorkspaceId {
    WorkspaceId::parse(LAB).unwrap()
}

fn far() -> WorkspaceId {
    WorkspaceId::parse(FAR).unwrap()
}

/// local, Studio ("build box" at dev@build.example, ~/.smithagents), Lab
/// ("spare box", the same machine and folder typed another way: the host in
/// another case with a dot after it, the SSH port 22, a `/` after the
/// folder) and Far ("far box", another machine); `last_opened` as given.
fn machines_list(last_opened: Value) -> Value {
    let mut list = studio_list(last_opened);
    let ssh = |id: &str, name: &str, runtime: &str, destination: &str, port: Value, home: &str| {
        json!({"id": id, "name": name, "runtime": {
            "kind": "ssh", "name": runtime, "destination": destination,
            "port": port, "home": home, "data_path": "auto",
            "https_port": 7443, "https_listen": "0.0.0.0", "https_address": null}})
    };
    let workspaces = list["workspaces"].as_array_mut().unwrap();
    workspaces.push(ssh(
        LAB,
        "Lab",
        "spare box",
        "dev@Build.example.",
        json!(22),
        "~/.smithagents/",
    ));
    workspaces.push(ssh(
        FAR,
        "Far",
        "far box",
        "dev@far.example",
        Value::Null,
        "~/.smithagents",
    ));
    list
}

fn this() -> DaemonVersion {
    DaemonVersion::this_build()
}

fn older() -> DaemonVersion {
    DaemonVersion {
        protocol: this().protocol - 1,
        ..this()
    }
}

fn newer() -> DaemonVersion {
    DaemonVersion {
        protocol: this().protocol + 1,
        ..this()
    }
}

/// What every question of these runtimes ends its own text with (HTTPS on
/// port 7443, every address).
const LISTENS: &str = " The daemon listens on port 7443 on every address there and keeps running \
                       after this app quits.";
/// Install's text for Studio's runtime.
const INSTALL: &str = "SmithAgents puts its daemon in ~/.smithagents on dev@build.example, unless \
                       this app's is there already, and starts it there.";
const RUNS_NOW: &str = "A SmithAgents daemon is running on build box now.";
const NO_ANSWER: &str = "The daemon on build box did not answer, so its version is not known.";
const NOTHING_CHANGED: &str = "Nothing was changed on build box.";
const MACHINE: &str = "Check the machine: done, Linux x86_64 · git 2.43.0 · Claude Code 2.1.332";

/// Upgrade's and Reinstall's text where a daemon may run on `name`.
fn replaced(name: &str) -> String {
    format!(
        "The daemon there stops while it is replaced. Agents working on {name} are cut off \
         mid-turn and show as dead until they get their next message."
    )
}

/// Restart's text.
fn restarted(name: &str) -> String {
    format!(
        "The daemon there stops and starts again. Agents working on {name} are cut off mid-turn \
         and show as dead until they get their next message."
    )
}

/// What a question ends with when its run holds the link of the open
/// Workspace `workspace`.
fn tabs_close(workspace: &str) -> String {
    format!(
        " This window's chat tabs of {workspace} close, and this app connects to the daemon \
         there again when the steps end."
    )
}

/// The runtime id of Workspace `id`'s runtime, as the file has it.
fn runtime_of(id: &WorkspaceId) -> RuntimeId {
    RuntimeId::of_workspace(id)
}

/// Chooses `item` in the menu of Workspace `id`'s runtime.
fn choose(cx: &mut TestAppContext, window: WindowHandle<Root>, id: &WorkspaceId, item: &str) {
    open_runtime_menu(cx, window, id);
    choose_in_menu(cx, window, item);
}

/// The question shown: its title and its text.
fn question(cx: &mut TestAppContext, window: WindowHandle<Root>) -> (String, String) {
    assert!(dialog_open(cx, window), "a question is asked");
    (
        label(cx, window, DAEMON_QUESTION_TITLE_ID),
        label(cx, window, DAEMON_QUESTION_TEXT_ID),
    )
}

/// The question's own button: the only way on.
fn confirm(cx: &mut TestAppContext, window: WindowHandle<Root>) {
    click(cx, window, DAEMON_QUESTION_CONFIRM_ID);
}

/// The question's Cancel.
fn cancel(cx: &mut TestAppContext, window: WindowHandle<Root>) {
    click(cx, window, DAEMON_QUESTION_CANCEL_ID);
    assert!(!dialog_open(cx, window));
}

/// Every row of the steps shown, each as its name says it, on a fresh frame.
fn row_names(cx: &mut TestAppContext, window: WindowHandle<Root>) -> Vec<String> {
    let mut names = Vec::new();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        for row in 0.. {
            let Some(found) = window.try_find(step_row_id(row)) else {
                break;
            };
            names.push(found.label().unwrap_or_default().to_owned());
        }
    })
    .unwrap();
    names
}

/// The warnings under the steps shown, each as its name says it.
fn warnings(cx: &mut TestAppContext, window: WindowHandle<Root>) -> Vec<String> {
    let mut lines = Vec::new();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        if window.try_find(STEPS_WARNINGS_ID).is_some() {
            lines = window
                .within(STEPS_WARNINGS_ID)
                .find_all_by_role(Role::ListItem)
                .into_iter()
                .map(|line| line.label().unwrap_or_default().to_owned())
                .collect();
        }
    })
    .unwrap();
    lines
}

/// Whether the steps shown have ended: their Close is drawn.
fn ended(cx: &mut TestAppContext, window: WindowHandle<Root>) -> bool {
    drawn(cx, window, STEPS_ID) && drawn(cx, window, PANEL_CLOSE_ID)
}

/// Waits until the scripted machine was asked `asked` things in all and the
/// steps shown have ended.
fn until_ended(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    scripted: &Arc<ScriptedRemote>,
    asked: usize,
) {
    until(cx, "the steps to end", |cx| {
        scripted.asked().len() == asked && ended(cx, window)
    });
}

/// `run_steps` for the runtime of Workspace `id`, as a question that said
/// the daemon stops would have it asked.
fn run_steps(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    root: &Entity<AppRoot>,
    id: &WorkspaceId,
    kind: InstallKind,
) -> Result<(), String> {
    let asked = RunAsked {
        unanswered: Unanswered::Refuse,
        nothing_runs: false,
    };
    cx.update_window(window.into(), |_, window, cx| {
        root.update(cx, |root, cx| {
            root.run_steps(id, &runtime_of(id), kind, asked, window, cx)
        })
    })
    .unwrap()
}

/// Says [`PageEvent::Ask`] for the runtime of Workspace `id`, as a menu
/// left open over the page would.
fn emit_ask(cx: &mut TestAppContext, root: &Entity<AppRoot>, id: &WorkspaceId, kind: InstallKind) {
    let page = root.read_with(cx, |root, _| root.page().clone());
    page.update(cx, |_, cx| {
        cx.emit(PageEvent::Ask {
            workspace: id.clone(),
            runtime: runtime_of(id),
            kind,
        })
    });
    cx.run_until_parked();
}

/// Opens Workspace `id` as the root does, the page staying shown.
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
}

#[gpui_kit::test]
fn restart_asks_first_and_cancel_is_the_default(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    let scripted = machine(Ok(machine_check(
        DaemonFound::Found(this()),
        Some(a_daemon_running()),
    )));
    scripted.answer_stops(vec![Ok(())]);
    scripted.answer_starts(vec![Ok(a_daemon_running())]);
    let (window, root) = open(cx, &home, machines_list(Value::Null), &scripted);

    // Lab's sibling Studio is not open: its runtime's menu has every item.
    open_runtime_menu(cx, window, &studio());
    assert_eq!(menu_lines(cx, window), MENU);
    choose_in_menu(cx, window, "Restart daemon…");
    assert_eq!(
        question(cx, window),
        (
            "Restart the daemon on build box?".to_owned(),
            format!("{}{LISTENS}", restarted("build box"))
        )
    );
    assert_eq!(name(cx, window, DAEMON_QUESTION_CONFIRM_ID), "Restart");
    assert!(has_focus(cx, window, DAEMON_QUESTION_CANCEL_ID));
    // Enter is Cancel: nothing is asked of the machine, and nothing shows.
    press(cx, window, "enter");
    assert!(!dialog_open(cx, window));
    assert_eq!(scripted.asked(), []);
    assert!(!drawn(cx, window, STEPS_ID));

    // Escape is Cancel too, and closes the question alone.
    choose(cx, window, &studio(), "Restart daemon…");
    press(cx, window, "escape");
    assert!(!dialog_open(cx, window));
    assert!(root.read_with(cx, |root, _| root.page_shown()));
    cx.run_until_parked();
    assert_eq!(scripted.asked(), []);

    // Its own button is the only way on.
    choose(cx, window, &studio(), "Restart daemon…");
    confirm(cx, window);
    assert_eq!(
        label(cx, window, STEPS_TITLE_ID),
        "Restarting the daemon on build box"
    );
    until_ended(cx, window, &scripted, 4);
    assert_eq!(
        scripted.asked(),
        [
            Asked::CheckMachine,
            Asked::AskRunning,
            Asked::Stop,
            Asked::Start
        ]
    );
    assert_eq!(
        row_names(cx, window),
        ["Connect over SSH: done", MACHINE, "Start the daemon: done"]
    );
    assert!(!drawn(cx, window, TRY_AGAIN_ID));
    assert!(!drawn(cx, window, STEPS_ENDING_ID));
    assert!(!dialog_open(cx, window));

    // Another runtime's question names that runtime, never its Workspace.
    choose(cx, window, &far(), "Restart daemon…");
    assert_eq!(
        question(cx, window),
        (
            "Restart the daemon on far box?".to_owned(),
            format!("{}{LISTENS}", restarted("far box"))
        )
    );
    cancel(cx, window);

    // On the open Workspace's runtime, the question says what happens to
    // this window.
    open_workspace(cx, window, &root, &studio());
    choose(cx, window, &studio(), "Restart daemon…");
    assert_eq!(
        question(cx, window).1,
        format!(
            "{}{LISTENS}{}",
            restarted("build box"),
            tabs_close("Studio")
        )
    );
    cancel(cx, window);
    cx.run_until_parked();
    assert_eq!(scripted.asked().len(), 4);
}

#[gpui_kit::test]
fn an_upgrade_runs_its_steps_and_says_what_each_did(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    let scripted = machine(Ok(machine_check(
        DaemonFound::Found(older()),
        Some(a_daemon_running()),
    )));
    scripted.answer_running(vec![Ok(older())]);
    scripted.answer_copies(vec![Ok(())]);
    scripted.answer_activates(vec![Ok(a_daemon_running())]);
    let release = scripted.hold(Asked::CheckMachine);
    let (window, root) = open(cx, &home, machines_list(Value::Null), &scripted);

    choose(cx, window, &studio(), "Upgrade…");
    assert_eq!(
        question(cx, window),
        (
            "Upgrade the daemon on build box?".to_owned(),
            format!("{}{LISTENS}", replaced("build box"))
        )
    );
    confirm(cx, window);
    assert_eq!(
        label(cx, window, STEPS_TITLE_ID),
        "Upgrading the daemon on build box"
    );
    assert_eq!(
        name(cx, window, STEPS_ID),
        "Upgrading the daemon on build box"
    );

    // While a step runs, its row says so and the time passed, on GPUI's
    // clock; neither Try again nor Close is offered.
    until(cx, "the check runs", |cx| {
        row_names(cx, window)[1] == "Check the machine: running, 0 s"
    });
    assert_eq!(
        row_names(cx, window),
        [
            "Connect over SSH: done",
            "Check the machine: running, 0 s",
            "Copy the daemon: pending",
            "Start the daemon: pending"
        ]
    );
    cx.executor().advance_clock(Duration::from_secs(3));
    cx.run_until_parked();
    assert_eq!(row_names(cx, window)[1], "Check the machine: running, 3 s");
    assert!(!drawn(cx, window, PANEL_CLOSE_ID));
    assert!(!drawn(cx, window, TRY_AGAIN_ID));

    release();
    until_ended(cx, window, &scripted, 4);
    assert_eq!(
        scripted.asked(),
        [
            Asked::CheckMachine,
            Asked::AskRunning,
            Asked::Copy,
            Asked::Activate
        ]
    );
    let rows = row_names(cx, window);
    assert_eq!(rows.len(), 4, "{rows:?}");
    assert_eq!(rows[0], "Connect over SSH: done");
    assert_eq!(rows[1], MACHINE);
    assert!(
        rows[2].starts_with("Copy the daemon: done, ") && rows[2].ends_with(" MB"),
        "{rows:?}"
    );
    assert_eq!(rows[3], "Start the daemon: done");
    assert!(!drawn(cx, window, STEPS_ENDING_ID));
    assert!(!drawn(cx, window, TRY_AGAIN_ID));
    assert_eq!(
        name(cx, window, PANEL_CLOSE_ID),
        "Close: Upgrading the daemon on build box"
    );
    click(cx, window, PANEL_CLOSE_ID);
    assert!(!drawn(cx, window, STEPS_ID));

    // After a row's check that found no daemon there, neither an Upgrade's
    // question nor a Reinstall's says that a daemon stops; a Restart's does.
    scripted.answer_machine_checks(vec![Ok(machine_check(DaemonFound::Missing, None))]);
    choose(cx, window, &studio(), "Check the machine");
    until_checked(cx, window);
    assert!(found_none(cx, &root));
    choose(cx, window, &studio(), "Upgrade…");
    assert_eq!(question(cx, window).1, format!("{INSTALL}{LISTENS}"));
    cancel(cx, window);
    choose(cx, window, &studio(), "Reinstall daemon…");
    assert_eq!(
        question(cx, window).1,
        format!(
            "SmithAgents puts its daemon in ~/.smithagents on dev@build.example, in place of any \
             that is there, and starts it there.{LISTENS}"
        )
    );
    cancel(cx, window);
    choose(cx, window, &studio(), "Restart daemon…");
    assert_eq!(
        question(cx, window).1,
        format!("{}{LISTENS}", restarted("build box"))
    );
    cancel(cx, window);
    cx.run_until_parked();
    assert_eq!(scripted.asked().len(), 5);
}

#[gpui_kit::test]
fn the_record_of_no_daemon_goes_when_a_run_starts(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    let scripted = machine(Ok(machine_check(DaemonFound::Missing, None)));
    scripted.answer_copies(vec![Ok(())]);
    scripted.answer_activates(vec![Ok(a_daemon_running())]);
    let (window, root) = open(cx, &home, machines_list(Value::Null), &scripted);
    choose(cx, window, &studio(), "Check the machine");
    until_checked(cx, window);
    assert!(found_none(cx, &root));

    // An Upgrade where none is installs and starts: asked with Install's
    // text, it copies and activates.
    choose(cx, window, &studio(), "Upgrade…");
    assert_eq!(question(cx, window).1, format!("{INSTALL}{LISTENS}"));
    confirm(cx, window);
    assert!(!found_none(cx, &root), "gone as the run starts");
    until_ended(cx, window, &scripted, 4);
    assert_eq!(
        scripted.asked(),
        [
            Asked::CheckMachine,
            Asked::CheckMachine,
            Asked::Copy,
            Asked::Activate
        ]
    );
    assert!(!found_none(cx, &root));

    // A daemon runs there now: the next question says that it stops.
    choose(cx, window, &studio(), "Reinstall daemon…");
    assert_eq!(
        question(cx, window).1,
        format!("{}{LISTENS}", replaced("build box"))
    );
    cancel(cx, window);

    // And so after a check that began: its record is gone while it runs.
    scripted.answer_machine_checks(vec![Ok(machine_check(DaemonFound::Missing, None))]);
    choose(cx, window, &studio(), "Check the machine");
    until_checked(cx, window);
    assert!(found_none(cx, &root));
    let release = scripted.hold(Asked::CheckMachine);
    click(cx, window, CHECK_AGAIN_ID);
    until(cx, "the check runs", |_| {
        scripted.times(Asked::CheckMachine) == 4
    });
    assert!(!found_none(cx, &root));
    release();
    until_checked(cx, window);
    assert!(found_none(cx, &root));
}

#[gpui_kit::test]
fn a_run_on_another_runtime_at_the_same_place_drops_the_record_of_no_daemon(
    cx: &mut TestAppContext,
) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    let scripted = machine(Ok(machine_check(DaemonFound::Missing, None)));
    scripted.answer_copies(vec![Ok(())]);
    scripted.answer_activates(vec![Ok(a_daemon_running())]);
    let (window, root) = open(cx, &home, machines_list(Value::Null), &scripted);

    // A check of Studio's runtime found nothing there.
    choose(cx, window, &studio(), "Check the machine");
    until_checked(cx, window);
    assert!(found_none(cx, &root));

    // A run on Lab's runtime (the same machine and folder, typed another
    // way) installs a daemon: Studio's record is dropped as it starts.
    assert_eq!(
        run_steps(cx, window, &root, &lab(), InstallKind::Upgrade),
        Ok(())
    );
    assert!(!found_none(cx, &root), "gone as the other run starts");
    until_ended(cx, window, &scripted, 4);
    click(cx, window, PANEL_CLOSE_ID);

    // So Studio's Upgrade asks the question for a daemon that may run.
    choose(cx, window, &studio(), "Upgrade…");
    assert_eq!(
        question(cx, window).1,
        format!("{}{LISTENS}", replaced("build box"))
    );
    cancel(cx, window);

    // A check of Lab's runtime drops it too, while it runs.
    scripted.answer_machine_checks(vec![Ok(machine_check(DaemonFound::Missing, None))]);
    choose(cx, window, &studio(), "Check the machine");
    until_checked(cx, window);
    assert!(found_none(cx, &root));
    click(cx, window, PANEL_CLOSE_ID);
    let release = scripted.hold(Asked::CheckMachine);
    choose(cx, window, &lab(), "Check the machine");
    until(cx, "the check runs", |_| {
        scripted.times(Asked::CheckMachine) == 4
    });
    assert!(!found_none(cx, &root), "gone as the other check starts");
    release();
    until_checked(cx, window);
}

#[gpui_kit::test]
fn a_daemon_found_running_after_all_is_asked_about_again(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    let scripted = machine(Ok(machine_check(DaemonFound::Missing, None)));
    let (window, root) = open(cx, &home, machines_list(Value::Null), &scripted);
    choose(cx, window, &studio(), "Check the machine");
    until_checked(cx, window);
    assert!(found_none(cx, &root));

    // Since that check a daemon was started there, which does not answer.
    scripted.answer_machine_checks(vec![Ok(machine_check(
        DaemonFound::Found(older()),
        Some(a_daemon_running()),
    ))]);
    scripted.answer_running(vec![Err(RemoteError::NotAnswering { in_a_row: 1 })]);
    scripted.answer_copies(vec![Ok(())]);
    scripted.answer_activates(vec![Ok(a_daemon_running())]);

    // The question says nothing stops, so the run stops at the check.
    choose(cx, window, &studio(), "Upgrade…");
    assert_eq!(question(cx, window).1, format!("{INSTALL}{LISTENS}"));
    confirm(cx, window);
    until(cx, "the question that a daemon runs there", |cx| {
        scripted.asked().len() == 2 && ended(cx, window) && dialog_open(cx, window)
    });
    assert_eq!(scripted.asked(), [Asked::CheckMachine; 2]);
    assert_eq!(
        row_names(cx, window)[1],
        format!("Check the machine: failed, {RUNS_NOW}")
    );
    assert_eq!(label(cx, window, STEPS_ENDING_ID), NOTHING_CHANGED);
    assert!(!drawn(cx, window, TRY_AGAIN_ID));
    assert!(!found_none(cx, &root));
    assert_eq!(
        question(cx, window),
        (
            "Upgrade the daemon on build box?".to_owned(),
            format!("{RUNS_NOW} {}{LISTENS}", replaced("build box"))
        )
    );
    assert!(has_focus(cx, window, DAEMON_QUESTION_CANCEL_ID));

    // Its confirm asks the daemon what it is, and stops before it would
    // stop one that did not answer: a question of its own again, which
    // holds what both endings said.
    confirm(cx, window);
    until(cx, "the question that it did not answer", |cx| {
        scripted.asked().len() == 4 && ended(cx, window) && dialog_open(cx, window)
    });
    assert_eq!(
        scripted.asked(),
        [
            Asked::CheckMachine,
            Asked::CheckMachine,
            Asked::CheckMachine,
            Asked::AskRunning
        ],
        "nothing was stopped, copied or put in place before its own question"
    );
    assert_eq!(
        row_names(cx, window)[1],
        format!("Check the machine: failed, {NO_ANSWER}")
    );
    assert!(!drawn(cx, window, TRY_AGAIN_ID));
    assert_eq!(
        question(cx, window).1,
        format!("{RUNS_NOW} {NO_ANSWER} {}{LISTENS}", replaced("build box"))
    );

    // Only that question's confirm copies and activates.
    confirm(cx, window);
    until_ended(cx, window, &scripted, 8);
    assert_eq!(
        scripted.asked()[4..],
        [
            Asked::CheckMachine,
            Asked::AskRunning,
            Asked::Copy,
            Asked::Activate
        ]
    );
    assert!(!dialog_open(cx, window));
    let rows = row_names(cx, window);
    assert!(rows.iter().all(|row| row.contains(": done")), "{rows:?}");
    // The steps keep saying that it never answered.
    let said = "The daemon on build box is running and did not answer, so its version is not \
                known.";
    let lines = warnings(cx, window);
    assert!(lines.iter().any(|line| line.ends_with(said)), "{lines:?}");
}

#[gpui_kit::test]
fn a_newer_running_daemon_is_refused_before_anything_stops(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    let scripted = machine(Ok(machine_check(
        DaemonFound::Missing,
        Some(a_daemon_running()),
    )));
    scripted.answer_running(vec![Ok(newer())]);
    let (window, _root) = open(cx, &home, machines_list(Value::Null), &scripted);

    choose(cx, window, &studio(), "Reinstall daemon…");
    assert_eq!(
        question(cx, window),
        (
            "Reinstall the daemon on build box?".to_owned(),
            format!("{}{LISTENS}", replaced("build box"))
        )
    );
    confirm(cx, window);
    until_ended(cx, window, &scripted, 2);
    assert_eq!(scripted.asked(), [Asked::CheckMachine, Asked::AskRunning]);
    let newer_text = remote_failure_text(
        "build box",
        "dev@build.example",
        &RemoteError::Newer {
            running: newer(),
            needed: this(),
        },
    );
    assert!(
        newer_text.starts_with("build box runs a newer SmithAgents daemon (")
            && newer_text.ends_with("Update this app to use it."),
        "{newer_text}"
    );
    assert_eq!(
        row_names(cx, window),
        [
            "Connect over SSH: done".to_owned(),
            format!("Check the machine: failed, {newer_text}"),
            "Copy the daemon: pending".to_owned(),
            "Start the daemon: pending".to_owned(),
        ]
    );
    assert_eq!(label(cx, window, STEPS_ENDING_ID), NOTHING_CHANGED);
    assert!(!dialog_open(cx, window), "no second question");
    cx.run_until_parked();
    assert_eq!(scripted.asked().len(), 2);
}

#[gpui_kit::test]
fn a_daemon_that_does_not_answer_is_asked_about_again(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    let scripted = machine(Ok(machine_check(
        DaemonFound::Missing,
        Some(a_daemon_running()),
    )));
    scripted.answer_running(vec![Err(RemoteError::NotAnswering { in_a_row: 1 })]);
    scripted.answer_copies(vec![Ok(())]);
    scripted.answer_activates(vec![Ok(a_daemon_running())]);
    let (window, _root) = open(cx, &home, machines_list(Value::Null), &scripted);

    choose(cx, window, &studio(), "Reinstall daemon…");
    confirm(cx, window);
    until(cx, "the second question", |cx| {
        scripted.asked().len() == 2 && ended(cx, window) && dialog_open(cx, window)
    });
    assert_eq!(scripted.asked(), [Asked::CheckMachine, Asked::AskRunning]);
    assert_eq!(
        row_names(cx, window)[1],
        format!("Check the machine: failed, {NO_ANSWER}")
    );
    assert_eq!(label(cx, window, STEPS_ENDING_ID), NOTHING_CHANGED);
    assert!(!drawn(cx, window, TRY_AGAIN_ID));
    assert_eq!(
        question(cx, window),
        (
            "Reinstall the daemon on build box?".to_owned(),
            format!("{NO_ANSWER} {}{LISTENS}", replaced("build box"))
        )
    );

    // Cancel, the default: nothing more is asked of the machine.
    assert!(has_focus(cx, window, DAEMON_QUESTION_CANCEL_ID));
    press(cx, window, "enter");
    assert!(!dialog_open(cx, window));
    cx.run_until_parked();
    assert_eq!(scripted.asked().len(), 2);

    // From the menu again: the first question, whose run stops again where
    // it would stop the daemon; then the second question, and its own
    // confirm, which alone goes on.
    choose(cx, window, &studio(), "Reinstall daemon…");
    assert_eq!(
        question(cx, window).1,
        format!("{}{LISTENS}", replaced("build box"))
    );
    confirm(cx, window);
    until(cx, "the second question again", |cx| {
        scripted.asked().len() == 4 && ended(cx, window) && dialog_open(cx, window)
    });
    assert_eq!(
        scripted.asked()[2..],
        [Asked::CheckMachine, Asked::AskRunning]
    );
    confirm(cx, window);
    until_ended(cx, window, &scripted, 8);
    assert_eq!(
        scripted.asked()[4..],
        [
            Asked::CheckMachine,
            Asked::AskRunning,
            Asked::Copy,
            Asked::Activate
        ]
    );
    assert!(!dialog_open(cx, window));
}

#[gpui_kit::test]
fn a_folder_that_is_not_smithagents_own_is_refused_before_a_byte_is_copied(
    cx: &mut TestAppContext,
) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    let mut not_ours = machine_check(DaemonFound::Missing, None);
    not_ours.machine.bin = Some(BinFolder::NotOurs);
    let scripted = machine(Ok(not_ours.clone()));
    let (window, root) = open(cx, &home, machines_list(Value::Null), &scripted);
    let foreign = "Copy the daemon: failed, The daemon's folder on build box has a bin folder \
                   that is not SmithAgents' own, so the daemon cannot be put there. Choose \
                   another folder with Edit….";

    choose(cx, window, &studio(), "Upgrade…");
    confirm(cx, window);
    until_ended(cx, window, &scripted, 1);
    assert_eq!(
        row_names(cx, window),
        [
            "Connect over SSH: done",
            MACHINE,
            foreign,
            "Start the daemon: pending"
        ]
    );
    assert_eq!(label(cx, window, STEPS_ENDING_ID), NOTHING_CHANGED);
    assert_eq!(scripted.asked(), [Asked::CheckMachine], "no copy");

    // A stray entry beside the daemon's program is named, and stays.
    let mut stray = not_ours.clone();
    stray.machine.bin_others = Some(BinOthers {
        has_daemon: true,
        names: vec![".DS_Store".into()],
        count: 1,
    });
    scripted.answer_machine_checks(vec![Ok(stray)]);
    click(cx, window, TRY_AGAIN_ID);
    confirm(cx, window);
    until_ended(cx, window, &scripted, 2);
    assert_eq!(
        row_names(cx, window)[2],
        "Copy the daemon: failed, The daemon's bin folder on build box also holds \
         \".DS_Store\", which is not SmithAgents' own. Remove it there, then try again."
    );
    assert_eq!(label(cx, window, STEPS_ENDING_ID), NOTHING_CHANGED);
    assert_eq!(scripted.asked(), [Asked::CheckMachine; 2]);

    // The check saw a folder of SmithAgents' own, and the copy refuses it
    // by itself: its sentence, word for word, and nothing is put in place.
    scripted.answer_machine_checks(vec![Ok(machine_check(DaemonFound::Found(older()), None))]);
    scripted.answer_copies(vec![Err(RemoteError::CopyFailed {
        last_line: "the folder bin there is not a SmithAgents daemon's, and was left as it is"
            .into(),
    })]);
    click(cx, window, TRY_AGAIN_ID);
    confirm(cx, window);
    until_ended(cx, window, &scripted, 4);
    assert_eq!(
        row_names(cx, window)[2],
        "Copy the daemon: failed, Copying the daemon to build box failed: the folder bin there \
         is not a SmithAgents daemon's, and was left as it is"
    );
    // A failed row of another step than the start offers no log.
    assert!(!drawn(cx, window, STEPS_LOG_ID));
    assert!(drawn(cx, window, TRY_AGAIN_ID));
    assert_eq!(
        label(cx, window, STEPS_ENDING_ID),
        "Nothing was stopped or replaced on build box. A part of the copy may be left in the \
         daemon's folder there; the next copy tries to remove it first."
    );
    assert_eq!(
        scripted.asked(),
        [
            Asked::CheckMachine,
            Asked::CheckMachine,
            Asked::CheckMachine,
            Asked::Copy
        ]
    );

    // On the open Workspace's runtime, the sentence that says "with Edit…"
    // says where its SSH fields can be changed.
    scripted.answer_machine_checks(vec![Ok(not_ours)]);
    open_workspace(cx, window, &root, &studio());
    click(cx, window, TRY_AGAIN_ID);
    assert!(question(cx, window).1.ends_with(&tabs_close("Studio")));
    confirm(cx, window);
    until_ended(cx, window, &scripted, 5);
    assert_eq!(
        row_names(cx, window)[2],
        format!("{foreign}{EDIT_ON_OPEN_TEXT}")
    );
    assert_eq!(scripted.times(Asked::Copy), 1);
}

#[gpui_kit::test]
fn two_runs_never_meet_on_one_machine_and_folder(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    let scripted = machine(Ok(machine_check(DaemonFound::Missing, None)));
    scripted.answer_copies(vec![Ok(())]);
    scripted.answer_activates(vec![Ok(a_daemon_running())]);
    let release = scripted.hold(Asked::Copy);
    let (window, root) = open(cx, &home, machines_list(Value::Null), &scripted);

    // Studio's copy is under way.
    choose(cx, window, &studio(), "Upgrade…");
    confirm(cx, window);
    until(cx, "the copy runs", |cx| {
        scripted.times(Asked::Copy) == 1
            && row_names(cx, window)[2].starts_with("Copy the daemon: running, ")
    });

    // Lab's runtime is the same machine and folder: its items are disabled,
    // and say why.
    open_runtime_menu(cx, window, &lab());
    assert_eq!(menu_lines(cx, window), busy_menu());
    for item in ["Upgrade…", "Restart daemon…", "Reinstall daemon…"] {
        choose_in_menu(cx, window, item);
        assert!(
            drawn(cx, window, "popup-menu"),
            "a disabled item does nothing"
        );
        assert!(!dialog_open(cx, window));
    }
    press(cx, window, "escape");

    // The root refuses a second run, and a question for one, before
    // anything is asked of any machine.
    assert_eq!(
        run_steps(cx, window, &root, &lab(), InstallKind::Restart),
        Err(ONE_OPERATION_TEXT.into())
    );
    emit_ask(cx, &root, &lab(), InstallKind::Restart);
    assert!(!dialog_open(cx, window));
    assert_eq!(label(cx, window, OPERATION_ERROR_ID), ONE_OPERATION_TEXT);
    assert_eq!(scripted.times(Asked::CheckMachine), 1);
    assert_eq!(scripted.asked(), [Asked::CheckMachine, Asked::Copy]);

    // No Workspace whose runtime may reach that daemon opens meanwhile:
    // Studio's and Lab's Open are disabled, Far's is not.
    assert!(disabled(cx, window, workspace_open_id(&studio())));
    assert!(disabled(cx, window, workspace_open_id(&lab())));
    assert!(!disabled(cx, window, workspace_open_id(&far())));

    release();
    until_ended(cx, window, &scripted, 3);
    assert_eq!(
        scripted.asked(),
        [Asked::CheckMachine, Asked::Copy, Asked::Activate]
    );
    assert!(!disabled(cx, window, workspace_open_id(&studio())));
    assert!(!disabled(cx, window, workspace_open_id(&lab())));
    open_runtime_menu(cx, window, &lab());
    assert_eq!(menu_lines(cx, window), MENU);
}

#[gpui_kit::test]
fn an_app_process_without_the_app_homes_lock_runs_no_steps(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    let scripted = machine(Ok(machine_check(DaemonFound::Missing, None)));
    allow_link_threads(cx);
    let (remote, _) = scripted_remote(&home, scripted.clone());
    let (shells, _) = offline_shells(&home, |_| vec![]);
    let (window, root) = open_with(cx, &home, machines_list(Value::Null), remote, shells, true);
    press(cx, window, "cmd-shift-o");

    // The three items that change a machine are disabled, under the line
    // that says where to run them; the check is not.
    open_runtime_menu(cx, window, &studio());
    let lines = menu_lines(cx, window);
    assert!(
        lines.ends_with(&[
            "Check the machine".to_owned(),
            RUNS_ELSEWHERE_TEXT.to_owned(),
            "Upgrade…".to_owned(),
            "Restart daemon…".to_owned(),
            "Reinstall daemon…".to_owned(),
            "Show daemon log".to_owned(),
        ]),
        "{lines:?}"
    );
    for item in ["Upgrade…", "Restart daemon…", "Reinstall daemon…"] {
        choose_in_menu(cx, window, item);
        assert!(
            drawn(cx, window, "popup-menu"),
            "a disabled item does nothing"
        );
        assert!(!dialog_open(cx, window));
    }
    press(cx, window, "escape");

    // The root refuses the run and the question, and asks nothing.
    assert_eq!(
        run_steps(cx, window, &root, &studio(), InstallKind::Upgrade),
        Err(RUNS_ELSEWHERE_TEXT.into())
    );
    emit_ask(cx, &root, &studio(), InstallKind::Upgrade);
    assert!(!dialog_open(cx, window));
    assert_eq!(label(cx, window, OPERATION_ERROR_ID), RUNS_ELSEWHERE_TEXT);
    assert!(!drawn(cx, window, STEPS_ID));
    assert_eq!(scripted.asked(), []);

    // Its Check the machine still runs.
    choose(cx, window, &studio(), "Check the machine");
    until_checked(cx, window);
    assert_eq!(scripted.asked(), [Asked::CheckMachine]);
}

#[gpui_kit::test]
fn try_again_asks_again_and_runs_every_step(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    let failure = RemoteError::SshFailed {
        last_line: "Connection refused".into(),
    };
    let scripted = ScriptedRemote::new(scripted_config(None, None));
    scripted.answer_machine_checks(vec![
        Err(failure.clone()),
        Ok(machine_check(
            DaemonFound::Found(this()),
            Some(a_daemon_running()),
        )),
    ]);
    scripted.answer_stops(vec![Ok(())]);
    scripted.answer_starts(vec![Ok(a_daemon_running())]);
    let (window, _root) = open(cx, &home, machines_list(Value::Null), &scripted);

    choose(cx, window, &studio(), "Restart daemon…");
    confirm(cx, window);
    until_ended(cx, window, &scripted, 1);
    let said = remote_failure_text("build box", "dev@build.example", &failure);
    assert!(said.ends_with("Connection refused"), "{said}");
    assert_eq!(
        row_names(cx, window),
        [
            format!("Connect over SSH: failed, {said}"),
            "Check the machine: pending".to_owned(),
            "Start the daemon: pending".to_owned(),
        ]
    );
    assert_eq!(label(cx, window, STEPS_ENDING_ID), NOTHING_CHANGED);
    assert_eq!(
        name(cx, window, TRY_AGAIN_ID),
        "Try again: Restarting the daemon on build box"
    );

    // Try again asks; by itself it runs nothing.
    click(cx, window, TRY_AGAIN_ID);
    assert_eq!(
        question(cx, window),
        (
            "Restart the daemon on build box?".to_owned(),
            format!("{}{LISTENS}", restarted("build box"))
        )
    );
    assert!(has_focus(cx, window, DAEMON_QUESTION_CANCEL_ID));
    press(cx, window, "enter");
    cx.run_until_parked();
    assert_eq!(scripted.asked(), [Asked::CheckMachine]);
    assert!(
        drawn(cx, window, TRY_AGAIN_ID),
        "the steps stay as they ended"
    );

    // Asked and confirmed, every step runs again from the first.
    click(cx, window, TRY_AGAIN_ID);
    confirm(cx, window);
    until_ended(cx, window, &scripted, 5);
    assert_eq!(
        scripted.asked(),
        [
            Asked::CheckMachine,
            Asked::CheckMachine,
            Asked::AskRunning,
            Asked::Stop,
            Asked::Start
        ]
    );
    assert_eq!(
        row_names(cx, window),
        ["Connect over SSH: done", MACHINE, "Start the daemon: done"]
    );
    assert!(!drawn(cx, window, TRY_AGAIN_ID));
    assert!(!drawn(cx, window, STEPS_ENDING_ID));
}

/// A work that ends without an answer (here the scripted machine has no
/// answer for the stop, so the work panics on the runner's thread): the
/// steps say so, and no more than is known; the page is free.
#[gpui_kit::test]
fn steps_that_end_without_an_answer_say_so(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    let scripted = machine(Ok(machine_check(
        DaemonFound::Found(this()),
        Some(a_daemon_running()),
    )));
    let (window, _root) = open(cx, &home, machines_list(Value::Null), &scripted);

    choose(cx, window, &studio(), "Restart daemon…");
    confirm(cx, window);
    until_ended(cx, window, &scripted, 3);
    assert_eq!(
        scripted.asked(),
        [Asked::CheckMachine, Asked::AskRunning, Asked::Stop]
    );
    assert_eq!(
        row_names(cx, window),
        [
            "Connect over SSH: done",
            MACHINE,
            "Start the daemon: failed, The steps on build box ended without an answer."
        ]
    );
    assert_eq!(
        label(cx, window, STEPS_ENDING_ID),
        "What runs on build box now is not known. Check the machine, on this runtime's row, \
         says what is there."
    );
    assert!(drawn(cx, window, TRY_AGAIN_ID));
    open_runtime_menu(cx, window, &studio());
    assert_eq!(menu_lines(cx, window), MENU);
}

#[gpui_kit::test]
fn the_steps_are_reached_and_read_by_the_keyboard(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    let scripted = machine(Err(RemoteError::SshTimedOut));
    let (window, _root) = open(cx, &home, studio_list(Value::Null), &scripted);

    // The runtime's menu: Enter on its button, Down to "Upgrade…", Enter.
    tab_to(
        cx,
        window,
        runtime_menu_id(&studio(), &studio().to_string()),
    );
    press(cx, window, "enter");
    assert!(drawn(cx, window, "popup-menu"));
    let selected = |cx: &mut TestAppContext| {
        let mut chosen = false;
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            chosen = window
                .within("popup-menu")
                .find_by_label("Upgrade…")
                .selected()
                == Some(true);
        })
        .unwrap();
        chosen
    };
    for _ in 0..4 {
        if selected(cx) {
            break;
        }
        press(cx, window, "down");
    }
    assert!(selected(cx), "Down reaches Upgrade…");
    press(cx, window, "enter");

    // The question: Cancel has the focus; Tab reaches its own button, and
    // the Space key presses it.
    assert_eq!(
        question(cx, window).0,
        "Upgrade the daemon on build box?".to_owned()
    );
    assert!(has_focus(cx, window, DAEMON_QUESTION_CANCEL_ID));
    assert_eq!(scripted.asked(), []);
    press(cx, window, "tab");
    assert!(has_focus(cx, window, DAEMON_QUESTION_CONFIRM_ID));
    assert_eq!(name(cx, window, DAEMON_QUESTION_CONFIRM_ID), "Upgrade");
    press(cx, window, "space");
    assert!(!dialog_open(cx, window));
    until_ended(cx, window, &scripted, 1);

    // The steps are a list named by their title; each row's name says its
    // state in words.
    assert_eq!(
        name(cx, window, STEPS_ID),
        "Upgrading the daemon on build box"
    );
    let rows = row_names(cx, window);
    assert_eq!(rows.len(), 4);
    assert!(
        rows[0].starts_with("Connect over SSH: failed, "),
        "{rows:?}"
    );
    assert_eq!(
        rows[1..],
        [
            "Check the machine: pending",
            "Copy the daemon: pending",
            "Start the daemon: pending"
        ]
    );
    let mut items = 0;
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        items = window
            .within(STEPS_ID)
            .find_all_by_role(Role::ListItem)
            .len();
    })
    .unwrap();
    assert_eq!(items, 4, "each row is a list item");

    // The panel took the focus as the question was confirmed: Tab reaches
    // Try again, then Close, each named.
    press(cx, window, "tab");
    assert!(has_focus(cx, window, TRY_AGAIN_ID));
    assert_eq!(
        name(cx, window, TRY_AGAIN_ID),
        "Try again: Upgrading the daemon on build box"
    );
    press(cx, window, "tab");
    assert!(has_focus(cx, window, PANEL_CLOSE_ID));
    assert_eq!(
        name(cx, window, PANEL_CLOSE_ID),
        "Close: Upgrading the daemon on build box"
    );

    // Try again from the keyboard asks; Close takes the steps away.
    press(cx, window, "shift-tab");
    press(cx, window, "enter");
    assert!(dialog_open(cx, window));
    press(cx, window, "escape");
    assert!(!dialog_open(cx, window));
    tab_to(cx, window, PANEL_CLOSE_ID);
    press(cx, window, "enter");
    assert!(!drawn(cx, window, STEPS_ID));
    cx.run_until_parked();
    assert_eq!(scripted.asked(), [Asked::CheckMachine]);
}

#[gpui_kit::test]
fn the_steps_and_the_new_forms_check_show_together(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    let scripted = machine(Ok(machine_check(DaemonFound::Missing, None)));
    scripted.answer_copies(vec![Ok(())]);
    scripted.answer_activates(vec![Ok(a_daemon_running())]);
    let (window, _root) = open(cx, &home, studio_list(Value::Null), &scripted);

    // The New form's check, then a row's steps: two lists in the window.
    new_ssh_form(cx, window);
    fill(cx, window, DESTINATION_INPUT_ID, "dev@far.example");
    click(cx, window, CHECK_BUTTON_ID);
    until_checked(cx, window);
    choose(cx, window, &studio(), "Upgrade…");
    confirm(cx, window);
    until_ended(cx, window, &scripted, 4);

    // Each is found by its own id, and each line and row by its own.
    assert_eq!(name(cx, window, CHECK_ID), "Check the machine");
    assert_eq!(
        name(cx, window, STEPS_ID),
        "Upgrading the daemon on build box"
    );
    assert!(name(cx, window, check_line_id(0, 0)).starts_with("Fine: dev@far.example answers"));
    assert_eq!(name(cx, window, step_row_id(0)), "Connect over SSH: done");
    assert!(!name(cx, window, check_line_id(1, 0)).is_empty());
    assert_eq!(name(cx, window, step_row_id(1)), MACHINE);
    let mut counts = (0, 0);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        counts = (
            window
                .within(STEPS_ID)
                .find_all_by_role(Role::ListItem)
                .len(),
            window
                .within(CHECK_ID)
                .find_all_by_role(Role::Heading)
                .len(),
        );
    })
    .unwrap();
    assert_eq!(counts, (4, 4), "four steps, and the check's four sections");
}

#[gpui_kit::test]
fn opening_the_workspace_again_waits_while_steps_are_under_way(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    let scripted = machine(Ok(machine_check(DaemonFound::Missing, None)));
    scripted.answer_copies(vec![Ok(())]);
    scripted.answer_activates(vec![Ok(a_daemon_running())]);
    let link_remote = ScriptedRemote::new(scripted_config(None, None));
    link_remote.answer_checks(vec![Err(RemoteError::SshTimedOut)]);
    allow_link_threads(cx);
    let (remote, _) = scripted_remote(&home, scripted.clone());
    let shells = linked_shells(&home, link_remote.clone());
    let list = machines_list(json!(STUDIO));
    let (window, root) = open_with(cx, &home, list, remote, shells, false);
    press(cx, window, "cmd-shift-o");

    let check = scripted.hold(Asked::CheckMachine);
    choose(cx, window, &studio(), "Upgrade…");
    confirm(cx, window);
    until(cx, "the run's check", |_| {
        scripted.times(Asked::CheckMachine) == 1
    });
    let held = current_shell(cx, &root);

    // The steps hold the place: a reopen of the open Workspace builds nothing.
    cx.update_window(window.into(), |_, window, cx| {
        root.update(cx, |root, cx| root.reopen(window, cx))
    })
    .unwrap();
    cx.run_until_parked();
    assert!(current_shell(cx, &root) == held);

    check();
    until(cx, "the Workspace reopened", |cx| {
        current_shell(cx, &root) != held
    });
    until_ended(cx, window, &scripted, 3);
}

#[gpui_kit::test]
fn the_open_runtimes_link_is_held_off_for_the_whole_run(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    let scripted = machine(Ok(machine_check(DaemonFound::Missing, None)));
    scripted.answer_copies(vec![Ok(())]);
    scripted.answer_activates(vec![Ok(a_daemon_running())]);
    // Studio is open, and its link never gets through: it asks again and
    // again.
    let link_remote = ScriptedRemote::new(scripted_config(None, None));
    link_remote.answer_checks(vec![Err(RemoteError::SshTimedOut)]);
    allow_link_threads(cx);
    let (remote, _) = scripted_remote(&home, scripted.clone());
    let shells = linked_shells(&home, link_remote.clone());
    let list = machines_list(json!(STUDIO));
    let (window, root) = open_with(cx, &home, list, remote, shells, false);
    press(cx, window, "cmd-shift-o");
    assert_eq!(open_id(cx, &root), studio());
    until(cx, "the link asks", |_| {
        link_remote.times(Asked::Check) >= 2
    });

    let check = scripted.hold(Asked::CheckMachine);
    choose(cx, window, &studio(), "Upgrade…");
    assert_eq!(
        question(cx, window).1,
        format!("{}{LISTENS}{}", replaced("build box"), tabs_close("Studio"))
    );
    assert!(shell_state(cx, &root).read_with(cx, |state, _| state.link().is_some()));
    confirm(cx, window);
    // At once, before the run's check has answered.
    assert!(
        shell_state(cx, &root).read_with(cx, |state, _| state.link().is_none()),
        "held from the start"
    );
    assert_eq!(
        banner_text(cx, window),
        "Upgrading the daemon on build box: this app connects to the daemon there again when \
         the steps end."
    );
    let before = link_remote.times(Asked::Check);
    let held = current_shell(cx, &root);
    until(cx, "the run's check", |_| {
        scripted.times(Asked::CheckMachine) == 1
    });
    cx.run_until_parked();
    assert_eq!(
        link_remote.times(Asked::Check),
        before,
        "no link asks while held"
    );
    assert!(current_shell(cx, &root) == held);
    check();
    until(cx, "the Workspace reopened", |cx| {
        current_shell(cx, &root) != held
    });
    assert_eq!(open_id(cx, &root), studio());
    assert!(shell_state(cx, &root).read_with(cx, |state, _| state.link().is_some()));
    until(cx, "the new link asks", |_| {
        link_remote.times(Asked::Check) > before
    });
    until_ended(cx, window, &scripted, 3);
    assert_eq!(
        scripted.asked(),
        [Asked::CheckMachine, Asked::Copy, Asked::Activate]
    );
    assert!(
        root.read_with(cx, |root, _| root.page_shown()),
        "the page stays"
    );

    // Lab is not open, and its runtime is on the same machine and folder,
    // typed another way: its run holds Studio's link and reopens Studio,
    // whatever its ending (here SSH fails).
    scripted.answer_machine_checks(vec![Err(RemoteError::SshTimedOut)]);
    let check = scripted.hold(Asked::CheckMachine);
    choose(cx, window, &lab(), "Restart daemon…");
    assert_eq!(
        question(cx, window),
        (
            "Restart the daemon on spare box?".to_owned(),
            format!(
                "{}{LISTENS}{}",
                restarted("spare box"),
                tabs_close("Studio")
            )
        )
    );
    let held = current_shell(cx, &root);
    confirm(cx, window);
    assert!(shell_state(cx, &root).read_with(cx, |state, _| state.link().is_none()));
    assert_eq!(
        banner_text(cx, window),
        "Restarting the daemon on spare box: this app connects to the daemon there again when \
         the steps end."
    );
    check();
    until(cx, "Studio reopened", |cx| current_shell(cx, &root) != held);
    until_ended(cx, window, &scripted, 4);
    assert_eq!(open_id(cx, &root), studio());
    assert!(shell_state(cx, &root).read_with(cx, |state, _| state.link().is_some()));

    // A run on a runtime on another machine holds nothing: the question
    // says nothing of this window, the shell stays, and its link asks on.
    choose(cx, window, &far(), "Restart daemon…");
    assert_eq!(
        question(cx, window).1,
        format!("{}{LISTENS}", restarted("far box"))
    );
    let shell = current_shell(cx, &root);
    let check = scripted.hold(Asked::CheckMachine);
    confirm(cx, window);
    until(cx, "the run's check", |_| {
        scripted.times(Asked::CheckMachine) == 3
    });
    assert!(shell_state(cx, &root).read_with(cx, |state, _| state.link().is_some()));
    let during = link_remote.times(Asked::Check);
    until(cx, "the link asks on", |_| {
        link_remote.times(Asked::Check) > during
    });
    check();
    until_ended(cx, window, &scripted, 5);
    assert!(current_shell(cx, &root) == shell, "never reopened");
}

#[gpui_kit::test]
fn a_switch_during_a_run_never_opens_the_held_runtime(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    let scripted = machine(Ok(machine_check(
        DaemonFound::Found(this()),
        Some(a_daemon_running()),
    )));
    scripted.answer_stops(vec![Ok(())]);
    scripted.answer_starts(vec![Ok(a_daemon_running())]);
    let release = scripted.hold(Asked::CheckMachine);
    allow_link_threads(cx);
    let (remote, _) = scripted_remote(&home, scripted.clone());
    let (shells, _, built) = offline_shells_asked(&home, |_| vec![]);
    let list = machines_list(json!(STUDIO));
    let (window, root) = open_with(cx, &home, list, remote, shells, false);
    press(cx, window, "cmd-shift-o");
    assert_eq!(open_id(cx, &root), studio());

    // Studio's run holds its link.
    choose(cx, window, &studio(), "Restart daemon…");
    confirm(cx, window);
    until(cx, "the run's check", |_| {
        scripted.times(Asked::CheckMachine) == 1
    });
    assert_eq!(built.borrow().len(), 1);
    // The open Workspace's own button goes back to it, and opens nothing.
    assert!(!disabled(cx, window, workspace_open_id(&studio())));

    // Open on another Workspace switches, and the run goes on.
    click(cx, window, workspace_open_id(&WorkspaceId::local()));
    assert_eq!(open_id(cx, &root), WorkspaceId::local());
    assert_eq!(built.borrow().len(), 2);
    assert!(!root.read_with(cx, |root, _| root.page_shown()));

    // Studio does not open meanwhile: not by the root, which builds no
    // shell for it,
    open_workspace(cx, window, &root, &studio());
    assert_eq!(open_id(cx, &root), WorkspaceId::local());
    open_workspace(cx, window, &root, &lab());
    assert_eq!(
        open_id(cx, &root),
        WorkspaceId::local(),
        "nor a Workspace whose runtime may be the same daemon's"
    );
    assert_eq!(built.borrow().len(), 2);
    // not from the card's menu, where the status bar says why,
    click(cx, window, CARD_ID);
    click(cx, window, workspace_choice_id(&studio()));
    assert_eq!(open_id(cx, &root), WorkspaceId::local());
    assert_eq!(built.borrow().len(), 2);
    assert_eq!(label(cx, window, STATUS_MESSAGE_ID), ONE_OPERATION_TEXT);
    // and not from the page, whose Open on its card is disabled.
    press(cx, window, "cmd-shift-o");
    assert!(disabled(cx, window, workspace_open_id(&studio())));
    assert!(disabled(cx, window, workspace_open_id(&lab())));
    assert!(!disabled(cx, window, workspace_open_id(&far())));
    click(cx, window, workspace_open_id(&studio()));
    assert_eq!(open_id(cx, &root), WorkspaceId::local());
    assert!(root.read_with(cx, |root, _| root.page_shown()));
    assert_eq!(scripted.asked(), [Asked::CheckMachine], "the run goes on");

    // The run ends: Studio is not reopened over the Workspace switched to,
    // and its Open is enabled again.
    release();
    until_ended(cx, window, &scripted, 4);
    assert_eq!(open_id(cx, &root), WorkspaceId::local());
    assert_eq!(built.borrow().len(), 2, "no shell was built for Studio");
    assert!(!disabled(cx, window, workspace_open_id(&studio())));
    assert!(!disabled(cx, window, workspace_open_id(&lab())));
    click(cx, window, workspace_open_id(&studio()));
    assert_eq!(open_id(cx, &root), studio());
    assert_eq!(built.borrow().len(), 3);
}

#[gpui_kit::test]
fn a_runtime_changed_while_its_question_shows_runs_nothing(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    let scripted = machine(Ok(machine_check(
        DaemonFound::Found(this()),
        Some(a_daemon_running()),
    )));
    let (window, root) = open(cx, &home, machines_list(Value::Null), &scripted);

    // Edited to another machine while its question shows: the confirm runs
    // nothing, and the question is asked again, of the runtime as it is.
    choose(cx, window, &studio(), "Upgrade…");
    assert_eq!(
        question(cx, window).1,
        format!("{}{LISTENS}", replaced("build box"))
    );
    move_studio_to(cx, &root, "dev@other.example");
    confirm(cx, window);
    cx.run_until_parked();
    assert_eq!(scripted.asked(), []);
    assert!(!drawn(cx, window, STEPS_ID));
    assert_eq!(
        question(cx, window).0,
        "Upgrade the daemon on build box?".to_owned()
    );
    assert!(has_focus(cx, window, DAEMON_QUESTION_CANCEL_ID));

    // Opened while its question shows, so that its run would now hold this
    // window's link: asked again, with what happens to this window.
    open_workspace(cx, window, &root, &studio());
    confirm(cx, window);
    cx.run_until_parked();
    assert_eq!(scripted.asked(), []);
    assert_eq!(
        question(cx, window).1,
        format!("{}{LISTENS}{}", replaced("build box"), tabs_close("Studio"))
    );
    open_workspace(cx, window, &root, &WorkspaceId::local());

    // Removed from the list while its question shows: nothing is asked of
    // anyone, and the page says why.
    root.update(cx, |root, cx| root.remove_workspace(&studio(), cx))
        .unwrap();
    confirm(cx, window);
    cx.run_until_parked();
    assert_eq!(scripted.asked(), []);
    assert!(!dialog_open(cx, window));
    assert!(!drawn(cx, window, STEPS_ID));
    assert_eq!(
        label(cx, window, OPERATION_ERROR_ID),
        "That Workspace is no longer in the list."
    );
}

/// An Upgrade with nothing to copy beside a daemon that does not answer
/// stops nothing and ends well: the steps still say that it never answered.
#[gpui_kit::test]
fn an_upgrade_beside_a_silent_daemon_says_that_it_never_answered(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    let scripted = machine(Ok(machine_check(
        DaemonFound::Found(this()),
        Some(a_daemon_running()),
    )));
    scripted.answer_running(vec![Err(RemoteError::NotAnswering { in_a_row: 1 })]);
    scripted.answer_starts(vec![Ok(a_daemon_running())]);
    let (window, _root) = open(cx, &home, machines_list(Value::Null), &scripted);

    choose(cx, window, &studio(), "Upgrade…");
    confirm(cx, window);
    until_ended(cx, window, &scripted, 3);
    assert_eq!(
        scripted.asked(),
        [Asked::CheckMachine, Asked::AskRunning, Asked::Start],
        "nothing was stopped or copied"
    );
    assert_eq!(
        row_names(cx, window),
        [
            "Connect over SSH: done",
            MACHINE,
            "Copy the daemon: done, Already installed",
            "Start the daemon: done"
        ]
    );
    let said = "Warning: The daemon on build box is running and did not answer, so its version \
                is not known.";
    let lines = warnings(cx, window);
    assert!(lines.contains(&said.to_owned()), "{lines:?}");
    assert!(!drawn(cx, window, STEPS_ENDING_ID));
    assert!(!drawn(cx, window, TRY_AGAIN_ID));
    assert!(!dialog_open(cx, window), "no question: nothing would stop");
}

#[gpui_kit::test]
fn the_steps_go_on_while_the_page_is_closed(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    let scripted = machine(Ok(machine_check(
        DaemonFound::Found(this()),
        Some(a_daemon_running()),
    )));
    scripted.answer_stops(vec![Ok(())]);
    scripted.answer_starts(vec![Ok(a_daemon_running())]);
    let release = scripted.hold(Asked::CheckMachine);
    allow_link_threads(cx);
    let (remote, _) = scripted_remote(&home, scripted.clone());
    let (shells, _) = offline_shells(&home, |_| vec![]);
    let list = machines_list(json!(STUDIO));
    let (window, root) = open_with(cx, &home, list, remote, shells, false);
    press(cx, window, "cmd-shift-o");

    choose(cx, window, &studio(), "Restart daemon…");
    confirm(cx, window);
    until(cx, "the run's check", |_| {
        scripted.times(Asked::CheckMachine) == 1
    });
    let held = current_shell(cx, &root);

    // Escape closes the page while the steps run. The shell under it says,
    // in its banner and its status bar, why it is not connected.
    press(cx, window, "escape");
    assert!(!root.read_with(cx, |root, _| root.page_shown()));
    let note = "Restarting the daemon on build box: this app connects to the daemon there again \
                when the steps end.";
    assert_eq!(banner_text(cx, window), note);
    assert_eq!(label(cx, window, STATUS_MESSAGE_ID), note);

    // The run goes on to its end, and the Workspace is opened again under
    // the closed page.
    release();
    until(cx, "the Workspace reopened", |cx| {
        current_shell(cx, &root) != held
    });
    assert_eq!(
        scripted.asked(),
        [
            Asked::CheckMachine,
            Asked::AskRunning,
            Asked::Stop,
            Asked::Start
        ]
    );
    assert_eq!(open_id(cx, &root), studio());
    assert!(!root.read_with(cx, |root, _| root.page_shown()));
    assert_eq!(banner_text(cx, window), "");

    // Shown again, the page shows the steps as they ended, and is free.
    // Their last row is of the Workspace opened again under the page.
    press(cx, window, "cmd-shift-o");
    assert!(ended(cx, window));
    assert_eq!(
        row_names(cx, window),
        [
            "Connect over SSH: done",
            MACHINE,
            "Start the daemon: done",
            "Connect: done, Connected"
        ]
    );
    open_runtime_menu(cx, window, &studio());
    assert_eq!(menu_lines(cx, window), MENU);
}

/// Until the banner has buttons of its own, the banner of a link that
/// stopped because no daemon is installed there points at the runtime's
/// row, in an element of its own: neither the banner's name nor the status
/// bar holds it.
#[gpui_kit::test]
fn the_banner_of_a_link_stopped_for_no_daemon_points_at_the_runtimes_row(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    let scripted = machine(Ok(machine_check(DaemonFound::Missing, None)));
    allow_link_threads(cx);
    let (remote, _) = scripted_remote(&home, scripted.clone());
    let (mut offline, _) = offline_shells(&home, |_| vec![]);
    const STOPPED: &str = "SmithAgents is not installed on build box.";
    let shells: ShellFactory = Box::new(move |workspace, runtime, folder| ShellOptions {
        model: ShellModel::new(),
        link_failure: Some(Rc::new(|| {
            Some(LinkFailure::Stopped {
                message: STOPPED.into(),
                kind: LinkErrorKind::NotInstalled,
            })
        })),
        ..offline(workspace, runtime, folder)
    });
    let list = studio_list(json!(STUDIO));
    let (window, _root) = open_with(cx, &home, list, remote, shells, false);

    assert_eq!(banner_text(cx, window), STOPPED);
    assert_eq!(
        name(cx, window, BANNER_HINT_ID),
        "Upgrade… on this runtime's row, on the Workspaces page, puts this app's daemon there, \
         after asking."
    );
    assert_eq!(label(cx, window, STATUS_MESSAGE_ID), STOPPED);
    assert_eq!(scripted.asked(), []);
}

/// An app process whose lock on the app home could not be taken (a file
/// system without locks, say) holds no lock: it changes no daemon, under a
/// sentence of its own, and still checks a machine.
#[gpui_kit::test]
fn a_window_that_could_not_lock_the_app_home_runs_no_steps(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    let scripted = machine(Ok(machine_check(DaemonFound::Missing, None)));
    // The list is not read-only: only the lock is missing.
    let (window, root) = open(cx, &home, machines_list(Value::Null), &scripted);
    open_runtime_menu(cx, window, &studio());
    assert_eq!(menu_lines(cx, window), MENU);
    press(cx, window, "escape");
    root.update(cx, |root, cx| root.lock_is(LockState::Unavailable, cx));
    cx.run_until_parked();
    assert_eq!(
        UNLOCKED_TEXT,
        "This window could not lock SmithAgents' folder on this computer, so it does not \
         install, upgrade, reinstall or restart: another window could be changing the same \
         daemon."
    );

    // The three items that change a machine are disabled, under the line
    // that says why; the check is not.
    open_runtime_menu(cx, window, &studio());
    assert_eq!(
        menu_lines(cx, window),
        [
            LAST_RUNTIME_TEXT,
            "Edit…",
            "Remove…",
            "Check the machine",
            UNLOCKED_TEXT,
            "Upgrade…",
            "Restart daemon…",
            "Reinstall daemon…",
            "Show daemon log"
        ]
    );
    for item in ["Upgrade…", "Restart daemon…", "Reinstall daemon…"] {
        choose_in_menu(cx, window, item);
        assert!(
            drawn(cx, window, "popup-menu"),
            "a disabled item does nothing"
        );
        assert!(!dialog_open(cx, window));
    }
    press(cx, window, "escape");

    // The root refuses the run and the question, and asks nothing.
    for kind in [
        InstallKind::Upgrade,
        InstallKind::Restart,
        InstallKind::Reinstall,
    ] {
        assert_eq!(
            run_steps(cx, window, &root, &studio(), kind),
            Err(UNLOCKED_TEXT.into())
        );
    }
    emit_ask(cx, &root, &studio(), InstallKind::Upgrade);
    assert!(!dialog_open(cx, window));
    assert_eq!(label(cx, window, OPERATION_ERROR_ID), UNLOCKED_TEXT);
    assert!(!drawn(cx, window, STEPS_ID));
    assert_eq!(scripted.asked(), []);

    // Its Check the machine still runs, and the list is still saved.
    choose(cx, window, &studio(), "Check the machine");
    until_checked(cx, window);
    assert_eq!(scripted.asked(), [Asked::CheckMachine]);
    move_studio_to(cx, &root, "dev@other.example");
}

/// A root that was never told what the app home's lock is (the app's start
/// tells it once, as it builds it) holds none as far as it knows: it changes
/// no daemon, as a window that could not take the lock, and still checks a
/// machine.
#[gpui_kit::test]
fn a_root_never_told_of_the_app_homes_lock_runs_no_steps(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    let scripted = machine(Ok(machine_check(DaemonFound::Missing, None)));
    allow_link_threads(cx);
    let (remote, _) = scripted_remote(&home, scripted.clone());
    let (shells, _) = offline_shells(&home, |_| vec![]);
    fs::write(
        home.join(WORKSPACES_FILE),
        machines_list(Value::Null).to_string(),
    )
    .unwrap();
    let (tab_host, _, _) = recording_engine();
    let (window, root) = open_root_told(
        cx,
        AppRootOptions {
            app_home: home.clone(),
            tab_host: Some(tab_host),
            shells,
            list_read_only: false,
            remote,
        },
        (1200., 2400.),
        None,
    );
    cx.update_window(window.into(), |_, window, _| window.activate_window())
        .unwrap();
    cx.run_until_parked();
    press(cx, window, "cmd-shift-o");

    open_runtime_menu(cx, window, &studio());
    assert_eq!(
        menu_lines(cx, window),
        [
            LAST_RUNTIME_TEXT,
            "Edit…",
            "Remove…",
            "Check the machine",
            UNLOCKED_TEXT,
            "Upgrade…",
            "Restart daemon…",
            "Reinstall daemon…",
            "Show daemon log"
        ]
    );
    for item in ["Upgrade…", "Restart daemon…", "Reinstall daemon…"] {
        choose_in_menu(cx, window, item);
        assert!(
            drawn(cx, window, "popup-menu"),
            "a disabled item does nothing"
        );
        assert!(!dialog_open(cx, window));
    }
    press(cx, window, "escape");
    for kind in [
        InstallKind::Upgrade,
        InstallKind::Restart,
        InstallKind::Reinstall,
    ] {
        assert_eq!(
            run_steps(cx, window, &root, &studio(), kind),
            Err(UNLOCKED_TEXT.into())
        );
    }
    emit_ask(cx, &root, &studio(), InstallKind::Restart);
    assert!(!dialog_open(cx, window));
    assert_eq!(label(cx, window, OPERATION_ERROR_ID), UNLOCKED_TEXT);
    assert!(!drawn(cx, window, STEPS_ID));
    assert_eq!(scripted.asked(), []);

    // Its Check the machine still runs.
    choose(cx, window, &studio(), "Check the machine");
    until_checked(cx, window);
    assert_eq!(scripted.asked(), [Asked::CheckMachine]);

    // Told that this process holds the lock, it asks and runs.
    root.update(cx, |root, cx| root.lock_is(LockState::Held, cx));
    cx.run_until_parked();
    open_runtime_menu(cx, window, &studio());
    assert_eq!(menu_lines(cx, window), MENU);
    press(cx, window, "escape");
    scripted.answer_copies(vec![Ok(())]);
    scripted.answer_activates(vec![Ok(a_daemon_running())]);
    choose(cx, window, &studio(), "Upgrade…");
    confirm(cx, window);
    until_ended(cx, window, &scripted, 4);
    assert_eq!(
        scripted.asked(),
        [
            Asked::CheckMachine,
            Asked::CheckMachine,
            Asked::Copy,
            Asked::Activate
        ]
    );
}

/// A run that holds the open Workspace's link, and whose work panics (the
/// scripted machine has no answer for the stop): the steps say that it
/// ended without an answer, and the held Workspace is opened again.
#[gpui_kit::test]
fn a_held_run_whose_work_panics_still_reopens_the_workspace(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    let scripted = machine(Ok(machine_check(
        DaemonFound::Found(this()),
        Some(a_daemon_running()),
    )));
    let link_remote = ScriptedRemote::new(scripted_config(None, None));
    link_remote.answer_checks(vec![Err(RemoteError::SshTimedOut)]);
    allow_link_threads(cx);
    let (remote, _) = scripted_remote(&home, scripted.clone());
    let shells = linked_shells(&home, link_remote.clone());
    let list = machines_list(json!(STUDIO));
    let (window, root) = open_with(cx, &home, list, remote, shells, false);
    press(cx, window, "cmd-shift-o");
    until(cx, "the link asks", |_| {
        link_remote.times(Asked::Check) >= 2
    });

    let check = scripted.hold(Asked::CheckMachine);
    choose(cx, window, &studio(), "Restart daemon…");
    confirm(cx, window);
    assert!(shell_state(cx, &root).read_with(cx, |state, _| state.link().is_none()));
    let held = current_shell(cx, &root);
    let before = link_remote.times(Asked::Check);
    check();
    until(cx, "the Workspace reopened", |cx| {
        current_shell(cx, &root) != held
    });
    assert_eq!(
        scripted.asked(),
        [Asked::CheckMachine, Asked::AskRunning, Asked::Stop]
    );
    assert!(ended(cx, window));
    assert_eq!(
        row_names(cx, window)[2],
        "Start the daemon: failed, The steps on build box ended without an answer."
    );
    assert_eq!(open_id(cx, &root), studio());
    assert!(shell_state(cx, &root).read_with(cx, |state, _| state.link().is_some()));
    until(cx, "the new link asks", |_| {
        link_remote.times(Asked::Check) > before
    });
    assert!(!dialog_open(cx, window));
    open_runtime_menu(cx, window, &studio());
    assert_eq!(menu_lines(cx, window), MENU);
}

// ---- How a run ends: Connect, Cancel, a closed page, a quit ------------------

/// What a cancelled copy leaves, under the rows.
const CANCELLED_ENDING: &str = "The copy was cancelled. Nothing was stopped or replaced on build \
                                box. The copy, or a part of it, may be left in the daemon's folder \
                                there; the next copy tries to remove it first.";
/// The Connect row once its shell went.
fn not_followed() -> String {
    format!("Connect: done, {NOT_FOLLOWED_TEXT}")
}

/// Says [`PageEvent::CancelCopy`], as a click of Cancel that was on its way
/// when the button went would.
fn emit_cancel(cx: &mut TestAppContext, root: &Entity<AppRoot>) {
    let page = root.read_with(cx, |root, _| root.page().clone());
    page.update(cx, |_, cx| cx.emit(PageEvent::CancelCopy));
    cx.run_until_parked();
}

/// A machine with an older daemon running, whose Upgrade copies and
/// activates.
fn machine_to_upgrade() -> Arc<ScriptedRemote> {
    let scripted = machine(Ok(machine_check(
        DaemonFound::Found(older()),
        Some(a_daemon_running()),
    )));
    scripted.answer_running(vec![Ok(older())]);
    scripted.answer_copies(vec![Ok(())]);
    scripted.answer_activates(vec![Ok(a_daemon_running())]);
    scripted
}

/// A machine with this app's daemon running, whose Restart stops and starts
/// it.
fn machine_to_restart() -> Arc<ScriptedRemote> {
    let scripted = machine(Ok(machine_check(
        DaemonFound::Found(this()),
        Some(a_daemon_running()),
    )));
    scripted.answer_stops(vec![Ok(())]);
    scripted.answer_starts(vec![Ok(a_daemon_running())]);
    scripted
}

#[gpui_kit::test]
fn cancel_is_offered_during_the_copy_only_and_says_what_it_leaves(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    let scripted = machine_to_upgrade();
    let check = scripted.hold(Asked::CheckMachine);
    // Studio is open: its link is held for the run.
    allow_link_threads(cx);
    let (remote, _) = scripted_remote(&home, scripted.clone());
    let (shells, _) = offline_shells(&home, |_| vec![]);
    let list = machines_list(json!(STUDIO));
    let (window, root) = open_with(cx, &home, list, remote, shells, false);
    press(cx, window, "cmd-shift-o");

    choose(cx, window, &studio(), "Upgrade…");
    confirm(cx, window);
    let held = current_shell(cx, &root);
    until(cx, "the check runs", |cx| {
        row_names(cx, window)[1] == "Check the machine: running, 0 s"
    });
    assert!(
        !drawn(cx, window, CANCEL_COPY_ID),
        "no Cancel during the check"
    );
    // A cancel before the copy began changes nothing.
    emit_cancel(cx, &root);

    let copy = scripted.hold(Asked::Copy);
    check();
    until(cx, "the copy runs", |cx| drawn(cx, window, CANCEL_COPY_ID));
    assert_eq!(
        name(cx, window, CANCEL_COPY_ID),
        "Cancel the copy to build box"
    );
    assert!(
        row_names(cx, window)[2].starts_with("Copy the daemon: running, 0 of "),
        "{:?}",
        row_names(cx, window)
    );
    assert!(!drawn(cx, window, TRY_AGAIN_ID));
    assert!(!drawn(cx, window, PANEL_CLOSE_ID));
    assert_eq!(
        scripted.asked(),
        [Asked::CheckMachine, Asked::AskRunning, Asked::Copy]
    );

    // Cancel, reached with Tab and pressed with Enter, ends the copy, which
    // the inner machine still holds; a second one is ignored.
    tab_to(cx, window, CANCEL_COPY_ID);
    press(cx, window, "enter");
    assert!(
        !drawn(cx, window, CANCEL_COPY_ID),
        "Cancel goes as it is pressed"
    );
    // The button that had the focus is gone: the page takes it, so the
    // keyboard is still on the page.
    assert!(has_focus(cx, window, PAGE_ID));
    emit_cancel(cx, &root);
    until(cx, "the steps to end", |cx| ended(cx, window));
    let rows = row_names(cx, window);
    assert_eq!(rows[2], "Copy the daemon: failed, Cancelled.");
    assert_eq!(rows[3], "Start the daemon: pending");
    assert_eq!(label(cx, window, STEPS_ENDING_ID), CANCELLED_ENDING);
    assert!(!drawn(cx, window, CANCEL_COPY_ID));
    assert!(drawn(cx, window, TRY_AGAIN_ID));
    // The hold ended: Studio was opened again, and the row follows it.
    assert!(current_shell(cx, &root) != held);
    assert_eq!(open_id(cx, &root), studio());
    assert_eq!(rows[4], "Connect: done, Connected");
    // Nothing more was asked of the machine: no activation, no stop, no
    // start, neither now nor once its copy is let go.
    copy();
    cx.run_until_parked();
    assert_eq!(
        scripted.asked(),
        [Asked::CheckMachine, Asked::AskRunning, Asked::Copy]
    );
    open_runtime_menu(cx, window, &studio());
    assert_eq!(menu_lines(cx, window), MENU);
    press(cx, window, "escape");

    // Again, to the end: no Cancel while the daemon is started, and a
    // cancel that comes after the copy ended changes nothing and is not
    // said.
    let activate = scripted.hold(Asked::Activate);
    click(cx, window, TRY_AGAIN_ID);
    confirm(cx, window);
    until(cx, "the start runs", |cx| {
        row_names(cx, window)[3].starts_with("Start the daemon: running")
    });
    assert!(
        !drawn(cx, window, CANCEL_COPY_ID),
        "no Cancel during the start"
    );
    emit_cancel(cx, &root);
    activate();
    until_ended(cx, window, &scripted, 7);
    assert_eq!(
        scripted.asked()[3..],
        [
            Asked::CheckMachine,
            Asked::AskRunning,
            Asked::Copy,
            Asked::Activate
        ]
    );
    let rows = row_names(cx, window);
    assert!(
        rows[2].starts_with("Copy the daemon: done, ") && rows[2].ends_with(" MB"),
        "{rows:?}"
    );
    assert_eq!(rows[3], "Start the daemon: done");
    assert!(!drawn(cx, window, STEPS_ENDING_ID));
}

/// Cancel is drawn only once the copy has told how far it is: a copy with
/// nothing to copy is told as running and as done in two sends, and a frame
/// drawn between them shows no Cancel.
#[gpui_kit::test]
fn a_copy_with_nothing_to_copy_never_offers_cancel(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    // This app's daemon is there, and the one running answers older: an
    // Upgrade copies nothing and restarts it.
    let scripted = machine_to_restart();
    scripted.answer_running(vec![Ok(older())]);
    let stop = scripted.hold(Asked::Stop);
    let (window, root) = open(cx, &home, machines_list(Value::Null), &scripted);

    // The frames between the two sends, as the page draws them.
    let context = StepsContext {
        name: "build box".into(),
        ssh: studio_place(cx, &root),
        open: false,
        bundles: daemons_with_bundle(&home),
        expected: this(),
    };
    let page = root.read_with(cx, |root, _| root.page().clone());
    let now = cx.executor().now();
    let mut vm = steps_vm(InstallKind::Upgrade, "build box", false);
    let mut show = |cx: &mut TestAppContext, event: InstallEvent| {
        vm.apply(&context, &event, now);
        let vm = vm.clone();
        page.update(cx, |page, cx| page.show_steps(vm, cx));
        cx.run_until_parked();
    };
    show(cx, InstallEvent::Running(Step::Copy));
    assert_eq!(row_names(cx, window)[2], "Copy the daemon: running, 0 s");
    assert!(!drawn(cx, window, CANCEL_COPY_ID));
    show(
        cx,
        InstallEvent::Done(Step::Copy, StepNote::AlreadyInstalled),
    );
    assert_eq!(
        row_names(cx, window)[2],
        "Copy the daemon: done, Already installed"
    );
    assert!(!drawn(cx, window, CANCEL_COPY_ID));
    // A copy that told how far it is offers it.
    show(cx, InstallEvent::Running(Step::Copy));
    show(
        cx,
        InstallEvent::Progress {
            done: 31_000_000,
            total: 48_000_000,
        },
    );
    assert_eq!(
        row_names(cx, window)[2],
        "Copy the daemon: running, 31 of 48 MB · 0 s"
    );
    assert!(drawn(cx, window, CANCEL_COPY_ID));
    page.update(cx, |page, cx| page.close_panel(cx));

    // And the run itself: held at the stop that follows, the copy reads
    // done and no Cancel is drawn.
    choose(cx, window, &studio(), "Upgrade…");
    confirm(cx, window);
    until(cx, "the start runs", |cx| {
        row_names(cx, window)[3].starts_with("Start the daemon: running")
    });
    assert_eq!(
        row_names(cx, window)[2],
        "Copy the daemon: done, Already installed"
    );
    assert!(!drawn(cx, window, CANCEL_COPY_ID));
    stop();
    until_ended(cx, window, &scripted, 4);
    assert_eq!(
        scripted.asked(),
        [
            Asked::CheckMachine,
            Asked::AskRunning,
            Asked::Stop,
            Asked::Start
        ]
    );
    assert!(!drawn(cx, window, CANCEL_COPY_ID));
}

#[gpui_kit::test]
fn connect_follows_the_reopened_runtime(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    let scripted = machine_to_restart();
    // Studio is open, and its link does not get through.
    let link_remote = ScriptedRemote::new(scripted_config(None, None));
    link_remote.answer_checks(vec![Err(RemoteError::SshTimedOut)]);
    allow_link_threads(cx);
    let (remote, _) = scripted_remote(&home, scripted.clone());
    let shells = linked_shells(&home, link_remote.clone());
    let list = machines_list(json!(STUDIO));
    let (window, root) = open_with(cx, &home, list, remote, shells, false);
    press(cx, window, "cmd-shift-o");
    const WAITING: &str = "Connect: running, SSH to dev@build.example did not answer in time.";

    // A Restart of the open runtime: "Connect" is its last row, pending
    // while the steps run.
    let check = scripted.hold(Asked::CheckMachine);
    choose(cx, window, &studio(), "Restart daemon…");
    confirm(cx, window);
    let held = current_shell(cx, &root);
    until(cx, "the run's check", |_| {
        scripted.times(Asked::CheckMachine) == 1
    });
    let rows = row_names(cx, window);
    assert_eq!(rows.len(), 4, "{rows:?}");
    assert_eq!(rows[3], "Connect: pending");
    check();
    until_ended(cx, window, &scripted, 4);
    assert!(current_shell(cx, &root) != held, "Studio was opened again");
    // It runs while the new link connects, with what the link last said
    // and the time passed, and does not hold the page: the steps have
    // ended, and the menu is free.
    until(cx, "the new link's failure", |cx| {
        row_names(cx, window)[3] == format!("{WAITING} · 0 s")
    });
    assert_eq!(
        row_names(cx, window)[..3],
        ["Connect over SSH: done", MACHINE, "Start the daemon: done"]
    );
    cx.executor().advance_clock(Duration::from_secs(3));
    cx.run_until_parked();
    assert_eq!(row_names(cx, window)[3], format!("{WAITING} · 3 s"));
    assert!(drawn(cx, window, PANEL_CLOSE_ID));
    open_runtime_menu(cx, window, &studio());
    assert_eq!(menu_lines(cx, window), MENU);
    press(cx, window, "escape");

    // The new shell connects over HTTPS: done, with the path it took.
    let connect = |cx: &mut TestAppContext, path: Option<PathInUse>| {
        shell_state(cx, &root).update(cx, |state, cx| {
            state.dispatch(Action::DataPathChanged(path), cx);
            state.dispatch(Action::ConnectionChanged(Connection::Connected), cx);
        });
        cx.run_until_parked();
    };
    connect(
        cx,
        Some(PathInUse::Https {
            host: "build.example".into(),
            port: 7443,
        }),
    );
    assert_eq!(row_names(cx, window)[3], "Connect: done, HTTPS, port 7443");
    // Once connected, the row is no longer followed: a link that drops
    // later is the banner's to say.
    shell_state(cx, &root).update(cx, |state, cx| {
        state.dispatch(Action::ConnectionChanged(Connection::Reconnecting), cx)
    });
    cx.run_until_parked();
    assert_eq!(row_names(cx, window)[3], "Connect: done, HTTPS, port 7443");

    // Another run, whose new link stops because no daemon is installed
    // there: failed, with the link's sentence.
    link_remote.answer_checks(vec![Ok(check_report(DaemonFound::Missing, None))]);
    choose(cx, window, &studio(), "Restart daemon…");
    confirm(cx, window);
    until_ended(cx, window, &scripted, 8);
    until(cx, "the new link to stop", |cx| {
        row_names(cx, window)[3] == "Connect: failed, SmithAgents is not installed on build box."
    });

    // A third, and another Workspace is opened while "Connect" runs: the
    // shell it followed went, and the row says so.
    link_remote.answer_checks(vec![Err(RemoteError::SshTimedOut)]);
    choose(cx, window, &studio(), "Restart daemon…");
    confirm(cx, window);
    until_ended(cx, window, &scripted, 12);
    until(cx, "the new link's failure", |cx| {
        row_names(cx, window)[3].starts_with(WAITING)
    });
    open_workspace(cx, window, &root, &WorkspaceId::local());
    assert_eq!(open_id(cx, &root), WorkspaceId::local());
    assert_eq!(row_names(cx, window)[3], not_followed());

    // A Restart of a runtime of a Workspace that is not open, on a machine
    // the open one does not reach: no "Connect" row.
    choose(cx, window, &far(), "Restart daemon…");
    confirm(cx, window);
    until_ended(cx, window, &scripted, 16);
    assert_eq!(
        row_names(cx, window),
        ["Connect over SSH: done", MACHINE, "Start the daemon: done"]
    );

    // Studio again, and another Workspace is opened while its steps run:
    // nothing is opened again when they end, and the row says so.
    open_workspace(cx, window, &root, &studio());
    assert_eq!(open_id(cx, &root), studio());
    let check = scripted.hold(Asked::CheckMachine);
    choose(cx, window, &studio(), "Restart daemon…");
    confirm(cx, window);
    until(cx, "the run's check", |_| {
        scripted.times(Asked::CheckMachine) == 5
    });
    open_workspace(cx, window, &root, &WorkspaceId::local());
    assert_eq!(open_id(cx, &root), WorkspaceId::local());
    assert_eq!(row_names(cx, window)[3], "Connect: pending");
    let shell = current_shell(cx, &root);
    check();
    until_ended(cx, window, &scripted, 20);
    assert!(
        current_shell(cx, &root) == shell,
        "nothing was opened again"
    );
    assert_eq!(row_names(cx, window)[3], not_followed());
}

/// The "Connect" row reads what went wrong where the shell's banner reads
/// it, so the two never say two things; of a stop's sentence it takes the
/// first line only; and the same Workspace opened again is followed on,
/// never said to be another Workspace.
#[gpui_kit::test]
fn the_connect_row_reads_what_the_banner_reads(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    let scripted = machine_to_restart();
    allow_link_threads(cx);
    let (remote, _) = scripted_remote(&home, scripted.clone());
    // Studio's shells have no link: what went wrong is what this test says.
    const TIMED_OUT: &str = "SSH to dev@build.example did not answer in time.";
    let said = Rc::new(RefCell::new(LinkFailure::Other {
        message: TIMED_OUT.into(),
        kind: LinkErrorKind::Unreachable,
    }));
    let source = said.clone();
    let (mut offline, _) = offline_shells(&home, |_| vec![]);
    let shells: ShellFactory = Box::new(move |workspace, runtime, folder| {
        let source = source.clone();
        ShellOptions {
            model: ShellModel::new(),
            link_failure: Some(Rc::new(move || Some(source.borrow().clone()))),
            ..offline(workspace, runtime, folder)
        }
    });
    let list = machines_list(json!(STUDIO));
    let (window, root) = open_with(cx, &home, list, remote, shells, false);
    press(cx, window, "cmd-shift-o");

    choose(cx, window, &studio(), "Restart daemon…");
    confirm(cx, window);
    until_ended(cx, window, &scripted, 4);
    assert_eq!(
        row_names(cx, window)[3],
        format!("Connect: running, {TIMED_OUT} · 0 s")
    );

    // Studio opened again while "Connect" runs: no other Workspace was
    // opened, so the row does not say one was, and follows the new shell.
    let before = current_shell(cx, &root);
    cx.update_window(window.into(), |_, window, cx| {
        root.update(cx, |root, cx| root.reopen(window, cx))
    })
    .unwrap();
    cx.run_until_parked();
    assert!(current_shell(cx, &root) != before);
    assert_eq!(
        row_names(cx, window)[3],
        format!("Connect: running, {TIMED_OUT} · 0 s")
    );

    // The link stops for good, with a sentence of two lines after an empty
    // one: the banner says both, the row the first that holds something
    // (never an empty text), and neither holds a line break in a row's
    // name.
    *said.borrow_mut() = LinkFailure::Stopped {
        message: "\nThe daemon did not start on build box.\naddress already in use".into(),
        kind: LinkErrorKind::StartFailed,
    };
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();
    assert_eq!(
        row_names(cx, window)[3],
        "Connect: failed, The daemon did not start on build box."
    );
    press(cx, window, "escape");
    assert_eq!(
        banner_text(cx, window),
        "\nThe daemon did not start on build box.\naddress already in use"
    );
}

/// A run whose steps have ended while "Connect" still runs: closing the
/// panel, or another run on the page, ends the following, and the shell
/// connects on under it.
#[gpui_kit::test]
fn the_connect_row_goes_with_its_panel(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    let scripted = machine_to_restart();
    let link_remote = ScriptedRemote::new(scripted_config(None, None));
    link_remote.answer_checks(vec![Err(RemoteError::SshTimedOut)]);
    allow_link_threads(cx);
    let (remote, _) = scripted_remote(&home, scripted.clone());
    let shells = linked_shells(&home, link_remote.clone());
    let list = machines_list(json!(STUDIO));
    let (window, root) = open_with(cx, &home, list, remote, shells, false);
    press(cx, window, "cmd-shift-o");

    choose(cx, window, &studio(), "Restart daemon…");
    confirm(cx, window);
    until_ended(cx, window, &scripted, 4);
    until(cx, "Connect runs", |cx| {
        row_names(cx, window)[3].starts_with("Connect: running")
    });
    click(cx, window, PANEL_CLOSE_ID);
    assert!(!drawn(cx, window, STEPS_ID));
    // The shell connecting later brings no panel back.
    shell_state(cx, &root).update(cx, |state, cx| {
        state.dispatch(Action::ConnectionChanged(Connection::Connected), cx)
    });
    cx.run_until_parked();
    assert!(!drawn(cx, window, STEPS_ID));

    // A row's check takes the panel of steps whose "Connect" still runs:
    // the shell connecting later does not take it back.
    shell_state(cx, &root).update(cx, |state, cx| {
        state.dispatch(Action::ConnectionChanged(Connection::Reconnecting), cx)
    });
    choose(cx, window, &far(), "Restart daemon…");
    confirm(cx, window);
    until_ended(cx, window, &scripted, 8);
    choose(cx, window, &studio(), "Restart daemon…");
    confirm(cx, window);
    until_ended(cx, window, &scripted, 12);
    until(cx, "Connect runs", |cx| {
        row_names(cx, window)[3].starts_with("Connect: running")
    });
    choose(cx, window, &far(), "Check the machine");
    until_checked(cx, window);
    assert!(!drawn(cx, window, STEPS_ID));
    shell_state(cx, &root).update(cx, |state, cx| {
        state.dispatch(Action::ConnectionChanged(Connection::Connected), cx)
    });
    cx.run_until_parked();
    assert!(!drawn(cx, window, STEPS_ID));
    assert!(drawn(cx, window, CHECK_ID));
}

#[gpui_kit::test]
fn closing_the_page_leaves_the_run_going(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    let scripted = machine_to_upgrade();
    let copy = scripted.hold(Asked::Copy);
    let (window, root) = open(cx, &home, machines_list(Value::Null), &scripted);

    choose(cx, window, &studio(), "Upgrade…");
    confirm(cx, window);
    until(cx, "the copy runs", |cx| drawn(cx, window, CANCEL_COPY_ID));

    // Escape closes the page; the run goes on under it, to its end.
    press(cx, window, "escape");
    assert!(!root.read_with(cx, |root, _| root.page_shown()));
    assert_eq!(
        scripted.asked(),
        [Asked::CheckMachine, Asked::AskRunning, Asked::Copy]
    );
    copy();
    until(cx, "the run to go on", |_| scripted.asked().len() == 4);
    assert_eq!(scripted.asked()[3], Asked::Activate);

    // Shown again, the page shows the steps, all done, and is free.
    press(cx, window, "cmd-shift-o");
    until(cx, "the steps to end", |cx| ended(cx, window));
    let rows = row_names(cx, window);
    assert_eq!(rows.len(), 4, "{rows:?}");
    assert_eq!(rows[0], "Connect over SSH: done");
    assert_eq!(rows[1], MACHINE);
    assert!(
        rows[2].starts_with("Copy the daemon: done, ") && rows[2].ends_with(" MB"),
        "{rows:?}"
    );
    assert_eq!(rows[3], "Start the daemon: done");
    assert!(!drawn(cx, window, STEPS_ENDING_ID));
    assert!(!drawn(cx, window, CANCEL_COPY_ID));
    open_runtime_menu(cx, window, &studio());
    assert_eq!(menu_lines(cx, window), MENU);
}

#[gpui_kit::test]
fn quitting_during_a_run_ends_its_ssh_and_activates_nothing(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    let scripted = machine_to_upgrade();
    let release = scripted.hold(Asked::Copy);
    // Studio is open: the run holds its link.
    allow_link_threads(cx);
    let (remote, _) = scripted_remote(&home, scripted.clone());
    let (shells, _, built) = offline_shells_asked(&home, |_| vec![]);
    let list = machines_list(json!(STUDIO));
    let (window, root) = open_with(cx, &home, list, remote, shells, false);
    press(cx, window, "cmd-shift-o");

    // An Upgrade at "Copy the daemon".
    choose(cx, window, &studio(), "Upgrade…");
    confirm(cx, window);
    until(cx, "the copy runs", |cx| drawn(cx, window, CANCEL_COPY_ID));
    assert_eq!(
        scripted.asked(),
        [Asked::CheckMachine, Asked::AskRunning, Asked::Copy]
    );

    // The window closes, which shuts the root down: its runner is dropped
    // and the runner's thread joined before the root is gone.
    let gone = root.downgrade();
    drop(root);
    cx.update_window(window.into(), |_, window, _| window.remove_window())
        .unwrap();
    cx.run_until_parked();
    assert!(gone.upgrade().is_none(), "the root went with its window");

    // The run went with the runner: letting the copy go now reaches no
    // one, nothing was activated, stopped or started, and no shell was
    // built again.
    release();
    cx.run_until_parked();
    assert_eq!(
        scripted.times(Asked::Activate),
        0,
        "the run went with the runner"
    );
    assert_eq!(
        scripted.asked(),
        [Asked::CheckMachine, Asked::AskRunning, Asked::Copy]
    );
    assert_eq!(built.borrow().len(), 1, "nothing was opened again");
}

// ---- A new Workspace whose runtime is another machine ------------------------

/// Install's question for the new Workspace "Studio", whose runtime "build
/// box" is at dev@build.example: the module's sentence, written out.
const INSTALL_QUESTION: &str = "SmithAgents puts its daemon in ~/.smithagents on \
                                dev@build.example, unless this app's is there already, and \
                                starts it there. The daemon listens on port 7443 on every address \
                                there and keeps running after this app quits. This window's chat \
                                tabs of Studio close, and this app connects to the daemon there \
                                again when the steps end.";
/// The banner of the new Workspace's shell while its install holds its link.
const INSTALL_HELD: &str = "Installing on build box: this app connects to the daemon there again \
                            when the steps end.";

/// A list of Local alone, which nothing was opened from yet.
fn local_list() -> Value {
    json!({"version": 1, "last_opened": null,
        "workspaces": [{"id": "local", "name": "Local", "runtime": {"kind": "local"}}]})
}

/// The New form filled in for a Workspace `name` whose runtime `runtime` is
/// at `destination`, then `Create Workspace`.
fn create_with_another_machine_chosen(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    name: &str,
    runtime: &str,
    destination: &str,
) {
    new_ssh_form(cx, window);
    fill(cx, window, NAME_INPUT_ID, name);
    fill(cx, window, RUNTIME_NAME_INPUT_ID, runtime);
    fill(cx, window, DESTINATION_INPUT_ID, destination);
    click(cx, window, CREATE_ID);
}

/// What the open shell's banner says; `None` when it has none.
fn banner_of_the_open_shell(cx: &mut TestAppContext, root: &Entity<AppRoot>) -> Option<String> {
    shell_state(cx, root).read_with(cx, |state, _| state.banner().map(|banner| banner.text))
}

/// The Workspaces the list's file holds, by name.
fn saved_names(home: &Path) -> Vec<String> {
    let file: Value =
        serde_json::from_str(&fs::read_to_string(home.join(WORKSPACES_FILE)).unwrap()).unwrap();
    file["workspaces"]
        .as_array()
        .unwrap()
        .iter()
        .map(|workspace| workspace["name"].as_str().unwrap_or_default().to_owned())
        .collect()
}

#[gpui_kit::test]
fn a_new_workspace_whose_runtime_is_another_machine_asks_then_installs_then_connects(
    cx: &mut TestAppContext,
) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    let scripted = machine(Ok(machine_check(DaemonFound::Missing, None)));
    scripted.answer_copies(vec![Ok(())]);
    scripted.answer_activates(vec![Ok(a_daemon_running())]);
    let (window, root) = open(cx, &home, local_list(), &scripted);

    // Create saves the Workspace and opens it, as built: the page closes
    // over its shell. Then the question, and nothing asked of the machine.
    create_with_another_machine_chosen(cx, window, "Studio", "build box", "dev@build.example");
    let new = open_id(cx, &root);
    assert!(!new.is_local(), "created and opened");
    assert_eq!(saved_names(&home), ["Local", "Studio"]);
    assert!(!root.read_with(cx, |root, _| root.page_shown()));
    assert_eq!(
        question(cx, window),
        (
            "Install the daemon on build box?".to_owned(),
            INSTALL_QUESTION.to_owned()
        )
    );
    assert_eq!(name(cx, window, DAEMON_QUESTION_CONFIRM_ID), "Install");
    assert!(has_focus(cx, window, DAEMON_QUESTION_CANCEL_ID));
    assert_eq!(scripted.asked(), []);
    // Its link is its own until the person says yes: nothing holds it.
    assert_eq!(banner_of_the_open_shell(cx, &root), None);
    let opened = current_shell(cx, &root);

    // Install: the page shows the steps, and the new Workspace's link is
    // held off from here to their end.
    let check = scripted.hold(Asked::CheckMachine);
    confirm(cx, window);
    assert!(root.read_with(cx, |root, _| root.page_shown()));
    assert_eq!(label(cx, window, STEPS_TITLE_ID), "Installing on build box");
    assert_eq!(
        banner_of_the_open_shell(cx, &root).as_deref(),
        Some(INSTALL_HELD)
    );
    until(cx, "the check runs", |cx| {
        row_names(cx, window)[1] == "Check the machine: running, 0 s"
    });
    let rows = row_names(cx, window);
    assert_eq!(rows.len(), 5, "{rows:?}");
    assert_eq!(rows[4], "Connect: pending");
    assert!(!drawn(cx, window, STEPS_NOTE_ID), "no note while it runs");
    check();
    until_ended(cx, window, &scripted, 3);
    assert_eq!(
        scripted.asked(),
        [Asked::CheckMachine, Asked::Copy, Asked::Activate]
    );
    let rows = row_names(cx, window);
    assert_eq!(rows[0], "Connect over SSH: done");
    assert_eq!(rows[1], MACHINE);
    assert!(
        rows[2].starts_with("Copy the daemon: done, ") && rows[2].ends_with(" MB"),
        "{rows:?}"
    );
    assert_eq!(rows[3], "Start the daemon: done");
    // The new Workspace was opened again, and the row follows its shell.
    assert!(current_shell(cx, &root) != opened);
    assert_eq!(open_id(cx, &root), new);
    assert_eq!(rows[4], "Connect: done, Connected");
    assert_eq!(banner_of_the_open_shell(cx, &root), None);
    assert!(!drawn(cx, window, STEPS_ENDING_ID));
    assert!(!drawn(cx, window, TRY_AGAIN_ID));
    // The keyboard is on the page: Tab reaches the steps' Close.
    tab_to(cx, window, PANEL_CLOSE_ID);
    assert_eq!(
        name(cx, window, PANEL_CLOSE_ID),
        "Close: Installing on build box"
    );
    // Claude Code was found there: how to sign in, once.
    assert_eq!(
        name(cx, window, STEPS_NOTE_ID),
        "The agent programs there need a sign-in: Sign-ins, on the Workspace card, says how and \
         checks it. To sign in: ssh dev@build.example, then run claude."
    );

    // No other kind of run says it: a Restart of the same runtime, with
    // Claude Code found there all the same.
    scripted.answer_machine_checks(vec![Ok(machine_check(
        DaemonFound::Found(this()),
        Some(a_daemon_running()),
    ))]);
    scripted.answer_stops(vec![Ok(())]);
    scripted.answer_starts(vec![Ok(a_daemon_running())]);
    choose(cx, window, &new, "Restart daemon…");
    confirm(cx, window);
    until_ended(cx, window, &scripted, 7);
    assert_eq!(
        scripted.asked()[3..],
        [
            Asked::CheckMachine,
            Asked::AskRunning,
            Asked::Stop,
            Asked::Start
        ]
    );
    assert_eq!(row_names(cx, window)[1], MACHINE);
    assert!(!drawn(cx, window, STEPS_NOTE_ID));
}

/// The question after Create is the only way to an install: Cancel has the
/// focus, Enter and Escape are Cancel, and each leaves the new Workspace
/// saved and open, as built, with nothing asked of the machine.
#[gpui_kit::test]
fn cancelling_the_install_question_leaves_the_new_workspace_open(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    let scripted = machine(Ok(machine_check(DaemonFound::Missing, None)));
    let (window, root) = open(cx, &home, local_list(), &scripted);

    let mut made = vec!["Local".to_owned()];
    for (name, runtime, destination, key) in [
        ("Studio", "build box", "dev@build.example", Some("enter")),
        ("Lab", "spare box", "dev@spare.example", Some("escape")),
        ("Far", "far box", "dev@far.example", None),
    ] {
        create_with_another_machine_chosen(cx, window, name, runtime, destination);
        assert_eq!(
            question(cx, window).0,
            format!("Install the daemon on {runtime}?")
        );
        assert!(has_focus(cx, window, DAEMON_QUESTION_CANCEL_ID));
        match key {
            Some(key) => press(cx, window, key),
            None => click(cx, window, DAEMON_QUESTION_CANCEL_ID),
        }
        assert!(!dialog_open(cx, window));
        // Saved and open, the page closed over its shell, no steps.
        made.push(name.to_owned());
        assert_eq!(saved_names(&home), made);
        let open = open_id(cx, &root);
        let listed = root.read_with(cx, |root, _| root.list().get(&open).unwrap().name.clone());
        assert_eq!(listed, name);
        assert!(!root.read_with(cx, |root, _| root.page_shown()));
        assert!(!root.read_with(cx, |root, _| root.steps_under_way()));
        assert_eq!(banner_of_the_open_shell(cx, &root), None);
        press(cx, window, "cmd-shift-o");
        assert!(!drawn(cx, window, STEPS_ID));
    }
    cx.run_until_parked();
    assert_eq!(scripted.asked(), []);
}

#[gpui_kit::test]
fn a_failed_install_leaves_the_new_workspace_open_and_offers_try_again(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    // A machine where Claude Code is not found.
    let mut check = machine_check(DaemonFound::Missing, None);
    check.tools = Ok(Tools::default().with(
        Tool::Git,
        ToolFound {
            path: "/usr/bin/git".to_owned(),
            version_line: Some("git version 2.43.0".to_owned()),
        },
    ));
    let scripted = machine(Ok(check));
    scripted.answer_copies(vec![
        Err(RemoteError::CopyFailed {
            last_line: "tar: write error".into(),
        }),
        Ok(()),
    ]);
    scripted.answer_activates(vec![Ok(a_daemon_running())]);
    let (window, root) = open(cx, &home, local_list(), &scripted);

    create_with_another_machine_chosen(cx, window, "Studio", "build box", "dev@build.example");
    let new = open_id(cx, &root);
    let opened = current_shell(cx, &root);
    confirm(cx, window);
    until_ended(cx, window, &scripted, 2);
    assert_eq!(scripted.asked(), [Asked::CheckMachine, Asked::Copy]);

    // The Workspace is listed and open, opened again as the hold ended.
    assert_eq!(saved_names(&home), ["Local", "Studio"]);
    assert_eq!(open_id(cx, &root), new);
    assert!(current_shell(cx, &root) != opened);
    assert_eq!(
        row_names(cx, window),
        [
            "Connect over SSH: done",
            "Check the machine: done, Linux x86_64 · git 2.43.0",
            "Copy the daemon: failed, Copying the daemon to build box failed: tar: write error",
            "Start the daemon: pending",
            "Connect: done, Connected"
        ]
    );
    assert_eq!(
        label(cx, window, STEPS_ENDING_ID),
        "Nothing was stopped or replaced on build box. A part of the copy may be left in the \
         daemon's folder there; the next copy tries to remove it first."
    );
    assert!(!drawn(cx, window, STEPS_NOTE_ID));
    assert_eq!(
        name(cx, window, TRY_AGAIN_ID),
        "Try again: Installing on build box"
    );

    // Try again asks Install's question again, and runs nothing by itself.
    click(cx, window, TRY_AGAIN_ID);
    assert_eq!(
        question(cx, window),
        (
            "Install the daemon on build box?".to_owned(),
            INSTALL_QUESTION.to_owned()
        )
    );
    cx.run_until_parked();
    assert_eq!(scripted.asked().len(), 2);
    confirm(cx, window);
    until_ended(cx, window, &scripted, 5);
    assert_eq!(
        scripted.asked()[2..],
        [Asked::CheckMachine, Asked::Copy, Asked::Activate]
    );
    let rows = row_names(cx, window);
    assert_eq!(rows[3], "Start the daemon: done");
    assert_eq!(rows[4], "Connect: done, Connected");
    assert!(!drawn(cx, window, STEPS_ENDING_ID));
    // Claude Code was not found there: no note about signing in.
    assert!(!drawn(cx, window, STEPS_NOTE_ID));
}

#[gpui_kit::test]
fn create_with_another_machine_chosen_waits_for_an_operation_under_way(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    let scripted = machine(Ok(machine_check(DaemonFound::Missing, None)));
    let release = scripted.hold(Asked::CheckMachine);
    let (window, root) = open(cx, &home, studio_list(Value::Null), &scripted);

    // A row's check, held.
    choose(cx, window, &studio(), "Check the machine");
    until(cx, "the check runs", |cx| {
        drawn(cx, window, CHECK_RUNNING_ID)
    });

    // With "Another machine, over SSH" chosen, Create Workspace is disabled
    // under the line that says why: neither a click nor Enter in a field
    // creates anything.
    new_ssh_form(cx, window);
    fill(cx, window, NAME_INPUT_ID, "Lab");
    fill(cx, window, DESTINATION_INPUT_ID, "dev@spare.example");
    assert!(disabled(cx, window, CREATE_ID));
    assert_eq!(label(cx, window, FORM_BUSY_ID), ONE_OPERATION_TEXT);
    assert_eq!(ONE_OPERATION_TEXT, "Wait for the steps under way to end.");
    click(cx, window, CREATE_ID);
    click(cx, window, NAME_INPUT_ID);
    press(cx, window, "enter");
    assert_eq!(saved_names(&home), ["Local", "Studio"]);
    assert_eq!(open_id(cx, &root), WorkspaceId::local());
    assert!(!dialog_open(cx, window));
    assert!(drawn(cx, window, CREATE_ID), "the form stays");

    // With "This computer" chosen it is enabled, and creates as built: no
    // question follows.
    click(cx, window, WHERE_LOCAL_ID);
    assert!(!disabled(cx, window, CREATE_ID));
    assert!(!drawn(cx, window, FORM_BUSY_ID));
    click(cx, window, CREATE_ID);
    assert_eq!(saved_names(&home), ["Local", "Studio", "Lab"]);
    let lab = open_id(cx, &root);
    assert!(!lab.is_local() && lab != studio(), "created and opened");
    assert!(!dialog_open(cx, window));

    // A create for another machine that reaches the root all the same (the
    // form never sends one now) is saved and opened as built, and asks
    // nothing: the page says why.
    let page = root.read_with(cx, |root, _| root.page().clone());
    let mut far = studio_place(cx, &root);
    far.destination = Destination::parse("dev@far.example").unwrap();
    page.update(cx, |_, cx| {
        cx.emit(PageEvent::Create {
            name: "Far".into(),
            runtime_name: Some("far box".into()),
            place: Place::Ssh(far),
            isolation: None,
        })
    });
    cx.run_until_parked();
    assert_eq!(saved_names(&home), ["Local", "Studio", "Lab", "Far"]);
    assert!(open_id(cx, &root) != lab, "created and opened");
    assert!(!dialog_open(cx, window));
    assert!(root.read_with(cx, |root, _| root.page_shown()));
    assert_eq!(label(cx, window, OPERATION_ERROR_ID), ONE_OPERATION_TEXT);

    // The machine was asked for the one check, and nothing else.
    assert_eq!(scripted.asked(), [Asked::CheckMachine]);
    release();
    until_checked(cx, window);
    assert_eq!(scripted.asked(), [Asked::CheckMachine]);
    assert!(!dialog_open(cx, window));
}

/// A window that could not take the app home's lock installs nothing: its
/// Create saves and opens the new Workspace as built, asks no question, and
/// the page says why.
#[gpui_kit::test]
fn a_window_without_the_app_homes_lock_creates_and_asks_nothing(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    let scripted = machine(Ok(machine_check(DaemonFound::Missing, None)));
    let (window, root) = open(cx, &home, local_list(), &scripted);
    root.update(cx, |root, cx| root.lock_is(LockState::Unavailable, cx));
    cx.run_until_parked();

    create_with_another_machine_chosen(cx, window, "Studio", "build box", "dev@build.example");
    let new = open_id(cx, &root);
    assert!(!new.is_local(), "created and opened");
    assert_eq!(saved_names(&home), ["Local", "Studio"]);
    assert!(!dialog_open(cx, window), "no question");
    assert!(!root.read_with(cx, |root, _| root.steps_under_way()));
    assert!(root.read_with(cx, |root, _| root.page_shown()));
    assert_eq!(
        label(cx, window, OPERATION_ERROR_ID),
        "This window could not lock SmithAgents' folder on this computer, so it does not \
         install, upgrade, reinstall or restart: another window could be changing the same \
         daemon."
    );
    assert!(!drawn(cx, window, STEPS_ID));
    assert_eq!(banner_of_the_open_shell(cx, &root), None);
    cx.run_until_parked();
    assert_eq!(scripted.asked(), []);
}

/// A run that ends under the closed page because the daemon there did not
/// answer asks its second question over the shell. Confirmed there, the
/// page is shown on the steps of the run that question confirmed.
#[gpui_kit::test]
fn a_second_question_confirmed_under_a_closed_page_shows_the_page_on_its_steps(
    cx: &mut TestAppContext,
) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    let scripted = machine(Ok(machine_check(
        DaemonFound::Missing,
        Some(a_daemon_running()),
    )));
    scripted.answer_running(vec![Err(RemoteError::NotAnswering { in_a_row: 1 })]);
    scripted.answer_copies(vec![Ok(())]);
    scripted.answer_activates(vec![Ok(a_daemon_running())]);
    let release = scripted.hold(Asked::CheckMachine);
    let (window, root) = open(cx, &home, machines_list(Value::Null), &scripted);

    choose(cx, window, &studio(), "Reinstall daemon…");
    confirm(cx, window);
    until(cx, "the run's check", |_| {
        scripted.times(Asked::CheckMachine) == 1
    });

    // Escape closes the page while the steps run; the run ends under it,
    // and its second question is asked over the shell.
    press(cx, window, "escape");
    assert!(!root.read_with(cx, |root, _| root.page_shown()));
    release();
    until(cx, "the second question", |cx| {
        scripted.asked().len() == 2 && dialog_open(cx, window)
    });
    assert_eq!(scripted.asked(), [Asked::CheckMachine, Asked::AskRunning]);
    assert!(!root.read_with(cx, |root, _| root.page_shown()));
    assert_eq!(
        question(cx, window),
        (
            "Reinstall the daemon on build box?".to_owned(),
            format!("{NO_ANSWER} {}{LISTENS}", replaced("build box"))
        )
    );

    // Its own button: the page comes up over the shell, on the steps of
    // the run it confirmed, which goes on to its end.
    confirm(cx, window);
    assert!(root.read_with(cx, |root, _| root.page_shown()));
    assert_eq!(
        label(cx, window, STEPS_TITLE_ID),
        "Reinstalling the daemon on build box"
    );
    until_ended(cx, window, &scripted, 6);
    assert_eq!(
        scripted.asked()[2..],
        [
            Asked::CheckMachine,
            Asked::AskRunning,
            Asked::Copy,
            Asked::Activate
        ]
    );
    assert!(root.read_with(cx, |root, _| root.page_shown()));
    assert_eq!(row_names(cx, window)[0], "Connect over SSH: done");
    assert!(!dialog_open(cx, window));
}

// ---- The daemon's log ---------------------------------------------------------

/// The view's note, written out.
const LOG_NOTE: &str = "The daemon writes a secret's value it knows as [secret], except as the \
                        plugins guide's \"What masking cannot do\" says, and its log can name a \
                        secret's variable or command. This view also hides runs of 64 or more \
                        hex digits, and SmithAgents keeps none of these lines.";

/// A log of two lines, as the library hands it: one line it hid a run of
/// hex digits in.
fn two_lines() -> DaemonLog {
    DaemonLog {
        lines: vec!["started".into(), "[hidden]".into()],
        bytes: Some(10),
    }
}

/// `show_daemon_log` for the runtime of Workspace `id`, as the root is asked.
fn show_log(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    root: &Entity<AppRoot>,
    id: &WorkspaceId,
) -> Result<(), String> {
    cx.update_window(window.into(), |_, window, cx| {
        root.update(cx, |root, cx| {
            root.show_daemon_log(id, &runtime_of(id), window, cx)
        })
    })
    .unwrap()
}

/// How far the log's first line is below the top of its list, in pixels, on
/// a fresh frame: it shrinks as the list scrolls down.
fn first_line_at(cx: &mut TestAppContext, window: WindowHandle<Root>) -> f32 {
    let mut at = 0.;
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        let line = window.find(log_line_id(0)).bounds().top();
        let list = window.find(LOG_ID).bounds().top();
        at = f32::from(line - list);
    })
    .unwrap();
    at
}

#[gpui_kit::test]
fn show_daemon_log_shows_its_lines_and_its_promise(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    let scripted = machine(Ok(machine_check(
        DaemonFound::Found(this()),
        Some(a_daemon_running()),
    )));
    scripted.answer_logs(vec![Ok(two_lines())]);
    let release = scripted.hold(Asked::Log);
    let (window, root) = open(cx, &home, machines_list(Value::Null), &scripted);

    // The last item of the menu of a runtime on another machine. It asks no
    // question: it changes nothing there.
    open_runtime_menu(cx, window, &studio());
    assert_eq!(menu_lines(cx, window), MENU);
    assert_eq!(MENU.last(), Some(&"Show daemon log"));
    choose_in_menu(cx, window, "Show daemon log");
    assert!(!dialog_open(cx, window));
    until(cx, "the log's read", |_| scripted.times(Asked::Log) == 1);

    // While it is read: the title, and what is done with the time passed.
    assert_eq!(label(cx, window, LOG_TITLE_ID), "Daemon log of build box");
    assert_eq!(name(cx, window, LOG_READING_ID), "Show daemon log · 0 s");
    cx.executor().advance_clock(Duration::from_secs(3));
    cx.run_until_parked();
    assert_eq!(name(cx, window, LOG_READING_ID), "Show daemon log · 3 s");
    assert!(!drawn(cx, window, LOG_ID));
    assert!(!drawn(cx, window, PANEL_CLOSE_ID));
    assert!(root.read_with(cx, |root, _| root.log_read_under_way()));
    // It is the page's one operation meanwhile.
    open_runtime_menu(cx, window, &studio());
    assert_eq!(menu_lines(cx, window), busy_menu());
    press(cx, window, "escape");

    release();
    until(cx, "the log's lines", |cx| drawn(cx, window, LOG_ID));
    assert_eq!(scripted.asked(), [Asked::Log]);
    assert!(!root.read_with(cx, |root, _| root.log_read_under_way()));
    assert!(!drawn(cx, window, LOG_READING_ID));
    assert!(!drawn(cx, window, LOG_ERROR_ID));
    assert_eq!(label(cx, window, LOG_TITLE_ID), "Daemon log of build box");
    assert_eq!(
        name(cx, window, LOG_CAPTION_ID),
        "The last 2 lines of run/daemon.log."
    );
    assert_eq!(name(cx, window, LOG_NOTE_ID), LOG_NOTE);
    // Its lines as the library gave them, what it hid kept as it is.
    assert_eq!(name(cx, window, log_line_id(0)), "started");
    assert_eq!(name(cx, window, log_line_id(1)), "[hidden]");
    assert!(!drawn(cx, window, log_line_id(2)));

    // Close takes the panel, and its lines with it; the page is free.
    assert_eq!(
        name(cx, window, PANEL_CLOSE_ID),
        "Close: Daemon log of build box"
    );
    click(cx, window, PANEL_CLOSE_ID);
    for gone in [LOG_ID, LOG_TITLE_ID, LOG_CAPTION_ID, LOG_NOTE_ID] {
        assert!(!drawn(cx, window, gone), "{gone} went with the panel");
    }
    assert!(!drawn(cx, window, log_line_id(0)));
    assert!(root.read_with(cx, |root, _| root.page_shown()));
    open_runtime_menu(cx, window, &studio());
    assert_eq!(menu_lines(cx, window), MENU);
    cx.run_until_parked();
    assert_eq!(scripted.asked(), [Asked::Log]);
}

#[gpui_kit::test]
fn the_logs_lines_are_reached_and_read_by_the_keyboard(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    let scripted = machine(Ok(machine_check(
        DaemonFound::Found(this()),
        Some(a_daemon_running()),
    )));
    let mut lines = vec!["started".to_owned()];
    lines.extend((1..200).map(|n| format!("line {n}")));
    scripted.answer_logs(vec![Ok(DaemonLog {
        lines,
        bytes: Some(34_000_000),
    })]);
    // Studio is the open Workspace: its runtime's log is offered too.
    allow_link_threads(cx);
    let (remote, _) = scripted_remote(&home, scripted.clone());
    let (shells, _) = offline_shells(&home, |_| vec![]);
    let list = machines_list(json!(STUDIO));
    let (window, _root) = open_with(cx, &home, list, remote, shells, false);
    press(cx, window, "cmd-shift-o");

    // The runtime's menu: Enter on its button, Down to "Show daemon log",
    // Enter.
    tab_to(
        cx,
        window,
        runtime_menu_id(&studio(), &studio().to_string()),
    );
    press(cx, window, "enter");
    assert!(drawn(cx, window, "popup-menu"));
    let selected = |cx: &mut TestAppContext| {
        let mut chosen = false;
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            chosen = window
                .within("popup-menu")
                .find_by_label("Show daemon log")
                .selected()
                == Some(true);
        })
        .unwrap();
        chosen
    };
    for _ in 0..7 {
        if selected(cx) {
            break;
        }
        press(cx, window, "down");
    }
    assert!(selected(cx), "Down reaches Show daemon log");
    press(cx, window, "enter");
    assert!(!dialog_open(cx, window));
    until(cx, "the log's lines", |cx| drawn(cx, window, LOG_ID));
    assert_eq!(scripted.asked(), [Asked::Log]);
    assert_eq!(
        name(cx, window, LOG_CAPTION_ID),
        "The last 200 lines of run/daemon.log, which holds 34 MB in all."
    );

    // The panel took the focus: Tab reaches the lines, one stop, a list
    // named by the title, each line a list item whose name is its text.
    press(cx, window, "tab");
    assert!(has_focus(cx, window, LOG_ID));
    assert_eq!(name(cx, window, LOG_ID), "Daemon log of build box");
    let (mut lists, mut items) = (Vec::new(), 0);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        lists = window
            .within(PAGE_ID)
            .find_all_by_role(Role::List)
            .into_iter()
            .map(|list| list.label().unwrap_or_default().to_owned())
            .collect();
        items = window.within(LOG_ID).find_all_by_role(Role::ListItem).len();
    })
    .unwrap();
    assert!(
        lists.contains(&"Daemon log of build box".to_owned()),
        "{lists:?}"
    );
    assert_eq!(items, 200, "each line is a list item");
    assert_eq!(name(cx, window, log_line_id(0)), "started");
    assert_eq!(name(cx, window, log_line_id(199)), "line 199");

    // It opens at its end, on the newest lines: Down and End move nothing.
    let bottom = first_line_at(cx, window);
    assert!(bottom < 0., "the first line is scrolled away: {bottom}");
    press(cx, window, "down");
    assert_eq!(first_line_at(cx, window), bottom, "it opens at its end");
    press(cx, window, "end");
    assert_eq!(first_line_at(cx, window), bottom);
    // Home goes to the first line and End back to the last. A key held
    // with Cmd is not the list's: it scrolls nothing.
    press(cx, window, "home");
    let top = first_line_at(cx, window);
    assert!(top >= 0., "the first line is shown: {top}");
    press(cx, window, "cmd-end");
    assert_eq!(first_line_at(cx, window), top, "Cmd-End is the window's");
    press(cx, window, "end");
    assert_eq!(first_line_at(cx, window), bottom);
    press(cx, window, "cmd-home");
    assert_eq!(
        first_line_at(cx, window),
        bottom,
        "Cmd-Home is the window's"
    );
    press(cx, window, "home");
    assert_eq!(first_line_at(cx, window), top);

    // The arrow keys scroll it by a line, Page Down and Page Up by more,
    // and neither past its ends.
    press(cx, window, "up");
    assert_eq!(first_line_at(cx, window), top, "already at its top");
    press(cx, window, "down");
    let line_down = first_line_at(cx, window);
    assert!(line_down < top, "Down scrolls: {line_down} < {top}");
    press(cx, window, "pagedown");
    let page_down = first_line_at(cx, window);
    assert!(
        line_down - page_down > top - line_down,
        "Page Down scrolls further than Down: {page_down}, {line_down}, {top}"
    );
    press(cx, window, "pageup");
    assert_eq!(first_line_at(cx, window), line_down);
    press(cx, window, "up");
    assert_eq!(first_line_at(cx, window), top);
    for _ in 0..40 {
        press(cx, window, "pagedown");
    }
    assert_eq!(
        first_line_at(cx, window),
        bottom,
        "Page Down reaches its end"
    );
    press(cx, window, "down");
    assert_eq!(first_line_at(cx, window), bottom, "already at its end");
    assert!(has_focus(cx, window, LOG_ID), "the keys leave the focus");

    // One stop: the next Tab is Close, and Enter takes the panel away.
    press(cx, window, "tab");
    assert!(has_focus(cx, window, PANEL_CLOSE_ID));
    assert_eq!(
        name(cx, window, PANEL_CLOSE_ID),
        "Close: Daemon log of build box"
    );
    press(cx, window, "enter");
    assert!(!drawn(cx, window, LOG_ID));
    assert!(has_focus(cx, window, PAGE_ID));
    cx.run_until_parked();
    assert_eq!(scripted.asked(), [Asked::Log]);
}

#[gpui_kit::test]
fn a_failed_start_offers_its_log(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    let scripted = machine(Ok(machine_check(
        DaemonFound::Found(this()),
        Some(a_daemon_running()),
    )));
    scripted.answer_copies(vec![Ok(())]);
    scripted.answer_activates(vec![Err(RemoteError::DidNotStart {
        exit: Some(1),
        log: vec!["…".into(), "boom".into()],
    })]);
    scripted.answer_logs(vec![Ok(two_lines())]);
    let release = scripted.hold(Asked::Activate);
    let (window, root) = open(cx, &home, machines_list(Value::Null), &scripted);

    choose(cx, window, &studio(), "Reinstall daemon…");
    confirm(cx, window);
    // While "Start the daemon" runs, no row offers the log.
    until(cx, "the activation", |_| {
        scripted.times(Asked::Activate) == 1
    });
    assert!(!drawn(cx, window, STEPS_LOG_ID));
    release();
    until_ended(cx, window, &scripted, 4);
    assert_eq!(
        scripted.asked(),
        [
            Asked::CheckMachine,
            Asked::AskRunning,
            Asked::Copy,
            Asked::Activate
        ]
    );
    assert_eq!(
        row_names(cx, window)[3],
        "Start the daemon: failed, The daemon did not start on build box.\nboom"
    );
    assert_eq!(
        label(cx, window, STEPS_ENDING_ID),
        "The new daemon is in place on build box, and is not running."
    );

    // The failed row offers its daemon's log, once, named with the runtime.
    let mut offered = 0;
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        offered = window.find_all(STEPS_LOG_ID).len();
    })
    .unwrap();
    assert_eq!(offered, 1);
    assert_eq!(
        name(cx, window, STEPS_LOG_ID),
        "Show daemon log of build box"
    );
    assert!(!disabled(cx, window, STEPS_LOG_ID));

    // Pressed, it reads the log once and shows it in the steps' place; the
    // panel has the focus, so Tab reaches the lines.
    click(cx, window, STEPS_LOG_ID);
    until(cx, "the log's lines", |cx| drawn(cx, window, LOG_ID));
    assert_eq!(scripted.times(Asked::Log), 1);
    assert_eq!(scripted.asked()[4..], [Asked::Log]);
    assert!(!drawn(cx, window, STEPS_ID));
    assert!(!drawn(cx, window, STEPS_LOG_ID));
    assert!(!dialog_open(cx, window));
    assert_eq!(label(cx, window, LOG_TITLE_ID), "Daemon log of build box");
    assert_eq!(
        name(cx, window, LOG_CAPTION_ID),
        "The last 2 lines of run/daemon.log."
    );
    assert_eq!(name(cx, window, LOG_NOTE_ID), LOG_NOTE);
    assert_eq!(name(cx, window, log_line_id(0)), "started");
    assert_eq!(name(cx, window, log_line_id(1)), "[hidden]");
    press(cx, window, "tab");
    assert!(has_focus(cx, window, LOG_ID));

    // Close returns to the steps: the log and its lines go, and the failed
    // row, the ending, its own log button and Try again are as they were.
    let steps_are_back = |cx: &mut TestAppContext| {
        assert!(!drawn(cx, window, LOG_ID));
        assert!(!drawn(cx, window, LOG_TITLE_ID));
        assert!(!drawn(cx, window, LOG_ERROR_ID));
        assert!(!drawn(cx, window, log_line_id(0)));
        assert_eq!(
            label(cx, window, STEPS_TITLE_ID),
            "Reinstalling the daemon on build box"
        );
        assert_eq!(
            row_names(cx, window)[3],
            "Start the daemon: failed, The daemon did not start on build box.\nboom"
        );
        assert_eq!(
            label(cx, window, STEPS_ENDING_ID),
            "The new daemon is in place on build box, and is not running."
        );
        assert!(drawn(cx, window, STEPS_LOG_ID));
        assert_eq!(
            name(cx, window, TRY_AGAIN_ID),
            "Try again: Reinstalling the daemon on build box"
        );
        assert_eq!(
            name(cx, window, PANEL_CLOSE_ID),
            "Close: Reinstalling the daemon on build box"
        );
    };
    click(cx, window, PANEL_CLOSE_ID);
    steps_are_back(cx);
    assert!(root.read_with(cx, |root, _| root.page_shown()));
    // The steps' panel has the focus: Tab reaches the row's log button.
    press(cx, window, "tab");
    assert!(has_focus(cx, window, STEPS_LOG_ID));

    // A read that fails is closed onto the steps too.
    scripted.answer_logs(vec![Err(RemoteError::SshTimedOut)]);
    click(cx, window, STEPS_LOG_ID);
    until(cx, "the failure", |cx| drawn(cx, window, LOG_ERROR_ID));
    assert_eq!(
        name(cx, window, LOG_ERROR_ID),
        "SSH to dev@build.example did not answer in time."
    );
    assert!(!drawn(cx, window, STEPS_ID));
    assert_eq!(scripted.asked()[4..], [Asked::Log, Asked::Log]);
    click(cx, window, PANEL_CLOSE_ID);
    steps_are_back(cx);

    // Try again asks the run's question again, and by itself runs nothing.
    click(cx, window, TRY_AGAIN_ID);
    assert_eq!(
        question(cx, window).0,
        "Reinstall the daemon on build box?".to_owned()
    );
    cancel(cx, window);
    steps_are_back(cx);

    // The steps' own Close takes them away for good: nothing is aside.
    click(cx, window, PANEL_CLOSE_ID);
    assert!(!drawn(cx, window, STEPS_ID));
    assert!(!drawn(cx, window, LOG_TITLE_ID));
    cx.run_until_parked();
    assert_eq!(scripted.asked().len(), 6);
}

/// A log read from a runtime's menu while steps that ended are shown takes
/// their place for good: its Close returns to the page, not to them.
#[gpui_kit::test]
fn a_log_from_the_menu_is_closed_onto_the_page(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    let scripted = machine(Ok(machine_check(
        DaemonFound::Found(this()),
        Some(a_daemon_running()),
    )));
    scripted.answer_copies(vec![Ok(())]);
    scripted.answer_activates(vec![Err(RemoteError::DidNotStart {
        exit: Some(1),
        log: vec!["boom".into()],
    })]);
    scripted.answer_logs(vec![Ok(two_lines())]);
    let (window, root) = open(cx, &home, machines_list(Value::Null), &scripted);

    choose(cx, window, &studio(), "Reinstall daemon…");
    confirm(cx, window);
    until_ended(cx, window, &scripted, 4);
    assert!(drawn(cx, window, STEPS_LOG_ID));

    choose(cx, window, &studio(), "Show daemon log");
    until(cx, "the log's lines", |cx| drawn(cx, window, LOG_ID));
    assert!(!drawn(cx, window, STEPS_ID));
    click(cx, window, PANEL_CLOSE_ID);
    assert!(!drawn(cx, window, LOG_ID));
    assert!(!drawn(cx, window, STEPS_ID));
    assert!(!drawn(cx, window, TRY_AGAIN_ID));
    assert!(root.read_with(cx, |root, _| root.page_shown()));
    cx.run_until_parked();
    assert_eq!(scripted.asked().len(), 5);
}

/// Reading the log is one operation of the page, as a check is: refused
/// while another runs, and another refused while it runs. It changes
/// nothing, so a window that does not hold the app home's lock reads it
/// too.
#[gpui_kit::test]
fn reading_the_log_is_one_operation_and_needs_no_lock(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    let scripted = machine(Ok(machine_check(
        DaemonFound::Found(this()),
        Some(a_daemon_running()),
    )));
    scripted.answer_logs(vec![Ok(two_lines())]);
    let release = scripted.hold(Asked::Log);
    allow_link_threads(cx);
    let (remote, _) = scripted_remote(&home, scripted.clone());
    let (shells, _) = offline_shells(&home, |_| vec![]);
    // Another app process holds the app home.
    let (window, root) = open_with(cx, &home, machines_list(Value::Null), remote, shells, true);
    press(cx, window, "cmd-shift-o");

    // The items that change a machine are disabled under their line; the
    // log's is not.
    open_runtime_menu(cx, window, &studio());
    let lines = menu_lines(cx, window);
    assert!(
        lines.ends_with(&[
            RUNS_ELSEWHERE_TEXT.to_owned(),
            "Upgrade…".to_owned(),
            "Restart daemon…".to_owned(),
            "Reinstall daemon…".to_owned(),
            "Show daemon log".to_owned(),
        ]),
        "{lines:?}"
    );
    choose_in_menu(cx, window, "Show daemon log");
    until(cx, "the log's read", |_| scripted.times(Asked::Log) == 1);
    assert!(drawn(cx, window, LOG_READING_ID));

    // While it is read, nothing else begins: a check, a second read (from
    // the root, and from the page as a menu left open over it would ask).
    let target = CheckTarget::Listed {
        workspace: studio(),
        runtime: studio_runtime(),
    };
    let checked = cx
        .update_window(window.into(), |_, window, cx| {
            root.update(cx, |root, cx| root.run_check(target.clone(), window, cx))
        })
        .unwrap();
    assert_eq!(checked, Err(ONE_OPERATION_TEXT.into()));
    assert_eq!(
        show_log(cx, window, &root, &studio()),
        Err(ONE_OPERATION_TEXT.into())
    );
    let page = root.read_with(cx, |root, _| root.page().clone());
    page.update(cx, |_, cx| {
        cx.emit(PageEvent::ShowLog {
            workspace: studio(),
            runtime: studio_runtime(),
        })
    });
    cx.run_until_parked();
    assert_eq!(
        label(cx, window, OPERATION_ERROR_ID),
        "Wait for the steps under way to end."
    );
    // Its item is disabled meanwhile, under the line that says why.
    open_runtime_menu(cx, window, &studio());
    assert!(menu_lines(cx, window).contains(&"Wait for the steps under way to end.".to_owned()));
    choose_in_menu(cx, window, "Show daemon log");
    assert!(
        drawn(cx, window, "popup-menu"),
        "a disabled item does nothing"
    );
    press(cx, window, "escape");
    cx.run_until_parked();
    assert_eq!(scripted.asked(), [Asked::Log]);

    release();
    until(cx, "the log's lines", |cx| drawn(cx, window, LOG_ID));
    assert!(!drawn(cx, window, OPERATION_ERROR_ID));
    click(cx, window, PANEL_CLOSE_ID);

    // While a check runs, the log is not read.
    let release = scripted.hold(Asked::CheckMachine);
    choose(cx, window, &studio(), "Check the machine");
    until(cx, "the check runs", |_| {
        scripted.times(Asked::CheckMachine) == 1
    });
    assert_eq!(
        show_log(cx, window, &root, &studio()),
        Err(ONE_OPERATION_TEXT.into())
    );
    assert!(!drawn(cx, window, LOG_TITLE_ID));
    release();
    until_checked(cx, window);
    assert_eq!(scripted.asked(), [Asked::Log, Asked::CheckMachine]);

    // A runtime on this computer has no log to read here, and one no
    // longer listed is said so; neither asks the machine anything.
    assert_eq!(show_log(cx, window, &root, &WorkspaceId::local()), Ok(()));
    assert!(!root.read_with(cx, |root, _| root.log_read_under_way()));
    assert_eq!(
        cx.update_window(window.into(), |_, window, cx| {
            root.update(cx, |root, cx| {
                root.show_daemon_log(&studio(), &runtime_of(&far()), window, cx)
            })
        })
        .unwrap(),
        Err("That runtime is no longer in the list.".into())
    );
    cx.run_until_parked();
    assert_eq!(scripted.asked(), [Asked::Log, Asked::CheckMachine]);
}

/// A read that fails says why in the lines' place, with the module's
/// sentence; one that ends without an answer says so. A log is kept only
/// while the page shows it: the page closed, its lines go, and a read that
/// ends under the closed page keeps none.
#[gpui_kit::test]
fn a_log_that_cannot_be_read_says_why_and_a_closed_page_keeps_no_line(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    let scripted = machine(Ok(machine_check(
        DaemonFound::Found(this()),
        Some(a_daemon_running()),
    )));
    scripted.answer_logs(vec![Err(RemoteError::SshTimedOut), Ok(two_lines())]);
    let (window, root) = open(cx, &home, machines_list(Value::Null), &scripted);

    // SSH's own failure: its sentence, and neither a caption, a note nor a
    // line.
    choose(cx, window, &studio(), "Show daemon log");
    until(cx, "the failure", |cx| drawn(cx, window, LOG_ERROR_ID));
    assert_eq!(label(cx, window, LOG_TITLE_ID), "Daemon log of build box");
    assert_eq!(
        name(cx, window, LOG_ERROR_ID),
        "SSH to dev@build.example did not answer in time."
    );
    for absent in [LOG_ID, LOG_CAPTION_ID, LOG_NOTE_ID, LOG_READING_ID] {
        assert!(!drawn(cx, window, absent), "{absent} is not drawn");
    }
    assert_eq!(
        name(cx, window, PANEL_CLOSE_ID),
        "Close: Daemon log of build box"
    );
    // The page closed and shown again: a failure holds no line, and stays.
    press(cx, window, "escape");
    assert!(!root.read_with(cx, |root, _| root.page_shown()));
    press(cx, window, "cmd-shift-o");
    assert!(drawn(cx, window, LOG_ERROR_ID));

    // Read again, it shows its lines. The page closed: they go with it.
    choose(cx, window, &studio(), "Show daemon log");
    until(cx, "the log's lines", |cx| drawn(cx, window, LOG_ID));
    assert_eq!(scripted.asked(), [Asked::Log, Asked::Log]);
    press(cx, window, "escape");
    assert!(!root.read_with(cx, |root, _| root.page_shown()));
    press(cx, window, "cmd-shift-o");
    assert!(!drawn(cx, window, LOG_TITLE_ID));
    assert!(!drawn(cx, window, LOG_ID));
    assert!(!drawn(cx, window, log_line_id(0)));

    // A read that ends under the closed page keeps no line either: the
    // page shown again shows none, and is free.
    let release = scripted.hold(Asked::Log);
    choose(cx, window, &studio(), "Show daemon log");
    until(cx, "the log's read", |_| scripted.times(Asked::Log) == 3);
    press(cx, window, "escape");
    assert!(root.read_with(cx, |root, _| root.log_read_under_way()));
    release();
    until(cx, "the read to end", |cx| {
        !root.read_with(cx, |root, _| root.log_read_under_way())
    });
    press(cx, window, "cmd-shift-o");
    assert!(!drawn(cx, window, LOG_TITLE_ID));
    assert!(!drawn(cx, window, LOG_ID));
    open_runtime_menu(cx, window, &studio());
    assert_eq!(menu_lines(cx, window), MENU);
    press(cx, window, "escape");

    // The scripted machine has no answer for the next read, so its work
    // panics on the runner's thread: the read ended without an answer.
    scripted.answer_logs(vec![]);
    choose(cx, window, &studio(), "Show daemon log");
    until(cx, "the ending without an answer", |cx| {
        drawn(cx, window, LOG_ERROR_ID)
    });
    assert_eq!(
        name(cx, window, LOG_ERROR_ID),
        "The read of the daemon log of build box ended without an answer. Nothing was changed \
         there."
    );
    assert!(!drawn(cx, window, LOG_ID));
    click(cx, window, PANEL_CLOSE_ID);
    assert!(!drawn(cx, window, LOG_ERROR_ID));
    assert_eq!(scripted.times(Asked::Log), 4);
    assert_eq!(scripted.times(Asked::CheckMachine), 0);
}

/// With "Another machine, over SSH" chosen, Create Workspace waits for any
/// operation of the page: a log's read and steps under way, as a check.
#[gpui_kit::test]
fn create_with_another_machine_chosen_waits_for_a_logs_read_and_for_steps(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    let scripted = machine(Ok(machine_check(
        DaemonFound::Found(this()),
        Some(a_daemon_running()),
    )));
    scripted.answer_stops(vec![Ok(())]);
    scripted.answer_starts(vec![Ok(a_daemon_running())]);
    scripted.answer_logs(vec![Ok(two_lines())]);
    let release = scripted.hold(Asked::Log);
    let (window, root) = open(cx, &home, studio_list(Value::Null), &scripted);

    // A log's read, held.
    choose(cx, window, &studio(), "Show daemon log");
    until(cx, "the log's read", |_| scripted.times(Asked::Log) == 1);
    new_ssh_form(cx, window);
    fill(cx, window, NAME_INPUT_ID, "Lab");
    fill(cx, window, DESTINATION_INPUT_ID, "dev@spare.example");
    assert!(disabled(cx, window, CREATE_ID));
    assert_eq!(
        label(cx, window, FORM_BUSY_ID),
        "Wait for the steps under way to end."
    );
    click(cx, window, CREATE_ID);
    click(cx, window, NAME_INPUT_ID);
    press(cx, window, "enter");
    assert_eq!(saved_names(&home), ["Local", "Studio"]);
    assert!(!dialog_open(cx, window));
    release();
    until(cx, "the log's lines", |cx| drawn(cx, window, LOG_ID));
    assert!(!disabled(cx, window, CREATE_ID));
    assert!(!drawn(cx, window, FORM_BUSY_ID));

    // Steps under way, held at their check.
    let release = scripted.hold(Asked::CheckMachine);
    choose(cx, window, &studio(), "Restart daemon…");
    confirm(cx, window);
    until(cx, "the run's check", |_| {
        scripted.times(Asked::CheckMachine) == 1
    });
    assert!(root.read_with(cx, |root, _| root.steps_under_way()));
    assert!(disabled(cx, window, CREATE_ID));
    assert_eq!(
        label(cx, window, FORM_BUSY_ID),
        "Wait for the steps under way to end."
    );
    click(cx, window, CREATE_ID);
    click(cx, window, NAME_INPUT_ID);
    press(cx, window, "enter");
    assert_eq!(saved_names(&home), ["Local", "Studio"]);
    assert_eq!(open_id(cx, &root), WorkspaceId::local());
    assert!(!dialog_open(cx, window));
    assert!(drawn(cx, window, CREATE_ID), "the form stays");
    release();
    until_ended(cx, window, &scripted, 5);
    assert!(!disabled(cx, window, CREATE_ID));
    assert_eq!(
        scripted.asked(),
        [
            Asked::Log,
            Asked::CheckMachine,
            Asked::AskRunning,
            Asked::Stop,
            Asked::Start
        ]
    );
    assert_eq!(saved_names(&home), ["Local", "Studio"]);
}
