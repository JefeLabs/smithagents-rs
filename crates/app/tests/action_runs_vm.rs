//! What a run of a plugin's action says: its status, its row, its notice and
//! the sentence for a run that handed something over. Pure.

mod common;

use chrono::{DateTime, TimeDelta, Utc};
use common::action_runs::{
    approved, at, batch_id, cancelled, conflict_awaiting, conflict_final, done, event, failed,
    in_batch, local_command, proposed, refused, run_id, running, RUN_TIME,
};
use common::tools::github_status;
use smithagents_app::action_runs::NewsKind;
use smithagents_app::action_runs_vm::{
    action_label, changes_button_label, changes_of_text, handed_over_text, notice, record_text,
    run_notice, run_rows, said, says, RunNotice, RunStatus, DETAILS_LABEL, NO_RUNS_TEXT,
    PLUGIN_TEXT, RESOURCE_TEXT, REVIEW_LABEL, RUNS_UNREAD_TEXT, SENTENCE_BREAK, SHOW_OLDER_LABEL,
};
use smithagents_app::model::{Action, ShellModel};
use smithagents_core::action::ActionRun;

fn run_time() -> DateTime<Utc> {
    RUN_TIME.parse().unwrap()
}

/// A model holding the GitHub plugin and `runs`, as the load at connect
/// leaves it.
fn model_with(runs: Vec<ActionRun>) -> ShellModel {
    let mut model = ShellModel::new();
    let status = github_status();
    let tools = status.tools.clone();
    model.apply(Action::PluginsLoaded {
        plugins: vec![status],
        tools,
    });
    model.apply(Action::ActionRunsLoaded {
        newest: runs,
        awaiting: Vec::new(),
    });
    model
}

/// The one piece of news `model` holds, as a notice.
fn only_notice(model: &ShellModel) -> Option<RunNotice> {
    let news = model.action_runs().news();
    assert_eq!(news.len(), 1, "{news:?}");
    notice(&news[0], model.action_runs())
}

#[test]
fn awaiting_your_approval_is_told_apart_from_approved_and_waiting() {
    let waits = proposed(1, "i-1");
    assert_eq!(RunStatus::of(&waits).text(), "Awaiting your approval");
    assert_eq!(
        RunStatus::of(&approved(waits.clone())).text(),
        "Approved, waiting"
    );
    assert_eq!(
        RunStatus::of(&conflict_awaiting(approved(waits.clone()))).text(),
        "Plan changed: awaiting your approval"
    );
    assert_eq!(
        RunStatus::of(&conflict_final(
            running(approved(waits.clone())),
            "the issue changed"
        )),
        RunStatus::Conflict
    );
    assert_eq!(
        RunStatus::of(&running(approved(waits.clone()))).text(),
        "Running"
    );
    assert_eq!(
        RunStatus::of(&done(running(approved(waits.clone())), None)).text(),
        "Done"
    );
    assert_eq!(
        RunStatus::of(&refused(waits.clone(), "no")).text(),
        "Refused"
    );
    assert_eq!(
        RunStatus::of(&failed(waits.clone(), "no", 0)).text(),
        "Failed"
    );
    assert_eq!(RunStatus::of(&cancelled(waits, None)).text(), "Cancelled");
}

#[test]
fn a_status_has_the_token_the_design_gives_it() {
    let tokens = [
        (RunStatus::AwaitingApproval, "status-warn"),
        (RunStatus::PlanChanged, "status-warn"),
        (RunStatus::ApprovedWaiting, "status-info"),
        (RunStatus::Running, "status-info"),
        (RunStatus::Done, "status-ok"),
        (RunStatus::Refused, "status-error"),
        (RunStatus::Failed, "status-error"),
        (RunStatus::Conflict, "status-error"),
        (RunStatus::Cancelled, "muted-foreground"),
    ];
    for (status, token) in tokens {
        assert_eq!(status.token(), token, "{status:?}");
    }
}

#[test]
fn every_ending_says_the_daemons_sentence_as_it_gave_it() {
    for sentence in [
        "request 1 of 1 got no answer (timeout); it may have reached the service",
        "the daemon stopped while it ran; up to 1 of 1 requests had been handed to the service",
        "not approved within 24 hours; nothing was sent",
        "the plan changed since it was approved; nothing was sent: approve the new plan or cancel",
    ] {
        assert_eq!(
            says(&failed(proposed(1, "i-1"), sentence, 0)).as_deref(),
            Some(sentence)
        );
    }
    assert_eq!(
        says(&done(proposed(1, "i-1"), Some("Commented on #7"))).as_deref(),
        Some("Commented on #7")
    );
    assert_eq!(says(&proposed(1, "i-1")), None);
    // The error wins over an outcome's message.
    let mut both = done(proposed(1, "i-1"), Some("Commented on #7"));
    both.error = Some("the daemon's own sentence".into());
    assert_eq!(says(&both).as_deref(), Some("the daemon's own sentence"));
    // A sentence is shown whole up to its bound, one line, and cut past it.
    let long = format!("{}\nsecond line", "a".repeat(1000));
    let shown = says(&failed(proposed(1, "i-1"), &long, 0)).unwrap();
    assert!(!shown.contains('\n'));
    assert!(shown.starts_with(&"a".repeat(1000)));
    let past = "b".repeat(2000);
    let cut = says(&failed(proposed(1, "i-1"), &past, 0)).unwrap();
    assert_eq!(cut.chars().count(), 1024);
    assert!(cut.ends_with('…'));
}

#[test]
fn a_run_that_handed_something_over_says_to_look_first() {
    let sent = failed(
        running(approved(proposed(1, "i-1"))),
        "the service answered 500 to request 1 of 1",
        1,
    );
    assert_eq!(
        handed_over_text(&sent).as_deref(),
        Some("1 of 1 request was handed to the service. Look at the service before you start this action again.")
    );
    let nothing = failed(
        running(approved(proposed(1, "i-1"))),
        "request 1 of 1 could not be sent: secret missing: token",
        0,
    );
    assert_eq!(handed_over_text(&nothing), None);
    assert_eq!(
        handed_over_text(&done(running(approved(proposed(1, "i-1"))), None)),
        None
    );
    let command = failed(
        running(local_command(2, "e-1")),
        "the command exited with status 1",
        0,
    );
    assert_eq!(
        handed_over_text(&command).as_deref(),
        Some("The command was started. Look at what it did before you start this action again.")
    );
    assert_eq!(
        said(&sent).as_deref(),
        Some("the service answered 500 to request 1 of 1. 1 of 1 request was handed to the service. Look at the service before you start this action again.")
    );
    // A sentence that ends in a full stop is joined by one space.
    assert_eq!(SENTENCE_BREAK, ". ");
    let stopped = failed(
        running(approved(proposed(1, "i-1"))),
        "the service answered 500.",
        1,
    );
    assert_eq!(
        said(&stopped).as_deref(),
        Some("the service answered 500. 1 of 1 request was handed to the service. Look at the service before you start this action again.")
    );
}

#[test]
fn a_sentence_that_ends_itself_is_joined_by_one_space() {
    const HANDED: &str = "1 of 1 request was handed to the service. Look at the service before you start this action again.";
    let sent = |error: &str| failed(running(approved(proposed(1, "i-1"))), error, 1);
    // A sentence cut at its bound ends in an ellipsis: no stop is put after it.
    let cut = said(&sent(&"b".repeat(2000))).unwrap();
    assert_eq!(cut, format!("{}… {HANDED}", "b".repeat(1023)));
    assert_eq!(
        said(&sent("did the service take request 1 of 1?")).as_deref(),
        Some("did the service take request 1 of 1? 1 of 1 request was handed to the service. Look at the service before you start this action again.")
    );
    assert_eq!(
        said(&sent("the service answered 500!")).as_deref(),
        Some("the service answered 500! 1 of 1 request was handed to the service. Look at the service before you start this action again.")
    );
    // Any other ending still gets the full stop.
    assert_eq!(
        said(&sent("the service answered: 500")).as_deref(),
        Some("the service answered: 500. 1 of 1 request was handed to the service. Look at the service before you start this action again.")
    );
}

#[test]
fn a_run_that_is_open_or_planless_or_not_started_says_nothing_was_handed_over() {
    // Still open: nothing is said yet, however many requests went.
    let mut open = running(approved(proposed(1, "i-1")));
    open.requests_sent = 1;
    assert_eq!(handed_over_text(&open), None);
    // A command never started.
    let mut refused_command = refused(local_command(2, "e-1"), "the program is not installed");
    assert_eq!(handed_over_text(&refused_command), None);
    // No plan was made: nothing could have been handed over.
    refused_command.plan = None;
    refused_command.history.clear();
    assert_eq!(handed_over_text(&refused_command), None);
    let mut planless = failed(proposed(3, "i-3"), "the plan could not be made", 0);
    planless.plan = None;
    assert_eq!(handed_over_text(&planless), None);
    // Some of the requests: "<k> of <m> requests".
    let mut several = failed(
        running(approved(proposed(4, "i-4"))),
        "the service answered 500 to request 2 of 3",
        2,
    );
    if let Some(smithagents_core::action::RunPlan::Requests { requests, .. }) = &mut several.plan {
        let first = requests[0].clone();
        *requests = vec![first.clone(), first.clone(), first];
    }
    assert_eq!(
        handed_over_text(&several).as_deref(),
        Some("2 of 3 requests were handed to the service. Look at the service before you start this action again.")
    );
    // A conflict that ended after a request went says the same.
    let conflict = conflict_final(running(approved(proposed(5, "i-5"))), "the issue changed");
    assert!(handed_over_text(&conflict)
        .unwrap()
        .starts_with("1 of 1 request was handed to the service."));
}

#[test]
fn a_row_reads_its_run_and_offers_review_only_while_it_awaits() {
    let hour_before = at(
        done(
            running(approved(proposed(3, "i-3"))),
            Some("Commented on #7"),
        ),
        -60,
    );
    let model = model_with(vec![
        in_batch(proposed(1, "i-1"), 7),
        in_batch(proposed(2, "i-2"), 7),
        hour_before,
    ]);
    let now = run_time() + TimeDelta::hours(3);
    let rows = run_rows(&model, now);
    assert_eq!(
        rows.iter().map(|row| row.id).collect::<Vec<_>>(),
        [run_id(2), run_id(1), run_id(3)]
    );
    assert_eq!(rows[0].open_label, "Review…");
    assert_eq!(rows[0].open_label, REVIEW_LABEL);
    assert_eq!(rows[0].review_all, Some((batch_id(7), 2)));
    assert_eq!(rows[1].review_all, Some((batch_id(7), 2)));
    assert_eq!(rows[2].open_label, "Details…");
    assert_eq!(rows[2].open_label, DETAILS_LABEL);
    assert_eq!(rows[2].review_all, None);
    assert_eq!(rows[2].status, RunStatus::Done);
    assert_eq!(rows[2].says, "Commented on #7");
    assert_eq!(rows[0].says, "");
    assert_eq!(rows[0].action, "Comment");
    assert_eq!(rows[0].record, "Issue i-2");
    assert_eq!(rows[0].plugin, "GitHub");
    assert_eq!(rows[0].age, "3h");
    assert_eq!(rows[2].age, "4h");
    assert_eq!(
        rows[0].accessible_label(),
        "Awaiting your approval: Comment on Issue i-2, GitHub, 3h"
    );
}

#[test]
fn a_batch_of_one_awaiting_run_has_no_review_all() {
    // Two runs of one batch, one of them already approved: one awaits.
    let model = model_with(vec![
        in_batch(proposed(1, "i-1"), 7),
        in_batch(approved(proposed(2, "i-2")), 7),
    ]);
    let rows = run_rows(&model, run_time());
    assert_eq!(rows[0].status, RunStatus::ApprovedWaiting);
    assert_eq!(rows[0].open_label, "Details…");
    assert_eq!(rows[1].open_label, "Review…");
    assert_eq!(rows[1].review_all, None);
}

#[test]
fn a_row_of_a_run_that_handed_something_over_says_so_whole() {
    let sent = failed(
        running(approved(proposed(1, "i-1"))),
        "the service answered 500 to request 1 of 1",
        1,
    );
    let model = model_with(vec![sent]);
    let rows = run_rows(&model, run_time());
    assert_eq!(
        rows[0].says,
        "the service answered 500 to request 1 of 1. 1 of 1 request was handed to the service. Look at the service before you start this action again."
    );
}

#[test]
fn a_run_of_a_plugin_the_model_does_not_hold_names_its_id() {
    let mut run = proposed(1, "i-1");
    run.plugin_id = "unknown-plugin".into();
    let model = {
        let mut model = ShellModel::new();
        model.apply(Action::ActionRunsLoaded {
            newest: vec![run],
            awaiting: Vec::new(),
        });
        model
    };
    assert_eq!(run_rows(&model, run_time())[0].plugin, "unknown-plugin");
}

#[test]
fn a_label_or_a_title_with_hidden_characters_cannot_reorder_a_row() {
    let mut run = proposed(1, "i-1");
    run.label = "Comment\u{202e}evorppA".into();
    run.target.as_mut().unwrap().title = "line one\nline two".into();
    assert_eq!(action_label(&run), "Comment evorppA");
    assert_eq!(record_text(&run), "line one line two");
}

#[test]
fn a_label_falls_back_to_the_actions_id_and_a_record_to_its_id_or_what_it_is_on() {
    let mut run = proposed(1, "i-1");
    run.label = "\u{202e}".into();
    assert_eq!(action_label(&run), "comment");
    run.label = "x".repeat(300);
    let label = action_label(&run);
    assert_eq!(label.chars().count(), 128);
    assert!(label.ends_with('…'));
    run.target.as_mut().unwrap().title = String::new();
    assert_eq!(record_text(&run), "i-1");
    run.target.as_mut().unwrap().title = "t".repeat(300);
    let title = record_text(&run);
    assert_eq!(title.chars().count(), 200);
    run.target = None;
    assert_eq!(record_text(&run), RESOURCE_TEXT);
    assert_eq!(RESOURCE_TEXT, "the whole list");
    run.resource = None;
    assert_eq!(record_text(&run), PLUGIN_TEXT);
    assert_eq!(PLUGIN_TEXT, "the plugin");
}

#[test]
fn a_notice_is_made_for_an_ending_and_a_changed_plan_and_not_for_a_cancel_the_person_pressed() {
    let base = proposed(1, "i-1");
    let start = |run: ActionRun| model_with(vec![run]);

    let mut model = start(running(approved(base.clone())));
    model.apply(event(
        1,
        failed(
            running(approved(base.clone())),
            "the service answered 500 to request 1 of 1",
            1,
        ),
    ));
    assert_eq!(
        only_notice(&model),
        Some(RunNotice {
            title: "Comment failed".into(),
            text: "Issue i-1: the service answered 500 to request 1 of 1. 1 of 1 request was handed to the service. Look at the service before you start this action again.".into(),
            error: true,
        })
    );

    let mut model = start(approved(base.clone()));
    model.apply(event(1, conflict_awaiting(approved(base.clone()))));
    let changed = only_notice(&model).unwrap();
    assert_eq!(changed.title, "Comment: the plan changed");
    assert!(changed.error);

    let mut model = start(base.clone());
    model.apply(event(1, cancelled(base.clone(), None)));
    assert_eq!(only_notice(&model), None);

    let mut model = start(base.clone());
    model.apply(event(
        1,
        cancelled(
            base.clone(),
            Some("not approved within 24 hours; nothing was sent"),
        ),
    ));
    let expired = only_notice(&model).unwrap();
    assert_eq!(expired.title, "Comment was cancelled");
    assert_eq!(
        expired.text,
        "Issue i-1: not approved within 24 hours; nothing was sent"
    );
}

#[test]
fn each_ending_has_its_title_and_only_done_is_not_an_error() {
    let ran = running(approved(proposed(1, "i-1")));
    let cases = [
        (
            done(ran.clone(), Some("Commented on #7")),
            "Comment is done",
            false,
        ),
        (failed(ran.clone(), "no", 0), "Comment failed", true),
        (
            refused(proposed(1, "i-1"), "no"),
            "Comment was refused",
            true,
        ),
        (
            conflict_final(ran.clone(), "the issue changed"),
            "Comment met a conflict",
            true,
        ),
        (
            cancelled(proposed(1, "i-1"), Some("why")),
            "Comment was cancelled",
            true,
        ),
    ];
    for (run, title, error) in cases {
        let made = run_notice(&run, NewsKind::Ended).unwrap();
        assert_eq!(made.title, title);
        assert_eq!(made.error, error, "{title}");
    }
    // Done with nothing said: the record alone.
    let quiet = run_notice(&done(ran, None), NewsKind::Ended).unwrap();
    assert_eq!(quiet.text, "Issue i-1");
    // An ending of a run that is open again says nothing.
    assert_eq!(run_notice(&proposed(1, "i-1"), NewsKind::Ended), None);
    assert_eq!(
        run_notice(&running(approved(proposed(1, "i-1"))), NewsKind::Ended),
        None
    );
}

#[test]
fn a_notice_of_a_run_the_model_does_not_hold_is_none() {
    let mut model = model_with(vec![approved(proposed(1, "i-1"))]);
    model.apply(event(1, conflict_awaiting(approved(proposed(1, "i-1")))));
    let news = model.action_runs().news()[0];
    model.apply(Action::ActionRunsUnknown);
    assert_eq!(notice(&news, model.action_runs()), None);
}

#[test]
fn the_changes_button_counts_what_awaits_and_changes_names_the_runtimes_daemon() {
    assert_eq!(changes_button_label(0), "Changes");
    assert_eq!(
        changes_button_label(3),
        "Changes (3 awaiting your approval)"
    );
    assert_eq!(
        changes_of_text("build box"),
        "Runs of plugin actions, carried out by the daemon on build box."
    );
}

#[test]
fn the_labels_and_texts_of_the_list_are_the_designs() {
    use smithagents_app::action_runs_vm::{review_all_label, CHANGES_LABEL};
    assert_eq!(CHANGES_LABEL, "Changes");
    assert_eq!(review_all_label(2), "Review all 2…");
    assert_eq!(SHOW_OLDER_LABEL, "Show older");
    assert_eq!(NO_RUNS_TEXT, "No runs yet.");
    assert_eq!(RUNS_UNREAD_TEXT, "The runs could not be read: ");
}
