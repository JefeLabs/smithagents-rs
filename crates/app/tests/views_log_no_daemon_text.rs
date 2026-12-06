//! A view's failing call logs the daemon's answer by its status and code,
//! never by its message, which can name a variable, a path or a value the
//! user typed. Here a table's read of the records is refused with a message
//! that is a marker string. Headless (`#[gpui_kit::test]`): no daemon, no
//! real window.
//!
//! A test binary of its own, with one test, for the reason `stores_log.rs`
//! gives: `tracing` keeps whether a statement is enabled in one cache for
//! the whole process.

mod common;

use std::rc::Rc;

use chrono::DateTime;
use common::tools::{github_status, FakeTools};
use common::ui::open_shell_options;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AppContext as _, TestAppContext};
use smithagents_app::model::{Action, Connection};
use smithagents_app::shell::ShellOptions;
use smithagents_app::shell_state::Clock;
use smithagents_app::tools_vm::tool_button_id;
use smithagents_test_support::log_capture;

const MARKER: &str = "zebra-daemon-message-61";

#[gpui_kit::test]
fn a_refused_read_of_the_records_is_logged_without_the_daemons_message(cx: &mut TestAppContext) {
    let (_log, captured) = log_capture();
    let tools = Rc::new(FakeTools::default());
    let clock: Clock = Rc::new(|| DateTime::parse_from_rfc3339("2026-11-29T12:00:00Z").unwrap());
    let mut options = ShellOptions {
        tool_commands: Some(tools.clone()),
        clock: Some(clock),
        ..Default::default()
    };
    options
        .model
        .apply(Action::ConnectionChanged(Connection::Connected));
    let (window, shell) = open_shell_options(cx, options, (1200., 800.));
    let state = shell.read_with(cx, |shell, _| shell.state().clone());
    let status = github_status();
    let listed = status.tools.clone();
    state.update(cx, |state, cx| {
        state.dispatch(
            Action::PluginsLoaded {
                plugins: vec![status],
                tools: listed,
            },
            cx,
        )
    });
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click(tool_button_id("github:issues"), cx);
    })
    .unwrap();
    cx.run_until_parked();

    tools.answer_items(Err(FakeTools::api_error(500, "internal", MARKER)));
    cx.run_until_parked();

    let log = captured.text();
    assert!(
        log.contains("a read of the records failed"),
        "the line was reached: {log}"
    );
    assert!(log.contains("500"), "the status is logged: {log}");
    assert!(!log.contains(MARKER), "no daemon message in the log: {log}");
}
