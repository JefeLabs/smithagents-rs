//! The adapter's own file for each agent: `<home>/sandboxes/<agent id>.json`.

use std::fmt;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use smithagents_core::ids::AgentId;

use crate::paths::{ensure_private_dir, replace_private_file, Paths};

/// What the adapter keeps of one agent's sandbox. A private file (0600) in a
/// private folder, written before `sbx create` runs, so every sandbox the
/// daemon made has one.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct AgentFile {
    /// The sandbox's name.
    pub name: String,
    /// The repository's folder, for a worktree agent.
    #[serde(default)]
    pub repository: Option<PathBuf>,
    /// The agent's branch, for a worktree agent.
    #[serde(default)]
    pub branch: Option<String>,
    /// The commit this computer's branch was at when the daemon last left it.
    #[serde(default)]
    pub last_fetch: Option<String>,
    /// The commit the branch is being moved to, written before the move.
    #[serde(default)]
    pub moving_to: Option<String>,
    /// The last record's totals, hosts and counts.
    #[serde(default)]
    pub totals: Option<serde_json::Value>,
    /// The turn's placeholders: the variable's name and its placeholder.
    #[serde(default)]
    pub placeholders: Vec<(String, String)>,
    /// Whether sbx may still hold the agent's key or a placeholder's value.
    #[serde(default)]
    pub secrets_held: bool,
}

impl fmt::Debug for AgentFile {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AgentFile")
            .field("name", &!self.name.is_empty())
            .field("repository", &self.repository.is_some())
            .field("branch", &self.branch.is_some())
            .field("placeholders", &self.placeholders.len())
            .field("secrets_held", &self.secrets_held)
            .finish_non_exhaustive()
    }
}

/// The agent's file.
#[must_use]
pub fn file_of(paths: &Paths, id: AgentId) -> PathBuf {
    paths.sandboxes_dir().join(format!("{id}.json"))
}

/// The agent's file as it reads; `None` when it is not there or cannot be
/// read.
pub async fn read(paths: &Paths, id: AgentId) -> Option<AgentFile> {
    let bytes = tokio::fs::read(file_of(paths, id)).await.ok()?;
    serde_json::from_slice(&bytes).ok()
}

/// Writes the agent's file, replacing what was there; its folder is made
/// private first.
///
/// # Errors
/// The folder or the file could not be written.
pub async fn write(paths: &Paths, id: AgentId, file: &AgentFile) -> std::io::Result<()> {
    let bytes = serde_json::to_vec(file).map_err(std::io::Error::other)?;
    let (folder, path) = (paths.sandboxes_dir(), file_of(paths, id));
    tokio::task::spawn_blocking(move || {
        ensure_private_dir(&folder)?;
        replace_private_file(&path, &bytes)
    })
    .await
    .map_err(std::io::Error::other)?
}

/// Removes the agent's file and its empty folder `<home>/sandboxes/<id>/`,
/// each when it is there; a folder that holds anything stays.
pub async fn forget(paths: &Paths, id: AgentId) {
    let _ = tokio::fs::remove_file(file_of(paths, id)).await;
    // Fails for a folder that is not empty, which stays.
    let _ = tokio::fs::remove_dir(paths.sandbox_agent_dir(id)).await;
}

/// The agents whose `<uuid>.json` is in the folder, in agent id order.
async fn filed(paths: &Paths) -> Vec<AgentId> {
    let Ok(mut entries) = tokio::fs::read_dir(paths.sandboxes_dir()).await else {
        return Vec::new();
    };
    let mut ids = Vec::new();
    while let Ok(Some(entry)) = entries.next_entry().await {
        let name = entry.file_name();
        if let Some(id) = name
            .to_str()
            .and_then(|name| name.strip_suffix(".json"))
            .and_then(|stem| stem.parse::<AgentId>().ok())
        {
            ids.push(id);
        }
    }
    ids.sort();
    ids
}

/// Every agent's file that reads: each `<uuid>.json` of the folder, in agent
/// id order.
pub async fn every(paths: &Paths) -> Vec<(AgentId, AgentFile)> {
    let mut found = Vec::new();
    for id in filed(paths).await {
        if let Some(file) = read(paths, id).await {
            found.push((id, file));
        }
    }
    found
}

/// Every agent whose file is there and does not read, in agent id order: a
/// file that may name a sandbox that runs, which no sweep may drop silently.
pub async fn unreadable(paths: &Paths) -> Vec<AgentId> {
    let mut found = Vec::new();
    for id in filed(paths).await {
        if read(paths, id).await.is_none() {
            found.push(id);
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    use super::*;

    fn world() -> (tempfile::TempDir, Paths) {
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("no folder: {e}"));
        let paths = Paths {
            home: dir.path().join("home"),
        };
        (dir, paths)
    }

    fn a_file(name: &str) -> AgentFile {
        AgentFile {
            name: name.to_owned(),
            repository: Some(PathBuf::from("/path/to/alpha")),
            branch: Some("agent/mercury-1a2b3c4d".to_owned()),
            last_fetch: Some("1".repeat(40)),
            moving_to: None,
            totals: Some(serde_json::json!({"hosts": 2})),
            placeholders: vec![("API_TOKEN".to_owned(), "sa-0123456789ab-x1".to_owned())],
            secrets_held: true,
        }
    }

    #[tokio::test]
    async fn a_file_is_written_privately_read_back_and_replaced() {
        let (_dir, paths) = world();
        let id = AgentId::new();
        assert_eq!(read(&paths, id).await, None, "a file that is not there");
        write(&paths, id, &a_file("sa-b54ddc-0123456789ab"))
            .await
            .unwrap_or_else(|e| panic!("not written: {e}"));
        assert_eq!(
            read(&paths, id).await,
            Some(a_file("sa-b54ddc-0123456789ab"))
        );
        let mode = |path: &std::path::Path| {
            std::fs::metadata(path)
                .unwrap_or_else(|e| panic!("no {}: {e}", path.display()))
                .permissions()
                .mode()
                & 0o777
        };
        assert_eq!(mode(&file_of(&paths, id)), 0o600);
        assert_eq!(mode(&paths.sandboxes_dir()), 0o700);
        assert_eq!(
            file_of(&paths, id),
            paths.sandboxes_dir().join(format!("{id}.json"))
        );
        let mut moved = a_file("sa-b54ddc-0123456789ab");
        moved.moving_to = Some("2".repeat(40));
        write(&paths, id, &moved)
            .await
            .unwrap_or_else(|e| panic!("not written: {e}"));
        assert_eq!(read(&paths, id).await, Some(moved));
    }

    #[tokio::test]
    async fn a_file_that_cannot_be_read_is_no_file() {
        let (_dir, paths) = world();
        let id = AgentId::new();
        std::fs::create_dir_all(paths.sandboxes_dir()).unwrap_or_else(|e| panic!("{e}"));
        std::fs::write(file_of(&paths, id), "not json").unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(read(&paths, id).await, None);
        // A file without its name is no file of ours either.
        std::fs::write(file_of(&paths, id), "{}").unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(read(&paths, id).await, None);
        // A cut file, and a field of the wrong kind.
        std::fs::write(file_of(&paths, id), r#"{"name":"sa-b54ddc-0123"#)
            .unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(read(&paths, id).await, None);
        std::fs::write(file_of(&paths, id), r#"{"name":"x","secrets_held":"yes"}"#)
            .unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(read(&paths, id).await, None);
        // A good write replaces what was there.
        write(&paths, id, &a_file("sa-b54ddc-0123456789ab"))
            .await
            .unwrap_or_else(|e| panic!("not written: {e}"));
        assert!(read(&paths, id).await.is_some());
    }

    #[test]
    fn a_file_prints_no_name_and_no_path() {
        let shown = format!("{:?}", a_file("sa-b54ddc-0123456789ab"));
        for secret in ["sa-b54ddc", "/path/to", "agent/mercury", "API_TOKEN", "x1"] {
            assert!(!shown.contains(secret), "{shown}");
        }
    }

    #[tokio::test]
    async fn forgetting_removes_the_file_and_the_empty_folder_only() {
        let (_dir, paths) = world();
        let (id, other) = (AgentId::new(), AgentId::new());
        for agent in [id, other] {
            write(&paths, agent, &a_file("sa-b54ddc-0123456789ab"))
                .await
                .unwrap_or_else(|e| panic!("not written: {e}"));
            std::fs::create_dir_all(paths.sandbox_agent_dir(agent))
                .unwrap_or_else(|e| panic!("{e}"));
        }
        std::fs::write(paths.sandbox_agent_dir(other).join("kept"), "x")
            .unwrap_or_else(|e| panic!("{e}"));
        forget(&paths, id).await;
        forget(&paths, other).await;
        // Forgetting what is gone is fine.
        forget(&paths, id).await;
        assert!(!file_of(&paths, id).exists());
        assert!(!paths.sandbox_agent_dir(id).exists());
        assert!(!file_of(&paths, other).exists());
        assert!(
            paths.sandbox_agent_dir(other).join("kept").exists(),
            "a folder that holds something was removed"
        );
    }

    #[tokio::test]
    async fn files_come_in_agent_id_order_and_a_file_that_does_not_read_is_listed_apart() {
        let (_dir, paths) = world();
        let mut ids: Vec<AgentId> = (0..4).map(|_| AgentId::new()).collect();
        ids.sort();
        let (good_a, bad_json, good_b, bad_fields) = (ids[0], ids[1], ids[2], ids[3]);
        for agent in [good_b, good_a] {
            write(&paths, agent, &a_file("sa-b54ddc-000000000001"))
                .await
                .unwrap_or_else(|e| panic!("not written: {e}"));
        }
        let dir = paths.sandboxes_dir();
        std::fs::write(file_of(&paths, bad_fields), "{}").unwrap_or_else(|e| panic!("{e}"));
        std::fs::write(file_of(&paths, bad_json), "not json").unwrap_or_else(|e| panic!("{e}"));
        // What is no agent's file is no file that does not read.
        std::fs::write(dir.join("not-an-id.json"), "not json").unwrap_or_else(|e| panic!("{e}"));
        std::fs::write(dir.join(format!("{}.json.bak", AgentId::new())), "x")
            .unwrap_or_else(|e| panic!("{e}"));
        let listed: Vec<AgentId> = every(&paths).await.into_iter().map(|(id, _)| id).collect();
        assert_eq!(listed, [good_a, good_b]);
        assert_eq!(unreadable(&paths).await, [bad_json, bad_fields]);
        // No folder of the daemon's yet: nothing to list.
        let (_other, empty) = world();
        assert_eq!(unreadable(&empty).await, Vec::<AgentId>::new());
    }

    #[tokio::test]
    async fn every_file_that_reads_is_listed_with_its_agent() {
        let (_dir, paths) = world();
        let (one, two) = (AgentId::new(), AgentId::new());
        for (agent, name) in [
            (one, "sa-b54ddc-000000000001"),
            (two, "sa-b54ddc-000000000002"),
        ] {
            write(&paths, agent, &a_file(name))
                .await
                .unwrap_or_else(|e| panic!("not written: {e}"));
        }
        let dir = paths.sandboxes_dir();
        std::fs::write(dir.join(format!("{}.json", AgentId::new())), "not json")
            .unwrap_or_else(|e| panic!("{e}"));
        // A good file under a name that is no agent's id is not listed.
        let good =
            serde_json::to_vec(&a_file("sa-b54ddc-000000000003")).unwrap_or_else(|e| panic!("{e}"));
        std::fs::write(dir.join("not-an-id.json"), &good).unwrap_or_else(|e| panic!("{e}"));
        std::fs::write(dir.join(format!("{}.json.bak", AgentId::new())), &good)
            .unwrap_or_else(|e| panic!("{e}"));
        // A copy beside an agent's own file does not list that agent twice.
        std::fs::write(dir.join(format!("{one}.json.bak")), &good)
            .unwrap_or_else(|e| panic!("{e}"));
        std::fs::write(dir.join("notes.txt"), "x").unwrap_or_else(|e| panic!("{e}"));
        std::fs::create_dir(paths.sandbox_agent_dir(AgentId::new()))
            .unwrap_or_else(|e| panic!("{e}"));
        let mut listed = every(&paths).await;
        listed.sort_by_key(|(_, file)| file.name.clone());
        assert_eq!(
            listed,
            [
                (one, a_file("sa-b54ddc-000000000001")),
                (two, a_file("sa-b54ddc-000000000002"))
            ]
        );
    }
}
