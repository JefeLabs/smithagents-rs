//! How a tool shows one resource, and optionally its children: the
//! manifest's `[[views]]`, and the default view a tool gets when it names a
//! resource instead of a view. A view names columns, a sort and the filters
//! it offers; how a cell is drawn follows from its field's type.

use std::collections::HashSet;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::filter::{Filter, MAX_FILTER_BYTES};
use crate::manifest::{is_dashed_name, is_shown_text, Manifest, ManifestError, ResourceDecl};
use crate::tools::ToolDecl;

/// The most views a plugin declares.
pub(crate) const MAX_VIEWS: usize = 32;
/// The most columns of a view, and of its children.
pub(crate) const MAX_COLUMNS: usize = 16;
/// The most columns of a default view, `title` and `updated_at` included.
const MAX_DEFAULT_COLUMNS: usize = 8;

/// Members of every item a view may show without a declaration.
const BUILT_IN_COLUMNS: [&str; 3] = ["title", "url", "updated_at"];
/// Members of every item a view may sort by without a declaration.
const BUILT_IN_SORTS: [&str; 2] = ["title", "updated_at"];
/// The member of every item a view may offer as a filter without a
/// declaration.
const UPDATED_AT: &str = "updated_at";

/// Which way a sort runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SortDir {
    Asc,
    Desc,
}

impl SortDir {
    /// The way as a manifest and the API write it: `asc` or `desc`.
    pub fn name(self) -> &'static str {
        match self {
            SortDir::Asc => "asc",
            SortDir::Desc => "desc",
        }
    }
}

/// A view's default sort. A manifest that leaves out `dir` means
/// descending.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct SortDecl {
    /// After [`Manifest::parse`], a sortable field of the resource, `title`
    /// or `updated_at`.
    pub by: String,
    #[serde(default = "descending")]
    pub dir: SortDir,
}

fn descending() -> SortDir {
    SortDir::Desc
}

impl Default for SortDecl {
    /// The sort of a view, or of its children, that declares none:
    /// `updated_at`, newest first. The one place that says so.
    fn default() -> SortDecl {
        SortDecl {
            by: UPDATED_AT.to_owned(),
            dir: SortDir::Desc,
        }
    }
}

/// The records a view's row expands to: those of `resource` whose parent
/// `ref` points at the row. One level only.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct ChildrenDecl {
    /// After [`Manifest::parse`], a resource whose parent `ref` has the
    /// view's resource as its `to`.
    pub resource: String,
    /// As a view's, of the children's resource.
    pub columns: Vec<String>,
    /// As a view's, of the children's resource.
    #[serde(default)]
    pub sort: Option<SortDecl>,
}

/// How a tool shows one resource.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct ViewDecl {
    /// `^[a-z][a-z0-9-]{0,31}$` with no `--` and no trailing `-`, unique in
    /// the plugin.
    pub id: String,
    /// A resource kind of the manifest.
    pub resource: String,
    /// In order, 1 to 16: declared fields of the resource, `title`, `url`
    /// or `updated_at`.
    pub columns: Vec<String>,
    /// Without one, the view sorts by `updated_at`, newest first.
    #[serde(default)]
    pub sort: Option<SortDecl>,
    /// The filters the view offers: filterable fields of the resource, or
    /// `updated_at`.
    #[serde(default)]
    pub filters: Vec<String>,
    /// A preset filter in the one filter grammar ([`Filter`]), as the
    /// manifest writes it; [`Manifest::parse`] checks it with
    /// [`Filter::parse`] against the resource.
    #[serde(default, rename = "where")]
    pub filter: Option<Value>,
    #[serde(default)]
    pub children: Option<ChildrenDecl>,
}

impl ViewDecl {
    /// The view's sort, or [`SortDecl::default`] when it declares none.
    pub fn sort_or_default(&self) -> SortDecl {
        self.sort.clone().unwrap_or_default()
    }
}

impl ChildrenDecl {
    /// The children's sort, or [`SortDecl::default`] when they declare
    /// none.
    pub fn sort_or_default(&self) -> SortDecl {
        self.sort.clone().unwrap_or_default()
    }
}

impl Manifest {
    /// The view a tool gets when it names a resource: its id is the kind;
    /// its columns are `title`, then the declared fields in order, then
    /// `updated_at`, 8 at most in all; it sorts by `updated_at`, newest
    /// first; it has no preset filter and offers every filterable field.
    /// `None` when the manifest has no resource `kind`.
    pub fn default_view(&self, kind: &str) -> Option<ViewDecl> {
        let r = self.resource(kind)?;
        let declared = r.fields.iter().map(|f| f.key.clone());
        let columns = std::iter::once("title".to_owned())
            .chain(declared.take(MAX_DEFAULT_COLUMNS - 2))
            .chain(std::iter::once(UPDATED_AT.to_owned()))
            .collect();
        Some(ViewDecl {
            id: r.kind.clone(),
            resource: r.kind.clone(),
            columns,
            sort: Some(SortDecl::default()),
            filters: r
                .fields
                .iter()
                .filter(|f| f.filterable)
                .map(|f| f.key.clone())
                .collect(),
            filter: None,
            children: None,
        })
    }

    /// The view `tool` opens: the declared view it names, or the default
    /// view of the resource it names. `Some` for every tool of a parsed
    /// manifest.
    pub fn tool_view(&self, tool: &ToolDecl) -> Option<ViewDecl> {
        match (&tool.view, &tool.resource) {
            (Some(id), None) => self.views.iter().find(|v| &v.id == id).cloned(),
            (None, Some(kind)) => self.default_view(kind),
            _ => None,
        }
    }
}

/// Checks every view against the resources. Runs once their fields are
/// checked, so that the fields a role or a parent makes filterable are.
pub(crate) fn check_views(m: &Manifest) -> Result<(), ManifestError> {
    if m.views.len() > MAX_VIEWS {
        return Err(ManifestError::TooManyViews);
    }
    let mut seen = HashSet::new();
    for v in &m.views {
        if !is_view_id(&v.id) {
            return Err(ManifestError::BadViewId(v.id.clone()));
        }
        if !seen.insert(v.id.as_str()) {
            return Err(ManifestError::DuplicateView(v.id.clone()));
        }
        let at = format!("view {:?}", v.id);
        let r = named_resource(m, &v.resource, &at)?;
        check_columns(r, &v.columns, &at)?;
        check_sort(r, v.sort.as_ref(), &at)?;
        if let Some(key) = v.filters.iter().find(|key| !offers_filter(r, key)) {
            return Err(ManifestError::NotFilterable {
                view: v.id.clone(),
                field: key.clone(),
            });
        }
        check_once(&v.filters, &at, "filters")?;
        if let Some(raw) = &v.filter {
            Filter::parse(raw, r).map_err(|error| ManifestError::BadFilter {
                view: v.id.clone(),
                error,
            })?;
            if !shows_as_text(raw) {
                return Err(ManifestError::BadFilterText { view: v.id.clone() });
            }
            // As a client sends it to the items route: compact JSON.
            if raw.to_string().len() > MAX_FILTER_BYTES {
                return Err(ManifestError::FilterTooLong { view: v.id.clone() });
            }
        }
        if let Some(children) = &v.children {
            let at = format!("view {:?} children", v.id);
            let child = named_resource(m, &children.resource, &at)?;
            let parent = child.parent_field().and_then(|f| f.to.as_deref());
            if parent != Some(v.resource.as_str()) {
                return Err(ManifestError::NotChildren {
                    view: v.id.clone(),
                    resource: children.resource.clone(),
                });
            }
            check_columns(child, &children.columns, &at)?;
            check_sort(child, children.sort.as_ref(), &at)?;
        }
    }
    Ok(())
}

/// Whether every text of a preset filter passes the check a label does:
/// the app may show a preset's values as they are written. Its keys (field
/// keys and condition names) and each text's length are checked by
/// [`Filter::parse`].
fn shows_as_text(value: &Value) -> bool {
    match value {
        Value::String(text) => is_shown_text(text, usize::MAX),
        Value::Array(items) => items.iter().all(shows_as_text),
        Value::Object(members) => members.values().all(shows_as_text),
        Value::Null | Value::Bool(_) | Value::Number(_) => true,
    }
}

/// `^[a-z][a-z0-9-]{0,31}$` with no `--` and no trailing `-`.
fn is_view_id(id: &str) -> bool {
    id.len() <= 32 && is_dashed_name(id)
}

/// The resource `kind` that the view part `at` names.
fn named_resource<'m>(
    m: &'m Manifest,
    kind: &str,
    at: &str,
) -> Result<&'m ResourceDecl, ManifestError> {
    m.resource(kind)
        .ok_or_else(|| ManifestError::UnknownViewResource {
            at: at.to_owned(),
            resource: kind.to_owned(),
        })
}

/// The columns of the view part `at`, of resource `r`.
fn check_columns(r: &ResourceDecl, columns: &[String], at: &str) -> Result<(), ManifestError> {
    if columns.is_empty() {
        return Err(ManifestError::NoColumns { at: at.to_owned() });
    }
    if columns.len() > MAX_COLUMNS {
        return Err(ManifestError::TooManyColumns { at: at.to_owned() });
    }
    let shown = |key: &str| BUILT_IN_COLUMNS.contains(&key) || r.field(key).is_some();
    if let Some(key) = columns.iter().find(|key| !shown(key)) {
        return Err(ManifestError::UnknownColumn {
            at: at.to_owned(),
            column: key.clone(),
        });
    }
    check_once(columns, at, "columns")
}

/// That no key of the list `list` of the view part `at` is there twice.
fn check_once(keys: &[String], at: &str, list: &'static str) -> Result<(), ManifestError> {
    let mut seen = HashSet::new();
    match keys.iter().find(|key| !seen.insert(key.as_str())) {
        Some(key) => Err(ManifestError::DuplicateViewEntry {
            at: at.to_owned(),
            list,
            key: key.clone(),
        }),
        None => Ok(()),
    }
}

/// The sort of the view part `at`, of resource `r`.
fn check_sort(r: &ResourceDecl, sort: Option<&SortDecl>, at: &str) -> Result<(), ManifestError> {
    let Some(sort) = sort else {
        return Ok(());
    };
    let key = sort.by.as_str();
    if BUILT_IN_SORTS.contains(&key) || r.field(key).is_some_and(|f| f.sortable) {
        Ok(())
    } else {
        Err(ManifestError::NotSortable {
            at: at.to_owned(),
            field: sort.by.clone(),
        })
    }
}

/// Whether a view of `r` may offer a filter on `key`.
fn offers_filter(r: &ResourceDecl, key: &str) -> bool {
    key == UPDATED_AT || r.field(key).is_some_and(|f| f.filterable)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_rule_sentences_state_the_limits_in_force() {
        let states = |e: ManifestError, limit: usize| {
            let rule = e.rule();
            assert!(rule.contains(&format!(" {limit} ")), "{rule}");
        };
        states(ManifestError::TooManyViews, MAX_VIEWS);
        states(
            ManifestError::TooManyColumns { at: String::new() },
            MAX_COLUMNS,
        );
        states(
            ManifestError::FilterTooLong {
                view: String::new(),
            },
            MAX_FILTER_BYTES,
        );
    }
}
