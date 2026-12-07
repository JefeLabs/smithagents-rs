//! Headless checks of how a raised alert is told: one status-bar line and
//! one notification for a live `alert_raised`, a burst counted instead of
//! repeated, and nothing told for a load, a reconnect, a replayed event, a
//! muted alert, a recovery or an unmute.
//!
//! The one counter these tests cite (Task 4 of the plan; `alerts_watch.rs`):
//! the model gives a serial to a live, not muted `alert_raised` seen while
//! its lists are known; only a tell moves the watch's `told` to the model's
//! last serial, and a forget (the lists dropped) moves it too, so the next
//! burst never counts what was dropped. A burst's total is the last serial
//! minus `told` when the watch's timer ([`TELL_WINDOW`]) fires.
//!
//! Every shell here is offline and connected, its monitor commands a
//! [`FakeMonitors`] and its notifier a [`FakeNotifier`]: nothing reaches the
//! operating system. A wait is the test executor's clock.
//!
//! Kit names are imported one by one: with `test-support` on, a glob import
//! would bring in GPUI's `test` attribute and shadow the built-in `#[test]`.

mod common;

use std::rc::Rc;
use std::time::Duration;

use common::monitors::{
    alert, alert_id, event, loaded_with, monitor, recovered, FakeMonitors, FakeNotifier,
};
use common::ui::open_shell_options;
use gpui_kit::base::Root;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AppContext as _, Entity, TestAppContext, WindowHandle};
use smithagents_app::model::{Action, Connection};
use smithagents_app::monitors::MonitorsModel;
use smithagents_app::notifier::OsNotice;
use smithagents_app::shell::{Shell, ShellOptions};
use smithagents_app::shell_state::ShellState;
use smithagents_app::view_models::{StatusKind, StatusMessage};
use smithagents_app::views::alerts_watch::{REREAD_GAP, TELL_WINDOW};
use smithagents_core::event::EventKind;
use smithagents_core::ids::AlertId;
use smithagents_core::monitor::{Alert, AlertLevel, Monitor};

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
}

/// An offline shell, connected, whose monitor commands are `fake` and whose
/// notifier is `notifier` (none for `None`).
fn open_with(
    cx: &mut TestAppContext,
    fake: Rc<FakeMonitors>,
    notifier: Option<Rc<FakeNotifier>>,
) -> Opened {
    cx.update(|cx| cx.set_reduce_motion(true));
    let mut options = ShellOptions {
        monitor_commands: Some(fake),
        command_timeout: Some(TIMEOUT),
        info_status_duration: Some(Duration::from_secs(60)),
        ..Default::default()
    };
    if let Some(notifier) = notifier {
        options.notifier = Some(notifier);
    }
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
    }
}

/// A fake that answers the connect's two calls with `monitors` and `alerts`.
fn answering(monitors: Vec<Monitor>, alerts: Vec<Alert>) -> Rc<FakeMonitors> {
    let fake = Rc::new(FakeMonitors::default());
    fake.answer_monitors(Ok(monitors));
    fake.answer_open_alerts(Ok(alerts));
    fake
}

/// A person's monitor `m1`, labelled `Reviews waiting`, saying `open` open alerts.
fn reviews(open: u32) -> Monitor {
    let mut m = monitor("m1");
    m.label = "Reviews waiting".into();
    m.open_alerts = open;
    m
}

/// A warn alert `n` of `m1` with the message `Fix the build has waited`.
fn waiting(n: u32) -> Alert {
    let mut a = alert(n, "m1");
    a.message = "Fix the build has waited".into();
    a
}

fn raised(seq: u64, alert: Alert) -> Action {
    event(seq, EventKind::AlertRaised(alert))
}

fn dispatch(cx: &mut TestAppContext, opened: &Opened, action: Action) {
    opened
        .state
        .update(cx, |state, cx| state.dispatch(action, cx));
    frame(cx, opened.window);
}

fn dispatch_all(cx: &mut TestAppContext, opened: &Opened, actions: Vec<Action>) {
    opened
        .state
        .update(cx, |state, cx| state.dispatch_all(actions, cx));
    frame(cx, opened.window);
}

fn advance(cx: &mut TestAppContext, opened: &Opened, by: Duration) {
    cx.executor().advance_clock(by);
    frame(cx, opened.window);
}

/// What the status bar's message holds, as the chrome has it.
fn status(cx: &mut TestAppContext, opened: &Opened) -> Option<StatusMessage> {
    opened.shell.read_with(cx, |shell, cx| {
        shell.services().chrome.read(cx).status().cloned()
    })
}

fn status_text(cx: &mut TestAppContext, opened: &Opened) -> String {
    status(cx, opened)
        .map(|message| message.text)
        .unwrap_or_default()
}

fn model(cx: &mut TestAppContext, opened: &Opened) -> MonitorsModel {
    opened.shell.read_with(cx, |shell, cx| {
        shell.services().plugins.read(cx).monitors().clone()
    })
}

fn model_lists(cx: &mut TestAppContext, opened: &Opened, id: AlertId) -> bool {
    model(cx, opened).alerts().iter().any(|a| a.id == id)
}

#[gpui_kit::test]
fn a_raise_after_the_load_is_one_status_line_and_one_notification(cx: &mut TestAppContext) {
    let notifier = Rc::new(FakeNotifier::default());
    let opened = open_with(
        cx,
        answering(vec![reviews(0)], Vec::new()),
        Some(notifier.clone()),
    );
    assert!(model(cx, &opened).known());
    dispatch(cx, &opened, raised(1, waiting(1)));
    // Nothing is told before the window ends.
    advance(cx, &opened, TELL_WINDOW - Duration::from_millis(1));
    assert!(notifier.posted().is_empty());
    assert_eq!(status_text(cx, &opened), "");
    advance(cx, &opened, Duration::from_millis(1));
    assert_eq!(status_text(cx, &opened), "Warn: Fix the build has waited");
    assert_eq!(
        status(cx, &opened).map(|m| m.kind),
        Some(StatusKind::Info),
        "an alert line is an info line, never an error"
    );
    assert_eq!(
        notifier.posted(),
        vec![OsNotice {
            tag: format!("alert-{}", alert_id(1)),
            title: "Warn: Reviews waiting".into(),
            body: "Fix the build has waited".into(),
        }]
    );
}

#[gpui_kit::test]
fn a_load_and_a_reconnect_tell_nothing(cx: &mut TestAppContext) {
    let notifier = Rc::new(FakeNotifier::default());
    let fake = answering(vec![reviews(2)], vec![waiting(2), waiting(1)]);
    // The reconnect's load holds one more open alert.
    fake.answer_monitors(Ok(vec![reviews(3)]));
    fake.answer_open_alerts(Ok(vec![waiting(3), waiting(2), waiting(1)]));
    let opened = open_with(cx, fake, Some(notifier.clone()));
    dispatch(
        cx,
        &opened,
        Action::ConnectionChanged(Connection::Reconnecting),
    );
    dispatch(
        cx,
        &opened,
        Action::ConnectionChanged(Connection::Connected),
    );
    assert!(model_lists(cx, &opened, alert_id(3)));
    advance(cx, &opened, TELL_WINDOW * 2);
    assert!(notifier.posted().is_empty());
    let text = status_text(cx, &opened);
    assert!(!text.contains("Warn:") && !text.contains("Alert:"));

    // A replay: a snapshot whose latest seq covers a raise, then that raise
    // again (at or below the last seq, so the dispatcher drops it before any
    // domain sees it).
    dispatch_all(
        cx,
        &opened,
        vec![
            Action::Snapshot {
                agents: Vec::new(),
                repos: Vec::new(),
                latest_seq: 10,
            },
            raised(5, waiting(9)),
            raised(10, waiting(8)),
        ],
    );
    assert!(!model_lists(cx, &opened, alert_id(9)));
    assert!(model(cx, &opened).news().is_empty());
    advance(cx, &opened, TELL_WINDOW * 2);
    assert!(notifier.posted().is_empty());
}

#[gpui_kit::test]
fn a_burst_of_raises_tells_three_and_counts_the_rest(cx: &mut TestAppContext) {
    let notifier = Rc::new(FakeNotifier::default());
    let opened = open_with(
        cx,
        answering(vec![reviews(0)], Vec::new()),
        Some(notifier.clone()),
    );
    // 300 raises: 200 in one dispatch and 100 in a second one, 10 ms later
    // (a slow reader split the burst).
    let first: Vec<Action> = (1..=200_u32)
        .map(|n| raised(u64::from(n), waiting(n)))
        .collect();
    dispatch_all(cx, &opened, first);
    advance(cx, &opened, Duration::from_millis(10));
    let second: Vec<Action> = (201..=300_u32)
        .map(|n| raised(u64::from(n), waiting(n)))
        .collect();
    dispatch_all(cx, &opened, second);
    assert!(notifier.posted().is_empty());
    assert_eq!(status_text(cx, &opened), "");
    advance(cx, &opened, TELL_WINDOW);
    // 300 is past what the model keeps as news: the total is the serials
    // told, and the three posted are the oldest held.
    let posted = notifier.posted();
    assert_eq!(posted.len(), 4);
    // The model keeps the newest 64 (237 to 300): the oldest held come first.
    let tags: Vec<&str> = posted[..3].iter().map(|n| n.tag.as_str()).collect();
    let expected: Vec<String> = (237..=239_u32)
        .map(|n| format!("alert-{}", alert_id(n)))
        .collect();
    assert_eq!(tags, expected);
    assert_eq!(posted[3].title, "More alerts");
    assert_eq!(
        posted[3].body,
        "297 more new alerts. Open Alerts to read them."
    );
    assert_eq!(status_text(cx, &opened), "300 new alerts, in Alerts");
    advance(cx, &opened, TELL_WINDOW * 4);
    assert_eq!(notifier.posted().len(), 4, "a burst is told once");
}

#[gpui_kit::test]
fn a_raise_then_its_monitor_update_and_a_quick_re_read_still_tell_once(cx: &mut TestAppContext) {
    let notifier = Rc::new(FakeNotifier::default());
    let fake = answering(vec![reviews(0)], Vec::new());
    // The re-read the monitor update starts lists the new alert.
    fake.answer_monitors(Ok(vec![reviews(1)]));
    fake.answer_open_alerts(Ok(vec![waiting(1)]));
    let opened = open_with(cx, fake, Some(notifier.clone()));
    advance(cx, &opened, REREAD_GAP);
    // The daemon publishes the raise and then the monitor's update, which
    // says one open alert (0 would drop the raised alert's row).
    dispatch_all(
        cx,
        &opened,
        vec![
            raised(1, waiting(1)),
            event(2, EventKind::MonitorUpdated(reviews(1))),
        ],
    );
    // The re-read started at once and its answer landed before the window ended.
    assert!(model_lists(cx, &opened, alert_id(1)));
    assert!(notifier.posted().is_empty());
    advance(cx, &opened, TELL_WINDOW);
    assert_eq!(notifier.posted().len(), 1);
    assert!(status_text(cx, &opened).starts_with("Warn: "));
    advance(cx, &opened, TELL_WINDOW * 4);
    assert_eq!(notifier.posted().len(), 1, "told once");
}

#[gpui_kit::test]
fn after_a_forget_one_new_raise_reads_as_one_alert(cx: &mut TestAppContext) {
    let notifier = Rc::new(FakeNotifier::default());
    let opened = open_with(
        cx,
        answering(vec![reviews(0)], Vec::new()),
        Some(notifier.clone()),
    );
    // A raise, not yet told; an unreadable re-read drops it with the lists.
    dispatch(cx, &opened, raised(1, waiting(1)));
    dispatch(cx, &opened, Action::MonitorsUnknown);
    assert!(!model(cx, &opened).known());
    dispatch(
        cx,
        &opened,
        Action::MonitorsLoaded {
            monitors: vec![reviews(0)],
            alerts: Vec::new(),
            capped: false,
        },
    );
    // One new raise, in the window the first one started.
    dispatch(cx, &opened, raised(2, waiting(2)));
    advance(cx, &opened, TELL_WINDOW);
    assert_eq!(status_text(cx, &opened), "Warn: Fix the build has waited");
    let posted = notifier.posted();
    assert_eq!(posted.len(), 1);
    assert_eq!(posted[0].tag, format!("alert-{}", alert_id(2)));
}

#[gpui_kit::test]
fn nothing_is_told_while_the_lists_are_not_known(cx: &mut TestAppContext) {
    let notifier = Rc::new(FakeNotifier::default());
    let opened = open_with(
        cx,
        answering(vec![reviews(0)], Vec::new()),
        Some(notifier.clone()),
    );
    dispatch(cx, &opened, Action::MonitorsUnknown);
    dispatch(cx, &opened, raised(1, waiting(1)));
    advance(cx, &opened, TELL_WINDOW * 2);
    assert!(notifier.posted().is_empty());
    assert_eq!(status_text(cx, &opened), "");
    // A good load afterwards tells nothing either.
    dispatch(
        cx,
        &opened,
        Action::MonitorsLoaded {
            monitors: vec![reviews(1)],
            alerts: vec![waiting(1)],
            capped: false,
        },
    );
    advance(cx, &opened, TELL_WINDOW * 2);
    assert!(notifier.posted().is_empty());
}

#[gpui_kit::test]
fn an_alert_line_never_wipes_a_standing_error(cx: &mut TestAppContext) {
    let notifier = Rc::new(FakeNotifier::default());
    let opened = open_with(
        cx,
        answering(vec![reviews(0)], Vec::new()),
        Some(notifier.clone()),
    );
    let chrome = opened
        .shell
        .read_with(cx, |shell, _| shell.services().chrome.clone());
    chrome.update(cx, |chrome, cx| {
        chrome.set_status(StatusMessage::error("Could not save that"), false, cx);
    });
    dispatch(cx, &opened, raised(1, waiting(1)));
    advance(cx, &opened, TELL_WINDOW);
    assert_eq!(status_text(cx, &opened), "Could not save that");
    assert_eq!(status(cx, &opened).map(|m| m.kind), Some(StatusKind::Error));
    // The operating system is told all the same.
    assert_eq!(notifier.posted().len(), 1);
}

#[gpui_kit::test]
fn a_muted_alert_tells_nobody(cx: &mut TestAppContext) {
    let notifier = Rc::new(FakeNotifier::default());
    let opened = open_with(
        cx,
        answering(vec![reviews(0)], Vec::new()),
        Some(notifier.clone()),
    );
    let mut muted = waiting(1);
    muted.muted = true;
    dispatch(cx, &opened, raised(1, muted));
    advance(cx, &opened, TELL_WINDOW * 2);
    assert!(notifier.posted().is_empty());
    assert_eq!(status_text(cx, &opened), "");
    // It is still held, with its mute.
    assert!(model_lists(cx, &opened, alert_id(1)));
}

#[gpui_kit::test]
fn an_alert_under_a_muted_monitor_tells_nobody_and_gets_no_serial(cx: &mut TestAppContext) {
    let notifier = Rc::new(FakeNotifier::default());
    let mut muted_monitor = reviews(0);
    muted_monitor.muted = true;
    let opened = open_with(
        cx,
        answering(vec![muted_monitor], Vec::new()),
        Some(notifier.clone()),
    );
    // The alert's own flag is not muted: the monitor's mute covers it, as the
    // rail's count and dot and the Alerts rows already read it.
    dispatch(cx, &opened, raised(1, waiting(1)));
    advance(cx, &opened, TELL_WINDOW * 2);
    assert!(notifier.posted().is_empty());
    assert_eq!(status_text(cx, &opened), "");
    assert!(model(cx, &opened).news().is_empty());
    assert!(model_lists(cx, &opened, alert_id(1)));
}

#[gpui_kit::test]
fn a_renotify_tells_again_under_the_same_tag(cx: &mut TestAppContext) {
    let notifier = Rc::new(FakeNotifier::default());
    let opened = open_with(
        cx,
        answering(vec![reviews(0)], Vec::new()),
        Some(notifier.clone()),
    );
    dispatch(cx, &opened, raised(1, waiting(1)));
    advance(cx, &opened, TELL_WINDOW);
    dispatch(cx, &opened, raised(2, waiting(1)));
    advance(cx, &opened, TELL_WINDOW);
    let posted = notifier.posted();
    assert_eq!(posted.len(), 2);
    assert_eq!(posted[0].tag, posted[1].tag);
}

#[gpui_kit::test]
fn a_recovery_and_an_unmute_tell_nothing(cx: &mut TestAppContext) {
    let notifier = Rc::new(FakeNotifier::default());
    let mut muted = waiting(1);
    muted.muted = true;
    let opened = open_with(
        cx,
        answering(vec![reviews(2)], vec![waiting(2), muted]),
        Some(notifier.clone()),
    );
    let before = status(cx, &opened);
    // The answer of an unmute, a recovery and the monitor's update.
    dispatch(cx, &opened, Action::AlertUpserted(waiting(1)));
    dispatch(
        cx,
        &opened,
        event(1, EventKind::AlertRecovered(recovered(waiting(2)))),
    );
    dispatch(cx, &opened, event(2, EventKind::MonitorUpdated(reviews(1))));
    advance(cx, &opened, TELL_WINDOW * 2);
    assert!(notifier.posted().is_empty());
    assert_eq!(status(cx, &opened), before);
}

#[gpui_kit::test]
fn a_shell_with_no_notifier_tells_the_status_bar_and_posts_nothing(cx: &mut TestAppContext) {
    let opened = open_with(cx, answering(vec![reviews(0)], Vec::new()), None);
    dispatch(cx, &opened, raised(1, waiting(1)));
    advance(cx, &opened, TELL_WINDOW);
    // There is nothing to post to, and no panic.
    assert_eq!(status_text(cx, &opened), "Warn: Fix the build has waited");
}

#[gpui_kit::test]
fn an_alert_level_is_the_first_word_of_the_line(cx: &mut TestAppContext) {
    let notifier = Rc::new(FakeNotifier::default());
    let opened = open_with(
        cx,
        answering(vec![reviews(0)], Vec::new()),
        Some(notifier.clone()),
    );
    let mut down = waiting(1);
    down.level = AlertLevel::Alert;
    dispatch(cx, &opened, raised(1, down));
    advance(cx, &opened, TELL_WINDOW);
    assert_eq!(status_text(cx, &opened), "Alert: Fix the build has waited");
    assert_eq!(notifier.posted()[0].title, "Alert: Reviews waiting");
}

#[gpui_kit::test]
fn a_model_that_was_loaded_before_the_shell_tells_only_what_comes_after(cx: &mut TestAppContext) {
    let notifier = Rc::new(FakeNotifier::default());
    let fake = Rc::new(FakeMonitors::default());
    fake.answer_monitors(Ok(vec![reviews(1)]));
    fake.answer_open_alerts(Ok(vec![waiting(1)]));
    cx.update(|cx| cx.set_reduce_motion(true));
    let mut options = ShellOptions {
        model: loaded_with(vec![reviews(1)], vec![waiting(1)]),
        monitor_commands: Some(fake),
        command_timeout: Some(TIMEOUT),
        notifier: Some(notifier.clone()),
        ..Default::default()
    };
    options
        .model
        .apply(Action::ConnectionChanged(Connection::Connected));
    let (window, _shell) = open_shell_options(cx, options, (1200., 800.));
    frame(cx, window);
    cx.executor().advance_clock(TELL_WINDOW * 2);
    frame(cx, window);
    assert!(notifier.posted().is_empty());
}
