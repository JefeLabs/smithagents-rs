//! What the Record panel does while it does not show the record selected: an
//! agent's turn makes it ask nothing and rest for nothing, so no rest ends
//! with the line that the pane no longer shows the record. Once the panel
//! shows a record, it asks once. Headless (`#[gpui_kit::test]`): no daemon, no
//! real window.
//!
//! A test binary of its own, with one test: `tracing` keeps, for each log
//! line, one record of whether anyone wants it, shared by every thread. The
//! capture is the process's global subscriber at TRACE, as the app sets its
//! own. No failure message here prints the log: it is what is searched.

mod common;

use std::io;
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use chrono::{DateTime, Utc};
use common::intents::model_with;
use common::tools::{github_status, item, FakeTools};
use common::ui::{agent, fake_connection, open_shell_options};
use gpui_kit::base::Root;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AppContext as _, TestAppContext, WindowHandle};
use serde_json::json;
use smithagents_app::link::ToolCommands;
use smithagents_app::model::Action;
use smithagents_app::shell::ShellOptions;
use smithagents_app::shell_state::{RightView, SelectedRecord};
use smithagents_app::views::rail::RailEntry;
use smithagents_app::views::record_pane::MATCH_REST;
use smithagents_core::agent::AgentState;
use smithagents_core::event::{Event, EventKind};

const NOW: &str = "2026-11-29T12:00:00Z";

/// What the panel logs when a rest of the links' ask ends with the pane
/// showing something else. The match's ask logs the same words before its own
/// ending, so only the ending names the links.
const DROPPED: &str = "its links are not asked";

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

fn selected_pull(n: u64) -> SelectedRecord {
    SelectedRecord {
        tool_id: "github:pulls".into(),
        plugin_id: "github".into(),
        resource: "pull_request".into(),
        item: item(
            &format!("github.com/octo/alpha#{n}"),
            &format!("Pull request {n}"),
            json!({
                "repository": "github.com/octo/alpha",
                "reference": format!("#{n}"),
                "status": "open",
                "author": "octo",
                "branch": "feat/x",
                "base_branch": "main",
            }),
        ),
    }
}

#[gpui_kit::test]
fn an_agent_s_turn_while_the_pane_shows_something_else_starts_no_rest(cx: &mut TestAppContext) {
    let captured = Captured::default();
    let writer = captured.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::TRACE)
        .with_writer(move || writer.clone())
        .finish();
    tracing::subscriber::set_global_default(subscriber)
        .unwrap_or_else(|e| panic!("the one subscriber: {e}"));
    cx.update(|cx| cx.set_reduce_motion(true));

    let mercury = agent("Mercury");
    let tools = Rc::new(FakeTools::default());
    let at: DateTime<Utc> = NOW
        .parse()
        .unwrap_or_else(|e| panic!("the fixed time: {e}"));
    let options = ShellOptions {
        model: model_with(vec![], vec![mercury.clone()], vec![]),
        tool_commands: Some(tools.clone() as Rc<dyn ToolCommands>),
        connection_info: Some(fake_connection()),
        clock: Some(Rc::new(move || at.into())),
        ..ShellOptions::default()
    };
    let (window, shell) = open_shell_options(cx, options, (1200., 800.));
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

    // A record is selected, then Settings takes the right dock.
    state.update(cx, |state, cx| state.select_record(selected_pull(8), cx));
    frame(cx, window);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click(RailEntry::Settings.element_id(), cx)
    })
    .unwrap_or_else(|e| panic!("the window is gone: {e}"));
    frame(cx, window);
    // The rest the selection began ends here, and is dropped (a positive
    // control for the line searched below).
    cx.executor().advance_clock(MATCH_REST * 2);
    frame(cx, window);
    let before = captured.text().matches(DROPPED).count();
    assert_eq!(before, 1, "the rest that ended off the record was logged");

    // An agent's turns, with rests between: none begins a rest.
    for seq in 2..6 {
        let mut turn = mercury.clone();
        turn.state = if seq % 2 == 0 {
            AgentState::Working
        } else {
            AgentState::Idle
        };
        state.update(cx, |state, cx| {
            state.dispatch(
                Action::Event(Event {
                    seq,
                    at,
                    kind: EventKind::AgentUpdated(turn),
                }),
                cx,
            )
        });
        frame(cx, window);
        cx.executor().advance_clock(MATCH_REST * 2);
        frame(cx, window);
    }
    assert_eq!(
        captured.text().matches(DROPPED).count(),
        before,
        "no rest began while the pane showed something else"
    );
    assert_eq!(tools.links_asked(), [], "nothing is asked meanwhile");

    // The chrome alone shows the same record again: one ask of it, and no
    // line from a rest dropped.
    state.update(cx, |state, cx| state.set_right_view(RightView::Record, cx));
    frame(cx, window);
    cx.executor().advance_clock(MATCH_REST);
    frame(cx, window);
    assert_eq!(
        asked(&tools),
        ["github.com/octo/alpha#8"],
        "the change that shows the record asks"
    );
    assert_eq!(captured.text().matches(DROPPED).count(), before);

    // Another record in the panel: one ask more.
    state.update(cx, |state, cx| state.select_record(selected_pull(9), cx));
    frame(cx, window);
    cx.executor().advance_clock(MATCH_REST);
    frame(cx, window);
    assert_eq!(
        asked(&tools),
        ["github.com/octo/alpha#8", "github.com/octo/alpha#9"]
    );
}

/// The records the daemon was asked what they link to, in order.
fn asked(tools: &FakeTools) -> Vec<String> {
    tools
        .links_asked()
        .iter()
        .map(|(_, _, item)| item.clone())
        .collect()
}
