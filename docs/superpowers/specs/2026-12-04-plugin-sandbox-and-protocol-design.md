# Area 2: WASM Sandbox Hardening & Protocol Evolvability (Design)

Status: implemented (2026-12-05, remed/area-2).
Audit area: **Area 2 (P0 — Critical)**.
Depends softly on: **Area 1** (`2026-12-04-plugin-ffi-and-runtimes-design.md`, which retires `HostMode::Dylib`/`Process` and moves built-ins like `github` onto WASM).
Legend: **`[decided]`** = confirmed by owner. **`[my call]`** = proposed by designer; owner should check (collected in Section 7).

---

## 1. Problem Statement & Goals

With built-in code plugins (`github`, plus upcoming `datadog`, `aws`, `nexus`, `rss`, `jira`, `confluence`) and future third-party marketplace plugins all executing under `WasmRuntime`, four architectural gaps directly threaten the core security anti-goals (*a misbehaving third-party plugin cannot crash the daemon or see secrets*) and contract evolvability:

1. **Host OOM DoS via WASM Component Model canonical-ABI aliasing (`crates/plugin-protocol/wit/plugin.wit`, `crates/plugin-host/src/wasm.rs`):** Guest `Limiter` caps guest linear memory at `64 MiB`, but Wasmtime's default `hostcall_fuel` is **128 MiB per transfer** and `max_component_handles` is **100,000**. Nested `list<item>`, `list<string>`, `list<tuple<string,string>>`, and `host::log(string)` allow a 64 MiB guest to alias pointers and force massive host heap allocations before `page_from_wit` / `plan_from_wit` / `Host::log` runs. Furthermore, `WasmRuntime::complete_action` (`wasm.rs:378-382`) validates neither `outcome.message`, `outcome.url`, nor `outcome.sync`, and `call_error()` (`wasm.rs:386-401`) does not map `Trap::HostcallFuelExhausted` to `CallError::Limit`.
2. **Unbounded Cranelift compilation & unchecked `cache_dir` (`wasm.rs:88-100, 170-198`, `server/src/paths.rs:219-247`):** `Component::from_binary` compiles up to 64 MiB components with default backtracking register allocation (`OptLevel::Speed`), zero timeout, zero concurrency cap, and zero pre-compile complexity check (vulnerable to Cranelift compile bombs). `WasmEngine::new(Some(cache_dir))` enables native-code disk caching without verifying ownership, permissions, or symlinks on `cache_dir` (and `paths::ensure_private_real_dir` has a `symlink_metadata` → `fs::set_permissions` TOCTOU gap).
3. **Unmasked secrets in `CallPurpose::Sync` HTTP responses (`crates/plugin-host/src/services.rs:553-555`, `http.rs:200-204`):** `HostServices` skips `Accept-Encoding: identity`, `unencoded()`, `masks.applied()`, and `within_read_bound()` during `Sync`, allowing an echoing host to hand plaintext injected credentials directly to an untrusted third-party WASM plugin.
4. **Protocol evolvability contradictions, SDK bloat & missing roadmap capabilities (`plugin-protocol`, `tools/plugins`):**
   - `plugin-protocol/src/lib.rs:15-30` promises additive forward compatibility, yet **24 manifest structs** carry `#[serde(deny_unknown_fields)]`, breaking older daemons on any new optional key.
   - `Manifest` fields are `pub` + `Deserialize`, allowing post-parse invariant bypass; wire enums/structs lack `#[non_exhaustive]`; `MAX_UPSERTS`/`MAX_FIELDS_BYTES` are duplicated across `types.rs`, `wasm.rs`, and `resource_command.rs`; `plugin-protocol` pulls `toml`, `semver`, `base64`, `url`, and ~3.5k LOC of host-only schema code into every WASM guest build; `tools/plugins` edits `plugin.toml` via naive line scanning instead of `toml_edit`.
   - Upcoming plugins (`datadog`, `aws`, `nexus`, `rss`, `jira`, `confluence`) require `http_batch` fan-out, multi-header & AWS SigV4 host-side auth, allowlisted read-only `POST` during `Sync`, and wildcard / setting-bound / unauthenticated-public hosts.

### Goals
- Close WASM host-allocation OOM DoS for Contracts 1 & 2 immediately using Wasmtime 51.0.0's `set_hostcall_fuel` + `set_max_component_handles`, and introduce Contract 3 framed `list<u8>` WIT payloads for zero-aliasing security and frictionless protocol evolution.
- Bound Cranelift compile time/memory (`OptLevel::None`, `RegallocAlgorithm::SinglePass`, `wasmparser` structural pre-check, compile semaphore + timeout) and enforce `O_NOFOLLOW | O_DIRECTORY` `0o700` trust verification on `cache_dir`.
- Mask secrets uniformly on authenticated `CallPurpose::Sync` HTTP responses.
- Replace `#[serde(deny_unknown_fields)]` with forward-compatible `ManifestNote::UnknownField` + `Manifest::parse_strict`, encapsulate `Manifest`, add `#[non_exhaustive]`, split lean `crates/plugin-sdk` from host `crates/plugin-protocol`, fix `tools/plugins` (`toml_edit`), and define clean Contract-3 extension points for the 6 upcoming plugins.

---

## 2. Hardening the WASM Sandbox (`crates/plugin-host/src/wasm.rs`, `wit/plugin.wit`)

### 2.1 Immediate Contract 1 & 2 Canonical-ABI Bounds (Wasmtime 51.0.0 Built-Ins)
Verified in `wasmtime-51.0.0/src/runtime/component/{store.rs,func/options.rs}`:
- Add `max_hostcall_bytes: usize` (default `8 * 1024 * 1024` = 8 MiB, down from 128 MiB) and `max_component_handles: usize` (default `1_024`, down from `100_000`) to `WasmLimits` (`wasm.rs:59-83`).
- In `WasmRuntime::call_store` (`wasm.rs:413-427`): call `store.set_hostcall_fuel(limits.max_hostcall_bytes)` and `store.set_max_component_handles(limits.max_component_handles)`.
- In `call_error()` (`wasm.rs:386-401`): map `Some(wasmtime::Trap::HostcallFuelExhausted)` to `CallError::Limit { what: "the plugin exceeded its transfer size limit".into() }` (instead of `CallError::Crashed`).
- Add `outcome_from_wit` validation in `WasmRuntime::complete_action` (`wasm.rs:378-382`) bounding `outcome.message`, `outcome.url`, and `outcome.sync` list length & item byte sizes before returning.

### 2.2 Contract 3 (`world plugin-v3`): Flat Framed `list<u8>` Payloads
Keep `CONTRACT_1` prefix intact (pinned by `crates/plugin-protocol/tests/wit.rs:6-41`) and retain `world plugin` (contract 1) + `world plugin-v2` (contract 2) protected by `set_hostcall_fuel`. Introduce **Contract 3 (`world plugin-v3`)**:
```wit
interface host-v3 {
  http-request: func(req: list<u8>) -> result<list<u8>, list<u8>>;
  http-batch: func(reqs: list<u8>) -> list<u8>;
  log: func(level: u8, message: list<u8>);
}

world plugin-v3 {
  import host-v3;
  export sync: func(req: list<u8>) -> result<list<u8>, list<u8>>;
  export plan-action: func(req: list<u8>) -> result<list<u8>, list<u8>>;
  export complete-action: func(req: list<u8>) -> result<list<u8>, list<u8>>;
}
```
- **Security win:** A flat `list<u8>` is a single contiguous byte slice with **zero** canonical-ABI pointer aliasing; host enforces exact wire caps (`MAX_SYNC_PAGE_WIRE_BYTES = 8 MiB`, `MAX_HTTP_REQ_WIRE_BYTES = 2 MiB`, `MAX_LOG_BYTES = 4 KiB`) before JSON deserialization.
- **Maintenance win:** Adding new `Auth` variants, `http_batch`, or optional request/response fields evolves cleanly via serde without duplicating ~380 LOC of per-version WIT translation glue (`wasm.rs:573-755`, `wasm_guest.rs:145-315`). Plugin authors still write the exact same `Plugin` Rust trait behind `export_wasm_plugin!`.

### 2.3 Compile-Time Resource Caps & Timeout
- **Cranelift configuration in `WasmEngine::new` (`wasm.rs:88-100`):**
  - `config.cranelift_opt_level(wasmtime::OptLevel::None)` (eliminates superlinear optimization passes on I/O-bound plugins)
  - `config.cranelift_regalloc_algorithm(wasmtime::RegallocAlgorithm::SinglePass)` (guarantees linear-time register allocation)
  - `config.compiler_inlining(wasmtime::Inlining::No)`
  - `config.max_wasm_stack(512 * 1024)` & `config.wasm_backtrace_max_frames(Some(32))`
- **Pre-compile structural guard (`wasmparser`, already in `Cargo.lock`):**
  - Run streaming `wasmparser::Parser::new(0).parse_all(&bytes)` before `Component::from_binary`, rejecting binaries exceeding safe structural limits (e.g., `<= 16` core modules, `<= 20_000` functions, `<= 1 MiB` per function body, `<= 4` memories, `<= 16` tables) in milliseconds before Cranelift runs.
- **Concurrency cap & timeout:** Add `compile_permits: Arc<tokio::sync::Semaphore>` (`2` permits) on `WasmEngine` and wrap `spawn_blocking(Component::from_binary)` in `tokio::time::timeout(Duration::from_secs(30), ...)`, returning `LoadError::Invalid { message: "the plugin took too long to compile" }` on timeout.

### 2.4 `cache_dir` Ownership & TOCTOU-Free Verification
- In `WasmEngine::new(Some(dir))` (`wasm.rs:91-96`), verify `dir` before passing it to `CacheConfig::with_directory`:
  1. Require absolute path with no symlink component; verify ancestors up to root are owned by `euid`/`root` and not group/world-writable (except sticky root-owned `/tmp` / `/private/tmp`).
  2. Open `dir` with `O_RDONLY | O_DIRECTORY | O_NOFOLLOW | O_CLOEXEC` (safe via `rustix::fs` / `OpenOptionsExt`, keeping `unsafe_code = "forbid"`), `fstat` the open FD, and require `meta.uid() == euid && meta.mode() & 0o077 == 0` (strictly `0o700`, since native `cwasm` caches execute in-process). Reject otherwise with `LoadError::Refused`.
- Harden `crates/server/src/paths.rs:219-247` (`ensure_private_real_dir`) identically: open the directory FD with `O_NOFOLLOW | O_DIRECTORY`, `fstat` (`uid == euid`), and call `file.set_permissions(Permissions::from_mode(0o700))` (`fchmod` on the FD—zero symlink TOCTOU).

---

## 3. Uniform Secret Masking on `CallPurpose::Sync` (`services.rs`, `http.rs`)

- **Remove Sync exemption (`crates/plugin-host/src/services.rs:553-555`, `http.rs:200-204`):**
  - Unconditionally block `accept-encoding` / `accept_encoding` headers in `http::overrides()` across **all** `Rules` (not just `of_an_action()`).
  - In `Call::http()` (`services.rs:553-564`): remove the `!self.rules.of_an_action()` early return. Always send `Accept-Encoding: identity` (`reqwest` does not enable `gzip`/`brotli` auto-decompression anyway, and `plugins/github` never sets `Accept-Encoding`).
  - Whenever `req.auth.is_some()` (non-empty `masks`), run `unencoded(answer)` → `masks.applied(answer)` → `within_read_bound(masked, policy.max_response_bytes)` uniformly across `Sync`, `Plan`, `Complete`, and `Send`. (Unauthenticated `Sync` responses with `req.auth.is_none()` still enforce `max_response_bytes` without wasting a masking pass.)
  - Remove the `&& self.rules.of_an_action()` guard on credential-header collision (`services.rs:315`) so colliding plugin headers are rejected uniformly with `HttpError::Denied` across every purpose. `[my call]`
- **Short header secret behavior (`services.rs:393-410`):** Keep `Masks::of` uniform (whole credential header value masked at any length; extracted token / raw secret masked at `>= 8` bytes). Update `crates/plugin-host/tests/send_masks.rs:321-356, 500-602` and `http_policy.rs:230-249` to assert Sync responses ARE masked and send `Accept-Encoding: identity`.

---

## 4. `plugin-protocol` Evolvability, Guest SDK Split & `tools/plugins` Fixes

### 4.1 Forward-Compatible Manifest Parsing (Replacing 24 `#[serde(deny_unknown_fields)]`)
- Remove `#[serde(deny_unknown_fields)]` from all 24 internal `Raw*` deserialization structs (`manifest.rs` ×11, `actions.rs` ×5, `fields.rs` ×2, `tools.rs` ×2, `views.rs` ×3, `resource_command.rs` ×1). Add an explicit mutual-exclusion check in `IconDecl` validation so `{ file, name }` remains rejected.
- Track unknown keys during TOML deserialization (using `serde_ignored` or table-key inspection) and record sanitized, length-bounded `ManifestNote::UnknownField { path: String }` entries on `Manifest::notes`.
- Expose two entry points:
  - `Manifest::parse(toml: &str) -> Result<Manifest, ManifestError>` — runtime daemon loader: tolerates unknown optional fields from newer manifests and surfaces `ManifestNote::UnknownField`.
  - `Manifest::parse_strict(toml: &str) -> Result<Manifest, ManifestError>` — authoring/CI/packer loader (`tools/plugins`, workspace tests): rejects any `UnknownField` with `ManifestError::UnknownField { path }`.

### 4.2 Encapsulating Validated `Manifest`, `#[non_exhaustive]` & Constant Deduplication
- Separate `pub(crate)` `RawManifest` / `Raw*Decl` deserialization DTOs from public validated `Manifest` (aligned with Area 1's legacy `HostMode` error mapping). Remove `Deserialize` from `Manifest` (or route through `validate()`) and make fields private behind read-only accessors (`id()`, `hosts()`, `secrets()`, `resources()`, `actions()`, etc.) so invariants cannot be mutated away post-parse. Migrate the 6 test files that directly mutate/deserialize manifest structs (`http_policy.rs`, `plugin_e2e.rs`, `agent_providers.rs`, `commands.rs`, `secrets.rs`) to TOML fixtures or a `#[cfg(feature = "test-util")]` re-validating builder.
- Add `#[non_exhaustive]` to all public wire enums (`PluginError`, `HttpMethod`, `Auth`, `HttpError`, `LogLevel`, `ManifestNote`, `ManifestError`, `SortDir`, `CommandArg`, `Span`) and add constructors/builders alongside `#[non_exhaustive]` on wire structs (`SyncRequest`, `Item`, `SyncPage`, `HttpRequest`, `HttpResponse`, `ActionRequest`, `ActionPlan`, `ActionOutcome`). `[my call]`
- Export `MAX_PAGE_ITEMS` (`500`), `MAX_FIELDS_BYTES` (`64 KiB`), `MAX_TITLE_CHARS`, `MAX_ID_BYTES`, `MAX_CURSOR_BYTES`, `MAX_URL_BYTES`, `MAX_VERSION_BYTES` from `types.rs` and delete duplicated constants/hardcoded prose in `wasm.rs:65-66` and `resource_command.rs:115-126`.

### 4.3 Lean Guest Crate Split (`crates/plugin-sdk` vs `crates/plugin-protocol`)
- **`crates/plugin-sdk` (`smithagents-plugin-sdk`):** Guest + shared wire crate containing `types.rs`, minimal `text.rs`, `wit/plugin.wit`, and `wasm_guest.rs` (`wasm-guest` feature). Depends ONLY on `serde`, `serde_json`, `chrono`, `thiserror`, optional `wit-bindgen`—zero `toml`, `semver`, `base64`, `url`, or host manifest/filter/view code compiled into `wasm32-wasip2` binaries!
- **`crates/plugin-protocol` (`smithagents-plugin-protocol`):** Host manifest schema & validation crate depending on `smithagents-plugin-sdk` and re-exporting `pub use smithagents_plugin_sdk::*;` for clean host compatibility (`plugin-host`, `server`, `tools/plugins`).

### 4.4 `tools/plugins/src/lib.rs` Fixes
- Replace `with_entry` (`L511-526`) naive line matching with `toml_edit::DocumentMut` (`toml_edit` is already in root `Cargo.toml:78`), cleanly updating `doc["entry"]` while preserving comments and layout.
- Remove `mode: u32` from `copy_icons` (`L379, 593-608`) and write SVG icon files unconditionally with `FILE_MODE (0o644)` (aligning with Area 1).

---

## 5. Extension Points for Upcoming Plugins (`datadog`, `aws`, `nexus`, `rss`, `jira`, `confluence`)

Designed cleanly on top of Contract 3 (`world plugin-v3`) and `HostServices`:

1. **Host-side `http_batch` (`HostApi` + `HostServices`):**
   - `fn http_batch(&self, requests: Vec<HttpRequest>) -> Vec<Result<HttpResponse, HttpError>>` (default sequential fallback on `HostApi`).
   - Host caps batch size (`<= 25`) and runs up to `MAX_CONCURRENT_BATCH = 8` requests concurrently via `futures::stream::iter(...).buffered(8)` sharing the call's `max_requests_per_call` budget, `CallCancel` token, SSRF filter, and response masking. Delivers 5×–10× sync throughput for multi-repo/multi-feed/multi-log-group plugins.
2. **Multi-Header & Host-Side AWS SigV4 Auth (`Auth`):**
   - `Auth::Headers { headers: Vec<HeaderAuth> }` (`<= 4` entries) for Datadog (`DD-API-KEY` + `DD-APPLICATION-KEY`), validating every header through `overrides()`, collision checks, secret→host allowlists, and `Masks`.
   - `Auth::AwsSigV4 { access_key_secret, secret_key_secret, session_token_secret, region, service }` signed in Rust inside `HostServices` using `sha2` + `hmac` (both already in `Cargo.lock`) so AWS secret keys never enter WASM; masks all credential and signature material in responses.
3. **Manifest-Allowlisted Read-Only `POST` in `CallPurpose::Sync` (`[[sync_post]]`):**
   - Needed by Datadog log/monitor search, Jira JQL v3 search, and AWS JSON-RPC (`logs`, `codepipeline`, `codebuild`).
   - Manifest declares explicit `[[sync_post]]` rules `{ host, path_prefix, allowed_targets? }` (where `allowed_targets` restricts `X-Amz-Target` on AWS). `Call::http` permits `HttpMethod::Post` during `Sync` **only** when `(host, normalized_path, target)` matches a declared rule (rejecting `..`/percent-encoded traversal; still forbidding `PUT`/`PATCH`/`DELETE` and override headers).
4. **Wildcard, Setting-Bound & Unauthenticated Public Hosts:**
   - **Suffix wildcards** (`*.atlassian.net`, `*.amazonaws.com`): single leading `*.`, >= 2 trailing labels, no IP literals.
   - **Setting-bound hosts** (`hosts_from_settings = ["site_host"]` on manifest and `SecretDecl`): validated via `normalise_host` when saved by the user (Jira/Confluence/Nexus/regional Datadog) and swapped atomically via `ArcSwap<EffectiveHosts>` (`arc-swap` is already in `Cargo.lock`)—plugin cannot unilaterally redirect secrets to an undeclared host.
   - **Unauthenticated public GET** (`allow_public_get = true` for `rss`): allows HTTPS:443 `GET`/`HEAD` to any public DNS host **only** when `req.auth.is_none()` (still subject to `PublicOnly` SSRF filtering).

---

## 6. Testing & Verification Plan

1. **Canonical-ABI OOM & compile-bomb tests (`crates/plugin-host/tests/wasm.rs`):**
   - Malicious WASM fixture returning an aliased `list<string>` exceeding `max_hostcall_bytes` traps cleanly with `CallError::Limit` without spiking host memory.
   - Crafted binary exceeding `wasmparser` function-count / body-size caps is rejected before Cranelift compiles it.
   - Symlinked or group-writable `cache_dir` is refused by `WasmEngine::new` with `LoadError::Refused`.
2. **Sync secret masking tests (`crates/plugin-host/tests/send_masks.rs`, `http_policy.rs`):**
   - `CallPurpose::Sync` with `Bearer`/`Basic`/`Header` sends `Accept-Encoding: identity`, masks echoed secrets in body and headers, refuses non-`identity` `Content-Encoding`, and rejects colliding credential headers.
3. **Forward-compatible manifest & SDK tests (`crates/plugin-protocol/tests/`):**
   - Unknown keys succeed under `Manifest::parse` with `ManifestNote::UnknownField` and fail under `Manifest::parse_strict`.
   - `cargo tree --target wasm32-wasip2 -p smithagents-plugin-github-wasm` confirms `toml`, `semver`, `base64`, and `url` are absent from guest builds.
4. **Contract-3 extension tests (`crates/plugin-host/tests/`):**
   - `http_batch` runs requests concurrently (verified via mock server barrier), enforces shared `max_requests_per_call`, and aborts immediately on `CallCancel`.
   - `Auth::Headers` and `Auth::AwsSigV4` verified against AWS SigV4 canonical test vectors; `[[sync_post]]` rejects undeclared paths, `..` traversal, and undeclared `X-Amz-Target`; `allow_public_get` refuses requests carrying `auth: Some(...)`.

---

## 7. Owner Decisions to Check (`[my call]`)

1. **Contract-3 timing (2.2 & 5):** Land Wasmtime `set_hostcall_fuel` + compile limits + `cache_dir` + Sync masking + `plugin-protocol` evolvability immediately for Contracts 1 & 2, and introduce `world plugin-v3` (flat `list<u8>` + `http_batch` + `Auth::Headers`/`AwsSigV4` + `[[sync_post]]`) right before implementing the first new integration (`datadog`/`aws`/`jira`).
2. **Credential header collision on `Sync` (3):** Reject colliding plugin headers uniformly on `Sync` (matching `Plan`/`Complete`/`Send`), updating `http_policy.rs:230-249`.
3. **`#[non_exhaustive]` on wire structs vs enums only (4.2):** Mark all wire enums `#[non_exhaustive]` immediately; decide whether wire structs (`Item`, `SyncPage`, `HttpRequest`, etc.) should also become `#[non_exhaustive]` with builders now or wait for the `plugin-sdk` crate split.
