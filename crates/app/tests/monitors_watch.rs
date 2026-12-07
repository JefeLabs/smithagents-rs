//! Headless checks of the watch that reads a daemon's monitors and open
//! alerts for the shell's model: the two reads at connect (the monitors and
//! the first page of open alerts at once, a second page when the first is
//! full, a cut at 1,000), a refusal or a silence that says why and drops the
//! lists, events that arrive before the first load, a `monitor_updated` that
//! reads again once (never sooner than the gap after the last read began),
//! a burst of them read once, and a connection that drops and returns.
//!
//! Every shell here is offline and connected, its monitor commands a
//! [`FakeMonitors`]; a wait is the test executor's clock.
//!
//! Kit names are imported one by one: with `test-support` on, a glob import
//! would bring in GPUI's `test` attribute and shadow the built-in `#[test]`.

mod common;

use std::rc::Rc;
use std::time::Duration;

use common::monitors::{
    alert, alert_id, event, loaded_with, monitor, recovered, FakeMonitors, MonitorCall,
};
use common::ui::open_shell_options;
use gpui_kit::base::Root;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AppContext as _, Entity, TestAppContext, WindowHandle};
use smithagents_app::model::{Action, Connection};
use smithagents_app::monitors::MonitorsModel;
use smithagents_app::shell::{Shell, ShellOptions};
use smithagents_app::shell_state::ShellState;
use smithagents_app::view_models::DAEMON_SILENT_TEXT;
use smithagents_app::views::alerts_watch::{AlertsRead, ALERTS_PAGE, REREAD_GAP};
use smithagents_core::event::EventKind;
use smithagents_core::monitor::Alert;

const TIMEOUT: Duration = Duration::from_secs(5);

fn frame(cx: &mut TestAppContext, window: WindowHandle<Root>) {
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| window.render_frame(cx))
        .unwrap_or_else(|e| panic!("the window is gone: {e}"));
    cx.run_until_parked();
}

struct Opened {
    window: WindowHandle<Root>,
    shell: Entity<Shell>,
    state: Entity<ShellState>,
    fake: Rc<FakeMonitors>,
}

/// An offline shell, connected, whose monitor commands are `fake` and whose
/// command timeout is [`TIMEOUT`]; `options.model` is what it starts from.
fn open_with(cx: &mut TestAppContext, fake: Rc<FakeMonitors>, mut options: ShellOptions) -> Opened {
    cx.update(|cx| cx.set_reduce_motion(true));
    options.monitor_commands = Some(fake.clone());
    options.command_timeout = Some(TIMEOUT);
    options
        .model
        .apply(Action::ConnectionChanged(Connection::Connected));
    let (window, shell) = open_shell_options(cx, options, (1200., 800.));
    let state = shell.read_with(cx, |shell, _| shell.state().clone());
    frame(cx, window);
    Opened {
        window,
        shell,
        state,
        fake,
    }
}

/// A fake that answers the connect's two calls with `monitors` and `alerts`.
fn answering(
    monitors: Vec<smithagents_core::monitor::Monitor>,
    alerts: Vec<Alert>,
) -> Rc<FakeMonitors> {
    let fake = Rc::new(FakeMonitors::default());
    fake.answer_monitors(Ok(monitors));
    fake.answer_open_alerts(Ok(alerts));
    fake
}

fn dispatch(cx: &mut TestAppContext, opened: &Opened, action: Action) {
    opened
        .state
        .update(cx, |state, cx| state.dispatch(action, cx));
    frame(cx, opened.window);
}

fn advance(cx: &mut TestAppContext, opened: &Opened, by: Duration) {
    cx.executor().advance_clock(by);
    frame(cx, opened.window);
}

fn model(cx: &mut TestAppContext, opened: &Opened) -> MonitorsModel {
    opened.shell.read_with(cx, |shell, cx| {
        shell.services().plugins.read(cx).monitors().clone()
    })
}

fn read_state(cx: &mut TestAppContext, opened: &Opened) -> AlertsRead {
    opened
        .shell
        .read_with(cx, |shell, cx| shell.alerts_watch().read(cx).read().clone())
}

fn read_again(cx: &mut TestAppContext, opened: &Opened) {
    let watch = opened
        .shell
        .read_with(cx, |shell, _| shell.alerts_watch().clone());
    watch.update(cx, |watch, cx| watch.read_again(cx));
    frame(cx, opened.window);
}

/// How many times the fake was asked for the monitors and for open alerts.
fn counts(opened: &Opened) -> (usize, usize) {
    let sent = opened.fake.sent();
    let monitors = sent.iter().filter(|c| **c == MonitorCall::Monitors).count();
    let alerts = sent
        .iter()
        .filter(|c| matches!(c, MonitorCall::OpenAlerts { .. }))
        .count();
    (monitors, alerts)
}

fn raised(seq: u64, alert: Alert) -> Action {
    event(seq, EventKind::AlertRaised(alert))
}

/// A person's monitor `m1` that says `open` open alerts and is `enabled`.
fn m1_with(open: u32, enabled: bool) -> smithagents_core::monitor::Monitor {
    let mut m = monitor("m1");
    m.open_alerts = open;
    m.enabled = enabled;
    m
}

/// Alerts `from` down to `to` (newest first), all of `m1`.
fn page(from: u32, to: u32) -> Vec<Alert> {
    (to..=from).rev().map(|n| alert(n, "m1")).collect()
}

#[gpui_kit::test]
fn a_connected_shell_reads_the_monitors_and_the_first_page_of_alerts(cx: &mut TestAppContext) {
    let fake = answering(vec![monitor("m1")], vec![alert(1, "m1")]);
    let opened = open_with(cx, fake, ShellOptions::default());
    let held = model(cx, &opened);
    assert!(held.known());
    assert_eq!(held.alerts().len(), 1);
    assert_eq!(
        opened.fake.sent(),
        vec![
            MonitorCall::Monitors,
            MonitorCall::OpenAlerts {
                before: None,
                limit: 500
            }
        ]
    );
    assert_eq!(ALERTS_PAGE, 500);
    assert_eq!(read_state(cx, &opened), AlertsRead::Idle);
}

#[test]
fn the_watch_reads_the_monitor_routes_and_never_the_catalog() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    for file in ["views/alerts_watch.rs", "monitors.rs", "alerts_vm.rs"] {
        let text = std::fs::read_to_string(root.join(file))
            .unwrap_or_else(|e| panic!("could not read {file}: {e}"));
        assert!(!text.contains(".catalog("), "{file} reads the catalog");
        assert!(!text.contains("ToolCommands"), "{file} uses ToolCommands");
    }
    let watch = std::fs::read_to_string(root.join("views/alerts_watch.rs"))
        .unwrap_or_else(|e| panic!("could not read the watch: {e}"));
    assert!(
        watch.contains(".monitors()"),
        "the watch must ask for the monitors"
    );
    assert!(
        watch.contains(".open_alerts("),
        "the watch must ask for open alerts"
    );
}

#[gpui_kit::test]
fn a_full_first_page_asks_for_the_next_and_a_full_second_page_is_capped(cx: &mut TestAppContext) {
    let fake = answering(vec![monitor("m1")], page(1_000, 501));
    fake.answer_open_alerts(Ok(page(500, 1)));
    let opened = open_with(cx, fake, ShellOptions::default());
    let held = model(cx, &opened);
    assert!(held.capped());
    assert_eq!(held.alerts().len(), 1_000);
    assert_eq!(
        opened.fake.sent(),
        vec![
            MonitorCall::Monitors,
            MonitorCall::OpenAlerts {
                before: None,
                limit: 500
            },
            MonitorCall::OpenAlerts {
                before: Some(alert_id(501)),
                limit: 500
            },
        ]
    );
}

#[gpui_kit::test]
fn a_second_page_that_is_not_full_is_not_capped(cx: &mut TestAppContext) {
    let fake = answering(vec![monitor("m1")], page(600, 101));
    fake.answer_open_alerts(Ok(page(100, 1)));
    let opened = open_with(cx, fake, ShellOptions::default());
    let held = model(cx, &opened);
    assert!(!held.capped());
    assert_eq!(held.alerts().len(), 600);

    // A first page that is not full asks for no second.
    let fake = answering(vec![monitor("m1")], page(499, 1));
    let opened = open_with(cx, fake, ShellOptions::default());
    assert_eq!(counts(&opened), (1, 1));
    assert!(!model(cx, &opened).capped());
}

#[gpui_kit::test]
fn a_refused_read_says_why_and_the_model_drops_what_it_held(cx: &mut TestAppContext) {
    let fake = answering(vec![monitor("m1")], vec![alert(1, "m1")]);
    let opened = open_with(cx, fake, ShellOptions::default());
    assert!(model(cx, &opened).known());
    opened.fake.answer_monitors(Err(FakeMonitors::api_error(
        500,
        "internal",
        "database is locked",
    )));
    opened.fake.answer_open_alerts(Ok(Vec::new()));
    read_again(cx, &opened);
    assert_eq!(
        read_state(cx, &opened),
        AlertsRead::Failed("database is locked".to_owned())
    );
    let held = model(cx, &opened);
    assert!(!held.known());
    assert!(held.monitors().is_empty());
    assert!(held.alerts().is_empty());
}

#[gpui_kit::test]
fn a_silent_daemon_is_given_up_after_the_command_timeout(cx: &mut TestAppContext) {
    let fake = Rc::new(FakeMonitors::default());
    fake.hold_answers();
    let opened = open_with(cx, fake, ShellOptions::default());
    assert_eq!(read_state(cx, &opened), AlertsRead::Reading);
    advance(cx, &opened, TIMEOUT);
    assert_eq!(
        read_state(cx, &opened),
        AlertsRead::Failed(DAEMON_SILENT_TEXT.to_owned())
    );
    assert!(!model(cx, &opened).known());
}

#[gpui_kit::test]
fn events_before_the_first_load_are_folded_into_it_and_told_to_nobody(cx: &mut TestAppContext) {
    let fake = Rc::new(FakeMonitors::default());
    fake.hold_answers();
    let opened = open_with(cx, fake, ShellOptions::default());
    dispatch(cx, &opened, raised(1, alert(5, "m1")));
    // The answer lacks the alert the event raised.
    opened.fake.answer_monitors(Ok(vec![monitor("m1")]));
    opened.fake.answer_open_alerts(Ok(vec![alert(1, "m1")]));
    opened.fake.release();
    frame(cx, opened.window);
    let held = model(cx, &opened);
    assert!(held.known());
    assert!(held.alerts().iter().any(|a| a.id == alert_id(5)));
    assert!(held.alerts().iter().any(|a| a.id == alert_id(1)));
    assert!(held.news().is_empty());
}

#[gpui_kit::test]
fn a_stale_mark_reads_again_once(cx: &mut TestAppContext) {
    let fake = answering(vec![monitor("m1")], vec![alert(1, "m1")]);
    for _ in 0..2 {
        fake.answer_monitors(Ok(vec![monitor("m1")]));
        fake.answer_open_alerts(Ok(vec![alert(1, "m1")]));
    }
    let opened = open_with(cx, fake, ShellOptions::default());
    assert_eq!(opened.fake.sent().len(), 2);
    dispatch(cx, &opened, Action::MonitorsStale);
    assert_eq!(opened.fake.sent().len(), 2);
    advance(cx, &opened, REREAD_GAP);
    assert_eq!(opened.fake.sent().len(), 4);
    advance(cx, &opened, REREAD_GAP * 2);
    assert_eq!(opened.fake.sent().len(), 4);

    // While disconnected a stale mark waits for the next connect.
    dispatch(
        cx,
        &opened,
        Action::ConnectionChanged(Connection::Reconnecting),
    );
    dispatch(cx, &opened, Action::MonitorsStale);
    advance(cx, &opened, REREAD_GAP * 2);
    assert_eq!(opened.fake.sent().len(), 4);
    opened.fake.answer_monitors(Ok(vec![monitor("m1")]));
    opened.fake.answer_open_alerts(Ok(vec![alert(1, "m1")]));
    dispatch(
        cx,
        &opened,
        Action::ConnectionChanged(Connection::Connected),
    );
    assert_eq!(opened.fake.sent().len(), 6);
    assert!(!model(cx, &opened).reread_wanted());
    advance(cx, &opened, REREAD_GAP * 2);
    assert_eq!(opened.fake.sent().len(), 6);
}

#[gpui_kit::test]
fn a_recovery_alone_reads_nothing_again(cx: &mut TestAppContext) {
    let fake = answering(vec![m1_with(1, true)], vec![alert(1, "m1")]);
    let opened = open_with(cx, fake, ShellOptions::default());
    dispatch(
        cx,
        &opened,
        event(1, EventKind::AlertRecovered(recovered(alert(1, "m1")))),
    );
    assert!(model(cx, &opened).alerts().is_empty());
    advance(cx, &opened, REREAD_GAP * 2);
    // Still only the connect's Monitors and OpenAlerts.
    assert_eq!(opened.fake.sent().len(), 2);
}

#[gpui_kit::test]
fn a_monitor_updated_reads_again_once_and_a_deleted_monitor_goes(cx: &mut TestAppContext) {
    let fake = answering(vec![m1_with(1, true)], vec![alert(1, "m1")]);
    // The second read lacks m1 and its alert: a delete reads as a turn off.
    fake.answer_monitors(Ok(Vec::new()));
    fake.answer_open_alerts(Ok(Vec::new()));
    let opened = open_with(cx, fake, ShellOptions::default());
    dispatch(
        cx,
        &opened,
        event(1, EventKind::MonitorUpdated(m1_with(0, false))),
    );
    let held = model(cx, &opened);
    assert_eq!(held.monitor("m1").map(|m| m.enabled), Some(false));
    assert!(held.alerts().is_empty());
    assert_eq!(opened.fake.sent().len(), 2);
    advance(cx, &opened, REREAD_GAP);
    assert_eq!(counts(&opened), (2, 2));
    assert!(model(cx, &opened).monitor("m1").is_none());
    advance(cx, &opened, REREAD_GAP * 2);
    assert_eq!(counts(&opened), (2, 2));
}

#[gpui_kit::test]
fn a_burst_of_updates_is_read_once_and_then_once_more(cx: &mut TestAppContext) {
    let fake = answering(vec![m1_with(1, true)], vec![alert(1, "m1")]);
    for _ in 0..2 {
        fake.answer_monitors(Ok(vec![m1_with(1, true)]));
        fake.answer_open_alerts(Ok(vec![alert(1, "m1")]));
    }
    let opened = open_with(cx, fake, ShellOptions::default());
    // 200 updates in one frame.
    opened.state.update(cx, |state, cx| {
        for n in 1..=200_u32 {
            state.dispatch(
                event(
                    u64::from(n),
                    EventKind::MonitorUpdated(m1_with(n + 1, true)),
                ),
                cx,
            );
        }
    });
    frame(cx, opened.window);
    assert_eq!(counts(&opened), (1, 1));
    advance(cx, &opened, Duration::from_millis(1_900));
    assert_eq!(counts(&opened), (1, 1));
    // The gap passes: exactly one read starts, and it is held out.
    opened.fake.hold_answers();
    advance(cx, &opened, Duration::from_millis(100));
    assert_eq!(counts(&opened), (2, 2));
    // An event while it is out makes exactly one more read.
    dispatch(
        cx,
        &opened,
        event(201, EventKind::MonitorUpdated(m1_with(300, true))),
    );
    assert_eq!(counts(&opened), (2, 2));
    opened.fake.release();
    frame(cx, opened.window);
    assert_eq!(counts(&opened), (2, 2));
    advance(cx, &opened, REREAD_GAP);
    assert_eq!(counts(&opened), (3, 3));
    advance(cx, &opened, REREAD_GAP * 3);
    assert_eq!(counts(&opened), (3, 3));
}

#[gpui_kit::test]
fn a_dropped_connection_gives_the_reads_up_and_a_reconnect_reads_again(cx: &mut TestAppContext) {
    let fake = Rc::new(FakeMonitors::default());
    fake.hold_answers();
    let options = ShellOptions {
        model: loaded_with(vec![monitor("m0")], vec![alert(7, "m0")]),
        ..Default::default()
    };
    let opened = open_with(cx, fake, options);
    assert_eq!(read_state(cx, &opened), AlertsRead::Reading);
    dispatch(
        cx,
        &opened,
        Action::ConnectionChanged(Connection::Reconnecting),
    );
    assert_eq!(read_state(cx, &opened), AlertsRead::Idle);
    // A late answer changes nothing.
    opened.fake.answer_monitors(Ok(vec![monitor("m9")]));
    opened.fake.answer_open_alerts(Ok(Vec::new()));
    opened.fake.release();
    frame(cx, opened.window);
    let held = model(cx, &opened);
    assert!(held.known());
    assert!(held.monitor("m0").is_some());
    assert!(held.monitor("m9").is_none());
    assert_eq!(read_state(cx, &opened), AlertsRead::Idle);
    // The reconnect reads again, once.
    opened.fake.answer_monitors(Ok(vec![monitor("m1")]));
    opened.fake.answer_open_alerts(Ok(vec![alert(1, "m1")]));
    dispatch(
        cx,
        &opened,
        Action::ConnectionChanged(Connection::Connected),
    );
    assert_eq!(counts(&opened), (2, 2));
    let held = model(cx, &opened);
    assert!(held.known());
    assert!(held.monitor("m1").is_some());
    assert!(held.monitor("m0").is_none());
    assert_eq!(held.alerts().len(), 1);
}

#[gpui_kit::test]
fn an_unchanged_monitor_update_reads_again_once(cx: &mut TestAppContext) {
    // The daemon sends the monitor as it was when another client mutes one
    // of its alerts or a timed mute ends: only a read tells the alert's mute.
    let fake = answering(vec![m1_with(1, true)], vec![alert(1, "m1")]);
    for _ in 0..2 {
        fake.answer_monitors(Ok(vec![m1_with(1, true)]));
        fake.answer_open_alerts(Ok(vec![alert(1, "m1")]));
    }
    let opened = open_with(cx, fake, ShellOptions::default());
    dispatch(
        cx,
        &opened,
        event(1, EventKind::MonitorUpdated(m1_with(1, true))),
    );
    assert_eq!(counts(&opened), (1, 1));
    advance(cx, &opened, REREAD_GAP);
    assert_eq!(counts(&opened), (2, 2));
    // A burst of identical ones is one read per gap.
    opened.state.update(cx, |state, cx| {
        for seq in 2..=50_u64 {
            state.dispatch(event(seq, EventKind::MonitorUpdated(m1_with(1, true))), cx);
        }
    });
    frame(cx, opened.window);
    assert_eq!(counts(&opened), (2, 2));
    advance(cx, &opened, REREAD_GAP);
    assert_eq!(counts(&opened), (3, 3));
    advance(cx, &opened, REREAD_GAP * 3);
    assert_eq!(counts(&opened), (3, 3));
}

#[gpui_kit::test]
fn a_drop_and_a_reconnect_add_no_read(cx: &mut TestAppContext) {
    // What this pins: a drop and a reconnect together make the connect's one
    // read and no other. It does not pin that a drop clears the waiting
    // timer: the timer's own read checks the connection again, so it would
    // still add none if that clear were removed.
    let fake = answering(vec![monitor("m1")], vec![alert(1, "m1")]);
    fake.answer_monitors(Ok(vec![monitor("m1")]));
    fake.answer_open_alerts(Ok(vec![alert(1, "m1")]));
    let opened = open_with(cx, fake, ShellOptions::default());
    // A stale mark waits out the gap; the connection drops before it ends.
    dispatch(cx, &opened, Action::MonitorsStale);
    dispatch(
        cx,
        &opened,
        Action::ConnectionChanged(Connection::Reconnecting),
    );
    // Back before the gap ends: the connect's own read is the only one.
    advance(cx, &opened, Duration::from_millis(500));
    opened.fake.hold_answers();
    dispatch(
        cx,
        &opened,
        Action::ConnectionChanged(Connection::Connected),
    );
    assert_eq!(counts(&opened), (2, 2));
    opened.fake.release();
    frame(cx, opened.window);
    advance(cx, &opened, REREAD_GAP * 2);
    assert_eq!(counts(&opened), (2, 2));
}
