mod common;

use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use futures::stream::BoxStream;
use serde_json::{json, Value};
use smithagents_core::agent::{
    AddSourceControl, Agent, AgentProgram, Effort, Isolation, Repo, Role,
};
use smithagents_core::event::EventKind;
use smithagents_core::feedback::{FeedbackOrigin, IdeaPackage};
use smithagents_core::ids::{AgentId, IntentId, ItemId, QuestionId, RepoId};
use smithagents_core::intent::{
    AgentDefaults, Answer, AnswerInput, ContainerSettings, CreateIntentRequest, Intent,
    IntentFilter, IntentKind, IntentOrigin, IntentState, IsolationSettings, Item, ItemStatus,
    Patch, Phase, ProgramDefaults, ProgramSettings, Question, QuestionOption, ReviewAction,
    SeedInput, SeedSource, VersionAuthor,
};
use smithagents_core::limits::{
    Hold, Limits, MemoryReading, PlanStatus, RateLimitReading, TurnUsage, GIB,
};
use smithagents_core::plugin::RecordRef;
use smithagents_server::brief::{compose, Place, PLAIN_SYSTEM_APPEND};
use smithagents_server::events::{DeltaHub, EventBus, Subscription};
use smithagents_server::harness::fake::FakeHarness;
use smithagents_server::harness::{
    Harness, HarnessError, HarnessEvent, StructuredRequest, StructuredResult, TurnRequest,
};
use smithagents_server::intents::{
    CreateExtras, IntentError, IntentService, IntentServiceConfig, PolishRunner,
};
use smithagents_server::limits::{FixedClock, LimitsMonitor, ScriptedProbe, WallClock};
use smithagents_server::paths::Paths;
use smithagents_server::polish::MAX_SEED_BYTES;
use smithagents_server::programs::ProgramServiceHandle;
use smithagents_server::repo_coord::RepoCoordinator;
use smithagents_server::service::{AgentService, AgentServiceConfig};
use smithagents_server::store::{RunKind, Store};
use smithagents_server::tasks::TaskScope;
use tempfile::TempDir;
use tokio::sync::Semaphore;
use tokio_util::sync::CancellationToken;

use common::logs::logs;

#[derive(Default)]
struct Recorder(Mutex<Vec<(IntentId, u8)>>);

impl PolishRunner for Recorder {
    fn start(&self, id: IntentId, pass: u8) {
        self.0.lock().unwrap().push((id, pass));
    }
}

/// `FakeHarness` plus two test controls for structured runs: a gate that
/// holds each run until released, and panics injected inside `run_structured`.
struct TestHarness {
    fake: FakeHarness,
    /// Structured runs started, counted on entry (before the gate), so a
    /// duplicate pass cannot hide behind a held gate.
    entered: AtomicUsize,
    /// Structured runs that returned (not counting panics).
    finished: AtomicUsize,
    panics: AtomicUsize,
    gated: AtomicBool,
    gate: Semaphore,
}

impl TestHarness {
    fn new() -> Self {
        TestHarness {
            fake: FakeHarness::scripted(vec![]),
            entered: AtomicUsize::new(0),
            finished: AtomicUsize::new(0),
            panics: AtomicUsize::new(0),
            gated: AtomicBool::new(false),
            gate: Semaphore::new(0),
        }
    }

    fn script(&self, results: Vec<Result<Value, HarnessError>>) {
        self.fake.script_structured(results);
    }

    /// Requests of the runs that got past the gate (and did not panic).
    fn calls(&self) -> Vec<StructuredRequest> {
        self.fake.structured_calls()
    }

    fn entered(&self) -> usize {
        self.entered.load(Ordering::SeqCst)
    }

    fn finished(&self) -> usize {
        self.finished.load(Ordering::SeqCst)
    }

    /// Waits until `n` structured runs have entered the harness.
    async fn wait_entered(&self, n: usize) {
        tokio::time::timeout(Duration::from_secs(5), async {
            while self.entered() < n {
                tokio::time::sleep(Duration::from_millis(2)).await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("{} of {n} structured runs entered", self.entered()));
    }

    async fn wait_finished(&self, n: usize) {
        tokio::time::timeout(Duration::from_secs(5), async {
            while self.finished() < n {
                tokio::time::sleep(Duration::from_millis(2)).await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("{} of {n} structured runs finished", self.finished()));
    }

    /// The next structured run panics instead of answering.
    fn panic_next(&self) {
        self.panics.fetch_add(1, Ordering::SeqCst);
    }

    /// From now on every structured run waits for a [`Self::release`].
    fn hold(&self) {
        self.gated.store(true, Ordering::SeqCst);
    }

    fn release(&self, runs: usize) {
        self.gate.add_permits(runs);
    }
}

#[async_trait]
impl Harness for TestHarness {
    async fn run_turn(
        &self,
        req: TurnRequest,
    ) -> Result<BoxStream<'static, HarnessEvent>, HarnessError> {
        self.fake.run_turn(req).await
    }

    async fn run_structured(
        &self,
        req: StructuredRequest,
    ) -> Result<StructuredResult, HarnessError> {
        self.entered.fetch_add(1, Ordering::SeqCst);
        if self.gated.load(Ordering::SeqCst) {
            self.gate.acquire().await.unwrap().forget();
        }
        if self
            .panics
            .try_update(Ordering::SeqCst, Ordering::SeqCst, |n| n.checked_sub(1))
            .is_ok()
        {
            panic!("test harness panic inside run_structured");
        }
        let result = self.fake.run_structured(req).await;
        self.finished.fetch_add(1, Ordering::SeqCst);
        result
    }
}

struct Fx {
    tmp: TempDir,
    store: Store,
    bus: EventBus,
    deltas: DeltaHub,
    tasks: TaskScope,
    agents: AgentService,
    paths: Paths,
    svc: IntentService,
    runner: Arc<Recorder>,
    h: Arc<TestHarness>,
    /// The limits monitor connected to `agents`, the machine it reads and
    /// its clock. Every limit is off, over a machine with nothing free and a
    /// plan that refuses: what holds nothing must hold no test of intents.
    probe: ScriptedProbe,
    limits: LimitsMonitor,
    clock: Arc<FixedClock>,
    _program_handle: Option<ProgramServiceHandle>,
}

/// Service whose polish runner only records starts (nothing polishes).
async fn fx() -> Fx {
    build(false, false).await
}

/// Service with its real background polish runner over [`TestHarness`].
async fn real_fx() -> Fx {
    build(true, false).await
}

/// `fx`/`real_fx` over a database file, as the daemon runs. Needed where a
/// caller is dropped mid-query: sqlx then closes that connection, which
/// would erase the single-connection in-memory database.
async fn file_fx(real_runner: bool) -> Fx {
    build(real_runner, true).await
}

async fn build(real_runner: bool, file_db: bool) -> Fx {
    let tmp = TempDir::new().unwrap();
    let store = if file_db {
        Store::open(&tmp.path().join("smithagents.db"))
            .await
            .unwrap()
    } else {
        Store::open_in_memory().await.unwrap()
    };
    let bus = EventBus::new(1024);
    let deltas = DeltaHub::new();
    let tasks = TaskScope::new();
    let paths = Paths {
        home: tmp.path().join("home"),
    };
    paths.ensure_dirs().unwrap();
    let repo_coord = RepoCoordinator::new(store.clone(), paths.clone());
    let h = Arc::new(TestHarness::new());
    let probe = ScriptedProbe::starved();
    let clock = Arc::new(FixedClock::new(
        now(),
        chrono::FixedOffset::west_opt(5 * 3600).unwrap(),
    ));
    let limits = LimitsMonitor::new(
        store.clone(),
        bus.clone(),
        paths.home.clone(),
        Arc::new(probe.clone()),
        clock.clone(),
        None,
    );
    let agents = AgentService::new(AgentServiceConfig {
        store: store.clone(),
        bus: bus.clone(),
        deltas: deltas.clone(),
        harness: h.clone(),
        paths: paths.clone(),
        quiet_after: Duration::from_secs(3600),
        tasks: tasks.clone(),
        repo_coord,
        limits: Some(limits.clone()),
        programs: None,
        agent_env: None,
    });
    limits
        .record_plan(AgentProgram::ClaudeCode, &refusing_plan())
        .await
        .unwrap();
    limits.sample_now().await;
    let runner = Arc::new(Recorder::default());
    let mut svc = IntentService::new(IntentServiceConfig {
        store: store.clone(),
        bus: bus.clone(),
        harness: h.clone(),
        agents: agents.clone(),
        paths: paths.clone(),
        kicker: None,
        tasks: tasks.clone(),
    });
    if !real_runner {
        svc = svc.with_polish_runner(runner.clone());
    }
    Fx {
        tmp,
        store,
        bus,
        deltas,
        tasks,
        agents,
        paths,
        svc,
        runner,
        h,
        probe,
        limits,
        clock,
        _program_handle: None,
    }
}

/// The time of the limits monitor's clock when a test starts.
fn now() -> chrono::DateTime<chrono::Utc> {
    "2026-11-28T15:04:05Z".parse().unwrap()
}

/// The plan's reading every test starts with: the five-hour window refused
/// for another hour.
fn refusing_plan() -> RateLimitReading {
    RateLimitReading {
        status: PlanStatus::Rejected,
        window: "five_hour".into(),
        resets_at: Some(now() + chrono::TimeDelta::hours(1)),
        utilization: Some(1.0),
    }
}

const RESTART_MESSAGE: &str = "polish was interrupted by a daemon restart; retry";

fn pass1(title: &str, questions: usize) -> Result<Value, HarnessError> {
    let questions: Vec<Value> = (1..=questions)
        .map(|n| {
            json!({
                "text": format!("Question {n}?"),
                "options": [{"label": format!("Yes {n}")}, {"label": format!("No {n}")}]
            })
        })
        .collect();
    Ok(json!({
        "title": title,
        "kind": "enhancement",
        "current_behavior": "Builds take ten minutes.",
        "questions": questions,
    }))
}

fn pass2(deps: &[IntentId]) -> Result<Value, HarnessError> {
    let deps: Vec<Value> = deps
        .iter()
        .map(|d| json!({"intent_id": d.to_string(), "reason": "it must land first"}))
        .collect();
    Ok(json!({
        "preconditions": ["CI is green"],
        "acceptance_criteria": ["Builds finish in under a minute"],
        "stories": ["As a developer I get feedback quickly"],
        "depends_on": deps,
    }))
}

fn empty_pass2() -> Result<Value, HarnessError> {
    Ok(json!({"preconditions": [], "acceptance_criteria": [], "stories": [], "depends_on": []}))
}

fn is_failed(i: &Intent) -> bool {
    matches!(i.phase, Phase::Failed { .. })
}

/// The `Failed` pass and message; panics on any other phase.
fn failure(i: &Intent) -> (u8, String) {
    match &i.phase {
        Phase::Failed { pass, message } => (*pass, message.clone()),
        other => panic!("expected a failed phase, got {other:?}"),
    }
}

/// A failure message is short prose with no prompt text or seed in it.
fn assert_user_readable(message: &str) {
    assert!(!message.trim().is_empty());
    assert!(message.len() < 200, "{message}");
    for leak in [
        "make it faster",
        "UNTRUSTED",
        "You are helping",
        "pass 1 of 2",
        "pass 2 of 2",
        "sk-ant",
    ] {
        assert!(!message.contains(leak), "{message:?} contains {leak:?}");
    }
}

fn authors(versions: &[smithagents_core::intent::IntentVersion]) -> Vec<VersionAuthor> {
    versions.iter().map(|v| v.author).collect()
}

/// `IntentUpdated` payloads for `id` until one satisfies `last` (inclusive).
async fn updates_until(
    sub: &mut Subscription,
    id: IntentId,
    last: impl Fn(&Intent) -> bool,
) -> Vec<Intent> {
    let mut seen: Vec<Intent> = sub
        .backlog
        .drain(..)
        .filter_map(|e| match e.kind {
            EventKind::IntentUpdated(i) if i.id == id => Some(i),
            _ => None,
        })
        .collect();
    if let Some(end) = seen.iter().position(&last) {
        seen.truncate(end + 1);
        return seen;
    }
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let e = sub.live.recv().await.unwrap();
            if let EventKind::IntentUpdated(i) = e.kind {
                if i.id == id {
                    let done = last(&i);
                    seen.push(i);
                    if done {
                        return;
                    }
                }
            }
        }
    })
    .await
    .unwrap_or_else(|_| panic!("timed out; updates so far: {seen:?}"));
    seen
}

impl Fx {
    /// Polls the store until `pred` holds for the intent.
    async fn wait(&self, id: IntentId, pred: impl Fn(&Intent) -> bool) -> Intent {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        loop {
            let i = self.store.get_intent(id).await.unwrap().unwrap();
            if pred(&i) {
                return i;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "timed out waiting; intent is {:?} in {:?}",
                i.state,
                i.phase
            );
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }

    async fn wait_phase(&self, id: IntentId, phase: Phase) -> Intent {
        self.wait(id, |i| i.phase == phase).await
    }

    async fn versions_of(&self, id: IntentId) -> Vec<VersionAuthor> {
        authors(&self.svc.versions(id).await.unwrap())
    }

    /// A second service over the same store whose runner never polishes, for
    /// seeding other intents without consuming scripted results.
    fn seeder(&self) -> IntentService {
        IntentService::new(IntentServiceConfig {
            store: self.store.clone(),
            bus: self.bus.clone(),
            harness: self.h.clone(),
            agents: self.agents.clone(),
            paths: self.paths.clone(),
            kicker: None,
            tasks: self.tasks.clone(),
        })
        .with_polish_runner(Arc::new(Recorder::default()))
    }

    async fn repo(&self, name: &str) -> Repo {
        let dir = self.tmp.path().join(name);
        common::init_repo(&dir);
        self.agents
            .add_repo(&dir, AddSourceControl::Git)
            .await
            .unwrap()
    }

    async fn agent(&self, repo: &Repo) -> Agent {
        self.agents.create_agent(repo.id).await.unwrap()
    }

    async fn text_intent(&self, repo: &Repo) -> smithagents_core::intent::Intent {
        self.svc
            .create(CreateIntentRequest {
                kind: None,
                repo_id: Some(repo.id),
                seed: SeedInput::Text("make it faster".into()),
            })
            .await
            .unwrap()
    }

    /// Moves an intent out of the polishing phase, as the runner would.
    async fn finish_polish(&self, id: IntentId, state: IntentState) {
        let mut i = self.store.get_intent(id).await.unwrap().unwrap();
        i.phase = Phase::Review;
        i.state = state;
        self.store.save_intent(&i).await.unwrap();
    }
}

#[tokio::test]
async fn create_from_chat_tags_source_and_defaults_repo() {
    let f = fx().await;
    let repo = f.repo("r1").await;
    let agent = f.agent(&repo).await;
    f.store
        .set_harness_session(agent.id, "sess-1")
        .await
        .unwrap();
    f.store
        .append_message(agent.id, Role::User, "add a cache")
        .await
        .unwrap();
    f.store
        .append_message(agent.id, Role::Assistant, "sure")
        .await
        .unwrap();
    f.store
        .append_message(agent.id, Role::Tool, "ls output")
        .await
        .unwrap();

    let i = f
        .svc
        .create(CreateIntentRequest {
            kind: None,
            repo_id: None,
            seed: SeedInput::Chat {
                agent_id: agent.id,
                from_seq: None,
                to_seq: None,
            },
        })
        .await
        .unwrap();

    assert_eq!(i.repo_id, repo.id);
    assert_eq!(i.state, IntentState::Draft);
    assert_eq!(i.phase, Phase::Polishing { pass: 1 });
    assert_eq!(i.content.title, "Untitled intent");
    assert_eq!(i.seed.text, "User: add a cache\n\nAssistant: sure");
    assert_eq!(
        i.seed.source,
        SeedSource::Chat {
            agent_id: agent.id,
            session_id: Some("sess-1".into()),
            from_seq: None,
            to_seq: None,
        }
    );
    let hex = i.id.to_string().replace('-', "");
    assert_eq!(i.slug, format!("intent-{}", &hex[..8]));
    assert_eq!(f.store.get_intent(i.id).await.unwrap().unwrap(), i);
    assert_eq!(*f.runner.0.lock().unwrap(), vec![(i.id, 1)]);
}

#[tokio::test]
async fn create_publishes_intent_created() {
    let f = fx().await;
    let repo = f.repo("r1").await;
    let i = f.text_intent(&repo).await;
    let sub = f.bus.subscribe(Some(0)).unwrap();
    let backlog = sub.backlog;
    assert!(backlog
        .iter()
        .any(|e| matches!(&e.kind, EventKind::IntentCreated(x) if x.id == i.id)));
}

#[tokio::test]
async fn create_from_unknown_agent_is_agent_not_found() {
    let f = fx().await;
    let err = f
        .svc
        .create(CreateIntentRequest {
            kind: None,
            repo_id: None,
            seed: SeedInput::Chat {
                agent_id: smithagents_core::ids::AgentId::new(),
                from_seq: None,
                to_seq: None,
            },
        })
        .await
        .unwrap_err();
    assert!(matches!(err, IntentError::AgentNotFound), "{err:?}");
    assert_eq!(err.code(), "agent_not_found");
}

#[tokio::test]
async fn tool_only_chat_is_invalid() {
    let f = fx().await;
    let repo = f.repo("r1").await;
    let agent = f.agent(&repo).await;
    f.store
        .append_message(agent.id, Role::Tool, "out")
        .await
        .unwrap();
    let err = f
        .svc
        .create(CreateIntentRequest {
            kind: None,
            repo_id: None,
            seed: SeedInput::Chat {
                agent_id: agent.id,
                from_seq: None,
                to_seq: None,
            },
        })
        .await
        .unwrap_err();
    assert!(matches!(err, IntentError::Invalid(_)), "{err:?}");
    assert!(f.runner.0.lock().unwrap().is_empty());
}

#[tokio::test]
async fn bad_range_is_invalid() {
    let f = fx().await;
    let repo = f.repo("r1").await;
    let agent = f.agent(&repo).await;
    f.store
        .append_message(agent.id, Role::User, "x")
        .await
        .unwrap();
    let err = f
        .svc
        .create(CreateIntentRequest {
            kind: None,
            repo_id: None,
            seed: SeedInput::Chat {
                agent_id: agent.id,
                from_seq: Some(5),
                to_seq: Some(2),
            },
        })
        .await
        .unwrap_err();
    assert!(matches!(err, IntentError::Invalid(_)), "{err:?}");
}

#[tokio::test]
async fn text_seed_requires_repository() {
    let f = fx().await;
    let err = f
        .svc
        .create(CreateIntentRequest {
            kind: None,
            repo_id: None,
            seed: SeedInput::Text("hello".into()),
        })
        .await
        .unwrap_err();
    assert!(matches!(err, IntentError::Invalid(_)), "{err:?}");
    assert_eq!(err.code(), "invalid");
}

#[tokio::test]
async fn blank_text_seed_is_invalid_and_unknown_repo_not_found() {
    let f = fx().await;
    let repo = f.repo("r1").await;
    let err = f
        .svc
        .create(CreateIntentRequest {
            kind: None,
            repo_id: Some(repo.id),
            seed: SeedInput::Text("  \n ".into()),
        })
        .await
        .unwrap_err();
    assert!(matches!(err, IntentError::Invalid(_)), "{err:?}");
    let err = f
        .svc
        .create(CreateIntentRequest {
            kind: None,
            repo_id: Some(RepoId::new()),
            seed: SeedInput::Text("hi".into()),
        })
        .await
        .unwrap_err();
    assert!(matches!(err, IntentError::RepoNotFound), "{err:?}");
}

#[tokio::test]
async fn text_seed_over_the_seed_limit_is_invalid() {
    let f = fx().await;
    let repo = f.repo("r1").await;
    let text_seed = |text: String| CreateIntentRequest {
        kind: None,
        repo_id: Some(repo.id),
        seed: SeedInput::Text(text),
    };
    let err = f
        .svc
        .create(text_seed("x".repeat(MAX_SEED_BYTES + 1)))
        .await
        .unwrap_err();
    assert!(matches!(err, IntentError::Invalid(_)), "{err:?}");
    assert!(f
        .svc
        .list(IntentFilter::default())
        .await
        .unwrap()
        .is_empty());
    assert!(f.runner.0.lock().unwrap().is_empty());

    let ok = f
        .svc
        .create(text_seed("x".repeat(MAX_SEED_BYTES)))
        .await
        .unwrap();
    assert_eq!(ok.seed.text.len(), MAX_SEED_BYTES);
}

#[tokio::test]
async fn explicit_repo_overrides_agent_repo() {
    let f = fx().await;
    let r1 = f.repo("r1").await;
    let r2 = f.repo("r2").await;
    let agent = f.agent(&r1).await;
    f.store
        .append_message(agent.id, Role::User, "hi")
        .await
        .unwrap();
    let i = f
        .svc
        .create(CreateIntentRequest {
            kind: None,
            repo_id: Some(r2.id),
            seed: SeedInput::Chat {
                agent_id: agent.id,
                from_seq: Some(1),
                to_seq: Some(1),
            },
        })
        .await
        .unwrap();
    assert_eq!(i.repo_id, r2.id);
}

#[tokio::test]
async fn versions_has_only_seed_version() {
    let f = fx().await;
    let repo = f.repo("r1").await;
    let i = f.text_intent(&repo).await;
    let v = f.svc.versions(i.id).await.unwrap();
    assert_eq!(v.len(), 1);
    assert_eq!(v[0].version, 1);
    assert_eq!(v[0].author, VersionAuthor::Seed);
    assert!(matches!(
        f.svc.versions(IntentId::new()).await.unwrap_err(),
        IntentError::NotFound
    ));
}

#[tokio::test]
async fn update_while_polishing_is_polishing() {
    let f = fx().await;
    let repo = f.repo("r1").await;
    let i = f.text_intent(&repo).await;
    let err = f
        .svc
        .update(
            i.id,
            Patch {
                title: Some("x".into()),
                ..Patch::default()
            },
        )
        .await
        .unwrap_err();
    assert!(matches!(err, IntentError::Polishing), "{err:?}");
    assert_eq!(err.code(), "polishing");
}

#[tokio::test]
async fn update_title_and_kind_publishes_event() {
    let f = fx().await;
    let repo = f.repo("r1").await;
    let i = f.text_intent(&repo).await;
    f.finish_polish(i.id, IntentState::Draft).await;
    let mut sub = f.bus.subscribe(None).unwrap();
    let u = f
        .svc
        .update(
            i.id,
            Patch {
                title: Some("  Faster builds ".into()),
                kind: Some(IntentKind::Bug),
                current_behavior: Some("slow".into()),
                repo_id: None,
            },
        )
        .await
        .unwrap();
    assert_eq!(u.content.title, "Faster builds");
    assert_eq!(u.content.kind, IntentKind::Bug);
    assert_eq!(u.content.current_behavior, "slow");
    assert!(u.updated_at >= i.updated_at);
    assert_eq!(f.svc.get(i.id).await.unwrap(), u);
    let ev = tokio::time::timeout(Duration::from_secs(1), sub.live.recv())
        .await
        .unwrap()
        .unwrap();
    assert!(matches!(ev.kind, EventKind::IntentUpdated(x) if x.id == i.id));
}

#[tokio::test]
async fn update_allowed_when_complete_rejected_otherwise() {
    let f = fx().await;
    let repo = f.repo("r1").await;
    let i = f.text_intent(&repo).await;
    f.finish_polish(i.id, IntentState::Complete).await;
    let patch = Patch {
        title: Some("ok".into()),
        ..Patch::default()
    };
    f.svc.update(i.id, patch.clone()).await.unwrap();
    f.finish_polish(i.id, IntentState::Queued).await;
    let err = f.svc.update(i.id, patch).await.unwrap_err();
    assert!(
        matches!(
            err,
            IntentError::InvalidState {
                actual: IntentState::Queued,
                ..
            }
        ),
        "{err:?}"
    );
    assert_eq!(err.code(), "invalid_state");
}

#[tokio::test]
async fn blank_or_long_title_is_invalid() {
    let f = fx().await;
    let repo = f.repo("r1").await;
    let i = f.text_intent(&repo).await;
    f.finish_polish(i.id, IntentState::Draft).await;
    for t in ["   ".to_string(), "x".repeat(121)] {
        let err = f
            .svc
            .update(
                i.id,
                Patch {
                    title: Some(t),
                    ..Patch::default()
                },
            )
            .await
            .unwrap_err();
        assert!(matches!(err, IntentError::Invalid(_)), "{err:?}");
    }
    let ok = f
        .svc
        .update(
            i.id,
            Patch {
                title: Some("x".repeat(120)),
                ..Patch::default()
            },
        )
        .await;
    assert!(ok.is_ok());
}

#[tokio::test]
async fn current_behavior_over_20000_chars_is_invalid() {
    let f = fx().await;
    let repo = f.repo("r1").await;
    let i = f.text_intent(&repo).await;
    f.finish_polish(i.id, IntentState::Draft).await;
    let before = f.svc.get(i.id).await.unwrap();
    let patch = |text: String| Patch {
        current_behavior: Some(text),
        ..Patch::default()
    };
    // Counted in characters: "é" is two bytes.
    let err = f
        .svc
        .update(i.id, patch("é".repeat(20_001)))
        .await
        .unwrap_err();
    assert!(matches!(err, IntentError::Invalid(_)), "{err:?}");
    assert_eq!(f.svc.get(i.id).await.unwrap(), before);

    let ok = f.svc.update(i.id, patch("é".repeat(20_000))).await.unwrap();
    assert_eq!(ok.content.current_behavior.chars().count(), 20_000);
}

#[tokio::test]
async fn changing_repo_clears_depends_on() {
    let f = fx().await;
    let r1 = f.repo("r1").await;
    let r2 = f.repo("r2").await;
    let i = f.text_intent(&r1).await;
    let mut stored = f.store.get_intent(i.id).await.unwrap().unwrap();
    stored.phase = Phase::Review;
    stored.content.depends_on.push(Item {
        id: ItemId::new(),
        text: "dep".into(),
        status: ItemStatus::Accepted,
        edited: false,
        intent_ref: Some(IntentId::new()),
        fixed: false,
    });
    f.store.save_intent(&stored).await.unwrap();

    // Same repo keeps them.
    let same = f
        .svc
        .update(
            i.id,
            Patch {
                repo_id: Some(r1.id),
                ..Patch::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(same.content.depends_on.len(), 1);

    let moved = f
        .svc
        .update(
            i.id,
            Patch {
                repo_id: Some(r2.id),
                ..Patch::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(moved.repo_id, r2.id);
    assert!(moved.content.depends_on.is_empty());

    let err = f
        .svc
        .update(
            i.id,
            Patch {
                repo_id: Some(RepoId::new()),
                ..Patch::default()
            },
        )
        .await
        .unwrap_err();
    assert!(matches!(err, IntentError::RepoNotFound), "{err:?}");
}

#[tokio::test]
async fn unknown_intent_is_not_found() {
    let f = fx().await;
    assert!(matches!(
        f.svc.get(IntentId::new()).await.unwrap_err(),
        IntentError::NotFound
    ));
    let err = f
        .svc
        .update(IntentId::new(), Patch::default())
        .await
        .unwrap_err();
    assert!(matches!(err, IntentError::NotFound), "{err:?}");
    assert_eq!(err.code(), "intent_not_found");
}

#[tokio::test]
async fn list_filters_by_state_and_repo() {
    let f = fx().await;
    let r1 = f.repo("r1").await;
    let r2 = f.repo("r2").await;
    let a = f.text_intent(&r1).await;
    let b = f.text_intent(&r2).await;
    f.finish_polish(b.id, IntentState::Complete).await;
    let all = f.svc.list(IntentFilter::default()).await.unwrap();
    assert_eq!(all.len(), 2);
    let drafts = f
        .svc
        .list(IntentFilter {
            state: Some(IntentState::Draft),
            repo_id: None,
        })
        .await
        .unwrap();
    assert_eq!(drafts.iter().map(|i| i.id).collect::<Vec<_>>(), vec![a.id]);
    let in_r2 = f
        .svc
        .list(IntentFilter {
            state: None,
            repo_id: Some(r2.id),
        })
        .await
        .unwrap();
    assert_eq!(in_r2.iter().map(|i| i.id).collect::<Vec<_>>(), vec![b.id]);
}

#[tokio::test]
async fn reservations_serialize_per_intent() {
    let f = fx().await;
    let id = IntentId::new();
    let first = f.svc.reserve(id).await;
    let svc = f.svc.clone();
    let waiter = tokio::spawn(async move {
        let _r = svc.reserve(id).await;
    });
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert!(!waiter.is_finished());
    // A different intent is not blocked.
    let _other = f.svc.reserve(IntentId::new()).await;
    drop(first);
    tokio::time::timeout(Duration::from_secs(1), waiter)
        .await
        .unwrap()
        .unwrap();
}

// ------------------------------------------------------------ polish (Task 6)

#[tokio::test]
async fn polish_asks_questions_then_pass_two_reaches_review() {
    let f = real_fx().await;
    let repo = f.repo("r1").await;
    f.h.script(vec![pass1("Add a build cache", 3), pass2(&[])]);
    let mut sub = f.bus.subscribe(None).unwrap();
    let i = f.text_intent(&repo).await;

    let q = f.wait_phase(i.id, Phase::Questions).await;
    assert_eq!(q.state, IntentState::Draft);
    assert_eq!(q.content.title, "Add a build cache");
    assert_eq!(q.content.kind, IntentKind::Enhancement);
    assert_eq!(q.content.current_behavior, "Builds take ten minutes.");
    assert_eq!(q.slug, "add-a-build-cache");
    assert_eq!(q.content.questions.len(), 3);
    assert_eq!(
        f.versions_of(i.id).await,
        [VersionAuthor::Seed, VersionAuthor::Polish1]
    );
    let calls = f.h.calls();
    assert_eq!(calls.len(), 1);
    assert!(calls[0].prompt.contains("pass 1 of 2"));
    assert!(calls[0].prompt.contains("make it faster"));
    assert_eq!(calls[0].cwd, repo.path);
    assert_eq!(calls[0].model, None);

    let qs = q.content.questions.clone();
    let a = f
        .svc
        .answer(i.id, qs[0].id, AnswerInput::Option("o1".into()))
        .await
        .unwrap();
    assert_eq!(a.phase, Phase::Questions);
    assert_eq!(
        a.content.questions[0].answer,
        Answer::Option {
            option_id: "o1".into()
        }
    );
    let b = f
        .svc
        .answer(i.id, qs[1].id, AnswerInput::Skip)
        .await
        .unwrap();
    assert_eq!(b.phase, Phase::Questions);
    assert_eq!(b.content.questions[1].answer, Answer::Skipped);
    assert_eq!(b.content.questions_open(), 1);
    let c = f
        .svc
        .answer(i.id, qs[2].id, AnswerInput::Option("o2".into()))
        .await
        .unwrap();
    assert_eq!(c.phase, Phase::Polishing { pass: 2 });
    assert_eq!(f.svc.get(i.id).await.unwrap(), c);

    let r = f.wait_phase(i.id, Phase::Review).await;
    assert_eq!(r.state, IntentState::Draft);
    assert_eq!(r.content.pending_count(), 3);
    assert_eq!(
        r.content.criteria[0].text,
        "Builds finish in under a minute"
    );
    assert_eq!(r.content.criteria[0].status, ItemStatus::Pending);
    assert_eq!(r.content.questions, c.content.questions);
    assert_eq!(
        f.versions_of(i.id).await,
        [
            VersionAuthor::Seed,
            VersionAuthor::Polish1,
            VersionAuthor::Polish2
        ]
    );
    let second = &f.h.calls()[1];
    assert!(second.prompt.contains("pass 2 of 2"));
    assert!(second.prompt.contains("A: Yes 1"));
    assert!(second.prompt.contains("A: No 3"));

    // Every step published an update, in order, with increasing updated_at.
    let updates = updates_until(&mut sub, i.id, |x| x.phase == Phase::Review).await;
    let phases: Vec<Phase> = updates.iter().map(|x| x.phase.clone()).collect();
    assert_eq!(
        phases,
        [
            Phase::Questions,
            Phase::Questions,
            Phase::Questions,
            Phase::Polishing { pass: 2 },
            Phase::Review
        ]
    );
    let mut last = i.updated_at;
    for u in &updates {
        assert!(u.updated_at > last, "{} !> {last}", u.updated_at);
        last = u.updated_at;
    }
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(f.h.entered(), 2, "pass 2 ran more than once");
}

/// Makes every save of an intent into the phase `kind` fail, through a
/// trigger on the database file of a [`file_fx`]. Keep the pool alive.
async fn refuse_saves_into_phase(f: &Fx, kind: &str) -> sqlx::SqlitePool {
    let raw = sqlx::SqlitePool::connect_with(
        sqlx::sqlite::SqliteConnectOptions::new().filename(f.tmp.path().join("smithagents.db")),
    )
    .await
    .unwrap();
    // `kind` is one of this file's own phase names, never outside input.
    sqlx::query(sqlx::AssertSqlSafe(format!(
        "CREATE TRIGGER refuse_{kind} BEFORE UPDATE ON intents \
         WHEN json_extract(NEW.phase_json, '$.kind') = '{kind}' \
         BEGIN SELECT RAISE(ABORT, 'injected failure'); END"
    )))
    .execute(&raw)
    .await
    .unwrap();
    raw
}

#[tokio::test]
async fn a_failed_pass_one_save_leaves_no_polish_version() {
    let f = file_fx(true).await;
    let repo = f.repo("r1").await;
    let _raw = refuse_saves_into_phase(&f, "questions").await;
    f.h.script(vec![pass1("Add a build cache", 2)]);
    let i = f.text_intent(&repo).await;

    let failed = f.wait(i.id, is_failed).await;
    assert_eq!(failure(&failed).0, 1);
    assert_eq!(failed.content.title, "Untitled intent");
    assert_eq!(f.versions_of(i.id).await, [VersionAuthor::Seed]);
}

#[tokio::test]
async fn a_failed_pass_two_save_leaves_no_polish_version() {
    let f = file_fx(true).await;
    let repo = f.repo("r1").await;
    let _raw = refuse_saves_into_phase(&f, "review").await;
    f.h.script(vec![pass1("Add a build cache", 0), pass2(&[])]);
    let i = f.text_intent(&repo).await;

    let failed = f.wait(i.id, is_failed).await;
    assert_eq!(failure(&failed).0, 2);
    assert!(failed.content.criteria.is_empty());
    assert_eq!(
        f.versions_of(i.id).await,
        [VersionAuthor::Seed, VersionAuthor::Polish1]
    );
}

#[tokio::test]
async fn zero_questions_goes_straight_to_pass_two() {
    let f = real_fx().await;
    let repo = f.repo("r1").await;
    f.h.script(vec![pass1("Fix the login bug", 0), pass2(&[])]);
    let i = f.text_intent(&repo).await;
    let r = f.wait_phase(i.id, Phase::Review).await;
    assert_eq!(r.state, IntentState::Draft);
    assert!(r.content.questions.is_empty());
    assert_eq!(r.content.pending_count(), 3);
    assert_eq!(
        f.versions_of(i.id).await,
        [
            VersionAuthor::Seed,
            VersionAuthor::Polish1,
            VersionAuthor::Polish2
        ]
    );
    let calls = f.h.calls();
    assert_eq!(calls.len(), 2);
    assert!(calls[1].prompt.contains("(no questions were asked)"));
}

#[tokio::test]
async fn nothing_to_review_completes_at_once() {
    let f = real_fx().await;
    let repo = f.repo("r1").await;
    f.h.script(vec![pass1("Tidy imports", 0), empty_pass2()]);
    let i = f.text_intent(&repo).await;
    let r = f.wait(i.id, |x| x.state == IntentState::Complete).await;
    assert_eq!(r.phase, Phase::Review);
    assert!(r.is_complete_content());
}

#[tokio::test]
async fn slug_follows_title_and_collisions_get_suffixes() {
    let f = real_fx().await;
    let r1 = f.repo("r1").await;
    let r2 = f.repo("r2").await;
    let mut slugs = Vec::new();
    for repo in [&r1, &r1, &r1, &r2] {
        f.h.script(vec![pass1("Add a build cache!", 1)]);
        let i = f.text_intent(repo).await;
        slugs.push(f.wait_phase(i.id, Phase::Questions).await.slug);
    }
    assert_eq!(
        slugs,
        [
            "add-a-build-cache",
            "add-a-build-cache-2",
            "add-a-build-cache-3",
            "add-a-build-cache"
        ]
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn concurrent_same_titles_get_unique_slugs() {
    let f = real_fx().await;
    let repo = f.repo("r1").await;
    f.h.hold();
    f.h.script((0..4).map(|_| pass1("Same title", 1)).collect());
    let mut ids = Vec::new();
    for _ in 0..4 {
        ids.push(f.text_intent(&repo).await.id);
    }
    // All four results land at once, so the slug checks and saves interleave.
    f.h.release(4);
    let mut slugs = Vec::new();
    for id in &ids {
        slugs.push(f.wait_phase(*id, Phase::Questions).await.slug);
    }
    slugs.sort();
    assert_eq!(
        slugs,
        ["same-title", "same-title-2", "same-title-3", "same-title-4"]
    );
    // A save retried after a slug conflict left no extra version behind.
    for id in &ids {
        assert_eq!(
            f.versions_of(*id).await,
            [VersionAuthor::Seed, VersionAuthor::Polish1]
        );
    }
}

#[tokio::test]
async fn long_colliding_title_keeps_the_slug_within_48_chars() {
    let f = real_fx().await;
    let repo = f.repo("r1").await;
    let title = "word ".repeat(30);
    let mut slugs = Vec::new();
    for _ in 0..2 {
        f.h.script(vec![pass1(&title, 1)]);
        let i = f.text_intent(&repo).await;
        slugs.push(f.wait_phase(i.id, Phase::Questions).await.slug);
    }
    assert_ne!(slugs[0], slugs[1]);
    assert!(slugs[1].ends_with("-2"), "{}", slugs[1]);
    for s in &slugs {
        assert!(s.len() <= 48 && !s.contains("--"), "{s}");
    }
}

#[tokio::test]
async fn slug_is_kept_once_sent() {
    let f = real_fx().await;
    let repo = f.repo("r1").await;
    f.h.script(vec![Err(HarnessError::Timeout)]);
    let i = f.text_intent(&repo).await;
    let mut failed = f.wait(i.id, is_failed).await;
    failed.slug = "kept-slug".into();
    failed.sent_at = Some(chrono::Utc::now());
    f.store.save_intent(&failed).await.unwrap();
    f.h.script(vec![pass1("A brand new title", 1)]);
    f.svc.retry_polish(i.id).await.unwrap();
    let q = f.wait_phase(i.id, Phase::Questions).await;
    assert_eq!(q.content.title, "A brand new title");
    assert_eq!(q.slug, "kept-slug");
}

#[tokio::test]
async fn polish_model_is_passed_to_the_harness() {
    let f = real_fx().await;
    let repo = f.repo("r1").await;
    let svc = IntentService::new(IntentServiceConfig {
        store: f.store.clone(),
        bus: f.bus.clone(),
        harness: f.h.clone(),
        agents: f.agents.clone(),
        paths: f.paths.clone(),
        kicker: None,
        tasks: f.tasks.clone(),
    });
    // A clone taken before the model is set sees it too (shared state).
    let early = svc.clone();
    let _svc = svc.with_polish_model(Some("haiku".into()));
    f.h.script(vec![pass1("T", 0), pass2(&[])]);
    let i = early
        .create(CreateIntentRequest {
            kind: None,
            repo_id: Some(repo.id),
            seed: SeedInput::Text("x".into()),
        })
        .await
        .unwrap();
    f.wait_phase(i.id, Phase::Review).await;
    let models: Vec<_> = f.h.calls().into_iter().map(|c| c.model).collect();
    assert_eq!(
        models,
        [Some("haiku".to_string()), Some("haiku".to_string())]
    );
}

#[tokio::test]
async fn a_pass_runs_under_the_default_program_with_its_model_and_effort() {
    let f = real_fx().await;
    let repo = f.repo("r1").await;
    let svc = IntentService::new(IntentServiceConfig {
        store: f.store.clone(),
        bus: f.bus.clone(),
        harness: f.h.clone(),
        agents: f.agents.clone(),
        paths: f.paths.clone(),
        kicker: None,
        tasks: f.tasks.clone(),
    })
    .with_polish_model(Some("haiku".into()));
    // First: Claude Code with a model and an effort of its own; the polish
    // model wins.
    svc.set_agent_defaults(AgentDefaults {
        programs: ProgramSettings {
            claude_code: ProgramDefaults {
                model: Some("opus".into()),
                effort: Some(Effort::Max),
            },
            ..Default::default()
        },
        ..Default::default()
    })
    .await
    .unwrap();
    f.h.script(vec![pass1("T", 0), pass2(&[])]);
    let first = svc.create(text_request(&repo)).await.unwrap();
    f.wait_phase(first.id, Phase::Review).await;
    // Second: agy as the default program; its own model, and no polish model.
    svc.set_agent_defaults(AgentDefaults {
        program: AgentProgram::Agy,
        programs: ProgramSettings {
            agy: ProgramDefaults {
                model: Some("example-model".into()),
                effort: Some(Effort::Low),
            },
            ..Default::default()
        },
        ..Default::default()
    })
    .await
    .unwrap();
    f.h.script(vec![pass1("T", 0), pass2(&[])]);
    let second = svc.create(text_request(&repo)).await.unwrap();
    f.wait_phase(second.id, Phase::Review).await;
    let seen: Vec<_> =
        f.h.calls()
            .into_iter()
            .map(|c| (c.program, c.model, c.effort))
            .collect();
    let claude = (
        AgentProgram::ClaudeCode,
        Some("haiku".to_owned()),
        Some(Effort::Max),
    );
    let agy = (
        AgentProgram::Agy,
        Some("example-model".to_owned()),
        Some(Effort::Low),
    );
    assert_eq!(
        seen,
        [claude.clone(), claude, agy.clone(), agy],
        "both passes of each intent"
    );
}

#[tokio::test]
async fn a_stored_model_that_is_not_a_model_name_is_no_model_for_a_pass() {
    let logs = logs();
    let f = real_fx().await;
    let repo = f.repo("r1").await;
    // Stored as a hand-edited database could hold it: the PUT refuses it.
    f.store
        .set_setting(
            "agent_defaults",
            &AgentDefaults {
                programs: ProgramSettings {
                    claude_code: ProgramDefaults {
                        model: Some("--dangerous flag".into()),
                        effort: Some(Effort::Low),
                    },
                    ..Default::default()
                },
                ..Default::default()
            },
        )
        .await
        .unwrap();
    f.h.script(vec![pass1("T", 0), pass2(&[])]);
    let i = f.svc.create(text_request(&repo)).await.unwrap();
    f.wait_phase(i.id, Phase::Review).await;
    let seen: Vec<_> =
        f.h.calls()
            .into_iter()
            .map(|c| (c.model, c.effort))
            .collect();
    assert_eq!(seen, [(None, Some(Effort::Low)), (None, Some(Effort::Low))]);
    // The log says it by kind alone: the capture is proved by finding the
    // line of each pass before anything is said of its content. The value is
    // this test's own, so no other test's line is mistaken for it.
    let text = logs.text();
    let kind = "a model that is not a model name was left out of a polish pass's request";
    assert_eq!(
        text.lines().filter(|l| l.contains(kind)).count(),
        2,
        "one line for each pass"
    );
    assert!(!text.contains("--dangerous flag"), "the value was logged");
}

#[tokio::test]
async fn a_whole_save_keeps_the_isolation_it_read() {
    let f = real_fx().await;
    let isolation = IsolationSettings {
        default: Isolation::Container,
        container: ContainerSettings {
            image: Some("example/agent:2".into()),
            ..ContainerSettings::default()
        },
        ..IsolationSettings::default()
    };
    f.svc
        .set_agent_defaults(AgentDefaults {
            isolation: isolation.clone(),
            ..AgentDefaults::default()
        })
        .await
        .unwrap();
    let read = f.svc.agent_defaults().await.unwrap();
    assert_eq!(read.isolation, isolation);
    let saved = f
        .svc
        .put_agent_defaults(smithagents_server::intents::AgentDefaultsRequest::from(
            AgentDefaults {
                queue_limit: Some(4),
                ..read
            },
        ))
        .await
        .unwrap();
    assert_eq!(saved.isolation, isolation);
}

#[tokio::test]
async fn a_stored_model_that_is_not_a_model_name_reads_as_absent_and_a_whole_save_writes_it_away() {
    let f = real_fx().await;
    f.store
        .set_setting(
            "agent_defaults",
            &AgentDefaults {
                queue_limit: Some(3),
                programs: ProgramSettings {
                    claude_code: ProgramDefaults {
                        model: Some("--stored bad".into()),
                        effort: Some(Effort::Low),
                    },
                    agy: ProgramDefaults {
                        model: Some("example-model".into()),
                        effort: None,
                    },
                    ..Default::default()
                },
                ..Default::default()
            },
        )
        .await
        .unwrap();
    // What the API reports: no model for the one that is not a name; every
    // other member as stored.
    let read = f.svc.agent_defaults().await.unwrap();
    assert_eq!(read.programs.claude_code.model, None);
    assert_eq!(read.programs.claude_code.effort, Some(Effort::Low));
    assert_eq!(
        read.programs.agy.model.as_deref(),
        Some("example-model"),
        "a model name is kept"
    );
    // The app's whole-record save sends what it read back: it is accepted
    // and the bad text is gone.
    let saved = f
        .svc
        .put_agent_defaults(smithagents_server::intents::AgentDefaultsRequest::from(
            AgentDefaults {
                queue_limit: Some(4),
                ..read
            },
        ))
        .await
        .unwrap();
    assert_eq!(saved.programs.claude_code.model, None);
    let stored: AgentDefaults = f
        .store
        .get_setting("agent_defaults")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(stored.programs.claude_code.model, None);
    assert_eq!(stored.queue_limit, Some(4));
}

#[tokio::test]
async fn a_put_that_omits_programs_answers_with_no_bad_model_and_stores_nothing_new() {
    use smithagents_server::intents::AgentDefaultsRequest;
    let f = real_fx().await;
    // Stored as a hand-edited database could hold it.
    f.store
        .set_setting(
            "agent_defaults",
            &AgentDefaults {
                programs: ProgramSettings {
                    claude_code: ProgramDefaults {
                        model: Some("-p rm".into()),
                        effort: Some(Effort::Low),
                    },
                    ..Default::default()
                },
                ..Default::default()
            },
        )
        .await
        .unwrap();
    // A PUT with no `programs` keeps what is stored, but its answer reports
    // the bad model as absent, as a read of the defaults does.
    let answer = f
        .svc
        .put_agent_defaults(AgentDefaultsRequest {
            queue_limit: Some(4),
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(answer.programs.claude_code.model, None);
    assert_eq!(answer.programs.claude_code.effort, Some(Effort::Low));
    assert_eq!(answer.queue_limit, Some(4));
    assert_eq!(answer, f.svc.agent_defaults().await.unwrap());
    let stored: AgentDefaults = f
        .store
        .get_setting("agent_defaults")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        stored.programs.claude_code.model.as_deref(),
        Some("-p rm"),
        "the omitted member keeps what is stored"
    );

    // A PUT that does carry `programs` answers what it stored.
    let given = ProgramSettings {
        claude_code: ProgramDefaults {
            model: Some("example-model".into()),
            effort: None,
        },
        ..Default::default()
    };
    let answer = f
        .svc
        .put_agent_defaults(AgentDefaultsRequest {
            programs: Some(given.clone()),
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(answer.programs, given);
    let stored: AgentDefaults = f
        .store
        .get_setting("agent_defaults")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(stored.programs, given);
}

#[tokio::test]
async fn a_pass_s_failures_name_its_program() {
    let f = real_fx().await;
    let repo = f.repo("r1").await;
    let failed = |i: &Intent| matches!(i.phase, Phase::Failed { .. });
    for (answer, sentence) in [
        (
            HarnessError::Spawn(std::io::ErrorKind::NotFound.into()),
            "polish pass 1 could not start Claude Code; check that it is installed, then retry",
        ),
        (
            HarnessError::Failed("x".into()),
            "polish pass 1 failed in Claude Code; retry",
        ),
    ] {
        f.h.script(vec![Err(answer)]);
        let i = f.svc.create(text_request(&repo)).await.unwrap();
        assert_eq!(
            failure(&f.wait(i.id, failed).await),
            (1, sentence.to_owned())
        );
    }
}

#[tokio::test]
async fn a_pass_under_another_program_names_that_program_in_its_failures() {
    let f = real_fx().await;
    let repo = f.repo("r1").await;
    f.svc
        .set_agent_defaults(AgentDefaults {
            program: AgentProgram::Agy,
            ..Default::default()
        })
        .await
        .unwrap();
    let failed = |i: &Intent| matches!(i.phase, Phase::Failed { .. });
    for (answer, sentence) in [
        (
            HarnessError::Spawn(std::io::ErrorKind::NotFound.into()),
            "polish pass 1 could not start agy; check that it is installed, then retry",
        ),
        (
            HarnessError::Failed("x".into()),
            "polish pass 1 failed in agy; retry",
        ),
    ] {
        f.h.script(vec![Err(answer)]);
        let i = f.svc.create(text_request(&repo)).await.unwrap();
        assert_eq!(
            failure(&f.wait(i.id, failed).await),
            (1, sentence.to_owned())
        );
    }
}

#[tokio::test]
async fn each_polish_pass_records_its_usage_for_the_intent() {
    let f = real_fx().await;
    let repo = f.repo("r1").await;
    let usage = TurnUsage {
        input_tokens: 1_200,
        output_tokens: 340,
        cache_creation_tokens: 5_000,
        cache_read_tokens: 18_000,
        cost_usd: Some(0.021),
    };
    f.h.fake.set_structured_usage(Some(usage));
    f.h.script(vec![pass1("Faster builds", 0), empty_pass2()]);
    let i = f.text_intent(&repo).await;
    f.wait_phase(i.id, Phase::Review).await;

    let rows = f.store.run_usage_rows().await.unwrap();
    assert_eq!(
        rows.iter()
            .map(|r| (r.kind, r.agent_id, r.intent_id))
            .collect::<Vec<_>>(),
        [
            (RunKind::Polish, None, Some(i.id)),
            (RunKind::Polish, None, Some(i.id))
        ]
    );
    assert!(
        rows.iter()
            .all(|r| r.usage == usage && r.ended_at == f.clock.now()),
        "{rows:?}"
    );

    // A pass whose output is then refused (unusable output) still leaves its row.
    f.h.script(vec![Ok(
        json!({"title": "  ", "kind": "bug", "current_behavior": "", "questions": []}),
    )]);
    let refused = f.text_intent(&repo).await;
    f.wait(refused.id, is_failed).await;
    let rows = f.store.run_usage_rows().await.unwrap();
    assert_eq!(
        rows.iter().map(|r| r.intent_id).collect::<Vec<_>>(),
        [Some(i.id), Some(i.id), Some(refused.id)]
    );
    // The monitor counts all three in its day.
    let day = f.limits.status().await.unwrap().usage.day;
    assert_eq!(day.runs, 3);
}

#[tokio::test]
async fn a_polish_pass_runs_while_the_queue_is_held() {
    let f = real_fx().await;
    let repo = f.repo("r1").await;
    f.probe.set_memory(Some(MemoryReading {
        available_bytes: GIB,
        total_bytes: 32 * GIB,
    }));
    f.limits.sample_now().await;
    f.svc
        .set_agent_defaults(AgentDefaults {
            queue_limit: None,
            limits: Limits {
                memory_min_free_gb: Some(4),
                ..Limits::default()
            },
            ..AgentDefaults::default()
        })
        .await
        .unwrap();
    let holds = f.limits.status().await.unwrap().holds;
    assert!(matches!(holds[..], [Hold::Memory { .. }]), "{holds:?}");

    f.h.script(vec![pass1("Faster builds", 0), pass2(&[])]);
    let i = f.text_intent(&repo).await;

    // Both passes run under the hold.
    f.wait_phase(i.id, Phase::Review).await;
    assert_eq!(
        f.versions_of(i.id).await,
        [
            VersionAuthor::Seed,
            VersionAuthor::Polish1,
            VersionAuthor::Polish2
        ]
    );
}

#[tokio::test]
async fn send_with_every_limit_off_reads_nothing_of_the_limits() {
    let f = file_fx(true).await;
    let repo = f.repo("r1").await;
    let x = f.complete_intent(&repo, None, None).await;
    let raw = sqlx::SqlitePool::connect_with(
        sqlx::sqlite::SqliteConnectOptions::new().filename(f.tmp.path().join("smithagents.db")),
    )
    .await
    .unwrap();
    sqlx::query("DROP TABLE plan_windows")
        .execute(&raw)
        .await
        .unwrap();

    // With a limit on, Send asks the limits, which cannot be read.
    f.svc
        .set_agent_defaults(AgentDefaults {
            queue_limit: None,
            limits: Limits {
                tokens_per_day: Some(5_000_000),
                ..Limits::default()
            },
            ..AgentDefaults::default()
        })
        .await
        .unwrap();
    let err = f.svc.send(x.id).await.unwrap_err();
    assert_eq!(err.code(), "store_error");
    assert_eq!(f.svc.get(x.id).await.unwrap().state, IntentState::Complete);

    // With every limit off it asks them nothing, and x starts.
    f.svc
        .set_agent_defaults(AgentDefaults::default())
        .await
        .unwrap();
    assert_eq!(f.svc.send(x.id).await.unwrap().state, IntentState::Sent);
}

/// Pass 1 fails with whatever is scripted (or panics); retry then succeeds.
async fn fail_pass_one_then_retry(f: &Fx, repo: &Repo) {
    let mut sub = f.bus.subscribe(None).unwrap();
    let i = f.text_intent(repo).await;
    let failed = f.wait(i.id, is_failed).await;
    let (pass, message) = failure(&failed);
    assert_eq!(pass, 1);
    assert_user_readable(&message);
    assert_eq!(failed.state, IntentState::Draft);
    assert_eq!(failed.slug, i.slug, "a failed pass keeps the slug");
    assert_eq!(failed.content, i.content, "a failed pass keeps the content");
    assert_eq!(f.versions_of(i.id).await, [VersionAuthor::Seed]);
    let ev = updates_until(&mut sub, i.id, is_failed).await;
    assert!(ev.last().unwrap().updated_at > i.updated_at);

    f.h.script(vec![pass1("Retried", 0), pass2(&[])]);
    let retried = f.svc.retry_polish(i.id).await.unwrap();
    assert_eq!(retried.phase, Phase::Polishing { pass: 1 });
    assert!(retried.updated_at > failed.updated_at);
    let ev = updates_until(&mut sub, i.id, |x| x.phase == Phase::Polishing { pass: 1 }).await;
    assert_eq!(ev.last().unwrap(), &retried);
    let r = f.wait_phase(i.id, Phase::Review).await;
    assert_eq!(r.content.title, "Retried");
    assert_eq!(r.slug, "retried");
}

#[tokio::test]
async fn harness_timeout_fails_and_retry_succeeds() {
    let f = real_fx().await;
    let repo = f.repo("r1").await;
    f.h.script(vec![Err(HarnessError::Timeout)]);
    fail_pass_one_then_retry(&f, &repo).await;
}

#[tokio::test]
async fn invalid_output_fails_and_retry_succeeds() {
    let f = real_fx().await;
    let repo = f.repo("r1").await;
    f.h.script(vec![Err(HarnessError::InvalidOutput(
        "no JSON object in claude output".into(),
    ))]);
    fail_pass_one_then_retry(&f, &repo).await;
}

#[tokio::test]
async fn unusable_output_fails_and_retry_succeeds() {
    let f = real_fx().await;
    let repo = f.repo("r1").await;
    // Valid JSON that `apply_pass1` rejects (empty title).
    f.h.script(vec![Ok(
        json!({"title": "  ", "kind": "bug", "current_behavior": "", "questions": []}),
    )]);
    fail_pass_one_then_retry(&f, &repo).await;
}

#[tokio::test]
async fn harness_failure_text_does_not_reach_the_message() {
    let f = real_fx().await;
    let repo = f.repo("r1").await;
    f.h.script(vec![Err(HarnessError::Failed(
        "You are helping turn a rough request: make it faster; key sk-ant-123".into(),
    ))]);
    fail_pass_one_then_retry(&f, &repo).await;
}

#[tokio::test]
async fn a_pass_that_could_not_start_says_what_is_missing() {
    // claude, or the folder to run it in: the person fixes different things.
    let cases = [
        (
            HarnessError::Spawn(std::io::ErrorKind::NotFound.into()),
            "polish pass 1 could not start Claude Code; check that it is installed, then retry",
        ),
        (
            HarnessError::MissingCwd("/moved/repo".into()),
            "polish pass 1 could not find the repository's folder; check that it is still there, then retry",
        ),
    ];
    for (error, sentence) in cases {
        let f = real_fx().await;
        let repo = f.repo("r1").await;
        f.h.script(vec![Err(error)]);
        let i = f.text_intent(&repo).await;
        let failed = f.wait(i.id, is_failed).await;
        assert_eq!(failure(&failed), (1, sentence.to_owned()));
        assert_user_readable(sentence);
    }
}

#[tokio::test]
async fn a_program_too_old_for_polish_says_to_update_it() {
    let f = real_fx().await;
    let repo = f.repo("r1").await;
    f.h.script(vec![Err(HarnessError::ProgramTooOld {
        program: "Claude Code",
        needs: "2.1.259",
        option: "--restricted",
    })]);
    let i = f.text_intent(&repo).await;
    let failed = f.wait(i.id, is_failed).await;
    let sentence = "polish pass 1 could not run: Claude Code is older than this version of SmithAgents needs (2.1.259 or later) and must be updated";
    assert_eq!(failure(&failed), (1, sentence.to_owned()));
    assert_user_readable(sentence);
    assert!(!sentence.contains("retry") && !sentence.contains("unknown option"));
    // The pass was not tried again in any other way.
    assert_eq!(f.h.calls().len(), 1);
}

// A program that is not older than the minimum, or whose version cannot be
// read, and refuses an option lacks it: updating may not help, so the
// sentence names the option and says neither "update" nor "retry".
#[tokio::test]
async fn a_program_that_lacks_an_option_says_which() {
    let f = real_fx().await;
    let repo = f.repo("r1").await;
    f.h.script(vec![Err(HarnessError::ProgramLacksOption {
        program: "Claude Code",
        option: "--permission-prompts",
    })]);
    let i = f.text_intent(&repo).await;
    let failed = f.wait(i.id, is_failed).await;
    let sentence = "polish pass 1 could not run: this version of Claude Code lacks an option SmithAgents needs (--permission-prompts)";
    assert_eq!(failure(&failed), (1, sentence.to_owned()));
    assert_user_readable(sentence);
    assert!(!sentence.contains("retry") && !sentence.contains("update"));
    assert_eq!(f.h.calls().len(), 1);
}

#[tokio::test]
async fn every_intents_polish_runs_in_its_repositorys_folder() {
    // Whatever made the intent, both passes and a retried one run in the
    // folder its repository was added with, with source control or without:
    // never an agent's worktree, not even the one a chat seed comes from.
    let f = real_fx().await;
    let repo = f.repo("r1").await;
    let plain = f.plain_repo("folder").await;
    let agent = f.agent(&repo).await;
    assert_ne!(agent.worktree_path, repo.path);
    f.store
        .append_message(agent.id, Role::User, "add a cache")
        .await
        .unwrap();
    let chat = CreateIntentRequest {
        kind: None,
        repo_id: None,
        seed: SeedInput::Chat {
            agent_id: agent.id,
            from_seq: None,
            to_seq: None,
        },
    };
    let feedback = FeedbackOrigin {
        folder: "docs/issues/x".into(),
        branch: "feedback/x".into(),
        commit: "0".repeat(40),
        idea: None,
    };
    let idea = FeedbackOrigin {
        branch: "idea/x".into(),
        idea: Some(IdeaPackage {
            explainer: true,
            diagrams: false,
            demo_video: false,
            pr_url: None,
            not_done: None,
            implementation_intent_id: None,
            pr_commit: None,
            pr_pushed: false,
        }),
        ..feedback.clone()
    };
    let cases = [
        ("typed", &repo, text_request(&repo), None),
        ("typed, plain folder", &plain, text_request(&plain), None),
        ("chat", &repo, chat, None),
        (
            "feedback",
            &repo,
            text_request(&repo),
            Some(feedback.into()),
        ),
        ("idea", &repo, text_request(&repo), Some(idea.into())),
        ("ticket", &repo, text_request(&repo), Some(record_origin())),
    ];
    for (what, repo, request, origin) in cases {
        let before = f.h.calls().len();
        f.h.script(vec![
            pass1("T", 0),
            Err(HarnessError::Timeout),
            Err(HarnessError::Timeout),
        ]);
        let extras = CreateExtras {
            origin,
            ..CreateExtras::default()
        };
        let i = f.svc.create_with(request, extras).await.unwrap();
        assert_eq!(i.repo_id, repo.id, "{what}");
        assert_eq!(failure(&f.wait(i.id, is_failed).await).0, 2, "{what}");
        f.svc.retry_polish(i.id).await.unwrap();
        assert_eq!(failure(&f.wait(i.id, is_failed).await).0, 2, "{what}");
        let calls = f.h.calls();
        assert_eq!(calls.len(), before + 3, "{what}");
        for call in &calls[before..] {
            assert_eq!(call.cwd, repo.path, "{what}");
        }
    }
}

#[tokio::test]
async fn panic_inside_the_harness_fails_and_retry_succeeds() {
    let logs = logs();
    let f = real_fx().await;
    let repo = f.repo("r1").await;
    f.h.panic_next();
    fail_pass_one_then_retry(&f, &repo).await;
    // A panic's message can hold anything the pass held: the log says only
    // that it panicked.
    assert!(!logs.lines_with(&["polish pass panicked"]).is_empty());
    assert_eq!(
        logs.lines_with(&["test harness panic inside run_structured"]),
        Vec::<String>::new()
    );
}

#[tokio::test]
async fn pass_two_failure_retries_pass_two_only() {
    let f = real_fx().await;
    let repo = f.repo("r1").await;
    f.h.script(vec![pass1("T", 0), Err(HarnessError::Timeout)]);
    let i = f.text_intent(&repo).await;
    let failed = f.wait(i.id, is_failed).await;
    let (pass, message) = failure(&failed);
    assert_eq!(pass, 2);
    assert_user_readable(&message);
    assert_eq!(failed.content.title, "T", "pass 1 result is kept");

    f.h.script(vec![pass2(&[])]);
    let retried = f.svc.retry_polish(i.id).await.unwrap();
    assert_eq!(retried.phase, Phase::Polishing { pass: 2 });
    f.wait_phase(i.id, Phase::Review).await;
    let calls = f.h.calls();
    assert_eq!(calls.len(), 3);
    assert!(calls[2].prompt.contains("pass 2 of 2"));
    assert_eq!(
        f.versions_of(i.id).await,
        [
            VersionAuthor::Seed,
            VersionAuthor::Polish1,
            VersionAuthor::Polish2
        ]
    );
}

#[tokio::test]
async fn answer_validation_and_already_answered() {
    let f = real_fx().await;
    let repo = f.repo("r1").await;
    f.h.script(vec![pass1("T", 2)]);
    let i = f.text_intent(&repo).await;
    let q = f.wait_phase(i.id, Phase::Questions).await;
    let q0 = q.content.questions[0].id;

    let err = f
        .svc
        .answer(i.id, QuestionId::new(), AnswerInput::Skip)
        .await
        .unwrap_err();
    assert!(matches!(err, IntentError::Invalid(_)), "{err:?}");
    let err = f
        .svc
        .answer(i.id, q0, AnswerInput::Option("o9".into()))
        .await
        .unwrap_err();
    assert!(matches!(err, IntentError::Invalid(_)), "{err:?}");
    assert_eq!(err.code(), "invalid");
    let err = f
        .svc
        .answer(IntentId::new(), q0, AnswerInput::Skip)
        .await
        .unwrap_err();
    assert!(matches!(err, IntentError::NotFound), "{err:?}");

    f.svc
        .answer(i.id, q0, AnswerInput::Option("o2".into()))
        .await
        .unwrap();
    for again in [AnswerInput::Option("o1".into()), AnswerInput::Skip] {
        let err = f.svc.answer(i.id, q0, again).await.unwrap_err();
        assert!(matches!(err, IntentError::AlreadyAnswered), "{err:?}");
        assert_eq!(err.code(), "already_answered");
        assert_eq!(err.to_string(), "question already answered");
    }
    let stored = f.svc.get(i.id).await.unwrap();
    assert_eq!(
        stored.content.questions[0].answer,
        Answer::Option {
            option_id: "o2".into()
        }
    );
    assert_eq!(stored.phase, Phase::Questions);
    assert_eq!(f.h.entered(), 1, "no pass 2 while a question is open");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn concurrent_answers_to_the_last_two_questions_run_pass_two_once() {
    let f = real_fx().await;
    let repo = f.repo("r1").await;
    f.h.script(vec![pass1("T", 3), pass2(&[])]);
    let i = f.text_intent(&repo).await;
    let q = f.wait_phase(i.id, Phase::Questions).await;
    let qs: Vec<QuestionId> = q.content.questions.iter().map(|q| q.id).collect();
    f.svc.answer(i.id, qs[0], AnswerInput::Skip).await.unwrap();

    let barrier = Arc::new(tokio::sync::Barrier::new(2));
    let tasks: Vec<_> = [
        (qs[1], AnswerInput::Option("o1".into())),
        (qs[2], AnswerInput::Skip),
    ]
    .into_iter()
    .map(|(qid, a)| {
        let svc = f.svc.clone();
        let barrier = barrier.clone();
        tokio::spawn(async move {
            barrier.wait().await;
            svc.answer(i.id, qid, a).await
        })
    })
    .collect();
    let mut phases = Vec::new();
    for t in tasks {
        phases.push(t.await.unwrap().unwrap().phase);
    }
    assert_eq!(
        phases
            .iter()
            .filter(|p| **p == Phase::Polishing { pass: 2 })
            .count(),
        1,
        "{phases:?}"
    );
    assert!(phases.contains(&Phase::Questions), "{phases:?}");

    let r = f.wait_phase(i.id, Phase::Review).await;
    assert_eq!(r.content.questions_open(), 0);
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(f.h.entered(), 2, "pass 2 must run exactly once");
    let versions = f.versions_of(i.id).await;
    assert_eq!(
        versions
            .iter()
            .filter(|a| **a == VersionAuthor::Polish2)
            .count(),
        1
    );
    assert_eq!(f.svc.get(i.id).await.unwrap().phase, Phase::Review);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn concurrent_answers_to_the_same_last_question_one_wins() {
    let f = real_fx().await;
    let repo = f.repo("r1").await;
    f.h.hold();
    f.h.script(vec![pass1("T", 1), pass2(&[])]);
    let i = f.text_intent(&repo).await;
    f.h.release(1);
    let q = f.wait_phase(i.id, Phase::Questions).await;
    let qid = q.content.questions[0].id;

    let barrier = Arc::new(tokio::sync::Barrier::new(2));
    let tasks: Vec<_> = ["o1", "o2"]
        .into_iter()
        .map(|o| {
            let svc = f.svc.clone();
            let barrier = barrier.clone();
            tokio::spawn(async move {
                barrier.wait().await;
                svc.answer(i.id, qid, AnswerInput::Option(o.into())).await
            })
        })
        .collect();
    let mut results = Vec::new();
    for t in tasks {
        results.push(t.await.unwrap());
    }
    let wins: Vec<_> = results.iter().filter_map(|r| r.as_ref().ok()).collect();
    assert_eq!(wins.len(), 1, "{results:?}");
    assert_eq!(wins[0].phase, Phase::Polishing { pass: 2 });
    let err = results.iter().find_map(|r| r.as_ref().err()).unwrap();
    assert!(
        matches!(err, IntentError::InvalidState { .. }),
        "conflict expected, got {err:?}"
    );
    // Pass 2 is held at the gate; a second pass-2 job would be counted on
    // entry while still held.
    f.h.wait_entered(2).await;
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(f.h.entered(), 2, "pass 2 started more than once");
    f.h.release(1);
    f.wait_phase(i.id, Phase::Review).await;
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(f.h.entered(), 2);
}

#[tokio::test]
async fn answer_and_retry_while_polishing_are_conflicts() {
    let f = real_fx().await;
    let repo = f.repo("r1").await;
    f.h.hold();
    f.h.script(vec![pass1("T", 1), pass2(&[])]);
    let i = f.text_intent(&repo).await;

    // Pass 1 is held in the harness.
    let err = f.svc.retry_polish(i.id).await.unwrap_err();
    assert!(matches!(err, IntentError::Polishing), "{err:?}");
    assert_eq!(err.code(), "polishing");
    let err = f
        .svc
        .answer(i.id, QuestionId::new(), AnswerInput::Skip)
        .await
        .unwrap_err();
    assert!(matches!(err, IntentError::InvalidState { .. }), "{err:?}");

    f.h.release(1);
    let q = f.wait_phase(i.id, Phase::Questions).await;
    let qid = q.content.questions[0].id;
    let err = f.svc.retry_polish(i.id).await.unwrap_err();
    assert!(matches!(err, IntentError::InvalidState { .. }), "{err:?}");
    let started = f.svc.answer(i.id, qid, AnswerInput::Skip).await.unwrap();
    assert_eq!(started.phase, Phase::Polishing { pass: 2 });

    // Pass 2 is held in the harness: answering again and retrying conflict.
    let err = f
        .svc
        .answer(i.id, qid, AnswerInput::Option("o1".into()))
        .await
        .unwrap_err();
    assert!(matches!(err, IntentError::InvalidState { .. }), "{err:?}");
    assert_eq!(err.code(), "invalid_state");
    assert_eq!(
        err.to_string(),
        "intent is in the polishing phase (pass 2), expected the questions phase"
    );
    let err = f.svc.retry_polish(i.id).await.unwrap_err();
    assert!(matches!(err, IntentError::Polishing), "{err:?}");

    f.h.release(1);
    f.wait_phase(i.id, Phase::Review).await;
    let err = f.svc.retry_polish(i.id).await.unwrap_err();
    assert!(matches!(err, IntentError::InvalidState { .. }), "{err:?}");
    let err = f
        .svc
        .answer(i.id, qid, AnswerInput::Skip)
        .await
        .unwrap_err();
    assert!(matches!(err, IntentError::InvalidState { .. }), "{err:?}");
    assert_eq!(
        err.to_string(),
        "intent is in the review phase, expected the questions phase"
    );
    assert_eq!(f.h.entered(), 2);
    let err = f.svc.retry_polish(IntentId::new()).await.unwrap_err();
    assert!(matches!(err, IntentError::NotFound), "{err:?}");
}

#[tokio::test]
async fn recover_fails_interrupted_polishes() {
    let f = fx().await;
    let repo = f.repo("r1").await;
    let a = f.text_intent(&repo).await;
    let b = f.text_intent(&repo).await;
    let mut stored = f.store.get_intent(b.id).await.unwrap().unwrap();
    stored.phase = Phase::Polishing { pass: 2 };
    f.store.save_intent(&stored).await.unwrap();
    let c = f.text_intent(&repo).await;
    f.finish_polish(c.id, IntentState::Draft).await;
    let c_before = f.store.get_intent(c.id).await.unwrap().unwrap();
    let mut sub = f.bus.subscribe(None).unwrap();

    assert_eq!(f.svc.recover().await.unwrap(), 2);

    let a2 = f.svc.get(a.id).await.unwrap();
    assert_eq!(
        a2.phase,
        Phase::Failed {
            pass: 1,
            message: RESTART_MESSAGE.into()
        }
    );
    assert!(a2.updated_at > a.updated_at);
    assert_eq!(
        f.svc.get(b.id).await.unwrap().phase,
        Phase::Failed {
            pass: 2,
            message: RESTART_MESSAGE.into()
        }
    );
    assert_eq!(f.svc.get(c.id).await.unwrap(), c_before);
    assert_eq!(updates_until(&mut sub, a.id, is_failed).await.len(), 1);
    assert_eq!(updates_until(&mut sub, b.id, is_failed).await.len(), 1);
    assert_eq!(f.svc.recover().await.unwrap(), 0);

    f.svc.retry_polish(a.id).await.unwrap();
    f.svc.retry_polish(b.id).await.unwrap();
    assert_eq!(
        *f.runner.0.lock().unwrap(),
        vec![(a.id, 1), (b.id, 1), (c.id, 1), (a.id, 1), (b.id, 2)]
    );
}

#[tokio::test]
async fn pass_two_sees_same_repo_candidates_and_skip_marker() {
    let f = real_fx().await;
    let r1 = f.repo("r1").await;
    let r2 = f.repo("r2").await;
    let seeder = f.seeder();
    let other = |repo: RepoId, title: &'static str, state: IntentState| {
        let seeder = seeder.clone();
        let store = f.store.clone();
        async move {
            let i = seeder
                .create(CreateIntentRequest {
                    kind: None,
                    repo_id: Some(repo),
                    seed: SeedInput::Text("other".into()),
                })
                .await
                .unwrap();
            let mut i = store.get_intent(i.id).await.unwrap().unwrap();
            i.phase = Phase::Review;
            i.state = state;
            i.content.title = title.into();
            store.save_intent(&i).await.unwrap();
            i
        }
    };
    let alpha = other(r1.id, "Alpha", IntentState::Complete).await;
    let beta = other(r2.id, "Beta", IntentState::Draft).await;
    let gamma = other(r1.id, "Gamma", IntentState::Resolved).await;

    f.h.script(vec![pass1("Target", 1)]);
    let t = f.text_intent(&r1).await;
    let q = f.wait_phase(t.id, Phase::Questions).await;

    // Alpha already depends on the target (confirmed), so the target may not
    // depend on Alpha.
    let mut a = f.store.get_intent(alpha.id).await.unwrap().unwrap();
    a.content.depends_on.push(Item {
        id: ItemId::new(),
        text: "needs target".into(),
        status: ItemStatus::Accepted,
        edited: false,
        intent_ref: Some(t.id),
        fixed: false,
    });
    f.store.save_intent(&a).await.unwrap();

    f.h.script(vec![pass2(&[alpha.id, gamma.id, beta.id, t.id])]);
    f.svc
        .answer(t.id, q.content.questions[0].id, AnswerInput::Skip)
        .await
        .unwrap();
    let r = f.wait_phase(t.id, Phase::Review).await;

    let prompt = f.h.calls()[1].prompt.clone();
    assert!(prompt.contains("pass 2 of 2"));
    assert!(prompt.contains("A: no answer; assume reasonable defaults"));
    assert!(prompt.contains(&alpha.id.to_string()));
    assert!(prompt.contains(&gamma.id.to_string()));
    assert!(prompt.contains("title: Gamma | state: resolved"));
    assert!(
        !prompt.contains(&beta.id.to_string()),
        "cross-repo candidate"
    );
    assert!(
        !prompt.contains(&t.id.to_string()),
        "self is not a candidate"
    );

    let refs: Vec<_> = r.content.depends_on.iter().map(|d| d.intent_ref).collect();
    assert_eq!(refs, [Some(gamma.id)]);
    assert_eq!(r.content.depends_on[0].status, ItemStatus::Pending);
}

// The id pass 2 proposes is the model's text, and a model that read a
// stranger's ticket writes what that ticket asks: it is logged on one line,
// cut, so a line break in it cannot start a log line of its own.
#[tokio::test]
async fn a_dropped_dependency_is_logged_on_one_line() {
    let logs = logs();
    let f = real_fx().await;
    let repo = f.repo("r1").await;
    let given = format!("not-an-id\nFORGED-c0ffee {}", "q".repeat(100));
    f.h.script(vec![
        pass1("Target", 0),
        Ok(json!({
            "preconditions": [],
            "acceptance_criteria": [],
            "stories": [],
            "depends_on": [{"intent_id": given, "reason": "it must land first"}],
        })),
    ]);
    let t = f.text_intent(&repo).await;
    let reviewed = f.wait_phase(t.id, Phase::Review).await;
    assert!(reviewed.content.depends_on.is_empty());

    let lines = logs.lines_with(&[
        &format!("intent_id={}", t.id),
        "dropped a proposed dependency: invalid intent id",
    ]);
    assert_eq!(lines.len(), 1, "{lines:?}");
    let candidate = format!("candidate=not-an-id FORGED-c0ffee {}…", "q".repeat(39));
    assert!(lines[0].contains(&candidate), "{}", lines[0]);
    let text = logs.text();
    assert!(
        !text.lines().any(|l| l.starts_with("FORGED-c0ffee")),
        "a line of the log begins with the candidate's second line"
    );
    assert!(!text.contains(&"q".repeat(40)), "the candidate is not cut");
}

#[tokio::test]
async fn recover_during_pass_one_discards_its_late_result() {
    let f = real_fx().await;
    let repo = f.repo("r1").await;
    f.h.hold();
    f.h.script(vec![pass1("Late result", 1)]);
    let i = f.text_intent(&repo).await;
    f.h.wait_entered(1).await;

    assert_eq!(f.svc.recover().await.unwrap(), 1);
    f.h.release(1);
    f.h.wait_finished(1).await;
    // Give the job time to apply its result, which it must not do.
    tokio::time::sleep(Duration::from_millis(100)).await;

    let after = f.svc.get(i.id).await.unwrap();
    assert_eq!(
        after.phase,
        Phase::Failed {
            pass: 1,
            message: RESTART_MESSAGE.into()
        }
    );
    assert_eq!(after.content, i.content);
    assert_eq!(after.slug, i.slug);
    assert_eq!(f.versions_of(i.id).await, [VersionAuthor::Seed]);
}

// ------------------------------------------------- callers that stop waiting

/// Polls `fut` without pause until it finishes or `budget` of wall-clock
/// time has passed, then drops it unfinished, as a server drops the handler
/// of a client that went away. Sweeping `budget` lands the drop at every
/// stage of the call, including while a store write is in flight. `fut` is
/// polled once before `budget` is looked at, so even a zero budget starts
/// the call: an operation of the service is then run to its end on a task
/// of its own (`detached`), which the drop cannot cut short.
async fn run_then_drop<F: Future>(fut: F, budget: Duration) {
    let mut fut = std::pin::pin!(fut);
    let start = std::time::Instant::now();
    while futures::poll!(fut.as_mut()).is_pending() {
        if start.elapsed() >= budget {
            return;
        }
        tokio::task::yield_now().await;
    }
}

/// `runs` budgets spread evenly over 0 to 1.5 times `full` (the duration of
/// a whole call), so the drops cover the call from start to finish.
fn budgets(full: Duration, runs: u32) -> impl Iterator<Item = Duration> {
    (1..=runs).map(move |k| full * 3 * k / (2 * runs))
}

/// How long a test of dropped calls waits, once they are all dropped, for
/// what they left running to land. Patience with a busy machine, never a
/// limit the service is held to: a dropped call goes on detached from its
/// caller, and its write lands whenever its task next runs.
const SETTLE_PATIENCE: Duration = Duration::from_secs(10);

/// How far apart two reads of a count are that must agree before a test of
/// dropped calls takes the count as final: the moment a pass begun twice
/// for the last intent has to show. Patience, never a limit the service is
/// held to.
const STEADY_FOR: Duration = Duration::from_millis(50);

/// `count` once two reads of it [`STEADY_FOR`] apart agree, for at most
/// [`SETTLE_PATIENCE`].
async fn steady(what: &str, count: impl Fn() -> usize) -> usize {
    let deadline = tokio::time::Instant::now() + SETTLE_PATIENCE;
    let mut last = count();
    loop {
        tokio::time::sleep(STEADY_FOR).await;
        let now = count();
        if now == last {
            return now;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "{what} still changed after {SETTLE_PATIENCE:?}: {now}"
        );
        last = now;
    }
}

/// Polls `look` until it answers `Ok`, for at most [`SETTLE_PATIENCE`].
/// `look` answers `Err` with what it saw while something is still on its
/// way, and panics on what no later write can make right.
async fn until_settled<T, F: Future<Output = Result<T, String>>>(
    what: &str,
    look: impl Fn() -> F,
) -> T {
    let deadline = tokio::time::Instant::now() + SETTLE_PATIENCE;
    loop {
        match look().await {
            Ok(settled) => return settled,
            Err(seen) => assert!(
                tokio::time::Instant::now() < deadline,
                "{what} did not settle within {SETTLE_PATIENCE:?}: {seen}"
            ),
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

/// Puts a seeded intent into the questions phase with one open question.
async fn with_one_question(f: &Fx, id: IntentId) -> QuestionId {
    let mut i = f.store.get_intent(id).await.unwrap().unwrap();
    let qid = QuestionId::new();
    i.phase = Phase::Questions;
    i.content.questions = vec![Question {
        id: qid,
        text: "Which one?".into(),
        options: vec![
            QuestionOption {
                id: "o1".into(),
                label: "This".into(),
            },
            QuestionOption {
                id: "o2".into(),
                label: "That".into(),
            },
        ],
        answer: Answer::Unanswered,
    }];
    f.store.save_intent(&i).await.unwrap();
    qid
}

/// Stopping at every point of the call: the intent never stays in
/// `Polishing` without a job, and every written last answer runs pass 2
/// exactly once. Each call is polled before it is dropped, so its body runs
/// to its end (`run_then_drop`): every answer is written, at the latest
/// some time after the drop. The test waits until every intent has landed
/// in `Review` with its answer written, then until the count of passes 2
/// begun stops changing, and asserts one pass 2 for each intent.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn dropped_answer_calls_never_strand_pass_two() {
    const RUNS: u32 = 40;
    let f = file_fx(true).await;
    let repo = f.repo("r1").await;
    let seeder = f.seeder();
    let seeded = || async {
        let i = seeder
            .create(CreateIntentRequest {
                kind: None,
                repo_id: Some(repo.id),
                seed: SeedInput::Text("x".into()),
            })
            .await
            .unwrap();
        let qid = with_one_question(&f, i.id).await;
        (i.id, qid)
    };
    f.h.script((0..=RUNS).map(|_| pass2(&[])).collect());
    // One whole call, to size the budgets.
    let (id, qid) = seeded().await;
    let started = std::time::Instant::now();
    f.svc.answer(id, qid, AnswerInput::Skip).await.unwrap();
    let full = started.elapsed();
    f.wait_phase(id, Phase::Review).await;

    let mut ids = vec![id];
    for budget in budgets(full, RUNS) {
        let (id, qid) = seeded().await;
        run_then_drop(f.svc.answer(id, qid, AnswerInput::Skip), budget).await;
        // A pass 2 under way ends before the next drop. An answer still on
        // its way shows `Questions` here; the wait below sees it land.
        let end = f
            .wait(id, |x| x.phase != Phase::Polishing { pass: 2 })
            .await;
        match end.phase {
            Phase::Review | Phase::Questions => {}
            other => panic!("dropped after {budget:?}: unexpected {other:?}"),
        }
        ids.push(id);
    }
    // `Questions` with the answer unwritten, or pass 2, is a call still on
    // its way; any other state but `Review` with the answer written fails.
    let (fx, ids) = (&f, &ids);
    let reviewed = until_settled("the dropped answers", || async move {
        let mut reviewed = 0;
        for id in ids {
            let i = fx.store.get_intent(*id).await.unwrap().unwrap();
            let written = i.content.questions[0].answer != Answer::Unanswered;
            match (&i.phase, written) {
                (Phase::Review, true) => reviewed += 1,
                (Phase::Questions, false) => {
                    return Err(format!("{id}'s answer is not written yet"));
                }
                (Phase::Polishing { pass: 2 }, true) => {
                    return Err(format!("{id} is in pass 2"));
                }
                (other, _) => panic!("{id}: unexpected {other:?}, answer written: {written}"),
            }
        }
        Ok(reviewed)
    })
    .await;
    assert_eq!(reviewed, ids.len(), "every dropped answer is written");
    // Every pass 2 has ended; one begun twice for the last intent has a
    // moment to show.
    let entered = steady("the passes 2 begun", || f.h.entered()).await;
    assert_eq!(entered, reviewed, "one pass 2 per written last answer");
}

/// Same for `create` and `retry_polish`, which write `Polishing{pass}` and
/// then start it: a written `Polishing` always comes with exactly one start.
/// Each call is polled before it is dropped, so its body runs to its end
/// (`run_then_drop`): every create makes its intent and every retry retries
/// it, with the write and the start landing on the call's own task, at the
/// latest some time after the drop. The test waits until all have landed,
/// and judges every intent.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn dropped_create_and_retry_calls_never_strand_polishing() {
    const RUNS: u32 = 80;
    let f = file_fx(false).await;
    let repo = f.repo("r1").await;
    let create = || {
        f.svc.create(CreateIntentRequest {
            kind: None,
            repo_id: Some(repo.id),
            seed: SeedInput::Text("x".into()),
        })
    };
    let starts = |id: IntentId, pass: u8| {
        f.runner
            .0
            .lock()
            .unwrap()
            .iter()
            .filter(|s| **s == (id, pass))
            .count()
    };
    let fail = |i: &Intent| {
        let mut failed = i.clone();
        failed.phase = Phase::Failed {
            pass: 2,
            message: "x".into(),
        };
        let store = f.store.clone();
        async move { store.save_intent(&failed).await.unwrap() }
    };

    let started = std::time::Instant::now();
    let first = create().await.unwrap();
    let full_create = started.elapsed();
    fail(&first).await;
    let started = std::time::Instant::now();
    f.svc.retry_polish(first.id).await.unwrap();
    let full_retry = started.elapsed();

    for budget in budgets(full_create, RUNS) {
        run_then_drop(create(), budget).await;
    }
    // Fewer intents than creates, or an intent without its start, is a call
    // still on its way.
    let (fx, starts, first_id) = (&f, &starts, first.id);
    let created: Vec<Intent> = until_settled("the dropped creates", || async move {
        let created: Vec<Intent> = fx
            .svc
            .list(IntentFilter::default())
            .await
            .unwrap()
            .into_iter()
            .filter(|i| i.id != first_id)
            .collect();
        if created.len() < RUNS as usize {
            return Err(format!("{} of {RUNS} intents created", created.len()));
        }
        match created.iter().find(|i| starts(i.id, 1) == 0) {
            Some(i) => Err(format!("created {} without a start", i.id)),
            None => Ok(created),
        }
    })
    .await;
    assert_eq!(
        created.len(),
        RUNS as usize,
        "one intent per dropped create"
    );
    for i in &created {
        assert_eq!(i.phase, Phase::Polishing { pass: 1 });
        assert_eq!(starts(i.id, 1), 1, "created {} without a start", i.id);
    }

    for (i, budget) in created.iter().zip(budgets(full_retry, RUNS)) {
        fail(i).await;
        run_then_drop(f.svc.retry_polish(i.id), budget).await;
    }
    // Each intent is judged by its phase and its starts as they stand
    // together, read again when a start came while the phase was read.
    // `Failed` (not retried yet), or `Polishing{2}` before its start, is a
    // call still on its way; a start too many fails at once.
    let created = &created;
    until_settled("the dropped retries", || async move {
        for i in created {
            let started = starts(i.id, 2);
            let now = fx.svc.get(i.id).await.unwrap();
            if starts(i.id, 2) != started {
                return Err(format!("{} started while it was read", i.id));
            }
            let expected = match now.phase {
                Phase::Polishing { pass: 2 } => 1,
                Phase::Failed { .. } => 0,
                ref other => panic!("unexpected {other:?}"),
            };
            if started < expected {
                return Err(format!("{} is {:?} without a start", i.id, now.phase));
            }
            assert_eq!(started, expected, "{} is {:?}", i.id, now.phase);
            if expected == 0 {
                return Err(format!("{} is not retried yet", i.id));
            }
        }
        Ok(())
    })
    .await;
    // Every intent is retried and started once; a pass 2 started twice for
    // the last one has a moment to show.
    let pass2_starts = steady("the pass 2 starts", || {
        created.iter().map(|i| starts(i.id, 2)).sum()
    })
    .await;
    assert_eq!(pass2_starts, created.len(), "one start per dropped retry");
    // No pass 1 started again meanwhile.
    for i in created {
        assert_eq!(starts(i.id, 1), 1, "{} started pass 1 again", i.id);
    }
}

// ------------------------------------------------------------------ review

fn item(text: &str, status: ItemStatus) -> Item {
    Item {
        id: ItemId::new(),
        text: text.into(),
        status,
        edited: false,
        intent_ref: None,
        fixed: false,
    }
}

impl Fx {
    /// A text intent in the review phase with three pending items
    /// (precondition, criterion, story); returns their ids.
    async fn review_intent(&self, repo: &Repo) -> (Intent, [ItemId; 3]) {
        let i = self.text_intent(repo).await;
        let mut s = self.store.get_intent(i.id).await.unwrap().unwrap();
        s.phase = Phase::Review;
        s.state = IntentState::Draft;
        let items = [
            item("pre", ItemStatus::Pending),
            item("crit", ItemStatus::Pending),
            item("story", ItemStatus::Pending),
        ];
        s.content.preconditions = vec![items[0].clone()];
        s.content.criteria = vec![items[1].clone()];
        s.content.stories = vec![items[2].clone()];
        self.store.save_intent(&s).await.unwrap();
        (s, [items[0].id, items[1].id, items[2].id])
    }

    async fn add_dep(&self, id: IntentId, target: IntentId, status: ItemStatus) -> ItemId {
        let mut s = self.store.get_intent(id).await.unwrap().unwrap();
        let mut d = item("dep", status);
        d.intent_ref = Some(target);
        let did = d.id;
        s.content.depends_on.push(d);
        self.store.save_intent(&s).await.unwrap();
        did
    }
}

#[tokio::test]
async fn review_accept_edit_drop_and_counters() {
    let f = fx().await;
    let repo = f.repo("r1").await;
    let (i, [a, b, c]) = f.review_intent(&repo).await;
    let mut sub = f.bus.subscribe(None).unwrap();
    let r = f.svc.review(i.id, a, ReviewAction::Accept).await.unwrap();
    assert_eq!(r.content.preconditions[0].status, ItemStatus::Accepted);
    assert!(!r.content.preconditions[0].edited);
    assert_eq!(r.content.pending_count(), 2);
    assert_eq!(r.state, IntentState::Draft);
    let ev = tokio::time::timeout(Duration::from_secs(1), sub.live.recv())
        .await
        .unwrap()
        .unwrap();
    assert!(matches!(ev.kind, EventKind::IntentUpdated(x) if x.id == i.id));

    let r = f
        .svc
        .review(i.id, b, ReviewAction::Edit("  better ".into()))
        .await
        .unwrap();
    let crit = &r.content.criteria[0];
    assert_eq!(
        (crit.text.as_str(), crit.edited, crit.status),
        ("better", true, ItemStatus::Accepted)
    );
    let r = f.svc.review(i.id, c, ReviewAction::Drop).await.unwrap();
    assert_eq!(r.content.stories[0].status, ItemStatus::Dropped);
    assert_eq!(f.svc.get(i.id).await.unwrap(), r);
    // No new version.
    assert_eq!(f.versions_of(i.id).await, [VersionAuthor::Seed]);
}

#[tokio::test]
async fn counters_read_one_of_three_accepted() {
    let f = fx().await;
    let repo = f.repo("r1").await;
    let (i, [a, ..]) = f.review_intent(&repo).await;
    let r = f.svc.review(i.id, a, ReviewAction::Accept).await.unwrap();
    let all = r
        .content
        .preconditions
        .iter()
        .chain(&r.content.criteria)
        .chain(&r.content.stories)
        .chain(&r.content.depends_on);
    let (accepted, total) = all.fold((0, 0), |(a, t), x| {
        (a + (x.status == ItemStatus::Accepted) as u32, t + 1)
    });
    assert_eq!((accepted, total), (1, 3));
}

#[tokio::test]
async fn last_decision_completes_and_reopening_recomputes() {
    let f = fx().await;
    let repo = f.repo("r1").await;
    let (i, [a, b, c]) = f.review_intent(&repo).await;
    f.svc.review(i.id, a, ReviewAction::Accept).await.unwrap();
    f.svc.review(i.id, b, ReviewAction::Drop).await.unwrap();
    let r = f.svc.review(i.id, c, ReviewAction::Accept).await.unwrap();
    assert_eq!(r.state, IntentState::Complete);
    // Changing a decision keeps it complete.
    let r = f.svc.review(i.id, a, ReviewAction::Drop).await.unwrap();
    assert_eq!(r.state, IntentState::Complete);
    assert_eq!(r.content.preconditions[0].status, ItemStatus::Dropped);
}

#[tokio::test]
async fn dropping_every_item_completes() {
    let f = fx().await;
    let repo = f.repo("r1").await;
    let (i, ids) = f.review_intent(&repo).await;
    let mut last = None;
    for id in ids {
        last = Some(f.svc.review(i.id, id, ReviewAction::Drop).await.unwrap());
    }
    assert_eq!(last.unwrap().state, IntentState::Complete);
}

#[tokio::test]
async fn pending_open_question_keeps_it_draft_and_edit_validation() {
    let f = fx().await;
    let repo = f.repo("r1").await;
    let (i, [a, ..]) = f.review_intent(&repo).await;
    for bad in ["   ".to_string(), "x".repeat(2001)] {
        let err = f
            .svc
            .review(i.id, a, ReviewAction::Edit(bad))
            .await
            .unwrap_err();
        assert!(matches!(err, IntentError::Invalid(_)), "{err:?}");
    }
    let err = f
        .svc
        .review(i.id, ItemId::new(), ReviewAction::Accept)
        .await
        .unwrap_err();
    assert!(matches!(err, IntentError::Invalid(_)), "{err:?}");
    let ok = f
        .svc
        .review(i.id, a, ReviewAction::Edit("x".repeat(2000)))
        .await;
    assert!(ok.is_ok());
    let unchanged = f.svc.get(i.id).await.unwrap();
    assert_eq!(unchanged.content.criteria[0].status, ItemStatus::Pending);
}

#[tokio::test]
async fn review_in_wrong_phase_or_state_is_invalid_state() {
    let f = fx().await;
    let repo = f.repo("r1").await;
    let (i, [a, ..]) = f.review_intent(&repo).await;
    for phase in [
        Phase::Polishing { pass: 1 },
        Phase::Polishing { pass: 2 },
        Phase::Questions,
        Phase::Failed {
            pass: 1,
            message: "m".into(),
        },
    ] {
        let mut s = f.store.get_intent(i.id).await.unwrap().unwrap();
        s.phase = phase;
        f.store.save_intent(&s).await.unwrap();
        let err = f
            .svc
            .review(i.id, a, ReviewAction::Accept)
            .await
            .unwrap_err();
        assert!(matches!(err, IntentError::InvalidState { .. }), "{err:?}");
    }
    for state in [
        IntentState::Queued,
        IntentState::Sent,
        IntentState::Resolved,
    ] {
        let mut s = f.store.get_intent(i.id).await.unwrap().unwrap();
        s.phase = Phase::Review;
        s.state = state;
        f.store.save_intent(&s).await.unwrap();
        let err = f
            .svc
            .review(i.id, a, ReviewAction::Accept)
            .await
            .unwrap_err();
        assert!(
            matches!(err, IntentError::InvalidState { actual, .. } if actual == state),
            "{err:?}"
        );
    }
    let err = f
        .svc
        .review(IntentId::new(), a, ReviewAction::Accept)
        .await
        .unwrap_err();
    assert!(matches!(err, IntentError::NotFound), "{err:?}");
}

#[tokio::test]
async fn accepting_a_dependency_that_closes_a_cycle_fails() {
    let f = fx().await;
    let repo = f.repo("r1").await;
    let (a, _) = f.review_intent(&repo).await;
    let (b, _) = f.review_intent(&repo).await;
    // A depends on B (confirmed); now B proposes A.
    f.add_dep(a.id, b.id, ItemStatus::Accepted).await;
    let dep = f.add_dep(b.id, a.id, ItemStatus::Pending).await;
    let err = f
        .svc
        .review(b.id, dep, ReviewAction::Accept)
        .await
        .unwrap_err();
    assert!(matches!(err, IntentError::DependencyCycle), "{err:?}");
    let s = f.svc.get(b.id).await.unwrap();
    assert_eq!(s.content.depends_on[0].status, ItemStatus::Pending);
    // Dropping is still fine.
    f.svc.review(b.id, dep, ReviewAction::Drop).await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn concurrent_accepts_cannot_close_a_cycle() {
    let f = file_fx(false).await;
    let repo = f.repo("r1").await;
    for round in 0..40 {
        let (a, _) = f.review_intent(&repo).await;
        let (b, _) = f.review_intent(&repo).await;
        let a_on_b = f.add_dep(a.id, b.id, ItemStatus::Pending).await;
        let b_on_a = f.add_dep(b.id, a.id, ItemStatus::Pending).await;

        let (ra, rb) = tokio::join!(
            f.svc.review(a.id, a_on_b, ReviewAction::Accept),
            f.svc.review(b.id, b_on_a, ReviewAction::Accept)
        );
        let (ok, err) = match (ra, rb) {
            (Ok(ok), Err(err)) | (Err(err), Ok(ok)) => (ok, err),
            (ra, rb) => panic!(
                "round {round}: expected one success, got {:?} and {:?}",
                ra.map(|i| i.id),
                rb.map(|i| i.id)
            ),
        };
        assert!(
            matches!(err, IntentError::DependencyCycle),
            "round {round}: {err:?}"
        );
        assert_eq!(ok.content.depends_on[0].status, ItemStatus::Accepted);
        // The refused one stays pending in the store.
        let refused = if ok.id == a.id { b.id } else { a.id };
        let stored = f.svc.get(refused).await.unwrap();
        assert_eq!(stored.content.depends_on[0].status, ItemStatus::Pending);
    }
}

#[tokio::test]
async fn accepting_a_dependency_checks_existence_and_repository() {
    let f = fx().await;
    let r1 = f.repo("r1").await;
    let r2 = f.repo("r2").await;
    let (a, _) = f.review_intent(&r1).await;
    let other = f.review_intent(&r2).await.0;
    let stale = f.add_dep(a.id, other.id, ItemStatus::Pending).await;
    let err = f
        .svc
        .review(a.id, stale, ReviewAction::Accept)
        .await
        .unwrap_err();
    assert!(matches!(err, IntentError::DependencyCrossRepo), "{err:?}");
    assert_eq!(err.code(), "dependency_cross_repo");
    let missing = f.add_dep(a.id, IntentId::new(), ItemStatus::Pending).await;
    let err = f
        .svc
        .review(a.id, missing, ReviewAction::Accept)
        .await
        .unwrap_err();
    assert!(matches!(err, IntentError::Invalid(_)), "{err:?}");
    assert_eq!(
        f.svc.get(a.id).await.unwrap().content.depends_on[0].status,
        ItemStatus::Pending
    );

    // A valid one is accepted; editing keeps the reference.
    let (b, _) = f.review_intent(&r1).await;
    let ok = f.add_dep(a.id, b.id, ItemStatus::Pending).await;
    let r = f
        .svc
        .review(a.id, ok, ReviewAction::Edit("needs b first".into()))
        .await
        .unwrap();
    let d = r.content.depends_on.iter().find(|d| d.id == ok).unwrap();
    assert_eq!(d.intent_ref, Some(b.id));
    assert_eq!(d.text, "needs b first");
    assert_eq!(d.status, ItemStatus::Accepted);
}

#[tokio::test]
async fn changing_repo_of_a_complete_intent_recomputes_state() {
    let f = fx().await;
    let r1 = f.repo("r1").await;
    let r2 = f.repo("r2").await;
    let (i, [a, b, c]) = f.review_intent(&r1).await;
    f.svc.review(i.id, a, ReviewAction::Accept).await.unwrap();
    f.svc.review(i.id, b, ReviewAction::Accept).await.unwrap();
    f.add_dep(i.id, IntentId::new(), ItemStatus::Accepted).await;
    let r = f.svc.review(i.id, c, ReviewAction::Accept).await.unwrap();
    assert_eq!(r.state, IntentState::Complete);
    let moved = f
        .svc
        .update(
            i.id,
            Patch {
                repo_id: Some(r2.id),
                ..Patch::default()
            },
        )
        .await
        .unwrap();
    assert!(moved.content.depends_on.is_empty());
    assert_eq!(moved.state, IntentState::Complete);

    // A pending item reopens a complete intent when it is not removed.
    let (j, _) = f.review_intent(&r1).await;
    let mut s = f.store.get_intent(j.id).await.unwrap().unwrap();
    s.state = IntentState::Complete;
    f.store.save_intent(&s).await.unwrap();
    let u = f
        .svc
        .update(
            j.id,
            Patch {
                title: Some("t".into()),
                ..Patch::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(u.state, IntentState::Draft);
}

#[tokio::test]
async fn repo_change_keeps_a_free_slug_and_suffixes_a_taken_one() {
    let f = fx().await;
    let r1 = f.repo("r1").await;
    let r2 = f.repo("r2").await;
    let (i, _) = f.review_intent(&r1).await;
    let before = f.svc.get(i.id).await.unwrap().slug;
    let moved = f
        .svc
        .update(
            i.id,
            Patch {
                repo_id: Some(r2.id),
                ..Patch::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(moved.slug, before);

    // Another intent in r1 owns that slug; moving there needs a suffix.
    let (j, _) = f.review_intent(&r1).await;
    let mut s = f.store.get_intent(j.id).await.unwrap().unwrap();
    s.slug = before.clone();
    f.store.save_intent(&s).await.unwrap();
    let back = f
        .svc
        .update(
            i.id,
            Patch {
                repo_id: Some(r1.id),
                ..Patch::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(back.slug, format!("{before}-2"));
}

#[tokio::test]
async fn empty_patch_changes_nothing_and_publishes_nothing() {
    let f = fx().await;
    let repo = f.repo("r1").await;
    let (i, _) = f.review_intent(&repo).await;
    let mut sub = f.bus.subscribe(None).unwrap();
    let r = f.svc.update(i.id, Patch::default()).await.unwrap();
    assert_eq!(r.updated_at, i.updated_at);
    let none = tokio::time::timeout(Duration::from_millis(100), sub.live.recv()).await;
    assert!(none.is_err(), "unexpected event");
}

#[tokio::test]
async fn create_with_a_kind_survives_pass_one() {
    let f = real_fx().await;
    let repo = f.repo("r1").await;
    f.h.script(vec![pass1("Tidy the build", 1)]);
    let i = f
        .svc
        .create(CreateIntentRequest {
            kind: Some(IntentKind::Maintenance),
            repo_id: Some(repo.id),
            seed: SeedInput::Text("tidy the build".into()),
        })
        .await
        .unwrap();
    assert_eq!(i.content.kind, IntentKind::Maintenance);
    assert_eq!(i.seed.kind, Some(IntentKind::Maintenance));
    let q = f.wait_phase(i.id, Phase::Questions).await;
    assert_eq!(q.content.kind, IntentKind::Maintenance);
    assert_eq!(q.content.title, "Tidy the build");

    // A failed pass 1 and its retry keep the kind too.
    f.h.script(vec![Err(HarnessError::Timeout)]);
    let j = f
        .svc
        .create(CreateIntentRequest {
            kind: Some(IntentKind::Maintenance),
            repo_id: Some(repo.id),
            seed: SeedInput::Text("tidy more".into()),
        })
        .await
        .unwrap();
    let failed = f.wait(j.id, is_failed).await;
    assert_eq!(failed.content.kind, IntentKind::Maintenance);
    f.h.script(vec![pass1("Tidy more", 1)]);
    f.svc.retry_polish(j.id).await.unwrap();
    let q = f.wait_phase(j.id, Phase::Questions).await;
    assert_eq!(q.content.kind, IntentKind::Maintenance);
    assert_eq!(q.content.title, "Tidy more");
}

#[tokio::test]
async fn a_kind_patched_after_a_failed_pass_one_survives_the_retry() {
    let f = real_fx().await;
    let repo = f.repo("r1").await;
    f.h.script(vec![Err(HarnessError::Timeout)]);
    let i = f
        .svc
        .create(CreateIntentRequest {
            kind: Some(IntentKind::Bug),
            repo_id: Some(repo.id),
            seed: SeedInput::Text("the build breaks".into()),
        })
        .await
        .unwrap();
    f.wait(i.id, is_failed).await;
    let patched = f
        .svc
        .update(
            i.id,
            Patch {
                kind: Some(IntentKind::Refactor),
                ..Patch::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(patched.content.kind, IntentKind::Refactor);
    assert_eq!(patched.seed.kind, Some(IntentKind::Refactor));

    f.h.script(vec![pass1("Split the build", 1)]);
    f.svc.retry_polish(i.id).await.unwrap();
    let q = f.wait_phase(i.id, Phase::Questions).await;
    assert_eq!(q.content.kind, IntentKind::Refactor);
    let prompt = f.h.calls().last().unwrap().prompt.clone();
    assert!(prompt.contains("the user chose refactor"), "{prompt}");
}

#[tokio::test]
async fn create_without_a_kind_takes_the_polished_kind() {
    let f = real_fx().await;
    let repo = f.repo("r1").await;
    f.h.script(vec![pass1("Faster builds", 1)]);
    let i = f.text_intent(&repo).await;
    assert_eq!(i.content.kind, IntentKind::Task);
    assert_eq!(i.seed.kind, None);
    let q = f.wait_phase(i.id, Phase::Questions).await;
    assert_eq!(q.content.kind, IntentKind::Enhancement);
}

#[tokio::test]
async fn a_stored_task_intent_still_loads() {
    let f = fx().await;
    let repo = f.repo("r1").await;
    let i = f.text_intent(&repo).await;
    assert_eq!(i.content.kind, IntentKind::Task);
    f.store.save_intent(&i).await.unwrap();
    let got = f.store.get_intent(i.id).await.unwrap().unwrap();
    assert_eq!(got.content.kind, IntentKind::Task);
    assert_eq!(got.seed.kind, None);
    let seed_json = serde_json::to_string(&got.seed).unwrap();
    assert!(!seed_json.contains("kind"), "{seed_json}");
    assert_eq!(
        f.svc.get(i.id).await.unwrap().content.kind,
        IntentKind::Task
    );
}

// -------------------------------------------------------------- base branch

/// Why a start fails when the stored base branch is not a usable branch name.
const BASE_INVALID: &str = "the branch this intent starts from no longer exists";
const FEEDBACK_X_MISSING: &str =
    "the base branch feedback/x no longer exists, so the intent cannot start from it";

/// Runs git with a neutral identity and the C locale: its trimmed stdout,
/// or `None` when it fails.
fn git_stdout(cwd: &Path, args: &[&str]) -> Option<String> {
    let out = std::process::Command::new("git")
        .args([
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.com",
            "-c",
            "commit.gpgsign=false",
        ])
        .args(args)
        .current_dir(cwd)
        .env("LC_ALL", "C")
        .env("LANGUAGE", "C")
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .output()
        .unwrap();
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
}

fn git_out(cwd: &Path, args: &[&str]) -> String {
    git_stdout(cwd, args).unwrap_or_else(|| panic!("git {args:?} failed"))
}

impl Fx {
    /// A repository whose branch `feedback/x` adds `docs/issues/x/issue.md`
    /// on top of `main`, as Submit leaves it; `main` stays checked out.
    async fn feedback_repo(&self) -> (Repo, PathBuf) {
        let dir = self.tmp.path().join("r1");
        common::init_repo(&dir);
        common::git(&dir, &["switch", "-c", "feedback/x"]);
        std::fs::create_dir_all(dir.join("docs/issues/x")).unwrap();
        std::fs::write(dir.join("docs/issues/x/issue.md"), "# Fix the zoom\n").unwrap();
        common::git(&dir, &["add", "--", "docs/issues/x/issue.md"]);
        common::git(&dir, &["commit", "-m", "docs(issues): Fix the zoom"]);
        common::git(&dir, &["switch", "main"]);
        (
            self.agents
                .add_repo(&dir, AddSourceControl::Git)
                .await
                .unwrap(),
            dir,
        )
    }

    /// A text intent created with `base_branch` and `origin` as Submit
    /// creates it, polished by the fake harness and reviewed to `Complete`.
    async fn complete_intent(
        &self,
        repo: &Repo,
        base_branch: Option<&str>,
        origin: Option<IntentOrigin>,
    ) -> Intent {
        self.h.script(vec![pass1("Fix the zoom", 0), pass2(&[])]);
        let extras = CreateExtras {
            base_branch: base_branch.map(Into::into),
            origin: origin.clone(),
            ..CreateExtras::default()
        };
        let i = self
            .svc
            .create_with(
                CreateIntentRequest {
                    kind: None,
                    repo_id: Some(repo.id),
                    seed: SeedInput::Text("make it faster".into()),
                },
                extras,
            )
            .await
            .unwrap();
        assert_eq!(i.base_branch.as_deref(), base_branch);
        assert_eq!(i.origin, origin);
        let r = self.wait_phase(i.id, Phase::Review).await;
        let c = &r.content;
        let items: Vec<ItemId> = c
            .preconditions
            .iter()
            .chain(&c.criteria)
            .chain(&c.stories)
            .map(|x| x.id)
            .collect();
        for item in items {
            self.svc
                .review(i.id, item, ReviewAction::Accept)
                .await
                .unwrap();
        }
        let done = self.svc.get(i.id).await.unwrap();
        assert_eq!(done.state, IntentState::Complete);
        // Polish and review kept them.
        assert_eq!(done.base_branch.as_deref(), base_branch);
        assert_eq!(done.origin, origin);
        done
    }

    async fn first_message(&self, agent: &Agent) -> String {
        let messages = self.store.list_messages(agent.id, 0, 10).await.unwrap();
        assert_eq!(messages[0].role, Role::User);
        messages[0].text.clone()
    }

    /// No agent, no `intent/*` branch and no worktree exist.
    async fn assert_nothing_started(&self, dir: &Path) {
        assert!(self.store.list_agents(true).await.unwrap().is_empty());
        assert_eq!(git_out(dir, &["branch", "--list", "intent/*"]), "");
        let worktrees = git_out(dir, &["worktree", "list", "--porcelain"]);
        assert_eq!(worktrees.matches("worktree ").count(), 1, "{worktrees}");
        // No repository has a worktree folder with anything in it.
        for repo_dir in std::fs::read_dir(self.paths.worktrees_dir()).unwrap() {
            let repo_dir = repo_dir.unwrap().path();
            let left: Vec<_> = std::fs::read_dir(&repo_dir).unwrap().collect();
            assert!(left.is_empty(), "{left:?} in {}", repo_dir.display());
        }
    }
}

#[tokio::test]
async fn send_starts_the_agent_from_the_base_branch() {
    let f = real_fx().await;
    let (repo, dir) = f.feedback_repo().await;
    let feedback_tip = git_out(&dir, &["rev-parse", "refs/heads/feedback/x"]);
    let origin = FeedbackOrigin {
        folder: "docs/issues/x".into(),
        branch: "feedback/x".into(),
        commit: feedback_tip.clone(),
        idea: None,
    };
    let x = f
        .complete_intent(&repo, Some("feedback/x"), Some(origin.into()))
        .await;

    let sent = f.svc.send(x.id).await.unwrap();

    assert_eq!(sent.state, IntentState::Sent);
    assert_eq!(sent.last_start_error, None);
    let agent = f
        .store
        .get_agent(sent.agent_id.unwrap())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(agent.branch, Some(format!("intent/{}", x.slug)));
    assert_eq!(agent.branch.as_deref(), Some("intent/fix-the-zoom"));
    assert!(agent.worktree_path.join("docs/issues/x/issue.md").is_file());
    let ancestor = [
        "merge-base",
        "--is-ancestor",
        "refs/heads/feedback/x",
        agent.branch.as_deref().unwrap(),
    ];
    assert!(git_stdout(&dir, &ancestor).is_some());
    // The feedback branch and the user's checkout are left as they were.
    assert_eq!(
        git_out(&dir, &["rev-parse", "refs/heads/feedback/x"]),
        feedback_tip
    );
    assert_eq!(git_out(&dir, &["branch", "--show-current"]), "main");
    // The brief tells the agent where the evidence is.
    let first = f.first_message(&agent).await;
    assert!(
        first.contains("## Evidence\n\nThe feedback files are in `docs/issues/x/` on this branch."),
        "{first}"
    );
}

#[tokio::test]
async fn a_missing_base_branch_is_a_start_error() {
    let f = real_fx().await;
    let (repo, dir) = f.feedback_repo().await;
    let x = f.complete_intent(&repo, Some("feedback/x"), None).await;
    let tip = git_out(&dir, &["rev-parse", "refs/heads/feedback/x"]);
    common::git(&dir, &["branch", "-D", "feedback/x"]);

    let err = f.svc.send(x.id).await.unwrap_err();

    assert_eq!(err.code(), "invalid");
    assert_eq!(err.to_string(), FEEDBACK_X_MISSING);
    let now = f.svc.get(x.id).await.unwrap();
    assert_eq!(now.state, IntentState::Complete);
    assert_eq!(now.agent_id, None);
    assert_eq!(
        now.last_start_error.as_deref(),
        Some("could not start the agent: the base branch feedback/x no longer exists, so the intent cannot start from it")
    );
    assert!(!f.versions_of(x.id).await.contains(&VersionAuthor::Send));
    // No silent start from the default branch.
    f.assert_nothing_started(&dir).await;

    // With the branch back, the same intent starts from it.
    common::git(&dir, &["branch", "feedback/x", &tip]);
    let sent = f.svc.send(x.id).await.unwrap();
    assert_eq!(sent.state, IntentState::Sent);
    assert_eq!(sent.last_start_error, None);
    let agent = f
        .store
        .get_agent(sent.agent_id.unwrap())
        .await
        .unwrap()
        .unwrap();
    assert!(agent.worktree_path.join("docs/issues/x/issue.md").is_file());
}

#[tokio::test]
async fn an_intent_without_a_base_branch_starts_from_the_default_branch() {
    let f = real_fx().await;
    let (repo, dir) = f.feedback_repo().await;
    let x = f.complete_intent(&repo, None, None).await;

    let sent = f.svc.send(x.id).await.unwrap();

    assert_eq!(sent.state, IntentState::Sent);
    assert_eq!(sent.last_start_error, None);
    let agent = f
        .store
        .get_agent(sent.agent_id.unwrap())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(agent.branch.as_deref(), Some("intent/fix-the-zoom"));
    assert!(!agent.worktree_path.join("docs").exists());
    assert_eq!(
        git_out(&dir, &["rev-parse", agent.branch.as_deref().unwrap()]),
        git_out(&dir, &["rev-parse", "refs/heads/main"])
    );
    assert!(!f.first_message(&agent).await.contains("## Evidence"));
}

/// Writes each name straight to the store on purpose: it stands for a stored
/// base branch that went bad after the intent was made (the creation path
/// stores the branch Submit has just committed), so what is tested is the
/// check at start, which must hold whatever the row says.
#[tokio::test]
async fn an_unusable_base_branch_name_is_refused_and_nothing_starts() {
    let f = real_fx().await;
    let (repo, dir) = f.feedback_repo().await;
    let x = f.complete_intent(&repo, None, None).await;
    let refused = [
        // Refused before git sees the name.
        "",
        "-b",
        "--orphan=x",
        "feedback x",
        "feedback/x\n",
        "feedback\tx",
        "feedback/x\u{7f}",
        "\u{1b}[31mfeedback/x",
        "feedback/x..main",
        "../feedback/x",
        "feedback/x@{1}",
        "@{-1}",
        "@",
        "feedback/",
        "feedback/x.lock",
        // Refused by `git check-ref-format --branch`. Several of these name
        // a commit when git reads them as a revision.
        "feedback/x~1",
        "feedback/x^",
        "feedback/x:docs",
        "feedback/x?",
        "feedback/*",
        "feedback/[x",
        "feedback//x",
        "/feedback/x",
        "feedback/.x",
        "feedback/x.",
        "feedback\\x",
    ];
    let recorded = format!("could not start the agent: {BASE_INVALID}");
    for name in refused {
        let mut i = f.svc.get(x.id).await.unwrap();
        i.base_branch = Some(name.into());
        f.store.save_intent(&i).await.unwrap();

        let err = f.svc.send(x.id).await.unwrap_err();

        assert_eq!(
            (err.code(), err.to_string().as_str()),
            ("invalid", BASE_INVALID),
            "{name:?}"
        );
        let now = f.svc.get(x.id).await.unwrap();
        assert_eq!(now.state, IntentState::Complete, "{name:?}");
        assert_eq!(
            now.last_start_error.as_deref(),
            Some(recorded.as_str()),
            "{name:?}"
        );
    }
    f.assert_nothing_started(&dir).await;
}

#[tokio::test]
async fn a_base_branch_is_resolved_locally_and_nothing_is_fetched() {
    let f = real_fx().await;
    let (repo, dir) = f.feedback_repo().await;
    let x = f.complete_intent(&repo, Some("feedback/x"), None).await;
    let tip = git_out(&dir, &["rev-parse", "refs/heads/feedback/x"]);
    // `origin` (a bare repository made here) has the branch; locally only a
    // tag and a remote-tracking ref of that name are left.
    let bare = f.tmp.path().join("origin.git");
    let bare_arg = bare.to_str().unwrap();
    let dir_arg = dir.to_str().unwrap();
    common::git(f.tmp.path(), &["clone", "--bare", dir_arg, bare_arg]);
    common::git(&dir, &["remote", "add", "origin", bare_arg]);
    common::git(
        &dir,
        &["update-ref", "refs/remotes/origin/feedback/x", &tip],
    );
    common::git(&dir, &["tag", "feedback/x", &tip]);
    common::git(&dir, &["branch", "-D", "feedback/x"]);

    let err = f.svc.send(x.id).await.unwrap_err();
    assert_eq!(err.to_string(), FEEDBACK_X_MISSING);
    f.assert_nothing_started(&dir).await;

    // Without the remote-tracking ref nothing is fetched to replace it.
    common::git(
        &dir,
        &["update-ref", "-d", "refs/remotes/origin/feedback/x"],
    );
    let err = f.svc.send(x.id).await.unwrap_err();
    assert_eq!(err.to_string(), FEEDBACK_X_MISSING);
    assert_eq!(git_out(&dir, &["for-each-ref", "refs/remotes"]), "");
    assert!(!dir.join(".git/FETCH_HEAD").exists());
    assert_eq!(f.svc.get(x.id).await.unwrap().state, IntentState::Complete);
    f.assert_nothing_started(&dir).await;
}

// ------------------------------------------------------------ fixed items

/// What [`IntentService::create_with`] is given for an intent with fixed
/// items (an idea package's criteria, an implementation intent's
/// dependency).
fn fixed_extras(criteria: &[&str], dependency: Option<IntentId>) -> CreateExtras {
    CreateExtras {
        fixed_criteria: criteria.iter().map(|c| (*c).to_owned()).collect(),
        fixed_dependency: dependency,
        ..CreateExtras::default()
    }
}

fn text_request(repo: &Repo) -> CreateIntentRequest {
    CreateIntentRequest {
        kind: None,
        repo_id: Some(repo.id),
        seed: SeedInput::Text("make it faster".into()),
    }
}

#[tokio::test]
async fn fixed_items_are_accepted_from_the_start_and_kept_by_polish() {
    let f = real_fx().await;
    let repo = f.repo("r1").await;
    let seeder = f.seeder();
    let target = seeder.create(text_request(&repo)).await.unwrap();
    let mut t = f.store.get_intent(target.id).await.unwrap().unwrap();
    t.content.title = "Prepare the zoom idea".into();
    f.store.save_intent(&t).await.unwrap();
    let other = seeder.create(text_request(&repo)).await.unwrap();
    f.h.script(vec![
        pass1("Implement the zoom idea", 0),
        pass2(&[target.id, other.id]),
    ]);

    let i = f
        .svc
        .create_with(
            text_request(&repo),
            fixed_extras(&["Fixed one.", "Fixed two."], Some(target.id)),
        )
        .await
        .unwrap();

    let fixed = |text: &str, intent_ref: Option<IntentId>, item: &Item| {
        assert_eq!(item.text, text);
        assert_eq!(item.status, ItemStatus::Accepted);
        assert!(item.fixed && !item.edited);
        assert_eq!(item.intent_ref, intent_ref);
    };
    assert_eq!(i.content.criteria.len(), 2);
    fixed("Fixed one.", None, &i.content.criteria[0]);
    fixed("Fixed two.", None, &i.content.criteria[1]);
    assert_eq!(i.content.depends_on.len(), 1);
    fixed(
        "Prepare the zoom idea",
        Some(target.id),
        &i.content.depends_on[0],
    );
    // The first version holds them too.
    let versions = f.svc.versions(i.id).await.unwrap();
    assert_eq!(versions[0].content.criteria, i.content.criteria);

    let r = f.wait_phase(i.id, Phase::Review).await;
    assert_eq!(r.content.criteria[..2], i.content.criteria[..]);
    assert_eq!(r.content.criteria.len(), 3);
    assert_eq!(r.content.criteria[2].status, ItemStatus::Pending);
    // The model proposed the target again: it is there once, fixed.
    assert_eq!(r.content.depends_on.len(), 2, "{:?}", r.content.depends_on);
    assert_eq!(r.content.depends_on[0], i.content.depends_on[0]);
    assert_eq!(r.content.depends_on[1].intent_ref, Some(other.id));
    assert_eq!(r.content.depends_on[1].status, ItemStatus::Pending);
}

#[tokio::test]
async fn a_fixed_item_cannot_be_edited_or_dropped() {
    let f = real_fx().await;
    let repo = f.repo("r1").await;
    let target = f.seeder().create(text_request(&repo)).await.unwrap();
    f.h.script(vec![pass1("Implement it", 0), pass2(&[])]);
    let i = f
        .svc
        .create_with(
            text_request(&repo),
            fixed_extras(&["Fixed one."], Some(target.id)),
        )
        .await
        .unwrap();
    let r = f.wait_phase(i.id, Phase::Review).await;
    let fixed_items = [r.content.criteria[0].id, r.content.depends_on[0].id];

    for item in fixed_items {
        for action in [ReviewAction::Drop, ReviewAction::Edit("Other text.".into())] {
            let err = f.svc.review(i.id, item, action.clone()).await.unwrap_err();
            assert_eq!(
                (err.code(), err.to_string().as_str()),
                (
                    "invalid",
                    "this item is fixed: it cannot be edited or dropped"
                ),
                "{action:?}"
            );
            assert_eq!(f.svc.get(i.id).await.unwrap(), r, "{action:?}");
        }
        // Accepting it again changes nothing.
        let again = f
            .svc
            .review(i.id, item, ReviewAction::Accept)
            .await
            .unwrap();
        assert_eq!(again.content, r.content);
    }

    // The rest is reviewed as usual and completes the intent.
    let c = &r.content;
    let rest: Vec<ItemId> = c
        .preconditions
        .iter()
        .chain(&c.criteria[1..])
        .chain(&c.stories)
        .map(|x| x.id)
        .collect();
    for item in rest {
        f.svc
            .review(i.id, item, ReviewAction::Accept)
            .await
            .unwrap();
    }
    let done = f.svc.get(i.id).await.unwrap();
    assert_eq!(done.state, IntentState::Complete);
    assert_eq!(done.content.criteria[0], r.content.criteria[0]);
    assert_eq!(done.content.depends_on, r.content.depends_on);

    // A PATCH of the other fields leaves them.
    let patched = f
        .svc
        .update(
            i.id,
            Patch {
                title: Some("Renamed".into()),
                ..Patch::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(patched.content.criteria, done.content.criteria);
    assert_eq!(patched.content.depends_on, done.content.depends_on);
}

#[tokio::test]
async fn a_fixed_dependency_must_be_an_intent_of_the_same_repository() {
    let f = fx().await;
    let repo = f.repo("r1").await;
    let elsewhere = f.repo("r2").await;
    let there = f.seeder().create(text_request(&elsewhere)).await.unwrap();

    let err = f
        .svc
        .create_with(
            text_request(&repo),
            fixed_extras(&[], Some(IntentId::new())),
        )
        .await
        .unwrap_err();
    assert_eq!(
        (err.code(), err.to_string().as_str()),
        ("invalid", "the intent this one depends on does not exist")
    );
    let err = f
        .svc
        .create_with(text_request(&repo), fixed_extras(&[], Some(there.id)))
        .await
        .unwrap_err();
    assert_eq!(err.code(), "dependency_cross_repo");
    let mine = f
        .svc
        .list(IntentFilter {
            state: None,
            repo_id: Some(repo.id),
        })
        .await
        .unwrap();
    assert!(mine.is_empty(), "nothing was created");
    assert!(f.runner.0.lock().unwrap().is_empty(), "no polish started");
}

#[tokio::test]
async fn a_fixed_dependency_keeps_the_intent_in_its_repository() {
    let f = fx().await;
    let repo = f.repo("r1").await;
    let other = f.repo("r2").await;
    let target = f.seeder().create(text_request(&repo)).await.unwrap();
    let i = f
        .svc
        .create_with(text_request(&repo), fixed_extras(&[], Some(target.id)))
        .await
        .unwrap();
    f.finish_polish(i.id, IntentState::Draft).await;
    let before = f.svc.get(i.id).await.unwrap();
    assert!(before.origin.is_none(), "refused without an origin too");
    let move_it = || Patch {
        repo_id: Some(other.id),
        ..Patch::default()
    };

    let err = f.svc.update(i.id, move_it()).await.unwrap_err();

    assert_eq!(
        (err.status_and_code(), err.to_string().as_str()),
        (
            (axum::http::StatusCode::CONFLICT, "fixed_dependency"),
            "This intent depends on another intent in its repository, so the repository cannot be changed."
        )
    );
    assert_eq!(f.svc.get(i.id).await.unwrap(), before, "nothing changed");

    // With an origin as well, the fixed dependency is the reason given.
    let mut with_origin = before.clone();
    with_origin.origin = Some(
        FeedbackOrigin {
            folder: "docs/issues/x".into(),
            branch: "feedback/x".into(),
            commit: "0".repeat(40),
            idea: None,
        }
        .into(),
    );
    f.store.save_intent(&with_origin).await.unwrap();
    let err = f.svc.update(i.id, move_it()).await.unwrap_err();
    assert_eq!(err.code(), "fixed_dependency");

    // Its own repository is no change, and the other fields still change.
    let renamed = f
        .svc
        .update(
            i.id,
            Patch {
                repo_id: Some(repo.id),
                title: Some("Renamed".into()),
                ..Patch::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(renamed.content.title, "Renamed");
    assert_eq!(renamed.content.depends_on, before.content.depends_on);
}

#[tokio::test]
async fn a_base_branch_that_cannot_be_checked_out_is_a_fixed_sentence() {
    // A-M7: git's words (here a path) never reach the start error. Both
    // worktree directories the start tries are in the way.
    let f = real_fx().await;
    let (repo, _dir) = f.feedback_repo().await;
    let x = f.complete_intent(&repo, Some("feedback/x"), None).await;
    let hex = x.id.0.simple().to_string();
    for name in [
        "intent-fix-the-zoom".to_owned(),
        format!("intent-fix-the-zoom-{}", &hex[..6]),
    ] {
        let taken = f.paths.repo_worktrees_dir(&repo).join(name);
        std::fs::create_dir_all(&taken).unwrap();
        std::fs::write(taken.join("LEAK.txt"), "in the way").unwrap();
    }

    let err = f.svc.send(x.id).await.unwrap_err();

    assert_eq!(err.code(), "base_branch_failed");
    assert_eq!(
        err.to_string(),
        "The intent's base branch could not be checked out."
    );
    let now = f.svc.get(x.id).await.unwrap();
    assert_eq!(now.state, IntentState::Complete);
    assert_eq!(
        now.last_start_error.as_deref(),
        Some("could not start the agent: The intent's base branch could not be checked out.")
    );
    assert!(f.store.list_agents(true).await.unwrap().is_empty());
}

#[tokio::test]
async fn an_agent_branch_tracks_nothing_whatever_the_repository_says() {
    // D-M4: with `branch.autoSetupMerge=always` the agent's bare `git push`
    // would otherwise go to the local base branch.
    let f = real_fx().await;
    let (repo, dir) = f.feedback_repo().await;
    common::git(&dir, &["config", "branch.autoSetupMerge", "always"]);
    let x = f.complete_intent(&repo, Some("feedback/x"), None).await;

    let sent = f.svc.send(x.id).await.unwrap();

    let agent = f
        .store
        .get_agent(sent.agent_id.unwrap())
        .await
        .unwrap()
        .unwrap();
    for key in ["remote", "merge"] {
        let name = format!("branch.{}.{key}", agent.branch.as_deref().unwrap());
        assert_eq!(
            git_stdout(&dir, &["config", "--get", &name]),
            None,
            "{name}"
        );
    }
}

// --------------------------------------------------------- plain repository

const NEEDS_SOURCE_CONTROL: &str = "This intent needs a repository with source control.";

impl Fx {
    /// A folder with a file in it, added with no source control.
    async fn plain_repo(&self, name: &str) -> Repo {
        let dir = self.tmp.path().join(name);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("notes.md"), "# Notes\n").unwrap();
        self.agents
            .add_repo(&dir, AddSourceControl::None)
            .await
            .unwrap()
    }

    /// Waits until no turn of agent `id` is in flight.
    async fn wait_turn_over(&self, id: AgentId) {
        tokio::time::timeout(Duration::from_secs(5), async {
            while self.agents.turn_in_flight(id) {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("the turn did not end");
    }
}

#[tokio::test]
async fn an_intent_on_a_plain_repository_starts_in_place() {
    let f = real_fx().await;
    let repo = f.plain_repo("folder").await;

    // An intent that names a branch to start from, or files on one, needs
    // source control: refused before anything is made.
    let origin = FeedbackOrigin {
        folder: "docs/issues/x".into(),
        branch: "feedback/x".into(),
        commit: "0".repeat(40),
        idea: None,
    };
    for (base_branch, origin) in [(Some("feedback/x"), None), (None, Some(origin.into()))] {
        let x = f.complete_intent(&repo, base_branch, origin).await;

        let err = f.svc.send(x.id).await.unwrap_err();

        assert!(matches!(err, IntentError::NeedsSourceControl), "{err:?}");
        let (status, code) = err.status_and_code();
        assert_eq!((status.as_u16(), code), (409, "needs_source_control"));
        assert_eq!(err.to_string(), NEEDS_SOURCE_CONTROL);
        let now = f.svc.get(x.id).await.unwrap();
        assert_eq!(now.state, IntentState::Complete);
        assert_eq!(
            now.last_start_error,
            Some(format!("could not start the agent: {NEEDS_SOURCE_CONTROL}"))
        );
        assert!(f.store.list_agents(true).await.unwrap().is_empty());
    }

    let x = f.complete_intent(&repo, None, None).await;

    let sent = f.svc.send(x.id).await.unwrap();

    assert_eq!(sent.state, IntentState::Sent);
    assert_eq!(sent.last_start_error, None);
    let agent = f
        .store
        .get_agent(sent.agent_id.unwrap())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(agent.branch, None);
    assert_eq!(agent.worktree_path, repo.path);
    assert_eq!(agent.intent_id, Some(x.id));
    assert_eq!(
        f.store
            .agent_system_prompt_append(agent.id)
            .await
            .unwrap()
            .as_deref(),
        Some(PLAIN_SYSTEM_APPEND)
    );
    assert_eq!(
        f.first_message(&agent).await,
        compose(&x, &[], Place::Folder).first_message
    );
    assert!(!repo.path.join(".git").exists());
}

/// The origin of an intent made from a GitHub issue.
fn record_origin() -> IntentOrigin {
    IntentOrigin::Record(RecordRef {
        plugin_id: "github".into(),
        resource: "issue".into(),
        id: "github.com/octo/alpha#7".into(),
    })
}

#[tokio::test]
async fn an_idea_packages_update_is_stored() {
    let f = fx().await;
    let repo = f.repo("r1").await;
    let package = IdeaPackage {
        explainer: true,
        diagrams: false,
        demo_video: false,
        pr_url: None,
        not_done: None,
        implementation_intent_id: None,
        pr_commit: None,
        pr_pushed: false,
    };
    let origin = FeedbackOrigin {
        folder: "docs/issues/x".into(),
        branch: "idea/x".into(),
        commit: "0".repeat(40),
        idea: Some(package.clone()),
    };
    let extras = CreateExtras {
        base_branch: Some("idea/x".into()),
        origin: Some(origin.into()),
        ..CreateExtras::default()
    };
    let i = f
        .svc
        .create_with(text_request(&repo), extras)
        .await
        .unwrap();
    f.finish_polish(i.id, IntentState::Draft).await;
    const PR: &str = "https://github.com/octo/alpha/pull/9";

    let answer = f
        .svc
        .update_idea(i.id, |p| p.pr_url = Some(PR.into()))
        .await
        .unwrap();

    // The store keeps an origin it cannot read; one it is given is stored.
    let stored = f.store.get_intent(i.id).await.unwrap().unwrap();
    assert_eq!(stored, answer);
    assert_eq!(
        stored.feedback_origin().unwrap().idea,
        Some(IdeaPackage {
            pr_url: Some(PR.into()),
            ..package
        })
    );
}

#[tokio::test]
async fn an_intent_from_a_record_is_not_a_feedback_intent() {
    let feedback: IntentOrigin = FeedbackOrigin {
        folder: "docs/issues/x".into(),
        branch: "feedback/x".into(),
        commit: "0".repeat(40),
        idea: None,
    }
    .into();

    // A draft from a record moves to another repository; one Feedback made
    // stays with its files.
    let f = fx().await;
    let repo = f.repo("r1").await;
    let other = f.repo("r2").await;
    let mut drafts = Vec::new();
    for origin in [record_origin(), feedback.clone()] {
        let extras = CreateExtras {
            origin: Some(origin.clone()),
            ..CreateExtras::default()
        };
        let i = f
            .svc
            .create_with(text_request(&repo), extras)
            .await
            .unwrap();
        assert_eq!(i.origin, Some(origin));
        f.finish_polish(i.id, IntentState::Draft).await;
        drafts.push(i.id);
    }
    let move_it = || Patch {
        repo_id: Some(other.id),
        ..Patch::default()
    };

    let moved = f.svc.update(drafts[0], move_it()).await.unwrap();

    assert_eq!(moved.repo_id, other.id);
    assert_eq!(moved.origin, Some(record_origin()));
    let err = f.svc.update(drafts[1], move_it()).await.unwrap_err();
    assert_eq!(err.code(), "evidence_in_repo");
    assert_eq!(f.svc.get(drafts[1]).await.unwrap().repo_id, repo.id);

    // On a plain repository one Feedback made needs source control, and one
    // from a record starts in place.
    let f = real_fx().await;
    let repo = f.plain_repo("folder").await;
    let y = f.complete_intent(&repo, None, Some(feedback)).await;
    let err = f.svc.send(y.id).await.unwrap_err();
    assert!(matches!(err, IntentError::NeedsSourceControl), "{err:?}");
    let x = f.complete_intent(&repo, None, Some(record_origin())).await;

    let sent = f.svc.send(x.id).await.unwrap();

    assert_eq!(sent.state, IntentState::Sent);
    assert_eq!(sent.last_start_error, None);
    assert_eq!(sent.origin, Some(record_origin()));
    let agent = f
        .store
        .get_agent(sent.agent_id.unwrap())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(agent.branch, None);
    assert_eq!(agent.worktree_path, repo.path);
    assert_eq!(
        f.first_message(&agent).await,
        compose(&x, &[], Place::Folder).first_message
    );
}

#[tokio::test]
async fn send_on_a_held_folder_queues() {
    let f = real_fx().await;
    let repo = f.plain_repo("folder").await;
    let a = f.complete_intent(&repo, None, None).await;
    let b = f.complete_intent(&repo, None, None).await;
    let a = f.svc.send(a.id).await.unwrap();
    assert_eq!(a.state, IntentState::Sent);
    // The fake harness has no turn for the agent, so the turn ends at once.
    f.wait_turn_over(a.agent_id.unwrap()).await;
    assert!(!f.agents.folder_busy(repo.id));

    let b = f.svc.send(b.id).await.unwrap();

    assert_eq!(b.state, IntentState::Queued);
    assert_eq!(b.last_start_error, None);
    assert_eq!(b.agent_id, None);
    assert_eq!(f.store.get_intent(b.id).await.unwrap().unwrap(), b);
    assert_eq!(f.store.list_agents(true).await.unwrap().len(), 1);
}

// ------------------------------------------------- the agent's environment

/// An intent's start and a polish pass over the real secrets service of a
/// scratch home, whose `[agent_env]` gives one variable from a command that
/// prints a file of the test's own: empty, so the variable does not
/// resolve, until a test writes a value there and a check reads it.
#[cfg(unix)]
mod agent_env {
    use std::collections::VecDeque;
    use std::os::unix::fs::PermissionsExt;

    use futures::stream::{self, StreamExt};
    use smithagents_core::agent::AgentState;
    use smithagents_core::intent::{Content, IntentVersion, Seed};
    use smithagents_plugin_host::{CommandFinder, Secret};
    use smithagents_server::queue::{Scheduler, SchedulerHandle};
    use smithagents_server::secrets::{AgentEnv, AgentEnvSource, CheckScope, SecretsService};
    use smithagents_server::service::ServiceError;

    use super::*;

    /// A made-up value.
    const VALUE: &str = "ghx-12345-5ecret";
    /// Why a start, a pass or a message is refused while `GH_TOKEN`'s
    /// command prints nothing.
    const UNRESOLVED: &str = "the agent's environment could not be put together: GH_TOKEN \
                              (its command printed nothing). See Settings, Secrets.";
    /// What the log gives for it.
    const CLASS: &str = "the agent's environment could not be put together";
    /// Upper bound for anything the tests wait on; only guards against a hang.
    const PATIENCE: Duration = Duration::from_secs(10);

    /// Turns that wait while [`EnvHarness::hold`] is on, then play the next
    /// scripted turn, or end at once; structured runs answer from the fake's
    /// script. Every turn's request is recorded.
    struct EnvHarness {
        fake: FakeHarness,
        held: AtomicBool,
        gate: Arc<Semaphore>,
        turns: Mutex<VecDeque<Vec<HarnessEvent>>>,
        requests: Mutex<Vec<TurnRequest>>,
    }

    impl EnvHarness {
        fn new() -> Self {
            EnvHarness {
                fake: FakeHarness::scripted(vec![]),
                held: AtomicBool::new(false),
                gate: Arc::new(Semaphore::new(0)),
                turns: Mutex::new(VecDeque::new()),
                requests: Mutex::new(Vec::new()),
            }
        }

        /// Turns started from now on wait for [`EnvHarness::release`].
        fn hold(&self) {
            self.held.store(true, Ordering::SeqCst);
        }

        /// Lets the turn that waits go on, and holds no turn after it.
        fn release(&self) {
            self.held.store(false, Ordering::SeqCst);
            self.gate.add_permits(1);
        }

        /// The next turn plays `events`.
        fn script_turn(&self, events: Vec<HarnessEvent>) {
            self.turns.lock().unwrap().push_back(events);
        }

        /// The request of the first turn run in `cwd`, once one is (a turn
        /// runs on its own task, after its message is kept).
        async fn turn_in(&self, cwd: &Path) -> TurnRequest {
            let deadline = tokio::time::Instant::now() + PATIENCE;
            loop {
                let first = self
                    .requests
                    .lock()
                    .unwrap()
                    .iter()
                    .find(|r| r.cwd == cwd)
                    .cloned();
                if let Some(request) = first {
                    return request;
                }
                assert!(
                    tokio::time::Instant::now() < deadline,
                    "no turn ran in {}",
                    cwd.display()
                );
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        }
    }

    fn completed() -> HarnessEvent {
        HarnessEvent::TurnCompleted {
            session_id: "s1".into(),
            is_error: false,
            result_text: Some("done".into()),
        }
    }

    #[async_trait]
    impl Harness for EnvHarness {
        async fn run_turn(
            &self,
            req: TurnRequest,
        ) -> Result<BoxStream<'static, HarnessEvent>, HarnessError> {
            self.requests.lock().unwrap().push(req);
            let gate = self
                .held
                .load(Ordering::SeqCst)
                .then(|| Arc::clone(&self.gate));
            let events = self
                .turns
                .lock()
                .unwrap()
                .pop_front()
                .unwrap_or_else(|| vec![completed()]);
            Ok(stream::once(async move {
                if let Some(gate) = gate {
                    gate.acquire().await.unwrap().forget();
                }
                stream::iter(events)
            })
            .flatten()
            .boxed())
        }

        async fn run_structured(
            &self,
            req: StructuredRequest,
        ) -> Result<StructuredResult, HarnessError> {
            self.fake.run_structured(req).await
        }
    }

    /// The secrets service as the agent service's source, counting how often
    /// it is asked for the agent's environment.
    struct Counted {
        secrets: SecretsService,
        asked: AtomicUsize,
    }

    #[async_trait]
    impl AgentEnvSource for Counted {
        async fn container_git(
            &self,
        ) -> Result<Option<smithagents_server::secrets::GitCredential>, String> {
            self.secrets.container_git().await
        }

        async fn container_git_host(&self) -> Option<String> {
            self.secrets.container_git_host().await
        }

        async fn agent_env(&self) -> Result<AgentEnv, String> {
            self.asked.fetch_add(1, Ordering::SeqCst);
            self.secrets.agent_env().await
        }
    }

    struct EnvFx {
        tmp: TempDir,
        store: Store,
        bus: EventBus,
        paths: Paths,
        agents: AgentService,
        intents: IntentService,
        secrets: SecretsService,
        source: Arc<Counted>,
        h: Arc<EnvHarness>,
        sched: SchedulerHandle,
        /// What the variable's command prints.
        value: PathBuf,
    }

    /// The agent service, the intent service (polishing on its own) and a
    /// running scheduler, as the daemon connects them, over a scratch home
    /// whose `secrets.toml` gives `name` what `cat` prints of the value
    /// file, which is empty.
    async fn env_fx(name: &str) -> EnvFx {
        env_fx_with(name, false).await
    }

    /// [`env_fx`], with the store in the file `smithagents.db` of the
    /// scratch folder, as the daemon keeps it, when `file_db`.
    async fn env_fx_with(name: &str, file_db: bool) -> EnvFx {
        let tmp = TempDir::new().unwrap();
        let store = if file_db {
            Store::open(&tmp.path().join("smithagents.db"))
                .await
                .unwrap()
        } else {
            Store::open_in_memory().await.unwrap()
        };
        let bus = EventBus::new(4096);
        let paths = Paths {
            home: tmp.path().join("home"),
        };
        paths.ensure_dirs().unwrap();
        let value = tmp.path().join("value");
        std::fs::write(&value, "").unwrap();
        let file = paths.secrets_path();
        std::fs::write(
            &file,
            format!(
                "[agent_env]\n{name} = {{ command = [\"sh\", \"-c\", \"cat '{}'\"] }}\n",
                value.display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600)).unwrap();
        let secrets = SecretsService::new(
            &paths,
            &[],
            CommandFinder::new(Vec::new()),
            bus.clone(),
            None,
        );
        let source = Arc::new(Counted {
            secrets: secrets.clone(),
            asked: AtomicUsize::new(0),
        });
        let h = Arc::new(EnvHarness::new());
        let deltas = DeltaHub::new();
        let tasks = TaskScope::new();
        let (kicker, sched_rx) = Scheduler::channel();
        let agents = AgentService::new(AgentServiceConfig {
            store: store.clone(),
            bus: bus.clone(),
            deltas,
            harness: h.clone(),
            paths: paths.clone(),
            quiet_after: Duration::from_secs(3600),
            tasks: tasks.clone(),
            repo_coord: RepoCoordinator::new(store.clone(), paths.clone()),
            limits: None,
            programs: None,
            agent_env: Some(source.clone()),
        });
        let intents = IntentService::new(IntentServiceConfig {
            store: store.clone(),
            bus: bus.clone(),
            harness: h.clone(),
            agents: agents.clone(),
            paths: paths.clone(),
            kicker: Some(kicker),
            tasks,
        });
        let sched = Scheduler::spawn(
            sched_rx,
            intents.clone(),
            agents.clone(),
            store.clone(),
            bus.clone(),
        );
        EnvFx {
            tmp,
            store,
            bus,
            paths,
            agents,
            intents,
            secrets,
            source,
            h,
            sched,
            value,
        }
    }

    /// Whether `text` holds `GH_TOKEN`'s value or its name, in any letter
    /// case, with `-` or `_`.
    fn names_gh_token(text: &str) -> bool {
        let lower = text.to_lowercase();
        ["gh_token", "gh-token", "5ecret"]
            .iter()
            .any(|held| lower.contains(held))
    }

    /// The message of a failed pass, if the intent is in one.
    fn failed_with(intent: &Intent) -> Option<&str> {
        match &intent.phase {
            Phase::Failed { message, .. } => Some(message),
            _ => None,
        }
    }

    fn text_seed(repo: &Repo) -> CreateIntentRequest {
        CreateIntentRequest {
            kind: None,
            repo_id: Some(repo.id),
            seed: SeedInput::Text("make it faster".into()),
        }
    }

    impl EnvFx {
        /// The variable's command prints `text` from its next run on.
        fn write_value(&self, text: &str) {
            std::fs::write(&self.value, text).unwrap();
        }

        /// A check of the agent's environment: it drops what the command
        /// answered and runs it again.
        async fn check(&self) {
            self.secrets.check(CheckScope::AgentEnv).await.unwrap();
        }

        /// How often the agent's environment was asked for.
        fn asked(&self) -> usize {
            self.source.asked.load(Ordering::SeqCst)
        }

        async fn git_repo(&self, name: &str) -> (Repo, PathBuf) {
            let dir = self.tmp.path().join(name);
            common::init_repo(&dir);
            let repo = self
                .agents
                .add_repo(&dir, AddSourceControl::Git)
                .await
                .unwrap();
            (repo, dir)
        }

        async fn plain_repo(&self, name: &str) -> Repo {
            let dir = self.tmp.path().join(name);
            std::fs::create_dir_all(&dir).unwrap();
            self.agents
                .add_repo(&dir, AddSourceControl::None)
                .await
                .unwrap()
        }

        /// A `Complete` intent stored as it is (no pass runs), with one
        /// accepted criterion and an accepted dependency on each of `deps`.
        async fn complete(&self, repo: &Repo, slug: &str, deps: &[IntentId]) -> Intent {
            let accepted = |text: &str, target: Option<IntentId>| Item {
                id: ItemId::new(),
                text: text.into(),
                status: ItemStatus::Accepted,
                edited: false,
                intent_ref: target,
                fixed: false,
            };
            let content = Content {
                title: format!("Title of {slug}"),
                kind: IntentKind::Task,
                current_behavior: String::new(),
                questions: vec![],
                preconditions: vec![],
                criteria: vec![accepted("it is fast", None)],
                stories: vec![],
                depends_on: deps
                    .iter()
                    .map(|d| accepted("must land first", Some(*d)))
                    .collect(),
            };
            let now = chrono::Utc::now();
            let intent = Intent {
                id: IntentId::new(),
                repo_id: repo.id,
                slug: slug.into(),
                state: IntentState::Complete,
                phase: Phase::Review,
                seed: Seed {
                    kind: None,
                    source: SeedSource::Text,
                    text: "seed".into(),
                },
                content: content.clone(),
                agent_id: None,
                created_at: now,
                updated_at: now,
                queued_at: None,
                sent_at: None,
                resolved_at: None,
                last_start_error: None,
                base_branch: None,
                origin: None,
                program: None,
            };
            let first = IntentVersion {
                intent_id: intent.id,
                version: 1,
                author: VersionAuthor::Seed,
                content,
                at: now,
            };
            self.store.insert_intent(&intent, &first).await.unwrap();
            intent
        }

        async fn get(&self, id: IntentId) -> Intent {
            self.store.get_intent(id).await.unwrap().unwrap()
        }

        /// Marks `id` `Resolved` in the store, by no call that would wake
        /// the scheduler.
        async fn mark_resolved(&self, id: IntentId) {
            let mut intent = self.get(id).await;
            intent.state = IntentState::Resolved;
            intent.resolved_at = Some(chrono::Utc::now());
            self.store.save_intent(&intent).await.unwrap();
        }

        async fn wait_intent(&self, id: IntentId, pred: impl Fn(&Intent) -> bool) -> Intent {
            let deadline = tokio::time::Instant::now() + PATIENCE;
            loop {
                let intent = self.get(id).await;
                if pred(&intent) {
                    return intent;
                }
                assert!(
                    tokio::time::Instant::now() < deadline,
                    "timed out; the intent is {:?} in {:?}, last_start_error {:?}",
                    intent.state,
                    intent.phase,
                    intent.last_start_error
                );
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        }

        async fn wait_agent(&self, id: AgentId, pred: impl Fn(&Agent) -> bool) -> Agent {
            let deadline = tokio::time::Instant::now() + PATIENCE;
            loop {
                let agent = self.store.get_agent(id).await.unwrap().unwrap();
                if pred(&agent) {
                    return agent;
                }
                assert!(
                    tokio::time::Instant::now() < deadline,
                    "timed out; the agent is {:?}",
                    agent.state
                );
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        }

        /// Nothing of a start is left for `intent`: no agent of it, no
        /// branch `intent/*` and no worktree beside the checkout in the
        /// repository at `dir`, and no worktree folder under the home.
        async fn assert_nothing_made(&self, intent: IntentId, dir: &Path) {
            let agents = self.store.list_agents(true).await.unwrap();
            assert!(
                agents.iter().all(|a| a.intent_id != Some(intent)),
                "{agents:?}"
            );
            assert_eq!(git_out(dir, &["branch", "--list", "intent/*"]), "");
            let worktrees = git_out(dir, &["worktree", "list", "--porcelain"]);
            assert_eq!(worktrees.matches("worktree ").count(), 1, "{worktrees}");
            if let Ok(repos) = std::fs::read_dir(self.paths.worktrees_dir()) {
                for repo_dir in repos {
                    let repo_dir = repo_dir.unwrap().path();
                    let left: Vec<_> = std::fs::read_dir(&repo_dir).unwrap().collect();
                    assert!(left.is_empty(), "{left:?} in {}", repo_dir.display());
                }
            }
        }
    }

    // Review Focus 3: a start whose variable does not resolve, on its first
    // try and its tenth, leaves no agent, worktree or branch, and the intent
    // starts after a check finds the variable resolving, with no other step.
    #[tokio::test]
    async fn an_intent_whose_environment_does_not_resolve_leaves_nothing_and_starts_after_a_check()
    {
        let logs = logs();
        let fx = env_fx("GH_TOKEN").await;
        let (repo, dir) = fx.git_repo("r1").await;
        let x = fx.complete(&repo, "fix-login", &[]).await;
        let start_error = format!("could not start the agent: {UNRESOLVED}");

        let asked = fx.asked();
        let err = fx.intents.send(x.id).await.unwrap_err();

        let (status, code) = err.status_and_code();
        assert_eq!((status.as_u16(), code), (409, "agent_env_unresolved"));
        assert_eq!(err.to_string(), UNRESOLVED);
        assert_eq!(fx.asked(), asked + 1, "asked once, by the start");
        let intent = fx.get(x.id).await;
        assert_eq!(intent.state, IntentState::Complete);
        assert_eq!(
            intent.last_start_error.as_deref(),
            Some(start_error.as_str())
        );
        let authors: Vec<_> = fx
            .intents
            .versions(x.id)
            .await
            .unwrap()
            .into_iter()
            .map(|v| v.author)
            .collect();
        assert_eq!(authors, [VersionAuthor::Seed]);
        fx.assert_nothing_made(x.id, &dir).await;

        // Queued behind a running turn (one at a time), whose message was
        // given the variable while it resolved; it does not any more.
        fx.write_value(&format!("{VALUE}\n"));
        fx.check().await;
        let folder = fx.plain_repo("folder").await;
        let other = fx.agents.create_agent(folder.id).await.unwrap();
        fx.h.hold();
        fx.agents.send_message(other.id, "hi".into()).await.unwrap();
        fx.write_value("");
        fx.check().await;
        fx.intents
            .set_agent_defaults(AgentDefaults {
                queue_limit: Some(1),
                ..AgentDefaults::default()
            })
            .await
            .unwrap();
        let queued = fx.intents.send(x.id).await.unwrap();
        assert_eq!(
            (queued.state, queued.last_start_error.as_deref()),
            (IntentState::Queued, None)
        );

        // The turn ends: the scheduler starts the intent, which fails alike.
        fx.h.release();
        let failed = fx.wait_intent(x.id, |i| i.last_start_error.is_some()).await;
        assert_eq!(
            (failed.state, failed.last_start_error.as_deref()),
            (IntentState::Queued, Some(start_error.as_str()))
        );
        // Nine more passes: still queued with that error, nothing made.
        for _ in 0..9 {
            fx.sched.run_pass().await;
        }
        let still = fx.get(x.id).await;
        assert_eq!(
            (still.state, still.last_start_error.as_deref()),
            (IntentState::Queued, Some(start_error.as_str()))
        );
        fx.assert_nothing_made(x.id, &dir).await;
        // At warn when the error was new (Send's start, and the first pass's
        // once Send queued it), at debug while it repeats.
        let id = format!("intent_id={}", x.id);
        let line = format!("could not start the intent's agent: {CLASS}");
        assert_eq!(logs.lines_with(&["WARN", &id, &line]).len(), 2);
        assert!(logs.lines_with(&["DEBUG", &id, &line]).len() >= 9);

        // A check that finds the variable resolving starts the intent, with
        // no other call.
        fx.write_value(&format!("{VALUE}\n"));
        let asked = fx.asked();
        fx.check().await;
        let sent = fx.wait_intent(x.id, |i| i.state == IntentState::Sent).await;
        assert_eq!(sent.last_start_error, None);
        let agent = fx
            .store
            .get_agent(sent.agent_id.unwrap())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(agent.intent_id, Some(x.id));
        assert_eq!(agent.branch.as_deref(), Some("intent/fix-login"));
        // Asked once for the start: the first message is given what the
        // start resolved, and does not ask again.
        let brief = fx.h.turn_in(&agent.worktree_path).await;
        assert_eq!(brief.env.get("GH_TOKEN").map(Secret::expose), Some(VALUE));
        assert_eq!(fx.asked(), asked + 1);
    }

    #[tokio::test]
    async fn a_polish_pass_does_not_start_without_its_environment_and_its_answer_is_masked() {
        let logs = logs();
        let fx = env_fx("GH_TOKEN").await;
        let (repo, _dir) = fx.git_repo("r1").await;

        let created = fx.intents.create(text_seed(&repo)).await.unwrap();

        let failed = fx.wait_intent(created.id, is_failed).await;
        assert_eq!(
            failure(&failed),
            (1, format!("polish pass 1 could not start: {UNRESOLVED}"))
        );
        assert!(
            fx.h.fake.structured_calls().is_empty(),
            "the harness was asked for nothing"
        );

        // The variable resolves: the retried pass is given it, what it
        // answers is masked before anything reads it, and pass 2 fails
        // printing it.
        fx.write_value(&format!("{VALUE}\n"));
        fx.check().await;
        fx.h.fake.script_structured(vec![
            Ok(json!({
                "title": format!("Fix {VALUE}"),
                "kind": "bug",
                "current_behavior": format!("It prints {VALUE} at start"),
                "questions": [],
            })),
            Err(HarnessError::Failed(format!(
                "claude exited with exit status: 1; stderr: token {VALUE}"
            ))),
        ]);
        let asked = fx.asked();
        fx.intents.retry_polish(created.id).await.unwrap();
        let failed = fx
            .wait_intent(created.id, |i| {
                matches!(i.phase, Phase::Failed { pass: 2, .. })
            })
            .await;

        assert_eq!(
            failure(&failed),
            (2, "polish pass 2 failed in Claude Code; retry".to_owned())
        );
        // The title names the slug, so the branch and the folder of the
        // intent's agent: it names no variable. Every other part of the
        // answer says which variable it printed.
        assert_eq!(failed.content.title, "Fix [secret]");
        assert_eq!(failed.slug, "fix-secret");
        assert_eq!(
            smithagents_server::git::branch_name_for_intent(&failed.slug),
            "intent/fix-secret"
        );
        assert_eq!(
            failed.content.current_behavior,
            "It prints [GH_TOKEN] at start"
        );
        let published: Vec<Intent> = fx
            .bus
            .subscribe(Some(0))
            .unwrap()
            .backlog
            .into_iter()
            .filter_map(|e| match e.kind {
                EventKind::IntentCreated(i) | EventKind::IntentUpdated(i) if i.id == created.id => {
                    Some(i)
                }
                _ => None,
            })
            .collect();
        assert!(published.iter().any(|i| i.content.title == "Fix [secret]"));
        for i in &published {
            assert!(
                !names_gh_token(&i.content.title) && !names_gh_token(&i.slug),
                "{:?} {:?}",
                i.content.title,
                i.slug
            );
        }
        assert_eq!(fx.asked(), asked + 2, "each pass asks again");
        let calls = fx.h.fake.structured_calls();
        assert_eq!(calls.len(), 2);
        for call in &calls {
            assert_eq!(call.env.get("GH_TOKEN").map(Secret::expose), Some(VALUE));
        }
        for version in fx.intents.versions(created.id).await.unwrap() {
            let saved = serde_json::to_string(&version.content).unwrap();
            assert!(!saved.contains("5ecret"), "{saved}");
            assert!(!names_gh_token(&version.content.title), "{saved}");
        }
        // The log gives the class for the first failure and a fixed word for
        // the harness's, naming no variable and holding none of its text.
        let id = format!("intent_id={}", created.id);
        assert_eq!(
            logs.lines_with(&[&id, &format!("polish pass failed: {CLASS}")])
                .len(),
            1
        );
        assert_eq!(
            logs.lines_with(&[&id, "polish pass failed: the program's run failed"])
                .len(),
            1
        );
        let text = logs.text();
        for held in ["5ecret", "GH_TOKEN"] {
            assert!(!text.contains(held), "{held:?} is in the log");
        }
    }

    // Pass 2's answer is masked before anything reads it: pass 1 asks no
    // question, so pass 2 starts at once, and its answer holds the value in
    // every text (an id that is no intent's among them, which is logged as
    // dropped). The value reaches neither the intent nor its versions, an
    // event, the database or the log.
    #[tokio::test]
    async fn polish_pass_2_s_answer_is_masked_before_it_is_kept_published_or_logged() {
        let logs = logs();
        let value = "ghx-a1-pass-two-5ecret";
        let fx = env_fx_with("GH_TOKEN", true).await;
        fx.write_value(&format!("{value}\n"));
        fx.check().await;
        let (repo, _dir) = fx.git_repo("r1").await;
        fx.h.fake.script_structured(vec![
            Ok(json!({
                "title": "Hide the token",
                "kind": "bug",
                "current_behavior": "It is printed.",
                "questions": [],
            })),
            Ok(json!({
                "preconditions": [format!("{value} is set")],
                "acceptance_criteria": [format!("{value} is gone")],
                "stories": [format!("As an owner I never see {value}")],
                "depends_on": [{"intent_id": value, "reason": format!("{value} first")}],
            })),
        ]);

        let created = fx.intents.create(text_seed(&repo)).await.unwrap();
        let reviewed = fx
            .wait_intent(created.id, |i| i.phase == Phase::Review)
            .await;

        let calls = fx.h.fake.structured_calls();
        assert_eq!(calls.len(), 2, "both passes ran");
        assert_eq!(
            calls[1].env.get("GH_TOKEN").map(Secret::expose),
            Some(value)
        );
        let texts =
            |items: &[Item]| -> Vec<String> { items.iter().map(|i| i.text.clone()).collect() };
        let c = &reviewed.content;
        assert_eq!(texts(&c.preconditions), ["[GH_TOKEN] is set"]);
        assert_eq!(texts(&c.criteria), ["[GH_TOKEN] is gone"]);
        assert_eq!(texts(&c.stories), ["As an owner I never see [GH_TOKEN]"]);
        assert!(c.depends_on.is_empty(), "{:?}", c.depends_on);
        let held = |text: &str| text.contains(value) || text.contains("5ecret");
        let intent = serde_json::to_string(&fx.get(created.id).await).unwrap();
        assert!(!held(&intent), "{intent}");
        let versions = fx.intents.versions(created.id).await.unwrap();
        assert_eq!(versions.last().unwrap().author, VersionAuthor::Polish2);
        for version in &versions {
            let saved = serde_json::to_string(version).unwrap();
            assert!(!held(&saved), "{saved}");
        }
        // The events: pass 2's update is among them.
        let backlog = fx.bus.subscribe(Some(0)).unwrap().backlog;
        let events = serde_json::to_string(&backlog).unwrap();
        assert!(events.contains("[GH_TOKEN] is gone"), "{events}");
        assert!(!held(&events), "{events}");
        // The database: its files exist, and hold what pass 2 kept.
        let mut database = Vec::new();
        for name in [
            "smithagents.db",
            "smithagents.db-wal",
            "smithagents-cache.db",
            "smithagents-cache.db-wal",
        ] {
            match std::fs::read(fx.tmp.path().join(name)) {
                Ok(bytes) => database.extend(bytes),
                Err(e) if name.ends_with("-wal") && e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => panic!("{name}: {e}"),
            }
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            for name in [
                "smithagents.db",
                "smithagents.db-wal",
                "smithagents.db-shm",
                "smithagents-cache.db",
                "smithagents-cache.db-wal",
                "smithagents-cache.db-shm",
            ] {
                let p = fx.tmp.path().join(name);
                if p.exists() {
                    assert_eq!(
                        std::fs::metadata(&p).unwrap().permissions().mode() & 0o777,
                        0o600,
                        "{}",
                        p.display()
                    );
                }
            }
        }
        let contains = |text: &str| database.windows(text.len()).any(|w| w == text.as_bytes());
        assert!(
            contains("[GH_TOKEN] is gone"),
            "the database holds pass 2's result"
        );
        assert!(!contains(value) && !contains("5ecret"));
        // The log: the dropped id's line was written, masked.
        let line = logs.lines_with(&[
            &format!("intent_id={}", created.id),
            "candidate=[secret]",
            "dropped a proposed dependency: invalid intent id",
        ]);
        assert_eq!(line.len(), 1, "{line:?}");
        let text = logs.text();
        for held in [value, "a1-pass-two", "5ecret", "GH_TOKEN"] {
            assert!(!text.contains(held), "{held:?} is in the log");
        }
    }

    // The plan's bullet "The log lines that exist already": a token pasted
    // as a variable's name in `secrets.toml` (every sentence of the agent's
    // environment names it) reaches no line of the log, whatever fails for
    // it: a start, a polish pass, a queued intent's start in a pass of the
    // scheduler, and a message; nor does the value, once it resolves and a
    // turn and a pass print it. The log searched is the whole log: every
    // test's and every thread's, at every level.
    #[tokio::test]
    async fn neither_a_name_of_the_agents_environment_nor_a_value_reaches_the_log() {
        let logs = logs();
        let pasted = "ghp_a1IntentsEnvFake5ecret000000000000000";
        let value = "ghx-a1-intents-env-5ecret";
        let fx = env_fx(pasted).await;
        let (repo, _dir) = fx.git_repo("r1").await;

        // A start.
        let x = fx.complete(&repo, "x", &[]).await;
        let err = fx.intents.send(x.id).await.unwrap_err();
        assert!(err.to_string().contains(pasted), "{err}");
        // A polish pass.
        let p = fx.intents.create(text_seed(&repo)).await.unwrap();
        let failed = fx.wait_intent(p.id, is_failed).await;
        assert!(failure(&failed).1.contains(pasted), "{failed:?}");
        // A queued intent's start in a pass: y waits for z, which is then
        // resolved behind the scheduler's back.
        let z = fx.complete(&repo, "z", &[]).await;
        let y = fx.complete(&repo, "y", &[z.id]).await;
        let queued = fx.intents.send(y.id).await.unwrap();
        assert_eq!(queued.state, IntentState::Queued);
        fx.mark_resolved(z.id).await;
        fx.sched.run_pass().await;
        let waiting = fx.get(y.id).await;
        assert_eq!(waiting.state, IntentState::Queued);
        assert!(
            waiting
                .last_start_error
                .as_deref()
                .is_some_and(|e| e.contains(pasted)),
            "{waiting:?}"
        );
        // A message.
        let folder = fx.plain_repo("folder").await;
        let agent = fx.agents.create_agent(folder.id).await.unwrap();
        let refused = fx
            .agents
            .send_message(agent.id, "hi".into())
            .await
            .unwrap_err();
        assert!(
            matches!(&refused, ServiceError::AgentEnvUnresolved(s) if s.contains(pasted)),
            "{refused:?}"
        );

        // The value resolves: y starts, and its turn prints the value.
        fx.h.script_turn(vec![
            HarnessEvent::AssistantText {
                text: format!("the token is {value}"),
            },
            HarnessEvent::ToolUse {
                name: "Bash".into(),
                summary: format!("echo {value}"),
            },
            HarnessEvent::Failed {
                message: format!("claude exited with exit status: 1; stderr: {value}"),
            },
        ]);
        fx.write_value(&format!("{value}\n"));
        fx.check().await;
        let sent = fx.wait_intent(y.id, |i| i.state == IntentState::Sent).await;
        let y_agent = sent.agent_id.unwrap();
        fx.wait_agent(y_agent, |a| a.state == AgentState::Dead)
            .await;
        let kept = fx.store.list_messages(y_agent, 0, 100).await.unwrap();
        assert!(kept.iter().all(|m| !m.text.contains(value)), "{kept:?}");
        assert!(
            kept.iter().any(|m| m.text.contains(&format!("[{pasted}]"))),
            "{kept:?}"
        );

        // A pass prints it: as a kind that is no kind, in the harness's
        // failure, and as the id of a dependency.
        fx.h.fake.script_structured(vec![Ok(json!({
            "title": format!("Fix {value}"),
            "kind": value,
            "current_behavior": "",
            "questions": [],
        }))]);
        fx.intents.retry_polish(p.id).await.unwrap();
        fx.wait_intent(p.id, |i| {
            failed_with(i)
                == Some("polish pass 1 got output from the model that could not be used; retry")
        })
        .await;
        fx.h.fake
            .script_structured(vec![Err(HarnessError::Failed(format!(
                "claude exited with exit status: 1; stderr: {value}"
            )))]);
        fx.intents.retry_polish(p.id).await.unwrap();
        fx.wait_intent(p.id, |i| {
            failed_with(i) == Some("polish pass 1 failed in Claude Code; retry")
        })
        .await;
        fx.h.fake.script_structured(vec![
            Ok(json!({
                "title": format!("Fix {value}"),
                "kind": "bug",
                "current_behavior": "",
                "questions": [],
            })),
            Ok(json!({
                "preconditions": [],
                "acceptance_criteria": [format!("{value} is gone")],
                "stories": [],
                "depends_on": [{"intent_id": value, "reason": "it must land first"}],
            })),
        ]);
        fx.intents.retry_polish(p.id).await.unwrap();
        let reviewed = fx.wait_intent(p.id, |i| i.phase == Phase::Review).await;
        assert_eq!(reviewed.content.title, "Fix [secret]");
        assert!(
            !reviewed.slug.to_lowercase().contains("a1intentsenvfake"),
            "{}",
            reviewed.slug
        );
        assert!(
            reviewed.content.criteria[0]
                .text
                .contains(&format!("[{pasted}]")),
            "{:?}",
            reviewed.content.criteria
        );

        let text = logs.text();
        for held in [pasted, "a1IntentsEnvFake", value, "a1-intents-env"] {
            assert!(!text.contains(held), "{held:?} is in the log");
        }
        // Each line was written, so the search above means something.
        let on = |id: IntentId| format!("intent_id={id}");
        let lines = [
            (
                on(x.id),
                format!("could not start the intent's agent: {CLASS}"),
            ),
            (
                on(y.id),
                format!("could not start the intent's agent: {CLASS}"),
            ),
            (
                on(y.id),
                format!("could not start a queued intent: {CLASS}"),
            ),
            (on(p.id), format!("polish pass failed: {CLASS}")),
            (
                on(p.id),
                "polish pass failed: invalid polish output: unknown kind Some(\"[secret]\")"
                    .to_owned(),
            ),
            (
                on(p.id),
                "polish pass failed: the program's run failed".to_owned(),
            ),
            (on(p.id), "candidate=[secret]".to_owned()),
            (format!("agent_id={}", agent.id), CLASS.to_owned()),
        ];
        for (field, line) in &lines {
            assert!(
                !logs.lines_with(&[field, line]).is_empty(),
                "no line with {field} holds {line:?}"
            );
        }
    }

    // A start that fails in git: the branch is named after the intent's
    // slug, which a model's title made, and git's words quote it. The log
    // gives the error by its code; what a person reads is as before.
    #[tokio::test]
    async fn a_start_that_fails_in_git_is_logged_by_its_code() {
        let logs = logs();
        let fx = env_fx("GH_TOKEN").await;
        fx.write_value(&format!("{VALUE}\n"));
        fx.check().await;
        let (repo, dir) = fx.git_repo("r1").await;
        let slug = "a1-model-named-slug";
        let x = fx.complete(&repo, slug, &[]).await;
        // Both names a start tries are taken.
        let hex = x.id.0.simple().to_string();
        common::git(&dir, &["branch", &format!("intent/{slug}")]);
        common::git(&dir, &["branch", &format!("intent/{slug}-{}", &hex[..6])]);

        let err = fx.intents.send(x.id).await.unwrap_err();

        assert_eq!(err.status_and_code().1, "branch_exists");
        let start_error = fx.get(x.id).await.last_start_error.unwrap();
        assert!(start_error.contains(slug), "{start_error}");
        let id = format!("intent_id={}", x.id);
        assert_eq!(
            logs.lines_with(&[
                &id,
                "could not start the intent's agent: git failed: branch_exists"
            ])
            .len(),
            1
        );
        assert!(
            !logs.text().contains("a1-model-named"),
            "the slug is in the log"
        );
    }

    // A lasting setup error is not hidden behind a variable that does not
    // resolve: a plain folder refuses a base branch before the environment
    // is asked for.
    #[tokio::test]
    async fn a_plain_folder_refuses_a_base_branch_before_the_environment_is_asked_for() {
        let fx = env_fx("GH_TOKEN").await;
        let folder = fx.plain_repo("folder").await;
        let mut x = fx.complete(&folder, "x", &[]).await;
        x.base_branch = Some("feedback/x".into());
        fx.store.save_intent(&x).await.unwrap();

        let asked = fx.asked();
        let err = fx.intents.send(x.id).await.unwrap_err();

        assert!(matches!(err, IntentError::NeedsSourceControl), "{err:?}");
        assert_eq!(fx.asked(), asked, "the environment was not asked for");
        assert_eq!(
            fx.get(x.id).await.last_start_error.as_deref(),
            Some("could not start the agent: This intent needs a repository with source control.")
        );
    }
}

// ----------------------------------------------------------- the intent's program

/// An intent's start under the program it names, over a program status
/// whose finder looks only in a folder of the test's own, which holds a
/// stand-in `claude`: no real program is found or run.
#[cfg(unix)]
mod program {
    use std::os::unix::fs::PermissionsExt;

    use axum::http::StatusCode;
    use smithagents_core::program::HoldReason;
    use smithagents_plugin_host::{CommandFinder, Secret, StaticSecrets};
    use smithagents_server::intents::AgentDefaultsRequest;
    use smithagents_server::plugins::{embedded_plugins, ManagerConfig, PluginManager};
    use smithagents_server::programs::ProgramService;
    use smithagents_server::secrets::{
        AgentEnv, AgentEnvSource, EnvRefusal, SecretsService, SkipFn,
    };

    use super::*;

    /// An agent environment that never resolves, and counts its asks.
    struct Unresolved(AtomicUsize);

    #[async_trait]
    impl AgentEnvSource for Unresolved {
        async fn container_git(
            &self,
        ) -> Result<Option<smithagents_server::secrets::GitCredential>, String> {
            Ok(None)
        }

        async fn container_git_host(&self) -> Option<String> {
            None
        }

        async fn agent_env(&self) -> Result<AgentEnv, String> {
            self.0.fetch_add(1, Ordering::SeqCst);
            Err("it does not resolve".into())
        }
    }

    /// Connects a program status to `f`'s agent service, over a stand-in
    /// `claude` (`--version` prints `2.1.332 (Claude Code)`).
    async fn connect_programs_with(
        f: &mut Fx,
        agent_env: Option<Arc<dyn AgentEnvSource>>,
    ) -> PluginManager {
        let bin = f.tmp.path().join("program-bin");
        std::fs::create_dir(&bin).unwrap();
        let claude = bin.join("claude");
        std::fs::write(
            &claude,
            "#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then echo '2.1.332 (Claude Code)'; fi\n",
        )
        .unwrap();
        std::fs::set_permissions(&claude, std::fs::Permissions::from_mode(0o755)).unwrap();
        let plugins = PluginManager::start(
            f.store.clone(),
            f.bus.clone(),
            Arc::new(StaticSecrets(Default::default())),
            embedded_plugins(),
            ManagerConfig {
                commands: CommandFinder::new(vec![bin]),
                ..ManagerConfig::default()
            },
        )
        .await
        .unwrap();
        let service = ProgramService::new(plugins.clone());
        f._program_handle = Some(service.start(f.bus.clone(), CancellationToken::new()));
        let agents = AgentService::new(AgentServiceConfig {
            store: f.store.clone(),
            bus: f.bus.clone(),
            deltas: f.deltas.clone(),
            harness: f.h.clone(),
            paths: f.paths.clone(),
            quiet_after: Duration::from_secs(3600),
            tasks: f.tasks.clone(),
            repo_coord: RepoCoordinator::new(f.store.clone(), f.paths.clone()),
            limits: Some(f.limits.clone()),
            programs: Some(service),
            agent_env,
        });
        f.svc = IntentService::new(IntentServiceConfig {
            store: f.store.clone(),
            bus: f.bus.clone(),
            harness: f.h.clone(),
            agents: agents.clone(),
            paths: f.paths.clone(),
            kicker: None,
            tasks: f.tasks.clone(),
        });
        f.agents = agents;
        plugins
    }

    async fn connect_programs(f: &mut Fx) -> PluginManager {
        connect_programs_with(f, None).await
    }

    /// A `Complete` intent of `repo` that names `program`.
    async fn naming(f: &Fx, repo: &Repo, program: Option<AgentProgram>) -> Intent {
        let mut x = f.complete_intent(repo, None, None).await;
        x.program = program;
        f.store.save_intent(&x).await.unwrap();
        x
    }

    async fn git_repo(f: &Fx) -> Repo {
        let dir = f.tmp.path().join("r1");
        common::init_repo(&dir);
        f.agents
            .add_repo(&dir, AddSourceControl::Git)
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn an_intent_naming_agy_is_refused_and_makes_nothing() {
        let mut f = real_fx().await;
        connect_programs(&mut f).await;
        let repo = git_repo(&f).await;
        let x = naming(&f, &repo, Some(AgentProgram::Agy)).await;

        let err = f.svc.send(x.id).await.unwrap_err();

        assert_eq!(
            err.status_and_code(),
            (StatusCode::CONFLICT, "program_unavailable")
        );
        assert_eq!(err.to_string(), "This daemon cannot run agy yet.");
        let stored = f.svc.get(x.id).await.unwrap();
        assert_eq!(stored.state, IntentState::Complete);
        assert_eq!(
            stored.last_start_error.as_deref(),
            Some("could not start the agent: This daemon cannot run agy yet.")
        );
        f.assert_nothing_started(&f.tmp.path().join("r1")).await;
    }

    #[tokio::test]
    async fn an_intent_starts_under_the_program_it_names() {
        let mut f = real_fx().await;
        connect_programs(&mut f).await;
        // The default is another program, which this daemon cannot run.
        f.svc
            .put_agent_defaults(AgentDefaultsRequest {
                program: Some(AgentProgram::Codex),
                ..Default::default()
            })
            .await
            .unwrap();
        let repo = git_repo(&f).await;
        let x = naming(&f, &repo, Some(AgentProgram::ClaudeCode)).await;

        let sent = f.svc.send(x.id).await.unwrap();

        let agent = f
            .store
            .get_agent(sent.agent_id.unwrap())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(agent.program, AgentProgram::ClaudeCode);
        // One that names none is under the default, which is refused.
        let y = f.complete_intent(&repo, None, None).await;
        let err = f.svc.send(y.id).await.unwrap_err();
        assert_eq!(err.to_string(), "This daemon cannot run Codex yet.");
    }

    #[tokio::test]
    async fn an_intent_naming_no_program_starts_under_the_default() {
        let mut f = real_fx().await;
        connect_programs(&mut f).await;
        let repo = git_repo(&f).await;
        let x = naming(&f, &repo, None).await;

        let sent = f.svc.send(x.id).await.unwrap();

        let agent = f
            .store
            .get_agent(sent.agent_id.unwrap())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(agent.program, AgentProgram::default());
    }

    #[tokio::test]
    async fn the_plain_folder_check_comes_before_the_program_and_the_program_before_the_environment(
    ) {
        let mut f = real_fx().await;
        // Both intents are polished before the environment stops resolving
        // (a pass needs it too).
        let folder = f.plain_repo("folder").await;
        let mut plain = f.complete_intent(&folder, None, None).await;
        plain.base_branch = Some("feedback/x".into());
        f.store.save_intent(&plain).await.unwrap();
        let repo = git_repo(&f).await;
        let x = naming(&f, &repo, None).await;
        let source = Arc::new(Unresolved(AtomicUsize::new(0)));
        let plugins = connect_programs_with(&mut f, Some(source.clone())).await;
        plugins.set_enabled("claude-code", false).await.unwrap();

        // A plain folder that needs source control: that error first.
        let err = f.svc.send(plain.id).await.unwrap_err();
        assert!(matches!(err, IntentError::NeedsSourceControl), "{err:?}");
        assert_eq!(source.0.load(Ordering::SeqCst), 0);

        // The program comes before the environment, which would not resolve.
        let err = f.svc.send(x.id).await.unwrap_err();
        assert_eq!(
            err.status_and_code(),
            (StatusCode::CONFLICT, "program_unavailable")
        );
        assert!(matches!(err, IntentError::ProgramUnavailable(_)), "{err:?}");
        assert_eq!(
            source.0.load(Ordering::SeqCst),
            0,
            "the environment was not asked for"
        );
    }

    /// A source that overrides `agent_env_for` and notes the program of each
    /// ask. It gives no variables; `agent_env` and `agent_env_except` note
    /// nothing, so only a call of `agent_env_for` is seen.
    #[derive(Default)]
    struct PerProgram(Mutex<Vec<AgentProgram>>);

    impl PerProgram {
        fn asked(&self) -> Vec<AgentProgram> {
            self.0.lock().unwrap_or_else(|e| e.into_inner()).clone()
        }
    }

    #[async_trait]
    impl AgentEnvSource for PerProgram {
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

        async fn agent_env_for(
            &self,
            program: AgentProgram,
            _skip: &(dyn for<'a> Fn(&'a str) -> bool + Send + Sync),
        ) -> Result<AgentEnv, String> {
            self.0
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .push(program);
            Ok(AgentEnv::default())
        }
    }

    #[tokio::test]
    async fn agent_env_for_is_asked_with_the_programs_of_a_message_a_start_and_a_polish_pass() {
        let mut f = real_fx().await;
        let repo = git_repo(&f).await;
        let folder = f.plain_repo("folder").await;
        // Polished before the source is connected: a pass asks it too.
        let x = naming(&f, &repo, None).await;
        let source = Arc::new(PerProgram::default());
        connect_programs_with(&mut f, Some(source.clone())).await;
        assert!(source.asked().is_empty());
        let claude = AgentProgram::ClaudeCode;

        // A polish pass under the default program. (First: the fake harness
        // has no turn scripted, so the turns below fail before they begin,
        // and two of those hold Claude Code, which refuses a pass.)
        f.h.script(vec![Err(HarnessError::Failed("x".into()))]);
        let pass = f.svc.create(text_request(&repo)).await.unwrap();
        f.wait(pass.id, is_failed).await;
        assert_eq!(source.asked(), [claude]);

        // A message to a Claude Code agent.
        let agent = f.agents.create_agent(folder.id).await.unwrap();
        f.agents.send_message(agent.id, "hi".into()).await.unwrap();
        assert_eq!(source.asked(), [claude, claude]);

        // An intent's start under the default program, Claude Code.
        f.svc.send(x.id).await.unwrap();
        assert_eq!(source.asked(), [claude, claude, claude]);

        // A polish pass under a default program of Codex asks for its
        // environment before anything runs, and is then refused.
        f.svc
            .set_agent_defaults(AgentDefaults {
                program: AgentProgram::Codex,
                ..Default::default()
            })
            .await
            .unwrap();
        let sentence = "This daemon cannot run Codex yet.";
        f.h.script(vec![Err(HarnessError::ProgramUnavailable {
            program: AgentProgram::Codex,
            sentence: sentence.into(),
        })]);
        let pass = f.svc.create(text_request(&repo)).await.unwrap();
        let failed = f.wait(pass.id, is_failed).await;
        assert_eq!(
            source.asked(),
            [claude, claude, claude, AgentProgram::Codex]
        );
        assert_eq!(
            failure(&failed),
            (1, format!("polish pass 1 could not start: {sentence}"))
        );
    }

    /// A source that holds every program it is asked for: what the sign-in
    /// service answers for an assignment whose pointer is gone, with no hold
    /// in place yet when it is asked.
    struct Held(&'static str);

    #[async_trait]
    impl AgentEnvSource for Held {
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

        async fn agent_env_checked(
            &self,
            _program: AgentProgram,
            _skip: &SkipFn<'_>,
        ) -> Result<AgentEnv, EnvRefusal> {
            Err(EnvRefusal::Held(self.0.to_owned()))
        }
    }

    #[tokio::test]
    async fn a_polish_pass_under_a_gone_assignment_fails_held_with_the_gone_sentence() {
        let gone = "the sign-in assigned to Claude Code cannot be found in Secrets, so its agents wait. \
                    Check that the secrets file can be read, assign one again in Sign-ins, or choose the machine's own sign-in there.";
        let mut f = real_fx().await;
        let repo = git_repo(&f).await;
        connect_programs_with(&mut f, Some(Arc::new(Held(gone)))).await;

        let pass = f.svc.create(text_request(&repo)).await.unwrap();

        // Held, as `pass_admitted` fails a pass: the person's message is the
        // hold's sentence, never the environment's.
        let failed = f.wait(pass.id, is_failed).await;
        assert_eq!(
            failure(&failed),
            (1, format!("polish pass 1 could not start: {gone}"))
        );
    }

    /// An environment that holds Claude Code (a person's refusal, which no
    /// time ends) while it resolves, as another run's end would in that
    /// window, and counts its asks. It holds nothing until `programs` is set.
    #[derive(Default)]
    struct HoldsWhileResolving {
        programs: Mutex<Option<ProgramService>>,
        asked: AtomicUsize,
    }

    #[async_trait]
    impl AgentEnvSource for HoldsWhileResolving {
        async fn container_git(
            &self,
        ) -> Result<Option<smithagents_server::secrets::GitCredential>, String> {
            Ok(None)
        }

        async fn container_git_host(&self) -> Option<String> {
            None
        }

        async fn agent_env(&self) -> Result<AgentEnv, String> {
            self.asked.fetch_add(1, Ordering::SeqCst);
            let programs = self
                .programs
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clone();
            if let Some(programs) = programs {
                programs
                    .set_hold(AgentProgram::ClaudeCode, HoldReason::Refused, None, None)
                    .await
                    .map_err(|e| format!("the hold could not be set: {e}"))?;
            }
            Ok(AgentEnv::default())
        }
    }

    /// A `Complete` intent to send, over a program status whose environment
    /// is `HoldsWhileResolving`; with `hold_first` Claude Code is held before
    /// the start, otherwise the environment holds it while it resolves.
    async fn start_of_a_held_program(
        hold_first: bool,
    ) -> (Fx, Arc<HoldsWhileResolving>, Intent, PathBuf) {
        let mut f = real_fx().await;
        let repo = git_repo(&f).await;
        let x = naming(&f, &repo, None).await;
        let source = Arc::new(HoldsWhileResolving::default());
        connect_programs_with(&mut f, Some(source.clone())).await;
        let programs = f
            .agents
            .programs()
            .unwrap_or_else(|| panic!("a program status is connected"));
        if hold_first {
            programs
                .set_hold(AgentProgram::ClaudeCode, HoldReason::Refused, None, None)
                .await
                .unwrap_or_else(|e| panic!("the hold could not be set: {e}"));
        } else {
            *source.programs.lock().unwrap_or_else(|e| e.into_inner()) = Some(programs);
        }
        let dir = f.tmp.path().join("r1");
        (f, source, x, dir)
    }

    #[tokio::test]
    async fn a_hold_set_while_a_starts_environment_resolves_stops_the_start_and_makes_nothing() {
        let (f, source, x, dir) = start_of_a_held_program(false).await;

        let sent = f.svc.send(x.id).await.unwrap();

        assert_eq!(
            source.asked.load(Ordering::SeqCst),
            1,
            "the environment resolved"
        );
        assert_eq!(sent.state, IntentState::Queued);
        let stored = f.svc.get(x.id).await.unwrap();
        assert_eq!(stored.state, IntentState::Queued);
        assert_eq!(stored.last_start_error, None);
        f.assert_nothing_started(&dir).await;
    }

    #[tokio::test]
    async fn a_hold_set_before_a_start_stops_it_before_its_environment_resolves() {
        let (f, source, x, dir) = start_of_a_held_program(true).await;

        let sent = f.svc.send(x.id).await.unwrap();

        assert_eq!(
            source.asked.load(Ordering::SeqCst),
            0,
            "the environment was not asked for"
        );
        assert_eq!(sent.state, IntentState::Queued);
        let stored = f.svc.get(x.id).await.unwrap();
        assert_eq!(stored.state, IntentState::Queued);
        assert_eq!(stored.last_start_error, None);
        f.assert_nothing_started(&dir).await;
    }

    /// The real secrets service over a `secrets.toml` of `text`, as a source
    /// that notes each name it is asked to resolve (one `skip` does not say
    /// yes to).
    struct Noting {
        secrets: SecretsService,
        resolved: Mutex<Vec<String>>,
    }

    impl Noting {
        fn over(f: &Fx, text: &str) -> Arc<Noting> {
            let file = f.paths.secrets_path();
            std::fs::write(&file, text).unwrap_or_else(|e| panic!("secrets.toml: {e}"));
            std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600))
                .unwrap_or_else(|e| panic!("secrets.toml mode: {e}"));
            Arc::new(Noting {
                secrets: SecretsService::new(
                    &f.paths,
                    &[],
                    CommandFinder::new(Vec::new()),
                    f.bus.clone(),
                    None,
                ),
                resolved: Mutex::new(Vec::new()),
            })
        }

        fn resolved(&self) -> Vec<String> {
            let mut names = self.resolved.lock().unwrap_or_else(|e| e.into_inner());
            names.sort();
            names.clone()
        }
    }

    #[async_trait]
    impl AgentEnvSource for Noting {
        async fn container_git(
            &self,
        ) -> Result<Option<smithagents_server::secrets::GitCredential>, String> {
            self.secrets.container_git().await
        }

        async fn container_git_host(&self) -> Option<String> {
            self.secrets.container_git_host().await
        }

        async fn agent_env(&self) -> Result<AgentEnv, String> {
            self.secrets.agent_env().await
        }

        async fn agent_env_except(
            &self,
            skip: &(dyn for<'a> Fn(&'a str) -> bool + Send + Sync),
        ) -> Result<AgentEnv, String> {
            let noting = |name: &str| {
                let skipped = skip(name);
                if !skipped {
                    self.resolved
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .push(name.to_owned());
                }
                skipped
            };
            self.secrets.agent_env_except(&noting).await
        }
    }

    const GH_VALUE: &str = "ghx-12345-5ecret";
    const OAUTH_VALUE: &str = "oat-12345-5ecret";

    /// A `[agent_env]` whose `CODEX_API_KEY` command leaves `marker` behind,
    /// then prints a value, or fails when `codex_fails`.
    fn three_variables(marker: &Path, codex_fails: bool) -> String {
        let end = if codex_fails {
            "exit 1"
        } else {
            "printf %s codex-12345-5ecret"
        };
        format!(
            "[agent_env]\n\
             GH_TOKEN = {{ command = [\"sh\", \"-c\", \"printf %s {GH_VALUE}\"] }}\n\
             CLAUDE_CODE_OAUTH_TOKEN = {{ command = [\"sh\", \"-c\", \"printf %s {OAUTH_VALUE}\"] }}\n\
             CODEX_API_KEY = {{ command = [\"sh\", \"-c\", \"touch '{}'; {end}\"] }}\n",
            marker.display()
        )
    }

    /// The first `n` turns of the fake harness, once they ran.
    async fn turn_requests(f: &Fx, n: usize) -> Vec<TurnRequest> {
        tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                let requests = f.h.fake.requests();
                if requests.len() >= n {
                    return requests;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("fewer than {n} turns ran"))
    }

    /// `env` holds `GH_TOKEN` and `CLAUDE_CODE_OAUTH_TOKEN` with their
    /// values, and nothing else.
    fn assert_the_two_given(env: &AgentEnv, whose: &str) {
        let mut given: Vec<(String, Option<String>)> = env
            .names()
            .map(|name| {
                let value = env.get(name).map(|s| Secret::expose(s).to_owned());
                (name.to_owned(), value)
            })
            .collect();
        given.sort();
        assert_eq!(
            given,
            [
                (
                    "CLAUDE_CODE_OAUTH_TOKEN".to_owned(),
                    Some(OAUTH_VALUE.to_owned())
                ),
                ("GH_TOKEN".to_owned(), Some(GH_VALUE.to_owned())),
            ],
            "{whose}"
        );
    }

    #[tokio::test]
    async fn a_polish_pass_never_resolves_another_programs_variables() {
        let mut f = real_fx().await;
        let repo = git_repo(&f).await;
        let marker = f.tmp.path().join("codex-command-ran");
        let source = Noting::over(&f, &three_variables(&marker, true));
        connect_programs_with(&mut f, Some(source.clone())).await;

        f.h.script(vec![pass1("T", 0), empty_pass2()]);
        let i = f.svc.create(text_request(&repo)).await.unwrap();
        f.wait_phase(i.id, Phase::Review).await;

        // Each pass asked for the environment of Claude Code: its own two
        // variables were resolved, and `CODEX_API_KEY`, whose command fails,
        // was skipped before it was resolved, so it refused nothing.
        assert_eq!(
            source.resolved(),
            [
                "CLAUDE_CODE_OAUTH_TOKEN",
                "CLAUDE_CODE_OAUTH_TOKEN",
                "GH_TOKEN",
                "GH_TOKEN"
            ],
            "once for each pass"
        );
        assert!(!marker.exists(), "the skipped variable's command ran");
        let calls = f.h.calls();
        assert_eq!(calls.len(), 2);
        for call in &calls {
            assert_the_two_given(&call.env, "a polish pass");
        }
    }

    #[tokio::test]
    async fn gh_token_and_the_programs_own_sign_in_reach_a_turn_through_every_path() {
        let mut f = real_fx().await;
        let repo = git_repo(&f).await;
        let folder = f.plain_repo("folder").await;
        // Polished before the source is connected (its two passes are the
        // first two structured calls).
        let x = naming(&f, &repo, None).await;
        let marker = f.tmp.path().join("codex-command-ran");
        let source = Noting::over(&f, &three_variables(&marker, false));
        connect_programs_with(&mut f, Some(source.clone())).await;

        // A polish pass: both passes of one more intent. (First: the fake
        // harness has no turn scripted, so the turns below fail before they
        // begin, and two of those hold Claude Code, which refuses a pass.)
        f.h.script(vec![pass1("T", 0), empty_pass2()]);
        let y = f.svc.create(text_request(&repo)).await.unwrap();
        f.wait_phase(y.id, Phase::Review).await;
        let calls = f.h.calls().split_off(2);
        assert_eq!(calls.len(), 2);
        // A message.
        let agent = f.agents.create_agent(folder.id).await.unwrap();
        f.agents.send_message(agent.id, "hi".into()).await.unwrap();
        // An intent's start: the first message of its agent.
        f.svc.send(x.id).await.unwrap();

        let turns = turn_requests(&f, 2).await;
        for turn in &turns {
            assert_the_two_given(&turn.env, "a turn");
        }
        for call in &calls {
            assert_the_two_given(&call.env, "a polish pass");
        }
        assert!(!marker.exists(), "another program's command ran");
        assert!(
            !source.resolved().iter().any(|n| n == "CODEX_API_KEY"),
            "{:?}",
            source.resolved()
        );
    }

    #[tokio::test]
    async fn another_programs_unresolved_variable_never_refuses_an_intents_start() {
        let mut f = real_fx().await;
        let repo = git_repo(&f).await;
        let x = naming(&f, &repo, None).await;
        // `CODEX_API_KEY`'s command fails: were it resolved for Claude
        // Code's agent, the start would be refused for it.
        let marker = f.tmp.path().join("codex-command-ran");
        let source = Noting::over(&f, &three_variables(&marker, true));
        connect_programs_with(&mut f, Some(source.clone())).await;

        f.svc.send(x.id).await.unwrap();

        let turns = turn_requests(&f, 1).await;
        assert_the_two_given(&turns[0].env, "an intent's start");
        assert!(!marker.exists(), "another program's command ran");
        assert!(
            !source.resolved().iter().any(|n| n == "CODEX_API_KEY"),
            "{:?}",
            source.resolved()
        );
    }

    #[tokio::test]
    async fn panicking_detached_task_withholds_payload_from_response_and_log() {
        use axum::response::IntoResponse;
        use http_body_util::BodyExt;
        use smithagents_server::api::ApiError;
        use smithagents_server::tasks::DetachedError;

        let cap = logs();
        let tasks = TaskScope::new();
        let err: Result<(), DetachedError<IntentError>> = tasks
            .run_detached(async {
                panic!("SENSITIVE_SECRET_PANIC_TOKEN_XYZ");
            })
            .await;
        assert!(matches!(err, Err(DetachedError::Panicked)));

        let api_err = ApiError::from(err.unwrap_err());
        let resp = api_err.into_response();
        assert_eq!(resp.status(), axum::http::StatusCode::INTERNAL_SERVER_ERROR);
        let bytes = resp.into_body().collect().await.unwrap().to_bytes();
        let body: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(
            body,
            json!({
                "error": "internal",
                "message": "internal error",
            })
        );
        let logged = cap.text();
        assert!(
            !logged.contains("SENSITIVE_SECRET_PANIC_TOKEN_XYZ"),
            "panic payload leaked into log: {logged}"
        );
    }
}
