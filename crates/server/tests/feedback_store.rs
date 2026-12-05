//! Migrations 0004 and 0005 (a repository's source control), the migration
//! that gives an intent's origin its kind and how the store keeps an origin
//! it cannot read, and the feedback columns and table in the store.

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use chrono::{DateTime, Utc};
use smithagents_core::action::RunFilter;
use smithagents_core::agent::{Repo, SourceControl};
use smithagents_core::feedback::{
    AttachmentKind, FeedbackAttachment, FeedbackKind, FeedbackOrigin, FeedbackRequest, IdeaPackage,
    SendAs, SubmissionId,
};
use smithagents_core::ids::{AgentId, IntentId, ItemId, RepoId};
use smithagents_core::intent::{
    Content, Intent, IntentFilter, IntentKind, IntentOrigin, IntentState, IntentVersion, Item,
    ItemStatus, Phase, Seed, SeedSource, VersionAuthor,
};
use smithagents_core::palette::palette;
use smithagents_core::plugin::RecordRef;
use smithagents_server::events::{DeltaHub, EventBus};
use smithagents_server::harness::fake::FakeHarness;
use smithagents_server::intents::{IntentService, IntentServiceConfig};
use smithagents_server::paths::Paths;
use smithagents_server::repo_coord::RepoCoordinator;
use smithagents_server::service::{AgentService, AgentServiceConfig};
use smithagents_server::store::{Store, StoreError, Submission};
use smithagents_server::tasks::TaskScope;
use sqlx::sqlite::SqliteConnectOptions;
use sqlx::SqlitePool;

fn time(s: &str) -> DateTime<Utc> {
    s.parse().unwrap()
}

fn repo(path: &str) -> Repo {
    Repo {
        id: RepoId::new(),
        path: path.into(),
        source_control: Some(SourceControl::Git {
            default_branch: "main".into(),
        }),
        created_at: Utc::now(),
    }
}

fn content(fixed: bool) -> Content {
    Content {
        title: "T".into(),
        kind: IntentKind::Bug,
        current_behavior: String::new(),
        questions: vec![],
        preconditions: vec![],
        criteria: vec![Item {
            id: ItemId::new(),
            text: "c".into(),
            status: ItemStatus::Accepted,
            edited: false,
            intent_ref: None,
            fixed,
        }],
        stories: vec![],
        depends_on: vec![],
    }
}

fn intent(repo_id: RepoId, slug: &str, fixed: bool) -> Intent {
    let now = Utc::now();
    Intent {
        id: IntentId::new(),
        repo_id,
        slug: slug.into(),
        state: IntentState::Draft,
        phase: Phase::Review,
        seed: Seed {
            source: SeedSource::Text,
            text: "seed".into(),
            kind: None,
        },
        content: content(fixed),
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
    }
}

fn first_version(i: &Intent) -> IntentVersion {
    IntentVersion {
        intent_id: i.id,
        version: 1,
        author: VersionAuthor::Seed,
        content: i.content.clone(),
        at: Utc::now(),
    }
}

fn origin(pr: Option<&str>) -> FeedbackOrigin {
    FeedbackOrigin {
        folder: "docs/issues/2026-11-26-x".into(),
        branch: "feedback/x".into(),
        commit: "abc123".into(),
        idea: Some(IdeaPackage {
            explainer: true,
            diagrams: false,
            demo_video: true,
            pr_url: pr.map(Into::into),
            not_done: None,
            implementation_intent_id: None,
            pr_commit: None,
            pr_pushed: false,
        }),
    }
}

#[tokio::test]
async fn a_database_from_0003_migrates_and_keeps_its_intents() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("old.db");
    let r = repo("/repos/old");
    let i = intent(r.id, "old", false);
    {
        let opts = SqliteConnectOptions::new()
            .filename(&db)
            .create_if_missing(true)
            .foreign_keys(true);
        let pool = SqlitePool::connect_with(opts).await.unwrap();
        let mut m = sqlx::migrate!("./migrations");
        m.migrations = m
            .migrations
            .iter()
            .filter(|x| x.version <= 3)
            .cloned()
            .collect::<Vec<_>>()
            .into();
        m.run(&pool).await.unwrap();
        sqlx::query("INSERT INTO repos (id, path, default_branch, created_at) VALUES (?, ?, ?, ?)")
            .bind(r.id.to_string())
            .bind("/repos/old")
            .bind("main")
            .bind("2026-11-26T10:00:00Z")
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO intents (id, repo_id, slug, state, phase_json, seed_json, \
             content_json, created_at, updated_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(i.id.to_string())
        .bind(r.id.to_string())
        .bind("old")
        .bind("draft")
        .bind(serde_json::to_string(&i.phase).unwrap())
        .bind(serde_json::to_string(&i.seed).unwrap())
        // an item stored before `fixed` existed has no such key
        .bind(
            serde_json::to_string(&i.content)
                .unwrap()
                .replace("\"fixed\":false,", ""),
        )
        .bind("2026-11-26T10:00:00Z")
        .bind("2026-11-26T10:00:00Z")
        .execute(&pool)
        .await
        .unwrap();
        pool.close().await;
    }
    let store = Store::open(&db).await.unwrap();
    let got = store.get_intent(i.id).await.unwrap().unwrap();
    assert_eq!(got.slug, "old");
    assert_eq!(got.base_branch, None);
    assert_eq!(got.origin, None);
    assert!(!got.content.criteria[0].fixed);
}

#[tokio::test]
async fn a_database_from_0004_migrates_its_repositories_to_git() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("old.db");
    let repo_id = RepoId::new();
    let (open_id, closed_id) = (AgentId::new(), AgentId::new());
    {
        let opts = SqliteConnectOptions::new()
            .filename(&db)
            .create_if_missing(true)
            .foreign_keys(true);
        let pool = SqlitePool::connect_with(opts).await.unwrap();
        let mut m = sqlx::migrate!("./migrations");
        m.migrations = m
            .migrations
            .iter()
            .filter(|x| x.version <= 4)
            .cloned()
            .collect::<Vec<_>>()
            .into();
        m.run(&pool).await.unwrap();
        // A quote in the name, so the migration must not build JSON by hand.
        sqlx::query("INSERT INTO repos (id, path, default_branch, created_at) VALUES (?, ?, ?, ?)")
            .bind(repo_id.to_string())
            .bind("/repos/old")
            .bind("it's-trunk")
            .bind("2026-11-26T10:00:00Z")
            .execute(&pool)
            .await
            .unwrap();
        for (id, name, branch, closed_at) in [
            (open_id, "Earth", "agent/earth-1", None),
            (closed_id, "Mars", "intent/x", Some("2026-11-26T11:00:00Z")),
        ] {
            sqlx::query(
                "INSERT INTO agents (id, name, color_json, repo_id, worktree_path, branch, \
                 harness_session_id, state, created_at, closed_at) \
                 VALUES (?, ?, ?, ?, ?, ?, NULL, 'idle', ?, ?)",
            )
            .bind(id.to_string())
            .bind(name)
            .bind(serde_json::to_string(&palette()[0]).unwrap())
            .bind(repo_id.to_string())
            .bind(format!("/worktrees/{name}"))
            .bind(branch)
            .bind("2026-11-26T10:00:00Z")
            .bind(closed_at)
            .execute(&pool)
            .await
            .unwrap();
        }
        pool.close().await;
    }
    let store = Store::open(&db).await.unwrap();
    let repos = store.list_repos().await.unwrap();
    assert_eq!(repos.len(), 1);
    assert_eq!(
        repos[0].source_control,
        Some(SourceControl::Git {
            default_branch: "it's-trunk".into()
        })
    );
    let open = store.get_agent(open_id).await.unwrap().unwrap();
    let closed = store.get_agent(closed_id).await.unwrap().unwrap();
    assert_eq!(open.branch.as_deref(), Some("agent/earth-1"));
    assert_eq!(closed.branch.as_deref(), Some("intent/x"));
    assert!(closed.closed_at.is_some());
}

/// A log writer that keeps everything written to it.
#[derive(Clone, Default)]
struct Captured(Arc<Mutex<Vec<u8>>>);

impl std::io::Write for Captured {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// The intent service a daemon's start builds over `store`, with its home
/// under `dir` and an agent program that is never run.
fn intent_service(store: &Store, dir: &Path) -> IntentService {
    let bus = EventBus::new(16);
    let deltas = DeltaHub::new();
    let tasks = TaskScope::new();
    let paths = Paths {
        home: dir.join("home"),
    };
    paths.ensure_dirs().unwrap();
    let harness = Arc::new(FakeHarness::scripted(vec![]));
    let agents = AgentService::new(AgentServiceConfig {
        store: store.clone(),
        bus: bus.clone(),
        deltas,
        harness: harness.clone(),
        paths: paths.clone(),
        quiet_after: Duration::from_secs(3600),
        tasks: tasks.clone(),
        repo_coord: RepoCoordinator::new(store.clone(), paths.clone()),
        limits: None,
        programs: None,
        agent_env: None,
    });
    IntentService::new(IntentServiceConfig {
        store: store.clone(),
        bus,
        harness,
        agents,
        paths,
        kicker: None,
        tasks,
    })
}

/// `origin_json` of intent `id`, as the row holds it.
async fn stored_origin(pool: &SqlitePool, id: IntentId) -> Option<String> {
    sqlx::query_scalar("SELECT origin_json FROM intents WHERE id = ?")
        .bind(id.to_string())
        .fetch_one(pool)
        .await
        .unwrap()
}

#[tokio::test]
async fn a_database_from_0007_keeps_its_feedback_origins() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("old.db");
    let repo_id = RepoId::new();
    let [without, plain, first_idea, later_idea, cut_short, not_an_origin] =
        std::array::from_fn(|_| IntentId::new());
    let implementation = IntentId::new();
    // Each origin as a daemon before the migration wrote it.
    const PLAIN: &str = r#"{"folder":"docs/issues/2026-11-26-x","branch":"feedback/2026-11-26-x","commit":"0123456789abcdef0123456789abcdef01234567"}"#;
    // An idea package from before "Open pull request" kept its commit.
    const FIRST_IDEA: &str = r#"{"folder":"docs/issues/2026-11-26-y","branch":"idea/y","commit":"89abcdef0123456789abcdef0123456789abcdef","idea":{"explainer":true,"diagrams":false,"demo_video":true,"pr_url":null,"not_done":null,"implementation_intent_id":null}}"#;
    // Its "Not done" is several lines of `explainer.md`, as serde wrote
    // them: escapes, and text that is not ASCII.
    let later_idea_json = format!(
        r#"{{"folder":"docs/issues/2026-11-26-z","branch":"idea/z","commit":"0123456789abcdef0123456789abcdef01234567","idea":{{"explainer":false,"diagrams":true,"demo_video":false,"pr_url":"https://github.com/octo/alpha/pull/3","not_done":"The demo did not record.\nThe recorder said \"no display\".\n\tTried again at the café: résumé — none.","implementation_intent_id":"{implementation}","pr_commit":"89abcdef0123456789abcdef0123456789abcdef","pr_pushed":true}}}}"#
    );
    // Edited by hand: cut short, and JSON that is not an origin.
    const CUT_SHORT: &str = r#"{"folder":"docs/issues/2026-11-26-w","bra"#;
    const NOT_AN_ORIGIN: &str = r#"{"folder":"docs/issues/2026-11-26-v"}"#;
    let rows = [
        (without, None),
        (plain, Some(PLAIN)),
        (first_idea, Some(FIRST_IDEA)),
        (later_idea, Some(later_idea_json.as_str())),
        (cut_short, Some(CUT_SHORT)),
        (not_an_origin, Some(NOT_AN_ORIGIN)),
    ];
    {
        let opts = SqliteConnectOptions::new()
            .filename(&db)
            .create_if_missing(true)
            .foreign_keys(true);
        let pool = SqlitePool::connect_with(opts).await.unwrap();
        // Every migration before this one, found by its name, not its number.
        let mut m = sqlx::migrate!("./migrations");
        let origin_kind = m
            .migrations
            .iter()
            .find(|x| x.description == "intent origin kind")
            .expect("the migration intent_origin_kind")
            .version;
        m.migrations = m
            .migrations
            .iter()
            .filter(|x| x.version < origin_kind)
            .cloned()
            .collect::<Vec<_>>()
            .into();
        m.run(&pool).await.unwrap();
        sqlx::query("INSERT INTO repos (id, path, source_control, created_at) VALUES (?, ?, ?, ?)")
            .bind(repo_id.to_string())
            .bind("/repos/old")
            .bind(r#"{"git":{"default_branch":"main"}}"#)
            .bind("2026-11-26T10:00:00Z")
            .execute(&pool)
            .await
            .unwrap();
        for (n, (id, origin_json)) in rows.iter().enumerate() {
            // The intent cut short was polishing, so the daemon's start reads it.
            let phase = if *id == cut_short {
                Phase::Polishing { pass: 1 }
            } else {
                Phase::Review
            };
            let i = intent(repo_id, "old", false);
            sqlx::query(
                "INSERT INTO intents (id, repo_id, slug, state, phase_json, seed_json, \
                 content_json, created_at, updated_at, origin_json) \
                 VALUES (?, ?, ?, 'draft', ?, ?, ?, ?, ?, ?)",
            )
            .bind(id.to_string())
            .bind(repo_id.to_string())
            .bind(format!("old-{n}"))
            .bind(serde_json::to_string(&phase).unwrap())
            .bind(serde_json::to_string(&i.seed).unwrap())
            .bind(serde_json::to_string(&i.content).unwrap())
            .bind("2026-11-26T10:00:00Z")
            .bind("2026-11-26T10:00:00Z")
            .bind(origin_json)
            .execute(&pool)
            .await
            .unwrap();
        }
        pool.close().await;
    }
    let captured = Captured::default();
    let writer = captured.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::TRACE)
        .with_ansi(false)
        .with_writer(move || writer.clone())
        .finish();
    let logging = tracing::subscriber::set_default(subscriber);

    let store = Store::open(&db).await.unwrap();

    let all: HashMap<IntentId, Intent> = store
        .list_intents(IntentFilter::default())
        .await
        .unwrap()
        .into_iter()
        .map(|i| (i.id, i))
        .collect();
    assert_eq!(
        all.len(),
        rows.len(),
        "an unreadable origin hides no intent"
    );
    assert_eq!(all[&without].origin, None);
    assert_eq!(
        all[&plain].feedback_origin(),
        Some(&FeedbackOrigin {
            folder: "docs/issues/2026-11-26-x".into(),
            branch: "feedback/2026-11-26-x".into(),
            commit: "0123456789abcdef0123456789abcdef01234567".into(),
            idea: None,
        })
    );
    assert_eq!(
        all[&first_idea].feedback_origin().unwrap().idea,
        Some(IdeaPackage {
            explainer: true,
            diagrams: false,
            demo_video: true,
            pr_url: None,
            not_done: None,
            implementation_intent_id: None,
            pr_commit: None,
            pr_pushed: false,
        })
    );
    let package = IdeaPackage {
        explainer: false,
        diagrams: true,
        demo_video: false,
        pr_url: Some("https://github.com/octo/alpha/pull/3".into()),
        not_done: Some(
            "The demo did not record.\nThe recorder said \"no display\".\n\tTried again at the café: résumé — none."
                .into(),
        ),
        implementation_intent_id: Some(implementation),
        pr_commit: Some("89abcdef0123456789abcdef0123456789abcdef".into()),
        pr_pushed: true,
    };
    assert_eq!(
        all[&later_idea].feedback_origin().unwrap().idea,
        Some(package)
    );
    assert_eq!(all[&later_idea].feedback_origin().unwrap().branch, "idea/z");
    for unreadable in [cut_short, not_an_origin] {
        assert_eq!(all[&unreadable].origin, None);
        assert_eq!(all[&unreadable].content.criteria[0].text, "c");
    }
    // The daemon's start reads the polishing one too.
    let polishing: Vec<IntentId> = store
        .intents_in_phase_polishing()
        .await
        .unwrap()
        .iter()
        .map(|i| i.id)
        .collect();
    assert_eq!(polishing, vec![cut_short]);
    for unreadable in [cut_short, not_an_origin] {
        assert_eq!(
            store.get_intent(unreadable).await.unwrap().unwrap().origin,
            None
        );
    }
    // Each unreadable origin is named by its intent, never by what it holds,
    // and once, however often it is read.
    drop(logging);
    let logs = String::from_utf8(captured.0.lock().unwrap().clone()).unwrap();
    for unreadable in [cut_short, not_an_origin] {
        let warnings = logs
            .lines()
            .filter(|l| {
                l.contains("WARN")
                    && l.contains("cannot be read")
                    && l.contains(&unreadable.to_string())
            })
            .count();
        assert_eq!(warnings, 1, "{logs}");
    }
    assert!(!logs.contains("docs/issues"), "{logs}");

    // A feedback origin is wrapped as it was, JSON that is not one too, and
    // text that is not JSON is kept as it is.
    let raw = SqlitePool::connect_with(SqliteConnectOptions::new().filename(&db))
        .await
        .unwrap();
    let wrapped = |inner: &str| Some(format!(r#"{{"feedback":{inner}}}"#));
    let expected = [
        (without, None),
        (plain, wrapped(PLAIN)),
        (first_idea, wrapped(FIRST_IDEA)),
        (later_idea, wrapped(&later_idea_json)),
        (cut_short, Some(CUT_SHORT.to_owned())),
        (not_an_origin, wrapped(NOT_AN_ORIGIN)),
    ];
    for (id, text) in &expected {
        assert_eq!(&stored_origin(&raw, *id).await, text);
    }

    // Opening it again runs nothing again.
    drop(store);
    let store = Store::open(&db).await.unwrap();
    for (id, text) in &expected {
        assert_eq!(&stored_origin(&raw, *id).await, text);
    }
    assert_eq!(
        store.get_intent(later_idea).await.unwrap().as_ref(),
        Some(&all[&later_idea])
    );

    // What a daemon's start runs next: the polishing intent becomes Failed,
    // and saving it keeps the text of its origin as it is.
    let intents = intent_service(&store, dir.path());
    assert_eq!(intents.recover().await.unwrap(), 1);
    let recovered = store.get_intent(cut_short).await.unwrap().unwrap();
    assert!(
        matches!(recovered.phase, Phase::Failed { pass: 1, .. }),
        "{:?}",
        recovered.phase
    );
    for (id, text) in &expected {
        assert_eq!(&stored_origin(&raw, *id).await, text);
    }

    // An intent saved with a record origin reads back with it.
    let mut from_record = all[&without].clone();
    from_record.origin = Some(IntentOrigin::Record(RecordRef {
        plugin_id: "github".into(),
        resource: "issue".into(),
        id: "github.com/octo/alpha#7".into(),
    }));
    store.save_intent(&from_record).await.unwrap();
    assert_eq!(store.get_intent(without).await.unwrap(), Some(from_record));
    assert_eq!(
        stored_origin(&raw, without).await.as_deref(),
        Some(
            r#"{"record":{"plugin_id":"github","resource":"issue","id":"github.com/octo/alpha#7"}}"#
        )
    );
    raw.close().await;
}

#[tokio::test]
async fn a_database_from_0008_gains_an_empty_table_of_runs() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("old.db");
    let at = time("2026-11-26T10:00:00Z");
    let r = Repo {
        created_at: at,
        ..repo("/repos/old")
    };
    let i = Intent {
        created_at: at,
        updated_at: at,
        origin: Some(IntentOrigin::Record(RecordRef {
            plugin_id: "github".into(),
            resource: "issue".into(),
            id: "github.com/octo/alpha#7".into(),
        })),
        ..intent(r.id, "old", false)
    };
    {
        let opts = SqliteConnectOptions::new()
            .filename(&db)
            .create_if_missing(true)
            .foreign_keys(true);
        let pool = SqlitePool::connect_with(opts).await.unwrap();
        // Every migration before this one, found by its name, not its number.
        let mut m = sqlx::migrate!("./migrations");
        let action_runs = m
            .migrations
            .iter()
            .find(|x| x.description == "action runs")
            .expect("the migration action_runs")
            .version;
        m.migrations = m
            .migrations
            .iter()
            .filter(|x| x.version < action_runs)
            .cloned()
            .collect::<Vec<_>>()
            .into();
        m.run(&pool).await.unwrap();
        sqlx::query("INSERT INTO repos (id, path, source_control, created_at) VALUES (?, ?, ?, ?)")
            .bind(r.id.to_string())
            .bind("/repos/old")
            .bind(r#"{"git":{"default_branch":"main"}}"#)
            .bind("2026-11-26T10:00:00Z")
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO intents (id, repo_id, slug, state, phase_json, seed_json, \
             content_json, created_at, updated_at, origin_json) \
             VALUES (?, ?, 'old', 'draft', ?, ?, ?, ?, ?, ?)",
        )
        .bind(i.id.to_string())
        .bind(r.id.to_string())
        .bind(serde_json::to_string(&i.phase).unwrap())
        .bind(serde_json::to_string(&i.seed).unwrap())
        .bind(serde_json::to_string(&i.content).unwrap())
        .bind("2026-11-26T10:00:00Z")
        .bind("2026-11-26T10:00:00Z")
        .bind(serde_json::to_string(i.origin.as_ref().unwrap()).unwrap())
        .execute(&pool)
        .await
        .unwrap();
        pool.close().await;
    }
    let store = Store::open(&db).await.unwrap();

    // Its rows read as before.
    assert_eq!(store.list_repos().await.unwrap(), vec![r]);
    assert_eq!(store.get_intent(i.id).await.unwrap(), Some(i.clone()));
    assert_eq!(
        store.list_intents(IntentFilter::default()).await.unwrap(),
        vec![i]
    );
    // And it holds no run.
    assert_eq!(
        store.action_runs(&RunFilter::default()).await.unwrap(),
        Some(vec![])
    );
    assert!(store.open_action_runs().await.unwrap().is_empty());
    let raw = SqlitePool::connect_with(SqliteConnectOptions::new().filename(&db))
        .await
        .unwrap();
    let runs: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM action_runs")
        .fetch_one(&raw)
        .await
        .unwrap();
    assert_eq!(runs, 0);
    raw.close().await;
}

#[tokio::test]
async fn base_branch_and_origin_round_trip() {
    let store = Store::open_in_memory().await.unwrap();
    let r = repo("/repos/a");
    store.insert_repo(&r).await.unwrap();
    let mut i = intent(r.id, "one", false);
    i.base_branch = Some("feedback/x".into());
    i.origin = Some(origin(None).into());
    store.insert_intent(&i, &first_version(&i)).await.unwrap();
    assert_eq!(store.get_intent(i.id).await.unwrap().unwrap(), i);

    i.base_branch = Some("idea/y".into());
    i.origin = Some(
        origin(Some(
            "https://github.com/smithagents-test-invalid/widgets/pull/1",
        ))
        .into(),
    );
    store.save_intent(&i).await.unwrap();
    let listed = store.list_intents(IntentFilter::default()).await.unwrap();
    assert_eq!(listed, vec![i.clone()]);

    // An origin, once stored, stays: a save without one is of an intent
    // whose stored origin this build could not read (cut short, or of a
    // kind a later build added), and must not erase it. Nothing clears an
    // origin on purpose.
    let kept = i.origin.clone();
    i.base_branch = None;
    i.origin = None;
    store.save_intent(&i).await.unwrap();
    let got = store.get_intent(i.id).await.unwrap().unwrap();
    assert_eq!((got.base_branch, got.origin), (None, kept));
}

#[tokio::test]
async fn an_origin_of_a_kind_this_build_does_not_know_is_kept() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("sa.db");
    let store = Store::open(&db).await.unwrap();
    let r = repo("/repos/a");
    store.insert_repo(&r).await.unwrap();
    let mut i = intent(r.id, "later", false);
    store.insert_intent(&i, &first_version(&i)).await.unwrap();
    // As a later build that added a kind of origin would store it.
    const LATER: &str = r#"{"later_kind":{"source":"alert","id":"a-1"}}"#;
    let raw = SqlitePool::connect_with(SqliteConnectOptions::new().filename(&db))
        .await
        .unwrap();
    sqlx::query("UPDATE intents SET origin_json = ? WHERE id = ?")
        .bind(LATER)
        .bind(i.id.to_string())
        .execute(&raw)
        .await
        .unwrap();
    let captured = Captured::default();
    let writer = captured.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::TRACE)
        .with_ansi(false)
        .with_writer(move || writer.clone())
        .finish();
    let logging = tracing::subscriber::set_default(subscriber);

    let read = store.get_intent(i.id).await.unwrap().unwrap();
    assert_eq!(read.origin, None);
    assert_eq!(read, i, "the rest of the intent reads as stored");
    // Saved with a change of its title and of its state, on both ways an
    // intent is saved.
    i.content.title = "Renamed".into();
    i.state = IntentState::Complete;
    store.save_intent(&i).await.unwrap();
    assert_eq!(stored_origin(&raw, i.id).await.as_deref(), Some(LATER));
    i.content.title = "Renamed again".into();
    let mut v = first_version(&i);
    v.author = VersionAuthor::Polish1;
    store.save_intent_with_version(&i, &v).await.unwrap();
    assert_eq!(stored_origin(&raw, i.id).await.as_deref(), Some(LATER));
    let listed = store.list_intents(IntentFilter::default()).await.unwrap();
    assert_eq!(listed, vec![i.clone()]);

    drop(logging);
    let logs = String::from_utf8(captured.0.lock().unwrap().clone()).unwrap();
    let warnings: Vec<&str> = logs
        .lines()
        .filter(|l| l.contains("WARN") && l.contains("cannot be read"))
        .collect();
    assert_eq!(warnings.len(), 1, "{logs}");
    assert!(warnings[0].contains(&i.id.to_string()), "{logs}");
    assert!(
        !logs.contains("later_kind") && !logs.contains("alert"),
        "{logs}"
    );
    raw.close().await;
}

#[tokio::test]
async fn a_fixed_item_round_trips_in_content_json() {
    let store = Store::open_in_memory().await.unwrap();
    let r = repo("/repos/a");
    store.insert_repo(&r).await.unwrap();
    let i = intent(r.id, "fixed", true);
    store.insert_intent(&i, &first_version(&i)).await.unwrap();
    let got = store.get_intent(i.id).await.unwrap().unwrap();
    assert!(got.content.criteria[0].fixed);
    assert_eq!(got, i);
}

fn submission(repo_id: RepoId) -> Submission {
    let id = SubmissionId::new();
    Submission {
        id,
        repo_id,
        request: FeedbackRequest {
            submission_id: id,
            main_idea: "Fix the zoom".into(),
            kind: FeedbackKind::Bug,
            repo_id,
            send_as: SendAs::GithubIssue,
            idea: None,
            app_version: "0.1.0".into(),
            platform: "macos".into(),
            attachments: vec![FeedbackAttachment {
                kind: AttachmentKind::Screenshot,
                original_name: "a.png".into(),
                boxes: vec![],
            }],
            public_acknowledged: false,
        },
        title: "Fix the zoom".into(),
        branch: "feedback/fix-the-zoom".into(),
        commit: "abc1234".into(),
        folder: "docs/issues/2026-11-26-fix-the-zoom".into(),
        pushed: false,
        intent_id: None,
        issue_url: None,
        created_at: time("2026-11-26T10:00:00Z"),
        updated_at: time("2026-11-26T10:00:00Z"),
    }
}

#[tokio::test]
async fn a_submission_round_trips_and_its_id_is_unique() {
    let store = Store::open_in_memory().await.unwrap();
    let r = repo("/repos/a");
    store.insert_repo(&r).await.unwrap();
    let i = intent(r.id, "made", false);
    store.insert_intent(&i, &first_version(&i)).await.unwrap();

    let mut s = submission(r.id);
    assert_eq!(store.get_submission(s.id).await.unwrap(), None);
    store.insert_submission(&s).await.unwrap();
    assert_eq!(store.get_submission(s.id).await.unwrap(), Some(s.clone()));

    s.pushed = true;
    s.intent_id = Some(i.id);
    s.issue_url = Some("https://github.com/smithagents-test-invalid/widgets/issues/1".into());
    s.updated_at = time("2026-11-26T10:05:00Z");
    // fields the save does not own stay as inserted
    let mut tampered = s.clone();
    tampered.title = "other".into();
    store.save_submission(&tampered).await.unwrap();
    assert_eq!(store.get_submission(s.id).await.unwrap(), Some(s.clone()));

    let err = store.insert_submission(&s).await.unwrap_err();
    assert!(matches!(err, StoreError::Conflict(_)), "got {err:?}");
    assert_eq!(
        store.get_submission(SubmissionId::new()).await.unwrap(),
        None
    );
}
