//! Which of this daemon's agents and intents a stored record links to.
//!
//! A record links to an open agent when the record's `worktree` equals the
//! agent's worktree, or its `repository` and `branch` equal the agent's
//! (the repository by the identity of its `origin`, as
//! [`crate::repo_identity`] reads it). A container agent links by the
//! second only: its folder is the daemon's own. It links to every intent made
//! from it. A link is read when asked, never stored, and has no event.
//!
//! The values come from the record's stored item, read by the manager
//! through the plugin's effective declaration ([`LinkKeys`]); this module
//! never sees a plugin. Nothing here is logged but a repository's id, and
//! nothing is read from disk but a repository's `origin`.

use std::collections::BTreeSet;
use std::fmt;
use std::time::Duration;

use smithagents_core::agent::{Agent, MAX_BRANCH_BYTES, MAX_REPOSITORY_BYTES};
use smithagents_core::ids::{AgentId, RepoId};
use smithagents_core::plugin::{RecordLinks, RecordRef};

use crate::repo_identity::{repos_named_within, ALL_REMOTES_TIMEOUT, REMOTE_READ_TIMEOUT};
use crate::store::{Store, StoreError};

/// The most agents, and the most intents, a record links to.
pub const MAX_LINKS: usize = 20;

/// The longest worktree a record can name, in bytes.
pub const MAX_WORKTREE_BYTES: usize = 4096;

/// The values of a record's linking roles, read by the manager. `Debug` says
/// which are set, never their text.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct LinkKeys {
    /// The `worktree` role's value.
    pub worktree: Option<String>,
    /// The `repository` role's value.
    pub repository: Option<String>,
    /// The `branch` role's value.
    pub branch: Option<String>,
}

impl fmt::Debug for LinkKeys {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let shown = |value: &Option<String>| if value.is_some() { "set" } else { "none" };
        write!(
            f,
            "LinkKeys {{ worktree: {}, repository: {}, branch: {} }}",
            shown(&self.worktree),
            shown(&self.repository),
            shown(&self.branch)
        )
    }
}

/// This daemon's open agents and the intents `record` links to, each list
/// newest first and at most [`MAX_LINKS`] long.
///
/// # Errors
///
/// [`StoreError`] when the agents, a repository or the intents cannot be
/// read.
pub async fn links(
    store: &Store,
    record: &RecordRef,
    keys: &LinkKeys,
) -> Result<RecordLinks, StoreError> {
    let agents = agent_links(store, keys, REMOTE_READ_TIMEOUT, ALL_REMOTES_TIMEOUT).await?;
    let limit = u32::try_from(MAX_LINKS).unwrap_or(u32::MAX);
    let intents = store.intents_from_record(record, limit).await?;
    Ok(RecordLinks { agents, intents })
}

/// The agents part of [`links`], with the remote reads' limits given (for
/// this module's own test of the time limits).
async fn agent_links(
    store: &Store,
    keys: &LinkKeys,
    limit: Duration,
    overall: Duration,
) -> Result<Vec<AgentId>, StoreError> {
    let worktree = keys.worktree.as_deref().and_then(worktree_key);
    let by_branch = branch_key(keys);
    // With no linking value the agents are not read.
    if worktree.is_none() && by_branch.is_none() {
        return Ok(Vec::new());
    }
    let open = store.list_agents(false).await?;
    let branch = by_branch.as_ref().map(|(_, branch)| *branch);
    let named = match &by_branch {
        Some((repository, branch)) => {
            repositories_named(store, &open, repository, branch, limit, overall).await?
        }
        None => BTreeSet::new(),
    };
    let mut linked: Vec<&Agent> = open
        .iter()
        .filter(|agent| {
            // A container agent's folder is the daemon's own, never a
            // record's: it links by repository and branch only.
            (works_on_host(agent) && worktree.is_some_and(|w| on_worktree(agent, w)))
                || (branch.is_some()
                    && agent.branch.as_deref() == branch
                    && named.contains(&agent.repo_id))
        })
        .collect();
    // Newest first; the id settles two made at the same moment.
    linked.sort_by(|a, b| b.created_at.cmp(&a.created_at).then(b.id.cmp(&a.id)));
    linked.truncate(MAX_LINKS);
    Ok(linked.into_iter().map(|agent| agent.id).collect())
}

/// The record's worktree as it is compared: absolute, at most
/// [`MAX_WORKTREE_BYTES`] long, one trailing `/` taken off. Never resolved on
/// disk.
fn worktree_key(worktree: &str) -> Option<&str> {
    if worktree.len() > MAX_WORKTREE_BYTES || !worktree.starts_with('/') {
        return None;
    }
    let trimmed = worktree.strip_suffix('/').unwrap_or(worktree);
    (!trimmed.is_empty()).then_some(trimmed)
}

/// The record's repository (in lower case and nothing else) and its branch,
/// when it names both.
fn branch_key(keys: &LinkKeys) -> Option<(String, &str)> {
    let repository = keys.repository.as_deref()?;
    let branch = keys.branch.as_deref()?;
    if repository.is_empty()
        || repository.len() > MAX_REPOSITORY_BYTES
        || branch.is_empty()
        || branch.len() > MAX_BRANCH_BYTES
    {
        return None;
    }
    Some((repository.to_lowercase(), branch))
}

/// Whether `agent` works in a folder of the daemon's own host, so that its
/// `worktree_path` can be compared with a record's folder. A container agent
/// does not, and neither does a Docker Sandboxes worktree agent: the agent
/// itself answers.
fn works_on_host(agent: &Agent) -> bool {
    agent.works_on_host()
}

/// Whether `agent` works in the folder `worktree` (already as compared).
fn on_worktree(agent: &Agent, worktree: &str) -> bool {
    agent
        .worktree_path
        .to_str()
        .is_some_and(|path| path.strip_suffix('/').unwrap_or(path) == worktree)
}

/// The ids of the repositories of the agents on `branch` whose `origin`
/// names `repository`. Each repository is read once.
async fn repositories_named(
    store: &Store,
    agents: &[Agent],
    repository: &str,
    branch: &str,
    limit: Duration,
    overall: Duration,
) -> Result<BTreeSet<RepoId>, StoreError> {
    let candidates: BTreeSet<RepoId> = agents
        .iter()
        .filter(|agent| agent.branch.as_deref() == Some(branch))
        .map(|agent| agent.repo_id)
        .collect();
    let mut repos = Vec::with_capacity(candidates.len());
    for id in candidates {
        if let Some(repo) = store.get_repo(id).await? {
            repos.push(repo);
        }
    }
    Ok(repos_named_within(repos, repository, limit, overall).await)
}

#[cfg(test)]
mod tests {
    use std::io::Write;
    use std::path::{Path, PathBuf};
    use std::process::Command;
    use std::time::Instant;

    use chrono::Utc;
    use smithagents_core::agent::{AgentProgram, AgentState, Isolation, Repo, SourceControl};
    use smithagents_core::palette::palette;
    use tempfile::TempDir;

    use super::*;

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
            .unwrap_or_else(|e| panic!("git {args:?}: {e}"));
        assert!(
            out.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    /// A git repository at `<tmp>/<name>` with one commit and `origin` at
    /// `remote` when there is one (a made-up address, never fetched from).
    fn repo_dir(tmp: &TempDir, name: &str, remote: Option<&str>) -> PathBuf {
        let dir = tmp.path().join(name);
        std::fs::create_dir(&dir).unwrap_or_else(|e| panic!("{name}: {e}"));
        git(&dir, &["init", "-q", "-b", "main"]);
        git(&dir, &["commit", "-q", "--allow-empty", "-m", "init"]);
        if let Some(remote) = remote {
            git(&dir, &["remote", "add", "origin", remote]);
        }
        dir
    }

    async fn add(store: &Store, dir: PathBuf) -> Repo {
        let repo = Repo {
            id: RepoId::new(),
            path: dir,
            source_control: Some(SourceControl::Git {
                default_branch: "main".into(),
            }),
            created_at: Utc::now(),
        };
        store
            .insert_repo(&repo)
            .await
            .unwrap_or_else(|e| panic!("insert repo: {e}"));
        repo
    }

    fn agent_at(repo_id: RepoId, worktree: &Path, branch: Option<&str>) -> Agent {
        Agent {
            id: AgentId::new(),
            name: "agent".into(),
            color: palette()[0],
            repo_id,
            worktree_path: worktree.to_path_buf(),
            branch: branch.map(Into::into),
            harness_session_id: None,
            state: AgentState::Working,
            created_at: Utc::now(),
            closed_at: None,
            intent_id: None,
            program: AgentProgram::ClaudeCode,
            isolation: if branch.is_none() {
                Isolation::Folder
            } else {
                Isolation::Worktree
            },
            delivery: None,
            sandbox: None,
        }
    }

    #[test]
    fn the_debug_of_link_keys_says_which_are_set_and_never_their_text() {
        let keys = LinkKeys {
            worktree: Some("/path/to/sekrit".into()),
            repository: None,
            branch: Some("sekrit-branch".into()),
        };
        let shown = format!("{keys:?}");
        assert_eq!(
            shown,
            "LinkKeys { worktree: set, repository: none, branch: set }"
        );
        assert!(!shown.contains("sekrit"));
    }

    #[tokio::test]
    async fn a_repository_whose_remote_does_not_answer_is_skipped_by_the_links() {
        let tmp = TempDir::new().unwrap_or_else(|e| panic!("tempdir: {e}"));
        let store = Store::open_in_memory()
            .await
            .unwrap_or_else(|e| panic!("store: {e}"));
        // git opens the included file to read it, and a pipe nobody writes
        // to holds it there.
        let fifo = tmp.path().join("never-written");
        let made = Command::new("mkfifo")
            .arg(&fifo)
            .status()
            .unwrap_or_else(|e| panic!("mkfifo: {e}"));
        assert!(made.success());
        let stuck = repo_dir(&tmp, "stuck", None);
        std::fs::OpenOptions::new()
            .append(true)
            .open(stuck.join(".git/config"))
            .and_then(|mut config| {
                config.write_all(format!("[include]\n\tpath = {}\n", fifo.display()).as_bytes())
            })
            .unwrap_or_else(|e| panic!("config: {e}"));
        let stuck = add(&store, stuck).await;
        let widgets = repo_dir(&tmp, "widgets", Some("https://github.com/octo-org/widgets"));
        let widgets = add(&store, widgets).await;
        let wt = tmp.path().join("wt");
        let on_stuck = agent_at(stuck.id, &wt.join("on-stuck"), Some("knob"));
        let on_knob = agent_at(widgets.id, &wt.join("on-knob"), Some("knob"));
        for a in [&on_stuck, &on_knob] {
            store
                .insert_agent(a)
                .await
                .unwrap_or_else(|e| panic!("insert agent: {e}"));
        }

        let keys = LinkKeys {
            worktree: None,
            repository: Some("github.com/octo-org/widgets".into()),
            branch: Some("knob".into()),
        };
        let started = Instant::now();
        // A read that does not end in its own limit fails the test by name
        // and does not hang the test binary.
        let found = tokio::time::timeout(
            Duration::from_secs(30),
            agent_links(&store, &keys, Duration::from_secs(3), ALL_REMOTES_TIMEOUT),
        )
        .await
        .unwrap_or_else(|_| panic!("the read of a remote that does not answer did not end"))
        .unwrap_or_else(|e| panic!("links: {e}"));
        assert_eq!(found, [on_knob.id]);
        assert!(started.elapsed() < Duration::from_secs(20));
    }

    #[tokio::test]
    async fn a_sandboxed_agent_links_by_worktree_only_when_its_work_is_here() {
        use smithagents_core::sandbox::{AgentSandbox, BoxPolicy, SandboxKind};
        let store = Store::open_in_memory()
            .await
            .unwrap_or_else(|e| panic!("store: {e}"));
        let repo = add(&store, PathBuf::from("/path/to/repo")).await;
        let strands = Agent {
            sandbox: Some(AgentSandbox {
                provider: SandboxKind::StrandsBox,
                policy: Some(BoxPolicy::Scoped),
            }),
            ..agent_at(repo.id, Path::new("/path/to/wt"), Some("knob"))
        };
        let docker = Agent {
            sandbox: Some(AgentSandbox {
                provider: SandboxKind::DockerSandboxes,
                policy: None,
            }),
            ..agent_at(repo.id, Path::new("/path/to/wt"), Some("other"))
        };
        for a in [&strands, &docker] {
            store
                .insert_agent(a)
                .await
                .unwrap_or_else(|e| panic!("insert agent: {e}"));
        }
        let keys = LinkKeys {
            worktree: Some("/path/to/wt".into()),
            repository: None,
            branch: None,
        };
        let found = agent_links(&store, &keys, REMOTE_READ_TIMEOUT, ALL_REMOTES_TIMEOUT)
            .await
            .unwrap_or_else(|e| panic!("links: {e}"));
        assert_eq!(
            found,
            [strands.id],
            "its worktree is here; Docker Sandboxes' is not"
        );
    }
}
