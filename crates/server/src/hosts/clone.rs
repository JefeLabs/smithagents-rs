//! The clone of a hosted repository: the address it is made from, the credential of the
//! plugin holding its host, and what a person reads when it is refused. It names no provider.

use std::fmt;

use axum::http::StatusCode;
use smithagents_core::agent::MAX_CLONE_SOURCE_BYTES;
use smithagents_core::hosts::RepoHostState;
use smithagents_core::text::hidden;
use smithagents_plugin_host::SecretSource;
use smithagents_plugin_protocol::{is_host_name, PluginId};

use super::{served, Served};
use crate::plugins::PluginManager;
use crate::repo_identity::remote_identity;
use crate::secrets::GitCredential;

/// `invalid_clone_source`'s sentence.
pub const INVALID_CLONE_SOURCE: &str = "Give the https address of the repository to clone, with no user name, password or port in it, such as https://git.example.com/team/alpha.git.";
/// `clone_not_https`'s sentence.
pub const CLONE_NOT_HTTPS: &str =
    "SmithAgents clones over HTTPS: give the repository's https address.";
/// `clone_in_progress`'s sentence.
pub const CLONE_IN_PROGRESS: &str =
    "A clone into this folder, or one inside or around it, is already running.";
/// `clone_hooks_would_run`'s sentence.
pub const CLONE_HOOKS_WOULD_RUN: &str = "This computer's git configuration defines hooks that would run during a clone and cannot be switched off. Clone the repository in a terminal, then add its folder as an existing git repository.";

/// Why a clone is refused: its code on the wire and its HTTP status.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CloneCode {
    /// The address is for a transport other than https.
    CloneNotHttps,
    /// The address is not one a clone is made from.
    InvalidCloneSource,
    /// A clone into this folder, or one inside or around it, is running.
    CloneInProgress,
    /// This computer's git configuration defines hooks that could run and cannot be
    /// switched off.
    CloneHooksWouldRun,
    /// The host refused the sign-in git had.
    CloneRefused,
    /// git failed in some other way.
    CloneFailed,
}

impl CloneCode {
    /// Every code, in the order of the address's checks, then the folder's, then the host's.
    pub const ALL: [CloneCode; 6] = [
        CloneCode::CloneNotHttps,
        CloneCode::InvalidCloneSource,
        CloneCode::CloneInProgress,
        CloneCode::CloneHooksWouldRun,
        CloneCode::CloneRefused,
        CloneCode::CloneFailed,
    ];

    /// The code on the wire.
    pub fn code(self) -> &'static str {
        match self {
            CloneCode::CloneNotHttps => "clone_not_https",
            CloneCode::InvalidCloneSource => "invalid_clone_source",
            CloneCode::CloneInProgress => "clone_in_progress",
            CloneCode::CloneHooksWouldRun => "clone_hooks_would_run",
            CloneCode::CloneRefused => "clone_refused",
            CloneCode::CloneFailed => "clone_failed",
        }
    }

    /// The answer's status: 400 for an address that is not taken, 409 for a folder or a
    /// computer that cannot take a clone now, 502 for a host that did not give one.
    pub fn status(self) -> StatusCode {
        match self {
            CloneCode::CloneNotHttps | CloneCode::InvalidCloneSource => StatusCode::BAD_REQUEST,
            CloneCode::CloneInProgress | CloneCode::CloneHooksWouldRun => StatusCode::CONFLICT,
            CloneCode::CloneRefused | CloneCode::CloneFailed => StatusCode::BAD_GATEWAY,
        }
    }
}

/// A refusal and its sentence. `Debug` prints the code only.
#[derive(Clone, PartialEq, Eq)]
pub struct CloneRefusal {
    /// The code on the wire.
    pub code: CloneCode,
    /// What a person reads: the answer's message.
    pub sentence: String,
}

impl CloneRefusal {
    pub fn new(code: CloneCode, sentence: impl Into<String>) -> CloneRefusal {
        CloneRefusal {
            code,
            sentence: sentence.into(),
        }
    }
}

impl fmt::Debug for CloneRefusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("CloneRefusal")
            .field(&self.code.code())
            .finish()
    }
}

/// An address a clone may be made from, checked. `Debug` prints its host only.
#[derive(Clone, PartialEq, Eq)]
pub struct CloneSource {
    address: String,
    host: String,
    identity: String,
}

impl CloneSource {
    /// The address as given: what `origin` is set to.
    pub fn address(&self) -> &str {
        &self.address
    }

    /// Its host, lower case.
    pub fn host(&self) -> &str {
        &self.host
    }

    /// Its identity, as `remote_identity` makes it.
    pub fn identity(&self) -> &str {
        &self.identity
    }
}

impl fmt::Debug for CloneSource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CloneSource")
            .field("host", &self.host)
            .finish_non_exhaustive()
    }
}

fn not_https() -> CloneRefusal {
    CloneRefusal::new(CloneCode::CloneNotHttps, CLONE_NOT_HTTPS)
}

fn invalid() -> CloneRefusal {
    CloneRefusal::new(CloneCode::InvalidCloneSource, INVALID_CLONE_SOURCE)
}

/// What an address that does not start `https://` is: `clone_not_https` for the schemes git
/// speaks besides https, a `file:` path or a scp-like address; else invalid.
fn other_than_https(text: &str) -> CloneRefusal {
    const SCHEMES: [&str; 6] = ["http", "ssh", "git", "git+ssh", "ssh+git", "file"];
    match text.split_once("://") {
        Some((scheme, _)) => {
            if SCHEMES
                .iter()
                .any(|known| scheme.eq_ignore_ascii_case(known))
            {
                not_https()
            } else {
                invalid()
            }
        }
        None => {
            let file = text
                .get(..5)
                .is_some_and(|start| start.eq_ignore_ascii_case("file:"));
            let scp_like = text
                .split_once(':')
                .is_some_and(|(before, _)| !before.contains('/'));
            if file || scp_like {
                not_https()
            } else {
                invalid()
            }
        }
    }
}

/// `text` as an address to clone from: an `https://` address (the scheme in lower case),
/// at most `MAX_CLONE_SOURCE_BYTES`, with no control, white-space or hidden character, no
/// user, password, port, query or fragment, an ASCII host `is_host_name` takes once
/// lower-cased (`to_ascii_lowercase`), and a path `remote_identity` reads as an identity on
/// that host.
///
/// # Errors
///
/// `clone_not_https` for an `http`, `ssh`, `git`, `git+ssh`, `ssh+git` or `file` scheme
/// (compared without case), a `file:` path or a scp-like address; `invalid_clone_source`
/// for anything else that is not taken; each with its sentence.
pub fn clone_source(text: &str) -> Result<CloneSource, CloneRefusal> {
    if text.len() > MAX_CLONE_SOURCE_BYTES
        || text
            .chars()
            .any(|c| c.is_control() || c.is_whitespace() || hidden(c))
    {
        return Err(invalid());
    }
    let Some(rest) = text.strip_prefix("https://") else {
        return Err(other_than_https(text));
    };
    let Some(slash) = rest.find('/') else {
        return Err(invalid());
    };
    let (authority, path) = rest.split_at(slash);
    if authority.contains(['@', ':']) || !authority.is_ascii() || path.contains(['?', '#']) {
        return Err(invalid());
    }
    // Never `to_lowercase`: it turns U+212A KELVIN SIGN into `k`.
    let host = authority.to_ascii_lowercase();
    if !is_host_name(&host) {
        return Err(invalid());
    }
    let identity = remote_identity(text)
        .filter(|identity| identity.split('/').next() == Some(host.as_str()))
        .ok_or_else(invalid)?;
    Ok(CloneSource {
        address: text.to_owned(),
        host,
        identity,
    })
}

/// The sign-in a clone is given: the holding plugin and the credential. `Debug` prints the
/// plugin's id only.
pub struct HostSignIn {
    /// The holding plugin's id.
    pub plugin_id: String,
    /// The holding plugin's name, as a person reads it.
    pub plugin_name: String,
    /// What git is given for the host: its user, the host and the token.
    pub credential: GitCredential,
}

impl fmt::Debug for HostSignIn {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HostSignIn")
            .field("plugin_id", &self.plugin_id)
            .finish_non_exhaustive()
    }
}

/// The holder's `git` secret for `source`'s host, resolved now through `secrets` and never
/// kept, with its `git.user`: when a plugin holds exactly that host, is turned on and
/// `ready`, its role has `git`, and the secret resolves. `None` otherwise: git then uses
/// this machine's own setup.
pub async fn clone_credential(
    plugins: &PluginManager,
    secrets: &dyn SecretSource,
    source: &CloneSource,
) -> Option<HostSignIn> {
    let Served {
        holder,
        name,
        state,
        message: _,
    } = served(plugins, source.host()).await?;
    if state != RepoHostState::Ready {
        return None;
    }
    let (secret, user) = holder.git_secret.zip(holder.git_user)?;
    let id: PluginId = holder.plugin_id.parse().ok()?;
    match secrets.resolve(&id, &secret).await {
        Ok(token) => Some(HostSignIn {
            plugin_id: holder.plugin_id,
            plugin_name: name,
            credential: GitCredential {
                user,
                host: source.host().to_owned(),
                token,
            },
        }),
        Err(_) => {
            tracing::debug!(plugin = %id, "a host's git secret did not resolve, so the clone uses this machine's own setup");
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_code_is_spelled_and_answered_once() {
        let want = [
            ("clone_not_https", StatusCode::BAD_REQUEST),
            ("invalid_clone_source", StatusCode::BAD_REQUEST),
            ("clone_in_progress", StatusCode::CONFLICT),
            ("clone_hooks_would_run", StatusCode::CONFLICT),
            ("clone_refused", StatusCode::BAD_GATEWAY),
            ("clone_failed", StatusCode::BAD_GATEWAY),
        ];
        assert_eq!(CloneCode::ALL.map(|c| (c.code(), c.status())), want);
        let refusal = CloneRefusal::new(
            CloneCode::CloneFailed,
            "The clone of git.example.com/octo/alpha failed: x.",
        );
        let printed = format!("{refusal:?}");
        assert!(
            printed.contains("clone_failed") && !printed.contains("octo"),
            "{printed}"
        );
    }
}
