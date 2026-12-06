//! A program's hold in the program status: set by a run's end, kept in the
//! store, read back after a restart, and asked about by whatever starts a run.
//!
//! Every program here is a script a test writes into its own temporary
//! folder, the only place the manager's `CommandFinder` looks: no real
//! `claude`, `agy`, `codex`, `mise` or other installed program is found or
//! run, and the service of this file never has a limits monitor.
#![cfg(unix)]

mod common;

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use chrono::{DateTime, FixedOffset, NaiveDate, TimeDelta, Utc};
use smithagents_core::agent::AgentProgram;
use smithagents_core::event::{Event, EventKind};
use smithagents_core::ids::AgentId;
use smithagents_core::program::{
    HoldReason, ProgramHold, ProgramState, ProgramStatus, ProgramsStatus,
};
use smithagents_plugin_host::{CommandFinder, StaticSecrets};
use smithagents_server::events::EventBus;
use smithagents_server::limits::{FixedClock, WallClock};
use smithagents_server::plugins::{embedded_plugins, ManagerConfig, PluginManager};
use smithagents_server::program_hold::{hold_sentence, HoldRecord, RunEnd};
use smithagents_server::programs::{Admit, NotAdmitted, ProgramService, ProgramServiceHandle, Use};
use smithagents_server::store::Store;
use tempfile::TempDir;
use tokio::sync::broadcast::error::TryRecvError;
use tokio::sync::broadcast::Receiver;
use tokio_util::sync::CancellationToken;

// ---------------------------------------------------------------------------
// Environment

fn base() -> DateTime<Utc> {
    "2026-12-05T10:00:00Z"
        .parse()
        .unwrap_or_else(|e| panic!("the base time parses: {e}"))
}

fn minutes(n: i64) -> TimeDelta {
    TimeDelta::minutes(n)
}

fn utc() -> FixedOffset {
    FixedOffset::east_opt(0).unwrap_or_else(|| panic!("a zero offset exists"))
}

fn fixed_clock(now: DateTime<Utc>) -> Arc<FixedClock> {
    Arc::new(FixedClock::new(now, utc()))
}

/// Writes an executable stand-in `name` into `bin`: `--version` prints
/// `version_line`; anything else does nothing.
fn stand_in(bin: &Path, name: &str, version_line: &str) {
    use std::os::unix::fs::PermissionsExt;
    let path = bin.join(name);
    let body =
        format!("#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then\n  echo '{version_line}'\nfi\n");
    std::fs::write(&path, body).unwrap_or_else(|e| panic!("writes the stand-in: {e}"));
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755))
        .unwrap_or_else(|e| panic!("makes the stand-in run: {e}"));
}

/// A service over a stand-in `claude` (when `claude`), holds kept in `store`
/// and time read from `clock`, started on a bus the test is subscribed to.
struct Fx {
    service: ProgramService,
    store: Store,
    events: Receiver<Event>,
    _bin: TempDir,
    _handle: ProgramServiceHandle,
}

impl Fx {
    /// How many `programs_updated` came since the last call.
    fn updates(&mut self) -> usize {
        let mut count = 0;
        loop {
            match self.events.try_recv() {
                Ok(Event {
                    kind: EventKind::ProgramsUpdated {},
                    ..
                }) => count += 1,
                Ok(_) | Err(TryRecvError::Lagged(_)) => {}
                Err(_) => return count,
            }
        }
    }

    /// The status of `program` as the service reads it.
    async fn of(&self, program: AgentProgram) -> ProgramStatus {
        status_of(&self.service.status().await, program)
    }

    async fn hold_of(&self, program: AgentProgram) -> Option<ProgramHold> {
        self.of(program).await.hold
    }
}

fn status_of(status: &ProgramsStatus, program: AgentProgram) -> ProgramStatus {
    status
        .programs
        .iter()
        .find(|p| p.program == program)
        .cloned()
        .unwrap_or_else(|| panic!("the status lists {program:?}"))
}

async fn wait_for_update(events: &mut Receiver<Event>) {
    tokio::time::timeout(Duration::from_secs(60), async {
        while let Ok(event) = events.recv().await {
            if matches!(event.kind, EventKind::ProgramsUpdated {}) {
                return;
            }
        }
    })
    .await
    .unwrap_or_else(|e| panic!("a programs_updated within 60 s: {e}"));
}

async fn fixture(store: Store, clock: Arc<dyn WallClock>, claude: bool) -> Fx {
    let bin = TempDir::new().unwrap_or_else(|e| panic!("makes a folder: {e}"));
    if claude {
        stand_in(bin.path(), "claude", "2.1.332 (Claude Code)");
    }
    stand_in(bin.path(), "codex", "codex-cli 0.151.0");
    let bus = EventBus::new(256);
    let manager = PluginManager::start(
        Store::open_in_memory()
            .await
            .unwrap_or_else(|e| panic!("opens a store: {e}")),
        bus.clone(),
        Arc::new(StaticSecrets(Default::default())),
        embedded_plugins(),
        ManagerConfig {
            commands: CommandFinder::new(vec![bin.path().into()]),
            ..ManagerConfig::default()
        },
    )
    .await
    .unwrap_or_else(|e| panic!("starts the manager: {e}"));
    let service = ProgramService::new(manager)
        .with_holds(store.clone(), clock)
        .await
        .unwrap_or_else(|e| panic!("opens the holds: {e}"));
    let mut events = bus
        .subscribe(None)
        .unwrap_or_else(|e| panic!("subscribes: {e:?}"))
        .live;
    let handle = service.start(bus, CancellationToken::new());
    // The start's own check ends in a change; then git's, which only a
    // person's check asks for, with a stand-in of the test's own.
    wait_for_update(&mut events).await;
    stand_in(bin.path(), "git", "git version 2.47.1");
    smithagents_server::git::with_git_program(bin.path().join("git"), service.check()).await;
    let mut fx = Fx {
        service,
        store,
        events,
        _bin: bin,
        _handle: handle,
    };
    fx.updates();
    fx
}

async fn memory_fixture(clock: Arc<dyn WallClock>) -> Fx {
    let store = Store::open_in_memory()
        .await
        .unwrap_or_else(|e| panic!("opens a store: {e}"));
    fixture(store, clock, true).await
}

const CLAUDE: AgentProgram = AgentProgram::ClaudeCode;
const CODEX: AgentProgram = AgentProgram::Codex;

// ---------------------------------------------------------------------------
// The hold in the status

#[tokio::test]
async fn a_failed_run_with_a_limit_reading_is_held_and_shown_in_the_status() {
    let mut fx = memory_fixture(fixed_clock(base())).await;
    let end = RunEnd::Limit {
        resets_at: Some(base() + TimeDelta::hours(3)),
    };
    fx.service.record_run(CLAUDE, end, None).await;
    let status = fx.service.status().await;
    assert_eq!(
        status_of(&status, CLAUDE).hold,
        Some(ProgramHold {
            reason: HoldReason::Limit,
            since: base(),
            until: Some(base() + TimeDelta::hours(3)),
            probing: false,
        })
    );
    assert!(status_of(&status, AgentProgram::Agy).hold.is_none());
    assert!(status_of(&status, CODEX).hold.is_none());
    assert_eq!(fx.updates(), 1);
    fx.service.record_run(CLAUDE, end, None).await;
    assert_eq!(fx.updates(), 0, "the same ending again changes nothing");
}

#[tokio::test]
async fn a_refused_hold_reads_signed_out_and_try_again_probes() {
    let mut fx = memory_fixture(fixed_clock(base())).await;
    fx.service.record_run(CLAUDE, RunEnd::Refused, None).await;
    let held = fx.of(CLAUDE).await;
    assert_eq!(held.state, ProgramState::SignedOut);
    assert_eq!(
        held.message,
        Some(hold_sentence(CLAUDE, HoldReason::Refused))
    );
    assert_eq!(held.hold.as_ref().map(|h| h.until), Some(None));
    assert_eq!(fx.store.program_holds().await.unwrap().len(), 1);
    assert_eq!(fx.updates(), 1);

    let status = fx.service.try_again(CLAUDE).await.unwrap();
    let probing = status_of(&status, CLAUDE);
    assert_eq!(probing.state, ProgramState::Ok);
    assert_eq!(probing.hold.as_ref().map(|h| h.probing), Some(true));
    assert_eq!(fx.updates(), 1);

    let again = fx.service.try_again(CLAUDE).await.unwrap();
    assert_eq!(again, status);
    assert_eq!(fx.updates(), 0);

    fx.service.record_run(CLAUDE, RunEnd::Answered, None).await;
    assert!(fx.hold_of(CLAUDE).await.is_none());
    assert!(fx.store.program_holds().await.unwrap().is_empty());
    assert_eq!(fx.updates(), 1);
}

#[tokio::test]
async fn a_programs_other_state_wins_over_signed_out() {
    let store = Store::open_in_memory().await.unwrap();
    let fx = fixture(store, fixed_clock(base()), false).await;
    fx.service.record_run(CLAUDE, RunEnd::Refused, None).await;
    let held = fx.of(CLAUDE).await;
    assert_eq!(held.state, ProgramState::Missing);
    assert!(held.hold.is_some());
}

// ---------------------------------------------------------------------------
// A restart

async fn file_store(dir: &Path) -> Store {
    Store::open(&dir.join("smithagents.db"))
        .await
        .unwrap_or_else(|e| panic!("opens the file store: {e}"))
}

async fn fail_before_began(fx: &Fx) {
    let end = RunEnd::BeforeBegan;
    fx.service.record_run(CLAUDE, end, None).await;
}

#[tokio::test]
async fn a_hold_comes_back_after_a_restart_with_its_back_off() {
    let dir = TempDir::new().unwrap();
    let clock = fixed_clock(base());
    let fx = fixture(file_store(dir.path()).await, clock.clone(), true).await;
    fail_before_began(&fx).await;
    assert!(
        fx.hold_of(CLAUDE).await.is_none(),
        "one failed run holds nothing"
    );
    fail_before_began(&fx).await;
    clock.advance(minutes(15));
    fx.service.expire_due().await;
    fail_before_began(&fx).await;
    let before = fx.hold_of(CLAUDE).await;
    assert_eq!(
        before.as_ref().map(|h| h.until),
        Some(Some(base() + minutes(45)))
    );
    fx.store.close().await;
    drop(fx);

    let fx = fixture(file_store(dir.path()).await, clock.clone(), true).await;
    assert_eq!(fx.hold_of(CLAUDE).await, before);
    clock.advance(minutes(30));
    fx.service.expire_due().await;
    fail_before_began(&fx).await;
    let after = fx.hold_of(CLAUDE).await.unwrap();
    assert_eq!(after.until, Some(base() + minutes(45 + 60)));
    assert!(!after.probing);
}

#[tokio::test]
async fn the_count_of_runs_that_failed_before_they_began_starts_at_0_after_a_restart() {
    let dir = TempDir::new().unwrap();
    let clock = fixed_clock(base());
    let fx = fixture(file_store(dir.path()).await, clock.clone(), true).await;
    fail_before_began(&fx).await;
    fx.store.close().await;
    drop(fx);

    let fx = fixture(file_store(dir.path()).await, clock, true).await;
    fail_before_began(&fx).await;
    assert!(fx.hold_of(CLAUDE).await.is_none(), "one run does not hold");
}

fn record(reason: HoldReason, until: Option<DateTime<Utc>>) -> HoldRecord {
    HoldRecord {
        reason,
        since: base(),
        until,
        backoff_mins: 30,
        probing: false,
        under: None,
    }
}

#[tokio::test]
async fn a_hold_whose_end_passed_while_the_daemon_was_down_loads_probing() {
    let store = Store::open_in_memory().await.unwrap();
    let ended = record(HoldReason::Limit, Some(base() + minutes(5)));
    store.save_program_hold(CLAUDE, &ended).await.unwrap();
    store
        .save_program_hold(CODEX, &record(HoldReason::Refused, None))
        .await
        .unwrap();
    let clock = fixed_clock(base());
    clock.advance(minutes(10));
    let fx = fixture(store, clock, true).await;
    let claude = fx.hold_of(CLAUDE).await.unwrap();
    assert!(claude.probing);
    assert_eq!(claude.until, ended.until);
    let codex = fx.hold_of(CODEX).await.unwrap();
    assert_eq!(
        (codex.reason, codex.until, codex.probing),
        (HoldReason::Refused, None, false)
    );
}

// ---------------------------------------------------------------------------
// Setting, lifting, Try again

#[tokio::test]
async fn set_hold_and_lift_hold_publish_and_replace() {
    let mut fx = memory_fixture(fixed_clock(base())).await;
    let service = fx.service.clone();
    let set = || service.set_hold(CODEX, HoldReason::Refused, None, Some("d".into()));
    set().await.unwrap();
    let held = fx.hold_of(CODEX).await.unwrap();
    assert_eq!((held.reason, held.until), (HoldReason::Refused, None));
    let rows = fx.store.program_holds().await.unwrap();
    assert_eq!(rows[0].1.under.as_deref(), Some("d"));
    let wire = serde_json::to_string(&fx.service.status().await).unwrap();
    assert!(!wire.contains("under"), "the wire shows no `under`: {wire}");
    assert_eq!(fx.updates(), 1);
    set().await.unwrap();
    assert_eq!(fx.updates(), 0, "the same call twice publishes once");

    let until = base() + minutes(20);
    let replace = fx
        .service
        .set_hold(CODEX, HoldReason::Failing, Some(until), None);
    replace.await.unwrap();
    let held = fx.hold_of(CODEX).await.unwrap();
    assert_eq!(
        (held.reason, held.until),
        (HoldReason::Failing, Some(until))
    );
    let rows = fx.store.program_holds().await.unwrap();
    assert_eq!((rows.len(), rows[0].1.under.clone()), (1, None));
    assert_eq!(fx.updates(), 1);

    fx.service.lift_hold(CODEX).await.unwrap();
    assert!(fx.hold_of(CODEX).await.is_none());
    assert!(fx.store.program_holds().await.unwrap().is_empty());
    assert_eq!(fx.updates(), 1);
    fx.service.lift_hold(CODEX).await.unwrap();
    assert_eq!(fx.updates(), 0);
}

#[tokio::test]
async fn try_again_refuses_to_lift_a_reason_it_does_not_lift() {
    let mut fx = memory_fixture(fixed_clock(base())).await;
    fx.service
        .set_hold(CODEX, HoldReason::Unrecognised, None, None)
        .await
        .unwrap();
    fx.updates();
    let before = fx.hold_of(CODEX).await;
    fx.service.try_again(CODEX).await.unwrap();
    let after = fx.hold_of(CODEX).await;
    assert_eq!(after, before);
    assert!(!after.unwrap().probing);
    assert_eq!(fx.updates(), 0);
}

// ---------------------------------------------------------------------------
// What may start

#[tokio::test]
async fn a_hold_of_one_program_leaves_the_others_alone() {
    let fx = memory_fixture(fixed_clock(base())).await;
    let until = Some(base() + minutes(15));
    fx.service
        .set_hold(CODEX, HoldReason::Failing, until, None)
        .await
        .unwrap();
    assert!(matches!(
        fx.service.admit(CLAUDE, Use::Message),
        Ok(Admit::Free)
    ));
    let held = fx.service.held_programs();
    assert_eq!(held.blocked, [CODEX].into_iter().collect());
    assert_eq!(held.timed, [CODEX].into_iter().collect());
    assert!(held.probing.is_empty());
}

fn probe(admitted: Result<Admit, NotAdmitted>) -> smithagents_server::programs::ProbeClaim {
    match admitted {
        Ok(Admit::Probe(claim)) => claim,
        other => panic!("a probe's claim was expected, got {other:?}"),
    }
}

#[tokio::test]
async fn admit_follows_the_holds_rules() {
    let clock = fixed_clock(base());
    let fx = fixture(Store::open_in_memory().await.unwrap(), clock.clone(), true).await;
    let until = Some(base() + minutes(15));
    let held = fx.service.set_hold(CODEX, HoldReason::Failing, until, None);
    held.await.unwrap();
    for use_ in [Use::Message, Use::Polish, Use::Start] {
        match fx.service.admit(CODEX, use_) {
            Err(NotAdmitted::Held { reason, sentence }) => {
                assert_eq!(reason, HoldReason::Failing);
                assert_eq!(sentence, hold_sentence(CODEX, reason));
            }
            other => panic!("{use_:?} of a held program: {other:?}"),
        }
    }
    clock.advance(minutes(15));
    fx.service.expire_due().await;
    assert!(matches!(
        fx.service.admit(CODEX, Use::Message),
        Ok(Admit::Free)
    ));
    assert!(matches!(
        fx.service.admit(CODEX, Use::Polish),
        Ok(Admit::Free)
    ));
    assert_eq!(
        fx.service.held_programs().probing,
        [CODEX].into_iter().collect()
    );

    let claim = probe(fx.service.admit(CODEX, Use::Start));
    assert!(matches!(
        fx.service.admit(CODEX, Use::Start),
        Err(NotAdmitted::ProbeBusy)
    ));
    assert_eq!(
        fx.service.held_programs().blocked,
        [CODEX].into_iter().collect()
    );
    drop(claim);
    assert!(fx.service.held_programs().blocked.is_empty());

    let (a, b) = (AgentId::new(), AgentId::new());
    let mut claim = probe(fx.service.admit(CODEX, Use::Start));
    claim.bind(a);
    claim.commit();
    for (agent, still_claimed) in [(None, true), (Some(b), true), (Some(a), false)] {
        let end = RunEnd::NotCounted;
        fx.service.record_run(CODEX, end, agent).await;
        let blocked = !fx.service.held_programs().blocked.is_empty();
        assert_eq!(
            blocked, still_claimed,
            "an ending of {agent:?} that counts nothing"
        );
    }
    assert_eq!(
        fx.service.held_programs().probing,
        [CODEX].into_iter().collect()
    );

    let mut claim = probe(fx.service.admit(CODEX, Use::Start));
    claim.bind(a);
    claim.commit();
    fx.service.record_run(CODEX, RunEnd::Answered, None).await;
    assert!(
        fx.hold_of(CODEX).await.is_none(),
        "a counted ending decides"
    );
    assert!(matches!(
        fx.service.admit(CODEX, Use::Start),
        Ok(Admit::Free)
    ));
    assert_eq!(fx.service.held_programs(), Default::default());
}

#[tokio::test]
async fn a_probe_whose_run_ended_before_its_commit_is_not_left_claimed() {
    let clock = fixed_clock(base());
    let store = Store::open_in_memory().await.unwrap();
    let fx = fixture(store, clock.clone(), true).await;
    let until = Some(base() + minutes(15));
    let held = fx.service.set_hold(CODEX, HoldReason::Failing, until, None);
    held.await.unwrap();
    clock.advance(minutes(15));
    fx.service.expire_due().await;
    let a = AgentId::new();
    let mut claim = probe(fx.service.admit(CODEX, Use::Start));
    claim.bind(a);
    let end = RunEnd::NotCounted;
    fx.service.record_run(CODEX, end, Some(a)).await;
    claim.commit();
    assert!(matches!(
        fx.service.admit(CODEX, Use::Start),
        Ok(Admit::Probe(_))
    ));
}

#[tokio::test]
async fn a_hold_needs_no_limits_monitor() {
    let fx = memory_fixture(fixed_clock(base())).await;
    fx.service.record_run(CLAUDE, RunEnd::Refused, None).await;
    assert!(matches!(
        fx.service.admit(CLAUDE, Use::Message),
        Err(NotAdmitted::Held { .. })
    ));
    fx.service.try_again(CLAUDE).await.unwrap();
    assert!(matches!(
        fx.service.admit(CLAUDE, Use::Message),
        Ok(Admit::Free)
    ));
    assert!(matches!(
        fx.service.admit(CLAUDE, Use::Start),
        Ok(Admit::Probe(_))
    ));
}

// ---------------------------------------------------------------------------
// The timer

/// The tokio clock's time since `start`, added to `base`: moves only when a
/// test advances tokio's paused clock.
struct FollowingClock {
    base: DateTime<Utc>,
    start: tokio::time::Instant,
    calendar: FixedClock,
}

impl WallClock for FollowingClock {
    fn now(&self) -> DateTime<Utc> {
        let since = tokio::time::Instant::now().duration_since(self.start);
        let since = TimeDelta::from_std(since).unwrap_or_else(|e| panic!("a span in range: {e}"));
        self.base + since
    }

    fn local_date(&self, at: DateTime<Utc>) -> NaiveDate {
        self.calendar.local_date(at)
    }

    fn start_of(&self, date: NaiveDate) -> DateTime<Utc> {
        self.calendar.start_of(date)
    }
}

/// Keeps a paused tokio clock still while held: tokio does not auto-advance
/// it while a blocking task runs, so it moves only when a test calls
/// `advance`.
struct Frozen {
    _release: std::sync::mpsc::Sender<()>,
}

fn freeze() -> Frozen {
    let (tx, rx) = std::sync::mpsc::channel::<()>();
    tokio::task::spawn_blocking(move || {
        let _ = rx.recv();
    });
    Frozen { _release: tx }
}

/// Lets the timer's task and the store's thread run, a short real while at a
/// time, until a `programs_updated` is there or `tries` are used.
async fn settle(fx: &mut Fx, tries: u32) -> usize {
    for _ in 0..tries {
        tokio::task::yield_now().await;
        let count = fx.updates();
        if count > 0 {
            return count;
        }
        let _ = tokio::task::spawn_blocking(|| std::thread::sleep(Duration::from_millis(2))).await;
    }
    0
}

#[tokio::test]
async fn expire_due_publishes_once_and_the_timer_does_it_by_itself() {
    let store = Store::open_in_memory().await.unwrap();
    let clock = Arc::new(FollowingClock {
        base: base(),
        start: tokio::time::Instant::now(),
        calendar: FixedClock::new(base(), utc()),
    });
    let mut fx = fixture(store, clock, true).await;
    tokio::time::pause();
    let _frozen = freeze();

    // With no hold the timer sleeps and publishes nothing.
    tokio::time::advance(Duration::from_secs(3600)).await;
    assert_eq!(settle(&mut fx, 20).await, 0);

    let held = fx.service.set_hold(
        CODEX,
        HoldReason::Failing,
        Some(base() + TimeDelta::hours(3)),
        None,
    );
    held.await.unwrap();
    assert_eq!(fx.updates(), 1);
    tokio::time::advance(Duration::from_secs(3600)).await;
    assert_eq!(settle(&mut fx, 20).await, 0, "not yet");
    assert!(!fx.hold_of(CODEX).await.unwrap().probing);

    tokio::time::advance(Duration::from_secs(2 * 3600 + 5)).await;
    assert_eq!(settle(&mut fx, 2000).await, 1, "the timer made it probing");
    assert!(fx.hold_of(CODEX).await.unwrap().probing);
    assert_eq!(settle(&mut fx, 20).await, 0, "and published once");
    fx.service.expire_due().await;
    assert_eq!(
        fx.updates(),
        0,
        "expire_due with nothing due publishes nothing"
    );
}

// ---------------------------------------------------------------------------
// The log

#[tokio::test]
async fn a_holds_beginning_and_end_are_logged_without_a_programs_words() {
    let logs = common::logs::logs();
    let fx = memory_fixture(fixed_clock(base())).await;
    let marker = "a-made-up-marker-for-the-log-test";
    // No other test holds agy, so the shared capture's lines naming it are
    // this test's own.
    let agy = AgentProgram::Agy;
    let held = fx
        .service
        .set_hold(agy, HoldReason::Refused, None, Some(marker.into()));
    held.await.unwrap();
    assert!(
        !logs
            .lines_with(&["WARN", agy.name(), "refused", "a program is held"])
            .is_empty(),
        "the beginning is a warn naming the program and the reason"
    );
    fx.service.lift_hold(agy).await.unwrap();
    assert!(
        !logs
            .lines_with(&["INFO", agy.name(), "no longer held"])
            .is_empty(),
        "the end is an info"
    );
    assert!(
        !logs.text().contains(marker),
        "nothing of `under` is logged"
    );
    assert!(
        !logs.text().contains("refused its sign-in"),
        "no sentence is logged"
    );
}

#[tokio::test]
async fn a_committed_probe_stays_claimed_through_a_hold_set_and_a_try_again() {
    let clock = fixed_clock(base());
    let fx = fixture(Store::open_in_memory().await.unwrap(), clock.clone(), true).await;
    let until = Some(base() + minutes(15));
    let held = fx.service.set_hold(CODEX, HoldReason::Failing, until, None);
    held.await.unwrap();
    clock.advance(minutes(15));
    fx.service.expire_due().await;
    let a = AgentId::new();
    let mut claim = probe(fx.service.admit(CODEX, Use::Start));
    claim.bind(a);
    claim.commit();

    // A hold set from outside while the probe's run goes, then Try again.
    let held = fx.service.set_hold(CODEX, HoldReason::Refused, None, None);
    held.await.unwrap();
    fx.service.try_again(CODEX).await.unwrap();
    assert!(matches!(
        fx.service.admit(CODEX, Use::Start),
        Err(NotAdmitted::ProbeBusy)
    ));

    let end = RunEnd::NotCounted;
    fx.service.record_run(CODEX, end, Some(a)).await;
    assert!(matches!(
        fx.service.admit(CODEX, Use::Start),
        Ok(Admit::Probe(_))
    ));
}
