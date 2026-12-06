use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::fs;
use std::path::Path;

use chrono::{DateTime, Utc};
use serde::Serialize;
use serde_json::Value;
use sha2::{Digest as _, Sha256};
use smithagents_core::action::{ActionBatch, ActionRun, StartRunsRequest};
use smithagents_core::agent::{
    AddRepoRequest, Agent, AgentProgram, AgentState, ChatMessage, CreateAgentRequest, Effort,
    ListAgentsQuery, ListMessagesQuery, Repo, RepoMatch, Role, SendMessageRequest,
    SetSourceControlRequest,
};
use smithagents_core::daemon::{
    DaemonInfo, ErrorBody, EventsQuery, Health, HostInfo, IdentifyQuery, IdentifyResponse,
};
use smithagents_core::event::{Event, EventKind};
use smithagents_core::feedback::{
    FeedbackAttachment, FeedbackOutcome, FeedbackRequest, FeedbackSettings, FeedbackTargets,
};
use smithagents_core::ids::{AgentId, MessageId, RepoId};
use smithagents_core::intent::{
    AgentDefaults, CreateIntentRequest, Intent, IntentKind, IntentState, ListIntentsQuery, Patch,
    ReviewAction, SetIntentProgramRequest,
};
use smithagents_core::limits::{Limits, LimitsStatus};
use smithagents_core::palette::AgentColor;
use smithagents_core::plugin::{
    Catalog, InstallAnswer, InstallPlan, ItemsPage, PluginStatus, ResourceItem, ValuesPage,
};
use smithagents_core::program::{ProgramStatus, ProgramsStatus};
use smithagents_core::secrets::{PointerInput, SecretsOverview};
use smithagents_core::sign_ins::{SignInCheckRequest, SignInSettingsRequest, SignInsOverview};
use uuid::Uuid;

const WIRE_SCHEMA_REL: &str = "crates/core/wire-schema.json";
const WIRE_TS_REL: &str = "web/src/generated/wire.ts";
const WIRE_GOLDEN_REL: &str = "crates/server/tests/fixtures/wire_golden.json";
const API_MOD_REL: &str = "crates/server/src/api/mod.rs";

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize)]
struct RouteSpec {
    path: String,
    method: String,
}

#[derive(Debug, Clone)]
pub struct GeneratedFiles {
    pub wire_schema: String,
    pub wire_ts: String,
    pub wire_golden: String,
}

const ALL_AGENT_STATES: [AgentState; 8] = [
    AgentState::Idle,
    AgentState::Working,
    AgentState::Quiet,
    AgentState::Done,
    AgentState::Blocked,
    AgentState::Waiting,
    AgentState::Stopped,
    AgentState::Dead,
];

const ALL_ROLES: [Role; 3] = [Role::User, Role::Assistant, Role::Tool];

fn agent_state_wire(state: AgentState) -> &'static str {
    match state {
        AgentState::Idle => "idle",
        AgentState::Working => "working",
        AgentState::Quiet => "quiet",
        AgentState::Done => "done",
        AgentState::Blocked => "blocked",
        AgentState::Waiting => "waiting",
        AgentState::Stopped => "stopped",
        AgentState::Dead => "dead",
    }
}

fn role_wire(role: Role) -> &'static str {
    match role {
        Role::User => "user",
        Role::Assistant => "assistant",
        Role::Tool => "tool",
    }
}

fn canonicalize(value: Value) -> Value {
    match value {
        Value::Object(map) => {
            let mut sorted = BTreeMap::new();
            for (k, v) in map {
                sorted.insert(k, canonicalize(v));
            }
            Value::Object(sorted.into_iter().collect())
        }
        Value::Array(arr) => Value::Array(arr.into_iter().map(canonicalize).collect()),
        other => other,
    }
}

fn schema_entry<T: schemars::JsonSchema>() -> Result<Value, String> {
    let schema = schemars::schema_for!(T);
    serde_json::to_value(schema)
        .map(canonicalize)
        .map_err(|e| format!("failed to serialize schema: {e}"))
}

fn extract_routes(api_mod_source: &str) -> Result<Vec<RouteSpec>, String> {
    let bytes = api_mod_source.as_bytes();
    let mut routes = Vec::new();
    let mut pos = 0usize;

    while let Some(rel) = api_mod_source[pos..].find(".route(") {
        let call_start = pos + rel + ".route(".len();
        let mut depth = 1usize;
        let mut i = call_start;
        let mut in_str = false;
        let mut escaped = false;

        while i < bytes.len() && depth > 0 {
            let b = bytes[i];
            if in_str {
                if escaped {
                    escaped = false;
                } else if b == b'\\' {
                    escaped = true;
                } else if b == b'"' {
                    in_str = false;
                }
            } else {
                match b {
                    b'"' => in_str = true,
                    b'(' => depth += 1,
                    b')' => depth -= 1,
                    _ => {}
                }
            }
            i += 1;
        }
        if depth != 0 {
            return Err("unterminated .route(...) call in api/mod.rs".to_owned());
        }

        let call_body = &api_mod_source[call_start..i - 1];
        let first_quote = call_body
            .find('"')
            .ok_or_else(|| format!("missing path literal in .route({call_body})"))?;
        let after_first = &call_body[first_quote + 1..];
        let end_quote = after_first
            .find('"')
            .ok_or_else(|| format!("unterminated path literal in .route({call_body})"))?;
        let path = after_first[..end_quote].to_owned();
        let rest = &after_first[end_quote + 1..];

        for (pattern, method) in [
            ("get(", "GET"),
            ("post(", "POST"),
            ("patch(", "PATCH"),
            ("put(", "PUT"),
            ("delete(", "DELETE"),
        ] {
            if rest.contains(pattern) {
                routes.push(RouteSpec {
                    path: path.clone(),
                    method: method.to_owned(),
                });
            }
        }
        pos = i;
    }

    if routes.is_empty() {
        return Err("no routes parsed from crates/server/src/api/mod.rs".to_owned());
    }
    routes.sort();
    routes.dedup();
    Ok(routes)
}

fn collect_schemas() -> Result<BTreeMap<String, Value>, String> {
    let mut schemas = BTreeMap::new();
    let entries: [(&str, Result<Value, String>); 57] = [
        ("ActionBatch", schema_entry::<ActionBatch>()),
        ("ActionRun", schema_entry::<ActionRun>()),
        ("AddRepoRequest", schema_entry::<AddRepoRequest>()),
        ("Agent", schema_entry::<Agent>()),
        ("AgentColor", schema_entry::<AgentColor>()),
        ("AgentDefaults", schema_entry::<AgentDefaults>()),
        ("AgentProgram", schema_entry::<AgentProgram>()),
        ("AgentState", schema_entry::<AgentState>()),
        ("Catalog", schema_entry::<Catalog>()),
        ("ChatMessage", schema_entry::<ChatMessage>()),
        ("CreateAgentRequest", schema_entry::<CreateAgentRequest>()),
        ("CreateIntentRequest", schema_entry::<CreateIntentRequest>()),
        ("DaemonInfo", schema_entry::<DaemonInfo>()),
        ("Effort", schema_entry::<Effort>()),
        ("ErrorBody", schema_entry::<ErrorBody>()),
        ("Event", schema_entry::<Event>()),
        ("EventKind", schema_entry::<EventKind>()),
        ("EventsQuery", schema_entry::<EventsQuery>()),
        ("FeedbackAttachment", schema_entry::<FeedbackAttachment>()),
        ("FeedbackOutcome", schema_entry::<FeedbackOutcome>()),
        ("FeedbackRequest", schema_entry::<FeedbackRequest>()),
        ("FeedbackSettings", schema_entry::<FeedbackSettings>()),
        ("FeedbackTargets", schema_entry::<FeedbackTargets>()),
        ("Health", schema_entry::<Health>()),
        ("HostInfo", schema_entry::<HostInfo>()),
        ("IdentifyQuery", schema_entry::<IdentifyQuery>()),
        ("IdentifyResponse", schema_entry::<IdentifyResponse>()),
        ("InstallAnswer", schema_entry::<InstallAnswer>()),
        ("InstallPlan", schema_entry::<InstallPlan>()),
        ("Intent", schema_entry::<Intent>()),
        ("IntentKind", schema_entry::<IntentKind>()),
        ("IntentState", schema_entry::<IntentState>()),
        ("ItemsPage", schema_entry::<ItemsPage>()),
        ("Limits", schema_entry::<Limits>()),
        ("LimitsStatus", schema_entry::<LimitsStatus>()),
        ("ListAgentsQuery", schema_entry::<ListAgentsQuery>()),
        ("ListIntentsQuery", schema_entry::<ListIntentsQuery>()),
        ("ListMessagesQuery", schema_entry::<ListMessagesQuery>()),
        ("Patch", schema_entry::<Patch>()),
        ("PluginStatus", schema_entry::<PluginStatus>()),
        ("PointerInput", schema_entry::<PointerInput>()),
        ("ProgramStatus", schema_entry::<ProgramStatus>()),
        ("ProgramsStatus", schema_entry::<ProgramsStatus>()),
        ("Repo", schema_entry::<Repo>()),
        ("RepoMatch", schema_entry::<RepoMatch>()),
        ("ResourceItem", schema_entry::<ResourceItem>()),
        ("ReviewAction", schema_entry::<ReviewAction>()),
        ("Role", schema_entry::<Role>()),
        ("SecretsOverview", schema_entry::<SecretsOverview>()),
        ("SendMessageRequest", schema_entry::<SendMessageRequest>()),
        (
            "SetIntentProgramRequest",
            schema_entry::<SetIntentProgramRequest>(),
        ),
        (
            "SetSourceControlRequest",
            schema_entry::<SetSourceControlRequest>(),
        ),
        ("SignInCheckRequest", schema_entry::<SignInCheckRequest>()),
        (
            "SignInSettingsRequest",
            schema_entry::<SignInSettingsRequest>(),
        ),
        ("SignInsOverview", schema_entry::<SignInsOverview>()),
        ("StartRunsRequest", schema_entry::<StartRunsRequest>()),
        ("ValuesPage", schema_entry::<ValuesPage>()),
    ];
    for (name, schema) in entries {
        schemas.insert(name.to_owned(), schema?);
    }
    Ok(schemas)
}

fn build_wire_schema(root: &Path) -> Result<String, String> {
    let api_mod_path = root.join(API_MOD_REL);
    let api_mod_source = fs::read_to_string(&api_mod_path)
        .map_err(|e| format!("failed to read {}: {e}", api_mod_path.display()))?;
    let routes = extract_routes(&api_mod_source)?;
    let schemas = collect_schemas()?;

    let doc = canonicalize(serde_json::json!({
        "protocol": smithagents_core::PROTOCOL,
        "routes": routes,
        "schemas": schemas,
    }));
    let mut out = serde_json::to_string_pretty(&doc)
        .map_err(|e| format!("failed to serialize wire-schema.json: {e}"))?;
    out.push('\n');
    Ok(out)
}

fn hash_schema(schema_json: &str) -> String {
    let digest = Sha256::digest(schema_json.as_bytes());
    let mut hash = String::with_capacity(16);
    for byte in &digest[..8] {
        let _ = write!(hash, "{byte:02x}");
    }
    hash
}

fn format_ts_union(items: &[&str]) -> String {
    items
        .iter()
        .map(|s| format!("  \"{s}\","))
        .collect::<Vec<_>>()
        .join("\n")
}

fn build_wire_ts(schema_hash: &str) -> String {
    let state_words: Vec<&str> = ALL_AGENT_STATES
        .iter()
        .copied()
        .map(agent_state_wire)
        .collect();
    let role_words: Vec<&str> = ALL_ROLES.iter().copied().map(role_wire).collect();
    let program_words: Vec<&str> = AgentProgram::ALL
        .iter()
        .copied()
        .map(AgentProgram::adapter)
        .collect();
    let event_types: Vec<&str> = EventKind::TYPES.to_vec();

    WIRE_TS_TEMPLATE
        .replace("__PROTOCOL__", &smithagents_core::PROTOCOL.to_string())
        .replace("__SCHEMA_HASH__", schema_hash)
        .replace("__STATES__", &format_ts_union(&state_words))
        .replace("__ROLES__", &format_ts_union(&role_words))
        .replace("__PROGRAMS__", &format_ts_union(&program_words))
        .replace("__EVENTS__", &format_ts_union(&event_types))
}

const WIRE_TS_TEMPLATE: &str = r#"// Code generated by `cargo run -p contractgen -- generate`; DO NOT EDIT.

export const PROTOCOL = __PROTOCOL__ as const;
export const WIRE_SCHEMA_HASH = "__SCHEMA_HASH__" as const;

export const AGENT_STATES = [
__STATES__
] as const;

export type AgentState = (typeof AGENT_STATES)[number];

const AGENT_STATE_SET: ReadonlySet<string> = new Set(AGENT_STATES);

export function isAgentState(value: unknown): value is AgentState {
  return typeof value === "string" && AGENT_STATE_SET.has(value);
}

export const ROLES = [
__ROLES__
] as const;

export type Role = (typeof ROLES)[number];

const ROLE_SET: ReadonlySet<string> = new Set(ROLES);

export function isRole(value: unknown): value is Role {
  return typeof value === "string" && ROLE_SET.has(value);
}

export const AGENT_PROGRAMS = [
__PROGRAMS__
] as const;

export type AgentProgram = (typeof AGENT_PROGRAMS)[number];

const AGENT_PROGRAM_SET: ReadonlySet<string> = new Set(AGENT_PROGRAMS);

export function isAgentProgram(value: unknown): value is AgentProgram {
  return typeof value === "string" && AGENT_PROGRAM_SET.has(value);
}

export const EVENT_TYPES = [
__EVENTS__
] as const;

export type KnownEventType = (typeof EVENT_TYPES)[number];

export interface AgentColor {
  l: number;
  c: number;
  h: number;
}

export interface Agent {
  id: string;
  name: string;
  color: AgentColor;
  repo_id: string;
  worktree_path: string;
  branch: string | null;
  harness_session_id: string | null;
  state: AgentState;
  created_at: string;
  closed_at: string | null;
  intent_id?: string | null;
  program?: AgentProgram;
}

export interface ChatMessage {
  id: string;
  agent_id: string;
  seq: number;
  role: Role;
  text: string;
  created_at: string;
}

export type EventKind =
  | { type: "agent_created"; data: Agent }
  | { type: "agent_updated"; data: Agent }
  | { type: "agent_closed"; data: { agent_id: string } }
  | { type: "message_appended"; data: ChatMessage }
  | { type: "turn_delta"; data: { agent_id: string; text: string } }
  | { type: string; data: unknown };

export interface Event {
  seq: number;
  at: string;
  kind: EventKind;
}

export interface ApiErrorBody {
  error: string;
  message: string;
}

export interface HostInfo {
  os: string;
  arch: string;
  user_home: string | null;
}

export interface Health {
  version: string;
  protocol: number;
  schema_hash?: string | null;
  pid: number;
  instance_id: string;
  latest_seq: number;
  running_agents: number;
  ws_clients: number;
  git?: boolean | null;
  host?: HostInfo | null;
}
"#;

fn fixed_time(offset_secs: i64) -> Result<DateTime<Utc>, String> {
    DateTime::from_timestamp(1_700_000_000 + offset_secs, 0)
        .ok_or_else(|| "invalid fixed timestamp".to_owned())
}

fn build_golden_agents() -> Result<Vec<Agent>, String> {
    let repo_id = RepoId(Uuid::from_u128(0x1111_1111_1111_4111_8111_1111_1111_1111));
    let agent_base = Uuid::from_u128(0x2222_2222_2222_4222_8222_2222_2222_0000).as_u128();
    let palette = smithagents_core::palette::palette();
    let color = *palette
        .first()
        .ok_or_else(|| "embedded palette is empty".to_owned())?;

    ALL_AGENT_STATES
        .iter()
        .enumerate()
        .map(|(i, state)| -> Result<Agent, String> {
            let id = AgentId(Uuid::from_u128(agent_base + i as u128 + 1));
            let closed_at = if matches!(state, AgentState::Dead | AgentState::Stopped) {
                Some(fixed_time(60)?)
            } else {
                None
            };
            Ok(Agent {
                id,
                name: format!("Mercury {}", i + 1),
                color,
                repo_id,
                worktree_path: std::path::PathBuf::from("/tmp/repo/worktree"),
                branch: Some("feature/wire-contract".to_owned()),
                harness_session_id: None,
                state: *state,
                created_at: fixed_time(0)?,
                closed_at,
                intent_id: None,
                program: AgentProgram::ClaudeCode,
            })
        })
        .collect()
}

fn build_golden_messages(agent_id: AgentId) -> Result<Vec<ChatMessage>, String> {
    ALL_ROLES
        .iter()
        .enumerate()
        .map(|(i, role)| -> Result<ChatMessage, String> {
            let offset = i64::try_from(i).map_err(|_| "role index overflow".to_owned())?;
            Ok(ChatMessage {
                id: MessageId(Uuid::from_u128(
                    0x3333_3333_3333_4333_8333_3333_3333_0001 + i as u128,
                )),
                agent_id,
                seq: (i + 1) as u64,
                role: *role,
                text: format!("message for {}", role_wire(*role)),
                created_at: fixed_time(offset + 10)?,
            })
        })
        .collect()
}

fn build_wire_golden(schema_hash: &str) -> Result<String, String> {
    let agents = build_golden_agents()?;
    let agent_id = agents[0].id;
    let messages = build_golden_messages(agent_id)?;

    let events = vec![
        Event {
            seq: 10,
            at: fixed_time(100)?,
            kind: EventKind::AgentUpdated(agents[1].clone()),
        },
        Event {
            seq: 11,
            at: fixed_time(101)?,
            kind: EventKind::MessageAppended(messages[1].clone()),
        },
        Event {
            seq: 12,
            at: fixed_time(102)?,
            kind: EventKind::TurnDelta {
                agent_id,
                text: "partial".to_owned(),
            },
        },
        Event {
            seq: 13,
            at: fixed_time(103)?,
            kind: EventKind::AgentClosed { agent_id },
        },
    ];

    let error = ErrorBody {
        error: "not_found".to_owned(),
        message: "agent not found".to_owned(),
    };

    let health = Health {
        version: smithagents_core::VERSION.to_owned(),
        protocol: smithagents_core::PROTOCOL,
        schema_hash: Some(schema_hash.to_owned()),
        pid: 4242,
        instance_id: "instance-golden".to_owned(),
        latest_seq: 13,
        running_agents: 1,
        ws_clients: 0,
        git: Some(true),
        host: Some(HostInfo {
            os: "macos".to_owned(),
            arch: "aarch64".to_owned(),
            user_home: Some("/Users/example".to_owned()),
        }),
    };

    let doc = serde_json::json!({
        "agents": agents,
        "messages": messages,
        "events": events,
        "error": error,
        "health": health,
    });
    let mut out = serde_json::to_string_pretty(&doc)
        .map_err(|e| format!("failed to serialize golden fixture: {e}"))?;
    out.push('\n');
    Ok(out)
}

/// Renders all generated wire contract files without modifying disk.
///
/// # Errors
/// Returns an error if the server routes cannot be parsed or schemas fail to serialize.
pub fn render_all(root: &Path) -> Result<GeneratedFiles, String> {
    let wire_schema = build_wire_schema(root)?;
    let schema_hash = hash_schema(&wire_schema);
    let wire_ts = build_wire_ts(&schema_hash);
    let wire_golden = build_wire_golden(&schema_hash)?;
    Ok(GeneratedFiles {
        wire_schema,
        wire_ts,
        wire_golden,
    })
}

/// Regenerates all checked-in wire contract files under `root`.
///
/// # Errors
/// Returns an error if rendering or writing any generated file fails.
pub fn generate(root: &Path) -> Result<(), String> {
    let files = render_all(root)?;
    for (rel, content) in [
        (WIRE_SCHEMA_REL, files.wire_schema),
        (WIRE_TS_REL, files.wire_ts),
        (WIRE_GOLDEN_REL, files.wire_golden),
    ] {
        let path = root.join(rel);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)
                .map_err(|e| format!("failed to create {}: {e}", parent.display()))?;
        }
        fs::write(&path, content)
            .map_err(|e| format!("failed to write {}: {e}", path.display()))?;
    }
    Ok(())
}

/// Verifies that all checked-in wire contract files match `render_all(root)`.
///
/// # Errors
/// Returns an error if any generated file is missing, unreadable, or out of date.
pub fn check(root: &Path) -> Result<(), String> {
    let files = render_all(root)?;
    let mut stale = Vec::new();
    for (rel, expected) in [
        (WIRE_SCHEMA_REL, files.wire_schema),
        (WIRE_TS_REL, files.wire_ts),
        (WIRE_GOLDEN_REL, files.wire_golden),
    ] {
        let path = root.join(rel);
        let actual = fs::read_to_string(&path)
            .map_err(|e| format!("missing or unreadable {rel} ({}): {e}", path.display()))?;
        if actual != expected {
            stale.push(rel);
        }
    }
    if !stale.is_empty() {
        return Err(format!(
            "generated wire contract files are out of date ({}); run `cargo run -p contractgen -- generate`",
            stale.join(", ")
        ));
    }
    Ok(())
}
