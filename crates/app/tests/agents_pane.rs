//! Headless checks of the agents pane (the left pane's content) in both of
//! its modes, through gpui-kit's `test-support`. Agent commands go to a fake,
//! so no daemon runs.
//!
//! Kit names are imported one by one: with `test-support` on, a glob import
//! would bring in GPUI's `test` attribute and shadow the built-in `#[test]`.

mod common;

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::rc::Rc;
use std::time::Duration;

use chrono::{DateTime, Utc};
use common::intents::{intent, model_with};
use common::programs::programs_status;
use common::ui::{
    agent, dark_native, fake_connection, open_shell, open_shell_options, painted_at, quad_at,
    theme_state, todays_surface, token_background,
};
use futures::channel::oneshot;
use futures::future::LocalBoxFuture;
use futures::FutureExt as _;
use gpui_kit::base::{test_support, Root};
use gpui_kit::component::dock::DockPlacement;
use gpui_kit::component::WindowExt as _;
use gpui_kit::test::{TestEventExt as _, TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{
    point, px, AppContext as _, Background, Bounds, ElementId, Entity, MouseButton, Pixels, Quad,
    Role, ScrollDelta, TestAppContext, WindowHandle,
};
use smithagents_app::app_state::{AppState, AppStateStore};
use smithagents_app::layout_store::COMPACT_LEFT_PANE_WIDTH;
use smithagents_app::link::{AgentCommands, LinkError};
use smithagents_app::model::{Action, Connection, ShellModel};
use smithagents_app::shell::{ShellOptions, LEFT_PANE_ID};
use smithagents_app::shell_state::ShellState;
use smithagents_app::theme_adapter::{agent_accent, srgb_to_hsla, Region};
use smithagents_app::view_models::{
    AgentMark, LeftPaneMode, StatusKind, CLOSE_CONTAINER_TEXT, CONTAINER_COMMAND_TIMEOUT,
    DAEMON_SILENT_TEXT, NEED_REPO_TEXT, NOT_CONNECTED_TEXT,
};
use smithagents_app::views::agents::{
    agent_mark_id, agent_marker_id, agent_row_id, repo_choice_id, ACCENT_BAR_ID, AGENTS_EMPTY_ID,
    AGENT_CARD_ID, AGENT_LIST_ID, CANCEL_CLOSE_ID, CANCEL_DISCARD_ID, CLOSE_AGENT_LABEL,
    CLOSE_DESCRIPTION_ID, CLOSE_TITLE_ID, CONFIRM_CLOSE_ID, CONFIRM_DISCARD_ID,
    DISCARD_DESCRIPTION_ID, DISCARD_TITLE_ID, LEFT_PANE_CONTENT_ID, NEW_AGENT_ID, NOTICE_ID,
    NO_AGENTS_TEXT, ROW_DETAIL_ID, STATUS_DOT_ID, SWATCH_ID,
};
use smithagents_app::views::rail::RailEntry;
use smithagents_app::views::tabs::TOGGLE_AGENTS_ID;
use smithagents_app::workspace_vm::THIS_COMPUTER;
use smithagents_app::workspaces::{Place, Runtime, Workspace, WorkspaceId};
use smithagents_client::ClientError;
use smithagents_core::agent::{
    AddSourceControl, Agent, AgentState, DeliverAnswer, Isolation, Repo, SourceControl,
};
use smithagents_core::event::{Event, EventKind};
use smithagents_core::ids::{AgentId, RepoId};
use smithagents_core::intent::{AgentDefaults, Intent, IntentState, IsolationSettings, Phase};
use smithagents_core::palette::AgentColor;
use smithagents_core::program::{EngineState, ProgramsStatus};
use smithagents_theme::regions::Part;
use smithagents_theme::state::{AppearanceSettings, ThemeChoice};
use smithagents_theme::tokens::{Appearance, ThemeSet};

/// Agent commands that record each call. A create answers with the next
/// queued result, or waits until the test answers it with
/// [`FakeCommands::answer_create`] (or forever); a close answers with the next
/// queued result, else `Ok`, unless `hold_closes` keeps it waiting forever.
#[derive(Default)]
struct FakeCommands {
    creates: RefCell<Vec<RepoId>>,
    /// The isolation each create sent, beside `creates`.
    isolations: RefCell<Vec<Option<Isolation>>>,
    closes: RefCell<Vec<AgentId>>,
    discards: RefCell<Vec<AgentId>>,
    delivers: RefCell<Vec<AgentId>>,
    create_results: RefCell<VecDeque<Result<Agent, LinkError>>>,
    close_results: RefCell<VecDeque<Result<(), LinkError>>>,
    discard_results: RefCell<VecDeque<Result<(), LinkError>>>,
    deliver_results: RefCell<VecDeque<Result<DeliverAnswer, LinkError>>>,
    hold_closes: Cell<bool>,
    pending: RefCell<Vec<oneshot::Sender<Result<Agent, LinkError>>>>,
}

impl FakeCommands {
    fn answer_create(&self, result: Result<Agent, LinkError>) {
        let sender = self.pending.borrow_mut().remove(0);
        let _ = sender.send(result);
    }
}

impl AgentCommands for FakeCommands {
    fn create_agent(
        &self,
        repo_id: RepoId,
        isolation: Option<Isolation>,
    ) -> LocalBoxFuture<'static, Result<Agent, LinkError>> {
        self.creates.borrow_mut().push(repo_id);
        self.isolations.borrow_mut().push(isolation);
        if let Some(result) = self.create_results.borrow_mut().pop_front() {
            return async move { result }.boxed_local();
        }
        let (tx, rx) = oneshot::channel();
        self.pending.borrow_mut().push(tx);
        async move { rx.await.unwrap_or(Err(LinkError::Stopped)) }.boxed_local()
    }

    fn close_agent(&self, id: AgentId) -> LocalBoxFuture<'static, Result<(), LinkError>> {
        self.closes.borrow_mut().push(id);
        if self.hold_closes.get() {
            return futures::future::pending().boxed_local();
        }
        let result = self
            .close_results
            .borrow_mut()
            .pop_front()
            .unwrap_or(Ok(()));
        async move { result }.boxed_local()
    }

    fn close_agent_discarding(
        &self,
        id: AgentId,
    ) -> LocalBoxFuture<'static, Result<(), LinkError>> {
        self.discards.borrow_mut().push(id);
        let result = self
            .discard_results
            .borrow_mut()
            .pop_front()
            .unwrap_or(Ok(()));
        async move { result }.boxed_local()
    }

    fn deliver_agent(
        &self,
        id: AgentId,
    ) -> LocalBoxFuture<'static, Result<DeliverAnswer, LinkError>> {
        self.delivers.borrow_mut().push(id);
        match self.deliver_results.borrow_mut().pop_front() {
            Some(result) => async move { result }.boxed_local(),
            None => futures::future::pending().boxed_local(),
        }
    }

    /// The agents pane never adds a repository.
    fn add_repo(
        &self,
        path: &std::path::Path,
        _: AddSourceControl,
    ) -> LocalBoxFuture<'static, Result<Repo, LinkError>> {
        panic!("the agents pane added a repository: {}", path.display())
    }

    /// Nor does it switch one's source control.
    fn set_source_control(
        &self,
        id: RepoId,
        _: bool,
    ) -> LocalBoxFuture<'static, Result<Repo, LinkError>> {
        panic!("the agents pane switched the source control of {id}")
    }
}

/// An agent created `minutes` after the fixture start, with `hue` and `state`.
fn agent_with(name: &str, minutes: i64, hue: f32, state: AgentState) -> Agent {
    Agent {
        created_at: agent(name).created_at + chrono::Duration::minutes(minutes),
        color: AgentColor {
            l: 0.5,
            c: 0.2,
            h: hue,
        },
        state,
        ..agent(name)
    }
}

fn repo(path: &str, minutes: i64) -> Repo {
    let at: DateTime<Utc> = "2026-11-20T09:00:00Z".parse().unwrap();
    Repo {
        id: RepoId::new(),
        path: path.into(),
        source_control: Some(SourceControl::Git {
            default_branch: "main".into(),
        }),
        created_at: at + chrono::Duration::minutes(minutes),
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

/// Opens the shell on `model` with `fake` for its agent commands and a
/// connection seam answering a daemon port and token, so tabs open.
fn open_with_commands(
    cx: &mut TestAppContext,
    model: ShellModel,
    fake: &Rc<FakeCommands>,
    app_state: Option<AppStateStore>,
) -> (WindowHandle<Root>, Entity<ShellState>) {
    open_pane(
        cx,
        ShellOptions {
            model,
            commands: Some(fake.clone()),
            app_state,
            connection_info: Some(fake_connection()),
            ..Default::default()
        },
    )
}

/// Opens the shell from `options` in a 1200x800 window and draws a frame.
fn open_pane(
    cx: &mut TestAppContext,
    options: ShellOptions,
) -> (WindowHandle<Root>, Entity<ShellState>) {
    let (window, shell) = open_shell_options(cx, options, (1200., 800.));
    let state = shell.read_with(cx, |shell, _| shell.state().clone());
    cx.update_window(window.into(), |_, window, cx| window.render_frame(cx))
        .unwrap();
    (window, state)
}

fn selected(cx: &mut TestAppContext, state: &Entity<ShellState>) -> Option<AgentId> {
    state.read_with(cx, |state, _| state.model().selected())
}

/// The text painted in the last frame inside the element `id`.
fn texts_within(window: &gpui_kit::Window, id: &ElementId) -> Vec<(String, Bounds<Pixels>)> {
    test_support::texts(window)
        .into_iter()
        .filter(|text| text.path().contains(id))
        .map(|text| (text.text().to_owned(), text.bounds()))
        .collect()
}

/// Sends the daemon's "agent created" event for `agent`.
fn agent_created(cx: &mut TestAppContext, state: &Entity<ShellState>, agent: &Agent, seq: u64) {
    state.update(cx, |state, cx| {
        state.dispatch(
            Action::Event(Event {
                seq,
                at: agent.created_at,
                kind: EventKind::AgentCreated(agent.clone()),
            }),
            cx,
        )
    });
}

/// What the status bar shows as the transient message (the connection is up
/// in these tests).
fn status(cx: &mut TestAppContext, state: &Entity<ShellState>) -> Option<(StatusKind, String)> {
    state.read_with(cx, |state, _| {
        state.status_message().map(|m| (m.kind, m.text))
    })
}

fn clear_status(cx: &mut TestAppContext, state: &Entity<ShellState>) {
    state.update(cx, |state, cx| state.clear_status(cx));
}

/// The pane's notification text, if one is showing.
fn notice(cx: &mut TestAppContext, window: WindowHandle<Root>) -> Option<String> {
    let mut text = None;
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        text = window
            .try_find(NOTICE_ID)
            .and_then(|notice| notice.value().map(str::to_owned));
    })
    .unwrap();
    text
}

#[gpui_kit::test]
fn the_expanded_pane_shows_a_row_per_agent_with_its_name(cx: &mut TestAppContext) {
    let mercury = agent_with("Mercury", 0, 200.0, AgentState::Idle);
    let venus = agent_with("Venus", 1, 260.0, AgentState::Working);
    let fake = Rc::new(FakeCommands::default());
    let (window, _) = open_with_commands(
        cx,
        connected(vec![venus.clone(), mercury.clone()], vec![]),
        &fake,
        None,
    );
    cx.update_window(window.into(), |_, window, _| {
        assert!(window.try_find(AGENTS_EMPTY_ID).is_none());
        let rows = window.find_all_by_role(Role::ListBoxOption);
        let labels: Vec<_> = rows.iter().map(|row| row.label().unwrap()).collect();
        assert_eq!(labels, ["Mercury, idle", "Venus, working"], "oldest first");
        for (agent, state) in [(&mercury, "idle"), (&venus, "working")] {
            let id = agent_row_id(agent.id);
            let row = window.find(id.clone());
            assert!(row.visible());
            assert_eq!(row.selected(), Some(false));
            let texts = texts_within(window, &id);
            let shown: Vec<&str> = texts.iter().map(|(text, _)| text.as_str()).collect();
            assert_eq!(shown, [agent.name.as_str(), state], "name and state words");
            for (text, bounds) in &texts {
                assert!(
                    row.bounds().contains(&bounds.origin),
                    "{text} is drawn in its row"
                );
            }
        }
    })
    .unwrap();
}

#[gpui_kit::test]
fn an_empty_pane_says_no_agents_yet(cx: &mut TestAppContext) {
    let fake = Rc::new(FakeCommands::default());
    let (window, _) = open_with_commands(cx, connected(vec![], vec![]), &fake, None);
    cx.update_window(window.into(), |_, window, _| {
        let hint = window.find(AGENTS_EMPTY_ID);
        assert!(hint.visible());
        assert_eq!(hint.role(), Some(Role::Label));
        assert_eq!(hint.value(), Some(NO_AGENTS_TEXT));
        assert!(window.find_all_by_role(Role::ListBoxOption).is_empty());
    })
    .unwrap();
}

/// The text painted in the last frame on the second line of the row `row`.
fn second_line(window: &gpui_kit::Window, row: &ElementId) -> Vec<String> {
    let detail = ElementId::from(ROW_DETAIL_ID);
    test_support::texts(window)
        .into_iter()
        .filter(|text| text.path().contains(row) && text.path().contains(&detail))
        .map(|text| text.text().to_owned())
        .collect()
}

/// `agent` started for `intent`.
fn working_on(agent: Agent, intent: &Intent) -> Agent {
    Agent {
        intent_id: Some(intent.id),
        ..agent
    }
}

#[gpui_kit::test]
fn the_status_dot_sits_left_of_the_name(cx: &mut TestAppContext) {
    let zoom = intent("fix-zoom", IntentState::Sent, Phase::Review);
    let mercury = working_on(agent_with("Mercury", 0, 200.0, AgentState::Working), &zoom);
    let fake = Rc::new(FakeCommands::default());
    let model = model_with(vec![zoom], vec![mercury.clone()], vec![]);
    let (window, _) = open_with_commands(cx, model, &fake, None);
    cx.update_window(window.into(), |_, window, _| {
        let row = agent_row_id(mercury.id);
        let dot = window.within(row.clone()).find(STATUS_DOT_ID).bounds();
        let texts = texts_within(window, &row);
        let (name, line) = &texts[0];
        assert_eq!(name, "Mercury");
        assert!(
            dot.right() <= line.left(),
            "the dot {dot:?} ends left of the name {line:?}"
        );
        let middle = dot.center().y;
        assert!(
            line.top() <= middle && middle <= line.bottom(),
            "the dot's centre {middle:?} lies within the name's line {line:?}"
        );
    })
    .unwrap_or_else(|e| panic!("the window: {e}"));
}

#[gpui_kit::test]
fn the_second_line_shows_the_intent_title_under_the_name(cx: &mut TestAppContext) {
    let zoom = intent("fix-zoom", IntentState::Sent, Phase::Review);
    let mercury = working_on(agent_with("Mercury", 0, 200.0, AgentState::Working), &zoom);
    let fake = Rc::new(FakeCommands::default());
    let model = model_with(vec![zoom], vec![mercury.clone()], vec![]);
    let (window, _) = open_with_commands(cx, model, &fake, None);
    cx.update_window(window.into(), |_, window, _| {
        let row = agent_row_id(mercury.id);
        let texts = texts_within(window, &row);
        let shown: Vec<&str> = texts.iter().map(|(text, _)| text.as_str()).collect();
        assert_eq!(shown, ["Mercury", "Fix zoom"], "the name, then the title");
        let name = texts[0].1;
        let detail = window.within(row).find(ROW_DETAIL_ID).bounds();
        assert!(
            detail.left() >= name.left(),
            "the second line {detail:?} starts under the name {name:?}, not under the dot"
        );
        assert!(
            detail.top() >= name.bottom(),
            "the second line {detail:?} is below the name {name:?}"
        );
    })
    .unwrap_or_else(|e| panic!("the window: {e}"));
}

#[gpui_kit::test]
fn without_an_intent_the_second_line_shows_the_state_words(cx: &mut TestAppContext) {
    // The intents are loaded; Mars was started for none of them.
    let zoom = intent("fix-zoom", IntentState::Sent, Phase::Review);
    let mars = agent_with("Mars", 0, 260.0, AgentState::Idle);
    let fake = Rc::new(FakeCommands::default());
    let model = model_with(vec![zoom], vec![mars.clone()], vec![]);
    let (window, _) = open_with_commands(cx, model, &fake, None);
    cx.update_window(window.into(), |_, window, _| {
        let row = agent_row_id(mars.id);
        let shown: Vec<String> = texts_within(window, &row)
            .into_iter()
            .map(|(text, _)| text)
            .collect();
        assert_eq!(shown, ["Mars", "idle"]);
        assert_eq!(second_line(window, &row), ["idle"], "on the second line");
    })
    .unwrap_or_else(|e| panic!("the window: {e}"));
}

#[gpui_kit::test]
fn the_title_appears_when_the_intents_arrive_and_follows_an_edit(cx: &mut TestAppContext) {
    let zoom = intent("fix-zoom", IntentState::Sent, Phase::Review);
    let mercury = working_on(agent_with("Mercury", 0, 200.0, AgentState::Working), &zoom);
    let fake = Rc::new(FakeCommands::default());
    // The agents arrive before the intents.
    let (window, state) =
        open_with_commands(cx, connected(vec![mercury.clone()], vec![]), &fake, None);
    let row = agent_row_id(mercury.id);
    let after_a_frame = |cx: &mut TestAppContext| {
        let mut shown = Vec::new();
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            shown = texts_within(window, &row)
                .into_iter()
                .map(|(text, _)| text)
                .collect();
        })
        .unwrap_or_else(|e| panic!("the window: {e}"));
        shown
    };
    assert_eq!(
        after_a_frame(cx),
        ["Mercury", "working"],
        "before the intents"
    );

    state.update(cx, |state, cx| {
        state.dispatch(Action::IntentsLoaded(vec![zoom.clone()]), cx)
    });
    assert_eq!(
        after_a_frame(cx),
        ["Mercury", "Fix zoom"],
        "once they arrive"
    );

    // Edited in the Intents pane: the daemon sends the intent again.
    let mut edited = zoom.clone();
    edited.content.title = "Fix zoom again".into();
    edited.updated_at += chrono::Duration::minutes(1);
    state.update(cx, |state, cx| {
        state.dispatch(Action::IntentUpserted(edited), cx)
    });
    assert_eq!(
        after_a_frame(cx),
        ["Mercury", "Fix zoom again"],
        "after the edit"
    );

    // The intents are read again without it: the state's words come back.
    state.update(cx, |state, cx| {
        state.dispatch(Action::IntentsLoaded(vec![]), cx)
    });
    assert_eq!(
        after_a_frame(cx),
        ["Mercury", "working"],
        "once the intent is gone"
    );
}

#[gpui_kit::test]
fn a_click_opens_a_row_s_tab_and_a_click_on_another_makes_its_tab_active(cx: &mut TestAppContext) {
    let mercury = agent_with("Mercury", 0, 200.0, AgentState::Idle);
    let venus = agent_with("Venus", 1, 260.0, AgentState::Idle);
    let fake = Rc::new(FakeCommands::default());
    let (window, state) = open_with_commands(
        cx,
        connected(vec![mercury.clone(), venus.clone()], vec![]),
        &fake,
        None,
    );

    cx.update_window(window.into(), |_, window, cx| {
        window.click(agent_row_id(venus.id), cx)
    })
    .unwrap();
    assert_eq!(selected(cx, &state), Some(venus.id));
    state.read_with(cx, |state, _| {
        assert_eq!(state.model().tabs(), [venus.id]);
        assert_eq!(state.model().active_tab(), Some(venus.id));
    });
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(window.find(agent_row_id(venus.id)).selected(), Some(true));
        assert_eq!(
            window.find(agent_row_id(mercury.id)).selected(),
            Some(false)
        );
        window.click(agent_row_id(mercury.id), cx);
    })
    .unwrap();
    state.read_with(cx, |state, _| {
        assert_eq!(state.model().selected(), Some(mercury.id));
        assert_eq!(state.model().tabs(), [venus.id, mercury.id]);
        assert_eq!(state.model().active_tab(), Some(mercury.id));
    });
    cx.update_window(window.into(), |_, window, cx| {
        window.click(agent_row_id(venus.id), cx)
    })
    .unwrap();
    state.read_with(cx, |state, _| {
        assert_eq!(state.model().selected(), Some(venus.id));
        assert_eq!(state.model().tabs(), [venus.id, mercury.id]);
        assert_eq!(state.model().active_tab(), Some(venus.id));
    });
    cx.update_window(window.into(), |_, window, cx| {
        window.double_click(agent_row_id(mercury.id), cx)
    })
    .unwrap();
    state.read_with(cx, |state, _| {
        assert_eq!(state.model().selected(), Some(mercury.id));
        assert_eq!(state.model().tabs(), [venus.id, mercury.id]);
        assert_eq!(state.model().active_tab(), Some(mercury.id));
    });
}

#[gpui_kit::test]
fn arrows_move_the_selection_and_enter_opens_the_selected_row(cx: &mut TestAppContext) {
    let mercury = agent_with("Mercury", 0, 200.0, AgentState::Idle);
    let venus = agent_with("Venus", 1, 260.0, AgentState::Idle);
    let earth = agent_with("Earth", 2, 300.0, AgentState::Idle);
    let fake = Rc::new(FakeCommands::default());
    let (window, state) = open_with_commands(
        cx,
        connected(vec![mercury.clone(), venus.clone(), earth.clone()], vec![]),
        &fake,
        None,
    );

    cx.update_window(window.into(), |_, window, cx| {
        window.click(agent_row_id(mercury.id), cx);
        window.press("down", cx);
        window.press("down", cx);
        window.press("down", cx);
    })
    .unwrap();
    assert_eq!(selected(cx, &state), Some(earth.id), "stops at the last");
    cx.update_window(window.into(), |_, window, cx| {
        window.press("up", cx);
        assert_eq!(
            window.find(agent_row_id(venus.id)).focused(),
            Some(true),
            "the focus follows the selection"
        );
        window.press("enter", cx);
    })
    .unwrap();
    state.read_with(cx, |state, _| {
        assert_eq!(state.model().selected(), Some(venus.id));
        assert_eq!(
            state.model().tabs(),
            [mercury.id, venus.id],
            "Enter opened Venus"
        );
        assert_eq!(state.model().active_tab(), Some(venus.id));
    });
}

#[gpui_kit::test]
fn a_row_paints_its_agent_color_and_its_status_token(cx: &mut TestAppContext) {
    let agents = [
        agent_with("Mercury", 0, 200.0, AgentState::Working),
        agent_with("Venus", 1, 260.0, AgentState::Done),
        agent_with("Earth", 2, 300.0, AgentState::Dead),
        agent_with("Mars", 3, 330.0, AgentState::Quiet),
    ];
    // Quiet: the working color, dimmed.
    let tokens = ["status-info", "status-ok", "status-error", "status-info"];
    let fake = Rc::new(FakeCommands::default());
    let (window, _) = open_with_commands(cx, connected(agents.to_vec(), vec![]), &fake, None);
    let native = dark_native();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        for (agent, token) in agents.iter().zip(tokens) {
            let id = agent_row_id(agent.id);
            let bar = window.within(id.clone()).find(ACCENT_BAR_ID).bounds();
            assert!(bar.size.width > px(0.) && bar.size.height > px(0.));
            assert_eq!(
                painted_at(window, bar.center()),
                Background::from(srgb_to_hsla(agent_accent(&native, agent.color.h))),
                "{}'s accent bar",
                agent.name
            );
            let dot = window.within(id).find(STATUS_DOT_ID).bounds();
            let color = srgb_to_hsla(native.colors[token]);
            let want = if agent.state == AgentState::Quiet {
                color.opacity(0.5)
            } else {
                color
            };
            assert_eq!(
                painted_at(window, dot.center()),
                Background::from(want),
                "{}'s status dot",
                agent.name
            );
        }
    })
    .unwrap();
}

/// Switches the left pane to compact and renders.
fn compact(cx: &mut TestAppContext, window: WindowHandle<Root>, state: &Entity<ShellState>) {
    state.update(cx, |state, cx| {
        state.set_left_pane_mode(LeftPaneMode::Compact, cx)
    });
    cx.update_window(window.into(), |_, window, cx| window.render_frame(cx))
        .unwrap();
}

#[gpui_kit::test]
fn the_compact_strip_shows_a_marker_per_agent_and_nothing_overflows_it(cx: &mut TestAppContext) {
    let mercury = agent_with("Mercury", 0, 200.0, AgentState::Working);
    let mars = agent_with("Mars", 1, 260.0, AgentState::Dead);
    let fake = Rc::new(FakeCommands::default());
    let mut model = connected(vec![mercury.clone(), mars.clone()], vec![]);
    model.apply(Action::SelectAgent(mars.id));
    let (window, state) = open_with_commands(cx, model, &fake, None);
    compact(cx, window, &state);
    let native = dark_native();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        let strip = window.find(LEFT_PANE_ID).bounds();
        assert_eq!(strip.size.width, COMPACT_LEFT_PANE_WIDTH);
        assert!(window.try_find(agent_row_id(mercury.id)).is_none());

        // One marker each, told apart by the label though the initials match.
        let markers = window.find_all_by_role(Role::ListBoxOption);
        let labels: Vec<_> = markers.iter().map(|m| m.label().unwrap()).collect();
        assert_eq!(labels, ["Mercury, working", "Mars, stopped unexpectedly"]);
        for (agent, initial) in [(&mercury, "M"), (&mars, "M")] {
            let id = agent_marker_id(agent.id);
            let marker = window.find(id.clone());
            assert!(marker.visible());
            let shown: Vec<String> = texts_within(window, &id)
                .into_iter()
                .map(|(text, _)| text)
                .collect();
            assert_eq!(shown, [initial], "only the initial is drawn");
            let swatch = window.within(id.clone()).find(SWATCH_ID).bounds();
            assert_eq!(
                painted_at(window, swatch.origin + point(px(6.), px(6.))),
                Background::from(srgb_to_hsla(agent_accent(&native, agent.color.h))),
                "{}'s marker shows its color",
                agent.name
            );
        }
        let dot = window
            .within(agent_marker_id(mars.id))
            .find(STATUS_DOT_ID)
            .bounds();
        assert_eq!(
            painted_at(window, dot.center()),
            token_background(&native, "status-error")
        );
        assert_eq!(window.find(agent_marker_id(mars.id)).selected(), Some(true));
        assert_eq!(
            window.find(agent_marker_id(mercury.id)).selected(),
            Some(false)
        );

        // Nothing the pane draws reaches past the strip: every text, and
        // every quad clipped to the pane, lies inside it.
        let pane = window.find(LEFT_PANE_CONTENT_ID).bounds();
        let left = f32::from(strip.left());
        let right = f32::from(strip.right());
        for text in test_support::texts(window)
            .into_iter()
            .filter(|text| text.path().contains(&ElementId::from(LEFT_PANE_CONTENT_ID)))
        {
            let bounds = text.bounds();
            assert!(
                f32::from(bounds.left()) >= left && f32::from(bounds.right()) <= right,
                "text {:?} at {bounds:?} leaves the strip {strip:?}",
                text.text()
            );
        }
        let scale = window.scale_factor();
        let inside = |b: &Bounds<gpui_kit::ScaledPixels>| {
            b.origin.x.0 >= f32::from(pane.left()) * scale - 0.5
                && b.origin.x.0 + b.size.width.0 <= f32::from(pane.right()) * scale + 0.5
                && b.origin.y.0 >= f32::from(pane.top()) * scale - 0.5
                && b.origin.y.0 + b.size.height.0 <= f32::from(pane.bottom()) * scale + 0.5
        };
        let pane_quads: Vec<_> = window
            .painted_quads()
            .into_iter()
            .filter(|quad| inside(&quad.content_mask.bounds))
            .collect();
        assert!(
            pane_quads.len() >= 6,
            "markers, swatches and dots are painted"
        );
        for quad in pane_quads {
            let (x, w) = (
                quad.bounds.origin.x.0 / scale,
                quad.bounds.size.width.0 / scale,
            );
            assert!(
                x >= left - 0.5 && x + w <= right + 0.5,
                "a quad at x {x}..{} leaves the strip {left}..{right}",
                x + w
            );
        }
    })
    .unwrap();
}

#[gpui_kit::test]
fn a_marker_opens_its_tab_on_click_or_enter(cx: &mut TestAppContext) {
    let mercury = agent_with("Mercury", 0, 200.0, AgentState::Idle);
    let mars = agent_with("Mars", 1, 260.0, AgentState::Idle);
    let fake = Rc::new(FakeCommands::default());
    let (window, state) = open_with_commands(
        cx,
        connected(vec![mercury.clone(), mars.clone()], vec![]),
        &fake,
        None,
    );
    compact(cx, window, &state);

    cx.update_window(window.into(), |_, window, cx| {
        window.click(agent_marker_id(mars.id), cx);
        assert_eq!(
            window.find(agent_marker_id(mars.id)).focused(),
            Some(true),
            "a marker takes the keyboard focus"
        );
    })
    .unwrap();
    assert_eq!(selected(cx, &state), Some(mars.id));
    state.read_with(cx, |state, _| {
        assert_eq!(state.model().tabs(), [mars.id]);
        assert_eq!(state.model().active_tab(), Some(mars.id));
    });

    cx.update_window(window.into(), |_, window, cx| {
        window.click(agent_marker_id(mercury.id), cx);
    })
    .unwrap();
    state.read_with(cx, |state, _| {
        assert_eq!(state.model().tabs(), [mars.id, mercury.id]);
        assert_eq!(state.model().selected(), Some(mercury.id));
        assert_eq!(state.model().active_tab(), Some(mercury.id));
    });

    cx.update_window(window.into(), |_, window, cx| {
        window.click(agent_marker_id(mars.id), cx);
    })
    .unwrap();
    state.read_with(cx, |state, _| {
        assert_eq!(state.model().tabs(), [mars.id, mercury.id]);
        assert_eq!(state.model().active_tab(), Some(mars.id));
    });

    cx.update_window(window.into(), |_, window, cx| {
        window.press("up", cx);
        assert_eq!(
            window.find(agent_marker_id(mercury.id)).focused(),
            Some(true)
        );
    })
    .unwrap();
    state.read_with(cx, |state, _| {
        assert_eq!(state.model().selected(), Some(mercury.id));
        assert_eq!(
            state.model().active_tab(),
            Some(mars.id),
            "an arrow only selects"
        );
    });
    cx.update_window(window.into(), |_, window, cx| {
        window.press("enter", cx);
    })
    .unwrap();
    state.read_with(cx, |state, _| {
        assert_eq!(state.model().tabs(), [mars.id, mercury.id]);
        assert_eq!(
            state.model().active_tab(),
            Some(mercury.id),
            "Enter opened Mercury"
        );
    });
}

/// Rests the pointer on the element `id` past the tooltip's delay.
fn rest_on(cx: &mut TestAppContext, window: WindowHandle<Root>, id: ElementId) {
    cx.update_window(window.into(), |_, window, cx| window.hover(id, cx))
        .unwrap_or_else(|e| panic!("the window: {e}"));
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();
}

/// The text painted in the agent card in a new frame; `None` when no card
/// shows.
fn card_texts(cx: &mut TestAppContext, window: WindowHandle<Root>) -> Option<Vec<String>> {
    let mut texts = None;
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        texts = window.try_find(AGENT_CARD_ID).map(|_| {
            texts_within(window, &ElementId::from(AGENT_CARD_ID))
                .into_iter()
                .map(|(text, _)| text)
                .collect()
        });
    })
    .unwrap_or_else(|e| panic!("the window: {e}"));
    texts
}

#[gpui_kit::test]
fn hovering_a_row_shows_its_card(cx: &mut TestAppContext) {
    let zoom = intent("fix-zoom", IntentState::Sent, Phase::Review);
    let mercury = working_on(agent_with("Mercury", 0, 200.0, AgentState::Working), &zoom);
    let fake = Rc::new(FakeCommands::default());
    let model = model_with(vec![zoom], vec![mercury.clone()], vec![]);
    let (window, _) = open_with_commands(cx, model, &fake, None);
    assert_eq!(card_texts(cx, window), None, "no card before hovering");

    rest_on(cx, window, agent_row_id(mercury.id));
    let card = card_texts(cx, window).expect("the card shows");
    for text in ["Mercury · working", "Fix zoom", "Runtime", THIS_COMPUTER] {
        assert!(
            card.iter().any(|shown| shown == text),
            "the card holds {text:?}: {card:?}"
        );
    }
}

#[gpui_kit::test]
fn a_card_without_a_description_draws_no_empty_line(cx: &mut TestAppContext) {
    let mut zoom = intent("fix-zoom", IntentState::Sent, Phase::Review);
    zoom.content.current_behavior = " ".to_owned();
    zoom.seed.text = " ".to_owned();
    let mercury = working_on(agent_with("Mercury", 0, 200.0, AgentState::Working), &zoom);
    let fake = Rc::new(FakeCommands::default());
    let model = model_with(vec![zoom], vec![mercury.clone()], vec![]);
    let (window, _) = open_with_commands(cx, model, &fake, None);

    rest_on(cx, window, agent_row_id(mercury.id));
    let card = card_texts(cx, window).expect("the card shows");
    assert!(
        card.iter().any(|shown| shown == "Fix zoom"),
        "the card holds the title: {card:?}"
    );
    assert!(
        card.iter().all(|shown| !shown.trim().is_empty()),
        "the card draws no empty text: {card:?}"
    );
}

#[gpui_kit::test]
fn hovering_a_row_shows_its_runtime_s_name(cx: &mut TestAppContext) {
    let mercury = agent_with("Mercury", 0, 200.0, AgentState::Idle);
    let fake = Rc::new(FakeCommands::default());
    let (window, state) =
        open_with_commands(cx, connected(vec![mercury.clone()], vec![]), &fake, None);
    let meta = state.read_with(cx, |state, _| state.services().meta.clone());
    let id = WorkspaceId::random();
    let mut runtime = Runtime::first_of(&id, Place::ThisComputer);
    runtime.name = Some("Build box".into());
    let workspace = Workspace::new(id, "Studio".into(), runtime.clone());
    meta.update(cx, |meta, cx| {
        meta.set_workspace(workspace, &runtime.id, cx)
    });

    rest_on(cx, window, agent_row_id(mercury.id));
    let card = card_texts(cx, window).expect("the card shows");
    assert!(
        card.iter().any(|shown| shown == "Build box"),
        "the card names the runtime: {card:?}"
    );
    assert!(
        !card.iter().any(|shown| shown == THIS_COMPUTER),
        "the card holds the fallback: {card:?}"
    );
}

#[gpui_kit::test]
fn hovering_a_marker_shows_its_card(cx: &mut TestAppContext) {
    // Same initial: the cards tell them apart.
    let zoom = intent("fix-zoom", IntentState::Sent, Phase::Review);
    let mercury = working_on(agent_with("Mercury", 0, 200.0, AgentState::Working), &zoom);
    let mars = agent_with("Mars", 1, 260.0, AgentState::Idle);
    let fake = Rc::new(FakeCommands::default());
    let model = model_with(vec![zoom], vec![mercury.clone(), mars.clone()], vec![]);
    let (window, state) = open_with_commands(cx, model, &fake, None);
    compact(cx, window, &state);
    assert_eq!(card_texts(cx, window), None, "no card before hovering");
    for (agent, shows, never) in [
        (&mercury, ["Mercury · working", "Fix zoom"], "Mars"),
        (&mars, ["Mars", "idle"], "Fix zoom"),
    ] {
        rest_on(cx, window, agent_marker_id(agent.id));
        let card = card_texts(cx, window).expect("the card shows");
        for text in shows {
            assert!(
                card.iter().any(|shown| shown == text),
                "{}'s card holds {text:?}: {card:?}",
                agent.name
            );
        }
        assert!(
            !card.iter().any(|shown| shown == never),
            "{}'s card holds {never:?}: {card:?}",
            agent.name
        );
    }
}

#[gpui_kit::test]
fn new_agent_without_a_repository_shows_the_settings_dock(cx: &mut TestAppContext) {
    let fake = Rc::new(FakeCommands::default());
    let (window, shell) = open_shell_options(
        cx,
        ShellOptions {
            model: connected(vec![], vec![]),
            commands: Some(fake.clone()),
            ..Default::default()
        },
        (1200., 800.),
    );
    let dock = shell.read_with(cx, |shell, _| shell.dock().clone());
    let open = |cx: &mut TestAppContext| {
        dock.read_with(cx, |dock, _| dock.is_dock_open(DockPlacement::Right))
    };
    // Hide the right dock first.
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click(RailEntry::Settings.element_id(), cx);
    })
    .unwrap();
    assert!(!open(cx));

    cx.update_window(window.into(), |_, window, cx| {
        window.click(NEW_AGENT_ID, cx)
    })
    .unwrap();
    assert!(open(cx), "the Settings dock is shown");
    assert_eq!(notice(cx, window).as_deref(), Some(NEED_REPO_TEXT));
    assert!(fake.creates.borrow().is_empty());
}

#[gpui_kit::test]
fn one_repository_creates_once_even_when_clicked_twice_quickly(cx: &mut TestAppContext) {
    let only = repo("/src/app", 0);
    let fake = Rc::new(FakeCommands::default());
    let (window, state) =
        open_with_commands(cx, connected(vec![], vec![only.clone()]), &fake, None);

    cx.update_window(window.into(), |_, window, cx| {
        window.click(NEW_AGENT_ID, cx);
        window.click(NEW_AGENT_ID, cx);
        window.double_click(NEW_AGENT_ID, cx);
    })
    .unwrap();
    cx.run_until_parked();
    assert_eq!(*fake.creates.borrow(), [only.id], "exactly one create");
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(
            window.find(NEW_AGENT_ID).disabled(),
            Some(true),
            "disabled while the create runs"
        );
    })
    .unwrap();

    // The daemon answers; the agent itself arrives later as an event.
    let created = agent_with("Mercury", 5, 200.0, AgentState::Idle);
    fake.answer_create(Ok(created.clone()));
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_ne!(window.find(NEW_AGENT_ID).disabled(), Some(true));
        assert!(
            window.try_find(agent_row_id(created.id)).is_none(),
            "not inserted locally"
        );
    })
    .unwrap();
    assert_eq!(selected(cx, &state), None);

    agent_created(cx, &state, &created, 2);
    cx.run_until_parked();
    assert_eq!(
        selected(cx, &state),
        Some(created.id),
        "selected when it appears"
    );
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(window.find(agent_row_id(created.id)).selected(), Some(true));
    })
    .unwrap();

    // A second create works once the first is done.
    cx.update_window(window.into(), |_, window, cx| {
        window.click(NEW_AGENT_ID, cx)
    })
    .unwrap();
    cx.run_until_parked();
    assert_eq!(fake.creates.borrow().len(), 2);
}

#[gpui_kit::test]
fn a_created_agent_does_not_take_the_selection_from_the_users_choice(cx: &mut TestAppContext) {
    let mercury = agent_with("Mercury", 0, 200.0, AgentState::Idle);
    let only = repo("/src/app", 0);
    let fake = Rc::new(FakeCommands::default());
    let (window, state) = open_with_commands(
        cx,
        connected(vec![mercury.clone()], vec![only.clone()]),
        &fake,
        None,
    );
    let venus = agent_with("Venus", 5, 260.0, AgentState::Idle);
    fake.create_results
        .borrow_mut()
        .push_back(Ok(venus.clone()));
    cx.update_window(window.into(), |_, window, cx| {
        window.click(NEW_AGENT_ID, cx)
    })
    .unwrap();
    cx.run_until_parked();
    // The user picks Mercury before Venus shows up.
    cx.update_window(window.into(), |_, window, cx| {
        window.click(agent_row_id(mercury.id), cx)
    })
    .unwrap();
    agent_created(cx, &state, &venus, 2);
    cx.run_until_parked();
    assert_eq!(selected(cx, &state), Some(mercury.id));
}

#[gpui_kit::test]
fn new_agent_opens_the_created_agent_s_tab(cx: &mut TestAppContext) {
    let only = repo("/src/app", 0);
    let fake = Rc::new(FakeCommands::default());
    let (window, state) =
        open_with_commands(cx, connected(vec![], vec![only.clone()]), &fake, None);
    let created = agent_with("Mercury", 5, 200.0, AgentState::Idle);
    fake.create_results
        .borrow_mut()
        .push_back(Ok(created.clone()));
    cx.update_window(window.into(), |_, window, cx| {
        window.click(NEW_AGENT_ID, cx)
    })
    .unwrap();
    cx.run_until_parked();
    state.read_with(cx, |state, _| {
        assert!(state.model().tabs().is_empty(), "not before it appears");
    });

    agent_created(cx, &state, &created, 2);
    cx.run_until_parked();
    state.read_with(cx, |state, _| {
        assert_eq!(state.model().tabs(), [created.id]);
        assert_eq!(state.model().active_tab(), Some(created.id));
        assert_eq!(state.model().selected(), Some(created.id));
    });
}

#[gpui_kit::test]
fn new_agent_leaves_the_tabs_when_another_agent_was_chosen_meanwhile(cx: &mut TestAppContext) {
    let mercury = agent_with("Mercury", 0, 200.0, AgentState::Idle);
    let only = repo("/src/app", 0);
    let fake = Rc::new(FakeCommands::default());
    let (window, state) = open_with_commands(
        cx,
        connected(vec![mercury.clone()], vec![only.clone()]),
        &fake,
        None,
    );
    let venus = agent_with("Venus", 5, 260.0, AgentState::Idle);
    fake.create_results
        .borrow_mut()
        .push_back(Ok(venus.clone()));
    cx.update_window(window.into(), |_, window, cx| {
        window.click(NEW_AGENT_ID, cx)
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.click(agent_row_id(mercury.id), cx)
    })
    .unwrap();
    agent_created(cx, &state, &venus, 2);
    cx.run_until_parked();
    state.read_with(cx, |state, _| {
        assert_eq!(state.model().tabs(), [mercury.id]);
        assert_eq!(state.model().active_tab(), Some(mercury.id));
        assert_eq!(state.model().selected(), Some(mercury.id));
    });
}

#[gpui_kit::test]
fn a_failed_create_shows_the_daemons_message(cx: &mut TestAppContext) {
    let only = repo("/src/app", 0);
    let fake = Rc::new(FakeCommands::default());
    let (window, state) = open_with_commands(cx, connected(vec![], vec![only]), &fake, None);
    fake.create_results
        .borrow_mut()
        .push_back(Err(LinkError::Client(ClientError::Api {
            status: 409,
            code: "worktree_failed".into(),
            message: "cannot create the worktree: branch agent/mercury exists".into(),
        })));
    cx.update_window(window.into(), |_, window, cx| {
        window.click(NEW_AGENT_ID, cx)
    })
    .unwrap();
    cx.run_until_parked();
    assert_eq!(
        notice(cx, window).as_deref(),
        Some("cannot create the worktree: branch agent/mercury exists")
    );
    assert_eq!(
        status(cx, &state),
        Some((
            StatusKind::Error,
            "Could not create the agent: cannot create the worktree: branch agent/mercury exists"
                .into()
        ))
    );
    clear_status(cx, &state);

    fake.create_results
        .borrow_mut()
        .push_back(Err(LinkError::NotConnected));
    cx.update_window(window.into(), |_, window, cx| {
        window.click(NEW_AGENT_ID, cx)
    })
    .unwrap();
    cx.run_until_parked();
    assert_eq!(
        notice(cx, window).as_deref(),
        Some("Not connected to the daemon")
    );
    assert_eq!(
        status(cx, &state),
        None,
        "a connection failure sets no status"
    );
}

#[gpui_kit::test]
fn an_offline_shell_says_it_is_not_connected(cx: &mut TestAppContext) {
    // No link and no commands: nothing can create.
    let (window, shell) = open_shell(cx, connected(vec![], vec![repo("/src/app", 0)]));
    let state = shell.read_with(cx, |shell, _| shell.state().clone());
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click(NEW_AGENT_ID, cx);
    })
    .unwrap();
    assert_eq!(notice(cx, window).as_deref(), Some(NOT_CONNECTED_TEXT));
    assert_eq!(status(cx, &state), None, "no link: no status");
}

#[gpui_kit::test]
fn several_repositories_open_a_picker_with_the_last_used_first(cx: &mut TestAppContext) {
    let home = tempfile::tempdir().unwrap();
    let store = AppStateStore::new(home.path());
    let (older, newer) = (repo("/src/older", 0), repo("/src/newer", 10));
    store
        .save(&AppState {
            last_repo_id: Some(older.id),
            ..Default::default()
        })
        .unwrap();
    let fake = Rc::new(FakeCommands::default());
    let (window, state) = open_with_commands(
        cx,
        connected(vec![], vec![newer.clone(), older.clone()]),
        &fake,
        Some(store.clone()),
    );

    cx.update_window(window.into(), |_, window, cx| {
        window.click(NEW_AGENT_ID, cx);
        window.render_frame(cx);
        let mut menu = window.within("popup-menu");
        let first = menu.find(repo_choice_id(0));
        assert_eq!(
            (first.role(), first.label()),
            (Some(Role::Group), Some("older, /src/older")),
            "the last used first, as a named node"
        );
        assert_eq!(
            menu.find(repo_choice_id(1)).label(),
            Some("newer, /src/newer")
        );
        menu.click(repo_choice_id(1), cx);
    })
    .unwrap();
    cx.run_until_parked();
    assert_eq!(*fake.creates.borrow(), [newer.id]);
    assert_eq!(
        state.read_with(cx, |state, _| state.last_repo_id()),
        Some(newer.id)
    );
    assert_eq!(store.load().last_repo_id, Some(newer.id), "saved");
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("popup-menu").is_none(), "the picker closed");
    })
    .unwrap();
}

/// Right-clicks the item `id`, chooses "Close agent", and lets the
/// confirmation open.
fn ask_to_close(cx: &mut TestAppContext, window: WindowHandle<Root>, id: ElementId) {
    cx.update_window(window.into(), |_, window, cx| window.right_click(id, cx))
        .unwrap();
    // The context menu is built after the event, deferred.
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        let item = window.find_by_label(CLOSE_AGENT_LABEL).bounds().center();
        window.pointer_down(item, MouseButton::Left, cx);
        window.pointer_up(item, MouseButton::Left, cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| window.render_frame(cx))
        .unwrap();
}

fn dialog_open(cx: &mut TestAppContext, window: WindowHandle<Root>) -> bool {
    let mut open = false;
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        open = window.has_active_dialog(cx);
    })
    .unwrap();
    open
}

#[gpui_kit::test]
fn the_close_confirmation_names_the_agent_and_enter_cancels(cx: &mut TestAppContext) {
    let mercury = agent_with("Mercury", 0, 200.0, AgentState::Idle);
    let fake = Rc::new(FakeCommands::default());
    let (window, state) =
        open_with_commands(cx, connected(vec![mercury.clone()], vec![]), &fake, None);

    ask_to_close(cx, window, agent_row_id(mercury.id));
    assert!(dialog_open(cx, window), "a confirmation is showing");
    cx.update_window(window.into(), |_, window, cx| {
        assert_eq!(
            window.find(CLOSE_TITLE_ID).value(),
            Some("Close Mercury?"),
            "the title names the agent"
        );
        assert_eq!(
            window.find(CANCEL_CLOSE_ID).focused(),
            Some(true),
            "Cancel is the default"
        );
        window.press("enter", cx);
    })
    .unwrap();
    cx.run_until_parked();
    assert!(fake.closes.borrow().is_empty(), "Enter closes nothing");
    assert!(
        !dialog_open(cx, window),
        "Enter dismissed the dialog, like Cancel"
    );

    // Escape and Cancel dismiss too.
    ask_to_close(cx, window, agent_row_id(mercury.id));
    cx.update_window(window.into(), |_, window, cx| window.press("escape", cx))
        .unwrap();
    cx.run_until_parked();
    assert!(!dialog_open(cx, window));
    ask_to_close(cx, window, agent_row_id(mercury.id));
    cx.update_window(window.into(), |_, window, cx| {
        window.click(CANCEL_CLOSE_ID, cx)
    })
    .unwrap();
    cx.run_until_parked();
    assert!(!dialog_open(cx, window));
    assert!(fake.closes.borrow().is_empty(), "nothing closed");
    assert_eq!(
        state.read_with(cx, |state, _| state.model().agents().len()),
        1
    );
}

#[gpui_kit::test]
fn closing_an_in_place_agent_does_not_speak_of_a_worktree(cx: &mut TestAppContext) {
    let mercury = agent_with("Mercury", 0, 200.0, AgentState::Idle);
    let venus = Agent {
        branch: None,
        worktree_path: "/src/plain folder".into(),
        ..agent_with("Venus", 1, 60.0, AgentState::Idle)
    };
    assert!(venus.works_in_place() && !mercury.works_in_place());
    let fake = Rc::new(FakeCommands::default());
    let (window, _) = open_with_commands(
        cx,
        connected(vec![mercury.clone(), venus.clone()], vec![]),
        &fake,
        None,
    );
    let description = |cx: &mut TestAppContext| {
        let mut text = None;
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            text = window.find(CLOSE_DESCRIPTION_ID).value().map(str::to_owned);
            window.press("escape", cx);
        })
        .unwrap();
        cx.run_until_parked();
        text
    };

    ask_to_close(cx, window, agent_row_id(venus.id));
    assert_eq!(
        description(cx).as_deref(),
        Some("Its chat tab closes and it leaves the list. The folder is not touched.")
    );
    ask_to_close(cx, window, agent_row_id(mercury.id));
    assert_eq!(
        description(cx).as_deref(),
        Some("Its chat tab closes and it leaves the list. Its worktree stays on disk."),
        "as before"
    );
    assert!(fake.closes.borrow().is_empty());
}

#[gpui_kit::test]
fn close_agent_closes_once_even_when_asked_again_while_in_flight(cx: &mut TestAppContext) {
    let mercury = agent_with("Mercury", 0, 200.0, AgentState::Idle);
    let fake = Rc::new(FakeCommands::default());
    // The daemon takes its time: the first close stays in flight.
    fake.hold_closes.set(true);
    let (window, state) =
        open_with_commands(cx, connected(vec![mercury.clone()], vec![]), &fake, None);

    ask_to_close(cx, window, agent_row_id(mercury.id));
    cx.update_window(window.into(), |_, window, cx| {
        window.double_click(CONFIRM_CLOSE_ID, cx)
    })
    .unwrap();
    cx.run_until_parked();
    assert_eq!(*fake.closes.borrow(), [mercury.id]);
    assert!(!dialog_open(cx, window));

    // Asked again, from the compact strip, before the daemon answered.
    compact(cx, window, &state);
    ask_to_close(cx, window, agent_marker_id(mercury.id));
    cx.update_window(window.into(), |_, window, cx| {
        window.click(CONFIRM_CLOSE_ID, cx)
    })
    .unwrap();
    cx.run_until_parked();
    assert_eq!(*fake.closes.borrow(), [mercury.id], "sent exactly once");
    // The agent leaves only when the daemon says so.
    assert_eq!(
        state.read_with(cx, |state, _| state.model().agents().len()),
        1
    );
}

#[gpui_kit::test]
fn a_failed_close_shows_the_daemons_message_and_keeps_the_row(cx: &mut TestAppContext) {
    let mercury = agent_with("Mercury", 0, 200.0, AgentState::Working);
    let fake = Rc::new(FakeCommands::default());
    fake.close_results
        .borrow_mut()
        .push_back(Err(LinkError::Client(ClientError::Api {
            status: 409,
            code: "turn_in_progress".into(),
            message: "a turn is already in progress for this agent".into(),
        })));
    let (window, state) =
        open_with_commands(cx, connected(vec![mercury.clone()], vec![]), &fake, None);
    ask_to_close(cx, window, agent_row_id(mercury.id));
    cx.update_window(window.into(), |_, window, cx| {
        window.click(CONFIRM_CLOSE_ID, cx)
    })
    .unwrap();
    cx.run_until_parked();
    assert_eq!(*fake.closes.borrow(), [mercury.id]);
    assert_eq!(
        notice(cx, window).as_deref(),
        Some("a turn is already in progress for this agent")
    );
    assert_eq!(
        status(cx, &state),
        Some((
            StatusKind::Error,
            "Could not close the agent: a turn is already in progress for this agent".into()
        ))
    );
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(
            window.find(agent_row_id(mercury.id)).visible(),
            "the row stays"
        );
    })
    .unwrap();
}

#[gpui_kit::test]
fn a_close_that_cannot_reach_the_daemon_sets_no_status(cx: &mut TestAppContext) {
    let mercury = agent_with("Mercury", 0, 200.0, AgentState::Idle);
    let fake = Rc::new(FakeCommands::default());
    fake.close_results
        .borrow_mut()
        .push_back(Err(LinkError::NotConnected));
    let (window, state) =
        open_with_commands(cx, connected(vec![mercury.clone()], vec![]), &fake, None);
    ask_to_close(cx, window, agent_row_id(mercury.id));
    cx.update_window(window.into(), |_, window, cx| {
        window.click(CONFIRM_CLOSE_ID, cx)
    })
    .unwrap();
    cx.run_until_parked();
    assert_eq!(
        notice(cx, window).as_deref(),
        Some("Not connected to the daemon")
    );
    assert_eq!(status(cx, &state), None);
}

#[gpui_kit::test]
fn a_successful_close_says_which_agent_closed(cx: &mut TestAppContext) {
    let mercury = agent_with("Mercury", 0, 200.0, AgentState::Idle);
    let fake = Rc::new(FakeCommands::default());
    let (window, state) =
        open_with_commands(cx, connected(vec![mercury.clone()], vec![]), &fake, None);
    ask_to_close(cx, window, agent_row_id(mercury.id));
    cx.update_window(window.into(), |_, window, cx| {
        window.click(CONFIRM_CLOSE_ID, cx)
    })
    .unwrap();
    cx.run_until_parked();
    assert_eq!(
        status(cx, &state),
        Some((StatusKind::Info, "Agent Mercury closed".into()))
    );
}

#[gpui_kit::test]
fn a_close_of_an_agent_already_gone_says_agent_closed(cx: &mut TestAppContext) {
    let mercury = agent_with("Mercury", 0, 200.0, AgentState::Idle);
    let fake = Rc::new(FakeCommands::default());
    let (window, state) =
        open_with_commands(cx, connected(vec![mercury.clone()], vec![]), &fake, None);
    ask_to_close(cx, window, agent_row_id(mercury.id));
    // The agent closes elsewhere while the confirmation is open.
    state.update(cx, |state, cx| {
        state.dispatch(
            Action::Event(Event {
                seq: 2,
                at: mercury.created_at,
                kind: EventKind::AgentClosed {
                    agent_id: mercury.id,
                },
            }),
            cx,
        )
    });
    cx.update_window(window.into(), |_, window, cx| {
        window.click(CONFIRM_CLOSE_ID, cx)
    })
    .unwrap();
    cx.run_until_parked();
    assert_eq!(
        status(cx, &state),
        Some((StatusKind::Info, "Agent closed".into()))
    );
}

/// The topmost quads painted at the center of the status dot inside `item`
/// and 1 px inside its left edge (on a hollow dot's ring).
fn dot_quads(window: &mut gpui_kit::Window, item: ElementId) -> (Quad, Quad) {
    let dot = window.within(item).find(STATUS_DOT_ID).bounds();
    let edge = point(dot.left() + px(1.), dot.center().y);
    (quad_at(window, dot.center()), quad_at(window, edge))
}

#[gpui_kit::test]
fn idle_is_a_hollow_ring_and_working_a_filled_dot(cx: &mut TestAppContext) {
    let idle = agent_with("Mercury", 0, 200.0, AgentState::Idle);
    let working = agent_with("Venus", 1, 260.0, AgentState::Working);
    let fake = Rc::new(FakeCommands::default());
    let (window, state) = open_with_commands(
        cx,
        connected(vec![idle.clone(), working.clone()], vec![]),
        &fake,
        None,
    );
    let native = dark_native();
    let muted = srgb_to_hsla(native.colors["muted-foreground"]);
    let info = token_background(&native, "status-info");
    // Neither row is selected and a marker's dot sits on a surface-colored
    // disc, so a hole shows the pane's surface.
    let surface = todays_surface(&native, Region::LeftPane);
    let check = |window: &mut gpui_kit::Window, idle_item: ElementId, working_item: ElementId| {
        let (center, edge) = dot_quads(window, idle_item);
        assert_eq!(
            center.background, surface,
            "idle: hollow, the surface shows"
        );
        assert_eq!(edge.border_color, muted, "idle: a muted ring");
        assert!(edge.border_widths.left.0 > 0.0, "idle: a ring");
        let (center, edge) = dot_quads(window, working_item);
        assert_eq!(center.background, info, "working: filled");
        assert_eq!(edge.background, info, "working: filled to the edge");
        assert_eq!(center.border_widths.left.0, 0.0, "working: no ring");
    };
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        check(window, agent_row_id(idle.id), agent_row_id(working.id));
    })
    .unwrap();
    compact(cx, window, &state);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        check(
            window,
            agent_marker_id(idle.id),
            agent_marker_id(working.id),
        );
    })
    .unwrap();
}

#[gpui_kit::test]
fn the_selected_row_paints_the_selected_row_part(cx: &mut TestAppContext) {
    let mercury = agent_with("Mercury", 0, 200.0, AgentState::Idle);
    let venus = agent_with("Venus", 1, 260.0, AgentState::Idle);
    let fake = Rc::new(FakeCommands::default());
    let (window, state) = open_with_commands(
        cx,
        connected(vec![mercury.clone(), venus.clone()], vec![]),
        &fake,
        None,
    );
    let native = dark_native();
    let selected_row = native.regions.get(Part::SidebarSelectedRow).unwrap();
    assert_eq!(selected_row, native.colors["accent"], "today's accent");
    cx.update_window(window.into(), |_, window, cx| {
        window.click(agent_row_id(mercury.id), cx);
        window.render_frame(cx);
        // Past the text, inside the row's one-pixel border.
        let at = |row: Bounds<Pixels>| point(row.right() - px(6.), row.center().y);
        let chosen = window.find(agent_row_id(mercury.id)).bounds();
        let other = window.find(agent_row_id(venus.id)).bounds();
        assert_eq!(
            painted_at(window, at(chosen)),
            Background::from(srgb_to_hsla(selected_row))
        );
        assert_eq!(
            painted_at(window, at(other)),
            todays_surface(&native, Region::LeftPane)
        );
    })
    .unwrap();
    assert_eq!(selected(cx, &state), Some(mercury.id));
}

#[gpui_kit::test]
fn space_selects_the_focused_row_and_enter_opens_it(cx: &mut TestAppContext) {
    let mercury = agent_with("Mercury", 0, 200.0, AgentState::Idle);
    let venus = agent_with("Venus", 1, 260.0, AgentState::Idle);
    let fake = Rc::new(FakeCommands::default());
    let (window, state) = open_with_commands(
        cx,
        connected(vec![mercury.clone(), venus.clone()], vec![]),
        &fake,
        None,
    );
    cx.update_window(window.into(), |_, window, cx| {
        window.click(agent_row_id(mercury.id), cx);
        // Tab moves the focus without selecting.
        window.press("tab", cx);
        assert_eq!(window.find(agent_row_id(venus.id)).focused(), Some(true));
    })
    .unwrap();
    assert_eq!(selected(cx, &state), Some(mercury.id));

    cx.update_window(window.into(), |_, window, cx| window.press("space", cx))
        .unwrap();
    state.read_with(cx, |state, _| {
        assert_eq!(state.model().selected(), Some(venus.id), "Space selected");
        assert_eq!(state.model().tabs(), [mercury.id], "Space opens nothing");
        assert_eq!(state.model().active_tab(), Some(mercury.id));
    });
    cx.update_window(window.into(), |_, window, cx| window.press("enter", cx))
        .unwrap();
    state.read_with(cx, |state, _| {
        assert_eq!(
            state.model().tabs(),
            [mercury.id, venus.id],
            "Enter opened it"
        );
        assert_eq!(state.model().active_tab(), Some(venus.id));
    });
}

/// `count` idle agents, a minute apart.
fn many_agents(count: usize) -> Vec<Agent> {
    (0..count)
        .map(|ix| {
            agent_with(
                &format!("Agent {ix:02}"),
                ix as i64,
                200.0,
                AgentState::Idle,
            )
        })
        .collect()
}

/// Whether `item` lies wholly inside the agent list's visible area.
fn shown_in_list(window: &gpui_kit::Window, item: ElementId) -> bool {
    let list = window.find(AGENT_LIST_ID).bounds();
    let item = window.find(item).bounds();
    item.top() >= list.top() && item.bottom() <= list.bottom()
}

#[gpui_kit::test]
fn arrow_keys_scroll_the_selection_into_view(cx: &mut TestAppContext) {
    let agents = many_agents(30);
    let (first, last) = (agents[0].id, agents[29].id);
    let fake = Rc::new(FakeCommands::default());
    let (window, state) = open_with_commands(cx, connected(agents, vec![]), &fake, None);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(
            !shown_in_list(window, agent_row_id(last)),
            "off screen at first"
        );
        window.click(agent_row_id(first), cx);
        for _ in 0..29 {
            window.press("down", cx);
        }
        window.render_frame(cx);
        assert!(
            shown_in_list(window, agent_row_id(last)),
            "the last row scrolled into view"
        );
        assert!(!shown_in_list(window, agent_row_id(first)));
    })
    .unwrap();
    assert_eq!(selected(cx, &state), Some(last));
}

#[gpui_kit::test]
fn a_long_compact_list_scrolls_and_new_agent_stays_reachable(cx: &mut TestAppContext) {
    let agents = many_agents(30);
    let last = agents[29].id;
    let fake = Rc::new(FakeCommands::default());
    let (window, state) = open_with_commands(cx, connected(agents, vec![]), &fake, None);
    compact(cx, window, &state);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(!shown_in_list(window, agent_marker_id(last)));
        window.scroll(
            AGENT_LIST_ID,
            ScrollDelta::Pixels(point(px(0.), px(-5000.))),
            cx,
        );
        window.render_frame(cx);
        assert!(
            shown_in_list(window, agent_marker_id(last)),
            "the wheel scrolls the strip"
        );
        let new_agent = window.find(NEW_AGENT_ID);
        assert!(new_agent.visible(), "New agent stays put above the list");
        assert!(new_agent.bounds().bottom() <= window.find(AGENT_LIST_ID).bounds().top());
        window.click(NEW_AGENT_ID, cx);
    })
    .unwrap();
    // No repository: the click still reaches the button.
    assert_eq!(notice(cx, window).as_deref(), Some(NEED_REPO_TEXT));
}

#[gpui_kit::test]
fn cmd_b_still_toggles_after_clicking_a_row_and_after_arrow_keys(cx: &mut TestAppContext) {
    let mercury = agent_with("Mercury", 0, 200.0, AgentState::Idle);
    let venus = agent_with("Venus", 1, 260.0, AgentState::Idle);
    let fake = Rc::new(FakeCommands::default());
    let (window, state) = open_with_commands(
        cx,
        connected(vec![mercury.clone(), venus.clone()], vec![]),
        &fake,
        None,
    );
    let mode = |cx: &mut TestAppContext| state.read_with(cx, |state, _| state.left_pane_mode());
    cx.update_window(window.into(), |_, window, cx| {
        window.click(agent_row_id(mercury.id), cx);
        window.press("cmd-b", cx);
    })
    .unwrap();
    assert_eq!(mode(cx), LeftPaneMode::Compact, "after a row click");
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.press("down", cx);
        assert_eq!(window.find(agent_marker_id(venus.id)).focused(), Some(true));
        window.press("cmd-b", cx);
    })
    .unwrap();
    assert_eq!(mode(cx), LeftPaneMode::Expanded, "after arrow keys");
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.press("up", cx);
        window.press("cmd-b", cx);
    })
    .unwrap();
    assert_eq!(mode(cx), LeftPaneMode::Compact);
    assert_eq!(selected(cx, &state), Some(mercury.id));
}

#[gpui_kit::test]
fn new_agent_without_a_repository_keeps_an_open_settings_dock_open(cx: &mut TestAppContext) {
    let fake = Rc::new(FakeCommands::default());
    let (window, shell) = open_shell_options(
        cx,
        ShellOptions {
            model: connected(vec![], vec![]),
            commands: Some(fake.clone()),
            ..Default::default()
        },
        (1200., 800.),
    );
    let dock = shell.read_with(cx, |shell, _| shell.dock().clone());
    let open = |cx: &mut TestAppContext| {
        dock.read_with(cx, |dock, _| dock.is_dock_open(DockPlacement::Right))
    };
    assert!(open(cx), "the Settings dock starts open");
    for click in 1..=2 {
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            window.click(NEW_AGENT_ID, cx);
        })
        .unwrap();
        cx.run_until_parked();
        assert!(open(cx), "click {click}: still open, not toggled closed");
        let mut count = 0;
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            count = window.notifications(cx).len();
        })
        .unwrap();
        assert_eq!(count, 1, "click {click}: one hint, not a stack");
        assert_eq!(notice(cx, window).as_deref(), Some(NEED_REPO_TEXT));
    }
}

#[gpui_kit::test]
fn a_theme_switch_recolors_the_row_accents(cx: &mut TestAppContext) {
    let mercury = agent_with("Mercury", 0, 200.0, AgentState::Working);
    let fake = Rc::new(FakeCommands::default());
    let (window, state) =
        open_with_commands(cx, connected(vec![mercury.clone()], vec![]), &fake, None);
    let accent_and_dot = |cx: &mut TestAppContext| {
        let mut painted = None;
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            let row = agent_row_id(mercury.id);
            let bar = window.within(row.clone()).find(ACCENT_BAR_ID).bounds();
            let dot = window.within(row).find(STATUS_DOT_ID).bounds();
            painted = Some((
                painted_at(window, bar.center()),
                painted_at(window, dot.center()),
            ));
        })
        .unwrap();
        painted.unwrap()
    };
    let dark = accent_and_dot(cx);
    let set = ThemeSet::embedded();
    let light_state = theme_state(Appearance::Light);
    // The user's choice, through the state's ThemeController.
    state.update(cx, |state, cx| {
        state.set_appearance(
            AppearanceSettings {
                theme: ThemeChoice::Id(light_state.theme.clone()),
                ..AppearanceSettings::default()
            },
            cx,
        )
    });
    let light = accent_and_dot(cx);
    let native = set.native(&light_state.theme).unwrap().unwrap();
    assert_eq!(
        light.0,
        Background::from(srgb_to_hsla(agent_accent(&native, mercury.color.h)))
    );
    assert_eq!(light.1, token_background(&native, "status-info"));
    assert_ne!(dark.0, light.0, "the accent follows the theme");
}

#[gpui_kit::test]
fn a_create_the_daemon_never_answers_is_given_up_after_the_timeout(cx: &mut TestAppContext) {
    let only = repo("/src/app", 0);
    let fake = Rc::new(FakeCommands::default());
    let (window, state) = open_pane(
        cx,
        ShellOptions {
            model: connected(vec![], vec![only.clone()]),
            commands: Some(fake.clone()),
            command_timeout: Some(Duration::from_secs(5)),
            ..Default::default()
        },
    );
    let disabled = |cx: &mut TestAppContext| {
        let mut disabled = None;
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            disabled = window.find(NEW_AGENT_ID).disabled();
        })
        .unwrap();
        disabled == Some(true)
    };
    cx.update_window(window.into(), |_, window, cx| {
        window.click(NEW_AGENT_ID, cx)
    })
    .unwrap();
    cx.run_until_parked();
    assert!(disabled(cx));
    cx.executor().advance_clock(Duration::from_secs(4));
    cx.run_until_parked();
    assert!(disabled(cx), "still waiting before the timeout");
    cx.executor().advance_clock(Duration::from_secs(2));
    cx.run_until_parked();
    assert!(!disabled(cx), "given up after the timeout");
    assert_eq!(notice(cx, window).as_deref(), Some(DAEMON_SILENT_TEXT));
    assert_eq!(status(cx, &state), None, "a silent daemon sets no status");
    // The fake still holds the first create; a new one can start.
    cx.update_window(window.into(), |_, window, cx| {
        window.click(NEW_AGENT_ID, cx)
    })
    .unwrap();
    cx.run_until_parked();
    assert_eq!(fake.creates.borrow().len(), 2);
}

#[gpui_kit::test]
fn a_create_waiting_when_the_connection_drops_is_given_up(cx: &mut TestAppContext) {
    let only = repo("/src/app", 0);
    let fake = Rc::new(FakeCommands::default());
    let (window, state) =
        open_with_commands(cx, connected(vec![], vec![only.clone()]), &fake, None);
    cx.update_window(window.into(), |_, window, cx| {
        window.click(NEW_AGENT_ID, cx)
    })
    .unwrap();
    cx.run_until_parked();
    state.update(cx, |state, cx| {
        state.dispatch(Action::ConnectionChanged(Connection::Reconnecting), cx)
    });
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_ne!(window.find(NEW_AGENT_ID).disabled(), Some(true));
    })
    .unwrap();
    assert_eq!(notice(cx, window).as_deref(), Some(DAEMON_SILENT_TEXT));
}

#[gpui_kit::test]
fn enter_never_closes_even_on_the_focused_close_button_but_space_does(cx: &mut TestAppContext) {
    let mercury = agent_with("Mercury", 0, 200.0, AgentState::Idle);
    let fake = Rc::new(FakeCommands::default());
    let (window, _) = open_with_commands(cx, connected(vec![mercury.clone()], vec![]), &fake, None);
    ask_to_close(cx, window, agent_row_id(mercury.id));
    cx.update_window(window.into(), |_, window, cx| {
        window.press("tab", cx);
        assert_eq!(window.find(CONFIRM_CLOSE_ID).focused(), Some(true));
        window.press("enter", cx);
    })
    .unwrap();
    cx.run_until_parked();
    assert!(fake.closes.borrow().is_empty(), "Enter still dismisses");
    assert!(!dialog_open(cx, window));

    // The keyboard can still close: Space activates the focused button.
    ask_to_close(cx, window, agent_row_id(mercury.id));
    cx.update_window(window.into(), |_, window, cx| {
        window.press("tab", cx);
        window.press("space", cx);
    })
    .unwrap();
    cx.run_until_parked();
    assert_eq!(*fake.closes.borrow(), [mercury.id]);
    assert!(!dialog_open(cx, window));
}

#[gpui_kit::test]
fn backspace_or_delete_on_a_focused_row_or_marker_asks_to_close(cx: &mut TestAppContext) {
    let mercury = agent_with("Mercury", 0, 200.0, AgentState::Idle);
    let fake = Rc::new(FakeCommands::default());
    let (window, state) =
        open_with_commands(cx, connected(vec![mercury.clone()], vec![]), &fake, None);
    for (key, compact) in [("backspace", false), ("delete", false), ("backspace", true)] {
        let mode = if compact {
            LeftPaneMode::Compact
        } else {
            LeftPaneMode::Expanded
        };
        state.update(cx, |state, cx| state.set_left_pane_mode(mode, cx));
        let item = if compact {
            agent_marker_id(mercury.id)
        } else {
            agent_row_id(mercury.id)
        };
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            window.click(item.clone(), cx);
            assert_eq!(window.find(item.clone()).focused(), Some(true));
            window.press(key, cx);
        })
        .unwrap();
        cx.run_until_parked();
        assert!(
            dialog_open(cx, window),
            "{key} on the {mode:?} item asks first"
        );
        cx.update_window(window.into(), |_, window, cx| {
            assert_eq!(window.find(CLOSE_TITLE_ID).value(), Some("Close Mercury?"));
            assert_eq!(
                window.find(CANCEL_CLOSE_ID).focused(),
                Some(true),
                "Cancel is the default"
            );
            window.press("enter", cx);
        })
        .unwrap();
        cx.run_until_parked();
        assert!(!dialog_open(cx, window), "Enter dismissed it");
    }
    assert!(fake.closes.borrow().is_empty(), "Enter never closes");

    // Without a focused item the key does nothing.
    cx.update_window(window.into(), |_, window, cx| {
        window.click(TOGGLE_AGENTS_ID, cx);
        window.press("backspace", cx);
    })
    .unwrap();
    cx.run_until_parked();
    assert!(!dialog_open(cx, window));
}

#[gpui_kit::test]
fn when_the_focused_agent_goes_the_focus_moves_to_a_neighbour_then_to_new_agent(
    cx: &mut TestAppContext,
) {
    let mercury = agent_with("Mercury", 0, 200.0, AgentState::Idle);
    let venus = agent_with("Venus", 1, 260.0, AgentState::Idle);
    let earth = agent_with("Earth", 2, 140.0, AgentState::Idle);
    let fake = Rc::new(FakeCommands::default());
    let (window, state) = open_with_commands(
        cx,
        connected(vec![mercury.clone(), venus.clone(), earth.clone()], vec![]),
        &fake,
        None,
    );
    let closed = |cx: &mut TestAppContext, agent: &Agent, seq: u64| {
        state.update(cx, |state, cx| {
            state.dispatch(
                Action::Event(Event {
                    seq,
                    at: agent.created_at,
                    kind: EventKind::AgentClosed { agent_id: agent.id },
                }),
                cx,
            )
        });
        cx.update_window(window.into(), |_, window, cx| window.render_frame(cx))
            .unwrap();
    };
    let focused = |cx: &mut TestAppContext, id: ElementId| {
        let mut focused = None;
        cx.update_window(window.into(), |_, window, _| {
            focused = window.find(id).focused();
        })
        .unwrap();
        focused
    };
    cx.update_window(window.into(), |_, window, cx| {
        window.click(agent_row_id(venus.id), cx)
    })
    .unwrap();

    // The middle one goes: the one below takes the focus.
    closed(cx, &venus, 2);
    assert_eq!(focused(cx, agent_row_id(earth.id)), Some(true));
    // The list keys still work from there (nothing is selected: Up starts
    // at the last agent).
    cx.update_window(window.into(), |_, window, cx| {
        window.press("up", cx);
        window.press("up", cx);
    })
    .unwrap();
    assert_eq!(selected(cx, &state), Some(mercury.id));
    assert_eq!(focused(cx, agent_row_id(mercury.id)), Some(true));

    // The first one goes: the one below again.
    closed(cx, &mercury, 3);
    assert_eq!(focused(cx, agent_row_id(earth.id)), Some(true));
    // The last one goes: the New agent button.
    closed(cx, &earth, 4);
    assert_eq!(focused(cx, NEW_AGENT_ID.into()), Some(true));
}

fn defaults_with(isolation: Isolation) -> AgentDefaults {
    AgentDefaults {
        isolation: IsolationSettings {
            default: isolation,
            ..IsolationSettings::default()
        },
        ..AgentDefaults::default()
    }
}

/// `connected`, with no agents, these repositories, `defaults` and, when given, the
/// programs status loaded.
fn connected_with(
    repos: Vec<Repo>,
    defaults: AgentDefaults,
    programs: Option<ProgramsStatus>,
) -> ShellModel {
    let mut model = connected(vec![], repos);
    model.apply(Action::AgentDefaultsLoaded(defaults));
    if let Some(status) = programs {
        model.apply(Action::ProgramsLoaded(status));
    }
    model
}

/// [`connected_with`], and a container agent open: the engine is wanted under a
/// worktree default only then.
fn connected_with_container_agent(
    repos: Vec<Repo>,
    defaults: AgentDefaults,
    programs: Option<ProgramsStatus>,
) -> ShellModel {
    let mercury = container(agent_with("Mercury", 0, 200.0, AgentState::Idle));
    let mut model = connected(vec![mercury], repos);
    model.apply(Action::AgentDefaultsLoaded(defaults));
    if let Some(status) = programs {
        model.apply(Action::ProgramsLoaded(status));
    }
    model
}

/// Opens New agent's picker, checks the label of `ix`, and chooses it.
fn choose_entry(cx: &mut TestAppContext, window: WindowHandle<Root>, ix: usize, label: &str) {
    cx.update_window(window.into(), |_, window, cx| {
        window.click(NEW_AGENT_ID, cx);
        window.render_frame(cx);
        let mut menu = window.within("popup-menu");
        assert_eq!(menu.find(repo_choice_id(ix)).label(), Some(label));
        menu.click(repo_choice_id(ix), cx);
    })
    .unwrap_or_else(|e| panic!("the window: {e}"));
    cx.run_until_parked();
}

#[gpui_kit::test]
fn a_container_default_offers_the_worktree_entry_and_sends_it(cx: &mut TestAppContext) {
    let alpha = repo("/path/to/alpha", 0);
    let fake = Rc::new(FakeCommands::default());
    let model = connected_with(
        vec![alpha.clone()],
        defaults_with(Isolation::Container),
        None,
    );
    let (window, _state) = open_with_commands(cx, model, &fake, None);
    cx.update_window(window.into(), |_, window, cx| {
        window.click(NEW_AGENT_ID, cx);
        window.render_frame(cx);
        let mut menu = window.within("popup-menu");
        assert_eq!(
            menu.find(repo_choice_id(0)).label(),
            Some("alpha, /path/to/alpha")
        );
        assert_eq!(
            menu.find(repo_choice_id(1)).label(),
            Some("alpha in a worktree, /path/to/alpha")
        );
        menu.click(repo_choice_id(1), cx);
    })
    .unwrap_or_else(|e| panic!("the window: {e}"));
    cx.run_until_parked();
    assert_eq!(*fake.creates.borrow(), [alpha.id]);
    assert_eq!(*fake.isolations.borrow(), [Some(Isolation::Worktree)]);
}

#[gpui_kit::test]
fn a_worktree_default_with_docker_unknown_creates_at_once_as_today(cx: &mut TestAppContext) {
    let alpha = repo("/path/to/alpha", 0);
    let fake = Rc::new(FakeCommands::default());
    let model = connected_with(
        vec![alpha.clone()],
        defaults_with(Isolation::Worktree),
        Some(programs_status(EngineState::Unknown)),
    );
    let (window, _state) = open_with_commands(cx, model, &fake, None);
    cx.update_window(window.into(), |_, window, cx| {
        window.click(NEW_AGENT_ID, cx)
    })
    .unwrap_or_else(|e| panic!("the window: {e}"));
    cx.run_until_parked();
    assert_eq!(*fake.creates.borrow(), [alpha.id]);
    assert_eq!(*fake.isolations.borrow(), [None]);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("popup-menu").is_none(), "no picker");
    })
    .unwrap_or_else(|e| panic!("the window: {e}"));
}

/// A ready engine held from an earlier Check, and one worktree agent open but
/// no container agent: the engine is not wanted under a Worktree default, so
/// there is no second entry and no picker.
#[gpui_kit::test]
fn a_worktree_default_with_a_ready_engine_and_no_container_agent_creates_at_once(
    cx: &mut TestAppContext,
) {
    let alpha = repo("/path/to/alpha", 0);
    let fake = Rc::new(FakeCommands::default());
    let mut model = connected(
        vec![agent_with("Venus", 0, 200.0, AgentState::Idle)],
        vec![alpha.clone()],
    );
    model.apply(Action::AgentDefaultsLoaded(defaults_with(
        Isolation::Worktree,
    )));
    model.apply(Action::ProgramsLoaded(programs_status(EngineState::Ready)));
    let (window, _state) = open_with_commands(cx, model, &fake, None);
    cx.update_window(window.into(), |_, window, cx| {
        window.click(NEW_AGENT_ID, cx)
    })
    .unwrap_or_else(|e| panic!("the window: {e}"));
    cx.run_until_parked();
    assert_eq!(*fake.creates.borrow(), [alpha.id]);
    assert_eq!(*fake.isolations.borrow(), [None]);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("popup-menu").is_none(), "no picker");
    })
    .unwrap_or_else(|e| panic!("the window: {e}"));
}

#[gpui_kit::test]
fn a_container_create_is_not_given_up_at_the_command_timeout(cx: &mut TestAppContext) {
    let alpha = repo("/path/to/alpha", 0);
    let fake = Rc::new(FakeCommands::default());
    // A ready engine under the worktree default with a container agent open:
    // `alpha in a container` is offered.
    let (window, state) = open_pane(
        cx,
        ShellOptions {
            model: connected_with_container_agent(
                vec![alpha.clone()],
                defaults_with(Isolation::Worktree),
                Some(programs_status(EngineState::Ready)),
            ),
            commands: Some(fake.clone()),
            command_timeout: Some(Duration::from_secs(5)),
            ..Default::default()
        },
    );
    choose_entry(cx, window, 1, "alpha in a container, /path/to/alpha");
    assert_eq!(*fake.isolations.borrow(), [Some(Isolation::Container)]);
    cx.executor().advance_clock(Duration::from_secs(6));
    cx.run_until_parked();
    assert_eq!(
        notice(cx, window),
        None,
        "not given up at the command timeout"
    );
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(
            window.find(NEW_AGENT_ID).disabled(),
            Some(true),
            "still waiting"
        );
    })
    .unwrap_or_else(|e| panic!("the window: {e}"));
    // Still waiting one second before the create wait (the clone's ten minutes and a
    // minute more), given up when it is over.
    cx.executor()
        .advance_clock(CONTAINER_COMMAND_TIMEOUT - Duration::from_secs(6 + 1));
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(
            window.find(NEW_AGENT_ID).disabled(),
            Some(true),
            "still waiting just before the container timeout"
        );
    })
    .unwrap_or_else(|e| panic!("the window: {e}"));
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();
    assert_eq!(notice(cx, window).as_deref(), Some(DAEMON_SILENT_TEXT));
    assert_eq!(status(cx, &state), None, "a silent daemon sets no status");
}

#[gpui_kit::test]
fn a_container_agent_s_row_shows_its_mark(cx: &mut TestAppContext) {
    let mercury = Agent {
        isolation: Isolation::Container,
        ..agent_with("Mercury", 0, 200.0, AgentState::Idle)
    };
    let venus = agent_with("Venus", 5, 260.0, AgentState::Idle);
    let fake = Rc::new(FakeCommands::default());
    let (window, _state) = open_with_commands(
        cx,
        connected(vec![mercury.clone(), venus.clone()], vec![]),
        &fake,
        None,
    );
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        let mark: ElementId = agent_mark_id(mercury.id, AgentMark::Container);
        let texts: Vec<String> = texts_within(window, &mark)
            .into_iter()
            .map(|(text, _)| text)
            .collect();
        assert_eq!(texts, ["Container"]);
        assert!(
            window
                .try_find(agent_mark_id(venus.id, AgentMark::Container))
                .is_none(),
            "a worktree agent's row has no mark"
        );
    })
    .unwrap_or_else(|e| panic!("the window: {e}"));
}

#[gpui_kit::test]
fn a_refused_container_create_shows_the_daemon_s_sentence(cx: &mut TestAppContext) {
    let alpha = repo("/path/to/alpha", 0);
    let fake = Rc::new(FakeCommands::default());
    let sentence = "Docker is installed but not running. Start it, then press Check.";
    fake.create_results
        .borrow_mut()
        .push_back(Err(LinkError::Client(ClientError::Api {
            status: 409,
            code: "container_unavailable".into(),
            message: sentence.into(),
        })));
    // A choice the engine cannot meet is still offered (a container agent is open).
    let model = connected_with_container_agent(
        vec![alpha.clone()],
        defaults_with(Isolation::Worktree),
        Some(programs_status(EngineState::NotRunning)),
    );
    let (window, state) = open_with_commands(cx, model, &fake, None);
    choose_entry(cx, window, 1, "alpha in a container, /path/to/alpha");
    assert_eq!(*fake.isolations.borrow(), [Some(Isolation::Container)]);
    assert_eq!(notice(cx, window).as_deref(), Some(sentence));
    assert_eq!(
        status(cx, &state),
        Some((
            StatusKind::Error,
            format!("Could not create the agent: {sentence}")
        ))
    );
}

#[gpui_kit::test]
fn a_container_clone_refused_with_a_row_s_words_shows_them_on_one_line(cx: &mut TestAppContext) {
    let alpha = repo("/path/to/alpha", 0);
    let fake = Rc::new(FakeCommands::default());
    fake.create_results
        .borrow_mut()
        .push_back(Err(LinkError::Client(ClientError::Api {
            status: 409,
            code: "container_clone_failed".into(),
            message: "The clone needs a token for example.invalid. Host Plug's sign-in on this runtime: No login\non this computer.".into(),
        })));
    let model = connected_with_container_agent(
        vec![alpha.clone()],
        defaults_with(Isolation::Worktree),
        Some(programs_status(EngineState::NotRunning)),
    );
    let (window, state) = open_with_commands(cx, model, &fake, None);
    choose_entry(cx, window, 1, "alpha in a container, /path/to/alpha");
    let one_line = "The clone needs a token for example.invalid. Host Plug's sign-in on this runtime: No login on this computer.";
    assert_eq!(notice(cx, window).as_deref(), Some(one_line));
    assert_eq!(
        status(cx, &state),
        Some((
            StatusKind::Error,
            format!("Could not create the agent: {one_line}")
        ))
    );
}

#[gpui_kit::test]
fn a_default_changed_after_the_pane_opened_reaches_new_agent(cx: &mut TestAppContext) {
    let alpha = repo("/path/to/alpha", 0);
    let fake = Rc::new(FakeCommands::default());
    let model = connected_with(
        vec![alpha.clone()],
        defaults_with(Isolation::Worktree),
        None,
    );
    let (window, state) = open_with_commands(cx, model, &fake, None);
    // Drawn under the worktree default (one entry: a click would create at once), then
    // the default changes, as Settings' save sends it.
    state.update(cx, |state, cx| {
        state.dispatch(
            Action::AgentDefaultsLoaded(defaults_with(Isolation::Container)),
            cx,
        )
    });
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click(NEW_AGENT_ID, cx);
        window.render_frame(cx);
        assert!(
            window.try_find("popup-menu").is_some(),
            "the first click opens the picker"
        );
    })
    .unwrap_or_else(|e| panic!("the window: {e}"));
    cx.run_until_parked();
    assert!(
        fake.creates.borrow().is_empty(),
        "nothing was created at once"
    );
}

/// `agent`, in a container.
fn container(agent: Agent) -> Agent {
    Agent {
        isolation: Isolation::Container,
        ..agent
    }
}

/// The daemon's 409 answer with `code` and `message`.
fn refusal(code: &str, message: &str) -> LinkError {
    LinkError::Client(ClientError::Api {
        status: 409,
        code: code.into(),
        message: message.into(),
    })
}

const UNDELIVERED: &str = "This agent's container holds work that was not delivered. Deliver it first, or close it and discard the work.";

#[gpui_kit::test]
fn closing_a_container_agent_says_its_work_is_removed(cx: &mut TestAppContext) {
    let mercury = container(agent_with("Mercury", 0, 200.0, AgentState::Idle));
    let fake = Rc::new(FakeCommands::default());
    let (window, _state) =
        open_with_commands(cx, connected(vec![mercury.clone()], vec![]), &fake, None);
    ask_to_close(cx, window, agent_row_id(mercury.id));
    cx.update_window(window.into(), |_, window, cx| {
        assert_eq!(
            window.find(CLOSE_DESCRIPTION_ID).value(),
            Some(CLOSE_CONTAINER_TEXT)
        );
        window.press("enter", cx);
    })
    .unwrap();
    cx.run_until_parked();
    assert!(!dialog_open(cx, window));
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click(agent_row_id(mercury.id), cx);
        window.press("backspace", cx);
    })
    .unwrap();
    cx.run_until_parked();
    assert!(dialog_open(cx, window), "backspace asks first");
    cx.update_window(window.into(), |_, window, _| {
        assert_eq!(
            window.find(CLOSE_DESCRIPTION_ID).value(),
            Some(CLOSE_CONTAINER_TEXT)
        );
    })
    .unwrap();
    assert!(fake.closes.borrow().is_empty(), "nothing was closed");
}

#[gpui_kit::test]
fn undelivered_work_asks_again_and_only_close_and_discard_discards(cx: &mut TestAppContext) {
    let mercury = container(agent_with("Mercury", 0, 200.0, AgentState::Idle));
    let fake = Rc::new(FakeCommands::default());
    for _ in 0..2 {
        fake.close_results
            .borrow_mut()
            .push_back(Err(refusal("undelivered_work", UNDELIVERED)));
    }
    let (window, state) =
        open_with_commands(cx, connected(vec![mercury.clone()], vec![]), &fake, None);
    ask_to_close(cx, window, agent_row_id(mercury.id));
    cx.update_window(window.into(), |_, window, cx| {
        window.click(CONFIRM_CLOSE_ID, cx)
    })
    .unwrap();
    cx.run_until_parked();
    assert!(dialog_open(cx, window), "a second question");
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(
            window.find(DISCARD_TITLE_ID).value(),
            Some("Discard the work of Mercury?")
        );
        assert_eq!(
            window.find(DISCARD_DESCRIPTION_ID).value(),
            Some(UNDELIVERED)
        );
        assert_eq!(
            window.find(CANCEL_DISCARD_ID).focused(),
            Some(true),
            "Cancel is the default"
        );
        window.press("enter", cx);
    })
    .unwrap();
    cx.run_until_parked();
    assert!(!dialog_open(cx, window), "Enter dismissed it");
    assert!(fake.discards.borrow().is_empty(), "Enter discards nothing");
    assert_eq!(
        notice(cx, window),
        None,
        "the refusal is asked, not noticed"
    );

    ask_to_close(cx, window, agent_row_id(mercury.id));
    cx.update_window(window.into(), |_, window, cx| {
        window.click(CONFIRM_CLOSE_ID, cx)
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click(CONFIRM_DISCARD_ID, cx)
    })
    .unwrap();
    cx.run_until_parked();
    assert_eq!(*fake.closes.borrow(), [mercury.id, mercury.id]);
    assert_eq!(*fake.discards.borrow(), [mercury.id]);
    assert_eq!(
        status(cx, &state),
        Some((StatusKind::Info, "Agent Mercury closed".into()))
    );
}

#[gpui_kit::test]
fn undelivered_work_with_the_engine_s_sentence_shows_that_sentence(cx: &mut TestAppContext) {
    let sentence = "Docker is installed but not running. Start it, then press Check.";
    let mercury = container(agent_with("Mercury", 0, 200.0, AgentState::Idle));
    let fake = Rc::new(FakeCommands::default());
    fake.close_results
        .borrow_mut()
        .push_back(Err(refusal("undelivered_work", sentence)));
    let (window, _state) =
        open_with_commands(cx, connected(vec![mercury.clone()], vec![]), &fake, None);
    ask_to_close(cx, window, agent_row_id(mercury.id));
    cx.update_window(window.into(), |_, window, cx| {
        window.click(CONFIRM_CLOSE_ID, cx)
    })
    .unwrap();
    cx.run_until_parked();
    assert!(dialog_open(cx, window), "a second question");
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(window.find(DISCARD_DESCRIPTION_ID).value(), Some(sentence));
        assert!(
            window.try_find(CONFIRM_DISCARD_ID).is_some(),
            "Close and discard is offered"
        );
    })
    .unwrap();
    assert!(
        fake.discards.borrow().is_empty(),
        "nothing discarded until it is chosen"
    );
}

#[gpui_kit::test]
fn another_refusal_of_a_close_offers_no_discard(cx: &mut TestAppContext) {
    let mercury = container(agent_with("Mercury", 0, 200.0, AgentState::Working));
    let fake = Rc::new(FakeCommands::default());
    fake.close_results.borrow_mut().push_back(Err(refusal(
        "turn_in_progress",
        "a turn is already in progress for this agent",
    )));
    let (window, state) =
        open_with_commands(cx, connected(vec![mercury.clone()], vec![]), &fake, None);
    ask_to_close(cx, window, agent_row_id(mercury.id));
    cx.update_window(window.into(), |_, window, cx| {
        window.click(CONFIRM_CLOSE_ID, cx)
    })
    .unwrap();
    cx.run_until_parked();
    assert!(!dialog_open(cx, window), "no second question");
    assert_eq!(
        notice(cx, window).as_deref(),
        Some("a turn is already in progress for this agent")
    );
    assert_eq!(
        status(cx, &state),
        Some((
            StatusKind::Error,
            "Could not close the agent: a turn is already in progress for this agent".into()
        ))
    );
    cx.update_window(window.into(), |_, window, _| {
        assert!(window.try_find(DISCARD_TITLE_ID).is_none())
    })
    .unwrap();
    assert!(fake.discards.borrow().is_empty());
}

#[gpui_kit::test]
fn a_discarding_close_refused_for_undelivered_work_shows_the_refusal_and_asks_no_more(
    cx: &mut TestAppContext,
) {
    let mercury = container(agent_with("Mercury", 0, 200.0, AgentState::Idle));
    let fake = Rc::new(FakeCommands::default());
    fake.close_results
        .borrow_mut()
        .push_back(Err(refusal("undelivered_work", UNDELIVERED)));
    fake.discard_results
        .borrow_mut()
        .push_back(Err(refusal("undelivered_work", UNDELIVERED)));
    let (window, state) =
        open_with_commands(cx, connected(vec![mercury.clone()], vec![]), &fake, None);
    ask_to_close(cx, window, agent_row_id(mercury.id));
    cx.update_window(window.into(), |_, window, cx| {
        window.click(CONFIRM_CLOSE_ID, cx)
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click(CONFIRM_DISCARD_ID, cx)
    })
    .unwrap();
    cx.run_until_parked();
    assert_eq!(
        *fake.discards.borrow(),
        [mercury.id],
        "the discard was sent"
    );
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(
            window.try_find(DISCARD_TITLE_ID).is_none(),
            "the question is not asked again"
        );
    })
    .unwrap();
    assert!(!dialog_open(cx, window), "no dialog is left open");
    assert_eq!(notice(cx, window).as_deref(), Some(UNDELIVERED));
    assert_eq!(
        status(cx, &state),
        Some((
            StatusKind::Error,
            format!("Could not close the agent: {UNDELIVERED}")
        ))
    );
    assert_eq!(
        *fake.closes.borrow(),
        [mercury.id],
        "no other close was sent"
    );
    assert_eq!(
        *fake.discards.borrow(),
        [mercury.id],
        "no other discard was sent"
    );
}
