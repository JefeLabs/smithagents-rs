//! Headless checks of the monitor's sheet: a table's filter saved as a
//! monitor, and a person's monitor edited from the Alerts entry. The sheet
//! shows its title, two context lines, the `Alert on` choice and the boxes of
//! the kind chosen (a change of kind keeps Name, the waits and Message as
//! typed); Save checks first and sends nothing while a problem is drawn; one
//! create at a time, never a second one by itself; a refusal is shown as the
//! daemon gave it and keeps what was typed; no answer says to look in Alerts
//! and has the watch read the lists once more; Enter and an outside click
//! neither save nor close.
//!
//! Every shell here is offline and connected, its monitor commands a
//! [`FakeMonitors`]; a wait is the test executor's clock.
//!
//! Kit names are imported one by one: with `test-support` on, a glob import
//! would bring in GPUI's `test` attribute and shadow the built-in `#[test]`.

mod common;

use std::rc::Rc;
use std::time::Duration;

use common::monitors::{monitor, FakeMonitors, FakeNotifier, MonitorCall};
use common::tools::github_status;
use common::ui::open_shell_options;
use gpui_kit::base::Root;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    px, AppContext as _, ElementId, Entity, InputEvent as _, Modifiers, MouseButton,
    MouseDownEvent, MouseUpEvent, Pixels, Point, TestAppContext, WindowHandle,
};
use serde_json::{json, Map, Value};
use smithagents_app::layout_store::BottomPaneLayout;
use smithagents_app::model::{Action, Connection};
use smithagents_app::monitor_form_vm::{
    draft_from_filter, MonitorDraft, CREATE_SILENT_TEXT, MESSAGE_HELP, SPAN_PROBLEM, WAIT_HELP,
};
use smithagents_app::shell::ShellOptions;
use smithagents_app::shell_state::{ShellServices, ShellState};
use smithagents_app::view_models::NOT_CONNECTED_TEXT;
use smithagents_app::views::alerts::monitor_edit_id;
use smithagents_app::views::alerts_watch::REREAD_GAP;
use smithagents_app::views::input_form::{form_control_id, form_help_id, form_problem_id};
use smithagents_app::views::monitor_sheet::{
    self, monitor_sheet_kind_choice_id, MONITOR_SHEET_CANCEL_ID, MONITOR_SHEET_CONTEXT_ID,
    MONITOR_SHEET_ID, MONITOR_SHEET_KIND_ID, MONITOR_SHEET_NOTE_ID, MONITOR_SHEET_SAVE_ID,
    MONITOR_SHEET_TITLE_ID,
};
use smithagents_app::views::rail::RAIL_ALERTS_ID;
use smithagents_core::monitor::{
    AlertLevel, Compare, Monitor, MonitorKind, MonitorOrigin, MonitorTarget,
};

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

fn press(cx: &mut TestAppContext, window: WindowHandle<Root>, key: &str) {
    with_window(cx, window, |window, cx| window.press(key, cx));
    frame(cx, window);
}

/// Replaces what the box `id` holds with `typed`: a click gives it the focus,
/// select-all and the typing replace the text a box started with.
fn type_into(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    id: impl Into<ElementId>,
    typed: &str,
) {
    let id = id.into();
    with_window(cx, window, |window, cx| {
        window.click(id, cx);
        window.press("secondary-a", cx);
        window.input(typed, cx);
    });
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

/// What the box `id` holds.
fn value(cx: &mut TestAppContext, window: WindowHandle<Root>, id: impl Into<ElementId>) -> String {
    let id = id.into();
    with_window(cx, window, |window, _| {
        window
            .try_find(id)
            .and_then(|element| element.value().map(str::to_owned))
            .unwrap_or_default()
    })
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

/// A left click at `at` on the frame as last drawn.
fn click_at(window: &mut gpui_kit::Window, at: Point<Pixels>, cx: &mut gpui_kit::App) {
    let modifiers = Modifiers::default();
    window.dispatch_event(
        MouseDownEvent {
            button: MouseButton::Left,
            position: at,
            modifiers,
            click_count: 1,
            first_mouse: false,
        }
        .to_platform_input(),
        cx,
    );
    window.dispatch_event(
        MouseUpEvent {
            button: MouseButton::Left,
            position: at,
            modifiers,
            click_count: 1,
        }
        .to_platform_input(),
        cx,
    );
}

/// Chooses `kind` in the sheet's `Alert on` menu.
fn choose_kind(cx: &mut TestAppContext, window: WindowHandle<Root>, kind: MonitorKind) {
    click(cx, window, MONITOR_SHEET_KIND_ID);
    with_window(cx, window, |window, cx| {
        window
            .within("popup-menu")
            .click(monitor_sheet_kind_choice_id(kind), cx)
    });
    frame(cx, window);
}

struct Opened {
    window: WindowHandle<Root>,
    state: Entity<ShellState>,
    services: ShellServices,
    fake: Rc<FakeMonitors>,
}

/// A connected offline shell whose monitor commands are a fake that answers
/// the connect's reads with `monitors`, the Alerts entry open in a tall
/// window.
fn open(cx: &mut TestAppContext, monitors: Vec<Monitor>) -> Opened {
    cx.update(|cx| cx.set_reduce_motion(true));
    let fake = Rc::new(FakeMonitors::default());
    fake.answer_monitors(Ok(monitors));
    fake.answer_open_alerts(Ok(vec![]));
    let mut options = ShellOptions {
        monitor_commands: Some(fake.clone()),
        command_timeout: Some(TIMEOUT),
        notifier: Some(Rc::new(FakeNotifier::default())),
        ..Default::default()
    };
    options
        .model
        .apply(Action::ConnectionChanged(Connection::Connected));
    let (window, shell) = open_shell_options(cx, options, (1200., 1400.));
    let state = shell.read_with(cx, |shell, _| shell.state().clone());
    let services = shell.read_with(cx, |shell, _| shell.services().clone());
    services.chrome.update(cx, |chrome, cx| {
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
        services,
        fake,
    }
}

fn filter(value: Value) -> Map<String, Value> {
    match value {
        Value::Object(map) => map,
        other => panic!("a filter is an object: {other}"),
    }
}

/// The draft of saving the issues view's filter `{"status": ["open"]}`.
fn draft() -> MonitorDraft {
    let status = github_status();
    draft_from_filter(
        "github",
        "GitHub",
        &status.views[0],
        "Issues",
        &status.resources[2].fields,
        &filter(json!({"status": ["open"]})),
    )
}

fn open_sheet(cx: &mut TestAppContext, opened: &Opened, draft: MonitorDraft) {
    let services = opened.services.clone();
    with_window(cx, opened.window, |window, cx| {
        monitor_sheet::open(services, draft, window, cx)
    });
    frame(cx, opened.window);
}

/// Fills the Name box and presses `Save monitor`, for a form that is valid.
fn fill_and_save(cx: &mut TestAppContext, opened: &Opened, name: &str) {
    type_into(cx, opened.window, form_control_id("label"), name);
    click(cx, opened.window, MONITOR_SHEET_SAVE_ID);
}

fn creates(fake: &FakeMonitors) -> Vec<MonitorCall> {
    fake.sent()
        .into_iter()
        .filter(|call| matches!(call, MonitorCall::Create(_)))
        .collect()
}

fn count_of(fake: &FakeMonitors, wanted: &MonitorCall) -> usize {
    fake.sent().iter().filter(|call| *call == wanted).count()
}

fn open_alert_reads(fake: &FakeMonitors) -> usize {
    fake.sent()
        .iter()
        .filter(|call| matches!(call, MonitorCall::OpenAlerts { .. }))
        .count()
}

fn status_text(cx: &mut TestAppContext, opened: &Opened) -> Option<String> {
    opened
        .services
        .chrome
        .read_with(cx, |chrome, _| chrome.status().map(|s| s.text.clone()))
}

/// The monitor the daemon answers a save with.
fn saved(label: &str) -> Monitor {
    let mut saved = monitor("m9");
    saved.label = label.into();
    saved
}

#[gpui_kit::test]
fn the_sheet_opens_with_the_title_the_context_and_the_each_fields(cx: &mut TestAppContext) {
    let opened = open(cx, vec![]);
    open_sheet(cx, &opened, draft());
    let window = opened.window;
    assert_eq!(
        text(cx, window, MONITOR_SHEET_TITLE_ID).as_deref(),
        Some("Save this filter as a monitor")
    );
    assert_eq!(
        text(cx, window, MONITOR_SHEET_CONTEXT_ID).as_deref(),
        Some("On Issues, in GitHub.\nMatching: Status: Open")
    );
    assert!(drawn(cx, window, form_control_id("level")));
    assert!(!drawn(cx, window, form_control_id("warn_at")));
    // The boxes start as the draft has them.
    assert_eq!(
        value(cx, window, form_control_id("label")),
        "Issues (Status: Open)"
    );
    // The help the texts table names is under the waits and the message.
    assert_eq!(
        text(cx, window, form_help_id("hold")).as_deref(),
        Some(WAIT_HELP)
    );
    assert_eq!(
        text(cx, window, form_help_id("renotify")).as_deref(),
        Some(WAIT_HELP)
    );
    assert_eq!(
        text(cx, window, form_help_id("message")).as_deref(),
        Some(MESSAGE_HELP)
    );
    assert!(drawn(cx, window, MONITOR_SHEET_KIND_ID));
}

#[gpui_kit::test]
fn choosing_the_number_of_records_shows_the_thresholds_and_keeps_the_name_and_waits(
    cx: &mut TestAppContext,
) {
    let opened = open(cx, vec![]);
    open_sheet(cx, &opened, draft());
    let window = opened.window;
    type_into(cx, window, form_control_id("label"), "Reviews");
    // What is typed is kept as typed, valid or not.
    type_into(cx, window, form_control_id("hold"), "10m");
    type_into(cx, window, form_control_id("renotify"), "soon");
    type_into(cx, window, form_control_id("message"), "{title} waits");
    choose_kind(cx, window, MonitorKind::Count);
    assert!(drawn(cx, window, form_control_id("warn_at")));
    assert!(!drawn(cx, window, form_control_id("level")));
    assert_eq!(value(cx, window, form_control_id("label")), "Reviews");
    assert_eq!(value(cx, window, form_control_id("hold")), "10m");
    assert_eq!(value(cx, window, form_control_id("renotify")), "soon");
    assert_eq!(
        value(cx, window, form_control_id("message")),
        "{title} waits"
    );
    // And back: the help is still under the waits.
    choose_kind(cx, window, MonitorKind::Each);
    assert!(drawn(cx, window, form_control_id("level")));
    assert_eq!(value(cx, window, form_control_id("label")), "Reviews");
    assert_eq!(
        text(cx, window, form_help_id("hold")).as_deref(),
        Some(WAIT_HELP)
    );
}

#[gpui_kit::test]
fn save_sends_one_create_with_the_tables_filter_and_closes_on_the_answer(cx: &mut TestAppContext) {
    let opened = open(cx, vec![]);
    open_sheet(cx, &opened, draft());
    let window = opened.window;
    opened.fake.answer_monitor(Ok(saved("Reviews")));
    type_into(cx, window, form_control_id("hold"), "10m");
    fill_and_save(cx, &opened, "Reviews");
    let calls = creates(&opened.fake);
    assert_eq!(calls.len(), 1);
    let MonitorCall::Create(new) = &calls[0] else {
        panic!("a create was sent");
    };
    assert_eq!(new.label, "Reviews");
    assert_eq!(
        new.target,
        MonitorTarget::Resource {
            plugin_id: "github".into(),
            resource: "issue".into()
        }
    );
    assert_eq!(new.filter, json!({"status": ["open"]}));
    assert_eq!(new.kind, MonitorKind::Each);
    assert_eq!(new.level, Some(AlertLevel::Warn));
    assert_eq!(new.hold_secs, Some(600));
    // The sheet is gone, the model holds the monitor, the status bar says so.
    assert!(!drawn(cx, window, MONITOR_SHEET_TITLE_ID));
    let held = opened.services.plugins.read_with(cx, |plugins, _| {
        plugins.monitors().monitor("m9").map(|m| m.label.clone())
    });
    assert_eq!(held.as_deref(), Some("Reviews"));
    assert_eq!(
        status_text(cx, &opened).as_deref(),
        Some("Saved the monitor Reviews.")
    );
}

#[gpui_kit::test]
fn a_count_monitor_is_sent_with_its_thresholds_and_no_level(cx: &mut TestAppContext) {
    let opened = open(cx, vec![]);
    open_sheet(cx, &opened, draft());
    let window = opened.window;
    opened.fake.answer_monitor(Ok(saved("Open issues")));
    choose_kind(cx, window, MonitorKind::Count);
    type_into(cx, window, form_control_id("warn_at"), "5");
    type_into(cx, window, form_control_id("alert_at"), "10");
    fill_and_save(cx, &opened, "Open issues");
    let calls = creates(&opened.fake);
    let [MonitorCall::Create(new)] = calls.as_slice() else {
        panic!("one create was sent: {calls:?}");
    };
    assert_eq!(new.kind, MonitorKind::Count);
    assert_eq!(
        (new.level, new.warn_at, new.alert_at, new.compare),
        (None, Some(5), Some(10), Some(Compare::AtLeast))
    );
}

#[gpui_kit::test]
fn a_problem_is_drawn_under_its_field_and_nothing_is_sent(cx: &mut TestAppContext) {
    let opened = open(cx, vec![]);
    open_sheet(cx, &opened, draft());
    let window = opened.window;
    type_into(cx, window, form_control_id("hold"), "soon");
    fill_and_save(cx, &opened, "Reviews");
    assert_eq!(
        text(cx, window, form_problem_id("hold")).as_deref(),
        Some(SPAN_PROBLEM)
    );
    assert!(creates(&opened.fake).is_empty());
    assert!(drawn(cx, window, MONITOR_SHEET_TITLE_ID));
    // Editing the box takes its problem away.
    type_into(cx, window, form_control_id("hold"), "10m");
    assert!(!drawn(cx, window, form_problem_id("hold")));
    // A blank name is the form's own problem, and nothing is sent either.
    type_into(cx, window, form_control_id("label"), "Reviews");
    with_window(cx, window, |window, cx| {
        window.click(form_control_id("label"), cx);
        window.press("secondary-a", cx);
        window.press("backspace", cx);
    });
    type_into(cx, window, form_control_id("hold"), "10m");
    assert_eq!(value(cx, window, form_control_id("label")), "");
    click(cx, window, MONITOR_SHEET_SAVE_ID);
    assert_eq!(
        text(cx, window, form_problem_id("label")).as_deref(),
        Some("Name is required.")
    );
    assert!(creates(&opened.fake).is_empty());
}

#[gpui_kit::test]
fn a_refusal_stays_in_the_sheet_as_the_daemon_gave_it_and_keeps_what_was_typed(
    cx: &mut TestAppContext,
) {
    let opened = open(cx, vec![]);
    open_sheet(cx, &opened, draft());
    let window = opened.window;
    opened.fake.answer_monitor(Err(FakeMonitors::api_error(
        400,
        "invalid_monitor",
        "warn_at must be below alert_at",
    )));
    type_into(cx, window, form_control_id("hold"), "10m");
    fill_and_save(cx, &opened, "Reviews");
    assert_eq!(
        text(cx, window, MONITOR_SHEET_NOTE_ID).as_deref(),
        Some("warn_at must be below alert_at")
    );
    assert!(enabled(cx, window, MONITOR_SHEET_SAVE_ID));
    assert_eq!(value(cx, window, form_control_id("label")), "Reviews");
    assert_eq!(value(cx, window, form_control_id("hold")), "10m");
    // A refusal is no silence: nothing asks for a read of the lists.
    assert_eq!(count_of(&opened.fake, &MonitorCall::Monitors), 1);
    // The person may fix it and save again.
    opened.fake.answer_monitor(Ok(saved("Reviews")));
    click(cx, window, MONITOR_SHEET_SAVE_ID);
    assert_eq!(creates(&opened.fake).len(), 2);
    assert!(!drawn(cx, window, MONITOR_SHEET_TITLE_ID));
}

#[gpui_kit::test]
fn a_second_save_while_one_is_out_sends_nothing_and_no_answer_reads_the_monitors(
    cx: &mut TestAppContext,
) {
    let opened = open(cx, vec![]);
    open_sheet(cx, &opened, draft());
    let window = opened.window;
    opened.fake.hold_answers();
    type_into(cx, window, form_control_id("label"), "Reviews");
    click(cx, window, MONITOR_SHEET_SAVE_ID);
    assert!(!enabled(cx, window, MONITOR_SHEET_SAVE_ID));
    click(cx, window, MONITOR_SHEET_SAVE_ID);
    assert_eq!(creates(&opened.fake).len(), 1);
    // No answer in time: the sentence, and the sheet stays.
    cx.executor().advance_clock(TIMEOUT);
    frame(cx, window);
    assert_eq!(
        text(cx, window, MONITOR_SHEET_NOTE_ID).as_deref(),
        Some(CREATE_SILENT_TEXT)
    );
    assert!(drawn(cx, window, MONITOR_SHEET_TITLE_ID));
    // The kind menu is off, so a change of kind cannot clear the sentence.
    assert!(!enabled(cx, window, MONITOR_SHEET_KIND_ID));
    assert_eq!(
        text(cx, window, MONITOR_SHEET_NOTE_ID).as_deref(),
        Some(CREATE_SILENT_TEXT)
    );
    // The watch reads the lists once more, within its gap.
    cx.executor().advance_clock(REREAD_GAP);
    frame(cx, window);
    assert_eq!(creates(&opened.fake).len(), 1, "never a second create");
    assert_eq!(count_of(&opened.fake, &MonitorCall::Monitors), 2);
    assert_eq!(open_alert_reads(&opened.fake), 2);
}

#[gpui_kit::test]
fn enter_and_an_outside_click_do_not_save_or_close_but_escape_and_cancel_close(
    cx: &mut TestAppContext,
) {
    let opened = open(cx, vec![]);
    let window = opened.window;
    open_sheet(cx, &opened, draft());
    press(cx, window, "enter");
    with_window(cx, window, |window, cx| {
        let sheet = window.find(MONITOR_SHEET_ID).bounds();
        assert!(sheet.left() > Pixels::from(120.), "the dialog is centred");
        click_at(window, Point::new(Pixels::from(100.), sheet.center().y), cx)
    });
    frame(cx, window);
    assert!(drawn(cx, window, MONITOR_SHEET_TITLE_ID));
    assert!(creates(&opened.fake).is_empty());
    // Enter in a box does not save either.
    click(cx, window, form_control_id("label"));
    press(cx, window, "enter");
    assert!(creates(&opened.fake).is_empty());
    assert!(drawn(cx, window, MONITOR_SHEET_TITLE_ID));
    click(cx, window, MONITOR_SHEET_CANCEL_ID);
    assert!(!drawn(cx, window, MONITOR_SHEET_TITLE_ID));
    open_sheet(cx, &opened, draft());
    assert!(drawn(cx, window, MONITOR_SHEET_TITLE_ID));
    press(cx, window, "escape");
    assert!(!drawn(cx, window, MONITOR_SHEET_TITLE_ID));
    assert!(creates(&opened.fake).is_empty());
}

/// A person's monitor `m2`, a `count` monitor with every box filled.
fn m2() -> Monitor {
    let mut m = monitor("m2");
    m.kind = MonitorKind::Count;
    m.level = None;
    m.warn_at = Some(5);
    m.alert_at = Some(10);
    m.compare = Compare::AtMost;
    m.hold_secs = Some(600);
    m.renotify_secs = Some(86_400);
    m.message = Some("{count} are open".into());
    m
}

#[gpui_kit::test]
fn edit_on_a_persons_monitor_sends_an_update_with_its_target_and_filter_untouched(
    cx: &mut TestAppContext,
) {
    let mut plugins_own = monitor("github:review-waiting");
    plugins_own.origin = MonitorOrigin::Plugin {
        plugin_id: "github".into(),
    };
    let opened = open(cx, vec![plugins_own, m2()]);
    let window = opened.window;
    // Edit… is drawn for a person's monitor, and not for a plugin's.
    assert!(drawn(cx, window, monitor_edit_id("m2")));
    assert!(!drawn(cx, window, monitor_edit_id("github:review-waiting")));
    click(cx, window, monitor_edit_id("m2"));
    assert_eq!(
        text(cx, window, MONITOR_SHEET_TITLE_ID).as_deref(),
        Some("Edit monitor")
    );
    // The sheet opens with the monitor's values, in the kind it has.
    assert_eq!(value(cx, window, form_control_id("label")), "Monitor m2");
    assert_eq!(value(cx, window, form_control_id("warn_at")), "5");
    assert_eq!(value(cx, window, form_control_id("alert_at")), "10");
    assert_eq!(value(cx, window, form_control_id("hold")), "10m");
    assert_eq!(value(cx, window, form_control_id("renotify")), "1d");
    assert_eq!(
        value(cx, window, form_control_id("message")),
        "{count} are open"
    );
    let mut renamed = m2();
    renamed.label = "Renamed".into();
    opened.fake.answer_monitor(Ok(renamed));
    type_into(cx, window, form_control_id("label"), "Renamed");
    click(cx, window, MONITOR_SHEET_SAVE_ID);
    let sent = opened.fake.sent();
    let Some(MonitorCall::Update { id, new }) = sent.last() else {
        panic!("an update was sent last: {sent:?}");
    };
    assert_eq!(id, "m2");
    assert_eq!(new.target, m2().target);
    assert_eq!(new.filter, m2().filter);
    assert_eq!(new.label, "Renamed");
    assert_eq!(
        (new.kind, new.warn_at, new.alert_at, new.compare),
        (MonitorKind::Count, Some(5), Some(10), Some(Compare::AtMost))
    );
    assert_eq!(
        (new.hold_secs, new.renotify_secs),
        (Some(600), Some(86_400))
    );
    assert_eq!(creates(&opened.fake).len(), 0);
    assert!(!drawn(cx, window, MONITOR_SHEET_TITLE_ID));
    assert_eq!(
        status_text(cx, &opened).as_deref(),
        Some("Saved the monitor Renamed.")
    );
}

#[gpui_kit::test]
fn a_drop_during_a_save_says_the_silent_sentence_and_asks_for_a_read(cx: &mut TestAppContext) {
    let opened = open(cx, vec![]);
    open_sheet(cx, &opened, draft());
    let window = opened.window;
    opened.fake.hold_answers();
    fill_and_save(cx, &opened, "Reviews");
    assert_eq!(creates(&opened.fake).len(), 1);
    // The connection drops: the create may or may not have been made.
    opened.state.update(cx, |state, cx| {
        state.dispatch(Action::ConnectionChanged(Connection::Reconnecting), cx)
    });
    frame(cx, window);
    assert_eq!(
        text(cx, window, MONITOR_SHEET_NOTE_ID).as_deref(),
        Some(CREATE_SILENT_TEXT)
    );
    assert!(drawn(cx, window, MONITOR_SHEET_TITLE_ID));
    // The lists are marked to be read again.
    let wanted = opened
        .services
        .plugins
        .read_with(cx, |plugins, _| plugins.monitors().reread_wanted());
    assert!(wanted);
    // The watch is idle while disconnected: nothing was read.
    cx.executor().advance_clock(REREAD_GAP);
    frame(cx, window);
    let before = opened.fake.sent().len();
    opened.fake.answer_monitors(Ok(vec![]));
    opened.fake.answer_open_alerts(Ok(vec![]));
    opened.state.update(cx, |state, cx| {
        state.dispatch(Action::ConnectionChanged(Connection::Connected), cx)
    });
    cx.executor().advance_clock(REREAD_GAP);
    frame(cx, window);
    let sent = opened.fake.sent();
    // Exactly one more Monitors and one more OpenAlerts.
    assert_eq!(sent.len(), before + 2);
    assert_eq!(creates(&opened.fake).len(), 1);
}

#[gpui_kit::test]
fn a_save_that_is_out_cannot_be_closed_and_its_answer_is_not_lost(cx: &mut TestAppContext) {
    let opened = open(cx, vec![]);
    open_sheet(cx, &opened, draft());
    let window = opened.window;
    opened.fake.hold_answers();
    fill_and_save(cx, &opened, "Reviews");
    assert!(!enabled(cx, window, MONITOR_SHEET_CANCEL_ID));
    press(cx, window, "escape");
    click(cx, window, MONITOR_SHEET_CANCEL_ID);
    assert!(drawn(cx, window, MONITOR_SHEET_TITLE_ID));
    // The answer arrives: the usual line shows and the sheet closes.
    opened.fake.answer_monitor(Ok(saved("Reviews")));
    opened.fake.release();
    frame(cx, window);
    assert!(!drawn(cx, window, MONITOR_SHEET_TITLE_ID));
    assert_eq!(
        status_text(cx, &opened).as_deref(),
        Some("Saved the monitor Reviews.")
    );
}

#[gpui_kit::test]
fn after_a_create_with_no_answer_save_is_off_for_good_and_cancel_stays(cx: &mut TestAppContext) {
    let opened = open(cx, vec![]);
    open_sheet(cx, &opened, draft());
    let window = opened.window;
    opened.fake.hold_answers();
    fill_and_save(cx, &opened, "Reviews");
    cx.executor().advance_clock(TIMEOUT);
    frame(cx, window);
    assert_eq!(
        text(cx, window, MONITOR_SHEET_NOTE_ID).as_deref(),
        Some(CREATE_SILENT_TEXT)
    );
    assert!(!enabled(cx, window, MONITOR_SHEET_SAVE_ID));
    click(cx, window, MONITOR_SHEET_SAVE_ID);
    assert_eq!(creates(&opened.fake).len(), 1);
    assert!(enabled(cx, window, MONITOR_SHEET_CANCEL_ID));
    click(cx, window, MONITOR_SHEET_CANCEL_ID);
    assert!(!drawn(cx, window, MONITOR_SHEET_TITLE_ID));
}

#[gpui_kit::test]
fn an_update_with_no_answer_may_be_saved_again(cx: &mut TestAppContext) {
    let opened = open(cx, vec![m2()]);
    let window = opened.window;
    opened.fake.hold_answers();
    click(cx, window, monitor_edit_id("m2"));
    click(cx, window, MONITOR_SHEET_SAVE_ID);
    cx.executor().advance_clock(TIMEOUT);
    frame(cx, window);
    assert_eq!(
        text(cx, window, MONITOR_SHEET_NOTE_ID).as_deref(),
        Some(CREATE_SILENT_TEXT)
    );
    assert!(enabled(cx, window, MONITOR_SHEET_SAVE_ID));
}

#[gpui_kit::test]
fn the_edit_sheet_names_the_target_by_the_plugins_words(cx: &mut TestAppContext) {
    let opened = open(cx, vec![]);
    let window = opened.window;
    let status = github_status();
    let tools = status.tools.clone();
    opened.state.update(cx, |state, cx| {
        state.dispatch(
            Action::PluginsLoaded {
                plugins: vec![status],
                tools,
            },
            cx,
        )
    });
    let mut on_issues = m2();
    on_issues.target = MonitorTarget::Resource {
        plugin_id: "github".into(),
        resource: "issue".into(),
    };
    opened.state.update(cx, |state, cx| {
        state.dispatch(Action::MonitorUpserted(on_issues), cx)
    });
    frame(cx, window);
    click(cx, window, monitor_edit_id("m2"));
    let context = text(cx, window, MONITOR_SHEET_CONTEXT_ID).unwrap_or_default();
    assert!(
        context.starts_with("On Issues, in GitHub.\n"),
        "{context:?}"
    );
}

#[gpui_kit::test]
fn a_save_while_not_connected_says_so_and_sends_nothing(cx: &mut TestAppContext) {
    let opened = open(cx, vec![]);
    open_sheet(cx, &opened, draft());
    let window = opened.window;
    opened.state.update(cx, |state, cx| {
        state.dispatch(Action::ConnectionChanged(Connection::Reconnecting), cx)
    });
    frame(cx, window);
    fill_and_save(cx, &opened, "Reviews");
    assert_eq!(
        text(cx, window, MONITOR_SHEET_NOTE_ID).as_deref(),
        Some(NOT_CONNECTED_TEXT)
    );
    assert!(creates(&opened.fake).is_empty());
    assert!(drawn(cx, window, MONITOR_SHEET_TITLE_ID));
}
