//! The runs of plugins' actions in the shell's model (`ActionRunsModel`):
//! which copy of a run is kept, the order they are held in, where an older
//! page goes on from, the news of a run that ended or whose plan changed,
//! and what a failed read drops.

mod common;

use chrono::TimeDelta;
use common::action_runs::{
    approved, at, batch_id, conflict_awaiting, digest, done, event, failed, local_command,
    proposed, refused, run_id, running,
};
use smithagents_app::action_runs::{NewsKind, RunNews, MAX_NEWS};
use smithagents_app::model::{Action, ShellModel};
use smithagents_core::action::ActionRun;
use smithagents_core::ids::ActionRunId;

/// `page` as an older page asked for now: of the listings the model holds.
fn older(model: &ShellModel, page: Vec<ActionRun>) -> Action {
    Action::ActionRunsOlderLoaded {
        epoch: model.action_runs().epoch(),
        page,
    }
}

fn ids(model: &ShellModel) -> Vec<ActionRunId> {
    model
        .action_runs()
        .runs()
        .iter()
        .map(|run| run.id)
        .collect()
}

/// A model after the load at connect: runs 2 and 1 in the newest listing,
/// and run 9, proposed ten hours before, with run 1 among those that await
/// a decision.
fn loaded() -> ShellModel {
    let mut model = ShellModel::new();
    model.apply(Action::ActionRunsLoaded {
        newest: vec![at(proposed(2, "i-2"), 2), at(proposed(1, "i-1"), 1)],
        awaiting: vec![at(proposed(9, "i-9"), -600), at(proposed(1, "i-1"), 1)],
    });
    model
}

#[test]
fn a_connects_listings_replace_what_was_awaiting() {
    let mut model = loaded();
    // A run proposed after the newest listing was read, told by an event.
    model.apply(Action::ActionRunsUpserted(vec![at(
        proposed(5, "i-5"),
        10,
    )]));
    // A run held as awaiting that ended while the app was offline, and a
    // run that ended: neither is in the new listings.
    model.apply(Action::ActionRunsUpserted(vec![at(
        proposed(7, "i-7"),
        -1,
    )]));
    let ended = at(done(running(approved(proposed(8, "i-8"))), None), -2);
    model.apply(Action::ActionRunsUpserted(vec![ended.clone()]));
    assert_eq!(model.action_runs().awaiting(), 5);
    // The next connect: run 9 and run 7 are in neither listing.
    model.apply(Action::ActionRunsLoaded {
        newest: vec![at(proposed(2, "i-2"), 2), at(proposed(1, "i-1"), 1)],
        awaiting: vec![at(proposed(1, "i-1"), 1)],
    });
    assert!(model.action_runs().run(run_id(9)).is_none());
    assert!(model.action_runs().run(run_id(7)).is_none());
    // Run 5 is newer than the listing's newest run: it stays, as does a
    // run that is not awaiting.
    assert!(model.action_runs().run(run_id(5)).is_some());
    assert!(model.action_runs().run(run_id(8)).is_some());
    assert_eq!(model.action_runs().awaiting(), 3);
    // Nothing was told of what was dropped.
    assert!(model
        .action_runs()
        .news()
        .iter()
        .all(|news| news.run != run_id(9) && news.run != run_id(7)));
}

#[test]
fn the_runs_are_kept_newest_first_and_the_later_copy_wins() {
    let mut model = ShellModel::new();
    assert!(!model.action_runs().known());
    model.apply(Action::ActionRunsLoaded {
        newest: vec![at(proposed(2, "i-2"), 2), at(proposed(1, "i-1"), 1)],
        awaiting: vec![at(proposed(9, "i-9"), -600), at(proposed(1, "i-1"), 1)],
    });
    assert!(model.action_runs().known());
    assert_eq!(ids(&model), [run_id(2), run_id(1), run_id(9)]);
    assert_eq!(model.action_runs().awaiting(), 3);
    // The same copy again changes nothing the shell draws.
    let revision = model.revision();
    model.apply(Action::ActionRunsUpserted(vec![at(proposed(1, "i-1"), 1)]));
    assert_eq!(model.revision(), revision);
    // A later copy replaces the one held; an earlier one after it does not.
    model.apply(event(1, approved(at(proposed(1, "i-1"), 1))));
    assert!(model.revision() > revision);
    assert!(!model.action_runs().run(run_id(1)).unwrap().awaits_decision);
    assert_eq!(model.action_runs().awaiting(), 2);
    let revision = model.revision();
    model.apply(Action::ActionRunsUpserted(vec![at(proposed(1, "i-1"), 1)]));
    assert!(!model.action_runs().run(run_id(1)).unwrap().awaits_decision);
    assert_eq!(model.revision(), revision);
    // Runs proposed at the same time are held by their ids, the later first.
    model.apply(Action::ActionRunsUpserted(vec![
        at(proposed(4, "i-4"), 1),
        at(proposed(0, "i-0"), 1),
    ]));
    assert_eq!(
        ids(&model),
        [run_id(2), run_id(4), run_id(1), run_id(0), run_id(9)]
    );
}

#[test]
fn what_was_typed_is_not_kept() {
    let mut read = proposed(1, "i-1");
    read.inputs = Some(serde_json::json!({"body": "s3cr3t-action-value"}));
    let mut model = ShellModel::new();
    model.apply(Action::ActionRunsUpserted(vec![read.clone()]));
    assert_eq!(model.action_runs().run(run_id(1)).unwrap().inputs, None);
    // Nor by any other way in: a listing, an older page, a later copy.
    let mut later = approved(read.clone());
    later.inputs = read.inputs.clone();
    model.apply(Action::ActionRunsUpserted(vec![later]));
    let mut two = proposed(2, "i-2");
    two.inputs = read.inputs.clone();
    let mut three = proposed(3, "i-3");
    three.inputs = read.inputs.clone();
    let mut four = at(proposed(4, "i-4"), -5);
    four.inputs = read.inputs.clone();
    model.apply(Action::ActionRunsLoaded {
        newest: vec![two],
        awaiting: vec![three],
    });
    model.apply(older(&model, vec![four]));
    let runs = model.action_runs().runs();
    assert_eq!(runs.len(), 4);
    assert!(runs.iter().all(|run| run.inputs.is_none()));
    assert!(!format!("{:?}", model.action_runs()).contains("s3cr3t-action-value"));
}

#[test]
fn older_pages_follow_the_newest_listing_not_an_old_run_that_awaits() {
    let mut model = loaded();
    assert_eq!(model.action_runs().older_before(), Some(run_id(1)));
    assert!(!model.action_runs().complete());
    model.apply(older(&model, vec![at(proposed(3, "i-3"), -5)]));
    assert_eq!(ids(&model), [run_id(2), run_id(1), run_id(3), run_id(9)]);
    assert_eq!(model.action_runs().older_before(), Some(run_id(3)));
    assert!(!model.action_runs().complete());
    let revision = model.revision();
    model.apply(older(&model, Vec::new()));
    assert!(model.action_runs().complete());
    assert_eq!(model.action_runs().older_before(), Some(run_id(3)));
    assert!(model.revision() > revision);
    // A second empty page says nothing new.
    let revision = model.revision();
    model.apply(older(&model, Vec::new()));
    assert_eq!(model.revision(), revision);

    // A load whose newest listing is empty is complete at once, whatever
    // awaits a decision.
    let mut model = ShellModel::new();
    model.apply(Action::ActionRunsLoaded {
        newest: Vec::new(),
        awaiting: vec![at(proposed(9, "i-9"), -600)],
    });
    assert!(model.action_runs().known());
    assert!(model.action_runs().complete());
    assert_eq!(model.action_runs().older_before(), None);
    assert_eq!(ids(&model), [run_id(9)]);
    // The next load's listing has runs again: older pages follow it.
    model.apply(Action::ActionRunsLoaded {
        newest: vec![proposed(1, "i-1")],
        awaiting: Vec::new(),
    });
    assert!(!model.action_runs().complete());
    assert_eq!(model.action_runs().older_before(), Some(run_id(1)));
    // Run 9 awaited and is in neither listing: it ended in the meantime.
    assert_eq!(ids(&model), [run_id(1)]);
}

#[test]
fn news_is_told_of_a_held_open_run_that_ends_or_whose_plan_changed() {
    let mut model = ShellModel::new();
    let one = running(approved(proposed(1, "i-1")));
    let two = approved(proposed(2, "i-2"));
    model.apply(Action::ActionRunsLoaded {
        newest: vec![two.clone(), one.clone()],
        awaiting: Vec::new(),
    });
    assert!(model.action_runs().news().is_empty());
    model.apply(event(
        1,
        failed(one, "the service answered 500 to request 1 of 1", 1),
    ));
    let conflict = conflict_awaiting(two);
    model.apply(event(2, conflict.clone()));
    // A run first heard of when it had already ended makes no news.
    model.apply(event(3, refused(proposed(3, "i-3"), "the issue is locked")));
    assert_eq!(
        model.action_runs().news(),
        [
            RunNews {
                serial: 1,
                run: run_id(1),
                kind: NewsKind::Ended
            },
            RunNews {
                serial: 2,
                run: run_id(2),
                kind: NewsKind::PlanChanged
            },
        ]
    );

    // 70 more endings: the last MAX_NEWS are kept, the serial goes on.
    for n in 10..80 {
        let open = running(approved(proposed(n, "i-n")));
        model.apply(Action::ActionRunsUpserted(vec![open.clone()]));
        model.apply(event(u64::from(n), done(open, Some("Commented"))));
    }
    let news = model.action_runs().news();
    assert_eq!(news.len(), MAX_NEWS);
    assert_eq!(news.last().unwrap().serial, 72);
    assert_eq!(news.first().unwrap().serial, 9);
    assert!(news.windows(2).all(|pair| pair[0].serial < pair[1].serial));
    assert!(news.iter().all(|n| n.kind == NewsKind::Ended));

    // A later copy of the conflict with the plan it held is no news; one
    // with another plan is.
    let mut same_plan = conflict.clone();
    same_plan.updated_at += TimeDelta::seconds(1);
    model.apply(event(100, same_plan.clone()));
    assert_eq!(model.action_runs().news().last().unwrap().serial, 72);
    let mut other_plan = same_plan;
    other_plan.updated_at += TimeDelta::seconds(1);
    other_plan.plan_digest = Some(digest("third"));
    model.apply(event(101, other_plan.clone()));
    assert_eq!(
        model.action_runs().news().last(),
        Some(&RunNews {
            serial: 73,
            run: run_id(2),
            kind: NewsKind::PlanChanged
        })
    );
    // An older copy that had ended is not taken in, and makes no news.
    let mut stale = done(conflict, None);
    stale.updated_at = other_plan.updated_at;
    model.apply(event(102, stale));
    assert!(model.action_runs().run(run_id(2)).unwrap().approvable());
    assert_eq!(model.action_runs().news().last().unwrap().serial, 73);
}

#[test]
fn an_open_run_is_found_by_its_action_and_record_and_unknown_drops_everything() {
    let mut model = ShellModel::new();
    model.apply(Action::ActionRunsLoaded {
        newest: vec![local_command(2, "e-1"), proposed(1, "i-1")],
        awaiting: vec![proposed(1, "i-1")],
    });
    let runs = model.action_runs();
    assert_eq!(
        runs.open_run("github", "comment", Some("issue"), Some("i-1"))
            .map(|r| r.id),
        Some(run_id(1))
    );
    assert!(runs
        .open_run("github", "set_state", Some("issue"), Some("i-1"))
        .is_none());
    assert!(runs
        .open_run("github", "comment", Some("pull_request"), Some("i-1"))
        .is_none());
    // Another record, no record, no resource and another plugin are each
    // another run's.
    assert!(runs
        .open_run("github", "comment", Some("issue"), Some("i-2"))
        .is_none());
    assert!(runs
        .open_run("github", "comment", Some("issue"), None)
        .is_none());
    assert!(runs
        .open_run("github", "comment", None, Some("i-1"))
        .is_none());
    assert!(runs
        .open_run("work", "comment", Some("issue"), Some("i-1"))
        .is_none());
    assert_eq!(
        runs.open_run("work", "finish", Some("effort"), Some("e-1"))
            .map(|r| r.id),
        Some(run_id(2))
    );
    assert_eq!(runs.batch(batch_id(1)).len(), 1);
    assert_eq!(runs.batch(batch_id(1))[0].id, run_id(1));
    assert!(runs.batch(batch_id(3)).is_empty());
    assert_eq!(runs.awaiting(), 1);

    // Once run 1 is done it is found no more.
    model.apply(event(
        1,
        done(running(approved(proposed(1, "i-1"))), Some("Commented")),
    ));
    assert!(model
        .action_runs()
        .open_run("github", "comment", Some("issue"), Some("i-1"))
        .is_none());
    assert_eq!(model.action_runs().news().len(), 1);

    let revision = model.revision();
    model.apply(Action::ActionRunsUnknown);
    assert!(!model.action_runs().known() && model.action_runs().runs().is_empty());
    assert_eq!(model.action_runs().older_before(), None);
    assert!(!model.action_runs().complete());
    assert!(model.revision() > revision);
    // The news of what ended stays, and the serial goes on from it.
    assert_eq!(
        model.action_runs().news(),
        [RunNews {
            serial: 1,
            run: run_id(1),
            kind: NewsKind::Ended
        }]
    );
    // Nothing is left to drop a second time.
    let revision = model.revision();
    model.apply(Action::ActionRunsUnknown);
    assert_eq!(model.revision(), revision);
    model.apply(Action::ActionRunsUpserted(vec![local_command(2, "e-1")]));
    model.apply(event(2, done(running(local_command(2, "e-1")), None)));
    assert_eq!(model.action_runs().news().last().unwrap().serial, 2);
}

#[test]
fn an_older_page_asked_for_earlier_listings_is_dropped() {
    let mut model = loaded();
    let stale = |epoch, page| Action::ActionRunsOlderLoaded { epoch, page };
    // A page is asked for; before its answer the link connects again and
    // the listings are read anew.
    let asked = model.action_runs().epoch();
    model.apply(Action::ActionRunsLoaded {
        newest: vec![at(proposed(2, "i-2"), 2), at(proposed(1, "i-1"), 1)],
        awaiting: vec![at(proposed(9, "i-9"), -600)],
    });
    assert!(model.action_runs().epoch() > asked);
    let revision = model.revision();
    // The answer is not applied: its run is not taken in and the next page
    // is still read before the new listing's last run.
    model.apply(stale(asked, vec![at(proposed(3, "i-3"), -5)]));
    assert_eq!(ids(&model), [run_id(2), run_id(1), run_id(9)]);
    assert_eq!(model.action_runs().older_before(), Some(run_id(1)));
    // An empty page of the earlier listings is not the end of these.
    model.apply(stale(asked, Vec::new()));
    assert!(!model.action_runs().complete());
    assert_eq!(model.revision(), revision);
    // The same page asked for these listings is taken in.
    model.apply(older(&model, vec![at(proposed(3, "i-3"), -5)]));
    assert_eq!(ids(&model), [run_id(2), run_id(1), run_id(3), run_id(9)]);
    assert_eq!(model.action_runs().older_before(), Some(run_id(3)));

    // A page asked for before the runs were dropped is dropped too.
    let asked = model.action_runs().epoch();
    model.apply(Action::ActionRunsUnknown);
    assert!(model.action_runs().epoch() > asked);
    let revision = model.revision();
    model.apply(stale(asked, vec![at(proposed(4, "i-4"), -9)]));
    model.apply(stale(asked, Vec::new()));
    assert!(model.action_runs().runs().is_empty());
    assert_eq!(model.action_runs().older_before(), None);
    assert!(!model.action_runs().complete());
    assert_eq!(model.revision(), revision);
    // Each reading of the listings has an epoch of its own, also one that
    // found what the model already held.
    let before = model.action_runs().epoch();
    model.apply(Action::ActionRunsUnknown);
    assert!(model.action_runs().epoch() > before);
}
