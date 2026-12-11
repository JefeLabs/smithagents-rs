//! Events broadcast by the daemon.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::action::ActionRun;
use crate::agent::{Agent, ChatMessage};
use crate::ids::AgentId;
use crate::intent::Intent;
use crate::limits::LimitsStatus;
use crate::monitor::{Alert, Monitor};
use crate::plugin::PluginStatus;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Event {
    pub seq: u64,
    #[cfg_attr(
        feature = "schema",
        schemars(schema_with = "crate::schema_helpers::date_time")
    )]
    pub at: DateTime<Utc>,
    pub kind: EventKind,
}

/// What happened. On the wire: `{"type": "<snake_case kind>", "data": {...}}`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(tag = "type", content = "data", rename_all = "snake_case")]
pub enum EventKind {
    AgentCreated(Agent),
    AgentUpdated(Agent),
    AgentClosed {
        agent_id: AgentId,
    },
    MessageAppended(ChatMessage),
    TurnDelta {
        agent_id: AgentId,
        text: String,
    },
    IntentCreated(Intent),
    IntentUpdated(Intent),
    /// A plugin's state, counts or sync changed. Its status leaves out what
    /// the plugin declares ([`PluginStatus::for_event`]): each resource's
    /// `fields` and `shape`, and the plugin's `tools`, `views`,
    /// `not_honoured` (the notes), `provides`, `git_hosts` and `actions`.
    /// Read those from the status route, where they do not change while the
    /// daemon runs except each resource's `fields` at a change of this
    /// daemon's vocabulary overrides (read the route again after one), and
    /// merge the event in with [`PluginStatus::apply_event`].
    PluginUpdated(PluginStatus),
    ResourceSynced {
        plugin_id: String,
        resource: String,
        upserted: u32,
        deleted: u32,
        #[cfg_attr(
            feature = "schema",
            schemars(schema_with = "crate::schema_helpers::date_time")
        )]
        at: DateTime<Utc>,
    },
    /// What the daemon knows of the machine, the usage and the plan, and what
    /// holds the queue (the body of `GET /v1/limits`). Published when the
    /// holds, the plan's readings shown, the usage or the limits change, and
    /// when an intent starts; never for the machine's numbers moving alone,
    /// so a client that shows those reads `GET /v1/limits`.
    LimitsUpdated(LimitsStatus),
    /// Something about the secrets service changed: its file was written or
    /// read again after a change, or a secret's state or sentence changed.
    /// It carries nothing; a client reads `GET /v1/secrets`.
    SecretsUpdated {},
    /// A run of a plugin's action was proposed, or changed: its state, its
    /// plan, its approval or how it ended. It carries the run without its
    /// inputs, which only `GET /v1/action-runs/{id}` gives.
    ActionRunUpdated(ActionRun),
    /// Some program's status or git's changed: a client reads `GET /v1/programs`.
    ProgramsUpdated {},
    /// An alert opened, or its level rose, and it is not muted at that
    /// moment. A client that notifies from it notifies nobody for a muted one.
    AlertRaised(Alert),
    /// An alert's condition stopped holding, and it is not muted at that
    /// moment.
    AlertRecovered(Alert),
    /// A monitor, or one of its alerts, changed in a way a client that does
    /// not notify may want to show: a mute, a level falling, a state, its
    /// notes, an alert opened or recovered in silence.
    MonitorUpdated(Monitor),
    /// The sign-ins overview changed: a state, a check starting or ending, a
    /// sentence, a time or the settings. It carries nothing; a client reads
    /// `GET /v1/sign-ins`.
    SignInsUpdated {},
}

impl EventKind {
    /// The `type` of every kind this version knows. A client meeting another
    /// one (sent by a newer daemon) can skip that event. Tests check that it
    /// matches [`EventKind::type_name`] of every kind.
    pub const TYPES: [&'static str; 17] = [
        "agent_created",
        "agent_updated",
        "agent_closed",
        "message_appended",
        "turn_delta",
        "intent_created",
        "intent_updated",
        "plugin_updated",
        "resource_synced",
        "limits_updated",
        "secrets_updated",
        "action_run_updated",
        "programs_updated",
        "alert_raised",
        "alert_recovered",
        "monitor_updated",
        "sign_ins_updated",
    ];

    /// The `type` this kind is sent with.
    pub fn type_name(&self) -> &'static str {
        match self {
            EventKind::AgentCreated(_) => "agent_created",
            EventKind::AgentUpdated(_) => "agent_updated",
            EventKind::AgentClosed { .. } => "agent_closed",
            EventKind::MessageAppended(_) => "message_appended",
            EventKind::TurnDelta { .. } => "turn_delta",
            EventKind::IntentCreated(_) => "intent_created",
            EventKind::IntentUpdated(_) => "intent_updated",
            EventKind::PluginUpdated(_) => "plugin_updated",
            EventKind::ResourceSynced { .. } => "resource_synced",
            EventKind::LimitsUpdated(_) => "limits_updated",
            EventKind::SecretsUpdated {} => "secrets_updated",
            EventKind::ActionRunUpdated(_) => "action_run_updated",
            EventKind::ProgramsUpdated {} => "programs_updated",
            EventKind::AlertRaised(_) => "alert_raised",
            EventKind::AlertRecovered(_) => "alert_recovered",
            EventKind::MonitorUpdated(_) => "monitor_updated",
            EventKind::SignInsUpdated {} => "sign_ins_updated",
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use serde_json::Value;

    use super::*;
    use crate::action::{
        Actor, Credential, PlannedRequest, RequestBody, RunOutcome, RunPlan, RunState, RunStep,
        RunTarget, StepKind,
    };
    use crate::agent::{AgentProgram, AgentState, Isolation, Role};
    use crate::ids::{MessageId, RepoId};
    use crate::intent::{Content, IntentKind, IntentState, Phase, Seed, SeedSource};
    use crate::limits::{
        DiskStatus, Hold, MachineStatus, MemoryReading, PeriodUsage, PlanStatus, PlanWindow,
        UsageStatus,
    };
    use crate::monitor::{
        Alert, AlertLevel, AlertRecord, AlertState, Compare, Monitor, MonitorKind, MonitorOrigin,
        MonitorState, MonitorTarget,
    };
    use crate::palette::AgentColor;
    use crate::plugin::{PluginState, ResourceStatus, SettingField};

    const AGENT_ID: &str = "6f1d3a52-8c4e-4b7a-9e21-0d5c7f3b9a10";
    const REPO_ID: &str = "2b7e9c41-5d3a-4f68-8a1c-7e4b0d9f2c35";
    const MESSAGE_ID: &str = "9c3f5a17-2e8d-4b61-a4f0-3d7e1b6c8a92";

    fn time(s: &str) -> DateTime<Utc> {
        s.parse().unwrap()
    }

    fn agent() -> Agent {
        Agent {
            id: AGENT_ID.parse().unwrap(),
            name: "Mercury".into(),
            color: AgentColor {
                l: 0.5,
                c: 0.25,
                h: 180.0,
            },
            repo_id: REPO_ID.parse::<RepoId>().unwrap(),
            worktree_path: "/tmp/wt/agent-mercury".into(),
            branch: Some("agent/mercury-6f1d3a52".into()),
            harness_session_id: Some("s1".into()),
            state: AgentState::Working,
            created_at: time("2026-11-24T09:00:00Z"),
            closed_at: None,
            intent_id: None,
            program: AgentProgram::ClaudeCode,
            isolation: Isolation::Worktree,
            delivery: None,
            sandbox: None,
        }
    }

    const AGENT_JSON: &str = r#"{"id":"6f1d3a52-8c4e-4b7a-9e21-0d5c7f3b9a10","name":"Mercury","color":{"l":0.5,"c":0.25,"h":180.0},"repo_id":"2b7e9c41-5d3a-4f68-8a1c-7e4b0d9f2c35","worktree_path":"/tmp/wt/agent-mercury","branch":"agent/mercury-6f1d3a52","harness_session_id":"s1","state":"working","created_at":"2026-11-24T09:00:00Z","closed_at":null,"intent_id":null,"program":"claude_code","isolation":"worktree","delivery":null,"sandbox":null}"#;

    const INTENT_ID: &str = "4a8d2f60-1b3c-4e57-b9d4-6c0e8a2f7d13";

    fn intent() -> Intent {
        Intent {
            id: INTENT_ID.parse().unwrap(),
            repo_id: REPO_ID.parse().unwrap(),
            slug: "t".into(),
            state: IntentState::Draft,
            phase: Phase::Questions,
            seed: Seed {
                source: SeedSource::Text,
                text: "s".into(),
                kind: None,
            },
            content: Content {
                title: "T".into(),
                kind: IntentKind::Task,
                current_behavior: String::new(),
                questions: vec![],
                preconditions: vec![],
                criteria: vec![],
                stories: vec![],
                depends_on: vec![],
            },
            agent_id: None,
            created_at: time("2026-11-24T09:00:00Z"),
            updated_at: time("2026-11-24T09:00:00Z"),
            queued_at: None,
            sent_at: None,
            resolved_at: None,
            last_start_error: None,
            base_branch: None,
            origin: None,
            program: None,
        }
    }

    const INTENT_JSON: &str = r#"{"id":"4a8d2f60-1b3c-4e57-b9d4-6c0e8a2f7d13","repo_id":"2b7e9c41-5d3a-4f68-8a1c-7e4b0d9f2c35","slug":"t","state":"draft","phase":{"kind":"questions"},"seed":{"source":"text","text":"s"},"content":{"title":"T","kind":"task","current_behavior":"","questions":[],"preconditions":[],"criteria":[],"stories":[],"depends_on":[]},"agent_id":null,"created_at":"2026-11-24T09:00:00Z","updated_at":"2026-11-24T09:00:00Z","queued_at":null,"sent_at":null,"resolved_at":null,"last_start_error":null,"program":null}"#;

    fn plugin_status() -> PluginStatus {
        PluginStatus {
            id: "github".into(),
            name: "GitHub".into(),
            version: "1.0.0".into(),
            host: "wasm".into(),
            builtin: true,
            enabled: true,
            state: PluginState::NeedsAuth {
                missing: vec!["token".into()],
                message: "add a token".into(),
            },
            hosts: vec!["api.github.com".into()],
            secrets: vec!["token".into()],
            settings: vec![SettingField {
                key: "org".into(),
                label: "Org".into(),
                kind: "string".into(),
                required: false,
            }],
            resources: vec![ResourceStatus {
                kind: "issues".into(),
                label: "Issues".into(),
                item_count: 4,
                last_run_at: Some(time("2026-11-26T08:00:00Z")),
                last_ok_at: None,
                next_due_at: None,
                last_error: None,
                syncing: false,
                shape: None,
                fields: vec![],
            }],
            icon: None,
            tools: vec![],
            views: vec![],
            not_honoured: vec![],
            provides: vec![],
            git_hosts: Vec::new(),
            actions: vec![],
        }
    }

    fn limits_status() -> LimitsStatus {
        LimitsStatus {
            at: time("2026-11-28T15:04:05Z"),
            machine: MachineStatus {
                cpu_percent: Some(42.5),
                memory: Some(MemoryReading {
                    available_bytes: 6_549_825_126,
                    total_bytes: 17_179_869_184,
                }),
                disks: vec![DiskStatus {
                    repo_id: None,
                    available_bytes: Some(128_849_018_880),
                    total_bytes: Some(494_384_795_648),
                }],
            },
            usage: UsageStatus {
                day: PeriodUsage {
                    from: time("2026-11-28T05:00:00Z"),
                    to: time("2026-11-29T05:00:00Z"),
                    counted_tokens: 15,
                    input_tokens: 2,
                    output_tokens: 13,
                    cache_creation_tokens: 0,
                    cache_read_tokens: 7,
                    cost_usd: Some(0.5),
                    runs: 1,
                },
                week: PeriodUsage {
                    from: time("2026-11-23T05:00:00Z"),
                    to: time("2026-11-30T05:00:00Z"),
                    counted_tokens: 15,
                    input_tokens: 2,
                    output_tokens: 13,
                    cache_creation_tokens: 0,
                    cache_read_tokens: 7,
                    cost_usd: None,
                    runs: 1,
                },
            },
            plan: vec![PlanWindow {
                program: AgentProgram::ClaudeCode,
                window: "five_hour".into(),
                status: PlanStatus::Rejected,
                utilization: None,
                resets_at: Some(time("2026-11-28T17:40:00Z")),
                seen_at: time("2026-11-28T14:52:00Z"),
            }],
            holds: vec![Hold::Spacing {
                until: time("2026-11-28T15:05:00Z"),
            }],
        }
    }

    const LIMITS_JSON: &str = r#"{"at":"2026-11-28T15:04:05Z","machine":{"cpu_percent":42.5,"memory":{"available_bytes":6549825126,"total_bytes":17179869184},"disks":[{"repo_id":null,"available_bytes":128849018880,"total_bytes":494384795648}]},"usage":{"day":{"from":"2026-11-28T05:00:00Z","to":"2026-11-29T05:00:00Z","counted_tokens":15,"input_tokens":2,"output_tokens":13,"cache_creation_tokens":0,"cache_read_tokens":7,"cost_usd":0.5,"runs":1},"week":{"from":"2026-11-23T05:00:00Z","to":"2026-11-30T05:00:00Z","counted_tokens":15,"input_tokens":2,"output_tokens":13,"cache_creation_tokens":0,"cache_read_tokens":7,"cost_usd":null,"runs":1}},"plan":[{"program":"claude_code","window":"five_hour","status":"rejected","utilization":null,"resets_at":"2026-11-28T17:40:00Z","seen_at":"2026-11-28T14:52:00Z"}],"holds":[{"kind":"spacing","until":"2026-11-28T15:05:00Z"}]}"#;

    const PLUGIN_JSON: &str = r#"{"id":"github","name":"GitHub","version":"1.0.0","host":"wasm","builtin":true,"enabled":true,"state":{"kind":"needs_auth","missing":["token"],"message":"add a token"},"hosts":["api.github.com"],"secrets":["token"],"settings":[{"key":"org","label":"Org","kind":"string","required":false}],"resources":[{"kind":"issues","label":"Issues","item_count":4,"last_run_at":"2026-11-26T08:00:00Z","last_ok_at":null,"next_due_at":null,"last_error":null,"syncing":false,"shape":null,"fields":[]}],"icon":null,"tools":[],"views":[],"not_honoured":[],"provides":[],"git_hosts":[],"actions":[]}"#;

    const RUN_ID: &str = "3c9e1f27-6a4d-4b58-8e02-7d1f5a9c3b64";
    const BATCH_ID: &str = "8f2a6d13-9b7e-4c05-a1d8-2e6c0f4b7a95";
    const DIGEST: &str = "5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e";

    /// A run of `note` that sent its one request and is done, as an event
    /// carries it: without its inputs.
    fn action_run() -> ActionRun {
        let step = |kind, at: &str| RunStep { kind, at: time(at) };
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
            state: RunState::Done,
            awaits_decision: false,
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
            plan_digest: Some(DIGEST.into()),
            proposed_by: Actor::User,
            proposed_at: time("2026-11-30T09:00:00Z"),
            approved_by: Some(Actor::User),
            approved_at: Some(time("2026-11-30T09:01:00Z")),
            requests_sent: 1,
            outcome: Some(RunOutcome {
                message: Some("noted (201)".into()),
                url: Some("https://fixture.invalid/notes/1".into()),
            }),
            error: None,
            history: vec![
                step(StepKind::Proposed, "2026-11-30T09:00:00Z"),
                step(StepKind::Approved, "2026-11-30T09:01:00Z"),
                step(StepKind::Running, "2026-11-30T09:01:00Z"),
                step(StepKind::Done, "2026-11-30T09:01:02Z"),
            ],
            updated_at: time("2026-11-30T09:01:02Z"),
            inputs: None,
        }
    }

    const ACTION_RUN_JSON: &str = r#"{"id":"3c9e1f27-6a4d-4b58-8e02-7d1f5a9c3b64","batch_id":"8f2a6d13-9b7e-4c05-a1d8-2e6c0f4b7a95","plugin_id":"fixture","action":"note","label":"Note","effect":"remote","resource":"items","target":{"id":"item-1","title":"Item item-1"},"state":"done","awaits_decision":false,"plan":{"kind":"requests","summary":"Add a note to Item item-1","details":["5 bytes"],"requests":[{"method":"POST","host":"fixture.invalid","path":"/note","headers":[["Content-Type","text/plain"]],"credential":{"header":"Authorization","secrets":["token"]},"body":{"text":"hello","size":5},"hidden_characters":false}]},"plan_digest":"5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e","proposed_by":"user","proposed_at":"2026-11-30T09:00:00Z","approved_by":"user","approved_at":"2026-11-30T09:01:00Z","requests_sent":1,"outcome":{"message":"noted (201)","url":"https://fixture.invalid/notes/1"},"error":null,"history":[{"kind":"proposed","at":"2026-11-30T09:00:00Z"},{"kind":"approved","at":"2026-11-30T09:01:00Z"},{"kind":"running","at":"2026-11-30T09:01:00Z"},{"kind":"done","at":"2026-11-30T09:01:02Z"}],"updated_at":"2026-11-30T09:01:02Z"}"#;

    const ALERT_ID: &str = "7d2e4b90-3c1a-4f86-b5e7-9a0c2d4e6f18";

    fn alert() -> Alert {
        Alert {
            id: ALERT_ID.parse().unwrap(),
            monitor_id: "github:review-waiting".into(),
            level: AlertLevel::Warn,
            state: AlertState::Open,
            record: Some(AlertRecord {
                plugin_id: "github".into(),
                resource: "pulls".into(),
                id: "octo/alpha#7".into(),
                title: "Add a checkout page".into(),
            }),
            message: "Add a checkout page".into(),
            opened_at: time("2026-12-05T08:00:00Z"),
            recovered_at: None,
            muted: false,
            muted_until: None,
            notified_at: None,
        }
    }

    const ALERT_JSON: &str = r#"{"id":"7d2e4b90-3c1a-4f86-b5e7-9a0c2d4e6f18","monitor_id":"github:review-waiting","level":"warn","state":"open","record":{"plugin_id":"github","resource":"pulls","id":"octo/alpha#7","title":"Add a checkout page"},"message":"Add a checkout page","opened_at":"2026-12-05T08:00:00Z","recovered_at":null,"muted":false,"muted_until":null,"notified_at":null}"#;

    fn monitor() -> Monitor {
        Monitor {
            id: "github:review-waiting".into(),
            origin: MonitorOrigin::Plugin {
                plugin_id: "github".into(),
            },
            label: "Reviews waiting".into(),
            target: MonitorTarget::Resource {
                plugin_id: "github".into(),
                resource: "pulls".into(),
            },
            filter: serde_json::json!({"state": "open"}),
            kind: MonitorKind::Each,
            level: Some(AlertLevel::Warn),
            warn_at: None,
            alert_at: None,
            compare: Compare::AtLeast,
            hold_secs: Some(600),
            renotify_secs: None,
            message: None,
            enabled: false,
            muted: false,
            muted_until: None,
            state: MonitorState::NoData,
            state_since: None,
            stale: true,
            open_alerts: 0,
            notes: vec![],
            evaluated_at: None,
        }
    }

    const MONITOR_JSON: &str = r#"{"id":"github:review-waiting","origin":{"kind":"plugin","plugin_id":"github"},"label":"Reviews waiting","target":{"by":"resource","plugin_id":"github","resource":"pulls"},"filter":{"state":"open"},"kind":"each","level":"warn","warn_at":null,"alert_at":null,"compare":"at_least","hold_secs":600,"renotify_secs":null,"message":null,"enabled":false,"muted":false,"muted_until":null,"state":"no_data","state_since":null,"stale":true,"open_alerts":0,"notes":[],"evaluated_at":null}"#;

    /// One event of every kind, with the exact JSON the daemon sends for it.
    fn every_kind() -> Vec<(EventKind, String)> {
        let message = ChatMessage {
            id: MESSAGE_ID.parse::<MessageId>().unwrap(),
            agent_id: AGENT_ID.parse().unwrap(),
            seq: 3,
            role: Role::Assistant,
            text: "Hi".into(),
            created_at: time("2026-11-24T09:30:00Z"),
            mode: None,
        };
        vec![
            (
                EventKind::AgentCreated(agent()),
                format!(r#"{{"type":"agent_created","data":{AGENT_JSON}}}"#),
            ),
            (
                EventKind::AgentUpdated(agent()),
                format!(r#"{{"type":"agent_updated","data":{AGENT_JSON}}}"#),
            ),
            (
                EventKind::AgentClosed {
                    agent_id: AGENT_ID.parse().unwrap(),
                },
                format!(r#"{{"type":"agent_closed","data":{{"agent_id":"{AGENT_ID}"}}}}"#),
            ),
            (
                EventKind::MessageAppended(message),
                format!(
                    r#"{{"type":"message_appended","data":{{"id":"{MESSAGE_ID}","agent_id":"{AGENT_ID}","seq":3,"role":"assistant","text":"Hi","created_at":"2026-11-24T09:30:00Z","mode":null}}}}"#
                ),
            ),
            (
                EventKind::TurnDelta {
                    agent_id: AGENT_ID.parse().unwrap(),
                    text: "Hel".into(),
                },
                format!(
                    r#"{{"type":"turn_delta","data":{{"agent_id":"{AGENT_ID}","text":"Hel"}}}}"#
                ),
            ),
            (
                EventKind::IntentCreated(intent()),
                format!(r#"{{"type":"intent_created","data":{INTENT_JSON}}}"#),
            ),
            (
                EventKind::IntentUpdated(intent()),
                format!(r#"{{"type":"intent_updated","data":{INTENT_JSON}}}"#),
            ),
            (
                EventKind::PluginUpdated(plugin_status()),
                format!(r#"{{"type":"plugin_updated","data":{PLUGIN_JSON}}}"#),
            ),
            (
                EventKind::ResourceSynced {
                    plugin_id: "github".into(),
                    resource: "issues".into(),
                    upserted: 2,
                    deleted: 1,
                    at: time("2026-11-26T08:00:00Z"),
                },
                r#"{"type":"resource_synced","data":{"plugin_id":"github","resource":"issues","upserted":2,"deleted":1,"at":"2026-11-26T08:00:00Z"}}"#.into(),
            ),
            (
                EventKind::LimitsUpdated(limits_status()),
                format!(r#"{{"type":"limits_updated","data":{LIMITS_JSON}}}"#),
            ),
            (
                EventKind::SecretsUpdated {},
                r#"{"type":"secrets_updated","data":{}}"#.into(),
            ),
            (
                EventKind::ActionRunUpdated(action_run()),
                format!(r#"{{"type":"action_run_updated","data":{ACTION_RUN_JSON}}}"#),
            ),
            (
                EventKind::ProgramsUpdated {},
                r#"{"type":"programs_updated","data":{}}"#.into(),
            ),
            (
                EventKind::AlertRaised(alert()),
                format!(r#"{{"type":"alert_raised","data":{ALERT_JSON}}}"#),
            ),
            (
                EventKind::AlertRecovered(alert()),
                format!(r#"{{"type":"alert_recovered","data":{ALERT_JSON}}}"#),
            ),
            (
                EventKind::MonitorUpdated(monitor()),
                format!(r#"{{"type":"monitor_updated","data":{MONITOR_JSON}}}"#),
            ),
            (
                EventKind::SignInsUpdated {},
                r#"{"type":"sign_ins_updated","data":{}}"#.to_owned(),
            ),
        ]
    }

    #[test]
    fn every_kind_has_its_pinned_json_and_round_trips() {
        for (kind, json) in every_kind() {
            let event = Event {
                seq: 7,
                at: time("2026-11-24T10:00:00Z"),
                kind,
            };
            let expected = format!(r#"{{"seq":7,"at":"2026-11-24T10:00:00Z","kind":{json}}}"#);
            assert_eq!(serde_json::to_string(&event).unwrap(), expected);
            assert_eq!(serde_json::from_str::<Event>(&expected).unwrap(), event);
        }
    }

    #[test]
    fn types_lists_exactly_the_type_of_every_kind() {
        let mut seen = HashSet::new();
        for (kind, _) in every_kind() {
            let value = serde_json::to_value(&kind).unwrap();
            assert_eq!(value["type"], Value::from(kind.type_name()));
            assert!(EventKind::TYPES.contains(&kind.type_name()), "{kind:?}");
            seen.insert(kind.type_name());
        }
        assert_eq!(seen.len(), EventKind::TYPES.len());
    }

    #[test]
    fn unknown_type_does_not_decode() {
        let json = r#"{"type":"agent_renamed","data":{"agent_id":"x"}}"#;
        assert!(serde_json::from_str::<EventKind>(json).is_err());
    }
}
