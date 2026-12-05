# SmithAgents Architectural Remediation Index

Status: in progress (remed/integration).

This index maps every weak point, soundness/security risk, and bad practice identified in the 2026-12-04 workspace architectural audit into **9 core remediation specs** plus **2 complementary enhancement specs** under `docs/superpowers/specs/`. Each spec is self-contained and ready for its own **review → implementation plan → execution** cycle.

---

## Core Remediation Specs (Areas 1–9)

| Area | Priority | Design Spec | Primary Crates | Dependencies |
|---|---|---|---|---|
| **1** | **P0 (Critical)** | [Plugin FFI Soundness & Runtime Consolidation](2026-12-04-plugin-ffi-and-runtimes-design.md) | `plugin-protocol`, `plugin-loader` (deleted), `plugin-host`, `server/plugins`, `plugins/*`, `tools/plugins` | None |
| **2** | **P0 (Critical)** | [WASM Sandbox Hardening & Protocol Evolvability](2026-12-04-plugin-sandbox-and-protocol-design.md) | `plugin-sdk` (new), `plugin-protocol`, `plugin-host`, `tools/plugins` | Soft: Area 1 (`Dylib` removed) |
| **3** | **P1 (High)** | [Subprocess Hygiene, Command Runner & Secret Isolation](2026-12-04-subprocess-and-command-security-design.md) | `plugin-host`, `server/harness`, `server/secrets`, `server/service` | None |
| **4** | **P1 (High)** | [Daemon Lifecycle, Concurrency & Service Wiring](2026-12-04-daemon-lifecycle-and-wiring-design.md) | `server`, `smithagentsd` (split binary crate) | None |
| **5** | **P1 (High)** | [SQLite Storage Engine & Query Scaling](2026-12-04-sqlite-store-scaling-design.md) | `server/store`, `server/migrations`, `server/limits`, `server/queue` | None |
| **6** | **P1 (High)** | [Client Transport, Relay & Local Daemon Discovery](2026-12-04-client-transport-and-ensure-design.md) | `client`, `app/link`, `core` | None |
| **7** | **P2 (High-Med)** | [Remote SSH Control Plane & `scripts.rs` Redesign](2026-12-04-remote-ssh-control-plane-design.md) | `client/remote`, `tools/fake-ssh`, `smithagentsd` | Soft: Area 4 (`crates/smithagentsd`), Area 6 (transport/errors) |
| **8** | **P1 (High)** | [Desktop Shell Responsiveness, State Architecture & Portability](2026-12-04-desktop-shell-architecture-design.md) | `app`, `capture`, `theme`, `host-desktop` | None |
| **9** | **P1–P2 (Plan 0 Gate)** | [WebView Embedder Readiness & `web/` ↔ Daemon Contract](2026-12-04-webview-and-web-contract-design.md) | `center-host`, `app/{engine,tabs}`, `web/`, `server/api`, `core`, `tools/contractgen` (new) | Soft: Area 4 (CORS/`Host`), Area 8 (`Shell` overlay ownership) |

## Complementary Enhancement Specs (Extensions)

| ID | Focus | Design Spec | Primary Crates | Builds On |
|---|---|---|---|---|
| **E1** | **Transport Throughput** | [HTTP/2 Multiplexing & Remote Response Compression](2026-12-04-http2-and-remote-compression-design.md) | `plugin-host`, `server/tls`, `server/api`, `client` | Areas 1, 2, 6, 9 |
| **E2** | **SQLite Engine & Search** | [SQLite Engine Tuning, Read/Write Pool Isolation, Plugin Cache Split & FTS5 Search](2026-12-04-sqlite-throughput-and-cache-isolation-design.md) | `server/store`, `server/migrations_cache`, `smithagentsd` | Areas 1, 4, 5 |

---

## Cross-Cutting Pre-Work (Workspace Guardrail)

**Status:** Implemented (`remed/prework` merged into `remed/integration`; `unwrap_used`/`expect_used`/`cast_possible_wrap`/`missing_errors_doc`/`too_many_lines`/`cognitive_complexity` at `"warn"` in `Cargo.toml`, with `allow-unwrap-in-tests` / `allow-expect-in-tests` in `clippy.toml`).

Before (or alongside) Wave 1, add a curated `[workspace.lints.clippy]` baseline to root `Cargo.toml` (e.g., denying `unwrap_used` / `expect_used` in production targets, warning on `cast_possible_wrap`, `missing_errors_doc`, `too_many_lines`, and `cognitive_complexity`) so newly refactored modules inherit strict static guardrails automatically.

---

## Execution Dependency Graph

Solid arrows (`-->`) mark ordering or heavy file-overlap dependencies; dashed arrows (`-.->`) mark soft recommendations.

```mermaid
flowchart LR
    Pre["Pre-work: workspace.lints.clippy"]

    A1["Area 1: Plugin FFI & Runtimes"]
    A4["Area 4: Daemon Lifecycle & Wiring"]
    A5["Area 5: SQLite Store Scaling"]
    A6["Area 6: Client Transport & Ensure"]
    A8["Area 8: Desktop Shell Architecture"]

    A2["Area 2: WASM Sandbox & SDK (+ E1 Ph1)"]
    A3["Area 3: Subprocess & Secret Hygiene"]
    A7["Area 7: Remote SSH Control Plane"]
    E2["E2: SQLite Pools, Cache DB & FTS5"]

    A9["Area 9: WebView & Web Contract"]
    E1P2["E1 Ph2: Daemon-Client Compression"]
    E1P3["E1 Ph3: Remote TLS h2 ALPN"]

    Pre -.-> A1
    Pre -.-> A4
    Pre -.-> A5
    Pre -.-> A6
    Pre -.-> A8

    A1 --> A2
    A4 -.-> A3
    A4 --> A7
    A6 --> A7
    A4 --> E2
    A5 --> E2

    A4 --> A9
    A6 --> A9
    A8 --> A9
    A2 --> E1P2
    A6 --> E1P2
    E1P2 --> E1P3
```

---

## Sequenced Execution Waves & Parallel Tracks

### Wave 1 — Foundation, Soundness & Disjoint Refactors (Up to 5 Parallel Tracks)

| Track | Spec | Primary Crate Surface | Summary of Deliverables |
|---|---|---|---|
| **Track 1** | **Area 1** *(Completed 2026-12-05, `remed/area-1`)* | `plugin-protocol`, `plugin-loader` (deleted), `plugin-host`, `server/plugins`, `plugins/*`, `tools/plugins` | Retires `stabby` vtable UAF, `plugin-loader` FFI/TOCTOU, permanent plugin timeout bricking, and fake `PluginRuntime` stubs; migrates `github` to built-in WASM and enables safe per-resource concurrency. |
| **Track 2** | **Area 4** *(Completed 2026-12-05, `remed/area-4`)* | `server` (wiring, `api`, `service`, `worktree`), `smithagentsd` (new binary crate) | Fixes `ProgramService` permanent task/`EventBus` cycle leak, Tokio-blocking sync I/O (`TempWorktree`, `SecretsFile::refresh`), circular setter-injection startup, `test-util` leaking into `smithagentsd`, cross-agent SSE `TurnDelta` eviction, and loopback DNS-rebinding `Host` / CORS gaps. |
| **Track 3** | **Area 6** *(Completed 2026-12-05, `remed/area-6`)* | `client` (non-remote), `app/link`, `core` (wire DTOs) | Fixes `Relay::pipe()` half-close truncation, `ensure.rs` lockfile self-DoS TOCTOU & `EPERM` bearer-token leak, bracketed IPv6 TLS pinning, `ClientError` transport leakage, and `DaemonLink` WS head-of-line blocking. |
| **Track 4** | **Area 8** *(Completed 2026-12-05, `remed/area-8`)* | `app`, `capture`, `theme`, `host-desktop` | Moves `atomic_file` `fsync` and `DaemonLink`/`RemoteRunner` `thread::join()` off the GPUI UI thread, slices `ShellState` into 7 narrow domain entities, decomposes `SettingsPane`, introduces shared `CommandSlot` (fixing `RunSheet`'s strong-entity leak), bounds `RemoteRunner` channels, and fixes cross-platform compilation, capture window-ID matching, and build-time theme validation. |
| **Track 5** *(optional in Wave 1)* | **Area 5** *(Completed 2026-12-05, `remed/area-5`)* | `server/store`, `server/migrations`, `server/limits`, `server/queue` | Adds `0011_scaling_indexes.sql`, batches `Store::apply_page`, adds `run_usage` generation caching + 30-day pruning, lightweight projection queries & keyset pagination, `.persistent(false)` & instance-scoped `UnreadableRuns`. *(Can also defer to Wave 2 if team bandwidth is capped at 4 tracks.)* |

### Wave 2 — Sandbox Hardening, Security, Remote Control Plane & SQLite Throughput (Up to 4 Parallel Tracks)

Each track can start immediately once its upstream Wave 1 dependency merges—no need to wait for unrelated Wave 1 tracks.

| Track | Spec | Unlocks After | Primary Crate Surface | Summary of Deliverables |
|---|---|---|---|---|
| **Track 1** | **Area 2 + E1 Phase 1** *(Completed 2026-12-05, `remed/area-2`)* | Area 1 | `plugin-sdk` (new), `plugin-protocol`, `plugin-host`, `tools/plugins` | Closes WASM canonical-ABI OOM lifting (`set_hostcall_fuel` + Contract 3 flat `list<u8>`), Cranelift compile bombs, unchecked `cache_dir`, and unmasked `Sync` HTTP responses; introduces `crates/plugin-sdk`, forward-compatible manifests, extension points for upcoming `datadog`/`aws`/`nexus`/`rss`/`jira`/`confluence` plugins, and outbound `plugin-host` HTTP/2 pooling (**E1 Phase 1**). |
| **Track 2** | **Area 3** *(Phase A Completed 2026-12-05, `remed/area-3`; Phase B pending Area 2)* | Soft: Area 4 *(coordinate `plugin-host` with Track 1)* | `server/harness`, `server/secrets`, `server/service`, `plugin-host` | Replaces ambient env inheritance with an explicit allowlist, closes `dir_mode_ok` `0o775` & symlink/ancestor loopholes, isolates `mise` config/SSRF redirects, bounds `harness/run.rs` stdout/lines, upgrades `Masker` to $O(N)$ Aho-Corasick, and restores `PANIC_MESSAGE_WITHHELD` in `service.rs`. |
| **Track 3** | **Area 7** *(Completed 2026-12-05, `remed/area-7`)* | Areas 4 & 6 | `client/remote`, `tools/fake-ssh`, `smithagentsd` | Replaces the 7,257-LOC macro-shell DSL in `scripts.rs` with `smithagentsd` subcommands + clean `sh -s --` `.sh` scripts, fixes empty `$HOME` → `/.smithagents` and `ControlPersist` killing, adds per-call random sentinels, full-tail stderr classification, non-retryable auth/host-key errors, remote concurrency locks, and `fake-ssh` parity. |
| **Track 4** | **E2** *(Phases 1–4 Completed 2026-12-05, `remed/e2`)* | Areas 4 & 5 | `server/store`, `server/migrations_cache`, `smithagentsd` | Layers WAL PRAGMA tuning, `DbPools` read/write separation, `smithagents-cache.db` isolation (`restrict_db_files` via `spawn_blocking` + `Store::close()`), and FTS5 trigram title search on top of Area 5. *(If Area 5 was deferred from Wave 1, run Area 5 here and move E2 to Wave 3.)* |

### Wave 3 — Plan 0 CEF Gate & Transport Enhancements (Up to 3 Parallel Tracks)

| Track | Spec | Unlocks After | Primary Crate Surface | Summary of Deliverables |
|---|---|---|---|---|
| **Track 1** | **Area 9** *(Completed 2026-12-05, `remed/area-9`)* | Areas 4, 6 & 8 | `center-host`, `app/{engine,tabs,shell}`, `web/`, `server/api`, `core`, `tools/contractgen` | Adds reference-counted `OcclusionGuard`s and reentrancy-safe `EngineInner` dispatch for Plan 0 CEF, adds `GET /v1/agents/{id}` + incremental `after=<lastSeq>` + host-pushed events + `tools/contractgen` TS codegen, removes raw bearer tokens from `window.__SMITH_HOST__`, aligns `Markdown.tsx` URL validation, removes `roxmltree` from `crates/core`, and adds `WIRE_SCHEMA_HASH` to prevent silent `PROTOCOL` merge collisions. |
| **Track 2** | **E1 Phase 2 → Phase 3** *(Phases 1–2 Completed 2026-12-05, `remed/area-2` + `remed/e1-ph2`; Phase 3 deferred pending WAN profiling)* | Area 2 & Area 6 | `server/api`, `server/tls`, `client`, `plugin-host` | **Phase 2:** adds `gzip`/`zstd` daemon↔client response compression plus the `.no_gzip().no_zstd()` feature-unification guard in `plugin-host`. **Phase 3 (after remote profiling):** adds remote TLS 1.3 `h2` ALPN + `H2AuthGate` reusing Area 6's cached `Arc<rustls::ClientConfig>` in `pin.rs`. |
| **Track 3** *(if split)* | **E2 Phases 3–4** *(Completed with Wave 2 Track 4, `remed/e2`)* | E2 Phases 1–2 | `server/store`, `server/migrations_cache`, `smithagentsd` | Ships `smithagents-cache.db` split and FTS5 trigram title search if E2 is delivered incrementally across Waves 2 and 3. |

---

## Merge-Conflict Boundaries (Do Not Run Simultaneously)

Running these pairs concurrently on separate branches will produce heavy textual or semantic merge conflicts on the same files:

| Pair | Contested Files / Surfaces | Recommended Sequencing |
|---|---|---|
| **Area 1 & Area 2** | `crates/plugin-protocol/src/manifest.rs`, `crates/plugin-host/src/{services,wasm}.rs`, `tools/plugins` | Merge Area 1 before branching Area 2. |
| **Area 2 & E1 Phase 1** | `crates/plugin-host/src/http.rs` | Fold E1 Phase 1 into Area 2's branch, or land Area 2 first. |
| **Area 2 & Area 3** *(partial)* | `crates/plugin-host/src/{http,mise}.rs` | Run Area 3's `server/{harness,secrets,service}` work freely in parallel; land `plugin-host` edits sequentially with Area 2. |
| **Area 4 & Area 7** | `crates/smithagentsd` (new binary crate) | Land Area 4's `crates/smithagentsd` extraction before Area 7 adds remote subcommands. |
| **Area 5 & E2** | `crates/server/src/store/`, `crates/server/migrations/` | Merge Area 5 (`0011_scaling_indexes.sql`, batched `apply_page`, query projections) before E2 (`DbPools`, `smithagents-cache.db`, FTS5). |
| **Area 8 & Area 9** | `crates/app/src/{shell,app_root}.rs` | Merge Area 8's `ShellState` slicing before Area 9 adds `OcclusionGuard` and `EngineInner` reentrancy fixes. |

### Small Cross-Track Touchpoints (Safe in Parallel, Easy Rebase)

- **`crates/app/src/link.rs` (Area 6 & Area 8):** Area 6 modifies `forward()` (non-blocking WS framing) while Area 8 modifies `stop_and_join()` (background thread teardown). Orthogonal functions; rebasing is trivial.
- **`crates/server/src/lib.rs` (Area 4 & Area 5):** Area 4 rewires daemon service construction while Area 5 updates `Store` / `UnreadableRuns` initialization. Minor rebase if Wave 1 Tracks 2 and 5 run concurrently.
- **Root `Cargo.toml` (Multiple Tracks):** Workspace dependencies (`tokio-util`, `aho-corasick`, `wasmparser`, `hmac`, `tower-http` compression features, `[workspace.lints.clippy]`) touch the same `[workspace.dependencies]` table. Keep entries alphabetically sorted to avoid unnecessary conflicts.

---

## Fast-Track Critical Paths by Goal

If prioritizing a single product milestone over full-workspace breadth:

1. **Unblock the 6 upcoming plugins (`datadog`, `aws`, `nexus`, `rss`, `jira`, `confluence`):**
   - **Lane A (Plugin Runtime & SDK):** `Area 1 → Area 2 (+ E1 Phase 1)`
   - **Lane B (Sync Write & Query Scaling):** `Area 5 → E2 Phases 1–2` *(plus E2 Phase 3 `smithagents-cache.db` split for high-churn feed/log polling)*
   - Both lanes run in parallel and touch zero overlapping files.
2. **Unblock Plan 0 CEF Desktop Embedding:**
   - **Primary Path:** `Area 8 → Area 9`
   - **Supporting Tracks (run alongside Area 8 so both land before Area 9):** `Area 4` (loopback `Host`/CORS) and `Area 6` (shared `crates/core` wire DTOs + non-blocking `DaemonLink`).

---

## Delegation & Integration Protocol

Hand this index to a team lead (or agent coordinator) to run parallel tracks cleanly without stalls or merge collisions.

### 1. Pre-Flight Checklist (Before Cutting Wave 1 Branches)

1. **Select target scope:** Confirm whether to run **Full Remediation (Waves 1–3)**, **Fast-Track 1 (6 Upcoming Plugins)**, or **Fast-Track 2 (Plan 0 CEF)**.
2. **Resolve decision authority on `[my call]` items:** Confirm whether track leads may proceed with the proposed `[my call]` defaults in the checklist below, or list any specific overrides/holds before delegating.
3. **Land Pre-Work on `main` first:** Merge the `[workspace.lints.clippy]` baseline PR in root `Cargo.toml` before branching Wave 1 so every parallel track inherits identical static guardrails from day one.

### 2. Isolation & Parallel Dispatch Rules

- **One worktree & branch per track:** Run every active track in its own isolated git worktree (`remed/area-1`, `remed/area-4`, `remed/area-6`, `remed/area-8`, `remed/area-5`, `remed/e1-ph2`, `remed/e2`, etc.). Never run two tracks inside the same working directory.
- **Respect merge-conflict boundaries:** Never launch a pair from **Merge-Conflict Boundaries** simultaneously on separate branches. Either sequence merges or intentionally fold `Area 2 + E1 Phase 1` onto one branch.
- **Rolling wave unlocks:** Downstream Wave 2 / Wave 3 tracks may branch from updated `main` the moment their own upstream dependencies merge—do not hold up ready tracks waiting for unrelated Wave 1 PRs.
- **Respect crate ownership:** Each worker stays strictly inside its track's `Primary Crate Surface`. If a track needs a shared-crate change owned by a sibling track (e.g., `crates/core` DTOs in Area 6 or `crates/smithagentsd` extraction in Area 4), coordinate through the team lead rather than duplicating edits.

### 3. Per-Track Execution Lifecycle

1. **Design → Implementation Plan:** Each spec is an architectural design document, not a line-by-line task script. Before modifying code, the track owner writes a short implementation plan breaking the spec into reviewable commits and enumerating affected test suites.
2. **Implement & Test in Isolation:** Build and verify inside the track's worktree against the spec's testing section.
3. **Rebase & Verify Before Merge (Required Merge Gate):** Every track PR must pass all of the following on a clean rebase onto latest `main`:
   - `cargo fmt --check`
   - `cargo clippy --workspace --all-targets`
   - `cargo test --workspace`
   - Track-specific gates where applicable:
     - **Areas 1 & 2:** WASM plugin build via `tools/plugins` + plugin integration tests.
     - **Area 7:** `tools/fake-ssh` remote integration suite.
     - **Area 8:** Cross-platform `cargo check` for Linux/Windows cfg paths (where toolchains are installed) + macOS desktop build.
     - **Area 9:** `web/` TypeScript typecheck/build + `tools/contractgen --check` drift gate.
4. **Bookkeeping on Merge:** Flip the merged spec's header from `Status: draft for review` to `Status: implemented` (or note completed phases for **E1**/**E2**) and mark the track complete in this index.

### 4. Consolidated `[my call]` Owner Decisions Checklist

Approve all proposed defaults as a batch before Wave 1, or mark specific overrides below (details live in each spec's final `Owner Decisions to Check` section):

| Spec | Proposed Defaults (`[my call]`) — Check or Override Before Execution |
|---|---|
| **Area 1** | Explicit `UnsupportedHost` error for legacy `"dylib"`; apply subdirectory `trust()` walk to installed plugins; keep daemon alive if `WasmEngine` fails (`LoadFailed` in UI); stop latching permanent `Problem::Failed` on timeout/crash; defaults `max_concurrent = 8`, `max_concurrent_per_plugin = 2`, `MAX_ABANDONED = 2`. |
| **Area 2** | Land Contract 1–2 hardening now and introduce `world plugin-v3` right before the first new integration; reject credential-header collisions uniformly on `Sync`; mark wire enums `#[non_exhaustive]` now (decide whether wire structs wait for `plugin-sdk` split). |
| **Area 3** | Strictly reject `0o775` shared-group directories with `chmod g-w` diagnostic; restrict production `mise` redirects to `github.com` / `*.githubusercontent.com` HTTPS:443; search private `<SMITHAGENTS_HOME>/mise/data/shims` ahead of user shims. |
| **Area 4** | Remove `TurnDelta` from `/v1/events` WS (Option 1, updating 3 tests) vs. ephemeral live forwarding (Option 2); allow any loopback port in `Host` middleware vs. exact bound port; split monolith files incrementally vs. dedicated structural PR. |
| **Area 5** | Prune `run_usage` older than 30 days (delete vs. daily summary archive); keep `?limit` optional/non-breaking vs. enforcing default cap (`500`); defer 15-min UTC rollup buckets until weekly volume exceeds ~50k rows. |
| **Area 6** | Add zero-secret HMAC probe `GET /v1/identify?nonce=...`; route native `Client` → `Relay` over `0600` UDS (keeping loopback TCP only for interim WebViews); bound `Relay::pipe` post-half-close drain to `30s`. |
| **Area 7** | Keep slim legacy `.sh` fallbacks (`legacy_stop.sh`/`legacy_log.sh`) vs. requiring `smithagentsd` upgrade; stop `DaemonLink` immediately on `HostKey`/`AuthRefused`; share SSH options with `fake-ssh` via zero-dep crate vs. `include!`. |
| **Area 8** | **High-visibility:** Allow 1 isolated `#[expect(unsafe_code)]` macOS `CGWindowID` accessor in `crates/capture` vs. keeping 100% of the workspace `unsafe_code = "forbid"`; `2s` quit flush deadline; fix Linux/Windows compilation now while keeping macOS as primary v1 tier. |
| **Area 9** | Add `CenterTabHost::set_hidden(bool)` zero-reflow toggle; adopt host-mediated `window.__SMITH_BRIDGE__` IPC (zero bearer token in V8); push filtered events via `CenterTabHost::push_event`; move `roxmltree` out of `crates/core` to `plugin-host`. |
| **E1** | Support `zstd` + `gzip` vs. `gzip`-only (Phase 2); Option A direct pinned `h2` for native `Client` REST while keeping `Relay` as byte pipe (Phase 3); `max_concurrent_streams = 32`; defer Phase 3 until WAN profiling justifies it. |
| **E2** | `SqliteSynchronous::Normal` on both DBs vs. `FULL` on `smithagents.db`; `4` readers (`-16000` KiB cache, `-32000` KiB writer, `128 MiB` mmap); sibling `<stem>-cache.<ext>` path (`smithagents-cache.db`); drop legacy cache tables on upgrade and re-sync vs. `ATTACH` copy; FTS5 on `resource_items.title` only in Phase 3. |

---

## Shared Cross-Spec Touchpoints

1. **`unsafe_code = "forbid"` (Area 1 & Area 8):** Area 1 eliminates all existing `unsafe` in the workspace (`crates/plugin-loader`). Area 8 flags a single optional macOS `CGWindowID` accessor in `crates/capture` as an explicit `[my call]` owner decision—if declined, the entire workspace stays 100% `unsafe_code = "forbid"`.
2. **Loopback CORS & `Host` allowlist (Area 4 & Area 9):** Both tighten `crates/server/src/api.rs::cors_layer()` from `Any` to `smithagents://app` + loopback origins alongside Area 4's `Host`-header DNS-rebinding middleware.
3. **`PANIC_MESSAGE_WITHHELD` helper (Area 3 & Area 4):** Area 3 restores `PANIC_MESSAGE_WITHHELD` in `service.rs::panic_message`; Area 4 centralizes `panic_text`/`panic_message` into a shared leaf module (`lifecycle.rs`/`panic_util.rs`).
4. **Shared `crates/core` wire contracts (Area 6 & Area 9):** Area 6 consolidates duplicated client/server request & response DTOs into `crates/core`; Area 9 feeds those exact `crates/core` types into `tools/contractgen` (`wire-schema.json` + `web/src/generated/wire.ts`).
5. **Upcoming plugins roadmap (Area 1, Area 2, Area 5, E1 & E2):** Area 1's per-resource concurrency + Area 2's Contract-3 `http_batch` / `Auth::Headers` / `Auth::AwsSigV4` / `[[sync_post]]` / wildcard & setting-bound hosts + E1 Phase 1 outbound HTTP/2 + Area 5's batched `Store::apply_page` + E2's `smithagents-cache.db` split & FTS5 search directly unlock `datadog`, `aws`, `nexus`, `rss`, `jira`, and `confluence` on WASM.
6. **Cargo `reqwest` feature unification (Area 2 & E1):** E1 Phase 2 enables `reqwest/gzip` + `reqwest/zstd` in `crates/client`, so `crates/plugin-host` (`http.rs` & `mise.rs`) MUST call `.no_gzip().no_zstd()` to preserve Area 2's explicit `Accept-Encoding: identity` + `unencoded()` secret-masking invariant.
7. **Remote TLS `h2` vs `Relay` (Area 6 & E1):** E1 Phase 3 Option A reuses Area 6's cached `Arc<rustls::ClientConfig>` in `pin.rs` for direct native `Client` `h2` REST calls while keeping Area 6's hardened `Relay` for `Upstream::Plain` SSH port-forwards and interim WebViews.
