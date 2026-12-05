//! What the app logs of a plugin action's run: its id, its state and a
//! count, a refusal's status and code, and nothing of what the run is about
//! (an action's label, a record's title or id, a plan's summary, path,
//! header, secret key or body, an error's text, or the runtime's name),
//! through Changes (a read refused with a sentence that names a value, tried
//! again, Show older with a page, a refused page and an empty one, a row's
//! button), the approval sheet opened, closed by Enter, opened again, an
//! approval refused, the run read again, the new plan shown, Approve reached
//! with Tab and Enter, an approval that gets no answer and a read that gets
//! none either, then a sheet closed while a cancel waits, which is refused,
//! and a record's plugin actions (a local one asked first, cancelled, asked
//! again and run, its answer already failed; a remote one refused, one with
//! no answer and one whose sheet opens), a form on a record (submitted empty,
//! a value typed and submitted, refused, submitted with no answer, closed),
//! a table's selection (a fifty-first mark refused, two records marked, a
//! selection action's form refused, the toolbar's actions, a local selection
//! action asked, cancelled, asked again and run), a held run that fails and
//! one whose plan changes, told in the window, then the connection
//! dropping. Later tasks of the plan add their steps.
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

use chrono::DateTime;
use common::action_runs::{
    approved, at, batch_id, conflict_awaiting, event, failed, local_command, proposed, run_id,
    running,
};
use common::tools::{item, page, work_status, FakeTools};
use common::ui::{open_shell_options, scroll_changes_to_a_row};
use gpui_kit::base::Root;
use gpui_kit::component::WindowExt as _;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AppContext as _, ElementId, Entity, TestAppContext, WindowHandle};
use serde_json::json;
use smithagents_app::link::LinkError;
use smithagents_app::model::{Action, Connection, ShellModel};
use smithagents_app::sheet_vm::SheetRuns;
use smithagents_app::shell::ShellOptions;
use smithagents_app::shell_state::{Clock, SelectedRecord, ShellState};
use smithagents_app::tools_vm::tool_button_id;
use smithagents_app::views::action_start::{
    ACTION_FORM_CANCEL_ID, ACTION_FORM_SUBMIT_ID, LOCAL_QUESTION_CANCEL_ID, LOCAL_QUESTION_RUN_ID,
};
use smithagents_app::views::changes::{changes_open_id, CHANGES_OLDER_ID, CHANGES_TRY_AGAIN_ID};
use smithagents_app::views::input_form::form_control_id;
use smithagents_app::views::rail::RAIL_CHANGES_ID;
use smithagents_app::views::record_pane::record_action_id;
use smithagents_app::views::run_sheet::{
    self, RUN_SHEET_APPROVE_ID, RUN_SHEET_CANCEL_RUN_ID, RUN_SHEET_SHOW_NEW_ID,
};
use smithagents_app::views::tool_table::mark_id;
use smithagents_app::views::tool_view::{
    selection_action_id, tool_action_id, TOOL_SELECTION_CLEAR_ID,
};
use smithagents_client::ClientError;
use smithagents_core::action::{ActionBatch, ActionRun, InputInfo, RequestBody, RunPlan};

/// Values no log line may hold. Every fixture of this file is built from them.
const NEVER: [&str; 12] = [
    "Zebra-label-41",
    "Zebra title 42",
    "zebra-record-43",
    "zebra-summary-44",
    "/zebra-path-45",
    "zebra-header-46",
    "zebra-key-47",
    "zebra-body-48",
    "zebra-error-49",
    "zebra-runtime-50",
    "zebra-typed-51",
    "api.example.invalid/zebra-address-52",
];

/// How long a command may go unanswered in this test.
const TIMEOUT: Duration = Duration::from_millis(200);

/// A log writer that keeps everything written to it.
#[derive(Clone, Default)]
struct Captured(Arc<Mutex<Vec<u8>>>);

impl Captured {
    fn text(&self) -> String {
        String::from_utf8_lossy(&self.0.lock().unwrap()).into_owned()
    }
}

impl io::Write for Captured {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Run `n`, proposed on a record, every text of it one of [`NEVER`].
fn zebra(n: u32) -> ActionRun {
    let mut run = proposed(n, NEVER[2]);
    run.label = NEVER[0].into();
    if let Some(target) = &mut run.target {
        target.title = NEVER[1].into();
    }
    if let Some(RunPlan::Requests {
        summary, requests, ..
    }) = &mut run.plan
    {
        *summary = NEVER[3].into();
        let request = &mut requests[0];
        request.path = NEVER[4].into();
        request.headers = vec![("X-Zebra".into(), NEVER[5].into())];
        if let Some(credential) = &mut request.credential {
            credential.secrets = vec![NEVER[6].into()];
        }
        request.body = Some(RequestBody {
            text: NEVER[7].into(),
            size: NEVER[7].len() as u64,
        });
    }
    run.error = Some(NEVER[8].into());
    run
}

fn frame(cx: &mut TestAppContext, window: WindowHandle<Root>) {
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| window.render_frame(cx))
        .unwrap();
    cx.run_until_parked();
}

fn click(cx: &mut TestAppContext, window: WindowHandle<Root>, id: impl Into<ElementId>) {
    let id = id.into();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click(id, cx);
    })
    .unwrap();
    frame(cx, window);
}

fn press(cx: &mut TestAppContext, window: WindowHandle<Root>, key: &str) {
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.press(key, cx);
    })
    .unwrap();
    frame(cx, window);
}

/// Closes the window's notifications, and waits for them to leave.
fn clear_notifications(cx: &mut TestAppContext, window: WindowHandle<Root>) {
    cx.update_window(window.into(), |_, window, cx| {
        window.clear_notifications(cx)
    })
    .unwrap();
    cx.executor().advance_clock(Duration::from_secs(1));
    frame(cx, window);
}

/// Clicks the field `id`, which gives it the focus, and types `typed`.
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
    .unwrap();
    frame(cx, window);
}

fn sheet(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    state: &Entity<ShellState>,
    which: SheetRuns,
) {
    let state = state.clone();
    cx.update_window(window.into(), |_, window, cx| {
        let services = state.read(cx).services().clone();
        run_sheet::open(services, which, window, cx)
    })
    .unwrap();
    frame(cx, window);
}

fn dispatch(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    state: &Entity<ShellState>,
    action: Action,
) {
    state.update(cx, |state, cx| state.dispatch(action, cx));
    frame(cx, window);
}

#[gpui_kit::test]
fn the_log_holds_nothing_of_a_run_but_its_ids_and_state(cx: &mut TestAppContext) {
    let captured = Captured::default();
    let writer = captured.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::TRACE)
        .with_writer(move || writer.clone())
        .finish();
    tracing::subscriber::set_global_default(subscriber).expect("the one subscriber");
    // A sheet closes at once: no frame of its exit follows.
    cx.update(|cx| cx.set_reduce_motion(true));

    let tools = Rc::new(FakeTools::default());
    let mut model = ShellModel::new();
    model.apply(Action::ConnectionChanged(Connection::Connected));
    model.apply(Action::ActionRunsUpserted(vec![zebra(1), zebra(2)]));
    let clock: Clock = Rc::new(|| DateTime::parse_from_rfc3339("2026-11-29T12:00:00Z").unwrap());
    let (window, shell) = open_shell_options(
        cx,
        ShellOptions {
            model,
            tool_commands: Some(tools.clone()),
            clock: Some(clock),
            command_timeout: Some(TIMEOUT),
            runtime_name: Some(NEVER[9].into()),
            ..Default::default()
        },
        (1200., 800.),
    );
    let state = shell.read_with(cx, |shell, _| shell.state().clone());
    frame(cx, window);

    // Changes, on runs built from the values: the first read is refused with
    // a sentence that names the run's text, and is tried again.
    tools.answer_runs(Err(FakeTools::api_error(500, "internal", NEVER[8])));
    tools.answer_runs(Ok(Vec::new()));
    click(cx, window, RAIL_CHANGES_ID);
    click(cx, window, CHANGES_TRY_AGAIN_ID);
    tools.answer_runs(Ok(vec![zebra(1), zebra(2)]));
    tools.answer_runs(Ok(vec![zebra(1), zebra(2)]));
    frame(cx, window);
    // Show older reads a page, then one that is empty; a row's button opens
    // its sheet, which Escape closes.
    click(cx, window, CHANGES_OLDER_ID);
    tools.answer_runs(Ok(vec![at(zebra(3), -60)]));
    frame(cx, window);
    click(cx, window, CHANGES_OLDER_ID);
    tools.answer_runs(Err(FakeTools::api_error(500, "internal", NEVER[8])));
    frame(cx, window);
    click(cx, window, CHANGES_OLDER_ID);
    tools.answer_runs(Ok(Vec::new()));
    frame(cx, window);
    // A row is tall, as the pane is low: the row of run 1 is scrolled to.
    scroll_changes_to_a_row(cx, window);
    frame(cx, window);
    click(cx, window, changes_open_id(run_id(1)));
    press(cx, window, "escape");

    // Opened, closed by Enter, opened again.
    sheet(cx, window, &state, SheetRuns::One(run_id(1)));
    press(cx, window, "enter");
    sheet(cx, window, &state, SheetRuns::One(run_id(1)));

    // Approve; the daemon refuses with a sentence that names the run's text;
    // the run is read again and its plan has changed.
    click(cx, window, RUN_SHEET_APPROVE_ID);
    tools.answer_run(Err(FakeTools::api_error(409, "plan_changed", NEVER[8])));
    frame(cx, window);
    tools.answer_run(Ok(conflict_awaiting(approved(zebra(1)))));
    frame(cx, window);

    // The new plan is shown; Tab reaches Approve and Enter does nothing.
    click(cx, window, RUN_SHEET_SHOW_NEW_ID);
    press(cx, window, "tab");
    press(cx, window, "tab");
    press(cx, window, "enter");

    // Approve with no answer until the timeout, and the read gets none.
    click(cx, window, RUN_SHEET_APPROVE_ID);
    cx.executor().advance_clock(TIMEOUT * 2);
    frame(cx, window);
    cx.executor().advance_clock(TIMEOUT * 2);
    frame(cx, window);
    press(cx, window, "escape");

    // A sheet closed while a cancel waits; the daemon then refuses it.
    sheet(cx, window, &state, SheetRuns::One(run_id(2)));
    click(cx, window, RUN_SHEET_CANCEL_RUN_ID);
    press(cx, window, "escape");
    // The approval and its read that were given up are answered late, to
    // nobody; the cancel's answer is the third.
    for _ in 0..2 {
        tools.answer_run(Ok(zebra(1)));
    }
    tools.answer_run(Err(FakeTools::api_error(409, "not_cancellable", NEVER[8])));
    frame(cx, window);

    // A plugin whose actions are labelled with a value, on a record built
    // from values: a local action asks first and is cancelled, asked again
    // and run, its answer already failed; then a remote action refused with
    // a sentence that names a value, one that gets no answer, and one that
    // starts a plan whose sheet opens.
    let mut work = work_status();
    work.actions[0].label = NEVER[0].into();
    let mut seal = work.actions[0].clone();
    seal.id = "seal".into();
    seal.effect = "remote".into();
    // A remote action that asks for a value, its key and label built from
    // the values.
    let mut note = seal.clone();
    note.id = "note".into();
    note.inputs = vec![InputInfo {
        key: NEVER[6].into(),
        label: NEVER[6].into(),
        ty: "text".into(),
        multiline: false,
        required: true,
        values: Vec::new(),
        options_from: None,
    }];
    // A remote action that takes a selection and asks for the same value,
    // the plugin's own remote action, and a local action on the resource.
    let mut tag = note.clone();
    tag.id = "tag".into();
    tag.applies_to.as_mut().unwrap().scope = "selection".into();
    let mut own = seal.clone();
    own.id = "own".into();
    own.applies_to = None;
    let mut sweep = work.actions[0].clone();
    sweep.id = "sweep".into();
    sweep.applies_to.as_mut().unwrap().scope = "resource".into();
    work.actions.push(seal);
    work.actions.push(note);
    work.actions.push(tag);
    work.actions.push(own);
    work.actions.push(sweep);
    let tools_of_work = work.tools.clone();
    dispatch(
        cx,
        window,
        &state,
        Action::PluginsLoaded {
            plugins: vec![work],
            tools: tools_of_work,
        },
    );
    let record = SelectedRecord {
        tool_id: "work:efforts".into(),
        plugin_id: "work".into(),
        resource: "effort".into(),
        item: item(NEVER[2], NEVER[1], json!({})),
    };
    state.update(cx, |state, cx| state.select_record(record, cx));
    frame(cx, window);
    // The notices of the runs above (a plan that changed) are closed: they
    // are drawn over the record's buttons.
    clear_notifications(cx, window);
    click(cx, window, record_action_id("finish"));
    click(cx, window, LOCAL_QUESTION_CANCEL_ID);
    click(cx, window, record_action_id("finish"));
    click(cx, window, LOCAL_QUESTION_RUN_ID);
    let mut ended = failed(local_command(7, NEVER[2]), NEVER[8], 0);
    ended.label = NEVER[0].into();
    tools.answer_start(Ok(ActionBatch {
        id: batch_id(7),
        runs: vec![ended],
    }));
    frame(cx, window);
    click(cx, window, record_action_id("seal"));
    tools.answer_start(Err(FakeTools::api_error(409, "plugin_disabled", NEVER[8])));
    frame(cx, window);
    // A start that fails with an error that is not the daemon's, whose text
    // holds an address: the log says neither.
    clear_notifications(cx, window);
    click(cx, window, record_action_id("seal"));
    tools.answer_start(Err(LinkError::Client(ClientError::File {
        path: NEVER[11].into(),
        source: io::Error::other(NEVER[11]),
    })));
    frame(cx, window);
    clear_notifications(cx, window);
    click(cx, window, record_action_id("seal"));
    cx.executor().advance_clock(TIMEOUT * 2);
    frame(cx, window);
    // The notice that says to look first stays, over the button: it is
    // closed before the button is pressed again.
    clear_notifications(cx, window);
    click(cx, window, record_action_id("seal"));
    let mut planned = zebra(8);
    planned.plugin_id = "work".into();
    planned.action = "seal".into();
    planned.resource = Some("effort".into());
    // The start that got no answer keeps its sender first in the queue: it
    // is answered, to nobody, before the one that waits.
    tools.answer_start(Err(FakeTools::api_error(409, "plugin_disabled", NEVER[8])));
    tools.answer_start(Ok(ActionBatch {
        id: batch_id(8),
        runs: vec![planned],
    }));
    frame(cx, window);
    press(cx, window, "escape");

    // A form on that record: submitted empty (a problem), a value typed and
    // submitted, refused with a sentence that names a value, submitted again
    // with no answer, which leaves its button off, and closed.
    clear_notifications(cx, window);
    click(cx, window, record_action_id("note"));
    click(cx, window, ACTION_FORM_SUBMIT_ID);
    type_into(cx, window, form_control_id(NEVER[6]), NEVER[10]);
    click(cx, window, ACTION_FORM_SUBMIT_ID);
    tools.answer_start(Err(FakeTools::api_error(400, "invalid_inputs", NEVER[8])));
    frame(cx, window);
    click(cx, window, ACTION_FORM_SUBMIT_ID);
    cx.executor().advance_clock(TIMEOUT * 2);
    frame(cx, window);
    click(cx, window, ACTION_FORM_CANCEL_ID);

    // A table's selection: 51 records built from the values, 50 marked and
    // a fifty-first refused, cleared; two marked, a selection action's form
    // submitted empty, typed into and refused; the plugin's own action
    // refused and a local action on the resource asked and cancelled (both
    // on the toolbar); a local selection action asked, cancelled, asked
    // again and run.
    clear_notifications(cx, window);
    click(cx, window, tool_button_id("work:efforts"));
    let efforts: Vec<_> = (1..=51)
        .map(|n| {
            item(
                &format!("{}-{n}", NEVER[2]),
                &format!("{} {n}", NEVER[1]),
                json!({}),
            )
        })
        .collect();
    tools.answer_items(Ok(page(efforts, None)));
    frame(cx, window);
    let table = shell
        .read_with(cx, |shell, cx| shell.tool_view("work:efforts", cx))
        .expect("the tool's view is alive")
        .read_with(cx, |view, _| view.table().clone());
    for row in 0..50 {
        table.update(cx, |table, cx| {
            table.delegate_mut().toggle_mark(row, cx);
        });
    }
    table.update(cx, |table, cx| table.scroll_to_row(50, cx));
    frame(cx, window);
    click(cx, window, mark_id(50));
    clear_notifications(cx, window);
    click(cx, window, TOOL_SELECTION_CLEAR_ID);
    table.update(cx, |table, cx| table.scroll_to_row(0, cx));
    frame(cx, window);
    click(cx, window, mark_id(0));
    click(cx, window, mark_id(1));
    click(cx, window, selection_action_id("tag"));
    click(cx, window, ACTION_FORM_SUBMIT_ID);
    type_into(cx, window, form_control_id(NEVER[6]), NEVER[10]);
    click(cx, window, ACTION_FORM_SUBMIT_ID);
    tools.answer_start(Err(FakeTools::api_error(400, "invalid_inputs", NEVER[8])));
    frame(cx, window);
    click(cx, window, ACTION_FORM_CANCEL_ID);
    click(cx, window, tool_action_id("own"));
    tools.answer_start(Err(FakeTools::api_error(409, "plugin_disabled", NEVER[8])));
    frame(cx, window);
    clear_notifications(cx, window);
    click(cx, window, tool_action_id("sweep"));
    click(cx, window, LOCAL_QUESTION_CANCEL_ID);
    click(cx, window, selection_action_id("retire"));
    click(cx, window, LOCAL_QUESTION_CANCEL_ID);
    click(cx, window, selection_action_id("retire"));
    click(cx, window, LOCAL_QUESTION_RUN_ID);
    let mut retired = failed(local_command(9, NEVER[2]), NEVER[8], 0);
    retired.label = NEVER[0].into();
    tools.answer_start(Ok(ActionBatch {
        id: batch_id(9),
        runs: vec![retired],
    }));
    frame(cx, window);

    // Held runs built from the values: one fails with a sentence that names
    // a value, and the plan of another changes after its approval. Both are
    // told in the window, and the log holds only their ids and the kind.
    dispatch(
        cx,
        window,
        &state,
        event(1, failed(running(approved(zebra(2))), NEVER[8], 1)),
    );
    dispatch(
        cx,
        window,
        &state,
        event(2, conflict_awaiting(approved(at(zebra(3), -60)))),
    );

    // The connection drops, and comes back.
    dispatch(
        cx,
        window,
        &state,
        Action::ConnectionChanged(Connection::Reconnecting),
    );
    dispatch(
        cx,
        window,
        &state,
        Action::ConnectionChanged(Connection::Connected),
    );

    let log = captured.text();
    // The capture works: a line names the run's id.
    assert!(
        log.contains(&run_id(1).to_string()),
        "no line of the log names the run"
    );
    // The steps of a record's plugin actions were logged: a start, a
    // question, a refusal by its code.
    for line in [
        "starting an action",
        "a local action asks first",
        "plugin_disabled",
        "an action's form opens",
        "invalid_inputs",
        "a run's news is told",
    ] {
        assert!(log.contains(line), "the log has no line {line:?}");
    }
    for value in NEVER {
        assert!(!log.contains(value), "the log holds a value it must not");
    }
}
