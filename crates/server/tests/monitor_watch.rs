//! What a monitor watches: how a target and a filter become, per resource, a
//! checked filter; the records of a shape; and the sources' fake.

#[path = "common/monitors.rs"]
mod monitors_support;

use std::sync::Arc;

use chrono::{DateTime, Utc};
use monitors_support::{item, manifest, time, watched, FakeSources, AT};
use serde_json::json;
use smithagents_core::monitor::MonitorTarget;
use smithagents_plugin_protocol::{Manifest, SortDir};
use smithagents_server::monitors::{
    check_target, depends_on_time, records_by_shape, resolve, ShapeError, ShapeSort, Sources,
    Watched,
};
use smithagents_server::store::{Store, StoreError};

fn plugin_text(id: &str, resources: &str) -> String {
    format!(
        "id = \"{id}\"\nname = \"{id}\"\nversion = \"0.1.0\"\ncontract = 1\nhost = \"in-process\"\n{resources}"
    )
}

/// A ticket resource whose status values carry categories and whose
/// `ref` text field (the reference role) can be filtered.
const TICKETS: &str = r#"
[[resources]]
kind = "ticket"
label = "Tickets"
interval_secs = 300
shape = "ticket"

[[resources.fields]]
key = "status"
label = "Status"
type = "enum"
role = "status"
values = [
  { value = "open", label = "Open", category = "todo" },
  { value = "reopened", label = "Reopened", category = "todo" },
  { value = "closed", label = "Closed", category = "done" },
]

[[resources.fields]]
key = "ref"
label = "Reference"
type = "text"
role = "reference"
filterable = true
"#;

/// A ticket resource whose status values carry no category and that has no
/// reference field.
const PLAIN_TICKETS: &str = r#"
[[resources]]
kind = "ticket"
label = "Tickets"
interval_secs = 300
shape = "ticket"

[[resources.fields]]
key = "status"
label = "Status"
type = "enum"
role = "status"
values = [
  { value = "new", label = "New" },
  { value = "old", label = "Old" },
]
"#;

/// A change whose reference text field cannot be filtered.
const CHANGES: &str = r#"
[[resources]]
kind = "change"
label = "Changes"
interval_secs = 300
shape = "change"

[[resources.fields]]
key = "status"
label = "Status"
type = "enum"
role = "status"
values = [
  { value = "open", label = "Open", category = "todo" },
  { value = "merged", label = "Merged", category = "done" },
]

[[resources.fields]]
key = "repo"
label = "Repository"
type = "text"
role = "repository"

[[resources.fields]]
key = "branch"
label = "Branch"
type = "text"
role = "branch"

[[resources.fields]]
key = "reference"
label = "Reference"
type = "text"
role = "reference"
"#;

/// Builds whose health values carry tones, except one that carries none.
const BUILDS: &str = r#"
[[resources]]
kind = "build"
label = "Builds"
interval_secs = 300
shape = "monitor"

[[resources.fields]]
key = "health"
label = "Health"
type = "enum"
role = "health"
values = [
  { value = "passing", label = "Passing", tone = "ok" },
  { value = "flaky", label = "Flaky", tone = "warn" },
  { value = "failing", label = "Failing", tone = "error" },
  { value = "mystery", label = "Mystery" },
]
"#;

fn tracker() -> Manifest {
    manifest(&plugin_text("tracker", TICKETS))
}

fn plain() -> Manifest {
    manifest(&plugin_text("plain", PLAIN_TICKETS))
}

fn forge() -> Manifest {
    manifest(&plugin_text("forge", CHANGES))
}

fn dash() -> Manifest {
    manifest(&plugin_text("dash", BUILDS))
}

fn all() -> Vec<Watched> {
    vec![
        watched("tracker", &tracker(), "ticket"),
        watched("plain", &plain(), "ticket"),
        watched("forge", &forge(), "change"),
        watched("dash", &dash(), "build"),
    ]
}

fn shape(name: &str) -> MonitorTarget {
    MonitorTarget::Shape { shape: name.into() }
}

fn resource(plugin_id: &str, kind: &str) -> MonitorTarget {
    MonitorTarget::Resource {
        plugin_id: plugin_id.into(),
        resource: kind.into(),
    }
}

fn canonical_of(r: &smithagents_server::monitors::Resolved, plugin_id: &str) -> Option<String> {
    r.sources
        .iter()
        .find(|s| s.watched.plugin_id == plugin_id)
        .unwrap_or_else(|| panic!("{plugin_id} is not among the sources"))
        .filter
        .as_ref()
        .map(smithagents_plugin_protocol::Filter::canonical)
}

#[test]
fn status_takes_categories_and_becomes_that_resources_own_values() {
    let r = resolve(&shape("ticket"), &json!({"status": ["todo"]}), &all());
    assert_eq!(
        canonical_of(&r, "tracker").as_deref(),
        Some(r#"{"status":["open","reopened"]}"#)
    );
    assert_eq!(r.broken, None);
}

#[test]
fn a_category_no_value_has_matches_nothing_not_everything() {
    let r = resolve(&shape("ticket"), &json!({"status": ["todo"]}), &all());
    assert_eq!(canonical_of(&r, "plain"), None);
    assert!(r.left_out.is_empty());
}

#[test]
fn health_takes_tones_and_an_unlisted_value_never_matches_a_tone() {
    let r = resolve(
        &shape("monitor"),
        &json!({"health": ["ok", "warn"]}),
        &all(),
    );
    assert_eq!(
        canonical_of(&r, "dash").as_deref(),
        Some(r#"{"health":["flaky","passing"]}"#)
    );
    // `mystery` lists no tone: no tone matches it, `neutral` included.
    let r = resolve(&shape("monitor"), &json!({"health": ["neutral"]}), &all());
    assert_eq!(canonical_of(&r, "dash"), None);
}

#[test]
fn a_resource_whose_role_field_cannot_be_filtered_is_left_out_and_named() {
    let r = resolve(
        &shape("change"),
        &json!({"reference": {"contains": "7"}}),
        &all(),
    );
    assert_eq!(
        r.left_out[0].reason,
        "its reference field is not filterable"
    );
    assert_eq!(r.left_out[0].plugin_id, "forge");
    assert_eq!(r.left_out[0].resource, "change");
    assert!(r.sources.is_empty());

    // A resource without the role's field is named too.
    let r = resolve(
        &shape("ticket"),
        &json!({"reference": {"contains": "7"}}),
        &all(),
    );
    assert_eq!(r.left_out.len(), 1);
    assert_eq!(r.left_out[0].plugin_id, "plain");
    assert_eq!(r.left_out[0].reason, "it has no reference field");
    assert_eq!(
        canonical_of(&r, "tracker").as_deref(),
        Some(r#"{"ref":{"contains":"7"}}"#)
    );

    // A condition of another kind than the field takes.
    let r = resolve(&shape("ticket"), &json!({"reference": true}), &all());
    assert!(r.left_out.iter().any(|l| l.plugin_id == "tracker"
        && l.reason == "its reference field takes another kind of condition"));
}

#[test]
fn a_key_that_is_not_a_role_refuses_a_shape_filter_and_a_resource_filter_is_read_as_it_is() {
    let not_a_role = json!({"status": ["todo"], "summary": {"contains": "x"}});
    let r = resolve(&shape("ticket"), &not_a_role, &all());
    assert_eq!(
        r.broken,
        Some("the filter no longer fits the resource's fields, so the monitor is not evaluated")
    );
    assert_eq!(
        check_target(&shape("ticket"), &not_a_role, &all()),
        Err("a filter on a shape names roles: one key is not a role".to_owned())
    );

    // On one resource the keys are its own field keys, values as written.
    let r = resolve(
        &resource("tracker", "ticket"),
        &json!({"status": ["todo"]}),
        &all(),
    );
    assert_eq!(r.broken, None);
    assert_eq!(
        canonical_of(&r, "tracker").as_deref(),
        Some(r#"{"status":["todo"]}"#)
    );

    // A key the resource does not have no longer fits it.
    let r = resolve(
        &resource("tracker", "ticket"),
        &json!({"nope": [1]}),
        &all(),
    );
    assert_eq!(
        r.broken,
        Some("the filter no longer fits the resource's fields, so the monitor is not evaluated")
    );
    // A resource nobody declares is not loaded.
    let r = resolve(&resource("tracker", "nothing"), &json!({}), &all());
    assert_eq!(
        r.broken,
        Some("the plugin or resource it watches is not loaded")
    );
    assert!(r.sources.is_empty());
}

#[test]
fn a_condition_on_a_clock_depends_on_time_and_one_on_a_value_does_not() {
    let by_clock = resolve(
        &resource("tracker", "ticket"),
        &json!({"updated_at": {"older_than": "3d"}}),
        &all(),
    );
    assert!(depends_on_time(&by_clock.sources));
    let by_newer = resolve(
        &shape("ticket"),
        &json!({"updated_at": {"newer_than": "1h"}, "status": ["todo"]}),
        &all(),
    );
    assert!(depends_on_time(&by_newer.sources));
    let by_value = resolve(
        &resource("tracker", "ticket"),
        &json!({"status": ["open"], "updated_at": {"after": "2026-01-01T00:00:00Z"}}),
        &all(),
    );
    assert!(!depends_on_time(&by_value.sources));
    assert!(!depends_on_time(&[]));
}

#[test]
fn check_target_names_each_refusal_by_its_sentence() {
    let ok = check_target(
        &resource("tracker", "ticket"),
        &json!({"status": ["open"]}),
        &all(),
    );
    assert_eq!(ok, Ok(()));
    assert_eq!(
        check_target(&shape("ticket"), &json!({"status": ["todo"]}), &all()),
        Ok(())
    );
    assert_eq!(
        check_target(&resource("tracker", "nothing"), &json!({}), &all()),
        Err("the monitor names a resource that no plugin declares".to_owned())
    );
    assert_eq!(
        check_target(&shape("gizmo"), &json!({}), &all()),
        Err("the monitor names a shape this daemon does not know".to_owned())
    );
    // The sentence names a field key and never a value.
    let bad = check_target(
        &resource("tracker", "ticket"),
        &json!({"ref": {"contains": "SECRET", "x": 1}}),
        &all(),
    );
    match bad {
        Err(sentence) => {
            assert!(
                sentence.starts_with("the filter is not valid: "),
                "{sentence}"
            );
            assert!(sentence.contains("ref"), "{sentence}");
            assert!(!sentence.contains("SECRET"), "{sentence}");
        }
        Ok(()) => panic!("a condition with an unknown part was accepted"),
    }
    // A status that is not a list of names.
    assert!(check_target(&shape("ticket"), &json!({"status": "todo"}), &all()).is_err());
    assert!(check_target(&shape("ticket"), &json!([]), &all()).is_err());
}

#[test]
fn a_typo_in_a_category_or_tone_is_refused_without_the_value_and_known_names_pass() {
    let typo = check_target(&shape("ticket"), &json!({"status": ["todoo"]}), &all());
    assert_eq!(
        typo,
        Err("the filter's status names a category this daemon does not know".to_owned())
    );
    let tone = check_target(&shape("monitor"), &json!({"health": ["fine"]}), &all());
    assert_eq!(
        tone,
        Err("the filter's health names a tone this daemon does not know".to_owned())
    );
    assert_eq!(
        check_target(
            &shape("monitor"),
            &json!({"health": ["ok", "error"]}),
            &all()
        ),
        Ok(())
    );
    // The lenient readers: a name a newer build knows matches nothing here.
    let r = resolve(&shape("ticket"), &json!({"status": ["todoo"]}), &all());
    assert_eq!(r.broken, None);
}

#[test]
fn a_bad_updated_at_on_a_shape_is_refused_whatever_the_resources() {
    let bad = json!({"updated_at": {"older_than": "soon"}});
    // No resource of the shape at all.
    let refused = check_target(&shape("branch"), &bad, &all());
    assert!(matches!(&refused, Err(s) if s.starts_with("the filter is not valid: ")));
    // An earlier key (status runs first) leaves every resource out.
    let left = json!({"reference": {"contains": "x"}, "updated_at": {"older_than": "soon"}});
    let refused = check_target(&shape("change"), &left, &all());
    assert!(matches!(&refused, Err(s) if s.starts_with("the filter is not valid: ")));
    let good = json!({"updated_at": {"older_than": "3d"}});
    assert_eq!(check_target(&shape("branch"), &good, &all()), Ok(()));
}

#[test]
fn a_persons_filter_with_a_hidden_character_or_over_4096_bytes_is_refused() {
    assert_eq!(
        check_target(
            &resource("tracker", "ticket"),
            &json!({"status": ["open\u{200b}"]}),
            &all()
        ),
        Err("the filter holds a text that is blank or has a hidden character".to_owned())
    );
    assert_eq!(
        check_target(
            &resource("tracker", "ticket"),
            &json!({"status": [" "]}),
            &all()
        ),
        Err("the filter holds a text that is blank or has a hidden character".to_owned())
    );
    let long: Vec<String> = (0..45)
        .map(|n| format!("{n:02}{}", "a".repeat(98)))
        .collect();
    assert_eq!(
        check_target(
            &resource("tracker", "ticket"),
            &json!({ "status": long }),
            &all()
        ),
        Err("the filter is longer than 4096 bytes".to_owned())
    );
    // A shape's filter is held to the same two limits.
    assert_eq!(
        check_target(
            &shape("ticket"),
            &json!({"reference": {"contains": "\u{7}"}}),
            &all()
        ),
        Err("the filter holds a text that is blank or has a hidden character".to_owned())
    );
}

#[test]
fn debug_of_what_resolve_gives_holds_no_filter_value() {
    let raw = json!({"ref": {"contains": "SECRET"}});
    let r = resolve(&resource("tracker", "ticket"), &raw, &all());
    assert!(r.sources[0].filter.is_some());
    let shown = format!("{r:?} {r:#?} {:?} {:#?}", r.sources[0], r.sources[0]);
    assert!(!shown.contains("SECRET"), "{shown}");
    assert!(shown.contains("tracker"), "{shown}");

    let r = resolve(
        &shape("ticket"),
        &json!({"reference": {"contains": "SECRET"}}),
        &all(),
    );
    assert!(!r.left_out.is_empty());
    let shown = format!("{r:?} {r:#?}");
    assert!(!shown.contains("SECRET"), "{shown}");
}

#[test]
fn the_fake_sources_answer_the_clocks_now_unless_a_test_set_a_last_sync() {
    let now: Arc<std::sync::Mutex<DateTime<Utc>>> = Arc::new(std::sync::Mutex::new(time(AT)));
    let clock_now = Arc::clone(&now);
    let sources = FakeSources::new(Arc::new(move || {
        *clock_now
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }));
    sources.add(watched("tracker", &tracker(), "ticket"));
    sources.add(watched("forge", &forge(), "change"));
    sources.declare_all("tracker", &tracker());

    *now.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = time("2026-12-06T08:00:00Z");
    sources.set_last_ok_at("forge", "change", None);
    let seen = sources.watched();
    assert_eq!(seen[0].last_ok_at, Some(time("2026-12-06T08:00:00Z")));
    assert_eq!(seen[1].last_ok_at, None);

    sources.set_usable("tracker", false);
    sources.set_listing("tracker", "ticket", true);
    let seen = sources.watched();
    assert!(!seen[0].usable);
    assert!(seen[0].listing);
    assert!(sources.declared().is_empty());
}

/// A store in a temporary directory (its cache database beside it).
async fn file_store() -> Result<(tempfile::TempDir, Store), StoreError> {
    let dir = tempfile::tempdir().map_err(|e| StoreError::Corrupt(e.to_string()))?;
    let store = Store::open(&dir.path().join("s.db")).await?;
    Ok((dir, store))
}

async fn store_items(
    store: &Store,
    plugin: &str,
    manifest: &Manifest,
    kind: &str,
    items: Vec<smithagents_plugin_protocol::Item>,
) -> Result<(), StoreError> {
    let page = smithagents_plugin_protocol::SyncPage::new(items);
    store
        .apply_page(plugin, kind, "run", &page, time(AT), None, false, manifest)
        .await
        .map(|_| ())
}

fn ids(records: &smithagents_core::monitor::ShapeRecords) -> Vec<String> {
    records
        .records
        .iter()
        .map(|r| format!("{}:{}", r.plugin_id, r.item.id))
        .collect()
}

/// A store holding two plugins' tickets (three in all, a day apart), and the
/// resources of those two, of a third plugin's tickets that has no
/// reference field, and of a plugin of another shape.
async fn seeded() -> (tempfile::TempDir, Store, Vec<Watched>) {
    let (dir, store) = file_store()
        .await
        .unwrap_or_else(|e| panic!("the store did not open: {e}"));
    let other = manifest(&plugin_text("other", TICKETS));
    let day = |d: u32| format!("2026-11-{d:02}T10:00:00Z");
    store_items(
        &store,
        "tracker",
        &tracker(),
        "ticket",
        vec![
            item(
                "b1",
                json!({"status": "open", "ref": "ref-1"}),
                Some(&day(3)),
            ),
            item(
                "d1",
                json!({"status": "closed", "ref": "ref-2"}),
                Some(&day(5)),
            ),
        ],
    )
    .await
    .unwrap_or_else(|e| panic!("tracker did not store: {e}"));
    store_items(
        &store,
        "other",
        &other,
        "ticket",
        vec![item(
            "a2",
            json!({"status": "reopened", "ref": "ref-3"}),
            Some(&day(4)),
        )],
    )
    .await
    .unwrap_or_else(|e| panic!("other did not store: {e}"));
    let all = vec![
        watched("tracker", &tracker(), "ticket"),
        watched("other", &other, "ticket"),
        watched("plain", &plain(), "ticket"),
        watched("forge", &forge(), "change"),
    ];
    (dir, store, all)
}

#[tokio::test]
async fn records_by_shape_merges_the_resources_in_the_order_asked_and_says_what_it_left_out() {
    let (_dir, store, all) = seeded().await;
    let now = time(AT);

    // Newest first, two of three: more is true; the plain tickets have no
    // reference field, so only a filter on it names them.
    let first = records_by_shape(
        &store,
        &all,
        "ticket",
        None,
        ShapeSort::UpdatedAt(SortDir::Desc),
        2,
        now,
    )
    .await
    .unwrap_or_else(|e| panic!("the first query failed: {e}"));
    assert_eq!(ids(&first), ["tracker:d1", "other:a2"]);
    assert!(first.more);
    assert!(first.left_out.is_empty());
    assert_eq!(first.records[0].resource, "ticket");

    // Title order, all three: nothing more.
    let by_title = records_by_shape(
        &store,
        &all,
        "ticket",
        None,
        ShapeSort::Title(SortDir::Asc),
        50,
        now,
    )
    .await
    .unwrap_or_else(|e| panic!("the title query failed: {e}"));
    assert_eq!(ids(&by_title), ["other:a2", "tracker:b1", "tracker:d1"]);
    assert!(!by_title.more);

    // A filter on a role: categories become each resource's own values, and
    // the resource with no such field is named.
    let todo = json!({"status": ["todo"], "reference": {"contains": "ref"}});
    let filtered = records_by_shape(
        &store,
        &all,
        "ticket",
        Some(&todo),
        ShapeSort::UpdatedAt(SortDir::Asc),
        50,
        now,
    )
    .await
    .unwrap_or_else(|e| panic!("the role query failed: {e}"));
    assert_eq!(ids(&filtered), ["tracker:b1", "other:a2"]);
    assert!(!filtered.more);
    assert_eq!(filtered.left_out.len(), 1);
    assert_eq!(filtered.left_out[0].plugin_id, "plain");
    assert_eq!(filtered.left_out[0].reason, "it has no reference field");
}

#[tokio::test]
async fn records_by_shape_finds_nothing_for_an_empty_category_and_refuses_a_non_role() {
    let (_dir, store, all) = seeded().await;
    let now = time(AT);

    // A category no value has matches nothing there.
    let none = json!({"status": ["dropped"]});
    let nothing = records_by_shape(
        &store,
        &all,
        "ticket",
        Some(&none),
        ShapeSort::Title(SortDir::Asc),
        50,
        now,
    )
    .await
    .unwrap_or_else(|e| panic!("the empty query failed: {e}"));
    assert!(nothing.records.is_empty());
    assert!(!nothing.more);

    // Refusals.
    let unknown = records_by_shape(
        &store,
        &all,
        "gizmo",
        None,
        ShapeSort::Title(SortDir::Asc),
        50,
        now,
    )
    .await;
    assert!(matches!(unknown, Err(ShapeError::UnknownShape)));
    let bad = json!({"summary": {"contains": "SECRET"}});
    let refused = records_by_shape(
        &store,
        &all,
        "ticket",
        Some(&bad),
        ShapeSort::Title(SortDir::Asc),
        50,
        now,
    )
    .await;
    match refused {
        Err(ShapeError::BadFilter(sentence)) => {
            assert_eq!(
                sentence,
                "a filter on a shape names roles: one key is not a role"
            );
        }
        other => panic!("a filter that is not on roles was not refused: {other:?}"),
    }
}

#[tokio::test]
async fn a_shape_with_no_resource_answers_nothing_and_a_page_is_cut_at_the_limit() {
    let (_dir, store) = file_store()
        .await
        .unwrap_or_else(|e| panic!("the store did not open: {e}"));
    let now = time(AT);
    let none = records_by_shape(
        &store,
        &all(),
        "branch",
        None,
        ShapeSort::Title(SortDir::Asc),
        5,
        now,
    )
    .await
    .unwrap_or_else(|e| panic!("the query failed: {e}"));
    assert!(none.records.is_empty() && !none.more && none.left_out.is_empty());

    // Two resources whose pages are each full: the merge cuts and says more.
    let other = manifest(&plugin_text("other", TICKETS));
    let items = |prefix: &str| -> Vec<smithagents_plugin_protocol::Item> {
        (1..=3)
            .map(|n| {
                item(
                    &format!("{prefix}{n}"),
                    json!({"status": "open"}),
                    Some(&format!("2026-11-0{n}T10:00:00Z")),
                )
            })
            .collect()
    };
    store_items(&store, "tracker", &tracker(), "ticket", items("t"))
        .await
        .unwrap_or_else(|e| panic!("tracker did not store: {e}"));
    store_items(&store, "other", &other, "ticket", items("o"))
        .await
        .unwrap_or_else(|e| panic!("other did not store: {e}"));
    let pair = vec![
        watched("tracker", &tracker(), "ticket"),
        watched("other", &other, "ticket"),
    ];
    let page = records_by_shape(
        &store,
        &pair,
        "ticket",
        None,
        ShapeSort::UpdatedAt(SortDir::Asc),
        3,
        now,
    )
    .await
    .unwrap_or_else(|e| panic!("the query failed: {e}"));
    assert_eq!(page.records.len(), 3);
    assert!(page.more);
    let exact = records_by_shape(
        &store,
        &pair,
        "ticket",
        None,
        ShapeSort::UpdatedAt(SortDir::Asc),
        6,
        now,
    )
    .await
    .unwrap_or_else(|e| panic!("the query failed: {e}"));
    assert_eq!(exact.records.len(), 6);
    assert!(!exact.more);
}
