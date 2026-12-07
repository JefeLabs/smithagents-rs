//! What a person may add to a plugin's vocabulary.
//!
//! An override adds; it never replaces. It may declare a field the manifest
//! does not, give a role to a field that has none, and give a category to an
//! `enum` value that has none. It never changes a type, a label, a tone, a
//! shape, `to` or `parent` that the manifest gave, and never removes
//! anything. [`Manifest::with_overrides`] applies what fits and says what
//! does not; [`Manifest::check_overrides`] refuses a set at its first entry
//! that does not fit.
//!
//! An [`OverrideError`] names its entry by the resource kind and field key
//! (which passed the manifest's own rules) or, when those did not, by its
//! place in the list. It never holds a label, a value or a category word a
//! person typed, so its text is safe to log and to show.

use std::collections::HashSet;

use crate::actions::MAX_ENUM_VALUES;
use crate::fields::{stored_fields, EnumValue, FieldDecl, FieldType, BUILT_IN_FIELDS};
use crate::manifest::{
    is_shown_text, Manifest, ResourceDecl, MAX_FIELDS, MAX_FILTERABLE, MAX_LABEL_CHARS,
};
use crate::vocabulary::{Category, Role};

/// A person's overrides of one plugin's vocabulary: the resources they touch.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Overrides {
    pub resources: Vec<ResourceOverrides>,
}

/// The overrides of one resource, named by its kind.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ResourceOverrides {
    pub kind: String,
    pub fields: Vec<FieldOverride>,
    pub values: Vec<ValueOverride>,
}

/// A field: a new one (a label and a type) or a role for one the manifest
/// declares (the role alone).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FieldOverride {
    pub key: String,
    pub label: Option<String>,
    /// `text`, `number`, `bool`, `datetime`, `enum`, `tags` or `link`.
    pub ty: Option<String>,
    pub role: Option<String>,
}

/// A value of an `enum` field and the category it gets.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ValueOverride {
    pub field: String,
    pub value: String,
    pub category: String,
    /// For a value the field does not list; it reads as the value itself
    /// when absent.
    pub label: Option<String>,
}

/// Why one entry of a set of overrides does not fit. `Display` is the
/// sentence a person reads, and holds no text a person typed.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum OverrideError {
    #[error("resource entry {at}: not a resource kind")]
    NotAKind { at: usize },
    #[error("resource {kind:?}: the plugin declares no such resource")]
    UnknownResource { kind: String },
    #[error("resource {kind:?}: listed more than once")]
    ResourceTwice { kind: String },
    #[error("resource {kind:?} field entry {at}: not a field key")]
    NotAKey { kind: String, at: usize },
    #[error(
        "resource {kind:?} field {key:?}: every item has this member, so it is never declared"
    )]
    BuiltInKey { kind: String, key: String },
    #[error("resource {kind:?} field {key:?}: listed more than once")]
    FieldTwice { kind: String, key: String },
    #[error("resource {kind:?} field {key:?}: the manifest declares it, so its label and type stay the manifest's")]
    DeclaredByManifest { kind: String, key: String },
    #[error(
        "resource {kind:?} field {key:?}: the manifest declares it and the entry gives no role"
    )]
    ChangesNothing { kind: String, key: String },
    #[error("resource {kind:?} field {key:?}: the manifest gives it a role already")]
    HasRole { kind: String, key: String },
    #[error("resource {kind:?} field {key:?}: the manifest does not declare it, so it needs a label and a type")]
    NeedsLabelAndType { kind: String, key: String },
    #[error("resource {kind:?} field {key:?}: the type must be text, number, bool, datetime, enum, tags or link")]
    BadType { kind: String, key: String },
    #[error("resource {kind:?} field {key:?}: the label must be 1 to 128 characters, not blank, with no hidden character")]
    BadLabel { kind: String, key: String },
    #[error("resource {kind:?} field {key:?}: the resource would have more than 64 fields")]
    TooManyFields { kind: String, key: String },
    #[error("resource {kind:?} field {key:?}: the role is not one this build knows")]
    UnknownRole { kind: String, key: String },
    #[error("resource {kind:?} field {key:?}: a {ty} field cannot have the role {role}")]
    RoleType {
        kind: String,
        key: String,
        ty: &'static str,
        role: &'static str,
    },
    #[error("resource {kind:?} field {key:?}: another field has the role {role}")]
    RoleTaken {
        kind: String,
        key: String,
        role: &'static str,
    },
    #[error("resource {kind:?} field {key:?}: a status or health role makes it filterable, and the resource would have more than 8 filterable fields")]
    TooManyFilterable { kind: String, key: String },
    #[error("resource {kind:?} value entry {at}: the field is not an enum field of the resource")]
    NotAnEnum { kind: String, at: usize },
    #[error("resource {kind:?} value entry {at}: the value must be 1 to 128 characters, not blank, with no hidden character")]
    BadValue { kind: String, at: usize },
    #[error("resource {kind:?} value entry {at}: the category is not one this build knows")]
    UnknownCategory { kind: String, at: usize },
    #[error("resource {kind:?} value entry {at}: the value is listed more than once")]
    ValueTwice { kind: String, at: usize },
    #[error(
        "resource {kind:?} value entry {at}: the manifest gives this value a category already"
    )]
    HasCategory { kind: String, at: usize },
    #[error("resource {kind:?} value entry {at}: the manifest labels this value already")]
    LabelledByManifest { kind: String, at: usize },
    #[error("resource {kind:?} value entry {at}: the label must be 1 to 128 characters, not blank, with no hidden character")]
    BadValueLabel { kind: String, at: usize },
    #[error("resource {kind:?} value entry {at}: the field would have more than 64 values")]
    TooManyValues { kind: String, at: usize },
}

/// Whether the walk goes on after a refused entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Flow {
    Go,
    Stop,
}

/// What a walk does with each refused entry.
type OnRefusal<'a> = &'a mut dyn FnMut(OverrideError) -> Flow;

impl Manifest {
    /// `self` with `overrides` applied, leniently: every entry that fits is
    /// applied, and each that does not is skipped and returned, in the
    /// entries' order. A skipped entry changes nothing.
    pub fn with_overrides(&self, overrides: &Overrides) -> (Manifest, Vec<OverrideError>) {
        let mut skipped = Vec::new();
        let effective = self.apply(overrides, &mut |refusal| {
            skipped.push(refusal);
            Flow::Go
        });
        (effective, skipped)
    }

    /// `self` with `overrides` applied, strictly.
    ///
    /// # Errors
    ///
    /// The first [`OverrideError`], in the entries' order: nothing is
    /// applied.
    pub fn check_overrides(&self, overrides: &Overrides) -> Result<Manifest, OverrideError> {
        let mut first = None;
        let effective = self.apply(overrides, &mut |refusal| {
            first = Some(refusal);
            Flow::Stop
        });
        first.map_or(Ok(effective), Err)
    }

    /// `self` is the plugin's own manifest and `effective` is it with
    /// overrides applied. A sentence for each field of a resource with a
    /// shape that has the `health` role in `effective` but not in `self`,
    /// and none of whose listed values carries a tone, in resource and field
    /// order. Such a field matches no `{"health": [...]}` condition of a
    /// query by shape (a resource without a shape is reached by none, so it
    /// is not noted).
    pub fn override_notes(&self, effective: &Manifest) -> Vec<String> {
        let mut notes = Vec::new();
        for resource in effective.resources().iter().filter(|r| r.shape.is_some()) {
            for field in &resource.fields {
                if is_role(field, Role::Health)
                    && !self.gives_role(&resource.kind, &field.key, Role::Health)
                    && field.values.iter().all(|v| v.tone.is_none())
                {
                    notes.push(format!(
                        "resource {:?} field {:?}: matches no query by shape: its values carry no tone",
                        resource.kind, field.key
                    ));
                }
            }
        }
        notes
    }

    /// Whether this manifest's own `kind` declares `key` with `role`.
    fn gives_role(&self, kind: &str, key: &str, role: Role) -> bool {
        self.resource(kind)
            .and_then(|r| r.field(key))
            .is_some_and(|f| is_role(f, role))
    }

    /// The walk both public methods use: the loops and nothing else.
    fn apply(&self, overrides: &Overrides, on_refusal: OnRefusal<'_>) -> Manifest {
        let mut effective = self.clone();
        let mut seen = HashSet::new();
        for (n, entry) in overrides.resources.iter().enumerate() {
            let declared = match resource_entry(self, entry, n + 1, &mut seen) {
                Ok(declared) => declared,
                Err(refusal) => {
                    if on_refusal(refusal) == Flow::Stop {
                        break;
                    }
                    continue;
                }
            };
            let Some(resource) = effective
                .resources_mut()
                .iter_mut()
                .find(|r| r.kind == entry.kind)
            else {
                // `resource_entry` found `entry.kind` in `self`, and
                // `effective` is a clone of `self`, so it is there too.
                continue;
            };
            if walk_resource(declared, resource, entry, on_refusal) == Flow::Stop {
                break;
            }
        }
        effective
    }
}

/// Whether `field`'s role word is `role`.
fn is_role(field: &FieldDecl, role: Role) -> bool {
    field.role.as_deref().and_then(Role::parse) == Some(role)
}

/// Whether a field with `role` is made filterable by it, as
/// [`Manifest::parse`] does.
fn makes_filterable(role: Role) -> bool {
    matches!(role, Role::Status | Role::Health)
}

/// The plugin's own resource that a resource entry names, if the entry fits.
fn resource_entry<'m>(
    manifest: &'m Manifest,
    entry: &ResourceOverrides,
    at: usize,
    seen: &mut HashSet<String>,
) -> Result<&'m ResourceDecl, OverrideError> {
    if !ResourceDecl::is_valid_kind(&entry.kind) {
        return Err(OverrideError::NotAKind { at });
    }
    let kind = entry.kind.clone();
    let Some(declared) = manifest.resource(&entry.kind) else {
        return Err(OverrideError::UnknownResource { kind });
    };
    if !seen.insert(kind.clone()) {
        return Err(OverrideError::ResourceTwice { kind });
    }
    Ok(declared)
}

/// The field entries of a resource, then its value entries.
fn walk_resource(
    declared: &ResourceDecl,
    resource: &mut ResourceDecl,
    entry: &ResourceOverrides,
    on_refusal: OnRefusal<'_>,
) -> Flow {
    let mut seen_fields = HashSet::new();
    for (n, field) in entry.fields.iter().enumerate() {
        if let Err(refusal) = field_entry(resource, declared, field, n + 1, &mut seen_fields) {
            if on_refusal(refusal) == Flow::Stop {
                return Flow::Stop;
            }
        }
    }
    let mut seen_values = HashSet::new();
    for (n, value) in entry.values.iter().enumerate() {
        if let Err(refusal) = value_entry(resource, value, n + 1, &mut seen_values) {
            if on_refusal(refusal) == Flow::Stop {
                return Flow::Stop;
            }
        }
    }
    Flow::Go
}

/// Checks one field entry and, only when it fits, changes `resource`.
fn field_entry(
    resource: &mut ResourceDecl,
    declared: &ResourceDecl,
    entry: &FieldOverride,
    at: usize,
    seen: &mut HashSet<String>,
) -> Result<(), OverrideError> {
    let key = &entry.key;
    if !FieldDecl::is_valid_key(key) {
        return Err(OverrideError::NotAKey {
            kind: resource.kind.clone(),
            at,
        });
    }
    if BUILT_IN_FIELDS.contains(&key.as_str()) {
        return Err(OverrideError::BuiltInKey {
            kind: resource.kind.clone(),
            key: key.clone(),
        });
    }
    if !seen.insert(key.clone()) {
        return Err(OverrideError::FieldTwice {
            kind: resource.kind.clone(),
            key: key.clone(),
        });
    }
    if let Some(own) = declared.field(key) {
        role_for_declared(resource, own, entry)
    } else {
        add_field(resource, entry)
    }
}

/// A role for a field the manifest declares.
fn role_for_declared(
    resource: &mut ResourceDecl,
    own: &FieldDecl,
    entry: &FieldOverride,
) -> Result<(), OverrideError> {
    let key = &entry.key;
    // Built only on a refusal, so a fitting entry clones nothing.
    let refuse = |resource: &ResourceDecl, make: fn(String, String) -> OverrideError| {
        make(resource.kind.clone(), key.clone())
    };
    if entry.label.is_some() || entry.ty.is_some() {
        return Err(refuse(resource, |kind, key| {
            OverrideError::DeclaredByManifest { kind, key }
        }));
    }
    let Some(word) = entry.role.as_deref() else {
        return Err(refuse(resource, |kind, key| {
            OverrideError::ChangesNothing { kind, key }
        }));
    };
    if own.role.is_some() {
        return Err(refuse(resource, |kind, key| OverrideError::HasRole {
            kind,
            key,
        }));
    }
    let role = check_role(resource, key, own.ty, own.filterable, word)?;
    if let Some(field) = resource.fields.iter_mut().find(|f| f.key == *key) {
        field.role = Some(role.name().to_owned());
        field.filterable |= makes_filterable(role);
    }
    Ok(())
}

/// A new field, with its role if the entry gives one.
fn add_field(resource: &mut ResourceDecl, entry: &FieldOverride) -> Result<(), OverrideError> {
    let (kind, key) = (resource.kind.clone(), entry.key.clone());
    let (Some(label), Some(ty)) = (&entry.label, &entry.ty) else {
        return Err(OverrideError::NeedsLabelAndType { kind, key });
    };
    let Some(ty) = new_field_type(ty) else {
        return Err(OverrideError::BadType { kind, key });
    };
    if !is_shown_text(label, MAX_LABEL_CHARS) {
        return Err(OverrideError::BadLabel { kind, key });
    }
    if resource.fields.len() + 1 > MAX_FIELDS {
        return Err(OverrideError::TooManyFields { kind, key });
    }
    let role = match entry.role.as_deref() {
        Some(word) => Some(check_role(resource, &key, ty, false, word)?),
        None => None,
    };
    resource.fields.push(FieldDecl {
        key,
        label: label.clone(),
        ty,
        role: role.map(|r| r.name().to_owned()),
        sortable: false,
        filterable: role.is_some_and(makes_filterable),
        values: Vec::new(),
        to: None,
        parent: false,
    });
    Ok(())
}

/// The type of a new field: any but `ref`, which needs `to` and the parent
/// rule.
fn new_field_type(name: &str) -> Option<FieldType> {
    [
        FieldType::Text,
        FieldType::Number,
        FieldType::Bool,
        FieldType::Datetime,
        FieldType::Enum,
        FieldType::Tags,
        FieldType::Link,
    ]
    .into_iter()
    .find(|ty| ty.name() == name)
}

/// The role `word` names, when field `key` of type `ty` (filterable or not
/// yet) may have it in `resource` as it stands.
fn check_role(
    resource: &ResourceDecl,
    key: &str,
    ty: FieldType,
    filterable: bool,
    word: &str,
) -> Result<Role, OverrideError> {
    // Cloned only into a refusal.
    let (kind, key_owned) = (|| resource.kind.clone(), || key.to_owned());
    let Some(role) = Role::parse(word) else {
        return Err(OverrideError::UnknownRole {
            kind: kind(),
            key: key_owned(),
        });
    };
    if !role.accepts(ty) {
        return Err(OverrideError::RoleType {
            kind: kind(),
            key: key_owned(),
            ty: ty.name(),
            role: role.name(),
        });
    }
    if resource
        .fields
        .iter()
        .any(|f| f.key != key && is_role(f, role))
    {
        return Err(OverrideError::RoleTaken {
            kind: kind(),
            key: key_owned(),
            role: role.name(),
        });
    }
    let filterable_now = resource.fields.iter().filter(|f| f.filterable).count();
    if makes_filterable(role) && !filterable && filterable_now + 1 > MAX_FILTERABLE {
        return Err(OverrideError::TooManyFilterable {
            kind: kind(),
            key: key_owned(),
        });
    }
    Ok(role)
}

/// Checks one value entry and, only when it fits, changes `resource`.
fn value_entry(
    resource: &mut ResourceDecl,
    entry: &ValueOverride,
    at: usize,
    seen: &mut HashSet<(String, String)>,
) -> Result<(), OverrideError> {
    let kind = resource.kind.clone();
    let Some(field) = resource
        .fields
        .iter_mut()
        .find(|f| f.key == entry.field && f.ty == FieldType::Enum)
    else {
        return Err(OverrideError::NotAnEnum { kind, at });
    };
    if !is_shown_text(&entry.value, MAX_LABEL_CHARS) {
        return Err(OverrideError::BadValue { kind, at });
    }
    let Some(category) = Category::parse(&entry.category) else {
        return Err(OverrideError::UnknownCategory { kind, at });
    };
    if !seen.insert((entry.field.clone(), entry.value.clone())) {
        return Err(OverrideError::ValueTwice { kind, at });
    }
    let category = Some(category.name().to_owned());
    if let Some(listed) = field.values.iter_mut().find(|v| v.value == entry.value) {
        if listed.category.is_some() {
            return Err(OverrideError::HasCategory { kind, at });
        }
        if entry.label.is_some() {
            return Err(OverrideError::LabelledByManifest { kind, at });
        }
        listed.category = category;
        return Ok(());
    }
    let label = match &entry.label {
        Some(label) if !is_shown_text(label, MAX_LABEL_CHARS) => {
            return Err(OverrideError::BadValueLabel { kind, at });
        }
        Some(label) => label.clone(),
        None => entry.value.clone(),
    };
    if field.values.len() >= MAX_ENUM_VALUES {
        return Err(OverrideError::TooManyValues { kind, at });
    }
    field.values.push(EnumValue {
        value: entry.value.clone(),
        label,
        tone: None,
        category,
    });
    Ok(())
}

/// What a daemon stores in a resource's `schema`: the plugin's own
/// [`ResourceDecl::fingerprint`], unchanged, when the overrides index
/// nothing more; else that fingerprint, a newline, and the overlay: the
/// fields `effective` indexes that `declared` does not, in the
/// fingerprint's own form and order. A plugin with no overrides so stores
/// what it stored before them.
pub fn stored_schema(declared: &ResourceDecl, effective: &ResourceDecl) -> String {
    let already: HashSet<&str> = declared
        .fields
        .iter()
        .filter(|f| f.indexed())
        .map(|f| f.key.as_str())
        .collect();
    let added: Vec<&FieldDecl> = effective
        .fields
        .iter()
        .filter(|f| f.indexed() && !already.contains(f.key.as_str()))
        .collect();
    let mut schema = declared.fingerprint();
    if !added.is_empty() {
        schema.push('\n');
        schema.push_str(&stored_fields(added.into_iter()));
    }
    schema
}

/// A stored schema cut into the plugin's fingerprint and the overlay (empty
/// when there is none). A fingerprint never holds a newline.
pub fn split_schema(stored: &str) -> (&str, &str) {
    stored.split_once('\n').unwrap_or((stored, ""))
}
