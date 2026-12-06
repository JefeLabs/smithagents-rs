//! How a monitor's target and filter become, per resource, a checked
//! [`Filter`]; and the records of a shape, which use the same translation.
//!
//! A filter on one resource is read as it is written. A filter on a shape
//! names roles: `status` takes categories and becomes that resource's own
//! values of those categories, `health` takes tones and becomes its values of
//! those tones, any other role becomes the field that has it, and
//! `updated_at` is kept. A resource that cannot be filtered that way is left
//! out and named; a category or tone no value has matches nothing there, never
//! everything.

use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::fmt;

use serde_json::{json, Map, Value};
use smithagents_core::monitor::{LeftOut, MonitorTarget, ShapeRecord, ShapeRecords};
use smithagents_plugin_protocol::{
    filter_shows_as_text, Category, Condition, FieldDecl, Filter, FilterError, ResourceDecl, Role,
    Shape, SortDir, Tone, MAX_FILTER_BYTES,
};

use chrono::{DateTime, Utc};

use super::{Watched, MAX_RECORDS_LIMIT};
use crate::store::{ItemsQuery, Store, StoreError};

const UPDATED_AT: &str = "updated_at";

// The sentences a monitor and a listing answer with. None holds a value.
const UNLOADED: &str = "the plugin or resource it watches is not loaded";
const BROKEN_FILTER: &str =
    "the filter no longer fits the resource's fields, so the monitor is not evaluated";
const NOT_A_ROLE: &str = "a filter on a shape names roles: one key is not a role";
const NO_RESOURCE: &str = "the monitor names a resource that no plugin declares";
const NO_SHAPE: &str = "the monitor names a shape this daemon does not know";
const HIDDEN_TEXT: &str = "the filter holds a text that is blank or has a hidden character";
const TOO_LONG: &str = "the filter is longer than 4096 bytes";

/// What a monitor looks at: each resource with its checked filter, what was
/// left out, and whether the monitor cannot be evaluated at all.
///
/// `Debug` is by hand: the sources' plugin ids and resources, the left-out
/// count and `broken`; never a [`Filter`] (its derived `Debug` prints the
/// values).
#[derive(Clone)]
pub struct Resolved {
    /// Each resource the monitor looks at, with its checked filter. A `None`
    /// filter matches nothing there (a category no value has).
    pub sources: Vec<WatchedFilter>,
    pub left_out: Vec<LeftOut>,
    /// Set when the monitor cannot be evaluated at all: a sentence of the
    /// monitors' notes.
    pub broken: Option<&'static str>,
}

/// One resource a monitor looks at. `Debug` is by hand: the plugin id, the
/// resource and whether a filter is set.
#[derive(Clone)]
pub struct WatchedFilter {
    pub watched: Watched,
    pub filter: Option<Filter>,
}

impl fmt::Debug for WatchedFilter {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WatchedFilter")
            .field("plugin_id", &self.watched.plugin_id)
            .field("resource", &self.watched.decl.kind)
            .field("filter_set", &self.filter.is_some())
            .finish()
    }
}

impl fmt::Debug for Resolved {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let sources: Vec<String> = self
            .sources
            .iter()
            .map(|s| format!("{}/{}", s.watched.plugin_id, s.watched.decl.kind))
            .collect();
        f.debug_struct("Resolved")
            .field("sources", &sources)
            .field("left_out", &self.left_out.len())
            .field("broken", &self.broken)
            .finish()
    }
}

impl Resolved {
    fn broken(why: &'static str) -> Self {
        Self {
            sources: Vec::new(),
            left_out: Vec::new(),
            broken: Some(why),
        }
    }
}

/// One key of a shape's filter.
#[derive(Clone, Copy)]
enum Key {
    UpdatedAt,
    Role(Role),
}

/// Why a shape's filter is refused as a whole, whatever the resource.
enum ShapeFilterError {
    NotARole,
    Condition(FilterError),
}

impl fmt::Display for ShapeFilterError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotARole => f.write_str(NOT_A_ROLE),
            Self::Condition(e) => write!(f, "{e}"),
        }
    }
}

/// The keys of a shape's filter, in key order, each with its condition as
/// given. `status` and `health` must give a list of names.
fn shape_keys(raw: &Value) -> Result<Vec<(Key, &Value)>, ShapeFilterError> {
    let object = raw
        .as_object()
        .ok_or(ShapeFilterError::Condition(FilterError::NotAnObject))?;
    let mut keys = Vec::new();
    for (name, value) in object.iter().collect::<BTreeMap<_, _>>() {
        if name == UPDATED_AT {
            keys.push((Key::UpdatedAt, value));
            continue;
        }
        let role = Role::parse(name).ok_or(ShapeFilterError::NotARole)?;
        if matches!(role, Role::Status | Role::Health) && names_of(value).is_none() {
            return Err(ShapeFilterError::Condition(FilterError::WrongCondition {
                field: name.clone(),
                expected: "an array of 1 to 50 strings",
            }));
        }
        keys.push((Key::Role(role), value));
    }
    Ok(keys)
}

/// The 1 to 50 strings of a list of names.
fn names_of(value: &Value) -> Option<Vec<&str>> {
    let names: Option<Vec<&str>> = value.as_array()?.iter().map(Value::as_str).collect();
    names.filter(|n| (1..=50).contains(&n.len()))
}

/// Why one resource has no filter for a shape's.
enum Untranslated {
    /// Left out, with the reason a person reads.
    LeftOut(String),
    /// The filter is wrong whatever the resource.
    Refused(FilterError),
}

/// The checked filter of `keys` on the resource `decl`: `None` matches
/// nothing there.
fn translate(decl: &ResourceDecl, keys: &[(Key, &Value)]) -> Result<Option<Filter>, Untranslated> {
    let mut object = Map::new();
    let mut matches_nothing = false;
    for &(key, value) in keys {
        match key {
            Key::UpdatedAt => {
                Filter::parse(&json!({ UPDATED_AT: value }), decl)
                    .map_err(Untranslated::Refused)?;
                object.insert(UPDATED_AT.to_owned(), value.clone());
            }
            Key::Role(role) => {
                let field = role_field(decl, role)?;
                match condition_for(role, field, value) {
                    Some(condition) => {
                        fits(decl, role, field, &condition)?;
                        object.insert(field.key.clone(), condition);
                    }
                    None => matches_nothing = true,
                }
            }
        }
    }
    if matches_nothing {
        return Ok(None);
    }
    Filter::parse(&Value::Object(object), decl)
        .map(Some)
        .map_err(Untranslated::Refused)
}

/// The field of `decl` that has `role`, when it can be filtered.
fn role_field(decl: &ResourceDecl, role: Role) -> Result<&FieldDecl, Untranslated> {
    let field = decl
        .role_field(role)
        .ok_or_else(|| Untranslated::LeftOut(format!("it has no {} field", role.name())))?;
    if field.filterable {
        Ok(field)
    } else {
        Err(Untranslated::LeftOut(format!(
            "its {} field is not filterable",
            role.name()
        )))
    }
}

/// What `value`, the condition on `role`, is on `field`: for `status` and
/// `health` the field's own values of the named categories or tones, `None`
/// when it has none; for any other role the condition as given.
fn condition_for(role: Role, field: &FieldDecl, value: &Value) -> Option<Value> {
    let wanted = match role {
        Role::Status | Role::Health => names_of(value)?,
        _ => return Some(value.clone()),
    };
    let values: Vec<&str> = field
        .values
        .iter()
        .filter(|v| {
            let word = if role == Role::Status {
                v.category.as_deref()
            } else {
                v.tone.map(Tone::name)
            };
            word.is_some_and(|w| wanted.contains(&w))
        })
        .map(|v| v.value.as_str())
        .collect();
    (!values.is_empty()).then(|| json!(values))
}

/// Whether `condition` fits `field`, which `role` names.
fn fits(
    decl: &ResourceDecl,
    role: Role,
    field: &FieldDecl,
    condition: &Value,
) -> Result<(), Untranslated> {
    Filter::parse(&json!({ field.key.as_str(): condition }), decl)
        .map(|_| ())
        .map_err(|_| {
            Untranslated::LeftOut(format!(
                "its {} field takes another kind of condition",
                role.name()
            ))
        })
}

/// The resources of `shape` among `all`, each with its filter for `keys`,
/// and the ones left out.
fn translate_all(
    all: &[Watched],
    shape: &str,
    keys: &[(Key, &Value)],
) -> Result<Resolved, FilterError> {
    let mut found = Vec::new();
    let mut left_out = Vec::new();
    for w in all
        .iter()
        .filter(|w| w.decl.shape.as_deref() == Some(shape))
    {
        match translate(&w.decl, keys) {
            Ok(filter) => found.push(WatchedFilter {
                watched: w.clone(),
                filter,
            }),
            Err(Untranslated::LeftOut(reason)) => left_out.push(LeftOut {
                plugin_id: w.plugin_id.clone(),
                resource: w.decl.kind.clone(),
                reason,
            }),
            Err(Untranslated::Refused(e)) => return Err(e),
        }
    }
    Ok(Resolved {
        sources: found,
        left_out,
        broken: None,
    })
}

/// What the monitor over `target` with the filter `raw` looks at, among the
/// resources `all` of the plugins.
pub fn resolve(target: &MonitorTarget, raw: &Value, all: &[Watched]) -> Resolved {
    match target {
        MonitorTarget::Resource {
            plugin_id,
            resource,
        } => resolve_resource(plugin_id, resource, raw, all),
        MonitorTarget::Shape { shape } => resolve_shape(shape, raw, all),
    }
}

fn resolve_resource(plugin_id: &str, resource: &str, raw: &Value, all: &[Watched]) -> Resolved {
    let Some(w) = all
        .iter()
        .find(|w| w.plugin_id == plugin_id && w.decl.kind == resource)
    else {
        return Resolved::broken(UNLOADED);
    };
    match Filter::parse(raw, &w.decl) {
        Ok(filter) => Resolved {
            sources: vec![WatchedFilter {
                watched: w.clone(),
                filter: Some(filter),
            }],
            left_out: Vec::new(),
            broken: None,
        },
        Err(_) => Resolved::broken(BROKEN_FILTER),
    }
}

fn resolve_shape(shape: &str, raw: &Value, all: &[Watched]) -> Resolved {
    if Shape::parse(shape).is_none() {
        return Resolved::broken(UNLOADED);
    }
    let Ok(keys) = shape_keys(raw) else {
        return Resolved::broken(BROKEN_FILTER);
    };
    translate_all(all, shape, &keys).unwrap_or_else(|_| Resolved::broken(BROKEN_FILTER))
}

/// Validates a person's target and filter as `POST /v1/monitors` must: the
/// target, the filter's parse, then, as a manifest's, that the filter shows
/// as text and is at most [`MAX_FILTER_BYTES`] as compact JSON.
///
/// # Errors
///
/// The sentence of the `invalid_monitor` row that it breaks (a `String`: the
/// one for a [`FilterError`] names a field key, never a value).
pub fn check_target(target: &MonitorTarget, raw: &Value, all: &[Watched]) -> Result<(), String> {
    match target {
        MonitorTarget::Resource {
            plugin_id,
            resource,
        } => {
            let w = all
                .iter()
                .find(|w| w.plugin_id == *plugin_id && w.decl.kind == *resource)
                .ok_or_else(|| NO_RESOURCE.to_owned())?;
            Filter::parse(raw, &w.decl).map_err(invalid)?;
        }
        MonitorTarget::Shape { shape } => {
            if Shape::parse(shape).is_none() {
                return Err(NO_SHAPE.to_owned());
            }
            let keys = shape_keys(raw).map_err(|e| match e {
                ShapeFilterError::NotARole => NOT_A_ROLE.to_owned(),
                ShapeFilterError::Condition(e) => invalid(e),
            })?;
            check_names_and_time(&keys)?;
            translate_all(all, shape, &keys).map_err(invalid)?;
        }
    }
    if !filter_shows_as_text(raw) {
        return Err(HIDDEN_TEXT.to_owned());
    }
    if raw.to_string().len() > MAX_FILTER_BYTES {
        return Err(TOO_LONG.to_owned());
    }
    Ok(())
}

/// What a person's shape filter must hold whatever the resources: known
/// category and tone names (a typo would never match) and a well-formed
/// `updated_at`, checked once against the built-in field's rules.
fn check_names_and_time(keys: &[(Key, &Value)]) -> Result<(), String> {
    for &(key, value) in keys {
        match key {
            Key::UpdatedAt => {
                let bare: ResourceDecl = serde_json::from_value(
                    json!({"kind": "bare", "label": "bare", "interval_secs": 60}),
                )
                .map_err(|_| BROKEN_FILTER.to_owned())?;
                Filter::parse(&json!({ UPDATED_AT: value }), &bare).map_err(invalid)?;
            }
            Key::Role(role @ (Role::Status | Role::Health)) => {
                let (known, what) = if role == Role::Status {
                    (
                        names_of(value)
                            .is_some_and(|n| n.iter().all(|c| Category::parse(c).is_some())),
                        "category",
                    )
                } else {
                    (
                        names_of(value).is_some_and(|n| n.iter().all(|t| Tone::parse(t).is_some())),
                        "tone",
                    )
                };
                if !known {
                    return Err(format!(
                        "the filter's {} names a {what} this daemon does not know",
                        role.name()
                    ));
                }
            }
            Key::Role(_) => {}
        }
    }
    Ok(())
}

/// The sentence for a filter that does not parse. It names a field of the
/// resource, never a key the client made up: a refusal quotes nothing the
/// client sent.
fn invalid(e: FilterError) -> String {
    match e {
        FilterError::UnknownField(_) => {
            "the filter is not valid: it names a field this resource does not have".to_owned()
        }
        e => format!("the filter is not valid: {e}"),
    }
}

/// Whether anything the monitor watches depends on the clock: a condition
/// with `older_than` or `newer_than`.
pub fn depends_on_time(sources: &[WatchedFilter]) -> bool {
    sources
        .iter()
        .filter_map(|s| s.filter.as_ref())
        .flat_map(Filter::conditions)
        .any(|(_, c)| {
            matches!(
                c,
                Condition::Time {
                    older_than: Some(_),
                    ..
                } | Condition::Time {
                    newer_than: Some(_),
                    ..
                }
            )
        })
}

/// How `GET /v1/records` orders: by title or by when a record was updated.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShapeSort {
    Title(SortDir),
    UpdatedAt(SortDir),
}

impl ShapeSort {
    fn parts(self) -> (&'static str, SortDir) {
        match self {
            ShapeSort::Title(dir) => ("title", dir),
            ShapeSort::UpdatedAt(dir) => (UPDATED_AT, dir),
        }
    }
}

/// Why records of a shape could not be answered.
#[derive(Debug, thiserror::Error)]
pub enum ShapeError {
    #[error("no such shape")]
    UnknownShape,
    /// The translation's or `Filter::parse`'s sentence, which names a role or
    /// a field key, never a value.
    #[error("{0}")]
    BadFilter(String),
    #[error(transparent)]
    Store(#[from] StoreError),
}

/// The first `limit` records of `shape` over every resource of it, in
/// `sort`'s order. `limit` is held to 1 to [`MAX_RECORDS_LIMIT`]; `more` is
/// true when others match.
///
/// # Errors
///
/// [`ShapeError::UnknownShape`] for a shape no `Shape::parse` knows,
/// [`ShapeError::BadFilter`] with the sentence for a filter that is not a
/// role filter, [`ShapeError::Store`] for the store's failure.
pub async fn records_by_shape(
    store: &Store,
    all: &[Watched],
    shape: &str,
    raw: Option<&Value>,
    sort: ShapeSort,
    limit: u32,
    now: DateTime<Utc>,
) -> Result<ShapeRecords, ShapeError> {
    if Shape::parse(shape).is_none() {
        return Err(ShapeError::UnknownShape);
    }
    let none = json!({});
    let keys =
        shape_keys(raw.unwrap_or(&none)).map_err(|e| ShapeError::BadFilter(e.to_string()))?;
    let Resolved {
        sources, left_out, ..
    } = translate_all(all, shape, &keys).map_err(|e| ShapeError::BadFilter(e.to_string()))?;
    let limit = limit.clamp(1, MAX_RECORDS_LIMIT);
    let mut records = Vec::new();
    let mut more = false;
    // A resource whose filter matches nothing is not read.
    for WatchedFilter { watched: w, filter } in sources {
        let Some(filter) = filter else { continue };
        let query = ItemsQuery {
            limit,
            after: None,
            q: None,
            sort: sort.parts(),
            filter: Some(&filter),
            parent: None,
        };
        let page = store.list_items(&w.plugin_id, &w.decl, &query, now).await?;
        more |= page.next.is_some();
        records.extend(page.items.into_iter().map(|item| ShapeRecord {
            plugin_id: w.plugin_id.clone(),
            resource: w.decl.kind.clone(),
            item,
        }));
    }
    Ok(merge(records, sort, limit, more, left_out))
}

/// `records` in `sort`'s order, cut at `limit`.
fn merge(
    mut records: Vec<ShapeRecord>,
    sort: ShapeSort,
    limit: u32,
    more: bool,
    left_out: Vec<LeftOut>,
) -> ShapeRecords {
    records.sort_by(|a, b| compare(a, b, sort));
    let limit = usize::try_from(limit).unwrap_or(usize::MAX);
    let cut = records.len() > limit;
    records.truncate(limit);
    ShapeRecords {
        records,
        more: more || cut,
        left_out,
    }
}

/// Two records in `sort`'s order; ties go by where a record came from, so
/// the order is the same every time.
fn compare(a: &ShapeRecord, b: &ShapeRecord, sort: ShapeSort) -> Ordering {
    let (by, dir) = match sort {
        // As the store orders a title: ignoring (ASCII) case.
        ShapeSort::Title(dir) => (
            a.item
                .title
                .to_ascii_lowercase()
                .cmp(&b.item.title.to_ascii_lowercase()),
            dir,
        ),
        // A record with no time comes first, as the store orders it.
        ShapeSort::UpdatedAt(dir) => (a.item.updated_at.cmp(&b.item.updated_at), dir),
    };
    let by = match dir {
        SortDir::Asc => by,
        SortDir::Desc | _ => by.reverse(),
    };
    by.then_with(|| {
        (&a.plugin_id, &a.resource, &a.item.id).cmp(&(&b.plugin_id, &b.resource, &b.item.id))
    })
}
