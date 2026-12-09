//! What the app logs of a record's links and of the fields sheet: counts and
//! codes, and nothing a record, a service or a person said (a record's id,
//! title or branch, a refusal's sentence, a field's label or key). Flows so
//! far: a record's links asked, refused by the daemon with a sentence that
//! names a value, then read for another record and opened (`Open agent`),
//! then asked for a third that the daemon does not answer in time; then the
//! fields sheet opened on a plugin whose stored set holds a field with a
//! label and a key, a role given and saved, refused with a sentence that
//! names a value, and saved again; then opened again and a field typed into
//! its form, refused once and added. Headless (`#[gpui_kit::test]`): no
//! daemon, no real window.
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
use common::tools::{github_status, item, page, FakeTools};
use common::ui::{agent, open_shell_options};
use common::vocabulary::{host_vocabulary, FakeVocabulary};
use gpui_kit::base::Root;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AppContext as _, ElementId, Entity, TestAppContext, WindowHandle};
use serde_json::json;
use smithagents_app::link::VocabularySaved;
use smithagents_app::model::{Action, Connection};
use smithagents_app::shell::ShellOptions;
use smithagents_app::shell_state::{SelectedRecord, ShellState, DEFAULT_COMMAND_TIMEOUT};
use smithagents_app::tools_vm::tool_button_id;
use smithagents_app::views::fields_sheet::{
    fields_role_choice_id, fields_role_id, FIELDS_ADD_BUTTON_ID, FIELDS_SAVE_ID,
};
use smithagents_app::views::input_form::{form_choice_id, form_control_id};
use smithagents_app::views::record_pane::MATCH_REST;
use smithagents_app::views::tool_view::TOOL_EDIT_FIELDS_ID;
use smithagents_core::intent::{IntentState, Phase};
use smithagents_core::overrides::{PluginVocabulary, VocabularyOverrides};
use smithagents_core::plugin::{RecordLinks, ResourceItem, ValuesPage};

/// Values no log line may hold. Every fixture of this file is built from them.
const NEVER: [&str; 6] = [
    "SECRET-RECORD",
    "SECRET-TITLE",
    "SECRET-REFUSAL",
    "SECRET-BRANCH",
    "SECRET-LABEL",
    "secret_key",
];

/// The plugin's id and name and the resources' kinds and label the flows use,
/// in lower case: no line of the sheet, the links or the link holds one.
const PLUGIN_NAMES: [&str; 4] = ["github", "issue", "pull_request", "issues"];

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

/// The fields sheet, on a plugin whose stored set holds a field with a label
/// and a key: a role given and saved, refused with a sentence that names a
/// value, and saved again.
fn fields_sheet_flow(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    state: &Entity<ShellState>,
    tools: &FakeTools,
    vocab: &FakeVocabulary,
) {
    state.update(cx, |state, cx| {
        state.dispatch(Action::ConnectionChanged(Connection::Connected), cx)
    });
    frame(cx, window);
    press(cx, window, tool_button_id("github:issues"));
    tools.answer_items(Ok(page(vec![], None)));
    frame(cx, window);
    press(cx, window, TOOL_EDIT_FIELDS_ID);
    let stored: VocabularyOverrides = serde_json::from_value(json!({"resources": [{
        "kind": "issue",
        "fields": [{"key": NEVER[5], "label": NEVER[4], "type": "text"}]}]}))
    .unwrap_or_else(|e| panic!("not a set of overrides: {e}"));
    vocab.answer_vocabulary(Ok(PluginVocabulary {
        overrides: stored,
        not_honoured: vec![],
        notes: vec![],
    }));
    vocab.answer_host_vocabulary(Ok(host_vocabulary()));
    tools.answer_values(Ok(ValuesPage {
        values: vec![],
        more: false,
    }));
    frame(cx, window);
    press(cx, window, fields_role_id("author"));
    press(cx, window, fields_role_choice_id("author", "assignee"));
    press(cx, window, FIELDS_SAVE_ID);
    vocab.answer_save(Err(FakeTools::api_error(
        400,
        "invalid_vocabulary",
        NEVER[2],
    )));
    frame(cx, window);
    press(cx, window, FIELDS_SAVE_ID);
    vocab.answer_save(Ok(VocabularySaved::Saved(PluginVocabulary::default())));
    frame(cx, window);
}

/// Clicks the box `id`, which gives it the focus, and types `typed`.
fn type_into(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    id: impl Into<ElementId>,
    typed: &str,
) {
    let id = id.into();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click(id, cx);
        window.input(typed, cx);
    })
    .unwrap_or_else(|e| panic!("the window is gone: {e}"));
    frame(cx, window);
}

/// The fields sheet opened again on a plugin with no stored set: a field
/// labelled and keyed with what [`NEVER`] holds is typed, refused once (a key
/// that does not fit) and added, and the set is saved.
fn adding_a_field_flow(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    tools: &FakeTools,
    vocab: &FakeVocabulary,
) {
    press(cx, window, TOOL_EDIT_FIELDS_ID);
    vocab.answer_vocabulary(Ok(PluginVocabulary::default()));
    vocab.answer_host_vocabulary(Ok(host_vocabulary()));
    tools.answer_values(Ok(ValuesPage {
        values: vec![],
        more: false,
    }));
    frame(cx, window);
    type_into(cx, window, form_control_id("key"), "Secret_Key");
    type_into(cx, window, form_control_id("label"), NEVER[4]);
    press(cx, window, form_control_id("type"));
    press(cx, window, form_choice_id("type", 0));
    press(cx, window, FIELDS_ADD_BUTTON_ID);
    // The key that fits replaces the one refused.
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click(form_control_id("key"), cx);
        window.press("secondary-a", cx);
        window.input(NEVER[5], cx);
    })
    .unwrap_or_else(|e| panic!("the window is gone: {e}"));
    frame(cx, window);
    press(cx, window, FIELDS_ADD_BUTTON_ID);
    press(cx, window, FIELDS_SAVE_ID);
    vocab.answer_save(Ok(VocabularySaved::Saved(PluginVocabulary::default())));
    frame(cx, window);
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
    let vocab = Rc::new(FakeVocabulary::default());
    let options = ShellOptions {
        model: model_with(vec![crash.clone()], vec![mercury.clone()], vec![]),
        tool_commands: Some(tools.clone()),
        vocabulary_commands: Some(vocab.clone()),
        clock: Some(Rc::new(|| {
            DateTime::parse_from_rfc3339("2026-11-29T12:00:00Z")
                .unwrap_or_else(|e| panic!("the fixed time: {e}"))
        })),
        ..ShellOptions::default()
    };
    // Tall enough that the fields sheet's buttons are in view.
    let (window, shell) = open_shell_options(cx, options, (1200., 1600.));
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

    fields_sheet_flow(cx, window, &state, &tools, &vocab);
    adding_a_field_flow(cx, window, &tools, &vocab);

    let log = captured.text();
    for fixed in [
        "a plugin's fields sheet opens",
        "a plugin's overrides are sent",
        "entries=",
        "status=400",
        "code=invalid_vocabulary",
        "a plugin's overrides were refused",
        "a plugin's overrides were saved",
        "a field typed into the fields sheet was refused",
        "a field is added in the fields sheet",
        "problems=",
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
    // The refused key was typed as `Secret_Key`: look for each value whatever
    // its case.
    let lowered = log.to_lowercase();
    assert!(
        NEVER.iter().all(|n| !lowered.contains(&n.to_lowercase())),
        "the log holds a value it must not"
    );
    names_no_plugin(&lowered);
}

/// The sheet's, the links' and the link's own lines (`log`, in lower case)
/// name no plugin and no resource: their ids and labels are the plugin's text.
fn names_no_plugin(log: &str) {
    let own: Vec<&str> = log
        .lines()
        .filter(|line| {
            ["fields_sheet", "record_pane::links", "app::link"]
                .iter()
                .any(|target| line.contains(target))
        })
        .collect();
    assert!(
        own.len() >= 10,
        "the lines searched are there: {}",
        own.len()
    );
    assert!(
        own.iter()
            .all(|line| PLUGIN_NAMES.iter().all(|n| !line.contains(n))),
        "a line of the sheet, the links or the link names a plugin or a resource"
    );
}
