//! Headless checks of a plugin tool's table: its first page and its cells,
//! a sort the daemon applies, the next page as it is scrolled, a refresh
//! when the records may have changed, a row that expands to its children,
//! what it says when it is empty, failed or full, and what becomes of a read
//! whose answer never comes or comes after its view is gone.
//!
//! Every shell here is offline, its tool commands a [`FakeTools`] and its
//! clock fixed at [`NOW`]; the GitHub plugin's records were changed at
//! `ITEM_TIME`, three hours before.
//!
//! Kit names are imported one by one: with `test-support` on, a glob import
//! would bring in GPUI's `test` attribute and shadow the built-in `#[test]`.

mod common;

use std::rc::Rc;
use std::time::Duration;

use chrono::{DateTime, Utc};
use common::tools::{
    github_status, item, page, right_tool_status, with_state, FakeTools, ToolCall,
};
use common::ui::open_shell_options;
use gpui_kit::base::Root;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{px, AppContext as _, ElementId, Entity, TestAppContext, WindowHandle};
use serde_json::json;
use smithagents_app::link::LinkError;
use smithagents_app::model::{Action, Connection};
use smithagents_app::shell::{Shell, ShellOptions};
use smithagents_app::shell_state::ShellState;
use smithagents_app::table_vm::{cell, columns, Cell};
use smithagents_app::tools_vm::{plugin_state_text, tool_button_id};
use smithagents_app::views::tool_table::{
    disclosure_id, TOOL_NOTE_ID, TOOL_TABLE_ID, TOOL_TRY_AGAIN_ID,
};
use smithagents_app::views::tool_view::{ToolView, TOOL_STATE_ID};
use smithagents_client::PluginItemsParams;
use smithagents_core::event::{Event, EventKind};
use smithagents_core::plugin::{PluginState, PluginStatus, ResourceItem};

/// The fixed clock of every shell here.
const NOW: &str = "2026-11-29T12:00:00Z";

fn at(text: &str) -> DateTime<Utc> {
    text.parse().unwrap()
}

/// Lets the shell's tasks run, then draws a frame and lets what it started
/// run too (the table asks for its next page from a task of its own).
fn frame(cx: &mut TestAppContext, window: WindowHandle<Root>) {
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| window.render_frame(cx))
        .unwrap();
    cx.run_until_parked();
}

/// Runs `f` on the window after a fresh frame.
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

/// What the element `id` is named on a fresh frame, if it is drawn.
fn label_of(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    id: impl Into<ElementId>,
) -> Option<String> {
    let id = id.into();
    with_window(cx, window, |window, _| {
        window
            .try_find(id)
            .and_then(|element| element.label().map(str::to_owned))
    })
}

fn drawn(cx: &mut TestAppContext, window: WindowHandle<Root>, id: impl Into<ElementId>) -> bool {
    let id = id.into();
    with_window(cx, window, |window, _| window.try_find(id).is_some())
}

/// An offline shell in a 1200x800 window, connected, its tool commands
/// [`Opened::tools`].
struct Opened {
    window: WindowHandle<Root>,
    shell: Entity<Shell>,
    state: Entity<ShellState>,
    tools: Rc<FakeTools>,
}

fn open_with(cx: &mut TestAppContext, mut options: ShellOptions) -> Opened {
    let tools = Rc::new(FakeTools::default());
    options.tool_commands = Some(tools.clone());
    options.clock = Some(Rc::new(|| DateTime::parse_from_rfc3339(NOW).unwrap()));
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

fn open(cx: &mut TestAppContext) -> Opened {
    open_with(cx, ShellOptions::default())
}

fn dispatch(cx: &mut TestAppContext, opened: &Opened, action: Action) {
    opened
        .state
        .update(cx, |state, cx| state.dispatch(action, cx));
    frame(cx, opened.window);
}

/// The daemon lists `plugins` and their tools, in that order.
fn load(cx: &mut TestAppContext, opened: &Opened, plugins: Vec<PluginStatus>) {
    let tools = plugins.iter().flat_map(|p| p.tools.clone()).collect();
    dispatch(cx, opened, Action::PluginsLoaded { plugins, tools });
}

fn event(cx: &mut TestAppContext, opened: &Opened, seq: u64, kind: EventKind) {
    let at = at("2026-11-29T11:00:00Z");
    dispatch(cx, opened, Action::Event(Event { seq, at, kind }));
}

/// The view the shell keeps for the tool `id`, if one is alive.
fn tool_view(cx: &mut TestAppContext, opened: &Opened, id: &str) -> Option<Entity<ToolView>> {
    opened
        .shell
        .read_with(cx, |shell, cx| shell.tool_view(id, cx))
}

/// Clicks the tool `id` on the rail; its view.
fn open_tool(cx: &mut TestAppContext, opened: &Opened, id: &str) -> Entity<ToolView> {
    click(cx, opened.window, tool_button_id(id));
    tool_view(cx, opened, id).expect("the tool's view is alive")
}

/// A shell with the GitHub plugin loaded and the tool `id` open.
fn github_tool(cx: &mut TestAppContext, id: &str) -> (Opened, Entity<ToolView>) {
    let opened = open(cx);
    load(cx, &opened, vec![github_status()]);
    let view = open_tool(cx, &opened, id);
    (opened, view)
}

/// The table's headers and the text of each of its rows.
fn dump(cx: &mut TestAppContext, view: &Entity<ToolView>) -> (Vec<String>, Vec<Vec<String>>) {
    view.read_with(cx, |view, cx| view.table().read(cx).dump(cx))
}

fn scroll_to_row(cx: &mut TestAppContext, opened: &Opened, view: &Entity<ToolView>, row: usize) {
    let table = view.read_with(cx, |view, _| view.table().clone());
    table.update(cx, |table, cx| table.scroll_to_row(row, cx));
    frame(cx, opened.window);
}

fn selected_row(cx: &mut TestAppContext, view: &Entity<ToolView>) -> Option<usize> {
    view.read_with(cx, |view, cx| view.table().read(cx).selected_row())
}

/// An issue of `octo/alpha`, open, by `octo`.
fn issue(n: u64, title: &str, labels: &[&str], comments: u64) -> ResourceItem {
    item(
        &format!("github.com/octo/alpha#{n}"),
        title,
        json!({
            "repository": "github.com/octo/alpha",
            "reference": format!("#{n}"),
            "status": "open",
            "author": "octo",
            "labels": labels,
            "comments": comments,
        }),
    )
}

fn issue7() -> ResourceItem {
    issue(7, "Crash on save", &["bug", "ui"], 1234)
}

fn issue8() -> ResourceItem {
    issue(8, "Slow start", &[], 2)
}

/// Issues `#from` to `#to - 1`.
fn issues(from: u64, to: u64) -> Vec<ResourceItem> {
    (from..to)
        .map(|n| issue(n, &format!("Issue {n}"), &[], n))
        .collect()
}

fn repository(name: &str) -> ResourceItem {
    item(
        &format!("github.com/octo/{name}"),
        &format!("octo/{name}"),
        json!({"repository": format!("octo/{name}"), "default_branch": "main", "stars": 5}),
    )
}

/// The first page of the issues view, as the daemon is asked for it.
fn issues_first_page() -> PluginItemsParams {
    PluginItemsParams {
        limit: Some(100),
        sort: Some("updated_at:desc".into()),
        filter: Some(json!({"status": ["open"]})),
        ..Default::default()
    }
}

#[gpui_kit::test]
fn a_tool_lists_its_first_page_with_its_cells(cx: &mut TestAppContext) {
    let (opened, view) = github_tool(cx, "github:issues");
    let tools = &opened.tools;
    assert_eq!(
        tools.items_params(),
        [("issue".to_owned(), issues_first_page())]
    );
    assert_eq!(
        tools.calls.borrow()[0],
        ToolCall::Items {
            plugin: "github".into(),
            resource: "issue".into(),
            params: issues_first_page(),
        }
    );
    assert_eq!(
        label_of(cx, opened.window, TOOL_NOTE_ID).as_deref(),
        Some("Loading…")
    );

    tools.answer_items(Ok(page(vec![issue7(), issue8()], None)));
    frame(cx, opened.window);
    let (headers, rows) = dump(cx, &view);
    assert_eq!(
        headers,
        [
            "Reference",
            "Title",
            "Status",
            "Author",
            "Labels",
            "Comments",
            "Updated"
        ]
    );
    assert_eq!(
        rows[0],
        [
            "#7",
            "Crash on save",
            "Open",
            "octo",
            "bug, ui",
            "1,234",
            "3h"
        ]
    );
    assert_eq!(rows[1], ["#8", "Slow start", "Open", "octo", "", "2", "3h"]);
    assert_eq!(rows.len(), 2);
    // The cells are drawn and read as the model writes them; nothing is
    // said under the table.
    assert_eq!(
        label_of(cx, opened.window, "table-cell-0:4").as_deref(),
        Some("bug, ui")
    );
    assert_eq!(label_of(cx, opened.window, TOOL_NOTE_ID), None);
    assert_eq!(tools.items_params().len(), 1, "one page answers it all");
}

#[gpui_kit::test]
fn clicking_a_sortable_header_sorts_in_the_daemon(cx: &mut TestAppContext) {
    let (opened, view) = github_tool(cx, "github:issues");
    let (window, tools) = (opened.window, &opened.tools);
    tools.answer_items(Ok(page(vec![issue7(), issue8()], Some("t1"))));
    scroll_to_row(cx, &opened, &view, 1);
    // The end is in view: the table reads on after "t1", and that page is
    // left waiting.
    let asked = tools.items_params();
    assert_eq!(asked.len(), 2);
    assert_eq!(
        asked[1].1,
        PluginItemsParams {
            after: Some("t1".into()),
            ..issues_first_page()
        }
    );

    // Status is not sortable; Comments is. The kit's header cycles a
    // column from unsorted to descending, then ascending, then back to the
    // view's own sort.
    assert!(!drawn(cx, window, ("icon-sort", 2usize)));
    click(cx, window, ("icon-sort", 5usize));
    click(cx, window, ("icon-sort", 5usize));
    let asked = tools.items_params();
    assert_eq!(asked.len(), 4);
    assert_eq!(
        asked[2].1,
        PluginItemsParams {
            sort: Some("comments:desc".into()),
            ..issues_first_page()
        }
    );
    assert_eq!(
        asked[3].1,
        PluginItemsParams {
            sort: Some("comments:asc".into()),
            ..issues_first_page()
        }
    );

    // The pages of the older queries come late: dropped, never mixed in.
    tools.answer_items(Ok(page(vec![issue(9, "Late page", &[], 0)], Some("t2"))));
    tools.answer_items(Ok(page(vec![issue7()], None)));
    tools.answer_items(Ok(page(vec![issue8(), issue7()], None)));
    frame(cx, window);
    let (_, rows) = dump(cx, &view);
    let titles: Vec<&str> = rows.iter().map(|row| row[1].as_str()).collect();
    assert_eq!(titles, ["Slow start", "Crash on save"]);
    assert_eq!(
        tools.items_params().len(),
        4,
        "no token of an older query is sent with the new one"
    );

    // A third click goes back to the view's sort, and its column shows it
    // again: the next click on Updated sorts it the other way.
    click(cx, window, ("icon-sort", 5usize));
    assert_eq!(tools.items_params()[4].1, issues_first_page());
    tools.answer_items(Ok(page(vec![issue7()], None)));
    frame(cx, window);
    let table = view.read_with(cx, |view, _| view.table().clone());
    table.update(cx, |table, cx| table.scroll_to_col(6, cx));
    frame(cx, window);
    click(cx, window, ("icon-sort", 6usize));
    assert_eq!(
        tools.items_params()[5].1,
        PluginItemsParams {
            sort: Some("updated_at:asc".into()),
            ..issues_first_page()
        }
    );
}

#[gpui_kit::test]
fn scrolling_to_the_end_reads_the_next_page(cx: &mut TestAppContext) {
    let (opened, view) = github_tool(cx, "github:issues");
    let tools = &opened.tools;
    tools.answer_items(Ok(page(issues(0, 100), Some("t1"))));
    frame(cx, opened.window);
    assert_eq!(tools.items_params().len(), 1, "the end is not in view");
    // Only the rows in view are drawn: the kit asks for their cells alone.
    with_window(cx, opened.window, |window, _| {
        assert!(window.try_find("table-cell-0:1").is_some());
        assert!(window.try_find("table-cell-99:1").is_none());
    });

    scroll_to_row(cx, &opened, &view, 99);
    let asked = tools.items_params();
    assert_eq!(asked.len(), 2);
    assert_eq!(
        asked[1].1,
        PluginItemsParams {
            after: Some("t1".into()),
            ..issues_first_page()
        }
    );
    tools.answer_items(Ok(page(issues(100, 130), None)));
    frame(cx, opened.window);
    assert_eq!(dump(cx, &view).1.len(), 130);
    scroll_to_row(cx, &opened, &view, 129);
    assert_eq!(tools.items_params().len(), 2, "the listing has ended");
}

#[gpui_kit::test]
fn a_cascade_refreshes_the_open_table(cx: &mut TestAppContext) {
    let (opened, view) = github_tool(cx, "github:issues");
    let tools = &opened.tools;
    tools.answer_items(Ok(page(vec![issue7()], None)));
    frame(cx, opened.window);

    // The issues' count changed, and no resource_synced names them.
    let mut status = github_status();
    status.resources[2].item_count = 13;
    event(cx, &opened, 2, EventKind::PluginUpdated(status.for_event()));
    let asked = tools.items_params();
    assert_eq!(asked.len(), 2);
    assert_eq!(asked[1], ("issue".to_owned(), issues_first_page()));
    // The refresh keeps the old rows until it has read them again.
    assert_eq!(dump(cx, &view).1.len(), 1);
    tools.answer_items(Ok(page(vec![issue8(), issue7()], None)));
    frame(cx, opened.window);
    assert_eq!(dump(cx, &view).1.len(), 2);

    // A sync of another resource moves nothing here.
    let synced = |resource: &str, deleted| EventKind::ResourceSynced {
        plugin_id: "github".into(),
        resource: resource.into(),
        upserted: 0,
        deleted,
        at: at("2026-11-29T11:30:00Z"),
    };
    event(cx, &opened, 3, synced("branch", 1));
    assert_eq!(tools.items_params().len(), 2);
    // A repository removed takes its issues with it, in no event of theirs.
    event(cx, &opened, 4, synced("repository", 1));
    let asked = tools.items_params();
    assert_eq!(asked.len(), 3);
    assert_eq!(asked[2], ("issue".to_owned(), issues_first_page()));
}

#[gpui_kit::test]
fn a_repositorys_row_expands_to_its_branches(cx: &mut TestAppContext) {
    let (opened, view) = github_tool(cx, "github:repos");
    let (window, tools) = (opened.window, &opened.tools);
    tools.answer_items(Ok(page(vec![repository("alpha")], None)));
    frame(cx, window);
    assert_eq!(
        dump(cx, &view),
        (
            vec!["Title".into(), "Default branch".into(), "Stars".into()],
            vec![vec!["octo/alpha".into(), "main".into(), "5".into()]]
        )
    );
    with_window(cx, window, |window, _| {
        let disclosure = window.find(disclosure_id(0));
        assert_eq!(disclosure.label(), Some("Branches"));
        assert_eq!(disclosure.expanded(), Some(false));
    });

    click(cx, window, disclosure_id(0));
    let asked = tools.items_params();
    assert_eq!(asked.len(), 2);
    assert_eq!(
        asked[1],
        (
            "branch".to_owned(),
            PluginItemsParams {
                limit: Some(200),
                sort: Some("updated_at:desc".into()),
                parent: Some("github.com/octo/alpha".into()),
                ..Default::default()
            }
        )
    );
    assert_eq!(selected_row(cx, &view), None, "the click does not select");
    assert_eq!(dump(cx, &view).1[1], ["Loading…", "", ""]);

    let main = item(
        "github.com/octo/alpha@main",
        "main",
        json!({"repository": "github.com/octo/alpha", "protected": true, "commit": "abc1234"}),
    );
    tools.answer_items(Ok(page(vec![main], None)));
    frame(cx, window);
    let (_, rows) = dump(cx, &view);
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[1], ["main", "Protected: Yes", "Commit: abc1234"]);
    assert_eq!(
        with_window(cx, window, |window, _| window
            .find(disclosure_id(0))
            .expanded()),
        Some(true)
    );

    click(cx, window, disclosure_id(0));
    assert_eq!(dump(cx, &view).1.len(), 1, "collapsed again");
    assert_eq!(tools.items_params().len(), 2);
}

#[gpui_kit::test]
fn the_twenty_first_expansion_collapses_the_oldest_in_the_view(cx: &mut TestAppContext) {
    let (opened, view) = github_tool(cx, "github:repos");
    let (window, tools) = (opened.window, &opened.tools);
    let names: Vec<String> = (0..21).map(|n| format!("repo{n:02}")).collect();
    tools.answer_items(Ok(page(
        names.iter().map(|name| repository(name)).collect(),
        None,
    )));
    frame(cx, window);
    // Each expanded row is followed by its "Loading…" while its branches
    // are read, so record `n` is row `2n` until the oldest collapses.
    for n in 0..21 {
        scroll_to_row(cx, &opened, &view, 2 * n);
        click(cx, window, disclosure_id(n));
    }
    assert_eq!(tools.items_params().len(), 22);

    let (_, rows) = dump(cx, &view);
    assert_eq!(rows.len(), 21 + 20, "twenty rows are expanded");
    assert_eq!(rows[0][0], "octo/repo00");
    assert_eq!(rows[1][0], "octo/repo01", "the oldest collapsed");
    scroll_to_row(cx, &opened, &view, 0);
    assert_eq!(
        with_window(cx, window, |window, _| window
            .find(disclosure_id(0))
            .expanded()),
        Some(false)
    );
    // The branches of the collapsed row come late and are not drawn.
    tools.answer_items(Ok(page(
        vec![item("github.com/octo/repo00@main", "main", json!({}))],
        None,
    )));
    frame(cx, window);
    assert_eq!(dump(cx, &view).1.len(), 41);
}

#[gpui_kit::test]
fn an_empty_or_failed_table_says_so_and_tries_again(cx: &mut TestAppContext) {
    let (opened, view) = github_tool(cx, "github:issues");
    let (window, tools) = (opened.window, &opened.tools);
    tools.answer_items(Err(LinkError::NotConnected));
    frame(cx, window);
    assert_eq!(
        label_of(cx, window, TOOL_NOTE_ID).as_deref(),
        Some("Could not load the records: Not connected to the daemon")
    );
    assert_eq!(
        label_of(cx, window, TOOL_TRY_AGAIN_ID).as_deref(),
        Some("Try again")
    );

    click(cx, window, TOOL_TRY_AGAIN_ID);
    let asked = tools.items_params();
    assert_eq!(asked.len(), 2);
    assert_eq!(asked[1], ("issue".to_owned(), issues_first_page()));
    assert_eq!(
        label_of(cx, window, TOOL_NOTE_ID).as_deref(),
        Some("Loading…")
    );
    assert!(!drawn(cx, window, TOOL_TRY_AGAIN_ID));

    tools.answer_items(Ok(page(vec![], None)));
    frame(cx, window);
    assert_eq!(
        label_of(cx, window, TOOL_NOTE_ID).as_deref(),
        Some("No records match these filters.")
    );
    assert!(!drawn(cx, window, TOOL_TRY_AGAIN_ID));
    assert!(dump(cx, &view).1.is_empty());
}

#[gpui_kit::test]
fn a_failed_refresh_keeps_its_rows_and_offers_to_try_again_under_them(cx: &mut TestAppContext) {
    let (opened, view) = github_tool(cx, "github:issues");
    let (window, tools) = (opened.window, &opened.tools);
    tools.answer_items(Ok(page(vec![issue7()], None)));
    frame(cx, window);
    load(cx, &opened, vec![github_status()]);
    assert_eq!(tools.items_params().len(), 2, "a load reads again");
    tools.answer_items(Err(FakeTools::api_error(
        500,
        "internal",
        "the store failed",
    )));
    frame(cx, window);

    assert_eq!(dump(cx, &view).1.len(), 1, "the rows are kept");
    let (note, again, table) = with_window(cx, window, |window, _| {
        (
            window.find(TOOL_NOTE_ID),
            window.find(TOOL_TRY_AGAIN_ID),
            window.find(TOOL_TABLE_ID),
        )
    });
    assert_eq!(
        note.label(),
        Some("Could not load the records: the store failed")
    );
    assert!(note.bounds().top() >= table.bounds().bottom(), "under it");
    assert!(again.bounds().top() >= table.bounds().bottom());

    click(cx, window, TOOL_TRY_AGAIN_ID);
    let asked = tools.items_params();
    assert_eq!(asked.len(), 3);
    assert_eq!(asked[2], ("issue".to_owned(), issues_first_page()));
    assert_eq!(dump(cx, &view).1.len(), 1, "shown while it reads");
    tools.answer_items(Ok(page(vec![issue8(), issue7()], None)));
    frame(cx, window);
    assert_eq!(dump(cx, &view).1.len(), 2);
    assert!(!drawn(cx, window, TOOL_NOTE_ID));
    assert!(!drawn(cx, window, TOOL_TRY_AGAIN_ID));
}

#[gpui_kit::test]
fn a_full_table_says_so_under_it(cx: &mut TestAppContext) {
    let (opened, view) = github_tool(cx, "github:issues");
    let (window, tools) = (opened.window, &opened.tools);
    // A daemon that answers more than it was asked: the table holds 2,000.
    tools.answer_items(Ok(page(issues(0, 2_001), Some("t1"))));
    frame(cx, window);
    assert_eq!(dump(cx, &view).1.len(), 2_000);
    let (note, table) = with_window(cx, window, |window, _| {
        (window.find(TOOL_NOTE_ID), window.find(TOOL_TABLE_ID))
    });
    assert_eq!(
        note.label(),
        Some("Showing the first 2,000 records. Sort or filter to see the others.")
    );
    assert!(note.bounds().top() >= table.bounds().bottom());
    assert!(!drawn(cx, window, TOOL_TRY_AGAIN_ID));
    scroll_to_row(cx, &opened, &view, 1_999);
    assert_eq!(tools.items_params().len(), 1, "it reads no more");
}

#[gpui_kit::test]
fn a_read_cut_off_by_a_dropped_connection_fails_and_the_reconnect_reads_again(
    cx: &mut TestAppContext,
) {
    let (opened, view) = github_tool(cx, "github:issues");
    let (window, tools) = (opened.window, &opened.tools);
    dispatch(
        cx,
        &opened,
        Action::ConnectionChanged(Connection::Reconnecting),
    );
    assert_eq!(
        label_of(cx, window, TOOL_NOTE_ID).as_deref(),
        Some("Could not load the records: Not connected to the daemon"),
        "the read is given up at once"
    );
    // Its answer comes after all: it was answered once, and goes nowhere.
    tools.answer_items(Ok(page(vec![issue7()], None)));
    frame(cx, window);
    assert!(dump(cx, &view).1.is_empty());

    // The reconnect lists the plugins before it is connected; the table
    // reads again once it is.
    load(cx, &opened, vec![github_status()]);
    assert_eq!(tools.items_params().len(), 1);
    dispatch(
        cx,
        &opened,
        Action::ConnectionChanged(Connection::Connected),
    );
    let asked = tools.items_params();
    assert_eq!(asked.len(), 2);
    assert_eq!(asked[1], ("issue".to_owned(), issues_first_page()));
    tools.answer_items(Ok(page(vec![issue8()], None)));
    frame(cx, window);
    assert_eq!(dump(cx, &view).1[0][1], "Slow start");
    assert!(!drawn(cx, window, TOOL_NOTE_ID));
}

#[gpui_kit::test]
fn a_read_the_daemon_never_answers_fails_after_the_command_timeout(cx: &mut TestAppContext) {
    let opened = open_with(
        cx,
        ShellOptions {
            command_timeout: Some(Duration::from_secs(5)),
            ..Default::default()
        },
    );
    load(cx, &opened, vec![github_status()]);
    open_tool(cx, &opened, "github:issues");
    let window = opened.window;
    cx.executor().advance_clock(Duration::from_secs(5));
    frame(cx, window);
    assert_eq!(
        label_of(cx, window, TOOL_NOTE_ID).as_deref(),
        Some("Could not load the records: The daemon did not answer")
    );
    click(cx, window, TOOL_TRY_AGAIN_ID);
    assert_eq!(opened.tools.items_params().len(), 2);
}

#[gpui_kit::test]
fn views_of_tools_no_longer_listed_are_dropped_with_their_reads(cx: &mut TestAppContext) {
    let opened = open(cx);
    let (window, tools) = (opened.window, &opened.tools);
    load(cx, &opened, vec![github_status(), right_tool_status()]);
    let issues = open_tool(cx, &opened, "github:issues");
    let notes = open_tool(cx, &opened, "notes:recent");
    assert_eq!(tools.items_params().len(), 2);
    let weak = |cx: &mut TestAppContext, view: &Entity<ToolView>| {
        (
            view.downgrade(),
            view.read_with(cx, |view, _| view.table().downgrade()),
        )
    };
    let (issues_view, issues_table) = weak(cx, &issues);
    let (notes_view, notes_table) = weak(cx, &notes);
    drop((issues, notes));

    // The daemon lists no tool now: both views go, with their tables.
    load(cx, &opened, vec![]);
    assert!(tool_view(cx, &opened, "github:issues").is_none());
    assert!(tool_view(cx, &opened, "notes:recent").is_none());
    assert!(issues_view.upgrade().is_none() && issues_table.upgrade().is_none());
    assert!(notes_view.upgrade().is_none() && notes_table.upgrade().is_none());
    // Their reads' answers come late and go nowhere.
    tools.answer_items(Ok(page(vec![issue7()], None)));
    tools.answer_items(Ok(page(vec![], None)));
    frame(cx, window);

    // The tool comes back with another view: a new, empty table that reads
    // its first page again.
    let mut changed = github_status();
    changed.tools[1].view.columns.retain(|key| key != "author");
    load(cx, &opened, vec![changed.clone()]);
    let issues = tool_view(cx, &opened, "github:issues").expect("drawn again");
    assert_eq!(
        tools.items_params()[2],
        ("issue".to_owned(), issues_first_page())
    );
    assert!(dump(cx, &issues).1.is_empty());
    assert_eq!(
        label_of(cx, window, TOOL_NOTE_ID).as_deref(),
        Some("Loading…")
    );
    assert!(!dump(cx, &issues).0.contains(&"Author".to_owned()));

    // A load that changes nothing of the view keeps it; one that changes its
    // columns makes another.
    let (kept, _) = weak(cx, &issues);
    drop(issues);
    load(cx, &opened, vec![changed]);
    assert_eq!(
        tool_view(cx, &opened, "github:issues").map(|view| view.downgrade()),
        Some(kept.clone())
    );
    load(cx, &opened, vec![github_status()]);
    let rebuilt = tool_view(cx, &opened, "github:issues").expect("drawn again");
    assert!(kept.upgrade().is_none());
    assert!(dump(cx, &rebuilt).0.contains(&"Author".to_owned()));
}

#[gpui_kit::test]
fn a_long_state_line_is_clamped_and_leaves_the_table_its_room(cx: &mut TestAppContext) {
    let opened = open(cx);
    let window = opened.window;
    let settings = |message: &str| PluginState::NeedsSettings {
        message: message.into(),
    };
    load(
        cx,
        &opened,
        vec![with_state(
            github_status(),
            settings("Set the repositories."),
        )],
    );
    open_tool(cx, &opened, "github:issues");
    let one_line = with_window(cx, window, |window, _| {
        window.find(TOOL_STATE_ID).bounds().size.height
    });

    let long = "Set the repositories to follow. ".repeat(32);
    load(
        cx,
        &opened,
        vec![with_state(github_status(), settings(&long))],
    );
    let said = plugin_state_text("GitHub", &settings(&long)).unwrap();
    with_window(cx, window, |window, _| {
        let state = window.find(TOOL_STATE_ID);
        assert_eq!(state.label(), Some(said.as_str()), "named in full");
        let height = state.bounds().size.height;
        assert!(height > one_line, "{height:?} wraps");
        assert!(height <= one_line * 3.0, "{height:?} is clamped");
        let table = window.find(TOOL_TABLE_ID).bounds();
        assert!(table.top() >= state.bounds().bottom());
        assert!(table.size.height > px(100.), "{table:?}");
    });
}

#[gpui_kit::test]
fn a_long_cell_stays_on_one_line_in_its_column(cx: &mut TestAppContext) {
    let (opened, _view) = github_tool(cx, "github:issues");
    let window = opened.window;
    // Combining marks stack on their letter and draw nothing of their own.
    let title = "e\u{0301}\u{0302}\u{0303}\u{0304} ".repeat(1_000);
    opened.tools.answer_items(Ok(page(
        vec![issue(1, &title, &["bug"], 1), issue8()],
        None,
    )));
    frame(cx, window);
    let shown = match cell(
        &issue(1, &title, &[], 1),
        &columns(&["title".into()], &[])[0],
        &[],
        at(NOW),
    ) {
        Cell::Text(text) => text,
        other => panic!("{other:?}"),
    };
    assert_eq!(shown.chars().count(), 4_096);
    with_window(cx, window, |window, _| {
        let long = window.find("table-cell-0:1");
        let short = window.find("table-cell-1:1");
        assert_eq!(long.label(), Some(shown.as_str()), "read as it is");
        // As high and as wide as a short one, one row above it.
        assert_eq!(long.bounds().size, short.bounds().size);
        assert_eq!(long.bounds().left(), short.bounds().left());
        assert!(long.bounds().bottom() <= short.bounds().top());
        let next = window.find("table-cell-0:2").bounds();
        assert_eq!(next.left(), window.find("table-cell-1:2").bounds().left());
        assert_eq!(next.left(), long.bounds().right(), "the next column stays");
    });
}

#[gpui_kit::test]
fn offline_a_table_asks_nothing_and_says_it_is_loading(cx: &mut TestAppContext) {
    // No link and no injected commands.
    let (window, shell) = open_shell_options(cx, ShellOptions::default(), (1200., 800.));
    let state = shell.read_with(cx, |shell, _| shell.state().clone());
    state.update(cx, |state, cx| {
        state.dispatch(
            Action::PluginsLoaded {
                plugins: vec![github_status()],
                tools: github_status().tools,
            },
            cx,
        )
    });
    frame(cx, window);
    click(cx, window, tool_button_id("github:issues"));
    assert_eq!(
        label_of(cx, window, TOOL_NOTE_ID).as_deref(),
        Some("Loading…")
    );
    assert!(shell
        .read_with(cx, |shell, cx| shell.tool_view("github:issues", cx))
        .is_some());
}
