# Area 8: Desktop Shell Responsiveness, State Architecture & Portability (Design)

Status: implemented (2026-12-05, remed/area-8).
Audit area: **Area 8 (P1 — High)**.
Legend: **`[decided]`** = confirmed by owner. **`[my call]`** = proposed by designer; owner should check (collected in Section 8).

---

## 1. Problem Statement & Goals

`crates/app` (~57k LOC) has a clean GPUI-free model/view-model layer (`ShellModel`, ~15 `*_vm.rs`), but its GPUI shell integration has accumulated four structural bottlenecks:

1. **UI-thread blocking I/O & `thread::join()` freezes:** `atomic_file::write_private` (`crates/app/src/atomic_file.rs:16-66`) performs synchronous `write_all` + `file.sync_all()` (full APFS `F_FULLFSYNC`) + `rename` directly on the GPUI main thread during routine clicks (`ShellState::save_app_state`, `set_appearance`), layout resizes (`Shell::save_layout` — two `fsync`s), workspace edits, and multi-MB screenshot captures (`Feedback::add_screenshot`). Separately, `DaemonLink::stop_and_join` (`link.rs:551-557`) and `RemoteRunner::drop` (`remote_runner.rs:263-270`) block the UI thread in `thread::join()` during workspace switches, remote step runs, and quit.
2. **God entities, broadcast re-render storms & mid-render mutations:** `ShellState` (`shell_state.rs:163-247`) bundles 41 fields observed by **18 mounted subscriptions**—so every 15 s limits tick, toast clear, secrets refresh, or pane drag re-renders the entire window. `SettingsPane` (`views/settings/mod.rs:134-213`) flattens all 5 settings sections into one 27-field struct (~3.6k LOC across 6 files). `Shell::render` (`shell.rs:1568-1585`), `SettingsPane::render` (`settings/mod.rs:455-456`), and `RecordPanel::detail` (`record_pane.rs:326-350`) mutate child entities mid-render. Right-dock, bottom-pane, and workspace identity state is duplicated across `Shell`, `DockArea`, `ShellState`, and `AppRoot`.
3. **11× duplicated async command boilerplate, `RunSheet` entity leak & unbounded channels:** 11 view modules (17 call sites) copy-paste identical `Connection` mirroring, `command_timeout()` timers, and cancel/`give_up` logic. `views/run_sheet.rs:484-503` captures a **strong** `Entity<RunSheet>` in a `.detach()`ed task, leaking closed dialogs and old workspace `ShellState`s across workspace switches. `app_root/runs.rs:946` sends high-frequency SSH byte-copy progress over `mpsc::unbounded_channel()`.
4. **Portability breaks & library panic paths:** Unconditional `std::os::unix::fs::*` imports in `atomic_file.rs:7`, `app_lock.rs:16`, and `workspaces.rs:100` fail to compile on Windows; macOS `"cmd-..."` keybindings are hardcoded; `crates/capture` matches windows only by `(pid, width±2, height±2)`; `crates/theme/build.rs` does no build-time token validation; and library modules contain production `.expect()` calls and `std::process::exit` (`crates/app/src/lib.rs:226,234`).

### Goals
- Eliminate synchronous `fsync` and `thread::join()` from the GPUI main thread while preserving write ordering, durability before network sends, and clean flush-on-quit.
- Slice `ShellState` into 7 narrow domain GPUI entities, decompose `SettingsPane` into per-section child views, make `render()` pure, and establish a single source of truth for dock/bottom/workspace state.
- Replace 17 duplicated view command sites with a shared `CommandSlot` / `CommandMap` / `ShellCommandHost`, fix `RunSheet`'s strong-entity leak, and bound `RemoteRunner` channels without blocking the runner thread.
- Make `crates/app`, `crates/capture`, and `crates/theme` compile cleanly across Unix and Windows, use native window IDs for capture, validate design tokens at build time, and replace library `.expect()` / `process::exit` with typed errors.

---

## 2. Non-Blocking Persistence & Teardown

### 2.1 Background Coalescing `PersistenceWorker` (`crates/app/src/persistence.rs`)

Introduce a single dedicated OS thread (`"smithagents-persist"`) owned by `AppRoot` (with a synchronous direct-call fallback preserved on store methods for unit tests):

```rust
pub struct PersistenceWorker {
    queue: Arc<(Mutex<PendingQueue>, Condvar)>,
    thread: Mutex<Option<std::thread::JoinHandle<()>>>,
}
```

- **Coalescing keyed queue:** Stores pending jobs in an insertion-ordered map keyed by `(dir: PathBuf, file_name: String)`:
  - Writes to **different** files execute in FIFO arrival order.
  - Multiple writes to the **same** file while a previous write is queued coalesce to the latest bytes (carrying forward any waiting confirmation senders so none hang).
  - Every write executes `atomic_file::write_private` on the worker thread (preserving temp-file `0600` creation, `fsync`, and atomic rename).
- **Two submission APIs:**
  1. `enqueue(dir, file_name, bytes, on_error)` — non-blocking, fire-and-forget coalesced write for UI state (`app-layout.json`, `app-window.json`, `app-state.json`, `app-settings.json`, `draft.json`). Errors are logged and routed back to status notifications via weak callback.
  2. `write_confirmed(dir, file_name, bytes) -> impl Future<Output = io::Result<()>>` — async barrier returning a `oneshot::Receiver<io::Result<()>>`, awaited on GPUI's foreground executor for writes that require rollback-on-failure or durability-before-network-send:
     - `WorkspacesStore::save` (`AppRoot::create_workspace`, `save_change`)
     - `Feedback::mark_sent` (`submission.json` before HTTP upload)
     - `Feedback::add_screenshot` (multi-MB PNG write + `draft.json`)
- **Flush-on-quit:** `PersistenceWorker::flush_async(timeout: Duration)` sends a `Shutdown` sentinel and resolves a `oneshot` once all queued writes finish (bounded by `2s` `[my call]`), awaited inside `cx.on_app_quit` (`app_root.rs:330-333`, which GPUI natively awaits as an async future).
- **Store compatibility:** Keep synchronous `save()` methods on `LayoutStore`, `AppSettingsStore`, `AppStateStore`, `WorkspacesStore`, and `DraftStore` for existing direct unit tests, and add `*_bytes()` / worker-backed async helpers for UI callers.

### 2.2 Non-Blocking `DaemonLink` & `RemoteRunner` Teardown

- **`DaemonLink::detach_shutdown(mut self) -> impl Future<Output = ()> + Send + 'static`:**
  - Fires `self.stop.notify_one()`, immediately halts the UI action pump (`self._pump = None`), and moves `self.thread.take()` onto `cx.background_spawn` (or a dedicated reaper task) that performs `thread.join()` off the UI thread and resolves a `oneshot`.
  - **Different-Workspace switch (`AppRoot::open_workspace`):** Detaches old `DaemonLink` teardown into the background immediately so the new Workspace connects with zero UI stall.
  - **Same-Workspace `reopen` / `hold_link_off` before `start_steps` (`app_root/runs.rs:928-940`):** Awaits `detach_shutdown()` asynchronously in `cx.spawn_in(window, ...)` before launching `run_install` or the replacement link—preserving invariant S1 (old link fully stopped before SSH touches the daemon) without freezing the main thread.
- **`RemoteRunner::shutdown_async(mut self) -> impl Future<Output = ()>`:**
  - Drops `self.stop` and joins `self.thread` off the main thread; awaited inside `cx.on_app_quit`'s async future (`app_root.rs:330-333`). `Drop` remains as a safety fallback if already not shut down.

---

## 3. Domain-Sliced GPUI Entities & Render Purity

### 3.1 Splitting `ShellState` (41 Fields, 18 Observers → 7 Domain Entities)

Replace the single monolithic `Entity<ShellState>` with a clonable `ShellServices` facade holding **7 narrow GPUI entities** (plus existing `Entity<Feedback>`):

| Entity | Owned State | Observers (Only These Wake on Change) |
|---|---|---|
| `ConnectionState` | `connection`, `link`, `link_error`, `link_failure`, `connection_info`, `daemon_host`, `data_path`, `runtime_name`, `held`, `open_workspace` metadata, command trait handles, `clock`, `command_timeout`, `_pump`, `error_watch`; emits `ConnectionEvent::{Connected, Dropped}` | `CenterPanel` (banner), `WorkspaceCard`, `AppRoot` (Connect follow), `ActionRunsWatch`, `CommandSlot` subscriptions, `RepositoriesSection`, `ChangesView` |
| `AppearanceState` | `appearance`, `theme_state`, `native_theme`; emits `ThemeChanged` | `Shell`, `CenterPanel`, `AgentsPane`, `AppearanceSection`, `IntentsPane`, `FeedbackPane`, `Annotator`, `ToolView`, `RecordPanel`, `ChangesView`, `RunSheet`, `WorkspaceCard`, `TabCoordinator` *(rare updates)* |
| `WorkspaceAgentsState` | `agents`, `repos`, `selected`, `tabs`, `active_tab`, `last_repo_id`, `TabManager`, `effects`, `opening`, `center_rect`, `center_listener`; emits `TabOpenFailed` | `AgentsPane`, `CenterPanel`, `Shell` (`has_active_tab`), `RepositoriesSection`, `FeedbackSubmit` |
| `IntentsState` | `intents`, `intents_loaded`, `agent_defaults`, `feedback_settings`, `limits` | `IntentsPane`, `AgentDefaultsSection`, `LimitsSection`, `RepositoriesSection` (meta repo), `WorkspaceCard` (limits popover) |
| `PluginsState` | `plugins: PluginsModel`, `tool_icons: IconCache`, `selected_record`, `action_runs: ActionRunsModel`; emits `ShowRecord` | `Shell` (rail tools & badge), `ToolPanel`, `BottomPane`, `ToolView`, `FilterBar`, `RecordPanel`, `ActionRunsWatch`, `ChangesView`, `RunSheet` |
| `SecretsState` | `secrets: Option<SecretsOverview>` | `SecretsSection` **only** (stops waking 17 unrelated views on every secrets tick) |
| `ChromeState` | `left_pane`, `right_open`, `right_view` (`Entry`/`Tool`/`Record`), `preferred_right`, `bottom` (`open`, `height`, `tool`, `mode`), `collapsed_sections`, `app_state_store`, `status`, `status_timer`, `updater`, `update`; emits `LeftPaneChanged`, `Reveal`, `FocusSettings`, `OpenIntent` | `Shell`, `CenterPanel`, `SettingsPane`, `SecretsSection` (`in_view`), `HoldButton` |

A central `ShellDispatcher` replaces `ShellState::dispatch_all`, routing each `Action` batch from `DaemonLink` to the owning entity and calling `cx.notify()` **only** on entities whose domain state changed.

### 3.2 Decomposing `SettingsPane` (`crates/app/src/views/settings/`)

Split the 27-field flat `SettingsPane` into a thin accordion container holding 5 encapsulated child GPUI entities:
- `SettingsPane` (`mod.rs`): accordion collapse state, scroll handle, `FocusSettings` delegation.
- `AppearanceSection` (`appearance.rs`): `theme_focus`, `font_focus` (initialized in `new()`, updated on theme-set change only).
- `DefaultsCoordinator` (shared entity for `AgentDefaultsSection` + `LimitsSection` since both write the single `AgentDefaults` record via one mutually exclusive `CommandSlot<DefaultsControl>`).
- `RepositoriesSection` (`repositories.rs`): path input, add/meta/source-control `CommandSlot`s; exposes `focus_path_input`.
- `SecretsSection` (`secrets.rs`): secret form, `CommandSlot<SecretsBusy>`, `refresh_slot`, `in_view` tracking; exposes `focus_header`.
- Extract `radio_group` (`appearance.rs:252-313`) into a standalone reusable widget module (`views/settings/radio_group.rs`).

### 3.3 Render Purity & Single Sources of Truth

- **Eliminate mid-render mutations:**
  1. `Shell::render` (`shell.rs:1568-1585`): materialize `BottomPane` `ToolView`s eagerly in `show_bottom_tool` and a `PluginsState` observer (`Shell::render` performs a pure read `bottom_pane.read(cx).existing(&id)`). Pass `Entity<ChromeState>` + `Entity<AppearanceState>` into `HoldButton` and `Annotator` so they observe state directly instead of `Shell::render` calling `set_selected` / `set_icon_color` / `set_theme`.
  2. `SettingsPane::render` (`settings/mod.rs:455-456`): move `sync_radio_focus` into `new()` / form transitions and `sync_secret_placeholder` into `choose_points_to` / `SecretsState` observer.
  3. `RecordPanel::detail` (`record_pane.rs:326-350`): move scroll/selection reset out of `render()` into `on_state_changed`.
- **Single source of truth for UI chrome:**
  1. Right dock visibility & active content live solely in `ChromeState::{right_open, right_view}`; `DockArea` is driven by `ChromeState` transitions, and programmatic width refits use an explicit `applying_layout: bool` guard instead of comparing `dock_size != self.applied_right` (`shell.rs:1293-1315`).
  2. Bottom pane (`open`, `height`, `bottom_tool`, `bottom_mode`) lives solely in `ChromeState`.
  3. Active Workspace metadata (`open_workspace: Workspace`) lives in one shared `Entity<WorkspaceMeta>` (or `ConnectionState`) read by both `WorkspaceCard` and `Shell`, eliminating `AppRoot::open_workspace_changed`'s dual pushes (`app_root.rs:929-945`) and stale `runtime_name`.

---

## 4. `CommandSlot`, Fixing `RunSheet` Leak & Bounded `RemoteRunner` Channels

### 4.1 Shared `CommandSlot<K>` / `CommandMap<K>` (`crates/app/src/views/command_slot.rs`)

Replaces the 17 duplicated command/timeout/disconnect implementations across 11 view modules:

```rust
pub enum CommandOutcome<T> {
    Answered(T),
    Error(LinkError),
    TimedOut,
    Disconnected,
}

pub struct CommandSlot<K = ()> {
    in_flight: Option<(K, Task<()>, oneshot::Sender<()>)>,
}
```

- Races the command future against `cx.background_executor().timer(timeout)` and a `oneshot::Receiver<()>` disconnect signal; always captures `WeakEntity<V>` (never strong entities).
- Explicitly distinguishes `TimedOut` vs `Disconnected` (required by `SettingsSecrets` where timeout keeps `CHECK_GOES_ON_TEXT` while disconnect shows `DAEMON_SILENT_TEXT`).
- Subscribes to `ConnectionState`'s `ConnectionEvent::Dropped` once per view to trigger `give_up()` or `cancel()`, deleting the manual `self.connection: Connection` shadow field from all views.
- `CommandMap<K: Eq + Hash>` covers multi-flight views (`AgentsPane::closing`, `ToolTable::in_flight`).

### 4.2 Fixing `RunSheet` Detached Strong-Entity Leak (`views/run_sheet.rs:484-503`)

Replace `let sheet = cx.entity(); cx.spawn_in(...).detach()` with a shell-owned `ShellCommandHost` (storing `Vec<Task<()>>`, pruned on completion and dropped on `Shell::shut_down` / Workspace switch):
- Capture `WeakEntity<RunSheet>` + `WeakEntity<PluginsState>` + owned `(which: SheetRuns, title: String, key: String)`.
- On completion: if `weak_sheet` is still open, update the sheet; else if `weak_plugins` (same Workspace/Shell) is alive, dispatch `ActionRunsUpserted` and show the window notification without holding `RunSheet` or a dead Workspace alive.

### 4.3 Bounding `RemoteRunner` Channels (`crates/app/src/app_root/runs.rs`)

Preserve the invariant (`remote_runner.rs:72-75`) that `RemoteRunner`'s Tokio thread never blocks waiting on GPUI:
- `read_log` (`L1355`): `mpsc::unbounded_channel()` → `tokio::sync::oneshot::channel()`.
- `run_check` (`L358`): `mpsc::unbounded_channel()` → `mpsc::channel(4)` using `try_send` (at most 2 messages).
- `start_steps` (`L946`): separate finite lifecycle events (`Started`, `Done`, `Failed`, `StepsNews::Done`) on bounded `mpsc::channel(64)` (`try_send`) from high-frequency byte-copy progress (`InstallEvent::Progress(u64)`) on a coalescing `tokio::sync::watch::channel(0u64)` (O(1) memory, zero runner blocking, zero dropped terminal events).

---

## 5. Cross-Platform Portability, Native Window-ID Capture & Panic Removal

### 5.1 Cross-Platform File Permissions, Atomic Replace & Keybindings
- **`atomic_file.rs`, `app_lock.rs`, `workspaces.rs`:** Gate `std::os::unix::fs::*` and `.mode(0o700)` / `.mode(0o600)` behind `#[cfg(unix)]` helpers (`create_private_dir`, `open_private_new`). On `#[cfg(windows)]`, use `tempfile::NamedTempFile::persist` (atomic replace over existing destination, since `fs::rename` fails on Windows when `dest` exists; `tempfile` is already in workspace `Cargo.toml`) and `same_file::is_same_file` (already in `Cargo.lock`) for `workspaces::same_file` instead of Unix `(dev, ino)`.
- **Keybindings (`shell.rs:193-202`, `app_root.rs:148-160`):** Introduce `const PRIMARY_MOD: &str = if cfg!(target_os = "macos") { "cmd" } else { "ctrl" };` and platform-specific quit chords (`cmd-q` on macOS, `alt-f4` on Windows, `ctrl-q` on Linux), avoiding GPUI's panicking `"secondary-"` modifier while remaining native on every OS.

### 5.2 Native Window-ID Capture (`crates/capture`)
- Add `pub window_id: Option<u32>` to `WindowTarget` (`capture/src/lib.rs:24`) and `WindowInfo` (`L66`).
- `XcapCapturer::our_window` populates `window_id: window.id().ok()` (`CGWindowID` on macOS, X11 `resource_id` on Linux, `HWND as u32` on Windows — all verified in `xcap = "=0.9.10"`).
- `pick_window` matches exact `(pid, !minimized, window_id == Some(id))` first, falling back to the existing `(width±2, height±2)` heuristic only when `window_id` is `None` (headless tests, Wayland).
- Add `window_id_from_handle(&dyn HasWindowHandle) -> Option<u32>` in `crates/capture`:
  - `Xlib` / `Xcb` / `Win32`: safe extraction directly from `RawWindowHandle`.
  - `AppKit` (`#[cfg(target_os = "macos")]`): one isolated `#[expect(unsafe_code, reason = "...")]` using `objc2-app-kit` (already in `Cargo.lock`) to read `ns_view.window().windowNumber() as u32` (requires `unsafe_code = "deny"` in `crates/capture/Cargo.toml` ONLY `[my call]`, keeping `crates/app` 100% `forbid(unsafe_code)`).

### 5.3 Build-Time Token Validation & Library Panic Elimination
- **`crates/theme/build.rs`:** Add `serde`, `serde_json`, `thiserror` as `[build-dependencies]` (already in workspace) and run `ThemeSet::load_dir` + `validate::validate` at compile time, emitting `cargo:error=` on any invalid/out-of-gamut token. Update `ThemeSet::native` to return `Result<Option<NativeTheme>, OutOfGamut>` and clamp `NativeTheme::agent_color` instead of `.expect("achromatic colors are in gamut")` (`native.rs:37`).
- **Library panic / exit cleanup:**
  - `crates/app/src/lib.rs:195-235`: `smithagents_app::run(...) -> Result<(), AppError>` instead of calling `std::process::exit(0/1)`; `crates/host-desktop/src/main.rs` owns process exit codes.
  - `link.rs:508,531` & `remote_runner.rs:43,59`: return `Result<..., io::Error>` / `LinkStartError` instead of `.expect(...)` on Tokio runtime build and thread spawn (`AppRoot.runner` is already `Option<RemoteRunner>`).
  - `workspaces.rs:354,648,1566`: add `RemoteHome::default_remote()` constructor and structurally non-empty `WorkspaceList { local: Workspace, others: Vec<Workspace> }` and `Workspace { first_runtime: RuntimeEntry, more_runtimes: Vec<RuntimeEntry> }`.
  - `theme_adapter.rs:212,233`: return `Result<String, serde_json::Error>` from `theme_set_json`.
  - `view_models.rs:620`: replace `SettingsSection::index` linear `.expect()` with an exhaustive `match self`.
  - `crates/core/src/palette.rs:33`: validate `agent-palette.json` at build time in `crates/core/build.rs`.

---

## 6. Migration & Blast Radius

| Crate / Path | Change Summary |
|---|---|
| `crates/app/src/persistence.rs` (new) | Background coalescing `PersistenceWorker` + async `flush_async` on quit. |
| `crates/app/src/{atomic_file,app_lock,workspaces}.rs` | `#[cfg(unix)]` perms, Windows atomic replace, non-empty `WorkspaceList`/`Workspace`. |
| `crates/app/src/{shell_state,shell,app_root}.rs` | Split into 7 domain GPUI entities, pure `render()`, single-source `ChromeState`, async `DaemonLink`/`RemoteRunner` teardown. |
| `crates/app/src/views/{command_slot.rs,run_sheet.rs,settings/*}` | Shared `CommandSlot`/`CommandMap`/`ShellCommandHost`, 5 child settings views, fix `RunSheet` strong-entity leak. |
| `crates/app/src/app_root/runs.rs` | Replace 3 `mpsc::unbounded_channel()` with `oneshot` / bounded `mpsc` + `watch<u64>`. |
| `crates/app/src/lib.rs`, `crates/host-desktop/src/main.rs` | Return `Result<(), AppError>` instead of `std::process::exit`. |
| `crates/capture` | `window_id: Option<u32>` exact matching + `window_id_from_handle`. |
| `crates/theme` | Compile-time `validate::validate` in `build.rs`; fallible `native()`. |

---

## 7. Testing & Verification Plan

1. **Persistence ordering & coalescing tests:** Unit tests verifying latest-wins coalescing per file, FIFO ordering across files, `write_confirmed` durability barrier, error propagation, and `flush_async` completeness on shutdown.
2. **Non-blocking teardown & Workspace switch tests:** Verify rapid Workspace switch does not block the foreground executor while a slow mock `DaemonLink` shuts down; verify same-Workspace `reopen` / `start_steps` awaits full stop before starting.
3. **Render isolation & pure-render tests (`#[gpui_kit::test]`):** Assert `SecretsState` notification does not wake `AgentsPane`/`IntentsPane`; assert `Shell::render` and `SettingsPane::render` trigger zero child `cx.notify()` calls.
4. **`CommandSlot` & `RunSheet` leak tests:** Verify `RunSheet` drops immediately when closed while a command is in flight, and switching Workspaces cancels in-flight sheet commands with zero stale notifications into the new Workspace.
5. **Bounded progress channel tests:** Flood 10,000 `InstallEvent::Progress` updates from `RemoteRunner` while foreground is paused; verify O(1) memory, zero runner stall, and delivery of latest byte count + terminal `Done`.
6. **Capture & build-time theme tests:** `pick_window` prefers exact `window_id` over two identically sized windows of the same PID; `crates/theme/build.rs` fails compilation on an intentionally malformed/out-of-gamut fixture token; `cargo check --target x86_64-pc-windows-gnu` (or CI Windows check) verifies zero unconditional Unix imports.

---

## 8. Owner Decisions to Check (`[my call]`)

1. **Isolated `unsafe` in `crates/capture` for macOS `CGWindowID` (5.2):** Reading `NSView.window.windowNumber` from `AppKitWindowHandle` requires 1 `#[expect(unsafe_code)]` block inside `crates/capture` (with `unsafe_code = "deny"` on `crates/capture` only). Alternative: keep `crates/capture` `unsafe_code = "forbid"` on macOS and accept frame-size matching until GPUI exposes `window_number()` directly.
2. **Quit flush deadline (2.1):** Bounding `PersistenceWorker::flush_async` to `2s` on app quit so a wedged filesystem cannot hang exit indefinitely.
3. **Cross-platform target scope (5.1):** Make `crates/app` compile cleanly on Linux & Windows now (`#[cfg(unix)]` + `tempfile::persist` + `PRIMARY_MOD`) while keeping macOS as the primary tested desktop tier for v1.
