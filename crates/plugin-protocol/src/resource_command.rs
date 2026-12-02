//! `[resources.command]`: a resource of a plugin whose host is `command`
//! lists its records by one of the manifest's commands, one page at a time.
//! The declaration, its checks, and how its arguments are made from the
//! cursor and the settings. Nothing here runs a command.

use std::ops::RangeInclusive;

use serde::{Deserialize, Serialize};

use crate::actions::{check_words, default_timeout, is_unsafe, ArgError, CommandArg};
use crate::manifest::{HostMode, Manifest, ManifestError};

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
            let value = value_of(word)
                .filter(|v| !v.is_empty())
                .ok_or_else(|| ArgError::NoValue(word.into()))?;
            if value.starts_with('-') {
                Err(ArgError::LeadingDash(word.into()))
            } else if value.chars().any(is_unsafe) {
                Err(ArgError::Unsafe(word.into()))
            } else {
                Ok(value.to_owned())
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
