use std::collections::BTreeMap;

use serde_json::json;
use smithagents_plugin_protocol::chrono::{TimeZone, Utc};
use smithagents_plugin_protocol::*;

fn typed_manifest() -> Manifest {
    Manifest::parse(include_str!("fixtures/typed.toml")).unwrap()
}

fn typed_resource() -> ResourceDecl {
    typed_manifest().resource("issue").unwrap().clone()
}

/// A resource whose one field is a filterable link, which the typed
/// fixture does not have.
fn linked_resource() -> ResourceDecl {
    let text = r#"
id = "linked"
name = "Linked"
version = "0.1.0"
contract = 1
host = "in-process"

[[resources]]
kind = "page"
label = "Pages"
interval_secs = 60

[[resources.fields]]
key = "home"
label = "Home page"
type = "link"
filterable = true
"#;
    Manifest::parse(text)
        .unwrap()
        .resource("page")
        .unwrap()
        .clone()
}

#[test]
fn the_typed_fixture_is_what_the_plan_says() {
    let m = typed_manifest();
    let r = typed_resource();
    let keys = |pick: fn(&FieldDecl) -> bool| -> Vec<&str> {
        r.fields
            .iter()
            .filter(|f| pick(f))
            .map(|f| f.key.as_str())
            .collect()
    };
    assert_eq!(keys(|f| f.sortable), ["comments", "created_at"]);
    assert_eq!(
        keys(|f| f.filterable),
        [
            "status",
            "labels",
            "private",
            "comments",
            "summary",
            "created_at",
            "repository"
        ]
    );
    assert_eq!(m.notes().len(), 1, "{:?}", m.notes());
    assert!(matches!(&m.notes()[0], ManifestNote::UnknownRole { field, .. } if field == "plain"));
}

#[test]
fn each_field_type_takes_its_own_condition() {
    let r = typed_resource(); // the typed test fixture's "issue"
    let f = Filter::parse(
        &json!({
            "status": ["open", "draft"], "labels": ["bug"], "private": true,
            "summary": { "contains": "crash" }, "comments": { "min": 1 },
            "created_at": { "after": "2026-01-01T00:00:00Z" }, "repository": "github.com/octo/alpha",
            "updated_at": { "older_than": "3d" }
        }),
        &r,
    )
    .unwrap();
    let got: BTreeMap<_, _> = f.conditions().collect();
    assert_eq!(got.len(), 8);
    assert_eq!(
        got["status"],
        &Condition::AnyOf(vec!["open".into(), "draft".into()])
    );
    assert_eq!(got["labels"], &Condition::AnyOf(vec!["bug".into()]));
    assert_eq!(got["private"], &Condition::Is(true));
    assert_eq!(got["summary"], &Condition::Contains("crash".into()));
    assert_eq!(
        got["comments"],
        &Condition::Range {
            min: Some(1.0),
            max: None
        }
    );
    assert_eq!(
        got["created_at"],
        &Condition::Time {
            after: Some(Utc.with_ymd_and_hms(2026, 1, 1, 0, 0, 0).unwrap()),
            before: None,
            older_than: None,
            newer_than: None
        }
    );
    assert_eq!(
        got["repository"],
        &Condition::Ref("github.com/octo/alpha".into())
    );
    assert!(matches!(
        got["updated_at"],
        Condition::Time {
            older_than: Some(Span { secs: 259_200, .. }),
            ..
        }
    ));
    assert!(!f.is_empty());
    assert!(Filter::default().is_empty());
}

#[test]
fn a_link_takes_contains() {
    let f = Filter::parse(
        &json!({ "home": { "contains": "example.com" } }),
        &linked_resource(),
    )
    .unwrap();
    let got: Vec<_> = f.conditions().collect();
    assert_eq!(got, [("home", &Condition::Contains("example.com".into()))]);
}

#[test]
fn ranges_and_times_take_any_of_their_bounds() {
    let r = typed_resource();
    let one = |raw| {
        let f = Filter::parse(&raw, &r).unwrap();
        let (_, c) = f.conditions().next().unwrap();
        c.clone()
    };
    assert_eq!(
        one(json!({ "comments": { "max": 9 } })),
        Condition::Range {
            min: None,
            max: Some(9.0)
        }
    );
    assert_eq!(
        one(json!({ "comments": { "min": -1.5, "max": 9 } })),
        Condition::Range {
            min: Some(-1.5),
            max: Some(9.0)
        }
    );
    // A time with an offset is the same instant in UTC.
    assert_eq!(
        one(json!({ "created_at": { "before": "2026-03-10T02:00:00+02:00", "newer_than": "1h" } })),
        Condition::Time {
            after: None,
            before: Some(Utc.with_ymd_and_hms(2026, 3, 10, 0, 0, 0).unwrap()),
            older_than: None,
            newer_than: Some(Span::from_secs(3600))
        }
    );
    assert!(matches!(
        one(json!({ "updated_at": {
            "after": "2026-01-01T00:00:00Z", "before": "2026-02-01T00:00:00Z",
            "older_than": "1d", "newer_than": "2w"
        } })),
        Condition::Time {
            after: Some(_),
            before: Some(_),
            older_than: Some(Span { secs: 86_400, .. }),
            newer_than: Some(Span {
                secs: 1_209_600,
                ..
            })
        }
    ));
}

#[test]
fn the_refusals() {
    let r = typed_resource();
    let e = |v| Filter::parse(&v, &r).unwrap_err();
    let wrong = |v, key: &str| match e(v) {
        FilterError::WrongCondition { field, .. } => assert_eq!(field, key),
        other => panic!("{key}: {other:?}"),
    };
    assert_eq!(e(json!([])), FilterError::NotAnObject);
    assert_eq!(e(json!(null)), FilterError::NotAnObject);
    assert_eq!(
        e(json!({"nope": true})),
        FilterError::UnknownField("nope".into())
    );
    assert_eq!(
        e(json!({"plain": ["x"]})),
        FilterError::NotFilterable("plain".into())
    ); // declared, not filterable
    assert_eq!(
        e(json!({"home": {"contains": "x"}})),
        FilterError::NotFilterable("home".into())
    );
    // Members of every item: only `updated_at` filters.
    for key in ["id", "title", "url"] {
        assert_eq!(
            e(json!({ key: "x" })),
            FilterError::NotFilterable(key.into())
        );
    }

    assert!(matches!(
        e(json!({"status": "open"})),
        FilterError::WrongCondition { .. }
    ));
    assert!(matches!(
        e(json!({"comments": {}})),
        FilterError::WrongCondition { .. }
    ));
    wrong(json!({"status": []}), "status");
    wrong(json!({"labels": ["bug", 3]}), "labels");
    wrong(json!({"private": "true"}), "private");
    wrong(json!({"summary": "crash"}), "summary");
    wrong(json!({"summary": {"contains": ""}}), "summary");
    wrong(
        json!({"summary": {"contains": "crash", "case": true}}),
        "summary",
    );
    wrong(json!({"comments": {"min": "1"}}), "comments");
    wrong(json!({"comments": {"min": 1, "most": 9}}), "comments");
    wrong(json!({"comments": 1}), "comments");
    wrong(json!({"created_at": {}}), "created_at");
    wrong(json!({"created_at": "2026-01-01T00:00:00Z"}), "created_at");
    wrong(json!({"created_at": {"after": 1767225600}}), "created_at");
    wrong(json!({"created_at": {"since": "3d"}}), "created_at");
    wrong(json!({"updated_at": {"older_than": 3}}), "updated_at");
    wrong(json!({"repository": ""}), "repository");
    wrong(json!({"repository": ["r1"]}), "repository");

    assert_eq!(
        e(json!({"updated_at": {"older_than": "3 days"}})),
        FilterError::BadSpan("updated_at".into())
    );
    assert_eq!(
        e(json!({"created_at": {"newer_than": "0h"}})),
        FilterError::BadSpan("created_at".into())
    );
    assert_eq!(
        e(json!({"created_at": {"after": "yesterday"}})),
        FilterError::BadTime("created_at".into())
    );
    assert_eq!(
        e(json!({"updated_at": {"before": "2026-01-01"}})),
        FilterError::BadTime("updated_at".into())
    );

    let values = |n: usize| (0..n).map(|i| format!("v{i}")).collect::<Vec<_>>();
    assert_eq!(
        e(json!({ "labels": values(51) })),
        FilterError::TooManyValues("labels".into())
    );
    assert_eq!(
        e(json!({ "status": ["a".repeat(129)] })),
        FilterError::ValueTooLong("status".into())
    );
    assert_eq!(
        e(json!({ "summary": { "contains": "é".repeat(257) } })),
        FilterError::ValueTooLong("summary".into())
    );
    assert_eq!(
        e(json!({ "repository": "r".repeat(4097) })),
        FilterError::ValueTooLong("repository".into())
    );
    // Nine conditions are refused before any key is looked at.
    let nine: serde_json::Map<_, _> = (0..9).map(|i| (format!("k{i}"), json!(true))).collect();
    assert_eq!(e(json!(nine)), FilterError::TooManyConditions);
}

#[test]
fn the_limits_hold_up_to_their_bound() {
    let r = typed_resource();
    let ok = |v| Filter::parse(&v, &r).unwrap();
    let values: Vec<_> = (0..50).map(|i| format!("v{i}")).collect();
    ok(json!({ "labels": values }));
    ok(json!({ "status": ["a".repeat(128)] }));
    ok(json!({ "summary": { "contains": "é".repeat(256) } }));
    ok(json!({ "repository": "r".repeat(4096) }));
    // Eight conditions: every filterable field of the fixture, and updated_at.
    let all = ok(json!({
        "status": ["open"], "labels": ["bug"], "private": false, "comments": { "max": 3 },
        "summary": { "contains": "x" }, "created_at": { "newer_than": "9999d" },
        "repository": "r1", "updated_at": { "older_than": "90m" }
    }));
    assert_eq!(all.conditions().count(), 8);
}

#[test]
fn a_toml_date_literal_is_not_a_time() {
    // A view's `where` is read from the manifest, where a date can be
    // written bare; a filter takes times as RFC 3339 strings only.
    let bounds: serde_json::Value = toml::from_str("after = 2026-01-01T00:00:00Z").unwrap();
    let e = Filter::parse(&json!({ "created_at": bounds }), &typed_resource()).unwrap_err();
    assert!(
        matches!(&e, FilterError::WrongCondition { field, .. } if field == "created_at"),
        "{e:?}"
    );
}

#[test]
fn a_toml_infinity_is_not_a_bound() {
    for text in ["min = inf", "max = -inf", "min = nan"] {
        let bounds: serde_json::Value = toml::from_str(text).unwrap();
        let e = Filter::parse(&json!({ "comments": bounds }), &typed_resource()).unwrap_err();
        assert!(
            matches!(&e, FilterError::WrongCondition { field, .. } if field == "comments"),
            "{text}: {e:?}"
        );
    }
}

#[test]
fn each_refusal_names_the_field_and_no_value() {
    let r = typed_resource();
    let marker = "s3cret-marker";
    let cases = [
        (json!({ "status": marker }), "status"),
        (json!({ "status": [marker.repeat(20)] }), "status"),
        (json!({ "labels": vec![marker; 51] }), "labels"),
        (
            json!({ "summary": { "contains": marker.repeat(40) } }),
            "summary",
        ),
        (json!({ "created_at": { "after": marker } }), "created_at"),
        (
            json!({ "updated_at": { "newer_than": marker } }),
            "updated_at",
        ),
        (json!({ "repository": marker.repeat(400) }), "repository"),
    ];
    for (raw, key) in cases {
        let text = Filter::parse(&raw, &r).unwrap_err().to_string();
        assert!(text.contains(key) && !text.contains(marker), "{text}");
    }
}

#[test]
fn canonical_text_ignores_key_order() {
    let r = typed_resource();
    let a = Filter::parse(&json!({"status": ["open"], "private": false}), &r).unwrap();
    let b = Filter::parse(&json!({"private": false, "status": ["open"]}), &r).unwrap();
    assert_eq!(a.canonical(), b.canonical());
    assert_ne!(a.canonical(), Filter::default().canonical());
}

#[test]
fn canonical_text_tells_different_filters_apart() {
    let r = typed_resource();
    let c = |v| Filter::parse(&v, &r).unwrap().canonical();
    assert_ne!(c(json!({"private": true})), c(json!({"private": false})));
    assert_ne!(
        c(json!({"labels": ["a,b"]})),
        c(json!({"labels": ["a", "b"]}))
    );
    assert_ne!(
        c(json!({"comments": {"min": 1}})),
        c(json!({"comments": {"max": 1}}))
    );
    assert_ne!(
        c(json!({"updated_at": {"older_than": "1d"}})),
        c(json!({"updated_at": {"newer_than": "1d"}}))
    );
    // The same instant and the same length, however they are written.
    assert_eq!(
        c(json!({"created_at": {"after": "2026-01-01T02:00:00+02:00", "older_than": "24h"}})),
        c(json!({"created_at": {"after": "2026-01-01T00:00:00Z", "older_than": "1d"}}))
    );
    // Field keys and the members of each condition in alphabetical order,
    // whether or not this build's JSON objects keep the order they were
    // written in.
    assert_eq!(
        c(json!({
            "status": ["open"], "comments": {"min": 1, "max": 9},
            "created_at": {"older_than": "1h", "newer_than": "1d", "after": "2026-01-01T02:00:00+02:00"}
        })),
        concat!(
            r#"{"comments":{"max":9.0,"min":1.0},"#,
            r#""created_at":{"after":"2026-01-01T00:00:00Z","newer_than":86400,"older_than":3600},"#,
            r#""status":["open"]}"#
        )
    );
}

#[test]
fn the_same_filter_is_refused_the_same_way_whatever_its_key_order() {
    let r = typed_resource();
    let a = Filter::parse(&json!({"nope": true, "plain": ["x"]}), &r).unwrap_err();
    let b = Filter::parse(&json!({"plain": ["x"], "nope": true}), &r).unwrap_err();
    assert_eq!(a, FilterError::UnknownField("nope".into()));
    assert_eq!(a, b);
}

#[test]
fn a_time_with_two_bad_members_is_refused_the_same_way_whatever_their_order() {
    let r = typed_resource();
    let e = |v| Filter::parse(&v, &r).unwrap_err();
    // `after` comes first in key order, whichever is written first.
    let bad_time = FilterError::BadTime("created_at".into());
    assert_eq!(
        e(json!({"created_at": {"older_than": "3 days", "after": "yesterday"}})),
        bad_time
    );
    assert_eq!(
        e(json!({"created_at": {"after": "yesterday", "older_than": "3 days"}})),
        bad_time
    );
    assert_eq!(
        e(json!({"created_at": {"since": "3d", "after": "x"}})),
        bad_time
    );
    assert_eq!(
        e(json!({"created_at": {"after": "x", "since": "3d"}})),
        bad_time
    );
}

#[test]
fn canonical_text_ignores_the_order_and_repeats_of_values() {
    let r = typed_resource();
    let parse = |v| Filter::parse(&v, &r).unwrap();
    let c = |v| parse(v).canonical();
    assert_eq!(
        c(json!({"status": ["open", "draft"]})),
        c(json!({"status": ["draft", "open"]}))
    );
    assert_eq!(
        c(json!({"labels": ["bug", "ui", "bug"]})),
        c(json!({"labels": ["ui", "bug"]}))
    );
    assert_eq!(
        c(json!({"status": ["open", "open"]})),
        r#"{"status":["open"]}"#
    );
    // The condition itself keeps what the caller wrote.
    let f = parse(json!({"labels": ["ui", "bug", "ui"]}));
    let (_, labels) = f.conditions().next().unwrap();
    assert_eq!(
        labels,
        &Condition::AnyOf(vec!["ui".into(), "bug".into(), "ui".into()])
    );
}

#[test]
fn spans() {
    assert_eq!(Span::parse("90m"), Some(Span::from_secs(5400)));
    assert_eq!(Span::parse("2w"), Some(Span::from_secs(1_209_600)));
    assert_eq!(Span::parse("1h"), Some(Span::from_secs(3600)));
    assert_eq!(Span::parse("9999d"), Some(Span::from_secs(863_913_600)));
    for bad in [
        "0d", "3", "d", "1.5h", "10000d", " 3d", "3d ", "", "03d", "3D", "3s", "-3d", "3dd", "٣d",
    ] {
        assert_eq!(Span::parse(bad), None, "{bad}");
    }
}

#[test]
fn the_longest_span_of_each_unit_parses() {
    assert_eq!(Span::parse("9999m"), Some(Span::from_secs(599_940)));
    assert_eq!(Span::parse("9999h"), Some(Span::from_secs(35_996_400)));
    assert_eq!(Span::parse("9999d"), Some(Span::from_secs(863_913_600)));
    // More seconds than a u32 holds.
    assert_eq!(Span::parse("9999w"), Some(Span::from_secs(6_047_395_200)));
}

#[test]
fn canonical_text_writes_any_span_in_seconds() {
    let f = Filter::parse(
        &json!({"updated_at": {"older_than": "9999w"}}),
        &typed_resource(),
    )
    .unwrap();
    assert_eq!(f.canonical(), r#"{"updated_at":{"older_than":6047395200}}"#);
}
