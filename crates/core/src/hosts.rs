//! A repository's git host and the plugin that serves it; an agent's pull request.

use serde::{Deserialize, Serialize};

use crate::ids::RepoId;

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
