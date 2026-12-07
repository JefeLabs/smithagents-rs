//! A plugin's actions and their runs, as the daemon serves them: what a
//! plugin's status and the catalog say it can do ([`ActionInfo`]), one
//! carrying-out of an action ([`ActionRun`]) with its plan, its approval
//! and how it ended, and the bodies and query of the run routes.
//!
//! These types neither bound nor clean the text they carry. The daemon
//! does that, by the one rule of [`crate::text`], before it puts a
//! plugin's, a service's or a record's text in a run: each member says
//! what it holds.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::ids::{ActionBatchId, ActionRunId};
use crate::plugin::EnumValueInfo;

/// The most bytes a command's arguments may hold together, as the daemon
/// runs them (each whole, not as shown), measured by
/// [`command_line_bytes`]: 256 KiB, well under what a system lets one
/// program be given.
pub const MAX_COMMAND_LINE_BYTES: usize = 256 * 1024;

/// The most bytes of the working folder a command runs in, as the daemon
/// stores it: 4 KiB. Linux's `PATH_MAX` is 4096 bytes counting the NUL
/// that ends a path, so the longest path it takes is 4095 bytes; the bound
/// is on the stored text, which holds no NUL.
pub const MAX_COMMAND_CWD_BYTES: usize = 4096;

/// A target's title, a plan's summary and each detail, and a header's
/// value, each shown as one line of at most this many characters: the one
/// bound both what shows a run and what stores one read.
pub const MAX_LINE_CHARS: usize = 200;

/// The most bytes of a record's id, as the store holds one and as a run's
/// target names it.
pub const MAX_TARGET_ID_BYTES: usize = 4096;

/// The most bytes of the header name a request's credential fills
/// ([`Credential::header`]). A plan names it, so it is bounded when the
/// plan is shown and when the run is stored; the host's own parser takes
/// names of up to 64 KiB.
pub const MAX_CREDENTIAL_HEADER_BYTES: usize = 256;

/// The most bytes of a run's error and of an outcome's message, each one
/// line: the bound the daemon cuts a message to, and the store keeps.
pub const MAX_MESSAGE_BYTES: usize = 1024;

/// The most arguments of a command line, as an action declares them (each
/// word, and each member of a group): the contract's own bound.
pub const MAX_COMMAND_ARGS: usize = smithagents_plugin_protocol::MAX_COMMAND_ARGS;

/// Each argument of a command line is shown as one line of at most this
/// many characters: the most an argument written in a manifest holds.
pub const MAX_SHOWN_ARG_CHARS: usize = smithagents_plugin_protocol::MAX_COMMAND_ARG_CHARS;

/// A command's directory is shown as one line of at most this many
/// characters: the most a directory written in a manifest holds.
pub const MAX_SHOWN_CWD_CHARS: usize = smithagents_plugin_protocol::MAX_COMMAND_CWD_CHARS;

/// A request's body is shown as the text of its first 8 KiB. Each byte
/// reads as at most one character (a byte that is not UTF-8 as U+FFFD), so
/// what is shown holds at most this many characters too.
pub const MAX_SHOWN_BODY_BYTES: usize = 8 * 1024;

/// The most steps of a run's history: its first step and its last 63.
pub const MAX_HISTORY: usize = 64;

/// The most bytes of a run's inputs together, as compact JSON: the
/// contract's own bound.
pub const MAX_INPUTS_BYTES: usize = smithagents_plugin_protocol::MAX_INPUTS_BYTES;

/// The size of a command line in bytes, as [`MAX_COMMAND_LINE_BYTES`]
/// bounds it: the bytes of every argument summed, each whole. No separator
/// between them is counted, and the program is not counted.
pub fn command_line_bytes(args: &[String]) -> usize {
    args.iter().map(String::len).sum()
}

/// An action a plugin declares, as its status and the catalog show it, in
/// the manifest's order.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ActionInfo {
    /// Unique in the plugin; its address is `<plugin id>:<id>`.
    pub id: String,
    pub label: String,
    /// `remote` (each run waits for an approval) or `local` (pressing it is
    /// the decision).
    pub effect: String,
    /// The records it applies to; none for the plugin's own action.
    pub applies_to: Option<AppliesToInfo>,
    /// What a person gives it, in the order a form shows them.
    pub inputs: Vec<InputInfo>,
}

/// The records an action applies to.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct AppliesToInfo {
    /// Resource kinds of the plugin, 1 to 16.
    pub resources: Vec<String>,
    /// `row` (one record), `selection` (1 to 50 records, a run each) or
    /// `resource` (the resource as a whole, no record).
    pub scope: String,
}

/// Something a person gives an action. An `options_from` input takes the
/// id of a stored record of that resource; a client shows the record's
/// title.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct InputInfo {
    pub key: String,
    pub label: String,
    /// A field's type, any but `ref`.
    #[serde(rename = "type")]
    pub ty: String,
    /// A `text` that may hold line breaks.
    pub multiline: bool,
    /// A run is refused without a value.
    pub required: bool,
    /// An `enum` input's values, as a field's are shown.
    pub values: Vec<EnumValueInfo>,
    /// The resource whose records are the choices of a `text` input.
    pub options_from: Option<String>,
}

/// Where a run stands. On the wire in snake case (`proposed`, ...).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum RunState {
    /// Planned and shown; awaiting a decision, or approved and waiting for
    /// one of its plugin's places to run.
    Proposed,
    /// Being carried out.
    Running,
    Done,
    /// The plugin refused it, in its plan or on reading the answer. A
    /// service's refusal is `failed` unless the plugin's completion refuses
    /// it.
    Refused,
    Failed,
    /// The plan changed since it was approved (awaiting a decision on the
    /// new plan, nothing sent), or the plugin reported a conflict after
    /// something was sent (final).
    Conflict,
    Cancelled,
}

impl RunState {
    /// The state as the wire writes it.
    pub fn name(self) -> &'static str {
        match self {
            RunState::Proposed => "proposed",
            RunState::Running => "running",
            RunState::Done => "done",
            RunState::Refused => "refused",
            RunState::Failed => "failed",
            RunState::Conflict => "conflict",
            RunState::Cancelled => "cancelled",
        }
    }

    /// The state the wire's `s` names, exactly as [`Self::name`] writes it.
    pub fn parse(s: &str) -> Option<RunState> {
        Some(match s {
            "proposed" => RunState::Proposed,
            "running" => RunState::Running,
            "done" => RunState::Done,
            "refused" => RunState::Refused,
            "failed" => RunState::Failed,
            "conflict" => RunState::Conflict,
            "cancelled" => RunState::Cancelled,
            _ => return None,
        })
    }
}

/// Who proposed or approved a run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum Actor {
    /// The owner, through a client.
    User,
}

/// One step of a run's history.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum StepKind {
    Proposed,
    Approved,
    Running,
    Done,
    Refused,
    Failed,
    Conflict,
    Cancelled,
}

/// A step of a run's history and when it was taken.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct RunStep {
    pub kind: StepKind,
    #[cfg_attr(
        feature = "schema",
        schemars(schema_with = "crate::schema_helpers::date_time")
    )]
    pub at: DateTime<Utc>,
}

/// The record a run is on.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct RunTarget {
    /// Exactly as the store holds it, so a client can match it.
    pub id: String,
    /// One line of at most 200 characters.
    pub title: String,
}

/// What a run will do, as a person approving it is shown. On the wire:
/// `{"kind": "requests", ...}` or `{"kind": "command", ...}`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum RunPlan {
    /// The requests the daemon sends, in order, once the plan is approved.
    Requests {
        /// One line of at most 200 characters.
        summary: String,
        /// Each one line of at most 200 characters.
        details: Vec<String>,
        requests: Vec<PlannedRequest>,
    },
    /// The command line the daemon runs, without a shell.
    Command {
        /// The command's name, never a path.
        program: String,
        /// Each one line of at most 512 characters.
        args: Vec<String>,
        /// One line of at most 1024 characters.
        cwd: String,
        /// Showing changed an argument or the directory.
        hidden_characters: bool,
    },
}

/// One request of a plan, as it is shown.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct PlannedRequest {
    pub method: String,
    /// With `:<port>` when the port is not the scheme's default.
    pub host: String,
    /// With `?<query>` when it has one, as the URL holds it.
    pub path: String,
    /// In the plan's order: the name as sent, the value as
    /// `line(value, 200)`.
    pub headers: Vec<(String, String)>,
    pub credential: Option<Credential>,
    pub body: Option<RequestBody>,
    /// What is shown is not all of what is sent, or may hide something: a
    /// header's value (what is shown of it is not what is sent: a hidden
    /// character, white space collapsed or trimmed, or a cut); the body,
    /// which holds bytes that are not UTF-8, or a hidden character other
    /// than a line feed, a tab or a `\r\n`, anywhere in it, past its first
    /// 8 KiB too; or the plan's summary or a detail, which holds a hidden
    /// character, a line break included (then every request of the plan
    /// says so). A body of several lines does not set it, nor does a body
    /// cut at 8 KiB and nothing else: its `size` is over 8192 exactly when
    /// it was cut.
    pub hidden_characters: bool,
}

/// The credential a request names: the header the host fills and the key
/// of each secret, never a value.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Credential {
    /// At most [`MAX_CREDENTIAL_HEADER_BYTES`].
    pub header: String,
    pub secrets: Vec<String>,
}

/// The body's first 8 KiB, line breaks kept, and its whole size in bytes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct RequestBody {
    pub text: String,
    pub size: u64,
}

/// How a run that ended `done` went.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct RunOutcome {
    /// One line of at most 1 KiB.
    pub message: Option<String>,
    /// A page that shows what the run did: at most 4 KiB.
    pub url: Option<String>,
}

/// One carrying-out of an action, on one record, on a resource, or of the
/// plugin's own.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ActionRun {
    pub id: ActionRunId,
    /// The batch its start made: one run per record named.
    pub batch_id: ActionBatchId,
    pub plugin_id: String,
    /// The action's id.
    pub action: String,
    /// The action's label.
    pub label: String,
    /// The action's effect: `remote` or `local`.
    pub effect: String,
    /// The resource its record belongs to; none for the plugin's own action.
    pub resource: Option<String>,
    /// Its record; none for an action on a resource or the plugin's own.
    pub target: Option<RunTarget>,
    pub state: RunState,
    /// Proposed and not yet approved, or a conflict holding a new plan with
    /// nothing sent.
    pub awaits_decision: bool,
    /// None when no plan was made, as for a first plan that failed.
    pub plan: Option<RunPlan>,
    /// SHA-256, in lower-case hex, over the plan as shown and the plan as
    /// it will be sent; an approval names it.
    pub plan_digest: Option<String>,
    pub proposed_by: Actor,
    #[cfg_attr(
        feature = "schema",
        schemars(schema_with = "crate::schema_helpers::date_time")
    )]
    pub proposed_at: DateTime<Utc>,
    pub approved_by: Option<Actor>,
    #[cfg_attr(
        feature = "schema",
        schemars(schema_with = "crate::schema_helpers::opt_date_time")
    )]
    pub approved_at: Option<DateTime<Utc>>,
    /// Requests handed to the service, answered or not.
    pub requests_sent: u32,
    pub outcome: Option<RunOutcome>,
    /// Why it was refused, failed, met a conflict or was cancelled: one
    /// line of at most 1 KiB.
    pub error: Option<String>,
    pub history: Vec<RunStep>,
    #[cfg_attr(
        feature = "schema",
        schemars(schema_with = "crate::schema_helpers::date_time")
    )]
    pub updated_at: DateTime<Utc>,
    /// Only in `GET /v1/action-runs/{id}`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inputs: Option<serde_json::Value>,
}

impl ActionRun {
    /// The one definition of an open run: proposed, running, or a
    /// conflict that awaits a decision.
    pub fn is_open(&self) -> bool {
        match self.state {
            RunState::Proposed | RunState::Running => true,
            RunState::Conflict => self.awaits_decision,
            RunState::Done | RunState::Refused | RunState::Failed | RunState::Cancelled => false,
        }
    }

    /// Open and not running.
    pub fn cancellable(&self) -> bool {
        self.is_open() && self.state != RunState::Running
    }

    /// Awaiting a decision: a proposed run not yet approved, or a conflict
    /// that holds a new plan with nothing sent. The one place the rule
    /// "what may be approved" is written.
    pub fn approvable(&self) -> bool {
        self.awaits_decision && matches!(self.state, RunState::Proposed | RunState::Conflict)
    }
}

/// The body of `POST /v1/plugins/{id}/actions/{action}/runs`. It is read
/// exactly: a member it does not know is refused, never passed over, since
/// a mistyped `inputs` or `targets` would otherwise start runs with what
/// was not meant (for a local action on no record, run its command at once
/// without the inputs given).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct StartRunsRequest {
    /// The resource the targets belong to; it may be left out when the
    /// action applies to one.
    #[serde(default)]
    pub resource: Option<String>,
    /// The ids of the records, a run each; none for an action that applies
    /// to no record.
    #[serde(default)]
    pub targets: Vec<String>,
    /// The action's inputs by key.
    #[serde(default = "empty_object")]
    pub inputs: serde_json::Value,
}

fn empty_object() -> serde_json::Value {
    serde_json::Value::Object(serde_json::Map::new())
}

/// The runs one start made, one per record named.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ActionBatch {
    pub id: ActionBatchId,
    pub runs: Vec<ActionRun>,
}

/// The body of `POST /v1/action-runs/{id}/approve`; a missing digest is
/// `plan_changed`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ApproveRun {
    #[serde(default)]
    pub plan_digest: Option<String>,
}

/// The body of `POST /v1/action-batches/{id}/approve`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ApproveBatch {
    pub runs: Vec<RunApproval>,
}

/// A run of a batch to approve, and the digest of the plan that was shown.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct RunApproval {
    pub id: ActionRunId,
    pub plan_digest: String,
}

/// A listing's query; `limit` is clamped to 1 to 200, 50 when absent.
/// `approved: Some(false)` is the runs that await a decision; `Some(true)`
/// those with an approval recorded. `before` is a run's id: the runs listed
/// after it (proposed earlier, or at the same time with a smaller id).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct RunFilter {
    pub state: Option<RunState>,
    pub plugin: Option<String>,
    pub action: Option<String>,
    /// The resource a `target` belongs to: a record is named by its
    /// plugin, its resource and its id together.
    pub resource: Option<String>,
    /// A record's id.
    pub target: Option<String>,
    pub batch: Option<ActionBatchId>,
    pub approved: Option<bool>,
    pub before: Option<ActionRunId>,
    pub limit: Option<u32>,
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    const RUN_ID: &str = "3c9e1f27-6a4d-4b58-8e02-7d1f5a9c3b64";
    const BATCH_ID: &str = "8f2a6d13-9b7e-4c05-a1d8-2e6c0f4b7a95";

    fn time(s: &str) -> DateTime<Utc> {
        s.parse().unwrap()
    }

    /// A remote run of `note` on one record, proposed and awaiting a
    /// decision: its plan is one `POST` with a header, a bearer credential
    /// and a short body.
    fn proposed_run() -> ActionRun {
        let at = time("2026-11-30T09:00:00Z");
        ActionRun {
            id: RUN_ID.parse().unwrap(),
            batch_id: BATCH_ID.parse().unwrap(),
            plugin_id: "fixture".into(),
            action: "note".into(),
            label: "Note".into(),
            effect: "remote".into(),
            resource: Some("items".into()),
            target: Some(RunTarget {
                id: "item-1".into(),
                title: "Item item-1".into(),
            }),
            state: RunState::Proposed,
            awaits_decision: true,
            plan: Some(RunPlan::Requests {
                summary: "Add a note to Item item-1".into(),
                details: vec!["5 bytes".into()],
                requests: vec![PlannedRequest {
                    method: "POST".into(),
                    host: "fixture.invalid".into(),
                    path: "/note".into(),
                    headers: vec![("Content-Type".into(), "text/plain".into())],
                    credential: Some(Credential {
                        header: "Authorization".into(),
                        secrets: vec!["token".into()],
                    }),
                    body: Some(RequestBody {
                        text: "hello".into(),
                        size: 5,
                    }),
                    hidden_characters: false,
                }],
            }),
            plan_digest: Some("5e".repeat(32)),
            proposed_by: Actor::User,
            proposed_at: at,
            approved_by: None,
            approved_at: None,
            requests_sent: 0,
            outcome: None,
            error: None,
            history: vec![RunStep {
                kind: StepKind::Proposed,
                at,
            }],
            updated_at: at,
            inputs: None,
        }
    }

    /// [`proposed_run`] in `state`, awaiting a decision or not.
    fn run_in(state: RunState, awaits_decision: bool) -> ActionRun {
        ActionRun {
            state,
            awaits_decision,
            ..proposed_run()
        }
    }

    const EVERY_STATE: [RunState; 7] = [
        RunState::Proposed,
        RunState::Running,
        RunState::Done,
        RunState::Refused,
        RunState::Failed,
        RunState::Conflict,
        RunState::Cancelled,
    ];

    #[test]
    fn a_run_on_the_wire() {
        let run = proposed_run();
        let v = serde_json::to_value(&run).unwrap();
        assert_eq!(
            (v["state"].as_str(), v["awaits_decision"].as_bool()),
            (Some("proposed"), Some(true))
        );
        assert_eq!(v["plan"]["kind"], "requests");
        assert_eq!(
            v["plan"]["requests"][0]["body"],
            json!({"text": "hello", "size": 5})
        );
        assert_eq!(
            v["plan"]["requests"][0]["credential"],
            json!({"header": "Authorization", "secrets": ["token"]})
        );
        assert_eq!(
            v["plan"]["requests"][0]["headers"],
            json!([["Content-Type", "text/plain"]])
        );
        assert_eq!(v["plan_digest"].as_str().unwrap().len(), 64);
        assert_eq!(v["proposed_by"], "user");
        assert_eq!(
            v["history"],
            json!([{"kind": "proposed", "at": "2026-11-30T09:00:00Z"}])
        );
        assert!(
            v.get("inputs").is_none(),
            "inputs only when a run is read alone"
        );
        assert_eq!(serde_json::from_value::<ActionRun>(v).unwrap(), run);

        // A command's plan, and a run read alone with its inputs, each read
        // back equal.
        let command = ActionRun {
            effect: "local".into(),
            awaits_decision: false,
            plan: Some(RunPlan::Command {
                program: "work".into(),
                args: vec!["finish".into(), "--json".into()],
                cwd: "/path/to/project".into(),
                hidden_characters: false,
            }),
            plan_digest: Some("a7".repeat(32)),
            approved_by: Some(Actor::User),
            approved_at: Some(time("2026-11-30T09:00:00Z")),
            ..proposed_run()
        };
        let v = serde_json::to_value(&command).unwrap();
        assert_eq!(
            v["plan"],
            json!({"kind": "command", "program": "work", "args": ["finish", "--json"],
                   "cwd": "/path/to/project", "hidden_characters": false})
        );
        assert_eq!(serde_json::from_value::<ActionRun>(v).unwrap(), command);
        let alone = ActionRun {
            inputs: Some(json!({"text": "hello"})),
            ..proposed_run()
        };
        let v = serde_json::to_value(&alone).unwrap();
        assert_eq!(v["inputs"], json!({"text": "hello"}));
        assert_eq!(serde_json::from_value::<ActionRun>(v).unwrap(), alone);

        // A state's name is its name on the wire, and only that reads back.
        for state in EVERY_STATE {
            assert_eq!(serde_json::to_value(state).unwrap(), state.name());
            assert_eq!(RunState::parse(state.name()), Some(state));
        }
        assert_eq!(RunState::parse("conflict"), Some(RunState::Conflict));
        assert_eq!(RunState::parse("Conflict"), None);
        assert_eq!(RunState::parse(""), None);
    }

    #[test]
    fn open_is_proposed_running_or_a_conflict_that_awaits_a_decision() {
        for (state, awaits, open, cancellable, approvable) in [
            (RunState::Proposed, true, true, true, true),
            (RunState::Proposed, false, true, true, false),
            (RunState::Running, false, true, false, false),
            (RunState::Conflict, true, true, true, true),
            (RunState::Conflict, false, false, false, false),
            (RunState::Done, false, false, false, false),
            (RunState::Refused, false, false, false, false),
            (RunState::Failed, false, false, false, false),
            (RunState::Cancelled, false, false, false, false),
            // Members that contradict each other, which no run should hold:
            // `is_open` answers these by the state alone, and `approvable`
            // names the two states that may await a decision.
            (RunState::Running, true, true, false, false),
            (RunState::Done, true, false, false, false),
        ] {
            let run = run_in(state, awaits);
            assert_eq!(
                (run.is_open(), run.cancellable(), run.approvable()),
                (open, cancellable, approvable),
                "{state:?} {awaits}"
            );
        }
    }

    #[test]
    fn a_command_line_is_its_arguments_bytes_summed() {
        // 64 arguments of 4 KiB, each of two-byte characters: the limit
        // exactly, with no separator and no program counted.
        let at_limit = vec!["é".repeat(MAX_COMMAND_LINE_BYTES / 64 / 2); 64];
        assert_eq!(command_line_bytes(&at_limit), MAX_COMMAND_LINE_BYTES);
        let mut over = at_limit.clone();
        over[63].push('a');
        assert_eq!(command_line_bytes(&over), MAX_COMMAND_LINE_BYTES + 1);
        assert_eq!(command_line_bytes(&[]), 0);
        assert_eq!(command_line_bytes(&["".into(), "ab".into()]), 2);
    }

    #[test]
    fn a_start_request_needs_no_more_than_its_targets() {
        let req: StartRunsRequest = serde_json::from_value(json!({"targets": ["a"]})).unwrap();
        assert_eq!((req.resource, req.inputs), (None, json!({})));
        assert_eq!(req.targets, ["a"]);
        // An action that applies to no record is started with nothing.
        let req: StartRunsRequest = serde_json::from_value(json!({})).unwrap();
        assert!(req.targets.is_empty());
        // A member it does not have is refused, a mistyped one among them.
        for body in [
            json!({"targets": ["a"], "input": {"text": "x"}}),
            json!({"target": ["a"]}),
            json!({"targets": ["a"], "inputs": {}, "dry_run": true}),
        ] {
            assert!(
                serde_json::from_value::<StartRunsRequest>(body.clone()).is_err(),
                "{body}"
            );
        }

        let approve: ApproveRun = serde_json::from_value(json!({})).unwrap();
        assert_eq!(approve.plan_digest, None);
        let digest = "5e".repeat(32);
        let batch: ApproveBatch = serde_json::from_value(json!({
            "runs": [{"id": RUN_ID, "plan_digest": digest}]
        }))
        .unwrap();
        assert_eq!(
            batch.runs,
            [RunApproval {
                id: RUN_ID.parse().unwrap(),
                plan_digest: digest,
            }]
        );
        assert_eq!(
            RunFilter::default(),
            RunFilter {
                state: None,
                plugin: None,
                action: None,
                resource: None,
                target: None,
                batch: None,
                approved: None,
                before: None,
                limit: None,
            }
        );
    }
}
