# Area 1: Plugin FFI Soundness & Runtime Consolidation (Design)

Status: implemented (2026-12-05, remed/area-1).
Audit area: **Area 1 (P0 — Critical)**.
Legend: **`[decided]`** = confirmed by owner in review. **`[my call]`** = proposed by designer; owner should check (collected in Section 9).

---

## 1. Problem Statement & Goals

The plugin execution layer currently carries five `HostMode` variants (`Dylib`, `Wasm`, `Process`, `InProcess`, `Command`) and ~1,500 LOC of native `cdylib` FFI machinery (`stabby`, `libloading`, `crates/plugin-loader`, `crates/plugin-protocol/src/{dylib,envelope}.rs`, `crates/plugin-host/src/dylib.rs`) to serve **one** non-fixture plugin: `plugins/github`.

This creates four compounding architectural failures:

1. **Latent UB & FFI fragility:** The workspace pins `stabby = "=72.1.16"`, which has a known use-after-free concurrency bug in its process-wide vtable registry (`AtomicArcBTreeSet` in `stabby-abi`). Memory safety rests on a process-local `Mutex<()>` (`crates/plugin-protocol/src/dylib.rs:98-101`), a partial `clippy.toml` denylist (missing `Box::from`, `Box::default`, `Box::try_new`, `Dyn::from`), and a line-by-line string-grep test (`crates/plugin-protocol/tests/stabby_registry.rs`). Separately, `crates/plugin-loader/src/lib.rs` leaves `plugins.parent()` unchecked (TOCTOU window), disables trust checks silently on non-Unix (`distrust() -> None`), leaks failed `Library` handles before validation, and leaves allocations/drops outside `catch_unwind` across `extern "C"`.
2. **Permanent plugin bricking & uncancelled hostcalls:** Any 60 s timeout or crash in `DylibRuntime` sets `self.stopped = true` until `smithagentsd` restarts (`crates/plugin-host/src/dylib.rs:94-98`, `crates/server/src/plugins/manager/run.rs:560-578`). Neither `DylibRuntime` nor `LinkedRuntime` cancels an already-in-flight `call.http(request)` on timeout or dropped caller futures, leaking blocking threads and holding upstream connections open.
3. **Fake runtime stubs & runtime-mode leakage:** `CommandHost` (`workbrokr`) and `NothingToSync` (`feedback`, `claude-code`, `agy`, `codex`) implement `PluginRuntime` solely to return `CallError::Contract` if ever called, forcing `manager/run.rs` to branch on `mode == HostMode::Command` for error/log redaction and timeout rules. `HostMode::Process` is unimplemented dead code.
4. **Per-plugin serial resource bottleneck:** `Live.running: Option<Running>` (`crates/server/src/plugins/manager.rs:505`) allows at most **one** resource syncing at a time per plugin and **4** globally across all plugins—starving upcoming multi-resource plugins (`datadog`, `aws`, `nexus`, `rss`, `jira`, `confluence`).

### Goals
- Eliminate `stabby`, `libloading`, `HostMode::Dylib`, `HostMode::Process`, and every line of hand-written `unsafe` in the workspace (`unsafe_code = "forbid"` with zero exceptions). `[decided]`
- Migrate `plugins/github` to an `Origin::Builtin` WebAssembly component (`plugins/github-wasm`), preserving all built-in privileges (`gh` command checks, `gh auth token`, action planning/completion, reserved plugin ID). `[decided]`
- Replace fake `PluginRuntime` stubs (`CommandHost`, `NothingToSync`) with an explicit algebraic `PluginBackend` enum in `crates/server`. `[decided]`
- Add cooperative `CallCancel` to `CallHandle` so timeouts and dropped futures abort in-flight HTTP calls cleanly without bricking plugins, and unify Contract-2 error parity across `WasmRuntime` and `LinkedRuntime`. `[decided]`
- Enable safe per-resource concurrency within a plugin while preserving parent→child cascade restart invariants. `[decided]`

### Non-Goals
- Hardening the WASM canonical-ABI lifting limits, `Sync` response secret masking, or splitting `plugin-protocol` / adding `http_batch` & SigV4 auth (covered in **Area 2**).
- Subprocess env allowlists, `dir_mode_ok`, and `mise.rs` hardening (covered in **Area 3**).
- Out-of-process gRPC/stdio plugins (`HostMode::Process`); omitted under YAGNI and re-addable non-breakingly once `HostMode` is `#[non_exhaustive]`.

---

## 2. Target Runtime Architecture

### 2.1 Narrowed `HostMode`

In `crates/plugin-protocol/src/manifest.rs`, narrow `HostMode` to the three active models and mark it `#[non_exhaustive]`:

```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub enum HostMode {
    #[serde(rename = "wasm")]
    Wasm,
    /// Manifest-only built-in plugin whose resources and actions execute declared commands.
    #[serde(rename = "command")]
    Command,
    /// Compiled-in plugin (embedded daemon manifests and in-process Rust test harness).
    #[serde(rename = "in-process")]
    InProcess,
}
```

**Legacy manifest diagnostics (`[my call]`):** Deserialize `raw.host` as `String` in `RawManifest` and map explicitly rather than letting `serde` emit a generic variant error:
- `"dylib"` → `ManifestError::UnsupportedHost { host: "dylib", hint: "native dylib plugins were retired; build as host = \"wasm\"" }`
- `"process"` → `ManifestError::UnsupportedHost { host: "process", hint: "process plugins are not supported in this build" }`
- Anything else → `ManifestError::UnknownHost(host)`

`ManifestError::rule(&self)` returns fixed non-quoting sentences for discovery logs (`"native dylib plugins are not supported"` / `"this host mode is not supported"`), preserving the daemon's no-manifest-echoing log invariant.

### 2.2 Deletions & Workspace Cleanup

| Removed Artifact | Replacement / Notes |
|---|---|
| `crates/plugin-loader/` (entire crate) | Safe 3-line `builtin_plugins_dir()` lives directly in `crates/server/src/plugins/discovery.rs`. |
| `plugins/github-dylib/` | Replaced by `plugins/github-wasm/` (5-line `export_wasm_plugin!(GitHub)`). |
| `plugins/fixture-dylib/` | Removed; `fixture-wasm`, `fixture-wasm-fs`, and `LinkedRuntime` cover all conformance tests. |
| `crates/plugin-protocol/src/dylib.rs` & `envelope.rs` | Deleted; `dylib` Cargo feature and `stabby` optional dep removed from `plugin-protocol`. |
| `crates/plugin-protocol/tests/stabby_registry.rs` | Deleted. |
| `crates/plugin-host/src/dylib.rs` | Deleted; `stabby` and `smithagents-plugin-loader` removed from `plugin-host`. |
| `stabby` & `libloading` in root `Cargo.toml` | Deleted from `[workspace.dependencies]`. |
| 16 `stabby` `disallowed-methods` entries in `clippy.toml` | Deleted (file retained for future workspace clippy thresholds). |
| `LoadError::Dylib` in `crates/plugin-host/src/runtime.rs` | Deleted. |

**Verification invariant:** After removal, **zero** plugin or daemon crates override `unsafe_code = "forbid"` (zero workspace-wide unless the owner separately approves Area 8's optional 1-line macOS `CGWindowID` accessor in `crates/capture`).

### 2.3 `plugins/github-wasm` & `tools/plugins` Packing

1. **New crate `plugins/github-wasm`:**
   - `Cargo.toml`: `crate-type = ["cdylib"]`; `[target.'cfg(target_arch = "wasm32")'.dependencies]` on `smithagents-plugin-protocol` (`features = ["wasm-guest"]`) and `smithagents-plugin-github` (identical structure to `plugins/fixture-wasm`).
   - `src/lib.rs`:
     ```rust
     #![cfg(target_arch = "wasm32")]
     smithagents_plugin_protocol::export_wasm_plugin!(smithagents_plugin_github::GitHub);
     ```
   - `plugins/github/src/` requires **zero** logic changes: `GitHub` is already a stateless `Default` zero-sized struct (`pub struct GitHub;`) with zero platform dependencies, and `export_wasm_plugin!` already targets `world plugin-v2` (Contract 2: `sync`, `plan_action`, `complete_action`).
2. **Manifest update (`plugins/github/plugin.toml`):**
   - `host = "wasm"`
   - `entry = "smithagents_plugin_github_wasm.wasm"`
   - Keeps `contract = 2`, `[[commands]]` (`gh`), `[[secrets]]` (`from_command = { command = "gh", args = ["auth", "token"] }`), and all resources/views/tools/actions untouched.
3. **`tools/plugins/src/lib.rs` cleanup:**
   - Remove `HostMode::Dylib` branches, `LIBRARY_MODE`, `FIXTURE_DYLIB_ONLY`, and native `cdylib` build logic.
   - Pack `github` under `HostMode::Wasm` using `FILE_MODE (0o644)` for both `.wasm` and copied SVG icon files (also fixing the bug where `copy_icons` previously wrote icons with `0o755`).
   - Remote daemon bundles (`crates/client/src/remote/bundle.rs`) automatically become smaller and architecture-independent for plugins: one `.wasm` works on `macos-aarch64`, `macos-x86_64`, `linux-x86_64`, and `linux-aarch64`.

### 2.4 Discovery & `WasmEngine` Startup

- `crates/server/src/plugins/discovery.rs`:
  - `builtin_plugins_dir()` is implemented directly via `std::fs::canonicalize(std::env::current_exe().ok()?).ok()?.parent()?.join("plugins")`.
  - Remove `HostMode::Dylib` refusal branches. Enforce:
    - `HostMode::Command` → `Origin::Builtin` only.
    - `HostMode::InProcess` → refused on disk (embedded manifests only).
    - `HostMode::Wasm` → allowed for both `Origin::Builtin` and `Origin::Installed`.
  - Apply the intermediate-directory `trust()` walk (`discovery.rs:453-462`) for **both** `Origin::Builtin` and `Origin::Installed` entry files so nested subdirectories inside installed plugins are equally verified. `[my call]`
- `crates/server/src/bin/smithagentsd.rs`:
  - Keep `start_wasm_engine` fallback from disk cache → uncached in-memory `WasmEngine::new(None)`.
  - Log at `tracing::error!` with an explicit operator warning if even uncached `WasmEngine::new(None)` fails (since built-in `github` now requires it; `workbrokr`, `feedback`, and agent providers still load cleanly so the daemon remains reachable to surface `LoadFailed` in the UI). `[my call]`

---

## 3. Algebraic `PluginBackend` Model (Server)

Replace `Loaded.runtime: Arc<dyn PluginRuntime>` (and delete `CommandHost` and `NothingToSync`) with an explicit backend enum in `crates/server/src/plugins/manager.rs`:

```rust
/// How a loaded plugin executes syncs and actions.
pub enum PluginBackend {
    /// Executable plugin code (`WasmRuntime` in production; `LinkedRuntime` in Rust tests).
    Code(Arc<dyn PluginRuntime>),
    /// Manifest-only built-in plugin (`workbrokr`): resources and actions run declared commands.
    Command,
    /// Manifest-only embedded plugin (`feedback`, `claude-code`, `agy`, `codex`): no resources.
    ManifestOnly,
}
```

### Structural Effects

1. **`LoadedPlugin` & `Loaded`:**
   - `LoadedPlugin.backend: Result<PluginBackend, String>` (replaces `runtime: Result<Arc<dyn PluginRuntime>, String>`).
   - `Loaded` stores `{ backend: PluginBackend, services: Arc<HostServices> }`.
   - `discovery::load_runtime` becomes `discovery::load_backend(...) -> Result<PluginBackend, LoadError>`:
     - `HostMode::Wasm` → `Ok(PluginBackend::Code(Arc::new(WasmRuntime::load...)))`
     - `HostMode::Command` → `Ok(PluginBackend::Command)`
     - `HostMode::InProcess` → `Err(LoadError::Refused { .. })`
   - `embedded::embedded_plugins()` constructs `backend: Ok(PluginBackend::ManifestOnly)`.
   - `crates/server/src/plugins/command_host.rs` deletes `CommandHost` and retains only `COMMAND_PLUGIN_PROGRAMS` + `guard_command_plugin_lookup` (or folds them into `commands.rs`).
2. **Exhaustive Dispatch & Redaction Policy:**
   - `manager/run.rs::fetch`:
     - If `decl.command` is `Some(binding)` → run `page::command_page(...)` (regardless of whether `backend` is `Command` or a future hybrid built-in).
     - Else match `&call.loaded.backend`:
       - `PluginBackend::Code(rt)` → `rt.sync(handle, request).await`
       - `PluginBackend::Command | PluginBackend::ManifestOnly` → `End::Call(CallError::Contract { message: "this plugin has no code to sync this resource".into() })` (unreachable under valid manifests, enforced by manifest validation).
   - Replace `mode == HostMode::Command` checks in `effect(end, ...)` and `finish(...)` with an explicit `Redaction` enum derived from whether the resource is command-backed (`Redaction::CommandFixed` vs `Redaction::Standard`).
   - `actions/plan.rs` & `actions/carry.rs`:
     - Command-bound action (`decl.command.is_some()`) → `command::plan` / `command::carry`.
     - Code-bound action → match `&loaded.backend`: `PluginBackend::Code(rt)` calls `rt.plan_action` / `rt.complete_action`; `Command | ManifestOnly` returns `Planned::Failed("this plugin has no code for actions")`.
3. **`PluginRuntime` trait cleanup (`crates/plugin-host/src/runtime.rs`):**
   - `PluginRuntime` now strictly represents **executable code runtimes** (`WasmRuntime`, `LinkedRuntime`).
   - Replace `mode(&self) -> HostMode` branching for crash/timeout policy with explicit runtime capabilities if needed, or remove `stopped_by` mode branching completely (Section 4).

---

## 4. Cooperative `CallCancel`, Non-Bricking Recovery & Runtime Parity

### 4.1 `CallCancel` in `HostServices` (`crates/plugin-host/src/services.rs`)

Add a lightweight cooperative cancellation handle using `tokio::sync::watch` (zero new dependencies):

```rust
#[derive(Clone)]
pub struct CallCancel(tokio::sync::watch::Sender<bool>);

impl CallCancel {
    pub fn cancel(&self) {
        let _ = self.0.send(true);
    }
    pub fn is_cancelled(&self) -> bool {
        *self.0.borrow()
    }
}
```

- `HostServices::begin_call(purpose)` returns `(CallHandle, CallCancel)` (or `CallHandle::cancel_handle(&self) -> CallCancel` + internal `watch::Receiver<bool>` inside `Call`). `[my call: expose call.cancel() directly on CallHandle or a separate CallCancel guard so the runtime triggers cancel on drop without cloning CallHandle into the plugin]`
- Inside `Call::http(&self, req)`:
  1. Immediately check `if self.is_cancelled() { return Err(HttpError::Transport { message: CALL_CANCELLED.into() }); }` **before** counting against request budget or resolving secrets.
  2. Race secret resolution and `http::send(...)` via `tokio::select! { biased; () = self.cancelled() => Err(HttpError::Transport { message: CALL_CANCELLED.into() }), res = ... => res }`.
  3. On timeout or caller drop, dropping the runtime's `CancelOnDrop` guard immediately calls `cancel.cancel()`, aborting the in-flight `reqwest` future and unblocking any thread waiting in `handle.block_on(call.http(req))`.

### 4.2 Non-Bricking Recovery (`WasmRuntime` & `LinkedRuntime`)

| Runtime | On `CallError::Timeout` | On `CallError::Crashed` / Trap | Permanent Bricking? |
|---|---|---|---|
| **`WasmRuntime`** | Drops `Store` + instance; `CancelOnDrop` aborts any in-flight `host::http`. Epoch interruption guarantees guest unwinds cleanly. | Traps cleanly; fresh `Store` on next call. | **Never.** Backoff retries normally. |
| **`LinkedRuntime`** | `CancelOnDrop` fires `CallCancel`, immediately unblocking any HTTP-bound `spawn_blocking` thread. Tracks `abandoned: Arc<AtomicUsize>` incremented on timeout and decremented when the blocking closure exits (via a closure-side RAII guard). | `catch_unwind` catches panic and exits thread cleanly. | **Only if** `abandoned >= MAX_ABANDONED` (default `2` `[my call]`): refuses further calls with `CallError::Limit { what: "too many stuck in-process calls" }` until stuck threads unwind (self-heals automatically once they exit, instead of requiring daemon restart!). |

- **Server `stopped_by` removal (`crates/server/src/plugins/manager/run.rs:560-578`):**
  - Neither `WasmRuntime` nor `LinkedRuntime` requires permanent `Problem::Failed` ("until the daemon restarts") on a timeout or panic!
  - `CallError::Timeout` and `CallError::Crashed` transition the resource to `Next::Backoff` (recording `last_error`), keeping the plugin recoverable without daemon restarts.
  - `Problem::Failed` is retired (or retained solely if an unrecoverable runtime fault is explicitly signaled via a dedicated `CallError` variant in the future). `[my call: retire Problem::Failed on timeout/crash; verify if any UI state still expects PluginState::Failed for backward wire compatibility — keep PluginState::Failed variant in crates/core::plugin for wire compat, just stop permanently latching it on recoverable WASM/Linked timeouts]`

### 4.3 `WasmRuntime` vs `LinkedRuntime` Parity

- **Contract-2 missing-action error:** Change `Plugin::plan_action` and `Plugin::complete_action` default behavior in `LinkedRuntime`: if the plugin returns `Err(PluginError::Other { message })` where `message == NO_ACTIONS`—or better, add `fn supports_actions(&self) -> bool { false }` on `Plugin` (default `false`, overridden to `true` by plugins implementing actions) or a distinct `PluginError::UnsupportedAction` / `LinkedRuntime::with_actions(bool)`—so `LinkedRuntime` returns `CallError::Contract { message: NO_ACTIONS }` identically to `WasmRuntime`.
  - **Recommended minimal design (`[my call]`):** Add `fn supports_actions(&self) -> bool { false }` to `Plugin` (implemented as `true` on `GitHub` and action-capable test fixtures). `LinkedRuntime::plan_action` / `complete_action` checks `!self.plugin.supports_actions()` and returns `Err(no_actions())` (`CallError::Contract`), matching `WasmRuntime` identically without changing `PluginError` wire serialization.
- **`Sync` error normalization:** `WasmRuntime` already maps `Refused`/`Conflict` in `sync()` to `Other` (due to contract-1 WIT compatibility), and `manager/run.rs:547` already treats `Refused`/`Conflict` from `sync()` identically to `Other` (`Next::Backoff`). Document this explicitly in `Plugin::sync` rustdoc so both runtimes have identical observable scheduler behavior.

---

## 5. Safe Per-Resource Concurrency

### 5.1 State Model Change (`crates/server/src/plugins/manager.rs`)

Move running state from plugin-wide `Live.running: Option<Running>` onto each `ResourceLive`:

```rust
struct Live {
    enabled: bool,
    settings: Value,
    settings_error: Option<String>,
    problem: Option<Problem>,
    /// Bumped on settings change or re-enable.
    generation: u64,
    /// In manifest order.
    resources: Vec<ResourceLive>,
    command_checks: commands::CommandChecks,
}

struct ResourceLive {
    kind: String,
    interval: Duration,
    sync: SyncState,
    due: Instant,
    forced: bool,
    /// Token of this resource's active run, if syncing right now.
    running: Option<u64>,
    /// Bumped whenever a parent-resource delete cascades a restart onto this resource.
    listing_generation: u64,
}
```

### 5.2 Concurrency Limits (`ManagerConfig`)

- `max_concurrent: usize` default raised from **`4` → `8`**. `[my call]`
- Add `max_concurrent_per_plugin: usize` default **`2`** (clamped to `>= 1`). `[my call]`
- `schedule::pass` loops over plugins and can launch multiple due resources per plugin while `live.running_count() < inner.max_concurrent_per_plugin`, prioritizing `forced` resources first, then earliest `due`, then manifest order.
- `status.rs`: sets `ResourceStatus.syncing = r.running.is_some()` (zero wire-schema change—`ResourceStatus.syncing` is already per-resource!).
- `sync_now(plugin, resource)`: returns `ManagerError::Busy` only if *that specific resource* has `r.running.is_some()`, allowing the user to manually trigger `pulls` even while `issues` is syncing.

### 5.3 Preserving Parent→Child Cascade Restart Safety

Previously, the 1-resource-per-plugin rule prevented a concurrent child resource (`issue`, `pull_request`, `branch`) from committing a stale page after its parent resource (`repository`) deleted a parent record and cascaded `restart()` (`run.rs:381-387`).

Under per-resource concurrency, `listing_generation` guarantees the exact same invariant lock-free during network I/O and serialized at commit:

1. `run::ready` captures `resource_listing_gen = resource.listing_generation` alongside plugin `generation`.
2. When `store_page` or `sweep` runs for a parent resource (under `let _writes = plugin.sync_writes.lock().await;`), `restart(inner, &mut live, &applied.restarted, at)` resets each restarted child resource's `sync.cursor = None`, `sync.listing_id = None`, `sync.listing_from_start = true`, `due = now`, **and increments `r.listing_generation += 1`**.
3. Before any resource calls `inner.store.apply_page(...)` or `delete_unseen(...)` inside `store_page` / `sweep` (already holding `plugin.sync_writes`), it checks:
   - `if live.resource(kind).is_some_and(|r| r.listing_generation != call.listing_generation)` → **do not write**; return `End::Interrupted`!
4. `finish()` treats `End::Interrupted` with `Next::Unchanged`, leaving the restarted child resource due immediately (`due = now`) so the scheduler starts a fresh listing from cursor `None` on the next tick.

**Why this is airtight:** Both the parent's `apply_page` + `restart()` and the child's generation check + `apply_page` execute under the same `plugin.sync_writes: tokio::sync::Mutex<()>`. No interleaving can persist a pre-cascade child page or overwrite a reset cursor.

---

## 6. Error Handling & Edge Cases

- **Concurrent `NeedsAuth` / `NeedsSetup` from parallel resources of the same plugin:**
  - If two resources of `github` run concurrently and Resource A fails with `PluginError::Auth`, Resource A sets `live.problem = Some(Problem::NeedsAuth { .. })` and calls `inner.secrets.forget(&plugin.manifest.id)`.
  - Resource B's in-flight page (started under the same `generation`) finishes cleanly or also sees `Auth`; `finish()` checks `live.generation == progress.generation` as today, and `schedule::pass` won't launch any further non-forced resources while `held(&live)` is true.
- **Settings update / disable during concurrent runs:**
  - Bumps plugin `live.generation += 1`. Every in-flight resource run checks `interrupted(inner, plugin, call.generation)` between pages and exits cleanly as `End::Interrupted`.
- **Single-page `WasmRuntime` cancellation on disable/shutdown (`[my call]`):**
  - Keep existing behavior ("disabling, new settings, and shutdown take effect between pages" — preserving the `renewal` test contract), while ensuring `CallCancel` fires on `call_timeout` and on any dropped future (including hard shutdown after `SHUTDOWN_GRACE`).
- **Stale `host = "dylib"` plugins left on disk from an older bundle/install:**
  - Rejected during `discover()` with a clear one-line message (`plugin.toml is not valid: native dylib plugins are not supported`), visible in daemon logs and `Rejected` list without crashing startup.

---

## 7. Migration & Blast Radius

| Crate / Path | Change Summary |
|---|---|
| `Cargo.toml`, `clippy.toml` | Remove `stabby`, `libloading`, and 16 stabby disallowed-methods entries. |
| `crates/plugin-loader` | Delete crate from workspace. |
| `plugins/github-dylib`, `plugins/fixture-dylib` | Delete crates from workspace. |
| `plugins/github-wasm` | Add 5-line `wasm32-wasip2` wrapper crate; update `plugins/github/plugin.toml`. |
| `crates/plugin-protocol` | Remove `dylib.rs`, `envelope.rs`, `stabby_registry.rs`, `dylib` feature; narrow `HostMode` (`#[non_exhaustive]`); add `Plugin::supports_actions()`. |
| `crates/plugin-host` | Remove `dylib.rs`, `LoadError::Dylib`; add `CallCancel` to `services.rs`; wire `CallCancel` + `abandoned` circuit breaker + `supports_actions()` into `linked.rs` and `wasm.rs`. |
| `crates/server` | Move `builtin_plugins_dir()` to `discovery.rs`; replace `CommandHost`/`NothingToSync` with `PluginBackend`; remove permanent timeout/crash bricking; add per-resource `running` + `listing_generation` + `max_concurrent_per_plugin`. |
| `tools/plugins` | Switch `github` spec to `HostMode::Wasm`; remove `Dylib` build/pack paths and `LIBRARY_MODE`. |

---

## 8. Testing & Verification Plan

1. **Workspace soundness & build gates:**
   - `cargo fmt --check`, `cargo clippy --workspace --all-targets`, and `cargo check --target wasm32-wasip2 -p smithagents-plugin-github-wasm -p smithagents-plugin-fixture-wasm`.
   - Assert zero `unsafe_code` overrides remain in any `Cargo.toml` across the workspace.
2. **Legacy manifest rejection tests (`plugin-protocol`, `server/tests/plugin_discovery.rs`):**
   - Parsing `host = "dylib"` and `host = "process"` yields explicit `ManifestError::UnsupportedHost` with fixed non-quoting `rule()`.
   - Discovery cleanly rejects stale `host = "dylib"` directories without blocking other plugins.
3. **`github-wasm` end-to-end conformance (`crates/server/tests/plugin_e2e.rs`, `plugin_actions.rs`):**
   - Pack `github` via `tools/plugins`, discover as `Origin::Builtin` + `HostMode::Wasm`, verify `gh` command/secret resolution, sync all 4 resources (`repository`, `branch`, `issue`, `pull_request`), and run both Contract-2 actions (`comment`, `set_state`).
4. **Cooperative cancellation & non-bricking recovery (`crates/plugin-host/tests/`, `crates/server/tests/plugin_manager.rs`):**
   - `WasmRuntime` timeout & panic/trap: assert in-flight mock HTTP server sees connection abort immediately, next scheduled sync succeeds (plugin is **not** permanently `Failed`).
   - `LinkedRuntime` timeout on slow HTTP: assert `CallCancel` immediately unblocks `block_on(call.http(...))`, thread exits, `abandoned` returns to `0`, and next call succeeds.
   - `LinkedRuntime` CPU-spin ignoring cancellation: assert circuit breaker trips at `MAX_ABANDONED` and recovers once threads finish.
   - Verify `WasmRuntime` and `LinkedRuntime` both return `CallError::Contract { message: NO_ACTIONS }` for Contract-1 plugins on `plan_action` / `complete_action`.
5. **Per-resource concurrency & cascade safety (`crates/server/tests/plugin_manager.rs`):**
   - Two independent resources of one plugin run concurrently up to `max_concurrent_per_plugin` (verified with a barrier inside a test plugin).
   - `sync_now` on resource B succeeds while resource A is running, and returns `Busy` only for resource A.
   - Parent-delete cascade race test: hold child resource mid-fetch behind a barrier, run parent resource delete triggering `restart()`, release child fetch, and verify child's stale page is discarded (`End::Interrupted`), cursor stays `None`, and the subsequent child sync runs cleanly from scratch.

---

## 9. Owner Decisions to Check (`[my call]`)

1. **Legacy manifest errors (2.1):** Explicit `UnsupportedHost` variant guiding `"dylib" -> "wasm"` (vs generic unknown-host error).
2. **Installed plugin subdirectory trust walk (2.4):** Extending the intermediate-directory `trust()` check from `Origin::Builtin` to all discovered entry files.
3. **`WasmEngine` total-failure startup behavior (2.4):** Log error and keep daemon alive (with WASM plugins showing `LoadFailed`) vs hard-failing daemon startup.
4. **Retiring permanent `Problem::Failed` on timeout/crash (4.2):** Keep `PluginState::Failed` in `crates/core` for wire compatibility, but stop latching permanent restart-required failures on WASM/Linked timeouts or panics.
5. **Default concurrency limits (5.2):** `max_concurrent = 8` (up from `4`), `max_concurrent_per_plugin = 2` (up from `1`), and `LinkedRuntime` `MAX_ABANDONED = 2`.
