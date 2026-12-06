//! The limits monitor: it samples the machine through the probe, reads the
//! usage and the plan's readings from the store, asks the rules what holds,
//! answers the queue's gate and publishes `limits_updated`.
//!
//! The event says that something changed which is more than the machine's
//! numbers moving: the holds (whatever the numbers inside them), the plan's
//! readings shown, the usage of the day or the week, the limits, or an
//! intent's start. The numbers move at every sample, so they alone publish
//! nothing, and neither does the first status after a start, which is kept
//! to compare with. A client that shows the machine's current numbers reads
//! the status route, `GET /v1/limits`.
//!
//! A hold can end while nobody does anything (a new day starts, the plan's
//! reset time comes, the minute of spacing passes), so the queue's scheduler
//! tells the monitor after each pass how many intents a limit kept waiting,
//! and while there are any the monitor wakes the scheduler after every
//! sample. The daemon samples in the background
//! ([`LimitsMonitor::spawn_sampler`]), every [`SAMPLE_EVERY`].
//!
//! A sample replaces the readings when it ends, so the status and the gate
//! never wait for a sample in progress. A disk that does not answer is given
//! up on, and is not read again until that read ends: a read of a dead
//! network volume blocks in the kernel for good, and each would keep a
//! thread.

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::iter;
use std::panic::AssertUnwindSafe;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use chrono::{DateTime, NaiveDate, TimeDelta, Utc};
use futures::FutureExt;
use smithagents_core::agent::AgentProgram;
use smithagents_core::event::EventKind;
use smithagents_core::ids::{AgentId, IntentId, RepoId};
use smithagents_core::limits::{
    DiskReading, DiskStatus, Hold, LimitsStatus, MachineStatus, MemoryReading, PeriodUsage,
    PlanWindow, RateLimitReading, TurnUsage, UsageStatus,
};
use tokio::task::JoinHandle;
use tokio::time::MissedTickBehavior;
use tracing::{debug, error, info, warn};

use super::rules::{self, Cadence, CpuWindow, Inputs, Readings};
use super::{day_of, week_of, MachineProbe, Period, StartGate, WallClock};
use crate::events::EventBus;
use crate::lifecycle::panic_detail;
use crate::queue::Kicker;
use crate::store::{RunKind, RunUsageRow, Store, StoreError};

/// How long a disk read may take before it is given up on.
pub const DISK_TIMEOUT: Duration = Duration::from_secs(2);
/// How often the background sampler samples CPU and memory; the disks are
/// read on its first sample and then every [`DISKS_EVERY`]-th.
///
/// [`DISKS_EVERY`]: super::rules::DISKS_EVERY
pub const SAMPLE_EVERY: Duration = Duration::from_secs(5);
/// Retention horizon for `run_usage` rows pruned at startup and local-day rollover.
pub const RUN_USAGE_RETENTION: TimeDelta = TimeDelta::days(30);

/// Watches the machine, the usage and the plan, and says what holds the
/// queue. Clones share one monitor.
#[derive(Clone)]
pub struct LimitsMonitor {
    inner: Arc<Inner>,
    disk_timeout: Duration,
}

struct Inner {
    store: Store,
    bus: EventBus,
    /// The daemon's home: its disk under the floor holds every intent.
    home: PathBuf,
    probe: Arc<dyn MachineProbe>,
    clock: Arc<dyn WallClock>,
    /// One sample at a time.
    sampling: tokio::sync::Mutex<()>,
    /// One status built and published at a time, so the last published is
    /// the newest.
    publishing: tokio::sync::Mutex<()>,
    machine: Mutex<Machine>,
    /// Whether a sample has ended; until one has, the sampler takes its
    /// first at once.
    sampled: AtomicBool,
    starts: Mutex<Starts>,
    /// What the next status built is compared with.
    last: Mutex<Last>,
    /// Whether the status could not be built at its last try, so a run of
    /// failures is logged once.
    unbuilt: AtomicBool,
    /// Whether the repositories could not be listed at the last reading of
    /// the disks, so a run of failures is logged once.
    unlisted: AtomicBool,
    /// The kinds of the holds last logged.
    held_by: Mutex<Vec<&'static str>>,
    /// The disks (`None`: the home's) whose last read has not ended, given
    /// up on or not.
    reading: Arc<Mutex<HashSet<Option<RepoId>>>>,
    /// Wakes the queue's scheduler, when connected.
    kicker: Option<Kicker>,
    /// The intents the scheduler's last pass found a limit keeping waiting.
    waiting: AtomicUsize,
    /// Cached day/week usage sums, valid while `(usage_generation, day_period, week_period)` match.
    usage_cache: Mutex<Option<CachedUsage>>,
    /// Local calendar date of the most recent `run_usage` retention prune.
    last_pruned_day: Mutex<Option<NaiveDate>>,
    /// Number of times `status()` queried SQLite for `usage_between` (for tests).
    #[cfg(any(test, feature = "test-util"))]
    usage_db_reads: AtomicUsize,
}

#[derive(Clone)]
struct CachedUsage {
    generation: u64,
    day_period: Period,
    week_period: Period,
    day: PeriodUsage,
    week: PeriodUsage,
}

/// The machine as last sampled.
#[derive(Default)]
struct Machine {
    cpu: CpuWindow,
    memory: Option<MemoryReading>,
    /// The latest reading of the home's disk (`None`) and of each
    /// repository's.
    disks: HashMap<Option<RepoId>, Option<DiskReading>>,
    /// Whether each reading can be taken, to log each change once.
    availability: HashMap<Measure, Availability>,
}

/// When the monitor and the last intent's agent started.
struct Starts {
    monitor: DateTime<Utc>,
    last: Option<DateTime<Utc>>,
}

/// What the next status built is compared with, to publish it or not.
#[derive(Default)]
enum Last {
    /// None built yet: the first is kept, not published.
    #[default]
    Nothing,
    /// The status last published, or the first one built.
    Kept(Box<LimitsStatus>),
    /// A status to publish at once could not be built: the next one built
    /// is published.
    Owed,
}

impl LimitsMonitor {
    /// A monitor that has taken no sample yet: every reading is not
    /// available until the first.
    pub fn new(
        store: Store,
        bus: EventBus,
        home: PathBuf,
        probe: Arc<dyn MachineProbe>,
        clock: Arc<dyn WallClock>,
        kicker: Option<Kicker>,
    ) -> Self {
        let started = clock.now();
        Self {
            inner: Arc::new(Inner {
                store,
                bus,
                home,
                probe,
                clock,
                sampling: tokio::sync::Mutex::new(()),
                publishing: tokio::sync::Mutex::new(()),
                machine: Mutex::default(),
                sampled: AtomicBool::new(false),
                starts: Mutex::new(Starts {
                    monitor: started,
                    last: None,
                }),
                last: Mutex::default(),
                unbuilt: AtomicBool::new(false),
                unlisted: AtomicBool::new(false),
                held_by: Mutex::default(),
                reading: Arc::default(),
                kicker,
                waiting: AtomicUsize::new(0),
                usage_cache: Mutex::default(),
                last_pruned_day: Mutex::default(),
                #[cfg(any(test, feature = "test-util"))]
                usage_db_reads: AtomicUsize::new(0),
            }),
            disk_timeout: DISK_TIMEOUT,
        }
    }

    /// How long a disk read may take before it is given up on (default 2 s).
    /// It applies to the handle returned and the clones taken from it; a
    /// clone taken before the call keeps the timeout it had.
    pub fn with_disk_timeout(self, timeout: Duration) -> Self {
        Self {
            disk_timeout: timeout,
            ..self
        }
    }

    /// Takes one sample now (CPU, memory and every disk) and returns once the
    /// status reflects it. While a limit keeps intents waiting
    /// ([`Self::waiting`]), it then wakes the queue's scheduler, which starts
    /// those the sample let go.
    pub async fn sample_now(&self) {
        self.sample(true).await;
    }

    /// Deletes `run_usage` rows older than [`RUN_USAGE_RETENTION`] before now.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] if deleting from the store fails.
    pub async fn prune_old_usage(&self) -> Result<u64, StoreError> {
        let now = self.inner.clock.now();
        let today = self.inner.clock.local_date(now);
        let cutoff = now - RUN_USAGE_RETENTION;
        let deleted = self.inner.store.prune_run_usage_before(cutoff).await?;
        *lock(&self.inner.last_pruned_day) = Some(today);
        Ok(deleted)
    }

    async fn prune_on_day_rollover(&self, now: DateTime<Utc>) {
        let today = self.inner.clock.local_date(now);
        let due = lock(&self.inner.last_pruned_day).is_none_or(|d| d != today);
        if !due {
            return;
        }
        let cutoff = now - RUN_USAGE_RETENTION;
        match self.inner.store.prune_run_usage_before(cutoff).await {
            Ok(deleted) => {
                *lock(&self.inner.last_pruned_day) = Some(today);
                if deleted > 0 {
                    debug!(deleted, "pruned old run_usage rows");
                }
            }
            Err(e) => {
                warn!("pruning old run_usage rows failed: {e}");
            }
        }
    }

    /// The daemon's sample at start, before the queue's first pass. While a
    /// limit is on (or the limits cannot be read) it is taken and waited
    /// for: the gate answers from the last sample, and before the first a
    /// memory or disk floor holds nothing. With every limit off nothing is
    /// decided on it, so the start does not wait for it, a disk that hangs
    /// included: none is taken here, and [`Self::spawn_sampler`] takes the
    /// first at once.
    pub async fn sample_at_start(&self) {
        let now = self.inner.clock.now();
        self.prune_on_day_rollover(now).await;
        match self.inner.store.agent_defaults().await {
            Ok(defaults) if defaults.limits.is_off() => {}
            _ => self.sample_now().await,
        }
    }

    /// Takes the sampler's next sample: CPU and memory, and the disks when
    /// `cadence` says they are due (the others keep their last readings);
    /// then, as [`Self::sample_now`], wakes the scheduler while a limit keeps
    /// intents waiting. [`Self::spawn_sampler`] takes one every
    /// [`SAMPLE_EVERY`].
    pub async fn sample_next(&self, cadence: &mut Cadence) {
        self.sample(cadence.disks_due()).await;
    }

    /// The one way a sample is taken. The wake is here, so a hold that ends
    /// by the clock (a new day, the plan's reset time, the minute of
    /// spacing) lets its intents go within one sample, whether that sample
    /// reads the disks or not.
    async fn sample(&self, disks: bool) {
        let _one = self.inner.sampling.lock().await;
        let at = self.inner.clock.now();
        self.prune_on_day_rollover(at).await;
        let (cpu, memory) = self.read_cpu_and_memory().await;
        let disks = if disks {
            self.read_disks().await
        } else {
            Vec::new()
        };
        lock(&self.inner.machine).keep(at, cpu, memory, disks);
        self.inner.sampled.store(true, Ordering::SeqCst);
        self.publish(false).await;
        if self.waiting() > 0 {
            self.kick_queue();
        }
    }

    /// Samples in the background for as long as the handle lives: every
    /// [`SAMPLE_EVERY`] through [`Self::sample_next`], the first one period
    /// from now, or at once when the monitor has taken no sample yet. A tick
    /// missed while a sample ran long is skipped, never made up. A sample
    /// that panics is logged, and the next one runs.
    pub fn spawn_sampler(&self) -> SamplerHandle {
        let monitor = self.clone();
        let now = tokio::time::Instant::now();
        let first = if self.inner.sampled.load(Ordering::SeqCst) {
            now + SAMPLE_EVERY
        } else {
            now
        };
        let task = tokio::spawn(async move {
            let mut every = tokio::time::interval_at(first, SAMPLE_EVERY);
            every.set_missed_tick_behavior(MissedTickBehavior::Skip);
            let mut cadence = Cadence::default();
            loop {
                every.tick().await;
                let sample = AssertUnwindSafe(monitor.sample_next(&mut cadence));
                if let Err(panic) = sample.catch_unwind().await {
                    error!(
                        "a sample of the machine panicked: {}",
                        panic_detail(&*panic)
                    );
                }
            }
        });
        SamplerHandle { task: Some(task) }
    }

    /// The scheduler's count after a pass (`Startable::waiting`): of the
    /// intents that would have started with no limit set, how many did not.
    pub fn set_waiting(&self, intents: usize) {
        self.inner.waiting.store(intents, Ordering::SeqCst);
    }

    /// The scheduler's pass failed, so the count it would have set is not
    /// known. While a limit is on, or the limits cannot be read, at least one
    /// intent counts as waiting: a local daemon does not exit as idle with
    /// intents a limit may hold, and the next sample runs the pass again.
    /// With every limit off, none does, as before there were limits.
    pub async fn pass_failed(&self) {
        match self.inner.store.agent_defaults().await {
            Ok(defaults) if defaults.limits.is_off() => self.set_waiting(0),
            _ => {
                self.inner.waiting.fetch_max(1, Ordering::SeqCst);
            }
        }
    }

    /// The count of the scheduler's last pass ([`Self::set_waiting`]), at
    /// least 1 after a failed pass unless every limit is off
    /// ([`Self::pass_failed`]); 0 before the first. A local daemon counts it
    /// as running, so it does not exit as idle while a limit holds intents.
    pub fn waiting(&self) -> usize {
        self.inner.waiting.load(Ordering::SeqCst)
    }

    fn kick_queue(&self) {
        if let Some(kicker) = self.inner.kicker.as_ref() {
            kicker.kick();
        }
    }

    /// What the monitor knows now, holds included.
    pub async fn status(&self) -> Result<LimitsStatus, StoreError> {
        let inner = &self.inner;
        let now = inner.clock.now();
        let limits = inner.store.agent_defaults().await?.limits;
        let (day_period, week_period) = (day_of(&*inner.clock, now), week_of(&*inner.clock, now));
        let gen = inner.store.usage_generation();
        let cached = lock(&inner.usage_cache)
            .as_ref()
            .filter(|c| {
                c.generation == gen && c.day_period == day_period && c.week_period == week_period
            })
            .map(|c| (c.day.clone(), c.week.clone()));
        let (day, week) = match cached {
            Some(pair) => pair,
            None => {
                #[cfg(any(test, feature = "test-util"))]
                inner.usage_db_reads.fetch_add(1, Ordering::Relaxed);
                let day = inner
                    .store
                    .usage_between(day_period.from, day_period.to)
                    .await?;
                let week = inner
                    .store
                    .usage_between(week_period.from, week_period.to)
                    .await?;
                let mut cache = lock(&inner.usage_cache);
                if cache.as_ref().is_none_or(|c| c.generation <= gen) {
                    *cache = Some(CachedUsage {
                        generation: gen,
                        day_period,
                        week_period,
                        day: day.clone(),
                        week: week.clone(),
                    });
                }
                (day, week)
            }
        };
        let plan = inner.store.plan_windows().await?;
        let repos = inner.store.list_repos().await?;

        let (cpu_mean, memory, home_disk, repo_disks) = {
            let machine = lock(&inner.machine);
            let repo_disks: Vec<_> = repos
                .iter()
                .map(|repo| (repo.id, machine.disk(Some(repo.id))))
                .collect();
            (
                machine.cpu.mean(now),
                machine.memory,
                machine.disk(None),
                repo_disks,
            )
        };
        let (last_start, started_at) = self.starts(now);
        let holds = rules::holds(&Inputs {
            now,
            limits: &limits,
            machine: Readings {
                cpu_mean,
                memory,
                home_disk,
                repo_disks: &repo_disks,
            },
            plan: &plan,
            day: &day,
            week: &week,
            last_start,
            started_at,
        });
        let disks = iter::once(disk_status(None, home_disk))
            .chain(
                repo_disks
                    .iter()
                    .map(|&(id, reading)| disk_status(Some(id), reading)),
            )
            .collect();
        Ok(LimitsStatus {
            at: now,
            machine: MachineStatus {
                cpu_percent: cpu_mean,
                memory,
                disks,
            },
            usage: UsageStatus { day, week },
            plan: rules::shown_plan(&plan, now),
            holds,
        })
    }

    /// What may start now: the holds of [`Self::status`], split.
    pub async fn gate(&self) -> Result<StartGate, StoreError> {
        Ok(rules::split(&self.status().await?.holds))
    }

    /// An intent's agent was started now: spacing counts from here. Publishes at once.
    pub async fn note_start(&self) {
        let now = self.inner.clock.now();
        lock(&self.inner.starts).last = Some(now);
        self.publish(true).await;
    }

    /// The limits changed: publishes the status at once.
    pub async fn refresh(&self) {
        self.publish(true).await;
    }

    /// Saves a turn's usage, stamped with the monitor's clock.
    ///
    /// # Errors
    ///
    /// Returns the store's error when the row cannot be written.
    pub async fn record_turn(
        &self,
        program: AgentProgram,
        agent_id: AgentId,
        intent_id: Option<IntentId>,
        usage: &TurnUsage,
    ) -> Result<(), StoreError> {
        self.record_run(program, RunKind::Turn, Some(agent_id), intent_id, usage)
            .await
    }

    /// Saves a polish pass's usage, stamped with the monitor's clock.
    ///
    /// # Errors
    ///
    /// Returns the store's error when the row cannot be written.
    pub async fn record_polish(
        &self,
        program: AgentProgram,
        intent_id: IntentId,
        usage: &TurnUsage,
    ) -> Result<(), StoreError> {
        self.record_run(program, RunKind::Polish, None, Some(intent_id), usage)
            .await
    }

    /// Saves the reading as its program's window's newest, `seen_at` the clock's now.
    ///
    /// # Errors
    ///
    /// Returns the store's error when the row cannot be written.
    pub async fn record_plan(
        &self,
        program: AgentProgram,
        reading: &RateLimitReading,
    ) -> Result<(), StoreError> {
        self.inner
            .store
            .save_plan_window(&PlanWindow {
                program,
                window: reading.window.clone(),
                status: reading.status,
                utilization: reading.utilization,
                resets_at: reading.resets_at,
                seen_at: self.inner.clock.now(),
            })
            .await
    }

    async fn record_run(
        &self,
        program: AgentProgram,
        kind: RunKind,
        agent_id: Option<AgentId>,
        intent_id: Option<IntentId>,
        usage: &TurnUsage,
    ) -> Result<(), StoreError> {
        self.inner
            .store
            .insert_run_usage(&RunUsageRow {
                program,
                kind,
                agent_id,
                intent_id,
                ended_at: self.inner.clock.now(),
                usage: *usage,
            })
            .await
    }

    /// The last start and the monitor's own, never later than `now`. A clock
    /// that stepped back brings them back to it for good, so starts are
    /// spaced a minute from now at most, not for as long as the step.
    fn starts(&self, now: DateTime<Utc>) -> (Option<DateTime<Utc>>, DateTime<Utc>) {
        let mut starts = lock(&self.inner.starts);
        starts.monitor = starts.monitor.min(now);
        starts.last = starts.last.map(|last| last.min(now));
        (starts.last, starts.monitor)
    }

    /// CPU and memory, read together on a blocking thread. A read that
    /// panics is none of either.
    async fn read_cpu_and_memory(&self) -> (Option<f32>, Option<MemoryReading>) {
        let probe = Arc::clone(&self.inner.probe);
        tokio::task::spawn_blocking(move || (probe.cpu_percent(), probe.memory()))
            .await
            .unwrap_or_else(|e| {
                warn!(
                    "reading {} and {} failed: {e}",
                    Measure::Cpu,
                    Measure::Memory
                );
                (None, None)
            })
    }

    /// The home's disk and every repository's, read at once. When the
    /// repositories cannot be listed only the home is read, and theirs keep
    /// their last readings; a run of such failures is logged once, and once
    /// when they can be listed again.
    async fn read_disks(&self) -> Vec<(Option<RepoId>, Option<DiskReading>)> {
        let mut folders = vec![(None, self.inner.home.clone())];
        let unlisted = &self.inner.unlisted;
        match self.inner.store.list_repos().await {
            Ok(repos) => {
                if unlisted.swap(false, Ordering::SeqCst) {
                    info!("the repositories' disks are read again");
                }
                folders.extend(repos.into_iter().map(|r| (Some(r.id), r.path)));
            }
            Err(e) => {
                if unlisted.swap(true, Ordering::SeqCst) {
                    debug!("the repositories' disks are not read: {e}");
                } else {
                    warn!(
                        "the repositories' disks are not read: {e}; until they are, \
                         this is logged at debug"
                    );
                }
            }
        }
        let reads = folders
            .into_iter()
            .map(|(disk, folder)| async move { (disk, self.read_disk(disk, folder).await) });
        futures::future::join_all(reads).await
    }

    /// One disk, on a blocking thread, given up on after the disk timeout.
    /// None while the disk's last read has not ended: no second read starts.
    async fn read_disk(&self, disk: Option<RepoId>, folder: PathBuf) -> Option<DiskReading> {
        let Some(running) = Running::start(&self.inner.reading, disk) else {
            debug!(
                "{} is not read: its last read has not ended",
                Measure::Disk(disk)
            );
            return None;
        };
        let probe = Arc::clone(&self.inner.probe);
        let read = tokio::task::spawn_blocking(move || {
            // Ends with the read, also when it panics, or with the closure
            // when it never runs.
            let _running = running;
            probe.disk(&folder)
        });
        match tokio::time::timeout(self.disk_timeout, read).await {
            Ok(Ok(reading)) => reading,
            Ok(Err(e)) => {
                warn!("reading {} failed: {e}", Measure::Disk(disk));
                None
            }
            Err(_) => {
                debug!(
                    "{} did not answer in {:?}",
                    Measure::Disk(disk),
                    self.disk_timeout
                );
                None
            }
        }
    }

    /// Builds the status and publishes it: `at_once`, or when it [`changed`]
    /// from the last published; the first built is only kept. A store error
    /// is logged, once until a status can be built again; when it kept a
    /// status from going out at once, the next one built is published.
    async fn publish(&self, at_once: bool) {
        let _one = self.inner.publishing.lock().await;
        let status = match self.status().await {
            Ok(status) => status,
            Err(e) => {
                if self.inner.unbuilt.swap(true, Ordering::SeqCst) {
                    debug!("the status of the limits cannot be built: {e}");
                } else {
                    warn!(
                        "the status of the limits cannot be built: {e}; until it can, \
                         this is logged at debug"
                    );
                }
                if at_once {
                    *lock(&self.inner.last) = Last::Owed;
                }
                return;
            }
        };
        if self.inner.unbuilt.swap(false, Ordering::SeqCst) {
            info!("the status of the limits can be built again");
        }
        self.log_holds(&status.holds);
        let mut last = lock(&self.inner.last);
        let send = at_once
            || match &*last {
                Last::Nothing => false,
                Last::Kept(old) => changed(old, &status),
                Last::Owed => true,
            };
        if send {
            self.inner
                .bus
                .publish(EventKind::LimitsUpdated(status.clone()));
        }
        if send || matches!(*last, Last::Nothing) {
            *last = Last::Kept(Box::new(status));
        }
    }

    /// Logs, once, a change in the kinds of the holds.
    fn log_holds(&self, holds: &[Hold]) {
        let kinds: Vec<&'static str> = holds.iter().map(kind).collect();
        let mut held_by = lock(&self.inner.held_by);
        if *held_by != kinds {
            if kinds.is_empty() {
                info!("no limit holds the queue");
            } else {
                info!("limits hold the queue: {}", kinds.join(", "));
            }
            *held_by = kinds;
        }
    }
}

#[cfg(test)]
impl LimitsMonitor {
    /// How many disk reads have not ended, given up on or not.
    pub(super) fn disk_reads_running(&self) -> usize {
        lock(&self.inner.reading).len()
    }
}

#[cfg(any(test, feature = "test-util"))]
impl LimitsMonitor {
    /// Number of times `status()` executed SQL `usage_between` reads (cache misses).
    pub fn usage_db_reads(&self) -> usize {
        self.inner.usage_db_reads.load(Ordering::Relaxed)
    }
}

/// Owns the sampler task ([`LimitsMonitor::spawn_sampler`]): dropping it
/// stops sampling, as [`Self::shutdown`] does.
pub struct SamplerHandle {
    task: Option<JoinHandle<()>>,
}

impl SamplerHandle {
    /// Stops sampling and returns once the task has ended. A sample in
    /// progress is cut short: a disk read that never returns is left to its
    /// thread, and holds up no shutdown.
    pub async fn shutdown(mut self) {
        if let Some(task) = self.task.take() {
            task.abort();
            if let Err(e) = task.await {
                if e.is_panic() {
                    error!("the limits sampler panicked: {e}");
                }
            }
        }
    }

    #[cfg(test)]
    pub(super) fn task(&self) -> tokio::task::AbortHandle {
        self.task
            .as_ref()
            .expect("the task runs until the handle stops it")
            .abort_handle()
    }
}

impl Drop for SamplerHandle {
    fn drop(&mut self) {
        if let Some(task) = self.task.take() {
            task.abort();
        }
    }
}

impl Machine {
    /// Keeps a sample's readings, and logs each that went or came back.
    fn keep(
        &mut self,
        at: DateTime<Utc>,
        cpu: Option<f32>,
        memory: Option<MemoryReading>,
        disks: Vec<(Option<RepoId>, Option<DiskReading>)>,
    ) {
        self.cpu.push(at, cpu);
        self.note(Measure::Cpu, cpu.is_some());
        self.memory = memory;
        self.note(Measure::Memory, memory.is_some());
        for (disk, reading) in disks {
            self.disks.insert(disk, reading);
            self.note(Measure::Disk(disk), reading.is_some());
        }
    }

    fn disk(&self, disk: Option<RepoId>) -> Option<DiskReading> {
        self.disks.get(&disk).copied().flatten()
    }

    fn note(&mut self, measure: Measure, taken: bool) {
        let state = self
            .availability
            .entry(measure)
            .or_insert(Availability::at_start(measure));
        let (next, change) = state.after(taken);
        *state = next;
        match change {
            Some(Change::Went) => {
                info!("{measure} cannot be read; its limit holds nothing until it can")
            }
            Some(Change::Back) => info!("{measure} can be read again"),
            None => {}
        }
    }
}

/// A reading the monitor takes, as the logs name it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Measure {
    Cpu,
    Memory,
    /// The disk of the home (`None`) or of a repository's folder.
    Disk(Option<RepoId>),
}

impl fmt::Display for Measure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Measure::Cpu => f.write_str("CPU use"),
            Measure::Memory => f.write_str("free memory"),
            Measure::Disk(None) => f.write_str("free disk space at the daemon's home"),
            Measure::Disk(Some(id)) => {
                write!(f, "free disk space at the folder of repository {id}")
            }
        }
    }
}

/// Whether a reading can be taken, so each change is logged once.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Availability {
    /// Taken at the last sample; memory and the disks start so, so a first
    /// sample without them is logged.
    Available,
    /// Not taken, and logged so.
    Lost,
    /// The CPU before its first sample: the probe has no CPU figure in its
    /// first moments, and the daemon's first sample comes right after it is
    /// made.
    Starting,
    /// The CPU not taken at its first sample, not logged.
    Late,
}

/// A change of a reading to log.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Change {
    Went,
    Back,
}

impl Availability {
    fn at_start(measure: Measure) -> Self {
        match measure {
            Measure::Cpu => Availability::Starting,
            Measure::Memory | Measure::Disk(_) => Availability::Available,
        }
    }

    /// The state after a sample that `taken` the reading or not, and the
    /// change to log. A first figure is no return, and the CPU missing from
    /// its first sample only is no loss.
    fn after(self, taken: bool) -> (Self, Option<Change>) {
        use Availability::{Available, Late, Lost, Starting};
        match (self, taken) {
            (Lost, true) => (Available, Some(Change::Back)),
            (_, true) => (Available, None),
            (Starting, false) => (Late, None),
            (Available | Late, false) => (Lost, Some(Change::Went)),
            (Lost, false) => (Lost, None),
        }
    }
}

/// Marks a disk's read as running until dropped.
struct Running {
    reading: Arc<Mutex<HashSet<Option<RepoId>>>>,
    disk: Option<RepoId>,
}

impl Running {
    /// `None` while the disk's last read is still running.
    fn start(reading: &Arc<Mutex<HashSet<Option<RepoId>>>>, disk: Option<RepoId>) -> Option<Self> {
        lock(reading).insert(disk).then(|| Running {
            reading: Arc::clone(reading),
            disk,
        })
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        lock(&self.reading).remove(&self.disk);
    }
}

/// Whether `status` says more than `old` did than the machine's numbers
/// moving: other holds (whatever the numbers in them), other plan readings
/// shown, or other usage.
fn changed(old: &LimitsStatus, status: &LimitsStatus) -> bool {
    old.plan != status.plan || old.usage != status.usage || !same_holds(&old.holds, &status.holds)
}

/// The same holds, whatever the machine's numbers in them.
fn same_holds(a: &[Hold], b: &[Hold]) -> bool {
    a.len() == b.len()
        && a.iter()
            .zip(b)
            .all(|(a, b)| without_numbers(a) == without_numbers(b))
}

/// A hold with the machine's numbers taken out: what holds, not by how much.
fn without_numbers(hold: &Hold) -> Hold {
    match *hold {
        Hold::Disk {
            repo_id,
            min_free_gb,
            ..
        } => Hold::Disk {
            repo_id,
            available_bytes: 0,
            min_free_gb,
        },
        Hold::Memory { min_free_gb, .. } => Hold::Memory {
            available_bytes: 0,
            min_free_gb,
        },
        Hold::Cpu { max_percent, .. } => Hold::Cpu {
            percent: 0.0,
            max_percent,
        },
        ref other => other.clone(),
    }
}

/// A hold's kind, as the wire names it.
fn kind(hold: &Hold) -> &'static str {
    match hold {
        Hold::Plan { .. } => "plan",
        Hold::TokensWeek { .. } => "tokens_week",
        Hold::TokensDay { .. } => "tokens_day",
        Hold::Disk { .. } => "disk",
        Hold::Memory { .. } => "memory",
        Hold::Cpu { .. } => "cpu",
        Hold::Spacing { .. } => "spacing",
    }
}

fn disk_status(repo_id: Option<RepoId>, reading: Option<DiskReading>) -> DiskStatus {
    DiskStatus {
        repo_id,
        available_bytes: reading.map(|r| r.available_bytes),
        total_bytes: reading.map(|r| r.total_bytes),
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    // Nothing under these locks can leave their state half written.
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}
