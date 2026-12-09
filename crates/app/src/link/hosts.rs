//! The commands the app sends to the daemon about a repository's host. The one read, `GET
//! /v1/repos/hosts`, tells the model nothing: the hosts watch dispatches the answer it wants
//! kept. Nothing here logs: a host's identity and a plugin's sentence are text the app does
//! not control.

use futures::future::LocalBoxFuture;
use futures::FutureExt as _;
use smithagents_core::hosts::RepoHost;

use super::{DaemonLink, LinkError};

/// The commands of a repository's host. [`DaemonLink`] is the production implementation;
/// headless tests inject a fake through `ShellOptions::host_commands`. The futures are
/// `'static` and need not be `Send`, as for [`AgentCommands`](super::AgentCommands).
pub trait HostCommands {
    /// `GET /v1/repos/hosts`.
    fn repo_hosts(&self) -> LocalBoxFuture<'static, Result<Vec<RepoHost>, LinkError>>;
}

impl HostCommands for DaemonLink {
    fn repo_hosts(&self) -> LocalBoxFuture<'static, Result<Vec<RepoHost>, LinkError>> {
        self.cmd
            .clone()
            .run(move |c, _| async move { Ok(c.repo_hosts().await?) })
            .boxed_local()
    }
}
