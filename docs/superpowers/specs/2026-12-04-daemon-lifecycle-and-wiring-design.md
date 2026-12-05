# Area 4: Daemon Lifecycle, Concurrency & Service Wiring (Design)

Status: implemented (2026-12-05, remed/area-4).
Audit area: **Area 4 (P1 — High)**.
Legend: **`[decided]`** = confirmed by owner. **`[my call]`** = proposed by designer; owner should check (collected in Section 7).

---

## 1. Problem Statement & Goals

`crates/server` (~59k LOC) has strong security invariants (log redaction, `GroupKiller`, `Checkout::Untrusted`, TLS 1.3 pinning), but rapid feature growth has introduced seven architectural hazards in daemon wiring, concurrency, and shutdown:

1. **Circular late-binding setter-injection startup & leaked locks:** `smithagentsd.rs:342-395` constructs half-wired services with `Mutex<Option<...>>` / `OnceLock` / `watch::Sender<Option<...>>` slots and mutates them post-construction (`set_limits`, `set_agent_env`, `set_programs`, `programs.connect`, `secrets.connect`, `intents.set_scheduler`, `limits.set_kicker`). `PluginManager::start` spawns its scheduler before `secrets.connect(manager.view())`, forcing `secrets/provider.rs:37,210-219` to burn up to a 10 s `CONNECT_WAIT`. Module cycles link `service.rs ↔ intents.rs ↔ limits/monitor.rs`. `AgentService::hold_repos()` (`service.rs:652-654`) leaks an internal `MutexGuard<'_, ()>` directly to `FeedbackService` across async store/intent calls.
2. **Permanent background task & `EventBus` reference-cycle leak:** `ProgramService::start` (`programs.rs:276-316`) stores a strong `EventBus` inside `self.published` and spawns a detached follower holding `self.clone()` waiting for `RecvError::Closed`—which can never happen because the follower itself keeps the `broadcast::Sender` alive. `ProgramService` also has no `shutdown()` handle.
3. **Blocking synchronous I/O on Tokio workers:**
   - `TempWorktree::drop` (`feedback/repo.rs:885-908`) runs blocking `git worktree remove` (polling `thread::sleep(10ms)` for up to 30–60 s) + `remove_dir_all` directly on the Tokio worker thread on cancellation/panic.
   - `StagingDir` (`feedback/upload.rs:241-278`) runs sync `create`/`remove_dir_all` in async paths and `Drop`.
   - `SecretsService` (`secrets/mod.rs:154-157, 668-693`) holds a `std::sync::Mutex<SecretsFile>` across `SecretsFile::refresh` (opening/reading up to 1 MiB × 3 retries + `toml_edit` parse), relying on `O_NONBLOCK`—which is a **no-op on regular files**.
   - `Store::open` (`store.rs:429,442`) runs `restrict_db_files` synchronously in an `async fn`.
4. **Double-detached untracked tasks, panic re-throw & abrupt shutdown:** Mutating HTTP handlers wrap `api::detached(tokio::spawn(...))` around `IntentService` methods that spawn a *second* `intents::detached(tokio::spawn(...))`. `intents::detached` (`intents.rs:2212-2228`) calls `std::panic::resume_unwind` and `panic!("intent operation cancelled: {e}")`, violating the daemon's withheld-panic-payload invariant. Neither detached mutations, agent turns (`service.rs:1014`), nor polish jobs (`intents.rs:559`) are tracked by `IdleMonitor` or graceful shutdown (`AgentService` has no `shutdown()` method).
5. **Global `EventBus` lock & cross-agent SSE eviction:** Every streamed `TurnDelta` from every agent shares one 4,096-item `broadcast` ring behind a `std::sync::Mutex` (`events.rs:48-132`). A burst from Agent A can lag and terminate Agent B's `/v1/agents/{id}/chat` SSE stream (`api.rs:1687`).
6. **API security & consistency gaps:** Missing `Host`-header DNS-rebinding allowlist (`TODO` at `api.rs:101`), `CorsLayer::allow_origin(Any)` on loopback (`api.rs:222-235`), non-JSON error bodies on 404/405/413/WS-upgrade failures, sequential `PluginManager::{tools,catalog}` (`manager.rs:839-879`), and global `ActionsState::transitions` mutex (`actions.rs:96`).
7. **`test-util` & `tracing-log` leaking into `smithagentsd` binary (`crates/server/Cargo.toml:45-71`)** and 2.5k–4.5k LOC monolith files (`api.rs`, `git.rs`, `intents.rs`, `service.rs`).

### Goals
- Enforce a strict acyclic startup DAG with compile-time complete constructors and zero cross-service `MutexGuard` leaks.
- Fix the `ProgramService` task/`EventBus` cycle leak and eliminate all blocking sync I/O from Tokio worker threads.
- Unify background task tracking under a `TaskScope` (`TaskTracker` + `CancellationToken`) wired into `IdleMonitor` and graceful `AgentService::shutdown`.
- Isolate `TurnDelta` streams per agent, enforce loopback `Host` + CORS restrictions and consistent JSON errors, parallelize `tools`/`catalog`, replace global `actions.rs` locking with per-run locks, split `crates/smithagentsd`, and modularize server monoliths.

---

## 2. Strict Acyclic Startup DAG & Eliminating Setter-Injection Cycles

### 2.1 Breaking Every Cycle at Construction Time

1. **Pre-create scheduler channel (`queue.rs:205`):**
   - Split `Scheduler::start` into `queue::channel() -> (Kicker, SchedulerRx)` and `Scheduler::spawn(rx, intents, agents, store, bus) -> SchedulerHandle`.
   - Pass `kicker: Option<Kicker>` into `LimitsMonitor::new` and `IntentService::new` directly—deleting `IntentService::set_scheduler` and `LimitsMonitor::set_kicker`.
2. **Atomic `PluginManager` ↔ `SecretsService` wiring via `Arc::new_cyclic`:**
   - Verified: `PluginManager::prepare()` (`plugins/manager.rs:1695-1770`) only reads SQLite rows and never invokes `SecretSource`; `HostServices::new` is synchronous.
   - Refactor `PluginManager::launch` into: (a) async `prepare_stored(&store, &clock, &plugins).await?`, (b) synchronous `Arc::new_cyclic(|weak| { let view = PluginsView(weak.clone()); let secrets = make_secrets(view); ... })` constructing `SecretsService` with immutable `view: Option<PluginsView>`, and (c) async `actions::life::start(&inner).await?` + spawning `schedule::scheduler` and `actions::life::start_sweeping`.
   - Delete `watch::Sender<Option<PluginsView>>` (`secrets/mod.rs:153`), `SecretsService::connect`, `provider::connected`, and the 10 s `CONNECT_WAIT` (`secrets/provider.rs:37, 210-219`).
3. **Strict DAG construction in `crates/smithagentsd/src/main.rs`:**
   1. `store`, `bus`, `tasks = TaskScope::new()`, `(kicker, sched_rx)`
   2. `limits = LimitsMonitor::new(..., Some(kicker.clone()))`; `limits.sample_at_start().await`
   3. `(plugins, secrets) = start_plugins(...)` (wired atomically)
   4. `(program_service, program_handle) = ProgramService::start(plugins.clone(), bus.clone(), tasks.child_token())`
   5. `harness = Arc::new(Programs::new(program_service.clone()))` — deletes `OnceLock` and `Programs::connect` (`harness/programs.rs:23-38`)
   6. `repo_coord = RepoCoordinator::new(store.clone(), ...)`
   7. `service = AgentService::new(AgentServiceConfig { store, bus, harness, paths, quiet_after, limits: Some(limits), programs: Some(program_service), agent_env: Some(Arc::new(secrets)), repo_coord, tasks })` — deletes `set_limits`, `set_agent_env`, `set_programs` and all three `Mutex<Option<...>>` fields on `service::Inner`. Expose `limits` and `programs` directly on `AppState` (`api.rs:79-92`).
   8. `intents = IntentService::new(IntentServiceConfig { ..., kicker: Some(kicker), tasks })`; `intents.recover().await?`
   9. `scheduler = Scheduler::spawn(...)`, `sampler = limits.spawn_sampler()`, `feedback = FeedbackService::new(..., repo_coord, tasks)`
4. **Module-cycle cleanup:**
   - Move `AGENT_DEFAULTS_KEY` and `stored_agent_defaults` (`intents.rs:109, 2126`) onto `Store::agent_defaults(&self)`.
   - Move `panic_text` (`intents.rs:2427`) and unify `service.rs:1456` into a leaf module (`lifecycle.rs` / `panic_util.rs`).
5. **Replace `AgentService::hold_repos()` leaked `MutexGuard`:**
   - Introduce `RepoCoordinator` (owning repo mutation serialization: `add_repo`, `set_source_control`, and `with_repo_lock<F, Fut, T>(&self, f: F) -> T`), shared cleanly by `AgentService` and `FeedbackService` (`feedback/mod.rs:634, 653, 1271`) so no raw `MutexGuard<'_, ()>` ever crosses service boundaries.

---

## 3. Fixing `ProgramService` Task Leak & Tokio-Blocking Sync I/O

### 3.1 `ProgramService` Lifecycle (`crates/server/src/programs.rs:221, 276-316`)
- Add `EventBus::downgrade(&self) -> WeakEventBus` (wrapping `Weak<events::Inner>`) in `crates/server/src/events.rs`. Store `WeakEventBus` inside `ProgramService.published` instead of a strong `EventBus`, breaking the strong reference cycle immediately.
- Return `ProgramServiceHandle { cancel: CancellationToken, follower: Option<JoinHandle<()>>, startup_check: Option<JoinHandle<()>> }` from `ProgramService::start`.
- Select on `cancel.cancelled()` alongside `live.recv()` in the follower loop and during startup check; add `ProgramServiceHandle::shutdown(mut self).await` (called in daemon shutdown before `plugins.shutdown()`), with `Drop` aborting handles as a safety net.

### 3.2 Eliminating Blocking Sync I/O on Tokio Workers
1. **`TempWorktree` (`feedback/repo.rs:176-177, 265, 885-908`):**
   - Move `ensure_private_real_dir` / `canonicalize` to `spawn_blocking` / `tokio::fs::canonicalize` and `lock.exists()` to `tokio::fs::try_exists`.
   - In `TempWorktree::drop`: when `!self.removed`, extract owned fields and offload `git::remove_worktree_at_blocking` + `remove_dir_all` via `tokio::runtime::Handle::try_current()?.spawn_blocking(...)` (tracked by `TaskScope` if available), falling back to inline sync cleanup only outside an active Tokio runtime.
2. **`StagingDir` (`feedback/upload.rs:234-278, 337`; `feedback/mod.rs:1406`):**
   - Make `create`/`scratch` `async fn` via `spawn_blocking`. Add explicit `pub async fn remove(mut self)` called on normal completion/error paths; offload `Drop` fallback to `Handle::try_current().ok().map(|h| h.spawn_blocking(...))`.
3. **`SecretsFile::refresh` (`secrets/mod.rs:154-157, 668-693`; `secrets/file.rs:227-247`):**
   - Replace `std::sync::Mutex<SecretsFile>` with `Arc<tokio::sync::Mutex<SecretsFile>>`. Every caller of `with_file`/`written` is already `async fn`.
   - Acquire `lock_owned().await`, move the owned guard into `tokio::task::spawn_blocking(move || { let changed = guard.refresh(); (guard, changed) }).await`, compute result, drop guard, and publish if changed.
   - Offload `provider::info`'s sync `finder.find(...)` (`secrets/provider.rs:177`) in `SecretsService::overview()` to `spawn_blocking`.
4. **`Store::open` (`store.rs:429, 442`):**
   - Offload both `restrict_db_files` calls via `tokio::task::spawn_blocking`.

---

## 4. `TaskScope`, `IdleMonitor` & Graceful `AgentService::shutdown`

- Add `tokio-util = { version = "0.7.20", features = ["rt"] }` (already in `Cargo.lock`) for `TaskTracker` and `CancellationToken`.
- Introduce `TaskScope` (`crates/server/src/tasks.rs`):
  - `run_detached<T, E, F>(&self, fut: F) -> Result<T, DetachedError<E>>`: spawns once on `self.tracker.spawn(fut)`. On `JoinError`, logs only `panicked = err.is_panic()` with a fixed message (never payload text) and returns a typed error—fixing `intents::detached`'s `resume_unwind` and `panic!("intent operation cancelled: {e}")` (`intents.rs:2222-2225`).
  - Remove redundant `api::detached` wrappers around service methods that already detach internally (`intents.*`, `feedback.submit`/`retry`, action runs) so every HTTP mutation spawns **at most once**.
  - Spawn all background jobs (`run_turn`, `polish_job`, `close_after_turn`, `found_nothing`) on `TaskScope` with a child `CancellationToken`.
- **`IdleMonitor` (`smithagentsd.rs:450-458`):** Include `tasks.active_count()` (`tracker.len()`) so in-flight polish jobs, `close_after_turn`, and detached HTTP mutations keep the daemon alive until finished.
- **Graceful shutdown sequence (`AgentService::shutdown` + `smithagentsd`):**
  1. Stop HTTP/HTTPS listeners (`serve(...)` drains open requests within `SHUTDOWN_GRACE`).
  2. Stop periodic producers: `sampler.shutdown().await`, `scheduler.shutdown().await`, `program_handle.shutdown().await`.
  3. Cancel `TaskScope`'s `CancellationToken` (allowing active agent turns and polish jobs to stop child processes cleanly via `GroupKiller` and persist terminal states), close `TaskTracker`, and `tokio::time::timeout(SHUTDOWN_GRACE, tracker.wait()).await`.
  4. `plugins.shutdown().await`, `store.close().await`, `remove_lockfile(paths)`.

---

## 5. `TurnDelta` Isolation, API Hardening, Concurrency & Binary/Monolith Splits

### 5.1 Splitting `TurnDelta` onto Per-Agent `DeltaHub`
- Introduce `DeltaHub` (`Mutex<HashMap<AgentId, broadcast::Sender<TurnDelta>>>`, capacity `512` per agent, pruned when turn ends and `receiver_count() == 0`).
- `AgentService::drive_turn` (`service.rs:1233-1238`) publishes `TurnDelta` to `DeltaHub` instead of `EventBus`—so high-frequency token streaming never evicts the 4,096-entry control-plane `EventBus` ring or stalls `Scheduler`/`ProgramService`/GPUI snapshots.
- `ChatStream` (`api.rs:1542-1710`) selects over `DeltaHub::subscribe(agent_id)` (deltas) + `EventBus::subscribe(None)` (message fence + `Done`/`Dead` terminal events).
- `/v1/events` WebSocket (`[my call]`): keep wire-compatible by merging an ephemeral live `DeltaHub` firehose only for live WS subscribers (never stored in the replay ring or consuming control-plane `seq`), OR drop `TurnDelta` from `/v1/events` (since GPUI already ignores it at `crates/app/src/model.rs:457` and SSE `/chat` is the sole production consumer, updating 3 integration tests).

### 5.2 DNS-Rebinding `Host` Allowlist, Loopback CORS & Consistent JSON Errors
- **Loopback `Host` middleware** (outermost layer on `router()` in `crates/server/src/api.rs`): require `Host` header and verify host is `127.0.0.1`, `localhost`, or `[::1]` (case-insensitive, optional valid port); reject others with `403 {"error":"forbidden_host","message":"host header is not allowed"}`. Resolves `TODO(Plan 1 follow-up)` at `api.rs:101`.
- **Loopback CORS tightening (`api.rs:222-235`):** Replace `AllowOrigin::any()` on loopback with `AllowOrigin::predicate(is_loopback_or_app_origin)` permitting only `smithagents://app` and `http(s)://(localhost|127.0.0.1|[::1])(:port)?` (echoing matched origin + `Vary: Origin`).
- **Consistent JSON errors:** Add `.fallback(not_found)` (`404 JSON`) and `.method_not_allowed_fallback(method_not_allowed)` (`405 JSON`) inside authenticated `routes()`; wrap `Bytes`, `Path`, and `WebSocketUpgrade` extractors so `>1 MiB` returns `413 {"error":"payload_too_large",...}` and bad paths/upgrades return `400 {"error":"bad_request",...}` JSON instead of Axum plain text.

### 5.3 Parallel `tools`/`catalog` & Per-Run `actions.rs` Locking
- `PluginManager::tools()` & `catalog()` (`plugins/manager.rs:839-879`): switch sequential `for` awaits to `futures::future::join_all` (matching `list()` at `L821-829`, preserving deterministic order).
- `ActionsState::transitions` (`plugins/manager/actions.rs:96`): replace the single global `tokio::sync::Mutex<()>` with per-run `IdLocks<ActionRunId>` (matching `IntentService::reserve` / `FeedbackService::IdLocks`). Multi-run batch operations (`approve_batch`, `cancel_batch`) sort `ActionRunId`s ascending before locking to prevent deadlocks.

### 5.4 Splitting `crates/smithagentsd` Binary Package & Monolith Modules
- **Binary crate split:** Create `crates/smithagentsd` (`src/main.rs` moved from `crates/server/src/bin/smithagentsd.rs`), depending on `smithagents-server` *without* `test-util` or `tracing-log`. Remove `[[bin]]` from `crates/server/Cargo.toml`, move process tests (`daemon_process.rs`, `log_bridge_canary.rs`, `panic_line.rs`) to `crates/smithagentsd/tests/`, and update `tools/test-support/src/lib.rs:79-82` (`-p smithagentsd`). Permanently eliminates `test-util` and `tracing-log` leakage into `target/*/smithagentsd`.
- **Monolith module splits (zero public API breaks):**
  - `api.rs` → `api/{mod,error,auth,agents,intents,feedback,plugins,actions,secrets,events}.rs`
  - `git.rs` → `git/{mod,exec,repo,worktree,branch,commit,inspect}.rs`
  - `intents.rs` → `intents/{mod,error,lifecycle,execution,polish}.rs`
  - `service.rs` → `service/{mod,error,repos,agents,turn}.rs`

---

## 6. Testing & Verification Plan

1. **Startup & leak tests:** Verify `ProgramService::start` + `shutdown()` drops `EventBus` refcount to zero and exits both spawned tasks cleanly; verify `SecretsService` resolves providers immediately at startup with zero `CONNECT_WAIT`.
2. **Non-blocking Tokio assertions:** Cancel `commit_folder` mid-flight and drop `TempWorktree` on a current-thread Tokio runtime, verifying no inline blocking wait on the worker; verify `SecretsFile::refresh` executes on the blocking pool.
3. **Graceful shutdown & panic tests:** Start an active agent turn and polish job, send shutdown, assert `IdleMonitor` sees active tasks and `AgentService::shutdown` transitions in-flight agents cleanly; inject a panic inside `IntentService` and assert `TaskScope::run_detached` returns `500 internal` JSON with zero panic unwind or payload echo.
4. **Delta isolation & API security tests:** Flood 10,000 `TurnDelta`s on Agent A while Agent B streams SSE and a control-plane subscriber listens on `EventBus` — assert zero `Lagged` errors on Agent B or control plane. Test `Host: evil.example` → `403 forbidden_host`, `Origin: https://evil.example` → no `ACA-Origin`, unknown route → `404 JSON`, >1 MiB body → `413 JSON`.
5. **Binary isolation check:** `cargo test` followed by checking `crates/smithagentsd` feature graph confirms `smithagentsd` builds with neither `test-util` nor `tracing-log`.

---

## 7. Owner Decisions to Check (`[my call]`)

1. **`TurnDelta` on `/v1/events` WebSocket (5.1):** Option 1 (remove `TurnDelta` from `/v1/events` since GPUI discards it and SSE `/chat` is the sole production consumer, updating 3 integration tests) vs Option 2 (forward ephemeral live deltas over `/v1/events` outside the 4,096 replay ring).
2. **Loopback `Host` port pinning (5.2):** Allow any port on `127.0.0.1`/`localhost`/`[::1]` vs pinning strictly to the daemon's exact bound port.
3. **Monolith file splits (5.4):** Execute incrementally as each subsystem is touched (lowest merge churn) vs in a dedicated structural PR.
