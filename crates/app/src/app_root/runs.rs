//! The page's operations over SSH, which the root runs on its runner
//! ([`RemoteRunner`](crate::remote_runner::RemoteRunner)), one at a time:
//! "Check the machine" ([`AppRoot::run_check`]), and an upgrade, a reinstall
//! or a restart of a runtime's daemon ([`AppRoot::run_steps`]). A module of
//! the root's own, which sees its fields, so that the root's file changes
//! in a few places.
//!
//! A work never waits on GPUI: it tells what happens through an unbounded
//! channel, which a task on GPUI's foreground drains, as the link's actions
//! are. The answer the runner gives back is not awaited: dropping it lets
//! the work run on to its end, or to the runner's drop as the root shuts
//! down, which closes the channel too. Every ending of a check (its
//! answer, a failure, no answer at all) shows what it says where the check
//! is shown (the New form's list, or the panel), then tells the page that
//! nothing runs.
//!
//! What the check says is computed once, as it ends, here: it reads this
//! computer's bundle folder. The page shows what it is handed.
//!
//! Reading the end of a daemon's log ([`AppRoot::show_daemon_log`]) is an
//! operation too, one at a time with the others. It changes nothing on the
//! machine, so it asks no question. What it reads is shown in the page's
//! panel and held there alone: never logged, never saved, and dropped with
//! the panel.
//!
//! # Steps that change a machine
//!
//! Nothing here stops, copies or starts anything that a person did not
//! confirm:
//! - a run begins only from the question's own button
//!   ([`PageEvent::Steps`](crate::views::workspaces::PageEvent::Steps)),
//!   for the question the root asked last, of the runtime as it is listed
//!   then: if the runtime, its shown name, or what the run would hold of
//!   this window is no longer what the question said, the question is
//!   asked again and nothing runs;
//! - the run is asked with what the question's text said
//!   ([`asked`](crate::install_vm::asked), taken as the question was
//!   built), so a question that said nothing runs there stops nothing;
//! - `Try again`, and the two endings that need a word more (the daemon
//!   there did not answer; a daemon runs there after a question that said
//!   none did), each ask a question again, which says what every earlier
//!   ending of that chain said; none runs by itself, and each ending asks
//!   at most one.
//!
//! An install is asked the same way, after the page's New form created a
//! Workspace whose runtime is another machine ([`AppRoot::ask_install`]):
//! the Workspace is saved and open first, as built; Install's question
//! follows, and its own button is the only way to the run, which then
//! holds the new Workspace's link as any run holds the open one's. Until
//! that confirm nothing holds the link. Cancel leaves the Workspace open.
//! After such a first install that ended well, and after no other kind of
//! run, the steps say how to sign in to Claude Code there, when the run's
//! check found it.
//!
//! For the whole run, from before its first call to the machine until its
//! work has ended (told by the channel: its answer, or its closing when the
//! work went without one), the open Workspace's link is held off when its
//! runtime may reach the same daemon
//! ([`SshRuntime::may_be_the_same_daemon`]), no Workspace whose runtime may
//! reach it opens, and after it the Workspace whose link was held is opened
//! again, when it is still the open one ([`AppRoot::reconnect`]).
//!
//! # How a run ends
//!
//! - **Its steps end** (an answer, a failure, no answer at all): the page
//!   is free, the hold ends, and the Workspace whose link was held is
//!   opened again. The steps of such a run have a last row, "Connect",
//!   which follows the shell opened again without holding the page: done
//!   once it is connected, failed once its link has stopped for good,
//!   running until then; "Not followed" when another Workspace was opened
//!   meanwhile, so that no shell was opened again, or when another
//!   Workspace is opened in the followed shell's place
//!   ([`AppRoot::shell_goes`], which whatever replaces or drops the shell
//!   calls, saying why). The same Workspace opened again is followed on.
//! - **Cancel**, while "Copy the daemon" runs and at no other time: the
//!   run's remote is a [`CancelCopy`], whose copy the root ends
//!   ([`AppRoot::cancel_copy`]). The run then ends as a failed copy does,
//!   and asks the machine nothing more. A cancel that comes before the
//!   copy began or after it ended changes nothing, and is not said.
//! - **The page closed** (its way back, Escape) or **another Workspace
//!   opened**: the run goes on, since the runner and the run are the
//!   root's; the page shown again shows the steps.
//! - **The root shut down** (its window closes, or the app quits): the
//!   runner is dropped next and its thread joined, so an `ssh` under way is
//!   killed with its process group. The run ends there
//!   ([`AppRoot::runs_end_with_the_window`]): nothing is opened again,
//!   nothing is asked, and no hold is left. What the machine then holds is
//!   what the next connect reads: during the check, nothing changed;
//!   during the copy, a part of the copy the next copy tries to remove
//!   first; during an activation or a restart, the old daemon running, or
//!   stopped with its folder as it was, or the new one in place and
//!   stopped, which the link's next connect starts.
//! - **The app killed**: no drop runs, so its `ssh` calls live on in their
//!   own process groups and usually finish their scripts on the other
//!   machine; the next start's link reads what it finds when it connects.
//!
//! The root logs a Workspace's and a runtime's id and fixed words only:
//! never a name, a destination, a folder, a line of the check or a
//! failure's sentence (a failure by [`logged_remote_error`]); of a run, its
//! kind, the step that failed and that fixed text.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use gpui_kit::{Context, Entity, Subscription, Task, Window};
use smithagents_client::remote::{
    run_install, Asked, DaemonFound, DaemonLog, InstallEvent, InstallKind, MachineCheck,
    RemoteError, Step, StepNote, Tool, Unanswered,
};
use smithagents_core::daemon::{DaemonInfo, DaemonVersion};
use tokio::sync::mpsc;

use super::{say_lasting, AppRoot, NOT_LISTED_TEXT, RUNTIME_NOT_LISTED_TEXT};
use crate::app_lock::LockState;
use crate::check_vm::{
    check_sections, check_title, no_answer_sections, CheckState, CheckTarget, ONE_OPERATION_TEXT,
};
use crate::install_vm::{
    daemon_log_title, held_text, log_no_answer_text, steps_vm, ConnectState, QuestionContext,
    StepsContext, StepsVm, RUNS_ELSEWHERE_TEXT, UNLOCKED_TEXT,
};
use crate::link::{logged_remote_error, LinkFailure};
use crate::model::Connection;
use crate::remote_runner::{CancelCopy, CopyCanceller};
use crate::shell_state::ShellState;
use crate::views::workspaces::Busy;
use crate::views::workspaces::WorkspacesPage;
use crate::workspace_vm::{remote_failure_text, runtime_shown_name};
use crate::workspaces::{Place, Runtime, RuntimeId, SshRuntime, Workspace, WorkspaceId};

/// How often the time a check or a step has run is drawn again.
const TICK: Duration = Duration::from_secs(1);

/// Why steps are refused for a runtime on this computer, or one this
/// version cannot use: the page never offers them there.
const NOT_ANOTHER_MACHINE_TEXT: &str = "That runtime is not on another machine.";
/// Why steps are refused once the root has shut down (its runner gone).
const SHUT_DOWN_TEXT: &str = "This window is closing, so nothing was run.";

/// What the root keeps of the page's operations.
#[derive(Default)]
pub(super) struct Runs {
    /// The check under way. One operation runs at a time: never beside
    /// `steps`.
    current: Option<Current>,
    /// The steps under way.
    steps: Option<Stepping>,
    /// The listed runtimes whose last check found no daemon there (no
    /// program file and nothing running), each with the place it checked.
    /// A record goes as any run of its runtime starts (a check, or steps),
    /// and is written only as a check ends having found none.
    found_none: HashMap<RuntimeId, SshRuntime>,
    /// The question the root asked last, until its confirm is heard or
    /// another is asked: the only one a confirm is taken for.
    question: Option<Questioned>,
    /// What the steps the page shows are of, which `Try again` asks about.
    shown: Option<(WorkspaceId, RuntimeId, InstallKind)>,
    /// The open Workspace whose link the run under way holds off, until
    /// [`AppRoot::reconnect`] takes it.
    held: Option<Held>,
    /// The steps that have ended and whose "Connect" row still follows the
    /// shell their run had opened again, until that shell is connected, its
    /// link stops for good, it goes, or the steps leave the page's panel.
    following: Option<Following>,
    /// What the app's start said of the app home's lock
    /// ([`AppRoot::lock_is`]); `None` until it has: a root that was never
    /// told holds no lock as far as it knows, and runs no steps.
    lock: Option<LockState>,
    /// The read of a daemon's log under way. One operation runs at a time:
    /// never beside `current` or `steps`.
    reading: Option<Reading>,
}

impl Runs {
    /// Whether an operation runs: a check, steps, or a log's read.
    fn running(&self) -> bool {
        self.current.is_some() || self.steps.is_some() || self.reading.is_some()
    }

    /// What a check or a run starting on `ssh` no longer lets stand: the
    /// record of `runtime`, and the record of every runtime whose place may
    /// be the same daemon's (`SshRuntime::may_be_the_same_daemon`), whichever
    /// Workspace it is of.
    fn forget_found_none(&mut self, runtime: Option<&RuntimeId>, ssh: &SshRuntime) {
        if let Some(runtime) = runtime {
            self.found_none.remove(runtime);
        }
        self.found_none
            .retain(|_, checked| !checked.may_be_the_same_daemon(ssh));
    }
}

/// The read of a daemon's log under way. It holds nothing the machine
/// said: the lines go from the work to the page's panel, and nowhere else.
struct Reading {
    workspace: WorkspaceId,
    runtime: RuntimeId,
    /// The runtime's shown name and its destination as listed when the
    /// read began, which its title and a failure's sentence say.
    name: String,
    destination: String,
    /// Hears how the work ended; dropped as the read ends.
    _news: Task<()>,
    /// Draws the page again each second, for the time passed.
    _ticks: Task<()>,
}

/// A question the root had the page ask.
struct Questioned {
    workspace: WorkspaceId,
    runtime: RuntimeId,
    kind: InstallKind,
    /// The runtime's shown name and values as the question said them.
    name: String,
    ssh: SshRuntime,
    /// What the question said beyond its kind.
    context: QuestionContext,
}

/// The steps under way.
struct Stepping {
    workspace: WorkspaceId,
    runtime: RuntimeId,
    kind: InstallKind,
    /// The runtime's shown name and values as listed when the run began,
    /// which its sentences say and its hold compares.
    context: StepsContext,
    /// The steps as told so far.
    vm: StepsVm,
    /// What this run's question said: a question asked as it ends keeps it.
    said: QuestionContext,
    /// Ends this run's copy while it runs, and nothing else of it.
    canceller: CopyCanceller,
    /// Whether the steps have a "Connect" row: the run holds the open
    /// Workspace's link, which is opened again as it ends.
    connect: bool,
    /// Whether the run's check found Claude Code there: after a first
    /// install that ended well, the steps then say how to sign in.
    claude_found: bool,
    /// Drains what the work tells; dropped as the run ends.
    _news: Task<()>,
    /// Draws the page again each second, for the time passed.
    _ticks: Task<()>,
}

/// Steps that have ended, whose "Connect" row follows a shell.
struct Following {
    /// The steps as they ended, their "Connect" row as last told.
    vm: StepsVm,
    /// Hears the followed shell's state change.
    _watch: Subscription,
    /// Draws the page again each second, for the time the row has run.
    _ticks: Task<()>,
}

/// Why the open shell goes ([`AppRoot::shell_goes`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ShellGoes {
    /// Another Workspace is opened in its place.
    AnotherWorkspace,
    /// The same Workspace is opened again.
    OpenedAgain,
    /// Another runtime of the same Workspace is shown in its place.
    AnotherRuntime,
}

/// A link held off for a run.
struct Held {
    /// The Workspace that was open, whose shell's link is held off.
    open: WorkspaceId,
    /// The run it is held for.
    workspace: WorkspaceId,
    runtime: RuntimeId,
    /// The runtime the shell showed as the hold began: a runtime shown
    /// meanwhile is never opened over.
    shown: RuntimeId,
}

/// What a run's work tells GPUI's foreground.
enum StepsNews {
    Told(InstallEvent),
    /// How it ended; the last thing told.
    Done(Box<Result<DaemonInfo, (Step, RemoteError)>>),
}

/// The check under way.
struct Current {
    target: CheckTarget,
    of: Checked,
    /// When it began, on GPUI's clock.
    since: Instant,
    /// Drains what the work tells; dropped as the check ends.
    _news: Task<()>,
    /// Draws the page again each second, for the time passed.
    _ticks: Task<()>,
}

/// What a check is of.
struct Checked {
    /// The runtime's shown name, which the sentences say.
    name: String,
    /// The place checked, as it was when the check began.
    ssh: SshRuntime,
    /// A listed runtime's Workspace and id; `None` for the New form's.
    listed: Option<(WorkspaceId, RuntimeId)>,
}

/// What a check's work tells GPUI's foreground.
enum CheckNews {
    /// SSH got through: the machine's first call answered.
    Connected,
    /// What the check read, or why it could not.
    Done(Box<Result<MachineCheck, RemoteError>>),
}

impl AppRoot {
    /// Runs "Check the machine" for `target` on the runner and shows it (in
    /// the New form, or in the page's panel for a listed runtime), updating
    /// it as SSH gets through and each second of GPUI's clock. Refused,
    /// nothing asked: another operation runs ([`ONE_OPERATION_TEXT`]); the
    /// runtime is not a listed runtime on another machine. Allowed in an app
    /// process without the app home's lock. It records, per listed runtime,
    /// whether this check found no daemon there, and at which place
    /// ([`AppRoot::found_no_daemon`], which the questions before a run
    /// read); the record it had goes as the check begins.
    ///
    /// It asks the machine (`Remote::check_machine`) and nothing else:
    /// nothing is saved, made, copied, started or stopped. A Workspace or a
    /// runtime no longer listed is refused with the sentence an edit says;
    /// a runtime this version cannot use, or one on this computer, which the
    /// page never offers, is refused without a word, as is any check once
    /// the root has shut down (its runner gone).
    pub fn run_check(
        &mut self,
        target: CheckTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        if self.runs.running() {
            tracing::info!("not checking a machine: another operation runs");
            return Err(ONE_OPERATION_TEXT.to_owned());
        }
        let Some(of) = self.check_of(&target)? else {
            tracing::debug!("not checking a machine: not a runtime on another machine");
            return Ok(());
        };
        let Some(runner) = self.runner.as_ref() else {
            tracing::debug!("not checking a machine: the root has shut down");
            return Ok(());
        };
        said(of.listed.as_ref(), "checking the machine of a runtime");
        // What the last check found, of this runtime or of another at the
        // same place, is no longer known to hold.
        self.runs
            .forget_found_none(of.listed.as_ref().map(|(_, runtime)| runtime), &of.ssh);
        if of.listed.is_some() {
            // A row's check takes the panel: steps whose "Connect" row was
            // still followed leave it.
            self.runs.following = None;
        }
        let since = cx.background_executor().now();
        let remote = (self.remote.remotes)(&of.ssh);
        let (tell, mut news) = mpsc::unbounded_channel();
        let work = async move {
            let connected = {
                let tell = tell.clone();
                move || {
                    let _ = tell.send(CheckNews::Connected);
                }
            };
            let result = remote.check_machine(&connected).await;
            let _ = tell.send(CheckNews::Done(Box::new(result)));
        };
        // Not awaited: the news say how it ends.
        drop(runner.run(Box::pin(work)));
        let news = cx.spawn_in(window, async move |root, cx| {
            let mut done = None;
            while let Some(told) = news.recv().await {
                match told {
                    CheckNews::Connected => {
                        if root
                            .update(cx, |root, cx| root.check_connected(cx))
                            .is_err()
                        {
                            return;
                        }
                    }
                    CheckNews::Done(result) => {
                        done = Some(*result);
                        break;
                    }
                }
            }
            // `None`: the work ended without an answer.
            let _ = root.update(cx, |root, cx| root.check_ended(done, cx));
        });
        let page = self.page.downgrade();
        let ticks = cx.spawn(async move |_, cx| loop {
            cx.background_executor().timer(TICK).await;
            if page.update(cx, |_, cx| cx.notify()).is_err() {
                break;
            }
        });
        let (name, title) = (of.name.clone(), check_title(&of.name));
        self.runs.current = Some(Current {
            target: target.clone(),
            of,
            since,
            _news: news,
            _ticks: ticks,
        });
        let busy = self.busy();
        let state = CheckState::Running {
            connected: false,
            since,
        };
        self.page.update(cx, |page, cx| {
            page.set_busy(busy, cx);
            show(page, target, name, title, state, cx);
        });
        Ok(())
    }

    /// Whether the last check of the listed runtime `runtime` found no
    /// daemon at its place as it is now, `now` (its current values): no
    /// program file and nothing running there. A record is of the place
    /// that was checked (`SshRuntime::same_place_and_folder`): after the
    /// runtime's destination, SSH port or folder changed, or from the
    /// start of any run of it (a check, or steps) until a check of it ends
    /// having found none, it answers no. A check that failed, or ended
    /// without an answer, found nothing.
    pub fn found_no_daemon(&self, runtime: &RuntimeId, now: &SshRuntime) -> bool {
        self.runs
            .found_none
            .get(runtime)
            .is_some_and(|checked| checked.same_place_and_folder(now))
    }

    /// What `target` is of: `Ok(None)` for a runtime that is not on another
    /// machine or that this version cannot use; refused when its Workspace
    /// or the runtime is no longer listed.
    fn check_of(&self, target: &CheckTarget) -> Result<Option<Checked>, String> {
        let (workspace, runtime) = match target {
            CheckTarget::New { name, runtime } => {
                return Ok(Some(Checked {
                    name: name.clone(),
                    ssh: runtime.clone(),
                    listed: None,
                }))
            }
            CheckTarget::Listed { workspace, runtime } => (workspace, runtime),
        };
        let listed = self
            .list
            .get(workspace)
            .ok_or_else(|| NOT_LISTED_TEXT.to_owned())?;
        let entry = listed
            .runtimes()
            .iter()
            .find(|entry| entry.id() == Some(runtime))
            .ok_or_else(|| RUNTIME_NOT_LISTED_TEXT.to_owned())?;
        Ok(entry.known().and_then(|known| match &known.place {
            Place::Ssh(ssh) => Some(Checked {
                name: runtime_shown_name(known),
                ssh: ssh.clone(),
                listed: Some((workspace.clone(), runtime.clone())),
            }),
            Place::ThisComputer => None,
        }))
    }

    /// SSH got through: the running line says so.
    fn check_connected(&mut self, cx: &mut Context<Self>) {
        let Some(current) = &self.runs.current else {
            return;
        };
        let target = current.target.clone();
        let (name, title) = (current.of.name.clone(), check_title(&current.of.name));
        let state = CheckState::Running {
            connected: true,
            since: current.since,
        };
        self.page
            .update(cx, |page, cx| show(page, target, name, title, state, cx));
    }

    /// The check ended, `done` what it read or why it could not, `None`
    /// when it ended without an answer. Its sections are computed here,
    /// once, with whether the runtime is the open Workspace's read now (a
    /// switch while it ran counts), and shown; then nothing runs.
    fn check_ended(
        &mut self,
        done: Option<Result<MachineCheck, RemoteError>>,
        cx: &mut Context<Self>,
    ) {
        let Some(current) = self.runs.current.take() else {
            return;
        };
        let Current { target, of, .. } = current;
        match &done {
            Some(Ok(_)) => said(of.listed.as_ref(), "the check of a machine ended"),
            Some(Err(error)) => said(
                of.listed.as_ref(),
                &format!(
                    "the check of a machine failed: {}",
                    logged_remote_error(error)
                ),
            ),
            None => said(
                of.listed.as_ref(),
                "the check of a machine ended without an answer",
            ),
        }
        if let Some((_, runtime)) = &of.listed {
            // No program file and nothing running: a daemon that runs
            // beside a missing file is there.
            let none = matches!(&done, Some(Ok(check))
                if matches!(check.check.daemon, DaemonFound::Missing)
                    && check.check.running.is_none());
            if none {
                self.runs.found_none.insert(runtime.clone(), of.ssh.clone());
            } else {
                self.runs.found_none.remove(runtime);
            }
        }
        let open = of.listed.as_ref().is_some_and(|(workspace, runtime)| {
            *workspace == self.open_id && *runtime == self.shown
        });
        let sections = match &done {
            Some(result) => check_sections(
                &of.name,
                &of.ssh,
                open,
                result,
                &self.remote.bundles,
                &DaemonVersion::this_build(),
            ),
            None => no_answer_sections(&of.name),
        };
        let title = check_title(&of.name);
        let busy = self.busy();
        self.page.update(cx, |page, cx| {
            show(page, target, of.name, title, CheckState::Done(sections), cx);
            page.set_busy(busy, cx);
        });
    }

    /// Whether steps are under way on a runtime's machine: from a run's
    /// start until its work has ended, or until the root shuts down.
    pub fn steps_under_way(&self) -> bool {
        self.runs.steps.is_some()
    }

    /// What the page disables things by, as it is now: whether an
    /// operation runs; the Workspaces whose runtime may reach the daemon
    /// the steps under way change, as the list is now; and why this app
    /// process holds no lock on the app home, when it holds none: another
    /// process holds it (the store is read-only then, and for no other
    /// reason: a list that could not be read is held, not read-only), or
    /// the lock could not be taken at all, or the root was never told that
    /// it holds it ([`AppRoot::lock_is`]; the store saves the list all the
    /// same).
    pub(super) fn busy(&self) -> Busy {
        let held = match &self.runs.steps {
            Some(run) => self
                .list
                .workspaces()
                .iter()
                .filter(|workspace| reaches(workspace, &run.context.ssh))
                .map(|workspace| workspace.id.clone())
                .collect(),
            None => Vec::new(),
        };
        let no_lock = self.no_lock();
        Busy {
            running: self.runs.running(),
            held,
            runs_elsewhere: no_lock == Some(RUNS_ELSEWHERE_TEXT),
            unlocked: no_lock == Some(UNLOCKED_TEXT),
            operation_of: self.operation_of(),
        }
    }

    /// The listed runtime the operation under way is of: its check, its
    /// steps or the read of its daemon's log; `None` when none runs, or it is
    /// the New form's check.
    fn operation_of(&self) -> Option<(WorkspaceId, RuntimeId)> {
        if let Some(run) = &self.runs.steps {
            return Some((run.workspace.clone(), run.runtime.clone()));
        }
        if let Some(current) = &self.runs.current {
            return current.of.listed.clone();
        }
        self.runs
            .reading
            .as_ref()
            .map(|reading| (reading.workspace.clone(), reading.runtime.clone()))
    }

    /// Whether the check or the steps under way are of the listed runtime
    /// `runtime` of `workspace`.
    pub(super) fn operation_is_of(&self, workspace: &WorkspaceId, runtime: &RuntimeId) -> bool {
        self.operation_of()
            .is_some_and(|(of, id)| of == *workspace && id == *runtime)
    }

    /// What taking the app home's lock found, which `run` says once, as the
    /// root is built. Only a root told [`LockState::Held`] asks a question
    /// for, and runs, an upgrade, a reinstall or a restart. Told that
    /// another process holds the lock, it refuses them under
    /// [`RUNS_ELSEWHERE_TEXT`]; told that the lock could not be taken (a
    /// file system without locks, a lock file that cannot be opened), and
    /// until it is told anything at all, under [`UNLOCKED_TEXT`]: another
    /// window could be changing the same daemon. Its check runs whatever
    /// the lock is, and the list is saved as the store says.
    pub fn lock_is(&mut self, lock: LockState, cx: &mut Context<Self>) {
        match lock {
            LockState::Held => {}
            LockState::Elsewhere => tracing::info!(
                "another app process holds the app home's lock: no steps run in this window"
            ),
            LockState::Unavailable => tracing::info!(
                "the app home's lock could not be taken: no steps run in this window"
            ),
        }
        self.runs.lock = Some(lock);
        let busy = self.busy();
        self.page.update(cx, |page, cx| page.set_busy(busy, cx));
    }

    /// Why this app process changes no daemon, unless it was told that it
    /// holds the app home's lock: [`RUNS_ELSEWHERE_TEXT`] when another
    /// process holds it (the store is read-only then), [`UNLOCKED_TEXT`]
    /// when it could not be taken at all, or when the root was never told
    /// what the lock is.
    fn no_lock(&self) -> Option<&'static str> {
        if self.store.is_read_only() {
            return Some(RUNS_ELSEWHERE_TEXT);
        }
        match self.runs.lock {
            Some(LockState::Held) => None,
            Some(LockState::Elsewhere) => Some(RUNS_ELSEWHERE_TEXT),
            Some(LockState::Unavailable) | None => Some(UNLOCKED_TEXT),
        }
    }

    /// Whether the steps under way hold the machine and folder that
    /// `workspace`'s runtime may reach (S1): it does not open until they
    /// have ended.
    pub(super) fn held_by_a_run(&self, workspace: &Workspace) -> bool {
        self.runs
            .steps
            .as_ref()
            .is_some_and(|run| reaches(workspace, &run.context.ssh))
    }

    /// A runtime menu's Upgrade…, Restart daemon… or Reinstall daemon…: its
    /// question is asked, and nothing else is done. Why it is not asked is
    /// said on the page.
    pub(super) fn ask_about(
        &mut self,
        workspace: &WorkspaceId,
        runtime: &RuntimeId,
        kind: InstallKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let said = QuestionContext::default();
        if let Err(text) = self.ask_question(workspace, runtime, kind, said, window, cx) {
            self.page
                .update(cx, |page, cx| page.operation_failed(text, cx));
        }
    }

    /// A Workspace whose runtime is another machine was just created: it is
    /// saved and open, as built, and its link runs as any open Workspace's
    /// does (until a daemon is there it says that none is installed, which
    /// is true). Install's question is asked for its runtime now, and
    /// nothing else is done: the question's own button is the only way to
    /// the install, whose run holds the new Workspace's link off from that
    /// confirm to its end, and Cancel leaves the Workspace open as it is.
    ///
    /// Where the question cannot be asked (an operation runs; this window
    /// does not hold the app home's lock), nothing is asked: the Workspace
    /// stays saved and open, and the page is shown and says why, with the
    /// sentence a refused run says.
    pub(super) fn ask_install(
        &mut self,
        workspace: &WorkspaceId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let runtime = self
            .list
            .workspace(workspace)
            .and_then(Workspace::first_usable)
            .map(|runtime| runtime.id.clone());
        let Some(runtime) = runtime else {
            tracing::debug!(workspace = %workspace, "no runtime to ask an install about");
            return;
        };
        let said = QuestionContext::default();
        let kind = InstallKind::Install;
        if let Err(text) = self.ask_question(workspace, &runtime, kind, said, window, cx) {
            self.refused_on_page(text, window, cx);
        }
    }

    /// Says `text` above the page's cards: why a question was not asked, or
    /// why what it confirmed did not run. The page is shown first when it is
    /// hidden (a question asked after a Create is asked over the new
    /// Workspace's shell), so the sentence is read.
    fn refused_on_page(&mut self, text: String, window: &mut Window, cx: &mut Context<Self>) {
        if !self.page_shown {
            self.show_page(window, cx);
        }
        self.page
            .update(cx, |page, cx| page.operation_failed(text, cx));
    }

    /// The steps' `Try again`: the question of the run the steps shown are
    /// of is asked again, as from the menu. It runs nothing by itself.
    pub(super) fn try_again(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((workspace, runtime, kind)) = self.runs.shown.clone() else {
            tracing::debug!("Try again with no steps shown");
            return;
        };
        self.ask_about(&workspace, &runtime, kind, window, cx);
    }

    /// Has the page ask `kind`'s question for the runtime `runtime` of
    /// Workspace `workspace`, as it is listed now, and remembers it as the
    /// question asked last. `said` is what the endings before it in its
    /// chain said (`unanswered`, `runs_now`); what the run would hold of
    /// this window and the record of the last check are read here, now.
    /// Refused, nothing asked of anyone: an operation runs
    /// ([`ONE_OPERATION_TEXT`]); no app home lock ([`RUNS_ELSEWHERE_TEXT`],
    /// or [`UNLOCKED_TEXT`] when it could not be taken at all);
    /// a Workspace or a runtime no longer listed. A runtime that is not on
    /// another machine is asked nothing, without a word.
    fn ask_question(
        &mut self,
        workspace: &WorkspaceId,
        runtime: &RuntimeId,
        kind: InstallKind,
        said: QuestionContext,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        if self.runs.running() {
            tracing::info!("not asking about a daemon: another operation runs");
            return Err(ONE_OPERATION_TEXT.to_owned());
        }
        if let Some(why) = self.no_lock() {
            tracing::info!("not asking about a daemon: this app process holds no app home lock");
            return Err(why.to_owned());
        }
        let Some(of) = self.check_of(&listed(workspace, runtime))? else {
            tracing::debug!("not asking about a daemon: not a runtime on another machine");
            return Ok(());
        };
        let context = QuestionContext {
            unanswered: said.unanswered,
            runs_now: said.runs_now,
            holds_open: self.shown_reaches(&of.ssh).then(|| self.open_name()),
            none_there: self.found_no_daemon(runtime, &of.ssh),
        };
        self.runs.question = Some(Questioned {
            workspace: workspace.clone(),
            runtime: runtime.clone(),
            kind,
            name: of.name,
            ssh: of.ssh,
            context: context.clone(),
        });
        // The page asks of its cards: they are the list as it is now.
        self.list_on_page(cx);
        self.page.update(cx, |page, cx| {
            page.ask_steps(workspace, runtime, kind, context, window, cx)
        });
        Ok(())
    }

    /// A question's own button was pressed. The run begins only when the
    /// question is the one asked last and still says what is so: the
    /// runtime as listed now is the one it was built for (its id, its shown
    /// name and every value of its place), and the run would hold of this
    /// window what the question said it would. Otherwise nothing runs: a
    /// runtime no longer listed is said on the page, and one that changed is
    /// asked about again, as it is now.
    pub(super) fn question_confirmed(
        &mut self,
        workspace: &WorkspaceId,
        runtime: &RuntimeId,
        kind: InstallKind,
        asked: Asked,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(question) = self.runs.question.take() else {
            tracing::debug!("a confirm with no question asked: nothing runs");
            return;
        };
        if (&question.workspace, &question.runtime, question.kind) != (workspace, runtime, kind) {
            tracing::debug!("a confirm of another question than the one asked last: nothing runs");
            return;
        }
        let now = match self.check_of(&listed(workspace, runtime)) {
            Ok(Some(now)) => now,
            Ok(None) => {
                tracing::debug!("the runtime confirmed is no longer on another machine");
                return;
            }
            Err(text) => {
                self.refused_on_page(text, window, cx);
                return;
            }
        };
        let holds = self.shown_reaches(&now.ssh).then(|| self.open_name());
        let as_asked = now.ssh == question.ssh
            && now.name == question.name
            && holds == question.context.holds_open;
        let done = if as_asked {
            let started = self.start_steps(
                workspace,
                runtime,
                kind,
                asked,
                question.context,
                window,
                cx,
            );
            if started.is_ok() && !self.page_shown {
                // Confirmed over the shell (the question after a Create, or
                // one asked as a run ended under the closed page): the page
                // is shown on the steps.
                self.show_page(window, cx);
            }
            started
        } else {
            tracing::info!(workspace = %workspace, runtime = %runtime,
                "the runtime changed while its question showed: asking again");
            self.ask_question(workspace, runtime, kind, question.context, window, cx)
        };
        if let Err(text) = done {
            self.refused_on_page(text, window, cx);
        }
    }

    /// Runs `kind`'s steps (its question answered) for the runtime `runtime` of Workspace
    /// `workspace` on the runner, showing the page on them. Before the run, the open Workspace's
    /// link is held off when its runtime reaches the same machine and folder (S1); after it, whatever
    /// its ending, `reconnect`; an end with DidNotAnswer then asks the second question. Refused,
    /// nothing asked: another operation runs (ONE_OPERATION_TEXT); no app home lock
    /// (RUNS_ELSEWHERE_TEXT); not a listed runtime on another machine. The refusal is said on the
    /// page (`operation_failed`).
    ///
    /// `asked` is what the question confirmed said
    /// ([`asked`](crate::install_vm::asked) of its context), which the page
    /// carries in its event: the run is asked with it and nothing else. An
    /// end with `RunsThere` (a daemon runs there after a question that said
    /// none did) asks again too, with a question that says so. "No app
    /// home lock" is a root that was not told it holds it
    /// ([`AppRoot::lock_is`]): another process holds it
    /// (RUNS_ELSEWHERE_TEXT), or it could not be taken at all, or the root
    /// was never told ([`UNLOCKED_TEXT`]). Also refused: once the root has
    /// shut down. "The same machine and folder"
    /// is [`SshRuntime::may_be_the_same_daemon`]. The record of the last
    /// check of this runtime goes as the run begins.
    ///
    /// Starts a run with no question asked: for tests. The page's way is
    /// [`AppRoot::ask_about`], then the question's button, which is the only
    /// thing that says yes to a change on a machine.
    ///
    /// How a run ends. The steps of a run that holds the open Workspace's
    /// link end with a "Connect" row, which follows the shell opened again
    /// (`AppRoot::follow`) and reads "Not followed" when none was, or once
    /// that shell goes. The copy can be cancelled while it runs
    /// (`AppRoot::cancel_copy`), and nothing else can. The page closed, or
    /// another Workspace opened, the run goes on: it is the root's. The
    /// root shut down (its window closes, or the app quits), the run ends
    /// with the runner (`AppRoot::runs_end_with_the_window`).
    pub fn run_steps(
        &mut self,
        workspace: &WorkspaceId,
        runtime: &RuntimeId,
        kind: InstallKind,
        asked: Asked,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let said = QuestionContext {
            unanswered: asked.unanswered == Unanswered::Proceed,
            ..QuestionContext::default()
        };
        let started = self.start_steps(workspace, runtime, kind, asked, said, window, cx);
        if let Err(text) = &started {
            let text = text.clone();
            self.page
                .update(cx, |page, cx| page.operation_failed(text, cx));
        }
        started
    }

    /// [`AppRoot::run_steps`], `said` being what the question confirmed
    /// said, which a question asked as this run ends keeps. A refusal is
    /// answered, not said.
    #[allow(clippy::too_many_arguments)]
    fn start_steps(
        &mut self,
        workspace: &WorkspaceId,
        runtime: &RuntimeId,
        kind: InstallKind,
        asked: Asked,
        said: QuestionContext,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        if self.runs.running() {
            tracing::info!("not running steps: another operation runs");
            return Err(ONE_OPERATION_TEXT.to_owned());
        }
        if let Some(why) = self.no_lock() {
            tracing::info!("not running steps: this app process holds no app home lock");
            return Err(why.to_owned());
        }
        let Some(of) = self.check_of(&listed(workspace, runtime))? else {
            tracing::debug!("not running steps: not a runtime on another machine");
            return Err(NOT_ANOTHER_MACHINE_TEXT.to_owned());
        };
        // Borrowed to where the work is run: nothing between takes the
        // root as a whole.
        let Some(runner) = self.runner.as_ref() else {
            tracing::debug!("not running steps: the root has shut down");
            return Err(SHUT_DOWN_TEXT.to_owned());
        };
        tracing::info!(workspace = %workspace, runtime = %runtime, ?kind,
            "running steps on a runtime's machine");
        // What the last check found, of this runtime or of another at the
        // same place, is no longer known to hold.
        self.runs.forget_found_none(Some(runtime), &of.ssh);
        let context = StepsContext {
            name: of.name,
            ssh: of.ssh,
            open: *workspace == self.open_id && *runtime == self.shown,
            bundles: self.remote.bundles.clone(),
            expected: DaemonVersion::this_build(),
        };
        // These steps take the panel of any that ended before them.
        self.runs.following = None;
        // A run that holds the open Workspace's link opens it again as it
        // ends: its steps end with "Connect".
        let holds = self.shown_reaches(&context.ssh);
        let vm = steps_vm(kind, &context.name, holds);

        // Held before the work exists: no link of this window asks that
        // machine or starts a daemon there from here on.
        if holds {
            tracing::info!(workspace = %self.open_id, "holding the open Workspace's link off");
            let state = self.shell.read(cx).state().clone();
            let note = held_text(&vm.title);
            state.update(cx, |state, cx| state.hold_link_off(note, cx));
            self.runs.held = Some(Held {
                open: self.open_id.clone(),
                workspace: workspace.clone(),
                runtime: runtime.clone(),
                shown: self.shown.clone(),
            });
        }

        // The run's remote, whose copy Cancel can end; every other call is
        // the factory's remote's, untouched.
        let (remote, canceller) = CancelCopy::new((self.remote.remotes)(&context.ssh));
        let (bundles, expected) = (context.bundles.clone(), context.expected.clone());
        let (tell, mut news) = mpsc::unbounded_channel();
        let work = async move {
            let events = {
                let tell = tell.clone();
                move |event: InstallEvent| {
                    let _ = tell.send(StepsNews::Told(event));
                }
            };
            let result =
                run_install(remote.as_ref(), kind, &bundles, &expected, asked, &events).await;
            let _ = tell.send(StepsNews::Done(Box::new(result)));
        };
        // Not awaited: the news say how it ends.
        drop(runner.run(Box::pin(work)));
        let news = cx.spawn_in(window, async move |root, cx| {
            let mut done = None;
            while let Some(first) = news.recv().await {
                // What has arrived together is applied together, in order,
                // before the page draws again.
                let mut told = Vec::new();
                let mut next = Some(first);
                while let Some(one) = next {
                    match one {
                        StepsNews::Told(event) => told.push(event),
                        StepsNews::Done(result) => done = Some(*result),
                    }
                    next = match done {
                        Some(_) => None,
                        None => news.try_recv().ok(),
                    };
                }
                if root
                    .update(cx, |root, cx| root.steps_told(&told, cx))
                    .is_err()
                {
                    return;
                }
                if done.is_some() {
                    break;
                }
            }
            // `None`: the work ended without an answer.
            let _ = root.update_in(cx, |root, window, cx| root.steps_ended(done, window, cx));
        });
        let page = self.page.downgrade();
        let ticks = cx.spawn(async move |_, cx| loop {
            cx.background_executor().timer(TICK).await;
            if page.update(cx, |_, cx| cx.notify()).is_err() {
                break;
            }
        });
        self.runs.shown = Some((workspace.clone(), runtime.clone(), kind));
        self.runs.steps = Some(Stepping {
            workspace: workspace.clone(),
            runtime: runtime.clone(),
            kind,
            context,
            vm: vm.clone(),
            said,
            canceller,
            connect: holds,
            claude_found: false,
            _news: news,
            _ticks: ticks,
        });
        let busy = self.busy();
        self.page.update(cx, |page, cx| {
            page.set_busy(busy, cx);
            page.show_steps(vm, cx);
        });
        Ok(())
    }

    /// What the run told, in order: applied to its steps, which the page
    /// then shows. Whether the runtime is the open Workspace's is read now
    /// (a switch while it runs counts).
    fn steps_told(&mut self, told: &[InstallEvent], cx: &mut Context<Self>) {
        let Some(run) = self.runs.steps.as_mut() else {
            return;
        };
        let now = cx.background_executor().now();
        run.context.open = run.workspace == self.open_id && run.runtime == self.shown;
        for event in told {
            if matches!(event, InstallEvent::Failed(Step::Copy, _)) && run.canceller.cancelled() {
                // The failure a cancelled copy answers is not a sentence
                // to show: the run's end says that it was cancelled
                // ([`StepsVm::end`]), and comes right after.
                run.vm.cancel = false;
                continue;
            }
            if let InstallEvent::Done(Step::Check, StepNote::Machine(check)) = event {
                run.claude_found = check
                    .tools
                    .as_ref()
                    .is_ok_and(|tools| tools.get(Tool::ClaudeCode).is_some());
            }
            run.vm.apply(&run.context, event, now);
        }
        let vm = run.vm.clone();
        self.page.update(cx, |page, cx| page.show_steps(vm, cx));
    }

    /// The run's work has ended, `done` how, `None` when it ended without
    /// an answer; everything it told was applied before. The steps say
    /// their ending; then nothing runs, the hold ends
    /// ([`AppRoot::reconnect`]), and an ending that needs a question of its
    /// own asks it: one at most, and it runs nothing by itself. Once the
    /// root has shut down, the hold is forgotten and nothing is opened or
    /// asked.
    fn steps_ended(
        &mut self,
        done: Option<Result<DaemonInfo, (Step, RemoteError)>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(mut run) = self.runs.steps.take() else {
            return;
        };
        let (workspace, runtime, kind) = (run.workspace, run.runtime, run.kind);
        run.context.open = workspace == self.open_id && runtime == self.shown;
        // Whether a cancel ended the copy while it ran: the copy then
        // answered a failure, and the run ended there.
        let cancelled = run.canceller.cancelled();
        match &done {
            Some(result) => {
                match result {
                    Ok(_) => tracing::info!(workspace = %workspace, runtime = %runtime, ?kind,
                        "the steps ended"),
                    Err((Step::Copy, _)) if cancelled => {
                        tracing::info!(workspace = %workspace, runtime = %runtime, ?kind,
                            "the steps ended: the copy was cancelled")
                    }
                    Err((step, error)) => {
                        tracing::info!(workspace = %workspace, runtime = %runtime, ?kind, ?step,
                            "the steps failed: {}", logged_remote_error(error))
                    }
                }
                run.vm.end(&run.context, kind, result, cancelled);
                // After a first install, and no other kind of run (only a
                // new Workspace's question, and its Try again, run an
                // Install): how to sign in to Claude Code there, when the
                // check found it.
                if kind == InstallKind::Install && result.is_ok() {
                    let destination = run.context.ssh.destination.as_str();
                    run.vm.finished_install(destination, run.claude_found);
                }
            }
            None => {
                tracing::info!(workspace = %workspace, runtime = %runtime, ?kind,
                    "the steps ended without an answer");
                run.vm.ended_without_answer(&run.context, kind);
            }
        }
        let busy = self.busy();
        let vm = run.vm;
        let shown = vm.clone();
        self.page.update(cx, |page, cx| {
            page.show_steps(shown, cx);
            page.set_busy(busy, cx);
        });
        if self.runner.is_none() {
            // The root has shut down (its window closes, or the app quits),
            // which ended the work: no shell is built again, and nothing is
            // asked.
            self.runs.held = None;
            return;
        }
        let before = self.shell.entity_id();
        let held_open = self.runs.held.as_ref().map(|held| held.open.clone());
        self.reconnect(&workspace, &runtime, window, cx);
        if run.connect {
            if self.shell.entity_id() != before {
                // The Workspace was opened again: the row follows its
                // shell, and holds nothing of the page.
                self.follow(vm, cx);
            } else if held_open.as_ref() == Some(&self.open_id) {
                // The Workspace is the one that was open, so another
                // runtime of it was shown while the steps ran: nothing was
                // opened again.
                self.not_followed(vm, ConnectState::LeftForRuntime, cx);
            } else {
                // Another Workspace was opened while the steps ran, so
                // nothing was opened again.
                self.not_followed(vm, ConnectState::Left, cx);
            }
        }

        let mut said = run.said;
        match done {
            Some(Err((_, RemoteError::DidNotAnswer))) => said.unanswered = true,
            Some(Err((_, RemoteError::RunsThere))) => {
                said.runs_now = true;
                self.runs.found_none.remove(&runtime);
            }
            _ => return,
        }
        if let Err(text) = self.ask_question(&workspace, &runtime, kind, said, window, cx) {
            self.page
                .update(cx, |page, cx| page.operation_failed(text, cx));
        }
    }

    /// The steps' Cancel: ends the copy of the steps under way while it
    /// runs ([`CopyCanceller::cancel`]), and nothing else. The run then ends
    /// as a copy that failed does, asked nothing more: no activation, no
    /// stop, no start; its steps say that it was cancelled and what that
    /// left, its hold ends and [`AppRoot::reconnect`] runs, as after any
    /// ending. A cancel with no steps under way, before their copy began or
    /// after it ended changes nothing and is not said; a second one is
    /// ignored.
    pub(super) fn cancel_copy(&mut self, cx: &mut Context<Self>) {
        let Some(run) = self.runs.steps.as_mut() else {
            tracing::debug!("Cancel with no steps under way: nothing was ended");
            return;
        };
        run.canceller.cancel();
        if !run.canceller.cancelled() {
            tracing::debug!("Cancel while no copy runs: nothing was ended");
            return;
        }
        if !run.vm.cancel {
            // Its first press ended the copy already.
            return;
        }
        tracing::info!(workspace = %run.workspace, runtime = %run.runtime, kind = ?run.kind,
            "the copy was cancelled");
        // Cancel goes at once; the run's end says the rest.
        run.vm.cancel = false;
        let vm = run.vm.clone();
        self.page.update(cx, |page, cx| page.show_steps(vm, cx));
    }

    /// The steps `vm` have ended and their run opened the open Workspace
    /// again: their "Connect" row follows that shell from now on. It reads
    /// done once the shell is connected, with the path its link took;
    /// failed, with the link's sentence, once the link has stopped for good
    /// ([`LinkFailure::Stopped`]); and until then running, with what the
    /// link last said went wrong. Neither holds the page's operation: the
    /// steps have ended, and the page is free.
    ///
    /// The following ends as the row is told done or failed, when the
    /// shell goes ([`AppRoot::shell_goes`]), and when the steps leave the
    /// page's panel ([`AppRoot::panel_goes`], another run, a row's check).
    fn follow(&mut self, vm: StepsVm, cx: &mut Context<Self>) {
        tracing::debug!(workspace = %self.open_id,
            "the steps' Connect row follows the Workspace opened again");
        let state = self.shell.read(cx).state().clone();
        let watch = cx.observe(&state, |root, state, cx| root.connect_changed(&state, cx));
        let page = self.page.downgrade();
        let ticks = cx.spawn(async move |_, cx| loop {
            cx.background_executor().timer(TICK).await;
            if page.update(cx, |_, cx| cx.notify()).is_err() {
                break;
            }
        });
        self.runs.following = Some(Following {
            vm,
            _watch: watch,
            _ticks: ticks,
        });
        self.connect_changed(&state, cx);
    }

    /// The followed shell's state changed (or is read for the first time):
    /// the "Connect" row says how it stands now, and the page shows it when
    /// it reads otherwise than before.
    fn connect_changed(&mut self, state: &Entity<ShellState>, cx: &mut Context<Self>) {
        let Some(following) = self.runs.following.as_mut() else {
            return;
        };
        let (connect, last) = connect_state(state.read(cx));
        let before = following.vm.clone();
        following
            .vm
            .connect(connect, cx.background_executor().now());
        let vm = following.vm.clone();
        if last {
            tracing::debug!("the steps' Connect row is no longer followed: it has ended");
            self.runs.following = None;
        }
        if vm != before {
            self.page.update(cx, |page, cx| page.show_steps(vm, cx));
        }
    }

    /// The steps `vm` have ended, and nothing was opened again for them:
    /// another Workspace was opened while they ran. Their "Connect" row
    /// says so (`state`: [`ConnectState::Left`], or
    /// [`ConnectState::LeftForRuntime`] when another runtime was shown).
    fn not_followed(&mut self, mut vm: StepsVm, state: ConnectState, cx: &mut Context<Self>) {
        vm.connect(state, cx.background_executor().now());
        self.page.update(cx, |page, cx| page.show_steps(vm, cx));
    }

    /// The open shell is about to go, `why` saying what replaces it. The
    /// one place that says what becomes of steps whose "Connect" row
    /// followed it: whatever replaces or drops the shell calls this, with
    /// its own reason.
    ///
    /// - [`ShellGoes::AnotherWorkspace`], a switch of Workspace: the row
    ///   says that it is no longer followed ([`ConnectState::Left`], whose
    ///   sentence says that another Workspace was opened), and the
    ///   following ends.
    /// - [`ShellGoes::OpenedAgain`], the same Workspace opened again
    ///   ([`AppRoot::reopen`]): no other Workspace was opened, so that
    ///   sentence is not said. The row stays as it stands, and follows the
    ///   shell built in its place ([`AppRoot::shell_built`]).
    ///
    /// - [`ShellGoes::AnotherRuntime`], another runtime of the same
    ///   Workspace shown ([`AppRoot::show_runtime`]): handled as a switch of
    ///   Workspace, with a sentence of its own
    ///   ([`ConnectState::LeftForRuntime`]), which does not say that another
    ///   Workspace was opened.
    pub(super) fn shell_goes(&mut self, why: ShellGoes, cx: &mut Context<Self>) {
        let state = match why {
            ShellGoes::AnotherWorkspace => ConnectState::Left,
            ShellGoes::AnotherRuntime => ConnectState::LeftForRuntime,
            ShellGoes::OpenedAgain => return,
        };
        let Some(following) = self.runs.following.take() else {
            return;
        };
        tracing::debug!("the shell the steps' Connect row followed went");
        self.not_followed(following.vm, state, cx);
    }

    /// The shell that replaces the one that went is built, `why` as
    /// [`AppRoot::shell_goes`] was told. After the same Workspace was
    /// opened again ([`ShellGoes::OpenedAgain`]), steps whose "Connect" row
    /// followed the shell that went follow this one: it is the same
    /// Workspace's, connecting again. Whatever replaces the shell calls
    /// this once it has built the new one, so no caller can leave a row
    /// following a shell that is gone.
    pub(super) fn shell_built(&mut self, why: ShellGoes, cx: &mut Context<Self>) {
        match why {
            // [`AppRoot::shell_goes`] ended the following.
            ShellGoes::AnotherWorkspace | ShellGoes::AnotherRuntime => {}
            ShellGoes::OpenedAgain => {
                if let Some(following) = self.runs.following.take() {
                    self.follow(following.vm, cx);
                }
            }
        }
    }

    /// The page's panel is closed: steps whose "Connect" row was still
    /// followed are no longer shown, so nothing follows for them.
    pub(super) fn panel_goes(&mut self) {
        self.runs.following = None;
    }

    /// Reads the log of the runtime's daemon on the runner (one operation) and shows it in the panel:
    /// the title, the caption, the note, the lines (monospaced, scrollable), Close; a failure's sentence
    /// in its place. The lines are kept by the panel alone and go with it.
    ///
    /// It asks the machine for the end of the daemon's log (`Remote::log`)
    /// and nothing else: nothing is saved, made, copied, started or
    /// stopped, so no question is asked first, and an app process without
    /// the app home's lock reads it too, as it checks a machine. While it
    /// is read the panel says so, with the time passed, drawn again each
    /// second of GPUI's clock. Refused, nothing asked: another operation
    /// runs ([`ONE_OPERATION_TEXT`]); a Workspace or a runtime no longer
    /// listed, with the sentence an edit says. A runtime on this computer,
    /// or one this version cannot use, which the page never offers, is
    /// refused without a word, as is any read once the root has shut down.
    ///
    /// What the read answers is the other machine's text. It goes from the
    /// work to the page's panel and is held nowhere else: not here, not in
    /// a file, and never in the app's log, which says the Workspace's and
    /// the runtime's id, that a log was read, and of a failure
    /// [`logged_remote_error`]'s fixed text. The panel keeps the lines only
    /// while the page shows them ([`AppRoot::log_hidden`]): a read that
    /// ends with its lines while the page is closed shows nothing, and
    /// keeps nothing. A failure's sentence holds no line of the log, and is
    /// shown whenever it comes.
    pub fn show_daemon_log(
        &mut self,
        workspace: &WorkspaceId,
        runtime: &RuntimeId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        self.read_log(workspace, runtime, false, window, cx)
    }

    /// [`AppRoot::show_daemon_log`]; `from_steps` when the steps' own `Show
    /// daemon log` asked. The steps shown are then kept aside by the page
    /// and come back at the log's Close, with their "Connect" row followed
    /// on meanwhile. A read asked from a runtime's menu takes the panel for
    /// good: steps whose "Connect" row was still followed leave it.
    fn read_log(
        &mut self,
        workspace: &WorkspaceId,
        runtime: &RuntimeId,
        from_steps: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        if self.runs.running() {
            tracing::info!("not reading a daemon's log: another operation runs");
            return Err(ONE_OPERATION_TEXT.to_owned());
        }
        let Some(of) = self.check_of(&listed(workspace, runtime))? else {
            tracing::debug!("not reading a daemon's log: not a runtime on another machine");
            return Ok(());
        };
        let Some(runner) = self.runner.as_ref() else {
            tracing::debug!("not reading a daemon's log: the root has shut down");
            return Ok(());
        };
        tracing::info!(workspace = %workspace, runtime = %runtime,
            "reading the log of a runtime's daemon");
        if !from_steps {
            // The log takes the panel: steps whose "Connect" row was still
            // followed leave it.
            self.runs.following = None;
        }
        let since = cx.background_executor().now();
        let remote = (self.remote.remotes)(&of.ssh);
        let (tell, mut news) = mpsc::unbounded_channel();
        let work = async move {
            let result = remote.log().await;
            let _ = tell.send(Box::new(result));
        };
        // Not awaited: the news say how it ends.
        drop(runner.run(Box::pin(work)));
        let news = cx.spawn_in(window, async move |root, cx| {
            // `None`: the work ended without an answer.
            let done = news.recv().await.map(|result| *result);
            let _ = root.update(cx, |root, cx| root.log_ended(done, cx));
        });
        let page = self.page.downgrade();
        let ticks = cx.spawn(async move |_, cx| loop {
            cx.background_executor().timer(TICK).await;
            if page.update(cx, |_, cx| cx.notify()).is_err() {
                break;
            }
        });
        let title = daemon_log_title(&of.name);
        self.runs.reading = Some(Reading {
            workspace: workspace.clone(),
            runtime: runtime.clone(),
            name: of.name,
            destination: of.ssh.destination.as_str().to_owned(),
            _news: news,
            _ticks: ticks,
        });
        let busy = self.busy();
        self.page.update(cx, |page, cx| {
            page.set_busy(busy, cx);
            page.show_log_reading(title, since, from_steps, cx);
        });
        Ok(())
    }

    /// Whether the log of a runtime's daemon is being read: from the
    /// read's start until its work has ended.
    pub fn log_read_under_way(&self) -> bool {
        self.runs.reading.is_some()
    }

    /// The `Show daemon log` of a failed "Start the daemon": the log of the
    /// daemon of the runtime the steps shown are of is read, once, and
    /// shown in the steps' place. Why it is not read is said on the page.
    /// The log's Close brings the steps back, whatever the read answered:
    /// their failed row, their ending and `Try again` are as they were.
    pub(super) fn steps_log(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((workspace, runtime, _)) = self.runs.shown.clone() else {
            tracing::debug!("Show daemon log with no steps shown");
            return;
        };
        if let Err(text) = self.read_log(&workspace, &runtime, true, window, cx) {
            self.page
                .update(cx, |page, cx| page.operation_failed(text, cx));
        }
    }

    /// The read of the log ended, `done` what it read or why it could not,
    /// `None` when it ended without an answer. The panel shows the log, or
    /// the failure's sentence in its place; then nothing runs. While the
    /// page is closed, a log's lines are not handed to it: they are
    /// dropped here, and the panel that said the log was read goes.
    fn log_ended(&mut self, done: Option<Result<DaemonLog, RemoteError>>, cx: &mut Context<Self>) {
        let Some(reading) = self.runs.reading.take() else {
            return;
        };
        let (workspace, runtime) = (&reading.workspace, &reading.runtime);
        let shown = match done {
            Some(Ok(log)) => {
                tracing::info!(workspace = %workspace, runtime = %runtime,
                    "the read of a daemon's log ended");
                Ok(log)
            }
            Some(Err(error)) => {
                tracing::info!(workspace = %workspace, runtime = %runtime,
                    "the read of a daemon's log failed: {}", logged_remote_error(&error));
                Err(remote_failure_text(
                    &reading.name,
                    &reading.destination,
                    &error,
                ))
            }
            None => {
                tracing::info!(workspace = %workspace, runtime = %runtime,
                    "the read of a daemon's log ended without an answer");
                Err(log_no_answer_text(&reading.name))
            }
        };
        let title = daemon_log_title(&reading.name);
        let busy = self.busy();
        let page_shown = self.page_shown;
        self.page.update(cx, |page, cx| {
            match shown {
                Ok(_) if !page_shown => {
                    tracing::debug!("a daemon's log was read under the closed page: not kept");
                    page.forget_log(true, cx);
                }
                shown => page.show_log(title, shown, cx),
            }
            page.set_busy(busy, cx);
        });
    }

    /// The page is closed: a daemon's log it showed goes, and its lines
    /// with it. They are kept only while they are shown.
    pub(super) fn log_hidden(&mut self, cx: &mut Context<Self>) {
        self.page.update(cx, |page, cx| page.forget_log(false, cx));
    }

    /// The root shuts down (its window closes, or the app quits) and drops
    /// its runner next, which ends an `ssh` under way. Steps under way end
    /// here, said in the log: their link's hold is forgotten, nothing is
    /// opened again, and no question is asked. What the machine then holds
    /// is what the next connect reads.
    pub(super) fn runs_end_with_the_window(&mut self) {
        self.runs.following = None;
        self.runs.held = None;
        if let Some(run) = self.runs.steps.take() {
            tracing::info!(workspace = %run.workspace, runtime = %run.runtime, kind = ?run.kind,
                "the steps ended because the window closed");
        }
    }

    /// Drops the open Workspace's shell and builds it again (a new link).
    ///
    /// As a switch does: the old shell is shut down first (its layout
    /// saved, its tabs closed on the engine, its link stopped and joined)
    /// and its notifications taken off the window; the new one says the
    /// notice of a list that is not saved. The list is not written.
    ///
    /// Nothing while steps are under way: they hold the link off, and the
    /// run's end opens the Workspace again ([`AppRoot::reconnect`]).
    pub fn reopen(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.runs.steps.is_some() {
            tracing::debug!("not opening the Workspace again: steps are under way");
            return;
        }
        let Some(workspace) = self.list.workspace(&self.open_id).cloned() else {
            tracing::debug!(workspace = %self.open_id, "not a Workspace this version opens");
            return;
        };
        // At the runtime shown; when the Workspace no longer holds it as a
        // usable one, at its first usable one, which is then the one shown.
        let Some(runtime) = workspace
            .find(&self.shown)
            .or_else(|| workspace.first_usable())
            .cloned()
        else {
            return;
        };
        tracing::info!(workspace = %workspace.id, runtime = %runtime.id, "opening the Workspace again");
        self.shown = runtime.id.clone();
        // Steps whose "Connect" row followed the shell that went follow
        // the one built here ([`AppRoot::shell_built`]).
        self.replace_shell(&workspace, &runtime, ShellGoes::OpenedAgain, window, cx);
        if let Some(notice) = self.unsaved_notice.clone() {
            say_lasting(&self.shell, notice, cx);
        }
        cx.notify();
    }

    /// The app connects again after the run of `runtime` of Workspace `workspace`: it reopens the
    /// open Workspace, at the runtime shown, when its link was held for this run, and does
    /// nothing otherwise. (A later plan restarts one runtime's link alone.)
    ///
    /// Nothing while steps are under way. The hold of the run of `runtime`
    /// of Workspace `workspace` is taken either way; a Workspace switched
    /// to meanwhile, or another runtime of it shown meanwhile, is never
    /// reopened over. While the page is shown, what
    /// had the focus keeps it: a shell takes the focus as it is built.
    pub fn reconnect(
        &mut self,
        workspace: &WorkspaceId,
        runtime: &RuntimeId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.runs.steps.is_some() {
            tracing::debug!("not connecting again: steps are under way");
            return;
        }
        let held = self
            .runs
            .held
            .take_if(|held| held.workspace == *workspace && held.runtime == *runtime);
        let Some(held) = held else {
            return;
        };
        if held.open != self.open_id {
            tracing::info!(workspace = %held.open,
                "another Workspace was opened while its link was held: not opened again");
            return;
        }
        if held.shown != self.shown {
            tracing::info!(workspace = %held.open, runtime = %held.shown,
                "another runtime was shown while its link was held: not opened again");
            return;
        }
        let focused = self.page_shown.then(|| window.focused(cx)).flatten();
        self.reopen(window, cx);
        if let Some(focused) = focused {
            focused.focus(window, cx);
        }
    }

    /// Whether the runtime the shell shows may reach the daemon at `ssh`:
    /// a run there holds this window's link off.
    fn shown_reaches(&self, ssh: &SshRuntime) -> bool {
        self.list
            .workspace(&self.open_id)
            .and_then(|open| open.find(&self.shown))
            .is_some_and(|shown| runtime_reaches(shown, ssh))
    }

    /// Whether steps under way hold the machine and folder that `runtime`
    /// may reach (S1): it is not shown meanwhile.
    pub(super) fn runtime_held_by_a_run(&self, runtime: &Runtime) -> bool {
        self.runs
            .steps
            .as_ref()
            .is_some_and(|run| runtime_reaches(runtime, &run.context.ssh))
    }
}

/// How the shell of `state` stands, for a "Connect" row that follows it,
/// and whether that is the last thing the row says: connected, with the
/// path its link took; stopped for good, with the headline of the link's
/// own sentence; else waiting, with what its link last said went wrong, if
/// anything.
///
/// What went wrong is read where the shell's banner reads it
/// ([`ShellState::current_link_error`]), so the row and the banner never
/// say two things. Of a stop's sentence the row takes its first line that
/// is not empty only, its headline ([`stop_headline`]): a row's text, and
/// its accessible name, hold no line break.
fn connect_state(state: &ShellState) -> (ConnectState, bool) {
    if state.model().connection() == Connection::Connected {
        let path = state.model().data_path().cloned();
        return (ConnectState::Connected(path), true);
    }
    match state.current_link_error() {
        Some(LinkFailure::Stopped { message, .. }) => {
            (ConnectState::Stopped(stop_headline(&message)), true)
        }
        // A daemon of another version (`LinkFailure::VersionMismatch`) is
        // said here as the link words it, not as the banner's sentence. It
        // cannot reach a row today: only a link to a runtime on this
        // computer says it, and a row exists only for a runtime on another
        // machine, whose link says an older or a newer daemon as a stop.
        failure => {
            let text = failure
                .map(|failure| failure.message().trim().to_owned())
                .filter(|text| !text.is_empty());
            (ConnectState::Waiting(text), false)
        }
    }
}

/// The headline of a stop's sentence `message`: its first line that holds
/// something, trimmed, so a message that begins with an empty line gives
/// the row its sentence all the same. Empty only for a message that says
/// nothing at all, whose row then reads failed with no text.
fn stop_headline(message: &str) -> String {
    message
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or_default()
        .to_owned()
}

/// Whether any runtime of `workspace` this version can use is on another
/// machine and may reach the daemon at `ssh`
/// ([`SshRuntime::may_be_the_same_daemon`]): whichever of them it would be
/// opened at, it is held with the run.
fn reaches(workspace: &Workspace, ssh: &SshRuntime) -> bool {
    workspace
        .usable()
        .any(|runtime| runtime_reaches(runtime, ssh))
}

/// Whether `runtime` is on another machine and may reach the daemon at
/// `ssh` ([`SshRuntime::may_be_the_same_daemon`]).
fn runtime_reaches(runtime: &Runtime, ssh: &SshRuntime) -> bool {
    matches!(&runtime.place, Place::Ssh(own) if own.may_be_the_same_daemon(ssh))
}

/// The listed runtime `runtime` of Workspace `workspace`, as a target.
fn listed(workspace: &WorkspaceId, runtime: &RuntimeId) -> CheckTarget {
    CheckTarget::Listed {
        workspace: workspace.clone(),
        runtime: runtime.clone(),
    }
}

/// `state` of the check of `target`, of the runtime shown as `name` and
/// titled `title`: in the New form, or in the page's panel.
fn show(
    page: &mut WorkspacesPage,
    target: CheckTarget,
    name: String,
    title: String,
    state: CheckState,
    cx: &mut Context<WorkspacesPage>,
) {
    match target {
        CheckTarget::New { .. } => page.show_form_check(state, cx),
        listed @ CheckTarget::Listed { .. } => page.show_check(listed, name, title, state, cx),
    }
}

/// Logs `what`, fixed words, with the listed runtime's Workspace and id.
fn said(listed: Option<&(WorkspaceId, RuntimeId)>, what: &str) {
    match listed {
        Some((workspace, runtime)) => {
            tracing::info!(workspace = %workspace, runtime = %runtime, "{what}")
        }
        None => tracing::info!("{what}, from the New form"),
    }
}
