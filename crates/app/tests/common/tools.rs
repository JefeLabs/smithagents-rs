//! Helpers for the tests of the plugins' tools: the GitHub plugin's status as
//! the daemon serves it, built by hand (the app does not parse manifests), a
//! plugin with one right-placed tool, records and pages of them, and
//! [`FakeTools`], which records each tool command and answers it when the
//! test says so; the calls about the runs of a plugin's actions are
//! recorded apart, as [`RunCall`]s, and a record's links calls in
//! `FakeTools::link_calls`.

use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};

use chrono::{DateTime, TimeDelta, Utc};
use futures::channel::oneshot;
use futures::future::LocalBoxFuture;
use futures::FutureExt as _;
use smithagents_app::link::{IntentAnswer, LinkError, ToolCommands};
use smithagents_client::{ClientError, PluginItemsParams};
use smithagents_core::action::{
    ActionBatch, ActionInfo, ActionRun, AppliesToInfo, InputInfo, RunApproval, RunFilter,
    StartRunsRequest,
};
use smithagents_core::agent::{Agent, RepoMatch};
use smithagents_core::ids::{ActionBatchId, ActionRunId, RepoId};
use smithagents_core::intent::{Intent, RecordIntentRequest};
use smithagents_core::plugin::{
    ChildrenInfo, EnumValueInfo, FieldInfo, IconRef, ItemsPage, PluginState, PluginStatus,
    RecordLinks, ResourceItem, ResourceStatus, SettingField, SortInfo, ToolInfo, ValuesPage,
    ViewInfo,
};

/// When every record [`item`] builds was changed and stored, and when the
/// GitHub plugin's resources last synced.
pub const ITEM_TIME: &str = "2026-11-29T09:00:00Z";

fn item_time() -> DateTime<Utc> {
    ITEM_TIME.parse().unwrap()
}

/// A field of type `ty` with only its key and label: no role, neither
/// sortable nor filterable, no values, no reference.
pub fn field(key: &str, label: &str, ty: &str) -> FieldInfo {
    FieldInfo {
        key: key.into(),
        label: label.into(),
        ty: ty.into(),
        role: None,
        sortable: false,
        filterable: false,
        values: Vec::new(),
        to: None,
        parent: false,
    }
}

pub fn role(mut field: FieldInfo, role: &str) -> FieldInfo {
    field.role = Some(role.into());
    field
}

fn sortable(mut field: FieldInfo) -> FieldInfo {
    field.sortable = true;
    field
}

fn filterable(mut field: FieldInfo) -> FieldInfo {
    field.filterable = true;
    field
}

/// The `repository` field of a record under a repository: a filterable
/// reference to its parent.
fn parent_repository() -> FieldInfo {
    let mut field = filterable(role(field("repository", "Repository", "ref"), "repository"));
    field.to = Some("repository".into());
    field.parent = true;
    field
}

/// An enum's known value: (value, label, tone, category).
fn values(values: &[(&str, &str, &str, &str)]) -> Vec<EnumValueInfo> {
    values
        .iter()
        .map(|(value, label, tone, category)| EnumValueInfo {
            value: (*value).into(),
            label: (*label).into(),
            tone: Some((*tone).into()),
            category: Some((*category).into()),
        })
        .collect()
}

fn status_field(known: &[(&str, &str, &str, &str)]) -> FieldInfo {
    let mut field = filterable(role(field("status", "Status", "enum"), "status"));
    field.values = values(known);
    field
}

/// A resource whose last run, at [`ITEM_TIME`], succeeded: as the daemon
/// says it after such a run, it is due again `interval_secs` later.
pub fn resource(
    kind: &str,
    label: &str,
    shape: Option<&str>,
    interval_secs: i64,
    item_count: u64,
    fields: Vec<FieldInfo>,
) -> ResourceStatus {
    ResourceStatus {
        kind: kind.into(),
        label: label.into(),
        item_count,
        last_run_at: Some(item_time()),
        last_ok_at: Some(item_time()),
        next_due_at: Some(item_time() + TimeDelta::seconds(interval_secs)),
        last_error: None,
        syncing: false,
        shape: shape.map(str::to_owned),
        fields,
    }
}

fn newest_first() -> SortInfo {
    SortInfo {
        by: "updated_at".into(),
        dir: "desc".into(),
    }
}

fn strings(words: &[&str]) -> Vec<String> {
    words.iter().map(|w| (*w).to_owned()).collect()
}

pub fn view(
    id: &str,
    resource: &str,
    columns: &[&str],
    filters: &[&str],
    filter: Option<serde_json::Value>,
) -> ViewInfo {
    ViewInfo {
        id: id.into(),
        resource: resource.into(),
        columns: strings(columns),
        sort: newest_first(),
        filters: strings(filters),
        filter,
        children: None,
    }
}

/// A tool of `plugin`, ready, as `GET /v1/tools` lists it.
pub fn tool(
    plugin: &str,
    tool_id: &str,
    label: &str,
    icon: Option<&str>,
    placement: &str,
    view: ViewInfo,
) -> ToolInfo {
    ToolInfo {
        id: format!("{plugin}:{tool_id}"),
        plugin_id: plugin.into(),
        tool_id: tool_id.into(),
        label: label.into(),
        icon: icon.map(|name| IconRef::Name { name: name.into() }),
        placement: placement.into(),
        view,
        state: PluginState::Ready,
    }
}

/// The GitHub plugin, ready, with its icon the catalog name `github`; its
/// four resources `repository`, `branch`, `issue` and `pull_request` (each
/// record but a repository under its repository), its three views and its
/// three tools `github:pulls`, `github:issues` and `github:repos`, all in the
/// bottom pane. Every resource last synced at [`ITEM_TIME`] and is due again
/// after its interval in the plugin's manifest.
pub fn github_status() -> PluginStatus {
    let repository = resource(
        "repository",
        "Repositories",
        Some("repository"),
        3600,
        2,
        vec![
            role(field("repository", "Repository", "text"), "repository"),
            field("default_branch", "Default branch", "text"),
            sortable(field("stars", "Stars", "number")),
            filterable(field("private", "Private", "bool")),
        ],
    );
    let branch = resource(
        "branch",
        "Branches",
        Some("branch"),
        600,
        4,
        vec![
            parent_repository(),
            role(field("branch", "Branch", "text"), "branch"),
            filterable(field("protected", "Protected", "bool")),
            field("commit", "Commit", "text"),
        ],
    );
    let issue = resource(
        "issue",
        "Issues",
        Some("ticket"),
        300,
        12,
        vec![
            parent_repository(),
            role(field("reference", "Reference", "text"), "reference"),
            status_field(&[
                ("open", "Open", "ok", "todo"),
                ("completed", "Completed", "neutral", "done"),
                ("not_planned", "Not planned", "neutral", "dropped"),
            ]),
            filterable(field("author", "Author", "text")),
            filterable(field("labels", "Labels", "tags")),
            sortable(field("comments", "Comments", "number")),
            role(field("body", "Body", "text"), "body"),
            sortable(field("created_at", "Created", "datetime")),
        ],
    );
    let pull_request = resource(
        "pull_request",
        "Pull requests",
        Some("change"),
        300,
        3,
        vec![
            parent_repository(),
            role(field("reference", "Reference", "text"), "reference"),
            status_field(&[
                ("draft", "Draft", "neutral", "doing"),
                ("open", "Open", "ok", "doing"),
                ("merged", "Merged", "info", "done"),
                ("closed", "Closed", "neutral", "dropped"),
            ]),
            filterable(field("author", "Author", "text")),
            role(field("branch", "Branch", "text"), "branch"),
            role(field("base_branch", "Base branch", "text"), "base_branch"),
        ],
    );

    let issues = view(
        "issues",
        "issue",
        &[
            "reference",
            "title",
            "status",
            "author",
            "labels",
            "comments",
            "updated_at",
        ],
        &["status", "author", "labels", "repository"],
        Some(serde_json::json!({"status": ["open"]})),
    );
    let pulls = view(
        "pulls",
        "pull_request",
        &[
            "reference",
            "title",
            "status",
            "author",
            "branch",
            "updated_at",
        ],
        &["status", "author"],
        Some(serde_json::json!({"status": ["open", "draft"]})),
    );
    let mut repos = view(
        "repos",
        "repository",
        &["title", "default_branch", "stars"],
        &["private"],
        None,
    );
    // The daemon fills in the children's sort when they declare none.
    repos.children = Some(ChildrenInfo {
        resource: "branch".into(),
        columns: strings(&["title", "protected", "commit"]),
        sort: Some(newest_first()),
    });

    PluginStatus {
        id: "github".into(),
        name: "GitHub".into(),
        version: "0.1.0".into(),
        host: "dylib".into(),
        builtin: true,
        enabled: true,
        state: PluginState::Ready,
        hosts: strings(&["api.github.com"]),
        secrets: strings(&["token"]),
        settings: vec![SettingField {
            key: "repositories".into(),
            label: "Repositories (owner/name)".into(),
            kind: "list".into(),
            required: true,
        }],
        resources: vec![repository, branch, issue, pull_request],
        icon: Some(IconRef::Name {
            name: "github".into(),
        }),
        tools: vec![
            tool(
                "github",
                "pulls",
                "Pull requests",
                Some("git-pull-request"),
                "bottom",
                pulls.clone(),
            ),
            tool(
                "github",
                "issues",
                "Issues",
                Some("circle-dot"),
                "bottom",
                issues.clone(),
            ),
            tool(
                "github",
                "repos",
                "Repositories",
                Some("git-branch"),
                "bottom",
                repos.clone(),
            ),
        ],
        views: vec![issues, pulls, repos],
        not_honoured: Vec::new(),
        provides: Vec::new(),
        git_hosts: Vec::new(),
        actions: Vec::new(),
    }
}

/// The tools of [`github_status`], in the rail's order.
pub fn github_tools() -> Vec<ToolInfo> {
    github_status().tools
}

/// `status` in `state`, its tools too.
pub fn with_state(mut status: PluginStatus, state: PluginState) -> PluginStatus {
    for tool in &mut status.tools {
        tool.state = state.clone();
    }
    status.state = state;
    status
}

/// What the daemon says of the GitHub plugin when its secret `token` does
/// not resolve because the GitHub CLI is not signed in: the secrets
/// service's sentence after the key, as the daemon writes it.
pub fn needs_auth() -> PluginState {
    PluginState::NeedsAuth {
        missing: vec!["token".into()],
        message: "token: GitHub CLI is not signed in. Run: gh auth login".into(),
    }
}

/// What the daemon says of the GitHub plugin when GitHub refused its token:
/// the plugin's own call said so, and no secret is missing.
pub fn auth_rejected() -> PluginState {
    PluginState::NeedsAuth {
        missing: Vec::new(),
        message: "GitHub rejected the token".into(),
    }
}

/// The resource's last error after the run [`auth_rejected`] describes, as
/// the daemon writes the plugin's error.
pub const AUTH_REJECTED_ERROR: &str = "auth: GitHub rejected the token";

/// A plugin `notes` named `Notes`, ready, with no icon: one resource `note`
/// (no field but its title) and one tool `notes:recent`, `Recent notes`, in
/// the right pane, on the resource's default view (as the daemon makes it:
/// `title`, the declared fields, then `updated_at`; every filterable field).
pub fn right_tool_status() -> PluginStatus {
    let note = resource("note", "Notes", None, 600, 1, Vec::new());
    let recent = view("note", "note", &["title", "updated_at"], &[], None);
    PluginStatus {
        id: "notes".into(),
        name: "Notes".into(),
        version: "1.0.0".into(),
        host: "wasm".into(),
        builtin: false,
        enabled: true,
        state: PluginState::Ready,
        hosts: Vec::new(),
        secrets: Vec::new(),
        settings: Vec::new(),
        resources: vec![note],
        icon: None,
        tools: vec![tool(
            "notes",
            "recent",
            "Recent notes",
            None,
            "right",
            recent,
        )],
        views: Vec::new(),
        not_honoured: Vec::new(),
        provides: Vec::new(),
        git_hosts: Vec::new(),
        actions: Vec::new(),
    }
}

/// An action that applies to `scope` of `resources`, or to none (`None`).
fn action(
    id: &str,
    label: &str,
    effect: &str,
    applies_to: Option<(&[&str], &str)>,
    inputs: Vec<InputInfo>,
) -> ActionInfo {
    ActionInfo {
        id: id.into(),
        label: label.into(),
        effect: effect.into(),
        applies_to: applies_to.map(|(resources, scope)| AppliesToInfo {
            resources: strings(resources),
            scope: scope.into(),
        }),
        inputs,
    }
}

/// An input of type `ty`, with its key and label only.
fn input(key: &str, label: &str, ty: &str, multiline: bool, required: bool) -> InputInfo {
    InputInfo {
        key: key.into(),
        label: label.into(),
        ty: ty.into(),
        multiline,
        required,
        values: Vec::new(),
        options_from: None,
    }
}

/// [`github_status`] with five actions, in this order: `check` (`Check
/// sign-in`, remote, no applies_to); `comment` (`Comment`, remote, row,
/// issue and pull_request, input `body`: text, multiline, required,
/// `Comment`); `close` (`Close issue`, remote, row, issue); `add_labels`
/// (`Add labels`, remote, selection, issue, input `labels`: tags, required,
/// `Labels`); `refresh` (`Refresh`, local, resource, issue).
pub fn github_with_actions() -> PluginStatus {
    let mut status = github_status();
    status.actions = vec![
        action("check", "Check sign-in", "remote", None, Vec::new()),
        action(
            "comment",
            "Comment",
            "remote",
            Some((&["issue", "pull_request"], "row")),
            vec![input("body", "Comment", "text", true, true)],
        ),
        action(
            "close",
            "Close issue",
            "remote",
            Some((&["issue"], "row")),
            Vec::new(),
        ),
        action(
            "add_labels",
            "Add labels",
            "remote",
            Some((&["issue"], "selection")),
            vec![input("labels", "Labels", "tags", false, true)],
        ),
        action(
            "refresh",
            "Refresh",
            "local",
            Some((&["issue"], "resource")),
            Vec::new(),
        ),
    ];
    status
}

/// A built-in plugin `work` (`Work`), ready: resource `effort` (`Efforts`),
/// one bottom tool `work:efforts`, and three local actions on `effort`:
/// `finish` (`Finish`, row, no input), `reap` (`Reap`, row, input `force`:
/// bool, `Force`) and `retire` (`Retire`, selection, no input).
pub fn work_status() -> PluginStatus {
    let effort = resource("effort", "Efforts", None, 600, 3, Vec::new());
    let efforts = view("efforts", "effort", &["title", "updated_at"], &[], None);
    let on_effort = |scope: &'static str| Some((&["effort"][..], scope));
    PluginStatus {
        id: "work".into(),
        name: "Work".into(),
        version: "0.1.0".into(),
        host: "dylib".into(),
        builtin: true,
        enabled: true,
        state: PluginState::Ready,
        hosts: Vec::new(),
        secrets: Vec::new(),
        settings: Vec::new(),
        resources: vec![effort],
        icon: None,
        tools: vec![tool(
            "work",
            "efforts",
            "Efforts",
            None,
            "bottom",
            efforts.clone(),
        )],
        views: vec![efforts],
        not_honoured: Vec::new(),
        provides: Vec::new(),
        git_hosts: Vec::new(),
        actions: vec![
            action("finish", "Finish", "local", on_effort("row"), Vec::new()),
            action(
                "reap",
                "Reap",
                "local",
                on_effort("row"),
                vec![input("force", "Force", "bool", false, false)],
            ),
            action(
                "retire",
                "Retire",
                "local",
                on_effort("selection"),
                Vec::new(),
            ),
        ],
    }
}

/// A record with no url or version, changed and stored at [`ITEM_TIME`].
pub fn item(id: &str, title: &str, fields: serde_json::Value) -> ResourceItem {
    ResourceItem {
        id: id.into(),
        title: title.into(),
        url: None,
        updated_at: Some(item_time()),
        version: None,
        fields,
        synced_at: item_time(),
    }
}

pub fn page(items: Vec<ResourceItem>, next: Option<&str>) -> ItemsPage {
    ItemsPage {
        items,
        next: next.map(str::to_owned),
    }
}

/// One tool command, as a view sent it.
#[derive(Debug, Clone, PartialEq)]
pub enum ToolCall {
    Items {
        plugin: String,
        resource: String,
        params: PluginItemsParams,
    },
    Values {
        plugin: String,
        resource: String,
        field: String,
    },
    Icon {
        plugin: String,
        tool: String,
    },
    /// An intent asked for from a record.
    RecordIntent(RecordIntentRequest),
    /// Which source repository has a record's repository and branch.
    RepoMatch {
        repository: String,
        branch: String,
    },
    /// An agent asked for on a new branch cut from `base`.
    AgentFromBranch {
        repo_id: RepoId,
        base: String,
    },
}

/// One call about the runs of a plugin's actions, as a view sent it.
#[derive(Debug, Clone, PartialEq)]
pub enum RunCall {
    Start {
        plugin: String,
        action: String,
        request: StartRunsRequest,
    },
    Approve {
        id: ActionRunId,
        plan_digest: String,
    },
    Cancel(ActionRunId),
    ApproveBatch {
        id: ActionBatchId,
        runs: Vec<RunApproval>,
    },
    CancelBatch(ActionBatchId),
    List(RunFilter),
    Read(ActionRunId),
}

type IconReply = Result<(Vec<u8>, String), LinkError>;

/// The calls about runs of one kind that wait for an answer, oldest first.
type RunsPending<T> = RefCell<VecDeque<oneshot::Sender<Result<T, LinkError>>>>;

/// Tool commands that record each call in `calls`. An items, a values, a
/// record intent, a match or an agent call waits until the test answers it
/// ([`FakeTools::answer_items`], [`FakeTools::answer_values`],
/// [`FakeTools::answer_intent`], [`FakeTools::answer_match`],
/// [`FakeTools::answer_agent`], the oldest call first), or forever; an icon
/// call answers at once with what [`FakeTools::set_icon`] gave for its tool,
/// every time, else the daemon's `icon_not_found`. A record intent's or an
/// agent's answer reaches only the caller: the model learns of it when the
/// test dispatches `Action::IntentUpserted` or the `agent_created` event, as
/// the link would.
///
/// A call about the runs of a plugin's actions is recorded in `run_calls`,
/// never in `calls`, and waits for its kind's answer, the oldest call
/// first: a start for [`FakeTools::answer_start`]; an approval, a cancel or
/// a read of one run for [`FakeTools::answer_run`]; a batch's approval or
/// cancel for [`FakeTools::answer_batch`]; a listing for
/// [`FakeTools::answer_runs`]. The answer reaches only the caller.
///
/// A call for a record's links is recorded in `link_calls`, never in `calls`
/// (tests read `calls` by position and by `last()`), and waits for
/// [`FakeTools::answer_links`], the oldest call first.
#[derive(Default)]
pub struct FakeTools {
    pub calls: RefCell<Vec<ToolCall>>,
    /// The (plugin, resource, item) of each links call, in order.
    pub link_calls: RefCell<Vec<(String, String, String)>>,
    links: RefCell<VecDeque<oneshot::Sender<Result<RecordLinks, LinkError>>>>,
    pub run_calls: RefCell<Vec<RunCall>>,
    run_starts: RunsPending<ActionBatch>,
    run_answers: RunsPending<ActionRun>,
    run_batches: RunsPending<ActionBatch>,
    run_lists: RunsPending<Vec<ActionRun>>,
    items: RefCell<VecDeque<oneshot::Sender<Result<ItemsPage, LinkError>>>>,
    values: RefCell<VecDeque<oneshot::Sender<Result<ValuesPage, LinkError>>>>,
    intents: RefCell<VecDeque<oneshot::Sender<Result<Intent, LinkError>>>>,
    matches: RefCell<VecDeque<oneshot::Sender<Result<RepoMatch, LinkError>>>>,
    agents: RefCell<VecDeque<oneshot::Sender<Result<Agent, LinkError>>>>,
    /// By the tool's full id (`github:issues`).
    icons: RefCell<HashMap<String, IconReply>>,
}

impl FakeTools {
    /// Answers the oldest links call still waiting, as every other answer
    /// does: a call whose caller gave up (dropped its future) takes the
    /// answer and loses it.
    pub fn answer_links(&self, result: Result<RecordLinks, LinkError>) {
        let sender = self
            .links
            .borrow_mut()
            .pop_front()
            .unwrap_or_else(|| panic!("a links call waits for an answer"));
        let _ = sender.send(result);
    }

    /// The (plugin, resource, item) of each links call, in order.
    pub fn links_asked(&self) -> Vec<(String, String, String)> {
        self.link_calls.borrow().clone()
    }

    /// How many links calls wait for an answer something still waits for.
    pub fn links_awaited(&self) -> usize {
        self.links
            .borrow()
            .iter()
            .filter(|sender| !sender.is_canceled())
            .count()
    }

    /// Answers the oldest record intent call still waiting.
    pub fn answer_intent(&self, result: Result<Intent, LinkError>) {
        let sender = self
            .intents
            .borrow_mut()
            .pop_front()
            .expect("a record intent call waits for an answer");
        let _ = sender.send(result);
    }

    /// The requests of each record intent call, in order.
    pub fn record_intents(&self) -> Vec<RecordIntentRequest> {
        self.calls
            .borrow()
            .iter()
            .filter_map(|call| match call {
                ToolCall::RecordIntent(request) => Some(request.clone()),
                _ => None,
            })
            .collect()
    }

    /// Answers the oldest match call still waiting.
    pub fn answer_match(&self, result: Result<RepoMatch, LinkError>) {
        let sender = self
            .matches
            .borrow_mut()
            .pop_front()
            .expect("a match call waits for an answer");
        let _ = sender.send(result);
    }

    /// Answers the oldest agent call still waiting.
    pub fn answer_agent(&self, result: Result<Agent, LinkError>) {
        let sender = self
            .agents
            .borrow_mut()
            .pop_front()
            .expect("an agent call waits for an answer");
        let _ = sender.send(result);
    }

    /// The repository and the base of each agent call, in order.
    pub fn agent_starts(&self) -> Vec<(RepoId, String)> {
        self.calls
            .borrow()
            .iter()
            .filter_map(|call| match call {
                ToolCall::AgentFromBranch { repo_id, base } => Some((*repo_id, base.clone())),
                _ => None,
            })
            .collect()
    }

    /// Answers the oldest items call still waiting.
    pub fn answer_items(&self, result: Result<ItemsPage, LinkError>) {
        let sender = self
            .items
            .borrow_mut()
            .pop_front()
            .expect("an items call waits for an answer");
        let _ = sender.send(result);
    }

    /// Answers the oldest values call still waiting.
    pub fn answer_values(&self, result: Result<ValuesPage, LinkError>) {
        let sender = self
            .values
            .borrow_mut()
            .pop_front()
            .expect("a values call waits for an answer");
        let _ = sender.send(result);
    }

    /// How many values calls wait for an answer that something still
    /// waits for: a call whose asker was dropped is not counted.
    pub fn values_awaited(&self) -> usize {
        self.values
            .borrow()
            .iter()
            .filter(|sender| !sender.is_canceled())
            .count()
    }

    /// What every icon call for the tool `tool_id` (its full id,
    /// `<plugin>:<tool>`) answers.
    pub fn set_icon(&self, tool_id: &str, result: IconReply) {
        self.icons.borrow_mut().insert(tool_id.to_owned(), result);
    }

    /// The resource and the params of each items call, in order.
    pub fn items_params(&self) -> Vec<(String, PluginItemsParams)> {
        self.calls
            .borrow()
            .iter()
            .filter_map(|call| match call {
                ToolCall::Items {
                    resource, params, ..
                } => Some((resource.clone(), params.clone())),
                _ => None,
            })
            .collect()
    }

    /// Answers the oldest start still waiting.
    pub fn answer_start(&self, result: Result<ActionBatch, LinkError>) {
        let sender = self
            .run_starts
            .borrow_mut()
            .pop_front()
            .expect("a start waits for an answer");
        let _ = sender.send(result);
    }

    /// Answers the oldest approval, cancel or read of one run still
    /// waiting.
    pub fn answer_run(&self, result: Result<ActionRun, LinkError>) {
        let sender = self
            .run_answers
            .borrow_mut()
            .pop_front()
            .expect("an approval, a cancel or a read of a run waits for an answer");
        let _ = sender.send(result);
    }

    /// Answers the oldest approval or cancel of a batch still waiting.
    pub fn answer_batch(&self, result: Result<ActionBatch, LinkError>) {
        let sender = self
            .run_batches
            .borrow_mut()
            .pop_front()
            .expect("an approval or a cancel of a batch waits for an answer");
        let _ = sender.send(result);
    }

    /// Answers the oldest listing of runs still waiting.
    pub fn answer_runs(&self, result: Result<Vec<ActionRun>, LinkError>) {
        let sender = self
            .run_lists
            .borrow_mut()
            .pop_front()
            .expect("a listing of runs waits for an answer");
        let _ = sender.send(result);
    }

    /// How many listings of runs wait for an answer that something still
    /// waits for: a call whose asker was dropped is not counted.
    pub fn runs_awaited(&self) -> usize {
        self.run_lists
            .borrow()
            .iter()
            .filter(|sender| !sender.is_canceled())
            .count()
    }

    /// Every call about runs but the listings and the reads of one run, in
    /// order: what was sent to start, approve or cancel.
    pub fn sent(&self) -> Vec<RunCall> {
        self.run_calls
            .borrow()
            .iter()
            .filter(|call| !matches!(call, RunCall::List(_) | RunCall::Read(_)))
            .cloned()
            .collect()
    }

    /// The daemon's refusal with this status, code and message.
    pub fn api_error(status: u16, code: &str, message: &str) -> LinkError {
        LinkError::Client(ClientError::Api {
            status,
            code: code.to_owned(),
            message: message.to_owned(),
        })
    }
}

/// `error` once more, for a reply given more than once. Only the errors a
/// test can build are copied: the daemon's refusals and the link's own.
fn again(error: &LinkError) -> LinkError {
    match error {
        LinkError::NotConnected => LinkError::NotConnected,
        LinkError::Stopped => LinkError::Stopped,
        LinkError::Client(ClientError::Api {
            status,
            code,
            message,
        }) => FakeTools::api_error(*status, code, message),
        other => panic!("FakeTools cannot answer {other:?} twice"),
    }
}

/// A call that waits on `pending` until the test answers it.
fn waiting<T: 'static>(
    pending: &RefCell<VecDeque<oneshot::Sender<Result<T, LinkError>>>>,
) -> LocalBoxFuture<'static, Result<T, LinkError>> {
    let (tx, rx) = oneshot::channel();
    pending.borrow_mut().push_back(tx);
    async move { rx.await.unwrap_or(Err(LinkError::Stopped)) }.boxed_local()
}

impl ToolCommands for FakeTools {
    fn plugin_items(
        &self,
        plugin: &str,
        resource: &str,
        params: PluginItemsParams,
    ) -> LocalBoxFuture<'static, Result<ItemsPage, LinkError>> {
        self.calls.borrow_mut().push(ToolCall::Items {
            plugin: plugin.to_owned(),
            resource: resource.to_owned(),
            params,
        });
        waiting(&self.items)
    }

    fn plugin_values(
        &self,
        plugin: &str,
        resource: &str,
        field: &str,
    ) -> LocalBoxFuture<'static, Result<ValuesPage, LinkError>> {
        self.calls.borrow_mut().push(ToolCall::Values {
            plugin: plugin.to_owned(),
            resource: resource.to_owned(),
            field: field.to_owned(),
        });
        waiting(&self.values)
    }

    fn tool_icon(
        &self,
        plugin: &str,
        tool: &str,
    ) -> LocalBoxFuture<'static, Result<(Vec<u8>, String), LinkError>> {
        self.calls.borrow_mut().push(ToolCall::Icon {
            plugin: plugin.to_owned(),
            tool: tool.to_owned(),
        });
        let reply = match self.icons.borrow().get(&format!("{plugin}:{tool}")) {
            Some(Ok(icon)) => Ok(icon.clone()),
            Some(Err(error)) => Err(again(error)),
            None => Err(Self::api_error(
                404,
                "icon_not_found",
                "this icon is not a file the daemon serves",
            )),
        };
        async move { reply }.boxed_local()
    }

    fn record_intent(&self, request: RecordIntentRequest) -> IntentAnswer {
        self.calls
            .borrow_mut()
            .push(ToolCall::RecordIntent(request));
        waiting(&self.intents)
    }

    fn repo_match(
        &self,
        repository: &str,
        branch: &str,
    ) -> LocalBoxFuture<'static, Result<RepoMatch, LinkError>> {
        self.calls.borrow_mut().push(ToolCall::RepoMatch {
            repository: repository.to_owned(),
            branch: branch.to_owned(),
        });
        waiting(&self.matches)
    }

    fn record_links(
        &self,
        plugin: &str,
        resource: &str,
        item: &str,
    ) -> LocalBoxFuture<'static, Result<RecordLinks, LinkError>> {
        self.link_calls.borrow_mut().push((
            plugin.to_owned(),
            resource.to_owned(),
            item.to_owned(),
        ));
        waiting(&self.links)
    }

    fn create_agent_from_branch(
        &self,
        repo_id: RepoId,
        base: &str,
    ) -> LocalBoxFuture<'static, Result<Agent, LinkError>> {
        self.calls.borrow_mut().push(ToolCall::AgentFromBranch {
            repo_id,
            base: base.to_owned(),
        });
        waiting(&self.agents)
    }

    fn start_action_runs(
        &self,
        plugin: &str,
        action: &str,
        request: StartRunsRequest,
    ) -> LocalBoxFuture<'static, Result<ActionBatch, LinkError>> {
        self.run_calls.borrow_mut().push(RunCall::Start {
            plugin: plugin.to_owned(),
            action: action.to_owned(),
            request,
        });
        waiting(&self.run_starts)
    }

    fn approve_action_run(
        &self,
        id: ActionRunId,
        plan_digest: &str,
    ) -> LocalBoxFuture<'static, Result<ActionRun, LinkError>> {
        self.run_calls.borrow_mut().push(RunCall::Approve {
            id,
            plan_digest: plan_digest.to_owned(),
        });
        waiting(&self.run_answers)
    }

    fn cancel_action_run(
        &self,
        id: ActionRunId,
    ) -> LocalBoxFuture<'static, Result<ActionRun, LinkError>> {
        self.run_calls.borrow_mut().push(RunCall::Cancel(id));
        waiting(&self.run_answers)
    }

    fn approve_action_batch(
        &self,
        id: ActionBatchId,
        runs: Vec<RunApproval>,
    ) -> LocalBoxFuture<'static, Result<ActionBatch, LinkError>> {
        self.run_calls
            .borrow_mut()
            .push(RunCall::ApproveBatch { id, runs });
        waiting(&self.run_batches)
    }

    fn cancel_action_batch(
        &self,
        id: ActionBatchId,
    ) -> LocalBoxFuture<'static, Result<ActionBatch, LinkError>> {
        self.run_calls.borrow_mut().push(RunCall::CancelBatch(id));
        waiting(&self.run_batches)
    }

    fn action_runs(
        &self,
        filter: RunFilter,
    ) -> LocalBoxFuture<'static, Result<Vec<ActionRun>, LinkError>> {
        self.run_calls.borrow_mut().push(RunCall::List(filter));
        waiting(&self.run_lists)
    }

    fn action_run(&self, id: ActionRunId) -> LocalBoxFuture<'static, Result<ActionRun, LinkError>> {
        self.run_calls.borrow_mut().push(RunCall::Read(id));
        waiting(&self.run_answers)
    }
}
