//! The table a plugin's tool shows, without a window: its columns and the
//! cell of each value by its type (every value is text a plugin controls,
//! so each is cleaned, bounded and total), the Sort menu's entries and its
//! button's name, the pages it asks the daemon for, its refreshes, the
//! children of an expanded row, and the cap of 2,000 records. Sorting and filtering happen in the daemon: the table only
//! carries the query.

mod common;

use chrono::{DateTime, Utc};
use common::tools::{github_status, item, page};
use serde_json::{json, Map, Value};
use smithagents_app::table_vm::{
    cell, cell_link, child_cell, child_cells, columns, figure_text, sort_entries, sort_name,
    tone_token, web_address, Cell, CellKind, ColumnVm, Fetch, FetchFailure, FetchTarget, RowRef,
    SortChoice, TableModel, CAP_TEXT, CHILDREN_CAP_TEXT, CHILDREN_LIMIT, CHILDREN_NONE_TEXT,
    LOADING_TEXT, MAX_CELL_CHARS, MAX_CHIPS, MAX_EXPANDED, MAX_ROWS, MAX_SORT_COLUMNS,
    NOTHING_YET_TEXT, NO_MATCH_TEXT, NO_RECORDS_TEXT, PAGE_SIZE, SORT_LABEL, TRY_AGAIN_LABEL,
};
use smithagents_client::PluginItemsParams;
use smithagents_core::plugin::{FieldInfo, ResourceItem, SortInfo, ViewInfo};

fn t(at: &str) -> DateTime<Utc> {
    at.parse().unwrap()
}

/// The tests' clock: three hours after the fixture's records changed.
fn now() -> DateTime<Utc> {
    t("2026-11-29T12:00:00Z")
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

fn branch_fields() -> Vec<FieldInfo> {
    fields_of("branch")
}

/// The view of the GitHub plugin's tool `id`.
fn tool_view(id: &str) -> ViewInfo {
    github_status()
        .tools
        .into_iter()
        .find(|tool| tool.id == id)
        .unwrap_or_else(|| panic!("no tool {id}"))
        .view
}

fn issues_view() -> ViewInfo {
    tool_view("github:issues")
}

fn repos_view() -> ViewInfo {
    tool_view("github:repos")
}

fn keys(view: &ViewInfo) -> Vec<String> {
    view.columns.clone()
}

/// The column `key` of an issue.
fn issue_column(key: &str) -> ColumnVm {
    columns(&[key.to_owned()], &issue_fields()).remove(0)
}

/// The cell of an issue's `key`.
fn c(it: &ResourceItem, key: &str, now: DateTime<Utc>) -> Cell {
    cell(it, &issue_column(key), &issue_fields(), now)
}

/// `it` with its field `key` set to `value`.
fn with(it: &ResourceItem, key: &str, value: Value) -> ResourceItem {
    let mut it = it.clone();
    it.fields[key] = value;
    it
}

/// `n` issues whose ids start with `prefix`.
fn issues(prefix: &str, n: usize) -> Vec<ResourceItem> {
    (0..n)
        .map(|i| item(&format!("{prefix}{i}"), &format!("Issue {i}"), json!({})))
        .collect()
}

fn three() -> Vec<ResourceItem> {
    issues("old-", 3)
}

fn three_more() -> Vec<ResourceItem> {
    issues("late-", 3)
}

/// Two issues as the daemon orders them by comments, most first.
fn two() -> Vec<ResourceItem> {
    vec![item("b", "Bee", json!({})), item("a", "Ay", json!({}))]
}

fn ids(records: &[ResourceItem]) -> Vec<&str> {
    records.iter().map(|r| r.id.as_str()).collect()
}

fn repo(id: &str) -> ResourceItem {
    item(id, id.rsplit('/').next().unwrap_or(id), json!({}))
}

fn branch_item(name: &str, protected: bool, commit: &str) -> ResourceItem {
    item(
        &format!("github.com/octo/alpha@{name}"),
        name,
        json!({ "repository": "github.com/octo/alpha", "branch": name,
                "protected": protected, "commit": commit }),
    )
}

fn branch(name: &str) -> ResourceItem {
    branch_item(name, false, "abc1234")
}

/// The columns a repository's row expands to.
fn branch_columns() -> Vec<ColumnVm> {
    let children = repos_view()
        .children
        .expect("repositories expand to branches");
    columns(&children.columns, &branch_fields())
}

fn filter(value: Value) -> Map<String, Value> {
    match value {
        Value::Object(map) => map,
        other => panic!("not an object: {other}"),
    }
}

/// A table of the issues view whose first page answered `items` with
/// `next`.
fn issues_table(items: Vec<ResourceItem>, next: Option<&str>) -> TableModel {
    let (mut table, first) = TableModel::new(&issues_view());
    assert_eq!(table.answer(&first, Ok(page(items, next))), None);
    table
}

/// A table of the repositories view holding `repos`.
fn repos_table(repos: &[&str]) -> TableModel {
    let (mut table, first) = TableModel::new(&repos_view());
    let items = repos.iter().map(|id| repo(id)).collect();
    assert_eq!(table.answer(&first, Ok(page(items, None))), None);
    table
}

// ---- Columns and cells ---------------------------------------------------------

#[test]
fn columns_take_their_labels_and_kinds_from_the_fields() {
    let cols = columns(&keys(&issues_view()), &issue_fields());
    assert_eq!(
        cols.iter()
            .map(|c| (c.label.as_str(), c.kind, c.sortable))
            .collect::<Vec<_>>(),
        [
            ("Reference", CellKind::Text, false),
            ("Title", CellKind::Text, true),
            ("Status", CellKind::Enum, false),
            ("Author", CellKind::Text, false),
            ("Labels", CellKind::Tags, false),
            ("Comments", CellKind::Number, true),
            ("Updated", CellKind::Datetime, true)
        ]
    );
    assert!(cols[5].right_aligned() && !cols[1].right_aligned());
}

#[test]
fn a_key_with_no_field_is_text_under_its_own_name_and_the_built_ins_keep_theirs() {
    let mut fields = issue_fields();
    // A field may not take the place of a record's own title, url or time.
    fields[1].key = "title".into();
    let mut odd = fields[1].clone();
    odd.key = "odd".into();
    odd.label = "Line\none\u{202e}two".into();
    odd.ty = "money".into();
    fields.push(odd);
    let cols = columns(
        &["url".into(), "title".into(), "nope".into(), "odd".into()],
        &fields,
    );
    assert_eq!(
        cols.iter()
            .map(|c| (c.key.as_str(), c.label.as_str(), c.kind, c.sortable))
            .collect::<Vec<_>>(),
        [
            ("url", "URL", CellKind::Link, false),
            ("title", "Title", CellKind::Text, true),
            ("nope", "nope", CellKind::Text, false),
            ("odd", "Line one two", CellKind::Text, false),
        ]
    );
}

#[test]
fn each_type_has_its_cell() {
    let now = t("2026-11-29T12:00:00Z");
    let it = item(
        "github.com/octo/alpha#7",
        "Crash on save",
        json!({
        "reference": "#7", "status": "open", "labels": ["bug", "ui"], "comments": 1234,
        "created_at": "2026-11-29T09:00:00Z", "author": null }),
    );
    assert_eq!(
        c(&it, "status", now),
        Cell::Chip {
            label: "Open".into(),
            token: "status-ok"
        }
    );
    assert_eq!(
        c(&it, "labels", now),
        Cell::Chips(vec!["bug".into(), "ui".into()])
    );
    assert_eq!(c(&it, "comments", now), Cell::Figure("1,234".into()));
    assert_eq!(c(&it, "updated_at", now), Cell::Text("3h".into()));
    assert_eq!(c(&it, "author", now), Cell::Empty);
    assert_eq!(
        c(&with(&it, "status", json!("triaged")), "status", now),
        Cell::Chip {
            label: "triaged".into(),
            token: "muted-foreground"
        }
    );
    assert_eq!(
        c(&with(&it, "comments", json!("many")), "comments", now),
        Cell::Empty
    );
    assert_eq!(
        (figure_text(2.5), figure_text(1.0 / 3.0), figure_text(-3.0)),
        ("2.5".into(), "0.33".into(), "-3".into())
    );
    assert_eq!(
        Cell::Chips(vec!["bug".into(), "ui".into()]).text(),
        "bug, ui"
    );
}

#[test]
fn the_other_types_and_the_records_own_values_have_their_cells() {
    let mut it = item(
        "i",
        "Crash on save",
        json!({ "reference": "#7", "created_at": "2026-11-29T09:00:00Z" }),
    );
    it.url = Some("https://github.com/octo/alpha/issues/7".into());
    let fields = vec![
        field("done", "Done", "bool"),
        field("created_at", "Created", "datetime"),
        field("repository", "Repository", "ref"),
        field("home", "Home", "link"),
    ];
    let cell_of = |it: &ResourceItem, key: &str| {
        let column = columns(&[key.to_owned()], &fields).remove(0);
        cell(it, &column, &fields, now())
    };
    assert_eq!(cell_of(&it, "title"), Cell::Text("Crash on save".into()));
    assert_eq!(
        cell_of(&it, "url"),
        Cell::Text("https://github.com/octo/alpha/issues/7".into())
    );
    assert_eq!(cell_of(&it, "created_at"), Cell::Text("3h".into()));
    let it = with(&it, "done", json!(true));
    assert_eq!(cell_of(&it, "done"), Cell::Text("Yes".into()));
    assert_eq!(
        cell_of(&with(&it, "done", json!(false)), "done"),
        Cell::Text("No".into())
    );
    assert_eq!(
        cell_of(&with(&it, "done", json!("yes")), "done"),
        Cell::Empty
    );
    assert_eq!(
        cell_of(
            &with(&it, "repository", json!("github.com/octo/alpha")),
            "repository"
        ),
        Cell::Text("github.com/octo/alpha".into())
    );
    assert_eq!(
        cell_of(&with(&it, "home", json!("https://octo.example")), "home"),
        Cell::Text("https://octo.example".into())
    );
    // No url, no time of change, an empty title: nothing is drawn.
    let mut bare = item("j", "", json!({}));
    bare.updated_at = None;
    for key in [
        "title",
        "url",
        "updated_at",
        "done",
        "created_at",
        "repository",
        "home",
    ] {
        assert_eq!(cell_of(&bare, key), Cell::Empty, "{key}");
    }
}

/// A field of type `ty` with only its key and label.
fn field(key: &str, label: &str, ty: &str) -> FieldInfo {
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

#[test]
fn a_long_text_is_shown_as_it_is() {
    let long = "x".repeat(2_000); // over the 1024 bytes the daemon indexes
    let it = item("i", "T", json!({ "author": long }));
    assert_eq!(
        c(&it, "author", t("2026-11-29T12:00:00Z")),
        Cell::Text(long.clone())
    );
}

#[test]
fn a_text_is_one_line_of_at_most_its_bound() {
    let at = now();
    let it = item(
        "i",
        "Title\r\nwith\u{2028}breaks",
        json!({ "author": "octo\u{202e}cat\u{2066}\tx", "reference": "y".repeat(MAX_CELL_CHARS + 50) }),
    );
    assert_eq!(c(&it, "title", at), Cell::Text("Title with breaks".into()));
    assert_eq!(c(&it, "author", at), Cell::Text("octo cat x".into()));
    let cut = c(&it, "reference", at).text();
    assert_eq!(cut.chars().count(), MAX_CELL_CHARS);
    assert!(cut.ends_with('…') && cut.starts_with("yyy"));
    // Only spaces, or only marks, is no value.
    assert_eq!(
        c(&with(&it, "author", json!(" \u{200f}\n ")), "author", at),
        Cell::Empty
    );
}

#[test]
fn a_value_of_the_wrong_type_or_a_record_without_fields_draws_nothing() {
    let at = now();
    let typed = item(
        "i",
        "T",
        json!({ "status": 3, "labels": "bug", "comments": [1], "author": 7, "reference": {"a": 1} }),
    );
    for key in ["status", "labels", "comments", "author", "reference"] {
        assert_eq!(c(&typed, key, at), Cell::Empty, "{key}");
    }
    for fields in [json!(null), json!([1, 2]), json!("fields"), json!(5)] {
        let odd = item("i", "T", fields.clone());
        for key in ["status", "labels", "comments", "author"] {
            assert_eq!(c(&odd, key, at), Cell::Empty, "{key} of {fields}");
        }
        assert_eq!(c(&odd, "title", at), Cell::Text("T".into()));
    }
}

#[test]
fn dates_that_do_not_parse_lie_ahead_or_long_ago_still_have_a_cell() {
    let fields = vec![field("created_at", "Created", "datetime")];
    let column = columns(&["created_at".into()], &fields).remove(0);
    let at = |value: Value| {
        cell(
            &item("i", "T", json!({ "created_at": value })),
            &column,
            &fields,
            now(),
        )
    };
    assert_eq!(at(json!("yesterday")), Cell::Empty);
    assert_eq!(at(json!("2026-13-40T99:00:00Z")), Cell::Empty);
    assert_eq!(at(json!(1_764_400_000)), Cell::Empty);
    assert_eq!(at(json!("2099-01-01T00:00:00Z")), Cell::Text("now".into()));
    assert_eq!(
        at(json!("2026-11-29T11:55:00+00:00")),
        Cell::Text("5m".into())
    );
    let ancient = at(json!("0001-01-01T00:00:00Z")).text();
    assert!(ancient.ends_with('d') && ancient.len() > 3, "{ancient}");
    // `updated_at` comes typed with the record; a time ahead is "now".
    let mut ahead = item("i", "T", json!({}));
    ahead.updated_at = Some(t("2100-01-01T00:00:00Z"));
    assert_eq!(c(&ahead, "updated_at", now()), Cell::Text("now".into()));
}

#[test]
fn numbers_are_grouped_and_rounded_and_any_number_has_a_figure() {
    let at = now();
    let figure = |value: Value| {
        c(
            &item("i", "T", json!({ "comments": value })),
            "comments",
            at,
        )
    };
    assert_eq!(figure(json!(0)), Cell::Figure("0".into()));
    assert_eq!(figure(json!(-0.0)), Cell::Figure("0".into()));
    assert_eq!(figure(json!(-0.001)), Cell::Figure("0".into()));
    assert_eq!(figure(json!(999)), Cell::Figure("999".into()));
    assert_eq!(
        figure(json!(-1_234_567.891)),
        Cell::Figure("-1,234,567.89".into())
    );
    assert_eq!(figure(json!(2.0)), Cell::Figure("2".into()));
    assert_eq!(figure(json!(0.1)), Cell::Figure("0.1".into()));
    // Integers past 2^53 keep every digit.
    assert_eq!(
        figure(json!(u64::MAX)),
        Cell::Figure("18,446,744,073,709,551,615".into())
    );
    assert_eq!(
        figure(json!(i64::MIN)),
        Cell::Figure("-9,223,372,036,854,775,808".into())
    );
    let huge = figure(json!(1e300)).text();
    assert!(
        huge.starts_with("1,000,000,") && huge.len() < 420,
        "{}",
        huge.len()
    );
    assert_eq!(figure_text(f64::MAX).len(), 411);
    for odd in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        assert_eq!(figure_text(odd), "", "{odd}");
    }
    assert_eq!(figure_text(-0.0), "0");
}

#[test]
fn tags_are_chips_of_strings_bounded_in_number_and_length() {
    let at = now();
    let tags = |value: Value| c(&item("i", "T", json!({ "labels": value })), "labels", at);
    assert_eq!(
        tags(json!(["bug", 7, null, {"a": 1}, " ", "ui\nux", true])),
        Cell::Chips(vec!["bug".into(), "ui ux".into()])
    );
    assert_eq!(tags(json!([])), Cell::Empty);
    assert_eq!(tags(json!([1, 2])), Cell::Empty);
    let many: Vec<String> = (0..10_000).map(|i| format!("t{i}")).collect();
    let Cell::Chips(chips) = tags(json!(many)) else {
        panic!("tags are chips");
    };
    assert_eq!(chips.len(), MAX_CHIPS + 1);
    assert_eq!(chips[MAX_CHIPS - 1], format!("t{}", MAX_CHIPS - 1));
    assert_eq!(chips[MAX_CHIPS], "and 9,950 more");
    let Cell::Chips(long) = tags(json!(["z".repeat(5_000)])) else {
        panic!("tags are chips");
    };
    assert_eq!(long[0].chars().count(), 128);
}

#[test]
fn an_enum_shows_its_declared_label_cleaned_and_else_its_own_value() {
    let at = now();
    let mut fields = issue_fields();
    let status = fields.iter_mut().find(|f| f.key == "status").unwrap();
    status.values[0].label = "Op\u{202e}en\n".into();
    status.values[1].label = "  ".into();
    let column = columns(&["status".into()], &fields).remove(0);
    let chip = |value: Value| {
        cell(
            &item("i", "T", json!({ "status": value })),
            &column,
            &fields,
            at,
        )
    };
    assert_eq!(
        chip(json!("open")),
        Cell::Chip {
            label: "Op en".into(),
            token: "status-ok"
        }
    );
    // A blank label shows the value itself.
    assert_eq!(
        chip(json!("completed")),
        Cell::Chip {
            label: "completed".into(),
            token: "muted-foreground"
        }
    );
    assert_eq!(chip(json!("")), Cell::Empty);
    assert_eq!(chip(json!(["open"])), Cell::Empty);
}

#[test]
fn tones_map_to_status_tokens() {
    for (tone, token) in [
        (Some("ok"), "status-ok"),
        (Some("warn"), "status-warn"),
        (Some("error"), "status-error"),
        (Some("info"), "status-info"),
        (Some("neutral"), "muted-foreground"),
        (None, "muted-foreground"),
        (Some("loud"), "muted-foreground"),
    ] {
        assert_eq!(tone_token(tone), token, "{tone:?}");
    }
}

// ---- Links ---------------------------------------------------------------------

#[test]
fn only_an_absolute_web_address_opens() {
    // What opens is the very text the cell shows.
    for address in [
        "https://github.com/octo/alpha/pull/7",
        "http://octo.example/a?b=c#d",
        "HTTPS://GitHub.com/octo",
        "https://github.com",
        "http://octo.example:8080/x",
        "http://127.0.0.1/",
        "http://[::1]:8080/",
        // A host the plugin writes in punycode is shown as written, and
        // the parser keeps it so: what is read is what opens.
        "https://xn--mnchen-3ya.de/",
    ] {
        assert_eq!(web_address(address).as_deref(), Some(address));
    }
    for refused in [
        // A host the parser would turn into another: a look-alike letter,
        // an encoded dot, an ideographic full stop, a missing host, a
        // number in another base.
        "https://g\u{456}thub.com/",
        "https://github.com%2Eevil.example/",
        "https://github.com\u{3002}evil.example/",
        "http:///octo.example",
        "http://0x7f.1/",
        "http://[0:0::1]/",
        // An authority the parser writes otherwise: an empty user, a
        // default or empty port.
        "https://@octo.example/",
        "http://octo.example:80/",
        "https://octo.example:443/",
        "https://octo.example:/",
        "javascript:alert(1)",
        "file:///etc/hosts",
        "data:text/html,<b>hi</b>",
        "smithagents://app/x",
        "mailto:octo@example.com",
        "/octo/alpha",
        "github.com/octo/alpha",
        "http:octo.example",
        "https:/octo.example",
        "https:\\\\octo.example",
        "https://octo.example\\@evil.example",
        "https://user:secret@octo.example/",
        "https://github.com@evil.example/",
        "https://octo.example/\nnext",
        "https://octo.example/a\tb",
        " https://octo.example/",
        "https://octo.example/ a",
        "https://octo.example/\u{202e}moc",
        "https://",
        "https://[::1",
        "",
    ] {
        assert_eq!(web_address(refused), None, "{refused:?}");
    }
    let long = format!("https://octo.example/{}", "a".repeat(MAX_CELL_CHARS));
    assert_eq!(web_address(&long), None, "longer than a cell shows");
}

#[test]
fn a_link_cell_offers_its_address_only_when_it_is_one() {
    let fields = vec![field("home", "Home", "link"), field("note", "Note", "text")];
    let cols = columns(&["url".into(), "home".into(), "note".into()], &fields);
    let mut it = item(
        "i",
        "T",
        json!({ "home": "javascript:alert(1)", "note": "https://octo.example/" }),
    );
    it.url = Some("https://github.com/octo/alpha/issues/7".into());
    assert_eq!(
        cell_link(&it, &cols[0]).as_deref(),
        Some("https://github.com/octo/alpha/issues/7")
    );
    assert_eq!(
        cell_link(&it, &cols[0]),
        Some(cell(&it, &cols[0], &fields, now()).text()),
        "the address opened is the text shown"
    );
    assert_eq!(cell_link(&it, &cols[1]), None, "not a web address");
    assert_eq!(
        cell(&it, &cols[1], &fields, now()),
        Cell::Text("javascript:alert(1)".into())
    );
    assert_eq!(
        cell_link(&it, &cols[2]),
        None,
        "a text field is never a link"
    );
    let it = with(&it, "home", json!("https://octo.example/home"));
    assert_eq!(
        cell_link(&it, &cols[1]).as_deref(),
        Some("https://octo.example/home")
    );
    assert_eq!(cell_link(&with(&it, "home", json!(5)), &cols[1]), None);
    let mut no_url = it.clone();
    no_url.url = None;
    assert_eq!(cell_link(&no_url, &cols[0]), None);
}

// ---- Pages ---------------------------------------------------------------------

#[test]
fn the_first_page_is_asked_with_the_views_sort_and_preset() {
    let (table, fetch) = TableModel::new(&issues_view());
    assert_eq!(
        (fetch.target.clone(), fetch.resource.as_str()),
        (FetchTarget::Rows, "issue")
    );
    assert_eq!(
        fetch.params,
        PluginItemsParams {
            limit: Some(100),
            sort: Some("updated_at:desc".into()),
            filter: Some(json!({"status": ["open"]})),
            ..Default::default()
        }
    );
    assert_eq!(table.note(true).as_deref(), Some("Loading…"));
    assert_eq!(table.query().sort, issues_view().sort);
    assert_eq!(table.query().filter, filter(json!({"status": ["open"]})));
}

#[test]
fn pages_follow_their_token_and_stop_at_two_thousand_rows() {
    let (mut table, first) = TableModel::new(&issues_view());
    assert_eq!(table.more(), None, "the first page is in flight");
    assert_eq!(
        table.answer(&first, Ok(page(issues("p0-", 100), Some("t1")))),
        None
    );
    assert!(table.has_more());
    let mut fetch = table.more().expect("the next page");
    assert_eq!(
        fetch.params,
        PluginItemsParams {
            after: Some("t1".into()),
            ..first.params.clone()
        }
    );
    assert_eq!(table.more(), None, "one page at a time");
    for n in 1..20 {
        assert_eq!(table.note(true), None);
        let token = format!("t{}", n + 1);
        let answer = page(issues(&format!("p{n}-"), 100), Some(token.as_str()));
        assert_eq!(table.answer(&fetch, Ok(answer)), None);
        if n < 19 {
            fetch = table.more().expect("the next page");
            assert_eq!(fetch.params.after.as_deref(), Some(token.as_str()));
        }
    }
    assert_eq!(table.records().len(), 2_000);
    assert_eq!(table.records().len(), MAX_ROWS);
    assert_eq!(table.more(), None);
    assert!(!table.has_more());
    assert!(table.at_cap());
    assert_eq!(
        table.note(true).as_deref(),
        Some("Showing the first 2,000 records. Sort or filter to see the others.")
    );
    assert_eq!(table.note(true).as_deref(), Some(CAP_TEXT));
}

#[test]
fn a_page_longer_than_asked_is_held_only_to_the_cap() {
    let table = issues_table(issues("big-", 2_500), None);
    assert_eq!(table.records().len(), MAX_ROWS);
    assert!(table.at_cap(), "records were left out");
    assert_eq!(table.note(true).as_deref(), Some(CAP_TEXT));

    // Exactly 2,000 records and no next page: all are shown, no cap.
    let mut table = issues_table(issues("p0-", 1_000), Some("t1"));
    let next = table.more().unwrap();
    table.answer(&next, Ok(page(issues("p1-", 1_000), None)));
    assert_eq!(table.records().len(), MAX_ROWS);
    assert!(!table.at_cap());
    assert_eq!(table.note(true), None);
}

#[test]
fn a_token_that_does_not_move_or_a_page_with_nothing_new_ends_the_listing() {
    // The same token again.
    let mut table = issues_table(issues("a-", 100), Some("t1"));
    let next = table.more().unwrap();
    table.answer(&next, Ok(page(issues("b-", 100), Some("t1"))));
    assert_eq!(table.records().len(), 200);
    assert_eq!(table.more(), None);
    assert!(!table.has_more());

    // The same records again under a new token.
    let mut table = issues_table(issues("a-", 100), Some("t1"));
    let next = table.more().unwrap();
    table.answer(&next, Ok(page(issues("a-", 100), Some("t2"))));
    assert_eq!(table.records().len(), 100, "a record is held once");
    assert_eq!(table.more(), None);

    // An empty page that says there is more.
    let mut table = issues_table(issues("a-", 100), Some("t1"));
    let next = table.more().unwrap();
    table.answer(&next, Ok(page(Vec::new(), Some("t2"))));
    assert_eq!(table.more(), None);
    assert!(!table.at_cap());
}

#[test]
fn an_answer_that_was_not_asked_for_changes_nothing() {
    let (mut table, first) = TableModel::new(&issues_view());
    let stranger = Fetch {
        params: PluginItemsParams {
            after: Some("forged".into()),
            ..first.params.clone()
        },
        ..first.clone()
    };
    assert_eq!(table.answer(&stranger, Ok(page(three(), None))), None);
    assert!(table.records().is_empty());
    assert_eq!(table.note(true).as_deref(), Some(LOADING_TEXT));
    let older = Fetch {
        generation: first.generation.wrapping_sub(1),
        ..first.clone()
    };
    assert_eq!(table.answer(&older, Ok(page(three(), None))), None);
    assert!(table.records().is_empty());

    table.answer(&first, Ok(page(three(), Some("t1"))));
    assert_eq!(table.records().len(), 3);
    // The same answer twice is taken once.
    assert_eq!(table.answer(&first, Ok(page(three_more(), None))), None);
    assert_eq!(ids(table.records()), ["old-0", "old-1", "old-2"]);
    assert!(table.has_more());
    // A children's answer for a table without children.
    let kids = Fetch {
        target: FetchTarget::Children {
            parent: "old-0".into(),
        },
        ..first.clone()
    };
    assert_eq!(table.answer(&kids, Ok(page(three_more(), None))), None);
    assert_eq!(
        table.rows(),
        [RowRef::Record(0), RowRef::Record(1), RowRef::Record(2)]
    );
}

#[test]
fn a_sort_change_while_a_page_is_in_flight_drops_that_page() {
    let (mut table, first) = TableModel::new(&issues_view());
    table.answer(&first, Ok(page(three(), Some("t1"))));
    let next = table.more().unwrap();
    let sorted = table.sort_by("comments", "desc");
    assert_eq!(
        (sorted.params.after.clone(), sorted.params.sort.as_deref()),
        (None, Some("comments:desc"))
    );
    assert_eq!(sorted.params.filter, first.params.filter);
    assert!(table.records().is_empty());
    assert_eq!(
        table.answer(&next, Ok(page(three_more(), Some("t2")))),
        None
    );
    assert!(table.records().is_empty(), "the late page is dropped");
    table.answer(&sorted, Ok(page(two(), None)));
    assert_eq!(ids(table.records()), ["b", "a"]);
    assert_eq!(
        table.more(),
        None,
        "no token from the old query is ever sent"
    );
}

#[test]
fn a_reset_sort_goes_back_to_the_views_sort() {
    let mut table = issues_table(three(), None);
    table.sort_by("comments", "asc");
    assert_eq!(table.query().sort.by, "comments");
    let reset = table.reset_sort();
    assert_eq!(reset.params.sort.as_deref(), Some("updated_at:desc"));
    assert_eq!(reset.params.after, None);
    assert_eq!(table.query().sort, issues_view().sort);
    assert!(table.records().is_empty());
}

// ---- The Sort menu -------------------------------------------------------------

#[test]
fn the_sort_menu_lists_each_way_of_each_sortable_column_and_the_views_own() {
    // The issues view's columns: title, comments and updated_at are
    // sortable (columns 1, 5 and 6).
    let fields = issue_fields();
    let cols = columns(&keys(&issues_view()), &fields);
    let view_sort = SortInfo {
        by: "updated_at".into(),
        dir: "desc".into(),
    };
    let entries = |sort: &SortInfo| {
        sort_entries(&cols, sort, &view_sort, &fields)
            .into_iter()
            .map(|e| (e.choice, e.text, e.checked))
            .collect::<Vec<_>>()
    };
    use SortChoice::{Column, ViewSort};
    assert_eq!(
        entries(&view_sort),
        [
            (
                Column {
                    col: 1,
                    dir: "desc"
                },
                "Title, descending".into(),
                false
            ),
            (
                Column { col: 1, dir: "asc" },
                "Title, ascending".into(),
                false
            ),
            (
                Column {
                    col: 5,
                    dir: "desc"
                },
                "Comments, descending".into(),
                false
            ),
            (
                Column { col: 5, dir: "asc" },
                "Comments, ascending".into(),
                false
            ),
            (
                Column {
                    col: 6,
                    dir: "desc"
                },
                "Updated, descending".into(),
                false
            ),
            (
                Column { col: 6, dir: "asc" },
                "Updated, ascending".into(),
                false
            ),
            (
                ViewSort,
                "The view's own sort (Updated, descending)".into(),
                true
            ),
        ]
    );
    let by_comments = SortInfo {
        by: "comments".into(),
        dir: "asc".into(),
    };
    let checked: Vec<_> = entries(&by_comments)
        .into_iter()
        .filter(|e| e.2)
        .map(|e| e.0)
        .collect();
    assert_eq!(
        checked,
        [Column { col: 5, dir: "asc" }],
        "exactly one, the current one"
    );
    assert_eq!(
        sort_name(&view_sort, &view_sort, &fields),
        "Sort: Updated, descending (the view's own sort)"
    );
    assert_eq!(
        sort_name(&by_comments, &view_sort, &fields),
        "Sort: Comments, ascending"
    );
    // The view's own sort is said by its key's label, a column or not.
    let by_created = SortInfo {
        by: "created_at".into(),
        dir: "asc".into(),
    };
    let own = sort_entries(&cols, &by_created, &by_created, &fields);
    assert_eq!(
        (
            own.last().unwrap().text.as_str(),
            own.last().unwrap().checked
        ),
        ("The view's own sort (Created, ascending)", true)
    );
    assert_eq!(own.iter().filter(|e| e.checked).count(), 1);

    // No sortable column: no entry at all.
    let unsortable = columns(
        &["reference".into(), "status".into(), "url".into()],
        &fields,
    );
    assert_eq!(
        sort_entries(&unsortable, &view_sort, &view_sort, &fields),
        []
    );

    // Twenty sortable columns: the first 16, twice each, then the view's
    // own (33 entries).
    let many: Vec<FieldInfo> = (0..20)
        .map(|n| FieldInfo {
            sortable: true,
            ..field(&format!("n{n:02}"), &format!("Number {n}"), "number")
        })
        .collect();
    let many_keys: Vec<String> = many.iter().map(|f| f.key.clone()).collect();
    let listed = sort_entries(&columns(&many_keys, &many), &view_sort, &view_sort, &many);
    assert_eq!(listed.len(), 2 * MAX_SORT_COLUMNS + 1);
    assert_eq!(listed.len(), 33);
    assert_eq!(
        listed[31].choice,
        Column {
            col: 15,
            dir: "asc"
        }
    );
    assert_eq!(listed[31].text, "Number 15, ascending");
    assert_eq!(listed[32].choice, ViewSort);

    // A sortable field whose label is 300 characters with a zero-width
    // space in it: its entries and the name hold it as `columns` shows it,
    // cut to 128 characters, the space a plain one.
    let mut long_fields = issue_fields();
    long_fields.push(FieldInfo {
        sortable: true,
        ..field(
            "long",
            &format!("{}\u{200b}{}", "a".repeat(100), "b".repeat(199)),
            "text",
        )
    });
    let long_cols = columns(&["long".into()], &long_fields);
    let shown = long_cols[0].label.clone();
    assert_eq!(shown.chars().count(), 128);
    assert!(
        shown.starts_with(&format!("{} b", "a".repeat(100))),
        "{shown}"
    );
    assert!(shown.ends_with('…'));
    let by_long = SortInfo {
        by: "long".into(),
        dir: "desc".into(),
    };
    let listed = sort_entries(&long_cols, &by_long, &view_sort, &long_fields);
    assert_eq!(
        (listed[0].text.clone(), listed[0].checked),
        (format!("{shown}, descending"), true)
    );
    assert_eq!(listed[1].text, format!("{shown}, ascending"));
    assert_eq!(
        sort_name(&by_long, &view_sort, &long_fields),
        format!("Sort: {shown}, descending")
    );
    assert_eq!(SORT_LABEL, "Sort");
}

#[test]
fn a_filter_change_starts_from_the_first_page_and_an_empty_one_sends_none() {
    let mut table = issues_table(three(), Some("t1"));
    let completed = table.set_filter(filter(json!({"status": ["completed"]})));
    assert_eq!(completed.params.after, None);
    assert_eq!(
        completed.params.filter,
        Some(json!({"status": ["completed"]}))
    );
    assert_eq!(completed.params.sort.as_deref(), Some("updated_at:desc"));
    assert!(table.records().is_empty());

    let everything = table.set_filter(Map::new());
    assert_eq!(everything.params.filter, None);
    assert_eq!(table.answer(&completed, Ok(page(three(), None))), None);
    assert!(table.records().is_empty(), "an answer to the filter before");
    table.answer(&everything, Ok(page(Vec::new(), None)));
    assert_eq!(table.note(true).as_deref(), Some("No records."));
    assert_eq!(table.note(true).as_deref(), Some(NO_RECORDS_TEXT));
    assert_eq!(table.note(false).as_deref(), Some("Nothing listed yet."));
    assert_eq!(table.note(false).as_deref(), Some(NOTHING_YET_TEXT));

    let preset = table.set_filter(filter(issues_view().filter.unwrap()));
    assert_eq!(table.note(true).as_deref(), Some(LOADING_TEXT));
    table.answer(&preset, Ok(page(Vec::new(), None)));
    assert_eq!(
        table.note(true).as_deref(),
        Some("No records match these filters.")
    );
    assert_eq!(table.note(true).as_deref(), Some(NO_MATCH_TEXT));
}

// ---- Refreshes -----------------------------------------------------------------

/// A table holding 250 issues, read in pages of 100, 100 and 50.
fn table_of_250() -> TableModel {
    let mut table = issues_table(issues("a-", 100), Some("t1"));
    let second = table.more().unwrap();
    table.answer(&second, Ok(page(issues("b-", 100), Some("t2"))));
    let third = table.more().unwrap();
    table.answer(&third, Ok(page(issues("c-", 50), None)));
    assert_eq!(table.records().len(), 250);
    assert_eq!(table.more(), None);
    table
}

#[test]
fn a_refresh_reads_as_many_rows_as_are_held_and_swaps_them_in_at_the_end() {
    let mut table = table_of_250();
    let old = table.records().to_vec();
    let refresh = table.changed(true, false);
    assert_eq!(refresh.len(), 1);
    assert_eq!(refresh[0].target, FetchTarget::Rows);
    assert_eq!(refresh[0].params.after, None);
    assert_eq!(refresh[0].params.limit, Some(PAGE_SIZE));

    let follow = table
        .answer(&refresh[0], Ok(page(issues("n-", 100), Some("r1"))))
        .expect("the refresh's next page");
    assert_eq!(follow.params.after.as_deref(), Some("r1"));
    assert_eq!(
        table.records(),
        old.as_slice(),
        "the old rows stay until the end"
    );
    assert_eq!(table.more(), None, "no page of its own during a refresh");
    assert!(
        table.changed(true, false).is_empty(),
        "a second change waits"
    );

    let last = table
        .answer(&follow, Ok(page(issues("m-", 100), Some("r2"))))
        .expect("the refresh's last page");
    assert_eq!(last.params.after.as_deref(), Some("r2"));
    assert_eq!(table.records(), old.as_slice());
    let again = table
        .answer(&last, Ok(page(issues("o-", 50), None)))
        .expect("the one more refresh the second change asked for");
    assert_eq!(again.params.after, None);
    assert_eq!(table.records().len(), 250);
    assert_eq!(table.records()[0].id, "n-0");
    assert_eq!(table.records()[249].id, "o-49");

    // A refresh that fails keeps the records shown.
    let shown = table.records().to_vec();
    assert_eq!(
        table.answer(
            &again,
            Err(FetchFailure::Other("The daemon did not answer".into()))
        ),
        None
    );
    assert_eq!(table.records(), shown.as_slice());
}

#[test]
fn a_refresh_that_reads_past_what_was_held_keeps_its_place_to_read_on() {
    let mut table = issues_table(issues("a-", 150), Some("t1"));
    let refresh = table.changed(true, false).remove(0);
    let follow = table
        .answer(&refresh, Ok(page(issues("n-", 100), Some("r1"))))
        .unwrap();
    assert_eq!(
        table.answer(&follow, Ok(page(issues("m-", 100), Some("r2")))),
        None
    );
    assert_eq!(table.records().len(), 200);
    assert_eq!(table.more().unwrap().params.after.as_deref(), Some("r2"));
}

#[test]
fn a_change_during_a_page_refreshes_after_it() {
    let (mut table, first) = TableModel::new(&issues_view());
    assert!(
        table.changed(true, false).is_empty(),
        "the first page is in flight"
    );
    let refresh = table
        .answer(&first, Ok(page(three(), None)))
        .expect("the refresh the change asked for");
    assert_eq!(refresh.params.after, None);
    assert_eq!(table.records().len(), 3);
    table.answer(&refresh, Ok(page(two(), None)));
    assert_eq!(ids(table.records()), ["b", "a"]);
}

#[test]
fn a_bad_cursor_reads_again_from_the_first_page() {
    let mut table = issues_table(three(), Some("t1"));
    let next = table.more().unwrap();
    let again = table
        .answer(&next, Err(FetchFailure::BadCursor))
        .expect("a fetch with no after");
    assert_eq!(again.params.after, None);
    assert_eq!(again.params.sort, next.params.sort);
    assert_eq!(table.records().len(), 3, "the rows stay while it reads");
}

#[test]
fn a_bad_cursor_starts_over_only_once_in_a_query() {
    let mut table = issues_table(three(), Some("t1"));
    let next = table.more().unwrap();
    let again = table.answer(&next, Err(FetchFailure::BadCursor)).unwrap();
    // A daemon that always answers so.
    assert_eq!(table.answer(&again, Err(FetchFailure::BadCursor)), None);
    assert_eq!(table.records().len(), 3);
    let note = table.note(true).unwrap();
    assert!(note.starts_with("Could not load the records: "), "{note}");
    assert_eq!(table.more(), None);

    // A new query may start over once again.
    let sorted = table.sort_by("comments", "desc");
    table.answer(&sorted, Ok(page(three(), Some("t1"))));
    let next = table.more().unwrap();
    assert!(table.answer(&next, Err(FetchFailure::BadCursor)).is_some());
}

#[test]
fn a_failed_listing_says_why_and_tries_again() {
    let (mut table, first) = TableModel::new(&issues_view());
    assert_eq!(
        table.answer(
            &first,
            Err(FetchFailure::Other("The daemon did not answer".into()))
        ),
        None
    );
    assert_eq!(
        table.note(true).as_deref(),
        Some("Could not load the records: The daemon did not answer")
    );
    assert_eq!(TRY_AGAIN_LABEL, "Try again");
    assert_eq!(table.more(), None);
    let retry = table.retry();
    assert_eq!(retry.params, first.params, "the first page again");
    assert_eq!(table.note(true).as_deref(), Some(LOADING_TEXT));
    table.answer(&retry, Ok(page(three(), None)));
    assert_eq!(table.records().len(), 3);
    assert_eq!(table.note(true), None);
}

#[test]
fn a_failure_reads_on_one_line() {
    let (mut table, first) = TableModel::new(&issues_view());
    table.answer(
        &first,
        Err(FetchFailure::Other("bad\ngateway\u{202e} ".into())),
    );
    assert_eq!(
        table.note(true).as_deref(),
        Some("Could not load the records: bad gateway")
    );
}

#[test]
fn a_failed_next_page_stops_reading_until_a_change_reads_again() {
    let mut table = issues_table(three(), Some("t1"));
    let next = table.more().unwrap();
    table.answer(
        &next,
        Err(FetchFailure::Other("Not connected to the daemon".into())),
    );
    assert_eq!(table.records().len(), 3);
    assert_eq!(
        table.more(),
        None,
        "a failure is not asked again by scrolling"
    );
    assert!(!table.has_more());
    let refresh = table.changed(true, false).remove(0);
    table.answer(&refresh, Ok(page(three(), Some("t1"))));
    assert_eq!(table.note(true), None);
    assert!(table.more().is_some());
}

// ---- Children ------------------------------------------------------------------

#[test]
fn rows_expand_to_their_children() {
    let (mut table, first) = TableModel::new(&repos_view());
    table.answer(
        &first,
        Ok(page(
            vec![repo("github.com/octo/alpha"), repo("github.com/octo/beta")],
            None,
        )),
    );
    let kids = table.toggle(0).unwrap();
    assert_eq!(
        kids.target,
        FetchTarget::Children {
            parent: "github.com/octo/alpha".into()
        }
    );
    assert_eq!(
        (
            kids.resource.as_str(),
            kids.params.parent.as_deref(),
            kids.params.limit
        ),
        ("branch", Some("github.com/octo/alpha"), Some(200))
    );
    assert_eq!(kids.params.sort.as_deref(), Some("updated_at:desc"));
    assert_eq!(
        table.rows(),
        [
            RowRef::Record(0),
            RowRef::ChildNote { parent: 0 },
            RowRef::Record(1)
        ]
    );
    assert_eq!(table.child_note(0).as_deref(), Some("Loading…"));
    table.answer(
        &kids,
        Ok(page(vec![branch("main"), branch("dev")], Some("more"))),
    );
    assert_eq!(
        table.rows(),
        [
            RowRef::Record(0),
            RowRef::Child {
                parent: 0,
                index: 0
            },
            RowRef::Child {
                parent: 0,
                index: 1
            },
            RowRef::ChildNote { parent: 0 },
            RowRef::Record(1)
        ]
    );
    assert_eq!(
        table.child_note(0).as_deref(),
        Some("Showing the first 200.")
    );
    assert_eq!(table.child(0, 1).map(|b| b.title.as_str()), Some("dev"));
    assert!(table.expanded(0) && !table.expanded(1));
    assert_eq!(table.toggle(0), None);
    assert_eq!(table.rows(), [RowRef::Record(0), RowRef::Record(1)]);
    assert!(!table.expanded(0));
    assert_eq!(table.child(0, 0), None);
    assert_eq!(table.child_note(0), None);

    // Expanded again and answered empty: the note is "None.".
    let kids = table.toggle(0).unwrap();
    table.answer(&kids, Ok(page(Vec::new(), None)));
    assert_eq!(table.child_note(0).as_deref(), Some(CHILDREN_NONE_TEXT));
    assert_eq!(
        table.rows(),
        [
            RowRef::Record(0),
            RowRef::ChildNote { parent: 0 },
            RowRef::Record(1)
        ]
    );
    // changed(false, true) asks once per expanded row.
    let beta = table.toggle(1).unwrap();
    table.answer(&beta, Ok(page(vec![branch("trunk")], None)));
    let again = table.changed(false, true);
    assert_eq!(
        again.iter().map(|f| f.target.clone()).collect::<Vec<_>>(),
        [
            FetchTarget::Children {
                parent: "github.com/octo/alpha".into()
            },
            FetchTarget::Children {
                parent: "github.com/octo/beta".into()
            }
        ]
    );
    // After a refresh that no longer lists alpha, its children's late answer
    // changes nothing.
    let refresh = table.changed(true, false).remove(0);
    table.answer(&refresh, Ok(page(vec![repo("github.com/octo/beta")], None)));
    assert_eq!(table.records().len(), 1);
    assert_eq!(
        table.answer(&again[0], Ok(page(vec![branch("late")], None))),
        None
    );
    assert_eq!(
        table.rows(),
        [
            RowRef::Record(0),
            RowRef::Child {
                parent: 0,
                index: 0
            }
        ],
        "beta keeps its expansion and its children through the refresh"
    );
    table.answer(
        &again[1],
        Ok(page(vec![branch("trunk"), branch("next")], None)),
    );
    assert_eq!(table.child(0, 1).map(|b| b.title.as_str()), Some("next"));
    // Alpha listed again comes back collapsed.
    let refresh = table.changed(true, false).remove(0);
    table.answer(
        &refresh,
        Ok(page(
            vec![repo("github.com/octo/alpha"), repo("github.com/octo/beta")],
            None,
        )),
    );
    assert!(!table.expanded(0) && table.expanded(1));
}

#[test]
fn children_are_one_page_of_at_most_two_hundred() {
    let mut table = repos_table(&["github.com/octo/alpha"]);
    let kids = table.toggle(0).unwrap();
    let many = (0..250).map(|i| branch(&format!("b{i}"))).collect();
    table.answer(&kids, Ok(page(many, None)));
    let held = table
        .rows()
        .iter()
        .filter(|row| matches!(row, RowRef::Child { .. }))
        .count();
    assert_eq!(held, 200);
    assert_eq!(held, CHILDREN_LIMIT as usize);
    assert_eq!(table.child_note(0).as_deref(), Some(CHILDREN_CAP_TEXT));
    assert_eq!(table.child(0, 200), None);
}

#[test]
fn a_failed_child_read_says_why_and_a_failed_refresh_keeps_them() {
    let mut table = repos_table(&["github.com/octo/alpha", "github.com/octo/beta"]);
    let alpha = table.toggle(0).unwrap();
    table.answer(
        &alpha,
        Err(FetchFailure::Other("Not connected\nto the daemon".into())),
    );
    assert_eq!(
        table.child_note(0).as_deref(),
        Some("Could not load these: Not connected to the daemon")
    );
    assert_eq!(
        table.rows(),
        [
            RowRef::Record(0),
            RowRef::ChildNote { parent: 0 },
            RowRef::Record(1)
        ]
    );
    let beta = table.toggle(1).unwrap();
    table.answer(&beta, Ok(page(vec![branch("main")], None)));
    let again = table.changed(false, true);
    assert_eq!(again.len(), 2);
    table.answer(&again[1], Err(FetchFailure::BadCursor));
    assert_eq!(table.child(1, 0).map(|b| b.title.as_str()), Some("main"));
    assert_eq!(table.child_note(1), None);
}

#[test]
fn a_change_while_children_are_read_reads_them_once_more() {
    let mut table = repos_table(&["github.com/octo/alpha"]);
    let kids = table.toggle(0).unwrap();
    assert!(
        table.changed(false, true).is_empty(),
        "the first read is in flight"
    );
    let again = table
        .answer(&kids, Ok(page(vec![branch("main")], None)))
        .expect("the read the change asked for");
    assert_eq!(again, kids);
    assert_eq!(
        table.answer(&again, Ok(page(vec![branch("dev")], None))),
        None
    );
    assert_eq!(table.child(0, 0).map(|b| b.title.as_str()), Some("dev"));
}

#[test]
fn a_query_change_drops_the_children_and_their_late_answers() {
    let mut table = repos_table(&["github.com/octo/alpha"]);
    let kids = table.toggle(0).unwrap();
    let sorted = table.sort_by("stars", "desc");
    table.answer(&sorted, Ok(page(vec![repo("github.com/octo/alpha")], None)));
    assert_eq!(
        table.answer(&kids, Ok(page(vec![branch("main")], None))),
        None
    );
    assert!(!table.expanded(0));
    assert_eq!(table.rows(), [RowRef::Record(0)]);
}

#[test]
fn a_table_without_children_and_a_row_that_is_not_held_do_not_expand() {
    let mut table = issues_table(three(), None);
    assert_eq!(table.toggle(0), None);
    assert!(!table.expanded(0));
    let mut repos = repos_table(&["github.com/octo/alpha"]);
    assert_eq!(repos.toggle(5), None);
    assert!(!repos.expanded(5));
    assert_eq!(repos.child_note(5), None);
    assert_eq!(repos.child(5, 0), None);
}

#[test]
fn a_child_row_draws_its_own_columns_in_the_parents_slots() {
    let cells = child_cells(
        &branch_item("main", true, "abc1234"),
        &branch_columns(),
        &branch_fields(),
        3,
        now(),
    );
    assert_eq!(
        cells.iter().map(Cell::text).collect::<Vec<_>>(),
        ["main", "Protected: Yes", "Commit: abc1234"]
    );
    let two = child_cells(
        &branch_item("main", true, "abc1234"),
        &branch_columns(),
        &branch_fields(),
        2,
        now(),
    );
    assert_eq!(two[1].text(), "Protected: Yes · Commit: abc1234");
}

#[test]
fn a_child_row_fills_exactly_its_slots() {
    let child = branch_item("main", true, "abc1234");
    let in_slots = |slots| child_cells(&child, &branch_columns(), &branch_fields(), slots, now());
    assert!(in_slots(0).is_empty());
    assert_eq!(
        in_slots(1).iter().map(Cell::text).collect::<Vec<_>>(),
        ["main · Protected: Yes · Commit: abc1234"]
    );
    let five = in_slots(5);
    assert_eq!(five.len(), 5);
    assert_eq!(five[3], Cell::Empty);
    assert_eq!(five[4], Cell::Empty);
    assert_eq!(
        five[1],
        Cell::Labeled {
            label: "Protected".into(),
            value: Box::new(Cell::Text("Yes".into()))
        }
    );
    // A child column with no value takes its slot empty, and none in a joined
    // slot.
    let bare = item("b", "main", json!({ "commit": "abc1234" }));
    let cells = child_cells(&bare, &branch_columns(), &branch_fields(), 3, now());
    assert_eq!(cells[1], Cell::Empty);
    let cells = child_cells(&bare, &branch_columns(), &branch_fields(), 2, now());
    assert_eq!(cells[1].text(), "Commit: abc1234");
}

#[test]
fn a_child_rows_slot_is_built_alone_as_the_row_builds_it() {
    for child in [
        branch_item("main", true, "abc1234"),
        item("b", "main", json!({ "commit": "abc1234" })),
    ] {
        for slots in 0..5 {
            let row = child_cells(&child, &branch_columns(), &branch_fields(), slots, now());
            for (slot, whole) in row.iter().enumerate() {
                let alone = child_cell(
                    &child,
                    &branch_columns(),
                    &branch_fields(),
                    slots,
                    slot,
                    now(),
                );
                assert_eq!(&alone, whole, "slot {slot} of {slots}");
            }
            assert_eq!(
                child_cell(
                    &child,
                    &branch_columns(),
                    &branch_fields(),
                    slots,
                    slots,
                    now()
                ),
                Cell::Empty,
                "past the last slot"
            );
        }
    }
}

#[test]
fn the_tags_left_out_are_counted_as_the_shown_ones_are() {
    // Past the fiftieth chip: ten tags with something to show, and ten
    // blank or hidden ones, which are not counted.
    let mut tags: Vec<String> = (0..MAX_CHIPS + 10).map(|i| format!("t{i}")).collect();
    tags.extend((0..5).map(|_| "  ".to_owned()));
    tags.extend((0..5).map(|_| "\u{200b}\u{3164}".to_owned()));
    let Cell::Chips(chips) = c(&item("i", "T", json!({ "labels": tags })), "labels", now()) else {
        panic!("tags are chips");
    };
    assert_eq!(chips.last().map(String::as_str), Some("and 10 more"));
}

// ---- After a failure, and the bounds on what a person's clicks start ----------

/// An issues table holding pages of these sizes, read one after another,
/// each but the last with a next token (`t1`, `t2`, …), and the last too
/// when `more`.
fn table_of(sizes: &[usize], more: bool) -> TableModel {
    let (mut table, mut fetch) = TableModel::new(&issues_view());
    for (n, size) in sizes.iter().enumerate() {
        let last = n + 1 == sizes.len();
        let token = format!("t{}", n + 1);
        let next = (!last || more).then_some(token.as_str());
        let items = issues(&format!("p{n}-"), *size);
        assert_eq!(table.answer(&fetch, Ok(page(items, next))), None);
        if !last {
            fetch = table.more().expect("the next page");
        }
    }
    table
}

#[test]
fn a_retry_with_rows_held_refreshes_them_and_keeps_them_on_screen() {
    let mut table = table_of(&[100, 100, 100], true);
    let old = table.records().to_vec();
    let next = table.more().unwrap();
    assert_eq!(next.params.after.as_deref(), Some("t3"));
    table.answer(
        &next,
        Err(FetchFailure::Other("Not connected to the daemon".into())),
    );
    assert!(table.failed());
    assert_eq!(
        table.note(true).as_deref(),
        Some("Could not load the records: Not connected to the daemon")
    );
    assert!(!table.has_more());

    let retry = table.retry();
    assert_eq!(retry.params.after, None, "the first page again");
    assert_eq!(retry.params.sort, next.params.sort);
    assert_eq!(
        retry.generation, next.generation,
        "the same query, not a new one"
    );
    assert!(!table.failed());
    assert_eq!(table.note(true), None);
    assert_eq!(table.more(), None, "one read at a time");
    assert_eq!(
        table.records(),
        old.as_slice(),
        "the rows stay while it reads"
    );
    let follow = table
        .answer(&retry, Ok(page(issues("n0-", 100), Some("r1"))))
        .unwrap();
    assert_eq!(table.records(), old.as_slice());
    let last = table
        .answer(&follow, Ok(page(issues("n1-", 100), Some("r2"))))
        .unwrap();
    assert_eq!(table.records(), old.as_slice());
    assert_eq!(
        table.answer(&last, Ok(page(issues("n2-", 100), Some("r3")))),
        None
    );
    assert_eq!(table.records().len(), 300);
    assert_eq!(table.records()[0].id, "n0-0");
    assert!(table.has_more());
    assert_eq!(
        table.more().unwrap().params.after.as_deref(),
        Some("r3"),
        "and the listing reads on"
    );
}

#[test]
fn a_retry_with_no_rows_held_starts_over() {
    let (mut table, first) = TableModel::new(&issues_view());
    table.answer(&first, Err(FetchFailure::Other("Not connected".into())));
    assert!(table.failed());
    let retry = table.retry();
    assert_ne!(retry.generation, first.generation);
    assert_eq!(retry.params, first.params);
    assert!(!table.failed());
    assert_eq!(table.note(true).as_deref(), Some(LOADING_TEXT));
}

#[test]
fn a_change_during_a_read_that_fails_is_read_once_more_after_the_next() {
    let mut table = issues_table(three(), Some("t1"));
    let next = table.more().unwrap();
    assert!(table.changed(true, false).is_empty());
    table.answer(
        &next,
        Err(FetchFailure::Other("Not connected to the daemon".into())),
    );
    let retry = table.retry();
    let again = table
        .answer(&retry, Ok(page(three(), Some("t1"))))
        .expect("the change is not forgotten");
    assert_eq!(again.params.after, None);
    assert_eq!(table.answer(&again, Ok(page(two(), None))), None);
    assert_eq!(ids(table.records()), ["b", "a"]);
}

#[test]
fn at_most_twenty_rows_are_expanded_at_once() {
    assert_eq!(MAX_EXPANDED, 20);
    let names: Vec<String> = (0..25).map(|i| format!("github.com/octo/r{i}")).collect();
    let refs: Vec<&str> = names.iter().map(String::as_str).collect();
    let mut table = repos_table(&refs);
    let asked: Vec<Fetch> = (0..MAX_EXPANDED)
        .map(|row| table.toggle(row).unwrap())
        .collect();
    assert!((0..20).all(|row| table.expanded(row)));

    let one_more = table.toggle(20).unwrap();
    assert!(
        !table.expanded(0),
        "the one expanded longest ago is collapsed"
    );
    assert!((1..=20).all(|row| table.expanded(row)));
    assert_eq!(table.child_note(0), None);
    assert_eq!(
        table.answer(&asked[0], Ok(page(vec![branch("main")], None))),
        None,
        "its late answer is dropped"
    );
    assert_eq!(table.child(0, 0), None);
    for fetch in asked.iter().skip(1).chain([&one_more]) {
        table.answer(fetch, Ok(page(vec![branch("main")], None)));
    }
    assert_eq!(
        table.changed(false, true).len(),
        20,
        "a change asks for twenty"
    );

    // Collapsing one makes room for another.
    assert_eq!(table.toggle(5), None);
    table.toggle(21).unwrap();
    assert!(table.expanded(1) && table.expanded(21) && !table.expanded(5));
    // Expanded again, a row is the newest.
    assert_eq!(table.toggle(1), None);
    table.toggle(1).unwrap();
    table.toggle(22).unwrap();
    assert!(table.expanded(1) && !table.expanded(2));
    assert_eq!((0..25).filter(|row| table.expanded(*row)).count(), 20);
}

#[test]
fn a_refresh_reads_no_more_pages_than_it_needs_and_one() {
    let mut table = table_of_250();
    let mut fetch = table.changed(true, false).remove(0);
    let mut pages = 0;
    // A daemon that answers one new record a page, with a new token.
    loop {
        pages += 1;
        assert!(pages < 100, "the refresh does not end");
        let token = format!("r{pages}");
        let answer = page(issues(&format!("one{pages}-"), 1), Some(token.as_str()));
        match table.answer(&fetch, Ok(answer)) {
            Some(follow) => fetch = follow,
            None => break,
        }
    }
    assert_eq!(pages, 250_usize.div_ceil(PAGE_SIZE as usize) + 1);
    assert_eq!(table.records().len(), 4, "it ends with what it has");
    assert_eq!(table.more().unwrap().params.after.as_deref(), Some("r4"));
}

#[test]
fn a_bad_cursor_on_the_first_page_reads_it_once_more() {
    let (mut table, first) = TableModel::new(&issues_view());
    let again = table
        .answer(&first, Err(FetchFailure::BadCursor))
        .expect("the first page again");
    assert_eq!(again.params, first.params);
    assert_eq!(table.note(true).as_deref(), Some(LOADING_TEXT));
    assert_eq!(table.answer(&again, Ok(page(three(), None))), None);
    assert_eq!(table.records().len(), 3);
    assert_eq!(table.note(true), None);
}

#[test]
fn a_bad_cursor_on_a_refresh_page_starts_the_refresh_over_once() {
    let mut table = table_of_250();
    let old = table.records().to_vec();
    let refresh = table.changed(true, false).remove(0);
    let follow = table
        .answer(&refresh, Ok(page(issues("n-", 100), Some("r1"))))
        .unwrap();
    let over = table
        .answer(&follow, Err(FetchFailure::BadCursor))
        .expect("the refresh from its first page");
    assert_eq!(over.params.after, None);
    assert_eq!(table.records(), old.as_slice());
    let follow = table
        .answer(&over, Ok(page(issues("n-", 100), Some("r1"))))
        .unwrap();
    assert_eq!(
        table.answer(&follow, Err(FetchFailure::BadCursor)),
        None,
        "once a query"
    );
    assert_eq!(
        table.records(),
        old.as_slice(),
        "a failed refresh keeps the rows"
    );
    assert!(table.failed());
}

#[test]
fn a_refresh_that_reaches_the_cap_says_so() {
    let mut table = table_of(&[100; 19], true);
    assert!(!table.at_cap());
    let refresh = table.changed(true, false).remove(0);
    assert_eq!(
        table.answer(&refresh, Ok(page(issues("n-", 2_500), None))),
        None
    );
    assert_eq!(table.records().len(), MAX_ROWS);
    assert!(table.at_cap(), "records were left out");
    assert_eq!(table.note(true).as_deref(), Some(CAP_TEXT));
    assert_eq!(table.more(), None);
}

#[test]
fn a_query_change_during_a_refresh_drops_it() {
    let mut table = table_of_250();
    let refresh = table.changed(true, false).remove(0);
    assert!(table.changed(true, false).is_empty());
    let sorted = table.sort_by("comments", "desc");
    assert!(table.records().is_empty());
    assert_eq!(
        table.answer(&refresh, Ok(page(issues("late-", 100), None))),
        None
    );
    assert!(table.records().is_empty());
    assert_eq!(
        table.answer(&sorted, Ok(page(two(), None))),
        None,
        "a change before the sort asks nothing more"
    );
    assert_eq!(ids(table.records()), ["b", "a"]);
}

#[test]
fn a_children_bad_cursor_with_none_held_says_why() {
    let mut table = repos_table(&["github.com/octo/alpha"]);
    let kids = table.toggle(0).unwrap();
    assert_eq!(table.answer(&kids, Err(FetchFailure::BadCursor)), None);
    assert_eq!(
        table.child_note(0).as_deref(),
        Some("Could not load these: The daemon could not continue the listing")
    );
}

#[test]
fn one_change_of_both_resources_asks_for_the_rows_and_each_expanded_row() {
    let mut table = repos_table(&["github.com/octo/alpha", "github.com/octo/beta"]);
    let kids = table.toggle(1).unwrap();
    table.answer(&kids, Ok(page(vec![branch("main")], None)));
    let fetches = table.changed(true, true);
    assert_eq!(
        fetches.iter().map(|f| f.target.clone()).collect::<Vec<_>>(),
        [
            FetchTarget::Rows,
            FetchTarget::Children {
                parent: "github.com/octo/beta".into()
            }
        ]
    );
    assert_eq!(fetches[0].params.after, None);
    table.answer(&fetches[1], Ok(page(vec![branch("dev")], None)));
    let both = vec![repo("github.com/octo/alpha"), repo("github.com/octo/beta")];
    assert_eq!(table.answer(&fetches[0], Ok(page(both, None))), None);
    assert!(table.expanded(1));
    assert_eq!(table.child(1, 0).map(|b| b.title.as_str()), Some("dev"));
}

#[test]
fn collapsing_and_expanding_again_in_one_round_trip_is_late_at_worst() {
    let mut table = repos_table(&["github.com/octo/alpha", "github.com/octo/beta"]);
    let first = table.toggle(0).unwrap();
    assert_eq!(table.toggle(0), None);
    let second = table.toggle(0).unwrap();
    assert_eq!(second, first, "the two reads cannot be told apart");
    let beta = table.toggle(1).unwrap();
    // The first read's answer is taken for the second: alpha's, never beta's.
    table.answer(&first, Ok(page(vec![branch("main")], None)));
    assert_eq!(table.child(0, 0).map(|b| b.title.as_str()), Some("main"));
    assert_eq!(table.child_note(1).as_deref(), Some(LOADING_TEXT));
    assert_eq!(
        table.answer(&second, Ok(page(vec![branch("dev")], None))),
        None,
        "the second answer comes late"
    );
    assert_eq!(table.child(0, 0).map(|b| b.title.as_str()), Some("main"));
    table.answer(&beta, Ok(page(vec![branch("trunk")], None)));
    assert_eq!(table.child(1, 0).map(|b| b.title.as_str()), Some("trunk"));
}
