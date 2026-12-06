//! What the root logs when the app quits while steps run on a runtime's
//! machine: that the steps ended because the window closed, with the
//! Workspace's and the runtime's id and the kind, and never a name, a
//! destination or a folder. Headless (`#[gpui_kit::test]`): no real window,
//! no daemon, no `ssh` (a scripted `Remote`). The app home is a scratch
//! folder.
//!
//! A test binary of its own, with one test, for the reason
//! `start_page_log.rs` gives: a log line a test of another binary reads
//! without a subscriber could be lost to this one.
//!
//! Kit names are imported one by one: with `test-support` on, a glob import
//! would bring in GPUI's `test` attribute and shadow the built-in `#[test]`.

mod common;

use common::page::{choose_in_menu, click, drawn, open_menu_of, open_with, press, until};
use common::remote::{scripted_config, Asked, ScriptedRemote};
use common::root::{offline_shells_asked, scripted_remote};
use common::ui::allow_link_threads;
use gpui_kit::TestAppContext;
use serde_json::json;
use smithagents_app::views::workspaces::{CANCEL_COPY_ID, DAEMON_QUESTION_CONFIRM_ID};
use smithagents_app::workspaces::WorkspaceId;
use smithagents_client::remote::DaemonFound;
use smithagents_core::daemon::{DaemonInfo, DaemonToken, DaemonVersion};
use smithagents_test_support::{log_capture, machine_check};

/// Lab's id in the list this test writes.
const LAB: &str = "8c3d4e5f-6a7b-4c8d-9e0f-1a2b3c4d5e6f";
/// The id of Lab's runtime.
const LAB_RUNTIME: &str = "0d3f8a52-9a4e-4f1b-8c2d-5e6f7a8b9c0e";

#[gpui_kit::test]
fn quitting_during_a_run_logs_that_the_window_closed_and_no_name(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    let (_log, captured) = log_capture();
    allow_link_threads(cx);

    // Lab is open, and every word the owner typed is marked "logged". An
    // older daemon runs on its runtime's machine: an Upgrade copies.
    let list = json!({"version": 1, "last_opened": LAB,
        "workspaces": [
            {"id": "local", "name": "Local", "runtime": {"kind": "local"}},
            {"id": LAB, "name": "logged workspace name", "runtime": {
                "id": LAB_RUNTIME, "kind": "ssh", "name": "logged runtime name",
                "destination": "dev@logged-host.example", "port": null,
                "home": "~/logged-folder", "data_path": "auto", "https_port": 7443,
                "https_listen": "0.0.0.0", "https_address": null}}]});
    let this = DaemonVersion::this_build();
    let older = DaemonVersion {
        protocol: this.protocol - 1,
        ..this
    };
    let running = DaemonInfo {
        pid: 4242,
        port: 7000,
        token: DaemonToken::new("a-token"),
        version: "0.2.0".to_owned(),
        tls: None,
    };
    let scripted = ScriptedRemote::new(scripted_config(None, None));
    scripted.answer_machine_checks(vec![Ok(machine_check(
        DaemonFound::Found(older.clone()),
        Some(running.clone()),
    ))]);
    scripted.answer_running(vec![Ok(older)]);
    scripted.answer_copies(vec![Ok(())]);
    scripted.answer_activates(vec![Ok(running)]);
    let release = scripted.hold(Asked::Copy);
    let (remote, _) = scripted_remote(&home, scripted.clone());
    let (shells, _, built) = offline_shells_asked(&home, |_| vec![]);
    let (window, root) = open_with(cx, &home, list, remote, shells, false);
    press(cx, window, "cmd-shift-o");

    // An Upgrade of the open runtime, at "Copy the daemon": its link is
    // held.
    let lab = WorkspaceId::parse(LAB).unwrap();
    open_menu_of(cx, window, &lab, LAB_RUNTIME);
    choose_in_menu(cx, window, "Upgrade…");
    click(cx, window, DAEMON_QUESTION_CONFIRM_ID);
    until(cx, "the copy runs", |cx| drawn(cx, window, CANCEL_COPY_ID));
    assert_eq!(
        scripted.asked(),
        [Asked::CheckMachine, Asked::AskRunning, Asked::Copy]
    );
    assert!(!captured.text().contains("because the window closed"));
    assert!(root.read_with(cx, |root, _| root.steps_under_way()));

    // The app quits with the window open: the root shuts down, its runner
    // is dropped and the runner's thread joined.
    cx.quit();
    // The root, which this test still holds, keeps no steps: they ended
    // with the window, so nothing of them is left to end later.
    assert!(!root.read_with(cx, |root, _| root.steps_under_way()));
    drop(root);

    // The run went with the runner, and nothing was opened again or asked.
    release();
    cx.run_until_parked();
    assert_eq!(
        scripted.asked(),
        [Asked::CheckMachine, Asked::AskRunning, Asked::Copy],
        "nothing was activated, stopped or started"
    );
    assert_eq!(built.borrow().len(), 1, "no shell was built again");

    // The capture works: the root's own lines are in it, with the ids.
    let log = captured.text();
    for line in [
        "running steps on a runtime's machine",
        "holding the open Workspace's link off",
        "the steps ended because the window closed",
    ] {
        assert!(log.contains(line), "{line} in:\n{log}");
    }
    assert!(log.contains(LAB), "the Workspace's id in:\n{log}");
    assert!(log.contains(LAB_RUNTIME), "the runtime's id in:\n{log}");
    assert!(log.contains("Upgrade"), "the kind in:\n{log}");
    // The run ended once, by the window: no other ending is logged for it.
    assert!(!log.contains("ended without an answer"), "{log}");
    assert!(!log.contains("the steps failed"), "{log}");
    assert!(!log.contains("opening the Workspace again"), "{log}");
    // And nothing the owner typed is.
    assert!(!log.to_lowercase().contains("logged"), "{log}");
}
