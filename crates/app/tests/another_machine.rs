//! The start page's operations on another machine: "Check the machine" from
//! the New form and from a runtime's row, the page's panel, and one
//! operation at a time. Headless (`#[gpui_kit::test]`): no real window, no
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

use std::cell::Cell;
use std::fs;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use common::page::{
    choose_in_menu, click, disabled, drawn, fill, has_focus, label, menu_lines, name, open_id,
    open_runtime_menu, open_with, press, until,
};
use common::remote::{scripted_config, Asked, ScriptedRemote};
use common::root::{offline_shells, scripted_remote};
use common::ui::allow_link_threads;
use gpui_kit::base::Root;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AppContext as _, Entity, Role, TestAppContext, WindowHandle};
use serde_json::{json, Value};
use smithagents_app::app_root::AppRoot;
use smithagents_app::check_vm::{CheckTarget, EDIT_ON_OPEN_TEXT, ONE_OPERATION_TEXT};
use smithagents_app::views::workspaces::{
    check_line_id, runtime_menu_id, ADDRESS_INPUT_ID, CANCEL_FORM_ID, CHECK_AGAIN_ID,
    CHECK_BUTTON_ID, CHECK_ID, CHECK_RUNNING_ID, CHECK_TITLE_ID, CREATE_ID, DESTINATION_ERROR_ID,
    DESTINATION_INPUT_ID, FORM_BUSY_ID, HOME_INPUT_ID, NAME_INPUT_ID, NEW_WORKSPACE_ID,
    PANEL_CLOSE_ID, RUNTIME_NAME_INPUT_ID, WHERE_SSH_ID,
};
use smithagents_app::views::workspaces::{
    PageEvent, CONNECTION_FORWARD_ID, NAME_ERROR_ID, OPERATION_ERROR_ID, WHERE_LOCAL_ID,
};
use smithagents_app::workspace_vm::{remote_failure_text, DESTINATION_INVALID};
use smithagents_app::workspaces::{Place, RuntimeId, SshRuntime, WorkspaceId, WORKSPACES_FILE};
use smithagents_client::remote::{BinFolder, DaemonFound, Destination, MachineCheck, RemoteError};
use smithagents_core::daemon::{DaemonInfo, DaemonToken};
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
    assert!(
        menu_lines(cx, window).starts_with(&["Edit…".to_owned(), "Check the machine".to_owned()])
    );
    assert_eq!(menu_lines(cx, window), ["Edit…", "Check the machine"]);
    // A runtime on this computer has none of them.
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
    assert_eq!(
        menu_lines(cx, window),
        ["Edit…", ONE_OPERATION_TEXT, "Check the machine"]
    );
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
    assert_eq!(menu_lines(cx, window), ["Edit…", "Check the machine"]);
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
    assert_eq!(menu_lines(cx, window), ["Edit…", "Check the machine"]);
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
    assert_eq!(menu_lines(cx, window), ["Edit…", "Check the machine"]);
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
    tab_to(cx, window, runtime_menu_id(&studio(), 0));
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
