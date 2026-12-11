use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering as AtomicOrdering};

use async_trait::async_trait;
use chrono::{DateTime, FixedOffset};
use futures::stream::{self, BoxStream, StreamExt};
use smithagents_core::agent::{AddSourceControl, AgentProgram, AgentState, Role};
use smithagents_core::event::{Event, EventKind};
use smithagents_core::feedback::FeedbackOrigin;
use smithagents_core::intent::{
    Content, Intent, IntentKind, IntentState, IntentVersion, Phase, Seed, SeedSource, VersionAuthor,
};
use smithagents_core::limits::{PlanStatus, PlanWindow, RateLimitReading, TurnUsage};
use smithagents_core::palette::palette;
use smithagents_plugin_host::Secret;
use tempfile::TempDir;
use tokio::sync::broadcast;

use super::*;
use crate::harness::claude::ClaudeCodeHarness;
use crate::harness::fake::FakeHarness;
use crate::harness::run::STDERR_TAIL;
use crate::harness::{
    HarnessError, HarnessEvent, StructuredRequest, StructuredResult, TurnRequest,
};
use crate::limits::{FixedClock, LimitsMonitor, ScriptedProbe, WallClock};
use crate::secrets::AgentEnvSource;
use crate::store::{RunKind, RunUsageRow};
use crate::test_log::Log;

/// A `quiet_after` long enough that no test without a delay ever goes quiet.
const NEVER_QUIET: Duration = Duration::from_secs(60);
const TURN_TIMEOUT: Duration = Duration::from_secs(10);

struct Fx {
    svc: AgentService,
    store: Store,
    bus: EventBus,
    deltas: DeltaHub,
    tasks: TaskScope,
    repo_coord: RepoCoordinator,
    harness: FakeHarness,
    paths: Paths,
    repo: Repo,
    repo_dir: PathBuf,
    tmp: TempDir,
    /// The clock of the limits monitor connected to `svc`.
    clock: Arc<FixedClock>,
}

impl Fx {
    async fn messages(&self, id: AgentId) -> Vec<(Role, String)> {
        self.store
            .list_messages(id, 0, 1000)
            .await
            .unwrap()
            .into_iter()
            .map(|m| (m.role, m.text))
            .collect()
    }

    async fn agent(&self, id: AgentId) -> Agent {
        self.store.get_agent(id).await.unwrap().unwrap()
    }

    fn live(&self) -> broadcast::Receiver<Event> {
        self.bus.subscribe(None).unwrap().live
    }

    fn deltas(&self, id: AgentId) -> crate::events::DeltaRx {
        self.deltas.subscribe(id)
    }

    fn svc_with(
        &self,
        harness: Arc<dyn Harness>,
        limits: Option<LimitsMonitor>,
        programs: Option<ProgramService>,
        agent_env: Option<Arc<dyn AgentEnvSource>>,
    ) -> AgentService {
        AgentService::new(AgentServiceConfig {
            store: self.store.clone(),
            bus: self.bus.clone(),
            deltas: self.deltas.clone(),
            harness,
            paths: self.paths.clone(),
            quiet_after: NEVER_QUIET,
            tasks: self.tasks.clone(),
            repo_coord: self.repo_coord.clone(),
            limits,
            programs,
            agent_env,
        })
    }
}

/// Runs git with a fixed identity and locale, independent of user config.
fn git(cwd: &Path, args: &[&str]) -> String {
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
    assert!(
        out.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

async fn fixture_with(harness: FakeHarness, quiet_after: Duration) -> Fx {
    let tmp = TempDir::new().unwrap();
    let repo_dir = tmp.path().join("my-repo");
    std::fs::create_dir(&repo_dir).unwrap();
    git(&repo_dir, &["init", "-b", "main"]);
    git(&repo_dir, &["commit", "--allow-empty", "-m", "init"]);
    let store = Store::open_in_memory().await.unwrap();
    let bus = EventBus::new(1024);
    let deltas = DeltaHub::new();
    let tasks = TaskScope::new();
    let paths = Paths {
        home: tmp.path().join("home"),
    };
    let repo_coord = RepoCoordinator::new(store.clone(), paths.clone());
    let clock = Arc::new(FixedClock::new(
        t("2026-11-28T15:04:05Z"),
        FixedOffset::west_opt(5 * 3600).unwrap(),
    ));
    let limits = LimitsMonitor::new(
        store.clone(),
        bus.clone(),
        paths.home.clone(),
        Arc::new(ScriptedProbe::plenty()),
        clock.clone(),
        None,
    );
    let svc = AgentService::new(AgentServiceConfig {
        store: store.clone(),
        bus: bus.clone(),
        deltas: deltas.clone(),
        harness: Arc::new(harness.clone()),
        paths: paths.clone(),
        quiet_after,
        tasks: tasks.clone(),
        repo_coord: repo_coord.clone(),
        limits: Some(limits),
        programs: None,
        agent_env: None,
    });
    let repo = svc
        .add_repo(&repo_dir, AddSourceControl::Git)
        .await
        .unwrap();
    Fx {
        svc,
        store,
        bus,
        deltas,
        tasks,
        repo_coord,
        harness,
        paths,
        repo,
        repo_dir,
        tmp,
        clock,
    }
}

fn t(rfc3339: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(rfc3339)
        .unwrap()
        .with_timezone(&Utc)
}

async fn fixture(turns: Vec<Vec<HarnessEvent>>) -> Fx {
    fixture_with(FakeHarness::scripted(turns), NEVER_QUIET).await
}

#[tokio::test]
async fn a_held_repository_lock_holds_only_that_repository_s_creation() {
    let fx = fixture(vec![]).await;
    let other_dir = fx.tmp.path().join("other-repo");
    std::fs::create_dir(&other_dir).unwrap();
    git(&other_dir, &["init", "-b", "main"]);
    git(&other_dir, &["commit", "--allow-empty", "-m", "init"]);
    let other = fx
        .svc
        .add_repo(&other_dir, AddSourceControl::Git)
        .await
        .unwrap();
    let held = fx.repo_coord.git_locks().lock(&fx.repo.path).await;
    let made = tokio::time::timeout(Duration::from_secs(30), fx.svc.create_agent(other.id)).await;
    assert!(made
        .expect("another repository's creation waited for this one's lock")
        .is_ok());
    let svc = fx.svc.clone();
    let id = fx.repo.id;
    let mut waiting = tokio::spawn(async move { svc.create_agent(id).await });
    assert!(
        tokio::time::timeout(Duration::from_millis(300), &mut waiting)
            .await
            .is_err(),
        "a creation in the locked repository went on"
    );
    drop(held);
    let agent = tokio::time::timeout(Duration::from_secs(30), waiting)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert!(agent.worktree_path.is_dir());
}

/// No store is touched while the clock is paused: the drain reads a stream
/// that never says anything, so only its own deadline moves the clock.
#[tokio::test(start_paused = true)]
async fn the_drain_after_a_result_ends_at_the_grace_it_is_given() {
    let id = AgentId::new();
    let mut recorder = TurnRecorder {
        monitor: None,
        program: AgentProgram::ClaudeCode,
        agent_id: id,
        intent_id: None,
        usage_reported: false,
    };
    let mut watch = crate::program_hold::RunWatch::default();
    let never: BoxStream<'static, HarnessEvent> = stream::pending().boxed();
    let cancel = tokio_util::sync::CancellationToken::new();
    let started = tokio::time::Instant::now();
    let failure = super::turn::wait_for_exit(
        id,
        never,
        &mut recorder,
        &mut watch,
        &cancel,
        Duration::from_millis(300),
    )
    .await;
    assert_eq!(failure, None);
    assert_eq!(started.elapsed(), Duration::from_millis(300));
    assert!(!watch.has_run_out(), "a drain given up on ran out");
}

#[cfg(feature = "test-util")]
#[tokio::test]
async fn the_grace_of_the_drain_is_five_seconds_until_a_test_shortens_it() {
    let fx = fixture(vec![]).await;
    assert_eq!(EXIT_GRACE, Duration::from_secs(5));
    assert_eq!(fx.svc.inner.exit_grace(), EXIT_GRACE);
    fx.svc.with_exit_grace(Duration::from_millis(300));
    assert_eq!(fx.svc.inner.exit_grace(), Duration::from_millis(300));
}

fn started(session_id: &str) -> HarnessEvent {
    HarnessEvent::SessionStarted {
        session_id: session_id.into(),
    }
}

fn text(t: &str) -> HarnessEvent {
    HarnessEvent::AssistantText { text: t.into() }
}

fn completed(session_id: &str, result: Option<&str>) -> HarnessEvent {
    HarnessEvent::TurnCompleted {
        session_id: session_id.into(),
        is_error: false,
        result_text: result.map(Into::into),
    }
}

fn failed(message: &str) -> HarnessEvent {
    HarnessEvent::Failed {
        message: message.into(),
    }
}

/// One readable line per event, so whole sequences can be compared.
fn describe(kind: &EventKind) -> String {
    match kind {
        EventKind::AgentCreated(a) => format!("created {}", a.name),
        EventKind::AgentUpdated(a) => format!("state {:?}", a.state),
        EventKind::AgentClosed { .. } => "closed".into(),
        EventKind::MessageAppended(m) => format!("{:?}: {}", m.role, m.text),
        EventKind::TurnDelta { text, .. } => format!("delta {text}"),
        other => format!("{other:?}"),
    }
}

fn describe_all(kinds: &[EventKind]) -> Vec<String> {
    kinds.iter().map(describe).collect()
}

/// Receives events until `pred` matches one; returns everything seen, in order.
async fn recv_until(
    rx: &mut broadcast::Receiver<Event>,
    mut pred: impl FnMut(&EventKind) -> bool,
) -> Vec<EventKind> {
    tokio::time::timeout(TURN_TIMEOUT, async {
        let mut seen = Vec::new();
        loop {
            let kind = rx.recv().await.expect("bus closed or lagged").kind;
            let done = pred(&kind);
            seen.push(kind);
            if done {
                return seen;
            }
        }
    })
    .await
    .expect("expected event did not arrive in time")
}

/// Receives events until agent `id` reaches `Done` or `Dead`.
async fn until_turn_ends(rx: &mut broadcast::Receiver<Event>, id: AgentId) -> Vec<EventKind> {
    recv_until(rx, |k| {
        matches!(k, EventKind::AgentUpdated(a)
                if a.id == id && matches!(a.state, AgentState::Done | AgentState::Dead))
    })
    .await
}

/// Receives events until every agent of `ids` has reached `Done` or
/// `Dead`, in whatever order.
async fn until_turns_end(rx: &mut broadcast::Receiver<Event>, ids: &[AgentId]) {
    let mut running: HashSet<AgentId> = ids.iter().copied().collect();
    recv_until(rx, |k| {
        if let EventKind::AgentUpdated(a) = k {
            if matches!(a.state, AgentState::Done | AgentState::Dead) {
                running.remove(&a.id);
            }
        }
        running.is_empty()
    })
    .await;
}

fn is_state(kind: &EventKind, state: AgentState) -> bool {
    matches!(kind, EventKind::AgentUpdated(a) if a.state == state)
}

#[tokio::test]
async fn create_agent_assigns_planet_names_in_order() {
    let fx = fixture(vec![]).await;
    let mut names = Vec::new();
    for _ in 0..3 {
        names.push(fx.svc.create_agent(fx.repo.id).await.unwrap().name);
    }
    assert_eq!(names, ["Mercury", "Venus", "Earth"]);
}

#[tokio::test]
async fn create_agent_assigns_distinct_palette_colors() {
    let fx = fixture(vec![]).await;
    let mut colors = Vec::new();
    for _ in 0..3 {
        colors.push(fx.svc.create_agent(fx.repo.id).await.unwrap().color);
    }
    assert_eq!(colors, palette()[0..3]);
}

#[tokio::test]
async fn closing_agent_frees_name_and_color() {
    let fx = fixture(vec![]).await;
    let mercury = fx.svc.create_agent(fx.repo.id).await.unwrap();
    fx.svc.create_agent(fx.repo.id).await.unwrap();
    let mut rx = fx.live();
    fx.svc.close_agent(mercury.id).await.unwrap();
    assert_eq!(
        rx.recv().await.unwrap().kind,
        EventKind::AgentClosed {
            agent_id: mercury.id
        }
    );
    assert!(fx.agent(mercury.id).await.closed_at.is_some());
    // The worktree is kept.
    assert!(mercury.worktree_path.is_dir());

    let next = fx.svc.create_agent(fx.repo.id).await.unwrap();
    assert_eq!(next.name, "Mercury");
    assert_eq!(next.color, palette()[0]);
    assert_ne!(next.id, mercury.id);
    assert_ne!(next.branch, mercury.branch);
}

#[tokio::test]
async fn create_agent_makes_worktree_on_agent_branch() {
    let fx = fixture(vec![]).await;
    let mut rx = fx.live();
    let agent = fx.svc.create_agent(fx.repo.id).await.unwrap();

    let branch = agent.branch.as_deref().unwrap();
    let suffix = branch.strip_prefix("agent/mercury-").unwrap();
    assert_eq!(suffix, &agent.id.0.simple().to_string()[..8]);
    assert!(agent.worktree_path.is_dir());
    assert!(agent
        .worktree_path
        .starts_with(fx.paths.repo_worktrees_dir(&fx.repo)));
    assert_eq!(
        git(&agent.worktree_path, &["rev-parse", "--abbrev-ref", "HEAD"]),
        branch
    );
    // The user's checkout is untouched.
    assert_eq!(
        git(&fx.repo_dir, &["rev-parse", "--abbrev-ref", "HEAD"]),
        "main"
    );
    assert_eq!(agent.state, AgentState::Idle);
    assert_eq!(agent.harness_session_id, None);
    assert_eq!(fx.agent(agent.id).await, agent);
    assert_eq!(
        rx.recv().await.unwrap().kind,
        EventKind::AgentCreated(agent)
    );
}

#[tokio::test]
async fn create_agent_with_saves_branch_intent_and_append() {
    let fx = fixture(vec![]).await;
    let intent_id = IntentId::new();
    let agent = fx
        .svc
        .create_agent_with(
            fx.repo.id,
            CreateAgentOptions {
                branch: Some(git::branch_name_for_intent("fix-it")),
                intent_id: Some(intent_id),
                system_prompt_append: Some("do the thing".into()),
                base: None,
                program: AgentProgram::ClaudeCode,
                isolation: Isolation::Worktree,
                env: None,
                sandbox: None,
            },
        )
        .await
        .unwrap();
    assert_eq!(agent.branch.as_deref(), Some("intent/fix-it"));
    assert_eq!(agent.intent_id, Some(intent_id));
    assert_eq!(fx.agent(agent.id).await, agent);
    assert_eq!(
        git(&agent.worktree_path, &["rev-parse", "--abbrev-ref", "HEAD"]),
        "intent/fix-it"
    );
    assert_eq!(
        fx.store
            .agent_system_prompt_append(agent.id)
            .await
            .unwrap()
            .as_deref(),
        Some("do the thing")
    );
}

#[tokio::test]
async fn every_turn_passes_the_saved_system_prompt_append() {
    let fx = fixture(vec![
        vec![started("s1"), completed("s1", Some("one"))],
        vec![completed("s1", Some("two"))],
    ])
    .await;
    let agent = fx
        .svc
        .create_agent_with(
            fx.repo.id,
            CreateAgentOptions {
                system_prompt_append: Some("rules".into()),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    let mut rx = fx.live();
    fx.svc.send_message(agent.id, "a".into()).await.unwrap();
    until_turn_ends(&mut rx, agent.id).await;
    fx.svc.send_message(agent.id, "b".into()).await.unwrap();
    until_turn_ends(&mut rx, agent.id).await;
    let reqs = fx.harness.requests();
    assert_eq!(reqs.len(), 2);
    assert_eq!(reqs[0].system_prompt_append.as_deref(), Some("rules"));
    assert_eq!(reqs[1].system_prompt_append.as_deref(), Some("rules"));
    assert_eq!(reqs[1].resume_session_id.as_deref(), Some("s1"));
}

#[tokio::test]
async fn a_turn_s_request_carries_its_agent_s_program() {
    let fx = fixture(vec![
        vec![completed("s1", Some("one"))],
        vec![completed("s2", Some("two"))],
    ])
    .await;
    let claude = fx.svc.create_agent(fx.repo.id).await.unwrap();
    let codex = fx
        .svc
        .create_agent_with(
            fx.repo.id,
            CreateAgentOptions {
                program: AgentProgram::Codex,
                ..Default::default()
            },
        )
        .await
        .unwrap();
    let mut rx = fx.live();
    fx.svc.send_message(claude.id, "a".into()).await.unwrap();
    until_turn_ends(&mut rx, claude.id).await;
    fx.svc.send_message(codex.id, "b".into()).await.unwrap();
    until_turn_ends(&mut rx, codex.id).await;
    let reqs = fx.harness.requests();
    assert_eq!(reqs[0].program, AgentProgram::ClaudeCode);
    assert_eq!(reqs[1].program, AgentProgram::Codex);
    assert_eq!(reqs[0].effort, None);
}

fn claude_defaults(
    model: &str,
    effort: smithagents_core::agent::Effort,
) -> smithagents_core::intent::AgentDefaults {
    use smithagents_core::intent::{AgentDefaults, ProgramDefaults, ProgramSettings};
    AgentDefaults {
        programs: ProgramSettings {
            claude_code: ProgramDefaults {
                model: Some(model.into()),
                effort: Some(effort),
            },
            ..Default::default()
        },
        ..Default::default()
    }
}

#[tokio::test]
async fn a_turn_takes_its_program_s_model_and_effort_as_they_are_at_its_start() {
    use smithagents_core::agent::Effort;
    let fx = fixture(vec![
        vec![completed("s1", Some("one"))],
        vec![completed("s2", Some("two"))],
    ])
    .await;
    let agent = fx.svc.create_agent(fx.repo.id).await.unwrap();
    let mut rx = fx.live();
    fx.store
        .set_setting(
            crate::store::AGENT_DEFAULTS_KEY,
            &claude_defaults("opus", Effort::High),
        )
        .await
        .unwrap();
    fx.svc.send_message(agent.id, "one".into()).await.unwrap();
    until_turn_ends(&mut rx, agent.id).await;
    fx.store
        .set_setting(
            crate::store::AGENT_DEFAULTS_KEY,
            &claude_defaults("sonnet", Effort::Low),
        )
        .await
        .unwrap();
    fx.svc.send_message(agent.id, "two".into()).await.unwrap();
    until_turn_ends(&mut rx, agent.id).await;
    let seen: Vec<_> = fx
        .harness
        .requests()
        .iter()
        .map(|r| (r.model.clone(), r.effort))
        .collect();
    assert_eq!(
        seen,
        [
            (Some("opus".into()), Some(Effort::High)),
            (Some("sonnet".into()), Some(Effort::Low))
        ]
    );
}

#[tokio::test]
async fn a_stored_model_that_is_not_a_model_name_is_no_model_for_a_turn() {
    use smithagents_core::agent::Effort;
    let fx = fixture(vec![vec![completed("s1", Some("one"))]]).await;
    let agent = fx.svc.create_agent(fx.repo.id).await.unwrap();
    let mut rx = fx.live();
    fx.store
        .set_setting(
            crate::store::AGENT_DEFAULTS_KEY,
            &claude_defaults("--dangerous flag", Effort::Low),
        )
        .await
        .unwrap();
    let (log, _capturing) = Log::capture();
    fx.svc.send_message(agent.id, "one".into()).await.unwrap();
    until_turn_ends(&mut rx, agent.id).await;
    let reqs = fx.harness.requests();
    assert_eq!(reqs[0].model, None);
    assert_eq!(reqs[0].effort, Some(Effort::Low));
    // The log says it by kind alone: the capture is proved by finding the
    // line before anything is said of its content.
    assert_eq!(
        log.lines("a model that is not a model name was left out of a turn's request")
            .len(),
        1
    );
    assert!(log.lines("dangerous").is_empty());
}

#[tokio::test]
async fn a_stored_model_that_is_not_a_model_name_warns_once_until_it_changes() {
    use smithagents_core::agent::Effort;
    let fx = fixture(vec![
        vec![completed("s1", Some("one"))],
        vec![completed("s1", Some("two"))],
        vec![completed("s1", Some("three"))],
    ])
    .await;
    let agent = fx.svc.create_agent(fx.repo.id).await.unwrap();
    let (log, _capturing) = Log::capture();
    let warned = |log: &Log| {
        log.lines("a model that is not a model name was left out of a turn's request")
            .iter()
            .filter(|line| line.contains("WARN"))
            .count()
    };
    for (stored, text, warns) in [
        ("--first flag", "one", 1),
        ("--first flag", "two", 1),
        ("--second flag", "three", 2),
    ] {
        fx.store
            .set_setting(
                crate::store::AGENT_DEFAULTS_KEY,
                &claude_defaults(stored, Effort::Low),
            )
            .await
            .unwrap();
        run_one_turn(&fx, &fx.svc, agent.id).await;
        assert_eq!(warned(&log), warns, "after the turn {text}");
    }
    assert!(log.lines("flag").is_empty(), "the value was logged");
}

#[tokio::test]
async fn existing_branch_is_branch_exists_and_leaves_nothing_behind() {
    let fx = fixture(vec![]).await;
    git(&fx.repo_dir, &["branch", "intent/taken"]);
    let err = fx
        .svc
        .create_agent_with(
            fx.repo.id,
            CreateAgentOptions {
                branch: Some("intent/taken".into()),
                intent_id: Some(IntentId::new()),
                system_prompt_append: Some("x".into()),
                base: None,
                program: AgentProgram::ClaudeCode,
                isolation: Isolation::Worktree,
                env: None,
                sandbox: None,
            },
        )
        .await
        .unwrap_err();
    assert!(matches!(err, ServiceError::Git(GitError::BranchExists(b)) if b == "intent/taken"));
    assert!(fx.store.list_agents(true).await.unwrap().is_empty());
    assert!(!fx
        .paths
        .repo_worktrees_dir(&fx.repo)
        .join("intent-taken")
        .exists());
}

#[tokio::test]
async fn a_plain_folder_is_added_as_it_is() {
    let fx = fixture(vec![]).await;
    // `notes/` is not a repository.
    let notes_dir = fx.tmp.path().join("notes");
    std::fs::create_dir(&notes_dir).unwrap();
    let notes = fx
        .svc
        .add_repo(&notes_dir, AddSourceControl::None)
        .await
        .unwrap();
    assert_eq!(notes.source_control, None);
    assert_eq!(notes.path, std::fs::canonicalize(&notes_dir).unwrap());
    assert_eq!(fx.store.get_repo(notes.id).await.unwrap(), Some(notes));

    // A folder inside a git repository that is not one of the
    // daemon's keeps its own path: no root is looked for above it.
    let other = fx.tmp.path().join("other-repo");
    std::fs::create_dir(&other).unwrap();
    git(&other, &["init", "-b", "main"]);
    let docs = other.join("docs");
    std::fs::create_dir(&docs).unwrap();
    let inside = fx
        .svc
        .add_repo(&docs, AddSourceControl::None)
        .await
        .unwrap();
    assert_eq!(
        (inside.path, inside.source_control),
        (std::fs::canonicalize(&docs).unwrap(), None)
    );

    let gone = fx
        .svc
        .add_repo(&fx.tmp.path().join("nowhere"), AddSourceControl::None)
        .await
        .unwrap_err();
    assert!(
        matches!(gone, ServiceError::Git(GitError::PathNotFound(_))),
        "{gone:?}"
    );
    let file = fx.tmp.path().join("a-file");
    std::fs::write(&file, "not a folder").unwrap();
    let err = fx
        .svc
        .add_repo(&file, AddSourceControl::None)
        .await
        .unwrap_err();
    assert!(
        matches!(err, ServiceError::Git(GitError::PathNotFound(_))),
        "{err:?}"
    );
}

#[tokio::test]
async fn a_new_git_repository_needs_an_empty_folder() {
    let fx = fixture(vec![]).await;
    let full = fx.tmp.path().join("full");
    std::fs::create_dir(&full).unwrap();
    std::fs::write(full.join("notes.txt"), "keep me").unwrap();
    let err = fx
        .svc
        .add_repo(&full, AddSourceControl::NewGit)
        .await
        .unwrap_err();
    assert!(
        matches!(err, ServiceError::Git(GitError::FolderNotEmpty(_))),
        "{err:?}"
    );
    assert_eq!(
        std::fs::read_to_string(full.join("notes.txt")).unwrap(),
        "keep me"
    );
    assert!(!full.join(".git").exists());

    // The same folder reached through `..` after a folder that does not
    // exist: nothing is made, not even the missing folder.
    let missing = fx.tmp.path().join("missing");
    let err = fx
        .svc
        .add_repo(&missing.join("..").join("full"), AddSourceControl::NewGit)
        .await
        .unwrap_err();
    assert!(
        matches!(err, ServiceError::Git(GitError::FolderNotEmpty(_))),
        "{err:?}"
    );
    assert!(!full.join(".git").exists());
    assert!(!missing.exists());
    assert_eq!(fx.store.list_repos().await.unwrap(), vec![fx.repo.clone()]);
}

#[tokio::test]
async fn a_plain_folder_may_not_overlap_another_repository() {
    let fx = fixture(vec![]).await;
    // x/ is a plain repository; every folder below exists.
    let x = fx.tmp.path().join("x");
    std::fs::create_dir_all(x.join("sub")).unwrap();
    fx.svc.add_repo(&x, AddSourceControl::None).await.unwrap();
    std::fs::create_dir_all(fx.paths.home.join("worktrees")).unwrap();
    std::fs::create_dir_all(fx.repo_dir.join("docs")).unwrap();
    let with_slash = PathBuf::from(format!("{}/", x.display()));

    let missing = fx.tmp.path().join("missing");
    #[allow(unused_mut)]
    let mut refused = vec![
        x.join("sub"),
        x.parent().unwrap().to_owned(),
        x.join("sub").join(".."),
        missing.join("..").join("x"),
        with_slash,
        fx.paths.home.clone(),
        fx.paths.home.join("worktrees"),
        fx.repo_dir.join("docs"),
    ];
    #[cfg(unix)]
    {
        let link_to_x = fx.tmp.path().join("link-to-x");
        std::os::unix::fs::symlink(&x, &link_to_x).unwrap();
        refused.push(link_to_x);
    }
    for path in refused {
        let err = fx
            .svc
            .add_repo(&path, AddSourceControl::None)
            .await
            .unwrap_err();
        assert!(
            matches!(
                err,
                ServiceError::RepoOverlaps | ServiceError::Store(StoreError::DuplicateRepoPath)
            ),
            "{path:?}: {err:?}"
        );
    }
    // Where the disk ignores letter case, the upper-cased path of x/
    // names the same folder, and that spelling is refused too.
    let upper = fx.tmp.path().join("X");
    if upper.is_dir() {
        let err = fx
            .svc
            .add_repo(&upper, AddSourceControl::None)
            .await
            .unwrap_err();
        assert!(
            matches!(
                err,
                ServiceError::RepoOverlaps | ServiceError::Store(StoreError::DuplicateRepoPath)
            ),
            "{err:?}"
        );
    }

    // A git repository may not lie inside the plain folder either, and a
    // new one there is refused before anything is made.
    let inner = x.join("inner");
    std::fs::create_dir(&inner).unwrap();
    git(&inner, &["init", "-b", "main"]);
    git(&inner, &["commit", "--allow-empty", "-m", "init"]);
    let err = fx
        .svc
        .add_repo(&inner, AddSourceControl::Git)
        .await
        .unwrap_err();
    assert!(matches!(err, ServiceError::RepoOverlaps), "{err:?}");
    let fresh = x.join("fresh");
    let err = fx
        .svc
        .add_repo(&fresh, AddSourceControl::NewGit)
        .await
        .unwrap_err();
    assert!(matches!(err, ServiceError::RepoOverlaps), "{err:?}");
    assert!(!fresh.exists());
    // Nor through `..` after a folder that does not exist: git never
    // runs in the plain folder.
    let err = fx
        .svc
        .add_repo(&missing.join("..").join("x"), AddSourceControl::NewGit)
        .await
        .unwrap_err();
    assert!(
        matches!(
            err,
            ServiceError::RepoOverlaps | ServiceError::Store(StoreError::DuplicateRepoPath)
        ),
        "{err:?}"
    );
    assert!(!x.join(".git").exists());
    assert!(!missing.exists());

    // A git repository inside another git repository is still added, as
    // before; neither may then become a plain folder.
    let nested = fx.repo_dir.join("nested");
    std::fs::create_dir(&nested).unwrap();
    git(&nested, &["init", "-b", "main"]);
    git(&nested, &["commit", "--allow-empty", "-m", "init"]);
    let nested = fx
        .svc
        .add_repo(&nested, AddSourceControl::Git)
        .await
        .unwrap();
    assert_eq!(nested.default_branch(), Some("main"));
    for id in [nested.id, fx.repo.id] {
        let err = fx.svc.set_source_control(id, false).await.unwrap_err();
        assert!(matches!(err, ServiceError::RepoOverlaps), "{err:?}");
        let kept = fx.store.get_repo(id).await.unwrap().unwrap();
        assert_eq!(kept.default_branch(), Some("main"));
    }
}

#[tokio::test]
async fn source_control_is_switched_only_with_no_open_agent() {
    let fx = fixture(vec![]).await;
    let agent = fx.svc.create_agent(fx.repo.id).await.unwrap();
    assert!(matches!(
        fx.svc.set_source_control(fx.repo.id, false).await,
        Err(ServiceError::RepoInUse)
    ));
    fx.svc.close_agent(agent.id).await.unwrap();
    let off = fx.svc.set_source_control(fx.repo.id, false).await.unwrap();
    assert_eq!(off.source_control, None);
    assert_eq!(fx.store.get_repo(fx.repo.id).await.unwrap(), Some(off));

    // An open agent holds the plain repository too.
    let in_place = fx.svc.create_agent(fx.repo.id).await.unwrap();
    assert!(in_place.works_in_place());
    assert!(matches!(
        fx.svc.set_source_control(fx.repo.id, true).await,
        Err(ServiceError::RepoInUse)
    ));
    fx.svc.close_agent(in_place.id).await.unwrap();
    let on = fx.svc.set_source_control(fx.repo.id, true).await.unwrap();
    assert_eq!(on.default_branch(), Some("main"));
    assert_eq!(fx.store.get_repo(fx.repo.id).await.unwrap(), Some(on));

    // The closed agent's worktree folder and branch are still there.
    assert!(agent.worktree_path.is_dir());
    assert!(branches(&fx).contains(agent.branch.as_ref().unwrap()));

    let err = fx
        .svc
        .set_source_control(RepoId::new(), true)
        .await
        .unwrap_err();
    assert!(matches!(err, ServiceError::RepoNotFound), "{err:?}");
}

#[tokio::test]
async fn a_folder_inside_a_git_repository_cannot_be_turned_into_one() {
    let fx = fixture(vec![]).await;
    // docs/ inside the fixture's repository, added as plain, is refused
    // by the overlap rule; so: a plain repository at other-repo/docs,
    // other-repo not added.
    let other = fx.tmp.path().join("other-repo");
    std::fs::create_dir(&other).unwrap();
    git(&other, &["init", "-b", "main"]);
    git(&other, &["commit", "--allow-empty", "-m", "init"]);
    let docs = other.join("docs");
    std::fs::create_dir(&docs).unwrap();
    let plain = fx
        .svc
        .add_repo(&docs, AddSourceControl::None)
        .await
        .unwrap();
    let err = fx.svc.set_source_control(plain.id, true).await.unwrap_err();
    assert!(
        matches!(err, ServiceError::Git(GitError::NotRepoRoot)),
        "{err:?}"
    );
    assert_eq!(fx.store.get_repo(plain.id).await.unwrap(), Some(plain));

    // A folder in no git repository at all is not one either.
    let loose = fx.tmp.path().join("loose");
    std::fs::create_dir(&loose).unwrap();
    let loose = fx
        .svc
        .add_repo(&loose, AddSourceControl::None)
        .await
        .unwrap();
    let err = fx.svc.set_source_control(loose.id, true).await.unwrap_err();
    assert!(
        matches!(err, ServiceError::Git(GitError::NotAGitRepo)),
        "{err:?}"
    );
}

/// An intent of `repo_id` in `state`, made by Feedback when `feedback`.
fn intent_in(repo_id: RepoId, slug: &str, state: IntentState, feedback: bool) -> Intent {
    let now = Utc::now();
    Intent {
        id: IntentId::new(),
        repo_id,
        slug: slug.into(),
        state,
        phase: Phase::Review,
        seed: Seed {
            source: SeedSource::Text,
            text: "seed".into(),
            kind: None,
        },
        content: Content {
            title: slug.into(),
            kind: IntentKind::Bug,
            current_behavior: String::new(),
            questions: vec![],
            preconditions: vec![],
            criteria: vec![],
            stories: vec![],
            depends_on: vec![],
        },
        agent_id: None,
        created_at: now,
        updated_at: now,
        queued_at: None,
        sent_at: None,
        resolved_at: None,
        last_start_error: None,
        base_branch: feedback.then(|| format!("feedback/{slug}")),
        origin: feedback.then(|| {
            FeedbackOrigin {
                folder: format!("docs/issues/{slug}"),
                branch: format!("feedback/{slug}"),
                commit: "0".repeat(40),
                idea: None,
            }
            .into()
        }),
        program: None,
    }
}

async fn insert_intent(store: &Store, intent: &Intent) {
    let first = IntentVersion {
        intent_id: intent.id,
        version: 1,
        author: VersionAuthor::Seed,
        content: intent.content.clone(),
        at: intent.created_at,
    };
    store.insert_intent(intent, &first).await.unwrap();
}

#[tokio::test]
async fn source_control_stays_on_while_a_feedback_intent_is_unresolved() {
    let fx = fixture(vec![]).await;
    // An intent the user wrote does not hold it; one Feedback made does.
    let own = intent_in(fx.repo.id, "own", IntentState::Queued, false);
    insert_intent(&fx.store, &own).await;
    let mut fed = intent_in(fx.repo.id, "fed", IntentState::Complete, true);
    insert_intent(&fx.store, &fed).await;
    assert!(matches!(
        fx.svc.set_source_control(fx.repo.id, false).await,
        Err(ServiceError::FeedbackIntentsOpen)
    ));
    assert!(!fx
        .store
        .get_repo(fx.repo.id)
        .await
        .unwrap()
        .unwrap()
        .is_plain());

    fed.state = IntentState::Resolved;
    fed.resolved_at = Some(Utc::now());
    fx.store.save_intent(&fed).await.unwrap();
    let off = fx.svc.set_source_control(fx.repo.id, false).await.unwrap();
    assert_eq!(off.source_control, None);
}

#[tokio::test]
async fn an_intent_from_a_record_does_not_hold_source_control_on() {
    use smithagents_core::intent::IntentOrigin;
    use smithagents_core::plugin::RecordRef;

    let fx = fixture(vec![]).await;
    // Nothing of a record is on a branch of the repository.
    let mut from_record = intent_in(fx.repo.id, "record", IntentState::Complete, false);
    from_record.origin = Some(IntentOrigin::Record(RecordRef {
        plugin_id: "github".into(),
        resource: "issue".into(),
        id: "github.com/octo/alpha#7".into(),
    }));
    insert_intent(&fx.store, &from_record).await;

    let off = fx.svc.set_source_control(fx.repo.id, false).await.unwrap();

    assert_eq!(off.source_control, None);
    assert!(fx
        .store
        .get_repo(fx.repo.id)
        .await
        .unwrap()
        .unwrap()
        .is_plain());
}

#[test]
fn the_refusals_of_adding_and_switching_have_codes_of_their_own() {
    use StatusCode as S;
    let code = |e: ServiceError| e.status_and_code();
    let git = |e: GitError| ServiceError::Git(e).status_and_code();
    assert_eq!(code(ServiceError::RepoInUse), (S::CONFLICT, "repo_in_use"));
    assert_eq!(
        code(ServiceError::RepoOverlaps),
        (S::CONFLICT, "repo_overlaps")
    );
    assert_eq!(
        code(ServiceError::FeedbackIntentsOpen),
        (S::CONFLICT, "repo_has_feedback_intents")
    );
    assert_eq!(
        git(GitError::NotInstalled),
        (S::BAD_REQUEST, "git_not_installed")
    );
    assert_eq!(
        git(GitError::IdentityMissing),
        (S::BAD_REQUEST, "git_identity_missing")
    );
    assert_eq!(
        git(GitError::FolderNotEmpty("/src/full".into())),
        (S::CONFLICT, "folder_not_empty")
    );
    assert_eq!(
        git(GitError::NotRepoRoot),
        (S::BAD_REQUEST, "not_repo_root")
    );
}

/// The local branches of the fixture's repository, sorted.
fn branches(fx: &Fx) -> Vec<String> {
    git(
        &fx.repo_dir,
        &["for-each-ref", "--format=%(refname:short)", "refs/heads"],
    )
    .lines()
    .map(str::to_owned)
    .collect()
}

#[tokio::test]
async fn an_agent_that_cannot_be_saved_leaves_no_worktree_and_no_branch() {
    let fx = fixture(vec![]).await;
    let opts = || CreateAgentOptions {
        branch: Some("intent/unsaved".into()),
        intent_id: Some(IntentId::new()),
        system_prompt_append: Some("x".into()),
        base: None,
        program: AgentProgram::ClaudeCode,
        isolation: Isolation::Worktree,
        env: None,
        sandbox: None,
    };
    fx.store.refuse_new_agents(true).await;

    // A branch that was asked for, and one the daemon names itself.
    let err = fx
        .svc
        .create_agent_with(fx.repo.id, opts())
        .await
        .unwrap_err();
    assert!(matches!(err, ServiceError::Store(_)), "{err:?}");
    let err = fx.svc.create_agent(fx.repo.id).await.unwrap_err();
    assert!(matches!(err, ServiceError::Store(_)), "{err:?}");

    assert_eq!(
        branches(&fx),
        ["main"],
        "only the user's own branch is left"
    );
    let worktrees = git(&fx.repo_dir, &["worktree", "list", "--porcelain"]);
    assert_eq!(worktrees.matches("worktree ").count(), 1, "{worktrees}");
    let folder = fx.paths.repo_worktrees_dir(&fx.repo);
    assert!(!folder.join("intent-unsaved").exists());
    assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 0);
    assert!(fx.store.list_agents(true).await.unwrap().is_empty());

    // So the same branch is free for the next try.
    fx.store.refuse_new_agents(false).await;
    let agent = fx.svc.create_agent_with(fx.repo.id, opts()).await.unwrap();
    assert_eq!(agent.branch.as_deref(), Some("intent/unsaved"));
    assert_eq!(branches(&fx), ["intent/unsaved", "main"]);
}

#[tokio::test]
async fn an_unsaved_agents_branch_is_kept_once_it_holds_work() {
    // Only a branch with nothing of its own is deleted: one that moved
    // on has commits nothing else may hold.
    let fx = fixture(vec![]).await;
    git(&fx.repo_dir, &["branch", "moved-on"]);
    git(&fx.repo_dir, &["checkout", "-q", "moved-on"]);
    git(&fx.repo_dir, &["commit", "--allow-empty", "-m", "work"]);
    git(&fx.repo_dir, &["checkout", "-q", "main"]);

    let made_from = |branch: &'static str, base: &'static str| {
        let repo = fx.repo_dir.clone();
        async move {
            git::delete_branch_made_from(&repo, branch, base)
                .await
                .unwrap()
        }
    };

    assert!(!made_from("moved-on", "main").await, "it has a commit");
    assert!(!made_from("moved-on", "no-such-base").await, "no base");
    assert!(!made_from("no-such-branch", "main").await, "no branch");
    assert_eq!(branches(&fx), ["main", "moved-on"]);

    git(&fx.repo_dir, &["branch", "untouched"]);
    assert!(made_from("untouched", "refs/heads/main").await);
    assert_eq!(branches(&fx), ["main", "moved-on"]);

    // The base gaining a commit since does not make the branch's own:
    // everything on it is still on the base.
    git(&fx.repo_dir, &["branch", "left-behind"]);
    git(&fx.repo_dir, &["commit", "--allow-empty", "-m", "later"]);
    assert!(made_from("left-behind", "main").await);
    assert_eq!(branches(&fx), ["main", "moved-on"]);
}

#[test]
fn a_taken_worktree_folder_is_a_conflict_like_a_taken_branch() {
    let taken = |e: GitError| ServiceError::Git(e).status_and_code();
    assert_eq!(
        taken(GitError::WorktreeExists("/home/worktrees/app/a-b".into())),
        (StatusCode::CONFLICT, "worktree_exists")
    );
    assert_eq!(
        taken(GitError::BranchExists("a/b".into())),
        (StatusCode::CONFLICT, "branch_exists")
    );
}

#[tokio::test]
async fn two_repositories_with_the_same_folder_name_keep_their_worktrees_apart() {
    let fx = fixture(vec![]).await;
    // A second repository whose folder is also called `my-repo`.
    let other_dir = fx.tmp.path().join("elsewhere").join("my-repo");
    std::fs::create_dir_all(&other_dir).unwrap();
    git(&other_dir, &["init", "-b", "main"]);
    git(&other_dir, &["commit", "--allow-empty", "-m", "init"]);
    let other = fx
        .svc
        .add_repo(&other_dir, AddSourceControl::Git)
        .await
        .unwrap();
    let on = |branch: &str| CreateAgentOptions {
        branch: Some(branch.into()),
        ..CreateAgentOptions::default()
    };

    let first = fx
        .svc
        .create_agent_with(fx.repo.id, on("intent/same"))
        .await
        .unwrap();
    let second = fx
        .svc
        .create_agent_with(other.id, on("intent/same"))
        .await
        .unwrap();

    assert_eq!(first.branch.as_deref(), Some("intent/same"));
    assert_eq!(second.branch.as_deref(), Some("intent/same"));
    assert_ne!(first.worktree_path, second.worktree_path);
    for (agent, repo_dir) in [(&first, &fx.repo_dir), (&second, &other_dir)] {
        assert_eq!(
            git(&agent.worktree_path, &["rev-parse", "--abbrev-ref", "HEAD"]),
            "intent/same"
        );
        // The worktree belongs to its own repository.
        let listed = git(repo_dir, &["worktree", "list", "--porcelain"]);
        assert_eq!(listed.matches("worktree ").count(), 2, "{listed}");
    }
}

#[tokio::test]
async fn an_agent_can_start_from_another_branch() {
    let fx = fixture(vec![]).await;
    let main_tip = git(&fx.repo_dir, &["rev-parse", "main"]);
    git(&fx.repo_dir, &["switch", "-c", "feedback/x"]);
    let folder = fx.repo_dir.join("docs/issues/x");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("issue.md"), "# Fix the zoom\n").unwrap();
    git(&fx.repo_dir, &["add", "--", "docs/issues/x/issue.md"]);
    git(
        &fx.repo_dir,
        &["commit", "-m", "docs(issues): Fix the zoom"],
    );
    git(&fx.repo_dir, &["switch", "main"]);
    // A tag of the same name on `main`: the base is read as a local branch.
    git(&fx.repo_dir, &["tag", "feedback/x", "main"]);

    let agent = fx
        .svc
        .create_agent_with(
            fx.repo.id,
            CreateAgentOptions {
                base: Some("feedback/x".into()),
                branch: Some("intent/y".into()),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(agent.branch.as_deref(), Some("intent/y"));
    assert!(agent.worktree_path.join("docs/issues/x/issue.md").is_file());
    // Succeeds only when the base is an ancestor of the agent's branch.
    git(
        &fx.repo_dir,
        &[
            "merge-base",
            "--is-ancestor",
            "refs/heads/feedback/x",
            "intent/y",
        ],
    );
    assert_eq!(
        git(&fx.repo_dir, &["rev-parse", "--abbrev-ref", "HEAD"]),
        "main"
    );

    // Without a base the agent starts from the default branch.
    let plain = fx.svc.create_agent(fx.repo.id).await.unwrap();
    assert!(!plain.worktree_path.join("docs/issues/x").exists());
    assert_eq!(
        git(
            &fx.repo_dir,
            &["rev-parse", plain.branch.as_deref().unwrap()]
        ),
        main_tip
    );
}

#[tokio::test]
async fn send_message_persists_and_streams_reply() {
    let fx = fixture(vec![vec![
        started("s1"),
        text("Hello"),
        text(", world"),
        completed("s1", Some("Hello, world")),
    ]])
    .await;
    let agent = fx.svc.create_agent(fx.repo.id).await.unwrap();
    let mut rx = fx.live();
    let mut drx = fx.deltas(agent.id);

    let user = fx.svc.send_message(agent.id, "hi".into()).await.unwrap();
    assert_eq!(
        (user.role, user.text.as_str(), user.seq),
        (Role::User, "hi", 1)
    );
    assert_eq!(user.agent_id, agent.id);

    let events = until_turn_ends(&mut rx, agent.id).await;
    assert_eq!(
        describe_all(&events),
        [
            "User: hi",
            "state Working",
            "Assistant: Hello, world",
            "state Done",
        ]
    );
    let mut deltas = Vec::new();
    while let Ok(d) = drx.try_recv() {
        assert_eq!(d.message_id, user.id);
        deltas.push(d.text);
    }
    assert_eq!(deltas, ["Hello", ", world"]);
    assert!(matches!(&events[0], EventKind::MessageAppended(m) if *m == user));
    assert_eq!(
        fx.messages(agent.id).await,
        [
            (Role::User, "hi".to_string()),
            (Role::Assistant, "Hello, world".to_string())
        ]
    );
    let stored = fx.agent(agent.id).await;
    assert_eq!(stored.state, AgentState::Done);
    assert_eq!(stored.harness_session_id.as_deref(), Some("s1"));
    let reqs = fx.harness.requests();
    assert_eq!(reqs.len(), 1);
    assert_eq!(reqs[0].prompt, "hi");
    assert_eq!(reqs[0].cwd, agent.worktree_path);
    assert_eq!(reqs[0].resume_session_id, None);
    assert_eq!(fx.svc.running_agent_count(), 0);
}

#[tokio::test]
async fn second_send_while_running_is_turn_in_progress() {
    let harness = FakeHarness::scripted(vec![vec![
        started("s1"),
        text("slow"),
        completed("s1", None),
    ]])
    .with_delay(Duration::from_millis(100));
    let fx = fixture_with(harness, NEVER_QUIET).await;
    let agent = fx.svc.create_agent(fx.repo.id).await.unwrap();
    let mut rx = fx.live();

    assert!(!fx.svc.turn_in_flight(agent.id));
    fx.svc.send_message(agent.id, "first".into()).await.unwrap();
    assert_eq!(fx.svc.running_agent_count(), 1);
    // In flight from the moment the message is accepted.
    assert!(fx.svc.turn_in_flight(agent.id));
    let err = fx
        .svc
        .send_message(agent.id, "second".into())
        .await
        .unwrap_err();
    assert!(matches!(err, ServiceError::TurnInProgress), "{err:?}");

    until_turn_ends(&mut rx, agent.id).await;
    assert_eq!(fx.harness.requests().len(), 1);
    assert_eq!(
        fx.messages(agent.id).await,
        [
            (Role::User, "first".to_string()),
            (Role::Assistant, "slow".to_string())
        ]
    );
    assert_eq!(fx.svc.running_agent_count(), 0);
    assert!(!fx.svc.turn_in_flight(agent.id));
}

// Decision 182 (e): a message to an agent held for a change of its
// program's sign-in folder, or for its delivery, is refused as for a turn
// in flight (409 `turn_in_progress`; a delivery with its own sentence), keeps
// nothing and runs nothing; the next message once the slot is free runs.
#[tokio::test]
async fn a_message_during_a_sign_in_change_or_a_delivery_is_refused_turn_in_progress() {
    let fx = fixture(vec![a_turn()]).await;
    let agent = fx.svc.create_agent(fx.repo.id).await.unwrap();
    for (slot, refused) in [
        (Slot::SignInChange, ServiceError::TurnInProgress),
        (Slot::Delivering, ServiceError::DeliveryInProgress),
        (Slot::Cleaning, ServiceError::SandboxCleaning),
    ] {
        let held = fx.svc.reserve(agent.id, slot).unwrap();
        let err = fx
            .svc
            .send_message(agent.id, "hi".into())
            .await
            .unwrap_err();
        assert_eq!(err.to_string(), refused.to_string(), "{slot:?}");
        assert_eq!(
            err.status_and_code(),
            (StatusCode::CONFLICT, "turn_in_progress"),
            "{slot:?}"
        );
        assert!(fx.messages(agent.id).await.is_empty(), "{slot:?}");
        assert!(!fx.svc.turn_in_flight(agent.id), "{slot:?}: no turn counts");
        drop(held);
    }
    assert!(fx.harness.requests().is_empty());
    let mut rx = fx.live();
    fx.svc.send_message(agent.id, "hi".into()).await.unwrap();
    until_turn_ends(&mut rx, agent.id).await;
    assert_eq!(fx.harness.requests().len(), 1);
}

// A clearing up of a sandbox after a turn takes the agent when it is free, and
// waits for a turn, another clearing up, a sign-in change, a delivery or a
// close.
#[tokio::test]
async fn a_clearing_up_takes_a_free_agent_and_waits_for_a_held_one() {
    use super::sandboxes::CleaningSlot;
    let fx = fixture(vec![]).await;
    let agent = fx.svc.create_agent(fx.repo.id).await.unwrap();
    for slot in [
        Slot::Turn,
        Slot::Closing,
        Slot::Cleaning,
        Slot::SignInChange,
        Slot::Delivering,
    ] {
        let held = fx.svc.reserve(agent.id, slot).unwrap();
        let answer = match fx.svc.slot_for_cleaning(agent.id) {
            CleaningSlot::Taken(_) => "taken",
            CleaningSlot::Held => "wait more",
        };
        assert_eq!(answer, "wait more", "{slot:?}");
        drop(held);
    }
    let taken = fx.svc.slot_for_cleaning(agent.id);
    assert!(matches!(taken, CleaningSlot::Taken(_)));
    // While it is taken, the agent is held for nothing else.
    assert!(matches!(
        fx.svc.reserve(agent.id, Slot::Turn),
        Err(ServiceError::SandboxCleaning)
    ));
    assert!(!fx.svc.turn_in_flight(agent.id), "no turn counts");
    assert_eq!(fx.svc.running_agent_count(), 0);
    drop(taken);
    assert!(fx.svc.reserve(agent.id, Slot::Turn).is_ok());
}

/// Tells that a turn of agent `id` ended: the event the close of a failed
/// start's agent waits for.
async fn tell_a_turn_ended(fx: &Fx, id: AgentId) {
    fx.bus.publish(EventKind::AgentUpdated(fx.agent(id).await));
}

// The close of the agent of a failed start waits for a sandbox's clearing up
// of the agent as it waits for a turn: it neither gives up nor reports an
// error, and it closes the agent once the clearing up is over.
#[tokio::test]
async fn the_close_after_a_turn_waits_for_a_sandbox_s_clearing_up() {
    let fx = fixture(vec![]).await;
    let agent = fx.svc.create_agent(fx.repo.id).await.unwrap();
    let held = fx.svc.reserve(agent.id, Slot::Cleaning).unwrap();
    let waiting = tokio::spawn(crate::intents::close_after_turn(
        fx.svc.clone(),
        agent.id,
        fx.live(),
        fx.tasks.child_token(),
    ));
    // A turn's end is told; the close is tried and refused for the clearing up.
    tell_a_turn_ended(&fx, agent.id).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(
        !waiting.is_finished(),
        "the close gave up on the clearing up"
    );
    assert!(fx.agent(agent.id).await.closed_at.is_none());
    drop(held);
    tell_a_turn_ended(&fx, agent.id).await;
    let done = tokio::time::timeout(TURN_TIMEOUT, waiting).await;
    assert!(done.is_ok(), "the close never came");
    assert!(fx.agent(agent.id).await.closed_at.is_some());
}

// The close of a failed start's agent, refused for a clearing up, is left to
// the background, which closes the agent when the clearing up is over.
#[tokio::test]
async fn a_failed_start_s_agent_held_by_a_clearing_up_is_closed_in_the_background() {
    use crate::intents::{IntentService, IntentServiceConfig};
    let fx = fixture(vec![]).await;
    let agent = fx.svc.create_agent(fx.repo.id).await.unwrap();
    let intents = IntentService::new(IntentServiceConfig {
        store: fx.store.clone(),
        bus: fx.bus.clone(),
        harness: Arc::new(fx.harness.clone()),
        agents: fx.svc.clone(),
        paths: fx.paths.clone(),
        kicker: None,
        tasks: fx.tasks.clone(),
    });
    let held = fx.svc.reserve(agent.id, Slot::Cleaning).unwrap();
    intents.discard_agent(agent.id).await;
    assert!(fx.agent(agent.id).await.closed_at.is_none());
    drop(held);
    let closed = tokio::time::timeout(TURN_TIMEOUT, async {
        while fx.agent(agent.id).await.closed_at.is_none() {
            tell_a_turn_ended(&fx, agent.id).await;
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await;
    assert!(closed.is_ok(), "the agent was never closed");
}

#[tokio::test]
async fn session_id_is_saved_and_reused_on_next_turn() {
    let fx = fixture(vec![
        vec![started("s1"), text("one"), completed("s1", Some("one"))],
        // No deltas: the reply falls back to the result text.
        vec![completed("s1", Some("two"))],
    ])
    .await;
    let agent = fx.svc.create_agent(fx.repo.id).await.unwrap();
    let mut rx = fx.live();

    fx.svc.send_message(agent.id, "a".into()).await.unwrap();
    until_turn_ends(&mut rx, agent.id).await;
    assert_eq!(
        fx.agent(agent.id).await.harness_session_id.as_deref(),
        Some("s1")
    );
    fx.svc.send_message(agent.id, "b".into()).await.unwrap();
    until_turn_ends(&mut rx, agent.id).await;

    let reqs = fx.harness.requests();
    assert_eq!(reqs.len(), 2);
    assert_eq!(reqs[0].resume_session_id, None);
    assert_eq!(reqs[1].resume_session_id.as_deref(), Some("s1"));
    assert_eq!(
        fx.messages(agent.id).await.last().unwrap(),
        &(Role::Assistant, "two".to_string())
    );
}

#[tokio::test]
async fn harness_failure_marks_agent_dead_and_keeps_session_id() {
    let fx = fixture(vec![vec![started("s1"), text("partial"), failed("boom")]]).await;
    let agent = fx.svc.create_agent(fx.repo.id).await.unwrap();
    let mut rx = fx.live();
    let mut drx = fx.deltas(agent.id);

    fx.svc.send_message(agent.id, "go".into()).await.unwrap();
    let events = until_turn_ends(&mut rx, agent.id).await;
    assert_eq!(
        describe_all(&events),
        [
            "User: go",
            "state Working",
            "Assistant: partial",
            "Assistant: Agent process failed: boom",
            "state Dead",
        ]
    );
    assert_eq!(drx.try_recv().unwrap().text, "partial");
    let stored = fx.agent(agent.id).await;
    assert_eq!(stored.state, AgentState::Dead);
    assert_eq!(stored.harness_session_id.as_deref(), Some("s1"));
    assert_eq!(fx.messages(agent.id).await.len(), 3);
    assert_eq!(fx.svc.running_agent_count(), 0);
}

#[tokio::test]
async fn stream_end_without_completion_marks_agent_dead() {
    let fx = fixture(vec![vec![started("s1"), text("half")]]).await;
    let agent = fx.svc.create_agent(fx.repo.id).await.unwrap();
    let mut rx = fx.live();

    fx.svc.send_message(agent.id, "go".into()).await.unwrap();
    until_turn_ends(&mut rx, agent.id).await;
    let stored = fx.agent(agent.id).await;
    assert_eq!(stored.state, AgentState::Dead);
    assert_eq!(stored.harness_session_id.as_deref(), Some("s1"));
    assert_eq!(
        fx.messages(agent.id).await,
        [
            (Role::User, "go".to_string()),
            (Role::Assistant, "half".to_string()),
            (
                Role::Assistant,
                "Agent process failed: stream ended before the turn completed".to_string()
            ),
        ]
    );
}

#[tokio::test]
async fn error_result_marks_agent_dead() {
    let fx = fixture(vec![vec![
        started("s1"),
        HarnessEvent::TurnCompleted {
            session_id: "s1".into(),
            is_error: true,
            result_text: Some("Credit balance is too low".into()),
        },
    ]])
    .await;
    let agent = fx.svc.create_agent(fx.repo.id).await.unwrap();
    let mut rx = fx.live();

    fx.svc.send_message(agent.id, "go".into()).await.unwrap();
    until_turn_ends(&mut rx, agent.id).await;
    let stored = fx.agent(agent.id).await;
    assert_eq!(stored.state, AgentState::Dead);
    assert_eq!(stored.harness_session_id.as_deref(), Some("s1"));
    assert_eq!(
        fx.messages(agent.id).await.last().unwrap(),
        &(
            Role::Assistant,
            "Agent process failed: Credit balance is too low".to_string()
        )
    );
}

#[tokio::test]
async fn failure_after_completed_reply_marks_agent_dead() {
    // What the Claude harness emits when the CLI prints a result, then exits non-zero.
    let fx = fixture(vec![vec![
        started("s1"),
        text("hi"),
        completed("s1", Some("hi")),
        failed("claude exited with exit status: 3"),
    ]])
    .await;
    let agent = fx.svc.create_agent(fx.repo.id).await.unwrap();
    let mut rx = fx.live();

    fx.svc.send_message(agent.id, "go".into()).await.unwrap();
    let events = until_turn_ends(&mut rx, agent.id).await;
    assert_eq!(
        describe_all(&events),
        [
            "User: go",
            "state Working",
            "Assistant: hi",
            "Assistant: Agent process failed: claude exited with exit status: 3",
            "state Dead",
        ]
    );
    assert_eq!(
        fx.agent(agent.id).await.harness_session_id.as_deref(),
        Some("s1")
    );
}

#[tokio::test]
async fn dead_agent_can_be_messaged_again_and_resumes() {
    let fx = fixture(vec![
        vec![started("s1"), failed("crashed")],
        vec![started("s1"), text("back"), completed("s1", Some("back"))],
    ])
    .await;
    let agent = fx.svc.create_agent(fx.repo.id).await.unwrap();
    let mut rx = fx.live();

    fx.svc.send_message(agent.id, "one".into()).await.unwrap();
    until_turn_ends(&mut rx, agent.id).await;
    assert_eq!(fx.agent(agent.id).await.state, AgentState::Dead);

    fx.svc.send_message(agent.id, "two".into()).await.unwrap();
    let events = until_turn_ends(&mut rx, agent.id).await;
    assert_eq!(
        describe_all(&events),
        [
            "User: two",
            "state Working",
            "Assistant: back",
            "state Done"
        ]
    );
    assert_eq!(fx.agent(agent.id).await.state, AgentState::Done);
    assert_eq!(
        fx.harness.requests()[1].resume_session_id.as_deref(),
        Some("s1")
    );
}

#[tokio::test]
async fn silent_turn_becomes_quiet_then_working_on_next_event() {
    // Every event arrives 400ms after the previous one; quiet after 50ms.
    let harness = FakeHarness::scripted(vec![vec![text("hello"), completed("s1", None)]])
        .with_delay(Duration::from_millis(400));
    let fx = fixture_with(harness, Duration::from_millis(50)).await;
    let agent = fx.svc.create_agent(fx.repo.id).await.unwrap();
    let mut rx = fx.live();

    fx.svc.send_message(agent.id, "hi".into()).await.unwrap();
    let mut events = recv_until(&mut rx, |k| is_state(k, AgentState::Quiet)).await;
    assert_eq!(fx.agent(agent.id).await.state, AgentState::Quiet);
    assert_eq!(fx.svc.running_agent_count(), 1);

    events.extend(until_turn_ends(&mut rx, agent.id).await);
    assert_eq!(
        describe_all(&events),
        [
            "User: hi",
            "state Working",
            "state Quiet",
            "state Working",
            "state Quiet",
            "state Working",
            "Assistant: hello",
            "state Done",
        ]
    );
    assert_eq!(fx.svc.running_agent_count(), 0);
}

#[tokio::test]
async fn closed_agent_rejects_messages() {
    let fx = fixture(vec![vec![completed("s1", Some("never"))]]).await;
    let agent = fx.svc.create_agent(fx.repo.id).await.unwrap();
    fx.svc.close_agent(agent.id).await.unwrap();

    let err = fx
        .svc
        .send_message(agent.id, "hello?".into())
        .await
        .unwrap_err();
    assert!(matches!(err, ServiceError::AgentClosed), "{err:?}");
    let err = fx.svc.close_agent(agent.id).await.unwrap_err();
    assert!(matches!(err, ServiceError::AgentClosed), "{err:?}");
    assert!(fx.messages(agent.id).await.is_empty());
    assert!(fx.harness.requests().is_empty());
    assert_eq!(fx.svc.running_agent_count(), 0);
}

#[tokio::test]
async fn close_while_turn_running_is_turn_in_progress() {
    let harness = FakeHarness::scripted(vec![vec![started("s1"), completed("s1", Some("ok"))]])
        .with_delay(Duration::from_millis(100));
    let fx = fixture_with(harness, NEVER_QUIET).await;
    let agent = fx.svc.create_agent(fx.repo.id).await.unwrap();
    let mut rx = fx.live();

    fx.svc.send_message(agent.id, "go".into()).await.unwrap();
    let err = fx.svc.close_agent(agent.id).await.unwrap_err();
    assert!(matches!(err, ServiceError::TurnInProgress), "{err:?}");
    assert!(fx.agent(agent.id).await.closed_at.is_none());

    until_turn_ends(&mut rx, agent.id).await;
    fx.svc.close_agent(agent.id).await.unwrap();
    assert!(fx.agent(agent.id).await.closed_at.is_some());
}

#[tokio::test]
async fn concurrent_creates_get_distinct_names_and_colors() {
    let fx = fixture(vec![]).await;
    let (a, b, c) = tokio::join!(
        fx.svc.create_agent(fx.repo.id),
        fx.svc.create_agent(fx.repo.id),
        fx.svc.create_agent(fx.repo.id),
    );
    let agents = [a.unwrap(), b.unwrap(), c.unwrap()];
    let mut names: Vec<_> = agents.iter().map(|a| a.name.as_str()).collect();
    names.sort_unstable();
    assert_eq!(names, ["Earth", "Mercury", "Venus"]);
    for (i, x) in agents.iter().enumerate() {
        for y in &agents[i + 1..] {
            assert_ne!(x.color, y.color);
        }
    }
}

#[tokio::test]
async fn tool_use_appends_tool_message() {
    let fx = fixture(vec![vec![
        started("s1"),
        HarnessEvent::ToolUse {
            name: "Bash".into(),
            summary: "ls -la".into(),
        },
        text("listed"),
        completed("s1", Some("listed")),
    ]])
    .await;
    let agent = fx.svc.create_agent(fx.repo.id).await.unwrap();
    let mut rx = fx.live();

    fx.svc.send_message(agent.id, "ls".into()).await.unwrap();
    let events = until_turn_ends(&mut rx, agent.id).await;
    assert!(describe_all(&events).contains(&"Tool: Bash: ls -la".to_string()));
    assert_eq!(
        fx.messages(agent.id).await,
        [
            (Role::User, "ls".to_string()),
            (Role::Tool, "Bash: ls -la".to_string()),
            (Role::Assistant, "listed".to_string()),
        ]
    );
}

fn block() -> HarnessEvent {
    HarnessEvent::TextBlockStarted
}

fn tool(name: &str, summary: &str) -> HarnessEvent {
    HarnessEvent::ToolUse {
        name: name.into(),
        summary: summary.into(),
    }
}

#[tokio::test]
async fn text_around_a_tool_call_is_saved_in_order() {
    let fx = fixture(vec![vec![
        started("s1"),
        block(),
        text("I'll check."),
        tool("Bash", "ls"),
        block(),
        text("Done."),
        completed("s1", Some("Done.")),
    ]])
    .await;
    let agent = fx.svc.create_agent(fx.repo.id).await.unwrap();
    let mut rx = fx.live();

    fx.svc.send_message(agent.id, "go".into()).await.unwrap();
    let events = until_turn_ends(&mut rx, agent.id).await;
    assert_eq!(
        describe_all(&events),
        [
            "User: go",
            "state Working",
            "Assistant: I'll check.",
            "Tool: Bash: ls",
            "Assistant: Done.",
            "state Done",
        ]
    );
    assert_eq!(
        fx.messages(agent.id).await,
        [
            (Role::User, "go".to_string()),
            (Role::Assistant, "I'll check.".to_string()),
            (Role::Tool, "Bash: ls".to_string()),
            (Role::Assistant, "Done.".to_string()),
        ]
    );
}

#[tokio::test]
async fn separate_text_blocks_are_saved_as_paragraphs() {
    let fx = fixture(vec![vec![
        started("s1"),
        block(),
        text("One"),
        text(" more."),
        block(),
        text("Two."),
        completed("s1", Some("Two.")),
    ]])
    .await;
    let agent = fx.svc.create_agent(fx.repo.id).await.unwrap();
    let mut rx = fx.live();
    let mut drx = fx.deltas(agent.id);

    fx.svc.send_message(agent.id, "go".into()).await.unwrap();
    let events = until_turn_ends(&mut rx, agent.id).await;
    // Live deltas are passed on as they came, a new block's after its blank line.
    assert_eq!(
        describe_all(&events),
        [
            "User: go",
            "state Working",
            "Assistant: One more.\n\nTwo.",
            "state Done",
        ]
    );
    let mut deltas = Vec::new();
    while let Ok(d) = drx.try_recv() {
        deltas.push(d.text);
    }
    assert_eq!(deltas, ["One", " more.", "\n\nTwo."]);
}

#[tokio::test]
async fn a_reply_s_next_text_block_streams_with_its_blank_line() {
    let fx = fixture(vec![vec![
        started("s1"),
        text("One."),
        block(),
        text("Two."),
        completed("s1", Some("Two.")),
    ]])
    .await;
    let agent = fx.svc.create_agent(fx.repo.id).await.unwrap();
    let mut rx = fx.live();
    let mut drx = fx.deltas(agent.id);

    fx.svc.send_message(agent.id, "go".into()).await.unwrap();
    until_turn_ends(&mut rx, agent.id).await;
    let mut streamed = String::new();
    while let Ok(d) = drx.try_recv() {
        streamed.push_str(&d.text);
    }
    let stored = fx.messages(agent.id).await;
    assert_eq!(stored[1], (Role::Assistant, "One.\n\nTwo.".to_string()));
    assert_eq!(
        streamed, stored[1].1,
        "the streamed reply differs from the stored one"
    );
}

#[tokio::test]
async fn result_text_is_not_saved_again_after_streamed_text() {
    // The result repeats the last text; it was already saved before the tool.
    let fx = fixture(vec![vec![
        started("s1"),
        text("Checking."),
        tool("Read", "a.txt"),
        completed("s1", Some("Checking.")),
    ]])
    .await;
    let agent = fx.svc.create_agent(fx.repo.id).await.unwrap();
    let mut rx = fx.live();

    fx.svc.send_message(agent.id, "go".into()).await.unwrap();
    until_turn_ends(&mut rx, agent.id).await;
    assert_eq!(
        fx.messages(agent.id).await,
        [
            (Role::User, "go".to_string()),
            (Role::Assistant, "Checking.".to_string()),
            (Role::Tool, "Read: a.txt".to_string()),
        ]
    );
}

#[tokio::test]
async fn turn_without_any_text_saves_no_assistant_message() {
    let fx = fixture(vec![vec![started("s1"), block(), completed("s1", None)]]).await;
    let agent = fx.svc.create_agent(fx.repo.id).await.unwrap();
    let mut rx = fx.live();

    fx.svc.send_message(agent.id, "go".into()).await.unwrap();
    let events = until_turn_ends(&mut rx, agent.id).await;
    assert_eq!(
        describe_all(&events),
        ["User: go", "state Working", "state Done"]
    );
    assert_eq!(
        fx.messages(agent.id).await,
        [(Role::User, "go".to_string())]
    );
    assert_eq!(fx.agent(agent.id).await.state, AgentState::Done);
}

#[tokio::test]
async fn failure_after_a_tool_keeps_text_in_order() {
    let fx = fixture(vec![vec![
        started("s1"),
        text("I'll check."),
        tool("Bash", "ls"),
        text("half"),
        failed("boom"),
    ]])
    .await;
    let agent = fx.svc.create_agent(fx.repo.id).await.unwrap();
    let mut rx = fx.live();

    fx.svc.send_message(agent.id, "go".into()).await.unwrap();
    until_turn_ends(&mut rx, agent.id).await;
    assert_eq!(
        fx.messages(agent.id).await,
        [
            (Role::User, "go".to_string()),
            (Role::Assistant, "I'll check.".to_string()),
            (Role::Tool, "Bash: ls".to_string()),
            (Role::Assistant, "half".to_string()),
            (Role::Assistant, "Agent process failed: boom".to_string()),
        ]
    );
    assert_eq!(fx.agent(agent.id).await.state, AgentState::Dead);
}

/// A harness whose stream panics, standing in for a bug in turn handling.
struct PanickingHarness;

#[async_trait]
impl Harness for PanickingHarness {
    async fn run_turn(
        &self,
        _req: TurnRequest,
    ) -> Result<BoxStream<'static, HarnessEvent>, HarnessError> {
        Ok(stream::once(async { panic!("harness stream exploded") }).boxed())
    }

    async fn run_structured(
        &self,
        _req: StructuredRequest,
    ) -> Result<StructuredResult, HarnessError> {
        Err(HarnessError::Failed("not used".into()))
    }
}

#[tokio::test]
async fn panicking_turn_marks_agent_dead_and_frees_the_agent() {
    let fx = fixture(vec![]).await;
    let svc = fx.svc_with(Arc::new(PanickingHarness), None, None, None);
    let agent = svc.create_agent(fx.repo.id).await.unwrap();
    let mut rx = fx.live();

    svc.send_message(agent.id, "go".into()).await.unwrap();
    until_turn_ends(&mut rx, agent.id).await;
    assert_eq!(fx.agent(agent.id).await.state, AgentState::Dead);
    let (role, last) = fx.messages(agent.id).await.pop().unwrap();
    assert_eq!(role, Role::Assistant);
    assert!(
        last.starts_with("Agent process failed:") && last.contains("harness stream exploded"),
        "{last}"
    );
    assert_eq!(svc.running_agent_count(), 0);
    // The agent is not stuck: it accepts the next message.
    svc.send_message(agent.id, "again".into()).await.unwrap();
    until_turn_ends(&mut rx, agent.id).await;
}

struct DynamicPanickingHarness {
    secret: String,
}

#[async_trait]
impl Harness for DynamicPanickingHarness {
    async fn run_turn(
        &self,
        _req: TurnRequest,
    ) -> Result<BoxStream<'static, HarnessEvent>, HarnessError> {
        let secret = self.secret.clone();
        Ok(stream::once(async move { panic!("leaked outside turn masker: {secret}") }).boxed())
    }

    async fn run_structured(
        &self,
        _req: StructuredRequest,
    ) -> Result<StructuredResult, HarnessError> {
        Err(HarnessError::Failed("not used".into()))
    }
}

#[tokio::test(flavor = "current_thread")]
async fn dynamic_string_panic_payload_is_withheld_from_message_and_log() {
    let fx = fixture(vec![]).await;
    let non_turn_secret = "non-turn-5ecret-tok_9876543210";
    let svc = fx.svc_with(
        Arc::new(DynamicPanickingHarness {
            secret: non_turn_secret.to_owned(),
        }),
        None,
        None,
        None,
    );
    let agent = svc.create_agent(fx.repo.id).await.unwrap();
    let mut rx = fx.live();
    let (log, _capturing) = Log::capture();

    svc.send_message(agent.id, "go".into()).await.unwrap();
    until_turn_ends(&mut rx, agent.id).await;

    assert_eq!(fx.agent(agent.id).await.state, AgentState::Dead);
    assert_eq!(svc.running_agent_count(), 0);
    let (role, last) = fx.messages(agent.id).await.pop().unwrap();
    assert_eq!(role, Role::Assistant);
    let withheld = format!(
        "turn aborted: panic: {}",
        crate::lifecycle::PANIC_MESSAGE_WITHHELD
    );
    assert!(
        last.contains(&withheld) && !last.contains(non_turn_secret),
        "expected withheld panic message without secret, got: {last}"
    );
    let aborted_logs = log.lines("turn aborted");
    assert!(
        aborted_logs.iter().any(|line| line.contains(&withheld)),
        "expected withheld panic in log, got: {aborted_logs:?}"
    );
    for line in log.lines("") {
        assert!(
            !line.contains(non_turn_secret),
            "panic leaked secret into log: {line}"
        );
    }
}

#[tokio::test]
async fn unknown_ids_are_not_found() {
    let fx = fixture(vec![]).await;
    let err = fx.svc.create_agent(RepoId::new()).await.unwrap_err();
    assert!(matches!(err, ServiceError::RepoNotFound), "{err:?}");
    let err = fx
        .svc
        .send_message(AgentId::new(), "x".into())
        .await
        .unwrap_err();
    assert!(matches!(err, ServiceError::AgentNotFound), "{err:?}");
    let err = fx.svc.close_agent(AgentId::new()).await.unwrap_err();
    assert!(matches!(err, ServiceError::AgentNotFound), "{err:?}");
    assert_eq!(fx.svc.running_agent_count(), 0);
    assert!(fx.harness.requests().is_empty());
}

#[tokio::test]
async fn add_repo_validates_and_records_root() {
    let fx = fixture(vec![]).await;
    assert_eq!(fx.repo.default_branch(), Some("main"));
    assert_eq!(
        std::fs::canonicalize(&fx.repo.path).unwrap(),
        std::fs::canonicalize(&fx.repo_dir).unwrap()
    );
    assert_eq!(fx.store.list_repos().await.unwrap(), vec![fx.repo.clone()]);

    let sub = fx.repo_dir.join("sub");
    std::fs::create_dir(&sub).unwrap();
    let err = fx
        .svc
        .add_repo(&sub, AddSourceControl::Git)
        .await
        .unwrap_err();
    assert!(
        matches!(err, ServiceError::Store(StoreError::DuplicateRepoPath)),
        "{err:?}"
    );
    let plain = fx.tmp.path().join("plain");
    std::fs::create_dir(&plain).unwrap();
    let err = fx
        .svc
        .add_repo(&plain, AddSourceControl::Git)
        .await
        .unwrap_err();
    assert!(
        matches!(err, ServiceError::Git(GitError::NotAGitRepo)),
        "{err:?}"
    );
}

/// A plain repository at `<tmp>/<name>`, a folder added with no source
/// control.
async fn add_plain(fx: &Fx, name: &str) -> Repo {
    let dir = fx.tmp.path().join(name);
    std::fs::create_dir_all(&dir).unwrap();
    fx.svc.add_repo(&dir, AddSourceControl::None).await.unwrap()
}

/// One turn that completes, for a harness with a delay.
fn a_turn() -> Vec<HarnessEvent> {
    vec![started("s1"), completed("s1", Some("ok"))]
}

#[tokio::test]
async fn an_agent_on_a_plain_repository_works_in_the_folder_itself() {
    let fx = fixture(vec![a_turn()]).await;
    // The folder is a git repository of its own, added as a plain
    // folder: no worktree and no branch may be made in it.
    let dir = fx.tmp.path().join("notes");
    std::fs::create_dir(&dir).unwrap();
    git(&dir, &["init", "-b", "main"]);
    git(&dir, &["commit", "--allow-empty", "-m", "init"]);
    let plain = fx.svc.add_repo(&dir, AddSourceControl::None).await.unwrap();
    let untouched = |dir: &Path| {
        let heads = git(
            dir,
            &["for-each-ref", "--format=%(refname:short)", "refs/heads"],
        );
        assert_eq!(heads, "main");
        let listed = git(dir, &["worktree", "list", "--porcelain"]);
        assert_eq!(listed.matches("worktree ").count(), 1, "{listed}");
    };
    let mut rx = fx.live();

    let agent = fx.svc.create_agent(plain.id).await.unwrap();
    assert_eq!(agent.worktree_path, plain.path);
    assert_eq!(agent.branch, None);
    assert!(agent.works_in_place());
    assert_eq!(agent.state, AgentState::Idle);
    assert_eq!(fx.agent(agent.id).await, agent);
    assert_eq!(
        rx.recv().await.unwrap().kind,
        EventKind::AgentCreated(agent.clone())
    );
    assert!(!fx.paths.repo_worktrees_dir(&plain).exists());
    untouched(&dir);

    // One turn: the harness runs in the folder itself.
    fx.svc.send_message(agent.id, "go".into()).await.unwrap();
    until_turn_ends(&mut rx, agent.id).await;
    assert_eq!(fx.agent(agent.id).await.state, AgentState::Done);
    let reqs = fx.harness.requests();
    assert_eq!(reqs.len(), 1);
    assert_eq!(reqs[0].cwd, plain.path);

    // Options that name a branch or a base need source control.
    for opts in [
        CreateAgentOptions {
            branch: Some("intent/x".into()),
            ..Default::default()
        },
        CreateAgentOptions {
            base: Some("main".into()),
            ..Default::default()
        },
    ] {
        let err = fx.svc.create_agent_with(plain.id, opts).await.unwrap_err();
        assert!(matches!(err, ServiceError::NeedsSourceControl), "{err:?}");
    }
    // An agent that cannot be saved takes nothing away: the folder is
    // the user's own.
    fx.store.refuse_new_agents(true).await;
    let err = fx.svc.create_agent(plain.id).await.unwrap_err();
    assert!(matches!(err, ServiceError::Store(_)), "{err:?}");
    fx.store.refuse_new_agents(false).await;
    assert!(dir.join(".git").is_dir());
    assert_eq!(
        fx.store.list_agents(true).await.unwrap(),
        vec![fx.agent(agent.id).await]
    );
    assert!(!fx.paths.repo_worktrees_dir(&plain).exists());
    untouched(&dir);

    // A folder that is gone has no directory to work in.
    let gone = add_plain(&fx, "gone").await;
    std::fs::remove_dir(&gone.path).unwrap();
    let err = fx.svc.create_agent(gone.id).await.unwrap_err();
    assert!(
        matches!(&err, ServiceError::Git(GitError::PathNotFound(p)) if *p == gone.path),
        "{err:?}"
    );
    assert_eq!(fx.store.list_agents(true).await.unwrap().len(), 1);
}

#[tokio::test]
async fn one_agent_works_in_a_plain_folder_at_a_time() {
    let harness = FakeHarness::scripted(vec![a_turn(), a_turn(), a_turn()])
        .with_delay(Duration::from_millis(500));
    let fx = fixture_with(harness, NEVER_QUIET).await;
    let plain = add_plain(&fx, "notes").await;
    let a = fx.svc.create_agent(plain.id).await.unwrap();
    let b = fx.svc.create_agent(plain.id).await.unwrap();
    let c = fx.svc.create_agent(fx.repo.id).await.unwrap();
    let mut rx = fx.live();

    assert!(!fx.svc.folder_busy(plain.id));
    fx.svc.send_message(a.id, "go".into()).await.unwrap();
    assert!(fx.svc.folder_busy(plain.id));
    // The agent's own turn is answered first.
    let err = fx.svc.send_message(a.id, "again".into()).await.unwrap_err();
    assert!(matches!(err, ServiceError::TurnInProgress), "{err:?}");

    let err = fx.svc.send_message(b.id, "go".into()).await.unwrap_err();
    assert!(matches!(err, ServiceError::FolderBusy), "{err:?}");
    assert_eq!(err.status_and_code(), (StatusCode::CONFLICT, "folder_busy"));
    assert_eq!(err.to_string(), "Another agent is working in this folder.");
    assert!(
        fx.messages(b.id).await.is_empty(),
        "the refused message is not kept"
    );
    assert!(!fx.svc.turn_in_flight(b.id));
    assert_eq!(fx.agent(b.id).await.state, AgentState::Idle);

    // Another repository is free.
    fx.svc.send_message(c.id, "go".into()).await.unwrap();
    assert!(!fx.svc.folder_busy(fx.repo.id));
    assert_eq!(fx.svc.running_agent_count(), 2);
    // A turn always ends before its folder is free.
    let err = fx.svc.close_agent(a.id).await.unwrap_err();
    assert!(matches!(err, ServiceError::TurnInProgress), "{err:?}");
    assert!(fx.svc.folder_busy(plain.id));

    until_turns_end(&mut rx, &[a.id, c.id]).await;
    assert!(!fx.svc.folder_busy(plain.id));
    fx.svc.send_message(b.id, "go".into()).await.unwrap();
    assert!(fx.svc.folder_busy(plain.id));
    until_turn_ends(&mut rx, b.id).await;
    assert!(!fx.svc.folder_busy(plain.id));
    assert_eq!(fx.harness.requests().len(), 3);
    for id in [a.id, b.id, c.id] {
        assert_eq!(fx.agent(id).await.state, AgentState::Done);
    }
    assert_eq!(
        fx.messages(b.id).await,
        [
            (Role::User, "go".to_string()),
            (Role::Assistant, "ok".to_string())
        ]
    );
}

/// A harness that cannot start a turn at all.
struct UnstartableHarness;

#[async_trait]
impl Harness for UnstartableHarness {
    async fn run_turn(
        &self,
        _req: TurnRequest,
    ) -> Result<BoxStream<'static, HarnessEvent>, HarnessError> {
        Err(HarnessError::Failed("could not start".into()))
    }

    async fn run_structured(
        &self,
        _req: StructuredRequest,
    ) -> Result<StructuredResult, HarnessError> {
        Err(HarnessError::Failed("not used".into()))
    }
}

#[tokio::test]
async fn a_reservation_dropped_with_its_folder_frees_both() {
    let fx = fixture(vec![a_turn()]).await;
    let plain = add_plain(&fx, "notes").await;
    let a = fx.svc.create_agent(plain.id).await.unwrap();
    let b = fx.svc.create_agent(plain.id).await.unwrap();
    // A turn's claim given up before the turn runs (an early return, or
    // a caller that stops waiting) is released by its `Drop`.
    let mut r = fx.svc.reserve(a.id, Slot::Turn).unwrap();
    r.claim_folder(plain.id).unwrap();
    assert!(fx.svc.folder_busy(plain.id) && fx.svc.turn_in_flight(a.id));
    drop(r);
    assert!(!fx.svc.folder_busy(plain.id), "the folder is free");
    assert!(!fx.svc.turn_in_flight(a.id), "and so is the agent");
    // Another agent of the folder can send at once.
    let mut rx = fx.live();
    fx.svc.send_message(b.id, "go".into()).await.unwrap();
    until_turn_ends(&mut rx, b.id).await;
    assert!(!fx.svc.folder_busy(plain.id));
    assert_eq!(fx.agent(b.id).await.state, AgentState::Done);
}

#[tokio::test]
async fn a_turn_that_fails_frees_its_folder() {
    let fx = fixture(vec![vec![failed("boom")], a_turn()]).await;
    let plain = add_plain(&fx, "notes").await;
    let a = fx.svc.create_agent(plain.id).await.unwrap().id;
    let b = fx.svc.create_agent(plain.id).await.unwrap().id;
    // A turn that reports a failure, one whose harness cannot start, and
    // one that panics.
    let failing: [Arc<dyn Harness>; 3] = [
        Arc::new(fx.harness.clone()),
        Arc::new(UnstartableHarness),
        Arc::new(PanickingHarness),
    ];
    for harness in failing {
        let svc = fx.svc_with(harness, None, None, None);
        let mut rx = fx.live();
        svc.send_message(a, "go".into()).await.unwrap();
        assert!(svc.folder_busy(plain.id));
        until_turn_ends(&mut rx, a).await;
        assert_eq!(fx.agent(a).await.state, AgentState::Dead);
        assert!(!svc.folder_busy(plain.id));
        svc.send_message(b, "go".into()).await.unwrap();
        until_turn_ends(&mut rx, b).await;
        assert!(!svc.folder_busy(plain.id));
    }
}

#[tokio::test]
async fn two_agents_on_a_git_repository_still_work_at_once() {
    let harness =
        FakeHarness::scripted(vec![a_turn(), a_turn()]).with_delay(Duration::from_millis(200));
    let fx = fixture_with(harness, NEVER_QUIET).await;
    let a = fx.svc.create_agent(fx.repo.id).await.unwrap();
    let b = fx.svc.create_agent(fx.repo.id).await.unwrap();
    let mut rx = fx.live();

    fx.svc.send_message(a.id, "go".into()).await.unwrap();
    fx.svc.send_message(b.id, "go".into()).await.unwrap();
    assert!(fx.svc.turn_in_flight(a.id) && fx.svc.turn_in_flight(b.id));
    assert_eq!(fx.svc.running_agent_count(), 2);
    assert!(!fx.svc.folder_busy(fx.repo.id));
    until_turns_end(&mut rx, &[a.id, b.id]).await;
    for id in [a.id, b.id] {
        assert_eq!(fx.agent(id).await.state, AgentState::Done);
    }
    assert!(!fx.svc.folder_busy(fx.repo.id));
}

// ------------------------------------------------------------ recording

fn usage(input_tokens: u64) -> TurnUsage {
    TurnUsage {
        input_tokens,
        output_tokens: 13,
        cache_creation_tokens: 22_678,
        cache_read_tokens: 12_067,
        cost_usd: Some(0.0920527),
    }
}

fn turn_row(fx: &Fx, agent: &Agent, usage: TurnUsage) -> RunUsageRow {
    RunUsageRow {
        program: agent.program,
        kind: RunKind::Turn,
        agent_id: Some(agent.id),
        intent_id: agent.intent_id,
        ended_at: fx.clock.now(),
        usage,
    }
}

/// A `rejected` reading of the five-hour window.
fn refused() -> RateLimitReading {
    RateLimitReading {
        status: PlanStatus::Rejected,
        window: "five_hour".into(),
        resets_at: Some(t("2026-11-28T17:40:00Z")),
        utilization: Some(1.0),
    }
}

/// `reading` as the store keeps it when the monitor's clock saw it.
fn window(fx: &Fx, reading: RateLimitReading) -> PlanWindow {
    PlanWindow {
        program: AgentProgram::ClaudeCode,
        window: reading.window,
        status: reading.status,
        utilization: reading.utilization,
        resets_at: reading.resets_at,
        seen_at: fx.clock.now(),
    }
}

/// Sends a message to `agent` through `svc`, waits for the end of its
/// turn and returns the state the agent ended in.
async fn run_one_turn(fx: &Fx, svc: &AgentService, agent: AgentId) -> AgentState {
    let mut rx = fx.live();
    svc.send_message(agent, "go".into()).await.unwrap();
    until_turn_ends(&mut rx, agent).await;
    fx.agent(agent).await.state
}

#[tokio::test]
async fn a_turn_records_its_usage_and_the_plans_reading() {
    let usage = usage(2);
    let reading = RateLimitReading {
        status: PlanStatus::AllowedWarning,
        window: "five_hour".into(),
        resets_at: Some(t("2026-11-28T17:40:00Z")),
        utilization: Some(0.82),
    };
    let fx = fixture(vec![vec![
        started("s1"),
        HarnessEvent::RateLimit(reading),
        text("Hi"),
        HarnessEvent::Usage(usage),
        completed("s1", Some("Hi")),
    ]])
    .await;
    // A chat agent: started for no intent.
    let agent = fx.svc.create_agent(fx.repo.id).await.unwrap();

    assert_eq!(run_one_turn(&fx, &fx.svc, agent.id).await, AgentState::Done);
    assert_eq!(
        fx.store.run_usage_rows().await.unwrap(),
        [RunUsageRow {
            program: AgentProgram::ClaudeCode,
            kind: RunKind::Turn,
            agent_id: Some(agent.id),
            intent_id: None,
            ended_at: fx.clock.now(),
            usage,
        }]
    );
    assert_eq!(
        fx.store.plan_windows().await.unwrap(),
        [PlanWindow {
            program: AgentProgram::ClaudeCode,
            window: "five_hour".into(),
            status: PlanStatus::AllowedWarning,
            utilization: Some(0.82),
            resets_at: Some(t("2026-11-28T17:40:00Z")),
            seen_at: fx.clock.now(),
        }]
    );
    assert_eq!(
        fx.messages(agent.id).await.last().unwrap(),
        &(Role::Assistant, "Hi".to_string())
    );
}

#[tokio::test]
async fn a_turn_that_ends_in_an_error_records_its_usage_too() {
    // The reading that follows the error result is recorded as well.
    let fx = fixture(vec![vec![
        started("s1"),
        HarnessEvent::Usage(usage(3)),
        HarnessEvent::TurnCompleted {
            session_id: "s1".into(),
            is_error: true,
            result_text: Some("The plan's limit is reached.".into()),
        },
        HarnessEvent::RateLimit(refused()),
    ]])
    .await;
    // An intent's agent: its row names the intent.
    let intent_id = IntentId::new();
    let agent = fx
        .svc
        .create_agent_with(
            fx.repo.id,
            CreateAgentOptions {
                intent_id: Some(intent_id),
                ..CreateAgentOptions::default()
            },
        )
        .await
        .unwrap();

    assert_eq!(run_one_turn(&fx, &fx.svc, agent.id).await, AgentState::Dead);
    let rows = fx.store.run_usage_rows().await.unwrap();
    assert_eq!(rows, [turn_row(&fx, &agent, usage(3))]);
    assert_eq!(rows[0].intent_id, Some(intent_id));
    assert_eq!(
        fx.store.plan_windows().await.unwrap(),
        [window(&fx, refused())]
    );
}

#[tokio::test]
async fn a_result_without_a_session_id_still_records_its_usage_once() {
    // What the harness yields for a `result` line with no session id: its
    // usage, and no `TurnCompleted`; the stream then ends.
    let fx = fixture(vec![vec![started("s1"), HarnessEvent::Usage(usage(5))]]).await;
    let agent = fx.svc.create_agent(fx.repo.id).await.unwrap();

    assert_eq!(run_one_turn(&fx, &fx.svc, agent.id).await, AgentState::Dead);
    assert_eq!(
        fx.messages(agent.id).await.last().unwrap(),
        &(Role::Assistant, format!("{FAILURE_PREFIX}{STREAM_ENDED}"))
    );
    assert_eq!(
        fx.store.run_usage_rows().await.unwrap(),
        [turn_row(&fx, &agent, usage(5))]
    );
}

#[tokio::test]
async fn a_report_after_the_result_is_recorded_and_usage_once_per_run() {
    let fx = fixture(vec![
        // The usage comes only after the result.
        vec![
            started("s1"),
            completed("s1", Some("one")),
            HarnessEvent::Usage(usage(1)),
        ],
        // A second usage report of one run is not recorded.
        vec![
            started("s1"),
            HarnessEvent::Usage(usage(2)),
            completed("s1", Some("two")),
            HarnessEvent::Usage(usage(3)),
            HarnessEvent::RateLimit(refused()),
        ],
    ])
    .await;
    let agent = fx.svc.create_agent(fx.repo.id).await.unwrap();

    for _ in 0..2 {
        assert_eq!(run_one_turn(&fx, &fx.svc, agent.id).await, AgentState::Done);
    }
    assert_eq!(
        fx.store.run_usage_rows().await.unwrap(),
        [
            turn_row(&fx, &agent, usage(1)),
            turn_row(&fx, &agent, usage(2))
        ]
    );
    assert_eq!(
        fx.store.plan_windows().await.unwrap(),
        [window(&fx, refused())]
    );
}

/// A turn the CLI ends with its `result` line, then a rate-limit line,
/// written by hand.
const RATE_LIMIT_AFTER_RESULT: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/fixtures/claude_stream_rate_limit_after_result.jsonl"
);

/// The claude harness over `tests/bin/fake-claude`, printing `fixture`.
fn fake_claude(dir: &Path, fixture: &str) -> ClaudeCodeHarness {
    let fake = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/bin/fake-claude");
    let wrapper = dir.join("claude");
    std::fs::write(
        &wrapper,
        format!("#!/bin/sh\nexport FAKE_CLAUDE_FIXTURE='{fixture}'\nexec '{fake}' \"$@\"\n"),
    )
    .unwrap();
    std::fs::set_permissions(&wrapper, std::fs::Permissions::from_mode(0o755)).unwrap();
    ClaudeCodeHarness::new(wrapper)
}

#[tokio::test]
async fn a_rate_limit_line_after_the_result_line_is_recorded() {
    let fx = fixture(vec![]).await;
    let svc = fx.svc_with(
        Arc::new(fake_claude(fx.tmp.path(), RATE_LIMIT_AFTER_RESULT)),
        fx.svc.limits(),
        None,
        None,
    );
    let agent = svc.create_agent(fx.repo.id).await.unwrap();

    svc.send_message(agent.id, "go".into()).await.unwrap();
    // The turn starts a process: the bound only guards against a hang,
    // however slow a loaded machine is to start one.
    let deadline = tokio::time::Instant::now() + Duration::from_secs(60);
    while svc.turn_in_flight(agent.id) {
        assert!(tokio::time::Instant::now() < deadline, "the turn hangs");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(fx.agent(agent.id).await.state, AgentState::Done);
    assert_eq!(
        fx.messages(agent.id).await.last().unwrap(),
        &(Role::Assistant, "Done for now.".to_string())
    );
    assert_eq!(
        fx.store.run_usage_rows().await.unwrap(),
        [turn_row(
            &fx,
            &agent,
            TurnUsage {
                input_tokens: 4,
                output_tokens: 9,
                cache_creation_tokens: 120,
                cache_read_tokens: 11_800,
                cost_usd: Some(0.0031),
            }
        )]
    );
    assert_eq!(
        fx.store.plan_windows().await.unwrap(),
        [window(
            &fx,
            RateLimitReading {
                status: PlanStatus::AllowedWarning,
                window: "seven_day".into(),
                resets_at: Some(t("2026-11-28T17:40:00Z")),
                utilization: Some(0.91),
            }
        )]
    );
}

#[tokio::test]
async fn without_a_monitor_a_turn_records_nothing() {
    let fx = fixture(vec![vec![
        started("s1"),
        HarnessEvent::RateLimit(refused()),
        HarnessEvent::Usage(usage(2)),
        completed("s1", Some("Hi")),
    ]])
    .await;
    let svc = fx.svc_with(Arc::new(fx.harness.clone()), None, None, None);
    assert!(svc.limits().is_none());
    let agent = svc.create_agent(fx.repo.id).await.unwrap();

    assert_eq!(run_one_turn(&fx, &svc, agent.id).await, AgentState::Done);
    let rows = fx.store.run_usage_rows().await.unwrap();
    assert!(rows.is_empty(), "{rows:?}");
    let plan = fx.store.plan_windows().await.unwrap();
    assert!(plan.is_empty(), "{plan:?}");
}

#[tokio::test]
async fn a_start_from_a_commit_needs_source_control() {
    let fx = fixture(vec![]).await;
    // A repository that lost its source control after its branch was
    // read: no agent may work in the folder in its place.
    let dir = fx.tmp.path().join("notes");
    std::fs::create_dir(&dir).unwrap();
    git(&dir, &["init", "-b", "main"]);
    git(&dir, &["commit", "--allow-empty", "-m", "init"]);
    let commit = git(&dir, &["rev-parse", "HEAD"]);
    let plain = fx.svc.add_repo(&dir, AddSourceControl::None).await.unwrap();
    let err = fx
        .svc
        .create_agent_at(plain.id, CreateAgentOptions::default(), Some(commit))
        .await
        .unwrap_err();
    assert!(matches!(err, ServiceError::NeedsSourceControl), "{err:?}");
    assert!(fx.store.list_agents(true).await.unwrap().is_empty());
    assert!(!fx.paths.repo_worktrees_dir(&plain).exists());
}

// ------------------------------------------------- the agent's environment

/// A made-up value, and the variable that holds it.
const VALUE: &str = "ghx-12345-5ecret";
/// What a source says while GH_TOKEN does not resolve.
const UNRESOLVED: &str = "the agent's environment could not be put together: GH_TOKEN (Fake \
                              Vault is not signed in). See Settings, Secrets.";
/// What the log gives for a message refused for its environment.
const CLASS: &str = "the agent's environment could not be put together";

/// A source of agent environments whose answer a test switches; it
/// counts how often it is asked. It answers no variables until switched.
#[derive(Clone)]
struct SwitchedEnv {
    answer: Arc<Mutex<Result<AgentEnv, String>>>,
    asked: Arc<AtomicUsize>,
}

impl SwitchedEnv {
    fn new() -> SwitchedEnv {
        SwitchedEnv {
            answer: Arc::new(Mutex::new(Ok(AgentEnv::default()))),
            asked: Arc::default(),
        }
    }

    fn fail(&self, sentence: &str) {
        *self.answer.lock().unwrap() = Err(sentence.into());
    }

    fn give(&self, vars: &[(&str, &str)]) {
        *self.answer.lock().unwrap() = Ok(env_of(vars));
    }

    fn asked(&self) -> usize {
        self.asked.load(AtomicOrdering::SeqCst)
    }
}

#[async_trait]
impl AgentEnvSource for SwitchedEnv {
    async fn container_git(&self) -> Result<Option<crate::secrets::GitCredential>, String> {
        Ok(None)
    }

    async fn container_git_host(&self) -> Option<String> {
        None
    }

    async fn agent_env(&self) -> Result<AgentEnv, String> {
        self.asked.fetch_add(1, AtomicOrdering::SeqCst);
        self.answer.lock().unwrap().clone()
    }
}

fn env_of(vars: &[(&str, &str)]) -> AgentEnv {
    AgentEnv::new(
        vars.iter()
            .map(|(name, value)| ((*name).to_owned(), Secret::new(*value)))
            .collect(),
    )
}

/// The names of a request's environment, and the value of each.
fn given(env: &AgentEnv) -> Vec<(String, String)> {
    env.names()
        .map(|name| {
            let value = env.get(name).map(Secret::expose).unwrap_or_default();
            (name.to_owned(), value.to_owned())
        })
        .collect()
}

fn given_one(name: &str, value: &str) -> Vec<(String, String)> {
    vec![(name.to_owned(), value.to_owned())]
}

/// The lines of `log` at `WARN` that give `CLASS` for agent `id`.
fn refusals_warned(log: &Log, id: AgentId) -> usize {
    log.lines(CLASS)
        .iter()
        .filter(|line| line.contains("WARN") && line.contains(&id.to_string()))
        .count()
}

#[tokio::test]
async fn a_message_is_refused_and_not_kept_while_a_variable_does_not_resolve() {
    let fx = fixture(vec![a_turn()]).await;
    let agent = fx.svc.create_agent(fx.repo.id).await.unwrap();
    let source = SwitchedEnv::new();
    let svc = fx.svc_with(
        Arc::new(fx.harness.clone()),
        fx.svc.limits(),
        None,
        Some(Arc::new(source.clone())),
    );
    source.fail(UNRESOLVED);
    let mut rx = fx.live();

    let err = svc.send_message(agent.id, "hi".into()).await.unwrap_err();
    assert!(
        matches!(&err, ServiceError::AgentEnvUnresolved(s)
                if s.contains("GH_TOKEN (Fake Vault is not signed in)")),
        "{err:?}"
    );
    assert_eq!(
        err.to_string(),
        UNRESOLVED,
        "the source's sentence, unchanged"
    );
    assert_eq!(
        err.status_and_code(),
        (StatusCode::CONFLICT, "agent_env_unresolved")
    );
    assert!(
        fx.messages(agent.id).await.is_empty(),
        "the refused message is not kept"
    );
    assert!(fx.harness.requests().is_empty());
    assert!(!svc.turn_in_flight(agent.id));
    assert_eq!(fx.agent(agent.id).await.state, AgentState::Idle);
    assert!(
        matches!(rx.try_recv(), Err(broadcast::error::TryRecvError::Empty)),
        "nothing is published"
    );

    source.give(&[("GH_TOKEN", VALUE)]);
    svc.send_message(agent.id, "hi".into()).await.unwrap();
    until_turn_ends(&mut rx, agent.id).await;
    let reqs = fx.harness.requests();
    assert_eq!(reqs.len(), 1);
    assert_eq!(given(&reqs[0].env), given_one("GH_TOKEN", VALUE));
    assert_eq!(
        fx.messages(agent.id).await,
        [
            (Role::User, "hi".to_string()),
            (Role::Assistant, "ok".to_string())
        ]
    );
    assert_eq!(source.asked(), 2);
}

/// A source that refuses unless the caller skips `CODEX_API_KEY`, as a
/// secrets file whose command for it fails does.
#[derive(Clone, Default)]
struct CodexKeyFails {
    asked: Arc<AtomicUsize>,
}

#[async_trait]
impl AgentEnvSource for CodexKeyFails {
    async fn container_git(&self) -> Result<Option<crate::secrets::GitCredential>, String> {
        Ok(None)
    }

    async fn container_git_host(&self) -> Option<String> {
        None
    }

    async fn agent_env(&self) -> Result<AgentEnv, String> {
        self.asked.fetch_add(1, AtomicOrdering::SeqCst);
        Err("CODEX_API_KEY (its command failed)".into())
    }

    async fn agent_env_except(
        &self,
        skip: &(dyn for<'a> Fn(&'a str) -> bool + Send + Sync),
    ) -> Result<AgentEnv, String> {
        self.asked.fetch_add(1, AtomicOrdering::SeqCst);
        if skip("CODEX_API_KEY") {
            Ok(AgentEnv::default())
        } else {
            Err("CODEX_API_KEY (its command failed)".into())
        }
    }
}

#[tokio::test]
async fn another_program_s_unresolved_variable_does_not_refuse_this_agent() {
    use crate::plugins::{embedded_plugins, ManagerConfig, PluginManager};
    use smithagents_plugin_host::{CommandFinder, StaticSecrets};
    let fx = fixture(vec![a_turn()]).await;
    let bin = TempDir::new().unwrap();
    let claude = bin.path().join("claude");
    std::fs::write(
        &claude,
        "#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then echo '2.1.332 (Claude Code)'; fi\n",
    )
    .unwrap();
    std::fs::set_permissions(&claude, std::fs::Permissions::from_mode(0o755)).unwrap();
    let manager = PluginManager::start(
        fx.store.clone(),
        fx.bus.clone(),
        Arc::new(StaticSecrets(Default::default())),
        embedded_plugins(),
        ManagerConfig {
            commands: CommandFinder::new(vec![bin.path().into()]),
            ..ManagerConfig::default()
        },
    )
    .await
    .unwrap();
    let svc = fx.svc_with(
        Arc::new(fx.harness.clone()),
        fx.svc.limits(),
        Some(ProgramService::new(manager)),
        Some(Arc::new(CodexKeyFails::default())),
    );
    let agent = svc.create_agent(fx.repo.id).await.unwrap();
    let mut rx = fx.live();
    svc.send_message(agent.id, "hi".into()).await.unwrap();
    until_turn_ends(&mut rx, agent.id).await;
    assert!(fx.harness.requests()[0].env.is_empty());
}

#[tokio::test]
async fn the_environment_is_asked_for_again_at_each_message() {
    let fx = fixture(vec![a_turn(), a_turn(), a_turn()]).await;
    let agent = fx.svc.create_agent(fx.repo.id).await.unwrap();
    // Without a source, a turn is given no variables.
    assert_eq!(run_one_turn(&fx, &fx.svc, agent.id).await, AgentState::Done);
    assert!(fx.harness.requests()[0].env.is_empty());

    let source = SwitchedEnv::new();
    let svc = fx.svc_with(
        Arc::new(fx.harness.clone()),
        fx.svc.limits(),
        None,
        Some(Arc::new(source.clone())),
    );
    source.give(&[("GH_TOKEN", VALUE)]);
    assert_eq!(run_one_turn(&fx, &svc, agent.id).await, AgentState::Done);
    // Nothing of the last turn's environment is kept for the next.
    source.give(&[("NPM_TOKEN", "npm-5ecret-other")]);
    assert_eq!(run_one_turn(&fx, &svc, agent.id).await, AgentState::Done);

    let reqs = fx.harness.requests();
    assert_eq!(given(&reqs[1].env), given_one("GH_TOKEN", VALUE));
    assert_eq!(
        given(&reqs[2].env),
        given_one("NPM_TOKEN", "npm-5ecret-other")
    );
    assert_eq!(source.asked(), 2);
}

#[tokio::test]
async fn the_turn_and_the_folder_are_claimed_before_the_environment_is_asked_for() {
    let harness =
        FakeHarness::scripted(vec![a_turn(), a_turn()]).with_delay(Duration::from_millis(200));
    let fx = fixture_with(harness, NEVER_QUIET).await;
    let plain = add_plain(&fx, "notes").await;
    let a = fx.svc.create_agent(plain.id).await.unwrap();
    let b = fx.svc.create_agent(plain.id).await.unwrap();
    let source = SwitchedEnv::new();
    let svc = fx.svc_with(
        Arc::new(fx.harness.clone()),
        fx.svc.limits(),
        None,
        Some(Arc::new(source.clone())),
    );
    let mut rx = fx.live();

    svc.send_message(a.id, "go".into()).await.unwrap();
    assert_eq!(source.asked(), 1);
    // A message refused for its turn or its folder never asks.
    let err = svc.send_message(a.id, "again".into()).await.unwrap_err();
    assert!(matches!(err, ServiceError::TurnInProgress), "{err:?}");
    let err = svc.send_message(b.id, "go".into()).await.unwrap_err();
    assert!(matches!(err, ServiceError::FolderBusy), "{err:?}");
    assert_eq!(source.asked(), 1);
    until_turn_ends(&mut rx, a.id).await;

    // A message refused for its environment frees the agent and the
    // folder it claimed.
    source.fail(UNRESOLVED);
    let err = svc.send_message(b.id, "go".into()).await.unwrap_err();
    assert!(
        matches!(err, ServiceError::AgentEnvUnresolved(_)),
        "{err:?}"
    );
    assert_eq!(source.asked(), 2);
    assert!(!fx.svc.turn_in_flight(b.id));
    assert!(!fx.svc.folder_busy(plain.id));
    assert!(fx.messages(b.id).await.is_empty());

    source.give(&[]);
    fx.svc.send_message(a.id, "next".into()).await.unwrap();
    until_turn_ends(&mut rx, a.id).await;
    assert_eq!(fx.harness.requests().len(), 2);
}

#[tokio::test]
async fn send_message_with_gives_the_turn_the_environment_it_is_handed() {
    let fx = fixture(vec![vec![
        started("s1"),
        text("the brief's ghx-12345-5ecret"),
        completed("s1", None),
    ]])
    .await;
    let agent = fx.svc.create_agent(fx.repo.id).await.unwrap();
    let source = SwitchedEnv::new();
    let svc = fx.svc_with(
        Arc::new(fx.harness.clone()),
        fx.svc.limits(),
        None,
        Some(Arc::new(source.clone())),
    );
    // The source is not asked: the environment was resolved already.
    source.fail(UNRESOLVED);
    let mut rx = fx.live();

    let message = svc
        .send_message_with(agent.id, "brief".into(), env_of(&[("GH_TOKEN", VALUE)]))
        .await
        .unwrap();
    assert_eq!((message.role, message.text.as_str()), (Role::User, "brief"));
    until_turn_ends(&mut rx, agent.id).await;
    assert_eq!(source.asked(), 0);
    assert_eq!(
        given(&fx.harness.requests()[0].env),
        given_one("GH_TOKEN", VALUE)
    );
    // Its turn is masked with what it was handed.
    assert_eq!(
        fx.messages(agent.id).await.last().unwrap(),
        &(Role::Assistant, "the brief's [GH_TOKEN]".to_string())
    );
}

// Review Focus 2.
#[tokio::test]
async fn what_a_turn_prints_is_masked_before_it_is_kept_or_published() {
    let fx = fixture(vec![
        vec![
            started("s1"),
            text("token ghx-123"),
            text("45-5ecret"),
            tool("Bash", "echo ghx-12345-5ecret"),
            completed("s1", Some("ghx-12345-5ecret")),
        ],
        vec![started("s1"), failed("stderr ghx-12345-5ecret")],
        // Nothing streamed: the result is the reply.
        vec![
            started("s1"),
            completed("s1", Some("only ghx-12345-5ecret")),
        ],
        // A failure after the turn's end, read by the drain.
        vec![
            started("s1"),
            text("done"),
            completed("s1", Some("done")),
            failed(&format!(
                "claude exited with exit status: 1{STDERR_TAIL}ghx-12345-5ecret"
            )),
        ],
        vec![
            started("s1"),
            text("half ghx-12345-5ecret"),
            HarnessEvent::TurnCompleted {
                session_id: "s1".into(),
                is_error: true,
                result_text: Some("refused ghx-12345-5ecret".into()),
            },
        ],
    ])
    .await;
    let agent = fx.svc.create_agent(fx.repo.id).await.unwrap();
    let source = SwitchedEnv::new();
    let svc = fx.svc_with(
        Arc::new(fx.harness.clone()),
        fx.svc.limits(),
        None,
        Some(Arc::new(source.clone())),
    );
    source.give(&[("GH_TOKEN", VALUE)]);
    let mut rx = fx.live();
    let mut drx = fx.deltas(agent.id);

    let mut events = Vec::new();
    for prompt in ["one", "two", "three", "four", "five"] {
        svc.send_message(agent.id, prompt.into()).await.unwrap();
        events.extend(until_turn_ends(&mut rx, agent.id).await);
    }
    for event in &events {
        if matches!(event, EventKind::MessageAppended(_)) {
            assert!(!describe(event).contains("5ecret"), "{event:?}");
        }
    }
    let mut deltas = Vec::new();
    while let Ok(d) = drx.try_recv() {
        assert!(!d.text.contains("5ecret"), "{d:?}");
        deltas.push(d.text);
    }
    assert_eq!(deltas, ["token ", "[GH_TOKEN]", "done", "half [GH_TOKEN]"]);
    let failure = |text: &str| (Role::Assistant, format!("{FAILURE_PREFIX}{text}"));
    let said = |role: Role, text: &str| (role, text.to_string());
    assert_eq!(
        fx.messages(agent.id).await,
        [
            said(Role::User, "one"),
            said(Role::Assistant, "token [GH_TOKEN]"),
            said(Role::Tool, "Bash: echo [GH_TOKEN]"),
            said(Role::User, "two"),
            failure("stderr [GH_TOKEN]"),
            said(Role::User, "three"),
            said(Role::Assistant, "only [GH_TOKEN]"),
            said(Role::User, "four"),
            said(Role::Assistant, "done"),
            failure(&format!(
                "claude exited with exit status: 1{STDERR_TAIL}[GH_TOKEN]"
            )),
            said(Role::User, "five"),
            said(Role::Assistant, "half [GH_TOKEN]"),
            failure("refused [GH_TOKEN]"),
        ]
    );
}

#[tokio::test]
async fn a_failure_is_masked_on_its_own_and_not_with_the_text_before_it() {
    // The agent wrote the harness's stderr words; the harness's own
    // failure then has a tail cut through the value. Masked together,
    // the agent's words would be taken for the tail's start, and the
    // value's end at the real cut would show.
    let fx = fixture(vec![vec![
        started("s1"),
        text(&format!("see{STDERR_TAIL}")),
        failed(&format!(
            "claude exited with exit status: 1{STDERR_TAIL}…5ecret tail"
        )),
    ]])
    .await;
    let agent = fx.svc.create_agent(fx.repo.id).await.unwrap();
    let source = SwitchedEnv::new();
    let svc = fx.svc_with(
        Arc::new(fx.harness.clone()),
        fx.svc.limits(),
        None,
        Some(Arc::new(source.clone())),
    );
    source.give(&[("GH_TOKEN", VALUE)]);

    assert_eq!(run_one_turn(&fx, &svc, agent.id).await, AgentState::Dead);
    assert_eq!(
        fx.messages(agent.id).await[1..],
        [
            (Role::Assistant, format!("see{STDERR_TAIL}")),
            (
                Role::Assistant,
                format!(
                    "{FAILURE_PREFIX}claude exited with exit status: 1{STDERR_TAIL}…[GH_TOKEN] \
                         tail"
                )
            ),
        ]
    );
}

/// A harness whose turn cannot start, with an error that says `0`.
struct FailsToStart(&'static str);

#[async_trait]
impl Harness for FailsToStart {
    async fn run_turn(
        &self,
        _req: TurnRequest,
    ) -> Result<BoxStream<'static, HarnessEvent>, HarnessError> {
        Err(HarnessError::Failed(self.0.into()))
    }

    async fn run_structured(
        &self,
        _req: StructuredRequest,
    ) -> Result<StructuredResult, HarnessError> {
        Err(HarnessError::Failed("not used".into()))
    }
}

/// A harness whose stream panics with a formatted `String` holding `0`.
struct PanicsWith(&'static str);

#[async_trait]
impl Harness for PanicsWith {
    async fn run_turn(
        &self,
        _req: TurnRequest,
    ) -> Result<BoxStream<'static, HarnessEvent>, HarnessError> {
        let said = self.0;
        Ok(stream::once(async move { panic!("{said}") }).boxed())
    }

    async fn run_structured(
        &self,
        _req: StructuredRequest,
    ) -> Result<StructuredResult, HarnessError> {
        Err(HarnessError::Failed("not used".into()))
    }
}

/// A harness whose stream panics with a `'static` string literal payload.
struct PanicsWithLiteral;

#[async_trait]
impl Harness for PanicsWithLiteral {
    async fn run_turn(
        &self,
        _req: TurnRequest,
    ) -> Result<BoxStream<'static, HarnessEvent>, HarnessError> {
        Ok(stream::once(async { panic!("static panic ghx-12345-5ecret") }).boxed())
    }

    async fn run_structured(
        &self,
        _req: StructuredRequest,
    ) -> Result<StructuredResult, HarnessError> {
        Err(HarnessError::Failed("not used".into()))
    }
}

// Every line of a turn is logged on this test's thread: a
// current-thread runtime runs the turn's task there.
#[tokio::test(flavor = "current_thread")]
async fn a_failure_outside_the_stream_is_masked_before_it_is_kept_or_logged() {
    let fx = fixture(vec![]).await;
    let source = SwitchedEnv::new();
    source.give(&[("GH_TOKEN", VALUE)]);
    let (log, _capturing) = Log::capture();
    let withheld = format!(
        "turn aborted: panic: {}",
        crate::lifecycle::PANIC_MESSAGE_WITHHELD
    );
    let harnesses: [(Arc<dyn Harness>, &str); 3] = [
        (
            Arc::new(FailsToStart("could not start ghx-12345-5ecret")),
            "harness run failed: could not start [GH_TOKEN]",
        ),
        (
            Arc::new(PanicsWith("exploded ghx-12345-5ecret")),
            withheld.as_str(),
        ),
        (
            Arc::new(PanicsWithLiteral),
            "turn aborted: panic: static panic [GH_TOKEN]",
        ),
    ];
    for (harness, kept) in harnesses {
        let svc = fx.svc_with(harness, None, None, Some(Arc::new(source.clone())));
        let agent = svc.create_agent(fx.repo.id).await.unwrap();
        assert_eq!(run_one_turn(&fx, &svc, agent.id).await, AgentState::Dead);
        assert_eq!(
            fx.messages(agent.id).await.last().unwrap(),
            &(Role::Assistant, format!("{FAILURE_PREFIX}{kept}"))
        );
    }
    // Formatted String panics are withheld in the log; static literals are
    // preserved and masked as defense in depth, naming no variable.
    assert_eq!(log.lines(&withheld).len(), 1);
    assert_eq!(
        log.lines("turn aborted: panic: static panic [secret]")
            .len(),
        1
    );
    let logged = log.lines("");
    assert!(!logged.is_empty());
    for line in logged {
        assert!(
            !line.contains("5ecret") && !line.contains("GH_TOKEN"),
            "{line}"
        );
    }
}

// Every line is logged on this test's thread (a current-thread
// runtime); `crate::test_log` captures `info` and above, so the `debug`
// line of a repeated refusal is not seen here: `tests/api.rs` counts
// both levels.
#[tokio::test(flavor = "current_thread")]
async fn the_program_s_refusal_and_the_environment_s_each_warn_on_their_own() {
    use crate::plugins::{embedded_plugins, ManagerConfig, PluginManager};
    use smithagents_plugin_host::{CommandFinder, StaticSecrets};
    let fx = fixture(vec![a_turn()]).await;
    let bin = TempDir::new().unwrap();
    let claude = bin.path().join("claude");
    std::fs::write(
        &claude,
        "#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then echo '2.1.332 (Claude Code)'; fi\n",
    )
    .unwrap();
    std::fs::set_permissions(&claude, std::fs::Permissions::from_mode(0o755)).unwrap();
    let manager = PluginManager::start(
        fx.store.clone(),
        fx.bus.clone(),
        Arc::new(StaticSecrets(Default::default())),
        embedded_plugins(),
        ManagerConfig {
            commands: CommandFinder::new(vec![bin.path().into()]),
            ..ManagerConfig::default()
        },
    )
    .await
    .unwrap();
    let source = SwitchedEnv::new();
    let svc = fx.svc_with(
        Arc::new(fx.harness.clone()),
        fx.svc.limits(),
        Some(ProgramService::new(manager.clone())),
        Some(Arc::new(source.clone())),
    );
    source.fail(UNRESOLVED);
    let agent = svc.create_agent(fx.repo.id).await.unwrap();
    let (log, _capturing) = Log::capture();

    // The program's refusal warns first ...
    manager.set_enabled("claude-code", false).await.unwrap();
    let err = svc.send_message(agent.id, "hi".into()).await.unwrap_err();
    assert!(
        matches!(err, ServiceError::ProgramUnavailable(_)),
        "{err:?}"
    );
    // ... and does not hide the environment's first warning after it.
    manager.set_enabled("claude-code", true).await.unwrap();
    let err = svc.send_message(agent.id, "hi".into()).await.unwrap_err();
    assert!(
        matches!(err, ServiceError::AgentEnvUnresolved(_)),
        "{err:?}"
    );
    let id = agent.id.to_string();
    let warned = |class: &str| {
        log.lines(class)
            .iter()
            .filter(|line| line.contains("WARN") && line.contains(&id))
            .count()
    };
    assert_eq!(warned(PROGRAM_UNAVAILABLE_CLASS), 1);
    assert_eq!(warned(CLASS), 1);
}

// The same capture: `warn` lines only are seen. One agent id for every call,
// so only the program can tell the first refusal of Codex from the second of
// Claude Code.
#[tokio::test(flavor = "current_thread")]
async fn each_programs_held_refusal_warns_on_its_own() {
    let fx = fixture(vec![]).await;
    let agent = fx.svc.create_agent(fx.repo.id).await.unwrap();
    let (log, _capturing) = Log::capture();
    let refused = |program| {
        ServiceError::ProgramHeld(crate::program_hold::hold_sentence(
            program,
            smithagents_core::program::HoldReason::Failing,
            false,
        ))
    };
    for program in [
        AgentProgram::ClaudeCode,
        AgentProgram::Codex,
        AgentProgram::ClaudeCode,
    ] {
        fx.svc
            .log_held_refusal(agent.id, program, &refused(program));
    }
    let id = agent.id.to_string();
    let lines = log.lines(PROGRAM_HELD_CLASS);
    let warned = lines
        .iter()
        .filter(|line| line.contains("WARN") && line.contains(&id))
        .count();
    assert_eq!(warned, 2, "{lines:?}");
    // By class: no line holds a hold's sentence.
    for program in [AgentProgram::ClaudeCode, AgentProgram::Codex] {
        let sentence = refused(program).to_string();
        for line in log.lines("") {
            assert!(!line.contains(&sentence), "{line}");
        }
    }
}

#[tokio::test(flavor = "current_thread")]
async fn a_refusal_is_logged_by_its_class_at_warn_once_until_the_environment_resolves() {
    let fx = fixture(vec![a_turn()]).await;
    let a = fx.svc.create_agent(fx.repo.id).await.unwrap();
    let b = fx.svc.create_agent(fx.repo.id).await.unwrap();
    let source = SwitchedEnv::new();
    let svc = fx.svc_with(
        Arc::new(fx.harness.clone()),
        fx.svc.limits(),
        None,
        Some(Arc::new(source.clone())),
    );
    // A token pasted as a variable's name: the sentence names it, the
    // log never does.
    let pasted = "ghp_fake5ecret0000000000000000000000000000";
    source.fail(&format!(
        "the agent's environment could not be put together: {pasted} (the variable \
             {pasted}_POINTED is not set). See Settings, Secrets."
    ));
    let (log, _capturing) = Log::capture();

    // One flag for the service, not one for each agent.
    for id in [a.id, a.id, b.id] {
        let err = svc.send_message(id, "hi".into()).await.unwrap_err();
        assert!(err.to_string().contains(pasted), "{err}");
        assert_eq!(err.logged(), CLASS);
    }
    assert_eq!(
        (refusals_warned(&log, a.id), refusals_warned(&log, b.id)),
        (1, 0)
    );

    // An environment resolves: the next refusal is a warning again.
    source.give(&[]);
    assert_eq!(run_one_turn(&fx, &svc, a.id).await, AgentState::Done);
    source.fail(&format!(
        "the agent's environment could not be put together: {pasted} (the variable \
             {pasted}_POINTED is not set). See Settings, Secrets."
    ));
    svc.send_message(b.id, "hi".into()).await.unwrap_err();
    assert_eq!(refusals_warned(&log, b.id), 1);

    for line in log.lines("") {
        for held in ["ghp", "5ecret", "POINTED", "See Settings"] {
            assert!(!line.contains(held), "{held:?} is in the log: {line}");
        }
    }
}

// A branch or a folder of an intent's agent is named after text a model
// wrote, and git's own words quote it: the log gives a git error by its
// code. What a person reads is the error's message, as before.
#[test]
fn a_git_error_is_logged_by_its_code() {
    let named = "intent/a1-model-named-slug";
    let errors = [
        (GitError::BranchExists(named.into()), "branch_exists"),
        (
            GitError::WorktreeExists(PathBuf::from(format!("/path/to/{named}"))),
            "worktree_exists",
        ),
        (
            GitError::Command {
                stderr: format!("fatal: a branch named '{named}' already exists"),
            },
            "git_error",
        ),
        (GitError::NotInstalled, "git_not_installed"),
    ];
    for (error, code) in errors {
        let e = ServiceError::Git(error);
        assert_eq!(e.logged(), format!("git failed: {code}"));
        assert_eq!(e.status_and_code().1, code);
    }
    let e = ServiceError::Git(GitError::BranchExists(named.into()));
    assert!(e.to_string().contains(named), "the message is as before");
    // Another error is logged as its message.
    assert_eq!(
        ServiceError::TurnInProgress.logged(),
        "a turn is already in progress for this agent"
    );
}

#[test]
fn a_program_that_cannot_run_is_logged_by_class() {
    use crate::intents::IntentError;
    // The sentence of a flag's file that is gone names that file.
    let refused = ServiceError::ProgramUnavailable(
            "Claude Code is not installed on this runtime: nothing can run at /path/to/claude-dev, which the \
             daemon was given with --claude-bin. Install it there, then Check again in Settings, Agent defaults.".into());
    assert_eq!(refused.logged(), "the program cannot run here");
    assert_eq!(
        refused.status_and_code(),
        (StatusCode::CONFLICT, "program_unavailable")
    );
    assert_eq!(
        IntentError::from(refused).logged(),
        "the program cannot run here"
    );
    // An intent's own refusal is logged by its class too.
    let start = IntentError::ProgramUnavailable(
        "Claude Code is not installed on this runtime: nothing can run at /path/to/claude-dev."
            .into(),
    );
    assert_eq!(start.logged(), "the program cannot run here");
}

#[test]
fn a_push_credential_that_does_not_resolve_is_answered_with_its_sentence_and_logged_by_class() {
    use crate::intents::IntentError;
    let sentence = "the push credential could not be put together: container_git.token (its \
                    command failed (exit status 3)). See Settings, Secrets.";
    let refused = ServiceError::PushCredentialUnresolved(sentence.into());
    assert_eq!(
        refused.status_and_code(),
        (StatusCode::CONFLICT, "agent_env_unresolved")
    );
    assert_eq!(refused.to_string(), sentence);
    assert_eq!(
        refused.logged(),
        "the push credential could not be put together"
    );
    // An intent's start keeps the sentence for the person and logs the class.
    let start = IntentError::from(refused);
    assert_eq!(
        start.logged(),
        "the push credential could not be put together"
    );
}

#[tokio::test]
async fn an_agent_is_made_with_the_program_asked() {
    use crate::plugins::{embedded_plugins, ManagerConfig, PluginManager};
    use smithagents_plugin_host::{CommandFinder, StaticSecrets};
    let fx = fixture(vec![]).await;
    let bin = TempDir::new().unwrap();
    let claude = bin.path().join("claude");
    std::fs::write(
        &claude,
        "#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then echo '2.1.332 (Claude Code)'; fi\n",
    )
    .unwrap();
    std::fs::set_permissions(&claude, std::fs::Permissions::from_mode(0o755)).unwrap();
    let manager = PluginManager::start(
        fx.store.clone(),
        fx.bus.clone(),
        Arc::new(StaticSecrets(Default::default())),
        embedded_plugins(),
        ManagerConfig {
            commands: CommandFinder::new(vec![bin.path().into()]),
            ..ManagerConfig::default()
        },
    )
    .await
    .unwrap();
    let svc = fx.svc_with(
        Arc::new(fx.harness.clone()),
        fx.svc.limits(),
        Some(ProgramService::new(manager)),
        None,
    );
    for base in [None, Some("main")] {
        let agent = svc
            .create_agent_with_program(fx.repo.id, base, Some(AgentProgram::ClaudeCode), None)
            .await
            .unwrap();
        assert_eq!(agent.program, AgentProgram::ClaudeCode);
        assert_eq!(fx.agent(agent.id).await.program, AgentProgram::ClaudeCode);
    }
    // A program other than the default is kept too: with no program
    // status connected nothing is refused, so a Codex agent is made and
    // its stored row names Codex.
    let bare = fixture(vec![]).await;
    for base in [None, Some("main")] {
        let agent = bare
            .svc
            .create_agent_with_program(bare.repo.id, base, Some(AgentProgram::Codex), None)
            .await
            .unwrap();
        assert_eq!(agent.program, AgentProgram::Codex);
        assert_eq!(bare.agent(agent.id).await.program, AgentProgram::Codex);
    }
    // A program this build cannot run is refused before anything is made.
    let before = fx.store.list_agents(true).await.unwrap().len();
    let err = svc
        .create_agent_with_program(fx.repo.id, None, Some(AgentProgram::Codex), None)
        .await
        .unwrap_err();
    assert!(
        matches!(err, ServiceError::ProgramUnavailable(_)),
        "{err:?}"
    );
    assert_eq!(fx.store.list_agents(true).await.unwrap().len(), before);
}

#[tokio::test]
async fn agent_service_shutdown_cancels_and_drains_active_turn() {
    let harness = FakeHarness::scripted(vec![vec![HarnessEvent::TurnCompleted {
        session_id: "s1".into(),
        is_error: false,
        result_text: None,
    }]])
    .with_delay(Duration::from_secs(30));
    let fx = fixture(vec![]).await;
    let svc = fx.svc_with(Arc::new(harness), fx.svc.limits(), None, None);
    let agent = svc.create_agent(fx.repo.id).await.unwrap();
    let rx = fx.deltas.subscribe(agent.id);

    svc.send_message(agent.id, "long turn".into())
        .await
        .unwrap();
    assert_eq!(fx.tasks.active_count(), 1);

    assert!(svc.shutdown(Duration::from_secs(5)).await);
    assert_eq!(fx.tasks.active_count(), 0);
    drop(rx);
    fx.deltas.prune(agent.id);
    assert_eq!(fx.deltas.channel_count(), 0);
}

/// The quiet window: a program's open agents reserved and its start gate
/// closed while a change of its sign-in folder is saved.
mod quiet_window {
    use smithagents_core::intent::{CreateIntentRequest, SeedInput};
    use tokio::sync::Notify;

    use super::*;
    use crate::intents::{IntentService, IntentServiceConfig};

    const CLAUDE: AgentProgram = AgentProgram::ClaudeCode;
    const SHORT: Duration = Duration::from_millis(150);

    /// A source that counts what a window must keep a turn, a start or a
    /// polish pass from reaching.
    #[derive(Clone, Default)]
    struct CountingSource {
        checked: Arc<AtomicUsize>,
        noted: Arc<AtomicUsize>,
    }

    impl CountingSource {
        fn counts(&self) -> (usize, usize) {
            (
                self.checked.load(AtomicOrdering::SeqCst),
                self.noted.load(AtomicOrdering::SeqCst),
            )
        }
    }

    #[async_trait]
    impl AgentEnvSource for CountingSource {
        async fn container_git(&self) -> Result<Option<crate::secrets::GitCredential>, String> {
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
            _skip: &crate::secrets::SkipFn<'_>,
        ) -> Result<AgentEnv, EnvRefusal> {
            self.checked.fetch_add(1, AtomicOrdering::SeqCst);
            Ok(AgentEnv::default())
        }

        async fn note_turn(&self, _program: AgentProgram, _signal: TurnSignal) {
            self.noted.fetch_add(1, AtomicOrdering::SeqCst);
        }
    }

    /// A harness whose structured runs wait to be let go, so a polish pass
    /// is held inside its run.
    struct GatedPolish {
        inner: FakeHarness,
        reached: Arc<Notify>,
        release: Arc<Notify>,
    }

    #[async_trait]
    impl Harness for GatedPolish {
        async fn run_turn(
            &self,
            req: TurnRequest,
        ) -> Result<BoxStream<'static, HarnessEvent>, HarnessError> {
            self.inner.run_turn(req).await
        }

        async fn run_structured(
            &self,
            req: StructuredRequest,
        ) -> Result<StructuredResult, HarnessError> {
            self.reached.notify_one();
            self.release.notified().await;
            self.inner.run_structured(req).await
        }
    }

    async fn agent_of(fx: &Fx, program: AgentProgram) -> AgentId {
        let opts = CreateAgentOptions {
            program,
            ..CreateAgentOptions::default()
        };
        match fx.svc.create_agent_with(fx.repo.id, opts).await {
            Ok(agent) => agent.id,
            Err(e) => panic!("an agent of {program:?} could not be made: {e}"),
        }
    }

    async fn session_of(fx: &Fx, id: AgentId) -> Option<String> {
        fx.agent(id).await.harness_session_id
    }

    /// Waits until agent `id` is released (its turn's reservation is
    /// dropped, after the program's end was told).
    async fn until_released(svc: &AgentService, id: AgentId) {
        let released = tokio::time::timeout(TURN_TIMEOUT, async {
            while svc.turn_in_flight(id) {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await;
        assert!(released.is_ok(), "the agent was not released in time");
    }

    fn intents_over(fx: &Fx, svc: &AgentService, harness: Arc<dyn Harness>) -> IntentService {
        IntentService::new(IntentServiceConfig {
            store: fx.store.clone(),
            bus: fx.bus.clone(),
            harness,
            agents: svc.clone(),
            paths: fx.paths.clone(),
            kicker: None,
            tasks: fx.tasks.clone(),
        })
    }

    /// An after-environment hook that says it was reached and waits to be
    /// let go.
    fn hold_at_the_hook(intents: &IntentService) -> (Arc<Notify>, Arc<Notify>) {
        let reached = Arc::new(Notify::new());
        let release = Arc::new(Notify::new());
        let (said, waits) = (Arc::clone(&reached), Arc::clone(&release));
        intents.set_after_env_hook(Some(Arc::new(move |_id| {
            let (said, waits) = (Arc::clone(&said), Arc::clone(&waits));
            async move {
                said.notify_one();
                waits.notified().await;
            }
            .boxed()
        })));
        (reached, release)
    }

    async fn arrived(reached: &Notify) {
        let said = tokio::time::timeout(TURN_TIMEOUT, reached.notified()).await;
        assert!(said.is_ok(), "the start did not reach its hook in time");
    }

    #[tokio::test]
    async fn quiet_program_reserves_only_open_host_agents_of_that_program() {
        let fx = fixture(vec![a_turn(), a_turn()]).await;
        let a1 = agent_of(&fx, CLAUDE).await;
        let a2 = agent_of(&fx, CLAUDE).await;
        let codex = agent_of(&fx, AgentProgram::Codex).await;
        let closed = agent_of(&fx, CLAUDE).await;
        fx.svc.close_agent(closed).await.unwrap();

        let quiet = fx.svc.quiet_program(CLAUDE).await.unwrap();
        for id in [a1, a2] {
            let sent = fx.svc.send_message(id, "hi".into()).await.unwrap_err();
            assert!(matches!(sent, ServiceError::TurnInProgress), "{sent:?}");
            assert!(fx.messages(id).await.is_empty(), "nothing is kept");
            let close = fx.svc.close_agent(id).await.unwrap_err();
            assert!(matches!(close, ServiceError::TurnInProgress), "{close:?}");
        }
        {
            let reserved = fx.svc.inner.reserved();
            assert!(!reserved.agents.contains_key(&codex), "another program");
            assert!(!reserved.agents.contains_key(&closed), "a closed agent");
            assert_eq!(reserved.agents.len(), 2);
        }
        // Another program's agent is messaged as always.
        let mut rx = fx.live();
        fx.svc.send_message(codex, "go".into()).await.unwrap();
        until_turn_ends(&mut rx, codex).await;

        drop(quiet);
        fx.svc.send_message(a1, "go".into()).await.unwrap();
        until_turn_ends(&mut rx, a1).await;
        until_released(&fx.svc, a1).await;
        fx.svc.close_agent(a2).await.unwrap();
    }

    #[tokio::test]
    async fn quiet_program_refuses_without_taking_any_when_one_is_busy() {
        let fx = fixture(vec![]).await;
        let busy = agent_of(&fx, CLAUDE).await;
        let idle = agent_of(&fx, CLAUDE).await;
        let turn = fx.svc.reserve(busy, Slot::Turn).unwrap();

        let refused = fx.svc.quiet_program(CLAUDE).await.err();
        assert!(
            matches!(refused, Some(ServiceError::TurnInProgress)),
            "{refused:?}"
        );
        assert_eq!(fx.svc.inner.reserved().agents.len(), 1, "none taken");
        assert!(
            fx.svc.reserve(idle, Slot::Turn).is_ok(),
            "the idle one is free"
        );
        // The gate was not left closed by the refusal.
        tokio::time::timeout(SHORT, fx.svc.start_gate(CLAUDE))
            .await
            .expect("the gate is open");

        drop(turn);
        fx.svc.quiet_program(CLAUDE).await.unwrap();
    }

    #[tokio::test]
    async fn quiet_program_refuses_while_a_start_gate_is_held() {
        let fx = fixture(vec![]).await;
        let id = agent_of(&fx, CLAUDE).await;
        let gate = fx.svc.start_gate(CLAUDE).await;
        let refused = fx.svc.quiet_program(CLAUDE).await.err();
        assert!(
            matches!(refused, Some(ServiceError::TurnInProgress)),
            "{refused:?}"
        );
        assert!(fx.svc.inner.reserved().agents.is_empty(), "none taken");
        // Another program's window is not this one's.
        fx.svc.quiet_program(AgentProgram::Codex).await.unwrap();

        drop(gate);
        fx.svc.quiet_program(CLAUDE).await.unwrap();
        assert!(!fx.svc.turn_in_flight(id));
    }

    #[tokio::test]
    async fn a_start_waits_at_a_closed_gate_and_proceeds_after() {
        let fx = fixture(vec![]).await;
        let quiet = fx.svc.quiet_program(CLAUDE).await.unwrap();
        assert!(
            tokio::time::timeout(SHORT, fx.svc.start_gate(CLAUDE))
                .await
                .is_err(),
            "a start of the program waits"
        );
        tokio::time::timeout(SHORT, fx.svc.start_gate(AgentProgram::Agy))
            .await
            .expect("another program's start does not");

        let svc = fx.svc.clone();
        let waiting = tokio::spawn(async move { svc.start_gate(CLAUDE).await });
        tokio::time::sleep(SHORT).await;
        assert!(!waiting.is_finished());
        drop(quiet);
        let gate = tokio::time::timeout(TURN_TIMEOUT, waiting)
            .await
            .expect("the start proceeds after the window")
            .unwrap();
        drop(gate);
    }

    #[tokio::test]
    async fn a_turn_asked_in_the_window_is_refused_and_reaches_neither_the_environment_nor_note_turn(
    ) {
        let fx = fixture(vec![a_turn()]).await;
        let source = CountingSource::default();
        let svc = fx.svc_with(
            Arc::new(fx.harness.clone()),
            fx.svc.limits(),
            None,
            Some(Arc::new(source.clone())),
        );
        let agent = svc.create_agent(fx.repo.id).await.unwrap();
        let quiet = svc.quiet_program(CLAUDE).await.unwrap();

        let err = svc.send_message(agent.id, "hi".into()).await.unwrap_err();
        assert!(matches!(err, ServiceError::TurnInProgress), "{err:?}");
        assert_eq!(
            err.status_and_code(),
            (StatusCode::CONFLICT, "turn_in_progress")
        );
        assert_eq!(source.counts(), (0, 0), "nothing was read, nothing told");
        assert!(fx.messages(agent.id).await.is_empty());
        assert!(fx.harness.requests().is_empty());

        drop(quiet);
        let mut rx = fx.live();
        svc.send_message(agent.id, "hi".into()).await.unwrap();
        until_turn_ends(&mut rx, agent.id).await;
        until_released(&svc, agent.id).await;
        assert_eq!(source.counts(), (1, 1), "after the window it does both");
    }

    #[tokio::test]
    async fn the_window_never_counts_as_a_running_turn() {
        let fx = fixture(vec![]).await;
        let a = agent_of(&fx, CLAUDE).await;
        let plain = add_plain(&fx, "notes").await;
        let in_place = fx.svc.create_agent(plain.id).await.unwrap().id;
        let _quiet = fx.svc.quiet_program(CLAUDE).await.unwrap();
        // The count the limits, the daemon's idle check and the status bar
        // read, and the one a turn's route reads.
        assert_eq!(fx.svc.running_agent_count(), 0);
        assert!(!fx.svc.turn_in_flight(a));
        assert!(!fx.svc.turn_in_flight(in_place));
        assert!(!fx.svc.folder_busy(plain.id), "no folder is claimed");
    }

    #[tokio::test]
    async fn forgetting_the_sessions_clears_open_agents_of_the_program_only_and_frees_the_window() {
        let fx = fixture(vec![a_turn()]).await;
        let a1 = agent_of(&fx, CLAUDE).await;
        let a2 = agent_of(&fx, CLAUDE).await;
        let codex = agent_of(&fx, AgentProgram::Codex).await;
        let closed = agent_of(&fx, CLAUDE).await;
        for id in [a1, a2, codex, closed] {
            fx.store.set_harness_session(id, "s1").await.unwrap();
        }
        fx.svc.close_agent(closed).await.unwrap();
        fx.store
            .append_message(a1, Role::User, "kept")
            .await
            .unwrap();

        // The window's agents are what the store forgets, through the call
        // the route's save makes (a setting and the sessions in one
        // transaction); the window is then given back by its drop.
        let quiet = fx.svc.quiet_program(CLAUDE).await.unwrap();
        assert_eq!(quiet.agents().len(), 2, "the open agents of the program");
        fx.store
            .set_setting_forgetting_sessions("a_setting", &1, quiet.agents())
            .await
            .unwrap();
        drop(quiet);

        assert_eq!(session_of(&fx, a1).await, None);
        assert_eq!(session_of(&fx, a2).await, None);
        assert_eq!(session_of(&fx, codex).await.as_deref(), Some("s1"));
        assert_eq!(session_of(&fx, closed).await.as_deref(), Some("s1"));
        assert!(
            fx.svc.inner.reserved().agents.is_empty(),
            "every slot freed"
        );
        tokio::time::timeout(SHORT, fx.svc.start_gate(CLAUDE))
            .await
            .expect("the gate is open");
        assert_eq!(
            fx.messages(a1).await,
            [(Role::User, "kept".to_string())],
            "no message is touched"
        );
    }

    /// An open container agent of `program`, its row written as the making
    /// leaves it (no engine is needed: nothing runs it here), with a
    /// session.
    async fn container_agent_of(fx: &Fx, program: AgentProgram) -> AgentId {
        let host = fx.agent(agent_of(fx, program).await).await;
        let agent = Agent {
            id: AgentId::new(),
            name: format!("{}-in-a-container", host.name),
            isolation: Isolation::Container,
            branch: Some("intent/in-a-container".into()),
            harness_session_id: Some("in-its-volume".into()),
            ..host.clone()
        };
        match fx.store.insert_agent(&agent).await {
            Ok(()) => {}
            Err(e) => panic!("the container agent could not be stored: {e}"),
        }
        match fx.svc.close_agent(host.id).await {
            Ok(_) => {}
            Err(e) => panic!("the host agent could not be closed: {e}"),
        }
        agent.id
    }

    // Decision 182 (c): a container agent's session lives in its home
    // volume, which a change of this machine's sign-in folder never touches,
    // so the window neither reserves it nor forgets its session.
    #[tokio::test]
    async fn the_window_reserves_and_forgets_host_agents_only_and_a_container_agent_keeps_its_session(
    ) {
        let fx = fixture(vec![]).await;
        let host = agent_of(&fx, CLAUDE).await;
        fx.store.set_harness_session(host, "s1").await.unwrap();
        let container = container_agent_of(&fx, CLAUDE).await;

        let quiet = fx.svc.quiet_program(CLAUDE).await.unwrap();
        assert_eq!(quiet.agents(), [host], "the host agent alone");
        assert_eq!(
            fx.svc.inner.reserved().agents.get(&container),
            None,
            "the container agent is not reserved"
        );
        fx.store
            .set_setting_forgetting_sessions("a_setting", &1, quiet.agents())
            .await
            .unwrap();
        drop(quiet);

        assert_eq!(session_of(&fx, host).await, None);
        assert_eq!(
            session_of(&fx, container).await.as_deref(),
            Some("in-its-volume")
        );
        // The store forgets no container agent's session even when given
        // its id.
        fx.store
            .set_setting_forgetting_sessions("a_setting", &2, &[container])
            .await
            .unwrap();
        assert_eq!(
            session_of(&fx, container).await.as_deref(),
            Some("in-its-volume")
        );
    }

    #[tokio::test]
    async fn the_window_is_released_by_a_drop_a_panic_and_a_dropped_future() {
        let fx = fixture(vec![]).await;
        let a = agent_of(&fx, CLAUDE).await;
        let free = |svc: &AgentService| {
            let slots = svc.inner.reserved().agents.is_empty();
            slots && !svc.turn_in_flight(a)
        };

        // An early return (an error) drops it.
        let quiet = fx.svc.quiet_program(CLAUDE).await.unwrap();
        assert!(!free(&fx.svc));
        drop(quiet);
        assert!(free(&fx.svc));
        tokio::time::timeout(SHORT, fx.svc.start_gate(CLAUDE))
            .await
            .expect("the gate is open");

        // A panic while it is held.
        let quiet = fx.svc.quiet_program(CLAUDE).await.unwrap();
        let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
            let _held = quiet;
            panic!("a panic while the window is held");
        }));
        assert!(panicked.is_err());
        assert!(free(&fx.svc));
        tokio::time::timeout(SHORT, fx.svc.start_gate(CLAUDE))
            .await
            .expect("the gate is open after a panic");

        // A future dropped in the middle of it (the caller stopped waiting).
        let svc = fx.svc.clone();
        let dropped = tokio::time::timeout(SHORT, async move {
            let _held = svc.quiet_program(CLAUDE).await.unwrap();
            std::future::pending::<()>().await;
        })
        .await;
        assert!(dropped.is_err(), "the future was still waiting");
        assert!(free(&fx.svc));
        fx.svc.quiet_program(CLAUDE).await.unwrap();
    }

    #[tokio::test]
    async fn quiet_program_refuses_while_a_start_is_held_at_the_hook_and_succeeds_once_it_is_released(
    ) {
        let fx = fixture(vec![a_turn()]).await;
        let intents = intents_over(&fx, &fx.svc, Arc::new(fx.harness.clone()));
        let (reached, release) = hold_at_the_hook(&intents);
        let intent = intent_in(fx.repo.id, "held", IntentState::Complete, false);
        insert_intent(&fx.store, &intent).await;
        let sending = {
            let (intents, id) = (intents.clone(), intent.id);
            tokio::spawn(async move { intents.send(id).await })
        };
        arrived(&reached).await;

        // The start holds the gate: the window refuses and takes nothing.
        let refused = fx.svc.quiet_program(CLAUDE).await.err();
        assert!(
            matches!(refused, Some(ServiceError::TurnInProgress)),
            "{refused:?}"
        );
        assert!(fx.svc.inner.reserved().agents.is_empty(), "none taken");

        release.notify_one();
        let sent = tokio::time::timeout(TURN_TIMEOUT, sending)
            .await
            .expect("the start did not end after its hook was released")
            .unwrap()
            .unwrap();
        let agent = sent.agent_id.expect("the start made its agent");
        until_released(&fx.svc, agent).await;
        // The start ended and so did its turn: now the window is given.
        fx.svc.quiet_program(CLAUDE).await.unwrap();
    }

    #[tokio::test]
    async fn an_intent_start_waits_at_a_closed_gate_and_runs_after_the_window() {
        let fx = fixture(vec![a_turn()]).await;
        let intents = intents_over(&fx, &fx.svc, Arc::new(fx.harness.clone()));
        let (reached, release) = hold_at_the_hook(&intents);
        let intent = intent_in(fx.repo.id, "waits", IntentState::Complete, false);
        insert_intent(&fx.store, &intent).await;
        let quiet = fx.svc.quiet_program(CLAUDE).await.unwrap();
        let sending = {
            let (intents, id) = (intents.clone(), intent.id);
            tokio::spawn(async move { intents.send(id).await })
        };

        assert!(
            tokio::time::timeout(SHORT, reached.notified())
                .await
                .is_err(),
            "the start did not get past the gate"
        );
        assert!(fx.svc.inner.reserved().agents.is_empty());
        assert!(fx.store.list_agents(false).await.unwrap().is_empty());

        drop(quiet);
        arrived(&reached).await;
        release.notify_one();
        let sent = tokio::time::timeout(TURN_TIMEOUT, sending)
            .await
            .expect("the start did not end after the window was given back")
            .unwrap()
            .unwrap();
        assert_eq!(sent.state, IntentState::Sent);
        until_released(&fx.svc, sent.agent_id.unwrap()).await;
    }

    #[tokio::test]
    async fn a_polish_pass_holds_the_gate_from_before_its_environment_until_its_run_ends() {
        let fx = fixture(vec![]).await;
        let source = CountingSource::default();
        let svc = fx.svc_with(
            Arc::new(fx.harness.clone()),
            fx.svc.limits(),
            None,
            Some(Arc::new(source.clone())),
        );
        let (reached, release) = (Arc::new(Notify::new()), Arc::new(Notify::new()));
        fx.harness
            .script_structured(vec![Err(HarnessError::Failed("not a polish".into()))]);
        let gated = GatedPolish {
            inner: fx.harness.clone(),
            reached: Arc::clone(&reached),
            release: Arc::clone(&release),
        };
        let intents = intents_over(&fx, &svc, Arc::new(gated));

        // A pass that begins in the window waits, and reads no environment.
        let quiet = svc.quiet_program(CLAUDE).await.unwrap();
        let request = CreateIntentRequest {
            repo_id: Some(fx.repo.id),
            kind: None,
            seed: SeedInput::Text("fix the thing".into()),
        };
        intents.create(request).await.unwrap();
        assert!(
            tokio::time::timeout(SHORT, reached.notified())
                .await
                .is_err(),
            "the pass did not get past the gate"
        );
        assert_eq!(source.counts(), (0, 0));

        // Once the window is given it runs, and while its run is on, no
        // window is.
        drop(quiet);
        arrived(&reached).await;
        assert_eq!(source.counts().0, 1);
        let refused = svc.quiet_program(CLAUDE).await.err();
        assert!(
            matches!(refused, Some(ServiceError::TurnInProgress)),
            "{refused:?}"
        );
        release.notify_one();
        tokio::time::timeout(TURN_TIMEOUT, async {
            loop {
                match svc.quiet_program(CLAUDE).await {
                    Ok(_window) => break,
                    Err(_) => tokio::time::sleep(Duration::from_millis(5)).await,
                }
            }
        })
        .await
        .expect("the pass ended and gave the gate back");
    }
}

mod turn_modes {
    use smithagents_core::agent::{TurnMode, KEY_SOURCE_NOTICE, MODE_UNAVAILABLE};
    use smithagents_core::sandbox::AgentSandbox;

    use super::*;
    use crate::harness::{KeySource, SignInReading};
    use crate::intents::{IntentService, IntentServiceConfig};

    fn reply(words: &str) -> Vec<HarnessEvent> {
        vec![started("s1"), text(words), completed("s1", None)]
    }

    /// A turn whose init line said where its key came from.
    fn signed(source: KeySource, words: &str) -> Vec<HarnessEvent> {
        let mut turn = vec![HarnessEvent::SignIn(SignInReading::KeySource(source))];
        turn.extend(reply(words));
        turn
    }

    async fn stored_modes(fx: &Fx, id: AgentId) -> Vec<(Role, Option<TurnMode>)> {
        fx.store
            .list_messages(id, 0, 1000)
            .await
            .unwrap_or_else(|e| panic!("no messages: {e}"))
            .into_iter()
            .map(|m| (m.role, m.mode))
            .collect()
    }

    async fn say(fx: &Fx, id: AgentId, words: &str, mode: TurnMode) {
        say_through(&fx.svc, fx, id, words, mode).await;
    }

    /// As `say`, through `svc`, a service over `fx`'s store and bus.
    async fn say_through(svc: &AgentService, fx: &Fx, id: AgentId, words: &str, mode: TurnMode) {
        let mut rx = fx.live();
        svc.send_message_as(id, words.into(), mode)
            .await
            .unwrap_or_else(|e| panic!("the message was refused: {e}"));
        until_turn_ends(&mut rx, id).await;
    }

    #[tokio::test]
    async fn a_turn_carries_its_mode_to_the_program() {
        let fx = fixture(vec![reply("planned"), reply("done")]).await;
        let agent = fx.svc.create_agent(fx.repo.id).await.unwrap();
        let mut rx = fx.live();

        let sent = fx
            .svc
            .send_message_as(agent.id, "hi".into(), TurnMode::Plan)
            .await
            .unwrap();
        assert_eq!(sent.mode, Some(TurnMode::Plan));
        let seen = until_turn_ends(&mut rx, agent.id).await;
        let appended = seen.iter().find_map(|kind| match kind {
            EventKind::MessageAppended(m) if m.id == sent.id => Some(m.mode),
            _ => None,
        });
        assert_eq!(appended, Some(Some(TurnMode::Plan)), "the event's message");
        assert_eq!(fx.harness.requests()[0].mode, TurnMode::Plan);

        let sent = fx.svc.send_message(agent.id, "hi".into()).await.unwrap();
        assert_eq!(sent.mode, Some(TurnMode::Agent));
        until_turn_ends(&mut rx, agent.id).await;
        assert_eq!(fx.harness.requests()[1].mode, TurnMode::Agent);
        assert_eq!(
            stored_modes(&fx, agent.id).await,
            [
                (Role::User, Some(TurnMode::Plan)),
                (Role::Assistant, None),
                (Role::User, Some(TurnMode::Agent)),
                (Role::Assistant, None),
            ]
        );
    }

    #[tokio::test]
    async fn an_intent_s_turns_stay_agent() {
        let fx = fixture(vec![reply("started")]).await;
        let intents = IntentService::new(IntentServiceConfig {
            store: fx.store.clone(),
            bus: fx.bus.clone(),
            harness: Arc::new(fx.harness.clone()),
            agents: fx.svc.clone(),
            paths: fx.paths.clone(),
            kicker: None,
            tasks: fx.tasks.clone(),
        });
        let intent = intent_in(fx.repo.id, "stays-agent", IntentState::Complete, false);
        insert_intent(&fx.store, &intent).await;
        let mut rx = fx.live();
        let sent = intents.send(intent.id).await.unwrap();
        let agent = sent.agent_id.expect("the start made its agent");
        until_turn_ends(&mut rx, agent).await;
        assert_eq!(fx.harness.requests()[0].mode, TurnMode::Agent);
        assert_eq!(
            stored_modes(&fx, agent).await[0],
            (Role::User, Some(TurnMode::Agent)),
            "the brief is the person's message, kept as Agent"
        );
    }

    #[tokio::test]
    async fn ask_and_plan_are_refused_for_a_strands_box_agent() {
        let fx = fixture(vec![reply("never")]).await;
        let host = fx.svc.create_agent(fx.repo.id).await.unwrap();
        let boxed = Agent {
            id: AgentId::new(),
            name: format!("{}-in-a-box", host.name),
            sandbox: Some(AgentSandbox {
                provider: SandboxKind::StrandsBox,
                policy: None,
            }),
            ..host
        };
        fx.store.insert_agent(&boxed).await.unwrap();

        let refused = fx
            .svc
            .send_message_as(boxed.id, "hi".into(), TurnMode::Plan)
            .await
            .unwrap_err();
        assert!(
            matches!(refused, ServiceError::ModeUnavailable),
            "{refused:?}"
        );
        assert_eq!(
            refused.status_and_code(),
            (StatusCode::CONFLICT, "mode_unavailable")
        );
        assert_eq!(refused.to_string(), MODE_UNAVAILABLE);
        assert!(fx.harness.requests().is_empty(), "no turn ran");
        assert!(fx.messages(boxed.id).await.is_empty(), "nothing was kept");
        // The reservation was let go: the next message is not refused as a
        // turn in progress.
        let again = fx
            .svc
            .send_message_as(boxed.id, "hi".into(), TurnMode::Ask)
            .await
            .unwrap_err();
        assert!(matches!(again, ServiceError::ModeUnavailable), "{again:?}");
        assert!(!fx.svc.turn_in_flight(boxed.id));
    }

    #[tokio::test]
    async fn an_ask_turn_under_another_key_source_says_so() {
        let fx = fixture(vec![
            signed(KeySource::ApiKeyHelper, "one"),
            signed(KeySource::None, "two"),
            signed(KeySource::ApiKeyHelper, "three"),
            signed(KeySource::None, "four"),
            signed(KeySource::None, "five"),
            signed(KeySource::AnthropicApiKey, "six"),
            vec![
                HarnessEvent::SignIn(SignInReading::KeySource(KeySource::None)),
                text("seven"),
                failed("boom"),
            ],
            signed(KeySource::ApiKeyHelper, "eight"),
        ])
        .await;
        let agent = fx.svc.create_agent(fx.repo.id).await.unwrap().id;
        let other = fx.svc.create_agent(fx.repo.id).await.unwrap().id;
        let notice = (Role::Assistant, KEY_SOURCE_NOTICE.to_string());
        let said = |messages: &[(Role, String)]| messages.iter().filter(|m| **m == notice).count();

        say(&fx, agent, "one", TurnMode::Agent).await;
        say(&fx, agent, "two", TurnMode::Ask).await;
        let messages = fx.messages(agent).await;
        assert_eq!(
            messages[messages.len() - 2..],
            [(Role::Assistant, "two".to_string()), notice.clone()],
            "the notice comes after the Ask turn's reply"
        );
        say(&fx, agent, "three", TurnMode::Ask).await;
        assert_eq!(
            said(&fx.messages(agent).await),
            1,
            "the Agent turn's source"
        );
        say(&fx, agent, "four", TurnMode::Ask).await;
        assert_eq!(
            said(&fx.messages(agent).await),
            1,
            "the same pair, said once"
        );
        say(&fx, other, "five", TurnMode::Plan).await;
        assert_eq!(
            said(&fx.messages(other).await),
            0,
            "no Agent turn of its own before it"
        );
        say(&fx, agent, "six", TurnMode::Agent).await;
        assert_eq!(
            said(&fx.messages(agent).await),
            1,
            "an Agent turn says nothing"
        );
        say(&fx, agent, "seven", TurnMode::Plan).await;
        let messages = fx.messages(agent).await;
        assert_eq!(
            messages[messages.len() - 2..],
            [
                (Role::Assistant, format!("{FAILURE_PREFIX}boom")),
                notice.clone()
            ],
            "a failed turn says it too, after its failure"
        );
        say(&fx, agent, "eight", TurnMode::Ask).await;
        let messages = fx.messages(agent).await;
        assert_eq!(
            messages.last(),
            Some(&notice),
            "the Agent turn's new source is the kept one"
        );
        assert_eq!(said(&messages), 3);

        assert!(fx.svc.inner.key_sources().is_kept(agent));
        fx.svc.close_agent(agent).await.unwrap();
        assert!(
            !fx.svc.inner.key_sources().is_kept(agent),
            "a closed agent's source is forgotten"
        );
    }

    #[tokio::test]
    async fn a_turn_given_another_sign_in_says_nothing() {
        use crate::plugins::{embedded_plugins, ManagerConfig, PluginManager};
        use smithagents_plugin_host::{CommandFinder, StaticSecrets};
        let fx = fixture(vec![
            signed(KeySource::ApiKeyHelper, "one"),
            signed(KeySource::None, "two"),
            signed(KeySource::ApiKeyHelper, "three"),
            signed(KeySource::None, "four"),
        ])
        .await;
        let bin = TempDir::new().unwrap();
        smithagents_test_support::shell_script(
            &bin.path().join("claude"),
            "if [ \"$1\" = \"--version\" ]; then echo '2.1.332 (Claude Code)'; fi",
        );
        let manager = PluginManager::start(
            fx.store.clone(),
            fx.bus.clone(),
            Arc::new(StaticSecrets(Default::default())),
            embedded_plugins(),
            ManagerConfig {
                commands: CommandFinder::new(vec![bin.path().into()]),
                ..ManagerConfig::default()
            },
        )
        .await
        .unwrap();
        let source = SwitchedEnv::new();
        let svc = fx.svc_with(
            Arc::new(fx.harness.clone()),
            fx.svc.limits(),
            Some(ProgramService::new(manager)),
            Some(Arc::new(source.clone())),
        );
        let agent = svc.create_agent(fx.repo.id).await.unwrap().id;
        let notice = (Role::Assistant, KEY_SOURCE_NOTICE.to_string());
        let said = |messages: &[(Role, String)]| messages.iter().filter(|m| **m == notice).count();

        // An Agent turn given one of Claude Code's sign-in variables (an
        // invented value), then an Ask turn not given it, under another
        // source: the sign-in changed, so the kept source is cleared.
        source.give(&[("CLAUDE_CODE_OAUTH_TOKEN", "sa-oauth-0000")]);
        say_through(&svc, &fx, agent, "one", TurnMode::Agent).await;
        source.give(&[]);
        say_through(&svc, &fx, agent, "two", TurnMode::Ask).await;
        assert_eq!(
            said(&fx.messages(agent).await),
            0,
            "the sign-in's change cleared the kept source"
        );
        // The control: under one sign-in, the same two sources say it.
        say_through(&svc, &fx, agent, "three", TurnMode::Agent).await;
        say_through(&svc, &fx, agent, "four", TurnMode::Ask).await;
        assert_eq!(said(&fx.messages(agent).await), 1, "the same sign-in");
        let envs: Vec<Vec<(String, String)>> = fx
            .harness
            .requests()
            .iter()
            .map(|request| given(&request.env))
            .collect();
        assert_eq!(
            envs,
            [
                given_one("CLAUDE_CODE_OAUTH_TOKEN", "sa-oauth-0000"),
                vec![],
                vec![],
                vec![]
            ],
            "the first turn alone was given the variable"
        );
    }
}
