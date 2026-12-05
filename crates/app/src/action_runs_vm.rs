//! What a run of a plugin's action says: its status, its row in Changes, its
//! notice, and the sentence for a run that may have done something. Pure and
//! GPUI-free.
//!
//! Every sentence about a run's ending is the daemon's, shown whole through
//! [`shown_text`] (one line, cut only at the daemon's own bound). What this
//! module adds is fixed text: a status, a label, and what to do after a run
//! handed something over.

use chrono::{DateTime, Utc};
use smithagents_core::action::{ActionRun, RunPlan, RunState, StepKind, MAX_LINE_CHARS};
use smithagents_core::ids::{ActionBatchId, ActionRunId};

use crate::action_runs::{ActionRunsModel, NewsKind, RunNews};
use crate::intent_vm::age_text;
use crate::model::ShellModel;
use crate::plugins_model::PluginsModel;
use crate::tools_vm::{plugin_name, shown_text, MAX_SHOWN_LABEL_CHARS, MAX_SHOWN_MESSAGE_CHARS};

/// The label of the rail's button for the runs.
pub const CHANGES_LABEL: &str = "Changes";
/// A row's button while its run awaits a decision.
pub const REVIEW_LABEL: &str = "Review…";
/// A row's button for any other run.
pub const DETAILS_LABEL: &str = "Details…";
/// The button that reads the next page of older runs.
pub const SHOW_OLDER_LABEL: &str = "Show older";
/// Changes, when the daemon holds no run.
pub const NO_RUNS_TEXT: &str = "No runs yet.";
/// Changes, when the runs could not be read; the reason follows.
pub const RUNS_UNREAD_TEXT: &str = "The runs could not be read: ";
/// What a run on no record is on, when it belongs to a resource.
pub const RESOURCE_TEXT: &str = "the whole list";
/// What a run on no record is on, when it belongs to no resource.
pub const PLUGIN_TEXT: &str = "the plugin";
/// Between two sentences when the first does not end one itself.
pub const SENTENCE_BREAK: &str = ". ";

/// Where a run stands, as a person is told.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunStatus {
    /// Proposed, and the owner has not decided.
    AwaitingApproval,
    /// Approved, and waiting for one of its plugin's places to run.
    ApprovedWaiting,
    Running,
    Done,
    Refused,
    Failed,
    /// The plan changed after the approval: nothing was sent, and the new
    /// plan awaits a decision.
    PlanChanged,
    /// The plugin reported a conflict after something was handed over.
    Conflict,
    Cancelled,
}

impl RunStatus {
    /// The status of `run`.
    pub fn of(run: &ActionRun) -> RunStatus {
        match run.state {
            RunState::Proposed if run.awaits_decision => RunStatus::AwaitingApproval,
            RunState::Proposed => RunStatus::ApprovedWaiting,
            RunState::Conflict if run.awaits_decision => RunStatus::PlanChanged,
            RunState::Conflict => RunStatus::Conflict,
            RunState::Running => RunStatus::Running,
            RunState::Done => RunStatus::Done,
            RunState::Refused => RunStatus::Refused,
            RunState::Failed => RunStatus::Failed,
            RunState::Cancelled => RunStatus::Cancelled,
        }
    }

    pub fn text(self) -> &'static str {
        match self {
            RunStatus::AwaitingApproval => "Awaiting your approval",
            RunStatus::ApprovedWaiting => "Approved, waiting",
            RunStatus::Running => "Running",
            RunStatus::Done => "Done",
            RunStatus::Refused => "Refused",
            RunStatus::Failed => "Failed",
            RunStatus::PlanChanged => "Plan changed: awaiting your approval",
            RunStatus::Conflict => "Conflict",
            RunStatus::Cancelled => "Cancelled",
        }
    }

    /// The theme token the status is drawn in.
    pub fn token(self) -> &'static str {
        match self {
            RunStatus::AwaitingApproval | RunStatus::PlanChanged => "status-warn",
            RunStatus::ApprovedWaiting | RunStatus::Running => "status-info",
            RunStatus::Done => "status-ok",
            RunStatus::Refused | RunStatus::Failed | RunStatus::Conflict => "status-error",
            RunStatus::Cancelled => "muted-foreground",
        }
    }
}

/// The action's label as a line of at most 128 characters, else its id.
pub fn action_label(run: &ActionRun) -> String {
    let label = shown_text(&run.label, MAX_SHOWN_LABEL_CHARS);
    if label.is_empty() {
        shown_text(&run.action, MAX_SHOWN_LABEL_CHARS)
    } else {
        label
    }
}

/// What the run is on: its record's title, else the record's id (each at
/// most 200 characters), else what a run on no record is on.
pub fn record_text(run: &ActionRun) -> String {
    match &run.target {
        Some(target) => {
            let title = shown_text(&target.title, MAX_LINE_CHARS);
            if title.is_empty() {
                shown_text(&target.id, MAX_LINE_CHARS)
            } else {
                title
            }
        }
        None if run.resource.is_some() => RESOURCE_TEXT.to_owned(),
        None => PLUGIN_TEXT.to_owned(),
    }
}

/// What the daemon says of how the run went: its error, else its outcome's
/// message, as given (one line, at most 1,024 characters).
pub fn says(run: &ActionRun) -> Option<String> {
    let given = run
        .error
        .as_deref()
        .or_else(|| run.outcome.as_ref().and_then(|o| o.message.as_deref()))?;
    let shown = shown_text(given, MAX_SHOWN_MESSAGE_CHARS);
    (!shown.is_empty()).then_some(shown)
}

/// For a run that ended any way but `done` after something was handed over:
/// what went, and to look first. `None` for a run that is open, is done, has
/// no plan, or sent nothing.
pub fn handed_over_text(run: &ActionRun) -> Option<String> {
    if run.is_open() || run.state == RunState::Done {
        return None;
    }
    match run.plan.as_ref()? {
        RunPlan::Requests { requests, .. } if run.requests_sent > 0 => {
            let total = requests.len();
            let (count, verb) = if total == 1 {
                ("request", "was")
            } else {
                ("requests", "were")
            };
            Some(format!(
                "{} of {total} {count} {verb} handed to the service. \
                 Look at the service before you start this action again.",
                run.requests_sent
            ))
        }
        RunPlan::Command { .. }
            if run
                .history
                .iter()
                .any(|step| step.kind == StepKind::Running) =>
        {
            Some(
                "The command was started. \
                 Look at what it did before you start this action again."
                    .to_owned(),
            )
        }
        _ => None,
    }
}

/// [`says`], then [`handed_over_text`]: joined by one space when the first
/// ends a sentence itself (in `.`, `…`, `?` or `!`), by [`SENTENCE_BREAK`]
/// when it does not. The one place the two are joined.
pub fn said(run: &ActionRun) -> Option<String> {
    match (says(run), handed_over_text(run)) {
        (Some(said), Some(handed)) if said.ends_with(['.', '…', '?', '!']) => {
            Some(format!("{said} {handed}"))
        }
        (Some(said), Some(handed)) => Some(format!("{said}{SENTENCE_BREAK}{handed}")),
        (said, handed) => said.or(handed),
    }
}

/// One run's row in Changes.
#[derive(Debug, Clone, PartialEq)]
pub struct RunRowVm {
    pub id: ActionRunId,
    pub status: RunStatus,
    pub action: String,
    pub record: String,
    pub plugin: String,
    pub age: String,
    /// [`said`]; empty when the run has nothing to say yet.
    pub says: String,
    /// [`REVIEW_LABEL`] while the run awaits a decision, else
    /// [`DETAILS_LABEL`].
    pub open_label: &'static str,
    /// While the run awaits a decision and its batch holds two or more such
    /// runs: the batch and how many.
    pub review_all: Option<(ActionBatchId, usize)>,
}

impl RunRowVm {
    /// `<status>: <action> on <record>, <plugin>, <age>`
    pub fn accessible_label(&self) -> String {
        format!(
            "{}: {} on {}, {}, {}",
            self.status.text(),
            self.action,
            self.record,
            self.plugin,
            self.age
        )
    }
}

/// The rows of the runs the model holds, newest proposal first.
pub fn run_rows(model: &ShellModel, now: DateTime<Utc>) -> Vec<RunRowVm> {
    run_rows_for(model.action_runs(), model.plugins(), now)
}

/// The rows of `runs` using `plugins` for plugin display names.
pub fn run_rows_for(
    runs: &ActionRunsModel,
    plugins: &PluginsModel,
    now: DateTime<Utc>,
) -> Vec<RunRowVm> {
    runs.runs()
        .iter()
        .map(|run| {
            let approvable = run.approvable();
            let review_all = if approvable {
                let waiting = runs
                    .batch(run.batch_id)
                    .iter()
                    .filter(|other| other.approvable())
                    .count();
                (waiting >= 2).then_some((run.batch_id, waiting))
            } else {
                None
            };
            RunRowVm {
                id: run.id,
                status: RunStatus::of(run),
                action: action_label(run),
                record: record_text(run),
                plugin: plugin_name(plugins, &run.plugin_id),
                age: age_text(run.proposed_at, now),
                says: said(run).unwrap_or_default(),
                open_label: if approvable {
                    REVIEW_LABEL
                } else {
                    DETAILS_LABEL
                },
                review_all,
            }
        })
        .collect()
}

/// A window notice for a run: a title and a text, and whether it is an error.
#[derive(Debug, Clone, PartialEq)]
pub struct RunNotice {
    pub title: String,
    pub text: String,
    pub error: bool,
}

/// The notice for `run` as it is, for news of kind `kind`. `None` for an
/// ending of a run that is still open, and for a cancel with no error (the
/// one the person pressed).
pub fn run_notice(run: &ActionRun, kind: NewsKind) -> Option<RunNotice> {
    let label = action_label(run);
    let title = match kind {
        NewsKind::PlanChanged => format!("{label}: the plan changed"),
        NewsKind::Ended => {
            if run.is_open() {
                return None;
            }
            match run.state {
                RunState::Done => format!("{label} is done"),
                RunState::Failed => format!("{label} failed"),
                RunState::Refused => format!("{label} was refused"),
                RunState::Conflict => format!("{label} met a conflict"),
                RunState::Cancelled if run.error.is_none() => return None,
                RunState::Cancelled => format!("{label} was cancelled"),
                RunState::Proposed | RunState::Running => return None,
            }
        }
    };
    let record = record_text(run);
    let text = match said(run) {
        Some(said) => format!("{record}: {said}"),
        None => record,
    };
    Some(RunNotice {
        title,
        text,
        error: run.state != RunState::Done,
    })
}

/// [`run_notice`] of the run the model holds; `None` when it holds none.
pub fn notice(news: &RunNews, runs: &ActionRunsModel) -> Option<RunNotice> {
    run_notice(runs.run(news.run)?, news.kind)
}

/// How many `done` notices of one batch are shown one by one; the rest are
/// one count.
pub const MAX_DONE_NOTICES: usize = 5;

/// The one notice for the `done` runs of a batch past
/// [`MAX_DONE_NOTICES`]: `and <n> more, in Changes`.
pub fn more_done_text(more: usize) -> String {
    format!("and {more} more, in Changes")
}

/// The title of that notice: `<label> is done`, as a run's own.
pub fn more_done_title(label: &str) -> String {
    format!("{label} is done")
}

/// The rail button's label: the count of runs awaiting a decision.
pub fn changes_button_label(awaiting: usize) -> String {
    if awaiting == 0 {
        CHANGES_LABEL.to_owned()
    } else {
        format!("{CHANGES_LABEL} ({awaiting} awaiting your approval)")
    }
}

/// The line under Changes' title. `runtime` is the shown runtime's name,
/// already a name in a sentence.
pub fn changes_of_text(runtime: &str) -> String {
    format!("Runs of plugin actions, carried out by the daemon on {runtime}.")
}

/// The button that reviews every run of a batch at once.
pub fn review_all_label(count: usize) -> String {
    format!("Review all {count}…")
}
