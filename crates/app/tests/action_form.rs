//! Headless checks of an action's form on a record's detail: an action that
//! takes inputs opens a form whose button is `Review plan…` (a remote action)
//! or `Run` (a local one, whose form is its question), Enter never starts
//! anything (not in a field, not on the focused button), a problem is drawn
//! under its field and taken away when the field is edited, a refused start
//! keeps the form and every value typed, an open run of the action opens its
//! sheet and no form, a start with no answer disables the button for good,
//! and a click outside the form keeps it.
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
use common::action_runs::{batch_id, local_command, proposed};
use common::tools::{github_with_actions, item, page, work_status, FakeTools, RunCall};
use common::ui::open_shell_options;
use gpui_kit::base::Root;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AppContext as _, ElementId, Entity, InputEvent as _, Modifiers, MouseButton, MouseDownEvent,
    MouseUpEvent, Pixels, Point, TestAppContext, WindowHandle,
};
use serde_json::json;
use smithagents_app::actions_vm::START_SILENT_TEXT;
use smithagents_app::model::{Action, Connection};
use smithagents_app::shell::ShellOptions;
use smithagents_app::shell_state::{Clock, ShellState};
use smithagents_app::tools_vm::tool_button_id;
use smithagents_app::views::action_start::{
    ACTION_FORM_CANCEL_ID, ACTION_FORM_ID, ACTION_FORM_NOTE_ID, ACTION_FORM_SAID_ID,
    ACTION_FORM_SUBMIT_ID, ACTION_FORM_SUBTITLE_ID, ACTION_FORM_TITLE_ID, ACTION_NOTICE_ID,
    LOCAL_QUESTION_TITLE_ID,
};
use smithagents_app::views::input_form::{form_control_id, form_problem_id};
use smithagents_app::views::record_pane::record_action_id;
use smithagents_app::views::run_sheet::RUN_SHEET_ID;
use smithagents_core::action::{ActionBatch, StartRunsRequest};
use smithagents_core::plugin::{PluginStatus, ResourceItem};

const NOW: &str = "2026-12-02T12:00:00Z";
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

fn press(cx: &mut TestAppContext, window: WindowHandle<Root>, key: &str) {
    with_window(cx, window, |window, cx| window.press(key, cx));
    frame(cx, window);
}

/// Clicks the field `id`, which gives it the focus, and types `typed`.
fn type_into(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    id: impl Into<ElementId>,
    typed: &str,
) {
    let id = id.into();
    with_window(cx, window, |window, cx| {
        window.click(id, cx);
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

fn drawn(cx: &mut TestAppContext, window: WindowHandle<Root>, id: impl Into<ElementId>) -> bool {
    let id = id.into();
    with_window(cx, window, |window, _| window.try_find(id).is_some())
}

/// Whether the button `id` is enabled; `false` when it is not drawn.
fn enabled(cx: &mut TestAppContext, window: WindowHandle<Root>, id: impl Into<ElementId>) -> bool {
    let id = id.into();
    with_window(cx, window, |window, _| {
        window
            .try_find(id)
            .is_some_and(|element| element.disabled() != Some(true))
    })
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

/// Types `typed` into whatever has the focus.
fn type_here(cx: &mut TestAppContext, window: WindowHandle<Root>, typed: &str) {
    with_window(cx, window, |window, cx| window.input(typed, cx));
    frame(cx, window);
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

struct Opened {
    window: WindowHandle<Root>,
    state: Entity<ShellState>,
    tools: Rc<FakeTools>,
}

fn open_with(cx: &mut TestAppContext, mut options: ShellOptions) -> Opened {
    // A dialog closes at once: no frame of its exit follows.
    cx.update(|cx| cx.set_reduce_motion(true));
    let tools = Rc::new(FakeTools::default());
    options.tool_commands = Some(tools.clone());
    let clock: Clock = Rc::new(|| DateTime::parse_from_rfc3339(NOW).unwrap());
    options.clock = Some(clock);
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
    let tools = plugin.tools.clone();
    dispatch(
        cx,
        &opened,
        Action::PluginsLoaded {
            plugins: vec![plugin],
            tools,
        },
    );
    click(cx, opened.window, tool_button_id(tool));
    opened.tools.answer_items(Ok(page(items, None)));
    frame(cx, opened.window);
    click(cx, opened.window, "table-cell-0:1");
    with_window(cx, opened.window, |window, _| window.activate_window());
    opened
}

fn issue(n: u64, title: &str) -> ResourceItem {
    item(
        &format!("octo-org/widgets#{n}"),
        title,
        json!({"reference": format!("#{n}"), "status": "open"}),
    )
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

fn issue_shown(cx: &mut TestAppContext) -> Opened {
    issue_shown_with(cx, ShellOptions::default())
}

fn effort_shown(cx: &mut TestAppContext) -> Opened {
    shown(
        cx,
        ShellOptions::default(),
        work_status(),
        "work:efforts",
        vec![
            item("e-1", "Docs site", json!({})),
            item("e-2", "Build box", json!({})),
        ],
    )
}

/// The `comment` run of github on `record`, proposed.
fn comment_run(n: u32, record: &str) -> smithagents_core::action::ActionRun {
    proposed(n, record)
}

fn comment_start(body: &str) -> RunCall {
    RunCall::Start {
        plugin: "github".into(),
        action: "comment".into(),
        request: StartRunsRequest {
            resource: Some("issue".into()),
            targets: vec![RECORD.into()],
            inputs: json!({ "body": body }),
        },
    }
}

#[gpui_kit::test]
fn an_action_with_inputs_asks_first_and_enter_in_a_field_starts_nothing(cx: &mut TestAppContext) {
    let opened = issue_shown(cx);
    let window = opened.window;
    assert_eq!(
        text(cx, window, record_action_id("comment")).as_deref(),
        Some("Comment…")
    );
    click(cx, window, record_action_id("comment"));
    assert_eq!(
        text(cx, window, ACTION_FORM_TITLE_ID).as_deref(),
        Some("Comment")
    );
    assert_eq!(
        text(cx, window, ACTION_FORM_SUBTITLE_ID).as_deref(),
        Some("GitHub · Widget is broken")
    );
    assert_eq!(
        text(cx, window, ACTION_FORM_NOTE_ID).as_deref(),
        Some("Nothing is changed yet: the next step shows the plan for you to approve.")
    );
    assert_eq!(
        text(cx, window, ACTION_FORM_SUBMIT_ID).as_deref(),
        Some("Review plan…")
    );
    assert_eq!(
        text(cx, window, ACTION_FORM_CANCEL_ID).as_deref(),
        Some("Cancel")
    );
    assert!(
        opened.tools.sent().is_empty(),
        "the press alone sends nothing"
    );
    assert!(
        !drawn(cx, window, ACTION_FORM_SAID_ID),
        "nothing was said yet"
    );

    // Submitted empty: the problem names the field, nothing is sent.
    click(cx, window, ACTION_FORM_SUBMIT_ID);
    assert_eq!(
        text(cx, window, form_problem_id("body")).as_deref(),
        Some("Comment is required.")
    );
    assert!(opened.tools.sent().is_empty());
    assert!(drawn(cx, window, ACTION_FORM_ID));

    // Editing the field takes its problem away.
    type_into(cx, window, form_control_id("body"), "Looks fixed");
    assert!(!drawn(cx, window, form_problem_id("body")));

    click(cx, window, ACTION_FORM_SUBMIT_ID);
    assert_eq!(opened.tools.sent(), [comment_start("Looks fixed")]);
    // The button waits for the answer.
    assert!(!enabled(cx, window, ACTION_FORM_SUBMIT_ID));
    opened.tools.answer_start(Ok(ActionBatch {
        id: batch_id(1),
        runs: vec![comment_run(1, RECORD)],
    }));
    frame(cx, window);
    assert!(!drawn(cx, window, ACTION_FORM_ID) && drawn(cx, window, RUN_SHEET_ID));
    assert_eq!(opened.tools.sent().len(), 1, "starting approved nothing");
}

#[gpui_kit::test]
fn the_first_field_has_the_focus_and_enter_in_a_field_starts_nothing(cx: &mut TestAppContext) {
    // `add_labels` takes `Labels`, a single-line box of tags.
    let opened = issue_shown(cx);
    let window = opened.window;
    click(cx, window, record_action_id("add_labels"));
    assert_eq!(
        text(cx, window, ACTION_FORM_TITLE_ID).as_deref(),
        Some("Add labels")
    );
    // Nothing was clicked: what is typed goes to the first field.
    type_here(cx, window, "bug");
    press(cx, window, "enter");
    assert!(opened.tools.sent().is_empty(), "Enter starts nothing");
    assert!(drawn(cx, window, ACTION_FORM_ID), "and closes nothing");
    click(cx, window, ACTION_FORM_SUBMIT_ID);
    assert_eq!(
        opened.tools.sent(),
        [RunCall::Start {
            plugin: "github".into(),
            action: "add_labels".into(),
            request: StartRunsRequest {
                resource: Some("issue".into()),
                targets: vec![RECORD.into()],
                inputs: json!({"labels": ["bug"]}),
            },
        }]
    );
}

#[gpui_kit::test]
fn enter_in_a_multiline_box_adds_a_line_and_starts_nothing(cx: &mut TestAppContext) {
    // `comment`'s `body` is a multiline box.
    let opened = issue_shown(cx);
    let window = opened.window;
    click(cx, window, record_action_id("comment"));
    type_into(cx, window, form_control_id("body"), "a");
    press(cx, window, "enter");
    assert!(opened.tools.sent().is_empty(), "Enter starts nothing");
    assert!(drawn(cx, window, ACTION_FORM_ID), "and closes nothing");
    type_here(cx, window, "b");
    assert!(opened.tools.sent().is_empty());
    click(cx, window, ACTION_FORM_SUBMIT_ID);
    assert_eq!(opened.tools.sent(), [comment_start("a\nb")]);
}

#[gpui_kit::test]
fn enter_on_the_focused_submit_button_starts_nothing(cx: &mut TestAppContext) {
    let opened = issue_shown(cx);
    let window = opened.window;
    click(cx, window, record_action_id("comment"));
    type_into(cx, window, form_control_id("body"), "Looks fixed");
    // Tab from the field to the submit button.
    for _ in 0..4 {
        if is_focused(cx, window, ACTION_FORM_SUBMIT_ID) {
            break;
        }
        press(cx, window, "tab");
    }
    assert!(is_focused(cx, window, ACTION_FORM_SUBMIT_ID));
    press(cx, window, "enter");
    assert!(opened.tools.sent().is_empty() && drawn(cx, window, ACTION_FORM_ID));
    press(cx, window, "space");
    assert_eq!(opened.tools.sent(), [comment_start("Looks fixed")]);
}

#[gpui_kit::test]
fn a_local_action_with_inputs_asks_through_its_form_whose_button_reads_run(
    cx: &mut TestAppContext,
) {
    let opened = effort_shown(cx);
    let window = opened.window;
    click(cx, window, record_action_id("reap"));
    assert!(
        !drawn(cx, window, LOCAL_QUESTION_TITLE_ID),
        "its form is the question"
    );
    assert_eq!(
        text(cx, window, ACTION_FORM_SUBTITLE_ID).as_deref(),
        Some("Work · Docs site")
    );
    assert_eq!(
        text(cx, window, ACTION_FORM_NOTE_ID).as_deref(),
        Some("The daemon on this computer runs the plugin's command there; the command line it ran is shown in Changes.")
    );
    assert_eq!(
        text(cx, window, ACTION_FORM_SUBMIT_ID).as_deref(),
        Some("Run")
    );
    press(cx, window, "enter");
    assert!(opened.tools.sent().is_empty());
    click(cx, window, ACTION_FORM_SUBMIT_ID);
    assert_eq!(
        opened.tools.sent(),
        [RunCall::Start {
            plugin: "work".into(),
            action: "reap".into(),
            request: StartRunsRequest {
                resource: Some("effort".into()),
                targets: vec!["e-1".into()],
                inputs: json!({"force": false}),
            },
        }]
    );
    let mut run = local_command(2, "e-1");
    run.action = "reap".into();
    run.label = "Reap".into();
    opened.tools.answer_start(Ok(ActionBatch {
        id: batch_id(2),
        runs: vec![run],
    }));
    frame(cx, window);
    assert!(!drawn(cx, window, ACTION_FORM_ID));
    assert!(
        !drawn(cx, window, RUN_SHEET_ID),
        "a local start opens no sheet"
    );
    assert_eq!(
        text(cx, window, ACTION_NOTICE_ID).as_deref(),
        Some("Reap started")
    );
}

#[gpui_kit::test]
fn a_refused_start_keeps_the_form_and_what_was_typed(cx: &mut TestAppContext) {
    let opened = issue_shown(cx);
    let window = opened.window;
    let refusal = "input \"body\" is required";
    click(cx, window, record_action_id("comment"));
    type_into(cx, window, form_control_id("body"), "   ");
    click(cx, window, ACTION_FORM_SUBMIT_ID);
    assert_eq!(opened.tools.sent(), [comment_start("   ")]);
    opened
        .tools
        .answer_start(Err(FakeTools::api_error(400, "invalid_inputs", refusal)));
    frame(cx, window);
    assert_eq!(
        text(cx, window, ACTION_FORM_SAID_ID).as_deref(),
        Some(refusal)
    );
    assert!(!drawn(cx, window, RUN_SHEET_ID));
    assert!(drawn(cx, window, ACTION_FORM_ID));
    assert!(
        text(cx, window, ACTION_NOTICE_ID).is_none(),
        "the form says it, not a notice"
    );
    assert!(
        enabled(cx, window, ACTION_FORM_SUBMIT_ID),
        "it can be submitted again"
    );

    // Submitted again: a second start, with every value typed before.
    click(cx, window, ACTION_FORM_SUBMIT_ID);
    assert_eq!(
        opened.tools.sent(),
        [comment_start("   "), comment_start("   ")]
    );
    opened
        .tools
        .answer_start(Err(FakeTools::api_error(400, "invalid_inputs", refusal)));
    frame(cx, window);

    // Typed over and submitted a third time: what was typed is still there.
    type_into(cx, window, form_control_id("body"), "ok");
    click(cx, window, ACTION_FORM_SUBMIT_ID);
    let sent = opened.tools.sent();
    assert_eq!(sent.len(), 3);
    let RunCall::Start { request, .. } = &sent[2] else {
        panic!("a start: {sent:?}");
    };
    let body = request.inputs["body"].as_str().unwrap().to_owned();
    assert!(body.contains("ok") && body.contains("   "), "{body:?}");
}

#[gpui_kit::test]
fn an_open_run_of_the_action_opens_its_sheet_and_no_form(cx: &mut TestAppContext) {
    let opened = issue_shown(cx);
    dispatch(
        cx,
        &opened,
        Action::ActionRunsUpserted(vec![comment_run(1, RECORD)]),
    );
    click(cx, opened.window, record_action_id("comment"));
    assert!(drawn(cx, opened.window, RUN_SHEET_ID) && !drawn(cx, opened.window, ACTION_FORM_ID));
    assert!(opened.tools.sent().is_empty());
}

#[gpui_kit::test]
fn a_start_with_no_answer_disables_the_forms_button(cx: &mut TestAppContext) {
    let opened = issue_shown_with(
        cx,
        ShellOptions {
            command_timeout: Some(Duration::from_secs(5)),
            ..Default::default()
        },
    );
    let window = opened.window;
    click(cx, window, record_action_id("comment"));
    type_into(cx, window, form_control_id("body"), "Looks fixed");
    click(cx, window, ACTION_FORM_SUBMIT_ID);
    assert_eq!(opened.tools.sent().len(), 1);
    cx.executor().advance_clock(Duration::from_secs(5));
    frame(cx, window);
    assert_eq!(
        text(cx, window, ACTION_FORM_SAID_ID).as_deref(),
        Some(START_SILENT_TEXT)
    );
    assert!(!enabled(cx, window, ACTION_FORM_SUBMIT_ID));
    click(cx, window, ACTION_FORM_SUBMIT_ID);
    assert_eq!(opened.tools.sent().len(), 1, "nothing is sent again");
    // Cancel closes the form.
    click(cx, window, ACTION_FORM_CANCEL_ID);
    assert!(!drawn(cx, window, ACTION_FORM_ID));
}

#[gpui_kit::test]
fn a_second_press_while_the_form_is_open_opens_no_second_form(cx: &mut TestAppContext) {
    let opened = issue_shown(cx);
    let window = opened.window;
    // Two presses before the form's first frame.
    with_window(cx, window, |window, cx| {
        window.click(record_action_id("comment"), cx);
        window.click(record_action_id("comment"), cx);
    });
    frame(cx, window);
    press(cx, window, "escape");
    assert!(
        !drawn(cx, window, ACTION_FORM_ID),
        "one Escape closes the only form"
    );
    assert!(opened.tools.sent().is_empty());
}

#[gpui_kit::test]
fn a_click_outside_the_form_keeps_it(cx: &mut TestAppContext) {
    let opened = issue_shown(cx);
    let window = opened.window;
    click(cx, window, record_action_id("comment"));
    type_into(cx, window, form_control_id("body"), "Looks fixed");
    // A click well left of the dialog, which is centred: on its backdrop.
    with_window(cx, window, |window, cx| {
        let form = window.find(ACTION_FORM_ID).bounds();
        assert!(form.left() > Pixels::from(120.), "the dialog is centred");
        click_at(window, Point::new(Pixels::from(100.), form.center().y), cx)
    });
    frame(cx, window);
    assert!(drawn(cx, window, ACTION_FORM_ID));
    // What was typed is still there: it is what the button sends.
    click(cx, window, ACTION_FORM_SUBMIT_ID);
    assert_eq!(opened.tools.sent(), [comment_start("Looks fixed")]);
    opened
        .tools
        .answer_start(Err(FakeTools::api_error(400, "invalid_inputs", "no")));
    frame(cx, window);
    // Escape closes the form and starts nothing more.
    press(cx, window, "escape");
    assert!(!drawn(cx, window, ACTION_FORM_ID));
    assert_eq!(opened.tools.sent().len(), 1);
}
