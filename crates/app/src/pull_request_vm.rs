//! What the pull request's form is made of, as the app decides it: who is offered one, the
//! form's fields, their start and its first line, and the request its button sends. The
//! words that name a repository, a branch, a plugin or a ticket are the daemon's or a
//! plugin's: they go through `shown_text`.
//!
//! GPUI-free.

use serde_json::Value;
use smithagents_core::agent::{Agent, Delivery, Isolation};
use smithagents_core::hosts::{
    ClosesIssue, OpenPullRequest, PullRequestDraft, RepoHost, RepoHostState,
};
use smithagents_core::intent::Intent;

use crate::form_vm::{Entry, FieldKind, FormField};
use crate::tools_vm::{shown_text, MAX_SHOWN_LABEL_CHARS};

/// The button that opens the form.
pub const OPEN_PULL_REQUEST_LABEL: &str = "Open pull request…";
/// The notification's title when the draft cannot be read.
pub const PULL_REQUEST_FAILED: &str = "Could not open a pull request";
/// The form's title.
pub const FORM_TITLE: &str = "Open a pull request";

/// How many characters of a commit are shown, as the bar shows a delivery's.
const SHORT_COMMIT: usize = 7;

/// `text` as a name is shown.
fn shown(text: &str) -> String {
    shown_text(text, MAX_SHOWN_LABEL_CHARS)
}

/// `From <head> into <base> on <identity>. Nothing is sent until you approve the request
/// <plugin name> plans.`
#[must_use]
pub fn form_first_line(draft: &PullRequestDraft) -> String {
    format!(
        "From {} into {} on {}. Nothing is sent until you approve the request {} plans.",
        shown(&draft.head),
        shown(&draft.base),
        shown(&draft.repository),
        shown(&draft.plugin_name),
    )
}

/// `It opens from what was last delivered, <first 7 characters of its commit>, not from
/// commits made since.`
#[must_use]
pub fn delivered_note(delivery: &Delivery) -> String {
    let short: String = delivery.commit.chars().take(SHORT_COMMIT).collect();
    format!("It opens from what was last delivered, {short}, not from commits made since.")
}

/// The form's first line: [`form_first_line`], then, for an agent that was delivered, a space
/// and [`delivered_note`]. Only a container agent has a stored delivery (only Deliver changes
/// writes one); a worktree agent's pull request opens from its branch as it is on the host.
#[must_use]
pub fn first_line_for(draft: &PullRequestDraft, delivered: Option<&Delivery>) -> String {
    match delivered {
        Some(delivery) => format!("{} {}", form_first_line(draft), delivered_note(delivery)),
        None => form_first_line(draft),
    }
}

/// `Close <reference> when it merges: <title>`, the ticket's words as they are shown.
#[must_use]
pub fn closes_label(closes: &ClosesIssue) -> String {
    format!(
        "Close {} when it merges: {}",
        shown(&closes.reference),
        shown(&closes.title)
    )
}

/// The design's rule: an open agent with a branch, not of a Feedback idea, a container agent
/// only once delivered, whose repository's host is `ready` with `pull_requests` and `listed`.
/// An agent whose intent is not loaded yet (`intent_id` set, `intent` `None`, `intents_loaded`
/// false) is not offered one yet: it may be an idea's, which the daemon refuses.
#[must_use]
pub fn pull_request_offered(
    agent: &Agent,
    host: Option<&RepoHost>,
    intent: Option<&Intent>,
    intents_loaded: bool,
) -> bool {
    if agent.closed_at.is_some() || agent.branch.is_none() {
        return false;
    }
    if agent.isolation == Isolation::Container && agent.delivery.is_none() {
        return false;
    }
    if agent.intent_id.is_some() {
        match intent {
            Some(intent) => {
                if intent.feedback_origin().is_some_and(|o| o.idea.is_some()) {
                    return false;
                }
            }
            None if !intents_loaded => return false,
            None => {}
        }
    }
    host.is_some_and(|host| host.state == RepoHostState::Ready && host.pull_requests && host.listed)
}

fn field(key: &str, label: String, kind: FieldKind, required: bool) -> FormField {
    FormField {
        key: key.to_owned(),
        label,
        kind,
        required,
    }
}

/// The form's fields: `title` (Text, "Title", required), `body` (Multiline, "Description"),
/// `base` (Text, "Into branch", required), `draft` (Bool, "Open as a draft", when
/// `offers_draft`), `closes` (Bool, [`closes_label`], when the draft has `closes`).
#[must_use]
pub fn form_fields(draft: &PullRequestDraft) -> Vec<FormField> {
    let mut fields = vec![
        field("title", "Title".to_owned(), FieldKind::Text, true),
        field(
            "body",
            "Description".to_owned(),
            FieldKind::Multiline,
            false,
        ),
        field("base", "Into branch".to_owned(), FieldKind::Text, true),
    ];
    if draft.offers_draft {
        fields.push(field(
            "draft",
            "Open as a draft".to_owned(),
            FieldKind::Bool,
            false,
        ));
    }
    if let Some(closes) = &draft.closes {
        fields.push(field(
            "closes",
            closes_label(closes),
            FieldKind::Bool,
            false,
        ));
    }
    fields
}

/// The draft's values, one for each of [`form_fields`]: title, body, base, `draft` as
/// drafted, `closes` ticked.
#[must_use]
pub fn form_entries(draft: &PullRequestDraft) -> Vec<Entry> {
    let mut entries = vec![
        Entry::Text(draft.title.clone()),
        Entry::Text(draft.body.clone()),
        Entry::Text(draft.base.clone()),
    ];
    if draft.offers_draft {
        entries.push(Entry::Bool(draft.draft));
    }
    if draft.closes.is_some() {
        entries.push(Entry::Bool(true));
    }
    entries
}

/// What `Review plan…` sends, from the form's values (`InputForm::values`): a missing text is
/// empty, a missing box is not ticked.
#[must_use]
pub fn open_request(values: &Value) -> OpenPullRequest {
    let text = |key: &str| {
        values
            .get(key)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned()
    };
    let ticked = |key: &str| values.get(key).and_then(Value::as_bool).unwrap_or(false);
    OpenPullRequest {
        title: text("title"),
        body: text("body"),
        base: text("base"),
        draft: ticked("draft"),
        closes: ticked("closes"),
    }
}
