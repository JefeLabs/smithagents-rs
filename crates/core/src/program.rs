//! What the daemon says of each agent program and of git: the body of
//! `GET /v1/programs` and `POST /v1/programs/check`.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::agent::{AgentProgram, TurnMode};
use crate::sandbox::SandboxStatus;

/// Whether a program runs on a runtime, and if not, why.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum ProgramState {
    TurnedOff,
    Unsupported,
    Missing,
    TooOld,
    SignedOut,
    UnknownVersion,
    Unchecked,
    Ok,
}

/// One agent program's status. `Debug` prints `command`, `path`,
/// `install_url` and `message` as `Some(..)` or `None` (a file, a link or a
/// sentence a program printed); the other members as they are.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ProgramStatus {
    pub program: AgentProgram,
    /// The agent provider that provides it; `None` with no provider.
    pub plugin_id: Option<String>,
    pub name: String,
    pub command: Option<String>,
    pub state: ProgramState,
    /// On the daemon's machine; shown, never logged.
    pub path: Option<String>,
    pub version: Option<String>,
    pub minimum: Option<String>,
    pub installable: bool,
    pub install_url: Option<String>,
    /// The state's sentence (`ok` and `unchecked`: none).
    pub message: Option<String>,
    #[cfg_attr(
        feature = "schema",
        schemars(schema_with = "crate::schema_helpers::opt_date_time")
    )]
    pub checked_at: Option<DateTime<Utc>>,
    /// The program's hold on this runtime; `None` when it is not held (and
    /// from a daemon that does not hold programs).
    #[serde(default)]
    pub hold: Option<ProgramHold>,
    /// The modes the program's turns can run in; empty from a daemon that
    /// does not list modes.
    #[serde(default)]
    pub modes: Vec<TurnMode>,
}

/// Whether `text` is there, which is all a `Debug` line says of it.
fn shown(text: &Option<String>) -> &'static str {
    if text.is_some() {
        "Some(..)"
    } else {
        "None"
    }
}

impl std::fmt::Debug for ProgramStatus {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProgramStatus")
            .field("program", &self.program)
            .field("plugin_id", &self.plugin_id)
            .field("name", &self.name)
            .field("command", &format_args!("{}", shown(&self.command)))
            .field("state", &self.state)
            .field("path", &format_args!("{}", shown(&self.path)))
            .field("version", &self.version)
            .field("minimum", &self.minimum)
            .field("installable", &self.installable)
            .field("install_url", &format_args!("{}", shown(&self.install_url)))
            .field("message", &format_args!("{}", shown(&self.message)))
            .field("checked_at", &self.checked_at)
            .field("hold", &self.hold)
            .field("modes", &self.modes)
            .finish()
    }
}

/// Why a program is held.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum HoldReason {
    Limit,
    Refused,
    Failing,
    /// A turn found the program's account on hold.
    AccountOnHold,
    /// A turn found that the organization does not allow the sign-in.
    Organization,
    /// A check found the program signed out.
    SignedOut,
    /// A check or a turn found another credential than the assigned one.
    OtherSignIn,
    /// The assigned sign-in's pointer was removed.
    Gone,
    /// A word this build does not know (a newer daemon's reason).
    #[serde(other)]
    Unrecognised,
}

impl HoldReason {
    /// Whether Try again ends a hold of this reason. Exhaustive: a reason
    /// added later is decided here before it compiles.
    pub fn lifted_by_try_again(self) -> bool {
        match self {
            HoldReason::Limit
            | HoldReason::Refused
            | HoldReason::Failing
            | HoldReason::AccountOnHold
            | HoldReason::Organization => true,
            HoldReason::SignedOut
            | HoldReason::OtherSignIn
            | HoldReason::Gone
            | HoldReason::Unrecognised => false,
        }
    }

    /// Whether the reason is about a sign-in (the status reads
    /// `signed_out`). Exhaustive, as [`Self::lifted_by_try_again`].
    pub fn is_sign_in(self) -> bool {
        match self {
            HoldReason::Refused
            | HoldReason::AccountOnHold
            | HoldReason::Organization
            | HoldReason::SignedOut
            | HoldReason::OtherSignIn
            | HoldReason::Gone => true,
            HoldReason::Limit | HoldReason::Failing | HoldReason::Unrecognised => false,
        }
    }

    /// "limit", "refused", "failing", "account_on_hold", "organization",
    /// "signed_out", "other_sign_in", "gone", "unrecognised": the wire word.
    pub fn word(self) -> &'static str {
        match self {
            HoldReason::Limit => "limit",
            HoldReason::Refused => "refused",
            HoldReason::Failing => "failing",
            HoldReason::AccountOnHold => "account_on_hold",
            HoldReason::Organization => "organization",
            HoldReason::SignedOut => "signed_out",
            HoldReason::OtherSignIn => "other_sign_in",
            HoldReason::Gone => "gone",
            HoldReason::Unrecognised => "unrecognised",
        }
    }
}

/// A program held on this runtime: new turns of it are refused and its
/// queued intents wait.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ProgramHold {
    pub reason: HoldReason,
    #[cfg_attr(
        feature = "schema",
        schemars(schema_with = "crate::schema_helpers::date_time")
    )]
    pub since: DateTime<Utc>,
    /// `None`: a person must clear it.
    #[cfg_attr(
        feature = "schema",
        schemars(schema_with = "crate::schema_helpers::opt_date_time")
    )]
    pub until: Option<DateTime<Utc>>,
    /// From `until` on, until the probe's run ends.
    pub probing: bool,
}

/// Whether git runs on a runtime.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum GitState {
    Ok,
    Missing,
    Unchecked,
}

/// git's status. `Debug` prints `path` and `message` as `Some(..)` or
/// `None`; the other members as they are.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct GitStatus {
    pub state: GitState,
    pub path: Option<String>,
    pub version: Option<String>,
    pub message: Option<String>,
    #[cfg_attr(
        feature = "schema",
        schemars(schema_with = "crate::schema_helpers::opt_date_time")
    )]
    pub checked_at: Option<DateTime<Utc>>,
}

impl std::fmt::Debug for GitStatus {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GitStatus")
            .field("state", &self.state)
            .field("path", &format_args!("{}", shown(&self.path)))
            .field("version", &self.version)
            .field("message", &format_args!("{}", shown(&self.message)))
            .field("checked_at", &self.checked_at)
            .finish()
    }
}

/// The body of `GET /v1/programs` and `POST /v1/programs/check`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ProgramsStatus {
    pub programs: Vec<ProgramStatus>,
    pub git: GitStatus,
    /// The container engine; `unknown` from a daemon that does not look at it.
    #[serde(default)]
    pub container_engine: ContainerEngineStatus,
    /// Each sandbox tool this runtime provides, in kind order; `[]` from a
    /// daemon that provides none.
    #[serde(default)]
    pub sandboxes: Vec<SandboxStatus>,
}

/// Whether the container engine (`docker`) runs on a runtime, and if not,
/// why.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum EngineState {
    /// Not looked at: nothing wants the engine, or no check has run.
    #[default]
    Unknown,
    Ready,
    NotInstalled,
    FileUnusable,
    NotRunning,
    TooOld,
    Guarded,
}

impl EngineState {
    /// The wire word. Exhaustive: a state added later is given its word
    /// here before it compiles.
    pub fn word(self) -> &'static str {
        match self {
            EngineState::Unknown => "unknown",
            EngineState::Ready => "ready",
            EngineState::NotInstalled => "not_installed",
            EngineState::FileUnusable => "file_unusable",
            EngineState::NotRunning => "not_running",
            EngineState::TooOld => "too_old",
            EngineState::Guarded => "guarded",
        }
    }
}

/// Whether the image the agents run in is on the runtime.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum ImageState {
    Present,
    Missing,
    Building,
    Failed,
}

/// The image the engine is asked about. `Debug` prints `name` and `sentence`
/// as `Some(..)` or `None`: a person's image can name a private registry, and
/// a failed build's sentence holds a line the engine printed.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ImageStatus {
    pub name: String,
    pub state: ImageState,
    pub sentence: Option<String>,
}

impl std::fmt::Debug for ImageStatus {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let sentence = if self.sentence.is_some() {
            "Some(..)"
        } else {
            "None"
        };
        // A person's image can name a private registry: only whether one is named.
        let name = if self.name.is_empty() {
            "None"
        } else {
            "Some(..)"
        };
        f.debug_struct("ImageStatus")
            .field("name", &format_args!("{name}"))
            .field("state", &self.state)
            .field("sentence", &format_args!("{sentence}"))
            .finish()
    }
}

/// The container engine as the daemon last found it. `Debug` prints `path` and
/// `sentence` as `Some(..)` or `None` (the `file_unusable` sentence names the
/// file); `state`, `version` and `image` as they are.
#[derive(Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default)]
pub struct ContainerEngineStatus {
    pub state: EngineState,
    pub version: Option<String>,
    pub sentence: Option<String>,
    /// The file used (the flag's or the lookup's), when one was run.
    pub path: Option<String>,
    /// Only when `state` is `ready`.
    pub image: Option<ImageStatus>,
}

impl std::fmt::Debug for ContainerEngineStatus {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let shown = |text: &Option<String>| if text.is_some() { "Some(..)" } else { "None" };
        f.debug_struct("ContainerEngineStatus")
            .field("state", &self.state)
            .field("version", &self.version)
            .field("sentence", &format_args!("{}", shown(&self.sentence)))
            .field("path", &format_args!("{}", shown(&self.path)))
            .field("image", &self.image)
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The design's example, no program held.
    const EXAMPLE: &str = r#"{"programs": [
      {"program": "claude_code", "plugin_id": "claude-code", "name": "Claude Code", "command": "claude",
       "state": "ok", "path": "/path/to/claude", "version": "2.1.332", "minimum": "2.1.331",
       "installable": true, "install_url": "https://example.invalid/setup",
       "message": null, "checked_at": "2026-11-29T10:00:00Z", "hold": null,
       "modes": ["ask", "plan", "agent"]},
      {"program": "agy", "plugin_id": "agy", "name": "agy", "command": "agy",
       "state": "unsupported", "path": "/path/to/agy", "version": "1.5.18", "minimum": "1.5.18",
       "installable": true, "install_url": null,
       "message": "This daemon cannot run agy yet.", "checked_at": "2026-11-29T10:00:00Z",
       "hold": null, "modes": ["agent"]},
      {"program": "codex", "plugin_id": null, "name": "Codex", "command": null,
       "state": "unsupported", "path": null, "version": null, "minimum": null,
       "installable": false, "install_url": null,
       "message": "This daemon cannot run Codex yet.", "checked_at": null, "hold": null,
       "modes": ["agent"]}],
     "git": {"state": "ok", "path": "/path/to/git", "version": "2.47.1", "message": null,
             "checked_at": "2026-11-29T10:00:00Z"},
     "container_engine": {"state": "ready", "version": "27.3.1", "sentence": null,
             "path": "/path/to/docker",
             "image": {"name": "smithagents-agent:1", "state": "present", "sentence": null}},
     "sandboxes": [
      {"provider": "strands_box", "state": "ready", "version": "0.3.3", "path": "/path/to/box",
       "sentence": null, "warnings": []},
      {"provider": "docker_sandboxes", "state": "needs_policy", "version": "0.9.0", "path": "/path/to/sbx",
       "sentence": "Docker Sandboxes needs a network preset before it runs without a terminal. SmithAgents does not set it, because it applies to all your sandboxes: in a terminal, run sbx policy init balanced (or allow-all, or deny-all), then press Check.",
       "warnings": []}]}"#;

    /// The design's held Codex: failing, until a quarter of an hour on.
    const HELD_EXAMPLE: &str = r#"{"program": "codex", "plugin_id": "codex", "name": "Codex",
     "command": "codex", "state": "ok",
     "path": "/path/to/codex", "version": "0.151.0", "minimum": "0.151.0",
     "installable": true, "install_url": "https://github.com/openai/codex", "message": null,
     "checked_at": "2026-11-29T10:00:00Z",
     "hold": {"reason": "failing", "since": "2026-11-29T14:10:00Z",
              "until": "2026-11-29T14:25:00Z", "probing": false},
     "modes": ["agent"]}"#;

    fn time(text: &str) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339(text).unwrap().to_utc()
    }

    #[test]
    fn the_designs_json_reads_and_writes_back_equal() {
        let status: ProgramsStatus = serde_json::from_str(EXAMPLE).unwrap();
        assert_eq!(status.programs.len(), 3);
        assert_eq!(status.programs[0].program, AgentProgram::ClaudeCode);
        assert_eq!(status.programs[0].state, ProgramState::Ok);
        assert_eq!(status.programs[2].plugin_id, None);
        assert_eq!(status.git.state, GitState::Ok);
        let again: ProgramsStatus =
            serde_json::from_str(&serde_json::to_string(&status).unwrap()).unwrap();
        assert_eq!(again, status);
        let wire: serde_json::Value = serde_json::to_value(&status).unwrap();
        assert_eq!(
            wire,
            serde_json::from_str::<serde_json::Value>(EXAMPLE).unwrap()
        );
    }

    #[test]
    fn a_status_from_a_daemon_before_the_engine_reads_it_unknown() {
        let mut old: serde_json::Value = serde_json::from_str(EXAMPLE).unwrap();
        old.as_object_mut().unwrap().remove("container_engine");
        let status: ProgramsStatus = serde_json::from_value(old).unwrap();
        assert_eq!(status.container_engine, ContainerEngineStatus::default());
    }

    #[test]
    fn a_status_from_a_daemon_before_the_sandboxes_reads_none() {
        let mut old: serde_json::Value = serde_json::from_str(EXAMPLE).unwrap();
        old.as_object_mut().unwrap().remove("sandboxes");
        let status: ProgramsStatus = serde_json::from_value(old).unwrap();
        assert!(status.sandboxes.is_empty());
        let full: ProgramsStatus = serde_json::from_str(EXAMPLE).unwrap();
        assert_eq!(full.sandboxes.len(), 2);
        assert_eq!(
            full.sandboxes[1].state,
            crate::sandbox::SandboxState::NeedsPolicy
        );
    }

    #[test]
    fn the_designs_hold_example_reads_and_writes_back_equal() {
        let example: serde_json::Value = serde_json::from_str(HELD_EXAMPLE).unwrap();
        let status: ProgramStatus = serde_json::from_value(example.clone()).unwrap();
        assert_eq!(
            status.hold,
            Some(ProgramHold {
                reason: HoldReason::Failing,
                since: time("2026-11-29T14:10:00Z"),
                until: Some(time("2026-11-29T14:25:00Z")),
                probing: false,
            })
        );
        assert_eq!(serde_json::to_value(&status).unwrap(), example);

        let not_held = ProgramStatus {
            hold: None,
            ..status
        };
        let wire = serde_json::to_value(&not_held).unwrap();
        assert_eq!(wire.get("hold"), Some(&serde_json::Value::Null));
    }

    #[test]
    fn the_existing_example_now_has_hold_null() {
        let example: serde_json::Value = serde_json::from_str(EXAMPLE).unwrap();
        for program in example["programs"].as_array().unwrap() {
            assert_eq!(program.get("hold"), Some(&serde_json::Value::Null));
        }
        let status: ProgramsStatus = serde_json::from_value(example).unwrap();
        assert!(status.programs.iter().all(|p| p.hold.is_none()));
    }

    #[test]
    fn a_programs_status_without_hold_reads_as_not_held() {
        let mut example: serde_json::Value = serde_json::from_str(EXAMPLE).unwrap();
        example["programs"][0]
            .as_object_mut()
            .unwrap()
            .remove("hold")
            .unwrap();
        let status: ProgramsStatus = serde_json::from_value(example).unwrap();
        assert_eq!(status.programs[0].program, AgentProgram::ClaudeCode);
        assert_eq!(status.programs[0].hold, None);
    }

    #[test]
    fn a_reason_this_build_does_not_know_reads_as_unrecognised() {
        let hold: ProgramHold = serde_json::from_str(
            r#"{"reason":"next_reason","since":"2026-11-29T14:10:00Z","until":null,"probing":false}"#,
        )
        .unwrap();
        assert_eq!(hold.reason, HoldReason::Unrecognised);
        assert_eq!(hold.until, None);
        assert_eq!(HoldReason::Unrecognised.word(), "unrecognised");
    }

    #[test]
    fn each_reason_has_one_wire_word_in_both_enums() {
        use crate::sign_ins::SignInHoldReason as S;
        for (program, sign_in, word) in [
            (HoldReason::Limit, S::Limit, "limit"),
            (HoldReason::Refused, S::Refused, "refused"),
            (HoldReason::Failing, S::Failing, "failing"),
            (
                HoldReason::AccountOnHold,
                S::AccountOnHold,
                "account_on_hold",
            ),
            (HoldReason::Organization, S::Organization, "organization"),
            (HoldReason::SignedOut, S::SignedOut, "signed_out"),
            (HoldReason::OtherSignIn, S::OtherSignIn, "other_sign_in"),
            (HoldReason::Gone, S::Gone, "gone"),
            (HoldReason::Unrecognised, S::Unrecognised, "unrecognised"),
        ] {
            assert_eq!(
                serde_json::to_value(program).unwrap(),
                serde_json::json!(word)
            );
            assert_eq!(
                serde_json::to_value(sign_in).unwrap(),
                serde_json::json!(word)
            );
            // And back: each word reads as its own variant, not as
            // `Unrecognised` by way of `#[serde(other)]`.
            assert_eq!(
                serde_json::from_value::<HoldReason>(serde_json::json!(word)).unwrap(),
                program
            );
            assert_eq!(
                serde_json::from_value::<S>(serde_json::json!(word)).unwrap(),
                sign_in
            );
            assert_eq!(program.word(), word);
            assert_eq!(HoldReason::from(sign_in), program);
            assert_eq!(S::from(program), sign_in);
        }
        // A word a newer build writes reads as `Unrecognised` in both.
        assert_eq!(
            serde_json::from_str::<HoldReason>("\"next_reason\"").unwrap(),
            HoldReason::Unrecognised
        );
        assert_eq!(
            serde_json::from_str::<S>("\"next_reason\"").unwrap(),
            S::Unrecognised
        );
    }

    #[test]
    fn try_again_lifts_what_the_design_says_it_lifts_and_a_sign_in_reason_says_so() {
        use HoldReason::*;
        assert_eq!(
            [Limit, Refused, Failing, AccountOnHold, Organization]
                .map(HoldReason::lifted_by_try_again),
            [true; 5]
        );
        assert_eq!(
            [SignedOut, OtherSignIn, Gone, Unrecognised].map(HoldReason::lifted_by_try_again),
            [false; 4]
        );
        assert_eq!(
            [Limit, Failing, Unrecognised].map(HoldReason::is_sign_in),
            [false; 3]
        );
        assert_eq!(
            [
                Refused,
                AccountOnHold,
                Organization,
                SignedOut,
                OtherSignIn,
                Gone
            ]
            .map(HoldReason::is_sign_in),
            [true; 6]
        );
    }

    #[test]
    fn every_state_has_its_word() {
        let words = [
            (ProgramState::TurnedOff, "turned_off"),
            (ProgramState::Unsupported, "unsupported"),
            (ProgramState::Missing, "missing"),
            (ProgramState::TooOld, "too_old"),
            (ProgramState::SignedOut, "signed_out"),
            (ProgramState::UnknownVersion, "unknown_version"),
            (ProgramState::Unchecked, "unchecked"),
            (ProgramState::Ok, "ok"),
        ];
        for (state, word) in words {
            assert_eq!(serde_json::to_value(state).unwrap(), word);
            assert_eq!(
                serde_json::from_value::<ProgramState>(word.into()).unwrap(),
                state
            );
        }
        for (state, word) in [
            (GitState::Ok, "ok"),
            (GitState::Missing, "missing"),
            (GitState::Unchecked, "unchecked"),
        ] {
            assert_eq!(serde_json::to_value(state).unwrap(), word);
        }
    }

    #[test]
    fn the_engine_status_is_the_designs_json_and_unknown_by_default() {
        let ready = r#"{"state": "ready", "version": "27.3.1", "sentence": null, "path": "/path/to/docker",
                      "image": {"name": "smithagents-agent:1", "state": "present", "sentence": null}}"#;
        let status: ContainerEngineStatus = serde_json::from_str(ready).unwrap();
        assert_eq!(
            (status.state, status.image.as_ref().unwrap().state),
            (EngineState::Ready, ImageState::Present)
        );
        assert_eq!(
            serde_json::to_value(&status).unwrap(),
            serde_json::from_str::<serde_json::Value>(ready).unwrap()
        );
        assert_eq!(
            serde_json::to_value(ContainerEngineStatus::default()).unwrap(),
            serde_json::json!({"state": "unknown", "version": null, "sentence": null, "path": null, "image": null})
        );
        assert_eq!(
            serde_json::from_str::<ContainerEngineStatus>("{}").unwrap(),
            ContainerEngineStatus::default()
        );
        assert!(
            !format!("{status:?}").contains("/path/to/docker"),
            "Debug prints no path"
        );
        // The `file_unusable` sentence names the file: its Debug prints neither.
        let unusable = ContainerEngineStatus {
            state: EngineState::FileUnusable,
            sentence: Some("The Docker program --docker-bin gives (/path/to/docker) is not a file that can be run. Start the daemon with another --docker-bin.".into()),
            ..ContainerEngineStatus::default()
        };
        let shown = format!("{unusable:?}");
        assert!(
            !shown.contains("/path/to/docker") && shown.contains("FileUnusable"),
            "{shown}"
        );
        let words = [
            (EngineState::Unknown, "unknown"),
            (EngineState::Ready, "ready"),
            (EngineState::NotInstalled, "not_installed"),
            (EngineState::FileUnusable, "file_unusable"),
            (EngineState::NotRunning, "not_running"),
            (EngineState::TooOld, "too_old"),
            (EngineState::Guarded, "guarded"),
        ];
        for (state, word) in words {
            assert_eq!(
                (serde_json::to_value(state).unwrap(), state.word()),
                (serde_json::json!(word), word)
            );
        }
        for (state, word) in [
            (ImageState::Present, "present"),
            (ImageState::Missing, "missing"),
            (ImageState::Building, "building"),
            (ImageState::Failed, "failed"),
        ] {
            assert_eq!(serde_json::to_value(state).unwrap(), word);
        }
    }

    #[test]
    fn an_image_s_debug_holds_no_sentence() {
        let image = ImageStatus {
            name: "smithagents-agent:1".into(),
            state: ImageState::Failed,
            sentence: Some("The image build failed: sa-debug-marker".into()),
        };
        let shown = format!("{image:?}");
        assert!(
            shown.contains("Failed") && shown.contains("Some(..)"),
            "{shown}"
        );
        assert!(!shown.contains("sa-debug-marker"), "{shown}");
    }

    #[test]
    fn an_image_s_debug_says_whether_one_is_named_and_never_the_name() {
        // A person's image can name a private registry.
        let named = ImageStatus {
            name: "registry.invalid/octo/agent:2".into(),
            state: ImageState::Present,
            sentence: None,
        };
        let shown = format!("{named:?}");
        assert!(shown.contains("name: Some(..)"), "{shown}");
        assert!(shown.contains("Present"), "{shown}");
        assert!(!shown.contains("registry.invalid"), "{shown}");
        let unnamed = ImageStatus {
            name: String::new(),
            ..named
        };
        assert!(format!("{unnamed:?}").contains("name: None"));
    }
}
