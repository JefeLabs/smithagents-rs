//! Which source repository a plugin's record belongs to.
//!
//! A record names its repository by its identity (the `repository` role,
//! `<host>/<owner>/<name>` in lower case); a source repository is known by
//! its `origin` remote, read with git: its push URL when one is set, else
//! its URL ([`git::origin_url`]). A remote's URL can hold a user name
//! and a password (`https://user:token@host/…`): an identity never holds
//! them, and nothing of a remote's URL is logged, returned or kept.
//!
//! Reading the remotes is bounded, so a route that asks waits on no broken
//! repository: only repositories with source control are read (a plain
//! folder runs no git), at most [`READS_AT_ONCE`] at a time, oldest first;
//! each read ([`git::origin_url`], three short `git` commands) gets
//! [`REMOTE_READ_TIMEOUT`] in all, and the reads of one request
//! [`ALL_REMOTES_TIMEOUT`] together. A read past either is dropped, which
//! kills git with whatever it started, and the repository is skipped, as is
//! every one not read by the overall limit: the request goes on with what
//! it has, so a record whose own repository was passed over lands in the
//! request's `repo_id`.

use std::collections::BTreeSet;
use std::time::Duration;

use futures::StreamExt;
use smithagents_core::agent::{Repo, RepoMatch};
use smithagents_core::ids::RepoId;
use smithagents_core::text;
use tokio::time::Instant;

use crate::git;
use crate::store::{Store, StoreError};

/// The most remotes read at once.
pub const READS_AT_ONCE: usize = 8;
/// The longest the remote of one repository is read for. Reading it takes a
/// few milliseconds; only a repository whose configuration git cannot get
/// through (an include on a stalled network folder) takes this long.
pub const REMOTE_READ_TIMEOUT: Duration = Duration::from_secs(5);
/// The longest the remote reads of one request take together: three times
/// one read's, so one wave of repositories that do not answer still leaves
/// room for the rest.
pub const ALL_REMOTES_TIMEOUT: Duration = Duration::from_secs(15);

/// The repository a remote's URL names, as records name it: its host and
/// path in lower case, without the scheme, a user or password, a port,
/// `.git` or a trailing slash; every part of the path is kept
/// (`gitlab.example.com/group/sub/name`), and there are at least two.
///
/// It reads `scheme://[user[:password]@]host[:port]/path` and git's
/// scp-like `[user@]host:path`. `None` for a local path, a `file:` URL, a
/// path of fewer than two parts, a part that is `.` or `..`, a port that is
/// not a number, a control character anywhere in it (below 0x20, or 0x7f; the white space at
/// its ends is trimmed first), and a path that holds `@`: git can read a password into
/// the path (`user:token@host:path` is the host `user`), so such a URL
/// makes no identity rather than one that holds it.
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

/// The oldest repository with source control whose `origin` names
/// `identity`, compared whole; `None` when none does. A repository whose
/// remote cannot be read, or not in [`REMOTE_READ_TIMEOUT`], or not before
/// the request's reads reach [`ALL_REMOTES_TIMEOUT`], is skipped, with a
/// debug line naming its id only: never its path, its URL or what git said.
pub async fn source_repo_for(store: &Store, identity: &str) -> Result<Option<Repo>, StoreError> {
    source_repo_within(store, identity, REMOTE_READ_TIMEOUT, ALL_REMOTES_TIMEOUT).await
}

/// [`source_repo_for`], each remote read for at most `limit`, and all of
/// them ending `overall` after the first starts.
async fn source_repo_within(
    store: &Store,
    identity: &str,
    limit: Duration,
    overall: Duration,
) -> Result<Option<Repo>, StoreError> {
    // Oldest first, as the store lists them.
    let repos = store
        .list_repos()
        .await?
        .into_iter()
        .filter(|r| !r.is_plain());
    let end = Instant::now() + overall;
    let mut reads = futures::stream::iter(repos)
        .map(|repo| async move {
            // Run when a place is free, so its own limit starts then.
            let until = (Instant::now() + limit).min(end);
            let names = names(&repo, identity, until).await;
            (repo, names)
        })
        // In the order they were started, so the first match is the oldest.
        .buffered(READS_AT_ONCE);
    while let Some((repo, names)) = reads.next().await {
        if names {
            // Dropping the reads still running kills their git.
            return Ok(Some(repo));
        }
    }
    Ok(None)
}

/// The ids of those of `repos` that have source control and whose `origin`
/// names `identity` (compared whole), each remote read as
/// [`source_repo_for`] reads them: at most [`READS_AT_ONCE`] at a time, each
/// for at most `limit` ([`REMOTE_READ_TIMEOUT`] in a daemon), all of them
/// ending `overall` ([`ALL_REMOTES_TIMEOUT`]) after the first starts; one not
/// read in time, or not readable, is left out with a debug line naming its
/// id only.
pub(crate) async fn repos_named_within(
    repos: Vec<Repo>,
    identity: &str,
    limit: Duration,
    overall: Duration,
) -> BTreeSet<RepoId> {
    let end = Instant::now() + overall;
    futures::stream::iter(repos.into_iter().filter(|r| !r.is_plain()))
        .map(|repo| async move {
            // Run when a place is free, so its own limit starts then.
            let until = (Instant::now() + limit).min(end);
            let names = names(&repo, identity, until).await;
            names.then_some(repo.id)
        })
        .buffer_unordered(READS_AT_ONCE)
        .filter_map(futures::future::ready)
        .collect()
        .await
}

/// What `GET /v1/repos/match` answers: the source repository `identity`
/// names ([`source_repo_for`]), and whether it has the local branch
/// `branch`. Both come from a record, so a stranger may have chosen them:
/// neither is logged, and `branch` is checked by
/// [`git::is_valid_branch_name`] before git reads it, then read only as
/// `refs/heads/<branch>` spelled exactly so ([`git::local_branch_commit`]),
/// so a tag, a remote-tracking branch, a commit of that spelling or another
/// spelling of a branch is no branch here.
/// Nothing is fetched: git only reads the repository's configuration and
/// refs.
///
/// The branch is read for at most [`REMOTE_READ_TIMEOUT`], and never past
/// [`ALL_REMOTES_TIMEOUT`] after the request began, so the answer comes
/// within that however many repositories there are. A branch git cannot
/// read in that time, or at all, is not there, with a debug line naming the
/// repository's id only.
pub async fn repo_match(
    store: &Store,
    identity: &str,
    branch: &str,
) -> Result<RepoMatch, StoreError> {
    let end = Instant::now() + ALL_REMOTES_TIMEOUT;
    let Some(repo) = source_repo_for(store, identity).await? else {
        return Ok(RepoMatch {
            repo_id: None,
            branch_exists: false,
        });
    };
    let read = async {
        Ok::<_, git::GitError>(
            git::is_valid_branch_name(&repo.path, branch).await?
                && git::local_branch_commit(&repo.path, branch)
                    .await?
                    .is_some(),
        )
    };
    let until = (Instant::now() + REMOTE_READ_TIMEOUT).min(end);
    // git is not started at all once the request's time is up.
    let read = if Instant::now() < until {
        tokio::time::timeout_at(until, read).await.ok()
    } else {
        None
    };
    let branch_exists = match read {
        Some(Ok(exists)) => exists,
        Some(Err(_)) => {
            tracing::debug!(repo_id = %repo.id, "the branches of a repository could not be read, so the branch is taken as missing");
            false
        }
        None => {
            tracing::debug!(repo_id = %repo.id, "the branches of a repository were not read in time, so the branch is taken as missing");
            false
        }
    };
    Ok(RepoMatch {
        repo_id: Some(repo.id),
        branch_exists,
    })
}

/// What a repository's `origin` names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum IdentityRead {
    /// [`remote_identity`]'s answer.
    Identity(String),
    /// No source control, no `origin`, or one that names no hosted repository.
    NoRemote,
    /// An `origin` whose URL holds a control character, or whose identity holds a hidden
    /// character: it is not shown as it is.
    Hidden,
    /// git could not read it, or not before `until`.
    Unreadable,
}

/// `repo`'s `origin` read until `until`; git is not started for a repository without source
/// control, nor once `until` has passed. A URL holding a control character, or an identity
/// holding a hidden character, is `Hidden`.
/// A debug line names the repository's id only: never its path, its URL or what git said.
pub(crate) async fn read_identity(repo: &Repo, until: Instant) -> IdentityRead {
    if repo.is_plain() {
        return IdentityRead::NoRemote;
    }
    let read = if Instant::now() < until {
        tokio::time::timeout_at(until, git::origin_url(&repo.path))
            .await
            .ok()
    } else {
        None
    };
    match read {
        Some(Ok(url)) => match url.as_deref() {
            // No identity holds a control character, so `remote_identity` answers none for
            // such a URL: it is hidden, not absent.
            Some(url) if url.trim().bytes().any(|b| b < 0x20 || b == 0x7f) => IdentityRead::Hidden,
            url => match url.and_then(remote_identity) {
                Some(identity) if identity.chars().any(text::hidden) => IdentityRead::Hidden,
                Some(identity) => IdentityRead::Identity(identity),
                None => IdentityRead::NoRemote,
            },
        },
        Some(Err(_)) => {
            tracing::debug!(repo_id = %repo.id, "the remote of a repository could not be read");
            IdentityRead::Unreadable
        }
        None => {
            tracing::debug!(repo_id = %repo.id, "the remote of a repository was not read in time");
            IdentityRead::Unreadable
        }
    }
}

/// Whether `repo`'s `origin` names `identity`, read until `until` as [`read_identity`] reads
/// it: one that is not readable, holds a hidden character or names nothing is no match.
async fn names(repo: &Repo, identity: &str, until: Instant) -> bool {
    matches!(read_identity(repo, until).await, IdentityRead::Identity(named) if named == identity)
}

#[cfg(test)]
mod tests {
    use std::io::Write;
    use std::path::{Path, PathBuf};
    use std::process::Command;
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    use chrono::{DateTime, TimeDelta, Utc};
    use smithagents_core::agent::{Repo, SourceControl};
    use smithagents_core::ids::RepoId;
    use tempfile::TempDir;

    use super::*;

    /// Awaits `read` for at most 30 s: a read that does not end in its own
    /// limit fails the test, by name, and does not hang the test binary.
    async fn ending<T>(what: &str, read: impl std::future::Future<Output = T>) -> T {
        tokio::time::timeout(Duration::from_secs(30), read)
            .await
            .unwrap_or_else(|_| panic!("{what} did not end in its own limit"))
    }

    /// A password a remote can hold: made up, and never valid anywhere.
    const PASSWORD: &str = "not-a-real-token";

    #[test]
    fn a_remote_names_its_repository_the_way_records_do() {
        for (url, id) in [
            ("https://github.com/Octo/Alpha.git", "github.com/octo/alpha"),
            (
                "https://user:not-a-real-token@github.com/octo/alpha",
                "github.com/octo/alpha",
            ),
            ("git@github.com:octo/alpha.git", "github.com/octo/alpha"),
            (
                "ssh://git@github.com:22/octo/alpha.git",
                "github.com/octo/alpha",
            ),
            (
                "http://gitlab.example.com/group/sub/name/",
                "gitlab.example.com/group/sub/name",
            ),
            ("git://example.com/octo/alpha", "example.com/octo/alpha"),
            // More spellings of the same repository.
            (
                "HTTPS://GitHub.COM/octo/alpha.GIT/",
                "github.com/octo/alpha",
            ),
            ("https://github.com:443/octo/alpha", "github.com/octo/alpha"),
            (
                "git+ssh://git@github.com/octo/alpha",
                "github.com/octo/alpha",
            ),
            ("github.com:octo/alpha", "github.com/octo/alpha"),
            (
                "git@example.com:/srv/octo/alpha.git",
                "example.com/srv/octo/alpha",
            ),
            // A password with `@` in it: the host is after the last one.
            (
                "https://user:not@a-real-token@github.com/octo/alpha",
                "github.com/octo/alpha",
            ),
            ("  https://github.com/octo/alpha\n", "github.com/octo/alpha"),
        ] {
            assert_eq!(remote_identity(url).as_deref(), Some(id), "{url}");
        }
        for url in [
            "/path/to/alpha",
            "file:///path/to/alpha",
            "../alpha",
            "https://github.com/alpha",
            "https://github.com/",
            "",
            // A local path in every other spelling git takes.
            "file:/path/to/alpha",
            "FILE:///path/to/alpha",
            "./octo:alpha/beta",
            // Not a repository a record can name.
            "https:///octo/alpha",
            "https://github.com:x/octo/alpha",
            "https://github.com/octo/../alpha",
            "https://github.com/octo/./alpha",
            "1https://github.com/octo/alpha",
            "persistent-https::https://github.com/octo/alpha",
            ":octo/alpha",
            "git@:octo/alpha",
            // What git would read as a host `user` with a path holding the
            // password: no identity is made of it.
            "user:not-a-real-token@github.com:octo/alpha",
            // A password with `/` in it, unescaped: the authority ends at the
            // first `/`, so the rest of the password is in the path.
            "https://user:not-a-real/token@github.com/octo/alpha",
        ] {
            assert_eq!(remote_identity(url), None, "{url}");
        }
    }

    #[test]
    fn a_url_with_a_control_character_makes_no_identity() {
        // One row per class: below 0x20 in the host, the path and the scp-like form, a tab,
        // a line feed, an escape, and 0x7f.
        for url in [
            "https://github.com/octo/al\u{1}pha",
            "https://git\u{2}hub.com/octo/alpha",
            "https://github.com/octo/al\tpha",
            "https://github.com/octo/al\npha",
            "https://github.com/octo/al\u{1b}[31mpha",
            "https://github.com/octo/al\u{7f}pha",
            "github.com:octo/al\u{1f}pha",
            "https://github.com/\u{0}octo/alpha",
        ] {
            assert_eq!(remote_identity(url), None, "{url:?}");
        }
    }

    #[test]
    fn an_identity_never_holds_a_user_or_a_password() {
        for url in [
            "https://someone:not-a-real-token@github.com/octo/alpha.git",
            "http://not-a-real-token@github.com/octo/alpha",
            "ssh://someone:not-a-real-token@github.com:22/octo/alpha",
            "someone@github.com:octo/alpha",
            "https://someone:not-a-real-token@github.com:443/octo/alpha",
            "user:not-a-real-token@github.com:octo/alpha",
            "https://user:not-a-real/token@github.com/octo/alpha",
            "https://user:not-a-real-token:more@github.com/octo/alpha",
        ] {
            let id = remote_identity(url);
            assert!(
                id.as_deref()
                    .is_none_or(|id| !id.contains("not-a-real") && !id.contains("someone")),
                "{url}: {id:?}"
            );
        }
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

    /// A git repository at `<tmp>/<name>` with one commit, and `origin` at
    /// `remote` when there is one (a made-up address, never fetched from).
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

    /// Adds the repository at `dir` to `store`, `age` seconds after a fixed
    /// time, with source control, or as a plain folder.
    async fn add(store: &Store, dir: PathBuf, age: i64, source_control: bool) -> Repo {
        let start: DateTime<Utc> = "2026-11-01T00:00:00Z".parse().unwrap();
        let repo = Repo {
            id: RepoId::new(),
            path: dir,
            source_control: source_control.then(|| SourceControl::Git {
                default_branch: "main".into(),
            }),
            created_at: start + TimeDelta::seconds(age),
        };
        store.insert_repo(&repo).await.unwrap();
        repo
    }

    /// Appends `text` to the repository's own configuration file.
    fn append_config(dir: &Path, text: &str) {
        std::fs::OpenOptions::new()
            .append(true)
            .open(dir.join(".git/config"))
            .unwrap()
            .write_all(text.as_bytes())
            .unwrap();
    }

    /// A log writer that keeps everything written to it.
    #[derive(Clone, Default)]
    struct Captured(Arc<Mutex<Vec<u8>>>);

    impl Write for Captured {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(bytes);
            Ok(bytes.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    impl Captured {
        /// Captures everything this thread logs, at every level, until the
        /// guard is dropped.
        fn on_this_thread(&self) -> tracing::subscriber::DefaultGuard {
            let writer = self.clone();
            let subscriber = tracing_subscriber::fmt()
                .with_max_level(tracing::Level::TRACE)
                .with_ansi(false)
                .with_writer(move || writer.clone())
                .finish();
            tracing::subscriber::set_default(subscriber)
        }

        fn text(&self) -> String {
            String::from_utf8_lossy(&self.0.lock().unwrap()).into_owned()
        }
    }

    #[tokio::test]
    async fn the_oldest_source_repository_whose_remote_names_the_record_is_used() {
        let tmp = TempDir::new().unwrap();
        let store = Store::open_in_memory().await.unwrap();
        // A plain folder runs no git, whatever its folder holds.
        let plain = repo_dir(&tmp, "plain", Some("https://github.com/octo/alpha"));
        add(&store, plain, 0, false).await;
        let other = repo_dir(&tmp, "other", Some("https://github.com/octo/beta.git"));
        add(&store, other, 1, true).await;
        let none = repo_dir(&tmp, "none", None);
        add(&store, none, 2, true).await;
        let first = repo_dir(&tmp, "first", Some("git@github.com:Octo/Alpha.git"));
        let first = add(&store, first, 3, true).await;
        let second = repo_dir(&tmp, "second", Some("https://github.com/octo/alpha"));
        let second = add(&store, second, 4, true).await;

        let found = source_repo_for(&store, "github.com/octo/alpha")
            .await
            .unwrap();
        assert_eq!(found.map(|r| r.id), Some(first.id));
        let found = source_repo_for(&store, "github.com/octo/beta")
            .await
            .unwrap();
        assert!(found.is_some_and(|r| r.id != second.id));
        assert_eq!(
            source_repo_for(&store, "github.com/octo/gamma")
                .await
                .unwrap(),
            None
        );
        // An identity is compared whole, never as a pattern or a prefix.
        for identity in [
            "github.com/octo",
            "github.com/octo/%",
            "",
            "github.com/octo/alph",
        ] {
            assert_eq!(
                source_repo_for(&store, identity).await.unwrap(),
                None,
                "{identity}"
            );
        }
    }

    #[tokio::test]
    async fn a_password_in_a_remote_leaves_no_trace_and_an_unreadable_remote_is_skipped() {
        let tmp = TempDir::new().unwrap();
        let store = Store::open_in_memory().await.unwrap();
        // Its configuration names the remote, then cannot be read past it.
        let broken = repo_dir(&tmp, "broken-place", None);
        append_config(
            &broken,
            &format!(
                "[remote \"origin\"]\n\turl = https://someone:{PASSWORD}@github.com/octo/alpha.git\n\
                 [broken\n"
            ),
        );
        let broken = add(&store, broken, 0, true).await;
        let remote = format!("https://someone:{PASSWORD}@github.com/Octo/Alpha.git");
        let secret = repo_dir(&tmp, "secret-place", Some(&remote));
        // Its push address holds a password too, and is the one read.
        git(
            &secret,
            &[
                "config",
                "remote.origin.pushurl",
                &format!("ssh://someone:{PASSWORD}@github.com:22/octo/alpha"),
            ],
        );
        let secret = add(&store, secret, 1, true).await;

        let log = Captured::default();
        let found = {
            let _capturing = log.on_this_thread();
            source_repo_for(&store, "github.com/octo/alpha").await
        };

        let found = found.unwrap();
        assert_eq!(found.as_ref().map(|r| r.id), Some(secret.id));
        let text = log.text();
        let skipped: Vec<&str> = text
            .lines()
            .filter(|line| line.contains(&broken.id.to_string()))
            .collect();
        assert_eq!(skipped.len(), 1, "{text}");
        assert!(skipped[0].contains("DEBUG"), "{text}");
        assert!(skipped[0].contains("could not be read"), "{text}");
        for leak in [
            PASSWORD,
            "someone",
            "broken-place",
            "secret-place",
            "github.com",
        ] {
            assert!(!text.contains(leak), "{leak} is in the log: {text}");
        }
        assert!(!format!("{found:?}").contains(PASSWORD));
    }

    #[tokio::test]
    async fn an_origin_holding_a_hidden_character_is_read_as_hidden() {
        let tmp = TempDir::new().unwrap();
        let store = Store::open_in_memory().await.unwrap();
        // A zero-width space inside the path.
        let joined = repo_dir(
            &tmp,
            "joined",
            Some("https://git.example.com/octo/al\u{200b}pha.git"),
        );
        let joined = add(&store, joined, 0, true).await;
        let plain = repo_dir(
            &tmp,
            "plain",
            Some("https://git.example.com/octo/alpha.git"),
        );
        let plain = add(&store, plain, 1, true).await;
        // A tab inside the path: a control character, which no identity holds.
        let tabbed = repo_dir(
            &tmp,
            "tabbed",
            Some("https://git.example.com/octo/al\tpha.git"),
        );
        let tabbed = add(&store, tabbed, 2, true).await;
        let until = tokio::time::Instant::now() + Duration::from_secs(30);
        assert_eq!(read_identity(&joined, until).await, IdentityRead::Hidden);
        assert_eq!(read_identity(&tabbed, until).await, IdentityRead::Hidden);
        // Another, whose origin is the plain address, reads its identity.
        assert_eq!(
            read_identity(&plain, until).await,
            IdentityRead::Identity("git.example.com/octo/alpha".into())
        );
        // Such an origin names no identity, not even the one that looks like it.
        assert!(!names(&joined, "git.example.com/octo/al\u{200b}pha", until).await);
        assert!(!names(&joined, "git.example.com/octo/alpha", until).await);
    }

    #[tokio::test]
    async fn a_read_whose_time_has_passed_is_unreadable_and_is_not_started() {
        let tmp = TempDir::new().unwrap();
        let store = Store::open_in_memory().await.unwrap();
        let plain = repo_dir(
            &tmp,
            "plain",
            Some("https://git.example.com/octo/alpha.git"),
        );
        let plain = add(&store, plain, 0, true).await;
        // The same repository reads its identity while there is time, and is unreadable once
        // `until` is now or past.
        let later = tokio::time::Instant::now() + Duration::from_secs(30);
        assert_eq!(
            read_identity(&plain, later).await,
            IdentityRead::Identity("git.example.com/octo/alpha".into())
        );
        let now = tokio::time::Instant::now();
        assert_eq!(read_identity(&plain, now).await, IdentityRead::Unreadable);
        let past = now - Duration::from_secs(1);
        assert_eq!(read_identity(&plain, past).await, IdentityRead::Unreadable);
        // A repository without source control has nothing to read, whatever the time.
        let folder = add(&store, tmp.path().join("folder"), 1, false).await;
        assert_eq!(read_identity(&folder, past).await, IdentityRead::NoRemote);
    }

    #[tokio::test]
    async fn a_repository_whose_remote_does_not_answer_is_skipped_in_its_time() {
        let tmp = TempDir::new().unwrap();
        let store = Store::open_in_memory().await.unwrap();
        // git opens the included file to read it, and a pipe nobody writes
        // to holds it there.
        let fifo = tmp.path().join("never-written");
        let made = Command::new("mkfifo").arg(&fifo).status().unwrap();
        assert!(made.success());
        let stuck = repo_dir(&tmp, "stuck", None);
        append_config(&stuck, &format!("[include]\n\tpath = {}\n", fifo.display()));
        let stuck = add(&store, stuck, 0, true).await;
        let alpha = repo_dir(&tmp, "alpha", Some("https://github.com/octo/alpha"));
        let alpha = add(&store, alpha, 1, true).await;

        let log = Captured::default();
        let started = Instant::now();
        let found = {
            let _capturing = log.on_this_thread();
            ending(
                "the read of a remote that does not answer",
                source_repo_within(
                    &store,
                    "github.com/octo/alpha",
                    Duration::from_secs(3),
                    ALL_REMOTES_TIMEOUT,
                ),
            )
            .await
        };
        let took = started.elapsed();

        assert_eq!(found.unwrap().map(|r| r.id), Some(alpha.id));
        // Well before git's own limit of a minute.
        assert!(took < Duration::from_secs(20), "{took:?}");
        let text = log.text();
        let skipped: Vec<&str> = text
            .lines()
            .filter(|line| line.contains(&stuck.id.to_string()))
            .collect();
        assert_eq!(skipped.len(), 1, "{text}");
        assert!(skipped[0].contains("DEBUG"), "{text}");
        assert!(skipped[0].contains("was not read in time"), "{text}");
        assert!(!text.contains("never-written"), "{text}");
    }

    #[tokio::test]
    async fn repos_named_keeps_the_repositories_whose_remote_names_the_identity() {
        let tmp = TempDir::new().unwrap();
        let store = Store::open_in_memory().await.unwrap();
        let fifo = tmp.path().join("never-written");
        let made = Command::new("mkfifo").arg(&fifo).status().unwrap();
        assert!(made.success());
        let stuck = repo_dir(&tmp, "stuck", None);
        append_config(&stuck, &format!("[include]\n\tpath = {}\n", fifo.display()));
        let stuck = add(&store, stuck, 0, true).await;
        let alpha = repo_dir(&tmp, "alpha", Some("https://github.com/Octo/Alpha.git"));
        let alpha = add(&store, alpha, 1, true).await;
        let beta = repo_dir(&tmp, "beta", Some("git@github.com:octo/alpha.git"));
        let beta = add(&store, beta, 2, true).await;
        let gamma = repo_dir(&tmp, "gamma", Some("https://github.com/octo/gamma"));
        let gamma = add(&store, gamma, 3, true).await;
        let plain = repo_dir(&tmp, "plain", Some("https://github.com/octo/alpha"));
        let plain = add(&store, plain, 4, false).await;

        let log = Captured::default();
        let started = Instant::now();
        let named = {
            let _capturing = log.on_this_thread();
            ending(
                "the reads of the repositories, one of which does not answer",
                repos_named_within(
                    vec![alpha.clone(), beta.clone(), gamma, plain, stuck.clone()],
                    "github.com/octo/alpha",
                    Duration::from_secs(3),
                    ALL_REMOTES_TIMEOUT,
                ),
            )
            .await
        };
        assert_eq!(named, BTreeSet::from([alpha.id, beta.id]));
        assert!(started.elapsed() < Duration::from_secs(20));
        // The stuck one is skipped in its time, named by its id only.
        let text = log.text();
        let skipped: Vec<&str> = text
            .lines()
            .filter(|line| line.contains(&stuck.id.to_string()))
            .collect();
        assert_eq!(skipped.len(), 1, "{text}");
        assert!(skipped[0].contains("DEBUG"), "{text}");
        assert!(skipped[0].contains("was not read in time"), "{text}");
        assert!(!text.contains("never-written"), "{text}");
    }

    #[tokio::test]
    async fn the_reads_of_one_request_end_together_at_their_overall_limit() {
        let tmp = TempDir::new().unwrap();
        let store = Store::open_in_memory().await.unwrap();
        let fifo = tmp.path().join("never-written");
        let made = Command::new("mkfifo").arg(&fifo).status().unwrap();
        assert!(made.success());
        // As many repositories that do not answer as are read at once, then
        // the record's own: it is not read before the overall limit.
        let mut stuck = Vec::new();
        for n in 0..READS_AT_ONCE {
            let dir = repo_dir(&tmp, &format!("stuck-{n}"), None);
            append_config(&dir, &format!("[include]\n\tpath = {}\n", fifo.display()));
            stuck.push(add(&store, dir, n as i64, true).await);
        }
        let alpha = repo_dir(&tmp, "alpha", Some("https://github.com/octo/alpha"));
        let alpha = add(&store, alpha, 100, true).await;

        let log = Captured::default();
        let started = Instant::now();
        let found = {
            let _capturing = log.on_this_thread();
            // Each read may take a minute; all of them two seconds.
            ending(
                "the reads of repositories that do not answer",
                source_repo_within(
                    &store,
                    "github.com/octo/alpha",
                    Duration::from_secs(60),
                    Duration::from_secs(2),
                ),
            )
            .await
        };
        let took = started.elapsed();

        assert_eq!(found.unwrap(), None, "the record's own was passed over");
        assert!(took < Duration::from_secs(20), "{took:?}");
        // Each is skipped as one whose remote was not read in time, named
        // by its id only.
        let text = log.text();
        for repo in stuck.iter().chain([&alpha]) {
            let lines: Vec<&str> = text
                .lines()
                .filter(|line| line.contains(&repo.id.to_string()))
                .collect();
            assert_eq!(lines.len(), 1, "{}: {text}", repo.id);
            assert!(lines[0].contains("DEBUG"), "{text}");
            assert!(lines[0].contains("was not read in time"), "{text}");
        }
        assert!(
            !text.contains("stuck-") && !text.contains("never-written"),
            "{text}"
        );
        // With its own limit only, the record's own is found after the
        // repositories that do not answer are skipped.
        let found = ending(
            "the reads of repositories that do not answer, each in its own limit",
            source_repo_within(
                &store,
                "github.com/octo/alpha",
                Duration::from_secs(2),
                Duration::from_secs(60),
            ),
        )
        .await;
        assert_eq!(found.unwrap().map(|r| r.id), Some(alpha.id));
    }

    #[test]
    fn the_overall_limit_is_longer_than_one_read() {
        assert!(ALL_REMOTES_TIMEOUT > REMOTE_READ_TIMEOUT);
        assert_eq!(ALL_REMOTES_TIMEOUT, Duration::from_secs(15));
    }
}
