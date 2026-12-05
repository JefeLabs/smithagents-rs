//! Scaling verification tests for Area 5: query plans, batched `apply_page`,
//! keyset pagination, `run_usage` generation cache & 30-day pruning, and
//! instance-scoped `UnreadableRuns` isolation.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::body::Body;
use axum::http::{header, Method, Request, StatusCode};
use chrono::{
    DateTime, FixedOffset, LocalResult, NaiveDate, NaiveDateTime, TimeDelta, TimeZone, Utc,
};
use http_body_util::BodyExt;
use serde_json::{json, Value};
use smithagents_core::agent::{Agent, AgentProgram, AgentState, Repo, SourceControl};
use smithagents_core::ids::{
    ActionBatchId, ActionRunId, AgentId, IntentId, ItemId, QuestionId, RepoId,
};
use smithagents_core::intent::{
    Answer, Content, Intent, IntentFilter, IntentKind, IntentState, IntentVersion, Item,
    ItemStatus, Phase, Question, QuestionOption, Seed, SeedSource, VersionAuthor,
};
use smithagents_core::limits::TurnUsage;
use smithagents_core::palette::palette;
use smithagents_plugin_host::{CommandFinder, StaticSecrets};
use smithagents_plugin_protocol::{Item as PluginItem, Manifest, SyncPage};
use smithagents_server::api::{router, AppState};
use smithagents_server::events::{DeltaHub, EventBus};
use smithagents_server::feedback::FeedbackService;
use smithagents_server::harness::fake::FakeHarness;
use smithagents_server::intents::{IntentService, IntentServiceConfig};
use smithagents_server::limits::{
    first_moment, FixedClock, LimitsMonitor, ScriptedProbe, WallClock,
};
use smithagents_server::paths::Paths;
use smithagents_server::plugins::{ManagerConfig, PluginManager};
use smithagents_server::queue::Scheduler;
use smithagents_server::repo_coord::RepoCoordinator;
use smithagents_server::secrets::SecretsService;
use smithagents_server::service::{AgentService, AgentServiceConfig};
use smithagents_server::store::{RunKind, RunUsageRow, Store};
use smithagents_server::tasks::TaskScope;
use sqlx::sqlite::{SqliteConnectOptions, SqliteConnection};
use sqlx::{ConnectOptions, Connection, Row};
use tempfile::TempDir;
use tower::ServiceExt;

fn ts_parse(s: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(s).unwrap().with_timezone(&Utc)
}

fn make_repo(path: &str) -> Repo {
    Repo {
        id: RepoId::new(),
        path: path.into(),
        source_control: Some(SourceControl::Git {
            default_branch: "main".into(),
        }),
        created_at: Utc::now(),
    }
}

fn make_agent(repo_id: RepoId, name: &str, created_at: DateTime<Utc>) -> Agent {
    Agent {
        id: AgentId::new(),
        name: name.into(),
        color: palette()[0],
        repo_id,
        worktree_path: format!("/tmp/wt/{name}").into(),
        branch: Some(format!("agent/{name}")),
        harness_session_id: Some("sess".into()),
        state: AgentState::Working,
        created_at,
        closed_at: None,
        intent_id: None,
        program: AgentProgram::ClaudeCode,
    }
}

fn make_intent(repo_id: RepoId, slug: &str, updated_at: DateTime<Utc>) -> Intent {
    Intent {
        id: IntentId::new(),
        repo_id,
        slug: slug.into(),
        state: IntentState::Draft,
        phase: Phase::Polishing { pass: 1 },
        seed: Seed {
            kind: None,
            source: SeedSource::Text,
            text: "seed".into(),
        },
        content: Content {
            title: slug.into(),
            kind: IntentKind::Bug,
            current_behavior: "broken".into(),
            questions: vec![Question {
                id: QuestionId::new(),
                text: "which?".into(),
                options: vec![QuestionOption {
                    id: "a".into(),
                    label: "A".into(),
                }],
                answer: Answer::Option {
                    option_id: "a".into(),
                },
            }],
            preconditions: vec![],
            criteria: vec![Item {
                id: ItemId::new(),
                text: "works".into(),
                status: ItemStatus::Accepted,
                edited: true,
                intent_ref: None,
                fixed: false,
            }],
            stories: vec![],
            depends_on: vec![],
        },
        agent_id: None,
        created_at: updated_at,
        updated_at,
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
        at: i.created_at,
    }
}

async fn explain(conn: &mut SqliteConnection, sql: &str) -> Vec<String> {
    sqlx::query(sqlx::AssertSqlSafe(format!("EXPLAIN QUERY PLAN {sql}")))
        .fetch_all(conn)
        .await
        .unwrap()
        .into_iter()
        .map(|row| row.get::<String, _>("detail"))
        .collect()
}

fn assert_uses_index(steps: &[String], table: &str, index: &str, label: &str) {
    assert!(
        steps.iter().any(|s| {
            s.contains(&format!("USING INDEX {index}"))
                || s.contains(&format!("USING COVERING INDEX {index}"))
        }),
        "{label}: expected index {index}, got {steps:?}"
    );
    assert!(
        !steps
            .iter()
            .any(|s| s == &format!("SCAN {table}") || s.starts_with(&format!("SCAN TABLE {table}"))),
        "{label}: unexpected bare table scan on {table}: {steps:?}"
    );
    assert!(
        !steps.iter().any(|s| s.contains("USE TEMP B-TREE")),
        "{label}: unexpected temp B-tree sort: {steps:?}"
    );
}

#[tokio::test]
async fn query_plans_use_scaling_indexes() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("plan.db");
    let store = Store::open(&db).await.unwrap();

    // Seed representative data so the planner sees non-empty tables.
    let r = make_repo("/repos/plan");
    store.insert_repo(&r).await.unwrap();
    let a = make_agent(r.id, "Mercury", Utc::now());
    store.insert_agent(&a).await.unwrap();
    let mut i = make_intent(r.id, "plan-intent", Utc::now());
    i.state = IntentState::Queued;
    i.queued_at = Some(Utc::now());
    store.insert_intent(&i, &first_version(&i)).await.unwrap();

    let mut conn = SqliteConnectOptions::new()
        .filename(&db)
        .connect()
        .await
        .unwrap();

    // list_agents (open + all, unpaginated + keyset)
    assert_uses_index(
        &explain(
            &mut conn,
            "SELECT * FROM agents WHERE closed_at IS NULL ORDER BY created_at, id",
        )
        .await,
        "agents",
        "agents_open_created",
        "list_agents(false)",
    );
    assert_uses_index(
        &explain(&mut conn, "SELECT * FROM agents ORDER BY created_at, id").await,
        "agents",
        "agents_created",
        "list_agents(true)",
    );
    assert_uses_index(
        &explain(
            &mut conn,
            "SELECT * FROM agents WHERE closed_at IS NULL AND (created_at, id) > ('2026-01-01', 'a') ORDER BY created_at, id LIMIT 50",
        )
        .await,
        "agents",
        "agents_open_created",
        "list_agents_page(false, Some)",
    );
    assert_uses_index(
        &explain(
            &mut conn,
            "SELECT * FROM agents WHERE (created_at, id) > ('2026-01-01', 'a') ORDER BY created_at, id LIMIT 50",
        )
        .await,
        "agents",
        "agents_created",
        "list_agents_page(true, Some)",
    );

    // has_open_agent_in_repo
    assert_uses_index(
        &explain(
            &mut conn,
            "SELECT EXISTS(SELECT 1 FROM agents WHERE repo_id = 'r1' AND closed_at IS NULL)",
        )
        .await,
        "agents",
        "agents_repo_open",
        "has_open_agent_in_repo",
    );

    // mark_stale_running_agents_dead
    assert_uses_index(
        &explain(
            &mut conn,
            "SELECT id FROM agents WHERE state IN ('working', 'quiet')",
        )
        .await,
        "agents",
        "agents_active_state",
        "mark_stale_running_agents_dead",
    );

    // list_intents (all 4 filter branches + keyset cursor)
    assert_uses_index(
        &explain(
            &mut conn,
            "SELECT * FROM intents ORDER BY updated_at DESC, id",
        )
        .await,
        "intents",
        "intents_updated",
        "list_intents(None, None)",
    );
    assert_uses_index(
        &explain(
            &mut conn,
            "SELECT * FROM intents WHERE state = 'draft' ORDER BY updated_at DESC, id",
        )
        .await,
        "intents",
        "intents_state_updated",
        "list_intents(Some(state), None)",
    );
    assert_uses_index(
        &explain(
            &mut conn,
            "SELECT * FROM intents WHERE repo_id = 'r1' ORDER BY updated_at DESC, id",
        )
        .await,
        "intents",
        "intents_repo_updated",
        "list_intents(None, Some(repo))",
    );
    assert_uses_index(
        &explain(
            &mut conn,
            "SELECT * FROM intents WHERE repo_id = 'r1' AND state = 'draft' ORDER BY updated_at DESC, id",
        )
        .await,
        "intents",
        "intents_repo_state_updated",
        "list_intents(Some(state), Some(repo))",
    );
    assert_uses_index(
        &explain(
            &mut conn,
            "SELECT * FROM intents WHERE repo_id = 'r1' AND state = 'draft' AND updated_at <= '2026-01-01' AND (updated_at < '2026-01-01' OR id > 'a') ORDER BY updated_at DESC, id LIMIT 20",
        )
        .await,
        "intents",
        "intents_repo_state_updated",
        "list_intents_page(Some, Some, Some)",
    );

    // resolved_intent_ids
    let resolved_plan = explain(&mut conn, "SELECT id FROM intents WHERE state = 'resolved'").await;
    assert_uses_index(
        &resolved_plan,
        "intents",
        "intents_state_updated",
        "resolved_intent_ids",
    );
    assert!(
        resolved_plan
            .iter()
            .any(|s| s.contains("USING COVERING INDEX")),
        "resolved_intent_ids should use covering index: {resolved_plan:?}"
    );

    // polishing_intent_ids
    assert_uses_index(
        &explain(
            &mut conn,
            "SELECT id, CAST(json_extract(phase_json, '$.pass') AS INTEGER) FROM intents WHERE json_extract(phase_json, '$.kind') = 'polishing' ORDER BY created_at, id",
        )
        .await,
        "intents",
        "intents_polishing",
        "polishing_intent_ids",
    );

    // queued_intents
    assert_uses_index(
        &explain(
            &mut conn,
            "SELECT * FROM intents INDEXED BY intents_queued WHERE state = 'queued' ORDER BY queued_at, id",
        )
        .await,
        "intents",
        "intents_queued",
        "queued_intents",
    );

    // delete_unseen (lives in the sibling plugin cache DB)
    let mut cache_conn = SqliteConnectOptions::new()
        .filename(Store::cache_db_path(&db))
        .connect()
        .await
        .unwrap();
    let unseen_plan = explain(
        &mut cache_conn,
        "SELECT item_id FROM resource_items WHERE plugin_id = 'p' AND resource = 'issue' AND run_id <> 'r1'",
    )
    .await;
    cache_conn.close().await.unwrap();
    assert_uses_index(
        &unseen_plan,
        "resource_items",
        "resource_items_run",
        "delete_unseen",
    );
    assert!(
        unseen_plan
            .iter()
            .any(|s| s.contains("USING COVERING INDEX")),
        "delete_unseen should use covering index: {unseen_plan:?}"
    );

    // usage_between
    let usage_plan = explain(
        &mut conn,
        "SELECT input_tokens, output_tokens, cache_creation_tokens, cache_read_tokens, cost_usd FROM run_usage WHERE ended_at >= '2026-01-01' AND ended_at < '2026-01-02' ORDER BY ended_at, id",
    )
    .await;
    assert_uses_index(
        &usage_plan,
        "run_usage",
        "run_usage_ended_at_usage",
        "usage_between",
    );
    assert!(
        usage_plan
            .iter()
            .any(|s| s.contains("USING COVERING INDEX")),
        "usage_between should use covering index: {usage_plan:?}"
    );

    conn.close().await.unwrap();
}

#[tokio::test]
async fn batched_apply_page_equivalence_and_throughput() {
    let store = Store::open_in_memory().await.unwrap();
    let manifest = Manifest::parse(include_str!(
        "../../plugin-protocol/tests/fixtures/typed.toml"
    ))
    .unwrap();
    let at = ts_parse("2026-12-01T10:00:00Z");

    // Seed parent repositories and child branches so parent-delete cascades and
    // restart_listings are exercised alongside the 500-item issue page.
    let repos: Vec<PluginItem> = (0..10)
        .map(|n| PluginItem {
            id: format!("r{n}"),
            title: format!("Repo {n}"),
            url: None,
            updated_at: Some(at),
            version: Some("1".into()),
            fields: json!({}),
        })
        .collect();
    store
        .apply_page(
            "p",
            "repository",
            "run0",
            &SyncPage {
                upserts: repos,
                deletes: vec![],
                next_cursor: None,
                done: true,
                snapshot_complete: true,
            },
            at,
            Some("run0"),
            true,
            &manifest,
        )
        .await
        .unwrap();

    // 500-item page of issues (with 4 indexed fields each -> ~2000 value rows).
    let initial_items: Vec<PluginItem> = (0..500)
        .map(|n| PluginItem {
            id: format!("item-{n:03}"),
            title: format!("Issue {n:03}"),
            url: Some(format!("https://example.invalid/issues/{n}")),
            updated_at: Some(at + TimeDelta::seconds(n)),
            version: Some("1".into()),
            fields: json!({
                "status": if n % 2 == 0 { "open" } else { "closed" },
                "labels": ["bug", "ui"],
                "comments": n,
                "repository": format!("r{}", n % 10),
            }),
        })
        .collect();

    let started = Instant::now();
    let applied1 = store
        .apply_page(
            "p",
            "issue",
            "run1",
            &SyncPage {
                upserts: initial_items.clone(),
                deletes: vec![],
                next_cursor: Some("c1".into()),
                done: false,
                snapshot_complete: false,
            },
            at,
            Some("l1"),
            true,
            &manifest,
        )
        .await
        .unwrap();
    let elapsed = started.elapsed();
    assert_eq!(applied1.upserted, 500);
    assert_eq!(applied1.deleted, 0);
    assert!(
        elapsed < Duration::from_millis(250),
        "500-item batched apply_page took {elapsed:?}"
    );

    // Second page:
    // - 450 unchanged items (should only bump run_id to "run2")
    // - 50 changed items (items 450..500)
    // - duplicate IDs in the same page: last-wins!
    //   * item-000 appears changed first then reverted back to original -> unchanged overall!
    //   * item-001 appears unchanged first then changed -> changed overall!
    // - delete item-010 (plus missing item-999)
    let mut mixed_upserts = initial_items.clone();
    // Modify items 450..500.
    for item in &mut mixed_upserts[450..500] {
        item.title = format!("{} updated", item.title);
        item.fields["status"] = json!("triaged");
    }
    // Duplicate item-000: first mutated, then restored to original (last-wins => unchanged).
    let mut dup0_first = initial_items[0].clone();
    dup0_first.title = "temporary".into();
    mixed_upserts.insert(0, dup0_first);
    // Duplicate item-001: second entry mutates it (last-wins => changed).
    let mut dup1_last = initial_items[1].clone();
    dup1_last.title = "Issue 001 last-wins".into();
    mixed_upserts.push(dup1_last);

    let applied2 = store
        .apply_page(
            "p",
            "issue",
            "run2",
            &SyncPage {
                upserts: mixed_upserts,
                deletes: vec!["item-010".into(), "item-999".into()],
                next_cursor: Some("c2".into()),
                done: false,
                snapshot_complete: false,
            },
            at + TimeDelta::seconds(10),
            Some("l1"),
            true,
            &manifest,
        )
        .await
        .unwrap();
    // 50 modified (450..500) + 1 last-wins modified (item-001) = 51 upserted.
    // item-010 was both upserted (unchanged? wait: item-010 was in mixed_upserts AND in deletes!
    // In `apply_page`, upserts run before deletes, so item-010 is deleted afterwards).
    assert_eq!(applied2.upserted, 51);
    assert_eq!(applied2.deleted, 1);

    // Verify item-000 kept original title and synced_at, and bumped run_id to run2.
    let got0 = store
        .get_item("p", "issue", "item-000")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(got0.title, "Issue 000");
    assert_eq!(got0.synced_at, at);
    // Verify item-001 got last-wins title and updated synced_at.
    let got1 = store
        .get_item("p", "issue", "item-001")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(got1.title, "Issue 001 last-wins");
    assert_eq!(got1.synced_at, at + TimeDelta::seconds(10));
    // Verify item-010 was deleted.
    assert!(store
        .get_item("p", "issue", "item-010")
        .await
        .unwrap()
        .is_none());

    // Unchanged items bumped run_id to "run2", so delete_unseen("run2") deletes 0 items!
    let sweep = store
        .delete_unseen("p", "issue", "run2", at + TimeDelta::seconds(20), &manifest)
        .await
        .unwrap();
    assert_eq!(sweep.deleted, 0);
    assert_eq!(store.count_items("p", "issue").await.unwrap(), 499);

    // Parent delete cascade on repository "r0" removes its child issues and restarts "issue" listing.
    let cascade = store
        .apply_page(
            "p",
            "repository",
            "run3",
            &SyncPage {
                upserts: vec![],
                deletes: vec!["r0".into()],
                next_cursor: None,
                done: true,
                snapshot_complete: true,
            },
            at + TimeDelta::seconds(30),
            None,
            false,
            &manifest,
        )
        .await
        .unwrap();
    assert_eq!(cascade.deleted, 1);
    assert_eq!(cascade.restarted, vec!["issue"]);
    let sync = store.sync_state("p", "issue").await.unwrap();
    assert_eq!(sync.cursor, None);
    assert_eq!(sync.listing_id, None);
    assert!(sync.listing_from_start);
    assert_eq!(sync.next_due_at, Some(at + TimeDelta::seconds(30)));
}

#[tokio::test]
async fn keyset_pagination_for_agents_and_intents_handles_ties_and_http_routes() {
    let tmp = TempDir::new().unwrap();
    let store = Store::open_in_memory().await.unwrap();
    let bus = EventBus::new(64);
    let deltas = DeltaHub::new();
    let tasks = TaskScope::new();
    let paths = Paths {
        home: tmp.path().join("home"),
    };
    paths.ensure_dirs().unwrap();
    let repo_coord = RepoCoordinator::new(store.clone(), paths.clone());
    let (kicker, sched_rx) = Scheduler::channel();
    let harness = FakeHarness::scripted(vec![]);
    let service = AgentService::new(AgentServiceConfig {
        store: store.clone(),
        bus: bus.clone(),
        deltas: deltas.clone(),
        harness: Arc::new(harness.clone()),
        paths: paths.clone(),
        quiet_after: Duration::from_secs(60),
        tasks: tasks.clone(),
        repo_coord: repo_coord.clone(),
        limits: None,
        programs: None,
        agent_env: None,
    });
    let intents = IntentService::new(IntentServiceConfig {
        store: store.clone(),
        bus: bus.clone(),
        harness: Arc::new(harness),
        agents: service.clone(),
        paths: paths.clone(),
        kicker: Some(kicker),
        tasks: tasks.clone(),
    });
    let plugins = PluginManager::start(
        store.clone(),
        bus.clone(),
        Arc::new(StaticSecrets(Default::default())),
        vec![],
        ManagerConfig::default(),
    )
    .await
    .unwrap();
    let secrets = SecretsService::new(
        &paths,
        &[],
        CommandFinder::new(Vec::new()),
        bus.clone(),
        None,
    );
    let feedback = FeedbackService::new(
        store.clone(),
        intents.clone(),
        service.clone(),
        repo_coord,
        plugins.clone(),
        paths,
        tasks.clone(),
    );
    let _sched = Scheduler::spawn(
        sched_rx,
        intents.clone(),
        service.clone(),
        store.clone(),
        bus.clone(),
    );

    let r1 = make_repo("/repos/p1");
    let r2 = make_repo("/repos/p2");
    store.insert_repo(&r1).await.unwrap();
    store.insert_repo(&r2).await.unwrap();

    // Seed 5 agents: 2 share the exact same created_at timestamp (tie broken by id), 1 closed.
    let base = ts_parse("2026-12-01T12:00:00Z");
    let mut agents = vec![
        make_agent(r1.id, "A1", base),
        make_agent(r1.id, "A2", base + TimeDelta::seconds(1)),
        make_agent(r1.id, "A3", base + TimeDelta::seconds(1)), // tie with A2
        make_agent(r2.id, "A4", base + TimeDelta::seconds(2)),
        make_agent(r2.id, "A5", base + TimeDelta::seconds(3)),
    ];
    agents[1].closed_at = Some(base + TimeDelta::seconds(10));
    for a in &agents {
        store.insert_agent(a).await.unwrap();
    }

    for include_closed in [false, true] {
        let expected: Vec<AgentId> = store
            .list_agents(include_closed)
            .await
            .unwrap()
            .into_iter()
            .map(|a| a.id)
            .collect();
        let mut paged = Vec::new();
        let mut after = None;
        loop {
            let page = store
                .list_agents_page(include_closed, after, 2)
                .await
                .unwrap();
            if page.is_empty() {
                break;
            }
            let last = page.last().unwrap();
            after = Some((last.created_at, last.id));
            paged.extend(page.into_iter().map(|a| a.id));
        }
        assert_eq!(paged, expected, "include_closed={include_closed}");
    }

    // Seed 6 intents across repos & states, with tied updated_at timestamps.
    let specs = [
        (r1.id, IntentState::Draft, 0),
        (r1.id, IntentState::Draft, 1),
        (r1.id, IntentState::Draft, 1), // tie with previous
        (r1.id, IntentState::Queued, 2),
        (r2.id, IntentState::Draft, 2), // tie with previous
        (r2.id, IntentState::Sent, 3),
    ];
    for (idx, (repo_id, state, secs)) in specs.into_iter().enumerate() {
        let mut it = make_intent(repo_id, &format!("s{idx}"), base + TimeDelta::seconds(secs));
        it.state = state;
        store.insert_intent(&it, &first_version(&it)).await.unwrap();
    }

    for filter in [
        IntentFilter::default(),
        IntentFilter {
            state: Some(IntentState::Draft),
            repo_id: None,
        },
        IntentFilter {
            state: None,
            repo_id: Some(r1.id),
        },
        IntentFilter {
            state: Some(IntentState::Draft),
            repo_id: Some(r1.id),
        },
    ] {
        let expected: Vec<IntentId> = store
            .list_intents(filter.clone())
            .await
            .unwrap()
            .into_iter()
            .map(|i| i.id)
            .collect();
        let mut paged = Vec::new();
        let mut after = None;
        loop {
            let page = store
                .list_intents_page(filter.clone(), after, 2)
                .await
                .unwrap();
            if page.is_empty() {
                break;
            }
            let last = page.last().unwrap();
            after = Some((last.updated_at, last.id));
            paged.extend(page.into_iter().map(|i| i.id));
        }
        assert_eq!(paged, expected, "filter={filter:?}");
    }

    // HTTP route backward compatibility & pagination (`GET /v1/agents` and `GET /v1/intents`).
    let app = router(AppState {
        service,
        intents,
        feedback,
        bus,
        deltas,
        store: store.clone(),
        plugins,
        secrets,
        limits: None,
        programs: None,
        tasks,
        token: Arc::from("tok"),
        instance_id: Arc::from("inst"),
        ws_clients: Arc::default(),
        started_at: Instant::now(),
    });

    let get_json = |uri: String| {
        let app = app.clone();
        async move {
            let req = Request::builder()
                .method(Method::GET)
                .uri(uri)
                .header(header::HOST, "127.0.0.1")
                .header(header::AUTHORIZATION, "Bearer tok")
                .body(Body::empty())
                .unwrap();
            let resp = app.oneshot(req).await.unwrap();
            let status = resp.status();
            let bytes = resp.into_body().collect().await.unwrap().to_bytes();
            assert_eq!(
                status,
                StatusCode::OK,
                "non-OK body: {}",
                String::from_utf8_lossy(&bytes)
            );
            serde_json::from_slice::<Value>(&bytes).unwrap()
        }
    };

    // Omitting ?limit returns all open agents (non-breaking).
    let all_agents_http: Vec<Agent> =
        serde_json::from_value(get_json("/v1/agents".into()).await).unwrap();
    assert_eq!(all_agents_http.len(), 4);

    // Paging /v1/agents?include_closed=true&limit=2&after=<id> walks all 5 agents.
    let mut http_agents = Vec::new();
    let mut cursor: Option<String> = None;
    loop {
        let uri = match &cursor {
            Some(c) => format!("/v1/agents?include_closed=true&limit=2&after={c}"),
            None => "/v1/agents?include_closed=true&limit=2".into(),
        };
        let page: Vec<Agent> = serde_json::from_value(get_json(uri).await).unwrap();
        if page.is_empty() {
            break;
        }
        cursor = Some(page.last().unwrap().id.to_string());
        http_agents.extend(page.into_iter().map(|a| a.id));
    }
    let expected_all_agents: Vec<AgentId> = store
        .list_agents(true)
        .await
        .unwrap()
        .into_iter()
        .map(|a| a.id)
        .collect();
    assert_eq!(http_agents, expected_all_agents);

    // Omitting ?limit on /v1/intents returns all 6 intents; paging with ?limit=2&after=<ts>,<id> matches.
    let all_intents_http: Vec<Intent> =
        serde_json::from_value(get_json("/v1/intents".into()).await).unwrap();
    assert_eq!(all_intents_http.len(), 6);

    let mut http_intents = Vec::new();
    let mut cursor: Option<String> = None;
    loop {
        let uri = match &cursor {
            Some(c) => format!("/v1/intents?limit=2&after={c}"),
            None => "/v1/intents?limit=2".into(),
        };
        let page: Vec<Intent> = serde_json::from_value(get_json(uri).await).unwrap();
        if page.is_empty() {
            break;
        }
        let last = page.last().unwrap();
        cursor = Some(format!(
            "{},{}",
            last.updated_at
                .to_rfc3339_opts(chrono::SecondsFormat::Nanos, true),
            last.id
        ));
        http_intents.extend(page.into_iter().map(|i| i.id));
    }
    let expected_all_intents: Vec<IntentId> = all_intents_http.into_iter().map(|i| i.id).collect();
    assert_eq!(http_intents, expected_all_intents);
}

#[derive(Clone, Default)]
struct CapturedLog(Arc<Mutex<Vec<u8>>>);

impl std::io::Write for CapturedLog {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[tokio::test]
async fn unreadable_runs_are_isolated_per_store_instance() {
    let dir = tempfile::tempdir().unwrap();
    let db1 = dir.path().join("s1.db");
    let db2 = dir.path().join("s2.db");
    let store1 = Store::open(&db1).await.unwrap();
    let store2 = Store::open(&db2).await.unwrap();

    let bad_id = ActionRunId::new();
    let batch_id = ActionBatchId::new();
    let when = "2026-12-01T12:00:00Z";
    for db in [&db1, &db2] {
        let mut conn = SqliteConnectOptions::new()
            .filename(db)
            .connect()
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO action_runs (id, batch_id, plugin_id, action, resource, target, \
             state, awaits_decision, open, approved_at, proposed_at, updated_at, run_json) \
             VALUES (?, ?, 'fixture', 'note', 'items', 'item-1', 'proposed', 1, 1, NULL, \
             ?, ?, '{broken')",
        )
        .bind(bad_id.to_string())
        .bind(batch_id.to_string())
        .bind(when)
        .bind(when)
        .execute(&mut conn)
        .await
        .unwrap();
        conn.close().await.unwrap();
    }

    let captured = CapturedLog::default();
    let writer = captured.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::WARN)
        .with_ansi(false)
        .with_writer(move || writer.clone())
        .finish();
    let second_dispatch = tracing::Dispatch::new(tracing::subscriber::NoSubscriber::new());
    let _guard = tracing::subscriber::set_default(subscriber);

    // First store warns once across two reads.
    assert!(store1.action_run(bad_id).await.unwrap().is_none());
    assert!(store1.action_run(bad_id).await.unwrap().is_none());
    // Second store has its own `UnreadableRuns`, so its first read still warns once.
    assert!(store2.action_run(bad_id).await.unwrap().is_none());
    assert!(store2.action_run(bad_id).await.unwrap().is_none());
    drop(_guard);
    drop(second_dispatch);

    let logs = String::from_utf8(captured.0.lock().unwrap().clone()).unwrap();
    let warn_count = logs
        .lines()
        .filter(|l| l.contains("WARN") && l.contains(&bad_id.to_string()))
        .count();
    assert_eq!(warn_count, 2, "expected 1 warn per Store instance:\n{logs}");
}

struct DstSummerClock {
    now: Mutex<DateTime<Utc>>,
}

impl DstSummerClock {
    fn new(now: DateTime<Utc>) -> Self {
        Self {
            now: Mutex::new(now),
        }
    }

    fn set(&self, now: DateTime<Utc>) {
        *self.now.lock().unwrap() = now;
    }

    fn winter() -> FixedOffset {
        FixedOffset::west_opt(5 * 3600).unwrap()
    }

    fn summer() -> FixedOffset {
        FixedOffset::west_opt(4 * 3600).unwrap()
    }

    fn offset_at(at: DateTime<Utc>) -> FixedOffset {
        if (ts_parse("2026-03-08T05:00:00Z")..ts_parse("2026-11-01T05:00:00Z")).contains(&at) {
            Self::summer()
        } else {
            Self::winter()
        }
    }

    fn resolve(local: NaiveDateTime) -> LocalResult<DateTime<Utc>> {
        let mut found: Vec<DateTime<Utc>> = [Self::winter(), Self::summer()]
            .into_iter()
            .filter_map(|offset| {
                let at = offset.from_local_datetime(&local).single()?;
                let at = at.with_timezone(&Utc);
                (Self::offset_at(at) == offset).then_some(at)
            })
            .collect();
        found.sort_by(|a, b| b.cmp(a));
        match found.as_slice() {
            [] => LocalResult::None,
            [at] => LocalResult::Single(*at),
            [later, earlier] => LocalResult::Ambiguous(*later, *earlier),
            _ => unreachable!(),
        }
    }
}

impl WallClock for DstSummerClock {
    fn now(&self) -> DateTime<Utc> {
        *self.now.lock().unwrap()
    }

    fn local_date(&self, at: DateTime<Utc>) -> NaiveDate {
        at.with_timezone(&Self::offset_at(at)).date_naive()
    }

    fn start_of(&self, date: NaiveDate) -> DateTime<Utc> {
        first_moment(date, Self::resolve)
    }
}

#[tokio::test]
async fn run_usage_cache_invalidates_on_insert_midnight_dst_and_30d_pruning() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("usage.db");
    let home = dir.path().join("home");
    std::fs::create_dir(&home).unwrap();
    let store = Store::open(&db).await.unwrap();
    let bus = EventBus::new(64);
    let probe = ScriptedProbe::plenty();

    // Start on Saturday 2026-11-28 15:00 UTC (10:00 EST).
    let clock = Arc::new(FixedClock::new(
        ts_parse("2026-11-28T15:00:00Z"),
        FixedOffset::west_opt(5 * 3600).unwrap(),
    ));
    let m = LimitsMonitor::new(
        store.clone(),
        bus,
        home.clone(),
        Arc::new(probe),
        clock.clone(),
        None,
    );

    let insert_usage = |at: DateTime<Utc>, input: u64| {
        let store = store.clone();
        async move {
            store
                .insert_run_usage(&RunUsageRow {
                    kind: RunKind::Turn,
                    agent_id: Some(AgentId::new()),
                    intent_id: None,
                    ended_at: at,
                    usage: TurnUsage {
                        input_tokens: input,
                        output_tokens: 0,
                        cache_creation_tokens: 0,
                        cache_read_tokens: 0,
                        cost_usd: Some(0.25),
                    },
                })
                .await
                .unwrap();
        }
    };

    // 31-day-old row (to be pruned at startup) + 29-day-old row (kept) + today row.
    insert_usage(ts_parse("2026-10-28T14:00:00Z"), 1000).await;
    insert_usage(ts_parse("2026-10-30T14:00:00Z"), 500).await;
    insert_usage(ts_parse("2026-11-28T14:00:00Z"), 100).await;

    // Startup (`sample_at_start`) prunes the 31-day-old row while preserving the 29-day-old row.
    m.sample_at_start().await;
    assert_eq!(store.run_usage_rows().await.unwrap().len(), 2);

    // First status() queries SQLite; repeated status() calls hit the generation cache (0 DB reads).
    let s1 = m.status().await.unwrap();
    assert_eq!(
        (s1.usage.day.input_tokens, s1.usage.week.input_tokens),
        (100, 100)
    );
    assert_eq!(m.usage_db_reads(), 1);
    for _ in 0..5 {
        let s = m.status().await.unwrap();
        assert_eq!(s.usage, s1.usage);
    }
    assert_eq!(
        m.usage_db_reads(),
        1,
        "steady-state status() must not scan run_usage"
    );

    // Direct store.insert_run_usage invalidates cache immediately via usage_generation.
    insert_usage(ts_parse("2026-11-28T14:30:00Z"), 50).await;
    let s2 = m.status().await.unwrap();
    assert_eq!(
        (s2.usage.day.input_tokens, s2.usage.week.input_tokens),
        (150, 150)
    );
    assert_eq!(m.usage_db_reads(), 2);

    // Advance across local midnight (2026-11-29 05:00Z = midnight EST) -> day rolls over,
    // invalidating cache AND triggering local-day rollover pruning (which now prunes 2026-10-30
    // once we advance past 2026-11-29 15:00Z).
    clock.set(ts_parse("2026-11-29T05:01:00Z"));
    let s3 = m.status().await.unwrap();
    assert_eq!(
        (s3.usage.day.input_tokens, s3.usage.week.input_tokens),
        (0, 150)
    );
    assert_eq!(m.usage_db_reads(), 3);

    // Advance to 2026-11-29 15:00Z and sample_now(): 2026-10-30 14:00Z is now >30d old and pruned!
    clock.set(ts_parse("2026-11-29T15:00:00Z"));
    m.sample_now().await;
    let remaining = store.run_usage_rows().await.unwrap();
    assert_eq!(remaining.len(), 2); // the two 2026-11-28 rows

    // Explicit prune_run_usage_before invalidates cache when rows_affected > 0.
    let reads_before_prune = m.usage_db_reads();
    let deleted = store
        .prune_run_usage_before(ts_parse("2026-11-28T14:15:00Z"))
        .await
        .unwrap();
    assert_eq!(deleted, 1);
    let s4 = m.status().await.unwrap();
    assert_eq!(s4.usage.week.input_tokens, 50);
    assert_eq!(m.usage_db_reads(), reads_before_prune + 1);

    // Verify DST rollover (spring forward 2026-03-08: 23-hour day starting 05:00Z) invalidates cache.
    let dst_clock = Arc::new(DstSummerClock::new(ts_parse("2026-03-08T04:59:00Z")));
    let dst_monitor = LimitsMonitor::new(
        store.clone(),
        EventBus::new(16),
        home,
        Arc::new(ScriptedProbe::plenty()),
        dst_clock.clone(),
        None,
    );
    insert_usage(ts_parse("2026-03-08T04:30:00Z"), 7).await;
    insert_usage(ts_parse("2026-03-08T05:30:00Z"), 11).await;
    let before_dst = dst_monitor.status().await.unwrap();
    assert_eq!(before_dst.usage.day.input_tokens, 7);
    assert_eq!(dst_monitor.usage_db_reads(), 1);
    dst_clock.set(ts_parse("2026-03-08T05:00:00Z"));
    let after_dst = dst_monitor.status().await.unwrap();
    assert_eq!(after_dst.usage.day.input_tokens, 11);
    assert_eq!(dst_monitor.usage_db_reads(), 2);
}
