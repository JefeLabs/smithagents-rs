//! What an install, an upgrade, a reinstall or a restart of the daemon on a
//! runtime on another machine says: the question a person answers before
//! anything is changed there ([`confirm_texts`]), the steps the run shows
//! while it runs ([`StepsVm`]), and what each ending says the run left
//! ([`StepsVm::end`]).
//!
//! These are what a person says yes to and what they are told afterwards,
//! so each is true of what
//! [`run_install`](smithagents_client::remote::run_install) then does or
//! did:
//! - a question names what will be changed and where: Install's says where
//!   the daemon is put and that it starts there; Upgrade's, Reinstall's and
//!   Restart's that the daemon there stops and that agents working there are
//!   cut off; and every one what every start does (where the daemon listens,
//!   and that it keeps running after this app quits). No
//!   [`QuestionContext`] makes a question say less than the run can do:
//!   where its fields contradict each other, it says the stronger thing,
//!   and a run asked as if nothing ran there stops nothing when something
//!   does (the library's [`Asked`](smithagents_client::remote::Asked));
//! - every ending says what the run left, and no more than is known;
//! - Cancel is offered only while "Copy the daemon" runs, and
//!   [`CANCELLED_TEXT`] is said only of a copy the cancel ended.
//!
//! A sentence the app already has is called from where it lives
//! ([`remote_failure_text`], [`machine_text`], [`check_warnings`],
//! [`elapsed_text`], [`size_text`], [`UPGRADE_HINT`], [`EDIT_ON_OPEN_TEXT`],
//! [`CONNECTED_TEXT`]), never copied.
//!
//! Pure: no window, no thread and no reading of a clock (each instant is
//! passed in), of the environment or of a file but the folder of this
//! computer's bundles, which [`check_warnings`] reads through the context's
//! [`BundleRoots`]. Nothing here logs: a text can hold the runtime's name,
//! its destination, its folder as typed, a tool's version line and ssh's
//! last line, which the app's log never holds.

use std::time::Instant;

use smithagents_client::remote::{
    Asked, BundleRoots, DaemonLog, ForwardReason, InstallEvent, InstallKind, PathInUse,
    RemoteError, Step, StepNote, Unanswered,
};
use smithagents_core::daemon::{DaemonInfo, DaemonVersion};

use crate::check_vm::{
    check_warnings, cleaned, elapsed_text, machine_text, CHECK_LABEL, EDIT_ON_OPEN_TEXT, SSH_STEP,
    UPGRADE_HINT,
};
use crate::workspace_vm::{remote_failure_text, size_text, CONNECTED_TEXT};
use crate::workspaces::{DataPathChoice, SshRuntime};

pub const COPY_STEP: &str = "Copy the daemon";
pub const START_STEP: &str = "Start the daemon";
pub const CONNECT_STEP: &str = "Connect";
pub const UPGRADE_LABEL: &str = "Upgrade…";
pub const RESTART_LABEL: &str = "Restart daemon…";
pub const REINSTALL_LABEL: &str = "Reinstall daemon…";
pub const TRY_AGAIN_LABEL: &str = "Try again";
pub const CLOSE_LABEL: &str = "Close";
/// The Copy row's text when a cancel ended the copy (W1).
pub const CANCELLED_TEXT: &str = "Cancelled.";
/// Over the run items of an app process that does not hold the app home's
/// lock (S21).
pub const RUNS_ELSEWHERE_TEXT: &str = "SmithAgents is already open on this computer. Install, \
                                       upgrade, reinstall and restart in the window opened first.";
/// Over the run items of an app process that could not take the app home's
/// lock for another reason than another process holding it (a file system
/// without locks, a lock file that cannot be opened): it holds no lock
/// either.
pub const UNLOCKED_TEXT: &str = "This window could not lock SmithAgents' folder on this computer, \
                                 so it does not install, upgrade, reinstall or restart: another \
                                 window could be changing the same daemon.";
/// The Copy row's done text when this app's daemon was there already.
pub const ALREADY_INSTALLED_TEXT: &str = "Already installed";
/// The Connect row's text when the shell it followed went (S20).
pub const NOT_FOLLOWED_TEXT: &str = "Not followed: another Workspace was opened.";
/// The Connect row's text when the shell it followed went because another
/// runtime of the same Workspace was shown.
pub const NOT_FOLLOWED_RUNTIME_TEXT: &str =
    "Not followed: another runtime of this Workspace was shown.";

/// What follows "The daemon on <name> did not stop." (S11).
const STOP_BY_HAND_TEXT: &str =
    " To stop it by hand on that machine, see \"Switching and quitting\" in the Workspaces guide.";

/// How a step stands. A running step's time is from `since`, an instant of
/// GPUI's clock the caller passed in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StepState {
    Pending,
    Running {
        text: Option<String>,
        since: Instant,
    },
    Done(Option<String>),
    Failed(String),
}

/// One row of the steps.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StepRowVm {
    pub label: &'static str,
    pub state: StepState,
}

/// The steps of a run, as shown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StepsVm {
    pub title: String,
    /// The runtime's shown name, as the title says it: what Cancel's name
    /// says the copy goes to ([`cancel_copy_label`]).
    pub name: String,
    pub rows: Vec<StepRowVm>,
    /// The check's Warning lines ([`check_warnings`]), and that the daemon
    /// there did not answer.
    pub warnings: Vec<String>,
    /// Said once under the rows: the sign-in note after a first install.
    pub note: Option<String>,
    /// What the run left, once it has ended. None while it runs, after a
    /// run that ended well, and after a start that copied and stopped
    /// nothing.
    pub ending: Option<String>,
    pub try_again: bool,
    /// Offered while "Copy the daemon" runs, never else. The page draws it
    /// only once the copy has told how far it is
    /// ([`StepsVm::offers_cancel`]).
    pub cancel: bool,
    pub ended: bool,
    /// Whether a daemon was running there at the check (its lockfile): only
    /// then can a start have stopped one.
    ran_at_check: bool,
    /// Whether the run told that the daemon there did not answer: it then
    /// went on without stopping it, but for a restart and an activation.
    unanswered: bool,
    /// Whether "Copy the daemon" copied: the start is then the activation.
    copied: bool,
}

/// What the steps' texts need: the runtime's shown name and values, whether it is the open
/// Workspace's (S28), the bundles, the version.
#[derive(Debug, Clone)]
pub struct StepsContext {
    pub name: String,
    pub ssh: SshRuntime,
    pub open: bool,
    pub bundles: BundleRoots,
    pub expected: DaemonVersion,
}

/// How the reconnected runtime stands, for the "Connect" row; `Left` when the shell it
/// followed went (a switch, S20).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConnectState {
    Waiting(Option<String>),
    Connected(Option<PathInUse>),
    Stopped(String),
    Left,
    /// The shell it followed went because another runtime of the same
    /// Workspace was shown.
    LeftForRuntime,
}

/// What a question says beyond its kind.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct QuestionContext {
    /// The run before ended with DidNotAnswer (B3): the second question.
    pub unanswered: bool,
    /// The run before ended with RunsThere: a daemon runs there although
    /// the question before said none did. The question says so first;
    /// then Upgrade's and Reinstall's say their own text, that the daemon
    /// there stops, whatever `none_there` says, Restart's its own, and an
    /// Install's keeps Install's text (an Install never stops a daemon).
    pub runs_now: bool,
    /// The run will hold the open Workspace's link: that Workspace's shown name (W9).
    pub holds_open: Option<String>,
    /// The last check of this runtime, at its place as it is now (its
    /// destination, SSH port and folder), found no program file there and
    /// nothing running (S5): the root's record of it, which every other
    /// ending of a check of it takes away (a program file or a daemon
    /// running found there, a failure, no answer). Never set for a daemon
    /// that runs. With it, neither an Upgrade's question nor a Reinstall's
    /// says that a daemon stops ([`confirm_texts`]): an Upgrade's takes
    /// Install's text, and a Reinstall's its own sentence, that its daemon
    /// is put there "in place of any that is there". With `unanswered` or
    /// `runs_now` (a daemon runs), it changes nothing. The run such a
    /// question was answered with is asked with `Asked::nothing_runs`
    /// ([`asked`]), so that it stops at the check if a daemon runs there
    /// after all.
    pub none_there: bool,
}

/// `kind`'s steps (`InstallKind::steps`), then "Connect" when `connect`; all pending.
pub fn steps_vm(kind: InstallKind, name: &str, connect: bool) -> StepsVm {
    let mut rows: Vec<StepRowVm> = kind
        .steps()
        .iter()
        .map(|step| StepRowVm {
            label: step_label(*step),
            state: StepState::Pending,
        })
        .collect();
    if connect {
        rows.push(StepRowVm {
            label: CONNECT_STEP,
            state: StepState::Pending,
        });
    }
    StepsVm {
        title: steps_title(kind, name),
        name: name.to_owned(),
        rows,
        warnings: Vec::new(),
        note: None,
        ending: None,
        try_again: false,
        cancel: false,
        ended: false,
        ran_at_check: false,
        unanswered: false,
        copied: false,
    }
}

/// "Installing on build box", "Upgrading the daemon on build box", …
pub fn steps_title(kind: InstallKind, name: &str) -> String {
    match kind {
        InstallKind::Install => format!("Installing on {name}"),
        InstallKind::Upgrade => format!("Upgrading the daemon on {name}"),
        InstallKind::Reinstall => format!("Reinstalling the daemon on {name}"),
        InstallKind::Restart => format!("Restarting the daemon on {name}"),
    }
}

/// A step's row label.
fn step_label(step: Step) -> &'static str {
    match step {
        Step::Ssh => SSH_STEP,
        Step::Check => CHECK_LABEL,
        Step::Copy => COPY_STEP,
        Step::Start => START_STEP,
    }
}

impl StepsVm {
    /// One event; Check's done text is machine_text and its warnings join `warnings`; Progress is
    /// "31 of 48 MB"; a Failed step's text is `step_failure_text`; `cancel` follows Copy.
    ///
    /// `Unanswered` adds its one line to `warnings`, once. A step this
    /// run's rows do not have changes nothing.
    pub fn apply(&mut self, context: &StepsContext, event: &InstallEvent, now: Instant) {
        match event {
            InstallEvent::Running(step) => {
                self.set(
                    *step,
                    StepState::Running {
                        text: None,
                        since: now,
                    },
                );
                self.cancel = *step == Step::Copy && self.state_mut(Step::Copy).is_some();
            }
            InstallEvent::Progress { done, total } => {
                if let Some(StepState::Running { text, .. }) = self.state_mut(Step::Copy) {
                    *text = Some(copy_progress_text(*done, *total));
                }
            }
            InstallEvent::Done(step, note) => {
                let text = match note {
                    StepNote::None | StepNote::Started(_) => None,
                    StepNote::Machine(check) => {
                        self.ran_at_check = check.check.running.is_some();
                        self.warnings.extend(check_warnings(
                            &context.name,
                            &context.ssh,
                            context.open,
                            check,
                            &context.bundles,
                            &context.expected,
                        ));
                        Some(machine_text(check))
                    }
                    StepNote::Copied { bytes } => {
                        self.copied = true;
                        Some(size_text(*bytes))
                    }
                    StepNote::AlreadyInstalled => Some(ALREADY_INSTALLED_TEXT.to_owned()),
                };
                self.set(*step, StepState::Done(text));
                if *step == Step::Copy {
                    self.cancel = false;
                }
            }
            InstallEvent::Failed(step, error) => {
                self.set(*step, StepState::Failed(step_failure_text(context, error)));
                self.cancel = false;
            }
            InstallEvent::Unanswered => {
                self.unanswered = true;
                let line = format!(
                    "The daemon on {} is running and did not answer, so its version is not known.",
                    context.name
                );
                if !self.warnings.contains(&line) {
                    self.warnings.push(line);
                }
            }
        }
    }

    /// The run's end: `ended`; `try_again` for an Err but DidNotAnswer and RunsThere (after
    /// each, the root asks its question again: the second question, or the one that says a daemon
    /// runs there now); `ending` per "Names and texts", the start's by W2; with `cancelled` and an
    /// `Err((Step::Copy, _))` the Copy row reads CANCELLED_TEXT and the ending is the cancel's (W1).
    ///
    /// The failed step's row is set again from `result`, so the steps say it
    /// even if its event was not told. `cancelled` is the caller's word that
    /// a cancel ended the copy while it ran; a stop before the copy (nothing
    /// was sent, so no copy ran for a cancel to end) keeps its own texts all
    /// the same. At "Start the daemon", by whether a daemon was running
    /// there at the check:
    /// - `DidNotStop`: nothing was replaced, and that daemon still runs;
    /// - `CopyFailed` (the activation could not put the new daemon in
    ///   place): with a daemon that ran, it may have been stopped (an
    ///   activation that refuses a folder does so before its stop, and the
    ///   error does not tell which), and whether it runs now is not known;
    ///   with none, what runs there now is not known;
    /// - `DidNotStart` or `PortInUse`: after a copy, the new daemon is in
    ///   place and not running; of a restart, and of an upgrade that copied
    ///   nothing and restarted the older daemon that answered (a daemon ran,
    ///   and none went unanswered), the daemon was stopped and did not start
    ///   again; where none ran, or of a start that stopped nothing, none;
    /// - anything else, SSH's own failure and an answer that could not be
    ///   read among them: what runs there now is not known.
    pub fn end(
        &mut self,
        context: &StepsContext,
        kind: InstallKind,
        result: &Result<DaemonInfo, (Step, RemoteError)>,
        cancelled: bool,
    ) {
        self.ended = true;
        self.cancel = false;
        let Err((step, error)) = result else {
            self.try_again = false;
            self.ending = None;
            return;
        };
        let name = context.name.as_str();
        self.try_again = !matches!(error, RemoteError::DidNotAnswer | RemoteError::RunsThere);
        if cancelled && *step == Step::Copy && !stops_before_the_copy(error) {
            self.set(Step::Copy, StepState::Failed(CANCELLED_TEXT.to_owned()));
            self.ending = Some(cancelled_text(name));
            return;
        }
        self.set(*step, StepState::Failed(step_failure_text(context, error)));
        self.ending = match step {
            Step::Ssh | Step::Check => Some(nothing_changed_text(name)),
            Step::Copy if stops_before_the_copy(error) => Some(nothing_changed_text(name)),
            Step::Copy => Some(copy_left_text(name)),
            Step::Start => self.start_ending(name, kind, error),
        };
    }

    /// The run's work ended without saying how (it went with the runner,
    /// or it panicked): `ended`, with `try_again`. The first step that is
    /// not done reads failed, "The steps on <name> ended without an
    /// answer.", and `ending` is what [`StepsVm::end`] says of a failure
    /// there about which nothing more is known: at "Connect over SSH" or
    /// "Check the machine" nothing was changed; at "Copy the daemon" nothing
    /// was stopped or replaced, and a part of the copy may be left; at
    /// "Start the daemon" what runs there now is not known. With every row
    /// done, "Start the daemon" reads so: its answer never came.
    pub fn ended_without_answer(&mut self, context: &StepsContext, kind: InstallKind) {
        let step = kind
            .steps()
            .iter()
            .copied()
            .find(|step| !matches!(self.state_mut(*step), Some(StepState::Done(_)) | None))
            .unwrap_or(Step::Start);
        let unknown = RemoteError::BadAnswer(String::new());
        self.end(context, kind, &Err((step, unknown)), false);
        self.set(
            step,
            StepState::Failed(format!(
                "The steps on {} ended without an answer.",
                context.name
            )),
        );
    }

    /// What a failed "Start the daemon" left (W2, as the coordinator
    /// narrowed it); see [`StepsVm::end`].
    fn start_ending(&self, name: &str, kind: InstallKind, error: &RemoteError) -> Option<String> {
        let not_known = || {
            format!(
                "What runs on {name} now is not known. Check the machine, on this runtime's row, \
                 says what is there."
            )
        };
        // The start stopped the daemon that ran there: a restart does, and
        // so does an upgrade that copied nothing beside an older daemon
        // that answered (a plain start stops nothing).
        let stopped_one = self.ran_at_check
            && match kind {
                InstallKind::Restart => true,
                InstallKind::Upgrade => !self.copied && !self.unanswered,
                InstallKind::Install | InstallKind::Reinstall => false,
            };
        match error {
            RemoteError::DidNotStop => Some(format!(
                "Nothing was replaced on {name}: the daemon there did not stop, and still runs."
            )),
            RemoteError::CopyFailed { .. } if self.ran_at_check => Some(format!(
                "The new daemon could not be put in place on {name}. The daemon that ran there may \
                 have been stopped, and whether it runs now is not known. Check the machine, on \
                 this runtime's row, says what is there."
            )),
            RemoteError::CopyFailed { .. } => Some(not_known()),
            RemoteError::DidNotStart { .. } | RemoteError::PortInUse { .. } if self.copied => Some(
                format!("The new daemon is in place on {name}, and is not running."),
            ),
            RemoteError::DidNotStart { .. } | RemoteError::PortInUse { .. } if stopped_one => Some(
                format!("The daemon on {name} was stopped and did not start again."),
            ),
            RemoteError::DidNotStart { .. } | RemoteError::PortInUse { .. } => None,
            _ => Some(not_known()),
        }
    }

    /// The "Connect" row (no-op without one): waiting is running, its time
    /// from the first wait; connected is done with [`connect_step_text`];
    /// stopped is failed with its text; left is done with
    /// [`NOT_FOLLOWED_TEXT`]. Each state takes the place of the one before.
    pub fn connect(&mut self, state: ConnectState, now: Instant) {
        let Some(row) = self.rows.iter_mut().find(|row| row.label == CONNECT_STEP) else {
            return;
        };
        row.state = match state {
            ConnectState::Waiting(text) => {
                let since = match row.state {
                    StepState::Running { since, .. } => since,
                    _ => now,
                };
                StepState::Running { text, since }
            }
            ConnectState::Connected(path) => {
                StepState::Done(Some(connect_step_text(path.as_ref())))
            }
            ConnectState::Stopped(text) => StepState::Failed(text),
            ConnectState::Left => StepState::Done(Some(NOT_FOLLOWED_TEXT.to_owned())),
            ConnectState::LeftForRuntime => {
                StepState::Done(Some(NOT_FOLLOWED_RUNTIME_TEXT.to_owned()))
            }
        };
    }

    /// Whether Cancel is drawn: `cancel`, and "Copy the daemon" runs and
    /// has told how far it is. A copy with nothing to copy is told as
    /// running and then as done, in two sends from the runner's thread: a
    /// frame drawn between them shows no Cancel, since such a copy tells no
    /// progress.
    pub fn offers_cancel(&self) -> bool {
        self.cancel
            && self.rows.iter().any(|row| {
                row.label == COPY_STEP
                    && matches!(row.state, StepState::Running { text: Some(_), .. })
            })
    }

    /// Once, after an install whose check found Claude Code.
    pub fn finished_install(&mut self, destination: &str, claude_found: bool) {
        if claude_found && self.note.is_none() {
            self.note = Some(install_sign_in_note(destination));
        }
    }

    /// Row `n`'s text at `now`: its state's text, and while it runs " · <time passed>".
    ///
    /// The time passed alone while it runs with no text; 0 s when `now` is
    /// before it began; empty for a pending row, a row done with no text and
    /// a row there is not.
    pub fn row_text(&self, n: usize, now: Instant) -> String {
        match self.rows.get(n).map(|row| &row.state) {
            None | Some(StepState::Pending) | Some(StepState::Done(None)) => String::new(),
            Some(StepState::Running { text, since }) => {
                let passed = elapsed_text(now.saturating_duration_since(*since));
                match text {
                    Some(text) => format!("{text} · {passed}"),
                    None => passed,
                }
            }
            Some(StepState::Done(Some(text))) | Some(StepState::Failed(text)) => text.clone(),
        }
    }

    /// "<label>: pending|running|done|failed[, <row_text>]".
    ///
    /// Empty for a row there is not.
    pub fn row_label(&self, n: usize, now: Instant) -> String {
        let Some(row) = self.rows.get(n) else {
            return String::new();
        };
        let state = match row.state {
            StepState::Pending => "pending",
            StepState::Running { .. } => "running",
            StepState::Done(_) => "done",
            StepState::Failed(_) => "failed",
        };
        match self.row_text(n, now) {
            text if text.is_empty() => format!("{}: {state}", row.label),
            text => format!("{}: {state}, {text}", row.label),
        }
    }

    fn state_mut(&mut self, step: Step) -> Option<&mut StepState> {
        let label = step_label(step);
        self.rows
            .iter_mut()
            .find(|row| row.label == label)
            .map(|row| &mut row.state)
    }

    fn set(&mut self, step: Step, state: StepState) {
        if let Some(row) = self.state_mut(step) {
            *row = state;
        }
    }
}

/// A stop the check found before a byte was copied: the copy never ran.
fn stops_before_the_copy(error: &RemoteError) -> bool {
    matches!(
        error,
        RemoteError::NoTar
            | RemoteError::NotWritable
            | RemoteError::ForeignBin
            | RemoteError::StrayInBin { .. }
            | RemoteError::NoBundle { .. }
            | RemoteError::BadBundle { .. }
            | RemoteError::NoRoom { .. }
            | RemoteError::CannotTellMounts
    )
}

fn nothing_changed_text(name: &str) -> String {
    format!("Nothing was changed on {name}.")
}

fn copy_left_text(name: &str) -> String {
    format!(
        "Nothing was stopped or replaced on {name}. A part of the copy may be left in the daemon's \
         folder there; the next copy tries to remove it first."
    )
}

/// What a cancelled copy left. A cancel that lands as the copy completes
/// can leave the whole copy there, checked, and not a part of it: nothing
/// puts it in place, and the next copy tries to remove it first.
fn cancelled_text(name: &str) -> String {
    format!(
        "The copy was cancelled. Nothing was stopped or replaced on {name}. The copy, or a part \
         of it, may be left in the daemon's folder there; the next copy tries to remove it first."
    )
}

/// remote_failure_text, then for DidNotStop the S11 sentence, for Older UPGRADE_HINT, and for a
/// "with Edit…" sentence on the open runtime EDIT_ON_OPEN_TEXT.
///
/// The sentences that send the owner to the runtime's SSH fields are
/// `ForeignBin`'s, `NotWritable`'s, `PortInUse`'s, `CannotTellMounts`'s
/// (as the check's lines do) and that of a start that could not listen
/// (`DidNotStart` saying "could not listen"), whose clause follows its
/// sentence, before the daemon's line; never `StrayInBin`'s, whose advice is
/// to remove the entries there. ssh's last line and the copy's are read
/// once more ([`cleaned`], as the check's lines are), so a row holds no
/// hidden character and no line break of them, whatever built the error.
pub fn step_failure_text(context: &StepsContext, error: &RemoteError) -> String {
    let name = context.name.as_str();
    let destination = context.ssh.destination.as_str();
    let error = cleaned(error);
    let said = remote_failure_text(name, destination, &error);
    let edit = if context.open { EDIT_ON_OPEN_TEXT } else { "" };
    match &error {
        RemoteError::DidNotStop => format!("{said}{STOP_BY_HAND_TEXT}"),
        RemoteError::Older { .. } => format!("{said}{UPGRADE_HINT}"),
        RemoteError::ForeignBin
        | RemoteError::NotWritable
        | RemoteError::PortInUse { .. }
        | RemoteError::CannotTellMounts => format!("{said}{edit}"),
        RemoteError::DidNotStart { .. } if context.open => {
            // The sentence of a start that failed otherwise, its daemon's
            // line left out: any other first line is "could not listen".
            let plain = remote_failure_text(
                name,
                destination,
                &RemoteError::DidNotStart {
                    exit: None,
                    log: Vec::new(),
                },
            );
            match said.split_once('\n') {
                Some((sentence, line)) if sentence != plain => {
                    format!("{sentence}{EDIT_ON_OPEN_TEXT}\n{line}")
                }
                _ => said,
            }
        }
        _ => said,
    }
}

/// "Connect"'s done text for the path the reconnected link took: `None`
/// (not said) [`CONNECTED_TEXT`]; "HTTPS, port 7443"; "SSH port-forward:
/// port 7443 cannot be reached from this computer" when the HTTPS port
/// could not be reached; "SSH port-forward" for any other reason, which the
/// runtime's popover says. No host is said.
pub fn connect_step_text(path: Option<&PathInUse>) -> String {
    match path {
        None => CONNECTED_TEXT.to_owned(),
        Some(PathInUse::Https { port, .. }) => format!("HTTPS, port {port}"),
        Some(PathInUse::PortForward(ForwardReason::Unreachable { port, .. })) => {
            format!("SSH port-forward: port {port} cannot be reached from this computer")
        }
        Some(PathInUse::PortForward(_)) => "SSH port-forward".to_owned(),
    }
}

/// "31 of 48 MB": the total as [`size_text`] says it, and the part copied
/// in the same unit, rounded down, so it never reads above the total.
pub fn copy_progress_text(done: u64, total: u64) -> String {
    let total_text = size_text(total);
    let unit = if total_text.ends_with(" GB") {
        1_000_000_000
    } else {
        1_000_000
    };
    format!("{} of {total_text}", done.min(total) / unit)
}

/// title, text, confirm button: "Names and texts", with S5, S8, B3 and W9 by `context`.
///
/// The text, in this order:
/// - with `runs_now`, that a daemon is running there now (the sentence of
///   `RunsThere`), then with `unanswered` that it did not answer (B3);
/// - the kind's own: Install's says where the daemon is put and that it
///   starts there; Upgrade's and Reinstall's that the daemon there stops
///   and the agents working there are cut off, or where the last check of
///   that place found no daemon (S5), unless a daemon is said to run
///   (`unanswered`, `runs_now`), the text that says nothing stops:
///   Install's for an Upgrade, and for a Reinstall, which always copies,
///   that its daemon is put there in place of any that is there. Restart's
///   is its own;
/// - what every start does, whatever the kind (every start, activation and
///   restart passes the same options): with HTTPS, where the daemon
///   listens and that it keeps running after this app quits; with the SSH
///   port-forward only, that it keeps running;
/// - for a run that holds the open Workspace's link, what happens to this
///   window (W9).
///
/// `<folder>` and `<destination>` are the runtime's as typed.
pub fn confirm_texts(
    kind: InstallKind,
    name: &str,
    ssh: &SshRuntime,
    context: &QuestionContext,
) -> (String, String, &'static str) {
    let (title, button) = match kind {
        InstallKind::Install => (format!("Install the daemon on {name}?"), "Install"),
        InstallKind::Upgrade => (format!("Upgrade the daemon on {name}?"), "Upgrade"),
        InstallKind::Reinstall => (format!("Reinstall the daemon on {name}?"), "Reinstall"),
        InstallKind::Restart => (format!("Restart the daemon on {name}?"), "Restart"),
    };
    let destination = ssh.destination.as_str();
    let says_nothing_runs = says_nothing_runs(kind, context);
    let what = match kind {
        InstallKind::Install => install_text(ssh),
        InstallKind::Upgrade if says_nothing_runs => install_text(ssh),
        InstallKind::Reinstall if says_nothing_runs => format!(
            "SmithAgents puts its daemon in {} on {destination}, in place of any that is there, and \
             starts it there.",
            ssh.home.as_str()
        ),
        InstallKind::Upgrade | InstallKind::Reinstall => format!(
            "The daemon there stops while it is replaced. Agents working on {name} are cut off \
             mid-turn and show as dead until they get their next message."
        ),
        InstallKind::Restart => format!(
            "The daemon there stops and starts again. Agents working on {name} are cut off \
             mid-turn and show as dead until they get their next message."
        ),
    };
    let mut text = String::new();
    if context.runs_now {
        text.push_str(&remote_failure_text(
            name,
            destination,
            &RemoteError::RunsThere,
        ));
        text.push(' ');
    }
    if context.unanswered {
        text.push_str(&remote_failure_text(
            name,
            destination,
            &RemoteError::DidNotAnswer,
        ));
        text.push(' ');
    }
    text.push_str(&what);
    text.push_str(&keeps_running_text(ssh));
    if let Some(workspace) = &context.holds_open {
        text.push_str(&format!(
            " This window's chat tabs of {workspace} close, and this app connects to the daemon \
             there again when the steps end."
        ));
    }
    (title, text, button)
}

/// Whether `kind`'s question, in `context`, takes the text that says
/// nothing runs there in place of its own, which says the daemon there
/// stops (S5): an Upgrade's or a Reinstall's, where the last check of that
/// place found no daemon and nothing since said that one runs. Never an
/// Install's, which never stops a daemon, nor a Restart's. [`confirm_texts`]
/// and [`asked`] both read it, so what a run is asked with is what its
/// question said.
fn says_nothing_runs(kind: InstallKind, context: &QuestionContext) -> bool {
    matches!(kind, InstallKind::Upgrade | InstallKind::Reinstall)
        && context.none_there
        && !context.unanswered
        && !context.runs_now
}

/// What the run the question of `kind` in `context` confirmed is asked
/// with (`run_install`'s `asked`): `nothing_runs` exactly where the
/// question said nothing runs there (an Upgrade's or a Reinstall's that
/// does not say the daemon stops, [`confirm_texts`]), so that the run stops
/// at the check with `RunsThere` if a daemon runs there after all; `Proceed`
/// exactly where the question said the daemon did not answer
/// (`context.unanswered`), else `Refuse`. The page takes this value as it
/// builds the question and carries it to the run, which is asked with no
/// other.
pub fn asked(kind: InstallKind, context: &QuestionContext) -> Asked {
    Asked {
        unanswered: if context.unanswered {
            Unanswered::Proceed
        } else {
            Unanswered::Refuse
        },
        nothing_runs: says_nothing_runs(kind, context),
    }
}

/// Install's own text: where the daemon is put, and that it starts there.
fn install_text(ssh: &SshRuntime) -> String {
    format!(
        "SmithAgents puts its daemon in {} on {}, unless this app's is there already, and starts \
         it there.",
        ssh.home.as_str(),
        ssh.destination.as_str()
    )
}

/// What every start does (S8, given to every question): with HTTPS, where
/// the daemon listens (every address for 0.0.0.0 and ::, else the address)
/// and that it keeps running after this app quits; with the SSH
/// port-forward only, that it keeps running.
fn keeps_running_text(ssh: &SshRuntime) -> String {
    let port = ssh.https_port;
    match ssh.data_path {
        DataPathChoice::Auto if ssh.https_listen.is_unspecified() => format!(
            " The daemon listens on port {port} on every address there and keeps running after \
             this app quits."
        ),
        DataPathChoice::Auto => format!(
            " The daemon listens on port {port} at {} there and keeps running after this app \
             quits.",
            ssh.https_listen
        ),
        DataPathChoice::PortForward => " The daemon keeps running after this app quits.".to_owned(),
    }
}

/// The open runtime's banner headline while a run holds its link.
pub fn held_text(title: &str) -> String {
    format!("{title}: this app connects to the daemon there again when the steps end.")
}

/// After a first install, once, when Claude Code was found there.
pub fn install_sign_in_note(destination: &str) -> String {
    format!(
        "The agent programs there need a sign-in: Sign-ins, on the Workspace card, says how and \
         checks it. To sign in: ssh {destination}, then run claude."
    )
}

/// "Try again: Installing on build box".
pub fn try_again_label(title: &str) -> String {
    format!("{TRY_AGAIN_LABEL}: {title}")
}

/// "Cancel the copy to build box".
pub fn cancel_copy_label(name: &str) -> String {
    format!("Cancel the copy to {name}")
}

/// "Close: Installing on build box".
pub fn close_label(title: &str) -> String {
    format!("{CLOSE_LABEL}: {title}")
}

// ---- The daemon's log -----------------------------------------------------------

/// The last item of the menu of a runtime on another machine, and the
/// button a failed "Start the daemon" offers.
pub const LOG_LABEL: &str = "Show daemon log";
/// What the log's view promises, and what it cannot: said under its
/// caption, whatever the lines hold.
pub const LOG_NOTE_TEXT: &str = "The daemon writes a secret's value it knows as [secret], except \
                                 as the plugins guide's \"What masking cannot do\" says, and its \
                                 log can name a secret's variable or command. This view also \
                                 hides runs of 64 or more hex digits, and SmithAgents keeps none \
                                 of these lines.";

/// "Daemon log of build box".
pub fn daemon_log_title(name: &str) -> String {
    format!("Daemon log of {name}")
}

/// "The last 200 lines of run/daemon.log, which holds 34 MB in all."; "The log is empty."
///
/// The number is of the lines `log` holds, which are the ones shown ("The
/// last line" for one); the size is the whole file's, as [`size_text`] says
/// it. The size is left out when it was not read, and when the file holds
/// less than 1 MB: [`size_text`] says at least "1 MB", which a smaller file
/// does not hold. A log with no line to show is said empty.
pub fn daemon_log_caption(log: &DaemonLog) -> String {
    let lines = match log.lines.len() {
        0 => return "The log is empty.".to_owned(),
        1 => "The last line".to_owned(),
        count => format!("The last {count} lines"),
    };
    match log.bytes {
        Some(bytes) if bytes >= SMALLEST_SIZE_SAID => format!(
            "{lines} of run/daemon.log, which holds {} in all.",
            size_text(bytes)
        ),
        _ => format!("{lines} of run/daemon.log."),
    }
}

/// The smallest size of a log the caption says: 1 MB, the least
/// [`size_text`] reads.
const SMALLEST_SIZE_SAID: u64 = 1_000_000;

/// While the log is read: [`LOG_LABEL`], then ` · ` and the time passed
/// (0 s when `now` is before `since`), as a check's running line reads.
pub fn log_reading_text(since: Instant, now: Instant) -> String {
    format!(
        "{LOG_LABEL} · {}",
        elapsed_text(now.saturating_duration_since(since))
    )
}

/// What a read of the log that ended without an answer says (its work
/// stopped before it could tell, or the runner went first), as a check
/// that ended so does.
pub fn log_no_answer_text(name: &str) -> String {
    format!(
        "The read of the daemon log of {name} ended without an answer. Nothing was changed there."
    )
}

/// "Show daemon log of build box": the name of the button a failed "Start
/// the daemon" offers.
pub fn show_log_label(name: &str) -> String {
    format!("{LOG_LABEL} of {name}")
}
