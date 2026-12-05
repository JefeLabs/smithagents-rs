//! Actions fulfilled by a command: the command line a binding makes for one
//! run, as it runs and as it is shown, with no call into the plugin; and the
//! approved line run, its command checked and its secrets given, its exit
//! and its output judged.
//!
//! Only a built-in plugin's declared command is run, found as every command
//! is (`CommandFinder::find`), with an argument vector and never a shell:
//! a value from a record or an input is one whole argument, never split,
//! joined or read again. What it printed is kept only as a message, each
//! secret it was given masked first; nothing of its arguments, its folder
//! or its output is logged.

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::Value;
use smithagents_core::action::{
    command_line_bytes, RunPlan, MAX_COMMAND_CWD_BYTES, MAX_COMMAND_LINE_BYTES,
    MAX_SHOWN_ARG_CHARS, MAX_SHOWN_CWD_CHARS,
};
use smithagents_core::plugin::ResourceItem;
use smithagents_plugin_host::{
    mask_secrets, ActionOutput, CommandRun, CommandRunError, Secret, Unresolved,
};
use smithagents_plugin_protocol::text::{hidden, line};
use smithagents_plugin_protocol::{ActionCommand, CommandDecl, CommandOutput};

use super::plan::{self, Planned};
use crate::plugins::manager::{clean_message, commands, Inner, Managed};
use crate::store::PlanToSend;

/// A command line over [`MAX_COMMAND_LINE_BYTES`], as
/// [`command_line_bytes`] measures it.
const ARGS_OVER: &str = "the command's arguments are over 256 KiB together; nothing was run";
/// A directory over [`MAX_COMMAND_CWD_BYTES`].
const CWD_OVER: &str = "the command's directory is over 4096 bytes; nothing was run";
/// More output than the host reads of an action's command.
const TOO_MUCH_OUTPUT: &str = "the command printed more than 256 KiB";

/// The plan of one run of an action bound to `binding`, on `target` (none
/// for an action that applies to no record) with the checked `inputs`; the
/// plugin is not called. Its arguments ([`ActionCommand::args_for`]) and
/// its directory ([`ActionCommand::cwd_for`]; `home` only for a binding
/// with no `cwd`: a `cwd` placeholder whose value is missing or not an
/// absolute path refuses the run, so a command meant for a record's folder
/// never runs in the daemon's home, which holds its database and its
/// token) as they will run, and as they are shown: the command's name, each
/// argument one line of at most 512 characters, the directory one of at
/// most 1024, and whether showing changed any. An [`ArgError`] refuses it
/// with its sentence, and so does a line over the bound the store keeps
/// ([`MAX_COMMAND_LINE_BYTES`], [`MAX_COMMAND_CWD_BYTES`]): nothing runs.
///
/// [`ArgError`]: smithagents_plugin_protocol::ArgError
pub(super) fn plan(
    home: &Path,
    binding: &ActionCommand,
    target: Option<&ResourceItem>,
    inputs: &Value,
) -> Planned {
    let row = target.map(plan::item_of);
    let args = match binding.args_for(row.as_ref(), inputs) {
        Ok(args) => args,
        Err(e) => return Planned::Failed(clean_message(&e.to_string())),
    };
    let cwd = match binding.cwd_for(row.as_ref(), inputs) {
        Ok(Some(dir)) => PathBuf::from(dir),
        Ok(None) => home.to_path_buf(),
        Err(e) => return Planned::Failed(clean_message(&e.to_string())),
    };
    if command_line_bytes(&args) > MAX_COMMAND_LINE_BYTES {
        return Planned::Failed(ARGS_OVER.to_owned());
    }
    if cwd.as_os_str().len() > MAX_COMMAND_CWD_BYTES {
        return Planned::Failed(CWD_OVER.to_owned());
    }
    let mut hidden_characters = false;
    let mut shown_args = Vec::with_capacity(args.len());
    for arg in &args {
        let (shown, changed) = shown(arg, MAX_SHOWN_ARG_CHARS);
        hidden_characters |= changed;
        shown_args.push(shown);
    }
    let dir = cwd.to_string_lossy();
    let (shown_cwd, changed) = shown(&dir, MAX_SHOWN_CWD_CHARS);
    // A folder whose name is not UTF-8 is shown changed too.
    hidden_characters |= changed || matches!(dir, std::borrow::Cow::Owned(_));
    let shown = RunPlan::Command {
        program: binding.name.clone(),
        args: shown_args,
        cwd: shown_cwd,
        hidden_characters,
    };
    let send = PlanToSend::Command {
        program: binding.name.clone(),
        args,
        cwd,
    };
    plan::planned(shown, send)
}

/// `text` as one line of at most `max` characters, and whether that
/// changed it.
fn shown(text: &str, max: usize) -> (String, bool) {
    let shown = line(text, max);
    let changed = shown != text;
    (shown, changed)
}

/// How a command's run ended.
pub(super) enum Ended {
    /// It exited 0: the message its output gave, if any.
    Done(Option<String>),
    /// It exited with a code its binding's `refused_exit` lists.
    Refused(String),
    /// Any other end; `started` says whether the command started (it may
    /// then have changed something), or never did (not found, or it could
    /// not be started, as in a folder that is not there).
    Failed { error: String, started: bool },
}

/// The command `program` that an approved line names, and the secrets its
/// `env` names, before anything runs; or the sentence the run fails with.
/// Only a built-in plugin's declared command, refused otherwise with the
/// manager's own sentences; checked now, by the manager's check of the
/// plugin's commands (`check_now`: when a check of the plugin already runs
/// it waits for that one, which began before this call, and takes its
/// answer), and when it is not ready, `setup_message` of what it
/// found (`needs <label> (<name>): <why>`); then its `env` secrets
/// resolved, one that does not resolve named by its key only (`the
/// command's secret <key> did not resolve`), never by the secrets
/// service's sentence.
pub(super) async fn prepare<'a>(
    inner: &Inner,
    plugin: &'a Managed,
    program: &str,
) -> Result<(&'a CommandDecl, Vec<(String, Secret)>), String> {
    let decl =
        commands::builtin_command(plugin, program).map_err(|e| clean_message(&e.to_string()))?;
    let missing = commands::check_now(inner, plugin).await;
    if let Some(missing) = missing.into_iter().find(|m| m.name == decl.name) {
        return Err(clean_message(&commands::setup_message(&[missing])));
    }
    match inner.secrets.command_env(plugin.manifest.id(), decl).await {
        Ok(secrets) => Ok((decl, secrets)),
        Err((key, Unresolved(_))) => Err(clean_message(&format!(
            "the command's secret {key} did not resolve"
        ))),
    }
}

/// Runs `decl`, the command of `binding`, with the approved `args` in
/// `cwd` and `secrets` as its `env`, for at most its `timeout_secs`, as
/// every command is run (no shell, stdin closed, stderr discarded, no
/// `SMITHAGENTS_*` variable, `MISE_NOT_FOUND_AUTO_INSTALL=false` so that a
/// mise shim in `cwd`, a folder a record chose, installs nothing, its
/// process group killed on a timeout or past 256 KiB of output), and
/// judges how it ended: exit 0 is done; a code
/// `refused_exit` lists is refused (`the command refused (exit status
/// <n>)`); any other exit, or a signal, is failed
/// (`CommandRunError::Failed`'s sentence). With `output = "json"`, the
/// output's message ([`message_of`]) is the outcome's message when done,
/// and the error when refused or failed. More than 256 KiB of output is
/// `the command printed more than 256 KiB`; any other error its own
/// sentence, the command not started only when it was not found or could
/// not be started.
pub(super) async fn run(
    inner: &Inner,
    decl: &CommandDecl,
    binding: &ActionCommand,
    args: &[String],
    cwd: &Path,
    secrets: &[(String, Secret)],
) -> Ended {
    let run = CommandRun {
        args,
        cwd,
        env: &[],
        timeout: Duration::from_secs(u64::from(binding.timeout_secs)),
    };
    match inner.commands.run_action(&decl.name, run, secrets).await {
        Ok(output) => judged(binding, &output, secrets),
        Err(CommandRunError::TooMuchOutput) => Ended::Failed {
            error: TOO_MUCH_OUTPUT.to_owned(),
            started: true,
        },
        Err(e) => Ended::Failed {
            started: !matches!(e, CommandRunError::NotFound | CommandRunError::NotStarted),
            error: clean_message(&e.to_string()),
        },
    }
}

/// How `output` ends a run of `binding`.
fn judged(binding: &ActionCommand, output: &ActionOutput, secrets: &[(String, Secret)]) -> Ended {
    let message = if matches!(binding.output, CommandOutput::Json) {
        message_of(&output.stdout, secrets)
    } else {
        None
    };
    match output.status {
        Some(0) => Ended::Done(message),
        Some(code) if binding.refused_exit.contains(&code) => Ended::Refused(
            message.unwrap_or_else(|| format!("the command refused (exit status {code})")),
        ),
        status => Ended::Failed {
            error: message.unwrap_or_else(|| CommandRunError::Failed { status }.to_string()),
            started: true,
        },
    }
}

/// The string `message` of the one JSON document `stdout` is, as one clean
/// line ([`clean_message`]); `None` when it is not one JSON document, has
/// no string `message`, or that is blank. Each of `secrets` is masked in it
/// (the host masked the output's bytes already, but a JSON writer may have
/// escaped a secret there, as `\/` for `/`): as it was read, then once its
/// white space and hidden characters are collapsed as a line's, with no
/// cut ([`collapsed`]: the whole of it, which the output's bound keeps
/// under 256 KiB), so that a secret printed with a tab for its blank is
/// masked whole before the cut to 1 KiB could leave its head; and once
/// more after the cut.
fn message_of(stdout: &[u8], secrets: &[(String, Secret)]) -> Option<String> {
    let document: Value = serde_json::from_slice(stdout).ok()?;
    let read = document.get("message")?.as_str()?;
    let masked = mask_secrets(read.as_bytes(), secrets);
    let collapsed = collapsed(&String::from_utf8_lossy(&masked));
    let masked = mask_secrets(collapsed.as_bytes(), secrets);
    let cleaned = clean_message(&String::from_utf8_lossy(&masked));
    let masked = mask_secrets(cleaned.as_bytes(), secrets);
    let message = String::from_utf8_lossy(&masked).into_owned();
    (!message.is_empty()).then_some(message)
}

/// `text` as a [`line`] has it before any cut: each [`hidden`] character a
/// space, each run of white space one space, trimmed; read whole, however
/// long (`line` reads at most
/// [`MAX_READ_CHARS`](smithagents_plugin_protocol::text::MAX_READ_CHARS)
/// characters).
fn collapsed(text: &str) -> String {
    text.split(|c: char| hidden(c) || c.is_whitespace())
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn secrets() -> Vec<(String, Secret)> {
        vec![("WORK_TOKEN".into(), Secret::new("w0rk/5ecret value"))]
    }

    #[test]
    fn a_message_is_one_line_with_no_secret_however_it_was_written() {
        let message = |json: &str| message_of(json.as_bytes(), &secrets());
        assert_eq!(message(r#"{"message":"done"}"#).as_deref(), Some("done"));
        // Escaped as JSON may write it, and with white space a line
        // collapses.
        assert_eq!(
            message(r#"{"message":"token w0rk\/5ecret value."}"#).as_deref(),
            Some("token [secret].")
        );
        assert_eq!(
            message(r#"{"message":"token w0rk/5ecret\tvalue"}"#).as_deref(),
            Some("token [secret]")
        );
        // Where the line is cut, the secret was masked before.
        let long = format!(r#"{{"message":"{}w0rk/5ecret value"}}"#, "a".repeat(1015));
        let cut = message(&long).unwrap();
        assert!(cut.len() <= 1024 && !cut.contains("w0rk"), "{cut}");
        // So too a secret holding a blank, printed with a tab for it, that
        // straddles the cut: collapsed and masked whole before the cut, no
        // head of it is left.
        for before in [1005, 1010, 1015, 1020] {
            let long = format!(
                r#"{{"message":"{}w0rk/5ecret\tvalue and more"}}"#,
                "a".repeat(before)
            );
            let cut = message(&long).unwrap();
            assert!(cut.len() <= 1024, "{before}");
            assert!(
                !cut.contains("w0rk") && !cut.contains("w0"),
                "{before}: {cut}"
            );
        }
        // And one that straddles the 65,536th character, after white space
        // that collapses to nothing: the collapse reads the whole message.
        let far = format!(
            r#"{{"message":"{}w0rk/5ecret\tvalue"}}"#,
            " ".repeat(65_528)
        );
        assert_eq!(message(&far).as_deref(), Some("[secret]"));
        // No message.
        for none in [
            "",
            "not json",
            r#"{"message":"a"} {"message":"b"}"#,
            r#"{"message":7}"#,
            r#"{"code":"busy"}"#,
            r#"{"message":" \t\n "}"#,
            r#"["message"]"#,
        ] {
            assert_eq!(message(none), None, "{none}");
        }
    }
}
