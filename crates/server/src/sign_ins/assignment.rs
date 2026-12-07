//! What a person assigned to one agent program: the choice, a label and a
//! date, and the digest a hold remembers its assignment by.
//!
//! A label is text a person typed: it is never logged, never in an error and
//! never in a `Debug`. The digest is made of pointers (a variable's name, a
//! command's program and its number of arguments), never a value.

use std::fmt::{self, Write as _};

use chrono::NaiveDate;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use smithagents_core::secrets::SecretOrigin;
use smithagents_core::sign_ins::SignInChoice;

/// The longest label, in characters.
const LABEL_MAX: usize = 60;
/// Text a label may not hold: the start of a key.
const TOKEN_MARKS: [&str; 3] = ["sk-ant-", "sk-proj-", "sk-svcacct-"];
/// A word that starts with this is a key.
const KEY_WORD_START: &str = "AIza";

/// One program's assignment, as the record keeps it.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Assignment {
    pub choice: SignInChoice,
    #[serde(default)]
    pub label: Option<String>,
    #[serde(default)]
    pub assigned_on: Option<NaiveDate>,
}

impl Default for Assignment {
    /// Nothing assigned: the machine's own sign-in.
    fn default() -> Assignment {
        Assignment {
            choice: SignInChoice::Machine,
            label: None,
            assigned_on: None,
        }
    }
}

/// The label prints as `..`: it is text a person typed.
impl fmt::Debug for Assignment {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let label: &dyn fmt::Debug = if self.label.is_some() {
            &format_args!("Some(..)")
        } else {
            &format_args!("None")
        };
        f.debug_struct("Assignment")
            .field("choice", &self.choice)
            .field("label", label)
            .field("assigned_on", &self.assigned_on)
            .finish()
    }
}

/// Why a label is refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LabelError {
    /// Not 1 to 60 characters on one line.
    Shape,
    /// It holds the start of a key.
    LooksLikeToken,
}

impl fmt::Display for LabelError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            LabelError::Shape => "A label is 1 to 60 characters on one line.",
            LabelError::LooksLikeToken => {
                "That looks like a token. A label is a name for the subscription, such as \"Max (personal)\"."
            }
        })
    }
}

impl std::error::Error for LabelError {}

/// The label, trimmed: 1 to 60 characters, one line, no control character,
/// and nothing that looks like a key.
///
/// # Errors
/// [`LabelError::Shape`] for a label of the wrong length or with a control
/// character (an empty one included); [`LabelError::LooksLikeToken`] for one
/// that holds `sk-ant-`, `sk-proj-`, `sk-svcacct-` or a word starting `AIza`.
pub fn validate_label(raw: &str) -> Result<Option<String>, LabelError> {
    let label = raw.trim();
    let length = label.chars().count();
    if length == 0 || length > LABEL_MAX || label.chars().any(char::is_control) {
        return Err(LabelError::Shape);
    }
    let marked = TOKEN_MARKS.iter().any(|mark| label.contains(mark));
    if marked
        || label
            .split_whitespace()
            .any(|w| w.starts_with(KEY_WORD_START))
    {
        return Err(LabelError::LooksLikeToken);
    }
    Ok(Some(label.to_owned()))
}

/// A date that is not `YYYY-MM-DD` or is after today.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DateError;

impl fmt::Display for DateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("The date is YYYY-MM-DD and not after today.")
    }
}

impl std::error::Error for DateError {}

/// `raw` as a day, written `YYYY-MM-DD` exactly and not after `today`.
///
/// # Errors
/// [`DateError`] when it is not such a day.
pub fn validate_date(raw: &str, today: NaiveDate) -> Result<NaiveDate, DateError> {
    let shaped = raw.len() == 10
        && raw.bytes().enumerate().all(|(i, b)| {
            if i == 4 || i == 7 {
                b == b'-'
            } else {
                b.is_ascii_digit()
            }
        });
    let date = NaiveDate::parse_from_str(raw, "%Y-%m-%d").map_err(|_| DateError)?;
    if shaped && date <= today {
        Ok(date)
    } else {
        Err(DateError)
    }
}

/// Where a hold was set: by a check or by a turn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    Check,
    Turn,
}

impl Origin {
    fn word(self) -> &'static str {
        match self {
            Origin::Check => "check",
            Origin::Turn => "turn",
        }
    }
}

/// The choice and the program's sign-in variables as pointers, in one
/// digest: SHA-256, hex, of the choice's word and each `(name, origin)`
/// sorted by name. A command's origin is its program and its number of
/// arguments, never their text. No value is in it.
pub fn digest(choice: SignInChoice, variables: &[(String, SecretOrigin)]) -> String {
    let mut sorted: Vec<&(String, SecretOrigin)> = variables.iter().collect();
    sorted.sort_by(|a, b| a.0.cmp(&b.0));
    let mut text = String::from(choice_word(choice));
    for (name, origin) in sorted {
        // A separator that no name or pointer holds keeps two lists apart.
        text.push('\u{1f}');
        text.push_str(name);
        text.push('\u{1e}');
        text.push_str(&origin_text(origin));
    }
    let hash = Sha256::digest(text.as_bytes());
    hash.iter()
        .fold(String::with_capacity(64), |mut hex, byte| {
            // Writing to a string cannot fail.
            let _ = write!(hex, "{byte:02x}");
            hex
        })
}

fn choice_word(choice: SignInChoice) -> &'static str {
    match choice {
        SignInChoice::Machine => "machine",
        SignInChoice::OwnFolder => "own_folder",
        SignInChoice::Secrets => "secrets",
    }
}

/// A pointer as text. Exhaustive: an origin added later is decided here.
fn origin_text(origin: &SecretOrigin) -> String {
    match origin {
        SecretOrigin::None => "none".to_owned(),
        SecretOrigin::Env { name } => format!("env\u{1e}{name}"),
        SecretOrigin::Command { program, args } => format!("command\u{1e}{program}\u{1e}{args}"),
        SecretOrigin::Provider {
            provider,
            reference,
        } => format!("provider\u{1e}{provider}\u{1e}{reference}"),
        SecretOrigin::DaemonVariable { name } => format!("daemon_variable\u{1e}{name}"),
        SecretOrigin::PluginCommand { command, label } => {
            format!("plugin_command\u{1e}{command}\u{1e}{label}")
        }
    }
}

/// `<origin>:<digest>`: what a hold this service set remembers.
pub fn under(origin: Origin, digest: &str) -> String {
    format!("{}:{digest}", origin.word())
}

/// The origin and the digest of a hold's `under`. A hold with none (E1's
/// own) and one that cannot be read are a turn's, with no digest.
pub fn parse_under(under: Option<&str>) -> (Origin, Option<&str>) {
    let parsed = under.and_then(|text| {
        let (word, digest) = text.split_once(':')?;
        let origin = match word {
            "check" => Origin::Check,
            "turn" => Origin::Turn,
            _ => return None,
        };
        let hex = digest.len() == 64 && digest.bytes().all(|b| b.is_ascii_hexdigit());
        hex.then_some((origin, digest))
    });
    match parsed {
        Some((origin, digest)) => (origin, Some(digest)),
        None => (Origin::Turn, None),
    }
}

#[cfg(test)]
mod tests {
    use chrono::NaiveDate;
    use serde_json::json;
    use smithagents_core::secrets::SecretOrigin;
    use smithagents_core::sign_ins::SignInChoice;

    use super::*;
    use crate::sign_ins::record::SignInsRecord;

    #[test]
    fn a_label_is_one_to_sixty_characters_on_one_line_and_never_a_token() {
        assert_eq!(
            validate_label("  Max (personal) "),
            Ok(Some("Max (personal)".into()))
        );
        for bad in ["", "   ", &"a".repeat(61), "two\nlines", "tab\there"] {
            assert_eq!(validate_label(bad), Err(LabelError::Shape), "{bad:?}");
        }
        for bad in [
            "sk-ant-oat01-abc",
            "my sk-proj-key",
            "x sk-svcacct-1",
            "key AIzaSyA1b2",
        ] {
            assert_eq!(
                validate_label(bad),
                Err(LabelError::LooksLikeToken),
                "{bad:?}"
            );
        }
        assert_eq!(
            validate_label("Studio AIza1"),
            Err(LabelError::LooksLikeToken)
        );
        assert_eq!(validate_label("MAIza"), Ok(Some("MAIza".into())));
    }

    #[test]
    fn a_label_is_never_printed() {
        let a = Assignment {
            choice: SignInChoice::OwnFolder,
            label: Some("Max (personal)".into()),
            assigned_on: None,
        };
        assert!(!format!("{a:?}").contains("Max") && format!("{a:?}").contains("OwnFolder"));
        let record: SignInsRecord = serde_json::from_value(json!({"version": 2, "agents": {"claude_code": {"choice": "own_folder", "label": "Max (personal)"}}})).unwrap();
        assert!(!format!("{record:?}").contains("Max"));
        for e in [LabelError::Shape, LabelError::LooksLikeToken] {
            assert!(!e.to_string().contains("sk-ant"));
        }
    }

    #[test]
    fn the_label_errors_and_the_date_error_say_the_designs_sentences() {
        assert_eq!(
            LabelError::Shape.to_string(),
            "A label is 1 to 60 characters on one line."
        );
        assert_eq!(
            LabelError::LooksLikeToken.to_string(),
            "That looks like a token. A label is a name for the subscription, such as \"Max (personal)\"."
        );
        let today = NaiveDate::from_ymd_opt(2026, 12, 6).unwrap();
        let e = validate_date("nope", today).unwrap_err();
        assert_eq!(e.to_string(), "The date is YYYY-MM-DD and not after today.");
    }

    #[test]
    fn a_date_is_a_day_not_after_today() {
        let today = NaiveDate::from_ymd_opt(2026, 12, 6).unwrap();
        assert_eq!(validate_date("2026-12-06", today).unwrap(), today);
        for bad in [
            "2026-12-07",
            "2026-13-01",
            "6 Dec",
            "",
            "2026-12-06T10:00:00Z",
            "2026-1-5",
        ] {
            assert!(validate_date(bad, today).is_err(), "{bad}");
        }
    }

    #[test]
    fn the_digest_follows_the_assignment_and_never_holds_a_value() {
        let origin = |n: &str| SecretOrigin::Env { name: n.into() };
        let token = |o| [("CLAUDE_CODE_OAUTH_TOKEN".to_string(), o)];
        let a = digest(SignInChoice::Secrets, &token(origin("TOKEN_ONE")));
        assert_eq!(
            a,
            digest(SignInChoice::Secrets, &token(origin("TOKEN_ONE")))
        );
        assert_ne!(
            a,
            digest(SignInChoice::Secrets, &token(origin("TOKEN_TWO")))
        );
        assert_ne!(
            a,
            digest(SignInChoice::Machine, &token(origin("TOKEN_ONE")))
        );
        assert_eq!(a.len(), 64);
        assert_eq!(
            parse_under(Some(&under(Origin::Check, &a))),
            (Origin::Check, Some(a.as_str()))
        );
        assert_eq!(parse_under(None), (Origin::Turn, None));
        assert_eq!(parse_under(Some("garbled")), (Origin::Turn, None));
        // A command pointer counts by its program and its number of arguments, never their text.
        let cmd = |program: &str, args| SecretOrigin::Command {
            program: program.into(),
            args,
        };
        assert_eq!(
            digest(SignInChoice::Secrets, &token(cmd("vault-read", 2))),
            digest(SignInChoice::Secrets, &token(cmd("vault-read", 2)))
        );
        assert_ne!(
            digest(SignInChoice::Secrets, &token(cmd("vault-read", 2))),
            digest(SignInChoice::Secrets, &token(cmd("vault-read", 3)))
        );
        assert_ne!(
            digest(SignInChoice::Secrets, &token(cmd("vault-read", 2))),
            digest(SignInChoice::Secrets, &token(cmd("other-tool", 2)))
        );
    }

    #[test]
    fn the_digest_does_not_depend_on_the_order_the_variables_come_in() {
        let env = |n: &str| SecretOrigin::Env { name: n.into() };
        let one = [
            ("A_VAR".to_string(), env("X")),
            ("B_VAR".to_string(), env("Y")),
        ];
        let other = [
            ("B_VAR".to_string(), env("Y")),
            ("A_VAR".to_string(), env("X")),
        ];
        assert_eq!(
            digest(SignInChoice::Secrets, &one),
            digest(SignInChoice::Secrets, &other)
        );
    }
}
