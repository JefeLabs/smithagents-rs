//! The page's operations over SSH, which the root runs on its runner
//! ([`RemoteRunner`](crate::remote_runner::RemoteRunner)), one at a time:
//! "Check the machine" ([`AppRoot::run_check`]). A module of the root's own,
//! which sees its fields, so that the root's file changes in a few places.
//!
//! A work never waits on GPUI: it tells what happens through an unbounded
//! channel, which a task on GPUI's foreground drains, as the link's actions
//! are. The answer the runner gives back is not awaited: dropping it lets
//! the work run on to its end, or to the runner's drop as the root shuts
//! down, which closes the channel too. Every ending of an operation (its
//! answer, a failure, no answer at all) tells the page that nothing runs.
//!
//! What the check says is computed once, as it ends, here: it reads this
//! computer's bundle folder. The page shows what it is handed.
//!
//! The root logs a Workspace's and a runtime's id and fixed words only:
//! never a name, a destination, a folder, a line of the check or a
//! failure's sentence (a failure by [`logged_remote_error`]).

use std::collections::HashSet;
use std::time::{Duration, Instant};

use gpui_kit::{Context, Task, Window};
use smithagents_client::remote::{DaemonFound, MachineCheck, RemoteError};
use smithagents_core::daemon::DaemonVersion;
use tokio::sync::mpsc;

use super::{AppRoot, NOT_LISTED_TEXT, RUNTIME_NOT_LISTED_TEXT};
use crate::check_vm::{check_sections, check_title, CheckState, CheckTarget, ONE_OPERATION_TEXT};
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
    /// The listed runtimes whose last check found no daemon there.
    found_none: HashSet<RuntimeId>,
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
    ssh: SshRuntime,
    /// It is a runtime of the open Workspace.
    open: bool,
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
    /// whether this check found no daemon there ([`AppRoot::found_no_daemon`],
    /// which the questions before a run read).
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
        let title = check_title(&of.name);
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
            show(page, target, title, state, cx);
        });
        Ok(())
    }

    /// Whether the last check of the listed runtime `runtime` found no
    /// daemon there; one that failed found nothing.
    pub fn found_no_daemon(&self, runtime: &RuntimeId) -> bool {
        self.runs.found_none.contains(runtime)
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
                    open: false,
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
                open: *workspace == self.open_id,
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
        let (target, title) = (current.target.clone(), check_title(&current.of.name));
        let state = CheckState::Running {
            connected: true,
            since: current.since,
        };
        self.page
            .update(cx, |page, cx| show(page, target, title, state, cx));
    }

    /// The check ended, `done` what it read or why it could not, `None`
    /// when it ended without an answer. Its sections are computed here,
    /// once; then nothing runs.
    fn check_ended(
        &mut self,
        done: Option<Result<MachineCheck, RemoteError>>,
        cx: &mut Context<Self>,
    ) {
        let Some(current) = self.runs.current.take() else {
            return;
        };
        let Current { target, of, .. } = current;
        if let Some(result) = done {
            match &result {
                Ok(_) => said(of.listed.as_ref(), "the check of a machine ended"),
                Err(error) => said(
                    of.listed.as_ref(),
                    &format!(
                        "the check of a machine failed: {}",
                        logged_remote_error(error)
                    ),
                ),
            }
            if let Some((_, runtime)) = &of.listed {
                let none = matches!(&result, Ok(check) if matches!(check.check.daemon, DaemonFound::Missing));
                if none {
                    self.runs.found_none.insert(runtime.clone());
                } else {
                    self.runs.found_none.remove(runtime);
                }
            }
            let sections = check_sections(
                &of.name,
                &of.ssh,
                of.open,
                &result,
                &self.remote.bundles,
                &DaemonVersion::this_build(),
            );
            let title = check_title(&of.name);
            self.page.update(cx, |page, cx| {
                show(page, target, title, CheckState::Done(sections), cx)
            });
        } else {
            said(
                of.listed.as_ref(),
                "the check of a machine ended without an answer",
            );
        }
        let busy = self.busy();
        self.page.update(cx, |page, cx| page.set_busy(busy, cx));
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

/// `state` of the check of `target`, titled `title`: in the New form, or in
/// the page's panel.
fn show(
    page: &mut WorkspacesPage,
    target: CheckTarget,
    title: String,
    state: CheckState,
    cx: &mut Context<WorkspacesPage>,
) {
    match target {
        CheckTarget::New { .. } => page.show_form_check(state, cx),
        listed @ CheckTarget::Listed { .. } => page.show_check(listed, title, state, cx),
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
