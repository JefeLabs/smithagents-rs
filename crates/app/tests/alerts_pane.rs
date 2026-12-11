//! Headless checks of the Alerts entry, read only: the button on the rail
//! after Changes (its count of open alerts that are not muted and its dot in
//! the worst tone), the pane that says whose alerts and monitors these are,
//! the note that stands in for the rows while the lists are not known (never
//! "none" then), the rows with their cells in their tokens, `Try again`, and
//! the bottom pane it shares with Changes and a plugin's tool.
//!
//! Every shell here is offline, its monitor commands a [`FakeMonitors`], its
//! clock fixed; a wait is the test executor's clock.
//!
//! Kit names are imported one by one: with `test-support` on, a glob import
//! would bring in GPUI's `test` attribute and shadow the built-in `#[test]`.

mod common;

use std::rc::Rc;
use std::time::Duration;

use chrono::DateTime;
use common::monitors::{alert, alert_id, monitor, FakeMonitors, MonitorCall};
use common::tools::github_status;
use common::ui::{
    applied_selected_tile, dark_native, open_shell_options, painted_at, painted_at_centre_of,
    token_background,
};
use gpui_kit::base::Root;
use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{px, AppContext as _, ElementId, Entity, TestAppContext, WindowHandle};
use smithagents_app::alerts_vm::{CAP_TEXT, NO_ALERTS_TEXT, NO_MONITORS_TEXT, UNREAD_TEXT};
use smithagents_app::layout_store::BottomPaneLayout;
use smithagents_app::model::{Action, Connection};
use smithagents_app::shell::{Shell, ShellOptions};
use smithagents_app::shell_state::{Clock, ShellState};
use smithagents_app::table_vm::{LOADING_TEXT, TRY_AGAIN_LABEL};
use smithagents_app::tools_vm::{tool_button_id, tool_dot_id};
use smithagents_app::view_models::NOT_CONNECTED_TEXT;
use smithagents_app::views::alerts::{
    alert_level_dot_id, alert_mute_line_id, alert_row_id, monitor_enable_id, monitor_failure_id,
    monitor_row_id, monitor_state_dot_id, ALERTS_CLOSE_ID, ALERTS_NOTE_ID, ALERTS_OF_ID,
    ALERTS_RECOVERED_ID, ALERTS_RECOVERED_NOTE_ID, ALERTS_TITLE_ID, ALERTS_TRY_AGAIN_ID,
    ALERTS_VIEW_ID,
};
use smithagents_app::views::changes::CHANGES_VIEW_ID;
use smithagents_app::views::rail::{RAIL_ALERTS_DOT_ID, RAIL_ALERTS_ID, RAIL_CHANGES_ID};
use smithagents_app::views::tool_table::TOOL_TABLE_ID;
use smithagents_core::monitor::{Alert, AlertLevel, AlertRecord, Monitor, MonitorState};

const NOW: &str = "2026-12-06T09:00:00Z";
const TIMEOUT: Duration = Duration::from_secs(5);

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

fn drawn(cx: &mut TestAppContext, window: WindowHandle<Root>, id: impl Into<ElementId>) -> bool {
    let id = id.into();
    with_window(cx, window, |window, _| window.try_find(id).is_some())
}

/// Whether an element named exactly `label` is drawn anywhere.
fn says(cx: &mut TestAppContext, window: WindowHandle<Root>, label: &str) -> bool {
    with_window(cx, window, |window, _| {
        !window.find_all_by_label(label).is_empty()
    })
}

struct Opened {
    window: WindowHandle<Root>,
    shell: Entity<Shell>,
    state: Entity<ShellState>,
    fake: Rc<FakeMonitors>,
}

fn fixed_clock() -> Clock {
    Rc::new(|| DateTime::parse_from_rfc3339(NOW).unwrap_or_else(|e| panic!("{NOW} is a time: {e}")))
}

/// An offline shell from `options` in a tall window, its monitor commands
/// `fake`, its clock at [`NOW`], connected or not; the bottom pane is made
/// 900 px high, so every row of these tests is on screen.
fn open_with(
    cx: &mut TestAppContext,
    fake: Rc<FakeMonitors>,
    mut options: ShellOptions,
    connected: bool,
) -> Opened {
    cx.update(|cx| cx.set_reduce_motion(true));
    options.monitor_commands = Some(fake.clone());
    options.clock = Some(fixed_clock());
    options.command_timeout = Some(TIMEOUT);
    if connected {
        options
            .model
            .apply(Action::ConnectionChanged(Connection::Connected));
    }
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
    Opened {
        window,
        shell,
        state,
        fake,
    }
}

/// A fake that answers the connect's two calls with `monitors` and `alerts`.
fn answering(monitors: Vec<Monitor>, alerts: Vec<Alert>) -> Rc<FakeMonitors> {
    let fake = Rc::new(FakeMonitors::default());
    fake.answer_monitors(Ok(monitors));
    fake.answer_open_alerts(Ok(alerts));
    fake
}

fn open_alerts(cx: &mut TestAppContext, opened: &Opened) {
    click(cx, opened.window, RAIL_ALERTS_ID);
}

fn dispatch(cx: &mut TestAppContext, opened: &Opened, action: Action) {
    opened
        .state
        .update(cx, |state, cx| state.dispatch(action, cx));
    frame(cx, opened.window);
}

fn alert_shown(shell: &Entity<Shell>, cx: &mut TestAppContext) -> bool {
    shell.read_with(cx, |shell, _| shell.alerts_shown())
}

/// The colour the centre of the element `id` is painted with.
fn paint_of(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    id: impl Into<ElementId>,
) -> gpui_kit::Background {
    let id = id.into();
    with_window(cx, window, |window, _| {
        let at = window.find(id).bounds().center();
        painted_at(window, at)
    })
}

fn level(mut a: Alert, level: AlertLevel) -> Alert {
    a.level = level;
    a
}

fn muted(mut a: Alert) -> Alert {
    a.muted = true;
    a
}

#[gpui_kit::test]
fn the_rail_has_an_alerts_button_after_changes_and_it_opens_the_pane(cx: &mut TestAppContext) {
    let opened = open_with(cx, answering(vec![], vec![]), ShellOptions::default(), true);
    // The button follows Changes' on the rail.
    let (changes, alerts) = with_window(cx, opened.window, |window, _| {
        (
            window.find(RAIL_CHANGES_ID).bounds(),
            window.find(RAIL_ALERTS_ID).bounds(),
        )
    });
    assert!(alerts.origin.y > changes.origin.y);
    assert_eq!(alerts.origin.x, changes.origin.x);
    assert!(!drawn(cx, opened.window, ALERTS_VIEW_ID));
    open_alerts(cx, &opened);
    assert!(drawn(cx, opened.window, ALERTS_VIEW_ID));
    assert!(alert_shown(&opened.shell, cx));
    assert_eq!(
        text(cx, opened.window, ALERTS_TITLE_ID).as_deref(),
        Some("Alerts")
    );
    assert_eq!(
        text(cx, opened.window, ALERTS_OF_ID).as_deref(),
        Some("Alerts and monitors of the daemon on this computer.")
    );
    click(cx, opened.window, RAIL_ALERTS_ID);
    assert!(!drawn(cx, opened.window, ALERTS_VIEW_ID));
    assert!(!alert_shown(&opened.shell, cx));
    // Close closes it too.
    open_alerts(cx, &opened);
    click(cx, opened.window, ALERTS_CLOSE_ID);
    assert!(!drawn(cx, opened.window, ALERTS_VIEW_ID));
    assert!(!opened
        .shell
        .read_with(cx, |shell, cx| shell.bottom_pane_shown(cx)));
}

#[gpui_kit::test]
fn the_alerts_button_shown_paints_the_selected_tile(cx: &mut TestAppContext) {
    let opened = open_with(cx, answering(vec![], vec![]), ShellOptions::default(), true);
    let tile = applied_selected_tile(cx, &opened.shell);
    assert_ne!(
        painted_at_centre_of(cx, opened.window, RAIL_ALERTS_ID),
        tile
    );
    open_alerts(cx, &opened);
    assert!(alert_shown(&opened.shell, cx));
    assert_eq!(
        painted_at_centre_of(cx, opened.window, RAIL_ALERTS_ID),
        tile
    );
}

#[gpui_kit::test]
fn the_pane_never_says_none_while_the_lists_are_not_known(cx: &mut TestAppContext) {
    // Never connected: it says so.
    let opened = open_with(
        cx,
        answering(vec![], vec![]),
        ShellOptions::default(),
        false,
    );
    open_alerts(cx, &opened);
    assert_eq!(
        text(cx, opened.window, ALERTS_NOTE_ID).as_deref(),
        Some(NOT_CONNECTED_TEXT)
    );
    assert!(!says(cx, opened.window, NO_ALERTS_TEXT));
    assert!(!says(cx, opened.window, NO_MONITORS_TEXT));
    assert!(opened.fake.sent().is_empty());

    // Connected, the answers held: it says it loads.
    let fake = Rc::new(FakeMonitors::default());
    fake.hold_answers();
    let opened = open_with(cx, fake, ShellOptions::default(), true);
    open_alerts(cx, &opened);
    assert_eq!(
        text(cx, opened.window, ALERTS_NOTE_ID).as_deref(),
        Some(LOADING_TEXT)
    );
    assert!(!says(cx, opened.window, NO_ALERTS_TEXT));
    assert!(!says(cx, opened.window, NO_MONITORS_TEXT));

    // The monitors call refused: why, and Try again.
    let fake = Rc::new(FakeMonitors::default());
    fake.answer_monitors(Err(FakeMonitors::api_error(
        500,
        "internal",
        "database is locked",
    )));
    fake.answer_open_alerts(Ok(vec![]));
    let opened = open_with(cx, fake, ShellOptions::default(), true);
    open_alerts(cx, &opened);
    assert_eq!(
        text(cx, opened.window, ALERTS_NOTE_ID),
        Some(format!("{UNREAD_TEXT}database is locked"))
    );
    assert_eq!(
        text(cx, opened.window, ALERTS_TRY_AGAIN_ID).as_deref(),
        Some(TRY_AGAIN_LABEL)
    );
    assert!(!says(cx, opened.window, NO_ALERTS_TEXT));
    assert!(!says(cx, opened.window, NO_MONITORS_TEXT));
}

#[gpui_kit::test]
fn a_dropped_connection_never_says_none(cx: &mut TestAppContext) {
    // Read as empty, then the link drops.
    let opened = open_with(cx, answering(vec![], vec![]), ShellOptions::default(), true);
    open_alerts(cx, &opened);
    assert!(says(cx, opened.window, NO_ALERTS_TEXT));
    dispatch(
        cx,
        &opened,
        Action::ConnectionChanged(Connection::Reconnecting),
    );
    assert_eq!(
        text(cx, opened.window, ALERTS_NOTE_ID).as_deref(),
        Some(NOT_CONNECTED_TEXT)
    );
    assert!(!says(cx, opened.window, NO_ALERTS_TEXT));
    assert!(!says(cx, opened.window, NO_MONITORS_TEXT));
    // Connected again: the sections return.
    opened.fake.answer_monitors(Ok(vec![]));
    opened.fake.answer_open_alerts(Ok(vec![]));
    dispatch(
        cx,
        &opened,
        Action::ConnectionChanged(Connection::Connected),
    );
    assert_eq!(text(cx, opened.window, ALERTS_NOTE_ID), None);
    assert!(says(cx, opened.window, NO_ALERTS_TEXT));

    // With rows held: they stay drawn (the model keeps its lists through a
    // drop), the note says so, and a press says so on its row.
    let opened = open_with(
        cx,
        answering(vec![monitor("m1")], vec![alert(1, "m1")]),
        ShellOptions::default(),
        true,
    );
    open_alerts(cx, &opened);
    dispatch(
        cx,
        &opened,
        Action::ConnectionChanged(Connection::Reconnecting),
    );
    assert_eq!(
        text(cx, opened.window, ALERTS_NOTE_ID).as_deref(),
        Some(NOT_CONNECTED_TEXT)
    );
    assert!(drawn(cx, opened.window, alert_row_id(alert_id(1))));
    assert!(drawn(cx, opened.window, monitor_row_id("m1")));
    let sent_before = opened.fake.sent().len();
    click(cx, opened.window, monitor_enable_id("m1"));
    assert_eq!(opened.fake.sent().len(), sent_before, "nothing is sent");
    assert_eq!(
        text(cx, opened.window, monitor_failure_id("m1")).as_deref(),
        Some(NOT_CONNECTED_TEXT)
    );
    // `Show recovered` sends nothing while down and says so.
    click(cx, opened.window, ALERTS_RECOVERED_ID);
    assert_eq!(opened.fake.sent().len(), sent_before, "nothing is sent");
    assert_eq!(
        text(cx, opened.window, ALERTS_RECOVERED_NOTE_ID).as_deref(),
        Some(NOT_CONNECTED_TEXT)
    );
    opened.fake.answer_monitors(Ok(vec![monitor("m1")]));
    opened.fake.answer_open_alerts(Ok(vec![alert(1, "m1")]));
    dispatch(
        cx,
        &opened,
        Action::ConnectionChanged(Connection::Connected),
    );
    assert_eq!(text(cx, opened.window, ALERTS_NOTE_ID), None);
    assert!(drawn(cx, opened.window, alert_row_id(alert_id(1))));
}

#[gpui_kit::test]
fn a_known_empty_daemon_says_none_and_how_to_make_a_monitor(cx: &mut TestAppContext) {
    let opened = open_with(cx, answering(vec![], vec![]), ShellOptions::default(), true);
    open_alerts(cx, &opened);
    assert_eq!(text(cx, opened.window, ALERTS_NOTE_ID), None);
    assert!(says(cx, opened.window, NO_ALERTS_TEXT));
    assert!(says(cx, opened.window, NO_MONITORS_TEXT));
    assert!(says(cx, opened.window, "Open alerts"));
    assert!(says(cx, opened.window, "Monitors"));
}

#[gpui_kit::test]
fn alert_and_monitor_rows_show_their_cells_in_their_tokens(cx: &mut TestAppContext) {
    let mut checkout = monitor("checkout");
    checkout.label = "Checkout".into();
    checkout.state = MonitorState::Warn;
    checkout.open_alerts = 2;
    checkout.notes = vec!["no data from octo/alpha".into()];
    let mut sleeper = monitor("sleeper");
    sleeper.label = "Sleeper".into();
    sleeper.enabled = false;
    let opened_at = "2026-12-06T06:00:00Z"
        .parse()
        .unwrap_or_else(|e| panic!("a time: {e}"));
    let mut warn = level(alert(1, "checkout"), AlertLevel::Warn);
    warn.message = "Review waits".into();
    warn.opened_at = opened_at;
    let mut loud = level(alert(2, "checkout"), AlertLevel::Alert);
    loud.message = "Build is red".into();
    loud.opened_at = opened_at;
    let opened = open_with(
        cx,
        answering(vec![checkout, sleeper], vec![warn, loud]),
        ShellOptions::default(),
        true,
    );
    open_alerts(cx, &opened);
    let native = dark_native();
    // The model's order: the newest opened first. Each row's name is its
    // accessible label, one sentence.
    assert_eq!(
        text(cx, opened.window, alert_row_id(alert_id(1))).as_deref(),
        Some("Warn: Review waits, Checkout, Open for 3h")
    );
    assert_eq!(
        text(cx, opened.window, alert_row_id(alert_id(2))).as_deref(),
        Some("Alert: Build is red, Checkout, Open for 3h")
    );
    // The plugin is not loaded in these shells: it is named by its id.
    assert_eq!(
        text(cx, opened.window, monitor_row_id("checkout")).as_deref(),
        Some("Checkout, github: pulls, Warn, 2 open")
    );
    assert_eq!(
        text(cx, opened.window, monitor_row_id("sleeper")).as_deref(),
        Some("Sleeper, github: pulls, Off")
    );
    // The cells are in their tokens.
    assert_eq!(
        paint_of(cx, opened.window, alert_level_dot_id(alert_id(1))),
        token_background(&native, "status-warn")
    );
    assert_eq!(
        paint_of(cx, opened.window, alert_level_dot_id(alert_id(2))),
        token_background(&native, "status-error")
    );
    assert_eq!(
        paint_of(cx, opened.window, monitor_state_dot_id("checkout")),
        token_background(&native, "status-warn")
    );
    assert_eq!(
        paint_of(cx, opened.window, monitor_state_dot_id("sleeper")),
        token_background(&native, "muted-foreground")
    );
    // A note is shown, one line.
    assert!(says(cx, opened.window, "no data from octo/alpha"));
    // Reading sent the two reads and nothing else.
    assert_eq!(
        opened.fake.sent(),
        [
            MonitorCall::Monitors,
            MonitorCall::OpenAlerts {
                before: None,
                limit: 500
            }
        ]
    );
}

#[gpui_kit::test]
fn try_again_reads_again_and_a_good_answer_replaces_the_failure(cx: &mut TestAppContext) {
    let fake = Rc::new(FakeMonitors::default());
    fake.answer_monitors(Err(FakeMonitors::api_error(
        500,
        "internal",
        "database is locked",
    )));
    fake.answer_open_alerts(Ok(vec![]));
    let opened = open_with(cx, fake, ShellOptions::default(), true);
    open_alerts(cx, &opened);
    assert!(drawn(cx, opened.window, ALERTS_TRY_AGAIN_ID));
    opened.fake.answer_monitors(Ok(vec![monitor("m1")]));
    opened.fake.answer_open_alerts(Ok(vec![alert(1, "m1")]));
    click(cx, opened.window, ALERTS_TRY_AGAIN_ID);
    assert_eq!(
        opened
            .fake
            .sent()
            .iter()
            .filter(|call| **call == MonitorCall::Monitors)
            .count(),
        2
    );
    assert!(!drawn(cx, opened.window, ALERTS_TRY_AGAIN_ID));
    assert!(drawn(cx, opened.window, alert_row_id(alert_id(1))));
    assert!(drawn(cx, opened.window, monitor_row_id("m1")));
}

#[gpui_kit::test]
fn the_button_counts_open_alerts_that_are_not_muted_and_dots_in_the_worst_tone(
    cx: &mut TestAppContext,
) {
    let alerts = vec![
        level(alert(1, "m1"), AlertLevel::Warn),
        level(alert(2, "m1"), AlertLevel::Alert),
        muted(level(alert(3, "m1"), AlertLevel::Alert)),
    ];
    let opened = open_with(
        cx,
        answering(vec![monitor("m1")], alerts),
        ShellOptions::default(),
        true,
    );
    let native = dark_native();
    assert_eq!(
        text(cx, opened.window, RAIL_ALERTS_ID).as_deref(),
        Some("Alerts (2 open)")
    );
    assert_eq!(
        paint_of(cx, opened.window, RAIL_ALERTS_DOT_ID),
        token_background(&native, "status-error")
    );
    // Only the warn one is left that counts: the dot is warn's.
    dispatch(
        cx,
        &opened,
        Action::AlertUpserted(muted(level(alert(2, "m1"), AlertLevel::Alert))),
    );
    assert_eq!(
        text(cx, opened.window, RAIL_ALERTS_ID).as_deref(),
        Some("Alerts (1 open)")
    );
    assert_eq!(
        paint_of(cx, opened.window, RAIL_ALERTS_DOT_ID),
        token_background(&native, "status-warn")
    );
    // Nothing that counts: the plain name and no dot.
    dispatch(
        cx,
        &opened,
        Action::AlertUpserted(muted(level(alert(1, "m1"), AlertLevel::Warn))),
    );
    assert_eq!(
        text(cx, opened.window, RAIL_ALERTS_ID).as_deref(),
        Some("Alerts")
    );
    assert!(!drawn(cx, opened.window, RAIL_ALERTS_DOT_ID));
}

#[gpui_kit::test]
fn a_tool_button_carries_the_dot_of_its_alerts(cx: &mut TestAppContext) {
    let mut about_pulls = alert(1, "m1");
    about_pulls.record = Some(AlertRecord {
        plugin_id: "github".into(),
        resource: "pull_request".into(),
        id: "r1".into(),
        title: "A record".into(),
    });
    let opened = open_with(
        cx,
        answering(vec![monitor("m1")], vec![about_pulls.clone()]),
        ShellOptions::default(),
        true,
    );
    let status = github_status();
    let tools = status.tools.clone();
    dispatch(
        cx,
        &opened,
        Action::PluginsLoaded {
            plugins: vec![status],
            tools,
        },
    );
    let native = dark_native();
    // The tool that shows the record's resource has the dot, in warn's token,
    // and says so aloud; the others have none.
    assert_eq!(
        paint_of(cx, opened.window, tool_dot_id("github:pulls")),
        token_background(&native, "status-warn")
    );
    assert_eq!(
        text(cx, opened.window, tool_button_id("github:pulls")).as_deref(),
        Some("Pull requests (GitHub, 1 open alert)")
    );
    assert!(!drawn(cx, opened.window, tool_dot_id("github:issues")));
    assert_eq!(
        text(cx, opened.window, tool_button_id("github:issues")).as_deref(),
        Some("Issues (GitHub)")
    );
    // The level moves the dot's token.
    let mut worse = about_pulls.clone();
    worse.level = AlertLevel::Alert;
    dispatch(cx, &opened, Action::AlertUpserted(worse));
    assert_eq!(
        paint_of(cx, opened.window, tool_dot_id("github:pulls")),
        token_background(&native, "status-error")
    );
    // Muted, it marks nothing.
    dispatch(cx, &opened, Action::AlertUpserted(muted(about_pulls)));
    assert!(!drawn(cx, opened.window, tool_dot_id("github:pulls")));
    assert_eq!(
        text(cx, opened.window, tool_button_id("github:pulls")).as_deref(),
        Some("Pull requests (GitHub)")
    );
}

#[gpui_kit::test]
fn alerts_changes_and_a_tool_take_turns_in_the_bottom_pane(cx: &mut TestAppContext) {
    let opened = open_with(cx, answering(vec![], vec![]), ShellOptions::default(), true);
    let status = github_status();
    let tools = status.tools.clone();
    dispatch(
        cx,
        &opened,
        Action::PluginsLoaded {
            plugins: vec![status],
            tools,
        },
    );
    click(cx, opened.window, tool_button_id("github:issues"));
    assert!(drawn(cx, opened.window, TOOL_TABLE_ID));
    // Changes, then Alerts: only Alerts is drawn.
    click(cx, opened.window, RAIL_CHANGES_ID);
    assert!(drawn(cx, opened.window, CHANGES_VIEW_ID));
    open_alerts(cx, &opened);
    assert!(drawn(cx, opened.window, ALERTS_VIEW_ID));
    assert!(!drawn(cx, opened.window, CHANGES_VIEW_ID));
    assert!(!drawn(cx, opened.window, TOOL_TABLE_ID));
    assert!(opened
        .shell
        .read_with(cx, |shell, _| !shell.changes_shown()));
    assert!(opened
        .shell
        .read_with(cx, |shell, cx| shell.shown_tools(cx).is_empty()));
    // And back: Changes takes the pane from Alerts.
    click(cx, opened.window, RAIL_CHANGES_ID);
    assert!(drawn(cx, opened.window, CHANGES_VIEW_ID));
    assert!(!drawn(cx, opened.window, ALERTS_VIEW_ID));
    assert!(!alert_shown(&opened.shell, cx));
    // A bottom tool takes it from Alerts.
    open_alerts(cx, &opened);
    click(cx, opened.window, tool_button_id("github:issues"));
    assert!(drawn(cx, opened.window, TOOL_TABLE_ID));
    assert!(!drawn(cx, opened.window, ALERTS_VIEW_ID));
    assert!(!drawn(cx, opened.window, CHANGES_VIEW_ID));
    assert!(!alert_shown(&opened.shell, cx));
    // The tool is not closed by a press while Alerts is drawn over it: it
    // is shown again.
    open_alerts(cx, &opened);
    click(cx, opened.window, tool_button_id("github:issues"));
    assert!(drawn(cx, opened.window, TOOL_TABLE_ID));
    // Closing and opening again works, and nothing was saved for Alerts.
    open_alerts(cx, &opened);
    click(cx, opened.window, RAIL_ALERTS_ID);
    assert!(!opened
        .shell
        .read_with(cx, |shell, cx| shell.bottom_pane_shown(cx)));
    open_alerts(cx, &opened);
    assert!(drawn(cx, opened.window, ALERTS_VIEW_ID));
    assert_eq!(
        opened
            .state
            .read_with(cx, |state, _| state.bottom_tool().map(str::to_owned))
            .as_deref(),
        Some("github:issues")
    );
}

#[gpui_kit::test]
fn closing_alerts_gives_the_focus_back_to_where_it_was_before_the_pane(cx: &mut TestAppContext) {
    let opened = open_with(cx, answering(vec![], vec![]), ShellOptions::default(), true);
    // The focus is somewhere in the window (the first place Tab reaches).
    with_window(cx, opened.window, |window, cx| window.press("tab", cx));
    frame(cx, opened.window);
    let before = with_window(cx, opened.window, |window, cx| window.focused(cx));
    assert!(before.is_some());
    let shell = opened.shell.clone();
    let select = |cx: &mut TestAppContext| {
        let shell = shell.clone();
        cx.update_window(opened.window.into(), |_, window, cx| {
            shell.update(cx, |shell, cx| shell.select_alerts(window, cx))
        })
        .unwrap_or_else(|e| panic!("the window is gone: {e}"));
        frame(cx, opened.window);
    };
    select(cx);
    assert!(drawn(cx, opened.window, ALERTS_VIEW_ID));
    assert!(with_window(cx, opened.window, |window, _| window
        .find(ALERTS_VIEW_ID)
        .focused()
        == Some(true)));
    select(cx);
    assert!(!drawn(cx, opened.window, ALERTS_VIEW_ID));
    let after = with_window(cx, opened.window, |window, cx| window.focused(cx));
    assert_eq!(after, before);
}

#[gpui_kit::test]
fn a_muted_alert_row_is_drawn_muted_and_a_capped_list_shows_the_cap_note(cx: &mut TestAppContext) {
    let mut muted_until = muted(alert(2, "m1"));
    muted_until.muted_until = Some(
        "2026-12-06T10:00:00Z"
            .parse()
            .unwrap_or_else(|e| panic!("a time: {e}")),
    );
    let alerts = vec![alert(1, "m1"), muted(alert(3, "m1")), muted_until];
    let opened = open_with(
        cx,
        answering(vec![monitor("m1")], alerts),
        ShellOptions::default(),
        true,
    );
    open_alerts(cx, &opened);
    let label = |cx: &mut TestAppContext, n: u32| {
        text(cx, opened.window, alert_row_id(alert_id(n))).unwrap_or_default()
    };
    // A muted alert's row says so, as every row's name does; one that is not
    // muted does not.
    assert!(!label(cx, 1).contains("Muted"), "{}", label(cx, 1));
    assert!(label(cx, 3).ends_with(", Muted"), "{}", label(cx, 3));
    assert!(label(cx, 2).contains(", Muted until "), "{}", label(cx, 2));
    // The line the row draws is its own element, apart from its name.
    assert!(!drawn(cx, opened.window, alert_mute_line_id(alert_id(1))));
    assert_eq!(
        text(cx, opened.window, alert_mute_line_id(alert_id(3))).as_deref(),
        Some("Muted")
    );
    assert_eq!(
        text(cx, opened.window, alert_mute_line_id(alert_id(2))).as_deref(),
        Some("Muted until Dec 6, 2026, 10:00 AM")
    );
    // Not capped: no note.
    assert!(!says(cx, opened.window, CAP_TEXT));
    // A list the read could not finish (a third page may exist) says so.
    dispatch(
        cx,
        &opened,
        Action::MonitorsLoaded {
            monitors: vec![monitor("m1")],
            alerts: vec![alert(1, "m1")],
            capped: true,
        },
    );
    assert!(says(cx, opened.window, CAP_TEXT));
}

#[gpui_kit::test]
fn the_shell_without_commands_still_draws_the_pane_and_says_not_connected(cx: &mut TestAppContext) {
    cx.update(|cx| cx.set_reduce_motion(true));
    let (window, _shell) = open_shell_options(cx, ShellOptions::default(), (1200., 800.));
    frame(cx, window);
    click(cx, window, RAIL_ALERTS_ID);
    assert!(drawn(cx, window, ALERTS_VIEW_ID));
    assert_eq!(
        text(cx, window, ALERTS_NOTE_ID).as_deref(),
        Some(NOT_CONNECTED_TEXT)
    );
    assert!(!says(cx, window, NO_ALERTS_TEXT));
    assert!(!says(cx, window, NO_MONITORS_TEXT));
}
