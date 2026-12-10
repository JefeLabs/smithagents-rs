//! The question before a close, and the start sweep.
//!
//! A close asks the agent's sandbox whether it holds work this computer
//! lacks: it starts the sandbox, brings the branch here, asks git inside, and
//! always stops the sandbox again. The sweep, run when the daemon starts,
//! removes the sandboxes of agents that are gone and clears the key and the
//! placeholders of those that are kept. Both start from the daemon's own
//! files, not from sbx's list of sandboxes; that list is read only to tell a
//! sandbox that is gone from one that could not be reached. Neither holds a
//! repository's lock while calling a piece that takes it.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use smithagents_core::ids::AgentId;
use tokio::time::Instant;

use super::back::{
    bring_back, call_answer, forget_secrets, locked_call, locked_call_until, remove_secrets,
    LockedUntil,
};
use super::create::{git_args, is_gone, remove_sandbox, start_args, stop_args};
use super::env::SbxConfig;
use super::name::{is_sandbox_name, sandbox_name};
use super::runner::{call_sbx, SbxCall, SbxCallError, SbxOut, SbxOutput, SBX_CALL_FOR};
use super::state::{self, AgentFile};
use crate::git::{is_commit_id, HostGit};
use crate::paths::Paths;
use crate::repo_lock::RepoLocks;
use crate::sandbox::{Undelivered, CANNOT_ASK};

/// All the close's question has, the waits for a repository's lock included.
pub const UNDELIVERED_FOR: Duration = Duration::from_secs(20);

/// The most of `git status --porcelain` that is kept: only whether it said
/// anything is read.
const STATUS_MAX: usize = 1024 * 1024;

/// The most of `git rev-parse HEAD` that is kept.
const HEAD_MAX: usize = 1024;

/// Said when the sandbox holds changes that are not committed.
pub const HELD_UNCOMMITTED: &str = "This agent's sandbox holds changes that are not committed, and they are lost when it is closed. Send it a message to commit them, or close it and discard them.";

/// Said when the sandbox holds commits this computer's `branch` lacks and
/// they are kept here under the sandbox's `name`.
#[must_use]
pub fn held_commits(branch: &str, name: &str) -> String {
    format!("This agent's sandbox holds commits that are not on this computer's {branch}. They are under refs/sandboxes/{name}/{branch} until the agent is closed. Close it and discard them only if you do not need them.")
}

/// Said when the sandbox holds commits this computer's `branch` lacks and
/// they could not be copied here.
#[must_use]
pub fn held_not_copied(branch: &str) -> String {
    format!("This agent's sandbox holds commits that are not on this computer's {branch}, and they could not be copied here. Close it and discard them only if you do not need them.")
}

fn cannot_ask() -> Undelivered {
    Undelivered::Held(CANNOT_ASK.to_owned())
}

/// Whether the file's name is this daemon's name for the agent's sandbox.
pub(super) fn is_the_agents(config: &SbxConfig, id: AgentId, state: &AgentFile) -> bool {
    is_sandbox_name(&state.name) && state.name == sandbox_name(&config.paths.home, id)
}

/// What one `git` run inside the sandbox said.
enum Inside {
    /// Exit 0, and what it printed.
    Said(Vec<u8>),
    /// It printed more than was kept.
    Much,
    /// Anything else.
    Failed,
}

/// `git <git>` inside the sandbox's copy of `repository`, which must be
/// running.
async fn inside(
    file: &Path,
    config: &SbxConfig,
    name: &str,
    repository: &Path,
    git: &[&str],
    max: usize,
) -> Inside {
    let answer = call_sbx(
        file,
        SbxCall {
            args: git_args(name, repository, git),
            cwd: config.paths.home.clone(),
            env: config.env.call_env(&[]),
            stdin: None,
            stdout: SbxOut::Keep { max },
            timeout: SBX_CALL_FOR,
        },
    )
    .await;
    match answer {
        Ok(out) if out.code == Some(0) => Inside::Said(out.stdout),
        Err(SbxCallError::TooLarge) => Inside::Much,
        _ => Inside::Failed,
    }
}

/// The agent's sandbox, which sbx no longer has: what only the refs fetched
/// from it hold. They are read before any removal, which deletes them.
async fn asked_of_the_refs(
    config: &SbxConfig,
    repository: &Path,
    name: &str,
    branch: &str,
) -> Undelivered {
    let env = config.env.call_env(&[]);
    let Ok(host) = HostGit::open(repository, Some(env.as_slice())).await else {
        return cannot_ask();
    };
    match host
        .ref_commit(&format!("refs/sandboxes/{name}/{branch}"))
        .await
    {
        Ok(None) => Undelivered::Nothing,
        Ok(Some(tip)) => match host.is_on_branch(&tip, branch).await {
            Ok(true) => Undelivered::Nothing,
            Ok(false) => Undelivered::Held(held_commits(branch, name)),
            Err(_) => cannot_ask(),
        },
        Err(_) => cannot_ask(),
    }
}

/// With the sandbox running and the branch brought here: whether it holds
/// changes that are not committed, then whether its head is on this
/// computer's branch.
async fn asked_inside(
    file: &Path,
    config: &SbxConfig,
    state: &AgentFile,
    repository: &Path,
    branch: &str,
) -> Undelivered {
    let name = &state.name;
    match inside(
        file,
        config,
        name,
        repository,
        &["status", "--porcelain"],
        STATUS_MAX,
    )
    .await
    {
        Inside::Said(said) if said.is_empty() => {}
        Inside::Said(_) | Inside::Much => return Undelivered::Held(HELD_UNCOMMITTED.to_owned()),
        Inside::Failed => return cannot_ask(),
    }
    let Inside::Said(said) = inside(
        file,
        config,
        name,
        repository,
        &["rev-parse", "HEAD"],
        HEAD_MAX,
    )
    .await
    else {
        return cannot_ask();
    };
    let head = String::from_utf8_lossy(&said).trim().to_owned();
    if !is_commit_id(&head) {
        return cannot_ask();
    }
    let env = config.env.call_env(&[]);
    let Ok(host) = HostGit::open(repository, Some(env.as_slice())).await else {
        return cannot_ask();
    };
    match host.is_on_branch(&head, branch).await {
        Ok(true) => Undelivered::Nothing,
        Ok(false) => {
            let ours = format!("refs/sandboxes/{name}/{branch}");
            match host.ref_commit(&ours).await {
                Ok(Some(copied)) if copied == head => Undelivered::Held(held_commits(branch, name)),
                Ok(_) => Undelivered::Held(held_not_copied(branch)),
                Err(_) => cannot_ask(),
            }
        }
        Err(_) => cannot_ask(),
    }
}

/// The question's steps, which start the sandbox (`started` says that a start
/// was asked for and may have happened, so a cut question is still stopped).
async fn ask(
    file: &Path,
    config: &SbxConfig,
    locks: &RepoLocks,
    paths: &Paths,
    id: AgentId,
    state: &mut AgentFile,
    (started, until): (&AtomicBool, Instant),
) -> Undelivered {
    let (Some(repository), Some(branch)) = (state.repository.clone(), state.branch.clone()) else {
        return Undelivered::Nothing;
    };
    let left = || until.saturating_duration_since(Instant::now());
    // The lock is had first, so that a question cut while it waits has
    // started nothing and stops nothing. `started` is set with the lock held:
    // a start the bound cuts may have happened. A step with nothing left of
    // the bound is not made.
    if left().is_zero() {
        return cannot_ask();
    }
    let Some(held) = locks
        .lock_within(&repository, config.repo_wait.min(left()))
        .await
    else {
        return cannot_ask();
    };
    let start_for = left().min(SBX_CALL_FOR);
    if start_for.is_zero() {
        return cannot_ask();
    }
    started.store(true, Ordering::SeqCst);
    let answer = call_answer(file, config, start_args(&state.name), start_for).await;
    drop(held);
    match answer {
        Ok(out) if out.code == Some(0) => {}
        // Only an exit sbx answered, or a file that never started, says that
        // nothing was started. A start the bound cut (or a signal ended) may
        // have happened: `started` stays set and the sandbox is stopped.
        Ok(SbxOutput { code: Some(_), .. }) | Err(SbxCallError::Spawn(_)) => {
            started.store(false, Ordering::SeqCst);
            // A sandbox someone removed by hand: its commits are under the
            // refs the daemon fetched, which a removal would delete.
            return if is_gone(file, config, &state.name, id).await {
                asked_of_the_refs(config, &repository, &state.name, &branch).await
            } else {
                cannot_ask()
            };
        }
        _ => return cannot_ask(),
    }
    bring_back(file, config, locks, paths, id, state, false).await;
    asked_inside(file, config, state, &repository, &branch).await
}

/// Asks the agent's sandbox whether it holds work this computer lacks, as a
/// close does before the agent is closed: the sandbox is started, the
/// branch brought here, `git status --porcelain` and `git rev-parse HEAD`
/// asked inside, and the sandbox is always stopped again when the question
/// started it. A file that is missing, does not read or names another
/// sandbox, a step that fails, and a time-out, all give [`CANNOT_ASK`]; a
/// folder agent holds nothing, and no call is made for it.
///
/// One deadline bounds it all: now plus [`SbxConfig::undelivered_for`] (20 s
/// in production). Each step is given what is left of it (the repository
/// lock's wait, the start's call), and a step with nothing left is not made:
/// the question answers [`CANNOT_ASK`] having started and stopped nothing it
/// has not made. The one exception is the stop of a sandbox the question
/// started: it is never skipped for lack of time, and, as nothing is shutting
/// down, it is an ordinary sbx call: it is given what is left of the deadline
/// or [`SBX_CALL_FOR`] (30 s), whichever is more, for its wait for the
/// repository's lock and its call together. So the longest a close waits for
/// this answer is `undelivered_for` plus `SBX_CALL_FOR`: 50 s in production.
/// A start the question's own bound cuts counts as a start (only an exit sbx
/// answered says it did not), so it is stopped too. A stop that is not made is
/// logged by agent id and left to the sweep.
pub async fn undelivered(
    file: &Path,
    config: &SbxConfig,
    locks: &RepoLocks,
    paths: &Paths,
    id: AgentId,
) -> Undelivered {
    let Some(mut state) = state::read(paths, id).await else {
        return cannot_ask();
    };
    if state.repository.is_none() || state.branch.is_none() {
        return Undelivered::Nothing;
    }
    if !is_the_agents(config, id, &state) {
        return cannot_ask();
    }
    let started = AtomicBool::new(false);
    let until = Instant::now() + config.undelivered_for;
    let answer = tokio::time::timeout_at(
        until,
        ask(
            file,
            config,
            locks,
            paths,
            id,
            &mut state,
            (&started, until),
        ),
    )
    .await
    .unwrap_or_else(|_| cannot_ask());
    if started.load(Ordering::SeqCst) {
        stop_after_question(file, config, locks, &state, id, until).await;
    }
    answer
}

/// The stop of a sandbox the question started. Never skipped for lack of
/// time: it has what is left before `until` or an ordinary call's bound,
/// whichever is more. A stop that is not made is logged by agent id, and why.
async fn stop_after_question(
    file: &Path,
    config: &SbxConfig,
    locks: &RepoLocks,
    state: &AgentFile,
    id: AgentId,
    until: Instant,
) {
    let stop_until = until.max(Instant::now() + SBX_CALL_FOR);
    let stop = stop_args(&state.name);
    let why = match locked_call_until(file, config, locks, state, stop, stop_until).await {
        LockedUntil::Answered(true) => return,
        LockedUntil::Answered(false) => "sbx did not stop it",
        LockedUntil::Busy => "its repository was busy",
        LockedUntil::NoTimeLeft => "no time was left",
    };
    tracing::warn!(agent_id = %id, why, "an agent's sandbox was not stopped after the close's question");
}

/// A kept agent's sandbox, after a daemon that stopped before it could clean
/// up: when its file says a secret may be held, the key and the placeholders
/// are removed (sbx stops using them from a stopped sandbox too, so nothing is
/// started for it); then the sandbox is stopped. Any exit of a stop is
/// accepted. A repository that stays busy leaves the sandbox running until
/// the next start.
async fn clear_kept(
    file: &Path,
    config: &SbxConfig,
    locks: &RepoLocks,
    paths: &Paths,
    id: AgentId,
    mut state: AgentFile,
) {
    if !is_the_agents(config, id, &state) {
        return left(id, "its file names another sandbox");
    }
    let removed = state.secrets_held
        && remove_secrets(file, config, &state.name, &state.placeholders, None).await;
    let stop = locked_call(file, config, locks, &state, stop_args(&state.name)).await;
    if matches!(stop, LockedUntil::Busy | LockedUntil::NoTimeLeft) {
        left(id, "its repository was busy, so it was not stopped");
    }
    if removed {
        forget_secrets(&mut state);
        if state::write(paths, id, &state).await.is_err() {
            left(id, "its file could not be written");
        }
    }
}

/// Logs by agent id that something of an agent's sandbox was left as it is.
fn left(id: AgentId, why: &'static str) {
    tracing::warn!(agent_id = %id, why, "an agent's sandbox was left as it is");
}

/// Removes the empty `<home>/sandboxes/<agent id>/` folder of each agent that
/// is neither kept nor has a file; a folder that holds anything stays.
async fn remove_orphan_folders(paths: &Paths, keep: &[AgentId]) {
    let Ok(mut entries) = tokio::fs::read_dir(paths.sandboxes_dir()).await else {
        return;
    };
    while let Ok(Some(entry)) = entries.next_entry().await {
        let Some(id) = entry
            .file_name()
            .to_str()
            .and_then(|name| name.parse::<AgentId>().ok())
        else {
            continue;
        };
        let is_folder = entry.file_type().await.is_ok_and(|kind| kind.is_dir());
        let has_file = tokio::fs::symlink_metadata(state::file_of(paths, id))
            .await
            .is_ok();
        if is_folder && !keep.contains(&id) && !has_file {
            // Fails for a folder that is not empty, which stays.
            let folder: PathBuf = entry.path();
            let _ = tokio::fs::remove_dir(folder).await;
        }
    }
}

/// The start sweep: every agent's file that reads, in agent id order. Each
/// agent not in `keep` has its sandbox removed with the refs fetched from it
/// ([`remove_sandbox`], which waits for a repository's lock as long as the
/// configuration says); one whose lock was not had or whose removal was
/// refused keeps its file for the next start. Then each kept agent's sandbox
/// is cleared ([`clear_kept`]). A file that does not read is logged by agent
/// id and left, and so is its sandbox. Last, the empty folder of an agent that
/// is neither kept nor has a file is removed. Logs by agent id and outcome
/// only; never fails.
pub async fn sweep(
    file: &Path,
    config: &SbxConfig,
    locks: &RepoLocks,
    paths: &Paths,
    keep: &[AgentId],
) {
    for id in state::unreadable(paths).await {
        tracing::warn!(agent_id = %id, "an agent's sandbox file does not read: it was left, and its sandbox was not swept");
    }
    let (kept, gone): (Vec<_>, Vec<_>) = state::every(paths)
        .await
        .into_iter()
        .partition(|(id, _)| keep.contains(id));
    for (id, _) in gone {
        sweep_one(file, config, locks, id).await;
    }
    for (id, state) in kept {
        clear_kept(file, config, locks, paths, id, state).await;
    }
    remove_orphan_folders(paths, keep).await;
}

/// Removes the sandbox of one agent that is gone, logged by agent id.
async fn sweep_one(file: &Path, config: &SbxConfig, locks: &RepoLocks, id: AgentId) {
    if remove_sandbox(file, config, locks, id).await.is_ok() {
        tracing::info!(agent_id = %id, "an agent's sandbox was swept");
    } else {
        left(id, "its removal was refused");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NAME: &str = "sa-000000-000000000000";

    #[test]
    fn held_sentences_name_the_ref_that_stays() {
        assert_eq!(
            held_commits("agent/a", NAME),
            "This agent's sandbox holds commits that are not on this computer's agent/a. They are under refs/sandboxes/sa-000000-000000000000/agent/a until the agent is closed. Close it and discard them only if you do not need them."
        );
        assert_eq!(
            held_not_copied("agent/a"),
            "This agent's sandbox holds commits that are not on this computer's agent/a, and they could not be copied here. Close it and discard them only if you do not need them."
        );
        assert_eq!(
            HELD_UNCOMMITTED,
            "This agent's sandbox holds changes that are not committed, and they are lost when it is closed. Send it a message to commit them, or close it and discard them."
        );
        // A branch that looks like a placeholder is said as it is.
        assert!(held_not_copied("{x}").contains("computer's {x},"));
    }

    #[test]
    fn the_production_bound_of_the_question_is_twenty_seconds() {
        assert_eq!(UNDELIVERED_FOR, Duration::from_secs(20));
    }
}
