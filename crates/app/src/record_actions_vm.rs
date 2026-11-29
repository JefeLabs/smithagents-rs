//! What the Record panel offers to do with the record it shows, its host
//! actions ([`host_actions`]), and what each says. Opening the record's
//! address is not one: it is the detail's `URL` link.
//!
//! - A ticket (a resource of shape `ticket`) offers "Create an intent from
//!   this…" ([`HostAction::CreateIntent`]). It asks first
//!   ([`create_intent_question`]): a ticket is its author's text, often a
//!   stranger's, and creating the intent has a model read it. The question
//!   is the app's own sentence: of the record it holds only its reference,
//!   as a name is shown ([`shown_text`] at [`MAX_SHOWN_LABEL_CHARS`]), never
//!   its title or its body.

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
/// field (the field of `fields` whose role is `reference`, a string with
/// something to show) through [`shown_text`] at [`MAX_SHOWN_LABEL_CHARS`],
/// else "This ticket"; `plugin` is the plugin's name as
/// [`plugin_name`](crate::tools_vm::plugin_name) shows it, used as given.
pub fn create_intent_question(item: &ResourceItem, fields: &[FieldInfo], plugin: &str) -> String {
    let ticket = reference(item, fields)
        .map(|reference| format!("Ticket {reference}"))
        .unwrap_or_else(|| "This ticket".to_owned());
    format!("{ticket} was written by its author on {plugin}, not by you. {CREATE_INTENT_STARTS}")
}

/// The record's reference as shown, when it has one with something to
/// show: the first field whose role is `reference`, read as the daemon
/// reads it for the seed (a string), on one line and cut as a name is.
fn reference(item: &ResourceItem, fields: &[FieldInfo]) -> Option<String> {
    let field = fields
        .iter()
        .find(|field| field.role.as_deref() == Some(REFERENCE_ROLE))?;
    let value = item.fields.get(&field.key).and_then(Value::as_str)?;
    Some(shown_text(value, MAX_SHOWN_LABEL_CHARS)).filter(|shown| !shown.is_empty())
}

/// One thing the Record panel offers to do with a record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HostAction {
    /// "Create an intent from this…", for a record of shape `ticket`.
    CreateIntent,
}

/// The host actions that apply to `_item`, a record of a resource of
/// `shape` (`None`: one the daemon does not know) with `_fields`, in the
/// order the pane draws them. Opening the record's address is not one: it
/// is the detail's `URL` link. Only the shape decides for now.
pub fn host_actions(
    _item: &ResourceItem,
    shape: Option<&str>,
    _fields: &[FieldInfo],
) -> Vec<HostAction> {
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
