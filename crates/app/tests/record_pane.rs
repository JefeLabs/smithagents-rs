//! Headless checks of a selected record's detail in the right pane: a row
//! selected with the mouse or the keys (a child row too) shows its record in
//! the right dock's Record panel, with the fields of its resource; "Other
//! fields" starts collapsed; a newer copy of the record follows, and only of
//! the same record; a link opens only the web address it shows, through the
//! one opener (the headless platform records what it is asked to open and
//! opens nothing); the detail goes when its tool goes; a megabyte of text
//! never widens the pane; and the panel's name is in the saved layout.
//!
//! Every shell here is offline, its tool commands a [`FakeTools`] and its
//! clock fixed at noon UTC; the GitHub plugin's records changed at
//! `ITEM_TIME`, 9:00 AM.
//!
//! Kit names are imported one by one: with `test-support` on, a glob import
//! would bring in GPUI's `test` attribute and shadow the built-in `#[test]`.

mod common;

use std::rc::Rc;

use chrono::{DateTime, TimeDelta};
use common::tools::{github_status, item, page, right_tool_status, with_state, FakeTools};
use common::ui::open_shell_options;
use gpui_kit::base::Root;
use gpui_kit::component::dock::DockPlacement;
use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{
    AppContext as _, ElementId, Entity, Focusable as _, Role, TestAppContext, WindowHandle,
};
use serde_json::{json, Value};
use smithagents_app::layout_store::{saved_dock, LayoutStore};
use smithagents_app::model::{Action, Connection};
use smithagents_app::shell::{Shell, ShellOptions, RECORD_PANEL};
use smithagents_app::shell_state::{Clock, RightView, SelectedRecord, ShellState};
use smithagents_app::tools_vm::tool_button_id;
use smithagents_app::views::rail::RailEntry;
use smithagents_app::views::record_pane::{
    record_field_id, record_link_id, RECORD_OTHER_ID, RECORD_OTHER_TEXT_ID, RECORD_PANE_ID,
    RECORD_TITLE_ID,
};
use smithagents_app::views::settings::SETTINGS_TITLE_ID;
use smithagents_app::views::tool_table::disclosure_id;
use smithagents_app::views::tool_view::{ToolView, TOOL_TITLE_ID};
use smithagents_core::event::{Event, EventKind};
use smithagents_core::plugin::{FieldInfo, PluginState, PluginStatus, ResourceItem};

const NOW: &str = "2026-11-29T12:00:00Z";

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

struct Opened {
    window: WindowHandle<Root>,
    shell: Entity<Shell>,
    state: Entity<ShellState>,
    tools: Rc<FakeTools>,
}

fn fixed_clock() -> Clock {
    Rc::new(|| DateTime::parse_from_rfc3339(NOW).unwrap())
}

/// An offline shell from `options` in a 1200x800 window, connected, its
/// tool commands [`Opened::tools`] and its clock at [`NOW`].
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

fn open_tool(cx: &mut TestAppContext, opened: &Opened, id: &str) -> Entity<ToolView> {
    click(cx, opened.window, tool_button_id(id));
    opened
        .shell
        .read_with(cx, |shell, cx| shell.tool_view(id, cx))
        .expect("the tool's view is alive")
}

/// A shell whose daemon lists `status`, with the tool `id` open.
fn tool_of(cx: &mut TestAppContext, status: PluginStatus, id: &str) -> (Opened, Entity<ToolView>) {
    let opened = open_with(cx, ShellOptions::default());
    load(cx, &opened, vec![status]);
    let view = open_tool(cx, &opened, id);
    (opened, view)
}

fn right_view(cx: &mut TestAppContext, opened: &Opened) -> RightView {
    opened.state.read_with(cx, |state, _| state.right_view())
}

fn right_dock_open(cx: &mut TestAppContext, opened: &Opened) -> bool {
    let dock = opened.shell.read_with(cx, |shell, _| shell.dock().clone());
    dock.read_with(cx, |dock, _| dock.is_dock_open(DockPlacement::Right))
}

fn selected(cx: &mut TestAppContext, opened: &Opened) -> Option<SelectedRecord> {
    opened
        .state
        .read_with(cx, |state, _| state.selected_record().cloned())
}

fn selected_row(cx: &mut TestAppContext, view: &Entity<ToolView>) -> Option<usize> {
    view.read_with(cx, |view, cx| view.table().read(cx).selected_row())
}

fn title(cx: &mut TestAppContext, opened: &Opened) -> Option<String> {
    label_of(cx, opened.window, RECORD_TITLE_ID)
}

/// An issue of `octo/alpha` with one field the resource does not declare.
fn issue(n: u64, title: &str) -> ResourceItem {
    item(
        &format!("github.com/octo/alpha#{n}"),
        title,
        json!({
            "repository": "github.com/octo/alpha",
            "reference": format!("#{n}"),
            "status": "open",
            "author": "octo",
            "comments": n,
            "node_id": format!("MDU6{n}"),
        }),
    )
}

#[gpui_kit::test]
fn selecting_a_row_shows_its_detail_in_the_right_pane(cx: &mut TestAppContext) {
    let (opened, view) = tool_of(cx, github_status(), "github:issues");
    let (window, tools) = (opened.window, opened.tools.clone());
    tools.answer_items(Ok(page(
        vec![issue(7, "Crash on save"), issue(8, "Slow start")],
        None,
    )));
    frame(cx, window);
    assert_eq!(
        right_view(cx, &opened),
        RightView::Entry(RailEntry::Settings)
    );
    assert!(!drawn(cx, window, RECORD_TITLE_ID));

    click(cx, window, "table-cell-1:1");
    assert_eq!(selected_row(cx, &view), Some(1));
    assert!(right_dock_open(cx, &opened));
    assert_eq!(right_view(cx, &opened), RightView::Record);
    assert_eq!(title(cx, &opened).as_deref(), Some("Slow start"));
    with_window(cx, window, |window, _| {
        assert_eq!(window.find(RECORD_TITLE_ID).role(), Some(Role::Heading));
        let status = window.find(record_field_id("status"));
        assert_eq!(status.label(), Some("Status: Open"));
        assert_eq!(status.role(), Some(Role::Group));
        assert!(window.try_find(SETTINGS_TITLE_ID).is_none(), "in its place");
        assert!(window.find_all_by_role(Role::Tab).is_empty(), "no tab bar");
        // Declared fields in their order, then URL and Updated.
        let tops: Vec<_> = ["reference", "status", "author", "comments", "updated_at"]
            .into_iter()
            .map(|key| window.find(record_field_id(key)).bounds().top())
            .collect();
        assert!(tops.windows(2).all(|pair| pair[0] < pair[1]), "{tops:?}");
        assert_eq!(
            window.find(record_field_id("updated_at")).label(),
            Some("Updated: Nov 29, 2026, 9:00 AM")
        );
    });
    assert_eq!(
        selected(cx, &opened),
        Some(SelectedRecord {
            tool_id: "github:issues".into(),
            plugin_id: "github".into(),
            resource: "issue".into(),
            item: issue(8, "Slow start"),
        })
    );

    // Other fields starts collapsed; a click opens it.
    let expanded = |cx: &mut TestAppContext| {
        with_window(cx, window, |window, _| {
            window.find(RECORD_OTHER_ID).expanded()
        })
    };
    assert_eq!(
        label_of(cx, window, RECORD_OTHER_ID).as_deref(),
        Some("Other fields")
    );
    assert_eq!(expanded(cx), Some(false));
    assert!(!drawn(cx, window, RECORD_OTHER_TEXT_ID));
    click(cx, window, RECORD_OTHER_ID);
    assert_eq!(expanded(cx), Some(true));
    let other = label_of(cx, window, RECORD_OTHER_TEXT_ID).unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(&other).unwrap(),
        json!({"node_id": "MDU68"})
    );

    // A refresh that answers #8 with another title: the heading follows, and
    // Other fields stays open on the same record.
    load(cx, &opened, vec![github_status()]);
    let mut newer = issue(8, "Slow start, fixed");
    newer.synced_at += TimeDelta::minutes(5);
    tools.answer_items(Ok(page(
        vec![issue(7, "Crash on save"), newer.clone()],
        None,
    )));
    frame(cx, window);
    assert_eq!(title(cx, &opened).as_deref(), Some("Slow start, fixed"));
    assert_eq!(selected(cx, &opened).unwrap().item, newer);
    assert_eq!(expanded(cx), Some(true));
    assert_eq!(right_view(cx, &opened), RightView::Record);

    // Another record starts collapsed again.
    click(cx, window, "table-cell-0:1");
    assert_eq!(title(cx, &opened).as_deref(), Some("Crash on save"));
    assert_eq!(expanded(cx), Some(false));

    // Clicking the Settings entry shows Settings.
    click(cx, window, RailEntry::Settings.element_id());
    assert_eq!(
        right_view(cx, &opened),
        RightView::Entry(RailEntry::Settings)
    );
    assert!(drawn(cx, window, SETTINGS_TITLE_ID));
    assert!(!drawn(cx, window, RECORD_TITLE_ID));
    assert!(right_dock_open(cx, &opened));
}

#[gpui_kit::test]
fn the_table_keeping_its_selection_on_a_record_that_moved_shows_nothing(cx: &mut TestAppContext) {
    let (opened, view) = tool_of(cx, github_status(), "github:issues");
    let (window, tools) = (opened.window, opened.tools.clone());
    tools.answer_items(Ok(page(
        vec![issue(7, "Crash on save"), issue(8, "Slow start")],
        None,
    )));
    frame(cx, window);
    click(cx, window, "table-cell-1:1");
    click(cx, window, RailEntry::Settings.element_id());
    assert_eq!(
        right_view(cx, &opened),
        RightView::Entry(RailEntry::Settings)
    );

    // A refresh puts a record above #8: the table's selection moves with
    // it, and the right pane stays on Settings.
    load(cx, &opened, vec![github_status()]);
    tools.answer_items(Ok(page(
        vec![
            issue(9, "New"),
            issue(7, "Crash on save"),
            issue(8, "Slow start"),
        ],
        None,
    )));
    frame(cx, window);
    assert_eq!(selected_row(cx, &view), Some(2));
    assert_eq!(
        right_view(cx, &opened),
        RightView::Entry(RailEntry::Settings)
    );
    assert!(drawn(cx, window, SETTINGS_TITLE_ID));
    assert_eq!(selected(cx, &opened).unwrap().item.title, "Slow start");

    // The person selecting it again shows it.
    click(cx, window, "table-cell-2:1");
    assert_eq!(right_view(cx, &opened), RightView::Record);
    assert_eq!(title(cx, &opened).as_deref(), Some("Slow start"));
}

#[gpui_kit::test]
fn a_child_rows_detail_uses_the_childrens_fields(cx: &mut TestAppContext) {
    let (opened, _view) = tool_of(cx, github_status(), "github:repos");
    let (window, tools) = (opened.window, opened.tools.clone());
    let alpha = item(
        "github.com/octo/alpha",
        "octo/alpha",
        json!({"repository": "octo/alpha", "default_branch": "main", "stars": 5}),
    );
    tools.answer_items(Ok(page(vec![alpha], None)));
    frame(cx, window);
    click(cx, window, disclosure_id(0));
    let main = item(
        "github.com/octo/alpha@main",
        "main",
        json!({"repository": "github.com/octo/alpha", "protected": true, "commit": "abc1234"}),
    );
    tools.answer_items(Ok(page(vec![main.clone()], None)));
    frame(cx, window);

    click(cx, window, "table-cell-1:1");
    assert_eq!(title(cx, &opened).as_deref(), Some("main"));
    assert_eq!(
        label_of(cx, window, record_field_id("protected")).as_deref(),
        Some("Protected: Yes")
    );
    assert_eq!(
        label_of(cx, window, record_field_id("commit")).as_deref(),
        Some("Commit: abc1234")
    );
    let record = selected(cx, &opened).unwrap();
    assert_eq!(record.resource, "branch");
    assert_eq!(record.tool_id, "github:repos");
    assert_eq!(record.item, main);
    assert!(
        !drawn(cx, window, RECORD_OTHER_ID),
        "every field is declared"
    );

    // A click on the repository's row shows the repository.
    click(cx, window, "table-cell-0:1");
    assert_eq!(title(cx, &opened).as_deref(), Some("octo/alpha"));
    assert_eq!(selected(cx, &opened).unwrap().resource, "repository");
    assert_eq!(
        label_of(cx, window, record_field_id("stars")).as_deref(),
        Some("Stars: 5")
    );
}

/// The GitHub plugin, its issues with a `link` field `homepage`.
fn github_with_a_link() -> PluginStatus {
    let mut status = github_status();
    let issue = status
        .resources
        .iter_mut()
        .find(|r| r.kind == "issue")
        .unwrap();
    issue.fields.push(FieldInfo {
        key: "homepage".into(),
        label: "Homepage".into(),
        ty: "link".into(),
        role: None,
        sortable: false,
        filterable: false,
        values: Vec::new(),
        to: None,
        parent: false,
    });
    status
}

/// Issue `#n` whose `url` and `homepage` are `address` and whose author is
/// a text that holds a web address.
fn linked(n: u64, address: &str) -> ResourceItem {
    let mut it = item(
        &format!("github.com/octo/alpha#{n}"),
        &format!("Issue {n}"),
        json!({"homepage": address, "author": "https://octo.example/"}),
    );
    it.url = Some(address.into());
    it
}

#[gpui_kit::test]
fn a_link_opens_only_the_web_address_it_shows(cx: &mut TestAppContext) {
    let (opened, _view) = tool_of(cx, github_with_a_link(), "github:issues");
    let (window, tools) = (opened.window, opened.tools.clone());
    let refused = [
        "javascript:alert(1)",
        "file:///etc/hosts",
        "https://g\u{456}thub.com/octo",
        "https://github.com%2Eevil.example/",
    ];
    let web = "https://github.com/octo/alpha/issues/9";
    let mut rows: Vec<ResourceItem> = refused
        .iter()
        .enumerate()
        .map(|(n, address)| linked(n as u64, address))
        .collect();
    rows.push(linked(9, web));
    tools.answer_items(Ok(page(rows, None)));
    frame(cx, window);

    for (row, address) in refused.iter().enumerate() {
        click(cx, window, format!("table-cell-{row}:1"));
        assert_eq!(title(cx, &opened), Some(format!("Issue {row}")));
        for key in ["url", "homepage"] {
            assert!(
                !drawn(cx, window, record_link_id(key)),
                "{address} is not a link"
            );
            // Offered as text, and a click on it opens nothing.
            let shown = label_of(cx, window, record_field_id(key)).unwrap();
            assert!(shown.ends_with(address), "{shown}");
            click(cx, window, record_field_id(key));
        }
        assert_eq!(cx.opened_url(), None, "{address}");
    }
    assert!(!drawn(cx, window, record_link_id("author")));

    click(cx, window, "table-cell-4:1");
    for key in ["homepage", "url"] {
        with_window(cx, window, |window, _| {
            let link = window.find(record_link_id(key));
            assert_eq!(link.role(), Some(Role::Link));
            assert_eq!(link.label(), Some(web), "what it shows is what opens");
        });
    }
    assert!(
        !drawn(cx, window, record_link_id("author")),
        "a text is not a link"
    );
    click(cx, window, record_link_id("url"));
    assert_eq!(cx.opened_url().as_deref(), Some(web));
}

/// Tab until `id` has the keyboard focus.
fn tab_to(cx: &mut TestAppContext, window: WindowHandle<Root>, id: ElementId) {
    for _ in 0..200 {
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

#[gpui_kit::test]
fn a_link_and_other_fields_work_from_the_keyboard(cx: &mut TestAppContext) {
    let (opened, _view) = tool_of(cx, github_with_a_link(), "github:issues");
    let (window, tools) = (opened.window, opened.tools.clone());
    with_window(cx, window, |window, _| window.activate_window());
    let web = "https://github.com/octo/alpha/issues/9";
    let mut it = linked(9, web);
    it.fields["node_id"] = json!("MDU69");
    tools.answer_items(Ok(page(vec![it], None)));
    frame(cx, window);
    click(cx, window, "table-cell-0:1");
    assert_eq!(title(cx, &opened).as_deref(), Some("Issue 9"));

    // Tab reaches the link, and Enter opens what it shows.
    tab_to(cx, window, record_link_id("url"));
    assert_eq!(cx.opened_url(), None);
    press(cx, window, "enter");
    assert_eq!(cx.opened_url().as_deref(), Some(web));

    // Tab reaches Other fields, and Enter opens it, and closes it again.
    tab_to(cx, window, RECORD_OTHER_ID.into());
    assert!(!drawn(cx, window, RECORD_OTHER_TEXT_ID));
    press(cx, window, "enter");
    assert!(drawn(cx, window, RECORD_OTHER_TEXT_ID));
    assert_eq!(
        with_window(cx, window, |window, _| window
            .find(RECORD_OTHER_ID)
            .expanded()),
        Some(true)
    );
    press(cx, window, "enter");
    assert!(!drawn(cx, window, RECORD_OTHER_TEXT_ID));
}

#[gpui_kit::test]
fn a_click_on_the_selected_row_keeps_it_and_shows_its_detail_again(cx: &mut TestAppContext) {
    let (opened, view) = tool_of(cx, github_status(), "github:issues");
    let (window, tools) = (opened.window, opened.tools.clone());
    tools.answer_items(Ok(page(vec![issue(1, "One"), issue(2, "Two")], None)));
    frame(cx, window);
    click(cx, window, "table-cell-1:1");
    assert_eq!(title(cx, &opened).as_deref(), Some("Two"));

    click(cx, window, "table-cell-1:1");
    assert_eq!(selected_row(cx, &view), Some(1), "still selected");
    assert_eq!(title(cx, &opened).as_deref(), Some("Two"));
    assert_eq!(right_view(cx, &opened), RightView::Record);

    // With Settings back in the right pane, the selected row's click shows
    // its detail there again.
    click(cx, window, RailEntry::Settings.element_id());
    assert_eq!(
        right_view(cx, &opened),
        RightView::Entry(RailEntry::Settings)
    );
    click(cx, window, "table-cell-1:1");
    assert_eq!(selected_row(cx, &view), Some(1));
    assert_eq!(right_view(cx, &opened), RightView::Record);
    assert_eq!(title(cx, &opened).as_deref(), Some("Two"));
}

#[gpui_kit::test]
fn the_keys_move_the_selection_and_the_detail_follows_with_the_focus_in_the_table(
    cx: &mut TestAppContext,
) {
    let (opened, view) = tool_of(cx, github_status(), "github:issues");
    let (window, tools) = (opened.window, opened.tools.clone());
    with_window(cx, window, |window, _| window.activate_window());
    tools.answer_items(Ok(page(
        vec![issue(1, "One"), issue(2, "Two"), issue(3, "Three")],
        None,
    )));
    frame(cx, window);
    let table = view.read_with(cx, |view, _| view.table().clone());
    let table_has_focus = |cx: &mut TestAppContext| {
        with_window(cx, window, |window, cx| {
            table.read(cx).focus_handle(cx).contains_focused(window, cx)
        })
    };

    click(cx, window, "table-cell-0:1");
    assert_eq!(title(cx, &opened).as_deref(), Some("One"));
    assert!(
        table_has_focus(cx),
        "the click leaves the focus in the table"
    );
    press(cx, window, "down");
    assert_eq!(selected_row(cx, &view), Some(1));
    assert_eq!(title(cx, &opened).as_deref(), Some("Two"));
    assert!(table_has_focus(cx));
    press(cx, window, "down");
    assert_eq!(title(cx, &opened).as_deref(), Some("Three"));
    press(cx, window, "up");
    assert_eq!(title(cx, &opened).as_deref(), Some("Two"));
    assert!(table_has_focus(cx));
    assert_eq!(right_view(cx, &opened), RightView::Record);
}

#[gpui_kit::test]
fn a_right_tools_record_shows_in_its_place_and_takes_the_focus(cx: &mut TestAppContext) {
    let (opened, view) = tool_of(cx, right_tool_status(), "notes:recent");
    let (window, tools) = (opened.window, opened.tools.clone());
    with_window(cx, window, |window, _| window.activate_window());
    let note = item("note-1", "A note", json!({"text": "Remember the milk."}));
    tools.answer_items(Ok(page(vec![note.clone()], None)));
    frame(cx, window);
    assert_eq!(
        label_of(cx, window, TOOL_TITLE_ID).as_deref(),
        Some("Recent notes")
    );

    click(cx, window, "table-cell-0:0");
    assert_eq!(right_view(cx, &opened), RightView::Record);
    assert!(
        !drawn(cx, window, TOOL_TITLE_ID),
        "the record is in the tool's place"
    );
    assert_eq!(title(cx, &opened).as_deref(), Some("A note"));
    assert_eq!(
        with_window(cx, window, |window, _| window
            .find(RECORD_PANE_ID)
            .focused()),
        Some(true),
        "the focus follows into the detail"
    );

    // The tool's button shows the tool again, with its row still selected.
    click(cx, window, tool_button_id("notes:recent"));
    assert_eq!(
        right_view(cx, &opened),
        RightView::Tool("notes:recent".into())
    );
    assert_eq!(selected_row(cx, &view), Some(0));
    assert_eq!(
        selected(cx, &opened).unwrap().item,
        note,
        "the copy is kept"
    );
}

#[gpui_kit::test]
fn the_detail_goes_with_its_tool(cx: &mut TestAppContext) {
    let (opened, _view) = tool_of(cx, github_status(), "github:issues");
    let (window, tools) = (opened.window, opened.tools.clone());
    tools.answer_items(Ok(page(vec![issue(7, "Crash on save")], None)));
    frame(cx, window);
    click(cx, window, "table-cell-0:1");
    assert_eq!(right_view(cx, &opened), RightView::Record);

    // The plugin is turned off: its tools are still listed until the tools
    // are read again, but its record is not shown.
    let off = with_state(github_status(), PluginState::Disabled).for_event();
    let at = "2026-11-29T11:00:00Z".parse().unwrap();
    dispatch(
        cx,
        &opened,
        Action::Event(Event {
            seq: 2,
            at,
            kind: EventKind::PluginUpdated(off),
        }),
    );
    assert_eq!(
        right_view(cx, &opened),
        RightView::Entry(RailEntry::Settings)
    );
    assert_eq!(selected(cx, &opened), None);
    assert!(!drawn(cx, window, RECORD_TITLE_ID));
    assert!(drawn(cx, window, SETTINGS_TITLE_ID), "the dock falls back");

    // Ready again, a record selected, then the tool no longer listed.
    load(cx, &opened, vec![github_status()]);
    tools.answer_items(Ok(page(vec![issue(7, "Crash on save")], None)));
    frame(cx, window);
    click(cx, window, "table-cell-0:1");
    assert_eq!(right_view(cx, &opened), RightView::Record);
    load(cx, &opened, vec![right_tool_status()]);
    assert_eq!(
        right_view(cx, &opened),
        RightView::Entry(RailEntry::Settings)
    );
    assert_eq!(selected(cx, &opened), None);
    assert!(!drawn(cx, window, RECORD_TITLE_ID));
}

#[gpui_kit::test]
fn only_a_newer_copy_of_the_same_record_replaces_it(cx: &mut TestAppContext) {
    let (opened, _view) = tool_of(cx, github_status(), "github:issues");
    let (window, tools) = (opened.window, opened.tools.clone());
    tools.answer_items(Ok(page(vec![issue(7, "Crash on save")], None)));
    frame(cx, window);
    click(cx, window, "table-cell-0:1");
    let held = selected(cx, &opened).unwrap();

    // A pull request with the very same id, in another resource of the
    // same plugin, read by another tool's table: it never replaces it.
    let mut pull = item(
        "github.com/octo/alpha#7",
        "A pull request",
        json!({"status": "open"}),
    );
    pull.synced_at += TimeDelta::minutes(5);
    open_tool(cx, &opened, "github:pulls");
    tools.answer_items(Ok(page(vec![pull.clone()], None)));
    frame(cx, window);
    assert_eq!(selected(cx, &opened), Some(held.clone()));
    assert_eq!(title(cx, &opened).as_deref(), Some("Crash on save"));
    // Nor the same id of another plugin, nor an older copy of this one.
    let mut older = issue(7, "Older");
    older.synced_at -= TimeDelta::minutes(5);
    opened.state.update(cx, |state, cx| {
        state.refresh_selected("github", "pull_request", &pull, cx);
        state.refresh_selected("notes", "issue", &pull, cx);
        state.refresh_selected("github", "issue", &older, cx);
    });
    assert_eq!(selected(cx, &opened), Some(held.clone()));

    // A refresh of the issues without #7: the detail keeps its last copy.
    open_tool(cx, &opened, "github:issues");
    load(cx, &opened, vec![github_status()]);
    tools.answer_items(Ok(page(vec![], None)));
    tools.answer_items(Ok(page(vec![], None)));
    frame(cx, window);
    assert_eq!(selected(cx, &opened), Some(held));
    assert_eq!(title(cx, &opened).as_deref(), Some("Crash on save"));
    assert_eq!(right_view(cx, &opened), RightView::Record);
}

#[gpui_kit::test]
fn a_megabyte_of_text_never_widens_the_pane(cx: &mut TestAppContext) {
    let (opened, _view) = tool_of(cx, github_status(), "github:issues");
    let (window, tools) = (opened.window, opened.tools.clone());
    let words = "word ".repeat(200_000);
    let one_word = "x".repeat(70_000);
    let big = item(
        "github.com/octo/alpha#1",
        &"t".repeat(600),
        json!({"body": words, "author": one_word, "node_id": "y".repeat(100_000)}),
    );
    tools.answer_items(Ok(page(vec![big, issue(2, "Small")], None)));
    frame(cx, window);
    click(cx, window, "table-cell-1:1");
    let pane = with_window(cx, window, |window, _| window.find(RECORD_PANE_ID).bounds());

    click(cx, window, "table-cell-0:1");
    click(cx, window, RECORD_OTHER_ID);
    with_window(cx, window, |window, _| {
        assert_eq!(
            window.find(RECORD_PANE_ID).bounds(),
            pane,
            "the pane keeps its size"
        );
        for id in [
            record_field_id("body"),
            record_field_id("author"),
            ElementId::from(RECORD_TITLE_ID),
            ElementId::from(RECORD_OTHER_TEXT_ID),
        ] {
            let bounds = window.find(id.clone()).bounds();
            assert!(
                bounds.left() >= pane.left() && bounds.right() <= pane.right(),
                "{id:?} at {bounds:?} in {pane:?}"
            );
        }
        let body = window
            .find(record_field_id("body"))
            .label()
            .unwrap()
            .to_owned();
        assert!(body.ends_with("more characters)"), "the cut is said");
        let other = window
            .find(RECORD_OTHER_TEXT_ID)
            .label()
            .unwrap()
            .to_owned();
        assert!(other.ends_with("more characters)"), "the cut is said");
    });
}

#[gpui_kit::test]
fn the_record_panels_name_is_in_the_saved_layout(cx: &mut TestAppContext) {
    let home = tempfile::tempdir().unwrap();
    let layout = LayoutStore::new(home.path());
    let options = || ShellOptions {
        layout: Some(LayoutStore::new(home.path())),
        ..Default::default()
    };
    let (opened, _view) = {
        let opened = open_with(cx, options());
        load(cx, &opened, vec![github_status()]);
        let view = open_tool(cx, &opened, "github:issues");
        (opened, view)
    };
    let (window, shell) = (opened.window, opened.shell.clone());
    opened
        .tools
        .answer_items(Ok(page(vec![issue(7, "Crash on save")], None)));
    frame(cx, window);
    click(cx, window, "table-cell-0:1");
    shell.update(cx, |shell, cx| shell.shut_down(None, cx));

    assert_eq!(RECORD_PANEL, "Record");
    let text = std::fs::read_to_string(layout.path()).unwrap();
    assert!(text.contains(r#""panel_name": "Record""#), "{text}");
    // The reader `main` has too: the file loads, and its right dock with it.
    let saved = layout.load().expect("the layout reads back");
    let width = saved_dock(&saved, DockPlacement::Right)
        .expect("the right dock")
        .size;

    // A layout without the panel, as `main` writes one, is read by this
    // build: the shell builds its own panels and keeps the dock's width.
    let mut file: Value = serde_json::from_str(&text).unwrap();
    assert!(
        drop_panel(&mut file, RECORD_PANEL),
        "the panel was in the file"
    );
    std::fs::write(layout.path(), serde_json::to_string_pretty(&file).unwrap()).unwrap();
    drop(shell);
    cx.update_window(window.into(), |_, window, _| window.remove_window())
        .unwrap();
    cx.run_until_parked();
    let opened = open_with(cx, options());
    let dock = opened.shell.read_with(cx, |shell, _| shell.dock().clone());
    assert_eq!(
        dock.read_with(cx, |dock, _| dock.dock_size(DockPlacement::Right)),
        Some(width)
    );
}

/// Removes every panel named `name` from a saved layout; whether one was.
fn drop_panel(value: &mut Value, name: &str) -> bool {
    match value {
        Value::Object(map) => map
            .values_mut()
            .fold(false, |found, v| drop_panel(v, name) | found),
        Value::Array(items) => {
            let before = items.len();
            items.retain(|v| v.get("panel_name").and_then(Value::as_str) != Some(name));
            let dropped = items.len() < before;
            items
                .iter_mut()
                .fold(dropped, |found, v| drop_panel(v, name) | found)
        }
        _ => false,
    }
}
