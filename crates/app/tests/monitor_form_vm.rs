//! What a monitor's form asks, checks and sends, without a window: spans as
//! the guide writes them, the draft a table's filter or a person's monitor
//! becomes (its target and filter kept exactly), the fields of each kind, and
//! the monitor the boxes' values make, or every problem in the fields' order.

mod common;

use common::tools::github_status;
use serde_json::{json, Map, Value};
use smithagents_app::form_vm::{empty_entry, form_values, Entry};
use smithagents_app::monitor_form_vm::{
    draft_from_filter, draft_from_monitor, fields_for, new_monitor, saved_text, span_secs,
    span_text, start_entries, MonitorDraft, LEVEL_PROBLEM, NO_CONDITION_TEXT, SPAN_PROBLEM,
    THRESHOLD_PROBLEM, WHOLE_NUMBER_PROBLEM,
};
use smithagents_core::monitor::{AlertLevel, Compare, Monitor, MonitorKind, MonitorTarget};
use smithagents_core::plugin::{FieldInfo, ViewInfo};

/// The GitHub plugin's `issues` view: it offers `status`, `author`, `labels`
/// and `repository`.
fn issues_view() -> ViewInfo {
    github_status().views[0].clone()
}

/// The GitHub plugin's `pulls` view.
fn view() -> ViewInfo {
    github_status().views[1].clone()
}

/// The fields of the GitHub plugin's `issue` resource.
fn fields() -> Vec<FieldInfo> {
    github_status().resources[2].fields.clone()
}

fn filter(value: Value) -> Map<String, Value> {
    match value {
        Value::Object(map) => map,
        other => panic!("a filter is an object: {other}"),
    }
}

/// A draft of saving the pulls view with no condition.
fn draft() -> MonitorDraft {
    draft_from_filter(
        "github",
        "GitHub",
        &view(),
        "Pull requests",
        &fields(),
        &Map::new(),
    )
}

/// What `form_values` makes of an `each` form: a name, a level (`""` for none)
/// and the two waits.
fn values(name: &str, level: &str, hold: &str, renotify: &str) -> Value {
    values_with(name, (!level.is_empty()).then_some(level), hold, renotify)
}

fn values_with(name: &str, level: Option<&str>, hold: &str, renotify: &str) -> Value {
    let mut sent = json!({"label": name, "hold": hold, "renotify": renotify});
    // A box with nothing in it is left out, as `form_values` leaves it.
    if let Some(level) = level {
        sent["level"] = json!(level);
    }
    left_out_when_empty(sent)
}

/// What `form_values` makes of a `count` form.
fn count_values(name: &str, warn_at: &str, alert_at: &str, compare: &str) -> Value {
    left_out_when_empty(json!({
        "label": name, "warn_at": warn_at, "alert_at": alert_at, "compare": compare,
    }))
}

fn left_out_when_empty(value: Value) -> Value {
    let kept: Map<String, Value> = filter(value)
        .into_iter()
        .filter(|(_, v)| v.as_str() != Some(""))
        .collect();
    Value::Object(kept)
}

fn monitor(target: MonitorTarget, filter: Value) -> Monitor {
    let mut m = common::monitors::monitor("m1");
    m.target = target;
    m.filter = filter;
    m.hold_secs = Some(600);
    m.renotify_secs = Some(86_400);
    m
}

fn shape_monitor() -> Monitor {
    monitor(
        MonitorTarget::Shape {
            shape: "ticket".into(),
        },
        json!({"status": ["doing"]}),
    )
}

fn resource_monitor() -> Monitor {
    monitor(
        MonitorTarget::Resource {
            plugin_id: "github".into(),
            resource: "pull_request".into(),
        },
        json!({}),
    )
}

#[test]
fn spans_are_the_guides_form_and_read_back_in_the_largest_unit() {
    assert_eq!(span_secs("10m"), Some(600));
    assert_eq!(span_secs("2h"), Some(7_200));
    assert_eq!(span_secs("1d"), Some(86_400));
    assert_eq!(span_secs("1w"), Some(604_800));
    assert_eq!(span_secs("9999w"), Some(9_999 * 604_800));
    for bad in [
        "", "0m", "10", "m", "10x", "-5m", "1.5h", "10000m", " 10m", "10 m", "１０m",
    ] {
        assert_eq!(span_secs(bad), None, "{bad:?}");
    }
    assert_eq!(span_text(5_400), "90m");
    assert_eq!(span_text(86_400), "1d");
    assert_eq!(span_text(172_800), "2d");
    assert_eq!(span_text(604_800), "1w");
    assert_eq!(span_text(7_200), "2h");
    // What no unit divides is shown in seconds, which a span never takes.
    assert_eq!(span_text(90), "90s");
    assert_eq!(span_secs("90s"), None);
}

#[test]
fn a_tables_filter_becomes_a_draft_that_keeps_the_filter_exactly() {
    // `status` is offered by the view; `comments` is not, and is still named.
    let draft = draft_from_filter(
        "github",
        "GitHub",
        &issues_view(),
        "Issues",
        &fields(),
        &filter(json!({"status": ["open"], "comments": 3})),
    );
    assert_eq!(draft.filter, json!({"status": ["open"], "comments": 3}));
    assert_eq!(
        draft.target,
        MonitorTarget::Resource {
            plugin_id: "github".into(),
            resource: "issue".into()
        }
    );
    assert_eq!(
        draft.context,
        vec![
            "On Issues, in GitHub.".to_string(),
            "Matching: Status: Open; Comments: 3".to_string()
        ]
    );
    assert_eq!(draft.edit_of, None);
    // The boxes start as an `each` monitor at `warn`, named for what it watches.
    assert_eq!(draft.entries.kind, MonitorKind::Each);
    assert_eq!(draft.entries.level, Some(AlertLevel::Warn));
    assert_eq!(draft.entries.label, "Issues (Status: Open; Comments: 3)");
}

#[test]
fn an_empty_filter_says_no_condition_and_is_allowed() {
    let draft = draft_from_filter(
        "github",
        "GitHub",
        &view(),
        "Pull requests",
        &fields(),
        &Map::new(),
    );
    assert_eq!(draft.context[1], NO_CONDITION_TEXT);
    assert_eq!(draft.entries.label, "Pull requests");
    let sent = new_monitor(
        &draft,
        MonitorKind::Each,
        &values("Reviews", "warn", "", ""),
    )
    .unwrap_or_else(|p| panic!("{p:?}"));
    assert_eq!(sent.filter, json!({}));
}

#[test]
fn an_each_monitor_sends_a_level_and_no_thresholds_and_a_count_the_reverse() {
    let each = new_monitor(&draft(), MonitorKind::Each, &values("A", "alert", "", ""))
        .unwrap_or_else(|p| panic!("{p:?}"));
    assert_eq!(
        (each.level, each.warn_at, each.alert_at, each.compare),
        (Some(AlertLevel::Alert), None, None, None)
    );
    let count = new_monitor(
        &draft(),
        MonitorKind::Count,
        &count_values("A", "5", "10", "at_least"),
    )
    .unwrap_or_else(|p| panic!("{p:?}"));
    assert_eq!(
        (count.level, count.warn_at, count.alert_at, count.compare),
        (None, Some(5), Some(10), Some(Compare::AtLeast))
    );
    // One threshold is enough, and the other comparison is sent as chosen.
    let one = new_monitor(
        &draft(),
        MonitorKind::Count,
        &count_values("A", "", "3", "at_most"),
    )
    .unwrap_or_else(|p| panic!("{p:?}"));
    assert_eq!(
        (one.warn_at, one.alert_at, one.compare),
        (None, Some(3), Some(Compare::AtMost))
    );
}

#[test]
fn the_target_the_filter_the_name_and_the_message_go_as_they_are() {
    let draft = draft_from_filter(
        "github",
        "GitHub",
        &issues_view(),
        "Issues",
        &fields(),
        &filter(json!({"status": ["open"]})),
    );
    let mut sent = values("Open issues", "warn", "", "");
    sent["message"] = json!("{title} is open");
    let monitor = new_monitor(&draft, MonitorKind::Each, &sent).unwrap_or_else(|p| panic!("{p:?}"));
    assert_eq!(monitor.label, "Open issues");
    assert_eq!(monitor.target, draft.target);
    assert_eq!(monitor.filter, draft.filter);
    assert_eq!(monitor.message.as_deref(), Some("{title} is open"));
    // An empty message is none.
    let none = new_monitor(&draft, MonitorKind::Each, &values("A", "warn", "", ""))
        .unwrap_or_else(|p| panic!("{p:?}"));
    assert_eq!(none.message, None);
}

#[test]
fn the_waits_go_as_seconds_and_an_empty_box_is_none() {
    let sent = new_monitor(&draft(), MonitorKind::Each, &values("A", "warn", "10m", ""))
        .unwrap_or_else(|p| panic!("{p:?}"));
    assert_eq!((sent.hold_secs, sent.renotify_secs), (Some(600), None));
    let both = new_monitor(
        &draft(),
        MonitorKind::Each,
        &values("A", "warn", "2h", "1d"),
    )
    .unwrap_or_else(|p| panic!("{p:?}"));
    assert_eq!(
        (both.hold_secs, both.renotify_secs),
        (Some(7_200), Some(86_400))
    );
}

#[test]
fn every_problem_is_returned_in_the_fields_order_and_none_repeats_what_was_typed() {
    // An each monitor with no level, a bad hold and a bad "Tell me again after":
    // three problems, each under its own field.
    let problems = new_monitor(
        &draft(),
        MonitorKind::Each,
        &values_with("A", None, "soon", "later"),
    )
    .unwrap_err();
    let texts: Vec<_> = problems.iter().map(|p| p.text.as_str()).collect();
    assert_eq!(texts, [LEVEL_PROBLEM, SPAN_PROBLEM, SPAN_PROBLEM]);
    let keys: Vec<_> = problems.iter().map(|p| p.key.as_str()).collect();
    assert_eq!(keys, ["level", "hold", "renotify"]);
    assert!(problems
        .iter()
        .all(|p| !p.text.contains("soon") && !p.text.contains("later")));
    // A threshold that is not a whole number says so, and not the other sentence.
    let count = new_monitor(
        &draft(),
        MonitorKind::Count,
        &count_values("A", "five", "", "at_least"),
    )
    .unwrap_err();
    assert_eq!(
        count.iter().map(|p| p.text.as_str()).collect::<Vec<_>>(),
        [WHOLE_NUMBER_PROBLEM]
    );
    for not_whole in ["2.5", "-1", "99999999999", "5 6"] {
        let refused = new_monitor(
            &draft(),
            MonitorKind::Count,
            &count_values("A", "", not_whole, "at_least"),
        )
        .unwrap_err();
        assert_eq!(refused[0].text, WHOLE_NUMBER_PROBLEM, "{not_whole:?}");
    }
    // A blank name is `form_values`' own sentence, from one place; only Name is
    // required, so a missing Level is `LEVEL_PROBLEM`, which `new_monitor` gives.
    let each = fields_for(MonitorKind::Each);
    let entries: Vec<Entry> = each.iter().map(|f| empty_entry(&f.kind)).collect();
    let blank = form_values(&each, &entries).unwrap_err();
    assert_eq!(blank[0].text, "Name is required.");
    assert_eq!(blank.len(), 1);
    assert_eq!(each.iter().filter(|f| f.required).count(), 1);
}

#[test]
fn a_count_with_neither_threshold_is_refused_with_the_sentence() {
    let problems = new_monitor(
        &draft(),
        MonitorKind::Count,
        &count_values("A", "", "", "at_least"),
    )
    .unwrap_err();
    assert!(problems.iter().any(|p| p.text == THRESHOLD_PROBLEM));
    assert_eq!(problems.len(), 1);
}

#[test]
fn the_fields_of_each_kind_are_the_forms_boxes_in_order() {
    let labels = |kind| {
        fields_for(kind)
            .into_iter()
            .map(|f| f.label)
            .collect::<Vec<_>>()
    };
    assert_eq!(
        labels(MonitorKind::Each),
        [
            "Name",
            "Level",
            "Wait before alerting",
            "Tell me again after",
            "Message"
        ]
    );
    assert_eq!(
        labels(MonitorKind::Count),
        [
            "Name",
            "Warn at",
            "Alert at",
            "Alert when the number is",
            "Wait before alerting",
            "Tell me again after",
            "Message"
        ]
    );
}

#[test]
fn a_form_filled_through_form_values_makes_a_monitor() {
    // The whole path: the fields' entries, `form_values`, `new_monitor`.
    use smithagents_app::form_vm::FieldKind;
    let fields = fields_for(MonitorKind::Count);
    let entries: Vec<Entry> = fields
        .iter()
        .map(|f| match (f.key.as_str(), &f.kind) {
            ("label", _) => Entry::Text("Many open".into()),
            ("warn_at", _) => Entry::Text("5".into()),
            ("compare", FieldKind::Choice(_)) => Entry::Choice(Some("at_most".into())),
            ("renotify", _) => Entry::Text("1d".into()),
            (_, kind) => empty_entry(kind),
        })
        .collect();
    let values = form_values(&fields, &entries).unwrap_or_else(|p| panic!("{p:?}"));
    let sent =
        new_monitor(&draft(), MonitorKind::Count, &values).unwrap_or_else(|p| panic!("{p:?}"));
    assert_eq!(sent.label, "Many open");
    assert_eq!(
        (
            sent.warn_at,
            sent.alert_at,
            sent.compare,
            sent.renotify_secs
        ),
        (Some(5), None, Some(Compare::AtMost), Some(86_400))
    );
}

#[test]
fn an_edit_keeps_the_target_and_the_filter_and_starts_the_boxes_from_the_monitor() {
    // A shape monitor with hold 600 s and renotify 86 400 s.
    let draft = draft_from_monitor(&shape_monitor(), Some("GitHub"), None, &[]);
    assert_eq!(
        draft.target,
        MonitorTarget::Shape {
            shape: "ticket".into()
        }
    );
    assert_eq!(draft.filter, json!({"status": ["doing"]}));
    assert_eq!(
        (draft.entries.hold.as_str(), draft.entries.renotify.as_str()),
        ("10m", "1d")
    );
    assert_eq!(draft.edit_of.as_deref(), Some("m1"));
    assert_eq!(draft.context[0], "On shape ticket.");
    assert_eq!(draft.context[1], "Matching: status: doing");
    // A resource monitor names its resource by the label the caller gives, else
    // by the key as shown text.
    let by_label = draft_from_monitor(
        &resource_monitor(),
        Some("GitHub"),
        Some("Pull requests"),
        &[],
    );
    assert_eq!(by_label.context[0], "On Pull requests, in GitHub.");
    assert_eq!(by_label.context[1], NO_CONDITION_TEXT);
    assert_eq!(
        draft_from_monitor(&resource_monitor(), None, None, &[]).context[0],
        "On pull_request, in github."
    );
}

#[test]
fn an_edit_reads_its_conditions_through_the_models_fields_as_the_create_sheet_does() {
    let sent = json!({"status": ["open"]});
    let mut edited = resource_monitor();
    edited.filter = sent.clone();
    let created_from = |fields: &[FieldInfo]| {
        draft_from_filter(
            "github",
            "GitHub",
            &issues_view(),
            "Issues",
            fields,
            &filter(sent.clone()),
        )
    };
    // The same words the create sheet writes: the field's label and the
    // value's label, not the keys as sent.
    let fields = fields();
    let edit = draft_from_monitor(&edited, Some("GitHub"), Some("Issues"), &fields);
    assert_eq!(edit.context[1], created_from(&fields).context[1]);
    assert_eq!(edit.context[1], "Matching: Status: Open");
    // A model whose field label differs from the plugin's key (as an
    // override would make it): the edit reads the model's label.
    let mut renamed = fields.clone();
    for field in renamed.iter_mut().filter(|field| field.key == "status") {
        field.label = "Stage".into();
    }
    let edit = draft_from_monitor(&edited, Some("GitHub"), Some("Issues"), &renamed);
    assert_eq!(edit.context[1], created_from(&renamed).context[1]);
    assert!(
        edit.context[1].starts_with("Matching: Stage:"),
        "{:?}",
        edit.context
    );
    // A field the model no longer has: the key as it is sent.
    let edit = draft_from_monitor(&edited, Some("GitHub"), Some("Issues"), &[]);
    assert_eq!(edit.context[1], "Matching: status: open");
}

#[test]
fn an_edit_starts_every_box_from_the_monitor_and_sends_what_it_started_with() {
    let mut count = resource_monitor();
    count.label = "Many open".into();
    count.kind = MonitorKind::Count;
    count.level = None;
    count.warn_at = Some(5);
    count.alert_at = Some(10);
    count.compare = Compare::AtMost;
    count.message = Some("{count} open".into());
    let draft = draft_from_monitor(&count, None, None, &[]);
    let entries = &draft.entries;
    assert_eq!(
        (entries.label.as_str(), entries.kind, entries.compare),
        ("Many open", MonitorKind::Count, Compare::AtMost)
    );
    assert_eq!(
        (entries.warn_at.as_str(), entries.alert_at.as_str()),
        ("5", "10")
    );
    assert_eq!(entries.message, "{count} open");
    // Sent back unchanged, it is the same monitor.
    let sent = new_monitor(
        &draft,
        MonitorKind::Count,
        &json!({
            "label": entries.label, "warn_at": entries.warn_at, "alert_at": entries.alert_at,
            "compare": "at_most", "hold": entries.hold, "renotify": entries.renotify,
            "message": entries.message,
        }),
    )
    .unwrap_or_else(|p| panic!("{p:?}"));
    assert_eq!(sent.target, count.target);
    assert_eq!(
        (sent.hold_secs, sent.renotify_secs),
        (Some(600), Some(86_400))
    );
    assert_eq!(sent.message, count.message);
}

#[test]
fn a_hidden_character_in_the_name_is_the_daemons_to_refuse_and_the_app_cleans_the_chips() {
    let mut f = Map::new();
    f.insert("status".into(), json!(["open\u{202e}\nx"]));
    let draft = draft_from_filter(
        "github",
        "Git\u{200b}Hub",
        &view(),
        "Pull\nrequests",
        &fields(),
        &f,
    );
    assert!(draft
        .context
        .iter()
        .all(|line| !line.contains(['\n', '\u{202e}', '\u{200b}'])));
    assert!(!draft.entries.label.contains(['\n', '\u{202e}', '\u{200b}']));
    // A key of a monitor's filter the plugin or the daemon named is cleaned too.
    let mut hostile = resource_monitor();
    hostile.filter = json!({"sta\u{202e}tus\n": ["open"]});
    let edit = draft_from_monitor(
        &hostile,
        Some("Git\u{200b}Hub"),
        Some("Pull\nrequests"),
        &[],
    );
    assert!(edit
        .context
        .iter()
        .all(|line| !line.contains(['\n', '\u{202e}', '\u{200b}'])));
}

#[test]
fn the_boxes_start_from_the_drafts_entries_in_the_fields_order() {
    let mut count = resource_monitor();
    count.kind = MonitorKind::Count;
    count.warn_at = Some(5);
    count.compare = Compare::AtMost;
    count.message = Some("{count} open".into());
    let edit = draft_from_monitor(&count, None, None, &[]);
    assert_eq!(
        start_entries(MonitorKind::Count, &edit.entries),
        [
            Entry::Text("Monitor m1".into()),
            Entry::Text("5".into()),
            Entry::Text(String::new()),
            Entry::Choice(Some("at_most".into())),
            Entry::Text("10m".into()),
            Entry::Text("1d".into()),
            Entry::Text("{count} open".into()),
        ]
    );
    // A table's filter starts an each monitor at warn.
    assert_eq!(
        start_entries(MonitorKind::Each, &draft().entries),
        [
            Entry::Text("Pull requests".into()),
            Entry::Choice(Some("warn".into())),
            Entry::Text(String::new()),
            Entry::Text(String::new()),
            Entry::Text(String::new()),
        ]
    );
    assert_eq!(saved_text("Re\nviews"), "Saved the monitor Re views.");
}

#[test]
fn a_condition_its_fields_editor_refuses_is_shown_as_it_is_sent() {
    // `status` is an enum: its editor takes a list of values. `true` is a
    // condition `condition_of` reads, yet the chip says it cannot read it
    // there, so the sheet names it as sent, as it does one no chip can read.
    let draft = draft_from_filter(
        "github",
        "GitHub",
        &issues_view(),
        "Issues",
        &fields(),
        &filter(json!({"status": true})),
    );
    assert_eq!(draft.filter, json!({"status": true}));
    assert_eq!(draft.context[1], "Matching: Status: true");
}
