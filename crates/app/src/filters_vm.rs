//! What the filter chips above a tool's table say and send: the editor a
//! field takes by its type ([`editor_for`]), a condition read from and
//! written to the filter grammar's JSON ([`condition_of`],
//! [`condition_json`]), the chips of a view under a filter ([`chips`]) and
//! their texts ([`chip_text`]), the values a menu offers
//! ([`value_choices`]), what a person types on the editor line
//! ([`typed_contains`], [`typed_range`]), and the filter with one condition
//! set or cleared ([`with_condition`]).
//!
//! Everything a chip or a menu shows is text a plugin or its service
//! controls: a field's label, an enum's labels, the values the daemon lists,
//! a record's id and the condition's own text. Each piece is shown as the
//! rail shows what a plugin says ([`shown_text`]: one line, no control or
//! bidirectional mark) and cut to a bound, with the app's own words around
//! it (`Status: `, ` contains "…"`, ` and 2 more`), never inside it. A chip
//! shows at most three values: its text is at most 128 characters of label,
//! three values of at most 128 each, and the words around them (a text in a
//! `contains` is cut at its own bound, 256).
//!
//! A condition from a view's preset or from the daemon is untrusted too. It
//! is read only when it is one of the grammar's forms within the grammar's
//! bounds, and a range that holds nothing is refused; anything else is not
//! read, without a panic, and its chip says so ([`UNREADABLE_TEXT`]) and can
//! be cleared, while the condition itself is still sent as it was. What a
//! person types becomes a condition only once it is read ([`Typed::Ready`]):
//! nothing typed is ever sent unparsed.

use std::collections::HashSet;

use chrono::{DateTime, FixedOffset, NaiveTime, Utc};
use serde_json::{Map, Value};
use smithagents_core::plugin::{FieldInfo, ViewInfo};

use crate::intent_vm::created_text;
use crate::table_vm::{columns, figure_text};
use crate::tools_vm::{shown_text, MAX_SHOWN_LABEL_CHARS};

/// The spans a date's menu offers, newer than each and older than each.
pub const SPANS: [&str; 4] = ["1h", "1d", "7d", "30d"];
/// The most values a condition takes, as the grammar does: a menu offers no
/// more once as many are chosen.
pub const MAX_CHOSEN: usize = 50;
/// The most characters of a `contains` text, as the grammar takes it.
pub const MAX_CONTAINS_CHARS: usize = 256;
/// The most characters of a bound typed on the editor line.
pub const MAX_BOUND_CHARS: usize = 32;
/// The most of the daemon's values a menu lists, its values route's own
/// bound; so many of an enum's declared values at most, too.
pub const MAX_MENU_VALUES: usize = 200;
/// The most of a view's offered filters that get a chip: the daemon's bound
/// on a resource's fields.
pub const MAX_OFFERED: usize = 64;
/// The most characters of a value an enum or tags condition takes, as the
/// grammar does: a menu of values leaves out the daemon's longer ones.
pub const MAX_VALUE_CHARS: usize = 128;
/// The most conditions a filter holds, as the grammar takes them.
pub const MAX_CONDITIONS: usize = 8;
/// The most bytes of a filter as compact JSON, as the items route takes it.
pub const MAX_FILTER_BYTES: usize = 4096;

/// What a chip says, after its label, of a condition this app cannot read.
pub const UNREADABLE_TEXT: &str = "a condition this app cannot read";
/// Why a typed text is not applied.
pub const CONTAINS_TOO_LONG_TEXT: &str = "A filter's text is at most 256 characters.";
/// Why a typed bound is not applied.
pub const NOT_A_NUMBER_TEXT: &str = "Type a number, such as 5, -3 or 2.5.";
pub const COMMA_TEXT: &str =
    "Write a number without commas, with a point for decimals, such as 2.5.";
pub const BOUND_TOO_LONG_TEXT: &str = "A number here is at most 32 characters.";
pub const BOUNDS_CROSSED_TEXT: &str = "The first number must not be more than the second.";
/// Why a change of the filter is not made ([`refused_change`]).
pub const TOO_MANY_CONDITIONS_TEXT: &str =
    "A filter holds at most 8 conditions. Clear one to add another.";
pub const FILTER_TOO_LONG_TEXT: &str = "This filter is too long. Clear a condition to add another.";
/// What a menu of values says while as many values as a condition takes are
/// chosen.
pub const CHOSEN_FULL_TEXT: &str = "At most 50 values can be chosen. Clear one to choose another.";

/// The values a chip names before it counts the others.
const SHOWN_VALUES: usize = 3;
/// The most bytes of a record id, as the grammar takes it.
const MAX_REF_BYTES: usize = 4096;
/// The record's own time, which filters without a field.
const UPDATED_AT: &str = "updated_at";
/// A whole number past this is written as a float (it would not be exact).
const EXACT_INTEGER: f64 = 9_007_199_254_740_992.0;

/// One field's condition, in the grammar's forms.
#[derive(Debug, Clone, PartialEq)]
pub enum Condition {
    /// enum, tags: any of these values.
    Values(Vec<String>),
    /// bool.
    Bool(bool),
    /// text, link: the value holds this text, ignoring case.
    Contains(String),
    /// number: within the bounds, both included.
    Range { min: Option<f64>, max: Option<f64> },
    /// datetime: spans (`7d`) measured back from the query, and times (RFC
    /// 3339), each as written.
    Within {
        newer_than: Option<String>,
        older_than: Option<String>,
        after: Option<String>,
        before: Option<String>,
    },
    /// ref: a record id.
    Record(String),
}

/// How a chip's condition is changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Editor {
    /// A menu of values, each checked or not.
    Values,
    /// A menu of records, one chosen.
    OneRecord,
    /// A menu `Yes`, `No`, `Any`.
    YesNo,
    /// A menu of spans.
    Spans,
    /// The editor line: one text.
    Contains,
    /// The editor line: two bounds.
    Range,
}

/// By the field's type: enum and tags Values, ref OneRecord, bool YesNo, datetime and
/// `updated_at` Spans, text and link Contains, number Range.
///
/// `None` for a key with no field, and for a type this build does not know.
pub fn editor_for(key: &str, fields: &[FieldInfo]) -> Option<Editor> {
    if key == UPDATED_AT {
        return Some(Editor::Spans);
    }
    let field = fields.iter().find(|field| field.key == key)?;
    match field.ty.as_str() {
        "enum" | "tags" => Some(Editor::Values),
        "ref" => Some(Editor::OneRecord),
        "bool" => Some(Editor::YesNo),
        "datetime" => Some(Editor::Spans),
        "text" | "link" => Some(Editor::Contains),
        "number" => Some(Editor::Range),
        _ => None,
    }
}

/// The editor of a condition's own form, for a key with no field.
fn editor_of(condition: &Condition) -> Editor {
    match condition {
        Condition::Values(_) => Editor::Values,
        Condition::Bool(_) => Editor::YesNo,
        Condition::Contains(_) => Editor::Contains,
        Condition::Range { .. } => Editor::Range,
        Condition::Within { .. } => Editor::Spans,
        Condition::Record(_) => Editor::OneRecord,
    }
}

/// The condition `value` writes, when it is one of the grammar's forms
/// within its bounds: 1 to [`MAX_CHOSEN`] strings; `true` or `false`; only
/// `contains`, 1 to 256 characters; only `min` and `max`, finite numbers,
/// the least not over the most; only `newer_than`, `older_than` (spans of
/// the grammar) and `after`, `before` (RFC 3339), `after` not past
/// `before`; a record id of 1 to 4096 bytes. `None` for anything else.
pub fn condition_of(value: &Value) -> Option<Condition> {
    match value {
        Value::Array(items) => {
            if items.is_empty() || items.len() > MAX_CHOSEN {
                return None;
            }
            let values = items
                .iter()
                .map(|item| item.as_str().map(str::to_owned))
                .collect::<Option<Vec<_>>>()?;
            Some(Condition::Values(values))
        }
        Value::Bool(yes) => Some(Condition::Bool(*yes)),
        Value::String(id) if !id.is_empty() && id.len() <= MAX_REF_BYTES => {
            Some(Condition::Record(id.clone()))
        }
        Value::Object(members) => object_condition(members),
        _ => None,
    }
}

fn object_condition(members: &Map<String, Value>) -> Option<Condition> {
    let keys: Vec<&str> = members.keys().map(String::as_str).collect();
    let only = |allowed: &[&str]| !keys.is_empty() && keys.iter().all(|k| allowed.contains(k));
    if only(&["contains"]) {
        let text = members.get("contains")?.as_str()?;
        let length = text.chars().count();
        return (1..=MAX_CONTAINS_CHARS)
            .contains(&length)
            .then(|| Condition::Contains(text.to_owned()));
    }
    if only(&["min", "max"]) {
        let bound = |name: &str| match members.get(name) {
            None => Some(None),
            Some(value) => value.as_f64().filter(|n| n.is_finite()).map(Some),
        };
        let (min, max) = (bound("min")?, bound("max")?);
        if let (Some(min), Some(max)) = (min, max) {
            if min > max {
                return None;
            }
        }
        return Some(Condition::Range { min, max });
    }
    if only(&["newer_than", "older_than", "after", "before"]) {
        let text = |name: &str| match members.get(name) {
            None => Some(None),
            Some(value) => value.as_str().map(|text| Some(text.to_owned())),
        };
        let (newer_than, older_than) = (text("newer_than")?, text("older_than")?);
        let (after, before) = (text("after")?, text("before")?);
        if [&newer_than, &older_than]
            .into_iter()
            .flatten()
            .any(|span| span_parts(span).is_none())
        {
            return None;
        }
        let at = |time: &Option<String>| match time {
            None => Some(None),
            Some(time) => instant(time).map(Some),
        };
        if let (Some(after), Some(before)) = (at(&after)?, at(&before)?) {
            if after > before {
                return None;
            }
        }
        return Some(Condition::Within {
            newer_than,
            older_than,
            after,
            before,
        });
    }
    None
}

/// A time as the grammar reads it.
fn instant(text: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(text)
        .ok()
        .map(|at| at.with_timezone(&Utc))
}

/// A span's count and unit, when it is the grammar's
/// `^[1-9][0-9]{0,3}(m|h|d|w)$`.
fn span_parts(span: &str) -> Option<(u32, u8)> {
    let (unit, digits) = span.as_bytes().split_last()?;
    if !matches!(unit, b'm' | b'h' | b'd' | b'w')
        || !matches!(digits.first(), Some(b'1'..=b'9'))
        || digits.len() > 4
        || !digits.iter().all(u8::is_ascii_digit)
    {
        return None;
    }
    let count = digits
        .iter()
        .fold(0u32, |n, digit| n * 10 + u32::from(digit - b'0'));
    Some((count, *unit))
}

/// `condition` in the grammar's JSON. A whole bound is written as an
/// integer, as a person or a manifest writes it.
pub fn condition_json(condition: &Condition) -> Value {
    match condition {
        Condition::Values(values) => Value::from(values.clone()),
        Condition::Bool(yes) => Value::Bool(*yes),
        Condition::Contains(text) => {
            let mut members = Map::new();
            members.insert("contains".into(), Value::from(text.clone()));
            Value::Object(members)
        }
        Condition::Range { min, max } => {
            let mut members = Map::new();
            for (name, bound) in [("min", min), ("max", max)] {
                if let Some(bound) = bound {
                    members.insert(name.into(), number_json(*bound));
                }
            }
            Value::Object(members)
        }
        Condition::Within {
            newer_than,
            older_than,
            after,
            before,
        } => {
            let mut members = Map::new();
            for (name, text) in [
                ("newer_than", newer_than),
                ("older_than", older_than),
                ("after", after),
                ("before", before),
            ] {
                if let Some(text) = text {
                    members.insert(name.into(), Value::from(text.clone()));
                }
            }
            Value::Object(members)
        }
        Condition::Record(id) => Value::from(id.clone()),
    }
}

fn number_json(n: f64) -> Value {
    if n.fract() == 0.0 && n.abs() < EXACT_INTEGER {
        // Exact: a whole number this small is an `i64` as it is.
        Value::from(n as i64)
    } else {
        Value::from(n)
    }
}

/// One chip of a tool's filter bar.
#[derive(Debug, Clone, PartialEq)]
pub struct ChipVm {
    pub key: String,
    /// What it reads, which is also its accessible name.
    pub text: String,
    /// A condition on its key is in effect.
    pub active: bool,
    pub editor: Editor,
}

/// The view's offered filters in order, then any other condition in effect.
///
/// An offered filter is listed once, the first [`MAX_OFFERED`] of them, and
/// only when its field takes an editor (a key with no field, or of a type
/// this build does not know, has no chip unless a condition on it is in
/// effect). A condition in effect always has its chip: one this app cannot
/// read says so, with the editor of its field, else of its form, else the
/// editor line, whose `Clear` removes it.
pub fn chips(view: &ViewInfo, fields: &[FieldInfo], filter: &Map<String, Value>) -> Vec<ChipVm> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for key in &view.filters {
        if seen.len() >= MAX_OFFERED {
            break;
        }
        if !seen.insert(key.as_str()) {
            continue;
        }
        out.extend(chip(key, fields, filter.get(key)));
    }
    for (key, value) in filter {
        if !seen.contains(key.as_str()) {
            out.extend(chip(key, fields, Some(value)));
        }
    }
    out
}

fn chip(key: &str, fields: &[FieldInfo], value: Option<&Value>) -> Option<ChipVm> {
    let field = fields.iter().find(|field| field.key == key);
    let by_type = editor_for(key, fields);
    let read = value.and_then(|value| condition_read(key, fields, value));
    let editor = by_type
        .or_else(|| read.as_ref().map(editor_of))
        .or_else(|| value.map(|_| Editor::Contains))?;
    let label = chip_label(key, fields);
    let text = match (value, &read) {
        (None, _) => chip_text(&label, field, None),
        (Some(_), Some(condition)) => chip_text(&label, field, Some(condition)),
        (Some(_), None) => format!("{label}: {UNREADABLE_TEXT}"),
    };
    Some(ChipVm {
        key: key.to_owned(),
        text,
        active: value.is_some(),
        editor,
    })
}

/// The condition a chip reads from `value` under `key`: one [`condition_of`]
/// reads and that the editor of the key's field takes. `None` is a chip that
/// says it cannot read the condition.
pub fn condition_read(key: &str, fields: &[FieldInfo], value: &Value) -> Option<Condition> {
    let by_type = editor_for(key, fields);
    condition_of(value)
        .filter(|condition| by_type.is_none_or(|editor| editor == editor_of(condition)))
}

/// A field's name as its column's header says it.
fn chip_label(key: &str, fields: &[FieldInfo]) -> String {
    columns(&[key.to_owned()], fields)
        .pop()
        .map(|column| column.label)
        .unwrap_or_default()
}

/// What a chip reads: `label` alone while `condition` is none (or holds
/// nothing), else `label` and the condition (`Status: Open, Draft`,
/// `Author contains "octo"`, `Comments: 5 to 9`, `Updated: last 7 days`).
/// `field` gives an enum's labels for its values.
///
/// Every piece is cleaned and cut ([`shown_text`]); a time or span that
/// cannot be read says so ([`UNREADABLE_TEXT`]).
pub fn chip_text(label: &str, field: Option<&FieldInfo>, condition: Option<&Condition>) -> String {
    let label = shown_text(label, MAX_SHOWN_LABEL_CHARS);
    let Some(condition) = condition else {
        return label;
    };
    if let Condition::Contains(text) = condition {
        return format!(
            "{label} contains \"{}\"",
            shown_text(text, MAX_CONTAINS_CHARS)
        );
    }
    match condition_words(field, condition) {
        Words::Nothing => label,
        Words::Unreadable => format!("{label}: {UNREADABLE_TEXT}"),
        Words::Said(words) => format!("{label}: {words}"),
    }
}

/// What a chip says of its condition, after its label.
enum Words {
    /// The condition holds nothing: the chip says its label alone.
    Nothing,
    Unreadable,
    Said(String),
}

fn condition_words(field: Option<&FieldInfo>, condition: &Condition) -> Words {
    match condition {
        Condition::Values(values) if values.is_empty() => Words::Nothing,
        Condition::Values(values) => {
            let shown: Vec<String> = values
                .iter()
                .take(SHOWN_VALUES)
                .map(|value| match value_label(field, value) {
                    label if label.is_empty() => "\"\"".to_owned(),
                    label => label,
                })
                .collect();
            let mut words = shown.join(", ");
            let others = values.len().saturating_sub(SHOWN_VALUES);
            if others > 0 {
                words.push_str(&format!(" and {} more", count_text(others)));
            }
            Words::Said(words)
        }
        Condition::Bool(yes) => Words::Said(if *yes { "Yes" } else { "No" }.to_owned()),
        Condition::Contains(text) => Words::Said(shown_text(text, MAX_CONTAINS_CHARS)),
        Condition::Range { min, max } => {
            let bound = |n: &Option<f64>| n.map(number_text);
            match (bound(min), bound(max)) {
                (None, None) => Words::Nothing,
                (Some(None), _) | (_, Some(None)) => Words::Unreadable,
                (Some(Some(min)), None) => Words::Said(format!("at least {min}")),
                (None, Some(Some(max))) => Words::Said(format!("at most {max}")),
                (Some(Some(min)), Some(Some(max))) => Words::Said(format!("{min} to {max}")),
            }
        }
        Condition::Within {
            newer_than,
            older_than,
            after,
            before,
        } => {
            let parts = [
                newer_than.as_deref().map(newer_text),
                older_than.as_deref().map(older_text),
                after
                    .as_deref()
                    .map(|at| date_text(at).map(|date| format!("after {date}"))),
                before
                    .as_deref()
                    .map(|at| date_text(at).map(|date| format!("before {date}"))),
            ];
            let parts: Option<Vec<String>> = parts.into_iter().flatten().collect();
            match parts {
                None => Words::Unreadable,
                Some(parts) if parts.is_empty() => Words::Nothing,
                Some(parts) => Words::Said(parts.join(" and ")),
            }
        }
        Condition::Record(id) if id.is_empty() => Words::Nothing,
        Condition::Record(id) => Words::Said(shown_text(id, MAX_SHOWN_LABEL_CHARS)),
    }
}

/// An enum's declared label for `value`, else the value itself, as shown.
fn value_label(field: Option<&FieldInfo>, value: &str) -> String {
    field
        .and_then(|field| field.values.iter().find(|known| known.value == value))
        .map(|known| shown_text(&known.label, MAX_SHOWN_LABEL_CHARS))
        .filter(|label| !label.is_empty())
        .unwrap_or_else(|| shown_text(value, MAX_SHOWN_LABEL_CHARS))
}

/// `n` with `,` between thousands.
fn count_text(n: usize) -> String {
    // A count of values or of a span's units: far below 2^53, so exact.
    figure_text(n as f64)
}

/// A bound as the table writes a number (`1,234.5`), or as it is when that
/// would round it (`0.125`); `None` for NaN and the infinities.
fn number_text(n: f64) -> Option<String> {
    if !n.is_finite() {
        return None;
    }
    let to_hundredths = (n * 100.0).round() / 100.0;
    Some(if to_hundredths == n {
        figure_text(n)
    } else {
        n.to_string()
    })
}

/// A time as a chip says it: the day (`Jan 1, 2026`) for midnight in UTC,
/// else the day and time as `created_text` writes them, in UTC, and says so.
fn date_text(text: &str) -> Option<String> {
    let at = instant(text)?;
    if at.time() == NaiveTime::MIN {
        return Some(at.format("%b %-d, %Y").to_string());
    }
    let utc = FixedOffset::east_opt(0)?;
    Some(format!("{} UTC", created_text(at, utc)))
}

/// "last 7 days", "last hour"; "over 7 days ago", "over an hour ago".
///
/// `None` for a span that is not the grammar's (`1` to `9999` and `m`, `h`,
/// `d` or `w`).
pub fn newer_text(span: &str) -> Option<String> {
    let (count, unit) = span_parts(span)?;
    let word = unit_word(unit);
    Some(if count == 1 {
        format!("last {word}")
    } else {
        format!("last {} {word}s", count_text(count as usize))
    })
}

pub fn older_text(span: &str) -> Option<String> {
    let (count, unit) = span_parts(span)?;
    let word = unit_word(unit);
    Some(if count == 1 {
        let article = if unit == b'h' { "an" } else { "a" };
        format!("over {article} {word} ago")
    } else {
        format!("over {} {word}s ago", count_text(count as usize))
    })
}

fn unit_word(unit: u8) -> &'static str {
    match unit {
        b'm' => "minute",
        b'h' => "hour",
        b'd' => "day",
        _ => "week",
    }
}

/// An enum's declared values first (label, value), then the daemon's others as written.
///
/// Each label is shown as the rail shows a plugin's words; a blank declared
/// label shows its value, and a value with nothing to show is left out. Each
/// value is listed once, and at most [`MAX_MENU_VALUES`] of each kind: the
/// declared ones and the daemon's.
pub fn value_choices(field: &FieldInfo, daemon: &[String]) -> Vec<(String, String)> {
    let declared = field
        .values
        .iter()
        .take(MAX_MENU_VALUES)
        .map(|known| (value_label(Some(field), &known.value), known.value.clone()));
    let others = daemon
        .iter()
        .take(MAX_MENU_VALUES)
        .map(|value| (shown_text(value, MAX_SHOWN_LABEL_CHARS), value.clone()));
    let mut seen = HashSet::new();
    declared
        .chain(others)
        .filter(|(label, value)| !label.is_empty() && seen.insert(value.clone()))
        .collect()
}

/// The filter with `key`'s condition set (None: cleared).
///
/// A condition that holds nothing (no value, bound, text or id) clears the
/// key. A range with a bound that is not a finite number cannot be sent: the
/// filter comes back as it was. A key that is set again keeps its place.
pub fn with_condition(
    filter: &Map<String, Value>,
    key: &str,
    condition: Option<Condition>,
) -> Map<String, Value> {
    let mut out = filter.clone();
    if let Some(Condition::Range { min, max }) = &condition {
        if [min, max].into_iter().flatten().any(|n| !n.is_finite()) {
            return out;
        }
    }
    match condition.filter(holds_something) {
        Some(condition) => {
            out.insert(key.to_owned(), condition_json(&condition));
        }
        None => {
            out.shift_remove(key);
        }
    }
    out
}

/// Why the daemon would refuse `next`, the filter a change makes of
/// `filter`: more than [`MAX_CONDITIONS`] conditions, or more than
/// [`MAX_FILTER_BYTES`] as compact JSON. Only a change that adds to what is
/// too many or too long is refused, so a condition can always be cleared.
pub fn refused_change(
    filter: &Map<String, Value>,
    next: &Map<String, Value>,
) -> Option<&'static str> {
    if next.len() > MAX_CONDITIONS && next.len() > filter.len() {
        return Some(TOO_MANY_CONDITIONS_TEXT);
    }
    let bytes = |filter: &Map<String, Value>| {
        serde_json::to_string(filter).map_or(usize::MAX, |json| json.len())
    };
    let next_bytes = bytes(next);
    (next_bytes > MAX_FILTER_BYTES && next_bytes > bytes(filter)).then_some(FILTER_TOO_LONG_TEXT)
}

fn holds_something(condition: &Condition) -> bool {
    match condition {
        Condition::Values(values) => !values.is_empty(),
        Condition::Bool(_) => true,
        Condition::Contains(text) | Condition::Record(text) => !text.is_empty(),
        Condition::Range { min, max } => min.is_some() || max.is_some(),
        Condition::Within {
            newer_than,
            older_than,
            after,
            before,
        } => [newer_than, older_than, after, before]
            .iter()
            .any(|part| part.is_some()),
    }
}

/// The view's preset: its `where` when that is an object, else no filter
/// (as the table starts from it).
pub fn preset_of(view: &ViewInfo) -> Map<String, Value> {
    match &view.filter {
        Some(Value::Object(preset)) => preset.clone(),
        _ => Map::new(),
    }
}

/// `filter` is not the view's preset, whatever the order of its keys.
pub fn differs_from_preset(view: &ViewInfo, filter: &Map<String, Value>) -> bool {
    preset_of(view) != *filter
}

/// What the editor line's text makes.
#[derive(Debug, Clone, PartialEq)]
pub enum Typed {
    /// The condition to apply.
    Ready(Condition),
    /// Nothing is typed: `Apply` waits, and nothing is said.
    Empty,
    /// The text cannot be read: `Apply` waits, and this says why.
    Refused(&'static str),
}

/// A `contains` text as typed: trimmed, 1 to [`MAX_CONTAINS_CHARS`]
/// characters.
pub fn typed_contains(text: &str) -> Typed {
    let text = text.trim();
    if text.is_empty() {
        Typed::Empty
    } else if text.chars().count() > MAX_CONTAINS_CHARS {
        Typed::Refused(CONTAINS_TOO_LONG_TEXT)
    } else {
        Typed::Ready(Condition::Contains(text.to_owned()))
    }
}

/// A range as typed in its two boxes, either of which may be empty (no
/// bound), not both.
///
/// A bound is a plain decimal number of at most [`MAX_BOUND_CHARS`]
/// characters, spaces around it aside: an optional minus, digits and at most
/// one decimal point (`5`, `-3`, `2.5`, `.5`, `5.`). A comma (for thousands
/// or decimals), an exponent (`1e9`), a plus sign, `inf`, `NaN`, a space
/// inside and digits of other scripts are refused, each with a sentence, and
/// so is a least bound over the most.
pub fn typed_range(min: &str, max: &str) -> Typed {
    let (min, max) = match (typed_bound(min), typed_bound(max)) {
        (Err(why), _) | (_, Err(why)) => return Typed::Refused(why),
        (Ok(min), Ok(max)) => (min, max),
    };
    match (min, max) {
        (None, None) => Typed::Empty,
        (Some(min), Some(max)) if min > max => Typed::Refused(BOUNDS_CROSSED_TEXT),
        (min, max) => Typed::Ready(Condition::Range { min, max }),
    }
}

fn typed_bound(text: &str) -> Result<Option<f64>, &'static str> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(None);
    }
    if text.chars().count() > MAX_BOUND_CHARS {
        return Err(BOUND_TOO_LONG_TEXT);
    }
    if text.contains(',') {
        return Err(COMMA_TEXT);
    }
    let unsigned = text.strip_prefix('-').unwrap_or(text);
    let (whole, fraction) = unsigned.split_once('.').unwrap_or((unsigned, ""));
    let digits = |part: &str| part.bytes().all(|b| b.is_ascii_digit());
    if (whole.is_empty() && fraction.is_empty()) || !digits(whole) || !digits(fraction) {
        return Err(NOT_A_NUMBER_TEXT);
    }
    // At most 32 plain digits: always a finite number.
    text.parse::<f64>()
        .ok()
        .filter(|n| n.is_finite())
        .map(Some)
        .ok_or(NOT_A_NUMBER_TEXT)
}
