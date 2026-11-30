//! Headless checks of the filter chips above a tool's table: a menu of
//! values that the daemon is asked for when it opens (once per opening, the
//! answer dropped once the menu or the view is gone), a menu of `Yes`/`No`
//! or of spans, the editor line for a text or a range (what cannot be read
//! is said, and never sent), the keyboard, `Reset filters`, a condition this
//! app cannot read, and the room the chips leave the table in the smallest
//! bottom pane. Every change reads the table's first page again under the
//! new filter, back at its first row with nothing selected. `Sort` at the
//! end of the chips' line sets a sort from its menu, by the keyboard too,
//! through the path a header click takes.
//!
//! Every shell here is offline, its tool commands a [`FakeTools`] and its
//! clock fixed. Kit names are imported one by one: with `test-support` on, a
//! glob import would bring in GPUI's `test` attribute and shadow the
//! built-in `#[test]`.

mod common;

use std::rc::Rc;
use std::time::Duration;

use chrono::DateTime;
use common::tools::{github_status, item, page, FakeTools, ToolCall};
use common::ui::open_shell_options;
use gpui_kit::base::Root;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{point, px, AppContext as _, ElementId, Entity, Role, TestAppContext, WindowHandle};
use serde_json::{json, Value};
use smithagents_app::filters_vm::{
    BOUNDS_CROSSED_TEXT, CHOSEN_FULL_TEXT, COMMA_TEXT, MAX_CHOSEN, MAX_MENU_VALUES,
    NOT_A_NUMBER_TEXT, TOO_MANY_CONDITIONS_TEXT, UNREADABLE_TEXT,
};
use smithagents_app::layout_store::MIN_BOTTOM_PANE_HEIGHT;
use smithagents_app::model::{Action, Connection};
use smithagents_app::shell::{Shell, ShellOptions};
use smithagents_app::shell_state::{Clock, ShellState};
use smithagents_app::tools_vm::tool_button_id;
use smithagents_app::views::bottom_pane::{BOTTOM_PANE_ID, BOTTOM_PANE_RESIZE_ID};
use smithagents_app::views::filter_bar::{
    filter_chip_id, filter_item_id, sort_item_id, FILTER_APPLY_ID, FILTER_BAR_ID, FILTER_CHIPS_ID,
    FILTER_EDITOR_CLEAR_ID, FILTER_EDITOR_ID, FILTER_EDITOR_NOTE_ID, FILTER_INPUT_ID,
    FILTER_MAX_INPUT_ID, FILTER_MENU_CLEAR_ID, FILTER_MENU_FULL_ID, FILTER_MENU_NOTE_ID,
    FILTER_REFUSED_ID, RESET_FILTERS_ID, SORT_BUTTON_ID,
};
use smithagents_app::views::tool_table::TOOL_TABLE_ID;
use smithagents_app::views::tool_view::ToolView;
use smithagents_client::PluginItemsParams;
use smithagents_core::plugin::{FieldInfo, PluginStatus, ResourceItem, ValuesPage};

fn fixed_clock() -> Clock {
    Rc::new(|| DateTime::parse_from_rfc3339("2026-11-29T12:00:00Z").unwrap())
}

/// Lets the shell's tasks run, then draws a frame and lets what it started
/// run too.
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

fn press(cx: &mut TestAppContext, window: WindowHandle<Root>, key: &str) {
    with_window(cx, window, |window, cx| window.press(key, cx));
    frame(cx, window);
}

/// Types `text` into what has the focus.
fn type_text(cx: &mut TestAppContext, window: WindowHandle<Root>, text: &str) {
    with_window(cx, window, |window, cx| window.input(text, cx));
    frame(cx, window);
}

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

fn focused(cx: &mut TestAppContext, window: WindowHandle<Root>, id: impl Into<ElementId>) -> bool {
    let id = id.into();
    with_window(cx, window, |window, _| {
        window.try_find(id).and_then(|e| e.focused()) == Some(true)
    })
}

fn disabled(cx: &mut TestAppContext, window: WindowHandle<Root>, id: impl Into<ElementId>) -> bool {
    let id = id.into();
    with_window(cx, window, |window, _| {
        window.find(id).disabled() == Some(true)
    })
}

fn value_of(cx: &mut TestAppContext, window: WindowHandle<Root>, id: &'static str) -> String {
    with_window(cx, window, |window, _| {
        window.find(id).value().unwrap_or_default().to_owned()
    })
}

/// Tab until `id` has the keyboard focus.
fn tab_to(cx: &mut TestAppContext, window: WindowHandle<Root>, id: ElementId) {
    for _ in 0..200 {
        if focused(cx, window, id.clone()) {
            return;
        }
        press(cx, window, "tab");
    }
    panic!("Tab never reached {id:?}");
}

/// An offline shell in a 1200x800 window, its tool commands
/// [`Opened::tools`].
struct Opened {
    window: WindowHandle<Root>,
    shell: Entity<Shell>,
    state: Entity<ShellState>,
    tools: Rc<FakeTools>,
}

fn open_at(cx: &mut TestAppContext, connection: Connection) -> Opened {
    let tools = Rc::new(FakeTools::default());
    let mut options = ShellOptions {
        tool_commands: Some(tools.clone()),
        clock: Some(fixed_clock()),
        ..Default::default()
    };
    options.model.apply(Action::ConnectionChanged(connection));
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

/// The daemon lists `plugins` and their tools, in that order.
fn load(cx: &mut TestAppContext, opened: &Opened, plugins: Vec<PluginStatus>) {
    let tools = plugins.iter().flat_map(|p| p.tools.clone()).collect();
    opened.state.update(cx, |state, cx| {
        state.dispatch(Action::PluginsLoaded { plugins, tools }, cx)
    });
    frame(cx, opened.window);
}

fn tool_view(cx: &mut TestAppContext, opened: &Opened, id: &str) -> Option<Entity<ToolView>> {
    opened
        .shell
        .read_with(cx, |shell, cx| shell.tool_view(id, cx))
}

/// A connected shell with `status` loaded and the tool `id` open, its first
/// page answered with `rows`.
fn open_tool(
    cx: &mut TestAppContext,
    status: PluginStatus,
    id: &str,
    rows: Vec<ResourceItem>,
) -> (Opened, Entity<ToolView>) {
    let opened = open_at(cx, Connection::Connected);
    load(cx, &opened, vec![status]);
    click(cx, opened.window, tool_button_id(id));
    let view = tool_view(cx, &opened, id).expect("the tool's view is alive");
    opened.tools.answer_items(Ok(page(rows, None)));
    frame(cx, opened.window);
    (opened, view)
}

fn issues_tool(cx: &mut TestAppContext) -> (Opened, Entity<ToolView>) {
    open_tool(
        cx,
        github_status(),
        "github:issues",
        vec![issue(7, "Crash on save"), issue(8, "Slow start")],
    )
}

fn issue(n: u64, title: &str) -> ResourceItem {
    item(
        &format!("github.com/octo/alpha#{n}"),
        title,
        json!({"repository": "github.com/octo/alpha", "status": "open", "author": "octo"}),
    )
}

fn issues(from: u64, to: u64) -> Vec<ResourceItem> {
    (from..to)
        .map(|n| issue(n, &format!("Issue {n}")))
        .collect()
}

/// The issues view's first page under `filter` (none: no filter).
fn first_page(filter: Option<Value>) -> PluginItemsParams {
    PluginItemsParams {
        limit: Some(100),
        sort: Some("updated_at:desc".into()),
        filter,
        ..Default::default()
    }
}

/// The params of the last items call.
fn last_items(tools: &FakeTools) -> PluginItemsParams {
    tools.items_params().last().unwrap().1.clone()
}

/// Each values call: its resource and field.
fn values_calls(tools: &FakeTools) -> Vec<(String, String)> {
    tools
        .calls
        .borrow()
        .iter()
        .filter_map(|call| match call {
            ToolCall::Values {
                plugin,
                resource,
                field,
            } => {
                assert_eq!(plugin, "github");
                Some((resource.clone(), field.clone()))
            }
            _ => None,
        })
        .collect()
}

fn listed(values: &[&str], more: bool) -> ValuesPage {
    ValuesPage {
        values: values.iter().map(|v| (*v).to_owned()).collect(),
        more,
    }
}

fn menu_open(cx: &mut TestAppContext, window: WindowHandle<Root>) -> bool {
    drawn(cx, window, "popup-menu")
}

/// The open menu's choices in order: each one's text, and whether it is
/// checked. (The kit does not tell assistive technology that a menu item is
/// disabled: a test clicks it to see that it does nothing.)
fn menu_choices(cx: &mut TestAppContext, window: WindowHandle<Root>) -> Vec<(String, bool)> {
    entries_of(cx, window, filter_item_id)
}

/// The open Sort menu's entries in order, as [`menu_choices`] reads them.
fn sort_choices(cx: &mut TestAppContext, window: WindowHandle<Root>) -> Vec<(String, bool)> {
    entries_of(cx, window, sort_item_id)
}

/// The entries of the open menu whose element ids `item_id` gives, from 0.
fn entries_of(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    item_id: fn(usize) -> ElementId,
) -> Vec<(String, bool)> {
    with_window(cx, window, |window, _| {
        let menu = window.within("popup-menu");
        let items = menu.find_all_by_role(Role::MenuItem);
        (0..)
            .map_while(|ix| menu.try_find(item_id(ix)))
            .map(|entry| {
                let item = items
                    .iter()
                    .find(|item| entry.path().starts_with(item.path()))
                    .expect("each choice is a menu item");
                (
                    entry.label().unwrap_or_default().to_owned(),
                    item.checked() == Some(true),
                )
            })
            .collect()
    })
}

/// What the open menu says under its choices, if anything.
fn menu_note(cx: &mut TestAppContext, window: WindowHandle<Root>) -> Option<String> {
    with_window(cx, window, |window, _| {
        window
            .within("popup-menu")
            .try_find(FILTER_MENU_NOTE_ID)
            .and_then(|note| note.label().map(str::to_owned))
    })
}

fn choose(cx: &mut TestAppContext, window: WindowHandle<Root>, id: impl Into<ElementId>) {
    let id = id.into();
    with_window(cx, window, |window, cx| {
        window.within("popup-menu").click(id, cx)
    });
    frame(cx, window);
}

fn chip_text(cx: &mut TestAppContext, window: WindowHandle<Root>, key: &str) -> Option<String> {
    label_of(cx, window, filter_chip_id(key))
}

fn titles(cx: &mut TestAppContext, view: &Entity<ToolView>) -> Vec<String> {
    view.read_with(cx, |view, cx| view.table().read(cx).dump(cx))
        .1
        .into_iter()
        .map(|row| row[1].clone())
        .collect()
}

/// The GitHub plugin with its issues' `comments` and `created_at`
/// filterable, and its Issues view also offering `comments` and
/// `updated_at`.
fn github_with_more_filters() -> PluginStatus {
    let mut status = github_status();
    for field in &mut status.resources[2].fields {
        if matches!(field.key.as_str(), "comments" | "created_at") {
            field.filterable = true;
        }
    }
    for view in [&mut status.views[0], &mut status.tools[1].view] {
        view.filters
            .extend(["comments".into(), "updated_at".into()]);
    }
    status
}

/// The GitHub plugin with the Issues view's preset `preset`.
fn github_with_preset(preset: Value) -> PluginStatus {
    let mut status = github_status();
    status.views[0].filter = Some(preset.clone());
    status.tools[1].view.filter = Some(preset);
    status
}

#[gpui_kit::test]
fn choosing_a_value_reads_the_first_page_again_with_it(cx: &mut TestAppContext) {
    let (opened, _view) = issues_tool(cx);
    let (window, tools) = (opened.window, &opened.tools);
    assert_eq!(
        tools.items_params(),
        [(
            "issue".to_owned(),
            first_page(Some(json!({"status": ["open"]})))
        )]
    );
    assert_eq!(
        chip_text(cx, window, "status").as_deref(),
        Some("Status: Open")
    );
    assert_eq!(chip_text(cx, window, "author").as_deref(), Some("Author"));
    assert!(
        !drawn(cx, window, RESET_FILTERS_ID),
        "the preset is in effect"
    );

    // The declared values are offered at once; the daemon's are asked for.
    click(cx, window, filter_chip_id("status"));
    assert_eq!(
        values_calls(tools),
        [("issue".to_owned(), "status".to_owned())]
    );
    assert_eq!(
        menu_choices(cx, window),
        [
            ("Open".to_owned(), true),
            ("Completed".to_owned(), false),
            ("Not planned".to_owned(), false),
        ]
    );
    choose(cx, window, filter_item_id(1));
    assert!(!menu_open(cx, window), "a choice closes the menu");
    assert_eq!(tools.items_params().len(), 2);
    assert_eq!(
        last_items(tools),
        first_page(Some(json!({"status": ["open", "completed"]}))),
        "the first page again: no after"
    );
    assert_eq!(
        chip_text(cx, window, "status").as_deref(),
        Some("Status: Open, Completed")
    );

    // Reset filters goes back to the view's preset, and goes.
    assert_eq!(
        label_of(cx, window, RESET_FILTERS_ID).as_deref(),
        Some("Reset filters")
    );
    click(cx, window, RESET_FILTERS_ID);
    assert_eq!(tools.items_params().len(), 3);
    assert_eq!(
        last_items(tools),
        first_page(Some(json!({"status": ["open"]})))
    );
    assert!(!drawn(cx, window, RESET_FILTERS_ID));
    assert_eq!(
        chip_text(cx, window, "status").as_deref(),
        Some("Status: Open")
    );
}

#[gpui_kit::test]
fn a_values_menu_asks_the_daemon_for_its_values(cx: &mut TestAppContext) {
    let (opened, _view) = issues_tool(cx);
    let (window, tools) = (opened.window, &opened.tools);
    click(cx, window, filter_chip_id("labels"));
    assert_eq!(
        values_calls(tools),
        [("issue".to_owned(), "labels".to_owned())]
    );
    assert!(menu_choices(cx, window).is_empty());
    assert_eq!(menu_note(cx, window).as_deref(), Some("Loading…"));
    assert_eq!(
        with_window(cx, window, |window, _| window
            .within("popup-menu")
            .find(FILTER_MENU_CLEAR_ID)
            .label()
            .map(str::to_owned)),
        Some("Clear".to_owned())
    );

    tools.answer_values(Ok(listed(&["bug", "ui"], true)));
    frame(cx, window);
    assert_eq!(
        menu_choices(cx, window),
        [("bug".to_owned(), false), ("ui".to_owned(), false),]
    );
    assert_eq!(
        menu_note(cx, window).as_deref(),
        Some("More values are not listed.")
    );
    choose(cx, window, filter_item_id(1));
    assert_eq!(
        last_items(tools),
        first_page(Some(json!({"status": ["open"], "labels": ["ui"]})))
    );
    assert_eq!(
        chip_text(cx, window, "labels").as_deref(),
        Some("Labels: ui")
    );
    assert_eq!(values_calls(tools).len(), 1, "asked once for that opening");
}

#[gpui_kit::test]
fn a_contains_filter_is_typed_on_the_editor_line(cx: &mut TestAppContext) {
    let (opened, _view) = issues_tool(cx);
    let (window, tools) = (opened.window, &opened.tools);
    assert!(!drawn(cx, window, FILTER_EDITOR_ID));
    click(cx, window, filter_chip_id("author"));
    assert!(drawn(cx, window, FILTER_EDITOR_ID));
    assert!(values_calls(tools).is_empty(), "a text has no menu");
    assert!(
        focused(cx, window, FILTER_INPUT_ID),
        "the input takes the focus"
    );
    assert!(disabled(cx, window, FILTER_APPLY_ID), "nothing typed yet");
    assert!(
        !drawn(cx, window, FILTER_EDITOR_NOTE_ID),
        "and nothing to say"
    );
    assert_eq!(
        (
            label_of(cx, window, FILTER_APPLY_ID),
            label_of(cx, window, FILTER_EDITOR_CLEAR_ID)
        ),
        (Some("Apply".to_owned()), Some("Clear".to_owned()))
    );

    type_text(cx, window, "octo");
    assert!(!disabled(cx, window, FILTER_APPLY_ID));
    assert_eq!(tools.items_params().len(), 1, "typing sends nothing");
    click(cx, window, FILTER_APPLY_ID);
    assert_eq!(
        last_items(tools),
        first_page(Some(
            json!({"status": ["open"], "author": {"contains": "octo"}})
        ))
    );
    assert_eq!(
        chip_text(cx, window, "author").as_deref(),
        Some("Author contains \"octo\"")
    );
    assert!(
        !drawn(cx, window, FILTER_EDITOR_ID),
        "Apply closes the line"
    );

    // Opened again, it holds the text in effect; Clear removes it.
    click(cx, window, filter_chip_id("author"));
    assert_eq!(value_of(cx, window, FILTER_INPUT_ID), "octo");
    click(cx, window, FILTER_EDITOR_CLEAR_ID);
    assert_eq!(tools.items_params().len(), 3);
    assert_eq!(
        last_items(tools),
        first_page(Some(json!({"status": ["open"]})))
    );
    assert_eq!(chip_text(cx, window, "author").as_deref(), Some("Author"));
    assert!(!drawn(cx, window, FILTER_EDITOR_ID));
}

#[gpui_kit::test]
fn a_ninth_condition_is_not_applied_and_the_bar_says_why(cx: &mut TestAppContext) {
    // Eight conditions in effect, and a ninth offered.
    let preset = json!({
        "status": ["open"],
        "author": {"contains": "octo"},
        "labels": ["bug"],
        "repository": "github.com/octo/alpha",
        "comments": {"min": 1},
        "created_at": {"newer_than": "30d"},
        "updated_at": {"newer_than": "7d"},
        "reference": {"contains": "#"},
    });
    let mut status = github_with_preset(preset.clone());
    for view in [&mut status.views[0], &mut status.tools[1].view] {
        view.filters.push("body".into());
    }
    let (opened, _view) = open_tool(cx, status, "github:issues", vec![]);
    let (window, tools) = (opened.window, &opened.tools);
    let asked = tools.items_params().len();
    click(cx, window, filter_chip_id("body"));
    type_text(cx, window, "crash");
    click(cx, window, FILTER_APPLY_ID);
    assert_eq!(tools.items_params().len(), asked, "nothing is read");
    assert_eq!(
        label_of(cx, window, FILTER_REFUSED_ID).as_deref(),
        Some(TOO_MANY_CONDITIONS_TEXT)
    );
    assert_eq!(
        with_window(cx, window, |window, _| window
            .find(FILTER_REFUSED_ID)
            .role()),
        Some(Role::Status)
    );
    assert!(drawn(cx, window, FILTER_EDITOR_ID), "the line stays open");

    // One cleared: the sentence goes, and the ninth, still on the open
    // line, can be added.
    click(cx, window, filter_chip_id("status"));
    choose(cx, window, FILTER_MENU_CLEAR_ID);
    assert!(!drawn(cx, window, FILTER_REFUSED_ID));
    assert_eq!(value_of(cx, window, FILTER_INPUT_ID), "crash");
    click(cx, window, FILTER_APPLY_ID);
    assert_eq!(
        last_items(tools).filter.unwrap()["body"],
        json!({"contains": "crash"})
    );
    assert!(!drawn(cx, window, FILTER_REFUSED_ID));
    // The editor line's id is not a chip's.
    assert_ne!(ElementId::from(FILTER_EDITOR_ID), filter_chip_id("editor"));
}

#[gpui_kit::test]
fn the_editor_starts_with_a_presets_text_cleaned(cx: &mut TestAppContext) {
    // The daemon refuses such a preset; the app does not count on it.
    let preset = json!({"author": {"contains": "oc\u{200b}to\u{202e}\nx"}});
    let (opened, _view) = open_tool(cx, github_with_preset(preset), "github:issues", vec![]);
    let window = opened.window;
    click(cx, window, filter_chip_id("author"));
    assert_eq!(value_of(cx, window, FILTER_INPUT_ID), "oc to x");
}

#[gpui_kit::test]
fn reopening_a_text_filter_and_pressing_enter_changes_nothing(cx: &mut TestAppContext) {
    // The editor opens on a cleaned copy, "a b", which is another condition.
    let preset = json!({"author": {"contains": "a  b"}});
    let (opened, _view) = open_tool(
        cx,
        github_with_preset(preset.clone()),
        "github:issues",
        vec![],
    );
    let (window, tools) = (opened.window, &opened.tools);
    let sent = tools.items_params().len();
    click(cx, window, filter_chip_id("author"));
    assert_eq!(value_of(cx, window, FILTER_INPUT_ID), "a b");
    press(cx, window, "enter");
    assert_eq!(tools.items_params().len(), sent, "no read");
    assert_eq!(last_items(tools).filter, Some(preset.clone()));
    assert!(!drawn(cx, window, FILTER_EDITOR_ID), "the line closes");

    // Apply, the same.
    click(cx, window, filter_chip_id("author"));
    click(cx, window, FILTER_APPLY_ID);
    assert_eq!(tools.items_params().len(), sent, "no read");
    assert!(!drawn(cx, window, FILTER_EDITOR_ID));

    // A text that is changed (typed at the start, where the input opens) is
    // applied as typed.
    click(cx, window, filter_chip_id("author"));
    type_text(cx, window, "c ");
    press(cx, window, "enter");
    assert_eq!(tools.items_params().len(), sent + 1);
    assert_eq!(
        last_items(tools).filter,
        Some(json!({"author": {"contains": "c a b"}}))
    );
}

#[gpui_kit::test]
fn a_filter_change_starts_at_the_first_row_with_nothing_selected(cx: &mut TestAppContext) {
    // Hold 200 rows, and look at row 150, selected.
    let (opened, view) = open_tool(cx, github_status(), "github:issues", issues(0, 200));
    let (window, tools) = (opened.window, &opened.tools);
    let table = view.read_with(cx, |view, _| view.table().clone());
    table.update(cx, |table, cx| table.scroll_to_row(150, cx));
    frame(cx, window);
    click(cx, window, "table-cell-150:1");
    assert_eq!(
        view.read_with(cx, |view, cx| view.table().read(cx).selected_row()),
        Some(150)
    );
    let asked = tools.items_params().len();

    click(cx, window, filter_chip_id("status"));
    choose(cx, window, filter_item_id(1));
    assert_eq!(tools.items_params().len(), asked + 1);
    assert_eq!(last_items(tools).after, None);
    assert_eq!(
        view.read_with(cx, |view, cx| view.table().read(cx).selected_row()),
        None,
        "a start over clears the selection"
    );
    // Fewer rows than the old place: a table left there would read on.
    tools.answer_items(Ok(page(issues(200, 300), Some("t2"))));
    frame(cx, window);
    assert!(
        drawn(cx, window, "table-cell-0:1"),
        "the top of the new rows"
    );
    assert!(!drawn(cx, window, "table-cell-150:1"));
    assert_eq!(titles(cx, &view)[0], "Issue 200");
    assert_eq!(
        tools.items_params().len(),
        asked + 1,
        "no next page was read unasked"
    );
}

#[gpui_kit::test]
fn a_range_is_typed_and_what_cannot_be_read_is_said_and_never_sent(cx: &mut TestAppContext) {
    let (opened, _view) = open_tool(
        cx,
        github_with_more_filters(),
        "github:issues",
        vec![issue(7, "Crash on save")],
    );
    let (window, tools) = (opened.window, &opened.tools);
    let sent = tools.items_params().len();
    click(cx, window, filter_chip_id("comments"));
    assert_eq!(
        (
            label_of(cx, window, FILTER_INPUT_ID),
            label_of(cx, window, FILTER_MAX_INPUT_ID)
        ),
        (Some("At least".to_owned()), Some("At most".to_owned()))
    );
    assert!(focused(cx, window, FILTER_INPUT_ID));

    // A comma is not read: the line says why, and Enter applies nothing.
    type_text(cx, window, "1,5");
    assert!(disabled(cx, window, FILTER_APPLY_ID));
    assert_eq!(
        label_of(cx, window, FILTER_EDITOR_NOTE_ID).as_deref(),
        Some(COMMA_TEXT)
    );
    press(cx, window, "enter");
    assert!(drawn(cx, window, FILTER_EDITOR_ID), "still open");
    // Escape leaves the filter as it was, and gives the focus back.
    press(cx, window, "escape");
    assert!(!drawn(cx, window, FILTER_EDITOR_ID));
    assert!(focused(cx, window, filter_chip_id("comments")));
    assert_eq!(
        chip_text(cx, window, "comments").as_deref(),
        Some("Comments")
    );

    // Bounds the wrong way round, and a number with an exponent.
    click(cx, window, filter_chip_id("comments"));
    assert_eq!(
        value_of(cx, window, FILTER_INPUT_ID),
        "",
        "nothing was kept"
    );
    type_text(cx, window, "9");
    click(cx, window, FILTER_MAX_INPUT_ID);
    type_text(cx, window, "5");
    assert_eq!(
        label_of(cx, window, FILTER_EDITOR_NOTE_ID).as_deref(),
        Some(BOUNDS_CROSSED_TEXT)
    );
    press(cx, window, "enter");
    type_text(cx, window, "e9");
    assert_eq!(
        label_of(cx, window, FILTER_EDITOR_NOTE_ID).as_deref(),
        Some(NOT_A_NUMBER_TEXT)
    );
    assert!(disabled(cx, window, FILTER_APPLY_ID));
    press(cx, window, "escape");
    assert_eq!(tools.items_params().len(), sent, "nothing typed was sent");

    // Read, it is sent as the grammar's numbers.
    click(cx, window, filter_chip_id("comments"));
    type_text(cx, window, "5");
    click(cx, window, FILTER_MAX_INPUT_ID);
    type_text(cx, window, "9");
    assert!(!drawn(cx, window, FILTER_EDITOR_NOTE_ID));
    press(cx, window, "enter");
    assert_eq!(tools.items_params().len(), sent + 1);
    assert_eq!(
        last_items(tools),
        first_page(Some(
            json!({"status": ["open"], "comments": {"min": 5, "max": 9}})
        ))
    );
    assert_eq!(
        chip_text(cx, window, "comments").as_deref(),
        Some("Comments: 5 to 9")
    );
    assert!(!drawn(cx, window, FILTER_EDITOR_ID));
    click(cx, window, filter_chip_id("comments"));
    assert_eq!(
        (
            value_of(cx, window, FILTER_INPUT_ID),
            value_of(cx, window, FILTER_MAX_INPUT_ID)
        ),
        ("5".to_owned(), "9".to_owned())
    );
}

#[gpui_kit::test]
fn a_bool_takes_yes_no_or_any(cx: &mut TestAppContext) {
    let (opened, _view) = open_tool(cx, github_status(), "github:repos", vec![]);
    let (window, tools) = (opened.window, &opened.tools);
    click(cx, window, filter_chip_id("private"));
    assert_eq!(
        menu_choices(cx, window),
        [
            ("Yes".to_owned(), false),
            ("No".to_owned(), false),
            ("Any".to_owned(), true),
        ]
    );
    assert!(values_calls(tools).is_empty(), "nothing to ask for a bool");
    choose(cx, window, filter_item_id(0));
    assert_eq!(
        tools.items_params().last().unwrap().1.filter,
        Some(json!({"private": true}))
    );
    assert_eq!(
        chip_text(cx, window, "private").as_deref(),
        Some("Private: Yes")
    );
    click(cx, window, filter_chip_id("private"));
    assert_eq!(menu_choices(cx, window)[0], ("Yes".to_owned(), true));
    choose(cx, window, filter_item_id(2));
    assert_eq!(tools.items_params().last().unwrap().1.filter, None);
    assert_eq!(chip_text(cx, window, "private").as_deref(), Some("Private"));
}

#[gpui_kit::test]
fn a_menu_checks_nothing_for_a_condition_it_cannot_read(cx: &mut TestAppContext) {
    let mut status = github_status();
    for view in [&mut status.views[2], &mut status.tools[2].view] {
        view.filter = Some(json!({"private": {"maybe": true}}));
    }
    let (opened, _view) = open_tool(cx, status, "github:repos", vec![]);
    let window = opened.window;
    assert_eq!(
        chip_text(cx, window, "private"),
        Some(format!("Private: {UNREADABLE_TEXT}"))
    );
    click(cx, window, filter_chip_id("private"));
    assert_eq!(
        menu_choices(cx, window),
        [
            ("Yes".to_owned(), false),
            ("No".to_owned(), false),
            ("Any".to_owned(), false),
        ],
        "Any is not what is in effect"
    );
    // Any clears it, as Clear does.
    choose(cx, window, filter_item_id(2));
    assert_eq!(last_items(&opened.tools).filter, None);
}

#[gpui_kit::test]
fn a_date_takes_a_span(cx: &mut TestAppContext) {
    let (opened, _view) = open_tool(
        cx,
        github_with_more_filters(),
        "github:issues",
        vec![issue(7, "Crash on save")],
    );
    let (window, tools) = (opened.window, &opened.tools);
    click(cx, window, filter_chip_id("updated_at"));
    let texts: Vec<String> = menu_choices(cx, window)
        .into_iter()
        .map(|(text, _)| text)
        .collect();
    assert_eq!(
        texts,
        [
            "Last hour",
            "Last day",
            "Last 7 days",
            "Last 30 days",
            "Over an hour ago",
            "Over a day ago",
            "Over 7 days ago",
            "Over 30 days ago",
            "Any time",
        ]
    );
    assert!(menu_choices(cx, window)[8].1, "Any time, in effect");
    choose(cx, window, filter_item_id(2));
    assert_eq!(
        last_items(tools).filter,
        Some(json!({"status": ["open"], "updated_at": {"newer_than": "7d"}}))
    );
    assert_eq!(
        chip_text(cx, window, "updated_at").as_deref(),
        Some("Updated: last 7 days")
    );
    click(cx, window, filter_chip_id("updated_at"));
    assert!(menu_choices(cx, window)[2].1);
    choose(cx, window, FILTER_MENU_CLEAR_ID);
    assert_eq!(last_items(tools).filter, Some(json!({"status": ["open"]})));
}

#[gpui_kit::test]
fn chips_menus_and_the_editor_line_work_from_the_keyboard(cx: &mut TestAppContext) {
    let (opened, _view) = issues_tool(cx);
    let (window, tools) = (opened.window, &opened.tools);
    with_window(cx, window, |window, _| window.activate_window());
    frame(cx, window);

    // A menu chip opens on Enter, its choices are taken with the arrows and
    // Enter, and the focus goes back to the chip.
    tab_to(cx, window, filter_chip_id("status"));
    press(cx, window, "enter");
    assert!(menu_open(cx, window));
    let sent = tools.items_params().len();
    press(cx, window, "down");
    press(cx, window, "enter");
    assert!(!menu_open(cx, window));
    assert_eq!(tools.items_params().len(), sent + 1);
    assert_eq!(last_items(tools).filter, None, "Open unchecked: no filter");
    assert!(focused(cx, window, filter_chip_id("status")));

    // Escape closes a menu, changes nothing and gives the focus back.
    press(cx, window, "space");
    assert!(menu_open(cx, window));
    press(cx, window, "escape");
    assert!(!menu_open(cx, window));
    assert!(focused(cx, window, filter_chip_id("status")));
    assert_eq!(tools.items_params().len(), sent + 1);

    // An editor chip opens its line, whose input takes the focus; Enter
    // applies it and Escape leaves the filter as it is.
    tab_to(cx, window, filter_chip_id("author"));
    press(cx, window, "enter");
    assert!(focused(cx, window, FILTER_INPUT_ID));
    type_text(cx, window, "octo");
    press(cx, window, "enter");
    assert_eq!(
        last_items(tools).filter,
        Some(json!({"author": {"contains": "octo"}}))
    );
    assert!(focused(cx, window, filter_chip_id("author")));
    press(cx, window, "enter");
    type_text(cx, window, "cat");
    press(cx, window, "escape");
    assert!(!drawn(cx, window, FILTER_EDITOR_ID));
    assert!(focused(cx, window, filter_chip_id("author")));
    assert_eq!(tools.items_params().len(), sent + 2);
    assert_eq!(
        chip_text(cx, window, "author").as_deref(),
        Some("Author contains \"octo\"")
    );
}

#[gpui_kit::test]
fn the_values_are_asked_once_per_opening_and_a_late_answer_goes_nowhere(cx: &mut TestAppContext) {
    let (opened, view) = issues_tool(cx);
    let (window, tools) = (opened.window, &opened.tools);
    click(cx, window, filter_chip_id("labels"));
    assert_eq!(tools.values_awaited(), 1);
    press(cx, window, "escape");
    assert!(!menu_open(cx, window));
    assert_eq!(tools.values_awaited(), 0, "closing the menu drops its read");

    // Each opening asks again. The first opening's answer comes after its
    // menu closed: the menu open now does not take it.
    click(cx, window, filter_chip_id("labels"));
    assert_eq!(values_calls(tools).len(), 2);
    tools.answer_values(Ok(listed(&["stale"], false)));
    frame(cx, window);
    assert_eq!(menu_note(cx, window).as_deref(), Some("Loading…"));
    assert!(menu_choices(cx, window).is_empty());
    // A failure says so.
    tools.answer_values(Err(FakeTools::api_error(
        500,
        "internal",
        "the store failed",
    )));
    frame(cx, window);
    assert_eq!(
        menu_note(cx, window).as_deref(),
        Some("Could not load the values")
    );
    assert!(menu_choices(cx, window).is_empty());
    press(cx, window, "escape");

    // A menu whose view goes away while it waits: its answer goes nowhere.
    click(cx, window, filter_chip_id("labels"));
    assert_eq!(values_calls(tools).len(), 3);
    let weak = view.downgrade();
    drop(view);
    assert_eq!(tools.values_awaited(), 1);
    load(cx, &opened, vec![]);
    assert!(weak.upgrade().is_none(), "the view is gone");
    assert_eq!(tools.values_awaited(), 0, "and its read with it");
    tools.answer_values(Ok(listed(&["bug"], false)));
    frame(cx, window);
    assert!(!menu_open(cx, window));
}

#[gpui_kit::test]
fn values_the_daemon_never_answers_fail_after_the_command_timeout(cx: &mut TestAppContext) {
    let (opened, _view) = issues_tool(cx);
    let window = opened.window;
    opened.state.update(cx, |state, _| {
        state.set_command_timeout(Duration::from_secs(5))
    });
    click(cx, window, filter_chip_id("labels"));
    assert_eq!(menu_note(cx, window).as_deref(), Some("Loading…"));
    cx.executor().advance_clock(Duration::from_secs(5));
    frame(cx, window);
    assert_eq!(
        menu_note(cx, window).as_deref(),
        Some("Could not load the values")
    );
    assert_eq!(opened.tools.values_awaited(), 0, "given up");
}

#[gpui_kit::test]
fn offline_a_values_menu_asks_nothing_and_says_so(cx: &mut TestAppContext) {
    let opened = open_at(cx, Connection::Reconnecting);
    load(cx, &opened, vec![github_status()]);
    click(cx, opened.window, tool_button_id("github:issues"));
    click(cx, opened.window, filter_chip_id("labels"));
    assert!(values_calls(&opened.tools).is_empty());
    assert_eq!(
        menu_note(cx, opened.window).as_deref(),
        Some("Not connected to the daemon")
    );
    // The declared values of an enum are offered all the same.
    press(cx, opened.window, "escape");
    click(cx, opened.window, filter_chip_id("status"));
    assert_eq!(menu_choices(cx, opened.window).len(), 3);
    assert!(values_calls(&opened.tools).is_empty());
}

#[gpui_kit::test]
fn a_menus_values_are_cleaned_bounded_and_at_most_fifty_are_chosen(cx: &mut TestAppContext) {
    let chosen: Vec<String> = (0..MAX_CHOSEN).map(|n| format!("l{n:03}")).collect();
    let (opened, _view) = open_tool(
        cx,
        github_with_preset(json!({"labels": chosen})),
        "github:issues",
        vec![],
    );
    let (window, tools) = (opened.window, &opened.tools);
    assert_eq!(
        chip_text(cx, window, "labels").as_deref(),
        Some("Labels: l000, l001, l002 and 47 more")
    );
    click(cx, window, filter_chip_id("labels"));
    let long = "x".repeat(1_000);
    let mut values: Vec<String> = vec!["bug\n\u{202e}fix".into(), long.clone()];
    values.extend((0..1_000).map(|n| format!("l{n:03}")));
    tools.answer_values(Ok(ValuesPage {
        values,
        more: false,
    }));
    frame(cx, window);
    let choices = menu_choices(cx, window);
    // The first 200 of the daemon's, but the one over 128 characters, which
    // a condition does not take.
    assert_eq!(choices.len(), MAX_MENU_VALUES - 1);
    assert_eq!(choices[0], ("bug fix".to_owned(), false));
    assert!(choices.iter().all(|(text, _)| !text.starts_with("xxx")));
    // The fifty chosen are checked; with fifty, no other can be, and the menu
    // says so.
    assert_eq!(choices[1], ("l000".to_owned(), true));
    assert_eq!(choices[50], ("l049".to_owned(), true));
    assert_eq!(choices[51], ("l050".to_owned(), false));
    assert_eq!(
        menu_note(cx, window).as_deref(),
        Some("More values are not listed.")
    );
    with_window(cx, window, |window, _| {
        let menu = window.within("popup-menu");
        let full = menu.find(FILTER_MENU_FULL_ID);
        assert_eq!(full.label(), Some(CHOSEN_FULL_TEXT));
        assert_eq!(full.role(), Some(Role::Status));
        assert_eq!(menu.find(FILTER_MENU_NOTE_ID).role(), Some(Role::Status));
    });
    let asked = tools.items_params().len();
    choose(cx, window, filter_item_id(0));
    assert!(
        menu_open(cx, window),
        "a fifty-first value cannot be chosen"
    );
    assert_eq!(tools.items_params().len(), asked);
    // One unchecked: another can be chosen, and is sent as the daemon
    // wrote it.
    choose(cx, window, filter_item_id(1));
    let sent = last_items(tools).filter.unwrap();
    assert_eq!(sent["labels"].as_array().unwrap().len(), MAX_CHOSEN - 1);
    assert_eq!(sent["labels"][0], "l001");
    click(cx, window, filter_chip_id("labels"));
    tools.answer_values(Ok(listed(&["bug\n\u{202e}fix"], false)));
    frame(cx, window);
    assert!(
        with_window(cx, window, |window, _| window
            .within("popup-menu")
            .try_find(FILTER_MENU_FULL_ID))
        .is_none(),
        "forty-nine chosen: nothing to say"
    );
    choose(cx, window, filter_item_id(0));
    let sent = last_items(tools).filter.unwrap();
    assert_eq!(sent["labels"].as_array().unwrap().len(), MAX_CHOSEN);
    assert_eq!(sent["labels"][MAX_CHOSEN - 1], "bug\n\u{202e}fix");
}

#[gpui_kit::test]
fn a_preset_this_app_cannot_read_is_sent_as_it_is_and_can_be_cleared(cx: &mut TestAppContext) {
    let preset = json!({"status": {"any": ["open"]}});
    let (opened, _view) = open_tool(
        cx,
        github_with_preset(preset.clone()),
        "github:issues",
        vec![],
    );
    let (window, tools) = (opened.window, &opened.tools);
    assert_eq!(tools.items_params()[0].1, first_page(Some(preset.clone())));
    assert_eq!(
        chip_text(cx, window, "status"),
        Some(format!("Status: {UNREADABLE_TEXT}"))
    );
    click(cx, window, filter_chip_id("status"));
    assert!(
        menu_choices(cx, window).iter().all(|(_, checked)| !checked),
        "nothing it could mean is checked"
    );
    choose(cx, window, FILTER_MENU_CLEAR_ID);
    assert_eq!(last_items(tools), first_page(None));
    assert_eq!(chip_text(cx, window, "status").as_deref(), Some("Status"));
    click(cx, window, RESET_FILTERS_ID);
    assert_eq!(last_items(tools), first_page(Some(preset)));
}

#[gpui_kit::test]
fn thirty_offered_filters_take_one_line_that_scrolls_in_the_smallest_bottom_pane(
    cx: &mut TestAppContext,
) {
    let mut status = github_status();
    let resource = &mut status.resources[2];
    let keys: Vec<String> = (0..30).map(|n| format!("f{n:02}")).collect();
    for (n, key) in keys.iter().enumerate() {
        let label = if n == 0 {
            "A very long label ".repeat(30)
        } else {
            format!("Field {n:02}")
        };
        resource.fields.push(FieldInfo {
            key: key.clone(),
            label,
            ty: "text".into(),
            role: None,
            sortable: false,
            filterable: true,
            values: Vec::new(),
            to: None,
            parent: false,
        });
    }
    for view in [&mut status.views[0], &mut status.tools[1].view] {
        view.filters = keys.clone();
        view.filter = None;
    }
    let (opened, _view) = open_tool(cx, status, "github:issues", vec![issue(7, "Crash on save")]);
    let window = opened.window;
    // The bottom pane at its smallest.
    let (from, bottom) = with_window(cx, window, |window, _| {
        (
            window.find(BOTTOM_PANE_RESIZE_ID).bounds().center(),
            window.find(BOTTOM_PANE_ID).bounds().bottom(),
        )
    });
    cx.update_window(window.into(), |_, window, cx| {
        window.drag(from, point(from.x, bottom + px(200.)), cx)
    })
    .unwrap();
    frame(cx, window);

    with_window(cx, window, |window, _| {
        let pane = window.find(BOTTOM_PANE_ID).bounds();
        assert_eq!(pane.size.height, MIN_BOTTOM_PANE_HEIGHT);
        let bar = window.find(FILTER_BAR_ID).bounds();
        let line = window.find(FILTER_CHIPS_ID).bounds();
        let first = window.find(filter_chip_id("f00")).bounds();
        for key in &keys {
            let chip = window.find(filter_chip_id(key)).bounds();
            assert_eq!(chip.top(), first.top(), "{key} is on the one line");
            assert!(chip.size.width <= px(240.), "{key}: {chip:?}");
        }
        assert!(
            window.find(filter_chip_id("f29")).bounds().left() > line.right(),
            "the line runs past what is in view"
        );
        assert!(bar.size.height <= first.size.height + px(12.), "{bar:?}");
        let table = window.find(TOOL_TABLE_ID).bounds();
        assert!(table.top() >= bar.bottom());
        assert!(
            table.top() < pane.bottom() && table.size.height > px(0.),
            "{table:?}"
        );
    });

    // The focus scrolls the line to the chip it reaches.
    with_window(cx, window, |window, _| window.activate_window());
    tab_to(cx, window, filter_chip_id("f29"));
    frame(cx, window);
    with_window(cx, window, |window, _| {
        let line = window.find(FILTER_CHIPS_ID).bounds();
        let chip = window.find(filter_chip_id("f29")).bounds();
        assert!(
            chip.left() >= line.left() && chip.right() <= line.right() + px(1.),
            "{chip:?} in {line:?}"
        );
    });
}

/// What the open Sort menu holds for the Issues view, the view's own sort
/// checked when `own`, else Comments, ascending.
fn issue_sorts(own: bool) -> Vec<(String, bool)> {
    [
        ("Title, descending", false),
        ("Title, ascending", false),
        ("Comments, descending", false),
        ("Comments, ascending", !own),
        ("Updated, descending", false),
        ("Updated, ascending", false),
        ("The view's own sort (Updated, descending)", own),
    ]
    .into_iter()
    .map(|(text, checked)| (text.to_owned(), checked))
    .collect()
}

#[gpui_kit::test]
fn the_sort_menu_sets_a_sort_from_the_keyboard_through_the_headers_path(cx: &mut TestAppContext) {
    let (opened, _view) = issues_tool(cx);
    let (window, tools) = (opened.window, &opened.tools);
    with_window(cx, window, |window, _| window.activate_window());
    frame(cx, window);
    let preset = || Some(json!({"status": ["open"]}));
    let own = "Sort: Updated, descending (the view's own sort)";

    // Tab reaches Sort after the chips (Reset filters is not drawn: the
    // preset is in effect), at the end of their line.
    tab_to(cx, window, filter_chip_id("repository"));
    press(cx, window, "tab");
    assert!(focused(cx, window, SORT_BUTTON_ID));
    assert_eq!(label_of(cx, window, SORT_BUTTON_ID).as_deref(), Some(own));
    with_window(cx, window, |window, _| {
        let line = window.find(FILTER_CHIPS_ID).bounds();
        let sort = window.find(SORT_BUTTON_ID).bounds();
        assert!(sort.left() >= line.right(), "{sort:?} after {line:?}");
        assert!(sort.top() < line.bottom() && line.top() < sort.bottom());
    });

    // Enter opens the menu: each way of each sortable column, then the
    // view's own, which is checked.
    press(cx, window, "enter");
    assert!(menu_open(cx, window));
    assert_eq!(sort_choices(cx, window), issue_sorts(true));
    with_window(cx, window, |window, _| {
        let menu = window.within("popup-menu");
        assert_eq!(menu.find_all_by_role(Role::MenuItem).len(), 7);
    });

    // Down four times, to Comments, ascending, and Enter: the first page
    // sorted that way is asked at once, the menu closes and the focus is
    // back on Sort, which says the sort.
    let sent = tools.items_params().len();
    for _ in 0..4 {
        press(cx, window, "down");
    }
    press(cx, window, "enter");
    assert_eq!(tools.items_params().len(), sent + 1);
    assert_eq!(
        last_items(tools),
        PluginItemsParams {
            sort: Some("comments:asc".into()),
            ..first_page(preset())
        }
    );
    assert!(!menu_open(cx, window));
    assert!(focused(cx, window, SORT_BUTTON_ID));
    assert_eq!(
        label_of(cx, window, SORT_BUTTON_ID).as_deref(),
        Some("Sort: Comments, ascending")
    );
    tools.answer_items(Ok(page(issues(7, 9), None)));
    frame(cx, window);

    // The kit's headers took the menu's sort: a click on the Comments
    // header now goes on from ascending, back to the view's own sort.
    click(cx, window, ("icon-sort", 5usize));
    assert_eq!(tools.items_params().len(), sent + 2);
    assert_eq!(last_items(tools), first_page(preset()));
    assert_eq!(label_of(cx, window, SORT_BUTTON_ID).as_deref(), Some(own));
    tools.answer_items(Ok(page(issues(7, 9), None)));
    frame(cx, window);

    // The menu again, which says what the header set; its last entry, the
    // view's own sort, is the one in effect: choosing it asks nothing.
    tab_to(cx, window, SORT_BUTTON_ID.into());
    press(cx, window, "enter");
    assert_eq!(sort_choices(cx, window), issue_sorts(true));
    for _ in 0..7 {
        press(cx, window, "down");
    }
    press(cx, window, "enter");
    assert!(!menu_open(cx, window));
    assert_eq!(tools.items_params().len(), sent + 2, "asks nothing");
    assert_eq!(label_of(cx, window, SORT_BUTTON_ID).as_deref(), Some(own));

    // Space opens it, Escape closes it: nothing more is asked, and the
    // focus is back on Sort.
    press(cx, window, "space");
    assert!(menu_open(cx, window));
    press(cx, window, "escape");
    assert!(!menu_open(cx, window));
    assert!(focused(cx, window, SORT_BUTTON_ID));
    assert_eq!(tools.items_params().len(), sent + 2);
}

#[gpui_kit::test]
fn the_sort_menus_column_labels_are_cleaned_bounded_and_on_one_line(cx: &mut TestAppContext) {
    let mut status = github_status();
    for field in &mut status.resources[2].fields {
        if field.key == "comments" {
            field.label = format!("Comments\u{202e}\n{}", "x".repeat(300));
        }
    }
    let (opened, _view) = open_tool(cx, status, "github:issues", vec![issue(7, "Crash on save")]);
    let window = opened.window;
    click(cx, window, SORT_BUTTON_ID);
    let choices = sort_choices(cx, window);
    let shown = format!("Comments {}…", "x".repeat(118));
    assert_eq!(shown.chars().count(), 128);
    assert_eq!(choices[2].0, format!("{shown}, descending"));
    assert_eq!(choices[3].0, format!("{shown}, ascending"));
    // The menu at most 320 px wide, and the long entry drawn inside its
    // item (cut there, with an ellipsis), on one line as a short one is.
    with_window(cx, window, |window, _| {
        let popup = window.find("popup-menu").bounds();
        assert!(popup.size.width <= px(320.), "{popup:?}");
        let menu = window.within("popup-menu");
        let items = menu.find_all_by_role(Role::MenuItem);
        let long = menu.find(sort_item_id(2));
        let item = items
            .iter()
            .find(|item| long.path().starts_with(item.path()))
            .expect("each entry is a menu item")
            .bounds();
        let (long, short) = (long.bounds(), menu.find(sort_item_id(0)).bounds());
        assert!(
            long.left() >= item.left() && long.right() <= item.right(),
            "{long:?} in {item:?}"
        );
        assert_eq!(long.size.height, short.size.height, "one line, cut");
    });
    // Chosen, the button's name holds the label as the menu shows it.
    choose(cx, window, sort_item_id(3));
    assert_eq!(
        label_of(cx, window, SORT_BUTTON_ID),
        Some(format!("Sort: {shown}, ascending"))
    );
}

// At a larger text scale the kit's paddings, its check and its gap grow
// with the text: a long entry is still cut inside its item.
#[gpui_kit::test]
fn a_long_sort_entry_stays_inside_its_item_at_a_larger_text_scale(cx: &mut TestAppContext) {
    let mut status = github_status();
    for field in &mut status.resources[2].fields {
        if field.key == "comments" {
            field.label = format!("Comments {}", "x".repeat(300));
        }
    }
    let (opened, _view) = open_tool(cx, status, "github:issues", vec![issue(7, "Crash on save")]);
    let window = opened.window;
    opened.state.update(cx, |state, cx| {
        let mut settings = state.appearance_settings().clone();
        settings.text_scale = 1.5;
        state.set_appearance(settings, cx);
    });
    frame(cx, window);
    with_window(cx, window, |window, _| {
        assert_eq!(
            window.rem_size(),
            px(24.),
            "the text scale reached the window"
        );
    });
    click(cx, window, SORT_BUTTON_ID);
    with_window(cx, window, |window, _| {
        let popup = window.find("popup-menu").bounds();
        assert!(popup.size.width <= px(320.), "{popup:?}");
        let menu = window.within("popup-menu");
        let items = menu.find_all_by_role(Role::MenuItem);
        for ix in [2, 3] {
            let long = menu.find(sort_item_id(ix));
            let item = items
                .iter()
                .find(|item| long.path().starts_with(item.path()))
                .expect("each entry is a menu item")
                .bounds();
            let long = long.bounds();
            assert!(
                long.left() >= item.left() && long.right() <= item.right(),
                "{ix}: {long:?} in {item:?}"
            );
            assert!(item.right() <= popup.right(), "{ix}: {item:?} in {popup:?}");
        }
    });
}

#[gpui_kit::test]
fn a_view_without_filters_draws_only_its_sort(cx: &mut TestAppContext) {
    let mut status = github_status();
    for view in [&mut status.views[2], &mut status.tools[2].view] {
        view.filters.clear();
    }
    let (opened, _view) = open_tool(cx, status.clone(), "github:repos", vec![]);
    let window = opened.window;
    let own = "Sort: Updated, descending (the view's own sort)";

    // Title and Stars are sortable: the bar is drawn with Sort alone.
    assert!(drawn(cx, window, FILTER_BAR_ID));
    assert!(!drawn(cx, window, RESET_FILTERS_ID));
    // Its name and its tooltip (the button's description) say the sort.
    with_window(cx, window, |window, _| {
        let buttons = window.within(FILTER_BAR_ID).find_all_by_role(Role::Button);
        assert_eq!(buttons.len(), 1);
        assert_eq!(buttons[0].label(), Some(own));
        assert_eq!(window.find(SORT_BUTTON_ID).description(), Some(own));
    });

    // With no sortable column either: no Sort, and no bar.
    for view in [&mut status.views[2], &mut status.tools[2].view] {
        view.columns = vec!["default_branch".into(), "url".into()];
    }
    load(cx, &opened, vec![status]);
    let view = tool_view(cx, &opened, "github:repos").expect("the tool's view is alive");
    let columns = view.read_with(cx, |view, cx| view.table().read(cx).dump(cx).0);
    assert_eq!(columns, ["Default branch", "URL"]);
    assert!(!drawn(cx, window, SORT_BUTTON_ID));
    assert!(!drawn(cx, window, FILTER_BAR_ID));
}
