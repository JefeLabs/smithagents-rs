//! Headless checks of what the Alerts entry's buttons do: muting an alert or
//! a monitor (a menu of three spans), turning a monitor on and off, deleting
//! a person's monitor after a question, a refusal or a silent daemon shown
//! on the row, one command out at a time for a row, and the recovered
//! history read on demand.
//!
//! Every shell here is offline, its monitor commands a [`FakeMonitors`], its
//! clock fixed; a wait is the test executor's clock, and no notification is
//! shown (a [`FakeNotifier`] records what it is asked for).
//!
//! Kit names are imported one by one: with `test-support` on, a glob import
//! would bring in GPUI's `test` attribute and shadow the built-in `#[test]`.

mod common;

use std::rc::Rc;
use std::time::Duration;

use chrono::{DateTime, TimeDelta, Utc};
use common::monitors::{
    alert, alert_id, event, monitor, recovered, FakeMonitors, FakeNotifier, MonitorCall,
};
use common::ui::open_shell_options;
use gpui_kit::base::Root;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{px, AppContext as _, ElementId, Entity, TestAppContext, WindowHandle};
use smithagents_app::alerts_vm::{
    delete_body, MuteFor, CHANGE_SILENT_TEXT, DELETE_TITLE, HIDE_RECOVERED_LABEL,
    NO_RECOVERED_TEXT, RECOVERED_NOTE, SHOW_RECOVERED_LABEL,
};
use smithagents_app::layout_store::BottomPaneLayout;
use smithagents_app::model::{Action, Connection};
use smithagents_app::shell::ShellOptions;
use smithagents_app::shell_state::{Clock, ShellState};
use smithagents_app::views::alerts::{
    alert_mute_choice_id, alert_mute_id, alert_row_id, monitor_delete_id, monitor_edit_id,
    monitor_enable_id, monitor_mute_id, monitor_row_id, recovered_row_id, ALERTS_DELETE_CANCEL_ID,
    ALERTS_DELETE_CONFIRM_ID, ALERTS_DELETE_TEXT_ID, ALERTS_DELETE_TITLE_ID, ALERTS_RECOVERED_ID,
    ALERTS_RECOVERED_NOTE_ID,
};
use smithagents_app::views::alerts_watch::REREAD_GAP;
use smithagents_app::views::rail::RAIL_ALERTS_ID;
use smithagents_core::event::EventKind;
use smithagents_core::monitor::{Alert, Monitor, MonitorOrigin};

const NOW: &str = "2026-12-06T09:00:00Z";
const TIMEOUT: Duration = Duration::from_secs(5);

fn now() -> DateTime<Utc> {
    NOW.parse()
        .unwrap_or_else(|e| panic!("{NOW} is a time: {e}"))
}

fn frame(cx: &mut TestAppContext, window: WindowHandle<Root>) {
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| window.render_frame(cx))
        .unwrap_or_else(|e| panic!("the window is gone: {e}"));
    cx.run_until_parked();
}

fn with_window<R>(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    f: impl FnOnce(&mut gpui_kit::Window, &mut gpui_kit::App) -> R,
) -> R {
    let mut out = None;
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        out = Some(f(window, cx));
    })
    .unwrap_or_else(|e| panic!("the window is gone: {e}"));
    out.unwrap_or_else(|| panic!("the window's closure did not run"))
}

fn click(cx: &mut TestAppContext, window: WindowHandle<Root>, id: impl Into<ElementId>) {
    let id = id.into();
    with_window(cx, window, |window, cx| window.click(id, cx));
    frame(cx, window);
}

/// Clicks the entry `id` of the open menu.
fn choose(cx: &mut TestAppContext, window: WindowHandle<Root>, id: impl Into<ElementId>) {
    let id = id.into();
    with_window(cx, window, |window, cx| {
        window.within("popup-menu").click(id, cx)
    });
    frame(cx, window);
}

fn press(cx: &mut TestAppContext, window: WindowHandle<Root>, key: &str) {
    with_window(cx, window, |window, cx| window.press(key, cx));
    frame(cx, window);
}

/// What the element `id` reads to assistive technology: a `Label`'s text
/// (its value), else its name; `None` when it is not drawn.
fn text(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    id: impl Into<ElementId>,
) -> Option<String> {
    let id = id.into();
    with_window(cx, window, |window, _| {
        window
            .try_find(id)
            .and_then(|element| element.value().or(element.label()).map(str::to_owned))
    })
}

fn row_text(cx: &mut TestAppContext, window: WindowHandle<Root>, id: ElementId) -> String {
    text(cx, window, id).unwrap_or_default()
}

fn drawn(cx: &mut TestAppContext, window: WindowHandle<Root>, id: impl Into<ElementId>) -> bool {
    let id = id.into();
    with_window(cx, window, |window, _| window.try_find(id).is_some())
}

/// Whether the button `id` is drawn and not disabled.
fn enabled(cx: &mut TestAppContext, window: WindowHandle<Root>, id: impl Into<ElementId>) -> bool {
    let id = id.into();
    with_window(cx, window, |window, _| {
        window
            .try_find(id)
            .is_some_and(|element| element.disabled() != Some(true))
    })
}

struct Opened {
    window: WindowHandle<Root>,
    state: Entity<ShellState>,
    fake: Rc<FakeMonitors>,
    notifier: Rc<FakeNotifier>,
}

fn fixed_clock() -> Clock {
    Rc::new(|| DateTime::parse_from_rfc3339(NOW).unwrap_or_else(|e| panic!("{NOW} is a time: {e}")))
}

/// A connected offline shell whose monitor commands are a fake that answers
/// the connect's reads with `monitors` and `alerts`, with the Alerts entry
/// open in a tall window.
fn open_alerts(cx: &mut TestAppContext, monitors: Vec<Monitor>, alerts: Vec<Alert>) -> Opened {
    cx.update(|cx| cx.set_reduce_motion(true));
    let fake = Rc::new(FakeMonitors::default());
    fake.answer_monitors(Ok(monitors));
    fake.answer_open_alerts(Ok(alerts));
    let notifier = Rc::new(FakeNotifier::default());
    let mut options = ShellOptions {
        monitor_commands: Some(fake.clone()),
        clock: Some(fixed_clock()),
        command_timeout: Some(TIMEOUT),
        notifier: Some(notifier.clone()),
        ..Default::default()
    };
    options
        .model
        .apply(Action::ConnectionChanged(Connection::Connected));
    let (window, shell) = open_shell_options(cx, options, (1200., 1400.));
    let state = shell.read_with(cx, |shell, _| shell.state().clone());
    let chrome = shell.read_with(cx, |shell, _| shell.services().chrome.clone());
    chrome.update(cx, |chrome, cx| {
        chrome.set_bottom_layout(
            BottomPaneLayout {
                open: false,
                height: px(900.),
            },
            cx,
        )
    });
    frame(cx, window);
    click(cx, window, RAIL_ALERTS_ID);
    Opened {
        window,
        state,
        fake,
        notifier,
    }
}

fn muted_for(mut a: Alert, until: Option<DateTime<Utc>>) -> Alert {
    a.muted = true;
    a.muted_until = until;
    a
}

#[gpui_kit::test]
fn muting_an_alert_for_an_hour_sends_the_end_time_from_the_clock(cx: &mut TestAppContext) {
    let opened = open_alerts(cx, vec![monitor("m1")], vec![alert(1, "m1")]);
    let end = now() + TimeDelta::hours(1);
    opened
        .fake
        .answer_alert(Ok(muted_for(alert(1, "m1"), Some(end))));
    click(cx, opened.window, alert_mute_id(alert_id(1)));
    // The menu offers the three spans, in words.
    for choice in [MuteFor::Hour, MuteFor::Day, MuteFor::Unmuted] {
        assert_eq!(
            text(cx, opened.window, alert_mute_choice_id(choice)).as_deref(),
            Some(choice.label())
        );
    }
    choose(cx, opened.window, alert_mute_choice_id(MuteFor::Hour));
    assert_eq!(
        opened.fake.sent().last(),
        Some(&MonitorCall::MuteAlert {
            id: alert_id(1),
            until: Some(end)
        })
    );
    let label = row_text(cx, opened.window, alert_row_id(alert_id(1)));
    assert!(
        label.ends_with("Muted until Dec 6, 2026, 10:00 AM"),
        "{label}"
    );
}

#[gpui_kit::test]
fn until_i_unmute_sends_no_end_and_unmute_ends_it(cx: &mut TestAppContext) {
    let opened = open_alerts(cx, vec![monitor("m1")], vec![alert(1, "m1")]);
    let id = alert_id(1);
    opened
        .fake
        .answer_alert(Ok(muted_for(alert(1, "m1"), None)));
    click(cx, opened.window, alert_mute_id(id));
    choose(cx, opened.window, alert_mute_choice_id(MuteFor::Unmuted));
    assert!(row_text(cx, opened.window, alert_row_id(id)).ends_with(", Muted"));
    // The button now reads Unmute, and ends the mute.
    assert_eq!(
        text(cx, opened.window, alert_mute_id(id)).as_deref(),
        Some("Unmute")
    );
    opened.fake.answer_alert(Ok(alert(1, "m1")));
    click(cx, opened.window, alert_mute_id(id));
    let sent = opened.fake.sent();
    assert_eq!(
        sent[sent.len() - 2..],
        [
            MonitorCall::MuteAlert { id, until: None },
            MonitorCall::UnmuteAlert(id)
        ]
    );
    assert!(!row_text(cx, opened.window, alert_row_id(id)).contains("Muted"));
    assert_eq!(
        text(cx, opened.window, alert_mute_id(id)).as_deref(),
        Some("Mute")
    );
}

#[gpui_kit::test]
fn an_alert_of_a_muted_monitor_has_no_mute_buttons_and_the_monitor_row_has_the_unmute(
    cx: &mut TestAppContext,
) {
    let mut m1 = monitor("m1");
    m1.muted = true;
    m1.open_alerts = 1;
    // The daemon reads an alert as muted by its own mute or its monitor's.
    let opened = open_alerts(cx, vec![m1], vec![muted_for(alert(1, "m1"), None)]);
    assert!(drawn(cx, opened.window, alert_row_id(alert_id(1))));
    assert!(row_text(cx, opened.window, alert_row_id(alert_id(1))).ends_with(", Muted"));
    assert!(!drawn(cx, opened.window, alert_mute_id(alert_id(1))));
    assert_eq!(
        text(cx, opened.window, monitor_mute_id("m1")).as_deref(),
        Some("Unmute")
    );
    opened.fake.answer_monitor(Ok(monitor("m1")));
    click(cx, opened.window, monitor_mute_id("m1"));
    assert_eq!(
        opened.fake.sent().last(),
        Some(&MonitorCall::UnmuteMonitor("m1".into()))
    );
    // The daemon's event for the alert follows; the monitor no longer
    // muted, the alert has its button again.
    opened.state.update(cx, |state, cx| {
        state.dispatch(Action::AlertUpserted(alert(1, "m1")), cx)
    });
    frame(cx, opened.window);
    assert!(drawn(cx, opened.window, alert_mute_id(alert_id(1))));
    assert!(!row_text(cx, opened.window, alert_row_id(alert_id(1))).contains("Muted"));
}

#[gpui_kit::test]
fn a_monitor_is_muted_from_its_menu(cx: &mut TestAppContext) {
    let opened = open_alerts(cx, vec![monitor("m1")], vec![]);
    let end = now() + TimeDelta::days(1);
    let mut muted = monitor("m1");
    muted.muted = true;
    muted.muted_until = Some(end);
    opened.fake.answer_monitor(Ok(muted));
    click(cx, opened.window, monitor_mute_id("m1"));
    choose(cx, opened.window, alert_mute_choice_id(MuteFor::Day));
    assert_eq!(
        opened.fake.sent().last(),
        Some(&MonitorCall::MuteMonitor {
            id: "m1".into(),
            until: Some(end)
        })
    );
    let label = row_text(cx, opened.window, monitor_row_id("m1"));
    assert!(
        label.ends_with("Muted until Dec 7, 2026, 9:00 AM"),
        "{label}"
    );
}

#[gpui_kit::test]
fn a_monitor_turns_off_and_on_and_reads_off_between(cx: &mut TestAppContext) {
    let opened = open_alerts(cx, vec![monitor("m1")], vec![]);
    assert_eq!(
        text(cx, opened.window, monitor_enable_id("m1")).as_deref(),
        Some("Turn off")
    );
    let mut off = monitor("m1");
    off.enabled = false;
    opened.fake.answer_monitor(Ok(off));
    click(cx, opened.window, monitor_enable_id("m1"));
    assert_eq!(
        opened.fake.sent().last(),
        Some(&MonitorCall::Enable {
            id: "m1".into(),
            enabled: false
        })
    );
    assert!(row_text(cx, opened.window, monitor_row_id("m1")).contains("Off"));
    assert_eq!(
        text(cx, opened.window, monitor_enable_id("m1")).as_deref(),
        Some("Turn on")
    );
    opened.fake.answer_monitor(Ok(monitor("m1")));
    click(cx, opened.window, monitor_enable_id("m1"));
    assert_eq!(
        opened.fake.sent().last(),
        Some(&MonitorCall::Enable {
            id: "m1".into(),
            enabled: true
        })
    );
    assert!(!row_text(cx, opened.window, monitor_row_id("m1")).contains("Off"));
}

#[gpui_kit::test]
fn a_plugins_monitor_has_no_edit_or_delete_and_a_person_s_has_delete(cx: &mut TestAppContext) {
    let mut plugin = monitor("github:review-waiting");
    plugin.origin = MonitorOrigin::Plugin {
        plugin_id: "github".into(),
    };
    let opened = open_alerts(cx, vec![plugin, monitor("m2")], vec![]);
    let window = opened.window;
    assert!(!drawn(cx, window, monitor_edit_id("github:review-waiting")));
    assert!(!drawn(
        cx,
        window,
        monitor_delete_id("github:review-waiting")
    ));
    assert!(drawn(cx, window, monitor_delete_id("m2")));
    assert!(!drawn(cx, window, monitor_edit_id("m2"))); // Edit… is Task 10's
    assert!(drawn(
        cx,
        window,
        monitor_enable_id("github:review-waiting")
    ));
    assert!(drawn(cx, window, monitor_mute_id("github:review-waiting")));
}

#[gpui_kit::test]
fn delete_asks_first_and_enter_does_not_delete(cx: &mut TestAppContext) {
    let opened = open_alerts(cx, vec![monitor("m2")], vec![]);
    let window = opened.window;
    let deletes = |opened: &Opened| {
        opened
            .fake
            .sent()
            .iter()
            .filter(|call| matches!(call, MonitorCall::Delete(_)))
            .count()
    };
    // The question, in the design's words.
    click(cx, window, monitor_delete_id("m2"));
    assert_eq!(
        text(cx, window, ALERTS_DELETE_TITLE_ID).as_deref(),
        Some(DELETE_TITLE)
    );
    assert_eq!(
        text(cx, window, ALERTS_DELETE_TEXT_ID),
        Some(delete_body("this computer"))
    );
    // Enter means Cancel: the question closes and nothing is sent.
    press(cx, window, "enter");
    assert!(!drawn(cx, window, ALERTS_DELETE_TITLE_ID));
    assert_eq!(deletes(&opened), 0);
    // Cancel too.
    click(cx, window, monitor_delete_id("m2"));
    click(cx, window, ALERTS_DELETE_CANCEL_ID);
    assert!(!drawn(cx, window, ALERTS_DELETE_TITLE_ID));
    assert_eq!(deletes(&opened), 0);
    assert!(drawn(cx, window, monitor_row_id("m2")));
    // Delete does.
    opened.fake.answer_delete(Ok(()));
    click(cx, window, monitor_delete_id("m2"));
    click(cx, window, ALERTS_DELETE_CONFIRM_ID);
    assert_eq!(
        opened.fake.sent().last(),
        Some(&MonitorCall::Delete("m2".into()))
    );
    assert!(!drawn(cx, window, ALERTS_DELETE_TITLE_ID));
    assert!(!drawn(cx, window, monitor_row_id("m2")));
    // The daemon publishes a delete as a turn off: that late update, and the
    // read it asks for, do not bring the row back.
    let mut off = monitor("m2");
    off.enabled = false;
    opened.fake.answer_monitors(Ok(vec![]));
    opened.fake.answer_open_alerts(Ok(vec![]));
    opened.state.update(cx, |state, cx| {
        state.dispatch(event(5, EventKind::MonitorUpdated(off)), cx)
    });
    frame(cx, window);
    assert!(!drawn(cx, window, monitor_row_id("m2")));
    cx.executor().advance_clock(REREAD_GAP);
    frame(cx, window);
    assert!(!drawn(cx, window, monitor_row_id("m2")));
}

#[gpui_kit::test]
fn a_refusal_is_shown_on_its_row_as_the_daemon_gave_it_and_the_button_is_free_again(
    cx: &mut TestAppContext,
) {
    let opened = open_alerts(cx, vec![monitor("m2")], vec![]);
    let message =
        "a monitor a plugin ships cannot be changed or deleted: turn it on or off, or mute it";
    opened.fake.answer_monitor(Err(FakeMonitors::api_error(
        409,
        "monitor_not_editable",
        message,
    )));
    click(cx, opened.window, monitor_enable_id("m2"));
    let label = row_text(cx, opened.window, monitor_row_id("m2"));
    assert!(label.ends_with(message), "{label}");
    assert!(enabled(cx, opened.window, monitor_enable_id("m2")));
    // The row did not change, and the next try is sent.
    assert!(!label.contains("Off"));
    let mut off = monitor("m2");
    off.enabled = false;
    opened.fake.answer_monitor(Ok(off));
    click(cx, opened.window, monitor_enable_id("m2"));
    // A success clears what the refusal said.
    let label = row_text(cx, opened.window, monitor_row_id("m2"));
    assert!(!label.contains(message), "{label}");
    assert!(label.contains("Off"), "{label}");
}

#[gpui_kit::test]
fn a_silent_daemon_says_to_look_at_the_row(cx: &mut TestAppContext) {
    let opened = open_alerts(cx, vec![monitor("m2")], vec![]);
    opened.fake.hold_answers();
    click(cx, opened.window, monitor_enable_id("m2"));
    assert!(!enabled(cx, opened.window, monitor_enable_id("m2")));
    cx.executor()
        .advance_clock(TIMEOUT + Duration::from_secs(1));
    frame(cx, opened.window);
    assert!(row_text(cx, opened.window, monitor_row_id("m2")).contains(CHANGE_SILENT_TEXT));
    // The button is free again.
    assert!(enabled(cx, opened.window, monitor_enable_id("m2")));
}

#[gpui_kit::test]
fn a_connection_that_drops_says_to_look_at_the_row(cx: &mut TestAppContext) {
    let opened = open_alerts(cx, vec![monitor("m2")], vec![]);
    opened.fake.hold_answers();
    click(cx, opened.window, monitor_enable_id("m2"));
    assert!(!enabled(cx, opened.window, monitor_enable_id("m2")));
    opened.state.update(cx, |state, cx| {
        state.dispatch(Action::ConnectionChanged(Connection::Reconnecting), cx)
    });
    frame(cx, opened.window);
    assert!(row_text(cx, opened.window, monitor_row_id("m2")).contains(CHANGE_SILENT_TEXT));
    assert!(enabled(cx, opened.window, monitor_enable_id("m2")));
}

#[gpui_kit::test]
fn a_second_press_while_a_command_is_out_sends_nothing(cx: &mut TestAppContext) {
    let opened = open_alerts(cx, vec![monitor("m2")], vec![]);
    opened.fake.hold_answers();
    click(cx, opened.window, monitor_enable_id("m2"));
    click(cx, opened.window, monitor_enable_id("m2"));
    let enables = opened
        .fake
        .sent()
        .iter()
        .filter(|call| matches!(call, MonitorCall::Enable { .. }))
        .count();
    assert_eq!(enables, 1);
}

#[gpui_kit::test]
fn show_recovered_reads_the_newest_hundred_and_hide_drops_them(cx: &mut TestAppContext) {
    let opened = open_alerts(cx, vec![monitor("m1")], vec![alert(1, "m1")]);
    let window = opened.window;
    assert_eq!(
        text(cx, window, ALERTS_RECOVERED_ID).as_deref(),
        Some(SHOW_RECOVERED_LABEL)
    );
    assert!(!drawn(cx, window, ALERTS_RECOVERED_NOTE_ID));
    opened.fake.answer_recovered(Ok(vec![
        recovered(alert(7, "m1")),
        recovered(alert(6, "m1")),
    ]));
    click(cx, window, ALERTS_RECOVERED_ID);
    assert_eq!(
        opened.fake.sent().last(),
        Some(&MonitorCall::RecoveredAlerts { limit: 100 })
    );
    assert_eq!(
        text(cx, window, ALERTS_RECOVERED_NOTE_ID).as_deref(),
        Some(RECOVERED_NOTE)
    );
    assert_eq!(
        text(cx, window, ALERTS_RECOVERED_ID).as_deref(),
        Some(HIDE_RECOVERED_LABEL)
    );
    // The cells of an open row, with no age and no buttons.
    let label = row_text(cx, window, recovered_row_id(alert_id(7)));
    assert_eq!(label, "Warn: alert 7, Monitor m1");
    assert!(drawn(cx, window, recovered_row_id(alert_id(6))));
    assert!(!drawn(cx, window, alert_mute_id(alert_id(7))));
    // They are not open alerts: the open row and the count are as they were.
    assert!(drawn(cx, window, alert_row_id(alert_id(1))));
    assert!(!drawn(cx, window, alert_row_id(alert_id(7))));
    assert_eq!(
        text(cx, window, RAIL_ALERTS_ID).as_deref(),
        Some("Alerts (1 open)")
    );
    // Hide drops them.
    click(cx, window, ALERTS_RECOVERED_ID);
    assert!(!drawn(cx, window, recovered_row_id(alert_id(7))));
    assert!(!drawn(cx, window, ALERTS_RECOVERED_NOTE_ID));
    assert_eq!(
        text(cx, window, ALERTS_RECOVERED_ID).as_deref(),
        Some(SHOW_RECOVERED_LABEL)
    );
    // An empty answer says so.
    opened.fake.answer_recovered(Ok(vec![]));
    click(cx, window, ALERTS_RECOVERED_ID);
    assert_eq!(
        text(cx, window, ALERTS_RECOVERED_NOTE_ID).as_deref(),
        Some(NO_RECOVERED_TEXT)
    );
    // A refusal says why, as the daemon gave it.
    click(cx, window, ALERTS_RECOVERED_ID);
    opened.fake.answer_recovered(Err(FakeMonitors::api_error(
        500,
        "internal",
        "database is locked",
    )));
    click(cx, window, ALERTS_RECOVERED_ID);
    assert_eq!(
        text(cx, window, ALERTS_RECOVERED_NOTE_ID).as_deref(),
        Some("database is locked")
    );
    // Nothing recovered is told.
    assert!(opened.notifier.posted().is_empty());
}
