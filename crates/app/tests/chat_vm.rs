//! The chat's transcript and its texts (`chat_vm`): which stored messages
//! are drawn while the chat's own reply streams beside them, how a turn of
//! the chat is settled by a read, the `seq` up to which the transcript holds
//! every message, and the sentences the chat says. Pure, but for one
//! headless parse of the person's own markdown (`#[gpui_kit::test]`).
//!
//! Kit names are imported one by one: with `test-support` on, a glob import
//! would bring in GPUI's `test` attribute and shadow the built-in `#[test]`.

mod common;

use common::chat::{message, message_as};
use common::ui::agent;
use gpui_kit::component::text::TextViewState;
use gpui_kit::{AppContext as _, TestAppContext};
use smithagents_app::chat_vm::{
    empty_lines, given_back, header_detail, mine_markdown, mode_label, mode_meaning, offered_modes,
    opening_mode, placeholder, send_allowed, status_sentence, ChatItem, Settled, Transcript, LOST,
    NO_ANSWER, SEND_LABEL, STILL_WORKING, WORKING,
};
use smithagents_core::agent::{
    Agent, AgentProgram, AgentState, ChatMessage, Effort, Isolation, Role, TurnMode,
};
use smithagents_core::ids::{AgentId, IntentId};
use smithagents_core::intent::{AgentDefaults, ProgramDefaults};
use smithagents_core::program::ProgramsStatus;
use smithagents_core::sandbox::{AgentSandbox, SandboxKind};

fn user(seq: u64, text: &str) -> ChatMessage {
    message(AgentId::new(), seq, Role::User, text)
}

fn reply(seq: u64, text: &str) -> ChatMessage {
    message(AgentId::new(), seq, Role::Assistant, text)
}

fn tool(seq: u64) -> ChatMessage {
    message(AgentId::new(), seq, Role::Tool, "Read src/lib.rs")
}

fn mine(seq: u64, text: &str) -> ChatItem<'_> {
    ChatItem::Mine {
        seq: Some(seq),
        text,
    }
}

fn pending(text: &str) -> ChatItem<'_> {
    ChatItem::Mine { seq: None, text }
}

fn stored(seq: u64, text: &str) -> ChatItem<'_> {
    ChatItem::Reply { seq, text }
}

fn live(text: &str) -> ChatItem<'_> {
    ChatItem::Live { text }
}

/// A transcript whose turn sent `text` and got no answer: its stream never
/// opened.
fn unanswered(text: &str) -> Transcript {
    let mut transcript = Transcript::default();
    transcript.begin_turn(text.to_owned());
    transcript.stream_ended();
    transcript
}

#[test]
fn the_transcript_orders_by_seq_and_keeps_each_message_once() {
    let mut transcript = Transcript::default();
    transcript.take(vec![user(3, "three")]);
    transcript.take(vec![user(1, "one")]);
    transcript.take(vec![reply(2, "two")]);
    assert_eq!(transcript.take(vec![reply(2, "two")]), Vec::<u64>::new());
    assert_eq!(
        transcript.items(),
        vec![mine(1, "one"), stored(2, "two"), mine(3, "three")]
    );

    let read = vec![
        user(1, "one"),
        reply(2, "two"),
        user(3, "three"),
        reply(4, "four"),
    ];
    assert_eq!(transcript.take_read(0, read), vec![4]);
    assert_eq!(
        transcript.items(),
        vec![
            mine(1, "one"),
            stored(2, "two"),
            mine(3, "three"),
            stored(4, "four"),
        ]
    );
}

#[test]
fn whole_through_follows_reads_and_events_with_no_gap() {
    let mut transcript = Transcript::default();
    assert_eq!(transcript.whole_through(), 0);
    // A first read failed, then an event came.
    transcript.take(vec![reply(7, "seven")]);
    assert_eq!(transcript.whole_through(), 0);

    let first = (1..=7).map(|seq| reply(seq, "text")).collect();
    transcript.take_read(0, first);
    assert_eq!(transcript.whole_through(), 7);
    transcript.take(vec![reply(8, "eight")]);
    assert_eq!(transcript.whole_through(), 8);
    // A gap: 9 has not come.
    transcript.take(vec![reply(10, "ten")]);
    assert_eq!(transcript.whole_through(), 8);
    // The read fills the gap and the mark rises over the held 10.
    transcript.take_read(8, vec![reply(9, "nine")]);
    assert_eq!(transcript.whole_through(), 10);
    transcript.take_read(10, Vec::new());
    assert_eq!(transcript.whole_through(), 10);

    let mut tail = Transcript::default();
    tail.take_tail((901..=1000).map(|seq| reply(seq, "text")).collect());
    assert_eq!(tail.whole_through(), 1000);

    // The agent's first message, taken by an event, is held whole.
    let mut first = Transcript::default();
    first.take(vec![reply(1, "one")]);
    assert_eq!(first.whole_through(), 1);

    // The tail rises over what events brought while it was read.
    let mut tail = Transcript::default();
    tail.take(vec![reply(1001, "text")]);
    tail.take_tail((901..=1000).map(|seq| reply(seq, "text")).collect());
    assert_eq!(tail.whole_through(), 1001);

    // A tail never lowers the mark.
    let mut read = Transcript::default();
    read.take_read(10, Vec::new());
    read.take_tail(vec![reply(3, "text"), reply(4, "text")]);
    assert_eq!(read.whole_through(), 10);
}

#[test]
fn a_claimed_message_is_noted() {
    let mut transcript = Transcript::default();
    transcript.begin_turn("hi".to_owned());
    assert_eq!(transcript.pending_text(), Some("hi"));
    assert_eq!(transcript.claimed(), None);

    transcript.take(vec![user(3, "hi")]);
    assert_eq!(transcript.pending_text(), None);
    assert_eq!(transcript.claimed(), Some(3));
}

#[test]
fn only_a_send_never_taken_is_unsettled() {
    let mut never_opened = Transcript::default();
    never_opened.begin_turn("hi".to_owned());
    assert_eq!(never_opened.unsettled_text(), Some("hi"));
    never_opened.stream_ended();
    assert_eq!(never_opened.unsettled_text(), Some("hi"));

    let mut opened = Transcript::default();
    opened.begin_turn("hi".to_owned());
    opened.stream_opened();
    assert_eq!(opened.unsettled_text(), None);

    let mut seen = Transcript::default();
    seen.begin_turn("hi".to_owned());
    seen.take(vec![user(3, "hi")]);
    assert_eq!(seen.unsettled_text(), None);
}

#[test]
fn tool_messages_are_held_but_are_no_item() {
    let mut transcript = Transcript::default();
    transcript.take(vec![user(1, "look"), tool(2)]);
    assert_eq!(transcript.items(), vec![mine(1, "look")]);
    assert_eq!(transcript.last_seq(), 2);

    transcript.begin_turn("hi".to_owned());
    transcript.take(vec![user(3, "hi"), reply(4, "Looking."), tool(5)]);
    assert_eq!(transcript.held(), vec![4]);
}

#[test]
fn a_sent_message_shows_as_mine_until_the_stored_one_comes() {
    let mut transcript = Transcript::default();
    transcript.take_read(0, vec![user(1, "before"), reply(2, "an answer")]);
    transcript.begin_turn("hi".to_owned());
    assert_eq!(
        transcript.items(),
        vec![
            mine(1, "before"),
            stored(2, "an answer"),
            pending("hi"),
            live("")
        ]
    );

    transcript.take(vec![user(3, "hi")]);
    assert_eq!(
        transcript.items(),
        vec![
            mine(1, "before"),
            stored(2, "an answer"),
            mine(3, "hi"),
            live("")
        ]
    );
}

#[test]
fn a_later_user_message_with_other_text_is_not_ours() {
    let mut transcript = Transcript::default();
    transcript.begin_turn("hi".to_owned());
    transcript.take(vec![user(3, "from elsewhere")]);
    assert_eq!(
        transcript.items(),
        vec![mine(3, "from elsewhere"), pending("hi"), live("")]
    );
    assert_eq!(transcript.claimed(), None);
    assert_eq!(transcript.pending_text(), Some("hi"));
}

#[test]
fn stored_replies_of_the_running_turn_are_held_until_it_settles() {
    let mut transcript = Transcript::default();
    transcript.begin_turn("hi".to_owned());
    transcript.take(vec![user(3, "hi"), reply(4, "Hi")]);
    assert_eq!(transcript.items(), vec![mine(3, "hi"), live("")]);
    assert_eq!(transcript.held(), vec![4]);

    transcript.push_text("Hi");
    assert_eq!(transcript.items(), vec![mine(3, "hi"), live("Hi")]);

    transcript.stream_opened();
    transcript.stream_ended();
    assert!(transcript.is_settling());
    assert_eq!(transcript.items(), vec![mine(3, "hi"), live("Hi")]);

    assert_eq!(transcript.settle(), Settled::Ended);
    assert_eq!(transcript.items(), vec![mine(3, "hi"), stored(4, "Hi")]);
    assert_eq!(transcript.held(), Vec::<u64>::new());
    assert_eq!(transcript.live_text(), None);
}

#[test]
fn a_held_reply_s_text_is_read_by_its_seq() {
    let mut transcript = Transcript::default();
    transcript.begin_turn("hi".to_owned());
    transcript.take(vec![user(3, "hi"), reply(4, "Hi")]);
    assert_eq!(transcript.held(), vec![4]);
    assert_eq!(transcript.items(), vec![mine(3, "hi"), live("")]);
    assert_eq!(transcript.text(4), Some("Hi"));
    assert_eq!(transcript.text(5), None);
}

#[test]
fn a_reply_stored_before_the_user_s_own_message_is_still_held() {
    let mut transcript = Transcript::default();
    transcript.begin_turn("hi".to_owned());
    transcript.stream_opened();
    transcript.take(vec![reply(4, "Hi")]);
    assert_eq!(transcript.items(), vec![pending("hi"), live("")]);

    transcript.take(vec![user(3, "hi")]);
    transcript.push_text("Hi");
    assert_eq!(transcript.items(), vec![mine(3, "hi"), live("Hi")]);

    transcript.stream_ended();
    assert_eq!(transcript.settle(), Settled::Ended);
    assert_eq!(transcript.items(), vec![mine(3, "hi"), stored(4, "Hi")]);
}

#[test]
fn replies_from_before_the_turn_stay_drawn() {
    let mut transcript = Transcript::default();
    transcript.take_read(0, vec![user(1, "first"), reply(2, "an earlier reply")]);
    transcript.begin_turn("hi".to_owned());
    transcript.stream_opened();
    transcript.take(vec![user(3, "hi"), reply(4, "the new reply")]);
    assert_eq!(
        transcript.items(),
        vec![
            mine(1, "first"),
            stored(2, "an earlier reply"),
            mine(3, "hi"),
            live("")
        ]
    );
    assert_eq!(transcript.held(), vec![4]);
    assert_eq!(transcript.turn_after(), Some(2));
}

#[test]
fn a_refused_turn_gives_its_text_back_and_leaves_no_trace() {
    let mut transcript = Transcript::default();
    transcript.take_read(0, vec![user(1, "first"), reply(2, "an earlier reply")]);
    transcript.begin_turn("hi".to_owned());

    assert_eq!(
        transcript.refuse_turn(),
        Some(Settled::GaveBack("hi".to_owned()))
    );
    assert_eq!(
        transcript.items(),
        vec![mine(1, "first"), stored(2, "an earlier reply")]
    );
    assert!(!transcript.is_streaming());
    assert!(!transcript.is_settling());
    assert_eq!(transcript.live_text(), None);
    assert_eq!(transcript.turn_after(), None);
    assert_eq!(transcript.pending_text(), None);
    assert_eq!(transcript.unsettled_text(), None);
}

#[test]
fn an_unanswered_turn_is_settled_by_what_the_read_found() {
    let transcript = unanswered("hi");
    assert_eq!(transcript.items(), vec![pending("hi")]);
    assert!(transcript.is_settling());

    let mut found = unanswered("hi");
    found.take_read(0, vec![user(3, "hi")]);
    assert_eq!(found.settle(), Settled::Ended);
    assert_eq!(found.items(), vec![mine(3, "hi")]);

    let mut nothing = unanswered("hi");
    nothing.take_read(0, Vec::new());
    assert_eq!(nothing.settle(), Settled::GaveBack("hi".to_owned()));
    assert_eq!(nothing.items(), Vec::<ChatItem<'_>>::new());
    assert_eq!(nothing.live_text(), None);

    let mut other = unanswered("hi");
    other.take_read(0, vec![user(3, "other")]);
    assert_eq!(other.settle(), Settled::GaveBack("hi".to_owned()));
    assert_eq!(other.items(), vec![mine(3, "other")]);
}

#[test]
fn a_text_the_person_did_not_type_never_goes_back() {
    let mut refused = Transcript::default();
    refused.begin_untyped_turn("go on".to_owned());
    assert_eq!(refused.items(), vec![pending("go on"), live("")]);
    assert_eq!(refused.unsettled_text(), None, "a closing tab keeps it");
    assert_eq!(refused.refuse_turn(), Some(Settled::Dropped));
    assert_eq!(refused.items(), Vec::<ChatItem<'_>>::new());
    assert_eq!(refused.live_text(), None);

    let mut unanswered = Transcript::default();
    unanswered.begin_untyped_turn("go on".to_owned());
    unanswered.stream_ended();
    unanswered.take_read(0, Vec::new());
    assert_eq!(unanswered.settle(), Settled::Dropped);
    assert_eq!(unanswered.items(), Vec::<ChatItem<'_>>::new());

    let mut found = Transcript::default();
    found.begin_untyped_turn("go on".to_owned());
    found.stream_ended();
    found.take_read(0, vec![user(3, "go on")]);
    assert_eq!(found.settle(), Settled::Ended, "the daemon took it");
}

#[test]
fn status_sentences_follow_the_state() {
    let working = "This agent is still working. The reply will appear here when it finishes.";
    assert_eq!(status_sentence(AgentState::Working), Some(working));
    assert_eq!(status_sentence(AgentState::Quiet), Some(working));
    assert_eq!(
        status_sentence(AgentState::Waiting),
        Some("This agent is waiting for input.")
    );
    assert_eq!(
        status_sentence(AgentState::Blocked),
        Some("This agent is blocked.")
    );
    assert_eq!(
        status_sentence(AgentState::Dead),
        Some("This agent stopped unexpectedly.")
    );
    assert_eq!(
        status_sentence(AgentState::Stopped),
        Some("This agent has stopped.")
    );
    assert_eq!(status_sentence(AgentState::Idle), None);
    assert_eq!(status_sentence(AgentState::Done), None);
}

#[test]
fn the_empty_state_names_the_agent_and_its_session() {
    let mut earth = agent("Earth");
    assert_eq!(
        empty_lines(&earth),
        (
            "Say something to Earth.".to_owned(),
            "Its first message starts a session.".to_owned()
        )
    );

    earth.harness_session_id = Some("6ba214dc-1111-2222-3333-444455556666".to_owned());
    assert_eq!(
        empty_lines(&earth),
        (
            "Say something to Earth.".to_owned(),
            "This chat is session 6ba214dc; every message resumes it.".to_owned()
        )
    );
}

#[test]
fn the_header_detail_is_the_program_then_the_defaults() {
    let earth = agent("Earth");
    assert_eq!(header_detail(&earth, None), "Claude Code");
    let mut defaults = AgentDefaults::default();
    assert_eq!(header_detail(&earth, Some(&defaults)), "Claude Code");

    defaults.programs.claude_code = ProgramDefaults {
        model: Some("opus".to_owned()),
        effort: Some(Effort::High),
    };
    assert_eq!(
        header_detail(&earth, Some(&defaults)),
        "Claude Code · opus · thinking high"
    );
    // Another program's agent shows its own program's defaults.
    let mut mars = agent("Mars");
    mars.program = AgentProgram::Agy;
    assert_eq!(header_detail(&mars, Some(&defaults)), "agy");

    defaults.programs.claude_code = ProgramDefaults {
        model: None,
        effort: Some(Effort::Max),
    };
    assert_eq!(
        header_detail(&earth, Some(&defaults)),
        "Claude Code · thinking max"
    );
}

/// One program's entry of a programs status, made up: `modes` as listed, or
/// no `modes` member at all (`None`), as a daemon that lists none answers.
fn program_entry(program: &str, modes: Option<&[TurnMode]>) -> serde_json::Value {
    let mut entry = serde_json::json!({
        "program": program, "plugin_id": null, "name": program, "command": null,
        "state": "ok", "path": null, "version": null, "minimum": null,
        "installable": false, "install_url": null, "message": null, "checked_at": null
    });
    if let Some(modes) = modes {
        entry["modes"] = serde_json::to_value(modes)
            .unwrap_or_else(|e| panic!("the modes of a status entry: {e}"));
    }
    entry
}

/// A programs status with a Claude Code entry listing `claude_code`'s modes
/// and an agy entry listing Agent.
fn listing(claude_code: Option<&[TurnMode]>) -> ProgramsStatus {
    serde_json::from_value(serde_json::json!({
        "programs": [
            program_entry("claude_code", claude_code),
            program_entry("agy", Some(&[TurnMode::Agent])),
        ],
        "git": {"state": "ok", "path": null, "version": null, "message": null, "checked_at": null}
    }))
    .unwrap_or_else(|e| panic!("a programs status: {e}"))
}

fn in_sandbox(provider: SandboxKind) -> Agent {
    Agent {
        sandbox: Some(AgentSandbox {
            provider,
            policy: None,
        }),
        ..agent("Earth")
    }
}

#[test]
fn the_offered_modes_follow_the_program_and_the_sandbox() {
    use TurnMode::{Agent as Work, Ask, Plan};
    // Listed in another order, offered in the composer's.
    let three = listing(Some(&[Work, Plan, Ask]));
    let earth = agent("Earth");
    assert_eq!(offered_modes(&earth, Some(&three)), [Ask, Plan, Work]);
    let mars = Agent {
        program: AgentProgram::Agy,
        ..agent("Mars")
    };
    assert_eq!(offered_modes(&mars, Some(&three)), [Work], "agy");
    let venus = Agent {
        program: AgentProgram::Codex,
        ..agent("Venus")
    };
    assert_eq!(offered_modes(&venus, Some(&three)), [Work], "no entry");
    assert_eq!(offered_modes(&earth, None), [Work], "no status");
    assert_eq!(
        offered_modes(&earth, Some(&listing(None))),
        [Work],
        "an older daemon's entry lists no modes"
    );
    assert_eq!(
        offered_modes(&in_sandbox(SandboxKind::StrandsBox), Some(&three)),
        [Work],
        "Strands Box"
    );
    assert_eq!(
        offered_modes(&in_sandbox(SandboxKind::DockerSandboxes), Some(&three)),
        [Ask, Plan, Work],
        "Docker Sandboxes"
    );
    let in_a_container = Agent {
        isolation: Isolation::Container,
        ..agent("Mercury")
    };
    assert_eq!(
        offered_modes(&in_a_container, Some(&three)),
        [Ask, Plan, Work],
        "a container"
    );
    assert_eq!(
        offered_modes(&earth, Some(&listing(Some(&[Ask, Plan])))),
        [Ask, Plan, Work],
        "Agent is offered even when an entry leaves it out"
    );
}

#[test]
fn the_opening_mode_is_the_last_used_else_ask_for_new_agent_else_agent_for_an_intent() {
    let all = TurnMode::ALL;
    let earth = agent("Earth");
    let mercury = Agent {
        intent_id: Some(IntentId::new()),
        ..agent("Mercury")
    };
    assert_eq!(
        opening_mode(&earth, Some(TurnMode::Plan), &all),
        TurnMode::Plan
    );
    assert_eq!(opening_mode(&earth, None, &all), TurnMode::Ask);
    assert_eq!(opening_mode(&mercury, None, &all), TurnMode::Agent);
    let agent_only = [TurnMode::Agent];
    assert_eq!(
        opening_mode(&earth, Some(TurnMode::Plan), &agent_only),
        TurnMode::Agent
    );
    assert_eq!(opening_mode(&earth, None, &agent_only), TurnMode::Agent);
}

#[test]
fn the_last_user_mode_reads_the_person_s_last_stored_message() {
    let id = AgentId::new();
    let mut transcript = Transcript::default();
    transcript.take(vec![
        message_as(id, 1, "plan it", TurnMode::Plan),
        reply(2, "A plan"),
        user(3, "and now?"),
    ]);
    assert_eq!(transcript.last_user_mode(), Some(TurnMode::Agent));
    assert_eq!(transcript.mode_of(1), Some(TurnMode::Plan));
    assert_eq!(transcript.mode_of(3), None, "stored with no mode");

    let mut replies = Transcript::default();
    replies.take(vec![reply(1, "Hello"), reply(2, "Still here")]);
    assert_eq!(replies.last_user_mode(), None);
}

#[test]
fn sending_is_allowed_only_with_text_and_a_free_connected_agent() {
    assert!(!send_allowed("", false, AgentState::Idle, true));
    assert!(!send_allowed("   ", false, AgentState::Idle, true));
    assert!(!send_allowed("hi", true, AgentState::Idle, true));
    for state in [AgentState::Working, AgentState::Quiet, AgentState::Stopped] {
        assert!(!send_allowed("hi", false, state, true), "{state:?}");
    }
    assert!(!send_allowed("hi", false, AgentState::Idle, false));

    for state in [
        AgentState::Idle,
        AgentState::Done,
        AgentState::Waiting,
        AgentState::Blocked,
        AgentState::Dead,
    ] {
        assert!(send_allowed("hi", false, state, true), "{state:?}");
    }
}

#[gpui_kit::test]
fn a_user_s_line_breaks_are_kept(cx: &mut TestAppContext) {
    assert_eq!(mine_markdown("a\nb"), "a  \nb");
    assert_eq!(mine_markdown("a\n\nb"), "a\n\nb");
    let fenced = "```\nx\ny\n```";
    assert_eq!(mine_markdown(fenced), fenced);
    assert!(mine_markdown("a\n```\nx\ny\n```\nb").contains("\n```\nx\ny\n```\n"));
    // A fence opened on a list marker's line, or inside a block quote, is
    // seen, and so is its close: the lines after it keep their breaks.
    assert_eq!(
        mine_markdown("- ```\n  x\n  y\n  ```\nafter\nmore"),
        "- ```\n  x\n  y\n  ```\nafter  \nmore"
    );
    assert_eq!(
        mine_markdown("> ```\n> x\n> y\n> ```\nafter\nmore"),
        "> ```\n> x\n> y\n> ```\nafter  \nmore"
    );
    // A line's `\r` stays at its end, after the two spaces.
    assert_eq!(mine_markdown("a\r\nb"), "a  \r\nb");

    cx.update(gpui_kit::init);
    let sources = [
        ("- a\n- b", ["a", "b"]),
        ("a\n```\nx\n```", ["a", "x"]),
        ("a\n# h", ["a", "h"]),
    ];
    for (input, (source, words)) in sources.into_iter().enumerate() {
        let markdown = mine_markdown(source);
        let state = cx.update(|cx| cx.new(|cx| TextViewState::markdown(&markdown, cx)));
        cx.run_until_parked();
        let rendered = state.read_with(cx, |state, _| state.rendered_text().as_str().to_owned());
        assert!(
            words.iter().all(|word| rendered.contains(word)),
            "input {input} was not parsed"
        );
        assert!(!rendered.contains('\\'), "input {input} draws a backslash");
    }
}

#[test]
fn a_given_back_text_never_replaces_typing() {
    assert_eq!(given_back("", "hi"), "hi");
    assert_eq!(given_back("new", "hi"), "new\nhi");
}

#[test]
fn the_chat_s_fixed_words_are_these() {
    assert_eq!(WORKING, "Working…");
    assert_eq!(
        STILL_WORKING,
        "This agent is still working on the last message."
    );
    assert_eq!(LOST, "Lost the connection to the daemon.");
    assert_eq!(NO_ANSWER, "The daemon did not answer in time.");
    assert_eq!(SEND_LABEL, "Send (Enter)");
    assert_eq!(placeholder(&agent("Earth")), "Message Earth");
    let modes: Vec<(&str, &str)> = TurnMode::ALL
        .into_iter()
        .map(|mode| (mode_label(mode), mode_meaning(mode)))
        .collect();
    assert_eq!(
        modes,
        [
            ("Ask", "Answers without changing files"),
            ("Plan", "Writes a plan without changing files"),
            ("Agent", "Works in this agent's folder"),
        ]
    );
}
