//! What a monitor's form asks, checks and sends. Pure: no window.
//!
//! A [`MonitorDraft`] is what a monitor is made from: the filter a table is
//! saved from ([`draft_from_filter`]) or the person's monitor an edit starts
//! from ([`draft_from_monitor`]). [`fields_for`] gives the form's boxes for a
//! kind of monitor, [`form_values`](crate::form_vm::form_values) checks what
//! the boxes hold, and [`new_monitor`] turns those values into what the daemon
//! takes, or returns every problem, in the fields' order, and then nothing is
//! sent. The target and the filter go as the draft has them, untouched.
//!
//! The waits are typed as the guide writes them (`10m`, `2h`, `1d`, `1w`) and
//! sent as seconds ([`span_secs`]); a monitor read back shows its wait in the
//! largest unit that divides it ([`span_text`]). Every box is text: a
//! threshold is a whole number and `FieldKind::Number` takes decimals, so the
//! thresholds are checked here. The daemon judges every other rule (a
//! threshold order, a message's braces, how many monitors there may be) and
//! its sentence is shown as it gave it.
//!
//! What a person typed is a value, never a sentence: a problem names its
//! field and never repeats it. Nothing here logs.

use serde_json::{Map, Value};
use smithagents_core::monitor::{
    AlertLevel, Compare, Monitor, MonitorKind, MonitorTarget, NewMonitor,
};
use smithagents_core::plugin::{FieldInfo, ViewInfo};

use crate::filters_vm::{chip_text, chips, condition_read};
use crate::form_vm::{Choice, Entry, FieldKind, FormField, Problem};
use crate::tools_vm::{shown_text, MAX_SHOWN_LABEL_CHARS};

/// The sheet's title when a table's filter is saved.
pub const SAVE_AS_MONITOR_TITLE: &str = "Save this filter as a monitor";
/// The sheet's title for an edit.
pub const EDIT_TITLE: &str = "Edit monitor";
/// The sheet's button when a table's filter is saved.
pub const SAVE_BUTTON_LABEL: &str = "Save monitor";
/// The sheet's button for an edit.
pub const SAVE_CHANGES_LABEL: &str = "Save changes";
pub const CANCEL_LABEL: &str = "Cancel";
/// The sheet's second line when the filter holds no condition.
pub const NO_CONDITION_TEXT: &str = "No condition: every record matches.";
/// Under the waits.
pub const WAIT_HELP: &str = "Such as 10m, 2h, 1d or 1w. Leave empty for none.";
/// Under the message.
pub const MESSAGE_HELP: &str = "Use {title}, {updated_at} or a field's key in braces; for a number, {count}. Leave empty for the record's title.";
/// A wait that is not a span.
pub const SPAN_PROBLEM: &str =
    "Type a number of minutes, hours, days or weeks, such as 10m, 2h, 1d or 1w.";
/// A threshold that is not a whole number.
pub const WHOLE_NUMBER_PROBLEM: &str = "Type a whole number, such as 5.";
/// A `count` monitor with neither threshold.
pub const THRESHOLD_PROBLEM: &str = "Give at least one of Warn at and Alert at.";
/// An `each` monitor with no level.
pub const LEVEL_PROBLEM: &str = "Give a Level.";
/// What a save says when the daemon never answered: it may have saved it.
pub const CREATE_SILENT_TEXT: &str =
    "The daemon did not answer in time. Look in Alerts to see whether the monitor was saved.";

/// The label of the choice of what a monitor alerts on.
pub const ALERT_ON_LABEL: &str = "Alert on";
/// The choice of an `each` monitor.
pub const EACH_RECORD_LABEL: &str = "Each record";
/// The choice of a `count` monitor.
pub const NUMBER_OF_RECORDS_LABEL: &str = "The number of records";

/// What `Alert on` says for `kind`.
pub fn kind_label(kind: MonitorKind) -> &'static str {
    match kind {
        MonitorKind::Each => EACH_RECORD_LABEL,
        MonitorKind::Count => NUMBER_OF_RECORDS_LABEL,
    }
}

/// What the status bar says of a monitor that was saved (`label` as the
/// daemon gave it, cleaned and cut).
pub fn saved_text(label: &str) -> String {
    format!(
        "Saved the monitor {}.",
        shown_text(label, MAX_SHOWN_LABEL_CHARS)
    )
}

/// The key of the Name box.
pub const KEY_NAME: &str = "label";
/// The key of the Level choice (an `each` monitor).
pub const KEY_LEVEL: &str = "level";
/// The key of the Warn at box (a `count` monitor).
pub const KEY_WARN_AT: &str = "warn_at";
/// The key of the Alert at box (a `count` monitor).
pub const KEY_ALERT_AT: &str = "alert_at";
/// The key of the comparison choice (a `count` monitor).
pub const KEY_COMPARE: &str = "compare";
/// The key of the Wait before alerting box.
pub const KEY_HOLD: &str = "hold";
/// The key of the Tell me again after box.
pub const KEY_RENOTIFY: &str = "renotify";
/// The key of the Message box.
pub const KEY_MESSAGE: &str = "message";

/// The most of a unit a span may say: `9999m`, not `10000m`.
const MAX_SPAN_COUNT: u64 = 9999;
/// A span's units in seconds, largest first.
const UNITS: [(u64, char); 4] = [(604_800, 'w'), (86_400, 'd'), (3_600, 'h'), (60, 'm')];

/// What a monitor is made from: where a table's filter is saved from, or the
/// monitor an edit starts from.
#[derive(Debug, Clone, PartialEq)]
pub struct MonitorDraft {
    pub target: MonitorTarget,
    /// An object; `{}` is no condition.
    pub filter: Value,
    /// The sheet's two lines, as shown.
    pub context: Vec<String>,
    /// The monitor's id, for an edit.
    pub edit_of: Option<String>,
    /// What the boxes start with.
    pub entries: DraftEntries,
}

/// What the boxes start with. No `Default`: `MonitorKind` and `Compare` derive
/// none, so both builders fill every field.
#[derive(Debug, Clone, PartialEq)]
pub struct DraftEntries {
    pub label: String,
    pub kind: MonitorKind,
    pub level: Option<AlertLevel>,
    pub warn_at: String,
    pub alert_at: String,
    pub compare: Compare,
    pub hold: String,
    pub renotify: String,
    pub message: String,
}

/// The draft of saving `view`'s current `filter` (the table's), for
/// `plugin_name` and the resource's `resource_label`. The filter is kept as
/// the daemon's grammar names it, as given: the filter bar checked its
/// conditions already. The sheet's second line lists every condition in
/// effect: `chips` walks the view's offered filters and then any other
/// condition in effect, so none is left out.
pub fn draft_from_filter(
    plugin_id: &str,
    plugin_name: &str,
    view: &ViewInfo,
    resource_label: &str,
    fields: &[FieldInfo],
    filter: &Map<String, Value>,
) -> MonitorDraft {
    let conditions: Vec<String> = chips(view, fields, filter)
        .into_iter()
        .filter(|chip| chip.active)
        .map(|chip| match filter.get(&chip.key) {
            // A condition the chip cannot read (also one its field's editor
            // refuses) is named as it is sent.
            Some(value) if condition_read(&chip.key, fields, value).is_none() => {
                sent_text(&chip.key, field_label(&chip.key, fields), value)
            }
            _ => chip.text,
        })
        .collect();
    let resource = shown_text(resource_label, MAX_SHOWN_LABEL_CHARS);
    let label = if conditions.is_empty() {
        resource.clone()
    } else {
        format!("{resource} ({})", conditions.join("; "))
    };
    MonitorDraft {
        target: MonitorTarget::Resource {
            plugin_id: plugin_id.to_owned(),
            resource: view.resource.clone(),
        },
        filter: Value::Object(filter.clone()),
        context: vec![
            format!(
                "On {resource}, in {}.",
                shown_text(plugin_name, MAX_SHOWN_LABEL_CHARS)
            ),
            matching_line(&conditions),
        ],
        edit_of: None,
        entries: DraftEntries {
            label: shown_text(&label, MAX_SHOWN_LABEL_CHARS),
            kind: MonitorKind::Each,
            level: Some(AlertLevel::Warn),
            warn_at: String::new(),
            alert_at: String::new(),
            compare: Compare::AtLeast,
            hold: String::new(),
            renotify: String::new(),
            message: String::new(),
        },
    }
}

/// The draft of editing a person's monitor `monitor`; its target and filter
/// are kept as they are. `plugin_name` and `resource_label` are what the app
/// knows of the target (`PluginsModel::{plugin, resource}`); an unknown one is
/// shown as the target's id or resource key. `fields` are the model's fields
/// of the target's resource (none for a shape or a resource the model no
/// longer has): the sheet's "Matching:" line reads the filter through them as
/// the create sheet does, and a key they lack is shown as it is sent.
pub fn draft_from_monitor(
    monitor: &Monitor,
    plugin_name: Option<&str>,
    resource_label: Option<&str>,
    fields: &[FieldInfo],
) -> MonitorDraft {
    let on = match &monitor.target {
        MonitorTarget::Resource {
            plugin_id,
            resource,
        } => format!(
            "On {}, in {}.",
            shown_text(resource_label.unwrap_or(resource), MAX_SHOWN_LABEL_CHARS),
            shown_text(plugin_name.unwrap_or(plugin_id), MAX_SHOWN_LABEL_CHARS),
        ),
        MonitorTarget::Shape { shape } => {
            format!("On shape {}.", shown_text(shape, MAX_SHOWN_LABEL_CHARS))
        }
    };
    MonitorDraft {
        target: monitor.target.clone(),
        filter: monitor.filter.clone(),
        context: vec![on, matching_line(&conditions_of(&monitor.filter, fields))],
        edit_of: Some(monitor.id.clone()),
        entries: DraftEntries {
            label: monitor.label.clone(),
            kind: monitor.kind,
            level: monitor.level,
            warn_at: monitor.warn_at.map(|n| n.to_string()).unwrap_or_default(),
            alert_at: monitor.alert_at.map(|n| n.to_string()).unwrap_or_default(),
            compare: monitor.compare,
            hold: monitor.hold_secs.map(span_text).unwrap_or_default(),
            renotify: monitor.renotify_secs.map(span_text).unwrap_or_default(),
            message: monitor.message.clone().unwrap_or_default(),
        },
    }
}

/// What each box of [`fields_for`]`(kind)` starts with, in the fields' order:
/// the draft's entries for the boxes of that kind.
pub fn start_entries(kind: MonitorKind, start: &DraftEntries) -> Vec<Entry> {
    let chosen = |value: &str| Entry::Choice(Some(value.to_owned()));
    fields_for(kind)
        .iter()
        .map(|field| match field.key.as_str() {
            KEY_NAME => Entry::Text(start.label.clone()),
            KEY_LEVEL => Entry::Choice(start.level.map(|level| {
                match level {
                    AlertLevel::Warn => "warn",
                    AlertLevel::Alert => "alert",
                }
                .to_owned()
            })),
            KEY_WARN_AT => Entry::Text(start.warn_at.clone()),
            KEY_ALERT_AT => Entry::Text(start.alert_at.clone()),
            KEY_COMPARE => match start.compare {
                Compare::AtLeast => chosen("at_least"),
                Compare::AtMost => chosen("at_most"),
            },
            KEY_HOLD => Entry::Text(start.hold.clone()),
            KEY_RENOTIFY => Entry::Text(start.renotify.clone()),
            _ => Entry::Text(start.message.clone()),
        })
        .collect()
}

/// `Matching: ` and the conditions joined by `; `, or [`NO_CONDITION_TEXT`].
fn matching_line(conditions: &[String]) -> String {
    if conditions.is_empty() {
        NO_CONDITION_TEXT.to_owned()
    } else {
        format!("Matching: {}", conditions.join("; "))
    }
}

/// The conditions of a monitor's `filter` as the table's chips write them: the
/// same reading as the create sheet's ([`condition_read`]), with the field's
/// label and its values' labels from `fields` (an edit has no view to name
/// them by). A key `fields` lack is its own label; a condition no chip can
/// read is named as it is sent.
fn conditions_of(filter: &Value, fields: &[FieldInfo]) -> Vec<String> {
    let Some(filter) = filter.as_object() else {
        return Vec::new();
    };
    filter
        .iter()
        .map(|(key, value)| {
            let label = field_label(key, fields);
            match condition_read(key, fields, value) {
                Some(condition) => chip_text(
                    label,
                    fields.iter().find(|field| field.key == *key),
                    Some(&condition),
                ),
                None => sent_text(key, label, value),
            }
        })
        .collect()
}

/// A field's label as the form shows it; the key when the field is unknown.
fn field_label<'f>(key: &'f str, fields: &'f [FieldInfo]) -> &'f str {
    fields
        .iter()
        .find(|field| field.key == key)
        .map_or(key, |field| field.label.as_str())
}

/// `<label>: <value as sent>`, cleaned and cut: how a condition no chip can
/// read is named, so the sheet lists every condition the monitor will apply.
fn sent_text(key: &str, label: &str, value: &Value) -> String {
    let label = if shown_text(label, MAX_SHOWN_LABEL_CHARS).is_empty() {
        key
    } else {
        label
    };
    let sent = match value {
        Value::String(text) => text.clone(),
        other => other.to_string(),
    };
    shown_text(&format!("{label}: {sent}"), MAX_SHOWN_LABEL_CHARS)
}

/// The fields of the form for `kind`: `each` has Name, Level, the waits and
/// Message; `count` has Name, Warn at, Alert at, the comparison, the waits and
/// Message. Only Name is required: a missing Level or threshold is
/// [`new_monitor`]'s problem, with its own sentence.
pub fn fields_for(kind: MonitorKind) -> Vec<FormField> {
    let mut fields = vec![text_field(KEY_NAME, "Name", true)];
    match kind {
        MonitorKind::Each => fields.push(choice_field(
            KEY_LEVEL,
            "Level",
            &[("warn", "Warn"), ("alert", "Alert")],
        )),
        MonitorKind::Count => {
            fields.push(text_field(KEY_WARN_AT, "Warn at", false));
            fields.push(text_field(KEY_ALERT_AT, "Alert at", false));
            fields.push(choice_field(
                KEY_COMPARE,
                "Alert when the number is",
                &[
                    ("at_least", "At least the thresholds"),
                    ("at_most", "At most the thresholds"),
                ],
            ));
        }
    }
    fields.push(text_field(KEY_HOLD, "Wait before alerting", false));
    fields.push(text_field(KEY_RENOTIFY, "Tell me again after", false));
    fields.push(text_field(KEY_MESSAGE, "Message", false));
    fields
}

fn text_field(key: &str, label: &str, required: bool) -> FormField {
    FormField {
        key: key.to_owned(),
        label: label.to_owned(),
        kind: FieldKind::Text,
        required,
    }
}

fn choice_field(key: &str, label: &str, choices: &[(&str, &str)]) -> FormField {
    FormField {
        key: key.to_owned(),
        label: label.to_owned(),
        kind: FieldKind::Choice(
            choices
                .iter()
                .map(|(value, label)| Choice {
                    value: (*value).to_owned(),
                    label: (*label).to_owned(),
                })
                .collect(),
        ),
        required: false,
    }
}

/// The values the boxes hold (what `form_values` built over [`fields_for`]'s
/// fields) → the monitor to send, or every problem in the fields' order. The
/// draft's target and filter go untouched; `level` goes only for `each`;
/// `warn_at`, `alert_at` and `compare` only for `count`.
///
/// # Errors
///
/// Every problem, in the fields' order: an `each` monitor with no level, a
/// threshold that is not a whole number, a `count` with neither threshold, a
/// wait that is not a span.
pub fn new_monitor(
    draft: &MonitorDraft,
    kind: MonitorKind,
    values: &Value,
) -> Result<NewMonitor, Vec<Problem>> {
    let mut problems = Vec::new();
    let (level, warn_at, alert_at, compare) = match kind {
        MonitorKind::Each => (each_level(values, &mut problems), None, None, None),
        MonitorKind::Count => {
            let (warn_at, alert_at) = thresholds(values, &mut problems);
            (None, warn_at, alert_at, Some(chosen_compare(values)))
        }
    };
    let hold_secs = span_of(values, KEY_HOLD, &mut problems);
    let renotify_secs = span_of(values, KEY_RENOTIFY, &mut problems);
    if !problems.is_empty() {
        return Err(problems);
    }
    Ok(NewMonitor {
        label: text_of(values, KEY_NAME).to_owned(),
        target: draft.target.clone(),
        filter: draft.filter.clone(),
        kind,
        level,
        warn_at,
        alert_at,
        compare,
        hold_secs,
        renotify_secs,
        message: Some(text_of(values, KEY_MESSAGE).to_owned()).filter(|m| !m.trim().is_empty()),
    })
}

/// What box `key` holds; nothing for a box that was left out or is not text.
fn text_of<'v>(values: &'v Value, key: &str) -> &'v str {
    values.get(key).and_then(Value::as_str).unwrap_or("")
}

fn problem(key: &str, text: &str) -> Problem {
    Problem {
        key: key.to_owned(),
        text: text.to_owned(),
    }
}

fn each_level(values: &Value, problems: &mut Vec<Problem>) -> Option<AlertLevel> {
    let level = match text_of(values, KEY_LEVEL) {
        "warn" => Some(AlertLevel::Warn),
        "alert" => Some(AlertLevel::Alert),
        _ => None,
    };
    if level.is_none() {
        problems.push(problem(KEY_LEVEL, LEVEL_PROBLEM));
    }
    level
}

/// The two thresholds. A box that is empty is none; one that is not a whole
/// number is [`WHOLE_NUMBER_PROBLEM`]; both empty is [`THRESHOLD_PROBLEM`].
fn thresholds(values: &Value, problems: &mut Vec<Problem>) -> (Option<u32>, Option<u32>) {
    let before = problems.len();
    let warn_at = threshold_of(values, KEY_WARN_AT, problems);
    let alert_at = threshold_of(values, KEY_ALERT_AT, problems);
    let none_typed = text_of(values, KEY_WARN_AT).trim().is_empty()
        && text_of(values, KEY_ALERT_AT).trim().is_empty();
    if none_typed && problems.len() == before {
        problems.push(problem(KEY_WARN_AT, THRESHOLD_PROBLEM));
    }
    (warn_at, alert_at)
}

fn threshold_of(values: &Value, key: &str, problems: &mut Vec<Problem>) -> Option<u32> {
    let text = text_of(values, key).trim();
    if text.is_empty() {
        return None;
    }
    let whole = text
        .bytes()
        .all(|byte| byte.is_ascii_digit())
        .then(|| text.parse::<u32>().ok())
        .flatten();
    if whole.is_none() {
        problems.push(problem(key, WHOLE_NUMBER_PROBLEM));
    }
    whole
}

/// The comparison chosen; the daemon's default, `at_least`, for none.
fn chosen_compare(values: &Value) -> Compare {
    match text_of(values, KEY_COMPARE) {
        "at_most" => Compare::AtMost,
        _ => Compare::AtLeast,
    }
}

/// A wait in seconds; none for an empty box, [`SPAN_PROBLEM`] for anything
/// that is not a span.
fn span_of(values: &Value, key: &str, problems: &mut Vec<Problem>) -> Option<u64> {
    let text = text_of(values, key).trim();
    if text.is_empty() {
        return None;
    }
    let secs = span_secs(text);
    if secs.is_none() {
        problems.push(problem(key, SPAN_PROBLEM));
    }
    secs
}

/// `10m` → 600, `2h`, `1d`, `1w`; `None` for anything else (0, 10000 of
/// anything, a missing unit, a sign, a fraction, a space, a digit that is not
/// an ASCII one).
pub fn span_secs(text: &str) -> Option<u64> {
    let unit = text.chars().next_back()?;
    let (per_unit, _) = UNITS.iter().find(|(_, letter)| *letter == unit)?;
    let digits = &text[..text.len() - unit.len_utf8()];
    if digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let count: u64 = digits.parse().ok()?;
    (1..=MAX_SPAN_COUNT)
        .contains(&count)
        .then(|| count * per_unit)
}

/// 600 → `10m`, 7 200 → `2h`, 86 400 → `1d`, 604 800 → `1w`, 5 400 → `90m`:
/// the largest unit that divides. A number of seconds no unit divides (the
/// daemon takes any) is shown as seconds, which [`span_secs`] does not take:
/// saving it asks for a span instead of rounding it silently.
pub fn span_text(secs: u64) -> String {
    UNITS
        .iter()
        .find(|(per_unit, _)| secs.is_multiple_of(*per_unit))
        .map_or_else(
            || format!("{secs}s"),
            |(per_unit, unit)| format!("{}{unit}", secs / per_unit),
        )
}
