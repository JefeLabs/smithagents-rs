//! The chat's composer (the chat view's card under the transcript) on a
//! headless shell, with [`FakeChat`] standing in for the daemon's chat: Enter
//! sends and empties the box, Shift+Enter breaks the line, the send button
//! follows the chat and the agent, a text the daemon did not take comes back,
//! typed text outlives its tab, and the mode dropdown offers the agent's
//! modes and sends the one it shows. Tabs open as `tests/chat_ui.rs` opens
//! them, on a recording host with a fake connection seam, on a model seeded
//! connected. No daemon, no real window.
//!
//! The kit's `Textarea` takes no element id of its own, so the composer's
//! frame carries [`COMPOSER_INPUT_ID`] and the box is the one multi-line text
//! field inside it.
//!
//! Kit names are imported one by one: with `test-support` on, a glob import
//! would bring in GPUI's `test` attribute and shadow the built-in `#[test]`.

mod common;

use std::rc::Rc;

use chrono::Utc;
use common::chat::{message, turn_in_progress, FakeChat};
use common::page::choose_in_menu;
use common::programs::programs_with_modes;
use common::steps::{click, disabled, frame, label_of, name_of, type_into, with_window};
use common::ui::{agent, fake_connection, open_shell_options};
use gpui_kit::base::Root;
use gpui_kit::component::input::{InputEvent, Textarea, TextareaState};
use gpui_kit::test::{ElementSnapshot, TestWindowExt as _};
use gpui_kit::{
    div, px, size, AppContext as _, Bounds, Context, Entity, IntoElement, ParentElement as _,
    Pixels, Point, Render, Role, Styled as _, Subscription, TestAppContext, Window, WindowBounds,
    WindowHandle, WindowOptions,
};
use smithagents_app::chat_vm::STILL_WORKING;
use smithagents_app::link::LinkError;
use smithagents_app::model::{Action, Connection, ShellModel};
use smithagents_app::shell::{Shell, ShellOptions};
use smithagents_app::tabs::SharedHost;
use smithagents_app::views::chat::{
    CHAT_NOTICE_LINE_ID, COMPOSER_INPUT_ID, COMPOSER_MODE_ID, COMPOSER_PROGRAM_ID, SEND_ID,
};
use smithagents_center_host::{CenterTabHost, RecordingHost};
use smithagents_client::{ClientError, ReplyChunk};
use smithagents_core::agent::{
    Agent, AgentProgram, AgentState, Role as MessageRole, TurnMode, MODE_UNAVAILABLE,
};
use smithagents_core::event::{Event, EventKind};
use smithagents_core::ids::{AgentId, IntentId};
use smithagents_core::sandbox::{AgentSandbox, SandboxKind};

/// A shell with the fake chat.
struct Chat {
    window: WindowHandle<Root>,
    shell: Entity<Shell>,
    fake: Rc<FakeChat>,
}

/// Opens the shell on a model seeded connected with `agents`, and draws a
/// frame.
fn open(cx: &mut TestAppContext, agents: &[Agent], fake: Rc<FakeChat>) -> Chat {
    let mut model = ShellModel::new();
    model.apply(Action::Snapshot {
        agents: agents.to_vec(),
        repos: vec![],
        latest_seq: 1,
    });
    model.apply(Action::ConnectionChanged(Connection::Connected));
    let host = SharedHost::new(RecordingHost::default());
    let options = ShellOptions {
        model,
        tab_host: Some(Box::new(move |_: &mut gpui_kit::App| {
            Box::new(host) as Box<dyn CenterTabHost>
        })),
        connection_info: Some(fake_connection()),
        chat_commands: Some(fake.clone()),
        ..Default::default()
    };
    let (window, shell) = open_shell_options(cx, options, (1200., 800.));
    frame(cx, window);
    Chat {
        window,
        shell,
        fake,
    }
}

/// A shell with `earth`'s tab open on an empty transcript, read.
fn reading(cx: &mut TestAppContext, earth: &Agent) -> Chat {
    let h = open(cx, std::slice::from_ref(earth), FakeChat::new());
    h.open_tab(cx, earth.id);
    h
}

impl Chat {
    fn act(&self, cx: &mut TestAppContext, action: Action) {
        let state = self.shell.read_with(cx, |shell, _| shell.state().clone());
        state.update(cx, |state, cx| state.dispatch(action, cx));
        frame(cx, self.window);
    }

    fn open_tab(&self, cx: &mut TestAppContext, id: AgentId) {
        self.act(cx, Action::OpenTab(id));
    }

    fn close_tab(&self, cx: &mut TestAppContext, id: AgentId) {
        self.act(cx, Action::CloseTab(id));
    }

    /// `agent` in `state`, as the daemon tells it.
    fn set_state(&self, cx: &mut TestAppContext, agent: &Agent, state: AgentState, seq: u64) {
        let mut updated = agent.clone();
        updated.state = state;
        self.act(
            cx,
            Action::Event(Event {
                seq,
                at: Utc::now(),
                kind: EventKind::AgentUpdated(updated),
            }),
        );
    }

    /// Sends `text` through the chats domain, as the composer would, and
    /// draws a frame.
    fn send(&self, cx: &mut TestAppContext, agent: AgentId, text: &str) -> bool {
        let chats = self
            .shell
            .read_with(cx, |shell, _| shell.services().chats.clone());
        let sent = chats.update(cx, |chats, cx| chats.send(agent, text.to_owned(), cx));
        frame(cx, self.window);
        sent
    }

    fn sent(&self) -> Vec<(AgentId, String)> {
        self.fake.sent()
    }

    /// The daemon's programs status, as the link hands it over: Claude Code
    /// lists every mode, agy Agent alone.
    fn load_programs(&self, cx: &mut TestAppContext) {
        self.act(cx, Action::ProgramsLoaded(programs_with_modes()));
    }

    /// Gives `agent`'s box the focus as the kit does, without a click that
    /// would place the caret.
    fn focus_box(&self, cx: &mut TestAppContext, agent: AgentId) {
        let composer = self
            .shell
            .read_with(cx, |shell, cx| {
                let center = shell.center_panel().read(cx);
                center
                    .chat(agent)
                    .map(|chat| chat.read(cx).composer().clone())
            })
            .unwrap_or_else(|| panic!("the open tab has no chat view"));
        with_window(cx, self.window, |window, cx| {
            composer.update(cx, |state, cx| state.focus(window, cx));
        });
        frame(cx, self.window);
    }
}

/// Presses `key` in the window, then lets what it started run.
fn press(cx: &mut TestAppContext, window: WindowHandle<Root>, key: &str) {
    with_window(cx, window, |window, cx| window.press(key, cx));
    frame(cx, window);
}

/// Types `text` where the focus is, after what is there.
fn input(cx: &mut TestAppContext, window: WindowHandle<Root>, text: &str) {
    with_window(cx, window, |window, cx| window.input(text, cx));
    frame(cx, window);
}

/// The composer's box as drawn: the one multi-line text field in its frame.
fn field(cx: &mut TestAppContext, window: WindowHandle<Root>) -> ElementSnapshot {
    with_window(cx, window, |window, _| {
        let mut fields = window
            .within(COMPOSER_INPUT_ID)
            .find_all_by_role(Role::MultilineTextInput);
        assert_eq!(fields.len(), 1, "the composer has one text field");
        fields
            .pop()
            .unwrap_or_else(|| panic!("the composer has no text field"))
    })
}

/// What the composer's box holds.
fn box_text(cx: &mut TestAppContext, window: WindowHandle<Root>) -> String {
    field(cx, window).value().unwrap_or_default().to_owned()
}

/// The box's height on screen.
fn box_height(cx: &mut TestAppContext, window: WindowHandle<Root>) -> Pixels {
    field(cx, window).bounds().size.height
}

/// Types `text` into the composer's box and checks it reads back.
fn type_text(cx: &mut TestAppContext, window: WindowHandle<Root>, text: &str) {
    type_into(cx, window, COMPOSER_INPUT_ID, text);
    assert_eq!(box_text(cx, window), text, "the box holds what was typed");
}

fn sent(agent: AgentId, text: &str) -> Vec<(AgentId, String)> {
    vec![(agent, text.to_owned())]
}

/// Whether a menu is open.
fn menu_open(cx: &mut TestAppContext, window: WindowHandle<Root>) -> bool {
    with_window(cx, window, |window, _| {
        window.try_find("popup-menu").is_some()
    })
}

/// The open menu's items, top to bottom: each one's name and what it says it
/// does.
fn menu_items(cx: &mut TestAppContext, window: WindowHandle<Root>) -> Vec<(String, String)> {
    with_window(cx, window, |window, _| {
        window
            .within("popup-menu")
            .find_all_by_role(Role::Group)
            .into_iter()
            .map(|item| {
                (
                    item.label().unwrap_or_default().to_owned(),
                    item.description().unwrap_or_default().to_owned(),
                )
            })
            .collect()
    })
}

fn item(label: &str, meaning: &str) -> (String, String) {
    (label.to_owned(), meaning.to_owned())
}

/// Whether each of the open menu's items is checked, top to bottom.
fn menu_checks(cx: &mut TestAppContext, window: WindowHandle<Root>) -> Vec<Option<bool>> {
    with_window(cx, window, |window, _| {
        window
            .within("popup-menu")
            .find_all_by_role(Role::MenuItem)
            .into_iter()
            .map(|item| item.checked())
            .collect()
    })
}

/// The mode the composer shows, and whether it is the only one offered.
fn mode_shown(cx: &mut TestAppContext, window: WindowHandle<Root>) -> (Option<String>, bool) {
    (
        label_of(cx, window, COMPOSER_MODE_ID),
        disabled(cx, window, COMPOSER_MODE_ID),
    )
}

/// What the daemon answers a message in a mode its agent's sandbox cannot
/// run, with the daemon's own sentence.
fn mode_unavailable() -> LinkError {
    LinkError::Client(ClientError::Api {
        status: 409,
        code: "mode_unavailable".to_owned(),
        message: MODE_UNAVAILABLE.to_owned(),
    })
}

#[gpui_kit::test]
fn the_composer_says_message_name(cx: &mut TestAppContext) {
    let earth = agent("Earth");
    let h = reading(cx, &earth);
    assert_eq!(field(cx, h.window).placeholder(), Some("Message Earth"));
}

#[gpui_kit::test]
fn the_composer_names_the_agent_s_program(cx: &mut TestAppContext) {
    let earth = agent("Earth");
    let h = reading(cx, &earth);
    assert_eq!(
        label_of(cx, h.window, COMPOSER_PROGRAM_ID).as_deref(),
        Some("Claude Code")
    );
}

#[gpui_kit::test]
fn enter_sends_and_empties_the_box(cx: &mut TestAppContext) {
    let earth = agent("Earth");
    let h = reading(cx, &earth);
    let _reply = h.fake.reply();
    type_text(cx, h.window, "hello");
    press(cx, h.window, "enter");
    assert_eq!(h.sent(), sent(earth.id, "hello"));
    assert_eq!(box_text(cx, h.window), "");
}

#[gpui_kit::test]
fn shift_enter_makes_a_new_line_and_sends_nothing(cx: &mut TestAppContext) {
    let earth = agent("Earth");
    let h = reading(cx, &earth);
    let _reply = h.fake.reply();
    type_text(cx, h.window, "a");
    press(cx, h.window, "shift-enter");
    input(cx, h.window, "b");
    assert_eq!(box_text(cx, h.window), "a\nb");
    assert_eq!(h.sent(), Vec::new());
}

#[gpui_kit::test]
fn cmd_enter_sends(cx: &mut TestAppContext) {
    let earth = agent("Earth");
    let h = reading(cx, &earth);
    let _reply = h.fake.reply();
    type_text(cx, h.window, "hello");
    press(cx, h.window, "secondary-enter");
    assert_eq!(h.sent(), sent(earth.id, "hello"));
    assert_eq!(box_text(cx, h.window), "");
}

#[gpui_kit::test]
fn enter_on_an_empty_or_blank_box_sends_nothing(cx: &mut TestAppContext) {
    let earth = agent("Earth");
    let h = reading(cx, &earth);
    let _reply = h.fake.reply();
    type_text(cx, h.window, "");
    press(cx, h.window, "enter");
    assert_eq!(h.sent(), Vec::new(), "an empty box");
    assert_eq!(box_text(cx, h.window), "");

    type_text(cx, h.window, "   ");
    press(cx, h.window, "enter");
    assert_eq!(h.sent(), Vec::new(), "a blank box");
    assert_eq!(box_text(cx, h.window), "   ", "the box keeps what it holds");
}

#[gpui_kit::test]
fn enter_twice_quickly_sends_once(cx: &mut TestAppContext) {
    let earth = agent("Earth");
    let h = reading(cx, &earth);
    let _reply = h.fake.reply();
    let _another = h.fake.reply();
    type_text(cx, h.window, "hello");
    with_window(cx, h.window, |window, cx| {
        window.press("enter", cx);
        window.press("enter", cx);
    });
    frame(cx, h.window);
    assert_eq!(h.sent(), sent(earth.id, "hello"));
}

#[gpui_kit::test]
fn the_send_button_sends_and_is_named_send_enter(cx: &mut TestAppContext) {
    let earth = agent("Earth");
    let h = reading(cx, &earth);
    assert_eq!(
        name_of(cx, h.window, SEND_ID).as_deref(),
        Some("Send (Enter)")
    );
    let _reply = h.fake.reply();
    type_text(cx, h.window, "hello");
    click(cx, h.window, SEND_ID);
    assert_eq!(h.sent(), sent(earth.id, "hello"));
    assert_eq!(box_text(cx, h.window), "");
}

#[gpui_kit::test]
fn sending_is_off_while_a_reply_streams_and_while_the_agent_works(cx: &mut TestAppContext) {
    let earth = agent("Earth");
    let h = reading(cx, &earth);
    let reply = h.fake.reply();
    assert!(h.send(cx, earth.id, "hello"), "the first message is sent");
    type_text(cx, h.window, "more");
    assert!(disabled(cx, h.window, SEND_ID), "while the reply streams");
    press(cx, h.window, "enter");
    assert_eq!(h.sent(), sent(earth.id, "hello"), "Enter while it streams");
    assert_eq!(box_text(cx, h.window), "more");

    h.fake.store(
        earth.id,
        vec![
            message(earth.id, 1, MessageRole::User, "hello"),
            message(earth.id, 2, MessageRole::Assistant, "Hi"),
        ],
    );
    let finished = reply.unbounded_send(Ok(ReplyChunk::Finish));
    assert!(finished.is_ok(), "the reply's stream is still read");
    frame(cx, h.window);
    assert!(!disabled(cx, h.window, SEND_ID), "once the turn ended");

    h.set_state(cx, &earth, AgentState::Working, 2);
    assert!(disabled(cx, h.window, SEND_ID), "while the agent works");
    press(cx, h.window, "enter");
    assert_eq!(h.sent(), sent(earth.id, "hello"), "Enter while it works");

    // Before the first read answers.
    let mercury = agent("Mercury");
    let fake = FakeChat::new();
    fake.pause_reads();
    let h = open(cx, std::slice::from_ref(&mercury), fake);
    h.open_tab(cx, mercury.id);
    let _reply = h.fake.reply();
    type_text(cx, h.window, "hello");
    assert!(disabled(cx, h.window, SEND_ID), "before the first read");
    press(cx, h.window, "enter");
    assert_eq!(h.sent(), Vec::new(), "Enter before the first read");
    h.fake.release_reads();
    frame(cx, h.window);
    assert!(!disabled(cx, h.window, SEND_ID), "once the read answered");
}

#[gpui_kit::test]
fn a_dead_agent_s_box_sends(cx: &mut TestAppContext) {
    let mut earth = agent("Earth");
    earth.state = AgentState::Dead;
    let h = reading(cx, &earth);
    let _reply = h.fake.reply();
    type_text(cx, h.window, "hello");
    assert!(
        !disabled(cx, h.window, SEND_ID),
        "a dead agent takes a message"
    );
    press(cx, h.window, "enter");
    assert_eq!(h.sent(), sent(earth.id, "hello"));
}

#[gpui_kit::test]
fn send_is_off_while_the_app_is_not_connected(cx: &mut TestAppContext) {
    let earth = agent("Earth");
    let h = reading(cx, &earth);
    let _reply = h.fake.reply();
    type_text(cx, h.window, "hello");
    assert!(!disabled(cx, h.window, SEND_ID), "on while connected");
    // A lost link is the model's `Reconnecting`.
    h.act(cx, Action::ConnectionChanged(Connection::Reconnecting));
    assert!(disabled(cx, h.window, SEND_ID), "off once the link is lost");
    press(cx, h.window, "enter");
    assert_eq!(h.sent(), Vec::new(), "Enter while the link is lost");
    assert_eq!(box_text(cx, h.window), "hello", "the box keeps its text");
}

#[gpui_kit::test]
fn a_refused_message_comes_back_to_an_empty_box_and_the_chat_says_why(cx: &mut TestAppContext) {
    let earth = agent("Earth");
    let h = reading(cx, &earth);
    h.fake.refuse(turn_in_progress());
    type_text(cx, h.window, "hello");
    press(cx, h.window, "enter");
    assert_eq!(h.sent(), sent(earth.id, "hello"));
    assert_eq!(box_text(cx, h.window), "hello");
    assert_eq!(
        label_of(cx, h.window, CHAT_NOTICE_LINE_ID).as_deref(),
        Some(STILL_WORKING)
    );
    input(cx, h.window, "!");
    assert_eq!(
        box_text(cx, h.window),
        "hello!",
        "typing goes on after the text that came back"
    );
}

#[gpui_kit::test]
fn a_refused_message_is_added_to_new_typing(cx: &mut TestAppContext) {
    let earth = agent("Earth");
    let h = reading(cx, &earth);
    let answer = h.fake.later();
    type_text(cx, h.window, "hello");
    press(cx, h.window, "enter");
    assert_eq!(h.sent(), sent(earth.id, "hello"));
    assert_eq!(box_text(cx, h.window), "", "the sent text left the box");

    type_text(cx, h.window, "new");
    let refused = answer.send(Err(turn_in_progress()));
    assert!(refused.is_ok(), "the send still waits for its answer");
    frame(cx, h.window);
    assert_eq!(box_text(cx, h.window), "new\nhello");
    input(cx, h.window, "!");
    assert_eq!(
        box_text(cx, h.window),
        "new!\nhello",
        "typing goes on where it was"
    );
}

#[gpui_kit::test]
fn each_tab_keeps_its_own_draft(cx: &mut TestAppContext) {
    let (earth, mercury) = (agent("Earth"), agent("Mercury"));
    let h = open(cx, &[earth.clone(), mercury.clone()], FakeChat::new());
    h.open_tab(cx, earth.id);
    type_text(cx, h.window, "to Earth");
    h.open_tab(cx, mercury.id);
    assert_eq!(box_text(cx, h.window), "", "Mercury's box starts empty");
    type_text(cx, h.window, "to Mercury");

    h.open_tab(cx, earth.id);
    assert_eq!(box_text(cx, h.window), "to Earth");
    h.open_tab(cx, mercury.id);
    assert_eq!(box_text(cx, h.window), "to Mercury");
}

#[gpui_kit::test]
fn a_closed_tab_s_draft_comes_back_when_it_opens_again(cx: &mut TestAppContext) {
    let earth = agent("Earth");
    let h = reading(cx, &earth);
    type_text(cx, h.window, "half");
    h.close_tab(cx, earth.id);
    h.open_tab(cx, earth.id);
    assert_eq!(box_text(cx, h.window), "half");
    h.focus_box(cx, earth.id);
    input(cx, h.window, "!");
    assert_eq!(
        box_text(cx, h.window),
        "half!",
        "typing goes on after the draft"
    );
}

#[gpui_kit::test]
fn a_tab_closed_during_an_unanswered_send_gives_the_text_back_on_the_next_open(
    cx: &mut TestAppContext,
) {
    let earth = agent("Earth");
    let h = reading(cx, &earth);
    let _answer = h.fake.later();
    assert!(h.send(cx, earth.id, "hello"), "the message is sent");
    type_text(cx, h.window, "more");
    h.close_tab(cx, earth.id);
    h.open_tab(cx, earth.id);
    assert_eq!(box_text(cx, h.window), "hello\nmore");
}

#[gpui_kit::test]
fn the_box_grows_to_eight_rows_then_stops(cx: &mut TestAppContext) {
    let earth = agent("Earth");
    let h = reading(cx, &earth);
    let mut height = |lines: usize| {
        let text = (1..=lines)
            .map(|line| format!("line {line}"))
            .collect::<Vec<_>>()
            .join("\n");
        type_text(cx, h.window, &text);
        box_height(cx, h.window)
    };
    let (one, three, eight, twelve) = (height(1), height(3), height(8), height(12));
    assert!(
        three > one,
        "3 lines ({three:?}) are taller than 1 ({one:?})"
    );
    assert!(
        eight > three,
        "8 lines ({eight:?}) are taller than 3 ({three:?})"
    );
    assert_eq!(twelve, eight, "12 lines are as tall as 8");
}

/// A bare box with `submit_on_enter`, and the Enters it reported.
struct Probe {
    state: Entity<TextareaState>,
    enters: Vec<(bool, bool)>,
    _enters: Subscription,
}

impl Render for Probe {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .p_4()
            .child(Textarea::new(&self.state).w_full())
    }
}

#[gpui_kit::test]
fn submit_on_enter_is_still_honoured_by_the_kit(cx: &mut TestAppContext) {
    let opened = cx.update(|cx| {
        gpui_kit::init(cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds {
                origin: Point::default(),
                size: size(px(480.), px(240.)),
            })),
            ..Default::default()
        };
        gpui_kit::open_window(options, cx, |window, cx| {
            cx.new(|cx| {
                let state = cx.new(|cx| TextareaState::new(window, cx).submit_on_enter(true));
                let enters = cx.subscribe(&state, |this: &mut Probe, _, event, _| {
                    if let InputEvent::PressEnter { secondary, shift } = event {
                        this.enters.push((*secondary, *shift));
                    }
                });
                Probe {
                    state,
                    enters: Vec::new(),
                    _enters: enters,
                }
            })
        })
    });
    let (window, probe) = opened.unwrap_or_else(|e| panic!("the probe's window: {e}"));
    let window = window
        .downcast::<Root>()
        .unwrap_or_else(|| panic!("the probe's window has no root"));
    let state = probe.read_with(cx, |probe, _| probe.state.clone());
    let target = ("input", state.entity_id());
    with_window(cx, window, |window, cx| {
        window.click(target, cx);
        window.input("a", cx);
        window.press("enter", cx);
    });
    frame(cx, window);
    let value = state.read_with(cx, |state, _| state.value().to_string());
    assert_eq!(value, "a", "Enter inserts no line");
    let enters = probe.read_with(cx, |probe, _| probe.enters.clone());
    assert_eq!(enters, vec![(false, false)], "Enter is reported unshifted");

    press(cx, window, "shift-enter");
    let value = state.read_with(cx, |state, _| state.value().to_string());
    assert_eq!(value, "a\n", "Shift+Enter inserts a line");
    let enters = probe.read_with(cx, |probe, _| probe.enters.clone());
    assert_eq!(
        enters,
        vec![(false, false), (false, true)],
        "Shift+Enter is still reported, shifted"
    );
}

#[gpui_kit::test]
fn the_mode_dropdown_opens_on_ask_and_sends_the_chosen_mode(cx: &mut TestAppContext) {
    let earth = agent("Earth");
    let h = reading(cx, &earth);
    assert_eq!(
        mode_shown(cx, h.window),
        (Some("Agent".to_owned()), true),
        "before the programs status, Agent alone"
    );
    h.load_programs(cx);
    assert_eq!(mode_shown(cx, h.window), (Some("Ask".to_owned()), false));

    assert!(!menu_open(cx, h.window), "a menu open before the click");
    click(cx, h.window, COMPOSER_MODE_ID);
    assert!(menu_open(cx, h.window), "the click opened no menu");
    assert_eq!(
        menu_items(cx, h.window),
        [
            item("Ask", "Answers without changing files"),
            item("Plan", "Writes a plan without changing files"),
            item("Agent", "Works in this agent's folder"),
        ]
    );
    assert_eq!(menu_checks(cx, h.window), [Some(true), None, None]);
    choose_in_menu(cx, h.window, "Plan");
    assert_eq!(mode_shown(cx, h.window), (Some("Plan".to_owned()), false));
    click(cx, h.window, COMPOSER_MODE_ID);
    assert_eq!(
        menu_checks(cx, h.window),
        [None, Some(true), None],
        "the menu opened again checks the mode chosen"
    );
    choose_in_menu(cx, h.window, "Plan");

    let _reply = h.fake.reply();
    type_text(cx, h.window, "hello");
    press(cx, h.window, "enter");
    assert_eq!(h.sent(), sent(earth.id, "hello"));
    assert_eq!(h.fake.sent_modes(), [TurnMode::Plan]);
}

#[gpui_kit::test]
fn an_intent_s_agent_opens_on_agent(cx: &mut TestAppContext) {
    let earth = Agent {
        intent_id: Some(IntentId::new()),
        ..agent("Earth")
    };
    let h = reading(cx, &earth);
    h.load_programs(cx);
    assert_eq!(mode_shown(cx, h.window), (Some("Agent".to_owned()), false));
}

#[gpui_kit::test]
fn an_agy_agent_s_mode_is_agent_and_cannot_change(cx: &mut TestAppContext) {
    let mercury = Agent {
        program: AgentProgram::Agy,
        ..agent("Mercury")
    };
    let h = reading(cx, &mercury);
    h.load_programs(cx);
    assert_eq!(mode_shown(cx, h.window), (Some("Agent".to_owned()), true));
    click(cx, h.window, COMPOSER_MODE_ID);
    assert!(
        !menu_open(cx, h.window),
        "the disabled mode button opened its menu"
    );
}

#[gpui_kit::test]
fn a_strands_box_agent_offers_agent_only(cx: &mut TestAppContext) {
    let venus = Agent {
        sandbox: Some(AgentSandbox {
            provider: SandboxKind::StrandsBox,
            policy: None,
        }),
        ..agent("Venus")
    };
    let h = reading(cx, &venus);
    h.load_programs(cx);
    assert_eq!(mode_shown(cx, h.window), (Some("Agent".to_owned()), true));
    click(cx, h.window, COMPOSER_MODE_ID);
    assert!(
        !menu_open(cx, h.window),
        "the disabled mode button opened its menu"
    );
}

#[gpui_kit::test]
fn a_refused_mode_says_the_daemon_s_sentence(cx: &mut TestAppContext) {
    let earth = agent("Earth");
    let h = reading(cx, &earth);
    h.load_programs(cx);
    h.fake.refuse(mode_unavailable());
    type_text(cx, h.window, "hello");
    press(cx, h.window, "enter");
    assert_eq!(h.fake.sent_modes(), [TurnMode::Ask], "the mode shown");
    assert_eq!(
        label_of(cx, h.window, CHAT_NOTICE_LINE_ID).as_deref(),
        Some(MODE_UNAVAILABLE)
    );
    assert_eq!(box_text(cx, h.window), "hello");
}
