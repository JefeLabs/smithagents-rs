//! What the right pane shows of a selected record, without a window: its
//! title, each declared field with a value as its label and its value by
//! its type, its address and when it changed, and everything else the
//! plugin sent as JSON under "Other fields". All of it is text a plugin
//! controls, so each part is cleaned and bounded, and a value no bound
//! expects (a megabyte, ten thousand keys, a thousand levels) is cut and
//! said to be, never drawn whole. A link opens only when it is a web address
//! shown exactly as it opens.

mod common;

use chrono::{DateTime, FixedOffset, Utc};
use common::tools::{github_status, item};
use serde_json::{json, Map, Value};
use smithagents_app::detail_vm::{
    detail_link, more_text, record_detail, DetailFieldVm, DetailValue, DetailVm, MAX_DETAIL_FIELDS,
    MAX_DETAIL_LINES, MAX_DETAIL_TEXT_CHARS, MAX_OTHER_CHARS, MAX_OTHER_DEPTH, MAX_TITLE_CHARS,
};
use smithagents_app::intent_vm::created_text;
use smithagents_app::table_vm::{MAX_CELL_CHARS, MAX_CHIPS};
use smithagents_core::plugin::{FieldInfo, ResourceItem};

fn utc() -> FixedOffset {
    FixedOffset::east_opt(0).unwrap()
}

/// The declared fields of the GitHub plugin's resource `kind`.
fn fields_of(kind: &str) -> Vec<FieldInfo> {
    github_status()
        .resources
        .into_iter()
        .find(|r| r.kind == kind)
        .unwrap_or_else(|| panic!("no resource {kind}"))
        .fields
}

fn issue_fields() -> Vec<FieldInfo> {
    fields_of("issue")
}

fn with_url(mut it: ResourceItem, url: &str) -> ResourceItem {
    it.url = Some(url.into());
    it
}

/// A declared field of `ty`, neither sortable nor filterable.
fn declared(key: &str, label: &str, ty: &str) -> FieldInfo {
    FieldInfo {
        key: key.into(),
        label: label.into(),
        ty: ty.into(),
        role: None,
        sortable: false,
        filterable: false,
        values: Vec::new(),
        to: None,
        parent: false,
    }
}

/// The issue fields and a `link` field `homepage`.
fn issue_fields_with_a_link() -> Vec<FieldInfo> {
    let mut fields = issue_fields();
    fields.push(declared("homepage", "Homepage", "link"));
    fields
}

/// `(label, value)` of each field shown.
fn shown(d: &DetailVm) -> Vec<(&str, &DetailValue)> {
    d.fields
        .iter()
        .map(|f| (f.label.as_str(), &f.value))
        .collect()
}

fn field<'d>(d: &'d DetailVm, key: &str) -> &'d DetailFieldVm {
    d.fields
        .iter()
        .find(|f| f.key == key)
        .unwrap_or_else(|| panic!("no field {key} in {d:?}"))
}

fn text(value: &DetailValue) -> &str {
    match value {
        DetailValue::Text(text) => text,
        other => panic!("not a text: {other:?}"),
    }
}

fn other_json(d: &DetailVm) -> Value {
    serde_json::from_str(d.other.as_deref().expect("other fields")).unwrap()
}

#[test]
fn a_detail_lists_the_declared_fields_then_the_others_as_json() {
    let it = item(
        "github.com/octo/alpha#7",
        "Crash on save",
        json!({
            "reference": "#7", "status": "open", "labels": ["bug"], "comments": "many",
            "body": "It crashes.\nEvery time.", "node_id": "MDU6", "author": null }),
    );
    let d = record_detail(
        &with_url(it, "https://github.com/octo/alpha/issues/7"),
        &issue_fields(),
        utc(),
    );
    assert_eq!(d.title, "Crash on save");
    assert_eq!(
        shown(&d),
        [
            ("Reference", &DetailValue::Text("#7".into())),
            (
                "Status",
                &DetailValue::Chip {
                    label: "Open".into(),
                    token: "status-ok"
                }
            ),
            ("Labels", &DetailValue::Chips(vec!["bug".into()])),
            (
                "Body",
                &DetailValue::Text("It crashes.\nEvery time.".into())
            ),
            (
                "URL",
                &DetailValue::Text("https://github.com/octo/alpha/issues/7".into())
            ),
            (
                "Updated",
                &DetailValue::Text("Nov 29, 2026, 9:00 AM".into())
            )
        ]
    );
    let keys: Vec<&str> = d.fields.iter().map(|f| f.key.as_str()).collect();
    assert_eq!(
        keys,
        ["reference", "status", "labels", "body", "url", "updated_at"]
    );
    let other: Value = serde_json::from_str(d.other.as_deref().unwrap()).unwrap();
    assert_eq!(
        other,
        json!({"comments": "many", "node_id": "MDU6"}),
        "undeclared, and a declared value that does not fit"
    );
    // Pretty, in the record's own order.
    assert_eq!(
        d.other.as_deref(),
        Some("{\n  \"comments\": \"many\",\n  \"node_id\": \"MDU6\"\n}")
    );

    // With every field declared and fitting, other is None.
    let it = item(
        "github.com/octo/alpha#8",
        "Slow start",
        json!({"reference": "#8", "status": "open", "comments": 2}),
    );
    assert_eq!(record_detail(&it, &issue_fields(), utc()).other, None);
}

#[test]
fn each_type_shows_its_value_and_one_that_does_not_fit_is_another_field() {
    let it = item(
        "github.com/octo/alpha#9",
        "Typed",
        json!({
            "repository": "github.com/octo/alpha",
            "status": "reopened",
            "author": "octo",
            "labels": ["bug", 7],
            "comments": 12345678901234567890u64,
            "created_at": "2026-01-02T03:04:05+02:00",
        }),
    );
    let d = record_detail(&it, &issue_fields(), FixedOffset::east_opt(3600).unwrap());
    assert_eq!(
        shown(&d),
        [
            (
                "Repository",
                &DetailValue::Text("github.com/octo/alpha".into())
            ),
            (
                "Status",
                &DetailValue::Chip {
                    label: "reopened".into(),
                    token: "muted-foreground"
                }
            ),
            ("Author", &DetailValue::Text("octo".into())),
            // An integer keeps every digit.
            (
                "Comments",
                &DetailValue::Text("12,345,678,901,234,567,890".into())
            ),
            // In the offset given.
            ("Created", &DetailValue::Text("Jan 2, 2026, 2:04 AM".into())),
            (
                "Updated",
                &DetailValue::Text("Nov 29, 2026, 10:00 AM".into())
            ),
        ]
    );
    // Tags with a number among them do not fit.
    assert_eq!(other_json(&d), json!({"labels": ["bug", 7]}));

    // A bool, a float, a date that does not parse, a text of another type.
    let fields = vec![
        declared("private", "Private", "bool"),
        declared("score", "Score", "number"),
        declared("due", "Due", "datetime"),
        declared("note", "Note", "text"),
        declared("mood", "Mood", "a type a newer daemon knows"),
    ];
    let it = item(
        "x",
        "Typed",
        json!({"private": false, "score": 2.5, "due": "tomorrow", "note": 5, "mood": "calm"}),
    );
    let d = record_detail(&it, &fields, utc());
    assert_eq!(
        shown(&d)[..3],
        [
            ("Private", &DetailValue::Text("No".into())),
            ("Score", &DetailValue::Text("2.5".into())),
            ("Mood", &DetailValue::Text("calm".into())),
        ]
    );
    assert_eq!(other_json(&d), json!({"due": "tomorrow", "note": 5}));
}

#[test]
fn a_field_with_no_value_is_left_out() {
    let it = ResourceItem {
        url: None,
        updated_at: None,
        ..item(
            "x",
            "Empty",
            json!({
                "reference": "", "author": " \n\t ", "labels": [], "status": null,
                "body": null, "node_id": null
            }),
        )
    };
    let d = record_detail(&it, &issue_fields(), utc());
    assert!(d.fields.is_empty(), "{d:?}");
    assert_eq!(d.other, None, "an undeclared null is no value either");
}

#[test]
fn a_text_keeps_its_line_breaks_and_loses_what_could_hide_or_reorder() {
    let body =
        "\n  First line\r\nsecond\rthird\u{2028}fourth\tcol\u{7}\u{202e}evil\u{2066}x\u{2069}  \n";
    let it = item("x", "T", json!({ "body": body }));
    let d = record_detail(&it, &issue_fields(), utc());
    assert_eq!(
        text(&field(&d, "body").value),
        "First line\nsecond\nthird\nfourth col  evil x"
    );
}

#[test]
fn the_title_is_one_cleaned_line_of_at_most_its_bound_and_else_the_id() {
    let it = item("github.com/octo/alpha#7", "A\nB\u{202e}C", json!({}));
    assert_eq!(record_detail(&it, &[], utc()).title, "A B C");

    let long = "t".repeat(MAX_TITLE_CHARS + 10);
    let title = record_detail(&item("x", &long, json!({})), &[], utc()).title;
    assert_eq!(title.chars().count(), MAX_TITLE_CHARS);
    assert!(title.ends_with('…'));

    let blank = item("github.com/octo/alpha#7", " \u{200e} ", json!({}));
    assert_eq!(
        record_detail(&blank, &[], utc()).title,
        "github.com/octo/alpha#7"
    );
}

#[test]
fn a_megabyte_of_text_is_cut_and_says_how_much_more() {
    assert_eq!(MAX_DETAIL_TEXT_CHARS, 65_536);
    let body = "word ".repeat(200_000);
    let it = item("x", "Big", json!({ "body": body }));
    let d = record_detail(&it, &issue_fields(), utc());
    let shown = text(&field(&d, "body").value);
    let (kept, note) = shown.rsplit_once('\n').unwrap();
    assert!(kept.chars().count() <= MAX_DETAIL_TEXT_CHARS);
    // The cut drops the space it ends on: what is left is counted.
    let left = body.trim_end().chars().count() - kept.chars().count();
    assert_eq!(note, more_text(left));
    assert_eq!(more_text(934_465), "… (934,465 more characters)");
    assert_eq!(more_text(1), "… (1 more character)");
}

#[test]
fn the_texts_of_one_record_share_one_bound() {
    let fields = vec![
        declared("a", "A", "text"),
        declared("b", "B", "text"),
        declared("c", "C", "text"),
    ];
    let it = item(
        "x",
        "Three",
        json!({
            "a": "a".repeat(40_000),
            "b": "b".repeat(40_000),
            "c": "c".repeat(10),
        }),
    );
    let d = record_detail(&it, &fields, utc());
    assert_eq!(text(&field(&d, "a").value), "a".repeat(40_000));
    let b = text(&field(&d, "b").value);
    assert_eq!(
        b,
        format!(
            "{}\n{}",
            "b".repeat(MAX_DETAIL_TEXT_CHARS - 40_000),
            more_text(40_000 - (MAX_DETAIL_TEXT_CHARS - 40_000))
        )
    );
    // Nothing is left for the third: it says so.
    assert_eq!(text(&field(&d, "c").value), more_text(10));
}

#[test]
fn the_texts_of_one_record_share_a_bound_on_their_lines_too() {
    assert_eq!(MAX_DETAIL_LINES, 2_000);
    let fields = vec![declared("a", "A", "text"), declared("b", "B", "text")];
    // 65,536 line breaks, far under the characters' bound once cut: the
    // lines end first.
    let body = "x\n".repeat(65_536);
    let it = item("x", "Tall", json!({ "a": body, "b": "after" }));
    let d = record_detail(&it, &fields, utc());
    let a = text(&field(&d, "a").value);
    let (kept, note) = a.rsplit_once('\n').unwrap();
    assert_eq!(kept.lines().count(), MAX_DETAIL_LINES);
    assert!(kept.lines().all(|line| line == "x"));
    // The note counts the characters not shown, as for the characters'
    // bound.
    let left = body.trim_end().chars().count() - kept.chars().count();
    assert_eq!(note, more_text(left));
    // Nothing is left for the next text: it says so.
    assert_eq!(text(&field(&d, "b").value), more_text(5));

    // Two texts of 1,000 lines each fit; a third line more does not.
    let thousand = vec!["y"; 1_000].join("\n");
    let fields3 = vec![
        declared("a", "A", "text"),
        declared("b", "B", "text"),
        declared("c", "C", "text"),
    ];
    let it = item(
        "x",
        "Even",
        json!({ "a": thousand, "b": thousand, "c": "z" }),
    );
    let d = record_detail(&it, &fields3, utc());
    assert_eq!(text(&field(&d, "a").value), thousand);
    assert_eq!(text(&field(&d, "b").value), thousand);
    assert_eq!(text(&field(&d, "c").value), more_text(1));
}

#[test]
fn an_address_and_the_number_of_fields_and_chips_are_bounded() {
    let long = format!("https://octo.example/{}", "p".repeat(MAX_CELL_CHARS));
    let it = with_url(item("x", "Long", json!({})), &long);
    let d = record_detail(&it, &[], utc());
    let url = text(&field(&d, "url").value);
    assert!(url.starts_with("https://octo.example/ppp"));
    assert!(url.ends_with(&more_text(long.chars().count() - MAX_CELL_CHARS)));

    // A hundred fields declared, each with a value: the first 64 are shown,
    // the rest are under Other fields.
    let fields: Vec<FieldInfo> = (0..100)
        .map(|n| declared(&format!("f{n:03}"), &format!("F{n}"), "number"))
        .collect();
    let values: Map<String, Value> = (0..100).map(|n| (format!("f{n:03}"), json!(n))).collect();
    let d = record_detail(&item("x", "Many", Value::Object(values)), &fields, utc());
    assert_eq!(MAX_DETAIL_FIELDS, 64);
    assert_eq!(d.fields.len(), MAX_DETAIL_FIELDS + 1, "and Updated");
    assert_eq!(d.fields[63].key, "f063");
    let other = other_json(&d);
    assert_eq!(other.as_object().unwrap().len(), 36);
    assert_eq!(other["f064"], json!(64));

    // Ten thousand tags: 50 chips and one that counts the rest.
    let tags: Vec<String> = (0..10_000).map(|n| format!("tag-{n}")).collect();
    let d = record_detail(
        &item("x", "Tags", json!({ "labels": tags })),
        &issue_fields(),
        utc(),
    );
    let DetailValue::Chips(chips) = &field(&d, "labels").value else {
        panic!("chips");
    };
    assert_eq!(chips.len(), MAX_CHIPS + 1);
    assert_eq!(chips.last().unwrap(), "and 9,950 more");
}

#[test]
fn other_fields_escape_what_could_hide_or_reorder_and_stay_json() {
    let sly = "admin\u{202e}txt.exe\u{200b}\u{2066}x\u{2069}\u{feff}\u{0}\u{1b}[31m\u{2028}";
    let it = item(
        "x",
        "Sly",
        json!({ "note\u{202d}": sly, "list": [sly, 1, true, null] }),
    );
    let d = record_detail(&it, &[], utc());
    let drawn = d.other.as_deref().unwrap();
    for c in [
        '\u{202e}', '\u{202d}', '\u{200b}', '\u{2066}', '\u{2069}', '\u{feff}', '\u{0}', '\u{1b}',
        '\u{2028}',
    ] {
        assert!(!drawn.contains(c), "{c:?} is drawn in {drawn}");
    }
    assert!(drawn.contains("\\u202e"), "{drawn}");
    assert!(drawn.contains("\\u200b"), "{drawn}");
    assert!(drawn.contains("\\u001b"), "{drawn}");
    // What is drawn reads back as what the plugin sent.
    assert_eq!(
        serde_json::from_str::<Value>(drawn).unwrap(),
        json!({ "note\u{202d}": sly, "list": [sly, 1, true, null] })
    );
}

#[test]
fn the_detail_cleans_by_the_one_rule() {
    // Zero-width characters, fillers and variation selectors are hidden like
    // the direction marks: a title, a text and a chip lose them.
    let it = item(
        "x",
        "Look\u{200b}alike\u{3164}\u{fe0f}",
        json!({ "body": "a\u{200d}b\nc\u{2800}d\u{34f}e" }),
    );
    let d = record_detail(&it, &issue_fields(), utc());
    assert_eq!(d.title, "Look alike");
    assert_eq!(text(&field(&d, "body").value), "a b\nc d e");

    // In Other fields each is written as \uXXXX, a pair above U+FFFF, and
    // so is any white space but a plain space.
    let sly = "a\u{a0}b\u{3000}c\u{34f}d\u{1bca0}e f";
    let it = item("x", "Sly", json!({ "note": sly }));
    let drawn = record_detail(&it, &[], utc()).other.unwrap();
    for c in ['\u{a0}', '\u{3000}', '\u{34f}', '\u{1bca0}'] {
        assert!(!drawn.contains(c), "{c:?} is drawn in {drawn}");
    }
    assert!(drawn.contains("\\u00a0"), "{drawn}");
    assert!(drawn.contains("\\u3000"), "{drawn}");
    assert!(drawn.contains("\\ud82f\\udca0"), "{drawn}");
    assert!(drawn.contains("e f"), "a plain space stays: {drawn}");
    assert_eq!(
        serde_json::from_str::<Value>(&drawn).unwrap(),
        json!({ "note": sly })
    );
}

#[test]
fn other_fields_are_bounded_in_size_and_depth() {
    // Ten thousand keys, on lines long enough that the characters run out
    // before the lines do: cut, and says how much more.
    let many: Map<String, Value> = (0..10_000)
        .map(|n| (format!("key{n:05}"), json!("value".repeat(20))))
        .collect();
    let d = record_detail(&item("x", "Keys", Value::Object(many.clone())), &[], utc());
    let drawn = d.other.unwrap();
    let full = serde_json::to_string_pretty(&Value::Object(many)).unwrap();
    let (kept, note) = drawn.rsplit_once('\n').unwrap();
    assert_eq!(kept.chars().count(), MAX_OTHER_CHARS);
    assert!(full.starts_with(kept), "the start of the pretty JSON");
    assert_eq!(note, more_text(full.chars().count() - MAX_OTHER_CHARS));

    // A thousand levels deep: drawn to its bound, the rest elided.
    let mut deep = json!("bottom");
    for level in 0..1_000 {
        deep = if level % 2 == 0 {
            json!([deep])
        } else {
            json!({ "a": deep })
        };
    }
    let d = record_detail(&item("x", "Deep", json!({ "deep": deep })), &[], utc());
    let drawn = d.other.unwrap();
    assert!(!drawn.contains("bottom"));
    assert!(drawn.contains("{…}") || drawn.contains("[…]"), "{drawn}");
    let opened = drawn.chars().filter(|c| matches!(c, '{' | '[')).count();
    let elided = drawn.matches("{…}").count() + drawn.matches("[…]").count();
    assert_eq!(opened - elided, MAX_OTHER_DEPTH, "{drawn}");
    assert_eq!(elided, 1);

    // Empty containers are written as they are, at any depth.
    let d = record_detail(&item("x", "E", json!({ "e": {}, "f": [] })), &[], utc());
    assert_eq!(other_json(&d), json!({ "e": {}, "f": [] }));
}

#[test]
fn other_fields_are_bounded_in_lines_too() {
    // Ten thousand numbers, one to a line: the lines run out long before
    // the characters do.
    let numbers: Vec<u32> = (0..10_000).collect();
    let fields = json!({ "numbers": numbers });
    let d = record_detail(&item("x", "Numbers", fields.clone()), &[], utc());
    let drawn = d.other.unwrap();
    let full = serde_json::to_string_pretty(&fields).unwrap();
    assert_eq!(
        drawn.lines().count(),
        MAX_DETAIL_LINES + 1,
        "and then the note"
    );
    let (kept, note) = drawn.rsplit_once('\n').unwrap();
    assert_eq!(kept.lines().count(), MAX_DETAIL_LINES);
    assert!(kept.chars().count() < MAX_OTHER_CHARS);
    assert!(full.starts_with(kept), "the start of the pretty JSON");
    assert_eq!(
        note,
        more_text(full.chars().count() - kept.chars().count()),
        "what is not written"
    );
}

#[test]
fn fields_that_are_not_an_object_are_shown_whole_under_other_fields() {
    let d = record_detail(&item("x", "Odd", json!(["a", 1])), &issue_fields(), utc());
    assert!(d.fields.iter().all(|f| f.key == "updated_at"));
    assert_eq!(other_json(&d), json!(["a", 1]));
}

#[test]
fn only_the_url_and_a_link_field_open_and_only_as_shown() {
    let fields = issue_fields_with_a_link();
    let link_of = |it: &ResourceItem, key: &str| {
        let d = record_detail(it, &fields, utc());
        detail_link(it, field(&d, key), &fields)
    };
    let web = "https://github.com/octo/alpha/issues/7";
    let it = with_url(
        item(
            "x",
            "Links",
            json!({"homepage": "https://octo.example/home", "author": "https://octo.example/"}),
        ),
        web,
    );
    assert_eq!(link_of(&it, "url").as_deref(), Some(web));
    assert_eq!(
        link_of(&it, "homepage").as_deref(),
        Some("https://octo.example/home")
    );
    assert_eq!(link_of(&it, "author"), None, "a text that holds an address");
    assert_eq!(link_of(&it, "updated_at"), None);

    for refused in [
        "javascript:alert(1)",
        "file:///etc/hosts",
        "https://g\u{456}thub.com/",
        "https://github.com%2Eevil.example/",
        "https://octo.example/a b",
        "https://octo.example/\u{202e}x",
    ] {
        let it = with_url(
            item("x", "Refused", json!({ "homepage": refused })),
            refused,
        );
        assert_eq!(link_of(&it, "url"), None, "{refused}");
        assert_eq!(link_of(&it, "homepage"), None, "{refused}");
    }
}

#[test]
fn a_far_date_or_a_time_in_any_offset_has_its_text() {
    let fields = vec![declared("at", "At", "datetime")];
    for at in ["0001-01-01T00:00:00Z", "9999-12-31T23:59:59-23:59"] {
        let it = ResourceItem {
            updated_at: None,
            ..item("x", "Far", json!({ "at": at }))
        };
        let d = record_detail(&it, &fields, utc());
        let parsed = DateTime::parse_from_rfc3339(at)
            .unwrap()
            .with_timezone(&Utc);
        assert_eq!(shown_value(&d), created_text(parsed, utc()), "{at}");
    }
    let at: DateTime<Utc> = "2026-11-29T09:00:00Z".parse().unwrap();
    let it = ResourceItem {
        updated_at: Some(at),
        ..item("x", "Now", json!({}))
    };
    let d = record_detail(&it, &[], FixedOffset::west_opt(5 * 3600).unwrap());
    assert_eq!(
        text(&field(&d, "updated_at").value),
        "Nov 29, 2026, 4:00 AM"
    );
}

fn shown_value(d: &DetailVm) -> &str {
    text(&d.fields[0].value)
}
