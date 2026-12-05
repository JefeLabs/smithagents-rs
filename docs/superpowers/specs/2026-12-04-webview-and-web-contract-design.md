# Area 9: WebView Embedder Readiness & `web/` ↔ Daemon Contract (Design)

Status: implemented (2026-12-05, remed/area-9).
Audit area: **Area 9 (P1–P2 — Plan 0 CEF Gate)**.
Legend: **`[decided]`** = confirmed by owner. **`[my call]`** = proposed by designer; owner should check (collected in Section 8).

---

## 1. Problem Statement & Goals

The desktop shell ships `PlaceholderHost` (`crates/host-desktop/src/main.rs:41`) pending Plan 0 (CEF-in-GPUI integration), while `web/` implements the React chat UI. Auditing the hybrid native/web boundary reveals four architectural gaps that will bite as soon as CEF lands (and already degrade `web/` today):

1. **Missing overlay occlusion & `RefCell` reentrancy panics in `Engine`:** `Engine` (`crates/app/src/engine.rs:60,147-159`) tracks hiding with a single `bool` set only by `WorkspacesPage` (`app_root.rs:410,497`). Opening the screenshot `Annotator` (`shell.rs:841-862`), any of 7 modal dialogs (`question.rs`, `run_sheet.rs`, `action_start.rs`, `agents/close.rs`, `feedback/mod.rs`, `settings/repositories.rs`, `workspaces/remove.rs`), or popovers/menus (`WorkspaceCard`, `FilterBar`, `AgentsPane`, etc.) leaves native child webviews painting *over* GPUI overlays—and overlapping overlays clobber a single boolean. Worse, `Engine` holds `self.inner.borrow_mut()` across every `CenterTabHost` call (`attach`, `open`, `close`, `show`, `set_bounds`, `shutdown`), so any synchronous CEF delegate callback re-entering `Engine` panics with `BorrowMutError`.
2. **`web/` ↔ `server` contract drift & O(N) polling:** `crates/core/src/agent.rs:19-28` defines 8 `AgentState` variants, while `web/src/api.ts:14` defines only 5 (missing `blocked`, `waiting`, `stopped`) and casts blindly (`a.state as AgentState`). `web/src/contract.test.ts` checks only one static SSE fixture and zero core JSON types. Because `crates/server/src/api.rs:123-129` lacks `GET /v1/agents/{id}`, `web/src/Chat.tsx:74-113` polls `GET /v1/agents?include_closed=true` (every agent ever created) every 2 seconds while working, then reloads the entire history from `after=0` on turn end.
3. **Web boundary security surface:** `crates/center-host/src/lib.rs:145-150` injects the raw daemon bearer token into mutable `window.__SMITH_HOST__.token`; `web/vite.config.ts:23` permits `connect-src http://127.0.0.1:* http://localhost:*` (any loopback port); `crates/server/src/api.rs:222-235` allows `CorsLayer::allow_origin(Any)`; and `web/src/Markdown.tsx:3-6` validates URLs only via `/^https?:\/\//i`, permitting credential phishing (`https://user:pass@host`) and empty hosts (`http://`) that `center-host::external_target` forbids.
4. **`crates/core` boundary leakage & fragile manual `PROTOCOL: u32`:** `crates/core/Cargo.toml:23` unconditionally pulls `roxmltree` solely for daemon-side SVG icon checking (never called by `app` or `client`). Manual `pub const PROTOCOL: u32 = 9` (`crates/core/src/lib.rs:28`) has already suffered a silent branch-merge collision (`5 -> 6` on two branches merging cleanly as `6`).

### Goals
- Make `Engine` + `Shell` + `CenterTabHost` Plan-0-ready with reference-counted `OcclusionGuard`s across all overlays and reentrancy-safe `CenterTabHost` dispatch.
- Close `web/` ↔ `server` contract drift via `GET /v1/agents/{id}`, incremental `after=<lastSeq>` fetching, host-pushed real-time events (retiring 2 s polling), and CI-checked TypeScript codegen from `crates/core`.
- Keep the daemon bearer token out of mutable JS globals, pin production CSP to the active transport, and align `Markdown.tsx` URL validation 1:1 with `center-host::external_target`.
- Remove `roxmltree` from `crates/core`'s default dependency graph and add a deterministic wire-schema hash preventing silent `PROTOCOL` merge collisions.

---

## 2. Plan 0 CEF Readiness (`Engine`, `Shell`, `CenterTabHost`)

### 2.1 Reference-Counted Overlay Occlusion (`OcclusionGuard`)

Replace `hidden: bool` in `EngineState` (`crates/app/src/engine.rs:60`) with a reference-counted occlusion tracker:

```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OverlayLayer {
    WorkspacesPage,
    Annotator,
    Dialog,
    Popover,
    Menu,
}

#[must_use]
pub struct OcclusionGuard {
    engine: Engine,
    layer: OverlayLayer,
}
```

- `Engine::occlude(&self, layer: OverlayLayer) -> OcclusionGuard` increments `occlusion_count` (logging `layer` at `tracing::debug`). On transition `0 -> 1`, hides the native webview; on `Drop` transitioning `1 -> 0`, restores visibility/bounds. Overlapping overlays (e.g., modal dialog over `WorkspacesPage`) never prematurely unhide the webview.
- **Coverage across all overlays:**
  - `AppRoot`: holds `page_occlusion: Option<OcclusionGuard>` across `show_page` / `hide_page`.
  - `Shell`: holds `annotator_occlusion: Option<OcclusionGuard>` across `open_annotator` / `close_annotator` / `shut_down`.
  - **Modal dialogs (all 7 call sites):** route through one `views::overlay::{open_dialog, open_alert_dialog}` helper (and/or sync an `AppRoot`-held `dialog_occlusion: Option<OcclusionGuard>` against `window.has_active_dialog(cx)` so Escape/backdrop dismissal always releases the guard).
  - **Popovers & menus:** `WorkspaceCard` acquires `OcclusionGuard(OverlayLayer::Popover)` while its info popover is open; `PopupMenu` / `DropdownMenu` / `ContextMenu` wrappers acquire `OverlayLayer::Menu` for the menu's open lifetime.
- **Zero-reflow hiding on `CenterTabHost` (`crates/center-host/src/lib.rs:53-67`):** `[my call]`
  - Add a defaulted method `fn set_hidden(&mut self, hidden: bool) {}` on `CenterTabHost` so a real CEF embedder can toggle `NSView.hidden` / `ShowWindow(SW_HIDE)` / `xcb_unmap_window` in O(1) without triggering Chromium 0×0 DOM reflow and compositor reallocation on every popover. Retain `0×0` fallback only if a host opts out or has no native hide primitive.

### 2.2 Reentrancy-Safe `CenterTabHost` Dispatch (`crates/app/src/engine.rs`)

Split `EngineState` so `RefCell::borrow_mut()` is **never** held across any `CenterTabHost` method call:

```rust
struct EngineInner {
    meta: RefCell<EngineMeta>,                      // borrowed briefly, dropped before host calls
    host: RefCell<Option<Box<dyn CenterTabHost>>>,  // taken out before calling host
}

enum QueuedHostOp {
    Close(TabId),
    Show(TabId),
    SetHidden(bool),
    SetBounds(PixelRect),
    PushTheme(ThemeState),
    OpenExternal(ExternalUrl),
    Shutdown,
}
```

- **`with_host_released` execution:**
  1. Borrow `meta` briefly to update state (`occlusions`, `bounds`, `shut_down`) and immediately drop the borrow.
  2. `take()` `Box<dyn CenterTabHost>` from `self.host.borrow_mut()` (immediately dropping the `RefMut`).
  3. If `None` (called reentrantly from inside a native CEF delegate!): push void operations into `meta.borrow_mut().pending` and return cleanly—zero `BorrowMutError` panics. (Reentrant `attach`/`open` returns `Err(HostError::Engine("reentrant host call".into()))`.)
  4. If `Some(mut host)`: wrap in an RAII `HostRestoreGuard` so even a panic puts `host` back; execute the call with zero borrows held; then drain `meta.borrow_mut().pending.pop_front()` in FIFO order before restoring `host`.

---

## 3. Closing `web/` ↔ `server` Contract Drift & Retiring O(N) Polling

### 3.1 Add `GET /v1/agents/{id}` (`crates/server/src/api.rs`, `crates/client/src/api.rs`)
- Register `.route("/v1/agents/{id}", get(get_agent))` in `crates/server/src/api.rs:124`, backed by existing `Store::get_agent(id)` (`crates/server/src/store.rs:557`).
- Returns `200 OK` with `Agent` JSON (including closed agents, so closed chat tabs still render), `400 invalid_id` on bad UUID, `404 agent_not_found` when missing.
- Add `Client::get_agent(&self, id: AgentId) -> Result<Agent, ClientError>` in `crates/client/src/api.rs`.
- Update `web/src/api.ts:65-82` `getAgent(cfg)` to fetch `GET /v1/agents/${encodeURIComponent(cfg.agentId)}` directly instead of scanning `GET /v1/agents?include_closed=true`.

### 3.2 Incremental Message Loading & Host-Pushed Real-Time Events
- **Incremental `getMessages` (`web/src/api.ts:84-100`, `web/src/history.ts`, `web/src/Chat.tsx`):**
  - Change `getMessages(cfg, after = 0)` to accept `after: number = 0` (`let cursor = after`).
  - Carry `lastSeq: number` from `load.ts` into `Chat.tsx` (`lastSeqRef`). On turn end or reconnect catch-up, call `getMessages(cfg, lastSeqRef.current)` and merge/append by `id` instead of wiping and reloading from `after=0`.
- **Host-pushed events replacing 2 s polling (`[my call]`):**
  - `DaemonLink` (`crates/app/src/link.rs`) already maintains one authenticated `/v1/events` WebSocket per Workspace.
  - Extend `CenterTabHost` with `fn push_event(&mut self, tab: TabId, event: &TabEvent)` (delivering filtered `agent_updated`, `message_appended`, and `agent_closed` events for that tab's `agent_id` to `window.__smithagentsOnEvent`).
  - `Chat.tsx` listens to pushed events in real time—retiring `POLL_MS = 2000` in desktop mode and avoiding one extra WebSocket per open tab! Keep `GET /v1/agents/{id}` + incremental `getMessages(cfg, lastSeq)` only for initial boot, standalone Vite dev mode, and post-error resync.
- **Complete `AgentState` handling:** Update `web/src/Chat.tsx:44` to handle all 8 `AgentState` variants (`idle`, `working`, `quiet`, `done`, `blocked`, `waiting`, `stopped`, `dead`) explicitly (displaying status badges for `blocked` / `waiting` / `stopped` instead of silently falling through).

### 3.3 Single-Source TypeScript Codegen from `crates/core` (`tools/contractgen`)
- Add `tools/contractgen` (mirroring `tools/themegen`'s `generate` / `check` CLI workflow, using `schemars` which is already in `Cargo.lock`):
  - Emits `web/src/generated/wire.ts` containing generated TypeScript interfaces/unions (`AgentState`, `Agent`, `AgentColor`, `AgentProgram`, `Role`, `ChatMessage`, `Event`, `EventKind`, `ApiErrorBody`) plus runtime `AGENT_STATES: readonly AgentState[]` for runtime validation in `web/src/api.ts` (replacing unchecked `a.state as AgentState`).
  - Emits golden JSON fixtures alongside `ui_stream_golden.sse`, parsed by `web/src/contract.test.ts` through `web/src/api.ts`'s decoders.
  - CI runs `cargo contractgen check` so any Rust serde/enum change fails immediately if `web/` types weren't regenerated.

---

## 4. Tightening Web Boundary Security

### 4.1 Keeping the Daemon Token Out of `window` & Pinning CSP
- **Target Plan 0 architecture (Host-Mediated IPC — zero token in V8) `[my call]`:**
  - `PageBoot` (`crates/center-host/src/lib.rs:105-126`) passes `token: DaemonToken` to the native CEF embedder in Rust, **never** into the JS boot script.
  - The CEF embedder installs a frozen, non-enumerable `window.__SMITH_BRIDGE__` (`agentId`, `request`, `openChatStream`, `onEvent`, `openExternal`) that attaches `Authorization: Bearer` in Rust over loopback/relay.
  - Production CSP tightens to `connect-src 'none'`.
- **Interim / Direct-HTTP hardening (until Plan 0 IPC lands, and for dev mode):**
  - Replace persistent `window.__SMITH_HOST__` (`center-host/src/lib.rs:145-150`) with a one-shot, non-enumerable bootstrap consumption in `web/src/host.ts` that immediately deletes the global property on first read.
  - Serve `Content-Security-Policy` dynamically from the embedder's `smithagents://app` scheme handler pinned to the exact active loopback port: `connect-src http://127.0.0.1:<daemon_port>`, removing wildcard `127.0.0.1:*` / `localhost:*` from production HTML (verified by `web/scripts/check-build.mjs`).
  - Tighten `crates/server/src/api.rs:222-235` `cors_layer()` (coordinated with Area 4's `Host`-header DNS-rebinding middleware) to allow only `smithagents://app` (plus explicit dev origins in debug builds) instead of `CorsLayer::allow_origin(Any)`.

### 4.2 1:1 URL Validation Parity (`Markdown.tsx` ↔ `center-host::external_target`)
- Replace `SAFE_HREF = /^https?:\/\//i` (`web/src/Markdown.tsx:3,6`) with `parseExternalUrl(raw): string | null` in `web/src/url.ts`:
  1. Reject non-string, empty, or UTF-8 byte length `> 8192` (`MAX_EXTERNAL_LEN`).
  2. Parse with `new URL(raw)` inside `try/catch`.
  3. Require `u.protocol === "http:" || u.protocol === "https:"`, `u.hostname.length > 0`, and `u.username === "" && u.password === ""`.
  4. Return normalized `u.href`.
- Use `parseExternalUrl` in both `Markdown.tsx` (`urlTransform` + `<a>`) and `Chat.tsx:37-40` (`openExternal`), sharing identical positive/negative test vectors with `crates/center-host/tests/center_host.rs`.

---

## 5. `crates/core` Boundary Cleanup & Collision-Proof Protocol Versioning

### 5.1 Moving `roxmltree` Icon Validation Out of `crates/core`
- Keep `pub const MAX_ICON_BYTES: usize = 32 * 1024;` (zero extra deps) and `icon_version(&[u8]) -> String` (`std::hash::DefaultHasher`) in `crates/core/src/icon.rs`.
- Move `check_svg` and `IconError` (along with the `roxmltree` dependency and `crates/core/tests/icon.rs`) into `crates/plugin-host` (its **only** production consumer, already re-exporting them at `crates/plugin-host/src/lib.rs:46`). `[my call: preferred over an optional feature flag because it permanently removes XML parsing from the wire-types crate]`
- Update `crates/app/tests/tool_icons.rs` to test icon checking via `smithagents-plugin-host` (dev-dep) or keep client/app tests focused on byte limits and rendering.

### 5.2 Collision-Proof Wire Protocol Versioning (`crates/core/src/lib.rs`)
Eliminate silent two-branch `PROTOCOL: u32` merge collisions (`5 -> 6` + `5 -> 6` merging cleanly as `6`):
- Check in a canonical `crates/core/wire-schema.json` generated by `cargo contractgen generate`, capturing `schemars` schemas of all wire structs/enums (`Agent`, `Event`, `EventKind`, `Intent`, `PluginStatus`, `LimitsStatus`, `SecretsOverview`, `ActionRun`, `ProgramsStatus`, etc.) plus the sorted `(method, path)` route table from `crates/server/src/api.rs`.
- Compute `pub const WIRE_SCHEMA_HASH: &str` (first 16 lowercase hex chars of SHA-256 of `wire-schema.json`) in `crates/core/build.rs`.
- Expose optional `#[serde(default, skip_serializing_if = "Option::is_none")] pub schema_hash: Option<String>` alongside `protocol: u32` in `GET /v1/health` and `DaemonVersion`:
  - Older daemons without `schema_hash` remain checked by `protocol: u32`.
  - Daemons reporting `schema_hash` must match both `protocol` AND `schema_hash` (any mismatch returns `VersionMismatch`).
- Two branches modifying different wire types edit different sections of `wire-schema.json`, automatically producing a third distinct `WIRE_SCHEMA_HASH` on merge—making silent client/daemon wire drift impossible.

---

## 6. Migration & Blast Radius

| Crate / Path | Change Summary |
|---|---|
| `crates/center-host/src/lib.rs` | Add defaulted `set_hidden(bool)` & `push_event(...)`; structured `PageBoot` (token kept out of JS boot script under IPC mode, one-shot cleanup under interim mode). |
| `crates/app/src/{engine,tabs,shell,app_root}.rs` & `views/overlay.rs` | `OcclusionGuard` / `OverlayLayer` ref-counter across all overlays; `EngineInner` take-and-restore + `QueuedHostOp`. |
| `crates/server/src/api.rs`, `crates/client/src/api.rs` | Add `GET /v1/agents/{id}` + `Client::get_agent`; add `schema_hash` to `/v1/health`; tighten `cors_layer`. |
| `web/src/{api,Chat,history,load,Markdown,url,host,contract.test}.ts(x)` | Use `GET /v1/agents/{id}`, incremental `after=<lastSeq>`, host-pushed events, generated `wire.ts`, `parseExternalUrl`. |
| `web/vite.config.ts`, `web/scripts/check-build.mjs` | Remove wildcard loopback ports in production CSP check. |
| `tools/contractgen` (new) | Generate/check `web/src/generated/wire.ts` and `crates/core/wire-schema.json`. |
| `crates/core`, `crates/plugin-host` | Move `check_svg` + `roxmltree` to `plugin-host`; compute `WIRE_SCHEMA_HASH` in `crates/core/build.rs`. |

---

## 7. Testing & Verification Plan

1. **Occlusion & reentrancy tests (`crates/app/tests/engine.rs`):**
   - Nested `OcclusionGuard`s (`WorkspacesPage` + `Dialog` + `Annotator`) hide on `0 -> 1` and unhide only when the final guard drops (`1 -> 0`).
   - `ReentrantHost` invoking `engine.occlude(...)`, `shell_tabs.set_bounds(...)`, and `engine.is_hidden()` synchronously inside `host.open()` and `host.set_bounds()` completes with zero `BorrowMutError` panics and drains `QueuedHostOp` in order.
2. **Server & Web contract tests (`crates/server/tests/api.rs`, `web/src/contract.test.ts`):**
   - `GET /v1/agents/{id}` returns open and closed agents, `400` on invalid UUID, `404` on absent.
   - `cargo contractgen check` passes in CI; `web/src/contract.test.ts` decodes live golden JSON for all 8 `AgentState` variants and rejects unknown states.
   - `Chat.test.tsx`: verifies incremental `getMessages(cfg, lastSeq)` merge without reloading from `after=0`, and real-time updates via pushed events without 2 s polling.
3. **Web security tests (`web/src/Markdown.test.tsx`, `web/scripts/check-build.mjs`):**
   - Shared URL vector tests reject `https://user:pass@example.com`, `http://`, `javascript:...`, and >8 KiB URLs.
   - Verify `window.__SMITH_HOST__` is absent after bootstrap and production CSP contains no wildcard loopback ports.
4. **Core boundary & protocol tests:**
   - `cargo tree -p smithagents-core` confirms `roxmltree` is absent.
   - `wire_schema` test fails if a field/variant/route changes without regenerating `wire-schema.json`.

---

## 8. Owner Decisions to Check (`[my call]`)

1. **`CenterTabHost::set_hidden(bool)` (2.1):** Adding an explicit visibility toggle so CEF avoids 0×0 DOM reflow on popovers (with 0×0 fallback if unimplemented).
2. **Host-mediated IPC vs direct HTTP for Plan 0 CEF (4.1):** Moving to `window.__SMITH_BRIDGE__` so the bearer token never enters V8 (`connect-src 'none'`), with one-shot bootstrap + port-pinned CSP as the interim step.
3. **Host-pushed events to chat tabs (3.2):** Forwarding filtered `DaemonLink` events into `Chat.tsx` via `CenterTabHost::push_event` instead of opening one WebSocket per tab.
4. **Moving `roxmltree` to `plugin-host` (5.1):** Full move (preferred) vs keeping it behind an opt-in `icon-check` Cargo feature on `crates/core`.
