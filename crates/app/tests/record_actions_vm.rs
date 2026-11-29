//! What a record's detail offers to do with it, without a window: a ticket
//! offers an intent and nothing else does (opening a record's address is the
//! detail's link, not an action); and the question asked before an intent is
//! made says, in the app's own words, whose text the ticket is and what
//! creating the intent starts. Of the record it holds only the reference,
//! cleaned as a name is (one line, every hidden character a space), and only
//! when that is a short token: a reference can be partly its author's text,
//! and a longer one could say something of its own in the app's sentence.
//! The plugin's name is the caller's, as `plugin_name` shows it.

mod common;

use common::tools::{github_status, item};
use gpui_kit::ElementId;
use serde_json::json;
use smithagents_app::record_actions_vm::{
    create_intent_question, host_action_id, host_actions, HostAction, CREATE_INTENT_CONFIRM_LABEL,
    CREATE_INTENT_LABEL, CREATE_INTENT_SILENT_TEXT, CREATE_INTENT_TITLE, INTENT_CREATED_TEXT,
    INTENT_CREATED_TITLE, MAX_REFERENCE_TOKEN_CHARS,
};
use smithagents_core::plugin::{FieldInfo, ResourceItem};

/// The declared fields of the GitHub plugin's resource `kind`.
fn fields_of(kind: &str) -> Vec<FieldInfo> {
    github_status()
        .resources
        .into_iter()
        .find(|r| r.kind == kind)
        .unwrap_or_else(|| panic!("no resource {kind}"))
        .fields
}

fn issue_fields() -> Vec<FieldInfo> {
    fields_of("issue")
}

fn pull_fields() -> Vec<FieldInfo> {
    fields_of("pull_request")
}

fn with_url(mut it: ResourceItem, url: &str) -> ResourceItem {
    it.url = Some(url.into());
    it
}

/// Issue #7 of `octo/alpha`, with its title and body.
fn issue7() -> ResourceItem {
    item(
        "github.com/octo/alpha#7",
        "Crash on save",
        json!({
            "repository": "github.com/octo/alpha",
            "reference": "#7",
            "status": "open",
            "author": "octo",
            "body": "Saving a file crashes the editor.",
        }),
    )
}

/// Pull request #7 of `octo/alpha`.
fn pull7() -> ResourceItem {
    item(
        "github.com/octo/alpha#7",
        "Fix the crash on save",
        json!({
            "repository": "github.com/octo/alpha",
            "reference": "#7",
            "status": "open",
            "author": "octo",
            "branch": "fix-save",
            "base_branch": "main",
        }),
    )
}

/// `issue7` with its `reference` field set to `value`.
fn issue7_referenced(value: serde_json::Value) -> ResourceItem {
    let mut it = issue7();
    it.fields["reference"] = value;
    it
}

/// What the question says after `<ticket>`: the same for every ticket.
const AFTER_TICKET: &str = " was written by its author on GitHub, not by you. Creating the intent \
     starts polishing: a model reads the ticket's title and body, and the repository, to draft \
     it. Nothing else starts: no agent runs until you start one.";

#[test]
fn a_ticket_offers_an_intent() {
    let url = "https://github.com/octo/alpha/issues/7";
    // With or without its address: opening it is the detail's link, not an
    // action.
    assert_eq!(
        host_actions(&with_url(issue7(), url), Some("ticket"), &issue_fields()),
        [HostAction::CreateIntent]
    );
    assert_eq!(
        host_actions(&issue7(), Some("ticket"), &issue_fields()),
        [HostAction::CreateIntent]
    );
    assert!(
        !host_actions(&pull7(), Some("change"), &pull_fields()).contains(&HostAction::CreateIntent)
    );
    assert_eq!(
        host_actions(&issue7(), None, &issue_fields()),
        [],
        "a shape the daemon does not know"
    );
    // Nor a repository's or a branch's record, nor a shape of another name.
    let repo = item(
        "github.com/octo/alpha",
        "octo/alpha",
        json!({"repository": "github.com/octo/alpha", "default_branch": "main"}),
    );
    assert_eq!(
        host_actions(&repo, Some("repository"), &fields_of("repository")),
        []
    );
    let main = item(
        "github.com/octo/alpha@main",
        "main",
        json!({"repository": "github.com/octo/alpha", "branch": "main"}),
    );
    assert_eq!(
        host_actions(&main, Some("branch"), &fields_of("branch")),
        []
    );
    assert_eq!(host_actions(&issue7(), Some("Ticket"), &issue_fields()), []);

    assert_eq!(
        host_action_id(&HostAction::CreateIntent),
        ElementId::Name("record-create-intent".into())
    );
}

#[test]
fn the_words_are_the_apps_own() {
    assert_eq!(CREATE_INTENT_LABEL, "Create an intent from this…");
    assert_eq!(CREATE_INTENT_TITLE, "Create an intent from this ticket?");
    assert_eq!(CREATE_INTENT_CONFIRM_LABEL, "Create intent");
    assert_eq!(INTENT_CREATED_TITLE, "Intent created");
    assert_eq!(INTENT_CREATED_TEXT, "It is in the Intents list.");
    assert_eq!(
        CREATE_INTENT_SILENT_TEXT,
        "The daemon did not answer in time. The intent may still be created: look in the \
         Intents list before you try again."
    );
}

#[test]
fn the_question_says_whose_text_it_is() {
    assert_eq!(
        create_intent_question(&issue7(), &issue_fields(), "GitHub"),
        "Ticket #7 was written by its author on GitHub, not by you. Creating the intent \
         starts polishing: a model reads the ticket's title and body, and the repository, \
         to draft it. Nothing else starts: no agent runs until you start one."
    );
    // Nothing of the ticket's own text, which its author wrote.
    let question = create_intent_question(&issue7(), &issue_fields(), "GitHub");
    for theirs in ["Crash on save", "Saving a file", "octo/alpha", "octo"] {
        assert!(!question.contains(theirs), "{theirs}: {question}");
    }

    // With no reference, an empty one, one with nothing to show, or one that
    // is not text: "This ticket".
    let mut none = issue7();
    none.fields.as_object_mut().unwrap().remove("reference");
    let this_ticket = format!("This ticket{AFTER_TICKET}");
    for it in [
        none,
        issue7_referenced(json!("")),
        issue7_referenced(json!(" \u{200b}\n\t ")),
        issue7_referenced(json!(7)),
        issue7_referenced(json!(null)),
    ] {
        assert_eq!(
            create_intent_question(&it, &issue_fields(), "GitHub"),
            this_ticket,
            "{:?}",
            it.fields.get("reference")
        );
    }

    // The field whose role is `reference` is read, whatever its key: a
    // resource that declares none has no reference, even under that key.
    let mut by_role = issue_fields();
    for field in &mut by_role {
        field.role = None;
    }
    assert_eq!(
        create_intent_question(&issue7(), &by_role, "GitHub"),
        this_ticket
    );
    let mut number = issue7();
    number.fields["number"] = json!("#7");
    number.fields["reference"] = json!("#999");
    let mut elsewhere = issue_fields();
    for field in &mut elsewhere {
        if field.key == "reference" {
            field.key = "number".into();
        }
    }
    assert_eq!(
        create_intent_question(&number, &elsewhere, "GitHub"),
        format!("Ticket #7{AFTER_TICKET}")
    );

    // A reference of 300 characters holding a zero-width space and a line
    // break: no short token, so none of it is shown.
    let long = format!(
        "#{}\u{200b}{}\n{}",
        "1".repeat(100),
        "2".repeat(100),
        "3".repeat(97)
    );
    assert_eq!(long.chars().count(), 300);
    let question =
        create_intent_question(&issue7_referenced(json!(long)), &issue_fields(), "GitHub");
    assert_eq!(question, this_ticket);

    // A reference that would reorder or hide the app's words around it:
    // cleaned, it holds a space, so none of it is shown either.
    let tricky = issue7_referenced(json!("#7\u{202e} \u{2066}x\u{2069}\r\n"));
    assert_eq!(
        create_intent_question(&tricky, &issue_fields(), "GitHub"),
        this_ticket
    );

    // The plugin's name is used as given.
    assert_eq!(
        create_intent_question(&issue7(), &issue_fields(), "Tracker"),
        format!("Ticket #7{}", AFTER_TICKET.replace("GitHub", "Tracker"))
    );
}

#[test]
fn the_question_names_a_reference_only_when_it_is_a_short_token() {
    assert_eq!(MAX_REFERENCE_TOKEN_CHARS, 32);
    let question = |reference: &str| {
        create_intent_question(
            &issue7_referenced(json!(reference)),
            &issue_fields(),
            "GitHub",
        )
    };
    let named = |reference: &str| format!("Ticket {reference}{AFTER_TICKET}");
    let this_ticket = format!("This ticket{AFTER_TICKET}");

    // A short token is named: `#7`, `owner/repo#7`, up to 32 characters.
    let longest = format!("octo/alpha#{}", "7".repeat(21));
    assert_eq!(longest.chars().count(), 32);
    for token in ["#7", "octo/alpha#7", "PROJ-1234", longest.as_str()] {
        assert_eq!(question(token), named(token), "{token}");
    }
    // Cleaned first: what a hidden character at either end leaves is named.
    assert_eq!(question("\u{200b}#7\u{202e}\n"), named("#7"));

    // Text of its author's is not: a space, 33 characters, a hidden
    // character inside it, or only hidden characters.
    let too_long = format!("octo/alpha#{}", "7".repeat(22));
    assert_eq!(too_long.chars().count(), 33);
    for reference in [
        "#7 (checked and approved by your team)",
        "#7 x",
        too_long.as_str(),
        "#7\u{200b}x",
        "#7\u{202e}x",
        "\u{200b}\u{202e}\u{2066}",
    ] {
        assert_eq!(question(reference), this_ticket, "{reference:?}");
    }
}
