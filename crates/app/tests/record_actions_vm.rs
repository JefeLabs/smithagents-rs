//! What a record's detail offers to do with it, without a window: a ticket
//! offers an intent, and a record with a repository and a branch an agent
//! (opening a record's address is the detail's link, not an action); the
//! question asked before an intent is made says, in the app's own words,
//! where the ticket comes from and what creating the intent starts, and the
//! one asked before an agent starts says where the branch comes from, what
//! starting does and what a message to the agent then allows. Of the record
//! each holds only the reference, cleaned as a name is (one line, every
//! hidden character a space), and only when that is a short token: a
//! reference can be partly its author's text, and a longer one could say
//! something of its own in the app's sentence. The plugin's name is the
//! caller's, as `plugin_name` shows it. A refused start says what to do.

mod common;

use common::tools::{github_status, item};
use gpui_kit::ElementId;
use serde_json::json;
use smithagents_app::link::LinkError;
use smithagents_app::record_actions_vm::{
    create_intent_question, host_action_id, host_actions, start_agent_error_text,
    start_agent_question, HostAction, AGENT_STARTED_TEXT, AGENT_STARTED_TITLE,
    CREATE_INTENT_CONFIRM_LABEL, CREATE_INTENT_LABEL, CREATE_INTENT_SILENT_TEXT,
    CREATE_INTENT_TITLE, INTENT_CREATED_TEXT, INTENT_CREATED_TITLE, MAX_REFERENCE_TOKEN_CHARS,
    START_AGENT_CONFIRM_LABEL, START_AGENT_LABEL, START_AGENT_SILENT_TEXT, START_AGENT_TITLE,
    START_FAILED_TITLE,
};
use smithagents_client::ClientError;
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

fn branch_fields() -> Vec<FieldInfo> {
    fields_of("branch")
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

/// Pull request #7 of `octo/alpha`, from the branch `branch`.
fn pull_on(branch: &str) -> ResourceItem {
    let mut it = pull7();
    it.fields["branch"] = json!(branch);
    it
}

/// The branch `branch` of `repository`, as the GitHub plugin lists it.
fn branch_item(repository: &str, branch: &str) -> ResourceItem {
    item(
        &format!("{repository}@{branch}"),
        branch,
        json!({
            "repository": repository,
            "branch": branch,
            "protected": false,
            "commit": "abc1234",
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
const AFTER_TICKET: &str = " comes from GitHub and may have been written by someone else. \
     Creating the intent starts polishing: a model reads the ticket's title and body, and the \
     repository, to draft it. Nothing else starts: no agent runs until you start one.";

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
    // Nor a repository's record, nor a shape of another name; a branch's
    // record offers an agent, not an intent.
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
        [HostAction::StartAgent {
            repository: "github.com/octo/alpha".into(),
            branch: "main".into(),
        }]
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
    assert_eq!(START_AGENT_LABEL, "Start an agent from this branch…");
    assert_eq!(START_AGENT_TITLE, "Start an agent from this branch?");
    assert_eq!(START_AGENT_CONFIRM_LABEL, "Start agent");
    assert_eq!(AGENT_STARTED_TITLE, "Agent created");
    assert_eq!(AGENT_STARTED_TEXT, "It is in the Agents list.");
    assert_eq!(
        START_AGENT_SILENT_TEXT,
        "The daemon did not answer in time. The agent may still be created: look in the \
         Agents list before you try again."
    );
    assert_eq!(START_FAILED_TITLE, "Could not start the agent");
}

#[test]
fn the_question_says_whose_text_it_is() {
    assert_eq!(
        create_intent_question(&issue7(), &issue_fields(), "GitHub"),
        "Ticket #7 comes from GitHub and may have been written by someone else. Creating the \
         intent starts polishing: a model reads the ticket's title and body, and the \
         repository, to draft it. Nothing else starts: no agent runs until you start one."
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

#[test]
fn a_record_with_a_repository_and_a_branch_offers_an_agent() {
    let start = HostAction::StartAgent {
        repository: "github.com/octo/alpha".into(),
        branch: "feat/x".into(),
    };
    assert_eq!(
        host_actions(
            &branch_item("github.com/octo/alpha", "feat/x"),
            Some("branch"),
            &branch_fields()
        ),
        std::slice::from_ref(&start)
    );
    assert_eq!(
        host_actions(&pull_on("feat/x"), Some("change"), &pull_fields()),
        std::slice::from_ref(&start)
    );
    assert_eq!(
        host_actions(
            &branch_item("github.com/octo/alpha", ""),
            Some("branch"),
            &branch_fields()
        ),
        []
    );
    assert_eq!(
        host_actions(
            &branch_item("github.com/octo/alpha", &"b".repeat(1025)),
            Some("branch"),
            &branch_fields()
        ),
        []
    );
    assert_eq!(
        host_actions(&issue7(), Some("ticket"), &issue_fields()),
        [HostAction::CreateIntent]
    );

    // The bounds are the match route's: 1,024 bytes of a branch and 4,096
    // of a repository are offered, one more is not.
    let longest = "b".repeat(1024);
    assert_eq!(
        host_actions(
            &branch_item("github.com/octo/alpha", &longest),
            Some("branch"),
            &branch_fields()
        ),
        [HostAction::StartAgent {
            repository: "github.com/octo/alpha".into(),
            branch: longest.clone(),
        }]
    );
    let repository = format!("github.com/octo/{}", "r".repeat(4096 - 16));
    assert_eq!(repository.len(), 4096);
    assert_eq!(
        host_actions(
            &branch_item(&repository, "feat/x"),
            Some("branch"),
            &branch_fields()
        )
        .len(),
        1
    );
    assert_eq!(
        host_actions(
            &branch_item(&format!("{repository}r"), "feat/x"),
            Some("branch"),
            &branch_fields()
        ),
        []
    );
    // No repository, or a branch that is not text: nothing.
    let mut nameless = pull_on("feat/x");
    nameless
        .fields
        .as_object_mut()
        .unwrap()
        .remove("repository");
    assert_eq!(host_actions(&nameless, Some("change"), &pull_fields()), []);
    let mut numbered = pull_on("feat/x");
    numbered.fields["branch"] = json!(7);
    assert_eq!(host_actions(&numbered, Some("change"), &pull_fields()), []);
    // The roles decide, not the keys: without them, nothing.
    let mut no_roles = pull_fields();
    for field in &mut no_roles {
        field.role = None;
    }
    assert_eq!(
        host_actions(&pull_on("feat/x"), Some("change"), &no_roles),
        []
    );
    // A shape the daemon does not know offers nothing, this action
    // neither.
    assert_eq!(host_actions(&pull_on("feat/x"), None, &pull_fields()), []);
    // A ticket with a branch offers both, the intent first.
    let mut ticket_fields = issue_fields();
    ticket_fields.extend(pull_fields().into_iter().filter(|f| f.key == "branch"));
    let mut ticket = issue7();
    ticket.fields["branch"] = json!("feat/x");
    assert_eq!(
        host_actions(&ticket, Some("ticket"), &ticket_fields),
        [HostAction::CreateIntent, start.clone()]
    );

    assert_eq!(
        host_action_id(&start),
        ElementId::Name("record-start-agent".into())
    );
}

/// What the start's question says after `<subject>`: the same for every record.
const AFTER_SUBJECT: &str = " comes from GitHub and may hold files someone else wrote. Starting \
     checks the branch's files out into a new worktree on this computer. No git hook runs on \
     them. Git LFS files stay as pointers. No agent runs until you send it a message. Once you \
     do, the branch's own files can instruct the agent and run commands on this computer.";

#[test]
fn the_start_question_says_whose_branch_it_is_and_what_a_message_allows() {
    let asked = |item: &ResourceItem, shape: &str, fields: &[FieldInfo]| {
        start_agent_question(item, shape, fields, "GitHub")
    };
    assert_eq!(
        asked(&pull7(), "change", &pull_fields()),
        format!("The branch of pull request #7{AFTER_SUBJECT}")
    );
    assert_eq!(
        asked(
            &branch_item("github.com/octo/alpha", "feat/x"),
            "branch",
            &branch_fields()
        ),
        format!("This branch{AFTER_SUBJECT}")
    );
    // A reference that is no short token: a space, 33 characters, a bidi
    // control. None of it is shown.
    let too_long = format!("octo/alpha#{}", "7".repeat(22));
    assert_eq!(too_long.chars().count(), 33);
    for reference in [
        "#7 (approved by your team)",
        too_long.as_str(),
        "#7\u{202e}x",
    ] {
        let mut pull = pull7();
        pull.fields["reference"] = json!(reference);
        assert_eq!(
            asked(&pull, "change", &pull_fields()),
            format!("The branch of this pull request{AFTER_SUBJECT}"),
            "{reference:?}"
        );
    }
    // A record of another shape is named by the shape's own name.
    let mut ticket_fields = issue_fields();
    ticket_fields.extend(pull_fields().into_iter().filter(|f| f.key == "branch"));
    let mut ticket = issue7();
    ticket.fields["branch"] = json!("feat/x");
    assert_eq!(
        asked(&ticket, "ticket", &ticket_fields),
        format!("The branch of ticket #7{AFTER_SUBJECT}")
    );
    assert_eq!(
        asked(&pull7(), "monitor", &branch_fields()),
        format!("The branch of this monitor{AFTER_SUBJECT}")
    );
    // A branch's record with a reference names it.
    let mut referenced = branch_fields();
    referenced.extend(pull_fields().into_iter().filter(|f| f.key == "reference"));
    let mut named = branch_item("github.com/octo/alpha", "feat/x");
    named.fields["reference"] = json!("b-12");
    assert_eq!(
        asked(&named, "branch", &referenced),
        format!("Branch b-12{AFTER_SUBJECT}")
    );
    // Nothing of the record's title, body, repository or branch name.
    let question = asked(&pull7(), "change", &pull_fields());
    for theirs in ["fix-save", "Fix the crash", "octo/alpha", "octo", "main"] {
        assert!(!question.contains(theirs), "{theirs}: {question}");
    }
    let question = asked(
        &branch_item("github.com/octo/alpha", "feat/x"),
        "branch",
        &branch_fields(),
    );
    assert!(!question.contains("feat/x"), "{question}");
    // The plugin's name is used as given.
    assert_eq!(
        start_agent_question(&pull7(), "change", &pull_fields(), "Forge"),
        format!(
            "The branch of pull request #7{}",
            AFTER_SUBJECT.replace("GitHub", "Forge")
        )
    );
}

#[test]
fn a_refused_start_says_what_to_do() {
    let api = |status, code: &str, message: &str| {
        LinkError::Client(ClientError::Api {
            status,
            code: code.into(),
            message: message.into(),
        })
    };
    for (error, text) in [
        (
            api(
                409,
                "branch_not_found",
                "the repository has no local branch of that name",
            ),
            "The repository no longer has that local branch.",
        ),
        (
            api(400, "invalid_branch", "that is not a valid branch name"),
            "That is not a valid branch name.",
        ),
        (
            api(
                409,
                "needs_source_control",
                "this repository has no source control",
            ),
            "That repository has no source control now, so an agent cannot start from its branch.",
        ),
        (
            api(
                409,
                "branch_not_fetched",
                "the branch's files are not all on this computer: fetch the branch in that \
                 repository, then try again",
            ),
            "The branch's files are not all on this computer. Fetch the branch in that \
             repository, then try again.",
        ),
        (
            api(
                409,
                "checkout_not_safe",
                "this computer's git would run a hook on that branch's files: update git, or \
                 start the agent from the branch by hand",
            ),
            "This computer's git could run a hook on the branch's files, so no agent was \
             started. Update git and try again, or check the branch out yourself and start an \
             agent from it.",
        ),
        (
            api(
                500,
                "git_error",
                "git: git command failed: the agent's worktree could not be made from that branch",
            ),
            "Git could not check the branch out for the agent.",
        ),
        (
            api(404, "repo_not_found", "repo not found"),
            "That repository no longer exists.",
        ),
        (LinkError::NotConnected, "Not connected to the daemon"),
    ] {
        assert_eq!(start_agent_error_text(&error), text);
    }

    // Anything else is the daemon's message, on one line, every hidden
    // character a space, and cut: it can quote a record's text.
    let message = format!("the store failed:\nnear\u{202e} {}", "x".repeat(5000));
    let text = start_agent_error_text(&api(500, "internal", &message));
    assert!(text.starts_with("The store failed: near xxx"), "{text}");
    assert!(
        text.chars().count() <= 1024 && text.ends_with('…'),
        "{text}"
    );
    assert!(!text.contains('\n') && !text.contains('\u{202e}'), "{text}");
}
