//! What a form of typed inputs asks, checks and sends: pure, and knowing no
//! action. Kinds come from the inputs' types, an empty box is left out, and
//! every problem is returned in the fields' order with nothing sent.

mod common;

use common::tools::{item, page};
use serde_json::json;
use smithagents_app::form_vm::{
    action_fields, empty_entry, form_values, record_choices, Choice, Entry, FieldKind, FormField,
    Problem, CHOICES_CUT_TEXT, RECORD_CHOICES_LIMIT,
};
use smithagents_core::action::InputInfo;
use smithagents_core::plugin::EnumValueInfo;

fn input(key: &str, label: &str, ty: &str) -> InputInfo {
    InputInfo {
        key: key.into(),
        label: label.into(),
        ty: ty.into(),
        multiline: false,
        required: false,
        values: Vec::new(),
        options_from: None,
    }
}

fn value(value: &str, label: &str) -> EnumValueInfo {
    EnumValueInfo {
        value: value.into(),
        label: label.into(),
        tone: None,
        category: None,
    }
}

/// body (text, multiline, required, "Comment"), title (text), count (number,
/// "Count"), draft (bool), due (datetime), state (enum open/closed,
/// required), labels (tags), link (link), area (text, options_from "area"),
/// colour (type "colour", "Colour")
fn inputs() -> Vec<InputInfo> {
    vec![
        InputInfo {
            multiline: true,
            required: true,
            ..input("body", "Comment", "text")
        },
        input("title", "Title", "text"),
        input("count", "Count", "number"),
        input("draft", "Draft", "bool"),
        input("due", "Due", "datetime"),
        InputInfo {
            required: true,
            values: vec![value("open", "Open"), value("closed", "Closed")],
            ..input("state", "State", "enum")
        },
        input("labels", "Labels", "tags"),
        input("link", "Link", "link"),
        InputInfo {
            options_from: Some("area".into()),
            ..input("area", "Area", "text")
        },
        input("colour", "Colour", "colour"),
    ]
}

fn fields() -> Vec<FormField> {
    action_fields("work", &inputs())
}

/// An entry of each field of the first nine, empty.
fn empty_entries(fields: &[FormField]) -> Vec<Entry> {
    fields
        .iter()
        .map(|field| empty_entry(&field.kind))
        .collect()
}

#[test]
fn each_input_gets_its_kind() {
    let kinds: Vec<FieldKind> = fields().into_iter().map(|field| field.kind).collect();
    assert_eq!(
        kinds,
        [
            FieldKind::Multiline,
            FieldKind::Text,
            FieldKind::Number,
            FieldKind::Bool,
            FieldKind::Datetime,
            FieldKind::Choice(vec![
                Choice {
                    value: "open".into(),
                    label: "Open".into()
                },
                Choice {
                    value: "closed".into(),
                    label: "Closed".into()
                },
            ]),
            FieldKind::Tags,
            FieldKind::Link,
            FieldKind::Record {
                plugin: "work".into(),
                resource: "area".into()
            },
            FieldKind::Unknown("colour".into()),
        ]
    );
    let required: Vec<bool> = fields().into_iter().map(|field| field.required).collect();
    assert_eq!(
        required,
        [true, false, false, false, false, true, false, false, false, false]
    );
}

#[test]
fn a_label_is_cleaned_and_cut_and_the_key_stands_in_when_none_is_left() {
    let long = "x".repeat(300);
    let fields = action_fields(
        "work",
        &[
            input("a", "Two\nlines\u{202e}", "text"),
            input("b", &long, "text"),
            input("c", " \u{200b} ", "text"),
        ],
    );
    assert_eq!(fields[0].label, "Two lines");
    assert_eq!(fields[1].label.chars().count(), 128);
    assert!(fields[1].label.ends_with('…'));
    assert_eq!(fields[2].label, "c");
}

#[test]
fn an_empty_entry_is_the_one_of_its_kind() {
    let entries = empty_entries(&fields());
    assert_eq!(entries[0], Entry::Text(String::new()));
    assert_eq!(entries[3], Entry::Bool(false));
    assert_eq!(entries[5], Entry::Choice(None));
    assert_eq!(entries[8], Entry::Choice(None));
}

#[test]
fn what_is_sent_is_what_was_typed_and_an_empty_box_is_left_out() {
    let fields = &fields()[..9];
    let entries = [
        Entry::Text(" two\nlines ".into()),
        Entry::Text(String::new()),
        Entry::Text(" 7 ".into()),
        Entry::Bool(false),
        Entry::Text("2026-12-24T10:00:00Z".into()),
        Entry::Choice(Some("closed".into())),
        Entry::Text("bug, , docs ".into()),
        Entry::Text(String::new()),
        Entry::Choice(Some("area-1".into())),
    ];
    assert_eq!(
        form_values(fields, &entries).unwrap(),
        json!({
            "body": " two\nlines ", "count": 7, "draft": false, "due": "2026-12-24T10:00:00Z",
            "state": "closed", "labels": ["bug", "docs"], "area": "area-1",
        })
    );
    // A number that is not a whole one is sent as it is.
    let mut other = entries.clone();
    other[2] = Entry::Text("1.5".into());
    assert_eq!(form_values(fields, &other).unwrap()["count"], json!(1.5));
    // A bool is always sent, and a box of spaces only is sent as typed.
    let mut other = entries.clone();
    other[3] = Entry::Bool(true);
    other[1] = Entry::Text("  ".into());
    let sent = form_values(fields, &other).unwrap();
    assert_eq!(sent["draft"], json!(true));
    assert_eq!(sent["title"], json!("  "));
    // Tags of nothing but commas and spaces, and a number of spaces, are left out.
    let mut other = entries;
    other[6] = Entry::Text(" , ,".into());
    other[2] = Entry::Text("   ".into());
    let sent = form_values(fields, &other).unwrap();
    assert!(sent.get("labels").is_none());
    assert!(sent.get("count").is_none());
}

#[test]
fn a_required_field_left_empty_and_a_number_that_is_none_are_problems() {
    let fields = &fields()[..9];
    let mut entries = empty_entries(fields);
    entries[2] = Entry::Text("seven".into());
    assert_eq!(
        form_values(fields, &entries).unwrap_err(),
        [
            Problem {
                key: "body".into(),
                text: "Comment is required.".into()
            },
            Problem {
                key: "count".into(),
                text: "Count must be a number.".into()
            },
            Problem {
                key: "state".into(),
                text: "State is required.".into()
            },
        ]
    );
    // Not numbers either, and a problem names the field and never its value.
    for typed in ["NaN", "inf", "-inf", "1e999", "0x10", "7 8"] {
        entries[2] = Entry::Text(typed.into());
        let problems = form_values(fields, &entries).unwrap_err();
        assert_eq!(problems[1].text, "Count must be a number.", "{typed}");
    }
    // A whole number past `i64` is never rounded: it is a problem that
    // names the field and never the value.
    for typed in [
        "9223372036854775808",
        "18446744073709551615",
        "-9223372036854775809",
        "+99999999999999999999",
    ] {
        entries[2] = Entry::Text(typed.into());
        let problems = form_values(fields, &entries).unwrap_err();
        assert_eq!(problems[1].key, "count", "{typed}");
        assert_eq!(
            problems[1].text,
            "Count is too large a whole number to send."
        );
        assert!(!problems[1].text.contains(typed));
    }
    // The bounds themselves go through, as numbers.
    entries[0] = Entry::Text("x".into());
    entries[5] = Entry::Choice(Some("open".into()));
    for typed in ["9223372036854775807", "-9223372036854775808"] {
        entries[2] = Entry::Text(typed.into());
        assert!(form_values(fields, &entries).is_ok(), "{typed}");
    }
    entries[0] = Entry::Text(String::new());
    entries[5] = Entry::Choice(None);
    // A required field of spaces only is a text, and sent.
    entries[0] = Entry::Text("  ".into());
    entries[2] = Entry::Text(String::new());
    entries[5] = Entry::Choice(Some("open".into()));
    assert!(form_values(fields, &entries).is_ok());
}

#[test]
fn a_field_of_a_type_the_app_does_not_know_is_never_sent() {
    let fields = &fields()[9..];
    assert_eq!(
        form_values(fields, &[Entry::Text("red".into())]).unwrap_err(),
        [Problem {
            key: "colour".into(),
            text: "This version of the app cannot ask for Colour.".into()
        }]
    );
    // Whatever the entry holds, and with no entry at all.
    assert!(form_values(fields, &[]).is_err());
    // Left with the others, it keeps the whole form from being sent.
    let all = fields_with_entries();
    let problems = form_values(&all.0, &all.1).unwrap_err();
    assert_eq!(problems.len(), 1);
    assert_eq!(problems[0].key, "colour");
}

/// Every field, filled so that only the unknown one is a problem.
fn fields_with_entries() -> (Vec<FormField>, Vec<Entry>) {
    let fields = fields();
    let mut entries = empty_entries(&fields);
    entries[0] = Entry::Text("hello".into());
    entries[5] = Entry::Choice(Some("open".into()));
    (fields, entries)
}

#[test]
fn the_records_of_a_page_are_choices_by_id_and_cleaned_title() {
    let page = page(
        vec![
            item("area-1", "  Docs\nsite ", json!({})),
            item("area-2", "", json!({})),
            item("area-3", &"t".repeat(300), json!({})),
        ],
        None,
    );
    let choices = record_choices(&page);
    assert_eq!(
        choices[0],
        Choice {
            value: "area-1".into(),
            label: "Docs site".into()
        }
    );
    // A title with nothing left is shown as the id.
    assert_eq!(
        choices[1],
        Choice {
            value: "area-2".into(),
            label: "area-2".into()
        }
    );
    assert_eq!(choices[2].value, "area-3");
    assert_eq!(choices[2].label.chars().count(), 128);
    assert_eq!(RECORD_CHOICES_LIMIT, 200);
    assert!(CHOICES_CUT_TEXT.contains(&RECORD_CHOICES_LIMIT.to_string()));
}
