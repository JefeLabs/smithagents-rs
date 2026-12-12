use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::fs;
use std::path::Path;

use chrono::{DateTime, Utc};
use serde::Serialize;
use serde_json::Value;
use sha2::{Digest as _, Sha256};
use smithagents_core::action::{
    ActionBatch, ActionRun, ApproveBatch, ApproveRun, RunFilter, StartRunsRequest,
};
use smithagents_core::agent::{
    AddRepoRequest, Agent, AgentProgram, AgentState, ChatMessage, CloseAgentRequest,
    CreateAgentRequest, DeliverAnswer, Delivery, Effort, Isolation, ListAgentsQuery,
    ListMessagesQuery, Repo, RepoMatch, RepoMatchQuery, Role, SendMessageRequest,
    SetSourceControlRequest, TurnMode,
};
use smithagents_core::daemon::{
    DaemonInfo, ErrorBody, EventsQuery, Health, HostInfo, IdentifyQuery, IdentifyResponse,
};
use smithagents_core::event::{Event, EventKind};
use smithagents_core::feedback::{
    FeedbackAttachment, FeedbackOutcome, FeedbackRequest, FeedbackSettings, FeedbackTargets,
};
use smithagents_core::hosts::{
    ClosesIssue, OpenPullRequest, PullRequestDraft, RepoHost, RepoHostState,
};
use smithagents_core::ids::{AgentId, MessageId, RepoId};
use smithagents_core::intent::{
    AgentDefaults, AnswerInput, ContainerSettings, CreateIntentRequest, EditItemRequest,
    IdeaActionRequest, Intent, IntentKind, IntentState, IntentVersion, IsolationSettings,
    ListIntentsQuery, Patch, RecordIntentRequest, ReviewAction, SetIntentProgramRequest,
};
use smithagents_core::limits::{Limits, LimitsStatus};
use smithagents_core::monitor::{Alert, Monitor, Mute, NewMonitor, ShapeRecords};
use smithagents_core::overrides::{PluginVocabulary, VocabularyOverrides};
use smithagents_core::palette::AgentColor;
use smithagents_core::plugin::{
    Catalog, InstallAnswer, InstallPlan, ItemsPage, ItemsQuery, PluginStatus, RecordLinks,
    RecordLinksQuery, ResourceItem, ToolInfo, ValuesPage, ValuesQuery,
};
use smithagents_core::program::{
    ContainerEngineStatus, EngineState, ImageState, ImageStatus, ProgramStatus, ProgramsStatus,
};
use smithagents_core::sandbox::{
    AgentSandbox, BoxPolicy, BoxSettings, RecordState, RecordSummary, RouteHeader, RouteKind,
    SandboxChoice, SandboxKind, SandboxRecord, SandboxRecordRow, SandboxSettings, SandboxState,
    SandboxStatus, SecretRoute,
};
use smithagents_core::secrets::{
    AgentVariable, CheckRequest, PointerInput, SecretStatus, SecretsOverview,
};
use smithagents_core::sign_ins::{
    SignInAgentsRequest, SignInCheckRequest, SignInSettingsRequest, SignInsOverview,
};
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

/// Whether `text` calls `name`: `name(` that is not the end of a longer
/// name (`budget(` and `target(` call no `get`).
fn calls(text: &str, name: &str) -> bool {
    let call = format!("{name}(");
    text.match_indices(&call).any(|(at, _)| {
        !matches!(
            text[..at].chars().next_back(),
            Some(c) if c.is_alphanumeric() || c == '_'
        )
    })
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

        for (name, method) in [
            ("get", "GET"),
            ("post", "POST"),
            ("patch", "PATCH"),
            ("put", "PUT"),
            ("delete", "DELETE"),
        ] {
            if calls(rest, name) {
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

/// Builds the array of `(name, schema)` pairs from the type names, so each
/// wire type is named once and the array's length is never written out.
macro_rules! schema_entries {
    ($($name:ident),* $(,)?) => {
        [$((stringify!($name), schema_entry::<$name>())),*]
    };
}

/// Hands every wire type's name to the macro `$then`. This is the one list of
/// the wire's types. Keep it in name order, one name a line (so two branches
/// that add types merge cleanly). Rustfmt does not format a macro body: keep
/// the indentation by hand.
macro_rules! wire_types {
    ($then:ident) => {
        $then! {
            ActionBatch,
            ActionRun,
            AddRepoRequest,
            Agent,
            AgentColor,
            AgentDefaults,
            AgentProgram,
            AgentSandbox,
            AgentState,
            AgentVariable,
            Alert,
            AnswerInput,
            ApproveBatch,
            ApproveRun,
            BoxPolicy,
            BoxSettings,
            Catalog,
            ChatMessage,
            CheckRequest,
            CloseAgentRequest,
            ClosesIssue,
            ContainerEngineStatus,
            ContainerSettings,
            CreateAgentRequest,
            CreateIntentRequest,
            DaemonInfo,
            DeliverAnswer,
            Delivery,
            EditItemRequest,
            Effort,
            EngineState,
            ErrorBody,
            Event,
            EventKind,
            EventsQuery,
            FeedbackAttachment,
            FeedbackOutcome,
            FeedbackRequest,
            FeedbackSettings,
            FeedbackTargets,
            Health,
            HostInfo,
            IdeaActionRequest,
            IdentifyQuery,
            IdentifyResponse,
            ImageState,
            ImageStatus,
            InstallAnswer,
            InstallPlan,
            Intent,
            IntentKind,
            IntentState,
            IntentVersion,
            Isolation,
            IsolationSettings,
            ItemsPage,
            ItemsQuery,
            Limits,
            LimitsStatus,
            ListAgentsQuery,
            ListIntentsQuery,
            ListMessagesQuery,
            Monitor,
            Mute,
            NewMonitor,
            OpenPullRequest,
            Patch,
            PluginStatus,
            PluginVocabulary,
            PointerInput,
            ProgramStatus,
            ProgramsStatus,
            PullRequestDraft,
            RecordIntentRequest,
            RecordLinks,
            RecordLinksQuery,
            RecordState,
            RecordSummary,
            Repo,
            RepoHost,
            RepoHostState,
            RepoMatch,
            RepoMatchQuery,
            ResourceItem,
            ReviewAction,
            Role,
            RouteHeader,
            RouteKind,
            RunFilter,
            SandboxChoice,
            SandboxKind,
            SandboxRecord,
            SandboxRecordRow,
            SandboxSettings,
            SandboxState,
            SandboxStatus,
            SecretRoute,
            SecretStatus,
            SecretsOverview,
            SendMessageRequest,
            SetIntentProgramRequest,
            SetSourceControlRequest,
            ShapeRecords,
            SignInAgentsRequest,
            SignInCheckRequest,
            SignInSettingsRequest,
            SignInsOverview,
            StartRunsRequest,
            ToolInfo,
            ValuesPage,
            ValuesQuery,
            VocabularyOverrides,
        }
    };
}

fn collect_schemas() -> Result<BTreeMap<String, Value>, String> {
    let mut schemas = BTreeMap::new();
    let entries = wire_types!(schema_entries);
    for (name, schema) in entries {
        if schemas.insert(name.to_owned(), schema?).is_some() {
            return Err(format!("{name} is in the wire's schemas twice"));
        }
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
    let isolation_words: Vec<&str> = Isolation::ALL
        .iter()
        .copied()
        .map(Isolation::word)
        .collect();
    let event_types: Vec<&str> = EventKind::TYPES.to_vec();
    let turn_modes = TurnMode::ALL
        .map(|mode| format!("\"{}\"", mode.word()))
        .join(" | ");

    WIRE_TS_TEMPLATE
        .replace("__PROTOCOL__", &smithagents_core::PROTOCOL.to_string())
        .replace("__SCHEMA_HASH__", schema_hash)
        .replace("__STATES__", &format_ts_union(&state_words))
        .replace("__ROLES__", &format_ts_union(&role_words))
        .replace("__PROGRAMS__", &format_ts_union(&program_words))
        .replace("__ISOLATIONS__", &format_ts_union(&isolation_words))
        .replace("__EVENTS__", &format_ts_union(&event_types))
        .replace("__TURN_MODES__", &turn_modes)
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

export const ISOLATIONS = [
__ISOLATIONS__
] as const;

export type Isolation = (typeof ISOLATIONS)[number];

const ISOLATION_SET: ReadonlySet<string> = new Set(ISOLATIONS);

export function isIsolation(value: unknown): value is Isolation {
  return typeof value === "string" && ISOLATION_SET.has(value);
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

export interface Delivery {
  commit: string;
  branch: string;
  remote: string;
  at: string;
}

export interface AgentSandbox {
  provider: "strands_box" | "docker_sandboxes";
  policy?: "open" | "scoped" | "locked" | null;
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
  isolation?: Isolation;
  delivery?: Delivery | null;
  sandbox?: AgentSandbox | null;
}

export type TurnMode = __TURN_MODES__;

export interface ChatMessage {
  id: string;
  agent_id: string;
  seq: number;
  role: Role;
  text: string;
  created_at: string;
  mode?: TurnMode | null;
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
                isolation: if *state == AgentState::Done {
                    Isolation::Container
                } else {
                    Isolation::Worktree
                },
                delivery: if *state == AgentState::Done {
                    Some(Delivery {
                        commit: "0123456789abcdef0123456789abcdef01234567".to_owned(),
                        branch: "feature/wire-contract".to_owned(),
                        remote: "https://example.test/octo/alpha".to_owned(),
                        at: fixed_time(120)?,
                    })
                } else {
                    None
                },
                sandbox: if *state == AgentState::Idle {
                    Some(AgentSandbox {
                        provider: SandboxKind::StrandsBox,
                        policy: Some(BoxPolicy::Scoped),
                    })
                } else {
                    None
                },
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
                mode: None,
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

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::path::PathBuf;

    use super::*;

    /// Core types that derive `JsonSchema` and that the routes' code names,
    /// but that never cross the wire themselves.
    const OFF_THE_WIRE: [&str; 1] = [
        // The typed filter both sides build `GET /v1/intents`' query from
        // and read it into; the query on the wire is `ListIntentsQuery`.
        "IntentFilter",
    ];

    /// The folders whose code reads and writes the routes' bodies: the
    /// daemon's handlers and the client's calls.
    const ROUTE_CODE: [&str; 2] = ["crates/server/src/api", "crates/client/src/api"];

    fn workspace_root() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
    }

    /// Every `.rs` file under `dir`, but the handlers' own `tests.rs`.
    fn rust_sources(dir: &Path) -> Vec<String> {
        let mut sources = Vec::new();
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                sources.extend(rust_sources(&path));
            } else if path.extension().is_some_and(|e| e == "rs")
                && path.file_name().is_some_and(|n| n != "tests.rs")
            {
                sources.push(fs::read_to_string(&path).unwrap());
            }
        }
        sources
    }

    /// The public types of `smithagents-core` whose attributes derive
    /// `JsonSchema`.
    fn core_schema_types(root: &Path) -> BTreeSet<String> {
        let mut names = BTreeSet::new();
        for source in rust_sources(&root.join("crates/core/src")) {
            let mut attrs = String::new();
            let mut depth = 0i32;
            for line in source.lines().map(str::trim) {
                if depth > 0 || line.starts_with("#[") {
                    attrs.push_str(line);
                    depth += line.chars().fold(0, |d, c| match c {
                        '[' => d + 1,
                        ']' => d - 1,
                        _ => d,
                    });
                    continue;
                }
                if line.starts_with("//") {
                    continue;
                }
                if attrs.contains("JsonSchema") {
                    let item = ["pub struct ", "pub enum ", "pub type "]
                        .iter()
                        .find_map(|kw| line.strip_prefix(kw));
                    if let Some(item) = item {
                        let end = item
                            .find(|c: char| !(c.is_alphanumeric() || c == '_'))
                            .unwrap_or(item.len());
                        names.insert(item[..end].to_owned());
                    }
                }
                attrs.clear();
            }
        }
        names
    }

    /// Where the path at the start of `rest` ends: after its `{...}` group
    /// when it has one, else at the first character a path does not hold.
    fn path_end(rest: &str) -> usize {
        let mut depth = 0usize;
        for (i, c) in rest.char_indices() {
            match c {
                '{' => depth += 1,
                '}' if depth > 0 => {
                    depth -= 1;
                    if depth == 0 {
                        return i + 1;
                    }
                }
                c if depth > 0 || c.is_alphanumeric() || c == '_' || c == ':' => {}
                _ => return i,
            }
        }
        rest.len()
    }

    /// The names every `smithagents_core::` path in `source` brings in: a
    /// path's last segment, or each name of its `{...}` group.
    fn core_names(source: &str) -> BTreeSet<String> {
        const PREFIX: &str = "smithagents_core::";
        let mut names = BTreeSet::new();
        for (at, _) in source.match_indices(PREFIX) {
            let rest = &source[at + PREFIX.len()..];
            let path = &rest[..path_end(rest)];
            let words = path.split(|c: char| !(c.is_alphanumeric() || c == '_'));
            for word in words.filter(|w| w.starts_with(|c: char| c.is_ascii_uppercase())) {
                names.insert(word.to_owned());
            }
        }
        names
    }

    /// A route's body or query whose type changes without the wire's hash
    /// changing is a break nobody sees: every core type with a schema that
    /// the routes' code names is in the hashed document, as a schema of its
    /// own or as a definition inside one.
    #[test]
    fn every_schema_type_the_routes_name_is_in_the_hashed_document() {
        let root = workspace_root();
        let schemas = collect_schemas().unwrap();
        let mut hashed: BTreeSet<&str> = schemas.keys().map(String::as_str).collect();
        for schema in schemas.values() {
            if let Some(defs) = schema.get("$defs").and_then(Value::as_object) {
                hashed.extend(defs.keys().map(String::as_str));
            }
        }
        let schema_types = core_schema_types(&root);
        assert!(
            schema_types.contains("ActionRun") && schema_types.contains("Intent"),
            "the scan of core's sources found its types: {schema_types:?}"
        );

        let mut named = BTreeSet::new();
        for dir in ROUTE_CODE {
            let sources = rust_sources(&root.join(dir));
            assert!(!sources.is_empty(), "{dir} holds the routes' code");
            for source in sources {
                named.extend(core_names(&source));
            }
        }
        assert!(named.contains("CreateIntentRequest"), "{named:?}");

        let missing: Vec<&str> = named
            .iter()
            .map(String::as_str)
            .filter(|n| schema_types.contains(*n))
            .filter(|n| !hashed.contains(n) && !OFF_THE_WIRE.contains(n))
            .collect();
        assert!(
            missing.is_empty(),
            "the routes use these core types, but the wire's hash does not cover their \
             schemas; add each to `collect_schemas`: {missing:?}"
        );
    }

    #[test]
    fn the_wire_ts_names_every_isolation_and_the_agent_s_later_members() {
        let ts = build_wire_ts("hash");
        assert!(
            ts.contains(
                "export const ISOLATIONS = [\n  \"folder\",\n  \"worktree\",\n  \"container\",\n] as const;"
            ),
            "{ts}"
        );
        assert!(
            ts.contains("export function isIsolation(value: unknown): value is Isolation {"),
            "{ts}"
        );
        assert!(
            ts.contains(
                "  isolation?: Isolation;\n  delivery?: Delivery | null;\n  sandbox?: AgentSandbox | null;\n}"
            ),
            "{ts}"
        );
        assert!(
            ts.contains(
                "export interface AgentSandbox {\n  provider: \"strands_box\" | \"docker_sandboxes\";\n  policy?: \"open\" | \"scoped\" | \"locked\" | null;\n}\n\nexport interface Agent {"
            ),
            "{ts}"
        );
        assert!(!ts.contains("__ISOLATIONS__"));
    }

    #[test]
    fn the_wire_ts_names_the_turn_modes_and_a_message_s_mode() {
        let ts = build_wire_ts("hash");
        assert!(
            ts.contains("export type TurnMode = \"ask\" | \"plan\" | \"agent\";"),
            "{ts}"
        );
        assert!(
            ts.contains("  created_at: string;\n  mode?: TurnMode | null;\n}"),
            "{ts}"
        );
    }

    /// `budget(` and `target(` end in `get(`: a method is a call of its own
    /// name only, wherever it falls in the route's call.
    #[test]
    fn a_route_method_is_read_only_as_a_whole_word() {
        let source = r#"
            Router::new()
                .route("/v1/budget", post(budget(limits)))
                .route("/v1/target", put(retarget(runs)).delete(drop_target))
                .route("/v1/runs", post(target(runs)).get(list_runs))
                .route("/v1/plain", axum::routing::get(read))
        "#;
        let routes = extract_routes(source).unwrap();
        let read: Vec<(&str, &str)> = routes
            .iter()
            .map(|r| (r.path.as_str(), r.method.as_str()))
            .collect();
        assert_eq!(
            read,
            [
                ("/v1/budget", "POST"),
                ("/v1/plain", "GET"),
                ("/v1/runs", "GET"),
                ("/v1/runs", "POST"),
                ("/v1/target", "DELETE"),
                ("/v1/target", "PUT"),
            ]
        );
    }

    #[test]
    fn every_schema_is_kept_under_its_own_type_name() {
        for (name, schema) in collect_schemas().unwrap() {
            assert_eq!(
                schema["title"],
                name.as_str(),
                "{name}'s schema is another type's"
            );
        }
    }

    #[test]
    fn a_type_kept_off_the_wire_is_still_a_core_schema_type() {
        let schema_types = core_schema_types(&workspace_root());
        for name in OFF_THE_WIRE {
            assert!(
                schema_types.contains(name),
                "{name} is no longer a core schema type"
            );
        }
    }
}
