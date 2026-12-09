//! What the app logs of a record's links: counts and codes, and nothing a
//! record or a service said (a record's id, title or branch, a refusal's
//! sentence). Flows so far: a record's links asked, refused by the daemon
//! with a sentence that names a value, then read for another record and
//! opened (`Open agent`), then asked for a third that the daemon does not
//! answer in time. Headless (`#[gpui_kit::test]`): no daemon, no real
//! window.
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

use chrono::DateTime;
use common::intents::{intent, model_with};
use common::tools::{github_status, item, FakeTools};
use common::ui::{agent, open_shell_options};
use gpui_kit::base::Root;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AppContext as _, ElementId, TestAppContext, WindowHandle};
use serde_json::json;
use smithagents_app::model::Action;
use smithagents_app::shell::ShellOptions;
use smithagents_app::shell_state::{SelectedRecord, DEFAULT_COMMAND_TIMEOUT};
use smithagents_app::views::record_pane::MATCH_REST;
use smithagents_core::intent::{IntentState, Phase};
use smithagents_core::plugin::{RecordLinks, ResourceItem};

/// Values no log line may hold. Every fixture of this file is built from them.
const NEVER: [&str; 4] = [
    "SECRET-RECORD",
    "SECRET-TITLE",
    "SECRET-REFUSAL",
    "SECRET-BRANCH",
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

/// Clicks the element `id` and lets what it started finish.
fn press(cx: &mut TestAppContext, window: WindowHandle<Root>, id: impl Into<ElementId>) {
    let id = id.into();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click(id, cx)
    })
    .unwrap_or_else(|e| panic!("the window is gone: {e}"));
    frame(cx, window);
}

/// A pull request whose id, title and branch are [`NEVER`]'s.
fn secret_pull(id: &str) -> ResourceItem {
    item(
        id,
        NEVER[1],
        json!({
            "repository": "github.com/octo/alpha",
            "reference": "#1",
            "status": "open",
            "author": "octo",
            "branch": NEVER[3],
            "base_branch": "main",
        }),
    )
}

fn selected(item: ResourceItem) -> SelectedRecord {
    SelectedRecord {
        tool_id: "github:pulls".into(),
        plugin_id: "github".into(),
        resource: "pull_request".into(),
        item,
    }
}

#[gpui_kit::test]
fn the_log_holds_counts_and_codes_and_nothing_a_record_or_a_person_wrote(cx: &mut TestAppContext) {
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
    let crash = intent(
        "crash-on-save",
        IntentState::Draft,
        Phase::Polishing { pass: 1 },
    );
    let tools = Rc::new(FakeTools::default());
    let options = ShellOptions {
        model: model_with(vec![crash.clone()], vec![mercury.clone()], vec![]),
        tool_commands: Some(tools.clone()),
        clock: Some(Rc::new(|| {
            DateTime::parse_from_rfc3339("2026-11-29T12:00:00Z")
                .unwrap_or_else(|e| panic!("the fixed time: {e}"))
        })),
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

    // A record's links, refused with a sentence that names a value.
    let first = selected(secret_pull(NEVER[0]));
    state.update(cx, |state, cx| state.select_record(first, cx));
    frame(cx, window);
    cx.executor().advance_clock(MATCH_REST);
    frame(cx, window);
    tools.answer_links(Err(FakeTools::api_error(404, "record_not_found", NEVER[2])));
    frame(cx, window);

    // Another record's links, read, and the agent opened.
    let second = selected(secret_pull("github.com/octo/alpha#2"));
    state.update(cx, |state, cx| state.select_record(second, cx));
    frame(cx, window);
    cx.executor().advance_clock(MATCH_REST);
    frame(cx, window);
    tools.answer_links(Ok(RecordLinks {
        agents: vec![mercury.id],
        intents: vec![crash.id],
    }));
    frame(cx, window);
    press(cx, window, "record-open-agent");

    // A third record's links, not answered in time.
    let third = selected(secret_pull("github.com/octo/alpha#3"));
    state.update(cx, |state, cx| state.select_record(third, cx));
    frame(cx, window);
    cx.executor().advance_clock(MATCH_REST);
    frame(cx, window);
    cx.executor().advance_clock(DEFAULT_COMMAND_TIMEOUT);
    frame(cx, window);

    let log = captured.text();
    for fixed in [
        "asking what a record links to",
        "a record's links read",
        "agents=1",
        "intents=1",
        "the daemon refused a record's links",
        "status=404",
        "code=record_not_found",
        "opening a linked agent",
        "the daemon did not answer a record's links in time",
    ] {
        assert!(
            log.lines().any(|line| line.contains(fixed)),
            "the flow logged: {fixed}"
        );
    }
    for never in NEVER {
        assert!(!log.contains(never), "the log holds a value it must not");
    }
}
