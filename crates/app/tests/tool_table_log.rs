//! What the app logs of a plugin's table: counts and codes, and nothing a
//! plugin, a service or a person wrote (the plugin's id, a refusal's
//! sentence). Flows: a read held for want of a link, a read the daemon
//! refuses with a sentence, a sort, new fields taken in place, a read that is
//! never answered, and a connection that drops while the table reads.
//! Headless (`#[gpui_kit::test]`): no daemon, no real window.
//!
//! A test binary of its own, with one test: `tracing` keeps, for each log
//! line, one record of whether anyone wants it, shared by every thread. The
//! capture is the process's global subscriber at TRACE, as the app sets its
//! own, so it hears every line the app writes on any thread. No failure
//! message here prints the log: it is what is searched.

mod common;

use std::io;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use common::tools::{github_status, item, page, FakeTools};
use common::ui::open_shell_options;
use gpui_kit::base::Root;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AppContext as _, ElementId, TestAppContext, WindowHandle};
use serde_json::json;
use smithagents_app::model::{Action, Connection};
use smithagents_app::shell::ShellOptions;
use smithagents_app::tools_vm::tool_button_id;
use smithagents_app::views::tool_table::TOOL_TRY_AGAIN_ID;
use smithagents_core::plugin::ItemsPage;

/// What no log line may hold.
const NEVER: [&str; 2] = ["SECRET-REFUSAL", "github"];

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

fn issue_page() -> ItemsPage {
    page(
        vec![item(
            "github.com/octo/alpha#7",
            "A title",
            json!({"repository": "github.com/octo/alpha", "status": "open"}),
        )],
        None,
    )
}

#[gpui_kit::test]
fn the_log_holds_counts_and_codes_and_nothing_a_plugin_or_service_wrote(cx: &mut TestAppContext) {
    let captured = Captured::default();
    let writer = captured.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::TRACE)
        .with_writer(move || writer.clone())
        .finish();
    tracing::subscriber::set_global_default(subscriber)
        .unwrap_or_else(|e| panic!("the one subscriber: {e}"));
    cx.update(|cx| cx.set_reduce_motion(true));

    let options = ShellOptions {
        command_timeout: Some(Duration::from_secs(5)),
        ..Default::default()
    };
    let (window, shell) = open_shell_options(cx, options, (1200., 800.));
    let state = shell.read_with(cx, |shell, _| shell.state().clone());
    let dispatch = |cx: &mut TestAppContext, action: Action| {
        state.update(cx, |state, cx| state.dispatch(action, cx));
        frame(cx, window);
    };

    // A read the table could not send for want of a link.
    let status = github_status();
    dispatch(
        cx,
        Action::PluginsLoaded {
            plugins: vec![status.clone()],
            tools: status.tools.clone(),
        },
    );
    click(cx, window, tool_button_id("github:issues"));

    // The link comes; the daemon refuses the read with a sentence that names a value.
    let tools = Rc::new(FakeTools::default());
    let connection = state.read_with(cx, |state, _| state.services().connection.clone());
    let commands = tools.clone();
    connection.update(cx, |connection, _| connection.adopt_tool_commands(commands));
    dispatch(cx, Action::ConnectionChanged(Connection::Connected));
    tools.answer_items(Err(FakeTools::api_error(500, "internal", "SECRET-REFUSAL")));
    frame(cx, window);
    click(cx, window, TOOL_TRY_AGAIN_ID);
    tools.answer_items(Ok(issue_page()));
    frame(cx, window);

    // A sort.
    click(cx, window, ("icon-sort", 5usize));
    tools.answer_items(Ok(issue_page()));
    frame(cx, window);

    // New fields, taken in place.
    let mut read = status;
    if let Some(field) = read
        .resources
        .iter_mut()
        .flat_map(|resource| resource.fields.iter_mut())
        .find(|field| field.key == "labels")
    {
        field.label = "Tags".into();
    }
    dispatch(cx, Action::PluginFieldsRead(vec![read]));

    // The read it started is never answered.
    cx.executor().advance_clock(Duration::from_secs(5));
    frame(cx, window);
    click(cx, window, TOOL_TRY_AGAIN_ID);

    // The connection drops while that read is out.
    dispatch(cx, Action::ConnectionChanged(Connection::Reconnecting));

    let log = captured.text();
    for fixed in [
        "offline: the table asks nothing",
        "a read of the records failed",
        "the table's sort changed",
        "the table took its resource's new fields",
        "did not answer a read of the records in time",
        "the connection dropped while the table read",
    ] {
        assert!(log.contains(fixed), "the flow logged a line: {fixed}");
    }
    // The table's own lines: the rail's and the pane's name the tool they open.
    let table: Vec<&str> = log
        .lines()
        .filter(|line| line.contains("views::tool_table"))
        .collect();
    assert!(table.len() >= 6, "the table's lines are found");
    assert!(
        !log.contains(NEVER[0]),
        "the log holds a refusal's sentence"
    );
    for never in NEVER {
        assert!(
            table.iter().all(|line| !line.contains(never)),
            "the table's log holds {never}"
        );
    }
}
