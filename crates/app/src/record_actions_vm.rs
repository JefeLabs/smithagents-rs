//! What the Record panel offers to do with the record it shows, its host
//! actions ([`host_actions`]), and what each says. Opening the record's
//! address is not one: it is the detail's `URL` link.
//!
//! - A ticket (a resource of shape `ticket`) offers "Create an intent from
//!   this…" ([`HostAction::CreateIntent`]). It asks first
//!   ([`create_intent_question`]): a ticket is its author's text, often a
//!   stranger's, and creating the intent has a model read it. The question
//!   is the app's own sentence: of the record it holds only its reference,
//!   cleaned as a name is ([`shown_text`] at [`MAX_SHOWN_LABEL_CHARS`]),
//!   and only when that is a short token ([`MAX_REFERENCE_TOKEN_CHARS`]),
//!   never its title or its body.

use gpui_kit::ElementId;
use serde_json::Value;
use smithagents_core::plugin::{FieldInfo, ResourceItem};

use crate::tools_vm::{shown_text, MAX_SHOWN_LABEL_CHARS};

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
/// app's sentence ("Ticket #7 (checked and approved by your team) was
/// written by …"). For anything else the question says "This ticket".
pub const MAX_REFERENCE_TOKEN_CHARS: usize = 32;

/// The shape of a resource whose records are tickets.
const TICKET_SHAPE: &str = "ticket";
/// The role of the field that holds what people call a record (`#7`).
const REFERENCE_ROLE: &str = "reference";

/// What the question says of what creating the intent starts, after
/// "<ticket> was written by its author on <plugin>, not by you.".
const CREATE_INTENT_STARTS: &str = "Creating the intent starts polishing: a model reads the \
     ticket's title and body, and the repository, to draft it. Nothing else starts: no agent \
     runs until you start one.";

/// What the question asks before an intent is made from `item`: whose text
/// the ticket is, what creating the intent starts, and that nothing else
/// starts. `<ticket>` is "Ticket <reference>", the record's `reference`
/// field (the field of `fields` whose role is `reference`, a string)
/// through [`shown_text`] at [`MAX_SHOWN_LABEL_CHARS`], when what is left is
/// a short token: at most [`MAX_REFERENCE_TOKEN_CHARS`] characters and no
/// white space. Else it is "This ticket". `plugin` is the plugin's name as
/// [`plugin_name`](crate::tools_vm::plugin_name) shows it, used as given:
/// the installed plugin's own text.
pub fn create_intent_question(item: &ResourceItem, fields: &[FieldInfo], plugin: &str) -> String {
    let ticket = reference(item, fields)
        .map(|reference| format!("Ticket {reference}"))
        .unwrap_or_else(|| "This ticket".to_owned());
    format!("{ticket} was written by its author on {plugin}, not by you. {CREATE_INTENT_STARTS}")
}

/// The record's reference as the question names it, when it is a short
/// token: the first field whose role is `reference`, read as the daemon
/// reads it for the seed (a string), cleaned as a name is, then kept only
/// when it is not empty, at most [`MAX_REFERENCE_TOKEN_CHARS`] characters
/// and free of white space (a hidden character inside it is one, once
/// cleaned).
fn reference(item: &ResourceItem, fields: &[FieldInfo]) -> Option<String> {
    let field = fields
        .iter()
        .find(|field| field.role.as_deref() == Some(REFERENCE_ROLE))?;
    let value = item.fields.get(&field.key).and_then(Value::as_str)?;
    let shown = shown_text(value, MAX_SHOWN_LABEL_CHARS);
    let token = !shown.is_empty()
        && shown.chars().count() <= MAX_REFERENCE_TOKEN_CHARS
        && !shown.chars().any(char::is_whitespace);
    token.then_some(shown)
}

/// One thing the Record panel offers to do with a record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HostAction {
    /// "Create an intent from this…", for a record of shape `ticket`.
    CreateIntent,
}

/// The host actions that apply to `item`, a record of a resource of
/// `shape` (`None`: one the daemon does not know) with `fields`, in the
/// order the pane draws them. Opening the record's address is not one: it
/// is the detail's `URL` link.
pub fn host_actions(
    item: &ResourceItem,
    shape: Option<&str>,
    fields: &[FieldInfo],
) -> Vec<HostAction> {
    // Only the shape decides for now: no action yet reads the record or
    // its fields.
    let _ = (item, fields);
    let mut actions = Vec::new();
    if shape == Some(TICKET_SHAPE) {
        actions.push(HostAction::CreateIntent);
    }
    actions
}

/// The element id of `action`'s button: `record-create-intent`.
pub fn host_action_id(action: &HostAction) -> ElementId {
    let name = match action {
        HostAction::CreateIntent => "record-create-intent",
    };
    ElementId::Name(name.into())
}
