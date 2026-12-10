mod common;
use common::*;
use serde_json::{json, Value};
use smithagents_plugin_protocol::Manifest;

const GADGETS: &str = "https://api.github.com/repos/octo-org/gadgets";
const WIDGETS: &str = "https://api.github.com/repos/octo-org/widgets";

#[test]
fn lists_one_repository_per_call_and_completes_the_snapshot_on_the_last() {
    let host = Scripted::new()
        .ok(GADGETS, fixture("repo_gadgets.json"))
        .ok(WIDGETS, fixture("repo_widgets.json"));
    let s = settings(&["octo-org/widgets", "octo-org/gadgets"]);

    let first = sync(&host, "repository", None, s.clone()).unwrap();
    assert_eq!(host.urls(), [GADGETS]);
    assert!(!first.done && !first.snapshot_complete);
    assert_eq!(first.upserts.len(), 1);
    let item = &first.upserts[0];
    assert_eq!(item.id, "github.com/octo-org/gadgets");
    assert_eq!(item.title, "octo-org/gadgets");
    assert_eq!(
        item.url.as_deref(),
        Some("https://github.com/octo-org/gadgets")
    );
    // GitHub's null description is left out.
    assert_eq!(
        item.fields,
        json!({
            "repository": "github.com/octo-org/gadgets",
            "private": true,
            "archived": true,
            "default_branch": "trunk",
            "open_issues": 0,
            "stars": 0,
            "pushed_at": "2026-02-01T08:00:00Z",
            "clone_url": "https://github.com/octo-org/gadgets.git",
        })
    );

    let second = sync(&host, "repository", first.next_cursor.as_deref(), s.clone()).unwrap();
    assert_eq!(host.urls(), [GADGETS, WIDGETS]);
    assert!(second.done && second.snapshot_complete);
    let item = &second.upserts[0];
    assert_eq!(item.id, "github.com/octo-org/widgets");
    assert_eq!(
        item.fields["repository"],
        json!("github.com/octo-org/widgets")
    );
    assert_eq!(item.fields["description"], json!("Reusable widgets"));
    assert_eq!(item.fields["open_issues"], json!(4));
    assert_eq!(item.fields["stars"], json!(12));
    assert_eq!(item.fields["pushed_at"], json!("2026-03-02T10:00:00Z"));
    assert_eq!(
        item.fields["clone_url"],
        json!("https://github.com/octo-org/widgets.git")
    );
    assert_all_standard(&host);

    // After `done` the next call begins a fresh listing at the first repository.
    let third = sync(&host, "repository", second.next_cursor.as_deref(), s).unwrap();
    assert_eq!(host.urls().last().unwrap(), GADGETS);
    assert_eq!(third.upserts[0].id, "github.com/octo-org/gadgets");
    assert!(!third.snapshot_complete);
}

#[test]
fn a_single_repository_is_a_complete_snapshot_at_once() {
    let host = Scripted::new().ok(WIDGETS, fixture("repo_widgets.json"));
    let page = sync(&host, "repository", None, settings(&["octo-org/widgets"])).unwrap();
    assert!(page.done && page.snapshot_complete);
}

#[test]
fn a_stale_cursor_after_the_list_changed_restarts_and_never_claims_a_snapshot_midway() {
    let aardvark = "https://api.github.com/repos/octo-org/aardvark";
    let host = Scripted::new()
        .ok(GADGETS, fixture("repo_gadgets.json"))
        .ok(aardvark, fixture("repo_widgets.json"));
    let first = sync(
        &host,
        "repository",
        None,
        settings(&["octo-org/widgets", "octo-org/gadgets"]),
    )
    .unwrap();
    // The list changed between calls: the saved position no longer means
    // anything, so the listing restarts at the new first repository.
    let three = settings(&["octo-org/widgets", "octo-org/gadgets", "octo-org/aardvark"]);
    let page = sync(&host, "repository", first.next_cursor.as_deref(), three).unwrap();
    assert_eq!(host.urls(), [GADGETS, aardvark]);
    assert!(!page.done && !page.snapshot_complete);
}

#[test]
fn an_empty_list_is_an_empty_done_page() {
    let host = Scripted::new();
    let page = sync(&host, "repository", None, settings(&[])).unwrap();
    assert!(page.upserts.is_empty() && page.done);
    assert!(
        page.snapshot_complete,
        "the user listed nothing: a complete empty listing"
    );
    assert!(host.requests().is_empty());
    let page = sync(&host, "branch", None, settings(&[])).unwrap();
    assert!(page.upserts.is_empty() && page.done && page.snapshot_complete);
    for resource in ["issue", "pull_request"] {
        let page = sync(&host, resource, None, settings(&[])).unwrap();
        assert!(page.done && !page.snapshot_complete, "{resource}");
    }
    assert!(host.requests().is_empty());
}

#[test]
fn the_manifest_parses() {
    let m = Manifest::parse(include_str!("../plugin.toml")).unwrap();
    assert_eq!(m.id().to_string(), "github");
    assert_eq!(m.hosts(), ["api.github.com"]);
    assert_eq!(m.commands()[0].name, "gh");
    let secret = &m.secrets()[0];
    assert_eq!(secret.key, "token");
    assert_eq!(
        secret.from_command.as_ref().unwrap().args,
        ["auth", "token"]
    );
    let kinds: Vec<_> = m
        .resources()
        .iter()
        .map(|r| (r.kind.as_str(), r.interval_secs))
        .collect();
    assert_eq!(
        kinds,
        [
            ("repository", 3600),
            ("branch", 600),
            ("issue", 300),
            ("pull_request", 300)
        ]
    );
}

#[test]
fn a_long_description_is_capped_and_nested_values_are_not_copied() {
    let body = json!({"html_url": "https://github.com/octo-org/widgets",
                      "description": "d".repeat(5000), "default_branch": {"x": 1},
                      "stargazers_count": [1], "private": false});
    let host = Scripted::new().ok_json(WIDGETS, &body);
    let page = sync(&host, "repository", None, settings(&["octo-org/widgets"])).unwrap();
    let f = &page.upserts[0].fields;
    assert_eq!(f["description"].as_str().unwrap().len(), 2048);
    assert!(f.get("default_branch").is_none());
    assert!(f.get("stars").is_none());
    assert_eq!(f["private"], json!(false));
}

/// The record's `clone_url` when GitHub answers `value` as octo-org/widgets' `clone_url`.
fn kept_clone_url(value: Value) -> Option<Value> {
    kept_clone_url_of("octo-org/widgets", value)
}

/// The record's `clone_url` when GitHub answers `value` as `repo`'s `clone_url`.
fn kept_clone_url_of(repo: &str, value: Value) -> Option<Value> {
    let body = json!({"html_url": format!("https://github.com/{repo}"),
                      "updated_at": "2026-03-02T10:05:00Z", "clone_url": value});
    let host = Scripted::new().ok_json(&format!("https://api.github.com/repos/{repo}"), &body);
    let page = sync(&host, "repository", None, settings(&[repo]))
        .unwrap_or_else(|e| panic!("sync: {e:?}"));
    page.upserts[0].fields.get("clone_url").cloned()
}

#[test]
fn the_clone_address_is_kept_as_github_writes_it_for_the_record_s_own_repository() {
    for url in [
        "https://github.com/octo-org/widgets.git",
        // GitHub's own spelling of a repository configured in lower case.
        "https://github.com/Octo-Org/Widgets.git",
    ] {
        assert_eq!(kept_clone_url(json!(url)), Some(json!(url)), "{url}");
    }
    // A doubled `.git` is the repository's own only when its name ends in `.git`.
    let url = "https://github.com/octo-org/widgets.git.git";
    assert_eq!(
        kept_clone_url_of("octo-org/widgets.git", json!(url)),
        Some(json!(url))
    );
}

#[test]
fn a_clone_address_of_anything_else_is_left_out() {
    let others = [
        json!("https://github.com/octo-org/gadgets.git"),
        json!("https://github.com/octo-org/widgets"),
        json!("https://github.com/octo-org/widgets.git/"),
        json!("https://github.com/octo-org/widgets.git?ref=main"),
        json!("https://github.com/octo-org/widgets.git#main"),
        json!("https://github.com/octo-org/team/widgets.git"),
        json!("https://github.com/octo-org/../widgets.git"),
        json!("https://github.com/octo-org/wid\u{200b}gets.git"),
        json!("https://github.com/octo-org/wid%67ets.git"),
        json!("https://github.com/octo-org/widgets .git"),
        json!("https://github.com/octo-org/widgets.git.git"),
        json!("http://github.com/octo-org/widgets.git"),
        json!("https://octo@github.com/octo-org/widgets.git"),
        json!("https://github.com:443/octo-org/widgets.git"),
        json!("https://GitHub.com/octo-org/widgets.git"),
        json!("https://api.github.com/octo-org/widgets.git"),
        json!("https://github.com.example.com/octo-org/widgets.git"),
        json!("git@github.com:octo-org/widgets.git"),
        json!("ssh://git@github.com/octo-org/widgets.git"),
        json!(""),
        json!(null),
        json!(7),
        json!(["https://github.com/octo-org/widgets.git"]),
        json!({"href": "https://github.com/octo-org/widgets.git"}),
    ];
    for value in others {
        assert_eq!(kept_clone_url(value.clone()), None, "{value}");
    }
}
