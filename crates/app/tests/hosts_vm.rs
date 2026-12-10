//! What Settings says about a repository's host and about the hosts git is given a secret
//! for: the sentences of the daemon's hosts read, as one line each.

mod common;

use common::hosts::{ready_host, repo_host, FakeHosts};
use smithagents_app::hosts_vm::{clone_error_text, cloning_text, git_hosts_line, repo_host_line};
use smithagents_core::hosts::RepoHostState;
use smithagents_core::ids::RepoId;

#[test]
fn a_repository_s_host_line_follows_its_state() {
    let id = RepoId::new();
    assert_eq!(
        repo_host_line(&ready_host(id, "git.example.com/octo/alpha")),
        "Host Plug · git.example.com/octo/alpha"
    );
    let off = "Host Plug serves git.example.com and is turned off. Turn on Host Plug to open pull requests and clone with its sign-in.";
    assert_eq!(
        repo_host_line(&repo_host(
            id,
            Some("git.example.com/octo/alpha"),
            RepoHostState::PluginOff,
            Some(off)
        )),
        format!("git.example.com/octo/alpha · {off}")
    );
    let none = "This repository has no remote named origin on a host.";
    assert_eq!(
        repo_host_line(&repo_host(id, None, RepoHostState::NoRemote, Some(none))),
        none
    );
}

#[test]
fn a_secret_given_to_git_says_for_which_hosts() {
    assert_eq!(git_hosts_line(&[]), None);
    assert_eq!(
        git_hosts_line(&["git.example.com".into()]).as_deref(),
        Some("Also given to git for git.example.com.")
    );
    assert_eq!(
        git_hosts_line(&["a.example.com".into(), "b.example.com".into()]).as_deref(),
        Some("Also given to git for a.example.com, b.example.com.")
    );
}

#[test]
fn a_clone_s_refusal_reads_as_the_daemon_wrote_it() {
    let refused =
        "git.example.com refused the clone: it needs a sign-in that can read the repository.";
    assert_eq!(
        clone_error_text(&FakeHosts::api_error(502, "clone_refused", refused)),
        refused
    );
    assert_eq!(
        clone_error_text(&FakeHosts::api_error(409, "folder_not_empty", "x")),
        "A new repository needs a folder that is empty or does not exist yet."
    );
    assert_eq!(
        cloning_text("git.example.com/octo/alpha"),
        "Cloning git.example.com/octo/alpha…"
    );
}
