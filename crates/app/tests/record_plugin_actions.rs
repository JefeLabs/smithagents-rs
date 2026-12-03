//! Headless checks of a plugin's actions on a record's detail: the row under
//! the host actions that offers the actions that take no input, a remote
//! action that starts a plan and opens its sheet (nothing is approved by
//! starting), an action with an open run that opens that run's sheet and
//! starts nothing, a local action that asks first (Enter and Escape are
//! Cancel, and only Run, reached by Tab and Space or a click, starts), a
//! refusal, a start that gets no answer, and one start at a time, for the
//! record its button was drawn for.
//!
//! Every shell here is offline and connected, its tool commands a
//! [`FakeTools`] and its clock fixed at noon UTC; a wait is the test
//! executor's clock.
//!
//! Kit names are imported one by one: with `test-support` on, a glob import
//! would bring in GPUI's `test` attribute and shadow the built-in `#[test]`.

mod common;

use std::rc::Rc;
use std::time::Duration;

use chrono::DateTime;
use common::action_runs::{batch_id, failed, local_command, proposed, run_id};
use common::tools::{
    github_with_actions, item, needs_auth, page, with_state, work_status, FakeTools, RunCall,
};
use common::ui::open_shell_options;
use gpui_kit::base::Root;
use gpui_kit::component::WindowExt as _;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AppContext as _, ElementId, Entity, InputEvent as _, Modifiers, MouseButton, MouseDownEvent,
    MouseUpEvent, Pixels, Point, TestAppContext, WindowHandle,
};
use serde_json::json;
use smithagents_app::actions_vm::START_SILENT_TEXT;
use smithagents_app::model::{Action, Connection};
use smithagents_app::record_actions_vm::{host_action_id, HostAction};
use smithagents_app::shell::ShellOptions;
use smithagents_app::shell_state::{Clock, ShellState};
use smithagents_app::tools_vm::tool_button_id;
use smithagents_app::view_models::NOT_CONNECTED_TEXT;
use smithagents_app::views::action_runs_watch::run_notice_id;
use smithagents_app::views::action_start::{
    ACTION_NOTICE_ID, LOCAL_QUESTION_CANCEL_ID, LOCAL_QUESTION_RUN_ID, LOCAL_QUESTION_TEXT_ID,
    LOCAL_QUESTION_TITLE_ID,
};
use smithagents_app::views::record_pane::{
    record_action_id, RECORD_ACTIONS_ID, RECORD_PLUGIN_ACTIONS_ID,
};
use smithagents_app::views::run_sheet::RUN_SHEET_ID;
use smithagents_core::action::{ActionBatch, StartRunsRequest};
use smithagents_core::plugin::{PluginStatus, ResourceItem};

const NOW: &str = "2026-12-02T12:00:00Z";
const MESSAGE: &str = "the plugin is turned off";
const RECORD: &str = "octo-org/widgets#7";

fn frame(cx: &mut TestAppContext, window: WindowHandle<Root>) {
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| window.render_frame(cx))
        .unwrap();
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
    .unwrap();
    out.unwrap()
}

fn click(cx: &mut TestAppContext, window: WindowHandle<Root>, id: impl Into<ElementId>) {
    let id = id.into();
    with_window(cx, window, |window, cx| window.click(id, cx));
    frame(cx, window);
}

/// A left click at `at` on the frame as last drawn: unlike the kit's `click`,
/// it draws no new frame first, so a button whose record or action changed
/// since the draw is pressed as it was drawn.
fn press_at(window: &mut gpui_kit::Window, at: Point<Pixels>, cx: &mut gpui_kit::App) {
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

fn drawn(cx: &mut TestAppContext, window: WindowHandle<Root>, id: impl Into<ElementId>) -> bool {
    let id = id.into();
    with_window(cx, window, |window, _| window.try_find(id).is_some())
}

/// Whether the button `id` is disabled; `None` when it is not drawn.
fn disabled(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    id: impl Into<ElementId>,
) -> Option<bool> {
    let id = id.into();
    with_window(cx, window, |window, _| {
        window
            .try_find(id)
            .map(|element| element.disabled() == Some(true))
    })
}

fn dialog_open(cx: &mut TestAppContext, window: WindowHandle<Root>) -> bool {
    with_window(cx, window, |window, cx| window.has_active_dialog(cx))
}

fn is_focused(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    id: impl Into<ElementId>,
) -> bool {
    let id = id.into();
    with_window(cx, window, |window, _| {
        window.try_find(id).and_then(|element| element.focused()) == Some(true)
    })
}

/// The text of a notification of the actions, while one shows.
fn notice(cx: &mut TestAppContext, window: WindowHandle<Root>) -> Option<String> {
    text(cx, window, ACTION_NOTICE_ID)
}

struct Opened {
    window: WindowHandle<Root>,
    state: Entity<ShellState>,
    tools: Rc<FakeTools>,
}

fn fixed_clock() -> Clock {
    Rc::new(|| DateTime::parse_from_rfc3339(NOW).unwrap())
}

fn open_with(cx: &mut TestAppContext, mut options: ShellOptions) -> Opened {
    let tools = Rc::new(FakeTools::default());
    options.tool_commands = Some(tools.clone());
    options.clock = Some(fixed_clock());
    options
        .model
        .apply(Action::ConnectionChanged(Connection::Connected));
    let (window, shell) = open_shell_options(cx, options, (1200., 800.));
    let state = shell.read_with(cx, |shell, _| shell.state().clone());
    frame(cx, window);
    Opened {
        window,
        state,
        tools,
    }
}

fn dispatch(cx: &mut TestAppContext, opened: &Opened, action: Action) {
    opened
        .state
        .update(cx, |state, cx| state.dispatch(action, cx));
    frame(cx, opened.window);
}

fn load(cx: &mut TestAppContext, opened: &Opened, plugins: Vec<PluginStatus>) {
    let tools = plugins.iter().flat_map(|p| p.tools.clone()).collect();
    dispatch(cx, opened, Action::PluginsLoaded { plugins, tools });
}

/// An issue of `octo-org/widgets`.
fn issue(n: u64, title: &str) -> ResourceItem {
    item(
        &format!("octo-org/widgets#{n}"),
        title,
        json!({"reference": format!("#{n}"), "status": "open"}),
    )
}

fn effort(id: &str, title: &str) -> ResourceItem {
    item(id, title, json!({}))
}

/// A shell whose daemon lists `plugin`, its tool `tool` open on `items`, and
/// its first row selected: that record's detail is in the right pane.
fn shown(
    cx: &mut TestAppContext,
    options: ShellOptions,
    plugin: PluginStatus,
    tool: &str,
    items: Vec<ResourceItem>,
) -> Opened {
    let opened = open_with(cx, options);
    load(cx, &opened, vec![plugin]);
    click(cx, opened.window, tool_button_id(tool));
    opened.tools.answer_items(Ok(page(items, None)));
    frame(cx, opened.window);
    click(cx, opened.window, "table-cell-0:1");
    with_window(cx, opened.window, |window, _| window.activate_window());
    opened
}

fn issue_shown(cx: &mut TestAppContext) -> Opened {
    issue_shown_with(cx, ShellOptions::default())
}

fn issue_shown_with(cx: &mut TestAppContext, options: ShellOptions) -> Opened {
    shown(
        cx,
        options,
        github_with_actions(),
        "github:issues",
        vec![issue(7, "Widget is broken"), issue(8, "Slow start")],
    )
}

fn effort_shown(cx: &mut TestAppContext) -> Opened {
    shown(
        cx,
        ShellOptions::default(),
        work_status(),
        "work:efforts",
        vec![effort("e-1", "Docs site"), effort("e-2", "Build box")],
    )
}

/// What pressing `close` on issue #7 sends.
fn close_start() -> RunCall {
    RunCall::Start {
        plugin: "github".into(),
        action: "close".into(),
        request: StartRunsRequest {
            resource: Some("issue".into()),
            targets: vec![RECORD.into()],
            inputs: json!({}),
        },
    }
}

/// A `close` run of github on `record`, proposed.
fn close_run(n: u32, record: &str) -> smithagents_core::action::ActionRun {
    let mut run = proposed(n, record);
    run.action = "close".into();
    run.label = "Close issue".into();
    run
}

#[gpui_kit::test]
fn a_records_detail_offers_its_plugins_actions_under_the_host_actions(cx: &mut TestAppContext) {
    let opened = issue_shown(cx);
    let window = opened.window;
    // Those that take no input and those that ask for something first, a
    // form: `close`, `comment` and `add_labels`, in the manifest's order.
    assert_eq!(
        text(cx, window, record_action_id("close")).as_deref(),
        Some("Close issue…")
    );
    assert_eq!(
        text(cx, window, record_action_id("comment")).as_deref(),
        Some("Comment…")
    );
    assert_eq!(
        text(cx, window, record_action_id("add_labels")).as_deref(),
        Some("Add labels…")
    );
    assert!(drawn(cx, window, RECORD_PLUGIN_ACTIONS_ID));
    // `refresh` applies to the resource, the plugin's own to none: a record's
    // detail offers neither.
    assert!(!drawn(cx, window, record_action_id("refresh")));
    assert!(!drawn(cx, window, record_action_id("check")));
    // The row is under the host actions' row, which is as it was.
    let host = host_action_id(&HostAction::CreateIntent);
    assert!(drawn(cx, window, RECORD_ACTIONS_ID));
    with_window(cx, window, |window, _| {
        assert!(window.try_find(host).is_some());
        let host_row = window.find(RECORD_ACTIONS_ID).bounds();
        let plugin_row = window.find(RECORD_PLUGIN_ACTIONS_ID).bounds();
        assert!(host_row.bottom() <= plugin_row.top(), "under the host row");
    });

    // A plugin that is not ready offers none.
    load(
        cx,
        &opened,
        vec![with_state(github_with_actions(), needs_auth())],
    );
    assert!(!drawn(cx, window, RECORD_PLUGIN_ACTIONS_ID));
    assert!(!drawn(cx, window, record_action_id("close")));
}

#[gpui_kit::test]
fn a_detail_whose_actions_all_ask_for_input_has_a_row_of_them(cx: &mut TestAppContext) {
    // A pull request's only action is `comment`, which takes input.
    let opened = shown(
        cx,
        ShellOptions::default(),
        github_with_actions(),
        "github:pulls",
        vec![item(
            "octo-org/widgets#9",
            "Fix it",
            json!({"reference": "#9", "status": "open"}),
        )],
    );
    assert!(drawn(cx, opened.window, RECORD_PLUGIN_ACTIONS_ID));
    assert_eq!(
        text(cx, opened.window, record_action_id("comment")).as_deref(),
        Some("Comment…")
    );
}

#[gpui_kit::test]
fn a_remote_action_starts_a_plan_and_opens_its_sheet(cx: &mut TestAppContext) {
    let opened = issue_shown(cx);
    click(cx, opened.window, record_action_id("close"));
    assert_eq!(opened.tools.sent(), [close_start()]);
    // Nothing asks first, and the sheet is not drawn before the answer.
    assert!(!dialog_open(cx, opened.window));
    opened.tools.answer_start(Ok(ActionBatch {
        id: batch_id(1),
        runs: vec![close_run(1, RECORD)],
    }));
    frame(cx, opened.window);
    assert!(drawn(cx, opened.window, RUN_SHEET_ID));
    // Starting approved nothing.
    assert_eq!(opened.tools.sent().len(), 1);
}

#[gpui_kit::test]
fn an_open_run_of_the_action_opens_its_sheet_and_starts_nothing(cx: &mut TestAppContext) {
    let opened = issue_shown(cx);
    dispatch(
        cx,
        &opened,
        Action::ActionRunsUpserted(vec![close_run(1, RECORD)]),
    );
    click(cx, opened.window, record_action_id("close"));
    assert!(drawn(cx, opened.window, RUN_SHEET_ID));
    assert!(opened.tools.sent().is_empty());
}

#[gpui_kit::test]
fn a_second_press_while_the_question_is_open_asks_nothing_more(cx: &mut TestAppContext) {
    let opened = effort_shown(cx);
    let window = opened.window;
    // Two presses before the question's first frame.
    with_window(cx, window, |window, cx| {
        window.click(record_action_id("finish"), cx);
        window.click(record_action_id("finish"), cx);
    });
    frame(cx, window);
    click(cx, window, LOCAL_QUESTION_CANCEL_ID);
    assert!(
        !dialog_open(cx, window),
        "one Cancel closes the only question"
    );
    assert!(opened.tools.sent().is_empty());
    // Once it is closed, the button asks again.
    click(cx, window, record_action_id("finish"));
    assert!(dialog_open(cx, window));
}

#[gpui_kit::test]
fn a_local_action_asks_first_and_cancel_starts_nothing(cx: &mut TestAppContext) {
    let opened = effort_shown(cx);
    let window = opened.window;
    assert_eq!(
        text(cx, window, record_action_id("finish")).as_deref(),
        Some("Finish…")
    );
    // `reap` takes input: it is offered too, and asks through its form.
    assert_eq!(
        text(cx, window, record_action_id("reap")).as_deref(),
        Some("Reap…")
    );
    click(cx, window, record_action_id("finish"));
    assert_eq!(
        text(cx, window, LOCAL_QUESTION_TITLE_ID).as_deref(),
        Some("Run Finish?")
    );
    assert_eq!(
        text(cx, window, LOCAL_QUESTION_TEXT_ID).as_deref(),
        Some("Finish of Work, on Docs site. The daemon on this computer runs the plugin's command there; the command line it ran is shown in Changes.")
    );
    assert_eq!(
        text(cx, window, LOCAL_QUESTION_CANCEL_ID).as_deref(),
        Some("Cancel")
    );
    assert_eq!(
        text(cx, window, LOCAL_QUESTION_RUN_ID).as_deref(),
        Some("Run")
    );
    assert!(is_focused(cx, window, LOCAL_QUESTION_CANCEL_ID));
    assert!(
        opened.tools.sent().is_empty(),
        "the press alone starts nothing"
    );

    // Enter is Cancel; so is Escape; so is the Cancel button.
    for close in ["enter", "escape"] {
        press(cx, window, close);
        assert!(!dialog_open(cx, window), "{close} closes it");
        assert!(opened.tools.sent().is_empty(), "{close} starts nothing");
        click(cx, window, record_action_id("finish"));
        assert!(dialog_open(cx, window));
    }
    click(cx, window, LOCAL_QUESTION_CANCEL_ID);
    assert!(!dialog_open(cx, window));
    assert!(opened.tools.sent().is_empty());

    // Tab to Run, Enter: nothing; Space: one start.
    click(cx, window, record_action_id("finish"));
    press(cx, window, "tab");
    assert!(is_focused(cx, window, LOCAL_QUESTION_RUN_ID));
    press(cx, window, "enter");
    assert!(opened.tools.sent().is_empty(), "Enter never runs");
    press(cx, window, "space");
    assert_eq!(opened.tools.sent().len(), 1);
    assert!(!dialog_open(cx, window));
    assert_eq!(
        opened.tools.sent(),
        [RunCall::Start {
            plugin: "work".into(),
            action: "finish".into(),
            request: StartRunsRequest {
                resource: Some("effort".into()),
                targets: vec!["e-1".into()],
                inputs: json!({}),
            },
        }]
    );
    opened.tools.answer_start(Ok(ActionBatch {
        id: batch_id(2),
        runs: vec![local_command(2, "e-1")],
    }));
    frame(cx, window);
    assert!(
        !drawn(cx, window, RUN_SHEET_ID),
        "a local start opens no sheet"
    );
    assert_eq!(notice(cx, window).as_deref(), Some("Finish started"));
    assert_eq!(
        opened
            .state
            .read_with(cx, |state, _| state.status_message()),
        None,
        "nothing of a start is in the status bar"
    );
}

#[gpui_kit::test]
fn a_local_run_that_already_failed_is_a_notification_of_its_own(cx: &mut TestAppContext) {
    let opened = effort_shown(cx);
    let window = opened.window;
    click(cx, window, record_action_id("finish"));
    click(cx, window, LOCAL_QUESTION_RUN_ID);
    assert_eq!(opened.tools.sent().len(), 1);
    opened.tools.answer_start(Ok(ActionBatch {
        id: batch_id(3),
        runs: vec![failed(
            local_command(3, "e-1"),
            "the command could not start",
            0,
        )],
    }));
    frame(cx, window);
    // The run's own notice, beside the one that says the start went through.
    let said = text(cx, window, run_notice_id(run_id(3))).unwrap();
    assert!(
        said.starts_with("Effort e-1: ") && said.contains("the command could not start"),
        "{said}"
    );
    assert_eq!(notice(cx, window).as_deref(), Some("Finish started"));
    assert!(!drawn(cx, window, RUN_SHEET_ID));
}

#[gpui_kit::test]
fn a_refused_start_says_the_daemons_sentence(cx: &mut TestAppContext) {
    let opened = issue_shown(cx);
    click(cx, opened.window, record_action_id("close"));
    opened
        .tools
        .answer_start(Err(FakeTools::api_error(409, "plugin_disabled", MESSAGE)));
    frame(cx, opened.window);
    assert_eq!(notice(cx, opened.window).as_deref(), Some(MESSAGE));
    assert!(!drawn(cx, opened.window, RUN_SHEET_ID));
    // The button is usable again: nothing repeats by itself.
    assert_eq!(
        disabled(cx, opened.window, record_action_id("close")),
        Some(false)
    );
    assert_eq!(opened.tools.sent().len(), 1);
}

#[gpui_kit::test]
fn a_start_while_not_connected_says_so_and_sends_nothing(cx: &mut TestAppContext) {
    let opened = issue_shown(cx);
    dispatch(
        cx,
        &opened,
        Action::ConnectionChanged(Connection::Reconnecting),
    );
    click(cx, opened.window, record_action_id("close"));
    assert_eq!(
        notice(cx, opened.window).as_deref(),
        Some(NOT_CONNECTED_TEXT)
    );
    assert!(opened.tools.sent().is_empty());
}

#[gpui_kit::test]
fn a_start_with_no_answer_says_where_to_look(cx: &mut TestAppContext) {
    let opened = issue_shown_with(
        cx,
        ShellOptions {
            command_timeout: Some(Duration::from_secs(5)),
            ..Default::default()
        },
    );
    let window = opened.window;
    click(cx, window, record_action_id("close"));
    assert_eq!(opened.tools.sent().len(), 1);
    cx.executor().advance_clock(Duration::from_secs(5));
    frame(cx, window);
    assert_eq!(notice(cx, window).as_deref(), Some(START_SILENT_TEXT));
    assert_eq!(
        opened.tools.sent().len(),
        1,
        "nothing is sent again by itself"
    );
    assert_eq!(disabled(cx, window, record_action_id("close")), Some(false));

    // The same when the connection drops while it waits.
    with_window(cx, window, |window, cx| window.clear_notifications(cx));
    cx.executor().advance_clock(Duration::from_secs(1));
    frame(cx, window);
    assert_eq!(notice(cx, window), None);
    click(cx, window, record_action_id("close"));
    assert_eq!(opened.tools.sent().len(), 2);
    dispatch(
        cx,
        &opened,
        Action::ConnectionChanged(Connection::Reconnecting),
    );
    assert_eq!(notice(cx, window).as_deref(), Some(START_SILENT_TEXT));
    assert_eq!(opened.tools.sent().len(), 2);
}

#[gpui_kit::test]
fn one_start_at_a_time_and_for_the_record_its_button_was_drawn_for(cx: &mut TestAppContext) {
    let opened = issue_shown(cx);
    let window = opened.window;
    click(cx, window, record_action_id("close"));
    // While a start waits the button is disabled.
    assert_eq!(disabled(cx, window, record_action_id("close")), Some(true));
    // Another row is selected before the answer: the start named the first.
    click(cx, window, "table-cell-1:1");
    assert_eq!(opened.tools.sent(), [close_start()]);
    assert_eq!(disabled(cx, window, record_action_id("close")), Some(true));
    // A second press while it waits sends nothing more.
    click(cx, window, record_action_id("close"));
    assert_eq!(opened.tools.sent().len(), 1);
    opened.tools.answer_start(Ok(ActionBatch {
        id: batch_id(1),
        runs: vec![close_run(1, RECORD)],
    }));
    frame(cx, window);
    assert!(drawn(cx, window, RUN_SHEET_ID));
    press(cx, window, "escape");
    assert!(!dialog_open(cx, window));
    assert_eq!(disabled(cx, window, record_action_id("close")), Some(false));
    // The button of the record now shown starts for that record.
    click(cx, window, record_action_id("close"));
    let sent = opened.tools.sent();
    assert_eq!(sent.len(), 2);
    let RunCall::Start { request, .. } = &sent[1] else {
        panic!("a start: {sent:?}");
    };
    assert_eq!(request.targets, ["octo-org/widgets#8"]);
}

#[gpui_kit::test]
fn a_connection_lost_while_the_question_is_open_sends_nothing_and_says_so(cx: &mut TestAppContext) {
    let opened = effort_shown(cx);
    let window = opened.window;
    click(cx, window, record_action_id("finish"));
    assert!(dialog_open(cx, window));
    dispatch(
        cx,
        &opened,
        Action::ConnectionChanged(Connection::Reconnecting),
    );
    click(cx, window, LOCAL_QUESTION_RUN_ID);
    assert_eq!(notice(cx, window).as_deref(), Some(NOT_CONNECTED_TEXT));
    assert!(opened.tools.sent().is_empty(), "nothing is sent");
}

#[gpui_kit::test]
fn a_press_after_the_record_or_the_action_changed_sends_nothing(cx: &mut TestAppContext) {
    let opened = issue_shown(cx);
    let window = opened.window;
    // Another record is selected after the frame was drawn and before the
    // press: the button still drawn is for the first record.
    with_window(cx, window, |window, cx| {
        let at = window.find(record_action_id("close")).bounds().center();
        opened.state.update(cx, |state, cx| {
            let mut other = state.selected_record().unwrap().clone();
            other.item = issue(8, "Slow start");
            state.select_record(other, cx);
        });
        press_at(window, at, cx);
    });
    cx.run_until_parked();
    assert!(opened.tools.sent().is_empty(), "the record changed");
    assert!(!drawn(cx, window, RUN_SHEET_ID));

    // The plugin declares another action under that id after the draw.
    let opened = issue_shown(cx);
    let window = opened.window;
    let mut changed = github_with_actions();
    for action in &mut changed.actions {
        if action.id == "close" {
            action.effect = "local".into();
        }
    }
    with_window(cx, window, |window, cx| {
        let at = window.find(record_action_id("close")).bounds().center();
        let tools = changed.tools.clone();
        opened.state.update(cx, |state, cx| {
            state.dispatch(
                Action::PluginsLoaded {
                    plugins: vec![changed],
                    tools,
                },
                cx,
            )
        });
        press_at(window, at, cx);
    });
    cx.run_until_parked();
    assert!(opened.tools.sent().is_empty(), "the action changed");
}

#[gpui_kit::test]
fn a_local_questions_run_starts_the_record_the_question_named(cx: &mut TestAppContext) {
    let opened = effort_shown(cx);
    let window = opened.window;
    click(cx, window, record_action_id("finish"));
    assert!(dialog_open(cx, window));
    // Another row is selected while the question is open.
    opened.state.update(cx, |state, cx| {
        let other = state.selected_record().unwrap().clone();
        let mut other = other;
        other.item = effort("e-2", "Build box");
        state.select_record(other, cx);
    });
    frame(cx, window);
    assert!(dialog_open(cx, window));
    assert_eq!(
        text(cx, window, LOCAL_QUESTION_TEXT_ID).as_deref(),
        Some("Finish of Work, on Docs site. The daemon on this computer runs the plugin's command there; the command line it ran is shown in Changes.")
    );
    click(cx, window, LOCAL_QUESTION_RUN_ID);
    let sent = opened.tools.sent();
    assert_eq!(sent.len(), 1);
    let RunCall::Start { request, .. } = &sent[0] else {
        panic!("a start: {sent:?}");
    };
    assert_eq!(request.targets, ["e-1"], "the record the question named");
}
