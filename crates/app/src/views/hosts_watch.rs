//! The watch that reads each repository's host for the shell's model.
//!
//! The hosts are read when the connection becomes `Connected` (and when the watch is made
//! while it already is) and each time something they depend on may have changed: the
//! dispatcher makes [`HostsState`](crate::shell_state::HostsState) emit
//! [`HostsEvent::ReadWanted`] for an added or switched repository, a plugins load and a
//! host plugin's `plugin_updated`. A snapshot asks nothing: the `Connected` that follows it
//! reads.
//!
//! One read is out at a time, and none starts sooner than [`HOSTS_REREAD_GAP`] after the
//! last one began. An ask that comes while a read is out or the gap runs is kept as one
//! mark, so any number of them make exactly one more read. A read waits
//! [`HOSTS_READ_WAIT`], or the shell's command timeout when that is longer (the daemon's
//! reads of `origin` end within 15 seconds; the link's rereads after an event give up after 3 seconds,
//! which is why this is a watch of its own, and a command sent through the link has no
//! limit of its own but the client's 30 second read). A read that fails or is not answered
//! in time drops what the model held (`Action::RepoHostsUnknown`); it is tried again only
//! at the next ask or connect. When the connection drops, the read out is given up and
//! nothing waits.
//!
//! The app's log holds counts and codes, and nothing of a repository or its host.

use std::time::{Duration, Instant};

use gpui_kit::{Context, Subscription, Task};
use smithagents_core::hosts::RepoHost;

use crate::link::LinkError;
use crate::model::{Action, Connection};
use crate::shell_state::{ConnectionEvent, HostsEvent, ShellDispatcher, ShellServices};
use crate::views::answered;

/// How long one hosts read is waited for: the daemon's reads of `origin` end within 15 seconds.
pub const HOSTS_READ_WAIT: Duration = Duration::from_secs(20);
/// The least time between the starts of two reads.
pub const HOSTS_REREAD_GAP: Duration = Duration::from_secs(2);

/// Reads each repository's host for the shell's model; made by the shell.
pub struct HostsWatch {
    services: ShellServices,
    /// The read out; dropping it gives it up.
    task: Option<Task<()>>,
    /// The one timer that waits out the gap.
    gap: Option<Task<()>>,
    /// An ask came while a read was out or the gap ran: one more read follows.
    wanted: bool,
    last_start: Option<Instant>,
    _subscriptions: Vec<Subscription>,
}

impl HostsWatch {
    /// Watches `services.connection` and `services.hosts`, and reads at once when it is
    /// connected.
    pub(crate) fn new(services: ShellServices, cx: &mut Context<Self>) -> Self {
        let connected = services.connection.read(cx).connection() == Connection::Connected;
        let subscriptions = vec![
            cx.subscribe(
                &services.connection,
                |this, _, event: &ConnectionEvent, cx| match event {
                    ConnectionEvent::Connected => this.ask(cx),
                    ConnectionEvent::Dropped => this.give_up(),
                },
            ),
            cx.subscribe(
                &services.hosts,
                |this, _, event: &HostsEvent, cx| match event {
                    HostsEvent::ReadWanted => this.ask(cx),
                },
            ),
        ];
        let mut watch = Self {
            services,
            task: None,
            gap: None,
            wanted: false,
            last_start: None,
            _subscriptions: subscriptions,
        };
        if connected {
            watch.ask(cx);
        }
        watch
    }

    /// Reads now, or once the read out or the gap is over; nothing while not connected.
    fn ask(&mut self, cx: &mut Context<Self>) {
        if self.services.connection.read(cx).connection() != Connection::Connected {
            return;
        }
        if self.task.is_some() || self.gap.is_some() {
            self.wanted = true;
            return;
        }
        let executor = cx.background_executor();
        let wait = self.last_start.map_or(Duration::ZERO, |start| {
            (start + HOSTS_REREAD_GAP).saturating_duration_since(executor.now())
        });
        if !wait.is_zero() {
            let timer = executor.timer(wait);
            self.wanted = true;
            self.gap = Some(cx.spawn(async move |this, cx| {
                timer.await;
                let _ = this.update(cx, |this, cx| {
                    this.gap = None;
                    this.ask_if_wanted(cx);
                });
            }));
            return;
        }
        self.start(cx);
    }

    fn ask_if_wanted(&mut self, cx: &mut Context<Self>) {
        if std::mem::take(&mut self.wanted) {
            self.ask(cx);
        }
    }

    fn start(&mut self, cx: &mut Context<Self>) {
        let (read, wait) = {
            let conn = self.services.connection.read(cx);
            let Some(commands) = conn.host_commands() else {
                return;
            };
            (
                commands.repo_hosts(),
                HOSTS_READ_WAIT.max(conn.command_timeout()),
            )
        };
        let timer = cx.background_executor().timer(wait);
        self.last_start = Some(cx.background_executor().now());
        tracing::debug!("reading the repositories' hosts");
        self.task = Some(cx.spawn(async move |this, cx| {
            let answer = answered(read, timer).await;
            let _ = this.update(cx, |this, cx| {
                this.task = None;
                this.finish(answer, cx);
                this.ask_if_wanted(cx);
            });
        }));
    }

    fn finish(&mut self, answer: Option<Result<Vec<RepoHost>, LinkError>>, cx: &mut Context<Self>) {
        let action = match answer {
            Some(Ok(hosts)) => Action::RepoHostsLoaded(hosts),
            Some(Err(e)) => {
                tracing::warn!(error = %e.logged(), "cannot read the repositories' hosts");
                Action::RepoHostsUnknown
            }
            None => {
                tracing::warn!("the daemon did not answer the hosts read in time");
                Action::RepoHostsUnknown
            }
        };
        ShellDispatcher::dispatch(&self.services, action, cx);
    }

    /// The connection dropped: the read out is given up, nothing waits, and the next
    /// connect reads at once.
    fn give_up(&mut self) {
        self.task = None;
        self.gap = None;
        self.wanted = false;
        self.last_start = None;
    }
}
