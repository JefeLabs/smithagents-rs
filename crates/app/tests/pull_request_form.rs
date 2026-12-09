//! Headless checks of the pull request's form: it starts from the draft, `Review plan…`
//! sends the request and opens the run's sheet, Enter presses nothing, a refusal is said in
//! the form which keeps every value, Cancel sends nothing, and no answer says so and keeps the
//! button off.
//!
//! Every shell here is offline and connected, its host commands a [`FakeHosts`]; a wait is the
//! test executor's clock. Nothing opens the form but these tests: the agent bar will.
//!
//! Kit names are imported one by one: with `test-support` on, a glob import would bring in
//! GPUI's `test` attribute and shadow the built-in `#[test]`.

mod common;

use std::rc::Rc;
use std::time::Duration;

use common::action_runs::{batch_id, proposed};
use common::hosts::{pull_request_draft, ready_host, FakeHosts, HostCall};
use common::steps::{click, dialog_open, drawn, frame, label_of, type_into, with_window};
use common::ui::open_shell_options;
use gpui_kit::base::Root;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AppContext as _, Entity, TestAppContext, WindowHandle};
use smithagents_app::actions_vm::{REVIEW_PLAN_LABEL, START_SILENT_TEXT};
use smithagents_app::model::{Action, Connection, ShellModel};
use smithagents_app::shell::{Shell, ShellOptions};
use smithagents_app::views::input_form::form_control_id;
use smithagents_app::views::pull_request_form::{
    self, PULL_REQUEST_CANCEL_ID, PULL_REQUEST_FIRST_LINE_ID, PULL_REQUEST_FORM_ID,
    PULL_REQUEST_SAID_ID, PULL_REQUEST_SUBMIT_ID,
};
use smithagents_app::views::run_sheet::RUN_SHEET_ID;
use smithagents_core::action::ActionBatch;
use smithagents_core::hosts::{ClosesIssue, OpenPullRequest, PullRequestDraft};
use smithagents_core::ids::{AgentId, RepoId};

const TIMEOUT: Duration = Duration::from_secs(5);

struct Opened {
    window: WindowHandle<Root>,
    shell: Entity<Shell>,
    fake: Rc<FakeHosts>,
}

/// An offline shell, connected, with the form open on `draft`.
fn form_on(cx: &mut TestAppContext, draft: PullRequestDraft) -> Opened {
    // A dialog closes at once: no frame of its exit follows.
    cx.update(|cx| cx.set_reduce_motion(true));
    let fake = Rc::new(FakeHosts::default());
    fake.answer_hosts(Ok(vec![]));
    let mut model = ShellModel::new();
    model.apply(Action::ConnectionChanged(Connection::Connected));
    let (window, shell) = open_shell_options(
        cx,
        ShellOptions {
            model,
            host_commands: Some(fake.clone()),
            command_timeout: Some(TIMEOUT),
            ..Default::default()
        },
        (1200., 800.),
    );
    let services = shell.read_with(cx, |shell, _| shell.services().clone());
    cx.update_window(window.into(), |_, window, cx| {
        pull_request_form::open(services, draft, window, cx)
    })
    .unwrap_or_else(|e| panic!("the window is gone: {e}"));
    frame(cx, window);
    Opened {
        window,
        shell,
        fake,
    }
}

#[gpui_kit::test]
fn the_form_starts_from_the_draft_and_review_plan_opens_the_sheet(cx: &mut TestAppContext) {
    let id = AgentId::new();
    let closes = ClosesIssue {
        id: "git.example.com/octo/alpha#7".into(),
        reference: "#7".into(),
        title: "Parser crashes".into(),
    };
    let opened = form_on(cx, pull_request_draft(id, true, Some(closes)));
    let w = opened.window;
    assert_eq!(
        label_of(cx, w, PULL_REQUEST_FIRST_LINE_ID).as_deref(),
        Some("From agent/mercury-1a2b3c4d into main on git.example.com/octo/alpha. Nothing is sent until you approve the request Host Plug plans.")
    );
    with_window(cx, w, |window, _| {
        assert_eq!(
            window.find(form_control_id("title")).value(),
            Some("Parser reads an empty file")
        );
        assert_eq!(window.find(form_control_id("base")).value(), Some("main"));
        assert_eq!(window.find(form_control_id("draft")).checked(), Some(false));
        assert_eq!(window.find(form_control_id("closes")).checked(), Some(true));
        assert_eq!(
            window.find(PULL_REQUEST_SUBMIT_ID).label(),
            Some(REVIEW_PLAN_LABEL)
        );
    });
    type_into(
        cx,
        w,
        form_control_id("title"),
        "Parser reads an empty file again",
    );
    let run = proposed(1, "git.example.com/octo/alpha");
    opened.fake.answer_open(Ok(ActionBatch {
        id: batch_id(1),
        runs: vec![run.clone()],
    }));
    click(cx, w, PULL_REQUEST_SUBMIT_ID);
    assert_eq!(
        opened.fake.sent().last(),
        Some(&HostCall::Open(
            id,
            OpenPullRequest {
                title: "Parser reads an empty file again".into(),
                body: "Two lines.\nAnd more.".into(),
                base: "main".into(),
                draft: false,
                closes: true
            }
        ))
    );
    assert!(!drawn(cx, w, PULL_REQUEST_FORM_ID));
    assert!(drawn(cx, w, RUN_SHEET_ID), "the run's sheet opens");
}

#[gpui_kit::test]
fn enter_presses_nothing(cx: &mut TestAppContext) {
    let opened = form_on(cx, pull_request_draft(AgentId::new(), true, None));
    click(cx, opened.window, form_control_id("title"));
    with_window(cx, opened.window, |window, cx| window.press("enter", cx));
    frame(cx, opened.window);
    assert!(!opened
        .fake
        .sent()
        .iter()
        .any(|c| matches!(c, HostCall::Open(..))));
    assert!(drawn(cx, opened.window, PULL_REQUEST_FORM_ID));
}

#[gpui_kit::test]
fn a_refusal_is_said_in_the_form_which_keeps_every_value(cx: &mut TestAppContext) {
    let opened = form_on(cx, pull_request_draft(AgentId::new(), true, None));
    let w = opened.window;
    let waiting = "A pull request for git.example.com/octo/alpha is waiting for a decision or being sent in Changes. Approve or cancel it, or wait for it, then try again.";
    opened.fake.answer_open(Err(FakeHosts::api_error(
        409,
        "pull_request_waiting",
        waiting,
    )));
    type_into(cx, w, form_control_id("title"), "Kept as typed");
    click(cx, w, PULL_REQUEST_SUBMIT_ID);
    assert_eq!(
        label_of(cx, w, PULL_REQUEST_SAID_ID).as_deref(),
        Some(waiting)
    );
    with_window(cx, w, |window, _| {
        assert_eq!(
            window.find(form_control_id("title")).value(),
            Some("Kept as typed")
        )
    });
}

#[gpui_kit::test]
fn cancel_sends_nothing(cx: &mut TestAppContext) {
    let opened = form_on(cx, pull_request_draft(AgentId::new(), true, None));
    click(cx, opened.window, PULL_REQUEST_CANCEL_ID);
    assert!(!dialog_open(cx, opened.window));
    assert!(!opened
        .fake
        .sent()
        .iter()
        .any(|c| matches!(c, HostCall::Open(..))));
}

#[gpui_kit::test]
fn no_answer_says_so_and_keeps_the_button_off(cx: &mut TestAppContext) {
    // The start is held: nothing answers it.
    let opened = form_on(cx, pull_request_draft(AgentId::new(), true, None));
    let w = opened.window;
    click(cx, w, PULL_REQUEST_SUBMIT_ID);
    cx.executor()
        .advance_clock(TIMEOUT + Duration::from_secs(1));
    frame(cx, w);
    assert_eq!(
        label_of(cx, w, PULL_REQUEST_SAID_ID).as_deref(),
        Some(START_SILENT_TEXT)
    );
    with_window(cx, w, |window, _| {
        assert_eq!(window.find(PULL_REQUEST_SUBMIT_ID).disabled(), Some(true))
    });
}

#[gpui_kit::test]
fn cancel_is_disabled_while_the_request_waits(cx: &mut TestAppContext) {
    let opened = form_on(cx, pull_request_draft(AgentId::new(), true, None));
    let w = opened.window;
    click(cx, w, PULL_REQUEST_SUBMIT_ID);
    with_window(cx, w, |window, _| {
        assert_eq!(window.find(PULL_REQUEST_CANCEL_ID).disabled(), Some(true));
    });
    click(cx, w, PULL_REQUEST_CANCEL_ID);
    assert!(drawn(cx, w, PULL_REQUEST_FORM_ID), "Cancel does nothing");
}

#[gpui_kit::test]
fn escape_while_the_request_waits_keeps_the_form_and_its_answer_is_seen(cx: &mut TestAppContext) {
    let id = AgentId::new();
    let opened = form_on(cx, pull_request_draft(id, true, None));
    let w = opened.window;
    click(cx, w, PULL_REQUEST_SUBMIT_ID);
    with_window(cx, w, |window, cx| window.press("escape", cx));
    frame(cx, w);
    assert!(
        drawn(cx, w, PULL_REQUEST_FORM_ID),
        "Escape does not close it"
    );
    opened.fake.release_open(Ok(ActionBatch {
        id: batch_id(1),
        runs: vec![proposed(1, "git.example.com/octo/alpha")],
    }));
    frame(cx, w);
    assert!(!drawn(cx, w, PULL_REQUEST_FORM_ID));
    assert!(
        drawn(cx, w, RUN_SHEET_ID),
        "the answer opens the run's sheet"
    );
}

#[gpui_kit::test]
fn host_of_finds_the_repository_s_host_once_the_hosts_are_known(cx: &mut TestAppContext) {
    let opened = form_on(cx, pull_request_draft(AgentId::new(), true, None));
    let (alpha, beta) = (RepoId::new(), RepoId::new());
    let host_of = |cx: &mut TestAppContext, id| {
        opened.shell.read_with(cx, |shell, cx| {
            shell.services().hosts.read(cx).host_of(id).cloned()
        })
    };
    assert_eq!(host_of(cx, alpha), None, "the hosts are not known yet");
    let known = ready_host(alpha, "git.example.com/octo/alpha");
    let state = opened.shell.read_with(cx, |shell, _| shell.state().clone());
    state.update(cx, |state, cx| {
        state.dispatch(Action::RepoHostsLoaded(vec![known.clone()]), cx)
    });
    assert_eq!(host_of(cx, alpha), Some(known));
    assert_eq!(host_of(cx, beta), None, "a repository the list lacks");
}
