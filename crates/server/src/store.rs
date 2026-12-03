//! SQLite persistence for repos, agents, chat messages, intents, settings, plugin data, the
//! usage runs reported and the plan's windows.

mod action_runs;

pub use action_runs::{PlanToSend, RunRecord};

use std::collections::{BTreeSet, HashSet};
use std::path::Path;
use std::str::FromStr;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use chrono::{DateTime, SecondsFormat, TimeDelta, Utc};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use smithagents_core::agent::{Agent, AgentState, ChatMessage, Repo, Role, SourceControl};
use smithagents_core::feedback::{FeedbackRequest, SubmissionId};
use smithagents_core::ids::{AgentId, IntentId, MessageId, RepoId};
use smithagents_core::intent::{Intent, IntentFilter, IntentOrigin, IntentVersion};
use smithagents_core::limits::{PeriodUsage, PlanWindow, TurnUsage};
use smithagents_core::plugin::{ItemsPage, ResourceItem};
use smithagents_plugin_protocol::{
    unix_secs, Condition, FieldType, Filter, IndexValue, Item, Manifest, ResourceDecl, SortDir,
    Span, SyncPage,
};
use sqlx::sqlite::{
    SqliteConnectOptions, SqliteConnection, SqliteJournalMode, SqlitePoolOptions, SqliteRow,
};
use sqlx::{QueryBuilder, Row, Sqlite, SqlitePool};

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
}

fn corrupt(e: impl std::fmt::Display) -> StoreError {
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

fn ts(t: DateTime<Utc>) -> String {
    t.to_rfc3339_opts(SecondsFormat::Nanos, true)
}

fn parse_ts(s: &str) -> Result<DateTime<Utc>, StoreError> {
    Ok(DateTime::parse_from_rfc3339(s)
        .map_err(corrupt)?
        .with_timezone(&Utc))
}

fn enum_to_str<T: serde::Serialize>(v: &T) -> Result<String, StoreError> {
    match serde_json::to_value(v).map_err(corrupt)? {
        serde_json::Value::String(s) => Ok(s),
        other => Err(corrupt(format!("expected string, got {other}"))),
    }
}

fn enum_from_str<T: serde::de::DeserializeOwned>(s: &str) -> Result<T, StoreError> {
    serde_json::from_value(serde_json::Value::String(s.to_owned())).map_err(corrupt)
}

fn parse_id<T: FromStr>(s: &str) -> Result<T, StoreError>
where
    T::Err: std::fmt::Display,
{
    s.parse().map_err(corrupt)
}

fn repo_from_row(r: &SqliteRow) -> Result<Repo, StoreError> {
    Ok(Repo {
        id: parse_id(r.try_get("id")?)?,
        path: r.try_get::<String, _>("path")?.into(),
        source_control: r
            .try_get::<Option<String>, _>("source_control")?
            .as_deref()
            .map(serde_json::from_str)
            .transpose()
            .map_err(corrupt)?,
        created_at: parse_ts(r.try_get("created_at")?)?,
    })
}

/// `repos.source_control`: the JSON of `SourceControl`, `NULL` for a plain folder.
fn source_control_json(to: Option<&SourceControl>) -> Result<Option<String>, StoreError> {
    to.map(|s| serde_json::to_string(s).map_err(corrupt))
        .transpose()
}

/// `agents.branch` is `NOT NULL`: an agent that works in place is stored
/// with the empty string, which is never a branch name.
fn branch_column(branch: Option<&str>) -> &str {
    branch.unwrap_or("")
}

fn branch_from_column(stored: String) -> Option<String> {
    Some(stored).filter(|b| !b.is_empty())
}

fn agent_from_row(r: &SqliteRow) -> Result<Agent, StoreError> {
    Ok(Agent {
        id: parse_id(r.try_get("id")?)?,
        name: r.try_get("name")?,
        color: serde_json::from_str(r.try_get("color_json")?).map_err(corrupt)?,
        repo_id: parse_id(r.try_get("repo_id")?)?,
        worktree_path: r.try_get::<String, _>("worktree_path")?.into(),
        branch: branch_from_column(r.try_get("branch")?),
        harness_session_id: r.try_get("harness_session_id")?,
        state: enum_from_str(r.try_get("state")?)?,
        created_at: parse_ts(r.try_get("created_at")?)?,
        closed_at: r
            .try_get::<Option<String>, _>("closed_at")?
            .as_deref()
            .map(parse_ts)
            .transpose()?,
        intent_id: r
            .try_get::<Option<String>, _>("intent_id")?
            .as_deref()
            .map(parse_id)
            .transpose()?,
        program: enum_from_str(r.try_get("program")?)?,
    })
}

fn opt_ts(r: &SqliteRow, col: &str) -> Result<Option<DateTime<Utc>>, StoreError> {
    r.try_get::<Option<String>, _>(col)?
        .as_deref()
        .map(parse_ts)
        .transpose()
}

fn intent_from_row(r: &SqliteRow, warned: &UnreadableOrigins) -> Result<Intent, StoreError> {
    let id = parse_id(r.try_get("id")?)?;
    Ok(Intent {
        id,
        repo_id: parse_id(r.try_get("repo_id")?)?,
        slug: r.try_get("slug")?,
        state: enum_from_str(r.try_get("state")?)?,
        phase: serde_json::from_str(r.try_get("phase_json")?).map_err(corrupt)?,
        seed: serde_json::from_str(r.try_get("seed_json")?).map_err(corrupt)?,
        content: serde_json::from_str(r.try_get("content_json")?).map_err(corrupt)?,
        agent_id: r
            .try_get::<Option<String>, _>("agent_id")?
            .as_deref()
            .map(parse_id)
            .transpose()?,
        created_at: parse_ts(r.try_get("created_at")?)?,
        updated_at: parse_ts(r.try_get("updated_at")?)?,
        queued_at: opt_ts(r, "queued_at")?,
        sent_at: opt_ts(r, "sent_at")?,
        resolved_at: opt_ts(r, "resolved_at")?,
        last_start_error: r.try_get("last_start_error")?,
        base_branch: r.try_get("base_branch")?,
        origin: origin_from_column(id, r.try_get("origin_json")?, warned),
        program: r
            .try_get::<Option<String>, _>("program")?
            .as_deref()
            .map(enum_from_str)
            .transpose()?,
    })
}

/// `intents.program`: the program's wire word, `NULL` for the default program.
fn program_column(intent: &Intent) -> Result<Option<String>, StoreError> {
    intent.program.as_ref().map(enum_to_str).transpose()
}

/// `intents.origin_json`: the JSON of `IntentOrigin`, `NULL` for none. A
/// value that is not one (edited by hand, cut short, or of a kind a later
/// build added) reads as no origin, so that one unreadable column neither
/// hides the intent nor stops the daemon's start. The row keeps the value:
/// a save never replaces a stored origin with none ([`update_intent`]). The
/// warning names the intent and never the value, once per intent while the
/// store is open ([`UnreadableOrigins`]).
fn origin_from_column(
    id: IntentId,
    stored: Option<String>,
    warned: &UnreadableOrigins,
) -> Option<IntentOrigin> {
    match serde_json::from_str(&stored?) {
        Ok(origin) => Some(origin),
        Err(e) => {
            if warned.first_sight(id) {
                tracing::warn!(intent_id = %id, category = ?e.classify(), "the stored origin of an intent cannot be read, so it reads as none");
            }
            None
        }
    }
}

/// How many intents with an unreadable origin a store remembers having
/// warned about.
const MAX_WARNED_ORIGINS: usize = 1024;

/// The intents whose stored origin could not be read and was warned about,
/// shared by a store's clones, so each is warned about once while the store
/// is open rather than at every read. It holds at most
/// [`MAX_WARNED_ORIGINS`]: past that, an intent it does not hold is warned
/// about at each read, so no unreadable origin goes unreported.
#[derive(Clone, Default)]
struct UnreadableOrigins(Arc<Mutex<HashSet<IntentId>>>);

impl UnreadableOrigins {
    /// Whether to warn about intent `id` now: at its first unreadable read,
    /// and at every one while the set is full and does not hold it.
    fn first_sight(&self, id: IntentId) -> bool {
        let mut seen = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if seen.contains(&id) {
            return false;
        }
        if seen.len() < MAX_WARNED_ORIGINS {
            seen.insert(id);
        }
        true
    }
}

fn version_from_row(r: &SqliteRow) -> Result<IntentVersion, StoreError> {
    Ok(IntentVersion {
        intent_id: parse_id(r.try_get("intent_id")?)?,
        version: u32::try_from(r.try_get::<i64, _>("version")?).map_err(corrupt)?,
        author: enum_from_str(r.try_get("author")?)?,
        content: serde_json::from_str(r.try_get("content_json")?).map_err(corrupt)?,
        at: parse_ts(r.try_get("at")?)?,
    })
}

fn origin_json(intent: &Intent) -> Result<Option<String>, StoreError> {
    intent
        .origin
        .as_ref()
        .map(|o| serde_json::to_string(o).map_err(corrupt))
        .transpose()
}

/// One feedback submission: the request as sent and how far it got.
#[derive(Debug, Clone, PartialEq)]
pub struct Submission {
    pub id: SubmissionId,
    pub repo_id: RepoId,
    pub request: FeedbackRequest,
    pub title: String,
    pub branch: String,
    pub commit: String,
    pub folder: String,
    pub pushed: bool,
    pub intent_id: Option<IntentId>,
    pub issue_url: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

fn submission_from_row(r: &SqliteRow) -> Result<Submission, StoreError> {
    Ok(Submission {
        id: parse_id(r.try_get("id")?)?,
        repo_id: parse_id(r.try_get("repo_id")?)?,
        request: serde_json::from_str(r.try_get("request_json")?).map_err(corrupt)?,
        title: r.try_get("title")?,
        branch: r.try_get("branch")?,
        commit: r.try_get("commit_sha")?,
        folder: r.try_get("folder")?,
        pushed: r.try_get("pushed")?,
        intent_id: r
            .try_get::<Option<String>, _>("intent_id")?
            .as_deref()
            .map(parse_id)
            .transpose()?,
        issue_url: r.try_get("issue_url")?,
        created_at: parse_ts(r.try_get("created_at")?)?,
        updated_at: parse_ts(r.try_get("updated_at")?)?,
    })
}

fn map_intent_conflict(e: sqlx::Error) -> StoreError {
    match e {
        sqlx::Error::Database(d)
            if d.is_unique_violation()
                && d.message().contains("intents.repo_id")
                && d.message().contains("intents.slug") =>
        {
            StoreError::Conflict("an intent with this slug already exists in the repo".into())
        }
        e => e.into(),
    }
}

fn message_from_row(r: &SqliteRow) -> Result<ChatMessage, StoreError> {
    Ok(ChatMessage {
        id: parse_id(r.try_get("id")?)?,
        agent_id: parse_id(r.try_get("agent_id")?)?,
        seq: u64::try_from(r.try_get::<i64, _>("seq")?).map_err(corrupt)?,
        role: enum_from_str(r.try_get("role")?)?,
        text: r.try_get("text")?,
        created_at: parse_ts(r.try_get("created_at")?)?,
    })
}

async fn insert_version(
    tx: &mut sqlx::SqliteConnection,
    v: &IntentVersion,
    number: i64,
) -> Result<(), StoreError> {
    sqlx::query(
        "INSERT INTO intent_versions (intent_id, version, author, content_json, at) \
         VALUES (?, ?, ?, ?, ?)",
    )
    .bind(v.intent_id.to_string())
    .bind(number)
    .bind(enum_to_str(&v.author)?)
    .bind(serde_json::to_string(&v.content).map_err(corrupt)?)
    .bind(ts(v.at))
    .execute(tx)
    .await?;
    Ok(())
}

async fn next_version(
    tx: &mut sqlx::SqliteConnection,
    intent_id: IntentId,
) -> Result<i64, StoreError> {
    Ok(sqlx::query_scalar(
        "SELECT COALESCE(MAX(version), 0) + 1 FROM intent_versions WHERE intent_id = ?",
    )
    .bind(intent_id.to_string())
    .fetch_one(tx)
    .await?)
}

/// Full row update, except that an intent without an origin keeps whatever
/// origin the row holds: one is there only when this build could not read
/// it ([`origin_from_column`]), since nothing clears an origin once stored.
async fn update_intent(
    conn: &mut sqlx::SqliteConnection,
    intent: &Intent,
) -> Result<(), StoreError> {
    sqlx::query(
        "UPDATE intents SET repo_id = ?, slug = ?, state = ?, phase_json = ?, \
         seed_json = ?, content_json = ?, agent_id = ?, created_at = ?, updated_at = ?, \
         queued_at = ?, sent_at = ?, resolved_at = ?, last_start_error = ?, \
         base_branch = ?, origin_json = COALESCE(?, origin_json), program = ? WHERE id = ?",
    )
    .bind(intent.repo_id.to_string())
    .bind(&intent.slug)
    .bind(enum_to_str(&intent.state)?)
    .bind(serde_json::to_string(&intent.phase).map_err(corrupt)?)
    .bind(serde_json::to_string(&intent.seed).map_err(corrupt)?)
    .bind(serde_json::to_string(&intent.content).map_err(corrupt)?)
    .bind(intent.agent_id.map(|a| a.to_string()))
    .bind(ts(intent.created_at))
    .bind(ts(intent.updated_at))
    .bind(intent.queued_at.map(ts))
    .bind(intent.sent_at.map(ts))
    .bind(intent.resolved_at.map(ts))
    .bind(intent.last_start_error.as_deref())
    .bind(intent.base_branch.as_deref())
    .bind(origin_json(intent)?)
    .bind(program_column(intent)?)
    .bind(intent.id.to_string())
    .execute(conn)
    .await
    .map_err(map_intent_conflict)?;
    Ok(())
}

#[derive(Clone)]
pub struct Store {
    pool: SqlitePool,
    unreadable_origins: UnreadableOrigins,
}

impl Store {
    /// Opens (creating if needed) the database file and runs migrations.
    ///
    /// The database and its `-wal`/`-shm` files hold chat transcripts, so they
    /// are owner-only (0600): a new database file is created that way before
    /// SQLite opens it (SQLite gives the `-wal` and `-shm` files the mode of
    /// the database), and existing files are tightened.
    pub async fn open(path: &Path) -> Result<Store, StoreError> {
        restrict_db_files(path)?;
        let opts = SqliteConnectOptions::new()
            .filename(path)
            .create_if_missing(true)
            .journal_mode(SqliteJournalMode::Wal)
            .foreign_keys(true)
            .busy_timeout(Duration::from_secs(5));
        let pool = SqlitePoolOptions::new()
            .max_connections(8)
            .connect_with(opts)
            .await?;
        let store = Self::migrated(pool).await?;
        // The -wal and -shm files exist now; tighten any left by an older build.
        restrict_db_files(path)?;
        Ok(store)
    }

    /// Opens a private in-memory database (single connection, so it is not shared).
    pub async fn open_in_memory() -> Result<Store, StoreError> {
        let opts = SqliteConnectOptions::from_str("sqlite::memory:")?.foreign_keys(true);
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(opts)
            .await?;
        Self::migrated(pool).await
    }

    async fn migrated(pool: SqlitePool) -> Result<Store, StoreError> {
        sqlx::migrate!("./migrations").run(&pool).await?;
        Ok(Store {
            pool,
            unreadable_origins: UnreadableOrigins::default(),
        })
    }

    pub async fn insert_repo(&self, repo: &Repo) -> Result<(), StoreError> {
        let res = sqlx::query(
            "INSERT INTO repos (id, path, source_control, created_at) VALUES (?, ?, ?, ?)",
        )
        .bind(repo.id.to_string())
        .bind(repo.path.to_string_lossy().into_owned())
        .bind(source_control_json(repo.source_control.as_ref())?)
        .bind(ts(repo.created_at))
        .execute(&self.pool)
        .await;
        match res {
            Ok(_) => Ok(()),
            Err(sqlx::Error::Database(e))
                if e.is_unique_violation() && e.message().contains("repos.path") =>
            {
                Err(StoreError::DuplicateRepoPath)
            }
            Err(e) => Err(e.into()),
        }
    }

    /// Records the source control of repository `id`; `None` makes it a plain
    /// folder.
    pub async fn set_repo_source_control(
        &self,
        id: RepoId,
        to: Option<&SourceControl>,
    ) -> Result<(), StoreError> {
        sqlx::query("UPDATE repos SET source_control = ? WHERE id = ?")
            .bind(source_control_json(to)?)
            .bind(id.to_string())
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    pub async fn get_repo(&self, id: RepoId) -> Result<Option<Repo>, StoreError> {
        let row = sqlx::query("SELECT * FROM repos WHERE id = ?")
            .bind(id.to_string())
            .fetch_optional(&self.pool)
            .await?;
        row.as_ref().map(repo_from_row).transpose()
    }

    pub async fn list_repos(&self) -> Result<Vec<Repo>, StoreError> {
        let rows = sqlx::query("SELECT * FROM repos ORDER BY created_at, id")
            .fetch_all(&self.pool)
            .await?;
        rows.iter().map(repo_from_row).collect()
    }

    pub async fn repo_by_path(&self, path: &Path) -> Result<Option<Repo>, StoreError> {
        let row = sqlx::query("SELECT * FROM repos WHERE path = ?")
            .bind(path.to_string_lossy().into_owned())
            .fetch_optional(&self.pool)
            .await?;
        row.as_ref().map(repo_from_row).transpose()
    }

    pub async fn insert_agent(&self, agent: &Agent) -> Result<(), StoreError> {
        self.insert_agent_with_append(agent, None).await
    }

    /// Inserts the agent row together with its system prompt append, atomically.
    pub async fn insert_agent_with_append(
        &self,
        agent: &Agent,
        system_prompt_append: Option<&str>,
    ) -> Result<(), StoreError> {
        sqlx::query(
            "INSERT INTO agents (id, name, color_json, repo_id, worktree_path, branch, \
             harness_session_id, state, created_at, closed_at, intent_id, system_prompt_append, \
             program) \
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(agent.id.to_string())
        .bind(&agent.name)
        .bind(serde_json::to_string(&agent.color).map_err(corrupt)?)
        .bind(agent.repo_id.to_string())
        .bind(agent.worktree_path.to_string_lossy().into_owned())
        .bind(branch_column(agent.branch.as_deref()))
        .bind(agent.harness_session_id.as_deref())
        .bind(enum_to_str(&agent.state)?)
        .bind(ts(agent.created_at))
        .bind(agent.closed_at.map(ts))
        .bind(agent.intent_id.map(|i| i.to_string()))
        .bind(system_prompt_append)
        .bind(enum_to_str(&agent.program)?)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub async fn get_agent(&self, id: AgentId) -> Result<Option<Agent>, StoreError> {
        let row = sqlx::query("SELECT * FROM agents WHERE id = ?")
            .bind(id.to_string())
            .fetch_optional(&self.pool)
            .await?;
        row.as_ref().map(agent_from_row).transpose()
    }

    pub async fn list_agents(&self, include_closed: bool) -> Result<Vec<Agent>, StoreError> {
        let sql = if include_closed {
            "SELECT * FROM agents ORDER BY created_at, id"
        } else {
            "SELECT * FROM agents WHERE closed_at IS NULL ORDER BY created_at, id"
        };
        let rows = sqlx::query(sql).fetch_all(&self.pool).await?;
        rows.iter().map(agent_from_row).collect()
    }

    pub async fn update_agent_state(
        &self,
        id: AgentId,
        state: AgentState,
    ) -> Result<(), StoreError> {
        sqlx::query("UPDATE agents SET state = ? WHERE id = ?")
            .bind(enum_to_str(&state)?)
            .bind(id.to_string())
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    pub async fn set_harness_session(&self, id: AgentId, session: &str) -> Result<(), StoreError> {
        sqlx::query("UPDATE agents SET harness_session_id = ? WHERE id = ?")
            .bind(session)
            .bind(id.to_string())
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// Marks every agent stored as `Working` or `Quiet` as `Dead` and returns
    /// how many changed. Run at daemon startup: such a turn belonged to a
    /// previous process and died with it.
    pub async fn mark_stale_running_agents_dead(&self) -> Result<u64, StoreError> {
        let res = sqlx::query("UPDATE agents SET state = ? WHERE state IN (?, ?)")
            .bind(enum_to_str(&AgentState::Dead)?)
            .bind(enum_to_str(&AgentState::Working)?)
            .bind(enum_to_str(&AgentState::Quiet)?)
            .execute(&self.pool)
            .await?;
        Ok(res.rows_affected())
    }

    /// Marks the agent closed at `at`. Closing an already-closed agent is a
    /// no-op (the original `closed_at` is kept); an unknown id is also a no-op.
    pub async fn close_agent(&self, id: AgentId, at: DateTime<Utc>) -> Result<(), StoreError> {
        sqlx::query("UPDATE agents SET closed_at = ? WHERE id = ? AND closed_at IS NULL")
            .bind(ts(at))
            .bind(id.to_string())
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// Appends a message, assigning the next per-agent `seq` (starting at 1)
    /// inside a `BEGIN IMMEDIATE` transaction so concurrent writers serialize.
    pub async fn append_message(
        &self,
        agent_id: AgentId,
        role: Role,
        text: &str,
    ) -> Result<ChatMessage, StoreError> {
        let msg_id = MessageId::new();
        let created_at = Utc::now();
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let seq: i64 =
            sqlx::query_scalar("SELECT COALESCE(MAX(seq), 0) + 1 FROM messages WHERE agent_id = ?")
                .bind(agent_id.to_string())
                .fetch_one(&mut *tx)
                .await?;
        sqlx::query(
            "INSERT INTO messages (id, agent_id, seq, role, text, created_at) \
             VALUES (?, ?, ?, ?, ?, ?)",
        )
        .bind(msg_id.to_string())
        .bind(agent_id.to_string())
        .bind(seq)
        .bind(enum_to_str(&role)?)
        .bind(text)
        .bind(ts(created_at))
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(ChatMessage {
            id: msg_id,
            agent_id,
            seq: u64::try_from(seq).map_err(corrupt)?,
            role,
            text: text.to_owned(),
            created_at,
        })
    }

    pub async fn set_agent_system_prompt_append(
        &self,
        id: AgentId,
        text: &str,
    ) -> Result<(), StoreError> {
        sqlx::query("UPDATE agents SET system_prompt_append = ? WHERE id = ?")
            .bind(text)
            .bind(id.to_string())
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    pub async fn agent_system_prompt_append(
        &self,
        id: AgentId,
    ) -> Result<Option<String>, StoreError> {
        let v: Option<Option<String>> =
            sqlx::query_scalar("SELECT system_prompt_append FROM agents WHERE id = ?")
                .bind(id.to_string())
                .fetch_optional(&self.pool)
                .await?;
        Ok(v.flatten())
    }

    /// Inserts the intent and its first version in one transaction. A
    /// duplicate `(repo_id, slug)` is a `StoreError::Conflict`.
    pub async fn insert_intent(
        &self,
        intent: &Intent,
        first_version: &IntentVersion,
    ) -> Result<(), StoreError> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        sqlx::query(
            "INSERT INTO intents (id, repo_id, slug, state, phase_json, seed_json, \
             content_json, agent_id, created_at, updated_at, queued_at, sent_at, \
             resolved_at, last_start_error, base_branch, origin_json, program) \
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(intent.id.to_string())
        .bind(intent.repo_id.to_string())
        .bind(&intent.slug)
        .bind(enum_to_str(&intent.state)?)
        .bind(serde_json::to_string(&intent.phase).map_err(corrupt)?)
        .bind(serde_json::to_string(&intent.seed).map_err(corrupt)?)
        .bind(serde_json::to_string(&intent.content).map_err(corrupt)?)
        .bind(intent.agent_id.map(|a| a.to_string()))
        .bind(ts(intent.created_at))
        .bind(ts(intent.updated_at))
        .bind(intent.queued_at.map(ts))
        .bind(intent.sent_at.map(ts))
        .bind(intent.resolved_at.map(ts))
        .bind(intent.last_start_error.as_deref())
        .bind(intent.base_branch.as_deref())
        .bind(origin_json(intent)?)
        .bind(program_column(intent)?)
        .execute(&mut *tx)
        .await
        .map_err(map_intent_conflict)?;
        insert_version(&mut tx, first_version, i64::from(first_version.version)).await?;
        tx.commit().await?;
        Ok(())
    }

    pub async fn get_intent(&self, id: IntentId) -> Result<Option<Intent>, StoreError> {
        let row = sqlx::query("SELECT * FROM intents WHERE id = ?")
            .bind(id.to_string())
            .fetch_optional(&self.pool)
            .await?;
        row.as_ref()
            .map(|r| intent_from_row(r, &self.unreadable_origins))
            .transpose()
    }

    /// Newest `updated_at` first.
    pub async fn list_intents(&self, filter: IntentFilter) -> Result<Vec<Intent>, StoreError> {
        let state = filter.state.as_ref().map(enum_to_str).transpose()?;
        let rows = sqlx::query(
            "SELECT * FROM intents WHERE (?1 IS NULL OR state = ?1) \
             AND (?2 IS NULL OR repo_id = ?2) ORDER BY updated_at DESC, id",
        )
        .bind(state)
        .bind(filter.repo_id.map(|r| r.to_string()))
        .fetch_all(&self.pool)
        .await?;
        rows.iter()
            .map(|r| intent_from_row(r, &self.unreadable_origins))
            .collect()
    }

    /// Full row update, except that a stored origin is kept when the intent
    /// has none; touches no timestamp itself.
    pub async fn save_intent(&self, intent: &Intent) -> Result<(), StoreError> {
        let mut conn = self.pool.acquire().await?;
        update_intent(&mut conn, intent).await
    }

    /// Stores `v` under the next version number (max + 1, computed inside a
    /// `BEGIN IMMEDIATE` transaction so concurrent callers serialize) and
    /// returns that number. `v.version` is ignored.
    pub async fn append_version(&self, v: &IntentVersion) -> Result<u32, StoreError> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let next = next_version(&mut tx, v.intent_id).await?;
        insert_version(&mut tx, v, next).await?;
        tx.commit().await?;
        u32::try_from(next).map_err(corrupt)
    }

    /// [`Self::save_intent`] and [`Self::append_version`] in one
    /// transaction: both are stored or neither is. Returns the version number.
    pub async fn save_intent_with_version(
        &self,
        intent: &Intent,
        v: &IntentVersion,
    ) -> Result<u32, StoreError> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        update_intent(&mut tx, intent).await?;
        let next = next_version(&mut tx, v.intent_id).await?;
        insert_version(&mut tx, v, next).await?;
        tx.commit().await?;
        u32::try_from(next).map_err(corrupt)
    }

    pub async fn list_versions(&self, id: IntentId) -> Result<Vec<IntentVersion>, StoreError> {
        let rows =
            sqlx::query("SELECT * FROM intent_versions WHERE intent_id = ? ORDER BY version")
                .bind(id.to_string())
                .fetch_all(&self.pool)
                .await?;
        rows.iter().map(version_from_row).collect()
    }

    /// Stores a new submission. A second insert of an id is a
    /// `StoreError::Conflict`.
    pub async fn insert_submission(&self, s: &Submission) -> Result<(), StoreError> {
        sqlx::query(
            "INSERT INTO feedback_submissions (id, repo_id, request_json, title, branch, \
             commit_sha, folder, pushed, intent_id, issue_url, created_at, updated_at) \
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(s.id.to_string())
        .bind(s.repo_id.to_string())
        .bind(serde_json::to_string(&s.request).map_err(corrupt)?)
        .bind(&s.title)
        .bind(&s.branch)
        .bind(&s.commit)
        .bind(&s.folder)
        .bind(s.pushed)
        .bind(s.intent_id.map(|i| i.to_string()))
        .bind(s.issue_url.as_deref())
        .bind(ts(s.created_at))
        .bind(ts(s.updated_at))
        .execute(&self.pool)
        .await
        .map_err(|e| match e {
            sqlx::Error::Database(d) if d.is_unique_violation() => {
                StoreError::Conflict("this submission already exists".into())
            }
            e => e.into(),
        })?;
        Ok(())
    }

    pub async fn get_submission(&self, id: SubmissionId) -> Result<Option<Submission>, StoreError> {
        let row = sqlx::query("SELECT * FROM feedback_submissions WHERE id = ?")
            .bind(id.to_string())
            .fetch_optional(&self.pool)
            .await?;
        row.as_ref().map(submission_from_row).transpose()
    }

    /// Updates `pushed`, `intent_id`, `issue_url` and `updated_at`; the rest
    /// of a submission is fixed when it is inserted.
    pub async fn save_submission(&self, s: &Submission) -> Result<(), StoreError> {
        sqlx::query(
            "UPDATE feedback_submissions SET pushed = ?, intent_id = ?, issue_url = ?, \
             updated_at = ? WHERE id = ?",
        )
        .bind(s.pushed)
        .bind(s.intent_id.map(|i| i.to_string()))
        .bind(s.issue_url.as_deref())
        .bind(ts(s.updated_at))
        .bind(s.id.to_string())
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub async fn slug_exists(&self, repo_id: RepoId, slug: &str) -> Result<bool, StoreError> {
        let n: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM intents WHERE repo_id = ? AND slug = ?")
                .bind(repo_id.to_string())
                .bind(slug)
                .fetch_one(&self.pool)
                .await?;
        Ok(n > 0)
    }

    pub async fn intents_in_phase_polishing(&self) -> Result<Vec<Intent>, StoreError> {
        let rows = sqlx::query(
            "SELECT * FROM intents WHERE json_extract(phase_json, '$.kind') = 'polishing' \
             ORDER BY created_at, id",
        )
        .fetch_all(&self.pool)
        .await?;
        rows.iter()
            .map(|r| intent_from_row(r, &self.unreadable_origins))
            .collect()
    }

    /// Queued intents, oldest `queued_at` first.
    pub async fn queued_intents(&self) -> Result<Vec<Intent>, StoreError> {
        let rows = sqlx::query("SELECT * FROM intents WHERE state = ? ORDER BY queued_at, id")
            .bind(enum_to_str(&smithagents_core::intent::IntentState::Queued)?)
            .fetch_all(&self.pool)
            .await?;
        rows.iter()
            .map(|r| intent_from_row(r, &self.unreadable_origins))
            .collect()
    }

    pub async fn get_setting<T: serde::de::DeserializeOwned>(
        &self,
        key: &str,
    ) -> Result<Option<T>, StoreError> {
        let v: Option<String> = sqlx::query_scalar("SELECT value_json FROM settings WHERE key = ?")
            .bind(key)
            .fetch_optional(&self.pool)
            .await?;
        v.map(|s| serde_json::from_str(&s).map_err(corrupt))
            .transpose()
    }

    pub async fn set_setting<T: serde::Serialize>(
        &self,
        key: &str,
        value: &T,
    ) -> Result<(), StoreError> {
        sqlx::query(
            "INSERT INTO settings (key, value_json) VALUES (?, ?) \
             ON CONFLICT(key) DO UPDATE SET value_json = excluded.value_json",
        )
        .bind(key)
        .bind(serde_json::to_string(value).map_err(corrupt)?)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub async fn list_messages(
        &self,
        agent_id: AgentId,
        after_seq: u64,
        limit: u32,
    ) -> Result<Vec<ChatMessage>, StoreError> {
        // The number is the client's. No stored seq is above `i64::MAX`, so
        // nothing follows a larger one.
        let after = i64::try_from(after_seq).unwrap_or(i64::MAX);
        let rows = sqlx::query(
            "SELECT * FROM messages WHERE agent_id = ? AND seq > ? ORDER BY seq LIMIT ?",
        )
        .bind(agent_id.to_string())
        .bind(after)
        .bind(i64::from(limit))
        .fetch_all(&self.pool)
        .await?;
        rows.iter().map(message_from_row).collect()
    }
}

/// Plugin settings kept for one plugin.
#[derive(Debug, Clone, PartialEq)]
pub struct PluginConfig {
    pub enabled: bool,
    pub settings: serde_json::Value,
}

/// Where one resource's sync stands. The default is "never ran".
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SyncState {
    pub cursor: Option<String>,
    pub last_run_at: Option<DateTime<Utc>>,
    pub last_ok_at: Option<DateTime<Utc>>,
    pub last_error: Option<String>,
    pub next_due_at: Option<DateTime<Utc>>,
    pub failures: u32,
    /// The listing the cursor is part of while one spans pages and runs;
    /// the plugin manager stamps that listing's items with it.
    pub listing_id: Option<String>,
    /// With `listing_id`: that listing began with no cursor, so it saw every
    /// page. Without: the last listing ended, so the next one starts at the
    /// beginning. False when not known.
    pub listing_from_start: bool,
    /// The fingerprint of the field declarations the resource was last
    /// restarted for ([`Store::restart_listing`], which alone writes it);
    /// `None` when none was recorded.
    pub schema: Option<String>,
}

/// What a page, or the sweep after a complete listing, changed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Applied {
    /// Rows of the resource itself that changed.
    pub upserted: u32,
    /// Rows of the resource itself that were removed.
    pub deleted: u32,
    /// The other resources a cascade removed rows of, sorted and each once:
    /// each one's listing was restarted.
    pub restarted: Vec<String>,
}

const MAX_ITEMS_LIMIT: u32 = 200;

/// Items [`Store::rebuild_values`] rewrites per transaction.
const REBUILD_BATCH: u32 = 500;

/// The most values one statement may bind: `SQLITE_MAX_VARIABLE_NUMBER`
/// in SQLite 3.32 and later, which the bundled SQLite is.
const MAX_BOUND_VALUES: usize = 32_766;

/// The value rows one insert writes, at eight bound values each.
const VALUE_ROWS_PER_INSERT: usize = MAX_BOUND_VALUES / 8;

/// What a listing of one resource asks for. It always names a sort: which
/// sort a listing that names none gets is the caller's to say
/// (`SortDecl::default` of the plugin contract).
#[derive(Debug, Clone, Copy)]
pub struct ItemsQuery<'a> {
    /// Clamped to 1 to 200.
    pub limit: u32,
    /// The `next` token of an earlier page of the same query.
    pub after: Option<&'a str>,
    /// Text the title holds, ignoring case. Empty is no search.
    pub q: Option<&'a str>,
    /// `title`, `updated_at` or a sortable field, and which way.
    pub sort: (&'a str, SortDir),
    /// Parsed against the resource that is listed.
    pub filter: Option<&'a Filter>,
    /// A record id: only the records whose parent field names it.
    pub parent: Option<&'a str>,
}

/// The two members of every item that sort without a declaration;
/// `updated_at` also filters.
const TITLE: &str = "title";
const UPDATED_AT: &str = "updated_at";

// The reasons of `StoreError::BadQuery`. None quotes the request.
const NOT_SORTABLE: &str = "the sort is not title, updated_at or a sortable field";
const NOT_FILTERABLE: &str = "a condition names a field that is not filterable";
const UNFIT_CONDITION: &str = "a condition does not fit its field's type";
const NO_PARENT: &str = "the resource has no parent field";

/// What a listing is ordered by.
#[derive(Debug, Clone, Copy)]
enum SortBy<'d> {
    Title,
    Updated,
    /// A declared number, bool or datetime: its value row's `num`.
    Num(&'d str),
    /// A declared text, enum, link or ref: its value row's `text_fold`.
    Text(&'d str),
}

impl<'d> SortBy<'d> {
    /// `key` as `decl` sorts it. The field key it keeps is the manifest's.
    fn of(decl: &'d ResourceDecl, key: &str) -> Result<SortBy<'d>, StoreError> {
        match key {
            TITLE => return Ok(SortBy::Title),
            UPDATED_AT => return Ok(SortBy::Updated),
            _ => {}
        }
        let field = decl
            .field(key)
            .filter(|f| f.sortable)
            .ok_or(StoreError::BadQuery(NOT_SORTABLE))?;
        match field.ty {
            FieldType::Number | FieldType::Bool | FieldType::Datetime => {
                Ok(SortBy::Num(&field.key))
            }
            FieldType::Text | FieldType::Enum | FieldType::Link | FieldType::Ref => {
                Ok(SortBy::Text(&field.key))
            }
            // `tags` (a manifest that sorts one is refused), or a type this
            // build does not know.
            _ => Err(StoreError::BadQuery(NOT_SORTABLE)),
        }
    }

    /// The sort as a page token names it.
    fn key(self) -> &'d str {
        match self {
            SortBy::Title => TITLE,
            SortBy::Updated => UPDATED_AT,
            SortBy::Num(key) | SortBy::Text(key) => key,
        }
    }

    /// The declared field whose value row the listing joins as `s`.
    fn field(self) -> Option<&'d str> {
        match self {
            SortBy::Num(key) | SortBy::Text(key) => Some(key),
            SortBy::Title | SortBy::Updated => None,
        }
    }

    /// The sort value in the listing's statement, where `i` is the item.
    fn column(self) -> &'static str {
        match self {
            SortBy::Title => "i.title",
            SortBy::Updated => "i.source_updated_at",
            SortBy::Num(_) => "s.num",
            SortBy::Text(_) => "s.text_fold",
        }
    }

    /// [`SortBy::column`] as it compares: a title ignores case, as its
    /// index does.
    fn compared(self) -> &'static str {
        match self {
            SortBy::Title => "i.title COLLATE NOCASE",
            SortBy::Updated | SortBy::Num(_) | SortBy::Text(_) => self.column(),
        }
    }

    /// The same for the page's own rows, `p`, which hold the sort value as
    /// `sort_value`.
    fn page_compared(self) -> &'static str {
        match self {
            SortBy::Title => "p.sort_value COLLATE NOCASE",
            SortBy::Updated | SortBy::Num(_) | SortBy::Text(_) => "p.sort_value",
        }
    }
}

/// What a page token belongs to: two queries with the same key list the
/// same items in the same order.
#[derive(Debug, Serialize)]
struct PageKey<'a> {
    plugin: &'a str,
    resource: &'a str,
    sort: &'a str,
    dir: SortDir,
    /// [`Filter::canonical`]; `None` for no filter or an empty one.
    filter: Option<String>,
    parent: Option<&'a str>,
    /// `None` for no search or an empty one.
    q: Option<&'a str>,
}

impl PageKey<'_> {
    /// The hex of the SHA-256 of the key as JSON, which a page token holds
    /// in place of the key: a filter can be kilobytes long. The JSON is of
    /// a struct, whose members are written in the order they are declared,
    /// so the text, and the digest, are the same in every build.
    fn digest(&self) -> Result<String, StoreError> {
        let json = serde_json::to_vec(self).map_err(corrupt)?;
        Ok(hex(&Sha256::digest(&json)))
    }
}

/// A sort value as a page token keeps it: as the listing compares it.
#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum SortValue {
    Text(String),
    /// An `f64`'s bits: JSON does not give every `f64` back exactly.
    Num(u64),
}

/// The opaque `next` token is hex of this as JSON. One made before sorts
/// and filters (`[updated_at, id]`) does not hold the digest of any key.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct PageToken {
    /// [`PageKey::digest`] of the query the token was made for.
    key: String,
    /// The last row's sort value; `None` when it has none.
    last: Option<SortValue>,
    /// The last row's id.
    id: String,
}

/// The `next` token of the query whose key has the digest `key`, after the
/// row `id` with the sort value `last`.
fn encode_token(key: String, last: Option<SortValue>, id: String) -> Result<String, StoreError> {
    let json = serde_json::to_vec(&PageToken { key, last, id }).map_err(corrupt)?;
    Ok(hex(&json))
}

/// Parses a token from a client for the query whose key has the digest
/// `key`, sorted by `by`: the last row's sort value and id. Anything that
/// is not what `encode_token` makes for this query, including a value of a
/// kind `by` does not compare or a timestamp that does not parse, is
/// `BadCursor`.
fn decode_token(
    token: &str,
    key: &str,
    by: SortBy<'_>,
) -> Result<(Option<SortValue>, String), StoreError> {
    let bytes = unhex(token).ok_or(StoreError::BadCursor)?;
    let token: PageToken = serde_json::from_slice(&bytes).map_err(|_| StoreError::BadCursor)?;
    if token.key != key {
        return Err(StoreError::BadCursor);
    }
    let last = match (by, token.last) {
        (SortBy::Title | SortBy::Text(_), Some(SortValue::Text(text))) => {
            Some(SortValue::Text(text))
        }
        // Re-normalised, so that the stored column's format is what gets
        // compared.
        (SortBy::Updated, Some(SortValue::Text(text))) => {
            let t = parse_ts(&text).map_err(|_| StoreError::BadCursor)?;
            Some(SortValue::Text(ts(t)))
        }
        (SortBy::Num(_), Some(SortValue::Num(bits))) if f64::from_bits(bits).is_finite() => {
            Some(SortValue::Num(bits))
        }
        // Every item has a title, so only the others can be without one.
        (SortBy::Updated | SortBy::Num(_) | SortBy::Text(_), None) => None,
        _ => return Err(StoreError::BadCursor),
    };
    Ok((last, token.id))
}

fn push_sort_value(sql: &mut QueryBuilder<Sqlite>, value: &SortValue) {
    match value {
        SortValue::Text(text) => sql.push_bind(text.clone()),
        SortValue::Num(bits) => sql.push_bind(f64::from_bits(*bits)),
    };
}

/// Which side of its instant a time bound keeps.
#[derive(Debug, Clone, Copy)]
enum Side {
    AtOrAfter,
    Before,
}

/// How a column holds a time: `source_updated_at` as [`ts`] text, a value
/// row's `num` as [`unix_secs`], which is how the value rows are written.
#[derive(Debug, Clone, Copy)]
enum Scale {
    Text,
    Secs,
}

/// The bounds of a `Time` condition: `after` keeps what is at or after its
/// instant and `before` what is strictly before it; `older_than = S` is
/// before `now - S` and `newer_than = S` at or after it. An instant before
/// the first one chrono holds is `None`, before everything.
fn time_bounds(
    after: Option<DateTime<Utc>>,
    before: Option<DateTime<Utc>>,
    older_than: Option<Span>,
    newer_than: Option<Span>,
    now: DateTime<Utc>,
) -> Vec<(Side, Option<DateTime<Utc>>)> {
    // A span is at most 9999 weeks, but `now` can be any instant.
    let back = |span: Span| {
        let secs = i64::try_from(span.secs).ok()?;
        now.checked_sub_signed(TimeDelta::try_seconds(secs)?)
    };
    [
        after.map(|t| (Side::AtOrAfter, Some(t))),
        before.map(|t| (Side::Before, Some(t))),
        older_than.map(|s| (Side::Before, back(s))),
        newer_than.map(|s| (Side::AtOrAfter, back(s))),
    ]
    .into_iter()
    .flatten()
    .collect()
}

/// Appends ` AND ` and each bound on `column`. A column without a value is
/// on neither side of any bound.
fn push_time_bounds(
    sql: &mut QueryBuilder<Sqlite>,
    column: &'static str,
    scale: Scale,
    bounds: Vec<(Side, Option<DateTime<Utc>>)>,
) {
    for (side, at) in bounds {
        sql.push(" AND ");
        let Some(at) = at else {
            // Every value is at or after an instant before everything; none
            // is before it.
            match side {
                Side::AtOrAfter => sql.push(column).push(" IS NOT NULL"),
                Side::Before => sql.push("FALSE"),
            };
            continue;
        };
        sql.push(column).push(match side {
            Side::AtOrAfter => " >= ",
            Side::Before => " < ",
        });
        match scale {
            Scale::Text => sql.push_bind(ts(at)),
            Scale::Secs => sql.push_bind(unix_secs(&at)),
        };
    }
}

/// The start of a condition on one value row of the item `i`: the field
/// key is bound after it, then the row's own conditions, then `)`.
const VALUE_EXISTS: &str = " AND EXISTS (SELECT 1 FROM resource_item_values f \
     WHERE f.plugin_id = i.plugin_id AND f.resource = i.resource AND f.item_id = i.item_id \
     AND f.field = ";

/// Appends ` AND ` and what `condition` asks of the field `key` of `decl`.
/// The field key bound is the manifest's.
fn push_condition(
    sql: &mut QueryBuilder<Sqlite>,
    decl: &ResourceDecl,
    key: &str,
    condition: &Condition,
    now: DateTime<Utc>,
) -> Result<(), StoreError> {
    if key == UPDATED_AT {
        let Condition::Time {
            after,
            before,
            older_than,
            newer_than,
        } = condition
        else {
            return Err(StoreError::BadQuery(UNFIT_CONDITION));
        };
        let bounds = time_bounds(*after, *before, *older_than, *newer_than, now);
        push_time_bounds(sql, "i.source_updated_at", Scale::Text, bounds);
        return Ok(());
    }
    let field = decl
        .field(key)
        .filter(|f| f.filterable)
        .ok_or(StoreError::BadQuery(NOT_FILTERABLE))?;
    sql.push(VALUE_EXISTS).push_bind(field.key.as_str());
    match (field.ty, condition) {
        // One value row per tag: any of them may match.
        (FieldType::Enum | FieldType::Tags, Condition::AnyOf(values)) => {
            sql.push(" AND f.text IN (");
            let mut list = sql.separated(", ");
            for value in values {
                list.push_bind(value.as_str());
            }
            list.push_unseparated(")");
        }
        (FieldType::Bool, Condition::Is(b)) => {
            sql.push(" AND f.num = ").push_bind(f64::from(u8::from(*b)));
        }
        (FieldType::Text | FieldType::Link, Condition::Contains(needle)) => {
            sql.push(" AND f.text_fold LIKE ")
                .push_bind(like_pattern(&needle.to_lowercase()))
                .push(" ESCAPE '\\'");
        }
        (FieldType::Number, Condition::Range { min, max }) => {
            if let Some(min) = min {
                sql.push(" AND f.num >= ").push_bind(*min);
            }
            if let Some(max) = max {
                sql.push(" AND f.num <= ").push_bind(*max);
            }
        }
        (
            FieldType::Datetime,
            Condition::Time {
                after,
                before,
                older_than,
                newer_than,
            },
        ) => {
            let bounds = time_bounds(*after, *before, *older_than, *newer_than, now);
            push_time_bounds(sql, "f.num", Scale::Secs, bounds);
        }
        (FieldType::Ref, Condition::Ref(id)) => {
            sql.push(" AND f.text = ").push_bind(id.as_str());
        }
        // A filter parsed against another declaration, or a condition this
        // build does not know: refused, never read as matching everything.
        _ => return Err(StoreError::BadQuery(UNFIT_CONDITION)),
    }
    sql.push(")");
    Ok(())
}

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    bytes.iter().fold(String::new(), |mut s, b| {
        let _ = write!(s, "{b:02x}");
        s
    })
}

fn unhex(s: &str) -> Option<Vec<u8>> {
    if s.is_empty() || !s.len().is_multiple_of(2) || !s.is_ascii() {
        return None;
    }
    s.as_bytes()
        .chunks(2)
        .map(|p| u8::from_str_radix(std::str::from_utf8(p).ok()?, 16).ok())
        .collect()
}

/// An item as [`Store::apply_page`] stored it.
fn stored_item(r: &SqliteRow) -> Result<Item, StoreError> {
    Ok(Item {
        id: r.try_get("item_id")?,
        title: r.try_get("title")?,
        url: r.try_get("url")?,
        updated_at: opt_ts(r, "source_updated_at")?,
        version: r.try_get("version")?,
        fields: serde_json::from_str(r.try_get("fields_json")?).map_err(corrupt)?,
    })
}

/// A stored item as a listing gives it, with when it was synced.
fn resource_item_from_row(r: &SqliteRow) -> Result<ResourceItem, StoreError> {
    Ok(ResourceItem {
        id: r.try_get("item_id")?,
        title: r.try_get("title")?,
        url: r.try_get("url")?,
        updated_at: opt_ts(r, "source_updated_at")?,
        version: r.try_get("version")?,
        fields: serde_json::from_str(r.try_get("fields_json")?).map_err(corrupt)?,
        synced_at: parse_ts(r.try_get("synced_at")?)?,
    })
}

/// Replaces the value rows of one item with `values`.
async fn replace_values(
    conn: &mut SqliteConnection,
    id: &str,
    resource: &str,
    item_id: &str,
    values: &[IndexValue],
) -> Result<(), StoreError> {
    delete_values(conn, id, resource, item_id).await?;
    for v in values {
        sqlx::query(
            "INSERT INTO resource_item_values (plugin_id, resource, item_id, field, ord, num, \
             text, text_fold) VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(id)
        .bind(resource)
        .bind(item_id)
        .bind(&v.field)
        .bind(i64::from(v.ord))
        .bind(v.num)
        .bind(v.text.as_deref())
        .bind(v.text.as_deref().map(str::to_lowercase))
        .execute(&mut *conn)
        .await?;
    }
    Ok(())
}

/// Replaces the value rows of several items of `resource`, each given with
/// its rows: one delete for all of their ids, bound as one JSON array read
/// with `json_each`, then inserts of up to [`VALUE_ROWS_PER_INSERT`] rows
/// each: one statement, and one more for each such number of rows, never
/// one per item or per value.
async fn replace_many_values(
    conn: &mut SqliteConnection,
    id: &str,
    resource: &str,
    items: &[(String, Vec<IndexValue>)],
) -> Result<(), StoreError> {
    let ids: Vec<&str> = items.iter().map(|(item_id, _)| item_id.as_str()).collect();
    sqlx::query(
        "DELETE FROM resource_item_values WHERE plugin_id = ? AND resource = ? \
         AND item_id IN (SELECT value FROM json_each(?))",
    )
    .bind(id)
    .bind(resource)
    .bind(serde_json::to_string(&ids).map_err(corrupt)?)
    .execute(&mut *conn)
    .await?;
    let rows: Vec<(&str, &IndexValue)> = items
        .iter()
        .flat_map(|(item_id, values)| values.iter().map(move |v| (item_id.as_str(), v)))
        .collect();
    for chunk in rows.chunks(VALUE_ROWS_PER_INSERT) {
        let mut sql = QueryBuilder::<Sqlite>::new(
            "INSERT INTO resource_item_values (plugin_id, resource, item_id, field, ord, num, \
             text, text_fold) ",
        );
        sql.push_values(chunk, |mut row, &(item_id, v)| {
            row.push_bind(id)
                .push_bind(resource)
                .push_bind(item_id)
                .push_bind(v.field.as_str())
                .push_bind(i64::from(v.ord))
                .push_bind(v.num)
                .push_bind(v.text.as_deref())
                .push_bind(v.text.as_deref().map(str::to_lowercase));
        });
        // The text changes with the number of rows: not worth keeping
        // prepared.
        sql.build().persistent(false).execute(&mut *conn).await?;
    }
    Ok(())
}

async fn delete_values(
    conn: &mut SqliteConnection,
    id: &str,
    resource: &str,
    item_id: &str,
) -> Result<(), StoreError> {
    sqlx::query(
        "DELETE FROM resource_item_values WHERE plugin_id = ? AND resource = ? AND item_id = ?",
    )
    .bind(id)
    .bind(resource)
    .bind(item_id)
    .execute(&mut *conn)
    .await?;
    Ok(())
}

/// The resources of `manifest` whose parent field points at `kind`, each
/// with that field's key.
fn children_of<'m>(manifest: &'m Manifest, kind: &str) -> Vec<(&'m str, &'m str)> {
    manifest
        .resources
        .iter()
        .filter_map(|r| {
            let parent = r.parent_field()?;
            (parent.to.as_deref() == Some(kind)).then_some((r.kind.as_str(), parent.key.as_str()))
        })
        .collect()
}

/// What [`delete_with_children`] removed.
struct Removed {
    /// Items of the resource itself.
    own: u32,
    /// The other resources it removed at least one item of, sorted and each
    /// once.
    others: Vec<String>,
}

/// Deletes the items `item_ids` of `resource` with their value rows, then
/// the items of `manifest`'s resources whose parent is one of them, and
/// theirs in turn. It works a resource at a time, each statement taking all
/// of that resource's ids at once, so how many statements it runs depends
/// on the manifest's parent chains, never on how many items go. A child is
/// found by the value row of its parent field: one whose parent value does
/// not fit the `ref` type has no such row, so it is not found, and stays
/// until a complete listing of its own resource removes it. Returns how
/// many items of `resource` itself were removed, and which other resources
/// lost items.
async fn delete_with_children(
    conn: &mut SqliteConnection,
    id: &str,
    resource: &str,
    item_ids: Vec<String>,
    manifest: &Manifest,
) -> Result<Removed, StoreError> {
    let mut removed = 0u64;
    let mut others = BTreeSet::new();
    // `Manifest::parse` refuses a parent cycle, so the walk goes down each
    // chain of resources once, whatever the stored values hold, and never
    // comes back to `resource`.
    let mut pending = vec![(resource, item_ids)];
    while let Some((kind, item_ids)) = pending.pop() {
        if item_ids.is_empty() {
            continue;
        }
        // One bound JSON array, read with `json_each`: a level can hold
        // more ids than SQLite takes parameters.
        let ids = serde_json::to_string(&item_ids).map_err(corrupt)?;
        let n = sqlx::query(
            "DELETE FROM resource_items WHERE plugin_id = ? AND resource = ? \
             AND item_id IN (SELECT value FROM json_each(?))",
        )
        .bind(id)
        .bind(kind)
        .bind(&ids)
        .execute(&mut *conn)
        .await?
        .rows_affected();
        if kind == resource {
            removed += n;
        } else if n > 0 {
            others.insert(kind.to_string());
        }
        sqlx::query(
            "DELETE FROM resource_item_values WHERE plugin_id = ? AND resource = ? \
             AND item_id IN (SELECT value FROM json_each(?))",
        )
        .bind(id)
        .bind(kind)
        .bind(&ids)
        .execute(&mut *conn)
        .await?;
        for (child, field) in children_of(manifest, kind) {
            let children: Vec<String> = sqlx::query_scalar(
                "SELECT item_id FROM resource_item_values \
                 WHERE plugin_id = ? AND resource = ? AND field = ? \
                 AND text IN (SELECT value FROM json_each(?))",
            )
            .bind(id)
            .bind(child)
            .bind(field)
            .bind(&ids)
            .fetch_all(&mut *conn)
            .await?;
            pending.push((child, children));
        }
    }
    Ok(Removed {
        own: u32::try_from(removed).map_err(corrupt)?,
        others: others.into_iter().collect(),
    })
}

/// Starts the listing of each of `kinds` again from the beginning, due at
/// `at`: its cursor and its listing are dropped, as [`Store::restart_listing`]
/// drops them, and the rest of its row stays. A resource with no row has no
/// cursor to drop, so nothing is written for it.
async fn restart_listings(
    conn: &mut SqliteConnection,
    id: &str,
    kinds: &[String],
    at: DateTime<Utc>,
) -> Result<(), StoreError> {
    for kind in kinds {
        sqlx::query(
            "UPDATE resource_sync SET cursor = NULL, listing_id = NULL, listing_from_start = 1, \
             next_due_at = ? WHERE plugin_id = ? AND resource = ?",
        )
        .bind(ts(at))
        .bind(id)
        .bind(kind)
        .execute(&mut *conn)
        .await?;
    }
    Ok(())
}

fn like_pattern(q: &str) -> String {
    let mut out = String::with_capacity(q.len() + 2);
    out.push('%');
    for c in q.chars() {
        if matches!(c, '%' | '_' | '\\') {
            out.push('\\');
        }
        out.push(c);
    }
    out.push('%');
    out
}

impl Store {
    pub async fn plugin_config(&self, id: &str) -> Result<Option<PluginConfig>, StoreError> {
        let row =
            sqlx::query("SELECT enabled, settings_json FROM plugin_config WHERE plugin_id = ?")
                .bind(id)
                .fetch_optional(&self.pool)
                .await?;
        row.map(|r| {
            Ok(PluginConfig {
                enabled: r.try_get::<i64, _>("enabled")? != 0,
                settings: serde_json::from_str(r.try_get("settings_json")?).map_err(corrupt)?,
            })
        })
        .transpose()
    }

    pub async fn set_plugin_config(&self, id: &str, cfg: &PluginConfig) -> Result<(), StoreError> {
        sqlx::query(
            "INSERT INTO plugin_config (plugin_id, enabled, settings_json) VALUES (?, ?, ?) \
             ON CONFLICT (plugin_id) DO UPDATE SET enabled = excluded.enabled, \
             settings_json = excluded.settings_json",
        )
        .bind(id)
        .bind(i64::from(cfg.enabled))
        .bind(serde_json::to_string(&cfg.settings).map_err(corrupt)?)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// Replaces the plugin's configuration with `cfg` and drops all of its
    /// sync state (cursors, listings, due times) in one transaction. Its
    /// items stay.
    pub async fn reset_plugin_state(&self, id: &str, cfg: &PluginConfig) -> Result<(), StoreError> {
        let settings = serde_json::to_string(&cfg.settings).map_err(corrupt)?;
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        sqlx::query(
            "INSERT INTO plugin_config (plugin_id, enabled, settings_json) VALUES (?, ?, ?) \
             ON CONFLICT (plugin_id) DO UPDATE SET enabled = excluded.enabled, \
             settings_json = excluded.settings_json",
        )
        .bind(id)
        .bind(i64::from(cfg.enabled))
        .bind(settings)
        .execute(&mut *tx)
        .await?;
        sqlx::query("DELETE FROM resource_sync WHERE plugin_id = ?")
            .bind(id)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(())
    }

    /// The saved state, or the default when the resource never ran.
    pub async fn sync_state(&self, id: &str, resource: &str) -> Result<SyncState, StoreError> {
        let row = sqlx::query("SELECT * FROM resource_sync WHERE plugin_id = ? AND resource = ?")
            .bind(id)
            .bind(resource)
            .fetch_optional(&self.pool)
            .await?;
        row.map(|r| {
            Ok(SyncState {
                cursor: r.try_get("cursor")?,
                last_run_at: opt_ts(&r, "last_run_at")?,
                last_ok_at: opt_ts(&r, "last_ok_at")?,
                last_error: r.try_get("last_error")?,
                next_due_at: opt_ts(&r, "next_due_at")?,
                failures: u32::try_from(r.try_get::<i64, _>("failures")?).map_err(corrupt)?,
                listing_id: r.try_get("listing_id")?,
                listing_from_start: r.try_get::<i64, _>("listing_from_start")? != 0,
                schema: r.try_get("schema")?,
            })
        })
        .transpose()
        .map(Option::unwrap_or_default)
    }

    /// Writes `s`, except `schema`: the stored one stays as it is.
    pub async fn save_sync_state(
        &self,
        id: &str,
        resource: &str,
        s: &SyncState,
    ) -> Result<(), StoreError> {
        sqlx::query(
            "INSERT INTO resource_sync (plugin_id, resource, cursor, last_run_at, last_ok_at, \
             last_error, next_due_at, failures, listing_id, listing_from_start) \
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?) \
             ON CONFLICT (plugin_id, resource) DO UPDATE SET cursor = excluded.cursor, \
             last_run_at = excluded.last_run_at, last_ok_at = excluded.last_ok_at, \
             last_error = excluded.last_error, next_due_at = excluded.next_due_at, \
             failures = excluded.failures, listing_id = excluded.listing_id, \
             listing_from_start = excluded.listing_from_start",
        )
        .bind(id)
        .bind(resource)
        .bind(s.cursor.as_deref())
        .bind(s.last_run_at.map(ts))
        .bind(s.last_ok_at.map(ts))
        .bind(s.last_error.as_deref())
        .bind(s.next_due_at.map(ts))
        .bind(i64::from(s.failures))
        .bind(s.listing_id.as_deref())
        .bind(i64::from(s.listing_from_start))
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// One transaction: upserts, deletes, the new cursor and the listing
    /// state that goes with it (`listing_id`, `listing_from_start`, stored as
    /// given). The counts it returns are of rows that changed. An unchanged
    /// row still takes the new `run_id` (so `delete_unseen` keeps it) but
    /// keeps its `synced_at` and its value rows. A changed one gets the value
    /// rows `manifest` indexes for it in place of its old ones, and `at` as
    /// its `synced_at`. A deleted one takes its value rows with it, and its
    /// children in `manifest`'s other resources, and theirs; the counts are
    /// of this resource's rows only. Each other resource that loses a row
    /// that way has its listing restarted in the same transaction: its cursor
    /// and its listing are dropped and it is due at `at`, so that a plugin
    /// which lists only what changed since a mark in its cursor lists a
    /// returning parent's children in full. The page is assumed validated by
    /// the runtime.
    #[allow(clippy::too_many_arguments)]
    pub async fn apply_page(
        &self,
        id: &str,
        resource: &str,
        run_id: &str,
        page: &SyncPage,
        at: DateTime<Utc>,
        listing_id: Option<&str>,
        listing_from_start: bool,
        manifest: &Manifest,
    ) -> Result<Applied, StoreError> {
        let decl = manifest.resource(resource);
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let mut upserted = 0u32;
        for item in &page.upserts {
            let updated = item.updated_at.map(ts);
            let fields = serde_json::to_string(&item.fields).map_err(corrupt)?;
            let existing = sqlx::query(
                "SELECT title, url, source_updated_at, version, fields_json FROM resource_items \
                 WHERE plugin_id = ? AND resource = ? AND item_id = ?",
            )
            .bind(id)
            .bind(resource)
            .bind(&item.id)
            .fetch_optional(&mut *tx)
            .await?;
            // Compares the text: serde_json is built with `preserve_order`
            // here, so an item whose `fields` members arrive in another
            // order counts as changed and is rewritten.
            let unchanged = match &existing {
                Some(r) => {
                    r.try_get::<String, _>("title")? == item.title
                        && r.try_get::<Option<String>, _>("url")? == item.url
                        && r.try_get::<Option<String>, _>("source_updated_at")? == updated
                        && r.try_get::<Option<String>, _>("version")? == item.version
                        && r.try_get::<String, _>("fields_json")? == fields
                }
                None => false,
            };
            if unchanged {
                sqlx::query(
                    "UPDATE resource_items SET run_id = ? \
                     WHERE plugin_id = ? AND resource = ? AND item_id = ?",
                )
                .bind(run_id)
                .bind(id)
                .bind(resource)
                .bind(&item.id)
                .execute(&mut *tx)
                .await?;
            } else {
                sqlx::query(
                    "INSERT INTO resource_items (plugin_id, resource, item_id, title, url, \
                     source_updated_at, version, fields_json, synced_at, run_id) \
                     VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?) \
                     ON CONFLICT (plugin_id, resource, item_id) DO UPDATE SET \
                     title = excluded.title, url = excluded.url, \
                     source_updated_at = excluded.source_updated_at, version = excluded.version, \
                     fields_json = excluded.fields_json, synced_at = excluded.synced_at, \
                     run_id = excluded.run_id",
                )
                .bind(id)
                .bind(resource)
                .bind(&item.id)
                .bind(&item.title)
                .bind(item.url.as_deref())
                .bind(updated)
                .bind(item.version.as_deref())
                .bind(fields)
                .bind(ts(at))
                .bind(run_id)
                .execute(&mut *tx)
                .await?;
                let values = decl.map(|d| d.index_values(item)).unwrap_or_default();
                replace_values(&mut tx, id, resource, &item.id, &values).await?;
                upserted += 1;
            }
        }
        let removed =
            delete_with_children(&mut tx, id, resource, page.deletes.clone(), manifest).await?;
        restart_listings(&mut tx, id, &removed.others, at).await?;
        sqlx::query(
            "INSERT INTO resource_sync (plugin_id, resource, cursor, listing_id, \
             listing_from_start) VALUES (?, ?, ?, ?, ?) \
             ON CONFLICT (plugin_id, resource) DO UPDATE SET cursor = excluded.cursor, \
             listing_id = excluded.listing_id, listing_from_start = excluded.listing_from_start",
        )
        .bind(id)
        .bind(resource)
        .bind(page.next_cursor.as_deref())
        .bind(listing_id)
        .bind(i64::from(listing_from_start))
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(Applied {
            upserted,
            deleted: removed.own,
            restarted: removed.others,
        })
    }

    /// One transaction: removes the resource's rows that the listing
    /// `listing_id` did not touch, each as a delete of [`Store::apply_page`]
    /// removes it, with its value rows and its children, and restarts the
    /// listing of each other resource that lost a row, due at `at`, as
    /// `apply_page` does. Nothing is upserted.
    pub async fn delete_unseen(
        &self,
        id: &str,
        resource: &str,
        listing_id: &str,
        at: DateTime<Utc>,
        manifest: &Manifest,
    ) -> Result<Applied, StoreError> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let unseen: Vec<String> = sqlx::query_scalar(
            "SELECT item_id FROM resource_items WHERE plugin_id = ? AND resource = ? AND run_id <> ?",
        )
        .bind(id)
        .bind(resource)
        .bind(listing_id)
        .fetch_all(&mut *tx)
        .await?;
        let removed = delete_with_children(&mut tx, id, resource, unseen, manifest).await?;
        restart_listings(&mut tx, id, &removed.others, at).await?;
        tx.commit().await?;
        Ok(Applied {
            upserted: 0,
            deleted: removed.own,
            restarted: removed.others,
        })
    }

    /// Rewrites every value row of the resource from its stored items, in
    /// batches of 500, each batch one transaction of one delete and as few
    /// inserts as SQLite's limit on bound values allows. Returns the items
    /// read.
    pub async fn rebuild_values(&self, id: &str, decl: &ResourceDecl) -> Result<u64, StoreError> {
        let mut read = 0u64;
        // Item ids are never empty (the contract refuses one), so every id
        // sorts after the first batch's "".
        let mut after = String::new();
        loop {
            let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
            let rows = sqlx::query(
                "SELECT item_id, title, url, source_updated_at, version, fields_json \
                 FROM resource_items WHERE plugin_id = ? AND resource = ? AND item_id > ? \
                 ORDER BY item_id LIMIT ?",
            )
            .bind(id)
            .bind(&decl.kind)
            .bind(&after)
            .bind(i64::from(REBUILD_BATCH))
            .fetch_all(&mut *tx)
            .await?;
            let mut items = Vec::with_capacity(rows.len());
            for r in &rows {
                let item = stored_item(r)?;
                let values = decl.index_values(&item);
                items.push((item.id, values));
            }
            replace_many_values(&mut tx, id, &decl.kind, &items).await?;
            tx.commit().await?;
            read += rows.len() as u64;
            match rows.last() {
                Some(last) if rows.len() == REBUILD_BATCH as usize => {
                    after = last.try_get("item_id")?;
                }
                _ => return Ok(read),
            }
        }
    }

    /// Forgets the cursor and the listing, makes the resource due at `now`, and
    /// records `fingerprint` in `resource_sync.schema`. One statement.
    pub async fn restart_listing(
        &self,
        id: &str,
        resource: &str,
        fingerprint: &str,
        now: DateTime<Utc>,
    ) -> Result<(), StoreError> {
        // With no cursor and no listing, the next listing starts at the
        // beginning, as after one that ended.
        sqlx::query(
            "INSERT INTO resource_sync (plugin_id, resource, cursor, listing_id, \
             listing_from_start, next_due_at, schema) VALUES (?, ?, NULL, NULL, 1, ?, ?) \
             ON CONFLICT (plugin_id, resource) DO UPDATE SET cursor = NULL, listing_id = NULL, \
             listing_from_start = 1, next_due_at = excluded.next_due_at, schema = excluded.schema",
        )
        .bind(id)
        .bind(resource)
        .bind(ts(now))
        .bind(fingerprint)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// Removes the resource's items, their value rows and its sync state;
    /// returns the item count removed.
    pub async fn delete_resource(&self, id: &str, resource: &str) -> Result<u32, StoreError> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let n = sqlx::query("DELETE FROM resource_items WHERE plugin_id = ? AND resource = ?")
            .bind(id)
            .bind(resource)
            .execute(&mut *tx)
            .await?
            .rows_affected();
        sqlx::query("DELETE FROM resource_item_values WHERE plugin_id = ? AND resource = ?")
            .bind(id)
            .bind(resource)
            .execute(&mut *tx)
            .await?;
        sqlx::query("DELETE FROM resource_sync WHERE plugin_id = ? AND resource = ?")
            .bind(id)
            .bind(resource)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        u32::try_from(n).map_err(corrupt)
    }

    /// One page of the items of `decl`'s resource, ordered by the sort
    /// value, then by id; items without a value come last in both
    /// directions. A title compares ignoring case; a text, enum, link or
    /// ref field by its lower-cased copy; a number, bool or datetime field
    /// by its number; `updated_at` by `source_updated_at`.
    ///
    /// Every condition of the filter, the parent and `q` must hold, and an
    /// item without a value for a field matches no condition on it. A time
    /// condition's `after` keeps what is at or after its instant and
    /// `before` what is strictly before it; `older_than = S` is before
    /// `now - S`, and `newer_than = S` at or after it.
    ///
    /// The statement takes every value from the request as a bind; the
    /// field keys it binds are the manifest's. It finds the page's ids
    /// from the columns before `fields_json`, so that no JSON is read but
    /// the page's own.
    ///
    /// # Errors
    ///
    /// [`StoreError::BadCursor`] for an `after` that this store did not
    /// make for this query: the same plugin, resource, sort, direction,
    /// filter, parent and `q`. [`StoreError::BadQuery`] for a sort,
    /// condition or parent that `decl` does not allow.
    pub async fn list_items(
        &self,
        id: &str,
        decl: &ResourceDecl,
        query: &ItemsQuery<'_>,
        now: DateTime<Utc>,
    ) -> Result<ItemsPage, StoreError> {
        let limit = query.limit.clamp(1, MAX_ITEMS_LIMIT);
        let (sort_key, dir) = query.sort;
        let by = SortBy::of(decl, sort_key)?;
        let q = query.q.filter(|q| !q.is_empty());
        let filter = query.filter.filter(|f| !f.is_empty());
        let key = PageKey {
            plugin: id,
            resource: &decl.kind,
            sort: by.key(),
            dir,
            filter: filter.map(Filter::canonical),
            parent: query.parent,
            q,
        }
        .digest()?;
        let after = query
            .after
            .map(|token| decode_token(token, &key, by))
            .transpose()?;
        let (order, past): (&'static str, &'static str) = match dir {
            SortDir::Asc => (" ASC", " > "),
            SortDir::Desc => (" DESC", " < "),
        };
        let compared = by.compared();

        let mut sql = QueryBuilder::<Sqlite>::new(
            "SELECT o.item_id, o.title, o.url, o.source_updated_at, o.version, o.fields_json, \
             o.synced_at, p.sort_value FROM (SELECT i.item_id AS item_id, ",
        );
        sql.push(by.column())
            .push(" AS sort_value FROM resource_items i");
        if let Some(field) = by.field() {
            // A sortable field is never `tags`, so it has one value row at
            // most, at position 0.
            sql.push(
                " LEFT JOIN resource_item_values s ON s.plugin_id = i.plugin_id \
                 AND s.resource = i.resource AND s.item_id = i.item_id AND s.ord = 0 \
                 AND s.field = ",
            )
            .push_bind(field);
        }
        sql.push(" WHERE i.plugin_id = ")
            .push_bind(id)
            .push(" AND i.resource = ")
            .push_bind(decl.kind.as_str());
        if let Some(q) = q {
            sql.push(" AND i.title LIKE ")
                .push_bind(like_pattern(q))
                .push(" ESCAPE '\\'");
        }
        for (field, condition) in filter.into_iter().flat_map(Filter::conditions) {
            push_condition(&mut sql, decl, field, condition, now)?;
        }
        if let Some(parent) = query.parent {
            let field = decl.parent_field().ok_or(StoreError::BadQuery(NO_PARENT))?;
            sql.push(VALUE_EXISTS)
                .push_bind(field.key.as_str())
                .push(" AND f.text = ")
                .push_bind(parent)
                .push(")");
        }
        match &after {
            // Further on than the last row, or tied with it at a later id,
            // or without a value: those come last either way.
            Some((Some(value), after_id)) => {
                sql.push(" AND (").push(compared).push(past);
                push_sort_value(&mut sql, value);
                sql.push(" OR (").push(compared).push(" = ");
                push_sort_value(&mut sql, value);
                sql.push(" AND i.item_id > ")
                    .push_bind(after_id.as_str())
                    .push(") OR ")
                    .push(by.column())
                    .push(" IS NULL)");
            }
            Some((None, after_id)) => {
                sql.push(" AND ")
                    .push(by.column())
                    .push(" IS NULL AND i.item_id > ")
                    .push_bind(after_id.as_str());
            }
            None => {}
        }
        sql.push(" ORDER BY ")
            .push(compared)
            .push(order)
            .push(" NULLS LAST, i.item_id LIMIT ")
            .push_bind(i64::from(limit) + 1);
        // The order again: a join does not keep the order of its rows.
        sql.push(") p JOIN resource_items o ON o.plugin_id = ")
            .push_bind(id)
            .push(" AND o.resource = ")
            .push_bind(decl.kind.as_str())
            .push(" AND o.item_id = p.item_id ORDER BY ")
            .push(by.page_compared())
            .push(order)
            .push(" NULLS LAST, p.item_id");
        let rows = sql.build().fetch_all(&self.pool).await?;

        let page = &rows[..rows.len().min(limit as usize)];
        let next = match page.last() {
            Some(r) if rows.len() > page.len() => {
                let last = match by {
                    SortBy::Num(_) => r
                        .try_get::<Option<f64>, _>("sort_value")?
                        .map(|n| SortValue::Num(n.to_bits())),
                    SortBy::Title | SortBy::Updated | SortBy::Text(_) => r
                        .try_get::<Option<String>, _>("sort_value")?
                        .map(SortValue::Text),
                };
                Some(encode_token(key, last, r.try_get("item_id")?)?)
            }
            _ => None,
        };
        let items = page
            .iter()
            .map(resource_item_from_row)
            .collect::<Result<_, StoreError>>()?;
        Ok(ItemsPage { items, next })
    }

    /// The stored item of `resource` whose id is exactly `item_id`, or
    /// `None`. The three are compared whole, byte for byte, and passed to
    /// SQL only as binds: an id names no other plugin's or resource's item,
    /// whatever it holds (`..`, `%`, `/`, a NUL).
    pub async fn get_item(
        &self,
        id: &str,
        resource: &str,
        item_id: &str,
    ) -> Result<Option<ResourceItem>, StoreError> {
        let row = sqlx::query(
            "SELECT item_id, title, url, source_updated_at, version, fields_json, synced_at \
             FROM resource_items WHERE plugin_id = ? AND resource = ? AND item_id = ?",
        )
        .bind(id)
        .bind(resource)
        .bind(item_id)
        .fetch_optional(&self.pool)
        .await?;
        row.as_ref().map(resource_item_from_row).transpose()
    }

    /// The distinct `text` values of the field `field` of `resource`, a
    /// tag at a time, in `text_fold` order (ties by `text`), at most
    /// `limit`; the bool says there are more.
    pub async fn distinct_values(
        &self,
        id: &str,
        resource: &str,
        field: &str,
        limit: u32,
    ) -> Result<(Vec<String>, bool), StoreError> {
        let rows = sqlx::query(
            "SELECT DISTINCT text_fold, text FROM resource_item_values \
             WHERE plugin_id = ? AND resource = ? AND field = ? AND text IS NOT NULL \
             ORDER BY text_fold, text LIMIT ?",
        )
        .bind(id)
        .bind(resource)
        .bind(field)
        .bind(i64::from(limit) + 1)
        .fetch_all(&self.pool)
        .await?;
        let more = rows.len() > limit as usize;
        let values = rows
            .iter()
            .take(limit as usize)
            .map(|r| r.try_get("text"))
            .collect::<Result<_, _>>()?;
        Ok((values, more))
    }

    pub async fn count_items(&self, id: &str, resource: &str) -> Result<u64, StoreError> {
        let n: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM resource_items WHERE plugin_id = ? AND resource = ?",
        )
        .bind(id)
        .bind(resource)
        .fetch_one(&self.pool)
        .await?;
        u64::try_from(n).map_err(corrupt)
    }

    /// Resource kinds the store holds items or sync state for, sorted.
    pub async fn known_resources(&self, id: &str) -> Result<Vec<String>, StoreError> {
        Ok(sqlx::query_scalar(
            "SELECT resource FROM resource_items WHERE plugin_id = ?1 \
             UNION SELECT resource FROM resource_sync WHERE plugin_id = ?1 ORDER BY resource",
        )
        .bind(id)
        .fetch_all(&self.pool)
        .await?)
    }
}

/// What kind of run reported a usage row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunKind {
    /// A turn of an agent.
    Turn,
    /// A polish pass of an intent.
    Polish,
}

/// The usage one run reported, with the agent or intent it ran for and when
/// it reported.
#[derive(Debug, Clone, PartialEq)]
pub struct RunUsageRow {
    pub kind: RunKind,
    pub agent_id: Option<AgentId>,
    pub intent_id: Option<IntentId>,
    pub ended_at: DateTime<Utc>,
    pub usage: TurnUsage,
}

impl RunKind {
    fn as_str(self) -> &'static str {
        match self {
            RunKind::Turn => "turn",
            RunKind::Polish => "polish",
        }
    }

    fn parse(s: &str) -> Result<RunKind, StoreError> {
        match s {
            "turn" => Ok(RunKind::Turn),
            "polish" => Ok(RunKind::Polish),
            other => Err(corrupt(format!("unknown run kind {other:?}"))),
        }
    }
}

/// A token count as stored: SQLite's integers are `i64`, and a count past
/// the largest is stored as the largest.
fn stored_count(n: u64) -> i64 {
    i64::try_from(n).unwrap_or(i64::MAX)
}

fn count_from_row(r: &SqliteRow, col: &str) -> Result<u64, StoreError> {
    let n: i64 = r.try_get(col)?;
    u64::try_from(n).map_err(|_| corrupt(format!("negative {col}: {n}")))
}

fn usage_from_row(r: &SqliteRow) -> Result<TurnUsage, StoreError> {
    Ok(TurnUsage {
        input_tokens: count_from_row(r, "input_tokens")?,
        output_tokens: count_from_row(r, "output_tokens")?,
        cache_creation_tokens: count_from_row(r, "cache_creation_tokens")?,
        cache_read_tokens: count_from_row(r, "cache_read_tokens")?,
        cost_usd: r.try_get("cost_usd")?,
    })
}

fn run_usage_from_row(r: &SqliteRow) -> Result<RunUsageRow, StoreError> {
    Ok(RunUsageRow {
        kind: RunKind::parse(r.try_get("kind")?)?,
        agent_id: r
            .try_get::<Option<&str>, _>("agent_id")?
            .map(parse_id)
            .transpose()?,
        intent_id: r
            .try_get::<Option<&str>, _>("intent_id")?
            .map(parse_id)
            .transpose()?,
        ended_at: parse_ts(r.try_get("ended_at")?)?,
        usage: usage_from_row(r)?,
    })
}

fn plan_window_from_row(r: &SqliteRow) -> Result<PlanWindow, StoreError> {
    Ok(PlanWindow {
        window: r.try_get("window")?,
        status: enum_from_str(r.try_get("status")?)?,
        utilization: r.try_get("utilization")?,
        resets_at: opt_ts(r, "resets_at")?,
        seen_at: parse_ts(r.try_get("seen_at")?)?,
    })
}

/// The usage runs reported and the plan's windows, for the limits.
impl Store {
    pub async fn insert_run_usage(&self, row: &RunUsageRow) -> Result<(), StoreError> {
        let u = &row.usage;
        sqlx::query(
            "INSERT INTO run_usage (kind, agent_id, intent_id, ended_at, input_tokens, \
             output_tokens, cache_creation_tokens, cache_read_tokens, cost_usd) \
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(row.kind.as_str())
        .bind(row.agent_id.map(|id| id.to_string()))
        .bind(row.intent_id.map(|id| id.to_string()))
        .bind(ts(row.ended_at))
        .bind(stored_count(u.input_tokens))
        .bind(stored_count(u.output_tokens))
        .bind(stored_count(u.cache_creation_tokens))
        .bind(stored_count(u.cache_read_tokens))
        .bind(u.cost_usd)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// Every row, oldest `ended_at` first (ties: insertion order).
    pub async fn run_usage_rows(&self) -> Result<Vec<RunUsageRow>, StoreError> {
        let rows = sqlx::query("SELECT * FROM run_usage ORDER BY ended_at, id")
            .fetch_all(&self.pool)
            .await?;
        rows.iter().map(run_usage_from_row).collect()
    }

    /// The sums of the rows with `from <= ended_at < to`, `counted_tokens` by
    /// `TurnUsage::counted_tokens` of the sums; `cost_usd` `None` when no row had one.
    ///
    /// The rows are added up here rather than by SQLite's `SUM`, which fails
    /// on an overflow: a sum past the largest count stops there.
    pub async fn usage_between(
        &self,
        from: DateTime<Utc>,
        to: DateTime<Utc>,
    ) -> Result<PeriodUsage, StoreError> {
        // `ts` writes every time in one fixed-width form, so text order is
        // time order.
        let rows = sqlx::query(
            "SELECT input_tokens, output_tokens, cache_creation_tokens, cache_read_tokens, \
             cost_usd FROM run_usage WHERE ended_at >= ? AND ended_at < ? ORDER BY ended_at, id",
        )
        .bind(ts(from))
        .bind(ts(to))
        .fetch_all(&self.pool)
        .await?;
        let mut sum = TurnUsage::default();
        for r in &rows {
            let u = usage_from_row(r)?;
            sum.input_tokens = sum.input_tokens.saturating_add(u.input_tokens);
            sum.output_tokens = sum.output_tokens.saturating_add(u.output_tokens);
            sum.cache_creation_tokens = sum
                .cache_creation_tokens
                .saturating_add(u.cache_creation_tokens);
            sum.cache_read_tokens = sum.cache_read_tokens.saturating_add(u.cache_read_tokens);
            sum.cost_usd = match (sum.cost_usd, u.cost_usd) {
                (Some(a), Some(b)) => Some(a + b),
                (a, b) => a.or(b),
            };
        }
        Ok(PeriodUsage {
            from,
            to,
            counted_tokens: sum.counted_tokens(),
            input_tokens: sum.input_tokens,
            output_tokens: sum.output_tokens,
            cache_creation_tokens: sum.cache_creation_tokens,
            cache_read_tokens: sum.cache_read_tokens,
            cost_usd: sum.cost_usd,
            runs: rows.len() as u64,
        })
    }

    /// Keeps `reading` as its window's newest, replacing the one before.
    pub async fn save_plan_window(&self, reading: &PlanWindow) -> Result<(), StoreError> {
        // A replaced window's row is deleted and written anew, so its rowid
        // puts it after every row written before it.
        sqlx::query(
            "INSERT OR REPLACE INTO plan_windows (window, status, utilization, resets_at, seen_at) \
             VALUES (?, ?, ?, ?, ?)",
        )
        .bind(&reading.window)
        .bind(enum_to_str(&reading.status)?)
        .bind(reading.utilization)
        .bind(reading.resets_at.map(ts))
        .bind(ts(reading.seen_at))
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// Each window's newest reading, oldest `seen_at` first (ties: the one written first).
    pub async fn plan_windows(&self) -> Result<Vec<PlanWindow>, StoreError> {
        let rows = sqlx::query("SELECT * FROM plan_windows ORDER BY seen_at, rowid")
            .fetch_all(&self.pool)
            .await?;
        rows.iter().map(plan_window_from_row).collect()
    }
}

#[cfg(test)]
impl Store {
    /// For a test of what a failed insert leaves behind: while `refused`,
    /// the database turns every new agent row down, as it would with a full
    /// disk.
    pub(crate) async fn refuse_new_agents(&self, refused: bool) {
        let sql = if refused {
            "CREATE TRIGGER refuse_new_agents BEFORE INSERT ON agents \
             BEGIN SELECT RAISE(ABORT, 'refused for a test'); END"
        } else {
            "DROP TRIGGER refuse_new_agents"
        };
        sqlx::query(sql).execute(&self.pool).await.unwrap();
    }

    /// For a test of what a failed listing does: while `spoiled`, a
    /// repository row that cannot be read is in the table, so listing the
    /// repositories fails, as with a damaged database.
    pub(crate) async fn spoil_repos(&self, spoiled: bool) {
        let sql = if spoiled {
            "INSERT INTO repos (id, path, created_at) \
             VALUES ('not an id', '/spoiled', 'not a time')"
        } else {
            "DELETE FROM repos WHERE id = 'not an id'"
        };
        sqlx::query(sql).execute(&self.pool).await.unwrap();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use smithagents_core::agent::AgentProgram;
    use smithagents_core::intent::AgentDefaults;
    use smithagents_core::limits::{Limits, PlanStatus};
    use smithagents_core::palette::palette;

    fn git(default_branch: &str) -> SourceControl {
        SourceControl::Git {
            default_branch: default_branch.into(),
        }
    }

    fn repo(path: &str) -> Repo {
        Repo {
            id: RepoId::new(),
            path: path.into(),
            source_control: Some(git("main")),
            created_at: Utc::now(),
        }
    }

    fn agent(repo_id: RepoId, name: &str) -> Agent {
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
        }
    }

    async fn seeded(store: &Store, names: &[&str]) -> Vec<Agent> {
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
        let store = Store::open(&db).await.unwrap();
        store.insert_repo(&repo("/repos/a")).await.unwrap();
        assert_eq!(mode(&db), 0o600);
        for suffix in ["-wal", "-shm"] {
            let file = sidecar(&db, suffix);
            assert!(file.exists(), "no {}", file.display());
            assert_eq!(mode(&file), 0o600, "{}", file.display());
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn open_tightens_existing_database_files() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("sa.db");
        {
            let store = Store::open(&db).await.unwrap();
            store.insert_repo(&repo("/repos/a")).await.unwrap();
        }
        // As left by an earlier build, readable by everyone.
        for file in [db.clone(), sidecar(&db, "-wal"), sidecar(&db, "-shm")] {
            if file.exists() {
                std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o644)).unwrap();
            }
        }
        let store = Store::open(&db).await.unwrap();
        store.insert_repo(&repo("/repos/b")).await.unwrap();
        for file in [db.clone(), sidecar(&db, "-wal"), sidecar(&db, "-shm")] {
            assert_eq!(mode(&file), 0o600, "{}", file.display());
        }
    }

    #[tokio::test]
    async fn agent_updates_round_trip() {
        let store = Store::open_in_memory().await.unwrap();
        let a = seeded(&store, &["Earth"]).await.remove(0);
        store
            .update_agent_state(a.id, AgentState::Blocked)
            .await
            .unwrap();
        store
            .set_harness_session(a.id, "new-session")
            .await
            .unwrap();
        let got = store.get_agent(a.id).await.unwrap().unwrap();
        assert_eq!(got.state, AgentState::Blocked);
        assert_eq!(got.harness_session_id.as_deref(), Some("new-session"));
        assert!(store.get_agent(AgentId::new()).await.unwrap().is_none());
    }

    #[tokio::test]
    async fn messages_after_a_seq_no_message_can_have_are_none() {
        // A seq is kept as an i64; a client may ask for what follows a
        // larger one. That is an empty page, not a corrupt store.
        let store = Store::open_in_memory().await.unwrap();
        let a = seeded(&store, &["Earth"]).await.remove(0);
        store.append_message(a.id, Role::User, "one").await.unwrap();
        let largest = i64::MAX.unsigned_abs();
        for after in [largest, largest + 1, u64::MAX] {
            let page = store.list_messages(a.id, after, 10).await.unwrap();
            assert!(page.is_empty(), "after {after}: {page:?}");
        }
    }

    #[tokio::test]
    async fn message_seq_is_monotonic_per_agent() {
        let store = Store::open_in_memory().await.unwrap();
        let agents = seeded(&store, &["Earth", "Mars"]).await;
        let (a, b) = (agents[0].id, agents[1].id);
        let mut seqs = (Vec::new(), Vec::new());
        for i in 0..3 {
            seqs.0.push(
                store
                    .append_message(a, Role::User, &format!("a{i}"))
                    .await
                    .unwrap()
                    .seq,
            );
            seqs.1.push(
                store
                    .append_message(b, Role::Assistant, &format!("b{i}"))
                    .await
                    .unwrap()
                    .seq,
            );
        }
        assert_eq!(seqs.0, vec![1, 2, 3]);
        assert_eq!(seqs.1, vec![1, 2, 3]);

        let after = store.list_messages(a, 1, 10).await.unwrap();
        assert_eq!(after.iter().map(|m| m.seq).collect::<Vec<_>>(), vec![2, 3]);
        assert_eq!(after[0].text, "a1");
        assert_eq!(after[0].role, Role::User);
        let limited = store.list_messages(b, 0, 2).await.unwrap();
        assert_eq!(limited.len(), 2);
        assert!(limited.iter().all(|m| m.agent_id == b));
    }

    #[tokio::test]
    async fn concurrent_appends_get_unique_seqs() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(&dir.path().join("sa.db")).await.unwrap();
        let a = seeded(&store, &["Earth"]).await.remove(0).id;
        let handles: Vec<_> = (0..20)
            .map(|i| {
                let s = store.clone();
                tokio::spawn(async move { s.append_message(a, Role::User, &format!("m{i}")).await })
            })
            .collect();
        let mut seqs = Vec::new();
        for h in handles {
            seqs.push(h.await.unwrap().unwrap().seq);
        }
        seqs.sort_unstable();
        assert_eq!(seqs, (1..=20).collect::<Vec<u64>>());
    }

    #[tokio::test]
    async fn closed_agents_hidden_unless_requested() {
        let store = Store::open_in_memory().await.unwrap();
        let agents = seeded(&store, &["Earth", "Mars"]).await;
        let first_close = Utc::now();
        store.close_agent(agents[0].id, first_close).await.unwrap();
        // Closing again keeps the original timestamp and does not error.
        store.close_agent(agents[0].id, Utc::now()).await.unwrap();

        let open = store.list_agents(false).await.unwrap();
        assert_eq!(
            open.iter().map(|a| a.id).collect::<Vec<_>>(),
            vec![agents[1].id]
        );
        let all = store.list_agents(true).await.unwrap();
        assert_eq!(all.len(), 2);
        let closed = store.get_agent(agents[0].id).await.unwrap().unwrap();
        assert_eq!(closed.closed_at, Some(first_close));
    }

    #[tokio::test]
    async fn stale_running_agents_are_marked_dead() {
        let store = Store::open_in_memory().await.unwrap();
        let agents = seeded(&store, &["Mercury", "Venus", "Earth", "Mars", "Jupiter"]).await;
        let states = [
            AgentState::Idle,
            AgentState::Working,
            AgentState::Quiet,
            AgentState::Done,
            AgentState::Blocked,
        ];
        for (a, s) in agents.iter().zip(states) {
            store.update_agent_state(a.id, s).await.unwrap();
        }
        // A closed agent left Quiet is stale too.
        store.close_agent(agents[2].id, Utc::now()).await.unwrap();

        assert_eq!(store.mark_stale_running_agents_dead().await.unwrap(), 2);
        let mut after = Vec::new();
        for a in &agents {
            after.push(store.get_agent(a.id).await.unwrap().unwrap().state);
        }
        assert_eq!(
            after,
            [
                AgentState::Idle,
                AgentState::Dead,
                AgentState::Dead,
                AgentState::Done,
                AgentState::Blocked,
            ]
        );
        assert_eq!(store.mark_stale_running_agents_dead().await.unwrap(), 0);
    }

    #[tokio::test]
    async fn duplicate_repo_path_is_rejected() {
        let store = Store::open_in_memory().await.unwrap();
        store.insert_repo(&repo("/repos/a")).await.unwrap();
        let err = store.insert_repo(&repo("/repos/a")).await.unwrap_err();
        assert!(matches!(err, StoreError::DuplicateRepoPath), "got {err:?}");
    }

    // ---- intents ----

    use smithagents_core::ids::{IntentId, ItemId, QuestionId};
    use smithagents_core::intent::{
        Answer, Content, Intent, IntentFilter, IntentKind, IntentState, IntentVersion, Item,
        ItemStatus, Phase, Question, QuestionOption, Seed, SeedSource, VersionAuthor,
    };

    fn content(title: &str) -> Content {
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

    fn intent(repo_id: RepoId, slug: &str) -> Intent {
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

    fn version(i: &Intent, v: u32) -> IntentVersion {
        IntentVersion {
            intent_id: i.id,
            version: v,
            author: VersionAuthor::Seed,
            content: i.content.clone(),
            at: Utc::now(),
        }
    }

    async fn store_with_repo() -> (Store, Repo) {
        let store = Store::open_in_memory().await.unwrap();
        let r = repo("/repos/i");
        store.insert_repo(&r).await.unwrap();
        (store, r)
    }

    #[tokio::test]
    async fn intent_round_trips_with_first_version() {
        let (store, r) = store_with_repo().await;
        let i = intent(r.id, "one");
        store.insert_intent(&i, &version(&i, 1)).await.unwrap();
        assert_eq!(store.get_intent(i.id).await.unwrap(), Some(i.clone()));
        assert!(store.get_intent(IntentId::new()).await.unwrap().is_none());
        let vs = store.list_versions(i.id).await.unwrap();
        assert_eq!(vs.len(), 1);
        assert_eq!(vs[0].version, 1);
        assert_eq!(vs[0].content, i.content);

        let mut j = i.clone();
        j.state = IntentState::Sent;
        j.phase = Phase::Review;
        j.last_start_error = None;
        j.sent_at = Some(Utc::now());
        store.save_intent(&j).await.unwrap();
        assert_eq!(store.get_intent(i.id).await.unwrap(), Some(j));
    }

    #[tokio::test]
    async fn duplicate_slug_is_conflict_and_rolls_back() {
        let (store, r) = store_with_repo().await;
        let i = intent(r.id, "same");
        store.insert_intent(&i, &version(&i, 1)).await.unwrap();
        let dup = intent(r.id, "same");
        let err = store
            .insert_intent(&dup, &version(&dup, 1))
            .await
            .unwrap_err();
        assert!(matches!(err, StoreError::Conflict(_)), "got {err:?}");
        assert!(store.get_intent(dup.id).await.unwrap().is_none());
        assert!(store.slug_exists(r.id, "same").await.unwrap());
        assert!(!store.slug_exists(r.id, "other").await.unwrap());
        // Same slug in another repo is fine.
        let r2 = repo("/repos/j");
        store.insert_repo(&r2).await.unwrap();
        let ok = intent(r2.id, "same");
        store.insert_intent(&ok, &version(&ok, 1)).await.unwrap();
    }

    #[tokio::test]
    async fn concurrent_append_version_has_no_gaps() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(&dir.path().join("sa.db")).await.unwrap();
        let r = repo("/repos/i");
        store.insert_repo(&r).await.unwrap();
        let i = intent(r.id, "one");
        store.insert_intent(&i, &version(&i, 1)).await.unwrap();
        let handles: Vec<_> = (0..10)
            .map(|_| {
                let s = store.clone();
                let v = version(&i, 0);
                tokio::spawn(async move { s.append_version(&v).await })
            })
            .collect();
        let mut got = Vec::new();
        for h in handles {
            got.push(h.await.unwrap().unwrap());
        }
        got.sort_unstable();
        assert_eq!(got, (2..=11).collect::<Vec<u32>>());
        let vs = store.list_versions(i.id).await.unwrap();
        assert_eq!(
            vs.iter().map(|v| v.version).collect::<Vec<_>>(),
            (1..=11).collect::<Vec<u32>>()
        );
    }

    #[tokio::test]
    async fn append_version_numbers_sequentially() {
        let (store, r) = store_with_repo().await;
        let i = intent(r.id, "one");
        store.insert_intent(&i, &version(&i, 1)).await.unwrap();
        assert_eq!(store.append_version(&version(&i, 0)).await.unwrap(), 2);
        assert_eq!(store.append_version(&version(&i, 0)).await.unwrap(), 3);
    }

    #[tokio::test]
    async fn save_with_version_stores_both_or_neither() {
        let (store, r) = store_with_repo().await;
        let i = intent(r.id, "one");
        store.insert_intent(&i, &version(&i, 1)).await.unwrap();
        let mut sent = i.clone();
        sent.state = IntentState::Sent;
        sent.sent_at = Some(Utc::now());
        let n = store
            .save_intent_with_version(&sent, &version(&sent, 0))
            .await
            .unwrap();
        assert_eq!(n, 2);
        assert_eq!(store.get_intent(i.id).await.unwrap(), Some(sent.clone()));
        assert_eq!(store.list_versions(i.id).await.unwrap().len(), 2);

        // A failing save (slug taken) appends no version.
        let other = intent(r.id, "two");
        store
            .insert_intent(&other, &version(&other, 1))
            .await
            .unwrap();
        let mut clash = sent.clone();
        clash.slug = "two".into();
        let err = store
            .save_intent_with_version(&clash, &version(&clash, 0))
            .await
            .unwrap_err();
        assert!(matches!(err, StoreError::Conflict(_)), "got {err:?}");
        assert_eq!(store.get_intent(i.id).await.unwrap(), Some(sent));
        assert_eq!(store.list_versions(i.id).await.unwrap().len(), 2);
    }

    #[tokio::test]
    async fn list_intents_filters_and_orders_by_update() {
        let (store, r) = store_with_repo().await;
        let r2 = repo("/repos/j");
        store.insert_repo(&r2).await.unwrap();
        let base = Utc::now();
        let mut made = Vec::new();
        for (n, (repo_id, state)) in [
            (r.id, IntentState::Draft),
            (r.id, IntentState::Queued),
            (r2.id, IntentState::Draft),
        ]
        .into_iter()
        .enumerate()
        {
            let mut i = intent(repo_id, &format!("s{n}"));
            i.state = state;
            i.updated_at = base + chrono::Duration::seconds(n as i64);
            store.insert_intent(&i, &version(&i, 1)).await.unwrap();
            made.push(i);
        }
        let all = store.list_intents(IntentFilter::default()).await.unwrap();
        let ids: Vec<_> = all.iter().map(|i| i.id).collect();
        assert_eq!(ids, vec![made[2].id, made[1].id, made[0].id]);
        let drafts = store
            .list_intents(IntentFilter {
                state: Some(IntentState::Draft),
                repo_id: None,
            })
            .await
            .unwrap();
        assert_eq!(drafts.len(), 2);
        let both = store
            .list_intents(IntentFilter {
                state: Some(IntentState::Draft),
                repo_id: Some(r.id),
            })
            .await
            .unwrap();
        assert_eq!(
            both.iter().map(|i| i.id).collect::<Vec<_>>(),
            vec![made[0].id]
        );
    }

    #[tokio::test]
    async fn queued_and_polishing_queries() {
        let (store, r) = store_with_repo().await;
        let base = Utc::now();
        let mut ids = Vec::new();
        for (n, offset) in [30i64, 10, 20].into_iter().enumerate() {
            let mut i = intent(r.id, &format!("q{n}"));
            i.state = IntentState::Queued;
            i.phase = Phase::Review;
            i.queued_at = Some(base + chrono::Duration::seconds(offset));
            store.insert_intent(&i, &version(&i, 1)).await.unwrap();
            ids.push(i.id);
        }
        let polishing = intent(r.id, "p");
        store
            .insert_intent(&polishing, &version(&polishing, 1))
            .await
            .unwrap();
        let q = store.queued_intents().await.unwrap();
        assert_eq!(
            q.iter().map(|i| i.id).collect::<Vec<_>>(),
            vec![ids[1], ids[2], ids[0]]
        );
        let p = store.intents_in_phase_polishing().await.unwrap();
        assert_eq!(
            p.iter().map(|i| i.id).collect::<Vec<_>>(),
            vec![polishing.id]
        );
    }

    #[tokio::test]
    async fn settings_round_trip() {
        let store = Store::open_in_memory().await.unwrap();
        assert_eq!(store.get_setting::<u32>("limit").await.unwrap(), None);
        store.set_setting("limit", &3u32).await.unwrap();
        assert_eq!(store.get_setting::<u32>("limit").await.unwrap(), Some(3));
        store.set_setting("limit", &5u32).await.unwrap();
        assert_eq!(store.get_setting::<u32>("limit").await.unwrap(), Some(5));
    }

    #[tokio::test]
    async fn agent_intent_id_and_prompt_append_round_trip() {
        let (store, r) = store_with_repo().await;
        let i = intent(r.id, "one");
        store.insert_intent(&i, &version(&i, 1)).await.unwrap();
        let mut a = agent(r.id, "Earth");
        a.intent_id = Some(i.id);
        store.insert_agent(&a).await.unwrap();
        assert_eq!(store.get_agent(a.id).await.unwrap(), Some(a.clone()));
        assert_eq!(
            store.list_agents(true).await.unwrap()[0].intent_id,
            Some(i.id)
        );
        assert_eq!(store.agent_system_prompt_append(a.id).await.unwrap(), None);
        store
            .set_agent_system_prompt_append(a.id, "be nice")
            .await
            .unwrap();
        assert_eq!(
            store
                .agent_system_prompt_append(a.id)
                .await
                .unwrap()
                .as_deref(),
            Some("be nice")
        );
    }

    #[tokio::test]
    async fn a_plain_repository_and_its_agent_round_trip() {
        let store = Store::open_in_memory().await.unwrap();
        let r = Repo {
            source_control: None,
            ..repo("/repos/plain")
        };
        let id = r.id;
        store.insert_repo(&r).await.unwrap();
        let a = Agent {
            worktree_path: r.path.clone(),
            branch: None,
            ..agent(id, "Earth")
        };
        let agent_id = a.id;
        store.insert_agent(&a).await.unwrap();

        assert_eq!(
            store.get_repo(id).await.unwrap().unwrap().source_control,
            None
        );
        assert_eq!(
            store.get_agent(agent_id).await.unwrap().unwrap().branch,
            None
        );
        assert_eq!(store.get_agent(agent_id).await.unwrap(), Some(a));

        store
            .set_repo_source_control(id, Some(&git("main")))
            .await
            .unwrap();
        assert_eq!(
            store.get_repo(id).await.unwrap().unwrap().default_branch(),
            Some("main")
        );
        store.set_repo_source_control(id, None).await.unwrap();
        assert!(store.get_repo(id).await.unwrap().unwrap().is_plain());
    }

    #[test]
    fn an_unreadable_origin_is_warned_about_once_while_there_is_room() {
        let warned = UnreadableOrigins::default();
        let first = IntentId::new();
        assert!(warned.first_sight(first));
        assert!(!warned.first_sight(first));
        assert!(!warned.clone().first_sight(first), "the clones share it");
        for _ in 1..MAX_WARNED_ORIGINS {
            assert!(warned.first_sight(IntentId::new()));
        }
        // Full: one more is warned about at each read; those it holds, not.
        let past = IntentId::new();
        assert!(warned.first_sight(past));
        assert!(warned.first_sight(past));
        assert!(!warned.first_sight(first));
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

    fn t(s: &str) -> DateTime<Utc> {
        parse_ts(s).unwrap()
    }

    fn usage(input: u64, output: u64, cw: u64, cr: u64, cost: Option<f64>) -> TurnUsage {
        TurnUsage {
            input_tokens: input,
            output_tokens: output,
            cache_creation_tokens: cw,
            cache_read_tokens: cr,
            cost_usd: cost,
        }
    }

    #[tokio::test]
    async fn usage_rows_sum_by_period_and_keep_their_agent_and_intent() {
        let store = Store::open_in_memory().await.unwrap();
        let (a, i) = (AgentId::new(), IntentId::new());
        let first = usage(1, 1, 1, 1, Some(0.25));
        let rows = [
            // Written first, read last: the rows come back in time order.
            RunUsageRow {
                kind: RunKind::Turn,
                agent_id: Some(AgentId::new()),
                intent_id: None,
                ended_at: t("2026-11-29T05:00:00Z"),
                usage: usage(100, 100, 100, 100, Some(1.0)),
            },
            RunUsageRow {
                kind: RunKind::Turn,
                agent_id: Some(a),
                intent_id: Some(i),
                ended_at: t("2026-11-28T04:59:59Z"),
                usage: first,
            },
            RunUsageRow {
                kind: RunKind::Turn,
                agent_id: Some(a),
                intent_id: None,
                ended_at: t("2026-11-28T05:00:00Z"),
                usage: usage(10, 20, 30, 40, Some(0.5)),
            },
            RunUsageRow {
                kind: RunKind::Polish,
                agent_id: None,
                intent_id: Some(i),
                ended_at: t("2026-11-28T12:00:00Z"),
                usage: usage(1, 2, 3, 4, None),
            },
        ];
        for row in &rows {
            store.insert_run_usage(row).await.unwrap();
        }

        let day = store
            .usage_between(t("2026-11-28T05:00:00Z"), t("2026-11-29T05:00:00Z"))
            .await
            .unwrap();
        assert_eq!(
            (
                day.runs,
                day.input_tokens,
                day.output_tokens,
                day.cache_creation_tokens,
                day.cache_read_tokens,
                day.counted_tokens
            ),
            (2, 11, 22, 33, 44, 66)
        );
        assert_eq!(day.cost_usd, Some(0.5));
        assert_eq!(
            (day.from, day.to),
            (t("2026-11-28T05:00:00Z"), t("2026-11-29T05:00:00Z"))
        );
        let none = store
            .usage_between(t("2026-12-01T00:00:00Z"), t("2026-12-02T00:00:00Z"))
            .await
            .unwrap();
        assert_eq!(
            (none.runs, none.counted_tokens, none.cost_usd),
            (0, 0, None)
        );

        let read = store.run_usage_rows().await.unwrap();
        assert_eq!(
            read[0],
            RunUsageRow {
                kind: RunKind::Turn,
                agent_id: Some(a),
                intent_id: Some(i),
                ended_at: t("2026-11-28T04:59:59Z"),
                usage: first,
            }
        );
        assert_eq!(
            (read[2].kind, read[2].agent_id, read[2].intent_id),
            (RunKind::Polish, None, Some(i))
        );
        let [last, rest @ ..] = rows;
        assert_eq!(read, [rest.as_slice(), &[last]].concat());
    }

    #[tokio::test]
    async fn usage_rows_that_end_together_keep_the_order_they_were_written() {
        let store = Store::open_in_memory().await.unwrap();
        let at = t("2026-11-28T12:00:00Z");
        let rows = [RunKind::Polish, RunKind::Turn, RunKind::Polish].map(|kind| RunUsageRow {
            kind,
            agent_id: None,
            intent_id: Some(IntentId::new()),
            ended_at: at,
            usage: usage(1, 0, 0, 0, None),
        });
        for row in &rows {
            store.insert_run_usage(row).await.unwrap();
        }
        assert_eq!(store.run_usage_rows().await.unwrap(), rows);
    }

    #[tokio::test]
    async fn a_count_too_large_is_stored_as_the_largest_and_a_negative_one_is_corrupt() {
        let store = Store::open_in_memory().await.unwrap();
        let at = t("2026-11-28T12:00:00Z");
        let huge = RunUsageRow {
            kind: RunKind::Turn,
            agent_id: None,
            intent_id: None,
            ended_at: at,
            usage: usage(u64::MAX, 0, 0, 0, None),
        };
        for _ in 0..3 {
            store.insert_run_usage(&huge).await.unwrap();
        }
        let read = store.run_usage_rows().await.unwrap();
        assert_eq!(read[0].usage.input_tokens, i64::MAX as u64);
        // Three rows at the largest count add up past it: the sum stops
        // there instead of failing.
        let sum = store
            .usage_between(at, t("2026-11-29T12:00:00Z"))
            .await
            .unwrap();
        assert_eq!((sum.runs, sum.input_tokens), (3, u64::MAX));

        sqlx::query("UPDATE run_usage SET output_tokens = -1")
            .execute(&store.pool)
            .await
            .unwrap();
        assert!(matches!(
            store.run_usage_rows().await,
            Err(StoreError::Corrupt(_))
        ));
        assert!(matches!(
            store.usage_between(at, t("2026-11-29T12:00:00Z")).await,
            Err(StoreError::Corrupt(_))
        ));
    }

    fn reading(
        window: &str,
        status: PlanStatus,
        utilization: Option<f64>,
        resets_at: Option<&str>,
        seen_at: &str,
    ) -> PlanWindow {
        PlanWindow {
            window: window.into(),
            status,
            utilization,
            resets_at: resets_at.map(t),
            seen_at: t(seen_at),
        }
    }

    #[tokio::test]
    async fn a_plan_window_keeps_its_newest_reading() {
        let store = Store::open_in_memory().await.unwrap();
        let rejected = reading(
            "five_hour",
            PlanStatus::Rejected,
            Some(1.0),
            Some("2026-11-28T17:40:00Z"),
            "2026-11-28T14:20:00Z",
        );
        for r in [
            reading(
                "five_hour",
                PlanStatus::Allowed,
                Some(0.4),
                Some("2026-11-28T17:40:00Z"),
                "2026-11-28T14:00:00Z",
            ),
            reading(
                "seven_day",
                PlanStatus::AllowedWarning,
                None,
                None,
                "2026-11-28T14:10:00Z",
            ),
            rejected.clone(),
        ] {
            store.save_plan_window(&r).await.unwrap();
        }
        let w = store.plan_windows().await.unwrap();
        assert_eq!(
            w.iter()
                .map(|w| (w.window.as_str(), w.status))
                .collect::<Vec<_>>(),
            [
                ("seven_day", PlanStatus::AllowedWarning),
                ("five_hour", PlanStatus::Rejected)
            ]
        );
        assert_eq!((w[0].utilization, w[0].resets_at), (None, None));
        assert_eq!(w[1], rejected);

        // Two readings saved with the same `seen_at`: the one written second
        // comes last, and a window written again moves after the other.
        let same = "2026-11-28T15:00:00Z";
        for window in ["seven_day", "unknown"] {
            let r = reading(window, PlanStatus::Allowed, None, None, same);
            store.save_plan_window(&r).await.unwrap();
        }
        let order = |w: Vec<PlanWindow>| w.into_iter().map(|w| w.window).collect::<Vec<_>>();
        assert_eq!(
            order(store.plan_windows().await.unwrap()),
            ["five_hour", "seven_day", "unknown"]
        );
        let again = reading("seven_day", PlanStatus::Rejected, None, None, same);
        store.save_plan_window(&again).await.unwrap();
        assert_eq!(
            order(store.plan_windows().await.unwrap()),
            ["five_hour", "unknown", "seven_day"]
        );
        assert_eq!(store.plan_windows().await.unwrap()[2], again);
    }

    #[tokio::test]
    async fn a_plan_window_the_parser_reads_always_reads_back() {
        let store = Store::open_in_memory().await.unwrap();
        // The latest reset time the parser gives, and one in microseconds,
        // which is past the year 9999.
        for resets_at in [253_402_300_799_999_u64, 1_795_887_600_000_000] {
            let line = serde_json::json!({
                "type": "rate_limit_event",
                "rate_limit_info": {"status": "rejected", "resetsAt": resets_at},
            });
            let reading = crate::harness::claude_parser::rate_limit_of(&line).unwrap();
            let window = PlanWindow {
                window: reading.window,
                status: reading.status,
                utilization: reading.utilization,
                resets_at: reading.resets_at,
                seen_at: t("2026-11-28T15:00:00Z"),
            };
            store.save_plan_window(&window).await.unwrap();
            assert_eq!(
                store.plan_windows().await.unwrap(),
                [window],
                "resetsAt {resets_at}"
            );
        }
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
}
