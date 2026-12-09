//! What Settings says about a repository's host and about the hosts git is given a secret
//! for, as one line each.

use smithagents_core::hosts::{RepoHost, RepoHostState};

use crate::tools_vm::{shown_text, MAX_SHOWN_LABEL_CHARS, MAX_SHOWN_MESSAGE_CHARS};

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
