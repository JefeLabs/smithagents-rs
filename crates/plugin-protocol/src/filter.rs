//! The one filter grammar over a resource's typed fields, used by a view's
//! `where`, by the API and later by monitors. A filter is an object of field
//! key to condition, all of which must hold: there is no "or" between fields
//! and no expression.

use std::collections::BTreeMap;

use chrono::{DateTime, SecondsFormat, Utc};
use serde_json::{Map, Value};

use crate::fields::{FieldType, BUILT_IN_FIELDS};
use crate::manifest::ResourceDecl;

/// The version of the grammar this build reads, which the catalog states.
/// It goes up when a filter that one build reads would mean something else
/// to another. A new kind of condition, which an older build refuses, does
/// not raise it.
pub const FILTER_GRAMMAR: u32 = 1;

/// The most bytes of a filter as JSON: the items route's `filter`, and a
/// view's `where` written as compact JSON, so that every preset a manifest
/// loads can be sent to the route as it is.
pub const MAX_FILTER_BYTES: usize = 4096;

/// The conditions one filter may hold.
const MAX_CONDITIONS: usize = 8;
/// The values a [`Condition::AnyOf`] may list.
const MAX_ANY_OF: usize = 50;
/// The characters of one of those values.
const MAX_VALUE_CHARS: usize = 128;
/// The characters of a [`Condition::Contains`].
const MAX_CONTAINS_CHARS: usize = 256;
/// The bytes of a [`Condition::Ref`].
const MAX_REF_BYTES: usize = 4096;

/// The member of every item that filters without a declaration.
const UPDATED_AT: &str = "updated_at";

/// A length of time as a filter writes it: `^[1-9][0-9]{0,3}(m|h|d|w)$`, in
/// minutes, hours, days or weeks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct Span {
    /// A `u64`: the longest span, `9999w`, is more seconds than a `u32`
    /// holds.
    pub secs: u64,
}

impl Span {
    /// Constructs a [`Span`] from `secs` seconds.
    pub fn from_secs(secs: u64) -> Self {
        Self { secs }
    }

    /// `None` for text not of that form.
    pub fn parse(text: &str) -> Option<Span> {
        let (unit, digits) = text.as_bytes().split_last()?;
        let unit_secs: u64 = match unit {
            b'm' => 60,
            b'h' => 3_600,
            b'd' => 86_400,
            b'w' => 604_800,
            _ => return None,
        };
        if !matches!(digits.first(), Some(b'1'..=b'9'))
            || digits.len() > 4
            || !digits.iter().all(u8::is_ascii_digit)
        {
            return None;
        }
        // At most 9999 of at most 604 800 seconds: no overflow.
        let count = digits
            .iter()
            .fold(0u64, |n, d| n * 10 + u64::from(d - b'0'));
        Some(Span {
            secs: count * unit_secs,
        })
    }
}

/// What one field's value must be for an item to match. Which condition a
/// field takes follows from its type. A later build may know more.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum Condition {
    /// enum, tags: any of these values.
    AnyOf(Vec<String>),
    /// bool.
    Is(bool),
    /// text, link: the value holds this text, ignoring case.
    Contains(String),
    /// number: either bound may be absent, not both.
    Range { min: Option<f64>, max: Option<f64> },
    /// datetime: at least one of the four. `older_than` and `newer_than`
    /// are measured back from the time of the query.
    Time {
        after: Option<DateTime<Utc>>,
        before: Option<DateTime<Utc>>,
        older_than: Option<Span>,
        newer_than: Option<Span>,
    },
    /// ref: a record id.
    Ref(String),
}

/// A checked filter: each key is a filterable field of the resource it was
/// parsed against, with the condition its type takes.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Filter {
    /// Ordered by key, so that [`Filter::canonical`] does not depend on the
    /// order the keys came in.
    conditions: BTreeMap<String, Condition>,
}

impl Filter {
    /// `raw` is a JSON object of field key to condition, in the forms of the
    /// spec's table (section 4.4). `updated_at` is always filterable.
    ///
    /// # Errors
    ///
    /// [`FilterError::NotAnObject`] and [`FilterError::TooManyConditions`]
    /// for the filter as a whole; otherwise the error of the first key, in
    /// key order, that is not a filterable field or whose condition does not
    /// fit its type or a limit.
    pub fn parse(raw: &Value, resource: &ResourceDecl) -> Result<Filter, FilterError> {
        let object = raw.as_object().ok_or(FilterError::NotAnObject)?;
        if object.len() > MAX_CONDITIONS {
            return Err(FilterError::TooManyConditions);
        }
        let mut conditions = BTreeMap::new();
        // In key order: a JSON object here keeps the order it was written in,
        // and the same filter should be refused the same way however it was.
        for (key, value) in object.iter().collect::<BTreeMap<_, _>>() {
            let ty = filterable_type(resource, key)?;
            conditions.insert(key.clone(), condition(key, ty, value)?);
        }
        Ok(Filter { conditions })
    }

    /// Each field key and its condition, in key order.
    pub fn conditions(&self) -> impl Iterator<Item = (&str, &Condition)> {
        self.conditions.iter().map(|(k, c)| (k.as_str(), c))
    }

    pub fn is_empty(&self) -> bool {
        self.conditions.is_empty()
    }

    /// The same text for the same filter, whatever order its keys came in:
    /// compact JSON with the field keys in order, times in UTC, spans in
    /// seconds, and the values of each `AnyOf` sorted and listed once. It
    /// identifies a filter; it is not meant to be parsed back.
    pub fn canonical(&self) -> String {
        let object: Map<String, Value> = self
            .conditions
            .iter()
            .map(|(key, c)| (key.clone(), canonical_condition(c)))
            .collect();
        Value::Object(object).to_string()
    }
}

/// Why a filter was refused. `Display` names the field key and never a
/// value. A later build may refuse a filter for a reason this one does not
/// have: the set of variants can grow.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
#[non_exhaustive]
pub enum FilterError {
    #[error("a filter must be an object of field keys to conditions")]
    NotAnObject,
    #[error("a filter has more than {max} conditions", max = MAX_CONDITIONS)]
    TooManyConditions,
    #[error("filter: {0:?} is not a field of this resource")]
    UnknownField(String),
    #[error("filter: field {0:?} is not filterable")]
    NotFilterable(String),
    #[error("filter: field {field:?} takes {expected}")]
    WrongCondition {
        field: String,
        expected: &'static str,
    },
    #[error("filter: field {0:?}: a span is 1 to 9999 followed by m, h, d or w")]
    BadSpan(String),
    #[error("filter: field {0:?}: a time is an RFC 3339 string")]
    BadTime(String),
    #[error("filter: field {0:?} lists more than {max} values", max = MAX_ANY_OF)]
    TooManyValues(String),
    #[error("filter: field {0:?} has a value that is too long")]
    ValueTooLong(String),
}

/// The type of the field `key` if it can be filtered on: a declared field
/// marked filterable, or `updated_at`.
fn filterable_type(resource: &ResourceDecl, key: &str) -> Result<FieldType, FilterError> {
    if key == UPDATED_AT {
        return Ok(FieldType::Datetime);
    }
    match resource.field(key) {
        Some(f) if f.filterable => Ok(f.ty),
        Some(_) => Err(FilterError::NotFilterable(key.to_owned())),
        None if BUILT_IN_FIELDS.contains(&key) => Err(FilterError::NotFilterable(key.to_owned())),
        None => Err(FilterError::UnknownField(key.to_owned())),
    }
}

/// The form a field of type `ty` takes, for [`FilterError::WrongCondition`].
fn expected(ty: FieldType) -> &'static str {
    match ty {
        FieldType::Enum | FieldType::Tags => "an array of 1 to 50 strings",
        FieldType::Bool => "true or false",
        FieldType::Text | FieldType::Link => {
            "an object with only \"contains\", a string of 1 to 256 characters"
        }
        FieldType::Number => {
            "an object with a number \"min\", a number \"max\", or both, and nothing else"
        }
        FieldType::Datetime => {
            "an object with one or more of \"after\", \"before\" (RFC 3339 strings), \"older_than\" and \"newer_than\" (spans such as \"3d\"), and nothing else"
        }
        FieldType::Ref => "a record id: a string of 1 to 4096 bytes",
    }
}

/// The condition `value` writes for the field `key` of type `ty`.
fn condition(key: &str, ty: FieldType, value: &Value) -> Result<Condition, FilterError> {
    let wrong = || FilterError::WrongCondition {
        field: key.to_owned(),
        expected: expected(ty),
    };
    let too_long = || FilterError::ValueTooLong(key.to_owned());
    match ty {
        FieldType::Enum | FieldType::Tags => {
            let items = value.as_array().ok_or_else(wrong)?;
            if items.len() > MAX_ANY_OF {
                return Err(FilterError::TooManyValues(key.to_owned()));
            }
            if items.is_empty() {
                return Err(wrong());
            }
            let values = items
                .iter()
                .map(|item| {
                    let text = item.as_str().ok_or_else(wrong)?;
                    if text.chars().count() > MAX_VALUE_CHARS {
                        return Err(too_long());
                    }
                    Ok(text.to_owned())
                })
                .collect::<Result<_, _>>()?;
            Ok(Condition::AnyOf(values))
        }
        FieldType::Bool => value.as_bool().map(Condition::Is).ok_or_else(wrong),
        FieldType::Text | FieldType::Link => {
            let object = value
                .as_object()
                .filter(|o| o.len() == 1)
                .ok_or_else(wrong)?;
            let text = object
                .get("contains")
                .and_then(Value::as_str)
                .filter(|t| !t.is_empty())
                .ok_or_else(wrong)?;
            if text.chars().count() > MAX_CONTAINS_CHARS {
                return Err(too_long());
            }
            Ok(Condition::Contains(text.to_owned()))
        }
        FieldType::Number => {
            let (mut min, mut max) = (None, None);
            for (name, bound) in value.as_object().ok_or_else(wrong)? {
                // A TOML `inf` or `nan` reaches here as null, which is no
                // number; the check is for a `Value` built some other way.
                let bound = bound.as_f64().filter(|n| n.is_finite()).ok_or_else(wrong)?;
                match name.as_str() {
                    "min" => min = Some(bound),
                    "max" => max = Some(bound),
                    _ => return Err(wrong()),
                }
            }
            if min.is_none() && max.is_none() {
                return Err(wrong());
            }
            Ok(Condition::Range { min, max })
        }
        FieldType::Datetime => {
            let object = value
                .as_object()
                .filter(|o| !o.is_empty())
                .ok_or_else(wrong)?;
            let (mut after, mut before, mut older_than, mut newer_than) = (None, None, None, None);
            let time = |text: &str| {
                DateTime::parse_from_rfc3339(text)
                    .map(|t| t.with_timezone(&Utc))
                    .map_err(|_| FilterError::BadTime(key.to_owned()))
            };
            let span =
                |text: &str| Span::parse(text).ok_or_else(|| FilterError::BadSpan(key.to_owned()));
            // In key order, as in `Filter::parse`, so that two bad members
            // give the same error however they were written.
            for (name, bound) in object.iter().collect::<BTreeMap<_, _>>() {
                // A TOML date literal reaches here as an object, not a string.
                let text = bound.as_str().ok_or_else(wrong)?;
                match name.as_str() {
                    "after" => after = Some(time(text)?),
                    "before" => before = Some(time(text)?),
                    "older_than" => older_than = Some(span(text)?),
                    "newer_than" => newer_than = Some(span(text)?),
                    _ => return Err(wrong()),
                }
            }
            Ok(Condition::Time {
                after,
                before,
                older_than,
                newer_than,
            })
        }
        FieldType::Ref => {
            let id = value
                .as_str()
                .filter(|id| !id.is_empty())
                .ok_or_else(wrong)?;
            if id.len() > MAX_REF_BYTES {
                return Err(too_long());
            }
            Ok(Condition::Ref(id.to_owned()))
        }
    }
}

/// `condition` in the grammar's own form, except that times are in UTC,
/// spans are seconds, and the values of an `AnyOf` are sorted and listed
/// once, so that conditions that select the same items give the same text.
/// The members of an object are listed in alphabetical order: a JSON object
/// keeps the order it is built in or sorts its keys, depending on how the
/// crate was built, and either way this gives the same text.
fn canonical_condition(condition: &Condition) -> Value {
    let object = |members: Vec<(&str, Option<Value>)>| {
        Value::Object(
            members
                .into_iter()
                .filter_map(|(name, v)| Some((name.to_owned(), v?)))
                .collect(),
        )
    };
    let time = |t: &Option<DateTime<Utc>>| {
        t.map(|t| Value::from(t.to_rfc3339_opts(SecondsFormat::AutoSi, true)))
    };
    let span = |s: &Option<Span>| s.map(|s| Value::from(s.secs));
    match condition {
        Condition::AnyOf(values) => {
            let mut values: Vec<&str> = values.iter().map(String::as_str).collect();
            values.sort_unstable();
            values.dedup();
            Value::from(values)
        }
        Condition::Is(b) => Value::Bool(*b),
        Condition::Contains(text) => object(vec![("contains", Some(Value::from(text.clone())))]),
        Condition::Range { min, max } => object(vec![
            ("max", max.map(Value::from)),
            ("min", min.map(Value::from)),
        ]),
        Condition::Time {
            after,
            before,
            older_than,
            newer_than,
        } => object(vec![
            ("after", time(after)),
            ("before", time(before)),
            ("newer_than", span(newer_than)),
            ("older_than", span(older_than)),
        ]),
        Condition::Ref(id) => Value::from(id.clone()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_expected_forms_state_the_limits_in_force() {
        let states = |ty, limit: usize| expected(ty).contains(&format!(" {limit} "));
        assert!(states(FieldType::Enum, MAX_ANY_OF));
        assert!(states(FieldType::Tags, MAX_ANY_OF));
        assert!(states(FieldType::Text, MAX_CONTAINS_CHARS));
        assert!(states(FieldType::Link, MAX_CONTAINS_CHARS));
        assert!(states(FieldType::Ref, MAX_REF_BYTES));
    }
}
