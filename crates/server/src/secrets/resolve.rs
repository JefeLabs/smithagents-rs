//! Following one source of a secret to a value or a sentence, and the two
//! memories of what commands answered.
//!
//! Every sentence a source can give is written here, and a provider's in
//! [`provider`](super::provider). A sentence is fixed text with at most a
//! variable's name (the file's, which
//! [`is_variable_name`](super::pointer::is_variable_name) bounds, or the
//! daemon's, made of a plugin id and a key), an exit status, a provider's
//! plugin id, and a plugin's name and command name, label and help (its
//! manifest's, which the manifest's checks bound): never a value, a
//! command's arguments, a reference or anything a command printed. The
//! daemon's log is given the same sentences, except that it never holds
//! text from `secrets.toml`: not what an entry points at, nor a table or a
//! key (see [`logged`]).

use std::borrow::Cow;
use std::collections::HashMap;
use std::env::VarError;
use std::fmt;
use std::future::Future;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use smithagents_core::secrets::{SecretOrigin, SecretState};
use smithagents_plugin_host::{secret_from_argv, CommandFinder, CommandRunError, Secret};
use smithagents_plugin_protocol::PluginId;
use tokio::time::Instant;

use super::file::Unusable;
use super::pointer::Pointer;

/// How long a value a command printed is used without running it again.
pub(crate) const VALUE_TTL: Duration = Duration::from_secs(5 * 60);
/// How long a command's failure, or its printing nothing, is given again
/// without running it.
pub(crate) const FAILURE_TTL: Duration = Duration::from_secs(30);

const PRINTED_NOTHING: &str = "its command printed nothing";
const DID_NOT_FINISH: &str = "its command did not finish within 10 s";
const PRINTED_TOO_MUCH: &str = "its command printed more than 64 KiB";
const NOT_STARTED: &str = "its command could not be started";
const ANSWER_LOST: &str = "its command's answer was lost";

/// The log's sentences for a `secrets.toml` entry's variable and provider.
const ENTRY_VARIABLE_NOT_SET: &str = "its entry's variable is not set";
const ENTRY_VARIABLE_NOT_UTF8: &str = "its entry's variable is not valid UTF-8";
pub(super) const ENTRY_NO_PROVIDER: &str = "its entry's provider does not provide secrets";

/// What the daemon's log says of a resolution of `source` (none: nothing
/// points anywhere) that ended in `state` with `sentence`.
///
/// The rule: **the log never holds text from `secrets.toml`.** The owner
/// writes that file by hand, and a token pasted into it, where a name
/// belongs or as a table or a key, passes or breaks its rules with its text
/// intact; the log keeps it after the file is fixed. The wire's sentence,
/// which reaches the holder of the daemon's token only, names what the
/// owner wrote; the log says only what became of it.
///
/// - `log`, when the outcome's maker gave one, is what the log says: the
///   class of the file's reason while the file cannot be used
///   ([`Outcome::unusable`]), or a provider's
///   fixed sentence for each way its resolution can end
///   ([`provider`](super::provider)).
/// - Else an entry's variable or provider is not named: the log says what
///   became of it.
/// - Else the sentence is logged as it is, for the sources whose sentences
///   hold nothing of the file: none (nothing points anywhere), the daemon's
///   own variable (made of a plugin id and a key), a plugin's own command
///   (its manifest's label and help) and an entry's command (an exit status
///   at most, never its arguments). Every source is named here, so a new
///   one does not compile until someone decides what its log says.
pub(crate) fn logged<'a>(
    source: Option<&Source>,
    state: SecretState,
    sentence: &'a str,
    log: Option<&'a str>,
) -> &'a str {
    if let Some(log) = log {
        return log;
    }
    match source {
        Some(Source::File(Pointer::Env(_))) if state == SecretState::Failed => {
            ENTRY_VARIABLE_NOT_UTF8
        }
        Some(Source::File(Pointer::Env(_))) => ENTRY_VARIABLE_NOT_SET,
        Some(Source::File(Pointer::Provider { .. })) => ENTRY_NO_PROVIDER,
        None
        | Some(
            Source::DaemonVariable(_)
            | Source::PluginCommand { .. }
            | Source::File(Pointer::Command(_)),
        ) => sentence,
    }
}

fn variable_not_set(name: &str) -> String {
    format!("the variable {name} is not set")
}

fn variable_not_utf8(name: &str) -> String {
    format!("the variable {name} is not valid UTF-8")
}

fn command_failed(status: Option<i32>) -> String {
    match status {
        Some(code) => format!("its command failed (exit status {code})"),
        None => "its command failed (no exit status)".to_string(),
    }
}

/// `needs LABEL (NAME): not installed`, in the voice of a plugin's
/// `needs_setup`.
fn not_installed(label: &str, command: &str) -> String {
    format!("needs {label} ({command}): not installed")
}

fn not_signed_in(label: &str, help: Option<&str>) -> String {
    match help {
        Some(help) => format!("{label} is not signed in. {help}"),
        None => format!("{label} is not signed in"),
    }
}

fn did_not_answer(label: &str) -> String {
    format!("{label} did not answer within 10 s")
}

fn printed_too_much(label: &str) -> String {
    format!("{label} printed more than 64 KiB")
}

fn could_not_start(label: &str) -> String {
    format!("{label} could not be started")
}

fn answer_lost(label: &str) -> String {
    format!("{label}'s answer was lost")
}

/// What a secret's value comes from. `Debug` names and counts only, as
/// [`Pointer`]'s: a command's arguments are counted, never printed. Never
/// log one, nor its `Debug`: a file's source names a variable, a program or a
/// provider as the owner wrote it in `secrets.toml`.
#[derive(Clone, PartialEq, Eq, Hash)]
pub(crate) enum Source {
    /// The plugin's entry in `secrets.toml`.
    File(Pointer),
    /// The daemon's variable `SMITHAGENTS_SECRET_<PLUGIN>__<KEY>`, by name.
    DaemonVariable(String),
    /// A built-in plugin's `from_command`: its command's name and label (the
    /// `[[commands]]` entry's), its arguments, and the secret's `help`.
    PluginCommand {
        command: String,
        args: Vec<String>,
        label: String,
        help: Option<String>,
    },
}

/// `File(Command { program: "/opt/homebrew/bin/gh", args: 2 })`,
/// `DaemonVariable("NAME")`,
/// `PluginCommand { command: "gh", args: 2, label: "GitHub CLI", help: None }`.
impl fmt::Debug for Source {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Source::File(pointer) => f.debug_tuple("File").field(pointer).finish(),
            Source::DaemonVariable(name) => f.debug_tuple("DaemonVariable").field(name).finish(),
            Source::PluginCommand {
                command,
                args,
                label,
                help,
            } => f
                .debug_struct("PluginCommand")
                .field("command", command)
                .field("args", &args.len())
                .field("label", label)
                .field("help", help)
                .finish(),
        }
    }
}

impl Source {
    /// The source as the wire shows it, a command's arguments counted or
    /// left out.
    pub(crate) fn origin(&self) -> SecretOrigin {
        match self {
            Source::File(pointer) => pointer.origin(),
            Source::DaemonVariable(name) => SecretOrigin::DaemonVariable { name: name.clone() },
            Source::PluginCommand { command, label, .. } => SecretOrigin::PluginCommand {
                command: command.clone(),
                label: label.clone(),
            },
        }
    }
}

/// What following a source found: a value, or the secret's state and the one
/// sentence that says why there is none. The derived `Debug` prints a value
/// as [`Secret`]'s does, `Secret(..)`.
#[derive(Debug, Clone)]
pub(crate) enum Outcome {
    Value(Secret),
    Missing {
        state: SecretState,
        sentence: String,
        /// What the daemon's log says in place of `sentence` (see
        /// [`logged`]), which holds no text from `secrets.toml`: a
        /// provider's fixed sentence (its wire sentence names the provider
        /// and can repeat what its own secret's entry points at), or the
        /// class of the file's reason while the file cannot be used.
        log: Option<Cow<'static, str>>,
    },
}

impl Outcome {
    pub(crate) fn missing(state: SecretState, sentence: impl Into<String>) -> Outcome {
        Outcome::Missing {
            state,
            sentence: sentence.into(),
            log: None,
        }
    }

    /// The file cannot be used: `failed`, with the file's sentence, logged
    /// as its reason's class ([`Unusable::logged`]). The two texts come
    /// together from the one reason they were made of.
    pub(crate) fn unusable(unusable: &Unusable) -> Outcome {
        Outcome::Missing {
            state: SecretState::Failed,
            sentence: unusable.sentence().to_owned(),
            log: Some(Cow::Owned(unusable.logged().to_owned())),
        }
    }

    /// [`Outcome::missing`], logged as `log`.
    pub(crate) fn logged_as(
        state: SecretState,
        sentence: impl Into<String>,
        log: impl Into<Cow<'static, str>>,
    ) -> Outcome {
        Outcome::Missing {
            state,
            sentence: sentence.into(),
            log: Some(log.into()),
        }
    }

    /// How long this answer of a command is given again without running it.
    fn kept_for(&self) -> Duration {
        match self {
            Outcome::Value(_) => VALUE_TTL,
            Outcome::Missing { .. } => FAILURE_TTL,
        }
    }
}

/// One source's last answer and when it arrived; `None` before the first
/// run, after an answer that is not kept, and while a run replaces an
/// answer that passed its time.
type Kept = Option<(Instant, Outcome)>;
/// One source's memory. Its lock is held while the source's command runs.
type Slot = Arc<tokio::sync::Mutex<Kept>>;

/// What commands answered, per source, and the running of them.
///
/// Only a command's answer is remembered (a `secrets.toml` command pointer,
/// a plugin's own command, or a provider's command for a provider pointer,
/// through [`Memory::remember`]): a value for [`VALUE_TTL`], a failure or
/// nothing printed for [`FAILURE_TTL`], on tokio's clock. A variable is read
/// at each use, and a plugin's command that is not installed ran nothing:
/// neither is remembered. A provider pointer is followed by the service,
/// which gives [`Memory::remember`] its resolution.
///
/// The map's lock is held only to find or drop a slot, never across an
/// `.await`. A slot's lock is held while its command runs, so every other
/// asker of the same source waits and then takes the answer the first one
/// stored. Dropping a source removes its slot: a run still going on it
/// keeps its answer to the askers already waiting there, and the next asker
/// gets a new slot and runs the command again.
///
/// The map has at most one slot per command source and provider reference
/// followed since it was last emptied: the file's command and provider
/// entries and the plugins' declarations, which the service drops all at
/// once when it reads a changed file, writes it, or checks everything. A
/// slot whose answer passed its time is not removed from the map, but the
/// next asker that finds it so takes the answer out before running the
/// command, so no value is held past its time by a run that is cancelled.
pub(crate) struct Memory {
    finder: CommandFinder,
    slots: Mutex<HashMap<Source, Slot>>,
}

impl Memory {
    /// Finds a plugin's own command with `finder`.
    pub(crate) fn new(finder: CommandFinder) -> Memory {
        Memory {
            finder,
            slots: Mutex::new(HashMap::new()),
        }
    }

    /// The outcome of `source`, a variable or a command: a variable is read
    /// now; a command's answer is taken from memory while fresh (a value
    /// 5 min, a failure 30 s, on tokio's clock), else run once while every
    /// other asker of the same source waits.
    pub(crate) async fn follow(&self, source: &Source) -> Outcome {
        match source {
            Source::File(Pointer::Env(name)) | Source::DaemonVariable(name) => read_variable(name),
            // The service follows a provider pointer itself, and never gives
            // one here; were one given, it would run nothing.
            Source::File(Pointer::Provider { provider, .. }) => super::provider::unknown(provider),
            Source::File(Pointer::Command(argv)) => {
                self.remembered(source, async {
                    (file_command(secret_from_argv(argv).await), true)
                })
                .await
            }
            Source::PluginCommand {
                command,
                args,
                label,
                help,
            } => {
                self.remembered(source, async {
                    let answer = self.finder.secret(command, args).await;
                    // A command that is not installed ran nothing and
                    // answered nothing, so it is not remembered: looking it
                    // up again costs two `metadata` calls per search
                    // directory and logs nothing, and remembering it would
                    // hide an install for 30 s (plan decision 15).
                    let ran = !matches!(answer, Err(CommandRunError::NotFound));
                    (plugin_command(answer, command, label, help.as_deref()), ran)
                })
                .await
            }
        }
    }

    /// The memory and single flight of [`Memory::follow`], around any
    /// resolution of `source`: the answer `source`'s slot holds while it is
    /// fresh; else `run`'s, started only once the slot is held (every other
    /// asker of `source` waits for it) and kept as a command's answer is, a
    /// value 5 min and anything else 30 s. A provider's run is remembered so.
    pub(crate) async fn remember(
        &self,
        source: &Source,
        run: impl Future<Output = Outcome>,
    ) -> Outcome {
        self.remembered(source, async { (run.await, true) }).await
    }

    /// Forgets what `source` answered: its next [`Memory::follow`] runs it.
    pub(crate) fn drop_source(&self, source: &Source) {
        self.slots().remove(source);
    }

    /// Forgets what every reference of the provider `provider` answered,
    /// and nothing else.
    pub(crate) fn drop_provider(&self, provider: &PluginId) {
        self.slots().retain(|source, _| {
            !matches!(
                source,
                Source::File(Pointer::Provider { provider: of, .. }) if of == provider
            )
        });
    }

    /// Forgets every answer.
    pub(crate) fn drop_all(&self) {
        self.slots().clear();
    }

    fn slots(&self) -> std::sync::MutexGuard<'_, HashMap<Source, Slot>> {
        self.slots.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// `source`'s slot, made when it has none.
    fn slot(&self, source: &Source) -> Slot {
        let mut slots = self.slots();
        if let Some(slot) = slots.get(source) {
            return slot.clone();
        }
        let slot = Slot::default();
        slots.insert(source.clone(), slot.clone());
        slot
    }

    /// The answer `source`'s slot holds while it is fresh; else `run`'s,
    /// stored when `run` says the command ran. `run` is not started before
    /// the slot is held and emptied.
    async fn remembered(
        &self,
        source: &Source,
        run: impl Future<Output = (Outcome, bool)>,
    ) -> Outcome {
        let slot = self.slot(source);
        let mut kept = slot.lock().await;
        if let Some((at, outcome)) = &*kept {
            if at.elapsed() < outcome.kept_for() {
                return outcome.clone();
            }
        }
        // Past its time: out of the slot before the run, so a cancelled run
        // leaves no stale value behind.
        kept.take();
        let (outcome, ran) = run.await;
        *kept = ran.then(|| (Instant::now(), outcome.clone()));
        outcome
    }
}

/// A variable of the daemon's environment, read now. Empty is not set.
fn read_variable(name: &str) -> Outcome {
    match std::env::var(name) {
        Ok(value) if !value.is_empty() => Outcome::Value(Secret::new(value)),
        Ok(_) | Err(VarError::NotPresent) => {
            Outcome::missing(SecretState::Empty, variable_not_set(name))
        }
        Err(VarError::NotUnicode(_)) => {
            Outcome::missing(SecretState::Failed, variable_not_utf8(name))
        }
    }
}

/// What a `secrets.toml` command pointer's run is.
fn file_command(answer: Result<Option<Secret>, CommandRunError>) -> Outcome {
    let failed = |sentence: String| Outcome::missing(SecretState::Failed, sentence);
    match answer {
        Ok(Some(secret)) => Outcome::Value(secret),
        Ok(None) => Outcome::missing(SecretState::Empty, PRINTED_NOTHING),
        Err(CommandRunError::Failed { status }) => failed(command_failed(status)),
        Err(CommandRunError::Timeout) => failed(DID_NOT_FINISH.into()),
        Err(CommandRunError::TooMuchOutput { .. }) => failed(PRINTED_TOO_MUCH.into()),
        // A command pointer is not looked for: the system starts it or not.
        Err(CommandRunError::NotFound | CommandRunError::NotStarted) => failed(NOT_STARTED.into()),
        Err(CommandRunError::OutputLost) => failed(ANSWER_LOST.into()),
    }
}

/// What a run of a plugin's own command is: failing or printing nothing is
/// not being signed in.
fn plugin_command(
    answer: Result<Option<Secret>, CommandRunError>,
    command: &str,
    label: &str,
    help: Option<&str>,
) -> Outcome {
    let failed = |sentence: String| Outcome::missing(SecretState::Failed, sentence);
    match answer {
        Ok(Some(secret)) => Outcome::Value(secret),
        Ok(None) | Err(CommandRunError::Failed { .. }) => {
            Outcome::missing(SecretState::SignedOut, not_signed_in(label, help))
        }
        Err(CommandRunError::NotFound) => {
            Outcome::missing(SecretState::Unavailable, not_installed(label, command))
        }
        Err(CommandRunError::Timeout) => failed(did_not_answer(label)),
        Err(CommandRunError::TooMuchOutput { .. }) => failed(printed_too_much(label)),
        Err(CommandRunError::NotStarted) => failed(could_not_start(label)),
        Err(CommandRunError::OutputLost) => failed(answer_lost(label)),
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    #[cfg(unix)]
    use std::os::unix::fs::PermissionsExt;
    use std::path::{Path, PathBuf};
    use std::sync::Arc;
    use std::time::Duration;

    use smithagents_core::secrets::{SecretOrigin, SecretState};
    use smithagents_plugin_host::{CommandFinder, Secret};
    use tempfile::TempDir;
    use tokio::task::JoinHandle;

    use super::*;
    use crate::secrets::file::{FileRead, SecretsFile};
    use crate::secrets::pointer::Pointer;
    use crate::test_log::Log;
    use SecretState::{Empty, Failed, SignedOut, Unavailable};

    /// Removes a variable the test set when dropped, also when an assertion
    /// fails first.
    struct Unset(&'static str);

    impl Drop for Unset {
        fn drop(&mut self) {
            std::env::remove_var(self.0);
        }
    }

    fn no_finder() -> CommandFinder {
        CommandFinder::new(vec![])
    }

    fn sh_source(body: &str) -> Source {
        Source::File(Pointer::Command(vec![
            "/bin/sh".into(),
            "-c".into(),
            body.into(),
        ]))
    }

    /// The plugin's own `gh auth token`, labelled as the GitHub CLI.
    fn gh_source(help: Option<&str>) -> Source {
        Source::PluginCommand {
            command: "gh".into(),
            args: vec!["auth".into(), "token".into()],
            label: "GitHub CLI".into(),
            help: help.map(Into::into),
        }
    }

    /// Writes an executable shell script `name` into `dir`.
    #[cfg(unix)]
    fn script(dir: &Path, name: &str, body: &str) -> PathBuf {
        let path = dir.join(name);
        fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        path
    }

    /// How many lines the command appended to `runs`: one per run.
    fn count(runs: &Path) -> usize {
        fs::read_to_string(runs).map_or(0, |text| text.lines().count())
    }

    /// Waits until the command has started `n` times while `asker` runs it.
    /// No deadline of its own: when the command never starts, the asker's
    /// run ends (at the latest by the command's own 10 s limit), and that
    /// fails the test.
    async fn until_runs(runs: &Path, n: usize, asker: &JoinHandle<Outcome>) {
        loop {
            let ended = asker.is_finished();
            if count(runs) >= n {
                return;
            }
            assert!(!ended, "the asker's run ended before the command started");
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    /// Yields until `n` hold `src`'s slot: the map and the askers that took
    /// it. Bounded by turns, not by time.
    async fn until_slot_held(memory: &Memory, src: &Source, n: usize) {
        for _ in 0..10_000 {
            let held = memory
                .slots
                .lock()
                .unwrap()
                .get(src)
                .map_or(0, Arc::strong_count);
            if held == n {
                return;
            }
            tokio::task::yield_now().await;
        }
        panic!("the slot was never held by {n}");
    }

    /// `memory.follow(src)` in a task of its own.
    fn ask(memory: &Arc<Memory>, src: &Source) -> JoinHandle<Outcome> {
        let (memory, src) = (memory.clone(), src.clone());
        tokio::spawn(async move { memory.follow(&src).await })
    }

    #[track_caller]
    fn assert_value(out: Outcome, want: &str) {
        match out {
            Outcome::Value(secret) => assert_eq!(secret.expose(), want),
            Outcome::Missing {
                state, sentence, ..
            } => {
                panic!("no value: {state:?}, {sentence:?}")
            }
        }
    }

    #[track_caller]
    fn assert_missing(out: Outcome, state: SecretState, sentence: &str) {
        match out {
            Outcome::Missing {
                state: found,
                sentence: said,
                ..
            } => assert_eq!((found, said.as_str()), (state, sentence)),
            Outcome::Value(_) => panic!("a value, where {sentence:?} was expected"),
        }
    }

    #[test]
    fn the_log_names_no_entry_s_variable_or_provider() {
        let env = Source::File(Pointer::Env("ghp_fake5ecret0".into()));
        assert_eq!(
            logged(
                Some(&env),
                Empty,
                "the variable ghp_fake5ecret0 is not set",
                None
            ),
            "its entry's variable is not set"
        );
        assert_eq!(
            logged(
                Some(&env),
                Failed,
                "the variable ghp_fake5ecret0 is not valid UTF-8",
                None
            ),
            "its entry's variable is not valid UTF-8"
        );
        let provider = Source::File(Pointer::Provider {
            provider: "fake-5ecret".parse().unwrap(),
            reference: "team/ref-5ecret".into(),
        });
        // A provider's resolution gives the log's sentence; one without is
        // said not to provide secrets.
        assert_eq!(
            logged(
                Some(&provider),
                Unavailable,
                "no plugin named fake-5ecret provides secrets",
                None
            ),
            "its entry's provider does not provide secrets"
        );
        let unknown = super::super::provider::unknown(&"fake-5ecret".parse().unwrap());
        let Outcome::Missing {
            state,
            sentence,
            log,
        } = unknown
        else {
            panic!("an unknown provider gives no value");
        };
        assert_eq!(sentence, "no plugin named fake-5ecret provides secrets");
        assert_eq!(
            logged(Some(&provider), state, &sentence, log.as_deref()),
            "its entry's provider does not provide secrets"
        );
        assert_eq!(
            logged(
                Some(&provider),
                Unavailable,
                "Fake Vault is not set up: the variable ghp_fake5ecret0 is not set",
                Some("its entry's provider is not set up")
            ),
            "its entry's provider is not set up"
        );
        // Every other sentence holds nothing of the file's: the daemon's own
        // variable, a command's status, a plugin's own command's label.
        let daemon = Source::DaemonVariable("SMITHAGENTS_SECRET_GITHUB__TOKEN".into());
        let (command, gh) = (sh_source("exit 3"), gh_source(None));
        for (source, state, sentence) in [
            (
                Some(&daemon),
                Empty,
                "the variable SMITHAGENTS_SECRET_GITHUB__TOKEN is not set",
            ),
            (Some(&command), Failed, "its command failed (exit status 3)"),
            (Some(&gh), SignedOut, "GitHub CLI is not signed in"),
            (None, SecretState::NotSet, "nothing is configured for it"),
        ] {
            assert_eq!(logged(source, state, sentence, None), sentence);
        }

        // While the file cannot be used, every resolution fails with its
        // sentence, under whichever of these sources the secret is shown
        // as taken from; the sentence names a table pasted as written, and
        // the log says the reason's class.
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("secrets.toml");
        fs::write(&path, "[ghp_fake5ecret0]\ntoken = { env = \"X\" }\n").unwrap();
        // 0600 whatever the umask: under 002 the file is one group can
        // write, which cannot be used for that reason first.
        #[cfg(unix)]
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
        let mut file = SecretsFile::new(path);
        file.refresh();
        let FileRead::Unusable(unusable) = file.current().clone() else {
            panic!("a table that is not a plugin id: {:?}", file.status());
        };
        assert_eq!(
            unusable.sentence(),
            "secrets.toml cannot be used: [ghp_fake5ecret0] is not a plugin id"
        );
        let Outcome::Missing {
            state,
            sentence,
            log,
        } = Outcome::unusable(&unusable)
        else {
            panic!("the file's outcome gives no value");
        };
        assert_eq!((state, sentence.as_str()), (Failed, unusable.sentence()));
        for source in [None, Some(&daemon), Some(&gh)] {
            assert_eq!(
                logged(source, state, &sentence, log.as_deref()),
                "secrets.toml cannot be used: a table is not a plugin id",
                "{source:?}"
            );
        }
    }

    #[tokio::test]
    async fn a_variable_is_read_at_each_use() {
        let _unset = (Unset("A1_RESOLVE_VAR_Q1"), Unset("A1_RESOLVE_DAEMON_Q2"));
        let memory = Memory::new(no_finder());
        let src = Source::File(Pointer::Env("A1_RESOLVE_VAR_Q1".into()));
        let not_set = "the variable A1_RESOLVE_VAR_Q1 is not set";
        assert_missing(memory.follow(&src).await, Empty, not_set);
        std::env::set_var("A1_RESOLVE_VAR_Q1", "first-5ecret");
        assert_value(memory.follow(&src).await, "first-5ecret");
        std::env::set_var("A1_RESOLVE_VAR_Q1", "second-5ecret");
        assert_value(memory.follow(&src).await, "second-5ecret");
        std::env::set_var("A1_RESOLVE_VAR_Q1", "");
        assert_missing(memory.follow(&src).await, Empty, not_set);

        // The daemon's own variable is read the same way.
        let daemon = Source::DaemonVariable("A1_RESOLVE_DAEMON_Q2".into());
        let not_set = "the variable A1_RESOLVE_DAEMON_Q2 is not set";
        assert_missing(memory.follow(&daemon).await, Empty, not_set);
        std::env::set_var("A1_RESOLVE_DAEMON_Q2", "daemon-5ecret");
        assert_value(memory.follow(&daemon).await, "daemon-5ecret");

        let provider = Source::File(Pointer::Provider {
            provider: "fake-vault".parse().unwrap(),
            reference: "team/x".into(),
        });
        memory.follow(&provider).await;
        assert!(
            memory.slots.lock().unwrap().is_empty(),
            "neither a variable nor a provider is remembered"
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_variable_that_is_not_utf8_says_so_and_nothing_of_its_value() {
        use std::ffi::OsStr;
        use std::os::unix::ffi::OsStrExt;

        let _unset = Unset("A1_RESOLVE_NOT_UTF8_Q3");
        std::env::set_var(
            "A1_RESOLVE_NOT_UTF8_Q3",
            OsStr::from_bytes(b"bad-5ecret-\xff"),
        );
        let src = Source::File(Pointer::Env("A1_RESOLVE_NOT_UTF8_Q3".into()));
        let out = Memory::new(no_finder()).follow(&src).await;
        assert!(!format!("{out:?}").contains("5ecret"), "{out:?}");
        assert_missing(
            out,
            Failed,
            "the variable A1_RESOLVE_NOT_UTF8_Q3 is not valid UTF-8",
        );
    }

    // Review Focus 2: nothing a command printed, and none of its arguments,
    // reaches a sentence, a `Debug` print or the log.
    #[cfg(unix)]
    #[tokio::test]
    async fn each_command_failure_has_its_sentence_and_none_of_its_output() {
        let (log, _capturing) = Log::capture();
        for (body, state, sentence) in [
            ("exit 0", Empty, "its command printed nothing"),
            (
                "echo out-5ecret; echo err-5ecret >&2; exit 3",
                Failed,
                "its command failed (exit status 3)",
            ),
            ("kill -9 $$", Failed, "its command failed (no exit status)"),
            (
                "head -c 70000 /dev/zero | tr '\\0' x",
                Failed,
                "its command printed more than 64 KiB",
            ),
        ] {
            let out = Memory::new(no_finder()).follow(&sh_source(body)).await;
            assert!(!format!("{out:?}").contains("5ecret"), "{out:?}");
            assert_missing(out, state, sentence);
        }
        let gone = Source::File(Pointer::Command(vec![
            "/nonexistent/smithagents-no-such-program".into(),
            "--token".into(),
            "pasted-5ecret".into(),
        ]));
        assert_missing(
            Memory::new(no_finder()).follow(&gone).await,
            Failed,
            "its command could not be started",
        );
        let provider = Source::File(Pointer::Provider {
            provider: "fake-vault".parse().unwrap(),
            reference: "team/x".into(),
        });
        assert_missing(
            Memory::new(no_finder()).follow(&provider).await,
            Unavailable,
            "no plugin named fake-vault provides secrets",
        );

        // The start that failed was logged, by its kind only.
        assert_eq!(log.lines("a command could not be started").len(), 1);
        assert_eq!(log.lines("5ecret"), Vec::<String>::new());
        assert_eq!(
            log.lines("smithagents-no-such-program"),
            Vec::<String>::new()
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_plugin_s_own_command_says_signed_out_with_its_help() {
        let bin = TempDir::new().unwrap();
        let memory = || Memory::new(CommandFinder::new(vec![bin.path().into()]));
        let help = Some("Run: gh auth login");

        assert_missing(
            memory().follow(&gh_source(help)).await,
            Unavailable,
            "needs GitHub CLI (gh): not installed",
        );
        for body in ["exit 1", "exit 0"] {
            script(bin.path(), "gh", body);
            assert_missing(
                memory().follow(&gh_source(help)).await,
                SignedOut,
                "GitHub CLI is not signed in. Run: gh auth login",
            );
            assert_missing(
                memory().follow(&gh_source(None)).await,
                SignedOut,
                "GitHub CLI is not signed in",
            );
        }
        script(bin.path(), "gh", "head -c 70000 /dev/zero | tr '\\0' x");
        assert_missing(
            memory().follow(&gh_source(help)).await,
            Failed,
            "GitHub CLI printed more than 64 KiB",
        );
        // Found, and its interpreter is missing: the system cannot start it.
        let gh = bin.path().join("gh");
        fs::write(&gh, "#!/nonexistent/smithagents-no-such-shell\n").unwrap();
        assert_missing(
            memory().follow(&gh_source(help)).await,
            Failed,
            "GitHub CLI could not be started",
        );
        script(bin.path(), "gh", "echo gh-5ecret");
        assert_value(memory().follow(&gh_source(help)).await, "gh-5ecret");
    }

    // The paused clock moves through the 10 s while the command sleeps: the
    // test waits for none of it.
    #[cfg(unix)]
    #[tokio::test(start_paused = true)]
    async fn a_command_past_its_ten_seconds_is_stopped_and_says_so() {
        let bin = TempDir::new().unwrap();
        script(bin.path(), "gh", "exec sleep 600");
        let memory = Memory::new(CommandFinder::new(vec![bin.path().into()]));
        assert_missing(
            memory.follow(&sh_source("exec sleep 600")).await,
            Failed,
            "its command did not finish within 10 s",
        );
        assert_missing(
            memory.follow(&gh_source(None)).await,
            Failed,
            "GitHub CLI did not answer within 10 s",
        );
    }

    // Review Focus 5. `follow` runs the command on the real clock; the clock
    // is paused only while no process runs (a paused clock would race the
    // command's timeout), and at once after the answer is stored, so how
    // long anything takes on the real clock changes no assertion.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_value_is_remembered_five_minutes() {
        assert_eq!(VALUE_TTL, Duration::from_secs(5 * 60));
        let dir = TempDir::new().unwrap();
        let (runs, value) = (dir.path().join("runs.log"), dir.path().join("value"));
        let memory = Memory::new(no_finder());
        let src = sh_source(&format!(
            "echo run >> '{}'; cat '{}'",
            runs.display(),
            value.display()
        ));
        fs::write(&value, "v1-5ecret\n").unwrap();
        let out = memory.follow(&src).await;
        tokio::time::pause();
        assert_value(out, "v1-5ecret");
        fs::write(&value, "v2-5ecret\n").unwrap();
        tokio::time::advance(VALUE_TTL - Duration::from_secs(1)).await;
        assert_value(memory.follow(&src).await, "v1-5ecret");
        tokio::time::advance(Duration::from_secs(2)).await;
        tokio::time::resume();
        assert_value(memory.follow(&src).await, "v2-5ecret");
        assert_eq!(count(&runs), 2);

        // Dropping another source keeps this one's value.
        fs::write(&value, "v3-5ecret\n").unwrap();
        memory.drop_source(&sh_source("exit 0"));
        assert_value(memory.follow(&src).await, "v2-5ecret");
        assert_eq!(count(&runs), 2);
        // A check or a forget: the next follow runs it at once.
        memory.drop_source(&src);
        assert_value(memory.follow(&src).await, "v3-5ecret");
        assert_eq!(count(&runs), 3);
        fs::write(&value, "v4-5ecret\n").unwrap();
        memory.drop_all();
        assert_value(memory.follow(&src).await, "v4-5ecret");
        assert_eq!(count(&runs), 4);
    }

    // Review Focus 5: a signed-out command is not run on every use.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_failure_or_nothing_printed_is_remembered_thirty_seconds() {
        assert_eq!(FAILURE_TTL, Duration::from_secs(30));
        let dir = TempDir::new().unwrap();
        let memory = Memory::new(no_finder());
        for (n, (tail, state, sentence)) in [
            ("exit 1", Failed, "its command failed (exit status 1)"),
            ("true", Empty, "its command printed nothing"),
        ]
        .into_iter()
        .enumerate()
        {
            let runs = dir.path().join(format!("runs-{n}.log"));
            let src = sh_source(&format!("echo run >> '{}'; {tail}", runs.display()));
            let out = memory.follow(&src).await;
            tokio::time::pause();
            assert_missing(out, state, sentence);
            tokio::time::advance(FAILURE_TTL - Duration::from_secs(1)).await;
            assert_missing(memory.follow(&src).await, state, sentence);
            assert_eq!(count(&runs), 1, "{tail}: remembered, not run");
            tokio::time::advance(Duration::from_secs(2)).await;
            tokio::time::resume();
            assert_missing(memory.follow(&src).await, state, sentence);
            assert_eq!(count(&runs), 2, "{tail}: run again");
        }
    }

    // Review Focus 5 for a plugin's own command: signed out, it is not run on
    // every pass of the queue; signed in, not on every request.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_plugin_s_own_command_is_remembered_thirty_seconds_signed_out_and_five_minutes_signed_in(
    ) {
        let (bin, logs) = (TempDir::new().unwrap(), TempDir::new().unwrap());
        let runs = logs.path().join("runs.log");
        let memory = Memory::new(CommandFinder::new(vec![bin.path().into()]));
        let src = gh_source(None);
        let signed_out = "GitHub CLI is not signed in";

        script(
            bin.path(),
            "gh",
            &format!("echo run >> '{}'; exit 1", runs.display()),
        );
        let out = memory.follow(&src).await;
        tokio::time::pause();
        assert_missing(out, SignedOut, signed_out);
        tokio::time::advance(FAILURE_TTL - Duration::from_secs(1)).await;
        assert_missing(memory.follow(&src).await, SignedOut, signed_out);
        assert_eq!(count(&runs), 1, "signed out: remembered, not run");
        tokio::time::advance(Duration::from_secs(2)).await;
        tokio::time::resume();
        assert_missing(memory.follow(&src).await, SignedOut, signed_out);
        assert_eq!(count(&runs), 2, "signed out: run again past 30 s");

        // Signed in, and forgotten (a check, or a fresh sign-in).
        script(
            bin.path(),
            "gh",
            &format!("echo run >> '{}'; echo gh-5ecret", runs.display()),
        );
        memory.drop_source(&src);
        let out = memory.follow(&src).await;
        tokio::time::pause();
        assert_value(out, "gh-5ecret");
        assert_value(memory.follow(&src).await, "gh-5ecret");
        assert_eq!(count(&runs), 3, "signed in: one run");
        tokio::time::advance(VALUE_TTL - Duration::from_secs(1)).await;
        assert_value(memory.follow(&src).await, "gh-5ecret");
        assert_eq!(count(&runs), 3, "signed in: remembered, not run");
        tokio::time::advance(Duration::from_secs(2)).await;
        tokio::time::resume();
        assert_value(memory.follow(&src).await, "gh-5ecret");
        assert_eq!(count(&runs), 4, "signed in: run again past five minutes");
    }

    // A plugin's own command that is not installed ran nothing: it is looked
    // for again at the next use, so an install is seen at once.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_command_that_is_not_installed_is_looked_for_at_each_use() {
        let bin = TempDir::new().unwrap();
        let memory = Memory::new(CommandFinder::new(vec![bin.path().into()]));
        assert_missing(
            memory.follow(&gh_source(None)).await,
            Unavailable,
            "needs GitHub CLI (gh): not installed",
        );
        script(bin.path(), "gh", "echo gh-5ecret");
        assert_value(memory.follow(&gh_source(None)).await, "gh-5ecret");
    }

    // Review Focus 5: askers of one source share one run. A runtime of two
    // threads, so the askers really ask at once.
    #[cfg(unix)]
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn askers_of_one_command_at_once_run_it_once() {
        let dir = TempDir::new().unwrap();
        let runs = dir.path().join("runs.log");
        let memory = Arc::new(Memory::new(no_finder()));
        let src = sh_source(&format!(
            "echo run >> '{}'; sleep 0.3; echo shared-5ecret",
            runs.display()
        ));
        let askers: Vec<_> = (0..4).map(|_| ask(&memory, &src)).collect();
        for asker in askers {
            assert_value(asker.await.unwrap(), "shared-5ecret");
        }
        assert_eq!(count(&runs), 1);
    }

    // Decision 4: a dropped slot is gone. The run in flight keeps its answer
    // to its own asker and to an asker already waiting on that slot (they
    // asked before the drop); the next asker gets a new slot and runs the
    // command again.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_drop_during_a_run_leaves_its_answer_to_the_askers_already_there() {
        for drop_everything in [false, true] {
            let dir = TempDir::new().unwrap();
            let path = |name: &str| dir.path().join(name);
            let (runs, go, value) = (path("runs.log"), path("go"), path("value"));
            let memory = Arc::new(Memory::new(no_finder()));
            let src = sh_source(&format!(
                "echo run >> '{}'; until [ -e '{}' ]; do sleep 0.02; done; cat '{}'",
                runs.display(),
                go.display(),
                value.display()
            ));
            fs::write(&value, "v1-5ecret\n").unwrap();
            let in_flight = ask(&memory, &src);
            until_runs(&runs, 1, &in_flight).await;
            let waiting = ask(&memory, &src);
            // The map, the asker in flight and the one waiting behind it.
            until_slot_held(&memory, &src, 3).await;
            if drop_everything {
                memory.drop_all();
            } else {
                memory.drop_source(&src);
            }
            fs::write(&go, "").unwrap();
            assert_value(in_flight.await.unwrap(), "v1-5ecret");
            assert_value(waiting.await.unwrap(), "v1-5ecret");
            assert_eq!(count(&runs), 1, "the waiting asker ran nothing");

            fs::write(&value, "v2-5ecret\n").unwrap();
            assert_value(memory.follow(&src).await, "v2-5ecret");
            assert_eq!(count(&runs), 2, "drop_all: {drop_everything}");
        }
    }

    // An asker cancelled while its command runs (its future dropped) leaves
    // the slot unlocked and empty, even of the value that had passed its
    // time, and its command killed; the next asker runs the command.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_cancelled_asker_leaves_no_value_and_no_command_behind() {
        let dir = TempDir::new().unwrap();
        let path = |name: &str| dir.path().join(name);
        let (runs, go, finished, value) = (
            path("runs.log"),
            path("go"),
            path("finished.log"),
            path("value"),
        );
        let memory = Arc::new(Memory::new(no_finder()));
        let src = sh_source(&format!(
            "echo run >> '{}'; until [ -e '{}' ]; do sleep 0.02; done; echo done >> '{}'; cat '{}'",
            runs.display(),
            go.display(),
            finished.display(),
            value.display()
        ));
        fs::write(&value, "v1-5ecret\n").unwrap();
        fs::write(&go, "").unwrap();
        assert_value(memory.follow(&src).await, "v1-5ecret");
        fs::remove_file(&go).unwrap();
        tokio::time::pause();
        tokio::time::advance(VALUE_TTL + Duration::from_secs(1)).await;
        tokio::time::resume();

        let cancelled = ask(&memory, &src);
        until_runs(&runs, 2, &cancelled).await;
        cancelled.abort();
        assert!(cancelled.await.unwrap_err().is_cancelled());
        let slot = memory.slots.lock().unwrap()[&src].clone();
        assert!(
            slot.try_lock().expect("the slot is unlocked").is_none(),
            "the value that passed its time is not kept"
        );

        fs::write(&value, "v2-5ecret\n").unwrap();
        fs::write(&go, "").unwrap();
        assert_value(memory.follow(&src).await, "v2-5ecret");
        assert_eq!(count(&runs), 3);
        // The first run and the last: the cancelled one was killed before
        // the `go` file came.
        assert_eq!(count(&finished), 2, "the cancelled command did not finish");
    }

    #[test]
    fn a_source_prints_no_argument_and_no_reference() {
        let s = Source::PluginCommand {
            command: "gh".into(),
            args: vec!["--token".into(), "pasted-5ecret".into()],
            label: "GitHub CLI".into(),
            help: None,
        };
        assert_eq!(
            format!("{s:?}"),
            r#"PluginCommand { command: "gh", args: 2, label: "GitHub CLI", help: None }"#
        );
        assert!(!format!("{s:#?}").contains("5ecret"));
        assert_eq!(
            s.origin(),
            SecretOrigin::PluginCommand {
                command: "gh".into(),
                label: "GitHub CLI".into()
            }
        );

        let file = Source::File(Pointer::Command(vec![
            "/opt/homebrew/bin/gh".into(),
            "--token".into(),
            "pasted-5ecret".into(),
        ]));
        assert_eq!(
            format!("{file:?}"),
            r#"File(Command { program: "/opt/homebrew/bin/gh", args: 2 })"#
        );
        assert_eq!(
            file.origin(),
            SecretOrigin::Command {
                program: "/opt/homebrew/bin/gh".into(),
                args: 2
            }
        );
        let daemon = Source::DaemonVariable("SMITHAGENTS_SECRET_GITHUB__TOKEN".into());
        assert_eq!(
            format!("{daemon:?}"),
            r#"DaemonVariable("SMITHAGENTS_SECRET_GITHUB__TOKEN")"#
        );
        assert_eq!(
            daemon.origin(),
            SecretOrigin::DaemonVariable {
                name: "SMITHAGENTS_SECRET_GITHUB__TOKEN".into()
            }
        );

        // A reference is counted in characters; the wire's origin carries it.
        let provider = Source::File(Pointer::Provider {
            provider: "fake-vault".parse().unwrap(),
            reference: "team/jira-token".into(),
        });
        assert_eq!(
            format!("{provider:?}"),
            r#"File(Provider { provider: "fake-vault", reference: 15 })"#
        );
        assert_eq!(
            format!("{provider:#?}"),
            "File(\n    Provider {\n        provider: \"fake-vault\",\n        reference: 15,\n    },\n)"
        );
        assert_eq!(
            provider.origin(),
            SecretOrigin::Provider {
                provider: "fake-vault".into(),
                reference: "team/jira-token".into()
            }
        );
    }

    #[test]
    fn an_outcome_prints_no_value() {
        let out = Outcome::Value(Secret::new("pinned-5ecret"));
        assert_eq!(format!("{out:?}"), "Value(Secret(..))");
        assert!(!format!("{out:#?}").contains("5ecret"));
    }
}
