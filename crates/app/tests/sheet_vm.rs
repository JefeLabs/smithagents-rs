//! What an approval sheet shows of a run's plan and what it may approve:
//! the copies it takes, the plan as drawn, and the one rule of approving.
//! Pure.

mod common;

use chrono::FixedOffset;
use common::action_runs::{
    approved, batch_id, cancelled, conflict_awaiting, digest, done, event, failed, in_batch,
    local_command, proposed, request, run_id, running,
};
use smithagents_app::model::{Action, ShellModel};
use smithagents_app::sheet_vm::{
    approve_label, cancel_label, digest_text, history_lines, note_text, on_text, outcome_link,
    plan_vm, sheet_title, Decision, SheetRuns, Shown, APPROVAL_SILENT_TEXT, CANCEL_SILENT_TEXT,
    CLOSE_LABEL, COMMAND_LABEL, DETAILS_LABEL, FOLDER_LABEL, GONE_TEXT, HIDDEN_COMMAND_TEXT,
    HIDDEN_REQUEST_TEXT, HISTORY_LABEL, NOTHING_RUN_TEXT, NOTHING_SENT_TEXT, NOT_AS_SENT_TEXT,
    NOT_WHOLE_TEXT, PLAN_CHANGED_TEXT, SHOW_NEW_LABEL, SUMMARY_LABEL,
};
use smithagents_core::action::{
    ActionRun, Credential, PlannedRequest, RequestBody, RunApproval, RunOutcome, RunPlan, RunStep,
    StepKind,
};

/// A model that was told of `runs` once, as a command's answer tells it.
fn model_of(runs: Vec<ActionRun>) -> ShellModel {
    let mut model = ShellModel::new();
    model.apply(Action::ActionRunsUpserted(runs));
    model
}

/// `run` with the requests of its plan changed by `change`.
fn with_requests(mut run: ActionRun, change: impl FnOnce(&mut Vec<PlannedRequest>)) -> ActionRun {
    match &mut run.plan {
        Some(RunPlan::Requests { requests, .. }) => change(requests),
        other => panic!("a plan of requests, not {other:?}"),
    }
    run
}

/// `run` with its plan flagged by the daemon: what is shown of its first
/// request, or of its command, is not what is sent.
fn flagged(mut run: ActionRun) -> ActionRun {
    match &mut run.plan {
        Some(RunPlan::Requests { requests, .. }) => requests[0].hidden_characters = true,
        Some(RunPlan::Command {
            hidden_characters, ..
        }) => *hidden_characters = true,
        None => panic!("a run with a plan"),
    }
    run
}

/// Run `n`: a command that awaits a decision, as the app would hold one
/// were a command ever proposed and not approved at once.
fn command_awaiting(n: u32, record: &str) -> ActionRun {
    let mut run = local_command(n, record);
    run.awaits_decision = true;
    run.approved_by = None;
    run.approved_at = None;
    run.history.truncate(1);
    run
}

/// The plan of requests `proposed` gives, changed by `change`.
fn requests_plan(
    change: impl FnOnce(&mut String, &mut Vec<String>, &mut Vec<PlannedRequest>),
) -> RunPlan {
    let mut plan = proposed(1, "i-1").plan.unwrap();
    match &mut plan {
        RunPlan::Requests {
            summary,
            details,
            requests,
        } => change(summary, details, requests),
        RunPlan::Command { .. } => unreachable!(),
    }
    plan
}

/// The command `local_command` gives, changed by `change`.
fn command_plan(change: impl FnOnce(&mut String, &mut Vec<String>, &mut String)) -> RunPlan {
    let mut plan = local_command(2, "e-1").plan.unwrap();
    match &mut plan {
        RunPlan::Command {
            program, args, cwd, ..
        } => change(program, args, cwd),
        RunPlan::Requests { .. } => unreachable!(),
    }
    plan
}

/// One plan past each of the app's bounds in turn, with what it is past.
fn over_a_bound() -> Vec<(&'static str, RunPlan)> {
    let body = |text: String| {
        let size = text.len() as u64;
        Some(RequestBody { text, size })
    };
    vec![
        (
            "11 requests",
            requests_plan(|_, _, requests| *requests = vec![request("{}"); 11]),
        ),
        (
            "21 details",
            requests_plan(|_, details, _| *details = vec!["a detail".into(); 21]),
        ),
        (
            "65 headers",
            requests_plan(|_, _, requests| {
                requests[0].headers = vec![("X-Made-Up".into(), "1".into()); 65];
            }),
        ),
        (
            "a summary of 201 characters",
            requests_plan(|summary, _, _| *summary = "s".repeat(201)),
        ),
        (
            "a detail of 201 characters",
            requests_plan(|_, details, _| details[0] = "d".repeat(201)),
        ),
        (
            "a header's value of 201 characters",
            requests_plan(|_, _, requests| requests[0].headers[0].1 = "v".repeat(201)),
        ),
        (
            "a header's name of 257 characters",
            requests_plan(|_, _, requests| requests[0].headers[0].0 = "N".repeat(257)),
        ),
        (
            "a body text of 8,193 characters",
            requests_plan(|_, _, requests| requests[0].body = body("b".repeat(8193))),
        ),
        (
            "a header value holding U+202E",
            requests_plan(|_, _, requests| {
                requests[0].headers[0].1 = "application/\u{202e}json".into();
            }),
        ),
        (
            "a body text holding U+202E",
            requests_plan(|_, _, requests| requests[0].body = body("{\"a\":\"\u{202e}b\"}".into())),
        ),
        (
            "a body text holding a carriage return",
            requests_plan(|_, _, requests| requests[0].body = body("one\r\ntwo".into())),
        ),
        (
            "a summary with a line break",
            requests_plan(|summary, _, _| *summary = "Comment\non i-1".into()),
        ),
        (
            "a summary with a space at its end",
            requests_plan(|summary, _, _| *summary = "Comment on i-1 ".into()),
        ),
        (
            "a method of 17 characters",
            requests_plan(|_, _, requests| requests[0].method = "M".repeat(17)),
        ),
        (
            "a host of 301 characters",
            requests_plan(|_, _, requests| requests[0].host = "h".repeat(301)),
        ),
        (
            "a path of 4,097 characters",
            requests_plan(|_, _, requests| requests[0].path = format!("/{}", "p".repeat(4096))),
        ),
        (
            "a credential's header of 257 characters",
            requests_plan(|_, _, requests| {
                requests[0].credential.as_mut().unwrap().header = "H".repeat(257);
            }),
        ),
        (
            "17 secrets",
            requests_plan(|_, _, requests| {
                requests[0].credential.as_mut().unwrap().secrets = vec!["token".into(); 17];
            }),
        ),
        (
            "a secret key of 129 characters",
            requests_plan(|_, _, requests| {
                requests[0].credential.as_mut().unwrap().secrets = vec!["k".repeat(129)];
            }),
        ),
        (
            "65 arguments",
            command_plan(|_, args, _| *args = vec!["--flag".into(); 65]),
        ),
        (
            "an argument of 513 characters",
            command_plan(|_, args, _| args[0] = "a".repeat(513)),
        ),
        (
            "an argument holding U+202E",
            command_plan(|_, args, _| args[0] = "fin\u{202e}ish".into()),
        ),
        (
            "a program of 129 characters",
            command_plan(|program, _, _| *program = "w".repeat(129)),
        ),
        (
            "a folder of 1,025 characters",
            command_plan(|_, _, cwd| *cwd = format!("/{}", "f".repeat(1024))),
        ),
    ]
}

#[test]
fn approvals_name_the_digest_that_was_shown_and_nothing_once_a_plan_changed() {
    let mut model = model_of(vec![proposed(1, "i-1")]);
    let shown = Shown::take(SheetRuns::One(run_id(1)), model.action_runs());
    assert_eq!(
        shown.decision(model.action_runs()),
        Some(Decision::ApproveOne {
            id: run_id(1),
            plan_digest: digest("first")
        })
    );
    assert_eq!(
        shown.approvals(model.action_runs()),
        [RunApproval {
            id: run_id(1),
            plan_digest: "6669727374000000000000000000000000000000000000000000000000000000".into(),
        }]
    );
    assert!(!shown.changed(model.action_runs()));
    // Approved elsewhere, then a conflict with a new plan: the copy still shows the first.
    model.apply(event(1, conflict_awaiting(approved(proposed(1, "i-1")))));
    assert_eq!(
        model.action_runs().run(run_id(1)).unwrap().plan_digest,
        Some(digest("second"))
    );
    assert!(shown.changed(model.action_runs()));
    assert_eq!(shown.approvals(model.action_runs()), Vec::new());
    assert_eq!(shown.decision(model.action_runs()), None);
    // The copy is the one taken: its plan and its digest are the first's.
    assert_eq!(shown.runs(), [proposed(1, "i-1")]);
    assert_eq!(shown.runs()[0].plan_digest, Some(digest("first")));
    // It can still be cancelled.
    assert_eq!(shown.cancellable(model.action_runs()), [run_id(1)]);
    // Shown again, it approves the new plan and no other.
    let again = Shown::take(SheetRuns::One(run_id(1)), model.action_runs());
    assert!(!again.changed(model.action_runs()));
    assert_eq!(
        again.decision(model.action_runs()),
        Some(Decision::ApproveOne {
            id: run_id(1),
            plan_digest: digest("second")
        })
    );
}

#[test]
fn a_run_that_no_longer_awaits_is_left_out_and_is_no_change() {
    // Batch 7: runs 1 and 2 awaiting, run 3 failed at its first plan.
    let mut planless = failed(
        in_batch(proposed(3, "i-3"), 7),
        "the plan could not be made",
        0,
    );
    planless.plan = None;
    planless.plan_digest = None;
    let mut model = model_of(vec![
        in_batch(proposed(1, "i-1"), 7),
        in_batch(proposed(2, "i-2"), 7),
        planless,
    ]);
    let shown = Shown::take(SheetRuns::Batch(batch_id(7)), model.action_runs());
    assert_eq!(shown.runs().len(), 3);
    // In the order the model holds them: the later id first.
    assert_eq!(
        shown.runs().iter().map(|run| run.id).collect::<Vec<_>>(),
        [run_id(3), run_id(2), run_id(1)]
    );
    assert_eq!(
        shown.decision(model.action_runs()),
        Some(Decision::ApproveBatch {
            id: batch_id(7),
            runs: vec![
                RunApproval {
                    id: run_id(2),
                    plan_digest: digest("first")
                },
                RunApproval {
                    id: run_id(1),
                    plan_digest: digest("first")
                },
            ],
        })
    );
    assert_eq!(
        shown.cancellable(model.action_runs()),
        [run_id(2), run_id(1)]
    );
    model.apply(event(1, cancelled(in_batch(proposed(2, "i-2"), 7), None)));
    assert!(!shown.changed(model.action_runs()));
    assert_eq!(
        shown.decision(model.action_runs()),
        Some(Decision::ApproveBatch {
            id: batch_id(7),
            runs: vec![RunApproval {
                id: run_id(1),
                plan_digest: digest("first")
            }],
        })
    );
    assert_eq!(shown.cancellable(model.action_runs()), [run_id(1)]);
    // One run of a batch with a new plan: nothing of the batch is approved.
    model.apply(event(
        2,
        conflict_awaiting(approved(in_batch(proposed(1, "i-1"), 7))),
    ));
    assert!(shown.changed(model.action_runs()));
    assert_eq!(shown.approvals(model.action_runs()), Vec::new());
    assert_eq!(shown.decision(model.action_runs()), None);
}

#[test]
fn a_batch_approves_only_the_runs_it_drew() {
    let mut model = model_of(vec![
        in_batch(proposed(1, "i-1"), 7),
        in_batch(proposed(2, "i-2"), 7),
    ]);
    let shown = Shown::take(SheetRuns::Batch(batch_id(7)), model.action_runs());
    // A third run of the batch the model learns of after the sheet opened.
    model.apply(Action::ActionRunsUpserted(vec![in_batch(
        proposed(3, "i-3"),
        7,
    )]));
    assert_eq!(model.action_runs().batch(batch_id(7)).len(), 3);
    assert_eq!(
        shown.approvals(model.action_runs()),
        [
            RunApproval {
                id: run_id(2),
                plan_digest: digest("first")
            },
            RunApproval {
                id: run_id(1),
                plan_digest: digest("first")
            },
        ]
    );
    assert_eq!(
        shown.cancellable(model.action_runs()),
        [run_id(2), run_id(1)]
    );
}

#[test]
fn a_run_approved_elsewhere_or_not_known_any_more_approves_nothing_and_is_no_change() {
    let mut model = model_of(vec![proposed(1, "i-1")]);
    let shown = Shown::take(SheetRuns::One(run_id(1)), model.action_runs());
    // Approved by another client: the same plan, and no decision is awaited.
    model.apply(event(1, approved(proposed(1, "i-1"))));
    assert!(!shown.changed(model.action_runs()));
    assert_eq!(shown.decision(model.action_runs()), None);
    assert_eq!(note_text(&shown, model.action_runs()), None);
    assert_eq!(shown.cancellable(model.action_runs()), [run_id(1)]);
    // Running: nothing to cancel either.
    model.apply(event(2, running(approved(proposed(1, "i-1")))));
    assert_eq!(shown.cancellable(model.action_runs()), []);
    // The model dropped its runs: the copies stay, and nothing is offered.
    model.apply(Action::ActionRunsUnknown);
    assert_eq!(shown.runs().len(), 1);
    assert!(!shown.changed(model.action_runs()));
    assert_eq!(shown.approvals(model.action_runs()), Vec::new());
    assert_eq!(shown.decision(model.action_runs()), None);
    assert_eq!(shown.cancellable(model.action_runs()), []);
    assert_eq!(note_text(&shown, model.action_runs()), None);
    // A sheet opened on a run the model does not hold has no copy.
    let none = Shown::take(SheetRuns::One(run_id(9)), model.action_runs());
    assert!(none.runs().is_empty());
    assert_eq!(none.decision(model.action_runs()), None);
    assert_eq!(sheet_title(&none), "");
}

#[test]
fn a_digest_that_is_not_a_digest_approves_nothing() {
    for not_a_digest in [
        "not-a-digest".to_owned(),
        String::new(),
        // 63 and 65 characters, upper case, and a character that is not hex.
        "a".repeat(63),
        "a".repeat(65),
        "A".repeat(64),
        format!("{}g", "a".repeat(63)),
    ] {
        let mut run = proposed(1, "i-1");
        run.plan_digest = Some(not_a_digest.clone());
        let model = model_of(vec![run]);
        let shown = Shown::take(SheetRuns::One(run_id(1)), model.action_runs());
        assert!(!shown.changed(model.action_runs()));
        assert_eq!(
            shown.approvals(model.action_runs()),
            Vec::new(),
            "{not_a_digest:?}"
        );
        assert_eq!(shown.decision(model.action_runs()), None);
    }
    // No digest at all, and a digest with no plan to show: neither is approved.
    let mut no_digest = proposed(1, "i-1");
    no_digest.plan_digest = None;
    let mut no_plan = proposed(2, "i-2");
    no_plan.plan = None;
    let model = model_of(vec![no_digest, no_plan]);
    for id in [run_id(1), run_id(2)] {
        let shown = Shown::take(SheetRuns::One(id), model.action_runs());
        assert_eq!(shown.runs().len(), 1);
        assert_eq!(shown.decision(model.action_runs()), None);
    }
    // 64 lower-case hex characters are one.
    let mut run = proposed(3, "i-3");
    run.plan_digest = Some("0123456789abcdef".repeat(4));
    let model = model_of(vec![run]);
    assert_eq!(
        Shown::take(SheetRuns::One(run_id(3)), model.action_runs()).decision(model.action_runs()),
        Some(Decision::ApproveOne {
            id: run_id(3),
            plan_digest: "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef".into(),
        })
    );
}

#[test]
fn a_plan_reads_each_request_its_credential_by_key_and_its_body() {
    let plan = proposed(1, "i-1").plan.unwrap();
    let vm = plan_vm(&plan);
    assert!(vm.whole);
    assert!(vm.as_sent());
    assert_eq!(vm.summary.as_deref(), Some("Comment on i-1"));
    assert_eq!(vm.details, ["1 request"]);
    assert_eq!(vm.command, None);
    assert_eq!(vm.requests.len(), 1);
    let request = &vm.requests[0];
    assert_eq!(request.heading, "Request 1 of 1");
    assert_eq!(
        request.line,
        "POST api.example.invalid/repos/octo-org/widgets/issues/7/comments"
    );
    assert_eq!(request.headers, ["Content-Type: application/json"]);
    assert_eq!(
        request.credential.as_deref(),
        Some("Authorization is filled by the daemon from the secret token")
    );
    assert!(!request.hidden);
    let body = request.body.as_ref().unwrap();
    assert_eq!(
        (body.heading.as_str(), body.text.as_str(), &body.cut),
        ("Body, 16 bytes", "{\"body\":\"hello\"}", &None)
    );
}

#[test]
fn a_credential_names_its_header_and_each_key_and_a_request_may_have_no_body() {
    let plan = requests_plan(|_, _, requests| {
        let mut second = request("x");
        second.credential = Some(Credential {
            header: "X-Api-Key".into(),
            secrets: vec!["user".into(), "password".into()],
        });
        second.headers = vec![
            ("Accept".into(), "application/json".into()),
            ("X-Made-Up".into(), "1".into()),
        ];
        let mut third = request("line one\nline two");
        third.credential = Some(Credential {
            header: "Authorization".into(),
            secrets: Vec::new(),
        });
        let mut fourth = request("unused");
        fourth.method = "DELETE".into();
        fourth.credential = None;
        fourth.body = None;
        fourth.headers = Vec::new();
        requests.extend([second, third, fourth]);
    });
    let vm = plan_vm(&plan);
    assert!(vm.whole && vm.as_sent());
    assert_eq!(
        vm.requests
            .iter()
            .map(|request| request.heading.as_str())
            .collect::<Vec<_>>(),
        [
            "Request 1 of 4",
            "Request 2 of 4",
            "Request 3 of 4",
            "Request 4 of 4"
        ]
    );
    assert_eq!(
        vm.requests[1].credential.as_deref(),
        Some("X-Api-Key is filled by the daemon from the secrets user, password")
    );
    assert_eq!(
        vm.requests[1].headers,
        ["Accept: application/json", "X-Made-Up: 1"]
    );
    let one_byte = vm.requests[1].body.as_ref().unwrap();
    assert_eq!(one_byte.heading, "Body, 1 byte");
    assert_eq!(
        vm.requests[2].credential.as_deref(),
        Some("Authorization is filled by the daemon")
    );
    // A body keeps its line breaks.
    assert_eq!(
        vm.requests[2].body.as_ref().unwrap().text,
        "line one\nline two"
    );
    assert_eq!(
        vm.requests[3].line,
        "DELETE api.example.invalid/repos/octo-org/widgets/issues/7/comments"
    );
    assert_eq!(vm.requests[3].credential, None);
    assert_eq!(vm.requests[3].body, None);
    assert_eq!(vm.requests[3].headers, Vec::<String>::new());
}

#[test]
fn a_cut_body_keeps_its_approval_and_hidden_characters_lose_it() {
    // Run 1: a body whose text is 8,192 characters and whose size is 20,000.
    let cut = with_requests(proposed(1, "i-1"), |requests| {
        requests[0].body = Some(RequestBody {
            text: "a".repeat(8192),
            size: 20_000,
        });
    });
    // Run 2: the same plan, flagged by the daemon.
    let hidden = flagged(ActionRun {
        id: run_id(2),
        batch_id: batch_id(2),
        ..cut.clone()
    });
    // Run 3: a command that awaits a decision, flagged; run 4: one that is not.
    let hidden_command = flagged(command_awaiting(3, "e-3"));
    let command = command_awaiting(4, "e-4");
    // Batch 8: run 5 as shown as it is sent, run 6 flagged.
    let fine = in_batch(proposed(5, "i-5"), 8);
    let flagged_in_batch = flagged(in_batch(proposed(6, "i-6"), 8));
    let model = model_of(vec![
        cut.clone(),
        hidden.clone(),
        hidden_command.clone(),
        command,
        fine,
        flagged_in_batch,
    ]);
    let runs = model.action_runs();

    let vm = plan_vm(cut.plan.as_ref().unwrap());
    let body = vm.requests[0].body.as_ref().unwrap();
    assert_eq!(
        body.cut.as_deref(),
        Some("Only the first 8 KiB are shown. Approving sends all 20000 bytes.")
    );
    assert_eq!(body.heading, "Body, 20000 bytes");
    assert_eq!(body.text, "a".repeat(8192));
    assert!(vm.whole && vm.as_sent());
    let shown = Shown::take(SheetRuns::One(run_id(1)), runs);
    assert_eq!(
        shown.decision(runs),
        Some(Decision::ApproveOne {
            id: run_id(1),
            plan_digest: digest("first")
        })
    );
    assert_eq!(note_text(&shown, runs), Some(NOTHING_SENT_TEXT));

    let vm = plan_vm(hidden.plan.as_ref().unwrap());
    assert!(vm.requests[0].hidden && vm.whole && !vm.as_sent());
    let shown = Shown::take(SheetRuns::One(run_id(2)), runs);
    assert_eq!(shown.approvals(runs), Vec::new());
    assert_eq!(shown.decision(runs), None);
    assert_eq!(note_text(&shown, runs), Some(NOT_AS_SENT_TEXT));
    assert_eq!(shown.cancellable(runs), [run_id(2)]);

    // A command the daemon flags is the same.
    let vm = plan_vm(hidden_command.plan.as_ref().unwrap());
    assert!(vm.command.as_ref().unwrap().hidden && vm.whole && !vm.as_sent());
    let shown = Shown::take(SheetRuns::One(run_id(3)), runs);
    assert_eq!(shown.decision(runs), None);
    assert_eq!(note_text(&shown, runs), Some(NOT_AS_SENT_TEXT));
    assert_eq!(shown.cancellable(runs), [run_id(3)]);
    // And one it does not flag is approved as shown.
    let shown = Shown::take(SheetRuns::One(run_id(4)), runs);
    assert_eq!(
        shown.decision(runs),
        Some(Decision::ApproveOne {
            id: run_id(4),
            plan_digest: digest("local")
        })
    );
    assert_eq!(note_text(&shown, runs), Some(NOTHING_RUN_TEXT));

    // In a batch, one such run leaves the whole batch with no approval.
    let shown = Shown::take(SheetRuns::Batch(batch_id(8)), runs);
    assert_eq!(shown.runs().len(), 2);
    assert_eq!(shown.approvals(runs), Vec::new());
    assert_eq!(shown.decision(runs), None);
    assert_eq!(note_text(&shown, runs), Some(NOT_AS_SENT_TEXT));
    assert_eq!(shown.cancellable(runs), [run_id(6), run_id(5)]);
}

#[test]
fn a_flagged_run_that_awaits_no_more_holds_back_nothing_of_its_batch() {
    let mut model = model_of(vec![
        in_batch(proposed(5, "i-5"), 8),
        flagged(in_batch(proposed(6, "i-6"), 8)),
    ]);
    let shown = Shown::take(SheetRuns::Batch(batch_id(8)), model.action_runs());
    assert_eq!(shown.decision(model.action_runs()), None);
    // The flagged run is cancelled: what is left was shown as it is sent.
    model.apply(event(
        1,
        cancelled(flagged(in_batch(proposed(6, "i-6"), 8)), None),
    ));
    assert_eq!(
        shown.decision(model.action_runs()),
        Some(Decision::ApproveBatch {
            id: batch_id(8),
            runs: vec![RunApproval {
                id: run_id(5),
                plan_digest: digest("first")
            }],
        })
    );
    assert_eq!(
        note_text(&shown, model.action_runs()),
        Some(NOTHING_SENT_TEXT)
    );
}

#[test]
fn a_plan_is_drawn_whole_or_says_it_is_not() {
    for (what, plan) in over_a_bound() {
        assert!(!plan_vm(&plan).whole, "{what}");
        // Past a bound is not the daemon's flag.
        assert!(plan_vm(&plan).as_sent(), "{what}");
    }
    // At each bound a plan is whole.
    let at_the_bounds = requests_plan(|summary, details, requests| {
        *summary = "s".repeat(200);
        *details = vec!["d".repeat(200); 20];
        let mut full = request(&"b".repeat(8192));
        full.method = "M".repeat(16);
        full.host = "h".repeat(300);
        full.path = format!("/{}", "p".repeat(4095));
        full.headers = vec![("N".repeat(256), "v".repeat(200)); 64];
        full.credential = Some(Credential {
            header: "H".repeat(256),
            secrets: vec!["k".repeat(128); 16],
        });
        *requests = vec![full; 10];
    });
    let vm = plan_vm(&at_the_bounds);
    assert!(vm.whole);
    assert_eq!(
        (vm.details.len(), vm.requests.len()),
        (20, 10),
        "all of it is drawn"
    );
    assert_eq!(vm.requests[9].heading, "Request 10 of 10");
    assert_eq!(vm.requests[9].headers.len(), 64);
    let command_at_the_bounds = command_plan(|program, args, cwd| {
        *program = "w".repeat(128);
        *args = vec!["a".repeat(512); 64];
        *cwd = format!("/{}", "f".repeat(1023));
    });
    let vm = plan_vm(&command_at_the_bounds);
    assert!(vm.whole);
    assert_eq!(vm.command.unwrap().args.len(), 64);

    // What is past a bound is not drawn.
    let plans = over_a_bound();
    let plan_past = |what: &str| {
        let (_, plan) = plans.iter().find(|(name, _)| *name == what).unwrap();
        plan_vm(plan)
    };
    let eleven = plan_past("11 requests");
    assert_eq!(eleven.requests.len(), 10);
    assert_eq!(eleven.requests[9].heading, "Request 10 of 11");
    assert_eq!(plan_past("21 details").details.len(), 20);
    assert_eq!(plan_past("65 headers").requests[0].headers.len(), 64);
    assert_eq!(
        plan_past("a summary of 201 characters").summary,
        Some(format!("{}…", "s".repeat(199)))
    );
    assert_eq!(
        plan_past("a body text of 8,193 characters").requests[0]
            .body
            .as_ref()
            .unwrap()
            .text,
        "b".repeat(8192)
    );
    assert_eq!(
        plan_past("a header value holding U+202E").requests[0].headers,
        ["Content-Type: application/ json"]
    );
    assert_eq!(
        plan_past("a body text holding U+202E").requests[0]
            .body
            .as_ref()
            .unwrap()
            .text,
        "{\"a\":\" b\"}"
    );
    assert_eq!(
        plan_past("17 secrets").requests[0].credential,
        Some(format!(
            "Authorization is filled by the daemon from the secrets {}",
            vec!["token"; 16].join(", ")
        ))
    );
    let command = plan_past("65 arguments").command.unwrap();
    assert_eq!(command.args.len(), 64);
    assert_eq!(
        plan_past("an argument holding U+202E")
            .command
            .unwrap()
            .args[0],
        "fin ish"
    );

    // And such a run approves nothing, with its own sentence.
    let (_, eleven_requests) = plans
        .iter()
        .find(|(name, _)| *name == "11 requests")
        .unwrap();
    let mut large = proposed(1, "i-1");
    large.plan = Some(eleven_requests.clone());
    // Flagged too: not whole is said first.
    let mut large_and_flagged = flagged(in_batch(proposed(3, "i-3"), 7));
    large_and_flagged.plan = Some(match flagged(large.clone()).plan {
        Some(plan) => plan,
        None => unreachable!(),
    });
    let model = model_of(vec![
        large,
        in_batch(proposed(2, "i-2"), 7),
        large_and_flagged,
    ]);
    let shown = Shown::take(SheetRuns::One(run_id(1)), model.action_runs());
    assert_eq!(shown.approvals(model.action_runs()), Vec::new());
    assert_eq!(shown.decision(model.action_runs()), None);
    assert_eq!(note_text(&shown, model.action_runs()), Some(NOT_WHOLE_TEXT));
    assert_eq!(shown.cancellable(model.action_runs()), [run_id(1)]);
    // In a batch, one plan that is not whole leaves the batch with no approval.
    let shown = Shown::take(SheetRuns::Batch(batch_id(7)), model.action_runs());
    assert_eq!(shown.runs().len(), 2);
    assert_eq!(shown.decision(model.action_runs()), None);
    assert_eq!(note_text(&shown, model.action_runs()), Some(NOT_WHOLE_TEXT));
}

#[test]
fn a_command_is_read_one_argument_at_a_time() {
    let vm = plan_vm(&local_command(2, "e-1").plan.unwrap());
    assert!(vm.whole && vm.as_sent());
    assert_eq!(vm.summary, None);
    assert_eq!(vm.details, Vec::<String>::new());
    assert!(vm.requests.is_empty());
    let command = vm.command.unwrap();
    assert_eq!(command.program, "work");
    assert_eq!(command.args, ["finish", "--area", "docs", "--json"]);
    assert_eq!(command.cwd, "/path/to/project");
    assert!(!command.hidden);
    // An argument with a space in it stays one argument.
    let spaced = command_plan(|_, args, _| args[2] = "the docs".into());
    let vm = plan_vm(&spaced);
    assert!(vm.whole);
    assert_eq!(
        vm.command.unwrap().args,
        ["finish", "--area", "the docs", "--json"]
    );
}

#[test]
fn a_run_says_its_digest_its_history_and_its_outcomes_page() {
    let run = proposed(1, "i-1");
    assert_eq!(
        digest_text(&run).as_deref(),
        Some("Plan digest 6669727374000000000000000000000000000000000000000000000000000000")
    );
    let mut planless = run.clone();
    planless.plan_digest = None;
    assert_eq!(digest_text(&planless), None);

    let utc = FixedOffset::east_opt(0).unwrap();
    assert_eq!(
        history_lines(&run, utc),
        ["Proposed · Dec 2, 2026, 9:00 AM"]
    );
    let mut every = run.clone();
    every.history = [
        StepKind::Proposed,
        StepKind::Approved,
        StepKind::Running,
        StepKind::Done,
        StepKind::Refused,
        StepKind::Failed,
        StepKind::Conflict,
        StepKind::Cancelled,
    ]
    .into_iter()
    .map(|kind| RunStep {
        kind,
        at: "2026-12-02T23:30:00Z".parse().unwrap(),
    })
    .collect();
    // In the zone given: an hour east, it is the next day.
    assert_eq!(
        history_lines(&every, FixedOffset::east_opt(3600).unwrap()),
        [
            "Proposed · Dec 3, 2026, 12:30 AM",
            "Approved · Dec 3, 2026, 12:30 AM",
            "Running · Dec 3, 2026, 12:30 AM",
            "Done · Dec 3, 2026, 12:30 AM",
            "Refused · Dec 3, 2026, 12:30 AM",
            "Failed · Dec 3, 2026, 12:30 AM",
            "Conflict · Dec 3, 2026, 12:30 AM",
            "Cancelled · Dec 3, 2026, 12:30 AM",
        ]
    );

    let with_url = |url: Option<&str>| {
        let mut ended = done(running(approved(proposed(1, "i-1"))), Some("Commented"));
        ended.outcome = Some(RunOutcome {
            message: None,
            url: url.map(Into::into),
        });
        ended
    };
    assert_eq!(
        outcome_link(&with_url(Some(
            "https://example.invalid/octo-org/widgets/issues/7#c1"
        )))
        .as_deref(),
        Some("https://example.invalid/octo-org/widgets/issues/7#c1")
    );
    assert_eq!(outcome_link(&with_url(Some("javascript:alert(1)"))), None);
    assert_eq!(
        outcome_link(&with_url(Some("https://someone@example.invalid/page"))),
        None
    );
    assert_eq!(
        outcome_link(&with_url(Some("https://example.invalid/a page"))),
        None
    );
    assert_eq!(outcome_link(&with_url(None)), None);
    assert_eq!(outcome_link(&proposed(1, "i-1")), None);
}

#[test]
fn the_sheets_own_words() {
    assert_eq!(approve_label(1), "Approve");
    assert_eq!(approve_label(0), "Approve");
    assert_eq!(approve_label(2), "Approve 2 runs");
    assert_eq!(approve_label(3), "Approve 3 runs");
    assert_eq!(cancel_label(SheetRuns::One(run_id(1)), 1), "Cancel run");
    assert_eq!(cancel_label(SheetRuns::One(run_id(1)), 0), "Cancel run");
    assert_eq!(
        cancel_label(SheetRuns::Batch(batch_id(7)), 2),
        "Cancel the runs not started (2)"
    );
    assert_eq!(
        on_text("this computer"),
        "Carried out by the daemon on this computer."
    );

    let mut model = model_of(vec![
        proposed(1, "i-1"),
        in_batch(proposed(2, "i-2"), 7),
        in_batch(proposed(3, "i-3"), 7),
        in_batch(proposed(4, "i-4"), 7),
    ]);
    let one = Shown::take(SheetRuns::One(run_id(1)), model.action_runs());
    assert_eq!(sheet_title(&one), "Comment: Issue i-1");
    let batch = Shown::take(SheetRuns::Batch(batch_id(7)), model.action_runs());
    assert_eq!(sheet_title(&batch), "Comment: 3 runs");
    // A batch the model holds one run of reads as one run.
    let batch_of_one = Shown::take(SheetRuns::Batch(batch_id(1)), model.action_runs());
    assert_eq!(sheet_title(&batch_of_one), "Comment: Issue i-1");

    // The note while a run of requests awaits, and none once none does.
    assert_eq!(
        note_text(&one, model.action_runs()),
        Some(NOTHING_SENT_TEXT)
    );
    model.apply(event(1, approved(proposed(1, "i-1"))));
    assert_eq!(note_text(&one, model.action_runs()), None);
    assert_eq!(
        note_text(&batch, model.action_runs()),
        Some(NOTHING_SENT_TEXT)
    );

    assert_eq!(
        NOTHING_SENT_TEXT,
        "Nothing has been sent. Approve sends the requests below exactly as planned, each with the credential it names."
    );
    assert_eq!(
        NOTHING_RUN_TEXT,
        "Nothing has been run. Approve runs the command below exactly as shown."
    );
    assert_eq!(
        NOT_WHOLE_TEXT,
        "This plan is larger than the app can show, so it cannot be approved here."
    );
    assert_eq!(
        NOT_AS_SENT_TEXT,
        "Part of this plan cannot be shown as it is sent, so it cannot be approved here. Cancel it, or approve it through the API after reading it there."
    );
    assert_eq!(
        PLAN_CHANGED_TEXT,
        "This plan changed while it was open. Nothing was approved. Read the new plan before you decide."
    );
    assert_eq!(SHOW_NEW_LABEL, "Show the new plan");
    assert_eq!(
        GONE_TEXT,
        "These runs are not known any more. Open Changes to read them again."
    );
    assert_eq!(
        HIDDEN_REQUEST_TEXT,
        "Part of this request cannot be shown as it is sent: a hidden character, trimmed or cut text, or bytes that are not text. What is sent is what the plugin planned."
    );
    assert_eq!(
        HIDDEN_COMMAND_TEXT,
        "An argument or the folder holds text that cannot be shown as it is passed to the command."
    );
    assert_eq!(
        (
            COMMAND_LABEL,
            FOLDER_LABEL,
            SUMMARY_LABEL,
            DETAILS_LABEL,
            HISTORY_LABEL,
            CLOSE_LABEL
        ),
        ("Command", "Folder", "Summary", "Details", "History", "Close")
    );
    assert_eq!(
        APPROVAL_SILENT_TEXT,
        "The daemon did not answer in time. The approval may still have reached it: look at the status here or in Changes before you approve anything again."
    );
    assert_eq!(
        CANCEL_SILENT_TEXT,
        "The daemon did not answer in time. Look at the status here or in Changes."
    );
}

#[test]
fn a_batch_with_one_changed_run_approves_nothing_of_the_rest() {
    let mut model = model_of(vec![
        in_batch(proposed(1, "i-1"), 7),
        in_batch(proposed(2, "i-2"), 7),
    ]);
    let shown = Shown::take(SheetRuns::Batch(batch_id(7)), model.action_runs());
    assert_eq!(shown.approvals(model.action_runs()).len(), 2);
    // Run 1 gets a new plan; run 2 still awaits a decision on the plan drawn.
    model.apply(event(
        1,
        conflict_awaiting(approved(in_batch(proposed(1, "i-1"), 7))),
    ));
    let held = model.action_runs().run(run_id(2)).unwrap();
    assert!(held.approvable());
    assert_eq!(held.plan_digest, Some(digest("first")));
    assert!(shown.changed(model.action_runs()));
    assert_eq!(shown.approvals(model.action_runs()), Vec::new());
    assert_eq!(shown.decision(model.action_runs()), None);
}

#[test]
fn a_plan_that_is_not_whole_holds_back_its_batch() {
    // Run 2's plan has 11 requests, none of them flagged by the daemon.
    let mut large = in_batch(proposed(2, "i-2"), 7);
    large.plan = Some(requests_plan(|_, _, requests| {
        *requests = vec![request("{}"); 11];
    }));
    let vm = plan_vm(large.plan.as_ref().unwrap());
    assert!(!vm.whole && vm.as_sent());
    let model = model_of(vec![in_batch(proposed(1, "i-1"), 7), large]);
    let shown = Shown::take(SheetRuns::Batch(batch_id(7)), model.action_runs());
    assert_eq!(shown.runs().len(), 2);
    assert!(model.action_runs().run(run_id(1)).unwrap().approvable());
    assert_eq!(shown.approvals(model.action_runs()), Vec::new());
    assert_eq!(shown.decision(model.action_runs()), None);
    assert_eq!(note_text(&shown, model.action_runs()), Some(NOT_WHOLE_TEXT));
}

#[test]
fn a_flag_on_any_request_removes_the_approval() {
    // Two requests, and the daemon flags the second only.
    let run = with_requests(proposed(1, "i-1"), |requests| {
        let mut second = request("{\"body\":\"again\"}");
        second.hidden_characters = true;
        requests.push(second);
    });
    let vm = plan_vm(run.plan.as_ref().unwrap());
    assert!(vm.whole);
    assert!(!vm.as_sent());
    assert_eq!(vm.requests.len(), 2);
    assert!(!vm.requests[0].hidden && vm.requests[1].hidden);
    let model = model_of(vec![run]);
    let shown = Shown::take(SheetRuns::One(run_id(1)), model.action_runs());
    assert_eq!(shown.approvals(model.action_runs()), Vec::new());
    assert_eq!(shown.decision(model.action_runs()), None);
    assert_eq!(
        note_text(&shown, model.action_runs()),
        Some(NOT_AS_SENT_TEXT)
    );
}

#[test]
fn a_run_the_model_holds_with_no_digest_any_more_is_a_change() {
    let mut model = model_of(vec![proposed(1, "i-1")]);
    let shown = Shown::take(SheetRuns::One(run_id(1)), model.action_runs());
    assert!(!shown.changed(model.action_runs()));
    // A later copy of the run with no plan digest.
    let mut later = approved(proposed(1, "i-1"));
    later.awaits_decision = true;
    later.plan_digest = None;
    model.apply(event(1, later));
    assert_eq!(
        model.action_runs().run(run_id(1)).unwrap().plan_digest,
        None
    );
    assert!(shown.changed(model.action_runs()));
    assert_eq!(shown.decision(model.action_runs()), None);
}

#[test]
fn a_plan_that_arrives_after_the_sheet_opened_is_a_change() {
    let mut planless = proposed(1, "i-1");
    planless.plan = None;
    planless.plan_digest = None;
    let mut model = model_of(vec![planless]);
    let shown = Shown::take(SheetRuns::One(run_id(1)), model.action_runs());
    assert!(!shown.changed(model.action_runs()));
    // The run's plan arrives in a later copy.
    let mut later = proposed(1, "i-1");
    later.updated_at += chrono::TimeDelta::seconds(1);
    model.apply(event(1, later));
    assert!(model
        .action_runs()
        .run(run_id(1))
        .unwrap()
        .plan_digest
        .is_some());
    assert!(shown.changed(model.action_runs()));
    assert_eq!(shown.decision(model.action_runs()), None);
}
