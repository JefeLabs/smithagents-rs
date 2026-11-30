//! What the table of a plugin's tool shows and asks the daemon for: its
//! columns ([`columns`]), the cell of each value by its type ([`cell`],
//! [`child_cells`]), the address a link cell may open ([`cell_link`]), the
//! Sort menu's entries and its button's name ([`sort_entries`],
//! [`sort_name`]), and [`TableModel`], which holds the pages read for one
//! query and says what to read next.
//!
//! Every value in a record is text a plugin controls. A cell shows it on one
//! line, cleaned as the rail cleans what a plugin says (each control
//! character, line or paragraph separator and bidirectional mark a space)
//! and cut to a bound: [`MAX_CELL_CHARS`] for a text, the rail's label bound
//! for a chip and a column's label, at most [`MAX_CHIPS`] chips. A value
//! whose JSON type is not its field's draws nothing. Nothing here panics on
//! what a plugin or the daemon sends.
//!
//! Sorting and filtering are the daemon's: the table sends its [`Query`] and
//! shows the records in the order they come. It holds at most [`MAX_ROWS`]
//! records, read [`PAGE_SIZE`] at a time, and one page of at most
//! [`CHILDREN_LIMIT`] children for each expanded row. An answer to anything
//! but the fetch the table waits for changes nothing.

use std::collections::{HashMap, HashSet};

use chrono::{DateTime, Utc};
use serde_json::{Map, Value};
use smithagents_client::PluginItemsParams;
use smithagents_core::plugin::{
    ChildrenInfo, FieldInfo, ItemsPage, ResourceItem, SortInfo, ViewInfo,
};
use smithagents_core::text::hidden;

use crate::intent_vm::age_text;
use crate::tools_vm::{shown_text, MAX_SHOWN_LABEL_CHARS, MAX_SHOWN_MESSAGE_CHARS};

/// The records a page asks for.
pub const PAGE_SIZE: u32 = 100;
/// The most records a table holds, whatever the pages say.
pub const MAX_ROWS: usize = 2_000;
/// The most children an expanded row asks for and holds: one page.
pub const CHILDREN_LIMIT: u32 = 200;
/// The most characters of a value a cell shows. It is past the 1024 bytes
/// the daemon indexes, so a value too long to sort or filter by still reads
/// as itself, and bounded so a long body is never laid out whole on one line.
/// The detail shows the whole value.
pub const MAX_CELL_CHARS: usize = 4_096;
/// The most tags a cell shows as chips; one more chip says how many are left
/// out. The daemon indexes at most as many.
pub const MAX_CHIPS: usize = 50;

/// The most rows expanded at once: expanding one more collapses the one
/// expanded longest ago. It bounds the children held, and the reads a change
/// of their resource sends at once.
pub const MAX_EXPANDED: usize = 20;

/// The most characters of a chip: the daemon's bound on a tag.
const MAX_CHIP_CHARS: usize = MAX_SHOWN_LABEL_CHARS;
const CHILDREN_HELD: usize = CHILDREN_LIMIT as usize;
const PAGE_ROWS: usize = PAGE_SIZE as usize;

pub const LOADING_TEXT: &str = "Loading…";
pub const NOTHING_YET_TEXT: &str = "Nothing listed yet.";
pub const NO_RECORDS_TEXT: &str = "No records.";
pub const NO_MATCH_TEXT: &str = "No records match these filters.";
pub const CAP_TEXT: &str = "Showing the first 2,000 records. Sort or filter to see the others.";
pub const TRY_AGAIN_LABEL: &str = "Try again";
pub const CHILDREN_NONE_TEXT: &str = "None.";
pub const CHILDREN_CAP_TEXT: &str = "Showing the first 200.";

/// Why a listing stopped when the daemon refused its page token again after
/// the table had started over from the first page.
const BAD_CURSOR_TEXT: &str = "The daemon could not continue the listing";
const RECORDS_FAILED: &str = "Could not load the records:";
const CHILDREN_FAILED: &str = "Could not load these:";

/// The token of a chip whose enum value has no tone, or one the app does not
/// know.
const MUTED: &str = "muted-foreground";

// The keys of a record's own values, which a field never takes the place of.
const TITLE: &str = "title";
const URL: &str = "url";
const UPDATED_AT: &str = "updated_at";

// ---- Columns and cells ---------------------------------------------------------

/// How a column draws its values.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CellKind {
    Text,
    Number,
    Bool,
    Datetime,
    Enum,
    Tags,
    Link,
    Ref,
}

impl CellKind {
    /// A field's type; a type this build does not know is text.
    fn of(ty: &str) -> CellKind {
        match ty {
            "number" => CellKind::Number,
            "bool" => CellKind::Bool,
            "datetime" => CellKind::Datetime,
            "enum" => CellKind::Enum,
            "tags" => CellKind::Tags,
            "link" => CellKind::Link,
            "ref" => CellKind::Ref,
            _ => CellKind::Text,
        }
    }
}

/// One column of a table.
#[derive(Debug, Clone, PartialEq)]
pub struct ColumnVm {
    /// The field key, `title`, `url` or `updated_at`, as the view names it.
    pub key: String,
    /// The header as shown: one line, at most the rail's label bound.
    pub label: String,
    pub kind: CellKind,
    pub sortable: bool,
}

impl ColumnVm {
    /// Numbers line up on the right.
    pub fn right_aligned(&self) -> bool {
        self.kind == CellKind::Number
    }
}

/// `title` (Text, "Title", sortable), `url` (Link, "URL"), `updated_at` (Datetime, "Updated", sortable),
/// else the field's label, type and `sortable`; a key with no field: Text, its key, not sortable.
///
/// A label is shown as the rail shows a plugin's words; a blank one shows
/// the key.
pub fn columns(keys: &[String], fields: &[FieldInfo]) -> Vec<ColumnVm> {
    keys.iter().map(|key| column(key, fields)).collect()
}

fn column(key: &str, fields: &[FieldInfo]) -> ColumnVm {
    let own = |label: &str, kind, sortable| ColumnVm {
        key: key.to_owned(),
        label: label.to_owned(),
        kind,
        sortable,
    };
    match key {
        TITLE => own("Title", CellKind::Text, true),
        URL => own("URL", CellKind::Link, false),
        UPDATED_AT => own("Updated", CellKind::Datetime, true),
        _ => {
            let shown_key = || shown_text(key, MAX_SHOWN_LABEL_CHARS);
            match field(fields, key) {
                Some(field) => ColumnVm {
                    key: key.to_owned(),
                    label: Some(shown_text(&field.label, MAX_SHOWN_LABEL_CHARS))
                        .filter(|label| !label.is_empty())
                        .unwrap_or_else(shown_key),
                    kind: CellKind::of(&field.ty),
                    sortable: field.sortable,
                },
                None => ColumnVm {
                    key: key.to_owned(),
                    label: shown_key(),
                    kind: CellKind::Text,
                    sortable: false,
                },
            }
        }
    }
}

/// The first field declared under `key`.
fn field<'f>(fields: &'f [FieldInfo], key: &str) -> Option<&'f FieldInfo> {
    fields.iter().find(|field| field.key == key)
}

// ---- The Sort menu -------------------------------------------------------------

/// The label of the button that opens the Sort menu, at the end of the
/// filter bar.
pub const SORT_LABEL: &str = "Sort";
/// The most sortable columns the Sort menu lists: a view has at most 16 columns
/// (`plugin-protocol/src/views.rs:18`), and the app does not count on it.
pub const MAX_SORT_COLUMNS: usize = 16;

/// The guide's words for the two ways a column sorts.
const DESCENDING: &str = "descending";
const ASCENDING: &str = "ascending";
const DIRS: [&str; 2] = ["desc", "asc"];

/// What a Sort menu entry, or a click on a header, sets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SortChoice {
    /// By the sortable column at `col` of the view's columns; `dir` is "desc" or "asc".
    Column { col: usize, dir: &'static str },
    /// The view's own sort.
    ViewSort,
}

/// One entry of the Sort menu: what choosing it sets, its text (which is
/// also its name), and whether it is the sort in effect.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SortEntryVm {
    pub choice: SortChoice,
    pub text: String,
    pub checked: bool,
}

/// The guide's word for `dir`: "asc" is ascending, and anything else
/// descending, as a manifest's sort without a direction is.
fn dir_text(dir: &str) -> &'static str {
    if dir == "asc" {
        ASCENDING
    } else {
        DESCENDING
    }
}

/// "<label>, descending" (or "ascending"), the label of `sort`'s key as
/// [`columns`] reads it.
fn sort_text(sort: &SortInfo, fields: &[FieldInfo]) -> String {
    format!(
        "{}, {}",
        column(&sort.by, fields).label,
        dir_text(&sort.dir)
    )
}

/// For each sortable column of `columns`, in the view's order (the first MAX_SORT_COLUMNS),
/// "<label>, descending" then "<label>, ascending"; then "The view's own sort (<label>,
/// descending)" (or "ascending"), the view's sort said as `sort_name` says one. Exactly one is
/// checked, the current one: the last while `sort` is `view_sort`, else the first that is
/// `sort`. No sortable column: no entry at all.
pub fn sort_entries(
    columns: &[ColumnVm],
    sort: &SortInfo,
    view_sort: &SortInfo,
    fields: &[FieldInfo],
) -> Vec<SortEntryVm> {
    let own = sort == view_sort;
    let mut checked = false;
    let mut entries: Vec<SortEntryVm> = Vec::new();
    let sortable = columns
        .iter()
        .enumerate()
        .filter(|(_, column)| column.sortable)
        .take(MAX_SORT_COLUMNS);
    for (col, column) in sortable {
        for dir in DIRS {
            let current = !own && !checked && column.key == sort.by && dir == sort.dir;
            checked |= current;
            entries.push(SortEntryVm {
                choice: SortChoice::Column { col, dir },
                text: format!("{}, {}", column.label, dir_text(dir)),
                checked: current,
            });
        }
    }
    if entries.is_empty() {
        return entries;
    }
    entries.push(SortEntryVm {
        choice: SortChoice::ViewSort,
        text: format!("The view's own sort ({})", sort_text(view_sort, fields)),
        checked: own,
    });
    entries
}

/// The Sort button's tooltip and accessible name: "Sort: <label>, descending" (or
/// "ascending"), then " (the view's own sort)" while `sort` is `view_sort`; <label> is the
/// key's label as `columns` reads it.
pub fn sort_name(sort: &SortInfo, view_sort: &SortInfo, fields: &[FieldInfo]) -> String {
    let name = format!("{SORT_LABEL}: {}", sort_text(sort, fields));
    if sort == view_sort {
        format!("{name} (the view's own sort)")
    } else {
        name
    }
}

/// What one cell draws.
#[derive(Debug, Clone, PartialEq)]
pub enum Cell {
    /// No value: nothing is drawn.
    Empty,
    Text(String),
    /// A number, right-aligned.
    Figure(String),
    /// An enum's value in its tone's token.
    Chip {
        label: String,
        token: &'static str,
    },
    /// Tags, each a chip.
    Chips(Vec<String>),
    /// A child row's value under its own column's label (Decision 6).
    Labeled {
        label: String,
        value: Box<Cell>,
    },
}

impl Cell {
    /// What a screen reader and `TableState::dump` read: chips joined with ", ",
    /// `Labeled` as "<label>: <value>", `Empty` as "".
    pub fn text(&self) -> String {
        match self {
            Cell::Empty => String::new(),
            Cell::Text(text) | Cell::Figure(text) => text.clone(),
            Cell::Chip { label, .. } => label.clone(),
            Cell::Chips(chips) => chips.join(", "),
            Cell::Labeled { label, value } => format!("{label}: {}", value.text()),
        }
    }
}

/// The cell of `item` in `column`; `fields` are its resource's (an enum's
/// labels and tones), `now` the clock an age is counted to.
///
/// An enum is a `Chip` of the value's label in its tone's token, a value not
/// listed its own text in `muted-foreground`; tags `Chips`; a number a
/// `Figure` ([`figure_text`], an integer with every digit); a bool `Yes` or
/// `No`; a datetime (RFC 3339, as the daemon reads it) and `updated_at` its
/// age; text, link, ref, `title` and `url` the text. An absent key, `null`, a
/// value of another type, a date that does not parse and a text with nothing
/// to show are `Empty`. A link's text is never something to open: ask
/// [`cell_link`].
pub fn cell(
    item: &ResourceItem,
    column: &ColumnVm,
    fields: &[FieldInfo],
    now: DateTime<Utc>,
) -> Cell {
    match column.key.as_str() {
        TITLE => text_cell(&item.title),
        URL => item.url.as_deref().map_or(Cell::Empty, text_cell),
        UPDATED_AT => item
            .updated_at
            .map_or(Cell::Empty, |at| Cell::Text(age_text(at, now))),
        key => match item.fields.get(key) {
            None | Some(Value::Null) => Cell::Empty,
            Some(value) => value_cell(value, column.kind, field(fields, key), now),
        },
    }
}

fn value_cell(
    value: &Value,
    kind: CellKind,
    field: Option<&FieldInfo>,
    now: DateTime<Utc>,
) -> Cell {
    match kind {
        CellKind::Text | CellKind::Link | CellKind::Ref => {
            value.as_str().map_or(Cell::Empty, text_cell)
        }
        CellKind::Number => number_cell(value),
        CellKind::Bool => value.as_bool().map_or(Cell::Empty, |yes| {
            Cell::Text(if yes { "Yes" } else { "No" }.to_owned())
        }),
        CellKind::Datetime => value
            .as_str()
            .and_then(|text| DateTime::parse_from_rfc3339(text).ok())
            .map_or(Cell::Empty, |at| {
                Cell::Text(age_text(at.with_timezone(&Utc), now))
            }),
        CellKind::Enum => value
            .as_str()
            .map_or(Cell::Empty, |value| enum_cell(value, field)),
        CellKind::Tags => value.as_array().map_or(Cell::Empty, |tags| tags_cell(tags)),
    }
}

/// `text` on one line, at most [`MAX_CELL_CHARS`]; `Empty` when nothing of it
/// is left.
fn text_cell(text: &str) -> Cell {
    match shown_text(text, MAX_CELL_CHARS) {
        shown if shown.is_empty() => Cell::Empty,
        shown => Cell::Text(shown),
    }
}

/// An integer with every digit (`as_f64` would round one past 2^53), any
/// other number as [`figure_text`] writes it.
fn number_cell(value: &Value) -> Cell {
    let Value::Number(number) = value else {
        return Cell::Empty;
    };
    let text = if let Some(n) = number.as_u64() {
        grouped(&n.to_string())
    } else if let Some(n) = number.as_i64() {
        format!("-{}", grouped(&n.unsigned_abs().to_string()))
    } else {
        number.as_f64().map(figure_text).unwrap_or_default()
    };
    if text.is_empty() {
        Cell::Empty
    } else {
        Cell::Figure(text)
    }
}

fn enum_cell(value: &str, field: Option<&FieldInfo>) -> Cell {
    let known = field.and_then(|field| field.values.iter().find(|known| known.value == value));
    let label = known
        .map(|known| shown_text(&known.label, MAX_CHIP_CHARS))
        .filter(|label| !label.is_empty())
        .unwrap_or_else(|| shown_text(value, MAX_CHIP_CHARS));
    if label.is_empty() {
        return Cell::Empty;
    }
    let token = known.map_or(MUTED, |known| tone_token(known.tone.as_deref()));
    Cell::Chip { label, token }
}

/// The strings of `tags` with something to show, each at most
/// [`MAX_CHIP_CHARS`]: the first [`MAX_CHIPS`], then `and <n> more` when
/// there are others. Anything but a string is left out. The others are
/// counted without being cleaned: a tag counts when it holds a character
/// that is neither hidden nor white space.
fn tags_cell(tags: &[Value]) -> Cell {
    let mut strings = tags.iter().filter_map(Value::as_str);
    let mut chips: Vec<String> = strings
        .by_ref()
        .map(|tag| shown_text(tag, MAX_CHIP_CHARS))
        .filter(|tag| !tag.is_empty())
        .take(MAX_CHIPS)
        .collect();
    let left = strings
        .filter(|tag| tag.chars().any(|c| !hidden(c) && !c.is_whitespace()))
        .count();
    if left > 0 {
        chips.push(format!("and {} more", grouped(&left.to_string())));
    }
    if chips.is_empty() {
        Cell::Empty
    } else {
        Cell::Chips(chips)
    }
}

/// A child row's cells in `slots` slots (Decision 6).
///
/// `slots` is the parent's column count. The child's first column is in the
/// first slot as it is, each other as `<Label>: <value>` in the next slot, and
/// the columns past the last slot are joined into it with ` · ` (a column with
/// no value is left out of the join and leaves its own slot empty). Always
/// exactly `slots` cells, each as [`child_cell`] builds it.
pub fn child_cells(
    child: &ResourceItem,
    columns: &[ColumnVm],
    fields: &[FieldInfo],
    slots: usize,
    now: DateTime<Utc>,
) -> Vec<Cell> {
    (0..slots)
        .map(|slot| child_cell(child, columns, fields, slots, slot, now))
        .collect()
}

/// The cell in slot `slot` of a child row of `slots` slots, built from the
/// child's columns that slot holds and no other ([`child_cells`]); `Empty`
/// past the last slot.
pub fn child_cell(
    child: &ResourceItem,
    columns: &[ColumnVm],
    fields: &[FieldInfo],
    slots: usize,
    slot: usize,
    now: DateTime<Utc>,
) -> Cell {
    let part = |i: usize, column: &ColumnVm| {
        let value = cell(child, column, fields, now);
        if i == 0 || value == Cell::Empty {
            value
        } else {
            Cell::Labeled {
                label: column.label.clone(),
                value: Box::new(value),
            }
        }
    };
    if slot >= slots {
        return Cell::Empty;
    }
    if slot + 1 < slots {
        return columns
            .get(slot)
            .map_or(Cell::Empty, |column| part(slot, column));
    }
    let mut rest: Vec<Cell> = columns
        .iter()
        .enumerate()
        .skip(slot)
        .map(|(i, column)| part(i, column))
        .filter(|part| *part != Cell::Empty)
        .collect();
    if rest.len() > 1 {
        let joined = rest.iter().map(Cell::text).collect::<Vec<_>>().join(" · ");
        Cell::Text(shown_text(&joined, MAX_CELL_CHARS))
    } else {
        rest.pop().unwrap_or(Cell::Empty)
    }
}

/// `ok` → `status-ok`, `warn` → `status-warn`, `error` → `status-error`,
/// `info` → `status-info`; `neutral`, none or any other → `muted-foreground`.
pub fn tone_token(tone: Option<&str>) -> &'static str {
    match tone {
        Some("ok") => "status-ok",
        Some("warn") => "status-warn",
        Some("error") => "status-error",
        Some("info") => "status-info",
        _ => MUTED,
    }
}

/// `n` with `,` between thousands and at most two decimals, trailing zeros
/// dropped (`1,234`, `2.5`, `0.33`, `-3`); a value that rounds to zero is
/// `0`, never `-0`. NaN and the infinities, which JSON cannot hold, are "".
/// The longest, `f64::MAX`, is 411 characters.
pub fn figure_text(n: f64) -> String {
    if !n.is_finite() {
        return String::new();
    }
    let fixed = format!("{:.2}", n.abs());
    let (whole, fraction) = fixed.split_once('.').unwrap_or((fixed.as_str(), ""));
    let fraction = fraction.trim_end_matches('0');
    let zero = fraction.is_empty() && whole.bytes().all(|digit| digit == b'0');
    let sign = if n.is_sign_negative() && !zero {
        "-"
    } else {
        ""
    };
    let mut text = format!("{sign}{}", grouped(whole));
    if !fraction.is_empty() {
        text.push('.');
        text.push_str(fraction);
    }
    text
}

/// ASCII `digits` with `,` between thousands.
fn grouped(digits: &str) -> String {
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, digit) in digits.char_indices() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

// ---- Links ---------------------------------------------------------------------

/// The address a link cell opens: its value when [`web_address`] says it is
/// one. `None` for a column that is not a link (a text that holds an address
/// is not one), for no value, and for anything [`web_address`] refuses. The
/// views make a cell clickable only through this.
pub fn cell_link(item: &ResourceItem, column: &ColumnVm) -> Option<String> {
    if column.kind != CellKind::Link {
        return None;
    }
    let text = match column.key.as_str() {
        URL => item.url.as_deref()?,
        TITLE | UPDATED_AT => return None,
        key => item.fields.get(key)?.as_str()?,
    };
    web_address(text)
}

/// The address a link cell opens, which is `text` itself: what opens is the
/// very string the cell shows, and `web_address` returns nothing else.
///
/// `text` comes from a plugin, so it opens only when it is an absolute
/// `http://` or `https://` address (in any case) with a host and without a
/// user or a password, shown in a cell exactly as it is (at most
/// [`MAX_CELL_CHARS`], no space, control, line break or bidirectional mark),
/// without a backslash (which the parser would read as a slash), and whose
/// authority the URL parser reads as written, ignoring ASCII case. That last
/// rule refuses every host the parser would turn into another one before
/// opening it: a look-alike letter it would write in punycode, an encoded or
/// ideographic dot, a missing host it would take from the path, a number it
/// would read as an address, and a default or empty port it would drop. A
/// host the plugin writes in punycode itself is read as written, so it
/// opens. `javascript:`, `file:`, `data:`, any other scheme, a relative path
/// and anything that does not parse open nothing.
pub fn web_address(text: &str) -> Option<String> {
    let (scheme, rest) = text.split_once("://")?;
    let web_scheme = scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https");
    let shown_as_it_is = text.chars().count() <= MAX_CELL_CHARS
        && !text.chars().any(|c| c.is_whitespace() || c == '\\')
        && shown_text(text, MAX_CELL_CHARS) == text;
    if !web_scheme || !shown_as_it_is {
        return None;
    }
    let url = url::Url::parse(text).ok()?;
    let host = url.host_str().filter(|host| !host.is_empty())?;
    let read = match url.port() {
        Some(port) => format!("{host}:{port}"),
        None => host.to_owned(),
    };
    // What the authority is as written: up to the path, query or fragment.
    let written = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let opens = matches!(url.scheme(), "http" | "https")
        && url.username().is_empty()
        && url.password().is_none()
        && written.eq_ignore_ascii_case(&read);
    opens.then(|| text.to_owned())
}

// ---- The table -----------------------------------------------------------------

/// What a table asks for: the view's resource in this sort, under this
/// filter. A person's choices change it (Task 7); the daemon applies it.
#[derive(Debug, Clone, PartialEq)]
pub struct Query {
    pub sort: SortInfo,
    pub filter: Map<String, Value>,
}

/// What a fetch reads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FetchTarget {
    /// A page of the table's own records.
    Rows,
    /// The children of the record with this id.
    Children { parent: String },
}

/// One read the view sends with `plugin_items(plugin, resource, params)`
/// and whose answer it gives back to [`TableModel::answer`].
#[derive(Debug, Clone, PartialEq)]
pub struct Fetch {
    pub target: FetchTarget,
    /// The query it was asked for; an answer of an older one is dropped.
    pub generation: u64,
    pub resource: String,
    pub params: PluginItemsParams,
}

/// Why a fetch has no page.
#[derive(Debug, Clone, PartialEq)]
pub enum FetchFailure {
    /// The daemon's `bad_cursor`: the page token is not one of this query.
    BadCursor,
    /// Anything else, as a sentence to show.
    Other(String),
}

/// One row of the table as drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowRef {
    /// [`TableModel::records`]`[i]`.
    Record(usize),
    /// [`TableModel::child`]`(parent, index)`.
    Child { parent: usize, index: usize },
    /// [`TableModel::child_note`]`(parent)`, under the children.
    ChildNote { parent: usize },
}

/// The records read for one query, the pages still to read, and the children
/// of each expanded row.
///
/// At most one read of the rows is in flight: a first page, the next page
/// (added as it comes) or a refresh (read aside and swapped in at its end).
/// An answer counts only when it is for the read the table waits for, of the
/// current generation; a sort or filter change starts a new generation and
/// drops the rows.
///
/// What stops a daemon's answers from making work for ever: at most
/// [`MAX_ROWS`] records are held, and records past them are dropped as they
/// come; a record is held once; a page that adds no record, or that gives
/// back the token it was asked with, ends the listing; the next page is read
/// only when the view asks ([`more`](Self::more)), one at a time; a refresh
/// reads at most one page more than the records it reads back need; a
/// `bad_cursor` starts over from the first page once in a generation and is
/// a failure after that; a failure reads nothing more until a change or a
/// retry. Children are held for at most [`MAX_EXPANDED`] expanded rows, one
/// page of at most [`CHILDREN_LIMIT`] each, and are dropped with their row.
#[derive(Debug, Clone)]
pub struct TableModel {
    resource: String,
    /// The view's own sort, which [`reset_sort`](Self::reset_sort) returns
    /// to.
    view_sort: SortInfo,
    child_view: Option<ChildrenInfo>,
    query: Query,
    generation: u64,
    rows: Held,
    /// The token to read on with; `None` at the end.
    next: Option<String>,
    /// Records were left out at the cap.
    cut: bool,
    /// A page of this generation has been taken.
    loaded: bool,
    /// Why the last read of the rows failed, as the daemon or the link said
    /// it.
    failure: Option<String>,
    reading: Reading,
    /// A change came while a read was in flight: refresh after it.
    refresh_again: bool,
    /// A `bad_cursor` has started this generation over once.
    bad_cursor_restarted: bool,
    /// By the id of each expanded record, at most [`MAX_EXPANDED`].
    children: HashMap<String, Children>,
    /// Counts expansions, so the one made longest ago is known.
    expansions: u64,
}

/// The read of the rows in flight.
#[derive(Debug, Clone)]
enum Reading {
    Idle,
    /// The first page, or the next one: added to the records as it comes.
    Page(Fetch),
    /// A refresh: what it has read so far, kept aside until its last page,
    /// which comes once it holds `want` records, at the end, or after
    /// [`refresh_pages`]`(want)` pages.
    Refresh {
        fetch: Fetch,
        read: Held,
        want: usize,
        pages: usize,
    },
}

/// Records with their ids: each held once, at most [`MAX_ROWS`].
#[derive(Debug, Clone, Default)]
struct Held {
    items: Vec<ResourceItem>,
    ids: HashSet<String>,
}

impl Held {
    /// Adds the records not held yet, to [`MAX_ROWS`]: how many it added, and
    /// whether it left any out at the cap.
    fn add(&mut self, items: Vec<ResourceItem>) -> (usize, bool) {
        let mut added = 0;
        for item in items {
            if self.ids.contains(&item.id) {
                continue;
            }
            if self.items.len() >= MAX_ROWS {
                return (added, true);
            }
            self.ids.insert(item.id.clone());
            self.items.push(item);
            added += 1;
        }
        (added, false)
    }
}

/// An expanded row's children.
#[derive(Debug, Clone)]
struct Children {
    /// When it was expanded, by [`TableModel::expansions`].
    since: u64,
    /// The read in flight.
    asking: Option<Fetch>,
    /// A change came while it was in flight: read once more after it.
    again: bool,
    /// The last answer: the page, or why it failed while none was held.
    held: Option<Result<Kids, String>>,
}

#[derive(Debug, Clone)]
struct Kids {
    items: Vec<ResourceItem>,
    /// There are more than were held.
    more: bool,
}

impl Children {
    fn note(&self) -> Option<String> {
        match &self.held {
            None => Some(LOADING_TEXT.to_owned()),
            Some(Ok(kids)) if kids.items.is_empty() => Some(CHILDREN_NONE_TEXT.to_owned()),
            Some(Ok(kids)) if kids.more => Some(CHILDREN_CAP_TEXT.to_owned()),
            Some(Ok(_)) => None,
            Some(Err(reason)) => Some(failure_text(CHILDREN_FAILED, reason)),
        }
    }
}

impl TableModel {
    /// The view's sort and preset, and the first page to ask for.
    pub fn new(view: &ViewInfo) -> (TableModel, Fetch) {
        // The daemon checked the preset; anything but an object is no filter.
        let filter = match &view.filter {
            Some(Value::Object(preset)) => preset.clone(),
            _ => Map::new(),
        };
        let mut table = TableModel {
            resource: view.resource.clone(),
            view_sort: view.sort.clone(),
            child_view: view.children.clone(),
            query: Query {
                sort: view.sort.clone(),
                filter,
            },
            generation: 0,
            rows: Held::default(),
            next: None,
            cut: false,
            loaded: false,
            failure: None,
            reading: Reading::Idle,
            refresh_again: false,
            bad_cursor_restarted: false,
            children: HashMap::new(),
            expansions: 0,
        };
        let first = table.start_over();
        (table, first)
    }

    pub fn query(&self) -> &Query {
        &self.query
    }

    pub fn records(&self) -> &[ResourceItem] {
        &self.rows.items
    }

    /// Records, and under each expanded one its children or its note, in drawing order.
    pub fn rows(&self) -> Vec<RowRef> {
        let mut rows = Vec::with_capacity(self.rows.items.len());
        for (parent, record) in self.rows.items.iter().enumerate() {
            rows.push(RowRef::Record(parent));
            let Some(children) = self.children.get(&record.id) else {
                continue;
            };
            if let Some(Ok(kids)) = &children.held {
                rows.extend((0..kids.items.len()).map(|index| RowRef::Child { parent, index }));
            }
            if children.note().is_some() {
                rows.push(RowRef::ChildNote { parent });
            }
        }
        rows
    }

    pub fn child(&self, parent: usize, index: usize) -> Option<&ResourceItem> {
        match &self.children_of(parent)?.held {
            Some(Ok(kids)) => kids.items.get(index),
            _ => None,
        }
    }

    /// What is said under an expanded row's children: `Loading…`, `None.`,
    /// `Showing the first 200.` or why they could not be read.
    pub fn child_note(&self, parent: usize) -> Option<String> {
        self.children_of(parent)?.note()
    }

    pub fn expanded(&self, parent: usize) -> bool {
        self.children_of(parent).is_some()
    }

    fn children_of(&self, parent: usize) -> Option<&Children> {
        self.children.get(&self.rows.items.get(parent)?.id)
    }

    /// Expands (asking for its children) or collapses record `parent`.
    ///
    /// `None` too for a record that is not held and in a view without
    /// children. Expansion is kept by the record's id, so a refresh keeps it.
    /// At most [`MAX_EXPANDED`] rows are expanded: expanding one more
    /// collapses the one expanded longest ago, and its children go.
    pub fn toggle(&mut self, parent: usize) -> Option<Fetch> {
        let id = self.rows.items.get(parent)?.id.clone();
        if self.children.remove(&id).is_some() {
            return None;
        }
        let fetch = children_fetch(self.generation, self.child_view.as_ref()?, &id);
        if self.children.len() >= MAX_EXPANDED {
            let oldest = self
                .children
                .iter()
                .min_by_key(|(_, children)| children.since)
                .map(|(id, _)| id.clone());
            if let Some(oldest) = oldest {
                self.children.remove(&oldest);
            }
        }
        self.expansions = self.expansions.wrapping_add(1);
        self.children.insert(
            id,
            Children {
                since: self.expansions,
                asking: Some(fetch.clone()),
                again: false,
                held: None,
            },
        );
        Some(fetch)
    }

    /// Sorts by `by` in `dir` (`asc` or `desc`), from the first page.
    pub fn sort_by(&mut self, by: &str, dir: &str) -> Fetch {
        self.query.sort = SortInfo {
            by: by.to_owned(),
            dir: dir.to_owned(),
        };
        self.start_over()
    }

    /// Back to the view's sort.
    pub fn reset_sort(&mut self) -> Fetch {
        self.query.sort = self.view_sort.clone();
        self.start_over()
    }

    /// Lists under `filter`, from the first page. An empty one sends none.
    pub fn set_filter(&mut self, filter: Map<String, Value>) -> Fetch {
        self.query.filter = filter;
        self.start_over()
    }

    /// The next page; None while one is in flight, during a refresh, at the end or at MAX_ROWS.
    ///
    /// None too after a failure, so that scrolling never asks again what
    /// just failed.
    pub fn more(&mut self) -> Option<Fetch> {
        if !self.has_more() || !matches!(self.reading, Reading::Idle) {
            return None;
        }
        let fetch = self.rows_fetch(self.next.clone());
        self.reading = Reading::Page(fetch.clone());
        Some(fetch)
    }

    /// There is a next page to read: a token, room under [`MAX_ROWS`], and no
    /// failure.
    pub fn has_more(&self) -> bool {
        self.loaded
            && self.failure.is_none()
            && self.next.is_some()
            && self.rows.items.len() < MAX_ROWS
    }

    /// The last read of the rows failed: [`note`](Self::note) says why, with
    /// the rows still shown or with none, and [`retry`](Self::retry) reads
    /// again. The view offers `Try again` exactly then.
    pub fn failed(&self) -> bool {
        self.failure.is_some()
    }

    /// The table holds [`MAX_ROWS`] records and the daemon has others.
    pub fn at_cap(&self) -> bool {
        self.rows.items.len() >= MAX_ROWS && (self.next.is_some() || self.cut)
    }

    /// The revisions moved: a refresh of the rows, and of each expanded row's children.
    ///
    /// A change while a read of the same is in flight returns nothing for it
    /// and reads once more after that read.
    pub fn changed(&mut self, rows: bool, children: bool) -> Vec<Fetch> {
        let mut fetches = Vec::new();
        if rows {
            if matches!(self.reading, Reading::Idle) {
                fetches.push(self.start_refresh());
            } else {
                self.refresh_again = true;
            }
        }
        if let (true, Some(child_view)) = (children, &self.child_view) {
            for record in &self.rows.items {
                let Some(state) = self.children.get_mut(&record.id) else {
                    continue;
                };
                if state.asking.is_some() {
                    state.again = true;
                } else {
                    let fetch = children_fetch(self.generation, child_view, &record.id);
                    state.asking = Some(fetch.clone());
                    fetches.push(fetch);
                }
            }
        }
        fetches
    }

    /// Takes an answer; returns what to ask for next (a refresh's next page, or the
    /// refresh a `BadCursor` starts). An answer of an older generation, or for a parent no
    /// longer listed, changes nothing and returns None.
    ///
    /// Nor does an answer to a fetch the table is not waiting for: one it
    /// did not ask, or answered already.
    pub fn answer(
        &mut self,
        fetch: &Fetch,
        page: Result<ItemsPage, FetchFailure>,
    ) -> Option<Fetch> {
        if fetch.generation != self.generation {
            return None;
        }
        match &fetch.target {
            FetchTarget::Rows => self.answer_rows(fetch, page),
            FetchTarget::Children { parent } => self.answer_children(fetch, parent, page),
        }
    }

    /// After a failure: the first page again.
    ///
    /// With rows held it clears the failure and refreshes them: the rows stay
    /// shown, as many are read back and swapped in at the end, and the
    /// listing then reads on. A read in flight is no longer waited for. With
    /// no row held it starts the query over. Either way it gives the query
    /// back its one start over after a `bad_cursor`: a person asked.
    pub fn retry(&mut self) -> Fetch {
        if self.rows.items.is_empty() {
            return self.start_over();
        }
        self.failure = None;
        self.bad_cursor_restarted = false;
        self.start_refresh()
    }

    /// The table's line: loading, empty (by `synced_once` and the filter), failed, or the cap.
    ///
    /// `synced_once` says the resource has synced at least once. A failure
    /// is said with the rows still shown too, until a read succeeds.
    pub fn note(&self, synced_once: bool) -> Option<String> {
        if let Some(reason) = &self.failure {
            return Some(failure_text(RECORDS_FAILED, reason));
        }
        if !self.loaded {
            return Some(LOADING_TEXT.to_owned());
        }
        if self.rows.items.is_empty() {
            let text = if !synced_once {
                NOTHING_YET_TEXT
            } else if self.query.filter.is_empty() {
                NO_RECORDS_TEXT
            } else {
                NO_MATCH_TEXT
            };
            return Some(text.to_owned());
        }
        self.at_cap().then(|| CAP_TEXT.to_owned())
    }

    fn answer_rows(
        &mut self,
        fetch: &Fetch,
        page: Result<ItemsPage, FetchFailure>,
    ) -> Option<Fetch> {
        let waited = match &self.reading {
            Reading::Page(asked) | Reading::Refresh { fetch: asked, .. } => asked == fetch,
            Reading::Idle => false,
        };
        if !waited {
            return None;
        }
        let reading = std::mem::replace(&mut self.reading, Reading::Idle);
        let page = match page {
            Ok(page) => page,
            Err(failure) => return self.rows_failed(failure),
        };
        match reading {
            Reading::Page(asked) => {
                let (added, cut) = self.rows.add(page.items);
                self.next = next_token(&asked, page.next, added);
                self.cut |= cut;
            }
            Reading::Refresh {
                fetch: asked,
                mut read,
                want,
                pages,
            } => {
                let (added, cut) = read.add(page.items);
                let next = next_token(&asked, page.next, added);
                let pages = pages.saturating_add(1);
                let reads_on = read.items.len() < want && pages < refresh_pages(want);
                if let Some(after) = next.clone().filter(|_| reads_on) {
                    let fetch = self.rows_fetch(Some(after));
                    self.reading = Reading::Refresh {
                        fetch: fetch.clone(),
                        read,
                        want,
                        pages,
                    };
                    return Some(fetch);
                }
                self.rows = read;
                self.next = next;
                self.cut = cut;
                let held = &self.rows.ids;
                self.children.retain(|id, _| held.contains(id));
            }
            Reading::Idle => return None,
        }
        self.loaded = true;
        self.failure = None;
        if std::mem::take(&mut self.refresh_again) {
            return Some(self.start_refresh());
        }
        None
    }

    /// A read of the rows failed; nothing is in flight. The rows held stay,
    /// and so does a change that came during the read: the next read to
    /// succeed refreshes once more.
    fn rows_failed(&mut self, failure: FetchFailure) -> Option<Fetch> {
        let reason = match failure {
            FetchFailure::BadCursor if !self.bad_cursor_restarted => {
                self.bad_cursor_restarted = true;
                return Some(self.start_refresh());
            }
            FetchFailure::BadCursor => BAD_CURSOR_TEXT.to_owned(),
            FetchFailure::Other(reason) => reason,
        };
        self.failure = Some(reason);
        None
    }

    fn answer_children(
        &mut self,
        fetch: &Fetch,
        parent: &str,
        page: Result<ItemsPage, FetchFailure>,
    ) -> Option<Fetch> {
        let state = self.children.get_mut(parent)?;
        if state.asking.as_ref() != Some(fetch) {
            return None;
        }
        state.asking = None;
        match page {
            Ok(page) => {
                let mut items = page.items;
                let more = page.next.is_some() || items.len() > CHILDREN_HELD;
                items.truncate(CHILDREN_HELD);
                state.held = Some(Ok(Kids { items, more }));
            }
            // A failed read again keeps the children shown.
            Err(_) if matches!(state.held, Some(Ok(_))) => {}
            Err(failure) => {
                state.held = Some(Err(match failure {
                    FetchFailure::BadCursor => BAD_CURSOR_TEXT.to_owned(),
                    FetchFailure::Other(reason) => reason,
                }));
            }
        }
        if !std::mem::take(&mut state.again) {
            return None;
        }
        let fetch = children_fetch(self.generation, self.child_view.as_ref()?, parent);
        state.asking = Some(fetch.clone());
        Some(fetch)
    }

    /// Starts the query over in a new generation: no rows, no children, the
    /// first page in flight.
    fn start_over(&mut self) -> Fetch {
        self.generation = self.generation.wrapping_add(1);
        self.rows = Held::default();
        self.next = None;
        self.cut = false;
        self.loaded = false;
        self.failure = None;
        self.refresh_again = false;
        self.bad_cursor_restarted = false;
        self.children.clear();
        let fetch = self.rows_fetch(None);
        self.reading = Reading::Page(fetch.clone());
        fetch
    }

    /// Reads the query again from its first page until it holds as many
    /// records as are held now, or to its end; nothing must be in flight.
    fn start_refresh(&mut self) -> Fetch {
        let fetch = self.rows_fetch(None);
        self.reading = Reading::Refresh {
            fetch: fetch.clone(),
            read: Held::default(),
            want: self.rows.items.len(),
            pages: 0,
        };
        fetch
    }

    fn rows_fetch(&self, after: Option<String>) -> Fetch {
        Fetch {
            target: FetchTarget::Rows,
            generation: self.generation,
            resource: self.resource.clone(),
            params: PluginItemsParams {
                limit: Some(PAGE_SIZE),
                after,
                sort: Some(sort_param(&self.query.sort)),
                filter: (!self.query.filter.is_empty())
                    .then(|| Value::Object(self.query.filter.clone())),
                ..PluginItemsParams::default()
            },
        }
    }
}

fn children_fetch(generation: u64, child_view: &ChildrenInfo, parent: &str) -> Fetch {
    Fetch {
        target: FetchTarget::Children {
            parent: parent.to_owned(),
        },
        generation,
        resource: child_view.resource.clone(),
        params: PluginItemsParams {
            limit: Some(CHILDREN_LIMIT),
            sort: child_view.sort.as_ref().map(sort_param),
            parent: Some(parent.to_owned()),
            ..PluginItemsParams::default()
        },
    }
}

/// The most pages a refresh reads to read back `want` records: as many as
/// full pages need, and one more for records that moved between pages.
fn refresh_pages(want: usize) -> usize {
    want.div_ceil(PAGE_ROWS).saturating_add(1)
}

/// `<by>:<dir>`, as the daemon reads a sort.
fn sort_param(sort: &SortInfo) -> String {
    format!("{}:{}", sort.by, sort.dir)
}

/// The token to read on with after a page that added `added` records. None
/// at the end, and when the page added nothing or gave back the token it was
/// asked with: either would read the same page for ever.
fn next_token(asked: &Fetch, next: Option<String>, added: usize) -> Option<String> {
    next.filter(|token| added > 0 && asked.params.after.as_ref() != Some(token))
}

/// `<lead> <reason>`, the reason on one line and cut.
fn failure_text(lead: &str, reason: &str) -> String {
    let text = format!("{lead} {}", shown_text(reason, MAX_SHOWN_MESSAGE_CHARS));
    text.trim_end().to_owned()
}
