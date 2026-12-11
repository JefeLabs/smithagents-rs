//! SQLite persistence for repos, agents, chat messages, intents, settings, plugin data, the
//! usage runs reported, the plan's windows and plugin action runs.

mod action_runs;
mod agents;
mod feedback;
mod intents;
mod limits;
mod messages;
mod monitors;
mod plugins;
mod program_holds;
mod repos;
mod sandbox_records;
mod settings;

use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use chrono::{DateTime, SecondsFormat, Utc};
use sqlx::sqlite::{
    SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions, SqliteRow, SqliteSynchronous,
};
use sqlx::{Row, SqlitePool};

pub use action_runs::{PlanToSend, RunRecord};
pub use agents::ContainerAgentIds;
pub use feedback::Submission;
pub use limits::{RunKind, RunUsageRow};
pub use monitors::{AlertsQuery, MonitorRow, Phase, Purged, StoredAlert, StoredMonitor};
pub use plugins::{Applied, ItemsQuery, PluginConfig, SyncState};
pub use sandbox_records::NewSandboxRecord;
pub(crate) use settings::AGENT_DEFAULTS_KEY;

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("database error: {0}")]
    Sqlx(#[from] sqlx::Error),
    #[error("migration error: {0}")]
    Migrate(#[from] sqlx::migrate::MigrateError),
    #[error("a repo with this path already exists")]
    DuplicateRepoPath,
    #[error("conflict: {0}")]
    Conflict(String),
    #[error("malformed items cursor")]
    BadCursor,
    /// A listing asked for a sort, filter or parent that the resource's
    /// declaration does not allow. A caller checks a request against the
    /// manifest before it gets here.
    #[error("the resource's fields do not allow this listing: {0}")]
    BadQuery(&'static str),
    #[error("corrupt stored value: {0}")]
    Corrupt(String),
    #[error("database file: {0}")]
    Io(#[from] std::io::Error),
    /// An action run with a member over the bound the plan gives what is
    /// stored about a run, named; nothing of it was written.
    #[error("an action run's {0} is over its bound, so it is not stored")]
    OverBound(&'static str),
    /// A monitor's or an alert's member over the bound the store keeps, named; nothing of it was written.
    #[error("a monitor's or an alert's {0} is over its bound, so it is not stored")]
    MonitorOverBound(&'static str),
    /// An alert whose phase, state and recovery time disagree; nothing of it was written.
    #[error("an alert's phase and state disagree, so it is not stored")]
    AlertInconsistent,
}

impl StoreError {
    /// A fixed word for the kind of failure, for a log line: never the
    /// error's text, which can hold a row's text.
    #[must_use]
    pub fn class(&self) -> &'static str {
        match self {
            StoreError::Sqlx(_) | StoreError::Migrate(_) => "database",
            StoreError::Io(_) => "io",
            StoreError::Corrupt(_) => "unreadable",
            StoreError::OverBound(_) | StoreError::MonitorOverBound(_) => "over_bound",
            StoreError::AlertInconsistent => "inconsistent",
            StoreError::DuplicateRepoPath | StoreError::Conflict(_) => "conflict",
            StoreError::BadCursor | StoreError::BadQuery(_) => "bad_query",
        }
    }
}

pub(super) fn corrupt(e: impl std::fmt::Display) -> StoreError {
    StoreError::Corrupt(e.to_string())
}

/// Creates the database file with mode 0600 if it does not exist, and sets
/// 0600 on it and on its `-wal` and `-shm` files where they exist.
#[cfg(unix)]
fn restrict_db_files(db: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};

    // An empty file is a valid, empty SQLite database.
    std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .open(db)?;
    for suffix in ["", "-wal", "-shm"] {
        let mut name = db.as_os_str().to_owned();
        name.push(suffix);
        match std::fs::set_permissions(&name, std::fs::Permissions::from_mode(0o600)) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e),
            _ => {}
        }
    }
    Ok(())
}

#[cfg(not(unix))]
fn restrict_db_files(_db: &Path) -> std::io::Result<()> {
    Ok(())
}

pub(super) fn ts(t: DateTime<Utc>) -> String {
    t.to_rfc3339_opts(SecondsFormat::Nanos, true)
}

pub(super) fn parse_ts(s: &str) -> Result<DateTime<Utc>, StoreError> {
    Ok(DateTime::parse_from_rfc3339(s)
        .map_err(corrupt)?
        .with_timezone(&Utc))
}

pub(super) fn opt_ts(r: &SqliteRow, col: &str) -> Result<Option<DateTime<Utc>>, StoreError> {
    r.try_get::<Option<String>, _>(col)?
        .as_deref()
        .map(parse_ts)
        .transpose()
}

pub(super) fn enum_to_str<T: serde::Serialize>(v: &T) -> Result<String, StoreError> {
    match serde_json::to_value(v).map_err(corrupt)? {
        serde_json::Value::String(s) => Ok(s),
        other => Err(corrupt(format!("expected string, got {other}"))),
    }
}

pub(super) fn enum_from_str<T: serde::de::DeserializeOwned>(s: &str) -> Result<T, StoreError> {
    serde_json::from_value(serde_json::Value::String(s.to_owned())).map_err(corrupt)
}

pub(super) fn parse_id<T: FromStr>(s: &str) -> Result<T, StoreError>
where
    T::Err: std::fmt::Display,
{
    s.parse().map_err(corrupt)
}

static STATE_MIGRATIONS: sqlx::migrate::Migrator = sqlx::migrate!("./migrations");
static CACHE_MIGRATIONS: sqlx::migrate::Migrator = sqlx::migrate!("./migrations_cache");

#[derive(Clone)]
pub(super) struct DbPools {
    /// Serialized writer connection (`max_connections = 1`).
    writer: SqlitePool,
    /// Concurrent read-only WAL connections (`max_connections = 4` on disk;
    /// aliases `writer` for `:memory:` databases).
    reader: SqlitePool,
    /// True when opened with `sqlite::memory:` (`reader` aliases `writer`).
    in_memory: bool,
}

impl DbPools {
    async fn open(path: &Path, migrator: &sqlx::migrate::Migrator) -> Result<DbPools, StoreError> {
        let path_before = path.to_path_buf();
        tokio::task::spawn_blocking(move || restrict_db_files(&path_before))
            .await
            .map_err(std::io::Error::other)??;
        let writer_opts = SqliteConnectOptions::new()
            .filename(path)
            .create_if_missing(true)
            .journal_mode(SqliteJournalMode::Wal)
            .synchronous(SqliteSynchronous::Normal)
            .foreign_keys(true)
            .busy_timeout(Duration::from_secs(5))
            .pragma("temp_store", "MEMORY")
            .pragma("cache_size", "-32000")
            .pragma("mmap_size", "134217728")
            .pragma("wal_autocheckpoint", "1000")
            // A checkpoint syncs the database file with `F_FULLFSYNC` on
            // macOS (a plain `fsync` there may leave it in the drive's
            // cache): once the WAL starts again, a save flushed to the
            // drive ([`Store::save_action_run_flushed`]) rests on that
            // sync. Checkpoints are rare (every 1000 pages), so it costs
            // one full flush each.
            .pragma("checkpoint_fullfsync", "ON")
            .optimize_on_close(true, Some(400));
        let writer = SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(writer_opts)
            .await?;
        migrator.run(&writer).await?;

        let reader_opts = SqliteConnectOptions::new()
            .filename(path)
            .read_only(true)
            .create_if_missing(false)
            .synchronous(SqliteSynchronous::Normal)
            .foreign_keys(true)
            .busy_timeout(Duration::from_secs(5))
            .pragma("query_only", "ON")
            .pragma("temp_store", "MEMORY")
            .pragma("cache_size", "-16000")
            .pragma("mmap_size", "134217728");
        let reader = SqlitePoolOptions::new()
            .max_connections(4)
            .connect_lazy_with(reader_opts);

        // The -wal and -shm files exist now; tighten any left by an older build.
        let path_after = path.to_path_buf();
        tokio::task::spawn_blocking(move || restrict_db_files(&path_after))
            .await
            .map_err(std::io::Error::other)??;
        Ok(DbPools {
            writer,
            reader,
            in_memory: false,
        })
    }

    async fn open_in_memory(migrator: &sqlx::migrate::Migrator) -> Result<DbPools, StoreError> {
        let opts = SqliteConnectOptions::from_str("sqlite::memory:")?.foreign_keys(true);
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(opts)
            .await?;
        migrator.run(&pool).await?;
        Ok(DbPools {
            reader: pool.clone(),
            writer: pool,
            in_memory: true,
        })
    }

    pub(super) fn reader(&self) -> &SqlitePool {
        &self.reader
    }

    pub(super) fn writer(&self) -> &SqlitePool {
        &self.writer
    }

    pub(super) async fn begin_write(
        &self,
    ) -> Result<sqlx::Transaction<'_, sqlx::Sqlite>, StoreError> {
        Ok(self.writer.begin_with("BEGIN IMMEDIATE").await?)
    }

    async fn close(&self) {
        if !self.in_memory {
            self.reader.close().await;
            if let Err(e) = sqlx::query("PRAGMA wal_checkpoint(TRUNCATE)")
                .execute(&self.writer)
                .await
            {
                tracing::warn!("WAL checkpoint on store close failed: {e}");
            }
        }
        self.writer.close().await;
    }
}

#[derive(Clone)]
pub struct Store {
    pub(super) state: DbPools,
    pub(super) cache: DbPools,
    unreadable_origins: intents::UnreadableOrigins,
    unreadable_runs: action_runs::UnreadableRuns,
    unreadable_monitors: monitors::UnreadableRows,
    usage_generation: Arc<AtomicU64>,
}

impl Store {
    /// Derives the sibling plugin cache database path (`<stem>-cache.<ext>`)
    /// from a durable state database path (`db`).
    pub fn cache_db_path(db: &Path) -> PathBuf {
        let mut name = db
            .file_stem()
            .map(ToOwned::to_owned)
            .unwrap_or_else(|| std::ffi::OsString::from("smithagents"));
        name.push("-cache");
        if let Some(ext) = db.extension() {
            if !ext.is_empty() {
                name.push(".");
                name.push(ext);
            }
        }
        db.with_file_name(name)
    }

    /// Opens (creating if needed) the durable state database (`path`) and
    /// sibling plugin cache database ([`Store::cache_db_path`]), running both
    /// migration sets.
    ///
    /// Both database files and their `-wal`/`-shm` files are owner-only (0600):
    /// new files are created that way before SQLite opens them (SQLite gives
    /// the `-wal` and `-shm` files the mode of the database), and existing
    /// files are tightened.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Io`] if database file permissions cannot be
    /// restricted, [`StoreError::Sqlx`] if opening the pool fails, or
    /// [`StoreError::Migrate`] if running migrations fails.
    pub async fn open(path: &Path) -> Result<Store, StoreError> {
        let state = DbPools::open(path, &STATE_MIGRATIONS).await?;
        let cache_path = Self::cache_db_path(path);
        let cache = match DbPools::open(&cache_path, &CACHE_MIGRATIONS).await {
            Ok(cache) => cache,
            Err(e) => {
                state.close().await;
                return Err(e);
            }
        };
        Ok(Store {
            state,
            cache,
            unreadable_origins: intents::UnreadableOrigins::default(),
            unreadable_runs: action_runs::UnreadableRuns::default(),
            unreadable_monitors: monitors::UnreadableRows::default(),
            usage_generation: Arc::new(AtomicU64::new(0)),
        })
    }

    /// Closes reader connections, checkpoints the WAL (truncating `-wal` when
    /// on disk), and closes writer connections cleanly on both the state and
    /// cache databases, triggering `optimize_on_close`.
    pub async fn close(&self) {
        self.state.close().await;
        self.cache.close().await;
    }

    /// Opens private in-memory state and cache databases (single connection
    /// each, so neither is shared).
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Sqlx`] or [`StoreError::Migrate`] if opening or
    /// migrating either database fails.
    pub async fn open_in_memory() -> Result<Store, StoreError> {
        let state = DbPools::open_in_memory(&STATE_MIGRATIONS).await?;
        let cache = DbPools::open_in_memory(&CACHE_MIGRATIONS).await?;
        Ok(Store {
            state,
            cache,
            unreadable_origins: intents::UnreadableOrigins::default(),
            unreadable_runs: action_runs::UnreadableRuns::default(),
            unreadable_monitors: monitors::UnreadableRows::default(),
            usage_generation: Arc::new(AtomicU64::new(0)),
        })
    }

    /// Monotonically increasing counter bumped whenever `run_usage` rows are
    /// inserted or pruned through this `Store`.
    pub fn usage_generation(&self) -> u64 {
        self.usage_generation.load(Ordering::Acquire)
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::intents::{origin_json, version_from_row};
    use super::repos::source_control_json;
    use super::*;
    use smithagents_core::agent::{
        Agent, AgentProgram, AgentState, ChatMessage, Delivery, Isolation, Repo, Role,
        SourceControl,
    };
    use smithagents_core::ids::{AgentId, IntentId, ItemId, MessageId, QuestionId, RepoId};
    use smithagents_core::intent::{
        AgentDefaults, Answer, Content, Intent, IntentKind, IntentState, IntentVersion,
        IsolationSettings, Item, ItemStatus, Phase, Question, QuestionOption, Seed, SeedSource,
        VersionAuthor,
    };
    use smithagents_core::limits::{Limits, TurnUsage};
    use smithagents_core::palette::palette;
    use smithagents_core::sandbox::{SandboxKind, SandboxSettings};

    pub(super) fn git(default_branch: &str) -> SourceControl {
        SourceControl::Git {
            default_branch: default_branch.into(),
        }
    }

    pub(super) fn repo(path: &str) -> Repo {
        Repo {
            id: RepoId::new(),
            path: path.into(),
            source_control: Some(git("main")),
            created_at: Utc::now(),
        }
    }

    pub(super) fn agent(repo_id: RepoId, name: &str) -> Agent {
        Agent {
            id: AgentId::new(),
            name: name.into(),
            color: palette()[0],
            repo_id,
            worktree_path: format!("/tmp/wt/{name}").into(),
            branch: Some(format!("agent/{name}")),
            harness_session_id: Some("sess".into()),
            state: AgentState::Working,
            created_at: Utc::now(),
            closed_at: None,
            intent_id: None,
            program: AgentProgram::ClaudeCode,
            isolation: Isolation::Worktree,
            delivery: None,
            sandbox: None,
        }
    }

    pub(crate) async fn seeded(store: &Store, names: &[&str]) -> Vec<Agent> {
        let r = repo("/repos/a");
        store.insert_repo(&r).await.unwrap();
        let mut out = Vec::new();
        for n in names {
            let a = agent(r.id, n);
            store.insert_agent(&a).await.unwrap();
            out.push(a);
        }
        out
    }

    pub(super) fn content(title: &str) -> Content {
        Content {
            title: title.into(),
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
        }
    }

    pub(super) fn intent(repo_id: RepoId, slug: &str) -> Intent {
        let now = Utc::now();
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
            content: content(slug),
            agent_id: None,
            created_at: now,
            updated_at: now,
            queued_at: None,
            sent_at: None,
            resolved_at: None,
            last_start_error: Some("boom".into()),
            base_branch: None,
            origin: None,
            program: None,
        }
    }

    pub(super) fn version(i: &Intent, v: u32) -> IntentVersion {
        IntentVersion {
            intent_id: i.id,
            version: v,
            author: VersionAuthor::Seed,
            content: i.content.clone(),
            at: Utc::now(),
        }
    }

    pub(super) async fn store_with_repo() -> (Store, Repo) {
        let store = Store::open_in_memory().await.unwrap();
        let r = repo("/repos/i");
        store.insert_repo(&r).await.unwrap();
        (store, r)
    }

    pub(super) fn t(s: &str) -> DateTime<Utc> {
        parse_ts(s).unwrap()
    }

    pub(super) fn usage(input: u64, output: u64, cw: u64, cr: u64, cost: Option<f64>) -> TurnUsage {
        TurnUsage {
            input_tokens: input,
            output_tokens: output,
            cache_creation_tokens: cw,
            cache_read_tokens: cr,
            cost_usd: cost,
        }
    }

    #[tokio::test]
    async fn state_persists_across_reopen() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("sa.db");
        let r = repo("/repos/a");
        let a = agent(r.id, "Earth");
        {
            let store = Store::open(&db).await.unwrap();
            store.insert_repo(&r).await.unwrap();
            store.insert_agent(&a).await.unwrap();
        }
        let store = Store::open(&db).await.unwrap();
        assert_eq!(store.get_agent(a.id).await.unwrap(), Some(a));
        assert_eq!(store.get_repo(r.id).await.unwrap(), Some(r.clone()));
        assert_eq!(store.repo_by_path(&r.path).await.unwrap(), Some(r.clone()));
        assert_eq!(store.list_repos().await.unwrap(), vec![r]);
    }

    #[cfg(unix)]
    fn mode(path: &Path) -> u32 {
        use std::os::unix::fs::PermissionsExt;
        std::fs::metadata(path).unwrap().permissions().mode() & 0o777
    }

    /// `<db>-wal` or `<db>-shm`.
    #[cfg(unix)]
    fn sidecar(db: &Path, suffix: &str) -> std::path::PathBuf {
        let mut name = db.as_os_str().to_owned();
        name.push(suffix);
        name.into()
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn database_files_are_owner_only() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("sa.db");
        let cache = Store::cache_db_path(&db);
        let store = Store::open(&db).await.unwrap();
        store.insert_repo(&repo("/repos/a")).await.unwrap();
        store
            .save_sync_state("p", "r", &SyncState::default())
            .await
            .unwrap();
        for file_base in [&db, &cache] {
            assert_eq!(mode(file_base), 0o600, "{}", file_base.display());
            for suffix in ["-wal", "-shm"] {
                let file = sidecar(file_base, suffix);
                assert!(file.exists(), "no {}", file.display());
                assert_eq!(mode(&file), 0o600, "{}", file.display());
            }
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn open_tightens_existing_database_files() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("sa.db");
        let cache = Store::cache_db_path(&db);
        {
            let store = Store::open(&db).await.unwrap();
            store.insert_repo(&repo("/repos/a")).await.unwrap();
            store
                .save_sync_state("p", "r", &SyncState::default())
                .await
                .unwrap();
        }
        // As left by an earlier build, readable by everyone.
        for base in [&db, &cache] {
            for file in [base.clone(), sidecar(base, "-wal"), sidecar(base, "-shm")] {
                if file.exists() {
                    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o644))
                        .unwrap();
                }
            }
        }
        let store = Store::open(&db).await.unwrap();
        store.insert_repo(&repo("/repos/b")).await.unwrap();
        store
            .save_sync_state("p", "r2", &SyncState::default())
            .await
            .unwrap();
        for base in [&db, &cache] {
            for file in [base.clone(), sidecar(base, "-wal"), sidecar(base, "-shm")] {
                assert_eq!(mode(&file), 0o600, "{}", file.display());
            }
        }
    }

    #[tokio::test]
    async fn database_from_0001_migrates_without_touching_rows() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("old.db");
        let r = repo("/repos/old");
        let a = agent(r.id, "Old");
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
                .filter(|x| x.version == 1)
                .cloned()
                .collect::<Vec<_>>()
                .into();
            m.run(&pool).await.unwrap();
            sqlx::query(
                "INSERT INTO repos (id, path, default_branch, created_at) VALUES (?, ?, ?, ?)",
            )
            .bind(r.id.to_string())
            .bind("/repos/old")
            .bind("main")
            .bind(ts(r.created_at))
            .execute(&pool)
            .await
            .unwrap();
            sqlx::query(
                "INSERT INTO agents (id, name, color_json, repo_id, worktree_path, branch, \
                 harness_session_id, state, created_at, closed_at) \
                 VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
            )
            .bind(a.id.to_string())
            .bind(&a.name)
            .bind(serde_json::to_string(&a.color).unwrap())
            .bind(r.id.to_string())
            .bind(a.worktree_path.to_string_lossy().into_owned())
            .bind(a.branch.as_deref())
            .bind(a.harness_session_id.as_deref())
            .bind(enum_to_str(&a.state).unwrap())
            .bind(ts(a.created_at))
            .bind(None::<String>)
            .execute(&pool)
            .await
            .unwrap();
            pool.close().await;
        }
        let store = Store::open(&db).await.unwrap();
        let got = store.get_agent(a.id).await.unwrap().unwrap();
        assert_eq!(got, a);
        assert_eq!(got.intent_id, None);
        assert_eq!(store.agent_system_prompt_append(a.id).await.unwrap(), None);
        assert_eq!(store.get_repo(r.id).await.unwrap(), Some(r));
        let _ = version_from_row;
    }

    /// A repository's row as a build before migration 0010 wrote it.
    async fn insert_repo_as_before(pool: &SqlitePool, r: &Repo) {
        sqlx::query("INSERT INTO repos (id, path, source_control, created_at) VALUES (?, ?, ?, ?)")
            .bind(r.id.to_string())
            .bind(r.path.to_string_lossy().into_owned())
            .bind(source_control_json(r.source_control.as_ref()).unwrap())
            .bind(ts(r.created_at))
            .execute(pool)
            .await
            .unwrap();
    }

    /// An agent's row as a build before migration 0010 wrote it: no `program`.
    async fn insert_agent_as_before(pool: &SqlitePool, a: &Agent) {
        sqlx::query(
            "INSERT INTO agents (id, name, color_json, repo_id, worktree_path, branch, \
             harness_session_id, state, created_at, closed_at) \
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(a.id.to_string())
        .bind(&a.name)
        .bind(serde_json::to_string(&a.color).unwrap())
        .bind(a.repo_id.to_string())
        .bind(a.worktree_path.to_string_lossy().into_owned())
        .bind(a.branch.as_deref())
        .bind(a.harness_session_id.as_deref())
        .bind(enum_to_str(&a.state).unwrap())
        .bind(ts(a.created_at))
        .bind(None::<String>)
        .execute(pool)
        .await
        .unwrap();
    }

    /// An intent's row as a build before migration 0010 wrote it: no `program`.
    async fn insert_intent_as_before(pool: &SqlitePool, intent: &Intent) {
        sqlx::query(
            "INSERT INTO intents (id, repo_id, slug, state, phase_json, seed_json, \
             content_json, agent_id, created_at, updated_at, queued_at, sent_at, \
             resolved_at, last_start_error, base_branch, origin_json) \
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(intent.id.to_string())
        .bind(intent.repo_id.to_string())
        .bind(&intent.slug)
        .bind(enum_to_str(&intent.state).unwrap())
        .bind(serde_json::to_string(&intent.phase).unwrap())
        .bind(serde_json::to_string(&intent.seed).unwrap())
        .bind(serde_json::to_string(&intent.content).unwrap())
        .bind(intent.agent_id.map(|a| a.to_string()))
        .bind(ts(intent.created_at))
        .bind(ts(intent.updated_at))
        .bind(intent.queued_at.map(ts))
        .bind(intent.sent_at.map(ts))
        .bind(intent.resolved_at.map(ts))
        .bind(intent.last_start_error.as_deref())
        .bind(intent.base_branch.as_deref())
        .bind(origin_json(intent).unwrap())
        .execute(pool)
        .await
        .unwrap();
    }

    /// A message's row as a build before migration 0022 wrote it: no `mode`.
    async fn insert_message_before_mode(pool: &SqlitePool, m: &ChatMessage) {
        sqlx::query(
            "INSERT INTO messages (id, agent_id, seq, role, text, created_at) \
             VALUES (?, ?, ?, ?, ?, ?)",
        )
        .bind(m.id.to_string())
        .bind(m.agent_id.to_string())
        .bind(i64::try_from(m.seq).unwrap())
        .bind(enum_to_str(&m.role).unwrap())
        .bind(&m.text)
        .bind(ts(m.created_at))
        .execute(pool)
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn a_database_from_before_0014_gains_the_tables_and_loses_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("before-0014.db");
        let r = repo("/repos/before-monitors");
        let a = agent(r.id, "Before monitors");
        {
            let opts = SqliteConnectOptions::new()
                .filename(&db)
                .create_if_missing(true)
                .foreign_keys(true);
            let pool = SqlitePool::connect_with(opts).await.unwrap();
            // Every migration below this one (the literal is this file's number).
            let mut m = sqlx::migrate!("./migrations");
            m.migrations = m
                .migrations
                .iter()
                .filter(|x| x.version < 14)
                .cloned()
                .collect::<Vec<_>>()
                .into();
            m.run(&pool).await.unwrap();
            insert_repo_as_before(&pool, &r).await;
            insert_agent_as_before(&pool, &a).await;
            // The filter held: this migration's tables are not there yet.
            assert!(sqlx::query("SELECT id FROM monitors")
                .fetch_all(&pool)
                .await
                .is_err());
            pool.close().await;
        }
        let store = Store::open(&db).await.unwrap();
        assert_eq!(store.get_agent(a.id).await.unwrap().unwrap(), a);
        assert_eq!(store.get_repo(r.id).await.unwrap(), Some(r));
        for (table, count) in [
            ("monitors", "SELECT COUNT(*) FROM monitors"),
            ("monitor_state", "SELECT COUNT(*) FROM monitor_state"),
            ("alerts", "SELECT COUNT(*) FROM alerts"),
        ] {
            let count: i64 = sqlx::query_scalar(count)
                .fetch_one(store.state.reader())
                .await
                .unwrap();
            assert_eq!(count, 0, "{table} is there and empty");
        }
    }

    #[tokio::test]
    async fn a_database_from_before_0018_gains_plugin_vocabulary_and_loses_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("before-0018.db");
        let r = repo("/repos/before-vocabulary");
        let a = agent(r.id, "Before vocabulary");
        {
            let opts = SqliteConnectOptions::new()
                .filename(&db)
                .create_if_missing(true)
                .foreign_keys(true);
            let pool = SqlitePool::connect_with(opts).await.unwrap();
            // Every migration below this one (the literal is this file's number).
            let mut m = sqlx::migrate!("./migrations");
            m.migrations = m
                .migrations
                .iter()
                .filter(|x| x.version < 18)
                .cloned()
                .collect::<Vec<_>>()
                .into();
            m.run(&pool).await.unwrap();
            insert_repo_as_before(&pool, &r).await;
            insert_agent_as_before(&pool, &a).await;
            // The filter held: this migration's table is not there yet.
            assert!(sqlx::query("SELECT plugin_id FROM plugin_vocabulary")
                .fetch_all(&pool)
                .await
                .is_err());
            pool.close().await;
        }
        let store = Store::open(&db).await.unwrap();
        assert_eq!(store.get_agent(a.id).await.unwrap().unwrap(), a);
        assert_eq!(store.get_repo(r.id).await.unwrap(), Some(r));
        let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM plugin_vocabulary")
            .fetch_one(store.state.reader())
            .await
            .unwrap();
        assert_eq!(count, 0, "plugin_vocabulary is there and empty");
    }

    #[tokio::test]
    async fn a_database_from_before_0019_reads_its_agents_unsandboxed_and_loses_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("before-0019.db");
        let r = repo("/repos/before-sandboxes");
        let worktree = agent(r.id, "Before worktree");
        let folder = Agent {
            worktree_path: r.path.clone(),
            branch: None,
            isolation: Isolation::Folder,
            ..agent(r.id, "Before folder")
        };
        {
            let opts = SqliteConnectOptions::new()
                .filename(&db)
                .create_if_missing(true)
                .foreign_keys(true);
            let pool = SqlitePool::connect_with(opts).await.unwrap();
            // Every migration below this one (the literal is this file's number).
            let mut m = sqlx::migrate!("./migrations");
            m.migrations = m
                .migrations
                .iter()
                .filter(|x| x.version < 19)
                .cloned()
                .collect::<Vec<_>>()
                .into();
            m.run(&pool).await.unwrap();
            insert_repo_as_before(&pool, &r).await;
            insert_agent_as_before(&pool, &worktree).await;
            // A folder agent as the build before wrote it: no branch.
            insert_agent_as_before(
                &pool,
                &Agent {
                    branch: Some(String::new()),
                    ..folder.clone()
                },
            )
            .await;
            sqlx::query("UPDATE agents SET isolation = 'folder' WHERE id = ?")
                .bind(folder.id.to_string())
                .execute(&pool)
                .await
                .unwrap();
            // The defaults as the build before saved them: an isolation, no sandbox.
            sqlx::query(
                "INSERT INTO settings (key, value_json) VALUES ('agent_defaults', \
                 '{\"queue_limit\":3,\"isolation\":{\"default\":\"container\"}}')",
            )
            .execute(&pool)
            .await
            .unwrap();
            // The filter held: this migration's column and table are not there yet.
            assert!(sqlx::query("SELECT sandbox_json FROM agents")
                .fetch_all(&pool)
                .await
                .is_err());
            assert!(sqlx::query("SELECT id FROM sandbox_records")
                .fetch_all(&pool)
                .await
                .is_err());
            pool.close().await;
        }
        let store = Store::open(&db).await.unwrap();
        assert_eq!(store.get_agent(worktree.id).await.unwrap(), Some(worktree));
        assert_eq!(store.get_agent(folder.id).await.unwrap(), Some(folder));
        assert_eq!(store.get_repo(r.id).await.unwrap(), Some(r));
        let defaults = store.agent_defaults().await.unwrap();
        assert_eq!(defaults.queue_limit, Some(3));
        assert_eq!(defaults.isolation.default, Isolation::Container);
        assert_eq!(defaults.isolation.sandbox, SandboxSettings::default());
        let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM sandbox_records")
            .fetch_one(store.state.reader())
            .await
            .unwrap();
        assert_eq!(count, 0, "sandbox_records is there and empty");
        for kind in SandboxKind::ALL {
            assert!(!store.has_open_sandboxed_agent(kind).await.unwrap());
        }
    }

    #[tokio::test]
    async fn a_database_from_before_0022_gains_the_mode_and_loses_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("before-0022.db");
        let r = repo("/repos/before-modes");
        let a = agent(r.id, "Before modes");
        let msg = ChatMessage {
            id: MessageId::new(),
            agent_id: a.id,
            seq: 1,
            role: Role::User,
            text: "hi".into(),
            created_at: Utc::now(),
            mode: None,
        };
        {
            let opts = SqliteConnectOptions::new()
                .filename(&db)
                .create_if_missing(true)
                .foreign_keys(true);
            let pool = SqlitePool::connect_with(opts).await.unwrap();
            // Every migration below this one (the literal is this file's number).
            let mut m = sqlx::migrate!("./migrations");
            m.migrations = m
                .migrations
                .iter()
                .filter(|x| x.version < 22)
                .cloned()
                .collect::<Vec<_>>()
                .into();
            m.run(&pool).await.unwrap();
            insert_repo_as_before(&pool, &r).await;
            insert_agent_as_before(&pool, &a).await;
            insert_message_before_mode(&pool, &msg).await;
            // The filter held: this migration's column is not there yet.
            let missing = sqlx::query("SELECT mode FROM messages")
                .fetch_all(&pool)
                .await
                .unwrap_err()
                .to_string();
            assert!(
                missing.contains("no such column: mode"),
                "the column is not there yet: {missing}"
            );
            pool.close().await;
        }
        let store = Store::open(&db).await.unwrap();
        assert_eq!(store.get_agent(a.id).await.unwrap().unwrap(), a);
        assert_eq!(store.get_repo(r.id).await.unwrap(), Some(r));
        assert_eq!(
            store.list_messages(a.id, 0, 10).await.unwrap(),
            vec![msg.clone()]
        );
        let mode: Result<Option<String>, _> =
            sqlx::query_scalar("SELECT mode FROM messages WHERE id = ?")
                .bind(msg.id.to_string())
                .fetch_one(store.state.reader())
                .await;
        assert!(
            matches!(mode, Ok(None)),
            "the mode is there, and empty: {mode:?}"
        );
    }

    #[tokio::test]
    async fn agents_and_intents_made_before_0010_are_claude_code_s_and_the_default_program_s() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("before-0010.db");
        let r = repo("/repos/before");
        let a = agent(r.id, "Before");
        let i = intent(r.id, "before");
        {
            let opts = SqliteConnectOptions::new()
                .filename(&db)
                .create_if_missing(true)
                .foreign_keys(true);
            let pool = SqlitePool::connect_with(opts).await.unwrap();
            // Every migration below this one (the literal is this file's number).
            let mut m = sqlx::migrate!("./migrations");
            m.migrations = m
                .migrations
                .iter()
                .filter(|x| x.version < 10)
                .cloned()
                .collect::<Vec<_>>()
                .into();
            m.run(&pool).await.unwrap();
            insert_repo_as_before(&pool, &r).await;
            insert_agent_as_before(&pool, &a).await;
            insert_intent_as_before(&pool, &i).await;
            // The filter held: this migration's column is not there yet.
            assert!(sqlx::query("SELECT program FROM agents")
                .fetch_all(&pool)
                .await
                .is_err());
            pool.close().await;
        }
        let store = Store::open(&db).await.unwrap();
        assert_eq!(
            store.get_agent(a.id).await.unwrap().unwrap().program,
            AgentProgram::ClaudeCode
        );
        assert_eq!(store.get_intent(i.id).await.unwrap().unwrap().program, None);
        // A new agent of another program, and an intent that names one, read back.
        let mut codex = agent(r.id, "Codex agent");
        codex.program = AgentProgram::Codex;
        store.insert_agent(&codex).await.unwrap();
        assert_eq!(
            store.get_agent(codex.id).await.unwrap().unwrap().program,
            AgentProgram::Codex
        );
        let mut named = store.get_intent(i.id).await.unwrap().unwrap();
        named.program = Some(AgentProgram::Agy);
        store.save_intent(&named).await.unwrap();
        assert_eq!(
            store.get_intent(i.id).await.unwrap().unwrap().program,
            Some(AgentProgram::Agy)
        );
        // A save with no program clears it: back to the default program.
        named.program = None;
        store.save_intent(&named).await.unwrap();
        assert_eq!(store.get_intent(i.id).await.unwrap().unwrap().program, None);
        // An intent that names a program when it is made reads back too.
        let mut made = intent(r.id, "made-for-codex");
        made.program = Some(AgentProgram::Codex);
        store
            .insert_intent(&made, &version(&made, 1))
            .await
            .unwrap();
        assert_eq!(
            store.get_intent(made.id).await.unwrap().unwrap().program,
            Some(AgentProgram::Codex)
        );
    }

    #[tokio::test]
    async fn a_database_from_before_0013_moves_its_plan_readings_to_claude_code_and_keeps_its_usage(
    ) {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("before-0013.db");
        let same = "2026-11-28T14:00:00.000000000Z";
        let later = "2026-11-28T15:00:00.000000000Z";
        {
            let opts = SqliteConnectOptions::new()
                .filename(&db)
                .create_if_missing(true)
                .foreign_keys(true);
            let pool = SqlitePool::connect_with(opts).await.unwrap();
            // Every migration below this one (the literal is this file's number).
            let mut m = sqlx::migrate!("./migrations");
            m.migrations = m
                .migrations
                .iter()
                .filter(|x| x.version < 13)
                .cloned()
                .collect::<Vec<_>>()
                .into();
            m.run(&pool).await.unwrap();
            for (window, status, seen_at) in [
                ("seven_day", "allowed", same),
                ("five_hour", "rejected", same),
                ("unknown", "allowed_warning", later),
            ] {
                sqlx::query(
                    "INSERT INTO plan_windows (window, status, utilization, resets_at, seen_at) \
                     VALUES (?, ?, 0.5, NULL, ?)",
                )
                .bind(window)
                .bind(status)
                .bind(seen_at)
                .execute(&pool)
                .await
                .unwrap();
            }
            for (kind, input) in [("turn", 7_i64), ("polish", 9)] {
                sqlx::query(
                    "INSERT INTO run_usage (kind, agent_id, intent_id, ended_at, input_tokens, \
                     output_tokens, cache_creation_tokens, cache_read_tokens, cost_usd) \
                     VALUES (?, NULL, NULL, ?, ?, 1, 2, 3, NULL)",
                )
                .bind(kind)
                .bind(same)
                .bind(input)
                .execute(&pool)
                .await
                .unwrap();
            }
            // The filter held: this migration's column is not there yet.
            assert!(sqlx::query("SELECT program FROM plan_windows")
                .fetch_all(&pool)
                .await
                .is_err());
            pool.close().await;
        }
        let store = Store::open(&db).await.unwrap();
        let windows = store.plan_windows().await.unwrap();
        assert_eq!(
            windows
                .iter()
                .map(|w| (w.program, w.window.as_str(), w.seen_at))
                .collect::<Vec<_>>(),
            [
                (AgentProgram::ClaudeCode, "seven_day", t(same)),
                (AgentProgram::ClaudeCode, "five_hour", t(same)),
                (AgentProgram::ClaudeCode, "unknown", t(later)),
            ]
        );
        let rows = store.run_usage_rows().await.unwrap();
        assert_eq!(
            rows.iter()
                .map(|r| (r.program, r.kind, r.usage.input_tokens, r.ended_at))
                .collect::<Vec<_>>(),
            [
                (AgentProgram::ClaudeCode, RunKind::Turn, 7, t(same)),
                (AgentProgram::ClaudeCode, RunKind::Polish, 9, t(same)),
            ]
        );
        assert!(store.program_holds().await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn a_database_from_before_0007_gains_empty_usage_and_keeps_its_defaults() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("old.db");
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
                .filter(|x| x.version < 7)
                .cloned()
                .collect::<Vec<_>>()
                .into();
            m.run(&pool).await.unwrap();
            sqlx::query("INSERT INTO settings (key, value_json) VALUES (?, ?)")
                .bind("agent_defaults")
                .bind(r#"{"queue_limit":3}"#)
                .execute(&pool)
                .await
                .unwrap();
            pool.close().await;
        }
        let store = Store::open(&db).await.unwrap();
        let d: AgentDefaults = store.get_setting("agent_defaults").await.unwrap().unwrap();
        assert_eq!(
            d,
            AgentDefaults {
                queue_limit: Some(3),
                limits: Limits::default(),
                ..AgentDefaults::default()
            }
        );
        let (t0, t1) = (t("2026-11-28T00:00:00Z"), t("2026-11-29T00:00:00Z"));
        assert_eq!(store.usage_between(t0, t1).await.unwrap().runs, 0);
        assert!(store.plan_windows().await.unwrap().is_empty());
        assert!(store.run_usage_rows().await.unwrap().is_empty());
    }

    /// A database as 0014 left it (the migrations before 0015) holding one
    /// repository, an agent with no branch and one with a branch, and the
    /// agent defaults of the 0007 days.
    async fn database_before_0015(db: &std::path::Path, ids: (RepoId, AgentId, AgentId)) {
        let (repo, plain, git) = ids;
        let opts = SqliteConnectOptions::new()
            .filename(db)
            .create_if_missing(true)
            .foreign_keys(true);
        let pool = SqlitePool::connect_with(opts).await.unwrap();
        let mut m = sqlx::migrate!("./migrations");
        m.migrations = m
            .migrations
            .iter()
            .filter(|x| x.version < 15)
            .cloned()
            .collect::<Vec<_>>()
            .into();
        m.run(&pool).await.unwrap();
        sqlx::query(
            "INSERT INTO repos (id, path, created_at) VALUES (?, '/repos/old', '2026-12-01T00:00:00Z')",
        )
        .bind(repo.to_string())
        .execute(&pool)
        .await
        .unwrap();
        for (id, name, branch) in [(plain, "Mercury", ""), (git, "Venus", "agent/venus-1")] {
            sqlx::query(
                "INSERT INTO agents (id, name, color_json, repo_id, worktree_path, branch, state, created_at) \
                 VALUES (?, ?, '{\"l\":0.5,\"c\":0.25,\"h\":180.0}', ?, '/repos/old', ?, 'idle', '2026-12-01T00:00:00Z')",
            )
            .bind(id.to_string())
            .bind(name)
            .bind(repo.to_string())
            .bind(branch)
            .execute(&pool)
            .await
            .unwrap();
        }
        sqlx::query("INSERT INTO settings (key, value_json) VALUES ('agent_defaults', '{\"queue_limit\":3}')")
            .execute(&pool)
            .await
            .unwrap();
        pool.close().await;
    }

    #[tokio::test]
    async fn a_database_from_before_0015_reads_its_agents_as_folder_and_worktree() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("old.db");
        let (repo, plain, git) = (RepoId::new(), AgentId::new(), AgentId::new());
        database_before_0015(&db, (repo, plain, git)).await;
        let store = Store::open(&db).await.unwrap();
        let p = store.get_agent(plain).await.unwrap().unwrap();
        assert_eq!(
            (p.branch, p.isolation, p.delivery),
            (None, Isolation::Folder, None)
        );
        let g = store.get_agent(git).await.unwrap().unwrap();
        assert_eq!(
            (g.branch.as_deref(), g.isolation, g.delivery),
            (Some("agent/venus-1"), Isolation::Worktree, None)
        );
        assert_eq!(
            store.agent_defaults().await.unwrap().isolation,
            IsolationSettings::default()
        );
        assert!(!store.has_open_container_agent().await.unwrap());
    }

    #[tokio::test]
    async fn an_agent_s_isolation_and_delivery_are_kept_and_open_container_agents_counted() {
        let store = Store::open_in_memory().await.unwrap();
        let r = repo("/repos/c");
        store.insert_repo(&r).await.unwrap();
        let worktree = agent(r.id, "venus");
        store.insert_agent(&worktree).await.unwrap();
        assert!(
            !store.has_open_container_agent().await.unwrap(),
            "a worktree agent is not one"
        );
        let container = Agent {
            isolation: Isolation::Container,
            delivery: Some(Delivery {
                commit: "0123456789abcdef0123456789abcdef01234567".into(),
                branch: "agent/mars".into(),
                remote: "https://example.test/octo/alpha".into(),
                at: t("2026-12-03T10:00:00Z"),
            }),
            ..agent(r.id, "mars")
        };
        store.insert_agent(&container).await.unwrap();
        assert_eq!(
            store.get_agent(container.id).await.unwrap(),
            Some(container.clone())
        );
        assert!(store.has_open_container_agent().await.unwrap());
        store
            .close_agent(container.id, t("2026-12-03T11:00:00Z"))
            .await
            .unwrap();
        assert!(
            !store.has_open_container_agent().await.unwrap(),
            "a closed one is not counted"
        );
    }

    #[tokio::test]
    async fn on_disk_store_applies_wal_pragmas_and_truncates_wal_on_close() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("tuned.db");
        let store = Store::open(&db).await.unwrap();
        store.insert_repo(&repo("/repos/tuned")).await.unwrap();
        store
            .save_sync_state("p", "r", &SyncState::default())
            .await
            .unwrap();

        for db_pools in [&store.state, &store.cache] {
            for (pool, expected_cache, expected_query_only) in [
                (db_pools.writer(), -32000_i64, 0_i64),
                (db_pools.reader(), -16000_i64, 1_i64),
            ] {
                let journal_mode: String = sqlx::query_scalar("PRAGMA journal_mode")
                    .fetch_one(pool)
                    .await
                    .unwrap();
                assert_eq!(journal_mode, "wal");

                let synchronous: i64 = sqlx::query_scalar("PRAGMA synchronous")
                    .fetch_one(pool)
                    .await
                    .unwrap();
                assert_eq!(synchronous, 1);

                let temp_store: i64 = sqlx::query_scalar("PRAGMA temp_store")
                    .fetch_one(pool)
                    .await
                    .unwrap();
                assert_eq!(temp_store, 2);

                let cache_size: i64 = sqlx::query_scalar("PRAGMA cache_size")
                    .fetch_one(pool)
                    .await
                    .unwrap();
                assert_eq!(cache_size, expected_cache);

                let mmap_size: i64 = sqlx::query_scalar("PRAGMA mmap_size")
                    .fetch_one(pool)
                    .await
                    .unwrap();
                assert_eq!(mmap_size, 134_217_728);

                let query_only: i64 = sqlx::query_scalar("PRAGMA query_only")
                    .fetch_one(pool)
                    .await
                    .unwrap();
                assert_eq!(query_only, expected_query_only);
            }

            let wal_autocheckpoint: i64 = sqlx::query_scalar("PRAGMA wal_autocheckpoint")
                .fetch_one(db_pools.writer())
                .await
                .unwrap();
            assert_eq!(wal_autocheckpoint, 1000);
        }

        let write_err = sqlx::query("DELETE FROM repos")
            .execute(store.state.reader())
            .await
            .unwrap_err();
        assert!(
            write_err.to_string().to_lowercase().contains("readonly")
                || write_err.to_string().to_lowercase().contains("read-only"),
            "unexpected reader write error: {write_err}"
        );

        let cache_write_err = sqlx::query("DELETE FROM resource_sync")
            .execute(store.cache.reader())
            .await
            .unwrap_err();
        assert!(
            cache_write_err
                .to_string()
                .to_lowercase()
                .contains("readonly")
                || cache_write_err
                    .to_string()
                    .to_lowercase()
                    .contains("read-only"),
            "unexpected cache reader write error: {cache_write_err}"
        );

        let wal_of = |p: &Path| {
            let mut name = p.as_os_str().to_owned();
            name.push("-wal");
            PathBuf::from(name)
        };
        let state_wal = wal_of(&db);
        let cache_wal = wal_of(&Store::cache_db_path(&db));
        assert!(state_wal.exists());
        assert!(cache_wal.exists());
        assert!(std::fs::metadata(&state_wal).unwrap().len() > 0);
        assert!(std::fs::metadata(&cache_wal).unwrap().len() > 0);

        store.close().await;
        for wal in [state_wal, cache_wal] {
            if wal.exists() {
                assert_eq!(std::fs::metadata(&wal).unwrap().len(), 0);
            }
        }
    }

    #[tokio::test]
    async fn concurrent_writers_and_readers_have_zero_busy_errors() {
        use smithagents_core::agent::Role;
        use smithagents_plugin_protocol::{Item as PluginItem, Manifest, SortDir, SyncPage};

        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("stress.db");
        let store = Store::open(&db).await.unwrap();
        let a = seeded(&store, &["Earth"]).await.remove(0);
        let manifest = Manifest::parse(
            "id = \"stress\"\nname = \"Stress\"\nversion = \"0.1.0\"\ncontract = 1\n\
             host = \"in-process\"\n[[resources]]\nkind = \"issue\"\nlabel = \"Issues\"\n\
             interval_secs = 60\n",
        )
        .unwrap();
        let decl = manifest.resource("issue").unwrap().clone();

        let mut writers = Vec::new();
        for w in 0..8usize {
            let s = store.clone();
            let m = manifest.clone();
            writers.push(tokio::spawn(async move {
                for step in 0..10usize {
                    let page = SyncPage::new(vec![PluginItem::new(
                        format!("w{w}-{step}"),
                        format!("Item {w} {step}"),
                    )
                    .with_updated_at(Some(Utc::now()))
                    .with_version(Some("1".into()))])
                    .with_done(true)
                    .with_snapshot_complete(true);
                    s.apply_page("stress", "issue", "r1", &page, Utc::now(), None, false, &m)
                        .await
                        .unwrap();
                    s.append_message(a.id, Role::User, &format!("msg-{w}-{step}"))
                        .await
                        .unwrap();
                }
            }));
        }

        let mut readers = Vec::new();
        for _ in 0..8usize {
            let s = store.clone();
            let d = decl.clone();
            readers.push(tokio::spawn(async move {
                let mut max_read = Duration::ZERO;
                for _ in 0..20usize {
                    let t0 = std::time::Instant::now();
                    let _ = s
                        .list_items(
                            "stress",
                            &d,
                            &ItemsQuery {
                                limit: 25,
                                after: None,
                                q: None,
                                sort: ("updated_at", SortDir::Desc),
                                filter: None,
                                parent: None,
                            },
                            Utc::now(),
                        )
                        .await
                        .unwrap();
                    let _ = s.list_messages(a.id, 0, 50).await.unwrap();
                    max_read = max_read.max(t0.elapsed());
                }
                max_read
            }));
        }

        for h in writers {
            h.await.unwrap();
        }
        let mut worst_read = Duration::ZERO;
        for h in readers {
            worst_read = worst_read.max(h.await.unwrap());
        }
        assert!(
            worst_read < Duration::from_secs(2),
            "reader latency unexpectedly high under write load: {worst_read:?}"
        );
        assert_eq!(store.count_items("stress", "issue").await.unwrap(), 80);
        assert_eq!(store.list_messages(a.id, 0, 100).await.unwrap().len(), 80);
        store.close().await;
    }

    /// A store on a file in a temporary directory and a second connection to
    /// the same file, to write what the store's own methods cannot (a
    /// spelling this build does not know).
    async fn store_and_raw_pool() -> (Store, SqlitePool, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("raw.db");
        let store = Store::open(&db).await.unwrap();
        let opts = SqliteConnectOptions::new()
            .filename(&db)
            .foreign_keys(true)
            .busy_timeout(Duration::from_secs(5));
        let raw = SqlitePool::connect_with(opts).await.unwrap();
        (store, raw, dir)
    }

    #[tokio::test]
    async fn the_programs_in_use_are_the_default_and_those_of_open_agents_and_unresolved_intents() {
        use std::collections::BTreeSet;
        let (store, raw, _dir) = store_and_raw_pool().await;
        assert_eq!(
            store.programs_in_use().await.unwrap(),
            BTreeSet::from([AgentProgram::ClaudeCode])
        );
        let r = repo("/path/to/repo");
        store.insert_repo(&r).await.unwrap();
        let codex = Agent {
            program: AgentProgram::Codex,
            ..agent(r.id, "codex-open")
        };
        let agy = Agent {
            program: AgentProgram::Agy,
            ..agent(r.id, "agy-closed")
        };
        store.insert_agent(&codex).await.unwrap();
        store.insert_agent(&agy).await.unwrap();
        store.close_agent(agy.id, Utc::now()).await.unwrap();
        let done = Intent {
            state: IntentState::Resolved,
            program: Some(AgentProgram::Agy),
            ..intent(r.id, "done")
        };
        store
            .insert_intent(&done, &version(&done, 1))
            .await
            .unwrap();
        assert_eq!(
            store.programs_in_use().await.unwrap(),
            BTreeSet::from([AgentProgram::ClaudeCode, AgentProgram::Codex])
        );
        let queued = Intent {
            state: IntentState::Queued,
            program: Some(AgentProgram::Agy),
            ..intent(r.id, "queued")
        };
        store
            .insert_intent(&queued, &version(&queued, 1))
            .await
            .unwrap();
        assert_eq!(
            store.programs_in_use().await.unwrap(),
            BTreeSet::from([
                AgentProgram::ClaudeCode,
                AgentProgram::Agy,
                AgentProgram::Codex
            ])
        );
        sqlx::query("UPDATE agents SET program = 'future_program' WHERE id = ?")
            .bind(codex.id.to_string())
            .execute(&raw)
            .await
            .unwrap();
        assert_eq!(
            store.programs_in_use().await.unwrap(),
            BTreeSet::from([AgentProgram::ClaudeCode, AgentProgram::Agy]),
            "an unknown spelling is skipped"
        );
    }
}
