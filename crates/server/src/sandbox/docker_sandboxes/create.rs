//! An agent's sandbox: made as a clone of the repository on the agent's
//! branch, or over the agent's folder, and removed with the refs fetched
//! from it.
//!
//! A worktree agent's sandbox holds its repository's lock from `create` to
//! the `stop` that follows it, since sbx writes the repository's
//! `.git/config` when a sandbox starts and stops; a folder agent's holds
//! none. A piece that holds the lock calls sbx directly and never one that
//! takes the lock again (a tokio mutex is not re-entrant).

use std::path::Path;
use std::time::Duration;

use smithagents_core::ids::AgentId;
use smithagents_core::limits::MemoryReading;

use super::back::{upload_pack_command, why_no_words, NOT_TEXT};
use super::env::SbxConfig;
use super::name::{is_sandbox_name, sandbox_name};
use super::runner::{
    args, call_sbx, SbxCall, SbxCallError, SbxOut, SbxOutput, SBX_CALL_FOR, SBX_CREATE_FOR,
};
use super::state::{self, AgentFile};
use crate::engine::container::Identity;
use crate::git::{HostGit, Unguarded};
use crate::repo_lock::RepoLocks;
use crate::sandbox::record::home_as_tilde;
use crate::sandbox::{SandboxCode, SandboxRefusal, SandboxedAgent};

/// The most CPUs a sandbox is given.
pub const SBX_MAX_CPUS: usize = 4;
/// The most memory a sandbox is given, in MiB.
pub const SBX_MAX_MEMORY_MIB: u64 = 8192;
/// The CPUs a sandbox is given when the machine's count could not be read.
pub const SBX_CPUS_UNREAD: usize = 2;
/// The memory a sandbox is given, in MiB, when the machine's could not be read.
pub const SBX_MEMORY_MIB_UNREAD: u64 = 4096;

/// The longest line of sbx's or git's that a sentence repeats, in characters.
pub(super) const LINE_MAX: usize = 200;

/// One MiB, in bytes.
const MIB: u64 = 1024 * 1024;

/// What sbx's `create` is told of a sandbox's size. Without it a sandbox
/// takes every CPU and half the memory.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SandboxSize {
    pub cpus: usize,
    pub memory_mib: u64,
}

/// The smaller of [`SBX_MAX_CPUS`] and the machine's CPUs, and the smaller of
/// [`SBX_MAX_MEMORY_MIB`] and half the machine's memory in whole MiB. A
/// reading that is missing, or is 0, gives [`SBX_CPUS_UNREAD`] and
/// [`SBX_MEMORY_MIB_UNREAD`].
#[must_use]
pub fn sandbox_size(cpus: Option<usize>, memory: Option<MemoryReading>) -> SandboxSize {
    let cpus = cpus
        .filter(|cpus| *cpus > 0)
        .map_or(SBX_CPUS_UNREAD, |cpus| cpus.min(SBX_MAX_CPUS));
    let memory_mib = memory
        .map(|reading| reading.total_bytes / 2 / MIB)
        .filter(|mib| *mib > 0)
        .map_or(SBX_MEMORY_MIB_UNREAD, |mib| mib.min(SBX_MAX_MEMORY_MIB));
    SandboxSize { cpus, memory_mib }
}

/// `create`: a clone of the repository `folder` (`clone`), or the agent's
/// folder itself.
#[must_use]
pub fn create_args(name: &str, folder: &Path, clone: bool, size: SandboxSize) -> Vec<String> {
    let cpus = size.cpus.to_string();
    let memory = format!("{}m", size.memory_mib);
    let folder = folder.to_string_lossy();
    let mut words = vec![
        "create",
        "--name",
        name,
        "--cpus",
        cpus.as_str(),
        "--memory",
        memory.as_str(),
        "--skills=off",
    ];
    if clone {
        words.push("--clone");
    }
    words.extend(["claude", &folder]);
    args(&words)
}

/// `exec` of one git command in the sandbox's copy of `repository`, with its
/// hooks and its file-system monitor off.
#[must_use]
pub fn git_args(name: &str, repository: &Path, git: &[&str]) -> Vec<String> {
    let repository = repository.to_string_lossy();
    let mut words = vec![
        "exec",
        "-w",
        &repository,
        name,
        "--",
        "git",
        "-c",
        "core.hooksPath=/dev/null",
        "-c",
        "core.fsmonitor=false",
    ];
    words.extend_from_slice(git);
    args(&words)
}

/// `run -d`: starts the sandbox and leaves it running.
#[must_use]
pub fn start_args(name: &str) -> Vec<String> {
    args(&["run", "-d", "--name", name])
}

/// `stop`.
#[must_use]
pub fn stop_args(name: &str) -> Vec<String> {
    args(&["stop", name])
}

/// `rm --force`.
#[must_use]
pub fn rm_args(name: &str) -> Vec<String> {
    args(&["rm", "--force", name])
}

/// `ls --json`: the sandboxes sbx holds.
#[must_use]
pub fn ls_args() -> Vec<String> {
    args(&["ls", "--json"])
}

/// The names in sbx's `ls --json` answer: a JSON list of objects, each with a
/// string `name`. Anything else is no list.
#[must_use]
pub fn listed_names(stdout: &[u8]) -> Option<Vec<String>> {
    let serde_json::Value::Array(items) = serde_json::from_slice(stdout).ok()? else {
        return None;
    };
    items
        .iter()
        .map(|item| item.get("name")?.as_str().map(str::to_owned))
        .collect()
}

/// The most of `ls --json` that is read.
const LS_MAX: usize = 1024 * 1024;

/// What a sentence says of a failed call: the last line of `stderr` that
/// begins `error: `, without it, else the last line that does not begin with
/// a space, `✓` or `○`, else nothing. The person's home is written `~`, it is
/// cut to `max` characters and it does not end in a `.`.
#[must_use]
pub fn line_of(stderr: &str, user_home: Option<&Path>, max: usize) -> String {
    let said_error = stderr
        .lines()
        .rev()
        .find_map(|line| line.strip_prefix("error: "));
    let line = said_error.or_else(|| {
        stderr
            .lines()
            .rev()
            .find(|line| !line.is_empty() && !line.starts_with([' ', '✓', '○']))
    });
    let mut line = line.unwrap_or_default().to_owned();
    if let Some(home) = user_home
        .map(Path::to_string_lossy)
        .filter(|h| !h.is_empty())
    {
        line = home_as_tilde(&line, &home);
    }
    let cut: String = line.chars().take(max).collect();
    cut.trim_end_matches(['.', ' ']).trim_start().to_owned()
}

const DID_NOT_ANSWER: &str = "its sandbox did not answer in time";
const BRANCH_NOT_MADE: &str = "its branch could not be made in its sandbox";
const BRANCH_NOT_HERE: &str = "its branch is not on this computer";
const NOT_STOPPED: &str = "its sandbox could not be stopped";
const FILE_NOT_WRITTEN: &str = "its file could not be written";
/// What is said of a repository that borrows another repository's objects:
/// neither a sandbox is made for it nor a way back run over it.
pub(super) const BORROWS_OBJECTS: &str = "this repository borrows another repository's objects";
const LINKED_WORKTREE: &str = "Docker Sandboxes cannot guard this folder: it is a linked worktree, whose git folder is outside it. Choose the worktree isolation for this repository.";

/// The refusal of a making: `Docker Sandboxes could not set up this agent:
/// LINE.`, or the sentence alone when there is no line to say.
fn setup_failed(line: &str) -> SandboxRefusal {
    let sentence = if line.is_empty() {
        "Docker Sandboxes could not set up this agent.".to_owned()
    } else {
        format!("Docker Sandboxes could not set up this agent: {line}.")
    };
    SandboxRefusal {
        code: SandboxCode::SetupFailed,
        sentence,
    }
}

/// The refusal of a removal, which the service only logs: `Docker Sandboxes
/// could not remove its sandbox`, then `: LINE` when there is one, then `.`.
fn removal_failed(line: &str) -> SandboxRefusal {
    let sentence = if line.is_empty() {
        "Docker Sandboxes could not remove its sandbox.".to_owned()
    } else {
        format!("Docker Sandboxes could not remove its sandbox: {line}.")
    };
    SandboxRefusal {
        code: SandboxCode::SetupFailed,
        sentence,
    }
}

/// What a failed call says: sbx's own line, or that it did not answer in
/// time; nothing for a file that would not start.
pub(super) fn failure_line(
    answer: &Result<SbxOutput, SbxCallError>,
    user_home: Option<&Path>,
) -> String {
    match answer {
        Ok(out) => line_of(&out.stderr, user_home, LINE_MAX),
        Err(SbxCallError::TimedOut) => DID_NOT_ANSWER.to_owned(),
        Err(_) => String::new(),
    }
}

/// Whether the call ended with exit 0.
pub(super) fn exited_zero(answer: &Result<SbxOutput, SbxCallError>) -> bool {
    matches!(answer, Ok(out) if out.code == Some(0))
}

/// One agent's making.
struct Making<'a> {
    file: &'a Path,
    config: &'a SbxConfig,
    agent: &'a SandboxedAgent,
    name: String,
}

impl Making<'_> {
    /// One sbx call, its standard output dropped, run in the agent's folder
    /// with sbx's environment.
    async fn call(&self, words: Vec<String>, timeout: Duration) -> Result<SbxOutput, SbxCallError> {
        call_sbx(
            self.file,
            SbxCall {
                args: words,
                cwd: self.agent.folder.clone(),
                env: self.config.env.call_env(&[]),
                stdin: None,
                stdout: SbxOut::Drop,
                timeout,
            },
        )
        .await
    }

    /// The agent's file, written before `create` runs so that every sandbox
    /// the daemon made has one: a worktree agent's names its repository and
    /// branch and the commit its branch is at.
    async fn write_file(&self, last_fetch: Option<String>) -> Result<(), SandboxRefusal> {
        let worktree = self.agent.branch.is_some();
        let file = AgentFile {
            name: self.name.clone(),
            repository: worktree.then(|| self.agent.repository.clone()),
            branch: self.agent.branch.clone(),
            last_fetch,
            moving_to: None,
            totals: None,
            placeholders: Vec::new(),
            secrets_held: false,
        };
        state::write(&self.config.paths, self.agent.id, &file)
            .await
            .map_err(|_| setup_failed(FILE_NOT_WRITTEN))
    }

    /// The sandbox's steps, which leave it stopped: `create`; for a worktree
    /// agent, the person's identity and its branch in the clone; `stop`. A
    /// failed step is the words that end the sentence.
    async fn run(&self, worktree: Option<(&HostGit, &str)>) -> Result<(), String> {
        let size = sandbox_size(self.config.cpus, self.config.probe.memory());
        let folder = if worktree.is_some() {
            &self.agent.repository
        } else {
            &self.agent.folder
        };
        let made = self
            .call(
                create_args(&self.name, folder, worktree.is_some(), size),
                SBX_CREATE_FOR,
            )
            .await;
        if !exited_zero(&made) {
            return Err(failure_line(&made, self.config.env.user_home()));
        }
        if let Some((host, from)) = worktree {
            self.branch_in_clone(host, from).await?;
        }
        let stopped = self.call(stop_args(&self.name), SBX_CALL_FOR).await;
        if exited_zero(&stopped) {
            Ok(())
        } else {
            Err(NOT_STOPPED.to_owned())
        }
    }

    /// In the running clone: the person's identity, which sbx gives it none
    /// of, then the agent's branch at the commit it was made at.
    async fn branch_in_clone(&self, host: &HostGit, from: &str) -> Result<(), String> {
        let (name, email) = host.identity().await.unwrap_or((None, None));
        let identity = Identity::or_default(name, email);
        let branch = self.agent.branch.as_deref().unwrap_or_default();
        let steps: [Vec<&str>; 3] = [
            vec!["config", "user.name", &identity.name],
            vec!["config", "user.email", &identity.email],
            vec!["switch", "-c", branch, from],
        ];
        for git in &steps {
            let answer = self
                .call(
                    git_args(&self.name, &self.agent.repository, git),
                    SBX_CALL_FOR,
                )
                .await;
            if !exited_zero(&answer) {
                return Err(BRANCH_NOT_MADE.to_owned());
            }
        }
        Ok(())
    }

    /// What a failed making leaves is removed: `rm --force` once, and, when
    /// that answered 0 or sbx's readable list does not hold the name (a
    /// `create` that was refused made nothing, and sbx answers 1 to `rm` of a
    /// name it does not have), the agent's file. A file whose sandbox could
    /// not be removed stays, so the start sweep can find the sandbox again.
    async fn undo(&self) {
        let removed = self.call(rm_args(&self.name), SBX_CALL_FOR).await;
        if exited_zero(&removed) || is_gone(self.file, self.config, &self.name, self.agent.id).await
        {
            state::forget(&self.config.paths, self.agent.id).await;
        }
    }

    /// The end of a making: a failed step is undone and refused.
    async fn finish(&self, steps: Result<(), String>) -> Result<(), SandboxRefusal> {
        match steps {
            Ok(()) => Ok(()),
            Err(line) => {
                self.undo().await;
                Err(setup_failed(&line))
            }
        }
    }
}

/// A folder agent's folder whose `.git` is a file is a linked worktree: its
/// git folder is outside it, where the sandbox cannot guard it.
async fn refuse_a_linked_worktree(folder: &Path) -> Result<(), SandboxRefusal> {
    let linked = tokio::fs::metadata(folder.join(".git"))
        .await
        .is_ok_and(|entry| entry.is_file());
    if linked {
        return Err(SandboxRefusal {
            code: SandboxCode::FolderRefused,
            sentence: LINKED_WORKTREE.to_owned(),
        });
    }
    Ok(())
}

/// The guarded git over the repository, which must borrow no other
/// repository's objects: the way back could not run over them.
async fn open_guarded(config: &SbxConfig, repository: &Path) -> Result<HostGit, SandboxRefusal> {
    let env = config.env.call_env(&[]);
    let host = HostGit::open(repository, Some(env.as_slice()))
        .await
        .map_err(|unguarded| setup_failed(unguarded.line()))?;
    match host.borrows_objects().await {
        Ok(false) => Ok(host),
        Ok(true) => Err(setup_failed(BORROWS_OBJECTS)),
        Err(_) => Err(setup_failed(Unguarded::ConfigUnread.line())),
    }
}

/// Makes the agent's sandbox and leaves it stopped: a clone of the
/// repository with the agent's branch and the person's git identity for a
/// worktree agent, the agent's own folder for a folder agent. The agent's file
/// is written first. A step that fails removes the sandbox, and the file when
/// that removal answered 0 or sbx's list no longer holds the sandbox;
/// otherwise the file stays for the start sweep.
///
/// A worktree agent's `create`, its steps in the clone and its `stop` are one
/// hold of the repository's lock, which the making waits for.
///
/// # Errors
/// `FolderRefused` for a folder that is a linked worktree; `SetupFailed` for
/// a folder or repository whose path is not valid text, a worktree agent
/// whose work could not come back (off macOS, or with no home folder), a
/// repository whose git cannot be guarded or that borrows another's objects,
/// a file that cannot be written, or a step of sbx that fails.
pub async fn make_sandbox(
    file: &Path,
    config: &SbxConfig,
    locks: &RepoLocks,
    agent: &SandboxedAgent,
) -> Result<(), SandboxRefusal> {
    let making = Making {
        file,
        config,
        agent,
        name: sandbox_name(&config.paths.home, agent.id),
    };
    // The folder sbx is given: a path that is not text would be changed in
    // sbx's words, so it is refused before anything is made.
    let given = if agent.branch.is_some() {
        &agent.repository
    } else {
        &agent.folder
    };
    if given.to_str().is_none() {
        return Err(setup_failed(NOT_TEXT));
    }
    let Some(branch) = agent.branch.as_deref() else {
        refuse_a_linked_worktree(&agent.folder).await?;
        making.write_file(None).await?;
        return making.finish(making.run(None).await).await;
    };
    // A worktree agent's work comes back through sbx's address, which
    // SmithAgents knows only on macOS and with a home folder: without it the
    // agent could never deliver, so it is not made.
    let home = config.env.user_home();
    if upload_pack_command(config.system, file, &making.name, home).is_none() {
        return Err(setup_failed(why_no_words(config.system, home)));
    }
    let host = open_guarded(config, &agent.repository).await?;
    let last_fetch = match host.branch_commit(branch).await {
        Ok(Some(commit)) => commit,
        Ok(None) => return Err(setup_failed(BRANCH_NOT_HERE)),
        Err(_) => return Err(setup_failed(Unguarded::ConfigUnread.line())),
    };
    making.write_file(Some(last_fetch.clone())).await?;
    let _held = locks.lock(&agent.repository).await;
    making
        .finish(making.run(Some((&host, &last_fetch))).await)
        .await
}

/// Removes the agent's sandbox: `rm --force`, under the repository's lock
/// when its file names one; once that answered 0, the refs fetched from it
/// (`refs/sandboxes/<name>/`), then its file. A sandbox with no file is
/// already gone and nothing runs. A failed `rm` of a name that a readable
/// `ls --json` does not list counts as removed. Refs that cannot be deleted
/// are left, and logged by agent id.
///
/// # Errors
/// `SetupFailed` when the repository's lock is not had within the time the
/// configuration gives, when the file cannot be looked at or read, when its
/// name is not a sandbox's or is another daemon's, or when `rm` does not
/// answer 0 and sbx still lists the name (or its list cannot be read): the
/// file is kept, and the sandbox is the next sweep's.
pub async fn remove_sandbox(
    file: &Path,
    config: &SbxConfig,
    locks: &RepoLocks,
    id: AgentId,
) -> Result<(), SandboxRefusal> {
    let Some(kept) = state::read(&config.paths, id).await else {
        // No file is no sandbox of ours; a file that is there and cannot be
        // read may name a sandbox that runs, and stays.
        let looked = tokio::fs::symlink_metadata(state::file_of(&config.paths, id)).await;
        return match looked {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            _ => Err(removal_failed("its file could not be read")),
        };
    };
    if !is_sandbox_name(&kept.name) {
        return Err(removal_failed("its file could not be read"));
    }
    if kept.name != sandbox_name(&config.paths.home, id) {
        return Err(removal_failed("its file names another sandbox"));
    }
    let held = match &kept.repository {
        Some(repository) => Some(
            locks
                .lock_within(repository, config.repo_wait)
                .await
                .ok_or_else(|| removal_failed("its repository is busy with another sandbox"))?,
        ),
        None => None,
    };
    let removed = call_sbx(
        file,
        SbxCall {
            args: rm_args(&kept.name),
            cwd: config.paths.home.clone(),
            env: config.env.call_env(&[]),
            stdin: None,
            stdout: SbxOut::Drop,
            timeout: SBX_CALL_FOR,
        },
    )
    .await;
    if !exited_zero(&removed) && !is_gone(file, config, &kept.name, id).await {
        return Err(removal_failed(""));
    }
    // The lock is held, so the refs go under it.
    if let (Some(repository), Some(_)) = (&kept.repository, &held) {
        delete_fetched_refs(config, repository, &kept.name, id).await;
    }
    drop(held);
    state::forget(&config.paths, id).await;
    Ok(())
}

/// Whether sbx has no sandbox of this name: a readable `ls --json` that does
/// not list it. A list that cannot be read is not an answer. Logged by agent
/// id only.
pub(super) async fn is_gone(file: &Path, config: &SbxConfig, name: &str, id: AgentId) -> bool {
    let listed = call_sbx(
        file,
        SbxCall {
            args: ls_args(),
            cwd: config.paths.home.clone(),
            env: config.env.call_env(&[]),
            stdin: None,
            stdout: SbxOut::Keep { max: LS_MAX },
            timeout: SBX_CALL_FOR,
        },
    )
    .await;
    let names = match listed {
        Ok(out) if out.code == Some(0) => listed_names(&out.stdout),
        _ => None,
    };
    match names {
        Some(names) if !names.iter().any(|listed| listed == name) => {
            tracing::info!(agent_id = %id, "sbx does not list the agent's sandbox: it is taken as removed");
            true
        }
        Some(_) => false,
        None => {
            tracing::warn!(agent_id = %id, "sbx's list of sandboxes could not be read: the agent's file was kept");
            false
        }
    }
}

/// Deletes `refs/sandboxes/<name>/`, which hold only the sandbox's commits.
/// A repository whose git cannot be guarded keeps them; so does a deletion
/// that fails. Logged by agent id only.
async fn delete_fetched_refs(config: &SbxConfig, repository: &Path, name: &str, id: AgentId) {
    let env = config.env.call_env(&[]);
    let Ok(host) = HostGit::open(repository, Some(env.as_slice())).await else {
        tracing::warn!(agent_id = %id, "the refs fetched from a removed sandbox were left: git could not be guarded");
        return;
    };
    if host
        .delete_refs_under(&format!("refs/sandboxes/{name}/"))
        .await
        .is_err()
    {
        tracing::warn!(agent_id = %id, "the refs fetched from a removed sandbox were left");
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;

    const HOME: &str = "/path/to/home";

    #[test]
    fn the_line_is_the_last_error_line_with_the_home_a_tilde_and_no_end_stop() {
        let said = format!(
            "  ✓ mounted — Git repository at {HOME}/repo\nerror: first thing\nerror: no space left under {HOME}/x.\n"
        );
        assert_eq!(
            line_of(&said, Some(Path::new(HOME)), 200),
            "no space left under ~/x"
        );
        // No home known: the path stays.
        assert_eq!(
            line_of(&said, None, 200),
            format!("no space left under {HOME}/x")
        );
        // A home that only starts a longer name is not written `~`.
        assert_eq!(
            line_of("error: in /path/to/home2/x\n", Some(Path::new(HOME)), 200),
            "in /path/to/home2/x"
        );
        assert_eq!(line_of("error: boom...\n", None, 200), "boom");
    }

    #[test]
    fn without_an_error_line_it_is_the_last_line_that_says_something() {
        let said = "  ✓ mounted — Git repository\n○ pulling image\nsomething went wrong\n  try: again\n✓ done\n";
        assert_eq!(line_of(said, None, 200), "something went wrong");
        for nothing in ["", "\n\n", "  ✓ a\n○ b\n   c\n", "error: \n"] {
            assert_eq!(line_of(nothing, None, 200), "", "{nothing:?}");
        }
    }

    #[test]
    fn the_line_is_cut_to_its_characters_not_its_bytes() {
        assert_eq!(line_of("error: abcdefghijklmnop\n", None, 10), "abcdefghij");
        assert_eq!(line_of("error: ééééééé\n", None, 3), "ééé");
        // A cut that ends in a stop loses it too.
        assert_eq!(line_of("error: ab. cd\n", None, 3), "ab");
    }

    #[test]
    fn a_call_with_no_answer_says_what_it_can() {
        let answered = |stderr: &str| {
            Ok(SbxOutput {
                code: Some(1),
                stdout: Vec::new(),
                stderr: stderr.to_owned(),
            })
        };
        assert_eq!(
            failure_line(&answered("error: boom\n"), None),
            "boom",
            "sbx's own line"
        );
        assert_eq!(
            failure_line(&Err(SbxCallError::TimedOut), None),
            "its sandbox did not answer in time"
        );
        assert_eq!(
            failure_line(
                &Err(SbxCallError::Spawn(std::io::ErrorKind::NotFound)),
                None
            ),
            ""
        );
        assert_eq!(failure_line(&answered(""), None), "");
    }

    #[test]
    fn a_list_is_read_only_as_a_list_of_objects_with_a_name() {
        let names = |text: &str| listed_names(text.as_bytes());
        assert_eq!(
            names(r#"[{"name":"sa-a","status":"running"},{"name":"sa-b"}]"#),
            Some(vec!["sa-a".to_owned(), "sa-b".to_owned()])
        );
        assert_eq!(names("[]"), Some(Vec::new()));
        for unread in [
            "",
            "not json",
            "null",
            "{}",
            r#"{"name":"sa-a"}"#,
            r#"{"sandboxes":[{"name":"sa-a"}]}"#,
            r#"["sa-a"]"#,
            r#"[{"name":1}]"#,
            r#"[{"id":"sa-a"}]"#,
            r#"[{"name":"sa-a"},{}]"#,
        ] {
            assert_eq!(names(unread), None, "{unread}");
        }
    }

    #[test]
    fn a_refusal_without_a_line_has_no_empty_colon() {
        assert_eq!(
            setup_failed("").sentence,
            "Docker Sandboxes could not set up this agent."
        );
        assert_eq!(
            setup_failed("its file could not be written").sentence,
            "Docker Sandboxes could not set up this agent: its file could not be written."
        );
    }
}
