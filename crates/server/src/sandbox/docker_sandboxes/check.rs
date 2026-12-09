//! The check of Docker Sandboxes: `sbx --version`, `sbx diagnose`, and, when
//! those do not show it ready, `sbx policy ls`, each bounded, each run with
//! sbx's own environment.

use std::collections::BTreeMap;
use std::path::Path;

use serde::Deserialize;
use smithagents_core::sandbox::SandboxState;

use super::env::SbxConfig;
use super::runner::{args, call_sbx, SbxCall, SbxOut, SBX_CALL_FOR};
use crate::sandbox::ToolAnswer;

/// The version sbx's `--version` line says: the first word that, with a
/// leading `v` dropped, reads as one.
#[must_use]
pub fn version_of(stdout: &str) -> Option<String> {
    stdout.split_whitespace().find_map(|word| {
        let word = word.strip_prefix('v').unwrap_or(word);
        semver::Version::parse(word).ok().map(|v| v.to_string())
    })
}

/// The three checks of `diagnose` the daemon reads, in the order it asks.
const CHECKED: [&str; 3] = ["daemon", "authentication", "global-network-policy"];

/// One check of `diagnose --format json`: only its id and its status are
/// read (its message and detail may name an account).
#[derive(Deserialize)]
struct Check {
    id: Option<String>,
    status: Option<String>,
}

/// `diagnose --format json`'s document: only its `checks` are read.
#[derive(Deserialize)]
struct Diagnosis {
    checks: Vec<Check>,
}

/// The status of each of the three checks the daemon reads (`daemon`,
/// `authentication`, `global-network-policy`) in `diagnose --format json`'s
/// answer; `None` when the document, or its `checks` array, cannot be read.
/// No other member of the document is read.
#[must_use]
pub fn three_checks(stdout: &[u8]) -> Option<BTreeMap<String, String>> {
    let document: Diagnosis = serde_json::from_slice(stdout).ok()?;
    Some(
        document
            .checks
            .into_iter()
            .filter_map(|check| Some((check.id?, check.status?)))
            .filter(|(id, _)| CHECKED.contains(&id.as_str()))
            .collect(),
    )
}

/// The first line `policy ls` says when it refuses a machine that is signed
/// out of Docker.
const NOT_SIGNED_IN: &str = "error: not signed in to Docker";

/// What the three checks and `policy ls`'s first line of stderr say: all
/// three `pass` is `Ready`; else a first line of exactly [`NOT_SIGNED_IN`] is
/// `NotSignedIn`; anything else is `Unknown`, never a guess.
#[must_use]
pub fn state_of(checks: Option<&BTreeMap<String, String>>, refused: Option<&str>) -> SandboxState {
    let passes = checks.is_some_and(|checks| {
        CHECKED
            .iter()
            .all(|id| checks.get(*id).is_some_and(|status| status == "pass"))
    });
    if passes {
        SandboxState::Ready
    } else if refused == Some(NOT_SIGNED_IN) {
        SandboxState::NotSignedIn
    } else {
        SandboxState::Unknown
    }
}

/// The most bytes of the version line that are read.
const VERSION_MAX: usize = 4096;

/// The most bytes of `diagnose`'s document that are read.
const DIAGNOSE_MAX: usize = 1024 * 1024;

/// Reads sbx's state at `file`: `--version`, then `diagnose --format json`
/// (read whatever its exit status), then, unless that shows it ready,
/// `policy ls` for its refusal. Each call is bounded by [`SBX_CALL_FOR`] and
/// run in the daemon's home with sbx's own environment; the service cuts the
/// whole check at its own time, and a call dropped then ends its group. No
/// warning is ever given.
pub async fn check_sbx(file: &Path, config: &SbxConfig) -> ToolAnswer {
    let call = |words: &[&str], stdout: SbxOut| SbxCall {
        args: args(words),
        cwd: config.paths.home.clone(),
        env: config.env.call_env(&[]),
        stdin: None,
        stdout,
        timeout: SBX_CALL_FOR,
    };
    let asked = call(&["--version"], SbxOut::Keep { max: VERSION_MAX });
    let version = match call_sbx(file, asked).await {
        Ok(answer) if answer.code == Some(0) => {
            version_of(&String::from_utf8_lossy(&answer.stdout))
        }
        _ => None,
    };
    let Some(version) = version else {
        return ToolAnswer::default();
    };
    let diagnosis = call_sbx(
        file,
        call(
            &["diagnose", "--format", "json"],
            SbxOut::Keep { max: DIAGNOSE_MAX },
        ),
    )
    .await
    .ok()
    .and_then(|answer| three_checks(&answer.stdout));
    let mut state = state_of(diagnosis.as_ref(), None);
    if state != SandboxState::Ready {
        // Its stdout is never read; its stderr's first line says why.
        let answer = call_sbx(file, call(&["policy", "ls"], SbxOut::Drop)).await;
        let said = answer.ok().map(|answer| answer.stderr);
        let first = said.as_deref().and_then(|text| text.lines().next());
        state = state_of(diagnosis.as_ref(), first.map(str::trim_end));
    }
    ToolAnswer {
        state,
        version: Some(version),
        warnings: Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_check_reads_three_checks_and_one_refused_line_only() {
        let doc = br#"{"version":"v0.55.0","checks":[
            {"id":"daemon","name":"d","status":"pass","message":"m","hint":"","detail":""},
            {"id":"authentication","name":"a","status":"pass","message":"m","hint":"","detail":""},
            {"id":"global-network-policy","name":"g","status":"pass","message":"m","hint":"","detail":""},
            {"id":"binary-version","name":"b","status":"warn","message":"m","hint":"","detail":""}],
            "summary":{"pass":3,"warn":1,"fail":0,"skip":0}}"#;
        let checks = three_checks(doc).unwrap();
        assert_eq!(checks.len(), 3);
        assert_eq!(state_of(Some(&checks), None), SandboxState::Ready);
        let no_daemon = br#"{"checks":[{"id":"daemon","status":"fail"},{"id":"authentication","status":"skip"},{"id":"global-network-policy","status":"skip"}]}"#;
        let checks = three_checks(no_daemon).unwrap();
        assert_eq!(
            state_of(Some(&checks), Some("error: not signed in to Docker")),
            SandboxState::NotSignedIn
        );
        assert_eq!(
            state_of(Some(&checks), Some("error: something else")),
            SandboxState::Unknown
        );
        assert_eq!(state_of(None, None), SandboxState::Unknown);
        assert_eq!(three_checks(b"not json"), None);
    }

    #[test]
    fn a_version_is_the_first_word_that_reads_as_one() {
        assert_eq!(
            version_of("sbx version v0.55.0 (abc123)").as_deref(),
            Some("0.55.0")
        );
        assert_eq!(version_of("0.56.1\n").as_deref(), Some("0.56.1"));
        assert_eq!(version_of("no version here"), None);
    }
}
