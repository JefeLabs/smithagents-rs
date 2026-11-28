//! An item's `fields` checked against its resource's declaration, the values
//! kept for queries, and the fingerprint of what is kept.
//!
//! `FieldError` and `IndexValue` may gain members, so this file cannot build
//! them: it compares their members with values written out here.

use serde_json::{json, Value};
use smithagents_plugin_protocol::*;

fn typed_manifest() -> Manifest {
    Manifest::parse(include_str!("fixtures/typed.toml")).unwrap()
}

fn typed_resource() -> ResourceDecl {
    typed_manifest().resource("issue").unwrap().clone()
}

/// The fixture's `repository`, which declares no fields.
fn untyped_resource() -> ResourceDecl {
    typed_manifest().resource("repository").unwrap().clone()
}

/// The item `i1` with these `fields`.
fn item(fields: Value) -> Item {
    Item {
        id: "i1".into(),
        title: "One".into(),
        url: None,
        updated_at: None,
        version: None,
        fields,
    }
}

fn field_mut<'a>(r: &'a mut ResourceDecl, key: &str) -> &'a mut FieldDecl {
    r.fields.iter_mut().find(|f| f.key == key).unwrap()
}

/// `r` with labels, a tone, a role and a category changed, and nothing
/// else.
fn relabelled_only(r: &mut ResourceDecl) -> &ResourceDecl {
    r.label = "Tickets".into();
    let status = field_mut(r, "status");
    status.label = "State".into();
    status.values[0].label = "Opened".into();
    status.values[0].tone = Some(Tone::Warn);
    status.values[1].category = Some("dropped".into());
    field_mut(r, "plain").role = None;
    r
}

fn with_type_changed(r: &ResourceDecl) -> ResourceDecl {
    let mut r = r.clone();
    field_mut(&mut r, "comments").ty = FieldType::Text;
    r
}

fn with_sortable_flipped(r: &ResourceDecl) -> ResourceDecl {
    let mut r = r.clone();
    field_mut(&mut r, "comments").sortable = false;
    r
}

/// The error's item, field and type, for a comparison.
fn fault(r: &ResourceDecl, fields: Value) -> (String, String, FieldType) {
    let e = r
        .check_item(&item(fields.clone()))
        .expect_err(&fields.to_string());
    (e.item_id, e.field, e.expected)
}

#[test]
fn values_that_fit_pass_and_no_value_is_fine() {
    let r = typed_resource();
    assert_eq!(
        r.check_item(&item(json!({
            "status": "open", "labels": ["bug", "ui"], "private": false, "comments": 3,
            "created_at": "2026-03-01T10:00:00Z", "home": "https://example.com/x",
            "repository": "github.com/octo/alpha", "summary": null, "undeclared": { "any": ["thing"] }
        }))),
        Ok(())
    );
    assert_eq!(r.check_item(&item(json!({}))), Ok(()));
}

#[test]
fn an_enum_value_the_manifest_does_not_list_is_kept() {
    // Review Focus 2
    let r = typed_resource();
    assert_eq!(
        r.check_item(&item(json!({ "status": "triaged-by-robot" }))),
        Ok(())
    );
    assert_eq!(
        r.index_values(&item(json!({ "status": "triaged-by-robot" })))[0]
            .text
            .as_deref(),
        Some("triaged-by-robot")
    );
}

#[test]
fn a_value_of_the_wrong_type_names_the_item_and_the_field() {
    let r = typed_resource();
    for (fields, field, expected) in [
        (json!({ "comments": "3" }), "comments", FieldType::Number),
        (json!({ "labels": "bug" }), "labels", FieldType::Tags),
        (json!({ "labels": [1] }), "labels", FieldType::Tags),
        (
            json!({ "created_at": "March" }),
            "created_at",
            FieldType::Datetime,
        ),
        (json!({ "home": "ftp://x" }), "home", FieldType::Link),
        (json!({ "private": "no" }), "private", FieldType::Bool),
        (json!({ "repository": "" }), "repository", FieldType::Ref),
        (json!({ "status": 1 }), "status", FieldType::Enum),
        (json!({ "summary": ["x"] }), "summary", FieldType::Text),
        (json!({ "plain": false }), "plain", FieldType::Text),
    ] {
        assert_eq!(
            fault(&r, fields),
            ("i1".to_owned(), field.to_owned(), expected)
        );
    }
}

#[test]
fn the_error_names_the_item_and_the_field_and_never_the_value() {
    let e = typed_resource()
        .check_item(&item(json!({ "comments": "a value to keep out of logs" })))
        .unwrap_err();
    assert_eq!(
        e.to_string(),
        r#"item "i1": field "comments" is not number"#
    );
}

#[test]
fn the_first_declared_field_that_does_not_fit_is_the_one_named() {
    // `status` is declared before `comments`, whichever the item writes
    // first.
    let r = typed_resource();
    for fields in [
        json!({ "comments": "x", "status": 1 }),
        json!({ "status": 1, "comments": "x" }),
    ] {
        assert_eq!(fault(&r, fields).1, "status");
    }
}

#[test]
fn the_limits_hold_up_to_their_bound() {
    let r = typed_resource();
    let tags = |count: usize, chars: usize| json!({ "labels": vec!["x".repeat(chars); count] });
    assert_eq!(r.check_item(&item(tags(50, 128))), Ok(()));
    assert_eq!(r.check_item(&item(tags(0, 0))), Ok(()));
    assert_eq!(fault(&r, tags(51, 1)).2, FieldType::Tags);
    assert_eq!(fault(&r, tags(1, 129)).2, FieldType::Tags);
    // A tag's limit is in characters, not bytes.
    assert_eq!(
        r.check_item(&item(json!({ "labels": ["é".repeat(128)] }))),
        Ok(())
    );
    // A ref's is in bytes.
    let reference = |bytes: usize| json!({ "repository": "r".repeat(bytes) });
    assert_eq!(r.check_item(&item(reference(4096))), Ok(()));
    assert_eq!(fault(&r, reference(4097)).2, FieldType::Ref);
    assert_eq!(
        fault(&r, json!({ "repository": "é".repeat(2049) })).2,
        FieldType::Ref
    );
}

#[test]
fn a_link_is_an_absolute_web_address_written_plainly() {
    let r = typed_resource();
    for good in ["https://example.com/x", "http://example.com"] {
        assert_eq!(
            r.check_item(&item(json!({ "home": good }))),
            Ok(()),
            "{good}"
        );
    }
    for bad in [
        "example.com/x",
        "/x",
        "https://",
        "https://example.com/a b",
        "mailto:a@example.com",
    ] {
        assert_eq!(
            fault(&r, json!({ "home": bad })).2,
            FieldType::Link,
            "{bad}"
        );
    }
}

#[test]
fn index_values_cover_indexed_fields_only() {
    let r = typed_resource(); // "plain" and "home" are declared but neither sortable nor filterable
    let v = r.index_values(&item(json!({
        "labels": ["bug", "ui"], "private": true, "comments": 3, "plain": "x",
        "home": "https://example.com/x", "created_at": "2026-03-01T10:00:00Z"
    })));
    assert!(v.iter().all(|x| x.field != "plain" && x.field != "home"));
    let stale = r.index_values(&item(json!({ "comments": "many", "created_at": "March" })));
    assert!(stale.is_empty(), "a value that does not fit is left out");
    let tags: Vec<_> = v
        .iter()
        .filter(|x| x.field == "labels")
        .map(|x| (x.ord, x.text.clone()))
        .collect();
    assert_eq!(tags, vec![(0, Some("bug".into())), (1, Some("ui".into()))]);
    assert_eq!(
        v.iter().find(|x| x.field == "private").unwrap().num,
        Some(1.0)
    );
    assert_eq!(
        v.iter().find(|x| x.field == "created_at").unwrap().num,
        Some(1_772_359_200.0)
    );
}

#[test]
fn an_indexed_link_is_kept_and_tags_or_a_ref_that_do_not_fit_are_not() {
    let mut r = typed_resource();
    field_mut(&mut r, "home").filterable = true;
    let link = r.index_values(&item(json!({ "home": "https://example.com/x" })));
    let rows: Vec<_> = link
        .iter()
        .map(|x| (x.field.as_str(), x.ord, x.num, x.text.as_deref()))
        .collect();
    assert_eq!(rows, [("home", 0, None, Some("https://example.com/x"))]);
    // As `check_item` refuses them: 51 tags, and an empty ref.
    let tags = json!({ "labels": vec!["x"; 51] });
    assert!(r.index_values(&item(tags)).is_empty());
    assert!(r
        .index_values(&item(json!({ "repository": "" })))
        .is_empty());
}

#[test]
fn a_text_enum_or_link_value_over_1024_bytes_is_accepted_but_not_indexed() {
    let mut r = typed_resource();
    // The fixture's link is not indexed; here it filters.
    field_mut(&mut r, "home").filterable = true;
    let link = |bytes: usize| format!("https://example.com/{}", "x".repeat(bytes - 20));
    for (key, at_limit, over) in [
        ("summary", "s".repeat(1024), "s".repeat(1025)),
        // In bytes: 512 two-byte characters are 1024 bytes.
        ("summary", "é".repeat(512), "é".repeat(512) + "s"),
        ("status", "e".repeat(1024), "e".repeat(1025)),
        ("home", link(1024), link(1025)),
    ] {
        assert_eq!(at_limit.len(), 1024);
        assert_eq!(over.len(), 1025);
        let one = |text: &str| {
            let fields = [(key.to_owned(), json!(text))].into_iter().collect();
            item(Value::Object(fields))
        };
        let kept = r.index_values(&one(&at_limit));
        assert_eq!(kept.len(), 1, "{key}");
        assert_eq!(kept[0].text.as_deref(), Some(at_limit.as_str()));
        // Too long to sort or filter by, but the record is kept, with it.
        assert_eq!(r.check_item(&one(&over)), Ok(()), "{key}");
        assert!(r.index_values(&one(&over)).is_empty(), "{key}");
    }
    // A ref keeps its own limit: a parent must still be found by it.
    let parent = r.index_values(&item(json!({ "repository": "r".repeat(4096) })));
    assert_eq!(parent.len(), 1);
    assert_eq!(parent[0].text.as_ref().map(String::len), Some(4096));
}

#[test]
fn each_type_keeps_its_value_as_a_number_or_as_text() {
    let r = typed_resource();
    let v = r.index_values(&item(json!({
        "status": "open", "labels": ["bug", "ui", "bug"], "private": false, "comments": 2.5,
        "summary": "Crash on save", "created_at": "2026-03-01T12:00:00.25+02:00",
        "repository": "r1", "undeclared": 7
    })));
    let rows: Vec<_> = v
        .iter()
        .map(|x| (x.field.as_str(), x.ord, x.num, x.text.as_deref()))
        .collect();
    // In the order the fields are declared; a datetime in Unix seconds
    // with its fraction, whatever its offset.
    assert_eq!(
        rows,
        [
            ("status", 0, None, Some("open")),
            ("labels", 0, None, Some("bug")),
            ("labels", 1, None, Some("ui")),
            ("labels", 2, None, Some("bug")),
            ("private", 0, Some(0.0), None),
            ("comments", 0, Some(2.5), None),
            ("summary", 0, None, Some("Crash on save")),
            ("created_at", 0, Some(1_772_359_200.25), None),
            ("repository", 0, None, Some("r1")),
        ]
    );
    assert!(r.index_values(&item(json!({ "labels": [] }))).is_empty());
    assert!(r.index_values(&item(json!({ "status": null }))).is_empty());
}

#[test]
fn an_instant_is_unix_seconds_with_their_fraction_whatever_its_offset() {
    let t = chrono::DateTime::parse_from_rfc3339("1970-01-01T02:00:01.25+02:00").unwrap();
    assert_eq!(unix_secs(&t), 1.25);
    assert_eq!(unix_secs(&t.with_timezone(&chrono::Utc)), 1.25);
    // Before 1970 the fraction still counts forward from its second.
    let before = chrono::DateTime::parse_from_rfc3339("1969-12-31T23:59:59.25Z").unwrap();
    assert_eq!(unix_secs(&before), -0.75);
}

#[test]
fn the_fingerprint_follows_what_is_stored_and_nothing_else() {
    let a = typed_resource();
    let mut relabelled = a.clone(); // change a label, a tone, a role and a category
    assert_eq!(
        a.fingerprint(),
        relabelled_only(&mut relabelled).fingerprint()
    );
    assert_ne!(a, relabelled, "the helper changed something");
    assert_ne!(a.fingerprint(), with_type_changed(&a).fingerprint());
    assert_ne!(a.fingerprint(), with_sortable_flipped(&a).fingerprint());
    assert_eq!(untyped_resource().fingerprint(), "");
}

#[test]
fn each_stored_part_of_a_field_changes_the_fingerprint() {
    let a = typed_resource();
    let changed = |change: fn(&mut ResourceDecl)| {
        let mut r = a.clone();
        change(&mut r);
        r.fingerprint()
    };
    let fingerprints = [
        a.fingerprint(),
        changed(|r| field_mut(r, "summary").key = "abstract".into()),
        changed(|r| field_mut(r, "summary").filterable = false),
        changed(|r| field_mut(r, "repository").to = Some("branch".into())),
        changed(|r| field_mut(r, "repository").parent = false),
        // Not indexed, but its type decides which items are refused.
        changed(|r| field_mut(r, "home").ty = FieldType::Text),
        changed(|r| r.fields.retain(|f| f.key != "plain")),
    ];
    for (i, x) in fingerprints.iter().enumerate() {
        for y in &fingerprints[i + 1..] {
            assert_ne!(x, y);
        }
    }
}

#[test]
fn the_fingerprint_does_not_follow_the_order_fields_are_declared_in() {
    let a = typed_resource();
    let mut reversed = a.clone();
    reversed.fields.reverse();
    assert_eq!(a.fingerprint(), reversed.fingerprint());
}
