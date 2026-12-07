//! Intent domain types: a structured, reviewable unit of work distilled from
//! a chat or free text, plus the request/input shapes the API uses.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::agent::{AgentProgram, Effort, Isolation};
use crate::feedback::FeedbackOrigin;
use crate::ids::{AgentId, IntentId, ItemId, QuestionId, RepoId};
use crate::limits::Limits;
use crate::plugin::RecordRef;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum IntentKind {
    NewFeature,
    Enhancement,
    Bug,
    Refactor,
    Maintenance,
    Task,
}

impl IntentKind {
    pub const ALL: [IntentKind; 6] = [
        IntentKind::NewFeature,
        IntentKind::Enhancement,
        IntentKind::Bug,
        IntentKind::Refactor,
        IntentKind::Maintenance,
        IntentKind::Task,
    ];

    /// The name this kind has on the wire (its serde name).
    pub fn wire_name(self) -> &'static str {
        match self {
            IntentKind::NewFeature => "new_feature",
            IntentKind::Enhancement => "enhancement",
            IntentKind::Bug => "bug",
            IntentKind::Refactor => "refactor",
            IntentKind::Maintenance => "maintenance",
            IntentKind::Task => "task",
        }
    }

    pub fn from_wire(name: &str) -> Option<IntentKind> {
        IntentKind::ALL.into_iter().find(|k| k.wire_name() == name)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum IntentState {
    Draft,
    Complete,
    Queued,
    Sent,
    Resolved,
}

/// Where a draft is in the polish pipeline. `Failed.pass` is the pass to re-run.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Phase {
    Polishing { pass: u8 },
    Questions,
    Review,
    Failed { pass: u8, message: String },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum SeedSource {
    Chat {
        agent_id: AgentId,
        session_id: Option<String>,
        from_seq: Option<u64>,
        to_seq: Option<u64>,
    },
    Text,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Seed {
    pub source: SeedSource,
    pub text: String,
    /// The kind chosen at create, kept by polish.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<IntentKind>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct QuestionOption {
    pub id: String,
    pub label: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum Answer {
    Unanswered,
    Option { option_id: String },
    Skipped,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Question {
    pub id: QuestionId,
    pub text: String,
    pub options: Vec<QuestionOption>,
    pub answer: Answer,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum ItemStatus {
    Pending,
    Accepted,
    Dropped,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Item {
    pub id: ItemId,
    pub text: String,
    pub status: ItemStatus,
    pub edited: bool,
    /// Set only on depends-on items.
    pub intent_ref: Option<IntentId>,
    /// A fixed item is kept first and unchanged by polish pass 2.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub fixed: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Content {
    pub title: String,
    pub kind: IntentKind,
    pub current_behavior: String,
    pub questions: Vec<Question>,
    pub preconditions: Vec<Item>,
    pub criteria: Vec<Item>,
    pub stories: Vec<Item>,
    pub depends_on: Vec<Item>,
}

/// `(accepted-or-answered, total)` per section.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Counters {
    pub questions: (u32, u32),
    pub preconditions: (u32, u32),
    pub criteria: (u32, u32),
    pub stories: (u32, u32),
    pub depends_on: (u32, u32),
}

fn item_counts(items: &[Item]) -> (u32, u32) {
    let accepted = items
        .iter()
        .filter(|i| i.status == ItemStatus::Accepted)
        .count();
    (accepted as u32, items.len() as u32)
}

fn pending(items: &[Item]) -> u32 {
    items
        .iter()
        .filter(|i| i.status == ItemStatus::Pending)
        .count() as u32
}

impl Content {
    pub fn counters(&self) -> Counters {
        let answered = self
            .questions
            .iter()
            .filter(|q| q.answer != Answer::Unanswered)
            .count();
        Counters {
            questions: (answered as u32, self.questions.len() as u32),
            preconditions: item_counts(&self.preconditions),
            criteria: item_counts(&self.criteria),
            stories: item_counts(&self.stories),
            depends_on: item_counts(&self.depends_on),
        }
    }

    /// Items still `Pending` across all item sections.
    pub fn pending_count(&self) -> u32 {
        pending(&self.preconditions)
            + pending(&self.criteria)
            + pending(&self.stories)
            + pending(&self.depends_on)
    }

    /// Questions still `Unanswered`.
    pub fn questions_open(&self) -> u32 {
        self.questions
            .iter()
            .filter(|q| q.answer == Answer::Unanswered)
            .count() as u32
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Intent {
    pub id: IntentId,
    pub repo_id: RepoId,
    pub slug: String,
    pub state: IntentState,
    pub phase: Phase,
    pub seed: Seed,
    pub content: Content,
    pub agent_id: Option<AgentId>,
    #[cfg_attr(
        feature = "schema",
        schemars(schema_with = "crate::schema_helpers::date_time")
    )]
    pub created_at: DateTime<Utc>,
    #[cfg_attr(
        feature = "schema",
        schemars(schema_with = "crate::schema_helpers::date_time")
    )]
    pub updated_at: DateTime<Utc>,
    #[cfg_attr(
        feature = "schema",
        schemars(schema_with = "crate::schema_helpers::opt_date_time")
    )]
    pub queued_at: Option<DateTime<Utc>>,
    #[cfg_attr(
        feature = "schema",
        schemars(schema_with = "crate::schema_helpers::opt_date_time")
    )]
    pub sent_at: Option<DateTime<Utc>>,
    #[cfg_attr(
        feature = "schema",
        schemars(schema_with = "crate::schema_helpers::opt_date_time")
    )]
    pub resolved_at: Option<DateTime<Utc>>,
    /// Set by the queue when a start attempt fails, cleared on success.
    pub last_start_error: Option<String>,
    /// The branch the agent starts from; the repository's default when `None`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_branch: Option<String>,
    /// Set on an intent created by a feedback submission or from a plugin's
    /// record.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<IntentOrigin>,
    /// None: the default program of the daemon that starts it, read when its agent is made.
    #[serde(default)]
    pub program: Option<AgentProgram>,
}

/// What an intent was made from. Wire: `{"feedback": {…}}` or
/// `{"record": {"plugin_id", "resource", "id"}}`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum IntentOrigin {
    /// A feedback submission: its files are on a branch of the intent's
    /// repository.
    Feedback(FeedbackOrigin),
    /// A plugin's record.
    Record(RecordRef),
}

impl From<FeedbackOrigin> for IntentOrigin {
    fn from(origin: FeedbackOrigin) -> Self {
        IntentOrigin::Feedback(origin)
    }
}

impl Intent {
    pub fn is_complete_content(&self) -> bool {
        self.phase == Phase::Review
            && self.content.pending_count() == 0
            && self.content.questions_open() == 0
    }

    /// Where the feedback submission that made this intent left its files;
    /// `None` for any other intent.
    pub fn feedback_origin(&self) -> Option<&FeedbackOrigin> {
        match self.origin.as_ref()? {
            IntentOrigin::Feedback(origin) => Some(origin),
            IntentOrigin::Record(_) => None,
        }
    }

    /// [`Self::feedback_origin`], to change.
    pub fn feedback_origin_mut(&mut self) -> Option<&mut FeedbackOrigin> {
        match self.origin.as_mut()? {
            IntentOrigin::Feedback(origin) => Some(origin),
            IntentOrigin::Record(_) => None,
        }
    }

    /// The plugin's record this intent was made from; `None` for any other
    /// intent.
    pub fn record_origin(&self) -> Option<&RecordRef> {
        match self.origin.as_ref()? {
            IntentOrigin::Record(record) => Some(record),
            IntentOrigin::Feedback(_) => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum VersionAuthor {
    Seed,
    Polish1,
    Polish2,
    Send,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct IntentVersion {
    pub intent_id: IntentId,
    pub version: u32,
    pub author: VersionAuthor,
    pub content: Content,
    #[cfg_attr(
        feature = "schema",
        schemars(schema_with = "crate::schema_helpers::date_time")
    )]
    pub at: DateTime<Utc>,
}

/// Maximum slug length.
const SLUG_MAX: usize = 48;

/// Lowercase ASCII kebab-case. Anything that is not an ASCII letter or digit
/// collapses into a single `-`; the result is trimmed, at most 48 chars (cut
/// on a `-` boundary where possible), and `intent` when empty.
pub fn slugify(title: &str) -> String {
    let mut slug = String::new();
    for c in title.chars() {
        if c.is_ascii_alphanumeric() {
            slug.push(c.to_ascii_lowercase());
        } else if !slug.is_empty() && !slug.ends_with('-') {
            slug.push('-');
        }
    }
    if slug.len() > SLUG_MAX {
        // Cut exactly at the limit when that lands on a boundary, otherwise
        // back up to the last `-` inside the limit (hard cut if none).
        let at_boundary = slug.as_bytes()[SLUG_MAX] == b'-';
        slug.truncate(SLUG_MAX);
        if !at_boundary {
            if let Some(i) = slug.rfind('-') {
                slug.truncate(i);
            }
        }
    }
    let slug = slug.trim_end_matches('-');
    if slug.is_empty() {
        "intent".to_string()
    } else {
        slug.to_string()
    }
}

/// Filter for listing intents.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct IntentFilter {
    pub state: Option<IntentState>,
    pub repo_id: Option<RepoId>,
}

/// Query parameters for `GET /v1/intents`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ListIntentsQuery {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repo_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after: Option<String>,
}

/// Body of `POST /v1/intents/{id}/items/{iid}/edit`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct EditItemRequest {
    pub text: String,
}

/// Body of `PUT /v1/intents/{id}/program`: the member must be present, a
/// program word or `null` (the runtime's default).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct SetIntentProgramRequest {
    #[serde(deserialize_with = "Option::deserialize")]
    pub program: Option<AgentProgram>,
}

/// Body of `POST /v1/intents/{id}/pull-request` and
/// `POST /v1/intents/{id}/implementation`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct IdeaActionRequest {
    #[serde(default)]
    pub public_acknowledged: bool,
}

/// What to seed a new intent from.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum SeedInput {
    Chat {
        agent_id: AgentId,
        from_seq: Option<u64>,
        to_seq: Option<u64>,
    },
    Text(String),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct CreateIntentRequest {
    pub repo_id: Option<RepoId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<IntentKind>,
    pub seed: SeedInput,
}

/// The body of `POST /v1/intents/from-record`: an intent made from a
/// plugin's ticket record. The daemon reads the seed from the record it
/// stores, so the request carries only the record's address.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct RecordIntentRequest {
    pub record: RecordRef,
    /// Used when no source repository is the record's own.
    #[serde(default)]
    pub repo_id: Option<RepoId>,
}

/// Partial update of an intent's content; `None` fields are left alone.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Patch {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<IntentKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current_behavior: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repo_id: Option<RepoId>,
}

/// Answer to a question. Wire: `{"option_id":".."}` or `{"skip":true}`.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "schema", schemars(with = "AnswerWire"))]
pub enum AnswerInput {
    Option(String),
    Skip,
}

#[derive(Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(untagged)]
enum AnswerWire {
    Option { option_id: String },
    Skip { skip: bool },
}

impl Serialize for AnswerInput {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        match self {
            AnswerInput::Option(id) => AnswerWire::Option {
                option_id: id.clone(),
            },
            AnswerInput::Skip => AnswerWire::Skip { skip: true },
        }
        .serialize(s)
    }
}

impl<'de> Deserialize<'de> for AnswerInput {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        match AnswerWire::deserialize(d)? {
            AnswerWire::Option { option_id } => Ok(AnswerInput::Option(option_id)),
            AnswerWire::Skip { skip: true } => Ok(AnswerInput::Skip),
            AnswerWire::Skip { skip: false } => {
                Err(serde::de::Error::custom("`skip` must be true"))
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum ReviewAction {
    Accept,
    Edit(String),
    Drop,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct AgentDefaults {
    pub queue_limit: Option<u32>,
    /// A record without `limits` (stored before they existed, or sent
    /// without them) reads as every limit off.
    #[serde(default)]
    pub limits: Limits,
    /// New agents and intents use it unless another is chosen; absent: Claude Code.
    #[serde(default)]
    pub program: AgentProgram,
    /// Each program's model and effort. A record without them (stored before
    /// they existed, or sent without them) reads as every program's own.
    #[serde(default)]
    pub programs: ProgramSettings,
    /// How new agents are kept apart. A record without it (stored before it
    /// existed, or sent without it) reads as the defaults.
    #[serde(default)]
    pub isolation: IsolationSettings,
}

/// The container memory a new container gets, in MB.
pub const DEFAULT_MEMORY_MB: u32 = 4096;
/// The memory a container may be given, in MB.
pub const MEMORY_MB: std::ops::RangeInclusive<u32> = 512..=65536;
/// The CPUs a new container gets.
pub const DEFAULT_CPUS: f32 = 2.0;
/// The fewest CPUs a container may be given.
pub const MIN_CPUS: f32 = 0.5;
/// The most CPUs a container may be given.
pub const MAX_CPUS: f32 = 64.0;
/// The most bytes of a container image's name.
pub const MAX_IMAGE_BYTES: usize = 255;
/// What container settings that are not valid are refused with.
pub const INVALID_ISOLATION_SETTINGS: &str = "The container settings are not valid: memory is 512 to 65536 MB, CPUs 0.5 to 64, and an image is a name like name:tag.";

fn default_memory_mb() -> u32 {
    DEFAULT_MEMORY_MB
}

fn default_cpus() -> f32 {
    DEFAULT_CPUS
}

/// An image name: not empty, at most [`MAX_IMAGE_BYTES`], not starting with
/// `-`, only `A-Z a-z 0-9 . _ / : @ -`.
pub fn is_valid_image_name(name: &str) -> bool {
    let bytes = name.as_bytes();
    if bytes.is_empty() || bytes.len() > MAX_IMAGE_BYTES || bytes[0] == b'-' {
        return false;
    }
    bytes
        .iter()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'/' | b':' | b'@' | b'-'))
}

/// How the agents of the agent defaults are kept apart.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct IsolationSettings {
    /// The isolation of a new agent on a repository with source control.
    #[serde(default)]
    pub default: Isolation,
    /// What a container is given.
    #[serde(default)]
    pub container: ContainerSettings,
    /// The sandbox a new agent may get, Strands Box's settings and the routes
    /// for secrets.
    #[serde(default)]
    pub sandbox: crate::sandbox::SandboxSettings,
}

/// What a container an agent runs in is given.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ContainerSettings {
    /// The image a container runs; `None`: the one SmithAgents builds.
    #[serde(default)]
    pub image: Option<String>,
    /// Memory, in MB.
    #[serde(default = "default_memory_mb")]
    pub memory_mb: u32,
    /// CPUs, in steps of one half.
    #[serde(default = "default_cpus")]
    pub cpus: f32,
}

impl Default for ContainerSettings {
    fn default() -> Self {
        Self {
            image: None,
            memory_mb: DEFAULT_MEMORY_MB,
            cpus: DEFAULT_CPUS,
        }
    }
}

impl ContainerSettings {
    /// Memory in [`MEMORY_MB`]; CPUs finite, [`MIN_CPUS`] to [`MAX_CPUS`] and
    /// a multiple of 0.5; an image, when named, a valid name.
    pub fn is_valid(&self) -> bool {
        MEMORY_MB.contains(&self.memory_mb)
            && self.cpus.is_finite()
            && (MIN_CPUS..=MAX_CPUS).contains(&self.cpus)
            && (self.cpus * 2.0).fract() == 0.0
            && self.image.as_deref().is_none_or(is_valid_image_name)
    }
}

/// The model and effort of each agent program, in the agent defaults.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ProgramSettings {
    #[serde(default)]
    pub claude_code: ProgramDefaults,
    #[serde(default)]
    pub agy: ProgramDefaults,
    #[serde(default)]
    pub codex: ProgramDefaults,
}

impl ProgramSettings {
    /// The model and effort of `program`.
    pub fn of(&self, program: AgentProgram) -> &ProgramDefaults {
        match program {
            AgentProgram::ClaudeCode => &self.claude_code,
            AgentProgram::Agy => &self.agy,
            AgentProgram::Codex => &self.codex,
        }
    }
}

/// One program's model and effort.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ProgramDefaults {
    /// None: the provider's `default_model` when its manifest has one, else the program's own.
    #[serde(default)]
    pub model: Option<String>,
    /// None: the program's own.
    #[serde(default)]
    pub effort: Option<Effort>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ids::{AgentId, IntentId, ItemId, QuestionId, RepoId};

    fn item(status: ItemStatus) -> Item {
        Item {
            id: ItemId::new(),
            text: "x".into(),
            status,
            edited: false,
            intent_ref: None,
            fixed: false,
        }
    }

    fn question(answer: Answer) -> Question {
        Question {
            id: QuestionId::new(),
            text: "q".into(),
            options: vec![QuestionOption {
                id: "a".into(),
                label: "A".into(),
            }],
            answer,
        }
    }

    fn content() -> Content {
        Content {
            title: "T".into(),
            kind: IntentKind::Bug,
            current_behavior: String::new(),
            questions: vec![],
            preconditions: vec![],
            criteria: vec![],
            stories: vec![],
            depends_on: vec![],
        }
    }

    fn intent(phase: Phase, content: Content) -> Intent {
        let now = chrono::Utc::now();
        Intent {
            id: IntentId::new(),
            repo_id: RepoId::new(),
            slug: "t".into(),
            state: IntentState::Draft,
            phase,
            seed: Seed {
                source: SeedSource::Text,
                text: "s".into(),
                kind: None,
            },
            content,
            agent_id: None,
            created_at: now,
            updated_at: now,
            queued_at: None,
            sent_at: None,
            resolved_at: None,
            last_start_error: None,
            base_branch: None,
            origin: None,
            program: None,
        }
    }

    /// An intent in review with the module's plain content.
    fn sample_intent() -> Intent {
        intent(Phase::Review, content())
    }

    #[test]
    fn an_origin_says_its_kind_on_the_wire() {
        use serde_json::json;

        let feedback = FeedbackOrigin {
            folder: "feedback/x".into(),
            branch: "feedback/x".into(),
            commit: "0123abcd".into(),
            idea: None,
        };
        let record = RecordRef {
            plugin_id: "github".into(),
            resource: "issue".into(),
            id: "github.com/octo/alpha#7".into(),
        };
        let mut from_feedback = intent(Phase::Review, content());
        from_feedback.origin = Some(feedback.clone().into());
        let mut from_record = intent(Phase::Review, content());
        from_record.origin = Some(IntentOrigin::Record(record.clone()));

        assert_eq!(
            serde_json::to_value(&from_feedback).unwrap()["origin"],
            json!({"feedback": {"folder": "feedback/x", "branch": "feedback/x", "commit": "0123abcd"}})
        );
        assert_eq!(
            serde_json::to_value(&from_record).unwrap()["origin"],
            json!({"record": {"plugin_id": "github", "resource": "issue", "id": "github.com/octo/alpha#7"}})
        );
        assert_eq!(
            (
                from_feedback.feedback_origin(),
                from_feedback.record_origin()
            ),
            (Some(&feedback), None)
        );
        assert_eq!(
            (from_record.feedback_origin(), from_record.record_origin()),
            (None, Some(&record))
        );
        for sent in [&from_feedback, &from_record] {
            let json = serde_json::to_string(sent).unwrap();
            assert_eq!(&serde_json::from_str::<Intent>(&json).unwrap(), sent);
        }
        // Changing a feedback origin changes the intent's; a record has none.
        from_feedback.feedback_origin_mut().unwrap().commit = "4567cdef".into();
        assert_eq!(from_feedback.feedback_origin().unwrap().commit, "4567cdef");
        assert!(from_record.feedback_origin_mut().is_none());
        // No origin is no member, and an explicit null reads as none.
        let none = intent(Phase::Review, content());
        let mut json = serde_json::to_value(&none).unwrap();
        assert!(json.get("origin").is_none());
        json["origin"] = serde_json::Value::Null;
        assert_eq!(serde_json::from_value::<Intent>(json).unwrap(), none);
    }

    #[test]
    fn phase_json_shapes() {
        let failed = Phase::Failed {
            pass: 2,
            message: "boom".into(),
        };
        let json = serde_json::to_string(&failed).unwrap();
        assert_eq!(json, r#"{"kind":"failed","pass":2,"message":"boom"}"#);
        assert_eq!(serde_json::from_str::<Phase>(&json).unwrap(), failed);
        assert_eq!(
            serde_json::to_string(&Phase::Polishing { pass: 1 }).unwrap(),
            r#"{"kind":"polishing","pass":1}"#
        );
        assert_eq!(
            serde_json::to_string(&Phase::Review).unwrap(),
            r#"{"kind":"review"}"#
        );
    }

    #[test]
    fn answer_json_shapes() {
        let a = Answer::Option {
            option_id: "a".into(),
        };
        let json = serde_json::to_string(&a).unwrap();
        assert_eq!(json, r#"{"option":{"option_id":"a"}}"#);
        assert_eq!(serde_json::from_str::<Answer>(&json).unwrap(), a);
        assert_eq!(
            serde_json::to_string(&Answer::Unanswered).unwrap(),
            r#""unanswered""#
        );
        assert_eq!(
            serde_json::to_string(&Answer::Skipped).unwrap(),
            r#""skipped""#
        );
    }

    #[test]
    fn counters_over_mixed_content() {
        let mut c = content();
        c.criteria = vec![
            item(ItemStatus::Accepted),
            item(ItemStatus::Accepted),
            item(ItemStatus::Dropped),
        ];
        c.questions = vec![
            question(Answer::Skipped),
            question(Answer::Unanswered),
            question(Answer::Option {
                option_id: "a".into(),
            }),
        ];
        let n = c.counters();
        assert_eq!(n.criteria, (2, 3));
        assert_eq!(n.questions, (2, 3));
        assert_eq!(n.stories, (0, 0));
        assert_eq!(c.pending_count(), 0);
        assert_eq!(c.questions_open(), 1);
    }

    #[test]
    fn is_complete_content_requires_review_and_all_decided() {
        let mut c = content();
        c.criteria = vec![item(ItemStatus::Pending)];
        c.questions = vec![question(Answer::Unanswered)];
        let mut i = intent(Phase::Review, c);
        assert!(!i.is_complete_content());
        i.content.criteria[0].status = ItemStatus::Accepted;
        assert!(!i.is_complete_content());
        i.content.questions[0].answer = Answer::Skipped;
        assert!(i.is_complete_content());
        i.phase = Phase::Questions;
        assert!(!i.is_complete_content());
    }

    #[test]
    fn kinds_have_stable_wire_names() {
        let names = [
            "new_feature",
            "enhancement",
            "bug",
            "refactor",
            "maintenance",
            "task",
        ];
        for (k, name) in IntentKind::ALL.into_iter().zip(names) {
            assert_eq!(serde_json::to_string(&k).unwrap(), format!("\"{name}\""));
            assert_eq!(k.wire_name(), name);
            assert_eq!(IntentKind::from_wire(k.wire_name()), Some(k));
        }
        assert_eq!(IntentKind::from_wire("feature"), None);
    }

    #[test]
    fn old_seed_and_request_json_still_load() {
        let seed: Seed = serde_json::from_str(r#"{"source":"text","text":"s"}"#).unwrap();
        assert_eq!(seed.kind, None);
        let json = serde_json::to_value(&seed).unwrap();
        assert!(json.get("kind").is_none());

        let req: CreateIntentRequest =
            serde_json::from_str(r#"{"repo_id":null,"seed":{"text":"hi"}}"#).unwrap();
        assert_eq!(req.kind, None);

        let req = CreateIntentRequest {
            repo_id: None,
            kind: Some(IntentKind::Refactor),
            seed: SeedInput::Text("hi".into()),
        };
        let json = serde_json::to_value(&req).unwrap();
        assert_eq!(json["kind"], "refactor");
    }

    #[test]
    fn slugify_cases() {
        assert_eq!(slugify("Add dark-mode toggle!"), "add-dark-mode-toggle");
        assert_eq!(slugify("  "), "intent");
        assert_eq!(slugify("🎉🎉"), "intent");
        assert_eq!(slugify("A  B--C"), "a-b-c");
        assert_eq!(slugify("Café 2 été"), "caf-2-t");
        let long = slugify(&"word ".repeat(40));
        assert!(long.len() <= 48 && !long.ends_with('-'), "{long}");
        assert!(long.starts_with("word-word"));
        let one = slugify(&"x".repeat(200));
        assert_eq!(one.len(), 48);
    }

    #[test]
    fn request_and_input_wire_shapes() {
        let agent_id: AgentId = "6f1d3a52-8c4e-4b7a-9e21-0d5c7f3b9a10".parse().unwrap();
        let chat = SeedInput::Chat {
            agent_id,
            from_seq: Some(1),
            to_seq: None,
        };
        let json = serde_json::to_string(&chat).unwrap();
        assert_eq!(
            json,
            r#"{"chat":{"agent_id":"6f1d3a52-8c4e-4b7a-9e21-0d5c7f3b9a10","from_seq":1,"to_seq":null}}"#
        );
        assert_eq!(serde_json::from_str::<SeedInput>(&json).unwrap(), chat);
        let text = SeedInput::Text("hi".into());
        assert_eq!(serde_json::to_string(&text).unwrap(), r#"{"text":"hi"}"#);

        let opt = AnswerInput::Option("x".into());
        assert_eq!(serde_json::to_string(&opt).unwrap(), r#"{"option_id":"x"}"#);
        assert_eq!(
            serde_json::from_str::<AnswerInput>(r#"{"option_id":"x"}"#).unwrap(),
            opt
        );
        assert_eq!(
            serde_json::to_string(&AnswerInput::Skip).unwrap(),
            r#"{"skip":true}"#
        );
        assert_eq!(
            serde_json::from_str::<AnswerInput>(r#"{"skip":true}"#).unwrap(),
            AnswerInput::Skip
        );
        assert!(serde_json::from_str::<AnswerInput>(r#"{"skip":false}"#).is_err());
        assert!(serde_json::from_str::<AnswerInput>(r#"{}"#).is_err());

        assert_eq!(
            serde_json::to_string(&ReviewAction::Accept).unwrap(),
            r#""accept""#
        );
        assert_eq!(
            serde_json::to_string(&ReviewAction::Edit("t".into())).unwrap(),
            r#"{"edit":"t"}"#
        );
        assert_eq!(
            serde_json::to_string(&ReviewAction::Drop).unwrap(),
            r#""drop""#
        );

        let patch = Patch {
            title: Some("n".into()),
            ..Patch::default()
        };
        assert_eq!(serde_json::to_string(&patch).unwrap(), r#"{"title":"n"}"#);
        assert_eq!(serde_json::to_string(&Patch::default()).unwrap(), "{}");

        let req = CreateIntentRequest {
            repo_id: None,
            kind: None,
            seed: SeedInput::Text("hi".into()),
        };
        let json = serde_json::to_string(&req).unwrap();
        assert_eq!(
            serde_json::from_str::<CreateIntentRequest>(&json).unwrap(),
            req
        );
        assert_eq!(IntentFilter::default().state, None);
        assert_eq!(
            serde_json::to_string(&AgentDefaults {
                queue_limit: Some(3),
                ..Default::default()
            })
            .unwrap(),
            r#"{"queue_limit":3,"limits":{"cpu_max_percent":null,"memory_min_free_gb":null,"disk_min_free_gb":null,"tokens_per_day":null,"tokens_per_week":null,"hold_on_plan_limit":false},"program":"claude_code","programs":{"claude_code":{"model":null,"effort":null},"agy":{"model":null,"effort":null},"codex":{"model":null,"effort":null}},"isolation":{"default":"worktree","container":{"image":null,"memory_mb":4096,"cpus":2.0},"sandbox":{"default":null,"strands_box":{"policy":"scoped","tools":["git"]},"routes":[]}}}"#
        );
        // A record stored before the limits existed reads as every limit off.
        let old: AgentDefaults = serde_json::from_str(r#"{"queue_limit":3}"#).unwrap();
        assert_eq!(old.queue_limit, Some(3));
        assert_eq!(old.limits, Limits::default());
    }

    #[test]
    fn the_isolation_settings_are_the_designs_json() {
        use serde_json::json;
        let settings = IsolationSettings::default();
        assert_eq!(
            serde_json::to_value(&settings).unwrap(),
            json!({
                "default": "worktree",
                "container": {"image": null, "memory_mb": 4096, "cpus": 2.0},
                "sandbox": {"default": null, "strands_box": {"policy": "scoped", "tools": ["git"]}, "routes": []}
            })
        );
        assert_eq!(
            serde_json::from_value::<IsolationSettings>(json!({})).unwrap(),
            settings
        );
        assert_eq!(
            serde_json::from_value::<IsolationSettings>(
                json!({"container": {"image": "example/agent:2"}})
            )
            .unwrap(),
            IsolationSettings {
                default: Isolation::Worktree,
                container: ContainerSettings {
                    image: Some("example/agent:2".into()),
                    ..ContainerSettings::default()
                },
                sandbox: crate::sandbox::SandboxSettings::default(),
            }
        );
        // A member a later build adds is read past.
        let later: IsolationSettings =
            serde_json::from_value(json!({"default": "container", "sandbox": {"kind": "box"}}))
                .unwrap();
        assert_eq!(later.default, Isolation::Container);
    }

    #[test]
    fn agent_defaults_stored_before_the_isolation_read_its_defaults() {
        let d: AgentDefaults = serde_json::from_str(r#"{"queue_limit":3}"#).unwrap();
        assert_eq!(d.isolation, IsolationSettings::default());
    }

    #[test]
    fn container_settings_keep_the_designs_bounds() {
        let with = |memory_mb, cpus| ContainerSettings {
            image: None,
            memory_mb,
            cpus,
        };
        for (memory_mb, cpus) in [
            (512, 0.5),
            (65536, 64.0),
            (4096, 2.0),
            (4096, 1.5),
            (8192, 4.5),
        ] {
            assert!(with(memory_mb, cpus).is_valid(), "{memory_mb} {cpus}");
        }
        for (memory_mb, cpus) in [
            (511, 2.0),
            (65537, 2.0),
            (0, 2.0),
            (4096, 0.0),
            (4096, 0.25),
            (4096, 64.5),
            (4096, 1.2),
            (4096, -1.0),
            (4096, f32::NAN),
            (4096, f32::INFINITY),
        ] {
            assert!(!with(memory_mb, cpus).is_valid(), "{memory_mb} {cpus}");
        }
    }

    #[test]
    fn an_image_is_a_name_like_name_tag() {
        for good in [
            "smithagents-agent:1",
            "example/agent:2",
            "registry.example:5000/team/agent@sha256:0123abcd",
            "a_b.c-d",
        ] {
            assert!(is_valid_image_name(good), "{good}");
        }
        assert!(is_valid_image_name(&"a".repeat(255)));
        assert!(!is_valid_image_name(&"a".repeat(256)));
        for bad in [
            "",
            "-rm",
            "agent tag",
            "agent;rm",
            "agent$x",
            "agent\n",
            "agént",
        ] {
            assert!(!is_valid_image_name(bad), "{bad:?}");
        }
        let image = |name: &str| ContainerSettings {
            image: Some(name.into()),
            ..ContainerSettings::default()
        };
        assert!(!image("-x").is_valid());
        assert!(!image("").is_valid());
        assert!(image("example/agent:2").is_valid());
        assert_eq!(
            INVALID_ISOLATION_SETTINGS,
            "The container settings are not valid: memory is 512 to 65536 MB, CPUs 0.5 to 64, and an image is a name like name:tag."
        );
    }

    #[test]
    fn agent_defaults_carry_a_program_and_each_program_s_model_and_effort() {
        let json = serde_json::json!({
            "queue_limit": 3, "limits": {}, "program": "claude_code",
            "programs": {"claude_code": {"model": null, "effort": null},
                         "agy": {"model": "gemini-3.8-flash-medium", "effort": null},
                         "codex": {"model": null, "effort": "high"}}});
        let read: AgentDefaults = serde_json::from_value(json).unwrap();
        assert_eq!(
            read.programs.of(AgentProgram::Agy).model.as_deref(),
            Some("gemini-3.8-flash-medium")
        );
        assert_eq!(
            read.programs.of(AgentProgram::Codex).effort,
            Some(Effort::High)
        );
        assert_eq!(
            serde_json::from_value::<AgentDefaults>(serde_json::to_value(&read).unwrap()).unwrap(),
            read
        );
        // A record stored before: Claude Code, every model and effort the program's own.
        let old: AgentDefaults =
            serde_json::from_value(serde_json::json!({"queue_limit": 2})).unwrap();
        assert_eq!(
            (old.program, old.programs),
            (AgentProgram::ClaudeCode, ProgramSettings::default())
        );
    }

    #[test]
    fn an_intent_without_a_program_uses_the_default_one() {
        let mut json = serde_json::to_value(sample_intent()).unwrap();
        assert_eq!(json["program"], serde_json::Value::Null);
        json.as_object_mut().unwrap().remove("program");
        assert_eq!(
            serde_json::from_value::<Intent>(json).unwrap().program,
            None
        );
    }
}

#[cfg(test)]
mod wire_compat_tests {
    use super::*;

    #[test]
    fn old_intent_and_item_json_still_load() {
        let id = IntentId::new();
        let repo = RepoId::new();
        let item = ItemId::new();
        let old = serde_json::json!({
            "id": id, "repo_id": repo, "slug": "s", "state": "draft",
            "phase": serde_json::to_value(Phase::Review).unwrap(),
            "seed": {"source": "text", "text": "t"},
            "content": {"title": "T", "kind": "bug", "current_behavior": "", "questions": [],
                "preconditions": [], "stories": [], "depends_on": [],
                "criteria": [{"id": item, "text": "c", "status": "pending", "edited": false, "intent_ref": null}]},
            "agent_id": null, "created_at": "2026-11-26T10:00:00Z", "updated_at": "2026-11-26T10:00:00Z",
            "queued_at": null, "sent_at": null, "resolved_at": null, "last_start_error": null
        });
        let got: Intent = serde_json::from_value(old).unwrap();
        assert_eq!(got.base_branch, None);
        assert_eq!(got.origin, None);
        assert!(!got.content.criteria[0].fixed);
        let back = serde_json::to_value(&got).unwrap();
        assert!(back.get("base_branch").is_none());
        assert!(back.get("origin").is_none());
        assert!(back["content"]["criteria"][0].get("fixed").is_none());
    }
}
