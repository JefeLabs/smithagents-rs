//! A program's hold in the program status: set by a run's end, kept in the
//! store, read back after a restart, and asked about by whatever starts a run.
//!
//! Every program here is a script a test writes into its own temporary
//! folder, the only place the manager's `CommandFinder` looks: no real
//! `claude`, `agy`, `codex`, `mise` or other installed program is found or
//! run, and the service of this file never has a limits monitor.
#![cfg(unix)]

mod common;

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use async_trait::async_trait;
use chrono::{DateTime, FixedOffset, NaiveDate, TimeDelta, Utc};
use futures::stream::BoxStream;
use smithagents_core::agent::{AddSourceControl, Agent, AgentProgram, AgentState, Repo, Role};
use smithagents_core::event::{Event, EventKind};
use smithagents_core::ids::{AgentId, IntentId};
use smithagents_core::intent::{AnswerInput, CreateIntentRequest, Phase, SeedInput};
use smithagents_core::limits::{PlanStatus, RateLimitReading};
use smithagents_core::program::{
    HoldReason, ProgramHold, ProgramState, ProgramStatus, ProgramsStatus,
};
use smithagents_plugin_host::{CommandFinder, StaticSecrets};
use smithagents_server::events::{DeltaHub, EventBus};
use smithagents_server::harness::claude_parser::parse_events;
use smithagents_server::harness::fake::FakeHarness;
use smithagents_server::harness::{
    Harness, HarnessError, HarnessEvent, KeySource, Refusal, StructuredRequest, StructuredResult,
    TurnRequest,
};
use smithagents_server::intents::{IntentService, IntentServiceConfig};
use smithagents_server::limits::{FixedClock, LimitsMonitor, ScriptedProbe, WallClock};
use smithagents_server::paths::Paths;
use smithagents_server::plugins::{embedded_plugins, ManagerConfig, PluginManager};
use smithagents_server::program_hold::{hold_sentence, HoldRecord, RunEnd};
use smithagents_server::programs::{Admit, NotAdmitted, ProgramService, ProgramServiceHandle, Use};
use smithagents_server::repo_coord::RepoCoordinator;
use smithagents_server::secrets::{AgentEnv, AgentEnvSource};
use smithagents_server::service::{
    AgentService, AgentServiceConfig, CreateAgentOptions, ServiceError,
};
use smithagents_server::sign_ins::turn::{TurnEnded, TurnRefusal, TurnSignal};
use smithagents_server::store::Store;
use smithagents_server::tasks::TaskScope;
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
/// `version_line`; anything else does nothing. Written and warmed through the
/// tree's helper, so a first start under load is not slow.
fn stand_in(bin: &Path, name: &str, version_line: &str) {
    let body = format!("if [ \"$1\" = \"--version\" ]; then\n  echo '{version_line}'\nfi");
    smithagents_test_support::shell_script(&bin.join(name), &body);
}

/// A service over a stand-in `claude` (when `claude`), holds kept in `store`
/// and time read from `clock`, started on a bus the test is subscribed to.
struct Fx {
    service: ProgramService,
    store: Store,
    events: Receiver<Event>,
    bus: EventBus,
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
    let handle = service.start(bus.clone(), CancellationToken::new());
    // The start's own check ends in a change; then git's, which only a
    // person's check asks for, with a stand-in of the test's own.
    wait_for_update(&mut events).await;
    stand_in(bin.path(), "git", "git version 2.47.1");
    smithagents_server::git::with_git_program(bin.path().join("git"), service.check()).await;
    let mut fx = Fx {
        service,
        store,
        events,
        bus,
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
        Some(hold_sentence(CLAUDE, HoldReason::Refused, false))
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

/// A second connection to the store's file, to write and read a row as a
/// newer daemon would.
async fn raw_pool(dir: &Path) -> Result<sqlx::SqlitePool, sqlx::Error> {
    let options = sqlx::sqlite::SqliteConnectOptions::new().filename(dir.join("smithagents.db"));
    sqlx::SqlitePool::connect_with(options).await
}

/// A timed hold of `program` whose reason is a word this build does not know
/// (the column is text), ending five minutes after `base()`.
async fn write_newer_hold(pool: &sqlx::SqlitePool, program: &str) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO program_holds (program, reason, since, until, backoff_mins, probing, under) \
         VALUES (?, 'next_reason', '2026-12-05T10:00:00.000000000Z', \
         '2026-12-05T10:05:00.000000000Z', 15, 0, 'a-made-up-digest')",
    )
    .bind(program)
    .execute(pool)
    .await?;
    Ok(())
}

/// The stored row of `program`, every column as text (`None`: no row).
async fn stored_row(
    pool: &sqlx::SqlitePool,
    program: &str,
) -> Result<Option<Vec<String>>, sqlx::Error> {
    type Row = (String, String, Option<String>, i64, i64, Option<String>);
    let row: Option<Row> = sqlx::query_as(
        "SELECT reason, since, until, backoff_mins, probing, under FROM program_holds \
         WHERE program = ?",
    )
    .bind(program)
    .fetch_optional(pool)
    .await?;
    Ok(row.map(|(reason, since, until, backoff, probing, under)| {
        vec![
            reason,
            since,
            until.unwrap_or_default(),
            backoff.to_string(),
            probing.to_string(),
            under.unwrap_or_default(),
        ]
    }))
}

#[tokio::test]
async fn a_hold_with_a_reason_this_build_does_not_know_is_never_rewritten() {
    assert_eq!(base().to_rfc3339(), "2026-12-05T10:00:00+00:00");
    let dir = TempDir::new().unwrap();
    let store = file_store(dir.path()).await;
    let pool = raw_pool(dir.path()).await.unwrap();
    write_newer_hold(&pool, "codex").await.unwrap();
    let written = stored_row(&pool, "codex").await.unwrap();
    assert_eq!(written.as_ref().map(|r| r[0].as_str()), Some("next_reason"));

    let clock = fixed_clock(base());
    let fx = fixture(store, clock.clone(), true).await;
    let held = fx.hold_of(CODEX).await.unwrap();
    assert_eq!(held.reason, HoldReason::Unrecognised);
    assert!(!held.probing);

    // The hold's end: the program probes in memory, the row is as it was.
    clock.advance(minutes(10));
    fx.service.expire_due().await;
    assert!(fx.hold_of(CODEX).await.unwrap().probing);
    assert_eq!(stored_row(&pool, "codex").await.unwrap(), written);

    // A run that ends without the program's fault decides nothing.
    let ended = RunEnd::NotCounted;
    fx.service.record_run(CODEX, ended, None).await;
    assert_eq!(stored_row(&pool, "codex").await.unwrap(), written);

    // A lift removes the row.
    fx.service.lift_hold(CODEX).await.unwrap();
    assert_eq!(stored_row(&pool, "codex").await.unwrap(), None);
}

#[tokio::test]
async fn a_failed_probe_of_a_hold_with_a_newer_word_holds_again_with_a_known_one() {
    let dir = TempDir::new().unwrap();
    let store = file_store(dir.path()).await;
    let pool = raw_pool(dir.path()).await.unwrap();
    write_newer_hold(&pool, "codex").await.unwrap();
    let clock = fixed_clock(base());
    let fx = fixture(store, clock.clone(), true).await;
    clock.advance(minutes(10));
    fx.service.expire_due().await;

    // The failure is this build's own reading: a known reason, which replaces
    // the newer word's row (the next back-off from the stored 15 minutes).
    let ended = RunEnd::BeforeBegan;
    fx.service.record_run(CODEX, ended, None).await;
    let again = fx.hold_of(CODEX).await.unwrap();
    assert_eq!((again.reason, again.probing), (HoldReason::Failing, false));
    let row = stored_row(&pool, "codex").await.unwrap().unwrap();
    assert_eq!(row[0], "failing");
    assert_eq!(row[3], "30");
}

#[tokio::test]
async fn a_known_reason_replaces_a_row_that_holds_a_newer_word() {
    let dir = TempDir::new().unwrap();
    let store = file_store(dir.path()).await;
    let pool = raw_pool(dir.path()).await.unwrap();
    write_newer_hold(&pool, "codex").await.unwrap();
    let fx = fixture(store, fixed_clock(base()), true).await;

    let held = fx.service.set_hold(CODEX, HoldReason::Refused, None, None);
    held.await.unwrap();
    let row = stored_row(&pool, "codex").await.unwrap().unwrap();
    assert_eq!(row[0], "refused");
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
    // A newer daemon's word is stored by that daemon: `set_hold` never writes one.
    let dir = TempDir::new().unwrap();
    let store = file_store(dir.path()).await;
    let pool = raw_pool(dir.path()).await.unwrap();
    write_newer_hold(&pool, "codex").await.unwrap();
    let mut fx = fixture(store, fixed_clock(base()), true).await;
    fx.updates();
    let before = fx.hold_of(CODEX).await;
    assert_eq!(
        before.as_ref().map(|h| h.reason),
        Some(HoldReason::Unrecognised)
    );
    fx.service.try_again(CODEX).await.unwrap();
    let after = fx.hold_of(CODEX).await;
    assert_eq!(after, before);
    assert!(!after.unwrap().probing);
    assert_eq!(fx.updates(), 0);
}

#[tokio::test]
async fn setting_a_hold_of_a_word_this_build_does_not_know_writes_and_publishes_nothing() {
    let mut fx = memory_fixture(fixed_clock(base())).await;
    fx.updates();
    fx.service
        .set_hold(CODEX, HoldReason::Unrecognised, None, None)
        .await
        .unwrap();
    assert!(fx.hold_of(CODEX).await.is_none());
    assert!(fx.store.program_holds().await.unwrap().is_empty());
    assert_eq!(fx.updates(), 0);
}

#[tokio::test]
async fn try_again_lifts_what_the_design_says_it_lifts() {
    // Held on the program's timed or untimed hold, each in a service of its
    // own: only `account_on_hold` and `organization` (E1's `refused`, `limit`
    // and `failing` are covered above) start a probe.
    for (reason, lifted) in [
        (HoldReason::AccountOnHold, true),
        (HoldReason::Organization, true),
        (HoldReason::SignedOut, false),
        (HoldReason::OtherSignIn, false),
        (HoldReason::Gone, false),
    ] {
        let mut fx = memory_fixture(fixed_clock(base())).await;
        fx.service
            .set_hold(CLAUDE, reason, None, Some("check:abc".into()))
            .await
            .unwrap();
        fx.updates();
        let before = fx.hold_of(CLAUDE).await;
        fx.service.try_again(CLAUDE).await.unwrap();
        let after = fx.hold_of(CLAUDE).await.unwrap();
        assert_eq!(after.probing, lifted, "{reason:?}");
        if lifted {
            assert_eq!(fx.updates(), 1, "{reason:?}");
        } else {
            assert_eq!(Some(after), before, "{reason:?}");
            assert_eq!(fx.updates(), 0, "{reason:?}: nothing is published");
        }
    }
    // A stored word this build does not know is not lifted either.
    let dir = TempDir::new().unwrap();
    let store = file_store(dir.path()).await;
    let pool = raw_pool(dir.path()).await.unwrap();
    write_newer_hold(&pool, "claude_code").await.unwrap();
    let mut fx = fixture(store, fixed_clock(base()), true).await;
    fx.updates();
    let before = fx.hold_of(CLAUDE).await;
    fx.service.try_again(CLAUDE).await.unwrap();
    assert_eq!(fx.hold_of(CLAUDE).await, before);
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
                assert_eq!(sentence, hold_sentence(CODEX, reason, false));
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
    // A probe's claim stops a second start only: a person's message and a
    // polish pass are still let through (each is a probe too).
    for use_ in [Use::Message, Use::Polish] {
        assert!(
            matches!(fx.service.admit(CODEX, use_), Ok(Admit::Free)),
            "{use_:?} while a probe's claim is in flight"
        );
    }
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

/// A computer that sleeps stops tokio's clock but not the calendar: the hold
/// ends within a minute of its time, not after the whole wait it began with.
#[tokio::test]
async fn a_timed_holds_timer_wakes_within_a_minute_of_a_computer_waking() {
    let clock = fixed_clock(base());
    let mut fx = memory_fixture(clock.clone()).await;
    tokio::time::pause();
    let _frozen = freeze();

    let until = Some(base() + TimeDelta::hours(3));
    let held = fx.service.set_hold(CODEX, HoldReason::Failing, until, None);
    held.await.unwrap();
    assert_eq!(fx.updates(), 1);

    // Let the timer read the hold and park, then move the calendar past
    // `until`; tokio's own clock does not move.
    assert_eq!(settle(&mut fx, 20).await, 0, "the timer parks");
    clock.advance(TimeDelta::hours(4));
    assert_eq!(settle(&mut fx, 20).await, 0, "nothing woke the timer yet");
    assert!(!fx.hold_of(CODEX).await.unwrap().probing);

    tokio::time::advance(Duration::from_secs(61)).await;
    assert_eq!(settle(&mut fx, 2000).await, 1, "the timer made it probing");
    assert!(fx.hold_of(CODEX).await.unwrap().probing);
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
    for owned in [false, true] {
        assert!(
            !logs
                .text()
                .contains(&hold_sentence(agy, HoldReason::Refused, owned)),
            "no sentence is logged"
        );
    }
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

// ---------------------------------------------------------------------------
// Compare-and-set and compare-and-lift

fn d0() -> Option<String> {
    Some("check:d0".to_string())
}

#[tokio::test]
async fn lift_hold_if_lifts_only_the_hold_that_matches() {
    let mut fx = memory_fixture(fixed_clock(base())).await;
    let service = fx.service.clone();
    service
        .set_hold(CLAUDE, HoldReason::SignedOut, None, d0())
        .await
        .unwrap();
    assert_eq!(fx.updates(), 1);
    let refused = |r: &HoldRecord| r.reason == HoldReason::Refused;
    assert!(!service.lift_hold_if(CLAUDE, refused).await.unwrap());
    assert_eq!(fx.updates(), 0, "nothing published");
    assert!(fx.hold_of(CLAUDE).await.is_some());
    let signed_out = |r: &HoldRecord| r.reason == HoldReason::SignedOut;
    assert!(service.lift_hold_if(CLAUDE, signed_out).await.unwrap());
    assert!(fx.hold_of(CLAUDE).await.is_none());
    assert!(fx.store.program_holds().await.unwrap().is_empty());
    assert_eq!(fx.updates(), 1);
    assert!(
        !service.lift_hold_if(CLAUDE, |_| true).await.unwrap(),
        "no hold: false"
    );
    assert_eq!(fx.updates(), 0);
}

#[tokio::test]
async fn set_hold_if_does_not_replace_a_hold_that_changed_since_it_was_read() {
    let fx = memory_fixture(fixed_clock(base())).await;
    let until = Some(base() + minutes(30));
    let service = fx.service.clone();
    service
        .set_hold(CLAUDE, HoldReason::Limit, until, None)
        .await
        .unwrap();
    let not_e1s = |held: Option<&HoldRecord>| {
        held.is_none_or(|r| !matches!(r.reason, HoldReason::Limit | HoldReason::Failing))
    };
    let set = service
        .set_hold_if(CLAUDE, not_e1s, HoldReason::Gone, None, d0())
        .await
        .unwrap();
    assert!(!set);
    let kept = service.hold_record(CLAUDE).unwrap();
    assert_eq!((kept.reason, kept.under), (HoldReason::Limit, None));
    let none = |held: Option<&HoldRecord>| held.is_none();
    let set = service
        .set_hold_if(CODEX, none, HoldReason::Gone, None, d0())
        .await
        .unwrap();
    assert!(set);
    assert_eq!(service.hold_record(CODEX).unwrap().under, d0());
    let stored = fx.store.program_holds().await.unwrap();
    assert_eq!(stored.len(), 2, "one row each");
}

#[tokio::test]
async fn the_same_hold_set_twice_publishes_once_and_a_committed_probe_claim_survives_a_lift() {
    let clock = fixed_clock(base());
    let mut fx = fixture(Store::open_in_memory().await.unwrap(), clock.clone(), true).await;
    let service = fx.service.clone();
    let any = |_: Option<&HoldRecord>| true;
    let first = service
        .set_hold_if(CODEX, any, HoldReason::Refused, None, d0())
        .await;
    assert!(first.unwrap());
    assert_eq!(fx.updates(), 1);
    let again = service
        .set_hold_if(CODEX, any, HoldReason::Refused, None, d0())
        .await;
    assert!(!again.unwrap(), "nothing changed");
    assert_eq!(fx.updates(), 0, "published once in all");

    // A committed probe claim stays through a lift (decision 144): a hold set
    // afterwards that reaches its end meets the claim still there.
    let until = Some(base() + minutes(15));
    service
        .set_hold(CODEX, HoldReason::Failing, until, None)
        .await
        .unwrap();
    clock.advance(minutes(15));
    service.expire_due().await;
    let agent = AgentId::new();
    let mut claim = probe(service.admit(CODEX, Use::Start));
    claim.bind(agent);
    claim.commit();
    assert!(service.lift_hold_if(CODEX, |_| true).await.unwrap());
    assert!(service.hold_record(CODEX).is_none());
    service
        .set_hold(CODEX, HoldReason::Failing, until, None)
        .await
        .unwrap();
    clock.advance(minutes(15));
    service.expire_due().await;
    assert!(matches!(
        service.admit(CODEX, Use::Start),
        Err(NotAdmitted::ProbeBusy)
    ));
    service
        .record_run(CODEX, RunEnd::NotCounted, Some(agent))
        .await;
    assert!(matches!(
        service.admit(CODEX, Use::Start),
        Ok(Admit::Probe(_))
    ));
}

#[tokio::test]
async fn set_hold_if_over_a_probing_untimed_hold_of_the_same_reason_leaves_it_probing() {
    let mut fx = memory_fixture(fixed_clock(base())).await;
    let service = fx.service.clone();
    let under = Some("turn:abc".to_string());
    let any = |_: Option<&HoldRecord>| true;
    service
        .set_hold_if(CLAUDE, any, HoldReason::Refused, None, under.clone())
        .await
        .unwrap();
    service.try_again(CLAUDE).await.unwrap(); // a person's Try again: probing
    assert!(service.hold_record(CLAUDE).unwrap().probing);
    fx.updates();
    let rows = fx.store.program_holds().await.unwrap();
    let again = service
        .set_hold_if(CLAUDE, any, HoldReason::Refused, None, under)
        .await;
    assert!(!again.unwrap(), "no write");
    assert!(service.hold_record(CLAUDE).unwrap().probing);
    assert_eq!(fx.updates(), 0, "no publish");
    assert_eq!(fx.store.program_holds().await.unwrap(), rows);
}

// ---------------------------------------------------------------------------
// A run's end reaches the hold

/// A harness whose turns fail before their stream as a test says, and are
/// otherwise the scripted fake's; a structured run is the fake's too.
struct RunHarness {
    fake: FakeHarness,
    before_stream: Mutex<VecDeque<HarnessError>>,
    store: Store,
    /// The next turn panics inside the harness.
    panic_next: AtomicBool,
    /// The next turn closes the store before its stream, so the turn's own
    /// store calls fail.
    close_store_next: AtomicBool,
    /// While set, a turn waits at the gate before anything else, until the
    /// test lets it through.
    gated: AtomicBool,
    gate: tokio::sync::Semaphore,
    /// Turns that reached the harness, counted on entry.
    entered: AtomicUsize,
}

impl RunHarness {
    /// From now on a turn waits at the gate.
    fn close_gate(&self) {
        self.gated.store(true, Ordering::SeqCst);
    }

    /// Lets one waiting turn through.
    fn let_one_through(&self) {
        self.gate.add_permits(1);
    }

    fn fail_next(&self, error: HarnessError) {
        let mut queue = self
            .before_stream
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        queue.push_back(error);
    }

    fn next_error(&self) -> Option<HarnessError> {
        let mut queue = self
            .before_stream
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        queue.pop_front()
    }
}

#[async_trait]
impl Harness for RunHarness {
    async fn run_turn(
        &self,
        req: TurnRequest,
    ) -> Result<BoxStream<'static, HarnessEvent>, HarnessError> {
        self.entered.fetch_add(1, Ordering::SeqCst);
        if self.gated.load(Ordering::SeqCst) {
            if let Ok(permit) = self.gate.acquire().await {
                permit.forget();
            }
        }
        assert!(
            !self.panic_next.swap(false, Ordering::SeqCst),
            "a made-up panic inside the harness"
        );
        if self.close_store_next.swap(false, Ordering::SeqCst) {
            self.store.close().await;
        }
        match self.next_error() {
            Some(error) => Err(error),
            None => self.fake.run_turn(req).await,
        }
    }

    async fn run_structured(
        &self,
        req: StructuredRequest,
    ) -> Result<StructuredResult, HarnessError> {
        self.fake.run_structured(req).await
    }
}

/// Real agent and intent services over [`RunHarness`], connected to the
/// program service of `fx`; no limits monitor unless asked for.
struct Runs {
    fx: Fx,
    clock: Arc<FixedClock>,
    agents: AgentService,
    intents: IntentService,
    harness: Arc<RunHarness>,
    fake: FakeHarness,
    tasks: TaskScope,
    repo: Repo,
    _tmp: TempDir,
}

async fn runs_with(turns: Vec<Vec<HarnessEvent>>, with_limits: bool) -> Runs {
    runs_from(FakeHarness::scripted(turns), with_limits).await
}

async fn runs_from(fake: FakeHarness, with_limits: bool) -> Runs {
    runs_sourced(fake, with_limits, None).await
}

async fn runs_sourced(
    fake: FakeHarness,
    with_limits: bool,
    agent_env: Option<Arc<dyn AgentEnvSource>>,
) -> Runs {
    let tmp = TempDir::new().unwrap_or_else(|e| panic!("makes a folder: {e}"));
    let clock = fixed_clock(base());
    let store = Store::open_in_memory()
        .await
        .unwrap_or_else(|e| panic!("opens a store: {e}"));
    let fx = fixture(store.clone(), clock.clone(), true).await;
    let paths = Paths {
        home: tmp.path().join("home"),
    };
    paths
        .ensure_dirs()
        .unwrap_or_else(|e| panic!("makes the home: {e}"));
    let harness = Arc::new(RunHarness {
        fake: fake.clone(),
        before_stream: Mutex::default(),
        store: store.clone(),
        panic_next: AtomicBool::new(false),
        close_store_next: AtomicBool::new(false),
        gated: AtomicBool::new(false),
        gate: tokio::sync::Semaphore::new(0),
        entered: AtomicUsize::new(0),
    });
    let bus = fx.bus.clone();
    let tasks = TaskScope::new();
    let limits = with_limits.then(|| {
        LimitsMonitor::new(
            store.clone(),
            bus.clone(),
            paths.home.clone(),
            Arc::new(ScriptedProbe::plenty()),
            clock.clone(),
            None,
        )
    });
    let agents = AgentService::new(AgentServiceConfig {
        store: store.clone(),
        bus: bus.clone(),
        deltas: DeltaHub::new(),
        harness: harness.clone(),
        paths: paths.clone(),
        quiet_after: Duration::from_secs(3600),
        tasks: tasks.clone(),
        repo_coord: RepoCoordinator::new(store.clone(), paths.clone()),
        limits,
        programs: Some(fx.service.clone()),
        agent_env,
    });
    let intents = IntentService::new(IntentServiceConfig {
        store,
        bus,
        harness: harness.clone(),
        agents: agents.clone(),
        paths,
        kicker: None,
        tasks: tasks.clone(),
    });
    let dir = tmp.path().join("repo");
    common::init_repo(&dir);
    let repo = agents
        .add_repo(&dir, AddSourceControl::Git)
        .await
        .unwrap_or_else(|e| panic!("adds the repository: {e}"));
    Runs {
        fx,
        clock,
        agents,
        intents,
        harness,
        fake,
        tasks,
        repo,
        _tmp: tmp,
    }
}

async fn runs(turns: Vec<Vec<HarnessEvent>>) -> Runs {
    runs_with(turns, false).await
}

fn text(words: &str) -> HarnessEvent {
    HarnessEvent::AssistantText { text: words.into() }
}

fn tool() -> HarnessEvent {
    HarnessEvent::ToolUse {
        name: "Read".into(),
        summary: "a file".into(),
    }
}

fn failed(message: &str) -> HarnessEvent {
    HarnessEvent::Failed {
        message: message.into(),
    }
}

fn errored() -> HarnessEvent {
    HarnessEvent::TurnCompleted {
        session_id: "s1".into(),
        is_error: true,
        result_text: Some("the run failed".into()),
    }
}

fn completed() -> HarnessEvent {
    HarnessEvent::TurnCompleted {
        session_id: "s1".into(),
        is_error: false,
        result_text: Some("done".into()),
    }
}

fn reading(status: PlanStatus, resets_at: Option<DateTime<Utc>>) -> HarnessEvent {
    HarnessEvent::RateLimit(RateLimitReading {
        status,
        window: "five_hour".into(),
        resets_at,
        utilization: Some(1.0),
    })
}

impl Runs {
    async fn agent(&self) -> Agent {
        self.agents
            .create_agent(self.repo.id)
            .await
            .unwrap_or_else(|e| panic!("makes an agent: {e}"))
    }

    async fn wait_idle(&self, id: AgentId) {
        tokio::time::timeout(Duration::from_secs(60), async {
            while self.agents.turn_in_flight(id) {
                tokio::time::sleep(Duration::from_millis(2)).await;
            }
        })
        .await
        .unwrap_or_else(|e| panic!("the turn ends within 60 s: {e}"));
    }

    /// Sends a message to `agent` and waits until its turn has ended and the
    /// agent is released.
    async fn turn(&self, agent: &Agent) {
        let sent = self.agents.send_message(agent.id, "go".into()).await;
        sent.unwrap_or_else(|e| panic!("the message is accepted: {e}"));
        self.wait_idle(agent.id).await;
    }

    /// The next scripted turn, on an agent of its own.
    async fn next_turn(&self) -> Agent {
        let agent = self.agent().await;
        self.turn(&agent).await;
        agent
    }

    async fn state_of(&self, agent: &Agent) -> AgentState {
        let kept = self.fx.store.get_agent(agent.id).await;
        let kept = kept.unwrap_or_else(|e| panic!("reads the agent: {e}"));
        kept.unwrap_or_else(|| panic!("the agent is kept")).state
    }

    /// One polish pass over a new intent whose structured result is
    /// `result`, waited for until the intent leaves its first pass.
    async fn polish(&self, result: Result<serde_json::Value, HarnessError>) {
        self.fake.script_structured(vec![result]);
        let request = CreateIntentRequest {
            kind: None,
            repo_id: Some(self.repo.id),
            seed: SeedInput::Text("make it faster".into()),
        };
        let made = self.intents.create(request).await;
        let id = made.unwrap_or_else(|e| panic!("makes an intent: {e}")).id;
        self.wait_pass_ended(id).await;
    }

    async fn wait_pass_ended(&self, id: IntentId) {
        tokio::time::timeout(Duration::from_secs(60), async {
            loop {
                let intent = self.fx.store.get_intent(id).await;
                let intent = intent.unwrap_or_else(|e| panic!("reads the intent: {e}"));
                let polishing = intent
                    .as_ref()
                    .is_some_and(|i| matches!(i.phase, Phase::Polishing { .. }));
                if !polishing {
                    return;
                }
                tokio::time::sleep(Duration::from_millis(2)).await;
            }
        })
        .await
        .unwrap_or_else(|e| panic!("the pass ends within 60 s: {e}"));
    }

    /// A pass that completes: the first pass's answer, with one question.
    async fn polish_completes(&self) {
        self.polish(Ok(serde_json::json!({
            "title": "Faster builds",
            "kind": "enhancement",
            "current_behavior": "Builds take ten minutes.",
            "questions": [{
                "text": "Which builds?",
                "options": [{"label": "All"}, {"label": "Some"}]
            }],
        })))
        .await;
    }

    async fn hold(&self, program: AgentProgram) -> Option<ProgramHold> {
        self.fx.hold_of(program).await
    }

    /// Holds Claude Code for 15 minutes as two failed runs do, then lets the
    /// hold end so the program probes.
    async fn probing(&self) {
        let until = Some(base() + minutes(15));
        let held = self
            .fx
            .service
            .set_hold(CLAUDE, HoldReason::Failing, until, None);
        held.await.unwrap_or_else(|e| panic!("sets the hold: {e}"));
        self.clock.advance(minutes(15));
        self.fx.service.expire_due().await;
    }
}

fn is_dead(event: &Event, agent: AgentId) -> bool {
    matches!(
        &event.kind,
        EventKind::AgentUpdated(a) if a.id == agent && a.state == AgentState::Dead
    )
}

#[tokio::test]
async fn the_hold_is_recorded_before_the_agent_is_released() {
    let r = runs(vec![vec![
        reading(PlanStatus::Rejected, Some(base() + TimeDelta::hours(3))),
        errored(),
    ]])
    .await;
    let agent = r.agent().await;
    let mut events =
        r.fx.bus
            .subscribe(None)
            .unwrap_or_else(|e| panic!("subscribes: {e:?}"))
            .live;
    let sent = r.agents.send_message(agent.id, "go".into()).await;
    sent.unwrap_or_else(|e| panic!("the message is accepted: {e}"));
    let mut order = Vec::new();
    tokio::time::timeout(Duration::from_secs(60), async {
        while let Ok(event) = events.recv().await {
            let end = is_dead(&event, agent.id);
            order.push(event.kind);
            if end {
                return;
            }
        }
    })
    .await
    .unwrap_or_else(|e| panic!("the agent ends within 60 s: {e}"));
    let held = order
        .iter()
        .position(|kind| matches!(kind, EventKind::ProgramsUpdated {}));
    let released = order.len() - 1;
    assert!(
        held.is_some_and(|at| at < released),
        "programs_updated comes before the agent's end: {order:?}"
    );
    assert!(r.hold(CLAUDE).await.is_some());
}

#[tokio::test]
async fn a_failed_run_with_a_rejected_reading_holds_the_program() {
    let reset = base() + TimeDelta::hours(3);
    let r = runs(vec![vec![
        reading(PlanStatus::Rejected, Some(reset)),
        errored(),
    ]])
    .await;
    let agent = r.next_turn().await;
    let hold = r.hold(CLAUDE).await;
    let hold = hold.unwrap_or_else(|| panic!("Claude Code is held"));
    assert_eq!(hold.reason, HoldReason::Limit);
    assert_eq!(hold.until, Some(reset));
    assert_eq!(r.state_of(&agent).await, AgentState::Dead);
}

#[tokio::test]
async fn the_limits_record_of_a_reading_is_unchanged_when_a_monitor_is_connected() {
    let reset = base() + TimeDelta::hours(3);
    let turns = vec![vec![reading(PlanStatus::Rejected, Some(reset)), errored()]];
    let r = runs_with(turns, true).await;
    r.next_turn().await;
    assert_eq!(
        r.hold(CLAUDE).await.map(|h| h.reason),
        Some(HoldReason::Limit)
    );
    let windows = r.fx.store.plan_windows().await;
    let windows = windows.unwrap_or_else(|e| panic!("reads the windows: {e}"));
    assert_eq!(windows.len(), 1, "{windows:?}");
    assert_eq!(windows[0].program, CLAUDE);
    assert_eq!(windows[0].status, PlanStatus::Rejected);
}

#[tokio::test]
async fn a_refusal_reading_in_a_failed_run_holds_until_a_person_clears_it() {
    let refusal = HarnessEvent::Refusal(Refusal::AuthenticationFailed);
    let r = runs(vec![vec![refusal, errored()]]).await;
    r.next_turn().await;
    let hold = r.hold(CLAUDE).await;
    let hold = hold.unwrap_or_else(|| panic!("Claude Code is held"));
    assert_eq!(hold.reason, HoldReason::Refused);
    assert_eq!(hold.until, None);
}

#[tokio::test]
async fn a_reading_that_arrives_after_the_result_still_counts() {
    let refusal = HarnessEvent::Refusal(Refusal::Unauthorized);
    let r = runs(vec![vec![errored(), refusal]]).await;
    r.next_turn().await;
    let hold = r.hold(CLAUDE).await;
    let hold = hold.unwrap_or_else(|| panic!("Claude Code is held"));
    assert_eq!(hold.reason, HoldReason::Refused);
    assert_eq!(hold.until, None);
}

/// The events a real recording of a refused turn parses to.
fn fixture_events(raw: &str) -> Vec<HarnessEvent> {
    raw.lines()
        .filter(|line| !line.trim().is_empty())
        .flat_map(|line| {
            parse_events(line).unwrap_or_else(|e| panic!("{line} does not parse: {e}"))
        })
        .collect()
}

#[tokio::test]
async fn a_refused_turn_of_the_fixtures_is_one_refusal_and_one_hold() {
    let streams = [
        include_str!("fixtures/claude_stream_not_signed_in.jsonl"),
        include_str!("fixtures/claude_stream_auth_failed.jsonl"),
    ];
    for raw in streams {
        let events = fixture_events(raw);
        let refusals = events
            .iter()
            .filter(|e| matches!(e, HarnessEvent::Refusal(_)))
            .count();
        assert_eq!(refusals, 2, "the turn's message and its result both read");
        let mut r = runs(vec![events]).await;
        r.next_turn().await;
        let hold = r.hold(CLAUDE).await;
        let hold = hold.unwrap_or_else(|| panic!("Claude Code is held"));
        assert_eq!(hold.reason, HoldReason::Refused);
        assert_eq!(hold.since, base());
        assert_eq!(r.fx.updates(), 1, "one end, one change");
        assert_eq!(
            r.fx.store.program_holds().await.map(|h| h.len()).ok(),
            Some(1)
        );
    }
}

#[tokio::test]
async fn a_refusal_then_a_completion_without_an_error_is_not_refused() {
    let refusal = HarnessEvent::Refusal(Refusal::Unauthorized);
    let r = runs(vec![vec![refusal, text("hello"), completed()]]).await;
    let agent = r.next_turn().await;
    assert_eq!(r.state_of(&agent).await, AgentState::Done);
    assert!(r.hold(CLAUDE).await.is_none(), "the completion wins");
}

/// A turn whose program answered (a result without an error) and whose
/// process then exited badly, after a refusal reading earlier in the stream.
fn answered_then_exited_badly() -> Vec<HarnessEvent> {
    let refusal = HarnessEvent::Refusal(Refusal::Unauthorized);
    vec![refusal, text("hello"), completed(), failed("exit status 1")]
}

#[tokio::test]
async fn a_run_that_answered_and_then_exited_badly_holds_nothing_and_resets_the_count() {
    let r = runs(vec![
        vec![failed("it broke")],
        answered_then_exited_badly(),
        vec![failed("it broke")],
    ])
    .await;
    for _ in 0..3 {
        r.next_turn().await;
    }
    assert!(
        r.hold(CLAUDE).await.is_none(),
        "no refusal hold, and the count started again at 0"
    );
}

#[tokio::test]
async fn a_probe_that_answered_and_then_exited_badly_lifts_the_hold() {
    let r = runs(vec![answered_then_exited_badly()]).await;
    r.probing().await;
    assert!(r.hold(CLAUDE).await.is_some_and(|h| h.probing));
    r.next_turn().await;
    assert!(r.hold(CLAUDE).await.is_none(), "the program answered");
}

#[tokio::test]
async fn two_runs_in_a_row_that_fail_before_they_began_hold_the_program() {
    let r = runs(vec![
        vec![failed("it broke")],
        vec![failed("it broke again")],
    ])
    .await;
    r.next_turn().await;
    assert!(r.hold(CLAUDE).await.is_none(), "one run does not hold");
    r.next_turn().await;
    let hold = r.hold(CLAUDE).await;
    let hold = hold.unwrap_or_else(|| panic!("Claude Code is held"));
    assert_eq!(hold.reason, HoldReason::Failing);
    assert_eq!(hold.until, Some(base() + minutes(15)));
}

#[tokio::test]
async fn a_run_that_printed_text_and_then_failed_holds_nothing_and_resets_the_count() {
    let r = runs(vec![
        vec![failed("it broke")],
        vec![text("I began"), failed("then it broke")],
        vec![failed("it broke")],
    ])
    .await;
    for _ in 0..3 {
        r.next_turn().await;
    }
    assert!(r.hold(CLAUDE).await.is_none());
}

#[tokio::test]
async fn a_run_that_used_a_tool_and_hit_the_limit_holds_the_program() {
    let reset = base() + TimeDelta::hours(2);
    let r = runs(vec![vec![
        tool(),
        reading(PlanStatus::Rejected, Some(reset)),
        failed("limit reached"),
    ]])
    .await;
    r.next_turn().await;
    let hold = r.hold(CLAUDE).await;
    let hold = hold.unwrap_or_else(|| panic!("Claude Code is held"));
    assert_eq!(hold.reason, HoldReason::Limit);
    assert_eq!(hold.until, Some(reset));
}

#[tokio::test]
async fn a_completed_run_is_answered_and_lifts_a_probing_hold() {
    let r = runs(vec![vec![text("hello"), completed()]]).await;
    r.probing().await;
    assert!(r.hold(CLAUDE).await.is_some_and(|h| h.probing));
    r.next_turn().await;
    assert!(r.hold(CLAUDE).await.is_none());
}

#[tokio::test]
async fn a_failed_probe_holds_again_with_the_next_back_off() {
    let r = runs(vec![vec![failed("it broke")]]).await;
    r.probing().await;
    r.next_turn().await;
    let hold = r.hold(CLAUDE).await;
    let hold = hold.unwrap_or_else(|| panic!("Claude Code is held again"));
    assert!(!hold.probing);
    assert_eq!(hold.reason, HoldReason::Failing);
    assert_eq!(hold.until, Some(base() + minutes(15 + 30)));
}

#[tokio::test]
async fn runs_that_end_without_the_programs_fault_count_nothing() {
    let r = runs(vec![vec![failed("it broke")], vec![failed("it broke")]]).await;
    r.next_turn().await;
    let agent = r.agent().await;
    let unavailable = || HarnessError::ProgramUnavailable {
        program: CLAUDE,
        sentence: "a made-up sentence".into(),
    };
    for _ in 0..2 {
        r.harness
            .fail_next(HarnessError::Spawn(std::io::Error::other("gone")));
        r.harness
            .fail_next(HarnessError::MissingCwd(PathBuf::from("/path/to/gone")));
        r.harness.fail_next(unavailable());
        for _ in 0..3 {
            r.turn(&agent).await;
        }
    }
    for _ in 0..2 {
        r.polish(Err(HarnessError::Timeout)).await;
        r.polish(Err(HarnessError::Failed("it failed".into())))
            .await;
        r.polish(Err(HarnessError::InvalidOutput("not asked for".into())))
            .await;
    }
    assert!(
        r.hold(CLAUDE).await.is_none(),
        "none of these changed the count"
    );
    r.turn(&agent).await;
    let hold = r.hold(CLAUDE).await;
    let hold = hold.unwrap_or_else(|| panic!("the second run that failed before it began holds"));
    assert_eq!(hold.reason, HoldReason::Failing);
}

#[tokio::test]
async fn a_turn_running_when_the_daemon_stops_counts_nothing() {
    let fake = FakeHarness::scripted(vec![vec![failed("it broke")], vec![failed("it broke")]])
        .with_delay(Duration::from_millis(300));
    let r = runs_from(fake, false).await;
    r.next_turn().await;
    let agent = r.agent().await;
    let sent = r.agents.send_message(agent.id, "go".into()).await;
    sent.unwrap_or_else(|e| panic!("the message is accepted: {e}"));
    tokio::time::timeout(Duration::from_secs(60), async {
        while r.fake.requests().len() < 2 {
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
    })
    .await
    .unwrap_or_else(|e| panic!("the second turn starts within 60 s: {e}"));
    r.tasks.cancel();
    r.wait_idle(agent.id).await;
    assert_eq!(r.state_of(&agent).await, AgentState::Dead);
    assert!(
        r.hold(CLAUDE).await.is_none(),
        "a stop is not the program's fault, and it is not counted"
    );
}

#[tokio::test]
async fn a_panic_and_a_store_error_in_a_turn_count_nothing() {
    let r = runs(vec![vec![failed("it broke")], vec![failed("it broke")]]).await;
    r.next_turn().await;
    let agent = r.agent().await;
    r.harness.panic_next.store(true, Ordering::SeqCst);
    r.turn(&agent).await;
    assert!(r.hold(CLAUDE).await.is_none(), "a panic counts nothing");
    r.harness.close_store_next.store(true, Ordering::SeqCst);
    r.turn(&agent).await;
    assert!(
        r.hold(CLAUDE).await.is_none(),
        "a store error counts nothing (counted, it would be the second run that failed)"
    );
}

#[tokio::test]
async fn a_polish_pass_refused_with_401_holds_the_program() {
    let logs = common::logs::logs();
    let marker = "a-made-up-refusal-text-of-the-program";
    let r = runs(vec![]).await;
    r.polish(Err(HarnessError::Refused(marker.into()))).await;
    assert!(
        !logs.text().contains(marker),
        "the refusal's text is logged"
    );
    let hold = r.hold(CLAUDE).await;
    let hold = hold.unwrap_or_else(|| panic!("Claude Code is held"));
    assert_eq!(hold.reason, HoldReason::Refused);
    assert_eq!(hold.until, None);
}

#[tokio::test]
async fn a_polish_pass_that_completes_resets_the_count() {
    let r = runs(vec![vec![failed("it broke")], vec![failed("it broke")]]).await;
    r.next_turn().await;
    r.polish_completes().await;
    r.next_turn().await;
    assert!(r.hold(CLAUDE).await.is_none());
}

#[tokio::test]
async fn a_polish_pass_that_completes_lifts_a_probing_hold() {
    let r = runs(vec![]).await;
    r.probing().await;
    r.polish_completes().await;
    assert!(r.hold(CLAUDE).await.is_none());
}

#[tokio::test]
async fn a_hold_needs_no_limits_monitor_for_a_turns_end() {
    let r = runs(vec![vec![failed("it broke")], vec![failed("it broke")]]).await;
    assert!(r.agents.limits().is_none());
    r.next_turn().await;
    r.next_turn().await;
    assert!(r.hold(CLAUDE).await.is_some());
}

#[tokio::test]
async fn nothing_a_program_printed_reaches_the_log_through_the_hold() {
    let logs = common::logs::logs();
    let marker = "a-made-up-marker-the-program-printed";
    let message = format!("it broke: {marker}");
    let r = runs(vec![vec![failed(&message)], vec![failed(&message)]]).await;
    r.next_turn().await;
    r.next_turn().await;
    assert!(r.hold(CLAUDE).await.is_some());
    assert!(!logs.text().contains(marker), "the marker is in the log");
}

#[tokio::test]
async fn a_probes_own_uncounted_end_frees_its_claim() {
    let r = runs(vec![]).await;
    r.probing().await;
    let (own, other) = (r.agent().await, r.agent().await);
    let mut claim = probe(r.fx.service.admit(CLAUDE, Use::Start));
    claim.bind(own.id);
    claim.commit();

    let gone = || HarnessError::Spawn(std::io::Error::other("gone"));
    r.harness.fail_next(gone());
    r.turn(&other).await;
    assert!(
        matches!(
            r.fx.service.admit(CLAUDE, Use::Start),
            Err(NotAdmitted::ProbeBusy)
        ),
        "another run's end frees nothing"
    );
    r.harness.fail_next(gone());
    r.turn(&own).await;
    assert!(
        matches!(r.fx.service.admit(CLAUDE, Use::Start), Ok(Admit::Probe(_))),
        "the probe's own run ended without counting"
    );
}

// ---------------------------------------------------------------------------
// What a hold refuses

const NOT_YET: &str = "This daemon cannot run Codex yet.";

impl Runs {
    /// Holds Claude Code as two failed runs do, with 15 minutes to go.
    async fn hold_failing(&self) {
        let until = Some(base() + minutes(15));
        let held = self
            .fx
            .service
            .set_hold(CLAUDE, HoldReason::Failing, until, None);
        held.await.unwrap_or_else(|e| panic!("sets the hold: {e}"));
    }

    async fn lift(&self) {
        let lifted = self.fx.service.lift_hold(CLAUDE);
        lifted
            .await
            .unwrap_or_else(|e| panic!("lifts the hold: {e}"));
    }

    async fn messages_of(&self, agent: &Agent) -> Vec<(Role, String)> {
        let kept = self.fx.store.list_messages(agent.id, 0, 1000).await;
        let kept = kept.unwrap_or_else(|e| panic!("reads the messages: {e}"));
        kept.into_iter().map(|m| (m.role, m.text)).collect()
    }

    /// What `hello` to `agent` is refused with.
    async fn refused(&self, agent: &Agent) -> ServiceError {
        match self.agents.send_message(agent.id, "hello".into()).await {
            Ok(_) => panic!("the message was accepted"),
            Err(refused) => refused,
        }
    }

    /// An agent of Codex, made as a store that knew another daemon's
    /// agents would hold it: the status refuses Codex on this runtime.
    async fn codex_agent(&self) -> Agent {
        let options = CreateAgentOptions {
            program: CODEX,
            ..CreateAgentOptions::default()
        };
        let made = self.agents.create_agent_with(self.repo.id, options).await;
        made.unwrap_or_else(|e| panic!("makes a Codex agent: {e}"))
    }

    async fn turns_entered(&self, count: usize) {
        tokio::time::timeout(Duration::from_secs(60), async {
            while self.harness.entered.load(Ordering::SeqCst) < count {
                tokio::time::sleep(Duration::from_millis(2)).await;
            }
        })
        .await
        .unwrap_or_else(|e| panic!("the turn reaches the harness within 60 s: {e}"));
    }
}

/// The names in `dir`, sorted.
fn names_in(dir: &Path) -> Vec<String> {
    let entries = std::fs::read_dir(dir).unwrap_or_else(|e| panic!("reads the folder: {e}"));
    let mut names: Vec<String> = entries
        .map(|e| {
            let e = e.unwrap_or_else(|e| panic!("reads an entry: {e}"));
            e.file_name().to_string_lossy().into_owned()
        })
        .collect();
    names.sort();
    names
}

fn held_sentence() -> String {
    hold_sentence(CLAUDE, HoldReason::Failing, false)
}

#[tokio::test]
async fn a_message_to_an_agent_of_a_held_program_is_refused_and_not_kept() {
    let r = runs(vec![vec![text("hello back"), completed()]]).await;
    let agent = r.agent().await;
    r.hold_failing().await;
    let (state, folder) = (r.state_of(&agent).await, names_in(&agent.worktree_path));

    let refused = r.refused(&agent).await;
    assert!(
        matches!(&refused, ServiceError::ProgramHeld(sentence) if *sentence == held_sentence()),
        "{refused:?}"
    );
    let (status, code) = refused.status_and_code();
    assert_eq!((status.as_u16(), code), (409, "program_held"));
    assert_eq!(r.messages_of(&agent).await, vec![]);
    assert_eq!(r.state_of(&agent).await, state);
    assert_eq!(names_in(&agent.worktree_path), folder);
    assert!(r.fake.requests().is_empty(), "the harness was asked");
    assert!(!r.agents.turn_in_flight(agent.id), "the agent is claimed");
    assert!(!r.agents.folder_busy(r.repo.id), "the folder is claimed");

    // The agent is free: once the hold is lifted its message goes through.
    r.lift().await;
    r.turn(&agent).await;
    assert_eq!(r.state_of(&agent).await, AgentState::Done);
    assert_eq!(r.messages_of(&agent).await.len(), 2);
}

#[tokio::test]
async fn a_running_turn_finishes_when_its_program_becomes_held() {
    let r = runs(vec![vec![text("the whole reply"), completed()]]).await;
    r.harness.close_gate();
    let agent = r.agent().await;
    let sent = r.agents.send_message(agent.id, "go".into()).await;
    sent.unwrap_or_else(|e| panic!("the message is accepted: {e}"));
    r.turns_entered(1).await;

    r.hold_failing().await;
    assert!(r.agents.turn_in_flight(agent.id), "the turn is running");
    r.harness.let_one_through();
    r.wait_idle(agent.id).await;

    assert_eq!(r.state_of(&agent).await, AgentState::Done);
    let kept = r.messages_of(&agent).await;
    assert_eq!(
        kept,
        vec![
            (Role::User, "go".to_string()),
            (Role::Assistant, "the whole reply".to_string())
        ]
    );
    // The hold stands: the run's answer lifts nothing.
    assert!(r.hold(CLAUDE).await.is_some_and(|h| !h.probing));
}

#[tokio::test]
async fn a_message_is_let_through_while_probing_and_decides_the_probe() {
    let r = runs(vec![
        vec![failed("it broke")],
        vec![text("hi"), completed()],
    ])
    .await;
    r.probing().await;
    let agent = r.agent().await;

    // Accepted, and its failing turn holds again with the next back-off.
    r.turn(&agent).await;
    let hold = r.hold(CLAUDE).await;
    let hold = hold.unwrap_or_else(|| panic!("Claude Code is held again"));
    assert!(!hold.probing);
    assert_eq!(hold.until, Some(base() + minutes(15 + 30)));
    assert!(matches!(
        r.refused(&agent).await,
        ServiceError::ProgramHeld(_)
    ));

    // The next probe's message completes: the hold is lifted.
    r.clock.advance(minutes(30));
    r.fx.service.expire_due().await;
    assert!(r.hold(CLAUDE).await.is_some_and(|h| h.probing));
    r.turn(&agent).await;
    assert!(r.hold(CLAUDE).await.is_none());
    assert_eq!(r.state_of(&agent).await, AgentState::Done);
}

#[tokio::test]
async fn a_polish_pass_under_a_held_program_does_not_start() {
    let r = runs(vec![]).await;
    r.hold_failing().await;
    r.fake.script_structured(vec![Ok(serde_json::json!({
        "title": "Faster builds",
        "kind": "enhancement",
        "current_behavior": "Builds take ten minutes.",
        "questions": [{
            "text": "Which builds?",
            "options": [{"label": "All"}, {"label": "Some"}]
        }],
    }))]);
    let request = CreateIntentRequest {
        kind: None,
        repo_id: Some(r.repo.id),
        seed: SeedInput::Text("make it faster".into()),
    };
    let made = r.intents.create(request).await;
    let id = made.unwrap_or_else(|e| panic!("makes an intent: {e}")).id;
    r.wait_pass_ended(id).await;

    let phase = r.phase_of(id).await;
    let message = format!("polish pass 1 could not start: {}", held_sentence());
    assert_eq!(phase, Phase::Failed { pass: 1, message });
    assert!(r.fake.structured_calls().is_empty(), "the pass was started");

    // Retried once the hold is lifted.
    r.lift().await;
    let retried = r.intents.retry_polish(id).await;
    retried.unwrap_or_else(|e| panic!("retries the pass: {e}"));
    r.wait_pass_ended(id).await;
    assert_eq!(r.phase_of(id).await, Phase::Questions);
    assert_eq!(r.fake.structured_calls().len(), 1);
}

#[tokio::test]
async fn a_pass_2_under_a_held_program_does_not_start() {
    let r = runs(vec![]).await;
    r.fake.script_structured(vec![Ok(serde_json::json!({
        "title": "Faster builds",
        "kind": "enhancement",
        "current_behavior": "Builds take ten minutes.",
        "questions": [{
            "text": "Which builds?",
            "options": [{"label": "All"}, {"label": "Some"}]
        }],
    }))]);
    let request = CreateIntentRequest {
        kind: None,
        repo_id: Some(r.repo.id),
        seed: SeedInput::Text("make it faster".into()),
    };
    let made = r.intents.create(request).await;
    let id = made.unwrap_or_else(|e| panic!("makes an intent: {e}")).id;
    r.wait_pass_ended(id).await;
    assert_eq!(r.phase_of(id).await, Phase::Questions);

    // The program is held when the last answer starts pass 2.
    r.hold_failing().await;
    let asked = r.intents.get(id).await;
    let asked = asked.unwrap_or_else(|e| panic!("reads the intent: {e}"));
    let question = asked.content.questions[0].id;
    let answered = r.intents.answer(id, question, AnswerInput::Skip).await;
    answered.unwrap_or_else(|e| panic!("answers the question: {e}"));
    r.wait_pass_ended(id).await;

    let message = format!("polish pass 2 could not start: {}", held_sentence());
    assert_eq!(r.phase_of(id).await, Phase::Failed { pass: 2, message });
    assert_eq!(
        r.fake.structured_calls().len(),
        1,
        "pass 2 was asked of the program"
    );

    // Retried once the hold is lifted.
    r.lift().await;
    r.fake.script_structured(vec![Ok(serde_json::json!({
        "preconditions": [],
        "acceptance_criteria": [],
        "stories": [],
        "depends_on": [],
    }))]);
    let retried = r.intents.retry_polish(id).await;
    retried.unwrap_or_else(|e| panic!("retries the pass: {e}"));
    r.wait_pass_ended(id).await;
    assert_eq!(r.phase_of(id).await, Phase::Review);
    assert_eq!(r.fake.structured_calls().len(), 2);
}

impl Runs {
    async fn phase_of(&self, id: IntentId) -> Phase {
        let intent = self.fx.store.get_intent(id).await;
        let intent = intent.unwrap_or_else(|e| panic!("reads the intent: {e}"));
        intent.unwrap_or_else(|| panic!("the intent is kept")).phase
    }
}

#[tokio::test]
async fn new_agent_with_a_held_program_is_allowed() {
    let r = runs(vec![]).await;
    r.hold_failing().await;
    let made = r
        .agents
        .create_agent_with_program(r.repo.id, None, Some(CLAUDE), None)
        .await;
    let agent = made.unwrap_or_else(|e| panic!("New agent is allowed: {e}"));
    assert_eq!(agent.program, CLAUDE);
    assert_eq!(r.state_of(&agent).await, AgentState::Idle);
    assert!(r.fake.requests().is_empty(), "New agent sent nothing");
    assert!(r.messages_of(&agent).await.is_empty());
}

#[tokio::test]
async fn a_held_program_does_not_hold_another_programs_agents() {
    let r = runs(vec![]).await;
    let (claude, codex) = (r.agent().await, r.codex_agent().await);
    r.hold_failing().await;

    assert!(matches!(
        r.refused(&claude).await,
        ServiceError::ProgramHeld(_)
    ));
    // Codex is refused by the first half's check, in its words: the hold
    // is not what refused it.
    let refused = r.refused(&codex).await;
    assert!(
        matches!(&refused, ServiceError::ProgramUnavailable(sentence) if sentence == NOT_YET),
        "{refused:?}"
    );
    assert_eq!(refused.status_and_code().1, "program_unavailable");
    assert!(r.hold(CODEX).await.is_none());
    // And the other way: with Claude Code not held, its message goes through.
    r.lift().await;
    r.turn(&claude).await;
}

#[tokio::test]
async fn a_refusal_for_a_hold_is_logged_by_class_only() {
    let logs = common::logs::logs();
    let r = runs(vec![vec![text("ok"), completed()]]).await;
    let agent = r.agent().await;
    let id = agent.id.to_string();
    let class_lines = || logs.lines_with(&[id.as_str(), "the program is held"]);
    r.hold_failing().await;

    let _ = r.refused(&agent).await;
    let _ = r.refused(&agent).await;
    let lines = class_lines();
    assert_eq!(lines.len(), 2, "{lines:?}");
    assert!(lines[0].contains("WARN"), "the first: {}", lines[0]);
    assert!(lines[1].contains("DEBUG"), "the second: {}", lines[1]);

    // Once a message of the program is admitted, the next refusal warns.
    r.lift().await;
    r.turn(&agent).await;
    r.hold_failing().await;
    let _ = r.refused(&agent).await;
    let lines = class_lines();
    assert_eq!(lines.len(), 3, "{lines:?}");
    assert!(lines[2].contains("WARN"), "the third: {}", lines[2]);

    // The class only: nothing of the sentence, which names no time.
    for line in logs.lines_with(&[id.as_str()]) {
        for fragment in ["its agents wait", "Try again", "failed before they began"] {
            assert!(!line.contains(fragment), "{fragment} is logged: {line}");
        }
    }
}

// ---------------------------------------------------------------------------
// What a turn tells its environment source

/// What the source was told by one `note_turn`, and what it found when it
/// was: the program's hold, and what a second message to the turn's agent
/// said.
struct Noted {
    program: AgentProgram,
    signal: TurnSignal,
    hold: Option<HoldReason>,
    /// The second message was refused `turn_in_progress`.
    second_refused: Option<bool>,
}

/// A source that gives no variables and writes down each `note_turn`. It is
/// given the program service and the agent service once they are made.
#[derive(Default)]
struct Recording {
    programs: OnceLock<ProgramService>,
    agents: OnceLock<AgentService>,
    agent: Mutex<Option<AgentId>>,
    seen: Mutex<Vec<Noted>>,
}

impl Recording {
    fn seen<T>(&self, read: impl FnOnce(&[Noted]) -> T) -> T {
        let seen = self.seen.lock().unwrap_or_else(|e| e.into_inner());
        read(&seen)
    }

    fn watch(&self, agent: AgentId) {
        *self.agent.lock().unwrap_or_else(|e| e.into_inner()) = Some(agent);
    }
}

#[async_trait]
impl AgentEnvSource for Recording {
    async fn container_git(
        &self,
    ) -> Result<Option<smithagents_server::secrets::GitCredential>, String> {
        Ok(None)
    }

    async fn container_git_host(&self) -> Option<String> {
        None
    }

    async fn agent_env(&self) -> Result<AgentEnv, String> {
        Ok(AgentEnv::default())
    }

    async fn note_turn(&self, program: AgentProgram, signal: TurnSignal) {
        let hold = match self.programs.get() {
            Some(programs) => status_of(&programs.status().await, program)
                .hold
                .map(|hold| hold.reason),
            None => None,
        };
        let agent = *self.agent.lock().unwrap_or_else(|e| e.into_inner());
        let second_refused = match (self.agents.get(), agent) {
            (Some(agents), Some(id)) => {
                let sent = agents.send_message(id, "again".into()).await;
                Some(matches!(sent, Err(ServiceError::TurnInProgress)))
            }
            _ => None,
        };
        self.seen
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(Noted {
                program,
                signal,
                hold,
                second_refused,
            });
    }
}

/// Runs over a [`Recording`] source.
async fn runs_noted(fake: FakeHarness) -> (Runs, Arc<Recording>) {
    let source = Arc::new(Recording::default());
    let r = runs_sourced(fake, false, Some(source.clone())).await;
    // The first call of each is the only one: a second would be a mistake.
    assert!(source.programs.set(r.fx.service.clone()).is_ok());
    assert!(source.agents.set(r.agents.clone()).is_ok());
    (r, source)
}

#[tokio::test]
async fn a_turn_tells_its_source_once_after_the_hold_has_read_it() {
    let events = fixture_events(include_str!("fixtures/claude_stream_auth_failed.jsonl"));
    let (r, source) = runs_noted(FakeHarness::scripted(vec![events])).await;
    let agent = r.agent().await;
    source.watch(agent.id);
    r.turn(&agent).await;
    source.seen(|seen| {
        assert_eq!(seen.len(), 1, "exactly one call per turn");
        assert_eq!(seen[0].program, CLAUDE);
        assert_eq!(
            seen[0].hold,
            Some(HoldReason::Refused),
            "E1's record_run ran first"
        );
        assert_eq!(seen[0].signal.refusal, Some(TurnRefusal::Refused));
        assert_eq!(seen[0].signal.ended, TurnEnded::Failed { status_key: true });
        assert_eq!(
            seen[0].second_refused,
            Some(true),
            "the reservation is still held while the source is told"
        );
    });
}

#[tokio::test]
async fn a_completed_turn_tells_its_key_source_and_that_it_answered() {
    let events = fixture_events(include_str!("fixtures/claude_stream_api_key_helper.jsonl"));
    let (r, source) = runs_noted(FakeHarness::scripted(vec![events])).await;
    r.next_turn().await;
    source.seen(|seen| {
        assert_eq!(seen.len(), 1);
        assert_eq!(seen[0].signal.key_source, Some(KeySource::ApiKeyHelper));
        assert_eq!(seen[0].signal.refusal, None);
        assert_eq!(seen[0].signal.ended, TurnEnded::Completed);
        assert_eq!(seen[0].hold, None);
    });
}

#[tokio::test]
async fn a_polish_pass_that_was_refused_tells_it_refused_and_one_that_completed_says_no_key_source()
{
    let (r, source) = runs_noted(FakeHarness::scripted(vec![])).await;
    r.polish(Err(HarnessError::Refused("made-up".into()))).await;
    source.seen(|seen| {
        assert_eq!(seen.len(), 1);
        assert_eq!(seen[0].program, CLAUDE);
        assert_eq!(seen[0].signal.refusal, Some(TurnRefusal::Refused));
        assert_eq!(
            seen[0].signal.ended,
            TurnEnded::Failed { status_key: false }
        );
        assert_eq!(seen[0].signal.key_source, None);
        assert_eq!(seen[0].signal.credential_expires_at, None);
    });

    let (r, source) = runs_noted(FakeHarness::scripted(vec![])).await;
    r.polish_completes().await;
    source.seen(|seen| {
        assert_eq!(seen.len(), 1);
        assert_eq!(seen[0].signal.refusal, None);
        assert_eq!(seen[0].signal.key_source, None);
        assert_eq!(seen[0].signal.ended, TurnEnded::Completed);
    });

    // Any other failure of a pass says nothing.
    let (r, source) = runs_noted(FakeHarness::scripted(vec![])).await;
    r.polish(Err(HarnessError::Failed("made-up".into()))).await;
    assert_eq!(source.seen(<[Noted]>::len), 0);
}

#[tokio::test]
async fn a_panicking_turn_tells_it_nothing() {
    let turns = vec![vec![failed("it broke")], vec![failed("it broke")]];
    let (r, source) = runs_noted(FakeHarness::scripted(turns)).await;
    r.next_turn().await;
    assert_eq!(source.seen(<[Noted]>::len), 1, "a turn that ran says so");
    let agent = r.agent().await;
    r.harness.panic_next.store(true, Ordering::SeqCst);
    r.turn(&agent).await;
    assert_eq!(
        source.seen(<[Noted]>::len),
        1,
        "a panic in the turn tells the source nothing"
    );
    r.harness.close_store_next.store(true, Ordering::SeqCst);
    r.turn(&agent).await;
    assert_eq!(
        source.seen(<[Noted]>::len),
        1,
        "a store error tells it nothing"
    );
}

#[tokio::test]
async fn a_turn_running_when_the_daemon_stops_tells_its_source_nothing() {
    let fake = FakeHarness::scripted(vec![vec![failed("it broke")], vec![failed("it broke")]])
        .with_delay(Duration::from_millis(300));
    let (r, source) = runs_noted(fake).await;
    r.next_turn().await;
    assert_eq!(source.seen(<[Noted]>::len), 1);
    let agent = r.agent().await;
    let sent = r.agents.send_message(agent.id, "go".into()).await;
    sent.unwrap_or_else(|e| panic!("the message is accepted: {e}"));
    tokio::time::timeout(Duration::from_secs(60), async {
        while r.fake.requests().len() < 2 {
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
    })
    .await
    .unwrap_or_else(|e| panic!("the second turn starts within 60 s: {e}"));
    r.tasks.cancel();
    r.wait_idle(agent.id).await;
    assert_eq!(
        source.seen(<[Noted]>::len),
        1,
        "a stop is not the program's"
    );
}

#[test]
fn every_held_sentence_names_this_runtime_and_no_workspace() {
    for reason in [
        HoldReason::Limit,
        HoldReason::Refused,
        HoldReason::Failing,
        HoldReason::Unrecognised,
    ] {
        // E1's own sentences (a hold with no `under`).
        let sentence = hold_sentence(CLAUDE, reason, false);
        assert!(
            !sentence.to_lowercase().contains("workspace"),
            "{reason:?}: {sentence}"
        );
    }
    // The sign-in refusal says where to sign in again: true of E1's own
    // sentence only (the service's `refused` points at Sign-ins).
    assert!(hold_sentence(CLAUDE, HoldReason::Refused, false).contains("this runtime"));
}

/// A source whose `note_turn` panics, as a bug in one would.
struct PanicsWhenTold;

#[async_trait]
impl AgentEnvSource for PanicsWhenTold {
    async fn container_git(
        &self,
    ) -> Result<Option<smithagents_server::secrets::GitCredential>, String> {
        Ok(None)
    }

    async fn container_git_host(&self) -> Option<String> {
        None
    }

    async fn agent_env(&self) -> Result<AgentEnv, String> {
        Ok(AgentEnv::default())
    }

    async fn note_turn(&self, _program: AgentProgram, _signal: TurnSignal) {
        panic!("a made-up panic in the source");
    }
}

#[tokio::test]
async fn a_source_that_panics_when_told_still_lets_the_turn_end_release_and_persist() {
    let events = vec![text("hello"), completed()];
    let source: Arc<dyn AgentEnvSource> = Arc::new(PanicsWhenTold);
    let r = runs_sourced(FakeHarness::scripted(vec![events]), false, Some(source)).await;
    let agent = r.next_turn().await;
    assert!(!r.agents.turn_in_flight(agent.id), "released");
    assert_eq!(
        r.state_of(&agent).await,
        AgentState::Done,
        "the end was persisted"
    );
    // Released, so the agent takes another message.
    let sent = r.agents.send_message(agent.id, "again".into()).await;
    assert!(sent.is_ok(), "{sent:?}");
}
