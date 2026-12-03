//! What the root logs while it checks a machine: a Workspace's and a
//! runtime's id and fixed words, never a name, a destination, a folder, a
//! line of the check or ssh's last line. Headless (`#[gpui_kit::test]`): no
//! real window, no daemon, no `ssh` (a scripted `Remote`). The app home is a
//! scratch folder.
//!
//! A test binary of its own, with one test, for the reason
//! `start_page_log.rs` gives: a log line a test of another binary reads
//! without a subscriber could be lost to this one.
//!
//! Kit names are imported one by one: with `test-support` on, a glob import
//! would bring in GPUI's `test` attribute and shadow the built-in `#[test]`.

mod common;

use common::page::{
    choose_in_menu, click, drawn, fill, open_runtime_menu, open_with, press, until,
};
use common::remote::{scripted_config, Asked, ScriptedRemote};
use common::root::{offline_shells, scripted_remote};
use common::ui::allow_link_threads;
use gpui_kit::TestAppContext;
use serde_json::json;
use smithagents_app::views::workspaces::{
    check_line_id, CHECK_AGAIN_ID, CHECK_BUTTON_ID, CHECK_RUNNING_ID, DESTINATION_INPUT_ID,
    HOME_INPUT_ID, NEW_WORKSPACE_ID, RUNTIME_NAME_INPUT_ID, WHERE_SSH_ID,
};
use smithagents_app::workspaces::WorkspaceId;
use smithagents_client::remote::{DaemonFound, RemoteError};
use smithagents_test_support::{log_capture, machine_check};

/// Lab's id in the list this test writes.
const LAB: &str = "8c3d4e5f-6a7b-4c8d-9e0f-1a2b3c4d5e6f";
/// The id of Lab's runtime.
const LAB_RUNTIME: &str = "0d3f8a52-9a4e-4f1b-8c2d-5e6f7a8b9c0e";

#[gpui_kit::test]
fn checking_a_machine_logs_ids_and_fixed_words_only(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    let (_log, captured) = log_capture();
    allow_link_threads(cx);

    // Lab's runtime: every word the owner typed or the machine says is
    // marked "logged".
    let list = json!({"version": 1, "last_opened": null,
        "workspaces": [
            {"id": "local", "name": "Local", "runtime": {"kind": "local"}},
            {"id": LAB, "name": "logged workspace name", "runtime": {
                "id": LAB_RUNTIME, "kind": "ssh", "name": "logged runtime name",
                "destination": "dev@logged-host.example", "port": null,
                "home": "~/logged-folder", "data_path": "auto", "https_port": 7443,
                "https_listen": "0.0.0.0", "https_address": null}}]});
    let failure = RemoteError::SshFailed {
        last_line: "dev@logged-host.example: Permission denied (publickey).".into(),
    };
    let mut found = machine_check(DaemonFound::Missing, None);
    found.machine.login_shell = Some("/bin/loggedsh".into());
    found.check.os = "loggedos".into();
    found.check.arch = "loggedarch".into();
    let scripted = ScriptedRemote::new(scripted_config(None, None));
    scripted.answer_machine_checks(vec![Err(failure), Ok(found)]);
    let (remote, _) = scripted_remote(&home, scripted.clone());
    let (shells, _) = offline_shells(&home, |_| vec![]);
    let (window, _root) = open_with(cx, &home, list, remote, shells, false);
    press(cx, window, "cmd-shift-o");

    // A row's check that fails, then one that passes.
    let lab = WorkspaceId::parse(LAB).unwrap();
    open_runtime_menu(cx, window, &lab);
    choose_in_menu(cx, window, "Check the machine");
    let ended = |cx: &mut TestAppContext| {
        drawn(cx, window, check_line_id(0, 0)) && !drawn(cx, window, CHECK_RUNNING_ID)
    };
    until(cx, "the failed check", ended);
    click(cx, window, CHECK_AGAIN_ID);
    until(cx, "the second check", |cx| {
        scripted.times(Asked::CheckMachine) == 2 && ended(cx)
    });

    // The New form's check, with what the owner typed.
    click(cx, window, NEW_WORKSPACE_ID);
    click(cx, window, WHERE_SSH_ID);
    fill(cx, window, RUNTIME_NAME_INPUT_ID, "logged typed runtime");
    fill(cx, window, DESTINATION_INPUT_ID, "dev@logged-typed.example");
    fill(cx, window, HOME_INPUT_ID, "~/logged-typed-folder");
    click(cx, window, CHECK_BUTTON_ID);
    until(cx, "the New form's check", |_| {
        scripted.times(Asked::CheckMachine) == 3
    });
    until(cx, "its lines", |cx| !drawn(cx, window, CHECK_RUNNING_ID));

    // The capture works: the root's own lines are in it, with the ids.
    let log = captured.text();
    for line in [
        "checking the machine of a runtime",
        "the check of a machine failed: ssh failed",
        "the check of a machine ended",
        "the check of a machine ended, from the New form",
    ] {
        assert!(log.contains(line), "{line} in:\n{log}");
    }
    assert!(log.contains(LAB), "the Workspace's id in:\n{log}");
    assert!(log.contains(LAB_RUNTIME), "the runtime's id in:\n{log}");
    // And nothing the owner typed or the machine said is.
    assert!(!log.to_lowercase().contains("logged"), "{log}");
    assert!(!log.contains("Permission denied"), "{log}");
}
