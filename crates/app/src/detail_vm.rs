//! What the right pane shows of the record a tool's table selected
//! ([`record_detail`]): its title, each declared field with a value as its
//! label and its value by its type, its address (`URL`) and when it changed
//! (`Updated`), and, under "Other fields", what else the plugin sent, as
//! pretty JSON. A link in it opens only through [`detail_link`].
//!
//! All of it is text a plugin controls, so every part is cleaned and bounded
//! here, and nothing here panics on what a plugin or the daemon sends:
//!
//! - **The title** is one line, cleaned as the rail cleans what a plugin
//!   says ([`crate::tools_vm`]), at most [`MAX_TITLE_CHARS`], the daemon's
//!   own bound; the record's id when nothing of it is left.
//! - **A text** (a `text`, `link` or `ref` field, and the address) keeps
//!   its line breaks (`\r\n`, `\r`, U+2028 and U+2029 each become one), and
//!   every other hidden character (the one rule of
//!   [`smithagents_core::text::hidden`]) becomes a space, as the rail's
//!   cleaning makes them, so none can reorder or hide the app's words around
//!   it. The texts of one record together are at most
//!   [`MAX_DETAIL_TEXT_CHARS`] characters and [`MAX_DETAIL_LINES`] lines; a
//!   text past what is left of either is cut, and the line `… (N more
//!   characters)` follows it. The address is at most [`MAX_CELL_CHARS`], the most a link
//!   that opens can be.
//! - **Chips** are the table's: an enum's label, and at most
//!   [`MAX_CHIPS`](crate::table_vm::MAX_CHIPS) tags and one that counts the
//!   rest, each at most the rail's label bound.
//! - **The fields drawn** are at most [`MAX_DETAIL_FIELDS`], the daemon's
//!   own bound on a resource's fields, plus `URL` and `Updated`; any others
//!   are under "Other fields".
//! - **"Other fields"** is the plugin's JSON written again, two spaces to a
//!   level, at most [`MAX_OTHER_CHARS`] characters and [`MAX_DETAIL_LINES`]
//!   lines, whichever ends first, and then the same `… (N more characters)`
//!   line, with a container nested [`MAX_OTHER_DEPTH`]
//!   deep written as `{…}` or `[…]`. JSON's escaping leaves most hidden
//!   characters as they are, so in a key or a string each hidden character,
//!   and each white-space character other than a plain space, is written as
//!   `\uXXXX` (a pair of them above U+FFFF).
//!
//! Decision 11: a field with no value is left out (an absent key, `null`, a
//! text with nothing left to show, no tags), and a declared field whose
//! value does not fit its type (stored before a declaration changed) is
//! under "Other fields" instead.

use std::collections::{HashMap, HashSet};

use chrono::{DateTime, FixedOffset, Utc};
use serde_json::{Map, Value};
use smithagents_core::plugin::{FieldInfo, ResourceItem};
use smithagents_core::text::hidden;

use crate::intent_vm::created_text;
use crate::table_vm::{cell, cell_link, columns, Cell, CellKind, ColumnVm, MAX_CELL_CHARS};
use crate::tools_vm::shown_text;

/// The most characters of a record's title shown: the daemon's own bound.
pub const MAX_TITLE_CHARS: usize = 512;
/// The most declared fields a detail draws: the daemon's own bound on a
/// resource's fields.
pub const MAX_DETAIL_FIELDS: usize = 64;
/// The most characters of a record's texts a detail draws, all of them
/// together. The daemon holds a record's `fields` to 64 KiB of JSON, so the
/// texts of a record it accepted are drawn whole.
pub const MAX_DETAIL_TEXT_CHARS: usize = 65_536;
/// The most lines of a record's texts a detail draws, all of them together,
/// and the most of "Other fields": the pane lays out each line, and is not
/// virtualized.
pub const MAX_DETAIL_LINES: usize = 2_000;
/// The most characters of "Other fields" drawn.
pub const MAX_OTHER_CHARS: usize = 65_536;
/// How deep "Other fields" writes a container out; one deeper is `{…}` or
/// `[…]`.
pub const MAX_OTHER_DEPTH: usize = 16;

pub const URL_LABEL: &str = "URL";
pub const UPDATED_LABEL: &str = "Updated";
pub const OTHER_LABEL: &str = "Other fields";

// The keys of a record's own values, which a field never takes the place of.
const TITLE: &str = "title";
const URL: &str = "url";
const UPDATED_AT: &str = "updated_at";

/// One field's value as the detail draws it.
#[derive(Debug, Clone, PartialEq)]
pub enum DetailValue {
    /// A text, with its line breaks; the end of a cut one says how much
    /// more there was.
    Text(String),
    /// An enum's value in its tone's token.
    Chip { label: String, token: &'static str },
    /// Tags.
    Chips(Vec<String>),
}

impl DetailValue {
    /// What a screen reader reads: chips joined with ", ".
    pub fn text(&self) -> String {
        match self {
            DetailValue::Text(text) => text.clone(),
            DetailValue::Chip { label, .. } => label.clone(),
            DetailValue::Chips(chips) => chips.join(", "),
        }
    }
}

/// One field of the detail.
#[derive(Debug, Clone, PartialEq)]
pub struct DetailFieldVm {
    /// The field's key, `url` or `updated_at`.
    pub key: String,
    /// One line, at most the rail's label bound.
    pub label: String,
    pub value: DetailValue,
}

/// A record's detail.
#[derive(Debug, Clone, PartialEq)]
pub struct DetailVm {
    pub title: String,
    pub fields: Vec<DetailFieldVm>,
    /// The undeclared fields (and those whose value does not fit), pretty JSON.
    pub other: Option<String>,
}

/// `… (N more characters)`: what follows a cut text.
pub fn more_text(left: usize) -> String {
    let count = grouped(left);
    if left == 1 {
        format!("… ({count} more character)")
    } else {
        format!("… ({count} more characters)")
    }
}

/// Declared fields with a value, in their order, as full text (a datetime as created_text
/// writes it in `offset`, a number as figure_text, a bool Yes/No), then `url` ("URL") and
/// `updated_at` ("Updated") when present.
///
/// The bounds and the cleaning are the module's. A number is the table's
/// figure: an integer with every digit, any other number as
/// [`figure_text`](crate::table_vm::figure_text) writes it. An enum and tags
/// are the table's chips.
pub fn record_detail(item: &ResourceItem, fields: &[FieldInfo], offset: FixedOffset) -> DetailVm {
    let title = match shown_text(&item.title, MAX_TITLE_CHARS) {
        title if title.is_empty() => shown_text(&item.id, MAX_TITLE_CHARS),
        title => title,
    };
    // The first field declared under each key, as the table takes it; never
    // one of the record's own values.
    let mut declared: HashMap<&str, &FieldInfo> = HashMap::new();
    let mut order: Vec<&FieldInfo> = Vec::new();
    for field in fields {
        if ![TITLE, URL, UPDATED_AT].contains(&field.key.as_str())
            && !declared.contains_key(field.key.as_str())
        {
            declared.insert(&field.key, field);
            order.push(field);
        }
    }
    let values = item.fields.as_object();
    let mut budget = Budget {
        chars: MAX_DETAIL_TEXT_CHARS,
        lines: MAX_DETAIL_LINES,
    };
    let mut shown = Vec::new();
    let mut not_shown: HashSet<&str> = HashSet::new();
    for field in order {
        let key = field.key.as_str();
        let Some(value) = values.and_then(|values| values.get(key)) else {
            continue;
        };
        if value.is_null() {
            continue;
        }
        if shown.len() == MAX_DETAIL_FIELDS {
            not_shown.insert(key);
            continue;
        }
        let Some(column) = columns(std::slice::from_ref(&field.key), fields).pop() else {
            continue;
        };
        match field_value(item, value, &column, fields, offset, &mut budget) {
            Fit::Shown(value) => shown.push(DetailFieldVm {
                key: key.to_owned(),
                label: column.label,
                value,
            }),
            Fit::Nothing => {}
            Fit::Not => {
                not_shown.insert(key);
            }
        }
    }
    let mut address_budget = Budget {
        chars: MAX_CELL_CHARS,
        lines: MAX_DETAIL_LINES,
    };
    if let Some(text) = item
        .url
        .as_deref()
        .and_then(|url| shown_lines(url, &mut address_budget))
    {
        shown.push(own_field(URL, URL_LABEL, text));
    }
    if let Some(at) = item.updated_at {
        shown.push(own_field(
            UPDATED_AT,
            UPDATED_LABEL,
            created_text(at, offset),
        ));
    }
    let other = match &item.fields {
        Value::Object(members) => other_members(members, |key| {
            !declared.contains_key(key) || not_shown.contains(key)
        }),
        Value::Null => None,
        whole => Some(pretty(whole)),
    };
    DetailVm {
        title,
        fields: shown,
        other,
    }
}

/// The address the field `field` of `item`'s detail opens: the record's
/// `url` or a `link` field's value, when [`web_address`](crate::table_vm::web_address)
/// says it is one and the detail shows it exactly as it is. Nothing else in
/// a record (a text that holds an address, an id, a reference) is ever an
/// address to open.
pub fn detail_link(
    item: &ResourceItem,
    field: &DetailFieldVm,
    fields: &[FieldInfo],
) -> Option<String> {
    let DetailValue::Text(shown) = &field.value else {
        return None;
    };
    let column = columns(std::slice::from_ref(&field.key), fields).pop()?;
    cell_link(item, &column).filter(|address| address == shown)
}

/// How a declared field's value is drawn.
enum Fit {
    Shown(DetailValue),
    /// It fits its type but has nothing to show.
    Nothing,
    /// It does not fit its type: under "Other fields".
    Not,
}

fn field_value(
    item: &ResourceItem,
    value: &Value,
    column: &ColumnVm,
    fields: &[FieldInfo],
    offset: FixedOffset,
    budget: &mut Budget,
) -> Fit {
    // The time `cell` counts an age to; no value drawn here is an age.
    let now = item.synced_at;
    match column.kind {
        CellKind::Text | CellKind::Link | CellKind::Ref => match value.as_str() {
            Some(text) => shown_lines(text, budget)
                .map_or(Fit::Nothing, |text| Fit::Shown(DetailValue::Text(text))),
            None => Fit::Not,
        },
        CellKind::Number if value.is_number() => from_cell(cell(item, column, fields, now)),
        CellKind::Bool if value.is_boolean() => from_cell(cell(item, column, fields, now)),
        CellKind::Datetime => match value
            .as_str()
            .and_then(|text| DateTime::parse_from_rfc3339(text).ok())
        {
            Some(at) => Fit::Shown(DetailValue::Text(created_text(
                at.with_timezone(&Utc),
                offset,
            ))),
            None => Fit::Not,
        },
        CellKind::Enum if value.is_string() => from_cell(cell(item, column, fields, now)),
        CellKind::Tags
            if value
                .as_array()
                .is_some_and(|tags| tags.iter().all(Value::is_string)) =>
        {
            from_cell(cell(item, column, fields, now))
        }
        CellKind::Number | CellKind::Bool | CellKind::Enum | CellKind::Tags => Fit::Not,
    }
}

fn from_cell(cell: Cell) -> Fit {
    match cell {
        Cell::Empty => Fit::Nothing,
        Cell::Text(text) | Cell::Figure(text) => Fit::Shown(DetailValue::Text(text)),
        Cell::Chip { label, token } => Fit::Shown(DetailValue::Chip { label, token }),
        Cell::Chips(chips) => Fit::Shown(DetailValue::Chips(chips)),
        labeled @ Cell::Labeled { .. } => Fit::Shown(DetailValue::Text(labeled.text())),
    }
}

fn own_field(key: &str, label: &str, text: String) -> DetailFieldVm {
    DetailFieldVm {
        key: key.to_owned(),
        label: label.to_owned(),
        value: DetailValue::Text(text),
    }
}

/// What is left of what a detail's texts may draw.
struct Budget {
    chars: usize,
    lines: usize,
}

/// `text` as the detail shows a value (the module's cleaning), trimmed, and
/// cut where what is left of `budget`'s characters or its lines ends,
/// whichever ends first; it takes what it keeps from `budget`, and all of
/// it once cut. `None` when nothing of it is left to show.
fn shown_lines(text: &str, budget: &mut Budget) -> Option<String> {
    let mut cleaned = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\r' => {
                chars.next_if_eq(&'\n');
                cleaned.push('\n');
            }
            '\n' | '\u{2028}' | '\u{2029}' => cleaned.push('\n'),
            c if hidden(c) => cleaned.push(' '),
            c => cleaned.push(c),
        }
    }
    let cleaned = cleaned.trim();
    if cleaned.is_empty() {
        return None;
    }
    // Each character kept takes one from the characters, and each line
    // break kept one more line than the one the text starts on.
    let mut kept = String::new();
    let (mut kept_chars, mut lines) = (0usize, 1usize);
    let mut whole = budget.lines > 0;
    if whole {
        for c in cleaned.chars() {
            if kept_chars == budget.chars || (c == '\n' && lines == budget.lines) {
                whole = false;
                break;
            }
            lines += usize::from(c == '\n');
            kept_chars += 1;
            kept.push(c);
        }
    }
    if whole {
        budget.chars -= kept_chars;
        budget.lines -= lines;
        return Some(kept);
    }
    let total = cleaned.chars().count();
    let kept = kept.trim_end();
    let note = more_text(total - kept.chars().count());
    *budget = Budget { chars: 0, lines: 0 };
    Some(if kept.is_empty() {
        note
    } else {
        format!("{kept}\n{note}")
    })
}

/// The members of `members` that `other` takes and that have a value, as
/// one object; `None` when there are none.
fn other_members(members: &Map<String, Value>, other: impl Fn(&str) -> bool) -> Option<String> {
    let kept: Vec<(&String, &Value)> = members
        .iter()
        .filter(|(key, value)| !value.is_null() && other(key))
        .collect();
    if kept.is_empty() {
        return None;
    }
    let mut json = Json::default();
    json.object(kept.into_iter(), 0);
    Some(json.finish())
}

fn pretty(value: &Value) -> String {
    let mut json = Json::default();
    json.value(value, 0);
    json.finish()
}

/// Writes JSON as the detail draws it: two spaces to a level, kept up to
/// [`MAX_OTHER_CHARS`] characters or [`MAX_DETAIL_LINES`] lines, whichever
/// ends first, and the rest counted.
#[derive(Default)]
struct Json {
    out: String,
    kept: usize,
    /// The line breaks in `out`.
    breaks: usize,
    left: usize,
}

impl Json {
    fn push(&mut self, c: char) {
        // Once one character is not kept, none after it is.
        let fits = self.left == 0
            && self.kept < MAX_OTHER_CHARS
            && (c != '\n' || self.breaks + 1 < MAX_DETAIL_LINES);
        if fits {
            self.out.push(c);
            self.kept += 1;
            self.breaks += usize::from(c == '\n');
        } else {
            self.left += 1;
        }
    }

    fn push_str(&mut self, text: &str) {
        for c in text.chars() {
            self.push(c);
        }
    }

    fn line(&mut self, depth: usize) {
        self.push('\n');
        for _ in 0..depth {
            self.push_str("  ");
        }
    }

    /// The written text, and the line that says how much more there was.
    fn finish(self) -> String {
        if self.left == 0 {
            self.out
        } else {
            format!("{}\n{}", self.out, more_text(self.left))
        }
    }

    /// `value` as the container nested `depth` deep would hold it.
    fn value(&mut self, value: &Value, depth: usize) {
        match value {
            Value::Null => self.push_str("null"),
            Value::Bool(yes) => self.push_str(if *yes { "true" } else { "false" }),
            Value::Number(number) => self.push_str(&number.to_string()),
            Value::String(text) => self.string(text),
            Value::Array(items) if items.is_empty() => self.push_str("[]"),
            Value::Array(_) if depth >= MAX_OTHER_DEPTH => self.push_str("[…]"),
            Value::Array(items) => {
                self.push('[');
                for (i, item) in items.iter().enumerate() {
                    if i > 0 {
                        self.push(',');
                    }
                    self.line(depth + 1);
                    self.value(item, depth + 1);
                }
                self.line(depth);
                self.push(']');
            }
            Value::Object(members) if members.is_empty() => self.push_str("{}"),
            Value::Object(_) if depth >= MAX_OTHER_DEPTH => self.push_str("{…}"),
            Value::Object(members) => self.object(members.iter(), depth),
        }
    }

    fn object<'v>(&mut self, members: impl Iterator<Item = (&'v String, &'v Value)>, depth: usize) {
        self.push('{');
        for (i, (key, value)) in members.enumerate() {
            if i > 0 {
                self.push(',');
            }
            self.line(depth + 1);
            self.string(key);
            self.push_str(": ");
            self.value(value, depth + 1);
        }
        self.line(depth);
        self.push('}');
    }

    /// `text` as a JSON string, with every hidden character and every
    /// white-space character but a plain space written as `\uXXXX`.
    fn string(&mut self, text: &str) {
        self.push('"');
        for c in text.chars() {
            match c {
                '"' => self.push_str("\\\""),
                '\\' => self.push_str("\\\\"),
                '\n' => self.push_str("\\n"),
                '\r' => self.push_str("\\r"),
                '\t' => self.push_str("\\t"),
                '\u{8}' => self.push_str("\\b"),
                '\u{c}' => self.push_str("\\f"),
                c if hidden(c) || (c.is_whitespace() && c != ' ') => {
                    let mut units = [0u16; 2];
                    for unit in c.encode_utf16(&mut units) {
                        self.push_str(&format!("\\u{unit:04x}"));
                    }
                }
                c => self.push(c),
            }
        }
        self.push('"');
    }
}

/// `n` with `,` between thousands.
fn grouped(n: usize) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, digit) in digits.char_indices() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(digit);
    }
    out
}
