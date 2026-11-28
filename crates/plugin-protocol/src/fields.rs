//! The typed fields a resource may declare, so that a member of its items'
//! `fields` can be a column, a sort or a filter. A resource that declares
//! none behaves as before.

use serde::{Deserialize, Serialize};

use crate::vocabulary::Tone;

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
#[serde(deny_unknown_fields)]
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
#[serde(deny_unknown_fields)]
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
