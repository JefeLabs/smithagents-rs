//! Headless checks of "Save this filter as a monitor…" on a tool's table: the
//! button is in every tool view's toolbar row while the shell has monitor
//! commands and is connected (also for a plugin that offers no action of its
//! own, and for one that is not ready); a press opens the monitor sheet with
//! the filter the table holds at that moment (the view's preset with the
//! chips' changes; a table that is not filtered saves the empty filter and
//! the sheet says so); nothing is sent by the press itself.
//!
//! Every shell here is offline, its tool commands a [`FakeTools`] and its
//! monitor commands a [`FakeMonitors`]. Kit names are imported one by one:
//! with `test-support` on, a glob import would bring in GPUI's `test`
//! attribute and shadow the built-in `#[test]`.

mod common;

use std::rc::Rc;
use std::time::Duration;

use common::monitors::{monitor, FakeMonitors, FakeNotifier, MonitorCall};
use common::tools::{github_status, item, needs_auth, page, with_state, FakeTools};
use common::ui::open_shell_options;
use gpui_kit::base::Root;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AppContext as _, ElementId, Entity, TestAppContext, WindowHandle};
use serde_json::json;
use smithagents_app::model::{Action, Connection};
use smithagents_app::monitor_form_vm::NO_CONDITION_TEXT;
use smithagents_app::shell::ShellOptions;
use smithagents_app::shell_state::ShellState;
use smithagents_app::tools_vm::tool_button_id;
use smithagents_app::views::filter_bar::{filter_chip_id, filter_item_id};
use smithagents_app::views::monitor_sheet::{
    MONITOR_SHEET_CONTEXT_ID, MONITOR_SHEET_NOTE_ID, MONITOR_SHEET_SAVE_ID, MONITOR_SHEET_TITLE_ID,
};
use smithagents_app::views::tool_view::{SAVE_AS_MONITOR_ID, TOOL_ACTIONS_ID};
use smithagents_core::monitor::MonitorTarget;
use smithagents_core::plugin::PluginStatus;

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

fn choose(cx: &mut TestAppContext, window: WindowHandle<Root>, id: impl Into<ElementId>) {
    let id = id.into();
    with_window(cx, window, |window, cx| {
        window.within("popup-menu").click(id, cx)
    });
    frame(cx, window);
}

fn drawn(cx: &mut TestAppContext, window: WindowHandle<Root>, id: impl Into<ElementId>) -> bool {
    let id = id.into();
    with_window(cx, window, |window, _| window.try_find(id).is_some())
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

struct Opened {
    window: WindowHandle<Root>,
    state: Entity<ShellState>,
    fake: Rc<FakeMonitors>,
}

/// A shell in a tall window with `status` loaded and its tool `id` open, its
/// first page answered with one record. `commands`: whether the shell has
/// monitor commands; `connection`: what the model says.
fn open_tool(
    cx: &mut TestAppContext,
    status: PluginStatus,
    id: &str,
    commands: bool,
    connection: Connection,
) -> Opened {
    cx.update(|cx| cx.set_reduce_motion(true));
    let tools = Rc::new(FakeTools::default());
    let fake = Rc::new(FakeMonitors::default());
    fake.answer_monitors(Ok(vec![]));
    fake.answer_open_alerts(Ok(vec![]));
    let mut options = ShellOptions {
        tool_commands: Some(tools.clone()),
        monitor_commands: commands.then(|| fake.clone() as _),
        command_timeout: Some(TIMEOUT),
        notifier: Some(Rc::new(FakeNotifier::default())),
        ..Default::default()
    };
    options.model.apply(Action::ConnectionChanged(connection));
    let (window, shell) = open_shell_options(cx, options, (1200., 1400.));
    let state = shell.read_with(cx, |shell, _| shell.state().clone());
    frame(cx, window);
    let tool_list = status.tools.clone();
    state.update(cx, |state, cx| {
        state.dispatch(
            Action::PluginsLoaded {
                plugins: vec![status],
                tools: tool_list,
            },
            cx,
        )
    });
    frame(cx, window);
    click(cx, window, tool_button_id(id));
    tools.answer_items(Ok(page(
        vec![item(
            "github.com/octo/alpha#7",
            "Crash on save",
            json!({"repository": "github.com/octo/alpha", "status": "open", "author": "octo"}),
        )],
        None,
    )));
    frame(cx, window);
    Opened {
        window,
        state,
        fake,
    }
}

fn connected(cx: &mut TestAppContext, id: &str) -> Opened {
    open_tool(cx, github_status(), id, true, Connection::Connected)
}

fn creates(fake: &FakeMonitors) -> Vec<MonitorCall> {
    fake.sent()
        .into_iter()
        .filter(|call| matches!(call, MonitorCall::Create(_)))
        .collect()
}

#[gpui_kit::test]
fn every_tool_view_offers_save_as_monitor_and_pressing_it_opens_the_sheet(cx: &mut TestAppContext) {
    // The GitHub fixture offers no toolbar action, and the button is still
    // drawn: the row exists for it.
    for (tool, context) in [
        ("github:pulls", "On Pull requests, in GitHub."),
        ("github:issues", "On Issues, in GitHub."),
    ] {
        let opened = connected(cx, tool);
        let window = opened.window;
        assert!(drawn(cx, window, TOOL_ACTIONS_ID), "{tool}: the row");
        assert_eq!(
            text(cx, window, SAVE_AS_MONITOR_ID).as_deref(),
            Some("Save this filter as a monitor…"),
            "{tool}"
        );
        assert!(!drawn(cx, window, MONITOR_SHEET_TITLE_ID));
        click(cx, window, SAVE_AS_MONITOR_ID);
        assert_eq!(
            text(cx, window, MONITOR_SHEET_TITLE_ID).as_deref(),
            Some("Save this filter as a monitor"),
            "{tool}"
        );
        let lines = text(cx, window, MONITOR_SHEET_CONTEXT_ID).unwrap_or_default();
        assert!(
            lines.starts_with(context),
            "{tool}: the context names the resource and the plugin: {lines}"
        );
        assert!(
            opened
                .fake
                .sent()
                .iter()
                .all(|call| !matches!(call, MonitorCall::Create(_) | MonitorCall::Update { .. })),
            "{tool}: the press itself sends nothing"
        );
    }
}

#[gpui_kit::test]
fn the_saved_filter_is_the_one_the_table_shows_now(cx: &mut TestAppContext) {
    let opened = connected(cx, "github:issues");
    let window = opened.window;
    // The view's preset is {"status": ["open"]}; the chip adds `completed`.
    click(cx, window, filter_chip_id("status"));
    choose(cx, window, filter_item_id(1));
    opened.fake.answer_monitor(Ok(monitor("m9")));
    click(cx, window, SAVE_AS_MONITOR_ID);
    click(cx, window, MONITOR_SHEET_SAVE_ID);
    let calls = creates(&opened.fake);
    assert_eq!(calls.len(), 1, "one create");
    let MonitorCall::Create(new) = &calls[0] else {
        panic!("a create was sent");
    };
    assert_eq!(new.filter, json!({"status": ["open", "completed"]}));
    assert_eq!(
        new.target,
        MonitorTarget::Resource {
            plugin_id: "github".into(),
            resource: "issue".into()
        }
    );
}

#[gpui_kit::test]
fn an_unfiltered_table_saves_the_empty_filter_and_says_no_condition(cx: &mut TestAppContext) {
    // The repositories view declares no preset, unlike issues and pulls.
    let opened = connected(cx, "github:repos");
    let window = opened.window;
    click(cx, window, SAVE_AS_MONITOR_ID);
    assert!(text(cx, window, MONITOR_SHEET_CONTEXT_ID)
        .unwrap_or_default()
        .contains(NO_CONDITION_TEXT));
    opened.fake.answer_monitor(Ok(monitor("m9")));
    click(cx, window, MONITOR_SHEET_SAVE_ID);
    let calls = creates(&opened.fake);
    assert_eq!(calls.len(), 1, "one create");
    let MonitorCall::Create(new) = &calls[0] else {
        panic!("a create was sent");
    };
    assert_eq!(new.filter, json!({}));
}

#[gpui_kit::test]
fn the_button_is_not_drawn_without_commands_or_while_not_connected(cx: &mut TestAppContext) {
    // No monitor commands (and no link offline): not drawn.
    let opened = open_tool(
        cx,
        github_status(),
        "github:pulls",
        false,
        Connection::Connected,
    );
    assert!(!drawn(cx, opened.window, SAVE_AS_MONITOR_ID));
    assert!(!drawn(cx, opened.window, TOOL_ACTIONS_ID));
    // Commands, not connected: not drawn.
    let opened = open_tool(
        cx,
        github_status(),
        "github:pulls",
        true,
        Connection::Connecting,
    );
    assert!(!drawn(cx, opened.window, SAVE_AS_MONITOR_ID));
    // Commands and connected: drawn; and gone again when the link drops.
    let opened = connected(cx, "github:pulls");
    assert!(drawn(cx, opened.window, SAVE_AS_MONITOR_ID));
    opened.state.update(cx, |state, cx| {
        state.dispatch(Action::ConnectionChanged(Connection::Reconnecting), cx)
    });
    frame(cx, opened.window);
    assert!(!drawn(cx, opened.window, SAVE_AS_MONITOR_ID));
}

#[gpui_kit::test]
fn the_button_is_not_offered_when_the_model_no_longer_holds_the_resource(
    cx: &mut TestAppContext,
) {
    let opened = connected(cx, "github:pulls");
    let window = opened.window;
    assert!(drawn(cx, window, SAVE_AS_MONITOR_ID));
    // The plugin is read again and no longer lists the table's resource.
    let mut status = github_status();
    status.resources.clear();
    let tool_list = status.tools.clone();
    opened.state.update(cx, |state, cx| {
        state.dispatch(
            Action::PluginsLoaded {
                plugins: vec![status],
                tools: tool_list,
            },
            cx,
        )
    });
    frame(cx, window);
    assert!(!drawn(cx, window, SAVE_AS_MONITOR_ID));
    assert!(!drawn(cx, window, MONITOR_SHEET_TITLE_ID));
    assert!(
        opened
            .fake
            .sent()
            .iter()
            .all(|call| !matches!(call, MonitorCall::Create(_) | MonitorCall::Update { .. })),
        "nothing is sent"
    );
}

#[gpui_kit::test]
fn a_table_of_a_plugin_that_is_not_ready_still_offers_it_but_the_daemon_judges(
    cx: &mut TestAppContext,
) {
    // A monitor can be saved for a plugin that needs a sign-in: it reads no
    // data until it syncs. The daemon's answer is shown as it gave it.
    let opened = open_tool(
        cx,
        with_state(github_status(), needs_auth()),
        "github:pulls",
        true,
        Connection::Connected,
    );
    let window = opened.window;
    assert!(drawn(cx, window, SAVE_AS_MONITOR_ID));
    opened.fake.answer_monitor(Err(FakeMonitors::api_error(
        409,
        "plugin_not_ready",
        "GitHub needs a sign-in first",
    )));
    click(cx, window, SAVE_AS_MONITOR_ID);
    click(cx, window, MONITOR_SHEET_SAVE_ID);
    assert_eq!(creates(&opened.fake).len(), 1);
    assert_eq!(
        text(cx, window, MONITOR_SHEET_NOTE_ID).as_deref(),
        Some("GitHub needs a sign-in first")
    );
}
