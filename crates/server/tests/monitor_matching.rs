//! What a monitor can ask of the plugin cache: how many records match a
//! filter, and which of some ids still do. Both are written with the items
//! listing's own conditions, so the grammar has one meaning.

use chrono::{DateTime, Utc};
use serde_json::{json, Value};
use smithagents_plugin_protocol::{Filter, Item, Manifest, ResourceDecl, SortDir, SyncPage};
use smithagents_server::store::{ItemsQuery, Store, StoreError};

const AT: &str = "2026-11-26T10:00:00Z";
const PLUGIN: &str = "p";

fn time(s: &str) -> DateTime<Utc> {
    s.parse()
        .unwrap_or_else(|e| panic!("a test time {s:?} does not parse: {e}"))
}

fn typed_manifest() -> Manifest {
    Manifest::parse(include_str!(
        "../../plugin-protocol/tests/fixtures/typed.toml"
    ))
    .unwrap_or_else(|e| panic!("the typed fixture does not parse: {e}"))
}

fn typed_resource() -> ResourceDecl {
    typed_manifest()
        .resource("issue")
        .unwrap_or_else(|| panic!("the typed fixture has no issue"))
        .clone()
}

/// A store in a temporary directory (its cache database beside it).
async fn file_store() -> Result<(tempfile::TempDir, Store), StoreError> {
    let dir = tempfile::tempdir().map_err(|e| StoreError::Corrupt(e.to_string()))?;
    let store = Store::open(&dir.path().join("s.db")).await?;
    Ok((dir, store))
}

/// Stores one page of `kind` for `plugin`, outside any listing.
async fn apply_for(
    store: &Store,
    plugin: &str,
    kind: &str,
    upserts: Vec<Item>,
    deletes: &[&str],
) -> Result<(), StoreError> {
    let page = SyncPage::new(upserts).with_deletes(deletes.iter().map(|s| (*s).into()).collect());
    store
        .apply_page(
            plugin,
            kind,
            "run",
            &page,
            time(AT),
            None,
            false,
            &typed_manifest(),
        )
        .await
        .map(|_| ())
}

fn issue(id: &str, fields: Value, updated: Option<&str>) -> Item {
    Item::new(id, id.to_uppercase())
        .with_fields(fields)
        .with_updated_at(updated.map(time))
}

/// The ids of every page of the listing for `filter`, walked to its end.
async fn listed(
    store: &Store,
    decl: &ResourceDecl,
    filter: &Filter,
    now: DateTime<Utc>,
) -> Result<Vec<String>, StoreError> {
    let mut seen = Vec::new();
    let mut after: Option<String> = None;
    for _ in 0..100 {
        let query = ItemsQuery {
            limit: 2,
            after: after.as_deref(),
            q: None,
            sort: ("updated_at", SortDir::Desc),
            filter: Some(filter),
            parent: None,
        };
        let page = store.list_items(PLUGIN, decl, &query, now).await?;
        seen.extend(page.items.into_iter().map(|i| i.id));
        match page.next {
            Some(n) => after = Some(n),
            None => return Ok(seen),
        }
    }
    Err(StoreError::Corrupt("the listing did not end".into()))
}

/// Six issues with something to say about every kind of field.
async fn seeded() -> Result<(tempfile::TempDir, Store), StoreError> {
    let (dir, store) = file_store().await?;
    let now = time(AT);
    let ago = |days: i64| (now - chrono::TimeDelta::days(days)).to_rfc3339();
    let items = vec![
        issue(
            "#1",
            json!({"status": "open", "labels": ["bug", "ui"], "private": true,
                   "comments": 0, "summary": "Crash on start",
                   "created_at": ago(10), "repository": "r1"}),
            Some(&ago(10)),
        ),
        issue(
            "#2",
            json!({"status": "closed", "labels": ["ui"], "private": false,
                   "comments": 5, "summary": "Typo", "created_at": ago(1),
                   "repository": "r2"}),
            Some(&ago(1)),
        ),
        issue(
            "#3",
            json!({"status": "open", "labels": ["bug"], "private": false,
                   "comments": 12, "summary": "crash again",
                   "created_at": ago(3), "repository": "r2"}),
            Some(&ago(3)),
        ),
        issue("#4", json!({"status": "open"}), None),
        issue(
            "#5",
            json!({"status": "closed", "comments": 7, "created_at": ago(40)}),
            Some(&ago(40)),
        ),
        issue("#6", json!({}), Some(&ago(2))),
    ];
    apply_for(&store, PLUGIN, "issue", items, &[]).await?;
    Ok((dir, store))
}

#[tokio::test]
async fn count_matching_agrees_with_the_listing_for_every_kind_of_condition() {
    let (_dir, store) = seeded()
        .await
        .unwrap_or_else(|e| panic!("the store did not seed: {e}"));
    let decl = typed_resource();
    let now = time(AT);
    // Each filter and the ids it selects; only the last is meant to be empty.
    let filters: [(Value, &[&str]); 15] = [
        (json!({"status": ["open"]}), &["#1", "#3", "#4"]),
        (json!({"labels": ["bug", "ui"]}), &["#1", "#2", "#3"]),
        (json!({"private": true}), &["#1"]),
        (json!({"private": false}), &["#2", "#3"]),
        (json!({"comments": {"min": 5, "max": 11}}), &["#2", "#5"]),
        (json!({"summary": {"contains": "CRASH"}}), &["#1", "#3"]),
        (
            json!({"created_at": {"after": "2026-11-01T00:00:00Z"}}),
            &["#1", "#2", "#3"],
        ),
        (
            json!({"created_at": {"before": "2026-11-01T00:00:00Z"}}),
            &["#5"],
        ),
        (json!({"created_at": {"older_than": "5d"}}), &["#1", "#5"]),
        (json!({"created_at": {"newer_than": "5d"}}), &["#2", "#3"]),
        (json!({"updated_at": {"older_than": "5d"}}), &["#1", "#5"]),
        (
            json!({"updated_at": {"newer_than": "5d"}}),
            &["#2", "#3", "#6"],
        ),
        (json!({"repository": "r2"}), &["#2", "#3"]),
        (
            json!({"status": ["open"], "labels": ["bug"]}),
            &["#1", "#3"],
        ),
        (json!({"status": ["nothing-has-this"]}), &[]),
    ];
    for (raw, expected) in filters {
        let filter =
            Filter::parse(&raw, &decl).unwrap_or_else(|e| panic!("{raw} does not parse: {e}"));
        let mut walked = listed(&store, &decl, &filter, now)
            .await
            .unwrap_or_else(|e| panic!("{raw} did not list: {e}"));
        walked.sort();
        assert_eq!(walked, expected, "{raw}");
        let counted = store
            .count_matching(PLUGIN, &decl, Some(&filter), now)
            .await
            .unwrap_or_else(|e| panic!("{raw} did not count: {e}"));
        assert_eq!(Ok(counted), u64::try_from(expected.len()), "{raw}");
    }
    // Neither no filter nor an empty one narrows anything.
    let empty = Filter::parse(&json!({}), &decl).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(
        store.count_matching(PLUGIN, &decl, None, now).await.ok(),
        Some(6)
    );
    assert_eq!(
        store
            .count_matching(PLUGIN, &decl, Some(&empty), now)
            .await
            .ok(),
        Some(6)
    );
}

#[tokio::test]
async fn matching_among_keeps_the_order_of_its_ids_and_drops_the_gone_and_the_unmatched() {
    let (_dir, store) = seeded()
        .await
        .unwrap_or_else(|e| panic!("the store did not seed: {e}"));
    apply_for(&store, PLUGIN, "issue", vec![], &["#5"])
        .await
        .unwrap_or_else(|e| panic!("the delete failed: {e}"));
    let decl = typed_resource();
    let filter = Filter::parse(&json!({"status": ["open"]}), &decl)
        .unwrap_or_else(|e| panic!("the filter does not parse: {e}"));
    // A matching one, a record that no longer matches, a deleted one, one
    // that never existed, a matching one.
    let ids: Vec<String> = ["#3", "#2", "#5", "#nope", "#1"]
        .iter()
        .map(|s| (*s).to_string())
        .collect();
    let kept = store
        .matching_among(PLUGIN, &decl, Some(&filter), &ids, time(AT))
        .await
        .unwrap_or_else(|e| panic!("matching_among failed: {e}"));
    assert_eq!(kept, ["#3", "#1"]);
    // Without a filter every record that exists is kept.
    let all = store
        .matching_among(PLUGIN, &decl, None, &ids, time(AT))
        .await
        .unwrap_or_else(|e| panic!("matching_among failed: {e}"));
    assert_eq!(all, ["#3", "#2", "#1"]);
    // No ids, nothing.
    let none = store
        .matching_among(PLUGIN, &decl, None, &[], time(AT))
        .await
        .unwrap_or_else(|e| panic!("matching_among failed: {e}"));
    assert!(none.is_empty());
}

#[tokio::test]
async fn more_than_500_ids_is_a_bad_query_and_another_plugins_records_never_match() {
    let (_dir, store) = seeded()
        .await
        .unwrap_or_else(|e| panic!("the store did not seed: {e}"));
    let decl = typed_resource();
    let now = time(AT);

    let at_limit: Vec<String> = (0..500).map(|n| format!("#{n}")).collect();
    assert!(store
        .matching_among(PLUGIN, &decl, None, &at_limit, now)
        .await
        .is_ok());
    let too_many: Vec<String> = (0..501).map(|n| format!("#{n}")).collect();
    let refused = store
        .matching_among(PLUGIN, &decl, None, &too_many, now)
        .await;
    assert!(
        matches!(refused, Err(StoreError::BadQuery(r)) if r == "more than 500 ids asked about at once"),
        "{refused:?}"
    );

    // Another plugin's `issue` of the same kind does not mix.
    apply_for(
        &store,
        "other",
        "issue",
        vec![
            issue("#1", json!({"status": "open"}), None),
            issue("#9", json!({}), None),
        ],
        &[],
    )
    .await
    .unwrap_or_else(|e| panic!("the other plugin's page failed: {e}"));
    assert_eq!(
        store.count_matching(PLUGIN, &decl, None, now).await.ok(),
        Some(6)
    );
    assert_eq!(
        store.count_matching("other", &decl, None, now).await.ok(),
        Some(2)
    );
    let among = store
        .matching_among(
            "other",
            &decl,
            None,
            &["#1".into(), "#2".into(), "#9".into()],
            now,
        )
        .await
        .unwrap_or_else(|e| panic!("matching_among failed: {e}"));
    assert_eq!(among, ["#1", "#9"]);

    // A condition the resource does not allow is a bad query, for both.
    let unfilterable = Filter::parse(&json!({"status": ["open"]}), &decl)
        .unwrap_or_else(|e| panic!("the filter does not parse: {e}"));
    let untyped = Manifest::parse(
        "id = \"untyped\"\nname = \"Untyped\"\nversion = \"0.1.0\"\ncontract = 1\nhost = \"in-process\"\n\n\
         [[resources]]\nkind = \"issue\"\nlabel = \"Issues\"\ninterval_secs = 60\n",
    )
    .unwrap_or_else(|e| panic!("the untyped manifest does not parse: {e}"));
    let bare = untyped
        .resource("issue")
        .unwrap_or_else(|| panic!("no issue"))
        .clone();
    let counted = store
        .count_matching(PLUGIN, &bare, Some(&unfilterable), now)
        .await;
    assert!(
        matches!(counted, Err(StoreError::BadQuery(_))),
        "{counted:?}"
    );
    let asked = store
        .matching_among(PLUGIN, &bare, Some(&unfilterable), &["#1".into()], now)
        .await;
    assert!(matches!(asked, Err(StoreError::BadQuery(_))), "{asked:?}");
    // No ids to ask about does not excuse a condition the resource refuses.
    let none = store
        .matching_among(PLUGIN, &bare, Some(&unfilterable), &[], now)
        .await;
    assert!(matches!(none, Err(StoreError::BadQuery(_))), "{none:?}");
}
