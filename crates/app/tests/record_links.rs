//! Headless checks of "Open agent" and "Open intent" in a record's detail.
//!
//! The Record panel asks the daemon once what the record shown links to
//! (`record_links`), once the record has stayed the one shown for
//! `MATCH_REST`: rows the keys pass over ask nothing. It asks again when the
//! record as drawn, its resource's fields, or what a link depends on in the
//! model changes: a new open agent, a closed one or a new intent, never an
//! agent's turn. A closed agent's button goes at once, before any answer; an
//! answer is drawn only for the record and the copy it was asked for; a
//! failed ask draws nothing and is asked again when the connection returns.
//! One linked agent or intent is a button that opens it, several are the
//! same button opening a menu of their names or titles in the daemon's
//! order, and only what the model holds is offered.
//!
//! Every shell here is offline, its tool commands a [`FakeTools`] and its
//! clock fixed at noon UTC.
//!
//! Kit names are imported one by one: with `test-support` on, a glob import
//! would bring in GPUI's `test` attribute and shadow the built-in `#[test]`.

mod common;

use std::rc::Rc;
use std::time::Duration;

use chrono::{DateTime, TimeDelta, Utc};
use common::intents::{intent, model_with};
use common::tools::{github_status, item, FakeTools};
use common::ui::{agent, fake_connection, open_shell_options};
use gpui_kit::base::Root;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AppContext as _, ElementId, Entity, TestAppContext, WindowHandle};
use serde_json::json;
use smithagents_app::link::ToolCommands;
use smithagents_app::model::{Action, Connection};
use smithagents_app::record_actions_vm::{
    open_agent_entry_id, OPEN_AGENT_LABEL, OPEN_INTENT_LABEL,
};
use smithagents_app::shell::ShellOptions;
use smithagents_app::shell_state::{Clock, SelectedRecord, ShellState};
use smithagents_app::views::intents::DETAIL_TITLE_ID;
use smithagents_app::views::rail::RailEntry;
use smithagents_app::views::record_pane::MATCH_REST;
use smithagents_core::agent::Agent;
use smithagents_core::agent::AgentState;
use smithagents_core::event::{Event, EventKind};
use smithagents_core::ids::{AgentId, IntentId};
use smithagents_core::intent::{Intent, IntentState, Phase};
use smithagents_core::plugin::{PluginStatus, RecordLinks, ResourceItem};

const NOW: &str = "2026-11-29T12:00:00Z";

fn frame(cx: &mut TestAppContext, window: WindowHandle<Root>) {
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| window.render_frame(cx))
        .unwrap_or_else(|e| panic!("the window is gone: {e}"));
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
    .unwrap_or_else(|e| panic!("the window is gone: {e}"));
    out.unwrap_or_else(|| panic!("the window ran nothing"))
}

fn click(cx: &mut TestAppContext, window: WindowHandle<Root>, id: impl Into<ElementId>) {
    let id = id.into();
    with_window(cx, window, |window, cx| window.click(id, cx));
    frame(cx, window);
}

/// What the element `id` reads to assistive technology: a `Label`'s text
/// (its value), else its name; `None` when it is not drawn.
fn label_of(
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

/// The top of the element `id`.
fn y_of(cx: &mut TestAppContext, window: WindowHandle<Root>, id: impl Into<ElementId>) -> f32 {
    let id = id.into();
    with_window(cx, window, |window, _| {
        f32::from(window.find(id).bounds().origin.y)
    })
}

/// A shell offline, its model holding the agent `mercury` and the intent
/// `crash`, its tool commands `tools`, and the GitHub plugin loaded.
struct Opened {
    window: WindowHandle<Root>,
    state: Entity<ShellState>,
    tools: Rc<FakeTools>,
    mercury: Agent,
    crash: Intent,
}

fn fixed_clock() -> Clock {
    Rc::new(|| DateTime::parse_from_rfc3339(NOW).unwrap_or_else(|e| panic!("the fixed time: {e}")))
}

/// The shell before any record is shown.
fn opened(cx: &mut TestAppContext) -> Opened {
    opened_with(cx, true, None)
}

/// The shell before any record is shown, with its tool commands (or none)
/// and the shell's command timeout.
fn opened_with(
    cx: &mut TestAppContext,
    with_tools: bool,
    command_timeout: Option<Duration>,
) -> Opened {
    let mercury = agent("Mercury");
    let crash = intent(
        "crash-on-save",
        IntentState::Draft,
        Phase::Polishing { pass: 1 },
    );
    let tools = Rc::new(FakeTools::default());
    let options = ShellOptions {
        model: model_with(vec![crash.clone()], vec![mercury.clone()], vec![]),
        tool_commands: with_tools.then(|| tools.clone() as Rc<dyn ToolCommands>),
        command_timeout,
        // Always there: a shell with no tool commands is still connected, so
        // what it draws is what its commands (none) decide.
        connection_info: Some(fake_connection()),
        clock: Some(fixed_clock()),
        ..ShellOptions::default()
    };
    let (window, shell) = open_shell_options(cx, options, (1200., 800.));
    let state = shell.read_with(cx, |shell, _| shell.state().clone());
    let status: PluginStatus = github_status();
    let plugins = vec![status.clone()];
    state.update(cx, |state, cx| {
        state.dispatch(
            Action::PluginsLoaded {
                plugins,
                tools: status.tools.clone(),
            },
            cx,
        )
    });
    frame(cx, window);
    Opened {
        window,
        state,
        tools,
        mercury,
        crash,
    }
}

/// Pull request #`n` of `octo/alpha`, from the branch `branch`.
fn pull(n: u64, branch: &str) -> ResourceItem {
    item(
        &format!("github.com/octo/alpha#{n}"),
        &format!("Pull request {n}"),
        json!({
            "repository": "github.com/octo/alpha",
            "reference": format!("#{n}"),
            "status": "open",
            "author": "octo",
            "branch": branch,
            "base_branch": "main",
        }),
    )
}

/// `record` as a newer sync brings it.
fn newer(mut record: ResourceItem) -> ResourceItem {
    record.synced_at += TimeDelta::minutes(5);
    record
}

/// Pull request #`n` as the table selects it.
fn selected_pull(n: u64, branch: &str) -> SelectedRecord {
    SelectedRecord {
        tool_id: "github:pulls".into(),
        plugin_id: "github".into(),
        resource: "pull_request".into(),
        item: pull(n, branch),
    }
}

/// Shows `record` in the Record panel.
fn show(cx: &mut TestAppContext, o: &Opened, record: SelectedRecord) {
    o.state
        .update(cx, |state, cx| state.select_record(record, cx));
    frame(cx, o.window);
}

/// Lets the record shown rest for the moment after which the pane asks.
fn rest(cx: &mut TestAppContext, window: WindowHandle<Root>) {
    cx.executor().advance_clock(MATCH_REST);
    frame(cx, window);
}

/// A shell showing pull request #`n`, rested: its links are asked, once, and
/// not answered.
fn shown(cx: &mut TestAppContext, n: u64) -> Opened {
    let o = opened(cx);
    show(cx, &o, selected_pull(n, "feat/x"));
    rest(cx, o.window);
    assert_eq!(
        o.tools.links_asked(),
        [(
            "github".to_owned(),
            "pull_request".to_owned(),
            format!("github.com/octo/alpha#{n}")
        )]
    );
    o
}

/// The daemon's `kind`, numbered `seq` (the snapshot is 1).
fn event(cx: &mut TestAppContext, o: &Opened, seq: u64, kind: EventKind) {
    let at: DateTime<Utc> = NOW
        .parse()
        .unwrap_or_else(|e| panic!("the fixed time: {e}"));
    o.state.update(cx, |state, cx| {
        state.dispatch(Action::Event(Event { seq, at, kind }), cx)
    });
    frame(cx, o.window);
}

fn links(agents: &[AgentId], intents: &[IntentId]) -> RecordLinks {
    RecordLinks {
        agents: agents.to_vec(),
        intents: intents.to_vec(),
    }
}

/// The agent whose chat is the active tab.
fn active_tab(cx: &mut TestAppContext, o: &Opened) -> Option<AgentId> {
    o.state.read_with(cx, |state, _| state.model().active_tab())
}

#[gpui_kit::test]
fn a_record_shown_asks_its_links_once_and_draws_both_buttons(cx: &mut TestAppContext) {
    let o = shown(cx, 8);
    assert_eq!(
        o.tools.links_asked(),
        [(
            "github".into(),
            "pull_request".into(),
            "github.com/octo/alpha#8".into()
        )]
    );
    o.tools
        .answer_links(Ok(links(&[o.mercury.id], &[o.crash.id])));
    frame(cx, o.window);
    assert_eq!(
        label_of(cx, o.window, "record-open-agent").as_deref(),
        Some(OPEN_AGENT_LABEL)
    );
    assert_eq!(
        label_of(cx, o.window, "record-open-intent").as_deref(),
        Some(OPEN_INTENT_LABEL)
    );
    click(cx, o.window, "record-open-agent");
    assert_eq!(active_tab(cx, &o), Some(o.mercury.id), "its chat");
    click(cx, o.window, "record-open-intent");
    assert_eq!(
        label_of(cx, o.window, DETAIL_TITLE_ID).as_deref(),
        Some("Crash on save")
    );
    assert_eq!(o.tools.links_asked().len(), 1, "nothing asked again");
}

#[gpui_kit::test]
fn rows_passed_over_ask_nothing(cx: &mut TestAppContext) {
    let o = opened(cx);
    for n in [7, 8, 9] {
        show(cx, &o, selected_pull(n, "feat/x"));
        cx.executor().advance_clock(MATCH_REST / 2);
        frame(cx, o.window);
    }
    rest(cx, o.window);
    assert_eq!(
        o.tools
            .links_asked()
            .iter()
            .map(|(_, _, item)| item.as_str())
            .collect::<Vec<_>>(),
        ["github.com/octo/alpha#9"]
    );
}

#[gpui_kit::test]
fn an_agent_s_turn_asks_nothing_and_a_new_agent_asks_again(cx: &mut TestAppContext) {
    let o = shown(cx, 8);
    o.tools.answer_links(Ok(links(&[o.mercury.id], &[])));
    frame(cx, o.window);
    let mut working = o.mercury.clone();
    working.state = AgentState::Working;
    event(cx, &o, 2, EventKind::AgentUpdated(working));
    rest(cx, o.window);
    assert_eq!(o.tools.links_asked().len(), 1, "a turn asks nothing");
    event(cx, &o, 3, EventKind::AgentCreated(agent("Venus")));
    rest(cx, o.window);
    assert_eq!(o.tools.links_asked().len(), 2, "a new agent asks again");
    event(
        cx,
        &o,
        4,
        EventKind::IntentCreated(intent(
            "slow-start",
            IntentState::Draft,
            Phase::Polishing { pass: 1 },
        )),
    );
    rest(cx, o.window);
    assert_eq!(o.tools.links_asked().len(), 3, "a new intent asks again");
}

#[gpui_kit::test]
fn a_closed_agent_s_button_goes_at_once(cx: &mut TestAppContext) {
    let o = shown(cx, 8);
    o.tools.answer_links(Ok(links(&[o.mercury.id], &[])));
    frame(cx, o.window);
    assert!(drawn(cx, o.window, "record-open-agent"));
    event(
        cx,
        &o,
        2,
        EventKind::AgentClosed {
            agent_id: o.mercury.id,
        },
    );
    assert!(
        !drawn(cx, o.window, "record-open-agent"),
        "before any rest or answer"
    );
}

#[gpui_kit::test]
fn several_links_are_a_menu_in_the_daemon_s_order(cx: &mut TestAppContext) {
    let o = shown(cx, 8);
    let venus = agent("Venus");
    event(cx, &o, 2, EventKind::AgentCreated(venus.clone()));
    rest(cx, o.window);
    // The first ask was given up when the agent arrived: its answer is lost.
    o.tools
        .answer_links(Ok(links(&[venus.id, o.mercury.id], &[])));
    o.tools
        .answer_links(Ok(links(&[venus.id, o.mercury.id], &[])));
    frame(cx, o.window);
    click(cx, o.window, "record-open-agent");
    assert_eq!(
        label_of(cx, o.window, open_agent_entry_id(venus.id)).as_deref(),
        Some("Venus")
    );
    assert_eq!(
        label_of(cx, o.window, open_agent_entry_id(o.mercury.id)).as_deref(),
        Some("Mercury")
    );
    assert!(
        y_of(cx, o.window, open_agent_entry_id(venus.id))
            < y_of(cx, o.window, open_agent_entry_id(o.mercury.id))
    );
    click(cx, o.window, open_agent_entry_id(o.mercury.id));
    assert_eq!(active_tab(cx, &o), Some(o.mercury.id));
}

#[gpui_kit::test]
fn an_answer_for_another_record_is_never_drawn(cx: &mut TestAppContext) {
    let o = shown(cx, 8);
    show(cx, &o, selected_pull(9, "feat/y"));
    // #8's answer, late.
    o.tools
        .answer_links(Ok(links(&[o.mercury.id], &[o.crash.id])));
    frame(cx, o.window);
    assert!(!drawn(cx, o.window, "record-open-agent"));
    rest(cx, o.window);
    assert_eq!(
        o.tools
            .links_asked()
            .last()
            .map(|(_, _, item)| item.clone()),
        Some("github.com/octo/alpha#9".into())
    );
    o.tools.answer_links(Ok(links(&[], &[])));
    frame(cx, o.window);
    let newer = newer(pull(9, "feat/z"));
    o.state.update(cx, |state, cx| {
        state.refresh_selected("github", "pull_request", &newer, cx)
    });
    rest(cx, o.window);
    assert_eq!(o.tools.links_asked().len(), 3, "a newer copy asks again");
}

#[gpui_kit::test]
fn a_failed_ask_draws_nothing_and_is_asked_again_when_the_connection_returns(
    cx: &mut TestAppContext,
) {
    let o = shown(cx, 8);
    o.tools.answer_links(Err(FakeTools::api_error(
        404,
        "record_not_found",
        "no such record",
    )));
    rest(cx, o.window);
    assert!(!drawn(cx, o.window, "record-open-agent"));
    assert_eq!(
        o.tools.links_asked().len(),
        1,
        "a refusal is not asked again"
    );
    show(cx, &o, selected_pull(9, "feat/y"));
    rest(cx, o.window);
    assert_eq!(o.tools.links_asked().len(), 2);
    for c in [Connection::Reconnecting, Connection::Connected] {
        o.state.update(cx, |state, cx| {
            state.dispatch(Action::ConnectionChanged(c), cx)
        });
        frame(cx, o.window);
    }
    rest(cx, o.window);
    assert_eq!(o.tools.links_asked().len(), 3, "asked again once");
    // The second ask's, given up when the link dropped.
    o.tools.answer_links(Ok(links(&[o.mercury.id], &[])));
    frame(cx, o.window);
    assert!(
        !drawn(cx, o.window, "record-open-agent"),
        "an answer to an ask given up is never used"
    );
    o.tools.answer_links(Ok(links(&[o.mercury.id], &[])));
    frame(cx, o.window);
    assert!(drawn(cx, o.window, "record-open-agent"));
}

#[gpui_kit::test]
fn an_agent_the_model_does_not_hold_is_not_offered(cx: &mut TestAppContext) {
    let o = shown(cx, 8);
    let later = agent("Later");
    o.tools.answer_links(Ok(links(&[later.id], &[])));
    frame(cx, o.window);
    assert!(!drawn(cx, o.window, "record-open-agent"));
    event(cx, &o, 2, EventKind::AgentCreated(later.clone()));
    assert!(
        drawn(cx, o.window, "record-open-agent"),
        "shown without waiting for another answer"
    );
}

/// Reconnects the shell: the link drops, then returns.
fn reconnect(cx: &mut TestAppContext, o: &Opened) {
    for c in [Connection::Reconnecting, Connection::Connected] {
        o.state.update(cx, |state, cx| {
            state.dispatch(Action::ConnectionChanged(c), cx)
        });
        frame(cx, o.window);
    }
}

#[gpui_kit::test]
fn a_change_of_the_resource_s_fields_asks_again(cx: &mut TestAppContext) {
    let o = shown(cx, 8);
    o.tools.answer_links(Ok(links(&[o.mercury.id], &[])));
    frame(cx, o.window);
    assert!(drawn(cx, o.window, "record-open-agent"));
    // The daemon's fields of the record's resource changed: a role was given.
    let mut read = github_status();
    let resource = read
        .resources
        .iter_mut()
        .find(|resource| resource.kind == "pull_request")
        .unwrap_or_else(|| panic!("the pull request resource"));
    resource
        .fields
        .iter_mut()
        .find(|field| field.key == "author")
        .unwrap_or_else(|| panic!("the author field"))
        .role = Some("assignee".into());
    o.state.update(cx, |state, cx| {
        state.dispatch(Action::PluginFieldsRead(vec![read]), cx)
    });
    frame(cx, o.window);
    assert!(
        !drawn(cx, o.window, "record-open-agent"),
        "an answer for other fields is not drawn"
    );
    rest(cx, o.window);
    assert_eq!(o.tools.links_asked().len(), 2, "new fields ask again");
    o.tools.answer_links(Ok(links(&[o.mercury.id], &[])));
    frame(cx, o.window);
    assert!(drawn(cx, o.window, "record-open-agent"));
}

#[gpui_kit::test]
fn no_answer_in_time_draws_nothing_and_is_asked_again_when_the_connection_returns(
    cx: &mut TestAppContext,
) {
    let o = opened_with(cx, true, Some(Duration::from_secs(5)));
    show(cx, &o, selected_pull(8, "feat/x"));
    rest(cx, o.window);
    assert_eq!(o.tools.links_asked().len(), 1);
    cx.executor().advance_clock(Duration::from_secs(6));
    frame(cx, o.window);
    // The answer that comes after the time is never used.
    o.tools.answer_links(Ok(links(&[o.mercury.id], &[])));
    frame(cx, o.window);
    assert!(!drawn(cx, o.window, "record-open-agent"));
    rest(cx, o.window);
    assert_eq!(
        o.tools.links_asked().len(),
        1,
        "a silence is not asked again at once"
    );
    reconnect(cx, &o);
    rest(cx, o.window);
    assert_eq!(o.tools.links_asked().len(), 2, "asked again once");
    o.tools.answer_links(Ok(links(&[o.mercury.id], &[])));
    frame(cx, o.window);
    assert!(drawn(cx, o.window, "record-open-agent"));
}

#[gpui_kit::test]
fn with_no_tool_commands_nothing_is_asked_or_drawn(cx: &mut TestAppContext) {
    // The same steps in a shell that has commands ask and draw both
    // buttons, so what follows is not a shell that could never have.
    let control = shown(cx, 8);
    control
        .tools
        .answer_links(Ok(links(&[control.mercury.id], &[control.crash.id])));
    frame(cx, control.window);
    assert!(drawn(cx, control.window, "record-open-agent"));
    assert!(drawn(cx, control.window, "record-open-intent"));
    // The fake of a shell with none is not the shell's: what it draws is
    // all there is to look at.
    let o = opened_with(cx, false, None);
    show(cx, &o, selected_pull(8, "feat/x"));
    rest(cx, o.window);
    assert!(!drawn(cx, o.window, "record-open-agent"));
    assert!(!drawn(cx, o.window, "record-open-intent"));
    reconnect(cx, &o);
    rest(cx, o.window);
    assert!(!drawn(cx, o.window, "record-open-agent"));
}

#[gpui_kit::test]
fn a_pane_that_does_not_show_the_record_asks_nothing(cx: &mut TestAppContext) {
    let o = opened(cx);
    show(cx, &o, selected_pull(8, "feat/x"));
    cx.executor().advance_clock(MATCH_REST / 2);
    frame(cx, o.window);
    click(cx, o.window, RailEntry::Settings.element_id());
    cx.executor().advance_clock(MATCH_REST * 4);
    frame(cx, o.window);
    assert_eq!(o.tools.links_asked(), [], "not while Settings shows");
    // Shown again: a new rest, then one ask.
    show(cx, &o, selected_pull(9, "feat/y"));
    rest(cx, o.window);
    assert_eq!(
        o.tools
            .links_asked()
            .iter()
            .map(|(_, _, item)| item.as_str())
            .collect::<Vec<_>>(),
        ["github.com/octo/alpha#9"]
    );
}
