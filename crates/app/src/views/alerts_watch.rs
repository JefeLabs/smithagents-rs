//! The watch that reads the monitors and the open alerts of the daemon the
//! shell is connected to, for the shell's model.
//!
//! When the model's connection becomes `Connected` (and when the watch is
//! made while it already is), the watch reads: the monitors and the first
//! page of open alerts at once, each given up after the command timeout,
//! then a second page when the first was full. A second page that is full
//! too is the cut: the model holds what was read and says it is capped. Both
//! answered, the model is given them (`Action::MonitorsLoaded`); either
//! refused or silent, the model drops what it holds (`Action::MonitorsUnknown`)
//! and the watch says why. A failed read is not tried again by itself: a
//! connect, a `monitor_updated` or [`AlertsWatch::read_again`] reads again.
//!
//! The model asks to be read again when an event may have left its lists
//! wrong ([`MonitorsModel::reread_wanted`](crate::monitors::MonitorsModel::reread_wanted)).
//! The watch then reads once more, but only while connected, never while a
//! read is out, and no sooner than [`REREAD_GAP`] after the last read began,
//! so a pass of the daemon that updates every monitor is read once. An event
//! that arrives while a read is out leaves the mark set, so exactly one more
//! read follows it. When the connection drops, the reads in flight are given
//! up and the watch is idle; what the model holds stays until the next
//! connect's read.
//!
//! The watch asks the daemon through the monitor commands only (the monitors
//! and the open alerts), never for a plugin's listing of its resources.
//!
//! The watch also tells what the model holds as news (a live, not muted
//! `alert_raised` seen while the lists are known). The one counter: only a
//! tell moves `told` (the last serial told) to the model's last serial; a
//! load never does, since a re-read's answer can land before the tell window
//! ends and would swallow a live raise. The one other mover is a forget: the
//! observer sets `told` to the last serial whenever the lists are unknown, so
//! the next burst never counts what was dropped. On the first untold news one
//! timer ([`TELL_WINDOW`]) starts, so a burst the link split across
//! dispatches is one line and one count; when it fires, the burst's total is
//! the last serial minus `told`, the status bar gets one line (never over a
//! standing error) and the notifier the first few notices and a count.
//!
//! The app's log holds counts and a refusal's status and code, and nothing
//! of a monitor or an alert.

use std::rc::Rc;
use std::time::{Duration, Instant};

use futures::future::{join, LocalBoxFuture};
use gpui_kit::{AsyncApp, Context, Subscription, Task, WeakEntity};
use smithagents_core::ids::AlertId;
use smithagents_core::monitor::{Alert, Monitor};

use crate::alert_notice_vm::{notice_of, os_notices, status_line, AlertNotice, MAX_OS_NOTICES};
use crate::link::LinkError;
use crate::model::{Action, Connection};
use crate::notifier::Notifier;
use crate::shell_state::{ConnectionEvent, ShellDispatcher, ShellServices};
use crate::tools_vm::{shown_text, MAX_SHOWN_MESSAGE_CHARS};
use crate::view_models::{command_error_text, StatusKind, StatusMessage, DAEMON_SILENT_TEXT};
use crate::views::answered;

/// The least time between the starts of two reads: a pass of the daemon that updates every monitor reads once.
pub const REREAD_GAP: Duration = Duration::from_secs(2);
/// How long the first untold news waits for the rest of its burst.
pub const TELL_WINDOW: Duration = Duration::from_millis(250);
/// How many open alerts one page asks for, and how many pages are read.
pub const ALERTS_PAGE: u32 = 500;
pub const ALERTS_PAGES: usize = 2;

/// Where the last read of the monitors and alerts stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AlertsRead {
    /// None is in flight, and the last one did not fail (or the connection
    /// dropped since).
    Idle,
    Reading,
    /// The last one was refused or got no answer; the reason as a person
    /// reads it.
    Failed(String),
}

/// One command's answer: the value, or why not; `None` when none came in time.
type Answer<T> = Option<Result<T, LinkError>>;

/// The open alerts of every page read, and whether the last page allowed was full.
type Pages = (Answer<Vec<Alert>>, bool);

/// A command ready to send, with the timer that gives it up.
type Sent<T> = (LocalBoxFuture<'static, Result<T, LinkError>>, Task<()>);

/// Reads the monitors and open alerts of the shell's model; made by the shell.
pub struct AlertsWatch {
    services: ShellServices,
    read: AlertsRead,
    task: Option<Task<()>>,
    /// The one timer that waits out [`REREAD_GAP`].
    gap: Option<Task<()>>,
    last_start: Option<Instant>,
    notifier: Rc<dyn Notifier>,
    /// The model's last serial at the last tell or forget.
    told: u64,
    /// The one timer that waits out [`TELL_WINDOW`].
    tell_timer: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

impl AlertsWatch {
    /// Watches `services.connection` and `services.plugins`, and reads at
    /// once when it is connected. A raised alert is told to the status bar
    /// and, through `notifier`, to the operating system.
    pub(crate) fn new(
        services: ShellServices,
        notifier: Rc<dyn Notifier>,
        cx: &mut Context<Self>,
    ) -> Self {
        let connected = services.connection.read(cx).connection() == Connection::Connected;
        let told = services.plugins.read(cx).monitors().last_serial();
        let subscriptions = vec![
            cx.subscribe(
                &services.connection,
                |this, _, event: &ConnectionEvent, cx| match event {
                    ConnectionEvent::Connected => this.read_again(cx),
                    ConnectionEvent::Dropped => this.on_connection_dropped(cx),
                },
            ),
            cx.observe(&services.plugins, |this, _, cx| {
                this.watch_news(cx);
                this.wake(cx);
            }),
        ];
        let mut watch = Self {
            services,
            read: AlertsRead::Idle,
            task: None,
            gap: None,
            last_start: None,
            notifier,
            told,
            tell_timer: None,
            _subscriptions: subscriptions,
        };
        if connected {
            watch.read_again(cx);
        }
        watch
    }

    /// Where the last read stands; `Failed` carries the reason as a person reads it.
    pub fn read(&self) -> &AlertsRead {
        &self.read
    }

    /// Reads now (a person's `Try again`): does nothing while a read is out,
    /// not connected, or with no commands.
    pub fn read_again(&mut self, cx: &mut Context<Self>) {
        if self.read == AlertsRead::Reading {
            return;
        }
        let (monitors, first, timeout) = {
            let conn = self.services.connection.read(cx);
            if conn.connection() != Connection::Connected {
                return;
            }
            let Some(commands) = conn.monitor_commands() else {
                return;
            };
            (
                commands.monitors(),
                commands.open_alerts(None, ALERTS_PAGE),
                conn.command_timeout(),
            )
        };
        let (monitors_timer, first_timer) = {
            let executor = cx.background_executor();
            (executor.timer(timeout), executor.timer(timeout))
        };
        self.gap = None;
        self.last_start = Some(cx.background_executor().now());
        self.read = AlertsRead::Reading;
        ShellDispatcher::dispatch(&self.services, Action::MonitorsReadStarted, cx);
        tracing::debug!("reading the monitors and the open alerts");
        self.task = Some(cx.spawn(async move |this, cx| {
            let (monitors, first) = join(
                answered(monitors, monitors_timer),
                answered(first, first_timer),
            )
            .await;
            let alerts = Self::more_pages(&this, cx, first).await;
            let _ = this.update(cx, |this, cx| this.answered(monitors, alerts, cx));
        }));
        cx.notify();
    }

    /// Follows the model's news: a forget (the lists unknown) drops what is
    /// untold, and untold news starts the one timer that tells it.
    fn watch_news(&mut self, cx: &mut Context<Self>) {
        let (known, last) = {
            let monitors = self.services.plugins.read(cx).monitors();
            (monitors.known(), monitors.last_serial())
        };
        if !known {
            self.told = last;
            return;
        }
        if last > self.told && self.tell_timer.is_none() {
            let timer = cx.background_executor().timer(TELL_WINDOW);
            self.tell_timer = Some(cx.spawn(async move |this, cx| {
                timer.await;
                let _ = this.update(cx, |this, cx| {
                    this.tell_timer = None;
                    this.tell_news(cx);
                });
            }));
        }
    }

    /// Tells everything above the last serial told, in one go: the status
    /// line (never over a standing error) and the notifications. Tells
    /// nothing while the lists are not known.
    pub(crate) fn tell_news(&mut self, cx: &mut Context<Self>) {
        let (notices, total, last, told_alerts) = {
            let monitors = self.services.plugins.read(cx).monitors();
            if !monitors.known() {
                return;
            }
            let last = monitors.last_serial();
            let held: Vec<_> = monitors
                .news()
                .iter()
                .filter(|news| news.serial > self.told)
                .collect();
            let muted = held.iter().filter(|news| news.alert.muted).count() as u64;
            let notices: Vec<AlertNotice> = held
                .iter()
                .filter(|news| !news.alert.muted)
                .map(|news| notice_of(&news.alert, monitors.monitor(&news.alert.monitor_id)))
                .collect();
            let total = (last - self.told.min(last)).saturating_sub(muted);
            // The ids and levels of the ones posted: all the log may say.
            let told_alerts: Vec<_> = held
                .iter()
                .filter(|news| !news.alert.muted)
                .take(MAX_OS_NOTICES)
                .map(|news| (news.alert.id, news.alert.level))
                .collect();
            (notices, total, last, told_alerts)
        };
        self.told = last;
        let Some(line) = status_line(&notices, total) else {
            return;
        };
        tracing::debug!(total, posted = notices.len(), "raised alerts told");
        for (id, level) in told_alerts {
            tracing::debug!(alert = %id, level = ?level, "alert told");
        }
        let standing_error = self
            .services
            .chrome
            .read(cx)
            .status()
            .is_some_and(|status| status.kind == StatusKind::Error);
        if !standing_error {
            self.services.chrome.update(cx, |chrome, cx| {
                chrome.set_status(StatusMessage::info(line), false, cx);
            });
        }
        for notice in os_notices(&notices, total) {
            self.notifier.notify(notice, cx);
        }
    }

    /// Reads again when the model asks and nothing stands in the way: the
    /// connection is up, no read is out, and [`REREAD_GAP`] has passed since
    /// the last one began (else one timer waits it out).
    fn wake(&mut self, cx: &mut Context<Self>) {
        if self.read == AlertsRead::Reading || self.gap.is_some() {
            return;
        }
        if !self.services.plugins.read(cx).monitors().reread_wanted() {
            return;
        }
        let ready = {
            let conn = self.services.connection.read(cx);
            conn.connection() == Connection::Connected && conn.monitor_commands().is_some()
        };
        if !ready {
            return;
        }
        let executor = cx.background_executor();
        let wait = self.last_start.map_or(Duration::ZERO, |start| {
            (start + REREAD_GAP).saturating_duration_since(executor.now())
        });
        if wait.is_zero() {
            self.read_again(cx);
            return;
        }
        let timer = executor.timer(wait);
        self.gap = Some(cx.spawn(async move |this, cx| {
            timer.await;
            let _ = this.update(cx, |this, cx| {
                this.gap = None;
                this.wake(cx);
            });
        }));
    }

    /// The command for the page of open alerts after `last`, with its
    /// timer; `None` when the connection went away meanwhile.
    fn page_after(&self, last: AlertId, cx: &mut Context<Self>) -> Option<Sent<Vec<Alert>>> {
        let conn = self.services.connection.read(cx);
        if conn.connection() != Connection::Connected {
            return None;
        }
        let command = conn
            .monitor_commands()?
            .open_alerts(Some(last), ALERTS_PAGE);
        let timer = cx.background_executor().timer(conn.command_timeout());
        Some((command, timer))
    }

    /// The open alerts of every page: `first`, and while the last page read
    /// is full and fewer than [`ALERTS_PAGES`] were read, the page after it.
    /// A full last page allowed is the cut. A page refused or unanswered is
    /// the answer of them all.
    async fn more_pages(
        this: &WeakEntity<Self>,
        cx: &mut AsyncApp,
        first: Answer<Vec<Alert>>,
    ) -> Pages {
        let Some(Ok(mut alerts)) = first else {
            return (first, false);
        };
        let mut page_len = alerts.len();
        for pages in 1..=ALERTS_PAGES {
            let Some(last) = alerts.last().map(|alert| alert.id) else {
                break;
            };
            if page_len < ALERTS_PAGE as usize {
                break;
            }
            if pages == ALERTS_PAGES {
                return (Some(Ok(alerts)), true);
            }
            let sent = this
                .update(cx, |this, cx| this.page_after(last, cx))
                .ok()
                .flatten();
            let Some((command, timer)) = sent else {
                return (Some(Err(LinkError::NotConnected)), false);
            };
            match answered(command, timer).await {
                Some(Ok(page)) => {
                    page_len = page.len();
                    alerts.extend(page);
                }
                Some(Err(error)) => return (Some(Err(error)), false),
                None => return (None, false),
            }
        }
        (Some(Ok(alerts)), false)
    }

    /// Gives every read up when the connection drops.
    fn on_connection_dropped(&mut self, cx: &mut Context<Self>) {
        if self.task.is_some() {
            tracing::debug!("the connection dropped while the monitors were being read");
        }
        self.task = None;
        self.gap = None;
        self.read = AlertsRead::Idle;
        cx.notify();
    }

    /// The read is over: loads the lists, or drops them and says why. Then
    /// reads again if events asked for it meanwhile.
    fn answered(
        &mut self,
        monitors: Answer<Vec<Monitor>>,
        (alerts, capped): Pages,
        cx: &mut Context<Self>,
    ) {
        self.task = None;
        match (monitors, alerts) {
            (Some(Ok(monitors)), Some(Ok(alerts))) => {
                tracing::debug!(
                    monitors = monitors.len(),
                    alerts = alerts.len(),
                    capped,
                    "alerts read"
                );
                self.read = AlertsRead::Idle;
                ShellDispatcher::dispatch(
                    &self.services,
                    Action::MonitorsLoaded {
                        monitors,
                        alerts,
                        capped,
                    },
                    cx,
                );
            }
            (monitors, alerts) => {
                self.read = AlertsRead::Failed(failure_text(monitors, alerts));
                ShellDispatcher::dispatch(&self.services, Action::MonitorsUnknown, cx);
            }
        }
        cx.notify();
        self.wake(cx);
    }
}

/// Why a read failed, as a person reads it: the first refusal, else that the
/// daemon did not answer.
fn failure_text(monitors: Answer<Vec<Monitor>>, alerts: Answer<Vec<Alert>>) -> String {
    let refused = [monitors.and_then(Result::err), alerts.and_then(Result::err)]
        .into_iter()
        .flatten()
        .next();
    match refused {
        Some(error) => reason_text(&error),
        None => {
            tracing::warn!("the daemon did not answer a read of the monitors or alerts in time");
            DAEMON_SILENT_TEXT.to_owned()
        }
    }
}

/// A refusal as a person reads it, logged by its status and code only: the
/// daemon's message can quote what a monitor or an alert is about.
fn reason_text(error: &LinkError) -> String {
    tracing::warn!(error = %error.logged(), "the monitors or alerts could not be read");
    shown_text(&command_error_text(error), MAX_SHOWN_MESSAGE_CHARS)
}
