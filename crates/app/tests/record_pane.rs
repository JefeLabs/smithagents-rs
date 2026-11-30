//! Headless checks of a selected record's detail in the right pane: a row
//! selected with the mouse or the keys (a child row too) shows its record in
//! the right dock's Record panel, with the fields of its resource; "Other
//! fields" starts collapsed; a newer copy of the record follows, and only of
//! the same record; a link opens only the web address it shows, through the
//! one opener (the headless platform records what it is asked to open and
//! opens nothing); the detail goes when its tool goes; a megabyte of text
//! never widens the pane; and the panel's name is in the saved layout.
//!
//! A ticket's detail offers "Create an intent from this…", which asks first:
//! nothing is sent until the question's "Create intent" is chosen, and then
//! one request for the record the question named; the answer opens the
//! intent while its record is still shown, and a refusal or no answer is a
//! notification. All of it from the keyboard too.
//!
//! A record with a repository and a branch offers "Start an agent from this
//! branch…" once the daemon has said, for that record as it is shown, that
//! a source repository has that local branch: one read per record shown,
//! once it has stayed shown for `MATCH_REST` (rows passed over ask nothing),
//! and a failed or slow one draws no button. It asks first, and "Start agent"
//! sends one start, for the record, branch and repository the question
//! named; the agent's chat opens while its record is still shown, and a
//! refusal or no answer says what to do.
//!
//! Every shell here is offline, its tool commands a [`FakeTools`] and its
//! clock fixed at noon UTC; the GitHub plugin's records changed at
//! `ITEM_TIME`, 9:00 AM.
//!
//! Kit names are imported one by one: with `test-support` on, a glob import
//! would bring in GPUI's `test` attribute and shadow the built-in `#[test]`.

mod common;

use std::rc::Rc;
use std::time::Duration;

use chrono::{DateTime, TimeDelta, Utc};
use common::intents::{intent, model_with};
use common::tools::{
    github_status, item, page, right_tool_status, with_state, FakeTools, ToolCall,
};
use common::ui::{agent, fake_connection, open_shell_options};
use gpui_kit::base::Root;
use gpui_kit::component::dock::DockPlacement;
use gpui_kit::component::WindowExt as _;
use gpui_kit::test::{TestEventExt as _, TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{
    AppContext as _, ElementId, Entity, Focusable as _, InputEvent as _, Modifiers, MouseButton,
    MouseDownEvent, MouseUpEvent, Role, TestAppContext, WindowHandle,
};
use serde_json::{json, Value};
use smithagents_app::layout_store::{saved_dock, LayoutStore};
use smithagents_app::link::LinkError;
use smithagents_app::model::{Action, Connection};
use smithagents_app::record_actions_vm::{
    host_action_id, HostAction, AGENT_STARTED_TEXT, CREATE_INTENT_LABEL, CREATE_INTENT_SILENT_TEXT,
    INTENT_CREATED_TEXT, START_AGENT_LABEL, START_AGENT_SILENT_TEXT,
};
use smithagents_app::shell::{Shell, ShellOptions, RECORD_PANEL};
use smithagents_app::shell_state::{Clock, RightView, SelectedRecord, ShellState};
use smithagents_app::tools_vm::tool_button_id;
use smithagents_app::view_models::NOT_CONNECTED_TEXT;
use smithagents_app::views::intents::DETAIL_TITLE_ID;
use smithagents_app::views::rail::RailEntry;
use smithagents_app::views::record_pane::{
    record_field_id, record_link_id, CREATE_INTENT_CANCEL_ID, CREATE_INTENT_CONFIRM_ID,
    CREATE_INTENT_DESCRIPTION_ID, CREATE_INTENT_TITLE_ID, MATCH_REST, RECORD_ACTIONS_ID,
    RECORD_NOTICE_ID, RECORD_OTHER_ID, RECORD_OTHER_TEXT_ID, RECORD_PANE_ID, RECORD_TITLE_ID,
    START_AGENT_CANCEL_ID, START_AGENT_CONFIRM_ID, START_AGENT_DESCRIPTION_ID,
    START_AGENT_TITLE_ID,
};
use smithagents_app::views::settings::SETTINGS_TITLE_ID;
use smithagents_app::views::tool_table::disclosure_id;
use smithagents_app::views::tool_view::{ToolView, TOOL_TITLE_ID};
use smithagents_core::agent::{Agent, Repo, RepoMatch, SourceControl};
use smithagents_core::event::{Event, EventKind};
use smithagents_core::ids::RepoId;
use smithagents_core::intent::{Intent, IntentOrigin, IntentState, Phase, RecordIntentRequest};
use smithagents_core::plugin::{FieldInfo, PluginState, PluginStatus, RecordRef, ResourceItem};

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

/// What the element `id` reads to assistive technology: a `Label`'s text
/// (its value), else its name; `None` when it is not drawn.
fn label_of(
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

// ---- Create an intent from this… --------------------------------------------

/// What the question says for issue #7 of the GitHub plugin.
const QUESTION_7: &str = "Ticket #7 comes from GitHub and may have been written by someone else. \
     Creating the intent starts polishing: a model reads the ticket's title and body, and the \
     repository, to draft it. Nothing else starts: no agent runs until you start one.";

/// "Create an intent from this…".
fn create_button() -> ElementId {
    host_action_id(&HostAction::CreateIntent)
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

/// The text of the pane's notification, while one shows.
fn notice(cx: &mut TestAppContext, window: WindowHandle<Root>) -> Option<String> {
    label_of(cx, window, RECORD_NOTICE_ID)
}

/// Lets a question that Enter closed finish leaving: the kit gives the
/// focus back once its exit animation (a quarter of a second) is over.
fn settle(cx: &mut TestAppContext, window: WindowHandle<Root>) {
    cx.executor().advance_clock(Duration::from_millis(300));
    frame(cx, window);
}

/// Dismisses the notifications, and lets them finish leaving.
fn clear_notices(cx: &mut TestAppContext, window: WindowHandle<Root>) {
    with_window(cx, window, |window, cx| window.clear_notifications(cx));
    cx.executor().advance_clock(Duration::from_secs(1));
    frame(cx, window);
    assert_eq!(notice(cx, window), None);
}

/// Holds `key` down: a press, three repeats, then the release.
fn hold(cx: &mut TestAppContext, window: WindowHandle<Root>, key: &str) {
    with_window(cx, window, |window, cx| window.key_down(key, false, cx));
    frame(cx, window);
    for _ in 0..3 {
        with_window(cx, window, |window, cx| window.key_down(key, true, cx));
        frame(cx, window);
    }
    with_window(cx, window, |window, cx| window.key_up(key, cx));
    frame(cx, window);
}

/// The source repository `alpha`, the only one the model holds.
fn alpha() -> Repo {
    Repo {
        id: RepoId::new(),
        path: "/path/to/alpha".into(),
        source_control: Some(SourceControl::Git {
            default_branch: "main".into(),
        }),
        created_at: "2026-11-28T09:00:00Z".parse::<DateTime<Utc>>().unwrap(),
    }
}

/// A shell with the repository `alpha` and the GitHub plugin's issues open,
/// #7 and #8 listed, and #7's detail on screen.
fn ticket_shown(cx: &mut TestAppContext) -> (Opened, Repo) {
    ticket_shown_with(cx, None)
}

/// [`ticket_shown`] with this command timeout.
fn ticket_shown_with(cx: &mut TestAppContext, command_timeout: Option<Duration>) -> (Opened, Repo) {
    let alpha = alpha();
    let opened = open_with(
        cx,
        ShellOptions {
            model: model_with(vec![], vec![], vec![alpha.clone()]),
            command_timeout,
            ..Default::default()
        },
    );
    load(cx, &opened, vec![github_status()]);
    open_tool(cx, &opened, "github:issues");
    opened.tools.answer_items(Ok(page(
        vec![issue(7, "Crash on save"), issue(8, "Slow start")],
        None,
    )));
    frame(cx, opened.window);
    click(cx, opened.window, "table-cell-0:1");
    assert_eq!(title(cx, &opened).as_deref(), Some("Crash on save"));
    (opened, alpha)
}

/// What "Create intent" sends for issue #`n`, which names its repository:
/// no repository, so the daemon makes the intent in the ticket's own or
/// refuses.
fn request_for(n: u64) -> RecordIntentRequest {
    RecordIntentRequest {
        record: RecordRef {
            plugin_id: "github".into(),
            resource: "issue".into(),
            id: format!("github.com/octo/alpha#{n}"),
        },
        repo_id: None,
    }
}

/// The intent the daemon makes from issue #`n` in `repo`, polishing, its
/// title "Ticket <n>".
fn intent_from(n: u64, repo: &Repo) -> Intent {
    let mut made = intent(
        &format!("ticket-{n}"),
        IntentState::Draft,
        Phase::Polishing { pass: 1 },
    );
    made.repo_id = repo.id;
    made.origin = Some(IntentOrigin::Record(request_for(n).record));
    made
}

/// Whether the Intents pane is on `intent`'s detail.
fn intent_shown(cx: &mut TestAppContext, window: WindowHandle<Root>, intent: &Intent) -> bool {
    label_of(cx, window, DETAIL_TITLE_ID)
        .is_some_and(|title| title.ends_with(&intent.content.title))
}

/// Presses "Create an intent from this…", then the question's "Create
/// intent".
fn create_intent(cx: &mut TestAppContext, window: WindowHandle<Root>) {
    click(cx, window, create_button());
    assert!(dialog_open(cx, window));
    click(cx, window, CREATE_INTENT_CONFIRM_ID);
    assert!(!dialog_open(cx, window));
}

#[gpui_kit::test]
fn creating_an_intent_from_a_ticket_asks_first(cx: &mut TestAppContext) {
    let (opened, _) = ticket_shown(cx);
    let (window, tools) = (opened.window, opened.tools.clone());
    with_window(cx, window, |window, _| window.activate_window());

    // "Create an intent from this…" pressed: the question, and nothing sent.
    click(cx, window, create_button());
    assert!(dialog_open(cx, window));
    assert_eq!(
        label_of(cx, window, CREATE_INTENT_TITLE_ID).as_deref(),
        Some("Create an intent from this ticket?")
    );
    assert_eq!(
        label_of(cx, window, CREATE_INTENT_DESCRIPTION_ID).as_deref(),
        Some(
            "Ticket #7 comes from GitHub and may have been written by someone else. Creating \
             the intent starts polishing: a model reads the ticket's title and body, and the \
             repository, to draft it. Nothing else starts: no agent runs until you start one."
        )
    );
    assert_eq!(
        label_of(cx, window, CREATE_INTENT_CANCEL_ID).as_deref(),
        Some("Cancel")
    );
    assert_eq!(
        label_of(cx, window, CREATE_INTENT_CONFIRM_ID).as_deref(),
        Some("Create intent")
    );
    assert!(
        is_focused(cx, window, CREATE_INTENT_CANCEL_ID),
        "Cancel is the default"
    );
    // Each part has its role and its name, as the Intents pane's questions.
    with_window(cx, window, |window, _| {
        assert_eq!(window.find_all_by_role(Role::AlertDialog).len(), 1);
        for id in [CREATE_INTENT_TITLE_ID, CREATE_INTENT_DESCRIPTION_ID] {
            assert_eq!(window.find(id).role(), Some(Role::Label), "{id}");
        }
        for id in [CREATE_INTENT_CANCEL_ID, CREATE_INTENT_CONFIRM_ID] {
            assert_eq!(window.find(id).role(), Some(Role::Button), "{id}");
        }
    });
    assert!(
        tools.record_intents().is_empty(),
        "nothing sent on the press"
    );

    // Enter closes it, even with the focus moved to Create intent by Tab.
    press(cx, window, "enter");
    assert!(!dialog_open(cx, window), "Enter is Cancel");
    click(cx, window, create_button());
    press(cx, window, "tab");
    assert!(is_focused(cx, window, CREATE_INTENT_CONFIRM_ID));
    press(cx, window, "enter");
    assert!(
        !dialog_open(cx, window),
        "Enter is Cancel on Create intent too"
    );
    // Cancel closes it, and Escape.
    click(cx, window, create_button());
    click(cx, window, CREATE_INTENT_CANCEL_ID);
    assert!(!dialog_open(cx, window));
    click(cx, window, create_button());
    press(cx, window, "escape");
    assert!(!dialog_open(cx, window));
    // A press beside it does not close it (an alert dialog keeps its
    // backdrop); the window closing its dialogs does, one or all.
    click(cx, window, create_button());
    with_window(cx, window, |window, cx| {
        let at = gpui_kit::point(gpui_kit::px(8.), gpui_kit::px(400.));
        window.pointer_down(at, gpui_kit::MouseButton::Left, cx);
        window.pointer_up(at, gpui_kit::MouseButton::Left, cx);
    });
    frame(cx, window);
    assert!(dialog_open(cx, window), "a press beside it changes nothing");
    with_window(cx, window, |window, cx| window.close_dialog(cx));
    frame(cx, window);
    assert!(!dialog_open(cx, window));
    click(cx, window, create_button());
    with_window(cx, window, |window, cx| window.close_all_dialogs(cx));
    frame(cx, window);
    assert!(!dialog_open(cx, window));
    assert!(
        tools
            .calls
            .borrow()
            .iter()
            .all(|call| !matches!(call, ToolCall::RecordIntent(_))),
        "each time, nothing sent"
    );

    // Pressed again, it asks again: Create intent closes it and sends exactly
    // one request, for #7; the button is disabled until the answer.
    click(cx, window, create_button());
    assert!(dialog_open(cx, window), "it asks at each press");
    click(cx, window, CREATE_INTENT_CONFIRM_ID);
    assert!(!dialog_open(cx, window));
    assert_eq!(tools.record_intents(), [request_for(7)]);
    assert_eq!(disabled(cx, window, create_button()), Some(true));
}

// A ticket that names no repository goes to the repository the create
// screen would preselect, and the question names it: the owner reads where
// a model will read before anything is sent.
#[gpui_kit::test]
fn a_ticket_that_names_no_repository_goes_where_the_question_says(cx: &mut TestAppContext) {
    let (alpha, mut beta) = (alpha(), alpha());
    beta.id = RepoId::new();
    beta.path = "/path/to/be\u{202e}ta".into();
    beta.created_at += TimeDelta::days(1);
    let opened = open_with(
        cx,
        ShellOptions {
            model: model_with(vec![], vec![], vec![beta.clone(), alpha.clone()]),
            ..Default::default()
        },
    );
    let (window, tools) = (opened.window, opened.tools.clone());
    load(cx, &opened, vec![github_status()]);
    open_tool(cx, &opened, "github:issues");
    let mut nine = issue(9, "No home");
    nine.fields.as_object_mut().unwrap().remove("repository");
    tools.answer_items(Ok(page(vec![nine, issue(7, "Crash on save")], None)));
    frame(cx, window);
    click(cx, window, "table-cell-0:1");
    assert_eq!(title(cx, &opened).as_deref(), Some("No home"));

    // The oldest repository, as the create screen would preselect it.
    click(cx, window, create_button());
    assert_eq!(
        label_of(cx, window, CREATE_INTENT_DESCRIPTION_ID).as_deref(),
        Some(
            "Ticket #9 comes from GitHub and may have been written by someone else. Creating \
             the intent starts polishing: a model reads the ticket's title and body, and the \
             repository alpha, to draft it. Nothing else starts: no agent runs until you start \
             one."
        )
    );
    click(cx, window, CREATE_INTENT_CONFIRM_ID);
    assert_eq!(
        tools.record_intents(),
        [RecordIntentRequest {
            record: RecordRef {
                plugin_id: "github".into(),
                resource: "issue".into(),
                id: "github.com/octo/alpha#9".into(),
            },
            repo_id: Some(alpha.id),
        }]
    );
    tools.answer_intent(Ok(intent_from(9, &alpha)));
    frame(cx, window);

    // The repository last used, named as a name is shown; and a ticket that
    // names its own sends none, whatever the last used.
    opened
        .state
        .update(cx, |state, _| state.set_last_repo_id(beta.id));
    click(cx, window, "table-cell-0:1");
    click(cx, window, create_button());
    let description = label_of(cx, window, CREATE_INTENT_DESCRIPTION_ID).unwrap();
    assert!(
        description.contains("and the repository be ta, to draft it."),
        "{description}"
    );
    click(cx, window, CREATE_INTENT_CONFIRM_ID);
    assert_eq!(tools.record_intents()[1].repo_id, Some(beta.id));
    tools.answer_intent(Ok(intent_from(9, &beta)));
    frame(cx, window);
    click(cx, window, "table-cell-1:1");
    assert_eq!(title(cx, &opened).as_deref(), Some("Crash on save"));
    click(cx, window, create_button());
    assert_eq!(
        label_of(cx, window, CREATE_INTENT_DESCRIPTION_ID).as_deref(),
        Some(QUESTION_7)
    );
    click(cx, window, CREATE_INTENT_CONFIRM_ID);
    assert_eq!(tools.record_intents()[2], request_for(7));
}

#[gpui_kit::test]
fn a_ticket_becomes_an_intent_and_its_detail_opens(cx: &mut TestAppContext) {
    let (opened, alpha) = ticket_shown(cx);
    let (window, tools) = (opened.window, opened.tools.clone());

    // One button in the actions row, under the fields and Other fields.
    with_window(cx, window, |window, _| {
        let buttons = window
            .within(RECORD_ACTIONS_ID)
            .find_all_by_role(Role::Button);
        assert_eq!(buttons.len(), 1);
        assert_eq!(buttons[0].label(), Some(CREATE_INTENT_LABEL));
        let row = window.find(RECORD_ACTIONS_ID).bounds();
        for above in [
            ElementId::from(RECORD_OTHER_ID),
            record_field_id("updated_at"),
        ] {
            let bounds = window.find(above.clone()).bounds();
            assert!(bounds.bottom() <= row.top(), "{above:?} is above the row");
        }
    });

    create_intent(cx, window);
    // The ticket names its repository: the request names none, so the
    // intent lands in that one or nowhere.
    assert_eq!(
        tools.calls.borrow().last(),
        Some(&ToolCall::RecordIntent(RecordIntentRequest {
            record: RecordRef {
                plugin_id: "github".into(),
                resource: "issue".into(),
                id: "github.com/octo/alpha#7".into(),
            },
            repo_id: None,
        }))
    );
    assert_eq!(disabled(cx, window, create_button()), Some(true));
    assert_eq!(right_view(cx, &opened), RightView::Record);

    // Answered, and the model told as the link tells it: the right dock
    // shows Intents on the new intent's detail.
    let made = intent_from(7, &alpha);
    tools.answer_intent(Ok(made.clone()));
    dispatch(cx, &opened, Action::IntentUpserted(made.clone()));
    assert_eq!(
        right_view(cx, &opened),
        RightView::Entry(RailEntry::Intents)
    );
    assert!(intent_shown(cx, window, &made));
    assert!(!drawn(cx, window, RECORD_TITLE_ID));
    assert_eq!(notice(cx, window), None);

    // A refusal: a notification, and the detail stays.
    click(cx, window, "table-cell-0:1");
    assert_eq!(right_view(cx, &opened), RightView::Record);
    assert_eq!(disabled(cx, window, create_button()), Some(false));
    create_intent(cx, window);
    tools.answer_intent(Err(FakeTools::api_error(
        409,
        "not_a_ticket",
        "only a ticket's record can become an intent",
    )));
    frame(cx, window);
    assert_eq!(
        notice(cx, window).as_deref(),
        Some("Only a ticket's record can become an intent")
    );
    assert_eq!(right_view(cx, &opened), RightView::Record);
    assert_eq!(title(cx, &opened).as_deref(), Some("Crash on save"));
    assert_eq!(disabled(cx, window, create_button()), Some(false));

    // A daemon's message, which can quote a plugin's text: one line, every
    // hidden character a space, bounded.
    clear_notices(cx, window);
    create_intent(cx, window);
    let message = format!(
        "a repository is required:\nthe record\u{202e}'s repository {}",
        "x".repeat(5000)
    );
    tools.answer_intent(Err(FakeTools::api_error(400, "invalid", &message)));
    frame(cx, window);
    let shown = notice(cx, window).unwrap();
    assert!(
        shown.starts_with("A repository is required: the record 's repository xxx"),
        "{shown}"
    );
    assert!(
        shown.chars().count() <= 1024 && shown.ends_with('…'),
        "{shown}"
    );
    assert!(
        !shown.contains('\n') && !shown.contains('\u{202e}'),
        "{shown}"
    );

    // A repository's record offers no action.
    open_tool(cx, &opened, "github:repos");
    tools.answer_items(Ok(page(
        vec![item(
            "github.com/octo/alpha",
            "octo/alpha",
            json!({"repository": "github.com/octo/alpha", "default_branch": "main", "stars": 5}),
        )],
        None,
    )));
    frame(cx, window);
    click(cx, window, "table-cell-0:1");
    assert_eq!(title(cx, &opened).as_deref(), Some("octo/alpha"));
    assert!(!drawn(cx, window, RECORD_ACTIONS_ID));
    assert!(!drawn(cx, window, create_button()));
    assert_eq!(tools.record_intents().len(), 3);
}

#[gpui_kit::test]
fn the_question_sends_the_record_it_named(cx: &mut TestAppContext) {
    let (opened, alpha) = ticket_shown(cx);
    let (window, tools) = (opened.window, opened.tools.clone());

    // The selection changes while the question is open: Create intent sends
    // #7, the record the question named.
    click(cx, window, create_button());
    let eight = SelectedRecord {
        tool_id: "github:issues".into(),
        plugin_id: "github".into(),
        resource: "issue".into(),
        item: issue(8, "Slow start"),
    };
    opened
        .state
        .update(cx, |state, cx| state.select_record(eight, cx));
    frame(cx, window);
    assert!(dialog_open(cx, window));
    assert_eq!(title(cx, &opened).as_deref(), Some("Slow start"));
    assert_eq!(
        label_of(cx, window, CREATE_INTENT_DESCRIPTION_ID).as_deref(),
        Some(QUESTION_7)
    );
    click(cx, window, CREATE_INTENT_CONFIRM_ID);
    assert_eq!(tools.record_intents(), [request_for(7)]);
    // #8's detail is on screen now: #7's intent does not open over it, and
    // the pane says where it is.
    let made = intent_from(7, &alpha);
    tools.answer_intent(Ok(made.clone()));
    dispatch(cx, &opened, Action::IntentUpserted(made.clone()));
    assert_eq!(right_view(cx, &opened), RightView::Record);
    assert_eq!(title(cx, &opened).as_deref(), Some("Slow start"));
    assert!(!intent_shown(cx, window, &made));
    assert_eq!(notice(cx, window).as_deref(), Some(INTENT_CREATED_TEXT));
    assert_eq!(disabled(cx, window, create_button()), Some(false));

    // A sync replaces the record while the question is open: the question
    // keeps what it asked, the same record is sent (the daemon reads its own
    // stored copy), and, its detail still on screen, the intent opens.
    // (The notices are cleared first: time passing while a question is open
    // lets the kit animate its closing, which then outlives the test's
    // frames.)
    clear_notices(cx, window);
    click(cx, window, "table-cell-0:1");
    click(cx, window, create_button());
    let mut newer = issue(7, "Crash on save, again");
    newer.fields["reference"] = json!("#77");
    newer.synced_at += TimeDelta::minutes(5);
    opened.state.update(cx, |state, cx| {
        state.refresh_selected("github", "issue", &newer, cx)
    });
    frame(cx, window);
    assert_eq!(title(cx, &opened).as_deref(), Some("Crash on save, again"));
    assert_eq!(
        label_of(cx, window, CREATE_INTENT_DESCRIPTION_ID).as_deref(),
        Some(QUESTION_7),
        "the question keeps what it asked"
    );
    click(cx, window, CREATE_INTENT_CONFIRM_ID);
    assert_eq!(tools.record_intents()[1], request_for(7));
    let again = intent_from(7, &alpha);
    tools.answer_intent(Ok(again.clone()));
    dispatch(cx, &opened, Action::IntentUpserted(again.clone()));
    assert_eq!(
        right_view(cx, &opened),
        RightView::Entry(RailEntry::Intents)
    );
    assert!(intent_shown(cx, window, &again));
    assert_eq!(notice(cx, window), None, "an intent it opens needs no word");

    // A sync leaves the record out of its table while the question is open:
    // the detail keeps its last copy (as it always does), Create intent
    // sends that record, and the daemon's refusal is said.
    click(cx, window, "table-cell-0:1");
    assert_eq!(title(cx, &opened).as_deref(), Some("Crash on save"));
    click(cx, window, create_button());
    load(cx, &opened, vec![github_status()]);
    tools.answer_items(Ok(page(vec![issue(8, "Slow start")], None)));
    frame(cx, window);
    assert!(dialog_open(cx, window));
    assert_eq!(title(cx, &opened).as_deref(), Some("Crash on save"));
    click(cx, window, CREATE_INTENT_CONFIRM_ID);
    assert_eq!(tools.record_intents()[2], request_for(7));
    tools.answer_intent(Err(FakeTools::api_error(
        404,
        "record_not_found",
        "the plugin has no stored record with that id",
    )));
    frame(cx, window);
    assert_eq!(
        notice(cx, window).as_deref(),
        Some("The plugin has no stored record with that id")
    );
    assert_eq!(right_view(cx, &opened), RightView::Record);
    assert_eq!(tools.record_intents().len(), 3);

    // The record's tool leaves the rail while the question is open: the
    // detail goes, the question stays, Create intent sends the record it
    // named, and the answer opens nothing but is said.
    clear_notices(cx, window);
    click(cx, window, "table-cell-0:1");
    assert_eq!(title(cx, &opened).as_deref(), Some("Slow start"));
    click(cx, window, create_button());
    github_tools_leave(cx, &opened);
    assert!(dialog_open(cx, window));
    assert_eq!(
        label_of(cx, window, CREATE_INTENT_DESCRIPTION_ID).as_deref(),
        Some(QUESTION_7.replace("#7", "#8").as_str())
    );
    click(cx, window, CREATE_INTENT_CONFIRM_ID);
    assert_eq!(tools.record_intents()[3], request_for(8));
    // The dock fell back to its entry, the Intents pane last shown.
    let before = right_view(cx, &opened);
    assert_eq!(before, RightView::Entry(RailEntry::Intents));
    let eight = intent_from(8, &alpha);
    tools.answer_intent(Ok(eight.clone()));
    dispatch(cx, &opened, Action::IntentUpserted(eight.clone()));
    assert_eq!(right_view(cx, &opened), before);
    assert!(!intent_shown(cx, window, &eight));
    assert_eq!(notice(cx, window).as_deref(), Some(INTENT_CREATED_TEXT));
    assert_eq!(tools.record_intents().len(), 4);
}

#[gpui_kit::test]
fn a_second_press_a_double_click_or_a_held_enter_sends_one_request(cx: &mut TestAppContext) {
    let (opened, _) = ticket_shown(cx);
    let (window, tools) = (opened.window, opened.tools.clone());
    with_window(cx, window, |window, _| window.activate_window());

    // A double click on Create intent: one request.
    click(cx, window, create_button());
    with_window(cx, window, |window, cx| {
        window.double_click(CREATE_INTENT_CONFIRM_ID, cx)
    });
    frame(cx, window);
    assert!(!dialog_open(cx, window));
    assert_eq!(tools.record_intents(), [request_for(7)]);
    // A second press while it waits asks nothing and sends nothing.
    click(cx, window, create_button());
    assert!(!dialog_open(cx, window), "disabled while it waits");
    assert_eq!(tools.record_intents().len(), 1);
    let refused = || {
        FakeTools::api_error(
            409,
            "not_a_ticket",
            "only a ticket's record can become an intent",
        )
    };
    tools.answer_intent(Err(refused()));
    frame(cx, window);
    assert_eq!(disabled(cx, window, create_button()), Some(false));

    // Enter held down on the button, where the focus went back once Create
    // intent was chosen: nothing more while it waits.
    create_intent(cx, window);
    assert_eq!(tools.record_intents().len(), 2);
    assert!(is_focused(cx, window, create_button()));
    hold(cx, window, "enter");
    assert!(!dialog_open(cx, window));
    assert_eq!(tools.record_intents().len(), 2);
    tools.answer_intent(Err(refused()));
    frame(cx, window);
    assert_eq!(disabled(cx, window, create_button()), Some(false));

    // Enter held down in the question, on Create intent: it closes the
    // question, as Cancel, and sends nothing.
    click(cx, window, create_button());
    press(cx, window, "tab");
    assert!(is_focused(cx, window, CREATE_INTENT_CONFIRM_ID));
    hold(cx, window, "enter");
    settle(cx, window);
    assert!(!dialog_open(cx, window));
    assert_eq!(tools.record_intents().len(), 2);
}

#[gpui_kit::test]
fn an_answer_opens_nothing_the_owner_left(cx: &mut TestAppContext) {
    let (opened, alpha) = ticket_shown(cx);
    let (window, tools) = (opened.window, opened.tools.clone());
    let made = intent_from(7, &alpha);

    // Settings shown in the right dock while it waits: the answer opens
    // nothing, and the pane says where the intent is.
    create_intent(cx, window);
    click(cx, window, RailEntry::Settings.element_id());
    assert_eq!(
        right_view(cx, &opened),
        RightView::Entry(RailEntry::Settings)
    );
    tools.answer_intent(Ok(made.clone()));
    dispatch(cx, &opened, Action::IntentUpserted(made.clone()));
    assert_eq!(
        right_view(cx, &opened),
        RightView::Entry(RailEntry::Settings)
    );
    assert!(drawn(cx, window, SETTINGS_TITLE_ID));
    assert!(!intent_shown(cx, window, &made));
    assert_eq!(notice(cx, window).as_deref(), Some(INTENT_CREATED_TEXT));
    // #7 shown again: nothing spins.
    click(cx, window, "table-cell-0:1");
    assert_eq!(right_view(cx, &opened), RightView::Record);
    assert_eq!(disabled(cx, window, create_button()), Some(false));

    // The tool leaves the rail while it waits: the detail goes, the answer
    // opens nothing but is said, and a refusal is still said.
    clear_notices(cx, window);
    create_intent(cx, window);
    github_tools_leave(cx, &opened);
    tools.answer_intent(Ok(made.clone()));
    frame(cx, window);
    assert_eq!(
        right_view(cx, &opened),
        RightView::Entry(RailEntry::Settings)
    );
    assert!(!intent_shown(cx, window, &made));
    assert_eq!(notice(cx, window).as_deref(), Some(INTENT_CREATED_TEXT));

    // Listed again, the tool is back in the bottom pane, and #7's detail
    // with an enabled button: nothing spins.
    load(cx, &opened, vec![github_status()]);
    tools.answer_items(Ok(page(vec![issue(7, "Crash on save")], None)));
    frame(cx, window);
    click(cx, window, "table-cell-0:1");
    assert_eq!(title(cx, &opened).as_deref(), Some("Crash on save"));
    assert_eq!(disabled(cx, window, create_button()), Some(false));
    create_intent(cx, window);
    github_tools_leave(cx, &opened);
    tools.answer_intent(Err(FakeTools::api_error(
        404,
        "record_not_found",
        "the plugin has no stored record with that id",
    )));
    frame(cx, window);
    assert_eq!(
        notice(cx, window).as_deref(),
        Some("The plugin has no stored record with that id")
    );
    assert_eq!(tools.record_intents().len(), 3);
}

/// The GitHub plugin's tools leave the rail: only the Notes plugin's are
/// listed, and the detail goes with them.
fn github_tools_leave(cx: &mut TestAppContext, opened: &Opened) {
    load(cx, opened, vec![right_tool_status()]);
    assert_eq!(selected(cx, opened), None);
    assert!(!drawn(cx, opened.window, RECORD_TITLE_ID));
}

#[gpui_kit::test]
fn a_create_the_daemon_does_not_answer_is_given_up(cx: &mut TestAppContext) {
    let (opened, alpha) = ticket_shown_with(cx, Some(Duration::from_secs(5)));
    let (window, tools) = (opened.window, opened.tools.clone());

    // No answer within the command timeout.
    create_intent(cx, window);
    cx.executor().advance_clock(Duration::from_secs(4));
    frame(cx, window);
    assert_eq!(
        disabled(cx, window, create_button()),
        Some(true),
        "still waiting before the timeout"
    );
    assert_eq!(notice(cx, window), None);
    cx.executor().advance_clock(Duration::from_secs(2));
    frame(cx, window);
    assert_eq!(
        disabled(cx, window, create_button()),
        Some(false),
        "given up after the timeout"
    );
    assert_eq!(
        notice(cx, window).as_deref(),
        Some(CREATE_INTENT_SILENT_TEXT)
    );

    // The link is lost while it waits: given up at once, and said the same
    // way.
    clear_notices(cx, window);
    create_intent(cx, window);
    assert_eq!(tools.record_intents().len(), 2);
    dispatch(
        cx,
        &opened,
        Action::ConnectionChanged(Connection::Reconnecting),
    );
    assert_eq!(disabled(cx, window, create_button()), Some(false));
    assert_eq!(
        notice(cx, window).as_deref(),
        Some(CREATE_INTENT_SILENT_TEXT)
    );

    // A late answer to either opens nothing, and says nothing more: the
    // wait was given up.
    let made = intent_from(7, &alpha);
    tools.answer_intent(Ok(made.clone()));
    tools.answer_intent(Ok(made.clone()));
    dispatch(cx, &opened, Action::IntentUpserted(made.clone()));
    assert_eq!(right_view(cx, &opened), RightView::Record);
    assert!(!intent_shown(cx, window, &made));
    assert_eq!(
        notice(cx, window).as_deref(),
        Some(CREATE_INTENT_SILENT_TEXT)
    );
}

#[gpui_kit::test]
fn the_button_and_its_question_work_from_the_keyboard(cx: &mut TestAppContext) {
    let (opened, _) = ticket_shown(cx);
    let (window, tools) = (opened.window, opened.tools.clone());
    with_window(cx, window, |window, _| window.activate_window());
    with_window(cx, window, |window, _| {
        let button = window.find(create_button());
        assert_eq!(button.role(), Some(Role::Button));
        assert_eq!(button.label(), Some(CREATE_INTENT_LABEL));
    });

    // Tab reaches the button; Enter asks, with the focus on Cancel.
    tab_to(cx, window, create_button());
    press(cx, window, "enter");
    assert!(dialog_open(cx, window));
    assert!(is_focused(cx, window, CREATE_INTENT_CANCEL_ID));
    // Escape is Cancel, and the focus goes back to the button.
    press(cx, window, "escape");
    assert!(!dialog_open(cx, window));
    assert!(is_focused(cx, window, create_button()));
    // Space asks too; Enter is Cancel; the focus goes back.
    press(cx, window, "space");
    assert!(dialog_open(cx, window));
    press(cx, window, "enter");
    assert!(!dialog_open(cx, window));
    settle(cx, window);
    assert!(is_focused(cx, window, create_button()));
    assert!(tools.record_intents().is_empty());

    // Tab to Create intent and Space: sent, closed, and the focus back on
    // the button.
    press(cx, window, "enter");
    press(cx, window, "tab");
    assert!(is_focused(cx, window, CREATE_INTENT_CONFIRM_ID));
    press(cx, window, "space");
    assert!(!dialog_open(cx, window));
    assert_eq!(tools.record_intents(), [request_for(7)]);
    assert!(is_focused(cx, window, create_button()));

    // Asked with the mouse, the question gives the focus to the button when
    // it closes too.
    tools.answer_intent(Err(FakeTools::api_error(
        409,
        "not_a_ticket",
        "only a ticket's record can become an intent",
    )));
    frame(cx, window);
    click(cx, window, "table-cell-0:1");
    assert!(!is_focused(cx, window, create_button()));
    click(cx, window, create_button());
    click(cx, window, CREATE_INTENT_CANCEL_ID);
    assert!(is_focused(cx, window, create_button()));
}

#[gpui_kit::test]
fn a_press_asks_only_about_the_record_its_button_was_drawn_for(cx: &mut TestAppContext) {
    let (opened, _) = ticket_shown(cx);
    let (window, tools) = (opened.window, opened.tools.clone());
    let at = with_window(cx, window, |window, _| {
        window.find(create_button()).bounds().center()
    });
    with_window(cx, window, |window, cx| window.pointer_move(at, None, cx));

    // The selection moves to #8 and the button is pressed before a frame
    // shows #8: the press is #7's button's, #7 is no longer the record, and
    // it asks nothing.
    let eight = SelectedRecord {
        tool_id: "github:issues".into(),
        plugin_id: "github".into(),
        resource: "issue".into(),
        item: issue(8, "Slow start"),
    };
    cx.update_window(window.into(), |_, window, cx| {
        opened
            .state
            .update(cx, |state, cx| state.select_record(eight, cx));
        let down = MouseDownEvent {
            button: MouseButton::Left,
            position: at,
            modifiers: Modifiers::default(),
            click_count: 1,
            first_mouse: false,
        };
        let up = MouseUpEvent {
            button: MouseButton::Left,
            position: at,
            modifiers: Modifiers::default(),
            click_count: 1,
        };
        window.dispatch_event(down.to_platform_input(), cx);
        window.dispatch_event(up.to_platform_input(), cx);
    })
    .unwrap();
    frame(cx, window);
    assert!(
        !dialog_open(cx, window),
        "nothing asked of a record not shown"
    );
    assert!(tools.record_intents().is_empty());

    // Drawn for #8 now, the button asks about #8.
    assert_eq!(title(cx, &opened).as_deref(), Some("Slow start"));
    click(cx, window, create_button());
    assert_eq!(
        label_of(cx, window, CREATE_INTENT_DESCRIPTION_ID).as_deref(),
        Some(QUESTION_7.replace("#7", "#8").as_str())
    );
    click(cx, window, CREATE_INTENT_CONFIRM_ID);
    assert_eq!(tools.record_intents(), [request_for(8)]);
}

#[gpui_kit::test]
fn a_create_without_a_link_says_so_and_leaves_nothing_disabled(cx: &mut TestAppContext) {
    // The link is lost while the question is open, and Create intent is then
    // chosen: the link refuses at once (`Commander::run` answers that it is
    // not connected), which the pane says.
    let (opened, _alpha) = ticket_shown(cx);
    let (window, tools) = (opened.window, opened.tools.clone());
    click(cx, window, create_button());
    dispatch(
        cx,
        &opened,
        Action::ConnectionChanged(Connection::Reconnecting),
    );
    assert!(dialog_open(cx, window));
    click(cx, window, CREATE_INTENT_CONFIRM_ID);
    assert_eq!(tools.record_intents().len(), 1);
    tools.answer_intent(Err(LinkError::NotConnected));
    frame(cx, window);
    assert_eq!(notice(cx, window).as_deref(), Some(NOT_CONNECTED_TEXT));
    assert_eq!(disabled(cx, window, create_button()), Some(false));
    assert_eq!(right_view(cx, &opened), RightView::Record);

    // A shell with no tool commands at all (offline: no link, none
    // injected): Create intent sends nothing and says so.
    let mut model = model_with(vec![], vec![], vec![alpha()]);
    model.apply(Action::PluginsLoaded {
        plugins: vec![github_status()],
        tools: github_status().tools,
    });
    let options = ShellOptions {
        model,
        clock: Some(fixed_clock()),
        ..Default::default()
    };
    let (window, shell) = open_shell_options(cx, options, (1200., 800.));
    let state = shell.read_with(cx, |shell, _| shell.state().clone());
    let seven = SelectedRecord {
        tool_id: "github:issues".into(),
        plugin_id: "github".into(),
        resource: "issue".into(),
        item: issue(7, "Crash on save"),
    };
    state.update(cx, |state, cx| state.select_record(seven, cx));
    frame(cx, window);
    assert!(state.read_with(cx, |state, _| state.tool_commands().is_none()));
    assert_eq!(
        label_of(cx, window, RECORD_TITLE_ID).as_deref(),
        Some("Crash on save")
    );
    click(cx, window, create_button());
    assert!(dialog_open(cx, window));
    click(cx, window, CREATE_INTENT_CONFIRM_ID);
    assert!(!dialog_open(cx, window));
    assert_eq!(notice(cx, window).as_deref(), Some(NOT_CONNECTED_TEXT));
    assert_eq!(disabled(cx, window, create_button()), Some(false));
}

// ---- Start an agent from this branch… ---------------------------------------

/// "Start an agent from this branch…".
fn start_button() -> ElementId {
    host_action_id(&HostAction::StartAgent {
        repository: String::new(),
        branch: String::new(),
    })
}

/// Pull request #`n` of `octo/alpha`, from the branch `branch`.
fn pull(n: u64, branch: &str) -> ResourceItem {
    item(
        &format!("github.com/octo/alpha#{n}"),
        &format!("Pull request {n}"),
        json!({
            "repository": "github.com/octo/alpha",
            "reference": format!("#{n}"),
            "status": "open",
            "author": "octo",
            "branch": branch,
            "base_branch": "main",
        }),
    )
}

/// `record` as a newer sync brings it.
fn newer(mut record: ResourceItem) -> ResourceItem {
    record.synced_at += TimeDelta::minutes(5);
    record
}

/// Pull request #`n` as the table selects it.
fn selected_pull(n: u64, branch: &str) -> SelectedRecord {
    SelectedRecord {
        tool_id: "github:pulls".into(),
        plugin_id: "github".into(),
        resource: "pull_request".into(),
        item: pull(n, branch),
    }
}

/// The repository and the branch of each match asked, in order.
fn matches_asked(tools: &FakeTools) -> Vec<(String, String)> {
    tools
        .calls
        .borrow()
        .iter()
        .filter_map(|call| match call {
            ToolCall::RepoMatch { repository, branch } => {
                Some((repository.clone(), branch.clone()))
            }
            _ => None,
        })
        .collect()
}

/// Lets the record shown rest for the moment after which the pane asks
/// its match.
fn rest(cx: &mut TestAppContext, window: WindowHandle<Root>) {
    cx.executor().advance_clock(MATCH_REST);
    frame(cx, window);
}

/// A match of `octo/alpha`'s `branch`, as `matches_asked` lists it.
fn alpha_branch(branch: &str) -> (String, String) {
    ("github.com/octo/alpha".to_owned(), branch.to_owned())
}

/// What the daemon answers when the source repository `repo` has the
/// branch.
fn found(repo: RepoId) -> RepoMatch {
    RepoMatch {
        repo_id: Some(repo),
        branch_exists: true,
    }
}

/// What the start's question says for pull request #7 of the GitHub plugin.
const START_QUESTION_7: &str =
    "The branch of pull request #7 is listed by GitHub. Starting checks out your \
     local branch of that name, as it is now, into a new worktree on this computer: nothing is \
     fetched, so it may not be the latest, and it may hold files someone else wrote. No git hook \
     runs on them. Git LFS files stay as pointers. No agent runs until you send it a message. \
     Once you do, the branch's own files can instruct the agent and run commands on this \
     computer.";

/// A shell from `options` with the GitHub plugin's pull requests open, #7
/// from `branch` and #8 from `other` listed, and #7's detail on screen and
/// rested: its match is asked, and not answered.
fn pull_shown(cx: &mut TestAppContext, branch: &str, options: ShellOptions) -> Opened {
    let opened = open_with(cx, options);
    load(cx, &opened, vec![github_status()]);
    open_tool(cx, &opened, "github:pulls");
    opened
        .tools
        .answer_items(Ok(page(vec![pull(7, branch), pull(8, "other")], None)));
    frame(cx, opened.window);
    click(cx, opened.window, "table-cell-0:1");
    assert_eq!(title(cx, &opened).as_deref(), Some("Pull request 7"));
    rest(cx, opened.window);
    assert_eq!(matches_asked(&opened.tools), [alpha_branch(branch)]);
    opened
}

/// [`pull_shown`], its match answered: the repository `repo` has the
/// branch, and the button shows.
fn start_offered(cx: &mut TestAppContext, branch: &str, options: ShellOptions) -> (Opened, RepoId) {
    let opened = pull_shown(cx, branch, options);
    let repo = RepoId::new();
    opened.tools.answer_match(Ok(found(repo)));
    frame(cx, opened.window);
    assert_eq!(
        label_of(cx, opened.window, start_button()).as_deref(),
        Some(START_AGENT_LABEL)
    );
    (opened, repo)
}

/// Presses "Start an agent from this branch…", then the question's "Start
/// agent".
fn start_agent(cx: &mut TestAppContext, window: WindowHandle<Root>) {
    click(cx, window, start_button());
    assert!(dialog_open(cx, window));
    click(cx, window, START_AGENT_CONFIRM_ID);
    assert!(!dialog_open(cx, window));
}

/// The agent `name` the daemon starts in `repo`.
fn started(name: &str, repo: RepoId) -> Agent {
    let mut made = agent(name);
    made.repo_id = repo;
    made
}

/// The daemon's `agent_created` event for `made`, numbered `seq`.
fn agent_created(cx: &mut TestAppContext, opened: &Opened, made: &Agent, seq: u64) {
    dispatch(
        cx,
        opened,
        Action::Event(Event {
            seq,
            at: made.created_at,
            kind: EventKind::AgentCreated(made.clone()),
        }),
    );
}

fn status_text(cx: &mut TestAppContext, opened: &Opened) -> Option<String> {
    opened
        .state
        .read_with(cx, |state, _| state.status_message().map(|m| m.text))
}

/// Whether the chat of `made` is open, the active tab, and its agent
/// selected.
fn chat_open(cx: &mut TestAppContext, opened: &Opened, made: &Agent) -> bool {
    opened.state.read_with(cx, |state, _| {
        let model = state.model();
        model.tabs().contains(&made.id)
            && model.active_tab() == Some(made.id)
            && model.selected() == Some(made.id)
    })
}

fn tab_open(cx: &mut TestAppContext, opened: &Opened, made: &Agent) -> bool {
    opened
        .state
        .read_with(cx, |state, _| state.model().tabs().contains(&made.id))
}

#[gpui_kit::test]
fn a_branch_record_offers_an_agent_only_where_the_branch_is_local(cx: &mut TestAppContext) {
    let opened = open_with(
        cx,
        ShellOptions {
            command_timeout: Some(Duration::from_secs(5)),
            ..Default::default()
        },
    );
    load(cx, &opened, vec![github_status()]);
    open_tool(cx, &opened, "github:repos");
    let (window, tools) = (opened.window, opened.tools.clone());
    let alpha = item(
        "github.com/octo/alpha",
        "octo/alpha",
        json!({"repository": "github.com/octo/alpha", "default_branch": "main", "stars": 5}),
    );
    tools.answer_items(Ok(page(vec![alpha], None)));
    frame(cx, window);
    click(cx, window, disclosure_id(0));
    let branch = |name: &str| {
        item(
            &format!("github.com/octo/alpha@{name}"),
            if name.is_empty() { "unnamed" } else { name },
            json!({"repository": "github.com/octo/alpha", "branch": name, "commit": "abc1234"}),
        )
    };
    tools.answer_items(Ok(page(vec![branch("feat/x"), branch("")], None)));
    frame(cx, window);

    // Its branch feat/x shown and rested: one match asked, and no button
    // yet.
    click(cx, window, "table-cell-1:1");
    assert_eq!(title(cx, &opened).as_deref(), Some("feat/x"));
    rest(cx, window);
    assert_eq!(matches_asked(&tools), [alpha_branch("feat/x")]);
    assert!(!drawn(cx, window, start_button()));
    assert!(!drawn(cx, window, RECORD_ACTIONS_ID));
    // A source repository has it: the button.
    tools.answer_match(Ok(found(RepoId::new())));
    frame(cx, window);
    with_window(cx, window, |window, _| {
        let buttons = window
            .within(RECORD_ACTIONS_ID)
            .find_all_by_role(Role::Button);
        assert_eq!(buttons.len(), 1);
        assert_eq!(buttons[0].label(), Some(START_AGENT_LABEL));
    });
    // The same record shown again (Settings, then its row): nothing asked
    // again, and the button is there.
    click(cx, window, RailEntry::Settings.element_id());
    click(cx, window, "table-cell-1:1");
    rest(cx, window);
    assert_eq!(right_view(cx, &opened), RightView::Record);
    assert!(drawn(cx, window, start_button()));
    assert_eq!(matches_asked(&tools).len(), 1);

    // Shown anew (the repository's record, which asks nothing, then the
    // branch), with each answer that draws no button: no repository, no
    // such local branch, a failure, no answer in the command timeout. None
    // says anything, and none is asked again while the record stays.
    let not_here = [
        Some(Ok(RepoMatch {
            repo_id: None,
            branch_exists: false,
        })),
        Some(Ok(RepoMatch {
            repo_id: Some(RepoId::new()),
            branch_exists: false,
        })),
        Some(Err(FakeTools::api_error(
            400,
            "bad_request",
            "`branch` is at most 1024 bytes",
        ))),
        None,
    ];
    for (n, answer) in not_here.into_iter().enumerate() {
        click(cx, window, "table-cell-0:1");
        assert_eq!(title(cx, &opened).as_deref(), Some("octo/alpha"));
        rest(cx, window);
        assert_eq!(
            matches_asked(&tools).len(),
            n + 1,
            "the repository asks nothing"
        );
        click(cx, window, "table-cell-1:1");
        rest(cx, window);
        assert_eq!(matches_asked(&tools).len(), n + 2, "asked again");
        assert!(!drawn(cx, window, start_button()));
        match answer {
            Some(answer) => tools.answer_match(answer),
            None => {
                cx.executor().advance_clock(Duration::from_secs(6));
                // A late answer is never used.
                tools.answer_match(Ok(found(RepoId::new())));
            }
        }
        frame(cx, window);
        assert!(!drawn(cx, window, start_button()), "case {n}");
        assert!(!drawn(cx, window, RECORD_ACTIONS_ID), "case {n}");
        assert_eq!(notice(cx, window), None, "case {n}");
        frame(cx, window);
        assert_eq!(matches_asked(&tools).len(), n + 2, "case {n}: asked once");
    }

    // A branch whose name is empty offers nothing, and asks nothing.
    click(cx, window, "table-cell-2:1");
    assert_eq!(title(cx, &opened).as_deref(), Some("unnamed"));
    rest(cx, window);
    assert_eq!(matches_asked(&tools).len(), 5);
    assert!(!drawn(cx, window, RECORD_ACTIONS_ID));

    // An issue's detail asks no match.
    open_tool(cx, &opened, "github:issues");
    tools.answer_items(Ok(page(vec![issue(7, "Crash on save")], None)));
    frame(cx, window);
    click(cx, window, "table-cell-0:1");
    assert_eq!(title(cx, &opened).as_deref(), Some("Crash on save"));
    rest(cx, window);
    assert!(drawn(cx, window, create_button()));
    assert!(!drawn(cx, window, start_button()));
    assert_eq!(matches_asked(&tools).len(), 5);
}

#[gpui_kit::test]
fn passing_over_rows_quickly_asks_no_match_and_resting_on_one_asks_once(cx: &mut TestAppContext) {
    let (opened, view) = tool_of(cx, github_status(), "github:pulls");
    let (window, tools) = (opened.window, opened.tools.clone());
    with_window(cx, window, |window, _| window.activate_window());
    let pulls = (1..=6).map(|n| pull(n, &format!("fix-{n}"))).collect();
    tools.answer_items(Ok(page(pulls, None)));
    frame(cx, window);

    // Five pull requests, each shown for half the moment before Down moves
    // on: each detail is drawn, and nothing is asked, though more than the
    // moment passes in all.
    click(cx, window, "table-cell-0:1");
    for n in 1..=5u64 {
        assert_eq!(title(cx, &opened), Some(format!("Pull request {n}")));
        cx.executor().advance_clock(MATCH_REST / 2);
        frame(cx, window);
        if n < 5 {
            press(cx, window, "down");
        }
    }
    assert_eq!(selected_row(cx, &view), Some(4));
    assert_eq!(matches_asked(&tools), [], "passing over asks nothing");

    // Resting on the fifth: asked once the moment has passed since it was
    // shown, for it, and never again while it stays.
    cx.executor()
        .advance_clock(MATCH_REST / 2 - Duration::from_millis(1));
    frame(cx, window);
    assert_eq!(matches_asked(&tools), [], "not before the moment");
    cx.executor().advance_clock(Duration::from_millis(1));
    frame(cx, window);
    assert_eq!(matches_asked(&tools), [alpha_branch("fix-5")]);
    tools.answer_match(Ok(found(RepoId::new())));
    frame(cx, window);
    assert!(drawn(cx, window, start_button()));
    cx.executor().advance_clock(MATCH_REST * 4);
    frame(cx, window);
    assert_eq!(matches_asked(&tools).len(), 1);
}

// A record shown, then the right dock shows something else before the
// moment has passed: nothing is asked, and the match starts again once the
// record is shown again.
#[gpui_kit::test]
fn a_match_is_asked_only_while_the_pane_shows_the_record(cx: &mut TestAppContext) {
    let opened = open_with(cx, ShellOptions::default());
    let (window, tools) = (opened.window, opened.tools.clone());
    load(cx, &opened, vec![github_status()]);
    open_tool(cx, &opened, "github:pulls");
    tools.answer_items(Ok(page(vec![pull(7, "fix-save")], None)));
    frame(cx, window);
    click(cx, window, "table-cell-0:1");
    assert_eq!(title(cx, &opened).as_deref(), Some("Pull request 7"));
    cx.executor().advance_clock(MATCH_REST / 2);
    frame(cx, window);
    click(cx, window, RailEntry::Settings.element_id());
    assert_eq!(
        right_view(cx, &opened),
        RightView::Entry(RailEntry::Settings)
    );
    cx.executor().advance_clock(MATCH_REST * 4);
    frame(cx, window);
    assert_eq!(matches_asked(&tools), [], "not while Settings shows");

    // Shown again: a new rest, then one ask.
    click(cx, window, "table-cell-0:1");
    assert_eq!(right_view(cx, &opened), RightView::Record);
    assert_eq!(matches_asked(&tools), []);
    rest(cx, window);
    assert_eq!(matches_asked(&tools), [alpha_branch("fix-save")]);
    tools.answer_match(Ok(found(RepoId::new())));
    frame(cx, window);
    assert!(drawn(cx, window, start_button()));
}

// A rest is dropped when the selection moves on to a record that offers no
// start, or to none.
#[gpui_kit::test]
fn a_rest_is_dropped_when_the_selection_moves_to_no_start_or_none(cx: &mut TestAppContext) {
    let opened = open_with(cx, ShellOptions::default());
    let (window, tools) = (opened.window, opened.tools.clone());
    load(cx, &opened, vec![github_status()]);
    open_tool(cx, &opened, "github:pulls");
    tools.answer_items(Ok(page(vec![pull(7, "fix-save")], None)));
    frame(cx, window);

    // To a ticket, which offers no start.
    click(cx, window, "table-cell-0:1");
    cx.executor().advance_clock(MATCH_REST / 2);
    frame(cx, window);
    let seven = SelectedRecord {
        tool_id: "github:issues".into(),
        plugin_id: "github".into(),
        resource: "issue".into(),
        item: issue(7, "Crash on save"),
    };
    opened
        .state
        .update(cx, |state, cx| state.select_record(seven, cx));
    frame(cx, window);
    assert_eq!(title(cx, &opened).as_deref(), Some("Crash on save"));
    cx.executor().advance_clock(MATCH_REST * 4);
    frame(cx, window);
    assert_eq!(matches_asked(&tools), [], "nothing asked for the ticket");

    // To none: the record's tool leaves the rail.
    click(cx, window, "table-cell-0:1");
    assert_eq!(title(cx, &opened).as_deref(), Some("Pull request 7"));
    cx.executor().advance_clock(MATCH_REST / 2);
    frame(cx, window);
    github_tools_leave(cx, &opened);
    cx.executor().advance_clock(MATCH_REST * 4);
    frame(cx, window);
    assert_eq!(matches_asked(&tools), [], "nothing asked for no record");
}

// A match that drew nothing because the link was down is asked again when
// it comes back; one the daemon answered stays as it was.
#[gpui_kit::test]
fn a_match_lost_with_the_link_is_asked_again_when_it_returns(cx: &mut TestAppContext) {
    let opened = pull_shown(cx, "fix-save", ShellOptions::default());
    let (window, tools) = (opened.window, opened.tools.clone());
    tools.answer_match(Err(LinkError::NotConnected));
    frame(cx, window);
    assert!(!drawn(cx, window, start_button()));
    for connection in [Connection::Reconnecting, Connection::Connected] {
        dispatch(cx, &opened, Action::ConnectionChanged(connection));
    }
    rest(cx, window);
    assert_eq!(
        matches_asked(&tools),
        [alpha_branch("fix-save"), alpha_branch("fix-save")]
    );
    // Answered by the daemon this time: no such branch. The link drops and
    // returns: that answer stands, and nothing is asked.
    tools.answer_match(Ok(RepoMatch {
        repo_id: None,
        branch_exists: false,
    }));
    frame(cx, window);
    assert!(!drawn(cx, window, start_button()));
    for connection in [Connection::Reconnecting, Connection::Connected] {
        dispatch(cx, &opened, Action::ConnectionChanged(connection));
    }
    rest(cx, window);
    assert_eq!(matches_asked(&tools).len(), 2);
    // Nor is one the daemon refused.
    click(cx, window, "table-cell-1:1");
    rest(cx, window);
    tools.answer_match(Err(FakeTools::api_error(400, "bad_request", "no")));
    frame(cx, window);
    for connection in [Connection::Reconnecting, Connection::Connected] {
        dispatch(cx, &opened, Action::ConnectionChanged(connection));
    }
    rest(cx, window);
    assert_eq!(matches_asked(&tools).len(), 3);
}

// A press on the button drawn for #7, after the selection moved to #8 and
// back to #7 with no frame between: the match was dropped with the move, so
// nothing is asked, and #7 is asked anew.
#[gpui_kit::test]
fn a_press_after_the_selection_left_and_came_back_asks_nothing(cx: &mut TestAppContext) {
    let (opened, _) = start_offered(cx, "fix-save", ShellOptions::default());
    let (window, tools) = (opened.window, opened.tools.clone());
    let at = with_window(cx, window, |window, _| {
        window.find(start_button()).bounds().center()
    });
    with_window(cx, window, |window, cx| window.pointer_move(at, None, cx));
    for record in [selected_pull(8, "other"), selected_pull(7, "fix-save")] {
        opened
            .state
            .update(cx, |state, cx| state.select_record(record, cx));
    }
    cx.update_window(window.into(), |_, window, cx| {
        let down = MouseDownEvent {
            button: MouseButton::Left,
            position: at,
            modifiers: Modifiers::default(),
            click_count: 1,
            first_mouse: false,
        };
        let up = MouseUpEvent {
            button: MouseButton::Left,
            position: at,
            modifiers: Modifiers::default(),
            click_count: 1,
        };
        window.dispatch_event(down.to_platform_input(), cx);
        window.dispatch_event(up.to_platform_input(), cx);
    })
    .unwrap();
    frame(cx, window);
    assert!(!dialog_open(cx, window), "nothing asked");
    assert!(tools.agent_starts().is_empty());
    assert!(!drawn(cx, window, start_button()));
    rest(cx, window);
    assert_eq!(
        matches_asked(&tools),
        [alpha_branch("fix-save"), alpha_branch("fix-save")]
    );
}

#[gpui_kit::test]
fn starting_an_agent_asks_first_and_sends_what_it_named(cx: &mut TestAppContext) {
    let (opened, repo) = start_offered(cx, "fix-save", ShellOptions::default());
    let (window, tools) = (opened.window, opened.tools.clone());
    with_window(cx, window, |window, _| window.activate_window());

    // Pressed: the question, and nothing sent.
    click(cx, window, start_button());
    assert!(dialog_open(cx, window));
    assert_eq!(
        label_of(cx, window, START_AGENT_TITLE_ID).as_deref(),
        Some("Start an agent from this branch?")
    );
    assert_eq!(
        label_of(cx, window, START_AGENT_DESCRIPTION_ID).as_deref(),
        Some(
            "The branch of pull request #7 is listed by GitHub. Starting checks out your local \
             branch of that name, as it is now, into a new worktree on this computer: nothing \
             is fetched, so it may not be the latest, and it may hold files someone else wrote. \
             No git hook runs on them. Git LFS files stay as pointers. No agent runs until you \
             send it a message. Once you do, the branch's own files can instruct the agent and \
             run commands on this computer."
        )
    );
    assert_eq!(
        label_of(cx, window, START_AGENT_CANCEL_ID).as_deref(),
        Some("Cancel")
    );
    assert_eq!(
        label_of(cx, window, START_AGENT_CONFIRM_ID).as_deref(),
        Some("Start agent")
    );
    assert!(
        is_focused(cx, window, START_AGENT_CANCEL_ID),
        "Cancel is the default"
    );
    with_window(cx, window, |window, _| {
        assert_eq!(window.find_all_by_role(Role::AlertDialog).len(), 1);
        for id in [START_AGENT_TITLE_ID, START_AGENT_DESCRIPTION_ID] {
            assert_eq!(window.find(id).role(), Some(Role::Label), "{id}");
        }
        for id in [START_AGENT_CANCEL_ID, START_AGENT_CONFIRM_ID] {
            assert_eq!(window.find(id).role(), Some(Role::Button), "{id}");
        }
    });
    assert!(tools.agent_starts().is_empty(), "nothing sent on the press");

    // Enter closes it, even with the focus moved to Start agent by Tab;
    // Cancel, Escape and the window closing its dialogs close it too.
    press(cx, window, "enter");
    assert!(!dialog_open(cx, window), "Enter is Cancel");
    assert!(tools.agent_starts().is_empty());
    click(cx, window, start_button());
    press(cx, window, "tab");
    assert!(is_focused(cx, window, START_AGENT_CONFIRM_ID));
    press(cx, window, "enter");
    assert!(
        !dialog_open(cx, window),
        "Enter is Cancel on Start agent too"
    );
    assert!(tools.agent_starts().is_empty());
    click(cx, window, start_button());
    click(cx, window, START_AGENT_CANCEL_ID);
    assert!(!dialog_open(cx, window));
    assert!(tools.agent_starts().is_empty());
    click(cx, window, start_button());
    press(cx, window, "escape");
    assert!(!dialog_open(cx, window));
    assert!(tools.agent_starts().is_empty());
    click(cx, window, start_button());
    with_window(cx, window, |window, cx| window.close_dialog(cx));
    frame(cx, window);
    assert!(!dialog_open(cx, window));
    click(cx, window, start_button());
    with_window(cx, window, |window, cx| window.close_all_dialogs(cx));
    frame(cx, window);
    assert!(!dialog_open(cx, window));
    assert!(
        tools
            .calls
            .borrow()
            .iter()
            .all(|call| !matches!(call, ToolCall::AgentFromBranch { .. })),
        "each time, nothing sent"
    );

    // Pressed again; while it is open a newer copy of #7 arrives whose
    // branch is "other", and the selection moves to #8: the question keeps
    // what it asked, and Start agent sends exactly one start, for what it
    // named.
    click(cx, window, start_button());
    opened.state.update(cx, |state, cx| {
        state.refresh_selected("github", "pull_request", &newer(pull(7, "other")), cx)
    });
    rest(cx, window);
    opened.state.update(cx, |state, cx| {
        state.select_record(selected_pull(8, "other"), cx)
    });
    rest(cx, window);
    assert!(dialog_open(cx, window));
    assert_eq!(title(cx, &opened).as_deref(), Some("Pull request 8"));
    assert_eq!(
        label_of(cx, window, START_AGENT_DESCRIPTION_ID).as_deref(),
        Some(START_QUESTION_7)
    );
    click(cx, window, START_AGENT_CONFIRM_ID);
    assert!(!dialog_open(cx, window));
    assert_eq!(tools.agent_starts(), [(repo, "fix-save".to_owned())]);
    // The question was open long enough to finish coming in: it takes its
    // exit animation to leave.
    settle(cx, window);

    // #8's own match answered, its button is drawn, and disabled while #7's
    // start waits: a press asks nothing.
    assert_eq!(
        matches_asked(&tools),
        [
            alpha_branch("fix-save"),
            alpha_branch("other"),
            alpha_branch("other")
        ]
    );
    tools.answer_match(Ok(found(RepoId::new())));
    let other = RepoId::new();
    tools.answer_match(Ok(found(other)));
    frame(cx, window);
    assert_eq!(disabled(cx, window, start_button()), Some(true));
    click(cx, window, start_button());
    assert!(!dialog_open(cx, window), "disabled while it waits");
    assert_eq!(tools.agent_starts().len(), 1);
    let refused = || {
        FakeTools::api_error(
            409,
            "branch_not_found",
            "the repository has no local branch of that name",
        )
    };
    tools.answer_agent(Err(refused()));
    frame(cx, window);
    assert_eq!(disabled(cx, window, start_button()), Some(false));

    // A double click on Start agent: one start.
    click(cx, window, start_button());
    with_window(cx, window, |window, cx| {
        window.double_click(START_AGENT_CONFIRM_ID, cx)
    });
    frame(cx, window);
    assert!(!dialog_open(cx, window));
    assert_eq!(tools.agent_starts()[1..], [(other, "other".to_owned())]);
    tools.answer_agent(Err(refused()));
    frame(cx, window);

    // Enter held down on the button, where the focus went back once Start
    // agent was chosen: nothing more while it waits.
    start_agent(cx, window);
    assert_eq!(tools.agent_starts().len(), 3);
    assert!(is_focused(cx, window, start_button()));
    hold(cx, window, "enter");
    assert!(!dialog_open(cx, window));
    assert_eq!(tools.agent_starts().len(), 3);
    tools.answer_agent(Err(refused()));
    frame(cx, window);

    // Enter held down in the question, on Start agent: it closes the
    // question, as Cancel, and sends nothing.
    click(cx, window, start_button());
    press(cx, window, "tab");
    assert!(is_focused(cx, window, START_AGENT_CONFIRM_ID));
    hold(cx, window, "enter");
    settle(cx, window);
    assert!(!dialog_open(cx, window));
    assert_eq!(tools.agent_starts().len(), 3);
}

// In a Workspace whose runtime is another machine, the match, the checkout
// and the agent's commands happen there, and the question says so, naming
// the runtime as the banner does and never the Workspace as if it were the
// machine: here the Workspace "Build box" and its runtime dev@build.example.
#[gpui_kit::test]
fn the_start_question_says_the_runtime_is_another_machine(cx: &mut TestAppContext) {
    let (opened, _) = start_offered(
        cx,
        "fix-save",
        ShellOptions {
            workspace_name: Some("Build box".into()),
            workspace_is_remote: true,
            runtime_name: Some("dev@build.example".into()),
            ..Default::default()
        },
    );
    let window = opened.window;
    click(cx, window, start_button());
    let asked = label_of(cx, window, START_AGENT_DESCRIPTION_ID).unwrap();
    assert_eq!(
        asked,
        "The branch of pull request #7 is listed by GitHub. Starting checks out the branch of \
         that name in the repository on dev@build.example, as it is there now, into a new \
         worktree on that machine: nothing is fetched, so it may not be the latest, and it may \
         hold files someone else wrote. No git hook runs on them. Git LFS files stay as pointers. \
         No agent runs until you send it a message. Once you do, the branch's own files can \
         instruct the agent and run commands on that machine."
    );
    assert!(!asked.contains("Build box"), "{asked}");
    assert!(!asked.contains("this computer"), "{asked}");
}

#[gpui_kit::test]
fn a_match_is_used_only_for_the_record_it_answered(cx: &mut TestAppContext) {
    let opened = pull_shown(cx, "fix-save", ShellOptions::default());
    let (window, tools) = (opened.window, opened.tools.clone());

    // Before #7's match is answered, a newer copy of #7 arrives with the
    // branch "fix-save-2": it is asked anew, and the first answer is never
    // used.
    opened.state.update(cx, |state, cx| {
        state.refresh_selected("github", "pull_request", &newer(pull(7, "fix-save-2")), cx)
    });
    rest(cx, window);
    assert_eq!(
        matches_asked(&tools),
        [alpha_branch("fix-save"), alpha_branch("fix-save-2")]
    );
    let (first, second) = (RepoId::new(), RepoId::new());
    tools.answer_match(Ok(found(first)));
    frame(cx, window);
    assert!(!drawn(cx, window, start_button()));
    tools.answer_match(Ok(found(second)));
    frame(cx, window);
    assert!(drawn(cx, window, start_button()));
    start_agent(cx, window);
    assert_eq!(tools.agent_starts(), [(second, "fix-save-2".to_owned())]);
    tools.answer_agent(Err(FakeTools::api_error(
        409,
        "branch_not_found",
        "the repository has no local branch of that name",
    )));
    frame(cx, window);

    // The selection moves to #8 and back to #7: #7 is asked again, and no
    // button is drawn until that answer (#8's, which comes first, is never
    // used for it).
    click(cx, window, "table-cell-1:1");
    assert_eq!(title(cx, &opened).as_deref(), Some("Pull request 8"));
    rest(cx, window);
    click(cx, window, "table-cell-0:1");
    assert_eq!(title(cx, &opened).as_deref(), Some("Pull request 7"));
    rest(cx, window);
    assert_eq!(
        matches_asked(&tools)[2..],
        [alpha_branch("other"), alpha_branch("fix-save")]
    );
    assert!(!drawn(cx, window, start_button()));
    tools.answer_match(Ok(found(RepoId::new())));
    frame(cx, window);
    assert!(!drawn(cx, window, start_button()));
    let again = RepoId::new();
    tools.answer_match(Ok(found(again)));
    frame(cx, window);
    assert!(drawn(cx, window, start_button()));

    // A press on the button drawn for #7, before a frame shows what changed:
    // the selection moved to #8, or a newer copy of #7 changed its branch.
    // Each asks nothing.
    let at = with_window(cx, window, |window, _| {
        window.find(start_button()).bounds().center()
    });
    with_window(cx, window, |window, cx| window.pointer_move(at, None, cx));
    let press_at = |window: &mut gpui_kit::Window, cx: &mut gpui_kit::App| {
        let down = MouseDownEvent {
            button: MouseButton::Left,
            position: at,
            modifiers: Modifiers::default(),
            click_count: 1,
            first_mouse: false,
        };
        let up = MouseUpEvent {
            button: MouseButton::Left,
            position: at,
            modifiers: Modifiers::default(),
            click_count: 1,
        };
        window.dispatch_event(down.to_platform_input(), cx);
        window.dispatch_event(up.to_platform_input(), cx);
    };
    cx.update_window(window.into(), |_, window, cx| {
        opened.state.update(cx, |state, cx| {
            state.refresh_selected("github", "pull_request", &newer(pull(7, "moved")), cx)
        });
        press_at(window, cx);
    })
    .unwrap();
    frame(cx, window);
    assert!(
        !dialog_open(cx, window),
        "nothing asked of a branch not shown"
    );
    // Drawn for the newer copy once rested and answered, then the selection
    // moves.
    rest(cx, window);
    assert_eq!(matches_asked(&tools).last(), Some(&alpha_branch("moved")));
    tools.answer_match(Ok(found(again)));
    frame(cx, window);
    assert!(drawn(cx, window, start_button()));
    cx.update_window(window.into(), |_, window, cx| {
        opened.state.update(cx, |state, cx| {
            state.select_record(selected_pull(8, "other"), cx)
        });
        press_at(window, cx);
    })
    .unwrap();
    frame(cx, window);
    assert!(
        !dialog_open(cx, window),
        "nothing asked of a record not shown"
    );
    assert_eq!(tools.agent_starts().len(), 1);
}

// The answer came while the pane showed the record, the model's event
// after the owner moved on: the chat does not open, and a notification says
// where the agent is.
#[gpui_kit::test]
fn a_late_agent_event_opens_no_chat_where_the_owner_went(cx: &mut TestAppContext) {
    let (opened, repo) = start_offered(
        cx,
        "feat/x",
        ShellOptions {
            connection_info: Some(fake_connection()),
            ..Default::default()
        },
    );
    let (window, tools) = (opened.window, opened.tools.clone());

    // Another record selected before the event.
    start_agent(cx, window);
    let mercury = started("Mercury", repo);
    tools.answer_agent(Ok(mercury.clone()));
    frame(cx, window);
    assert!(
        !tab_open(cx, &opened, &mercury),
        "not before the model has it"
    );
    assert_eq!(notice(cx, window), None);
    click(cx, window, "table-cell-1:1");
    assert_eq!(title(cx, &opened).as_deref(), Some("Pull request 8"));
    agent_created(cx, &opened, &mercury, 10);
    assert!(!tab_open(cx, &opened, &mercury));
    assert_eq!(notice(cx, window).as_deref(), Some(AGENT_STARTED_TEXT));
    assert_eq!(title(cx, &opened).as_deref(), Some("Pull request 8"));

    // Settings shown in the right dock before the event.
    clear_notices(cx, window);
    click(cx, window, "table-cell-0:1");
    rest(cx, window);
    tools.answer_match(Ok(found(repo)));
    tools.answer_match(Ok(found(repo)));
    frame(cx, window);
    start_agent(cx, window);
    let mars = started("Mars", repo);
    tools.answer_agent(Ok(mars.clone()));
    frame(cx, window);
    click(cx, window, RailEntry::Settings.element_id());
    agent_created(cx, &opened, &mars, 11);
    assert!(!tab_open(cx, &opened, &mars));
    assert_eq!(
        right_view(cx, &opened),
        RightView::Entry(RailEntry::Settings)
    );
    assert_eq!(notice(cx, window).as_deref(), Some(AGENT_STARTED_TEXT));
}

#[gpui_kit::test]
fn starting_an_agent_creates_it_on_the_branch_and_opens_its_chat(cx: &mut TestAppContext) {
    let (opened, repo) = start_offered(
        cx,
        "feat/x",
        ShellOptions {
            connection_info: Some(fake_connection()),
            ..Default::default()
        },
    );
    let (window, tools) = (opened.window, opened.tools.clone());

    // Pressed, then Start agent: one start, the button disabled until the
    // answer.
    start_agent(cx, window);
    assert_eq!(
        tools.calls.borrow().last(),
        Some(&ToolCall::AgentFromBranch {
            repo_id: repo,
            base: "feat/x".into(),
        })
    );
    assert_eq!(disabled(cx, window, start_button()), Some(true));

    // Answered: the status says so, and once the model has the agent its
    // chat opens and it is selected.
    let mercury = started("Mercury", repo);
    tools.answer_agent(Ok(mercury.clone()));
    frame(cx, window);
    assert_eq!(
        status_text(cx, &opened).as_deref(),
        Some("Agent Mercury created")
    );
    assert!(
        !tab_open(cx, &opened, &mercury),
        "not before the model has it"
    );
    agent_created(cx, &opened, &mercury, 10);
    assert!(chat_open(cx, &opened, &mercury));
    assert_eq!(notice(cx, window), None);
    assert_eq!(right_view(cx, &opened), RightView::Record);
    assert_eq!(disabled(cx, window, start_button()), Some(false));

    // Its event before the answer: the chat opens with the answer.
    start_agent(cx, window);
    let mars = started("Mars", repo);
    agent_created(cx, &opened, &mars, 11);
    assert!(!tab_open(cx, &opened, &mars));
    tools.answer_agent(Ok(mars.clone()));
    frame(cx, window);
    assert!(chat_open(cx, &opened, &mars));
    assert_eq!(
        status_text(cx, &opened).as_deref(),
        Some("Agent Mars created")
    );

    // The selection moved to #8 while it waited: no tab opens, the status
    // is set, and a notification says where the agent is.
    start_agent(cx, window);
    click(cx, window, "table-cell-1:1");
    assert_eq!(title(cx, &opened).as_deref(), Some("Pull request 8"));
    let venus = started("Venus", repo);
    tools.answer_agent(Ok(venus.clone()));
    agent_created(cx, &opened, &venus, 12);
    assert!(!tab_open(cx, &opened, &venus));
    assert_eq!(
        status_text(cx, &opened).as_deref(),
        Some("Agent Venus created")
    );
    assert_eq!(notice(cx, window).as_deref(), Some(AGENT_STARTED_TEXT));

    // Settings shown in the right dock while it waited: the same.
    clear_notices(cx, window);
    click(cx, window, "table-cell-0:1");
    rest(cx, window);
    tools.answer_match(Ok(found(repo)));
    tools.answer_match(Ok(found(repo)));
    frame(cx, window);
    start_agent(cx, window);
    click(cx, window, RailEntry::Settings.element_id());
    let earth = started("Earth", repo);
    tools.answer_agent(Ok(earth.clone()));
    agent_created(cx, &opened, &earth, 13);
    assert!(!tab_open(cx, &opened, &earth));
    assert_eq!(
        right_view(cx, &opened),
        RightView::Entry(RailEntry::Settings)
    );
    assert_eq!(notice(cx, window).as_deref(), Some(AGENT_STARTED_TEXT));

    // The tool leaves the rail while it waits: the same, and nothing is
    // left disabled once it is back.
    clear_notices(cx, window);
    click(cx, window, "table-cell-0:1");
    assert_eq!(disabled(cx, window, start_button()), Some(false));
    start_agent(cx, window);
    github_tools_leave(cx, &opened);
    let jupiter = started("Jupiter", repo);
    tools.answer_agent(Ok(jupiter.clone()));
    agent_created(cx, &opened, &jupiter, 14);
    assert!(!tab_open(cx, &opened, &jupiter));
    assert_eq!(notice(cx, window).as_deref(), Some(AGENT_STARTED_TEXT));
    load(cx, &opened, vec![github_status()]);
    tools.answer_items(Ok(page(vec![pull(7, "feat/x")], None)));
    frame(cx, window);
    click(cx, window, "table-cell-0:1");
    rest(cx, window);
    tools.answer_match(Ok(found(repo)));
    frame(cx, window);
    assert_eq!(disabled(cx, window, start_button()), Some(false));
    assert_eq!(tools.agent_starts().len(), 5);
}

#[gpui_kit::test]
fn a_start_that_fails_or_gets_no_answer_says_what_to_do(cx: &mut TestAppContext) {
    let (opened, repo) = start_offered(
        cx,
        "fix-save",
        ShellOptions {
            command_timeout: Some(Duration::from_secs(5)),
            ..Default::default()
        },
    );
    let (window, tools) = (opened.window, opened.tools.clone());
    let still_there = |cx: &mut TestAppContext| {
        assert_eq!(disabled(cx, window, start_button()), Some(false));
        assert_eq!(right_view(cx, &opened), RightView::Record);
        assert_eq!(title(cx, &opened).as_deref(), Some("Pull request 7"));
    };

    // Refused: the app's sentence, which says what to do.
    for (code, said) in [
        (
            "branch_not_fetched",
            "Some of the branch's files are not in that repository (it is a partial clone), and \
             nothing is downloaded for a start, so no agent was started. They arrive when the \
             branch is checked out there by hand; your own git hooks then run on its files.",
        ),
        (
            "checkout_not_safe",
            "SmithAgents could not make sure that none of your git hooks would run on the \
             branch's files, so nothing was checked out and no agent was started. If you check \
             the branch out yourself, your own git hooks run on its files.",
        ),
    ] {
        start_agent(cx, window);
        tools.answer_agent(Err(FakeTools::api_error(409, code, "the daemon's words")));
        frame(cx, window);
        assert_eq!(notice(cx, window).as_deref(), Some(said));
        still_there(cx);
        clear_notices(cx, window);
    }

    // No answer within the command timeout.
    start_agent(cx, window);
    cx.executor().advance_clock(Duration::from_secs(4));
    frame(cx, window);
    assert_eq!(
        disabled(cx, window, start_button()),
        Some(true),
        "still waiting before the timeout"
    );
    assert_eq!(notice(cx, window), None);
    cx.executor().advance_clock(Duration::from_secs(2));
    frame(cx, window);
    assert_eq!(notice(cx, window).as_deref(), Some(START_AGENT_SILENT_TEXT));
    still_there(cx);
    // A late answer opens nothing and says nothing more: the wait was given
    // up.
    let late = started("Saturn", repo);
    tools.answer_agent(Ok(late.clone()));
    agent_created(cx, &opened, &late, 20);
    assert!(!tab_open(cx, &opened, &late));
    assert_eq!(status_text(cx, &opened), None);
    assert_eq!(notice(cx, window).as_deref(), Some(START_AGENT_SILENT_TEXT));

    // The link is lost while the question is open, and Start agent is then
    // chosen: the link refuses at once, which the pane says.
    clear_notices(cx, window);
    click(cx, window, start_button());
    dispatch(
        cx,
        &opened,
        Action::ConnectionChanged(Connection::Reconnecting),
    );
    click(cx, window, START_AGENT_CONFIRM_ID);
    tools.answer_agent(Err(LinkError::NotConnected));
    frame(cx, window);
    assert_eq!(notice(cx, window).as_deref(), Some(NOT_CONNECTED_TEXT));
    still_there(cx);

    // The connection drops while a start waits: given up at once, and said
    // the same way.
    clear_notices(cx, window);
    dispatch(
        cx,
        &opened,
        Action::ConnectionChanged(Connection::Connected),
    );
    start_agent(cx, window);
    dispatch(
        cx,
        &opened,
        Action::ConnectionChanged(Connection::Reconnecting),
    );
    assert_eq!(notice(cx, window).as_deref(), Some(START_AGENT_SILENT_TEXT));
    still_there(cx);

    // A late answer: nothing more.
    let later = started("Uranus", repo);
    tools.answer_agent(Ok(later.clone()));
    agent_created(cx, &opened, &later, 21);
    assert!(!tab_open(cx, &opened, &later));
    assert_ne!(
        status_text(cx, &opened).as_deref(),
        Some("Agent Uranus created")
    );
    assert_eq!(notice(cx, window).as_deref(), Some(START_AGENT_SILENT_TEXT));
    assert_eq!(tools.agent_starts().len(), 5);
}
