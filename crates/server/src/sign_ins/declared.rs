//! What a plugin's or a provider's row runs: A1's check of the secrets it is
//! made of, then its declared `check`, read by its exit status alone.
//!
//! A check reads a state and never changes one: only the command the plugin
//! declares as its `check` runs (never its `sign_in` or `sign_out`), and
//! nothing it prints is read, kept, logged or put in a sentence.

use std::path::Path;

use chrono::{DateTime, Utc};
use smithagents_core::sign_ins::SignInState;
use smithagents_plugin_host::{CommandRun, CommandRunError};

use super::claude::CHECK_TIMEOUT;
use super::{Checked, DeclaredCheck};
use crate::plugins::{ManagerError, PluginManager};
use crate::secrets::{CheckScope, SecretsError, SecretsService};

/// A check that ended: its state and sentence. Never a reading.
fn checked(state: SignInState, message: Option<String>, at: DateTime<Utc>) -> Checked {
    Checked {
        state,
        message,
        at,
        readings: None,
    }
}

/// What one run of a declared check ended with: its state and sentence
/// (`name` is the row's). A "signed in" means the check exited 0, never that
/// a sign-in was verified with a service.
pub fn declared_outcome(
    check: &DeclaredCheck,
    ended: Result<(), ManagerError>,
    at: DateTime<Utc>,
) -> Checked {
    let name = &check.name;
    match ended {
        Ok(()) => checked(SignInState::SignedIn, None, at),
        Err(ManagerError::Command(CommandRunError::Failed { status: Some(n) })) => {
            if check.signed_out_exit.contains(&n) {
                checked(
                    SignInState::SignedOut,
                    Some(format!("{name} is not signed in")),
                    at,
                )
            } else {
                checked(
                    SignInState::Unknown,
                    Some(format!("{name}'s check failed (exit status {n})")),
                    at,
                )
            }
        }
        Err(ManagerError::Command(CommandRunError::Timeout)) => checked(
            SignInState::Unknown,
            Some(format!(
                "{name}'s check did not answer within {} s",
                CHECK_TIMEOUT.as_secs()
            )),
            at,
        ),
        Err(ManagerError::Command(CommandRunError::NotFound)) => checked(
            SignInState::Unknown,
            Some(format!(
                "{name} needs {} ({}): not installed",
                check.label, check.command
            )),
            at,
        ),
        Err(ManagerError::CommandSecret { sentence, .. }) => checked(
            SignInState::Unknown,
            Some(format!("{name} is not set up: {sentence}")),
            at,
        ),
        // Not started, answer lost, ended by a signal, too much output, off
        // or not allowed: nothing to say a person could act on.
        Err(_) => checked(SignInState::Unknown, None, at),
    }
}

/// Runs `check` in `home` through the manager: its `env` secrets set, nothing
/// it prints read.
///
/// # Errors
/// What the manager refused or the command ended with: a non-zero exit, a
/// time-out of [`CHECK_TIMEOUT`], a command not found, a secret of its `env`
/// that does not resolve, or a plugin that is off or not built in.
pub async fn run_declared(
    plugins: &PluginManager,
    check: &DeclaredCheck,
    home: &Path,
) -> Result<(), ManagerError> {
    let run = CommandRun {
        args: &check.args,
        cwd: home,
        env: &[],
        timeout: CHECK_TIMEOUT,
    };
    plugins
        .run_command_status(&check.plugin_id, &check.command, run)
        .await
}

/// A1's check of each plugin of `secrets_of`, one after the other; a failure
/// is logged by kind and skipped.
pub async fn check_secrets(secrets: &SecretsService, secrets_of: &[String]) {
    for id in secrets_of {
        let Err(error) = secrets.check(CheckScope::Plugin(id.clone())).await else {
            continue;
        };
        let kind = error_kind(&error);
        // A plugin that has gone is not a fault: its row would warn at every
        // interval.
        if matches!(error, SecretsError::UnknownPlugin) {
            tracing::debug!(plugin = %id, kind, "a plugin's secrets could not be checked");
        } else {
            tracing::warn!(plugin = %id, kind, "a plugin's secrets could not be checked");
        }
    }
}

/// A [`SecretsError`]'s variant, which is all the log says of it: the file's
/// own sentence can name a table or a key.
fn error_kind(error: &SecretsError) -> &'static str {
    match error {
        SecretsError::UnknownPlugin => "unknown plugin",
        SecretsError::NotDeclared => "not declared",
        SecretsError::InvalidPointer(_) => "invalid pointer",
        SecretsError::UnknownProvider => "unknown provider",
        SecretsError::FileUnusable(_) => "file unusable",
        SecretsError::Io => "io",
        SecretsError::InvalidVariable(_) => "invalid variable",
        SecretsError::VariableNotFound => "variable not found",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at() -> DateTime<Utc> {
        DateTime::from_timestamp(1_700_000_000, 0).unwrap_or_default()
    }

    #[test]
    fn each_ending_of_a_declared_check_has_its_sentence() {
        let vault = DeclaredCheck {
            plugin_id: "fake-vault".into(),
            name: "Fake Vault".into(),
            command: "fake-vault".into(),
            label: "Fake Vault CLI".into(),
            args: vec!["status".into()],
            signed_out_exit: vec![4],
        };
        let failed = |status| Err(ManagerError::Command(CommandRunError::Failed { status }));
        let cases = [
            (Ok(()), SignInState::SignedIn, None),
            (
                failed(Some(4)),
                SignInState::SignedOut,
                Some("Fake Vault is not signed in"),
            ),
            (
                failed(Some(1)),
                SignInState::Unknown,
                Some("Fake Vault's check failed (exit status 1)"),
            ),
            (
                Err(ManagerError::Command(CommandRunError::Timeout)),
                SignInState::Unknown,
                Some("Fake Vault's check did not answer within 10 s"),
            ),
            (
                Err(ManagerError::Command(CommandRunError::NotFound)),
                SignInState::Unknown,
                Some("Fake Vault needs Fake Vault CLI (fake-vault): not installed"),
            ),
            (
                Err(ManagerError::CommandSecret {
                    key: "config".into(),
                    sentence: "the variable X is not set".into(),
                }),
                SignInState::Unknown,
                Some("Fake Vault is not set up: the variable X is not set"),
            ),
            (failed(None), SignInState::Unknown, None),
            (
                Err(ManagerError::Command(CommandRunError::NotStarted)),
                SignInState::Unknown,
                None,
            ),
            (
                Err(ManagerError::Command(CommandRunError::OutputLost)),
                SignInState::Unknown,
                None,
            ),
            (
                Err(ManagerError::Command(CommandRunError::TooMuchOutput {
                    limit: 65_536,
                })),
                SignInState::Unknown,
                None,
            ),
            (Err(ManagerError::Disabled), SignInState::Unknown, None),
            (Err(ManagerError::NotAllowed), SignInState::Unknown, None),
        ];
        for (ended, state, message) in cases {
            let c = declared_outcome(&vault, ended, at());
            assert_eq!((c.state, c.message.as_deref()), (state, message));
            assert!(c.readings.is_none(), "a declared check reads nothing");
        }
    }
}
