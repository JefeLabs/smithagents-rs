//! What a plugin's actions offer where, the label of each button, what a
//! start sends, the runs already open for an offer, and the words said
//! before a local action starts. Pure: no window.

mod common;

use common::action_runs::{approved, proposed, running};
use common::tools::{github_with_actions, needs_auth, with_state, work_status};
use serde_json::json;
use smithagents_app::actions_vm::{
    button_label, form_subtitle, in_progress_text, is_remote, local_question, local_question_title,
    local_runs_text, open_runs, record_actions, records_text, selection_actions,
    selection_count_text, start_failed_title, start_request, started_text, toolbar_actions, Offer,
    OfferTarget, CLEAR_LABEL, FORM_CANCEL_LABEL, REMOTE_FORM_NOTE, REVIEW_PLAN_LABEL, RUN_LABEL,
    SELECTION_FULL_TEXT, START_SILENT_TEXT,
};
use smithagents_app::model::{Action, ShellModel};
use smithagents_core::action::{ActionInfo, AppliesToInfo, StartRunsRequest};
use smithagents_core::plugin::PluginStatus;

fn ids(actions: Vec<&ActionInfo>) -> Vec<&str> {
    actions.into_iter().map(|a| a.id.as_str()).collect()
}

fn target(id: &str, title: &str) -> OfferTarget {
    OfferTarget {
        id: id.into(),
        title: title.into(),
    }
}

fn offer_of(plugin: &PluginStatus, action: &str, targets: Vec<OfferTarget>) -> Offer {
    let action = plugin
        .actions
        .iter()
        .find(|a| a.id == action)
        .unwrap()
        .clone();
    Offer {
        plugin_id: plugin.id.clone(),
        resource: action.applies_to.as_ref().map(|a| a.resources[0].clone()),
        action,
        targets,
    }
}

fn action_with(id: &str, label: &str, effect: &str, scope: Option<&str>) -> ActionInfo {
    ActionInfo {
        id: id.into(),
        label: label.into(),
        effect: effect.into(),
        applies_to: scope.map(|scope| AppliesToInfo {
            resources: vec!["issue".into()],
            scope: scope.into(),
        }),
        inputs: Vec::new(),
    }
}

#[test]
fn each_place_offers_its_actions() {
    let github = github_with_actions();
    assert_eq!(
        ids(record_actions(&github, "issue")),
        ["comment", "close", "add_labels"]
    );
    assert_eq!(ids(record_actions(&github, "pull_request")), ["comment"]);
    assert!(record_actions(&github, "branch").is_empty());
    assert_eq!(ids(selection_actions(&github, "issue")), ["add_labels"]);
    // `check`, the plugin's own, is first in the manifest and last in the toolbar.
    assert_eq!(ids(toolbar_actions(&github, "issue")), ["refresh", "check"]);
    assert_eq!(ids(toolbar_actions(&github, "repository")), ["check"]);
}

#[test]
fn nothing_is_offered_by_a_plugin_that_is_not_ready_or_for_what_the_app_does_not_know() {
    let waiting = with_state(github_with_actions(), needs_auth());
    assert!(record_actions(&waiting, "issue").is_empty());
    assert!(selection_actions(&waiting, "issue").is_empty());
    assert!(toolbar_actions(&waiting, "issue").is_empty());

    let mut odd = github_with_actions();
    odd.actions = vec![
        action_with("teleport", "Teleport", "teleport", Some("row")),
        action_with("galaxy", "Galaxy", "remote", Some("galaxy")),
        action_with("own_teleport", "Own", "teleport", None),
        action_with("fine", "Fine", "local", Some("row")),
    ];
    assert_eq!(ids(record_actions(&odd, "issue")), ["fine"]);
    assert!(toolbar_actions(&odd, "issue").is_empty());
}

#[test]
fn every_label_ends_in_an_ellipsis() {
    let github = github_with_actions();
    let work = work_status();
    let label = |plugin: &PluginStatus, id: &str| {
        button_label(plugin.actions.iter().find(|a| a.id == id).unwrap())
    };
    assert_eq!(label(&github, "comment"), "Comment…");
    assert_eq!(label(&github, "close"), "Close issue…");
    assert_eq!(label(&github, "refresh"), "Refresh…");
    assert_eq!(label(&work, "finish"), "Finish…");
    assert_eq!(label(&work, "reap"), "Reap…");
    // A label of only hidden characters reads as the action's id.
    let hidden = action_with("close", "\u{202e}\n", "remote", Some("row"));
    assert_eq!(button_label(&hidden), "close…");
    // A long label is cut to 128 characters.
    let long = action_with("x", &"a".repeat(300), "remote", Some("row"));
    assert_eq!(button_label(&long).chars().count(), 129);
}

#[test]
fn remote_and_local_are_told_apart() {
    let github = github_with_actions();
    let work = work_status();
    assert!(is_remote(&github.actions[0]));
    assert!(!is_remote(&work.actions[0]));
}

#[test]
fn a_start_names_the_resource_and_the_records_in_order() {
    let github = github_with_actions();
    let offer = offer_of(
        &github,
        "add_labels",
        vec![target("i-1", "One"), target("i-2", "Two")],
    );
    assert_eq!(
        start_request(&offer, json!({"labels": ["bug"]})),
        StartRunsRequest {
            resource: Some("issue".into()),
            targets: vec!["i-1".into(), "i-2".into()],
            inputs: json!({"labels": ["bug"]}),
        }
    );
    // The plugin's own action names no resource and no record.
    let own = offer_of(&github, "check", Vec::new());
    assert_eq!(
        start_request(&own, json!({})),
        StartRunsRequest {
            resource: None,
            targets: Vec::new(),
            inputs: json!({}),
        }
    );
    assert_eq!(
        in_progress_text(2),
        "A run of this action on 2 of these records has not ended. Open Changes to approve or cancel it first."
    );
}

#[test]
fn the_records_are_named_by_their_titles() {
    let github = github_with_actions();
    let named = |count: usize| {
        let targets = (1..=count)
            .map(|n| target(&format!("i-{n}"), &format!("E{n}")))
            .collect();
        records_text(&offer_of(&github, "add_labels", targets))
    };
    assert_eq!(named(0), None);
    assert_eq!(named(1).as_deref(), Some("E1"));
    assert_eq!(named(5).as_deref(), Some("E1, E2, E3, E4, E5"));
    assert_eq!(named(6).as_deref(), Some("E1, E2, E3, E4, E5 and 1 more"));
    assert_eq!(named(50).as_deref(), Some("E1, E2, E3, E4, E5 and 45 more"));
    // A title with nothing left of it is the id.
    let blank = offer_of(
        &github,
        "close",
        vec![target("octo-org/widgets#7", "\u{202e}\n")],
    );
    assert_eq!(records_text(&blank).as_deref(), Some("octo-org/widgets#7"));
}

#[test]
fn a_forms_subtitle_names_the_plugin_and_the_records() {
    let github = github_with_actions();
    let subtitle = |count: usize| {
        let targets = (1..=count)
            .map(|n| target(&format!("i-{n}"), &format!("E{n}")))
            .collect();
        form_subtitle(&offer_of(&github, "add_labels", targets), "GitHub")
    };
    assert_eq!(subtitle(0), "GitHub");
    assert_eq!(subtitle(1), "GitHub · E1");
    assert_eq!(subtitle(6), "GitHub · E1, E2, E3, E4, E5 and 1 more");
    assert_eq!(
        REMOTE_FORM_NOTE,
        "Nothing is changed yet: the next step shows the plan for you to approve."
    );
    assert_eq!(REVIEW_PLAN_LABEL, "Review plan…");
    assert_eq!(FORM_CANCEL_LABEL, "Cancel");
}

#[test]
fn the_open_runs_of_an_offer_are_those_of_its_records() {
    let github = github_with_actions();
    let mut shell = ShellModel::new();
    let mut close_on_1 = proposed(1, "i-1");
    close_on_1.action = "close".into();
    let mut close_on_2 = running(approved(proposed(2, "i-2")));
    close_on_2.action = "close".into();
    let mut done_on_3 = proposed(3, "i-3");
    done_on_3.action = "close".into();
    done_on_3.state = smithagents_core::action::RunState::Done;
    done_on_3.awaits_decision = false;
    shell.apply(Action::ActionRunsUpserted(vec![
        close_on_1.clone(),
        close_on_2.clone(),
        done_on_3,
    ]));
    let model = shell.action_runs();

    let offer = offer_of(
        &github,
        "close",
        vec![
            target("i-1", "One"),
            target("i-2", "Two"),
            target("i-3", "Three"),
        ],
    );
    let open: Vec<_> = open_runs(&offer, model).iter().map(|r| r.id).collect();
    assert_eq!(open, [close_on_1.id, close_on_2.id]);
    // Another action on the same record is not this one.
    let other = offer_of(&github, "comment", vec![target("i-1", "One")]);
    assert!(open_runs(&other, model).is_empty());
}

#[test]
fn a_local_actions_question_names_the_action_the_plugin_and_each_record() {
    let work = work_status();
    let one = offer_of(&work, "finish", vec![target("e-1", "Docs site")]);
    assert_eq!(local_question_title("Finish"), "Run Finish?");
    assert_eq!(
        local_question(&one, "Work", "this computer"),
        "Finish of Work, on Docs site. The daemon on this computer runs the plugin's command there; the command line it ran is shown in Changes."
    );
    let seven = offer_of(
        &work,
        "retire",
        (1..=7)
            .map(|n| target(&format!("e-{n}"), &format!("E{n}")))
            .collect(),
    );
    assert_eq!(
        local_question(&seven, "Work", "build box"),
        "Retire of Work, on E1, E2, E3, E4, E5 and 2 more. The daemon on build box runs the plugin's command there; the command line it ran is shown in Changes."
    );
    // No record: github's `refresh`.
    let github = github_with_actions();
    let refresh = offer_of(&github, "refresh", Vec::new());
    assert_eq!(
        local_question(&refresh, "GitHub", "this computer"),
        "Refresh of GitHub. The daemon on this computer runs the plugin's command there; the command line it ran is shown in Changes."
    );
    // A title with a line break or U+202E is one clean line in the question.
    let rough = offer_of(&work, "finish", vec![target("e-1", "Docs\nsite\u{202e}")]);
    let question = local_question(&rough, "Work", "this computer");
    assert!(
        !question.contains('\n') && !question.contains('\u{202e}'),
        "{question}"
    );
    assert!(
        question.starts_with("Finish of Work, on Docs site"),
        "{question}"
    );
}

#[test]
fn the_selection_bars_words() {
    assert_eq!(selection_count_text(1), "1 selected");
    assert_eq!(selection_count_text(49), "49 selected");
    assert_eq!(
        selection_count_text(50),
        "50 selected, the most one action takes"
    );
    assert_eq!(
        SELECTION_FULL_TEXT,
        "An action takes at most 50 records. Clear some to select another."
    );
    assert_eq!(CLEAR_LABEL, "Clear");
}

#[test]
fn the_fixed_words() {
    assert_eq!(RUN_LABEL, "Run");
    assert_eq!(
        start_failed_title("Close issue"),
        "Could not start Close issue"
    );
    assert_eq!(started_text("Finish"), "Finish started");
    assert_eq!(
        local_runs_text("this computer"),
        "The daemon on this computer runs the plugin's command there; the command line it ran is shown in Changes."
    );
    assert_eq!(
        START_SILENT_TEXT,
        "The daemon did not answer in time. The runs may still have been started, and a local one may have run: look in Changes before you start this again."
    );
}
