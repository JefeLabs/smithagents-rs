//! Headless checks of the approval sheet: what it draws of a run's plan, and
//! that nothing is approved that was not shown exactly as it is sent. The
//! sheet draws copies of its runs taken when it opened; Enter and Escape
//! never approve; a plan that changes while the sheet is open is offered
//! again only when the person asks to see it; an approval that is refused or
//! gets no answer says so, reads the run again and offers no second
//! approval it cannot be sure of.
//!
//! Every shell here is offline and connected, its tool commands a
//! [`FakeTools`] and its clock fixed at noon UTC; a wait is the test
//! executor's clock, advanced by the test.
//!
//! Kit names are imported one by one: with `test-support` on, a glob import
//! would bring in GPUI's `test` attribute and shadow the built-in `#[test]`.

mod common;

use std::rc::Rc;
use std::time::Duration;

use chrono::{DateTime, TimeDelta};
use common::action_runs::{
    approved, batch_id, cancelled, conflict_awaiting, digest, done, event, failed, in_batch,
    local_command, proposed, request, run_id, running,
};
use common::tools::{FakeTools, RunCall};
use common::ui::open_shell_options;
use gpui_kit::base::Root;
use gpui_kit::component::WindowExt as _;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AppContext as _, ElementId, Entity, InputEvent as _, Modifiers, MouseButton, MouseDownEvent,
    MouseUpEvent, TestAppContext, WindowHandle,
};
use smithagents_app::model::{Action, Connection, ShellModel};
use smithagents_app::sheet_vm::{
    SheetRuns, APPROVAL_SILENT_TEXT, CANCEL_SILENT_TEXT, GONE_TEXT, HIDDEN_COMMAND_TEXT,
    HIDDEN_REQUEST_TEXT, NOTHING_SENT_TEXT, NOT_AS_SENT_TEXT, NOT_WHOLE_TEXT, PLAN_CHANGED_TEXT,
    UNSURE_TEXT,
};
use smithagents_app::shell::ShellOptions;
use smithagents_app::shell_state::{Clock, ShellState};
use smithagents_app::view_models::{DAEMON_SILENT_TEXT, NOT_CONNECTED_TEXT};
use smithagents_app::views::run_sheet::{
    self, sheet_body_id, sheet_command_id, sheet_credential_id, sheet_cut_id, sheet_digest_id,
    sheet_header_id, sheet_hidden_id, sheet_history_id, sheet_link_id, sheet_request_id,
    sheet_run_id, sheet_says_id, sheet_summary_id, RUN_SHEET_APPROVE_ID, RUN_SHEET_CANCEL_RUN_ID,
    RUN_SHEET_CHANGED_ID, RUN_SHEET_CLOSE_ID, RUN_SHEET_ID, RUN_SHEET_NOTE_ID, RUN_SHEET_NOTICE_ID,
    RUN_SHEET_OFFLINE_ID, RUN_SHEET_ON_ID, RUN_SHEET_SAID_ID, RUN_SHEET_SHOW_NEW_ID,
    RUN_SHEET_TITLE_ID, RUN_SHEET_UNSURE_ID,
};
use smithagents_core::action::{ActionRun, RequestBody, RunApproval, RunPlan};

const NOW: &str = "2026-11-29T12:00:00Z";
const TIMEOUT: Duration = Duration::from_secs(5);
const REFUSAL: &str = "the plan is not the one shown: read the run again and approve what it shows";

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

fn drawn(cx: &mut TestAppContext, window: WindowHandle<Root>, id: impl Into<ElementId>) -> bool {
    let id = id.into();
    with_window(cx, window, |window, _| window.try_find(id).is_some())
}

/// Whether the element `id` is drawn and not disabled.
fn enabled(cx: &mut TestAppContext, window: WindowHandle<Root>, id: impl Into<ElementId>) -> bool {
    let id = id.into();
    with_window(cx, window, |window, _| {
        window
            .try_find(id)
            .is_some_and(|element| element.disabled() != Some(true))
    })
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

struct Opened {
    window: WindowHandle<Root>,
    state: Entity<ShellState>,
    tools: Rc<FakeTools>,
}

fn fixed_clock() -> Clock {
    Rc::new(|| DateTime::parse_from_rfc3339(NOW).unwrap())
}

/// An offline, connected shell in a 1200x800 window whose model holds
/// `runs`, its tool commands [`Opened::tools`], its clock at [`NOW`] and its
/// command timeout [`TIMEOUT`].
fn open_with(cx: &mut TestAppContext, runs: Vec<ActionRun>) -> Opened {
    // A dialog that closes leaves at once.
    cx.update(|cx| cx.set_reduce_motion(true));
    let tools = Rc::new(FakeTools::default());
    let mut model = ShellModel::new();
    model.apply(Action::ConnectionChanged(Connection::Connected));
    model.apply(Action::ActionRunsUpserted(runs.clone()));
    let options = ShellOptions {
        model,
        tool_commands: Some(tools.clone()),
        clock: Some(fixed_clock()),
        command_timeout: Some(TIMEOUT),
        ..Default::default()
    };
    let (window, shell) = open_shell_options(cx, options, (1200., 800.));
    let state = shell.read_with(cx, |shell, _| shell.state().clone());
    frame(cx, window);
    // The shell's watch reads the runs once connected, two listings; they
    // are answered with the runs the model holds, so that neither waits
    // for the command timeout, which would drop the runs.
    let awaiting: Vec<ActionRun> = runs
        .iter()
        .filter(|run| run.approvable())
        .cloned()
        .collect();
    tools.answer_runs(Ok(awaiting));
    tools.answer_runs(Ok(runs));
    frame(cx, window);
    Opened {
        window,
        state,
        tools,
    }
}

fn sheet(cx: &mut TestAppContext, opened: &Opened, which: SheetRuns) {
    let state = opened.state.clone();
    cx.update_window(opened.window.into(), |_, window, cx| {
        let services = state.read(cx).services().clone();
        run_sheet::open(services, which, window, cx)
    })
    .unwrap();
    frame(cx, opened.window);
}

fn dispatch(cx: &mut TestAppContext, opened: &Opened, action: Action) {
    opened
        .state
        .update(cx, |state, cx| state.dispatch(action, cx));
    frame(cx, opened.window);
}

fn awaiting(cx: &mut TestAppContext, opened: &Opened) -> usize {
    opened
        .state
        .read_with(cx, |state, _| state.model().action_runs().awaiting())
}

fn advance(cx: &mut TestAppContext, opened: &Opened, by: Duration) {
    cx.executor().advance_clock(by);
    frame(cx, opened.window);
}

/// Dismisses the notifications, and lets them finish leaving.
fn clear_notices(cx: &mut TestAppContext, window: WindowHandle<Root>) {
    with_window(cx, window, |window, cx| window.clear_notifications(cx));
    cx.executor().advance_clock(Duration::from_secs(1));
    frame(cx, window);
}

/// The same run, a second later, with the same plan and digest.
fn a_second_later(mut run: ActionRun) -> ActionRun {
    run.updated_at += TimeDelta::seconds(1);
    run
}

fn approve_one(n: u32, plan: &str) -> RunCall {
    RunCall::Approve {
        id: run_id(n),
        plan_digest: digest(plan),
    }
}

#[gpui_kit::test]
fn the_sheet_shows_the_plan_its_digest_and_the_credential_by_key_only(cx: &mut TestAppContext) {
    let opened = open_with(cx, vec![proposed(1, "i-1")]);
    let window = opened.window;
    sheet(cx, &opened, SheetRuns::One(run_id(1)));
    assert_eq!(
        text(cx, window, RUN_SHEET_TITLE_ID).as_deref(),
        Some("Comment: Issue i-1")
    );
    assert_eq!(
        text(cx, window, RUN_SHEET_ON_ID).as_deref(),
        Some("Carried out by the daemon on this computer.")
    );
    assert_eq!(
        text(cx, window, RUN_SHEET_NOTE_ID).as_deref(),
        Some(NOTHING_SENT_TEXT)
    );
    assert_eq!(
        text(cx, window, sheet_run_id(run_id(1))).as_deref(),
        Some("Issue i-1: Awaiting your approval")
    );
    assert_eq!(
        text(cx, window, sheet_request_id(run_id(1), 1)).as_deref(),
        Some("POST api.example.invalid/repos/octo-org/widgets/issues/7/comments")
    );
    assert_eq!(
        text(cx, window, sheet_body_id(run_id(1), 1)).as_deref(),
        Some("{\"body\":\"hello\"}")
    );
    assert_eq!(
        text(cx, window, sheet_digest_id(run_id(1))),
        Some(format!("Plan digest {}", digest("first")))
    );
    assert_eq!(
        text(cx, window, sheet_summary_id(run_id(1))).as_deref(),
        Some("Comment on i-1")
    );
    assert_eq!(
        text(cx, window, sheet_header_id(run_id(1), 1, 0)).as_deref(),
        Some("Content-Type: application/json")
    );
    assert_eq!(
        text(cx, window, sheet_credential_id(run_id(1), 1)).as_deref(),
        Some("Authorization is filled by the daemon from the secret token")
    );
    assert!(
        is_focused(cx, window, RUN_SHEET_CLOSE_ID),
        "Close has the focus"
    );
    assert_eq!(
        text(cx, window, RUN_SHEET_APPROVE_ID).as_deref(),
        Some("Approve")
    );
    assert!(enabled(cx, window, RUN_SHEET_APPROVE_ID));
    assert_eq!(
        text(cx, window, RUN_SHEET_CANCEL_RUN_ID).as_deref(),
        Some("Cancel run")
    );
    assert!(opened.tools.sent().is_empty());
}

#[gpui_kit::test]
fn a_sheet_with_no_copy_says_so_and_has_only_close(cx: &mut TestAppContext) {
    let opened = open_with(cx, vec![]);
    let window = opened.window;
    sheet(cx, &opened, SheetRuns::One(run_id(9)));
    assert_eq!(
        text(cx, window, RUN_SHEET_NOTE_ID).as_deref(),
        Some(GONE_TEXT)
    );
    assert!(drawn(cx, window, RUN_SHEET_CLOSE_ID));
    assert!(!drawn(cx, window, RUN_SHEET_APPROVE_ID));
    assert!(!drawn(cx, window, RUN_SHEET_CANCEL_RUN_ID));
    // The runs being known changes nothing: a listing read at connect does
    // not hold this run either.
    dispatch(
        cx,
        &opened,
        Action::ActionRunsLoaded {
            newest: vec![],
            awaiting: vec![],
        },
    );
    assert_eq!(
        text(cx, window, RUN_SHEET_NOTE_ID).as_deref(),
        Some(GONE_TEXT)
    );
    press(cx, window, "escape");
    assert!(!drawn(cx, window, RUN_SHEET_ID));
}

#[gpui_kit::test]
fn enter_and_escape_never_approve(cx: &mut TestAppContext) {
    let opened = open_with(cx, vec![proposed(1, "i-1")]);
    for key in ["enter", "escape"] {
        sheet(cx, &opened, SheetRuns::One(run_id(1)));
        assert!(drawn(cx, opened.window, RUN_SHEET_ID));
        press(cx, opened.window, key);
        assert!(
            !drawn(cx, opened.window, RUN_SHEET_ID),
            "{key} closes the sheet"
        );
        assert!(
            opened.tools.sent().is_empty(),
            "{key} approves and cancels nothing"
        );
    }
    // The run still awaits a decision.
    assert_eq!(awaiting(cx, &opened), 1);
}

#[gpui_kit::test]
fn enter_on_a_focused_approve_or_cancel_does_nothing_and_space_goes_ahead(cx: &mut TestAppContext) {
    let opened = open_with(cx, vec![proposed(1, "i-1")]);
    sheet(cx, &opened, SheetRuns::One(run_id(1)));
    // Tab from Close to the cancel button, then to Approve.
    press(cx, opened.window, "tab");
    assert!(is_focused(cx, opened.window, RUN_SHEET_CANCEL_RUN_ID));
    press(cx, opened.window, "enter");
    assert!(
        opened.tools.sent().is_empty(),
        "Enter on the focused cancel button sends nothing"
    );
    assert!(
        drawn(cx, opened.window, RUN_SHEET_ID),
        "and does not close the sheet"
    );
    press(cx, opened.window, "tab");
    assert!(is_focused(cx, opened.window, RUN_SHEET_APPROVE_ID));
    press(cx, opened.window, "enter");
    assert!(
        opened.tools.sent().is_empty(),
        "Enter on the focused Approve sends nothing"
    );
    assert!(
        drawn(cx, opened.window, RUN_SHEET_ID),
        "and does not close the sheet"
    );
    press(cx, opened.window, "space");
    assert_eq!(opened.tools.sent(), [approve_one(1, "first")]);
}

#[gpui_kit::test]
fn an_approval_that_waits_is_sent_once(cx: &mut TestAppContext) {
    let opened = open_with(cx, vec![proposed(1, "i-1")]);
    let window = opened.window;
    sheet(cx, &opened, SheetRuns::One(run_id(1)));
    click(cx, window, RUN_SHEET_APPROVE_ID);
    assert!(!enabled(cx, window, RUN_SHEET_APPROVE_ID));
    assert!(!enabled(cx, window, RUN_SHEET_CANCEL_RUN_ID));
    click(cx, window, RUN_SHEET_APPROVE_ID);
    assert_eq!(opened.tools.sent(), [approve_one(1, "first")]);
    opened.tools.answer_run(Ok(approved(proposed(1, "i-1"))));
    frame(cx, window);
    assert_eq!(
        text(cx, window, sheet_run_id(run_id(1))).as_deref(),
        Some("Issue i-1: Approved, waiting")
    );
    assert!(!enabled(cx, window, RUN_SHEET_APPROVE_ID));
    // The sheet follows the run to its ending.
    dispatch(
        cx,
        &opened,
        event(
            1,
            done(
                running(approved(proposed(1, "i-1"))),
                Some("Commented on #7"),
            ),
        ),
    );
    assert_eq!(
        text(cx, window, sheet_run_id(run_id(1))).as_deref(),
        Some("Issue i-1: Done")
    );
    assert_eq!(
        text(cx, window, sheet_says_id(run_id(1))).as_deref(),
        Some("Commented on #7")
    );
    assert_eq!(opened.tools.sent().len(), 1);
}

#[gpui_kit::test]
fn a_plan_that_changes_while_the_sheet_is_open_is_not_approved_until_it_is_shown(
    cx: &mut TestAppContext,
) {
    let opened = open_with(cx, vec![proposed(1, "i-1")]);
    let window = opened.window;
    sheet(cx, &opened, SheetRuns::One(run_id(1)));
    dispatch(
        cx,
        &opened,
        event(1, conflict_awaiting(approved(proposed(1, "i-1")))),
    );
    // The copy is still drawn; the change is said; nothing can approve.
    assert_eq!(
        text(cx, window, sheet_body_id(run_id(1), 1)).as_deref(),
        Some("{\"body\":\"hello\"}")
    );
    assert_eq!(
        text(cx, window, RUN_SHEET_CHANGED_ID).as_deref(),
        Some(PLAN_CHANGED_TEXT)
    );
    // The note reads the old copy: it is not drawn beside the changed line.
    assert!(!drawn(cx, window, RUN_SHEET_NOTE_ID));
    assert!(!enabled(cx, window, RUN_SHEET_APPROVE_ID));
    click(cx, window, RUN_SHEET_APPROVE_ID);
    assert!(opened.tools.sent().is_empty());
    // Shown again, by the person's own press, it is the new plan that is approved.
    click(cx, window, RUN_SHEET_SHOW_NEW_ID);
    assert!(!drawn(cx, window, RUN_SHEET_CHANGED_ID));
    assert!(!drawn(cx, window, RUN_SHEET_SHOW_NEW_ID));
    assert_eq!(
        text(cx, window, sheet_body_id(run_id(1), 1)).as_deref(),
        Some("{\"body\":\"changed\"}")
    );
    assert_eq!(
        text(cx, window, sheet_says_id(run_id(1))).as_deref(),
        Some("the plan changed since it was approved; nothing was sent: approve the new plan or cancel")
    );
    click(cx, window, RUN_SHEET_APPROVE_ID);
    assert_eq!(opened.tools.sent(), [approve_one(1, "second")]);
}

#[gpui_kit::test]
fn a_plan_that_arrives_after_the_sheet_opened_is_shown_before_it_is_approved(
    cx: &mut TestAppContext,
) {
    let mut planless = proposed(1, "i-1");
    planless.plan = None;
    planless.plan_digest = None;
    let opened = open_with(cx, vec![planless]);
    let window = opened.window;
    sheet(cx, &opened, SheetRuns::One(run_id(1)));
    assert!(!enabled(cx, window, RUN_SHEET_APPROVE_ID));
    dispatch(cx, &opened, event(1, a_second_later(proposed(1, "i-1"))));
    assert_eq!(
        text(cx, window, RUN_SHEET_CHANGED_ID).as_deref(),
        Some(PLAN_CHANGED_TEXT)
    );
    assert!(!enabled(cx, window, RUN_SHEET_APPROVE_ID));
    click(cx, window, RUN_SHEET_SHOW_NEW_ID);
    click(cx, window, RUN_SHEET_APPROVE_ID);
    assert_eq!(opened.tools.sent(), [approve_one(1, "first")]);
}

#[gpui_kit::test]
fn a_newer_copy_of_the_same_plan_is_no_change(cx: &mut TestAppContext) {
    let opened = open_with(cx, vec![proposed(1, "i-1")]);
    let window = opened.window;
    sheet(cx, &opened, SheetRuns::One(run_id(1)));
    dispatch(cx, &opened, event(1, a_second_later(proposed(1, "i-1"))));
    assert!(!drawn(cx, window, RUN_SHEET_CHANGED_ID));
    assert!(enabled(cx, window, RUN_SHEET_APPROVE_ID));
}

#[gpui_kit::test]
fn a_refused_approval_shows_the_daemons_sentence_and_reads_the_run_again(cx: &mut TestAppContext) {
    let opened = open_with(cx, vec![proposed(1, "i-1")]);
    let window = opened.window;
    sheet(cx, &opened, SheetRuns::One(run_id(1)));
    click(cx, window, RUN_SHEET_APPROVE_ID);
    opened
        .tools
        .answer_run(Err(FakeTools::api_error(409, "plan_changed", REFUSAL)));
    frame(cx, window);
    assert_eq!(
        text(cx, window, RUN_SHEET_SAID_ID).as_deref(),
        Some(REFUSAL)
    );
    assert_eq!(
        opened.tools.run_calls.borrow().last(),
        Some(&RunCall::Read(run_id(1)))
    );
    // While the run is read again, nothing is offered.
    assert!(!enabled(cx, window, RUN_SHEET_APPROVE_ID));
    opened
        .tools
        .answer_run(Ok(conflict_awaiting(approved(proposed(1, "i-1")))));
    frame(cx, window);
    assert_eq!(
        text(cx, window, RUN_SHEET_CHANGED_ID).as_deref(),
        Some(PLAN_CHANGED_TEXT)
    );
    assert!(!drawn(cx, window, RUN_SHEET_UNSURE_ID));
    assert_eq!(opened.tools.sent().len(), 1);
}

#[gpui_kit::test]
fn an_approval_with_no_answer_says_where_to_look(cx: &mut TestAppContext) {
    let opened = open_with(cx, vec![proposed(1, "i-1")]);
    let window = opened.window;
    sheet(cx, &opened, SheetRuns::One(run_id(1)));
    click(cx, window, RUN_SHEET_APPROVE_ID);
    advance(cx, &opened, TIMEOUT);
    assert_eq!(
        text(cx, window, RUN_SHEET_SAID_ID).as_deref(),
        Some(APPROVAL_SILENT_TEXT)
    );
    // Nothing is sent again by itself, and Approve is not offered until the run is read.
    assert_eq!(opened.tools.sent().len(), 1);
    assert!(!enabled(cx, window, RUN_SHEET_APPROVE_ID));
    assert_eq!(
        opened.tools.run_calls.borrow().last(),
        Some(&RunCall::Read(run_id(1)))
    );
    // The approval's late answer reaches nobody: the sheet gave that wait up.
    opened.tools.answer_run(Ok(approved(proposed(1, "i-1"))));
    frame(cx, window);
    assert_eq!(
        text(cx, window, sheet_run_id(run_id(1))).as_deref(),
        Some("Issue i-1: Awaiting your approval")
    );
    // The read says it was approved after all: the sheet shows that, with no Approve.
    opened.tools.answer_run(Ok(approved(proposed(1, "i-1"))));
    frame(cx, window);
    assert_eq!(
        text(cx, window, sheet_run_id(run_id(1))).as_deref(),
        Some("Issue i-1: Approved, waiting")
    );
    assert!(!enabled(cx, window, RUN_SHEET_APPROVE_ID));
    assert_eq!(opened.tools.sent().len(), 1);
}

#[gpui_kit::test]
fn a_read_that_shows_the_run_unchanged_after_no_answer_offers_no_approve(cx: &mut TestAppContext) {
    let opened = open_with(cx, vec![proposed(1, "i-1")]);
    let window = opened.window;
    sheet(cx, &opened, SheetRuns::One(run_id(1)));
    click(cx, window, RUN_SHEET_APPROVE_ID);
    advance(cx, &opened, TIMEOUT);
    // The approval's late answer reaches nobody; the read shows the run as it
    // was: not a copy newer than the one held.
    opened.tools.answer_run(Ok(proposed(1, "i-1")));
    opened.tools.answer_run(Ok(proposed(1, "i-1")));
    frame(cx, window);
    assert!(!enabled(cx, window, RUN_SHEET_APPROVE_ID));
    assert_eq!(opened.tools.sent().len(), 1);
    // A newer copy from an event ends the doubt.
    dispatch(cx, &opened, event(1, a_second_later(proposed(1, "i-1"))));
    assert!(enabled(cx, window, RUN_SHEET_APPROVE_ID));
}

#[gpui_kit::test]
fn a_read_that_fails_after_no_answer_leaves_no_approve(cx: &mut TestAppContext) {
    let opened = open_with(cx, vec![proposed(1, "i-1")]);
    let window = opened.window;
    sheet(cx, &opened, SheetRuns::One(run_id(1)));
    click(cx, window, RUN_SHEET_APPROVE_ID);
    advance(cx, &opened, TIMEOUT);
    // The read gets no answer either.
    advance(cx, &opened, TIMEOUT);
    assert_eq!(
        text(cx, window, RUN_SHEET_SAID_ID).as_deref(),
        Some(DAEMON_SILENT_TEXT)
    );
    assert_eq!(
        text(cx, window, RUN_SHEET_UNSURE_ID).as_deref(),
        Some(UNSURE_TEXT)
    );
    assert!(!enabled(cx, window, RUN_SHEET_APPROVE_ID));
    assert_eq!(opened.tools.sent().len(), 1);
}

/// Whether the sheet gives a reason: any of its lines that say why Approve
/// is off or what it is for.
fn a_reason_is_drawn(cx: &mut TestAppContext, window: WindowHandle<Root>) -> bool {
    [
        RUN_SHEET_NOTE_ID,
        RUN_SHEET_CHANGED_ID,
        RUN_SHEET_OFFLINE_ID,
        RUN_SHEET_UNSURE_ID,
        RUN_SHEET_SAID_ID,
    ]
    .into_iter()
    .any(|id| drawn(cx, window, id))
}

#[gpui_kit::test]
fn a_sheet_that_awaits_with_approve_off_always_says_why(cx: &mut TestAppContext) {
    // The runs are no longer known (a failed read at a connect): the copy
    // still says "Awaiting your approval", and the sheet says it is unsure.
    let opened = open_with(cx, vec![proposed(1, "i-1")]);
    let window = opened.window;
    sheet(cx, &opened, SheetRuns::One(run_id(1)));
    assert!(enabled(cx, window, RUN_SHEET_APPROVE_ID));
    dispatch(cx, &opened, Action::ActionRunsUnknown);
    assert!(!enabled(cx, window, RUN_SHEET_APPROVE_ID));
    assert_eq!(
        text(cx, window, RUN_SHEET_UNSURE_ID).as_deref(),
        Some(UNSURE_TEXT)
    );
    assert!(a_reason_is_drawn(cx, window));

    // Offline: Approve is off and the sheet says so, on a sheet whose run
    // is held.
    let opened = open_with(cx, vec![proposed(2, "i-2")]);
    let window = opened.window;
    sheet(cx, &opened, SheetRuns::One(run_id(2)));
    dispatch(
        cx,
        &opened,
        Action::ConnectionChanged(Connection::Reconnecting),
    );
    assert!(!enabled(cx, window, RUN_SHEET_APPROVE_ID));
    assert_eq!(
        text(cx, window, RUN_SHEET_OFFLINE_ID).as_deref(),
        Some(NOT_CONNECTED_TEXT)
    );
    assert!(a_reason_is_drawn(cx, window));
}

#[gpui_kit::test]
fn a_read_that_is_refused_after_a_refusal_says_so_and_leaves_no_approve(cx: &mut TestAppContext) {
    let opened = open_with(cx, vec![proposed(1, "i-1")]);
    let window = opened.window;
    sheet(cx, &opened, SheetRuns::One(run_id(1)));
    click(cx, window, RUN_SHEET_APPROVE_ID);
    opened
        .tools
        .answer_run(Err(FakeTools::api_error(409, "plan_changed", REFUSAL)));
    frame(cx, window);
    opened.tools.answer_run(Err(FakeTools::api_error(
        404,
        "not_found",
        "there is no such run",
    )));
    frame(cx, window);
    assert_eq!(
        text(cx, window, RUN_SHEET_SAID_ID).as_deref(),
        Some("there is no such run")
    );
    assert_eq!(
        text(cx, window, RUN_SHEET_UNSURE_ID).as_deref(),
        Some(UNSURE_TEXT)
    );
    assert!(!enabled(cx, window, RUN_SHEET_APPROVE_ID));
}

#[gpui_kit::test]
fn an_answer_that_comes_after_the_sheet_closed_is_a_notification(cx: &mut TestAppContext) {
    let opened = open_with(cx, vec![proposed(1, "i-1"), proposed(2, "i-2")]);
    let window = opened.window;
    sheet(cx, &opened, SheetRuns::One(run_id(1)));
    click(cx, window, RUN_SHEET_APPROVE_ID);
    press(cx, window, "escape");
    assert!(!drawn(cx, window, RUN_SHEET_ID));
    opened
        .tools
        .answer_run(Err(FakeTools::api_error(409, "plan_changed", REFUSAL)));
    frame(cx, window);
    assert_eq!(
        text(cx, window, RUN_SHEET_NOTICE_ID).as_deref(),
        Some(REFUSAL)
    );
    // The run was still read again, and the model has what it answers.
    assert_eq!(
        opened.tools.run_calls.borrow().last(),
        Some(&RunCall::Read(run_id(1)))
    );
    // That read is answered, so it says nothing more.
    opened.tools.answer_run(Ok(proposed(1, "i-1")));
    frame(cx, window);
    clear_notices(cx, window);
    assert_eq!(text(cx, window, RUN_SHEET_NOTICE_ID), None);

    // Closed while it waits and never answered: the notification says where to look.
    sheet(cx, &opened, SheetRuns::One(run_id(2)));
    click(cx, window, RUN_SHEET_APPROVE_ID);
    press(cx, window, "escape");
    advance(cx, &opened, TIMEOUT);
    assert_eq!(
        text(cx, window, RUN_SHEET_NOTICE_ID).as_deref(),
        Some(APPROVAL_SILENT_TEXT)
    );
}

#[gpui_kit::test]
fn a_read_that_fails_after_the_sheet_closed_replaces_the_earlier_notification(
    cx: &mut TestAppContext,
) {
    let opened = open_with(cx, vec![proposed(1, "i-1")]);
    let window = opened.window;
    sheet(cx, &opened, SheetRuns::One(run_id(1)));
    click(cx, window, RUN_SHEET_APPROVE_ID);
    press(cx, window, "escape");
    opened
        .tools
        .answer_run(Err(FakeTools::api_error(409, "plan_changed", REFUSAL)));
    frame(cx, window);
    assert_eq!(
        text(cx, window, RUN_SHEET_NOTICE_ID).as_deref(),
        Some(REFUSAL)
    );
    // The read after it is refused too: the last sentence is the one shown.
    opened.tools.answer_run(Err(FakeTools::api_error(
        404,
        "not_found",
        "there is no such run",
    )));
    frame(cx, window);
    assert_eq!(
        text(cx, window, RUN_SHEET_NOTICE_ID).as_deref(),
        Some("there is no such run")
    );
    clear_notices(cx, window);

    // A read that gets no answer says so, in place of the silent approval.
    let opened = open_with(cx, vec![proposed(1, "i-1")]);
    sheet(cx, &opened, SheetRuns::One(run_id(1)));
    click(cx, opened.window, RUN_SHEET_APPROVE_ID);
    press(cx, opened.window, "escape");
    advance(cx, &opened, TIMEOUT);
    assert_eq!(
        text(cx, opened.window, RUN_SHEET_NOTICE_ID).as_deref(),
        Some(APPROVAL_SILENT_TEXT)
    );
    advance(cx, &opened, TIMEOUT);
    assert_eq!(
        text(cx, opened.window, RUN_SHEET_NOTICE_ID).as_deref(),
        Some(DAEMON_SILENT_TEXT)
    );
}

#[gpui_kit::test]
fn escape_with_the_focus_on_approve_closes_and_sends_nothing(cx: &mut TestAppContext) {
    let opened = open_with(cx, vec![proposed(1, "i-1")]);
    sheet(cx, &opened, SheetRuns::One(run_id(1)));
    press(cx, opened.window, "tab");
    press(cx, opened.window, "tab");
    assert!(is_focused(cx, opened.window, RUN_SHEET_APPROVE_ID));
    press(cx, opened.window, "escape");
    assert!(!drawn(cx, opened.window, RUN_SHEET_ID));
    assert!(opened.tools.sent().is_empty());
    assert_eq!(awaiting(cx, &opened), 1);
}

#[gpui_kit::test]
fn an_approve_that_is_reached_while_offline_sends_nothing(cx: &mut TestAppContext) {
    let opened = open_with(cx, vec![proposed(1, "i-1")]);
    let window = opened.window;
    sheet(cx, &opened, SheetRuns::One(run_id(1)));
    assert!(enabled(cx, window, RUN_SHEET_APPROVE_ID));
    // The connection drops after the last frame and before the next: the
    // button drawn then is still enabled, and the click reaches its handler.
    // The press is sent as raw events: the test's own `click` draws a frame
    // first, which would draw the button disabled.
    let state = opened.state.clone();
    with_window(cx, window, |window, cx| {
        let position = window.find(RUN_SHEET_APPROVE_ID).bounds().center();
        state.update(cx, |state, cx| {
            state.dispatch(Action::ConnectionChanged(Connection::Reconnecting), cx)
        });
        for pressed in [true, false] {
            let event = if pressed {
                MouseDownEvent {
                    button: MouseButton::Left,
                    position,
                    modifiers: Modifiers::default(),
                    click_count: 1,
                    first_mouse: false,
                }
                .to_platform_input()
            } else {
                MouseUpEvent {
                    button: MouseButton::Left,
                    position,
                    modifiers: Modifiers::default(),
                    click_count: 1,
                }
                .to_platform_input()
            };
            window.dispatch_event(event, cx);
        }
    });
    frame(cx, window);
    assert!(opened.tools.sent().is_empty());
    assert_eq!(awaiting(cx, &opened), 1);
}

#[gpui_kit::test]
fn a_batch_is_one_decision_that_names_each_run_shown(cx: &mut TestAppContext) {
    let failed_first = failed(
        running(approved(in_batch(proposed(3, "i-3"), 7))),
        "request 1 of 1 could not be sent: secret missing: token",
        0,
    );
    let opened = open_with(
        cx,
        vec![
            in_batch(proposed(1, "i-1"), 7),
            in_batch(proposed(2, "i-2"), 7),
            failed_first,
        ],
    );
    let window = opened.window;
    sheet(cx, &opened, SheetRuns::Batch(batch_id(7)));
    assert_eq!(
        text(cx, window, RUN_SHEET_TITLE_ID).as_deref(),
        Some("Comment: 3 runs")
    );
    assert_eq!(
        text(cx, window, RUN_SHEET_APPROVE_ID).as_deref(),
        Some("Approve 2 runs")
    );
    assert_eq!(
        text(cx, window, RUN_SHEET_CANCEL_RUN_ID).as_deref(),
        Some("Cancel the runs not started (2)")
    );
    assert_eq!(
        text(cx, window, sheet_says_id(run_id(3))).as_deref(),
        Some("request 1 of 1 could not be sent: secret missing: token")
    );
    click(cx, window, RUN_SHEET_APPROVE_ID);
    assert_eq!(
        opened.tools.sent(),
        [RunCall::ApproveBatch {
            id: batch_id(7),
            // in the order the sheet lists them
            runs: vec![
                RunApproval {
                    id: run_id(2),
                    plan_digest: digest("first")
                },
                RunApproval {
                    id: run_id(1),
                    plan_digest: digest("first")
                },
            ],
        }]
    );
    // A refusal approves none: its sentence is said and the batch is listed again.
    opened.tools.answer_batch(Err(FakeTools::api_error(
        409,
        "not_approvable",
        "only a run that awaits a decision can be approved",
    )));
    frame(cx, window);
    assert_eq!(
        text(cx, window, RUN_SHEET_SAID_ID).as_deref(),
        Some("only a run that awaits a decision can be approved")
    );
    assert!(matches!(
        opened.tools.run_calls.borrow().last(),
        Some(RunCall::List(filter))
            if filter.batch == Some(batch_id(7)) && filter.limit == Some(200)
    ));
}

#[gpui_kit::test]
fn a_cut_body_is_said_and_approvable_and_hidden_characters_or_a_plan_not_whole_are_not(
    cx: &mut TestAppContext,
) {
    // Run 1: a body of size 20,000; run 2: a request flagged `hidden_characters`;
    // run 3: eleven requests.
    let mut cut = proposed(1, "i-1");
    if let Some(RunPlan::Requests { requests, .. }) = &mut cut.plan {
        requests[0].body = Some(RequestBody {
            text: "x".repeat(8192),
            size: 20_000,
        });
    }
    let mut hidden = proposed(2, "i-2");
    if let Some(RunPlan::Requests { requests, .. }) = &mut hidden.plan {
        requests[0].hidden_characters = true;
    }
    let mut large = proposed(3, "i-3");
    if let Some(RunPlan::Requests { requests, .. }) = &mut large.plan {
        *requests = (0..11).map(|_| request("{}")).collect();
    }
    let opened = open_with(cx, vec![cut, hidden, large]);
    let window = opened.window;
    sheet(cx, &opened, SheetRuns::One(run_id(1)));
    assert_eq!(
        text(cx, window, sheet_cut_id(run_id(1), 1)).as_deref(),
        Some("Only the first 8 KiB are shown. Approving sends all 20000 bytes.")
    );
    assert!(enabled(cx, window, RUN_SHEET_APPROVE_ID));
    press(cx, window, "escape");

    sheet(cx, &opened, SheetRuns::One(run_id(2)));
    assert_eq!(
        text(cx, window, sheet_hidden_id(run_id(2), 1)).as_deref(),
        Some(HIDDEN_REQUEST_TEXT)
    );
    assert_eq!(
        text(cx, window, RUN_SHEET_NOTE_ID).as_deref(),
        Some(NOT_AS_SENT_TEXT)
    );
    assert!(!enabled(cx, window, RUN_SHEET_APPROVE_ID));
    assert!(enabled(cx, window, RUN_SHEET_CANCEL_RUN_ID));
    click(cx, window, RUN_SHEET_APPROVE_ID);
    assert!(opened.tools.sent().is_empty());
    press(cx, window, "escape");

    sheet(cx, &opened, SheetRuns::One(run_id(3)));
    assert_eq!(
        text(cx, window, RUN_SHEET_NOTE_ID).as_deref(),
        Some(NOT_WHOLE_TEXT)
    );
    assert!(!enabled(cx, window, RUN_SHEET_APPROVE_ID));
    assert!(enabled(cx, window, RUN_SHEET_CANCEL_RUN_ID));
    // Ten requests are drawn, and no eleventh.
    assert!(drawn(cx, window, sheet_request_id(run_id(3), 10)));
    assert!(!drawn(cx, window, sheet_request_id(run_id(3), 11)));
    assert!(opened.tools.sent().is_empty());
}

#[gpui_kit::test]
fn a_run_that_ended_is_its_record_with_no_approve(cx: &mut TestAppContext) {
    let ended = failed(
        running(approved(proposed(1, "i-1"))),
        "the service answered 500 to request 1 of 1",
        1,
    );
    let opened = open_with(cx, vec![ended]);
    let window = opened.window;
    sheet(cx, &opened, SheetRuns::One(run_id(1)));
    assert_eq!(
        text(cx, window, sheet_says_id(run_id(1))).as_deref(),
        Some("the service answered 500 to request 1 of 1. 1 of 1 request was handed to the service. Look at the service before you start this action again.")
    );
    assert!(!enabled(cx, window, RUN_SHEET_APPROVE_ID));
    assert!(!enabled(cx, window, RUN_SHEET_CANCEL_RUN_ID));
    assert!(!drawn(cx, window, RUN_SHEET_NOTE_ID));
    // The clock's offset is UTC; each builder moved the time one second on.
    assert_eq!(
        text(cx, window, sheet_history_id(run_id(1))).as_deref(),
        Some("Proposed · Dec 2, 2026, 9:00 AM\nApproved · Dec 2, 2026, 9:00 AM\nRunning · Dec 2, 2026, 9:00 AM\nFailed · Dec 2, 2026, 9:00 AM")
    );
}

#[gpui_kit::test]
fn a_command_is_shown_one_argument_at_a_time_and_an_outcomes_link_opens_only_itself(
    cx: &mut TestAppContext,
) {
    let mut linked = done(proposed(3, "i-3"), None);
    linked.outcome.as_mut().unwrap().url =
        Some("https://example.invalid/octo-org/widgets/issues/7#c1".into());
    let mut script = done(proposed(4, "i-4"), None);
    script.outcome.as_mut().unwrap().url = Some("javascript:alert(1)".into());
    let mut hidden = local_command(5, "e-5");
    if let Some(RunPlan::Command {
        hidden_characters, ..
    }) = &mut hidden.plan
    {
        *hidden_characters = true;
    }
    let opened = open_with(
        cx,
        vec![
            done(running(local_command(2, "e-1")), Some("Finished docs")),
            linked,
            script,
            hidden,
        ],
    );
    let window = opened.window;
    sheet(cx, &opened, SheetRuns::One(run_id(2)));
    assert_eq!(
        text(cx, window, sheet_command_id(run_id(2))).as_deref(),
        Some("work finish --area docs --json")
    );
    press(cx, window, "escape");

    sheet(cx, &opened, SheetRuns::One(run_id(3)));
    click(cx, window, sheet_link_id(run_id(3)));
    assert_eq!(
        cx.opened_url().as_deref(),
        Some("https://example.invalid/octo-org/widgets/issues/7#c1")
    );
    press(cx, window, "escape");

    // An address the app does not open is no link.
    sheet(cx, &opened, SheetRuns::One(run_id(4)));
    assert!(!drawn(cx, window, sheet_link_id(run_id(4))));
    press(cx, window, "escape");

    // A command the daemon flags says so, and has no Approve.
    sheet(cx, &opened, SheetRuns::One(run_id(5)));
    assert_eq!(
        text(cx, window, sheet_hidden_id(run_id(5), 0)).as_deref(),
        Some(HIDDEN_COMMAND_TEXT)
    );
}

#[gpui_kit::test]
fn cancel_run_cancels_and_a_dropped_connection_offers_nothing(cx: &mut TestAppContext) {
    let opened = open_with(cx, vec![proposed(1, "i-1"), proposed(2, "i-2")]);
    let window = opened.window;
    sheet(cx, &opened, SheetRuns::One(run_id(1)));
    click(cx, window, RUN_SHEET_CANCEL_RUN_ID);
    assert_eq!(opened.tools.sent(), [RunCall::Cancel(run_id(1))]);
    opened
        .tools
        .answer_run(Ok(cancelled(proposed(1, "i-1"), None)));
    frame(cx, window);
    assert_eq!(
        text(cx, window, sheet_run_id(run_id(1))).as_deref(),
        Some("Issue i-1: Cancelled")
    );
    press(cx, window, "escape");

    // Another sheet, on run 2: an approval waits when the connection drops.
    sheet(cx, &opened, SheetRuns::One(run_id(2)));
    assert!(!drawn(cx, window, RUN_SHEET_OFFLINE_ID));
    click(cx, window, RUN_SHEET_APPROVE_ID);
    dispatch(
        cx,
        &opened,
        Action::ConnectionChanged(Connection::Reconnecting),
    );
    assert_eq!(
        text(cx, window, RUN_SHEET_OFFLINE_ID).as_deref(),
        Some(NOT_CONNECTED_TEXT)
    );
    // The wait is given up with its silent sentence, which stays beside the offline line.
    assert_eq!(
        text(cx, window, RUN_SHEET_SAID_ID).as_deref(),
        Some(APPROVAL_SILENT_TEXT)
    );
    assert!(!enabled(cx, window, RUN_SHEET_APPROVE_ID));
    assert!(!enabled(cx, window, RUN_SHEET_CANCEL_RUN_ID));
    assert_eq!(opened.tools.sent().len(), 2);
}

#[gpui_kit::test]
fn a_cancel_with_no_answer_says_where_to_look(cx: &mut TestAppContext) {
    let opened = open_with(cx, vec![proposed(1, "i-1")]);
    let window = opened.window;
    sheet(cx, &opened, SheetRuns::One(run_id(1)));
    click(cx, window, RUN_SHEET_CANCEL_RUN_ID);
    advance(cx, &opened, TIMEOUT);
    assert_eq!(
        text(cx, window, RUN_SHEET_SAID_ID).as_deref(),
        Some(CANCEL_SILENT_TEXT)
    );
    assert!(!enabled(cx, window, RUN_SHEET_APPROVE_ID));
    assert_eq!(
        opened.tools.run_calls.borrow().last(),
        Some(&RunCall::Read(run_id(1)))
    );
}

#[gpui_kit::test]
fn a_batch_that_is_cancelled_reads_its_runs_and_the_sheet_follows(cx: &mut TestAppContext) {
    let opened = open_with(
        cx,
        vec![
            in_batch(proposed(1, "i-1"), 7),
            in_batch(proposed(2, "i-2"), 7),
        ],
    );
    let window = opened.window;
    sheet(cx, &opened, SheetRuns::Batch(batch_id(7)));
    click(cx, window, RUN_SHEET_CANCEL_RUN_ID);
    assert_eq!(opened.tools.sent(), [RunCall::CancelBatch(batch_id(7))]);
    opened
        .tools
        .answer_batch(Ok(smithagents_core::action::ActionBatch {
            id: batch_id(7),
            runs: vec![
                cancelled(in_batch(proposed(1, "i-1"), 7), None),
                cancelled(in_batch(proposed(2, "i-2"), 7), None),
            ],
        }));
    frame(cx, window);
    assert_eq!(
        text(cx, window, sheet_run_id(run_id(2))).as_deref(),
        Some("Issue i-2: Cancelled")
    );
    assert!(!enabled(cx, window, RUN_SHEET_APPROVE_ID));
    assert!(!enabled(cx, window, RUN_SHEET_CANCEL_RUN_ID));
}
