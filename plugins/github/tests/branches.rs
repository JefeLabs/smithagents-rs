mod common;
use common::*;
use serde_json::json;
use smithagents_plugin_protocol::PluginError;

const ALPHA: &str = "https://api.github.com/repos/octo/alpha/branches?per_page=100";
const ALPHA_PAGE2: &str = "https://api.github.com/repositories/1/branches?page=2";
const BETA: &str = "https://api.github.com/repos/octo/beta/branches?per_page=100";

fn both() -> serde_json::Value {
    settings(&["octo/beta", "octo/alpha"])
}

#[test]
fn branches_page_through_each_repository_and_complete_the_snapshot_at_the_end() {
    let host = Scripted::new()
        .on(
            ALPHA,
            200,
            &[("Link", &format!("<{ALPHA_PAGE2}>; rel=\"next\""))],
            fixture("branches_page1.json"),
        )
        .ok(ALPHA_PAGE2, fixture("branches_page2.json"))
        .ok(BETA, fixture("branches_other.json"));

    let first = sync(&host, "branch", None, both()).unwrap();
    assert!(!first.done && !first.snapshot_complete);
    assert_eq!(first.upserts.len(), 2);
    let main = &first.upserts[0];
    assert_eq!(main.id, "github.com/octo/alpha@main");
    assert_eq!(main.title, "main");
    assert_eq!(
        main.url.as_deref(),
        Some("https://github.com/octo/alpha/tree/main")
    );
    assert_eq!(main.updated_at, None);
    assert_eq!(
        main.version.as_deref(),
        Some("1f0c3a9e5b7d2c4e6a8b0d1f3e5c7a9b2d4f6e8a")
    );
    assert_eq!(
        main.fields,
        json!({
            "repository": "github.com/octo/alpha",
            "branch": "main",
            "protected": true,
            "commit": "1f0c3a9e5b7d2c4e6a8b0d1f3e5c7a9b2d4f6e8a",
        })
    );
    let spaced = &first.upserts[1];
    assert_eq!(spaced.id, "github.com/octo/alpha@feat/x y");
    assert_eq!(spaced.title, "feat/x y");
    assert!(
        spaced.url.as_deref().unwrap().ends_with("/tree/feat/x%20y"),
        "{:?}",
        spaced.url
    );
    assert_eq!(spaced.fields["protected"], json!(false));

    let second = sync(&host, "branch", first.next_cursor.as_deref(), both()).unwrap();
    assert!(!second.done && !second.snapshot_complete);
    assert_eq!(second.upserts.len(), 1);
    assert_eq!(second.upserts[0].id, "github.com/octo/alpha@release/1.0");

    let third = sync(&host, "branch", second.next_cursor.as_deref(), both()).unwrap();
    assert!(third.done && third.snapshot_complete);
    assert_eq!(third.upserts.len(), 1);
    assert_eq!(third.upserts[0].id, "github.com/octo/beta@trunk");
    assert_eq!(
        third.upserts[0].fields["repository"],
        json!("github.com/octo/beta")
    );
    assert_eq!(host.urls(), [ALPHA, ALPHA_PAGE2, BETA]);
    assert_all_standard(&host);

    // After the snapshot the next call begins again at the first repository.
    let again = sync(&host, "branch", third.next_cursor.as_deref(), both()).unwrap();
    assert!(!again.done && !again.snapshot_complete);
    assert_eq!(host.urls().last().unwrap(), ALPHA);
}

#[test]
fn no_repositories_is_a_complete_empty_listing_of_branches() {
    let host = Scripted::new();
    let page = sync(&host, "branch", None, settings(&[])).unwrap();
    assert!(page.upserts.is_empty());
    assert!(page.done && page.snapshot_complete);
    assert!(host.requests().is_empty());
}

#[test]
fn a_refused_next_link_is_an_error_for_branches_too() {
    let host = Scripted::new().on(
        ALPHA,
        200,
        &[(
            "Link",
            "<https://evil.example/branches?page=2>; rel=\"next\"",
        )],
        fixture("branches_page1.json"),
    );
    let err = sync(&host, "branch", None, settings(&["octo/alpha"])).unwrap_err();
    assert!(matches!(err, PluginError::Other { .. }), "{err:?}");
    assert_eq!(host.urls(), [ALPHA]);
}

#[test]
fn a_branch_of_a_repository_written_in_capitals_has_a_lower_case_parent() {
    let url = "https://api.github.com/repos/Octo/Alpha/branches?per_page=100";
    let host = Scripted::new().ok(url, fixture("branches_page2.json"));
    let page = sync(&host, "branch", None, settings(&["Octo/Alpha"])).unwrap();
    let branch = &page.upserts[0];
    assert_eq!(branch.id, "github.com/octo/alpha@release/1.0");
    assert_eq!(branch.fields["repository"], json!("github.com/octo/alpha"));
    assert_eq!(
        branch.url.as_deref(),
        Some("https://github.com/Octo/Alpha/tree/release/1.0")
    );
}

#[test]
fn an_answer_that_is_not_a_list_is_an_error() {
    let host = Scripted::new().ok(ALPHA, b"{}".to_vec());
    let err = sync(&host, "branch", None, settings(&["octo/alpha"])).unwrap_err();
    assert!(matches!(err, PluginError::Other { .. }), "{err:?}");
}
