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

use common::hosts::{host_plugin_status, repo_host};
use common::intents::intent;
use common::tools::{github_status, item};
use common::ui::agent;
use gpui_kit::ElementId;
use serde_json::json;
use smithagents_app::link::LinkError;
use smithagents_app::record_actions_vm::{
    agent_entry_text, clone_folder_label, clone_label, clone_title, cloned_text,
    create_intent_question, host_action_id, host_actions, intent_entry_text, link_actions,
    link_basis, open_agent_entry_id, open_intent_entry_id, start_agent_error_text,
    start_agent_question, start_place, ticket_repo, HostAction, StartPlace, TicketRepo,
    AGENT_STARTED_TEXT, AGENT_STARTED_TITLE, CLONE_FAILED_TITLE, CLONE_FOLDER_HELP,
    CREATE_INTENT_CONFIRM_LABEL, CREATE_INTENT_LABEL, CREATE_INTENT_SILENT_TEXT,
    CREATE_INTENT_TITLE, INTENT_CREATED_TEXT, INTENT_CREATED_TITLE, MAX_REFERENCE_TOKEN_CHARS,
    OPEN_AGENT_LABEL, OPEN_INTENT_LABEL, START_AGENT_CONFIRM_LABEL, START_AGENT_LABEL,
    START_AGENT_SILENT_TEXT, START_AGENT_TITLE, START_FAILED_TITLE,
};
use smithagents_app::tools_vm::MAX_SHOWN_LABEL_CHARS;
use smithagents_client::ClientError;
use smithagents_core::agent::{AgentState, Repo, SourceControl};
use smithagents_core::hosts::{RepoHost, RepoHostState};
use smithagents_core::ids::{AgentId, IntentId, RepoId};
use smithagents_core::intent::{IntentState, Phase};
use smithagents_core::plugin::{FieldInfo, RecordLinks, ResourceItem};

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
        host_actions(
            &with_url(issue7(), url),
            Some("ticket"),
            &issue_fields(),
            None
        ),
        [HostAction::CreateIntent]
    );
    assert_eq!(
        host_actions(&issue7(), Some("ticket"), &issue_fields(), None),
        [HostAction::CreateIntent]
    );
    assert!(
        !host_actions(&pull7(), Some("change"), &pull_fields(), None)
            .contains(&HostAction::CreateIntent)
    );
    assert_eq!(
        host_actions(&issue7(), None, &issue_fields(), None),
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
        host_actions(&repo, Some("repository"), &fields_of("repository"), None),
        []
    );
    let main = item(
        "github.com/octo/alpha@main",
        "main",
        json!({"repository": "github.com/octo/alpha", "branch": "main"}),
    );
    assert_eq!(
        host_actions(&main, Some("branch"), &fields_of("branch"), None),
        [HostAction::StartAgent {
            repository: "github.com/octo/alpha".into(),
            branch: "main".into(),
        }]
    );
    assert_eq!(
        host_actions(&issue7(), Some("Ticket"), &issue_fields(), None),
        []
    );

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
        create_intent_question(&issue7(), &issue_fields(), "GitHub", &TicketRepo::Record),
        "Ticket #7 comes from GitHub and may have been written by someone else. Creating the \
         intent starts polishing: a model reads the ticket's title and body, and the \
         repository, to draft it. Nothing else starts: no agent runs until you start one."
    );
    // Nothing of the ticket's own text, which its author wrote.
    let question =
        create_intent_question(&issue7(), &issue_fields(), "GitHub", &TicketRepo::Record);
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
            create_intent_question(&it, &issue_fields(), "GitHub", &TicketRepo::Record),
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
        create_intent_question(&issue7(), &by_role, "GitHub", &TicketRepo::Record),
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
        create_intent_question(&number, &elsewhere, "GitHub", &TicketRepo::Record),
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
    let question = create_intent_question(
        &issue7_referenced(json!(long)),
        &issue_fields(),
        "GitHub",
        &TicketRepo::Record,
    );
    assert_eq!(question, this_ticket);

    // A reference that would reorder or hide the app's words around it:
    // cleaned, it holds a space, so none of it is shown either.
    let tricky = issue7_referenced(json!("#7\u{202e} \u{2066}x\u{2069}\r\n"));
    assert_eq!(
        create_intent_question(&tricky, &issue_fields(), "GitHub", &TicketRepo::Record),
        this_ticket
    );

    // The plugin's name is used as given.
    assert_eq!(
        create_intent_question(&issue7(), &issue_fields(), "Tracker", &TicketRepo::Record),
        format!("Ticket #7{}", AFTER_TICKET.replace("GitHub", "Tracker"))
    );
}

/// A source repository at `path`, added at `created`.
fn repo_at(path: &str, created: &str) -> Repo {
    Repo {
        id: RepoId::new(),
        path: path.into(),
        source_control: Some(SourceControl::Git {
            default_branch: "main".into(),
        }),
        created_at: created.parse().unwrap(),
    }
}

// An intent from a ticket never lands in a repository the question did not
// name: a ticket that names its repository sends none (the daemon finds that
// one or refuses), and only one that names none goes to the create screen's
// default, which the question then names.
#[test]
fn a_ticket_that_names_its_repository_sends_none_and_one_that_names_none_its_default() {
    let older = repo_at("/path/to/alpha", "2026-11-01T09:00:00Z");
    let newer = repo_at("/path/to/be\u{202e}ta", "2026-11-02T09:00:00Z");
    let repos = [newer.clone(), older.clone()];
    for last_used in [None, Some(newer.id), Some(RepoId::new())] {
        let repo = ticket_repo(&issue7(), &issue_fields(), &repos, last_used);
        assert_eq!(repo, TicketRepo::Record, "{last_used:?}");
        assert_eq!(repo.repo_id(), None);
    }
    assert_eq!(
        create_intent_question(&issue7(), &issue_fields(), "GitHub", &TicketRepo::Record),
        format!("Ticket #7{AFTER_TICKET}")
    );

    // No repository value, an empty one, or one that is not text, or a
    // resource that declares no field of that role: the default, the
    // repository last used while it still exists, else the oldest.
    let mut none = issue7();
    none.fields.as_object_mut().unwrap().remove("repository");
    let mut no_role = issue_fields();
    for field in &mut no_role {
        if field.role.as_deref() == Some("repository") {
            field.role = None;
        }
    }
    let cases = [
        (none.clone(), issue_fields()),
        (
            {
                let mut it = issue7();
                it.fields["repository"] = json!("");
                it
            },
            issue_fields(),
        ),
        (
            {
                let mut it = issue7();
                it.fields["repository"] = json!(7);
                it
            },
            issue_fields(),
        ),
        (issue7(), no_role),
    ];
    for (it, fields) in &cases {
        let last = ticket_repo(it, fields, &repos, Some(newer.id));
        assert_eq!(
            last,
            TicketRepo::Default {
                id: newer.id,
                // Its folder's name, cleaned as a name is.
                name: "be ta".into(),
            },
            "{:?}",
            it.fields.get("repository")
        );
        assert_eq!(last.repo_id(), Some(newer.id));
        let oldest = ticket_repo(it, fields, &repos, Some(RepoId::new()));
        assert_eq!(
            oldest,
            TicketRepo::Default {
                id: older.id,
                name: "alpha".into(),
            }
        );
    }
    let alpha = TicketRepo::Default {
        id: older.id,
        name: "alpha".into(),
    };
    assert_eq!(
        create_intent_question(&none, &issue_fields(), "GitHub", &alpha),
        "Ticket #7 comes from GitHub and may have been written by someone else. Creating the \
         intent starts polishing: a model reads the ticket's title and body, and the repository \
         alpha, to draft it. Nothing else starts: no agent runs until you start one."
    );
    // A folder's name is cut at a label's bound.
    let long = repo_at(
        &format!("/path/to/{}", "r".repeat(300)),
        "2026-11-03T09:00:00Z",
    );
    let TicketRepo::Default { name, .. } = ticket_repo(&none, &issue_fields(), &[long], None)
    else {
        panic!("the default");
    };
    assert_eq!(name.chars().count(), 128);
    assert!(name.ends_with('…'), "{name}");

    // No repository at all: none is sent, and the daemon refuses.
    let missing = ticket_repo(&none, &issue_fields(), &[], None);
    assert_eq!(missing, TicketRepo::Missing);
    assert_eq!(missing.repo_id(), None);
    assert_eq!(
        create_intent_question(&none, &issue_fields(), "GitHub", &missing),
        format!("Ticket #7{AFTER_TICKET}")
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
            &TicketRepo::Record,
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
            &branch_fields(),
            None
        ),
        std::slice::from_ref(&start)
    );
    assert_eq!(
        host_actions(&pull_on("feat/x"), Some("change"), &pull_fields(), None),
        std::slice::from_ref(&start)
    );
    assert_eq!(
        host_actions(
            &branch_item("github.com/octo/alpha", ""),
            Some("branch"),
            &branch_fields(),
            None
        ),
        []
    );
    assert_eq!(
        host_actions(
            &branch_item("github.com/octo/alpha", &"b".repeat(1025)),
            Some("branch"),
            &branch_fields(),
            None
        ),
        []
    );
    assert_eq!(
        host_actions(&issue7(), Some("ticket"), &issue_fields(), None),
        [HostAction::CreateIntent]
    );
    assert_eq!(
        host_action_id(&start),
        ElementId::Name("record-start-agent".into())
    );
}

/// A ticket with a branch offers both, the intent first; a record without what a start needs
/// offers none.
#[test]
fn a_start_needs_a_repository_and_a_branch_the_roles_name() {
    let start = HostAction::StartAgent {
        repository: "github.com/octo/alpha".into(),
        branch: "feat/x".into(),
    };
    // No repository, or a branch that is not text: nothing.
    let mut nameless = pull_on("feat/x");
    nameless
        .fields
        .as_object_mut()
        .unwrap()
        .remove("repository");
    assert_eq!(
        host_actions(&nameless, Some("change"), &pull_fields(), None),
        []
    );
    let mut numbered = pull_on("feat/x");
    numbered.fields["branch"] = json!(7);
    assert_eq!(
        host_actions(&numbered, Some("change"), &pull_fields(), None),
        []
    );
    // The roles decide, not the keys: without them, nothing.
    let mut no_roles = pull_fields();
    for field in &mut no_roles {
        field.role = None;
    }
    assert_eq!(
        host_actions(&pull_on("feat/x"), Some("change"), &no_roles, None),
        []
    );
    // A shape the daemon does not know offers nothing, this action
    // neither.
    assert_eq!(
        host_actions(&pull_on("feat/x"), None, &pull_fields(), None),
        []
    );
    // A ticket with a branch offers both, the intent first.
    let mut ticket_fields = issue_fields();
    ticket_fields.extend(pull_fields().into_iter().filter(|f| f.key == "branch"));
    let mut ticket = issue7();
    ticket.fields["branch"] = json!("feat/x");
    assert_eq!(
        host_actions(&ticket, Some("ticket"), &ticket_fields, None),
        [HostAction::CreateIntent, start]
    );
}

#[test]
fn a_start_is_offered_up_to_the_match_route_s_bounds() {
    // The bounds are the match route's: 1,024 bytes of a branch and 4,096
    // of a repository are offered, one more is not.
    let longest = "b".repeat(1024);
    assert_eq!(
        host_actions(
            &branch_item("github.com/octo/alpha", &longest),
            Some("branch"),
            &branch_fields(),
            None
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
            &branch_fields(),
            None
        )
        .len(),
        1
    );
    assert_eq!(
        host_actions(
            &branch_item(&format!("{repository}r"), "feat/x"),
            Some("branch"),
            &branch_fields(),
            None
        ),
        []
    );
}

/// What the start's question says after `<subject>`, in a Workspace whose
/// runtime is this computer: the same for every record.
const AFTER_SUBJECT: &str = " is listed by GitHub. Starting checks out your local branch of \
     that name, as it is now, into a new worktree on this computer: nothing is fetched, so it \
     may not be the latest, and it may hold files someone else wrote. No git hook runs on them. \
     Git LFS files stay as pointers. No agent runs until you send it a message. Once you do, the \
     branch's own files can instruct the agent and run commands on this computer.";

/// Where a start of a Workspace whose runtime is this computer happens.
fn here() -> StartPlace {
    start_place("this computer", false)
}

#[test]
fn the_start_question_says_where_it_happens() {
    assert_eq!(
        start_place("this computer", false),
        StartPlace::ThisComputer
    );
    assert_eq!(
        start_place("dev@build.example", true),
        StartPlace::AnotherMachine {
            runtime: "dev@build.example".into()
        }
    );
    // On this computer.
    assert_eq!(
        start_agent_question(&pull7(), "change", &pull_fields(), "GitHub", &here()),
        "The branch of pull request #7 is listed by GitHub. Starting checks out your local branch \
         of that name, as it is now, into a new worktree on this computer: nothing is fetched, so \
         it may not be the latest, and it may hold files someone else wrote. No git hook runs on \
         them. Git LFS files stay as pointers. No agent runs until you send it a message. Once you \
         do, the branch's own files can instruct the agent and run commands on this computer."
    );
    // On a runtime on another machine, dev@build.example, the match, the
    // checkout and the agent's commands happen there. The question names
    // the runtime.
    let there = start_agent_question(
        &pull7(),
        "change",
        &pull_fields(),
        "GitHub",
        &start_place("dev@build.example", true),
    );
    assert_eq!(
        there,
        "The branch of pull request #7 is listed by GitHub. Starting checks out the branch of that \
         name in the repository on dev@build.example, as it is there now, into a new worktree on \
         that machine: nothing is fetched, so it may not be the latest, and it may hold files \
         someone else wrote. No git hook runs on them. Git LFS files stay as pointers. No agent \
         runs until you send it a message. Once you do, the branch's own files can instruct the \
         agent and run commands on that machine."
    );
    assert!(!there.contains("this computer"), "{there}");
}

#[test]
fn the_start_question_says_whose_branch_it_is_and_what_a_message_allows() {
    let asked = |item: &ResourceItem, shape: &str, fields: &[FieldInfo]| {
        start_agent_question(item, shape, fields, "GitHub", &here())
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
        start_agent_question(&pull7(), "change", &pull_fields(), "Forge", &here()),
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
                "some of the branch's files are not in the repository (a partial clone), and \
                 nothing is downloaded for a start",
            ),
            "Some of the branch's files are not in that repository (it is a partial clone), and \
             nothing is downloaded for a start, so no agent was started. They arrive when the \
             branch is checked out there by hand; your own git hooks then run on its files.",
        ),
        (
            api(
                409,
                "checkout_not_safe",
                "the daemon could not make sure that no git hook would run on that branch's \
                 files, so nothing was checked out",
            ),
            "SmithAgents could not make sure that none of your git hooks would run on the \
             branch's files, so nothing was checked out and no agent was started. If you check \
             the branch out yourself, your own git hooks run on its files.",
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

#[test]
fn links_offer_only_what_the_model_holds_in_the_daemon_s_order() {
    let (a, b) = (agent("Mercury"), agent("Venus"));
    let i = intent("crash-on-save", IntentState::Draft, Phase::Review);
    let gone = AgentId::new();
    let links = RecordLinks {
        agents: vec![b.id, gone, a.id],
        intents: vec![i.id, IntentId::new()],
    };
    assert_eq!(
        link_actions(&links, &[&a, &b], &[&i]),
        [
            HostAction::OpenAgent {
                agents: vec![b.id, a.id]
            },
            HostAction::OpenIntent {
                intents: vec![i.id]
            },
        ]
    );
    let only_gone = RecordLinks {
        agents: vec![gone],
        intents: vec![],
    };
    assert!(link_actions(&only_gone, &[&a], &[&i]).is_empty());
    assert_eq!(
        host_action_id(&HostAction::OpenAgent { agents: vec![] }),
        ElementId::Name("record-open-agent".into())
    );
    assert_eq!(
        host_action_id(&HostAction::OpenIntent { intents: vec![] }),
        ElementId::Name("record-open-intent".into())
    );
    assert_eq!(OPEN_AGENT_LABEL, "Open agent");
    assert_eq!(OPEN_INTENT_LABEL, "Open intent");
    assert_eq!(
        open_agent_entry_id(a.id),
        ElementId::Name(format!("record-open-agent-{}", a.id).into())
    );
    assert_eq!(
        open_intent_entry_id(i.id),
        ElementId::Name(format!("record-open-intent-{}", i.id).into())
    );
}

#[test]
fn an_id_the_daemon_names_twice_is_offered_once_in_its_first_place() {
    let (a, b) = (agent("Mercury"), agent("Venus"));
    let i = intent("crash-on-save", IntentState::Draft, Phase::Review);
    let links = RecordLinks {
        agents: vec![b.id, a.id, b.id],
        intents: vec![i.id, i.id],
    };
    assert_eq!(
        link_actions(&links, &[&a, &b], &[&i]),
        [
            HostAction::OpenAgent {
                agents: vec![b.id, a.id]
            },
            HostAction::OpenIntent {
                intents: vec![i.id]
            },
        ]
    );
}

#[test]
fn an_agent_s_state_is_not_part_of_the_basis() {
    let mut a = agent("Mercury");
    let i = intent("crash-on-save", IntentState::Draft, Phase::Review);
    let before = link_basis(&[&a], &[&i]);
    a.state = AgentState::Working;
    a.name = "Renamed".into();
    assert_eq!(link_basis(&[&a], &[&i]), before);
    a.branch = Some("feat/other".into());
    assert_ne!(link_basis(&[&a], &[&i]), before);
    assert_ne!(link_basis(&[&a], &[]), link_basis(&[&a], &[&i]));
}

#[test]
fn an_entry_says_a_name_or_a_title_on_one_clean_line() {
    let mut a = agent("Mer\u{202e}cury\nX");
    assert_eq!(agent_entry_text(&a), "Mer cury X");
    a.name = "x".repeat(300);
    assert_eq!(
        agent_entry_text(&a),
        format!("{}…", "x".repeat(MAX_SHOWN_LABEL_CHARS - 1))
    );
    let mut i = intent("crash-on-save", IntentState::Draft, Phase::Review);
    assert_eq!(intent_entry_text(&i), "Crash on save");
    i.content.title = "\u{200b} ".into();
    assert_eq!(intent_entry_text(&i), "crash-on-save");
}

/// The fields of the made-up host plugin's `repos` resource, of shape `repository`.
fn repos_fields() -> Vec<FieldInfo> {
    host_plugin_status()
        .resources
        .into_iter()
        .find(|r| r.kind == "repos")
        .map(|r| r.fields)
        .unwrap_or_else(|| panic!("no repos resource"))
}

fn repository_item(repository: &str, clone_url: &str) -> ResourceItem {
    item(
        repository,
        repository,
        json!({ "repository": repository, "clone_url": clone_url }),
    )
}

#[test]
fn a_clone_address_of_another_repository_offers_no_clone() {
    let fields = repos_fields();
    let item = repository_item(
        "git.example.com/octo/alpha",
        "https://git.example.com/octo/alpha.git",
    );
    let none_here: Vec<RepoHost> = Vec::new();
    assert_eq!(
        host_actions(&item, Some("repository"), &fields, Some(&none_here)),
        [HostAction::Clone {
            identity: "git.example.com/octo/alpha".into(),
            address: "https://git.example.com/octo/alpha.git".into()
        }]
    );
    for other in [
        "https://git.example.com/octo/beta.git",
        "https://git.example.org/octo/alpha.git",
        "https://user@git.example.com/octo/alpha.git",
        "https://git.example.com:8443/octo/alpha.git",
    ] {
        let item = repository_item("git.example.com/octo/alpha", other);
        assert!(
            host_actions(&item, Some("repository"), &fields, Some(&none_here)).is_empty(),
            "{other}"
        );
    }
    assert!(
        host_actions(&item, Some("repository"), &fields, None).is_empty(),
        "hosts not known"
    );
    let here = vec![repo_host(
        RepoId::new(),
        Some("git.example.com/octo/alpha"),
        RepoHostState::NoPlugin,
        Some("No plugin serves git.example.com."),
    )];
    assert!(
        host_actions(&item, Some("repository"), &fields, Some(&here)).is_empty(),
        "already here"
    );
    assert!(
        host_actions(&item, Some("ticket"), &fields, Some(&none_here))
            .iter()
            .all(|a| !matches!(a, HostAction::Clone { .. }))
    );
    let shown = format!(
        "{:?}",
        HostAction::Clone {
            identity: "x".into(),
            address: "https://git.example.com/a/b.git".into()
        }
    );
    assert!(!shown.contains("git.example.com"), "{shown}");
}

#[test]
fn the_clone_s_texts_are_the_design_s() {
    assert_eq!(clone_label("build box"), "Clone to build box…");
    assert_eq!(
        clone_title("git.example.com/octo/alpha"),
        "Clone git.example.com/octo/alpha"
    );
    assert_eq!(clone_folder_label("build box"), "Folder on build box");
    assert_eq!(
        cloned_text("git.example.com/octo/alpha", "/path/to/alpha"),
        "Cloned git.example.com/octo/alpha into /path/to/alpha."
    );
    assert_eq!(
        CLONE_FOLDER_HELP,
        "A folder that is missing or empty, outside SmithAgents' own folder. The repository is added to Source repositories."
    );
    assert_eq!(CLONE_FAILED_TITLE, "Could not clone the repository");
    let clone = HostAction::Clone {
        identity: "x".into(),
        address: "https://git.example.com/a/b.git".into(),
    };
    assert_eq!(
        host_action_id(&clone),
        ElementId::Name("record-clone".into())
    );
}
