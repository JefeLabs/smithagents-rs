//! A repository's git host and the plugin that serves it: one resolution, which every route
//! that needs a repository's host calls. It names no provider.
//!
//! A repository's host is the one its `origin` names ([`read_identity`]); the plugin that
//! serves it is the one that holds it ([`PluginManager::host_holder`]), whatever its enabled
//! state. Nothing here logs an identity, an address or a path.

use std::time::Duration;

use futures::StreamExt;
use smithagents_core::agent::Repo;
use smithagents_core::hosts::{RepoHost, RepoHostState};
use smithagents_core::plugin::{PluginState, PluginStatus};
use tokio::time::Instant;

use crate::plugins::PluginManager;
use crate::repo_identity::{
    read_identity, IdentityRead, ALL_REMOTES_TIMEOUT, READS_AT_ONCE, REMOTE_READ_TIMEOUT,
};
use crate::store::{Store, StoreError};

/// `no_remote`'s sentence.
pub const NO_REMOTE: &str = "This repository has no remote named origin on a host.";
/// `unreadable`'s sentence.
pub const REMOTE_UNREADABLE: &str = "This repository's remote could not be read in time.";
/// `no_remote`'s sentence for an `origin` holding a hidden character.
pub const REMOTE_HIDDEN: &str = "This repository's remote named origin holds a character that is not shown, such as a zero-width space, so its host cannot be read. Set origin to its plain address, then try again.";

/// `repo`'s host: its `origin` read for at most [`REMOTE_READ_TIMEOUT`].
pub async fn host_of(plugins: &PluginManager, repo: &Repo) -> RepoHost {
    host_until(plugins, repo, Instant::now() + REMOTE_READ_TIMEOUT).await
}

/// Every repository with source control, in [`Store::list_repos`]' order, each as [`host_of`]
/// reads it: at most [`READS_AT_ONCE`] at a time, each for at most [`REMOTE_READ_TIMEOUT`],
/// all ending [`ALL_REMOTES_TIMEOUT`] after the first starts.
///
/// # Errors
///
/// The store's, listing the repositories.
pub async fn repo_hosts(
    store: &Store,
    plugins: &PluginManager,
) -> Result<Vec<RepoHost>, StoreError> {
    repo_hosts_within(store, plugins, REMOTE_READ_TIMEOUT, ALL_REMOTES_TIMEOUT).await
}

/// [`repo_hosts`] with its two limits given.
pub(crate) async fn repo_hosts_within(
    store: &Store,
    plugins: &PluginManager,
    limit: Duration,
    overall: Duration,
) -> Result<Vec<RepoHost>, StoreError> {
    let repos = store
        .list_repos()
        .await?
        .into_iter()
        .filter(|repo| !repo.is_plain());
    let end = Instant::now() + overall;
    let hosts = futures::stream::iter(repos)
        .map(|repo| async move {
            // Run when a place is free, so its own limit starts then.
            let until = (Instant::now() + limit).min(end);
            host_until(plugins, &repo, until).await
        })
        // In the order of the list.
        .buffered(READS_AT_ONCE)
        .collect()
        .await;
    Ok(hosts)
}

/// `repo`'s host, its `origin` read until `until`.
async fn host_until(plugins: &PluginManager, repo: &Repo, until: Instant) -> RepoHost {
    let identity = match read_identity(repo, until).await {
        IdentityRead::Identity(identity) => identity,
        IdentityRead::NoRemote => return unheld(repo, RepoHostState::NoRemote, NO_REMOTE.into()),
        IdentityRead::Hidden => return unheld(repo, RepoHostState::NoRemote, REMOTE_HIDDEN.into()),
        IdentityRead::Unreadable => {
            return unheld(repo, RepoHostState::Unreadable, REMOTE_UNREADABLE.into())
        }
    };
    // An identity has a path of at least two parts after its host.
    let host = identity.split('/').next().unwrap_or(&identity).to_owned();
    let holder = plugins.host_holder(&host);
    let status = match &holder {
        Some(holder) => plugins.get(&holder.plugin_id).await,
        None => None,
    };
    let (Some(holder), Some(status)) = (holder, status) else {
        let message = format!("No plugin serves {host}.");
        return RepoHost {
            identity: Some(identity),
            ..unheld(repo, RepoHostState::NoPlugin, message)
        };
    };
    let (state, message) = holder_state(&status, &host);
    let ready = state == RepoHostState::Ready;
    let bound = holder.pull_request.as_ref();
    let listed = match bound {
        Some(binding) if ready => {
            is_listed(plugins, &status.id, &binding.resource, &identity).await
        }
        _ => false,
    };
    RepoHost {
        repo_id: repo.id,
        identity: Some(identity),
        plugin_id: Some(status.id),
        plugin_name: Some(status.name),
        state,
        message,
        pull_requests: ready && bound.is_some(),
        listed,
    }
}

/// A host with no plugin, and no identity: `state` and its sentence.
fn unheld(repo: &Repo, state: RepoHostState, message: String) -> RepoHost {
    RepoHost {
        repo_id: repo.id,
        identity: None,
        plugin_id: None,
        plugin_name: None,
        state,
        message: Some(message),
        pull_requests: false,
        listed: false,
    }
}

/// Which state the holder's status reads as, and its sentence (none for `ready`).
fn holder_state(status: &PluginStatus, host: &str) -> (RepoHostState, Option<String>) {
    let name = &status.name;
    let turned_off = || {
        (
            RepoHostState::PluginOff,
            Some(format!(
                "{name} serves {host} and is turned off. Turn on {name} to open pull requests and clone with its sign-in."
            )),
        )
    };
    if !status.enabled {
        return turned_off();
    }
    match &status.state {
        PluginState::Ready => (RepoHostState::Ready, None),
        // A status reads `Disabled` only for a plugin that is not enabled.
        PluginState::Disabled => turned_off(),
        PluginState::NeedsAuth { message, .. }
        | PluginState::NeedsSettings { message }
        | PluginState::NeedsSetup { message, .. }
        | PluginState::Failed { message }
        | PluginState::LoadFailed { message } => (
            RepoHostState::Unavailable,
            Some(format!("{name} cannot run now: {message}")),
        ),
    }
}

/// Whether the holder `plugin` stores, in `resource`, the record whose id is `identity` (in
/// lower case) and whose `repository` value reads the same in lower case. A record that cannot
/// be read is not listed, with a debug line naming the plugin's id only.
async fn is_listed(plugins: &PluginManager, plugin: &str, resource: &str, identity: &str) -> bool {
    match plugins.link_keys(plugin, resource, identity).await {
        Ok(keys) => keys.repository.as_deref() == Some(identity),
        Err(_) => {
            tracing::debug!(plugin_id = %plugin, "a repository's record could not be read from its host's plugin");
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};
    use std::process::Command;
    use std::sync::Arc;

    use chrono::{DateTime, TimeDelta, Utc};
    use smithagents_core::agent::SourceControl;
    use smithagents_core::ids::RepoId;
    use smithagents_plugin_host::{CommandFinder, StaticSecrets};
    use tempfile::TempDir;

    use super::*;
    use crate::events::EventBus;
    use crate::plugins::ManagerConfig;

    /// Awaits `read` for at most 30 s: a read that does not end in its own limit fails the
    /// test, by name, and does not hang the test binary.
    async fn ending<T>(what: &str, read: impl std::future::Future<Output = T>) -> T {
        tokio::time::timeout(Duration::from_secs(30), read)
            .await
            .unwrap_or_else(|_| panic!("{what} did not end in its own limit"))
    }

    /// A manager over no plugin; its finder searches only `scratch`, the test's own empty
    /// folder.
    async fn manager(scratch: &Path) -> PluginManager {
        PluginManager::start(
            Store::open_in_memory().await.unwrap(),
            EventBus::new(16),
            Arc::new(StaticSecrets(Default::default())),
            Vec::new(),
            ManagerConfig {
                commands: CommandFinder::new(vec![scratch.to_path_buf()]),
                ..ManagerConfig::default()
            },
        )
        .await
        .unwrap()
    }

    /// Runs git in `dir` with a fixed identity, panicking on failure.
    fn git(dir: &Path, args: &[&str]) {
        let out = Command::new("git")
            .args(["-c", "user.name=Test", "-c", "user.email=test@example.com"])
            .args(["-c", "commit.gpgsign=false"])
            .args(args)
            .current_dir(dir)
            .env("LC_ALL", "C")
            .env_remove("GIT_DIR")
            .env_remove("GIT_WORK_TREE")
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    /// A git repository at `<tmp>/<name>` with one commit, and `origin` at `remote` when there
    /// is one (a made-up address, never fetched from).
    fn repo_dir(tmp: &TempDir, name: &str, remote: Option<&str>) -> PathBuf {
        let dir = tmp.path().join(name);
        std::fs::create_dir(&dir).unwrap();
        git(&dir, &["init", "-q", "-b", "main"]);
        git(&dir, &["commit", "-q", "--allow-empty", "-m", "init"]);
        if let Some(remote) = remote {
            git(&dir, &["remote", "add", "origin", remote]);
        }
        dir
    }

    /// Makes the repository at `dir` stop on a pipe nobody writes to: git opens the included
    /// file to read it, and the pipe holds it there.
    fn include_a_pipe(dir: &Path, pipe: &Path) {
        use std::io::Write;
        std::fs::OpenOptions::new()
            .append(true)
            .open(dir.join(".git/config"))
            .unwrap()
            .write_all(format!("[include]\n\tpath = {}\n", pipe.display()).as_bytes())
            .unwrap();
    }

    /// A pipe nobody writes to, in `tmp`.
    fn never_written(tmp: &TempDir) -> PathBuf {
        let pipe = tmp.path().join("never-written");
        let made = Command::new("mkfifo").arg(&pipe).status().unwrap();
        assert!(made.success());
        pipe
    }

    /// Stores `dir`, `age` seconds after a fixed time, with source control when `git` is true.
    async fn add(store: &Store, dir: PathBuf, age: i64, git: bool) -> Repo {
        let start: DateTime<Utc> = "2026-11-01T00:00:00Z".parse().unwrap();
        let repo = Repo {
            id: RepoId::new(),
            path: dir,
            source_control: git.then(|| SourceControl::Git {
                default_branch: "main".into(),
            }),
            created_at: start + TimeDelta::seconds(age),
        };
        store.insert_repo(&repo).await.unwrap();
        repo
    }

    #[tokio::test]
    async fn a_remote_that_does_not_answer_reads_unreadable_in_its_time() {
        let tmp = TempDir::new().unwrap();
        let scratch = TempDir::new().unwrap();
        let manager = manager(scratch.path()).await;
        let store = Store::open_in_memory().await.unwrap();
        let pipe = never_written(&tmp);
        let stuck = repo_dir(&tmp, "stuck", None);
        include_a_pipe(&stuck, &pipe);
        add(&store, stuck, 0, true).await;
        let fine = repo_dir(&tmp, "fine", Some("https://git.example.org/team/fine.git"));
        add(&store, fine, 1, true).await;
        let began = std::time::Instant::now();
        let hosts = ending(
            "the reads",
            repo_hosts_within(
                &store,
                &manager,
                Duration::from_secs(2),
                Duration::from_secs(10),
            ),
        )
        .await
        .unwrap();
        // The stuck read is cut at its own limit, well before the overall one.
        assert!(
            began.elapsed() < Duration::from_secs(6),
            "{:?}",
            began.elapsed()
        );
        assert_eq!(
            (
                hosts[0].state,
                hosts[0].identity.as_deref(),
                hosts[0].message.as_deref()
            ),
            (RepoHostState::Unreadable, None, Some(REMOTE_UNREADABLE))
        );
        assert_eq!(hosts[1].state, RepoHostState::NoPlugin);
        assert_eq!(
            hosts[1].message.as_deref(),
            Some("No plugin serves git.example.org.")
        );
    }

    #[tokio::test]
    async fn the_reads_end_together_at_their_overall_limit() {
        let tmp = TempDir::new().unwrap();
        let scratch = TempDir::new().unwrap();
        let manager = manager(scratch.path()).await;
        let store = Store::open_in_memory().await.unwrap();
        let pipe = never_written(&tmp);
        // Three repositories whose remote never answers, each with a limit of 5 s, all of 500 ms.
        for (age, name) in [(0, "one"), (1, "two"), (2, "three")] {
            let dir = repo_dir(&tmp, name, None);
            include_a_pipe(&dir, &pipe);
            add(&store, dir, age, true).await;
        }
        let began = std::time::Instant::now();
        let hosts = ending(
            "the reads",
            repo_hosts_within(
                &store,
                &manager,
                Duration::from_secs(5),
                Duration::from_millis(500),
            ),
        )
        .await
        .unwrap();
        assert!(
            began.elapsed() < Duration::from_secs(3),
            "{:?}",
            began.elapsed()
        );
        assert_eq!(hosts.len(), 3);
        assert!(
            hosts.iter().all(|h| h.state == RepoHostState::Unreadable),
            "{hosts:?}"
        );
    }

    #[tokio::test]
    async fn a_folder_without_source_control_reads_no_remote_and_runs_no_git() {
        let scratch = TempDir::new().unwrap();
        let manager = manager(scratch.path()).await;
        let store = Store::open_in_memory().await.unwrap();
        // A plain repository row whose path does not exist: git would fail on it.
        let plain = add(&store, PathBuf::from("/no/such/folder"), 0, false).await;
        let host = host_of(&manager, &plain).await;
        assert_eq!(
            (host.state, host.message.as_deref()),
            (RepoHostState::NoRemote, Some(NO_REMOTE))
        );
        assert_eq!(host.identity, None);
        // The list leaves it out.
        let hosts = repo_hosts(&store, &manager).await.unwrap();
        assert!(hosts.is_empty(), "{hosts:?}");
    }

    #[tokio::test]
    async fn an_origin_holding_a_hidden_character_reads_no_remote_with_its_own_sentence() {
        let tmp = TempDir::new().unwrap();
        let scratch = TempDir::new().unwrap();
        let manager = manager(scratch.path()).await;
        let store = Store::open_in_memory().await.unwrap();
        let joined = repo_dir(
            &tmp,
            "joined",
            Some("https://git.example.com/octo/al\u{200b}pha.git"),
        );
        let joined = add(&store, joined, 0, true).await;
        let host = host_of(&manager, &joined).await;
        assert_eq!(
            (
                host.state,
                host.identity.as_deref(),
                host.message.as_deref()
            ),
            (RepoHostState::NoRemote, None, Some(REMOTE_HIDDEN))
        );
    }
}
