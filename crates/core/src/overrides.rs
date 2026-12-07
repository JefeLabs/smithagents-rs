//! A person's overrides of one plugin's vocabulary, as they cross the wire
//! (`GET` and `PUT /v1/plugins/{id}/vocabulary`). The rules that say what an
//! override may declare live in `smithagents_plugin_protocol`; these types
//! only carry the entries, and a misspelt member is refused, never dropped.
//!
//! The four types of the entries ([`VocabularyOverrides`],
//! [`ResourceOverrides`], [`FieldOverride`] and [`ValueOverride`]) refuse a
//! member they do not know, and `GET` answers with them: a member added to one
//! later needs a `PROTOCOL` raise, as an older client could not read the
//! answer. [`PluginVocabulary`], the answer's wrapper, accepts members it does
//! not know.

use serde::{Deserialize, Serialize};
use smithagents_plugin_protocol as protocol;

/// The overrides of every resource of one plugin, as one daemon keeps them.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct VocabularyOverrides {
    #[serde(default)]
    pub resources: Vec<ResourceOverrides>,
}

/// The overrides of one resource, named by its kind.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct ResourceOverrides {
    pub kind: String,
    #[serde(default)]
    pub fields: Vec<FieldOverride>,
    #[serde(default)]
    pub values: Vec<ValueOverride>,
}

/// A field: a new one (a label and a type) or a role for one the manifest
/// declares (the role alone).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct FieldOverride {
    pub key: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(rename = "type", default, skip_serializing_if = "Option::is_none")]
    pub ty: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
}

/// A value of an `enum` field, listed with a category and a label. The
/// category counts only on the field with the `status` role; on any other
/// `enum` field (a `health` one included) it is still required, and nothing
/// reads it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct ValueOverride {
    pub field: String,
    pub value: String,
    pub category: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

/// `GET` and `PUT /v1/plugins/{id}/vocabulary`: this daemon's overrides of
/// the plugin, as stored; a sentence for each entry this daemon does not
/// apply now (`not_honoured`); and a sentence for each applied entry that
/// works only in part (`notes`: a field given `health` whose values carry no
/// tone matches no query by shape).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct PluginVocabulary {
    pub overrides: VocabularyOverrides,
    pub not_honoured: Vec<String>,
    pub notes: Vec<String>,
}

impl VocabularyOverrides {
    /// No entry in any resource.
    pub fn is_empty(&self) -> bool {
        self.resources
            .iter()
            .all(|r| r.fields.is_empty() && r.values.is_empty())
    }
}

impl From<&VocabularyOverrides> for protocol::Overrides {
    fn from(overrides: &VocabularyOverrides) -> Self {
        protocol::Overrides {
            resources: overrides
                .resources
                .iter()
                .map(|r| protocol::ResourceOverrides {
                    kind: r.kind.clone(),
                    fields: r
                        .fields
                        .iter()
                        .map(|f| protocol::FieldOverride {
                            key: f.key.clone(),
                            label: f.label.clone(),
                            ty: f.ty.clone(),
                            role: f.role.clone(),
                        })
                        .collect(),
                    values: r
                        .values
                        .iter()
                        .map(|v| protocol::ValueOverride {
                            field: v.field.clone(),
                            value: v.value.clone(),
                            category: v.category.clone(),
                            label: v.label.clone(),
                        })
                        .collect(),
                })
                .collect(),
        }
    }
}
