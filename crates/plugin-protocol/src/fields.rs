//! The typed fields a resource may declare, so that a member of its items'
//! `fields` can be a column, a sort or a filter. A resource that declares
//! none behaves as before.

use chrono::{DateTime, TimeZone};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::manifest::ResourceDecl;
use crate::vocabulary::Tone;
use smithagents_plugin_sdk::{is_web_url, Item};

/// The tags one `tags` value may hold.
pub(crate) const MAX_TAGS: usize = 50;
/// The characters of one tag.
pub(crate) const MAX_TAG_CHARS: usize = 128;
/// The bytes of a `ref` value: the most an item's id may have.
const MAX_REF_BYTES: usize = 4096;
/// The most bytes of a `text`, `enum` or `link` value that is kept for
/// queries. A longer one fits its type and stays in the record, but is not
/// indexed: a sort would put it whole in a page token, and a field's values
/// list would hold it. A `ref` has [`MAX_REF_BYTES`] instead, since a
/// child must still be found by its parent's id.
const MAX_INDEXED_TEXT_BYTES: usize = 1024;

/// What a field's value is. A later build may know more types.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum FieldType {
    /// A string.
    Text,
    /// A finite number.
    Number,
    Bool,
    /// An RFC 3339 string, compared as an instant.
    Datetime,
    /// A string; `values` lists the known ones, and others are kept.
    Enum,
    /// An array of strings.
    Tags,
    /// An absolute `http` or `https` URL.
    Link,
    /// The id of a record of this plugin, of the resource `to` names.
    Ref,
}

impl FieldType {
    /// The type as a manifest writes it: `text`, `number`, `bool`,
    /// `datetime`, `enum`, `tags`, `link` or `ref`.
    pub fn name(self) -> &'static str {
        match self {
            FieldType::Text => "text",
            FieldType::Number => "number",
            FieldType::Bool => "bool",
            FieldType::Datetime => "datetime",
            FieldType::Enum => "enum",
            FieldType::Tags => "tags",
            FieldType::Link => "link",
            FieldType::Ref => "ref",
        }
    }
}

/// A value an `enum` field is known to take.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct EnumValue {
    /// The value as the plugin's items give it: 1 to 128 characters.
    pub value: String,
    pub label: String,
    #[serde(default)]
    pub tone: Option<Tone>,
    /// A [`Category`](crate::Category) by name, for a field with the
    /// `status` role. One this build does not know loads and is noted.
    #[serde(default)]
    pub category: Option<String>,
}

/// A member of a resource's items' `fields`, and what its value is.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct FieldDecl {
    /// The key in an item's `fields`: see [`FieldDecl::is_valid_key`].
    pub key: String,
    pub label: String,
    #[serde(rename = "type")]
    pub ty: FieldType,
    /// A [`Role`](crate::Role) by name. One this build does not know loads,
    /// is noted, and changes nothing.
    #[serde(default)]
    pub role: Option<String>,
    #[serde(default)]
    pub sortable: bool,
    /// After [`Manifest::parse`](crate::Manifest::parse), also true for a
    /// field with the `status` or `health` role and for the parent `ref`,
    /// whatever the manifest says.
    #[serde(default)]
    pub filterable: bool,
    /// The known values of an `enum` field; only an `enum` may list them.
    #[serde(default)]
    pub values: Vec<EnumValue>,
    /// A `ref` field's resource kind, which it needs; only a `ref` may name
    /// one.
    #[serde(default)]
    pub to: Option<String>,
    /// Whether this `ref` names the record's parent. At most one field of a
    /// resource is its parent, and only a `ref` may be.
    #[serde(default)]
    pub parent: bool,
}

impl FieldDecl {
    /// `^[a-z][a-z0-9_]{0,63}$`
    pub fn is_valid_key(key: &str) -> bool {
        let b = key.as_bytes();
        b.len() <= 64
            && b.first().is_some_and(u8::is_ascii_lowercase)
            && b.iter()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'_')
    }

    /// Sortable or filterable: its values are kept for queries.
    pub fn indexed(&self) -> bool {
        self.sortable || self.filterable
    }
}

/// Members of every item, usable in views without a declaration.
pub const BUILT_IN_FIELDS: [&str; 4] = ["id", "title", "url", "updated_at"];

/// A value in an item's `fields` that does not fit its declared type.
/// `Display` names the item and the field, never the value. A later build
/// may say more: the set of members can grow.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
#[error("item {item_id:?}: field {field:?} is not {}", .expected.name())]
#[non_exhaustive]
pub struct FieldError {
    pub item_id: String,
    /// The field's key.
    pub field: String,
    /// The field's declared type.
    pub expected: FieldType,
}

/// One stored value of an indexed field, for sorting and filtering. A later
/// build may keep more: the set of members can grow.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct IndexValue {
    /// The field's key.
    pub field: String,
    /// A tag's position in its `tags` value, which gives one value per tag;
    /// 0 for every other type.
    pub ord: u32,
    /// A `number`; a `bool` as 0 or 1; a `datetime` as Unix seconds with
    /// their fraction.
    pub num: Option<f64>,
    /// A `text`, `enum`, `link` or `ref` value, or one tag.
    pub text: Option<String>,
}

/// An instant as the [`IndexValue::num`] of a `datetime` value holds it:
/// Unix seconds with their fraction, whatever its offset. A store puts a
/// filter's time bounds on this scale with it too, so that a value at a
/// bound compares equal to the bound.
pub fn unix_secs<Tz: TimeZone>(t: &DateTime<Tz>) -> f64 {
    // The seconds from 1970 to any time chrono can hold are fewer than
    // 2^53, so an `f64` holds them exactly.
    t.timestamp() as f64 + f64::from(t.timestamp_subsec_nanos()) / 1e9
}

/// What a value that fits its field's type keeps for queries.
enum Fitted<'a> {
    Num(f64),
    Text(&'a str),
    Tags(Vec<&'a str>),
}

/// What `value` keeps if it fits `ty`; `None` if it does not.
fn fitted(ty: FieldType, value: &Value) -> Option<Fitted<'_>> {
    match ty {
        FieldType::Text | FieldType::Enum => value.as_str().map(Fitted::Text),
        FieldType::Ref => value
            .as_str()
            .filter(|id| !id.is_empty() && id.len() <= MAX_REF_BYTES)
            .map(Fitted::Text),
        FieldType::Link => value
            .as_str()
            .filter(|url| is_web_url(url))
            .map(Fitted::Text),
        FieldType::Number => value.as_f64().filter(|n| n.is_finite()).map(Fitted::Num),
        FieldType::Bool => value.as_bool().map(|b| Fitted::Num(f64::from(u8::from(b)))),
        FieldType::Datetime => {
            let time = DateTime::parse_from_rfc3339(value.as_str()?).ok()?;
            Some(Fitted::Num(unix_secs(&time)))
        }
        FieldType::Tags => {
            let tags = value.as_array().filter(|tags| tags.len() <= MAX_TAGS)?;
            tags.iter()
                .map(|tag| {
                    tag.as_str()
                        .filter(|tag| tag.chars().count() <= MAX_TAG_CHARS)
                })
                .collect::<Option<_>>()
                .map(Fitted::Tags)
        }
    }
}

/// Whether `text`, the value of a field of type `ty`, is a `text`, `enum` or
/// `link` value longer than [`MAX_INDEXED_TEXT_BYTES`]. A `ref`'s limit is
/// applied by [`fitted`]; a tag's is in characters, and far below.
fn too_long_to_index(ty: FieldType, text: &str) -> bool {
    matches!(ty, FieldType::Text | FieldType::Enum | FieldType::Link)
        && text.len() > MAX_INDEXED_TEXT_BYTES
}

/// What [`ResourceDecl::fingerprint`] covers of one field.
#[derive(Serialize)]
struct StoredField<'a> {
    key: &'a str,
    #[serde(rename = "type")]
    ty: &'static str,
    #[serde(skip_serializing_if = "is_false")]
    sortable: bool,
    #[serde(skip_serializing_if = "is_false")]
    filterable: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    to: Option<&'a str>,
    #[serde(skip_serializing_if = "is_false")]
    parent: bool,
}

// `skip_serializing_if` passes a reference.
fn is_false(b: &bool) -> bool {
    !b
}

impl ResourceDecl {
    /// Checks that every declared field present in `item.fields` fits its
    /// type. An absent key and `null` are "no value". Undeclared keys are not
    /// looked at. An enum takes any string, listed or not.
    ///
    /// # Errors
    ///
    /// [`FieldError`] for the first field, in the order they are declared,
    /// whose value does not fit: `text` and `enum` take a string; `ref` a
    /// string of 1 to 4096 bytes; `number` a finite number; `bool` true or
    /// false; `datetime` an RFC 3339 string; `tags` an array of at most 50
    /// strings of at most 128 characters each; `link` an absolute `http` or
    /// `https` URL written plainly, as [`Item::url`] is.
    pub fn check_item(&self, item: &Item) -> Result<(), FieldError> {
        for f in &self.fields {
            match item.fields.get(&f.key) {
                None | Some(Value::Null) => {}
                Some(value) if fitted(f.ty, value).is_some() => {}
                Some(_) => {
                    return Err(FieldError {
                        item_id: item.id.clone(),
                        field: f.key.clone(),
                        expected: f.ty,
                    })
                }
            }
        }
        Ok(())
    }

    /// The values of the indexed fields ([`FieldDecl::indexed`]), in the
    /// order they are declared. A value that does not fit its type, as
    /// [`ResourceDecl::check_item`] judges it, is left out: it reads as "no
    /// value". So is a `text`, `enum` or `link` value longer than 1024
    /// bytes, which fits. This never fails.
    pub fn index_values(&self, item: &Item) -> Vec<IndexValue> {
        let mut values = Vec::new();
        for f in self.fields.iter().filter(|f| f.indexed()) {
            let Some(fitted) = item.fields.get(&f.key).and_then(|v| fitted(f.ty, v)) else {
                continue;
            };
            let value = |ord, num, text: Option<&str>| IndexValue {
                field: f.key.clone(),
                ord,
                num,
                text: text.map(str::to_owned),
            };
            match fitted {
                Fitted::Num(n) => values.push(value(0, Some(n), None)),
                Fitted::Text(t) if too_long_to_index(f.ty, t) => {}
                Fitted::Text(t) => values.push(value(0, None, Some(t))),
                // At most 50 tags: the position fits.
                Fitted::Tags(tags) => values.extend(
                    (0u32..)
                        .zip(tags)
                        .map(|(ord, tag)| value(ord, None, Some(tag))),
                ),
            }
        }
        values
    }

    /// Changes exactly when what is stored for queries would: each field's
    /// key, type, sortable, filterable, `to` and `parent`. A field that is
    /// not indexed counts too, since its type decides which items are
    /// refused. Empty when the resource declares no fields. Labels, tones,
    /// roles and categories do not change it, nor the order the fields are
    /// declared in; except that a `status` or `health` role makes its field
    /// filterable after [`Manifest::parse`](crate::Manifest::parse), so
    /// giving one of those roles to a field the manifest does not mark
    /// filterable, or taking it from one, does.
    ///
    /// The text is compact JSON, the same whichever features this crate is
    /// built with. It identifies a declaration; it is not meant to be parsed
    /// back.
    pub fn fingerprint(&self) -> String {
        if self.fields.is_empty() {
            return String::new();
        }
        stored_fields(self.fields.iter())
    }
}

/// What is stored for queries about `fields`, as compact JSON sorted by key:
/// the form of [`ResourceDecl::fingerprint`], and of the overlay a person's
/// overrides add to it, so the two cannot drift.
pub(crate) fn stored_fields<'a>(fields: impl Iterator<Item = &'a FieldDecl>) -> String {
    let mut stored: Vec<StoredField<'_>> = fields
        .map(|f| StoredField {
            key: &f.key,
            ty: f.ty.name(),
            sortable: f.sortable,
            filterable: f.filterable,
            to: f.to.as_deref(),
            parent: f.parent,
        })
        .collect();
    stored.sort_by_key(|f| f.key);
    // A list of structs, whose members serialise in the order they are
    // declared here: no JSON object's own order is involved. Serialising
    // these types cannot fail.
    serde_json::to_string(&stored).unwrap_or_default()
}
