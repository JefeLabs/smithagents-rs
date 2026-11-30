mod common;
use std::collections::HashMap;

use common::*;
use serde_json::json;

const FIRST: &str = "https://api.github.com/repos/octo-org/widgets/pulls?state=all&sort=updated&direction=desc&per_page=100";
const PAGE2: &str = "https://api.github.com/repositories/1/pulls?page=2";

fn s() -> serde_json::Value {
    settings(&["octo-org/widgets"])
}

#[test]
fn lists_pull_requests_with_merged_closed_and_draft_states() {
    let host = Scripted::new().ok(FIRST, fixture("pulls_widgets.json"));
    let page = sync(&host, "pull_request", None, s()).unwrap();
    assert!(page.done && !page.snapshot_complete);
    assert_eq!(page.upserts.len(), 3);
    let merged = &page.upserts[0];
    assert_eq!(merged.id, "github.com/octo-org/widgets#9");
    assert_eq!(
        merged.url.as_deref(),
        Some("https://github.com/octo-org/widgets/pull/9")
    );
    assert_eq!(
        merged.fields,
        json!({
            "repository": "github.com/octo-org/widgets",
            "number": 9,
            "reference": "#9",
            "status": "merged",
            "author": "mona",
            "assignees": [],
            "labels": ["perf"],
            "reviewers": ["hubot"],
            "branch": "spin-fast",
            "base_branch": "main",
            "created_at": "2026-02-27T09:00:00Z",
            "closed_at": "2026-03-01T12:00:00Z",
            "merged_at": "2026-03-01T12:00:00Z",
        })
    );
    let draft = &page.upserts[1];
    assert_eq!(draft.fields["status"], json!("draft"));
    let closed = &page.upserts[2];
    assert_eq!(closed.fields["status"], json!("closed"));
    assert!(closed.fields.get("merged_at").is_none());
    assert_eq!(
        cursor_json(&page)["marks"]["octo-org/widgets"],
        json!("2026-03-01T12:00:00Z")
    );
    assert_all_standard(&host);
}

#[test]
fn stops_after_the_mark_and_does_not_follow_the_next_page() {
    let host = Scripted::new().on(
        FIRST,
        200,
        &[(
            "Link",
            "<https://api.github.com/repositories/1/pulls?page=2>; rel=\"next\"",
        )],
        fixture("pulls_widgets.json"),
    );
    let cursor = r#"{"v":1,"repo":0,"next":null,"marks":{"octo-org/widgets":"2026-02-25T09:00:00Z"},"pending":null}"#;
    // The signature is part of the cursor; a hand-written one restarts the
    // position but keeps the mark, which is what this test needs.
    let page = sync(&host, "pull_request", Some(cursor), s()).unwrap();
    // #9 is newer; #8 is equal to the mark and read again; #7 is older: stop.
    let ids: Vec<_> = page.upserts.iter().map(|i| i.id.as_str()).collect();
    assert_eq!(
        ids,
        [
            "github.com/octo-org/widgets#9",
            "github.com/octo-org/widgets#8"
        ]
    );
    assert!(page.done);
    assert_eq!(host.urls(), [FIRST]);
}

#[test]
fn pages_on_until_the_mark_or_the_last_page() {
    let host = Scripted::new()
        .on(
            FIRST,
            200,
            &[(
                "Link",
                "<https://api.github.com/repositories/1/pulls?page=2>; rel=\"next\"",
            )],
            fixture("pulls_widgets.json"),
        )
        .ok(PAGE2, b"[]".to_vec());
    let a = sync(&host, "pull_request", None, s()).unwrap();
    assert!(!a.done);
    let b = sync(&host, "pull_request", a.next_cursor.as_deref(), s()).unwrap();
    assert!(b.done && b.upserts.is_empty());
    // The newest timestamp seen on the first page became the mark.
    assert_eq!(
        cursor_json(&b)["marks"]["octo-org/widgets"],
        json!("2026-03-01T12:00:00Z")
    );
    assert_eq!(host.urls(), [FIRST, PAGE2]);
}

#[test]
fn an_unchanged_repository_keeps_its_mark() {
    let host = Scripted::new().ok(FIRST, fixture("pulls_widgets.json"));
    let a = sync(&host, "pull_request", None, s()).unwrap();
    let b = sync(&host, "pull_request", a.next_cursor.as_deref(), s()).unwrap();
    // Only the entry equal to the mark is read again.
    assert_eq!(b.upserts.len(), 1);
    assert_eq!(
        cursor_json(&b)["marks"]["octo-org/widgets"],
        json!("2026-03-01T12:00:00Z")
    );
}

fn pr(n: u64, updated: Option<&str>) -> serde_json::Value {
    let mut v = json!({"number": n, "title": format!("pr {n}"), "state": "open",
                       "html_url": format!("https://github.com/octo-org/widgets/pull/{n}")});
    if let Some(u) = updated {
        v["updated_at"] = json!(u);
    }
    v
}

#[test]
fn a_mid_repository_cursor_carries_pending_and_no_committed_mark() {
    let host = Scripted::new().on(
        FIRST,
        200,
        &[(
            "Link",
            "<https://api.github.com/repositories/1/pulls?page=2>; rel=\"next\"",
        )],
        fixture("pulls_widgets.json"),
    );
    let a = sync(&host, "pull_request", None, s()).unwrap();
    let c = cursor_json(&a);
    assert_eq!(c["pending"], json!("2026-03-01T12:00:00Z"));
    assert!(c["marks"].get("octo-org/widgets").is_none());
    assert_eq!(c["next"], json!(PAGE2));
}

#[test]
fn reaching_the_mark_on_page_two_commits_the_pending_from_page_one() {
    let old = json!([pr(3, Some("2026-01-01T00:00:00Z"))]);
    let mark = r#"{"v":1,"repo":0,"next":null,"marks":{"octo-org/widgets":"2026-02-01T00:00:00Z"},"pending":null}"#;
    let host = Scripted::new()
        .on(
            FIRST,
            200,
            &[(
                "Link",
                "<https://api.github.com/repositories/1/pulls?page=2>; rel=\"next\"",
            )],
            fixture("pulls_widgets.json"),
        )
        .on(
            PAGE2,
            200,
            &[(
                "Link",
                "<https://api.github.com/repositories/1/pulls?page=3>; rel=\"next\"",
            )],
            serde_json::to_vec(&old).unwrap(),
        );
    let a = sync(&host, "pull_request", Some(mark), s()).unwrap();
    assert!(!a.done);
    assert_eq!(cursor_json(&a)["pending"], json!("2026-03-01T12:00:00Z"));
    let b = sync(&host, "pull_request", a.next_cursor.as_deref(), s()).unwrap();
    assert!(b.done && b.upserts.is_empty(), "page 3 is not requested");
    assert_eq!(host.urls(), [FIRST, PAGE2]);
    assert_eq!(
        cursor_json(&b)["marks"]["octo-org/widgets"],
        json!("2026-03-01T12:00:00Z")
    );
}

#[test]
fn an_entry_without_a_usable_updated_at_is_kept_and_moves_nothing() {
    let body = json!([
        pr(5, None),
        pr(4, Some("garbage")),
        pr(3, Some("2026-02-02T00:00:00Z")),
        pr(2, Some("2026-01-01T00:00:00Z"))
    ]);
    let mark = r#"{"v":1,"repo":0,"next":null,"marks":{"octo-org/widgets":"2026-02-01T00:00:00Z"},"pending":null}"#;
    let host = Scripted::new().ok_json(FIRST, &body);
    let page = sync(&host, "pull_request", Some(mark), s()).unwrap();
    let ids: Vec<_> = page.upserts.iter().map(|i| i.id.as_str()).collect();
    assert_eq!(
        ids,
        [
            "github.com/octo-org/widgets#5",
            "github.com/octo-org/widgets#4",
            "github.com/octo-org/widgets#3"
        ]
    );
    assert_eq!(
        cursor_json(&page)["marks"]["octo-org/widgets"],
        json!("2026-02-02T00:00:00Z")
    );
}

#[test]
fn a_refused_next_link_is_an_error_for_pull_requests_too() {
    let host = Scripted::new().on(
        FIRST,
        200,
        &[("Link", "<https://evil.example/pulls?page=2>; rel=\"next\"")],
        fixture("pulls_widgets.json"),
    );
    let err = sync(&host, "pull_request", None, s()).unwrap_err();
    assert!(matches!(
        err,
        smithagents_plugin_protocol::PluginError::Other { .. }
    ));
    assert_eq!(host.urls(), [FIRST]);
}

#[test]
fn a_pull_requests_status_covers_draft_open_merged_and_closed() {
    let url = "https://api.github.com/repos/octo/alpha/pulls?state=all&sort=updated&direction=desc&per_page=100";
    let host = Scripted::new().ok(url, fixture("pulls_states.json"));
    let page = sync(&host, "pull_request", None, settings(&["octo/alpha"])).unwrap();
    let by_number: HashMap<u64, &serde_json::Value> = page
        .upserts
        .iter()
        .map(|i| (i.fields["number"].as_u64().unwrap(), &i.fields))
        .collect();
    assert_eq!(by_number[&1]["status"], "draft");
    assert_eq!(by_number[&2]["status"], "open");
    assert_eq!(by_number[&3]["status"], "merged");
    assert_eq!(by_number[&4]["status"], "closed");
    // `branch` is the head ref, `base_branch` the base.
    assert_eq!(by_number[&2]["branch"], "fix/splash");
    assert_eq!(by_number[&2]["base_branch"], "release/1.0");
    assert_eq!(by_number[&2]["reference"], "#2");
    assert_eq!(by_number[&1]["reviewers"], json!(["dev-b"]));
    assert_eq!(page.upserts[0].id, "github.com/octo/alpha#1");
    for fields in by_number.values() {
        for raw in [
            "state",
            "draft",
            "head_ref",
            "base_ref",
            "requested_reviewers",
        ] {
            assert!(fields.get(raw).is_none(), "{raw} in {fields}");
        }
    }
}

/// A pull request of `octo/alpha` numbered `n` whose head is `head`.
fn pull_with_head(n: u64, head: serde_json::Value) -> serde_json::Value {
    json!({
        "number": n, "title": format!("pull {n}"),
        "html_url": format!("https://github.com/octo/alpha/pull/{n}"),
        "state": "open", "draft": false, "user": {"login": "dev-a"},
        "labels": [], "assignees": [], "requested_reviewers": [],
        "head": head,
        "base": {"label": "octo:main", "ref": "main", "repo": {"full_name": "octo/alpha"}},
        "created_at": "2026-02-05T09:00:00Z", "updated_at": "2026-02-08T09:00:00Z",
        "closed_at": null, "merged_at": null,
    })
}

// A record's `branch` names a branch of the record's `repository` only when
// the head is in that same repository. A fork's head (whatever its branch is
// called, `main` too) or a head whose repository is gone is GitHub's label,
// `owner:ref`, which is no branch name: the daemon's match finds no such
// local branch, and the app offers no start, so no agent is cut from the
// owner's own branch of that name.
#[test]
fn only_a_head_in_the_same_repository_gives_its_branch() {
    let url = "https://api.github.com/repos/octo/alpha/pulls?state=all&sort=updated&direction=desc&per_page=100";
    let entries = json!([
        pull_with_head(
            1,
            json!({
                "label": "octo:fix/splash", "ref": "fix/splash",
                "repo": {"full_name": "Octo/Alpha"},
            })
        ),
        pull_with_head(
            2,
            json!({
                "label": "stranger-x:main", "ref": "main",
                "repo": {"full_name": "stranger-x/alpha"},
            })
        ),
        pull_with_head(
            3,
            json!({"label": "ghost-y:feature", "ref": "feature", "repo": null})
        ),
        pull_with_head(4, json!({"label": "ghost-z:feature", "ref": "feature"})),
        pull_with_head(
            5,
            json!({"ref": "main", "repo": {"full_name": "stranger-x/alpha"}})
        ),
    ]);
    let host = Scripted::new().ok(url, serde_json::to_vec(&entries).unwrap());
    let page = sync(&host, "pull_request", None, settings(&["octo/alpha"])).unwrap();
    let branch: HashMap<u64, Option<&str>> = page
        .upserts
        .iter()
        .map(|i| {
            (
                i.fields["number"].as_u64().unwrap(),
                i.fields.get("branch").and_then(|b| b.as_str()),
            )
        })
        .collect();
    assert_eq!(
        branch[&1],
        Some("fix/splash"),
        "same repository, case ignored"
    );
    assert_eq!(branch[&2], Some("stranger-x:main"), "a fork's head");
    assert_eq!(branch[&3], Some("ghost-y:feature"), "a deleted fork");
    assert_eq!(branch[&4], Some("ghost-z:feature"), "no head repository");
    assert_eq!(branch[&5], None, "a fork's head with no label");
    // The base is always the base's own branch.
    for item in &page.upserts {
        assert_eq!(item.fields["base_branch"], "main");
        assert_eq!(item.fields["repository"], "github.com/octo/alpha");
    }
}

#[test]
fn without_a_date_the_mark_does_not_move_but_items_are_kept() {
    let host = Scripted::new().on_raw(FIRST, 200, &[], fixture("pulls_widgets.json"));
    let page = sync(&host, "pull_request", None, s()).unwrap();
    assert_eq!(page.upserts.len(), 3);
    assert!(cursor_json(&page)["marks"]
        .get("octo-org/widgets")
        .is_none());
}
