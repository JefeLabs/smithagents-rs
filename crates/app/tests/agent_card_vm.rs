//! The card that shows while the pointer rests on an agent (`agent_card_vm`):
//! the intent's title and description, else the agent's name and state, then
//! the runtime, program, model, thinking and folder it runs with, the model
//! and thinking read as the chat's header reads them. Pure: no window.

mod common;

use common::intents::intent;
use common::ui::agent;
use smithagents_app::agent_card_vm::{agent_card, AgentCardVm};
use smithagents_app::chat_vm::header_detail;
use smithagents_core::agent::{AgentProgram, AgentState, Effort, Isolation};
use smithagents_core::intent::{AgentDefaults, Intent, IntentState, Phase, ProgramDefaults};

/// An intent titled `title` whose current behaviour is `description`.
fn intent_with(title: &str, description: &str) -> Intent {
    let mut intent = intent("fix-login", IntentState::Sent, Phase::Review);
    intent.content.title = title.to_owned();
    intent.content.current_behavior = description.to_owned();
    intent
}

/// Defaults that give Claude Code `model` and `effort`.
fn defaults_with(model: Option<&str>, effort: Option<Effort>) -> AgentDefaults {
    let mut defaults = AgentDefaults::default();
    defaults.programs.claude_code = ProgramDefaults {
        model: model.map(str::to_owned),
        effort,
    };
    defaults
}

fn labels(card: &AgentCardVm) -> Vec<&'static str> {
    card.details.iter().map(|(label, _)| *label).collect()
}

fn value<'a>(card: &'a AgentCardVm, label: &str) -> Option<&'a str> {
    card.details
        .iter()
        .find(|(shown, _)| *shown == label)
        .map(|(_, value)| value.as_str())
}

#[test]
fn a_card_with_an_intent_shows_its_title_and_description() {
    let login = intent_with(
        "Fix the\nlogin\ttimeout",
        "Users on slow connections\nsee \"session expired\".\n\n\u{200B}",
    );
    let mut mercury = agent("Mercury");
    mercury.intent_id = Some(login.id);
    let defaults = defaults_with(Some("opus-test"), Some(Effort::High));
    let card = agent_card(&mercury, Some(&login), "Studio", Some(&defaults));
    assert_eq!(card.heading, "Fix the login timeout", "one clean line");
    assert_eq!(
        card.body, "Users on slow connections see \"session expired\".",
        "the description as plain text"
    );
    assert_eq!(
        labels(&card),
        ["Runtime", "Program", "Model", "Thinking", "Folder"]
    );
    assert_eq!(
        card.details,
        [
            ("Runtime", "Studio".to_owned()),
            ("Program", "Claude Code".to_owned()),
            ("Model", "opus-test".to_owned()),
            ("Thinking", "high".to_owned()),
            ("Folder", "Worktree · agent/Mercury".to_owned()),
        ]
    );
}

#[test]
fn a_card_s_description_is_plain_text() {
    // As the Intents pane draws it: a heading, a list item with emphasis and
    // a link, and code in a fence, all without their marks.
    let login = intent_with(
        "Fix the login timeout",
        "# Heading\r\n\n- **bold** [text](https://example.test)\n```sh\n`code`\n```",
    );
    let mut mercury = agent("Mercury");
    mercury.intent_id = Some(login.id);
    let card = agent_card(&mercury, Some(&login), "Studio", None);
    assert_eq!(card.body, "Heading bold text code");
}

#[test]
fn a_blank_title_is_no_title() {
    // Drawn as the row draws it: the name, no agent line, then the
    // description, else the state's words.
    let blank = intent_with(" \n\u{200B}\t", "Users wait.");
    let mut mercury = agent("Mercury");
    mercury.intent_id = Some(blank.id);
    mercury.state = AgentState::Working;
    let card = agent_card(&mercury, Some(&blank), "Studio", None);
    assert_eq!(card.heading, "Mercury");
    assert_eq!(card.agent_line, None, "the heading names the agent already");
    assert_eq!(card.body, "Users wait.");

    let mut nothing = intent_with(" ", " ");
    nothing.seed.text = " ".to_owned();
    let card = agent_card(&mercury, Some(&nothing), "Studio", None);
    assert_eq!(
        (card.heading.as_str(), card.agent_line, card.body.as_str()),
        ("Mercury", None, "working")
    );
}

#[test]
fn a_blank_description_under_a_title_is_left_empty() {
    // The agent line says the state already.
    let mut login = intent_with("Fix the login timeout", " \n ");
    login.seed.text = "\t".to_owned();
    let mut mercury = agent("Mercury");
    mercury.intent_id = Some(login.id);
    mercury.state = AgentState::Working;
    let card = agent_card(&mercury, Some(&login), "Studio", None);
    assert_eq!(card.agent_line.as_deref(), Some("Mercury · working"));
    assert_eq!(card.body, "");
}

#[test]
fn a_card_with_an_intent_names_the_agent_and_its_state() {
    let login = intent_with("Fix the login timeout", "Users wait.");
    let mut mercury = agent("Mercury");
    mercury.intent_id = Some(login.id);
    mercury.state = AgentState::Working;
    let card = agent_card(&mercury, Some(&login), "Studio", None);
    assert_eq!(card.agent_line.as_deref(), Some("Mercury · working"));
    mercury.state = AgentState::Dead;
    let card = agent_card(&mercury, Some(&login), "Studio", None);
    assert_eq!(
        card.agent_line.as_deref(),
        Some("Mercury · stopped unexpectedly")
    );
}

#[test]
fn a_card_s_debug_never_prints_the_intent_s_words() {
    // An intent's branch is `intent/<slug of the title>`, and an unnamed SSH
    // runtime is named by its destination: neither is printed.
    let login = intent_with("Invented title", "Invented description");
    let mut mercury = agent("Mercury");
    mercury.intent_id = Some(login.id);
    mercury.branch = Some("intent/invented-slug".to_owned());
    let card = agent_card(&mercury, Some(&login), "someone@invented.test", None);
    let debug = format!("{card:?}");
    for word in [
        "Invented",
        "title",
        "description",
        "invented-slug",
        "someone@invented.test",
    ] {
        assert!(!debug.contains(word), "{word:?} in {debug}");
    }
    assert!(debug.contains("Mercury"), "{debug}");
    assert!(debug.contains("Folder"), "the labels are printed: {debug}");
}

#[test]
fn a_blank_current_behaviour_falls_back_to_the_seed_text() {
    let mut login = intent_with("Fix the login timeout", "  \n\t ");
    login.seed.text = "Make the login\nwait longer".to_owned();
    let mut mercury = agent("Mercury");
    mercury.intent_id = Some(login.id);
    let card = agent_card(&mercury, Some(&login), "Studio", None);
    assert_eq!(card.body, "Make the login wait longer");
}

#[test]
fn a_card_without_an_intent_shows_the_name_and_state() {
    let mut mercury = agent("Mercury");
    mercury.state = AgentState::Working;
    let card = agent_card(&mercury, None, "Studio", None);
    assert_eq!(card.heading, "Mercury");
    assert_eq!(card.body, "working");
    assert_eq!(card.agent_line, None, "the heading and body say it already");
    assert_eq!(labels(&card), ["Runtime", "Program", "Folder"]);
}

#[test]
fn a_detail_without_a_value_is_left_out() {
    let mercury = agent("Mercury");
    let none_set = defaults_with(None, None);
    for defaults in [None, Some(&none_set)] {
        let card = agent_card(&mercury, None, "Studio", defaults);
        assert_eq!(labels(&card), ["Runtime", "Program", "Folder"]);
    }
    let only_thinking = defaults_with(None, Some(Effort::Max));
    let card = agent_card(&mercury, None, "Studio", Some(&only_thinking));
    assert_eq!(labels(&card), ["Runtime", "Program", "Thinking", "Folder"]);

    let card = agent_card(&mercury, None, " ", None);
    assert_eq!(labels(&card), ["Program", "Folder"], "no runtime name");

    // The folder's branch is left out when the agent has none.
    let mut plain = agent("Mars");
    plain.isolation = Isolation::Folder;
    plain.branch = None;
    let card = agent_card(&plain, None, "Studio", None);
    assert_eq!(value(&card, "Folder"), Some("Folder"));
    let mut boxed = agent("Venus");
    boxed.isolation = Isolation::Container;
    let card = agent_card(&boxed, None, "Studio", None);
    assert_eq!(value(&card, "Folder"), Some("Container · agent/Venus"));
}

#[test]
fn the_card_and_the_header_agree() {
    let mut mars = agent("Mars");
    mars.program = AgentProgram::Agy;
    let mut cases = vec![
        defaults_with(Some("opus-test"), Some(Effort::High)),
        defaults_with(Some("opus-test"), None),
        defaults_with(None, Some(Effort::Low)),
        defaults_with(None, None),
    ];
    let mut agy = defaults_with(Some("opus-test"), Some(Effort::High));
    agy.programs.agy = ProgramDefaults {
        model: Some("gemini-test".to_owned()),
        effort: Some(Effort::Medium),
    };
    cases.push(agy);
    for defaults in cases.iter().map(Some).chain([None]) {
        for one in [&agent("Earth"), &mars] {
            let card = agent_card(one, None, "Studio", defaults);
            let mut parts: Vec<String> = value(&card, "Program")
                .map(str::to_owned)
                .into_iter()
                .collect();
            parts.extend(value(&card, "Model").map(str::to_owned));
            parts.extend(value(&card, "Thinking").map(|effort| format!("thinking {effort}")));
            assert_eq!(
                parts.join(" · "),
                header_detail(one, defaults),
                "{defaults:?}"
            );
        }
    }
}
