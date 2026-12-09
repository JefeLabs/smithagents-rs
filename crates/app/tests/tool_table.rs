//! Headless checks of a plugin tool's table: its first page and its cells,
//! a sort the daemon applies, the next page as it is scrolled, a refresh
//! when the records may have changed, a row that expands to its children,
//! where the table stands and what it has selected after its rows change
//! (a collapse that removes a selected child selects its parent), the keys
//! on its rows (Right and Left as in a tree; the table one tab stop), what
//! it says when it is empty, failed or full, and what becomes of a read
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
    github_status, github_with_actions, item, page, right_tool_status, with_state, FakeTools,
    ToolCall,
};
use common::ui::{dark_native, open_shell_options, painted_at, token_background};
use gpui_kit::base::Root;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    point, px, AppContext as _, ElementId, Entity, Focusable as _, TestAppContext, WindowHandle,
};
use serde_json::json;
use smithagents_app::link::LinkError;
use smithagents_app::model::{Action, Connection};
use smithagents_app::shell::{Shell, ShellOptions};
use smithagents_app::shell_state::{Clock, ShellState};
use smithagents_app::table_vm::{cell, columns, Cell};
use smithagents_app::tools_vm::{plugin_state_text, tool_button_id};
use smithagents_app::views::filter_bar::{filter_chip_id, SORT_BUTTON_ID};
use smithagents_app::views::tool_table::{
    disclosure_id, mark_id, TOOL_FIGURE_ID, TOOL_NOTE_ID, TOOL_TABLE_ID, TOOL_TRY_AGAIN_ID,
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

/// A clock that stands at [`NOW`].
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
        assert_eq!(disclosure.label(), Some("Expand octo/alpha"));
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
    with_window(cx, window, |window, _| {
        let disclosure = window.find(disclosure_id(0));
        assert_eq!(disclosure.expanded(), Some(true));
        assert_eq!(disclosure.label(), Some("Collapse octo/alpha"));
    });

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
    // In the right pane, where it takes up to three lines (in the bottom
    // pane it is one: `tools_pane`). A stopped plugin's sentence, short
    // enough there to start on one line.
    let opened = open(cx);
    let window = opened.window;
    let stopped = |message: &str| PluginState::Failed {
        message: message.into(),
    };
    let on_the_right = |state: PluginState| {
        let mut status = with_state(github_status(), state);
        status.tools[1].placement = "right".into();
        status
    };
    load(
        cx,
        &opened,
        vec![on_the_right(stopped("Set the repositories."))],
    );
    open_tool(cx, &opened, "github:issues");
    let state_height = |cx: &mut TestAppContext, message: &str| {
        load(cx, &opened, vec![on_the_right(stopped(message))]);
        with_window(cx, window, |window, _| {
            window.find(TOOL_STATE_ID).bounds().size.height
        })
    };

    // The heights of one, two and three lines, measured: a word at a time
    // until the line has wrapped twice.
    let mut heights = vec![state_height(cx, "Set")];
    let mut words = 1;
    while heights.len() < 3 {
        words += 1;
        assert!(
            words < 400,
            "the state line never wrapped twice: {heights:?}"
        );
        let height = state_height(cx, &vec!["Set"; words].join(" "));
        if height != *heights.last().unwrap() {
            heights.push(height);
        }
    }
    let three_lines = heights[2];

    let long = "Set the repositories to follow. ".repeat(32);
    let height = state_height(cx, &long);
    let said = plugin_state_text("GitHub", &stopped(&long)).unwrap();
    with_window(cx, window, |window, _| {
        let state = window.find(TOOL_STATE_ID);
        assert_eq!(state.label(), Some(said.as_str()), "named in full");
        assert_eq!(height, three_lines, "clamped at three lines: {heights:?}");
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
    let options = ShellOptions {
        clock: Some(fixed_clock()),
        ..Default::default()
    };
    let (window, shell) = open_shell_options(cx, options, (1200., 800.));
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

#[gpui_kit::test]
fn a_table_whose_first_read_had_no_link_reads_when_the_link_comes(cx: &mut TestAppContext) {
    let options = ShellOptions {
        clock: Some(fixed_clock()),
        ..Default::default()
    };
    let (window, shell) = open_shell_options(cx, options, (1200., 800.));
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
    // The link comes: it brings its commands, and the connection is up.
    let tools = Rc::new(FakeTools::default());
    let connection = state.read_with(cx, |state, _| state.services().connection.clone());
    connection.update(cx, |connection, _| {
        connection.adopt_tool_commands(tools.clone())
    });
    state.update(cx, |state, cx| {
        state.dispatch(Action::ConnectionChanged(Connection::Connected), cx)
    });
    frame(cx, window);
    assert_eq!(tools.items_params().len(), 1, "the first page is read");
    tools.answer_items(Ok(page(
        vec![issue(7, "A", &[], 0), issue(8, "B", &[], 0)],
        None,
    )));
    frame(cx, window);
    assert_eq!(label_of(cx, window, TOOL_NOTE_ID), None, "and drawn");
}

/// The reconnect's real order for a table whose first read was held: the
/// plugins' list is loaded (it moves the data revision), then the connection
/// comes. One first page is read, not one for the held read and one for the
/// revision.
#[gpui_kit::test]
fn a_held_first_read_and_a_moved_revision_make_one_read_on_reconnecting(cx: &mut TestAppContext) {
    let options = ShellOptions {
        clock: Some(fixed_clock()),
        ..Default::default()
    };
    let (window, shell) = open_shell_options(cx, options, (1200., 800.));
    let state = shell.read_with(cx, |shell, _| shell.state().clone());
    let load = |cx: &mut TestAppContext| {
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
    };
    load(cx);
    click(cx, window, tool_button_id("github:issues"));
    let tools = Rc::new(FakeTools::default());
    let connection = state.read_with(cx, |state, _| state.services().connection.clone());
    connection.update(cx, |connection, _| {
        connection.adopt_tool_commands(tools.clone())
    });
    load(cx);
    assert_eq!(tools.items_params().len(), 0, "nothing while not connected");
    state.update(cx, |state, cx| {
        state.dispatch(Action::ConnectionChanged(Connection::Connected), cx)
    });
    frame(cx, window);
    assert_eq!(tools.items_params().len(), 1, "one page is read");
    tools.answer_items(Ok(page(
        vec![issue(7, "A", &[], 0), issue(8, "B", &[], 0)],
        None,
    )));
    frame(cx, window);
    assert_eq!(tools.items_params().len(), 1, "and none after its answer");
}

/// The repositories' table with its first page answered and its connection's
/// tool commands gone, so that what it asks next is held.
fn repos_without_commands(
    cx: &mut TestAppContext,
) -> (
    Opened,
    Entity<smithagents_app::shell_state::ConnectionState>,
) {
    let (opened, _view) = github_tool(cx, "github:repos");
    opened
        .tools
        .answer_items(Ok(page(vec![repository("alpha")], None)));
    frame(cx, opened.window);
    let connection = opened
        .state
        .read_with(cx, |state, _| state.services().connection.clone());
    connection.update(cx, |connection, _| connection.drop_tool_commands());
    (opened, connection)
}

/// Only the first page of the rows is the wake's read of a moved revision of
/// the rows. A held read of something else (here the children of an expanded
/// row) is sent, and the rows are read as well.
#[gpui_kit::test]
fn a_held_children_read_does_not_hide_a_moved_rows_revision(cx: &mut TestAppContext) {
    let (opened, connection) = repos_without_commands(cx);
    click(cx, opened.window, disclosure_id(0));
    assert_eq!(
        opened.tools.items_params().len(),
        1,
        "the expansion is held"
    );
    let tools = opened.tools.clone();
    connection.update(cx, |connection, _| connection.adopt_tool_commands(tools));
    load(cx, &opened, vec![github_status()]);
    let asked = opened.tools.items_params();
    assert!(
        asked[1..].iter().any(|(resource, _)| resource == "branch"),
        "the held children are read: {asked:?}"
    );
    assert!(
        asked[1..]
            .iter()
            .any(|(resource, params)| resource == "repository" && params.after.is_none()),
        "and the rows, whose revision moved: {asked:?}"
    );
}

/// A connection that drops answers the reads held for want of commands as it
/// answers those in flight: not connected, and read again once back.
#[gpui_kit::test]
fn a_dropped_connection_answers_the_reads_held_and_none_goes_out_late(cx: &mut TestAppContext) {
    let (opened, connection) = repos_without_commands(cx);
    let view = tool_view(cx, &opened, "github:repos").expect("the view");
    click(cx, opened.window, disclosure_id(0));
    dispatch(
        cx,
        &opened,
        Action::ConnectionChanged(Connection::Reconnecting),
    );
    let note = dump(cx, &view).1[1][0].clone();
    assert!(
        note.contains("Not connected"),
        "the held read is answered: {note}"
    );
    let tools = opened.tools.clone();
    connection.update(cx, |connection, _| connection.adopt_tool_commands(tools));
    dispatch(
        cx,
        &opened,
        Action::ConnectionChanged(Connection::Connected),
    );
    let asked = opened.tools.items_params();
    let children = asked.iter().filter(|(r, _)| r == "branch").count();
    assert_eq!(children, 0, "the held read is not sent late: {asked:?}");
    assert_eq!(asked.len(), 1, "nothing else is asked: {asked:?}");
}

/// A read held for the fields a table had does not go out after it took new ones.
#[gpui_kit::test]
fn new_fields_answer_the_reads_held_and_none_goes_out_late(cx: &mut TestAppContext) {
    let (opened, connection) = repos_without_commands(cx);
    click(cx, opened.window, disclosure_id(0));
    let mut read = github_status();
    if let Some(field) = read
        .resources
        .iter_mut()
        .flat_map(|r| r.fields.iter_mut())
        .find(|f| f.key == "stars")
    {
        field.label = "Starred".into();
    }
    let tools = opened.tools.clone();
    connection.update(cx, |connection, _| connection.adopt_tool_commands(tools));
    dispatch(cx, &opened, Action::PluginFieldsRead(vec![read]));
    let asked = opened.tools.items_params();
    let children = asked.iter().filter(|(r, _)| r == "branch").count();
    let rows = asked[1..].iter().filter(|(r, _)| r == "repository").count();
    assert_eq!((rows, children), (1, 1), "each read once: {asked:?}");
}

/// A read held for the order the table had is not sent after it started over
/// under another: only the new first page is.
#[gpui_kit::test]
fn a_new_order_drops_the_reads_held_for_the_old_one(cx: &mut TestAppContext) {
    let (opened, connection) = repos_without_commands(cx);
    click(cx, opened.window, disclosure_id(0));
    click(cx, opened.window, ("icon-sort", 2usize));
    assert_eq!(opened.tools.items_params().len(), 1, "both are held");
    let tools = opened.tools.clone();
    connection.update(cx, |connection, _| connection.adopt_tool_commands(tools));
    load(cx, &opened, vec![github_status()]);
    let asked = opened.tools.items_params();
    assert_eq!(asked.len(), 2, "one read, of the new order: {asked:?}");
    assert_eq!(asked[1].0, "repository");
    assert_eq!(asked[1].1.sort.as_deref(), Some("stars:desc"));
}

fn press(cx: &mut TestAppContext, window: WindowHandle<Root>, key: &str) {
    with_window(cx, window, |window, cx| window.press(key, cx));
    frame(cx, window);
}

/// Tab until `id` has the keyboard focus.
fn tab_to(cx: &mut TestAppContext, window: WindowHandle<Root>, id: ElementId) {
    for _ in 0..80 {
        let focused = with_window(cx, window, |window, _| {
            window.try_find(id.clone()).and_then(|e| e.focused())
        });
        if focused == Some(true) {
            return;
        }
        press(cx, window, "tab");
    }
    panic!("Tab never reached {id:?}");
}

fn titles(cx: &mut TestAppContext, view: &Entity<ToolView>, column: usize) -> Vec<String> {
    dump(cx, view)
        .1
        .into_iter()
        .map(|row| row[column].clone())
        .collect()
}

#[gpui_kit::test]
fn a_new_order_shows_its_first_rows_and_a_refresh_keeps_the_place(cx: &mut TestAppContext) {
    let (opened, view) = github_tool(cx, "github:issues");
    let (window, tools) = (opened.window, &opened.tools);
    tools.answer_items(Ok(page(issues(0, 200), Some("t1"))));
    frame(cx, window);
    scroll_to_row(cx, &opened, &view, 150);
    assert_eq!(tools.items_params().len(), 1, "the end is not in view");

    // A refresh that keeps the rows keeps the place.
    load(cx, &opened, vec![github_status()]);
    assert_eq!(tools.items_params().len(), 2);
    tools.answer_items(Ok(page(issues(0, 200), Some("t1"))));
    frame(cx, window);
    assert!(drawn(cx, window, "table-cell-150:1"));
    assert!(!drawn(cx, window, "table-cell-0:1"));

    // A new order starts at its first row, and reads no page unasked.
    click(cx, window, ("icon-sort", 5usize));
    assert_eq!(tools.items_params().len(), 3);
    tools.answer_items(Ok(page(issues(200, 300), Some("t2"))));
    frame(cx, window);
    assert!(
        drawn(cx, window, "table-cell-0:1"),
        "the top of the new order"
    );
    assert_eq!(titles(cx, &view, 1)[0], "Issue 200");
    assert_eq!(tools.items_params().len(), 3, "no next page was read");
}

#[gpui_kit::test]
fn the_selection_stays_on_its_record_and_a_new_order_clears_it(cx: &mut TestAppContext) {
    let (opened, view) = github_tool(cx, "github:issues");
    let (window, tools) = (opened.window, &opened.tools);
    tools.answer_items(Ok(page(issues(7, 10), None)));
    frame(cx, window);
    click(cx, window, "table-cell-1:1");
    assert_eq!(selected_row(cx, &view), Some(1), "Issue 8");

    // A refresh puts another record above it: the selection moves with it.
    load(cx, &opened, vec![github_status()]);
    let mut again = issues(10, 11);
    again.extend(issues(7, 10));
    tools.answer_items(Ok(page(again, None)));
    frame(cx, window);
    assert_eq!(titles(cx, &view, 1)[2], "Issue 8");
    assert_eq!(selected_row(cx, &view), Some(2));

    // A refresh without it: nothing is selected.
    load(cx, &opened, vec![github_status()]);
    tools.answer_items(Ok(page(vec![issue(7, "Issue 7", &[], 7)], None)));
    frame(cx, window);
    assert_eq!(selected_row(cx, &view), None);

    // A new order clears it.
    click(cx, window, "table-cell-0:1");
    assert_eq!(selected_row(cx, &view), Some(0));
    click(cx, window, ("icon-sort", 5usize));
    assert_eq!(selected_row(cx, &view), None);
    tools.answer_items(Ok(page(issues(7, 10), None)));
    frame(cx, window);
    assert_eq!(selected_row(cx, &view), None);
}

#[gpui_kit::test]
fn an_expansion_above_the_selection_keeps_it_on_its_record(cx: &mut TestAppContext) {
    let (opened, view) = github_tool(cx, "github:repos");
    let (window, tools) = (opened.window, &opened.tools);
    tools.answer_items(Ok(page(
        vec![repository("alpha"), repository("beta")],
        None,
    )));
    frame(cx, window);
    click(cx, window, "table-cell-1:1");
    assert_eq!(selected_row(cx, &view), Some(1), "beta");

    click(cx, window, disclosure_id(0));
    assert_eq!(titles(cx, &view, 0)[2], "octo/beta");
    assert_eq!(selected_row(cx, &view), Some(2), "below alpha's Loading…");
    let branch = |name: &str| item(&format!("github.com/octo/alpha@{name}"), name, json!({}));
    tools.answer_items(Ok(page(vec![branch("main"), branch("next")], None)));
    frame(cx, window);
    assert_eq!(selected_row(cx, &view), Some(3), "below alpha's branches");
    click(cx, window, disclosure_id(0));
    assert_eq!(selected_row(cx, &view), Some(1));
}

#[gpui_kit::test]
fn the_twenty_first_expansion_collapsing_a_row_above_the_selection_keeps_it(
    cx: &mut TestAppContext,
) {
    let (opened, view) = github_tool(cx, "github:repos");
    let (window, tools) = (opened.window, &opened.tools);
    let names: Vec<String> = (0..22).map(|n| format!("repo{n:02}")).collect();
    tools.answer_items(Ok(page(
        names.iter().map(|name| repository(name)).collect(),
        None,
    )));
    frame(cx, window);
    // Twenty rows expanded, each followed by its "Loading…": record `n` is
    // row `2n`, and repo20 row 40.
    for n in 0..20 {
        scroll_to_row(cx, &opened, &view, 2 * n);
        click(cx, window, disclosure_id(n));
    }
    scroll_to_row(cx, &opened, &view, 40);
    click(cx, window, "table-cell-40:1");
    assert_eq!(selected_row(cx, &view), Some(40));
    assert_eq!(titles(cx, &view, 0)[40], "octo/repo20");

    // The twenty-first, of repo21 below the selection, collapses repo00,
    // above it: the selection stays on repo20, a row higher.
    scroll_to_row(cx, &opened, &view, 41);
    click(cx, window, disclosure_id(21));
    assert_eq!(titles(cx, &view, 0)[1], "octo/repo01", "repo00 collapsed");
    assert_eq!(selected_row(cx, &view), Some(39));
    assert_eq!(titles(cx, &view, 0)[39], "octo/repo20");
}

#[gpui_kit::test]
fn a_table_that_failed_before_the_link_was_usable_reads_again_once_connected(
    cx: &mut TestAppContext,
) {
    let opened = open(cx);
    let (window, tools) = (opened.window, &opened.tools);
    load(cx, &opened, vec![github_status()]);
    // The link reconnects: it lists the plugins, and the view is made
    // before the link can send anything.
    dispatch(
        cx,
        &opened,
        Action::ConnectionChanged(Connection::Reconnecting),
    );
    load(cx, &opened, vec![github_status()]);
    open_tool(cx, &opened, "github:issues");
    tools.answer_items(Err(LinkError::NotConnected));
    frame(cx, window);
    assert!(drawn(cx, window, TOOL_TRY_AGAIN_ID));

    // No revision moves at Connected, but the failed table reads again.
    dispatch(
        cx,
        &opened,
        Action::ConnectionChanged(Connection::Connected),
    );
    let asked = tools.items_params();
    assert_eq!(asked.len(), 2);
    assert_eq!(asked[1], ("issue".to_owned(), issues_first_page()));
    tools.answer_items(Ok(page(vec![issue7()], None)));
    frame(cx, window);
    let view = opened_view(cx, &opened);
    assert_eq!(titles(cx, &view, 1), ["Crash on save"]);
    assert!(!drawn(cx, window, TOOL_TRY_AGAIN_ID));
}

fn opened_view(cx: &mut TestAppContext, opened: &Opened) -> Entity<ToolView> {
    tool_view(cx, opened, "github:issues").expect("the Issues view")
}

#[gpui_kit::test]
fn a_page_token_the_daemon_refuses_reads_the_listing_again_once(cx: &mut TestAppContext) {
    let (opened, view) = github_tool(cx, "github:issues");
    let (window, tools) = (opened.window, &opened.tools);
    let refused = || {
        FakeTools::api_error(
            400,
            "bad_cursor",
            "this page token is not one of this query",
        )
    };
    tools.answer_items(Ok(page(vec![issue7(), issue8()], Some("t1"))));
    frame(cx, window);
    assert_eq!(tools.items_params()[1].1.after.as_deref(), Some("t1"));

    // The first refusal reads the listing again from its first page,
    // keeping the rows, and says nothing.
    tools.answer_items(Err(refused()));
    frame(cx, window);
    let asked = tools.items_params();
    assert_eq!(asked.len(), 3);
    assert_eq!(asked[2], ("issue".to_owned(), issues_first_page()));
    assert_eq!(dump(cx, &view).1.len(), 2);
    assert!(!drawn(cx, window, TOOL_NOTE_ID));

    // A second in the same query is a failure.
    tools.answer_items(Ok(page(vec![issue7(), issue8()], Some("t3"))));
    frame(cx, window);
    assert_eq!(tools.items_params()[3].1.after.as_deref(), Some("t3"));
    tools.answer_items(Err(refused()));
    frame(cx, window);
    assert_eq!(
        label_of(cx, window, TOOL_NOTE_ID).as_deref(),
        Some("Could not load the records: The daemon could not continue the listing")
    );
    assert!(drawn(cx, window, TOOL_TRY_AGAIN_ID));
    assert_eq!(dump(cx, &view).1.len(), 2, "the rows are kept");
}

#[gpui_kit::test]
fn fifty_one_chips_stay_in_their_cell(cx: &mut TestAppContext) {
    let (opened, view) = github_tool(cx, "github:issues");
    let window = opened.window;
    let labels: Vec<String> = (0..60).map(|n| format!("label-{n}")).collect();
    let labels: Vec<&str> = labels.iter().map(String::as_str).collect();
    opened.tools.answer_items(Ok(page(
        vec![issue(1, "Many labels", &labels, 1), issue8()],
        None,
    )));
    frame(cx, window);
    let chips = dump(cx, &view).1[0][4].clone();
    assert!(chips.ends_with(", label-49, and 10 more"), "{chips}");
    with_window(cx, window, |window, _| {
        let many = window.find("table-cell-0:4");
        let none = window.find("table-cell-1:4");
        assert_eq!(many.label(), Some(chips.as_str()));
        assert_eq!(many.bounds().size, none.bounds().size);
        let next = window.find("table-cell-0:5").bounds();
        assert_eq!(next.left(), many.bounds().right(), "the next column stays");
        // A chip is drawn in the cell, and none past it.
        let chip = point(many.bounds().left() + px(12.), many.bounds().center().y);
        assert_eq!(
            painted_at(window, chip),
            token_background(&dark_native(), "muted")
        );
        let past = |cell: &'static str| {
            let bounds = window.find(cell).bounds();
            painted_at(window, point(bounds.left() + px(4.), bounds.center().y))
        };
        assert_eq!(past("table-cell-0:5"), past("table-cell-1:5"));
    });
}

#[gpui_kit::test]
fn numbers_are_drawn_on_the_right_of_their_column(cx: &mut TestAppContext) {
    let (opened, _view) = github_tool(cx, "github:issues");
    let window = opened.window;
    opened.tools.answer_items(Ok(page(vec![issue7()], None)));
    frame(cx, window);
    with_window(cx, window, |window, _| {
        let cell = window.find("table-cell-0:5").bounds();
        let figure = window
            .within("table-cell-0:5")
            .find(TOOL_FIGURE_ID)
            .bounds();
        assert!(
            figure.size.width < cell.size.width / 2.,
            "{figure:?} in {cell:?}"
        );
        let right_gap = cell.right() - figure.right();
        let left_gap = figure.left() - cell.left();
        assert!(right_gap < left_gap, "{figure:?} sits right in {cell:?}");
        assert!(
            right_gap <= px(16.),
            "only the cell's padding: {right_gap:?}"
        );
    });
}

/// The branch `name` of `octo/<repo>`, as the table lists it under its
/// repository.
fn branch(repo: &str, name: &str) -> ResourceItem {
    item(
        &format!("github.com/octo/{repo}@{name}"),
        name,
        json!({"repository": format!("github.com/octo/{repo}"), "branch": name, "commit": "abc1234"}),
    )
}

/// Whether the table has the keyboard focus.
fn table_focused(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    view: &Entity<ToolView>,
) -> bool {
    let table = view.read_with(cx, |view, _| view.table().clone());
    with_window(cx, window, |window, cx| {
        table.read(cx).focus_handle(cx).is_focused(window)
    })
}

/// Tab until the table has the keyboard focus.
fn tab_to_table(cx: &mut TestAppContext, window: WindowHandle<Root>, view: &Entity<ToolView>) {
    for _ in 0..80 {
        if table_focused(cx, window, view) {
            return;
        }
        press(cx, window, "tab");
    }
    panic!("Tab never reached the table");
}

/// The resource and the title of the shell's selected record.
fn shown(cx: &mut TestAppContext, opened: &Opened) -> Option<(String, String)> {
    opened.state.read_with(cx, |state, _| {
        state
            .selected_record()
            .map(|record| (record.resource.clone(), record.item.title.clone()))
    })
}

/// Whether the disclosure of record `n` is expanded, and its name.
fn disclosure(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    n: usize,
) -> (Option<bool>, Option<String>) {
    with_window(cx, window, |window, _| {
        let disclosure = window.find(disclosure_id(n));
        (disclosure.expanded(), disclosure.label().map(str::to_owned))
    })
}

/// Whether every read sent so far is a read of records (the rail's icons
/// aside): no key read anything else.
fn only_records_read(tools: &FakeTools) -> bool {
    tools
        .calls
        .borrow()
        .iter()
        .all(|call| matches!(call, ToolCall::Items { .. } | ToolCall::Icon { .. }))
}

#[gpui_kit::test]
fn right_and_left_move_through_the_rows_as_in_a_tree(cx: &mut TestAppContext) {
    let (opened, view) = github_tool(cx, "github:repos");
    let (window, tools) = (opened.window, &opened.tools);
    tools.answer_items(Ok(page(
        vec![repository("alpha"), repository("beta")],
        None,
    )));
    frame(cx, window);
    with_window(cx, window, |window, _| window.activate_window());
    frame(cx, window);
    let record = |resource: &str, title: &str| Some((resource.to_owned(), title.to_owned()));

    // In the table with nothing selected, the keys do nothing.
    tab_to_table(cx, window, &view);
    press(cx, window, "right");
    press(cx, window, "left");
    assert_eq!(selected_row(cx, &view), None);
    assert_eq!(tools.items_params().len(), 1);

    // Down selects alpha; Right expands it: its branches are asked as its
    // disclosure asks them, and the selection stays.
    press(cx, window, "down");
    assert_eq!(selected_row(cx, &view), Some(0));
    assert_eq!(shown(cx, &opened), record("repository", "octo/alpha"));
    press(cx, window, "right");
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
    assert_eq!(
        disclosure(cx, window, 0),
        (Some(true), Some("Collapse octo/alpha".into()))
    );
    assert_eq!(selected_row(cx, &view), Some(0));
    assert_eq!(shown(cx, &opened), record("repository", "octo/alpha"));

    // Right while they are read, a Loading… note under it: nothing.
    press(cx, window, "right");
    assert_eq!(titles(cx, &view, 0)[1], "Loading…");
    assert_eq!(selected_row(cx, &view), Some(0));
    assert_eq!(tools.items_params().len(), 2);

    // Answered: Right moves into its first child, main, which the detail
    // shows; Right on a child does nothing.
    tools.answer_items(Ok(page(
        vec![branch("alpha", "main"), branch("alpha", "feat/x")],
        None,
    )));
    frame(cx, window);
    press(cx, window, "right");
    assert_eq!(selected_row(cx, &view), Some(1));
    assert_eq!(shown(cx, &opened), record("branch", "main"));
    press(cx, window, "right");
    assert_eq!(selected_row(cx, &view), Some(1));
    assert_eq!(shown(cx, &opened), record("branch", "main"));

    // Left on main goes back to alpha, which the detail shows; Left again
    // collapses it, asking nothing; and on a collapsed top-level row Left
    // does nothing.
    press(cx, window, "left");
    assert_eq!(selected_row(cx, &view), Some(0));
    assert_eq!(shown(cx, &opened), record("repository", "octo/alpha"));
    press(cx, window, "left");
    assert_eq!(
        disclosure(cx, window, 0),
        (Some(false), Some("Expand octo/alpha".into()))
    );
    assert_eq!(titles(cx, &view, 0), ["octo/alpha", "octo/beta"]);
    assert_eq!(selected_row(cx, &view), Some(0));
    press(cx, window, "left");
    assert_eq!(selected_row(cx, &view), Some(0));
    assert_eq!(titles(cx, &view, 0).len(), 2);
    assert_eq!(tools.items_params().len(), 2, "only the expansion read");
    assert!(
        table_focused(cx, window, &view),
        "the focus stays in the table"
    );

    // A click on beta's disclosure still expands it, and does not select it.
    click(cx, window, disclosure_id(1));
    assert_eq!(tools.items_params().len(), 3);
    assert_eq!(
        tools.items_params()[2].1.parent.as_deref(),
        Some("github.com/octo/beta")
    );
    assert_eq!(
        disclosure(cx, window, 1),
        (Some(true), Some("Collapse octo/beta".into()))
    );
    assert_eq!(selected_row(cx, &view), Some(0));
    // Left on a children note moves to its parent too.
    tab_to_table(cx, window, &view);
    press(cx, window, "down");
    press(cx, window, "down");
    assert_eq!(selected_row(cx, &view), Some(2));
    assert_eq!(titles(cx, &view, 0)[2], "Loading…");
    press(cx, window, "left");
    assert_eq!(selected_row(cx, &view), Some(1));
    assert_eq!(shown(cx, &opened), record("repository", "octo/beta"));
    assert_eq!(tools.items_params().len(), 3);
    assert!(only_records_read(tools), "no key read anything else");
    tools.answer_items(Ok(page(vec![], None)));
    frame(cx, window);

    // In a view without children, Right and Left ask nothing and change
    // nothing.
    let issues = open_tool(cx, &opened, "github:issues");
    tools.answer_items(Ok(page(vec![issue7(), issue8()], None)));
    frame(cx, window);
    click(cx, window, "table-cell-1:1");
    assert_eq!(shown(cx, &opened), record("issue", "Slow start"));
    let asked = tools.items_params().len();
    press(cx, window, "right");
    press(cx, window, "left");
    assert_eq!(selected_row(cx, &issues), Some(1));
    assert_eq!(shown(cx, &opened), record("issue", "Slow start"));
    assert_eq!(tools.items_params().len(), asked);
    assert!(table_focused(cx, window, &issues));
}

#[gpui_kit::test]
fn a_collapse_that_removes_the_selected_child_selects_its_parent(cx: &mut TestAppContext) {
    let (opened, view) = github_tool(cx, "github:repos");
    let (window, tools) = (opened.window, &opened.tools);
    let names: Vec<String> = (0..21).map(|n| format!("repo{n:02}")).collect();
    tools.answer_items(Ok(page(
        names.iter().map(|name| repository(name)).collect(),
        None,
    )));
    frame(cx, window);
    let repo00 = || Some(("repository".to_owned(), "octo/repo00".to_owned()));
    let main = || Some(("branch".to_owned(), "main".to_owned()));

    // repo00 expanded, its branch main answered, and main selected.
    click(cx, window, disclosure_id(0));
    tools.answer_items(Ok(page(vec![branch("repo00", "main")], None)));
    frame(cx, window);
    click(cx, window, "table-cell-1:0");
    assert_eq!(selected_row(cx, &view), Some(1));
    assert_eq!(shown(cx, &opened), main());

    // Twenty more expanded by their disclosures, each followed by its
    // "Loading…": record `n` is row `2n`. The twenty-first collapses
    // repo00, expanded longest ago: the selection is repo00's row, and the
    // detail shows it.
    for n in 1..21 {
        scroll_to_row(cx, &opened, &view, 2 * n);
        click(cx, window, disclosure_id(n));
        if n < 20 {
            assert_eq!(selected_row(cx, &view), Some(1), "main, after {n}");
        }
    }
    assert_eq!(titles(cx, &view, 0)[1], "octo/repo01", "repo00 collapsed");
    assert_eq!(selected_row(cx, &view), Some(0));
    assert_eq!(shown(cx, &opened), repo00());

    // Their branches answered, none; repo00 expanded again (which
    // collapses repo01) with main, and main selected: a click on repo00's
    // disclosure collapses it, and repo00 is selected.
    for _ in 1..21 {
        tools.answer_items(Ok(page(vec![], None)));
    }
    frame(cx, window);
    scroll_to_row(cx, &opened, &view, 0);
    click(cx, window, disclosure_id(0));
    tools.answer_items(Ok(page(vec![branch("repo00", "main")], None)));
    frame(cx, window);
    click(cx, window, "table-cell-1:0");
    assert_eq!(shown(cx, &opened), main());
    click(cx, window, disclosure_id(0));
    assert_eq!(titles(cx, &view, 0)[1], "octo/repo01");
    assert_eq!(selected_row(cx, &view), Some(0));
    assert_eq!(shown(cx, &opened), repo00());

    // A child a refresh no longer lists, under a parent still expanded, is
    // no longer selected, as before; the detail keeps it.
    click(cx, window, disclosure_id(0));
    tools.answer_items(Ok(page(vec![branch("repo00", "main")], None)));
    frame(cx, window);
    click(cx, window, "table-cell-1:0");
    assert_eq!(selected_row(cx, &view), Some(1));
    let asked = tools.items_params().len();
    event(
        cx,
        &opened,
        2,
        EventKind::ResourceSynced {
            plugin_id: "github".into(),
            resource: "branch".into(),
            upserted: 0,
            deleted: 1,
            at: at("2026-11-29T11:30:00Z"),
        },
    );
    let refreshed = tools.items_params();
    assert!(refreshed.len() > asked, "the expanded rows read again");
    assert_eq!(
        refreshed[asked].1.parent.as_deref(),
        Some("github.com/octo/repo00")
    );
    tools.answer_items(Ok(page(vec![], None)));
    frame(cx, window);
    assert_eq!(titles(cx, &view, 0)[1], "None.");
    assert_eq!(selected_row(cx, &view), None);
    assert_eq!(shown(cx, &opened), main());
}

// Right on a row whose expansion is the twenty-first: it expands through
// the disclosure's own toggle, so the oldest expansion collapses, and the
// selection stays on the row, a row higher.
#[gpui_kit::test]
fn right_on_a_twenty_first_row_collapses_the_oldest_expansion(cx: &mut TestAppContext) {
    let (opened, view) = github_tool(cx, "github:repos");
    let (window, tools) = (opened.window, &opened.tools);
    let names: Vec<String> = (0..21).map(|n| format!("repo{n:02}")).collect();
    tools.answer_items(Ok(page(
        names.iter().map(|name| repository(name)).collect(),
        None,
    )));
    frame(cx, window);
    with_window(cx, window, |window, _| window.activate_window());
    // Twenty rows expanded by their disclosures, each followed by its
    // "Loading…": record `n` is row `2n`, and repo20 row 40.
    for n in 0..20 {
        scroll_to_row(cx, &opened, &view, 2 * n);
        click(cx, window, disclosure_id(n));
    }
    scroll_to_row(cx, &opened, &view, 40);
    click(cx, window, "table-cell-40:1");
    assert_eq!(selected_row(cx, &view), Some(40));
    let asked = tools.items_params().len();

    press(cx, window, "right");
    let params = tools.items_params();
    assert_eq!(params.len(), asked + 1, "the expansion's one read");
    assert_eq!(
        params[asked].1.parent.as_deref(),
        Some("github.com/octo/repo20")
    );
    assert_eq!(titles(cx, &view, 0)[1], "octo/repo01", "repo00 collapsed");
    assert_eq!(selected_row(cx, &view), Some(39));
    assert_eq!(titles(cx, &view, 0)[39], "octo/repo20");
    assert_eq!(titles(cx, &view, 0)[40], "Loading…");
    assert_eq!(
        shown(cx, &opened),
        Some(("repository".to_owned(), "octo/repo20".to_owned()))
    );
}

// A collapse that removes the selected children note selects its parent's
// row, as one that removes a selected child row does.
#[gpui_kit::test]
fn a_collapse_that_removes_a_selected_children_note_selects_its_parent(cx: &mut TestAppContext) {
    let (opened, view) = github_tool(cx, "github:repos");
    let (window, tools) = (opened.window, &opened.tools);
    tools.answer_items(Ok(page(
        vec![repository("alpha"), repository("beta")],
        None,
    )));
    frame(cx, window);
    click(cx, window, "table-cell-0:1");
    click(cx, window, disclosure_id(0));
    for answer in [None, Some(page(vec![], None))] {
        // While read ("Loading…"), and once answered with none ("None.").
        if let Some(answer) = answer {
            tools.answer_items(Ok(answer));
            frame(cx, window);
            click(cx, window, disclosure_id(0));
        }
        let note = titles(cx, &view, 0)[1].clone();
        click(cx, window, "table-cell-1:0");
        assert_eq!(selected_row(cx, &view), Some(1), "{note}");
        click(cx, window, disclosure_id(0));
        assert_eq!(titles(cx, &view, 0), ["octo/alpha", "octo/beta"], "{note}");
        assert_eq!(selected_row(cx, &view), Some(0), "{note}");
        assert_eq!(
            shown(cx, &opened),
            Some(("repository".to_owned(), "octo/alpha".to_owned())),
            "{note}"
        );
    }
}

// Right into a child below the bottom of the table's view brings it in at
// the bottom, so its parent's row stays in view above it.
#[gpui_kit::test]
fn right_into_a_child_below_the_view_brings_it_in_at_the_bottom(cx: &mut TestAppContext) {
    let (opened, view) = github_tool(cx, "github:repos");
    let (window, tools) = (opened.window, &opened.tools);
    let names: Vec<String> = (0..60).map(|n| format!("repo{n:02}")).collect();
    tools.answer_items(Ok(page(
        names.iter().map(|name| repository(name)).collect(),
        None,
    )));
    frame(cx, window);
    with_window(cx, window, |window, _| window.activate_window());
    let shown_rows = |cx: &mut TestAppContext| -> Vec<usize> {
        with_window(cx, window, |window, _| {
            let table = window.find(TOOL_TABLE_ID).bounds();
            (0..61)
                .filter(|row| {
                    window
                        .try_find(format!("table-cell-{row}:1"))
                        .is_some_and(|cell| {
                            let cell = cell.bounds();
                            cell.top() >= table.top() && cell.bottom() <= table.bottom()
                        })
                })
                .collect()
        })
    };
    let last = *shown_rows(cx).last().expect("rows in view");
    assert!(last < 59, "the table scrolls: {last}");
    click(cx, window, format!("table-cell-{last}:1"));
    assert_eq!(selected_row(cx, &view), Some(last));
    let last = *shown_rows(cx).last().unwrap();
    assert_eq!(
        selected_row(cx, &view),
        Some(last),
        "the selection is the last row in view"
    );

    press(cx, window, "right");
    tools.answer_items(Ok(page(
        vec![branch(&format!("repo{last:02}"), "main")],
        None,
    )));
    frame(cx, window);
    press(cx, window, "right");
    assert_eq!(selected_row(cx, &view), Some(last + 1));
    let rows = shown_rows(cx);
    assert!(rows.contains(&(last + 1)), "the child is in view: {rows:?}");
    assert!(rows.contains(&last), "its parent stays in view: {rows:?}");
}

#[gpui_kit::test]
fn tab_crosses_the_table_in_one_stop(cx: &mut TestAppContext) {
    let (opened, view) = github_tool(cx, "github:repos");
    let window = opened.window;
    let names: Vec<String> = (0..30).map(|n| format!("repo{n:02}")).collect();
    opened.tools.answer_items(Ok(page(
        names.iter().map(|name| repository(name)).collect(),
        None,
    )));
    frame(cx, window);
    with_window(cx, window, |window, _| window.activate_window());
    frame(cx, window);
    let a_disclosure_focused = |cx: &mut TestAppContext| {
        with_window(cx, window, |window, _| {
            (0..30).any(|n| {
                window
                    .try_find(disclosure_id(n))
                    .and_then(|disclosure| disclosure.focused())
                    == Some(true)
            })
        })
    };
    assert!(
        drawn(cx, window, disclosure_id(0)),
        "the disclosures are drawn"
    );

    // From Sort, one Tab focuses the table and the next leaves it.
    tab_to(cx, window, SORT_BUTTON_ID.into());
    press(cx, window, "tab");
    assert!(table_focused(cx, window, &view));
    press(cx, window, "tab");
    assert!(!table_focused(cx, window, &view));
    assert!(!a_disclosure_focused(cx));

    // Round the window back to Sort: no disclosure is ever focused, and the
    // table is a stop once.
    let mut table_stops = 0;
    for _ in 0..200 {
        let on_sort = with_window(cx, window, |window, _| {
            window.find(SORT_BUTTON_ID).focused() == Some(true)
        });
        if on_sort {
            break;
        }
        assert!(!a_disclosure_focused(cx));
        table_stops += usize::from(table_focused(cx, window, &view));
        press(cx, window, "tab");
    }
    assert_eq!(table_stops, 0, "not again before Sort");
    press(cx, window, "tab");
    assert!(table_focused(cx, window, &view));
}

/// `status` with the issues view's filter set to `filter`, in the view and
/// in the tool that carries it.
fn with_issue_filter(mut status: PluginStatus, filter: serde_json::Value) -> PluginStatus {
    for view in [&mut status.views[0], &mut status.tools[1].view] {
        view.filter = Some(filter.clone());
    }
    status
}

#[gpui_kit::test]
fn a_role_given_keeps_the_chips_the_selection_and_the_marks(cx: &mut TestAppContext) {
    let opened = open(cx);
    let status = with_issue_filter(
        github_with_actions(),
        json!({"status": ["open"], "author": ["octo"]}),
    );
    load(cx, &opened, vec![status.clone()]);
    let view = open_tool(cx, &opened, "github:issues");
    let page_of = || {
        page(
            vec![
                issue(7, "A", &[], 0),
                issue(8, "B", &[], 0),
                issue(9, "C", &[], 0),
            ],
            None,
        )
    };
    opened.tools.answer_items(Ok(page_of()));
    frame(cx, opened.window);
    click(cx, opened.window, "table-cell-1:1");
    click(cx, opened.window, mark_id(0));
    let mut read = status;
    let res = read
        .resources
        .iter_mut()
        .find(|r| r.kind == "issue")
        .unwrap();
    res.fields
        .iter_mut()
        .find(|f| f.key == "labels")
        .unwrap()
        .role = Some("labels".into());
    dispatch(cx, &opened, Action::PluginFieldsRead(vec![read]));
    assert_eq!(
        opened.shell.read_with(cx, |s, cx| s
            .tool_view("github:issues", cx)
            .map(|v| v.entity_id())),
        Some(view.entity_id())
    );
    assert_eq!(
        opened
            .tools
            .items_params()
            .last()
            .map(|(_, p)| p.filter.clone()),
        Some(Some(json!({"status": ["open"], "author": ["octo"]})))
    );
    opened.tools.answer_items(Ok(page_of()));
    frame(cx, opened.window);
    assert!(drawn(cx, opened.window, filter_chip_id("author")));
    assert_eq!(selected_row(cx, &view), Some(1));
    assert_eq!(
        view.read_with(cx, |v, cx| v.table().read(cx).delegate().marked().len()),
        1
    );
}

#[gpui_kit::test]
fn a_chip_on_a_field_no_longer_filterable_goes(cx: &mut TestAppContext) {
    // `issue` holds `risk`, an enum the overrides gave `health` (so filterable). The plugin's
    // `add_labels` takes a selection, so the rows have marks.
    let mut status = with_issue_filter(
        github_with_actions(),
        json!({"status": ["open"], "risk": ["high"]}),
    );
    let res = status
        .resources
        .iter_mut()
        .find(|r| r.kind == "issue")
        .unwrap();
    let mut risk = res
        .fields
        .iter()
        .find(|f| f.key == "status")
        .cloned()
        .unwrap();
    (risk.key, risk.label, risk.role, risk.values) = (
        "risk".into(),
        "Risk".into(),
        Some("health".into()),
        Vec::new(),
    );
    res.fields.push(risk);
    let opened = open(cx);
    load(cx, &opened, vec![status]);
    let view = open_tool(cx, &opened, "github:issues");
    opened.tools.answer_items(Ok(page(
        vec![issue(7, "A", &[], 0), issue(8, "B", &[], 0)],
        None,
    )));
    frame(cx, opened.window);
    click(cx, opened.window, "table-cell-1:1");
    click(cx, opened.window, mark_id(0));
    assert!(
        drawn(cx, opened.window, filter_chip_id("risk")),
        "a condition in effect has its chip"
    );
    assert_eq!(selected_row(cx, &view), Some(1));
    assert_eq!(
        view.read_with(cx, |v, cx| v.table().read(cx).delegate().marked().len()),
        1
    );
    dispatch(
        cx,
        &opened,
        Action::PluginFieldsRead(vec![with_issue_filter(
            github_with_actions(),
            json!({"status": ["open"], "risk": ["high"]}),
        )]),
    );
    assert_eq!(
        opened.shell.read_with(cx, |s, cx| s
            .tool_view("github:issues", cx)
            .map(|v| v.entity_id())),
        Some(view.entity_id()),
        "the same view"
    );
    assert!(!drawn(cx, opened.window, filter_chip_id("risk")));
    assert!(drawn(cx, opened.window, filter_chip_id("status")));
    assert_eq!(
        opened
            .tools
            .items_params()
            .last()
            .map(|(_, p)| p.filter.clone()),
        Some(Some(json!({"status": ["open"]})))
    );
    assert_eq!(selected_row(cx, &view), None, "the list started over");
    assert!(
        view.read_with(cx, |v, cx| v
            .table()
            .read(cx)
            .delegate()
            .marked()
            .is_empty()),
        "and its marks went with it"
    );
}

/// The issues view with a `risk` filter on, open, its page answered, row 1
/// selected and marked, and the connection dropped. Returns the shell, the
/// view, and the status the daemon listed.
fn held_while_not_connected(cx: &mut TestAppContext) -> (Opened, Entity<ToolView>, PluginStatus) {
    let mut status = with_issue_filter(
        github_with_actions(),
        json!({"status": ["open"], "risk": ["high"]}),
    );
    let res = status
        .resources
        .iter_mut()
        .find(|r| r.kind == "issue")
        .unwrap_or_else(|| panic!("no issue resource"));
    let mut risk = res
        .fields
        .iter()
        .find(|f| f.key == "status")
        .cloned()
        .unwrap_or_else(|| panic!("no status field"));
    (risk.key, risk.label, risk.role, risk.values) = (
        "risk".into(),
        "Risk".into(),
        Some("health".into()),
        Vec::new(),
    );
    res.fields.push(risk);
    let opened = open(cx);
    load(cx, &opened, vec![status.clone()]);
    let view = open_tool(cx, &opened, "github:issues");
    opened.tools.answer_items(Ok(page(
        vec![issue(7, "A", &[], 0), issue(8, "B", &[], 0)],
        None,
    )));
    frame(cx, opened.window);
    click(cx, opened.window, "table-cell-1:1");
    click(cx, opened.window, mark_id(0));
    dispatch(
        cx,
        &opened,
        Action::ConnectionChanged(Connection::Reconnecting),
    );
    (opened, view, status)
}

fn headers(cx: &mut TestAppContext, view: &Entity<ToolView>) -> Vec<String> {
    dump(cx, view).0
}

#[gpui_kit::test]
fn fields_changed_while_not_connected_are_read_once_on_reconnecting(cx: &mut TestAppContext) {
    let (opened, view, mut read) = held_while_not_connected(cx);
    let asked = opened.tools.items_params().len();
    let res = read
        .resources
        .iter_mut()
        .find(|r| r.kind == "issue")
        .unwrap();
    res.fields
        .iter_mut()
        .find(|f| f.key == "labels")
        .unwrap()
        .label = "Tags".into();
    dispatch(cx, &opened, Action::PluginFieldsRead(vec![read]));
    assert_eq!(opened.tools.items_params().len(), asked, "nothing is asked");
    assert!(
        headers(cx, &view).contains(&"Labels".to_owned()),
        "the old page keeps its old columns"
    );
    dispatch(
        cx,
        &opened,
        Action::ConnectionChanged(Connection::Connected),
    );
    let all = opened.tools.items_params();
    assert_eq!(all.len(), asked + 1, "one page is read on reconnecting");
    assert_eq!(
        all.last().map(|(_, p)| p.filter.clone()),
        Some(Some(json!({"status": ["open"], "risk": ["high"]}))),
        "under the kept chips"
    );
    opened.tools.answer_items(Ok(page(
        vec![issue(7, "A", &[], 0), issue(8, "B", &[], 0)],
        None,
    )));
    frame(cx, opened.window);
    assert!(headers(cx, &view).contains(&"Tags".to_owned()));
    assert!(drawn(cx, opened.window, filter_chip_id("risk")));
    assert_eq!(selected_row(cx, &view), Some(1));
}

/// The road a reconnect takes: the plugins' list is loaded (it raises each
/// resource's data revision and carries the fields), and only then the
/// connection comes back.
#[gpui_kit::test]
fn a_reloaded_list_with_new_fields_is_read_once_on_reconnecting(cx: &mut TestAppContext) {
    let (opened, view, mut read) = held_while_not_connected(cx);
    let asked = opened.tools.items_params().len();
    read.resources
        .iter_mut()
        .find(|r| r.kind == "issue")
        .unwrap()
        .fields
        .iter_mut()
        .find(|f| f.key == "labels")
        .unwrap()
        .label = "Tags".into();
    let tools = read.tools.clone();
    dispatch(
        cx,
        &opened,
        Action::PluginsLoaded {
            plugins: vec![read],
            tools,
        },
    );
    assert_eq!(opened.tools.items_params().len(), asked, "nothing is asked");
    dispatch(
        cx,
        &opened,
        Action::ConnectionChanged(Connection::Connected),
    );
    assert_eq!(
        opened.tools.items_params().len(),
        asked + 1,
        "one page, not one for the fields and one for the revisions"
    );
    opened.tools.answer_items(Ok(page(
        vec![issue(7, "A", &[], 0), issue(8, "B", &[], 0)],
        None,
    )));
    frame(cx, opened.window);
    assert_eq!(
        opened.tools.items_params().len(),
        asked + 1,
        "and none after its answer"
    );
    assert!(headers(cx, &view).contains(&"Tags".to_owned()));
    assert_eq!(selected_row(cx, &view), Some(1), "the selection stays");
}

#[gpui_kit::test]
fn a_chip_lost_while_not_connected_goes_with_one_first_page_on_reconnecting(
    cx: &mut TestAppContext,
) {
    let (opened, view, _) = held_while_not_connected(cx);
    let asked = opened.tools.items_params().len();
    dispatch(
        cx,
        &opened,
        Action::PluginFieldsRead(vec![with_issue_filter(
            github_with_actions(),
            json!({"status": ["open"], "risk": ["high"]}),
        )]),
    );
    assert_eq!(opened.tools.items_params().len(), asked, "nothing is asked");
    assert!(drawn(cx, opened.window, filter_chip_id("risk")));
    dispatch(
        cx,
        &opened,
        Action::ConnectionChanged(Connection::Connected),
    );
    let all = opened.tools.items_params();
    assert_eq!(all.len(), asked + 1, "one first page is read");
    assert_eq!(
        all.last().map(|(_, p)| p.filter.clone()),
        Some(Some(json!({"status": ["open"]})))
    );
    assert!(!drawn(cx, opened.window, filter_chip_id("risk")));
    assert_eq!(selected_row(cx, &view), None, "the list started over");
}
