//! A repository's git host and the plugin that serves it; an agent's pull request.

use serde::{Deserialize, Serialize};

use crate::ids::{AgentId, RepoId};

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
            closes: None,
        };
        let json = serde_json::to_value(&draft).unwrap();
        assert_eq!(json["closes"], serde_json::Value::Null);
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
}
