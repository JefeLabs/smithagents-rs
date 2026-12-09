//! The texts and rules of Deliver, derived without GPUI so they can be unit-tested.
//!
//! A container agent's bar offers Deliver; the daemon's answer says what was pushed, and the
//! bar shows it with the compare page when the address is one a person may open.

use smithagents_core::agent::{Agent, AgentState, DeliverAnswer, Isolation};
use url::Url;

/// The button's label.
pub const DELIVER_LABEL: &str = "Deliver changes";
/// The button's label while a Deliver runs.
pub const DELIVERING_LABEL: &str = "Delivering…";
/// The compare page's button.
pub const OPEN_COMPARE_LABEL: &str = "Open compare page";
/// The note under a delivery that left changes behind.
pub const UNCOMMITTED_TEXT: &str = "Some changes are not committed, so they were not pushed.";
/// The title of a delivery that failed.
pub const DELIVER_FAILED: &str = "Could not deliver the changes";

/// How many characters of a commit the line shows, and the pull request's form says.
pub(crate) const SHORT_COMMIT: usize = 7;

/// Whether `agent` can deliver: a container agent that is not at work or waiting on someone.
pub fn can_deliver(agent: &Agent) -> bool {
    agent.isolation == Isolation::Container
        && matches!(agent.state, AgentState::Idle | AgentState::Done)
}

/// What a delivery says: "Delivered 1a2b3c4 to origin as agent/mercury-1a2b3c4d."
pub fn delivered_text(commit: &str, branch: &str) -> String {
    let short: String = commit.chars().take(SHORT_COMMIT).collect();
    format!("Delivered {short} to origin as {branch}.")
}

/// `url` when it is an `http` or `https` address, which are the only pages the bar opens.
pub fn compare_page(url: Option<&str>) -> Option<String> {
    let url = url?;
    let parsed = Url::parse(url).ok()?;
    matches!(parsed.scheme(), "http" | "https").then(|| url.to_owned())
}

/// What the bar shows of a delivery.
#[derive(Clone, PartialEq, Eq)]
pub struct DeliveryVm {
    /// What was pushed ([`delivered_text`]).
    pub line: String,
    /// The compare page to open, when there is an allowed one ([`compare_page`]).
    pub compare: Option<String>,
    /// Some changes were left uncommitted ([`UNCOMMITTED_TEXT`]).
    pub uncommitted: bool,
}

/// The line holds the branch and the page is a repository's address: neither is printed.
impl std::fmt::Debug for DeliveryVm {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DeliveryVm")
            .field("has_compare_page", &self.compare.is_some())
            .field("uncommitted", &self.uncommitted)
            .finish_non_exhaustive()
    }
}

/// The last answer of this app's session for `agent`, else its stored delivery (no link, no
/// note: the daemon keeps neither); `None` when it never delivered.
pub fn delivery_vm(agent: &Agent, last: Option<&DeliverAnswer>) -> Option<DeliveryVm> {
    if let Some(answer) = last {
        return Some(DeliveryVm {
            line: delivered_text(&answer.commit, &answer.branch),
            compare: compare_page(answer.compare_url.as_deref()),
            uncommitted: answer.uncommitted,
        });
    }
    agent.delivery.as_ref().map(|delivery| DeliveryVm {
        line: delivered_text(&delivery.commit, &delivery.branch),
        compare: None,
        uncommitted: false,
    })
}
