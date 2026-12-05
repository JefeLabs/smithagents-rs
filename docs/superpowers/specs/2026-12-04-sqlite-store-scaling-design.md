# Area 5: SQLite Storage Engine & Query Scaling (Design)

Status: implemented (2026-12-05, remed/area-5).
Audit area: **Area 5 (P1 — High)**.
Legend: **`[decided]`** = confirmed by owner. **`[my call]`** = proposed by designer; owner should check (collected in Section 7).

---

## 1. Problem Statement & Goals

`crates/server/src/store.rs` (3,541 LOC) and `store/action_runs.rs` (2,213 LOC) pack seven unrelated persistence domains onto one `Store` struct backed by an 8-connection SQLite WAL pool (`busy_timeout = 5s`). While correctness and corruption checks are thorough, five concrete scaling defects degrade performance as usage and plugin count grow (especially with 6 upcoming integrations: Datadog, AWS, Nexus, RSS, Jira, Confluence):

1. **N+1 write-lock storm in `Store::apply_page` (`store.rs:1741-1841`):** Inside a single `BEGIN IMMEDIATE` transaction, `apply_page` loops over every item in `page.upserts` (up to 500 items), issuing per-item `SELECT` + `UPSERT` + `DELETE` + per-field `INSERT` statements—holding SQLite's single writer lock for hundreds to thousands of statements per page, even though batched `replace_many_values` (`store.rs:1423-1463`) already exists in the same file.
2. **Unbounded `run_usage` table scanned every 5 seconds (`limits/monitor.rs:60, 220-235, 308-315`; `store.rs:2311-2351`):** `LimitsMonitor` calls `usage_between` twice (day + week) every 5 seconds even when idle, fetching every individual row into Rust memory to sum with saturation. `run_usage` has no retention or pruning policy.
3. **Missing indexes, unpaginated listings & hot-path full-JSON deserialization:**
   - `agents`, `intents`, `resource_items` (`run_id`), and `feedback_submissions` (`repo_id`) lack core indexes (`0001_init.sql`, `0002_intents.sql`).
   - `queue::resolved_ids` (`queue.rs:97-105`) deserializes every historical resolved intent's full JSON blobs (`phase_json`, `seed_json`, `content_json`, `origin_json`) on every scheduler pass just to extract `IntentId`s.
   - `intents::held_folders` (`intents.rs:1232-1268`) executes 3 full-table queries (`list_repos`, `list_agents(false)`, `list_intents(Sent)`) on every scheduler pass.
   - `intents::load_messages` (`intents.rs:2137-2142`) loads up to `u32::MAX` messages (including `Tool` rows) into RAM when only a bounded `[from_seq..=to_seq]` User/Assistant slice is needed.
   - `intents_in_phase_polishing` (`store.rs:858-868`) runs an unindexed `json_extract` full-table scan.
4. **Prepared-statement cache thrashing:** Dynamic `QueryBuilder` queries in `Store::list_items` (`store.rs:2092`) and `Store::action_runs` (`store/action_runs.rs:233-235`) omit `.persistent(false)`, evicting static queries from sqlx's per-connection statement cache.
5. **Process-global mutable state & 5.7k-LOC monolith:** `store/action_runs.rs:61` stores `static WARNED_RUNS: Mutex<BTreeSet<String>>` globally across `Store` instances (unlike instance-scoped `UnreadableOrigins` at `store.rs:251`), and all 7 domains sit in one `store.rs` file.

### Goals
- Add a clean SQLite schema migration (`0011_scaling_indexes.sql`) covering all hot queries without table rewrites.
- Batch `Store::apply_page` into O(1) SQL round-trips per page (1 batch `SELECT`, 1 batch unchanged `UPDATE`, chunked multi-row `UPSERT`, and `replace_many_values`).
- Eliminate steady-state 5-second `run_usage` scans via a generation-validated cache + 30-day retention pruning (preserving local-timezone boundaries and saturating-overflow / negative-value corruption semantics).
- Add lightweight projection queries, keyset pagination on `agents`/`intents`, `.persistent(false)` on dynamic queries, instance-scoped `UnreadableRuns`, and modular `store/` domain files.

---

## 2. Schema Migration (`crates/server/migrations/0011_scaling_indexes.sql`)

Current migrations span `0001_init.sql` through `0010_agent_programs.sql`. Add `0011_scaling_indexes.sql` (bundled SQLite is >= 3.32 per `store.rs:977`, supporting partial expression indexes):

```sql
-- agents: open/all keyset listing, repo open-agent check, startup stale recovery
CREATE INDEX agents_open_created
    ON agents (created_at, id) WHERE closed_at IS NULL;
CREATE INDEX agents_created
    ON agents (created_at, id);
CREATE INDEX agents_repo_open
    ON agents (repo_id) WHERE closed_at IS NULL;
CREATE INDEX agents_active_state
    ON agents (state) WHERE state IN ('working', 'quiet');

-- intents: filtered/paginated lists, queue ordering, resolved-id lookup, polishing recovery
CREATE INDEX intents_updated
    ON intents (updated_at DESC, id);
CREATE INDEX intents_state_updated
    ON intents (state, updated_at DESC, id);
CREATE INDEX intents_repo_updated
    ON intents (repo_id, updated_at DESC, id);
CREATE INDEX intents_repo_state_updated
    ON intents (repo_id, state, updated_at DESC, id);
CREATE INDEX intents_queued
    ON intents (queued_at, id) WHERE state = 'queued';
CREATE INDEX intents_polishing
    ON intents (created_at, id) WHERE json_extract(phase_json, '$.kind') = 'polishing';

-- resource_items: index-only scan for delete_unseen sweep
CREATE INDEX resource_items_run
    ON resource_items (plugin_id, resource, run_id, item_id);

-- feedback_submissions: lookup by repo
CREATE INDEX feedback_submissions_repo
    ON feedback_submissions (repo_id, created_at DESC);

-- run_usage: covering index replacing narrow run_usage_ended_at so window sums avoid table lookups
DROP INDEX IF EXISTS run_usage_ended_at;
CREATE INDEX run_usage_ended_at_usage
    ON run_usage (
        ended_at,
        id,
        input_tokens,
        output_tokens,
        cache_creation_tokens,
        cache_read_tokens,
        cost_usd
    );
```

---

## 3. Batched `Store::apply_page` (`crates/server/src/store.rs:1741-1841`)

Reduce per-page SQL statements inside `BEGIN IMMEDIATE` from `O(N × (3 + F))` to **~5 statements** regardless of page size (up to 500 items):

1. **Pre-process in memory (before opening the transaction):**
   - Deduplicate `page.upserts` by `item.id` (last-wins) and serialize `(updated_ts, fields_json)` + compute `decl.index_values(item)` outside the write lock!
2. **Inside `BEGIN IMMEDIATE`:**
   - **1× Batch `SELECT` via `json_each(?)`:**
     ```sql
     SELECT item_id, title, url, source_updated_at, version, fields_json
     FROM resource_items
     WHERE plugin_id = ? AND resource = ?
       AND item_id IN (SELECT value FROM json_each(?))
     ```
     Load into `HashMap<String, ExistingItem>` and partition incoming items into `unchanged_ids` vs `changed` using the exact existing byte equality check (`L1770-1779`).
   - **1× Batch `UPDATE` for `unchanged_ids`** (if non-empty):
     ```sql
     UPDATE resource_items SET run_id = ?
     WHERE plugin_id = ? AND resource = ?
       AND item_id IN (SELECT value FROM json_each(?))
     ```
   - **Chunked multi-row `UPSERT` for `changed`** (if non-empty):
     Build with `QueryBuilder::<Sqlite>` chunked by `ITEM_ROWS_PER_INSERT = MAX_BOUND_VALUES / 10` (`3,276` rows/chunk, executed with **`.persistent(false)`**), `ON CONFLICT (plugin_id, resource, item_id) DO UPDATE SET ...`.
   - **Batched index values:** Call existing `replace_many_values(&mut tx, id, resource, &changed_values).await?` (`store.rs:1423-1463`, already uses `.persistent(false)` and `VALUE_ROWS_PER_INSERT = 4095`). Delete dead single-item `replace_values` (`L1391`) and `delete_values` (`L1465`).
   - **Deletes & restarts:** Keep existing batched `delete_with_children` (`L1514-1577`), batch `restart_listings` (`L1583-1601`) into a single `UPDATE ... WHERE resource IN (SELECT value FROM json_each(?))`, and update `resource_sync`.

---

## 4. `run_usage` Generation Cache & Retention Pruning

Must preserve three verified invariants: (a) **local calendar boundaries** (`limits/clock.rs:109-131` with arbitrary UTC offsets and DST), (b) **saturating `u64::MAX` sums + `StoreError::Corrupt` on negative columns** (`store.rs:3355-3391`), and (c) **direct `store.insert_run_usage(...)` visibility** in tests (`limits/tests.rs:151`).

1. **Generation-validated period cache:**
   - Add `usage_generation: Arc<AtomicU64>` to `Store` (`store.rs:416`), incremented (`fetch_add(1, Ordering::AcqRel)`) in `insert_run_usage` and `prune_run_usage_before`.
   - Add `usage_cache: Mutex<Option<CachedUsage>>` in `LimitsMonitor::Inner` storing `{ generation, day_period, week_period, day, week }`.
   - In `LimitsMonitor::status()`: compute `(day_period, week_period)` and read `store.usage_generation()`. On exact match `(gen, day_period, week_period)`, return cached `PeriodUsage` with **zero SQLite reads** (eliminating 100% of steady-state 5 s scans!). On miss (startup, midnight/Monday rollover, timezone shift, or new run inserted), query `store.usage_between(...)` (now an index-only scan via `run_usage_ended_at_usage`) and update cache.
2. **Retention pruning (`[my call]`):**
   - Add `Store::prune_run_usage_before(&self, cutoff: DateTime<Utc>) -> Result<u64, StoreError>`: `DELETE FROM run_usage WHERE ended_at < ?` (bumping `usage_generation` when `rows_affected() > 0`).
   - Run pruning at daemon startup and on local-day rollover in `LimitsMonitor` with `RUN_USAGE_RETENTION = TimeDelta::days(30)` (well past the 7-day rolling window + DST/timezone margin).

---

## 5. Lightweight Queries, Pagination, `.persistent(false)` & Repository Split

### 5.1 Targeted Projection Queries
1. **`Store::resolved_intent_ids(&self) -> Result<HashSet<IntentId>, StoreError>`:**
   - `SELECT id FROM intents WHERE state = 'resolved'` (index-only scan on `intents_state_updated`). Replaces `store.list_intents(Resolved)` in `queue::resolved_ids` (`queue.rs:97-105`), eliminating full JSON deserialization of all historical resolved intents on every scheduler pass.
2. **`Store::list_messages_range(&self, agent_id: AgentId, from_seq: Option<u64>, to_seq: Option<u64>, roles: Option<&[Role]>, limit: Option<u32>) -> Result<Vec<ChatMessage>, StoreError>`:**
   - Range seek on `UNIQUE(agent_id, seq)` filtering `role IN ('user', 'assistant')` directly in SQL. Replaces `store.list_messages(agent_id, 0, u32::MAX)` in `intents::load_messages` (`intents.rs:2137-2142`), preserving `SeedError::BadRange` validation when `from_seq > to_seq`.
3. **`Store::polishing_intent_ids(&self) -> Result<Vec<(IntentId, u8)>, StoreError>`:**
   - `SELECT id, CAST(json_extract(phase_json, '$.pass') AS INTEGER) FROM intents WHERE json_extract(phase_json, '$.kind') = 'polishing' ORDER BY created_at, id` (uses partial index `intents_polishing`). Replaces `intents_in_phase_polishing` in `IntentService::recover` (`intents.rs:1098-1111`).
4. **Lightweight folder-hold & repo-open queries:**
   - `Store::plain_repo_ids()` (`SELECT id FROM repos WHERE source_control IS NULL`) + `Store::held_plain_repo_ids()` (single `JOIN` over `intents`, `repos`, `agents` where `source_control IS NULL AND i.state = 'sent' AND a.closed_at IS NULL`), replacing 3 full-table queries in `intents::held_folders` (`intents.rs:1232-1268`).
   - `Store::has_open_agent_in_repo(repo_id)` (`SELECT EXISTS(...)` via `agents_repo_open`) and `Store::has_open_feedback_intent_in_repo(repo_id)` for `service.rs:611-635`.

### 5.2 Keyset Pagination on `agents` & `intents`
- Add `Store::list_agents_page(include_closed, after: Option<(DateTime<Utc>, AgentId)>, limit: u32)` using `(created_at, id) > (?, ?) ORDER BY created_at, id LIMIT ?` (backed by `agents_open_created` / `agents_created`).
- Add `Store::list_intents_page(filter, after: Option<(DateTime<Utc>, IntentId)>, limit: u32)` using `(updated_at < ? OR (updated_at = ? AND id > ?)) ORDER BY updated_at DESC, id LIMIT ?` (backed by `intents_*_updated`).
- Expose optional `?limit=&after=` query parameters on `GET /v1/agents` and `GET /v1/intents`, preserving full backward compatibility when omitted. `[my call]`

### 5.3 Prepared-Statement Cache Hygiene & Instance-Scoped `UnreadableRuns`
- Add `.persistent(false)` to dynamic `QueryBuilder` queries in `Store::list_items` (`store.rs:2092`) and `Store::action_runs` (`store/action_runs.rs:233-235`), matching `replace_many_values` (`store.rs:1460`).
- Replace process-global `static WARNED_RUNS: Mutex<BTreeSet<String>>` (`store/action_runs.rs:61`) with an instance-scoped `UnreadableRuns(Arc<Mutex<BTreeSet<String>>>)` field on `Store` (matching existing `UnreadableOrigins` at `store.rs:251, 418`).

### 5.4 Modularizing `Store` (`crates/server/src/store/`)
Split `crates/server/src/store.rs` into domain submodules all implementing methods on `Store` (zero call-site churn):
`store/{mod,repos,agents,messages,intents,settings,feedback,plugins,limits,action_runs}.rs`.

---

## 6. Testing & Verification Plan

1. **Query-plan assertions (`EXPLAIN QUERY PLAN` test):** Assert SQLite uses the new indexes (`USING INDEX` / `USING COVERING INDEX`, zero `SCAN TABLE`) for `list_agents`, `list_intents`, `resolved_intent_ids`, `polishing_intent_ids`, `queued_intents`, `delete_unseen`, `has_open_agent_in_repo`, and `usage_between`.
2. **Batched `apply_page` equivalence & throughput test:** Verify unchanged-item `run_id` bumps, changed-item upserts, duplicate-ID last-wins handling, index-value updates, parent-delete cascades, and `restart_listings` match existing `plugin_store.rs` semantics on a 500-item page (plus a regression test asserting statement count or sub-20ms write latency).
3. **`run_usage` cache & pruning tests:** Verify zero SQL queries on repeated `LimitsMonitor::status()` ticks when `usage_generation` is unchanged; verify cache invalidates immediately on direct `store.insert_run_usage`, local-midnight/DST rollover, and pruning; verify `prune_run_usage_before` deletes rows older than 30 days while preserving recent rows and saturating/corruption tests.
4. **Pagination & isolation tests:** Keyset pagination tests for `list_agents_page` and `list_intents_page` (including timestamp ties broken by `id`); verify two distinct `Store` instances maintain independent `UnreadableRuns` warning sets.

---

## 7. Owner Decisions to Check (`[my call]`)

1. **`run_usage` retention horizon (4):** Default 30-day pruning (`DELETE FROM run_usage WHERE ended_at < now - 30d`), vs archiving pruned rows into a daily summary table before deleting.
2. **Pagination rollout (5.2):** Keep `GET /v1/agents` and `GET /v1/intents` returning all rows when `?limit` is omitted (non-breaking), vs enforcing a default cap (e.g., `limit = 500`) for new clients.
3. **High-volume single-week usage (4):** Start with generation cache + covering index `run_usage_ended_at_usage`; add 15-minute UTC rollup buckets only if single-week turn counts exceed ~50,000 rows.
