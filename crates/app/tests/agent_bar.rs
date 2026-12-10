//! Headless checks of the bar above an agent's chat: its mark, `Open pull request…`,
//! `Deliver changes` and what a delivery says, through gpui-kit's `test-support`. `Deliver changes`
//! and the pull request's draft go to fakes, so no daemon runs.
//!
//! Kit names are imported one by one: with `test-support` on, a glob import would bring in
//! GPUI's `test` attribute and shadow the built-in `#[test]`.

mod common;

use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;
use std::time::Duration;

use common::hosts::{pull_request_draft, ready_host, FakeHosts, HostCall};
use common::intents::intent;
use common::steps::drawn;
use common::ui::{agent, fake_connection, open_shell_options};
use futures::future::LocalBoxFuture;
use futures::FutureExt as _;
use gpui_kit::base::{test_support, Root};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AppContext as _, Bounds, ElementId, Entity, Pixels, TestAppContext, WindowHandle};
use smithagents_app::deliver_vm::{
    DELIVERING_LABEL, DELIVER_FAILED, DELIVER_LABEL, UNCOMMITTED_TEXT,
};
use smithagents_app::link::{AgentCommands, LinkError};
use smithagents_app::model::{Action, Connection, ShellModel};
use smithagents_app::pull_request_vm::{
    form_first_line, OPEN_PULL_REQUEST_LABEL, PULL_REQUEST_FAILED,
};
use smithagents_app::shell::ShellOptions;
use smithagents_app::shell_state::ShellState;
use smithagents_app::view_models::{
    AgentMark, StatusKind, CONTAINER_COMMAND_TIMEOUT, DAEMON_SILENT_TEXT, NOT_CONNECTED_TEXT,
};
use smithagents_app::views::agent_bar::{
    agent_bar_mark_id, AGENT_BAR_ID, DELIVERED_LINE_ID, DELIVER_ID, OPEN_COMPARE_ID,
    OPEN_PULL_REQUEST_ID, UNCOMMITTED_LINE_ID,
};
use smithagents_app::views::agents::NOTICE_ID;
use smithagents_app::views::center::CONTENT_ID;
use smithagents_app::views::pull_request_form::{
    PULL_REQUEST_CANCEL_ID, PULL_REQUEST_FIRST_LINE_ID, PULL_REQUEST_FORM_ID,
};
use smithagents_client::ClientError;
use smithagents_core::agent::{
    AddSourceControl, Agent, AgentState, DeliverAnswer, Delivery, Isolation, Repo,
};
use smithagents_core::event::{Event, EventKind};
use smithagents_core::ids::{AgentId, RepoId};
use smithagents_core::intent::{IntentState, Phase};

/// Agent commands for the bar: each Deliver is recorded and answered with the next queued
/// result, else waits for ever; every other command panics (the bar sends none).
#[derive(Default)]
struct FakeDeliveries {
    delivers: RefCell<Vec<AgentId>>,
    results: RefCell<VecDeque<Result<DeliverAnswer, LinkError>>>,
}

impl FakeDeliveries {
    fn queue(&self, result: Result<DeliverAnswer, LinkError>) {
        self.results.borrow_mut().push_back(result);
    }
}

impl AgentCommands for FakeDeliveries {
    fn deliver_agent(
        &self,
        id: AgentId,
    ) -> LocalBoxFuture<'static, Result<DeliverAnswer, LinkError>> {
        self.delivers.borrow_mut().push(id);
        match self.results.borrow_mut().pop_front() {
            Some(result) => async move { result }.boxed_local(),
            None => futures::future::pending().boxed_local(),
        }
    }

    fn create_agent(
        &self,
        repo_id: RepoId,
        _: Option<Isolation>,
    ) -> LocalBoxFuture<'static, Result<Agent, LinkError>> {
        panic!("the agent bar created an agent in {repo_id}")
    }

    fn close_agent(&self, id: AgentId) -> LocalBoxFuture<'static, Result<(), LinkError>> {
        panic!("the agent bar closed {id}")
    }

    fn close_agent_discarding(
        &self,
        id: AgentId,
    ) -> LocalBoxFuture<'static, Result<(), LinkError>> {
        panic!("the agent bar discarded {id}")
    }

    fn add_repo(
        &self,
        path: &std::path::Path,
        _: AddSourceControl,
    ) -> LocalBoxFuture<'static, Result<Repo, LinkError>> {
        panic!("the agent bar added a repository: {}", path.display())
    }

    fn set_source_control(
        &self,
        id: RepoId,
        _: bool,
    ) -> LocalBoxFuture<'static, Result<Repo, LinkError>> {
        panic!("the agent bar switched the source control of {id}")
    }
}

fn container_agent(name: &str, state: AgentState) -> Agent {
    Agent {
        isolation: Isolation::Container,
        state,
        ..agent(name)
    }
}

fn answer_for(agent: &Agent, compare_url: Option<&str>, uncommitted: bool) -> DeliverAnswer {
    DeliverAnswer {
        agent: agent.clone(),
        branch: "agent/mercury-1a2b3c4d".into(),
        base: "main".into(),
        commit: "1a2b3c4d".repeat(5),
        remote: "https://example.invalid/octo/alpha.git".into(),
        compare_url: compare_url.map(str::to_owned),
        uncommitted,
    }
}

/// A connected model with these agents and repositories.
fn connected(agents: Vec<Agent>, repos: Vec<Repo>) -> ShellModel {
    let mut model = ShellModel::new();
    model.apply(Action::Snapshot {
        agents,
        repos,
        latest_seq: 1,
    });
    model.apply(Action::ConnectionChanged(Connection::Connected));
    model
}

/// The shell's options: these agents, `fake` for the commands, tabs that open.
fn with_commands(agents: Vec<Agent>, fake: &Rc<FakeDeliveries>) -> ShellOptions {
    ShellOptions {
        model: connected(agents, vec![]),
        commands: Some(fake.clone()),
        connection_info: Some(fake_connection()),
        ..Default::default()
    }
}

/// Opens the shell from `options` in a 1200x800 window and draws a frame.
fn open_bar(
    cx: &mut TestAppContext,
    options: ShellOptions,
) -> (WindowHandle<Root>, Entity<ShellState>) {
    // A dialog closes at once: no frame of its exit follows.
    cx.update(|cx| cx.set_reduce_motion(true));
    let (window, shell) = open_shell_options(cx, options, (1200., 800.));
    let state = shell.read_with(cx, |shell, _| shell.state().clone());
    cx.update_window(window.into(), |_, window, cx| window.render_frame(cx))
        .unwrap_or_else(|e| panic!("the window: {e}"));
    (window, state)
}

fn open_tab(cx: &mut TestAppContext, state: &Entity<ShellState>, id: AgentId) {
    state.update(cx, |state, cx| state.dispatch(Action::OpenTab(id), cx));
    cx.run_until_parked();
}

/// Sends the daemon's event `kind` as number `seq`.
fn agent_event(cx: &mut TestAppContext, state: &Entity<ShellState>, kind: EventKind, seq: u64) {
    let at = "2026-11-24T10:00:00Z"
        .parse()
        .unwrap_or_else(|e| panic!("a time: {e}"));
    state.update(cx, |state, cx| {
        state.dispatch(Action::Event(Event { seq, at, kind }), cx)
    });
    cx.run_until_parked();
}

fn click(cx: &mut TestAppContext, window: WindowHandle<Root>, id: impl Into<ElementId>) {
    let id = id.into();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click(id, cx);
    })
    .unwrap_or_else(|e| panic!("the window: {e}"));
    cx.run_until_parked();
}

/// The text painted in the last frame inside the element `id`.
fn texts_within(window: &gpui_kit::Window, id: &ElementId) -> Vec<(String, Bounds<Pixels>)> {
    test_support::texts(window)
        .into_iter()
        .filter(|text| text.path().contains(id))
        .map(|text| (text.text().to_owned(), text.bounds()))
        .collect()
}

/// The first text drawn inside `id` in a fresh frame, else (a button's text is not drawn
/// under its id) the element's accessible name; `None` when `id` is not drawn.
fn label_of(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    id: impl Into<ElementId>,
) -> Option<String> {
    let id = id.into();
    let mut text = None;
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        text = texts_within(window, &id)
            .into_iter()
            .next()
            .map(|(text, _)| text)
            .or_else(|| {
                window
                    .try_find(id.clone())
                    .and_then(|element| element.label().map(str::to_owned))
            });
    })
    .unwrap_or_else(|e| panic!("the window: {e}"));
    text
}

fn disabled(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    id: impl Into<ElementId>,
) -> Option<bool> {
    let id = id.into();
    let mut disabled = None;
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        disabled = window.try_find(id).and_then(|element| element.disabled());
    })
    .unwrap_or_else(|e| panic!("the window: {e}"));
    disabled
}

/// The agents pane's notification text, if one is showing.
fn notice(cx: &mut TestAppContext, window: WindowHandle<Root>) -> Option<String> {
    let mut text = None;
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        text = window
            .try_find(NOTICE_ID)
            .and_then(|notice| notice.value().map(str::to_owned));
    })
    .unwrap_or_else(|e| panic!("the window: {e}"));
    text
}

/// What the status bar shows as the transient message.
fn status(cx: &mut TestAppContext, state: &Entity<ShellState>) -> Option<(StatusKind, String)> {
    state.read_with(cx, |state, _| {
        state.status_message().map(|m| (m.kind, m.text))
    })
}

/// The center's top edge as the shell last reported it, after a frame and its deferred
/// report.
fn center_top(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    state: &Entity<ShellState>,
) -> f64 {
    cx.update_window(window.into(), |_, window, cx| window.render_frame(cx))
        .unwrap_or_else(|e| panic!("the window: {e}"));
    cx.run_until_parked();
    state
        .read_with(cx, |state, _| state.center_rect())
        .unwrap_or_else(|| panic!("the center was not laid out"))
        .y
}

#[gpui_kit::test]
fn the_bar_shows_for_a_container_agent_only(cx: &mut TestAppContext) {
    let venus = agent("Venus");
    let mercury = container_agent("Mercury", AgentState::Idle);
    let fake = Rc::new(FakeDeliveries::default());
    let (window, state) = open_bar(
        cx,
        with_commands(vec![venus.clone(), mercury.clone()], &fake),
    );
    // This shell has no host commands: no host is known and no agent is offered a pull request,
    // so only a container agent's mark draws the bar.
    assert!(state.read_with(cx, |state, cx| state
        .services()
        .hosts
        .read(cx)
        .repo_hosts()
        .is_none()));
    open_tab(cx, &state, venus.id);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(
            window.try_find(AGENT_BAR_ID).is_none(),
            "no bar for a worktree agent"
        );
    })
    .unwrap_or_else(|e| panic!("the window: {e}"));
    open_tab(cx, &state, mercury.id);
    assert_eq!(
        label_of(cx, window, agent_bar_mark_id(AgentMark::Container)).as_deref(),
        Some("Container")
    );
    assert_eq!(
        label_of(cx, window, DELIVER_ID).as_deref(),
        Some(DELIVER_LABEL)
    );
    assert_ne!(
        disabled(cx, window, DELIVER_ID),
        Some(true),
        "enabled while Idle"
    );
    let working = Agent {
        state: AgentState::Working,
        ..mercury.clone()
    };
    agent_event(cx, &state, EventKind::AgentUpdated(working), 2);
    assert_eq!(
        disabled(cx, window, DELIVER_ID),
        Some(true),
        "disabled while Working"
    );
}

#[gpui_kit::test]
fn deliver_shows_what_was_pushed_and_opens_only_an_allowed_page(cx: &mut TestAppContext) {
    let mercury = container_agent("Mercury", AgentState::Idle);
    let fake = Rc::new(FakeDeliveries::default());
    let page = "https://github.com/octo/alpha/compare/main...agent/mercury-1a2b3c4d?expand=1";
    fake.queue(Ok(answer_for(&mercury, Some(page), true)));
    let (window, state) = open_bar(cx, with_commands(vec![mercury.clone()], &fake));
    open_tab(cx, &state, mercury.id);
    click(cx, window, DELIVER_ID);
    assert_eq!(*fake.delivers.borrow(), [mercury.id]);
    assert_eq!(
        label_of(cx, window, DELIVERED_LINE_ID).as_deref(),
        Some("Delivered 1a2b3c4 to origin as agent/mercury-1a2b3c4d.")
    );
    assert_eq!(
        label_of(cx, window, UNCOMMITTED_LINE_ID).as_deref(),
        Some(UNCOMMITTED_TEXT)
    );
    click(cx, window, OPEN_COMPARE_ID);
    assert_eq!(cx.opened_url().as_deref(), Some(page));

    fake.queue(Ok(answer_for(&mercury, None, false)));
    click(cx, window, DELIVER_ID);
    assert_eq!(fake.delivers.borrow().len(), 2);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(
            window.try_find(OPEN_COMPARE_ID).is_none(),
            "no address, no button"
        );
        assert!(
            window.try_find(UNCOMMITTED_LINE_ID).is_none(),
            "nothing left uncommitted"
        );
    })
    .unwrap_or_else(|e| panic!("the window: {e}"));
}

#[gpui_kit::test]
fn a_refused_delivery_shows_the_daemon_s_sentence(cx: &mut TestAppContext) {
    let mercury = container_agent("Mercury", AgentState::Idle);
    let fake = Rc::new(FakeDeliveries::default());
    let sentence = "This agent has no commits to deliver.";
    fake.queue(Err(LinkError::Client(ClientError::Api {
        status: 409,
        code: "nothing_to_deliver".into(),
        message: sentence.into(),
    })));
    let (window, state) = open_bar(cx, with_commands(vec![mercury.clone()], &fake));
    open_tab(cx, &state, mercury.id);
    click(cx, window, DELIVER_ID);
    assert_eq!(notice(cx, window).as_deref(), Some(sentence));
    assert_eq!(
        status(cx, &state),
        Some((StatusKind::Error, format!("{DELIVER_FAILED}: {sentence}")))
    );
    assert_eq!(
        label_of(cx, window, DELIVER_ID).as_deref(),
        Some(DELIVER_LABEL),
        "free again"
    );
}

#[gpui_kit::test]
fn a_dropped_connection_gives_a_delivery_up(cx: &mut TestAppContext) {
    let mercury = container_agent("Mercury", AgentState::Idle);
    // No answer queued: it waits for ever.
    let fake = Rc::new(FakeDeliveries::default());
    let (window, state) = open_bar(cx, with_commands(vec![mercury.clone()], &fake));
    open_tab(cx, &state, mercury.id);
    click(cx, window, DELIVER_ID);
    assert_eq!(
        label_of(cx, window, DELIVER_ID).as_deref(),
        Some(DELIVERING_LABEL)
    );
    state.update(cx, |state, cx| {
        state.dispatch(Action::ConnectionChanged(Connection::Reconnecting), cx)
    });
    cx.run_until_parked();
    assert_eq!(
        label_of(cx, window, DELIVER_ID).as_deref(),
        Some(DELIVER_LABEL)
    );
    assert_eq!(notice(cx, window).as_deref(), Some(DAEMON_SILENT_TEXT));
}

#[gpui_kit::test]
fn the_page_starts_under_the_bar_and_takes_its_room_back(cx: &mut TestAppContext) {
    let venus = agent("Venus");
    let mercury = container_agent("Mercury", AgentState::Idle);
    let fake = Rc::new(FakeDeliveries::default());
    let (window, state) = open_bar(
        cx,
        with_commands(vec![venus.clone(), mercury.clone()], &fake),
    );
    open_tab(cx, &state, venus.id);
    let without = center_top(cx, window, &state);
    open_tab(cx, &state, mercury.id);
    let with_bar = center_top(cx, window, &state);
    assert!(
        with_bar > without,
        "the page starts under the bar: {with_bar} against {without}"
    );
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        let (bar, content) = (
            window.find(AGENT_BAR_ID).bounds(),
            window.find(CONTENT_ID).bounds(),
        );
        assert!(
            bar.bottom() <= content.top(),
            "{bar:?} ends above {content:?}"
        );
    })
    .unwrap_or_else(|e| panic!("the window: {e}"));
    open_tab(cx, &state, venus.id);
    assert!(
        (center_top(cx, window, &state) - without).abs() < 0.5,
        "a worktree agent's tab takes the room back"
    );
    open_tab(cx, &state, mercury.id);
    agent_event(
        cx,
        &state,
        EventKind::AgentClosed {
            agent_id: mercury.id,
        },
        2,
    );
    assert!(
        (center_top(cx, window, &state) - without).abs() < 0.5,
        "closing the container agent takes the room back"
    );
}

#[gpui_kit::test]
fn deliver_waits_the_container_timeout(cx: &mut TestAppContext) {
    let mercury = container_agent("Mercury", AgentState::Idle);
    // No answer queued: it waits for ever.
    let fake = Rc::new(FakeDeliveries::default());
    let (window, state) = open_bar(
        cx,
        ShellOptions {
            model: connected(vec![mercury.clone()], vec![]),
            commands: Some(fake.clone()),
            connection_info: Some(fake_connection()),
            command_timeout: Some(Duration::from_secs(5)),
            ..Default::default()
        },
    );
    open_tab(cx, &state, mercury.id);
    click(cx, window, DELIVER_ID);
    cx.executor().advance_clock(Duration::from_secs(6));
    cx.run_until_parked();
    assert_eq!(
        notice(cx, window),
        None,
        "still waiting after the command timeout"
    );
    assert_eq!(
        label_of(cx, window, DELIVER_ID).as_deref(),
        Some(DELIVERING_LABEL)
    );
    cx.executor()
        .advance_clock(CONTAINER_COMMAND_TIMEOUT - Duration::from_secs(6 + 1));
    cx.run_until_parked();
    assert_eq!(
        label_of(cx, window, DELIVER_ID).as_deref(),
        Some(DELIVERING_LABEL),
        "still delivering one second before the container timeout"
    );
    assert_eq!(
        notice(cx, window),
        None,
        "still waiting one second before the container timeout"
    );
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();
    assert_eq!(notice(cx, window).as_deref(), Some(DAEMON_SILENT_TEXT));
    assert_eq!(*fake.delivers.borrow(), [mercury.id]);
}

#[gpui_kit::test]
fn an_address_that_is_not_a_web_page_is_never_offered_or_opened(cx: &mut TestAppContext) {
    let mercury = container_agent("Mercury", AgentState::Idle);
    let fake = Rc::new(FakeDeliveries::default());
    let (window, state) = open_bar(cx, with_commands(vec![mercury.clone()], &fake));
    open_tab(cx, &state, mercury.id);
    for (n, refused) in ["file:///etc/passwd", "javascript:alert(1)", "not a url"]
        .into_iter()
        .enumerate()
    {
        fake.queue(Ok(answer_for(&mercury, Some(refused), false)));
        click(cx, window, DELIVER_ID);
        assert_eq!(fake.delivers.borrow().len(), n + 1, "{refused}");
        assert!(
            label_of(cx, window, DELIVERED_LINE_ID).is_some(),
            "the delivery is shown: {refused}"
        );
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            assert!(
                window.try_find(OPEN_COMPARE_ID).is_none(),
                "no button for {refused}"
            );
        })
        .unwrap_or_else(|e| panic!("the window: {e}"));
    }
    assert_eq!(cx.opened_url(), None, "nothing was opened");
}

#[gpui_kit::test]
fn a_second_press_while_a_deliver_runs_sends_nothing(cx: &mut TestAppContext) {
    let mercury = container_agent("Mercury", AgentState::Idle);
    // No answer queued: the first Deliver waits for ever.
    let fake = Rc::new(FakeDeliveries::default());
    let (window, state) = open_bar(cx, with_commands(vec![mercury.clone()], &fake));
    open_tab(cx, &state, mercury.id);
    click(cx, window, DELIVER_ID);
    assert_eq!(
        disabled(cx, window, DELIVER_ID),
        Some(true),
        "disabled while it runs"
    );
    click(cx, window, DELIVER_ID);
    assert_eq!(*fake.delivers.borrow(), [mercury.id], "one Deliver only");
}

#[gpui_kit::test]
fn deliver_without_a_connection_says_so_and_sends_nothing(cx: &mut TestAppContext) {
    let mercury = container_agent("Mercury", AgentState::Idle);
    let (window, state) = open_bar(
        cx,
        ShellOptions {
            model: connected(vec![mercury.clone()], vec![]),
            commands: None,
            connection_info: Some(fake_connection()),
            ..Default::default()
        },
    );
    open_tab(cx, &state, mercury.id);
    click(cx, window, DELIVER_ID);
    assert_eq!(notice(cx, window).as_deref(), Some(NOT_CONNECTED_TEXT));
    assert_eq!(
        label_of(cx, window, DELIVER_ID).as_deref(),
        Some(DELIVER_LABEL),
        "nothing is in flight"
    );
}

#[gpui_kit::test]
fn what_an_agent_delivered_is_forgotten_when_it_closes(cx: &mut TestAppContext) {
    let mercury = container_agent("Mercury", AgentState::Idle);
    let fake = Rc::new(FakeDeliveries::default());
    fake.queue(Ok(answer_for(&mercury, None, false)));
    let (window, state) = open_bar(cx, with_commands(vec![mercury.clone()], &fake));
    open_tab(cx, &state, mercury.id);
    click(cx, window, DELIVER_ID);
    assert!(label_of(cx, window, DELIVERED_LINE_ID).is_some());
    agent_event(
        cx,
        &state,
        EventKind::AgentClosed {
            agent_id: mercury.id,
        },
        2,
    );
    // The same agent comes back (a daemon that restores it): its old answer must be gone.
    agent_event(cx, &state, EventKind::AgentCreated(mercury.clone()), 3);
    open_tab(cx, &state, mercury.id);
    assert_eq!(
        label_of(cx, window, DELIVERED_LINE_ID),
        None,
        "the closed agent's answer is gone"
    );
}

#[gpui_kit::test]
fn a_press_just_after_the_agent_starts_a_turn_sends_nothing(cx: &mut TestAppContext) {
    // The harness draws a frame before it delivers a press, so this pins what a person sees (the
    // button disabled at once); the check `deliver` makes again at the click covers the window
    // between a change and the next frame, which no test can reach.
    let mercury = container_agent("Mercury", AgentState::Idle);
    let fake = Rc::new(FakeDeliveries::default());
    let (window, state) = open_bar(cx, with_commands(vec![mercury.clone()], &fake));
    open_tab(cx, &state, mercury.id);
    assert_ne!(
        disabled(cx, window, DELIVER_ID),
        Some(true),
        "it can be pressed"
    );
    let working = Agent {
        state: AgentState::Working,
        ..mercury.clone()
    };
    let at = "2026-11-24T10:00:00Z"
        .parse()
        .unwrap_or_else(|e| panic!("a time: {e}"));
    cx.update_window(window.into(), |_, window, cx| {
        state.update(cx, |state, cx| {
            let kind = EventKind::AgentUpdated(working);
            state.dispatch(Action::Event(Event { seq: 2, at, kind }), cx)
        });
        window.click(DELIVER_ID, cx);
    })
    .unwrap_or_else(|e| panic!("the window: {e}"));
    cx.run_until_parked();
    assert!(
        fake.delivers.borrow().is_empty(),
        "a Deliver is not sent for an agent at work"
    );
}

const ALPHA: &str = "git.example.com/octo/alpha";

/// `agent` with a stored delivery of commit `1a2b3c4d…` on `agent/mercury-1a2b3c4d`.
fn delivered(agent: &Agent) -> Agent {
    let at = "2026-11-24T09:30:00Z"
        .parse()
        .unwrap_or_else(|e| panic!("a time: {e}"));
    Agent {
        delivery: Some(Delivery {
            commit: "1a2b3c4d".repeat(5),
            branch: "agent/mercury-1a2b3c4d".into(),
            remote: "https://git.example.com/octo/alpha".into(),
            at,
        }),
        ..agent.clone()
    }
}

/// Host commands whose connect read finds each of `agents`' repositories ready on Host Plug.
fn hosts_ready_for(agents: &[&Agent]) -> Rc<FakeHosts> {
    let hosts = Rc::new(FakeHosts::default());
    hosts.answer_hosts(Ok(agents
        .iter()
        .map(|a| ready_host(a.repo_id, ALPHA))
        .collect()));
    hosts
}

/// `with_commands`, with `hosts` as the host commands.
fn with_hosts(
    agents: Vec<Agent>,
    fake: &Rc<FakeDeliveries>,
    hosts: &Rc<FakeHosts>,
) -> ShellOptions {
    ShellOptions {
        host_commands: Some(hosts.clone()),
        ..with_commands(agents, fake)
    }
}

/// How many drafts were asked for.
fn drafts(hosts: &FakeHosts) -> usize {
    hosts
        .sent()
        .iter()
        .filter(|call| matches!(call, HostCall::Draft(_)))
        .count()
}

fn dispatch(cx: &mut TestAppContext, state: &Entity<ShellState>, action: Action) {
    state.update(cx, |state, cx| state.dispatch(action, cx));
    cx.run_until_parked();
}

#[gpui_kit::test]
fn a_worktree_agent_offered_a_pull_request_has_the_bar_with_its_button_only(
    cx: &mut TestAppContext,
) {
    let venus = agent("Venus");
    let fake = Rc::new(FakeDeliveries::default());
    let (window, state) = open_bar(
        cx,
        with_hosts(vec![venus.clone()], &fake, &hosts_ready_for(&[&venus])),
    );
    open_tab(cx, &state, venus.id);
    assert_eq!(
        label_of(cx, window, OPEN_PULL_REQUEST_ID).as_deref(),
        Some(OPEN_PULL_REQUEST_LABEL)
    );
    assert_ne!(disabled(cx, window, OPEN_PULL_REQUEST_ID), Some(true));
    assert_eq!(
        label_of(cx, window, DELIVER_ID),
        None,
        "Deliver changes is a container agent's"
    );
    assert_eq!(
        label_of(cx, window, agent_bar_mark_id(AgentMark::Container)),
        None
    );
    dispatch(cx, &state, Action::RepoHostsUnknown);
    assert!(
        !drawn(cx, window, AGENT_BAR_ID),
        "no host known, no offer, no bar"
    );
}

#[gpui_kit::test]
fn a_container_agent_is_offered_one_once_delivered(cx: &mut TestAppContext) {
    let mercury = container_agent("Mercury", AgentState::Idle);
    let fake = Rc::new(FakeDeliveries::default());
    let (window, state) = open_bar(
        cx,
        with_hosts(vec![mercury.clone()], &fake, &hosts_ready_for(&[&mercury])),
    );
    open_tab(cx, &state, mercury.id);
    assert_eq!(
        label_of(cx, window, DELIVER_ID).as_deref(),
        Some(DELIVER_LABEL)
    );
    assert!(
        !drawn(cx, window, OPEN_PULL_REQUEST_ID),
        "not delivered yet"
    );
    agent_event(cx, &state, EventKind::AgentUpdated(delivered(&mercury)), 2);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        let (button, deliver) = (
            window.find(OPEN_PULL_REQUEST_ID).bounds(),
            window.find(DELIVER_ID).bounds(),
        );
        assert!(
            button.right() <= deliver.left(),
            "{button:?} is left of {deliver:?}"
        );
    })
    .unwrap_or_else(|e| panic!("the window: {e}"));
    // No answer is queued: the delivery stays in flight and holds the pull request back.
    click(cx, window, DELIVER_ID);
    assert_eq!(disabled(cx, window, OPEN_PULL_REQUEST_ID), Some(true));
}

#[gpui_kit::test]
fn the_press_reads_the_draft_and_opens_the_form(cx: &mut TestAppContext) {
    let venus = agent("Venus");
    let (fake, hosts) = (
        Rc::new(FakeDeliveries::default()),
        hosts_ready_for(&[&venus]),
    );
    let draft = pull_request_draft(venus.id, true, None);
    hosts.answer_draft(Ok(draft.clone()));
    let (window, state) = open_bar(cx, with_hosts(vec![venus.clone()], &fake, &hosts));
    open_tab(cx, &state, venus.id);
    click(cx, window, OPEN_PULL_REQUEST_ID);
    assert_eq!(hosts.sent().last(), Some(&HostCall::Draft(venus.id)));
    assert!(drawn(cx, window, PULL_REQUEST_FORM_ID));
    assert_eq!(
        common::steps::label_of(cx, window, PULL_REQUEST_FIRST_LINE_ID),
        Some(form_first_line(&draft))
    );
}

#[gpui_kit::test]
fn a_delivered_container_agent_s_form_says_it_opens_from_what_was_last_delivered(
    cx: &mut TestAppContext,
) {
    let mercury = delivered(&container_agent("Mercury", AgentState::Idle));
    let (fake, hosts) = (
        Rc::new(FakeDeliveries::default()),
        hosts_ready_for(&[&mercury]),
    );
    let draft = pull_request_draft(mercury.id, true, None);
    hosts.answer_draft(Ok(draft.clone()));
    let (window, state) = open_bar(cx, with_hosts(vec![mercury.clone()], &fake, &hosts));
    open_tab(cx, &state, mercury.id);
    click(cx, window, OPEN_PULL_REQUEST_ID);
    assert_eq!(
        common::steps::label_of(cx, window, PULL_REQUEST_FIRST_LINE_ID),
        Some(format!(
            "{} It opens from what was last delivered, 1a2b3c4, not from commits made since.",
            form_first_line(&draft)
        ))
    );
}

#[gpui_kit::test]
fn a_refused_draft_is_a_notification_on_one_line(cx: &mut TestAppContext) {
    let venus = agent("Venus");
    let (fake, hosts) = (
        Rc::new(FakeDeliveries::default()),
        hosts_ready_for(&[&venus]),
    );
    hosts.answer_draft(Err(FakeHosts::api_error(
        409,
        "host_signed_out",
        "Host Plug is not signed in on this runtime: No login\non this computer.",
    )));
    let (window, state) = open_bar(cx, with_hosts(vec![venus.clone()], &fake, &hosts));
    open_tab(cx, &state, venus.id);
    click(cx, window, OPEN_PULL_REQUEST_ID);
    let said = "Host Plug is not signed in on this runtime: No login on this computer.";
    assert_eq!(notice(cx, window).as_deref(), Some(said));
    assert_eq!(
        status(cx, &state),
        Some((StatusKind::Error, format!("{PULL_REQUEST_FAILED}: {said}")))
    );
    assert!(!drawn(cx, window, PULL_REQUEST_FORM_ID));
    assert!(drawn(cx, window, OPEN_PULL_REQUEST_ID));
    assert_ne!(
        disabled(cx, window, OPEN_PULL_REQUEST_ID),
        Some(true),
        "free again"
    );
}

#[gpui_kit::test]
fn a_deliver_refused_with_a_row_s_words_shows_them_on_one_line(cx: &mut TestAppContext) {
    let mercury = container_agent("Mercury", AgentState::Idle);
    let fake = Rc::new(FakeDeliveries::default());
    fake.queue(Err(FakeHosts::api_error(
        409,
        "delivery_credential_missing",
        "Delivering needs a token for example.invalid. Sign in to Host Plug on this runtime, or add [container_git] with a token to secrets.toml. Host Plug's sign-in on this runtime: No login\non this computer.",
    )));
    let (window, state) = open_bar(cx, with_commands(vec![mercury.clone()], &fake));
    open_tab(cx, &state, mercury.id);
    click(cx, window, DELIVER_ID);
    assert_eq!(
        notice(cx, window).as_deref(),
        Some("Delivering needs a token for example.invalid. Sign in to Host Plug on this runtime, or add [container_git] with a token to secrets.toml. Host Plug's sign-in on this runtime: No login on this computer.")
    );
}

#[gpui_kit::test]
fn a_draft_is_read_once_at_a_time_and_given_up_when_the_daemon_is_silent(cx: &mut TestAppContext) {
    let venus = agent("Venus");
    // No draft is queued: each read is held.
    let (fake, hosts) = (
        Rc::new(FakeDeliveries::default()),
        hosts_ready_for(&[&venus]),
    );
    let (window, state) = open_bar(
        cx,
        ShellOptions {
            command_timeout: Some(Duration::from_secs(5)),
            ..with_hosts(vec![venus.clone()], &fake, &hosts)
        },
    );
    open_tab(cx, &state, venus.id);
    click(cx, window, OPEN_PULL_REQUEST_ID);
    click(cx, window, OPEN_PULL_REQUEST_ID);
    assert_eq!(drafts(&hosts), 1, "one read at a time");
    assert_eq!(disabled(cx, window, OPEN_PULL_REQUEST_ID), Some(true));
    cx.executor().advance_clock(Duration::from_secs(6));
    cx.run_until_parked();
    assert_eq!(notice(cx, window).as_deref(), Some(DAEMON_SILENT_TEXT));
    assert!(drawn(cx, window, OPEN_PULL_REQUEST_ID));
    assert_ne!(
        disabled(cx, window, OPEN_PULL_REQUEST_ID),
        Some(true),
        "free after the command timeout"
    );
    click(cx, window, OPEN_PULL_REQUEST_ID);
    assert_eq!(drafts(&hosts), 2);
    dispatch(
        cx,
        &state,
        Action::ConnectionChanged(Connection::Reconnecting),
    );
    // The hosts are kept across a dropped connection, so the bar and its button stay.
    assert!(drawn(cx, window, OPEN_PULL_REQUEST_ID));
    assert_ne!(
        disabled(cx, window, OPEN_PULL_REQUEST_ID),
        Some(true),
        "a dropped connection gives the read up"
    );
}

#[gpui_kit::test]
fn a_draft_being_read_holds_deliver_changes_until_it_ends(cx: &mut TestAppContext) {
    let mercury = delivered(&container_agent("Mercury", AgentState::Idle));
    // No draft is queued: the read is held until the command timeout.
    let (fake, hosts) = (
        Rc::new(FakeDeliveries::default()),
        hosts_ready_for(&[&mercury]),
    );
    let (window, state) = open_bar(
        cx,
        ShellOptions {
            command_timeout: Some(Duration::from_secs(5)),
            ..with_hosts(vec![mercury.clone()], &fake, &hosts)
        },
    );
    open_tab(cx, &state, mercury.id);
    click(cx, window, OPEN_PULL_REQUEST_ID);
    assert!(drawn(cx, window, DELIVER_ID));
    assert_eq!(
        disabled(cx, window, DELIVER_ID),
        Some(true),
        "no push while the form may name the delivery"
    );
    cx.executor().advance_clock(Duration::from_secs(6));
    cx.run_until_parked();
    assert!(drawn(cx, window, DELIVER_ID));
    assert_ne!(
        disabled(cx, window, DELIVER_ID),
        Some(true),
        "a draft that never answers never blocks delivering"
    );
    click(cx, window, DELIVER_ID);
    assert_eq!(*fake.delivers.borrow(), [mercury.id]);
}

#[gpui_kit::test]
fn the_hold_on_deliver_changes_ends_when_the_draft_is_answered_refused_or_dropped(
    cx: &mut TestAppContext,
) {
    let mercury = delivered(&container_agent("Mercury", AgentState::Idle));
    // Each read is held until the test ends it; the command timeout is never reached.
    let (fake, hosts) = (
        Rc::new(FakeDeliveries::default()),
        hosts_ready_for(&[&mercury]),
    );
    let (window, state) = open_bar(cx, with_hosts(vec![mercury.clone()], &fake, &hosts));
    open_tab(cx, &state, mercury.id);
    // Answered: the form opens and the hold is over.
    click(cx, window, OPEN_PULL_REQUEST_ID);
    assert_eq!(disabled(cx, window, DELIVER_ID), Some(true), "held");
    hosts.release_draft(Ok(pull_request_draft(mercury.id, true, None)));
    cx.run_until_parked();
    assert_ne!(disabled(cx, window, DELIVER_ID), Some(true), "answered");
    click(cx, window, PULL_REQUEST_CANCEL_ID);
    // Refused: a notification, and the hold is over.
    click(cx, window, OPEN_PULL_REQUEST_ID);
    assert_eq!(disabled(cx, window, DELIVER_ID), Some(true), "held again");
    hosts.release_draft(Err(FakeHosts::api_error(
        409,
        "host_signed_out",
        "Host Plug is not signed in on this runtime.",
    )));
    cx.run_until_parked();
    assert_ne!(disabled(cx, window, DELIVER_ID), Some(true), "refused");
    // Dropped: the connection gives the read up, and the hold is over.
    click(cx, window, OPEN_PULL_REQUEST_ID);
    assert_eq!(
        disabled(cx, window, DELIVER_ID),
        Some(true),
        "held a third time"
    );
    dispatch(
        cx,
        &state,
        Action::ConnectionChanged(Connection::Reconnecting),
    );
    assert_ne!(disabled(cx, window, DELIVER_ID), Some(true), "dropped");
}

#[gpui_kit::test]
fn a_late_draft_opens_its_form_only_while_its_agent_is_open(cx: &mut TestAppContext) {
    let (venus, mars) = (agent("Venus"), agent("Mars"));
    let (fake, hosts) = (
        Rc::new(FakeDeliveries::default()),
        hosts_ready_for(&[&venus, &mars]),
    );
    let (window, state) = open_bar(
        cx,
        with_hosts(vec![venus.clone(), mars.clone()], &fake, &hosts),
    );
    open_tab(cx, &state, venus.id);
    click(cx, window, OPEN_PULL_REQUEST_ID);
    open_tab(cx, &state, mars.id);
    hosts.release_draft(Ok(pull_request_draft(venus.id, true, None)));
    cx.run_until_parked();
    assert!(
        drawn(cx, window, PULL_REQUEST_FORM_ID),
        "the form opens for the agent pressed, whatever tab shows"
    );
    click(cx, window, PULL_REQUEST_CANCEL_ID);
    click(cx, window, OPEN_PULL_REQUEST_ID);
    agent_event(cx, &state, EventKind::AgentClosed { agent_id: mars.id }, 2);
    hosts.release_draft(Ok(pull_request_draft(mars.id, true, None)));
    cx.run_until_parked();
    assert!(
        !drawn(cx, window, PULL_REQUEST_FORM_ID),
        "its agent closed: no form"
    );
}

#[gpui_kit::test]
fn an_agent_whose_intent_is_not_loaded_yet_gets_no_bar_until_it_is(cx: &mut TestAppContext) {
    let parser = intent(
        "parser-reads-an-empty-file",
        IntentState::Sent,
        Phase::Review,
    );
    let venus = Agent {
        intent_id: Some(parser.id),
        ..agent("Venus")
    };
    let fake = Rc::new(FakeDeliveries::default());
    let (window, state) = open_bar(
        cx,
        with_hosts(vec![venus.clone()], &fake, &hosts_ready_for(&[&venus])),
    );
    open_tab(cx, &state, venus.id);
    assert!(
        !drawn(cx, window, AGENT_BAR_ID),
        "its intent may be an idea's"
    );
    dispatch(cx, &state, Action::IntentsLoaded(vec![parser]));
    assert_eq!(
        label_of(cx, window, OPEN_PULL_REQUEST_ID).as_deref(),
        Some(OPEN_PULL_REQUEST_LABEL)
    );
}

#[gpui_kit::test]
fn the_page_moves_under_a_worktree_agent_s_bar_as_its_offer_comes_and_goes(
    cx: &mut TestAppContext,
) {
    let venus = agent("Venus");
    // The connect read is held: no host is known yet.
    let (fake, hosts) = (
        Rc::new(FakeDeliveries::default()),
        Rc::new(FakeHosts::default()),
    );
    let (window, state) = open_bar(cx, with_hosts(vec![venus.clone()], &fake, &hosts));
    open_tab(cx, &state, venus.id);
    let without = center_top(cx, window, &state);
    hosts.release_hosts(Ok(vec![ready_host(venus.repo_id, ALPHA)]));
    cx.run_until_parked();
    let with_bar = center_top(cx, window, &state);
    assert!(
        with_bar > without,
        "the page starts under the bar: {with_bar} against {without}"
    );
    dispatch(cx, &state, Action::RepoHostsUnknown);
    assert!(
        (center_top(cx, window, &state) - without).abs() < 0.5,
        "the page takes its room back"
    );
}
