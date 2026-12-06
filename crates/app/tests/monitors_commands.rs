//! The monitor commands of the link: a shell given commands uses them, a shell
//! with neither commands nor a link has none, and the fake that stands in for
//! the link records what was sent and answers when the test says so. The link's
//! own methods are thin (they send the client's call with their arguments), so
//! what is tested is the plumbing and the fake the later tasks rely on.
//!
//! Kit names are imported one by one: with `test-support` on, a glob import
//! would bring in GPUI's `test` attribute and shadow the built-in `#[test]`.

mod common;

use std::rc::Rc;

use common::monitors::{alert, alert_id, monitor, FakeMonitors, MonitorCall};
use common::ui::open_shell_options;
use futures::executor::block_on;
use smithagents_app::link::{LinkError, MonitorCommands};
use smithagents_app::model::{Action, Connection, ShellModel};
use smithagents_app::shell::ShellOptions;
use smithagents_client::ClientError;
use smithagents_core::monitor::Monitor;

/// A model that is connected, as a shell the commands can be asked of.
fn connected_model() -> ShellModel {
    let mut model = ShellModel::new();
    model.apply(Action::Snapshot {
        agents: vec![],
        repos: vec![],
        latest_seq: 1,
    });
    model.apply(Action::ConnectionChanged(Connection::Connected));
    model
}

#[gpui_kit::test]
fn a_shell_given_monitor_commands_uses_them(cx: &mut gpui_kit::TestAppContext) {
    let fake = Rc::new(FakeMonitors::default());
    // The shell is connected, so its own watch reads first (the monitors and
    // the first page of open alerts) and takes the first answers; the
    // call this test makes through the facade comes after and takes the last.
    fake.answer_monitors(Ok(vec![monitor("m1")]));
    fake.answer_open_alerts(Ok(Vec::new()));
    fake.answer_monitors(Ok(vec![monitor("m1")]));
    let (_window, shell) = open_shell_options(
        cx,
        ShellOptions {
            model: connected_model(),
            monitor_commands: Some(fake.clone()),
            ..Default::default()
        },
        (900., 600.),
    );
    let state = shell.read_with(cx, |shell, _| shell.state().clone());

    // The facade hands out the injected commands, and a call through them
    // reaches the fake.
    let answer = state.read_with(cx, |state, _| {
        state.monitor_commands().map(|commands| commands.monitors())
    });
    let answer = answer.expect("the shell has monitor commands");
    assert_eq!(
        fake.sent(),
        vec![
            MonitorCall::Monitors,
            MonitorCall::OpenAlerts {
                before: None,
                limit: 500
            },
            MonitorCall::Monitors,
        ]
    );
    let monitors: Vec<Monitor> = block_on(answer).expect("the fake's answer");
    assert_eq!(monitors, vec![monitor("m1")]);

    // The connection's domain hands out the same ones.
    let connection = shell.read_with(cx, |shell, _| shell.services().connection.clone());
    let has = connection.read_with(cx, |conn, _| conn.monitor_commands().is_some());
    assert!(has, "the connection domain holds the commands too");
}

#[gpui_kit::test]
fn a_shell_with_no_commands_and_no_link_has_none(cx: &mut gpui_kit::TestAppContext) {
    let (_window, shell) = open_shell_options(cx, ShellOptions::default(), (900., 600.));
    let state = shell.read_with(cx, |shell, _| shell.state().clone());
    let none = state.read_with(cx, |state, _| state.monitor_commands().is_none());
    assert!(none, "a view says \"not connected\" instead of asking");
    let connection = shell.read_with(cx, |shell, _| shell.services().connection.clone());
    let none = connection.read_with(cx, |conn, _| conn.monitor_commands().is_none());
    assert!(none, "the connection domain has none either");
}

#[test]
fn the_fake_holds_answers_until_released_and_records_what_was_sent() {
    let fake = FakeMonitors::default();
    fake.hold_answers();
    drop(fake.monitors());
    drop(fake.open_alerts(None, 500));
    assert_eq!(
        fake.sent(),
        vec![
            MonitorCall::Monitors,
            MonitorCall::OpenAlerts {
                before: None,
                limit: 500
            }
        ]
    );
}

#[test]
fn a_held_call_answers_when_released_with_what_was_queued() {
    let fake = FakeMonitors::default();
    fake.answer_monitors(Ok(vec![monitor("m1")]));
    fake.hold_answers();
    let waiting = fake.monitors();
    // Not answered while held, whatever is queued.
    let mut waiting = Box::pin(waiting);
    assert!(
        futures::FutureExt::now_or_never(&mut waiting).is_none(),
        "a held call never completes by itself"
    );
    fake.release();
    let answered = block_on(waiting).expect("the queued answer");
    assert_eq!(answered, vec![monitor("m1")]);
}

#[test]
fn a_call_with_no_answer_queued_and_no_hold_is_a_refusal() {
    let fake = FakeMonitors::default();
    let refused = block_on(fake.monitors()).expect_err("nothing queued");
    match refused {
        LinkError::Client(ClientError::Api {
            status,
            code,
            message,
        }) => {
            assert_eq!(status, 500);
            assert_eq!(code, "internal");
            assert_eq!(message, "no answer queued");
        }
        other => panic!("not the fake's refusal: {other:?}"),
    }
}

#[test]
fn each_call_is_recorded_with_its_arguments_and_answered_from_its_own_queue() {
    let fake = FakeMonitors::default();
    let id = alert_id(3);
    // Open alerts: one answer a page, in order.
    fake.answer_open_alerts(Ok(vec![alert(2, "m1")]));
    fake.answer_open_alerts(Ok(vec![alert(1, "m1")]));
    fake.answer_recovered(Ok(vec![]));
    fake.answer_monitor(Ok(monitor("m1")));
    fake.answer_alert(Ok(alert(3, "m1")));
    fake.answer_delete(Ok(()));

    let first = block_on(fake.open_alerts(None, 500)).expect("first page");
    let second = block_on(fake.open_alerts(Some(alert_id(2)), 500)).expect("second page");
    assert_eq!(first, vec![alert(2, "m1")]);
    assert_eq!(second, vec![alert(1, "m1")]);
    assert!(block_on(fake.recovered_alerts(100))
        .expect("recovered")
        .is_empty());
    block_on(fake.set_monitor_enabled("m1".into(), false)).expect("enable");
    block_on(fake.mute_alert(id, None)).expect("mute alert");
    block_on(fake.delete_monitor("m1".into())).expect("delete");

    assert_eq!(
        fake.sent(),
        vec![
            MonitorCall::OpenAlerts {
                before: None,
                limit: 500
            },
            MonitorCall::OpenAlerts {
                before: Some(alert_id(2)),
                limit: 500
            },
            MonitorCall::RecoveredAlerts { limit: 100 },
            MonitorCall::Enable {
                id: "m1".into(),
                enabled: false
            },
            MonitorCall::MuteAlert { id, until: None },
            MonitorCall::Delete("m1".into()),
        ]
    );
}
