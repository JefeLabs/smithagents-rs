//! The page's operations over SSH, which the root runs on its runner
//! ([`RemoteRunner`](crate::remote_runner::RemoteRunner)), one at a time:
//! "Check the machine" ([`AppRoot::run_check`]). A module of the root's own,
//! which sees its fields, so that the root's file changes in a few places.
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
//! The root logs a Workspace's and a runtime's id and fixed words only:
//! never a name, a destination, a folder, a line of the check or a
//! failure's sentence (a failure by [`logged_remote_error`]).

use std::collections::HashMap;
use std::time::{Duration, Instant};

use gpui_kit::{Context, Task, Window};
use smithagents_client::remote::{DaemonFound, MachineCheck, RemoteError};
use smithagents_core::daemon::DaemonVersion;
use tokio::sync::mpsc;

use super::{AppRoot, NOT_LISTED_TEXT, RUNTIME_NOT_LISTED_TEXT};
use crate::check_vm::{
    check_sections, check_title, no_answer_sections, CheckState, CheckTarget, ONE_OPERATION_TEXT,
};
use crate::link::logged_remote_error;
use crate::views::workspaces::Busy;
use crate::views::workspaces::WorkspacesPage;
use crate::workspace_vm::runtime_shown_name;
use crate::workspaces::{Place, RuntimeId, SshRuntime, WorkspaceId};

/// How often the time a check has run is drawn again.
const TICK: Duration = Duration::from_secs(1);

/// What the root keeps of the page's operations.
#[derive(Default)]
pub(super) struct Runs {
    /// The one operation under way.
    current: Option<Current>,
    /// The listed runtimes whose last check found no daemon there (no
    /// program file and nothing running), each with the place it checked.
    found_none: HashMap<RuntimeId, SshRuntime>,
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
    /// read).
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
        if self.runs.current.is_some() {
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
    /// runtime's destination, SSH port or folder changed, or while its
    /// check ran, it answers no. A check that failed, or ended without an
    /// answer, found nothing, and takes the record away.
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
        let open = of
            .listed
            .as_ref()
            .is_some_and(|(workspace, _)| *workspace == self.open_id);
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

    /// What the page disables things by, as it is now.
    fn busy(&self) -> Busy {
        Busy {
            running: self.runs.current.is_some(),
            held: Vec::new(),
            runs_elsewhere: self.store.is_read_only(),
        }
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
