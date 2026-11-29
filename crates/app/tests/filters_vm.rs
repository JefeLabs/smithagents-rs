//! The filter chips above a tool's table, without a window: the editor a
//! field takes by its type, a condition read from and written to the filter
//! grammar's JSON (every condition from a view's preset or the daemon is
//! untrusted: a form this app cannot read is refused without a panic and
//! still has a chip), the chips of a view and a filter and their texts (each
//! piece a plugin controls cleaned and bounded, the app's words around it),
//! the values a menu offers, and what a person types on the editor line.

mod common;

use common::tools::github_status;
use serde_json::{json, Map, Value};
use smithagents_app::filters_vm::{
    chip_text, chips, condition_json, condition_of, differs_from_preset, editor_for, newer_text,
    older_text, preset_of, refused_change, typed_contains, typed_range, value_choices,
    with_condition, Condition, Editor, Typed, BOUNDS_CROSSED_TEXT, BOUND_TOO_LONG_TEXT,
    CHOSEN_FULL_TEXT, COMMA_TEXT, CONTAINS_TOO_LONG_TEXT, FILTER_TOO_LONG_TEXT, MAX_BOUND_CHARS,
    MAX_CHOSEN, MAX_CONDITIONS, MAX_CONTAINS_CHARS, MAX_FILTER_BYTES, MAX_MENU_VALUES,
    MAX_VALUE_CHARS, NOT_A_NUMBER_TEXT, SPANS, TOO_MANY_CONDITIONS_TEXT, UNREADABLE_TEXT,
};
use smithagents_core::plugin::{EnumValueInfo, FieldInfo, ViewInfo};

/// The fields of the GitHub plugin's `issue` resource.
fn issue_fields() -> Vec<FieldInfo> {
    github_status().resources[2].fields.clone()
}

/// The GitHub plugin's `issues` view: it offers `status`, `author`,
/// `labels` and `repository`, and its preset is `{"status": ["open"]}`.
fn issues_view() -> ViewInfo {
    github_status().views[0].clone()
}

fn field<'f>(fields: &'f [FieldInfo], key: &str) -> &'f FieldInfo {
    fields.iter().find(|field| field.key == key).unwrap()
}

fn s(words: &[&str]) -> Vec<String> {
    words.iter().map(|w| (*w).to_owned()).collect()
}

fn range(min: Option<f64>, max: Option<f64>) -> Condition {
    Condition::Range { min, max }
}

fn within() -> (
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
) {
    (None, None, None, None)
}

fn time(
    (newer_than, older_than, after, before): (
        Option<String>,
        Option<String>,
        Option<String>,
        Option<String>,
    ),
) -> Condition {
    Condition::Within {
        newer_than,
        older_than,
        after,
        before,
    }
}

fn newer(span: &str) -> Condition {
    let (_, older, after, before) = within();
    time((Some(span.into()), older, after, before))
}

fn older(span: &str) -> Condition {
    let (newer, _, after, before) = within();
    time((newer, Some(span.into()), after, before))
}

fn after(at: &str) -> Condition {
    let (newer, older, _, before) = within();
    time((newer, older, Some(at.into()), before))
}

fn before(at: &str) -> Condition {
    let (newer, older, after, _) = within();
    time((newer, older, after, Some(at.into())))
}

fn object(value: Value) -> Map<String, Value> {
    value.as_object().unwrap().clone()
}

#[test]
fn each_condition_reads_as_its_chip() {
    let f = issue_fields();
    let status = field(&f, "status");
    assert_eq!(chip_text("Status", Some(status), None), "Status");
    assert_eq!(
        chip_text(
            "Status",
            Some(status),
            Some(&Condition::Values(vec!["open".into(), "completed".into()]))
        ),
        "Status: Open, Completed"
    );
    assert_eq!(
        chip_text(
            "Labels",
            None,
            Some(&Condition::Values(s(&["bug", "ui", "docs", "a", "b"])))
        ),
        "Labels: bug, ui, docs and 2 more"
    );
    assert_eq!(
        chip_text("Private", None, Some(&Condition::Bool(true))),
        "Private: Yes"
    );
    assert_eq!(
        chip_text("Author", None, Some(&Condition::Contains("octo".into()))),
        "Author contains \"octo\""
    );
    assert_eq!(
        chip_text("Comments", None, Some(&range(Some(5.0), None))),
        "Comments: at least 5"
    );
    assert_eq!(
        chip_text("Comments", None, Some(&range(None, Some(9.0)))),
        "Comments: at most 9"
    );
    assert_eq!(
        chip_text("Comments", None, Some(&range(Some(5.0), Some(9.0)))),
        "Comments: 5 to 9"
    );
    assert_eq!(
        chip_text("Updated", None, Some(&newer("7d"))),
        "Updated: last 7 days"
    );
    assert_eq!(
        chip_text("Updated", None, Some(&older("1h"))),
        "Updated: over an hour ago"
    );
    assert_eq!(
        chip_text("Created", None, Some(&after("2026-01-01T00:00:00Z"))),
        "Created: after Jan 1, 2026"
    );
    assert_eq!(
        chip_text(
            "Repository",
            None,
            Some(&Condition::Record("github.com/octo/alpha".into()))
        ),
        "Repository: github.com/octo/alpha"
    );
    assert_eq!(
        (
            newer_text("1h"),
            newer_text("2d"),
            older_text("1w"),
            newer_text("9x")
        ),
        (
            Some("last hour".into()),
            Some("last 2 days".into()),
            Some("over a week ago".into()),
            None
        )
    );
}

#[test]
fn the_preset_is_the_first_filter_and_every_condition_has_a_chip() {
    let view = issues_view();
    let preset = view.filter.clone().unwrap().as_object().unwrap().clone();
    let chips_now = chips(&view, &issue_fields(), &preset);
    assert_eq!(
        chips_now
            .iter()
            .map(|c| (c.key.as_str(), c.text.as_str(), c.active))
            .collect::<Vec<_>>(),
        [
            ("status", "Status: Open", true),
            ("author", "Author", false),
            ("labels", "Labels", false),
            ("repository", "Repository", false)
        ]
    );
    assert!(!differs_from_preset(&view, &preset));
    let more = with_condition(&preset, "comments", Some(range(Some(5.0), None)));
    assert_eq!(
        chips(&view, &issue_fields(), &more).last().unwrap().text,
        "Comments: at least 5",
        "a condition the view does not offer still has its chip"
    );
    assert!(differs_from_preset(&view, &more));
    assert_eq!(with_condition(&preset, "status", None), Map::new());
}

#[test]
fn conditions_round_trip_the_grammar() {
    for json in [
        json!(["open", "draft"]),
        json!(true),
        json!({"contains": "octo"}),
        json!({"min": 5, "max": 9}),
        json!({"newer_than": "7d"}),
        json!({"after": "2026-01-01T00:00:00Z"}),
        json!("github.com/octo/alpha"),
    ] {
        assert_eq!(
            condition_json(&condition_of(&json).unwrap()),
            json,
            "{json}"
        );
    }
    assert_eq!(
        editor_for("repository", &issue_fields()),
        Some(Editor::OneRecord)
    );
    assert_eq!(
        editor_for("updated_at", &issue_fields()),
        Some(Editor::Spans)
    );
    assert_eq!(editor_for("nope", &issue_fields()), None);
    // value_choices: an enum's labels first in declared order, then a daemon value it does not list
    let fields = issue_fields();
    assert_eq!(
        value_choices(field(&fields, "status"), &s(&["wontfix", "open"])),
        [
            ("Open".to_owned(), "open".to_owned()),
            ("Completed".to_owned(), "completed".to_owned()),
            ("Not planned".to_owned(), "not_planned".to_owned()),
            ("wontfix".to_owned(), "wontfix".to_owned()),
        ]
    );
}

#[test]
fn each_field_type_takes_its_editor() {
    let fields = issue_fields();
    let editors: Vec<(&str, Option<Editor>)> = [
        "status",
        "labels",
        "repository",
        "author",
        "reference",
        "comments",
        "created_at",
        "updated_at",
        "title",
    ]
    .into_iter()
    .map(|key| (key, editor_for(key, &fields)))
    .collect();
    assert_eq!(
        editors,
        [
            ("status", Some(Editor::Values)),
            ("labels", Some(Editor::Values)),
            ("repository", Some(Editor::OneRecord)),
            ("author", Some(Editor::Contains)),
            ("reference", Some(Editor::Contains)),
            ("comments", Some(Editor::Range)),
            ("created_at", Some(Editor::Spans)),
            ("updated_at", Some(Editor::Spans)),
            ("title", None),
        ]
    );
    let repository = &github_status().resources[0].fields;
    assert_eq!(editor_for("private", repository), Some(Editor::YesNo));
    // A link is typed as a text is; a type this build does not know takes
    // no editor.
    let mut odd = repository.clone();
    odd[0].ty = "link".into();
    odd[1].ty = "colour".into();
    assert_eq!(editor_for("repository", &odd), Some(Editor::Contains));
    assert_eq!(editor_for("default_branch", &odd), None);
}

#[test]
fn every_span_and_unit_reads_as_words() {
    assert_eq!(
        SPANS.map(|span| (newer_text(span).unwrap(), older_text(span).unwrap())),
        [
            ("last hour".to_owned(), "over an hour ago".to_owned()),
            ("last day".to_owned(), "over a day ago".to_owned()),
            ("last 7 days".to_owned(), "over 7 days ago".to_owned()),
            ("last 30 days".to_owned(), "over 30 days ago".to_owned()),
        ]
    );
    assert_eq!(newer_text("1m").as_deref(), Some("last minute"));
    assert_eq!(older_text("15m").as_deref(), Some("over 15 minutes ago"));
    assert_eq!(newer_text("2w").as_deref(), Some("last 2 weeks"));
    assert_eq!(newer_text("9999w").as_deref(), Some("last 9,999 weeks"));
    // Only the grammar's spans: 1 to 9999 and one of m, h, d, w.
    for bad in [
        "", "h", "0h", "01h", "10000h", "7D", "7 d", "-7d", "7dd", "7.5d", "٧d", "7ｄ",
    ] {
        assert_eq!((newer_text(bad), older_text(bad)), (None, None), "{bad:?}");
    }
}

#[test]
fn a_condition_of_a_form_the_grammar_does_not_have_is_refused() {
    let refused = [
        // No value, or one of no condition's type.
        json!(null),
        json!(5),
        json!(2.5),
        json!(""),
        json!([]),
        json!({}),
        // Values that are not strings, and more than a condition takes.
        json!(["open", 5]),
        json!([null]),
        Value::from(vec![Value::from("v"); MAX_CHOSEN + 1]),
        Value::from(vec![Value::from("v"); 10_000]),
        // Unknown keys, and keys of two conditions at once.
        json!({"contains": "octo", "case": true}),
        json!({"min": 5, "step": 1}),
        json!({"contains": "octo", "min": 5}),
        json!({"newer_than": "7d", "max": 5}),
        json!({"any": ["open"]}),
        // Members of the wrong type.
        json!({"contains": 5}),
        json!({"contains": ""}),
        json!({"min": "5"}),
        json!({"min": null}),
        json!({"newer_than": 7}),
        json!({"after": true}),
        // NaN and the infinities reach JSON only as null.
        json!({"min": f64::NAN}),
        json!({"max": f64::INFINITY}),
        // Spans and times the grammar does not have.
        json!({"newer_than": "7"}),
        json!({"older_than": "0d"}),
        json!({"older_than": "10000d"}),
        json!({"newer_than": "1y"}),
        json!({"after": "2026-01-01"}),
        json!({"before": "yesterday"}),
        // Ranges that hold nothing.
        json!({"min": 9, "max": 5}),
        json!({"after": "2026-02-01T00:00:00Z", "before": "2026-01-01T00:00:00Z"}),
        // Too long for its condition.
        json!({"contains": "x".repeat(MAX_CONTAINS_CHARS + 1)}),
        Value::from("r".repeat(4097)),
    ];
    for value in refused {
        let shown = value.to_string();
        let shown = &shown[..shown.len().min(80)];
        assert_eq!(condition_of(&value), None, "{shown}");
    }
    // At the bounds, each is read.
    assert!(condition_of(&Value::from(vec![Value::from("v"); MAX_CHOSEN])).is_some());
    assert!(condition_of(&json!({"contains": "x".repeat(MAX_CONTAINS_CHARS)})).is_some());
    assert!(condition_of(&Value::from("r".repeat(4096))).is_some());
    assert_eq!(
        condition_of(&json!({"min": 5, "max": 5})),
        Some(range(Some(5.0), Some(5.0)))
    );
    assert_eq!(
        condition_of(&json!({"min": -2.5})),
        Some(range(Some(-2.5), None))
    );
    assert_eq!(
        condition_of(&json!({"newer_than": "30d", "before": "2026-01-01T00:00:00+02:00"})),
        Some(Condition::Within {
            newer_than: Some("30d".into()),
            older_than: None,
            after: None,
            before: Some("2026-01-01T00:00:00+02:00".into()),
        })
    );
}

#[test]
fn a_condition_this_app_cannot_read_is_a_chip_that_says_so() {
    let view = issues_view();
    let filter = object(json!({
        "status": {"any": ["open"]},
        "labels": Value::from(vec![Value::from("bug"); 10_000]),
        "comments": {"min": 9, "max": 5},
        "author": true,
        "mystery": {"near": "here"},
    }));
    let chips = chips(&view, &issue_fields(), &filter);
    let unreadable = |label: &str| format!("{label}: {UNREADABLE_TEXT}");
    assert_eq!(
        chips
            .iter()
            .map(|c| (c.key.as_str(), c.text.clone(), c.active, c.editor))
            .collect::<Vec<_>>(),
        [
            ("status", unreadable("Status"), true, Editor::Values),
            // A condition of another type than its field's is not read as
            // that field's.
            ("author", unreadable("Author"), true, Editor::Contains),
            ("labels", unreadable("Labels"), true, Editor::Values),
            (
                "repository",
                "Repository".to_owned(),
                false,
                Editor::OneRecord
            ),
            ("comments", unreadable("Comments"), true, Editor::Range),
            // No field and no form this app knows: the editor line, whose
            // Clear removes it.
            ("mystery", unreadable("mystery"), true, Editor::Contains),
        ]
    );
    // Each can be cleared, and nothing else of the filter changes.
    let mut cleared = filter.clone();
    for chip in &chips {
        cleared = with_condition(&cleared, &chip.key, None);
    }
    assert_eq!(cleared, Map::new());
    let one = with_condition(&filter, "mystery", None);
    assert_eq!(one.len(), filter.len() - 1);
    assert_eq!(one.get("status"), filter.get("status"), "sent as it was");
}

#[test]
fn a_condition_on_a_field_not_known_takes_the_editor_of_its_form() {
    let view = issues_view();
    let filter = object(json!({
        "tags": ["x"],
        "flag": false,
        "name": {"contains": "a"},
        "size": {"max": 3},
        "seen": {"older_than": "2d"},
        "owner": "github.com/octo",
    }));
    let editors: Vec<(String, String, Editor)> = chips(&view, &[], &filter)
        .into_iter()
        .map(|c| (c.key, c.text, c.editor))
        .collect();
    assert_eq!(
        editors,
        [
            ("tags".to_owned(), "tags: x".to_owned(), Editor::Values),
            ("flag".to_owned(), "flag: No".to_owned(), Editor::YesNo),
            (
                "name".to_owned(),
                "name contains \"a\"".to_owned(),
                Editor::Contains
            ),
            (
                "size".to_owned(),
                "size: at most 3".to_owned(),
                Editor::Range
            ),
            (
                "seen".to_owned(),
                "seen: over 2 days ago".to_owned(),
                Editor::Spans
            ),
            (
                "owner".to_owned(),
                "owner: github.com/octo".to_owned(),
                Editor::OneRecord
            ),
        ],
        "with no fields at all, the offered filters have no chip"
    );
}

#[test]
fn what_a_plugin_says_is_cleaned_and_cut_with_the_apps_words_around_it() {
    let mut fields = issue_fields();
    let status = fields.iter_mut().find(|f| f.key == "status").unwrap();
    status.label = "Sta\ntus\u{202e}".into();
    status.values[0].label = "O\u{2066}pen\r\n".into();
    status.values[1].label = "  ".into();
    let view = issues_view();
    let filter = object(json!({"status": ["open", "completed", "x\u{202e}y"]}));
    assert_eq!(
        chips(&view, &fields, &filter)[0].text,
        "Sta tus: O pen, completed, x y"
    );
    // The app's own words stay outside what was said.
    assert_eq!(
        chip_text(
            "Author\u{202e}",
            None,
            Some(&Condition::Contains("\"octo\u{2066}\n".into()))
        ),
        "Author contains \"\"octo\""
    );
    // Each piece is cut: a label and a value to 128 characters, a text to
    // 256, three values shown at most.
    let long = "a".repeat(5_000);
    let text = chip_text(
        &long,
        None,
        Some(&Condition::Values(vec![long.clone(); MAX_CHOSEN])),
    );
    assert_eq!(
        text.chars().count(),
        128 + 2 + 3 * 128 + 2 * 2 + " and 47 more".len()
    );
    assert!(text.ends_with("… and 47 more"));
    let text = chip_text("A", None, Some(&Condition::Contains(long.clone())));
    assert_eq!(
        text.chars().count(),
        "A contains \"\"".len() + MAX_CONTAINS_CHARS
    );
    let text = chip_text("A", None, Some(&Condition::Record(long.clone())));
    assert_eq!(text.chars().count(), "A: ".len() + 128);
    // A menu's choices are cleaned and cut as well; a value with nothing to
    // show is left out, and each is listed once.
    let mut labels = fields[4].clone();
    labels.values = vec![EnumValueInfo {
        value: "bug".into(),
        label: "Bug\u{200f}".into(),
        tone: None,
        category: None,
    }];
    let daemon = s(&["bug", "ui\n", "\u{2028}", "ui\n", &long]);
    let choices = value_choices(&labels, &daemon);
    assert_eq!(
        choices
            .iter()
            .map(|(label, value)| (label.chars().count(), value.len()))
            .collect::<Vec<_>>(),
        [(3, 3), (2, 3), (128, 5_000)]
    );
    assert_eq!(choices[0].0, "Bug");
    assert_eq!(
        choices[1],
        ("ui".to_owned(), "ui\n".to_owned()),
        "sent as written"
    );
}

#[test]
fn a_menu_lists_at_most_its_bound_of_each() {
    let fields = issue_fields();
    let mut status = field(&fields, "status").clone();
    status.values = (0..1_000)
        .map(|n| EnumValueInfo {
            value: format!("v{n}"),
            label: format!("V{n}"),
            tone: None,
            category: None,
        })
        .collect();
    let daemon: Vec<String> = (0..1_000).map(|n| format!("d{n}")).collect();
    let choices = value_choices(&status, &daemon);
    assert_eq!(choices.len(), 2 * MAX_MENU_VALUES);
    assert_eq!(choices[MAX_MENU_VALUES - 1].1, "v199");
    assert_eq!(choices[MAX_MENU_VALUES].1, "d0");
}

#[test]
fn dates_are_days_and_a_time_of_day_says_its_zone() {
    assert_eq!(
        chip_text("Created", None, Some(&before("2026-01-01T00:00:00Z"))),
        "Created: before Jan 1, 2026"
    );
    assert_eq!(
        chip_text("Created", None, Some(&after("2026-03-05T17:30:00+02:00"))),
        "Created: after Mar 5, 2026, 3:30 PM UTC"
    );
    let both = Condition::Within {
        newer_than: Some("30d".into()),
        older_than: None,
        after: Some("2026-01-01T00:00:00Z".into()),
        before: Some("2026-02-01T00:00:00Z".into()),
    };
    assert_eq!(
        chip_text("Updated", None, Some(&both)),
        "Updated: last 30 days and after Jan 1, 2026 and before Feb 1, 2026"
    );
    // A time or span that cannot be read, in a condition built by hand.
    assert_eq!(
        chip_text("Updated", None, Some(&after("soon"))),
        format!("Updated: {UNREADABLE_TEXT}")
    );
    assert_eq!(
        chip_text("Updated", None, Some(&newer("9x"))),
        format!("Updated: {UNREADABLE_TEXT}")
    );
    assert_eq!(chip_text("Updated", None, Some(&time(within()))), "Updated");
}

#[test]
fn numbers_read_as_the_table_writes_them_unless_that_would_round_them() {
    assert_eq!(
        chip_text("N", None, Some(&range(Some(1234.5), Some(1e6)))),
        "N: 1,234.5 to 1,000,000"
    );
    assert_eq!(
        chip_text("N", None, Some(&range(Some(-0.125), None))),
        "N: at least -0.125"
    );
    assert_eq!(
        chip_text("N", None, Some(&range(None, Some(-0.0)))),
        "N: at most 0"
    );
    assert_eq!(
        chip_text("N", None, Some(&range(Some(f64::NAN), None))),
        format!("N: {UNREADABLE_TEXT}")
    );
    assert_eq!(chip_text("N", None, Some(&range(None, None))), "N");
    // Written back as the grammar reads them: whole numbers as integers.
    assert_eq!(
        condition_json(&range(Some(5.0), Some(2.5))),
        json!({"min": 5, "max": 2.5})
    );
    assert_eq!(condition_json(&range(Some(-3.0), None)), json!({"min": -3}));
    assert_eq!(
        condition_json(&range(Some(1e300), None)),
        json!({"min": 1e300})
    );
}

#[test]
fn a_condition_that_holds_nothing_clears_its_key_and_one_that_cannot_be_sent_changes_nothing() {
    let preset = object(json!({"status": ["open"], "author": {"contains": "octo"}}));
    for empty in [
        Condition::Values(Vec::new()),
        Condition::Contains(String::new()),
        range(None, None),
        time(within()),
        Condition::Record(String::new()),
    ] {
        assert_eq!(
            with_condition(&preset, "status", Some(empty.clone())),
            object(json!({"author": {"contains": "octo"}})),
            "{empty:?}"
        );
    }
    for unsendable in [
        range(Some(f64::NAN), None),
        range(Some(1.0), Some(f64::INFINITY)),
    ] {
        assert_eq!(
            with_condition(&preset, "status", Some(unsendable.clone())),
            preset,
            "{unsendable:?}"
        );
    }
    // A key keeps its place when its condition changes.
    let changed = with_condition(&preset, "status", Some(Condition::Values(s(&["closed"]))));
    assert_eq!(changed.keys().collect::<Vec<_>>(), ["status", "author"]);
    assert_eq!(changed["status"], json!(["closed"]));
}

#[test]
fn a_view_without_a_preset_starts_with_none_and_a_preset_that_is_not_an_object_is_none() {
    let mut view = issues_view();
    view.filter = None;
    assert_eq!(preset_of(&view), Map::new());
    assert!(!differs_from_preset(&view, &Map::new()));
    view.filter = Some(json!(["open"]));
    assert_eq!(preset_of(&view), Map::new());
    view.filter = Some(json!({"status": ["open"]}));
    assert!(differs_from_preset(&view, &Map::new()));
    // The order of the keys does not count.
    view.filter = Some(json!({"status": ["open"], "author": {"contains": "o"}}));
    assert!(!differs_from_preset(
        &view,
        &object(json!({"author": {"contains": "o"}, "status": ["open"]}))
    ));
}

#[test]
fn an_offered_filter_is_listed_once_and_one_without_an_editor_has_no_chip() {
    let mut view = issues_view();
    view.filters = s(&["status", "status", "title", "nope", "updated_at"]);
    let keys: Vec<String> = chips(&view, &issue_fields(), &preset_of(&view))
        .into_iter()
        .map(|c| c.key)
        .collect();
    assert_eq!(keys, ["status", "updated_at"]);
    let updated = &chips(&view, &issue_fields(), &Map::new())[1];
    assert_eq!(
        (updated.text.as_str(), updated.editor),
        ("Updated", Editor::Spans)
    );
}

#[test]
fn a_typed_text_is_trimmed_and_bounded() {
    assert_eq!(typed_contains(""), Typed::Empty);
    assert_eq!(typed_contains("   "), Typed::Empty);
    assert_eq!(
        typed_contains("  octo "),
        Typed::Ready(Condition::Contains("octo".into()))
    );
    let most = "é".repeat(MAX_CONTAINS_CHARS);
    assert_eq!(
        typed_contains(&most),
        Typed::Ready(Condition::Contains(most.clone()))
    );
    assert_eq!(
        typed_contains(&format!("{most}x")),
        Typed::Refused(CONTAINS_TOO_LONG_TEXT)
    );
    assert_eq!(
        typed_contains(&"x".repeat(1_000_000)),
        Typed::Refused(CONTAINS_TOO_LONG_TEXT)
    );
}

#[test]
fn a_typed_bound_is_a_plain_decimal_number() {
    let ready = |min, max| Typed::Ready(range(min, max));
    // Accepted: an optional minus, digits, one decimal point; an empty side
    // is no bound.
    assert_eq!(typed_range("5", ""), ready(Some(5.0), None));
    assert_eq!(typed_range(" 5 ", " 9"), ready(Some(5.0), Some(9.0)));
    assert_eq!(typed_range("", "2.5"), ready(None, Some(2.5)));
    assert_eq!(typed_range("-3", "-0.5"), ready(Some(-3.0), Some(-0.5)));
    assert_eq!(typed_range(".5", "5."), ready(Some(0.5), Some(5.0)));
    assert_eq!(typed_range("7", "7"), ready(Some(7.0), Some(7.0)));
    let digits = "9".repeat(MAX_BOUND_CHARS);
    assert_eq!(
        typed_range(&digits, ""),
        ready(Some(digits.parse().unwrap()), None)
    );
    // Nothing typed: Apply waits and nothing is said.
    assert_eq!(typed_range("", ""), Typed::Empty);
    assert_eq!(typed_range("  ", "\t"), Typed::Empty);
    // Each of these is refused, and says why.
    for (min, max, why) in [
        ("1,5", "", COMMA_TEXT),
        ("", "1,000", COMMA_TEXT),
        ("1e9", "", NOT_A_NUMBER_TEXT),
        ("inf", "", NOT_A_NUMBER_TEXT),
        ("NaN", "", NOT_A_NUMBER_TEXT),
        ("+5", "", NOT_A_NUMBER_TEXT),
        ("5 6", "", NOT_A_NUMBER_TEXT),
        ("five", "", NOT_A_NUMBER_TEXT),
        (".", "", NOT_A_NUMBER_TEXT),
        ("-", "", NOT_A_NUMBER_TEXT),
        ("1.2.3", "", NOT_A_NUMBER_TEXT),
        ("--1", "", NOT_A_NUMBER_TEXT),
        ("٣", "", NOT_A_NUMBER_TEXT),
        ("5", "x", NOT_A_NUMBER_TEXT),
        ("9", "5", BOUNDS_CROSSED_TEXT),
    ] {
        assert_eq!(
            typed_range(min, max),
            Typed::Refused(why),
            "{min:?} {max:?}"
        );
    }
    assert_eq!(
        typed_range(&format!("{digits}9"), ""),
        Typed::Refused(BOUND_TOO_LONG_TEXT)
    );
    assert_eq!(
        BOUNDS_CROSSED_TEXT,
        "The first number must not be more than the second."
    );
    // Each sentence is a sentence.
    for why in [
        COMMA_TEXT,
        NOT_A_NUMBER_TEXT,
        BOUNDS_CROSSED_TEXT,
        BOUND_TOO_LONG_TEXT,
        CONTAINS_TOO_LONG_TEXT,
        TOO_MANY_CONDITIONS_TEXT,
        FILTER_TOO_LONG_TEXT,
        CHOSEN_FULL_TEXT,
    ] {
        assert!(
            why.ends_with('.') && why.starts_with(char::is_uppercase),
            "{why}"
        );
    }
}

#[test]
fn a_change_the_daemon_would_refuse_is_not_made() {
    assert_eq!((MAX_CONDITIONS, MAX_FILTER_BYTES), (8, 4096));
    assert_eq!(MAX_VALUE_CHARS, 128);
    assert_eq!(
        TOO_MANY_CONDITIONS_TEXT,
        "A filter holds at most 8 conditions. Clear one to add another."
    );
    assert_eq!(
        FILTER_TOO_LONG_TEXT,
        "This filter is too long. Clear a condition to add another."
    );
    assert_eq!(
        CHOSEN_FULL_TEXT,
        "At most 50 values can be chosen. Clear one to choose another."
    );
    let eight: Map<String, Value> = (0..MAX_CONDITIONS)
        .map(|n| (format!("f{n}"), json!(true)))
        .collect();
    // A ninth is refused; a change of one of the eight, or a clear, is not.
    let ninth = with_condition(&eight, "f8", Some(Condition::Bool(true)));
    assert_eq!(
        refused_change(&eight, &ninth),
        Some(TOO_MANY_CONDITIONS_TEXT)
    );
    let changed = with_condition(&eight, "f0", Some(Condition::Bool(false)));
    assert_eq!(refused_change(&eight, &changed), None);
    let cleared = with_condition(&eight, "f0", None);
    assert_eq!(refused_change(&eight, &cleared), None);

    // Past 4,096 bytes of compact JSON: refused when it grows, never when it
    // shrinks.
    let values = |n: usize| -> Vec<String> { (0..n).map(|i| format!("{i:0>80}")).collect() };
    let under = with_condition(&Map::new(), "labels", Some(Condition::Values(values(49))));
    let json = |filter: &Map<String, Value>| serde_json::to_string(filter).unwrap().len();
    assert!(json(&under) <= MAX_FILTER_BYTES, "{}", json(&under));
    let over = with_condition(&under, "labels", Some(Condition::Values(values(50))));
    assert!(json(&over) > MAX_FILTER_BYTES, "{}", json(&over));
    assert_eq!(refused_change(&under, &over), Some(FILTER_TOO_LONG_TEXT));
    let smaller = with_condition(
        &over,
        "labels",
        Some(Condition::Values(values(50)[1..].to_vec())),
    );
    assert_eq!(refused_change(&over, &smaller), None);
    assert_eq!(refused_change(&under, &under), None);
}
