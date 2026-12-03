//! `[resources.command]`: a resource of a plugin whose host is `command`
//! lists its records by one of the manifest's commands, one page at a time.
//! The declaration, its checks, and how its arguments are made from the
//! cursor and the settings. Nothing here runs a command.

use std::ops::RangeInclusive;

use serde::{Deserialize, Serialize};

use crate::actions::{check_words, default_timeout, is_unsafe, ArgError, CommandArg};
use crate::manifest::{HostMode, Manifest, ManifestError};
use crate::types::{ContractError, SyncPage};

/// The placeholder for the cursor of the last page: one argument, only as a
/// member of a group, since the first page has none.
pub const CURSOR_PLACEHOLDER: &str = "{cursor}";
/// The placeholder for the checked settings, as compact JSON text: one
/// argument.
pub const SETTINGS_PLACEHOLDER: &str = "{settings}";
/// The seconds a command may take for one page.
pub const PAGE_TIMEOUT_SECS: RangeInclusive<u32> = 1..=300;
/// The most bytes of one page's standard output.
pub const MAX_PAGE_BYTES: usize = 5 * 1024 * 1024;

/// `[resources.command]`: the resource is listed by one of the manifest's
/// commands, which the daemon runs without a shell. Like every part of a
/// manifest it can gain fields: outside this crate one is made by parsing.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct ResourceCommand {
    /// The `name` of one of the manifest's `[[commands]]`.
    pub name: String,
    /// Words and groups, as an action binding's. After [`Manifest::parse`],
    /// at most 64 in all, each member of a group counted; each word and each
    /// group member 1 to 512 characters with no hidden character; no group
    /// empty; and an argument holding `{` or `}` is exactly `{cursor}` (only
    /// as a member of a group) or `{settings}`.
    #[serde(default)]
    pub args: Vec<CommandArg>,
    /// The longest one page may take: 1 to 300 seconds, 60 when left out.
    #[serde(default = "default_timeout")]
    pub timeout_secs: u32,
}

fn is_placeholder(word: &str) -> bool {
    word == CURSOR_PLACEHOLDER || word == SETTINGS_PLACEHOLDER
}

/// Why a value could not be an argument; the one rule behind
/// [`is_usable_cursor`] and [`ResourceCommand::args_for`].
enum Unusable {
    Empty,
    LeadingDash,
    Unsafe,
}

fn unusable(value: &str) -> Option<Unusable> {
    if value.is_empty() {
        Some(Unusable::Empty)
    } else if value.starts_with('-') {
        Some(Unusable::LeadingDash)
    } else if value.chars().any(is_unsafe) {
        Some(Unusable::Unsafe)
    } else {
        None
    }
}

/// Not empty, no leading `-`, no NUL or line break: what
/// [`ResourceCommand::args_for`] can give.
pub fn is_usable_cursor(cursor: &str) -> bool {
    unusable(cursor).is_none()
}

/// Why a command's output is not a page. Each sentence is fixed: it quotes
/// no id, title, count, value or fragment of what the command printed, since
/// a page can hold a record's text and, if a tool misbehaves, a secret.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum PageError {
    #[error("the command printed no page")]
    Empty,
    #[error("the command printed more than 5 MiB")]
    TooLarge,
    #[error("the command's output is not UTF-8 text")]
    NotText,
    /// A line and a column are all a JSON error says here.
    #[error("the command's output is not JSON (line {line}, column {column})")]
    NotJson { line: usize, column: usize },
    #[error("the page is not a JSON object with upserts, deletes, done and snapshot_complete, an optional next_cursor, and no other member, each member and each record of its type")]
    Shape,
    /// A fixed sentence per [`ContractError`], quoting no id, count or text
    /// from the page.
    #[error("the page breaks the contract: {0}")]
    Contract(&'static str),
    #[error("the page's next_cursor could not be given back to the command")]
    Cursor,
}

const PAGE_MEMBERS: [&str; 5] = [
    "upserts",
    "deletes",
    "next_cursor",
    "done",
    "snapshot_complete",
];

const ITEM_MEMBERS: [&str; 6] = ["id", "title", "url", "updated_at", "version", "fields"];

/// The fixed sentence for a contract error; it never carries the error's
/// own text, which names an id or a count.
fn contract_sentence(error: &ContractError) -> &'static str {
    match error {
        ContractError::TooManyUpserts(_) => "the page has more than 500 upserts",
        ContractError::TooManyDeletes(_) => "the page has more than 500 deletes",
        ContractError::FieldsTooLarge(_) => "an item's fields are larger than 64 KiB",
        ContractError::FieldsNotObject(_) => "an item's fields is not an object",
        ContractError::TitleTooLong(_) => "an item's title is longer than 512 characters",
        ContractError::UrlTooLong(_) => "an item's url is longer than 4 KiB",
        ContractError::BadUrl(_) => "an item's url is not an absolute http or https URL with a host, without spaces or control characters",
        ContractError::VersionTooLong(_) => "an item's version is longer than 4 KiB",
        ContractError::DuplicateId(_) => "an id is repeated in the page",
        ContractError::EmptyId => "an item has an empty id",
        ContractError::IdTooLong => "an id is longer than 4 KiB",
        ContractError::CursorTooLong => "the next_cursor is longer than 4 KiB",
        _ => "a limit of the contract",
    }
}

impl SyncPage {
    /// Reads a command's standard output as one page, checking in this
    /// order: its size ([`MAX_PAGE_BYTES`]), blank, UTF-8, JSON, the five
    /// members and no other (`next_cursor` may be left out or `null`), the
    /// members' types, [`SyncPage::validate`], then [`is_usable_cursor`] for a
    /// `next_cursor` that is there.
    ///
    /// # Errors
    ///
    /// A [`PageError`] whose sentence quotes nothing the command printed.
    pub fn from_command_output(stdout: &[u8]) -> Result<SyncPage, PageError> {
        if stdout.len() > MAX_PAGE_BYTES {
            return Err(PageError::TooLarge);
        }
        if stdout.iter().all(u8::is_ascii_whitespace) {
            return Err(PageError::Empty);
        }
        let text = std::str::from_utf8(stdout).map_err(|_| PageError::NotText)?;
        let value: serde_json::Value =
            serde_json::from_str(text).map_err(|e| PageError::NotJson {
                line: e.line(),
                column: e.column(),
            })?;
        let members = value.as_object().ok_or(PageError::Shape)?;
        if members.keys().any(|k| !PAGE_MEMBERS.contains(&k.as_str()))
            || PAGE_MEMBERS
                .iter()
                .any(|m| *m != "next_cursor" && !members.contains_key(*m))
        {
            return Err(PageError::Shape);
        }
        // A misspelt member of a record would be dropped without a word.
        let records_known = members
            .get("upserts")
            .and_then(serde_json::Value::as_array)
            .is_none_or(|upserts| {
                upserts.iter().all(|u| {
                    u.as_object()
                        .is_some_and(|o| o.keys().all(|k| ITEM_MEMBERS.contains(&k.as_str())))
                })
            });
        if !records_known {
            return Err(PageError::Shape);
        }
        let page: SyncPage = serde_json::from_value(value).map_err(|_| PageError::Shape)?;
        page.validate()
            .map_err(|e| PageError::Contract(contract_sentence(&e)))?;
        if page
            .next_cursor
            .as_deref()
            .is_some_and(|c| !is_usable_cursor(c))
        {
            return Err(PageError::Cursor);
        }
        Ok(page)
    }
}

impl ResourceCommand {
    /// The arguments for one page. A word is given as it is; `{cursor}` is
    /// the cursor and `{settings}` the settings text, each exactly one
    /// argument, never split, joined or read again. A group is left out
    /// whole when its `{cursor}` has no value (no cursor, or an empty one);
    /// an empty settings text is never dropped silently: it is
    /// [`ArgError::NoValue`], bare or in a group.
    ///
    /// # Errors
    ///
    /// Each naming the placeholder and never its value:
    /// [`ArgError::NoValue`] for a placeholder without a value outside a
    /// group; [`ArgError::LeadingDash`] for a value that begins with `-`;
    /// [`ArgError::Unsafe`] for one that holds a NUL or a line break.
    pub fn args_for(&self, cursor: Option<&str>, settings: &str) -> Result<Vec<String>, ArgError> {
        // A placeholder's value; `None` only for a cursor there is none of
        // (left out, or empty). The settings text always has a value: an
        // empty one is refused below, it never drops a group.
        let value_of = |word: &str| -> Option<&str> {
            match word {
                CURSOR_PLACEHOLDER => cursor.filter(|c| !c.is_empty()),
                SETTINGS_PLACEHOLDER => Some(settings),
                _ => None,
            }
        };
        let given = |word: &str| -> Result<String, ArgError> {
            if !is_placeholder(word) {
                return Ok(word.to_owned());
            }
            let value = value_of(word).ok_or_else(|| ArgError::NoValue(word.into()))?;
            match unusable(value) {
                None => Ok(value.to_owned()),
                Some(Unusable::Empty) => Err(ArgError::NoValue(word.into())),
                Some(Unusable::LeadingDash) => Err(ArgError::LeadingDash(word.into())),
                Some(Unusable::Unsafe) => Err(ArgError::Unsafe(word.into())),
            }
        };
        let mut args = Vec::with_capacity(self.args.len());
        for arg in &self.args {
            match arg {
                CommandArg::Word(word) => args.push(given(word)?),
                CommandArg::Group(members) => {
                    let complete = members
                        .iter()
                        .all(|member| !is_placeholder(member) || value_of(member).is_some());
                    if complete {
                        for member in members {
                            args.push(given(member)?);
                        }
                    }
                }
            }
        }
        Ok(args)
    }
}

// The fixed sentences of `BadResourceArgs` that only a resource's binding
// has. The others are the word rules an action's binding shares.
const NOT_CURSOR_OR_SETTINGS: &str =
    "an argument holding { or } is not exactly {cursor} or {settings}";
const CURSOR_OUTSIDE_GROUP: &str =
    "{cursor} must be a member of a group: the first page has no cursor";

/// The checks of a plugin whose host is `command` and of every resource's
/// binding, in this order: for a command plugin its entry, its hosts and its
/// actions' bindings; then, for each resource, its binding's presence (a
/// command plugin needs one, any other plugin refuses one), the command it
/// names, its arguments and its timeout. Runs once the resources and
/// commands are checked.
pub(crate) fn check(m: &Manifest) -> Result<(), ManifestError> {
    let is_command = m.host == HostMode::Command;
    if is_command {
        if m.entry.is_some() {
            return Err(ManifestError::CommandHostEntry);
        }
        if !m.hosts.is_empty() {
            return Err(ManifestError::CommandHostHosts);
        }
        if let Some(a) = m.actions.iter().find(|a| a.command.is_none()) {
            return Err(ManifestError::CommandHostAction {
                action: a.id.clone(),
            });
        }
    }
    for r in &m.resources {
        let resource = || r.kind.clone();
        match (is_command, &r.command) {
            (true, None) => {
                return Err(ManifestError::ResourceNeedsCommand {
                    resource: resource(),
                });
            }
            (false, Some(_)) => {
                return Err(ManifestError::ResourceCommandHost {
                    resource: resource(),
                });
            }
            (false, None) => {}
            (true, Some(c)) => {
                if !m.commands.iter().any(|d| d.name == c.name) {
                    return Err(ManifestError::ResourceUnknownCommand {
                        resource: resource(),
                    });
                }
                let bad_args = |why| ManifestError::BadResourceArgs {
                    resource: resource(),
                    why,
                };
                check_words(&c.args, |word| {
                    if is_placeholder(word) {
                        Ok(())
                    } else {
                        Err(NOT_CURSOR_OR_SETTINGS)
                    }
                })
                .map_err(bad_args)?;
                // The first page has no cursor: only a group can leave it out.
                if c.args
                    .iter()
                    .any(|a| matches!(a, CommandArg::Word(w) if w == CURSOR_PLACEHOLDER))
                {
                    return Err(bad_args(CURSOR_OUTSIDE_GROUP));
                }
                if !PAGE_TIMEOUT_SECS.contains(&c.timeout_secs) {
                    return Err(ManifestError::ResourceTimeout {
                        resource: resource(),
                        secs: c.timeout_secs,
                    });
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::actions::{MAX_COMMAND_ARGS, MAX_COMMAND_ARG_CHARS};

    const BASE: &str = r#"
id = "efforts"
name = "Efforts"
version = "0.1.0"
contract = 1
host = "command"

[[commands]]
name = "work"
label = "Work"

[[resources]]
kind = "effort"
label = "Efforts"
interval_secs = 60

[resources.command]
name = "work"
"#;

    /// The numbers the sentences write out are their constants': a constant
    /// changed alone fails here.
    #[test]
    fn the_sentences_restate_their_constants() {
        let refused = |args: String| {
            Manifest::parse(&format!("{BASE}args = {args}\n"))
                .unwrap_err()
                .to_string()
        };
        let many = format!("[{}]", vec!["\"a\""; MAX_COMMAND_ARGS + 1].join(","));
        let long = format!("[\"{}\"]", "a".repeat(MAX_COMMAND_ARG_CHARS + 1));
        let shown = refused(many);
        assert!(
            shown.contains(&format!("more than {MAX_COMMAND_ARGS} arguments")),
            "{shown}"
        );
        let shown = refused(long);
        assert!(
            shown.contains(&format!("longer than {MAX_COMMAND_ARG_CHARS} characters")),
            "{shown}"
        );
        let timeout = ManifestError::ResourceTimeout {
            resource: "effort".into(),
            secs: 0,
        };
        let range = format!(
            "{} to {}",
            PAGE_TIMEOUT_SECS.start(),
            PAGE_TIMEOUT_SECS.end()
        );
        assert!(timeout.rule().contains(&range), "{}", timeout.rule());
        assert!(timeout.to_string().contains(&range), "{timeout}");
        assert_eq!(MAX_PAGE_BYTES, 5 * 1024 * 1024);
        assert!(PAGE_TIMEOUT_SECS.contains(&default_timeout()));
        let m = Manifest::parse(BASE).unwrap();
        assert_eq!(m.resources[0].command.as_ref().unwrap().timeout_secs, 60);
    }
}
