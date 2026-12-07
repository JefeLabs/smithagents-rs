//! Plugin configuration, sync state, batched page writes, and resource item queries.

use std::collections::{BTreeSet, HashMap, HashSet};

use chrono::{DateTime, TimeDelta, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use smithagents_core::plugin::{ItemsPage, ResourceItem};
use smithagents_plugin_protocol::{
    unix_secs, Condition, FieldType, Filter, IndexValue, Item, Manifest, ResourceDecl, SortDir,
    Span, SyncPage,
};
use sqlx::sqlite::{SqliteConnection, SqliteRow};
use sqlx::{QueryBuilder, Row, Sqlite};

use super::{corrupt, opt_ts, parse_ts, ts, Store, StoreError};

/// Plugin settings kept for one plugin.
#[derive(Debug, Clone, PartialEq)]
pub struct PluginConfig {
    pub enabled: bool,
    pub settings: serde_json::Value,
}

/// Where one resource's sync stands. The default is "never ran".
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SyncState {
    pub cursor: Option<String>,
    pub last_run_at: Option<DateTime<Utc>>,
    pub last_ok_at: Option<DateTime<Utc>>,
    pub last_error: Option<String>,
    pub next_due_at: Option<DateTime<Utc>>,
    pub failures: u32,
    /// The listing the cursor is part of while one spans pages and runs;
    /// the plugin manager stamps that listing's items with it.
    pub listing_id: Option<String>,
    /// With `listing_id`: that listing began with no cursor, so it saw every
    /// page. Without: the last listing ended, so the next one starts at the
    /// beginning. False when not known.
    pub listing_from_start: bool,
    /// The fingerprint of the field declarations the resource was last
    /// restarted for or last recorded ([`Store::restart_listing`] and
    /// [`Store::record_schema`] write it; no listing does); `None` when none
    /// was recorded.
    pub schema: Option<String>,
}

/// What a page, or the sweep after a complete listing, changed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Applied {
    /// Rows of the resource itself that changed.
    pub upserted: u32,
    /// Rows of the resource itself that were removed.
    pub deleted: u32,
    /// The other resources a cascade removed rows of, sorted and each once:
    /// each one's listing was restarted.
    pub restarted: Vec<String>,
}

const MAX_ITEMS_LIMIT: u32 = 200;

/// Items [`Store::rebuild_values`] rewrites per transaction.
const REBUILD_BATCH: u32 = 500;

/// The most values one statement may bind: `SQLITE_MAX_VARIABLE_NUMBER`
/// in SQLite 3.32 and later, which the bundled SQLite is.
const MAX_BOUND_VALUES: usize = 32_766;

/// The value rows one insert writes, at eight bound values each.
const VALUE_ROWS_PER_INSERT: usize = MAX_BOUND_VALUES / 8;

/// The item rows one upsert writes, at ten bound values each.
const ITEM_ROWS_PER_INSERT: usize = MAX_BOUND_VALUES / 10;

/// What a listing of one resource asks for. It always names a sort: which
/// sort a listing that names none gets is the caller's to say
/// (`SortDecl::default` of the plugin contract).
#[derive(Debug, Clone, Copy)]
pub struct ItemsQuery<'a> {
    /// Clamped to 1 to 200.
    pub limit: u32,
    /// The `next` token of an earlier page of the same query.
    pub after: Option<&'a str>,
    /// Text the title holds, ignoring case. Empty is no search.
    pub q: Option<&'a str>,
    /// `title`, `updated_at` or a sortable field, and which way.
    pub sort: (&'a str, SortDir),
    /// Parsed against the resource that is listed.
    pub filter: Option<&'a Filter>,
    /// A record id: only the records whose parent field names it.
    pub parent: Option<&'a str>,
}

/// The two members of every item that sort without a declaration;
/// `updated_at` also filters.
const TITLE: &str = "title";
const UPDATED_AT: &str = "updated_at";

// The reasons of `StoreError::BadQuery`. None quotes the request.
const NOT_SORTABLE: &str = "the sort is not title, updated_at or a sortable field";
const NOT_FILTERABLE: &str = "a condition names a field that is not filterable";
const UNFIT_CONDITION: &str = "a condition does not fit its field's type";
const NO_PARENT: &str = "the resource has no parent field";
const TOO_MANY_IDS: &str = "more than 500 ids asked about at once";

/// The most ids [`Store::matching_among`] is asked about at once.
const MAX_IDS: usize = 500;

/// What a listing is ordered by.
#[derive(Debug, Clone, Copy)]
enum SortBy<'d> {
    Title,
    Updated,
    /// A declared number, bool or datetime: its value row's `num`.
    Num(&'d str),
    /// A declared text, enum, link or ref: its value row's `text_fold`.
    Text(&'d str),
}

impl<'d> SortBy<'d> {
    /// `key` as `decl` sorts it. The field key it keeps is the manifest's.
    fn of(decl: &'d ResourceDecl, key: &str) -> Result<SortBy<'d>, StoreError> {
        match key {
            TITLE => return Ok(SortBy::Title),
            UPDATED_AT => return Ok(SortBy::Updated),
            _ => {}
        }
        let field = decl
            .field(key)
            .filter(|f| f.sortable)
            .ok_or(StoreError::BadQuery(NOT_SORTABLE))?;
        match field.ty {
            FieldType::Number | FieldType::Bool | FieldType::Datetime => {
                Ok(SortBy::Num(&field.key))
            }
            FieldType::Text | FieldType::Enum | FieldType::Link | FieldType::Ref => {
                Ok(SortBy::Text(&field.key))
            }
            // `tags` (a manifest that sorts one is refused), or a type this
            // build does not know.
            _ => Err(StoreError::BadQuery(NOT_SORTABLE)),
        }
    }

    /// The sort as a page token names it.
    fn key(self) -> &'d str {
        match self {
            SortBy::Title => TITLE,
            SortBy::Updated => UPDATED_AT,
            SortBy::Num(key) | SortBy::Text(key) => key,
        }
    }

    /// The declared field whose value row the listing joins as `s`.
    fn field(self) -> Option<&'d str> {
        match self {
            SortBy::Num(key) | SortBy::Text(key) => Some(key),
            SortBy::Title | SortBy::Updated => None,
        }
    }

    /// The sort value in the listing's statement, where `i` is the item.
    fn column(self) -> &'static str {
        match self {
            SortBy::Title => "i.title",
            SortBy::Updated => "i.source_updated_at",
            SortBy::Num(_) => "s.num",
            SortBy::Text(_) => "s.text_fold",
        }
    }

    /// [`SortBy::column`] as it compares: a title ignores case, as its
    /// index does.
    fn compared(self) -> &'static str {
        match self {
            SortBy::Title => "i.title COLLATE NOCASE",
            SortBy::Updated | SortBy::Num(_) | SortBy::Text(_) => self.column(),
        }
    }

    /// The same for the page's own rows, `p`, which hold the sort value as
    /// `sort_value`.
    fn page_compared(self) -> &'static str {
        match self {
            SortBy::Title => "p.sort_value COLLATE NOCASE",
            SortBy::Updated | SortBy::Num(_) | SortBy::Text(_) => "p.sort_value",
        }
    }
}

/// What a page token belongs to: two queries with the same key list the
/// same items in the same order.
#[derive(Debug, Serialize)]
struct PageKey<'a> {
    plugin: &'a str,
    resource: &'a str,
    sort: &'a str,
    dir: SortDir,
    /// [`Filter::canonical`]; `None` for no filter or an empty one.
    filter: Option<String>,
    parent: Option<&'a str>,
    /// `None` for no search or an empty one.
    q: Option<&'a str>,
}

impl PageKey<'_> {
    /// The hex of the SHA-256 of the key as JSON, which a page token holds
    /// in place of the key: a filter can be kilobytes long. The JSON is of
    /// a struct, whose members are written in the order they are declared,
    /// so the text, and the digest, are the same in every build.
    fn digest(&self) -> Result<String, StoreError> {
        let json = serde_json::to_vec(self).map_err(corrupt)?;
        Ok(hex(&Sha256::digest(&json)))
    }
}

/// A sort value as a page token keeps it: as the listing compares it.
#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum SortValue {
    Text(String),
    /// An `f64`'s bits: JSON does not give every `f64` back exactly.
    Num(u64),
}

/// The opaque `next` token is hex of this as JSON. One made before sorts
/// and filters (`[updated_at, id]`) does not hold the digest of any key.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct PageToken {
    /// [`PageKey::digest`] of the query the token was made for.
    key: String,
    /// The last row's sort value; `None` when it has none.
    last: Option<SortValue>,
    /// The last row's id.
    id: String,
}

/// The `next` token of the query whose key has the digest `key`, after the
/// row `id` with the sort value `last`.
fn encode_token(key: String, last: Option<SortValue>, id: String) -> Result<String, StoreError> {
    let json = serde_json::to_vec(&PageToken { key, last, id }).map_err(corrupt)?;
    Ok(hex(&json))
}

/// Parses a token from a client for the query whose key has the digest
/// `key`, sorted by `by`: the last row's sort value and id. Anything that
/// is not what `encode_token` makes for this query, including a value of a
/// kind `by` does not compare or a timestamp that does not parse, is
/// `BadCursor`.
fn decode_token(
    token: &str,
    key: &str,
    by: SortBy<'_>,
) -> Result<(Option<SortValue>, String), StoreError> {
    let bytes = unhex(token).ok_or(StoreError::BadCursor)?;
    let token: PageToken = serde_json::from_slice(&bytes).map_err(|_| StoreError::BadCursor)?;
    if token.key != key {
        return Err(StoreError::BadCursor);
    }
    let last = match (by, token.last) {
        (SortBy::Title | SortBy::Text(_), Some(SortValue::Text(text))) => {
            Some(SortValue::Text(text))
        }
        // Re-normalised, so that the stored column's format is what gets
        // compared.
        (SortBy::Updated, Some(SortValue::Text(text))) => {
            let t = parse_ts(&text).map_err(|_| StoreError::BadCursor)?;
            Some(SortValue::Text(ts(t)))
        }
        (SortBy::Num(_), Some(SortValue::Num(bits))) if f64::from_bits(bits).is_finite() => {
            Some(SortValue::Num(bits))
        }
        // Every item has a title, so only the others can be without one.
        (SortBy::Updated | SortBy::Num(_) | SortBy::Text(_), None) => None,
        _ => return Err(StoreError::BadCursor),
    };
    Ok((last, token.id))
}

fn push_sort_value(sql: &mut QueryBuilder<Sqlite>, value: &SortValue) {
    match value {
        SortValue::Text(text) => sql.push_bind(text.clone()),
        SortValue::Num(bits) => sql.push_bind(f64::from_bits(*bits)),
    };
}

/// Which side of its instant a time bound keeps.
#[derive(Debug, Clone, Copy)]
enum Side {
    AtOrAfter,
    Before,
}

/// How a column holds a time: `source_updated_at` as [`ts`] text, a value
/// row's `num` as [`unix_secs`], which is how the value rows are written.
#[derive(Debug, Clone, Copy)]
enum Scale {
    Text,
    Secs,
}

/// The bounds of a `Time` condition: `after` keeps what is at or after its
/// instant and `before` what is strictly before it; `older_than = S` is
/// before `now - S` and `newer_than = S` at or after it. An instant before
/// the first one chrono holds is `None`, before everything.
fn time_bounds(
    after: Option<DateTime<Utc>>,
    before: Option<DateTime<Utc>>,
    older_than: Option<Span>,
    newer_than: Option<Span>,
    now: DateTime<Utc>,
) -> Vec<(Side, Option<DateTime<Utc>>)> {
    // A span is at most 9999 weeks, but `now` can be any instant.
    let back = |span: Span| {
        let secs = i64::try_from(span.secs).ok()?;
        now.checked_sub_signed(TimeDelta::try_seconds(secs)?)
    };
    [
        after.map(|t| (Side::AtOrAfter, Some(t))),
        before.map(|t| (Side::Before, Some(t))),
        older_than.map(|s| (Side::Before, back(s))),
        newer_than.map(|s| (Side::AtOrAfter, back(s))),
    ]
    .into_iter()
    .flatten()
    .collect()
}

/// Appends ` AND ` and each bound on `column`. A column without a value is
/// on neither side of any bound.
fn push_time_bounds(
    sql: &mut QueryBuilder<Sqlite>,
    column: &'static str,
    scale: Scale,
    bounds: Vec<(Side, Option<DateTime<Utc>>)>,
) {
    for (side, at) in bounds {
        sql.push(" AND ");
        let Some(at) = at else {
            // Every value is at or after an instant before everything; none
            // is before it.
            match side {
                Side::AtOrAfter => sql.push(column).push(" IS NOT NULL"),
                Side::Before => sql.push("FALSE"),
            };
            continue;
        };
        sql.push(column).push(match side {
            Side::AtOrAfter => " >= ",
            Side::Before => " < ",
        });
        match scale {
            Scale::Text => sql.push_bind(ts(at)),
            Scale::Secs => sql.push_bind(unix_secs(&at)),
        };
    }
}

/// The start of a condition on one value row of the item `i`: the field
/// key is bound after it, then the row's own conditions, then `)`.
const VALUE_EXISTS: &str = " AND EXISTS (SELECT 1 FROM resource_item_values f \
     WHERE f.plugin_id = i.plugin_id AND f.resource = i.resource AND f.item_id = i.item_id \
     AND f.field = ";

/// What one plugin's resource and a filter ask of the items, on a statement
/// whose `resource_items` alias is `i` and that has just pushed its
/// ` WHERE ` (and, for a full-text search, its `MATCH` and ` AND `).
fn push_where(
    sql: &mut QueryBuilder<Sqlite>,
    id: &str,
    decl: &ResourceDecl,
    filter: Option<&Filter>,
    now: DateTime<Utc>,
) -> Result<(), StoreError> {
    sql.push("i.plugin_id = ")
        .push_bind(id)
        .push(" AND i.resource = ")
        .push_bind(decl.kind.as_str());
    for (field, condition) in filter.into_iter().flat_map(Filter::conditions) {
        push_condition(sql, decl, field, condition, now)?;
    }
    Ok(())
}

/// Appends ` AND ` and what `condition` asks of the field `key` of `decl`.
/// The field key bound is the manifest's.
fn push_condition(
    sql: &mut QueryBuilder<Sqlite>,
    decl: &ResourceDecl,
    key: &str,
    condition: &Condition,
    now: DateTime<Utc>,
) -> Result<(), StoreError> {
    if key == UPDATED_AT {
        let Condition::Time {
            after,
            before,
            older_than,
            newer_than,
        } = condition
        else {
            return Err(StoreError::BadQuery(UNFIT_CONDITION));
        };
        let bounds = time_bounds(*after, *before, *older_than, *newer_than, now);
        push_time_bounds(sql, "i.source_updated_at", Scale::Text, bounds);
        return Ok(());
    }
    let field = decl
        .field(key)
        .filter(|f| f.filterable)
        .ok_or(StoreError::BadQuery(NOT_FILTERABLE))?;
    sql.push(VALUE_EXISTS).push_bind(field.key.as_str());
    match (field.ty, condition) {
        // One value row per tag: any of them may match.
        (FieldType::Enum | FieldType::Tags, Condition::AnyOf(values)) => {
            sql.push(" AND f.text IN (");
            let mut list = sql.separated(", ");
            for value in values {
                list.push_bind(value.as_str());
            }
            list.push_unseparated(")");
        }
        (FieldType::Bool, Condition::Is(b)) => {
            sql.push(" AND f.num = ").push_bind(f64::from(u8::from(*b)));
        }
        (FieldType::Text | FieldType::Link, Condition::Contains(needle)) => {
            sql.push(" AND f.text_fold LIKE ")
                .push_bind(like_pattern(&needle.to_lowercase()))
                .push(" ESCAPE '\\'");
        }
        (FieldType::Number, Condition::Range { min, max }) => {
            if let Some(min) = min {
                sql.push(" AND f.num >= ").push_bind(*min);
            }
            if let Some(max) = max {
                sql.push(" AND f.num <= ").push_bind(*max);
            }
        }
        (
            FieldType::Datetime,
            Condition::Time {
                after,
                before,
                older_than,
                newer_than,
            },
        ) => {
            let bounds = time_bounds(*after, *before, *older_than, *newer_than, now);
            push_time_bounds(sql, "f.num", Scale::Secs, bounds);
        }
        (FieldType::Ref, Condition::Ref(id)) => {
            sql.push(" AND f.text = ").push_bind(id.as_str());
        }
        // A filter parsed against another declaration, or a condition this
        // build does not know: refused, never read as matching everything.
        _ => return Err(StoreError::BadQuery(UNFIT_CONDITION)),
    }
    sql.push(")");
    Ok(())
}

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    bytes.iter().fold(String::new(), |mut s, b| {
        let _ = write!(s, "{b:02x}");
        s
    })
}

fn unhex(s: &str) -> Option<Vec<u8>> {
    if s.is_empty() || !s.len().is_multiple_of(2) || !s.is_ascii() {
        return None;
    }
    s.as_bytes()
        .chunks(2)
        .map(|p| u8::from_str_radix(std::str::from_utf8(p).ok()?, 16).ok())
        .collect()
}

/// An item as [`Store::apply_page`] stored it.
fn stored_item(r: &SqliteRow) -> Result<Item, StoreError> {
    let id: String = r.try_get("item_id")?;
    let title: String = r.try_get("title")?;
    let fields: Value = serde_json::from_str(r.try_get("fields_json")?).map_err(corrupt)?;
    Ok(Item::new(id, title)
        .with_url(r.try_get("url")?)
        .with_updated_at(opt_ts(r, "source_updated_at")?)
        .with_version(r.try_get("version")?)
        .with_fields(fields))
}

/// A stored item as a listing gives it, with when it was synced.
fn resource_item_from_row(r: &SqliteRow) -> Result<ResourceItem, StoreError> {
    Ok(ResourceItem {
        id: r.try_get("item_id")?,
        title: r.try_get("title")?,
        url: r.try_get("url")?,
        updated_at: opt_ts(r, "source_updated_at")?,
        version: r.try_get("version")?,
        fields: serde_json::from_str(r.try_get("fields_json")?).map_err(corrupt)?,
        synced_at: parse_ts(r.try_get("synced_at")?)?,
    })
}

struct PreparedUpsert<'a> {
    item: &'a Item,
    updated: Option<String>,
    fields_json: String,
    values: Vec<IndexValue>,
}

struct ExistingItem {
    title: String,
    url: Option<String>,
    source_updated_at: Option<String>,
    version: Option<String>,
    fields_json: String,
}

fn prepare_upserts<'a>(
    upserts: &'a [Item],
    decl: Option<&ResourceDecl>,
) -> Result<Vec<PreparedUpsert<'a>>, StoreError> {
    if upserts.is_empty() {
        return Ok(Vec::new());
    }
    let mut last_index: HashMap<&str, usize> = HashMap::with_capacity(upserts.len());
    for (idx, item) in upserts.iter().enumerate() {
        last_index.insert(item.id.as_str(), idx);
    }
    let mut prepared = Vec::with_capacity(last_index.len());
    for (idx, item) in upserts.iter().enumerate() {
        if last_index.get(item.id.as_str()) != Some(&idx) {
            continue;
        }
        prepared.push(PreparedUpsert {
            item,
            updated: item.updated_at.map(ts),
            fields_json: serde_json::to_string(&item.fields).map_err(corrupt)?,
            values: decl.map(|d| d.index_values(item)).unwrap_or_default(),
        });
    }
    Ok(prepared)
}

async fn upsert_changed_items(
    conn: &mut SqliteConnection,
    id: &str,
    resource: &str,
    run_id: &str,
    synced_at: &str,
    changed: &[PreparedUpsert<'_>],
) -> Result<(), StoreError> {
    for chunk in changed.chunks(ITEM_ROWS_PER_INSERT) {
        let mut sql = QueryBuilder::<Sqlite>::new(
            "INSERT INTO resource_items (plugin_id, resource, item_id, title, url, \
             source_updated_at, version, fields_json, synced_at, run_id) ",
        );
        sql.push_values(chunk, |mut row, p| {
            row.push_bind(id)
                .push_bind(resource)
                .push_bind(p.item.id.as_str())
                .push_bind(p.item.title.as_str())
                .push_bind(p.item.url.as_deref())
                .push_bind(p.updated.as_deref())
                .push_bind(p.item.version.as_deref())
                .push_bind(p.fields_json.as_str())
                .push_bind(synced_at)
                .push_bind(run_id);
        });
        sql.push(
            " ON CONFLICT (plugin_id, resource, item_id) DO UPDATE SET \
             title = excluded.title, url = excluded.url, \
             source_updated_at = excluded.source_updated_at, version = excluded.version, \
             fields_json = excluded.fields_json, synced_at = excluded.synced_at, \
             run_id = excluded.run_id",
        );
        sql.build().persistent(false).execute(&mut *conn).await?;
    }
    Ok(())
}

async fn apply_upserts(
    tx: &mut SqliteConnection,
    id: &str,
    resource: &str,
    run_id: &str,
    synced_at: &str,
    prepared: Vec<PreparedUpsert<'_>>,
) -> Result<u32, StoreError> {
    if prepared.is_empty() {
        return Ok(0);
    }
    let ids: Vec<&str> = prepared.iter().map(|p| p.item.id.as_str()).collect();
    let ids_json = serde_json::to_string(&ids).map_err(corrupt)?;
    let rows = sqlx::query(
        "SELECT item_id, title, url, source_updated_at, version, fields_json \
         FROM resource_items \
         WHERE plugin_id = ? AND resource = ? \
           AND item_id IN (SELECT value FROM json_each(?))",
    )
    .bind(id)
    .bind(resource)
    .bind(ids_json)
    .fetch_all(&mut *tx)
    .await?;

    let mut existing: HashMap<String, ExistingItem> = HashMap::with_capacity(rows.len());
    for r in &rows {
        let item_id: String = r.try_get("item_id")?;
        existing.insert(
            item_id,
            ExistingItem {
                title: r.try_get("title")?,
                url: r.try_get("url")?,
                source_updated_at: r.try_get("source_updated_at")?,
                version: r.try_get("version")?,
                fields_json: r.try_get("fields_json")?,
            },
        );
    }

    let mut unchanged_ids: Vec<&str> = Vec::new();
    let mut changed: Vec<PreparedUpsert<'_>> = Vec::new();
    for p in prepared {
        // Compares the text: serde_json is built with `preserve_order`
        // here, so an item whose `fields` members arrive in another
        // order counts as changed and is rewritten.
        let unchanged = existing.get(p.item.id.as_str()).is_some_and(|e| {
            e.title == p.item.title
                && e.url == p.item.url
                && e.source_updated_at == p.updated
                && e.version == p.item.version
                && e.fields_json == p.fields_json
        });
        if unchanged {
            unchanged_ids.push(p.item.id.as_str());
        } else {
            changed.push(p);
        }
    }

    if !unchanged_ids.is_empty() {
        let unchanged_json = serde_json::to_string(&unchanged_ids).map_err(corrupt)?;
        sqlx::query(
            "UPDATE resource_items SET run_id = ? \
             WHERE plugin_id = ? AND resource = ? \
               AND item_id IN (SELECT value FROM json_each(?))",
        )
        .bind(run_id)
        .bind(id)
        .bind(resource)
        .bind(unchanged_json)
        .execute(&mut *tx)
        .await?;
    }

    let upserted = u32::try_from(changed.len()).map_err(corrupt)?;
    if !changed.is_empty() {
        upsert_changed_items(tx, id, resource, run_id, synced_at, &changed).await?;
        let changed_values: Vec<(String, Vec<IndexValue>)> = changed
            .into_iter()
            .map(|p| (p.item.id.clone(), p.values))
            .collect();
        replace_many_values(tx, id, resource, &changed_values).await?;
    }
    Ok(upserted)
}

/// Replaces the value rows of several items of `resource`, each given with
/// its rows: one delete for all of their ids, bound as one JSON array read
/// with `json_each`, then inserts of up to [`VALUE_ROWS_PER_INSERT`] rows
/// each: one statement, and one more for each such number of rows, never
/// one per item or per value.
async fn replace_many_values(
    conn: &mut SqliteConnection,
    id: &str,
    resource: &str,
    items: &[(String, Vec<IndexValue>)],
) -> Result<(), StoreError> {
    let ids: Vec<&str> = items.iter().map(|(item_id, _)| item_id.as_str()).collect();
    sqlx::query(
        "DELETE FROM resource_item_values WHERE plugin_id = ? AND resource = ? \
         AND item_id IN (SELECT value FROM json_each(?))",
    )
    .bind(id)
    .bind(resource)
    .bind(serde_json::to_string(&ids).map_err(corrupt)?)
    .execute(&mut *conn)
    .await?;
    let rows: Vec<(&str, &IndexValue)> = items
        .iter()
        .flat_map(|(item_id, values)| values.iter().map(move |v| (item_id.as_str(), v)))
        .collect();
    for chunk in rows.chunks(VALUE_ROWS_PER_INSERT) {
        let mut sql = QueryBuilder::<Sqlite>::new(
            "INSERT INTO resource_item_values (plugin_id, resource, item_id, field, ord, num, \
             text, text_fold) ",
        );
        sql.push_values(chunk, |mut row, &(item_id, v)| {
            row.push_bind(id)
                .push_bind(resource)
                .push_bind(item_id)
                .push_bind(v.field.as_str())
                .push_bind(i64::from(v.ord))
                .push_bind(v.num)
                .push_bind(v.text.as_deref())
                .push_bind(v.text.as_deref().map(str::to_lowercase));
        });
        // The text changes with the number of rows: not worth keeping
        // prepared.
        sql.build().persistent(false).execute(&mut *conn).await?;
    }
    Ok(())
}

/// The resources of `manifest` whose parent field points at `kind`, each
/// with that field's key.
fn children_of<'m>(manifest: &'m Manifest, kind: &str) -> Vec<(&'m str, &'m str)> {
    manifest
        .resources()
        .iter()
        .filter_map(|r| {
            let parent = r.parent_field()?;
            (parent.to.as_deref() == Some(kind)).then_some((r.kind.as_str(), parent.key.as_str()))
        })
        .collect()
}

/// What [`delete_with_children`] removed.
struct Removed {
    /// Items of the resource itself.
    own: u32,
    /// The other resources it removed at least one item of, sorted and each
    /// once.
    others: Vec<String>,
}

/// Deletes the items `item_ids` of `resource` with their value rows, then
/// the items of `manifest`'s resources whose parent is one of them, and
/// theirs in turn. It works a resource at a time, each statement taking all
/// of that resource's ids at once, so how many statements it runs depends
/// on the manifest's parent chains, never on how many items go. A child is
/// found by the value row of its parent field: one whose parent value does
/// not fit the `ref` type has no such row, so it is not found, and stays
/// until a complete listing of its own resource removes it. Returns how
/// many items of `resource` itself were removed, and which other resources
/// lost items.
async fn delete_with_children(
    conn: &mut SqliteConnection,
    id: &str,
    resource: &str,
    item_ids: Vec<String>,
    manifest: &Manifest,
) -> Result<Removed, StoreError> {
    let mut removed = 0u64;
    let mut others = BTreeSet::new();
    // `Manifest::parse` refuses a parent cycle, so the walk goes down each
    // chain of resources once, whatever the stored values hold, and never
    // comes back to `resource`.
    let mut pending = vec![(resource, item_ids)];
    while let Some((kind, item_ids)) = pending.pop() {
        if item_ids.is_empty() {
            continue;
        }
        // One bound JSON array, read with `json_each`: a level can hold
        // more ids than SQLite takes parameters.
        let ids = serde_json::to_string(&item_ids).map_err(corrupt)?;
        let n = sqlx::query(
            "DELETE FROM resource_items WHERE plugin_id = ? AND resource = ? \
             AND item_id IN (SELECT value FROM json_each(?))",
        )
        .bind(id)
        .bind(kind)
        .bind(&ids)
        .execute(&mut *conn)
        .await?
        .rows_affected();
        if kind == resource {
            removed += n;
        } else if n > 0 {
            others.insert(kind.to_string());
        }
        sqlx::query(
            "DELETE FROM resource_item_values WHERE plugin_id = ? AND resource = ? \
             AND item_id IN (SELECT value FROM json_each(?))",
        )
        .bind(id)
        .bind(kind)
        .bind(&ids)
        .execute(&mut *conn)
        .await?;
        for (child, field) in children_of(manifest, kind) {
            let children: Vec<String> = sqlx::query_scalar(
                "SELECT item_id FROM resource_item_values \
                 WHERE plugin_id = ? AND resource = ? AND field = ? \
                 AND text IN (SELECT value FROM json_each(?))",
            )
            .bind(id)
            .bind(child)
            .bind(field)
            .bind(&ids)
            .fetch_all(&mut *conn)
            .await?;
            pending.push((child, children));
        }
    }
    Ok(Removed {
        own: u32::try_from(removed).map_err(corrupt)?,
        others: others.into_iter().collect(),
    })
}

/// Starts the listing of each of `kinds` again from the beginning, due at
/// `at`: its cursor and its listing are dropped, as [`Store::restart_listing`]
/// drops them, and the rest of its row stays. A resource with no row has no
/// cursor to drop, so nothing is written for it.
async fn restart_listings(
    conn: &mut SqliteConnection,
    id: &str,
    kinds: &[String],
    at: DateTime<Utc>,
    config_epoch: i64,
) -> Result<(), StoreError> {
    if kinds.is_empty() {
        return Ok(());
    }
    sqlx::query(
        "UPDATE resource_sync SET cursor = NULL, listing_id = NULL, listing_from_start = 1, \
         next_due_at = ? WHERE plugin_id = ? AND config_epoch = ? \
         AND resource IN (SELECT value FROM json_each(?))",
    )
    .bind(ts(at))
    .bind(id)
    .bind(config_epoch)
    .bind(serde_json::to_string(kinds).map_err(corrupt)?)
    .execute(&mut *conn)
    .await?;
    Ok(())
}

fn like_pattern(q: &str) -> String {
    let mut out = String::with_capacity(q.len() + 2);
    out.push('%');
    for c in q.chars() {
        if matches!(c, '%' | '_' | '\\') {
            out.push('\\');
        }
        out.push(c);
    }
    out.push('%');
    out
}

fn fts5_literal_phrase(q: &str) -> String {
    // Wrap in double quotes and double internal quotes so FTS5 operators
    // (`AND`, `OR`, `NOT`, `*`, `-`, `:`, `^`) are treated as literal text.
    let mut out = String::with_capacity(q.len() + 2);
    out.push('"');
    for ch in q.chars() {
        if ch == '"' {
            out.push('"');
        }
        out.push(ch);
    }
    out.push('"');
    out
}

impl Store {
    /// # Errors
    ///
    /// Returns [`StoreError::Sqlx`] or [`StoreError::Corrupt`] on read failure.
    pub async fn plugin_config(&self, id: &str) -> Result<Option<PluginConfig>, StoreError> {
        let row =
            sqlx::query("SELECT enabled, settings_json FROM plugin_config WHERE plugin_id = ?")
                .bind(id)
                .fetch_optional(self.state.reader())
                .await?;
        row.map(|r| {
            Ok(PluginConfig {
                enabled: r.try_get::<i64, _>("enabled")? != 0,
                settings: serde_json::from_str(r.try_get("settings_json")?).map_err(corrupt)?,
            })
        })
        .transpose()
    }

    /// # Errors
    ///
    /// Returns [`StoreError::Corrupt`] or [`StoreError::Sqlx`] on failure.
    pub async fn set_plugin_config(&self, id: &str, cfg: &PluginConfig) -> Result<(), StoreError> {
        sqlx::query(
            "INSERT INTO plugin_config (plugin_id, enabled, settings_json) VALUES (?, ?, ?) \
             ON CONFLICT (plugin_id) DO UPDATE SET enabled = excluded.enabled, \
             settings_json = excluded.settings_json",
        )
        .bind(id)
        .bind(i64::from(cfg.enabled))
        .bind(serde_json::to_string(&cfg.settings).map_err(corrupt)?)
        .execute(self.state.writer())
        .await?;
        Ok(())
    }

    async fn plugin_config_epoch(&self, id: &str) -> Result<i64, StoreError> {
        let epoch: Option<i64> =
            sqlx::query_scalar("SELECT config_epoch FROM plugin_config WHERE plugin_id = ?")
                .bind(id)
                .fetch_optional(self.state.reader())
                .await?;
        Ok(epoch.unwrap_or(0))
    }

    /// Replaces the plugin's configuration with `cfg`, bumps `config_epoch` in
    /// the state database, and drops all of its sync state (cursors, listings,
    /// due times) in the cache database. Its items stay.
    ///
    /// If the process crashes after updating `plugin_config` and before
    /// deleting `resource_sync`, the bumped `config_epoch` causes
    /// [`Store::sync_state`] to treat any leftover stale sync rows as absent.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Corrupt`] or [`StoreError::Sqlx`] on failure.
    pub async fn reset_plugin_state(&self, id: &str, cfg: &PluginConfig) -> Result<(), StoreError> {
        let settings = serde_json::to_string(&cfg.settings).map_err(corrupt)?;
        let mut state_tx = self.state.begin_write().await?;
        sqlx::query(
            "INSERT INTO plugin_config (plugin_id, enabled, settings_json, config_epoch) \
             VALUES (?, ?, ?, 1) \
             ON CONFLICT (plugin_id) DO UPDATE SET enabled = excluded.enabled, \
             settings_json = excluded.settings_json, \
             config_epoch = plugin_config.config_epoch + 1",
        )
        .bind(id)
        .bind(i64::from(cfg.enabled))
        .bind(settings)
        .execute(&mut *state_tx)
        .await?;
        state_tx.commit().await?;

        let mut cache_tx = self.cache.begin_write().await?;
        sqlx::query("DELETE FROM resource_sync WHERE plugin_id = ?")
            .bind(id)
            .execute(&mut *cache_tx)
            .await?;
        cache_tx.commit().await?;
        Ok(())
    }

    /// The saved state, or the default when the resource never ran (or when its
    /// `config_epoch` predates the plugin's current configuration epoch).
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Sqlx`] or [`StoreError::Corrupt`] on read failure.
    pub async fn sync_state(&self, id: &str, resource: &str) -> Result<SyncState, StoreError> {
        let epoch = self.plugin_config_epoch(id).await?;
        let row = sqlx::query("SELECT * FROM resource_sync WHERE plugin_id = ? AND resource = ?")
            .bind(id)
            .bind(resource)
            .fetch_optional(self.cache.reader())
            .await?;
        row.and_then(|r| {
            let row_epoch = match r.try_get::<i64, _>("config_epoch") {
                Ok(e) => e,
                Err(e) => return Some(Err(StoreError::Sqlx(e))),
            };
            if row_epoch != epoch {
                return None;
            }
            Some((|| {
                Ok(SyncState {
                    cursor: r.try_get("cursor")?,
                    last_run_at: opt_ts(&r, "last_run_at")?,
                    last_ok_at: opt_ts(&r, "last_ok_at")?,
                    last_error: r.try_get("last_error")?,
                    next_due_at: opt_ts(&r, "next_due_at")?,
                    failures: u32::try_from(r.try_get::<i64, _>("failures")?).map_err(corrupt)?,
                    listing_id: r.try_get("listing_id")?,
                    listing_from_start: r.try_get::<i64, _>("listing_from_start")? != 0,
                    schema: r.try_get("schema")?,
                })
            })())
        })
        .transpose()
        .map(Option::unwrap_or_default)
    }

    /// Writes `s`, except `schema`: the stored one stays as it is (unless the
    /// stored row belongs to a previous `config_epoch`, in which case it is
    /// cleared).
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Sqlx`] on failure.
    pub async fn save_sync_state(
        &self,
        id: &str,
        resource: &str,
        s: &SyncState,
    ) -> Result<(), StoreError> {
        let epoch = self.plugin_config_epoch(id).await?;
        sqlx::query(
            "INSERT INTO resource_sync (plugin_id, resource, cursor, last_run_at, last_ok_at, \
             last_error, next_due_at, failures, listing_id, listing_from_start, config_epoch) \
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?) \
             ON CONFLICT (plugin_id, resource) DO UPDATE SET cursor = excluded.cursor, \
             last_run_at = excluded.last_run_at, last_ok_at = excluded.last_ok_at, \
             last_error = excluded.last_error, next_due_at = excluded.next_due_at, \
             failures = excluded.failures, listing_id = excluded.listing_id, \
             listing_from_start = excluded.listing_from_start, \
             schema = CASE WHEN resource_sync.config_epoch = excluded.config_epoch \
                 THEN resource_sync.schema ELSE NULL END, \
             config_epoch = excluded.config_epoch",
        )
        .bind(id)
        .bind(resource)
        .bind(s.cursor.as_deref())
        .bind(s.last_run_at.map(ts))
        .bind(s.last_ok_at.map(ts))
        .bind(s.last_error.as_deref())
        .bind(s.next_due_at.map(ts))
        .bind(i64::from(s.failures))
        .bind(s.listing_id.as_deref())
        .bind(i64::from(s.listing_from_start))
        .bind(epoch)
        .execute(self.cache.writer())
        .await?;
        Ok(())
    }

    /// One transaction: upserts, deletes, the new cursor and the listing
    /// state that goes with it (`listing_id`, `listing_from_start`, stored as
    /// given). The counts it returns are of rows that changed. An unchanged
    /// row still takes the new `run_id` (so `delete_unseen` keeps it) but
    /// keeps its `synced_at` and its value rows. A changed one gets the value
    /// rows `manifest` indexes for it in place of its old ones, and `at` as
    /// its `synced_at`. A deleted one takes its value rows with it, and its
    /// children in `manifest`'s other resources, and theirs; the counts are
    /// of this resource's rows only. Each other resource that loses a row
    /// that way has its listing restarted in the same transaction: its cursor
    /// and its listing are dropped and it is due at `at`, so that a plugin
    /// which lists only what changed since a mark in its cursor lists a
    /// returning parent's children in full. The page is assumed validated by
    /// the runtime.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Corrupt`] or [`StoreError::Sqlx`] on failure.
    #[allow(clippy::too_many_arguments)]
    pub async fn apply_page(
        &self,
        id: &str,
        resource: &str,
        run_id: &str,
        page: &SyncPage,
        at: DateTime<Utc>,
        listing_id: Option<&str>,
        listing_from_start: bool,
        manifest: &Manifest,
    ) -> Result<Applied, StoreError> {
        let decl = manifest.resource(resource);
        let prepared = prepare_upserts(&page.upserts, decl)?;
        let synced_at = ts(at);
        let epoch = self.plugin_config_epoch(id).await?;

        let mut tx = self.cache.begin_write().await?;
        let upserted = apply_upserts(&mut tx, id, resource, run_id, &synced_at, prepared).await?;
        let removed =
            delete_with_children(&mut tx, id, resource, page.deletes.clone(), manifest).await?;
        restart_listings(&mut tx, id, &removed.others, at, epoch).await?;
        sqlx::query(
            "INSERT INTO resource_sync (plugin_id, resource, cursor, listing_id, \
             listing_from_start, config_epoch) VALUES (?, ?, ?, ?, ?, ?) \
             ON CONFLICT (plugin_id, resource) DO UPDATE SET cursor = excluded.cursor, \
             listing_id = excluded.listing_id, listing_from_start = excluded.listing_from_start, \
             last_run_at = CASE WHEN resource_sync.config_epoch = excluded.config_epoch \
                 THEN resource_sync.last_run_at ELSE NULL END, \
             last_ok_at = CASE WHEN resource_sync.config_epoch = excluded.config_epoch \
                 THEN resource_sync.last_ok_at ELSE NULL END, \
             last_error = CASE WHEN resource_sync.config_epoch = excluded.config_epoch \
                 THEN resource_sync.last_error ELSE NULL END, \
             next_due_at = CASE WHEN resource_sync.config_epoch = excluded.config_epoch \
                 THEN resource_sync.next_due_at ELSE NULL END, \
             failures = CASE WHEN resource_sync.config_epoch = excluded.config_epoch \
                 THEN resource_sync.failures ELSE 0 END, \
             schema = CASE WHEN resource_sync.config_epoch = excluded.config_epoch \
                 THEN resource_sync.schema ELSE NULL END, \
             config_epoch = excluded.config_epoch",
        )
        .bind(id)
        .bind(resource)
        .bind(page.next_cursor.as_deref())
        .bind(listing_id)
        .bind(i64::from(listing_from_start))
        .bind(epoch)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(Applied {
            upserted,
            deleted: removed.own,
            restarted: removed.others,
        })
    }

    /// One transaction: removes the resource's rows that the listing
    /// `listing_id` did not touch, each as a delete of [`Store::apply_page`]
    /// removes it, with its value rows and its children, and restarts the
    /// listing of each other resource that lost a row, due at `at`, as
    /// `apply_page` does. Nothing is upserted.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Corrupt`] or [`StoreError::Sqlx`] on failure.
    pub async fn delete_unseen(
        &self,
        id: &str,
        resource: &str,
        listing_id: &str,
        at: DateTime<Utc>,
        manifest: &Manifest,
    ) -> Result<Applied, StoreError> {
        let epoch = self.plugin_config_epoch(id).await?;
        let mut tx = self.cache.begin_write().await?;
        let unseen: Vec<String> = sqlx::query_scalar(
            "SELECT item_id FROM resource_items WHERE plugin_id = ? AND resource = ? AND run_id <> ?",
        )
        .bind(id)
        .bind(resource)
        .bind(listing_id)
        .fetch_all(&mut *tx)
        .await?;
        let removed = delete_with_children(&mut tx, id, resource, unseen, manifest).await?;
        restart_listings(&mut tx, id, &removed.others, at, epoch).await?;
        tx.commit().await?;
        Ok(Applied {
            upserted: 0,
            deleted: removed.own,
            restarted: removed.others,
        })
    }

    /// Rewrites every value row of the resource from its stored items, in
    /// batches of 500, each batch one transaction of one delete and as few
    /// inserts as SQLite's limit on bound values allows. Returns the items
    /// read.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Corrupt`] or [`StoreError::Sqlx`] on failure.
    pub async fn rebuild_values(&self, id: &str, decl: &ResourceDecl) -> Result<u64, StoreError> {
        let mut read = 0u64;
        // Item ids are never empty (the contract refuses one), so every id
        // sorts after the first batch's "".
        let mut after = String::new();
        loop {
            let mut tx = self.cache.begin_write().await?;
            let rows = sqlx::query(
                "SELECT item_id, title, url, source_updated_at, version, fields_json \
                 FROM resource_items WHERE plugin_id = ? AND resource = ? AND item_id > ? \
                 ORDER BY item_id LIMIT ?",
            )
            .bind(id)
            .bind(&decl.kind)
            .bind(&after)
            .bind(i64::from(REBUILD_BATCH))
            .fetch_all(&mut *tx)
            .await?;
            let mut items = Vec::with_capacity(rows.len());
            for r in &rows {
                let item = stored_item(r)?;
                let values = decl.index_values(&item);
                items.push((item.id, values));
            }
            replace_many_values(&mut tx, id, &decl.kind, &items).await?;
            tx.commit().await?;
            read += rows.len() as u64;
            match rows.last() {
                Some(last) if rows.len() == REBUILD_BATCH as usize => {
                    after = last.try_get("item_id")?;
                }
                _ => return Ok(read),
            }
        }
    }

    /// Forgets the cursor and the listing, makes the resource due at `now`, and
    /// records `fingerprint` in `resource_sync.schema`. One statement.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Sqlx`] on failure.
    pub async fn restart_listing(
        &self,
        id: &str,
        resource: &str,
        fingerprint: &str,
        now: DateTime<Utc>,
    ) -> Result<(), StoreError> {
        let epoch = self.plugin_config_epoch(id).await?;
        // With no cursor and no listing, the next listing starts at the
        // beginning, as after one that ended.
        sqlx::query(
            "INSERT INTO resource_sync (plugin_id, resource, cursor, listing_id, \
             listing_from_start, next_due_at, schema, config_epoch) \
             VALUES (?, ?, NULL, NULL, 1, ?, ?, ?) \
             ON CONFLICT (plugin_id, resource) DO UPDATE SET cursor = NULL, listing_id = NULL, \
             listing_from_start = 1, next_due_at = excluded.next_due_at, schema = excluded.schema, \
             last_run_at = CASE WHEN resource_sync.config_epoch = excluded.config_epoch \
                 THEN resource_sync.last_run_at ELSE NULL END, \
             last_ok_at = CASE WHEN resource_sync.config_epoch = excluded.config_epoch \
                 THEN resource_sync.last_ok_at ELSE NULL END, \
             last_error = CASE WHEN resource_sync.config_epoch = excluded.config_epoch \
                 THEN resource_sync.last_error ELSE NULL END, \
             failures = CASE WHEN resource_sync.config_epoch = excluded.config_epoch \
                 THEN resource_sync.failures ELSE 0 END, \
             config_epoch = excluded.config_epoch",
        )
        .bind(id)
        .bind(resource)
        .bind(ts(now))
        .bind(fingerprint)
        .bind(epoch)
        .execute(self.cache.writer())
        .await?;
        Ok(())
    }

    /// Writes `schema` as the resource's stored fingerprint and nothing else:
    /// its cursor, its listing, its due time and its failures stay. A resource
    /// with no row gets one, of the plugin's current configuration epoch, that
    /// holds only the schema; a row of an older epoch keeps its epoch, so it
    /// still reads as absent, as every row of that epoch does.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Sqlx`] on failure.
    pub async fn record_schema(
        &self,
        id: &str,
        resource: &str,
        schema: &str,
    ) -> Result<(), StoreError> {
        let epoch = self.plugin_config_epoch(id).await?;
        sqlx::query(
            "INSERT INTO resource_sync (plugin_id, resource, schema, config_epoch) \
             VALUES (?, ?, ?, ?) \
             ON CONFLICT (plugin_id, resource) DO UPDATE SET schema = excluded.schema",
        )
        .bind(id)
        .bind(resource)
        .bind(schema)
        .bind(epoch)
        .execute(self.cache.writer())
        .await?;
        Ok(())
    }

    /// The stored overrides of plugin `id`, as written; `None` when it has
    /// none. The text is not parsed here.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Sqlx`] on a read failure.
    pub async fn plugin_vocabulary(&self, id: &str) -> Result<Option<String>, StoreError> {
        let row: Option<String> =
            sqlx::query_scalar("SELECT overrides_json FROM plugin_vocabulary WHERE plugin_id = ?")
                .bind(id)
                .fetch_optional(self.state.reader())
                .await?;
        Ok(row)
    }

    /// Replaces them with `overrides_json` (written at `at`), or removes the
    /// row for `None`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Sqlx`] on a write failure.
    pub async fn set_plugin_vocabulary(
        &self,
        id: &str,
        overrides_json: Option<&str>,
        at: DateTime<Utc>,
    ) -> Result<(), StoreError> {
        match overrides_json {
            Some(json) => {
                sqlx::query(
                    "INSERT INTO plugin_vocabulary (plugin_id, overrides_json, updated_at) \
                     VALUES (?, ?, ?) \
                     ON CONFLICT (plugin_id) DO UPDATE SET \
                     overrides_json = excluded.overrides_json, updated_at = excluded.updated_at",
                )
                .bind(id)
                .bind(json)
                .bind(ts(at))
                .execute(self.state.writer())
                .await?;
            }
            None => {
                sqlx::query("DELETE FROM plugin_vocabulary WHERE plugin_id = ?")
                    .bind(id)
                    .execute(self.state.writer())
                    .await?;
            }
        }
        Ok(())
    }

    /// Removes the resource's items, their value rows and its sync state;
    /// returns the item count removed.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Corrupt`] or [`StoreError::Sqlx`] on failure.
    pub async fn delete_resource(&self, id: &str, resource: &str) -> Result<u32, StoreError> {
        let mut tx = self.cache.begin_write().await?;
        let n = sqlx::query("DELETE FROM resource_items WHERE plugin_id = ? AND resource = ?")
            .bind(id)
            .bind(resource)
            .execute(&mut *tx)
            .await?
            .rows_affected();
        sqlx::query("DELETE FROM resource_item_values WHERE plugin_id = ? AND resource = ?")
            .bind(id)
            .bind(resource)
            .execute(&mut *tx)
            .await?;
        sqlx::query("DELETE FROM resource_sync WHERE plugin_id = ? AND resource = ?")
            .bind(id)
            .bind(resource)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        u32::try_from(n).map_err(corrupt)
    }

    /// One page of the items of `decl`'s resource, ordered by the sort
    /// value, then by id; items without a value come last in both
    /// directions. A title compares ignoring case; a text, enum, link or
    /// ref field by its lower-cased copy; a number, bool or datetime field
    /// by its number; `updated_at` by `source_updated_at`.
    ///
    /// Every condition of the filter, the parent and `q` must hold, and an
    /// item without a value for a field matches no condition on it. A time
    /// condition's `after` keeps what is at or after its instant and
    /// `before` what is strictly before it; `older_than = S` is before
    /// `now - S`, and `newer_than = S` at or after it.
    ///
    /// The statement takes every value from the request as a bind; the
    /// field keys it binds are the manifest's. It finds the page's ids
    /// from the columns before `fields_json`, so that no JSON is read but
    /// the page's own.
    ///
    /// # Errors
    ///
    /// [`StoreError::BadCursor`] for an `after` that this store did not
    /// make for this query: the same plugin, resource, sort, direction,
    /// filter, parent and `q`. [`StoreError::BadQuery`] for a sort,
    /// condition or parent that `decl` does not allow.
    pub async fn list_items(
        &self,
        id: &str,
        decl: &ResourceDecl,
        query: &ItemsQuery<'_>,
        now: DateTime<Utc>,
    ) -> Result<ItemsPage, StoreError> {
        let limit = query.limit.clamp(1, MAX_ITEMS_LIMIT);
        let (sort_key, dir) = query.sort;
        let by = SortBy::of(decl, sort_key)?;
        let q = query.q.filter(|q| !q.is_empty());
        let filter = query.filter.filter(|f| !f.is_empty());
        let key = PageKey {
            plugin: id,
            resource: &decl.kind,
            sort: by.key(),
            dir,
            filter: filter.map(Filter::canonical),
            parent: query.parent,
            q,
        }
        .digest()?;
        let after = query
            .after
            .map(|token| decode_token(token, &key, by))
            .transpose()?;
        let (order, past): (&'static str, &'static str) = match dir {
            SortDir::Asc => (" ASC", " > "),
            SortDir::Desc | _ => (" DESC", " < "),
        };
        let compared = by.compared();

        let use_fts = q.is_some_and(|s| s.chars().count() >= 3 && !s.contains('\0'));

        let mut sql = QueryBuilder::<Sqlite>::new(
            "SELECT o.item_id, o.title, o.url, o.source_updated_at, o.version, o.fields_json, \
             o.synced_at, p.sort_value FROM (SELECT i.item_id AS item_id, ",
        );
        sql.push(by.column());
        if use_fts {
            sql.push(
                " AS sort_value FROM resource_items_fts fts \
                 CROSS JOIN resource_items i",
            );
        } else {
            sql.push(" AS sort_value FROM resource_items i");
        }
        if let Some(field) = by.field() {
            // A sortable field is never `tags`, so it has one value row at
            // most, at position 0.
            sql.push(
                " LEFT JOIN resource_item_values s ON s.plugin_id = i.plugin_id \
                 AND s.resource = i.resource AND s.item_id = i.item_id AND s.ord = 0 \
                 AND s.field = ",
            )
            .push_bind(field);
        }
        sql.push(" WHERE ");
        if let Some(q_str) = q.filter(|_| use_fts) {
            sql.push("fts.resource_items_fts MATCH ")
                .push_bind(fts5_literal_phrase(q_str))
                .push(" AND i.rowid = fts.rowid AND ");
        }
        push_where(&mut sql, id, decl, filter, now)?;
        if let Some(q) = q {
            sql.push(" AND i.title LIKE ")
                .push_bind(like_pattern(q))
                .push(" ESCAPE '\\'");
        }
        if let Some(parent) = query.parent {
            let field = decl.parent_field().ok_or(StoreError::BadQuery(NO_PARENT))?;
            sql.push(VALUE_EXISTS)
                .push_bind(field.key.as_str())
                .push(" AND f.text = ")
                .push_bind(parent)
                .push(")");
        }
        match &after {
            // Further on than the last row, or tied with it at a later id,
            // or without a value: those come last either way.
            Some((Some(value), after_id)) => {
                sql.push(" AND (").push(compared).push(past);
                push_sort_value(&mut sql, value);
                sql.push(" OR (").push(compared).push(" = ");
                push_sort_value(&mut sql, value);
                sql.push(" AND i.item_id > ")
                    .push_bind(after_id.as_str())
                    .push(") OR ")
                    .push(by.column())
                    .push(" IS NULL)");
            }
            Some((None, after_id)) => {
                sql.push(" AND ")
                    .push(by.column())
                    .push(" IS NULL AND i.item_id > ")
                    .push_bind(after_id.as_str());
            }
            None => {}
        }
        sql.push(" ORDER BY ")
            .push(compared)
            .push(order)
            .push(" NULLS LAST, i.item_id LIMIT ")
            .push_bind(i64::from(limit) + 1);
        // The order again: a join does not keep the order of its rows.
        sql.push(") p JOIN resource_items o ON o.plugin_id = ")
            .push_bind(id)
            .push(" AND o.resource = ")
            .push_bind(decl.kind.as_str())
            .push(" AND o.item_id = p.item_id ORDER BY ")
            .push(by.page_compared())
            .push(order)
            .push(" NULLS LAST, p.item_id");
        let rows = sql
            .build()
            .persistent(false)
            .fetch_all(self.cache.reader())
            .await?;

        let page = &rows[..rows.len().min(limit as usize)];
        let next = match page.last() {
            Some(r) if rows.len() > page.len() => {
                let last = match by {
                    SortBy::Num(_) => r
                        .try_get::<Option<f64>, _>("sort_value")?
                        .map(|n| SortValue::Num(n.to_bits())),
                    SortBy::Title | SortBy::Updated | SortBy::Text(_) => r
                        .try_get::<Option<String>, _>("sort_value")?
                        .map(SortValue::Text),
                };
                Some(encode_token(key, last, r.try_get("item_id")?)?)
            }
            _ => None,
        };
        let items = page
            .iter()
            .map(resource_item_from_row)
            .collect::<Result<_, StoreError>>()?;
        Ok(ItemsPage { items, next })
    }

    /// How many records of `resource` match `filter` (`None` or an empty
    /// filter: all), at `now`. It reads the conditions as the listing does.
    ///
    /// # Errors
    ///
    /// [`StoreError::BadQuery`] for a condition `decl` does not allow;
    /// [`StoreError::Sqlx`] on a database failure.
    pub async fn count_matching(
        &self,
        id: &str,
        decl: &ResourceDecl,
        filter: Option<&Filter>,
        now: DateTime<Utc>,
    ) -> Result<u64, StoreError> {
        let mut sql = QueryBuilder::<Sqlite>::new("SELECT COUNT(*) FROM resource_items i WHERE ");
        push_where(&mut sql, id, decl, filter.filter(|f| !f.is_empty()), now)?;
        let n: i64 = sql
            .build()
            .persistent(false)
            .fetch_one(self.cache.reader())
            .await?
            .try_get(0)?;
        u64::try_from(n).map_err(corrupt)
    }

    /// Of `ids`, those that still match `filter` (and exist), in `ids`'
    /// order. It is how an alert's record is asked about.
    ///
    /// # Errors
    ///
    /// [`StoreError::BadQuery`] for more than 500 ids or a condition `decl`
    /// does not allow; [`StoreError::Sqlx`] on a database failure.
    pub async fn matching_among(
        &self,
        id: &str,
        decl: &ResourceDecl,
        filter: Option<&Filter>,
        ids: &[String],
        now: DateTime<Utc>,
    ) -> Result<Vec<String>, StoreError> {
        if ids.len() > MAX_IDS {
            return Err(StoreError::BadQuery(TOO_MANY_IDS));
        }
        let mut sql = QueryBuilder::<Sqlite>::new("SELECT i.item_id FROM resource_items i WHERE ");
        // The conditions are checked even when there is nothing to ask about.
        push_where(&mut sql, id, decl, filter.filter(|f| !f.is_empty()), now)?;
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        sql.push(" AND i.item_id IN (");
        let mut list = sql.separated(", ");
        for item in ids {
            list.push_bind(item.as_str());
        }
        list.push_unseparated(")");
        let rows = sql
            .build()
            .persistent(false)
            .fetch_all(self.cache.reader())
            .await?;
        let found = rows
            .iter()
            .map(|r| r.try_get::<String, _>(0))
            .collect::<Result<HashSet<String>, _>>()?;
        Ok(ids
            .iter()
            .filter(|item| found.contains(item.as_str()))
            .cloned()
            .collect())
    }

    /// The stored item of `resource` whose id is exactly `item_id`, or
    /// `None`. The three are compared whole, byte for byte, and passed to
    /// SQL only as binds: an id names no other plugin's or resource's item,
    /// whatever it holds (`..`, `%`, `/`, a NUL).
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Sqlx`] or [`StoreError::Corrupt`] on read failure.
    pub async fn get_item(
        &self,
        id: &str,
        resource: &str,
        item_id: &str,
    ) -> Result<Option<ResourceItem>, StoreError> {
        let row = sqlx::query(
            "SELECT item_id, title, url, source_updated_at, version, fields_json, synced_at \
             FROM resource_items WHERE plugin_id = ? AND resource = ? AND item_id = ?",
        )
        .bind(id)
        .bind(resource)
        .bind(item_id)
        .fetch_optional(self.cache.reader())
        .await?;
        row.as_ref().map(resource_item_from_row).transpose()
    }

    /// The distinct `text` values of the field `field` of `resource`, a
    /// tag at a time, in `text_fold` order (ties by `text`), at most
    /// `limit`; the bool says there are more.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Sqlx`] on read failure.
    pub async fn distinct_values(
        &self,
        id: &str,
        resource: &str,
        field: &str,
        limit: u32,
    ) -> Result<(Vec<String>, bool), StoreError> {
        let rows = sqlx::query(
            "SELECT DISTINCT text_fold, text FROM resource_item_values \
             WHERE plugin_id = ? AND resource = ? AND field = ? AND text IS NOT NULL \
             ORDER BY text_fold, text LIMIT ?",
        )
        .bind(id)
        .bind(resource)
        .bind(field)
        .bind(i64::from(limit) + 1)
        .fetch_all(self.cache.reader())
        .await?;
        let more = rows.len() > limit as usize;
        let values = rows
            .iter()
            .take(limit as usize)
            .map(|r| r.try_get("text"))
            .collect::<Result<_, _>>()?;
        Ok((values, more))
    }

    /// # Errors
    ///
    /// Returns [`StoreError::Sqlx`] or [`StoreError::Corrupt`] on read failure.
    pub async fn count_items(&self, id: &str, resource: &str) -> Result<u64, StoreError> {
        let n: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM resource_items WHERE plugin_id = ? AND resource = ?",
        )
        .bind(id)
        .bind(resource)
        .fetch_one(self.cache.reader())
        .await?;
        u64::try_from(n).map_err(corrupt)
    }

    /// Resource kinds the store holds items or sync state for, sorted.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Sqlx`] on read failure.
    pub async fn known_resources(&self, id: &str) -> Result<Vec<String>, StoreError> {
        let epoch = self.plugin_config_epoch(id).await?;
        Ok(sqlx::query_scalar(
            "SELECT resource FROM resource_items WHERE plugin_id = ?1 \
             UNION SELECT resource FROM resource_sync WHERE plugin_id = ?1 AND config_epoch = ?2 \
             ORDER BY resource",
        )
        .bind(id)
        .bind(epoch)
        .fetch_all(self.cache.reader())
        .await?)
    }
}
