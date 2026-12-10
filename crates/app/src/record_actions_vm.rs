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
//!   else, and creating the intent has a model read it, and a repository.
//!   Which repository is [`ticket_repo`]'s: the ticket's own, which the
//!   daemon finds or refuses, or, for a ticket that names none, the one the
//!   create screen would preselect, which the question names.
//! - A record with a repository and a branch (a pull request, a branch)
//!   offers "Start an agent from this branch…" ([`HostAction::StartAgent`]).
//!   It asks first ([`start_agent_question`]): what is checked out is the
//!   branch of that name in the repository, as it is, its files may be
//!   someone else's, and once the agent is sent a message they can instruct
//!   it, on the Workspace's runtime: this computer, or another machine
//!   ([`start_place`]). A refused start says what to do
//!   ([`start_agent_error_text`]).
//! - A repository's record (a resource of shape `repository`) offers "Clone to
//!   <runtime>…" ([`HostAction::Clone`]) when its own address is one a clone
//!   takes and no repository on the runtime has that identity yet; while the
//!   hosts are not known it offers nothing. It asks for a folder of the runtime
//!   ([`clone_folder_label`], [`CLONE_FOLDER_HELP`]), and the answer is a
//!   notification ([`cloned_text`], [`CLONE_FAILED_TITLE`]).
//! - A record the daemon links to agents or intents offers "Open agent" and
//!   "Open intent" ([`HostAction::OpenAgent`], [`HostAction::OpenIntent`]),
//!   made by [`link_actions`] from the daemon's answer and what the model
//!   holds, never by [`host_actions`]. They ask nothing first: they only open
//!   what already exists. [`link_basis`] is what a link depends on in the
//!   model, so the links are asked again only when it changes.

use std::fmt;
use std::path::PathBuf;

use gpui_kit::ElementId;
use serde_json::Value;
use smithagents_client::ClientError;
use smithagents_core::agent::{Agent, Repo, MAX_BRANCH_BYTES, MAX_REPOSITORY_BYTES};
use smithagents_core::hosts::{record_clone_address, RepoHost};
use smithagents_core::ids::{AgentId, IntentId, RepoId};
use smithagents_core::intent::Intent;
use smithagents_core::plugin::{FieldInfo, RecordLinks, ResourceItem};

use crate::intent_vm::{default_repo, intent_error_text};
use crate::link::LinkError;
use crate::tools_vm::{shown_text, MAX_SHOWN_LABEL_CHARS, MAX_SHOWN_MESSAGE_CHARS};
use crate::view_models::repo_title;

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
/// The shape of a resource whose records are repositories.
const REPOSITORY_SHAPE: &str = "repository";
/// The role of the field that holds a repository's https clone address.
const CLONE_URL_ROLE: &str = "clone_url";

/// What the question says of what creating the intent starts, after
/// "<ticket> comes from <plugin> and may have been written by someone
/// else.", for a ticket that names its repository: the daemon reads the
/// ticket's own, or refuses.
const CREATE_INTENT_STARTS: &str = "Creating the intent starts polishing: a model reads the \
     ticket's title and body, and the repository, to draft it. Nothing else starts: no agent \
     runs until you start one.";

/// The repository an intent made from a ticket goes to, as the app asks
/// for it ([`ticket_repo`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TicketRepo {
    /// The ticket names its repository (a non-empty string in its field
    /// whose role is `repository`, as the daemon reads it). The request
    /// names none ([`TicketRepo::repo_id`]): the daemon makes the intent in
    /// the source repository whose `origin` is the ticket's, or refuses.
    Record,
    /// The ticket names none: the repository the create screen would
    /// preselect ([`default_repo`]), named as the question names it (its
    /// folder's name through [`shown_text`] at [`MAX_SHOWN_LABEL_CHARS`]).
    Default { id: RepoId, name: String },
    /// The ticket names none and the Workspace has no repository: the
    /// request names none, and the daemon refuses it.
    Missing,
}

impl TicketRepo {
    /// The `repo_id` the request sends.
    pub fn repo_id(&self) -> Option<RepoId> {
        match self {
            TicketRepo::Default { id, .. } => Some(*id),
            TicketRepo::Record | TicketRepo::Missing => None,
        }
    }
}

/// Which repository an intent made from `item`, a ticket with `fields`,
/// asks for, at the press: [`TicketRepo::Record`] when it names its own,
/// else the create screen's default among `repos` (`last_used` while it
/// still exists, else the oldest), else [`TicketRepo::Missing`]. So an
/// intent never lands in a repository the question did not name.
pub fn ticket_repo(
    item: &ResourceItem,
    fields: &[FieldInfo],
    repos: &[Repo],
    last_used: Option<RepoId>,
) -> TicketRepo {
    if role_text(item, fields, REPOSITORY_ROLE).is_some_and(|value| !value.is_empty()) {
        return TicketRepo::Record;
    }
    let chosen =
        default_repo(repos, last_used).and_then(|id| repos.iter().find(|repo| repo.id == id));
    match chosen {
        Some(repo) => TicketRepo::Default {
            id: repo.id,
            name: shown_text(&repo_title(&repo.path), MAX_SHOWN_LABEL_CHARS),
        },
        None => TicketRepo::Missing,
    }
}

/// What the question asks before an intent is made from `item`: where the
/// ticket comes from, that someone else may have written it, what creating
/// the intent starts, and that nothing else starts. `<ticket>` is "Ticket
/// <reference>", the record's `reference` field (the field of `fields`
/// whose role is `reference`, a string) through [`shown_text`] at
/// [`MAX_SHOWN_LABEL_CHARS`], when what is left is a short token: at most
/// [`MAX_REFERENCE_TOKEN_CHARS`] characters and no white space. Else it is
/// "This ticket". `plugin` is the plugin's name as
/// [`plugin_name`](crate::tools_vm::plugin_name) shows it, used as given:
/// the installed plugin's own text. `repo` is [`ticket_repo`]'s answer:
/// for [`TicketRepo::Default`] the question names the repository a model
/// will read ("…, and the repository <name>, to draft it.").
pub fn create_intent_question(
    item: &ResourceItem,
    fields: &[FieldInfo],
    plugin: &str,
    repo: &TicketRepo,
) -> String {
    let ticket = reference(item, fields)
        .map(|reference| format!("Ticket {reference}"))
        .unwrap_or_else(|| "This ticket".to_owned());
    let starts = match repo {
        TicketRepo::Default { name, .. } => format!(
            "Creating the intent starts polishing: a model reads the ticket's title and body, \
             and the repository {name}, to draft it. Nothing else starts: no agent runs until \
             you start one."
        ),
        TicketRepo::Record | TicketRepo::Missing => CREATE_INTENT_STARTS.to_owned(),
    };
    format!("{ticket} comes from {plugin} and may have been written by someone else. {starts}")
}

/// Where the checkout and the agent's commands of a start happen: the open
/// Workspace's runtime, this computer or another machine. A Workspace is the
/// grouping made in the app, never a machine, so the question names the
/// runtime and never the Workspace.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StartPlace {
    /// The runtime is this computer.
    ThisComputer,
    /// The runtime is another machine, named `runtime` in a sentence.
    AnotherMachine { runtime: String },
}

/// The [`StartPlace`] of the open runtime: another machine, named
/// `runtime`, when `remote`, else this computer. `runtime` is the open
/// runtime's name in a sentence ([`ShellState::runtime_name`]), as the
/// banner says it.
///
/// [`ShellState::runtime_name`]: crate::shell_state::ShellState::runtime_name
pub fn start_place(runtime: &str, remote: bool) -> StartPlace {
    if remote {
        StartPlace::AnotherMachine {
            runtime: runtime.to_owned(),
        }
    } else {
        StartPlace::ThisComputer
    }
}

/// The question's text, of `item`, a record of a resource of `shape` with
/// `fields`; `plugin` is the plugin's name as
/// [`plugin_name`](crate::tools_vm::plugin_name) shows it, used as given;
/// `place` is [`start_place`]'s, where the checkout and the agent's
/// commands happen. It says that the record is the plugin's, that what is
/// checked out is the branch of that name in the repository there, as it is
/// (nothing fetched), that its files may be someone else's, what the
/// checkout runs and does not, and what a message to the agent then allows:
/// "your local branch …, on this computer" on this computer, and "the
/// branch of that name in the repository on <runtime>, as it is there now
/// …, on that machine" on another, `<runtime>` being the runtime's name in
/// a sentence ([`StartPlace::AnotherMachine`]). Of the record
/// it holds only its reference, by [`create_intent_question`]'s short-token
/// rule. `<subject>` is, for a record of shape `branch`, "Branch
/// <reference>", else "This branch"; for any other shape, "The branch of
/// <word> <reference>", else "The branch of this <word>", where `<word>` is
/// "pull request" for shape `change` and the shape's own name for any
/// other.
pub fn start_agent_question(
    item: &ResourceItem,
    shape: &str,
    fields: &[FieldInfo],
    plugin: &str,
    place: &StartPlace,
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
    let (checks_out, there) = match place {
        StartPlace::ThisComputer => (
            "your local branch of that name, as it is now, into a new worktree on this computer"
                .to_owned(),
            "on this computer",
        ),
        StartPlace::AnotherMachine { runtime } => (
            format!(
                "the branch of that name in the repository on {runtime}, as it is there now, \
                 into a new worktree on that machine"
            ),
            "on that machine",
        ),
    };
    format!(
        "{subject} is listed by {plugin}. Starting checks out {checks_out}: nothing is fetched, \
         so it may not be the latest, and it may hold files someone else wrote. No git hook runs \
         on them. Git LFS files stay as pointers. No agent runs until you send it a message. Once \
         you do, the branch's own files can instruct the agent and run commands {there}."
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
        // Nothing a start can do helps: what it does not download arrives
        // only with a checkout by hand, which runs the owner's hooks.
        "branch_not_fetched" => {
            "Some of the branch's files are not in that repository (it is a partial clone), and \
             nothing is downloaded for a start, so no agent was started. They arrive when the \
             branch is checked out there by hand; your own git hooks then run on its files."
        }
        // Never a plain checkout without saying what it runs: the action
        // exists so that none of the owner's hooks runs on these files.
        "checkout_not_safe" => {
            "SmithAgents could not make sure that none of your git hooks would run on the \
             branch's files, so nothing was checked out and no agent was started. If you check \
             the branch out yourself, your own git hooks run on its files."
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
#[derive(Clone, PartialEq, Eq)]
pub enum HostAction {
    /// "Create an intent from this…", for a record of shape `ticket`.
    CreateIntent,
    /// "Start an agent from this branch…". From the fields with the roles
    /// `repository` and `branch`, both non-empty strings, within
    /// [`MAX_REPOSITORY_BYTES`] and [`MAX_BRANCH_BYTES`], as they are: the
    /// daemon matches them and refuses what is no local branch.
    StartAgent { repository: String, branch: String },
    /// "Clone to <runtime>…", for a record of shape `repository` whose `clone_url` value
    /// [`record_clone_address`] takes for its `repository` value, when the hosts are known
    /// and none of them has that identity. The address is that one, as the record has it.
    Clone { identity: String, address: String },
    /// "Open agent": the linked agents the model holds, in the daemon's order.
    OpenAgent { agents: Vec<AgentId> },
    /// "Open intent": the linked intents the model holds, in the daemon's order.
    OpenIntent { intents: Vec<IntentId> },
}

impl fmt::Debug for HostAction {
    /// The variant only: a repository, a branch and an address are the plugin's text.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            HostAction::CreateIntent => "CreateIntent",
            HostAction::StartAgent { .. } => "StartAgent",
            HostAction::Clone { .. } => "Clone",
            HostAction::OpenAgent { .. } => "OpenAgent",
            HostAction::OpenIntent { .. } => "OpenIntent",
        })
    }
}

/// The button of [`HostAction::Clone`] on `runtime`, a name as the banner says it. It ends
/// with "…" because it asks for a folder first.
#[must_use]
pub fn clone_label(runtime: &str) -> String {
    format!("Clone to {runtime}…")
}

/// The title of the clone's dialog.
#[must_use]
pub fn clone_title(identity: &str) -> String {
    format!("Clone {identity}")
}

/// The label and accessible name of the clone's folder field.
#[must_use]
pub fn clone_folder_label(runtime: &str) -> String {
    format!("Folder on {runtime}")
}

/// What is said under the clone's folder field.
pub const CLONE_FOLDER_HELP: &str = "A folder that is missing or empty, outside SmithAgents' own folder. The repository is added to Source repositories.";

/// What the notification of a clone that finished says.
#[must_use]
pub fn cloned_text(identity: &str, path: &str) -> String {
    format!("Cloned {identity} into {path}.")
}

/// The title of the notification of a clone that failed.
pub const CLONE_FAILED_TITLE: &str = "Could not clone the repository";

/// The host actions that apply to `item`, a record of a resource of
/// `shape` (`None`: one the daemon does not know) with `fields`, in the
/// order the pane draws them. Opening the record's address is not one: it
/// is the detail's `URL` link. [`HostAction::StartAgent`] is offered only
/// for a shape the daemon knows (`Some`), as an unknown shape offers no
/// intent either: its question names the record by its shape. So a record
/// of a shape the daemon does not know offers nothing. [`HostAction::Clone`]
/// is offered after them for a record of shape `repository`, from `hosts`
/// (each repository's host on the runtime, `None` while they are not known).
pub fn host_actions(
    item: &ResourceItem,
    shape: Option<&str>,
    fields: &[FieldInfo],
    hosts: Option<&[RepoHost]>,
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
    if shape == REPOSITORY_SHAPE {
        actions.extend(clone_action(item, fields, hosts));
    }
    actions
}

/// The clone `item`, a repository's record, offers: its own address, which no repository
/// here has the identity of. Nothing while the hosts are not known.
fn clone_action(
    item: &ResourceItem,
    fields: &[FieldInfo],
    hosts: Option<&[RepoHost]>,
) -> Option<HostAction> {
    let hosts = hosts?;
    let repository = role_text(item, fields, REPOSITORY_ROLE)?;
    let url = role_text(item, fields, CLONE_URL_ROLE)?;
    let address = record_clone_address(repository, url)?;
    let here = hosts.iter().any(|host| {
        host.identity
            .as_deref()
            .is_some_and(|identity| identity.eq_ignore_ascii_case(address.identity()))
    });
    (!here).then(|| HostAction::Clone {
        identity: address.identity().to_owned(),
        address: address.address().to_owned(),
    })
}

/// The element id of `action`'s button: `record-create-intent`,
/// `record-start-agent` or `record-clone`.
pub fn host_action_id(action: &HostAction) -> ElementId {
    let name = match action {
        HostAction::CreateIntent => "record-create-intent",
        HostAction::StartAgent { .. } => "record-start-agent",
        HostAction::Clone { .. } => "record-clone",
        HostAction::OpenAgent { .. } => "record-open-agent",
        HostAction::OpenIntent { .. } => "record-open-intent",
    };
    ElementId::Name(name.into())
}

/// The button of [`HostAction::OpenAgent`]. It opens the agent's chat, so it
/// asks nothing first.
pub const OPEN_AGENT_LABEL: &str = "Open agent";
/// The button of [`HostAction::OpenIntent`]. It opens the intent's view, so it
/// asks nothing first.
pub const OPEN_INTENT_LABEL: &str = "Open intent";

/// What `links` offers now: [`HostAction::OpenAgent`] with each linked agent
/// `agents` holds (the open agents), then [`HostAction::OpenIntent`] with each
/// linked intent `intents` holds, each in the daemon's order, once however
/// often the daemon names it, and left out when it holds none. Never asks
/// first. The daemon links only what it holds, and the model may hold less
/// (an agent closed since the answer).
pub fn link_actions(
    links: &RecordLinks,
    agents: &[&Agent],
    intents: &[&Intent],
) -> Vec<HostAction> {
    let mut held_agents: Vec<AgentId> = Vec::new();
    for id in &links.agents {
        if !held_agents.contains(id) && agents.iter().any(|agent| agent.id == *id) {
            held_agents.push(*id);
        }
    }
    let mut held_intents: Vec<IntentId> = Vec::new();
    for id in &links.intents {
        if !held_intents.contains(id) && intents.iter().any(|intent| intent.id == *id) {
            held_intents.push(*id);
        }
    }
    let mut actions = Vec::new();
    if !held_agents.is_empty() {
        actions.push(HostAction::OpenAgent {
            agents: held_agents,
        });
    }
    if !held_intents.is_empty() {
        actions.push(HostAction::OpenIntent {
            intents: held_intents,
        });
    }
    actions
}

/// What a record's links depend on in the model: each open agent's id,
/// repository, branch and folder, and each intent's id, sorted by id. Not an
/// agent's state, name or messages, so a turn asks nothing again.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkBasis {
    agents: Vec<(AgentId, RepoId, Option<String>, PathBuf)>,
    intents: Vec<IntentId>,
}

/// The [`LinkBasis`] of `agents` and `intents`.
pub fn link_basis(agents: &[&Agent], intents: &[&Intent]) -> LinkBasis {
    let mut agents: Vec<_> = agents
        .iter()
        .map(|agent| {
            (
                agent.id,
                agent.repo_id,
                agent.branch.clone(),
                agent.worktree_path.clone(),
            )
        })
        .collect();
    agents.sort_by_key(|entry| entry.0);
    let mut intents: Vec<IntentId> = intents.iter().map(|intent| intent.id).collect();
    intents.sort();
    LinkBasis { agents, intents }
}

/// A menu entry of several linked agents: `record-open-agent-<id>`.
pub fn open_agent_entry_id(id: AgentId) -> ElementId {
    ElementId::Name(format!("record-open-agent-{id}").into())
}

/// A menu entry of several linked intents: `record-open-intent-<id>`.
pub fn open_intent_entry_id(id: IntentId) -> ElementId {
    ElementId::Name(format!("record-open-intent-{id}").into())
}

/// The entry's text for `agent`: its name, on one line and cut.
pub fn agent_entry_text(agent: &Agent) -> String {
    shown_text(&agent.name, MAX_SHOWN_LABEL_CHARS)
}

/// The entry's text for `intent`: its title, or its slug when nothing of the
/// title is left, on one line and cut.
pub fn intent_entry_text(intent: &Intent) -> String {
    let title = shown_text(&intent.content.title, MAX_SHOWN_LABEL_CHARS);
    if title.is_empty() {
        shown_text(&intent.slug, MAX_SHOWN_LABEL_CHARS)
    } else {
        title
    }
}
