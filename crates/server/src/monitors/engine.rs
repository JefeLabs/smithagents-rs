//! The monitors' engine: one task that evaluates the monitors when a sync
//! says its records changed, once a minute for what only time changes, and
//! once when the daemon starts. No client needs to be open for any of it.
//!
//! It logs a failure once when the store starts failing and says nothing
//! while it keeps failing or when nothing changed, and never a record's
//! text or a monitor's: a failure is a fixed sentence and, per monitor, its
//! id.

use std::collections::HashSet;
use std::time::Duration;

use smithagents_core::event::{Event, EventKind};
use tokio::sync::broadcast::error::{RecvError, TryRecvError};
use tokio::sync::broadcast::Receiver;
use tokio::task::JoinHandle;
use tokio::time::{interval_at, Instant, Interval, MissedTickBehavior};
use tokio_util::sync::CancellationToken;

use super::{MonitorError, MonitorService};

/// How often the minute's work runs.
const MINUTE: Duration = Duration::from_secs(60);

/// Owns the engine's task. Dropping it stops the task.
pub struct MonitorEngine {
    cancel: CancellationToken,
    task: Option<JoinHandle<()>>,
}

impl MonitorEngine {
    /// Cancels the task and waits for it to end; a panic in it is logged,
    /// never re-raised.
    pub async fn shutdown(mut self) {
        self.cancel.cancel();
        if let Some(task) = self.task.take() {
            if let Err(e) = task.await {
                if e.is_panic() {
                    tracing::error!("the monitor engine panicked");
                }
            }
        }
    }
}

impl Drop for MonitorEngine {
    fn drop(&mut self) {
        self.cancel.cancel();
        if let Some(task) = self.task.take() {
            task.abort();
        }
    }
}

impl MonitorService {
    /// Starts the engine: evaluates every enabled monitor once, then waits
    /// on the bus and the minute until `cancel` is cancelled. It follows the
    /// bus from this call on, so a sync that ends right after is not missed.
    /// Never waits itself.
    pub fn start(&self, cancel: CancellationToken) -> MonitorEngine {
        let Ok(subscription) = self.bus.subscribe(None) else {
            tracing::error!("the monitor engine could not follow the event bus");
            return MonitorEngine { cancel, task: None };
        };
        let mut tick = interval_at(Instant::now() + MINUTE, MINUTE);
        tick.set_missed_tick_behavior(MissedTickBehavior::Delay);
        let task = tokio::spawn(run(
            self.clone(),
            subscription.live,
            tick,
            cancel.child_token(),
        ));
        MonitorEngine {
            cancel,
            task: Some(task),
        }
    }
}

/// What woke the engine.
enum Wake {
    Stop,
    Minute,
    Synced(String, String),
    Lagged,
    Other,
}

/// What a pass has to look at: everything, or the resources that synced.
#[derive(Default)]
struct Dirty {
    all: bool,
    pairs: HashSet<(String, String)>,
}

impl Dirty {
    fn is_empty(&self) -> bool {
        !self.all && self.pairs.is_empty()
    }

    fn add(&mut self, wake: Wake) {
        match wake {
            Wake::Synced(plugin_id, resource) => {
                self.pairs.insert((plugin_id, resource));
            }
            Wake::Lagged => self.all = true,
            Wake::Stop | Wake::Minute | Wake::Other => {}
        }
    }

    /// Takes what events already wait, so a burst is one pass.
    fn gather(&mut self, live: &mut Receiver<Event>) {
        loop {
            match live.try_recv() {
                Ok(event) => self.add(wake_of(event)),
                Err(TryRecvError::Lagged(_)) => self.all = true,
                Err(TryRecvError::Empty | TryRecvError::Closed) => return,
            }
        }
    }
}

fn wake_of(event: Event) -> Wake {
    match event.kind {
        EventKind::ResourceSynced {
            plugin_id,
            resource,
            ..
        } => Wake::Synced(plugin_id, resource),
        _ => Wake::Other,
    }
}

/// Waits for the next thing to do; a stop wins over everything else.
///
/// There is no arm for a call's change (no `Notify`): every call evaluates
/// its own monitor before it answers, and the dirty set is made here from
/// the bus alone, so such an arm would have nothing to do.
async fn next_wake(
    cancel: &CancellationToken,
    live: &mut Receiver<Event>,
    tick: &mut Interval,
) -> Wake {
    tokio::select! {
        biased;
        () = cancel.cancelled() => Wake::Stop,
        heard = live.recv() => match heard {
            Ok(event) => wake_of(event),
            Err(RecvError::Lagged(_)) => Wake::Lagged,
            Err(RecvError::Closed) => Wake::Stop,
        },
        _ = tick.tick() => Wake::Minute,
    }
}

/// Whether the store is failing now, so a failure is logged once.
#[derive(Default)]
struct Health {
    failing: bool,
}

impl Health {
    fn note(&mut self, result: Result<(), MonitorError>) {
        match (result, self.failing) {
            (Err(_), false) => {
                self.failing = true;
                tracing::warn!("the monitors could not be read from the store");
            }
            (Ok(()), true) => {
                self.failing = false;
                tracing::info!("the monitors can be read from the store again");
            }
            _ => {}
        }
    }
}

/// The engine's task.
async fn run(
    service: MonitorService,
    mut live: Receiver<Event>,
    mut tick: Interval,
    cancel: CancellationToken,
) {
    let mut health = Health::default();
    health.note(service.evaluate_enabled(None).await);
    loop {
        match next_wake(&cancel, &mut live, &mut tick).await {
            Wake::Stop => return,
            Wake::Minute => health.note(service.minute().await),
            wake => {
                let mut dirty = Dirty::default();
                dirty.add(wake);
                dirty.gather(&mut live);
                if !dirty.is_empty() {
                    health.note(pass(&service, &dirty).await);
                }
            }
        }
    }
}

/// Evaluates each enabled monitor that watches what `dirty` names.
async fn pass(service: &MonitorService, dirty: &Dirty) -> Result<(), MonitorError> {
    if dirty.all {
        service.evaluate_enabled(None).await
    } else {
        service.evaluate_enabled(Some(&dirty.pairs)).await
    }
}
