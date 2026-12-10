//! What the app logs when a record is selected or acted on, and when a tool
//! is asked for that the model does not list: counts and codes, never the
//! tool's id, which names its plugin. Flows: a tool that is not listed, a
//! record of a tool that is not listed, the right pane taking a tool's view,
//! a record selected, a newer copy of it, and the two questions its buttons
//! ask. Headless (`#[gpui_kit::test]`): no daemon, no real window.
//!
//! A test binary of its own, with one test: `tracing` keeps, for each log
//! line, one record of whether anyone wants it, shared by every thread. The
//! capture is the process's global subscriber at TRACE, as the app sets its
//! own, so it hears every line the app writes on any thread.

mod common;

use std::io;
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use chrono::{DateTime, TimeDelta};
use common::tools::{github_status, item, right_tool_status, FakeTools};
use common::ui::open_shell_options;
use gpui_kit::base::Root;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AppContext as _, ElementId, TestAppContext, WindowHandle};
use serde_json::json;
use smithagents_app::model::{Action, Connection};
use smithagents_app::record_actions_vm::{host_action_id, HostAction};
use smithagents_app::shell::ShellOptions;
use smithagents_app::shell_state::SelectedRecord;
use smithagents_app::tools_vm::tool_button_id;
use smithagents_app::views::record_pane::{MATCH_REST, START_AGENT_CANCEL_ID};
use smithagents_core::agent::RepoMatch;
use smithagents_core::ids::RepoId;
use smithagents_core::plugin::ResourceItem;

/// The ids of the tools this test names: no log line may hold one.
const TOOL_IDS: [&str; 4] = [
    "github:issues",
    "github:pulls",
    "gone:issues",
    "notes:recent",
];

/// A log writer that keeps everything written to it.
#[derive(Clone, Default)]
struct Captured(Arc<Mutex<Vec<u8>>>);

impl Captured {
    fn text(&self) -> String {
        let bytes = self
            .0
            .lock()
            .unwrap_or_else(|e| panic!("the capture is poisoned: {e}"));
        String::from_utf8_lossy(&bytes).into_owned()
    }
}

impl io::Write for Captured {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0
            .lock()
            .map_err(|e| io::Error::other(e.to_string()))?
            .extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn frame(cx: &mut TestAppContext, window: WindowHandle<Root>) {
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| window.render_frame(cx))
        .unwrap_or_else(|e| panic!("the window is gone: {e}"));
    cx.run_until_parked();
}

fn click(cx: &mut TestAppContext, window: WindowHandle<Root>, id: impl Into<ElementId>) {
    let id = id.into();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click(id, cx)
    })
    .unwrap_or_else(|e| panic!("the window is gone: {e}"));
    frame(cx, window);
}

/// Pull request #7 of `octo/alpha`, from the branch `feat/x`.
fn pull() -> ResourceItem {
    item(
        "github.com/octo/alpha#7",
        "Pull request 7",
        json!({
            "repository": "github.com/octo/alpha",
            "reference": "#7",
            "status": "open",
            "author": "octo",
            "branch": "feat/x",
            "base_branch": "main",
        }),
    )
}

/// An issue of `octo/alpha`.
fn issue() -> ResourceItem {
    item(
        "github.com/octo/alpha#3",
        "Issue 3",
        json!({
            "repository": "github.com/octo/alpha",
            "reference": "#3",
            "status": "open",
            "author": "octo",
        }),
    )
}

fn record(tool: &str, plugin: &str, resource: &str, item: ResourceItem) -> SelectedRecord {
    SelectedRecord {
        tool_id: tool.into(),
        plugin_id: plugin.into(),
        resource: resource.into(),
        item,
    }
}

#[gpui_kit::test]
fn the_log_names_no_tool_when_a_record_is_selected_or_acted_on(cx: &mut TestAppContext) {
    let captured = Captured::default();
    let writer = captured.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::TRACE)
        .with_writer(move || writer.clone())
        .finish();
    tracing::subscriber::set_global_default(subscriber)
        .unwrap_or_else(|e| panic!("the one subscriber: {e}"));
    cx.update(|cx| cx.set_reduce_motion(true));

    let tools = Rc::new(FakeTools::default());
    let mut options = ShellOptions {
        tool_commands: Some(tools.clone()),
        clock: Some(Rc::new(|| {
            DateTime::parse_from_rfc3339("2026-11-29T12:00:00Z")
                .unwrap_or_else(|e| panic!("the fixed time: {e}"))
        })),
        ..ShellOptions::default()
    };
    options
        .model
        .apply(Action::ConnectionChanged(Connection::Connected));
    let (window, shell) = open_shell_options(cx, options, (1200., 1000.));
    let state = shell.read_with(cx, |shell, _| shell.state().clone());
    let plugins = vec![github_status(), right_tool_status()];
    let listed = plugins.iter().flat_map(|p| p.tools.clone()).collect();
    state.update(cx, |state, cx| {
        state.dispatch(
            Action::PluginsLoaded {
                plugins,
                tools: listed,
            },
            cx,
        )
    });
    frame(cx, window);

    // A tool the model does not list, and a record of one.
    cx.update_window(window.into(), |_, window, cx| {
        shell.update(cx, |shell, cx| shell.select_tool("gone:issues", window, cx))
    })
    .unwrap_or_else(|e| panic!("the window is gone: {e}"));
    let gone = record("gone:issues", "gone", "issue", issue());
    // The shell's own state refuses it silently; the plugins' domain, which a
    // record reaches through it, says so.
    let plugins_state = shell.read_with(cx, |shell, _| shell.services().plugins.clone());
    plugins_state.update(cx, |plugins, cx| plugins.select_record(gone, cx));
    frame(cx, window);

    // The right pane takes a tool's view.
    click(cx, window, tool_button_id("notes:recent"));

    // A record selected, its newer copy, and a start asked of it.
    let selected = record("github:pulls", "github", "pull_request", pull());
    state.update(cx, |state, cx| state.select_record(selected, cx));
    frame(cx, window);
    let mut newer = pull();
    newer.synced_at += TimeDelta::minutes(5);
    state.update(cx, |state, cx| {
        state.refresh_selected("github", "pull_request", &newer, cx)
    });
    frame(cx, window);
    cx.executor().advance_clock(MATCH_REST);
    frame(cx, window);
    tools.answer_match(Ok(RepoMatch {
        repo_id: Some(RepoId::new()),
        branch_exists: true,
    }));
    frame(cx, window);
    click(
        cx,
        window,
        host_action_id(&HostAction::StartAgent {
            repository: String::new(),
            branch: String::new(),
        }),
    );
    click(cx, window, START_AGENT_CANCEL_ID);

    // A create asked of a ticket.
    let ticket = record("github:issues", "github", "issue", issue());
    state.update(cx, |state, cx| state.select_record(ticket, cx));
    frame(cx, window);
    click(cx, window, host_action_id(&HostAction::CreateIntent));

    let log = captured.text();
    let (mut missing, mut naming): (Vec<&str>, Vec<&str>) = (Vec::new(), Vec::new());
    for fixed in [
        "the tool is not listed",
        "a record of a tool not listed",
        "right pane",
        "record selected",
        "a newer copy of the selected record",
        "start an agent from a record's branch asked",
        "create an intent from a record asked",
    ] {
        let lines: Vec<&str> = log.lines().filter(|line| line.contains(fixed)).collect();
        if lines.is_empty() {
            missing.push(fixed);
        }
        if lines
            .iter()
            .any(|line| line.contains("tool=") || TOOL_IDS.iter().any(|id| line.contains(id)))
        {
            naming.push(fixed);
        }
    }
    assert!(
        missing.is_empty(),
        "lines the flow did not log: {missing:?}"
    );
    assert!(naming.is_empty(), "lines that name a tool: {naming:?}");
}
