//! What an approval sheet shows of the runs of a plugin's action, and what
//! it may approve. Pure and GPUI-free.
//!
//! The sheet draws copies of its runs, taken when it opens ([`Shown`]), and
//! nothing swaps them but the person asking for the new plan. A plan is read
//! into a [`PlanVm`], which says whether the app drew all of it
//! ([`PlanVm::whole`]) and whether what it drew is what is sent
//! ([`PlanVm::as_sent`]). The one rule of approving is
//! [`Shown::approvals`]: nothing is approved that was not shown exactly as
//! it is sent, and an approval names the digest of the copy shown, never
//! one read from the model afterwards.
//!
//! A plan names a credential by the header the daemon fills and the key of
//! each secret; no value of one is in a plan, and none is shown.

use chrono::FixedOffset;
use smithagents_core::action::{
    ActionRun, PlannedRequest, RequestBody, RunApproval, RunPlan, StepKind,
    MAX_CREDENTIAL_HEADER_BYTES, MAX_LINE_CHARS, MAX_SHOWN_ARG_CHARS, MAX_SHOWN_BODY_BYTES,
    MAX_SHOWN_CWD_CHARS,
};
use smithagents_core::ids::{ActionBatchId, ActionRunId};
use smithagents_core::text::keep_lines;

use crate::action_runs::ActionRunsModel;
use crate::action_runs_vm::{action_label, record_text};
use crate::intent_vm::created_text;
use crate::table_vm::web_address;
use crate::tools_vm::shown_text;

/// The most requests of a plan the sheet draws.
pub const MAX_DRAWN_REQUESTS: usize = 10;
/// The most details of a plan the sheet draws.
pub const MAX_DRAWN_DETAILS: usize = 20;
/// The most headers of one request the sheet draws.
pub const MAX_DRAWN_HEADERS: usize = 64;
/// The most characters of a header's name, and of the header a credential
/// fills.
pub const MAX_DRAWN_HEADER_NAME_CHARS: usize = MAX_CREDENTIAL_HEADER_BYTES;
/// The most secrets of one credential the sheet names.
pub const MAX_DRAWN_SECRETS: usize = 16;
/// The most characters of a secret's key.
pub const MAX_DRAWN_SECRET_KEY_CHARS: usize = 128;
/// The most characters of a request's method.
pub const MAX_DRAWN_METHOD_CHARS: usize = 16;
/// The most characters of a request's host.
pub const MAX_DRAWN_HOST_CHARS: usize = 300;
/// The most characters of a request's path.
pub const MAX_DRAWN_PATH_CHARS: usize = 4096;
/// The most characters of a body's text: what the daemon shows of a body.
pub const MAX_DRAWN_BODY_CHARS: usize = MAX_SHOWN_BODY_BYTES;
/// The most arguments of a command the sheet draws.
pub const MAX_DRAWN_ARGS: usize = smithagents_core::action::MAX_COMMAND_ARGS;
/// The most characters of a command's program.
pub const MAX_DRAWN_PROGRAM_CHARS: usize = 128;

/// Above the plan, while a run of requests awaits a decision.
pub const NOTHING_SENT_TEXT: &str = "Nothing has been sent. Approve sends the requests below exactly as planned, each with the credential it names.";
/// Above the plan, while a run of a command awaits a decision.
pub const NOTHING_RUN_TEXT: &str =
    "Nothing has been run. Approve runs the command below exactly as shown.";
/// Above a plan that is past one of the app's bounds.
pub const NOT_WHOLE_TEXT: &str =
    "This plan is larger than the app can show, so it cannot be approved here.";
/// Above a plan the daemon says cannot be shown as it is sent.
pub const NOT_AS_SENT_TEXT: &str = "Part of this plan cannot be shown as it is sent, so it cannot be approved here. Cancel it, or approve it through the API after reading it there.";
/// At the top of the sheet once a run's plan is not the one it drew.
pub const PLAN_CHANGED_TEXT: &str =
    "This plan changed while it was open. Nothing was approved. Read the new plan before you decide.";
/// The button that takes new copies.
pub const SHOW_NEW_LABEL: &str = "Show the new plan";
/// The sheet, when the model holds none of its runs any more.
pub const GONE_TEXT: &str = "These runs are not known any more. Open Changes to read them again.";
/// Under a request the daemon flags.
pub const HIDDEN_REQUEST_TEXT: &str = "Part of this request cannot be shown as it is sent: a hidden character, trimmed or cut text, or bytes that are not text. What is sent is what the plugin planned.";
/// Under a command the daemon flags.
pub const HIDDEN_COMMAND_TEXT: &str =
    "An argument or the folder holds text that cannot be shown as it is passed to the command.";
pub const COMMAND_LABEL: &str = "Command";
pub const FOLDER_LABEL: &str = "Folder";
pub const SUMMARY_LABEL: &str = "Summary";
pub const DETAILS_LABEL: &str = "Details";
pub const HISTORY_LABEL: &str = "History";
pub const CLOSE_LABEL: &str = "Close";
/// What the sheet says when an approval got no answer.
pub const APPROVAL_SILENT_TEXT: &str = "The daemon did not answer in time. The approval may still have reached it: look at the status here or in Changes before you approve anything again.";
/// What the sheet says when the run could not be read again after an
/// approval or a cancel that was refused or got no answer: it cannot tell
/// what the daemon holds, so it offers no Approve.
pub const UNSURE_TEXT: &str = "The run could not be read again, so nothing can be approved here. Open it from Changes once it is listed.";
/// What the sheet says when a cancel got no answer.
pub const CANCEL_SILENT_TEXT: &str =
    "The daemon did not answer in time. Look at the status here or in Changes.";

/// Which runs a sheet is of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SheetRuns {
    One(ActionRunId),
    Batch(ActionBatchId),
}

/// One run as the sheet drew it, and what [`plan_vm`] said of its plan when
/// the copy was taken.
#[derive(Debug, Clone, PartialEq)]
struct Drawn {
    /// Its plan was drawn: it has one, whole and as sent.
    drawn_as_sent: bool,
    /// It has a plan that is past one of the app's bounds.
    not_whole: bool,
    /// It has a plan the daemon says is not shown as it is sent.
    not_as_sent: bool,
}

/// What a sheet drew for the person: copies of its runs, taken when it opened
/// or when the person asked for the new plan. Nothing else replaces them.
#[derive(Debug, Clone, PartialEq)]
pub struct Shown {
    which: SheetRuns,
    runs: Vec<ActionRun>,
    /// One for each of `runs`, in their order.
    copies: Vec<Drawn>,
}

/// What Approve sends: built only from [`Shown::approvals`].
#[derive(Debug, Clone, PartialEq)]
pub enum Decision {
    ApproveOne {
        id: ActionRunId,
        plan_digest: String,
    },
    ApproveBatch {
        id: ActionBatchId,
        runs: Vec<RunApproval>,
    },
}

/// A plan's digest as the daemon writes one: SHA-256 in lower-case hex.
fn is_digest(text: &str) -> bool {
    text.len() == 64
        && text
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

impl Shown {
    /// Copies of the runs the model holds now: the one run, or the runs of
    /// the batch in the order the model holds them. The only way a `Shown`
    /// gets its copies.
    pub fn take(which: SheetRuns, model: &ActionRunsModel) -> Shown {
        let runs: Vec<ActionRun> = match which {
            SheetRuns::One(id) => model.run(id).cloned().into_iter().collect(),
            SheetRuns::Batch(id) => model.batch(id).into_iter().cloned().collect(),
        };
        let copies = runs
            .iter()
            .map(|run| {
                let plan = run.plan.as_ref().map(plan_vm);
                Drawn {
                    drawn_as_sent: plan.as_ref().is_some_and(|p| p.whole && p.as_sent()),
                    not_whole: plan.as_ref().is_some_and(|p| !p.whole),
                    not_as_sent: plan.as_ref().is_some_and(|p| !p.as_sent()),
                }
            })
            .collect();
        Shown {
            which,
            runs,
            copies,
        }
    }

    /// The copies, in the order they are drawn.
    pub fn runs(&self) -> &[ActionRun] {
        &self.runs
    }

    /// The model holds some copy's run with a plan digest other than the
    /// copy's: another one, none where the copy had one, or one where the
    /// copy had none (a plan that arrived after the sheet opened). What the
    /// sheet drew is not that run's plan any more. A run the model no longer
    /// holds is no change.
    pub fn changed(&self, model: &ActionRunsModel) -> bool {
        self.runs.iter().any(|copy| {
            model
                .run(copy.id)
                .is_some_and(|held| held.plan_digest != copy.plan_digest)
        })
    }

    /// Some copy was awaiting a decision and the model no longer holds its
    /// run (the runs were forgotten after a read that failed): the copy is
    /// drawn as it was, and nothing can be approved for it.
    pub fn unheld(&self, model: &ActionRunsModel) -> bool {
        self.runs
            .iter()
            .any(|copy| copy.approvable() && model.run(copy.id).is_none())
    }

    /// The copies whose run the model holds as awaiting a decision, each
    /// with what was said of its plan.
    fn awaiting<'a>(
        &'a self,
        model: &'a ActionRunsModel,
    ) -> impl Iterator<Item = (&'a ActionRun, &'a Drawn)> {
        self.runs
            .iter()
            .zip(&self.copies)
            .filter(|(copy, _)| model.run(copy.id).is_some_and(|held| held.approvable()))
    }

    /// The one rule of approving. Nothing when a plan changed
    /// ([`Self::changed`]), and nothing when a copy whose run still awaits
    /// a decision has a plan that was not drawn whole or is not shown as it
    /// is sent. Otherwise one approval for each copy whose plan was drawn
    /// and whose run the model still holds as awaiting a decision on that
    /// very plan: the run's id and the copy's digest, which is 64
    /// lower-case hex characters. In the order shown.
    pub fn approvals(&self, model: &ActionRunsModel) -> Vec<RunApproval> {
        if self.changed(model)
            || self
                .awaiting(model)
                .any(|(_, said)| said.not_whole || said.not_as_sent)
        {
            return Vec::new();
        }
        self.awaiting(model)
            .filter(|(_, said)| said.drawn_as_sent)
            .filter_map(|(copy, _)| {
                let digest = copy.plan_digest.as_ref()?;
                let held = model.run(copy.id)?;
                (held.plan_digest.as_ref() == Some(digest) && is_digest(digest)).then(|| {
                    RunApproval {
                        id: copy.id,
                        plan_digest: digest.clone(),
                    }
                })
            })
            .collect()
    }

    /// The copies' runs the model holds as open and not running.
    pub fn cancellable(&self, model: &ActionRunsModel) -> Vec<ActionRunId> {
        self.runs
            .iter()
            .filter(|copy| model.run(copy.id).is_some_and(|held| held.cancellable()))
            .map(|copy| copy.id)
            .collect()
    }

    /// What Approve sends: nothing without an approval; the one run with
    /// its copy's digest; or the batch, naming every approval in the order
    /// shown.
    pub fn decision(&self, model: &ActionRunsModel) -> Option<Decision> {
        let approvals = self.approvals(model);
        match self.which {
            SheetRuns::One(id) => approvals
                .into_iter()
                .find(|approval| approval.id == id)
                .map(|approval| Decision::ApproveOne {
                    id,
                    plan_digest: approval.plan_digest,
                }),
            SheetRuns::Batch(_) if approvals.is_empty() => None,
            SheetRuns::Batch(id) => Some(Decision::ApproveBatch {
                id,
                runs: approvals,
            }),
        }
    }
}

/// A plan as the sheet draws it.
#[derive(Debug, Clone, PartialEq)]
pub struct PlanVm {
    /// A plan of requests has one; a command has none.
    pub summary: Option<String>,
    pub details: Vec<String>,
    pub requests: Vec<RequestVm>,
    pub command: Option<CommandVm>,
    /// Everything of the plan is drawn, each text as the daemon gave it:
    /// nothing was past one of the app's bounds, and cleaning changed no
    /// text.
    pub whole: bool,
}

impl PlanVm {
    /// No request and no command of the plan is flagged by the daemon: what
    /// is shown of each is what is sent.
    pub fn as_sent(&self) -> bool {
        !self.requests.iter().any(|request| request.hidden)
            && !self.command.as_ref().is_some_and(|command| command.hidden)
    }
}

/// One request of a plan.
#[derive(Debug, Clone, PartialEq)]
pub struct RequestVm {
    /// `Request <n> of <m>`, `<m>` the plan's requests, drawn or not.
    pub heading: String,
    /// `<METHOD> <host><path>`
    pub line: String,
    /// Each `<Name>: <value>`, in the plan's order.
    pub headers: Vec<String>,
    /// The header the daemon fills and the key of each secret; never a
    /// value.
    pub credential: Option<String>,
    pub body: Option<BodyVm>,
    /// The daemon's `hidden_characters`: [`HIDDEN_REQUEST_TEXT`] is said.
    pub hidden: bool,
}

/// A request's body.
#[derive(Debug, Clone, PartialEq)]
pub struct BodyVm {
    /// `Body, <size> bytes`
    pub heading: String,
    /// The text, its line breaks kept.
    pub text: String,
    /// When the body is longer than what is shown of it: that, and its
    /// whole size.
    pub cut: Option<String>,
}

/// A plan's command line.
#[derive(Debug, Clone, PartialEq)]
pub struct CommandVm {
    pub program: String,
    /// One argument each, drawn apart.
    pub args: Vec<String>,
    pub cwd: String,
    /// The daemon's `hidden_characters`: [`HIDDEN_COMMAND_TEXT`] is said.
    pub hidden: bool,
}

/// `text` as one line of at most `max` characters; `whole` is cleared when
/// that is not `text` itself.
fn one_line(text: &str, max: usize, whole: &mut bool) -> String {
    let shown = shown_text(text, max);
    *whole &= shown == text;
    shown
}

/// The first `max` of `all`; `whole` is cleared when there are more.
fn within<'a, T>(all: &'a [T], max: usize, whole: &mut bool) -> &'a [T] {
    *whole &= all.len() <= max;
    &all[..all.len().min(max)]
}

fn body_vm(body: &RequestBody, whole: &mut bool) -> BodyVm {
    // One character past the bound is read, to know the text goes on.
    let head: String = body.text.chars().take(MAX_DRAWN_BODY_CHARS + 1).collect();
    let within_bound = head.chars().count() <= MAX_DRAWN_BODY_CHARS;
    let text: String = keep_lines(&head)
        .chars()
        .take(MAX_DRAWN_BODY_CHARS)
        .collect();
    *whole &= within_bound && text == body.text;
    let heading = match body.size {
        1 => "Body, 1 byte".to_owned(),
        size => format!("Body, {size} bytes"),
    };
    let cut = (body.size > MAX_SHOWN_BODY_BYTES as u64).then(|| {
        format!(
            "Only the first 8 KiB are shown. Approving sends all {} bytes.",
            body.size
        )
    });
    BodyVm { heading, text, cut }
}

fn request_vm(request: &PlannedRequest, n: usize, of: usize, whole: &mut bool) -> RequestVm {
    let method = one_line(&request.method, MAX_DRAWN_METHOD_CHARS, whole);
    let host = one_line(&request.host, MAX_DRAWN_HOST_CHARS, whole);
    let path = one_line(&request.path, MAX_DRAWN_PATH_CHARS, whole);
    let headers = within(&request.headers, MAX_DRAWN_HEADERS, whole)
        .iter()
        .map(|(name, value)| {
            let name = one_line(name, MAX_DRAWN_HEADER_NAME_CHARS, whole);
            let value = one_line(value, MAX_LINE_CHARS, whole);
            format!("{name}: {value}")
        })
        .collect();
    let credential = request.credential.as_ref().map(|credential| {
        let header = one_line(&credential.header, MAX_DRAWN_HEADER_NAME_CHARS, whole);
        let keys: Vec<String> = within(&credential.secrets, MAX_DRAWN_SECRETS, whole)
            .iter()
            .map(|key| one_line(key, MAX_DRAWN_SECRET_KEY_CHARS, whole))
            .collect();
        match keys.len() {
            0 => format!("{header} is filled by the daemon"),
            1 => format!(
                "{header} is filled by the daemon from the secret {}",
                keys[0]
            ),
            _ => format!(
                "{header} is filled by the daemon from the secrets {}",
                keys.join(", ")
            ),
        }
    });
    RequestVm {
        heading: format!("Request {n} of {of}"),
        line: format!("{method} {host}{path}"),
        headers,
        credential,
        body: request.body.as_ref().map(|body| body_vm(body, whole)),
        hidden: request.hidden_characters,
    }
}

/// `plan` as the sheet draws it. What is past one of the app's bounds is
/// not drawn, and [`PlanVm::whole`] says so: 10 requests; 20 details; 64
/// headers a request; a summary, a detail and a header's value 200
/// characters; a header's name and a credential's header 256; 16 secrets a
/// credential, each key 128; a method 16; a host 300; a path 4,096; a
/// body's text 8,192 characters; 64 arguments, each 512; a program 128; a
/// folder 1,024. A text that cleaning would change (a hidden character, a
/// line break outside a body, white space at an end or doubled) is drawn
/// cleaned, and the plan is not whole.
pub fn plan_vm(plan: &RunPlan) -> PlanVm {
    let mut whole = true;
    match plan {
        RunPlan::Requests {
            summary,
            details,
            requests,
        } => {
            let summary = one_line(summary, MAX_LINE_CHARS, &mut whole);
            let details = within(details, MAX_DRAWN_DETAILS, &mut whole)
                .iter()
                .map(|detail| one_line(detail, MAX_LINE_CHARS, &mut whole))
                .collect();
            let of = requests.len();
            let requests = within(requests, MAX_DRAWN_REQUESTS, &mut whole)
                .iter()
                .enumerate()
                .map(|(at, request)| request_vm(request, at + 1, of, &mut whole))
                .collect();
            PlanVm {
                summary: Some(summary),
                details,
                requests,
                command: None,
                whole,
            }
        }
        RunPlan::Command {
            program,
            args,
            cwd,
            hidden_characters,
        } => {
            let program = one_line(program, MAX_DRAWN_PROGRAM_CHARS, &mut whole);
            let args = within(args, MAX_DRAWN_ARGS, &mut whole)
                .iter()
                .map(|arg| one_line(arg, MAX_SHOWN_ARG_CHARS, &mut whole))
                .collect();
            let cwd = one_line(cwd, MAX_SHOWN_CWD_CHARS, &mut whole);
            PlanVm {
                summary: None,
                details: Vec::new(),
                requests: Vec::new(),
                command: Some(CommandVm {
                    program,
                    args,
                    cwd,
                    hidden: *hidden_characters,
                }),
                whole,
            }
        }
    }
}

/// The sheet's title: `<label>: <record>` for one copy, `<label>: <n> runs`
/// for more, the label the first copy's. Empty when the sheet holds no copy.
pub fn sheet_title(shown: &Shown) -> String {
    match shown.runs() {
        [] => String::new(),
        [run] => format!("{}: {}", action_label(run), record_text(run)),
        [first, ..] => format!("{}: {} runs", action_label(first), shown.runs().len()),
    }
}

/// The line above the plans, read from the copies whose run the model holds
/// as awaiting a decision: [`NOT_WHOLE_TEXT`] when one's plan is not whole;
/// else [`NOT_AS_SENT_TEXT`] when one's is not shown as it is sent; else
/// [`NOTHING_SENT_TEXT`] when one plans requests; else [`NOTHING_RUN_TEXT`]
/// when one plans a command; `None` when none awaits a decision.
pub fn note_text(shown: &Shown, model: &ActionRunsModel) -> Option<&'static str> {
    let awaiting: Vec<(&ActionRun, &Drawn)> = shown.awaiting(model).collect();
    if awaiting.iter().any(|(_, said)| said.not_whole) {
        Some(NOT_WHOLE_TEXT)
    } else if awaiting.iter().any(|(_, said)| said.not_as_sent) {
        Some(NOT_AS_SENT_TEXT)
    } else if awaiting
        .iter()
        .any(|(copy, _)| matches!(copy.plan, Some(RunPlan::Requests { .. })))
    {
        Some(NOTHING_SENT_TEXT)
    } else if awaiting
        .iter()
        .any(|(copy, _)| matches!(copy.plan, Some(RunPlan::Command { .. })))
    {
        Some(NOTHING_RUN_TEXT)
    } else {
        None
    }
}

/// `Plan digest <digest>`, the digest as one line; `None` for a run with
/// none.
pub fn digest_text(run: &ActionRun) -> Option<String> {
    let digest = shown_text(run.plan_digest.as_deref()?, MAX_LINE_CHARS);
    Some(format!("Plan digest {digest}"))
}

/// The run's history, a line a step: `<Kind> · <when>`, in `offset`'s zone.
pub fn history_lines(run: &ActionRun, offset: FixedOffset) -> Vec<String> {
    run.history
        .iter()
        .map(|step| {
            let kind = match step.kind {
                StepKind::Proposed => "Proposed",
                StepKind::Approved => "Approved",
                StepKind::Running => "Running",
                StepKind::Done => "Done",
                StepKind::Refused => "Refused",
                StepKind::Failed => "Failed",
                StepKind::Conflict => "Conflict",
                StepKind::Cancelled => "Cancelled",
            };
            format!("{kind} · {}", created_text(step.at, offset))
        })
        .collect()
}

/// The page the run's outcome names, when it is an address the app opens
/// ([`web_address`]) exactly as it is written; anything else is no link.
pub fn outcome_link(run: &ActionRun) -> Option<String> {
    let url = run.outcome.as_ref()?.url.as_deref()?;
    web_address(url).filter(|address| address == url)
}

/// Approve's label: `Approve`, or `Approve <n> runs` for two or more.
pub fn approve_label(runs: usize) -> String {
    match runs {
        0 | 1 => "Approve".to_owned(),
        n => format!("Approve {n} runs"),
    }
}

/// The cancel button's label. For a batch, `runs` is how many of the
/// copies' runs the model holds as open and not running
/// ([`Shown::cancellable`]); the daemon cancels every run of the batch that
/// has not started, also one the sheet does not hold.
pub fn cancel_label(which: SheetRuns, runs: usize) -> String {
    match which {
        SheetRuns::One(_) => "Cancel run".to_owned(),
        SheetRuns::Batch(_) => format!("Cancel the runs not started ({runs})"),
    }
}

/// The line under the sheet's title. `runtime` is the shown runtime's name,
/// already a name in a sentence.
pub fn on_text(runtime: &str) -> String {
    format!("Carried out by the daemon on {runtime}.")
}
