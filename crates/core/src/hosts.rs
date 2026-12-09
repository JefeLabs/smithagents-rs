//! A repository's git host and the plugin that serves it; an agent's pull request.

use std::fmt;

use serde::{Deserialize, Serialize};
use smithagents_plugin_protocol::is_host_name;

use crate::agent::MAX_CLONE_SOURCE_BYTES;
use crate::ids::{AgentId, RepoId};
use crate::text::hidden;

/// The longest title of a pull request, in characters.
pub const MAX_PULL_REQUEST_TITLE_CHARS: usize = 256;
/// What the draft's description is cut to fit, at the end of a line (60 KiB).
pub const MAX_DRAFT_BODY_BYTES: usize = 61_440;
/// The longest title of the ticket a pull request closes, in characters.
pub const MAX_CLOSES_TITLE_CHARS: usize = 200;
/// The longest description a pull request is started with, in bytes (64 KiB).
pub const MAX_PULL_REQUEST_BODY_BYTES: usize = 65_536;

/// Where a repository's host stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum RepoHostState {
    /// The plugin that serves the host can run.
    Ready,
    /// The plugin that serves the host is turned off.
    PluginOff,
    /// The plugin that serves the host cannot run now.
    Unavailable,
    /// No plugin serves the host.
    NoPlugin,
    /// The repository has no `origin` on a host.
    NoRemote,
    /// The repository's `origin` could not be read in time.
    Unreadable,
}

/// One repository with source control, as `GET /v1/repos/hosts` lists it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct RepoHost {
    pub repo_id: RepoId,
    /// `<host>/<path>` in lower case, as `origin` names it; `None` for `no_remote` and
    /// `unreadable`.
    pub identity: Option<String>,
    /// The holder of the host, for `ready`, `plugin_off` and `unavailable`.
    pub plugin_id: Option<String>,
    pub plugin_name: Option<String>,
    pub state: RepoHostState,
    /// The state's sentence (for `no_remote`, one of two); `None` for `ready`.
    pub message: Option<String>,
    /// The holder's role binds `pull_request`. False unless `ready`.
    pub pull_requests: bool,
    /// The bound action's resource has the record the id rule finds. False unless `ready`.
    pub listed: bool,
}

/// The ticket a pull request closes: a record of the holding plugin.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ClosesIssue {
    pub id: String,
    /// The record's `reference` role value, else its id.
    pub reference: String,
    pub title: String,
}

/// `GET /v1/agents/{id}/pull-request`: what the daemon would ask the host's plugin for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct PullRequestDraft {
    pub agent_id: AgentId,
    /// The repository's identity, `<host>/<path>`.
    pub repository: String,
    pub plugin_id: String,
    pub plugin_name: String,
    pub head: String,
    pub base: String,
    pub title: String,
    pub body: String,
    pub draft: bool,
    /// The action the host's role binds declares the input `draft`: the form offers it.
    #[serde(default)]
    pub offers_draft: bool,
    pub closes: Option<ClosesIssue>,
}

/// `POST /v1/agents/{id}/pull-request`: the pull request as the person leaves it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct OpenPullRequest {
    pub title: String,
    #[serde(default)]
    pub body: String,
    pub base: String,
    #[serde(default)]
    pub draft: bool,
    /// Close the draft's `closes` with it.
    #[serde(default)]
    pub closes: bool,
}

/// `invalid_clone_source`'s sentence.
pub const INVALID_CLONE_SOURCE: &str = "Give the https address of the repository to clone, with no user name, password or port in it, such as https://git.example.com/team/alpha.git.";
/// `clone_not_https`'s sentence.
pub const CLONE_NOT_HTTPS: &str =
    "SmithAgents clones over HTTPS: give the repository's https address.";

/// The repository a remote's URL names, as records name it: its host and
/// path in lower case, without the scheme, a user or password, a port,
/// `.git` or a trailing slash; every part of the path is kept
/// (`git.example.com/group/sub/name`), and there are at least two.
///
/// It reads `scheme://[user[:password]@]host[:port]/path` and git's
/// scp-like `[user@]host:path`. `None` for a local path, a `file:` URL, a
/// path of fewer than two parts, a part that is `.` or `..`, a port that is
/// not a number, a control character anywhere in it (below 0x20, or 0x7f; the white space at
/// its ends is trimmed first), and a path that holds `@`: git can read a password into
/// the path (`user:token@host:path` is the host `user`), so such a URL
/// makes no identity rather than one that holds it.
#[must_use]
pub fn remote_identity(url: &str) -> Option<String> {
    let url = url.trim();
    if url.bytes().any(|b| b < 0x20 || b == 0x7f) {
        return None;
    }
    let (host, path) = match url.split_once("://") {
        Some((scheme, rest)) => {
            if !is_scheme(scheme) || scheme.eq_ignore_ascii_case("file") {
                return None;
            }
            let (authority, path) = rest.split_at(rest.find('/').unwrap_or(rest.len()));
            let host = authority
                .rsplit_once('@')
                .map_or(authority, |(_, host)| host);
            (without_port(host)?, path)
        }
        // A local path has a `/` before its first `:`, or no `:` at all.
        None => {
            let (before, path) = url.split_once(':')?;
            if before.contains('/') || before.eq_ignore_ascii_case("file") {
                return None;
            }
            (
                before.rsplit_once('@').map_or(before, |(_, host)| host),
                path,
            )
        }
    };
    if host.is_empty() || path.contains('@') {
        return None;
    }
    let path = path.to_lowercase();
    let path = path.trim_end_matches('/');
    let path = path.strip_suffix(".git").unwrap_or(path);
    let parts: Vec<&str> = path.split('/').filter(|part| !part.is_empty()).collect();
    if parts.len() < 2 || parts.iter().any(|part| matches!(*part, "." | "..")) {
        return None;
    }
    Some(format!("{}/{}", host.to_lowercase(), parts.join("/")))
}

/// A URL scheme: a letter, then letters, digits, `+`, `-` or `.`.
fn is_scheme(scheme: &str) -> bool {
    let mut chars = scheme.chars();
    chars.next().is_some_and(|c| c.is_ascii_alphabetic())
        && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
}

/// `host` without its `:port`; `None` when what follows the `:` is not a
/// number. A bracketed IPv6 address keeps its own colons.
fn without_port(host: &str) -> Option<&str> {
    let end = host.rfind(']').map_or(0, |at| at + 1);
    match host[end..].rfind(':') {
        Some(at) => {
            let colon = end + at;
            let port = &host[colon + 1..];
            port.bytes()
                .all(|b| b.is_ascii_digit())
                .then(|| &host[..colon])
        }
        None => Some(host),
    }
}

/// An address a clone may be made from, checked. `Debug` prints its host only.
#[derive(Clone, PartialEq, Eq)]
pub struct CloneAddress {
    address: String,
    host: String,
    identity: String,
}

impl CloneAddress {
    /// The address as given: what `origin` is set to.
    #[must_use]
    pub fn address(&self) -> &str {
        &self.address
    }

    /// Its host, ASCII lower case.
    #[must_use]
    pub fn host(&self) -> &str {
        &self.host
    }

    /// Its identity, as [`remote_identity`] makes it.
    #[must_use]
    pub fn identity(&self) -> &str {
        &self.identity
    }
}

impl fmt::Debug for CloneAddress {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CloneAddress")
            .field("host", &self.host)
            .finish_non_exhaustive()
    }
}

/// Why an address is not one a clone is made from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CloneAddressRefused {
    /// A transport other than https.
    NotHttps,
    /// Anything else that is not taken.
    Invalid,
}

impl CloneAddressRefused {
    /// What a person reads: [`CLONE_NOT_HTTPS`] or [`INVALID_CLONE_SOURCE`].
    #[must_use]
    pub fn sentence(self) -> &'static str {
        match self {
            CloneAddressRefused::NotHttps => CLONE_NOT_HTTPS,
            CloneAddressRefused::Invalid => INVALID_CLONE_SOURCE,
        }
    }
}

/// What an address that does not start `https://` is: not https for the schemes git speaks
/// besides https, a `file:` path or a scp-like address; else invalid.
fn other_than_https(text: &str) -> CloneAddressRefused {
    const SCHEMES: [&str; 6] = ["http", "ssh", "git", "git+ssh", "ssh+git", "file"];
    match text.split_once("://") {
        Some((scheme, _)) => {
            if SCHEMES
                .iter()
                .any(|known| scheme.eq_ignore_ascii_case(known))
            {
                CloneAddressRefused::NotHttps
            } else {
                CloneAddressRefused::Invalid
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
                CloneAddressRefused::NotHttps
            } else {
                CloneAddressRefused::Invalid
            }
        }
    }
}

/// `text` as an address to clone from: an `https://` address (the scheme in lower case),
/// at most `MAX_CLONE_SOURCE_BYTES`, with no control, white-space or hidden character, no
/// user, password, port, query or fragment, an ASCII host `is_host_name` takes once
/// lower-cased (`to_ascii_lowercase`), and a path [`remote_identity`] reads as an identity on
/// that host.
///
/// # Errors
///
/// `NotHttps` for an `http`, `ssh`, `git`, `git+ssh`, `ssh+git` or `file` scheme (compared
/// without case), a `file:` path or a scp-like address; `Invalid` for anything else that is
/// not taken.
pub fn clone_address(text: &str) -> Result<CloneAddress, CloneAddressRefused> {
    if text.len() > MAX_CLONE_SOURCE_BYTES
        || text
            .chars()
            .any(|c| c.is_control() || c.is_whitespace() || hidden(c))
    {
        return Err(CloneAddressRefused::Invalid);
    }
    let Some(rest) = text.strip_prefix("https://") else {
        return Err(other_than_https(text));
    };
    let Some(slash) = rest.find('/') else {
        return Err(CloneAddressRefused::Invalid);
    };
    let (authority, path) = rest.split_at(slash);
    if authority.contains(['@', ':']) || !authority.is_ascii() || path.contains(['?', '#']) {
        return Err(CloneAddressRefused::Invalid);
    }
    // Never `to_lowercase`: it turns U+212A KELVIN SIGN into `k`.
    let host = authority.to_ascii_lowercase();
    if !is_host_name(&host) {
        return Err(CloneAddressRefused::Invalid);
    }
    let identity = remote_identity(text)
        .filter(|identity| identity.split('/').next() == Some(host.as_str()))
        .ok_or(CloneAddressRefused::Invalid)?;
    Ok(CloneAddress {
        address: text.to_owned(),
        host,
        identity,
    })
}

/// A record's `clone_url` when it is ASCII, an address a clone takes, and its identity is the
/// record's `repository` value, compared by ASCII case folding: a record's own address, never
/// another repository's, host's or user's.
#[must_use]
pub fn record_clone_address(repository: &str, clone_url: &str) -> Option<CloneAddress> {
    if !clone_url.is_ascii() {
        return None;
    }
    clone_address(clone_url)
        .ok()
        .filter(|address| address.identity().eq_ignore_ascii_case(repository))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_state_is_written_in_snake_case() {
        for (state, text) in [
            (RepoHostState::Ready, "ready"),
            (RepoHostState::PluginOff, "plugin_off"),
            (RepoHostState::Unavailable, "unavailable"),
            (RepoHostState::NoPlugin, "no_plugin"),
            (RepoHostState::NoRemote, "no_remote"),
            (RepoHostState::Unreadable, "unreadable"),
        ] {
            assert_eq!(serde_json::to_value(state).unwrap(), text);
            let read: RepoHostState = serde_json::from_value(text.into()).unwrap();
            assert_eq!(read, state);
        }
    }

    #[test]
    fn a_draft_reads_back_as_it_was_written_and_always_holds_closes() {
        let draft = PullRequestDraft {
            agent_id: AgentId::new(),
            repository: "git.example.com/octo/alpha".into(),
            plugin_id: "hostplug".into(),
            plugin_name: "Host Plug".into(),
            head: "agent/a".into(),
            base: "main".into(),
            title: "Changes from agent/a".into(),
            body: String::new(),
            draft: false,
            offers_draft: true,
            closes: None,
        };
        let json = serde_json::to_value(&draft).unwrap();
        assert_eq!(json["closes"], serde_json::Value::Null);
        assert_eq!(json["offers_draft"], true);
        let mut older = json.clone();
        older.as_object_mut().unwrap().remove("offers_draft");
        let read: PullRequestDraft = serde_json::from_value(older).unwrap();
        assert!(!read.offers_draft);
        let read: PullRequestDraft = serde_json::from_value(json).unwrap();
        assert_eq!(read, draft);
        let closing = PullRequestDraft {
            closes: Some(ClosesIssue {
                id: "git.example.com/octo/alpha#7".into(),
                reference: "#7".into(),
                title: "Parser crashes".into(),
            }),
            ..draft
        };
        let read: PullRequestDraft =
            serde_json::from_value(serde_json::to_value(&closing).unwrap()).unwrap();
        assert_eq!(read, closing);
    }

    #[test]
    fn a_host_reads_back_as_it_was_written() {
        let host = RepoHost {
            repo_id: RepoId::new(),
            identity: Some("git.example.com/octo/alpha".into()),
            plugin_id: Some("hostplug".into()),
            plugin_name: Some("Host Plug".into()),
            state: RepoHostState::Ready,
            message: None,
            pull_requests: true,
            listed: false,
        };
        let json = serde_json::to_value(&host).unwrap();
        assert_eq!(json["message"], serde_json::Value::Null);
        assert_eq!(json["state"], "ready");
        let read: RepoHost = serde_json::from_value(json).unwrap();
        assert_eq!(read, host);
    }

    #[test]
    fn a_record_s_clone_address_is_used_only_for_its_own_repository() {
        let own = "git.example.com/octo/alpha";
        let kept = record_clone_address(own, "https://git.example.com/Octo/Alpha.git")
            .map(|a| a.address().to_owned());
        assert_eq!(
            kept.as_deref(),
            Some("https://git.example.com/Octo/Alpha.git")
        );
        assert!(record_clone_address(
            "Git.Example.com/Octo/Alpha",
            "https://git.example.com/octo/alpha.git"
        )
        .is_some());
        for other in [
            "https://git.example.com/octo/beta.git",
            "https://git.example.org/octo/alpha.git",
            "https://api.git.example.com/octo/alpha.git",
            "https://git.example.com.example.org/octo/alpha.git",
            "https://git.example.com/octo/alpha/extra.git",
            "https://git.example.com/octo/../alpha.git",
            "https://user@git.example.com/octo/alpha.git",
            "https://git.example.com:8443/octo/alpha.git",
            "http://git.example.com/octo/alpha.git",
            "https://git.example.com/octo/alpha.git?x=1",
            "https://git.example.com/octo/alpha.git#top",
            "https://git.example.com/octo/al\u{200b}pha.git",
            "git@git.example.com:octo/alpha.git",
            "",
        ] {
            assert!(record_clone_address(own, other).is_none(), "{other}");
        }
        // U+212A KELVIN SIGN folds to `k` by Unicode's rules: never the record's own `key`.
        assert!(record_clone_address(
            "git.example.com/octo/key",
            "https://git.example.com/octo/\u{212a}ey.git"
        )
        .is_none());
    }

    #[test]
    fn an_address_is_refused_as_the_daemon_refuses_it() {
        assert_eq!(
            clone_address("ssh://git.example.com/octo/alpha.git").err(),
            Some(CloneAddressRefused::NotHttps)
        );
        assert_eq!(
            clone_address("git@git.example.com:octo/alpha.git").err(),
            Some(CloneAddressRefused::NotHttps)
        );
        assert_eq!(
            clone_address("https://git.example.com").err(),
            Some(CloneAddressRefused::Invalid)
        );
        assert_eq!(CloneAddressRefused::NotHttps.sentence(), CLONE_NOT_HTTPS);
        assert_eq!(
            CloneAddressRefused::Invalid.sentence(),
            INVALID_CLONE_SOURCE
        );
        let address = clone_address("https://Git.Example.com/octo/alpha.git").unwrap();
        assert_eq!(
            (address.host(), address.identity()),
            ("git.example.com", "git.example.com/octo/alpha")
        );
        assert!(!format!("{address:?}").contains("octo"));
    }
}
