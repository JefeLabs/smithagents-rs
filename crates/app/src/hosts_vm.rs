//! What Settings says about a repository's host and about the hosts git is given a secret
//! for, as one line each; and what a clone says: its labels and sentences, how long it is
//! waited for ([`clone_wait`]) and the words of a refusal ([`clone_error_text`]).

use std::time::Duration;

use smithagents_client::{ClientError, LONG_OP_TOTAL_TIMEOUT};
use smithagents_core::hosts::{RepoHost, RepoHostState};

use crate::link::LinkError;
use crate::tools_vm::{shown_text, MAX_SHOWN_LABEL_CHARS, MAX_SHOWN_MESSAGE_CHARS};
use crate::view_models::repo_error_text;

/// The add form's choice of a clone of a hosted repository.
pub const CLONE_CHOICE_LABEL: &str = "A clone of a hosted repository";
/// The label and accessible name of the clone's address field.
pub const ADDRESS_LABEL: &str = "Address";
/// What the clone's address field says when it is empty.
pub const ADDRESS_PLACEHOLDER: &str = "https://git.example.com/team/alpha.git";
/// What is said under the clone's address field.
pub const ADDRESS_HELP: &str = "The repository's https address. It is cloned into the folder above, which must be missing or empty and outside SmithAgents' own folder. A plugin that serves the host gives its sign-in; a public repository needs none.";
/// The add form's button with the clone choice.
pub const CLONE_LABEL: &str = "Clone";
/// What the record's clone dialog says when the record no longer offers the clone the dialog
/// was opened for, whether the record or the hosts it reads changed: nothing was sent.
pub const CLONE_RECORD_CHANGED_TEXT: &str = "Nothing was cloned: this record no longer offers the same clone. Close this and try again once it does.";
/// What the record's clone dialog says about an address typed in its folder box.
pub const CLONE_ADDRESS_IN_FOLDER_TEXT: &str =
    "This box takes a folder on the runtime; the address comes from the record.";
/// How long a clone is waited for: the client's own bound on it.
pub const CLONE_WAIT: Duration = LONG_OP_TOTAL_TIMEOUT;

/// How long a clone sent with the shell's command `timeout` is waited for: [`CLONE_WAIT`], or
/// the command timeout when that is longer.
#[must_use]
pub fn clone_wait(timeout: Duration) -> Duration {
    CLONE_WAIT.max(timeout)
}

/// `Cloning <identity>…`
#[must_use]
pub fn cloning_text(identity: &str) -> String {
    format!("Cloning {identity}…")
}

/// The codes of the clone's six refusals, whose sentences the daemon writes whole.
const CLONE_CODES: [&str; 6] = [
    "clone_not_https",
    "invalid_clone_source",
    "clone_in_progress",
    "clone_hooks_would_run",
    "clone_refused",
    "clone_failed",
];

/// A clone's refusal: the clone's six codes as the daemon writes them, through
/// `shown_text` at `MAX_SHOWN_MESSAGE_CHARS`; anything else as `repo_error_text` reads it.
#[must_use]
pub fn clone_error_text(error: &LinkError) -> String {
    if let LinkError::Client(ClientError::Api { code, message, .. }) = error {
        if CLONE_CODES.contains(&code.as_str()) {
            let shown = shown_text(message, MAX_SHOWN_MESSAGE_CHARS);
            if !shown.is_empty() {
                return shown;
            }
        }
    }
    repo_error_text(error)
}

/// `<plugin name> · <identity>` when ready; else the identity, when there is one, then ` · `
/// and the message; the daemon's words through `shown_text`. Empty when the daemon said
/// nothing to show.
#[must_use]
pub fn repo_host_line(host: &RepoHost) -> String {
    let shown =
        |text: &str| Some(shown_text(text, MAX_SHOWN_MESSAGE_CHARS)).filter(|s| !s.is_empty());
    let identity = host.identity.as_deref().and_then(shown);
    let message = host.message.as_deref().and_then(shown);
    if host.state == RepoHostState::Ready {
        let name = host.plugin_name.as_deref().and_then(shown);
        if let (Some(name), Some(identity)) = (name, &identity) {
            return format!("{name} · {identity}");
        }
    }
    match (identity, message) {
        (Some(identity), Some(message)) => format!("{identity} · {message}"),
        (Some(text), None) | (None, Some(text)) => text,
        (None, None) => String::new(),
    }
}

/// `Also given to git for <hosts>.` (joined with `, `), or `None` for none.
#[must_use]
pub fn git_hosts_line(hosts: &[String]) -> Option<String> {
    let shown: Vec<String> = hosts
        .iter()
        .map(|host| shown_text(host, MAX_SHOWN_LABEL_CHARS))
        .filter(|host| !host.is_empty())
        .collect();
    (!shown.is_empty()).then(|| format!("Also given to git for {}.", shown.join(", ")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_clone_waits_the_clients_whole_bound() {
        assert_eq!(CLONE_WAIT, LONG_OP_TOTAL_TIMEOUT);
    }

    #[test]
    fn the_wait_is_the_longer_of_the_clone_bound_and_the_command_timeout() {
        assert_eq!(clone_wait(Duration::from_secs(60)), CLONE_WAIT);
        assert_eq!(clone_wait(Duration::ZERO), CLONE_WAIT);
        let longer = CLONE_WAIT + Duration::from_secs(1);
        assert_eq!(clone_wait(longer), longer);
        assert_eq!(clone_wait(CLONE_WAIT), CLONE_WAIT);
    }
}
