# Enhancement: SQLite Engine Tuning, Read/Write Pool Isolation, Plugin Cache Split & FTS5 Search (Design)

Status: implemented — Phases 1–4 (2026-12-05, remed/e2).
Kind: **Enhancement Spec** (extends **Area 5 — SQLite Storage Engine & Query Scaling**).
Builds on: `2026-12-04-sqlite-store-scaling-design.md` (Area 5) and `2026-12-04-plugin-ffi-and-runtimes-design.md` (Area 1, Section 5 per-resource concurrency).
Legend: **`[decided]`** = confirmed by owner. **`[my call]`** = proposed by designer; owner should check (collected in Section 8).

---

## 1. Problem Statement, Architecture Decision & Goals

### Why Keep SQLite (Instead of Swapping Databases)
As `smithagentsd` scales to concurrent multi-resource plugins (`max_concurrent = 8`, `max_concurrent_per_plugin = 2` in Area 1) and high-volume integrations (Datadog, AWS, Nexus, RSS, Jira, Confluence), storage latency and writer contention become visible. Swapping SQLite for another engine is the wrong trade-off for this daemon:
- **External DB servers (Postgres, etc.):** Break zero-config local startup and single-bundle remote SSH deployment (`crates/client/src/remote/bundle.rs`), add IPC/network overhead on every call, and solve multi-host writer scale a single-user daemon does not have.
- **Embedded KV stores (`redb`, `LMDB`, `RocksDB`, `fjall`):** Faster raw sequential writes, but `smithagentsd` relies on relational ACID queries—dynamic multi-field filters, `LEFT JOIN` sorting, keyset pagination, and cascading parent-child deletes (`store.rs:1995-2080`). Rebuilding secondary indexes and a query planner over KV adds major complexity for little net gain.
- **Embedded OLAP (`DuckDB`):** Poor fit for frequent small transactional upserts and chat appends, with heavy binary/compile weight.

Instead, four storage-engine enhancements **within SQLite** eliminate the remaining write-latency, writer-contention, and search-scan bottlenecks while preserving single-binary portability and owner-only (`0600`) file security.

### Relationship to Area 5 (`2026-12-04-sqlite-store-scaling-design.md`)
Area 5 already specifies:
- `0011_scaling_indexes.sql` (B-tree & covering indexes),
- Batched `Store::apply_page` reusing `replace_many_values` (`store.rs:1423-1460`),
- `run_usage` generation-validated cache + 30-day retention pruning,
- Targeted projection queries, keyset pagination on `agents`/`intents`, `.persistent(false)` on dynamic queries, instance-scoped `UnreadableRuns`, and modularizing `crates/server/src/store/`.

This enhancement spec covers **four complementary engine-level upgrades** not covered by Area 5:
1. **WAL PRAGMA & engine tuning:** `Store::open` (`store.rs:428-444`) sets `journal_mode(Wal)` and `busy_timeout(5s)`, but leaves `sqlx-sqlite`'s default `synchronous = FULL` (forcing an `fsync` on every commit), default 2 MiB page cache, disk temp store, no `mmap_size`, and `optimize_on_close = Disabled`.
2. **Read/write connection pool separation:** A single 8-connection read-write pool lets up to 8 concurrent writers race into `SQLITE_BUSY` retry loops inside SQLite instead of serializing writers cleanly in Rust while letting WAL readers run lock-free in parallel.
3. **Ephemeral plugin cache DB split:** `resource_items`, `resource_item_values`, and `resource_sync` have **zero foreign keys** to durable state (`0003_plugins.sql`, `0006_plugin_fields.sql`), yet share SQLite's single per-file write lock with interactive `agents`, `messages`, `intents`, and `action_runs`. Heavy background sync bursts contend directly with user-facing agent chat and intent edits.
4. **FTS5 trigram substring search:** `Store::list_items` uses `i.title LIKE '%...%' ESCAPE '\'` (`store.rs:2040-2044`) and `f.text_fold LIKE '%...%' ESCAPE '\'` (`store.rs:1311-1315`), forcing full scans across every item of `(plugin_id, resource)`. Bundled `libsqlite3-sys` (`0.40.0`) already compiles with `-DSQLITE_ENABLE_FTS5` enabled.

### Goals
- Eliminate per-commit `fsync` stalls and cold-cache churn on both durable state and plugin cache databases via tuned WAL PRAGMAs and `optimize_on_close`.
- Serialize writers in Rust via a 1-connection writer pool while serving concurrent WAL reads through a dedicated `read_only(true)` reader pool (preserving single-connection semantics for `Store::open_in_memory()`).
- Isolate high-churn, re-syncable plugin cache tables (`resource_items`, `resource_item_values`, `resource_sync`) into a separate SQLite database (`smithagents-cache.db`, derived as `<stem>-cache.<ext>`) with independent writer lock, durability tuning, and `0600` permissions—with crash-safe config-reset semantics and zero foreign-key breakage.
- Accelerate `>= 3`-character substring searches on `resource_items.title` (and optionally `resource_item_values.text_fold`) with external-content FTS5 `trigram` indexes while preserving 100% `LIKE` equivalence.

### Non-Goals
- Duplicating Area 5's indexes, batched `apply_page`, `run_usage` caching, or query projections (implement Area 5 first or alongside Phases 1–2 below).
- Changing the daemon ↔ client HTTP/WebSocket protocol or adding gRPC.
- Replacing `sqlx` with `rusqlite` (revisit only if profiling shows `sqlx` per-query worker-channel hops remain significant after Area 5 batching and this spec's tuning).

---

## 2. WAL PRAGMA & Engine Tuning

Update connection option construction in `crates/server/src/store.rs` (or `store/mod.rs` post-Area 5) for all on-disk SQLite databases. All methods below are built into the workspace's `sqlx 0.9.1` (`sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqliteSynchronous}`).

### 2.1 Durable State DB (`smithagents.db`) PRAGMAs

| Setting | Value | Rationale |
|---|---|---|
| `journal_mode` | `SqliteJournalMode::Wal` *(writer only)* | Already set; WAL mode is persistent on disk, so setting it only on the writer connection avoids write-lock attempts from read-only connections. |
| `synchronous` | `SqliteSynchronous::Normal` `[my call]` | Standard SQLite recommendation for WAL mode: prevents database corruption on OS/power crash while avoiding an `fsync` on every individual transaction commit (syncs occur at WAL checkpoints). |
| `foreign_keys` | `true` | Already set; kept on all connections. |
| `busy_timeout` | `Duration::from_secs(5)` | Already set; safety net for external readers or checkpoint contention. |
| `pragma("temp_store", "MEMORY")` | `MEMORY` | Keeps temporary B-trees (`ORDER BY`, `json_each`, `DISTINCT`) in RAM instead of temp files. |
| `pragma("cache_size", "-32000")` | `-32000` (32 MiB) `[my call]` | Replaces SQLite's tiny 2 MiB default page cache per connection. Set smaller on readers (e.g., `-16000`, 16 MiB) so `1 writer + 4 readers` caps page cache at ~96 MiB worst case. |
| `pragma("mmap_size", "134217728")` | `128 MiB` `[my call]` | Memory-maps hot read pages on 64-bit macOS/Linux, reducing `read()` syscall overhead for repeated UI list queries. |
| `pragma("wal_autocheckpoint", "1000")` | `1000` pages (~4 MiB) | Explicit default to bound WAL file growth; combine with `PRAGMA wal_checkpoint(TRUNCATE)` on graceful daemon shutdown. |
| `optimize_on_close(true, 400)` | Enabled (`analysis_limit = 400`) *(writer only)* | Runs bounded `PRAGMA optimize` on clean close so SQLite's query planner keeps fresh index statistics (`sqlite_stat1`). |

### 2.2 Plugin Cache DB (`smithagents-cache.db`) PRAGMAs

Once Section 4 splits the plugin cache DB out of `smithagents.db`, `smithagents-cache.db` inherits the same WAL + `temp_store` + `mmap_size` + `optimize_on_close` settings, with two cache-specific adjustments:
- `synchronous`: `SqliteSynchronous::Normal` by default (`[my call]`; optionally configurable to `Off` only if benchmarks justify it, because all rows in `smithagents-cache.db` can be regenerated by re-syncing—however `Normal` in WAL already avoids per-commit `fsync` while preventing corruption on OS crash so the daemon never has to delete-and-rebuild a corrupt cache file).
- `pragma("cache_size", "-32000")` on writer and `-16000` on readers, sized for 500-item `apply_page` batches and FTS5 trigram posting lists.

### 2.3 Graceful Shutdown Hook
Add `pub async fn close(&self)` on `Store` (called during `crates/smithagentsd` graceful shutdown — aligned with Area 4 Section 4 — after `PluginManager` and active tasks drain):
1. Close reader pools first (so no open read transaction blocks WAL truncation).
2. Run `PRAGMA wal_checkpoint(TRUNCATE)` on each writer pool (best-effort; log `tracing::warn!` on error).
3. Close writer pools (triggering `optimize_on_close(true, 400)`).

---

## 3. Read/Write Connection Pool Separation

### 3.1 `DbPools` Abstraction
Replace the single `pool: SqlitePool` field with a private `DbPools` helper representing one SQLite database:

```rust
#[derive(Clone)]
struct DbPools {
    /// Serialized writer connection (`max_connections = 1`).
    writer: SqlitePool,
    /// Concurrent read-only WAL connections (`max_connections = 4` on disk;
    /// aliases `writer` for `:memory:` databases).
    reader: SqlitePool,
}

impl DbPools {
    fn reader(&self) -> &SqlitePool {
        &self.reader
    }

    fn writer(&self) -> &SqlitePool {
        &self.writer
    }

    async fn begin_write(&self) -> Result<sqlx::Transaction<'_, sqlx::Sqlite>, StoreError> {
        Ok(self.writer.begin_with("BEGIN IMMEDIATE").await?)
    }
}
```

### 3.2 Construction Rules & Invariants
1. **On-disk (`DbPools::open(path, cfg)`):**
   - Call `restrict_db_files(path)` via `tokio::task::spawn_blocking` (`0600` on Unix, aligned with Area 4 Section 3.2) before opening.
   - Open `writer` with `max_connections(1)`, `create_if_missing(true)`, `journal_mode(Wal)`, `synchronous(...)`, `optimize_on_close(true, 400)`, and tuning pragmas.
   - Run the database's `sqlx::migrate!` on `writer` **before** opening `reader` (guarantees the file exists, WAL mode is persisted, and schema migrations are complete).
   - Open `reader` with `max_connections(4)` `[my call]`, `read_only(true)`, `create_if_missing(false)`, **without** setting `journal_mode` or `optimize_on_close`, plus `pragma("query_only", "ON")` and read tuning pragmas (`busy_timeout`, `temp_store`, `cache_size`, `mmap_size`).
   - Re-run `restrict_db_files(path)` via `spawn_blocking` so newly created `-wal` and `-shm` files are guaranteed `0600`.
2. **In-memory (`DbPools::open_in_memory()`):**
   - Because `sqlite::memory:` creates a distinct private database per connection, open a single `SqlitePool` with `max_connections(1)` and `foreign_keys(true)`, run migrations, and set `reader: pool.clone()`, `writer: pool`.
   - Zero behavioral regression for all existing unit/integration tests calling `Store::open_in_memory()`.
3. **Read-your-own-writes consistency:**
   - In local SQLite WAL mode, once `writer` commits, every subsequent statement acquired on `reader` opens a fresh WAL snapshot that includes the committed frame—zero replication lag.
   - Any read that must observe uncommitted writes *inside* a transaction uses `&mut *tx` from `begin_write()`, never `self.reader()`.
4. **Why `max_connections(1)` on `writer` beats an 8-connection mixed pool:**
   - SQLite allows only one writer at a time per database file anyway. With an 8-connection read-write pool, concurrent writers acquire separate OS connections, enter SQLite simultaneously, and bounce off `SQLITE_BUSY` via SQLite's coarse sleep-backoff loop (`busy_timeout`).
   - With `max_connections(1)`, concurrent Rust write tasks wait FIFO on `sqlx`'s async semaphore with zero `SQLITE_BUSY` sleep jitter, while up to 4 concurrent WAL readers proceed immediately without waiting behind queued writers.

---

## 4. Ephemeral Plugin Cache DB Split (`smithagents-cache.db`)

### 4.1 Table Ownership Partition

Verified against `crates/server/migrations/0001_init.sql` through `0010_agent_programs.sql`: **zero foreign keys** exist between the plugin cache tables and any durable state table.

| Database | Default Path (`Paths`) | Tables | Durability & Workload Profile |
|---|---|---|---|
| **State DB** (`state: DbPools`) | `<home>/smithagents.db` (`Paths::db_path()`) | `repos`, `agents`, `messages`, `intents`, `intent_versions`, `settings`, `feedback_submissions`, `plugin_config`, `run_usage`, `plan_windows`, `action_runs` | Durable user & agent state; low-latency interactive reads/writes; never regenerated. |
| **Plugin Cache DB** (`cache: DbPools`) | `<home>/smithagents-cache.db` (sibling `<stem>-cache.<ext>`, via `Store::cache_db_path(db)`) `[my call]` | `resource_items`, `resource_item_values`, `resource_sync`, `resource_items_fts` (Section 5) | High-churn background sync writes (up to 500-item `apply_page` batches across concurrent plugins); fully re-syncable from upstream APIs. |

> **Path derivation (`[my call]`):** Derive the cache path directly from the `db: &Path` passed to `Store::open(db)`—specifically `<parent>/<stem>-cache.<ext>` (so `smithagents.db` → `smithagents-cache.db`, and tests passing `tmp/s.db` get `tmp/s-cache.db` with zero test signature churn and no cross-test collisions in shared temp directories). Expose `pub fn cache_db_path(db: &Path) -> PathBuf` and `Paths::plugin_cache_db_path(&self) -> PathBuf` for callers/tests that inspect the cache DB directly.

### 4.2 Separate Migration Directories
- State DB keeps `crates/server/migrations/` (`0001_init.sql` … `0011_scaling_indexes.sql`, plus `0012_drop_legacy_plugin_cache.sql` once cutover runs). *(If Phase 4 ships in the same release as Area 5, omit `resource_items_run` from `0011_scaling_indexes.sql` and create it directly in `migrations_cache/0001_plugin_cache_init.sql`.)*
- Cache DB gets `crates/server/migrations_cache/`:
  - `0001_plugin_cache_init.sql`: creates `resource_sync` (with `schema` and `config_epoch` columns), `resource_items`, `resource_item_values`, all plugin indexes (including Area 5's `resource_items_run`), and Section 5's `resource_items_fts` + triggers.

### 4.3 Crash-Safe `Store::reset_plugin_state` (The Only Cross-DB Write)
Currently `Store::reset_plugin_state` (`store.rs:1649-1668`) is the **single** method in the entire store that writes to both `plugin_config` (State DB) and `resource_sync` (Cache DB) in one transaction. Splitting the databases means these two writes can no longer share one SQLite transaction—so we must handle a crash between the two commits without leaving stale sync cursors behind!

**Solution: Monotonic `config_epoch` (zero 2PC, 100% crash-safe):**
1. Add `config_epoch INTEGER NOT NULL DEFAULT 0` to `plugin_config` (State DB migration) and `config_epoch INTEGER NOT NULL DEFAULT 0` to `resource_sync` (Cache DB).
2. In `Store::reset_plugin_state(id, cfg)`:
   - **Step 1 (State DB tx):** Upsert `plugin_config` with `enabled`, `settings_json`, and `config_epoch = config_epoch + 1`, returning the new `epoch`.
   - **Step 2 (Cache DB tx):** `DELETE FROM resource_sync WHERE plugin_id = ?`.
3. **Crash recovery guarantee:** If the process crashes *after* Step 1 and *before* Step 2:
   - `Store::sync_state` (or `PluginManager` startup reconciliation) compares `resource_sync.config_epoch` against `plugin_config.config_epoch` (passed in by `PluginManager` from the already-loaded `PluginConfig`).
   - Any `resource_sync` row whose `config_epoch != cfg.config_epoch` is treated as absent (`SyncState::default()`), and `apply_page` / `save_sync_state` writes the current `config_epoch`.
   - Thus a crash between Step 1 and Step 2 can **never** reuse a pre-settings-change cursor or listing!

### 4.4 Upgrade Cutover for Existing `smithagents.db` Files
When a user upgrades an existing daemon whose `smithagents.db` still contains populated `resource_items` / `resource_item_values` / `resource_sync` tables:
- **Recommended minimal cutover (`[my call]`):** Because plugin items are a re-syncable cache, state-DB migration `0012_drop_legacy_plugin_cache.sql` simply drops `resource_item_values`, `resource_items`, and `resource_sync` from `smithagents.db` (and runs `PRAGMA incremental_vacuum` / leaves free pages for reuse). On first startup after upgrade, enabled plugins start from empty `smithagents-cache.db` and re-sync automatically in the background.
- **Alternative (zero cold-start UI flicker):** Before running `0012_drop_legacy_plugin_cache.sql`, if `smithagents-cache.db` was freshly created and `smithagents.db` still has `resource_items`, copy the three tables via a one-time `ATTACH DATABASE` copy transaction, then drop the legacy tables. (Decision captured in Section 8.)

### 4.5 Security & File Permissions
Plugin cache rows can contain private GitHub issues, Jira tickets, Confluence docs, or Datadog alerts. Therefore:
- `smithagents-cache.db` (plus `-wal` and `-shm`) **must** go through `restrict_db_files` (`0600` on Unix) identically to `smithagents.db`.
- Secret-redaction tests (`crates/server/tests/secrets_api.rs`, `crates/server/tests/intents.rs`) and `Store::open` permission tests must assert `0600` on both database files and their WAL/SHM companions.

---

## 5. FTS5 Trigram Substring Search

Bundled `libsqlite3-sys` (`0.40.0`) compiles SQLite with `-DSQLITE_ENABLE_FTS5` enabled by default (`libsqlite3-sys/build.rs:177`), and SQLite ≥ 3.34 includes the built-in `trigram` tokenizer (`case_sensitive 0` by default).

### 5.1 External-Content FTS5 Table for `resource_items.title`
Because `resource_items` does not specify `WITHOUT ROWID`, it has an implicit `INTEGER` `rowid` preserved across `INSERT ... ON CONFLICT DO UPDATE`. In `migrations_cache/0001_plugin_cache_init.sql` (or a standalone migration if deployed before Section 4):

```sql
CREATE VIRTUAL TABLE resource_items_fts USING fts5(
    title,
    content = 'resource_items',
    content_rowid = 'rowid',
    tokenize = 'trigram'
);

CREATE TRIGGER resource_items_fts_ai AFTER INSERT ON resource_items BEGIN
    INSERT INTO resource_items_fts(rowid, title) VALUES (new.rowid, new.title);
END;

CREATE TRIGGER resource_items_fts_ad AFTER DELETE ON resource_items BEGIN
    INSERT INTO resource_items_fts(resource_items_fts, rowid, title)
    VALUES ('delete', old.rowid, old.title);
END;

CREATE TRIGGER resource_items_fts_au AFTER UPDATE OF title ON resource_items BEGIN
    INSERT INTO resource_items_fts(resource_items_fts, rowid, title)
    VALUES ('delete', old.rowid, old.title);
    INSERT INTO resource_items_fts(rowid, title) VALUES (new.rowid, new.title);
END;
```

**Why external-content + triggers:**
- **Zero duplicate title storage** (only trigram posting lists are stored).
- **Zero drift** across `apply_page`, `delete_with_children`, `delete_unseen`, `wipe_resource`, and rollback—SQLite maintains the FTS5 index atomically inside the same transaction.
- **No `UPDATE OF title` churn on unchanged items:** `apply_page`'s unchanged-item path only updates `run_id`, so `AFTER UPDATE OF title` does **not** fire for unchanged items!

### 5.2 Query Integration in `Store::list_items` (`store.rs:2040-2044`)
FTS5 `trigram` requires a query string of at least **3 characters** (queries of length 1–2 return zero rows from a trigram index). Handle both cases with 100% behavioral parity to existing `LIKE`:

```rust
fn fts5_literal_phrase(q: &str) -> String {
    // Wrap in double quotes and double internal quotes so FTS5 operators
    // (`AND`, `OR`, `NOT`, `*`, `-`, `:`, `^`) are treated as literal text.
    let mut out = String::with_capacity(q.len() + 2);
    out.push('"');
    for ch in q.chars() {
        if ch == '"' {
            out.push('"');
        }
        out.push(ch);
    }
    out.push('"');
    out
}
```

In `Store::list_items`:
- **When `q.chars().count() >= 3`:**
  ```sql
  AND i.rowid IN (SELECT rowid FROM resource_items_fts WHERE resource_items_fts MATCH ?)
  AND i.title LIKE ? ESCAPE '\'
  ```
  - `resource_items_fts MATCH ?` (bound to `fts5_literal_phrase(q)`) narrows the candidate set in `O(log N + K)` via the trigram index.
  - Keeping the residual `AND i.title LIKE ? ESCAPE '\'` on the small candidate set guarantees **exact backward compatibility** for edge cases (Unicode case folding differences, SQLite `LIKE` wildcard escaping, and `NUL` / punctuation edge cases) at negligible cost.
- **When `q.chars().count() < 3`:**
  - Keep existing `AND i.title LIKE ? ESCAPE '\'` unchanged.

### 5.3 Field `Contains` Search (`resource_item_values.text_fold`, Phase 4 / Optional)
`Condition::Contains(needle)` (`store.rs:1311-1315`) currently runs `f.text_fold LIKE '%...%' ESCAPE '\'`.
- **Trade-off (`[my call]`):** Indexing *every* `resource_item_values` row with FTS5 trigrams multiplies index write amplification during `apply_page` (many rows are `Enum`, `Tags`, or `Parent` references that never use `Contains`, only exact `IN`).
- **Recommendation:** Ship `resource_items_fts` (title search) first. Only add `resource_item_values_fts` if profiling shows `Condition::Contains` on large text fields exceeds 50 ms—and when added, populate it only for `FieldType::Text | FieldType::Link` rows (e.g., via a `searchable_text` column or trigger predicate `WHEN new.text_fold IS NOT NULL` restricted to filterable text fields).

---

## 6. Phased Rollout & Blast Radius

Each phase is independently shippable and verifiable so quick wins land immediately without blocking on structural migrations:

| Phase | Scope | Risk | Blast Radius |
|---|---|---|---|
| **Phase 1: WAL PRAGMA Tuning & Shutdown Hook** | `SqliteSynchronous::Normal`, `cache_size`, `temp_store = MEMORY`, `mmap_size`, `optimize_on_close(true, 400)`, `Store::close()` checkpoint. | **Very Low** | `crates/server/src/store.rs`, `crates/smithagentsd/src/main.rs` (post-Area 4; or `crates/server/src/bin/smithagentsd.rs` pre-Area 4). |
| **Phase 2: Read/Write Pool Separation** | Introduce `DbPools { writer (1), reader (4) }`; route writes to `writer`/`begin_write()` and reads to `reader`. Keep `open_in_memory()` sharing 1 conn. | **Low** | `crates/server/src/store.rs`, `crates/server/src/store/action_runs.rs` (internal pool field references only; zero public API changes). |
| **Phase 3: FTS5 Trigram Title Search** | Add `resource_items_fts` external-content table + triggers + `>= 3`-char `MATCH` pre-filter in `Store::list_items`. | **Low–Med** | New migration + `store.rs` `list_items` query builder (~30 LOC). Can ship either before or together with Phase 4. |
| **Phase 4: Plugin Cache DB Split** | Split `resource_items`, `resource_item_values`, `resource_sync`, `resource_items_fts` into `smithagents-cache.db`; add `config_epoch` for crash-safe `reset_plugin_state`; cutover migration `0012_drop_legacy_plugin_cache.sql`. | **Medium** | `crates/server/src/store.rs`, `crates/server/src/paths.rs`, `crates/server/migrations/`, `crates/server/migrations_cache/`, `crates/server/tests/plugin_store.rs` (direct SQL inspection helpers switch to `Store::cache_db_path(&db)`). |

---

## 7. Testing & Verification Plan

1. **PRAGMA & pool verification (`crates/server/src/store.rs` unit tests):**
   - On an on-disk `Store::open(&db)`, query `PRAGMA journal_mode`, `PRAGMA synchronous`, `PRAGMA temp_store`, `PRAGMA cache_size`, and `PRAGMA query_only` on writer vs. reader connections and assert expected values (`wal`, `1` (`NORMAL`), `2` (`MEMORY`), `-32000`/`-16000`, reader `query_only = 1`).
   - Verify attempting a write statement on `reader()` fails immediately with a read-only error.
   - Concurrency stress test: spawn 8 concurrent writer tasks (`apply_page` + `insert_message`) alongside 8 concurrent reader tasks (`list_items` + `list_messages`) against an on-disk store and assert **zero `SQLITE_BUSY` failures** and bounded read p99 latency.
2. **Cache DB split & crash-safety tests (`crates/server/tests/plugin_store.rs`, `crates/server/src/store.rs`):**
   - Verify `smithagents-cache.db` (and `-wal`, `-shm`) are created with `0600` mode on Unix (`restrict_db_files`).
   - Verify `reset_plugin_state` increments `config_epoch` and clears `resource_sync`; simulate a crash between Step 1 and Step 2 (leave stale `resource_sync` row with old `config_epoch` in cache DB) and assert `sync_state` ignores the stale cursor and treats the resource as fresh.
   - Upgrade test: seed a pre-split `smithagents.db` containing `resource_items` + `intents` + `messages`, open with the new `Store::open`, verify durable state is untouched, legacy cache tables are cleaned up (or migrated if copy-on-upgrade is chosen), and plugin syncs run cleanly into `smithagents-cache.db`.
   - Verify `Store::close()` truncates WAL files (`-wal` size becomes 0 bytes) without error.
3. **FTS5 trigram search tests (`crates/server/tests/plugin_store.rs`):**
   - `EXPLAIN QUERY PLAN` test asserting `list_items` with a `>= 3`-char `q` scans `resource_items_fts` (`VIRTUAL TABLE INDEX`) rather than scanning `resource_items`.
   - Equivalence tests comparing FTS5-backed `list_items` against existing expectations for:
     - 1- and 2-char queries (fallback to `LIKE`),
     - `>= 3`-char ASCII case-insensitive substring matches,
     - FTS5 metacharacters in `q` (`"`, `*`, `-`, `:`, `AND`, `OR`, `NOT`, `%`, `_`, `\`, NUL),
     - Item title updates (`UPDATE OF title`), unchanged-item `run_id` bumps (must keep finding title), `delete_with_children`, `delete_unseen`, `wipe_resource`, and rolled-back `apply_page` transactions.
   - Micro-benchmark test on 20,000 items asserting `>= 3`-char title search completes in `< 5 ms`.

---

## 8. Owner Decisions to Check (`[my call]`)

1. **`synchronous` mode (2.1 & 2.2):** `SqliteSynchronous::Normal` for both `smithagents.db` and `smithagents-cache.db` (corruption-safe in WAL, no per-commit `fsync`), vs. keeping `FULL` on `smithagents.db` and using `NORMAL` only on `smithagents-cache.db`.
2. **Reader pool size & page cache budget (2.1 & 3.2):** `4` reader connections per DB (`-16000` KiB cache each, `-32000` KiB on writer, `128 MiB` `mmap_size`), vs. smaller footprint for memory-constrained remote VMs (e.g., `2` readers, `8 MiB` cache, `64 MiB` mmap).
3. **Cache DB path location (4.1):** Sibling file `<stem>-cache.<ext>` (`~/.smithagents/smithagents-cache.db`, keeping `Store::open(&db)` single-path and test-friendly), vs. placing it under `~/.smithagents/cache/plugins.db` (alongside `Paths::wasm_cache_dir()`).
4. **Upgrade cutover from pre-split `smithagents.db` (4.4):** Drop legacy plugin cache tables on upgrade and let plugins re-sync cleanly (simplest, zero cross-DB migration code), vs. one-time `ATTACH DATABASE` copy to avoid empty lists during initial post-upgrade sync.
5. **Scope of FTS5 indexing (5.3):** Index `resource_items.title` only in Phase 3 and defer `resource_item_values.text_fold` until profiling warrants it, vs. indexing filterable `Text`/`Link` values in the same phase.
