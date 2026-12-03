//! What a form of typed inputs asks, checks and sends. It knows no action: a
//! plugin's settings can use it as an action's inputs do.
//!
//! [`action_fields`] turns an action's inputs into fields, each of a kind
//! the app knows ([`FieldKind`]) or `Unknown`, which the form says and
//! never sends. What each field holds on screen is an [`Entry`];
//! [`form_values`] checks the entries and builds the values to send, or
//! returns every problem, in the fields' order, and then nothing is sent.
//!
//! A box with nothing in it is "no value" and its key is left out; a
//! checkbox is always sent. The daemon judges every other rule, and its
//! sentence is shown as it gave it. What a person typed is a value, never a
//! sentence: a problem names the field and never repeats it.

use serde_json::{Map, Number, Value};
use smithagents_core::action::InputInfo;
use smithagents_core::plugin::ItemsPage;

use crate::tools_vm::{shown_text, MAX_SHOWN_LABEL_CHARS};

/// The most records of a resource a record field lists: one page.
pub const RECORD_CHOICES_LIMIT: u32 = 200;
/// A record field whose resource has more records than it lists.
pub const CHOICES_CUT_TEXT: &str = "Only the first 200 are listed.";
/// A record field whose choices could not be read; the reason follows.
pub const CHOICES_UNREAD_TEXT: &str = "The choices could not be read: ";
/// What a menu button says while nothing is chosen.
pub const CHOOSE_LABEL: &str = "Choose…";
/// A menu's entry for no choice, offered when the field is optional.
pub const NO_CHOICE_LABEL: &str = "None";

/// One value a person may choose, and how it is shown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Choice {
    /// What is sent.
    pub value: String,
    pub label: String,
}

/// What a field asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FieldKind {
    Text,
    /// A text that may hold line breaks.
    Multiline,
    Number,
    Bool,
    Datetime,
    Choice(Vec<Choice>),
    Tags,
    Link,
    /// One of the records of `resource` of `plugin`: its id is sent, its
    /// title shown.
    Record {
        plugin: String,
        resource: String,
    },
    /// A type this app does not know, by its name.
    Unknown(String),
}

/// One field of a form.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FormField {
    pub key: String,
    /// As shown: one line, at most [`MAX_SHOWN_LABEL_CHARS`], the key when
    /// nothing is left.
    pub label: String,
    pub kind: FieldKind,
    pub required: bool,
}

/// What a field holds on screen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Entry {
    Text(String),
    Bool(bool),
    Choice(Option<String>),
}

/// Why a form cannot be sent, under the field it is about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem {
    pub key: String,
    pub text: String,
}

/// The fields of an action's `inputs`, in their order; `plugin` is the one
/// whose records a record field lists.
pub fn action_fields(plugin: &str, inputs: &[InputInfo]) -> Vec<FormField> {
    inputs
        .iter()
        .map(|input| {
            let kind = match input.ty.as_str() {
                "text" => match &input.options_from {
                    Some(resource) => FieldKind::Record {
                        plugin: plugin.to_owned(),
                        resource: resource.clone(),
                    },
                    None if input.multiline => FieldKind::Multiline,
                    None => FieldKind::Text,
                },
                "number" => FieldKind::Number,
                "bool" => FieldKind::Bool,
                "datetime" => FieldKind::Datetime,
                "tags" => FieldKind::Tags,
                "link" => FieldKind::Link,
                "enum" => FieldKind::Choice(
                    input
                        .values
                        .iter()
                        .map(|value| Choice {
                            value: value.value.clone(),
                            label: label_or(&value.label, &value.value),
                        })
                        .collect(),
                ),
                other => FieldKind::Unknown(other.to_owned()),
            };
            FormField {
                key: input.key.clone(),
                label: label_or(&input.label, &input.key),
                kind,
                required: input.required,
            }
        })
        .collect()
}

/// `text` as a label is shown, or `fallback` shown the same way when
/// nothing is left of it.
fn label_or(text: &str, fallback: &str) -> String {
    let shown = shown_text(text, MAX_SHOWN_LABEL_CHARS);
    if shown.is_empty() {
        shown_text(fallback, MAX_SHOWN_LABEL_CHARS)
    } else {
        shown
    }
}

/// What a field of `kind` holds before anything is typed or chosen.
pub fn empty_entry(kind: &FieldKind) -> Entry {
    match kind {
        FieldKind::Bool => Entry::Bool(false),
        FieldKind::Choice(_) | FieldKind::Record { .. } => Entry::Choice(None),
        _ => Entry::Text(String::new()),
    }
}

/// The sentence for a field of a type the app does not know.
pub fn unknown_text(label: &str) -> String {
    format!("This version of the app cannot ask for {label}.")
}

/// The values to send, key by key in the fields' order, or every problem, in
/// the same order. An entry missing for a field is that field's empty one,
/// and one of another shape than its field's is as good as empty.
pub fn form_values(fields: &[FormField], entries: &[Entry]) -> Result<Value, Vec<Problem>> {
    let mut values = Map::new();
    let mut problems = Vec::new();
    for (index, field) in fields.iter().enumerate() {
        let entry = entries
            .get(index)
            .cloned()
            .unwrap_or_else(|| empty_entry(&field.kind));
        let problem = |text: String| Problem {
            key: field.key.clone(),
            text,
        };
        let sent = match (&field.kind, entry) {
            (FieldKind::Unknown(_), _) => {
                problems.push(problem(unknown_text(&field.label)));
                continue;
            }
            (FieldKind::Bool, Entry::Bool(ticked)) => Some(Value::Bool(ticked)),
            (FieldKind::Bool, _) => Some(Value::Bool(false)),
            (FieldKind::Choice(_) | FieldKind::Record { .. }, Entry::Choice(chosen)) => {
                chosen.map(Value::String)
            }
            (FieldKind::Choice(_) | FieldKind::Record { .. }, _) => None,
            (FieldKind::Number, entry) => match typed(entry).trim() {
                "" => None,
                text => match number(text) {
                    Ok(number) => Some(Value::Number(number)),
                    Err(why) => {
                        problems.push(problem(match why {
                            NumberProblem::NotANumber => {
                                format!("{} must be a number.", field.label)
                            }
                            NumberProblem::TooLarge => {
                                format!("{} is too large a whole number to send.", field.label)
                            }
                        }));
                        continue;
                    }
                },
            },
            (FieldKind::Tags, entry) => {
                let tags: Vec<Value> = typed(entry)
                    .split(',')
                    .map(str::trim)
                    .filter(|tag| !tag.is_empty())
                    .map(|tag| Value::String(tag.to_owned()))
                    .collect();
                (!tags.is_empty()).then(|| Value::Array(tags))
            }
            (_, entry) => Some(typed(entry))
                .filter(|text| !text.is_empty())
                .map(Value::String),
        };
        match sent {
            Some(sent) => {
                values.insert(field.key.clone(), sent);
            }
            None if field.required => {
                problems.push(problem(format!("{} is required.", field.label)));
            }
            None => {}
        }
    }
    if problems.is_empty() {
        Ok(Value::Object(values))
    } else {
        Err(problems)
    }
}

/// The text an entry holds, as typed; nothing for an entry that is not one.
fn typed(entry: Entry) -> String {
    match entry {
        Entry::Text(text) => text,
        _ => String::new(),
    }
}

/// A number as typed that cannot be sent.
enum NumberProblem {
    /// Not a number the app can send.
    NotANumber,
    /// A whole number past `i64`: sent as a float it would be rounded.
    TooLarge,
}

/// An integer when `text` is one, else a finite number. A whole number past
/// `i64` is a problem, never rounded.
fn number(text: &str) -> Result<Number, NumberProblem> {
    if let Ok(whole) = text.parse::<i64>() {
        return Ok(Number::from(whole));
    }
    let digits = text.strip_prefix(['+', '-']).unwrap_or(text);
    if !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(NumberProblem::TooLarge);
    }
    text.parse::<f64>()
        .ok()
        .and_then(Number::from_f64)
        .ok_or(NumberProblem::NotANumber)
}

/// The records of `page` as choices: each one's id is what is sent, its
/// title as shown (the id when nothing is left of it) what is read.
pub fn record_choices(page: &ItemsPage) -> Vec<Choice> {
    page.items
        .iter()
        .map(|item| Choice {
            value: item.id.clone(),
            label: label_or(&item.title, &item.id),
        })
        .collect()
}
