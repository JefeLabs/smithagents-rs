//! One page of a command-bound resource: the plugin's declared command is run
//! for it and what it printed is read as a page.
//!
//! Only a built-in plugin's declared command is run, found as every command
//! is (`CommandFinder::run_page`), with an argument vector and never a
//! shell, from `/`, with the secrets its `env` names as variables and no
//! `SMITHAGENTS_*` variable. The page that comes back is read and checked
//! as every page is, and each of its strings has the command's secrets
//! masked once more. Nothing of the page, the command's output, its
//! arguments or its folder is logged or put in a sentence here.

use std::path::Path;
use std::time::Duration;

use serde_json::{Map, Value};
use smithagents_core::action::{command_line_bytes, MAX_COMMAND_LINE_BYTES};
use smithagents_plugin_host::{mask_secrets, CommandRun, CommandRunError, Secret};
use smithagents_plugin_protocol::{ResourceCommand, SyncPage, SyncPageCommandExt, SyncRequest};

use super::{clean_message, commands, Inner, Managed, ManagerError};

/// A command line over [`MAX_COMMAND_LINE_BYTES`], as
/// [`command_line_bytes`] measures it.
const ARGS_OVER: &str = "the command's arguments are over 256 KiB together; nothing was run";
/// A page whose strings no longer make a page once their secrets are masked
/// (two ids that were told apart by a secret).
const MASKED_PAGE: &str = "the page is not valid once its secrets are masked";

/// Why a command's page could not be had.
pub(super) struct CommandFailure {
    /// A clean one-line sentence for the resource's `last_error`: it names
    /// nothing the command printed.
    pub shown: String,
    /// Fixed text for the daemon's log.
    pub reason: &'static str,
}

/// A failure that says `shown` in the status and `reason` in the log.
fn failure(shown: &str, reason: &'static str) -> CommandFailure {
    CommandFailure {
        shown: clean_message(shown),
        reason,
    }
}

/// One page of `request.resource` by `binding`'s command: built-in only, the
/// arguments made as [`ResourceCommand::args_for`] says (the settings as
/// compact JSON, the cursor as stored), the secrets its `env` names, run
/// from `/`, at most `binding.timeout_secs`; the exit status judged (only 0
/// is a page); the output read as a page and checked. `shown` is a clean
/// one-line sentence for `last_error`; `reason` is fixed text for the log.
///
/// The command's version is not checked here: the run's start did
/// ([`commands::missing_commands`]), and one `--version` per page would be
/// wasted. A command that has gone since is not found, and the check is
/// forgotten, so the next run says `needs_setup`.
pub(super) async fn command_page(
    inner: &Inner,
    plugin: &Managed,
    binding: &ResourceCommand,
    request: &SyncRequest,
) -> Result<SyncPage, CommandFailure> {
    let decl = commands::builtin_command(plugin, &binding.name).map_err(|e| match e {
        ManagerError::NotAllowed => failure(
            "an installed plugin's commands are not run",
            "an installed plugin's commands are not run",
        ),
        e => failure(&e.to_string(), "the command could not be started"),
    })?;
    // The settings are the checked ones, as one compact JSON text.
    let settings = request.settings.to_string();
    let args = binding
        .args_for(request.cursor.as_deref(), &settings)
        .map_err(|e| failure(&e.to_string(), "the command's arguments were refused"))?;
    if command_line_bytes(&args) > MAX_COMMAND_LINE_BYTES {
        return Err(failure(ARGS_OVER, "the command's arguments were refused"));
    }
    let secrets: Vec<(String, Secret)> =
        match inner.secrets.command_env(plugin.manifest.id(), decl).await {
            Ok(secrets) => secrets,
            // The key only: the secrets service's sentence may name what
            // the secret points at.
            Err((key, _)) => {
                return Err(failure(
                    &format!("the command's secret {key} did not resolve"),
                    "the command's secret did not resolve",
                ))
            }
        };
    let run = CommandRun {
        args: &args,
        cwd: Path::new("/"),
        env: &[],
        timeout: Duration::from_secs(u64::from(binding.timeout_secs)),
    };
    let output = match inner.commands.run_page(&decl.name, run, &secrets).await {
        Ok(output) => output,
        Err(e) => return Err(run_failure(plugin, &e)),
    };
    if output.status != Some(0) {
        let e = CommandRunError::Failed {
            status: output.status,
        };
        return Err(run_failure(plugin, &e));
    }
    let page = SyncPage::from_command_output(&output.stdout)
        .map_err(|e| failure(&e.to_string(), "the command's output is not a page"))?;
    masked_page(page, &secrets)
}

/// What a command that did not give an answer is: each sentence is fixed,
/// an exit status at most. A command that is not found is forgotten as
/// checked, so that the next run checks it and the plugin reads
/// `needs_setup`, not a failed run again and again.
fn run_failure(plugin: &Managed, e: &CommandRunError) -> CommandFailure {
    let reason = match e {
        CommandRunError::NotFound => {
            plugin.live().command_checks.forget();
            "the command is not installed"
        }
        CommandRunError::NotStarted => "the command could not be started",
        CommandRunError::OutputLost => "the command's answer was lost",
        CommandRunError::Timeout => "the command did not finish in time",
        CommandRunError::TooMuchOutput => "the command printed more than 5 MiB",
        CommandRunError::Failed { .. } => "the command failed",
    };
    let shown = match e {
        // The host's sentence for this error says 64 KiB, a bound of the
        // other runs; a page's is 5 MiB.
        CommandRunError::TooMuchOutput => "the command printed more than 5 MiB".to_owned(),
        e => e.to_string(),
    };
    failure(&shown, reason)
}

/// `page` with each of `secrets` masked in every string of it: ids, titles,
/// urls, versions, every string in `fields` (keys too) at any depth, the
/// ids of `deletes` and `next_cursor`. The host masked the output's bytes
/// already, but a JSON writer may have escaped a secret there (`\/` for
/// `/`, `é` for `\u00e9`), which only the parsed strings show as it is, as
/// the action runner's `message_of` does. A page that is not valid any more
/// (two ids that only a secret told apart are one now) is refused.
fn masked_page(
    mut page: SyncPage,
    secrets: &[(String, Secret)],
) -> Result<SyncPage, CommandFailure> {
    if secrets.is_empty() {
        return Ok(page);
    }
    let mask = |text: &str| -> String {
        let masked = mask_secrets(text.as_bytes(), secrets);
        String::from_utf8_lossy(&masked).into_owned()
    };
    for item in &mut page.upserts {
        item.id = mask(&item.id);
        item.title = mask(&item.title);
        item.url = item.url.as_deref().map(mask);
        item.version = item.version.as_deref().map(mask);
        item.fields = masked_value(std::mem::take(&mut item.fields), &mask)
            .ok_or_else(|| failure(MASKED_PAGE, "the command's output is not a page"))?;
    }
    for id in &mut page.deletes {
        *id = mask(id);
    }
    page.next_cursor = page.next_cursor.as_deref().map(mask);
    page.validate()
        .map_err(|_| failure(MASKED_PAGE, "the command's output is not a page"))?;
    Ok(page)
}

/// `value` with `mask` applied to each string and each key of it; `None`
/// when two keys of an object are one once masked (they would merge silently).
fn masked_value(value: Value, mask: &impl Fn(&str) -> String) -> Option<Value> {
    Some(match value {
        Value::String(text) => Value::String(mask(&text)),
        Value::Array(items) => Value::Array(
            items
                .into_iter()
                .map(|v| masked_value(v, mask))
                .collect::<Option<Vec<Value>>>()?,
        ),
        Value::Object(members) => {
            let mut masked = Map::new();
            for (key, v) in members {
                if masked.insert(mask(&key), masked_value(v, mask)?).is_some() {
                    return None;
                }
            }
            Value::Object(masked)
        }
        other => other,
    })
}
