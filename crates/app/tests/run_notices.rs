//! Headless checks of the notifications the shell pushes from the model's
//! news of runs: a run that ends is told with the daemon's sentence, and one
//! whose plan changed after its approval; what was read at connect, a cancel
//! the person pressed and a new proposal are told to nobody; a batch that
//! ends well is five notices and one count; a reconnect tells of a run that
//! ended while the link was down; a run's notice and a start's notice do not
//! replace each other.
//!
//! Every shell here is offline and connected, its tool commands a
//! [`FakeTools`] and its clock fixed at noon UTC; a wait is the test
//! executor's clock.
//!
//! Kit names are imported one by one: with `test-support` on, a glob import
//! would bring in GPUI's `test` attribute and shadow the built-in `#[test]`.

mod common;

use std::rc::Rc;
use std::time::Duration;

use chrono::DateTime;
use common::action_runs::{
    approved, batch_id, cancelled, conflict_awaiting, done, event, failed, in_batch, proposed,
    run_id, running,
};
use common::tools::{github_with_actions, item, FakeTools};
use common::ui::open_shell_options;
use gpui_kit::base::Root;
use gpui_kit::component::WindowExt as _;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AppContext as _, ElementId, Entity, TestAppContext, WindowHandle};
use smithagents_app::model::{Action, Connection};
use smithagents_app::shell::{Shell, ShellOptions};
use smithagents_app::shell_state::{Clock, SelectedRecord, ShellState};
use smithagents_app::views::action_runs_watch::{more_done_id, run_notice_id};
use smithagents_app::views::action_start::ACTION_NOTICE_ID;
use smithagents_app::views::rail::RAIL_CHANGES_ID;
use smithagents_app::views::record_pane::record_action_id;
use smithagents_core::action::ActionRun;

const NOW: &str = "2026-12-02T12:00:00Z";
const TIMEOUT: Duration = Duration::from_secs(5);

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

/// How many notifications the window holds.
fn notifications(cx: &mut TestAppContext, opened: &Opened) -> usize {
    with_window(cx, opened.window, |window, cx| {
        window.notifications(cx).len()
    })
}

struct Opened {
    window: WindowHandle<Root>,
    #[allow(dead_code)]
    shell: Entity<Shell>,
    state: Entity<ShellState>,
    tools: Rc<FakeTools>,
}

fn fixed_clock() -> Clock {
    Rc::new(|| DateTime::parse_from_rfc3339(NOW).unwrap())
}

/// An offline, connected shell in a 1200x800 window, its tool commands
/// [`Opened::tools`], its clock at [`NOW`] and its command timeout
/// [`TIMEOUT`]; the two listings at connect answered with `awaiting` and
/// `newest`.
fn open_with_runs(
    cx: &mut TestAppContext,
    awaiting: Vec<ActionRun>,
    newest: Vec<ActionRun>,
) -> Opened {
    cx.update(|cx| cx.set_reduce_motion(true));
    let tools = Rc::new(FakeTools::default());
    let mut options = ShellOptions {
        tool_commands: Some(tools.clone()),
        clock: Some(fixed_clock()),
        command_timeout: Some(TIMEOUT),
        ..Default::default()
    };
    options
        .model
        .apply(Action::ConnectionChanged(Connection::Connected));
    let (window, shell) = open_shell_options(cx, options, (1200., 800.));
    let state = shell.read_with(cx, |shell, _| shell.state().clone());
    frame(cx, window);
    tools.answer_runs(Ok(awaiting));
    tools.answer_runs(Ok(newest));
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

#[gpui_kit::test]
fn a_run_that_ends_is_told_with_the_daemons_sentence(cx: &mut TestAppContext) {
    let opened = open_with_runs(cx, Vec::new(), vec![running(approved(proposed(1, "i-1")))]);
    assert!(
        !drawn(cx, opened.window, run_notice_id(run_id(1))),
        "what was read at connect is told to nobody"
    );
    let ended = failed(
        running(approved(proposed(1, "i-1"))),
        "request 1 of 1 got no answer (timeout); it may have reached the service",
        1,
    );
    dispatch(cx, &opened, event(1, ended.clone()));
    assert_eq!(
        text(cx, opened.window, run_notice_id(run_id(1))).as_deref(),
        Some("Issue i-1: request 1 of 1 got no answer (timeout); it may have reached the service. 1 of 1 request was handed to the service. Look at the service before you start this action again.")
    );
    // The same event again (a replay) tells nothing new: one notification.
    dispatch(cx, &opened, event(1, ended));
    assert_eq!(notifications(cx, &opened), 1);
    // It says to look first, so it does not hide by itself.
    cx.executor().advance_clock(Duration::from_secs(60));
    frame(cx, opened.window);
    assert!(drawn(cx, opened.window, run_notice_id(run_id(1))));
}

#[gpui_kit::test]
fn a_plan_that_changed_after_its_approval_is_told_and_counted_on_the_rail(cx: &mut TestAppContext) {
    let opened = open_with_runs(cx, Vec::new(), vec![approved(proposed(2, "i-2"))]);
    dispatch(
        cx,
        &opened,
        event(1, conflict_awaiting(approved(proposed(2, "i-2")))),
    );
    assert_eq!(
        text(cx, opened.window, run_notice_id(run_id(2))).as_deref(),
        Some("Issue i-2: the plan changed since it was approved; nothing was sent: approve the new plan or cancel")
    );
    assert_eq!(
        text(cx, opened.window, RAIL_CHANGES_ID).as_deref(),
        Some("Changes (1 awaiting your approval)")
    );
}

#[gpui_kit::test]
fn a_cancel_the_person_pressed_and_a_new_proposal_tell_nothing(cx: &mut TestAppContext) {
    let opened = open_with_runs(cx, Vec::new(), Vec::new());
    dispatch(cx, &opened, event(1, proposed(3, "i-3")));
    dispatch(cx, &opened, event(2, cancelled(proposed(3, "i-3"), None)));
    assert_eq!(notifications(cx, &opened), 0);
    // A proposal the daemon cancelled after 24 hours is told.
    dispatch(cx, &opened, event(3, proposed(4, "i-4")));
    dispatch(
        cx,
        &opened,
        event(
            4,
            cancelled(
                proposed(4, "i-4"),
                Some("the proposal was not decided in 24 hours"),
            ),
        ),
    );
    assert_eq!(
        text(cx, opened.window, run_notice_id(run_id(4))).as_deref(),
        Some("Issue i-4: the proposal was not decided in 24 hours")
    );
    assert_eq!(notifications(cx, &opened), 1);
}

#[gpui_kit::test]
fn a_batch_that_ends_well_is_five_notices_and_one_count(cx: &mut TestAppContext) {
    let held = |n: u32| in_batch(running(approved(proposed(n, &format!("i-{n}")))), 7);
    let opened = open_with_runs(cx, Vec::new(), (1..=8).map(held).collect());
    dispatch(
        cx,
        &opened,
        event(1, failed(held(8), "the service said no", 0)),
    );
    for n in 1..=7 {
        dispatch(cx, &opened, event(1 + u64::from(n), done(held(n), None)));
    }
    assert_eq!(
        notifications(cx, &opened),
        7,
        "five done, one count, one failure"
    );
    assert_eq!(
        text(cx, opened.window, more_done_id(batch_id(7))).as_deref(),
        Some("and 2 more, in Changes")
    );
    assert!(
        drawn(cx, opened.window, run_notice_id(run_id(8))),
        "a failure always has its own"
    );
    assert!(drawn(cx, opened.window, run_notice_id(run_id(5))));
    assert!(!drawn(cx, opened.window, run_notice_id(run_id(6))));
    assert!(!drawn(cx, opened.window, run_notice_id(run_id(7))));
}

#[gpui_kit::test]
fn a_reconnect_tells_of_a_run_that_ended_while_the_link_was_down(cx: &mut TestAppContext) {
    let opened = open_with_runs(cx, Vec::new(), vec![running(approved(proposed(1, "i-1")))]);
    dispatch(
        cx,
        &opened,
        Action::ConnectionChanged(Connection::Reconnecting),
    );
    dispatch(
        cx,
        &opened,
        Action::ConnectionChanged(Connection::Connected),
    );
    opened.tools.answer_runs(Ok(Vec::new()));
    opened.tools.answer_runs(Ok(vec![done(
        running(approved(proposed(1, "i-1"))),
        Some("Commented on #7"),
    )]));
    frame(cx, opened.window);
    assert_eq!(
        text(cx, opened.window, run_notice_id(run_id(1))).as_deref(),
        Some("Issue i-1: Commented on #7")
    );
}

#[gpui_kit::test]
fn news_waits_until_the_runs_are_known(cx: &mut TestAppContext) {
    let opened = open_with_runs(cx, Vec::new(), vec![running(approved(proposed(1, "i-1")))]);
    let ended = done(
        running(approved(proposed(1, "i-1"))),
        Some("Commented on #7"),
    );
    // The run ends and the runs are dropped before the window hears of
    // either: the news is made, but the model does not know its runs.
    opened.state.update(cx, |state, cx| {
        state.dispatch(event(1, ended.clone()), cx);
        state.dispatch(Action::ActionRunsUnknown, cx);
    });
    frame(cx, opened.window);
    assert_eq!(
        notifications(cx, &opened),
        0,
        "nothing is told while unknown"
    );
    // The runs are read again: the news is told, once.
    let load = Action::ActionRunsLoaded {
        newest: vec![ended],
        awaiting: Vec::new(),
    };
    dispatch(cx, &opened, load.clone());
    assert_eq!(
        text(cx, opened.window, run_notice_id(run_id(1))).as_deref(),
        Some("Issue i-1: Commented on #7")
    );
    dispatch(cx, &opened, load);
    assert_eq!(notifications(cx, &opened), 1);
}

#[gpui_kit::test]
fn a_later_notice_of_a_run_replaces_the_earlier_and_one_that_does_not_stay_hides(
    cx: &mut TestAppContext,
) {
    let opened = open_with_runs(cx, Vec::new(), vec![approved(proposed(2, "i-2"))]);
    let conflict = conflict_awaiting(approved(proposed(2, "i-2")));
    dispatch(cx, &opened, event(1, conflict.clone()));
    assert_eq!(
        text(cx, opened.window, run_notice_id(run_id(2))).as_deref(),
        Some("Issue i-2: the plan changed since it was approved; nothing was sent: approve the new plan or cancel")
    );
    dispatch(
        cx,
        &opened,
        event(
            2,
            cancelled(conflict, Some("the proposal was not decided in 24 hours")),
        ),
    );
    assert_eq!(
        text(cx, opened.window, run_notice_id(run_id(2))).as_deref(),
        Some("Issue i-2: the proposal was not decided in 24 hours")
    );
    assert_eq!(
        notifications(cx, &opened),
        1,
        "the later replaced the earlier"
    );
    // It does not say to look first, so it hides by itself.
    cx.executor().advance_clock(Duration::from_secs(60));
    frame(cx, opened.window);
    assert!(!drawn(cx, opened.window, run_notice_id(run_id(2))));
    assert_eq!(notifications(cx, &opened), 0);
}

#[gpui_kit::test]
fn a_runs_notice_and_a_starts_notice_do_not_replace_each_other(cx: &mut TestAppContext) {
    let opened = open_with_runs(cx, Vec::new(), vec![running(approved(proposed(1, "i-1")))]);
    let status = github_with_actions();
    let tools = status.tools.clone();
    dispatch(
        cx,
        &opened,
        Action::PluginsLoaded {
            plugins: vec![status],
            tools,
        },
    );
    let record = SelectedRecord {
        tool_id: "github:issues".into(),
        plugin_id: "github".into(),
        resource: "issue".into(),
        item: item("i-9", "Issue i-9", serde_json::json!({})),
    };
    opened
        .state
        .update(cx, |state, cx| state.select_record(record, cx));
    frame(cx, opened.window);
    // A remote start the daemon refuses: the start's notice is drawn.
    click(cx, opened.window, record_action_id("close"));
    opened.tools.answer_start(Err(FakeTools::api_error(
        409,
        "plugin_disabled",
        "the plugin is off",
    )));
    frame(cx, opened.window);
    assert!(drawn(cx, opened.window, ACTION_NOTICE_ID));
    // A held run fails: both are drawn.
    dispatch(
        cx,
        &opened,
        event(
            1,
            failed(running(approved(proposed(1, "i-1"))), "it broke", 0),
        ),
    );
    assert!(drawn(cx, opened.window, run_notice_id(run_id(1))));
    assert!(drawn(cx, opened.window, ACTION_NOTICE_ID));
    assert_eq!(notifications(cx, &opened), 2);
}
