//! Headless checks of a table's selection and a tool's toolbar: the marks in
//! the first cell of each record row (offered only while the view's resource
//! has an action that takes a selection; at most 50; Space on the selected
//! row; cleared when the table starts over, and a record that left is
//! unmarked), the selection bar that offers the plugin's selection actions
//! for the records marked, one run each in the table's order, a local
//! action that asks first and names the records, an action that already has
//! an open run on one of them, and the toolbar's actions for the view's
//! resource and the plugin's own.
//!
//! Every shell here is offline and connected, its tool commands a
//! [`FakeTools`] and its clock fixed; a wait is the test executor's clock.
//!
//! Kit names are imported one by one: with `test-support` on, a glob import
//! would bring in GPUI's `test` attribute and shadow the built-in `#[test]`.

mod common;

use std::rc::Rc;

use chrono::DateTime;
use common::action_runs::{batch_id, failed, in_batch, local_command, proposed, run_id};
use common::tools::{
    github_with_actions, item, needs_auth, page, with_state, work_status, FakeTools, RunCall,
};
use common::ui::open_shell_options;
use gpui_kit::base::Root;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AppContext as _, ElementId, Entity, Focusable as _, InputEvent as _, Modifiers, MouseButton,
    MouseDownEvent, MouseUpEvent, Pixels, Point, TestAppContext, WindowHandle,
};
use serde_json::json;
use smithagents_app::actions_vm::SELECTION_FULL_TEXT;
use smithagents_app::model::{Action, Connection};
use smithagents_app::shell::{Shell, ShellOptions};
use smithagents_app::shell_state::{Clock, RightView, ShellState};
use smithagents_app::tools_vm::tool_button_id;
use smithagents_app::views::action_start::{
    ACTION_FORM_CANCEL_ID, ACTION_FORM_ID, ACTION_FORM_SUBMIT_ID, ACTION_FORM_SUBTITLE_ID,
    ACTION_NOTICE_ID, LOCAL_QUESTION_CANCEL_ID, LOCAL_QUESTION_RUN_ID, LOCAL_QUESTION_TEXT_ID,
};
use smithagents_app::views::action_runs_watch::run_notice_id;
use smithagents_app::views::filter_bar::{filter_chip_id, filter_item_id};
use smithagents_app::views::run_sheet::{RUN_SHEET_ID, RUN_SHEET_TITLE_ID};
use smithagents_app::views::tool_table::{disclosure_id, mark_id};
use smithagents_app::views::tool_view::{
    selection_action_id, tool_action_id, ToolView, TOOL_ACTIONS_ID, TOOL_SELECTION_CLEAR_ID,
    TOOL_SELECTION_COUNT_ID, TOOL_SELECTION_ID,
};
use smithagents_core::action::{ActionBatch, ActionRun, StartRunsRequest};
use smithagents_core::plugin::{PluginStatus, ResourceItem};

const NOW: &str = "2026-12-02T12:00:00Z";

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

/// Types `typed` into whatever has the focus.
fn type_here(cx: &mut TestAppContext, window: WindowHandle<Root>, typed: &str) {
    with_window(cx, window, |window, cx| window.input(typed, cx));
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

struct Opened {
    window: WindowHandle<Root>,
    state: Entity<ShellState>,
    shell: Entity<Shell>,
    tools: Rc<FakeTools>,
}

fn fixed_clock() -> Clock {
    Rc::new(|| DateTime::parse_from_rfc3339(NOW).unwrap())
}

fn open(cx: &mut TestAppContext) -> Opened {
    let tools = Rc::new(FakeTools::default());
    let mut options = ShellOptions {
        tool_commands: Some(tools.clone()),
        clock: Some(fixed_clock()),
        ..Default::default()
    };
    options
        .model
        .apply(Action::ConnectionChanged(Connection::Connected));
    let (window, shell) = open_shell_options(cx, options, (1200., 800.));
    let state = shell.read_with(cx, |shell, _| shell.state().clone());
    frame(cx, window);
    Opened {
        window,
        state,
        shell,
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

/// An issue of `octo-org/widgets`, id `i-<n>`.
fn issue(n: u64, title: &str) -> ResourceItem {
    item(
        &format!("i-{n}"),
        title,
        json!({"reference": format!("#{n}"), "status": "open"}),
    )
}

fn three_issues() -> Vec<ResourceItem> {
    vec![issue(1, "One"), issue(2, "Two"), issue(3, "Three")]
}

/// A shell whose daemon lists `plugin`, its tool `tool` open on `items`.
fn shown(
    cx: &mut TestAppContext,
    plugin: PluginStatus,
    tool: &str,
    items: Vec<ResourceItem>,
) -> (Opened, Entity<ToolView>) {
    let opened = open(cx);
    load(cx, &opened, vec![plugin]);
    click(cx, opened.window, tool_button_id(tool));
    opened.tools.answer_items(Ok(page(items, None)));
    frame(cx, opened.window);
    with_window(cx, opened.window, |window, _| window.activate_window());
    let view = opened
        .shell
        .read_with(cx, |shell, cx| shell.tool_view(tool, cx))
        .expect("the tool's view is alive");
    (opened, view)
}

fn issues_shown(cx: &mut TestAppContext) -> (Opened, Entity<ToolView>) {
    shown(cx, github_with_actions(), "github:issues", three_issues())
}

/// The ids of the records marked, in the table's order.
fn marked(cx: &mut TestAppContext, view: &Entity<ToolView>) -> Vec<String> {
    view.read_with(cx, |view, cx| {
        view.table()
            .read(cx)
            .delegate()
            .marked()
            .into_iter()
            .map(|target| target.id)
            .collect()
    })
}

/// Marks the record at drawn row `row` as the table's own call does.
fn mark_row(cx: &mut TestAppContext, view: &Entity<ToolView>, row: usize) {
    let table = view.read_with(cx, |view, _| view.table().clone());
    table.update(cx, |table, cx| {
        table.delegate_mut().toggle_mark(row, cx);
    });
}

fn tab_to_table(cx: &mut TestAppContext, window: WindowHandle<Root>, view: &Entity<ToolView>) {
    let table = view.read_with(cx, |view, _| view.table().clone());
    for _ in 0..80 {
        let focused = with_window(cx, window, |window, cx| {
            table.read(cx).focus_handle(cx).is_focused(window)
        });
        if focused {
            return;
        }
        press(cx, window, "tab");
    }
    panic!("Tab never reached the table");
}

fn start_of(plugin: &str, action: &str, request: StartRunsRequest) -> RunCall {
    RunCall::Start {
        plugin: plugin.into(),
        action: action.into(),
        request,
    }
}

/// A proposed run of github's `add_labels` on the issue `record`, in batch
/// `batch`.
fn labels_run(n: u32, record: &str, batch: u32) -> ActionRun {
    let mut run = in_batch(proposed(n, record), batch);
    run.action = "add_labels".into();
    run.label = "Add labels".into();
    run
}

#[gpui_kit::test]
fn marks_are_offered_only_where_an_action_takes_a_selection(cx: &mut TestAppContext) {
    let (opened, _) = issues_shown(cx);
    let window = opened.window;
    assert!(drawn(cx, window, mark_id(0)));
    assert_eq!(
        text(cx, window, mark_id(0)).as_deref(),
        Some("Select One"),
        "named by the record's title"
    );
    assert!(!drawn(cx, window, TOOL_SELECTION_ID), "nothing is marked");

    // The pull requests' resource has no action of scope selection.
    click(cx, window, tool_button_id("github:pulls"));
    opened.tools.answer_items(Ok(page(
        vec![item("p-1", "A pull request", json!({}))],
        None,
    )));
    frame(cx, window);
    assert!(!drawn(cx, window, mark_id(0)));

    // A child row of the repositories' tool draws none, though a record of
    // it does when its resource has such an action.
    let mut github = github_with_actions();
    let mut archive = github.actions[3].clone();
    archive.id = "archive".into();
    archive.label = "Archive".into();
    archive.inputs = Vec::new();
    archive.applies_to.as_mut().unwrap().resources = vec!["repository".into()];
    github.actions.push(archive);
    load(cx, &opened, vec![github]);
    // The tools already open read their records again; answer those first.
    for _ in 2..opened.tools.items_params().len() {
        opened.tools.answer_items(Ok(page(Vec::new(), None)));
    }
    frame(cx, window);
    click(cx, window, tool_button_id("github:repos"));
    opened.tools.answer_items(Ok(page(
        vec![item(
            "github.com/octo/alpha",
            "octo/alpha",
            json!({"repository": "octo/alpha", "default_branch": "main", "stars": 5}),
        )],
        None,
    )));
    frame(cx, window);
    assert!(drawn(cx, window, mark_id(0)));
    click(cx, window, disclosure_id(0));
    opened.tools.answer_items(Ok(page(
        vec![item(
            "github.com/octo/alpha@main",
            "main",
            json!({"repository": "github.com/octo/alpha", "commit": "abc1234"}),
        )],
        None,
    )));
    frame(cx, window);
    assert!(
        drawn(cx, window, "table-cell-1:1"),
        "the child row is drawn"
    );
    assert!(!drawn(cx, window, mark_id(1)), "the child row is no record");

    // Space on the selected child row marks nothing.
    let view = opened
        .shell
        .read_with(cx, |shell, cx| shell.tool_view("github:repos", cx))
        .expect("the tool's view is alive");
    click(cx, window, "table-cell-1:1");
    tab_to_table(cx, window, &view);
    press(cx, window, "space");
    assert!(marked(cx, &view).is_empty());
    assert!(!drawn(cx, window, TOOL_SELECTION_ID));
    // Nor does the record's row do so unselected: Space on it marks it.
    click(cx, window, "table-cell-0:1");
    tab_to_table(cx, window, &view);
    press(cx, window, "space");
    assert_eq!(marked(cx, &view), ["github.com/octo/alpha"]);
}

/// A left click at `at` on the frame as last drawn: it draws no new frame
/// first, so a button whose marks changed since the draw is pressed as it
/// was drawn.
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

#[gpui_kit::test]
fn a_press_after_the_marks_or_the_action_changed_starts_nothing(cx: &mut TestAppContext) {
    let (opened, view) = issues_shown(cx);
    let window = opened.window;
    click(cx, window, mark_id(0));
    click(cx, window, mark_id(2));
    // Control: the same raw press with nothing changed reaches the button
    // and opens the form, so the presses below are held by the guard and
    // not by a click that missed.
    with_window(cx, window, |window, cx| {
        let at = window
            .find(selection_action_id("add_labels"))
            .bounds()
            .center();
        press_at(window, at, cx);
    });
    cx.run_until_parked();
    frame(cx, window);
    assert!(
        drawn(cx, window, ACTION_FORM_ID),
        "a fresh press opens the form"
    );
    click(cx, window, ACTION_FORM_CANCEL_ID);
    assert!(!drawn(cx, window, ACTION_FORM_ID));
    // Another record is marked after the frame was drawn and before the
    // press: the button still drawn is for the two records.
    with_window(cx, window, |window, cx| {
        let at = window
            .find(selection_action_id("add_labels"))
            .bounds()
            .center();
        let table = view.read(cx).table().clone();
        table.update(cx, |table, cx| {
            table.delegate_mut().toggle_mark(1, cx);
        });
        press_at(window, at, cx);
    });
    cx.run_until_parked();
    assert!(opened.tools.sent().is_empty());
    assert!(
        !drawn(cx, window, ACTION_FORM_ID),
        "no form for a selection nobody saw"
    );

    // The plugin no longer offers the action after the draw.
    let mut changed = github_with_actions();
    changed.actions.retain(|action| action.id != "add_labels");
    with_window(cx, window, |window, cx| {
        let at = window
            .find(selection_action_id("add_labels"))
            .bounds()
            .center();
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
    assert!(opened.tools.sent().is_empty());
    assert!(!drawn(cx, window, ACTION_FORM_ID));
    assert!(
        !drawn(cx, window, TOOL_SELECTION_ID),
        "no action takes a selection now: the marks are gone"
    );
}

#[gpui_kit::test]
fn marked_records_start_one_run_each_in_the_tables_order(cx: &mut TestAppContext) {
    let (opened, _) = issues_shown(cx);
    let window = opened.window;
    click(cx, window, mark_id(2));
    click(cx, window, mark_id(0));
    assert_eq!(
        text(cx, window, TOOL_SELECTION_COUNT_ID).as_deref(),
        Some("2 selected")
    );
    // A mark is no selection of the row: the right pane shows no record.
    assert!(opened
        .state
        .read_with(cx, |state, _| state.selected_record().is_none()));
    assert_ne!(
        opened.state.read_with(cx, |state, _| state.right_view()),
        RightView::Record
    );
    assert_eq!(
        text(cx, window, selection_action_id("add_labels")).as_deref(),
        Some("Add labels…")
    );
    click(cx, window, selection_action_id("add_labels"));
    assert_eq!(
        text(cx, window, ACTION_FORM_SUBTITLE_ID).as_deref(),
        Some("GitHub · One, Three")
    );
    type_here(cx, window, "bug");
    click(cx, window, ACTION_FORM_SUBMIT_ID);
    assert_eq!(
        opened.tools.sent(),
        [start_of(
            "github",
            "add_labels",
            StartRunsRequest {
                resource: Some("issue".into()),
                targets: vec!["i-1".into(), "i-3".into()],
                inputs: json!({"labels": ["bug"]}),
            }
        )]
    );
    opened.tools.answer_start(Ok(ActionBatch {
        id: batch_id(7),
        runs: vec![labels_run(1, "i-1", 7), labels_run(2, "i-3", 7)],
    }));
    frame(cx, window);
    assert_eq!(
        text(cx, window, RUN_SHEET_TITLE_ID).as_deref(),
        Some("Add labels: 2 runs")
    );
    press(cx, window, "escape");
    assert!(
        !drawn(cx, window, TOOL_SELECTION_ID),
        "the marks are cleared once the runs exist"
    );
}

#[gpui_kit::test]
fn space_marks_the_selected_row_and_clear_unmarks_all(cx: &mut TestAppContext) {
    let (opened, view) = issues_shown(cx);
    let window = opened.window;
    tab_to_table(cx, window, &view);
    press(cx, window, "space");
    assert!(
        marked(cx, &view).is_empty(),
        "with no row selected Space marks nothing"
    );
    press(cx, window, "down");
    press(cx, window, "space");
    press(cx, window, "down");
    press(cx, window, "space");
    assert_eq!(
        text(cx, window, TOOL_SELECTION_COUNT_ID).as_deref(),
        Some("2 selected")
    );
    assert_eq!(marked(cx, &view), ["i-1", "i-2"]);
    press(cx, window, "space");
    assert_eq!(
        text(cx, window, TOOL_SELECTION_COUNT_ID).as_deref(),
        Some("1 selected")
    );
    assert_eq!(marked(cx, &view), ["i-1"]);
    click(cx, window, TOOL_SELECTION_CLEAR_ID);
    assert!(!drawn(cx, window, TOOL_SELECTION_ID));
    assert!(marked(cx, &view).is_empty());
}

#[gpui_kit::test]
fn the_fifty_first_mark_is_refused_and_said(cx: &mut TestAppContext) {
    let items: Vec<ResourceItem> = (1..=51).map(|n| issue(n, &format!("Issue {n}"))).collect();
    let (opened, view) = shown(cx, github_with_actions(), "github:issues", items);
    let window = opened.window;
    for row in 0..50 {
        mark_row(cx, &view, row);
    }
    frame(cx, window);
    assert_eq!(
        text(cx, window, TOOL_SELECTION_COUNT_ID).as_deref(),
        Some("50 selected, the most one action takes")
    );
    let table = view.read_with(cx, |view, _| view.table().clone());
    table.update(cx, |table, cx| table.scroll_to_row(50, cx));
    frame(cx, window);
    click(cx, window, mark_id(50));
    assert_eq!(
        text(cx, window, ACTION_NOTICE_ID).as_deref(),
        Some(SELECTION_FULL_TEXT)
    );
    assert_eq!(marked(cx, &view).len(), 50);
}

#[gpui_kit::test]
fn a_filter_or_a_sort_clears_the_marks_and_a_record_that_left_is_unmarked(cx: &mut TestAppContext) {
    let (opened, view) = issues_shown(cx);
    let (window, tools) = (opened.window, &opened.tools);

    // A filter chosen: the table starts over, nothing is marked.
    click(cx, window, mark_id(0));
    click(cx, window, mark_id(1));
    assert_eq!(marked(cx, &view).len(), 2);
    click(cx, window, filter_chip_id("status"));
    with_window(cx, window, |window, cx| {
        window.within("popup-menu").click(filter_item_id(1), cx)
    });
    frame(cx, window);
    assert!(marked(cx, &view).is_empty());
    assert!(!drawn(cx, window, TOOL_SELECTION_ID));
    tools.answer_items(Ok(page(three_issues(), None)));
    frame(cx, window);

    // A sort: the same.
    click(cx, window, mark_id(0));
    click(cx, window, mark_id(1));
    assert_eq!(marked(cx, &view).len(), 2);
    click(cx, window, ("icon-sort", 5usize));
    assert!(marked(cx, &view).is_empty());
    assert!(!drawn(cx, window, TOOL_SELECTION_ID));
    tools.answer_items(Ok(page(three_issues(), None)));
    frame(cx, window);

    // The page read again without i-3: its mark goes, the other stays.
    click(cx, window, mark_id(0));
    click(cx, window, mark_id(2));
    assert_eq!(marked(cx, &view), ["i-1", "i-3"]);
    load(cx, &opened, vec![github_with_actions()]);
    tools.answer_items(Ok(page(vec![issue(1, "One"), issue(2, "Two")], None)));
    frame(cx, window);
    assert_eq!(marked(cx, &view), ["i-1"]);
    assert_eq!(
        text(cx, window, TOOL_SELECTION_COUNT_ID).as_deref(),
        Some("1 selected")
    );
}

#[gpui_kit::test]
fn a_selection_with_an_open_run_starts_nothing_and_says_so(cx: &mut TestAppContext) {
    let (opened, _) = issues_shown(cx);
    let window = opened.window;
    dispatch(
        cx,
        &opened,
        Action::ActionRunsUpserted(vec![labels_run(1, "i-1", 1)]),
    );
    click(cx, window, mark_id(0));
    click(cx, window, mark_id(1));
    click(cx, window, selection_action_id("add_labels"));
    assert_eq!(
        text(cx, window, ACTION_NOTICE_ID).as_deref(),
        Some("A run of this action on 1 of these records has not ended. Open Changes to approve or cancel it first.")
    );
    assert!(opened.tools.sent().is_empty() && !drawn(cx, window, ACTION_FORM_ID));
    assert!(!drawn(cx, window, RUN_SHEET_ID));
}

#[gpui_kit::test]
fn a_local_action_on_a_selection_asks_first_and_names_the_records(cx: &mut TestAppContext) {
    let efforts: Vec<ResourceItem> = (1..=7)
        .map(|n| item(&format!("e-{n}"), &format!("E{n}"), json!({})))
        .collect();
    let (opened, view) = shown(cx, work_status(), "work:efforts", efforts);
    let window = opened.window;
    for row in 0..7 {
        mark_row(cx, &view, row);
    }
    frame(cx, window);
    click(cx, window, selection_action_id("retire"));
    assert_eq!(
        text(cx, window, LOCAL_QUESTION_TEXT_ID).as_deref(),
        Some("Retire of Work, on E1, E2, E3, E4, E5 and 2 more. The daemon on this computer runs the plugin's command there; the command line it ran is shown in Changes.")
    );
    assert!(opened.tools.sent().is_empty());
    click(cx, window, LOCAL_QUESTION_CANCEL_ID);
    assert!(opened.tools.sent().is_empty());
    assert_eq!(
        text(cx, window, TOOL_SELECTION_COUNT_ID).as_deref(),
        Some("7 selected"),
        "a cancelled question keeps the marks"
    );

    click(cx, window, selection_action_id("retire"));
    click(cx, window, LOCAL_QUESTION_RUN_ID);
    assert_eq!(
        opened.tools.sent(),
        [start_of(
            "work",
            "retire",
            StartRunsRequest {
                resource: Some("effort".into()),
                targets: (1..=7).map(|n| format!("e-{n}")).collect(),
                inputs: json!({}),
            }
        )]
    );
    // While the start waits, every button of the bar is off.
    assert_eq!(
        disabled(cx, window, selection_action_id("retire")),
        Some(true)
    );
    assert_eq!(disabled(cx, window, TOOL_SELECTION_CLEAR_ID), Some(true));
    let mut run = local_command(1, "e-1");
    run.action = "retire".into();
    run.label = "Retire".into();
    opened.tools.answer_start(Ok(ActionBatch {
        id: batch_id(1),
        runs: vec![run],
    }));
    frame(cx, window);
    assert!(
        !drawn(cx, window, TOOL_SELECTION_ID),
        "the marks are cleared"
    );
}

#[gpui_kit::test]
fn the_toolbar_offers_the_resources_actions_then_the_plugins_own(cx: &mut TestAppContext) {
    let (opened, _) = issues_shown(cx);
    let window = opened.window;
    assert!(drawn(cx, window, TOOL_ACTIONS_ID));
    assert_eq!(
        text(cx, window, tool_action_id("refresh")).as_deref(),
        Some("Refresh…")
    );
    assert_eq!(
        text(cx, window, tool_action_id("check")).as_deref(),
        Some("Check sign-in…")
    );
    // `refresh` is drawn before `check`, though the manifest lists `check`
    // first.
    let (refresh, check) = with_window(cx, window, |window, _| {
        (
            window.find(tool_action_id("refresh")).bounds(),
            window.find(tool_action_id("check")).bounds(),
        )
    });
    assert!(
        (refresh.origin.y, refresh.origin.x) < (check.origin.y, check.origin.x),
        "the resource's action comes first"
    );
    assert!(
        !drawn(cx, window, tool_action_id("add_labels"))
            && !drawn(cx, window, tool_action_id("close")),
        "a row or selection action is no toolbar action"
    );

    // The plugin's own action applies to no resource.
    click(cx, window, tool_action_id("check"));
    assert_eq!(
        opened.tools.sent(),
        [start_of(
            "github",
            "check",
            StartRunsRequest {
                resource: None,
                targets: Vec::new(),
                inputs: json!({}),
            }
        )]
    );
    let mut checked = proposed(1, "none");
    checked.action = "check".into();
    checked.label = "Check sign-in".into();
    checked.resource = None;
    checked.target = None;
    opened.tools.answer_start(Ok(ActionBatch {
        id: batch_id(1),
        runs: vec![checked],
    }));
    frame(cx, window);
    assert!(drawn(cx, window, RUN_SHEET_ID), "its plan is the decision");
    press(cx, window, "escape");

    // A local action asks first, and starts only at Run.
    click(cx, window, tool_action_id("refresh"));
    assert_eq!(
        text(cx, window, LOCAL_QUESTION_TEXT_ID).as_deref(),
        Some("Refresh of GitHub. The daemon on this computer runs the plugin's command there; the command line it ran is shown in Changes.")
    );
    assert_eq!(opened.tools.sent().len(), 1, "nothing is sent until Run");
    click(cx, window, LOCAL_QUESTION_RUN_ID);
    assert_eq!(
        opened.tools.sent()[1],
        start_of(
            "github",
            "refresh",
            StartRunsRequest {
                resource: Some("issue".into()),
                targets: Vec::new(),
                inputs: json!({}),
            }
        )
    );

    // The repositories' tool offers only the plugin's own action.
    click(cx, window, tool_button_id("github:repos"));
    assert_eq!(
        text(cx, window, tool_action_id("check")).as_deref(),
        Some("Check sign-in…")
    );
    assert!(!drawn(cx, window, tool_action_id("refresh")));

    // A plugin that is not ready offers no row.
    load(
        cx,
        &opened,
        vec![with_state(github_with_actions(), needs_auth())],
    );
    assert!(!drawn(cx, window, TOOL_ACTIONS_ID));
}

#[gpui_kit::test]
fn each_failed_run_of_a_local_start_has_its_own_notice(cx: &mut TestAppContext) {
    let efforts: Vec<ResourceItem> = (1..=3)
        .map(|n| item(&format!("e-{n}"), &format!("E{n}"), json!({})))
        .collect();
    let (opened, view) = shown(cx, work_status(), "work:efforts", efforts);
    let window = opened.window;
    for row in 0..3 {
        mark_row(cx, &view, row);
    }
    frame(cx, window);
    click(cx, window, selection_action_id("retire"));
    click(cx, window, LOCAL_QUESTION_RUN_ID);
    let runs: Vec<ActionRun> = (1..=3)
        .map(|n| {
            let mut run = failed(local_command(n, &format!("e-{n}")), "it failed", 0);
            run.action = "retire".into();
            run.label = "Retire".into();
            run.batch_id = batch_id(1);
            run
        })
        .collect();
    opened.tools.answer_start(Ok(ActionBatch {
        id: batch_id(1),
        runs,
    }));
    frame(cx, window);
    for n in 1..=3 {
        assert!(
            drawn(cx, window, run_notice_id(run_id(n))),
            "run {n} has a notice of its own"
        );
    }
    assert!(
        drawn(cx, window, ACTION_NOTICE_ID),
        "the started notice is not replaced by a failure"
    );
}
