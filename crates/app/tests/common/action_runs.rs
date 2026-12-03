//! Runs of plugins' actions for the tests, built by hand as the daemon
//! serves them: a remote run proposed on an issue and each way it goes on
//! from there, a local run of a command, and the event that announces a
//! run. Every value is made up.

use chrono::{DateTime, TimeDelta, Utc};
use smithagents_app::model::Action;
use smithagents_core::action::{
    ActionRun, Actor, Credential, PlannedRequest, RequestBody, RunOutcome, RunPlan, RunState,
    RunStep, RunTarget, StepKind,
};
use smithagents_core::event::{Event, EventKind};
use smithagents_core::ids::{ActionBatchId, ActionRunId};

/// When every run these helpers build was proposed.
pub const RUN_TIME: &str = "2026-12-02T09:00:00Z";

fn run_time() -> DateTime<Utc> {
    RUN_TIME.parse().unwrap()
}

/// Run `n`'s id: `00000000-0000-4000-8000-` and `n` as 12 digits.
pub fn run_id(n: u32) -> ActionRunId {
    format!("00000000-0000-4000-8000-{n:012}").parse().unwrap()
}

/// Batch `n`'s id: `00000000-0000-4000-9000-` and `n` as 12 digits.
pub fn batch_id(n: u32) -> ActionBatchId {
    format!("00000000-0000-4000-9000-{n:012}").parse().unwrap()
}

/// A made-up plan digest: 64 lower-case hex characters, different for
/// different tags. It is the tag's bytes in hex, filled up with zeros, so a
/// tag is at most 32 bytes and holds no NUL.
pub fn digest(tag: &str) -> String {
    assert!(
        tag.len() <= 32 && !tag.contains('\0'),
        "a tag of at most 32 bytes"
    );
    let hex: String = tag.bytes().map(|byte| format!("{byte:02x}")).collect();
    format!("{hex:0<64}")
}

/// One `POST api.example.invalid/repos/octo-org/widgets/issues/7/comments`, header
/// `Content-Type: application/json`, credential `Authorization` from `token`, body `body`.
pub fn request(body: &str) -> PlannedRequest {
    PlannedRequest {
        method: "POST".into(),
        host: "api.example.invalid".into(),
        path: "/repos/octo-org/widgets/issues/7/comments".into(),
        headers: vec![("Content-Type".into(), "application/json".into())],
        credential: Some(Credential {
            header: "Authorization".into(),
            secrets: vec!["token".into()],
        }),
        body: Some(RequestBody {
            text: body.into(),
            size: body.len() as u64,
        }),
        hidden_characters: false,
    }
}

/// Run `n`, batch `n`: GitHub's remote `comment` (label `Comment`) on the `issue` record `record`
/// (title `Issue <record>`), proposed and awaiting a decision at RUN_TIME, plan `{summary:
/// "Comment on <record>", details: ["1 request"], requests: [request("{\"body\":\"hello\"}")]}`,
/// `plan_digest: Some(digest("first"))`, `requests_sent: 0`, history `[Proposed]`.
pub fn proposed(n: u32, record: &str) -> ActionRun {
    let at = run_time();
    ActionRun {
        id: run_id(n),
        batch_id: batch_id(n),
        plugin_id: "github".into(),
        action: "comment".into(),
        label: "Comment".into(),
        effect: "remote".into(),
        resource: Some("issue".into()),
        target: Some(RunTarget {
            id: record.into(),
            title: format!("Issue {record}"),
        }),
        state: RunState::Proposed,
        awaits_decision: true,
        plan: Some(RunPlan::Requests {
            summary: format!("Comment on {record}"),
            details: vec!["1 request".into()],
            requests: vec![request("{\"body\":\"hello\"}")],
        }),
        plan_digest: Some(digest("first")),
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

/// `run` with its `proposed_at` and its `updated_at` moved by `minutes`
/// (its history's steps keep their times).
pub fn at(mut run: ActionRun, minutes: i64) -> ActionRun {
    run.proposed_at += TimeDelta::minutes(minutes);
    run.updated_at += TimeDelta::minutes(minutes);
    run
}

/// `run` as one of batch `batch`.
pub fn in_batch(mut run: ActionRun, batch: u32) -> ActionRun {
    run.batch_id = batch_id(batch);
    run
}

/// Moves `run`'s `updated_at` one second on and adds the step `kind` at
/// that time; returns the time.
fn step(run: &mut ActionRun, kind: StepKind) -> DateTime<Utc> {
    run.updated_at += TimeDelta::seconds(1);
    run.history.push(RunStep {
        kind,
        at: run.updated_at,
    });
    run.updated_at
}

/// `run` approved by the owner, one second on: it awaits no decision.
pub fn approved(mut run: ActionRun) -> ActionRun {
    let at = step(&mut run, StepKind::Approved);
    run.awaits_decision = false;
    run.approved_by = Some(Actor::User);
    run.approved_at = Some(at);
    run
}

/// `run` being carried out, one second on.
pub fn running(mut run: ActionRun) -> ActionRun {
    step(&mut run, StepKind::Running);
    run.state = RunState::Running;
    run.awaits_decision = false;
    run
}

/// `run` done, one second on, with every request of its plan handed over
/// (none for a command) and the outcome's `message`.
pub fn done(mut run: ActionRun, message: Option<&str>) -> ActionRun {
    step(&mut run, StepKind::Done);
    run.state = RunState::Done;
    run.awaits_decision = false;
    run.requests_sent = match &run.plan {
        Some(RunPlan::Requests { requests, .. }) => requests.len() as u32,
        Some(RunPlan::Command { .. }) | None => 0,
    };
    run.outcome = Some(RunOutcome {
        message: message.map(Into::into),
        url: None,
    });
    run
}

/// `run` failed with `error`, one second on, after `requests_sent`
/// requests were handed over.
pub fn failed(mut run: ActionRun, error: &str, requests_sent: u32) -> ActionRun {
    step(&mut run, StepKind::Failed);
    run.state = RunState::Failed;
    run.awaits_decision = false;
    run.error = Some(error.into());
    run.requests_sent = requests_sent;
    run
}

/// `run` refused by its plugin with `error`, one second on.
pub fn refused(mut run: ActionRun, error: &str) -> ActionRun {
    step(&mut run, StepKind::Refused);
    run.state = RunState::Refused;
    run.awaits_decision = false;
    run.error = Some(error.into());
    run
}

/// `run` cancelled, one second on; `error` when the daemon says why.
pub fn cancelled(mut run: ActionRun, error: Option<&str>) -> ActionRun {
    step(&mut run, StepKind::Cancelled);
    run.state = RunState::Cancelled;
    run.awaits_decision = false;
    run.error = error.map(Into::into);
    run
}

/// A conflict that awaits a decision: body `{"body":"changed"}`, `plan_digest: Some(digest("second"))`,
/// approval cleared, error `the plan changed since it was approved; nothing was sent: approve the new plan or cancel`.
pub fn conflict_awaiting(mut run: ActionRun) -> ActionRun {
    step(&mut run, StepKind::Conflict);
    run.state = RunState::Conflict;
    run.awaits_decision = true;
    if let Some(RunPlan::Requests { requests, .. }) = &mut run.plan {
        *requests = vec![request("{\"body\":\"changed\"}")];
    }
    run.plan_digest = Some(digest("second"));
    run.approved_by = None;
    run.approved_at = None;
    run.error = Some(
        "the plan changed since it was approved; nothing was sent: approve the new plan or cancel"
            .into(),
    );
    run
}

/// A conflict the plugin reported after a request was handed over, with
/// `error`, one second on: final, it awaits no decision.
pub fn conflict_final(mut run: ActionRun, error: &str) -> ActionRun {
    step(&mut run, StepKind::Conflict);
    run.state = RunState::Conflict;
    run.awaits_decision = false;
    run.requests_sent = 1;
    run.error = Some(error.into());
    run
}

/// Run `n`: a local action `finish` (label `Finish`) of plugin `work` on the `effort` record `record`,
/// approved at once, plan `Command { program: "work", args: ["finish", "--area", "docs", "--json"],
/// cwd: "/path/to/project", hidden_characters: false }`.
///
/// It is batch `n`, its record's title is `Effort <record>`, its digest is
/// `digest("local")`, and it is proposed and approved at RUN_TIME (history
/// `[Proposed, Approved]`): not yet running.
pub fn local_command(n: u32, record: &str) -> ActionRun {
    let at = run_time();
    ActionRun {
        plugin_id: "work".into(),
        action: "finish".into(),
        label: "Finish".into(),
        effect: "local".into(),
        resource: Some("effort".into()),
        target: Some(RunTarget {
            id: record.into(),
            title: format!("Effort {record}"),
        }),
        awaits_decision: false,
        plan: Some(RunPlan::Command {
            program: "work".into(),
            args: vec![
                "finish".into(),
                "--area".into(),
                "docs".into(),
                "--json".into(),
            ],
            cwd: "/path/to/project".into(),
            hidden_characters: false,
        }),
        plan_digest: Some(digest("local")),
        approved_by: Some(Actor::User),
        approved_at: Some(at),
        history: vec![
            RunStep {
                kind: StepKind::Proposed,
                at,
            },
            RunStep {
                kind: StepKind::Approved,
                at,
            },
        ],
        ..proposed(n, record)
    }
}

/// The daemon's `action_run_updated` event `seq` for `run`, at the run's
/// `updated_at`. As the daemon sends it, it carries no inputs.
pub fn event(seq: u64, mut run: ActionRun) -> Action {
    run.inputs = None;
    Action::Event(Event {
        seq,
        at: run.updated_at,
        kind: EventKind::ActionRunUpdated(run),
    })
}
