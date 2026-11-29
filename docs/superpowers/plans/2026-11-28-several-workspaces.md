# Several Workspaces Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** The app keeps a list of Workspaces on this computer, opens one at a time with its own daemon and its own app files, and switches between them from a card at the top of the left pane and a start page, without being restarted.

**Architecture:** A new root view, `AppRoot`, sits above the shell. It owns the list (`app-workspaces.json`), the one web engine, the start page and the one `Shell`, which it builds for the open Workspace and drops on a switch. Each shell reaches the engine through `ShellTabs`, an adapter that numbers tabs from the engine's one counter and closes only its own tabs, so the shell and its `TabManager` keep their shape. A Workspace other than `local` keeps its daemon home and its app files in `<app home>/app-workspaces/<id>/`.

**Tech Stack:** Rust stable, edition 2021; GPUI through `gpui-kit` (headless tests with `#[gpui_kit::test]`); serde, serde_json and uuid, already dependencies of `smithagents-app`.

**Spec:** `docs/superpowers/specs/2026-11-28-workspaces-and-remote-runtimes-design.md`, plan 1 of its "Suggested split into plans". Read "Words", "The Workspaces the app knows", "One Workspace open at a time", "The Workspace card", "The start page" and "How it is tested" before any task. Plan 2 (a remote daemon) and plan 3 (install over SSH) follow on this branch.

## Global Constraints

### Words and the repository

- The product is SmithAgents; the older name "singularity" is never used. The grouping is a **Workspace**, never a "Space"; Cargo's is a "Cargo workspace", in full. The owner's own command-line tools are never named in anything committed.
- The repository is public: no personal names, emails, tokens, home-directory paths or private repository names in code, tests, fixtures, comments or docs. Paths in docs are `/path/to/...`.
- Work only in `.worktrees/remote-runtimes` on `feat/remote-runtimes`. Never push, open a pull request, run `gh`, merge, force, amend, `git reset --hard` or a bare `git stash`. Never install anything. Never stop or signal a process you did not start.
- `unsafe` is forbidden. Plain English in comments, docs and messages, in the voice of the surrounding code.
- The daemon's token is never logged and never put in a URL. The app stores no credential: `app-workspaces.json` holds no token, fingerprint, password or key, and nothing that holds one is serialized into it.

### What this plan does not touch

- No database migration. `smithagents_core::PROTOCOL` stays 4 (`main`'s). No new crate dependency.
- Nothing in `crates/core`, `crates/client` or `crates/server` changes: `ensure_daemon_with` already starts a daemon for any home. `LinkConfig` keeps its shape (plan 2 changes it).
- Not edited here: `crates/app/src/views/status_bar.rs`, `crates/app/src/views/settings/agent_defaults.rs`, `crates/app/src/link.rs`, `crates/app/src/model.rs`.
- **Files this plan and C1's app plan (resource and usage limits, `feat/resource-limits`) both edit:** `crates/app/src/view_models.rs` (here only `connection_banner`, `banner_text`, `status_to_show`), `crates/app/src/shell_state.rs`, `crates/app/src/shell.rs` (here only `ShellOptions`, `Shell::shut_down`, `Shell::focus`, `Shell::set_workspace_card`, the left pane in `Shell::render`, `app_menus`), `crates/app/tests/view_models.rs`, `crates/app/tests/status_bar.rs`. Keep edits there to what the task names; whichever merges second rebases.
- New view models go in a new `crates/app/src/workspace_vm.rs`, not in `view_models.rs`.

### Workspaces: files, names, limits

- **App home**: `SMITHAGENTS_HOME` or `~/.smithagents` (`smithagents_core::daemon::home_from_env`), made absolute as `host-desktop` does today.
- **`<app home>/app-workspaces.json`**, written atomically with mode 0600 through `crate::atomic_file::write_private`:
  ```json
  { "version": 1,
    "last_opened": "7c0e6c1e-6f0b-4c53-9d0b-1f6f0f5e2a11",
    "workspaces": [
      { "id": "local", "name": "Local", "runtime": { "kind": "local" } },
      { "id": "7c0e6c1e-6f0b-4c53-9d0b-1f6f0f5e2a11", "name": "Studio", "runtime": { "kind": "local" } } ] }
  ```
- The entry `local` always exists, cannot be removed, and is today's Workspace: its folder and daemon home is the app home. A file without it gets it back, first, named `Local`.
- Every other entry has a UUID id (v4, lower-case, hyphenated) and the folder `<app home>/app-workspaces/<id>/` (mode 0700). For a local runtime that folder is the daemon home.
- Per-Workspace app files, in the Workspace's folder: `app-state.json` and the feedback draft (`feedback/draft/`). Shared by all, in the app home: `app-layout.json`, `app-window.json`, `app-settings.json`.
- A name is 1 to 60 characters (`char`s) after trimming, and is stored trimmed. Names need not be unique.
- An entry whose `runtime.kind` this version does not know is kept in the file exactly as read, listed with `Needs a newer SmithAgents`, never opened and never edited; it may be removed.
- A key this version does not know, at the top of the file, on an entry of a known kind or inside its `runtime`, is kept and written back with its value in its place; `crates/app/Cargo.toml` names serde_json's `preserve_order` for it (a feature of a crate already used, not a new crate).
- A file that was read and could not be understood is renamed to `app-workspaces.json.unreadable`, the list starts over with `local`, and the status bar says `The list of Workspaces could not be read. It was set aside as app-workspaces.json.unreadable.` (the start page says it too, for the whole run). A file that cannot be read at all (its permissions, an I/O error) is held where it is, as a failed set-aside is (Decision 8).
- At launch the app opens `last_opened` when it names a Workspace this version opens, else `local`. Launching writes nothing to the list, but for setting aside a file it could not understand; it creates and holds `<app home>/app.lock`, an empty file (Decision 14). `last_opened` is written when the owner opens or creates a Workspace.
- **Removing a Workspace removes it from the list only. Nothing on disk is deleted.**

### Texts, exactly

| Where | Text |
|---|---|
| Banner, connecting / reconnecting | `Connecting to <name>…`, `Reconnecting to <name>…` (the link's error on a second line, as today) |
| Page heading and sentence | `Workspaces`; `A Workspace groups repositories, agents, a queue and routines with the runtime they run on.` |
| Row | the name; `This computer`; `Open`, or `Back to it` on the open Workspace; `Needs a newer SmithAgents` |
| Page's way back | `Back to <name>` (and Escape) |
| Row menu | `Edit…`, `Remove…`; on the open Workspace both disabled under `Open another Workspace first.` |
| New | button `New Workspace`; fields `Name`, `Where it runs` with `This computer`; buttons `Create Workspace`, `Cancel`; refusal `Enter a name` |
| Remove | title `Remove <name> from this app?`; text `Its folder, <folder>, stays on disk with its intents and chats. Work it has queued keeps running until it is done.`; buttons `Remove`, `Cancel` (Cancel is the default) |
| Card menu | the Workspaces this version opens, the open one checked, then `New Workspace…` and `Workspaces…` |
| App menu | `Workspaces…` only, ⇧⌘O (`cmd-shift-o`) |
| Status bar | `The list of Workspaces could not be read. It was set aside as app-workspaces.json.unreadable.` |

Sentences the design does not quote, written for this plan in the app's voice: `A name has at most 60 characters.`; `Could not save the list of Workspaces: <error>`; `Could not create the folder <folder>: <error>`; `The list of Workspaces could not be read or set aside (<error>). Changes to the list are not saved.`; for an entry of a newer kind, `Nothing on disk is deleted.`; the edit form's title `Edit <name>` and its button `Save`.

### Tests

- Each task says which kind it uses. **Pure**: no GPUI, like `tests/tabs.rs` and `tests/view_models.rs`. **Headless**: `#[gpui_kit::test]` on GPUI's test platform, like `tests/shell_ui.rs`: no real window, nothing drawn on screen.
- No test in this plan starts a daemon. A test that needs a running link gives it a daemon path that does not exist and a backoff of 3600 s, as `the_link_error_is_polled_only_while_disconnected` (`tests/shell_ui.rs`) does; the link fails to start it on its own thread.
- Tests never run a real `gh`, `claude`, `git` host, `ssh`, `mise` or `agent-browser`; never use the network beyond loopback; never capture the screen, list windows, open a native dialog or launch the app. `native_file_picker` and `XcapCapturer` are only ever built in `run`.
- Kit names are imported one by one in headless tests (a glob import brings in GPUI's `test` attribute).

### The full check and commits

- The last step of every task, from the worktree root, in the foreground: `bash ../../.superpowers/roadmap/gate.sh "$PWD"` (the roadmap's gate script, in the root checkout). Before starting it, `pgrep -fl 'cargo test --workspace'`, and wait for any other to end. Judge it by `cargo test exit 0` and the clippy, fmt and themegen exits of 0, and no test `smithagentsd` listed, never by pass counts. Known flakes (not yours to fix): the `smithagents-plugin-protocol` lib tests aborting inside `stabby` under load, wall-clock tests in `crates/server/tests/claude_harness.rs`, `a_command_sees_no_smithagents_variable`. Unclean only because of one: run the whole gate again and record both verdicts; three unclean runs in a row: stop and report BLOCKED.
- One commit per task, message in the style of `git log` (`feat(app): …`), a body that says what changed and why, ending with the co-author trailer your session gives.

## Review Focus

1. **A switch that leaks the Workspace it leaves**: its link thread still running, a chat page still open on the engine, or an answer to one of its commands landing after the switch. Pinned in Task 4 (`switching_drops_the_first_shell_and_stops_its_link`, `switching_closes_the_first_workspaces_tabs_and_never_reuses_an_id`, `a_feedback_upload_cut_off_by_a_switch_leaves_its_draft`).
2. **A damaged or hand-edited `app-workspaces.json`**: not JSON, another version, no `local`, an unknown kind, two entries with one id, an id such as `../x` that would be a path outside `<app home>/app-workspaces`. Pinned in Task 2 (`an_unreadable_file_is_set_aside_and_the_list_starts_over`, `a_workspace_folder_never_leaves_the_workspaces_folder`).
3. **Removing deletes something**, or removes the open Workspace or `local`. Pinned in Task 7 (`removing_a_workspace_deletes_nothing_on_disk`, `the_open_workspace_cannot_be_edited_or_removed_and_local_is_never_removed`).
4. **The engine's lifecycle**: attached once, shut down once at quit with nothing after it, chat pages hidden under the start page and shown again at the current rectangle, no tab id reused. Pinned in Tasks 1, 4 and 5.
5. **A list that cannot be written or set aside is lost**: a failed set-aside must never be followed by a write over the unreadable file, and a failed save must open nothing. Pinned in Task 2 (`a_list_that_cannot_be_set_aside_is_never_written_over`) and Task 6 (`a_list_that_cannot_be_saved_opens_nothing`).

## Decisions made while planning

1. **Headless GPUI tests count as "no window".** The app's view tests already run on GPUI's test platform, which draws nothing on screen; the brief's "never open a window" is read as "never a real one". Everything that can be is pure (`workspaces.rs`, `engine.rs`, `workspace_vm.rs`). Cost if wrong: the switching, page and card tests would need another harness.
2. **The tab adapter renumbers.** `ShellTabs` maps each shell's own tab ids to engine ids from one counter, so `TabManager` and `Shell` keep their code and every existing tab test stands. The shell treats the adapter as its host: its `attach` answers the engine's one attach, its `shutdown` closes only that shell's tabs. Cost if wrong: none outside `engine.rs`.
3. **The shell factory takes only the folder** (`FnMut(&Path) -> ShellOptions`); `AppRoot` sets the engine adapter and the Workspace's name itself. Local runtimes need nothing else; plan 2 widens it to the Workspace when the runtime matters.
4. **`run` takes an `AppConfig`** (app home, daemon path, version) instead of a `LinkConfig`, and `lib.rs` gains `shell_options(app, folder)`, the one place a Workspace's paths are decided.
5. **No first repository in this plan's form**, although the design's form has one: the design's split puts "the first repository of the form" in plan 3. "Where it runs" is a line reading `This computer`; plan 2 makes it the two-way choice.
6. **`local` has no `Remove…`** in its row menu (rather than a disabled item). An entry of a newer kind has no `Open` and no `Edit…`, only `Remove…`, with `Nothing on disk is deleted.` as its text. The card's menu lists only Workspaces this version opens.
7. **What else makes `app-workspaces.json` unreadable:** a `version` other than 1, an id that is neither `local` nor a canonical UUID, two entries with one id, `local` with a runtime other than local, and an entry of a known kind without a non-blank name. Ids are therefore always safe as folder names. A file of a later version is set aside rather than half-read. Cost if wrong: an owner going back to an older app finds the list set aside, not lost.
8. **A set-aside that fails** (the rename is refused) leaves the file where it is, says so in the status bar, and the list is not saved for the rest of the run, so the unreadable file is never written over. A file that cannot be read at all (its permissions, an I/O error) is held the same way, without a set-aside: it may be a good list. A create on a held list is refused before any folder is made.
9. **Create makes the folder** `<app home>/app-workspaces/<id>/` with mode 0700 (and `app-workspaces/` with 0700 if missing) before the shell opens, so the daemon's own `create_dir_all` never makes `app-workspaces/` with the default mode.
10. **The card's dot fails only on an error banner** (another daemon version runs), the one failure that stops a local link from retrying; anything else is "connecting".
11. **A status about the list outlasts the connection**: `ShellState::set_lasting_status` keeps it when the connection comes up, as the page-origin error already is.
12. **The update check runs once per shell.** With `NoUpdater` nothing shows; when an updater lands it moves to `AppRoot`.
13. **The gate's path is relative** (`../../.superpowers/roadmap/gate.sh`), because this plan is committed to a public repository.

Decisions made while building (Tasks 6 to 8 and the fix wave):

14. **A second app process has a read-only list.** Every open, switch and create saves the whole list, so `run` takes `<app home>/app.lock` (`crate::app_lock`) before the list is read and holds it until the process ends. A process that finds it held elsewhere reads and shows the list and switches Workspaces, but saves nothing, refuses a create, a rename and a remove, never sets a file aside, and says `SmithAgents is already open on this computer. Changes to the list of Workspaces are not saved in this window.` in its status bar and on its page. A lock that cannot be taken at all (`AppLock::Unavailable`) guards nothing, as before. Cost: the second process stays read-only after the first quits, and its sentence is then untrue until it is opened again.
15. **A create makes the folder, then saves.** The folder (`<app home>/app-workspaces/<id>/`, 0700) is made first, then the list is saved with the entry, then the Workspace opens. A folder that cannot be made takes the entry back out; a failed save takes it back out and removes the folder this call made while it is still empty. No failure leaves an entry without a folder, or a folder of this call without an entry. Cost: none known; the design's "saves the entry first" now applies to an SSH Workspace's install steps only.
16. **Choosing the form that is already open keeps it; choosing another replaces it.** The card's `New Workspace…` while the New form is open, and `Edit…` on the row whose Edit form is open, keep the form and what was typed, and focus it (⇧⌘O keeps whichever form is open, too). `Edit…` over the New form, and `New Workspace…` over an Edit form, take the open form's place, and what was typed in it is gone.
17. **Names are shown through one function**, `workspace_vm::shown_name_or_id`: the name trimmed, on one line and cut to 60 characters, or the id when nothing of it is left. The rows, the page's way back, the card, the banner, the status texts, the Edit form's title and the remove question all show it. The Edit form's field gets `shown_name` alone (empty then), so Save never stores an id as a name.
18. **The list is `app-workspaces.json` and the folders are under `app-workspaces/`** (the set-aside file `app-workspaces.json.unreadable`). The app home can be shared with an older tool that keeps a `workspaces.json` of another shape and a `workspaces/` folder; with those names the first launch would have set its file aside and later made folders in its folder. Every other file of this app in the home is named `app-…`. The app never reads, renames, writes, lists or creates `workspaces.json` or `workspaces/`. No migration: no build with the old names was released.

---

### Task 1: Lift the web engine above the shell

No behaviour change: one Workspace, the app home, as today. Only who owns the engine moves. Tests: pure (`tests/engine.rs`) and headless (`tests/app_root.rs`).

**Files:**
- Create: `crates/app/src/engine.rs`, `crates/app/src/app_root.rs`
- Modify: `crates/app/src/lib.rs` (the two modules; `open_main_window` opens an `AppRoot` whose factory returns today's `ShellOptions`), `crates/app/src/shell.rs` (`Shell::shut_down`; the `on_app_quit` and `on_release` hooks call it), `crates/app/src/shell_state.rs` (`stop_link`)
- Test: `crates/app/tests/engine.rs`, `crates/app/tests/app_root.rs`, `crates/app/tests/common/root.rs` (new, and `pub mod root;` in `tests/common/mod.rs`)

**Interfaces:**
- Consumes: `TabManager`, `TabHostFactory` and `ShellOptions` as they are; `CenterTabHost`, `HostError`, `TabId`, `TabSpec`.
- Produces:
  ```rust
  // crates/app/src/engine.rs: GPUI-free, like tabs.rs
  /// The window's one web engine, shared by the shells built on it.
  #[derive(Clone)]
  pub struct Engine { /* Rc<RefCell<..>>: the host, the first attach result, the next engine TabId, shut down */ }
  impl Engine {
      pub fn new(host: Box<dyn CenterTabHost>) -> Self;
      /// Attaches the host once; every later call answers a copy of the first result
      /// (the same variant; `HostError::Serialize` becomes `HostError::Engine` with its text).
      pub fn attach(&self, window: &dyn HasWindowHandle) -> Result<(), HostError>;
      pub fn shell_host(&self) -> ShellTabs;
      /// Shuts the host down, once; no call reaches it afterwards.
      pub fn shutdown(&self);
      pub fn is_shut_down(&self) -> bool;
  }
  /// One shell's host on the engine. `attach` is `Engine::attach`. `open` gives the tab the
  /// engine's next id (from 1, never reused, also when the host refuses it) and keeps the
  /// shell's id -> engine id; `close` and `show` translate (an unknown id: nothing);
  /// `set_bounds`, `push_theme`, `open_external` pass through. `shutdown` closes on the host
  /// every tab of this shell still open, oldest first, and never shuts the host down. Once
  /// the engine is shut down nothing reaches the host, and `open` answers
  /// `HostError::Engine("the web engine has shut down".into())`.
  pub struct ShellTabs { /* .. */ }
  impl CenterTabHost for ShellTabs { /* .. */ }

  // crates/app/src/app_root.rs
  /// Builds the options of the shell for the Workspace whose folder on this computer is given
  /// (its daemon home and the folder of its app files).
  pub type ShellFactory = Box<dyn FnMut(&Path) -> ShellOptions>;
  pub struct AppRootOptions {
      pub app_home: PathBuf,
      /// Builds the engine, once, as the root is built; `None` is `PlaceholderHost`.
      pub tab_host: Option<TabHostFactory>,
      pub shells: ShellFactory,
  }
  /// The main window's root view: the engine, and the one shell.
  pub struct AppRoot { /* .. */ }
  impl AppRoot {
      pub fn new(options: AppRootOptions, window: &mut Window, cx: &mut Context<Self>) -> Self;
      pub fn shell(&self) -> &Entity<Shell>;
      pub fn engine(&self) -> &Engine;
  }

  // crates/app/src/shell.rs
  impl Shell {
      /// Ends this shell's work; harmless to call again. Saves the layout now (a debounced
      /// save is dropped), shuts its tabs down (on `ShellTabs`: closes them on the engine) and
      /// stops its daemon link (the daemon keeps running).
      pub fn shut_down(&mut self, cx: &mut App);
  }

  // crates/app/src/shell_state.rs
  impl ShellState {
      /// Drops the link and the task that pumps its actions: the link thread stops and
      /// commands answer as offline.
      pub(crate) fn stop_link(&mut self);
  }
  ```
- `AppRoot::new` builds the engine from `tab_host`, attaches it to `window`, then builds the shell from `(options.shells)(&app_home)` with its `tab_host` replaced by a factory returning `Box::new(engine.shell_host())`. It draws the shell at full size. Its `on_release` and `on_app_quit` hooks call `shell.shut_down` and then `engine.shutdown()`.
- Test helpers in `tests/common/root.rs`:
  ```rust
  /// Opens the root from `options` in a 1200x800 test window, after `gpui_kit::init` and
  /// `smithagents_app::shell::init` (and, from Task 5, `smithagents_app::app_root::init`).
  pub fn open_root(cx: &mut TestAppContext, options: AppRootOptions) -> (WindowHandle<Root>, Entity<AppRoot>);
  /// A counting engine factory over a shared `RecordingHost`: (factory, host, times built).
  pub fn recording_engine() -> (TabHostFactory, Rc<RefCell<RecordingHost>>, Rc<Cell<usize>>);
  /// A shell factory with no link: each shell is connected (a Snapshot with `agents(folder)`,
  /// then Connected), answers `ui::fake_connection()`, sees a dark `FakeAppearance`, keeps its
  /// layout in `app_home` and its `app-state.json` and draft in its folder. The Vec lists the
  /// folders it was asked for, in order.
  pub fn offline_shells(app_home: &Path, agents: impl Fn(&Path) -> Vec<Agent> + 'static)
      -> (ShellFactory, Rc<RefCell<Vec<PathBuf>>>);
  ```

- [ ] **Step 1: Write the failing tests**

  ```rust
  // crates/app/tests/engine.rs (pure). `engine()` is an Engine over SharedHost<RecordingHost>
  // and its handle; `manager(host)` a TabManager on it; `NoWindow` as in tests/tabs.rs.
  #[test]
  fn the_engine_attaches_once_and_every_shell_hears_the_same_answer() {
      let (engine, host) = engine();
      engine.attach(&NoWindow).unwrap();
      engine.shell_host().attach(&NoWindow).unwrap();
      engine.shell_host().attach(&NoWindow).unwrap();
      assert_eq!(host.borrow().calls(), [HostCall::Attach]);
      // over a host whose attach fails with HostError::Engine("no window"):
      for _ in 0..2 {
          let err = failing.shell_host().attach(&NoWindow).unwrap_err();
          assert_eq!(err.to_string(), "web engine error: no window");
      }
  }

  #[test]
  fn shells_on_one_engine_never_share_a_tab_id() {
      let mut a = manager(engine.shell_host());
      open(&mut a, &mercury);
      a.shutdown();
      let mut b = manager(engine.shell_host());
      open(&mut b, &venus);
      assert_eq!(host.borrow().opened_ids(), vec![TabId(1), TabId(2)]);
      assert_eq!(b.tab_id(venus.id), Some(TabId(1)), "a shell keeps its own numbering");
      assert_eq!(kinds(without_bounds(calls)), ["open 1 Mercury", "show 1", "close 1", "open 2 Venus", "show 2"]);
      // the spec the host got is the shell's but for its id; the boot is the shell's, unchanged
  }

  #[test]
  fn a_shells_shutdown_closes_its_own_tabs_and_never_the_engine() {
      // a opens Mercury (1) and Earth (2); b opens Venus (3)
      a.shutdown();
      assert_eq!(calls_since(before), [HostCall::Close(TabId(1)), HostCall::Close(TabId(2))]);
      b.handle(Effect::FocusCenterTab(venus.id), None, None).unwrap();
      assert_eq!(calls().last(), Some(&HostCall::Show(TabId(3))));
      assert!(!calls().contains(&HostCall::Shutdown));
  }

  #[test]
  fn the_engine_shuts_down_once_and_nothing_reaches_it_after() {
      // a opens Mercury
      engine.shutdown();
      engine.shutdown();
      assert!(engine.is_shut_down());
      assert_eq!(count(HostCall::Shutdown), 1);
      let before = calls().len();
      a.on_bounds(rect(500.0));
      a.set_theme(theme_state(Appearance::Light));
      a.handle(Effect::CloseCenterTab(mercury.id), None, None).unwrap();
      assert!(a.handle(Effect::OpenCenterTab(venus.id), Some(&venus), conn()).is_err());
      a.shutdown();
      assert_eq!(calls().len(), before);
  }
  ```

  ```rust
  // crates/app/tests/app_root.rs (headless)
  #[gpui_kit::test]
  fn the_root_builds_the_engine_once_and_one_shell_on_it(cx: &mut TestAppContext) {
      // recording_engine(); offline_shells giving Mercury
      assert_eq!(built.get(), 1);
      assert_eq!(*folders.borrow(), vec![app_home.clone()]);
      assert_eq!(host.borrow().calls(), [HostCall::Attach]);
      // dispatch OpenTab(Mercury) on root.shell()'s state:
      assert_eq!(host.borrow().opened_ids(), vec![TabId(1)]);
  }

  #[gpui_kit::test]
  fn closing_the_window_closes_the_tabs_then_shuts_the_engine_down_once(cx: &mut TestAppContext) {
      // Mercury's tab open; `state` is a weak handle on the shell's state
      cx.update_window(window.into(), |_, window, _| window.remove_window()).unwrap();
      cx.run_until_parked();
      let calls = without_bounds(host.borrow().calls().to_vec());
      assert_eq!(calls[calls.len() - 2..], [HostCall::Close(TabId(1)), HostCall::Shutdown]);
      assert!(state.upgrade().is_none());
      cx.quit();
      assert_eq!(shutdowns(&host), 1);
  }

  #[gpui_kit::test]
  fn quitting_with_the_window_open_shuts_the_engine_down_once(cx: &mut TestAppContext) {
      cx.quit();
      assert_eq!(shutdowns(&host), 1);
      assert_eq!(host.borrow().calls().last(), Some(&HostCall::Shutdown));
  }

  #[gpui_kit::test]
  fn quit_saves_the_shells_layout(cx: &mut TestAppContext) {
      // the left pane set Compact (its save still debounced), then Quit dispatched
      assert_eq!(saved_left_pane(&LayoutStore::new(&app_home).load().unwrap()).map(|l| l.mode),
                 Some(LeftPaneMode::Compact));
  }

  #[gpui_kit::test]
  fn an_engine_that_cannot_attach_is_said_in_the_status_bar(cx: &mut TestAppContext) {
      // the engine's host fails attach with HostError::Engine("no window")
      assert_eq!(status_text(cx, &root), "Chats cannot show: web engine error: no window");
  }

  #[gpui_kit::test]
  fn shutting_a_shell_down_stops_its_link_and_does_it_once(cx: &mut TestAppContext) {
      // Shell::new directly (common::ui::open_shell_options) with a RecordingHost and a
      // LinkConfig whose daemon does not exist, backoff 3600 s
      shell.update(cx, |shell, cx| shell.shut_down(cx));
      shell.update(cx, |shell, cx| shell.shut_down(cx));
      assert!(state.read_with(cx, |state, _| state.link().is_none()));
      assert_eq!(shutdowns(&host), 1, "a shell built alone still owns its host");
  }
  ```

- [ ] **Step 2: Run them and see them fail to compile** — `cargo test -p smithagents-app --test engine 2>&1 | head -20`. Expected: `could not find engine in smithagents_app`.

- [ ] **Step 3: Write `engine.rs`** as under Interfaces. One `Rc<RefCell<..>>` state; `ShellTabs` keeps its own `Vec<(TabId, TabId)>` of open tabs (shell id, engine id) so `shutdown` closes them oldest first.

- [ ] **Step 4: `Shell::shut_down` and `ShellState::stop_link`.** `shut_down` sets `pending_save = None`, calls `save_layout`, `shut_down_tabs`, and `state.update(cx, |state, _| state.stop_link())`. The `on_app_quit` and `on_release` hooks call `shut_down` instead of their own three lines.

- [ ] **Step 5: `AppRoot` and `lib.rs`.** `open_main_window` keeps the window placement code and opens `AppRoot::new(AppRootOptions { app_home: link.home.clone(), tab_host: Some(tab_host), shells })`, where `shells` returns the `ShellOptions` it builds today (every field as now; the `LinkConfig`, the stores and the feedback options built afresh per call). Module docs of `lib.rs`, `shell.rs` (its paragraph on the engine) and `app_root.rs` say who owns the engine now.

- [ ] **Step 6: Run the new tests, then `tabs`, `tabs_ui`, `menu_and_keys` and `shell_ui` unchanged** — `cargo test -p smithagents-app --test engine --test app_root --test tabs --test tabs_ui --test menu_and_keys --test shell_ui`. Expected: all pass; no existing test was edited.

- [ ] **Step 7: Run the gate.** Expected: clean.

- [ ] **Step 8: Commit** — `refactor(app): the web engine moves above the shell, under a root view`.

---

### Task 2: The list of Workspaces and its file

Tests: pure (`tests/workspaces.rs`). Nothing uses the list yet.

**Files:**
- Create: `crates/app/src/workspaces.rs`
- Modify: `crates/app/src/lib.rs` (`pub mod workspaces;`), `crates/app/src/atomic_file.rs` (its doc lists `app-workspaces.json`)
- Test: `crates/app/tests/workspaces.rs`

**Interfaces:**
- Produces:
  ```rust
  pub const LOCAL_NAME: &str = "Local";
  pub const WORKSPACES_FILE: &str = "app-workspaces.json";
  pub const SET_ASIDE_FILE: &str = "app-workspaces.json.unreadable";
  pub const LIST_SET_ASIDE_TEXT: &str =
      "The list of Workspaces could not be read. It was set aside as app-workspaces.json.unreadable.";
  pub const MAX_NAME_CHARS: usize = 60;

  /// `local`, or a UUID in canonical form (lower-case, hyphenated): always safe as a folder name.
  #[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
  #[serde(try_from = "String", into = "String")]
  pub struct WorkspaceId(String);
  impl WorkspaceId {
      pub fn local() -> Self;
      /// A new UUID v4.
      pub fn random() -> Self;
      pub fn parse(text: &str) -> Option<Self>;
      pub fn is_local(&self) -> bool;
      pub fn as_str(&self) -> &str;
  }
  impl fmt::Display for WorkspaceId { /* as_str */ }

  #[derive(Debug, Clone, PartialEq, Eq)]
  pub enum Runtime { Local }                  // plan 2 adds Ssh
  #[derive(Debug, Clone, PartialEq, Eq)]
  pub struct Workspace { pub id: WorkspaceId, pub name: String, pub runtime: Runtime }
  impl Workspace { pub fn local() -> Self; }  // id local, name LOCAL_NAME, Runtime::Local

  #[derive(Debug, Clone, PartialEq)]
  pub enum Entry {
      Known(Workspace),
      /// A kind this version does not know, kept exactly as read.
      Newer { id: WorkspaceId, name: String, raw: serde_json::Value },
  }
  impl Entry { pub fn id(&self) -> &WorkspaceId; pub fn name(&self) -> &str; }

  #[derive(Debug, Clone, PartialEq)]
  pub struct WorkspaceList { /* last_opened: Option<WorkspaceId>, entries: Vec<Entry> */ }
  impl WorkspaceList {
      pub fn local_only() -> Self;
      pub fn entries(&self) -> &[Entry];
      /// A Workspace this version opens.
      pub fn workspace(&self, id: &WorkspaceId) -> Option<&Workspace>;
      /// `last_opened` when it is a Workspace this version opens, else local.
      pub fn at_launch(&self) -> &Workspace;
      pub fn set_last_opened(&mut self, id: &WorkspaceId);
      /// Appends a local Workspace with a new id; `name` as given (the form trims it).
      pub fn add_local(&mut self, name: String) -> WorkspaceId;
      /// Known entries only; false otherwise.
      pub fn rename(&mut self, id: &WorkspaceId, name: String) -> bool;
      /// Never `local`; false when it was not removed.
      pub fn remove(&mut self, id: &WorkspaceId) -> bool;
  }

  /// The app home for `local`; `<app home>/app-workspaces/<id>` for any other.
  pub fn workspace_folder(app_home: &Path, id: &WorkspaceId) -> PathBuf;

  pub struct LoadedList { pub list: WorkspaceList, pub notice: Option<String> }
  pub struct WorkspacesStore { /* app_home, held: bool */ }
  impl WorkspacesStore {
      pub fn new(app_home: &Path) -> Self;
      pub fn path(&self) -> PathBuf;
      /// Never fails. Missing file: local alone, no notice, nothing written. Unreadable: renamed
      /// to SET_ASIDE_FILE, local alone, notice LIST_SET_ASIDE_TEXT; when the rename fails, the
      /// file stays, the notice is "The list of Workspaces could not be read or set aside
      /// (<error>). Changes to the list are not saved." and `save` refuses from then on.
      pub fn load(&mut self) -> LoadedList;
      /// Atomic, 0600, through `atomic_file::write_private`.
      pub fn save(&self, list: &WorkspaceList) -> io::Result<()>;
  }
  ```
- Reading, beyond the Global Constraints' shape: unreadable when the text is not JSON of that outer shape, `version` is not 1, an id is not a valid `WorkspaceId`, two entries share an id, `local`'s runtime is not `{"kind": "local"}`, or an entry of kind `local` lacks a non-blank string `name`. An entry whose `runtime.kind` is a string other than `local`, with a valid id and a string name, is `Newer`. A `last_opened` that names no entry is dropped. Writing: `version` 1, `last_opened` (or `null`), and the entries in order, a `Newer` one as its `raw` value.

- [ ] **Step 1: Write the failing tests**

  ```rust
  #[test]
  fn a_missing_file_is_local_alone_and_nothing_is_written() {
      let loaded = WorkspacesStore::new(home.path()).load();
      assert_eq!(loaded.notice, None);
      assert_eq!(loaded.list.at_launch(), &Workspace::local());
      assert_eq!(loaded.list.entries().len(), 1);
      assert!(!home.path().join(WORKSPACES_FILE).exists());
  }

  #[test]
  fn the_list_round_trips_and_is_private() {
      let mut list = WorkspaceList::local_only();
      let studio = list.add_local("Studio".into());
      list.set_last_opened(&studio);
      store.save(&list).unwrap();
      assert_eq!(mode(&store.path()), 0o600);
      assert_eq!(read_json(&store.path()), json!({"version": 1, "last_opened": studio.as_str(),
          "workspaces": [{"id": "local", "name": "Local", "runtime": {"kind": "local"}},
                         {"id": studio.as_str(), "name": "Studio", "runtime": {"kind": "local"}}]}));
      assert_eq!(store.load().list, list);
      assert_eq!(WorkspaceId::parse(studio.as_str()), Some(studio));
  }

  #[test]
  fn a_file_without_local_gets_it_back_first() {
      // workspaces: [Studio] only, last_opened Studio
      assert_eq!(names(&list), ["Local", "Studio"]);
      assert_eq!(list.at_launch().name, "Studio");
  }

  #[test]
  fn an_entry_of_a_newer_kind_is_kept_as_it_is() {
      let newer = json!({"id": B, "name": "build box", "extra": [1, 2],
                         "runtime": {"kind": "ssh", "destination": "dev@build.example", "port": null}});
      // file: local, newer; last_opened B
      assert!(matches!(&list.entries()[1], Entry::Newer { name, .. } if name == "build box"));
      assert_eq!(list.at_launch().id, WorkspaceId::local(), "a newer kind is never opened");
      assert!(!list.rename(&id_b, "x".into()));
      list.add_local("Studio".into());
      store.save(&list).unwrap();
      assert_eq!(read_json(&store.path())["workspaces"][1], newer);
  }

  #[test]
  fn an_unreadable_file_is_set_aside_and_the_list_starts_over() {
      for text in [
          "{not json",
          r#"{"version": 2, "workspaces": []}"#,
          r#"{"version": 1, "workspaces": [{"id": "../x", "name": "x", "runtime": {"kind": "local"}}]}"#,
          /* two entries with the id A */
          /* {"id": "local", .. "runtime": {"kind": "ssh"}} */
          /* an entry of kind local whose name is "   " */
          /* A in upper case */
      ] {
          let loaded = WorkspacesStore::new(home).load();
          assert_eq!(loaded.notice.as_deref(), Some(LIST_SET_ASIDE_TEXT), "{text}");
          assert_eq!(fs::read_to_string(home.join(SET_ASIDE_FILE)).unwrap(), text);
          assert!(!home.join(WORKSPACES_FILE).exists());
          assert_eq!(loaded.list, WorkspaceList::local_only());
      }
      // a save afterwards writes a fresh file and leaves the set-aside one as it was
  }

  #[test]
  fn a_list_that_cannot_be_set_aside_is_never_written_over() {
      // app-workspaces.json is "{not json"; app-workspaces.json.unreadable is a folder holding a file,
      // so the rename fails where a write would not
      let mut store = WorkspacesStore::new(home);
      let loaded = store.load();
      assert!(loaded.notice.unwrap().starts_with("The list of Workspaces could not be read or set aside ("));
      assert!(store.save(&loaded.list).is_err());
      assert_eq!(fs::read_to_string(home.join(WORKSPACES_FILE)).unwrap(), "{not json");
  }

  #[test]
  fn a_workspace_folder_never_leaves_the_workspaces_folder() {
      assert_eq!(workspace_folder(home, &WorkspaceId::local()), home);
      let id = WorkspaceId::random();
      assert_eq!(workspace_folder(home, &id), home.join("app-workspaces").join(id.as_str()));
      for text in ["../x", "a/b", "", ".", "LOCAL", "7C0E6C1E-6F0B-4C53-9D0B-1F6F0F5E2A11"] {
          assert_eq!(WorkspaceId::parse(text), None, "{text:?}");
      }
  }

  #[test]
  fn local_is_never_removed_and_the_others_are() {
      assert!(!list.remove(&WorkspaceId::local()));
      assert!(list.rename(&WorkspaceId::local(), "Laptop".into()));
      assert!(list.remove(&studio));
      assert!(list.remove(&newer_id));
      assert_eq!(names(&list), ["Laptop"]);
  }
  ```

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-app --test workspaces 2>&1 | head -20`. Expected: `could not find workspaces`.

- [ ] **Step 3: Write `workspaces.rs`** as under Interfaces: parse through `serde_json::Value` (each entry checked by hand, so a `Newer` keeps its `raw`), and the module doc gives the file's shape and rules.

- [ ] **Step 4: Run the tests.** Expected: pass.

- [ ] **Step 5: Run the gate.** Expected: clean.

- [ ] **Step 6: Commit** — `feat(app): the list of Workspaces and its file`.

---

### Task 3: Launch from the list, each Workspace with its own daemon and app files

Tests: pure (`tests/workspaces.rs`, `tests/view_models.rs`) and headless (`tests/app_root.rs`, and the wording in `tests/shell_ui.rs`, `tests/status_bar.rs`).

**Files:**
- Modify: `crates/app/src/lib.rs` (`AppConfig`, `run`, `shell_options`), `crates/app/src/app_root.rs` (load the list, open at launch, the notice), `crates/app/src/shell.rs` (`ShellOptions::workspace_name`), `crates/app/src/shell_state.rs` (`workspace_name`, `set_lasting_status`), `crates/app/src/view_models.rs` (the three banner functions), `crates/app/src/settings.rs` (`AppSettingsStore::path` becomes `pub`), `crates/host-desktop/src/main.rs`
- Test: `crates/app/tests/workspaces.rs`, `crates/app/tests/app_root.rs`, `crates/app/tests/view_models.rs`, `crates/app/tests/shell_ui.rs` (lines 127, 140, 838), `crates/app/tests/status_bar.rs` (lines 435, 440)

**Interfaces:**
- Consumes: Task 1's `AppRoot`, `ShellFactory`; Task 2's `WorkspacesStore`, `WorkspaceList::at_launch`, `workspace_folder`, `LOCAL_NAME`.
- Produces:
  ```rust
  // lib.rs
  #[derive(Debug, Clone)]
  pub struct AppConfig { pub app_home: PathBuf, pub daemon_bin: PathBuf, pub version: String }
  pub fn run(app: AppConfig,
             tab_host: impl FnOnce(&mut App) -> Box<dyn CenterTabHost> + 'static) -> !;
  /// The shell of the Workspace whose folder is `folder`: its link
  /// (`LinkConfig::new(folder, daemon_bin, version)`), `app-state.json` and the feedback
  /// draft in `folder`, the layout and the appearance settings in the app home. No page
  /// origin, capturer or file picker: `run`'s factory adds those to what this returns.
  pub fn shell_options(app: &AppConfig, folder: &Path) -> ShellOptions;

  // shell.rs
  pub struct ShellOptions { /* .. */
      /// The open Workspace's name, for the banner; `None` is LOCAL_NAME.
      pub workspace_name: Option<String>,
  }

  // shell_state.rs
  impl ShellState {
      pub fn workspace_name(&self) -> &str;
      /// A status that the connection coming up does not clear: it is about the app.
      pub fn set_lasting_status(&mut self, message: StatusMessage, cx: &mut Context<Self>);
  }

  // view_models.rs
  pub fn connection_banner(workspace: &str, connection: &Connection,
                           failure: Option<&LinkFailure>) -> Option<BannerVm>;
  pub fn banner_text(workspace: &str, connection: &Connection,
                     failure: Option<&LinkFailure>) -> Option<String>;
  pub fn status_to_show(workspace: &str, connection: &Connection, failure: Option<&LinkFailure>,
                        transient: Option<&StatusMessage>) -> Option<StatusMessage>;

  // app_root.rs
  impl AppRoot {
      pub fn open_id(&self) -> &WorkspaceId;
      pub fn list(&self) -> &WorkspaceList;
  }
  ```
- `AppRoot::new` loads `WorkspacesStore::new(&app_home)`, opens `list.at_launch()` with the folder `workspace_folder(&app_home, &id)` and `workspace_name = Some(name)`, and hands a notice to the new shell with `set_lasting_status(StatusMessage::error(notice))`. `run` makes `AppConfig`'s factory: `shell_options(&app, folder)` plus the page origin (computed once, as today), `XcapCapturer` and `native_file_picker()`. `host-desktop` builds `AppConfig { app_home, daemon_bin, version: smithagents_core::VERSION.to_owned() }`.

- [ ] **Step 1: Write the failing tests**

  ```rust
  // crates/app/tests/view_models.rs: every "the local daemon" assertion reads "Local", and:
  #[test]
  fn the_banner_names_the_workspace() {
      assert_eq!(banner_text("build box", &Connection::Connecting, None).as_deref(),
                 Some("Connecting to build box…"));
      assert_eq!(banner_text("build box", &Connection::Reconnecting, Some(&failed("refused"))).as_deref(),
                 Some("Reconnecting to build box…\nrefused"));
      assert_eq!(status_to_show("Local", &Connection::Reconnecting, Some(&failed("refused")), None),
                 Some(StatusMessage::info("Reconnecting to Local…: refused")));
      // the version mismatch sentence does not change
  }
  // tests/shell_ui.rs and tests/status_bar.rs: "the local daemon" becomes "Local" (no name given)

  // crates/app/tests/workspaces.rs
  #[test]
  fn a_workspace_keeps_its_daemon_and_its_app_files_in_its_folder() {
      let app = AppConfig { app_home: home.clone(), daemon_bin: "/path/to/smithagentsd".into(),
                            version: "0.1.0".into() };
      let folder = workspace_folder(&home, &WorkspaceId::random());
      let options = shell_options(&app, &folder);
      assert_eq!(options.link.as_ref().unwrap().home, folder);
      assert_eq!(options.app_state.as_ref().unwrap().path(), folder.join("app-state.json"));
      let feedback = options.feedback.as_ref().unwrap();
      assert_eq!(feedback.store.as_ref().unwrap().dir(), folder.join("feedback").join("draft"));
      assert!(feedback.capturer.is_none() && feedback.picker.is_none());
      assert_eq!(options.layout.as_ref().unwrap().path(), home.join("app-layout.json"));
      assert_eq!(options.settings.as_ref().unwrap().path(), home.join("app-settings.json"));
      // and for local, whose folder is the app home, every path is today's
  }

  // crates/app/tests/app_root.rs
  #[gpui_kit::test]
  fn the_app_opens_the_workspace_it_had_open_last(cx: &mut TestAppContext) {
      // app-workspaces.json: local and Studio (id S), last_opened S; the factory is shell_options
      // with a daemon that does not exist, backoff 3600 s, and a dark FakeAppearance
      assert_eq!(root.open_id(), &s);
      // once the link reports its error (wait as the_link_error_is_polled_only_while_disconnected):
      assert!(home.join("app-workspaces").join(s.as_str()).join("run").join("daemon.log").is_file());
      assert!(!home.join("run").exists(), "local's daemon was not started");
      assert!(banner_label.starts_with("Reconnecting to Studio…\ncould not start "));
  }

  #[gpui_kit::test]
  fn a_first_launch_opens_local_and_writes_no_list(cx: &mut TestAppContext) {
      assert_eq!(root.open_id(), &WorkspaceId::local());
      assert_eq!(*folders.borrow(), vec![home.clone()]);
      assert!(!home.join("app-workspaces.json").exists());
  }

  #[gpui_kit::test]
  fn a_last_opened_that_is_gone_opens_local(cx: &mut TestAppContext) {
      // last_opened names an id that no entry has
      assert_eq!(root.open_id(), &WorkspaceId::local());
  }

  #[gpui_kit::test]
  fn an_unreadable_list_is_said_in_the_status_bar_and_stays(cx: &mut TestAppContext) {
      // app-workspaces.json is "{not json"; offline shells (connected)
      assert_eq!(status_text(cx, &root), LIST_SET_ASIDE_TEXT);
      // dispatch ConnectionChanged(Reconnecting), then Connected:
      assert_eq!(status_text(cx, &root), LIST_SET_ASIDE_TEXT);
  }
  ```

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-app --test view_models banner 2>&1 | head -20`. Expected: `banner_text` takes 2 arguments.

- [ ] **Step 3: The banner by name.** The headline is `Connecting to {workspace}…` or `Reconnecting to {workspace}…`; everything else in the three functions is unchanged. `ShellState` keeps `workspace_name` (set in `Shell::new` from the option, `LOCAL_NAME` when `None`) and passes it in `banner` and `status_message`. `set_lasting_status` is `set_status` followed by `status_set_offline = false`.

- [ ] **Step 4: `AppConfig`, `run`, `shell_options`, `host-desktop`**, as under Interfaces. The window placement reads `LayoutStore::new(&app.app_home)`.

- [ ] **Step 5: `AppRoot` opens from the list**, as under Interfaces. `AppRoot` keeps the store and the list.

- [ ] **Step 6: Run the gate.** Expected: clean.

- [ ] **Step 7: Commit** — `feat(app): open the Workspace of last time, with its own daemon and app files`.

---

### Task 4: Switching Workspaces

Tests: headless (`tests/app_root.rs`).

**Files:**
- Modify: `crates/app/src/app_root.rs` (`open_workspace`)
- Test: `crates/app/tests/app_root.rs`; `crates/app/tests/common/feedback_submit.rs` (only if helpers move there, see Step 1)

**Interfaces:**
- Consumes: Task 1's `Shell::shut_down`, `ShellTabs`; Task 3's list in `AppRoot`, `workspace_name`.
- Produces:
  ```rust
  impl AppRoot {
      /// Opens Workspace `id`. Not a Workspace this version opens: nothing (a debug log).
      /// The open one: nothing is rebuilt. Another: records it as last_opened and saves the
      /// list (a failure is an Error status in the new shell: "Could not save the list of
      /// Workspaces: <error>"), shuts the current shell down (`Shell::shut_down`) and drops it,
      /// then builds the new one from the factory with its folder and name (a shell takes the
      /// focus as it is built).
      pub fn open_workspace(&mut self, id: &WorkspaceId, window: &mut Window, cx: &mut Context<Self>);
  }
  ```

- [ ] **Step 1: Write the failing tests.** The list in each test: `local` (agent Mercury) and `Studio` (agent Venus), written to `app-workspaces.json` before the root opens.

  ```rust
  #[gpui_kit::test]
  fn switching_closes_the_first_workspaces_tabs_and_never_reuses_an_id(cx: &mut TestAppContext) {
      // recording engine, offline shells; Mercury's tab open in local
      root.update_in(cx, |root, window, cx| root.open_workspace(&studio, window, cx));
      // Venus's tab opened in Studio's shell
      assert_eq!(kinds(without_bounds(host_calls_after_attach)),
                 ["open 1 Mercury", "show 1", "close 1", "open 2 Venus", "show 2"]);
      assert_eq!(shutdowns(&host), 0);
      cx.quit();
      assert_eq!(shutdowns(&host), 1);
      assert_eq!(host.borrow().calls().last(), Some(&HostCall::Shutdown));
  }

  #[gpui_kit::test]
  fn switching_drops_the_first_shell_and_stops_its_link(cx: &mut TestAppContext) {
      // the factory is shell_options with a daemon that does not exist, backoff 3600 s
      let first = root.read_with(cx, |root, cx| root.shell().read(cx).state().downgrade());
      // open Studio, run_until_parked
      assert!(first.upgrade().is_none(), "the first shell's state, and its link, are gone");
      assert_eq!(root.read_with(cx, |root, _| root.open_id().clone()), studio);
      assert!(!new_state.read_with(cx, |state, _| state.link().unwrap().is_finished()));
  }

  #[gpui_kit::test]
  fn the_layout_is_saved_before_the_next_workspace_opens(cx: &mut TestAppContext) {
      // local's left pane set Compact (its save still debounced); open Studio at once
      assert_eq!(new_state.read_with(cx, |state, _| state.left_pane_mode()), LeftPaneMode::Compact);
  }

  #[gpui_kit::test]
  fn each_workspace_keeps_its_own_app_state(cx: &mut TestAppContext) {
      // in local: set_right_entry(RailEntry::Intents); open Studio
      assert_eq!(right_entry(cx, &root), RailEntry::Settings);
      // open local again
      assert_eq!(right_entry(cx, &root), RailEntry::Intents);
      assert_eq!(AppStateStore::new(&home).load().right_pane, Some(RailEntry::Intents));
      assert_eq!(AppStateStore::new(&studio_folder).load().right_pane, None);
  }

  #[gpui_kit::test]
  fn a_feedback_upload_cut_off_by_a_switch_leaves_its_draft(cx: &mut TestAppContext) {
      // local's shell has a FakeFeedback whose outcomes are never answered by itself; send a
      // draft with one screenshot and the main idea "Fix the zoom" through the Submit screen
      // as tests/feedback_submit.rs drives it (move the helpers it needs into
      // tests/common/feedback_submit.rs unchanged if that is shorter than copying them)
      assert_eq!(fake.outcomes_waiting(), 1);
      // open Studio
      fake.answer_outcome(Ok(outcome_with_issue(sent_id, repo, "https://example.com/issues/1")));
      cx.run_until_parked();
      let draft = home.join("feedback").join("draft");
      assert!(draft.join("draft.json").is_file() && draft.join("submission.json").is_file(),
              "an answer that reached no shell deleted nothing");
      // open local again
      let feedback = root.read_with(cx, |root, cx| root.shell().read(cx).feedback().clone());
      feedback.read_with(cx, |feedback, _| {
          assert!(!feedback.submitting());
          assert_eq!(feedback.draft().main_idea, "Fix the zoom");
          assert!(feedback.pending().is_some(), "Submit sends it again under the same id");
      });
  }

  #[gpui_kit::test]
  fn opening_records_last_opened_and_the_open_one_rebuilds_nothing(cx: &mut TestAppContext) {
      let shell = root.read_with(cx, |root, _| root.shell().clone());
      // open local (already open)
      assert_eq!(root.read_with(cx, |root, _| root.shell().clone()), shell);
      assert_eq!(folders.borrow().len(), 1);
      // open Studio
      assert_eq!(read_json(&home.join("app-workspaces.json"))["last_opened"], studio.as_str());
  }
  ```

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-app --test app_root switching 2>&1 | head -20`. Expected: no method `open_workspace`.

- [ ] **Step 3: Write `open_workspace`**, as under Interfaces. The old shell is shut down before the new one is built, so its layout is on disk when the new one reads it.

- [ ] **Step 4: Run the gate.** Expected: clean.

- [ ] **Step 5: Commit** — `feat(app): switch Workspaces by rebuilding the shell`.

---

### Task 5: The start page: the list, Open and Back

Tests: pure (`tests/workspace_vm.rs`, `tests/engine.rs`) and headless (`tests/app_root.rs`, `tests/menu_and_keys.rs`).

**Files:**
- Create: `crates/app/src/workspace_vm.rs`, `crates/app/src/views/workspaces/mod.rs` (`WorkspacesPage`)
- Modify: `crates/app/src/lib.rs` (`pub mod workspace_vm;`; `run` calls `app_root::init`), `crates/app/src/views/mod.rs` (`pub mod workspaces;`), `crates/app/src/app_root.rs` (the page, `ShowWorkspaces`, `CloseWorkspaces`, `init`), `crates/app/src/engine.rs` (`set_hidden`), `crates/app/src/shell.rs` (`app_menus`, `Shell::focus`)
- Test: `crates/app/tests/workspace_vm.rs`, `crates/app/tests/engine.rs`, `crates/app/tests/app_root.rs`, `crates/app/tests/menu_and_keys.rs` (`the_menu_bar_has_quit_view_and_window_entries`, `every_menu_action_has_its_key`), `crates/app/tests/common/root.rs` (`open_root` calls `app_root::init`)

**Interfaces:**
- Consumes: Task 4's `open_workspace`; Task 3's `open_id`, `list`.
- Produces:
  ```rust
  // workspace_vm.rs (pure)
  pub const PAGE_TITLE: &str = "Workspaces";
  pub const PAGE_INTRO: &str = "A Workspace groups repositories, agents, a queue and routines with the runtime they run on.";
  pub const OPEN_LABEL: &str = "Open";
  pub const BACK_TO_IT_LABEL: &str = "Back to it";
  pub const THIS_COMPUTER: &str = "This computer";
  pub const NEWER_KIND_TEXT: &str = "Needs a newer SmithAgents";
  pub fn back_label(name: &str) -> String;                 // "Back to {name}"
  pub fn runtime_line(runtime: &Runtime) -> &'static str;  // THIS_COMPUTER
  #[derive(Debug, Clone, PartialEq, Eq)]
  pub struct WorkspaceRowVm {
      pub id: WorkspaceId, pub name: String, pub line: String, pub is_open: bool,
      /// OPEN_LABEL, BACK_TO_IT_LABEL on the open one, None for a newer kind.
      pub open_label: Option<&'static str>,
  }
  pub fn workspace_rows(list: &WorkspaceList, open: &WorkspaceId) -> Vec<WorkspaceRowVm>;

  // engine.rs
  impl Engine {
      /// Hidden: every chat page gets bounds of size zero (the last rectangle's x, y and scale)
      /// and a shell's `set_bounds` is only remembered. Shown again: the last rectangle a shell
      /// gave. Bounds reach the host only while a tab is open on it and a rectangle is known.
      pub fn set_hidden(&self, hidden: bool);
      pub fn is_hidden(&self) -> bool;
  }

  // app_root.rs
  gpui_kit::actions!(smithagents_app, [ShowWorkspaces, CloseWorkspaces]);
  pub const KEY_CONTEXT: &str = "SmithAgentsApp";
  /// cmd-shift-o: ShowWorkspaces (KEY_CONTEXT); escape: CloseWorkspaces (the page's context).
  pub fn init(cx: &mut App);
  impl AppRoot {
      pub fn page(&self) -> &Entity<WorkspacesPage>;
      pub fn page_shown(&self) -> bool;
      /// Hides the chat pages, lists the Workspaces on the page and focuses it.
      pub fn show_page(&mut self, window: &mut Window, cx: &mut Context<Self>);
      /// Shows the chat pages again and focuses the shell.
      pub fn hide_page(&mut self, window: &mut Window, cx: &mut Context<Self>);
  }

  // views/workspaces/mod.rs
  pub const KEY_CONTEXT: &str = "WorkspacesPage";
  pub const PAGE_ID: &str = "workspaces-page";
  pub const HEADING_ID: &str = "workspaces-heading";
  pub const INTRO_ID: &str = "workspaces-intro";
  pub const BACK_ID: &str = "workspaces-back";
  pub fn workspace_row_id(id: &WorkspaceId) -> ElementId;   // "workspace-row-<id>"
  pub fn workspace_open_id(id: &WorkspaceId) -> ElementId;  // "workspace-open-<id>"
  #[derive(Debug, Clone, PartialEq, Eq)]
  pub enum PageEvent { Open(WorkspaceId), Back }
  pub struct WorkspacesPage { /* .. */ }
  impl WorkspacesPage {
      pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self;
      /// The rows, and the open Workspace's name for its Back button.
      pub fn set_list(&mut self, rows: Vec<WorkspaceRowVm>, open_name: String, cx: &mut Context<Self>);
  }
  impl EventEmitter<PageEvent> for WorkspacesPage {}

  // shell.rs
  /// The app menu: "Workspaces…" (ShowWorkspaces), then "Quit SmithAgents".
  pub fn app_menus() -> Vec<Menu>;
  impl Shell { pub fn focus(&self, window: &mut Window, cx: &mut App); }
  ```
- `AppRoot` draws the page over the shell from the title bar's bottom (`rems(TITLE_BAR_HEIGHT_REMS)`) to the window's bottom, occluding, while shown. It handles `ShowWorkspaces` on its root element only while the shell's annotator is closed (`Shell::annotator`), so the menu item is disabled while a screenshot is annotated, as the shell's own are. `PageEvent::Open(id)`: `open_workspace`, then `hide_page`; `Back` and `CloseWorkspaces`: `hide_page`. The page draws the heading, the sentence, the `Back to <name>` button, and one row per Workspace: name, line, and the open button when there is one.

- [ ] **Step 1: Write the failing tests**

  ```rust
  // crates/app/tests/workspace_vm.rs (pure)
  #[test]
  fn the_rows_say_which_workspace_is_open_and_which_cannot_be() {
      // list: local, Studio, a newer-kind "build box"; open: Studio
      assert_eq!(workspace_rows(&list, &studio), vec![
          row(&local, "Local", "This computer", false, Some("Open")),
          row(&studio, "Studio", "This computer", true, Some("Back to it")),
          row(&newer, "build box", "Needs a newer SmithAgents", false, None),
      ]);
      assert_eq!(back_label("build box"), "Back to build box");
  }

  // crates/app/tests/engine.rs (pure)
  #[test]
  fn hidden_pages_have_no_size_until_shown_again() {
      engine.set_hidden(true);
      engine.set_hidden(false);
      assert!(calls_after_attach().is_empty(), "no tab open: no bounds");
      // a opens Mercury; a.on_bounds(rect(500.0))
      engine.set_hidden(true);
      assert_eq!(last(), HostCall::SetBounds(PixelRect { w: 0.0, h: 0.0, ..rect(500.0) }));
      a.on_bounds(rect(600.0));
      assert_eq!(last(), HostCall::SetBounds(PixelRect { w: 0.0, h: 0.0, ..rect(500.0) }), "only remembered");
      engine.set_hidden(false);
      assert_eq!(last(), HostCall::SetBounds(rect(600.0)));
  }

  // crates/app/tests/app_root.rs (headless)
  #[gpui_kit::test]
  fn cmd_shift_o_shows_the_page_over_the_open_workspace_and_escape_returns(cx: &mut TestAppContext) {
      // recording engine, offline shells, Mercury's tab open; `shell` is the shell entity
      press(cx, window, "cmd-shift-o");
      assert!(page_shown(cx, &root));
      assert_eq!(label(cx, window, HEADING_ID), "Workspaces");
      assert_eq!(label(cx, window, INTRO_ID), PAGE_INTRO);
      assert_eq!(label(cx, window, BACK_ID), "Back to Local");
      assert_eq!(label(cx, window, workspace_open_id(&local)), "Back to it");
      assert!(matches!(last_bounds(&host), PixelRect { w, h, .. } if w == 0.0 && h == 0.0));
      assert!(!host_calls(&host).iter().any(|c| matches!(c, HostCall::Close(_))));
      assert_eq!(current_shell(cx, &root), shell, "the open Workspace stays underneath");
      press(cx, window, "escape");
      assert!(!page_shown(cx, &root));
      assert_eq!(last_bounds(&host), center_rect(cx, &root));
      assert!(shell_has_focus(cx, window, &root));
  }

  #[gpui_kit::test]
  fn back_and_back_to_it_return_to_the_open_workspace(cx: &mut TestAppContext) {
      // show the page; click BACK_ID: hidden, same shell. Again; click workspace_open_id(&local): the same.
  }

  #[gpui_kit::test]
  fn open_on_another_row_opens_that_workspace(cx: &mut TestAppContext) {
      // show the page; click workspace_open_id(&studio)
      assert_eq!(open_id(cx, &root), studio);
      assert!(!page_shown(cx, &root));
      assert!(!root.read_with(cx, |root, _| root.engine().is_hidden()));
  }

  #[gpui_kit::test]
  fn the_page_does_not_open_over_the_annotator(cx: &mut TestAppContext) {
      // local's shell built from common::feedback's FeedbackSetup; a screenshot captured and
      // its annotator opened as tests/feedback_annotator.rs does
      assert!(!action_available(cx, window, &ShowWorkspaces));
      press(cx, window, "cmd-shift-o");
      assert!(!page_shown(cx, &root));
  }

  // crates/app/tests/menu_and_keys.rs
  // the_menu_bar_has_quit_view_and_window_entries: the app menu is
  //     vec![item("Workspaces…", &ShowWorkspaces), item("Quit SmithAgents", &Quit)]
  // every_menu_action_has_its_key: after `cx.update(smithagents_app::app_root::init)`,
  //     assert!(bound(&ShowWorkspaces, "cmd-shift-o"), "cmd-shift-o");
  ```

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-app --test workspace_vm 2>&1 | head -20`. Expected: `could not find workspace_vm`.

- [ ] **Step 3: `workspace_vm.rs`, `Engine::set_hidden`**, as under Interfaces.

- [ ] **Step 4: The page view**, with the heading through `views::pane_heading`, each text a `Label` or an element with an id and a role, colors from the theme only. `Shell::focus` focuses the shell's own handle.

- [ ] **Step 5: `AppRoot`**: the page entity made once in `new`, `show_page` (`set_list` with `workspace_rows`, `engine.set_hidden(true)`, focus the page), `hide_page` (`engine.set_hidden(false)`, `shell.focus`), the actions and `init`, the menu item.

- [ ] **Step 6: Run the gate.** Expected: clean.

- [ ] **Step 7: Commit** — `feat(app): the Workspaces page: the list, Open and Back`.

---

### Task 6: A new Workspace on this computer

Tests: pure (`tests/workspace_vm.rs`) and headless (`tests/app_root.rs`).

**Files:**
- Create: `crates/app/src/views/workspaces/form.rs`
- Modify: `crates/app/src/views/workspaces/mod.rs` (the `New Workspace` button, the form, `PageEvent::Create`), `crates/app/src/app_root.rs` (`create_workspace`, `show_page_with_form`), `crates/app/src/workspace_vm.rs`
- Test: `crates/app/tests/workspace_vm.rs`, `crates/app/tests/app_root.rs`

**Interfaces:**
- Consumes: Task 2's `WorkspaceList::add_local`, `workspace_folder`, `MAX_NAME_CHARS`; Task 4's `open_workspace`; Task 5's page.
- Produces:
  ```rust
  // workspace_vm.rs
  pub const NEW_WORKSPACE_LABEL: &str = "New Workspace";
  pub const NAME_LABEL: &str = "Name";
  pub const WHERE_LABEL: &str = "Where it runs";
  pub const CREATE_LABEL: &str = "Create Workspace";
  pub const CANCEL_LABEL: &str = "Cancel";
  pub const NAME_REQUIRED: &str = "Enter a name";
  pub const NAME_TOO_LONG: &str = "A name has at most 60 characters.";
  /// The trimmed name, or the sentence under the field.
  pub fn validate_name(input: &str) -> Result<String, &'static str>;
  pub fn save_failed_text(error: &io::Error) -> String;               // "Could not save the list of Workspaces: {error}"
  pub fn folder_failed_text(folder: &Path, error: &io::Error) -> String; // "Could not create the folder {folder}: {error}"

  // views/workspaces
  pub const NEW_WORKSPACE_ID: &str = "new-workspace";
  pub const FORM_ID: &str = "workspace-form";
  pub const NAME_INPUT_ID: &str = "workspace-name";
  pub const NAME_ERROR_ID: &str = "workspace-name-error";   // a status under the field
  pub const WHERE_ID: &str = "workspace-where";             // reads "This computer"
  pub const CREATE_ID: &str = "workspace-create";
  pub const CANCEL_FORM_ID: &str = "workspace-form-cancel";
  pub const FORM_ERROR_ID: &str = "workspace-form-error";   // a status under the buttons
  // PageEvent gains Create { name: String }
  impl WorkspacesPage {
      /// The New form: an empty name, focused.
      pub fn open_form(&mut self, window: &mut Window, cx: &mut Context<Self>);
      /// The form stays open with `text` under its buttons.
      pub fn form_failed(&mut self, text: String, cx: &mut Context<Self>);
  }

  // app_root.rs
  impl AppRoot {
      /// The page, with the New form open (the card's "New Workspace…").
      pub fn show_page_with_form(&mut self, window: &mut Window, cx: &mut Context<Self>);
      /// Adds a local Workspace, makes its folder (0700, and `app-workspaces/` 0700 when
      /// missing), saves the list, then opens it and hides the page (Decision 15). A folder
      /// that cannot be made takes the entry back out and answers folder_failed_text; a failed
      /// save takes it back out, removes the folder it made while still empty, and answers
      /// save_failed_text.
      pub fn create_workspace(&mut self, name: String, window: &mut Window,
                              cx: &mut Context<Self>) -> Result<WorkspaceId, String>;
  }
  ```
- The form: title `New Workspace`; `Name` with its input; `Where it runs` with the line `This computer`; `Create Workspace` (primary) and `Cancel`. Enter in the name field is Create. `validate_name` runs first: its refusal shows under the field and nothing is sent. Escape with the form open closes the form; the next Escape closes the page. `Cancel` closes the form.

- [ ] **Step 1: Write the failing tests**

  ```rust
  // crates/app/tests/workspace_vm.rs
  #[test]
  fn a_name_is_trimmed_and_1_to_60_characters() {
      assert_eq!(validate_name("  Studio "), Ok("Studio".to_owned()));
      assert_eq!(validate_name(" \t "), Err(NAME_REQUIRED));
      assert_eq!(validate_name(&"é".repeat(60)), Ok("é".repeat(60)));
      assert_eq!(validate_name(&"é".repeat(61)), Err(NAME_TOO_LONG));
  }

  // crates/app/tests/app_root.rs
  #[gpui_kit::test]
  fn creating_a_workspace_makes_its_folder_and_saves_it_then_opens_it(cx: &mut TestAppContext) {
      // offline shells; show the page; click NEW_WORKSPACE_ID
      assert_eq!(label(cx, window, WHERE_ID), "This computer");
      // type " Studio " in NAME_INPUT_ID; click CREATE_ID
      let id = open_id(cx, &root);
      assert!(!id.is_local());
      let json = read_json(&home.join("app-workspaces.json"));
      assert_eq!(json["workspaces"][1], json!({"id": id.as_str(), "name": "Studio", "runtime": {"kind": "local"}}));
      assert_eq!(json["last_opened"], id.as_str());
      let folder = home.join("app-workspaces").join(id.as_str());
      assert_eq!(mode(&folder), 0o700);
      assert_eq!(folders.borrow().last(), Some(&folder));
      assert_eq!(workspace_name(cx, &root), "Studio");
      assert!(!page_shown(cx, &root));
  }

  #[gpui_kit::test]
  fn a_blank_name_is_refused_under_the_field(cx: &mut TestAppContext) {
      // "   " then Create
      assert_eq!(label(cx, window, NAME_ERROR_ID), "Enter a name");
      assert!(!home.join("app-workspaces.json").exists());
      assert!(page_shown(cx, &root));
  }

  #[gpui_kit::test]
  fn a_list_that_cannot_be_saved_opens_nothing(cx: &mut TestAppContext) {
      // after the root opened: app-workspaces.json made a folder holding a file, so the rename fails
      // "Studio", Create
      assert!(label(cx, window, FORM_ERROR_ID).starts_with("Could not save the list of Workspaces: "));
      assert_eq!(root.read_with(cx, |root, _| root.list().entries().len()), 1);
      assert_eq!(open_id(cx, &root), WorkspaceId::local());
  }

  #[gpui_kit::test]
  fn escape_closes_the_form_then_the_page(cx: &mut TestAppContext) {
      // the page with the form open; escape: no FORM_ID, page shown; escape: page hidden
  }
  ```

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-app --test workspace_vm name 2>&1 | head -20`.

- [ ] **Step 3: The texts and `validate_name`** (characters counted with `chars()`).

- [ ] **Step 4: The form and `create_workspace`**, as under Interfaces. The name field is a Kit `InputState`, as the Settings path field is (`views/settings/mod.rs`).

- [ ] **Step 5: Run the gate.** Expected: clean.

- [ ] **Step 6: Commit** — `feat(app): create a Workspace on this computer`.

---

### Task 7: Edit and remove a Workspace

Tests: pure (`tests/workspace_vm.rs`) and headless (`tests/app_root.rs`).

**Files:**
- Create: `crates/app/src/views/workspaces/remove.rs` (the confirmation)
- Modify: `crates/app/src/views/workspaces/mod.rs` (each row's menu), `crates/app/src/views/workspaces/form.rs` (the edit form), `crates/app/src/app_root.rs` (`rename_workspace`, `remove_workspace`), `crates/app/src/workspace_vm.rs`
- Test: `crates/app/tests/workspace_vm.rs`, `crates/app/tests/app_root.rs`

**Interfaces:**
- Consumes: Task 2's `rename`, `remove`, `Entry`; Task 6's form and `validate_name`.
- Produces:
  ```rust
  // workspace_vm.rs
  pub const EDIT_LABEL: &str = "Edit…";
  pub const REMOVE_LABEL: &str = "Remove…";
  pub const OPEN_ANOTHER_FIRST: &str = "Open another Workspace first.";
  pub const SAVE_LABEL: &str = "Save";
  pub const REMOVE_BUTTON: &str = "Remove";
  pub const NEWER_REMOVE_TEXT: &str = "Nothing on disk is deleted.";
  pub fn edit_title(name: &str) -> String;           // "Edit {name}"
  pub fn remove_title(name: &str) -> String;         // "Remove {name} from this app?"
  pub fn remove_local_text(folder: &Path) -> String; // "Its folder, {folder}, stays on disk with its intents and chats. Work it has queued keeps running until it is done."
  /// `None`: not in the menu; `Some(enabled)`.
  #[derive(Debug, Clone, PartialEq, Eq)]
  pub struct RowMenuVm { pub edit: Option<bool>, pub remove: Option<bool>, pub reason: Option<&'static str> }
  pub fn row_menu(entry: &Entry, open: &WorkspaceId) -> RowMenuVm;

  // views/workspaces
  pub fn workspace_menu_id(id: &WorkspaceId) -> ElementId;  // the row's menu button
  pub const SAVE_ID: &str = "workspace-save";
  pub const REMOVE_TITLE_ID: &str = "workspace-remove-title";
  pub const REMOVE_DESCRIPTION_ID: &str = "workspace-remove-description";
  pub const REMOVE_CANCEL_ID: &str = "workspace-remove-cancel";
  pub const REMOVE_CONFIRM_ID: &str = "workspace-remove-confirm";
  // PageEvent gains Rename { id: WorkspaceId, name: String } and Remove(WorkspaceId)
  impl WorkspacesPage {
      /// Now takes the app home, for the folder the confirmation names (AppRoot passes it).
      pub fn new(app_home: PathBuf, window: &mut Window, cx: &mut Context<Self>) -> Self;
      /// The edit form: title "Edit <title_name>" (the name as its row shows it), the field
      /// filled in with `value` (the shown name, empty when only the id shows: Decision 17),
      /// "Save" and "Cancel". The Edit form of `id` already open stays (Decision 16).
      pub fn open_edit(&mut self, id: &WorkspaceId, title_name: &str, value: &str,
                       window: &mut Window, cx: &mut Context<Self>);
  }

  // app_root.rs: both refuse the open Workspace; remove also refuses local. Neither touches
  // anything on disk but app-workspaces.json. A failed save leaves the list as it was.
  impl AppRoot {
      pub fn rename_workspace(&mut self, id: &WorkspaceId, name: String, cx: &mut Context<Self>) -> Result<(), String>;
      pub fn remove_workspace(&mut self, id: &WorkspaceId, cx: &mut Context<Self>) -> Result<(), String>;
  }
  ```
- `row_menu`: `local`: Edit only; another known Workspace: Edit and Remove; on the open Workspace those are disabled with `reason: Some(OPEN_ANOTHER_FIRST)`, shown as the menu's label line above them; a newer kind: Remove only.
- The confirmation follows `views/agents/close.rs`: an alert dialog, the focus on `Cancel`, Enter dismisses like Cancel, only `Remove` (danger) removes. Its text: `remove_local_text(&workspace_folder(app_home, id))` for a local runtime, `NEWER_REMOVE_TEXT` for a newer kind.

- [ ] **Step 1: Write the failing tests**

  ```rust
  // crates/app/tests/workspace_vm.rs
  #[test]
  fn the_row_menu_follows_the_open_workspace_and_local() {
      let some = |edit, remove, reason| RowMenuVm { edit, remove, reason };
      assert_eq!(row_menu(&local, &studio_id), some(Some(true), None, None));
      assert_eq!(row_menu(&local, &local_id), some(Some(false), None, Some(OPEN_ANOTHER_FIRST)));
      assert_eq!(row_menu(&studio, &local_id), some(Some(true), Some(true), None));
      assert_eq!(row_menu(&studio, &studio_id), some(Some(false), Some(false), Some(OPEN_ANOTHER_FIRST)));
      assert_eq!(row_menu(&newer, &local_id), some(None, Some(true), None));
  }

  #[test]
  fn the_remove_question_names_what_stays() {
      assert_eq!(remove_title("Studio"), "Remove Studio from this app?");
      assert_eq!(remove_local_text(Path::new("/path/to/folder")),
                 "Its folder, /path/to/folder, stays on disk with its intents and chats. Work it has queued keeps running until it is done.");
      assert_eq!(edit_title("Studio"), "Edit Studio");
  }

  // crates/app/tests/app_root.rs
  #[gpui_kit::test]
  fn removing_a_workspace_deletes_nothing_on_disk(cx: &mut TestAppContext) {
      // local open; Studio's folder holds app-state.json, feedback/draft/draft.json,
      // run/daemon.log and a file `marker`, written by the test
      let before = every_file_with_its_bytes(&home);   // app-workspaces.json left out
      // show the page; Studio's menu; Remove…
      assert_eq!(label(cx, window, REMOVE_TITLE_ID), "Remove Studio from this app?");
      assert_eq!(label(cx, window, REMOVE_DESCRIPTION_ID),
                 format!("Its folder, {}, stays on disk with its intents and chats. Work it has queued keeps running until it is done.", studio_folder.display()));
      click(cx, window, REMOVE_CONFIRM_ID);
      assert_eq!(names(&read_json(&home.join("app-workspaces.json"))), ["Local"]);
      assert_eq!(every_file_with_its_bytes(&home), before);
  }

  #[gpui_kit::test]
  fn remove_asks_first_and_enter_cancels(cx: &mut TestAppContext) {
      // Remove… on Studio, then enter: the dialog is gone and Studio is still listed and saved
  }

  #[gpui_kit::test]
  fn the_open_workspace_cannot_be_edited_or_removed_and_local_is_never_removed(cx: &mut TestAppContext) {
      // Studio open; Studio's menu reads "Open another Workspace first." with Edit… and Remove… disabled;
      // local's menu has Edit… enabled and no Remove…
      assert!(root.update(cx, |root, cx| root.remove_workspace(&studio, cx)).is_err());
      assert!(root.update(cx, |root, cx| root.remove_workspace(&WorkspaceId::local(), cx)).is_err());
      assert_eq!(root.read_with(cx, |root, _| root.list().entries().len()), 2);
  }

  #[gpui_kit::test]
  fn editing_renames_and_saves(cx: &mut TestAppContext) {
      // local open; Studio's Edit…: the title reads "Edit Studio", the field "Studio"
      // a blank name and Save: "Enter a name", nothing saved
      // "Lab" and Save: app-workspaces.json names it "Lab", the row reads "Lab", the form is gone
  }

  #[gpui_kit::test]
  fn an_entry_of_a_newer_kind_can_only_be_removed(cx: &mut TestAppContext) {
      // its row reads "Needs a newer SmithAgents" and has no open button; its menu: Remove… only;
      // the question's text is "Nothing on disk is deleted."; Remove: gone from app-workspaces.json
  }
  ```

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-app --test workspace_vm row_menu 2>&1 | head -20`.

- [ ] **Step 3: The texts and `row_menu`.**

- [ ] **Step 4: The row menu** (a ghost button per row with `dropdown_menu`, as the New agent picker in `views/agents/new_agent.rs`; items open their dialog or form through `window.defer`, as `close.rs` does), **the edit form, the confirmation, and the two `AppRoot` methods**, as under Interfaces.

- [ ] **Step 5: Run the gate.** Expected: clean.

- [ ] **Step 6: Commit** — `feat(app): edit and remove a Workspace; removing deletes nothing`.

---

### Task 8: The Workspace card and its menu

Tests: pure (`tests/workspace_vm.rs`) and headless (`tests/app_root.rs`).

**Files:**
- Create: `crates/app/src/views/workspaces/card.rs` (`WorkspaceCard`)
- Modify: `crates/app/src/shell.rs` (`Shell::set_workspace_card`; the left pane draws it above the agents pane), `crates/app/src/app_root.rs` (a card for every shell it builds), `crates/app/src/workspace_vm.rs`
- Test: `crates/app/tests/workspace_vm.rs`, `crates/app/tests/app_root.rs`

**Interfaces:**
- Consumes: Task 4's `open_workspace`, Task 5's `show_page`, Task 6's `show_page_with_form`; `view_models::{DotStyle, agent_initial, connection_banner, BannerSeverity}`; `views::agents::status_dot`.
- Produces:
  ```rust
  // workspace_vm.rs
  pub const NEW_WORKSPACE_ITEM: &str = "New Workspace…";
  pub const WORKSPACES_ITEM: &str = "Workspaces…";
  #[derive(Debug, Clone, Copy, PartialEq, Eq)]
  pub enum CardStatus { Connected, Connecting, Failed }
  /// Failed when the banner is an error (another daemon version runs); Connecting while
  /// connecting or reconnecting otherwise.
  pub fn card_status(connection: &Connection, failure: Option<&LinkFailure>) -> CardStatus;
  /// Filled, not dimmed: "status-ok", "status-warn", "status-error".
  pub fn card_dot(status: CardStatus) -> DotStyle;
  #[derive(Debug, Clone, PartialEq, Eq)]
  pub struct CardVm {
      pub name: String, pub line: String, pub initial: String, pub status: CardStatus,
      /// "{name}\n{line}"
      pub tooltip: String,
      /// "Workspace {name}, {line}, {connected | connecting | not connected}"
      pub a11y_label: String,
  }
  pub fn card_vm(workspace: &Workspace, connection: &Connection, failure: Option<&LinkFailure>) -> CardVm;

  // views/workspaces/card.rs
  pub const CARD_ID: &str = "workspace-card";
  pub const CARD_DOT_ID: &str = "workspace-dot";
  pub const NEW_WORKSPACE_ITEM_ID: &str = "workspace-menu-new";
  pub const WORKSPACES_ITEM_ID: &str = "workspace-menu-page";
  pub fn workspace_choice_id(id: &WorkspaceId) -> ElementId;
  pub struct WorkspaceCard { /* root: WeakEntity<AppRoot>, state: Entity<ShellState>, workspace */ }
  impl WorkspaceCard {
      pub fn new(root: WeakEntity<AppRoot>, state: Entity<ShellState>, workspace: Workspace,
                 cx: &mut Context<Self>) -> Self;
  }

  // shell.rs
  impl Shell {
      /// Draws `card` at the top of the left pane, above the agents, in both modes.
      pub fn set_workspace_card(&mut self, card: AnyView, cx: &mut Context<Self>);
  }
  ```
- Expanded, the card is a button showing the name, `This computer` under it, and the dot. Compact, it is a marker with the initial and the dot; its tooltip is `CardVm::tooltip`. In both, the accessible label is `CardVm::a11y_label`. A click opens its menu: every Workspace this version opens, by name, the open one checked; then `New Workspace…` and `Workspaces…`. A choice runs on the root through `window.defer` (the shell that draws the menu may be dropped by it): `open_workspace`, `show_page_with_form`, `show_page`. The card observes the shell's state, so the dot follows the connection.

- [ ] **Step 1: Write the failing tests**

  ```rust
  // crates/app/tests/workspace_vm.rs
  #[test]
  fn the_card_says_where_the_workspace_runs_and_how_it_is() {
      let vm = card_vm(&Workspace::local(), &Connection::Connected, None);
      assert_eq!((vm.name.as_str(), vm.line.as_str(), vm.initial.as_str()), ("Local", "This computer", "L"));
      assert_eq!(vm.tooltip, "Local\nThis computer");
      assert_eq!(vm.a11y_label, "Workspace Local, This computer, connected");
      assert_eq!(card_status(&Connection::Reconnecting, Some(&failed("refused"))), CardStatus::Connecting);
      assert_eq!(card_status(&Connection::Connecting, Some(&LinkFailure::VersionMismatch {
          running: "0.0.9".into(), expected: "0.1.0".into() })), CardStatus::Failed);
      assert_eq!([card_dot(CardStatus::Connected).token, card_dot(CardStatus::Connecting).token,
                  card_dot(CardStatus::Failed).token], ["status-ok", "status-warn", "status-error"]);
  }

  // crates/app/tests/app_root.rs
  #[gpui_kit::test]
  fn the_card_sits_above_the_agents(cx: &mut TestAppContext) {
      assert_eq!(label(cx, window, CARD_ID), "Workspace Local, This computer, connected");
      assert!(bounds(cx, window, CARD_ID).bottom() <= bounds(cx, window, EXPANDED_TITLE_ID).top());
  }

  #[gpui_kit::test]
  fn the_card_menu_lists_the_workspaces_and_opens_the_one_chosen(cx: &mut TestAppContext) {
      // list: local, Studio, a newer kind; click CARD_ID
      // the menu: Local (checked), Studio, then "New Workspace…", "Workspaces…"; no "build box"
      click(cx, window, workspace_choice_id(&studio));
      assert_eq!(open_id(cx, &root), studio);
      assert_eq!(label(cx, window, CARD_ID), "Workspace Studio, This computer, connected");
  }

  #[gpui_kit::test]
  fn new_workspace_and_workspaces_open_the_page(cx: &mut TestAppContext) {
      // card menu, "New Workspace…": the page is shown with FORM_ID drawn and NAME_INPUT_ID focused
      // escape twice; card menu, "Workspaces…": the page is shown without FORM_ID
  }

  #[gpui_kit::test]
  fn a_compact_card_is_the_initial_with_its_dot(cx: &mut TestAppContext) {
      // set_left_pane_mode(Compact): the card shows "L" and the dot, and its tooltip is "Local\nThis computer"
  }

  #[gpui_kit::test]
  fn the_dot_follows_the_connection(cx: &mut TestAppContext) {
      // dispatch ConnectionChanged(Reconnecting)
      assert!(label(cx, window, CARD_ID).ends_with(", connecting"));
      // dispatch ConnectionChanged(Connected)
      assert!(label(cx, window, CARD_ID).ends_with(", connected"));
  }
  ```

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-app --test workspace_vm card 2>&1 | head -20`.

- [ ] **Step 3: The card's view models**, as under Interfaces.

- [ ] **Step 4: The card view and `Shell::set_workspace_card`.** In `Shell::render` only the left pane's content changes: a column of the card (when set) and the agents pane, which takes the rest of the height. Colors come from the theme (`region_paint`, `token_paint`, `status_dot`), as the agents pane's do. `AppRoot` makes a card after building each shell and gives it to that shell.

- [ ] **Step 5: Run the gate.** Expected: clean.

- [ ] **Step 6: Commit** — `feat(app): the Workspace card and its menu`.

---

## After the last task

- The whole-branch review reads the diff against the design's "Worth a test" list (the items about switching, `app-workspaces.json` and removing) and the Review Focus above.
- Several local Workspaces, each with its own daemon, can be created, opened, switched, renamed and removed. Plan 2 (a remote daemon) follows on this branch.
- Nothing is pushed and no pull request is opened.
