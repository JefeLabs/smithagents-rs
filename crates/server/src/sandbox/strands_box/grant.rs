//! The git grant of a boxed worktree agent: the narrowest folders of the
//! repository's git folder that let the agent commit on its own branch.
//!
//! The agent may read the git folder, and write its objects, its own
//! branch's ref and log folders and its own worktree's entry. It cannot
//! move another branch, a tag, `HEAD` of the main checkout, `config` or
//! `hooks`. Nothing here holds a value; the paths are the person's own
//! folders and are never logged.

use std::io;
use std::path::{Component, Path, PathBuf};

use smithagents_core::agent::Isolation;
use toml_edit::{Array, DocumentMut, Item, Table, TableLike};

use super::profile::could_not_set_up;
use super::rewrite::RewriteError;
use crate::git;
use crate::sandbox::{SandboxRefusal, SandboxedAgent};

/// The folders box is given for a worktree agent's git folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitGrant {
    pub read: Vec<PathBuf>,
    pub write: Vec<PathBuf>,
}

/// The branch's own folder: its first two segments when the second is 8 hex
/// digits and a name follows (`agent/1a2b3c4d/mercury` has
/// `agent/1a2b3c4d`).
#[must_use]
pub fn grant_folder(branch: &str) -> Option<&str> {
    let mut segments = branch.splitn(3, '/');
    let first = segments.next()?;
    let second = segments.next()?;
    let name = segments.next()?;
    let is_hex8 = second.len() == 8
        && second
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
    let usable = !matches!(first, "" | "." | "..") && !name.is_empty();
    (is_hex8 && usable).then(|| &branch[..first.len() + 1 + second.len()])
}

/// The git folder and the branch's own ref folder and log folder: the part
/// of the grant that is computed from the repository and the branch alone,
/// never from a file the boxed agent can write. `None` when the branch has
/// no folder of its own.
#[must_use]
pub fn ref_folders(common: &Path, branch: &str) -> Option<GitGrant> {
    let folder = grant_folder(branch)?;
    Some(GitGrant {
        read: vec![common.to_path_buf()],
        write: vec![
            common.join("refs/heads").join(folder),
            common.join("logs/refs/heads").join(folder),
        ],
    })
}

/// Read the git folder; write `objects`, the branch's ref folder and log
/// folder, and the worktree's own entry. `None` when the branch has no
/// folder of its own.
#[must_use]
pub fn git_grant(common: &Path, worktree_entry: &Path, branch: &str) -> Option<GitGrant> {
    let mut grant = ref_folders(common, branch)?;
    grant.write.insert(0, common.join("objects"));
    grant.write.push(worktree_entry.to_path_buf());
    Some(grant)
}

/// A table of `parent`, made (without a header of its own) when it is not
/// there; `None` when the key holds something that is not a table.
pub(super) fn table_in<'a>(
    parent: &'a mut dyn TableLike,
    key: &str,
) -> Option<&'a mut dyn TableLike> {
    let mut made = Table::new();
    made.set_implicit(true);
    parent
        .entry(key)
        .or_insert(Item::Table(made))
        .as_table_like_mut()
}

/// Adds each of `paths` to the array `key` of `table`, once.
fn add_paths(table: &mut dyn TableLike, key: &str, paths: &[PathBuf]) -> Result<(), RewriteError> {
    let array = table
        .entry(key)
        .or_insert(Item::Value(Array::new().into()))
        .as_array_mut()
        .ok_or(RewriteError::Unreadable)?;
    for path in paths {
        let text = path.to_string_lossy();
        if !array.iter().any(|have| have.as_str() == Some(&*text)) {
            array.push(&*text);
        }
    }
    Ok(())
}

/// Writes `grant` into `[agent.filesystem]` and `[tool.git.filesystem]`:
/// `read` and `write` arrays, each path once.
///
/// # Errors
/// `Unreadable` when a key of either path holds something that is not a
/// table, or `read` or `write` holds something that is not an array: the
/// grant is never skipped without saying so.
pub fn grant_tables(doc: &mut DocumentMut, grant: &GitGrant) -> Result<(), RewriteError> {
    for path in [
        &["agent", "filesystem"][..],
        &["tool", "git", "filesystem"][..],
    ] {
        let mut table: &mut dyn TableLike = doc.as_table_mut();
        for key in path {
            table = table_in(table, key).ok_or(RewriteError::Unreadable)?;
        }
        add_paths(table, "read", &grant.read)?;
        add_paths(table, "write", &grant.write)?;
    }
    Ok(())
}

/// The worktree's entry in the git folder, from its `.git` file's
/// `gitdir: ` line.
///
/// # Errors
/// The file cannot be read or holds no such line.
pub fn worktree_entry(folder: &Path) -> io::Result<PathBuf> {
    let text = std::fs::read_to_string(folder.join(".git"))?;
    text.lines()
        .find_map(|line| line.strip_prefix("gitdir: "))
        .map(|rest| rest.trim_end_matches(['\r', '\n']))
        .filter(|rest| !rest.is_empty())
        .map(PathBuf::from)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "no gitdir line"))
}

/// Makes the ref and log folders the grant writes (git can remove an empty
/// one, and box drops a grant on a path that does not exist).
///
/// # Errors
/// A folder cannot be made.
pub fn make_ref_folders(grant: &GitGrant) -> io::Result<()> {
    let Some(common) = grant.read.first() else {
        return Ok(());
    };
    for path in &grant.write {
        let in_refs = path
            .strip_prefix(common)
            .ok()
            .and_then(|inside| inside.components().next())
            .is_some_and(|first| matches!(first.as_os_str().to_str(), Some("refs" | "logs")));
        if in_refs {
            std::fs::create_dir_all(path)?;
        }
    }
    Ok(())
}

/// `entry` (a `gitdir:` line's path) as an absolute path with no `.` or `..`
/// component left: a relative one is joined to `folder`, and the dots are
/// resolved by their text, never by the file system. `None` when it would
/// climb above the root.
fn resolved_entry(folder: &Path, entry: &Path) -> Option<PathBuf> {
    let mut made = PathBuf::new();
    for part in folder.join(entry).components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                if !made.pop() || made.as_os_str().is_empty() {
                    return None;
                }
            }
            other => made.push(other),
        }
    }
    Some(made)
}

/// The grant of a worktree agent (`None` for a folder agent): `common_dir`,
/// the entry, the branch. It reads the agent's `.git` file, which sits in
/// the agent's own writable folder, so it is for creation only; a turn uses
/// [`turn_ref_folders`].
///
/// # Errors
/// `sandbox_setup_failed` when git, the entry or the branch cannot be read.
pub async fn grant_of(agent: &SandboxedAgent) -> Result<Option<GitGrant>, SandboxRefusal> {
    if agent.isolation != Isolation::Worktree {
        return Ok(None);
    }
    let unreadable = || could_not_set_up("its repository could not be read");
    let common = git::common_dir(&agent.repository)
        .await
        .map_err(|_| unreadable())?;
    let folder = agent.folder.clone();
    let entry = tokio::task::spawn_blocking(move || worktree_entry(&folder))
        .await
        .map_err(|_| unreadable())?
        .map_err(|_| unreadable())?;
    let entry = resolved_entry(&agent.folder, &entry).ok_or_else(unreadable)?;
    agent
        .branch
        .as_deref()
        .and_then(|branch| git_grant(&common, &entry, branch))
        .map(Some)
        .ok_or_else(|| could_not_set_up("its branch has no folder of its own"))
}

/// The ref and log folders of a worktree agent's grant (`None` for a folder
/// agent), from the stored repository and branch alone: nothing is read from
/// the agent's own folder.
///
/// # Errors
/// `sandbox_setup_failed` when git cannot read the repository or the branch
/// has no folder of its own.
pub async fn turn_ref_folders(agent: &SandboxedAgent) -> Result<Option<GitGrant>, SandboxRefusal> {
    if agent.isolation != Isolation::Worktree {
        return Ok(None);
    }
    let common = git::common_dir(&agent.repository)
        .await
        .map_err(|_| could_not_set_up("its repository could not be read"))?;
    agent
        .branch
        .as_deref()
        .and_then(|branch| ref_folders(&common, branch))
        .map(Some)
        .ok_or_else(|| could_not_set_up("its branch has no folder of its own"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_grant_names_only_this_agent_s_folders() {
        let common = Path::new("/path/to/repo/.git");
        let entry = Path::new("/path/to/repo/.git/worktrees/mercury");
        let grant = git_grant(common, entry, "agent/1a2b3c4d/mercury")
            .unwrap_or_else(|| panic!("no grant"));
        assert_eq!(grant.read, [PathBuf::from("/path/to/repo/.git")]);
        assert_eq!(
            grant.write,
            [
                "/path/to/repo/.git/objects",
                "/path/to/repo/.git/refs/heads/agent/1a2b3c4d",
                "/path/to/repo/.git/logs/refs/heads/agent/1a2b3c4d",
                "/path/to/repo/.git/worktrees/mercury",
            ]
            .map(PathBuf::from)
        );
        // A branch in the shared folder is never granted.
        assert_eq!(git_grant(common, entry, "agent/mercury-1a2b3c4d"), None);
        assert_eq!(
            grant_folder("intent/1a2b3c4d/fix/login"),
            Some("intent/1a2b3c4d")
        );
    }

    #[test]
    fn a_branch_without_a_folder_of_its_own_has_none() {
        for branch in [
            "main",
            "fix",
            "agent/mercury",
            "agent/1a2b3c4d",
            "agent/1a2b3c4d/",
            "agent/1A2B3C4D/mercury",
            "agent/1a2b3c4/mercury",
            "agent/1a2b3c4d5/mercury",
            "/1a2b3c4d/mercury",
            "../1a2b3c4d/mercury",
            "agent//mercury",
        ] {
            assert_eq!(grant_folder(branch), None, "{branch:?} has a folder");
        }
    }

    #[test]
    fn the_grant_is_in_both_tables_once() {
        let mut doc: DocumentMut = "packs = []\n".parse().unwrap_or_else(|e| panic!("{e}"));
        let grant = GitGrant {
            read: vec!["/path/to/g".into()],
            write: vec!["/path/to/g/objects".into()],
        };
        grant_tables(&mut doc, &grant).unwrap_or_else(|e| panic!("{e:?}"));
        grant_tables(&mut doc, &grant).unwrap_or_else(|e| panic!("{e:?}"));
        for table in [
            &doc["agent"]["filesystem"],
            &doc["tool"]["git"]["filesystem"],
        ] {
            assert_eq!(table["read"].as_array().map(|a| a.len()), Some(1));
            assert_eq!(
                table["write"]
                    .as_array()
                    .and_then(|a| a.get(0))
                    .and_then(|v| v.as_str()),
                Some("/path/to/g/objects")
            );
        }
    }

    #[test]
    fn a_grant_is_added_to_what_a_table_already_holds() {
        let text = "[agent.filesystem]\nread = [\"/path/to/other\"]\n";
        let mut doc: DocumentMut = text.parse().unwrap_or_else(|e| panic!("{e}"));
        let grant = GitGrant {
            read: vec!["/path/to/g".into()],
            write: vec![],
        };
        grant_tables(&mut doc, &grant).unwrap_or_else(|e| panic!("{e:?}"));
        let read: Vec<&str> = doc["agent"]["filesystem"]["read"]
            .as_array()
            .map(|a| a.iter().filter_map(|v| v.as_str()).collect())
            .unwrap_or_default();
        assert_eq!(read, ["/path/to/other", "/path/to/g"]);
    }

    #[test]
    fn the_worktree_entry_is_read_from_its_git_file() {
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("no folder: {e}"));
        let write = |text: &str| {
            std::fs::write(dir.path().join(".git"), text)
                .unwrap_or_else(|e| panic!("could not write: {e}"))
        };
        write("gitdir: /path/to/repo/.git/worktrees/mercury\n");
        assert_eq!(
            worktree_entry(dir.path()).ok(),
            Some(PathBuf::from("/path/to/repo/.git/worktrees/mercury"))
        );
        write("nothing of the kind\n");
        assert!(worktree_entry(dir.path()).is_err());
        // A folder agent's `.git` is a folder, never a file with a line.
        std::fs::remove_file(dir.path().join(".git")).unwrap_or_else(|e| panic!("{e}"));
        std::fs::create_dir(dir.path().join(".git")).unwrap_or_else(|e| panic!("{e}"));
        assert!(worktree_entry(dir.path()).is_err());
    }

    #[test]
    fn the_ref_folders_are_the_grant_s_own_two_and_nothing_else() {
        let common = Path::new("/path/to/repo/.git");
        let folders =
            ref_folders(common, "agent/1a2b3c4d/mercury").unwrap_or_else(|| panic!("no folders"));
        assert_eq!(folders.read, [PathBuf::from("/path/to/repo/.git")]);
        assert_eq!(
            folders.write,
            [
                "/path/to/repo/.git/refs/heads/agent/1a2b3c4d",
                "/path/to/repo/.git/logs/refs/heads/agent/1a2b3c4d",
            ]
            .map(PathBuf::from)
        );
        assert_eq!(ref_folders(common, "agent/mercury-1a2b3c4d"), None);
    }

    #[test]
    fn a_relative_entry_is_joined_and_cleaned_and_never_climbs_out() {
        let folder = Path::new("/path/to/work");
        let clean = |entry: &str| resolved_entry(folder, Path::new(entry));
        assert_eq!(
            clean("../repo/.git/worktrees/work"),
            Some(PathBuf::from("/path/to/repo/.git/worktrees/work"))
        );
        assert_eq!(
            clean("./../repo/./.git/worktrees/work"),
            Some(PathBuf::from("/path/to/repo/.git/worktrees/work"))
        );
        assert_eq!(
            clean("/path/to/repo/.git/worktrees/work"),
            Some(PathBuf::from("/path/to/repo/.git/worktrees/work"))
        );
        // Out of the root: refused, never turned into `/etc`.
        assert_eq!(clean("../../../../etc"), None);
        assert_eq!(resolved_entry(Path::new("/"), Path::new("..")), None);
        for entry in ["../repo/.git/worktrees/work", "/path/to/./x/../y"] {
            let made = resolved_entry(folder, Path::new(entry))
                .unwrap_or_else(|| panic!("{entry} was refused"));
            assert!(
                made.components()
                    .all(|c| !matches!(c, Component::CurDir | Component::ParentDir)),
                "{}",
                made.display()
            );
        }
    }

    #[test]
    fn a_profile_whose_tables_are_not_tables_is_refused_not_skipped() {
        let grant = GitGrant {
            read: vec!["/path/to/g".into()],
            write: vec!["/path/to/g/objects".into()],
        };
        for text in [
            "agent = 1\n",
            "[agent]\nfilesystem = \"x\"\n",
            "[tool]\ngit = []\n",
            "[agent.filesystem]\nread = \"x\"\n",
            "[agent.filesystem]\nwrite = { a = 1 }\n",
            "[tool.git.filesystem]\nread = 3\n",
        ] {
            let mut doc: DocumentMut = text.parse().unwrap_or_else(|e| panic!("{e}"));
            assert_eq!(
                grant_tables(&mut doc, &grant),
                Err(RewriteError::Unreadable),
                "{text}"
            );
        }
    }

    #[test]
    fn only_the_ref_and_log_folders_are_made_again() {
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("no folder: {e}"));
        let common = dir.path().join("repo/.git");
        let entry = common.join("worktrees/mercury");
        let grant = git_grant(&common, &entry, "agent/1a2b3c4d/mercury")
            .unwrap_or_else(|| panic!("no grant"));
        make_ref_folders(&grant).unwrap_or_else(|e| panic!("{e}"));
        assert!(common.join("refs/heads/agent/1a2b3c4d").is_dir());
        assert!(common.join("logs/refs/heads/agent/1a2b3c4d").is_dir());
        // The entry and the objects belong to git: never made here.
        assert!(!entry.exists());
        assert!(!common.join("objects").exists());
    }
}
