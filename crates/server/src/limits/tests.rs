//! The monitor's tests. The machine is a [`ScriptedProbe`], the time a
//! [`FixedClock`], and a sample is taken with [`LimitsMonitor::sample_now`];
//! tokio's clock is never paused (the store's connection runs on its own
//! thread).

use std::cell::RefCell;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use chrono::{DateTime, FixedOffset, TimeDelta, Utc};
use smithagents_core::agent::Repo;
use smithagents_core::event::EventKind;
use smithagents_core::ids::{AgentId, RepoId};
use smithagents_core::intent::AgentDefaults;
use smithagents_core::limits::{
    DiskReading, DiskStatus, Hold, Limits, LimitsStatus, MemoryReading, PlanStatus, PlanWindow,
    TurnUsage, GIB,
};
use tempfile::TempDir;

use super::{FixedClock, LimitsMonitor, MachineProbe, ScriptedProbe, StartGate, WallClock};
use crate::events::EventBus;
use crate::intents::AGENT_DEFAULTS_KEY;
use crate::store::{RunKind, RunUsageRow, Store};

fn t(rfc3339: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(rfc3339)
        .unwrap()
        .with_timezone(&Utc)
}

/// The design's moment: a Saturday afternoon, five hours behind UTC.
fn now() -> DateTime<Utc> {
    t("2026-11-28T15:04:05Z")
}

fn secs(n: i64) -> TimeDelta {
    TimeDelta::seconds(n)
}

fn gib(free: u64, total: u64) -> MemoryReading {
    MemoryReading {
        available_bytes: free * GIB,
        total_bytes: total * GIB,
    }
}

fn disk_gib(free: u64, total: u64) -> DiskReading {
    DiskReading {
        available_bytes: free * GIB,
        total_bytes: total * GIB,
    }
}

/// The disk timeout of every test's monitor but where a hung read is given
/// up on: no scripted read comes near it, so no result depends on how soon
/// a loaded machine runs a read.
const PATIENT: Duration = Duration::from_secs(120);

/// The disk timeout of a handle that gives a hung read up on.
const QUICK: Duration = Duration::from_millis(50);

/// A monitor over an in-memory store, a machine with plenty free, a clock at
/// [`now`] five hours behind UTC, and a temporary home.
struct Fx {
    m: LimitsMonitor,
    store: Store,
    bus: EventBus,
    probe: ScriptedProbe,
    clock: Arc<FixedClock>,
    home: PathBuf,
    tmp: TempDir,
}

async fn fx() -> Fx {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    std::fs::create_dir(&home).unwrap();
    let store = Store::open_in_memory().await.unwrap();
    let bus = EventBus::new(256);
    let probe = ScriptedProbe::plenty();
    let clock = Arc::new(FixedClock::new(
        now(),
        FixedOffset::west_opt(5 * 3600).unwrap(),
    ));
    let m = LimitsMonitor::new(
        store.clone(),
        bus.clone(),
        home.clone(),
        Arc::new(probe.clone()),
        clock.clone(),
    )
    .with_disk_timeout(PATIENT);
    Fx {
        m,
        store,
        bus,
        probe,
        clock,
        home,
        tmp,
    }
}

impl Fx {
    /// Another monitor over the same store, bus, machine and clock, as after
    /// a restart.
    fn monitor(&self) -> LimitsMonitor {
        LimitsMonitor::new(
            self.store.clone(),
            self.bus.clone(),
            self.home.clone(),
            Arc::new(self.probe.clone()),
            self.clock.clone(),
        )
        .with_disk_timeout(PATIENT)
    }

    async fn set_limits(&self, limits: Limits) {
        let defaults = AgentDefaults {
            queue_limit: None,
            limits,
        };
        self.store
            .set_setting(AGENT_DEFAULTS_KEY, &defaults)
            .await
            .unwrap();
    }

    /// A plain repository whose folder is `name` in the test's folder.
    async fn repo(&self, name: &str) -> Repo {
        let path = self.tmp.path().join(name);
        std::fs::create_dir(&path).unwrap();
        let repo = Repo {
            id: RepoId::new(),
            path,
            source_control: None,
            created_at: now(),
        };
        self.store.insert_repo(&repo).await.unwrap();
        repo
    }

    /// A turn's usage, reported at `ended_at`: 120 counted tokens.
    async fn turn_at(&self, ended_at: &str) {
        self.store
            .insert_run_usage(&RunUsageRow {
                kind: RunKind::Turn,
                agent_id: Some(AgentId::new()),
                intent_id: None,
                ended_at: t(ended_at),
                usage: TurnUsage {
                    input_tokens: 100,
                    output_tokens: 20,
                    cache_creation_tokens: 0,
                    cache_read_tokens: 5_000,
                    cost_usd: Some(0.5),
                },
            })
            .await
            .unwrap();
    }

    /// Every `limits_updated` published so far.
    fn published(&self) -> Vec<LimitsStatus> {
        self.bus
            .subscribe(Some(0))
            .unwrap()
            .backlog
            .into_iter()
            .filter_map(|e| match e.kind {
                EventKind::LimitsUpdated(status) => Some(status),
                _ => None,
            })
            .collect()
    }
}

/// Lets a hung folder's reads go when dropped, so a failing test does not
/// leave a read blocking the runtime's shutdown.
struct Unhang(ScriptedProbe, PathBuf);

impl Unhang {
    fn hang(probe: &ScriptedProbe, folder: &Path) -> Unhang {
        probe.hang_disk(folder);
        Unhang(probe.clone(), folder.to_path_buf())
    }
}

impl Drop for Unhang {
    fn drop(&mut self) {
        self.0.release_disk(&self.1);
    }
}

/// Waits, at most 10 s, until `done`.
async fn until(what: &str, done: impl Fn() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !done() {
        assert!(Instant::now() < deadline, "{what}");
        tokio::time::sleep(Duration::from_millis(1)).await;
    }
}

thread_local! {
    /// Where this thread's log lines go while a test captures them.
    static CAPTURING: RefCell<Option<Log>> = const { RefCell::new(None) };
}

/// The lines logged on a test's thread while its [`Capturing`] lives (a
/// `#[tokio::test]` runs the monitor's own code on its thread).
#[derive(Clone, Default)]
struct Log(Arc<Mutex<Vec<u8>>>);

/// Writes to the capture of the thread it is on, if there is one.
struct ThreadLog;

impl std::io::Write for ThreadLog {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        // This subscriber serves every test of the binary: a line logged
        // while a thread's locals are torn down is dropped, not a panic that
        // would end the whole run.
        let _ = CAPTURING.try_with(|capturing| {
            if let Some(log) = &*capturing.borrow() {
                log.0.lock().unwrap().extend_from_slice(bytes);
            }
        });
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Ends the thread's capture when dropped.
struct Capturing;

impl Drop for Capturing {
    fn drop(&mut self) {
        let _ = CAPTURING.try_with(|capturing| *capturing.borrow_mut() = None);
    }
}

impl Log {
    /// Captures what this thread logs at `info` and above until the guard
    /// is dropped.
    ///
    /// One subscriber serves the whole test binary, set once. A subscriber
    /// set for one thread is not enough while tests run side by side:
    /// `tracing` remembers per log line whether anyone listens, and a line
    /// another thread reaches first is remembered as unheard.
    fn capture() -> (Log, Capturing) {
        static SUBSCRIBER: OnceLock<()> = OnceLock::new();
        SUBSCRIBER.get_or_init(|| {
            let subscriber = tracing_subscriber::fmt()
                .with_max_level(tracing::Level::INFO)
                .with_writer(|| ThreadLog)
                .finish();
            tracing::subscriber::set_global_default(subscriber)
                .expect("no other test of this binary sets a global subscriber");
        });
        // Lines reached before the subscriber was set are asked about again.
        tracing::callsite::rebuild_interest_cache();
        let log = Log::default();
        CAPTURING.with(|capturing| *capturing.borrow_mut() = Some(log.clone()));
        (log, Capturing)
    }

    /// The lines logged that contain `text`.
    fn lines(&self, text: &str) -> Vec<String> {
        String::from_utf8(self.0.lock().unwrap().clone())
            .unwrap()
            .lines()
            .filter(|line| line.contains(text))
            .map(str::to_owned)
            .collect()
    }
}

/// Writes a line through [`ThreadLog`] when dropped, and sends whether the
/// thread's capture was already torn down and whether the write went
/// through without a panic.
struct WritesWhenDropped(std::sync::mpsc::Sender<(bool, bool)>);

impl Drop for WritesWhenDropped {
    fn drop(&mut self) {
        let capture_gone = CAPTURING.try_with(|_| ()).is_err();
        let wrote = std::panic::catch_unwind(|| {
            std::io::Write::write(&mut ThreadLog, b"logged at the thread's end\n").is_ok()
        })
        .unwrap_or(false);
        let _ = self.0.send((capture_gone, wrote));
    }
}

#[test]
fn a_line_logged_while_a_threads_locals_are_torn_down_is_dropped() {
    thread_local! {
        static LAST: RefCell<Option<WritesWhenDropped>> = const { RefCell::new(None) };
    }
    let (sent, received) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        // A thread's locals are torn down newest first: the capture, then
        // the line that writes at its drop.
        LAST.with(|last| *last.borrow_mut() = Some(WritesWhenDropped(sent)));
        CAPTURING.with(|capturing| capturing.borrow_mut().take());
    })
    .join()
    .unwrap();
    let (capture_gone, wrote) = received.recv_timeout(Duration::from_secs(10)).unwrap();
    assert!(
        capture_gone,
        "the line is written after the capture is gone"
    );
    assert!(wrote, "the line is dropped, not a panic");
}

#[tokio::test]
async fn the_status_has_the_latest_readings_and_the_usage_of_the_day_and_the_week() {
    let f = fx().await;
    let memory = MemoryReading {
        available_bytes: 6_549_825_126,
        total_bytes: 17_179_869_184,
    };
    let home_disk = DiskReading {
        available_bytes: 128_849_018_880,
        total_bytes: 494_384_795_648,
    };
    let repo_disk = DiskReading {
        available_bytes: 85_899_345_920,
        total_bytes: 1_000_204_886_016,
    };
    f.probe.set_cpu(Some(42.0));
    f.probe.set_memory(Some(memory));
    f.probe.set_disk(&f.home, Some(home_disk));
    let repo = f.repo("plain").await;
    f.probe.set_disk(&repo.path, Some(repo_disk));
    f.turn_at("2026-11-28T12:00:00Z").await;
    f.turn_at("2026-11-24T12:00:00Z").await;

    f.m.sample_now().await;
    let s = f.m.status().await.unwrap();
    assert_eq!(s.at, now());
    assert_eq!(s.machine.cpu_percent, Some(42.0));
    assert_eq!(s.machine.memory, Some(memory));
    assert_eq!(
        s.machine
            .disks
            .iter()
            .map(|d| d.repo_id)
            .collect::<Vec<_>>(),
        [None, Some(repo.id)]
    );
    assert_eq!(
        s.machine.disks,
        [
            DiskStatus {
                repo_id: None,
                available_bytes: Some(home_disk.available_bytes),
                total_bytes: Some(home_disk.total_bytes),
            },
            DiskStatus {
                repo_id: Some(repo.id),
                available_bytes: Some(repo_disk.available_bytes),
                total_bytes: Some(repo_disk.total_bytes),
            },
        ]
    );
    assert_eq!(
        (s.usage.day.from, s.usage.day.to),
        (t("2026-11-28T05:00:00Z"), t("2026-11-29T05:00:00Z"))
    );
    assert_eq!(
        (s.usage.week.from, s.usage.week.to),
        (t("2026-11-23T05:00:00Z"), t("2026-11-30T05:00:00Z"))
    );
    assert_eq!((s.usage.day.runs, s.usage.week.runs), (1, 2));
    assert_eq!(
        (s.usage.day.counted_tokens, s.usage.week.counted_tokens),
        (120, 240)
    );
    assert!(s.plan.is_empty() && s.holds.is_empty());
}

#[tokio::test]
async fn a_reading_that_cannot_be_taken_is_null_and_holds_nothing() {
    let f = fx().await;
    f.set_limits(Limits {
        memory_min_free_gb: Some(4),
        disk_min_free_gb: Some(10),
        ..Default::default()
    })
    .await;
    f.probe.set_memory(Some(gib(1, 32)));
    f.probe.set_disk(&f.home, Some(disk_gib(5, 1000)));
    let gone = f.repo("gone").await;
    f.probe.set_disk(&gone.path, Some(disk_gib(5, 1000)));
    f.m.sample_now().await;
    assert_eq!(
        f.m.status().await.unwrap().holds,
        [
            Hold::Disk {
                repo_id: None,
                available_bytes: 5 * GIB,
                min_free_gb: 10,
            },
            Hold::Memory {
                available_bytes: GIB,
                min_free_gb: 4,
            },
            Hold::Disk {
                repo_id: Some(gone.id),
                available_bytes: 5 * GIB,
                min_free_gb: 10,
            },
        ]
    );

    f.probe.set_memory(None);
    f.probe.set_disk(&f.home, None);
    // The repository's folder is deleted: the real probe then reads nothing
    // there (its own test).
    std::fs::remove_dir(&gone.path).unwrap();
    f.probe.set_disk(&gone.path, None);
    f.m.sample_now().await;
    let s = f.m.status().await.unwrap();
    assert_eq!(s.machine.memory, None);
    assert_eq!(
        s.machine.disks,
        [
            DiskStatus {
                repo_id: None,
                available_bytes: None,
                total_bytes: None,
            },
            DiskStatus {
                repo_id: Some(gone.id),
                available_bytes: None,
                total_bytes: None,
            },
        ]
    );
    assert!(s.holds.is_empty(), "{:?}", s.holds);
    assert_eq!(f.m.gate().await.unwrap(), StartGate::default());
}

#[tokio::test]
async fn nothing_free_is_a_reading_and_a_floor_holds_on_it() {
    let f = fx().await;
    f.set_limits(Limits {
        memory_min_free_gb: Some(4),
        disk_min_free_gb: Some(10),
        ..Default::default()
    })
    .await;
    // No memory available while some is used (macOS under heavy pressure),
    // and a full disk of a known size: readings, not their absence.
    f.probe.set_memory(Some(gib(0, 32)));
    f.probe.set_disk(&f.home, Some(disk_gib(0, 1000)));
    f.m.sample_now().await;
    let s = f.m.status().await.unwrap();
    assert_eq!(s.machine.memory, Some(gib(0, 32)));
    assert_eq!(s.machine.disks[0].available_bytes, Some(0));
    assert_eq!(
        s.holds,
        [
            Hold::Disk {
                repo_id: None,
                available_bytes: 0,
                min_free_gb: 10,
            },
            Hold::Memory {
                available_bytes: 0,
                min_free_gb: 4,
            },
        ]
    );
}

#[tokio::test]
async fn a_disk_that_does_not_answer_is_given_up_on() {
    let f = fx().await;
    let m = f.m.clone().with_disk_timeout(QUICK);
    f.set_limits(Limits {
        disk_min_free_gb: Some(10),
        ..Default::default()
    })
    .await;
    f.probe.set_disk(&f.home, Some(disk_gib(5, 1000)));
    let _unhang = Unhang::hang(&f.probe, &f.home);

    m.sample_now().await;
    let s = m.status().await.unwrap();
    assert!(s.machine.cpu_percent.is_some() && s.machine.memory.is_some());
    assert_eq!(s.machine.disks[0].available_bytes, None);
    assert!(s.holds.is_empty(), "{:?}", s.holds);
    until("the hung read started", || f.probe.disk_reads(&f.home) == 1).await;
    m.sample_now().await;
    assert_eq!(
        f.probe.disk_reads(&f.home),
        1,
        "no second read while the first hangs"
    );
}

#[tokio::test]
async fn a_folder_whose_read_still_hangs_is_not_read_again_until_it_ends() {
    let f = fx().await;
    let repo = f.repo("on-a-dead-volume").await;
    let unhang = Unhang::hang(&f.probe, &repo.path);

    // Given up on quickly once; the samples after it pass the hung folder
    // by without waiting, so they keep the fixture's patience for the rest.
    f.m.clone().with_disk_timeout(QUICK).sample_now().await;
    until("the hung read started", || {
        f.probe.disk_reads(&repo.path) == 1
    })
    .await;
    until("the home's read of that sample ended", || {
        f.m.disk_reads_running() == 1
    })
    .await;
    for _ in 0..4 {
        f.m.sample_now().await;
        let s = f.m.status().await.unwrap();
        assert_eq!(s.machine.disks[1].available_bytes, None);
        assert_eq!(s.machine.disks[0].available_bytes, Some(500 * GIB));
    }
    assert_eq!(
        f.probe.disk_reads(&repo.path),
        1,
        "one read, never a second"
    );
    assert_eq!(f.probe.disk_reads(&f.home), 5, "the home is read each time");

    drop(unhang);
    until("the released read ended", || f.m.disk_reads_running() == 0).await;
    f.m.sample_now().await;
    assert_eq!(
        f.probe.disk_reads(&repo.path),
        2,
        "read again once it ended"
    );
    let s = f.m.status().await.unwrap();
    assert_eq!(s.machine.disks[1].available_bytes, Some(500 * GIB));
}

#[tokio::test]
async fn the_gate_answers_while_a_sample_waits_on_a_disk() {
    let f = fx().await;
    f.set_limits(Limits {
        memory_min_free_gb: Some(4),
        ..Default::default()
    })
    .await;
    f.m.sample_now().await;
    let unhang = Unhang::hang(&f.probe, &f.home);
    f.probe.set_cpu(Some(42.0));
    // The fixture's monitor waits two minutes on the hung read.
    let sample = tokio::spawn({
        let m = f.m.clone();
        async move { m.sample_now().await }
    });
    until("the sample waits on its disk read", || {
        f.probe.disk_reads(&f.home) == 2
    })
    .await;

    let answer = Duration::from_secs(60);
    let gate = tokio::time::timeout(answer, f.m.gate())
        .await
        .expect("the gate answers")
        .unwrap();
    assert_eq!(gate, StartGate::default());
    let s = tokio::time::timeout(answer, f.m.status())
        .await
        .expect("the status answers")
        .unwrap();
    assert_eq!(
        s.machine.cpu_percent,
        Some(10.0),
        "the last sample's readings, until this one ends"
    );
    tokio::time::timeout(answer, f.m.note_start())
        .await
        .expect("a start is noted");
    assert_eq!(
        f.m.gate().await.unwrap().all,
        [Hold::Spacing {
            until: now() + secs(60)
        }]
    );
    assert!(!sample.is_finished(), "the sample still waits");

    drop(unhang);
    sample.await.unwrap();
    assert_eq!(f.m.status().await.unwrap().machine.cpu_percent, Some(26.0));
}

/// A machine whose every read panics, counting its disk reads.
#[derive(Default)]
struct Panicking {
    disk_reads: AtomicUsize,
}

impl MachineProbe for Panicking {
    fn cpu_percent(&self) -> Option<f32> {
        panic!("the CPU read panicked, for a test")
    }

    fn memory(&self) -> Option<MemoryReading> {
        panic!("the memory read panicked, for a test")
    }

    fn disk(&self, _: &Path) -> Option<DiskReading> {
        self.disk_reads.fetch_add(1, Ordering::SeqCst);
        panic!("the disk read panicked, for a test")
    }
}

#[tokio::test]
async fn a_read_that_panics_is_not_available_and_logged() {
    let f = fx().await;
    let probe = Arc::new(Panicking::default());
    let m = LimitsMonitor::new(
        f.store.clone(),
        f.bus.clone(),
        f.home.clone(),
        probe.clone(),
        f.clock.clone(),
    )
    .with_disk_timeout(PATIENT);
    let (log, _logging) = Log::capture();

    m.sample_now().await;
    let s = m.status().await.unwrap();
    assert_eq!((s.machine.cpu_percent, s.machine.memory), (None, None));
    assert_eq!(s.machine.disks[0].available_bytes, None);
    assert_eq!(
        log.lines("panicked").len(),
        2,
        "CPU and memory, and the disk"
    );
    // The read that panicked has ended: the next sample reads again.
    m.sample_now().await;
    assert_eq!(probe.disk_reads.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn a_repository_under_its_floor_holds_only_its_intents() {
    let f = fx().await;
    f.set_limits(Limits {
        disk_min_free_gb: Some(10),
        ..Default::default()
    })
    .await;
    let l = f.repo("l").await;
    let m = f.repo("m").await;
    f.probe.set_disk(&l.path, Some(disk_gib(5, 1000)));
    f.probe.set_disk(&m.path, Some(disk_gib(500, 1000)));
    f.probe.set_disk(&f.home, Some(disk_gib(500, 1000)));
    f.m.sample_now().await;

    let g = f.m.gate().await.unwrap();
    assert!(g.all.is_empty(), "{:?}", g.all);
    assert_eq!(g.repos, HashSet::from([l.id]));
}

#[tokio::test]
async fn a_rejected_reading_holds_until_its_reset_also_after_a_restart() {
    let f = fx().await;
    f.set_limits(Limits {
        hold_on_plan_limit: true,
        ..Default::default()
    })
    .await;
    f.store
        .save_plan_window(&PlanWindow {
            window: "five_hour".into(),
            status: PlanStatus::Rejected,
            utilization: Some(1.0),
            resets_at: Some(t("2026-11-28T17:40:00Z")),
            seen_at: t("2026-11-28T14:52:00Z"),
        })
        .await
        .unwrap();
    let held = [Hold::Plan {
        window: "five_hour".into(),
        resets_at: Some(t("2026-11-28T17:40:00Z")),
        until: t("2026-11-28T17:40:00Z"),
    }];
    assert_eq!(f.m.gate().await.unwrap().all, held);

    let again = f.monitor();
    assert_eq!(again.gate().await.unwrap().all, held);
    f.clock.set(t("2026-11-28T17:40:00Z"));
    assert!(again.gate().await.unwrap().all.is_empty());
}

#[tokio::test]
async fn a_plan_hold_names_a_window_the_status_shows() {
    let f = fx().await;
    f.set_limits(Limits {
        hold_on_plan_limit: true,
        ..Default::default()
    })
    .await;
    let seen = t("2026-11-28T15:00:00Z");
    // A reset at the reading, and one 30 days ahead: neither believed.
    for (window, reset) in [
        ("five_hour", seen),
        ("seven_day", seen + TimeDelta::days(30)),
    ] {
        f.clock.set(now());
        f.store
            .save_plan_window(&PlanWindow {
                window: window.into(),
                status: PlanStatus::Rejected,
                utilization: None,
                resets_at: Some(reset),
                seen_at: seen,
            })
            .await
            .unwrap();
        let s = f.m.status().await.unwrap();
        assert_eq!(
            s.holds,
            [Hold::Plan {
                window: window.into(),
                resets_at: None,
                until: seen + TimeDelta::minutes(30),
            }]
        );
        assert!(
            s.plan.iter().any(|w| w.window == window),
            "{window} is shown while it holds"
        );
        // Not shown for 30 days either: 8 at most.
        f.clock.set(seen + TimeDelta::days(8));
        let s = f.m.status().await.unwrap();
        assert!(!s.plan.iter().any(|w| w.window == window), "{window}");
    }
}

#[tokio::test]
async fn a_start_spaces_the_next_one_while_a_machine_limit_is_on() {
    let f = fx().await;
    f.set_limits(Limits {
        memory_min_free_gb: Some(4),
        ..Default::default()
    })
    .await;
    f.m.sample_now().await;
    assert!(f.m.gate().await.unwrap().all.is_empty());
    f.m.note_start().await;
    assert_eq!(
        f.m.gate().await.unwrap().all,
        [Hold::Spacing {
            until: now() + secs(60)
        }]
    );
    f.clock.advance(secs(59));
    assert!(!f.m.gate().await.unwrap().all.is_empty());
    f.clock.advance(secs(1));
    assert!(f.m.gate().await.unwrap().all.is_empty());

    // A token budget alone spaces nothing.
    f.set_limits(Limits {
        tokens_per_day: Some(5_000_000),
        ..Default::default()
    })
    .await;
    f.m.note_start().await;
    assert_eq!(f.m.gate().await.unwrap(), StartGate::default());

    // With a CPU limit, nothing starts in a new monitor's first minute.
    f.set_limits(Limits {
        cpu_max_percent: Some(85),
        ..Default::default()
    })
    .await;
    let started = f.clock.now();
    let fresh = f.monitor();
    assert_eq!(
        fresh.gate().await.unwrap().all,
        [Hold::Spacing {
            until: started + secs(60)
        }]
    );
    f.clock.advance(secs(60));
    assert!(fresh.gate().await.unwrap().all.is_empty());
}

#[tokio::test]
async fn a_clock_that_steps_back_spaces_starts_a_minute_at_most() {
    let f = fx().await;
    f.set_limits(Limits {
        memory_min_free_gb: Some(4),
        ..Default::default()
    })
    .await;
    f.m.note_start().await;
    let back = now() - TimeDelta::hours(1);
    f.clock.set(back);
    assert_eq!(
        f.m.gate().await.unwrap().all,
        [Hold::Spacing {
            until: back + secs(60)
        }]
    );
    f.clock.advance(secs(60));
    assert!(f.m.gate().await.unwrap().all.is_empty());

    // The monitor's own start, under a CPU limit, the same.
    f.set_limits(Limits {
        cpu_max_percent: Some(85),
        ..Default::default()
    })
    .await;
    f.clock.set(now());
    let fresh = f.monitor();
    f.clock.set(back);
    assert_eq!(
        fresh.gate().await.unwrap().all,
        [Hold::Spacing {
            until: back + secs(60)
        }]
    );
    f.clock.advance(secs(60));
    assert!(fresh.gate().await.unwrap().all.is_empty());
}

#[tokio::test]
async fn a_busy_minute_before_the_clock_steps_back_does_not_hold_after_it() {
    let f = fx().await;
    f.set_limits(Limits {
        cpu_max_percent: Some(85),
        ..Default::default()
    })
    .await;
    f.probe.set_cpu(Some(100.0));
    for i in 0..12 {
        f.clock.set(now() + secs(5 * i));
        f.m.sample_now().await;
    }
    let s = f.m.status().await.unwrap();
    assert!(
        s.holds.iter().any(|h| matches!(h, Hold::Cpu { .. })),
        "{:?}",
        s.holds
    );

    let back = now() - TimeDelta::hours(1);
    f.clock.set(back);
    f.probe.set_cpu(Some(10.0));
    f.m.sample_now().await;
    let s = f.m.status().await.unwrap();
    assert_eq!(s.machine.cpu_percent, Some(10.0));
    // Only the minute of spacing a step back brings (see above).
    assert_eq!(
        s.holds,
        [Hold::Spacing {
            until: back + secs(60)
        }]
    );
}

#[tokio::test]
async fn numbers_that_only_move_publish_nothing() {
    let f = fx().await;
    // Limits that hold nothing on this machine, and a run from before the
    // start, as after a restart: the first status is kept to compare with,
    // not published.
    f.set_limits(Limits {
        memory_min_free_gb: Some(4),
        disk_min_free_gb: Some(10),
        ..Default::default()
    })
    .await;
    f.turn_at("2026-11-28T12:00:00Z").await;
    // Three minutes and more of samples, every number moving each time.
    for i in 0..40u8 {
        let step = u64::from(i);
        f.probe.set_cpu(Some(f32::from(i) * 2.0));
        f.probe.set_memory(Some(gib(8 + step / 4, 32)));
        f.probe.set_disk(&f.home, Some(disk_gib(400 + step, 1000)));
        f.m.sample_now().await;
        f.clock.advance(secs(5));
    }
    assert_eq!(f.published().len(), 0, "no event for numbers alone");
}

#[tokio::test]
async fn each_real_change_publishes_the_status_once() {
    let f = fx().await;
    let published = || f.published().len();
    f.m.sample_now().await;
    assert_eq!(published(), 0, "the first status is kept, not published");

    f.turn_at("2026-11-28T15:04:00Z").await;
    f.m.sample_now().await;
    f.m.sample_now().await;
    assert_eq!(published(), 1, "a run was recorded: the usage changed");

    f.store
        .save_plan_window(&PlanWindow {
            window: "five_hour".into(),
            status: PlanStatus::AllowedWarning,
            utilization: Some(0.8),
            resets_at: Some(now() + TimeDelta::hours(2)),
            seen_at: now(),
        })
        .await
        .unwrap();
    f.m.sample_now().await;
    f.m.sample_now().await;
    assert_eq!(published(), 2, "the plan's reading changed");

    f.set_limits(Limits {
        memory_min_free_gb: Some(4),
        ..Default::default()
    })
    .await;
    f.m.refresh().await;
    f.m.sample_now().await;
    assert_eq!(published(), 3, "the limits changed");

    f.probe.set_memory(Some(gib(1, 32)));
    f.m.sample_now().await;
    f.probe.set_memory(Some(gib(2, 32)));
    f.m.sample_now().await;
    assert_eq!(published(), 4, "a hold began");
    f.probe.set_memory(Some(gib(8, 32)));
    f.m.sample_now().await;
    f.m.sample_now().await;
    assert_eq!(published(), 5, "the hold ended");

    f.m.note_start().await;
    f.m.sample_now().await;
    let at_start = f.published();
    assert_eq!(at_start.len(), 6, "a start, with the spacing it brings");
    assert_eq!(
        at_start[5].holds,
        [Hold::Spacing {
            until: now() + secs(60)
        }]
    );
    f.clock.advance(secs(60));
    f.m.sample_now().await;
    f.m.sample_now().await;
    let published = f.published();
    assert_eq!(published.len(), 7, "the spacing ended");
    assert_eq!(published[6], f.m.status().await.unwrap());
}

#[tokio::test]
async fn numbers_that_move_inside_a_hold_are_only_numbers() {
    let f = fx().await;
    f.set_limits(Limits {
        memory_min_free_gb: Some(4),
        ..Default::default()
    })
    .await;
    f.probe.set_memory(Some(gib(1, 32)));
    f.m.sample_now().await;
    assert_eq!(f.published().len(), 0, "the first status, held, is kept");
    f.probe.set_memory(Some(gib(2, 32)));
    f.m.sample_now().await;
    assert_eq!(f.published().len(), 0, "the same hold, another number");
    f.probe.set_memory(Some(gib(8, 32)));
    f.m.sample_now().await;
    let published = f.published();
    assert_eq!(published.len(), 1, "the hold ended");
    assert!(published[0].holds.is_empty());
}

#[tokio::test]
async fn a_status_that_cannot_be_built_is_logged_once_and_published_when_it_can() {
    let f = fx().await;
    f.m.sample_now().await;
    let (log, _logging) = Log::capture();
    // The stored agent defaults cannot be read.
    f.store
        .set_setting(AGENT_DEFAULTS_KEY, &"not a record")
        .await
        .unwrap();
    // The limits changed: the status owed at once cannot be built, nor at
    // the samples after it.
    f.m.refresh().await;
    for _ in 0..3 {
        f.m.sample_now().await;
    }
    assert_eq!(log.lines("cannot be built").len(), 1, "logged once");
    assert_eq!(f.published().len(), 0);

    f.set_limits(Limits::default()).await;
    f.m.sample_now().await;
    f.m.sample_now().await;
    assert_eq!(log.lines("can be built again").len(), 1);
    assert_eq!(f.published().len(), 1, "the status the change owed");
}

#[tokio::test]
async fn repositories_that_cannot_be_listed_are_logged_once_and_once_when_they_can() {
    let f = fx().await;
    let (log, _logging) = Log::capture();
    let not_read = || log.lines("the repositories' disks are not read").len();
    let read_again = || log.lines("the repositories' disks are read again").len();
    f.store.spoil_repos(true).await;
    for _ in 0..3 {
        f.m.sample_now().await;
    }
    assert_eq!((not_read(), read_again()), (1, 0), "logged once");

    f.store.spoil_repos(false).await;
    f.m.sample_now().await;
    f.m.sample_now().await;
    assert_eq!((not_read(), read_again()), (1, 1));
}

#[tokio::test]
async fn a_reading_is_logged_once_when_it_goes_and_once_when_it_comes_back() {
    let f = fx().await;
    let (log, _logging) = Log::capture();
    let cpu_went = || log.lines("CPU use cannot be read").len();
    let cpu_back = || log.lines("CPU use can be read again").len();

    // The daemon's first sample comes right after the probe is made, when
    // it has no CPU figure yet: CPU starts not available, without a word,
    // and its first figure is no return.
    f.probe.set_cpu(None);
    f.m.sample_now().await;
    f.probe.set_cpu(Some(10.0));
    f.m.sample_now().await;
    assert_eq!((cpu_went(), cpu_back()), (0, 0));

    f.probe.set_cpu(None);
    f.m.sample_now().await;
    f.m.sample_now().await;
    assert_eq!((cpu_went(), cpu_back()), (1, 0));
    f.probe.set_cpu(Some(10.0));
    f.m.sample_now().await;
    f.m.sample_now().await;
    assert_eq!((cpu_went(), cpu_back()), (1, 1));

    // Memory and the disks are logged from their first sample.
    f.probe.set_memory(None);
    let repo = f.repo("plain").await;
    f.probe.set_disk(&repo.path, None);
    f.m.sample_now().await;
    f.m.sample_now().await;
    assert_eq!(log.lines("free memory cannot be read").len(), 1);
    let repo_went = log.lines("cannot be read");
    let repo_went: Vec<_> = repo_went
        .iter()
        .filter(|line| line.contains(&repo.id.to_string()))
        .collect();
    assert_eq!(repo_went.len(), 1, "{repo_went:?}");
    f.probe.set_memory(Some(gib(16, 32)));
    f.m.sample_now().await;
    assert_eq!(log.lines("free memory can be read again").len(), 1);
    assert!(
        log.lines("daemon's home").is_empty(),
        "the home was always read"
    );
}

#[tokio::test]
async fn a_cpu_that_never_answers_is_logged_once_after_the_first_sample() {
    let f = fx().await;
    let (log, _logging) = Log::capture();
    f.probe.set_cpu(None);
    f.m.sample_now().await;
    assert!(log.lines("CPU use").is_empty());
    for _ in 0..3 {
        f.m.sample_now().await;
    }
    assert_eq!(log.lines("CPU use cannot be read").len(), 1);
}

#[tokio::test]
async fn a_change_of_the_holds_is_logged_once() {
    let f = fx().await;
    f.set_limits(Limits {
        memory_min_free_gb: Some(4),
        ..Default::default()
    })
    .await;
    let (log, _logging) = Log::capture();
    f.probe.set_memory(Some(gib(1, 32)));
    f.m.sample_now().await;
    f.probe.set_memory(Some(gib(2, 32)));
    f.m.sample_now().await;
    assert_eq!(log.lines("limits hold the queue: memory").len(), 1);
    f.probe.set_memory(Some(gib(8, 32)));
    f.m.sample_now().await;
    f.m.sample_now().await;
    assert_eq!(log.lines("no limit holds the queue").len(), 1);
}

#[tokio::test]
async fn dropping_the_sampler_stops_it() {
    let f = fx().await;
    let sampler = f.m.spawn_sampler();
    let task = sampler.task();
    assert!(!task.is_finished(), "it samples until it is stopped");
    drop(sampler);
    until("the dropped sampler's task ended", || task.is_finished()).await;

    let other = f.m.spawn_sampler();
    let task = other.task();
    tokio::time::timeout(Duration::from_secs(10), other.shutdown())
        .await
        .expect("shutdown returns");
    assert!(task.is_finished());
}

#[tokio::test]
async fn with_every_limit_off_the_start_waits_for_no_sample() {
    let f = fx().await;
    // The fixture's monitor would wait two minutes on this read.
    let _unhang = Unhang::hang(&f.probe, &f.home);
    tokio::time::timeout(Duration::from_secs(60), f.m.sample_at_start())
        .await
        .expect("nothing is decided on a sample with every limit off");
    assert_eq!(f.probe.disk_reads(&f.home), 0, "no sample was taken");

    // The sampler takes the first at once, in the background.
    let sampler = f.m.spawn_sampler();
    until("the sampler's first sample reads the disks", || {
        f.probe.disk_reads(&f.home) == 1
    })
    .await;
    drop(sampler);
}

#[tokio::test]
async fn with_a_limit_on_the_start_waits_for_its_sample() {
    let f = fx().await;
    f.set_limits(Limits {
        memory_min_free_gb: Some(4),
        ..Default::default()
    })
    .await;
    f.probe.set_memory(Some(gib(1, 32)));
    // The start waits for the sample, and the sample for this disk until
    // its read is given up on.
    let _unhang = Unhang::hang(&f.probe, &f.home);
    let m = f.m.clone().with_disk_timeout(QUICK);
    m.sample_at_start().await;
    assert_eq!(
        m.gate().await.unwrap().all,
        [Hold::Memory {
            available_bytes: GIB,
            min_free_gb: 4,
        }],
        "the first pass is judged on the sample"
    );
}

#[tokio::test]
async fn the_sampler_shuts_down_while_a_disk_read_hangs() {
    let f = fx().await;
    // The fixture's monitor waits two minutes on the hung read.
    let _unhang = Unhang::hang(&f.probe, &f.home);
    // No sample yet, so the sampler takes its first at once.
    let sampler = f.m.spawn_sampler();
    until("a sample waits on the hung read", || {
        f.probe.disk_reads(&f.home) == 1
    })
    .await;
    let task = sampler.task();
    tokio::time::timeout(Duration::from_secs(10), sampler.shutdown())
        .await
        .expect("shutdown does not wait for the read");
    assert!(task.is_finished());
}
