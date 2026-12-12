//! Headless checks of the Changes tool: the runs of plugins' actions the
//! shell reads once its model is connected (two listings at once, again
//! after a reconnect), the list in the bottom pane that says whose runs
//! they are, the note that stands in for the rows while the runs are not
//! known, the button on the rail that counts the runs awaiting a decision,
//! the older pages, and the pane it shares with a bottom tool.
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
use common::action_runs::{
    approved, at, cancelled, done, event, in_batch, proposed, run_id, running,
};
use common::tools::{github_status, FakeTools, RunCall};
use common::ui::{
    applied_selected_tile, open_shell_options, painted_at_centre_of, scroll_changes_to_a_row,
};
use gpui_kit::base::Root;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AppContext as _, ElementId, Entity, TestAppContext, WindowHandle};
use smithagents_app::action_runs_vm::{NO_RUNS_TEXT, RUNS_UNREAD_TEXT};
use smithagents_app::model::{Action, Connection, ShellModel};
use smithagents_app::shell::{Shell, ShellOptions};
use smithagents_app::shell_state::{Clock, ShellState};
use smithagents_app::table_vm::LOADING_TEXT;
use smithagents_app::tools_vm::tool_button_id;
use smithagents_app::view_models::NOT_CONNECTED_TEXT;
use smithagents_app::views::changes::{
    changes_open_id, changes_review_all_id, changes_row_id, CHANGES_CLOSE_ID, CHANGES_NOTE_ID,
    CHANGES_OF_ID, CHANGES_OLDER_ID, CHANGES_TITLE_ID, CHANGES_TRY_AGAIN_ID, CHANGES_VIEW_ID,
};
use smithagents_app::views::rail::RAIL_CHANGES_ID;
use smithagents_app::views::run_sheet::RUN_SHEET_TITLE_ID;
use smithagents_app::views::tool_table::TOOL_TABLE_ID;
use smithagents_core::action::{ActionRun, RunFilter};

const NOW: &str = "2026-12-02T12:00:00Z";
const TIMEOUT: Duration = Duration::from_secs(5);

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

struct Opened {
    window: WindowHandle<Root>,
    shell: Entity<Shell>,
    state: Entity<ShellState>,
    tools: Rc<FakeTools>,
}

fn fixed_clock() -> Clock {
    Rc::new(|| DateTime::parse_from_rfc3339(NOW).unwrap())
}

/// An offline shell from `options` in a 1200x800 window, connected, its tool
/// commands [`Opened::tools`], its clock at [`NOW`] and its command timeout
/// [`TIMEOUT`]. A dialog that closes leaves at once.
fn open_with(cx: &mut TestAppContext, mut options: ShellOptions) -> Opened {
    cx.update(|cx| cx.set_reduce_motion(true));
    let tools = Rc::new(FakeTools::default());
    options.tool_commands = Some(tools.clone());
    options.clock = Some(fixed_clock());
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
        tools,
    }
}

fn dispatch(cx: &mut TestAppContext, opened: &Opened, action: Action) {
    opened
        .state
        .update(cx, |state, cx| state.dispatch(action, cx));
    frame(cx, opened.window);
}

/// Answers the two listings the watch sent: the runs that await a decision
/// first, then the newest.
fn answer_both(
    cx: &mut TestAppContext,
    opened: &Opened,
    awaiting: Vec<ActionRun>,
    newest: Vec<ActionRun>,
) {
    opened.tools.answer_runs(Ok(awaiting));
    opened.tools.answer_runs(Ok(newest));
    frame(cx, opened.window);
}

fn list(filter: RunFilter) -> RunCall {
    RunCall::List(filter)
}

fn awaiting_filter() -> RunFilter {
    RunFilter {
        approved: Some(false),
        limit: Some(200),
        ..Default::default()
    }
}

fn newest_filter() -> RunFilter {
    RunFilter {
        limit: Some(200),
        ..Default::default()
    }
}

fn rail_label(cx: &mut TestAppContext, opened: &Opened) -> Option<String> {
    text(cx, opened.window, RAIL_CHANGES_ID)
}

#[gpui_kit::test]
fn the_runs_are_read_once_connected_and_changes_lists_them(cx: &mut TestAppContext) {
    let opened = open_with(cx, ShellOptions::default());
    assert_eq!(
        *opened.tools.run_calls.borrow(),
        [list(awaiting_filter()), list(newest_filter())]
    );
    click(cx, opened.window, RAIL_CHANGES_ID);
    assert!(opened.shell.read_with(cx, |shell, _| shell.changes_shown()));
    assert_eq!(
        text(cx, opened.window, CHANGES_TITLE_ID).as_deref(),
        Some("Changes")
    );
    assert_eq!(
        text(cx, opened.window, CHANGES_OF_ID).as_deref(),
        Some("Runs of plugin actions, carried out by the daemon on this computer.")
    );
    assert_eq!(
        text(cx, opened.window, CHANGES_NOTE_ID).as_deref(),
        Some(LOADING_TEXT)
    );
    opened.tools.answer_runs(Ok(vec![proposed(1, "i-1")]));
    opened.tools.answer_runs(Ok(vec![
        at(done(running(approved(proposed(2, "i-2"))), None), 5),
        proposed(1, "i-1"),
    ]));
    frame(cx, opened.window);
    assert!(!drawn(cx, opened.window, CHANGES_NOTE_ID));
    assert_eq!(
        text(cx, opened.window, changes_row_id(run_id(1))).as_deref(),
        Some("Awaiting your approval: Comment on Issue i-1, github, 3h")
    );
    assert_eq!(
        text(cx, opened.window, changes_open_id(run_id(1))).as_deref(),
        Some("Review…")
    );
    assert_eq!(
        text(cx, opened.window, changes_open_id(run_id(2))).as_deref(),
        Some("Details…")
    );
    // Listing sends no command.
    assert!(opened.tools.sent().is_empty());
}

#[gpui_kit::test]
fn the_changes_button_shown_paints_the_selected_tile(cx: &mut TestAppContext) {
    let opened = open_with(cx, ShellOptions::default());
    let tile = applied_selected_tile(cx, &opened.shell);
    assert_ne!(
        painted_at_centre_of(cx, opened.window, RAIL_CHANGES_ID),
        tile
    );
    click(cx, opened.window, RAIL_CHANGES_ID);
    assert!(opened.shell.read_with(cx, |shell, _| shell.changes_shown()));
    assert_eq!(
        painted_at_centre_of(cx, opened.window, RAIL_CHANGES_ID),
        tile
    );
}

#[gpui_kit::test]
fn the_rail_button_counts_what_awaits_once_the_runs_are_known(cx: &mut TestAppContext) {
    let opened = open_with(cx, ShellOptions::default());
    // A run the model holds before any listing was read: the runs are not
    // known, so there is no dot.
    dispatch(
        cx,
        &opened,
        Action::ActionRunsUpserted(vec![proposed(5, "i-5")]),
    );
    assert_eq!(rail_label(cx, &opened).as_deref(), Some("Changes"));
    answer_both(
        cx,
        &opened,
        vec![proposed(1, "i-1"), proposed(2, "i-2")],
        vec![proposed(1, "i-1"), proposed(2, "i-2")],
    );
    assert_eq!(
        rail_label(cx, &opened).as_deref(),
        Some("Changes (3 awaiting your approval)")
    );
    dispatch(cx, &opened, event(1, approved(proposed(1, "i-1"))));
    assert_eq!(
        rail_label(cx, &opened).as_deref(),
        Some("Changes (2 awaiting your approval)")
    );
    dispatch(cx, &opened, event(2, cancelled(proposed(2, "i-2"), None)));
    dispatch(cx, &opened, event(5, cancelled(proposed(5, "i-5"), None)));
    assert_eq!(rail_label(cx, &opened).as_deref(), Some("Changes"));
    // Runs that cannot be read leave no dot either, whatever was held.
    dispatch(
        cx,
        &opened,
        Action::ActionRunsUpserted(vec![proposed(6, "i-6")]),
    );
    assert_eq!(
        rail_label(cx, &opened).as_deref(),
        Some("Changes (1 awaiting your approval)")
    );
    dispatch(cx, &opened, Action::ActionRunsUnknown);
    assert_eq!(rail_label(cx, &opened).as_deref(), Some("Changes"));
}

#[gpui_kit::test]
fn a_failed_read_says_why_and_try_again_reads_again(cx: &mut TestAppContext) {
    let opened = open_with(cx, ShellOptions::default());
    opened.tools.answer_runs(Err(FakeTools::api_error(
        500,
        "internal",
        "the store failed",
    )));
    opened.tools.answer_runs(Ok(Vec::new()));
    click(cx, opened.window, RAIL_CHANGES_ID);
    assert!(text(cx, opened.window, CHANGES_NOTE_ID)
        .is_some_and(|note| note.starts_with(RUNS_UNREAD_TEXT)));
    assert_eq!(
        text(cx, opened.window, CHANGES_NOTE_ID).as_deref(),
        Some("The runs could not be read: the store failed")
    );
    // Unread runs are never "no runs".
    assert!(!drawn(cx, opened.window, CHANGES_OLDER_ID));
    click(cx, opened.window, CHANGES_TRY_AGAIN_ID);
    assert_eq!(opened.tools.run_calls.borrow().len(), 4);
    assert_eq!(
        text(cx, opened.window, CHANGES_NOTE_ID).as_deref(),
        Some(LOADING_TEXT)
    );
    answer_both(cx, &opened, Vec::new(), Vec::new());
    assert_eq!(
        text(cx, opened.window, CHANGES_NOTE_ID).as_deref(),
        Some(NO_RUNS_TEXT)
    );
}

#[gpui_kit::test]
fn a_read_that_gets_no_answer_says_so(cx: &mut TestAppContext) {
    let opened = open_with(cx, ShellOptions::default());
    click(cx, opened.window, RAIL_CHANGES_ID);
    cx.executor().advance_clock(TIMEOUT);
    frame(cx, opened.window);
    assert_eq!(
        text(cx, opened.window, CHANGES_NOTE_ID),
        Some(format!(
            "{RUNS_UNREAD_TEXT}{}",
            smithagents_app::view_models::DAEMON_SILENT_TEXT
        ))
    );
    assert!(drawn(cx, opened.window, CHANGES_TRY_AGAIN_ID));
}

#[gpui_kit::test]
fn show_older_reads_the_page_after_the_last_listed_until_one_is_empty(cx: &mut TestAppContext) {
    let opened = open_with(cx, ShellOptions::default());
    click(cx, opened.window, RAIL_CHANGES_ID);
    // Newest: runs 2 and 1; awaiting: run 9, proposed ten hours before.
    answer_both(
        cx,
        &opened,
        vec![at(proposed(9, "i-9"), -600)],
        vec![at(proposed(2, "i-2"), 5), proposed(1, "i-1")],
    );
    assert!(drawn(cx, opened.window, CHANGES_OLDER_ID));
    click(cx, opened.window, CHANGES_OLDER_ID);
    assert_eq!(
        opened.tools.run_calls.borrow().last(),
        Some(&list(RunFilter {
            before: Some(run_id(1)),
            limit: Some(50),
            ..Default::default()
        }))
    );
    // One page at a time: a second press while it is read sends nothing.
    click(cx, opened.window, CHANGES_OLDER_ID);
    assert_eq!(opened.tools.run_calls.borrow().len(), 3);
    opened
        .tools
        .answer_runs(Ok(vec![at(proposed(3, "i-3"), -60)]));
    frame(cx, opened.window);
    assert!(drawn(cx, opened.window, changes_row_id(run_id(3))));
    // The next page is read before the last run of this one.
    click(cx, opened.window, CHANGES_OLDER_ID);
    assert_eq!(
        opened.tools.run_calls.borrow().last(),
        Some(&list(RunFilter {
            before: Some(run_id(3)),
            limit: Some(50),
            ..Default::default()
        }))
    );
    opened.tools.answer_runs(Ok(Vec::new()));
    frame(cx, opened.window);
    assert!(!drawn(cx, opened.window, CHANGES_OLDER_ID));
}

#[gpui_kit::test]
fn an_older_page_asked_before_the_connection_dropped_is_not_applied_and_show_older_works_again(
    cx: &mut TestAppContext,
) {
    let opened = open_with(cx, ShellOptions::default());
    click(cx, opened.window, RAIL_CHANGES_ID);
    answer_both(
        cx,
        &opened,
        Vec::new(),
        vec![at(proposed(2, "i-2"), 5), proposed(1, "i-1")],
    );
    click(cx, opened.window, CHANGES_OLDER_ID);
    assert_eq!(opened.tools.run_calls.borrow().len(), 3);
    assert_eq!(opened.tools.runs_awaited(), 1);

    // The connection drops with the page in flight: every read is given up.
    dispatch(
        cx,
        &opened,
        Action::ConnectionChanged(Connection::Reconnecting),
    );
    assert_eq!(opened.tools.runs_awaited(), 0);
    // What the model holds stays, and Show older is offered again.
    assert!(drawn(cx, opened.window, changes_row_id(run_id(1))));
    dispatch(
        cx,
        &opened,
        Action::ConnectionChanged(Connection::Connected),
    );
    assert_eq!(opened.tools.run_calls.borrow().len(), 5);
    assert_eq!(opened.tools.runs_awaited(), 2);

    // The page that was in flight is answered late, to nobody: it is the
    // oldest call still queued. The model never holds its run.
    opened
        .tools
        .answer_runs(Ok(vec![at(proposed(7, "i-7"), -90)]));
    answer_both(
        cx,
        &opened,
        Vec::new(),
        vec![at(proposed(2, "i-2"), 5), proposed(1, "i-1")],
    );
    assert!(!drawn(cx, opened.window, changes_row_id(run_id(7))));
    click(cx, opened.window, CHANGES_OLDER_ID);
    assert_eq!(
        opened.tools.run_calls.borrow().last(),
        Some(&list(RunFilter {
            before: Some(run_id(1)),
            limit: Some(50),
            ..Default::default()
        }))
    );
    opened
        .tools
        .answer_runs(Ok(vec![at(proposed(8, "i-8"), -120)]));
    frame(cx, opened.window);
    assert!(drawn(cx, opened.window, changes_row_id(run_id(8))));
}

#[gpui_kit::test]
fn a_page_asked_before_a_listing_was_read_is_not_applied(cx: &mut TestAppContext) {
    let opened = open_with(cx, ShellOptions::default());
    click(cx, opened.window, RAIL_CHANGES_ID);
    answer_both(
        cx,
        &opened,
        Vec::new(),
        vec![at(proposed(2, "i-2"), 5), proposed(1, "i-1")],
    );
    click(cx, opened.window, CHANGES_OLDER_ID);
    assert_eq!(opened.tools.runs_awaited(), 1);
    // A listing the model is given while the page is in flight (the connection
    // did not drop) changes what the page was asked after.
    dispatch(
        cx,
        &opened,
        Action::ActionRunsLoaded {
            newest: vec![at(proposed(3, "i-3"), 9), proposed(1, "i-1")],
            awaiting: Vec::new(),
        },
    );
    opened
        .tools
        .answer_runs(Ok(vec![at(proposed(7, "i-7"), -90)]));
    frame(cx, opened.window);
    // The old answer is dropped, and Show older may ask again, after the
    // last run of the listing the model holds now.
    assert!(!drawn(cx, opened.window, changes_row_id(run_id(7))));
    assert!(drawn(cx, opened.window, changes_row_id(run_id(3))));
    assert!(drawn(cx, opened.window, CHANGES_OLDER_ID));
    click(cx, opened.window, CHANGES_OLDER_ID);
    assert_eq!(opened.tools.run_calls.borrow().len(), 4);
}

#[gpui_kit::test]
fn closing_changes_gives_the_focus_back_to_where_it_was_before_the_pane(cx: &mut TestAppContext) {
    let opened = open_with(cx, ShellOptions::default());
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
    // The focus is somewhere in the window (the first place Tab reaches).
    press(cx, opened.window, "tab");
    let before = with_window(cx, opened.window, |window, cx| window.focused(cx));
    assert!(before.is_some());
    let shell = opened.shell.clone();
    let act = |cx: &mut TestAppContext,
               f: fn(&mut Shell, &mut gpui_kit::Window, &mut gpui_kit::App)| {
        let shell = shell.clone();
        cx.update_window(opened.window.into(), |_, window, cx| {
            shell.update(cx, |shell, cx| f(shell, window, cx))
        })
        .unwrap();
        frame(cx, opened.window);
    };
    // The tool's pane takes the focus; Changes then takes the pane from the
    // tool's view, which holds it, and must not remember that view as the
    // place to return to.
    act(cx, |shell, window, cx| {
        shell.select_tool("github:issues", window, cx)
    });
    assert!(drawn(cx, opened.window, TOOL_TABLE_ID));
    act(cx, |shell, window, cx| shell.select_changes(window, cx));
    assert!(drawn(cx, opened.window, CHANGES_VIEW_ID));
    act(cx, |shell, window, cx| shell.select_changes(window, cx));
    assert!(!drawn(cx, opened.window, CHANGES_VIEW_ID));
    let after = with_window(cx, opened.window, |window, cx| window.focused(cx));
    assert_eq!(after, before);
}

#[gpui_kit::test]
fn a_row_opens_its_runs_sheet_and_review_all_its_batch(cx: &mut TestAppContext) {
    let opened = open_with(cx, ShellOptions::default());
    click(cx, opened.window, RAIL_CHANGES_ID);
    let batch = vec![
        in_batch(proposed(1, "i-1"), 7),
        in_batch(proposed(2, "i-2"), 7),
    ];
    answer_both(cx, &opened, batch.clone(), batch);
    // Review all is offered on each run of the batch.
    assert_eq!(
        text(cx, opened.window, changes_review_all_id(run_id(1))).as_deref(),
        Some("Review all 2…")
    );
    // A row is tall, as the pane is low: the second run's row is scrolled to.
    scroll_changes_to_a_row(cx, opened.window);
    frame(cx, opened.window);
    click(cx, opened.window, changes_open_id(run_id(1)));
    assert_eq!(
        text(cx, opened.window, RUN_SHEET_TITLE_ID).as_deref(),
        Some("Comment: Issue i-1")
    );
    press(cx, opened.window, "escape");
    click(cx, opened.window, changes_review_all_id(run_id(1)));
    assert_eq!(
        text(cx, opened.window, RUN_SHEET_TITLE_ID).as_deref(),
        Some("Comment: 2 runs")
    );
    press(cx, opened.window, "escape");
    // Opening a sheet, and closing it, sent nothing.
    assert!(opened.tools.sent().is_empty());
}

#[gpui_kit::test]
fn changes_takes_the_bottom_pane_and_gives_the_tool_back(cx: &mut TestAppContext) {
    let opened = open_with(cx, ShellOptions::default());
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
    click(cx, opened.window, RAIL_CHANGES_ID);
    assert!(drawn(cx, opened.window, CHANGES_VIEW_ID));
    assert!(!drawn(cx, opened.window, TOOL_TABLE_ID));
    assert!(opened
        .shell
        .read_with(cx, |shell, cx| shell.shown_tools(cx).is_empty()));
    click(cx, opened.window, tool_button_id("github:issues"));
    assert!(!drawn(cx, opened.window, CHANGES_VIEW_ID));
    // The tool is shown again: its table is drawn and the pane is open.
    assert!(drawn(cx, opened.window, TOOL_TABLE_ID));
    assert!(opened
        .shell
        .read_with(cx, |shell, cx| shell.bottom_pane_shown(cx)));
    assert_eq!(
        opened
            .shell
            .read_with(cx, |shell, cx| shell.shown_tools(cx)),
        ["github:issues"]
    );
    // Pressing the rail's button again closes Changes, and the pane.
    click(cx, opened.window, RAIL_CHANGES_ID);
    assert!(drawn(cx, opened.window, CHANGES_VIEW_ID));
    click(cx, opened.window, RAIL_CHANGES_ID);
    assert!(!drawn(cx, opened.window, CHANGES_VIEW_ID));
    assert!(!opened
        .shell
        .read_with(cx, |shell, cx| shell.bottom_pane_shown(cx)));
    click(cx, opened.window, RAIL_CHANGES_ID);
    click(cx, opened.window, CHANGES_CLOSE_ID);
    assert!(!opened
        .shell
        .read_with(cx, |shell, cx| shell.bottom_pane_shown(cx)));
    assert!(!opened.shell.read_with(cx, |shell, _| shell.changes_shown()));
    // Nothing was saved for Changes: the bottom pane's tool is still the plugin's.
    assert_eq!(
        opened
            .state
            .read_with(cx, |state, _| state.bottom_tool().map(str::to_owned))
            .as_deref(),
        Some("github:issues")
    );
}

#[gpui_kit::test]
fn a_reconnect_reads_the_runs_again_and_an_offline_shell_asks_nothing(cx: &mut TestAppContext) {
    let opened = open_with(cx, ShellOptions::default());
    dispatch(
        cx,
        &opened,
        Action::ConnectionChanged(Connection::Reconnecting),
    );
    assert_eq!(opened.tools.runs_awaited(), 0);
    dispatch(
        cx,
        &opened,
        Action::ConnectionChanged(Connection::Connected),
    );
    assert_eq!(opened.tools.run_calls.borrow().len(), 4);
    // Changes, while the reconnect is read, says it loads; when the
    // connection is down and nothing is known it says it is not connected.
    click(cx, opened.window, RAIL_CHANGES_ID);
    assert_eq!(
        text(cx, opened.window, CHANGES_NOTE_ID).as_deref(),
        Some(LOADING_TEXT)
    );
    dispatch(
        cx,
        &opened,
        Action::ConnectionChanged(Connection::Reconnecting),
    );
    assert_eq!(
        text(cx, opened.window, CHANGES_NOTE_ID).as_deref(),
        Some(NOT_CONNECTED_TEXT)
    );

    // A shell with no tool commands and no link asks nothing, and says so.
    let mut model = ShellModel::new();
    model.apply(Action::ConnectionChanged(Connection::Connected));
    let (window, shell) = open_shell_options(
        cx,
        ShellOptions {
            model,
            clock: Some(fixed_clock()),
            ..Default::default()
        },
        (1200., 800.),
    );
    frame(cx, window);
    click(cx, window, RAIL_CHANGES_ID);
    assert!(shell.read_with(cx, |shell, _| shell.changes_shown()));
    assert_eq!(
        text(cx, window, CHANGES_NOTE_ID).as_deref(),
        Some(NOT_CONNECTED_TEXT)
    );
}
