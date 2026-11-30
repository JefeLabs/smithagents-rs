//! What the Record panel offers to do with the record it shows, its host
//! actions ([`host_actions`]), and what each says. Opening the record's
//! address is not one: it is the detail's `URL` link. Each asks first, and
//! its question is the app's own sentences: of the record it holds only its
//! reference, cleaned as a name is ([`shown_text`] at
//! [`MAX_SHOWN_LABEL_CHARS`]), and only when that is a short token
//! ([`MAX_REFERENCE_TOKEN_CHARS`]), never its title, its body or its branch.
//! Neither says who wrote the record: the app cannot know, and the owner
//! may have.
//!
//! - A ticket (a resource of shape `ticket`) offers "Create an intent from
//!   this…" ([`HostAction::CreateIntent`]). It asks first
//!   ([`create_intent_question`]): a ticket may have been written by someone
//!   else, and creating the intent has a model read it.
//! - A record with a repository and a branch (a pull request, a branch)
//!   offers "Start an agent from this branch…" ([`HostAction::StartAgent`]).
//!   It asks first ([`start_agent_question`]): the branch's files may be
//!   someone else's, and once the agent is sent a message they can instruct
//!   it. A refused start says what to do ([`start_agent_error_text`]).

use gpui_kit::ElementId;
use serde_json::Value;
use smithagents_client::ClientError;
use smithagents_core::agent::{MAX_BRANCH_BYTES, MAX_REPOSITORY_BYTES};
use smithagents_core::plugin::{FieldInfo, ResourceItem};

use crate::intent_vm::intent_error_text;
use crate::link::LinkError;
use crate::tools_vm::{shown_text, MAX_SHOWN_LABEL_CHARS, MAX_SHOWN_MESSAGE_CHARS};

/// The button of [`HostAction::CreateIntent`]. It ends with "…" because it
/// asks first, as the app's other buttons that ask do.
pub const CREATE_INTENT_LABEL: &str = "Create an intent from this…";
/// What "Create an intent from this…" asks first: its title and its confirm
/// button.
pub const CREATE_INTENT_TITLE: &str = "Create an intent from this ticket?";
pub const CREATE_INTENT_CONFIRM_LABEL: &str = "Create intent";
/// What the pane says when the intent was created but it no longer shows
/// the record it was asked for, so the intent is not opened: the
/// notification's title and its text.
pub const INTENT_CREATED_TITLE: &str = "Intent created";
pub const INTENT_CREATED_TEXT: &str = "It is in the Intents list.";
/// What the pane says when the daemon did not answer the create in time,
/// or the connection dropped while it waited. The daemon may still make the
/// intent, and a second create would make a second one, with a second
/// model run on the same text.
pub const CREATE_INTENT_SILENT_TEXT: &str = "The daemon did not answer in time. The intent may \
     still be created: look in the Intents list before you try again.";
/// The most characters of a reference the question names. A reference is
/// the plugin's text, and on some services partly its author's: a short
/// token with no white space (`#7`, `octo/alpha#7`) can only name the
/// ticket, while a longer one could say something of its own inside the
/// app's sentence ("Ticket #7 (checked and approved by your team) comes
/// from …"). For anything else the question says "This ticket".
pub const MAX_REFERENCE_TOKEN_CHARS: usize = 32;

/// The button of [`HostAction::StartAgent`]. It ends with "…" because it
/// asks first.
pub const START_AGENT_LABEL: &str = "Start an agent from this branch…";
/// What "Start an agent from this branch…" asks first: its title and its
/// confirm button.
pub const START_AGENT_TITLE: &str = "Start an agent from this branch?";
pub const START_AGENT_CONFIRM_LABEL: &str = "Start agent";
/// The agent was created, but the pane no longer shows the record it was
/// asked for, so its chat is not opened: the notification's title and
/// text.
pub const AGENT_STARTED_TITLE: &str = "Agent created";
pub const AGENT_STARTED_TEXT: &str = "It is in the Agents list.";
/// No answer in the command timeout, or the connection dropped while the
/// start waited. The daemon may still make the agent, and a second start
/// would make a second one.
pub const START_AGENT_SILENT_TEXT: &str = "The daemon did not answer in time. The agent may \
     still be created: look in the Agents list before you try again.";
/// The failure notification's title.
pub const START_FAILED_TITLE: &str = "Could not start the agent";

/// The shape of a resource whose records are tickets.
const TICKET_SHAPE: &str = "ticket";
/// The shape of a resource whose records are branches.
const BRANCH_SHAPE: &str = "branch";
/// The shape of a resource whose records are changes: pull requests.
const CHANGE_SHAPE: &str = "change";
/// The role of the field that holds what people call a record (`#7`).
const REFERENCE_ROLE: &str = "reference";
/// The role of the field that holds a repository's identity.
const REPOSITORY_ROLE: &str = "repository";
/// The role of the field that holds a branch's name.
const BRANCH_ROLE: &str = "branch";

/// What the question says of what creating the intent starts, after
/// "<ticket> comes from <plugin> and may have been written by someone
/// else.".
const CREATE_INTENT_STARTS: &str = "Creating the intent starts polishing: a model reads the \
     ticket's title and body, and the repository, to draft it. Nothing else starts: no agent \
     runs until you start one.";

/// What the start's question says after "<subject> comes from <plugin> and
/// may hold files someone else wrote.": what starting does, and what a
/// message to the agent then allows.
const START_AGENT_STARTS: &str = "Starting checks the branch's files out into a new worktree \
     on this computer. No git hook runs on them. Git LFS files stay as pointers. No agent runs \
     until you send it a message. Once you do, the branch's own files can instruct the agent \
     and run commands on this computer.";

/// What the question asks before an intent is made from `item`: where the
/// ticket comes from, that someone else may have written it, what creating
/// the intent starts, and that nothing else starts. `<ticket>` is "Ticket
/// <reference>", the record's `reference` field (the field of `fields`
/// whose role is `reference`, a string) through [`shown_text`] at
/// [`MAX_SHOWN_LABEL_CHARS`], when what is left is a short token: at most
/// [`MAX_REFERENCE_TOKEN_CHARS`] characters and no white space. Else it is
/// "This ticket". `plugin` is the plugin's name as
/// [`plugin_name`](crate::tools_vm::plugin_name) shows it, used as given:
/// the installed plugin's own text.
pub fn create_intent_question(item: &ResourceItem, fields: &[FieldInfo], plugin: &str) -> String {
    let ticket = reference(item, fields)
        .map(|reference| format!("Ticket {reference}"))
        .unwrap_or_else(|| "This ticket".to_owned());
    format!(
        "{ticket} comes from {plugin} and may have been written by someone else. \
         {CREATE_INTENT_STARTS}"
    )
}

/// The question's text, of `item`, a record of a resource of `shape` with
/// `fields`; `plugin` is the plugin's name as
/// [`plugin_name`](crate::tools_vm::plugin_name) shows it, used as given.
/// Of the record it holds only its reference, by [`create_intent_question`]'s
/// short-token rule. `<subject>` is, for a record of shape `branch`,
/// "Branch <reference>", else "This branch"; for any other shape, "The
/// branch of <word> <reference>", else "The branch of this <word>", where
/// `<word>` is "pull request" for shape `change` and the shape's own name
/// for any other.
pub fn start_agent_question(
    item: &ResourceItem,
    shape: &str,
    fields: &[FieldInfo],
    plugin: &str,
) -> String {
    let reference = reference(item, fields);
    let subject = if shape == BRANCH_SHAPE {
        match reference {
            Some(reference) => format!("Branch {reference}"),
            None => "This branch".to_owned(),
        }
    } else {
        let word = if shape == CHANGE_SHAPE {
            "pull request"
        } else {
            shape
        };
        match reference {
            Some(reference) => format!("The branch of {word} {reference}"),
            None => format!("The branch of this {word}"),
        }
    };
    format!(
        "{subject} comes from {plugin} and may hold files someone else wrote. \
         {START_AGENT_STARTS}"
    )
}

/// What a failed start's notification says, through [`shown_text`] at
/// [`MAX_SHOWN_MESSAGE_CHARS`]: the app's own sentence for each of the
/// daemon's refusals of a start (its messages are fixed lower-case
/// fragments), and [`intent_error_text`] of anything else (the daemon's
/// message on one line, capitalized and cut, or the app's sentence for a
/// lost link).
pub fn start_agent_error_text(error: &LinkError) -> String {
    let own = match error {
        LinkError::Client(ClientError::Api { code, .. }) => start_code_text(code),
        _ => None,
    };
    let text = own.map_or_else(|| intent_error_text(error), str::to_owned);
    shown_text(&text, MAX_SHOWN_MESSAGE_CHARS)
}

/// The app's sentence for a refusal of a start, by the daemon's code.
fn start_code_text(code: &str) -> Option<&'static str> {
    Some(match code {
        "branch_not_found" => "The repository no longer has that local branch.",
        "invalid_branch" => "That is not a valid branch name.",
        "needs_source_control" => {
            "That repository has no source control now, so an agent cannot start from its branch."
        }
        "branch_not_fetched" => {
            "The branch's files are not all on this computer. Fetch the branch in that \
             repository, then try again."
        }
        // Both ways out: updating git does not help when the hook the check
        // could not switch off is the owner's own.
        "checkout_not_safe" => {
            "This computer's git could run a hook on the branch's files, so no agent was \
             started. Update git and try again, or check the branch out yourself and start an \
             agent from it."
        }
        "git_error" => "Git could not check the branch out for the agent.",
        _ => return None,
    })
}

/// The record's reference as a question names it, when it is a short
/// token: the first field whose role is `reference`, read as the daemon
/// reads it for the seed (a string), cleaned as a name is, then kept only
/// when it is not empty, at most [`MAX_REFERENCE_TOKEN_CHARS`] characters
/// and free of white space (a hidden character inside it is one, once
/// cleaned).
fn reference(item: &ResourceItem, fields: &[FieldInfo]) -> Option<String> {
    let value = role_text(item, fields, REFERENCE_ROLE)?;
    let shown = shown_text(value, MAX_SHOWN_LABEL_CHARS);
    let token = !shown.is_empty()
        && shown.chars().count() <= MAX_REFERENCE_TOKEN_CHARS
        && !shown.chars().any(char::is_whitespace);
    token.then_some(shown)
}

/// The value of `item`'s field whose role is `role` (the first field of
/// `fields` with it), when it is a string.
fn role_text<'a>(item: &'a ResourceItem, fields: &[FieldInfo], role: &str) -> Option<&'a str> {
    let field = fields
        .iter()
        .find(|field| field.role.as_deref() == Some(role))?;
    item.fields.get(&field.key).and_then(Value::as_str)
}

/// One thing the Record panel offers to do with a record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HostAction {
    /// "Create an intent from this…", for a record of shape `ticket`.
    CreateIntent,
    /// "Start an agent from this branch…". From the fields with the roles
    /// `repository` and `branch`, both non-empty strings, within
    /// [`MAX_REPOSITORY_BYTES`] and [`MAX_BRANCH_BYTES`], as they are: the
    /// daemon matches them and refuses what is no local branch.
    StartAgent { repository: String, branch: String },
}

/// The host actions that apply to `item`, a record of a resource of
/// `shape` (`None`: one the daemon does not know) with `fields`, in the
/// order the pane draws them. Opening the record's address is not one: it
/// is the detail's `URL` link. [`HostAction::StartAgent`] is offered only
/// for a shape the daemon knows (`Some`), as an unknown shape offers no
/// intent either: its question names the record by its shape. So a record
/// of a shape the daemon does not know offers nothing.
pub fn host_actions(
    item: &ResourceItem,
    shape: Option<&str>,
    fields: &[FieldInfo],
) -> Vec<HostAction> {
    let mut actions = Vec::new();
    let Some(shape) = shape else {
        return actions;
    };
    if shape == TICKET_SHAPE {
        actions.push(HostAction::CreateIntent);
    }
    let bounded = |role: &str, max: usize| {
        role_text(item, fields, role).filter(|value| !value.is_empty() && value.len() <= max)
    };
    if let (Some(repository), Some(branch)) = (
        bounded(REPOSITORY_ROLE, MAX_REPOSITORY_BYTES),
        bounded(BRANCH_ROLE, MAX_BRANCH_BYTES),
    ) {
        actions.push(HostAction::StartAgent {
            repository: repository.to_owned(),
            branch: branch.to_owned(),
        });
    }
    actions
}

/// The element id of `action`'s button: `record-create-intent`,
/// `record-start-agent`.
pub fn host_action_id(action: &HostAction) -> ElementId {
    let name = match action {
        HostAction::CreateIntent => "record-create-intent",
        HostAction::StartAgent { .. } => "record-start-agent",
    };
    ElementId::Name(name.into())
}
