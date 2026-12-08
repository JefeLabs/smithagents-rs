//! The start sweep: the profiles of agents that are closed or unknown are
//! deleted, and every finished box of the daemon's box home is cleaned.
//!
//! The daemon keeps no list of boxes: one `profile clean --all` cleans the
//! boxes of every profile, whether or not a turn ever read a box's ID. Box's
//! stderr is read for nothing and the log holds counts, agent ids and
//! profile names the daemon made, never a path or box's words.

use std::path::Path;

use smithagents_core::ids::AgentId;

use super::check::private_folders;
use super::env::{BoxConfig, BoxEnv};
use super::profile::{delete_profile, is_profile_name, profile_name};
use super::runner::{call_box, BoxCall, BOX_CALL_FOR};

/// The most of box's stdout a clean keeps: it says one line.
const CLEAN_OUT_MAX: usize = 64 * 1024;

/// `profile clean --all --no-ask`: every finished box of every profile in
/// box's home.
#[must_use]
pub fn clean_all_args() -> Vec<String> {
    ["profile", "clean", "--all", "--no-ask"]
        .map(str::to_owned)
        .into()
}

/// `profile clean <profile> --no-ask`: every finished box of one profile.
#[must_use]
pub fn clean_profile_args(profile: &str) -> Vec<String> {
    ["profile", "clean", profile, "--no-ask"]
        .map(str::to_owned)
        .into()
}

/// The names of the folders under `<box_home>/profiles` that are shaped as
/// the daemon names a profile, sorted; a missing folder is none.
fn daemon_profiles(box_home: &Path) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(box_home.join("profiles")) else {
        return Vec::new();
    };
    let mut names: Vec<String> = entries
        .filter_map(Result::ok)
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter(|name| is_profile_name(name))
        .collect();
    names.sort();
    names
}

/// The profiles under `<box_home>/profiles` named `sa-` and 12 hex digits
/// that no agent of `keep` owns. Any other folder there is not one the
/// daemon made and is never deleted (`clean --all` still cleans its finished
/// boxes).
#[must_use]
pub fn profiles_to_delete(box_home: &Path, keep: &[AgentId]) -> Vec<String> {
    let kept: Vec<String> = keep.iter().map(|id| profile_name(*id)).collect();
    let mut names = daemon_profiles(box_home);
    names.retain(|name| !kept.contains(name));
    names
}

/// The kept agents whose profile is there, with its name, sorted by name
/// (the agent ids' order).
#[must_use]
pub fn profiles_to_clean(box_home: &Path, keep: &[AgentId]) -> Vec<(AgentId, String)> {
    daemon_profiles(box_home)
        .into_iter()
        .filter_map(|name| {
            keep.iter()
                .find(|id| profile_name(**id) == name)
                .map(|id| (*id, name))
        })
        .collect()
}

/// One clean call, bounded by [`BOX_CALL_FOR`]: whether box answered with
/// exit 0.
async fn clean_call(file: &Path, env: &BoxEnv, config: &BoxConfig, args: Vec<String>) -> bool {
    let call = BoxCall {
        args,
        cwd: config.box_home(),
        env: env.with([]),
        timeout: BOX_CALL_FOR,
        max_out: CLEAN_OUT_MAX,
    };
    matches!(call_box(file, call).await, Ok(out) if out.code == Some(0))
}

/// Deletes each of [`profiles_to_delete`]; then, when [`profiles_to_clean`]
/// is not empty, one `clean --all`, and only when box refuses it, fails or
/// does not answer, each kept profile's clean in order. Runs no box when the
/// profiles folder holds no `sa-` profile. Each call is [`BOX_CALL_FOR`]; a
/// refusal is logged by agent id or profile name, never a path or box's
/// words.
pub async fn sweep_box(file: &Path, env: &BoxEnv, config: &BoxConfig, keep: &[AgentId]) {
    let Some((doomed, kept)) = listed(config, keep).await else {
        return;
    };
    if doomed.is_empty() && kept.is_empty() {
        return;
    }
    delete_doomed(file, env, config, &doomed).await;
    if kept.is_empty() {
        return;
    }
    clean_kept(file, env, config, &kept).await;
}

/// The profiles to delete and the kept ones to clean, listed off the async
/// threads; `None`, with one line and no payload, when the listing task
/// failed.
async fn listed(
    config: &BoxConfig,
    keep: &[AgentId],
) -> Option<(Vec<String>, Vec<(AgentId, String)>)> {
    let home = config.box_home();
    let kept_ids = keep.to_vec();
    let listing = tokio::task::spawn_blocking(move || {
        (
            profiles_to_delete(&home, &kept_ids),
            profiles_to_clean(&home, &kept_ids),
        )
    })
    .await;
    if listing.is_err() {
        tracing::warn!("the Strands Box start sweep could not list the daemon's profiles");
    }
    listing.ok()
}

/// Deletes each of `doomed`; a refusal is logged by profile name, and the
/// count removed is logged once.
async fn delete_doomed(file: &Path, env: &BoxEnv, config: &BoxConfig, doomed: &[String]) {
    let mut removed = 0_usize;
    for name in doomed {
        if delete_profile(file, env, config, name).await.is_ok() {
            removed += 1;
        } else {
            tracing::warn!(
                profile = %name,
                "a Strands Box profile was not deleted; left to the next start"
            );
        }
    }
    if removed > 0 {
        tracing::info!(
            count = removed,
            "Strands Box's start sweep removed profiles"
        );
    }
}

/// Cleans every finished box in one call, else each kept profile's in order.
async fn clean_kept(file: &Path, env: &BoxEnv, config: &BoxConfig, kept: &[(AgentId, String)]) {
    // After a restart box's home may be missing.
    if private_folders(config).await.is_err() {
        tracing::warn!("Strands Box's boxes were not cleaned; box's folders could not be made");
        return;
    }
    if clean_call(file, env, config, clean_all_args()).await {
        return;
    }
    tracing::debug!("Strands Box's clean of every box was refused; cleaning each agent's");
    clean_each(file, env, config, kept).await;
}

/// Each kept profile's boxes, in order; a refusal is logged by agent id.
async fn clean_each(file: &Path, env: &BoxEnv, config: &BoxConfig, kept: &[(AgentId, String)]) {
    for (agent, name) in kept {
        if !clean_call(file, env, config, clean_profile_args(name)).await {
            tracing::warn!(
                agent_id = %agent,
                "a Strands Box agent's boxes were not cleaned; left to the next start"
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_sweep_s_clean_arguments() {
        assert_eq!(clean_all_args(), ["profile", "clean", "--all", "--no-ask"]);
        assert_eq!(
            clean_profile_args("sa-0123456789ab"),
            ["profile", "clean", "sa-0123456789ab", "--no-ask"]
        );
    }

    #[test]
    fn only_profiles_the_daemon_named_are_read_and_the_kept_are_told_apart() {
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let (open, closed) = (AgentId::new(), AgentId::new());
        let profiles = dir.path().join("profiles");
        for name in [
            profile_name(open),
            profile_name(closed),
            "someone-else".to_owned(),
            "sa-0123456789AB".to_owned(),
            "sa-short".to_owned(),
        ] {
            std::fs::create_dir_all(profiles.join(name)).unwrap_or_else(|e| panic!("{e}"));
        }
        // A file of the right name is not a profile.
        std::fs::write(profiles.join("sa-ffffffffffff"), b"").unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(
            profiles_to_delete(dir.path(), &[open]),
            [profile_name(closed)]
        );
        assert_eq!(
            profiles_to_clean(dir.path(), &[open]),
            [(open, profile_name(open))]
        );
        assert!(profiles_to_clean(dir.path(), &[]).is_empty());
        let none = dir.path().join("missing");
        assert!(profiles_to_delete(&none, &[open]).is_empty());
        assert!(profiles_to_clean(&none, &[open]).is_empty());
    }
}
