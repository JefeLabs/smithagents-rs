//! What the app logs when a person opens a tool from the rail: counts and
//! codes, never the tool's id, which names its plugin. Flows: the rail's
//! selection and the bottom pane taking the tool's view. Headless
//! (`#[gpui_kit::test]`): no daemon, no real window.
//!
//! A test binary of its own, with one test: `tracing` keeps, for each log
//! line, one record of whether anyone wants it, shared by every thread. The
//! capture is the process's global subscriber at TRACE, as the app sets its
//! own, so it hears every line the app writes on any thread.

mod common;

use std::io;
use std::sync::{Arc, Mutex};

use common::tools::github_status;
use common::ui::open_shell_options;
use gpui_kit::base::Root;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AppContext as _, ElementId, TestAppContext, WindowHandle};
use smithagents_app::model::Action;
use smithagents_app::shell::ShellOptions;
use smithagents_app::tools_vm::tool_button_id;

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

#[gpui_kit::test]
fn the_log_names_no_tool_when_one_is_opened_from_the_rail(cx: &mut TestAppContext) {
    let captured = Captured::default();
    let writer = captured.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::TRACE)
        .with_writer(move || writer.clone())
        .finish();
    tracing::subscriber::set_global_default(subscriber)
        .unwrap_or_else(|e| panic!("the one subscriber: {e}"));
    cx.update(|cx| cx.set_reduce_motion(true));

    let (window, shell) = open_shell_options(cx, ShellOptions::default(), (1200., 800.));
    let state = shell.read_with(cx, |shell, _| shell.state().clone());
    let status = github_status();
    state.update(cx, |state, cx| {
        state.dispatch(
            Action::PluginsLoaded {
                plugins: vec![status.clone()],
                tools: status.tools.clone(),
            },
            cx,
        )
    });
    frame(cx, window);
    click(cx, window, tool_button_id("github:issues"));

    let log = captured.text();
    for fixed in ["rail select", "bottom pane"] {
        assert!(
            log.lines().any(|line| line.contains(fixed)),
            "the flow logged a line: {fixed}"
        );
    }
    let lines: Vec<&str> = log
        .lines()
        .filter(|line| line.contains("rail select") || line.contains("bottom pane"))
        .collect();
    assert!(
        lines
            .iter()
            .all(|line| !line.contains("github:issues") && !line.contains("tool=")),
        "a line of the rail or the pane names a tool"
    );
}
