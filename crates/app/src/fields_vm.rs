//! The model of the fields sheet: what a person may give a plugin's resource
//! on this runtime's daemon, as the sheet shows it. A field of a resource may
//! be given a role of the host's vocabulary, a value of the `status` field
//! may be given a category, and every override the daemon keeps for the
//! plugin is listed, whatever its resource, so that one the daemon no longer
//! applies can still be removed.
//!
//! The sheet edits the plugin's whole stored set. [`FieldsDraft`] keeps the
//! set as the daemon served it and the set as changed; what Save sends is
//! the changed set whole, so an entry nobody touched goes back as it was
//! read. The rows are worked out from the fields the model holds (the
//! plugin's own, with the stored set applied), the words the daemon serves
//! and the draft: nothing here reads or sends anything, and nothing logs.
//!
//! What a plugin, a service or a person typed (a label, a key, a value, a
//! name) is drawn through [`shown_text`](crate::tools_vm): one line, cut.

use smithagents_core::overrides::{
    FieldOverride, ResourceOverrides, ValueOverride, VocabularyOverrides,
};
use smithagents_core::plugin::{FieldInfo, Vocabulary};

use crate::form_vm::{Choice, FieldKind, FormField, Problem};
use crate::tools_vm::{shown_text, MAX_SHOWN_LABEL_CHARS, MAX_SHOWN_MESSAGE_CHARS};

/// The button in a tool view's heading that opens the sheet.
pub const EDIT_FIELDS_LABEL: &str = "Edit fields…";
/// While the stored overrides are read.
pub const READING_TEXT: &str = "Reading the fields…";
/// While the roles and categories are read and the overrides have come.
pub const WORDS_READING_TEXT: &str = "Reading the roles and categories…";
/// The fields' caption.
pub const FIELDS_CAPTION: &str = "Fields";
/// The button of a field that has no role.
pub const GIVE_ROLE_LABEL: &str = "Give a role";
/// A field that no role fits.
pub const NO_ROLE_LABEL: &str = "No role";
/// The button of a value that has no category.
pub const GIVE_CATEGORY_LABEL: &str = "Give a category";
/// The stored records' values could not be read.
pub const VALUES_UNREAD_TEXT: &str = "The values in the stored records could not be read.";
/// The caption of the list of every stored override.
pub const ENTRIES_CAPTION: &str = "Overrides on this runtime";
/// The list of overrides is empty.
pub const NO_ENTRIES_TEXT: &str = "None yet.";
/// An entry's button.
pub const REMOVE_LABEL: &str = "Remove";
/// The caption of the daemon's sentences about entries it does not apply.
pub const NOT_APPLIED_CAPTION: &str = "Not applied now";
/// The caption of the daemon's sentences about entries it applies in part.
pub const IN_PART_CAPTION: &str = "Applied in part";
/// The sheet's buttons.
pub const SAVE_LABEL: &str = "Save";
pub const CANCEL_LABEL: &str = "Cancel";
/// The stored set is not the one the sheet read.
pub const CHANGED_TEXT: &str = "The overrides on this runtime changed since this sheet opened. Close it and open Edit fields… again to see them.";
/// A save the daemon did not answer in time.
pub const SAVE_SILENT_TEXT: &str = "The daemon did not answer in time. Save again, or close this and open Edit fields… again to see what it kept.";

/// The keys of the form that adds a field, which are also the keys of the
/// values it gives.
pub const ADD_KEY: &str = "key";
pub const ADD_LABEL: &str = "label";
pub const ADD_TYPE: &str = "type";
pub const ADD_ROLE: &str = "role";
/// The form's caption and its button.
pub const ADD_CAPTION: &str = "Add a field";
pub const ADD_BUTTON_LABEL: &str = "Add field";
/// What a field the sheet adds is called in its row.
pub const ADDED_MARK: &str = "Added";
/// A key that is not a key.
pub const KEY_FORM_TEXT: &str =
    "Use lower-case letters, digits and _, starting with a letter: at most 64.";
/// A key that every record has already.
pub const KEY_BUILT_IN_TEXT: &str = "Every record has this field already.";
/// A key that a field of the resource has already.
pub const KEY_TAKEN_TEXT: &str = "The resource has a field with this key.";
/// A label that is too long. The daemon counts characters, not bytes, and so
/// does the sheet.
pub const LABEL_LONG_TEXT: &str = "At most 128 characters.";
/// A label or a type the form was not given (the form asks for both before it
/// gets here; the draft checks for itself).
pub const LABEL_REQUIRED_TEXT: &str = "Label is required.";
pub const TYPE_REQUIRED_TEXT: &str = "Type is required.";
/// A role the field's type cannot have.
pub const ROLE_TYPE_TEXT: &str = "A field of this type cannot have this role.";
/// A role another field of the resource has.
pub const ROLE_TAKEN_TEXT: &str = "Another field has this role.";

/// The members every record has, which no field may be given.
const BUILT_IN_KEYS: [&str; 4] = ["id", "title", "url", "updated_at"];
/// The types an override may declare for a field it adds.
const ADDABLE_TYPES: [&str; 7] = ["text", "number", "bool", "datetime", "enum", "tags", "link"];
/// The most characters a field's key may have, and a label.
const MAX_KEY_CHARS: usize = 64;
const MAX_LABEL_CHARS: usize = 128;

/// The form that adds a field: Key and Label (text, required), Type (a choice
/// of the seven types an override may declare, required) and Role (a choice
/// of the daemon's role words, optional).
#[must_use]
pub fn add_field_form(vocabulary: &Vocabulary) -> Vec<FormField> {
    let choice = |word: &str| Choice {
        value: word.to_owned(),
        label: shown_text(word, MAX_SHOWN_LABEL_CHARS),
    };
    let field = |key: &str, label: &str, kind: FieldKind, required: bool| FormField {
        key: key.to_owned(),
        label: label.to_owned(),
        kind,
        required,
    };
    vec![
        field(ADD_KEY, "Key", FieldKind::Text, true),
        field(ADD_LABEL, "Label", FieldKind::Text, true),
        field(
            ADD_TYPE,
            "Type",
            FieldKind::Choice(ADDABLE_TYPES.iter().map(|word| choice(word)).collect()),
            true,
        ),
        field(
            ADD_ROLE,
            "Role",
            FieldKind::Choice(
                vocabulary
                    .roles
                    .iter()
                    .map(|role| choice(&role.name))
                    .collect(),
            ),
            false,
        ),
    ]
}

/// Whether `key` is a field key: `^[a-z][a-z0-9_]{0,63}$`.
fn is_field_key(key: &str) -> bool {
    let bytes = key.as_bytes();
    bytes.len() <= MAX_KEY_CHARS
        && bytes.first().is_some_and(u8::is_ascii_lowercase)
        && bytes
            .iter()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'_')
}

/// What the form gave for `key`: its text, or none.
fn given<'a>(values: &'a serde_json::Value, key: &str) -> &'a str {
    values
        .get(key)
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default()
}

/// The sheet's title.
#[must_use]
pub fn fields_title(resource_label: &str) -> String {
    format!(
        "Fields of {}",
        shown_text(resource_label, MAX_SHOWN_LABEL_CHARS)
    )
}

/// The sheet's second line.
#[must_use]
pub fn fields_context(plugin_name: &str) -> String {
    format!(
        "What you change here is kept by this runtime's daemon for {}. Another runtime keeps its own.",
        shown_text(plugin_name, MAX_SHOWN_LABEL_CHARS)
    )
}

/// The line above the buttons.
#[must_use]
pub fn replaces_text(plugin_name: &str) -> String {
    format!(
        "Save replaces every override this runtime's daemon keeps for {} with the list above.",
        shown_text(plugin_name, MAX_SHOWN_LABEL_CHARS)
    )
}

/// The status bar's line after a save.
#[must_use]
pub fn saved_text(resource_label: &str) -> String {
    format!(
        "Saved the fields of {}.",
        shown_text(resource_label, MAX_SHOWN_LABEL_CHARS)
    )
}

/// The status bar's error line after a save the daemon stored but could not
/// fully rebuild: [`saved_text`] and the daemon's sentence, its first letter
/// in upper case.
#[must_use]
pub fn not_rebuilt_text(resource_label: &str, sentence: &str) -> String {
    let sentence = shown_text(sentence, MAX_SHOWN_MESSAGE_CHARS);
    let mut letters = sentence.chars();
    let sentence: String = match letters.next() {
        Some(first) => first.to_uppercase().chain(letters).collect(),
        None => String::new(),
    };
    format!("{} {sentence}", saved_text(resource_label))
}

/// The values caption: `label` is the `status` field's.
#[must_use]
pub fn values_caption(field_label: &str) -> String {
    format!(
        "Values of {}",
        shown_text(field_label, MAX_SHOWN_LABEL_CHARS)
    )
}

/// What the sheet is opened for: a plugin, one of its resources, and their
/// names as shown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FieldsRequest {
    pub plugin: String,
    pub plugin_name: String,
    pub resource: String,
    pub resource_label: String,
}

/// The set read when the sheet opened and the set as changed. `Debug` prints
/// what a person typed: never logged.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FieldsDraft {
    read: VocabularyOverrides,
    draft: VocabularyOverrides,
}

/// `set` with each resource entry that holds no field and no value dropped.
fn without_empty(set: &VocabularyOverrides) -> VocabularyOverrides {
    VocabularyOverrides {
        resources: set
            .resources
            .iter()
            .filter(|resource| !(resource.fields.is_empty() && resource.values.is_empty()))
            .cloned()
            .collect(),
    }
}

/// The entry of `kind` in `set`, if there is one.
fn resource_of<'a>(set: &'a VocabularyOverrides, kind: &str) -> Option<&'a ResourceOverrides> {
    set.resources.iter().find(|resource| resource.kind == kind)
}

/// The field entry `key` of `kind` in `set`.
fn field_entry<'a>(
    set: &'a VocabularyOverrides,
    kind: &str,
    key: &str,
) -> Option<&'a FieldOverride> {
    resource_of(set, kind)?
        .fields
        .iter()
        .find(|field| field.key == key)
}

/// The value entry of `kind` in `set`.
fn value_entry<'a>(
    set: &'a VocabularyOverrides,
    kind: &str,
    field: &str,
    value: &str,
) -> Option<&'a ValueOverride> {
    resource_of(set, kind)?
        .values
        .iter()
        .find(|entry| entry.field == field && entry.value == value)
}

impl FieldsDraft {
    /// A draft that is the set `read`, unchanged.
    #[must_use]
    pub fn new(read: VocabularyOverrides) -> Self {
        Self {
            draft: read.clone(),
            read,
        }
    }

    /// The set as the daemon served it.
    #[must_use]
    pub fn read(&self) -> &VocabularyOverrides {
        &self.read
    }

    /// The set as changed.
    #[must_use]
    pub fn draft(&self) -> &VocabularyOverrides {
        &self.draft
    }

    /// The draft with each resource entry that holds no field and no value
    /// dropped.
    #[must_use]
    pub fn to_send(&self) -> VocabularyOverrides {
        without_empty(&self.draft)
    }

    /// `to_send()` differs from what was read with its empty resource entries
    /// dropped the same way, so a stored `{"kind": "issue"}` is no change.
    #[must_use]
    pub fn changed(&self) -> bool {
        self.to_send() != without_empty(&self.read)
    }

    /// The draft's entry for `kind`, made at the end when there is none.
    fn resource_mut(&mut self, kind: &str) -> &mut ResourceOverrides {
        let at = self
            .draft
            .resources
            .iter()
            .position(|resource| resource.kind == kind)
            .unwrap_or_else(|| {
                self.draft.resources.push(ResourceOverrides {
                    kind: kind.to_owned(),
                    ..ResourceOverrides::default()
                });
                self.draft.resources.len() - 1
            });
        &mut self.draft.resources[at]
    }

    /// The field `key` of `kind` takes `role`: an added field's entry takes
    /// it as its `role`; any other field gets a role entry (`key` and `role`
    /// only), replacing one it had.
    pub fn give_role(&mut self, kind: &str, key: &str, role: &str) {
        let resource = self.resource_mut(kind);
        match resource.fields.iter_mut().find(|field| field.key == key) {
            Some(added) if added.ty.is_some() => added.role = Some(role.to_owned()),
            Some(entry) => *entry = role_entry(key, role),
            None => resource.fields.push(role_entry(key, role)),
        }
    }

    /// The value `value` of `field` of `kind` takes `category`: a value entry
    /// with no label, replacing one it had.
    pub fn give_category(&mut self, kind: &str, field: &str, value: &str, category: &str) {
        let entry = ValueOverride {
            field: field.to_owned(),
            value: value.to_owned(),
            category: category.to_owned(),
            label: None,
        };
        let resource = self.resource_mut(kind);
        match resource
            .values
            .iter_mut()
            .find(|held| held.field == field && held.value == value)
        {
            Some(held) => *held = entry,
            None => resource.values.push(entry),
        }
    }

    /// Adds the field `values` (the form's) describes to `kind`, after `fields`
    /// (the resource's, as the sheet shows them).
    ///
    /// # Errors
    ///
    /// Every problem, in the form's order, and nothing is added: the key is
    /// not of the form a key has, is one every record has, or is a key of a
    /// field shown or of an entry the draft holds; the label is over 128
    /// characters, or none; there is no type; the role is not one the type can have, or another field
    /// shown has it. The daemon judges the rest (a label's hidden character,
    /// the most fields a resource may have): its sentence comes at `Save`.
    pub fn add_field(
        &mut self,
        kind: &str,
        fields: &[FieldRowVm],
        vocabulary: &Vocabulary,
        values: &serde_json::Value,
    ) -> Result<(), Vec<Problem>> {
        let (key, label) = (given(values, ADD_KEY), given(values, ADD_LABEL));
        let (ty, role) = (given(values, ADD_TYPE), given(values, ADD_ROLE));
        let held = resource_of(&self.draft, kind)
            .is_some_and(|resource| resource.fields.iter().any(|entry| entry.key == key));
        let mut problems = Vec::new();
        let mut refuse = |key: &str, text: &str| {
            problems.push(Problem {
                key: key.to_owned(),
                text: text.to_owned(),
            });
        };
        if !is_field_key(key) {
            refuse(ADD_KEY, KEY_FORM_TEXT);
        } else if BUILT_IN_KEYS.contains(&key) {
            refuse(ADD_KEY, KEY_BUILT_IN_TEXT);
        } else if held || fields.iter().any(|row| row.key == key) {
            refuse(ADD_KEY, KEY_TAKEN_TEXT);
        }
        if label.trim().is_empty() {
            refuse(ADD_LABEL, LABEL_REQUIRED_TEXT);
        } else if label.chars().count() > MAX_LABEL_CHARS {
            refuse(ADD_LABEL, LABEL_LONG_TEXT);
        }
        if ty.is_empty() {
            refuse(ADD_TYPE, TYPE_REQUIRED_TEXT);
        }
        if !role.is_empty() {
            let fits = vocabulary
                .roles
                .iter()
                .any(|word| word.name == role && word.types.iter().any(|t| t == ty));
            let taken = fields.iter().any(|row| match &row.role {
                RoleCell::Plugin(held) | RoleCell::Given(held) => held == role,
                RoleCell::Choose(_) | RoleCell::NoneFits => false,
            });
            if !fits {
                refuse(ADD_ROLE, ROLE_TYPE_TEXT);
            } else if taken {
                refuse(ADD_ROLE, ROLE_TAKEN_TEXT);
            }
        }
        if !problems.is_empty() {
            return Err(problems);
        }
        self.resource_mut(kind).fields.push(FieldOverride {
            key: key.to_owned(),
            label: Some(label.to_owned()),
            ty: Some(ty.to_owned()),
            role: (!role.is_empty()).then(|| role.to_owned()),
        });
        Ok(())
    }

    /// Removes `entry`; an added field's removal also removes the value
    /// entries of that field.
    pub fn remove(&mut self, entry: &EntryId) {
        let kind = match entry {
            EntryId::Field { kind, .. } | EntryId::Value { kind, .. } => kind,
        };
        // A resource the set holds no entry for has nothing to remove, and
        // none is made for it.
        let Some(resource) = self
            .draft
            .resources
            .iter_mut()
            .find(|resource| resource.kind == *kind)
        else {
            return;
        };
        match entry {
            EntryId::Field { key, .. } => {
                let added = resource
                    .fields
                    .iter()
                    .any(|field| field.key == *key && field.ty.is_some());
                resource.fields.retain(|field| field.key != *key);
                if added {
                    resource.values.retain(|value| value.field != *key);
                }
            }
            EntryId::Value { field, value, .. } => {
                resource
                    .values
                    .retain(|held| !(held.field == *field && held.value == *value));
            }
        }
    }
}

/// An entry that gives an existing field a role.
fn role_entry(key: &str, role: &str) -> FieldOverride {
    FieldOverride {
        key: key.to_owned(),
        role: Some(role.to_owned()),
        ..FieldOverride::default()
    }
}

/// One entry of the stored set, by what names it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EntryId {
    Field {
        kind: String,
        key: String,
    },
    Value {
        kind: String,
        field: String,
        value: String,
    },
}

/// A field's role cell.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RoleCell {
    /// The plugin's own role.
    Plugin(String),
    /// A role the draft gives.
    Given(String),
    /// None yet: the roles that fit and are free, in the daemon's order.
    Choose(Vec<String>),
    /// None yet, and no role fits.
    NoneFits,
}

/// A value's category cell.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CategoryCell {
    /// The category the plugin's own field lists for it.
    Plugin(String),
    /// A category the draft gives.
    Given(String),
    /// None yet: the daemon's categories.
    Choose(Vec<String>),
}

/// A field's row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FieldRowVm {
    /// The field's own key, what the sheet sends. Drawn through `shown_text`.
    pub key: String,
    /// Its label, as shown.
    pub label: String,
    pub ty: String,
    pub role: RoleCell,
    /// A field the draft adds.
    pub added: bool,
}

/// A value's row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValueRowVm {
    /// The value itself, what the sheet sends. Drawn through `shown_text`.
    pub value: String,
    /// Its label, as shown.
    pub label: String,
    pub category: CategoryCell,
}

/// A line of the list of every stored override.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EntryRowVm {
    pub id: EntryId,
    pub text: String,
}

/// The field of `fields` whose role is `status`.
#[must_use]
pub fn status_field(fields: &[FieldInfo]) -> Option<&FieldInfo> {
    fields
        .iter()
        .find(|field| field.role.as_deref() == Some("status"))
}

/// Whether the read set adds the field `key` of `kind` (an entry with a type).
fn read_adds(draft: &FieldsDraft, kind: &str, key: &str) -> bool {
    field_entry(&draft.read, kind, key).is_some_and(|entry| entry.ty.is_some())
}

/// The role the plugin itself gives `field`: none when the read set's entry
/// for it gave the role the status shows. An entry that gives no role, or one
/// the daemon did not apply because the plugin gives the field a role, leaves
/// the status holding the plugin's. An entry that gave the very role the plugin
/// now gives is read as applied: the status cannot tell the two apart.
fn plugin_role<'a>(field: &'a FieldInfo, kind: &str, draft: &FieldsDraft) -> Option<&'a str> {
    let shown = field.role.as_deref()?;
    let given = field_entry(&draft.read, kind, &field.key).and_then(|entry| entry.role.as_deref());
    (given != Some(shown)).then_some(shown)
}

/// Each (key, role) the resource holds: the plugin's, the draft's role
/// entries and the draft's added fields'.
fn roles_held(fields: &[FieldInfo], kind: &str, draft: &FieldsDraft) -> Vec<(String, String)> {
    let own = fields
        .iter()
        .filter(|field| !read_adds(draft, kind, &field.key))
        .filter_map(|field| {
            plugin_role(field, kind, draft).map(|role| (field.key.clone(), role.to_owned()))
        });
    let given = resource_of(&draft.draft, kind)
        .into_iter()
        .flat_map(|resource| resource.fields.iter())
        .filter_map(|entry| entry.role.clone().map(|role| (entry.key.clone(), role)));
    own.chain(given).collect()
}

/// The role cell of a field `key` of type `ty` that holds no role of its own.
fn open_role_cell(
    key: &str,
    ty: &str,
    held: &[(String, String)],
    vocabulary: &Vocabulary,
) -> RoleCell {
    let fitting: Vec<String> = vocabulary
        .roles
        .iter()
        .filter(|role| role.types.iter().any(|t| t == ty))
        .filter(|role| {
            !held
                .iter()
                .any(|(other, taken)| other != key && *taken == role.name)
        })
        .map(|role| role.name.clone())
        .collect();
    if fitting.is_empty() {
        RoleCell::NoneFits
    } else {
        RoleCell::Choose(fitting)
    }
}

/// The rows of a resource's fields: the plugin's own (`fields` less the keys
/// the read set adds), then each field the draft adds, in its order.
#[must_use]
pub fn field_rows(
    fields: &[FieldInfo],
    kind: &str,
    draft: &FieldsDraft,
    vocabulary: &Vocabulary,
) -> Vec<FieldRowVm> {
    let held = roles_held(fields, kind, draft);
    let mut rows: Vec<FieldRowVm> = fields
        .iter()
        .filter(|field| !read_adds(draft, kind, &field.key))
        .map(|field| {
            let role = match plugin_role(field, kind, draft) {
                Some(role) => RoleCell::Plugin(role.to_owned()),
                None => match field_entry(&draft.draft, kind, &field.key)
                    .and_then(|entry| entry.role.clone())
                {
                    Some(given) => RoleCell::Given(given),
                    None => open_role_cell(&field.key, &field.ty, &held, vocabulary),
                },
            };
            FieldRowVm {
                key: field.key.clone(),
                label: shown_text(&field.label, MAX_SHOWN_LABEL_CHARS),
                ty: field.ty.clone(),
                role,
                added: false,
            }
        })
        .collect();
    let added = resource_of(&draft.draft, kind)
        .into_iter()
        .flat_map(|resource| resource.fields.iter())
        .filter_map(|entry| {
            let ty = entry.ty.clone()?;
            let role = match &entry.role {
                Some(given) => RoleCell::Given(given.clone()),
                None => open_role_cell(&entry.key, &ty, &held, vocabulary),
            };
            Some(FieldRowVm {
                key: entry.key.clone(),
                label: shown_text(
                    entry.label.as_deref().unwrap_or(&entry.key),
                    MAX_SHOWN_LABEL_CHARS,
                ),
                ty,
                role,
                added: true,
            })
        });
    rows.extend(added);
    rows
}

/// A value's category cell: the plugin's own when the field lists one and the
/// read set has no entry for the value, else the draft's, else the choice.
fn category_cell(
    listed: Option<&str>,
    kind: &str,
    field: &str,
    value: &str,
    draft: &FieldsDraft,
    vocabulary: &Vocabulary,
) -> CategoryCell {
    if let (Some(category), None) = (listed, value_entry(&draft.read, kind, field, value)) {
        return CategoryCell::Plugin(category.to_owned());
    }
    match value_entry(&draft.draft, kind, field, value) {
        Some(entry) => CategoryCell::Given(entry.category.clone()),
        None => CategoryCell::Choose(vocabulary.categories.clone()),
    }
}

/// The rows of `field`'s values: those it lists, then the `seen` values it
/// does not list, in their order, then the draft's value entries of `field`
/// that neither holds.
#[must_use]
pub fn value_rows(
    field: &FieldInfo,
    kind: &str,
    seen: &[String],
    draft: &FieldsDraft,
    vocabulary: &Vocabulary,
) -> Vec<ValueRowVm> {
    let row = |value: &str, label: &str, listed: Option<&str>| ValueRowVm {
        value: value.to_owned(),
        label: shown_text(label, MAX_SHOWN_LABEL_CHARS),
        category: category_cell(listed, kind, &field.key, value, draft, vocabulary),
    };
    let mut rows: Vec<ValueRowVm> = field
        .values
        .iter()
        .map(|listed| row(&listed.value, &listed.label, listed.category.as_deref()))
        .collect();
    let mut have: Vec<&str> = field.values.iter().map(|v| v.value.as_str()).collect();
    for value in seen {
        if !have.contains(&value.as_str()) {
            have.push(value);
            rows.push(row(value, value, None));
        }
    }
    let stored = resource_of(&draft.draft, kind)
        .into_iter()
        .flat_map(|resource| resource.values.iter())
        .filter(|entry| entry.field == field.key);
    for entry in stored {
        if !have.contains(&entry.value.as_str()) {
            have.push(&entry.value);
            rows.push(row(
                &entry.value,
                entry.label.as_deref().unwrap_or(&entry.value),
                None,
            ));
        }
    }
    rows
}

/// A part of an entry's line, drawn clean.
fn part(text: &str) -> String {
    shown_text(text, MAX_SHOWN_LABEL_CHARS)
}

/// The line of a field entry.
fn field_text(kind: &str, entry: &FieldOverride) -> String {
    let (key, kind) = (part(&entry.key), part(kind));
    match (&entry.label, &entry.ty, &entry.role) {
        (Some(label), Some(ty), role) => {
            let role = role
                .as_deref()
                .map_or_else(String::new, |role| format!(", role {}", part(role)));
            format!("Field {key} of {kind}: {}, {}{role}", part(label), part(ty))
        }
        (None, None, Some(role)) => format!("Role of {key} in {kind}: {}", part(role)),
        _ => format!("Field {key} of {kind}"),
    }
}

/// The line of a value entry.
fn value_text(kind: &str, entry: &ValueOverride) -> String {
    let label = entry
        .label
        .as_deref()
        .map_or_else(String::new, |label| format!(", label {}", part(label)));
    format!(
        "Value {} of {} in {}: {}{label}",
        part(&entry.value),
        part(&entry.field),
        part(kind),
        part(&entry.category)
    )
}

/// One line for each entry of the draft, over every resource in its order:
/// fields, then values.
#[must_use]
pub fn entry_rows(draft: &FieldsDraft) -> Vec<EntryRowVm> {
    let mut rows = Vec::new();
    for resource in &draft.draft.resources {
        let kind = &resource.kind;
        rows.extend(resource.fields.iter().map(|entry| EntryRowVm {
            id: EntryId::Field {
                kind: kind.clone(),
                key: entry.key.clone(),
            },
            text: field_text(kind, entry),
        }));
        rows.extend(resource.values.iter().map(|entry| EntryRowVm {
            id: EntryId::Value {
                kind: kind.clone(),
                field: entry.field.clone(),
                value: entry.value.clone(),
            },
            text: value_text(kind, entry),
        }));
    }
    rows
}
