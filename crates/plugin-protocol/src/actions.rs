//! What a plugin can do beyond listing records: the manifest's
//! `[[actions]]`. The declaration says what an action does (its
//! [`Effect`]), what it applies to and what it takes, whatever fulfils it.
//! A command (`[actions.command]`) is one way to fulfil it, the plugin's own
//! code another. An action's full address is `<plugin id>:<action id>`
//! (`github:comment`), so its id should never change once shipped.
//!
//! Nothing here carries an action out: this is the declaration, its checks,
//! the check of what a run is given ([`ActionDecl::check_inputs`]), and how
//! a command binding's arguments are made from a record and inputs
//! ([`ActionCommand::args_for`]).

use std::collections::HashSet;
use std::ops::RangeInclusive;

use chrono::{DateTime, SecondsFormat};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Number, Value};

use crate::fields::{EnumValue, FieldDecl, FieldType, BUILT_IN_FIELDS, MAX_TAGS, MAX_TAG_CHARS};
use crate::manifest::{check_text, Manifest, ManifestError, MAX_LABEL_CHARS};
use crate::text::hidden;
use crate::types::{is_blank_text, is_web_url, Item, MAX_URL_BYTES};

/// The most actions a plugin declares.
pub const MAX_ACTIONS: usize = 32;
/// The most records one run request of a `selection` action names.
pub const MAX_SELECTION: usize = 50;
/// The contract an action fulfilled by the plugin's own code needs.
pub const ACTIONS_CONTRACT: u32 = 2;

/// The most inputs an action takes.
pub(crate) const MAX_INPUTS: usize = 16;
/// The seconds one run of an action's command may take.
pub(crate) const ACTION_TIMEOUT_SECS: RangeInclusive<u32> = 1..=1800;
/// The most resources an action applies to.
const MAX_APPLIES_TO: usize = 16;

// Each limit below that a fixed sentence names is written once, as a macro
// that gives its number, so that the constant and the sentence cannot
// differ: `concat!` takes a literal, not a constant.
macro_rules! max_enum_values {
    () => {
        64
    };
}
macro_rules! max_args {
    () => {
        64
    };
}
macro_rules! max_arg_chars {
    () => {
        512
    };
}

/// The most values an `enum` field lists, and an `enum` input: the one
/// constant both checks read.
pub(crate) const MAX_ENUM_VALUES: usize = max_enum_values!();
/// The most bytes of a `text` input's value.
const MAX_TEXT_BYTES: usize = 65_536;
/// The most bytes of the inputs together, as compact JSON.
pub const MAX_INPUTS_BYTES: usize = 256 * 1024;
/// The most arguments of a command binding, each word and each member of a
/// group counted, since each is one argument the program is handed.
pub const MAX_COMMAND_ARGS: usize = max_args!();
/// The most characters of each word and of each group member of a command
/// binding.
pub const MAX_COMMAND_ARG_CHARS: usize = max_arg_chars!();
/// The most characters of a literal `cwd`.
pub const MAX_COMMAND_CWD_CHARS: usize = 1024;
/// The exit codes a command binding may give the meaning "refused": any
/// but 0, which is success.
const REFUSED_EXIT_CODES: RangeInclusive<i32> = 1..=255;

/// Something a plugin can do: to one record, to several, to a resource as a
/// whole, or of its own. Like every part of a manifest, it can gain fields:
/// outside this crate one is made by parsing, not written out.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct ActionDecl {
    /// `^[a-z][a-z0-9_-]{0,31}$`, unique in the plugin.
    pub id: String,
    pub label: String,
    pub effect: Effect,
    /// What it applies to. Without it the action is the plugin's own,
    /// offered in its tools' toolbar.
    #[serde(default)]
    pub applies_to: Option<AppliesTo>,
    /// What a person gives it, in the order a form shows them. The records
    /// it applies to reach it without being inputs.
    #[serde(default)]
    pub inputs: Vec<InputDecl>,
    /// `[actions.command]`: the binding by one of the plugin's commands.
    /// Without one the plugin's own code fulfils the action, which needs
    /// [`ACTIONS_CONTRACT`].
    #[serde(default)]
    pub command: Option<ActionCommand>,
}

/// What an action changes. A later build may know more.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Effect {
    /// Something outside this computer, in a service: each run waits for
    /// the owner's approval.
    Remote,
    /// This computer only, such as a worktree or a process: pressing it is
    /// the decision. Only a binding that runs on this computer (today a
    /// command) fulfils one, since plugin code has no way to touch the
    /// computer.
    Local,
}

impl Effect {
    /// The effect as a manifest writes it: `remote` or `local`.
    pub fn name(self) -> &'static str {
        match self {
            Effect::Remote => "remote",
            Effect::Local => "local",
        }
    }
}

/// The records an action applies to.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct AppliesTo {
    /// The manifest's `resource`: one kind, or a list of kinds. After
    /// [`Manifest::parse`], 1 to 16 of the manifest's resources, each once.
    #[serde(rename = "resource", deserialize_with = "one_or_more")]
    pub resources: Vec<String>,
    pub scope: Scope,
}

/// A resource kind, or a list of them.
fn one_or_more<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<String>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum OneOrMore {
        One(String),
        More(Vec<String>),
    }
    Ok(match OneOrMore::deserialize(d)? {
        OneOrMore::One(kind) => vec![kind],
        OneOrMore::More(kinds) => kinds,
    })
}

/// How many records one run request of an action names. A later build may
/// know more.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Scope {
    /// One record at a time.
    Row,
    /// 1 to [`MAX_SELECTION`] records at once, each a run of its own.
    Selection,
    /// The resource as a whole, no record.
    Resource,
}

impl Scope {
    /// The scope as a manifest writes it: `row`, `selection` or `resource`.
    pub fn name(self) -> &'static str {
        match self {
            Scope::Row => "row",
            Scope::Selection => "selection",
            Scope::Resource => "resource",
        }
    }
}

/// Something a person gives an action, drawn as a setting is.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct InputDecl {
    /// After [`Manifest::parse`], a field key's form
    /// ([`FieldDecl::is_valid_key`]), once in its action.
    pub key: String,
    pub label: String,
    /// After [`Manifest::parse`], any field type but `ref`.
    #[serde(rename = "type")]
    pub ty: FieldType,
    /// A `text` that may hold line breaks; only a `text` may be multiline.
    #[serde(default)]
    pub multiline: bool,
    /// A run is refused without a value: absent, null, a text that is
    /// blank (empty, or only white space and hidden characters), or an
    /// empty list.
    #[serde(default)]
    pub required: bool,
    /// An `enum` input's values, which it needs: 1 to 64, each once, with
    /// no tone or category.
    #[serde(default)]
    pub values: Vec<EnumValue>,
    /// A `text` input whose choices are the records of a resource of the
    /// manifest.
    #[serde(default)]
    pub options_from: Option<OptionsFrom>,
}

/// Where an input takes its choices from.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct OptionsFrom {
    /// A resource kind of the manifest.
    pub resource: String,
}

/// `[actions.command]`: an action fulfilled by one of the manifest's
/// commands, which the daemon runs without a shell.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct ActionCommand {
    /// The `name` of one of the manifest's `[[commands]]`.
    pub name: String,
    /// Its arguments. After [`Manifest::parse`], at most 64 in all, each
    /// member of a group counted; each word and each group member 1 to 512
    /// characters with no hidden character; no group empty; and an argument
    /// holding `{` or `}` is exactly one placeholder the action can fill.
    #[serde(default)]
    pub args: Vec<CommandArg>,
    /// The directory it runs in: after [`Manifest::parse`], an absolute
    /// path of at most 1024 characters or exactly one placeholder. Without
    /// one, or when the placeholder gives none, the daemon's home.
    #[serde(default)]
    pub cwd: Option<String>,
    /// The longest one run may take: 1 to 1800 seconds, 60 when left out.
    #[serde(default = "default_timeout")]
    pub timeout_secs: u32,
    /// The exit codes that mean "refused" rather than "failed": after
    /// [`Manifest::parse`], each 1 to 255 and listed once.
    #[serde(default)]
    pub refused_exit: Vec<i32>,
    #[serde(default)]
    pub output: CommandOutput,
}

pub(crate) fn default_timeout() -> u32 {
    60
}

/// One argument of a command binding.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum CommandArg {
    /// One argument, a placeholder or a word as it is.
    Word(String),
    /// Arguments given together, or left out together when any placeholder
    /// among them has no value.
    Group(Vec<String>),
}

/// How a command's standard output is read. A later build may know more
/// ways.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum CommandOutput {
    /// Nothing is made of it: no message. The host reads it all the same,
    /// to the end and within its bound for an action's output (256 KiB,
    /// past which the command is killed and the run fails), since a
    /// command whose output nobody reads would stall once its pipe filled.
    #[default]
    None,
    /// One JSON document, whose string `message`, if any, is shown.
    Json,
}

/// Why the inputs given for a run do not fit its action's declarations.
/// `Display` names a declared input at most, never a value or a key the
/// caller sent. The set of variants can grow.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum InputError {
    #[error("inputs must be an object")]
    NotAnObject,
    #[error("an input is not one this action takes")]
    Unknown,
    #[error("input \"{0}\" is required")]
    Missing(String),
    #[error("input \"{key}\" must be {}", .expected.name())]
    WrongType { key: String, expected: FieldType },
    #[error("input \"{0}\" must be one of its listed values")]
    NotListed(String),
    #[error("input \"{0}\" is too long")]
    TooLong(String),
    #[error("input \"{0}\" is one line: it may not hold a line break")]
    LineBreak(String),
    #[error("the inputs are larger than {} KiB", MAX_INPUTS_BYTES / 1024)]
    TooLarge,
}

/// Why a command binding's arguments or directory cannot be made from a
/// record and inputs. Each names the placeholder as the manifest writes it
/// (`{row.area}`), never its value. The set of variants can grow.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum ArgError {
    #[error("{0} has no value")]
    NoValue(String),
    #[error("{0} begins with \"-\", so it could be read as an option")]
    LeadingDash(String),
    #[error("{0} holds a NUL or a line break")]
    Unsafe(String),
    /// A directory's placeholder whose value is not an absolute path.
    #[error("{0} is not an absolute path")]
    NotAbsolute(String),
}

impl ActionDecl {
    /// Whether the plugin's own code fulfils the action: it has no command
    /// binding.
    pub fn fulfilled_by_code(&self) -> bool {
        self.command.is_none()
    }

    /// Checks the inputs given for a run against the declarations, and
    /// returns them: an object of declared keys only, each value as given.
    ///
    /// For no value, leave an optional input out or give null; an empty
    /// text is a text, and is no value to a placeholder. An empty value of
    /// any other kind is checked as that kind: `""` is no number, date,
    /// link or listed value, so it is refused, and `[]` is a `tags` value.
    ///
    /// # Errors
    ///
    /// [`InputError`] when `inputs` is not an object; holds a key the
    /// action does not declare; lacks a required input (absent, null, a
    /// blank text, which is empty or only white space and
    /// [hidden](crate::text::hidden) characters, or an empty list); or holds
    /// a value that does not fit: a `text` is a string of at most 65,536
    /// bytes, with no line break (`\n`, `\r`, U+0085, U+2028, U+2029)
    /// unless it is multiline; a `number` is finite; a `bool` true or
    /// false; a `datetime` an RFC 3339 string; an `enum` one of its listed
    /// values; `tags` at most 50 strings of at most 128 characters; a `link`
    /// an absolute `http` or `https` URL written plainly, of at most 4 KiB,
    /// as an item's `url`. The whole is at most 256 KiB as compact JSON.
    pub fn check_inputs(&self, inputs: &Value) -> Result<Value, InputError> {
        let given = inputs.as_object().ok_or(InputError::NotAnObject)?;
        if given
            .keys()
            .any(|k| !self.inputs.iter().any(|i| &i.key == k))
        {
            return Err(InputError::Unknown);
        }
        let mut out = Map::new();
        for decl in &self.inputs {
            let missing = || InputError::Missing(decl.key.clone());
            let Some(value) = given.get(&decl.key) else {
                if decl.required {
                    return Err(missing());
                }
                continue;
            };
            if decl.required && is_blank(value) {
                return Err(missing());
            }
            if !value.is_null() {
                decl.check_value(value)?;
            }
            out.insert(decl.key.clone(), value.clone());
        }
        let out = Value::Object(out);
        // Serialising a `Value` cannot fail.
        let size = serde_json::to_vec(&out).map_or(usize::MAX, |v| v.len());
        if size > MAX_INPUTS_BYTES {
            return Err(InputError::TooLarge);
        }
        Ok(out)
    }
}

/// No value for a required input: null, a text that is blank by a plan
/// summary's rule (empty, or only white space and hidden characters), or
/// an empty list. A text with content is kept as given, its spaces
/// included.
fn is_blank(value: &Value) -> bool {
    match value {
        Value::Null => true,
        Value::String(s) => is_blank_text(s),
        Value::Array(a) => a.is_empty(),
        _ => false,
    }
}

/// `\n`, `\r`, U+0085, U+2028 or U+2029.
pub(crate) fn breaks_line(c: char) -> bool {
    matches!(c, '\n' | '\r' | '\u{85}' | '\u{2028}' | '\u{2029}')
}

impl InputDecl {
    /// Whether `value`, which is not null, fits this input.
    fn check_value(&self, value: &Value) -> Result<(), InputError> {
        let key = || self.key.clone();
        let wrong = || InputError::WrongType {
            key: key(),
            expected: self.ty,
        };
        match self.ty {
            FieldType::Text => {
                let text = value.as_str().ok_or_else(wrong)?;
                if text.len() > MAX_TEXT_BYTES {
                    return Err(InputError::TooLong(key()));
                }
                if !self.multiline && text.chars().any(breaks_line) {
                    return Err(InputError::LineBreak(key()));
                }
            }
            FieldType::Number => {
                if !value.as_f64().is_some_and(f64::is_finite) {
                    return Err(wrong());
                }
            }
            FieldType::Bool => {
                if !value.is_boolean() {
                    return Err(wrong());
                }
            }
            FieldType::Datetime => {
                let text = value.as_str().ok_or_else(wrong)?;
                DateTime::parse_from_rfc3339(text).map_err(|_| wrong())?;
            }
            FieldType::Enum => {
                let listed = value
                    .as_str()
                    .is_some_and(|v| self.values.iter().any(|known| known.value == v));
                if !listed {
                    return Err(InputError::NotListed(key()));
                }
            }
            FieldType::Tags => {
                let tags = value.as_array().ok_or_else(wrong)?;
                if tags.len() > MAX_TAGS {
                    return Err(InputError::TooLong(key()));
                }
                for tag in tags {
                    if tag.as_str().ok_or_else(wrong)?.chars().count() > MAX_TAG_CHARS {
                        return Err(InputError::TooLong(key()));
                    }
                }
            }
            FieldType::Link => {
                let url = value.as_str().ok_or_else(wrong)?;
                if url.len() > MAX_URL_BYTES {
                    return Err(InputError::TooLong(key()));
                }
                if !is_web_url(url) {
                    return Err(wrong());
                }
            }
            // Never declared: `Manifest::parse` refuses a `ref` input.
            FieldType::Ref => return Err(wrong()),
        }
        Ok(())
    }
}

impl ActionCommand {
    /// The arguments for one run, from the record `row` (none for an action
    /// that applies to none) and the checked `inputs`. A word that is not a
    /// placeholder is given as it is. A placeholder becomes exactly one
    /// argument, its value never split, joined or read again: a text as it
    /// is, a number as its JSON text (an integral one without `.0`), a
    /// bool `true` or `false`, `{row.updated_at}` RFC 3339 in seconds with
    /// `Z`. An empty text, null, a list, an object or a missing value is no
    /// value. A group is left out whole when any of its placeholders has no
    /// value.
    ///
    /// # Errors
    ///
    /// [`ArgError::NoValue`] for a placeholder without a value outside a
    /// group; [`ArgError::LeadingDash`] for a value that begins with `-`;
    /// [`ArgError::Unsafe`] for one that holds a NUL or a line break.
    pub fn args_for(&self, row: Option<&Item>, inputs: &Value) -> Result<Vec<String>, ArgError> {
        let mut args = Vec::with_capacity(self.args.len());
        for arg in &self.args {
            match arg {
                CommandArg::Word(word) => match resolve(word, row, inputs) {
                    Some(value) => args.push(value?),
                    None => return Err(ArgError::NoValue(word.clone())),
                },
                CommandArg::Group(members) => {
                    // `None` as soon as one member has no value.
                    let values: Option<Vec<_>> = members
                        .iter()
                        .map(|member| resolve(member, row, inputs))
                        .collect();
                    if let Some(values) = values {
                        for value in values {
                            args.push(value?);
                        }
                    }
                }
            }
        }
        Ok(args)
    }

    /// The directory for one run: `Ok(Some)`, an absolute path (the
    /// literal, or the placeholder's value), or `Ok(None)` only for a
    /// binding with no `cwd`, which the caller reads as the daemon's home.
    /// A binding that names the record's directory runs there or not at
    /// all: a record is outside data, and a command meant for a record's
    /// folder must never run in another one because the record gave none.
    ///
    /// # Errors
    ///
    /// For a placeholder, each naming it and never its value:
    /// [`ArgError::NoValue`] when it has no value, [`ArgError::Unsafe`]
    /// when the value holds a NUL or a line break, and
    /// [`ArgError::NotAbsolute`] when it is not an absolute path.
    pub fn cwd_for(&self, row: Option<&Item>, inputs: &Value) -> Result<Option<String>, ArgError> {
        let Some(cwd) = &self.cwd else {
            return Ok(None);
        };
        let dir = match Placeholder::parse(cwd) {
            None => cwd.clone(),
            Some(p) => p
                .value(row, inputs)
                .ok_or_else(|| ArgError::NoValue(cwd.clone()))?,
        };
        if dir.chars().any(is_unsafe) {
            return Err(ArgError::Unsafe(cwd.clone()));
        }
        if !is_absolute(&dir) {
            return Err(ArgError::NotAbsolute(cwd.clone()));
        }
        Ok(Some(dir))
    }
}

/// A NUL or a line break, which no argument or directory may hold.
pub(crate) fn is_unsafe(c: char) -> bool {
    c == '\0' || breaks_line(c)
}

/// An absolute path, the same on every platform the daemon builds for.
fn is_absolute(path: &str) -> bool {
    path.starts_with('/')
}

/// `arg` as one argument: the word as it is, or the placeholder's value
/// checked; `None` for a placeholder without a value.
fn resolve(arg: &str, row: Option<&Item>, inputs: &Value) -> Option<Result<String, ArgError>> {
    let Some(p) = Placeholder::parse(arg) else {
        return Some(Ok(arg.to_owned()));
    };
    let value = p.value(row, inputs)?;
    Some(if value.starts_with('-') {
        Err(ArgError::LeadingDash(arg.to_owned()))
    } else if value.chars().any(is_unsafe) {
        Err(ArgError::Unsafe(arg.to_owned()))
    } else {
        Ok(value)
    })
}

/// A placeholder of a command binding: the whole argument `{row.<key>}` or
/// `{input.<key>}`, the key in a field key's form.
#[derive(Debug, Clone, Copy)]
enum Placeholder<'a> {
    /// A member every item has (`id`, `title`, `url`, `updated_at`) or one
    /// of its fields.
    Row(&'a str),
    Input(&'a str),
}

impl<'a> Placeholder<'a> {
    fn parse(arg: &'a str) -> Option<Placeholder<'a>> {
        let inner = arg.strip_prefix('{')?.strip_suffix('}')?;
        let (source, key) = inner.split_once('.')?;
        if !FieldDecl::is_valid_key(key) {
            return None;
        }
        match source {
            "row" => Some(Placeholder::Row(key)),
            "input" => Some(Placeholder::Input(key)),
            _ => None,
        }
    }

    /// Its value for `row` and `inputs`; `None` when it has none.
    fn value(self, row: Option<&Item>, inputs: &Value) -> Option<String> {
        let value = match self {
            Placeholder::Row("id") => Some(row?.id.clone()),
            Placeholder::Row("title") => Some(row?.title.clone()),
            Placeholder::Row("url") => row?.url.clone(),
            Placeholder::Row("updated_at") => row?
                .updated_at
                .map(|t| t.to_rfc3339_opts(SecondsFormat::Secs, true)),
            Placeholder::Row(key) => row?.fields.get(key).and_then(value_text),
            Placeholder::Input(key) => inputs.get(key).and_then(value_text),
        };
        value.filter(|v| !v.is_empty())
    }
}

/// A string as it is, a number as its JSON text, a bool as `true` or
/// `false`; `None` for anything else.
fn value_text(value: &Value) -> Option<String> {
    match value {
        Value::String(s) => Some(s.clone()),
        Value::Bool(b) => Some(b.to_string()),
        Value::Number(n) => Some(number_text(n)),
        _ => None,
    }
}

/// The largest magnitude below which every integral `f64` is exact.
const EXACT_F64_INTEGERS: f64 = 9_007_199_254_740_992.0;

/// `n` as its JSON text, an integral one without `.0` (`7.0` is `7`).
fn number_text(n: &Number) -> String {
    match n.as_f64() {
        Some(f) if n.is_f64() && f.fract() == 0.0 && f.abs() < EXACT_F64_INTEGERS => {
            // Exact: an integral value of less than 2^53.
            (f as i64).to_string()
        }
        _ => n.to_string(),
    }
}

impl Manifest {
    /// The action `id`.
    pub fn action(&self, id: &str) -> Option<&ActionDecl> {
        self.actions.iter().find(|a| a.id == id)
    }
}

// The fixed sentences of `BadInput` and `BadActionArgs`, one per rule,
// which quote nothing from the file.
const INPUT_KEY: &str =
    "its key is not a lower-case letter followed by up to 63 lower-case letters, digits or '_'";
const INPUT_TWICE: &str = "its key is declared twice";
const INPUT_REF: &str = "an input cannot be a ref";
const VALUES_ONLY_ENUM: &str = "only an enum input may list values";
const ENUM_NEEDS_VALUES: &str = "an enum input must list its values";
const TOO_MANY_VALUES: &str = concat!("it lists more than ", max_enum_values!(), " values");
const VALUE_TWICE: &str = "it lists a value twice";
const NO_TONE_OR_CATEGORY: &str = "an input's value takes neither a tone nor a category";
const MULTILINE_ONLY_TEXT: &str = "only a text input may be multiline";
const OPTIONS_ONLY_TEXT: &str = "only a text input may take its options from a resource";
const OPTIONS_UNKNOWN: &str = "options_from names a resource the manifest does not declare";
const TOO_MANY_ARGS: &str = concat!(
    "there are more than ",
    max_args!(),
    " arguments, counting each member of a group"
);
const BAD_WORD: &str = concat!(
    "a word or a group member is empty, longer than ",
    max_arg_chars!(),
    " characters or holds a hidden character"
);
const EMPTY_GROUP: &str = "a group is empty";
const NOT_ONE_PLACEHOLDER: &str = "an argument holding { or } is not exactly one placeholder";
const NO_ROW: &str = "a row placeholder needs an action whose scope is row or selection";
const ROW_FIELD: &str = "a row placeholder names a field that not every resource the action applies to declares, or a tags field";
const INPUT_PLACEHOLDER: &str =
    "an input placeholder names an input the action does not take, a tags input or a multiline one";

/// `^[a-z][a-z0-9_-]{0,31}$`
fn is_action_id(id: &str) -> bool {
    let b = id.as_bytes();
    b.len() <= 32
        && b.first().is_some_and(u8::is_ascii_lowercase)
        && b.iter()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'-' || *c == b'_')
}

/// Checks the plugin's actions, in this order for each and stopping at the
/// first rule broken: its id's form and uniqueness; at most 32; its label;
/// the resources it applies to; its inputs; a binding for a local action,
/// and for any action under a contract older than [`ACTIONS_CONTRACT`];
/// the binding. Runs once the resources and commands are checked.
pub(crate) fn check_actions(m: &Manifest) -> Result<(), ManifestError> {
    let mut seen = HashSet::new();
    for a in &m.actions {
        if !is_action_id(&a.id) {
            return Err(ManifestError::BadActionId(a.id.clone()));
        }
        if !seen.insert(a.id.as_str()) {
            return Err(ManifestError::DuplicateAction(a.id.clone()));
        }
        if seen.len() > MAX_ACTIONS {
            return Err(ManifestError::TooManyActions);
        }
        check_text(&a.label, MAX_LABEL_CHARS, || {
            format!("action {:?} label", a.id)
        })?;
        let action = || a.id.clone();
        if let Some(to) = &a.applies_to {
            let mut kinds = HashSet::new();
            let declared = (1..=MAX_APPLIES_TO).contains(&to.resources.len())
                && to
                    .resources
                    .iter()
                    .all(|kind| m.resource(kind).is_some() && kinds.insert(kind.as_str()));
            if !declared {
                return Err(ManifestError::ActionResources { action: action() });
            }
        }
        check_input_decls(a, m)?;
        match &a.command {
            None if a.effect == Effect::Local => {
                return Err(ManifestError::LocalNeedsCommand { action: action() });
            }
            None if m.contract < ACTIONS_CONTRACT => {
                return Err(ManifestError::ActionNeedsContract { action: action() });
            }
            None => {}
            Some(binding) => check_binding(a, binding, m)?,
        }
    }
    Ok(())
}

/// The checks of action `a`'s inputs, given the manifest `m`.
fn check_input_decls(a: &ActionDecl, m: &Manifest) -> Result<(), ManifestError> {
    if a.inputs.len() > MAX_INPUTS {
        return Err(ManifestError::TooManyInputs {
            action: a.id.clone(),
        });
    }
    let mut keys = HashSet::new();
    for i in &a.inputs {
        let bad = |why| ManifestError::BadInput {
            action: a.id.clone(),
            input: i.key.clone(),
            why,
        };
        if !FieldDecl::is_valid_key(&i.key) {
            return Err(bad(INPUT_KEY));
        }
        if !keys.insert(i.key.as_str()) {
            return Err(bad(INPUT_TWICE));
        }
        check_text(&i.label, MAX_LABEL_CHARS, || {
            format!("action {:?} input {:?} label", a.id, i.key)
        })?;
        if i.ty == FieldType::Ref {
            return Err(bad(INPUT_REF));
        }
        if !i.values.is_empty() && i.ty != FieldType::Enum {
            return Err(bad(VALUES_ONLY_ENUM));
        }
        if i.values.is_empty() && i.ty == FieldType::Enum {
            return Err(bad(ENUM_NEEDS_VALUES));
        }
        if i.values.len() > MAX_ENUM_VALUES {
            return Err(bad(TOO_MANY_VALUES));
        }
        let mut values = HashSet::new();
        for (n, v) in i.values.iter().enumerate() {
            // Named by its place: the value is file text.
            let value = || format!("action {:?} input {:?} value {}", a.id, i.key, n + 1);
            check_text(&v.value, MAX_LABEL_CHARS, value)?;
            check_text(&v.label, MAX_LABEL_CHARS, || value() + " label")?;
            if !values.insert(v.value.as_str()) {
                return Err(bad(VALUE_TWICE));
            }
            if v.tone.is_some() || v.category.is_some() {
                return Err(bad(NO_TONE_OR_CATEGORY));
            }
        }
        if i.multiline && i.ty != FieldType::Text {
            return Err(bad(MULTILINE_ONLY_TEXT));
        }
        if let Some(from) = &i.options_from {
            if i.ty != FieldType::Text {
                return Err(bad(OPTIONS_ONLY_TEXT));
            }
            if m.resource(&from.resource).is_none() {
                return Err(bad(OPTIONS_UNKNOWN));
            }
        }
    }
    Ok(())
}

/// The word rules every command binding shares, an action's and a
/// resource's: at most 64 arguments, each word and each group member
/// counted; each 1 to 512 characters with no hidden character; no group
/// empty; and a word holding `{` or `}` is accepted by `placeholder`, which
/// says why not. Returns the first rule broken, as a fixed sentence.
pub(crate) fn check_words(
    args: &[CommandArg],
    placeholder: impl Fn(&str) -> Result<(), &'static str>,
) -> Result<(), &'static str> {
    // What the program is handed: each word, and each member of a group.
    let handed: usize = args
        .iter()
        .map(|arg| match arg {
            CommandArg::Word(_) => 1,
            CommandArg::Group(members) => members.len(),
        })
        .sum();
    if handed > MAX_COMMAND_ARGS {
        return Err(TOO_MANY_ARGS);
    }
    for arg in args {
        let words = match arg {
            CommandArg::Word(word) => std::slice::from_ref(word),
            CommandArg::Group(members) if members.is_empty() => return Err(EMPTY_GROUP),
            CommandArg::Group(members) => members.as_slice(),
        };
        for word in words {
            let chars = word.chars().count();
            if !(1..=MAX_COMMAND_ARG_CHARS).contains(&chars) || word.chars().any(hidden) {
                return Err(BAD_WORD);
            }
            if word.contains(['{', '}']) {
                placeholder(word)?;
            }
        }
    }
    Ok(())
}

/// The checks of action `a`'s command binding `c`, given the manifest `m`.
fn check_binding(a: &ActionDecl, c: &ActionCommand, m: &Manifest) -> Result<(), ManifestError> {
    let action = || a.id.clone();
    if !m.commands.iter().any(|d| d.name == c.name) {
        return Err(ManifestError::ActionUnknownCommand { action: action() });
    }
    let bad_args = |why| ManifestError::BadActionArgs {
        action: action(),
        why,
    };
    check_words(&c.args, |word| {
        let p = Placeholder::parse(word).ok_or(NOT_ONE_PLACEHOLDER)?;
        check_placeholder(p, a, m)
    })
    .map_err(bad_args)?;
    if let Some(cwd) = &c.cwd {
        let usable = match Placeholder::parse(cwd) {
            Some(p) => check_placeholder(p, a, m).is_ok(),
            None => {
                is_absolute(cwd)
                    && cwd.chars().count() <= MAX_COMMAND_CWD_CHARS
                    && !cwd.contains(['{', '}'])
                    && !cwd.chars().any(hidden)
            }
        };
        if !usable {
            return Err(ManifestError::BadActionCwd { action: action() });
        }
    }
    if !ACTION_TIMEOUT_SECS.contains(&c.timeout_secs) {
        return Err(ManifestError::ActionTimeout {
            action: action(),
            secs: c.timeout_secs,
        });
    }
    // Stops at the first code out of range or seen before, so it reads at
    // most 256 of them.
    let mut seen = HashSet::new();
    if !c
        .refused_exit
        .iter()
        .all(|code| REFUSED_EXIT_CODES.contains(code) && seen.insert(*code))
    {
        return Err(ManifestError::ActionExitCodes { action: action() });
    }
    Ok(())
}

/// Whether action `a` can fill placeholder `p`; else the rule it breaks. A
/// row placeholder needs a record, so an action of scope `row` or
/// `selection`, and names a member every item has or a field every
/// resource it applies to declares, not a `tags` one. An input placeholder
/// names an input that is neither `tags` nor multiline: a list has no one
/// value, and a multiline value would refuse the run at its first line
/// break.
fn check_placeholder(p: Placeholder<'_>, a: &ActionDecl, m: &Manifest) -> Result<(), &'static str> {
    match p {
        Placeholder::Row(key) => {
            let Some(to) = a
                .applies_to
                .as_ref()
                .filter(|to| matches!(to.scope, Scope::Row | Scope::Selection))
            else {
                return Err(NO_ROW);
            };
            let fits = BUILT_IN_FIELDS.contains(&key)
                || to.resources.iter().all(|kind| {
                    m.resource(kind)
                        .and_then(|r| r.field(key))
                        .is_some_and(|f| f.ty != FieldType::Tags)
                });
            if fits {
                Ok(())
            } else {
                Err(ROW_FIELD)
            }
        }
        Placeholder::Input(key) => {
            let fits = a
                .inputs
                .iter()
                .any(|i| i.key == key && i.ty != FieldType::Tags && !i.multiline);
            if fits {
                Ok(())
            } else {
                Err(INPUT_PLACEHOLDER)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The numbers `ManifestError`'s action sentences write out are their
    /// constants': a constant changed alone fails here.
    #[test]
    fn the_sentences_restate_their_constants() {
        fn from_to<T: std::fmt::Display>(r: &RangeInclusive<T>) -> String {
            format!("{} to {}", r.start(), r.end())
        }
        let action = || "finish".to_string();
        for (e, rule, shown) in [
            (
                ManifestError::TooManyActions,
                format!("more than {MAX_ACTIONS} actions"),
                None,
            ),
            (
                ManifestError::ActionResources { action: action() },
                format!("more than {MAX_APPLIES_TO},"),
                Some(format!("1 to {MAX_APPLIES_TO} of")),
            ),
            (
                ManifestError::TooManyInputs { action: action() },
                format!("more than {MAX_INPUTS} inputs"),
                None,
            ),
            (
                ManifestError::ActionNeedsContract { action: action() },
                format!("needs contract {ACTIONS_CONTRACT}"),
                None,
            ),
            (
                ManifestError::BadActionCwd { action: action() },
                format!("at most {MAX_COMMAND_CWD_CHARS} characters"),
                None,
            ),
            (
                ManifestError::ActionTimeout {
                    action: action(),
                    secs: 0,
                },
                format!("outside {} seconds", from_to(&ACTION_TIMEOUT_SECS)),
                None,
            ),
            (
                ManifestError::ActionExitCodes { action: action() },
                format!("must be {}, each once", from_to(&REFUSED_EXIT_CODES)),
                Some(format!(
                    "must be {}, each listed once",
                    from_to(&REFUSED_EXIT_CODES)
                )),
            ),
        ] {
            assert!(e.rule().contains(&rule), "{}: {rule}", e.rule());
            if let Some(shown) = shown {
                assert!(e.to_string().contains(&shown), "{e}: {shown}");
            }
        }
    }
}
